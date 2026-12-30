//! The File menu, Copy To and Paste From, the save prompt before a picture with changes is let go,
//! and the Open and Save As dialogs as Paint runs them.

use super::*;
use crate::file::Said;
use crate::saving::{aside, ended, one_file};
use repriseapp::filedlg::Driven;
use repriseapp::saveas;
use reprisefs::archivecopy::{ZipOrigin, zip_origin};
use reprisefs::names;
use reprisefs::pictures::is_picture;
use reprisefs::stillfile::{Coded, PngLevel, Still};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisexdg::worker::Answer;
use std::path::Path;

/// Quick to write when Paint is ending.
pub(crate) const RECOVERY: Still = Still::Png(PngLevel::Fast);

/// What a worker encodes a picture with.
pub(crate) type Encoder = fn(&Bitmap, &Still, Option<&[u8]>) -> Result<Coded, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Dest {
    File(PathBuf, After),
    /// Copy To's file, written with this selection instead of the picture.
    Copy(PathBuf, Bitmap),
    /// The zip it came out of, then `Then` once that lands.
    Zip(Option<Then>),
}

impl Dest {
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Dest::File(path, _) | Dest::Copy(path, _) => Some(path),
            Dest::Zip(_) => None,
        }
    }
}

/// What follows once a save's file landed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum After {
    Then(Option<Then>),
    /// Save As's file: the picture takes its name, Save As closes and what waited on it runs.
    SaveAs,
}

#[derive(Clone, Copy)]
pub(crate) enum Load {
    /// Shown in place of the picture.
    Open,
    /// Afloat on the picture.
    Paste,
    /// Shown as the unsaved Untitled picture a recovery file holds.
    Recovered,
}

/// A picture being read on a thread of its own, which holds nothing: Cancel drops it.
pub(crate) struct Loading {
    job: Answer<Result<Loaded, String>>,
    path: PathBuf,
    what: Load,
}

pub(crate) struct Loaded {
    pub(crate) doc: Doc,
    pub(crate) stamp: Option<Stamp>,
    /// What [`reprisefs::recovery::beside`] says of the file.
    pub(crate) beside: Option<PathBuf>,
    pub(crate) zip: Option<ZipOrigin>,
}

impl Loaded {
    /// A picture alone.
    fn afloat(img: Bitmap) -> Loaded {
        Loaded { doc: Doc::new(img), stamp: None, beside: None, zip: None }
    }
}

fn read(path: &Path, what: Load) -> Result<Loaded, String> {
    if let Load::Paste = what {
        return Ok(Loaded::afloat(file::load(path)?));
    }
    if let Load::Recovered = what {
        let doc = file::recovered(path)?;
        return Ok(Loaded { doc, stamp: None, beside: None, zip: None });
    }
    let (doc, stamp) = file::open(path)?;
    let copy = path.to_path_buf();
    // The zip may lie on a share that no longer answers: its copy opens without it.
    let zip = aside(move || zip_origin(&copy)).flatten();
    Ok(Loaded { doc, stamp, beside: reprisefs::recovery::beside(path), zip })
}

fn default_dir() -> PathBuf {
    reprisefs::places::dialog_start("PICTURES", "Pictures")
}

impl Paint {
    fn dialog_at(&mut self, fields: Fields) -> FileDlg {
        let start = (self.path.as_deref()).and_then(reprisefs::archivecopy::dialog_folder);
        self.dialog_in(start.as_deref(), fields)
    }

    fn dialog_in(&mut self, start: Option<&Path>, fields: Fields) -> FileDlg {
        let u = repriseapp::start_forms().text;
        (self.host).open_at(start, default_dir, fields, u)
    }

    pub(crate) fn open_dialog_files(&mut self) -> Reply {
        let fields = self.picture_fields(tr!("title-open"));
        self.open = Some((self.dialog_at(fields), false));
        Reply::redraw_all()
    }

    pub(crate) fn open_dialog_in(&mut self, dir: &Path) {
        let fields = self.picture_fields(tr!("title-open"));
        self.open = Some((self.dialog_in(Some(dir), fields), false));
    }

