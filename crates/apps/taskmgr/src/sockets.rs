//! The machine's TCP and UDP sockets over IPv4 and IPv6, read through netlink `sock_diag` (what
//! `ss` reads), and the process holding each, found by its inode among `/proc/<pid>/fd`'s links.
//!
//! Every user's sockets are listed, with TCP's byte counts, but only processes whose `fd` folder
//! we may read are named. The kernel keeps no byte counts per UDP socket, so UDP (and QUIC over
//! it) shows addresses alone.

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Proto {
    Tcp,
    Udp,
}

/// The kernel's `TCP_*` socket state; a UDP socket is Established once connected and Close
/// otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum State {
    Established,
    SynSent,
    SynRecv,
    FinWait1,
    FinWait2,
    TimeWait,
    Close,
    CloseWait,
    LastAck,
    Listen,
    Closing,
    Other(u8),
}

impl State {
    fn from_kernel(s: u8) -> State {
        match s {
            1 => State::Established,
            2 => State::SynSent,
            3 | 12 => State::SynRecv,
            4 => State::FinWait1,
            5 => State::FinWait2,
            6 => State::TimeWait,
            7 => State::Close,
            8 => State::CloseWait,
            9 => State::LastAck,
            10 => State::Listen,
            11 => State::Closing,
            s => State::Other(s),
        }
    }

    /// The `net-state` key that words it.
    pub fn key(self) -> &'static str {
        match self {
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
        }
    }
}

/// A TCP socket's `tcp_info` figures. The byte counts run from when the connection opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TcpInfo {
    pub bytes_sent: u64,
    pub bytes_received: u64,
    /// Smoothed round-trip time, in microseconds.
    pub rtt_us: u32,
    /// Segments sent again over the connection's life.
    pub retransmits: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Socket {
    pub proto: Proto,
    pub local: SocketAddr,
    /// Port 0 on an unspecified address for a listening or unconnected socket.
    pub remote: SocketAddr,
    pub state: State,
    /// 0 for a socket no file holds any more (TIME_WAIT, a half-open connection).
    pub inode: u64,
    pub uid: u32,
    pub recv_queue: u32,
    pub send_queue: u32,
    /// None for UDP and for a TCP socket that gave no `tcp_info`.
    pub tcp: Option<TcpInfo>,
}

impl Socket {
    /// A TCP listener, or a UDP socket connected to no peer.
    pub fn listening(&self) -> bool {
        match self.proto {
            Proto::Tcp => self.state == State::Listen,
            Proto::Udp => self.remote.port() == 0,
        }
    }

    /// Both ends on this machine's loopback, or a listener bound only there.
    pub fn loopback(&self) -> bool {
        let lo = |a: &SocketAddr| a.ip().is_loopback();
        lo(&self.local) && (lo(&self.remote) || self.remote.ip().is_unspecified())
    }
}

/// Netlink's own message types and flags (`linux/netlink.h`), and `sock_diag`'s
/// (`linux/sock_diag.h`, `linux/inet_diag.h`).
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_DUMP: u16 = 0x300;
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const INET_DIAG_INFO: u16 = 2;
const NLMSG_HDR: usize = 16;
/// `struct inet_diag_msg`: family, state, timer, retrans, the 48-byte `inet_diag_sockid`, then
/// expires, rqueue, wqueue, uid and inode.
const DIAG_MSG: usize = 72;

/// A `SOCK_DIAG_BY_FAMILY` dump request for every socket of `family` (`AF_INET` or `AF_INET6`)
/// and `proto`, asking for `tcp_info`.
pub fn request(family: u8, proto: Proto, seq: u32) -> Vec<u8> {
    let ip_proto: u8 = match proto {
        Proto::Tcp => libc::IPPROTO_TCP as u8,
        Proto::Udp => libc::IPPROTO_UDP as u8,
    };
    let len = NLMSG_HDR + 56;
    let mut b = Vec::with_capacity(len);
    b.extend_from_slice(&(len as u32).to_ne_bytes());
    b.extend_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    b.extend_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
    b.extend_from_slice(&seq.to_ne_bytes());
    b.extend_from_slice(&0u32.to_ne_bytes());
    // inet_diag_req_v2: family, protocol, ext (the bit for INET_DIAG_INFO), pad, every state.
    b.extend_from_slice(&[family, ip_proto, 1 << (INET_DIAG_INFO - 1), 0]);
    b.extend_from_slice(&u32::MAX.to_ne_bytes());
    b.resize(len, 0);
    b
}

