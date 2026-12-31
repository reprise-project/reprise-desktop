//! Rules on the text of every tracked `.rs` file.

use std::collections::BTreeSet;
use std::process::Command;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// Each integer literal in `code` with its value, skipping those too large for a u64.
fn literals(code: &str) -> Vec<(&str, u64)> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        if !bytes[i].is_ascii_digit() || (i > 0 && (word(bytes[i - 1]) || bytes[i - 1] == b'.')) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && word(bytes[i]) {
            i += 1;
        }
        let token = &code[start..i];
        let digits = token.replace('_', "");
        // A type suffix starts with `u` or `i`, neither a hex digit.
        let digits = digits.split(['u', 'i']).next().unwrap_or_default();
        let value = match digits.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16),
            None => digits.parse(),
        };
        if let Ok(v) = value {
            out.push((token, v));
        }
    }
    out
}

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// Each file's path and text. A file deleted but not yet committed is left out.
fn sources() -> Vec<(String, String)> {
    let out = Command::new("git")
        .args(["-C", ROOT, "ls-files", "-z", "--", "*.rs"])
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git ls-files succeeds");
    let paths = String::from_utf8(out.stdout).expect("UTF-8 paths");
    (paths.split_terminator('\0'))
        .filter_map(|p| Some((p.to_owned(), std::fs::read_to_string(format!("{ROOT}/{p}")).ok()?)))
        .collect()
}

/// The part of the tree that a rule reads.
enum Part {
    /// Comments too.
    Text,
    /// Tests and programs, without comments.
    Code,
    /// What is installed.
    Product,
}

struct Rule {
    /// A `*` stands for anything on the same line but a match guard, which names its error.
    banned: &'static [&'static str],
    part: Part,
    /// The paths that count start with it.
    under: &'static str,
    /// The file that may hold it.
    home: &'static str,
    /// A path and what a line there holds that is right as it stands.
    right: &'static [(&'static str, &'static str)],
    instead: &'static str,
}

