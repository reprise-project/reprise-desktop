//! Files a paired device sends over Bluetooth: the name one is saved under in Downloads, the
//! Accept / Decline prompt's text, the balloons after it and what their Open runs.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use reprisefs::apps::{AppEntry, MimeDb};
use reprisefs::names;
use reprisefs::program::Confirm;
use reprisefs::props::Opening;
use reprisekit::tr;

use crate::bz::Offer;

pub const ACCEPT: usize = 0;
pub fn buttons() -> Vec<String> {
    vec![tr!("offer-accept"), tr!("offer-decline")]
}
/// The received balloon's buttons, in [`reprisetray::Msg::BalloonButton`] order.
pub const OPEN: usize = 0;
pub fn balloon_buttons() -> [String; 2] {
    [tr!("received-open"), tr!("received-show-in-folder")]
}

/// Longest saved name in bytes, under the usual 255-byte limit with room for " (99)".
const NAME_MAX: usize = 200;
/// Longest offered name the prompt and balloons show in full, in characters.
const SHOWN_MAX: usize = 60;

/// `offered` as one file name: separators, control and format characters (bidi marks) become
/// `_`, leading dots and spaces go, and a name over [`NAME_MAX`] bytes keeps a short extension.
pub fn safe_name(offered: &str) -> String {
    let clean: String = offered
        .chars()
        .map(|c| match c {
            '/' | '\\' => '_',
            c if c.is_control() || names::invisible(c) => '_',
            c => c,
        })
        .collect();
    let clean = clean
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end();
    if clean.is_empty() {
        return "file".into();
    }
    if clean.len() <= NAME_MAX {
        return clean.to_string();
    }
    let ext = clean
        .rfind('.')
        .map(|i| &clean[i..])
        .filter(|e| e.len() <= 16)
        .unwrap_or("");
    let mut cut = NAME_MAX - ext.len();
    while !clean.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{ext}", &clean[..cut])
}

/// The user's Downloads folder (`XDG_DOWNLOAD_DIR`).
pub fn downloads() -> Option<PathBuf> {
    reprisefs::places::user_dir("DOWNLOAD", "Downloads")
}

/// What every [`incoming_name`] starts with.
pub const INCOMING: &str = ".reprise-";

/// The name obexd writes `transfer` (its object path) under in its own folder until it is
/// complete: hidden, and unique while obexd runs.
pub fn incoming_name(transfer: &str) -> String {
    let mut parts = transfer.rsplit('/');
    let (t, s) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    format!("{INCOMING}{}", safe_name(&format!("{s}-{t}")))
}

