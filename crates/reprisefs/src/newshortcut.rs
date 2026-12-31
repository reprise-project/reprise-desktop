//! New > Shortcut's targets. A web address becomes a `Type=Link`, anything else a
//! `Type=Application` launcher: a program from the list, an existing file or folder, or a command
//! line. The file is written trusted, as the desktop runs only trusted launchers.

use reprisekit::controls::newshortcut::NAME_MAX_BYTES;
use reprisekit::tr;
use std::io;
use std::path::{Path, PathBuf};

use crate::apps::{self, AppEntry, Launch};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    App(Box<AppEntry>),
    Path {
        path: PathBuf,
        is_dir: bool,
    },
    Web(String),
    /// A command line whose program was found, as [`apps::typed_command`] writes it.
    Command(String),
}

/// A web address, a path ([`apps::typed_path`]) that exists, or a command line whose program is
/// found; a program file's path is a command. Err is the error box's text.
pub fn read_typed(text: &str, home: Option<&Path>) -> Result<Target, String> {
    read_typed_with(text, home, |p| crate::autostart::find_program(p).is_some())
}

fn read_typed_with(
    text: &str,
    home: Option<&Path>,
    found: impl Fn(&str) -> bool,
) -> Result<Target, String> {
    let text = text.trim();
    if crate::dropdata::is_web_url(text) {
        return Ok(Target::Web(text.to_string()));
    }
    if let Some(path) = apps::typed_path(text, home)
        && let Ok(meta) = std::fs::metadata(&path)
    {
        if let Some(program) = path.to_str().filter(|_| crate::program::is_program(&path, &meta)) {
            return Ok(Target::Command(apps::command_line(&[program])));
        }
        return Ok(Target::Path { is_dir: meta.is_dir(), path });
    }
    let command = apps::typed_command(text);
    let argv = apps::exec_argv(&command);
    match argv.first() {
        Some(program) if found(program) => Ok(Target::Command(command)),
        Some(program) => {
            let whole = apps::unquoted(text);
            let program = whole.as_ref().unwrap_or(program);
            Err(tr!("shortcut-no-program", program = program.as_str()))
        }
        None => Err(tr!("shortcut-no-location")),
    }
}

impl Target {
    /// What the name page offers; never holds a `/`.
    pub fn default_name(&self) -> String {
        let file_name = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        };
        let name = match self {
            Target::App(app) => app.name.clone(),
            Target::Path { path, .. } => file_name(path),
            Target::Web(url) => web_host(url).unwrap_or(url).to_string(),
            Target::Command(cmd) => {
                apps::exec_argv(cmd).first().map(|p| file_name(Path::new(p))).unwrap_or_default()
            }
        };
        name.replace('/', "-")
    }

    /// Why the desktop would not start a launcher of this program or command, for the wizard. Stats
    /// the program's path.
    pub fn refused(&self, terminal: &str) -> Option<String> {
        match self {
            Target::App(_) | Target::Command(_) => {
                let text = self.launcher(&self.default_name(), None)?;
                apps::refusal(&text, terminal).map(|(_, said)| said)
            }
            Target::Path { .. } | Target::Web(_) => None,
        }
    }

    /// `icon` is a web address's or command's. None for a path or command a desktop entry cannot
    /// hold (a control character, whitespace other than a space, a path that is not UTF-8).
    pub fn launcher(&self, name: &str, icon: Option<&str>) -> Option<String> {
        let (icon, command) = match self {
            Target::Web(url) => {
                return apps::link_text_with(name, url, icon.unwrap_or("text-html"));
            }
            Target::App(app) => return apps::app_launcher_text(name, app),
            Target::Path { path, is_dir } => (
                Some(if *is_dir {
                    "folder".to_string()
                } else {
                    crate::icons::icon_for_file(path).to_string()
                }),
                apps::open_command_as(path, *is_dir)?,
            ),
            Target::Command(cmd) => {
                (Some(icon.unwrap_or("application-x-executable").into()), cmd.clone())
            }
        };
        apps::launcher_text(name, icon.as_deref(), Launch::Exec(&command))
    }
}

/// Without user and port; None when it names none.
fn web_host(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    };
    Some(host).filter(|h| !h.is_empty())
}

/// For a web shortcut: the icon of the program the mime-apps lists open https or http links in.
pub fn browser_icon(apps: &[AppEntry]) -> Option<String> {
    ["x-scheme-handler/https", "x-scheme-handler/http"]
        .into_iter()
        .find_map(|mime| crate::props::default_app_entry(mime, apps)?.icon.clone())
        .filter(|icon| !icon.contains(char::is_control))
}

