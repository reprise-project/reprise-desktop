//! What Task Manager and the helper say over the helper's stdin and stdout.
//!
//! Once confined, the helper writes [`GREETING`]. In `--inspect` mode each request is
//! [`REQUEST_LEN`] bytes: `[tag, fields, 0, 0, pid (u32 LE), 0 (u64)]`, every byte a request does
//! not use zero. No request ends a process: `--end-process` takes its processes on the command
//! line and answers with one [`Ended`] reply per process, in the command line's order, reading
//! nothing. Each reply is its body's length (u32 LE, at most [`MAX_REPLY`]) and the body.
//! Integers are little-endian; a byte string is its length (u32) and its bytes.

use std::io::{self, Read, Write};

/// The helper's first words, with the protocol's version, which both sides agree on when they
/// come from one build.
pub const GREETING: [u8; 8] = *b"RTMH\x04\0\0\0";
pub const REQUEST_LEN: usize = 16;
pub const MAX_REPLY: usize = 32 << 20;
/// The longest link target a reply carries, the kernel's `PATH_MAX`.
pub const MAX_PATH: usize = 4096;
/// The most open files one facts reply lists.
pub const MAX_FILES: usize = 4096;
/// The most sockets a socket list holds.
pub const MAX_SOCKETS: usize = 1 << 20;

const FACTS: u8 = 1;
const SOCKETS: u8 = 2;

/// Which facts a facts request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fields(u8);

impl Fields {
    pub const IO: Fields = Fields(1);
    pub const MEMORY: Fields = Fields(2);
    pub const EXE: Fields = Fields(4);
    pub const CWD: Fields = Fields(8);
    pub const FILES: Fields = Fields(16);
    pub const ALL: Fields = Fields(31);

    pub fn has(self, f: Fields) -> bool {
        self.0 & f.0 == f.0
    }

    pub fn with(self, f: Fields) -> Fields {
        Fields(self.0 | f.0)
    }
}

/// The signals End Process sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
}

impl Signal {
    pub fn number(self) -> i32 {
        match self {
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        }
    }

    pub fn of(n: i32) -> Option<Signal> {
        match n {
            libc::SIGTERM => Some(Signal::Term),
            libc::SIGKILL => Some(Signal::Kill),
            _ => None,
        }
    }

    /// The signal's word on `--end-process`'s command line.
    pub fn arg(self) -> &'static str {
        match self {
            Signal::Term => "TERM",
            Signal::Kill => "KILL",
        }
    }

    pub fn from_arg(s: &str) -> Option<Signal> {
        match s {
            "TERM" => Some(Signal::Term),
            "KILL" => Some(Signal::Kill),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Facts {
        pid: u32,
        fields: Fields,
    },
    /// Every process's sockets, by inode.
    Sockets,
}

impl Request {
    pub fn encode(self) -> [u8; REQUEST_LEN] {
        let mut b = [0u8; REQUEST_LEN];
        let (tag, arg, pid) = match self {
            Request::Facts { pid, fields } => (FACTS, fields.0, pid),
            Request::Sockets => (SOCKETS, 0, 0),
        };
        b[0] = tag;
        b[1] = arg;
        b[4..8].copy_from_slice(&pid.to_le_bytes());
        b
    }

    /// The request `b` holds; None for any byte out of place, which ends the helper.
    pub fn decode(b: &[u8; REQUEST_LEN]) -> Option<Request> {
        let pid = u32::from_le_bytes(b[4..8].try_into().ok()?);
        if b[2..4] != [0, 0] || b[8..16] != [0; 8] {
            return None;
        }
        let r = match (b[0], b[1]) {
            (FACTS, f) if f != 0 && f & !Fields::ALL.0 == 0 && pid != 0 => Request::Facts {
                pid,
                fields: Fields(f),
            },
            (SOCKETS, 0) if pid == 0 => Request::Sockets,
            _ => return None,
        };
        Some(r)
    }
}

/// `/proc/<pid>/io`'s counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io {
    pub rchar: u64,
    pub wchar: u64,
    pub syscr: u64,
    pub syscw: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub cancelled_write_bytes: u64,
}

/// `/proc/<pid>/smaps_rollup`'s sizes, in KiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub rss: u64,
    pub pss: u64,
    pub pss_anon: u64,
    pub pss_file: u64,
    pub pss_shmem: u64,
    pub shared_clean: u64,
    pub shared_dirty: u64,
    pub private_clean: u64,
    pub private_dirty: u64,
    pub swap: u64,
    pub swap_pss: u64,
}

