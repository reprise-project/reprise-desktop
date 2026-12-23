use std::path::{Path, PathBuf};

use reprisefs::apps;
use reprisefs::program::{Program, ScriptOpen};
use reprisekit::tr;

use crate::{
    compositor::State,
    desktop::{self, IconId, Target},
    startmenu::MenuItem,
    text::{escape_mnemonic, split_mnemonic},
};

use super::DesktopCommand;

pub(crate) fn entry(label: &str) -> MenuItem {
    let (label, mnemonic) = split_mnemonic(label);
    MenuItem::entry(label).mnemonic(mnemonic)
}

fn disabled_row(label: &str) -> MenuItem {
    entry(label).enabled(false)
}

/// A menu's rows, each with what it does, so a row and its command cannot drift.
type Rows = Vec<(MenuItem, Option<DesktopCommand>)>;

const SEP: (MenuItem, Option<DesktopCommand>) = (MenuItem::Separator, None);

/// Pin to Places, or Unpin from Places when `pinned`; no row for a folder that cannot be
/// pinned from here (`None`).
fn pin_row(pinned: Option<bool>) -> Option<(MenuItem, Option<DesktopCommand>)> {
    pinned.map(|p| {
        let label = reprisefs::itemmenu::pin_label(!p);
        (entry(&label), Some(DesktopCommand::Pin(!p)))
    })
}

fn split(rows: Rows) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    rows.into_iter().unzip()
}

/// What the clipboard holds for the desktop's Paste rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pastable {
    #[default]
    Nothing,
    /// A picture alone: Paste saves it as a file, Paste Shortcut has nothing to link.
    Picture,
    Files,
}

/// The empty-desktop menu, the Widgets submenu under Arrange Icons By, ending on Reprise Settings,
/// About Reprise and Properties. Paste and Paste Shortcut are greyed unless `paste` offers them
/// ([`Pastable`]). With `show_files` false, New and the Paste pair are greyed (what they make would
/// land in ~/Desktop, which is not shown). Under the Paste pair, Undo names `undo` (the entry the
/// history's head names, what it undoes, and whether it can run now), greyed while it cannot, the
/// files are off or there is nothing to undo. While a `slideshow` runs, "Next Desktop Background"
/// follows Refresh, ahead of Open in Terminal.
pub fn desktop_menu(
    paste: Pastable,
    show_files: bool,
    undo: Option<(reprisefs::undo::EntryId, reprisefs::undo::Label, bool)>,
    slideshow: bool,
) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    use DesktopCommand::*;
    let new = if show_files {
        (entry(&tr!("desk-menu-new")).submenu(true), Some(New))
    } else {
        (disabled_row(&tr!("desk-menu-new")).submenu(true), None)
    };
    let paste = |label: &str, cmd: DesktopCommand| {
        let live = match cmd {
            PasteShortcut => paste == Pastable::Files,
            _ => paste != Pastable::Nothing,
        };
        if live && show_files {
            (entry(label), Some(cmd))
        } else {
            (disabled_row(label), None)
        }
    };
    let mut rows = vec![
        (
            entry(&tr!("desk-menu-arrange-icons-by")).submenu(true),
            Some(ArrangeIcons),
        ),
        (
            entry(&tr!("desk-menu-widgets")).submenu(true),
            Some(Widgets),
        ),
        (entry(&tr!("desk-menu-refresh")), Some(Refresh)),
        (
            entry(&reprisefs::itemmenu::open_in_terminal()),
            Some(OpenTerminal),
        ),
        SEP,
        paste(&tr!("desk-menu-paste"), Paste),
        paste(&tr!("desk-menu-paste-shortcut"), PasteShortcut),
        undo_row(undo, show_files),
        SEP,
        new,
        SEP,
        (
            entry(&tr!("desk-menu-reprise-settings")),
            Some(RepriseSettings),
        ),
        (entry(&tr!("desk-menu-about-reprise")), Some(AboutReprise)),
        SEP,
        (entry(&tr!("desk-menu-properties")), Some(DesktopProperties)),
    ];
    if slideshow {
        rows.insert(
            3,
            (
                entry(&tr!("desk-menu-next-desktop-background")),
                Some(NextBackground),
            ),
        );
    }
    split(rows)
}

