//! The `.bin` files are `sock_diag` dumps taken in a network namespace holding a TCP listener on
//! 127.0.0.1:8080 with one connection to it (1000 bytes out, 300 back), the same on [::1]:8443
//! (50 bytes out), a UDP socket on 127.0.0.1:5353 with one connected to it, and one on [::]:5355.

use std::cell::RefCell;
use std::os::unix::fs::symlink;
use std::time::Duration;

use super::*;

/// The sequence number the dumps were asked with.
const SEQ: u32 = 7;

fn parsed(buf: &[u8], proto: Proto) -> Vec<Socket> {
    let mut out = Vec::new();
    assert_eq!(parse(buf, proto, SEQ, &mut out).unwrap(), Parsed::Done);
    out
}

fn addr(s: &str) -> SocketAddr {
    s.parse().unwrap()
}

#[test]
fn a_tcp_dump_gives_each_socket_with_its_addresses_state_inode_and_byte_counts() {
    let got = parsed(include_bytes!("tcp4.bin"), Proto::Tcp);
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].local, addr("127.0.0.1:8080"));
    assert_eq!(got[0].remote, addr("0.0.0.0:0"));
    assert_eq!(got[0].state, State::Listen);
    assert!(got[0].listening() && got[0].loopback());
    assert_eq!(got[0].inode, 3_611_889);
    let client = &got[2];
    assert_eq!(
        (client.local, client.remote, client.state),
        (
            addr("127.0.0.1:60804"),
            addr("127.0.0.1:8080"),
            State::Established
        )
    );
    assert_eq!(client.inode, 3_611_890);
    assert_eq!(client.uid, 0);
    let t = client.tcp.unwrap();
    assert_eq!((t.bytes_sent, t.bytes_received), (1000, 300));
    assert_eq!((t.rtt_us, t.retransmits), (15, 0));
    let server = got[1].tcp.unwrap();
    assert_eq!((server.bytes_sent, server.bytes_received), (300, 1000));
    assert!(!client.listening());
}

#[test]
fn an_ipv6_dump_gives_v6_addresses() {
    let got = parsed(include_bytes!("tcp6.bin"), Proto::Tcp);
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].local, addr("[::1]:8443"));
    assert_eq!(got[0].state, State::Listen);
    assert_eq!(got[2].remote, addr("[::1]:8443"));
    assert_eq!(got[2].tcp.unwrap().bytes_sent, 50);
}

#[test]
fn udp_sockets_carry_no_byte_counts_and_an_unconnected_one_counts_as_listening() {
    let got = parsed(include_bytes!("udp4.bin"), Proto::Udp);
    assert_eq!(got.len(), 2);
    assert_eq!(
        (got[0].local, got[0].state),
        (addr("127.0.0.1:5353"), State::Close)
    );
    assert!(got[0].listening());
    assert_eq!(got[1].remote, addr("127.0.0.1:5353"));
    assert_eq!(got[1].state, State::Established);
    assert!(!got[1].listening());
    assert!(got.iter().all(|s| s.tcp.is_none()));
    let v6 = parsed(include_bytes!("udp6.bin"), Proto::Udp);
    assert_eq!(v6[0].local, addr("[::]:5355"));
    assert!(
        !v6[0].loopback(),
        "a socket on every address is not loopback only"
    );
}

#[test]
fn a_dump_split_across_datagrams_asks_for_more_and_an_error_gives_its_errno() {
    let buf = include_bytes!("tcp4.bin");
    let done = buf.len() - 20;
    let mut out = Vec::new();
    assert_eq!(
        parse(&buf[..done], Proto::Tcp, SEQ, &mut out).unwrap(),
        Parsed::More
    );
    assert_eq!(out.len(), 3);
    let mut err = Vec::new();
    err.extend_from_slice(&36u32.to_ne_bytes());
    err.extend_from_slice(&NLMSG_ERROR.to_ne_bytes());
    err.extend_from_slice(&[0; 2]);
    err.extend_from_slice(&SEQ.to_ne_bytes());
    err.extend_from_slice(&[0; 4]);
    err.extend_from_slice(&(-libc::ENOENT).to_ne_bytes());
    err.extend_from_slice(&[0; 16]);
    let e = parse(&err, Proto::Udp, SEQ, &mut out).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::ENOENT));
}

