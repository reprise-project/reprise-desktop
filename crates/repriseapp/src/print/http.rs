//! The HTTP under IPP, one request per connection. On its local socket cupsd takes the peer's uid
//! as credentials.

use reprisefs::printserver;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::ToSocketAddrs;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Server {
    Socket(PathBuf),
    Tcp(String),
}

const SOCKET: &str = "/run/cups/cups.sock";
const LOCAL: &str = "localhost:631";

impl Server {
    /// The one that is set up ([`printserver::named`]), else cupsd's socket, else localhost.
    pub fn find() -> Server {
        Server::of(printserver::named().as_deref())
    }

    /// Where cupsd's socket is or will be made; `None` when the server set up is a host.
    pub fn socket_path() -> Option<PathBuf> {
        Server::socket_of(printserver::named().as_deref())
    }

    fn socket_of(named: Option<&str>) -> Option<PathBuf> {
        match named {
            Some(p) => p.starts_with('/').then(|| p.into()),
            None => Some(SOCKET.into()),
        }
    }

    fn of(named: Option<&str>) -> Server {
        match named {
            Some(p) if p.starts_with('/') => Server::Socket(p.into()),
            Some(host) if host.contains(':') => Server::Tcp(host.into()),
            Some(host) => Server::Tcp(format!("{host}:631")),
            None if std::path::Path::new(SOCKET).exists() => Server::Socket(SOCKET.into()),
            None => Server::Tcp(LOCAL.into()),
        }
    }

    /// The cupsd of this computer, which root's own tools change too.
    pub fn local(&self) -> bool {
        match self {
            Server::Socket(_) => true,
            Server::Tcp(addr) => addr == LOCAL,
        }
    }
}

/// The strings are the system's own words, for the log, but [`Error::Unread`]'s.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unreachable(String),
    /// 401 or 403.
    Denied,
    /// Broke mid-request.
    Io(String),
    /// What the body is read from failed, with [`reprisekit::ioerr::why`].
    Unread(String),
    TimedOut(String),
    /// Any other status but 2xx.
    Status(u16),
    /// Not HTTP, or longer than [`MAX_REPLY`].
    BadReply(&'static str),
}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

/// Per read or write: cupsd's device discovery takes its own `timeout` first, and a busy cupsd
/// stalls a print job's upload.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// For a server on another computer.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A PPD list is a few MB.
pub const MAX_REPLY: usize = 64 << 20;

fn connect(server: &Server, timeout: Duration) -> Result<Box<dyn Stream>, Error> {
    let unreachable = |e: std::io::Error| Error::Unreachable(e.to_string());
    Ok(match server {
        Server::Socket(p) => {
            let s = UnixStream::connect(p).map_err(unreachable)?;
            s.set_read_timeout(Some(timeout)).ok();
            s.set_write_timeout(Some(timeout)).ok();
            Box::new(s)
        }
        Server::Tcp(addr) => {
            let mut last = None;
            let mut stream = None;
            for a in addr.to_socket_addrs().map_err(unreachable)? {
                match std::net::TcpStream::connect_timeout(&a, CONNECT_TIMEOUT) {
                    Ok(s) => {
                        stream = Some(s);
                        break;
                    }
                    Err(e) => last = Some(e),
                }
            }
            let s = stream.ok_or_else(|| {
                unreachable(last.unwrap_or_else(|| std::io::ErrorKind::NotFound.into()))
            })?;
            s.set_read_timeout(Some(timeout)).ok();
            s.set_write_timeout(Some(timeout)).ok();
            Box::new(s)
        }
    })
}

/// On the local socket cupsd checks `PeerCred` against the peer uid and then treats the request as
/// authenticated, which admin operations need.
fn head(method: &str, resource: &str, len: Option<u64>, server: &Server, user: &str) -> String {
    let host = match server {
        Server::Socket(_) => "localhost",
        Server::Tcp(addr) => addr,
    };
    let mut h = format!("{method} {resource} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    if let Some(len) = len {
        h.push_str(&format!("Content-Type: application/ipp\r\nContent-Length: {len}\r\n"));
    }
    if matches!(server, Server::Socket(_)) && !user.is_empty() {
        h.push_str(&format!("Authorization: PeerCred {user}\r\n"));
    }
    h.push_str("\r\n");
    h
}