/// One open file: its descriptor and its `/proc/<pid>/fd` link's target, a path or a kind and
/// inode such as `socket:[1234]`. A path is raw bytes its file's owner chose (newlines, bidi
/// marks, a false ` (deleted)`), so it is drawn through a printable filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    pub fd: u32,
    pub target: Vec<u8>,
    /// The `S_IFMT` bits of what a path target leads to; 0 for any other target, or where the
    /// kernel's cache does not say.
    pub file_type: u32,
}

/// The program file a process runs: its `exe` link's raw target, drawn as [`Open::target`] is,
/// and the device and inode of the file the link leads to, which an exec into another file
/// changes whatever its path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exe {
    pub path: Vec<u8>,
    pub dev: u64,
    pub ino: u64,
}

/// What a facts request was given; None where the process has none or it was not asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub io: Option<Io>,
    pub memory: Option<Memory>,
    pub exe: Option<Exe>,
    /// A raw link target, drawn as [`Open::target`] is.
    pub cwd: Option<Vec<u8>>,
    pub files: Option<Vec<Open>>,
}

/// The answer to a facts request; Gone once the process has ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FactsReply {
    Gone,
    Found(Box<Facts>),
}

/// A socket and the process holding it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketOwner {
    pub inode: u64,
    pub pid: u32,
}

/// Why End Process left a process alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Init,
    KernelThread,
}

/// What `--end-process` did to one process, that process's reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Sent,
    /// It ended, or its pid names another process now.
    Gone,
    Refused(Refusal),
    /// The kernel refused with this errno.
    Failed(i32),
}

/// A reply body under construction.
#[derive(Default)]
struct Body(Vec<u8>);

impl Body {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }

    fn present<T>(&mut self, v: &Option<T>, put: impl FnOnce(&mut Body, &T)) {
        self.u8(u8::from(v.is_some()));
        if let Some(v) = v {
            put(self, v);
        }
    }
}

/// A reply body being read; every read past its end or any value out of range is an error.
struct Parse<'a>(&'a [u8]);

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "malformed helper reply")
}

impl Parse<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(bad());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| bad())?,
        ))
    }

    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().map_err(|_| bad())?,
        ))
    }

    fn bytes(&mut self, max: usize) -> io::Result<Vec<u8>> {
        let n = self.u32()? as usize;
        if n > max {
            return Err(bad());
        }
        Ok(self.take(n)?.to_vec())
    }

    fn present<T>(
        &mut self,
        get: impl FnOnce(&mut Self) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        match self.u8()? {
            0 => Ok(None),
            1 => get(self).map(Some),
            _ => Err(bad()),
        }
    }

    fn end(self) -> io::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(bad())
        }
    }
}

impl Io {
    fn fields(&self) -> [u64; 7] {
        [
            self.rchar,
            self.wchar,
            self.syscr,
            self.syscw,
            self.read_bytes,
            self.write_bytes,
            self.cancelled_write_bytes,
        ]
    }

    fn from_fields(f: [u64; 7]) -> Io {
        let [
            rchar,
            wchar,
            syscr,
            syscw,
            read_bytes,
            write_bytes,
            cancelled_write_bytes,
        ] = f;
        Io {
            rchar,
            wchar,
            syscr,
            syscw,
            read_bytes,
            write_bytes,
            cancelled_write_bytes,
        }
    }
}

impl Memory {
    fn fields(&self) -> [u64; 11] {
        [
            self.rss,
            self.pss,
            self.pss_anon,
            self.pss_file,
            self.pss_shmem,
            self.shared_clean,
            self.shared_dirty,
            self.private_clean,
            self.private_dirty,
            self.swap,
            self.swap_pss,
        ]
    }

    fn from_fields(f: [u64; 11]) -> Memory {
        let [
            rss,
            pss,
            pss_anon,
            pss_file,
            pss_shmem,
            shared_clean,
            shared_dirty,
            private_clean,
            private_dirty,
            swap,
            swap_pss,
        ] = f;
        Memory {
            rss,
            pss,
            pss_anon,
            pss_file,
            pss_shmem,
            shared_clean,
            shared_dirty,
            private_clean,
            private_dirty,
            swap,
            swap_pss,
        }
    }
}

fn u64s<const N: usize>(p: &mut Parse) -> io::Result<[u64; N]> {
    let mut v = [0; N];
    for x in &mut v {
        *x = p.u64()?;
    }
    Ok(v)
}