#[test]
fn a_request_asks_sock_diag_to_dump_every_state_with_tcp_info() {
    let r = request(libc::AF_INET6 as u8, Proto::Tcp, 9);
    assert_eq!(r.len(), 72);
    assert_eq!(u32_at(&r, 0), 72);
    assert_eq!(u16::from_ne_bytes([r[4], r[5]]), 20);
    assert_eq!(u16::from_ne_bytes([r[6], r[7]]), 0x301);
    assert_eq!(u32_at(&r, 8), 9);
    assert_eq!(&r[16..20], &[libc::AF_INET6 as u8, 6, 2, 0]);
    assert_eq!(u32_at(&r, 20), u32::MAX);
}

#[test]
fn an_fd_link_names_its_socket_inode() {
    assert_eq!(socket_inode(b"socket:[3611890]"), Some(3_611_890));
    assert_eq!(socket_inode(b"pipe:[12]"), None);
    assert_eq!(socket_inode(b"/dev/null"), None);
}

/// A `/proc` with each process's fd links.
fn proc_root(procs: &[(i32, Option<&[u64]>)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for &(pid, socks) in procs {
        let p = dir.path().join(pid.to_string());
        std::fs::create_dir(&p).unwrap();
        if let Some(socks) = socks {
            set_fds(&p, socks);
        }
    }
    dir
}

fn set_fds(proc_dir: &Path, socks: &[u64]) {
    let fd = proc_dir.join("fd");
    let _ = std::fs::remove_dir_all(&fd);
    std::fs::create_dir(&fd).unwrap();
    symlink("/dev/null", fd.join("0")).unwrap();
    for (i, s) in socks.iter().enumerate() {
        symlink(format!("socket:[{s}]"), fd.join((i + 3).to_string())).unwrap();
    }
}

const UID: u32 = 1000;

/// Sockets of our own uid.
fn own(inodes: &[u64]) -> Vec<(u64, u32)> {
    inodes.iter().map(|&i| (i, UID)).collect()
}

#[test]
fn each_socket_is_named_by_the_readable_process_holding_it() {
    let root = proc_root(&[(10, Some(&[100, 101])), (11, None), (12, Some(&[]))]);
    let mut o = Owners::new(root.path(), Some(UID));
    let procs = [(10, 5), (11, 6), (12, 7)];
    let got = o.read(&procs, &own(&[100, 101, 200]), &HashMap::new());
    assert_eq!(got.get(&100), Some(&(10, 5)));
    assert_eq!(got.get(&101), Some(&(10, 5)));
    assert_eq!(got.get(&200), None, "another user's socket has no process");
    assert!(o.readable((10, 5)) && o.readable((12, 7)) && !o.readable((11, 6)));
}

#[test]
fn a_process_is_read_again_only_when_a_socket_is_new() {
    let root = proc_root(&[(10, Some(&[100])), (12, Some(&[]))]);
    let mut o = Owners::new(root.path(), Some(UID));
    let procs = [(10, 5), (12, 7)];
    o.read(&procs, &own(&[100]), &HashMap::new());
    set_fds(&root.path().join("12"), &[300]);
    std::fs::remove_dir_all(root.path().join("10").join("fd")).unwrap();
    let got = o.read(&procs, &own(&[100]), &HashMap::new());
    assert_eq!(
        got.get(&100),
        Some(&(10, 5)),
        "no new socket: nothing is read again"
    );
    let got = o.read(&procs, &own(&[100, 300]), &HashMap::new());
    assert_eq!(
        got.get(&300),
        Some(&(12, 7)),
        "a new socket reads the processes again"
    );
}

#[test]
fn a_reused_pid_is_a_new_process() {
    let root = proc_root(&[(10, Some(&[100]))]);
    let mut o = Owners::new(root.path(), Some(UID));
    o.read(&[(10, 5)], &own(&[100]), &HashMap::new());
    set_fds(&root.path().join("10"), &[400]);
    let got = o.read(&[(10, 9)], &own(&[400]), &HashMap::new());
    assert_eq!(got.get(&400), Some(&(10, 9)));
    assert_eq!(got.get(&100), None);
}

thread_local! {
    static LISTED: RefCell<Vec<Socket>> = const { RefCell::new(Vec::new()) };
}

fn tcp(inode: u64, sent: u64, received: u64) -> Socket {
    Socket {
        proto: Proto::Tcp,
        local: addr("10.0.0.2:50000"),
        remote: addr("10.0.0.1:443"),
        state: State::Established,
        inode,
        uid: UID,
        recv_queue: 0,
        send_queue: 0,
        tcp: Some(TcpInfo {
            bytes_sent: sent,
            bytes_received: received,
            ..TcpInfo::default()
        }),
    }
}

#[test]
fn rates_come_from_the_byte_counts_between_readings_and_sum_per_process() {
    let root = proc_root(&[(10, Some(&[100, 101, 102]))]);
    let mut r = Reader::new(root.path(), Some(UID), || {
        Ok(LISTED.with_borrow(Clone::clone))
    });
    let udp = Socket {
        proto: Proto::Udp,
        tcp: None,
        ..tcp(102, 0, 0)
    };
    LISTED.set(vec![tcp(100, 1000, 5000), tcp(101, 0, 0), udp.clone()]);
    let t0 = Instant::now();
    let first = r.read(t0, &[(10, 1)], |_| HashMap::new());
    assert_eq!(first.conns[0].sent_rate, None, "no rate on a first reading");
    assert_eq!(first.procs[&(10, 1)].sockets, 3);
    LISTED.set(vec![tcp(100, 3000, 9000), tcp(101, 200, 0), udp]);
    let second = r.read(t0 + Duration::from_secs(2), &[(10, 1)], |_| HashMap::new());
    let c = &second.conns[0];
    assert_eq!((c.sent_rate, c.recv_rate), (Some(1000), Some(2000)));
    assert_eq!(c.owner, Some((10, 1)));
    assert_eq!(second.conns[2].sent_rate, None, "UDP keeps no counts");
    assert_eq!(
        second.procs[&(10, 1)],
        ProcNet {
            sockets: 3,
            tcp_in: 2000,
            tcp_out: 1100
        }
    );
}

#[test]
fn sockets_no_readable_process_holds_are_named_by_the_helper() {
    let root = proc_root(&[(10, Some(&[100]))]);
    let mut r = Reader::new(root.path(), Some(UID), || {
        Ok(LISTED.with_borrow(Clone::clone))
    });
    let roots = Socket {
        uid: 0,
        ..tcp(200, 0, 0)
    };
    LISTED.set(vec![tcp(100, 0, 0), roots, tcp(0, 0, 0)]);
    let mut asked = Vec::new();
    let net = r.read(Instant::now(), &[(10, 1), (20, 2)], |unnamed| {
        asked = unnamed.to_vec();
        HashMap::from([(200, (20, 2))])
    });
    assert_eq!(asked, [200], "only the socket no readable process holds");
    let owners: Vec<Option<Key>> = net.conns.iter().map(|c| c.owner).collect();
    assert_eq!(owners, [Some((10, 1)), Some((20, 2)), None]);
    assert!(
        !net.procs.contains_key(&(20, 2)),
        "a process the user cannot read has no socket totals"
    );
}

#[test]
fn a_reply_to_another_request_is_skipped() {
    let mut out = Vec::new();
    let got = parse(include_bytes!("tcp4.bin"), Proto::Tcp, SEQ + 1, &mut out).unwrap();
    assert_eq!(got, Parsed::More, "its NLMSG_DONE ends no dump");
    assert!(out.is_empty());
}

#[test]
fn an_ipv6_link_local_address_keeps_its_interface() {
    let buf = include_bytes!("tcp6.bin");
    let len = u32_at(buf, 0) as usize;
    let mut m = buf[NLMSG_HDR..len].to_vec();
    let link_local: Ipv6Addr = "fe80::1".parse().unwrap();
    m[8..24].copy_from_slice(&link_local.octets());
    m[40..44].copy_from_slice(&3u32.to_ne_bytes());
    let s = diag_msg(&m, Proto::Tcp).unwrap();
    assert_eq!(s.local.to_string(), "[fe80::1%3]:8443");
    assert_eq!(
        s.remote.to_string(),
        "[::]:0",
        "an address off the link has no interface"
    );
}

#[test]
fn tcp_info_from_an_older_kernel_takes_the_acknowledged_bytes_as_sent() {
    let mut b = vec![0u8; 232];
    b[68..72].copy_from_slice(&900u32.to_ne_bytes());
    b[120..128].copy_from_slice(&111u64.to_ne_bytes());
    b[128..136].copy_from_slice(&222u64.to_ne_bytes());
    b[200..208].copy_from_slice(&333u64.to_ne_bytes());
    let got = |len: usize| tcp_info(&b[..len]).map(|t| (t.bytes_sent, t.bytes_received));
    assert_eq!(got(232), Some((333, 222)), "a newer kernel's longer struct");
    assert_eq!(got(160), Some((111, 222)), "before bytes_sent: bytes_acked");
    assert_eq!(got(120), None, "before bytes_received: no counts");
    assert_eq!(tcp_info(&b[..160]).unwrap().rtt_us, 900);
}

#[test]
fn another_user_s_socket_reads_no_process_again() {
    let root = proc_root(&[(10, Some(&[])), (11, Some(&[]))]);
    let mut o = Owners::new(root.path(), Some(UID));
    let procs = [(10, 5), (11, 6)];
    o.read(&procs, &[], &HashMap::new());
    set_fds(&root.path().join("11"), &[300]);
    let got = o.read(&procs, &[(300, 0)], &HashMap::new());
    assert_eq!(got.get(&300), None, "root's socket starts no pass");
    let got = o.read(&procs, &[(300, 0), (301, UID)], &HashMap::new());
    assert_eq!(got.get(&300), Some(&(11, 6)), "our own socket does");
}

/// Processes 1 to 10, each started at its pid, holding no sockets, all seen once; budget 4.
fn ten(root: &tempfile::TempDir) -> (Owners, Vec<Key>) {
    let procs: Vec<Key> = (1..=10).map(|pid| (pid, pid as u64)).collect();
    for k in &procs {
        let p = root.path().join(k.0.to_string());
        std::fs::create_dir_all(&p).unwrap();
        set_fds(&p, &[]);
    }
    let mut o = Owners::new(root.path(), Some(UID));
    o.budget = 4;
    o.read(&procs, &[], &HashMap::new());
    (o, procs)
}

#[test]
fn a_round_reads_its_share_of_the_budget_per_reading_and_resumes_there() {
    let root = tempfile::tempdir().unwrap();
    let (mut o, procs) = ten(&root);
    set_fds(&root.path().join("5"), &[500]);
    let found: Vec<Option<Key>> = (0..2)
        .map(|_| {
            o.read(&procs, &own(&[500]), &HashMap::new())
                .get(&500)
                .copied()
        })
        .collect();
    assert_eq!(found, [None, Some((5, 5))], "1 to 3, then 4 and 5");
}

#[test]
fn a_known_process_s_new_socket_is_found_at_once_mid_round() {
    let root = tempfile::tempdir().unwrap();
    let (mut o, procs) = ten(&root);
    o.read(&procs, &own(&[900]), &HashMap::new());
    assert!(!o.round.is_empty(), "a round is under way");
    set_fds(&root.path().join("10"), &[500]);
    let got = o.read(&procs, &own(&[900, 500]), &HashMap::new());
    assert_eq!(
        got.get(&500),
        Some(&(10, 10)),
        "the newest process is read first"
    );
}

#[test]
fn a_process_s_first_socket_is_found_at_once_beside_busier_ones() {
    let root = tempfile::tempdir().unwrap();
    let procs: Vec<Key> = (1..=8).map(|pid| (pid, pid as u64)).collect();
    for &(pid, _) in &procs {
        let p = root.path().join(pid.to_string());
        std::fs::create_dir(&p).unwrap();
        let socks: &[u64] = if pid <= 6 { &[100 + pid as u64] } else { &[] };
        set_fds(&p, socks);
    }
    let mut o = Owners::new(root.path(), Some(UID));
    o.budget = 8;
    o.read(
        &procs,
        &own(&[101, 102, 103, 104, 105, 106]),
        &HashMap::new(),
    );
    set_fds(&root.path().join("8"), &[500]);
    let got = o.read(
        &procs,
        &own(&[101, 102, 103, 104, 105, 106, 500]),
        &HashMap::new(),
    );
    assert_eq!(
        got.get(&500),
        Some(&(8, 8)),
        "the newest process with no socket shares the likeliest reads"
    );
}

#[test]
fn a_connection_s_listener_is_found_by_its_local_address_or_port() {
    let listener = |inode, local: &str| Socket {
        local: addr(local),
        remote: addr("0.0.0.0:0"),
        state: State::Listen,
        ..tcp(inode, 0, 0)
    };
    let conn = |inode, local: &str| Socket {
        local: addr(local),
        ..tcp(inode, 0, 0)
    };
    let got = accepted(&[
        listener(1, "0.0.0.0:8765"),
        listener(2, "127.0.0.1:631"),
        listener(3, "[::]:8000"),
        conn(10, "127.0.0.1:8765"),
        conn(11, "127.0.0.1:631"),
        conn(12, "10.0.0.2:631"),
        conn(13, "127.0.0.1:8000"),
        conn(0, "127.0.0.1:8765"),
    ]);
    assert_eq!(got, HashMap::from([(10, 1), (11, 2), (13, 3)]));
}

#[test]
fn an_accepted_connection_is_looked_for_first_in_its_listener_s_process() {
    let root = tempfile::tempdir().unwrap();
    let procs: Vec<Key> = (1..=8).map(|pid| (pid, 1)).collect();
    for &(pid, _) in &procs {
        let p = root.path().join(pid.to_string());
        std::fs::create_dir(&p).unwrap();
        let socks: Vec<u64> = (0..10).map(|i| u64::from(pid as u32) * 100 + i).collect();
        set_fds(&p, if pid == 8 { &[800] } else { &socks });
    }
    let mut o = Owners::new(root.path(), Some(UID));
    o.budget = 4;
    let none = HashMap::new();
    o.read(&procs, &own(&[800]), &none);
    set_fds(&root.path().join("8"), &[800, 900]);
    let got = o.read(&procs, &own(&[800, 900]), &HashMap::from([(900, 800)]));
    assert_eq!(
        got.get(&900),
        Some(&(8, 1)),
        "the listener's process, though it holds the fewest sockets"
    );
}

#[test]
fn a_socket_is_given_up_only_once_a_whole_round_has_read_every_process() {
    let root = tempfile::tempdir().unwrap();
    let (mut o, mut procs) = ten(&root);
    set_fds(&root.path().join("9"), &[801, 802, 803]);
    o.read(&procs, &own(&[801, 802, 803]), &HashMap::new());
    o.read(&procs, &own(&[801, 802, 803, 900]), &HashMap::new());
    std::fs::create_dir(root.path().join("11")).unwrap();
    set_fds(&root.path().join("11"), &[]);
    // An old start, so only the round reads it: the likeliest share goes to 9.
    procs.push((11, 0));
    o.read(&procs, &own(&[801, 802, 803, 900]), &HashMap::new());
    set_fds(&root.path().join("11"), &[500]);
    let found = (0..8).find(|_| {
        o.read(&procs, &own(&[801, 802, 803, 900, 500]), &HashMap::new())
            .contains_key(&500)
    });
    assert!(found.is_some(), "never given up before process 11 was read");
}

#[test]
fn a_socket_no_readable_process_holds_is_looked_for_less_and_less_often() {
    let root = proc_root(&[(10, Some(&[]))]);
    let mut o = Owners::new(root.path(), Some(UID));
    o.retry = 2;
    let waits: Vec<u64> = (0..40)
        .filter_map(|_| {
            o.read(&[(10, 5)], &own(&[600]), &HashMap::new());
            o.given_up.get(&600).map(|&(_, w)| w)
        })
        .collect::<Vec<_>>()
        .into_iter()
        .fold(Vec::new(), |mut v, w| {
            if v.last() != Some(&w) {
                v.push(w);
            }
            v
        });
    assert_eq!(
        waits,
        [2, 4, 8, 16, 32],
        "doubling up to 16 times the first wait"
    );
}

#[test]
fn an_unfound_socket_and_an_unreadable_process_are_tried_again_later() {
    let root = proc_root(&[(10, Some(&[])), (11, None)]);
    let mut o = Owners::new(root.path(), Some(UID));
    o.retry = 3;
    let procs = [(10, 5), (11, 6)];
    o.read(&procs, &[], &HashMap::new());
    assert_eq!(
        o.read(&procs, &own(&[600]), &HashMap::new()).get(&600),
        None
    );
    set_fds(&root.path().join("11"), &[600]);
    let found: Vec<Option<Key>> = (0..3)
        .map(|_| {
            o.read(&procs, &own(&[600]), &HashMap::new())
                .get(&600)
                .copied()
        })
        .collect();
    assert_eq!(found, [None, None, Some((11, 6))]);
    assert!(o.readable((11, 6)));
}

#[test]
fn a_shared_socket_belongs_to_the_lowest_pid() {
    let root = proc_root(&[(30, Some(&[700])), (20, Some(&[700])), (40, Some(&[700]))]);
    let mut o = Owners::new(root.path(), Some(UID));
    let got = o.read(&[(30, 1), (20, 1), (40, 1)], &own(&[700]), &HashMap::new());
    assert_eq!(got.get(&700), Some(&(20, 1)));
}

#[test]
fn a_reading_turned_back_on_starts_without_rates() {
    let root = proc_root(&[]);
    let mut r = Reader::new(root.path(), Some(UID), || {
        Ok(LISTED.with_borrow(Clone::clone))
    });
    LISTED.set(vec![tcp(100, 0, 0)]);
    let t0 = Instant::now();
    r.read(t0, &[], |_| HashMap::new());
    r.forget_rates();
    LISTED.set(vec![tcp(100, 6000, 6000)]);
    let later = r.read(t0 + Duration::from_secs(600), &[], |_| HashMap::new());
    assert_eq!(later.conns[0].sent_rate, None);
}
