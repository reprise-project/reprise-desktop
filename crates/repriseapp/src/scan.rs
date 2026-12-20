//! Scanning through SANE's `scanimage`, run as a child process: the scanners it finds, the
//! sources, modes and resolutions a scanner offers, and a scan as PNG bytes read from its stdout.
//! Every run has a deadline and blocks, so callers run these off the event loop; they word
//! [`Error`] themselves.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reprisefs::subprocess;
use reprisekit::tr;

pub const PROGRAM: &str = "scanimage";

/// Listing the scanners and reading one's options; network discovery takes a few seconds.
const ASK_WITHIN: Duration = Duration::from_secs(45);
/// A scan: a slow scanner at a high resolution takes minutes.
const SCAN_WITHIN: Duration = Duration::from_secs(10 * 60);
const POLL: Duration = Duration::from_millis(100);
/// How long stderr gets to reach its end once the program is gone.
const DRAIN: Duration = Duration::from_millis(250);
/// The most scanners listed.
const MAX_DEVICES: usize = 64;
/// The longest error line kept from stderr, short enough for a dialog's note.
pub const MAX_ERROR_CHARS: usize = 120;
/// One device per line: name, vendor, model and type, tab-separated (`scanimage -f`).
const LIST_FORMAT: &str = "%d\t%v\t%m\t%t%n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// SANE's device name, which `--device-name` takes.
    pub name: String,
    pub vendor: String,
    pub model: String,
    /// SANE's word for the kind of device, such as "flatbed scanner".
    pub kind: String,
}

impl Device {
    /// The vendor, empty for SANE's placeholder "Noname".
    pub fn maker(&self) -> &str {
        match self.vendor.trim() {
            v if v.eq_ignore_ascii_case("noname") => "",
            v => v,
        }
    }

    /// The maker and model, or the device name when it gives neither.
    pub fn label(&self) -> String {
        let label = format!("{} {}", self.maker(), self.model.trim());
        match label.trim() {
            "" => self.name.clone(),
            l => l.to_string(),
        }
    }
}

/// Each device's [`Device::label`], with the device name after it where two labels are the same.
pub fn labels(devices: &[Device]) -> Vec<String> {
    let plain: Vec<String> = devices.iter().map(Device::label).collect();
    (devices.iter().zip(&plain))
        .map(|(d, l)| match plain.iter().filter(|o| *o == l).count() {
            1 => l.clone(),
            _ => tr!(
                "scan-device-repeated",
                label = l.as_str(),
                device = d.name.as_str()
            ),
        })
        .collect()
}

/// The scanners in `scanimage -f` output written with [`LIST_FORMAT`]; other lines are skipped.
pub fn parse_devices(out: &str) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();
    for line in out.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [name, vendor, model, kind] = f[..] else {
            continue;
        };
        if name.is_empty() || devices.iter().any(|d| d.name == name) {
            continue;
        }
        devices.push(Device {
            name: name.into(),
            vendor: vendor.into(),
            model: model.into(),
            kind: kind.into(),
        });
        if devices.len() == MAX_DEVICES {
            break;
        }
    }
    devices
}

/// A colour mode, which each backend spells its own way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Colour,
    Grey,
    BlackWhite,
}