/// The body is `head`, then `len` bytes from `rest`. `timeout` is for every read and write.
pub fn post_read(
    server: &Server,
    resource: &str,
    head: &[u8],
    rest: &mut dyn Read,
    len: u64,
    user: &str,
    timeout: Duration,
) -> Result<Reply, Error> {
    let mut s = connect(server, timeout)?;
    let lines = self::head("POST", resource, Some(head.len() as u64 + len), server, user);
    let sent = (s.write_all(lines.as_bytes()).and_then(|()| s.write_all(head)).map_err(io))
        .and_then(|()| send(rest, len, &mut *s));
    // cupsd refuses some requests by their head alone and closes: its answer is there to read.
    if let Err(Error::Io(_)) = sent
        && let Err(refused @ (Error::Denied | Error::Status(_))) = read_reply(&mut s)
    {
        return Err(refused);
    }
    sent?;
    read_reply(&mut s)
}

fn send(from: &mut dyn Read, len: u64, to: &mut dyn Stream) -> Result<(), Error> {
    let unread = |e| Error::Unread(reprisekit::ioerr::why(&e));
    let mut buf = vec![0; 64 << 10];
    let mut left = len;
    while left > 0 {
        let part = &mut buf[..left.min(64 << 10) as usize];
        let n = match from.read(part) {
            Ok(0) => return Err(unread(std::io::ErrorKind::UnexpectedEof.into())),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            n => n.map_err(unread)?,
        };
        to.write_all(&part[..n]).map_err(io)?;
        left -= n as u64;
    }
    to.flush().map_err(io)
}

fn io(e: std::io::Error) -> Error {
    match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
            Error::TimedOut(e.to_string())
        }
        _ => Error::Io(e.to_string()),
    }
}

pub fn get(server: &Server, resource: &str, user: &str) -> Result<Reply, Error> {
    let mut s = connect(server, TIMEOUT)?;
    s.write_all(head("GET", resource, None, server, user).as_bytes()).map_err(io)?;
    read_reply(&mut s)
}

