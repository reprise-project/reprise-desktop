//! The Networking page on [`TaskMgr`]: a row per TCP or UDP socket from the last [`Net`]
//! reading with the process holding it, filtered by the page's check boxes, sorted by a column
//! title, and grouped by process on request.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::time::Instant;

use repriseapp::detailslist::List;
use repriseapp::{Ctx, Reply};
use reprisekit::controls::listview::{self, Column, Group};
use reprisekit::controls::menu::MenuItem;
use reprisekit::tr;
use serde::{Deserialize, Serialize};

use crate::columns::rate_text;
use crate::resolve::{self, Hosts};
use crate::sample::ProcRow;
use crate::sockets::{Conn, Key, Net, Proto, State};
use crate::{Act, Page, TaskMgr, kb_text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Col {
    Process,
    Pid,
    Protocol,
    Local,
    Remote,
    RemoteHost,
    State,
    SentRate,
    ReceivedRate,
    Sent,
    Received,
    Rtt,
    Retransmits,
    SendQueue,
    RecvQueue,
}

impl Col {
    /// In table order.
    pub const ALL: [Col; 15] = [
        Col::Process,
        Col::Pid,
        Col::Protocol,
        Col::Local,
        Col::Remote,
        Col::RemoteHost,
        Col::State,
        Col::SentRate,
        Col::ReceivedRate,
        Col::Sent,
        Col::Received,
        Col::Rtt,
        Col::Retransmits,
        Col::SendQueue,
        Col::RecvQueue,
    ];

    /// Its name in the state file.
    pub fn key(self) -> &'static str {
        match self {
            Col::Process => "process",
            Col::Pid => "pid",
            Col::Protocol => "protocol",
            Col::Local => "local",
            Col::Remote => "remote",
            Col::RemoteHost => "remote_host",
            Col::State => "state",
            Col::SentRate => "sent_rate",
            Col::ReceivedRate => "received_rate",
            Col::Sent => "sent",
            Col::Received => "received",
            Col::Rtt => "rtt",
            Col::Retransmits => "retransmits",
            Col::SendQueue => "send_queue",
            Col::RecvQueue => "receive_queue",
        }
    }

    pub fn by_key(key: &str) -> Option<Col> {
        Col::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn defaults() -> Vec<Col> {
        (Col::ALL.into_iter())
            .filter(|c| {
                !matches!(
                    c,
                    Col::RemoteHost | Col::Rtt | Col::Retransmits | Col::SendQueue | Col::RecvQueue
                )
            })
            .collect()
    }

    pub fn title(self) -> String {
        match self {
            Col::Process => tr!("col-net-process"),
            Col::Pid => tr!("col-pid"),
            Col::Protocol => tr!("col-net-protocol"),
            Col::Local => tr!("col-net-local"),
            Col::Remote => tr!("col-net-remote"),
            Col::RemoteHost => tr!("col-net-remote-host"),
            Col::State => tr!("col-net-state"),
            Col::SentRate => tr!("col-net-sent-rate"),
            Col::ReceivedRate => tr!("col-net-received-rate"),
            Col::Sent => tr!("col-net-sent"),
            Col::Received => tr!("col-net-received"),
            Col::Rtt => tr!("col-net-rtt"),
            Col::Retransmits => tr!("col-net-retransmits"),
            Col::SendQueue => tr!("col-net-send-queue"),
            Col::RecvQueue => tr!("col-net-receive-queue"),
        }
    }

    /// 100% px; Process takes at least this and fills what the others leave.
    pub fn width(self) -> i32 {
        match self {
            Col::Process => 100,
            Col::Pid => 48,
            Col::Protocol => 60,
            Col::Local | Col::Remote | Col::RemoteHost => 130,
            Col::State => 80,
            Col::SentRate | Col::ReceivedRate | Col::Sent | Col::Received => 72,
            Col::Rtt => 72,
            Col::Retransmits => 80,
            Col::SendQueue | Col::RecvQueue => 92,
        }
    }

    /// A figure, whose first click sorts it largest first.
    fn figure(self) -> bool {
        !matches!(
            self,
            Col::Process
                | Col::Pid
                | Col::Protocol
                | Col::Local
                | Col::Remote
                | Col::RemoteHost
                | Col::State
        )
    }
}

/// A listed socket, the name of the process holding it and its remote address's host name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub conn: Conn,
    pub name: Option<String>,
    pub host: Option<String>,
    /// `host` lowercased, for the sort.
    pub host_key: Option<String>,
}