/// The icon of the entry in `apps` named after the program `cmd` starts
/// ([`crate::recent::program_of`]; `foot.desktop` for `foot -e htop`), else of the first whose
/// `Exec=` starts it. None for one of [`apps::wraps`].
pub fn command_icon(cmd: &str, apps: &[AppEntry]) -> Option<String> {
    let program = |line: &str| crate::recent::program_of(&apps::exec_argv(line));
    let want = program(cmd).filter(|p| !apps::wraps(p))?;
    let runs =
        (apps.iter()).filter(|a| a.icon.is_some() && program(&a.exec_line) == Some(want.clone()));
    let named = |a: &&AppEntry| a.id.stem().to_lowercase() == want;
    let app = runs.clone().find(named).or_else(|| runs.clone().next())?;
    app.icon.clone().filter(|icon| !icon.contains(char::is_control))
}

pub fn is_http(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| {
        ["http", "https"].contains(&scheme.to_ascii_lowercase().as_str())
    })
}

/// How long the title fetch may take in all, connecting and redirects included, in seconds.
const TITLE_WAIT: &str = "3";
/// How much of the page the title is looked for in.
const TITLE_READ: u64 = 8 * 1024;
/// The longest name a title gives, in characters; [`NAME_MAX_BYTES`] caps it too.
const TITLE_MAX: usize = 100;

/// The page's `<title>` as a shortcut name, read by curl within [`TITLE_WAIT`] from the first
/// [`TITLE_READ`] bytes. None offline, on an error status, past the wait, or without a title.
/// Blocks: call it off the UI thread.
pub fn page_title(url: &str) -> Option<String> {
    if !is_http(url) {
        return None;
    }
    let mut child = std::process::Command::new("curl")
        .args(curl_args(url))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut head = Vec::new();
    let read = child.stdout.take().map(|out| {
        use std::io::Read;
        out.take(TITLE_READ).read_to_end(&mut head)
    });
    let _ = child.kill();
    let _ = child.wait();
    read?.ok()?;
    title_in(&head)
}

/// curl's arguments for [`page_title`]: no `.curlrc` (`-q` first), `url` taken as written rather
/// than as a glob, which would turn `[`, `]`, `{` and `}` into many requests.
fn curl_args(url: &str) -> Vec<&str> {
    vec![
        "-q",
        "--globoff",
        "--silent",
        "--fail",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--max-time",
        TITLE_WAIT,
        url,
    ]
}

/// The first `<title>` in `html` as a name: entities decoded, hidden characters and leading dots (a
/// hidden file) dropped, `/` made `-`, cut to [`TITLE_MAX`] and [`NAME_MAX_BYTES`].
fn title_in(html: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(html);
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    let open = loop {
        let at = from + lower[from..].find("<title")?;
        let next = lower[at + 6..].chars().next()?;
        if next == '>' || next.is_ascii_whitespace() {
            break at;
        }
        from = at + 6;
    };
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let words = decode_entities(&text[start..end]);
    if words.contains(char::REPLACEMENT_CHARACTER) {
        return None;
    }
    let words: String = words.chars().filter(|&c| !hidden(c)).collect();
    let joined = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let joined = joined.trim_start_matches(['.', ' ']).replace('/', "-");
    let mut name = String::new();
    for c in joined.chars().take(TITLE_MAX) {
        if name.len() + c.len_utf8() > NAME_MAX_BYTES {
            break;
        }
        name.push(c);
    }
    let name = name.trim_end().to_string();
    (!name.is_empty()).then_some(name)
}

