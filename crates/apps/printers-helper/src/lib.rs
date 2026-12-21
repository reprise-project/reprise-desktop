//! reprise-printers-helper: the printer changes Printers makes as root for an account cupsd
//! refuses, when cups-pk-helper is not installed. Its command line is a list of [`Verb`]s, each a
//! word and a fixed number of arguments; each verb runs one of CUPS's own tools against cupsd's
//! socket. `main.rs` states what it takes and refuses.

use std::fs::File;
use std::io::{Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// Where the packages install the helper; the polkit action names this path.
pub const PATH: &str = "/usr/lib/reprise/reprise-printers-helper";
/// cupsd's own socket, which every tool is pointed at.
pub const SOCKET: &str = "/run/cups/cups.sock";
/// lpadmin opens its `-P` file by name more than once: through this name each open reaches the
/// sealed copy on stdin.
const STDIN: &str = "/dev/stdin";
/// CUPS's longest printer name, in bytes.
pub const MAX_NAME: usize = 127;
/// The longest address, text, driver name or option value taken, in bytes.
const MAX_VALUE: usize = 1023;
/// The longest device search, in seconds.
const MAX_SECS: u32 = 600;
/// The most verbs one run takes.
pub const MAX_VERBS: usize = 4096;
/// The queue settings `queue-setting` sets: those a renamed queue carries over.
pub const SETTINGS: &[&str] = &[
    "printer-error-policy",
    "printer-op-policy",
    "job-sheets-default",
    "requesting-user-name-allowed",
    "requesting-user-name-denied",
    "job-quota-period",
    "job-k-limit",
    "job-page-limit",
];
/// Option names `ppd-option` refuses: lpadmin sends an option as a queue setting too, and these
/// name cupsd's own.
const QUEUE_PREFIXES: &[&str] = &[
    "printer-",
    "device-",
    "job-",
    "requesting-user-name",
    "port-monitor",
    "auth-info",
    "ppd-",
    "member-",
];

/// Where a new queue's driver comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Driver {
    /// IPP Everywhere: lpadmin asks the printer.
    Everywhere,
    /// A driver cupsd lists, by its ppd-name.
    Ppd(String),
    /// A PPD file's bytes on the helper's stdin.
    Stdin,
    /// No driver: a raw queue.
    Raw,
}

/// One change, as the helper's command line spells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verb {
    /// A queue made unshared, enabled and accepting.
    Add {
        name: String,
        uri: String,
        driver: Driver,
        info: String,
        location: String,
    },
    Delete(String),
    Enable(String),
    Disable(String),
    Accept(String),
    Reject(String),
    /// The server's default printer.
    Default(String),
    Info(String, String),
    Location(String, String),
    Device(String, String),
    Share(String, bool),
    /// The option's Default line in the queue's PPD.
    PpdOption(String, String, String),
    /// The queue's `OPTION-default`.
    QueueDefault(String, String, String),
    /// Deletes the queue's `OPTION-default`.
    DropDefault(String, String),
    /// One of [`SETTINGS`].
    QueueSetting(String, String, String),
    /// Every job of the first queue moves to the second.
    MoveJobs(String, String),
    Cancel(i32),
    /// Cancels the job and deletes its files, a finished job included.
    Purge(i32),
    Hold(i32),
    Release(i32),
    Restart(i32),
    /// What cupsd's backends find within the seconds given, the schemes listed left out.
    Devices {
        secs: u32,
        exclude: Vec<String>,
    },
}

/// Why a verb is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A printer name cupsd would not take or a tool would misread.
    Name,
    /// An address with no scheme or the `file` scheme, or too long.
    Uri,
    /// An address holding a user name or password, which would show on a command line.
    Userinfo,
    /// A control character or an over-long text.
    Text,
    Driver,
    /// An option name the verb does not set.
    Option,
    /// An option value lpadmin would split or misread.
    Value,
    Job,
    Search,
    /// No verb, an unknown one, missing arguments, too many verbs, or two reading stdin.
    Usage,
}

