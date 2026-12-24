//! Reading the desktop folder into icons, and the life of each icon's saved cell.
//!
//! A file's saved cell and output live while the file exists, shown or not. A listing that misses
//! a file parks them in memory for the session, never saved; a file of that name coming back takes
//! the parked cell if no other icon on its output holds it, else the next free one. A listing that
//! fails at any step, or holds none of the saved files (a drive not mounted yet), changes nothing.
//! A system icon's cell is never dropped.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use inotify::WatchMask;
use reprisefs::{apps, places, sendto};
use reprisekit::selection::Selection;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::{
    compositor::State,
    desktop::{self, DesktopEntry, ICON_PX, Target},
    dirwatch::{self, Want},
    outputset::MonitorId,
};

use super::iconfiles::{self, FileArt};
use super::{Marquee, Press};

/// The system icons in `system_icons` order, then the files. `system` makes one icon by config
/// name, None to leave it out; `files` runs only when the files show.
pub(super) fn listed(
    system_icons: &[String],
    show_files: bool,
    system: impl FnMut(&str) -> Option<DesktopEntry>,
    files: impl FnOnce() -> Vec<DesktopEntry>,
) -> Vec<DesktopEntry> {
    let mut entries: Vec<DesktopEntry> = system_icons
        .iter()
        .map(String::as_str)
        .filter_map(system)
        .collect();
    if show_files {
        entries.extend(files());
    }
    entries
}

/// [`listed`] read from the file system; `drive_bins_full` shows the Recycle Bin full whatever the
/// home bin holds.
pub(super) fn read_icons(
    dir: &Path,
    mime: &apps::MimeDb,
    names: &BTreeMap<String, String>,
    system_icons: &[String],
    show_files: bool,
    (shown, show_hidden): (reprisefs::names::Extensions, bool),
    drive_bins_full: bool,
) -> Vec<DesktopEntry> {
    listed(
        system_icons,
        show_files,
        |name| {
            if name == "recycle-bin" {
                let files = places::trash_dir()?;
                let empty = !drive_bins_full && places::trash_empty(&files);
                Some(desktop::recycle_bin(files, empty))
            } else {
                let e = desktop::place_shown(name, names);
                if e.is_none() && desktop::Place::from_config(name).is_none() {
                    log::warn!("desktop: unknown system icon {name:?}");
                }
                e
            }
        },
        || desktop::scan(dir, mime, shown, show_hidden),
    )
}

/// The folder a place opens.
fn place_dir(e: &DesktopEntry) -> Option<&PathBuf> {
    match (e.kind, &e.target) {
        (desktop::Kind::Place(_), Target::Open(dir)) => Some(dir),
        _ => None,
    }
}

/// True when an entry changed.
fn know_places(entries: &mut [DesktopEntry], dirs: &HashMap<PathBuf, bool>) -> bool {
    let mut changed = false;
    for e in entries {
        if let Some(&there) = place_dir(e).and_then(|dir| dirs.get(dir)) {
            changed |= e.is_dir != there;
            e.is_dir = there;
        }
    }
    changed
}

pub(super) fn migrate_launcher_keys(
    entries: &[DesktopEntry],
    positions: &mut BTreeMap<String, (i32, i32)>,
) -> bool {
    let mut moved = false;
    for e in entries {
        if !matches!(e.target, Target::Launch(_))
            || positions.contains_key(&e.name)
            || entries.iter().any(|o| o.name == e.label)
        {
            continue;
        }
        if let Some(cell) = positions.remove(&e.label) {
            positions.insert(e.name.clone(), cell);
            moved = true;
        }
    }
    moved
}