const RULES: &[Rule] = &[
    Rule {
        banned: &[
            "trim_end_matches(\".desktop\")",
            "strip_suffix(\".desktop\")",
            "ends_with(\".desktop\")",
        ],
        part: Part::Code,
        under: "",
        home: "crates/reprisefs/src/apps/desktopid.rs",
        right: &[],
        instead: "DesktopId::from_file_name or AppId::desktop_ids",
    },
    // A bare GPL-3.0 in parentheses leaves "or later" open; the named compositor is GPL-3.0 only.
    Rule {
        banned: &["GPL-3.0-only", "GPL-2.0", "(GPL-3.0)", "cosmic-comp"],
        part: Part::Text,
        under: "",
        home: "",
        right: &[],
        instead: "a source that is GPL-3.0-or-later compatible",
    },
    Rule {
        banned: &[
            "Err(*) => *Ok(None)",
            "Err(*) => *Ok(Vec::new())",
            "Err(*) => *Ok(String::new())",
        ],
        part: Part::Product,
        under: "",
        home: "",
        right: &[
            ("crates/apps/phone/src/pick.rs", "Err(portal::Error::Cancelled)"),
            ("crates/apps/printers/src/cups/model.rs", "Err(Error::Refused(_))"),
            ("crates/apps/printers/src/cups/setup.rs", "Err(http::Error::Status(404))"),
            ("crates/apps/settings/src/lib.rs", "Err(TryRecvError::Empty)"),
            ("crates/repriseapp/src/print/cups.rs", "status: NOT_FOUND, .. }) => Ok(None)"),
            ("crates/reprisekit/src/text.rs", "Err(Unread::Failed)"),
            ("src/search/providers.rs", "Err(zbus::fdo::Error::NameHasNoOwner(_))"),
        ],
        instead: "return the error, as a failed read is not an empty answer; or list the one error \
                  that means there is none",
    },
    Rule {
        banned: &["read_to_string(*/comm\""],
        part: Part::Product,
        under: "",
        home: "",
        // Reprise's own name, and whether another process has it.
        right: &[("src/spawn.rs", "/comm\"")],
        instead: "reprisebus::procfile::comm, as the kernel cuts a name inside a letter",
    },
    Rule {
        banned: &["filetransfer::shared(", "FileTransfer::on("],
        part: Part::Product,
        under: "",
        home: "crates/reprisefs/src/dropdata.rs",
        right: &[],
        instead: "reprisefs::dropdata::portal_files, which refuses a file behind a link",
    },
    Rule {
        banned: &["passwordManagerHint\"", "CanIncludeInClipboardHistory\""],
        part: Part::Product,
        under: "",
        home: "crates/reprisefs/src/dropdata.rs",
        right: &[],
        instead: "reprisefs::dropdata::marked_secret, which knows every mark on a secret copy",
    },
    Rule {
        banned: &["thread::spawn("],
        part: Part::Product,
        under: "src/",
        home: "",
        right: &[],
        instead: "reprisebus::thread::start, as a refused thread would end the desktop",
    },
    Rule {
        banned: &["remove_global::<"],
        part: Part::Product,
        under: "src/",
        home: "src/backend/outputs.rs",
        right: &[],
        instead: "backend::retire_global, as a client that binds a removed global is cut off",
    },
    Rule {
        banned: &["\"/usr/bin/pkexec\""],
        part: Part::Product,
        under: "",
        home: "crates/reprisefs/src/pkexec.rs",
        right: &[("crates/apps/printers/src/pkexec.rs", "const PKEXEC")],
        instead: "reprisefs::pkexec::command, as pkexec refuses a SHELL that is not in /etc/shells",
    },
    Rule {
        banned: &["fs::rename("],
        part: Part::Product,
        under: "",
        home: "crates/reprisefs/src/ops/fileio.rs",
        right: &[
            // What moves is a person's file or folder, a link, or a file set aside.
            ("crates/reprisefs/src/archive.rs", "fs::rename(&self.path"),
            ("crates/reprisefs/src/launcher.rs", "fs::rename(&tmp, link)"),
            ("crates/reprisefs/src/ops/parts.rs", "fs::rename(note"),
            ("crates/reprisefs/src/ops/put.rs", "fs::rename(new"),
            ("crates/reprisefs/src/ops/put.rs", "fs::rename(aside"),
            ("src/startread.rs", "fs::rename(path"),
            // A crash may tear it: it is made again, or only Undo is lost.
            ("crates/reprisefs/src/thumbnails.rs", "fs::rename(&tmp"),
            ("crates/reprisefs/src/undo/store.rs", "fs::rename(&new"),
            ("crates/reprisekit/src/fontcache.rs", "fs::rename(&tmp"),
            // Two steps, a folder of its own, or a crate that reprisefs links.
            ("crates/apps/login/src/atomic.rs", "fs::rename(tmp"),
            ("crates/reprisebus/src/airplane.rs", "fs::rename(&new"),
            ("crates/reprisetls/src/cert.rs", "fs::rename(tmp"),
            ("src/xwayland/auth.rs", "fs::rename(&tmp"),
        ],
        instead: "ops::write_atomic, locked_edit, write_document or write_beside",
    },
    Rule {
        banned: &["strip_prefix(\"file://\")"],
        part: Part::Product,
        under: "",
        home: "crates/reprisefs/src/dropdata.rs",
        right: &[
            // NetworkManager's certificate paths have no escapes.
            ("crates/apps/network/src/nm/mod.rs", "path.strip_prefix"),
            // The shell may be on another computer of that name.
            ("crates/apps/terminal/src/cwd.rs", "uri.strip_prefix"),
            ("crates/portal/src/wallpaper.rs", "uri.strip_prefix"),
            ("crates/reprisefs/src/netshare/mod.rs", "folder.strip_prefix"),
            ("crates/reprisefs/src/pins.rs", "uri.strip_prefix"),
        ],
        instead: "reprisefs::dropdata::file_uri_path",
    },
    Rule {
        banned: &["repriseconf::parse("],
        part: Part::Product,
        under: "",
        home: "crates/repriseconf/src/rewrite.rs",
        right: &[
            // They only read.
            ("crates/apps/settings/src/lib.rs", "parse(&text).err()"),
            ("crates/portal/src/shortcutconf.rs", "Ok(text) =>"),
            ("src/configwrite.rs", "let doc"),
        ],
        instead: "repriseconf::change, which keeps what the edit leaves alone",
    },
    Rule {
        banned: &["or_insert_with(toml_edit::table)", "or_insert(toml_edit::table())"],
        part: Part::Product,
        under: "",
        home: "crates/reprisefs/src/configfile.rs",
        right: &[],
        instead: "reprisefs::configfile::table_in, which an inline table takes too",
    },
    Rule {
        banned: &["split_paths("],
        part: Part::Product,
        under: "",
        home: "crates/reprisexdg/src/program.rs",
        right: &[
            ("crates/apps/drives/src/space.rs", "split_paths(&v)"),
            // A folder with a `..` is passed over.
            ("crates/apps/schedtasks/src/units.rs", "split_paths(path?)"),
            ("crates/apps/settings/src/lib.rs", "qt6ct"),
            // A folder that does not answer is not a program that is gone.
            ("crates/reprisefs/src/apps/gone.rs", "file_gone"),
            ("crates/reprisefs/src/props.rs", "\"lp\""),
            ("crates/reprisefs/src/thumbnailers.rs", "let outside"),
            ("crates/reprisefs/src/wine.rs", "split_paths(path_var)"),
            ("src/spawn.rs", "let dirs"),
        ],
        instead: "reprisexdg::program::find or find_on",
    },
    Rule {
        banned: &["PR_SET_PDEATHSIG"],
        part: Part::Product,
        under: "",
        home: "crates/repriseconfine/src/helper.rs",
        right: &[],
        instead: "reprisefs::subprocess::die_with_thread or die_with_thread_by",
    },
    Rule {
        banned: &["edit: TextEdit::secret()"],
        part: Part::Product,
        under: "",
        home: "crates/reprisekit/src/controls/form/item.rs",
        right: &[],
        instead: "Item::secret",
    },
    Rule {
        banned: &["libc::getpw"],
        part: Part::Product,
        under: "",
        home: "crates/repriselogin/src/users.rs",
        right: &[
            // Root's helper links little, and repriselogin links reprisefs.
            ("crates/apps/accounts-helper/src/lib.rs", "libc::getpwuid_r("),
            ("crates/apps/accounts-helper/src/remote.rs", "libc::getpwnam_r("),
            ("crates/reprisefs/src/sysinfo.rs", "libc::getpwuid_r("),
        ],
        instead: "repriselogin::users::by_uid or lookup",
    },
    Rule {
        banned: &["rc == libc::ERANGE"],
        part: Part::Product,
        under: "",
        home: "crates/reprisebus/src/nss.rs",
        right: &[
            // Neither links reprisebus.
            ("crates/apps/accounts-helper/src/remote.rs", "rc == libc::ERANGE"),
            ("crates/repriselogin/src/users.rs", "rc == libc::ERANGE"),
        ],
        instead: "reprisebus::nss::look_up",
    },
    Rule {
        banned: &["'\\u{202a}'..=", "'\\u{202A}'..=", "'\\u{2066}'..=", "'\\u{2028}'..="],
        part: Part::Product,
        under: "",
        home: "crates/reprisekit/src/text.rs",
        right: &[
            // What turns the text round, not what is invisible.
            ("crates/reprisekit/src/text/bidi.rs", "matches!(c,"),
            ("crates/reprisefs/src/ops/left.rs", "matches!(c,"),
            // The joiners stay in a page's text and a web page's title.
            ("crates/apps/docview/src/proto.rs", "'\\u{20"),
            ("crates/reprisefs/src/newshortcut.rs", "matches!(c,"),
            // A confined process links no toolkit.
            ("crates/repriseconfine/src/helper.rs", "'\\u{20"),
        ],
        instead: "reprisefs::names::shown_line or reprisekit::text::invisible",
    },
    Rule {
        banned: &[
            "Action::reads(\"",
            "Action::changes(\"",
            "Dialog::error(\"",
            "Dialog::notice(\"",
            "self.tell(\"",
        ],
        part: Part::Product,
        under: "",
        home: "",
        right: &[],
        instead: "tr! or kit_tr!, as this is the title of a box",
    },
    Rule {
        banned: &[
            "{argv:?}",
            "{argv:#?}",
            "{:?}*argv)",
            "{:?}*argv,",
            "argv.join(",
            "{cmd:?}",
            "{terminal:?}",
        ],
        part: Part::Product,
        under: "",
        home: "",
        right: &[
            // Paths, and the only trace of a file job.
            ("crates/apps/explorer/src/filemanager.rs", "file manager: spawn"),
            ("src/filejobs.rs", "desktop:"),
            // The user manager's and the bus's own commands.
            ("src/spawn.rs", "log::warn!(\"{argv:?}"),
            // An enum that prints no password.
            ("crates/apps/bluetooth/src/bz/bus.rs", "log::warn!("),
            ("crates/apps/printers/src/worker.rs", "log::warn!("),
            ("src/desktopview/commands.rs", "acts on no icon"),
        ],
        instead: "the program's name alone in a log: an argument may be a typed password",
    },
    Rule {
        banned: &["while *.is_char_boundary("],
        part: Part::Code,
        under: "",
        home: "",
        right: &[],
        instead: "str::floor_char_boundary or ceil_char_boundary",
    },
    Rule {
        banned: &["kit_tr!(\"already-exists\""],
        part: Part::Product,
        under: "",
        home: "crates/reprisefs/src/dialogops.rs",
        right: &[],
        instead: "reprisefs::dialogops::taken_text, which names a share as the address bar does",
    },
    Rule {
        banned: &[
            "= e.to_string()",
            "= err.to_string()",
            "= error.to_string()",
            "=> e.to_string()",
            "Text(e.to_string())",
        ],
        part: Part::Product,
        under: "",
        home: "crates/reprisekit/src/ioerr.rs",
        right: &[
            // Not from the system: a key, PAM's words, or a `PutError`, which words its own.
            ("crates/reprisefs/src/autostart.rs", "Some(e) =>"),
            ("crates/apps/login/src/worker.rs", "let text ="),
            ("crates/reprisefs/src/extract.rs", "put-unflushed"),
            ("crates/reprisefs/src/jobs.rs", "let why ="),
            ("crates/reprisefs/src/ops.rs", "let why ="),
            // The bus's error, whose reply has a message of its own.
            ("crates/apps/bluetooth/src/bz/bus.rs", "None =>"),
            ("crates/apps/network/src/nm/bus/call.rs", "let raw ="),
            ("crates/apps/printers/src/pkhelper.rs", "pkhelper-no-bus"),
            // For a log, or without the toolkit.
            ("crates/apps/accounts-helper/src/lib.rs", "let s ="),
            ("crates/apps/rdp/src/seat.rs", "Err(e) =>"),
            ("crates/repriseconfine/src/helper.rs", "Err(e) =>"),
        ],
        instead: "reprisekit::ioerr::why, why_ended or start_why, as the system's text is English \
                  with a number",
    },
];