/// The desktop menu's Undo row: the entry `undo` names, live when it can run and the files show;
/// plain Undo, greyed, with nothing to undo.
fn undo_row(
    undo: Option<(reprisefs::undo::EntryId, reprisefs::undo::Label, bool)>,
    show_files: bool,
) -> (MenuItem, Option<DesktopCommand>) {
    let (label, command) = match undo {
        Some((id, kind, live)) => (
            tr!("desk-menu-undo-kind", kind = kind.key()),
            (live && show_files).then_some(DesktopCommand::Undo(id)),
        ),
        None => (tr!("desk-menu-undo"), None),
    };
    let row = entry(&label).shortcut(Some("Ctrl+Z".into()));
    (row.enabled(command.is_some()), command)
}

/// New's rows: Folder and Shortcut..., then Text Document with the `templates` under it, then
/// Compressed (zipped) Folder, wearing [`reprisefs::templates::new_menu_icons`].
pub fn new_menu(
    templates: &[reprisefs::templates::Template],
) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    use DesktopCommand::*;
    let mut rows = vec![
        (entry(&tr!("desk-menu-folder")), Some(NewFolder)),
        (entry(&tr!("desk-menu-shortcut")), Some(NewShortcut)),
        SEP,
        (
            entry(&tr!("desk-menu-text-document")),
            Some(NewTextDocument),
        ),
    ];
    for t in templates {
        let label = escape_mnemonic(&t.label);
        rows.push((entry(&label), Some(NewFrom(t.path.clone()))));
    }
    rows.push((
        entry(&tr!("desk-menu-compressed-folder")),
        Some(NewCompressedFolder),
    ));
    split(rows)
}

/// Arrange Icons By: the four sorts as one radio group, `sort` marked, then Auto Arrange and
/// Align to Grid, which is always on (the icons sit in grid cells) and greyed.
pub fn arrange_menu(
    auto_arrange: bool,
    sort: desktop::ArrangeBy,
) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    use DesktopCommand::*;
    use desktop::ArrangeBy;
    let mut rows: Rows = ArrangeBy::ALL
        .into_iter()
        .map(|by| {
            let label = match by {
                ArrangeBy::Name => tr!("desk-menu-name"),
                ArrangeBy::Size => tr!("desk-menu-size"),
                ArrangeBy::Type => tr!("desk-menu-type"),
                ArrangeBy::Modified => tr!("desk-menu-modified"),
            };
            (
                entry(&label).radio(true).checked(by == sort),
                Some(ArrangeBy(by)),
            )
        })
        .collect();
    rows.extend([
        SEP,
        (
            entry(&tr!("desk-menu-auto-arrange")).checked(auto_arrange),
            Some(AutoArrange),
        ),
        (
            disabled_row(&tr!("desk-menu-align-to-grid")).checked(true),
            None,
        ),
    ]);
    split(rows)
}

/// The menu a right-button drop opens, `default`'s row in bold (what a
/// left drop would have done, or Create Shortcuts Here for a shortcut
/// drag from another program). A drag carrying a `system` icon has no
/// Copy Here: its place is not a file to copy. Rows another program's
/// drag does not allow (`allowed`) are greyed.
pub fn drop_menu(
    system: bool,
    default: crate::dragview::DropOp,
    allowed: crate::dragview::Allowed,
) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    use crate::dragview::DropOp;
    use DesktopCommand::*;
    // A system icon is never copied: its default falls to Move.
    let default = match default {
        DropOp::Copy if system => DropOp::Move,
        op => op,
    };
    let mut rows = Rows::new();
    if !system {
        rows.push((
            entry(&tr!("desk-menu-copy-here"))
                .bold(default == DropOp::Copy)
                .enabled(allowed.copy),
            Some(DropCopy),
        ));
    }
    rows.extend([
        (
            entry(&tr!("desk-menu-move-here"))
                .bold(default == DropOp::Move)
                .enabled(allowed.moves),
            Some(DropMove),
        ),
        (
            entry(&tr!("desk-menu-create-shortcuts-here"))
                .bold(default == DropOp::Shortcut)
                .enabled(allowed.copy),
            Some(DropShortcut),
        ),
        SEP,
        (entry(&tr!("desk-menu-cancel")), Some(DropCancel)),
    ]);
    split(rows)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IconMenu {
    pub is_dir: bool,
    pub print: bool,
    pub edit: bool,
    /// Pictures with one among them that turns in its file: the menu has the Rotate rows.
    pub rotate: bool,
    /// Songs alone or videos alone: the menu has Play.
    pub play: bool,
    /// Their player adds files to its playlist: Add to Playlist.
    pub enqueue: bool,
    pub allow_launching: bool,
    pub launcher: bool,
    /// For a launcher, whether its command takes files: Paste greys on one that takes none.
    pub takes_files: bool,
    pub in_set: bool,
    /// An executable script, which runs as this default when opened.
    pub script: Option<ScriptOpen>,
    /// For a lone folder, whether it is pinned to the places bar: Pin to Places or Unpin.
    pub pinned: Option<bool>,
    /// For a zip that opens as a compressed folder, whether it takes files ([`crate::desktop::DesktopEntry::zip`]).
    pub zip: Option<bool>,
    /// When every icon aimed at is an archive, the folder its Extract to row names: `name/` for
    /// one, else Folders.
    pub extract: Option<String>,
    /// A lone zip that takes files, and whether it has a password: Add a Password..., or Remove
    /// Password... and Change Password..., under the Extract rows.
    pub zip_password: Option<bool>,
    /// What the clipboard holds: a folder's Paste takes files or a picture, a zip's and a
    /// launcher's only files.
    pub paste: Pastable,
    /// The zip Compress to makes of the icons aimed at; `None` leaves the row out.
    pub compress: Option<String>,
    /// `bsdtar` is not installed: Compress to greys.
    pub no_bsdtar: bool,
    /// A program that extracts the icons aimed at is not installed: the Extract rows grey.
    pub cannot_extract: bool,
    /// A lone disk image: Mount is its default row and Open opens it in its program.
    pub disk_image: bool,
    /// A lone picture the desktop shows: Set as Desktop Background.
    pub background: bool,
    /// A lone file that starts something, and whether it is in the Start menu.
    pub start_menu: Option<bool>,
}