/// cupsd can leave the connection open after an error reply despite `Connection: close`, so the
/// body's length or last chunk says when it is complete. With neither it runs to the end.
fn read_reply(s: &mut impl Read) -> Result<Reply, Error> {
    let mut r = BufReader::new(s.take(MAX_REPLY as u64));
    let status = line(&mut r)?;
    let status = (status.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or(Error::BadReply("status line"))?;
    let (mut chunked, mut length) = (false, None);
    loop {
        let l = line(&mut r)?;
        if l.is_empty() {
            break;
        }
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let v = v.trim();
        if k.eq_ignore_ascii_case("transfer-encoding") && v.eq_ignore_ascii_case("chunked") {
            chunked = true;
        } else if k.eq_ignore_ascii_case("content-length") {
            length = v.parse::<u64>().ok();
        }
    }
    let mut body = Vec::new();
    if chunked {
        loop {
            let l = line(&mut r)?;
            // Extensions dropped.
            let size = l.split(';').next().unwrap_or_default().trim();
            let size = u64::from_str_radix(size, 16).map_err(|_| Error::BadReply("chunks"))?;
            if size == 0 {
                break;
            }
            part(&mut r, size, &mut body)?;
            line(&mut r)?;
        }
    } else if let Some(n) = length {
        part(&mut r, n, &mut body)?;
    } else {
        r.read_to_end(&mut body).map_err(io)?;
        if r.get_ref().limit() == 0 {
            return Err(Error::BadReply("too long"));
        }
    }
    match status {
        200..=299 => Ok(Reply { status, body }),
        401 | 403 => Err(Error::Denied),
        code => Err(Error::Status(code)),
    }
}

/// Without its line end.
fn line(r: &mut impl BufRead) -> Result<String, Error> {
    let mut l = Vec::new();
    r.read_until(b'\n', &mut l).map_err(io)?;
    let l = l.strip_suffix(b"\r\n").ok_or(Error::BadReply("cut off"))?;
    Ok(String::from_utf8_lossy(l).into_owned())
}

fn part(r: &mut impl Read, n: u64, body: &mut Vec<u8>) -> Result<(), Error> {
    match r.take(n).read_to_end(body).map_err(io)? {
        got if got as u64 == n => Ok(()),
        _ => Err(Error::BadReply("cut off")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_server_is_a_socket_or_a_host_with_its_port() {
        assert_eq!(Server::of(Some("/tmp/c.sock")), Server::Socket("/tmp/c.sock".into()));
        assert_eq!(Server::of(Some("print.lan")), Server::Tcp("print.lan:631".into()));
        assert_eq!(Server::of(Some("print.lan:8631")), Server::Tcp("print.lan:8631".into()));
        let at = |named| Server::socket_of(named);
        assert_eq!(at(None), Some(SOCKET.into()), "made when cupsd starts");
        assert_eq!(at(Some("/tmp/c.sock")), Some("/tmp/c.sock".into()));
        assert_eq!(at(Some("print.lan")), None);
    }

    #[test]
    fn the_head_names_the_server_and_carries_peer_credentials_only_over_the_socket() {
        let sock = Server::Socket("/s".into());
        let h = head("POST", "/admin/", Some(3), &sock, "ann");
        assert!(h.starts_with("POST /admin/ HTTP/1.1\r\nHost: localhost\r\n"));
        assert!(h.contains("Content-Length: 3\r\n"));
        assert!(h.contains("Authorization: PeerCred ann\r\n"));
        assert!(h.ends_with("\r\n\r\n"));
        let h = head("POST", "/", Some(3), &Server::Tcp("print.lan:631".into()), "ann");
        assert!(h.contains("\r\nHost: print.lan:631\r\n"), "{h}");
        assert!(!h.contains("Authorization"));
    }

    fn served(
        post: impl FnOnce(&Server) -> Result<Reply, Error>,
    ) -> (Result<Reply, Error>, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cups.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            let whole = |got: &[u8]| {
                let end = got.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
                let head = std::str::from_utf8(&got[..end]).ok()?;
                let len = head.split("Content-Length: ").nth(1)?.split("\r\n").next()?;
                Some(got.len() >= end + len.parse::<usize>().ok()?)
            };
            while whole(&got) != Some(true)
                && let Ok(n @ 1..) = s.read(&mut buf)
            {
                got.extend_from_slice(&buf[..n]);
            }
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            got
        });
        let reply = post(&Server::Socket(path));
        (reply, server.join().unwrap())
    }

    #[test]
    fn a_body_read_from_a_file_follows_its_head_under_one_length() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"%PDF-1.5 pages").unwrap();
        std::io::Seek::rewind(&mut file).unwrap();
        let (reply, got) =
            served(|s| post_read(s, "/printers/a", b"IPP", &mut file, 14, "ann", TIMEOUT));
        assert_eq!(reply.map(|r| r.status), Ok(200));
        let got = String::from_utf8(got).unwrap();
        assert!(got.contains("Content-Length: 17\r\n"), "{got}");
        assert!(got.ends_with("\r\n\r\nIPP%PDF-1.5 pages"), "{got}");
    }

    #[test]
    fn a_body_shorter_than_its_length_is_a_file_that_was_not_read_before_any_reply() {
        let (reply, got) =
            served(|s| post_read(s, "/printers/a", b"IPP", &mut &b"short"[..], 14, "", TIMEOUT));
        let err = reply.err();
        assert!(matches!(err, Some(Error::Unread(_))), "{err:?}");
        assert!(got.ends_with(b"IPPshort"));
    }

    #[test]
    fn a_refusal_sent_before_the_whole_body_is_read_is_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cups.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            for status in ["403 Forbidden", "413 Request Entity Too Large"] {
                let (s, _) = listener.accept().unwrap();
                let mut s = BufReader::new(s);
                while line(&mut s).unwrap() != "" {}
                write!(s.get_mut(), "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").unwrap();
            }
        });
        for refused in [Error::Denied, Error::Status(413)] {
            let mut body = std::io::repeat(b'x');
            let at = Server::Socket(path.clone());
            let reply = post_read(&at, "/printers/a", b"IPP", &mut body, 4 << 20, "", TIMEOUT);
            assert_eq!(reply.err(), Some(refused));
        }
        server.join().unwrap();
    }

    /// Hands out its reply `step` bytes per read.
    struct Trickle {
        reply: Vec<u8>,
        at: usize,
        step: usize,
    }

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.step.min(buf.len()).min(self.reply.len() - self.at);
            buf[..n].copy_from_slice(&self.reply[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    #[test]
    fn a_reply_read_a_byte_at_a_time_is_the_reply_read_whole() {
        let body: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
        let mut chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for part in body.chunks(7000) {
            chunked.extend_from_slice(format!("{:x};ext=1\r\n", part.len()).as_bytes());
            chunked.extend_from_slice(part);
            chunked.extend_from_slice(b"\r\n");
        }
        chunked.extend_from_slice(b"0\r\n\r\n");
        let mut sized =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        sized.extend_from_slice(&body);
        for reply in [chunked, sized] {
            for step in [1, reply.len()] {
                let mut s = Trickle { reply: reply.clone(), at: 0, step };
                let got = read_reply(&mut s).ok().map(|r| r.body);
                assert_eq!(got.as_deref(), Some(body.as_slice()), "{step} bytes a read");
            }
        }
    }

    /// cupsd answers a refused job operation and keeps the socket open; the reply is read by length.
    #[test]
    fn an_error_reply_on_an_open_socket_reads_at_once() {
        let (mut ours, mut cupsd) = UnixStream::pair().unwrap();
        cupsd
            .write_all(
                b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 2\r\n\r\nno",
            )
            .unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(read_reply(&mut ours).err(), Some(Error::Denied));
        drop(cupsd);
    }

    #[test]
    fn a_reply_that_never_comes_is_a_timeout_and_a_cut_one_a_break() {
        let (mut ours, cupsd) = UnixStream::pair().unwrap();
        ours.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        assert!(matches!(read_reply(&mut ours), Err(Error::TimedOut(_))));
        drop(cupsd);
        let (mut ours, cupsd) = UnixStream::pair().unwrap();
        cupsd.shutdown(std::net::Shutdown::Both).unwrap();
        assert!(
            matches!(read_reply(&mut ours), Err(Error::BadReply(_))),
            "a closed socket with no reply reads as no reply"
        );
    }

    #[test]
    fn bodies_by_length_by_chunks_and_to_the_end() {
        let body = |raw: &[u8]| read_reply(&mut &raw[..]).map(|r| r.body);
        let chunked = |rest: &[u8]| {
            body(&[b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n", rest].concat())
        };
        assert_eq!(body(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcdef"), Ok(b"abc".into()));
        assert_eq!(chunked(b"3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n"), Ok(b"abcde".into()));
        assert_eq!(body(b"HTTP/1.0 200 OK\r\n\r\nno length"), Ok(b"no length".into()));
        assert!(body(b"HTTP/1.1 200 OK\r\n").is_err());
        assert!(body(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab").is_err());
        assert!(chunked(b"9\r\nab").is_err());
        assert!(chunked(b"ffffffffffffffec\r\nab").is_err(), "a size past memory");
        let mut endless = b"HTTP/1.0 200 OK\r\n\r\n".chain(std::io::repeat(0));
        assert_eq!(read_reply(&mut endless).err(), Some(Error::BadReply("too long")));
    }
}
