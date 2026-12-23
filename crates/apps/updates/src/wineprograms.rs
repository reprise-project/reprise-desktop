//! Programs installed under Wine, from the Uninstall keys of a prefix's registry files, and
//! their own uninstallers, which Wine runs.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use reprisebus::instance::Handoff;
use reprisefs::apps::{self, AppEntry};
use reprisekit::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// Its key's name, by which Wine uninstalls it.
    pub key: String,
    pub name: String,
    pub version: String,
    /// In bytes, as its installer estimated it.
    pub size: Option<u64>,
    /// Every place of its key in the registry, as `wine reg` takes them.
    places: Vec<String>,
}

/// What the paths of the keys that hold a program each end with, before the key.
const UNINSTALL: &str = r"\currentversion\uninstall\";

/// Parts of Wine that stand among its programs.
const WINES_OWN: [&str; 2] = ["Wine Gecko", "Wine Mono"];

/// Wine's prefixes: those the menu entries `shown` name, and the default one in `home`.
pub fn prefixes<'a>(
    shown: impl Iterator<Item = &'a AppEntry>,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let named = shown.filter_map(|a| {
        let argv = apps::exec_argv(&a.exec_line);
        let prefix = argv.iter().find_map(|w| w.strip_prefix("WINEPREFIX="))?;
        Some(PathBuf::from(prefix))
    });
    let mut out: Vec<PathBuf> = named.chain(home.map(|h| h.join(".wine"))).collect();
    out.retain(|p| p.is_absolute() && p.join("system.reg").is_file());
    out.sort();
    out.dedup();
    out
}

/// The programs of `prefix`.
pub fn installed(prefix: &Path) -> Vec<Program> {
    let mut out: Vec<Program> = Vec::new();
    for (file, root) in [("system.reg", "HKLM"), ("user.reg", "HKCU")] {
        let text = std::fs::read(prefix.join(file)).unwrap_or_default();
        for p in programs(&String::from_utf8_lossy(&text), root) {
            match out.iter_mut().find(|o| o.key == p.key) {
                Some(o) => o.places.extend(p.places),
                None => out.push(p),
            }
        }
    }
    out
}