/// Whether an icon opening `target` gets Set as Desktop Background: a file the desktop shows as
/// its background ([`reprisefs::pictures::is_picture`]).
pub(crate) fn is_background(target: &Target) -> bool {
    matches!(target, Target::Open(p) if reprisefs::pictures::is_picture(p))
}

/// A file's or folder's context menu: the rows Explorer's items have ([`itemmenu`]), each verb
/// turned into a [`DesktopCommand`]. Open in New Tab, Sharing and Run as
/// are Explorer's alone and Eject is a drive's, so none of them shows. On an icon `in_set` of
/// a multi-selection its rows act on the whole set but for Explore, Open in Terminal, Disk Usage,
/// Paste, Rename and Properties; Allow Launching greys.
pub fn icon_menu(m: IconMenu) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    use DesktopCommand::*;
    use reprisefs::itemmenu::{self, Kind, Verb};
    let kind = match m.script {
        _ if m.is_dir => Kind::Folder,
        Some(open) => Kind::Script(open),
        None if m.launcher => Kind::Launcher,
        None => Kind::File,
    };
    let files = m.paste == Pastable::Files;
    let paste = match m.zip {
        _ if m.is_dir => Some(m.paste != Pastable::Nothing),
        Some(writes) => Some(writes && files),
        None if m.launcher => Some(files && m.takes_files),
        None => None,
    };
    let facts = itemmenu::Facts {
        in_set: m.in_set,
        pinned: m.pinned,
        disk_image: m.disk_image,
        print: m.print,
        edit: m.edit,
        rotate: m.rotate,
        play: m.play,
        enqueue: m.enqueue,
        background: m.background,
        start_menu: m.start_menu,
        extract: m.extract,
        zip_password: m.zip_password,
        allow_launching: m.allow_launching,
        compress: m.compress,
        no_bsdtar: m.no_bsdtar,
        cannot_extract: m.cannot_extract,
        paste,
        ..itemmenu::Facts::new(kind)
    };
    itemmenu::rows(&facts)
        .into_iter()
        .map(|(item, verb)| {
            let command = verb.and_then(|verb| {
                Some(match verb {
                    Verb::Open if m.disk_image => OpenInProgram,
                    Verb::Open => Open,
                    Verb::Run(open) => Run(open),
                    Verb::Mount => Mount,
                    Verb::Explore => Explore,
                    Verb::OpenTerminal => OpenTerminal,
                    Verb::Pin(pin) => Pin(pin),
                    Verb::DiskUsage => DiskUsage,
                    Verb::Print => Print,
                    Verb::Edit => Edit,
                    Verb::EditText => EditText,
                    Verb::StartMenu(add) => StartMenu(add),
                    Verb::Rotate(cw) => Rotate(cw),
                    Verb::Play => Play,
                    Verb::Enqueue => Enqueue,
                    Verb::Background => SetBackground,
                    Verb::OpenWith => OpenWith,
                    Verb::Extract(at) => Extract(at),
                    Verb::ZipPassword(rekey) => ZipPassword(rekey),
                    Verb::AllowLaunching => AllowLaunching,
                    Verb::Compress => Compress,
                    Verb::SendTo => SendTo,
                    Verb::Cut => Cut,
                    Verb::Copy => Copy,
                    Verb::Paste if m.launcher => PasteOpen,
                    Verb::Paste => PasteInto,
                    Verb::CopyAsPath => CopyAsPath,
                    Verb::CreateShortcut => CreateShortcut,
                    Verb::Delete => Trash,
                    Verb::Rename => Rename,
                    Verb::Properties => IconProperties,
                    Verb::OpenInNewTab
                    | Verb::OpenInNewWindow
                    | Verb::Sharing
                    | Verb::SortPhotos
                    | Verb::RunAs
                    | Verb::Eject => return None,
                })
            });
            (item, command)
        })
        .unzip()
}

