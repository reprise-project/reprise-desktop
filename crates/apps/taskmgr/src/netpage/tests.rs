use std::collections::HashMap;

use repriseapp::{App as _, MAIN};

use super::*;
use crate::apptree::Col as TreeCol;
use crate::sample::Snapshot;
use crate::selectcols::PickCol;
use crate::sockets::{ProcNet, Socket, TcpInfo};
use crate::tests::{alt, click_row, ctx, loaded, open, pick_columns, tick_columns};
use crate::{Page, columns, worker};

fn conn(owner: Option<Key>, proto: Proto, local: &str, remote: &str, state: State) -> Conn {
    Conn {
        socket: Socket {
            proto,
            local: local.parse().unwrap(),
            remote: remote.parse().unwrap(),
            state,
            inode: 0,
            uid: 1000,
            recv_queue: 0,
            send_queue: 0,
            tcp: (proto == Proto::Tcp).then(TcpInfo::default),
        },
        owner,
        sent_rate: None,
        recv_rate: None,
    }
}

const ARK: Key = (41, 141);
const NOTEPAD: Key = (40, 140);
const HELPER: Key = (42, 142);

/// The sockets [`crate::tests::snapshot`]'s processes hold: Ark's download, Notepad's UDP
/// socket, the helper's loopback connection, and root's SSH listener and session.
pub(crate) fn net() -> Net {
    let mut download = conn(
        Some(ARK),
        Proto::Tcp,
        "192.0.2.20:51522",
        "198.51.100.7:443",
        State::Established,
    );
    download.socket.inode = 7001;
    download.socket.tcp = Some(TcpInfo {
        bytes_sent: 12_288,
        bytes_received: 3 << 20,
        rtt_us: 24_000,
        retransmits: 2,
    });
    download.sent_rate = Some(2048);
    download.recv_rate = Some(65_536);
    let mut ssh = conn(
        None,
        Proto::Tcp,
        "192.0.2.20:22",
        "192.0.2.5:50000",
        State::Established,
    );
    ssh.socket.inode = 9001;
    ssh.socket.tcp = Some(TcpInfo {
        bytes_sent: 40_960,
        bytes_received: 8192,
        ..TcpInfo::default()
    });
    ssh.sent_rate = Some(0);
    ssh.recv_rate = Some(0);
    Net {
        conns: vec![
            download,
            conn(
                Some(NOTEPAD),
                Proto::Udp,
                "0.0.0.0:5353",
                "0.0.0.0:0",
                State::Close,
            ),
            conn(
                Some(HELPER),
                Proto::Tcp,
                "127.0.0.1:631",
                "127.0.0.1:40000",
                State::Established,
            ),
            Conn {
                socket: Socket {
                    inode: 9002,
                    ..conn(None, Proto::Tcp, "0.0.0.0:22", "0.0.0.0:0", State::Listen).socket
                },
                ..conn(None, Proto::Tcp, "0.0.0.0:22", "0.0.0.0:0", State::Listen)
            },
            ssh,
        ],
        procs: HashMap::from([
            (
                ARK,
                ProcNet {
                    sockets: 1,
                    tcp_in: 65_536,
                    tcp_out: 2048,
                },
            ),
            (
                NOTEPAD,
                ProcNet {
                    sockets: 1,
                    ..ProcNet::default()
                },
            ),
            (
                HELPER,
                ProcNet {
                    sockets: 1,
                    ..ProcNet::default()
                },
            ),
        ]),
    }
}

/// `s` with [`net`]'s sockets, each process's totals on its row as the sampler sets them.
pub(crate) fn with_net(mut s: Snapshot) -> Snapshot {
    let n = net();
    for p in &mut s.procs {
        p.net = n.procs.get(&(p.pid, p.start)).copied();
    }
    s.net = Some(n);
    s
}