impl Row {
    fn pid(&self) -> Option<i32> {
        self.conn.owner.map(|(pid, _)| pid)
    }

    /// The same socket across readings.
    fn key(&self) -> (Proto, SocketAddr, SocketAddr, u64) {
        let s = &self.conn.socket;
        (s.proto, s.local, s.remote, s.inode)
    }

    pub fn text(&self, col: Col) -> String {
        let s = &self.conn.socket;
        let tcp = s.tcp;
        match col {
            Col::Process => match &self.name {
                Some(n) => n.clone(),
                // No file holds a TIME_WAIT or half-open socket, so no process does.
                None if s.inode == 0 => String::new(),
                None => tr!("net-unknown-process"),
            },
            Col::Pid => self.pid().map(|p| p.to_string()).unwrap_or_default(),
            Col::Protocol => tr!(
                "net-protocol",
                protocol = match s.proto {
                    Proto::Tcp => "tcp",
                    Proto::Udp => "udp",
                }
            ),
            Col::Local => s.local.to_string(),
            Col::Remote if s.listening() => String::new(),
            Col::Remote => s.remote.to_string(),
            Col::RemoteHost => self.host.clone().unwrap_or_default(),
            Col::State => state_text(s.proto, s.state),
            Col::SentRate => self.conn.sent_rate.map(rate_text).unwrap_or_default(),
            Col::ReceivedRate => self.conn.recv_rate.map(rate_text).unwrap_or_default(),
            Col::Sent => tcp
                .map(|t| kb_text(t.bytes_sent / 1024))
                .unwrap_or_default(),
            Col::Received => (tcp)
                .map(|t| kb_text(t.bytes_received / 1024))
                .unwrap_or_default(),
            Col::Rtt => (self.stat(col))
                .map(|us| tr!("net-rtt", ms = us as f64 / 1000.0))
                .unwrap_or_default(),
            Col::Retransmits | Col::SendQueue | Col::RecvQueue => {
                self.stat(col).map(count).unwrap_or_default()
            }
        }
    }

    /// Round Trip (in microseconds), Retransmits, Send Queue or Receive Queue; None where the
    /// socket has none.
    fn stat(&self, col: Col) -> Option<u32> {
        let s = &self.conn.socket;
        // A listener's queues hold its accept backlog, not bytes, and it has no peer.
        if s.proto == Proto::Tcp && s.state == State::Listen {
            return None;
        }
        match col {
            Col::Rtt => s.tcp.map(|t| t.rtt_us),
            Col::Retransmits => s.tcp.map(|t| t.retransmits),
            Col::SendQueue => Some(s.send_queue),
            Col::RecvQueue => Some(s.recv_queue),
            _ => None,
        }
    }

    fn order(&self, o: &Row, col: Col) -> Ordering {
        let (a, b) = (&self.conn, &o.conn);
        let tcp = |c: &Conn, f: fn(&crate::sockets::TcpInfo) -> u64| c.socket.tcp.as_ref().map(f);
        match col {
            Col::Process => self.name_key().cmp(&o.name_key()),
            Col::Pid => self.pid().cmp(&o.pid()),
            Col::Protocol => a.socket.proto.cmp(&b.socket.proto),
            Col::Local => a.socket.local.cmp(&b.socket.local),
            Col::Remote => a.socket.remote.cmp(&b.socket.remote),
            Col::RemoteHost => {
                (self.host_key.is_none(), &self.host_key).cmp(&(o.host_key.is_none(), &o.host_key))
            }
            Col::State => (a.socket.proto, a.socket.state).cmp(&(b.socket.proto, b.socket.state)),
            Col::SentRate => a.sent_rate.cmp(&b.sent_rate),
            Col::ReceivedRate => a.recv_rate.cmp(&b.recv_rate),
            Col::Sent => tcp(a, |t| t.bytes_sent).cmp(&tcp(b, |t| t.bytes_sent)),
            Col::Received => tcp(a, |t| t.bytes_received).cmp(&tcp(b, |t| t.bytes_received)),
            Col::Rtt | Col::Retransmits | Col::SendQueue | Col::RecvQueue => {
                self.stat(col).cmp(&o.stat(col))
            }
        }
    }

    /// Named processes by name, then the unknown one, then sockets no process holds.
    fn name_key(&self) -> (u8, Option<String>) {
        match &self.name {
            Some(n) => (0, Some(n.to_lowercase())),
            None if self.conn.socket.inode == 0 => (2, None),
            None => (1, None),
        }
    }