/// The lines of `text` that `part` holds, with their numbers.
fn lines<'a>(path: &str, text: &'a str, part: &Part) -> Vec<(usize, &'a str)> {
    let tests = path.split('/').any(|name| {
        let name = name.strip_suffix(".rs").unwrap_or(name);
        name.ends_with("tests") || ["examples", "harness", "testbus", "testsession"].contains(&name)
    });
    if matches!(part, Part::Product) && tests {
        return Vec::new();
    }
    let mut last = "";
    (text.lines().enumerate())
        .take_while(|(_, l)| {
            let module = l.strip_prefix("pub(crate) ").unwrap_or(l).starts_with("mod ");
            let unit_tests = last == "#[cfg(test)]" && module && l.ends_with('{');
            last = l;
            !(matches!(part, Part::Product) && unit_tests)
        })
        .filter(|(_, l)| matches!(part, Part::Text) || !l.trim_start().starts_with("//"))
        .map(|(n, l)| (n + 1, l))
        .collect()
}

fn holds(line: &str, banned: &str) -> bool {
    let mut parts = banned.split('*');
    let mut rest = parts.next().and_then(|first| line.split_once(first)).map(|(_, after)| after);
    for part in parts {
        rest = rest
            .and_then(|r| r.split_once(part))
            .filter(|(between, _)| !between.contains(" if "))
            .map(|(_, after)| after);
    }
    rest.is_some()
}