/// What a reply's datagram said beyond its sockets.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    More,
    Done,
}

/// Adds the sockets in one or more reply datagrams to `out`, skipping messages that answer
/// another request than `seq`. An `NLMSG_ERROR` gives its errno.
pub fn parse(buf: &[u8], proto: Proto, seq: u32, out: &mut Vec<Socket>) -> io::Result<Parsed> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "short sock_diag reply");
    let mut at = 0;
    while at + NLMSG_HDR <= buf.len() {
        let len = u32_at(buf, at) as usize;
        let kind = u16::from_ne_bytes([buf[at + 4], buf[at + 5]]);
        let theirs = u32_at(buf, at + 8);
        let msg = buf.get(at + NLMSG_HDR..at + len).ok_or_else(bad)?;
        at += align(len.max(NLMSG_HDR));
        if theirs != seq {
            continue;
        }
        match kind {
            NLMSG_DONE => return Ok(Parsed::Done),
            NLMSG_ERROR => {
                let errno = i32::from_ne_bytes(msg.get(..4).ok_or_else(bad)?.try_into().unwrap());
                if errno != 0 {
                    return Err(io::Error::from_raw_os_error(-errno));
                }
            }
            SOCK_DIAG_BY_FAMILY => out.push(diag_msg(msg, proto).ok_or_else(bad)?),
            _ => {}
        }
    }
    Ok(Parsed::More)
}

