//! The Send To submenu's rows, shared by the desktop's menu and Explorer's.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};

use reprisebus::kdeconnect::{self, Device};
use reprisebus::mutex::lock;

use crate::apps::AppEntry;
use crate::places;
use reprisekit::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendTo {
    Zip,
    DesktopShortcut,
    Mail,
    Folder(PathBuf),
    /// A phone KDE Connect reaches, by its device id.
    Phone(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendToRow {
    pub label: String,
    /// Icon names, alternatives for one icon: hosts try them in `IconCache::rank`'s order.
    pub icons: &'static [&'static str],
    pub dest: SendTo,
    pub enabled: bool,
}

/// The icon of mailing files, on Mail Recipient and Explorer's task pane. A theme without the
/// action names often carries `mail-forward` or the mail program's `internet-mail`.
pub const MAIL_ICONS: &[&str] = &[
    "mail-send",
    "mail-message-new",
    "mail-forward",
    "internet-mail",
];

/// The rows for a desktop folder that is there or not, the Documents folder and `drives`; this
/// touches no file, so a folder on a mount that stopped answering cannot hold it.
pub fn rows(desktop: bool, documents: Option<PathBuf>, drives: &[PathBuf]) -> Vec<SendToRow> {
    let row = |label: &str, icons: &'static [&'static str], dest: SendTo| SendToRow {
        label: label.to_string(),
        icons,
        dest,
        enabled: true,
    };
    let mut rows = vec![
        row(&tr!("compressed-folder"), &["application-zip"], SendTo::Zip),
        SendToRow {
            enabled: desktop,
            ..row(
                "Desktop (create shortcut)",
                &["user-desktop"],
                SendTo::DesktopShortcut,
            )
        },
        row("Mail Recipient", MAIL_ICONS, SendTo::Mail),
    ];
    if let Some(docs) = documents {
        rows.push(row(
            "Documents",
            &["folder-documents"],
            SendTo::Folder(docs),
        ));
    }
    for d in drives {
        let label = d
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| d.display().to_string());
        rows.push(row(
            &label,
            &["drive-removable-media"],
            SendTo::Folder(d.clone()),
        ));
    }
    rows
}

/// The submenu's own folders as a read off the host's loop found them, since the desktop folder
/// can sit on a mount that never answers.
#[derive(Debug, Default)]
pub struct Dirs {
    /// None unless it is a folder.
    desktop: Option<PathBuf>,
    documents: Option<PathBuf>,
}

impl Dirs {
    /// Stats `desktop`, which waits for as long as its mount does not answer.
    pub fn read(desktop: Option<PathBuf>, documents: Option<PathBuf>) -> Dirs {
        Dirs {
            desktop: desktop.filter(|d| d.is_dir()),
            documents,
        }
    }

    /// The desktop folder, a shortcut's destination.
    pub fn desktop(&self) -> Option<&Path> {
        self.desktop.as_deref()
    }
}

/// The drives the submenu lists, as the last scan found them. The host lists the mount points
/// ([`places::MountedDrives::listed`]) off its loop, then stats each drive top
/// ([`places::usable_drive`]) on a thread of its own, since a drive can be a mount that never
/// answers: one that hangs keeps only its own stat.
#[derive(Debug)]
pub struct Drives {
    found: Vec<PathBuf>,
    /// None while a scan has it.
    scanner: Option<places::MountedDrives>,
    /// The mount table changed during a scan: scan again when it lands.
    again: bool,
    /// The mount points the last scan listed, in order.
    listed: Vec<PathBuf>,
    /// Each listed drive's last [`places::usable_drive`] answer.
    usable: HashMap<PathBuf, bool>,
    /// The drives whose stat is out. A drive that never answers keeps its stat, and no second
    /// one starts.
    stats: HashSet<PathBuf>,
}

