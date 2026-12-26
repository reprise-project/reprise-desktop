//! Files a paired device sends: their saved name, the prompt, the balloons and what Open runs.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reprisefs::apps::{AppEntry, MimeDb};
use reprisefs::names;
use reprisefs::program::Confirm;
use reprisefs::props::Opening;
use reprisekit::elide::cut_middle;
use reprisekit::tr;

use crate::bz::Offer;

pub const ACCEPT: usize = 0;
pub fn buttons() -> Vec<String> {
    vec![tr!("offer-accept"), tr!("offer-decline")]
}
/// The buttons of the balloon for the file at `path`, in [`reprisetray::Msg::BalloonButton`] order.
/// Explorer hides one that still has obexd's name, so its balloon offers no folder.
pub fn balloon_buttons(path: &Path) -> Vec<String> {
    let hidden = path.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
    let folder = (!hidden).then(|| tr!("received-show-in-folder"));
    std::iter::once(tr!("received-open")).chain(folder).collect()
}
/// Of the received file's balloon; its other button shows the file in its folder.
pub const OPEN: usize = 0;
/// Longest saved name in bytes, under the usual 255-byte limit with room for " (99)".
const NAME_MAX: usize = 200;

/// `offered` as one file name of at most [`NAME_MAX`] bytes: separators, control and format
/// characters become `_`, leading dots go, a run of spaces is one, a short extension stays.
pub fn safe_name(offered: &str) -> String {
    let mut clean: Vec<char> = offered
        .chars()
        .map(|c| match c {
            '/' | '\\' => '_',
            c if c.is_control() || names::invisible(c) => '_',
            c => c,
        })
        .collect();
    clean.dedup_by(|c, last| c.is_whitespace() && last.is_whitespace());
    let clean = String::from_iter(clean);
    let clean = clean.trim_start_matches(|c: char| c == '.' || c.is_whitespace()).trim_end();
    if clean.is_empty() {
        return "file".into();
    }
    if clean.len() <= NAME_MAX {
        return clean.to_string();
    }
    let ext = clean.rfind('.').map(|i| &clean[i..]).filter(|e| e.len() <= 16).unwrap_or("");
    format!("{}{ext}", &clean[..clean.floor_char_boundary(NAME_MAX - ext.len())])
}

pub fn downloads() -> Option<PathBuf> {
    reprisefs::places::user_dir("DOWNLOAD", "Downloads")
}

/// Downloads, made if need be. `TimedOut` past `wait`: a mount whose server is gone may not answer.
pub fn downloads_within(wait: Duration) -> io::Result<PathBuf> {
    let dir = downloads().ok_or(io::ErrorKind::NotFound)?;
    let made = dir.clone();
    let made = reprisexdg::worker::Worker::new("downloads")
        .ask(wait, move || std::fs::create_dir_all(made));
    made.unwrap_or(Err(io::ErrorKind::TimedOut.into())).map(|()| dir)
}

/// Where a complete file waits until it is in Downloads. Anything may empty the cache folder, and
/// the obexd of another desktop lets trusted devices write into its own folder there.
pub fn waiting() -> Option<PathBuf> {
    Some(reprisexdg::data_home()?.join("reprise/received"))
}

pub const INCOMING: &str = ".reprise-";

/// How each [`incoming_name`] of `transfer` starts: hidden, and no other's while obexd runs.
pub fn incoming_prefix(transfer: &str) -> String {
    let mut parts = transfer.rsplit('/');
    let (t, s) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    format!("{INCOMING}{}-", safe_name(&format!("{s}-{t}")))
}

/// obexd writes `transfer` under this name until it is complete. The time is in it as the next
/// obexd counts from 0 again, and would write over a complete file that could not be moved.
pub fn incoming_name(transfer: &str, offered: &str) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{}{now}-{}", incoming_prefix(transfer), safe_name(offered))
}

/// A received file's name, less what [`incoming_name`] put before it.
pub fn real_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match name.starts_with(INCOMING) {
        true => name.splitn(5, '-').last().unwrap_or_default().to_owned(),
        false => name.into_owned(),
    }
}

