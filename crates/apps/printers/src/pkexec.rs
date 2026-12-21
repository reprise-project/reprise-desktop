//! Printer changes through `pkexec` and CUPS's own tools, for an account cupsd refuses on a
//! system without cups-pk-helper. Each change is one command, so one password prompt: adding,
//! deleting, pausing and resuming a printer, and cupsd's device search. Any other change stays
//! [`Error::NeedsHelper`].
//!
//! No shell runs: each argument is its own, a value always follows its flag, a printer name
//! keeps to CUPS's naming rules and holds no `@` nor starts with `-`, no argument holds a control
//! character, and an address holding a password is refused. A driver file reaches lpadmin as a
//! sealed copy of what the account read, never by its name. The tools talk to cupsd's own socket.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use reprisekit::{kit_tr, tr};

use crate::cups::{Device, Driver, Error, NewPrinter, Result, sentence, without_userinfo};
use crate::http::Server;
use crate::pkhelper::Call;

const PKEXEC: &str = "/usr/bin/pkexec";
const SOCKET: &str = "/run/cups/cups.sock";
/// lpadmin opens its `-P` file by name more than once: through this name each open reaches the
/// sealed copy [`add`] hands it as stdin, and no file the account could swap.
const STDIN: &str = "/dev/stdin";
/// Where Arch and Debian keep CUPS's admin tools.
const TOOL_DIRS: [&str; 2] = ["/usr/sbin", "/usr/bin"];
/// The password prompt's own limit, then the tool's run: an IPP Everywhere add asks the printer.
const LIMIT: Duration = Duration::from_secs(reprisebus::polkit::PROMPT_TIMEOUT.as_secs() + 60);
/// CUPS's longest printer name, in bytes.
const MAX_NAME: usize = 127;

/// Whether changes may go this way: pkexec and lpadmin are installed and cupsd is reached
/// through its own socket, which root's tools use too.
pub fn available(server: &Server) -> bool {
    matches!(server, Server::Socket(p) if p == Path::new(SOCKET))
        && Path::new(PKEXEC).is_file()
        && tool("lpadmin").is_some()
}

fn tool(name: &str) -> Option<PathBuf> {
    (TOOL_DIRS.iter())
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

/// A CUPS tool and its arguments, `-h` and the socket left out.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub tool: &'static str,
    pub args: Vec<String>,
}

/// The one command making `calls`, or `None` when they are not a change this way makes or an
/// argument fails its check.
pub(crate) fn command(calls: &[Call]) -> Option<Run> {
    let (tool, args) = match calls {
        [Call::PrinterDelete(n)] => ("lpadmin", vec!["-x", name(n)?]),
        [Call::PrinterSetEnabled(n, on)] => {
            let tool = if *on { "cupsenable" } else { "cupsdisable" };
            (tool, vec![name(n)?])
        }
        _ => return None,
    };
    checked(tool, args)
}

/// The one `lpadmin` adding `p` unshared, enabled and accepting. A driver file is read from
/// stdin, which [`add`] fills with the bytes the account read.
pub(crate) fn add_command(p: &NewPrinter) -> Result<Run> {
    if holds_userinfo(&p.device_uri) {
        return Err(Error::Refused(tr!("pkexec-uri-password")));
    }
    let driver = match &p.driver {
        Driver::Everywhere => ["-m", "everywhere"],
        Driver::Ppd(ppd) if !ppd.is_empty() => ["-m", ppd.as_str()],
        Driver::Ppd(_) => return Err(Error::NeedsHelper),
        Driver::File(_) => ["-P", STDIN],
    };
    let name = name(&p.name).ok_or_else(|| {
        Error::Refused(if p.name.starts_with('-') {
            tr!("pkexec-name-hyphen")
        } else if p.name.len() > MAX_NAME {
            tr!("folder-name-too-long")
        } else {
            tr!("folder-name-characters")
        })
    })?;
    if p.device_uri.is_empty() {
        return Err(Error::NeedsHelper);
    }
    let mut args = vec!["-p", name, "-v", p.device_uri.as_str()];
    args.extend(driver);
    args.extend(["-D", p.info.as_str(), "-L", p.location.as_str()]);
    args.extend(["-o", "printer-is-shared=false", "-E"]);
    checked("lpadmin", args).ok_or_else(|| Error::Refused(tr!("pkexec-control-character")))
}

