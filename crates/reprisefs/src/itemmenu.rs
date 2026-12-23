//! The context menu of a file or folder, one list of rows for the desktop's icons and Explorer's
//! items: the host says what the item is ([`Facts`]) and turns each row's [`Verb`] into its own
//! command. A row a host cannot offer is left out through its fact (Open in New Tab without
//! tabs, Eject off a drive).

use reprisekit::controls::menu::MenuItem;
use reprisekit::text::escape_mnemonic;
use reprisekit::tr;

use crate::extract::ExtractAt;
use crate::program::{Program, ScriptOpen};
use crate::zipwrite::Rekey;

/// What the item under the menu is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// An executable script, which runs as this default when opened.
    Script(ScriptOpen),
    /// A trusted program launcher.
    Launcher,
}

/// What a row does; the host maps it to its command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Open,
    /// Run or Run in terminal on a script, standing in for Open.
    Run(ScriptOpen),
    Mount,
    /// The songs or videos in their player, started once.
    Play,
    /// Add to Playlist: the same, added to what the player holds.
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
    /// On a launcher only, greyed: a program runs in the session of the logged-in user, and
    /// another user's program cannot reach its display.
    RunAs,
    Print,
    Edit,
    /// Rotate Clockwise (true) or Counterclockwise.
    Rotate(bool),
    SortPhotos,
    /// Set as Desktop Background.
    Background,
    /// The Open With submenu.
    OpenWith,
    Extract(ExtractAt),
    ZipPassword(Rekey),
    AllowLaunching,
    /// A launcher's own text in Notepad.
    EditText,
    /// Add to Start Menu (true) or Remove from Start Menu.
    StartMenu(bool),
    Compress,
    /// The Send To submenu.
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
    /// The item is one of a multi-selection: no Sharing and Security....
    pub in_set: bool,
    /// The folder holding it takes writes: Cut, Send To, Create Shortcut and Delete live.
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
    /// Every item aimed at is a song, or every one a video. A script of such a name still gets
    /// no Play or Add to Playlist.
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
    /// A [`Kind::File`] that is an untrusted application launcher
    /// ([`crate::apps::Launchable::Asks`]); greyed in a multi-selection, as it asks of one file.
    pub allow_launching: bool,
    /// A lone AppImage, and whether it is in the Start menu.
    pub start_menu: Option<bool>,
    /// The zip Compress to makes; `None` leaves the row out.
    pub compress: Option<String>,
    /// `bsdtar` is not installed: Compress to greys.
    pub no_bsdtar: bool,
    /// A program that extracts what is aimed at is not installed
    /// ([`crate::extract::can_extract`]): the Extract rows grey.
    pub cannot_extract: bool,
    /// Send To has destinations.
    pub send_to: bool,
    /// A drive (false) or network share (true) under the item: Eject or Disconnect.
    pub eject: Option<bool>,
    /// The item takes the clipboard (a folder, zip or launcher), and whether it holds what the
    /// item takes.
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
            for (o, default) in crate::program::run_rows(Program::Script, open)
                .into_iter()
                .flatten()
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
            m.push(row(
                tr!("item-menu-open-in-new-window"),
                Verb::OpenInNewWindow,
            ));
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
            m.push(live(
                tr!("item-menu-sharing-and-security"),
                false,
                Verb::Sharing,
            ));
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
        if f.print {
            m.push(row(tr!("item-menu-print"), Verb::Print));
        }
        if f.edit {
            m.push(row(tr!("item-menu-edit"), Verb::Edit));
        }
        if f.kind == Kind::Launcher {
            m.push(row(tr!("item-menu-edit-text"), Verb::EditText));
        }
        if f.rotate {
            for (label, cw) in [
                (tr!("item-menu-rotate-cw"), true),
                (tr!("item-menu-rotate-ccw"), false),
            ] {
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
            Some(true) => m.push(row(
                tr!("item-menu-remove-from-start"),
                Verb::StartMenu(false),
            )),
            None => {}
        }
        if let Some(to) = &f.extract {
            let to = tr!("item-menu-extract-to", folder = escape_mnemonic(to));
            let on = !f.cannot_extract;
            m.push(live(
                tr!("item-menu-extract-all"),
                on,
                Verb::Extract(ExtractAt::All),
            ));
            m.push(live(
                tr!("item-menu-extract-here"),
                on,
                Verb::Extract(ExtractAt::Here),
            ));
            m.push(live(to, on, Verb::Extract(ExtractAt::Folder)));
        }
        match f.zip_password {
            Some(false) => m.push(row(
                tr!("item-menu-add-password"),
                Verb::ZipPassword(Rekey::Add),
            )),
            Some(true) => {
                m.push(row(
                    tr!("item-menu-remove-password"),
                    Verb::ZipPassword(Rekey::Remove),
                ));
                m.push(row(
                    tr!("item-menu-change-password"),
                    Verb::ZipPassword(Rekey::Change),
                ));
            }
            None => {}
        }
        if f.allow_launching && f.kind == Kind::File {
            m.push(live(
                tr!("item-menu-allow-launching"),
                !f.in_set,
                Verb::AllowLaunching,
            ));
        }
    }
    m.push(sep());
    if let Some(zip) = &f.compress {
        let label = tr!("item-menu-compress-to", archive = escape_mnemonic(zip));
        m.push(live(label, !f.no_bsdtar, Verb::Compress));
    }
    let (item, verb) = live(
        tr!("item-menu-send-to"),
        f.send_to && f.writable,
        Verb::SendTo,
    );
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
    m.push(live(
        tr!("item-menu-copy-as-path"),
        f.copy_as_path,
        Verb::CopyAsPath,
    ));
    m.push(sep());
    m.push(live(
        tr!("item-menu-create-shortcut"),
        f.writable,
        Verb::CreateShortcut,
    ));
    m.push(live(tr!("item-menu-delete"), f.writable, Verb::Delete));
    m.push(live(
        tr!("item-menu-rename"),
        f.writable || f.relabel,
        Verb::Rename,
    ));
    m.push(sep());
    m.push(live(
        tr!("item-menu-properties"),
        f.properties,
        Verb::Properties,
    ));
    m
}