    /// The pick floats on the picture as a paste does.
    pub(crate) fn paste_from_dialog(&mut self) {
        let fields = self.picture_fields(tr!("title-paste-from"));
        self.open = Some((self.dialog_at(fields), true));
    }

    fn picture_fields(&self, title: String) -> Fields {
        Fields {
            title,
            accept_label: reprisekit::kit_tr!("open"),
            mode: DlgMode::Open,
            filters: vec![
                tr!("filter-pictures"),
                saveas::filter(&Still::Png(PngLevel::Default)),
                saveas::filter(&Still::Jpg(self.quality)),
                saveas::filter(&Still::Bmp),
                reprisekit::kit_tr!("filter-all-files"),
            ],
        }
    }

    pub(crate) fn saveas_dialog(&mut self) -> Reply {
        self.commit_text();
        self.doc.finish();
        let mut dlg = self.dialog_at(Fields {
            title: reprisekit::kit_tr!("save-as"),
            accept_label: tr!("menu-save"),
            mode: DlgMode::Save,
            filters: saveas::filters(),
        });
        saveas::add_quality_row(&mut dlg, self.quality);
        let untitled = || PathBuf::from(format!("{}.png", tr!("untitled")));
        let path = self.path.clone().unwrap_or_else(untitled);
        saveas::start_on(&mut dlg, &path, self.quality);
        self.saveas = Some((dlg, None));
        Reply::redraw_all()
    }

    /// Save As for the selection as it is now; the picture keeps its name and its changes.
    pub(crate) fn copy_to_dialog(&mut self) {
        let Some(pic) = self.doc.selected() else {
            return;
        };
        let mut dlg = self.dialog_at(Fields {
            title: tr!("title-copy-to"),
            accept_label: tr!("menu-save"),
            mode: DlgMode::Save,
            filters: saveas::filters(),
        });
        saveas::add_quality_row(&mut dlg, self.quality);
        self.saveas = Some((dlg, Some(pic)));
    }

    /// Edits, an open step, or text in the Text tool's box.
    pub(crate) fn unsaved_now(&self) -> bool {
        self.doc.dirty || self.doc.in_step() || !self.text.is_empty()
    }

    /// The folder tells the picture from another of its name.
    pub(crate) fn holds_log_off(&self) -> Option<String> {
        if self.saving.is_some() || self.zip_save.running() || !self.late.is_empty() {
            return Some(reprisekit::kit_tr!("picture-saving"));
        }
        if self.unsaved_now() {
            let kept = if self.kept_as_shown() { "yes" } else { "no" };
            let folder = self.path.as_deref().map(reprisefs::launcher::folder_name);
            return Some(match folder.filter(|f| !f.is_empty()) {
                Some(f) => tr!("logout-unsaved-in", kept = kept, folder = f),
                None => tr!("logout-unsaved", kept = kept),
            });
        }
        if self.save_unread() {
            return Some(reprisekit::kit_tr!("picture-save-unread"));
        }
        self.prompt.iter().find_map(|(_, p)| match p {
            Prompt::Recovered(file) if self.lasts(file) => {
                Some(tr!("logout-recovered", name = recovered_name(file)))
            }
            _ => None,
        })
    }

    fn lasts(&self, file: &Path) -> bool {
        self.claims.iter().any(|c| c.path() == file && c.lasts())
    }

    /// No step or text is open, which only [`Paint::rescue`] may end.
    fn at_rest(&self) -> bool {
        !self.doc.in_step() && self.text.is_empty()
    }

    fn kept_as_shown(&self) -> bool {
        self.at_rest()
            && self.rescued_at == Some((self.doc.edits(), true))
            && self.rescued.as_deref().is_some_and(|file| self.lasts(file))
    }