/// Moves the received file `from` into `dir` (made if missing) as `offered` cleaned, numbered
/// `name (2)`... when taken. The move never replaces anything at a name, a symlink included.
/// The file gets the mode a new file in `dir` would (0666 less the umask) before it moves.
pub fn land(from: &Path, dir: &Path, offered: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    if let Err(e) = as_new_file(from) {
        if e.kind() == io::ErrorKind::NotFound || e.kind() == io::ErrorKind::InvalidInput {
            return Err(e);
        }
        log::warn!("{}: the mode was not changed: {e}", from.display());
    }
    let name = safe_name(offered);
    for candidate in names::numbered(OsStr::new(&name), names::paren).take(1000) {
        let to = dir.join(candidate);
        match reprisefs::trash::move_to_free(from, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Gives regular file `path` (never a link's target) the mode 0666 under the umask, in place of
/// obexd's 0600.
fn as_new_file(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    f.set_permissions(std::fs::Permissions::from_mode(0o666 & !umask()))
}

/// The process's umask, read from /proc so no thread sees it changed; 077 when unreadable.
fn umask() -> u32 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| umask_in(&s))
        .unwrap_or(0o077)
}

/// The `Umask:` line of /proc/<pid>/status text.
fn umask_in(status: &str) -> Option<u32> {
    let v = status.lines().find_map(|l| l.strip_prefix("Umask:"))?;
    u32::from_str_radix(v.trim(), 8).ok()
}

fn shown(name: &str) -> String {
    if name.chars().count() <= SHOWN_MAX {
        return name.to_string();
    }
    let cut: String = name.chars().take(SHOWN_MAX - 3).collect();
    format!("{cut}...")
}

/// The prompt's text: who sends what, its size when the device said, and where it goes.
pub fn prompt(o: &Offer) -> String {
    let mut lines = vec![
        tr!("offer-sender", sender = o.sender.as_str()),
        String::new(),
        tr!("offer-file", name = shown(&safe_name(&o.name))),
    ];
    if let Some(size) = o.size {
        lines.push(tr!(
            "offer-size",
            size = reprisefs::replace::size_text(size)
        ));
    }
    lines.push(String::new());
    lines.push(tr!("offer-destination"));
    lines.join("\n")
}

/// The balloon for a file saved at `path`, with [`balloon_buttons`].
pub fn received(path: &Path, sender: &str) -> (String, String) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    (
        tr!("received-summary"),
        tr!("received-body", name = shown(&name), sender = sender),
    )
}

/// What the received balloon's Open does with a file.
#[derive(Debug, PartialEq, Eq)]
pub enum Open {
    Now(Opening),
    /// The file's program runs it: ask Run or Cancel first, and Run starts this.
    Ask(Opening),
}

/// Open on the balloon for the file at `path`: its type's default program from `globs` and
/// `apps`, else its folder. A file that program runs asks first as `how` says, as Explorer does,
/// and a program entry (`Type=Application`) only shows in its folder. Reads the file.
pub fn open(path: &Path, globs: &MimeDb, apps: &[AppEntry], terminal: &str, how: Confirm) -> Open {
    if reprisefs::apps::launchable(path) != reprisefs::apps::Launchable::No {
        return Open::Now(reprisefs::props::shown_in_folder(path));
    }
    let mime = reprisefs::apps::mime_of_in(globs, path);
    let app = (mime.as_deref()).and_then(|m| reprisefs::props::default_app_entry(m, apps));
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
    (
        tr!("not-received-summary"),
        tr!(
            "not-received-body",
            name = shown(&safe_name(name)),
            sender = sender
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_received_files_balloon_offers_open_and_show_in_folder() {
        assert_eq!(balloon_buttons(), ["Open", "Show in Folder"]);
    }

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
        for empty in ["", ".", "..", "...", "   ", " ..", ". ."] {
            assert_eq!(safe_name(empty), "file", "{empty:?}");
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
        let incoming = dir.join("in");
        std::fs::create_dir_all(&incoming).unwrap();
        let got = |name: &str| {
            let from = incoming.join(".reprise-session0-transfer0");
            std::fs::write(&from, name).unwrap();
            land(&from, &dir.join("Downloads"), name).unwrap()
        };
        let down = dir.join("Downloads");
        assert_eq!(got("photo.jpg"), down.join("photo.jpg"));
        assert_eq!(
            std::fs::read_to_string(down.join("photo.jpg")).unwrap(),
            "photo.jpg"
        );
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
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join(".reprise-session0-transfer0");
        std::fs::write(&from, "x").unwrap();
        std::fs::set_permissions(&from, std::fs::Permissions::from_mode(0o600)).unwrap();
        let to = land(&from, &dir.join("Downloads"), "a.txt").unwrap();
        let mode = std::fs::metadata(&to).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o666 & !umask(), "0666 under the umask");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_umask_is_read_from_proc_status() {
        assert_eq!(umask_in("Name:\tx\nUmask:\t0022\nState:\tR\n"), Some(0o022));
        assert_eq!(umask_in("Umask:\t0077\n"), Some(0o077));
        assert_eq!(umask_in("Name:\tx\n"), None);
        assert!(umask_in(&std::fs::read_to_string("/proc/self/status").unwrap()).is_some());
    }

    #[test]
    fn the_incoming_name_is_hidden_and_names_the_transfer() {
        assert_eq!(
            incoming_name("/org/bluez/obex/server/session3/transfer7"),
            ".reprise-session3-transfer7"
        );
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
        let no_size = Offer { size: None, ..o };
        assert!(!prompt(&no_size).contains("Size"));
    }

    fn entry(id: &str, exec: &str, mime: &str) -> AppEntry {
        let text =
            format!("[Desktop Entry]\nType=Application\nName=E\nExec={exec}\nMimeType={mime};\n");
        reprisefs::apps::parse_desktop(&text, &id.parse().unwrap()).unwrap()
    }

    /// A fresh folder for test `name`, removed first if an earlier run left it.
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
            entry(
                "winex.desktop",
                "wine start /unix %f",
                "application/x-msdownload",
            ),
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
            assert!(
                matches!(open(name, Confirm::Skip), Open::Now(_)),
                "{name}: asked off"
            );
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
        let path = dir.join("setup.exe");
        std::fs::write(&path, b"MZ").unwrap();
        let globs = MimeDb::parse(["50:application/x-msdownload:*.exe\n"]);
        let got = super::open(&path, &globs, &[], "xterm", Confirm::Ask);
        assert_eq!(got, Open::Now(reprisefs::props::shown_in_folder(&path)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_shows_a_received_program_entry_in_its_folder() {
        let dir = scratch("entry");
        let path = dir.join("tool.desktop");
        std::fs::write(
            &path,
            "[Desktop Entry]\nType=Application\nName=T\nExec=sh\n",
        )
        .unwrap();
        let globs = MimeDb::parse(["50:application/x-desktop:*.desktop\n"]);
        let apps = [entry(
            "runner.desktop",
            "runner %f",
            "application/x-desktop",
        )];
        let got = super::open(&path, &globs, &apps, "xterm", Confirm::Skip);
        assert_eq!(got, Open::Now(reprisefs::props::shown_in_folder(&path)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn balloons_name_the_file_and_sender() {
        assert_eq!(
            received(Path::new("/home/u/Downloads/a (2).jpg"), "Pixel"),
            (
                "File received".to_string(),
                "a (2).jpg from Pixel is in Downloads.".to_string()
            )
        );
        let (_, body) = not_received(&"x".repeat(100), "Pixel");
        assert!(
            body.starts_with(&format!("{}...", "x".repeat(57))),
            "{body}"
        );
    }
}