pub fn send_to_menu(
    rows: &[reprisefs::sendto::SendToRow],
) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            let label = escape_mnemonic(&r.label);
            if r.enabled {
                (entry(&label), Some(DesktopCommand::SendToDest(i)))
            } else {
                (disabled_row(&label), None)
            }
        })
        .unzip()
}

/// The "Open With" submenu: one row per program in `apps` (desktop-file id and
/// name), then "Choose Program..." after a separator (alone when there are none).
pub fn open_with_menu(
    apps: &[(apps::DesktopId, String)],
) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    let mut rows: Rows = apps
        .iter()
        .map(|(id, name)| {
            (
                entry(&escape_mnemonic(name)),
                Some(DesktopCommand::OpenWithApp(id.clone())),
            )
        })
        .collect();
    if !apps.is_empty() {
        rows.push(SEP);
    }
    rows.push((
        entry(&tr!("desk-menu-choose-program")),
        Some(DesktopCommand::ChooseProgram),
    ));
    split(rows)
}

/// A place icon's menu. Documents and Home (real folders) open, explore, open in the
/// terminal, pin to the places bar as `pinned` says (as [`icon_menu`] does) and have Copy, and
/// Properties with `sheet` (a folder that exists); Computer opens
/// and ends on Reprise Settings and About Reprise, after a separator. All three
/// Create Shortcut, Delete (hide) and Rename.
pub fn place_menu(
    place: desktop::Place,
    sheet: bool,
    pinned: Option<bool>,
) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    use DesktopCommand::*;
    let computer = place == desktop::Place::Computer;
    let mut rows = vec![(entry(&tr!("desk-menu-open")).bold(true), Some(Open))];
    if !computer {
        rows.extend([
            (entry(&tr!("desk-menu-explore")), Some(Explore)),
            (
                entry(&reprisefs::itemmenu::open_in_terminal()),
                Some(OpenTerminal),
            ),
        ]);
        rows.extend(pin_row(pinned));
        rows.extend([SEP, (entry(&tr!("desk-menu-copy")), Some(Copy))]);
    }
    rows.extend([
        SEP,
        (
            entry(&tr!("desk-menu-create-shortcut")),
            Some(CreateShortcut),
        ),
        (entry(&tr!("desk-menu-delete")), Some(Trash)),
        (entry(&tr!("desk-menu-rename")), Some(Rename)),
    ]);
    if computer {
        rows.extend([
            SEP,
            (
                entry(&tr!("desk-menu-reprise-settings")),
                Some(RepriseSettings),
            ),
            (entry(&tr!("desk-menu-about-reprise")), Some(AboutReprise)),
        ]);
    }
    if sheet {
        rows.extend([
            SEP,
            (entry(&tr!("desk-menu-properties")), Some(IconProperties)),
        ]);
    }
    split(rows)
}

pub fn bin_menu(empty: bool) -> (Vec<MenuItem>, Vec<Option<DesktopCommand>>) {
    use DesktopCommand::*;
    let empty_bin = if empty {
        (disabled_row(&tr!("desk-menu-empty-recycle-bin")), None)
    } else {
        (entry(&tr!("desk-menu-empty-recycle-bin")), Some(EmptyBin))
    };
    split(vec![
        (entry(&tr!("desk-menu-open")).bold(true), Some(Open)),
        (entry(&tr!("desk-menu-explore")), Some(Explore)),
        empty_bin,
        SEP,
        (
            entry(&tr!("desk-menu-create-shortcut")),
            Some(CreateShortcut),
        ),
        SEP,
        (entry(&tr!("desk-menu-properties")), Some(BinProperties)),
    ])
}