    /// Once for each picture: a write that failed would hold up the window at every question. Work
    /// that goes beside its document never counts as kept.
    pub(crate) fn keep_for_end(&mut self) {
        let tried = self.rescued_at.is_some_and(|(edits, _)| edits == self.doc.edits());
        if !self.doc.dirty || !self.at_rest() || tried || self.beside.is_some() {
            return;
        }
        let kept = self.write_rescued();
        self.rescued_at = Some((self.doc.edits(), kept.is_some()));
        if let Some(kept) = kept {
            self.rescued = Some(kept.path().to_path_buf());
            self.claims.retain(|c| *c != kept);
            self.claims.push(kept);
        }
    }

    pub(crate) fn save_unread(&self) -> bool {
        self.prompt.iter().any(|(_, p)| *p == Prompt::NotSaved)
    }

    /// Runs `then` once the changes are saved or let go. Open closes when it asks, since the
    /// prompt's Yes may open Save As.
    pub(crate) fn confirm(&mut self, then: Then) -> Reply {
        self.discarding = None;
        self.commit_text();
        self.doc.finish();
        if !self.doc.dirty {
            return self.run(then);
        }
        self.open = None;
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let doc = (self.path.as_deref()).and_then(name).unwrap_or_else(|| tr!("untitled"));
        // For a copy out of a zip that Paint saves, the Yes also updates the zip, so the save asks
        // nothing more.
        let into_zip = self.zip_entry.as_ref().filter(|_| self.writable().is_some());
        let text = match into_zip.and_then(|(entry, _)| name(&entry.zip)) {
            Some(zip) => reprisekit::kit_tr!(
                "save-changes-archive",
                kind = "picture",
                name = doc,
                archive = zip
            ),
            None => reprisekit::kit_tr!("save-changes", kind = "picture", name = doc),
        };
        self.ask(
            text,
            vec![
                reprisekit::kit_tr!("yes"),
                reprisekit::kit_tr!("no"),
                reprisekit::kit_tr!("cancel"),
            ],
            0,
            Prompt::SaveChanges(then),
        );
        Reply::redraw_all()
    }

    /// Shows `doc` with the colours and tool options picked before, as Untitled.
    pub(crate) fn show(&mut self, doc: Doc) {
        let old = std::mem::replace(&mut self.doc, doc);
        self.doc.primary = old.primary;
        self.doc.secondary = old.secondary;
        self.doc.opts = old.opts;
        self.path = None;
        self.stamp = None;
        self.beside = None;
        self.rescued_at = None;
        self.zip_entry = None;
        self.locked_zip = None;
        self.scroll.across.top = 0;
        self.scroll.down.top = 0;
        self.fit = true;
    }

    fn run(&mut self, then: Then) -> Reply {
        match then {
            Then::New => {
                let blank = Bitmap::new(NEW_SIZE.0, NEW_SIZE.1, WHITE);
                self.show(Doc::new(blank));
                Reply::redraw_all()
            }
            Then::Open => self.open_dialog_files(),
            Then::Pick(path) => self.open_picked(path),
            Then::Quit => self.quit(),
            Then::Background => self.file_to_background(),
            Then::Scan => {
                self.open_dialog(dialogs::Kind::Scan);
                Reply::redraw_all()
            }
        }
    }