impl Verb {
    /// The verb's word and arguments.
    pub fn args(&self) -> Vec<String> {
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        match self {
            Verb::Add {
                name,
                uri,
                driver,
                info,
                location,
            } => {
                let driver = match driver {
                    Driver::Everywhere => "everywhere".to_string(),
                    Driver::Ppd(p) => format!("ppd:{p}"),
                    Driver::Stdin => "stdin".into(),
                    Driver::Raw => "raw".into(),
                };
                s(&["add", name, uri, &driver, info, location])
            }
            Verb::Delete(n) => s(&["delete", n]),
            Verb::Enable(n) => s(&["enable", n]),
            Verb::Disable(n) => s(&["disable", n]),
            Verb::Accept(n) => s(&["accept", n]),
            Verb::Reject(n) => s(&["reject", n]),
            Verb::Default(n) => s(&["default", n]),
            Verb::Info(n, t) => s(&["info", n, t]),
            Verb::Location(n, t) => s(&["location", n, t]),
            Verb::Device(n, u) => s(&["device", n, u]),
            Verb::Share(n, b) => s(&["share", n, if *b { "true" } else { "false" }]),
            Verb::PpdOption(n, k, v) => s(&["ppd-option", n, k, v]),
            Verb::QueueDefault(n, k, v) => s(&["queue-default", n, k, v]),
            Verb::DropDefault(n, k) => s(&["drop-default", n, k]),
            Verb::QueueSetting(n, k, v) => s(&["queue-setting", n, k, v]),
            Verb::MoveJobs(a, b) => s(&["move-jobs", a, b]),
            Verb::Cancel(j) => s(&["cancel", &j.to_string()]),
            Verb::Purge(j) => s(&["purge", &j.to_string()]),
            Verb::Hold(j) => s(&["hold", &j.to_string()]),
            Verb::Release(j) => s(&["release", &j.to_string()]),
            Verb::Restart(j) => s(&["restart", &j.to_string()]),
            Verb::Devices { secs, exclude } => {
                s(&["devices", &secs.to_string(), &exclude.join(",")])
            }
        }
    }

    /// Whether the verb reads a PPD file from stdin.
    pub fn reads_stdin(&self) -> bool {
        matches!(
            self,
            Verb::Add {
                driver: Driver::Stdin,
                ..
            }
        )
    }

    /// `Ok` when every argument passes its check.
    pub fn check(&self) -> Result<(), Refused> {
        match self {
            Verb::Add {
                name,
                uri,
                driver,
                info,
                location,
            } => {
                check_name(name)?;
                check_uri(uri)?;
                if let Driver::Ppd(p) = driver {
                    check_driver(p)?;
                }
                check_text(info)?;
                check_text(location)
            }
            Verb::Delete(n)
            | Verb::Enable(n)
            | Verb::Disable(n)
            | Verb::Accept(n)
            | Verb::Reject(n)
            | Verb::Default(n)
            | Verb::Share(n, _) => check_name(n),
            Verb::Info(n, t) | Verb::Location(n, t) => {
                check_name(n)?;
                check_text(t)
            }
            Verb::Device(n, u) => {
                check_name(n)?;
                check_uri(u)
            }
            Verb::PpdOption(n, k, v) => {
                check_name(n)?;
                check_key(k)?;
                if QUEUE_PREFIXES.iter().any(|p| k.starts_with(p)) || k.ends_with("-default") {
                    return Err(Refused::Option);
                }
                check_value(v)
            }
            Verb::QueueDefault(n, k, v) => {
                check_name(n)?;
                check_key(k)?;
                check_value(v)
            }
            Verb::DropDefault(n, k) => {
                check_name(n)?;
                check_key(k)
            }
            Verb::QueueSetting(n, k, v) => {
                check_name(n)?;
                if !SETTINGS.contains(&k.as_str()) {
                    return Err(Refused::Option);
                }
                check_value(v)
            }
            Verb::MoveJobs(a, b) => {
                check_name(a)?;
                check_name(b)
            }
            Verb::Cancel(j)
            | Verb::Purge(j)
            | Verb::Hold(j)
            | Verb::Release(j)
            | Verb::Restart(j) => {
                if *j > 0 {
                    Ok(())
                } else {
                    Err(Refused::Job)
                }
            }
            Verb::Devices { secs, exclude } => {
                let scheme = |s: &String| {
                    !s.is_empty()
                        && s.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b"+.-".contains(&b)
                        })
                        && !s.starts_with('-')
                };
                if (1..=MAX_SECS).contains(secs) && exclude.iter().all(scheme) {
                    Ok(())
                } else {
                    Err(Refused::Search)
                }
            }
        }
    }

    /// The tool and its arguments after `-h` and the socket.
    pub fn command(&self) -> (&'static str, Vec<String>) {
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let lpadmin = |v: &[&str]| ("lpadmin", s(v));
        let job = |j: &i32, how: &str| ("lp", s(&["-i", &j.to_string(), "-H", how]));
        match self {
            Verb::Add {
                name,
                uri,
                driver,
                info,
                location,
            } => {
                let mut a = vec!["-p", name, "-v", uri];
                match driver {
                    Driver::Everywhere => a.extend(["-m", "everywhere"]),
                    Driver::Ppd(p) => a.extend(["-m", p]),
                    Driver::Stdin => a.extend(["-P", STDIN]),
                    Driver::Raw => {}
                }
                a.extend([
                    "-D",
                    info,
                    "-L",
                    location,
                    "-o",
                    "printer-is-shared=false",
                    "-E",
                ]);
                lpadmin(&a)
            }
            Verb::Delete(n) => lpadmin(&["-x", n]),
            Verb::Enable(n) => ("cupsenable", s(&[n])),
            Verb::Disable(n) => ("cupsdisable", s(&[n])),
            Verb::Accept(n) => ("cupsaccept", s(&[n])),
            Verb::Reject(n) => ("cupsreject", s(&[n])),
            Verb::Default(n) => lpadmin(&["-d", n]),
            Verb::Info(n, t) => lpadmin(&["-p", n, "-D", t]),
            Verb::Location(n, t) => lpadmin(&["-p", n, "-L", t]),
            Verb::Device(n, u) => lpadmin(&["-p", n, "-v", u]),
            Verb::Share(n, b) => lpadmin(&["-p", n, "-o", &format!("printer-is-shared={b}")]),
            Verb::PpdOption(n, k, v) | Verb::QueueSetting(n, k, v) => {
                lpadmin(&["-p", n, "-o", &format!("{k}={v}")])
            }
            Verb::QueueDefault(n, k, v) => lpadmin(&["-p", n, "-o", &format!("{k}-default={v}")]),
            Verb::DropDefault(n, k) => lpadmin(&["-p", n, "-R", &format!("{k}-default")]),
            Verb::MoveJobs(a, b) => ("lpmove", s(&[a, b])),
            Verb::Cancel(j) => ("cancel", s(&[&j.to_string()])),
            Verb::Purge(j) => ("cancel", s(&["-x", &j.to_string()])),
            Verb::Hold(j) => job(j, "hold"),
            Verb::Release(j) => job(j, "resume"),
            Verb::Restart(j) => job(j, "restart"),
            Verb::Devices { secs, exclude } => {
                let mut a = s(&["-l", "--timeout", &secs.to_string()]);
                if !exclude.is_empty() {
                    a.extend(s(&["--exclude-schemes", &exclude.join(",")]));
                }
                a.push("-v".into());
                ("lpinfo", a)
            }
        }
    }
}