impl State {
    pub(crate) fn icon_menu_rows(
        &mut self,
        index: usize,
    ) -> Option<(Vec<MenuItem>, Vec<Option<DesktopCommand>>)> {
        use desktop::Kind;
        let playable = self.playable(index);
        let play = playable.is_some();
        let enqueue = playable.is_some_and(|(songs, mime)| {
            let lists = self.mime_lists.get();
            reprisefs::media::enqueuer(&lists, &self.app_index, &mime, songs.len()).is_some()
        });
        let view = self.desktop.as_ref()?;
        let entry = view.entries.get(index)?;
        // A place's `is_dir` says it opens a folder; Computer's does not.
        let pinned = (entry.is_dir && self.selection_around(index).len() <= 1)
            .then_some(self.dialogs.pins.as_ref())
            .flatten()
            .map(|p| reprisefs::pins::is_pinned(&p.current(), &entry.path));
        Some(match entry.kind {
            // The scan's fullness, which its icon shows.
            Kind::RecycleBin => bin_menu(entry.icon == "user-trash"),
            Kind::Place(place) => {
                place_menu(place, matches!(entry.target, Target::Open(_)), pinned)
            }
            Kind::File => {
                let is_dir = entry.is_dir;
                let mime = (!is_dir)
                    .then(|| view.mime.mime_of_name(&entry.name))
                    .flatten();
                let lone = self.selection_around(index).len() <= 1;
                let extract = self.extract_label(index);
                let starts = matches!(
                    entry.target,
                    Target::Launch(_) | Target::Uri(_) | Target::Run(..)
                );
                let start_menu = (starts && lone)
                    .then(|| reprisefs::startentry::listed(&self.app_index, &entry.path));
                icon_menu(IconMenu {
                    is_dir,
                    print: reprisefs::props::prints(mime.as_deref(), reprisefs::props::has_lp()),
                    edit: !is_dir
                        && reprisefs::props::editor(&entry.path, mime.as_deref()).is_some(),
                    rotate: self.rotatable(index),
                    play,
                    enqueue,
                    background: !is_dir && lone && is_background(&entry.target),
                    allow_launching: entry.allow_launching,
                    launcher: matches!(entry.target, Target::Launch(_)),
                    start_menu,
                    takes_files: matches!(&entry.target, Target::Launch(app) if app.opens_files()),
                    in_set: self.selection_around(index).len() > 1,
                    script: matches!(entry.target, Target::Run(_, Program::Script))
                        .then_some(self.config.script_open),
                    pinned,
                    zip: entry.zip.map(|z| z.writes),
                    zip_password: (entry.zip)
                        .filter(|z| z.writes && self.selection_around(index).len() <= 1)
                        .map(|z| z.locked),
                    cannot_extract: extract.as_ref().is_some_and(|(_, can)| !can),
                    extract: extract.map(|(label, _)| label),
                    paste: self.clip_pastable(),
                    compress: self.compress_label(index),
                    no_bsdtar: !reprisefs::archive::has_bsdtar(),
                    disk_image: !is_dir
                        && matches!(entry.target, Target::Open(_))
                        && self.selection_around(index).len() <= 1
                        && (view.mime.mime_of_name(&entry.name))
                            .is_some_and(|m| reprisefs::udisks::is_disk_image(&m)),
                })
            }
        })
    }

    /// Whether every icon a command at `index` takes is a picture, one among them of a type that
    /// turns in its file ([`reprisefs::turn::turns`]).
    fn rotatable(&self, index: usize) -> bool {
        let Some(view) = self.desktop.as_ref() else {
            return false;
        };
        let aimed =
            super::select::aimed_in(&view.entries, &self.selection_around(index), index, true);
        let mimes: Option<Vec<String>> = (aimed.iter())
            .map(|&i| {
                let e = &view.entries[i];
                let file = !e.is_dir && matches!(e.target, Target::Open(_));
                (file.then(|| view.mime.mime_of_name(&e.name)).flatten())
                    .filter(|m| m.starts_with("image/"))
            })
            .collect();
        mimes.is_some_and(|m| m.iter().any(|m| reprisefs::turn::turns(m)))
    }