fn align(n: usize) -> usize {
    (n + 3) & !3
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_ne_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// One `inet_diag_msg` and its attributes.
fn diag_msg(m: &[u8], proto: Proto) -> Option<Socket> {
    if m.len() < DIAG_MSG {
        return None;
    }
    let family = i32::from(m[0]);
    let interface = u32_at(m, 40);
    let end = |port_at: usize, addr_at: usize| -> Option<SocketAddr> {
        let port = u16::from_be_bytes([m[port_at], m[port_at + 1]]);
        let raw = &m[addr_at..addr_at + 16];
        Some(match family {
            libc::AF_INET => SocketAddr::new(
                Ipv4Addr::from(<[u8; 4]>::try_from(&raw[..4]).ok()?).into(),
                port,
            ),
            libc::AF_INET6 => match Ipv6Addr::from(<[u8; 16]>::try_from(raw).ok()?) {
                ip if ip.is_unicast_link_local() => {
                    SocketAddrV6::new(ip, port, 0, interface).into()
                }
                ip => SocketAddr::new(ip.to_canonical(), port),
            },
            _ => return None,
        })
    };
    let mut s = Socket {
        proto,
        local: end(4, 8)?,
        remote: end(6, 24)?,
        state: State::from_kernel(m[1]),
        inode: u64::from(u32_at(m, 68)),
        uid: u32_at(m, 64),
        recv_queue: u32_at(m, 56),
        send_queue: u32_at(m, 60),
        tcp: None,
    };
    let mut at = DIAG_MSG;
    while at + 4 <= m.len() {
        let len = usize::from(u16::from_ne_bytes([m[at], m[at + 1]]));
        let kind = u16::from_ne_bytes([m[at + 2], m[at + 3]]);
        if len < 4 {
            break;
        }
        if kind == INET_DIAG_INFO && proto == Proto::Tcp {
            s.tcp = m.get(at + 4..at + len).and_then(tcp_info);
        }
        at += align(len);
    }
    Some(s)
}

/// `struct tcp_info`'s fields at their offsets in `linux/tcp.h`. A kernel before 4.19 gives no
/// `bytes_sent`; the bytes the peer acknowledged stand in for it.
fn tcp_info(b: &[u8]) -> Option<TcpInfo> {
    let u32_or = |at: usize| b.get(at..at + 4).map_or(0, |_| u32_at(b, at));
    Some(TcpInfo {
        bytes_sent: u64_at(b, 200).or_else(|| u64_at(b, 120))?,
        bytes_received: u64_at(b, 128)?,
        rtt_us: u32_or(68),
        retransmits: u32_or(100),
    })
}

fn diag_socket() -> io::Result<OwnedFd> {
    // SAFETY: socket takes no pointers; the descriptor it returns is owned below.
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
            libc::NETLINK_SOCK_DIAG,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fd is a fresh descriptor nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// One reply datagram into `buf`.
fn recv(fd: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        // SAFETY: buf is writable for its whole length.
        let n = unsafe {
            libc::recv(
                fd.as_raw_fd(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                libc::MSG_TRUNC,
            )
        };
        if n >= 0 {
            // With MSG_TRUNC, n is the datagram's whole length.
            return match n as usize {
                n if n > buf.len() => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "sock_diag datagram over the buffer",
                )),
                n => Ok(n),
            };
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// Adds every socket of `family` and `proto` to `out`.
fn dump(
    fd: &OwnedFd,
    buf: &mut [u8],
    family: u8,
    proto: Proto,
    seq: u32,
    out: &mut Vec<Socket>,
) -> io::Result<()> {
    let req = request(family, proto, seq);
    // SAFETY: req outlives the call and its length is passed with it.
    let sent = unsafe { libc::send(fd.as_raw_fd(), req.as_ptr().cast(), req.len(), 0) };
    if sent < 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        let n = recv(fd, buf)?;
        if n == 0 || parse(&buf[..n], proto, seq, out)? == Parsed::Done {
            return Ok(());
        }
    }
}

/// Every TCP and UDP socket over IPv4 and IPv6. A protocol the kernel cannot dump (its
/// `*_diag` module missing) is left out.
pub fn list() -> io::Result<Vec<Socket>> {
    let mut fd = diag_socket()?;
    let mut out = Vec::new();
    // Over the kernel's 32 KiB cap on a dump datagram.
    let mut buf = vec![0u8; 64 * 1024];
    let asks = [
        (libc::AF_INET, Proto::Tcp),
        (libc::AF_INET6, Proto::Tcp),
        (libc::AF_INET, Proto::Udp),
        (libc::AF_INET6, Proto::Udp),
    ];
    for (seq, (family, proto)) in (1..).zip(asks) {
        if let Err(e) = dump(&fd, &mut buf, family as u8, proto, seq, &mut out) {
            log::debug!("sock_diag {proto:?} family {family}: {e}");
            // The kernel may still be sending the failed dump, and answers a new request on
            // the same socket with EBUSY until it ends.
            fd = diag_socket()?;
        }
    }
    Ok(out)
}

/// The inode of a `/proc/<pid>/fd` link to a socket, `socket:[N]`.
pub fn socket_inode(link: &[u8]) -> Option<u64> {
    std::str::from_utf8(link.strip_prefix(b"socket:[")?.strip_suffix(b"]")?)
        .ok()?
        .parse()
        .ok()
}

/// The socket inodes process `pid` holds under `root`; None where its `fd` folder is unreadable
/// (another user's process) or the process is gone.
pub fn socket_inodes(root: &Path, pid: i32) -> Option<Vec<u64>> {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::fs::read_dir(root.join(pid.to_string()).join("fd")).ok()?;
    Some(
        dir.filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
            .filter_map(|l| socket_inode(l.as_os_str().as_bytes()))
            .collect(),
    )
}

/// A process the pid alone does not name once the pid is reused: pid and start time.
pub type Key = (i32, u64);

/// Which process holds each socket inode.
///
/// Each process's `fd` folder is read when the process is first seen. While a socket of a uid
/// whose processes we may read has no process found holding it, each reading reads at most
/// `budget` folders: a quarter go to the likeliest holders (most sockets first, then the newest,
/// taking turns with the newest of those holding none), so a known process's new connection is
/// named at once, and the rest to a round over every
/// known process that resumes where the last reading stopped, so none waits forever. A socket
/// the round has passed every process without finding is given up and looked for again after
/// `retry` readings, twice as long each time it is given up again, up to 16 times `retry`.
pub struct Owners {
    root: PathBuf,
    /// The socket uid whose processes we may read; None for any uid.
    uid: Option<u32>,
    /// Each process's socket inodes as last read; None where its `fd` folder is unreadable.
    held: HashMap<Key, Option<Vec<u64>>>,
    /// The rest of the round, the next process last.
    round: Vec<Key>,
    /// `fd` folders read in rounds so far.
    reads: u64,
    /// Each socket looked for, with the `reads` by which the round has read every process since.
    wanted: HashMap<u64, u64>,
    /// Each socket given up, with the reading it is looked for again at and its wait.
    given_up: HashMap<u64, (u64, u64)>,
    readings: u64,
    budget: usize,
    retry: u64,
}

impl Owners {
    pub fn new(root: &Path, uid: Option<u32>) -> Owners {
        Owners {
            root: root.to_path_buf(),
            uid,
            held: HashMap::new(),
            round: Vec::new(),
            reads: 0,
            wanted: HashMap::new(),
            given_up: HashMap::new(),
            readings: 0,
            budget: 64,
            retry: 30,
        }
    }

    /// The process among `procs` holding each of `sockets` (inode and uid), by inode. A socket
    /// in `accepted`, by the inode of the listener it came from, is first looked for in the
    /// listener's process.
    pub fn read(
        &mut self,
        procs: &[Key],
        sockets: &[(u64, u32)],
        accepted: &HashMap<u64, u64>,
    ) -> HashMap<u64, Key> {
        self.readings += 1;
        let now = self.readings;
        let live: HashSet<Key> = procs.iter().copied().collect();
        self.held.retain(|k, _| live.contains(k));
        let mut fresh = HashSet::new();
        for &k in procs {
            if !self.held.contains_key(&k) {
                self.held.insert(k, socket_inodes(&self.root, k.0));
                fresh.insert(k);
            }
        }
        let mut owners = self.owners();
        let listed: HashSet<u64> = sockets.iter().map(|s| s.0).collect();
        self.given_up
            .retain(|i, _| listed.contains(i) && !owners.contains_key(i));
        self.wanted
            .retain(|i, _| listed.contains(i) && !owners.contains_key(i));
        // The rest of this round, then a whole next one.
        let covered = self.reads + (self.round.len() + self.held.len()) as u64;
        for &(i, uid) in sockets {
            let ours = self.uid.is_none_or(|u| u == uid);
            let resting = self.given_up.get(&i).is_some_and(|&(until, _)| now < until);
            if i != 0 && ours && !owners.contains_key(&i) && !resting {
                self.wanted.entry(i).or_insert(covered);
            }
        }
        if self.wanted.is_empty() {
            return owners;
        }
        let mut likely: Vec<Key> = Vec::new();
        for i in self.wanted.keys() {
            let Some(k) = accepted.get(i).and_then(|l| owners.get(l)) else {
                continue;
            };
            if !likely.contains(k) {
                likely.push(*k);
            }
        }
        let hinted = likely.clone();
        likely.extend(
            self.likely(&fresh)
                .into_iter()
                .filter(|k| !hinted.contains(k)),
        );
        let mut read = 0;
        for k in likely.into_iter().take((self.budget / 4).max(1)) {
            self.read_fds(k, &mut owners);
            read += 1;
            if self.wanted.is_empty() {
                return owners;
            }
        }
        let last = self.wanted.values().max().copied().unwrap_or(0);
        while !self.wanted.is_empty() && read < self.budget && self.reads < last {
            if self.round.is_empty() {
                self.round = self
                    .held
                    .keys()
                    .filter(|k| !fresh.contains(k))
                    .copied()
                    .collect();
                self.round.sort_unstable_by(|a, b| b.cmp(a));
                if self.round.is_empty() {
                    break;
                }
            }
            let k = self.round.pop().unwrap();
            if !self.held.contains_key(&k) {
                continue;
            }
            self.read_fds(k, &mut owners);
            self.reads += 1;
            read += 1;
        }
        let reads = self.reads;
        let missed: Vec<u64> = (self.wanted.iter())
            .filter(|(_, end)| **end <= reads)
            .map(|(i, _)| *i)
            .collect();
        for i in missed {
            self.wanted.remove(&i);
            let wait = self
                .given_up
                .get(&i)
                .map_or(self.retry, |&(_, w)| (w * 2).min(self.retry * 16));
            self.given_up.insert(i, (now + wait, wait));
        }
        owners
    }

    /// Reads process `k`'s sockets, each found one no longer wanted.
    fn read_fds(&mut self, k: Key, owners: &mut HashMap<u64, Key>) {
        let got = socket_inodes(&self.root, k.0);
        for &i in got.iter().flatten() {
            self.wanted.remove(&i);
            claim(owners, i, k);
        }
        self.held.insert(k, got);
    }

    /// The readable known processes: those holding most sockets first, then the newest, taking
    /// turns with those holding none, newest first, so a process opening its first socket is
    /// found as soon as one opening another.
    fn likely(&self, fresh: &HashSet<Key>) -> Vec<Key> {
        let mut holders: Vec<(usize, Key)> = Vec::new();
        let mut idle: Vec<Key> = Vec::new();
        for (k, h) in &self.held {
            match h {
                _ if fresh.contains(k) => {}
                Some(h) if h.is_empty() => idle.push(*k),
                Some(h) => holders.push((h.len(), *k)),
                None => {}
            }
        }
        holders.sort_unstable_by_key(|&(n, (pid, start))| std::cmp::Reverse((n, start, pid)));
        idle.sort_unstable_by_key(|&(pid, start)| std::cmp::Reverse((start, pid)));
        let (mut holders, mut idle) = (holders.into_iter().map(|(_, k)| k), idle.into_iter());
        let mut q = Vec::new();
        loop {
            let (a, b) = (holders.next(), idle.next());
            if a.is_none() && b.is_none() {
                return q;
            }
            q.extend(a.into_iter().chain(b));
        }
    }

    fn owners(&self) -> HashMap<u64, Key> {
        let mut m = HashMap::new();
        for (k, h) in &self.held {
            for &i in h.iter().flatten() {
                claim(&mut m, i, *k);
            }
        }
        m
    }

    /// Whether process `k`'s sockets could be read, at the last [`Self::read`].
    pub fn readable(&self, k: Key) -> bool {
        self.held.get(&k).is_some_and(Option::is_some)
    }
}

/// Each TCP connection's listener, by inode: the listener on its local port and address, or on
/// its port and the unspecified address, IPv4's or a dual-stack IPv6 one.
fn accepted(sockets: &[Socket]) -> HashMap<u64, u64> {
    let listeners: HashMap<SocketAddr, u64> = (sockets.iter())
        .filter(|s| s.proto == Proto::Tcp && s.state == State::Listen && s.inode != 0)
        .map(|s| (s.local, s.inode))
        .collect();
    (sockets.iter())
        .filter(|s| s.proto == Proto::Tcp && s.state != State::Listen && s.inode != 0)
        .filter_map(|s| {
            let port = s.local.port();
            let any6 = SocketAddr::from((Ipv6Addr::UNSPECIFIED, port));
            // An IPv4 connection to a dual-stack listener is listed with its mapped address
            // made plain IPv4, while the listener stays on [::].
            let any = match s.local {
                SocketAddr::V4(_) => [SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)), any6],
                SocketAddr::V6(_) => [any6, any6],
            };
            let l =
                (listeners.get(&s.local)).or_else(|| any.iter().find_map(|a| listeners.get(a)))?;
            Some((s.inode, *l))
        })
        .collect()
}