    /// The group the row sits in when grouped by process.
    fn group(&self) -> (u8, Option<Key>) {
        (self.name_key().0, self.conn.owner)
    }
}

fn count(n: u32) -> String {
    tr!("count", n = n)
}

/// A TCP state as the State column words it; UDP has none.
fn state_text(proto: Proto, state: State) -> String {
    if proto == Proto::Udp {
        return String::new();
    }
    let s = match state {
        State::Established => "established",
        State::SynSent => "syn-sent",
        State::SynRecv => "syn-received",
        State::FinWait1 | State::FinWait2 => "fin-wait",
        State::TimeWait => "time-wait",
        State::Close => "closed",
        State::CloseWait => "close-wait",
        State::LastAck => "last-ack",
        State::Listen => "listening",
        State::Closing => "closing",
        State::Other(_) => "other",
    };
    tr!("net-state", state = s)
}

/// The page's check boxes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub hide_listening: bool,
    pub hide_loopback: bool,
    pub group: bool,
}

/// The rows of `net` that `opt` lets through, sorted by `sort` (and by process first when
/// grouped), each named from `name_of` and its remote host from `host_of`; with the groups'
/// headings when grouped.
pub fn rows(
    net: &Net,
    name_of: impl Fn(Key) -> Option<String>,
    host_of: impl Fn(IpAddr) -> Option<String>,
    opt: Options,
    sort: (Col, bool),
) -> (Vec<Row>, Vec<Group>) {
    let mut rows: Vec<Row> = (net.conns.iter())
        .filter(|c| !(opt.hide_listening && c.socket.listening()))
        .filter(|c| !(opt.hide_loopback && c.socket.loopback()))
        .map(|c| {
            let host = (!c.socket.listening())
                .then(|| host_of(c.socket.remote.ip()))
                .flatten();
            Row {
                name: c.owner.and_then(&name_of),
                host_key: host.as_deref().map(str::to_lowercase),
                host,
                conn: c.clone(),
            }
        })
        .collect();
    let (col, ascending) = sort;
    rows.sort_by(|a, b| {
        let by_owner = if opt.group {
            (a.name_key(), a.pid()).cmp(&(b.name_key(), b.pid()))
        } else {
            Ordering::Equal
        };
        let o = a.order(b, col);
        let o = if ascending { o } else { o.reverse() };
        by_owner.then(o).then_with(|| a.key().cmp(&b.key()))
    });
    let mut groups = Vec::new();
    if opt.group {
        for (i, r) in rows.iter().enumerate() {
            if i > 0 && rows[i - 1].group() == r.group() {
                continue;
            }
            let title = match (&r.name, r.pid()) {
                (Some(name), Some(pid)) => tr!("net-group", name = name.as_str(), pid = pid),
                _ if r.conn.socket.inode == 0 => tr!("net-no-process"),
                _ => tr!("net-unknown-process"),
            };
            groups.push(Group { title, first: i });
        }
    }
    (rows, groups)
}

pub struct NetPage {
    pub list: List,
    /// The rows as shown.
    pub rows: Vec<Row>,
    /// The columns shown, in order, Process first.
    pub cols: Vec<Col>,
    pub sort: (Col, bool),
    pub options: Options,
    pub hosts: Hosts,
}

impl NetPage {
    pub fn new() -> NetPage {
        let mut list = List::new(Vec::new());
        list.view.frame = true;
        list.view.sorts = true;
        list.view.reorder = true;
        let mut page = NetPage {
            list,
            rows: Vec::new(),
            cols: Col::defaults(),
            sort: (Col::Process, true),
            options: Options::default(),
            hosts: Hosts::new(resolve::reverse),
        };
        page.show_columns();
        page
    }

    /// The list's columns from [`NetPage::cols`]; the sort falls back to Process when its column
    /// goes. The rows take their cells at the next [`TaskMgr::refresh_net`].
    pub fn show_columns(&mut self) {
        if !self.cols.contains(&self.sort.0) {
            self.sort = (Col::Process, true);
        }
        let v = &mut self.list.view;
        v.columns = (self.cols.iter())
            .map(|&c| Column {
                right: c.figure() || c == Col::Pid,
                ..Column::new(&c.title(), c.width())
            })
            .collect();
        let at = self.cols.iter().position(|&c| c == self.sort.0);
        v.sort = at.map(|i| (i, self.sort.1));
    }
}