impl Drives {
    pub fn new(scanner: places::MountedDrives) -> Drives {
        Drives {
            found: Vec::new(),
            scanner: Some(scanner),
            again: false,
            listed: Vec::new(),
            usable: HashMap::new(),
            stats: HashSet::new(),
        }
    }

    /// The listed drives whose last stat found them usable, in mount order.
    pub fn found(&self) -> &[PathBuf] {
        &self.found
    }

    /// The scanner for a scan, or None while one runs, which then scans again when it lands.
    pub fn start(&mut self) -> Option<places::MountedDrives> {
        let scanner = self.scanner.take();
        self.again = scanner.is_none();
        scanner
    }

    /// Takes a scan's list: whether another scan was asked for meanwhile, and the drives to stat
    /// (those listed with no stat out, now counted as out).
    pub fn land(
        &mut self,
        scanner: places::MountedDrives,
        listed: Vec<PathBuf>,
    ) -> (bool, Vec<PathBuf>) {
        self.scanner = Some(scanner);
        self.usable.retain(|t, _| listed.contains(t));
        let stat = (listed.iter())
            .filter(|t| self.stats.insert(t.to_path_buf()))
            .cloned()
            .collect();
        self.listed = listed;
        self.refind();
        (std::mem::take(&mut self.again), stat)
    }

    /// The listed drives to stat again (those with no stat out, now counted as out), so a drive
    /// that stops answering shows as such.
    pub fn restat(&mut self) -> Vec<PathBuf> {
        (self.listed.iter())
            .filter(|t| self.stats.insert(t.to_path_buf()))
            .cloned()
            .collect()
    }

    /// For a send to `dir`: None when it is no listed drive (send at once), Some(true) when a stat
    /// of it starts (send once it answers), Some(false) when its stat is out (send nothing).
    pub fn send_stat(&mut self, dir: &Path) -> Option<bool> {
        self.listed
            .iter()
            .any(|t| t == dir)
            .then(|| self.stats.insert(dir.to_path_buf()))
    }

    /// The Send To rows for `dirs` and the found drives, one whose stat is out greyed, Mail
    /// Recipient greyed for a selection holding a `folder`, and Compressed (zipped) Folder greyed
    /// without `bsdtar`.
    pub fn send_to_rows(&self, dirs: &Dirs, folder: bool, bsdtar: bool) -> Vec<SendToRow> {
        let mut rows = self::rows(dirs.desktop.is_some(), dirs.documents.clone(), &self.found);
        for r in &mut rows {
            match &r.dest {
                SendTo::Folder(d) => r.enabled &= !self.stats.contains(d),
                SendTo::Mail => r.enabled &= !folder,
                SendTo::Zip => r.enabled &= bsdtar,
                _ => {}
            }
        }
        rows
    }

    /// Takes drive `top`'s stat: whether it changed `found`.
    pub fn land_stat(&mut self, top: PathBuf, usable: bool) -> bool {
        self.stats.remove(&top);
        if !self.listed.contains(&top) {
            return false;
        }
        self.usable.insert(top, usable);
        let before = std::mem::take(&mut self.found);
        self.refind();
        self.found != before
    }

    fn refind(&mut self) {
        self.found = (self.listed.iter())
            .filter(|t| self.usable.get(*t) == Some(&true))
            .cloned()
            .collect();
    }
}

/// The phones [`follow_phones`] last heard of; none in a process that never called it.
static PHONES: Mutex<Vec<Device>> = Mutex::new(Vec::new());
static FOLLOWING: Once = Once::new();

/// Keeps the phone rows up to date with kdeconnectd from now on, on a thread of its own.
pub fn follow_phones() {
    FOLLOWING.call_once(|| kdeconnect::follow(|d| *lock(&PHONES) = d.unwrap_or_default()));
}

/// A row per reachable device that takes files, after the drives.
pub fn phone_rows() -> Vec<SendToRow> {
    rows_for_phones(&lock(&PHONES))
}