/// Moves each system icon's saved cell from its name key ("Documents"), which a file of that name
/// shared, to its own ([`desktop::old_system_keys`]). Only on cells saved before system keys (none
/// `/`-led yet), leaving a name key a file holds (`held`). True when any moved.
pub(super) fn migrate_system_keys(
    held: impl Fn(&str) -> bool,
    positions: &mut BTreeMap<String, (i32, i32)>,
) -> bool {
    if positions.keys().any(|k| k.starts_with('/')) {
        return false;
    }
    let mut moved = false;
    for (name, key) in desktop::old_system_keys() {
        if held(&name) {
            continue;
        }
        if let Some(cell) = positions.remove(&name) {
            positions.insert(key, cell);
            moved = true;
        }
    }
    moved
}

/// Every name in `dir`, hidden ones too, and none when there is no `dir`; None when the listing
/// fails at any step.
fn folder_names(dir: &Path) -> Option<HashSet<String>> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(HashSet::new()),
        entries => entries.ok()?,
    };
    entries
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()
        .ok()
}

/// Brings the saved cells and outputs in line with `present`, one whole listing of the folder, by
/// the module header's rule. `primary` stands for an icon with no output on record; `same` tells
/// whether two saved ids name one output. True when either changed.
pub(super) fn keep_cells(
    present: &HashSet<String>,
    primary: Option<&MonitorId>,
    same: impl Fn(&MonitorId, &MonitorId) -> bool,
    positions: &mut BTreeMap<String, (i32, i32)>,
    screens: &mut BTreeMap<String, MonitorId>,
    parked: &mut HashMap<String, (i32, i32)>,
    parked_screens: &mut HashMap<String, MonitorId>,
) -> bool {
    let mut files = (positions.keys().chain(screens.keys()))
        .filter(|k| !k.starts_with('/'))
        .peekable();
    if files.peek().is_some() && !files.any(|k| present.contains(k)) {
        return false;
    }
    let gone = |name: &String| !name.starts_with('/') && !present.contains(name);
    let mut changed = false;
    positions.retain(|name, &mut cell| {
        if gone(name) {
            parked.insert(name.clone(), cell);
            changed = true;
        }
        !gone(name)
    });
    screens.retain(|name, screen| {
        if gone(name) {
            parked_screens.insert(name.clone(), screen.clone());
            changed = true;
        }
        !gone(name)
    });
    for (name, screen) in parked_screens.extract_if(|name, _| present.contains(name)) {
        screens.entry(name).or_insert(screen);
        changed = true;
    }
    for (name, cell) in parked.extract_if(|name, _| present.contains(name)) {
        let on = |n: &str| screens.get(n).or(primary);
        let together = |a: &str, b: &str| match (on(a), on(b)) {
            (Some(x), Some(y)) => same(x, y),
            (x, y) => x == y,
        };
        let held = (positions.iter()).any(|(n, &c)| c == cell && together(n, &name));
        if !positions.contains_key(&name) && !held {
            positions.insert(name, cell);
            changed = true;
        }
    }
    changed
}

/// ATTRIB on the desktop folder, because chmod +x turns a `.desktop` file into a launcher; its
/// parent, for the folder being made; the home trash, for the Recycle Bin's icon. The drives'
/// trashes ([`State::read_drive_bins`]) join on the loop.
pub(super) fn watch_wants(dir: &Path, files: bool, system_icons: &[String]) -> Vec<Want> {
    let mut want = Vec::new();
    if files {
        want.push(Want {
            dir: dir.to_path_buf(),
            mask: WatchMask::CREATE
                | WatchMask::DELETE
                | WatchMask::MOVED_FROM
                | WatchMask::MOVED_TO
                | WatchMask::CLOSE_WRITE
                | WatchMask::ATTRIB,
            only: Vec::new(),
        });
        if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
            want.push(Want {
                dir: parent.to_path_buf(),
                mask: WatchMask::CREATE | WatchMask::MOVED_TO,
                only: vec![name.to_os_string()],
            });
        }
    }
    if system_icons.iter().any(|n| n == "recycle-bin")
        && let Some(root) = places::trash_root()
    {
        want.extend(home_trash_wants(&root));
    }
    want
}