/// A control, or a bidi or zero-width format character, which would turn or pad the label unseen.
/// The zero-width joiner and non-joiner stay: scripts and emoji sequences spell with them.
pub(crate) fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061C}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}')
        || matches!(c, '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// `s` with HTML's character references decoded: numeric ones and the named ones titles use;
/// any other `&` stays as written.
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let decoded = rest[1..].find(';').filter(|&n| n <= 10).and_then(|n| {
            let name = &rest[1..1 + n];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                "ndash" => '\u{2013}',
                "mdash" => '\u{2014}',
                "laquo" => '\u{AB}',
                "raquo" => '\u{BB}',
                "lsquo" => '\u{2018}',
                "rsquo" => '\u{2019}',
                "ldquo" => '\u{201C}',
                "rdquo" => '\u{201D}',
                "hellip" => '\u{2026}',
                "middot" => '\u{B7}',
                "bull" => '\u{2022}',
                "copy" => '\u{A9}',
                "reg" => '\u{AE}',
                "trade" => '\u{2122}',
                _ => {
                    let num = name.strip_prefix('#')?;
                    let code = match num.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => num.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, n + 2))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Writes launcher `text` into `dir` as `name.desktop`, numbered past a name taken, trusted
/// ([`apps::write_launcher`]).
pub fn write(dir: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    let file = format!("{name}.desktop");
    let put = |to: &Path| apps::write_launcher(to, text);
    crate::ops::try_numbered(dir, file.as_ref(), false, put).map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;

    fn read(text: &str) -> Result<Target, String> {
        read_typed_with(text, Some(Path::new("/home/u")), |p| p == "htop")
    }

    #[test]
    fn a_quoted_location_is_a_path_with_its_spaces_and_home() {
        let home = tempfile::tempdir().unwrap();
        let file = home.file("my notes.txt", "a");
        let full = file.to_str().unwrap();
        for typed in [
            "\"~/my notes.txt\"".to_string(),
            "'~/my notes.txt'".into(),
            "~/my notes.txt".into(),
            format!("\"{full}\""),
            format!("'{full}'"),
        ] {
            assert_eq!(
                read_typed(&typed, Some(home.path())),
                Ok(Target::Path { path: file.clone(), is_dir: false }),
                "{typed}"
            );
        }
        for typed in ["'~/no notes.txt'", "\"~/no notes.txt\""] {
            let why = read_typed(typed, Some(home.path())).unwrap_err();
            assert!(why.contains("~/no notes.txt"), "{why}");
        }
    }

    #[test]
    fn a_typed_location_reads_as_a_web_address_a_path_or_a_found_command() {
        assert_eq!(
            read(" https://example.org/a "),
            Ok(Target::Web("https://example.org/a".into()))
        );
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.file("notes.txt", "");
        assert_eq!(
            read(&file.to_string_lossy()),
            Ok(Target::Path { path: file.clone(), is_dir: false })
        );
        assert_eq!(
            read(&tmp.path().to_string_lossy()),
            Ok(Target::Path { path: tmp.path().to_path_buf(), is_dir: true })
        );
        assert_eq!(read("htop -d 5"), Ok(Target::Command("htop -d 5".into())));
        let missing = read("htpo").unwrap_err();
        assert!(missing.contains("'htpo'"), "{missing}");
        assert!(read("~/gone.txt").is_err(), "a path that is not there");
    }

    #[test]
    fn a_typed_windows_path_is_kept_as_typed() {
        for (typed, path) in [
            (r"wine C:\foo\a.exe /s", r"C:\foo\a.exe"),
            (r"wine \\nas\a.exe /s", r"\\nas\a.exe"),
            (r#"wine "C:\My Files\a.exe" /s"#, r"C:\My Files\a.exe"),
            (r#"wine "C:\%TEMP%\a.exe" /s"#, r"C:\%TEMP%\a.exe"),
            (r"wine C:\%TEMP%\a.exe /s", r"C:\%TEMP%\a.exe"),
        ] {
            let target = read_typed_with(typed, None, |p| p == "wine").unwrap();
            let text = target.launcher("A", None).unwrap();
            let app = apps::parse_desktop_any(&text, &"a.desktop".parse().unwrap()).unwrap();
            assert_eq!(apps::exec_argv(&app.exec_line), ["wine", path, "/s"], "{text}");
        }
    }

    #[test]
    fn a_typed_executable_path_becomes_a_command() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.file("my tool", "#!/bin/sh\n");
        let typed = file.to_str().unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        let target = read_typed(typed, None).unwrap();
        assert_eq!(target, Target::Command(apps::command_line(&[typed])));
        let text = target.launcher("Tool", None).unwrap();
        assert!(text.contains(&format!("Exec=\"{typed}\"\n")), "{text}");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let photo = tmp.file("photo.jpg", b"\xff\xd8\xff");
        let launcher = tmp.file("Firefox.desktop", "#!/usr/bin/env xdg-open\n[Desktop Entry]\n");
        for f in [&photo, &launcher] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for (f, why) in [
            (&file, "no execute bit"),
            (&photo, "neither #! nor ELF"),
            (&launcher, "a .desktop file"),
        ] {
            assert_eq!(
                read_typed(f.to_str().unwrap(), None),
                Ok(Target::Path { path: f.clone(), is_dir: false }),
                "{why}"
            );
        }
    }

    #[test]
    fn a_terminal_program_shortcut_keeps_terminal_and_path() {
        let id = "htop.desktop".parse().unwrap();
        let app = apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=htop\nExec=htop\nTerminal=true\nPath=/opt/a b\n",
            &id,
        )
        .unwrap();
        let mut tabbed = app.clone();
        let text = Target::App(Box::new(app)).launcher("Top", None).unwrap();
        let written = apps::parse_desktop(&text, &id).unwrap();
        assert!(written.terminal, "{text}");
        assert_eq!(written.path.as_deref(), Some(Path::new("/opt/a b")));
        tabbed.path = Some(PathBuf::from("/opt/a\tb"));
        let text = Target::App(Box::new(tabbed)).launcher("Top", None).unwrap();
        assert!(
            text.contains("Terminal=true\n") && !text.contains("Path="),
            "a Path= with a tab is left out: {text}"
        );
        let plain = apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Notepad\nExec=reprise-notepad\n",
            &id,
        )
        .unwrap();
        let text = Target::App(Box::new(plain)).launcher("N", None).unwrap();
        assert!(!text.contains("Terminal=") && !text.contains("Path="), "{text}");
    }

    #[test]
    fn each_target_writes_the_launcher_the_desktop_opens() {
        let folder = Target::Path { path: "/home/u/Music".into(), is_dir: true };
        assert_eq!(folder.default_name(), "Music");
        let text = folder.launcher("Music", None).unwrap();
        assert!(text.starts_with("[Desktop Entry]\nType=Application\nName=Music\n"));
        assert!(
            text.contains("Icon=folder\n")
                && text.contains("Exec=reprise-explorer /home/u/Music\n")
        );
        let file = Target::Path { path: "/home/u/a b.txt".into(), is_dir: false };
        let text = file.launcher("a", None).unwrap();
        assert!(text.contains("Exec=xdg-open \"/home/u/a b.txt\"\n"));
        assert!(text.contains("Icon=text-x-generic\n"), "a name every theme carries");
        let cmd = Target::Command("date +%s".into());
        assert_eq!(cmd.default_name(), "date");
        assert!(
            cmd.launcher("Date", None).unwrap().contains("Exec=date +%%s\n"),
            "a % is no field code"
        );
        let web = Target::Web("https://example.org".into());
        assert!(web.launcher("Example", None).unwrap().contains("Type=Link\n"));
        let app = apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Notepad\nIcon=notepad\nExec=reprise-notepad %F\n",
            &"notepad.desktop".parse().unwrap(),
        )
        .unwrap();
        let app = Target::App(Box::new(app));
        assert_eq!(app.default_name(), "Notepad");
        let text = app.launcher("Notes", None).unwrap();
        assert!(text.contains("Name=Notes\n") && text.contains("Icon=notepad\n"));
        assert!(text.contains("Exec=reprise-notepad %F\n"), "{text}");
    }

    #[test]
    fn a_page_title_becomes_a_name_and_only_the_title_is_read() {
        let page = |head: &str| title_in(head.as_bytes());
        assert_eq!(
            page("<html><head><TITLE>\n  Docs  &amp; Gui").as_deref(),
            None,
            "cut before its end"
        );
        assert_eq!(
            page("<head><meta charset=utf-8><Title lang=en>Docs &amp;\n Guides &#8212; Ex&#x41;mple</title>")
                .as_deref(),
            Some("Docs & Guides \u{2014} ExAmple")
        );
        assert_eq!(
            page("<titles>no</titles><title>A/B &unknown; &#xZZ;</title>").as_deref(),
            Some("A-B &unknown; &#xZZ;"),
            "a slash would grey Finish"
        );
        assert_eq!(page("<script>document.title='x'</script>"), None);
        assert_eq!(page("<title> \n </title>"), None, "blank");
        assert_eq!(title_in(b"<title>Caf\xe9</title>"), None, "a page that is not in UTF-8");
        let long = format!("<title>{}</title>", "é".repeat(300));
        assert_eq!(page(&long).map(|t| t.chars().count()), Some(TITLE_MAX));
    }

    #[test]
    fn a_program_behind_a_persons_link_is_refused_by_the_wizard_and_by_every_writer() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let t = tempfile::tempdir().unwrap();
        let at = |name: &str| t.path().join(name);
        std::fs::create_dir(at("real")).unwrap();
        std::fs::write(at("real/tool"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(at("real/tool"), std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink(at("real/tool"), at("hop")).unwrap();
        symlink(at("hop"), at("tool")).unwrap();
        let real = std::fs::canonicalize(at("real/tool")).unwrap();
        let said = format!(
            "'{}' is a link to {}. Make a shortcut to that path instead.",
            at("tool").display(),
            real.display()
        );
        let id = "tool.desktop".parse().unwrap();
        let entry = |program: &Path| {
            let line = format!("{} --flag", program.display());
            apps::launcher_text("Tool", None, Launch::Exec(&line)).unwrap()
        };
        let menu = |program: &Path| {
            Target::App(Box::new(apps::parse_desktop(&entry(program), &id).unwrap()))
        };
        let command = |program: &Path| {
            Target::Command(apps::command_line(&[program.display()].map(|p| p.to_string())))
        };
        for target in [command(&at("tool")), menu(&at("tool"))] {
            assert_eq!(target.refused("foot").as_deref(), Some(&*said));
        }
        for target in [command(&real), menu(&real), Target::Web("https://example.org".into())] {
            assert_eq!(target.refused("foot"), None);
        }
        assert!(command(&at("gone")).refused("foot").unwrap().contains("isn't there"));

        let (source, desk, own) = (at("tool.desktop"), at("desk"), at("own.desktop"));
        std::fs::create_dir(&desk).unwrap();
        std::fs::write(&source, entry(&at("tool"))).unwrap();
        apps::write_launcher(&own, &entry(&real)).unwrap();
        let before = std::fs::read_to_string(&own).unwrap();
        let exec = [(crate::launcher::Key::Exec, at("tool").display().to_string())];
        let refused = [
            ("a new one", apps::write_launcher(&desk.join("new.desktop"), &entry(&at("tool")))),
            (
                "a menu entry",
                match crate::ops::put_program_in(&source, &desk, None) {
                    Err(crate::ops::PutError::Io(e)) => Err(e),
                    other => panic!("{other:?}"),
                },
            ),
            ("a new target", crate::launcher::write_keys(&own, &exec)),
        ];
        for (what, done) in refused {
            assert_eq!(reprisekit::ioerr::why(&done.expect_err(what)), said, "{what}");
        }
        assert_eq!(std::fs::read_dir(&desk).unwrap().count(), 0);
        assert_eq!(std::fs::read_to_string(&own).unwrap(), before);
        let gone = [(crate::launcher::Key::Exec, at("gone").display().to_string())];
        crate::launcher::write_keys(&own, &gone).expect("a drive that is away can come back");
    }

    #[test]
    fn a_title_loses_hidden_characters_and_leading_dots_and_fits_a_file_name() {
        let page = |head: &str| title_in(head.as_bytes());
        assert_eq!(
            page("<title>Blog &raquo; Post &ndash; A&hellip; &copy;</title>").as_deref(),
            Some("Blog \u{BB} Post \u{2013} A\u{2026} \u{A9}")
        );
        assert_eq!(
            page("<title>\u{202E}evil&#x202E;\u{200B} \u{FEFF}name</title>").as_deref(),
            Some("evil name")
        );
        assert_eq!(page("<title>a \u{1} b</title>").as_deref(), Some("a b"));
        assert_eq!(page("<title>. News</title>").as_deref(), Some("News"));
        assert_eq!(page("<title>...</title>"), None, "only dots");
        let cjk = page(&format!("<title>{}</title>", "新聞".repeat(50))).expect("a name");
        assert!(cjk.len() <= NAME_MAX_BYTES, "{} bytes", cjk.len());
        assert_eq!(cjk.chars().count(), NAME_MAX_BYTES / 3, "whole characters");
    }

    #[test]
    fn curl_takes_the_address_as_written_and_only_web_addresses() {
        let url = "https://shop.example/items?filter[status]=open&ids[]=1{a,b}";
        let args = curl_args(url);
        assert_eq!(&args[..2], ["-q", "--globoff"], "no .curlrc, no globbing");
        assert_eq!(args.last(), Some(&url));
        for limit in ["--proto", "--proto-redir"] {
            let at = args.iter().position(|a| *a == limit).expect(limit);
            assert_eq!(args[at + 1], "=http,https", "{limit}");
        }
    }

    #[test]
    fn only_http_and_https_count_as_a_browsers_address() {
        assert!(is_http("HTTPS://example.org/"));
        assert!(is_http("http://example.org/"));
        assert!(!is_http("ftp://example.org/"));
        assert!(!is_http("example.org"));
    }

    #[test]
    fn a_web_shortcut_shows_the_browsers_icon() {
        let web = Target::Web("https://example.org/".into());
        let text = web.launcher("Example", Some("firefox")).unwrap();
        assert!(text.contains("\nIcon=firefox\n"), "{text}");
        let text = web.launcher("Example", None).unwrap();
        assert!(text.contains("\nIcon=text-html\n"), "{text}");
    }

    #[test]
    fn a_command_shortcut_shows_its_programs_icon() {
        let entry = |id: &str, text: &str| apps::parse_desktop(text, &id.parse().unwrap()).unwrap();
        let apps = [
            entry(
                "foot-server.desktop",
                "[Desktop Entry]\nType=Application\nName=Foot Server\nIcon=foot-server\nExec=foot --server\n",
            ),
            entry(
                "foot.desktop",
                "[Desktop Entry]\nType=Application\nName=Foot\nIcon=foot\nExec=/usr/bin/foot\n",
            ),
            entry(
                "htop.desktop",
                "[Desktop Entry]\nType=Application\nName=Htop\nIcon=htop\nExec=htop\n",
            ),
            entry(
                "game.desktop",
                "[Desktop Entry]\nType=Application\nName=Game\nIcon=game\nExec=env WINEPREFIX=/w wine game.exe\n",
            ),
            entry(
                "org.example.Viewer.desktop",
                "[Desktop Entry]\nType=Application\nName=Viewer\nIcon=org.example.Viewer\nExec=/usr/bin/flatpak run --branch=stable org.example.Viewer\n",
            ),
            entry(
                "org.example.Editor.desktop",
                "[Desktop Entry]\nType=Application\nName=Editor\nIcon=org.example.Editor\nExec=/usr/bin/flatpak run org.example.Editor\n",
            ),
            entry(
                "script.desktop",
                "[Desktop Entry]\nType=Application\nName=Script\nIcon=script\nExec=sh -c \"echo hi\"\n",
            ),
        ];
        let icon = |cmd: &str| command_icon(cmd, &apps);
        assert_eq!(icon("foot -e htop").as_deref(), Some("foot"), "the entry named after it");
        assert_eq!(icon("/usr/bin/htop -t").as_deref(), Some("htop"), "by file name");
        assert_eq!(icon("date +%s"), None);
        assert_eq!(
            icon("env GDK_BACKEND=x11 htop").as_deref(),
            Some("htop"),
            "past env and its settings"
        );
        assert_eq!(icon("env FOO=1 gimp"), None, "not the icon of another env entry");
        assert_eq!(
            icon("flatpak run org.example.Editor").as_deref(),
            Some("org.example.Editor"),
            "the app flatpak runs, not the first Flatpak entry"
        );
        assert_eq!(icon("flatpak run org.example.Other"), None);
        assert_eq!(icon("sh -c 'echo bye'"), None, "a shell names no program");
        assert_eq!(icon("wine other.exe"), None, "not the icon of another wine entry");
        let text = Target::Command("foot -e htop".into())
            .launcher("foot", icon("foot -e htop").as_deref())
            .unwrap();
        assert!(text.contains("\nIcon=foot\n"), "{text}");
        let text = Target::Command("date".into()).launcher("date", None).unwrap();
        assert!(text.contains("\nIcon=application-x-executable\n"), "{text}");
    }

    #[test]
    fn a_web_address_offers_its_host_as_the_name() {
        let name = |url: &str| Target::Web(url.into()).default_name();
        assert_eq!(name("https://example.com"), "example.com");
        assert_eq!(name("https://www.example.com/a/b?q=1#top"), "www.example.com");
        assert_eq!(name("http://u:pw@example.com:8080/"), "example.com");
        assert_eq!(name("http://[::1]:8080/x"), "[::1]");
        assert_eq!(name("ftp:///pub/x"), "ftp:---pub-x", "no host: the address, no /");
        let root = Target::Path { path: "/".into(), is_dir: true };
        assert_eq!(root.default_name(), "-");
    }

    #[test]
    fn a_shortcut_takes_a_free_name_and_is_trusted() {
        let tmp = tempfile::tempdir().unwrap();
        let text = Target::Command("htop".into()).launcher("htop", None).unwrap();
        let first = write(tmp.path(), "htop", &text).unwrap();
        let second = write(tmp.path(), "htop", &text).unwrap();
        assert_eq!(first, tmp.path().join("htop.desktop"));
        assert_eq!(second, tmp.path().join("htop (2).desktop"));
        assert!(apps::read_trusted(&second).is_some(), "the desktop runs it");
    }
}