/// Open in Terminal, as a host's other menus also word it.
pub fn open_in_terminal() -> String {
    tr!("item-menu-open-in-terminal")
}

/// Pin to Places, or Unpin from Places when not `pin`.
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

/// Eject, or Disconnect on a network `share`.
pub fn eject_label(share: bool) -> String {
    match share {
        true => tr!("item-menu-disconnect"),
        false => tr!("item-menu-eject"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(f: &Facts) -> Vec<String> {
        rows(f)
            .iter()
            .map(|(item, _)| match item {
                MenuItem::Entry { label, .. } => label.clone(),
                _ => "-".into(),
            })
            .collect()
    }

    #[test]
    fn an_appimage_is_added_to_the_start_menu_or_removed_from_it() {
        for (there, label) in [
            (false, "Add to Start Menu"),
            (true, "Remove from Start Menu"),
        ] {
            let f = Facts {
                start_menu: Some(there),
                ..Facts::new(Kind::File)
            };
            assert_eq!(labels(&f)[..3], ["Open", "Open With", label]);
        }
    }

    #[test]
    fn a_text_file_has_print_edit_compress_and_copy_as_path() {
        let f = Facts {
            print: true,
            edit: true,
            compress: Some("notes.zip".into()),
            ..Facts::new(Kind::File)
        };
        assert_eq!(
            labels(&f),
            [
                "Open",
                "Print",
                "Edit",
                "Open With",
                "-",
                "Compress to 'notes.zip'",
                "Send To",
                "-",
                "Cut",
                "Copy",
                "Copy as Path",
                "-",
                "Create Shortcut",
                "Delete",
                "Rename",
                "-",
                "Properties",
            ]
        );
    }

    #[test]
    fn compress_to_and_the_extract_rows_grey_without_their_programs() {
        let live = |no_bsdtar, cannot_extract| {
            let f = Facts {
                extract: Some("pack/".into()),
                compress: Some("pack.zip".into()),
                no_bsdtar,
                cannot_extract,
                ..Facts::new(Kind::File)
            };
            rows(&f)
                .into_iter()
                .filter_map(|(item, verb)| match (item, verb?) {
                    (MenuItem::Entry { enabled, .. }, Verb::Extract(_) | Verb::Compress) => {
                        Some(enabled)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(live(false, false), [true; 4]);
        assert_eq!(live(true, false), [true, true, true, false]);
        assert_eq!(live(false, true), [false, false, false, true]);
    }

    #[test]
    fn a_picture_has_rotate_and_set_as_desktop_background_after_edit() {
        let f = Facts {
            edit: true,
            rotate: true,
            background: true,
            ..Facts::new(Kind::File)
        };
        assert_eq!(
            labels(&f)[..6],
            [
                "Open",
                "Edit",
                "Rotate Clockwise",
                "Rotate Counterclockwise",
                "Set as Desktop Background",
                "Open With"
            ]
        );
    }

    #[test]
    fn only_a_launcher_has_the_greyed_run_as_and_no_open_with() {
        let launcher = rows(&Facts::new(Kind::Launcher));
        let run_as = launcher.iter().find(|(_, v)| *v == Some(Verb::RunAs));
        assert!(matches!(
            run_as,
            Some((MenuItem::Entry { enabled: false, .. }, _))
        ));
        assert!(!launcher.iter().any(|(_, v)| *v == Some(Verb::OpenWith)));
        assert!(launcher.iter().any(|(_, v)| *v == Some(Verb::EditText)));
        let file = rows(&Facts::new(Kind::File));
        assert!(!file.iter().any(|(_, v)| *v == Some(Verb::RunAs)));
        assert!(!file.iter().any(|(_, v)| *v == Some(Verb::EditText)));
    }

    #[test]
    fn a_folder_has_its_own_rows_and_sharing_only_alone() {
        let f = Facts {
            tabs: true,
            pinned: Some(false),
            paste: Some(true),
            ..Facts::new(Kind::Folder)
        };
        let verbs: Vec<Verb> = rows(&f).into_iter().filter_map(|(_, v)| v).collect();
        assert_eq!(
            verbs[..8],
            [
                Verb::Open,
                Verb::OpenInNewTab,
                Verb::OpenInNewWindow,
                Verb::Explore,
                Verb::OpenTerminal,
                Verb::Pin(true),
                Verb::DiskUsage,
                Verb::Sharing
            ]
        );
        assert!(verbs.contains(&Verb::Paste));
        let set = Facts { in_set: true, ..f };
        assert!(!rows(&set).iter().any(|(_, v)| *v == Some(Verb::Sharing)));
    }

    /// Every item a host builds the menu for, one per kind of file, each alone and in a set.
    fn every_item() -> Vec<Facts> {
        let file = |kind| Facts {
            compress: Some("a.zip".into()),
            ..Facts::new(kind)
        };
        let mut all = vec![
            Facts {
                print: true,
                edit: true,
                ..file(Kind::File)
            },
            Facts {
                print: true,
                edit: true,
                rotate: true,
                background: true,
                ..file(Kind::File)
            },
            Facts {
                play: true,
                enqueue: true,
                ..file(Kind::File)
            },
            Facts {
                disk_image: true,
                ..file(Kind::File)
            },
            Facts {
                allow_launching: true,
                ..file(Kind::File)
            },
            Facts {
                paste: Some(true),
                ..file(Kind::Launcher)
            },
            Facts {
                play: true,
                enqueue: true,
                ..file(Kind::Script(ScriptOpen::Run))
            },
            Facts {
                play: true,
                enqueue: true,
                ..file(Kind::Script(ScriptOpen::Terminal))
            },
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
        let sets: Vec<Facts> = (all.iter())
            .map(|f| Facts {
                in_set: true,
                ..f.clone()
            })
            .collect();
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
        let f = Facts {
            writable: false,
            ..Facts::new(Kind::File)
        };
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
