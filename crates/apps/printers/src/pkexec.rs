//! Printer changes through `pkexec` and reprise-printers-helper, for an account cupsd refuses on a
//! system without cups-pk-helper. Each change is one run of the helper, so one password prompt.
//! Setting the server's default stays [`Error::NeedsHelper`]: the account's own default is set
//! instead.
//!
//! A driver file goes as a sealed copy on stdin, never by its name, and an address holding a
//! password is refused: it would show on a command line.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use reprise_printers_helper::{self as helper, Refused, Verb, sealed};
use reprisekit::{kit_tr, tr};

use crate::cups::{Device, Driver, Error, NewPrinter, Result, sentence, without_userinfo};
use crate::http::Server;
use crate::pkhelper::Call;

const PKEXEC: &str = "/usr/bin/pkexec";
/// Where Arch and Debian keep CUPS's admin tools, as the helper looks for them.
const TOOL_DIRS: [&str; 2] = ["/usr/sbin", "/usr/bin"];
/// The password prompt's own limit, then the helper's run: an IPP Everywhere add asks the
/// printer.
const LIMIT: Duration = Duration::from_secs(reprisebus::polkit::PROMPT_TIMEOUT.as_secs() + 60);
/// The tools the helper runs, whose name starts a line they print.
const TOOLS: [&str; 9] = [
    "lpadmin",
    "cupsenable",
    "cupsdisable",
    "cupsaccept",
    "cupsreject",
    "lpmove",
    "cancel",
    "lpinfo",
    "lp",
];

/// Whether changes may go this way: pkexec, the helper and lpadmin are installed and cupsd is
/// reached through its own socket, which root's tools use too.
pub fn available(server: &Server) -> bool {
    matches!(server, Server::Socket(p) if p == Path::new(helper::SOCKET))
        && Path::new(PKEXEC).is_file()
        && Path::new(helper::PATH).is_file()
        && tool("lpadmin").is_some()
}