/// A socket several processes hold (pre-fork workers sharing a listener) goes to the lowest
/// pid, so its owner stays put across readings.
pub(crate) fn claim(owners: &mut HashMap<u64, Key>, inode: u64, k: Key) {
    (owners.entry(inode))
        .and_modify(|o| *o = (*o).min(k))
        .or_insert(k);
}

/// A listed socket with its process and its TCP rates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conn {
    pub socket: Socket,
    /// None where the process holding it could not be read.
    pub owner: Option<Key>,
    /// Bytes per second since the last reading; None for UDP, and on a socket's first reading.
    pub sent_rate: Option<u64>,
    pub recv_rate: Option<u64>,
}

/// One process's sockets: how many, and the bytes per second over its TCP connections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcNet {
    pub sockets: u32,
    pub tcp_in: u64,
    pub tcp_out: u64,
}

/// One reading of every socket, and the totals of each process whose sockets could be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Net {
    pub conns: Vec<Conn>,
    pub procs: HashMap<Key, ProcNet>,
}

/// Names a socket across readings: a socket no file holds has inode 0.
type ConnKey = (Proto, SocketAddr, SocketAddr, u64);

/// Reads [`Net`]s, keeping what the next reading's rates are measured against.
pub struct Reader {
    owners: Owners,
    list: fn() -> io::Result<Vec<Socket>>,
    bytes: HashMap<ConnKey, (u64, u64)>,
    at: Option<Instant>,
}