/// A watch on the folder of each picture in `entries` the scan stamped, for that file alone, so a
/// picture saved over in place reads the desktop again and the new stamp asks for it again.
pub(super) fn picture_wants(entries: &[DesktopEntry]) -> Vec<Want> {
    (entries.iter().filter_map(|e| e.picture.as_ref()))
        .filter(|p| p.stamp.is_some())
        .filter_map(|p| {
            Some(Want {
                dir: p.path.parent()?.to_path_buf(),
                mask: WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO | WatchMask::CREATE,
                only: vec![p.path.file_name()?.to_os_string()],
            })
        })
        .collect()
}

/// The Templates folder's watches, so New's rows follow its files: the folder, and its parent for
/// the folder being made.
pub(super) fn templates_wants(dir: &Path) -> Vec<Want> {
    let mut want = vec![Want {
        dir: dir.to_path_buf(),
        mask: WatchMask::CREATE | WatchMask::DELETE | WatchMask::MOVED_FROM | WatchMask::MOVED_TO,
        only: Vec::new(),
    }];
    if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
        want.push(Want {
            dir: parent.to_path_buf(),
            mask: WatchMask::CREATE | WatchMask::MOVED_TO,
            only: vec![name.to_os_string()],
        });
    }
    want
}

/// Whether a drive bin folder's watch landing reads the bins again: a file trashed after the
/// read that found the folder and before its watch started reports no event.
pub(super) fn rereads_bins(landed: dirwatch::Landed) -> bool {
    landed.grew
}

pub(super) const TRASH_MASK: WatchMask = WatchMask::CREATE
    .union(WatchMask::DELETE)
    .union(WatchMask::MOVED_FROM)
    .union(WatchMask::MOVED_TO);

/// The home trash's watches (`places::trash_watches`), so the Recycle Bin
/// sees its folders made, moved back, deleted or moved away.
pub(super) fn home_trash_wants(root: &Path) -> Vec<Want> {
    places::trash_watches(root)
        .into_iter()
        .map(|(dir, only)| Want {
            dir,
            mask: TRASH_MASK,
            only: only.into_iter().collect(),
        })
        .collect()
}

/// Where each icon of `old` sits in `new`, None for one that is gone. Files are looked up in one
/// map, so a rescan with everything selected stays linear.
pub(super) fn remap(old: &[DesktopEntry], new: &[DesktopEntry]) -> Vec<Option<usize>> {
    // Reversed, so a path listed twice maps to its first index, as `find` does.
    let files: std::collections::HashMap<&Path, usize> = new
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, e)| e.kind == desktop::Kind::File)
        .map(|(i, e)| (e.path.as_path(), i))
        .collect();
    old.iter()
        .map(|e| match e.kind {
            desktop::Kind::File => files.get(e.path.as_path()).copied(),
            _ => desktop::find(new, &e.id()),
        })
        .collect()
}

impl State {
    pub(super) fn desktop_watch_ready(&mut self) {
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        if view.watch.as_mut().is_some_and(|w| w.drain()) {
            self.settle_rescan();
        }
    }

    /// Rescans soon, at the pace an Explorer window follows its folder. An armed timer stays, so
    /// changes that never stop hold nothing back.
    pub(super) fn settle_rescan(&mut self) {
        let Some(view) = self.desktop.as_ref().filter(|v| v.settle.is_none()) else {
            return;
        };
        let since = view.rescanned.map(|t| t.elapsed());
        let timer = Timer::from_duration(reprisefs::folderwatch::settle(since));
        let token = self.handle.insert_source(timer, |_, _, state| {
            if let Some(view) = state.desktop.as_mut() {
                view.settle = None;
            }
            state.rescan_desktop();
            TimeoutAction::Drop
        });
        match token {
            Ok(t) => {
                if let Some(view) = self.desktop.as_mut() {
                    view.settle = Some(t);
                }
            }
            // Without the timer every wakeup rescans at once.
            Err(_) => self.rescan_desktop(),
        }
    }