fn names() -> impl Fn(Key) -> Option<String> {
    |k| {
        Some(match k {
            ARK => "ark".into(),
            NOTEPAD => "notepad".into(),
            HELPER => "helper".into(),
            _ => return None,
        })
    }
}

fn no_hosts(_: std::net::IpAddr) -> Option<String> {
    None
}

fn cells(rows: &[Row], col: Col) -> Vec<String> {
    rows.iter().map(|r| r.text(col)).collect()
}

#[test]
fn a_socket_row_reads_its_process_addresses_state_and_traffic() {
    let host =
        |ip: std::net::IpAddr| (ip.to_string() == "198.51.100.7").then(|| "cdn.example.net".into());
    let (rows, groups) = rows(
        &net(),
        names(),
        host,
        Options::default(),
        (Col::Process, true),
    );
    assert!(groups.is_empty());
    let ark = &rows[0];
    let got: Vec<String> = Col::ALL.iter().map(|&c| ark.text(c)).collect();
    assert_eq!(
        got,
        [
            "ark",
            "41",
            "TCP",
            "192.0.2.20:51522",
            "198.51.100.7:443",
            "cdn.example.net",
            "Established",
            "2 KB/s",
            "64 KB/s",
            "12 K",
            "3,072 K",
            "24.0 ms",
            "2",
            "0",
            "0"
        ]
    );
    let udp = rows
        .iter()
        .find(|r| r.conn.socket.proto == Proto::Udp)
        .unwrap();
    assert_eq!(
        udp.text(Col::Remote),
        "",
        "a listening socket has no remote end"
    );
    assert_eq!(udp.text(Col::State), "", "UDP has no state");
    assert_eq!(udp.text(Col::Rtt), "", "nor a round trip");
    let listener = (rows.iter())
        .find(|r| r.conn.socket.state == State::Listen)
        .unwrap();
    assert_eq!(
        [Col::Rtt, Col::SendQueue].map(|c| listener.text(c)),
        ["", ""],
        "a TCP listener has no peer and queues no bytes"
    );
    assert_eq!(udp.text(Col::SentRate), "", "UDP keeps no byte counts");
    assert_eq!(
        cells(&rows, Col::Process)[3..],
        ["Unknown", "Unknown"],
        "a socket whose process cannot be read sorts last"
    );
    let gone = Row {
        conn: conn(
            None,
            Proto::Tcp,
            "192.0.2.20:51000",
            "198.51.100.7:443",
            State::TimeWait,
        ),
        name: None,
        host: None,
        host_key: None,
    };
    assert_eq!(
        gone.text(Col::Process),
        "",
        "no process holds a TIME_WAIT socket"
    );
}

#[test]
fn hide_listening_and_hide_loopback_leave_those_sockets_out() {
    let opt = Options {
        hide_listening: true,
        ..Options::default()
    };
    let (shown, _) = rows(&net(), names(), no_hosts, opt, (Col::Local, true));
    assert_eq!(
        cells(&shown, Col::Local),
        ["127.0.0.1:631", "192.0.2.20:22", "192.0.2.20:51522"]
    );
    let opt = Options {
        hide_loopback: true,
        ..Options::default()
    };
    let (shown, _) = rows(&net(), names(), no_hosts, opt, (Col::Local, true));
    assert!(!shown.iter().any(|r| r.text(Col::Local) == "127.0.0.1:631"));
    assert_eq!(
        shown.len(),
        4,
        "a listener on every address is not loopback"
    );
}

#[test]
fn grouped_rows_sit_under_their_process_sorted_within_it() {
    let opt = Options {
        group: true,
        ..Options::default()
    };
    let (rows, groups) = rows(&net(), names(), no_hosts, opt, (Col::Local, false));
    let titles: Vec<(&str, usize)> = groups.iter().map(|g| (g.title.as_str(), g.first)).collect();
    assert_eq!(
        titles,
        [
            ("ark (PID 41)", 0),
            ("helper (PID 42)", 1),
            ("notepad (PID 40)", 2),
            ("Unknown", 3)
        ]
    );
    assert_eq!(
        cells(&rows[3..], Col::Local),
        ["192.0.2.20:22", "0.0.0.0:22"],
        "within a group, the column's order"
    );
}

