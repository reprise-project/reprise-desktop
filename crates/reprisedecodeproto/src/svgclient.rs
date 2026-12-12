//! The program's side of `reprise-decode --serve`: a [`Resident`] reprise-decode that draws SVG
//! icons, every size of one icon asked in one request.

use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::sync::Once;
use std::time::Duration;

use repriseconfine::helper::{self, FAILED_STARTS, Lost, Resident, signal_name};

use crate::PROGRAM;
use crate::client::NoPicture;
use crate::serve::{Drawn, FILE_MAX, SERVE_CPU, SIDE_MAX, SIZES_MAX, SvgRequest};

/// How long one request may take, from writing it to its last reply; the work estimate keeps a
/// real icon's sizes to tens of milliseconds.
pub const DEADLINE: Duration = Duration::from_secs(2);
/// How long reprise-decode waits for the next icon before it is stopped.
pub const IDLE: Duration = Duration::from_secs(30);
/// The CPU time after which reprise-decode is replaced before the next icon, far enough below
/// [`SERVE_CPU`] that no request runs into that limit.
pub const CPU: Duration = Duration::from_secs(SERVE_CPU / 2);

const _: () = assert!(CPU.as_secs() + DEADLINE.as_secs() < SERVE_CPU);

/// Draws SVG icons in a reprise-decode of its own, started on the first icon. Icons are drawn
/// one at a time.
pub struct SvgClient {
    helper: Resident,
    deadline: Duration,
}

impl SvgClient {
    /// A client of the reprise-decode at `program`, with [`DEADLINE`] and [`IDLE`].
    pub fn new(program: PathBuf) -> SvgClient {
        SvgClient::with_times(program, DEADLINE, IDLE)
    }

    /// [`SvgClient::new`] with its own request deadline and idle time.
    pub fn with_times(program: PathBuf, deadline: Duration, idle: Duration) -> SvgClient {
        let start = move || {
            let mut c = helper::command(&program);
            c.arg("--serve");
            c
        };
        SvgClient {
            helper: Resident::new(start, idle, CPU),
            deadline,
        }
    }

    /// `file` drawn at each of `sizes`, in order, its embedded pictures drawn when `images`. A
    /// size outside 1..=[`SIDE_MAX`] is refused and a file longer than [`FILE_MAX`] too large,
    /// neither asked of reprise-decode. Err when reprise-decode could not be started or did not
    /// answer; the next icon starts another.
    pub fn draw(&self, file: &[u8], sizes: &[u32], images: bool) -> Result<Vec<Drawn>, NoPicture> {
        self.drawn(file, sizes, images).map_err(lost)
    }

    /// [`SvgClient::draw`], Err as the helper said.
    fn drawn(&self, file: &[u8], sizes: &[u32], images: bool) -> Result<Vec<Drawn>, Lost> {
        let fits = |side: &u32| (1..=SIDE_MAX).contains(side);
        let too_large = file.len() as u64 > FILE_MAX;
        let asked: Vec<u32> = sizes.iter().copied().filter(fits).collect();
        let mut replies = Vec::with_capacity(asked.len());
        if !too_large {
            for chunk in asked.chunks(SIZES_MAX) {
                let talk = |to: &mut _, from: &mut _| exchange(to, from, file, chunk, images);
                replies.extend(self.helper.request(self.deadline, talk)?);
            }
        }
        let mut replies = replies.into_iter();
        let drawn = sizes.iter().map(|side| match fits(side) {
            false => Drawn::Refused(format!("a size of {side} px")),
            true if too_large => Drawn::TooLarge,
            true => replies.next().unwrap_or(Drawn::Refused("no reply".into())),
        });
        Ok(drawn.collect())
    }

    /// The running reprise-decode's pid, None when none runs.
    pub fn pid(&self) -> Option<u32> {
        self.helper.pid()
    }
}

/// Per size asked, an icon's premultiplied ARGB words or why there are none. `Err` when no
/// reprise-decode drew it through no fault of the icon: `Some` how long until one may start,
/// `None` when none ever will.
pub type IconDrawn = Result<Vec<Result<Vec<u32>, String>>, Option<Duration>>;

/// An SVG icon decoder for a program to hand its icon loader: `file` drawn at each of `sizes` by
/// an [`SvgClient`] of the reprise-decode beside the program or in /usr/bin. Without a
/// reprise-decode every icon is refused.
pub fn icon_decoder() -> impl Fn(&[u8], &[u32], bool) -> IconDrawn + Send + Sync {
    let client = helper::find(PROGRAM).map(SvgClient::new);
    let warned = Once::new();
    move |file, sizes, images| {
        let client = match &client {
            Ok(client) => client,
            Err(why) => {
                // On the first icon: a program may set its decoder before its logger.
                warned.call_once(|| log::warn!("no svg icon is drawn: {why}"));
                return Err(None);
            }
        };
        match client.drawn(file, sizes, images) {
            Ok(drawn) => Ok(drawn.into_iter().map(pixels).collect()),
            Err(Lost::Held(left)) => Err(Some(left)),
            Err(Lost::Start(_)) => Err(Some(Duration::ZERO)),
            Err(ended) => Ok(vec![Err(lost(ended).why().to_owned()); sizes.len()]),
        }
    }
}

/// A [`Drawn`] reply's pixels, or why it has none.
fn pixels(drawn: Drawn) -> Result<Vec<u32>, String> {
    match drawn {
        Drawn::Picture { pixels, .. } => Ok(pixels),
        Drawn::TooLarge => Err(format!("an svg past {FILE_MAX} bytes")),
        Drawn::Refused(why) | Drawn::Failed(why) => Err(why),
    }
}