impl Mode {
    /// The mode a backend's `--mode` value names; `None` for one such as halftone.
    pub fn of(word: &str) -> Option<Mode> {
        let w = word.to_ascii_lowercase();
        if w.contains("color") || w.contains("colour") {
            Some(Mode::Colour)
        } else if w.contains("gray") || w.contains("grey") {
            Some(Mode::Grey)
        } else if w.contains("lineart") || w.contains("binary") || w.contains("black") {
            Some(Mode::BlackWhite)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Resolutions {
    /// The scanner names none; the scan takes its default.
    #[default]
    Unknown,
    List(Vec<u32>),
    /// Every value from the first to the second, in dpi.
    Range(u32, u32),
}

impl Resolutions {
    /// The dpi values offered: those of [`COMMON_DPI`] the scanner takes, else its own list.
    pub fn offered(&self) -> Vec<u32> {
        match self {
            Resolutions::Unknown => Vec::new(),
            Resolutions::List(l) => {
                let common: Vec<u32> = COMMON_DPI.into_iter().filter(|d| l.contains(d)).collect();
                if common.is_empty() { l.clone() } else { common }
            }
            Resolutions::Range(lo, hi) => COMMON_DPI
                .into_iter()
                .filter(|d| (lo..=hi).contains(&d))
                .collect(),
        }
    }

    /// The resolution a preview scans at: [`PREVIEW_DPI`] or the nearest the scanner takes.
    pub fn preview(&self) -> Option<u32> {
        match self {
            Resolutions::Unknown => None,
            Resolutions::List(l) => l
                .iter()
                .copied()
                .filter(|&d| d >= PREVIEW_DPI)
                .min()
                .or_else(|| l.iter().copied().max()),
            Resolutions::Range(lo, hi) => Some(PREVIEW_DPI.clamp(*lo, *hi)),
        }
    }
}

/// The resolutions offered when the scanner takes them.
pub const COMMON_DPI: [u32; 7] = [75, 100, 150, 200, 300, 600, 1200];
pub const PREVIEW_DPI: u32 = 50;
/// The resolution picked first when offered.
pub const DEFAULT_DPI: u32 = 150;

/// What a scanner offers, read from `scanimage -A`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    /// The backend's names for its sources ("Flatbed", "ADF"), shown as they are.
    pub sources: Vec<String>,
    /// Each mode offered with the backend's word for it, in the backend's order.
    pub modes: Vec<(Mode, String)>,
    pub resolutions: Resolutions,
}

/// The `--source`, `--mode` and `--resolution` options in `scanimage -A` output. A line reads
/// `--name A|B|C [default]`; an option whose default is `[inactive]` is left out.
pub fn parse_caps(out: &str) -> Caps {
    let mut caps = Caps::default();
    for line in out.lines() {
        let Some((name, rest)) = line
            .trim_start()
            .strip_prefix("--")
            .and_then(|l| l.split_once(' '))
        else {
            continue;
        };
        let rest = rest.trim();
        let values = match rest.rfind(" [") {
            Some(i) if rest.ends_with(']') => {
                if &rest[i + 2..rest.len() - 1] == "inactive" {
                    continue;
                }
                &rest[..i]
            }
            _ => rest,
        };
        let values = values.split(" (in steps of").next().unwrap_or("").trim();
        match name {
            "source" => {
                caps.sources = values
                    .split('|')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
            }
            "mode" => {
                caps.modes.clear();
                for word in values.split('|').map(str::trim) {
                    if let Some(m) = Mode::of(word)
                        && !caps.modes.iter().any(|(k, _)| *k == m)
                    {
                        caps.modes.push((m, word.to_string()));
                    }
                }
            }
            "resolution" => caps.resolutions = parse_resolutions(values),
            _ => {}
        }
    }
    caps
}

fn parse_resolutions(values: &str) -> Resolutions {
    let values = values.trim_end_matches("dpi");
    let num = |s: &str| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| *v >= 1.0 && *v < 1e6)
    };
    if let Some((lo, hi)) = values.split_once("..") {
        return match (num(lo), num(hi)) {
            (Some(lo), Some(hi)) if lo.ceil() <= hi.floor() => {
                Resolutions::Range(lo.ceil() as u32, hi.floor() as u32)
            }
            _ => Resolutions::Unknown,
        };
    }
    let mut list: Vec<u32> = values
        .split('|')
        .filter_map(num)
        .map(|v| v as u32)
        .collect();
    list.sort_unstable();
    list.dedup();
    if list.is_empty() {
        Resolutions::Unknown
    } else {
        Resolutions::List(list)
    }
}

/// One scan: the device, the source and mode in the backend's words, and the resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub device: String,
    pub source: Option<String>,
    pub mode: Option<String>,
    pub dpi: Option<u32>,
}