    /// Off the loop, since a file on the desktop may sit on a mount that never answers; the icons
    /// on screen stay until the read lands. One read at a time, none while one of the desktop's own
    /// renames runs.
    pub fn rescan_desktop(&mut self) {
        let mut pxs = self.desk_icon_sizes();
        if pxs.is_empty() {
            pxs.push(ICON_PX);
        }
        if self.config.system_icons.iter().any(|n| n == "recycle-bin") {
            self.read_drive_bins();
        }
        let State {
            desktop: Some(view),
            config,
            ..
        } = self
        else {
            return;
        };
        if view.scanning || view.renaming > 0 {
            view.rescan_again = true;
            return;
        }
        view.scanning = true;
        view.rescanned = Some(Instant::now());
        let (dir, mime, names) = (
            view.dir.clone(),
            view.mime.clone(),
            view.system_names.clone(),
        );
        let (system_icons, show_files, shown, show_hidden, drive_bins_full) = (
            config.system_icons.clone(),
            config.desktop_icons,
            reprisefs::names::Extensions::hidden(config.folders.hide_extensions),
            config.folders.show_hidden,
            view.bins.full,
        );
        let adder = view.watch.as_mut().map(|w| {
            w.hold();
            w.adder()
        });
        let reads = Arc::clone(&view.icon_reads);
        let (apps, late) = (self.app_index.clone(), self.fsjobs.sender());
        self.spawn_fs_job(move || {
            let templates = show_files.then(reprisefs::templates::dir).flatten();
            // Watch before reading, so a change between the two is not missed.
            let want = watch_wants(&dir, show_files, &system_icons);
            let added = adder.map(|a| a.run(&want));
            let mut entries = read_icons(
                &dir,
                &mime,
                &names,
                &system_icons,
                show_files,
                (shown, show_hidden),
                drive_bins_full,
            );
            if entries.iter().any(|e| e.zip.is_some())
                && !reprisefs::archive::opens_as_folder("application/zip", &apps)
            {
                entries.iter_mut().for_each(|e| e.zip = None);
            }
            let present = folder_names(&dir);
            let mut elsewhere = picture_wants(&entries);
            elsewhere.extend(templates.as_deref().into_iter().flat_map(templates_wants));
            let art = reads.read(&entries, &pxs, late.as_ref());
            let send_dirs = sendto::Dirs::read(
                Some(dir.clone()),
                places::user_dir("DOCUMENTS", "Documents"),
            );
            Box::new(move |state| {
                if let Some(view) = state.desktop.as_mut() {
                    view.send_dirs = send_dirs;
                }
                state.desktop_watched(want, elsewhere, added);
                state.read_templates();
                state.desktop_scanned(entries, art, pxs, present);
                state.stat_places();
            })
        });
    }

    /// Reads New's templates on a file job of their own: their folder may lie on a mount that does
    /// not answer.
    fn read_templates(&mut self) {
        let files = self.config.desktop_icons;
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        if view.templates_read.0 {
            view.templates_read.1 = true;
            return;
        }
        view.templates_read = (true, false);
        self.spawn_fs_job(move || {
            let dir = files.then(reprisefs::templates::dir).flatten();
            let templates = dir.map(|d| reprisefs::templates::list(&d));
            Box::new(move |state: &mut State| {
                let Some(view) = state.desktop.as_mut() else {
                    return;
                };
                view.templates = templates.unwrap_or_default();
                if std::mem::take(&mut view.templates_read).1 {
                    state.read_templates();
                }
            })
        });
    }