    /// The files a command at `index` takes, down the columns as Play plays them, and the first
    /// one's type, when they are songs alone or videos alone.
    pub(super) fn playable(&self, index: usize) -> Option<(Vec<PathBuf>, String)> {
        use reprisefs::media::{is_audio, is_video};
        let view = self.desktop.as_ref()?;
        let mut aimed =
            super::select::aimed_in(&view.entries, &self.selection_around(index), index, true);
        aimed.sort_by_key(|&i| view.cells.get(i).map(|c| (c.x, c.y)));
        let mimes: Vec<String> = (aimed.iter())
            .map(|&i| {
                let e = &view.entries[i];
                let file = !e.is_dir && !e.broken && matches!(e.target, Target::Open(_));
                file.then(|| view.mime.mime_of_name(&e.name)).flatten()
            })
            .collect::<Option<_>>()?;
        let plays = mimes.iter().all(|m| is_audio(m)) || mimes.iter().all(|m| is_video(m));
        let first = mimes.into_iter().next().filter(|_| plays)?;
        let paths = aimed.iter().map(|&i| view.entries[i].path.clone());
        Some((paths.collect(), first))
    }

    /// The zip the icon menu's Compress to makes of the icons a command at `index` takes, named
    /// past the desktop's icons; none when every one is a zip already.
    fn compress_label(&self, index: usize) -> Option<String> {
        let view = self.desktop.as_ref()?;
        let aimed =
            super::select::aimed_in(&view.entries, &self.selection_around(index), index, true);
        let zip = |i: &usize| {
            let e = &view.entries[*i];
            !e.is_dir && view.mime.mime_of_name(&e.name).as_deref() == Some("application/zip")
        };
        if aimed.iter().all(zip) {
            return None;
        }
        let paths: Vec<_> = aimed
            .iter()
            .map(|&i| view.entries[i].path.clone())
            .collect();
        let one_folder = matches!(aimed.as_slice(), [i] if view.entries[*i].is_dir);
        let taken = |name: &std::ffi::OsStr| {
            view.entries
                .iter()
                .any(|e| e.path.file_name() == Some(name))
        };
        let c = reprisefs::compress::target(&paths, one_folder, taken)?;
        Some(c.zip.file_name()?.to_string_lossy().into_owned())
    }

    /// The folder the icon menu's Extract to names, when every icon a command at `index` takes
    /// is an archive file, and whether the programs that extract them are installed.
    fn extract_label(&self, index: usize) -> Option<(String, bool)> {
        let view = self.desktop.as_ref()?;
        let aimed =
            super::select::aimed_in(&view.entries, &self.selection_around(index), index, true);
        let archive = |i: usize| {
            let e = &view.entries[i];
            let mime = view.mime.mime_of_name(&e.name);
            e.kind == desktop::Kind::File
                && !e.is_dir
                && matches!(e.target, Target::Open(_))
                && reprisefs::extract::extractable(e.name.as_ref(), mime.as_deref())
        };
        if !aimed.iter().all(|&i| archive(i)) {
            return None;
        }
        let label = match aimed.as_slice() {
            [one] => reprisefs::extract::folder_label(&view.entries[*one].path),
            _ => tr!("desk-extract-folders"),
        };
        let names = aimed.iter().map(|&i| view.entries[i].name.as_ref());
        Some((label, reprisefs::extract::can_extract(names)))
    }

    pub(crate) fn open_with_apps(&mut self, target: &IconId) -> Vec<(apps::DesktopId, String)> {
        let Some(view) = self.desktop.as_ref() else {
            return Vec::new();
        };
        match desktop::find(&view.entries, target) {
            Some(i) => {
                let path = view.entries[i].path.clone();
                self.open_with_apps_for(&path)
            }
            None => Vec::new(),
        }
    }

    /// The programs registered for the type of the file `path` (by its name, with no stat):
    /// desktop-file id and name.
    pub(crate) fn open_with_apps_for(&mut self, path: &Path) -> Vec<(apps::DesktopId, String)> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let known = self.with_mime(|db| db.mime_of_name(&name));
        let Some(mime) = known.or_else(|| apps::ending_type(path)) else {
            return Vec::new();
        };
        let lists = self.mime_lists.get();
        let index = &self.app_index;
        let default = lists.default_app(&mime, index);
        let removed = |id: &apps::DesktopId| lists.removed(&mime, id);
        let picks = apps::open_with_in(index, &lists.tree(), &mime, default, &removed);
        let names = apps::shown_names(index, &picks);
        (picks.iter().zip(names))
            .map(|(&i, name)| (index[i].id.clone(), name))
            .collect()
    }
}