/// Numbered when the name is taken, by a symlink too. The file gets a new file's mode before
/// anything can fail: the next start tells it from an unfinished one by that.
pub fn land(from: &Path, dir: &Path, offered: &str) -> io::Result<PathBuf> {
    if let Err(e) = as_new_file(from) {
        if e.kind() == io::ErrorKind::NotFound || e.kind() == io::ErrorKind::InvalidInput {
            return Err(e);
        }
        log::warn!("{}: the mode was not changed: {e}", from.display());
    }
    std::fs::create_dir_all(dir)?;
    let put = |to: &Path| reprisefs::trash::move_to_free(from, to);
    let name = safe_name(offered);
    reprisefs::ops::try_numbered(dir, OsStr::new(&name), false, put).map(|(_, path)| path)
}

/// obexd makes its files 0600. Never follows a link.
fn as_new_file(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let f = reprisefs::ops::open_regular_nofollow(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o666 & !reprisefs::ops::umask()))
}

/// A long one loses its middle, as the end tells the type of the file.
fn shown(name: &str) -> String {
    cut_middle(&names::shown_line(name, usize::MAX), 60, 17).into()
}

pub fn shown_offered(name: &str) -> String {
    shown(&safe_name(name))
}

pub fn prompt(o: &Offer) -> String {
    let mut lines = vec![
        tr!("offer-sender", sender = o.sender.as_str()),
        String::new(),
        tr!("offer-file", name = shown_offered(&o.name)),
    ];
    if let Some(size) = o.size {
        lines.push(tr!("offer-size", size = reprisefs::props::short_size(size)));
    }
    lines.push(String::new());
    lines.push(tr!("offer-destination"));
    lines.join("\n")
}

fn said(path: &Path) -> String {
    shown(&real_name(path))
}

/// `sender` is None for a file that waited for this start.
pub fn received(path: &Path, sender: Option<&str>) -> (String, String) {
    let name = said(path);
    let body = match sender {
        Some(sender) => tr!("received-body", name = name, sender = sender),
        None => tr!("received-late-body", name = name),
    };
    (tr!("received-summary"), body)
}