    /// Looks for the folder of each place on a file job of its own; until it answers the place
    /// keeps its last answer, or counts as a folder.
    fn stat_places(&mut self) {
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        let dirs: Vec<PathBuf> = (view.entries.iter().filter_map(place_dir))
            .filter(|dir| view.place_stats.insert(PathBuf::clone(dir)))
            .cloned()
            .collect();
        for dir in dirs {
            self.spawn_fs_job(move || {
                let there = dir.is_dir();
                Box::new(move |state: &mut State| {
                    let Some(view) = state.desktop.as_mut() else {
                        return;
                    };
                    view.place_stats.remove(&dir);
                    view.place_dirs.insert(dir, there);
                    if know_places(&mut view.entries, &view.place_dirs) {
                        state.relayout_desktop();
                    }
                })
            });
        }
    }

    /// Takes the watches a rescan added, with `want` the folders it wanted, then adds those
    /// `elsewhere` and of the drives' bins, each on its own job, as a drive may not answer.
    fn desktop_watched(
        &mut self,
        mut want: Vec<Want>,
        elsewhere: Vec<Want>,
        added: Option<dirwatch::Added>,
    ) {
        let State {
            desktop: Some(view),
            config,
            ..
        } = self
        else {
            return;
        };
        let tried = want.len();
        want.extend(elsewhere);
        if config.system_icons.iter().any(|n| n == "recycle-bin") {
            want.extend(view.bins.wants.iter().cloned());
        }
        let Some(w) = view.watch.as_mut() else {
            return;
        };
        w.plan(&want);
        let hit = added.is_some_and(|added| {
            w.adopt(added);
            w.replay()
        });
        // A folder of the rescan's own that is missing was just looked for.
        let tried: Vec<&Path> = want[..tried].iter().map(|w| w.dir.as_path()).collect();
        let adds = w.plan(&want);
        let adds = w.send(
            adds.each()
                .filter(|(dir, _)| !tried.contains(&dir.as_path())),
        );
        self.spawn_watch_adds(
            adds,
            |s| s.desktop.as_mut()?.watch.as_mut(),
            |s, landed| {
                if landed.hit {
                    s.settle_rescan();
                }
                if rereads_bins(landed) {
                    s.read_drive_bins();
                    s.read_templates();
                }
            },
        );
        if hit {
            self.settle_rescan();
        }
    }

    /// Names `refused` turned out to decode at no size: the files wearing one wear the next name
    /// the theme has, and their cells draw again.
    pub(crate) fn desktop_names_refused(&mut self, refused: &[String]) {
        let State {
            desktop: Some(view),
            icons,
            ..
        } = self
        else {
            return;
        };
        if !view.entries.iter().any(|e| refused.contains(&e.icon)) {
            return;
        }
        desktop::wear_file_icons(&mut view.entries, &view.mime, &|n| icons.has_unread(n));
        self.relayout_desktop();
    }

    /// One of the desktop's own renames begins: a read overlapping it may list either name and lose
    /// the selection, so the one running is dropped and none starts until it ends.
    pub(crate) fn desktop_rename_started(&mut self) {
        if let Some(view) = self.desktop.as_mut() {
            view.renaming += 1;
            view.stale |= view.scanning;
        }
    }

    /// A rename [`State::desktop_rename_started`] began landed or gave up: once no rename runs, a
    /// read it held back starts and a queued Undo runs ([`State::run_queued_undo`]).
    pub(crate) fn desktop_rename_ended(&mut self) {
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        view.renaming = view.renaming.saturating_sub(1);
        if view.renaming > 0 {
            return;
        }
        if !view.scanning && std::mem::take(&mut view.rescan_again) {
            self.rescan_desktop();
        }
        self.run_queued_undo();
    }