impl TaskMgr {
    /// Shows the last reading's sockets as the options and sort pick, keeping the selection on
    /// its socket.
    /// Shows nothing until the first reading after the socket reading turned on.
    pub(crate) fn refresh_net(&mut self) {
        let none = Net::default();
        let net = self.snap.net.as_ref().unwrap_or(&none);
        let keep = self.selected_conn().map(Row::key);
        let owners: HashSet<Key> = net.conns.iter().filter_map(|c| c.owner).collect();
        let names: HashMap<Key, String> = (self.snap.procs.iter())
            .filter(|p| owners.contains(&(p.pid, p.start)))
            .map(|p| {
                let name = match &p.role {
                    Some(role) => tr!("process-role", name = p.name.as_str(), role = role.text()),
                    None => p.name.clone(),
                };
                ((p.pid, p.start), name)
            })
            .collect();
        let name_of = |k: Key| names.get(&k).cloned();
        let mut hosts: HashMap<IpAddr, String> = HashMap::new();
        if self.net.cols.contains(&Col::RemoteHost) {
            let now = Instant::now();
            for c in net.conns.iter().filter(|c| !c.socket.listening()) {
                let ip = c.socket.remote.ip();
                if let Some(name) = self.net.hosts.name(ip, now) {
                    hosts.insert(ip, name.to_string());
                }
            }
        }
        let host_of = |ip: IpAddr| hosts.get(&ip).cloned();
        let (rows, groups) = rows(net, name_of, host_of, self.net.options, self.net.sort);
        let mut words: HashMap<(Proto, State), [String; 2]> = HashMap::new();
        let view = &mut self.net.list.view;
        view.rows = (rows.iter())
            .map(|r| {
                let s = &r.conn.socket;
                let [protocol, state] = words
                    .entry((s.proto, s.state))
                    .or_insert_with(|| [r.text(Col::Protocol), r.text(Col::State)]);
                let cells = (self.net.cols.iter())
                    .map(|&c| match c {
                        Col::Protocol => protocol.clone(),
                        Col::State => state.clone(),
                        c => r.text(c),
                    })
                    .collect();
                listview::Row { icon: None, cells }
            })
            .collect();
        view.groups = groups;
        let at = keep.and_then(|k| rows.iter().position(|r| r.key() == k));
        view.selection.set_only(at);
        view.top = view.top.min(rows.len().saturating_sub(1));
        self.net.rows = rows;
    }

    pub(crate) fn selected_conn(&self) -> Option<&Row> {
        self.net.list.selected().and_then(|i| self.net.rows.get(i))
    }

    /// The listed process holding the selected socket.
    pub(crate) fn conn_process(&self) -> Option<&ProcRow> {
        let (pid, start) = self.selected_conn()?.conn.owner?;
        (self.proc_rows.iter()).find(|p| p.pid == pid && p.start == start)
    }

    pub(crate) fn sort_net(&mut self, i: usize) {
        let Some(&col) = self.net.cols.get(i) else {
            return;
        };
        let ascending = match self.net.sort {
            (old, asc) if old == col => !asc,
            _ => !col.figure(),
        };
        self.net.sort = (col, ascending);
        self.net.list.view.sort = Some((i, ascending));
        self.refresh_net();
    }

    pub(crate) fn set_net_options(&mut self, options: Options) {
        self.net.options = options;
        self.refresh_net();
        self.persist();
    }

    /// Drops the Remote Host lookups not made yet once the column or the page is gone.
    pub(crate) fn follow_hosts(&mut self) {
        if self.page() != Page::Networking || !self.net.cols.contains(&Col::RemoteHost) {
            self.net.hosts.stop();
        }
    }

    /// Takes the host names the resolver posted, showing them while the page shows.
    pub(crate) fn host_msgs(&mut self) {
        if self.net.hosts.take(Instant::now()) && self.page() == Page::Networking {
            self.refresh_net();
        }
    }

    pub(crate) fn open_net_menu(&mut self, x: i32, y: i32, ctx: &Ctx, by_keyboard: bool) -> Reply {
        if self.selected_conn().is_none() {
            return Reply::none();
        }
        let live = self.conn_process().is_some();
        let row =
            |label: String, act: Act| (MenuItem::item(&label).enabled(live), live.then_some(act));
        let rows = vec![
            row(tr!("menu-go-to-process"), Act::GoToProcess),
            row(tr!("menu-details"), Act::Details),
        ];
        self.popup = repriseapp::ctxmenu::Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }
}

#[cfg(test)]
pub(crate) mod tests;