impl Request {
    /// `scanimage`'s arguments, each option and its value as one argument, writing PNG to stdout.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec![
            format!("--device-name={}", self.device),
            "--format=png".to_string(),
        ];
        if let Some(s) = &self.source {
            a.push(format!("--source={s}"));
        }
        if let Some(m) = &self.mode {
            a.push(format!("--mode={m}"));
        }
        if let Some(d) = self.dpi {
            a.push(format!("--resolution={d}"));
        }
        a
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// `scanimage` is not installed.
    Missing,
    /// It ended with an error: its last line on stderr.
    Failed(String),
    Timeout,
    Cancelled,
    /// It wrote more than the cap.
    TooLarge,
}

/// The scanners SANE finds.
pub fn list() -> Result<Vec<Device>, Error> {
    ask(&["--formatted-device-list", LIST_FORMAT]).map(|out| parse_devices(&out))
}

/// What scanner `device` offers.
pub fn caps(device: &str) -> Result<Caps, Error> {
    let name = format!("--device-name={device}");
    ask(&[&name, "--all-options"]).map(|out| parse_caps(&out))
}

fn ask(args: &[&str]) -> Result<String, Error> {
    let mut cmd = Command::new(PROGRAM);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match subprocess::run(&mut cmd, ASK_WITHIN) {
        Ok(ran) if ran.status.success() => Ok(ran.stdout),
        Ok(ran) => Err(Error::Failed(last_line(&ran.stderr))),
        Err(subprocess::Error::Spawn(e)) => Err(spawn_error(e)),
        Err(subprocess::Error::Timeout) => Err(Error::Timeout),
        Err(e @ (subprocess::Error::Wait(_) | subprocess::Error::TooMuch)) => {
            Err(Error::Failed(e.to_string()))
        }
    }
}

/// Scans `req`: the PNG bytes, at most `cap` of them. Setting `cancel` ends the scan.
pub fn scan(req: &Request, cap: usize, cancel: &AtomicBool) -> Result<Vec<u8>, Error> {
    let mut cmd = Command::new(PROGRAM);
    cmd.args(req.args());
    run_capped(cmd, cap, SCAN_WITHIN, cancel)
}

/// Runs `cmd` in a process group of its own, reading its stdout up to `cap` bytes until it ends,
/// `within` passes or `cancel` is set; then the group is killed, taking what it left running.
fn run_capped(
    mut cmd: Command,
    cap: usize,
    within: Duration,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, Error> {
    let end = Instant::now() + within;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    subprocess::die_with_thread(&mut cmd);
    let mut child = cmd.spawn().map_err(spawn_error)?;
    let group = child.id() as libc::pid_t;
    let (tx, stderr) = std::sync::mpsc::channel();
    if let Some(mut e) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut tail = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = e.read(&mut buf) {
                tail.extend_from_slice(&buf[..n]);
                let over = tail.len().saturating_sub(4096);
                tail.drain(..over);
            }
            let _ = tx.send(String::from_utf8_lossy(&tail).into_owned());
        });
    }
    let read = match child.stdout.take() {
        Some(out) => read_out(out, cap, end, cancel),
        None => Ok(Vec::new()),
    };
    // Once stdout ends the program gets until the deadline to exit. Unreaped, its pid still
    // names its group; once someone else reaped it, the group may name another's processes.
    let (mut exited, mut ours) = (false, true);
    while read.is_ok() && Instant::now() < end {
        match subprocess::ended(group) {
            Some(false) => std::thread::sleep(POLL / 5),
            Some(true) => {
                exited = true;
                break;
            }
            None => {
                (exited, ours) = (true, false);
                break;
            }
        }
    }
    if ours {
        subprocess::kill_group(group);
    }
    let status = child.wait();
    if !exited {
        read?;
        return Err(Error::Timeout);
    }
    let errors = stderr.recv_timeout(DRAIN).unwrap_or_default();
    let bytes = read?;
    match status {
        Ok(s) if s.success() => Ok(bytes),
        Ok(_) => Err(Error::Failed(last_line(&errors))),
        Err(e) => Err(Error::Failed(e.to_string())),
    }
}

