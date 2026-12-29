//! The Networking page on [`TaskMgr`]: a row per TCP or UDP socket of the last [`Net`] reading,
//! with the process holding it.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::time::Instant;

use repriseapp::detailslist::List;
use reprisekit::controls::listview::{self, Group};
use reprisekit::controls::menu::MenuItem;
use reprisekit::tr;
use serde::{Deserialize, Serialize};

use crate::apptree::role_name;
use crate::columns::Kind::{Figure, Id, Text};
use crate::columns::{self, Cols, Shown, Spec, rate_text};
use crate::resolve::{self, Hosts};
use crate::sample::Key;
use crate::sample::ProcRow;
use crate::sockets::{Conn, Net, Proto, State};
use crate::{Act, Page, TaskMgr, count_text, kb_text};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

/// Process takes at least its width and fills what the others leave.
impl Cols for Col {
    const SPECS: &'static [Spec<Self>] = &[
        Spec::new(Self::Process, "process", 100, Text, || tr!("col-net-process")).shown(),
        Spec::new(Self::Pid, "pid", 48, Id, || tr!("col-pid")).shown(),
        Spec::new(Self::Protocol, "protocol", 60, Text, || tr!("col-net-protocol")).shown(),
        Spec::new(Self::Local, "local", 130, Text, || tr!("col-net-local")).shown(),
        Spec::new(Self::Remote, "remote", 130, Text, || tr!("col-net-remote")).shown(),
        Spec::new(Self::RemoteHost, "remote_host", 130, Text, || tr!("col-net-remote-host")),
        Spec::new(Self::State, "state", 80, Text, || tr!("details-col-state")).shown(),
        Spec::new(Self::SentRate, "sent_rate", 72, Figure, || tr!("col-net-sent-rate")).shown(),
        Spec::new(Self::ReceivedRate, "received_rate", 72, Figure, || tr!("col-net-received-rate"))
            .shown(),
        Spec::new(Self::Sent, "sent", 72, Figure, || tr!("figure-net-tx")).shown(),
        Spec::new(Self::Received, "received", 72, Figure, || tr!("figure-net-rx")).shown(),
        Spec::new(Self::Rtt, "rtt", 72, Figure, || tr!("col-net-rtt")),
        Spec::new(Self::Retransmits, "retransmits", 80, Figure, || tr!("col-net-retransmits")),
        Spec::new(Self::SendQueue, "send_queue", 92, Figure, || tr!("col-net-send-queue")),
        Spec::new(Self::RecvQueue, "receive_queue", 92, Figure, || tr!("col-net-receive-queue")),
    ];

    /// An IPv6 address can be longer.
    fn widest(self) -> Vec<String> {
        match self {
            Self::Pid => columns::widest_pid(),
            Self::Local | Self::Remote => vec!["255.255.255.255:65535".into()],
            Self::State => {
                (1..=11).map(|s| state_text(Proto::Tcp, State::from_kernel(s))).collect()
            }
            Self::SentRate | Self::ReceivedRate => columns::widest_rate(),
            Self::Sent | Self::Received => columns::widest_amount(),
            Self::Process
            | Self::Protocol
            | Self::RemoteHost
            | Self::Rtt
            | Self::Retransmits
            | Self::SendQueue
            | Self::RecvQueue => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub conn: Conn,
    pub name: Option<String>,
    /// [`name_key`], for the sort.
    pub name_key: (u8, Option<String>),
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
            Col::Sent => tcp.map(|t| kb_text(t.bytes_sent / 1024)).unwrap_or_default(),
            Col::Received => (tcp).map(|t| kb_text(t.bytes_received / 1024)).unwrap_or_default(),
            Col::Rtt => (self.stat(col))
                .map(|us| tr!("net-rtt", ms = us as f64 / 1000.0))
                .unwrap_or_default(),
            Col::Retransmits | Col::SendQueue | Col::RecvQueue => {
                self.stat(col).map(|n| count_text(n.into())).unwrap_or_default()
            }
        }
    }

    /// Round Trip is in microseconds; None where the socket has no figure.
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
            Col::Process => self.name_key.cmp(&o.name_key),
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

    fn group(&self) -> (u8, Option<Key>) {
        (self.name_key.0, self.conn.owner)
    }
}

/// Named processes by name, then the unknown one, then sockets no process holds.
fn name_key(name: Option<&str>, inode: u64) -> (u8, Option<String>) {
    match name {
        Some(n) => (0, Some(n.to_lowercase())),
        None if inode == 0 => (2, None),
        None => (1, None),
    }
}