pub fn kept(path: &Path, why: &str) -> (String, String) {
    let folder = path.parent().unwrap_or(path).display().to_string();
    (tr!("kept-summary"), tr!("kept-body", name = said(path), why = why, folder = folder))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Open {
    Now(Opening),
    /// The file's program runs it: ask Run or Cancel first, and Run starts this.
    Ask(Opening),
}

/// Its type's default program, else its folder. A file that program runs asks first as `how` says;
/// a program entry (`Type=Application`) only shows in its folder. Reads the file.
pub fn open(path: &Path, globs: &MimeDb, apps: &[AppEntry], terminal: &str, how: Confirm) -> Open {
    if reprisefs::apps::launchable(path) != reprisefs::apps::Launchable::No {
        return Open::Now(reprisefs::props::shown_in_folder(path));
    }
    let mime = reprisefs::apps::mime_of_in(globs, path);
    let app = reprisefs::props::opener(path, mime.as_deref(), apps);
    let found = app.map(|a| reprisefs::props::open_file(path, a, terminal));
    let opening = reprisefs::props::open_command(path, found.transpose());
    let runs = opening.app.is_some()
        && reprisefs::program::opens_as_a_program(path, mime.as_deref(), app)
        && reprisefs::program::asks_first(path, how);
    match runs {
        true => Open::Ask(opening),
        false => Open::Now(opening),
    }
}

pub fn not_received(name: &str, sender: &str) -> (String, String) {
    let body = tr!("not-received-body", name = shown_offered(name), sender = sender);
    (tr!("not-received-summary"), body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;

    #[test]
    fn safe_name_keeps_the_file_in_one_folder() {
        assert_eq!(safe_name("holiday.jpg"), "holiday.jpg");
        assert_eq!(safe_name("../../.bashrc"), "_.._.bashrc");
        assert_eq!(safe_name("/etc/passwd"), "_etc_passwd");
        assert_eq!(safe_name("..\\win.ini"), "_win.ini");
        assert_eq!(safe_name(".hidden"), "hidden");
        assert_eq!(safe_name(" .bashrc"), "bashrc");
        assert_eq!(safe_name(". .profile"), "profile");
        assert_eq!(safe_name("invoice\u{202e}fdp.sh"), "invoice_fdp.sh");
        assert_eq!(safe_name("a\nb\0c"), "a_b_c");
        assert_eq!(safe_name(&format!("holiday.jpg{}.exe", " ".repeat(50))), "holiday.jpg .exe");
        for empty in ["", ".", "..", "...", "   ", " ..", ". ."] {
            assert_eq!(safe_name(empty), "file", "{empty:?}");
        }
    }

    #[test]
    fn a_file_that_its_folder_hides_has_no_button_for_the_folder() {
        for (name, buttons) in [
            ("a.jpg".to_owned(), &["Open", "Show in Folder"][..]),
            (incoming_name("/session0/transfer0", "a.jpg"), &["Open"]),
        ] {
            assert_eq!(balloon_buttons(&Path::new("/nowhere").join(&name)), buttons, "{name}");
        }
    }

    #[test]
    fn a_long_name_is_cut_keeping_its_extension() {
        let long = format!("{}.jpeg", "é".repeat(150));
        let got = safe_name(&long);
        assert!(got.len() <= NAME_MAX, "{}", got.len());
        assert!(got.ends_with("é.jpeg"), "{got}");
    }

    #[test]
    fn land_numbers_a_taken_name_and_never_follows_a_link() {
        let dir = std::env::temp_dir().join(format!("reprise-bt-land-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let incoming = dir.folder("in");
        let got = |name: &str| {
            let from = incoming.file(".reprise-session0-transfer0", name);
            land(&from, &dir.join("Downloads"), name).unwrap()
        };
        let down = dir.join("Downloads");
        assert_eq!(got("photo.jpg"), down.join("photo.jpg"));
        assert_eq!(std::fs::read_to_string(down.join("photo.jpg")).unwrap(), "photo.jpg");
        assert_eq!(got("photo.jpg"), down.join("photo (2).jpg"));
        let outside = dir.join("outside");
        std::os::unix::fs::symlink(&outside, down.join("link.txt")).unwrap();
        assert_eq!(got("link.txt"), down.join("link (2).txt"));
        assert!(!outside.exists(), "the dangling link was not followed");
        assert_eq!(got("../up.txt"), down.join("_up.txt"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_landed_file_has_a_new_file_s_mode_not_obexd_s() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("reprise-bt-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let from = dir.file(".reprise-session0-transfer0", "x");
        std::fs::set_permissions(&from, std::fs::Permissions::from_mode(0o600)).unwrap();
        let to = land(&from, &dir.join("Downloads"), "a.txt").unwrap();
        let mode = std::fs::metadata(&to).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o666 & !reprisefs::ops::umask());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downloads_on_a_stopped_mount_is_given_up_on() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let dir = downloads().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let _stopped = reprisebus::testsession::StoppedMount::over(&dir);
        let e = downloads_within(Duration::from_millis(50)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn the_incoming_name_is_hidden_and_given_once_and_holds_the_transfer_and_the_real_name() {
        let transfer = "/org/bluez/obex/server/session3/transfer7";
        let long = "x".repeat(300);
        for (offered, real) in [("../a-b.jpg", "_a-b.jpg"), (&long, &long[..NAME_MAX])] {
            let name = incoming_name(transfer, offered);
            assert!(name.starts_with(".reprise-session3-transfer7-"), "{name}");
            assert!(name.len() <= 255, "{}", name.len());
            assert_eq!(real_name(Path::new(&name)), real);
            assert_ne!(name, incoming_name(transfer, offered));
        }
    }

    #[test]
    fn the_prompt_names_the_sender_file_and_size() {
        let o = Offer {
            transfer: "/t".into(),
            sender: "Pixel (AA:BB:CC:DD:EE:01)".into(),
            name: "holiday.jpg".into(),
            size: Some(2_500_000),
            done: None,
        };
        assert_eq!(
            prompt(&o),
            "Pixel (AA:BB:CC:DD:EE:01) wants to send you a file.\n\nFile: holiday.jpg\n\
             Size: 2.39 MB\n\nAccepted files are saved in your Downloads folder."
        );
        let long = Offer { size: None, name: format!("{}.jpg.exe", "holiday".repeat(9)), ..o };
        let said = prompt(&long);
        assert!(!said.contains("Size"));
        let name = "holidayholidayholidayholidayholidayholid...ayholiday.jpg.exe";
        assert!(said.contains(&format!("\nFile: {name}\n")), "{said}");
    }

    fn entry(id: &str, exec: &str, mime: &str) -> AppEntry {
        let text =
            format!("[Desktop Entry]\nType=Application\nName=E\nExec={exec}\nMimeType={mime};\n");
        reprisefs::apps::parse_desktop(&text, &id.parse().unwrap()).unwrap()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("reprise-bt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn opened(open: &Open) -> &Opening {
        match open {
            Open::Now(o) | Open::Ask(o) => o,
        }
    }

    #[test]
    fn open_asks_before_a_file_its_program_runs_and_opens_a_document_at_once() {
        let dir = scratch("open");
        let globs = MimeDb::parse([
            "50:application/x-msdownload:*.exe\n50:text/javascript:*.js\n50:text/plain:*.txt\n",
        ]);
        let apps = [
            entry("winex.desktop", "wine start /unix %f", "application/x-msdownload"),
            entry(
                "wine-extension-js.desktop",
                "wine start /ProgIDOpen JSFile %f",
                "text/javascript",
            ),
            entry("pad.desktop", "pad %f", "text/plain"),
        ];
        let open = |name: &str, how| {
            let path = dir.join(name);
            std::fs::write(&path, b"plain").unwrap();
            super::open(&path, &globs, &apps, "xterm", how)
        };
        for name in ["setup.exe", "x.js"] {
            let got = open(name, Confirm::Ask);
            assert!(matches!(got, Open::Ask(_)), "{name} asks first: {got:?}");
            let argv = &opened(&got).argv;
            assert_eq!(argv[0], "wine", "{name}: Run opens it in its program");
            assert_eq!(argv.last(), Some(&dir.join(name).into_os_string()));
            assert!(matches!(open(name, Confirm::Skip), Open::Now(_)), "{name}: asked off");
        }
        let txt = open("notes.txt", Confirm::Ask);
        let Open::Now(o) = &txt else {
            panic!("a text file opens at once: {txt:?}");
        };
        assert_eq!(o.argv[0], "pad");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_shows_a_runnable_file_no_program_takes_in_its_folder_unasked() {
        let dir = scratch("unopened");
        let path = dir.file("setup.exe", b"MZ");
        let globs = MimeDb::parse(["50:application/x-msdownload:*.exe\n"]);
        let got = super::open(&path, &globs, &[], "xterm", Confirm::Ask);
        assert_eq!(got, Open::Now(reprisefs::props::shown_in_folder(&path)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_shows_a_received_program_entry_in_its_folder() {
        let dir = scratch("entry");
        let path = dir.file("tool.desktop", "[Desktop Entry]\nType=Application\nName=T\nExec=sh\n");
        let globs = MimeDb::parse(["50:application/x-desktop:*.desktop\n"]);
        let apps = [entry("runner.desktop", "runner %f", "application/x-desktop")];
        let got = super::open(&path, &globs, &apps, "xterm", Confirm::Skip);
        assert_eq!(got, Open::Now(reprisefs::props::shown_in_folder(&path)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn balloons_name_the_file_and_sender() {
        assert_eq!(
            received(Path::new("/home/u/Downloads/a (2).jpg"), Some("Pixel")),
            ("File received".to_string(), "a (2).jpg from Pixel is in Downloads.".to_string())
        );
        let (_, body) = kept(Path::new("/c/.reprise-session0-transfer0-17-a-b.jpg"), "Full.");
        assert!(body.starts_with("a-b.jpg was received"), "{body}");
        let (_, body) = not_received(&"x".repeat(100), "Pixel");
        let name = format!("{}...{} from Pixel", "x".repeat(40), "x".repeat(17));
        assert!(body.starts_with(&name), "{body}");
    }
}