fn read_out(
    mut out: std::process::ChildStdout,
    cap: usize,
    end: Instant,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if Instant::now() >= end {
            return Err(Error::Timeout);
        }
        let mut pfd = libc::pollfd {
            fd: out.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` is one live `pollfd`, matching the count of 1.
        let n = unsafe { libc::poll(&mut pfd, 1, POLL.as_millis() as i32) };
        if n <= 0 {
            continue;
        }
        match out.read(&mut buf) {
            Ok(0) => return Ok(bytes),
            Ok(n) if bytes.len() + n > cap => return Err(Error::TooLarge),
            Ok(n) => bytes.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Failed(e.to_string())),
        }
    }
}

fn spawn_error(e: std::io::Error) -> Error {
    match e.kind() {
        std::io::ErrorKind::NotFound => Error::Missing,
        _ => Error::Failed(e.to_string()),
    }
}

/// The last non-empty line of `text`, cut to [`MAX_ERROR_CHARS`].
fn last_line(text: &str) -> String {
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or_default()
        .chars()
        .take(MAX_ERROR_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_BACKEND: &str = "All options specific to device `test:0':
  Scan Mode:
    --mode Gray|Color [Gray]
        Selects the scan mode (e.g., lineart, monochrome, or color).
    --depth 1|8|16 [8]
        Number of bits per sample, typical values are 1 for \"line-art\" and 8
        for multibit scans.
    --hand-scanner[=(yes|no)] [no]
    --resolution 1..1200dpi (in steps of 1) [50]
        Sets the resolution of the scanned image.
    --source Flatbed|Automatic Document Feeder [Flatbed]
        If Automatic Document Feeder is selected, the feeder will be 'empty'
  Geometry:
    -l 0..200mm (in steps of 1) [0]
";

    #[test]
    fn devices_are_read_one_per_line_and_other_lines_skipped() {
        let out = "test:0\tNoname\tfrontend-tester\tvirtual device\n\
                   airscan:e0:Office MFP\teSCL\tOffice MFP\teSCL network scanner\n\
                   \n\
                   No scanners were identified.\n\
                   test:0\tNoname\tfrontend-tester\tvirtual device\n";
        let d = parse_devices(out);
        assert_eq!(d.len(), 2, "the repeat and the note are dropped: {d:?}");
        assert_eq!(d[0].name, "test:0");
        assert_eq!(d[0].label(), "frontend-tester");
        assert_eq!(d[1].name, "airscan:e0:Office MFP");
        assert_eq!(d[1].kind, "eSCL network scanner");
        let bare = Device {
            name: "net:host:x".into(),
            vendor: String::new(),
            model: " ".into(),
            kind: String::new(),
        };
        assert_eq!(bare.label(), "net:host:x");
    }

    #[test]
    fn two_scanners_of_one_model_are_told_apart_by_their_device_names() {
        let out = "test:0\tNoname\tfrontend-tester\tvirtual device\n\
                   test:1\tNoname\tfrontend-tester\tvirtual device\n\
                   airscan:e0:Office MFP\teSCL\tOffice MFP\teSCL network scanner\n";
        assert_eq!(
            labels(&parse_devices(out)),
            [
                "frontend-tester (test:0)",
                "frontend-tester (test:1)",
                "eSCL Office MFP"
            ]
        );
        assert!(labels(&[]).is_empty());
    }

    #[test]
    fn options_give_sources_modes_and_a_resolution_range() {
        let caps = parse_caps(TEST_BACKEND);
        assert_eq!(caps.sources, ["Flatbed", "Automatic Document Feeder"]);
        assert_eq!(
            caps.modes,
            [
                (Mode::Grey, "Gray".to_string()),
                (Mode::Colour, "Color".to_string())
            ]
        );
        assert_eq!(caps.resolutions, Resolutions::Range(1, 1200));
        assert_eq!(caps.resolutions.offered(), COMMON_DPI);
        assert_eq!(caps.resolutions.preview(), Some(PREVIEW_DPI));
    }

    #[test]
    fn a_resolution_list_offers_its_common_values_and_inactive_options_are_left_out() {
        let caps = parse_caps(
            "    --mode Color|Gray|Lineart|Halftone [Color]\n\
             \x20   --resolution 75|150|300|600|2400dpi [300]\n\
             \x20   --source ADF [inactive]\n",
        );
        assert!(caps.sources.is_empty());
        let modes: Vec<Mode> = caps.modes.iter().map(|(m, _)| *m).collect();
        assert_eq!(modes, [Mode::Colour, Mode::Grey, Mode::BlackWhite]);
        assert_eq!(caps.resolutions.offered(), [75, 150, 300, 600]);
        assert_eq!(caps.resolutions.preview(), Some(75));
        let odd = parse_caps("--resolution 90|180dpi [90]\n");
        assert_eq!(
            odd.resolutions.offered(),
            [90, 180],
            "no common value: its own"
        );
        assert_eq!(parse_caps("").resolutions.preview(), None);
        let between = parse_caps("--resolution 1.5..1.9dpi [1.7]\n");
        assert_eq!(
            between.resolutions,
            Resolutions::Unknown,
            "no whole dpi in the range"
        );
        assert_eq!(between.resolutions.preview(), None);
    }

    #[test]
    fn a_request_maps_each_pick_to_one_argument() {
        let req = Request {
            device: "airscan:e0:Office MFP".into(),
            source: Some("Automatic Document Feeder".into()),
            mode: Some("Gray".into()),
            dpi: Some(300),
        };
        assert_eq!(
            req.args(),
            [
                "--device-name=airscan:e0:Office MFP",
                "--format=png",
                "--source=Automatic Document Feeder",
                "--mode=Gray",
                "--resolution=300",
            ]
        );
        let bare = Request {
            device: "test:0".into(),
            source: None,
            mode: None,
            dpi: None,
        };
        assert_eq!(bare.args(), ["--device-name=test:0", "--format=png"]);
    }

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script]);
        cmd
    }

    #[test]
    fn a_scan_reads_stdout_and_a_failure_gives_the_last_error_line() {
        let never = AtomicBool::new(false);
        let out = run_capped(sh("printf png"), 16, SCAN_WITHIN, &never);
        assert_eq!(out, Ok(b"png".to_vec()));
        let failed = run_capped(
            sh("echo one >&2; echo 'scanimage: no device' >&2; exit 1"),
            16,
            SCAN_WITHIN,
            &never,
        );
        assert_eq!(failed, Err(Error::Failed("scanimage: no device".into())));
        let big = run_capped(sh("head -c 64 /dev/zero"), 16, SCAN_WITHIN, &never);
        assert_eq!(big, Err(Error::TooLarge));
    }

    #[test]
    fn what_a_scan_leaves_running_is_killed_when_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left");
        let script = format!(
            "printf png; sleep 60 >/dev/null & echo $! >{}",
            left.display()
        );
        let out = run_capped(sh(&script), 16, SCAN_WITHIN, &AtomicBool::new(false));
        assert_eq!(out, Ok(b"png".to_vec()));
        let pid = std::fs::read_to_string(&left).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let alive = || {
            let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.trim()));
            let stat = stat.unwrap_or_default();
            let state = stat
                .rsplit_once(')')
                .and_then(|(_, r)| r.trim_start().chars().next());
            !matches!(state, None | Some('Z' | 'X'))
        };
        while alive() {
            assert!(Instant::now() < until, "the sleep it left is killed");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn cancel_and_the_deadline_end_a_scan_that_hangs() {
        let started = Instant::now();
        let cancel = AtomicBool::new(true);
        let out = run_capped(sh("sleep 30"), 16, SCAN_WITHIN, &cancel);
        assert_eq!(out, Err(Error::Cancelled));
        let never = AtomicBool::new(false);
        let out = run_capped(sh("sleep 30"), 16, Duration::from_millis(200), &never);
        assert_eq!(out, Err(Error::Timeout));
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "neither waits it out"
        );
    }
}