#[test]
fn closed_connections_group_after_the_unknown_process() {
    let mut n = net();
    n.conns.push(conn(
        None,
        Proto::Tcp,
        "192.0.2.20:51000",
        "198.51.100.7:443",
        State::TimeWait,
    ));
    let opt = Options {
        group: true,
        ..Options::default()
    };
    let (_, groups) = rows(&n, names(), no_hosts, opt, (Col::Local, true));
    let titles: Vec<(&str, usize)> = groups.iter().map(|g| (g.title.as_str(), g.first)).collect();
    assert_eq!(titles[3..], [("Unknown", 3), ("No process", 5)]);
}

#[test]
fn a_hidden_page_builds_its_rows_only_once_shown() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    assert!(t.net.rows.is_empty());
    open(&mut t, &mut ctx, Page::Networking);
    assert_eq!(t.net.rows.len(), 5);
}

#[test]
fn a_process_is_named_with_its_role() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let mut s = with_net(crate::tests::snapshot());
    let ark = s.procs.iter_mut().find(|p| p.pid == ARK.0).unwrap();
    ark.role = Some(crate::roles::Role::Renderer);
    t.take(s, &mut ctx);
    open(&mut t, &mut ctx, Page::Networking);
    assert_eq!(t.net.rows[0].text(Col::Process), "ark: renderer");
}

#[test]
fn a_figure_title_sorts_largest_first() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    open(&mut t, &mut ctx, Page::Networking);
    let i = t.net.cols.iter().position(|&c| c == Col::Received).unwrap();
    t.sort_net(i);
    assert_eq!(t.net.rows[0].text(Col::Received), "3,072 K");
    t.sort_net(i);
    assert_eq!(t.net.rows.last().unwrap().text(Col::Received), "3,072 K");
}

#[test]
fn a_listener_s_backlog_sorts_with_the_blanks_and_named_hosts_come_first() {
    let mut n = net();
    for c in &mut n.conns {
        c.socket.send_queue = match c.socket.state {
            State::Listen => 4096,
            _ if c.owner == Some(ARK) => 100,
            _ => 0,
        };
    }
    let (by_queue, _) = rows(
        &n,
        names(),
        no_hosts,
        Options::default(),
        (Col::SendQueue, false),
    );
    assert_eq!(
        by_queue[0].text(Col::SendQueue),
        "100",
        "not a listener's 4,096"
    );
    let host = |ip: std::net::IpAddr| (ip.to_string() == "192.0.2.5").then(|| "Desk".into());
    let (rows, _) = rows(
        &n,
        names(),
        host,
        Options::default(),
        (Col::RemoteHost, true),
    );
    assert_eq!(
        rows[0].text(Col::RemoteHost),
        "Desk",
        "blanks after the names"
    );
}

#[test]
fn the_networking_page_reads_sockets_only_while_it_shows() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let (tx, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle {
        tx,
        rx: std::sync::mpsc::channel().1,
    });
    let net = |rx: &std::sync::mpsc::Receiver<worker::Cmd>| -> Vec<bool> {
        (rx.try_iter())
            .filter_map(|c| match c {
                worker::Cmd::Net(on) => Some(on),
                _ => None,
            })
            .collect()
    };
    open(&mut t, &mut ctx, Page::Networking);
    assert_eq!(net(&rx), [true]);
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    assert_eq!(t.net.rows.len(), 5);
    open(&mut t, &mut ctx, Page::Processes);
    assert_eq!(net(&rx), [false]);
    pick_columns(&mut t, &mut ctx, &["tcp_in"]);
    assert_eq!(
        net(&rx).last(),
        Some(&true),
        "a socket column reads them too"
    );
}