/// The verbs `args` (the command line after the program) lists, each checked; at most one reads
/// stdin.
pub fn parse(args: &[String]) -> Result<Vec<Verb>, Refused> {
    let mut rest = args;
    let mut verbs = Vec::new();
    while let Some((word, tail)) = rest.split_first() {
        let arity = match word.as_str() {
            "add" => 5,
            "info" | "location" | "device" | "share" | "drop-default" | "move-jobs" | "devices" => {
                2
            }
            "ppd-option" | "queue-default" | "queue-setting" => 3,
            "delete" | "enable" | "disable" | "accept" | "reject" | "default" | "cancel"
            | "purge" | "hold" | "release" | "restart" => 1,
            _ => return Err(Refused::Usage),
        };
        if tail.len() < arity {
            return Err(Refused::Usage);
        }
        let (a, next) = tail.split_at(arity);
        let o = |i: usize| a[i].clone();
        let job = || {
            let j = &a[0];
            (!j.is_empty() && j.bytes().all(|b| b.is_ascii_digit()))
                .then(|| j.parse::<i32>().ok())
                .flatten()
                .ok_or(Refused::Job)
        };
        let verb = match word.as_str() {
            "add" => Verb::Add {
                name: o(0),
                uri: o(1),
                driver: match a[2].as_str() {
                    "everywhere" => Driver::Everywhere,
                    "stdin" => Driver::Stdin,
                    "raw" => Driver::Raw,
                    d => Driver::Ppd(d.strip_prefix("ppd:").ok_or(Refused::Driver)?.into()),
                },
                info: o(3),
                location: o(4),
            },
            "delete" => Verb::Delete(o(0)),
            "enable" => Verb::Enable(o(0)),
            "disable" => Verb::Disable(o(0)),
            "accept" => Verb::Accept(o(0)),
            "reject" => Verb::Reject(o(0)),
            "default" => Verb::Default(o(0)),
            "info" => Verb::Info(o(0), o(1)),
            "location" => Verb::Location(o(0), o(1)),
            "device" => Verb::Device(o(0), o(1)),
            "share" => Verb::Share(
                o(0),
                match a[1].as_str() {
                    "true" => true,
                    "false" => false,
                    _ => return Err(Refused::Value),
                },
            ),
            "ppd-option" => Verb::PpdOption(o(0), o(1), o(2)),
            "queue-default" => Verb::QueueDefault(o(0), o(1), o(2)),
            "drop-default" => Verb::DropDefault(o(0), o(1)),
            "queue-setting" => Verb::QueueSetting(o(0), o(1), o(2)),
            "move-jobs" => Verb::MoveJobs(o(0), o(1)),
            "cancel" => Verb::Cancel(job()?),
            "purge" => Verb::Purge(job()?),
            "hold" => Verb::Hold(job()?),
            "release" => Verb::Release(job()?),
            "restart" => Verb::Restart(job()?),
            "devices" => Verb::Devices {
                secs: (!a[0].is_empty() && a[0].bytes().all(|b| b.is_ascii_digit()))
                    .then(|| a[0].parse().ok())
                    .flatten()
                    .ok_or(Refused::Search)?,
                exclude: match a[1].as_str() {
                    "" => Vec::new(),
                    l => l.split(',').map(String::from).collect(),
                },
            },
            _ => unreachable!("every word has its arity above"),
        };
        verb.check()?;
        verbs.push(verb);
        rest = next;
    }
    let stdin = verbs.iter().filter(|v| v.reads_stdin()).count();
    if verbs.is_empty() || verbs.len() > MAX_VERBS || stdin > 1 {
        return Err(Refused::Usage);
    }
    Ok(verbs)
}

