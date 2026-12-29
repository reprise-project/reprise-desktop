//! The context menu of a file or folder, shared by the desktop's icons and Explorer's items: the
//! host says what the item is ([`Facts`]) and turns each row's [`Verb`] into its own command.

use reprisekit::controls::menu::MenuItem;
use reprisekit::elide::menu_name;
use reprisekit::tr;

use crate::extract::ExtractAt;
use crate::program::{Program, ScriptOpen};
use reprisekit::controls::copyprogress::Rekey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// Runs as this default when opened.
    Script(ScriptOpen),
    /// A trusted program launcher.
    Launcher,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Open,
    /// Run or Run in terminal on a script, standing in for Open.
    Run(ScriptOpen),
    Mount,
    /// The songs or videos in their player, started once.
    Play,
    /// As [`Verb::Play`], added to what the player holds.
    Enqueue,
    OpenInNewTab,
    OpenInNewWindow,
    Explore,
    OpenTerminal,
    /// Pin to Places (true) or Unpin from Places.
    Pin(bool),
    DiskUsage,
    /// Greyed: no sheet behind it.
    Sharing,
    /// Greyed: another user's program cannot reach the display of this session.
    RunAs,
    Print,
    Edit,
    /// Rotate Clockwise (true) or Counterclockwise.
    Rotate(bool),
    SortPhotos,
    /// Set as Desktop Background.
    Background,
    OpenWith,
    Extract(ExtractAt),
    ZipPassword(Rekey),
    AllowLaunching,
    /// A launcher's own text in Notepad.
    EditText,
    /// Add to Start Menu (true) or Remove from Start Menu.
    StartMenu(bool),
    Compress,
    SendTo,
    Eject,
    Cut,
    Copy,
    /// Into a folder or zip, or the clipboard's files opened in a launcher's program.
    Paste,
    CopyAsPath,
    CreateShortcut,
    Delete,
    Rename,
    Properties,
}

/// What the host knows of the item, or the selection the menu acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub kind: Kind,
    /// The item is one of a multi-selection.
    pub in_set: bool,
    /// The folder holding it takes writes.
    pub writable: bool,
    /// The host opens a folder in a new tab or window beside its own.
    pub tabs: bool,
    /// A folder offers Open in Terminal.
    pub terminal: bool,
    /// The folder has files to count: not a server, nor a drive or phone before it is mounted.
    pub disk_usage: bool,
    /// For a lone folder, whether it is pinned to the places bar.
    pub pinned: Option<bool>,
    /// A lone disk image: Mount is the default, Open opens it in its program.
    pub disk_image: bool,
    /// Every item aimed at is a song, or every one a video.
    pub play: bool,
    /// Their player adds files to its playlist.
    pub enqueue: bool,
    /// The file's type prints ([`crate::props::prints`]) and CUPS is installed.
    pub print: bool,
    /// The file has an editor ([`crate::props::editor`]).
    pub edit: bool,
    /// Pictures with a JPEG among them ([`crate::turn`]).
    pub rotate: bool,
    /// Photos, or a folder of them, that sort into folders by date taken.
    pub sort_photos: bool,
    /// A lone picture the desktop shows ([`crate::pictures::is_picture`]).
    pub background: bool,
    /// When every item aimed at is an archive, the folder Extract to names.
    pub extract: Option<String>,
    /// A lone zip that takes files, and whether it has a password.
    pub zip_password: Option<bool>,
    /// A [`Kind::File`] that is an untrusted launcher ([`crate::apps::Launchable::Asks`]).
    pub allow_launching: bool,
    /// A lone AppImage, and whether it is in the Start menu.
    pub start_menu: Option<bool>,
    /// The zip Compress to makes; `None` leaves the row out.
    pub compress: Option<String>,
    /// `bsdtar` is not installed: Compress to greys.
    pub no_bsdtar: bool,
    /// A program that extracts what is aimed at is missing ([`crate::extract::can_extract`]).
    pub cannot_extract: bool,
    /// Send To has destinations.
    pub send_to: bool,
    /// A drive (false) or network share (true) under the item: Eject or Disconnect.
    pub eject: Option<bool>,
    /// The item takes the clipboard, and whether that holds what the item takes.
    pub paste: Option<bool>,
    /// Every item aimed at stands at a local path.
    pub copy_as_path: bool,
    /// Every item aimed at is a file or folder on disk, which Copy takes.
    pub copy: bool,
    /// Rename lives on a read-only item that relabels (a drive).
    pub relabel: bool,
    /// Properties has a sheet for what is aimed at.
    pub properties: bool,
}