#[test]
fn the_check_boxes_filter_and_group_the_list() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    open(&mut t, &mut ctx, Page::Networking);
    t.event(MAIN, alt('l'), &mut ctx);
    assert!(t.net.options.hide_listening);
    assert_eq!(t.net.rows.len(), 3);
    t.event(MAIN, alt('g'), &mut ctx);
    assert_eq!(t.net.list.view.groups.len(), 3);
    t.event(MAIN, alt('b'), &mut ctx);
    assert_eq!(t.net.rows.len(), 2);
}

#[test]
fn go_to_process_selects_the_socket_s_process_and_greys_for_an_unknown_one() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    open(&mut t, &mut ctx, Page::Networking);
    let unknown = t.net.rows.iter().position(|r| r.name.is_none()).unwrap();
    click_row(&mut t, &mut ctx, unknown);
    assert_eq!(t.conn_process().map(|p| p.pid), None);
    click_row(&mut t, &mut ctx, 0);
    assert_eq!(t.selected_conn().unwrap().name.as_deref(), Some("ark"));
    t.event(
        MAIN,
        crate::tests::key(reprisekit::textedit::keysym::MENU),
        &mut ctx,
    );
    assert!(t.popup.is_some(), "the menu key opens the row's menu");
    t.event(
        MAIN,
        crate::tests::key(reprisekit::textedit::keysym::RETURN),
        &mut ctx,
    );
    assert_eq!(t.page(), Page::Processes);
    assert_eq!(t.selected_proc().map(|p| p.pid), Some(41));
}

#[test]
fn details_opens_the_sheet_of_the_socket_s_process() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    open(&mut t, &mut ctx, Page::Networking);
    click_row(&mut t, &mut ctx, 0);
    t.act(crate::Act::Details);
    assert_eq!(t.details.iter().map(|s| s.key).collect::<Vec<_>>(), [ARK]);
}

#[test]
fn the_socket_columns_show_each_own_process_s_sockets_and_tcp_rates() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    pick_columns(&mut t, &mut ctx, &["connections", "tcp_in", "tcp_out"]);
    let ark = t.proc_rows.iter().find(|p| p.pid == 41).unwrap();
    let cell = |c| columns::text(c, ark);
    assert_eq!(
        [
            cell(columns::Column::Connections),
            cell(columns::Column::TcpIn),
            cell(columns::Column::TcpOut)
        ],
        ["1", "64 KB/s", "2 KB/s"]
    );
    let root = (t.snap.procs.iter()).find(|p| p.pid == 1).unwrap();
    assert_eq!(
        columns::text(columns::Column::Connections, root),
        "",
        "an unreadable process shows blank"
    );
}

#[test]
fn the_applications_socket_columns_add_up_a_program_s_processes() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let (tx, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle {
        tx,
        rx: std::sync::mpsc::channel().1,
    });
    let cols = [TreeCol::Connections, TreeCol::TcpIn, TreeCol::TcpOut];
    tick_columns(&mut t, &mut ctx, &cols.map(PickCol::App));
    let net = rx.try_iter().filter_map(|c| match c {
        worker::Cmd::Net(on) => Some(on),
        _ => None,
    });
    assert_eq!(net.last(), Some(true), "a socket column reads them");
    t.take(with_net(crate::tests::snapshot()), &mut ctx);
    let ark = t.lines.iter().find(|l| l.name == "Ark").unwrap();
    assert_eq!(
        cols.map(|c| ark.cell(c)),
        ["2", "64 KB/s", "2 KB/s"],
        "Ark's own socket and its helper's"
    );
    let mystery = t.lines.iter().find(|l| l.name == "mystery").unwrap();
    assert_eq!(
        mystery.cell(TreeCol::Connections),
        "",
        "a program with no process read shows blank"
    );
}