/// UDP has none.
fn state_text(proto: Proto, state: State) -> String {
    match proto {
        Proto::Udp => String::new(),
        Proto::Tcp => tr!("net-state", state = state.key()),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub hide_listening: bool,
    pub hide_loopback: bool,
    pub group: bool,
}

/// Grouped, the rows sort by process first and come with the groups' headings.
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
            let host = (!c.socket.listening()).then(|| host_of(c.socket.remote.ip())).flatten();
            let name = c.owner.and_then(&name_of);
            Row {
                name_key: name_key(name.as_deref(), c.socket.inode),
                name,
                host_key: host.as_deref().map(str::to_lowercase),
                host,
                conn: c.clone(),
            }
        })
        .collect();
    let (col, ascending) = sort;
    rows.sort_by(|a, b| {
        let by_owner = if opt.group {
            (&a.name_key, a.pid()).cmp(&(&b.name_key, b.pid()))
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
    pub rows: Vec<Row>,
    pub cols: Shown<Col>,
    pub options: Options,
    pub hosts: Hosts,
}

impl NetPage {
    pub fn new() -> NetPage {
        let mut list = List::new(Vec::new());
        list.view.frame = true;
        list.view.sorts = true;
        list.view.reorder = true;
        list.view.full_row = true;
        let cols = Shown::new();
        cols.show(&mut list.view);
        NetPage {
            list,
            rows: Vec::new(),
            cols,
            options: Options::default(),
            hosts: Hosts::new(resolve::reverse),
        }
    }
}

impl TaskMgr {
    /// Shows nothing until the first reading after the socket reading turned on.
    pub(crate) fn refresh_net(&mut self) {
        let none = Net::default();
        let net = self.snap.net.as_ref().unwrap_or(&none);
        let keep = self.selected_conn().map(Row::key);
        let owners: HashSet<Key> = net.conns.iter().filter_map(|c| c.owner).collect();
        let names: HashMap<Key, String> = (self.snap.procs.iter())
            .filter(|p| owners.contains(&(p.pid, p.start)))
            .map(|p| ((p.pid, p.start), role_name(p)))
            .collect();
        let name_of = |k: Key| names.get(&k).cloned();
        let mut hosts: HashMap<IpAddr, String> = HashMap::new();
        if self.net.cols.order.contains(&Col::RemoteHost) {
            let now = Instant::now();
            for c in net.conns.iter().filter(|c| !c.socket.listening()) {
                let ip = c.socket.remote.ip();
                if let Some(name) = self.net.hosts.name(ip, now) {
                    hosts.insert(ip, name.to_string());
                }
            }
        }
        let host_of = |ip: IpAddr| hosts.get(&ip).cloned();
        let (rows, groups) = rows(net, name_of, host_of, self.net.options, self.net.cols.sort);
        let mut words: HashMap<(Proto, State), [String; 2]> = HashMap::new();
        let view = &mut self.net.list.view;
        view.rows = (rows.iter())
            .map(|r| {
                let s = &r.conn.socket;
                let [protocol, state] = words
                    .entry((s.proto, s.state))
                    .or_insert_with(|| [r.text(Col::Protocol), r.text(Col::State)]);
                let cells = (self.net.cols.order.iter())
                    .map(|&c| match c {
                        Col::Protocol => protocol.clone(),
                        Col::State => state.clone(),
                        c => r.text(c),
                    })
                    .collect();
                listview::Row::new(None, cells).keyed(r.key())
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

    pub(crate) fn conn_process(&self) -> Option<&ProcRow> {
        let (pid, start) = self.selected_conn()?.conn.owner?;
        (self.snap.procs.iter()).find(|p| p.pid == pid && p.start == start)
    }

    pub(crate) fn sort_net(&mut self, i: usize) {
        self.net.cols.sort_by(i, &mut self.net.list.view);
        self.refresh_net();
        self.persist();
    }

    pub(crate) fn set_net_options(&mut self, options: Options) {
        self.net.options = options;
        self.refresh_net();
        self.persist();
    }

    /// Drops the Remote Host lookups not made yet once the column or the page is gone.
    pub(crate) fn follow_hosts(&mut self) {
        if self.page() != Page::Networking || !self.net.cols.order.contains(&Col::RemoteHost) {
            self.net.hosts.stop();
        }
    }

    pub(crate) fn host_msgs(&mut self) {
        if self.net.hosts.take(Instant::now()) && self.page() == Page::Networking {
            self.refresh_net();
        }
    }

    pub(crate) fn net_menu(&self) -> Option<Vec<(MenuItem, Option<Act>)>> {
        self.selected_conn()?;
        let live = self.conn_process().is_some();
        let row =
            |label: String, act: Act| (MenuItem::item(&label).enabled(live), live.then_some(act));
        Some(vec![
            row(tr!("menu-go-to-process"), Act::GoToProcess),
            row(tr!("menu-details"), Act::Details),
        ])
    }
}

#[cfg(test)]
pub(crate) mod tests;