fn tool(name: &str) -> Option<PathBuf> {
    (TOOL_DIRS.iter())
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

/// The helper's verb making `c`, when it makes one.
fn verb(c: &Call) -> Option<Verb> {
    let one = |v: &[String]| match v {
        [v] => Some(v.clone()),
        _ => None,
    };
    Some(match c {
        Call::PrinterAdd {
            name,
            uri,
            ppd,
            info,
            location,
        } => Verb::Add {
            name: name.clone(),
            uri: uri.clone(),
            driver: match ppd.as_str() {
                "everywhere" => helper::Driver::Everywhere,
                p => helper::Driver::Ppd(p.into()),
            },
            info: info.clone(),
            location: location.clone(),
        },
        Call::PrinterSetDevice(n, u) => Verb::Device(n.clone(), u.clone()),
        Call::PrinterSetEnabled(n, true) => Verb::Enable(n.clone()),
        Call::PrinterSetEnabled(n, false) => Verb::Disable(n.clone()),
        Call::PrinterSetAcceptJobs(n, true) => Verb::Accept(n.clone()),
        Call::PrinterSetAcceptJobs(n, false) => Verb::Reject(n.clone()),
        Call::PrinterDelete(n) => Verb::Delete(n.clone()),
        Call::PrinterSetInfo(n, t) => Verb::Info(n.clone(), t.clone()),
        Call::PrinterSetLocation(n, t) => Verb::Location(n.clone(), t.clone()),
        Call::PrinterSetShared(n, b) => Verb::Share(n.clone(), *b),
        Call::PrinterAddOption(n, o, v) => Verb::PpdOption(n.clone(), o.clone(), one(v)?),
        Call::PrinterAddOptionDefault(n, o, v) if v.is_empty() => {
            Verb::DropDefault(n.clone(), o.clone())
        }
        Call::PrinterAddOptionDefault(n, o, v) => Verb::QueueDefault(n.clone(), o.clone(), one(v)?),
        Call::JobCancelPurge(id, false) => Verb::Cancel(*id),
        Call::JobCancelPurge(id, true) => Verb::Purge(*id),
        Call::JobRestart(id) => Verb::Restart(*id),
        Call::JobSetHoldUntil(id, when) if when == "indefinite" => Verb::Hold(*id),
        Call::JobSetHoldUntil(id, when) if when == "no-hold" => Verb::Release(*id),
        Call::PrinterAddWithPpdFile { .. }
        | Call::PrinterSetDefault(_)
        | Call::PrinterRename(..)
        | Call::JobSetHoldUntil(..) => return None,
    })
}

/// [`Error::NeedsHelper`] when a call is no change the helper makes, a refusal in words when an
/// argument fails its check.
pub(crate) fn verbs(calls: &[Call]) -> Result<Vec<Verb>> {
    let verbs = (calls.iter())
        .map(verb)
        .collect::<Option<Vec<_>>>()
        .ok_or(Error::NeedsHelper)?;
    checked(verbs)
}

pub(crate) fn checked(verbs: Vec<Verb>) -> Result<Vec<Verb>> {
    for v in &verbs {
        v.check().map_err(|r| Error::Refused(worded(r)))?;
    }
    if verbs.len() > helper::MAX_VERBS {
        return Err(Error::Refused(worded(Refused::Usage)));
    }
    Ok(verbs)
}

/// Why a change other than an add is refused.
fn worded(r: Refused) -> String {
    match r {
        Refused::Userinfo => tr!("pkexec-uri-password-change"),
        _ => tr!("pkexec-refused"),
    }
}

/// Unshared, enabled and accepting; [`add`] puts a driver file's bytes on stdin.
pub(crate) fn add_verb(p: &NewPrinter) -> Result<Verb> {
    let driver = match &p.driver {
        Driver::Everywhere => helper::Driver::Everywhere,
        Driver::Ppd(ppd) if !ppd.is_empty() => helper::Driver::Ppd(ppd.clone()),
        Driver::Ppd(_) => return Err(Error::NeedsHelper),
        Driver::File(_) => helper::Driver::Stdin,
    };
    if p.device_uri.is_empty() {
        return Err(Error::NeedsHelper);
    }
    let v = Verb::Add {
        name: p.name.clone(),
        uri: p.device_uri.clone(),
        driver,
        info: p.info.clone(),
        location: p.location.clone(),
    };
    v.check().map_err(|r| {
        Error::Refused(match r {
            Refused::Userinfo => tr!("pkexec-uri-password"),
            Refused::Name if p.name.starts_with('-') => tr!("pkexec-name-hyphen"),
            Refused::Name if p.name.len() > helper::MAX_NAME => tr!("folder-name-too-long"),
            Refused::Name => tr!("folder-name-characters"),
            Refused::Text => tr!("pkexec-control-character"),
            Refused::Uri if p.device_uri.contains(char::is_control) => {
                tr!("pkexec-control-character")
            }
            _ => tr!("pkexec-refused"),
        })
    })?;
    Ok(v)
}

/// Calls this way cannot make are [`Error::NeedsHelper`]; no calls is nothing to do.
pub fn run(calls: &[Call]) -> Result<()> {
    if calls.is_empty() {
        return Ok(());
    }
    exec(&verbs(calls)?, None).map(drop).map_err(Error::from)
}

/// The `verbs` must be checked already. `ppd` goes on stdin for a verb that reads it.
pub fn run_verbs(verbs: &[Verb], ppd: Option<&[u8]>) -> std::result::Result<(), Failed> {
    let stdin = match ppd {
        Some(bytes) if verbs.iter().any(Verb::reads_stdin) => Some(sealed(bytes).map_err(|e| {
            log::warn!("a sealed copy of the driver file: {e}");
            Failed::Before(Error::Refused(tr!("pkexec-failed", tool = "lpadmin")))
        })?),
        _ => None,
    };
    exec(verbs, stdin).map(drop)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// Before the helper ran a tool: a refused argument, the prompt, a missing tool, the time
    /// limit.
    Before(Error),
    /// A tool the helper ran as root exited non-zero.
    Tool(Error),
}

impl From<Failed> for Error {
    fn from(f: Failed) -> Error {
        match f {
            Failed::Before(e) | Failed::Tool(e) => e,
        }
    }
}

/// `ppd` is the driver file's bytes as the account read them, for a [`Driver::File`].
pub fn add(p: &NewPrinter, ppd: Option<&[u8]>) -> std::result::Result<(), Failed> {
    let v = add_verb(p).map_err(Failed::Before)?;
    if v.reads_stdin() && ppd.is_none() {
        return Err(Failed::Before(Error::NeedsHelper));
    }
    run_verbs(&[v], ppd)
}

/// What cupsd's backends find within `secs` seconds, the `exclude` schemes left out, read as root
/// after the password prompt.
pub fn devices(secs: i32, exclude: &[&str]) -> Result<Vec<Device>> {
    let v = Verb::Devices {
        secs: u32::try_from(secs).unwrap_or(0),
        exclude: exclude.iter().map(|s| s.to_string()).collect(),
    };
    let verbs = checked(vec![v])?;
    Ok(parse_devices(&exec(&verbs, None).map_err(Error::from)?))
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

fn exec(verbs: &[Verb], stdin: Option<File>) -> std::result::Result<String, Failed> {
    let before = |e| Failed::Before(Error::Refused(e));
    let mut args = Vec::new();
    for v in verbs {
        let (name, _) = v.command();
        if tool(name).is_none() {
            return Err(before(tr!("pkexec-no-tool", tool = name)));
        }
        args.extend(v.args());
    }
    let first = verbs.first().map_or("lpadmin", |v| v.command().0);
    let what = without_userinfo(&format!("{PKEXEC} {} {}", helper::PATH, args.join(" ")));
    let mut child = Command::new(PKEXEC)
        .arg(helper::PATH)
        .args(&args)
        // pkexec refuses to run with a SHELL that /etc/shells does not list.
        .env_remove("SHELL")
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
    if status.success() {
        return Ok(out);
    }
    let e = failed(status.code(), first, &why);
    if !matches!(e, Failed::Before(Error::Dismissed | Error::NotAuthorized)) {
        log::warn!("{what}: {status}: {why}");
    }
    Err(e)
}

/// 126 and 127 are pkexec's own exits, 127 also for a pkexec that failed. The helper exits with 1
/// after a tool failed, and with 2 for a command line it refused, its words meant for the log.
fn failed(code: Option<i32>, first: &str, stderr: &str) -> Failed {
    match code {
        Some(126) => Failed::Before(Error::Dismissed),
        Some(127) if stderr.is_empty() || stderr.contains("Not authorized") => {
            Failed::Before(Error::NotAuthorized)
        }
        Some(1) => Failed::Tool(Error::Refused(refusal(first, stderr))),
        Some(2) => Failed::Before(Error::Refused(tr!("pkexec-refused"))),
        _ => Failed::Before(Error::Refused(refusal(first, stderr))),
    }
}

/// The last line the helper wrote to stderr, without a tool's or the helper's `name:` prefix, as
/// a sentence; `first`, the first tool run, names the failure when there is none.
fn refusal(first: &str, stderr: &str) -> String {
    let line = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty());
    let Some(l) = line else {
        return tr!("pkexec-failed", tool = first);
    };
    let bare = (TOOLS.iter().chain(&["reprise-printers-helper"]))
        .find_map(|t| l.strip_prefix(t).and_then(|l| l.strip_prefix(':')))
        .unwrap_or(l);
    sentence(bare.trim())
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

    fn line(v: Result<Vec<Verb>>) -> Option<String> {
        v.ok()
            .map(|v| v.iter().flat_map(Verb::args).collect::<Vec<_>>().join("|"))
    }

    #[test]
    fn each_change_cups_pk_helper_takes_is_a_verb_of_the_helper() {
        let n = || "Lab".to_string();
        let calls = [
            Call::PrinterDelete(n()),
            Call::PrinterSetEnabled(n(), false),
            Call::PrinterSetEnabled(n(), true),
            Call::PrinterSetAcceptJobs(n(), false),
            Call::PrinterSetInfo(n(), "Lab printer".into()),
            Call::PrinterSetLocation(n(), "Room 2".into()),
            Call::PrinterSetDevice(n(), "lpd://h/q".into()),
            Call::PrinterSetShared(n(), true),
            Call::PrinterAddOption(n(), "media".into(), vec!["iso_a4_210x297mm".into()]),
            Call::PrinterAddOptionDefault(n(), "media".into(), Vec::new()),
            Call::PrinterAddOptionDefault(n(), "print-quality".into(), vec!["4".into()]),
            Call::JobCancelPurge(4, false),
            Call::JobCancelPurge(5, true),
            Call::JobRestart(6),
            Call::JobSetHoldUntil(7, "indefinite".into()),
            Call::JobSetHoldUntil(8, "no-hold".into()),
        ];
        assert_eq!(
            line(verbs(&calls)).as_deref(),
            Some(
                "delete|Lab|disable|Lab|enable|Lab|reject|Lab|info|Lab|Lab printer\
                 |location|Lab|Room 2|device|Lab|lpd://h/q|share|Lab|true\
                 |ppd-option|Lab|media|iso_a4_210x297mm|drop-default|Lab|media\
                 |queue-default|Lab|print-quality|4|cancel|4|purge|5|restart|6|hold|7|release|8"
            )
        );
    }

    #[test]
    fn the_server_s_default_a_rename_and_a_file_by_name_are_not_made_this_way() {
        for c in [
            Call::PrinterSetDefault("Lab".into()),
            Call::PrinterRename("Lab".into(), "Office".into()),
            Call::JobSetHoldUntil(4, "night".into()),
            Call::PrinterAddOption("Lab".into(), "media".into(), Vec::new()),
            Call::PrinterAddWithPpdFile {
                name: "Lab".into(),
                uri: "ipp://h/q".into(),
                file: "/home/ann/lab.ppd".into(),
                info: String::new(),
                location: String::new(),
            },
        ] {
            assert_eq!(
                verbs(std::slice::from_ref(&c)),
                Err(Error::NeedsHelper),
                "{c:?}"
            );
        }
    }

    #[test]
    fn a_change_the_helper_would_refuse_is_refused_in_words_before_the_prompt() {
        let set = |uri: &str| verbs(&[Call::PrinterSetDevice("Lab".into(), uri.into())]);
        assert!(
            matches!(set("smb://ann:secret@server/lab"), Err(Error::Refused(w)) if !w.contains("secret"))
        );
        assert!(matches!(
            verbs(&[Call::PrinterDelete("-x".into())]),
            Err(Error::Refused(_))
        ));
        assert!(matches!(
            verbs(&[Call::PrinterAddOption(
                "Lab".into(),
                "printer-op-policy".into(),
                vec!["x".into()]
            )]),
            Err(Error::Refused(_))
        ));
    }

    #[test]
    fn an_add_is_one_verb_and_a_driver_file_goes_in_on_stdin_never_by_its_name() {
        let args = |d| add_verb(&lab(d)).ok().map(|v| v.args().join("|"));
        assert_eq!(
            args(Driver::Everywhere).as_deref(),
            Some("add|Lab|ipp://lab.local/ipp/print|everywhere|Lab printer|-x Room 2")
        );
        assert_eq!(
            args(Driver::Ppd("drv:///sample.drv/generic.ppd".into())).as_deref(),
            Some(
                "add|Lab|ipp://lab.local/ipp/print|ppd:drv:///sample.drv/generic.ppd|Lab printer|-x Room 2"
            )
        );
        let file = args(Driver::File("/home/ann/lab.ppd".into())).unwrap();
        assert!(
            file.contains("|stdin|") && !file.contains("lab.ppd"),
            "{file}"
        );
        assert_eq!(
            add(&lab(Driver::File("/home/ann/lab.ppd".into())), None),
            Err(Failed::Before(Error::NeedsHelper)),
            "no bytes, no add"
        );
    }

    #[test]
    fn an_add_s_refusals_are_worded_and_come_before_the_prompt() {
        for uri in [
            "smb://ann:secret@server/lab",
            "ipp://u:p x@h/q",
            "socket:u:p@h",
        ] {
            let mut p = lab(Driver::Everywhere);
            p.device_uri = uri.into();
            match add(&p, None) {
                Err(Failed::Before(Error::Refused(why))) => {
                    assert_eq!(why, tr!("pkexec-uri-password"), "{uri}")
                }
                other => panic!("{uri} refused, got {other:?}"),
            }
        }
        let mut p = lab(Driver::Everywhere);
        p.name = "-x".into();
        assert_eq!(
            add(&p, None),
            Err(Failed::Before(Error::Refused(tr!("pkexec-name-hyphen"))))
        );
        p.name = "a b".into();
        assert_eq!(
            add(&p, None),
            Err(Failed::Before(Error::Refused(tr!(
                "folder-name-characters"
            ))))
        );
        p = lab(Driver::Everywhere);
        p.info = "Lab\nprinter".into();
        assert_eq!(
            add(&p, None),
            Err(Failed::Before(Error::Refused(tr!(
                "pkexec-control-character"
            ))))
        );
        p = lab(Driver::Everywhere);
        p.device_uri = "ipp://h/\tq".into();
        assert_eq!(
            add(&p, None),
            Err(Failed::Before(Error::Refused(tr!(
                "pkexec-control-character"
            ))))
        );
        p.device_uri = "file:///etc/cron.d/x".into();
        assert_eq!(
            add(&p, None),
            Err(Failed::Before(Error::Refused(tr!("pkexec-refused"))))
        );
    }

    #[test]
    fn each_exit_of_pkexec_and_the_helper_fails_in_its_own_way() {
        let before = |why: &str| Failed::Before(Error::Refused(why.into()));
        let not_authorized = "Error executing command as another user: Not authorized\n";
        for (code, stderr, want) in [
            (126, "", Failed::Before(Error::Dismissed)),
            (127, "", Failed::Before(Error::NotAuthorized)),
            (127, not_authorized, Failed::Before(Error::NotAuthorized)),
            (127, "No session for pid 7", before("No session for pid 7.")),
            (
                2,
                "reprise-printers-helper: refused: Uri",
                before(&tr!("pkexec-refused")),
            ),
            (
                1,
                "lpadmin: Unknown printer\n",
                Failed::Tool(Error::Refused("Unknown printer.".into())),
            ),
        ] {
            assert_eq!(
                failed(Some(code), "lpadmin", stderr),
                want,
                "{code} {stderr}"
            );
        }
    }

    #[test]
    fn a_pkexec_past_its_limit_is_killed_and_reaped() {
        let child = Command::new("sleep").arg("600").spawn().unwrap();
        let pid = child.id() as i32;
        let ended = waited(child, Duration::ZERO).unwrap();
        assert_eq!(ended, None);
        let until = Instant::now() + Duration::from_secs(60);
        // SAFETY: signal 0 only asks whether the pid, a child of this process, is still there.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(Instant::now() < until, "still there");
            std::thread::sleep(Duration::from_millis(10));
        }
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
    fn a_refusal_is_the_last_line_without_its_tool_s_name() {
        assert_eq!(
            refusal("lpadmin", "lpadmin: The printer or class does not exist.\n"),
            "The printer or class does not exist."
        );
        assert_eq!(
            refusal("lpadmin", "cupsenable: Unknown printer\n"),
            "Unknown printer."
        );
        assert_eq!(refusal("lpmove", ""), tr!("pkexec-failed", tool = "lpmove"));
    }
}
