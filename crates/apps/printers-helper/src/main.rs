//! `pkexec reprise-printers-helper VERB ARGS... [VERB ARGS...]...`, started by Printers.
//!
//! Takes only the verbs [`Verb`] lists, each with its fixed arguments, all checked before any
//! runs: a printer name keeps to CUPS's naming rules, holds no `@` and does not start with `-`;
//! an address has a scheme other than `file` and holds no user name or password; a driver name
//! holds no leading `/`, no `..` and no `%`; a text holds no control
//! character; an option value holds no space, quote, backslash or brace; `ppd-option` refuses
//! the names of cupsd's queue settings and `queue-setting` takes only [`SETTINGS`]; a job is a
//! positive number; at most one verb reads a PPD file, from stdin, which is copied into a sealed
//! memfd before lpadmin reads it. Each verb runs one tool from `/usr/sbin` or `/usr/bin`
//! (`lpadmin`, `cupsenable`, `cupsdisable`, `cupsaccept`, `cupsreject`, `lpmove`, `cancel`, `lp`,
//! `lpinfo`) with each value its own argument after its flag, against cupsd's socket, with an
//! empty environment but `LC_ALL=C`; never a shell. The verbs run in order and the first that
//! fails stops the rest. Exit codes: 0 done, 1 a tool failed (its message on stderr), 2 refused
//! before anything ran.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use reprise_printers_helper::{SOCKET, Verb, parse, sealed};

/// Where Arch and Debian keep CUPS's tools.
const TOOL_DIRS: [&str; 2] = ["/usr/sbin", "/usr/bin"];
/// The largest PPD file taken.
const MAX_PPD: u64 = 16 << 20;

fn tool(name: &str) -> Option<PathBuf> {
    (TOOL_DIRS.iter())
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

fn refuse(why: &str) -> ExitCode {
    eprintln!("reprise-printers-helper: {why}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let Some(args) = std::env::args_os()
        .skip(1)
        .map(|a| a.into_string().ok())
        .collect::<Option<Vec<String>>>()
    else {
        return refuse("an argument is not UTF-8");
    };
    let verbs = match parse(&args) {
        Ok(v) => v,
        Err(r) => return refuse(&format!("refused: {r:?}")),
    };
    // SAFETY: geteuid cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        return refuse("runs as root, through pkexec");
    }
    let mut runs = Vec::new();
    for v in &verbs {
        let (name, args) = v.command();
        let Some(path) = tool(name) else {
            return refuse(&format!("{name} is not installed"));
        };
        runs.push((v, name, path, args));
    }
    let ppd = if verbs.iter().any(Verb::reads_stdin) {
        let mut bytes = Vec::new();
        let read = std::io::stdin().take(MAX_PPD + 1).read_to_end(&mut bytes);
        match read.and_then(|n| {
            if n as u64 > MAX_PPD {
                Err(std::io::Error::other("the PPD file is larger than 16 MiB"))
            } else {
                sealed(&bytes)
            }
        }) {
            Ok(f) => Some(f),
            Err(e) => return refuse(&format!("the PPD file: {e}")),
        }
    } else {
        None
    };
    for (verb, name, path, args) in runs {
        let stdin = match (&ppd, verb.reads_stdin()) {
            (Some(f), true) => match f.try_clone() {
                Ok(f) => Stdio::from(f),
                Err(e) => {
                    eprintln!("{name}: {e}");
                    return ExitCode::from(1);
                }
            },
            _ => Stdio::null(),
        };
        let stdout = if matches!(verb, Verb::Devices { .. }) {
            Stdio::inherit()
        } else {
            Stdio::null()
        };
        let out = Command::new(&path)
            .args(["-h", SOCKET])
            .args(&args)
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(stdin)
            .stdout(stdout)
            .stderr(Stdio::piped())
            .output();
        match out {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                let told = String::from_utf8_lossy(&o.stderr);
                match told.trim() {
                    "" => eprintln!("{name}: {}", o.status),
                    t => eprintln!("{t}"),
                }
                return ExitCode::from(1);
            }
            Err(e) => {
                eprintln!("{name}: {e}");
                return ExitCode::from(1);
            }
        }
    }
    ExitCode::SUCCESS
}