impl Facts {
    /// A plain item of `kind` in a writable folder, every optional row off.
    pub fn new(kind: Kind) -> Facts {
        Facts {
            kind,
            in_set: false,
            writable: true,
            tabs: false,
            terminal: true,
            disk_usage: true,
            pinned: None,
            disk_image: false,
            play: false,
            enqueue: false,
            print: false,
            edit: false,
            rotate: false,
            sort_photos: false,
            background: false,
            extract: None,
            zip_password: None,
            allow_launching: false,
            start_menu: None,
            compress: None,
            no_bsdtar: false,
            cannot_extract: false,
            send_to: true,
            eject: None,
            paste: None,
            copy_as_path: true,
            copy: true,
            relabel: false,
            properties: true,
        }
    }
}

impl Default for Facts {
    fn default() -> Facts {
        Facts::new(Kind::File)
    }
}

/// The menu's rows in order, each with its verb; a separator has none.
pub fn rows(f: &Facts) -> Vec<(MenuItem, Option<Verb>)> {
    let row = |label: String, verb: Verb| (MenuItem::item(&label), Some(verb));
    let live =
        |label: String, on: bool, verb: Verb| (MenuItem::item(&label).enabled(on), Some(verb));
    let sep = || (MenuItem::Separator, None);
    let folder = f.kind == Kind::Folder;
    let mut m = Vec::new();
    match f.kind {
        Kind::Script(open) => {
            for (o, default) in
                crate::program::run_rows(Program::Script, open).into_iter().flatten()
            {
                let (item, verb) = row(o.label(), Verb::Run(o));
                m.push((item.bold(default), verb));
            }
        }
        Kind::File if f.disk_image => {
            let (item, verb) = row(tr!("item-menu-mount"), Verb::Mount);
            m.push((item.bold(true), verb));
            m.push(row(tr!("item-menu-open"), Verb::Open));
        }
        _ => {
            let (item, verb) = row(tr!("item-menu-open"), Verb::Open);
            m.push((item.bold(true), verb));
        }
    }
    if folder {
        if f.tabs {
            m.push(row(tr!("item-menu-open-in-new-tab"), Verb::OpenInNewTab));
            m.push(row(tr!("item-menu-open-in-new-window"), Verb::OpenInNewWindow));
        }
        m.push(row(tr!("item-menu-explore"), Verb::Explore));
        if f.play {
            m.push(row(tr!("item-menu-play-songs"), Verb::Play));
        }
        if f.enqueue {
            m.push(row(tr!("item-menu-add-songs-to-playlist"), Verb::Enqueue));
        }
        if f.terminal {
            m.push(row(open_in_terminal(), Verb::OpenTerminal));
        }
        if let Some(pinned) = f.pinned {
            m.push(row(pin_label(!pinned), Verb::Pin(!pinned)));
        }
        m.push(live(disk_usage_label(), f.disk_usage, Verb::DiskUsage));
        if f.sort_photos {
            m.push(live(sort_photos_label(), f.writable, Verb::SortPhotos));
        }
        if !f.in_set {
            m.push(sep());
            m.push(live(tr!("item-menu-sharing-and-security"), false, Verb::Sharing));
        }
    } else {
        if f.kind == Kind::Launcher {
            m.push(live(tr!("item-menu-run-as"), false, Verb::RunAs));
        }
        let script = matches!(f.kind, Kind::Script(_));
        if f.play && !script {
            m.push(row(tr!("item-menu-play"), Verb::Play));
        }
        if f.enqueue && !script {
            m.push(row(tr!("item-menu-add-to-playlist"), Verb::Enqueue));
        }
        if f.print && !script {
            m.push(row(tr!("item-menu-print"), Verb::Print));
        }
        if f.edit && !script {
            m.push(row(tr!("item-menu-edit"), Verb::Edit));
        }
        if f.kind == Kind::Launcher {
            m.push(row(tr!("item-menu-edit-text"), Verb::EditText));
        }
        if f.rotate {
            for (label, cw) in
                [(tr!("item-menu-rotate-cw"), true), (tr!("item-menu-rotate-ccw"), false)]
            {
                m.push(live(label, f.writable, Verb::Rotate(cw)));
            }
        }
        if f.sort_photos {
            m.push(live(sort_photos_label(), f.writable, Verb::SortPhotos));
        }
        if f.background {
            m.push(row(tr!("item-menu-set-as-background"), Verb::Background));
        }
        if f.kind != Kind::Launcher {
            let (item, verb) = row(tr!("item-menu-open-with"), Verb::OpenWith);
            m.push((item.submenu(true), verb));
        }
        match f.start_menu {
            Some(false) => m.push(row(tr!("item-menu-add-to-start"), Verb::StartMenu(true))),
            Some(true) => m.push(row(tr!("item-menu-remove-from-start"), Verb::StartMenu(false))),
            None => {}
        }
        if let Some(to) = &f.extract {
            let to = tr!("item-menu-extract-to", folder = menu_name(to));
            let on = !f.cannot_extract;
            m.push(live(tr!("item-menu-extract-all"), on, Verb::Extract(ExtractAt::All)));
            m.push(live(tr!("item-menu-extract-here"), on, Verb::Extract(ExtractAt::Here)));
            m.push(live(to, on, Verb::Extract(ExtractAt::Folder)));
        }
        match f.zip_password {
            Some(false) => {
                m.push(row(tr!("item-menu-add-password"), Verb::ZipPassword(Rekey::Add)))
            }
            Some(true) => {
                m.push(row(tr!("item-menu-remove-password"), Verb::ZipPassword(Rekey::Remove)));
                m.push(row(tr!("item-menu-change-password"), Verb::ZipPassword(Rekey::Change)));
            }
            None => {}
        }
        if f.allow_launching && f.kind == Kind::File {
            m.push(live(tr!("ask-allow-launching"), !f.in_set, Verb::AllowLaunching));
        }
    }
    m.push(sep());
    if let Some(zip) = &f.compress {
        let label = tr!("item-menu-compress-to", archive = menu_name(zip));
        m.push(live(label, !f.no_bsdtar, Verb::Compress));
    }
    let (item, verb) = live(tr!("item-menu-send-to"), f.send_to && f.writable, Verb::SendTo);
    m.push((item.submenu(true), verb));
    if let Some(share) = f.eject {
        m.push(sep());
        m.push(row(eject_label(share), Verb::Eject));
    }
    m.push(sep());
    m.push(live(tr!("item-menu-cut"), f.writable, Verb::Cut));
    m.push(live(tr!("item-menu-copy"), f.copy, Verb::Copy));
    if let Some(on) = f.paste {
        m.push(live(tr!("item-menu-paste"), on, Verb::Paste));
    }
    m.push(live(tr!("item-menu-copy-as-path"), f.copy_as_path, Verb::CopyAsPath));
    m.push(sep());
    m.push(live(tr!("item-menu-create-shortcut"), f.writable, Verb::CreateShortcut));
    m.push(live(tr!("item-menu-delete"), f.writable, Verb::Delete));
    m.push(live(tr!("item-menu-rename"), f.writable || f.relabel, Verb::Rename));
    m.push(sep());
    m.push(live(tr!("item-menu-properties"), f.properties, Verb::Properties));
    m
}