/// Writes the request for `file` at `sizes` to `to` and reads one reply per size from `from`. A
/// [`Drawn::Failed`] reply is an error: reprise-decode reads no further request.
fn exchange(
    to: &mut impl Write,
    from: &mut impl Read,
    file: &[u8],
    sizes: &[u32],
    images: bool,
) -> io::Result<Vec<Drawn>> {
    let request = SvgRequest {
        len: file.len() as u64,
        images,
        sizes: sizes.to_vec(),
    };
    to.write_all(&request.to_bytes())?;
    to.write_all(file)?;
    let mut reply = |side| match Drawn::read_from(from, side)? {
        Drawn::Failed(why) => Err(io::Error::other(format!("reprise-decode failed: {why}"))),
        drawn => Ok(drawn),
    };
    sizes.iter().map(|&side| reply(side)).collect()
}

/// Why a request got no reply, as a [`NoPicture`]: [`NoPicture::Unreadable`] past the deadline,
/// else [`NoPicture::Broken`].
fn lost(lost: Lost) -> NoPicture {
    let (error, ended) = match lost {
        Lost::Start(e) => return NoPicture::Broken(format!("cannot start reprise-decode: {e}")),
        Lost::Held(left) => {
            return NoPicture::Broken(format!(
                "reprise-decode ended in its first request {FAILED_STARTS} times or more in a \
                 row; the next starts in {} ms",
                left.as_millis()
            ));
        }
        Lost::Ended { ended, .. } if ended.late => {
            return NoPicture::Unreadable(
                "reprise-decode ran past its deadline and was killed".into(),
            );
        }
        Lost::Ended { error, ended } => (error, ended),
    };
    let how = match ended.status {
        Ok(s) => match s.signal() {
            Some(libc::SIGSYS) => {
                "was killed by SIGSYS: a system call outside its seccomp filter".into()
            }
            Some(signal) => format!("was killed by {}", signal_name(signal)),
            None => format!("stopped ({s})"),
        },
        Err(e) => format!("was lost: {e}"),
    };
    NoPicture::Broken(format!(
        "reprise-decode {how} ({error}); it said: {}",
        ended.said.trim()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::REPLY_UNREADABLE;

    fn picture(side: u32) -> Drawn {
        Drawn::Picture {
            side,
            pixels: vec![side; (side * side) as usize],
        }
    }

    #[test]
    fn every_size_of_an_icon_goes_in_one_request_and_its_replies_come_back_in_order() {
        let sizes = [16, 24, 32, 48];
        let mut answers = Vec::new();
        for &side in &sizes {
            picture(side).write_to(&mut answers).unwrap();
        }
        let mut written = Vec::new();
        let drawn = exchange(
            &mut written,
            &mut answers.as_slice(),
            b"<svg/>",
            &sizes,
            true,
        );
        assert_eq!(drawn.unwrap(), sizes.map(picture));
        let mut written = written.as_slice();
        let request = SvgRequest::read_from(&mut written).unwrap().unwrap();
        assert_eq!(
            request,
            Ok(SvgRequest {
                len: 6,
                images: true,
                sizes: sizes.to_vec()
            })
        );
        assert_eq!(written, b"<svg/>", "the file follows its one request");
    }

    #[test]
    fn a_refusal_is_a_reply_and_a_failure_an_error() {
        let mut answers = Vec::new();
        Drawn::Refused("past the render budget".into())
            .write_to(&mut answers)
            .unwrap();
        picture(2).write_to(&mut answers).unwrap();
        let drawn = exchange(
            &mut Vec::new(),
            &mut answers.as_slice(),
            b"x",
            &[3, 2],
            false,
        );
        assert_eq!(
            drawn.unwrap(),
            [Drawn::Refused("past the render budget".into()), picture(2)]
        );
        let mut failed = Vec::new();
        Drawn::Failed("0 sizes asked".into())
            .write_to(&mut failed)
            .unwrap();
        let error = exchange(&mut Vec::new(), &mut failed.as_slice(), b"x", &[2], false);
        assert_eq!(
            error.unwrap_err().to_string(),
            "reprise-decode failed: 0 sizes asked"
        );
        let cut = [REPLY_UNREADABLE, 9];
        let error = exchange(&mut Vec::new(), &mut &cut[..], b"x", &[2], false);
        assert_eq!(error.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_size_out_of_range_or_a_file_too_long_is_answered_without_reprise_decode() {
        let client = SvgClient::new("/nonexistent/reprise-decode".into());
        assert_eq!(
            client.draw(b"<svg/>", &[0, SIDE_MAX + 1], false),
            Ok(vec![
                Drawn::Refused("a size of 0 px".into()),
                Drawn::Refused(format!("a size of {} px", SIDE_MAX + 1)),
            ])
        );
        let long = vec![b' '; FILE_MAX as usize + 1];
        assert_eq!(
            client.draw(&long, &[16, 0], false),
            Ok(vec![
                Drawn::TooLarge,
                Drawn::Refused("a size of 0 px".into())
            ])
        );
        assert_eq!(client.pid(), None, "nothing was started");
        let Err(NoPicture::Broken(why)) = client.draw(b"<svg/>", &[16], false) else {
            panic!("no reprise-decode to start")
        };
        assert!(why.starts_with("cannot start reprise-decode: "), "{why}");
    }
}