    pub(crate) fn answered(&mut self, what: Prompt, answer: Option<usize>) -> Reply {
        match (what, answer) {
            (Prompt::SaveChanges(then), Some(0)) => {
                self.agree_to_zip();
                let Some((path, how)) = self.writable() else {
                    self.after_save = Some(then);
                    return self.saveas_dialog();
                };
                self.save_own(path, how, Some(then))
            }
            (Prompt::SaveChanges(then), Some(1)) => {
                self.doc.finish();
                match then {
                    Then::Open | Then::Pick(_) | Then::Scan => {
                        self.discarding = Some(self.doc.edits())
                    }
                    Then::Background => {}
                    _ => {
                        self.doc.dirty = false;
                        self.forget_rescued();
                    }
                }
                self.run(then)
            }
            (Prompt::Overwrite(path, how), Some(0)) => self.saveas_write(path, how, false),
            (Prompt::Loses(how, to), Some(0)) => {
                self.doc.untold = None;
                self.start_save(how, to, false)
            }
            (Prompt::Changed(how, to, seen), Some(0)) => {
                self.stamp = Some(seen.into());
                self.start_save(how, to, false)
            }
            (Prompt::Changed(..), _) => {
                self.after_save = None;
                Reply::redraw_all()
            }
            (Prompt::EntryChanged(now, then), Some(0)) => {
                if let Some((entry, _)) = &mut self.zip_entry {
                    entry.seen = now;
                }
                self.answered(Prompt::Update(then), Some(0))
            }
            (Prompt::ReadOnly(then), Some(0)) | (Prompt::Update(then), Some(1)) => {
                self.after_save = then;
                self.saveas_dialog()
            }
            (Prompt::Update(then), Some(0)) => {
                self.agree_to_zip();
                match self.writable() {
                    Some((path, how)) => self.save_own(path, how, then),
                    None => Reply::redraw_all(),
                }
            }
            (Prompt::SaveForBackground, Some(0)) => {
                self.after_save = Some(Then::Background);
                self.saveas_dialog()
            }
            (Prompt::SmallBackground(path), Some(pick @ (0 | 1))) => {
                self.background_on(&path, pick == 0)
            }
            (Prompt::Recovered(file), answer) => self.recovered_answered(file, answer),
            (Prompt::Working, _) => {
                self.stop_working();
                Reply::redraw_all()
            }
            _ => Reply::redraw_all(),
        }
    }

    /// Through Save As for an untitled picture or a type Paint does not save.
    pub(crate) fn save(&mut self) -> Reply {
        self.commit_text();
        self.doc.finish();
        if let Some((path, how)) = self.writable() {
            return self.save_own(path, how, None);
        }
        self.saveas_dialog()
    }

    /// Over the picture's own file, then runs `then`. A copy out of a zip asks to update the zip
    /// instead, or once agreed to updates it.
    fn save_own(&mut self, path: PathBuf, how: Still, then: Option<Then>) -> Reply {
        let zip = match &self.zip_entry {
            None => return self.start_save(how, Dest::File(path, After::Then(then)), false),
            Some((_, true)) => return self.start_save(how, Dest::Zip(then), false),
            Some((entry, false)) => &entry.zip,
        };
        let text = tr!("update-archive", name = names::of(&path), archive = names::of(zip));
        let buttons = vec![
            reprisekit::kit_tr!("yes"),
            reprisekit::kit_tr!("no"),
            reprisekit::kit_tr!("cancel"),
        ];
        self.ask(text, buttons, 0, Prompt::Update(then));
        Reply::redraw_all()
    }

    /// None for a GIF, WebP or TIFF, which goes through Save As.
    fn writable(&self) -> Option<(PathBuf, Still)> {
        let path = self.path.clone()?;
        saveas::still_of(&path, self.quality).map(|how| (path, how))
    }

    fn agree_to_zip(&mut self) {
        if let Some((_, agreed)) = &mut self.zip_entry {
            *agreed = true;
        }
    }

    /// Writes `bytes` into the picture's zip, then over its copy. The windows take no input until
    /// the job ends ([`Paint::zip_saved`]), and `then` runs once it did.
    pub(crate) fn update_zip(&mut self, bytes: Vec<u8>, then: Option<Then>) {
        let (Some((path, _)), Some((entry, _))) = (self.writable(), self.zip_entry.clone()) else {
            return;
        };
        let names = (names::of(&path), names::of(&entry.zip));
        let undo = match cfg!(test) {
            true => reprisefs::undo::SharedUndo::default(),
            false => reprisefs::undo::SharedUndo::session(),
        };
        self.zip_writes = Some(Sum::of(&bytes));
        let job = reprisefs::extract::ArchiveJob::update_entry(
            entry,
            bytes,
            Some(path),
            undo,
            repriseapp::waker().waking(),
        );
        let kind = reprisekit::controls::copyprogress::Kind::Compress;
        if self.zip_save.start(job, kind, names) {
            self.zip_then = then;
        }
    }