impl Reader {
    /// `uid` as in [`Owners::new`].
    pub fn new(root: &Path, uid: Option<u32>, list: fn() -> io::Result<Vec<Socket>>) -> Reader {
        Reader {
            owners: Owners::new(root, uid),
            list,
            bytes: HashMap::new(),
            at: None,
        }
    }

    /// Forgets the last reading's byte counts, so the next reading has no rates rather than
    /// rates averaged over the time the reading was off.
    pub fn forget_rates(&mut self) {
        self.bytes.clear();
        self.at = None;
    }

    /// The sockets at `now`, with the process among `procs` holding each. `more` names, by
    /// inode, the holders it can of the sockets no readable process holds.
    pub fn read(
        &mut self,
        now: Instant,
        procs: &[Key],
        more: impl FnOnce(&[u64]) -> HashMap<u64, Key>,
    ) -> Net {
        let sockets = (self.list)().unwrap_or_else(|e| {
            log::debug!("no socket list: {e}");
            Vec::new()
        });
        let ids: Vec<(u64, u32)> = sockets.iter().map(|s| (s.inode, s.uid)).collect();
        let mut owners = self.owners.read(procs, &ids, &accepted(&sockets));
        let unnamed: Vec<u64> = (sockets.iter())
            .map(|s| s.inode)
            .filter(|i| *i != 0 && !owners.contains_key(i))
            .collect();
        if !unnamed.is_empty() {
            owners.extend(more(&unnamed));
        }
        let secs = (self.at)
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .filter(|s| *s > 0.0);
        let mut bytes = HashMap::new();
        let mut per: HashMap<Key, ProcNet> = (procs.iter())
            .filter(|k| self.owners.readable(**k))
            .map(|k| (*k, ProcNet::default()))
            .collect();
        let conns = (sockets.into_iter())
            .map(|socket| {
                let key = (socket.proto, socket.local, socket.remote, socket.inode);
                let rates = socket.tcp.map(|t| {
                    bytes.insert(key, (t.bytes_sent, t.bytes_received));
                    let rate =
                        |now: u64, then: u64, s: f64| (now.saturating_sub(then) as f64 / s) as u64;
                    match (self.bytes.get(&key), secs) {
                        (Some(&(sent, recv)), Some(s)) => {
                            Some((rate(t.bytes_sent, sent, s), rate(t.bytes_received, recv, s)))
                        }
                        _ => None,
                    }
                });
                let rates = rates.flatten();
                let owner = (socket.inode != 0)
                    .then(|| owners.get(&socket.inode).copied())
                    .flatten();
                if let Some(p) = owner.and_then(|k| per.get_mut(&k)) {
                    p.sockets += 1;
                    if let Some((out, inn)) = rates {
                        p.tcp_out += out;
                        p.tcp_in += inn;
                    }
                }
                Conn {
                    socket,
                    owner,
                    sent_rate: rates.map(|r| r.0),
                    recv_rate: rates.map(|r| r.1),
                }
            })
            .collect();
        self.bytes = bytes;
        self.at = Some(now);
        Net { conns, procs: per }
    }
}

#[cfg(test)]
mod tests;