/// `n` when cupsd would take it for a printer name and no tool would read it as an option. It
/// holds no `@` either: lpadmin checks a name only up to one.
fn check_name(n: &str) -> Result<(), Refused> {
    let bad = |c: char| c <= ' ' || c == '\x7f' || "/\\?'\"#@".contains(c);
    if !n.is_empty() && n.len() <= MAX_NAME && !n.starts_with('-') && !n.contains(bad) {
        Ok(())
    } else {
        Err(Refused::Name)
    }
}

fn check_text(t: &str) -> Result<(), Refused> {
    if t.len() <= MAX_VALUE && !t.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(Refused::Text)
    }
}

/// An address: a scheme other than `file`, which would have cupsd write a file as root, then no
/// control character, and no user name or password.
fn check_uri(u: &str) -> Result<(), Refused> {
    check_text(u).map_err(|_| Refused::Uri)?;
    let scheme = u.split_once(':').map(|(s, _)| s).unwrap_or_default();
    let scheme_ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
        && !scheme.eq_ignore_ascii_case("file");
    if !scheme_ok {
        return Err(Refused::Uri);
    }
    if holds_userinfo(u) {
        return Err(Refused::Userinfo);
    }
    Ok(())
}

/// Whether `uri`'s authority, up to the first `/`, `?` or `#`, holds an `@`: a user name and
/// maybe a password.
pub fn holds_userinfo(uri: &str) -> bool {
    let rest = match uri.split_once("://") {
        Some((_, rest)) => rest,
        None => uri.split_once(':').map_or("", |(_, rest)| rest),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest[..end].contains('@')
}

/// A driver's ppd-name as cupsd lists it: never a path of its own, nor an escape that could
/// spell one.
fn check_driver(p: &str) -> Result<(), Refused> {
    let path = p.starts_with('/') || p.contains('%') || p.split('/').any(|c| c == "..");
    if !p.is_empty() && !p.starts_with('-') && !path && check_text(p).is_ok() {
        Ok(())
    } else {
        Err(Refused::Driver)
    }
}

/// An option name: letters, digits, `_`, `.` and `-`, starting with a letter or digit.
fn check_key(k: &str) -> Result<(), Refused> {
    let ok = !k.is_empty()
        && k.len() <= 63
        && k.starts_with(|c: char| c.is_ascii_alphanumeric())
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    if ok { Ok(()) } else { Err(Refused::Option) }
}

/// An option value lpadmin's `-o NAME=VALUE` reads back whole: no space, quote, backslash or
/// brace, which it would split or unquote.
fn check_value(v: &str) -> Result<(), Refused> {
    let bad = |c: char| c.is_whitespace() || c.is_control() || "'\"\\{}".contains(c);
    if !v.is_empty() && v.len() <= MAX_VALUE && !v.contains(bad) {
        Ok(())
    } else {
        Err(Refused::Value)
    }
}

/// `bytes` in a sealed memfd, read from its start: no later write changes what root reads.
pub fn sealed(bytes: &[u8]) -> std::io::Result<File> {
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
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(file)
}

#[cfg(test)]
mod tests;
