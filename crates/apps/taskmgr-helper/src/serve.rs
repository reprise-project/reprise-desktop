//! `--inspect`'s loop: one fixed-size request in, one reply out, until stdin ends. A request out
//! of place ends the loop with [`Malformed`]. `--end-process` has no loop: [`end_one`].

use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

use crate::privs::Target;
use crate::proto::{self, REQUEST_LEN, Request};
use crate::{end, procread};

#[derive(Debug)]
pub enum Stop {
    Malformed,
    Io(io::Error),
}

/// Reads one request; None at the end of input between requests.
fn next(input: &mut impl Read) -> Result<Option<[u8; REQUEST_LEN]>, Stop> {
    let mut b = [0u8; REQUEST_LEN];
    let mut got = 0;
    while got < REQUEST_LEN {
        match input.read(&mut b[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(Stop::Malformed),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Stop::Io(e)),
        }
    }
    Ok(Some(b))
}

/// How long the helper may spend on one request before its watchdog ends it. A request reads at
/// most a few thousand small `/proc` files, well under a second; past this, a read is stalled in
/// the kernel on a lock its target holds. SIGALRM ends only a killable wait.
pub const REQUEST_LIMIT: Duration = Duration::from_secs(3);

/// Answers requests from `input` on `output` from `/proc` at `root` until `input` ends.
/// `watch(true)` runs once a request is in and `watch(false)` once its reply is written.
pub fn serve(
    root: &Path,
    input: &mut impl Read,
    output: &mut impl Write,
    mut watch: impl FnMut(bool) -> io::Result<()>,
) -> Result<(), Stop> {
    while let Some(b) = next(input)? {
        watch(true).map_err(Stop::Io)?;
        let body = match Request::decode(&b).ok_or(Stop::Malformed)? {
            Request::Facts { pid, fields } => procread::facts(root, pid, fields).encode(),
            Request::Sockets => proto::encode_sockets(&procread::sockets(root)),
        };
        proto::write_reply(output, &body).map_err(Stop::Io)?;
        watch(false).map_err(Stop::Io)?;
    }
    Ok(())
}

/// Ends `target` and writes what happened as the one reply. It takes no input, so nothing
/// written to the helper can turn it on another process.
pub fn end_one(target: Target, root: &Path, output: &mut impl Write) -> io::Result<()> {
    let ended = end::end(root, target.pid, target.start, target.signal);
    proto::write_reply(output, &ended.encode())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Ended, FactsReply, Fields, Signal};

    fn run(input: &[u8]) -> (Result<(), Stop>, Vec<u8>) {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("9")).unwrap();
        std::fs::write(root.path().join("9/io"), "read_bytes: 5\nwrite_bytes: 6\n").unwrap();
        let mut out = Vec::new();
        let r = serve(root.path(), &mut &input[..], &mut out, |_| Ok(()));
        (r, out)
    }

    #[test]
    fn requests_are_answered_in_order_until_the_input_ends() {
        let facts = Request::Facts {
            pid: 9,
            fields: Fields::IO,
        };
        let input = [facts.encode(), Request::Sockets.encode(), facts.encode()].concat();
        let (r, out) = run(&input);
        assert!(r.is_ok());
        let mut out = &out[..];
        let first = FactsReply::decode(&proto::read_reply(&mut out).unwrap()).unwrap();
        let FactsReply::Found(f) = first else {
            panic!("process 9 is there");
        };
        assert_eq!(f.io.map(|io| (io.read_bytes, io.write_bytes)), Some((5, 6)));
        assert_eq!(
            proto::decode_sockets(&proto::read_reply(&mut out).unwrap()).unwrap(),
            []
        );
        assert!(proto::read_reply(&mut out).is_ok());
        assert!(out.is_empty());
    }

    #[test]
    fn the_watchdog_runs_from_each_request_in_to_its_reply_written() {
        let root = tempfile::tempdir().unwrap();
        let facts = Request::Facts {
            pid: 9,
            fields: Fields::IO,
        };
        let input = [facts.encode(), facts.encode()].concat();
        let mut replies = Vec::new();
        let mut log = Vec::new();
        let r = serve(root.path(), &mut &input[..], &mut replies, |on| {
            log.push(on);
            Ok(())
        });
        assert!(r.is_ok());
        assert_eq!(log, [true, false, true, false]);
        let mut fails = Vec::new();
        let r = serve(root.path(), &mut &input[..], &mut fails, |on| {
            if on {
                Err(io::Error::other("no timer"))
            } else {
                Ok(())
            }
        });
        assert!(matches!(r, Err(Stop::Io(_))));
        assert!(
            fails.is_empty(),
            "no request is answered without its watchdog"
        );
    }

    #[test]
    fn garbage_a_short_request_or_an_end_request_stops_the_helper() {
        let facts = Request::Facts {
            pid: 9,
            fields: Fields::IO,
        };
        let mut old_end = [0u8; REQUEST_LEN];
        old_end[0] = 3;
        old_end[1] = libc::SIGTERM as u8;
        old_end[4..8].copy_from_slice(&9u32.to_le_bytes());
        old_end[8..16].copy_from_slice(&1u64.to_le_bytes());
        for (input, why) in [
            (vec![0xff; REQUEST_LEN], "garbage"),
            (b"GET / HTTP/1.1\r\n\r\n".to_vec(), "text"),
            (facts.encode()[..7].to_vec(), "a request cut short"),
            (old_end.to_vec(), "an end request"),
        ] {
            let (r, out) = run(&input);
            assert!(matches!(r, Err(Stop::Malformed)), "{why}");
            assert!(out.is_empty(), "{why}: nothing is answered");
        }
        let after = [facts.encode().to_vec(), vec![0; REQUEST_LEN]].concat();
        let (r, out) = run(&after);
        assert!(matches!(r, Err(Stop::Malformed)));
        assert!(!out.is_empty(), "the request before is answered");
    }

    #[test]
    fn ending_answers_once_for_its_one_target() {
        let root = tempfile::tempdir().unwrap();
        let mut out = Vec::new();
        let gone = Target {
            pid: 4242,
            start: 7,
            signal: Signal::Term,
        };
        end_one(gone, root.path(), &mut out).unwrap();
        let mut out = &out[..];
        assert_eq!(
            Ended::decode(&proto::read_reply(&mut out).unwrap()).unwrap(),
            Ended::Gone,
            "no such process under this root"
        );
        assert!(out.is_empty(), "one reply");
    }
}