impl FactsReply {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Body::default();
        let Self::Found(f) = self else {
            b.u8(0);
            return b.0;
        };
        b.u8(1);
        b.present(&f.io, |b, io| {
            io.fields().into_iter().for_each(|v| b.u64(v))
        });
        b.present(&f.memory, |b, m| {
            m.fields().into_iter().for_each(|v| b.u64(v))
        });
        b.present(&f.exe, |b, e| {
            b.bytes(&e.path);
            b.u64(e.dev);
            b.u64(e.ino);
        });
        b.present(&f.cwd, |b, p| b.bytes(p));
        b.present(&f.files, |b, files| {
            b.u32(files.len() as u32);
            for o in files {
                b.u32(o.fd);
                b.bytes(&o.target);
                b.u32(o.file_type);
            }
        });
        b.0
    }

    pub fn decode(body: &[u8]) -> io::Result<FactsReply> {
        let mut p = Parse(body);
        if p.u8()? == 0 {
            p.end()?;
            return Ok(FactsReply::Gone);
        }
        let facts = Facts {
            io: p.present(|p| u64s(p).map(Io::from_fields))?,
            memory: p.present(|p| u64s(p).map(Memory::from_fields))?,
            exe: p.present(|p| {
                Ok(Exe {
                    path: p.bytes(MAX_PATH)?,
                    dev: p.u64()?,
                    ino: p.u64()?,
                })
            })?,
            cwd: p.present(|p| p.bytes(MAX_PATH))?,
            files: p.present(|p| {
                let n = p.u32()? as usize;
                if n > MAX_FILES {
                    return Err(bad());
                }
                (0..n)
                    .map(|_| {
                        Ok(Open {
                            fd: p.u32()?,
                            target: p.bytes(MAX_PATH)?,
                            file_type: p.u32().and_then(|t| {
                                (t & !libc::S_IFMT == 0).then_some(t).ok_or_else(bad)
                            })?,
                        })
                    })
                    .collect()
            })?,
        };
        p.end()?;
        Ok(FactsReply::Found(Box::new(facts)))
    }
}

pub fn encode_sockets(owners: &[SocketOwner]) -> Vec<u8> {
    let mut b = Body::default();
    b.u32(owners.len() as u32);
    for o in owners {
        b.u64(o.inode);
        b.u32(o.pid);
    }
    b.0
}

pub fn decode_sockets(body: &[u8]) -> io::Result<Vec<SocketOwner>> {
    let mut p = Parse(body);
    let n = p.u32()? as usize;
    if n > MAX_SOCKETS {
        return Err(bad());
    }
    let owners = (0..n)
        .map(|_| {
            Ok(SocketOwner {
                inode: p.u64()?,
                pid: p.u32()?,
            })
        })
        .collect::<io::Result<_>>()?;
    p.end()?;
    Ok(owners)
}

impl Ended {
    pub fn encode(self) -> Vec<u8> {
        let (tag, errno) = match self {
            Ended::Sent => (0, 0),
            Ended::Gone => (1, 0),
            Ended::Refused(Refusal::Init) => (2, 0),
            Ended::Refused(Refusal::KernelThread) => (3, 0),
            Ended::Failed(e) => (4, e),
        };
        let mut b = Body::default();
        b.u8(tag);
        b.u32(errno as u32);
        b.0
    }

    pub fn decode(body: &[u8]) -> io::Result<Ended> {
        let mut p = Parse(body);
        let (tag, errno) = (p.u8()?, p.u32()? as i32);
        p.end()?;
        Ok(match (tag, errno) {
            (0, 0) => Ended::Sent,
            (1, 0) => Ended::Gone,
            (2, 0) => Ended::Refused(Refusal::Init),
            (3, 0) => Ended::Refused(Refusal::KernelThread),
            (4, e) if e > 0 => Ended::Failed(e),
            _ => return Err(bad()),
        })
    }
}

/// Writes `body` as one reply.
pub fn write_reply(out: &mut impl Write, body: &[u8]) -> io::Result<()> {
    if body.len() > MAX_REPLY {
        return Err(io::Error::other("reply past the protocol's cap"));
    }
    out.write_all(&(body.len() as u32).to_le_bytes())?;
    out.write_all(body)?;
    out.flush()
}