pub fn open_in_terminal() -> String {
    tr!("item-menu-open-in-terminal")
}

pub fn pin_label(pin: bool) -> String {
    match pin {
        true => tr!("item-menu-pin-to-places"),
        false => tr!("item-menu-unpin-from-places"),
    }
}

pub fn disk_usage_label() -> String {
    tr!("item-menu-disk-usage")
}

pub fn sort_photos_label() -> String {
    tr!("item-menu-sort-photos")
}

pub fn eject_label(share: bool) -> String {
    match share {
        true => tr!("item-menu-disconnect"),
        false => tr!("item-menu-eject"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default row starred, greyed rows in brackets.
    fn shown(f: &Facts) -> String {
        let row = |(item, _): (MenuItem, _)| match item {
            MenuItem::Entry { label, bold: true, .. } => format!("*{label}"),
            MenuItem::Entry { label, enabled: false, .. } => format!("({label})"),
            MenuItem::Entry { label, .. } => label,
            MenuItem::Separator | MenuItem::Heading(_) => "|".into(),
        };
        rows(f).into_iter().map(row).collect::<Vec<_>>().join(", ").replace(", |, ", " | ")
    }

    #[test]
    fn each_kind_of_item_has_its_rows_in_their_order() {
        const PLAIN: &str = "Send To | Cut, Copy, Copy as Path";
        const PASTE: &str = "Send To | Cut, Copy, Paste, Copy as Path";
        const EXTRACT: &str = "*Open, Open With, Extract All..., Extract Here, Extract to R&D/";
        let file = || Facts::new(Kind::File);
        let zip = || Facts { extract: Some("R&D/".into()), ..file() };
        let folder = || Facts { tabs: true, ..Facts::new(Kind::Folder) };
        let script = |open| Facts { print: true, edit: true, ..Facts::new(Kind::Script(open)) };
        for (f, top, rest) in [
            (
                Facts { print: true, edit: true, compress: Some("R&D.zip".into()), ..file() },
                "*Open, Print, Edit, Open With",
                "Compress to 'R&D.zip', Send To | Cut, Copy, Copy as Path",
            ),
            (
                Facts {
                    compress: Some(format!("{}.zip", "R&D ".repeat(25))),
                    extract: Some(format!("{}/", "a".repeat(100))),
                    ..file()
                },
                "*Open, Open With, Extract All..., Extract Here, \
                 Extract to aaaaaaaaaaaaaaaaaaaaaaa...aaaaaaaaaaaaa/",
                "Compress to 'R&D R&D R&D R&D R&D R&D...D R&D R&D .zip', \
                 Send To | Cut, Copy, Copy as Path",
            ),
            (
                Facts { edit: true, rotate: true, background: true, ..file() },
                "*Open, Edit, Rotate Clockwise, Rotate Counterclockwise, \
                 Set as Desktop Background, Open With",
                PLAIN,
            ),
            (
                Facts { start_menu: Some(false), ..file() },
                "*Open, Open With, Add to Start Menu",
                PLAIN,
            ),
            (
                Facts { start_menu: Some(true), ..file() },
                "*Open, Open With, Remove from Start Menu",
                PLAIN,
            ),
            (Facts { disk_image: true, ..file() }, "*Mount, Open, Open With", PLAIN),
            (script(ScriptOpen::Run), "*Run, Run in Terminal, Open With", PLAIN),
            (script(ScriptOpen::Terminal), "Run, *Run in Terminal, Open With", PLAIN),
            (
                Facts { cannot_extract: true, ..zip() },
                "*Open, Open With, (Extract All...), (Extract Here), (Extract to R&D/)",
                PLAIN,
            ),
            (
                Facts { compress: Some("a.zip".into()), no_bsdtar: true, ..zip() },
                EXTRACT,
                "(Compress to 'a.zip'), Send To | Cut, Copy, Copy as Path",
            ),
            (
                Facts { zip_password: Some(false), paste: Some(true), ..zip() },
                &format!("{EXTRACT}, Add a Password..."),
                PASTE,
            ),
            (
                Facts { zip_password: Some(true), paste: Some(true), ..zip() },
                &format!("{EXTRACT}, Remove Password..., Change Password..."),
                PASTE,
            ),
            (
                Facts { paste: Some(true), ..Facts::new(Kind::Launcher) },
                "*Open, (Run as...), Edit as Text",
                PASTE,
            ),
            (
                Facts { pinned: Some(false), paste: Some(true), ..folder() },
                "*Open, Open in New Tab, Open in New Window, Explore, Open in Terminal, \
                 Pin to Places, Disk Usage | (Sharing and Security...)",
                PASTE,
            ),
            (
                Facts { pinned: Some(true), eject: Some(false), paste: Some(false), ..folder() },
                "*Open, Open in New Tab, Open in New Window, Explore, Open in Terminal, \
                 Unpin from Places, Disk Usage | (Sharing and Security...)",
                "Send To | Eject | Cut, Copy, (Paste), Copy as Path",
            ),
            (
                Facts { in_set: true, eject: Some(true), copy_as_path: false, ..folder() },
                "*Open, Open in New Tab, Open in New Window, Explore, Open in Terminal, Disk Usage",
                "Send To | Disconnect | Cut, Copy, (Copy as Path)",
            ),
        ] {
            let want = format!("{top} | {rest} | Create Shortcut, Delete, Rename | Properties");
            assert_eq!(shown(&f), want);
        }
    }

    /// One per kind of file, each alone and in a set.
    fn every_item() -> Vec<Facts> {
        let file = |kind| Facts { compress: Some("a.zip".into()), ..Facts::new(kind) };
        let mut all = vec![
            Facts { print: true, edit: true, ..file(Kind::File) },
            Facts { print: true, edit: true, rotate: true, background: true, ..file(Kind::File) },
            Facts { play: true, enqueue: true, ..file(Kind::File) },
            Facts { disk_image: true, ..file(Kind::File) },
            Facts { allow_launching: true, ..file(Kind::File) },
            Facts { paste: Some(true), ..file(Kind::Launcher) },
            Facts { play: true, enqueue: true, ..file(Kind::Script(ScriptOpen::Run)) },
            Facts { play: true, enqueue: true, ..file(Kind::Script(ScriptOpen::Terminal)) },
        ];
        for password in [None, Some(false), Some(true)] {
            all.push(Facts {
                extract: Some("a".into()),
                zip_password: password,
                paste: Some(true),
                compress: None,
                ..Facts::new(Kind::File)
            });
        }
        for (pinned, eject) in [(Some(false), Some(false)), (Some(true), Some(true))] {
            all.push(Facts {
                tabs: true,
                pinned,
                eject,
                relabel: true,
                paste: Some(true),
                ..file(Kind::Folder)
            });
        }
        let sets: Vec<Facts> = (all.iter()).map(|f| Facts { in_set: true, ..f.clone() }).collect();
        all.extend(sets);
        all
    }

    #[test]
    fn no_two_rows_of_an_item_menu_share_an_access_key() {
        for f in every_item() {
            let mut keys = std::collections::BTreeMap::new();
            for (item, _) in rows(&f) {
                let (Some(key), MenuItem::Entry { label, .. }) = (item.access_key(), &item) else {
                    continue;
                };
                if let Some(other) = keys.insert(key, label.clone()) {
                    panic!("'{key}' on {other} and {label} in {f:?}");
                }
            }
        }
    }

    #[test]
    fn a_read_only_folder_greys_what_writes() {
        let f = Facts { writable: false, ..Facts::new(Kind::File) };
        for (item, verb) in rows(&f) {
            let greyed = matches!(item, MenuItem::Entry { enabled: false, .. });
            let writes = matches!(
                verb,
                Some(Verb::Cut | Verb::SendTo | Verb::CreateShortcut | Verb::Delete | Verb::Rename)
            );
            assert_eq!(greyed, writes, "{verb:?}");
        }
    }
}