#[test]
fn what_has_a_home_is_written_nowhere_else() {
    let sources = sources();
    let mut hits = Vec::new();
    for rule in RULES {
        let mut unused = rule.right.to_vec();
        for (path, text) in &sources {
            if !path.starts_with(rule.under) || path == rule.home || path == file!() {
                continue;
            }
            for (n, line) in lines(path, text, &rule.part) {
                if !rule.banned.iter().any(|b| holds(line, b)) {
                    continue;
                }
                let right = |r: &&(&str, &str)| r.0 == path && line.contains(r.1);
                if rule.right.iter().any(|r| right(&r)) {
                    unused.retain(|r| !right(&r));
                } else {
                    hits.push(format!("{path}:{n}: {}\n    use {}", line.trim(), rule.instead));
                }
            }
        }
        hits.extend(unused.iter().map(|r| format!("{}: nothing to except: {}", r.0, r.1)));
    }
    assert!(hits.is_empty(), "\n{}", hits.join("\n"));
}

#[test]
fn what_builds_a_box_measures_one_in_every_look() {
    let sources = sources();
    let crates = |call: &str, part: Part| -> BTreeSet<&str> {
        (sources.iter())
            .filter(|(path, text)| lines(path, text, &part).iter().any(|(_, l)| l.contains(call)))
            .filter_map(|(path, _)| Some(path.split_once("/src/")?.0))
            .collect()
    };
    let measured = crates("form_overflows(", Part::Code);
    let left: Vec<_> = crates("Form::new(", Part::Product).difference(&measured).copied().collect();
    assert!(left.is_empty(), "no test calls interfaces::form_overflows in {left:?}");
}