    /// A failure raises its box; it and a Cancel drop what waited on the save.
    pub(crate) fn zip_saved(&mut self, ended: repriseapp::jobbox::Ended) -> Reply {
        use repriseapp::jobbox::Ended;
        let then = self.zip_then.take();
        match ended {
            Ended::Done => {
                if let Some((entry, _)) = &mut self.zip_entry {
                    entry.seen = self.zip_writes.take();
                }
                self.doc.dirty = false;
                self.doc.untold = None;
                self.stamp = self.path.as_deref().and_then(Stamp::of);
                self.forget_rescued();
                self.saved(then)
            }
            Ended::Failed(text) => {
                log::warn!("update a zip: {text}");
                self.save_refused(text);
                Reply::redraw_all()
            }
            Ended::Changed(now) => {
                let name = self.path.as_deref().map(names::of).unwrap_or_default();
                let text = match now {
                    Some(_) => reprisekit::kit_tr!("changed-on-disk", name = name),
                    None => reprisekit::kit_tr!("gone-from-disk", name = name),
                };
                self.ask_to_lose(text, Prompt::EntryChanged(now, then));
                Reply::redraw_all()
            }
            Ended::Cancelled => Reply::redraw_all(),
        }
    }

    /// Runs `then`. When the file lacks its color profile, Exif or text and nothing asked, a box
    /// says so first, and Paint does not quit under it.
    pub(crate) fn saved(&mut self, then: Option<Then>) -> Reply {
        let refused = std::mem::take(&mut self.profile_refused);
        let (exif, text) = std::mem::take(&mut self.left_out);
        let said = [
            refused.then(|| tr!("saved-without-profile")),
            exif.map(|why| tr!("saved-without-exif", why = why)),
            (text != Default::default()).then(|| tr!("saved-without-text", text = text.key())),
        ];
        let said: Vec<String> = said.into_iter().flatten().collect();
        let boxed = !said.is_empty();
        if boxed {
            self.error(said.join("\n\n"));
        }
        match then {
            Some(Then::Quit) if boxed => Reply::redraw_all(),
            Some(then) => self.run(then),
            None => Reply::redraw_all(),
        }
    }

    /// Its JPEG quality is kept for the next save.
    pub(crate) fn close_saveas(&mut self) {
        if let Some(q) = self.saveas.take().and_then(|(dlg, _)| saveas::quality(&dlg)) {
            self.quality = q;
        }
    }

    /// The background shows a file, so unsaved changes ask first, and their No sets it as it is on
    /// disk.
    pub(crate) fn set_background(&mut self) -> Reply {
        let shows = |p: &PathBuf| is_picture(p) || self.writable().is_some();
        if self.path.as_ref().is_some_and(shows) {
            return self.confirm(Then::Background);
        }
        self.commit_text();
        self.doc.finish();
        let buttons = vec![reprisekit::kit_tr!("ok"), reprisekit::kit_tr!("cancel")];
        self.ask(tr!("background-save-first"), buttons, 0, Prompt::SaveForBackground);
        Reply::redraw_all()
    }

    /// The picture's file, whose size may differ from that of a picture with changes.
    fn file_to_background(&mut self) -> Reply {
        use repriseconf::wallpaper::{enlarges, small_buttons, small_text};
        let Some(path) = self.path.clone() else {
            return Reply::redraw_all();
        };
        let file = path.clone();
        let size = aside(move || reprisefs::media::picture(&file)?.dimensions).flatten();
        if let Some((size, screen)) = size.zip(self.screen)
            && enlarges(&self.config, size, screen)
        {
            let buttons = small_buttons().to_vec();
            self.ask(small_text(), buttons, 0, Prompt::SmallBackground(path));
            return Reply::redraw_all();
        }
        self.background_on(&path, false)
    }

    /// `centered` at its own size, else placed as the background is.
    fn background_on(&mut self, path: &Path, centered: bool) -> Reply {
        use repriseconf::wallpaper::{Screens, Seen, center_background, set_background};
        let seen = Seen::told(reprisebus::tray::desktop_shown());
        let (config, gate) = (&self.config, Default::default());
        let set = match centered {
            true => center_background(config, path, &Screens::Desktop, &seen, &gate),
            false => set_background(config, path, &Screens::Desktop, &seen, &gate),
        };
        if let Err(e) = set {
            log::warn!("background {}: {e}", path.display());
            self.error(tr!("background-failed", error = e));
        }
        Reply::redraw_all()
    }