fn rows_for_phones(devices: &[Device]) -> Vec<SendToRow> {
    (devices.iter())
        .filter(|d| d.share)
        .map(|d| SendToRow {
            label: d.name.clone(),
            icons: &["phone"],
            dest: SendTo::Phone(d.id.clone()),
            enabled: true,
        })
        .collect()
}

/// The balloon for `urls` (file URIs) handed to KDE Connect for the device called `name`, `taken`
/// or not: its title and body. KDE Connect never says when they arrived.
pub fn phone_balloon(name: &str, urls: &[String], taken: bool) -> (String, String) {
    let title = match taken {
        true => tr!("send-phone-title", name = name),
        false => tr!("send-phone-failed-title", name = name),
    };
    let first = urls.first().map_or("", String::as_str);
    let file = crate::dropdata::file_uri_path(first)
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| first.to_string());
    let body = tr!("send-phone-files", count = urls.len(), file = file);
    (title, body)
}

/// Hands `paths` to KDE Connect for phone `id`, on a thread of its own, and says so in a balloon
/// ([`phone_balloon`]).
pub fn send_to_phone(id: String, paths: &[PathBuf]) {
    let name = (lock(&PHONES).iter())
        .find(|d| d.id == id)
        .map_or_else(|| id.clone(), |d| d.name.clone());
    let urls: Vec<String> = paths
        .iter()
        .map(|p| crate::thumbnails::file_uri(p))
        .collect();
    let sent = std::thread::Builder::new()
        .name("reprise-send-phone".into())
        .spawn(move || {
            let result = reprisebus::session()
                .and_then(|conn| reprisebus::wait(kdeconnect::share(&conn, &id, &urls)));
            if let Err(e) = &result {
                log::warn!("send to phone {id}: {e}");
            }
            let (title, body) = phone_balloon(&name, &urls, result.is_ok());
            if let Err(e) =
                reprisebus::notify::notify(&tr!("send-phone-app"), "phone", &title, &body)
            {
                log::warn!("send to phone {id}: balloon: {e}");
            }
        });
    if let Err(e) = sent {
        log::warn!("send to phone: {e}");
    }
}

/// The program Mail Recipient runs, from xdg-utils. It attaches files only, so a folder greys the
/// row.
pub const MAIL_PROGRAM: &str = "xdg-email";

/// The type whose default program writes mail.
pub const MAILTO: &str = "x-scheme-handler/mailto";

/// What Mail Recipient does with the files picked; the host words every case but `Spawn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mail {
    /// Run this command line: [`MAIL_PROGRAM`] attaching the files.
    Spawn(Vec<OsString>),
    /// [`MAIL_PROGRAM`] is not on `PATH`.
    NoXdgEmail,
    /// No program is the default for [`MAILTO`].
    NoMailProgram,
    /// The default for [`MAILTO`] is the web browser named, which drops attachments.
    WebBrowser(String),
}

/// Whether `app`, a default for [`MAILTO`], takes files attached: a web browser hands the mail to
/// web mail, which cannot read a local path.
pub fn attaches_files(app: &AppEntry) -> bool {
    !app.categories.iter().any(|c| c == "WebBrowser")
}

/// Mail Recipient for `paths` with `handler`, the default program for [`MAILTO`]: None while the
/// host has not read the defaults or the installed programs, when xdg-email runs and picks one.
pub fn mail(handler: Option<Option<&AppEntry>>, paths: &[PathBuf]) -> Mail {
    mail_if(
        crate::autostart::find_program(MAIL_PROGRAM).is_some(),
        handler,
        paths,
    )
}