/// Reads one reply's body.
pub fn read_reply(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    input.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_REPLY {
        return Err(bad());
    }
    let mut body = vec![0u8; len];
    input.read_exact(&mut body)?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_request_reads_back_as_written() {
        for r in [
            Request::Facts {
                pid: 4242,
                fields: Fields::ALL,
            },
            Request::Facts {
                pid: 1,
                fields: Fields::IO,
            },
            Request::Sockets,
        ] {
            assert_eq!(Request::decode(&r.encode()), Some(r));
        }
    }

    #[test]
    fn a_request_with_any_byte_out_of_place_is_refused() {
        let facts = Request::Facts {
            pid: 10,
            fields: Fields::IO,
        }
        .encode();
        let with = |mut b: [u8; REQUEST_LEN], at: usize, v: u8| {
            b[at] = v;
            b
        };
        for (b, why) in [
            (with(facts, 0, 0), "no tag"),
            (with(facts, 0, 9), "an unknown tag"),
            (with(facts, 1, 0), "no fields"),
            (with(facts, 1, 32), "an unknown field"),
            (with(facts, 2, 1), "a reserved byte set"),
            (with(facts, 3, 1), "a reserved byte set"),
            (with(facts, 8, 1), "a start time on a facts request"),
            (with(facts, 15, 1), "a high start byte on a facts request"),
            (
                with(with(facts, 0, 3), 1, libc::SIGTERM as u8),
                "the end request of version 1",
            ),
            (with(with(facts, 4, 0), 0, 1), "pid 0"),
            (
                with(Request::Sockets.encode(), 4, 1),
                "a pid on a socket list",
            ),
            (
                with(Request::Sockets.encode(), 1, 1),
                "fields on a socket list",
            ),
        ] {
            assert_eq!(Request::decode(&b), None, "{why}");
        }
    }

    fn facts() -> Facts {
        Facts {
            io: Some(Io {
                rchar: 1,
                wchar: 2,
                syscr: 3,
                syscw: 4,
                read_bytes: 4096,
                write_bytes: 8192,
                cancelled_write_bytes: 7,
            }),
            memory: Some(Memory {
                rss: 10,
                pss: 9,
                swap: 3,
                ..Memory::default()
            }),
            exe: Some(Exe {
                path: b"/usr/bin/sshd".to_vec(),
                dev: 0x10303,
                ino: u64::MAX - 1,
            }),
            cwd: None,
            files: Some(vec![
                Open {
                    fd: 0,
                    target: b"/dev/null".to_vec(),
                    file_type: libc::S_IFCHR,
                },
                Open {
                    fd: 3,
                    target: b"socket:[1234]".to_vec(),
                    file_type: 0,
                },
            ]),
        }
    }

    #[test]
    fn every_reply_reads_back_as_written() {
        for r in [
            FactsReply::Gone,
            FactsReply::Found(Box::default()),
            FactsReply::Found(Box::new(facts())),
        ] {
            assert_eq!(FactsReply::decode(&r.encode()).unwrap(), r);
        }
        let owners = [
            SocketOwner { inode: 1, pid: 2 },
            SocketOwner {
                inode: u64::MAX,
                pid: 4242,
            },
        ];
        assert_eq!(decode_sockets(&encode_sockets(&owners)).unwrap(), owners);
        for e in [
            Ended::Sent,
            Ended::Gone,
            Ended::Refused(Refusal::Init),
            Ended::Refused(Refusal::KernelThread),
            Ended::Failed(libc::EPERM),
        ] {
            assert_eq!(Ended::decode(&e.encode()).unwrap(), e);
        }
    }

    #[test]
    fn a_reply_cut_short_or_running_long_is_refused() {
        let body = FactsReply::Found(Box::new(facts())).encode();
        for n in 0..body.len() {
            assert!(FactsReply::decode(&body[..n]).is_err(), "cut at {n}");
        }
        let long = [&body[..], &[0]].concat();
        assert!(FactsReply::decode(&long).is_err());
        let mut f = facts();
        f.files.as_mut().unwrap()[0].file_type = libc::S_IFCHR | 0o644;
        let moded = FactsReply::Found(Box::new(f)).encode();
        assert!(
            FactsReply::decode(&moded).is_err(),
            "a file type carries no permission bits"
        );
        assert!(
            Ended::decode(&[4, 0, 0, 0, 0]).is_err(),
            "a failure with no errno"
        );
    }

    #[test]
    fn a_reply_frames_its_body_and_a_length_past_the_cap_is_refused() {
        let mut wire = Vec::new();
        write_reply(&mut wire, b"abc").unwrap();
        assert_eq!(wire, [3, 0, 0, 0, b'a', b'b', b'c']);
        assert_eq!(read_reply(&mut &wire[..]).unwrap(), b"abc");
        let huge = ((MAX_REPLY + 1) as u32).to_le_bytes();
        assert!(read_reply(&mut &huge[..]).is_err());
    }
}