/// Whether `uri`'s authority, up to the first `/`, `?` or `#`, holds an `@`: a user name and
/// maybe a password, which must not reach root's command line.
fn holds_userinfo(uri: &str) -> bool {
    let rest = match uri.split_once("://") {
        Some((_, rest)) => rest,
        None => uri.split_once(':').map_or("", |(_, rest)| rest),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest[..end].contains('@')
}

/// `args` for `tool` when none holds a control character.
fn checked(tool: &'static str, args: Vec<&str>) -> Option<Run> {
    if args.iter().any(|a| a.chars().any(char::is_control)) {
        return None;
    }
    Some(Run {
        tool,
        args: args.into_iter().map(String::from).collect(),
    })
}

/// `n` when cupsd would take it for a printer name and no tool would read it as an option. It
/// holds no `@` either: lpadmin checks a name only up to one.
fn name(n: &str) -> Option<&str> {
    let bad = |c: char| c <= ' ' || c == '\x7f' || "/\\?'\"#@".contains(c);
    (!n.is_empty() && n.len() <= MAX_NAME && !n.starts_with('-') && !n.contains(bad)).then_some(n)
}

/// Makes `calls` as root after the password prompt. Calls this way cannot make are
/// [`Error::NeedsHelper`]; no calls is nothing to do.
pub fn run(calls: &[Call]) -> Result<()> {
    if calls.is_empty() {
        return Ok(());
    }
    let run = command(calls).ok_or(Error::NeedsHelper)?;
    exec(&run, None).map(drop).map_err(Error::from)
}

/// How a run through pkexec failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// Before the tool ran or could finish: a refused argument, the prompt, a missing tool, the
    /// time limit.
    Before(Error),
    /// The tool ran as root and exited non-zero.
    Tool(Error),
}

impl From<Failed> for Error {
    fn from(f: Failed) -> Error {
        match f {
            Failed::Before(e) | Failed::Tool(e) => e,
        }
    }
}

/// Adds `p` as root after the password prompt. `ppd` is the driver file's bytes as the account
/// read them, for a [`Driver::File`].
pub fn add(p: &NewPrinter, ppd: Option<&[u8]>) -> std::result::Result<(), Failed> {
    let run = add_command(p).map_err(Failed::Before)?;
    let stdin = match (&p.driver, ppd) {
        (Driver::File(_), Some(bytes)) => Some(sealed(bytes).map_err(|e| {
            log::warn!("a sealed copy of the driver file: {e}");
            Failed::Before(Error::Refused(tr!("pkexec-failed", tool = run.tool)))
        })?),
        (Driver::File(_), None) => return Err(Failed::Before(Error::NeedsHelper)),
        _ => None,
    };
    exec(&run, stdin).map(drop)
}