    /// `pxs` are the sizes the read decoded the icon files at; `present` is the folder's every
    /// name, None when the listing failed, for [`keep_cells`].
    pub(super) fn desktop_scanned(
        &mut self,
        mut entries: Vec<DesktopEntry>,
        art: FileArt,
        pxs: Vec<i32>,
        present: Option<HashSet<String>>,
    ) {
        let desks = self.desks();
        let primary = desks.first().map(|d| d.screen.clone());
        let State {
            desktop: Some(view),
            icons,
            ..
        } = self
        else {
            return;
        };
        view.scanning = false;
        if std::mem::take(&mut view.stale) {
            view.rescan_again = false;
            self.rescan_desktop();
            return;
        }
        view.landed.clear();
        know_places(&mut entries, &view.place_dirs);
        iconfiles::put(view, icons, art);
        view.icons_read = (pxs, icons.file_drops());
        desktop::wear_file_icons(&mut entries, &view.mime, &|n| icons.has_unread(n));
        let old = std::mem::replace(&mut view.entries, entries);
        let listed: std::collections::HashSet<&str> = old.iter().map(|e| e.name.as_str()).collect();
        let fresh: Vec<String> = (view.entries.iter())
            .filter(|e| !listed.contains(e.name.as_str()))
            .map(|e| e.name.clone())
            .collect();
        let moved = remap(&old, &view.entries);
        let remap = |i: &usize| moved.get(*i).copied().flatten();
        let follow = |s: &Selection| {
            let focus = s.focus.as_ref().and_then(remap);
            Selection {
                set: s.set.iter().filter_map(remap).collect(),
                focus,
                anchor: None,
                placed: s.placed && focus.is_some(),
            }
        };
        view.selection = follow(&view.selection);
        view.hot = view.hot.as_ref().and_then(remap);
        // What was pressed goes on as the same icon, whatever landed before the release.
        view.click_open = view.click_open.as_ref().and_then(remap);
        view.press = match view.press.take() {
            Some(Press::Icon(i)) => remap(&i).map(Press::Icon),
            Some(Press::Marquee(m)) => Some(Press::Marquee(Marquee {
                base: m.base.iter().filter_map(remap).collect(),
                before: follow(&m.before),
                ..m
            })),
            None => None,
        };
        // The rename follows its file; it ends only when the file is gone.
        view.rename = view
            .rename
            .take()
            .and_then(|(i, edit)| Some((remap(&i)?, edit)));
        view.last_click.reset();
        let mut save = migrate_launcher_keys(&view.entries, &mut view.positions);
        // Before the relayout, which saves system keys, and on a whole listing only: a name the
        // read missed would lose its file's cell for good.
        if let Some(present) = &present
            && !std::mem::replace(&mut view.system_keys_checked, true)
        {
            save |= migrate_system_keys(|name| present.contains(name), &mut view.positions);
        }
        if let Some(present) = &present {
            save |= keep_cells(
                present,
                primary.as_ref(),
                |a, b| super::desks::same_screen(&desks, a, b),
                &mut view.positions,
                &mut view.screens,
                &mut view.parked,
                &mut view.parked_screens,
            );
        }
        if save {
            view.save();
        }
        // A scan that began before New made its item leaves it to the next one.
        let made = (view.made.as_ref()).map(|n| view.entries.iter().position(|e| e.name == *n));
        if made.is_some_and(|i| i.is_some() || !view.rescan_again) {
            view.made = None;
        }
        // A rename the user is typing keeps the keyboard.
        let typing = view.rename.is_some();
        let rename = made.flatten().filter(|_| !typing);
        let again = std::mem::take(&mut view.rescan_again);
        self.land_job_icons(&fresh);
        self.relayout_desktop();
        self.ask_desktop_pictures();
        if let Some(i) = rename {
            self.begin_rename(i);
        }
        if again {
            self.rescan_desktop();
        }
    }

    /// The theme icons the desktop's cells wear at draw scale `scale`, with their size in
    /// device pixels: a scale warm loads them off the loop for the relayout at that scale.
    pub fn desktop_theme_icons(&self, scale: i32) -> Vec<(String, i32)> {
        let mut icons: Vec<(String, i32)> = (self.desktop.iter())
            .flat_map(|v| &v.entries)
            .filter(|e| !e.icon.starts_with('/'))
            .map(|e| (e.icon.clone(), ICON_PX * scale))
            .collect();
        icons.sort_unstable();
        icons.dedup();
        icons
    }
}