    pub(crate) fn rescue(&mut self) {
        self.commit_text();
        self.doc.finish();
        if self.doc.dirty
            && let Some(kept) = self.write_rescued()
        {
            log::error!("unsaved picture kept in {}", kept.path().display());
        }
    }

    /// As a PNG, over the recovery file the picture has.
    fn write_rescued(&self) -> Option<Claim> {
        let dir = self.rescue_dir.as_deref()?;
        let stem = (self.path.as_deref())
            .and_then(Path::file_stem)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("untitled"));
        let said = Said::of(&self.doc);
        let coded = file::encode_with(&self.doc.img, &RECOVERY, &said, file::encode);
        let held = (self.rescued.as_deref())
            .and_then(|file| self.claims.iter().find(|c| c.path() == file));
        let kept = coded.and_then(|coded| {
            let (beside, ext) = (self.beside.as_deref(), RECOVERY.extension());
            reprisefs::recovery::keep(dir, beside, &stem, ext, &coded.bytes, None, held)
                .map_err(|e| reprisekit::ioerr::why(&e))
        });
        kept.inspect_err(|e| {
            log::error!("cannot keep the unsaved picture in {}: {e}", dir.display())
        })
        .ok()
    }

    /// One question at a time for each file no other Paint holds, claimed while it is asked about.
    /// Past [`state::HOME_WAIT`] they are offered at the next start.
    pub(crate) fn offer_recovered(&mut self) {
        let Some(dir) = self.rescue_dir.clone() else {
            return;
        };
        let found = move || reprisefs::recovery::claim_found(&dir, RECOVERY.extension());
        let claims = self.home().ask(state::HOME_WAIT, found).unwrap_or_else(|| {
            log::warn!("the recovery dir does not answer; its files are offered at the next start");
            Vec::new()
        });
        let files: Vec<PathBuf> = claims.iter().map(|c| c.path().to_path_buf()).collect();
        self.claims.extend(claims);
        let count = files.len();
        for (i, file) in files.into_iter().enumerate() {
            let (name, index) = (recovered_name(&file), i + 1);
            self.ask(
                tr!("recovered", name = name, index = index, count = count),
                vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                0,
                Prompt::Recovered(file),
            );
        }
    }

    /// Yes opens the picture as an unsaved Untitled one and offers no more files; No sends the file
    /// to the Recycle Bin and offers the next. Closing the question keeps the files for the next
    /// start.
    pub(crate) fn recovered_answered(&mut self, file: PathBuf, answer: Option<usize>) -> Reply {
        match answer {
            Some(0) => {
                self.prompt.withdraw(|p| matches!(p, Prompt::Recovered(_)));
                self.claims.retain(|c| c.path() == file);
                if let Some(read) = self.load(&file, Load::Recovered) {
                    self.opened(file, read, true);
                }
            }
            Some(_) => {
                let name = reprisefs::recovery::binned_name(&file, &tr!("untitled"));
                let binned = tr!("recycled-name", name = name);
                if let Err(e) = reprisefs::recovery::recycle(&file, &binned) {
                    let name = recovered_name(&file);
                    self.error(tr!(
                        "recycle-failed",
                        name = name,
                        error = reprisekit::ioerr::why(&e)
                    ));
                }
                self.claims.retain(|c| c.path() != file);
            }
            None => {
                self.prompt.withdraw(|p| matches!(p, Prompt::Recovered(_)));
                self.claims.clear();
            }
        }
        Reply::redraw_all()
    }

    /// As an unsaved Untitled picture.
    fn show_rescued(&mut self, doc: Doc, file: PathBuf) {
        self.show(doc);
        self.doc.dirty = true;
        let claim = self.claims.iter().find(|c| c.path() == file);
        self.beside = claim.and_then(Claim::beside);
        self.rescued = Some(file);
        self.rescued_at = Some((self.doc.edits(), true));
    }

    pub(crate) fn forget_rescued(&mut self) {
        if let Some(file) = self.rescued.take() {
            if let Err(e) = reprisefs::recovery::remove(&file) {
                log::warn!("remove {}: {e}", file.display());
            }
            self.claims.retain(|c| c.path() != file);
        }
    }

    pub(crate) fn open_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some((dlg, _)) = self.open.as_mut() else {
            return Reply::none();
        };
        let driven = (self.host).drive(dlg, &ev, ctx);
        self.open_driven(driven, ctx)
    }

    /// A pick asks to save first when the picture has changes no No stands for (a paste answered
    /// late ends the No); Paste From's pick floats on the picture instead.
    pub(crate) fn open_driven(&mut self, driven: Driven, ctx: &Ctx) -> Reply {
        match driven {
            Driven::Reply(r) => *r,
            Driven::Picked(path) if matches!(self.open, Some((_, true))) => {
                self.paste_picked(&path, ctx)
            }
            Driven::Picked(path) => {
                self.commit_text();
                self.doc.finish();
                if self.discarding == Some(self.doc.edits()) {
                    return self.open_picked(path);
                }
                self.confirm(Then::Pick(path))
            }
            Driven::Cancelled => {
                self.open = None;
                self.discarding = None;
                Reply::redraw_all()
            }
        }
    }

    pub(crate) fn paste_picked(&mut self, path: &Path, ctx: &Ctx) -> Reply {
        if let Some(read) = self.load(path, Load::Paste) {
            self.paste_read(path, read, ctx);
        }
        Reply::redraw_all()
    }

    /// A web page's picture, called `name` there, afloat as a pasted one. Paint decodes none of it
    /// itself.
    pub(crate) fn paste_dropped(&mut self, name: &str, bytes: Arc<[u8]>, ctx: &Ctx) {
        let (name, confined) = (Path::new(name), Arc::clone(&self.confined));
        let read = move || Ok(Loaded::afloat(file::decode_with(&confined, &bytes)?));
        if let Some(read) = self.load_by(name, Load::Paste, read) {
            self.paste_read(name, read, ctx);
        }
    }

    fn paste_read(&mut self, path: &Path, read: Result<Loaded, String>, ctx: &Ctx) {
        match read {
            Ok(read) => {
                if self.paste_picture(read.doc.img, ctx) {
                    self.open = None;
                }
            }
            Err(why) => self.open_failed(path, why),
        }
    }

    pub(crate) fn open_picked(&mut self, path: PathBuf) -> Reply {
        if let Some(read) = self.load(&path, Load::Open) {
            self.opened(path, read, false);
        }
        Reply::redraw_all()
    }

    /// Reads the picture at `path`. None while the read is still out: its box is up, and it lands
    /// on a wake ([`Paint::load_woke`]).
    fn load(&mut self, path: &Path, what: Load) -> Option<Result<Loaded, String>> {
        let from = path.to_path_buf();
        self.load_by(path, what, move || read(&from, what))
    }

    fn load_by(
        &mut self,
        path: &Path,
        what: Load,
        read: impl FnOnce() -> Result<Loaded, String> + Send + 'static,
    ) -> Option<Result<Loaded, String>> {
        let (job, done) = self.job(read);
        if let Some(read) = done {
            return Some(read.unwrap_or_else(|| Err(tr!("unreadable"))));
        }
        self.working(tr!("opening", name = names::of(path)));
        self.loading = Some(Loading { job, path: path.to_path_buf(), what });
        None
    }

    /// On `Event::Wake`; None while the read is still out.
    pub(crate) fn load_woke(&mut self, ctx: &Ctx) -> Option<Reply> {
        let read = ended(&self.loading.as_ref()?.job)?;
        let read = read.unwrap_or_else(|| Err(tr!("unreadable")));
        let Loading { path, what, .. } = self.loading.take()?;
        self.prompt.withdraw(|p| *p == Prompt::Working);
        match what {
            Load::Open => self.opened(path, read, false),
            Load::Paste => self.paste_read(&path, read, ctx),
            Load::Recovered => self.opened(path, read, true),
        }
        Some(Reply::redraw_all())
    }

    pub(crate) fn stop_loading(&mut self) {
        match self.loading.take().map(|l| l.what) {
            Some(Load::Open) => self.not_opened(false),
            Some(Load::Recovered) => self.not_opened(true),
            Some(Load::Paste) | None => {}
        }
    }

    /// The picture shown and its recovery file go when a No stands. The recovery file itself opens
    /// as the unsaved Untitled picture it holds, still backed by that file.
    pub(crate) fn opened(&mut self, path: PathBuf, read: Result<Loaded, String>, recovered: bool) {
        let read = match read {
            Ok(read) => read,
            Err(why) => {
                self.not_opened(recovered);
                return self.open_failed(&path, why);
            }
        };
        if recovered {
            return self.show_rescued(read.doc, path);
        }
        let rescued = (self.rescued.clone()).filter(|rescued| one_file(rescued, &path));
        if self.discarding.take().is_some() && rescued.is_none() {
            self.forget_rescued();
        }
        self.open = None;
        if let Some(rescued) = rescued {
            return self.show_rescued(read.doc, rescued);
        }
        self.recent.record(&path);
        self.show(read.doc);
        self.path = Some(path);
        self.stamp = read.stamp;
        self.wrote.forget();
        self.beside = read.beside;
        match read.zip {
            Some(ZipOrigin::Updatable(entry)) => self.zip_entry = Some((entry, false)),
            Some(ZipOrigin::Locked(zip)) => self.locked_zip = Some(zip),
            None => {}
        }
    }

    /// A No stands on only while Open stays up, and the recovery files are for the next start.
    fn not_opened(&mut self, recovered: bool) {
        if recovered {
            self.claims.clear();
        } else if self.open.is_none() {
            self.discarding = None;
        }
    }

    fn open_failed(&mut self, path: &Path, why: String) {
        self.error(tr!("open-failed", path = reprisefs::netshare::shown_path(path), error = why));
    }

    pub(crate) fn saveas_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some((dlg, _)) = self.saveas.as_mut() else {
            return Reply::none();
        };
        let driven = (self.host).drive(dlg, &ev, ctx);
        self.saveas_driven(driven)
    }

    pub(crate) fn saveas_driven(&mut self, driven: Driven) -> Reply {
        let path = match driven {
            Driven::Reply(r) => return *r,
            Driven::Picked(path) => path,
            Driven::Cancelled => {
                self.saveas = None;
                self.after_save = None;
                return Reply::redraw_all();
            }
        };
        let (path, how) =
            saveas::picked(self.saveas.as_ref().map(|(dlg, _)| dlg), path, self.quality);
        self.saveas_write(path, how, true)
    }

    /// The picture, or for Copy To its selection. `taken`: asks before it replaces a file.
    fn saveas_write(&mut self, path: PathBuf, how: Still, taken: bool) -> Reply {
        let to = match self.saveas.as_ref().and_then(|(_, pic)| pic.clone()) {
            Some(pic) => Dest::Copy(path, pic),
            None => Dest::File(path, After::SaveAs),
        };
        self.start_save(how, to, taken)
    }
}

/// Through a link or not. A missing one, such as a save still out writes, goes by its folder and
/// name.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    if let (Some(a), Some(b)) = (id(a), id(b)) {
        return a == b;
    }
    let place = |p: &Path| Some((p.parent()?.canonicalize().ok()?, p.file_name()?.to_owned()));
    place(a).is_some_and(|a| Some(a) == place(b))
}

/// Its name, and for an Untitled one when it was kept.
fn recovered_name(file: &Path) -> String {
    let untitled = tr!("untitled");
    match reprisefs::recovery::stem(file) {
        Some(stem) if stem != untitled => stem.to_string(),
        _ => tr!("recovered-untitled", when = reprisefs::recovery::kept_at(file)),
    }
}
