//! The command line the compositor starts a recording with.

use std::ffi::OsString;
use std::os::fd::RawFd;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    /// The inherited descriptor of the empty file the movie goes into.
    pub fd: RawFd,
    /// The output's connector name.
    pub output: String,
    /// The output's refresh rate, in whole hertz.
    pub refresh: Option<u32>,
    /// The part of the output recorded, in its logical pixels; None for all of it.
    pub area: Option<Area>,
    /// Record what plays too.
    pub sound: bool,
    /// Mix the default source into what plays; only with `sound`.
    pub microphone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Record(Args),
    /// Print the encoders and audio codecs that work here.
    Probe,
}

pub const USAGE: &str = "usage: reprise-record --fd N --output NAME [--refresh HZ] \
                         [--area X,Y,WIDTH,HEIGHT] [--sound [--microphone]]\n       \
                         reprise-record --probe";

/// Takes the switches only in the order [`USAGE`] names them.
pub fn parse(args: &[OsString]) -> Option<Command> {
    let args: Vec<&str> = args.iter().map(|a| a.to_str()).collect::<Option<_>>()?;
    let (fd, output, rest) = match args.as_slice() {
        ["--probe"] => return Some(Command::Probe),
        ["--fd", fd, "--output", output, rest @ ..] => (fd.parse().ok()?, output.to_string(), rest),
        _ => return None,
    };
    let (refresh, rest) = match rest {
        ["--refresh", hz, rest @ ..] => (Some(hz.parse().ok()?), rest),
        _ => (None, rest),
    };
    let (area, rest) = match rest {
        ["--area", area, rest @ ..] => (Some(parse_area(area)?), rest),
        _ => (None, rest),
    };
    let (sound, microphone) = match rest {
        [] => (false, false),
        ["--sound"] => (true, false),
        ["--sound", "--microphone"] => (true, true),
        _ => return None,
    };
    Some(Command::Record(Args { fd, output, refresh, area, sound, microphone }))
}

fn parse_area(text: &str) -> Option<Area> {
    let n: Vec<i32> = text.split(',').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match n[..] {
        [x, y, width, height] => Some(Area { x, y, width, height }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compositors_lines_are_read_and_others_refused() {
        let parse = |line: &str| parse(&line.split(' ').map(OsString::from).collect::<Vec<_>>());
        let whole = Args {
            fd: 7,
            output: "DP-1".into(),
            refresh: None,
            area: None,
            sound: false,
            microphone: false,
        };
        let area = Area { x: 10, y: -4, width: 300, height: 200 };
        for (line, read) in [
            ("--probe", Some(Command::Probe)),
            ("--fd 7 --output DP-1", Some(Command::Record(whole.clone()))),
            (
                "--fd 7 --output DP-1 --refresh 144 --area 10,-4,300,200 --sound",
                Some(Command::Record(Args {
                    refresh: Some(144),
                    area: Some(area),
                    sound: true,
                    ..whole.clone()
                })),
            ),
            (
                "--fd 7 --output DP-1 --sound --microphone",
                Some(Command::Record(Args { sound: true, microphone: true, ..whole })),
            ),
            ("--fd 7 --output DP-1 --microphone", None),
        ] {
            assert_eq!(parse(line), read, "{line}");
        }
    }
}