fn mail_if(installed: bool, handler: Option<Option<&AppEntry>>, paths: &[PathBuf]) -> Mail {
    match handler {
        Some(None) => return Mail::NoMailProgram,
        Some(Some(app)) if !attaches_files(app) => return Mail::WebBrowser(app.name.clone()),
        _ if !installed => return Mail::NoXdgEmail,
        _ => {}
    }
    let mut argv = vec![OsString::from(MAIL_PROGRAM)];
    for p in paths {
        argv.push("--attach".into());
        argv.push(p.into());
    }
    Mail::Spawn(argv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_come_in_order_and_grey_a_missing_desktop() {
        let rows = rows(
            true,
            Some(PathBuf::from("/home/u/Documents")),
            &[PathBuf::from("/run/media/u/USB")],
        );
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Compressed (zipped) Folder",
                "Desktop (create shortcut)",
                "Mail Recipient",
                "Documents",
                "USB",
            ]
        );
        assert!(rows.iter().all(|r| r.enabled), "every row is live");
        assert_eq!(rows[1].dest, SendTo::DesktopShortcut);
        assert_eq!(rows[4].dest, SendTo::Folder("/run/media/u/USB".into()));
        assert_eq!(rows[4].icons, ["drive-removable-media"]);

        let bare = super::rows(false, None, &[]);
        assert_eq!(bare.len(), 3);
        assert!(!bare[1].enabled);
    }

    #[test]
    fn a_phone_that_takes_files_gets_a_row_named_after_it() {
        let phone = |id: &str, name: &str, share: bool| Device {
            id: id.into(),
            name: name.into(),
            share,
            ..Device::default()
        };
        let rows = rows_for_phones(&[phone("p1", "Pixel", true), phone("w1", "Watch", false)]);
        assert_eq!(
            rows,
            [SendToRow {
                label: "Pixel".into(),
                icons: &["phone"],
                dest: SendTo::Phone("p1".into()),
                enabled: true,
            }],
            "a device without the share plugin takes no files"
        );
        assert!(phone_rows().is_empty(), "nothing followed, no phones");
    }

    fn handler(name: &str, categories: &str) -> AppEntry {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={name} %u\n\
             Categories={categories}\nMimeType={MAILTO};\n"
        );
        let id = crate::apps::DesktopId::from_file_name("h.desktop").unwrap();
        crate::apps::parse_desktop(&text, &id).unwrap()
    }

    #[test]
    fn the_balloon_names_a_lone_file_and_counts_several() {
        let one = ["file:///home/u/My%20cat.jpg".to_string()];
        let said = |urls: &[String], taken| {
            let (title, body) = phone_balloon("Pixel", urls, taken);
            format!("{title}|{body}")
        };
        assert_eq!(said(&one, true), "Sending to Pixel|My cat.jpg");
        assert_eq!(said(&one, false), "Could not send to Pixel|My cat.jpg");
        let three = [one[0].clone(), one[0].clone(), one[0].clone()];
        assert_eq!(said(&three, true), "Sending to Pixel|3 files");
    }

    #[test]
    fn mail_attaches_every_path() {
        let paths = ["/a b".into(), "/c".into()];
        let thunderbird = handler("Thunderbird", "Network;Email;");
        let Mail::Spawn(argv) = mail_if(true, Some(Some(&thunderbird)), &paths) else {
            panic!("a mail program attaches the files");
        };
        assert_eq!(argv, ["xdg-email", "--attach", "/a b", "--attach", "/c"]);
        assert_eq!(
            mail_if(true, None, &paths),
            Mail::Spawn(argv),
            "a default not read yet leaves the pick to xdg-email"
        );
        assert_eq!(
            mail_if(false, Some(Some(&thunderbird)), &paths),
            Mail::NoXdgEmail,
            "no xdg-email, no command"
        );
        assert_eq!(mail_if(false, None, &paths), Mail::NoXdgEmail);
    }

    #[test]
    fn mail_with_a_browser_or_no_mail_program_runs_nothing() {
        let paths = ["/a".into()];
        let firefox = handler("Firefox", "Network;WebBrowser;");
        assert_eq!(
            mail_if(true, Some(Some(&firefox)), &paths),
            Mail::WebBrowser("Firefox".into())
        );
        assert_eq!(mail_if(true, Some(None), &paths), Mail::NoMailProgram);
        assert!(!attaches_files(&firefox));
        assert!(attaches_files(&handler("Mutt", "Network;Email;")));
    }

    #[test]
    fn compressed_folder_greys_without_bsdtar() {
        let drives = Drives::new(places::MountedDrives::new());
        let zip = |bsdtar| {
            let rows = drives.send_to_rows(&Dirs::default(), false, bsdtar);
            rows.iter().find(|r| r.dest == SendTo::Zip).unwrap().enabled
        };
        assert!(zip(true), "bsdtar installed");
        assert!(!zip(false), "bsdtar missing");
    }

    #[test]
    fn a_selection_holding_a_folder_greys_mail_recipient() {
        let drives = Drives::new(places::MountedDrives::new());
        let mail = |folder| {
            let rows = drives.send_to_rows(&Dirs::default(), folder, true);
            rows.iter()
                .find(|r| r.dest == SendTo::Mail)
                .unwrap()
                .enabled
        };
        assert!(mail(false), "files alone send");
        assert!(!mail(true), "a folder greys the row");
    }

    #[test]
    fn one_drive_scan_runs_at_a_time_and_a_mount_change_during_it_scans_again() {
        let t = std::env::temp_dir().join(format!("reprise-drives-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (root, table) = (t.join("media"), t.join("mounts"));
        std::fs::create_dir_all(root.join("STICK")).unwrap();
        let line = format!("/dev/sdb1 {} vfat rw 0 0\n", root.join("STICK").display());
        std::fs::write(&table, line).unwrap();
        let mut drives = Drives::new(places::MountedDrives::at(table, vec![root.clone()]));
        let mut scanner = drives.start().unwrap();
        assert!(drives.start().is_none(), "a scan is under way");
        let listed = scanner.listed().to_vec();
        let (again, stat) = drives.land(scanner, listed);
        assert!(again, "the table changed during the scan");
        assert_eq!(stat, [root.join("STICK")]);
        assert!(
            drives.found().is_empty(),
            "nothing listed before its stat lands"
        );
        drives.land_stat(root.join("STICK"), true);
        assert_eq!(drives.found(), [root.join("STICK")]);
        let scanner = drives.start().unwrap();
        assert_eq!(drives.land(scanner, Vec::new()), (false, Vec::new()));
        assert_eq!(drives.found(), Vec::<PathBuf>::new());
        let _ = std::fs::remove_dir_all(&t);
    }

    fn drives_listing(tops: &[PathBuf]) -> Drives {
        let mut drives = Drives::new(places::MountedDrives::at("/nonexistent".into(), Vec::new()));
        let scanner = drives.start().unwrap();
        drives.land(scanner, tops.to_vec());
        drives
    }

    #[test]
    fn a_drive_stat_landing_says_whether_the_found_drives_changed() {
        let (card, stick) = (PathBuf::from("/media/CARD"), PathBuf::from("/media/STICK"));
        let mut drives = drives_listing(&[card.clone(), stick.clone()]);
        assert!(drives.land_stat(card.clone(), true), "CARD answered");
        assert!(
            !drives.land_stat(stick.clone(), false),
            "STICK is not usable"
        );
        let scanner = drives.start().unwrap();
        let (_, stat) = drives.land(scanner, vec![card.clone(), stick.clone()]);
        assert_eq!(stat, [card.clone(), stick.clone()]);
        assert!(!drives.land_stat(card.clone(), true), "the same answer");
        assert!(drives.land_stat(stick.clone(), true), "STICK became usable");
        assert!(
            !drives.land_stat("/media/GONE".into(), true),
            "a drive not listed"
        );
    }

    #[test]
    fn a_found_drive_whose_new_stat_is_out_greys_its_send_to_row() {
        let (card, dead) = (PathBuf::from("/media/CARD"), PathBuf::from("/media/DEAD"));
        let mut drives = drives_listing(&[card.clone(), dead.clone()]);
        drives.land_stat(card.clone(), true);
        drives.land_stat(dead.clone(), true);
        let enabled = |d: &Drives, top: &PathBuf| {
            let rows = d.send_to_rows(&Dirs::default(), false, true);
            let dest = SendTo::Folder(top.clone());
            let row = rows.iter().find(|r| r.dest == dest);
            row.map(|r| r.enabled)
        };
        assert_eq!(enabled(&drives, &dead), Some(true));

        assert_eq!(drives.restat(), [card.clone(), dead.clone()]);
        assert_eq!(drives.restat(), Vec::<PathBuf>::new(), "no second stat");
        drives.land_stat(card.clone(), true);
        assert_eq!(enabled(&drives, &card), Some(true));
        assert_eq!(enabled(&drives, &dead), Some(false), "DEAD's stat is out");
        drives.land_stat(dead.clone(), true);
        assert_eq!(enabled(&drives, &dead), Some(true), "DEAD answered");
    }

    #[test]
    fn send_to_rows_take_the_desktop_folder_as_the_desktop_read_found_it() {
        let drives = drives_listing(&[]);
        let desktop = |dirs: &Dirs| drives.send_to_rows(dirs, false, true)[1].enabled;
        assert!(!desktop(&Dirs::default()), "before the first read");
        let dir = std::env::temp_dir();
        assert!(desktop(&Dirs::read(Some(dir.clone()), None)));
        let gone = dir.join(format!("reprise-no-desktop-{}", std::process::id()));
        assert!(!desktop(&Dirs::read(Some(gone), None)));
    }

    #[test]
    fn a_send_to_a_drive_waits_on_a_fresh_stat_and_one_whose_stat_is_out_sends_nothing() {
        let dead = PathBuf::from("/media/DEAD");
        let mut drives = drives_listing(std::slice::from_ref(&dead));
        drives.land_stat(dead.clone(), true);
        assert_eq!(drives.send_stat(Path::new("/home/u/Documents")), None);
        assert_eq!(drives.send_stat(&dead), Some(true), "a fresh stat starts");
        assert_eq!(drives.send_stat(&dead), Some(false), "its stat is out");
        assert_eq!(
            drives.restat(),
            Vec::<PathBuf>::new(),
            "the send's stat counts"
        );
    }

    #[test]
    fn a_drive_whose_stat_never_lands_keeps_no_drive_mounted_later_off_the_list() {
        let (dead, card) = (PathBuf::from("/media/DEAD"), PathBuf::from("/media/CARD"));
        let mut drives = Drives::new(places::MountedDrives::at("/nonexistent".into(), Vec::new()));
        let scanner = drives.start().unwrap();
        let (_, stat) = drives.land(scanner, vec![dead.clone()]);
        assert_eq!(stat, std::slice::from_ref(&dead));

        let scanner = drives.start().unwrap();
        let (_, stat) = drives.land(scanner, vec![card.clone(), dead.clone()]);
        assert_eq!(
            stat,
            std::slice::from_ref(&card),
            "DEAD's stat is still out: no second one"
        );
        drives.land_stat(card.clone(), true);
        assert_eq!(drives.found(), std::slice::from_ref(&card));

        drives.land_stat(dead.clone(), true);
        assert_eq!(drives.found(), [card.clone(), dead.clone()], "mount order");
        let scanner = drives.start().unwrap();
        let (_, stat) = drives.land(scanner, vec![card.clone()]);
        assert_eq!(stat, std::slice::from_ref(&card));
        assert_eq!(
            drives.found(),
            std::slice::from_ref(&card),
            "DEAD unmounted"
        );
        drives.land_stat(dead, true);
        assert_eq!(
            drives.found(),
            [card],
            "a stat landing after its unmount lists nothing"
        );
    }
}
