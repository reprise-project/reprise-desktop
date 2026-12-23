//! Sort into Folders by Date Taken: the picked photos, or the photos in a folder, move into a
//! folder per year or month beside them. A dialog says which folders and how many photos before
//! anything moves; the move is a paste's ([`Explorer::ask_replace`]), with its progress, replace
//! questions and one Undo.

use crate::Explorer;
use crate::dialogs::Dialog;
use crate::fileops::{JobDone, Pending, PendingPut};
use crate::place::Place;
use repriseapp::thumbs::{WITHIN, budget_full, named_read};
use repriseapp::{Ctx, Reply};
use reprisefs::apps::MimeDb;
use reprisefs::bydate::{self, Beside, By, Photo};
use reprisefs::jobs::PutItem;
use reprisefs::ops::DropOp;
use reprisefs::replace::{self, Asker, Found};
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::sortphotos as sortbox;
use reprisekit::tr;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The dialog, and the photos it was opened on once their dates are read.
pub struct SortPhotos {
    pub form: Form,
    /// The folder the photos are in and move into folders of.
    dir: PathBuf,
    photos: Vec<Photo>,
    beside: Beside,
    /// Ends the reads once the dialog goes.
    stop: Arc<AtomicBool>,
}

impl Drop for SortPhotos {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl SortPhotos {
    fn plan(&self) -> bydate::Plan {
        let by = match sortbox::by_month(&self.form) {
            true => By::Month,
            false => By::Year,
        };
        bydate::plan(&self.photos, by, &self.beside)
    }

    fn replan(&mut self) {
        let plan = self.plan();
        let shown = sortbox::Plan {
            folders: plan.folders.into_iter().collect(),
            blocked: plan.blocked.into_iter().collect(),
            companions: plan.companions,
            undated: plan.undated,
            placed: plan.placed,
        };
        sortbox::set_plan(&mut self.form, &shown);
    }
}

/// Which photos a sort is for.
pub(crate) enum Photos {
    /// These of a folder.
    Picked(PathBuf, Vec<PathBuf>),
    /// All of a folder.
    In(PathBuf),
}

/// The pictures right in `dir`, by name, and the names of all it holds but folders. Links and
/// hidden files are no pictures.
fn list(dir: &Path, globs: &MimeDb) -> io::Result<(Vec<PathBuf>, Vec<OsString>)> {
    let (mut pictures, mut files) = (Vec::new(), Vec::new());
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let kind = e.file_type()?;
        if kind.is_dir() {
            continue;
        }
        let name = e.file_name();
        let shown = name.to_string_lossy();
        let picture = !shown.starts_with('.')
            && (globs.mime_of_name(&shown)).is_some_and(|m| m.starts_with("image/"));
        if picture && kind.is_file() {
            pictures.push(e.path());
        }
        files.push(name);
    }
    pictures.sort();
    Ok((pictures, files))
}

/// [`named_read`], waiting up to its deadline for a place while the window's other reads (its
/// thumbnails and columns) hold all of the drive's.
fn read_in_turn<T: Send + 'static>(
    path: &Path,
    call: impl FnOnce() -> io::Result<T> + Clone + Send + 'static,
) -> io::Result<T> {
    let until = Instant::now() + WITHIN;
    loop {
        match named_read(path, call.clone()) {
            Err(e) if budget_full(&e) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            read => return read,
        }
    }
}

/// The date each of `paths` was taken, each read under a deadline of its own. None once `stop` is
/// set.
pub(crate) fn dates(paths: Vec<PathBuf>, stop: &Arc<AtomicBool>) -> Option<io::Result<Vec<Photo>>> {
    bydate::read_all(paths, stop, |path| {
        let at = path.to_path_buf();
        read_in_turn(path, move || Ok(bydate::taken(&at)))
    })
}

/// The photos to sort with their dates, `picked` or else all in `dir`, and what is beside them.
/// Each read has its own deadline. None once `stop` is set.
fn read(
    dir: &Path,
    picked: Option<Vec<PathBuf>>,
    globs: Arc<MimeDb>,
    stop: &Arc<AtomicBool>,
) -> Option<io::Result<(Vec<Photo>, Beside)>> {
    let at = dir.to_path_buf();
    let (pictures, files) = match read_in_turn(dir, move || list(&at, &globs)) {
        Ok(listed) => listed,
        Err(e) => return Some(Err(e)),
    };
    let photos = match dates(picked.unwrap_or(pictures), stop)? {
        Ok(photos) => photos,
        Err(e) => return Some(Err(e)),
    };
    let mut in_way = BTreeSet::new();
    for name in bydate::folder_names(&photos) {
        let at = dir.join(&name);
        match read_in_turn(dir, move || Ok(bydate::in_way(&at))) {
            Ok(true) => in_way.insert(name),
            Ok(false) => continue,
            Err(e) => return Some(Err(e)),
        };
    }
    Some(Ok((photos, Beside { files, in_way })))
}