/// `bytes` in a sealed memfd, read from its start: no later write changes what root reads.
fn sealed(bytes: &[u8]) -> std::io::Result<File> {
    // SAFETY: the name is a NUL-terminated literal; a non-negative return is a new fd we own.
    let fd =
        unsafe { libc::memfd_create(c"ppd".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` was just created and nothing else holds it.
    let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    file.write_all(bytes)?;
    file.rewind()?;
    let seals = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
    // SAFETY: `file` holds a valid fd for the call.
    if unsafe {
        libc::fcntl(
            std::os::fd::AsRawFd::as_raw_fd(&file),
            libc::F_ADD_SEALS,
            seals,
        )
    } < 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(file)
}

/// What cupsd's backends find within `secs` seconds, the `exclude` schemes left out, read as root
/// after the password prompt.
pub fn devices(secs: i32, exclude: &[&str]) -> Result<Vec<Device>> {
    let exclude = exclude.join(",");
    let args = [
        "-l",
        "--timeout",
        &secs.to_string(),
        "--exclude-schemes",
        &exclude,
        "-v",
    ];
    let run = Run {
        tool: "lpinfo",
        args: args.map(String::from).to_vec(),
    };
    Ok(parse_devices(&exec(&run, None).map_err(Error::from)?))
}

/// The devices `lpinfo -l -v` lists: a `Device: uri = ...` line, then a `key = value` line for
/// each other attribute.
pub(crate) fn parse_devices(out: &str) -> Vec<Device> {
    let mut found: Vec<Vec<(String, String)>> = Vec::new();
    for line in out.lines() {
        let (head, value) = match line.split_once(" = ") {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (line.trim().trim_end_matches(" =").trim_end_matches('='), ""),
        };
        let key = match head {
            "Device: uri" => {
                found.push(Vec::new());
                "device-uri".to_string()
            }
            "make-and-model" => "device-make-and-model".into(),
            "device-id" => "device-id".into(),
            k => format!("device-{k}"),
        };
        if let Some(d) = found.last_mut() {
            d.push((key, value.to_string()));
        }
    }
    (found.iter())
        .map(|d| {
            Device::from_attrs(|k| {
                (d.iter().find(|(key, _)| key == k)).map_or_else(String::new, |(_, v)| v.clone())
            })
        })
        .collect()
}

/// Runs `run` through pkexec with `stdin` (else nothing) and returns what it printed.
fn exec(run: &Run, stdin: Option<File>) -> std::result::Result<String, Failed> {
    let before = |e| Failed::Before(Error::Refused(e));
    let path = tool(run.tool).ok_or_else(|| before(tr!("pkexec-no-tool", tool = run.tool)))?;
    let what = without_userinfo(&format!(
        "{PKEXEC} {} {}",
        path.display(),
        run.args.join(" ")
    ));
    let mut child = Command::new(PKEXEC)
        .arg(&path)
        .args(["-h", SOCKET])
        .args(&run.args)
        .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| before(format!("{PKEXEC}: {e}")))?;
    let stdout = reader(child.stdout.take());
    let stderr = reader(child.stderr.take());
    let status = waited(child, LIMIT).map_err(|e| before(format!("{PKEXEC}: {e}")))?;
    let Some(status) = status else {
        log::warn!("{what}: stopped waiting after {LIMIT:?}");
        return Err(before(kit_tr!("polkit-gave-up")));
    };
    let (out, err) = (joined(stdout), joined(stderr));
    let why = without_userinfo(err.trim());
    match status.code() {
        Some(0) => Ok(out),
        // pkexec's 126: the prompt dismissed; 127: not authorized, or pkexec failed.
        Some(126) => Err(Failed::Before(Error::Dismissed)),
        Some(127) if why.is_empty() || why.contains("Not authorized") => {
            Err(Failed::Before(Error::NotAuthorized))
        }
        code => {
            log::warn!("{what}: {status}: {why}");
            let e = Error::Refused(refusal(run.tool, &why));
            Err(if code == Some(127) {
                Failed::Before(e)
            } else {
                Failed::Tool(e)
            })
        }
    }
}

/// The last line `tool` wrote to stderr, without its `tool:` prefix, as a sentence.
fn refusal(tool: &str, stderr: &str) -> String {
    let line = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty());
    match line {
        Some(l) => sentence(
            l.strip_prefix(tool)
                .and_then(|l| l.strip_prefix(':'))
                .unwrap_or(l)
                .trim(),
        ),
        None => tr!("pkexec-failed", tool = tool),
    }
}

fn reader(pipe: Option<impl Read + Send + 'static>) -> Option<JoinHandle<String>> {
    let mut pipe = pipe?;
    Some(std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    }))
}

fn joined(h: Option<JoinHandle<String>>) -> String {
    h.and_then(|h| h.join().ok()).unwrap_or_default()
}

/// `child`'s exit once it exits within `limit`, else `None`: then it is killed and reaped on a
/// thread. The kill ends a pkexec still at its prompt, and polkitd drops that prompt; a tool
/// already running as root refuses it and is left to finish.
fn waited(mut child: Child, limit: Duration) -> std::io::Result<Option<ExitStatus>> {
    let until = Instant::now() + limit;
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(Some(s));
        }
        if Instant::now() >= until {
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lab(driver: Driver) -> NewPrinter {
        NewPrinter {
            name: "Lab".into(),
            device_uri: "ipp://lab.local/ipp/print".into(),
            driver,
            info: "Lab printer".into(),
            location: "-x Room 2".into(),
        }
    }

    fn args(r: Option<Run>) -> Option<(&'static str, String)> {
        r.map(|r| (r.tool, r.args.join("|")))
    }

    #[test]
    fn delete_pause_and_resume_are_one_command_each() {
        let cmd = |c: Call| args(command(&[c]));
        assert_eq!(
            cmd(Call::PrinterDelete("Lab".into())),
            Some(("lpadmin", "-x|Lab".into()))
        );
        assert_eq!(
            cmd(Call::PrinterSetEnabled("Lab".into(), false)),
            Some(("cupsdisable", "Lab".into()))
        );
        assert_eq!(
            cmd(Call::PrinterSetEnabled("Lab".into(), true)),
            Some(("cupsenable", "Lab".into()))
        );
    }

    #[test]
    fn an_add_is_one_lpadmin_that_unshares_enables_and_accepts() {
        assert_eq!(
            args(add_command(&lab(Driver::Everywhere)).ok()),
            Some((
                "lpadmin",
                "-p|Lab|-v|ipp://lab.local/ipp/print|-m|everywhere|-D|Lab printer|-L|-x Room 2\
                 |-o|printer-is-shared=false|-E"
                    .into()
            )),
            "a value starting with - stays the argument of its flag"
        );
        let ppd = add_command(&lab(Driver::Ppd("drv:///sample.drv/generic.ppd".into())));
        assert!(
            args(ppd.ok()).is_some_and(|(_, a)| a.contains("|-m|drv:///sample.drv/generic.ppd|"))
        );
    }

    #[test]
    fn a_driver_file_goes_in_on_stdin_never_by_its_name() {
        let file = add_command(&lab(Driver::File("/home/ann/lab.ppd".into())));
        let (_, a) = args(file.ok()).expect("a command");
        assert!(a.contains("|-P|/dev/stdin|"), "{a}");
        assert!(!a.contains("lab.ppd"), "{a}");
        assert_eq!(
            add(&lab(Driver::File("/home/ann/lab.ppd".into())), None),
            Err(Failed::Before(Error::NeedsHelper)),
            "no bytes, no add"
        );
    }

    #[test]
    fn the_sealed_copy_reads_back_from_its_start_and_refuses_writes() {
        let mut f = sealed(b"*PPD-Adobe: \"4.3\"\n").expect("memfd");
        let mut back = String::new();
        f.read_to_string(&mut back).expect("read");
        assert_eq!(back, "*PPD-Adobe: \"4.3\"\n");
        assert!(f.write_all(b"x").is_err(), "sealed against writes");
    }

    #[test]
    fn an_address_with_a_user_name_is_refused_in_words() {
        for uri in [
            "smb://ann:secret@server/lab",
            "smb://ann:it's@srv/lab",
            "smb://a:b)c@h",
            "smb://dom;u:p@h",
            "ipp://u:p@h/q",
            "ipp://u:p\"x@h/q",
            "ipp://u:p x@h/q",
            "socket:u:p@h",
        ] {
            let mut p = lab(Driver::Everywhere);
            p.device_uri = uri.into();
            match add_command(&p) {
                Err(Error::Refused(why)) => assert!(!why.contains("secret"), "{why}"),
                other => panic!("{uri} refused, got {other:?}"),
            }
        }
        for uri in [
            "ipp://h/q",
            "ipp://h/printers/a@b",
            "usb://HP/P1102?serial=A@B",
        ] {
            let mut p = lab(Driver::Everywhere);
            p.device_uri = uri.into();
            assert!(add_command(&p).is_ok(), "{uri} is taken");
        }
    }

    #[test]
    fn only_the_tools_own_failure_is_a_failed_tool() {
        let mut p = lab(Driver::Everywhere);
        p.device_uri = "smb://ann:secret@server/lab".into();
        assert!(matches!(add(&p, None), Err(Failed::Before(_))));
        p = lab(Driver::Everywhere);
        p.name = "-x".into();
        assert!(matches!(add(&p, None), Err(Failed::Before(_))));
        p = lab(Driver::Everywhere);
        p.info = "Lab\nprinter".into();
        assert!(matches!(add(&p, None), Err(Failed::Before(_))));
    }

    #[test]
    fn names_cupsd_or_a_tool_would_misread_make_no_command() {
        let none = |calls: &[Call]| assert_eq!(command(calls), None, "{calls:?}");
        let long = "p".repeat(128);
        for bad in [
            "",
            "-x",
            "a b",
            "a/b",
            "a#b",
            "a@b",
            "Lab@evil.example",
            "a?b",
            "a'b",
            "a\"b",
            "a\\b",
            "a\x7fb",
            "a\nb",
            "a\tb",
            "a\u{1b}b",
            &long,
        ] {
            none(&[Call::PrinterDelete(bad.into())]);
            none(&[Call::PrinterSetEnabled(bad.into(), false)]);
            let mut p = lab(Driver::Everywhere);
            p.name = bad.into();
            assert!(
                matches!(add_command(&p), Err(Error::Refused(_))),
                "{bad:?} is refused in words"
            );
        }
        assert_eq!(
            args(command(&[Call::PrinterDelete("Bürodrucker".into())])),
            Some(("lpadmin", "-x|Bürodrucker".into()))
        );
    }

    #[test]
    fn control_characters_anywhere_in_an_add_are_refused() {
        for c in ['\n', '\r', '\x7f', '\u{1b}', '\u{85}'] {
            for field in 0..4 {
                let mut p = lab(Driver::Ppd("drv:///sample.drv/generic.ppd".into()));
                let v = match field {
                    0 => &mut p.device_uri,
                    1 => &mut p.info,
                    2 => &mut p.location,
                    _ => match &mut p.driver {
                        Driver::Ppd(n) => n,
                        _ => unreachable!(),
                    },
                };
                v.push(c);
                assert!(
                    matches!(add_command(&p), Err(Error::Refused(_))),
                    "{c:?} in field {field}"
                );
            }
        }
    }

    #[test]
    fn other_changes_make_no_command() {
        let none = |calls: &[Call]| assert_eq!(command(calls), None, "{calls:?}");
        none(&[Call::PrinterSetDefault("Lab".into())]);
        none(&[Call::PrinterRename("Lab".into(), "Office".into())]);
        none(&[Call::JobCancelPurge(4, true)]);
        none(&[Call::PrinterSetInfo("Lab".into(), "x".into())]);
        none(&[
            Call::PrinterDelete("Lab".into()),
            Call::PrinterDelete("Office".into()),
        ]);
    }

    #[test]
    fn no_calls_is_nothing_to_do() {
        assert_eq!(run(&[]), Ok(()));
    }
    #[test]
    fn lpinfo_lists_each_device_with_its_attributes() {
        let out = "Device: uri = usb://HP/LaserJet%20P1102?serial=ABC\n\
                   \x20       class = direct\n\
                   \x20       info = HP LaserJet P1102\n\
                   \x20       make-and-model = HP LaserJet P1102\n\
                   \x20       device-id = MFG:HP;MDL:LaserJet P1102;\n\
                   \x20       location =\n\
                   Device: uri = socket\n\
                   \x20       class = network\n\
                   \x20       info = AppSocket/HP JetDirect\n\
                   \x20       make-and-model = Unknown\n\
                   \x20       device-id =\n";
        let found = parse_devices(out);
        assert_eq!(found.len(), 2);
        let usb = &found[0];
        assert_eq!(usb.uri, "usb://HP/LaserJet%20P1102?serial=ABC");
        assert_eq!(usb.class, "direct");
        assert_eq!(usb.info, "HP LaserJet P1102");
        assert_eq!(usb.make_model, "HP LaserJet P1102");
        assert_eq!(usb.device_id, "MFG:HP;MDL:LaserJet P1102;");
        assert_eq!(
            (found[1].uri.as_str(), found[1].device_id.as_str()),
            ("socket", "")
        );
    }

    #[test]
    fn a_refusal_is_the_tools_last_line_without_its_name() {
        assert_eq!(
            refusal("lpadmin", "lpadmin: The printer or class does not exist.\n"),
            "The printer or class does not exist."
        );
    }
}