/// A string of a registry file with its escapes read.
fn unescaped(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('x') => {
                let mut code = 0;
                for _ in 0..4 {
                    let Some(d) = chars.peek().and_then(|c| c.to_digit(16)) else {
                        break;
                    };
                    code = code * 16 + d;
                    chars.next();
                }
                out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
            }
            Some('n') => out.push('\n'),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

/// The programs with an uninstaller in the registry file `text`, which holds the keys below `root`.
fn programs(text: &str, root: &str) -> Vec<Program> {
    let mut out = Vec::new();
    // The program being read, and whether it has an uninstaller and may be shown.
    let mut at: Option<(Program, bool, bool)> = None;
    let mut done = |at: Option<(Program, bool, bool)>| {
        if let Some((p, true, true)) = at
            && !p.name.is_empty()
            && !WINES_OWN.iter().any(|w| p.name.starts_with(w))
        {
            out.push(p);
        }
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix('[') {
            done(at.take());
            let path = unescaped(rest.rsplit_once(']').map_or(rest, |(p, _)| p));
            let folder = path.rfind('\\').map_or(0, |i| i + 1);
            let (parent, key) = path.split_at(folder);
            let holds = !key.is_empty() && parent.to_ascii_lowercase().ends_with(UNINSTALL);
            at = holds.then(|| {
                let p = Program {
                    key: key.into(),
                    name: String::new(),
                    version: String::new(),
                    size: None,
                    places: vec![format!(r"{root}\{path}")],
                };
                (p, false, true)
            });
            continue;
        }
        let Some((p, removes, shown)) = &mut at else {
            continue;
        };
        let Some((name, value)) = line.strip_prefix('"').and_then(|l| l.split_once("\"=")) else {
            continue;
        };
        let text = || {
            let quoted = value.strip_prefix("str(2):").unwrap_or(value);
            let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
            Some(unescaped(inner))
        };
        let number = || u64::from_str_radix(value.strip_prefix("dword:")?, 16).ok();
        match name {
            "DisplayName" => {
                p.name = text().map_or(String::new(), |t| reprisefs::names::shown_line(&t, 60));
            }
            "DisplayVersion" => p.version = text().unwrap_or_default(),
            "EstimatedSize" => p.size = number().filter(|&n| n > 0).map(|kb| kb * 1024),
            "UninstallString" => *removes = text().is_some_and(|t| !t.is_empty()),
            "SystemComponent" => *shown = number() == Some(0),
            _ => {}
        }
    }
    done(at);
    out
}

/// `wine ARGS` in `prefix`, without a word on any of its streams.
fn command(prefix: &Path, args: &[&str]) -> Option<Command> {
    let wine =
        (reprisefs::wine::NAMES.iter()).find_map(|n| reprisefs::autostart::find_program(n))?;
    let mut cmd = Command::new(wine);
    cmd.args(args);
    cmd.env("WINEPREFIX", prefix).env("WINEDEBUG", "-all");
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    Some(cmd)
}

/// What `wine reg query` said of a key: whether it is there, None when Wine itself failed. Both a
/// missing key and a failure end with 1, but only of a key does reg print something.
fn there(code: Option<i32>, printed: &[u8]) -> Option<bool> {
    match code {
        Some(0) => Some(true),
        Some(1) if !printed.is_empty() => Some(false),
        _ => None,
    }
}

/// How long to wait before Wine is asked again whether a program is gone: at first, and at most.
const ASK_AGAIN: (Duration, Duration) = (Duration::from_secs(2), Duration::from_secs(30));

/// Runs the program's own uninstaller and waits until the program is gone; Err with why that can't
/// be told. An uninstaller may hand over to a second process and end, or leave the program where it
/// is: `stays` is told once, and Wine is asked on. The uninstaller runs on when this process ends.
/// Its window comes to the front by `handoff`.
pub fn uninstall(
    prefix: &Path,
    key: &str,
    handoff: &Handoff,
    stays: impl FnOnce(),
) -> Result<(), String> {
    let known = installed(prefix).into_iter().find(|p| p.key == key);
    let p = known.ok_or_else(|| tr!("installer-note-not-there"))?;
    uninstall_with(|args| command(prefix, args), &p, handoff, ASK_AGAIN, stays)
}

fn uninstall_with(
    wine: impl Fn(&[&str]) -> Option<Command>,
    p: &Program,
    handoff: &Handoff,
    (mut wait, most): (Duration, Duration),
    stays: impl FnOnce(),
) -> Result<(), String> {
    let wine = |args: &[&str]| wine(args).ok_or_else(|| tr!("wine-none"));
    let holds = |place: &String| {
        // A 32-bit program's key names its part of the registry, which only the 64-bit view has.
        let mut reg = wine(&["reg", "query", place, "/reg:64"])?;
        let said = reg.stdout(Stdio::piped()).output();
        let said = said.map_err(|e| e.to_string())?;
        there(said.status.code(), &said.stdout).ok_or_else(|| tr!("wine-no-answer"))
    };
    let mut own = wine(&["uninstaller", "--remove", &p.key])?;
    handoff.apply(&mut own);
    own.status().map_err(|e| e.to_string())?;
    let mut stays = Some(stays);
    for place in &p.places {
        while holds(place)? {
            if let Some(tell) = stays.take() {
                tell();
            }
            std::thread::sleep(wait);
            wait = most.min(wait * 2);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = r#"WINE REGISTRY Version 2
;; All keys relative to REGISTRY\\Machine

#arch=win64

[Software\\Maker\\CurrentVersion\\Uninstall\\{AB-1}] 1766400000
#time=1dc72f0a1b2c3d4
"DisplayName"="PuTTY release 0.85 \x2013 64\"bit"
"DisplayVersion"="0.85.0.0"
"EstimatedSize"=dword:00001000
"UninstallString"=str(2):"MsiExec.exe /X{AB-1}"

[Software\\Maker\\CurrentVersion\\Uninstall\\{AB-1}\\Sub] 1766400000
"DisplayName"="Not a program"
"UninstallString"="x"

[Software\\Node\\Maker\\CurrentVersion\\Uninstall\\Notes] 1766400000
"DisplayName"="Notes"
"UninstallString"="\"C:\\Notes\\un.exe\""

[Software\\Maker\\CurrentVersion\\Uninstall\\Hidden] 1766400000
"DisplayName"="A part"
"SystemComponent"=dword:00000001
"UninstallString"="x"

[Software\\Maker\\CurrentVersion\\Uninstall\\Mono] 1766400000
"DisplayName"="Wine Mono Runtime"
"UninstallString"="x"

[Software\\Maker\\CurrentVersion\\Uninstall\\NoWay] 1766400000
"DisplayName"="Without an uninstaller"

[Software\\Other\\Uninstall\\X] 1766400000
"DisplayName"="Elsewhere"
"UninstallString"="x"
"#;

    #[test]
    fn a_prefixs_programs_are_the_uninstall_keys_with_a_name_and_an_uninstaller() {
        let got = programs(REG, "HKLM");
        let seen: Vec<_> = got.iter().map(|p| (&*p.key, &*p.name, p.size)).collect();
        assert_eq!(
            seen,
            [
                (
                    "{AB-1}",
                    "PuTTY release 0.85 \u{2013} 64\"bit",
                    Some(4 << 20)
                ),
                ("Notes", "Notes", None),
            ]
        );
        assert_eq!(got[0].version, "0.85.0.0");
        assert_eq!(
            got[1].places,
            [r"HKLM\Software\Node\Maker\CurrentVersion\Uninstall\Notes"]
        );
    }

    #[test]
    fn a_program_in_two_places_of_the_registry_is_one_with_both() {
        let prefix = std::env::temp_dir().join(format!("reprise-places-{}", std::process::id()));
        std::fs::create_dir_all(&prefix).unwrap();
        let reg = |parent: &str| {
            format!(
                "[{parent}\\\\CurrentVersion\\\\Uninstall\\\\Notes] 1\n\"DisplayName\"=\"Notes\"\n\"UninstallString\"=\"x\"\n"
            )
        };
        let system = reg("Software") + &reg(r"Software\\Node");
        std::fs::write(prefix.join("system.reg"), system).unwrap();
        std::fs::write(prefix.join("user.reg"), reg("Software")).unwrap();
        let got = installed(&prefix);
        std::fs::remove_dir_all(&prefix).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].places,
            [
                r"HKLM\Software\CurrentVersion\Uninstall\Notes",
                r"HKLM\Software\Node\CurrentVersion\Uninstall\Notes",
                r"HKCU\Software\CurrentVersion\Uninstall\Notes",
            ]
        );
    }

    #[test]
    fn an_uninstall_ends_only_when_the_key_left_the_registry() {
        let dir = std::env::temp_dir().join(format!("reprise-uninstaller-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wine = dir.join("wine");
        // Wine lists its programs on stderr, and reg answers on stdout with these codes. The key
        // `Later` goes while reg is asked the third time.
        let script = r#"#!/bin/sh
case "$1 $2 $3 $4" in
'uninstaller --remove'*) echo "$WINEPREFIX $3 $DESKTOP_STARTUP_ID" >>"${0%/*}/ran" ;;
'uninstaller --list'*) echo 'Later|||Later' >&2 ;;
'reg query HKCU'*'Later /reg:64')
    echo >>"${0%/*}/asked"
    [ "$(wc -l <"${0%/*}/asked")" -gt 2 ] && { printf 'reg: Unable to find the specified registry key\r\n'; exit 1; }
    printf '\r\n%s\r\n    DisplayName    REG_SZ    Later\r\n\r\n' "$3" ;;
'reg query'*'Broken /reg:64') echo 'wine: chdir to /p : No such file or directory' >&2; exit 1 ;;
'reg query'*) printf 'reg: Unable to find the specified registry key\r\n'; exit 1 ;;
esac
"#;
        std::fs::write(&wine, script).unwrap();
        let sh = |args: &[&str]| {
            let mut sh = Command::new("/bin/sh");
            sh.arg(&wine).args(args).env("WINEPREFIX", "/p");
            sh.stdout(Stdio::null()).stderr(Stdio::null());
            Some(sh)
        };
        let run = |key: &str| {
            let program = Program {
                key: key.into(),
                name: key.into(),
                version: String::new(),
                size: None,
                places: vec![
                    format!(r"HKLM\Uninstall\{key}"),
                    format!(r"HKCU\Uninstall\{key}"),
                ],
            };
            let mut told = 0;
            let wait = Duration::from_millis(1);
            let handoff = Handoff {
                token: Some("tok".into()),
                by_key: false,
            };
            let ended = uninstall_with(sh, &program, &handoff, (wait, wait), || told += 1);
            (ended, told)
        };
        assert_eq!(run("Gone"), (Ok(()), 0));
        assert_eq!(run("Later"), (Ok(()), 1), "asked until it went");
        assert_eq!(run("Broken"), (Err(tr!("wine-no-answer")), 0));
        assert_eq!(there(None, b""), None, "killed");
        let ran = std::fs::read_to_string(dir.join("ran")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(ran, "/p Gone tok\n/p Later tok\n/p Broken tok\n");
    }

    #[test]
    fn the_prefixes_are_those_the_entries_name_and_the_default_one() {
        let home = std::env::temp_dir().join(format!("reprise-prefix-{}", std::process::id()));
        for prefix in [".wine", "games"] {
            std::fs::create_dir_all(home.join(prefix)).unwrap();
            std::fs::write(home.join(prefix).join("system.reg"), "").unwrap();
        }
        let entry = |prefix: &str| {
            let exec = format!("env WINEPREFIX=\"{prefix}\" wine C:\\\\\\\\x.lnk");
            let text = format!("[Desktop Entry]\nType=Application\nName=x\nExec={exec}\n");
            apps::parse_desktop_any(&text, &"x.desktop".parse().unwrap()).unwrap()
        };
        let games = home.join("games");
        let shown = [
            entry(games.to_str().unwrap()),
            entry(games.to_str().unwrap()),
            entry(home.join("gone").to_str().unwrap()),
            entry("relative"),
        ];
        let got = prefixes(shown.iter(), Some(&home));
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(got, [home.join(".wine"), games]);
    }
}