/// What each of `moves` would put over in its folder of `dir`.
fn clashes(dir: &Path, moves: &[(PathBuf, String)]) -> Vec<Option<Found>> {
    let mut out = vec![None; moves.len()];
    let subs: BTreeSet<&str> = moves.iter().map(|(_, s)| s.as_str()).collect();
    for sub in subs {
        // A folder yet to be made holds nothing to ask about.
        if std::fs::symlink_metadata(dir.join(sub)).is_err() {
            continue;
        }
        let at: Vec<usize> = (0..moves.len()).filter(|&i| moves[i].1 == sub).collect();
        let items = at
            .iter()
            .map(|&i| (moves[i].0.as_path(), DropOp::Move, false));
        for (&i, found) in at.iter().zip(replace::clashes(items, &dir.join(sub))) {
            out[i] = found;
        }
    }
    out
}

fn title() -> String {
    tr!("sort-photos-title")
}

impl Explorer {
    /// Whether several items of the folder shown are picked with a picture among them, or one
    /// folder of pictures.
    pub(crate) fn offers_sort_photos(&self) -> bool {
        self.photos_picked().is_some()
    }

    /// Whether the folder shown holds a picture to sort. Not while the Search field narrows it: a
    /// sort of the folder takes the photos out of view too.
    pub(crate) fn offers_sort_photos_here(&self) -> bool {
        self.narrow.applied.is_empty()
            && (self.sorted_folder()).is_some_and(|dir| self.items.iter().any(|it| sorts(it, dir)))
    }

    /// The folder shown. None under a search's results: a sort would leave out those of its
    /// subfolders.
    fn sorted_folder(&self) -> Option<&Path> {
        match &self.place {
            Place::Folder(dir) if self.search.shown().is_none() => Some(dir),
            _ => None,
        }
    }

    pub(crate) fn photos_picked(&self) -> Option<Photos> {
        let dir = self.sorted_folder()?;
        let items = self.selected_local()?;
        match &items[..] {
            [it] if it.is_dir && !it.is_link => {
                let place = Place::Folder(it.path.clone());
                crate::pane::is_pictures(&self.roots, &place).then(|| Photos::In(it.path.clone()))
            }
            [] | [_] => None,
            items => {
                let photos: Vec<_> = (items.iter())
                    .filter(|it| sorts(it, dir))
                    .map(|it| it.path.clone())
                    .collect();
                (!photos.is_empty()).then(|| Photos::Picked(dir.to_path_buf(), photos))
            }
        }
    }

    /// The photos picked, else all of the folder shown unless the Search field narrows it, never
    /// those of a folder picked in it. The focused Folders tree's menus leave the selection out.
    pub(crate) fn photos_here(&self) -> Option<Photos> {
        let dir = self.sorted_folder()?;
        let picked = (self.photos_picked())
            .filter(|p| matches!(p, Photos::Picked(..)) && self.focus != crate::Focus::Tree);
        let all = || Photos::In(dir.to_path_buf());
        picked.or_else(|| self.narrow.applied.is_empty().then(all))
    }

    /// Opens the dialog on `photos` and starts reading their dates.
    pub(crate) fn begin_sort_photos(&mut self, photos: Option<Photos>, ctx: &mut Ctx) -> Reply {
        let Some(photos) = photos else {
            return Reply::none();
        };
        if !self.dialogs.is_empty() {
            return Reply::none();
        }
        let (dir, picked) = match photos {
            Photos::Picked(dir, paths) => (dir, Some(paths)),
            Photos::In(dir) => (dir, None),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let form = self.built(sortbox::form(self.settings.sort_photos_by_month));
        let reply = self.raise(Dialog::SortPhotos(Box::new(SortPhotos {
            form,
            dir: dir.clone(),
            photos: Vec::new(),
            beside: Beside::default(),
            stop: stop.clone(),
        })));
        let globs = self.globs.clone();
        self.spawn_read_job(ctx, move || {
            let read = read(&dir, picked, globs, &stop);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match read {
                Some(read) => ex.photo_dates_read(&stop, read, ctx),
                None => Reply::none(),
            })
        });
        reply
    }