/// The projects whose code a file's `header` names as its source.
fn followed(header: &str) -> Vec<&str> {
    let words: Vec<&str> = header.split_whitespace().filter(|w| *w != "//!").collect();
    (words.windows(3))
        .filter_map(|w| match w {
            // A backquote starts the name of what is followed; without one it is a service's signals.
            [verb, by, what] if verb.eq_ignore_ascii_case("follows") && what.starts_with('`') => {
                by.strip_suffix("'s")
            }
            [verb, "from", by] if ["adapted", "ported"].contains(&&*verb.to_lowercase()) => {
                Some(by.trim_end_matches("'s"))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_notices_name_every_project_whose_code_is_ported() {
    let read = |path: &str| std::fs::read_to_string(format!("{ROOT}/{path}")).unwrap();
    // The notices list the crates of the lock file themselves.
    let (notices, lock) = (read("packaging/third-party-notices"), read("Cargo.lock"));
    let mut found = Vec::new();
    for (path, text) in sources() {
        let header: Vec<&str> = text.lines().take_while(|l| l.starts_with("//!")).collect();
        for by in followed(&header.join(" ")) {
            let crate_name = format!("name = \"{}\"", by.to_lowercase());
            assert!(notices.contains(by) || lock.contains(&crate_name), "{path} follows {by}");
            found.push(by.to_owned());
        }
    }
    for by in ["niri", "NetworkManager", "alacritty"] {
        assert!(found.iter().any(|f| f == by), "{by}'s headers are read: {found:?}");
    }
}

#[test]
fn no_source_that_hashes_pixels_writes_a_hash_inline() {
    // Image hashes stand in tests/pins/*.txt, which `REPRISE_BLESS=1` rewrites, so a source that
    // hashes pixels with FNV-1a writes no other 64-bit literal.
    let mut hits = Vec::new();
    for (path, text) in sources() {
        let hashes = text.lines().any(|l| {
            let l = l.split("//").next().unwrap_or_default();
            l.contains("fnv") || literals(l).iter().any(|&(_, v)| v == FNV_OFFSET)
        });
        if !hashes {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            for (token, v) in literals(code) {
                if v >= 1 << 52 && v != FNV_OFFSET {
                    hits.push(format!("{path}:{}: {token}", n + 1));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "hashes go in tests/pins via reprisekit::check_pins!, not inline:\n{}",
        hits.join("\n")
    );
}