    /// The dates of the dialog `stop` belongs to; one closed meanwhile takes none.
    fn photo_dates_read(
        &mut self,
        stop: &Arc<AtomicBool>,
        read: io::Result<(Vec<Photo>, Beside)>,
        ctx: &mut Ctx,
    ) -> Reply {
        let Some(Dialog::SortPhotos(s)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        if !Arc::ptr_eq(&s.stop, stop) {
            return Reply::none();
        }
        match read {
            Ok((photos, beside)) => {
                (s.photos, s.beside) = (photos, beside);
                s.replan();
                Reply::redraw_all()
            }
            Err(e) => {
                self.take_up();
                self.message_box(&title(), reprisekit::ioerr::why(&e), ctx)
            }
        }
    }

    /// What the dialog's form answered.
    pub(crate) fn sort_photos_answered(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::SortPhotos(s)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        match out {
            form::Event::Changed(sortbox::YEAR | sortbox::MONTH) => {
                if !s.photos.is_empty() {
                    s.replan();
                }
                Reply::redraw()
            }
            form::Event::Cancel | form::Event::Pressed(sortbox::CANCEL) => self.dismiss_up(ctx),
            form::Event::Default | form::Event::Pressed(sortbox::OK) => {
                let (moves, dir) = (s.plan().moves, s.dir.clone());
                if moves.is_empty() {
                    return Reply::none();
                }
                let by_month = sortbox::by_month(&s.form);
                self.settings_dirty |= self.settings.sort_photos_by_month != by_month;
                self.settings.sort_photos_by_month = by_month;
                self.take_up();
                let at = dir.clone();
                let check = move || -> JobDone {
                    let found = clashes(&dir, &moves);
                    Box::new(move |ex, ctx| ex.sort_photos(dir, moves, found, ctx))
                };
                let sorting = self.check_put(&at, &title(), check, ctx);
                Reply::redraw_all().and(sorting)
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn sort_photos(
        &mut self,
        dir: PathBuf,
        moves: Vec<(PathBuf, String)>,
        found: Vec<Option<Found>>,
        ctx: &mut Ctx,
    ) -> Reply {
        let items = moves
            .into_iter()
            .map(|(src, sub)| PutItem {
                display_name: crate::fileops::file_label(&src),
                src,
                is_app: false,
                tell: None,
                op: DropOp::Move,
                shortcut: Box::new(|_| None),
                replace: None,
                sub: Some(sub),
            })
            .collect();
        let pending = Pending::Put(PendingPut::sorting(items, dir));
        self.ask_replace(pending, Asker::new(found), ctx)
    }
}

/// Whether `it` is a picture file of `dir` that a sort moves: a link stays, as it holds no photo.
fn sorts(it: &reprisefs::listing::Item, dir: &Path) -> bool {
    it.is_image() && !it.is_link && it.shortcut.is_none() && it.path.parent() == Some(dir)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::tests::{test_ctx, test_explorer, wake_until};
    use reprisefs::jobs::{PutEvent, PutJob};
    use reprisekit::controls::form::Control;
    use reprisekit::controls::replacebox;

    /// A JPEG of no picture whose Exif says it was taken at `date`.
    fn photo(date: &str) -> Vec<u8> {
        let tiff = [
            &b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0"[..],
            b"\0\x01\x90\x03\0\x02\0\0\0\x14\0\0\0\x2c\0\0\0\0",
            date.as_bytes(),
            b"\0",
        ]
        .concat();
        let seg = reprisefs::orient::exif_app1(&tiff).unwrap();
        reprisefs::orient::with_segment(&[0xff, 0xd8, 0xff, 0xda, 0, 2], &seg).unwrap()
    }

    /// Two photos of 2024, one of 2023, one without a date, a link to a photo and a text file.
    pub(crate) fn folder(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        std::fs::write(at("a.jpg"), photo("2024:07:15 20:05:00")).unwrap();
        std::fs::write(at("b.jpg"), photo("2024:12:31 23:59:59")).unwrap();
        std::fs::write(at("c.jpg"), photo("2023:01:01 00:00:00")).unwrap();
        std::fs::write(at("undated.jpg"), [0xff, 0xd8, 0xff, 0xda, 0, 2]).unwrap();
        std::fs::write(at("notes.txt"), "notes").unwrap();
        std::os::unix::fs::symlink(at("a.jpg"), at("link.jpg")).unwrap();
        let ex = opened(t.path(), ctx);
        (t, ex)
    }

    fn opened(dir: &Path, ctx: &mut Ctx) -> Explorer {
        let mut ex = test_explorer(Place::Folder(dir.into()), ctx);
        ex.globs = Arc::new(MimeDb::parse([
            "50:image/jpeg:*.jpg\n50:text/plain:*.txt\n",
        ]));
        ex.globs_landed = true;
        for it in &mut ex.items {
            let mime = match it.name.ends_with(".jpg") {
                true => "image/jpeg",
                false => "text/plain",
            };
            it.mime = Some(mime.into());
        }
        ex
    }

    fn pick(ex: &mut Explorer, names: &[&str]) {
        ex.sv.selection.set = (0..ex.items.len())
            .filter(|&i| names.contains(&ex.items[i].name.as_str()))
            .collect();
    }

    /// The dialog's rows once `cmd` has read the photos' dates; it is cancelled then.
    fn sorted_by(ex: &mut Explorer, cmd: Command, ctx: &mut Ctx) -> Vec<String> {
        ex.run(cmd, ctx);
        wake_until(ex, ctx, |ex| shown(ex).is_some_and(|r| !r.is_empty()));
        let rows = shown(ex).unwrap();
        ex.dialog_outcome(form::Event::Cancel, ctx);
        rows
    }

    fn shown(ex: &Explorer) -> Option<Vec<String>> {
        let Some(Dialog::SortPhotos(s)) = ex.dialog() else {
            return None;
        };
        let list = s.form.items.iter().find(|i| i.id == sortbox::FOLDERS)?;
        let Control::ListBox { list, .. } = &list.control else {
            return None;
        };
        let rows = list.items.iter().zip(&list.detail);
        Some(rows.map(|(n, d)| format!("{n}: {d}")).collect())
    }

    pub(crate) fn listed(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = (std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    const BEFORE: [&str; 6] = [
        "a.jpg",
        "b.jpg",
        "c.jpg",
        "link.jpg",
        "notes.txt",
        "undated.jpg",
    ];

    #[test]
    fn the_folders_photos_move_into_a_folder_a_month_and_one_undo_takes_folders_and_moves_back() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        assert!(ex.offers_sort_photos_here());
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(shown(&ex).unwrap(), ["2023: 1 photo", "2024: 2 photos"]);
        if let Some(Dialog::SortPhotos(s)) = ex.dialogs.up_mut() {
            s.form = sortbox::form(true);
        }
        ex.dialog_outcome(form::Event::Changed(sortbox::MONTH), &mut ctx);
        assert_eq!(
            shown(&ex).unwrap(),
            ["2023-01: 1 photo", "2024-07: 1 photo", "2024-12: 1 photo"]
        );
        assert_eq!(listed(t.path()), BEFORE, "nothing moves before Sort");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Move)
        });
        assert_eq!(
            listed(t.path()),
            [
                "2023-01",
                "2024-07",
                "2024-12",
                "link.jpg",
                "notes.txt",
                "undated.jpg"
            ]
        );
        assert_eq!(listed(&t.path().join("2024-12")), ["b.jpg"]);
        std::fs::write(t.path().join("2024-07/kept.txt"), "kept").unwrap();
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        let mut after = vec!["2024-07"];
        after.extend(BEFORE);
        assert_eq!(listed(t.path()), after, "a folder used since stays");
        assert_eq!(listed(&t.path().join("2024-07")), ["kept.txt"]);
        assert!(ex.dialog().is_none(), "and says nothing");
    }

    #[test]
    fn a_name_taken_in_its_folder_asks_and_keep_both_numbers_it() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        std::fs::create_dir(t.path().join("2024")).unwrap();
        std::fs::write(t.path().join("2024/b.jpg"), "other").unwrap();
        pick(&mut ex, &["a.jpg", "b.jpg"]);
        assert!(ex.offers_sort_photos());
        ex.run(Command::SortPhotos, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(shown(&ex).unwrap(), ["2024: 2 photos"], "the picked ones");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            matches!(ex.dialog(), Some(Dialog::Replace(_)))
        });
        let Some(Dialog::Replace(ask)) = ex.dialog() else {
            unreachable!("waited for above");
        };
        assert_eq!(ask.fields.folder.as_deref(), Some("2024"));
        assert!(
            t.path().join("a.jpg").exists(),
            "nothing moves before the answer"
        );
        ex.dialog_outcome(form::Event::Pressed(replacebox::KEEP_BOTH), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Move)
        });
        let names = listed(&t.path().join("2024"));
        assert_eq!(names, ["a.jpg", "b (2).jpg", "b.jpg"]);
        let there = std::fs::read(t.path().join("2024/b.jpg")).unwrap();
        assert_eq!(there, b"other");
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert_eq!(
            listed(&t.path().join("2024")),
            ["b.jpg"],
            "a folder there before stays"
        );
    }

    #[test]
    fn photos_picked_with_other_files_sort_and_a_lone_pick_leaves_the_sort_to_the_folder() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        let mut sorted = |names: &[&str], focus| {
            ex.focus = focus;
            pick(&mut ex, names);
            let offered = ex.offers_sort_photos();
            (
                offered,
                sorted_by(&mut ex, Command::SortPhotosHere, &mut ctx),
            )
        };
        let all = vec!["2023: 1 photo".to_string(), "2024: 2 photos".to_string()];
        let (view, tree) = (crate::Focus::View, crate::Focus::Tree);
        let mixed = ["b.jpg", "link.jpg", "notes.txt"];
        assert_eq!(sorted(&mixed, view), (true, vec!["2024: 1 photo".into()]));
        assert_eq!(sorted(&mixed, tree).1, all, "the tree has the keyboard");
        assert_eq!(
            sorted(&["link.jpg", "notes.txt"], view),
            (false, all.clone())
        );
        assert_eq!(sorted(&["b.jpg"], view), (false, all));
    }

    #[test]
    fn with_a_folder_picked_its_own_menu_sorts_it_and_the_others_the_folder_shown() {
        let mut ctx = test_ctx();
        let (t, _) = folder(&mut ctx);
        let holiday = t.path().join("Holiday");
        std::fs::create_dir(&holiday).unwrap();
        std::fs::write(holiday.join("d.jpg"), photo("2022:08:01 12:00:00")).unwrap();
        let mut ex = opened(t.path(), &mut ctx);
        ex.roots.pictures = vec![t.path().into()];
        pick(&mut ex, &["Holiday"]);
        assert!(ex.offers_sort_photos() && ex.offers_sort_photos_here());
        assert_eq!(
            sorted_by(&mut ex, Command::SortPhotos, &mut ctx),
            ["2022: 1 photo"]
        );
        assert_eq!(
            sorted_by(&mut ex, Command::SortPhotosHere, &mut ctx),
            ["2023: 1 photo", "2024: 2 photos"]
        );
    }

    #[test]
    fn a_searchs_results_offer_no_sort() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        ex.search_run = |q, _| Some(vec![q.root.join("a.jpg"), q.root.join("b.jpg")]);
        ex.search_in_place("jpg".into(), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
        assert_eq!(ex.items.len(), 2);
        for it in &mut ex.items {
            it.mime = Some("image/jpeg".into());
        }
        pick(&mut ex, &["a.jpg", "b.jpg"]);
        assert!(!ex.offers_sort_photos() && !ex.offers_sort_photos_here());
        for cmd in [Command::SortPhotos, Command::SortPhotosHere] {
            ex.run(cmd, &mut ctx);
            assert!(ex.dialog().is_none());
        }
    }

    #[test]
    fn a_folder_the_search_field_narrows_sorts_only_the_photos_picked() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        ex.narrow.applied = "a".into();
        assert!(!ex.offers_sort_photos_here());
        ex.run(Command::SortPhotosHere, &mut ctx);
        assert!(ex.dialog().is_none(), "nothing is picked");
        pick(&mut ex, &["b.jpg", "c.jpg"]);
        assert!(ex.offers_sort_photos());
        assert_eq!(
            sorted_by(&mut ex, Command::SortPhotos, &mut ctx),
            ["2023: 1 photo", "2024: 1 photo"]
        );
    }

    #[test]
    fn the_dialog_opens_on_the_choice_last_sorted_by() {
        let mut ctx = test_ctx();
        let (_t, mut ex) = folder(&mut ctx);
        let mut by_month_then = |out| {
            ex.run(Command::SortPhotosHere, &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| {
                shown(ex).is_some_and(|r| !r.is_empty())
            });
            let Some(Dialog::SortPhotos(s)) = ex.dialogs.up_mut() else {
                panic!("the dialog is up");
            };
            let opened = sortbox::by_month(&s.form);
            s.form = sortbox::form(true);
            ex.dialog_outcome(out, &mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
            (opened, ex.settings_dirty)
        };
        assert_eq!(by_month_then(form::Event::Cancel), (false, false));
        assert_eq!(by_month_then(form::Event::Default), (false, true));
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        ex.run(Command::SortPhotosHere, &mut ctx);
        let Some(Dialog::SortPhotos(s)) = ex.dialog() else {
            panic!("the dialog is up");
        };
        assert!(sortbox::by_month(&s.form));
    }

    #[test]
    fn a_file_with_a_folders_name_keeps_its_photos_here_and_the_dialog_says_so() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        std::fs::write(t.path().join("2024"), "a file").unwrap();
        std::fs::write(t.path().join("c.xmp"), "edits").unwrap();
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        assert_eq!(
            shown(&ex).unwrap(),
            ["2023: 1 photo", "2024: 2 stay, name in use"]
        );
        let Some(Dialog::SortPhotos(s)) = ex.dialog() else {
            panic!("the dialog is up");
        };
        assert_eq!(s.plan().companions, 1, "c.xmp");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Move)
        });
        assert_eq!(listed(&t.path().join("2023")), ["c.jpg"]);
        assert!(t.path().join("a.jpg").exists() && t.path().join("c.xmp").exists());
    }

    #[test]
    fn a_read_waits_for_a_place_while_others_hold_all_of_the_drives() {
        let t = tempfile::tempdir().unwrap();
        let open = Arc::new(AtomicBool::new(false));
        let mut held = Vec::new();
        loop {
            let (dir, open) = (t.path().to_path_buf(), open.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            held.push(std::thread::spawn(move || {
                let read = named_read(&dir, move || {
                    let _ = tx.send(());
                    while !open.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Ok(())
                });
                read.is_err_and(|e| budget_full(&e))
            }));
            // Refused untried: every place is taken.
            if rx.recv().is_err() {
                break;
            }
        }
        let release = open.clone();
        let later = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            release.store(true, Ordering::Relaxed);
        });
        assert_eq!(read_in_turn(t.path(), || Ok(7)).unwrap(), 7);
        later.join().unwrap();
        let refused = held.into_iter().map(|h| h.join().unwrap());
        assert_eq!(refused.filter(|&r| r).count(), 1);
    }

    #[test]
    fn a_close_waits_for_the_sorts_check() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        ex.run(Command::SortPhotosHere, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            shown(ex).is_some_and(|r| !r.is_empty())
        });
        let gate = Arc::new(std::sync::RwLock::new(()));
        let shut = gate.write().unwrap();
        ex.held = Some(gate.clone());
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        assert!(ex.busy(), "a close waits for the check");
        drop(shut);
        ex.held = None;
        wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
        assert_eq!(listed(&t.path().join("2024")), ["a.jpg", "b.jpg"]);
    }

    /// A drive that answered after its job was given up: the folder made for the photo is in the
    /// Undo beside its move.
    #[test]
    fn a_photo_that_lands_late_brings_its_folder_into_the_undo() {
        let mut ctx = test_ctx();
        let (t, mut ex) = folder(&mut ctx);
        let (src, sub) = (t.path().join("late.jpg"), t.path().join("2022"));
        let item = PutItem {
            src: src.clone(),
            display_name: "late.jpg".into(),
            is_app: false,
            tell: None,
            op: DropOp::Move,
            shortcut: Box::new(|_| None),
            replace: None,
            sub: Some("elsewhere".into()),
        };
        let pending = PendingPut::sorting(vec![item], t.path().into());
        let ops = pending.ops();
        ex.start_put(pending, ops, &ctx);
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("late.jpg"), "late").unwrap();
        let id = |p: &Path| reprisefs::undo::file_id(p);
        let events = vec![
            PutEvent::Finished,
            PutEvent::Made {
                sub: "2022".into(),
                id: id(&sub).unwrap(),
            },
            PutEvent::Landed {
                index: 0,
                landed: "2022/late.jpg".into(),
                id: id(&sub.join("late.jpg")),
                copied: None,
                replaced: false,
                overtaken: false,
                unlisted: Default::default(),
                left: Default::default(),
                relinked: Default::default(),
            },
        ];
        ex.put.as_mut().unwrap().job = PutJob::replaying(1, events);
        ex.poll_put(&mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| {
            ex.undo == Some(reprisefs::undo::Label::Move)
        });
        ex.take_up();
        ex.run(Command::Undo, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.undo.is_none() && !ex.busy());
        assert!(src.exists() && !sub.exists());
    }
}
