//! New, Open, Save, Save As, Copy To, Paste From and Set as Desktop Background, the save prompt
//! before a picture with changes is let go, and the Open and Save As dialogs as this host runs
//! them.

use super::*;
use crate::file::Said;
use repriseapp::filedlg::{Driven, taken};
use repriseapp::saveas::{self, Worker};
use reprisefs::exif::Fate;
use reprisefs::pictures::is_picture;
use reprisefs::stillfile::{Coded, PngLevel, Still};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use std::path::Path;

/// The type an unsaved picture is kept in for recovery: quick to write when Paint is ending.
pub(crate) const RECOVERY: Still = Still::Png(PngLevel::Fast);

/// A JPEG XL encode on its worker, and where its bytes go once it ends.
pub(crate) struct Encoding {
    job: Worker<Coded>,
    how: Still,
    to: Dest,
    /// The main window's close box was pressed meanwhile: it is acted on once the encode ends.
    pub(crate) close: bool,
}

/// What a worker encodes a picture with.
pub(crate) type Encoder = fn(&Bitmap, &Still, Option<&[u8]>) -> Result<Coded, String>;

/// Where an encoded picture goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Dest {
    /// Its file, then [`After`].
    File(PathBuf, After),
    /// Copy To's file, written with this selection instead of the picture.
    Copy(PathBuf, Bitmap),
    /// The zip it came out of, then `Then` once that lands.
    Zip(Option<Then>),
}

/// What follows once a save's file landed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum After {
    Then(Option<Then>),
    /// Save As's file: the picture takes its name, Save As closes and what waited on it runs.
    SaveAs,
}

/// How many times its size a picture must grow to cover the screen before Paint asks whether to
/// center it as the background: from here its pixels show as blocks.
const ENLARGED: i32 = 2;

fn default_dir() -> PathBuf {
    reprisefs::places::dialog_start("PICTURES", "Pictures")
}

impl Paint {
    fn dialog_at(&mut self, fields: Fields) -> FileDlg {
        let start = (self.path.as_deref()).and_then(reprisefs::archivecopy::dialog_folder);
        self.dialog_in(start.as_deref(), fields)
    }

    fn dialog_in(&mut self, start: Option<&Path>, fields: Fields) -> FileDlg {
        let u = self.forms.text;
        (self.host).open_at(start, default_dir, fields, u)
    }

    pub(crate) fn open_dialog_files(&mut self) {
        let fields = self.picture_fields(tr!("title-open"));
        self.open = Some(self.dialog_at(fields));
        self.paste_from = false;
    }

    /// File > Open's dialog, in `dir`.
    pub(crate) fn open_dialog_in(&mut self, dir: &Path) {
        let fields = self.picture_fields(tr!("title-open"));
        self.open = Some(self.dialog_in(Some(dir), fields));
        self.paste_from = false;
    }

    /// Edit > Paste From: Open's dialog, whose pick floats on the picture as a paste does.
    pub(crate) fn paste_from_dialog(&mut self) {
        let fields = self.picture_fields(tr!("title-paste-from"));
        self.open = Some(self.dialog_at(fields));
        self.paste_from = true;
    }

    fn picture_fields(&self, title: String) -> Fields {
        Fields {
            title,
            accept_label: tr!("open-button"),
            mode: DlgMode::Open,
            multiple: false,
            filters: vec![
                tr!("filter-pictures"),
                saveas::filter(&Still::Png(PngLevel::Default)),
                saveas::filter(&Still::Jpg(self.quality)),
                saveas::filter(&Still::Bmp),
                tr!("filter-all"),
            ],
        }
    }

    pub(crate) fn saveas_dialog(&mut self) {
        self.commit_text();
        self.doc.finish();
        let mut dlg = self.dialog_at(Fields {
            title: tr!("title-save-as"),
            accept_label: tr!("save-button"),
            mode: DlgMode::Save,
            multiple: false,
            filters: saveas::filters(),
        });
        saveas::add_quality_row(&mut dlg, self.quality);
        let untitled = || PathBuf::from(format!("{}.png", tr!("untitled")));
        let path = self.path.clone().unwrap_or_else(untitled);
        saveas::start_on(&mut dlg, &path, self.quality);
        self.saveas = Some(dlg);
        self.copy_to = None;
    }

    /// Edit > Copy To: Save As for the selection as it is now; the picture keeps its name and
    /// its changes.
    pub(crate) fn copy_to_dialog(&mut self) {
        let Some(pic) = self.doc.selected() else {
            return;
        };
        let mut dlg = self.dialog_at(Fields {
            title: tr!("title-copy-to"),
            accept_label: tr!("save-button"),
            mode: DlgMode::Save,
            multiple: false,
            filters: saveas::filters(),
        });
        saveas::add_quality_row(&mut dlg, self.quality);
        self.saveas = Some(dlg);
        self.copy_to = Some(pic);
    }

    /// `confirm` would ask to save: an edit made, one still open, or text in the Text tool's box.
    pub(crate) fn unsaved_now(&self) -> bool {
        self.doc.dirty || self.doc.in_step() || !self.text.is_empty()
    }

    /// Why Paint holds off a log off: the picture has unsaved changes, told from another of its
    /// name by its folder.
    pub(crate) fn holds_log_off(&self) -> Option<String> {
        self.unsaved_now().then(|| {
            let folder = self.path.as_ref().and_then(|p| p.parent()?.file_name());
            match folder {
                Some(f) => tr!("logout-unsaved-in", folder = f.to_string_lossy()),
                None => tr!("logout-unsaved"),
            }
        })
    }

    /// Runs `then` once the changes are saved or let go; asks first when there are changes. Open
    /// closes when it asks, since the prompt's Yes may open Save As.
    pub(crate) fn confirm(&mut self, then: Then) -> Reply {
        self.discarding = None;
        self.commit_text();
        self.doc.finish();
        if !self.doc.dirty {
            return self.run(then);
        }
        self.open = None;
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let doc = (self.path.as_deref())
            .and_then(name)
            .unwrap_or_else(|| tr!("untitled"));
        // For a copy out of a zip that Paint saves (a GIF, WebP or TIFF goes through Save As),
        // the Yes also updates the zip, so the save asks nothing more.
        let into_zip = self
            .zip_entry
            .as_ref()
            .filter(|_| self.writable().is_some());
        let text = match into_zip.and_then(|(zip, _, _)| name(zip)) {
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

    fn run(&mut self, then: Then) -> Reply {
        match then {
            Then::New => {
                self.doc = Doc::new(Bitmap::new(NEW_SIZE.0, NEW_SIZE.1, WHITE));
                self.path = None;
                self.stamp = None;
                self.zip_entry = None;
                self.hscroll.top = 0;
                self.vscroll.top = 0;
                Reply::redraw_all()
            }
            Then::Open => {
                self.open_dialog_files();
                Reply::redraw_all()
            }
            Then::Pick(path) => self.open_picked(path),
            Then::Quit => self.quit(),
            Then::Background => self.set_background(),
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
                    self.saveas_dialog();
                    return Reply::redraw_all();
                };
                if self.refuses(&path, Some(then.clone())) {
                    return Reply::redraw_all();
                }
                self.write(path, how, After::Then(Some(then)))
            }
            (Prompt::SaveChanges(then), Some(1)) => {
                self.doc.finish();
                match then {
                    Then::Open | Then::Pick(_) | Then::Scan => {
                        self.discarding = Some(self.doc.edits())
                    }
                    _ => {
                        self.doc.dirty = false;
                        self.forget_rescued();
                    }
                }
                self.run(then)
            }
            (Prompt::Overwrite(path, how), Some(0)) => self.saveas_write(path, how),
            (Prompt::Loses(how, to), Some(0)) => {
                self.doc.untold = None;
                // A paste may have landed under the box.
                self.doc.finish();
                self.encode_to(how, to)
            }
            (Prompt::Changed(how, to, seen), Some(0)) => {
                self.stamp = Some(seen.into());
                self.doc.finish();
                self.encode_to(how, to)
            }
            (Prompt::Changed(..), _) => {
                self.after_save = None;
                Reply::redraw_all()
            }
            (Prompt::ReadOnly(then), Some(0)) | (Prompt::Update(then), Some(1)) => {
                self.after_save = then;
                self.saveas_dialog();
                Reply::redraw_all()
            }
            (Prompt::Update(_), Some(0)) if self.zip_save.running() => Reply::redraw_all(),
            (Prompt::Update(then), Some(0)) => {
                self.agree_to_zip();
                self.update_then(then);
                Reply::redraw_all()
            }
            (Prompt::SaveForBackground, Some(0)) => {
                self.after_save = Some(Then::Background);
                self.saveas_dialog();
                Reply::redraw_all()
            }
            (Prompt::SmallBackground(path), Some(pick @ (0 | 1))) => {
                self.background_on(&path, pick == 0)
            }
            (Prompt::Recovered(file), answer) => self.recovered_answered(file, answer),
            _ => Reply::redraw_all(),
        }
    }

    /// Save: to the picture's file, or through Save As for an untitled one or one whose type
    /// Paint does not save.
    pub(crate) fn save(&mut self) -> Reply {
        self.commit_text();
        self.doc.finish();
        match self.writable() {
            Some((path, how)) if !self.refuses(&path, None) => {
                return self.write(path, how, After::Then(None));
            }
            Some(_) => {}
            None => self.saveas_dialog(),
        }
        Reply::redraw_all()
    }

    /// Whether `path` takes no writes, in which case a box says so and its OK opens Save As,
    /// with `then` waiting on that. A copy out of a zip asks to update the zip instead, or once
    /// agreed to updates it.
    fn refuses(&mut self, path: &Path, then: Option<Then>) -> bool {
        if self.zip_entry.is_none() && !reprisefs::ops::is_read_only(path) {
            return false;
        }
        if self.zip_entry.as_ref().is_some_and(|z| z.2) {
            if !self.zip_save.running() {
                self.update_then(then);
            }
            return true;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if let Some((zip, _, _)) = &self.zip_entry {
            let archive = zip.file_name().unwrap_or_default().to_string_lossy();
            let text = tr!(
                "update-archive",
                name = name.into_owned(),
                archive = archive.into_owned()
            );
            let buttons = vec![
                reprisekit::kit_tr!("yes"),
                reprisekit::kit_tr!("no"),
                reprisekit::kit_tr!("cancel"),
            ];
            self.ask(text, buttons, 0, Prompt::Update(then));
            return true;
        }
        self.ask(
            tr!("read-only", name = name.into_owned()),
            vec![reprisekit::kit_tr!("ok")],
            0,
            Prompt::ReadOnly(then),
        );
        true
    }

    /// Whether `path` takes no writes, in which case a box says so.
    fn refused(&mut self, path: &Path) -> bool {
        if !reprisefs::ops::is_read_only(path) {
            return false;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.error(tr!("read-only", name = name.into_owned()));
        true
    }

    /// The picture's file and its type, when it is one Paint saves; a GIF, WebP or TIFF it
    /// opened goes through Save As.
    fn writable(&self) -> Option<(PathBuf, Still)> {
        let path = self.path.clone()?;
        saveas::still_of(&path, self.quality).map(|how| (path, how))
    }

    /// Notes a Yes to updating the zip the picture came out of, so its saves stop asking.
    fn agree_to_zip(&mut self) {
        if let Some(z) = &mut self.zip_entry {
            z.2 = true;
        }
    }

    /// Encodes the picture for the zip it came out of, then [`Paint::update_zip`] writes it
    /// there and `then` runs once it lands.
    fn update_then(&mut self, then: Option<Then>) {
        let Some((_, how)) = self.writable() else {
            return;
        };
        self.doc.finish();
        self.encode_to(how, Dest::Zip(then));
    }

    /// Starts the job writing `bytes` into the zip the picture came out of, and then over its
    /// copy. Its windows take no input until it ends ([`Paint::zip_saved`]). A picture that did
    /// not encode raises a box.
    fn update_zip(&mut self, bytes: Result<Vec<u8>, String>, then: Option<Then>) {
        let (Some((path, _)), Some((zip, inner, _))) = (self.writable(), self.zip_entry.clone())
        else {
            return;
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(why) => {
                self.error(reprisefs::zipwrite::failure(&zip, &why));
                return;
            }
        };
        let name = |p: &Path| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let names = (name(&path), name(&zip));
        let wake = self.waker.clone();
        let undo = match cfg!(test) {
            true => reprisefs::undo::SharedUndo::default(),
            false => reprisefs::undo::SharedUndo::session(),
        };
        let job = reprisefs::extract::ArchiveJob::update_entry(
            zip,
            inner,
            bytes,
            Some(path),
            undo,
            move || {
                if let Some(w) = &wake {
                    w.wake();
                }
            },
        );
        let kind = reprisekit::controls::copyprogress::Kind::Compress;
        if self.zip_save.start(job, kind, names, self.waker.as_ref()) {
            self.zip_then = then;
        }
    }

    /// The save into a zip ended: once it landed the picture is saved and what waited on the save
    /// runs; a failure raises its box, and it and a Cancel drop what waited.
    pub(crate) fn zip_saved(&mut self, ended: repriseapp::jobbox::Ended) -> Reply {
        use repriseapp::jobbox::Ended;
        let then = self.zip_then.take();
        match ended {
            Ended::Done => {
                self.doc.dirty = false;
                self.doc.untold = None;
                self.stamp = self.path.as_deref().and_then(Stamp::of);
                self.forget_rescued();
                self.saved(then)
            }
            Ended::Failed(text) => {
                log::warn!("update a zip: {text}");
                self.error(text);
                Reply::redraw_all()
            }
            Ended::Cancelled => Reply::redraw_all(),
        }
    }

    /// Writes the picture as shown to `path`, then `after` runs: a paste that landed under the
    /// box that asked is laid down first.
    fn write(&mut self, path: PathBuf, how: Still, after: After) -> Reply {
        self.doc.finish();
        if self.refused(&path) {
            return Reply::redraw_all();
        }
        self.encode_to(how, Dest::File(path, after))
    }

    /// Encodes the picture `how` for `to`; refused while a save runs. A JPEG XL takes seconds,
    /// so it encodes on a worker and Paint's windows take no input until it ends
    /// ([`Paint::encode_woke`]). The first save over the picture's own file asks when it loses
    /// something the file says about the picture, and every one when another program changed that
    /// file since Paint read or wrote it: before the encode, and again before the write.
    fn encode_to(&mut self, how: Still, to: Dest) -> Reply {
        if self.encoding.is_some() || self.zip_save.running() {
            return Reply::redraw_all();
        }
        let own = match &to {
            Dest::File(path, _) => self.own_file(path),
            Dest::Zip(_) => true,
            Dest::Copy(..) => false,
        };
        if own
            && let Some(lost) = self.doc.untold_loss(&how)
            && let Some(name) = self.path.as_deref().and_then(Path::file_name)
        {
            let (lost, text) = lost.selectors();
            let name = name.to_string_lossy().into_owned();
            self.ask(
                tr!("save-loses", name = name, lost = lost, text = text),
                vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                1,
                Prompt::Loses(how, to),
            );
            return Reply::redraw_all();
        }
        match self.asks_changed(how, &to) {
            Ok(false) => {}
            Ok(true) => return Reply::redraw_all(),
            Err(e) => return self.encoded(how, Err(e.to_string()), to),
        }
        let unread = self.doc.untold.is_some_and(|u| u.exif == Fate::Lost);
        self.exif_unread = unread && !own && how != Still::Bmp && matches!(to, Dest::File(..));
        let (img, said) = match &to {
            Dest::Copy(_, pic) => (pic, Said::default()),
            _ => (&self.doc.img, Said::of(&self.doc)),
        };
        if !matches!(how, Still::Jxl(_)) {
            let bytes = file::encode_with(img, &how, &said, file::encode);
            return self.encoded(how, bytes, to);
        }
        let waker = self.waker.clone().unwrap_or_else(Waker::noop);
        let (img, encode) = (img.clone(), self.encoder);
        let work = move || file::encode_with(&img, &how, &said, encode);
        match Worker::spawn("paint-encode", waker, work) {
            Ok(job) => {
                self.encoding = Some(Encoding {
                    job,
                    how,
                    to,
                    close: false,
                });
                Reply::redraw_all()
            }
            Err(e) => self.encoded(how, Err(e.to_string()), to),
        }
    }

    fn own_file(&self, path: &Path) -> bool {
        (self.path.as_deref()).is_some_and(|own| same_file(own, path))
    }

    /// Asks before a save `how` to `to`, the picture's own file, writes over another program's
    /// change to it; whether it asked. One that is gone is no change: the save replaces nothing.
    fn asks_changed(&mut self, how: Still, to: &Dest) -> std::io::Result<bool> {
        let Dest::File(path, _) = to else {
            return Ok(false);
        };
        if !self.own_file(path) {
            return Ok(false);
        }
        let held = |now: &Seen| self.stamp.is_some_and(|s| s.holds(path, *now));
        let Some(seen) = Seen::now(path)?.filter(|now| !held(now)) else {
            return Ok(false);
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.ask(
            tr!("changed-on-disk", name = name.into_owned()),
            vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
            1,
            Prompt::Changed(how, to.clone(), seen),
        );
        Ok(true)
    }

    /// On `Event::Wake`: a worker's encode that ended goes where it was headed, and a close box
    /// pressed meanwhile is acted on, after the zip job when the bytes started one, unless the save
    /// raises [`Paint::saved`]'s box. When the save asks first, its Yes quits.
    pub(crate) fn encode_woke(&mut self) -> Option<Reply> {
        let bytes = self.encoding.as_ref()?.job.ended()?;
        let Encoding { how, to, close, .. } = self.encoding.take()?;
        let to = match to {
            Dest::Zip(_) if close => Dest::Zip(Some(Then::Quit)),
            Dest::File(path, After::Then(None)) if close => {
                Dest::File(path, After::Then(Some(Then::Quit)))
            }
            to => to,
        };
        let boxed = (bytes.as_ref()).is_ok_and(|coded| coded.profile_refused || self.exif_unread);
        let landed = self.encoded(how, bytes, to);
        let asked = (self.prompt.iter()).any(|(_, p)| matches!(p, Prompt::Changed(..)));
        Some(
            match close && !boxed && !asked && !self.zip_save.running() {
                true => landed.and(self.confirm(Then::Quit)),
                false => landed,
            },
        )
    }

    /// Writes the picture encoded `how` where it was headed. One for the picture's own file, changed
    /// while it encoded, is dropped for the question, whose Yes encodes again.
    fn encoded(&mut self, how: Still, coded: Result<Coded, String>, to: Dest) -> Reply {
        self.profile_refused = coded.as_ref().is_ok_and(|coded| coded.profile_refused);
        let mut bytes = coded.map(|coded| coded.bytes);
        if bytes.is_ok() {
            match self.asks_changed(how, &to) {
                Ok(false) => {}
                Ok(true) => return Reply::redraw_all(),
                Err(e) => bytes = Err(e.to_string()),
            }
        }
        let (path, after) = match to {
            Dest::File(path, after) => (path, Some(after)),
            Dest::Copy(path, _) => (path, None),
            Dest::Zip(then) => {
                self.update_zip(bytes, then);
                return Reply::redraw_all();
            }
        };
        let written = bytes.and_then(|b| file::write(&path, &b));
        let stamp = match written {
            Ok(stamp) => stamp,
            Err(e) => {
                log::warn!("save {}: {e}", path.display());
                self.error(tr!(
                    "save-failed",
                    path = path.display().to_string(),
                    error = e
                ));
                return Reply::redraw_all();
            }
        };
        let Some(after) = after else {
            if self.own_file(&path) {
                self.doc.dirty = true;
                self.stamp = stamp;
            }
            self.close_saveas();
            return Reply::redraw_all();
        };
        self.recent.record(&path);
        self.doc.dirty = false;
        self.doc.untold = None;
        self.stamp = stamp;
        self.forget_rescued();
        let then = match after {
            After::Then(then) => then,
            After::SaveAs => {
                self.close_saveas();
                if let Some(from) = self.path.as_deref().filter(|from| *from != path) {
                    reprisefs::meta::carry_summary(from, &path);
                }
                self.path = Some(path);
                self.zip_entry = None;
                self.after_save.take()
            }
        };
        self.saved(then)
    }

    /// The picture landed in its file or zip: `then` runs. When the encoder refused its color
    /// profile, or its Exif could not be read, a box says so first, and Paint does not quit under
    /// it.
    fn saved(&mut self, then: Option<Then>) -> Reply {
        let refused = std::mem::take(&mut self.profile_refused);
        let unread = std::mem::take(&mut self.exif_unread);
        let said = [
            refused.then(|| tr!("saved-without-profile")),
            unread.then(|| tr!("saved-without-exif")),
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

    /// Closes Save As once its file is written, keeping its JPEG quality for the next save.
    fn close_saveas(&mut self) {
        if let Some(q) = self.saveas.as_ref().and_then(saveas::quality) {
            self.quality = q;
        }
        self.saveas = None;
        self.copy_to = None;
    }

    /// The picture's file as the desktop background, saved first when it has changes or is of a
    /// type the background cannot show; a copy out of a compressed folder is kept elsewhere first.
    /// One the background's position would enlarge to [`ENLARGED`] times or more asks first.
    pub(crate) fn set_background(&mut self) -> Reply {
        self.commit_text();
        self.doc.finish();
        let path = match (self.path.clone(), self.writable()) {
            (Some(path), _) if !self.doc.dirty && is_picture(&path) => path,
            (_, Some((path, how))) => {
                if self.refuses(&path, Some(Then::Background)) {
                    return Reply::redraw_all();
                }
                return self.write(path, how, After::Then(Some(Then::Background)));
            }
            (_, None) => {
                self.ask(
                    tr!("background-save-first"),
                    vec![reprisekit::kit_tr!("ok"), reprisekit::kit_tr!("cancel")],
                    0,
                    Prompt::SaveForBackground,
                );
                return Reply::redraw_all();
            }
        };
        let (w, h) = (self.doc.img.w, self.doc.img.h);
        let small = (self.screen).is_some_and(|(sw, sh)| sw >= ENLARGED * w || sh >= ENLARGED * h);
        if small && repriseconf::wallpaper::fills(&self.config) {
            let buttons = vec![
                tr!("background-center"),
                tr!("background-fill"),
                reprisekit::kit_tr!("cancel"),
            ];
            self.ask(
                tr!("background-small"),
                buttons,
                0,
                Prompt::SmallBackground(path),
            );
            return Reply::redraw_all();
        }
        self.background_on(&path, false)
    }

    /// Writes `path` as the desktop background, `centered` at its own size or placed as the
    /// background is.
    fn background_on(&mut self, path: &Path, centered: bool) -> Reply {
        use repriseconf::wallpaper::{Screens, center_background, set_background};
        let (config, gate) = (&self.config, Default::default());
        let set = match centered {
            true => center_background(config, path, &gate),
            false => set_background(config, path, &Screens::Desktop, &gate),
        };
        if let Err(e) = set {
            log::warn!("background {}: {e}", path.display());
            self.error(tr!("background-failed", error = e));
        }
        Reply::redraw_all()
    }

    /// Leaves an unsaved picture in the recovery folder as a PNG, in place of the recovery file
    /// it came from.
    pub(crate) fn rescue(&mut self) {
        let Some(dir) = self.rescue_dir.clone() else {
            return;
        };
        self.commit_text();
        self.doc.finish();
        if !self.doc.dirty {
            return;
        }
        let stem = (self.path.as_deref())
            .and_then(Path::file_stem)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("untitled"));
        let said = Said::of(&self.doc);
        let coded = file::encode_with(&self.doc.img, &RECOVERY, &said, file::encode);
        let kept = coded.and_then(|coded| {
            let pid = std::process::id();
            reprisefs::recovery::write(&dir, pid, &stem, RECOVERY.extension(), &coded.bytes)
                .map_err(|e| e.to_string())
        });
        match kept {
            Ok(kept) => {
                log::error!("unsaved picture kept in {}", kept.display());
                if self.rescued.as_ref().is_some_and(|old| *old != kept) {
                    self.forget_rescued();
                }
            }
            Err(e) => log::error!("cannot keep the unsaved picture in {}: {e}", dir.display()),
        }
    }

    /// Offers the recovery files left in the recovery folder that no other Paint holds, one
    /// question at a time, each naming its picture and its place in the run, and claims them
    /// while they are asked about. The folder is listed on [`Paint::home`] for
    /// [`state::START_WAIT`]; past it, or while the custom colours' read holds the worker, its
    /// files are offered at the next start.
    pub(crate) fn offer_recovered(&mut self) {
        let Some(dir) = self.rescue_dir.clone() else {
            return;
        };
        let found = move || reprisefs::recovery::claim_found(&dir, RECOVERY.extension());
        let claims = self
            .home()
            .ask(state::START_WAIT, found)
            .unwrap_or_else(|| {
                log::warn!(
                    "the recovery dir does not answer; its files are offered at the next start"
                );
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

    /// Yes opens the picture in `file` as an unsaved Untitled one, keeping its claim, and offers
    /// no more files; No sends the file to the Recycle Bin, or says it stays when the bin refuses
    /// it, and the next is offered. Closing the question keeps the files for the next start.
    pub(crate) fn recovered_answered(&mut self, file: PathBuf, answer: Option<usize>) -> Reply {
        match answer {
            Some(0) => {
                self.prompt.withdraw(|p| matches!(p, Prompt::Recovered(_)));
                self.claims.retain(|c| c.path() == file);
                match file::open(&file) {
                    Ok((doc, _)) => self.show_rescued(doc, file),
                    Err(e) => {
                        self.claims.clear();
                        self.error(tr!(
                            "open-failed",
                            path = file.display().to_string(),
                            error = e
                        ));
                    }
                }
            }
            Some(_) => {
                let name = reprisefs::recovery::binned_name(&file, &tr!("untitled"));
                let binned = tr!("recycled-name", name = name);
                if let Err(e) = reprisefs::recovery::recycle(&file, &binned) {
                    let name = recovered_name(&file);
                    self.error(tr!("recycle-failed", name = name, error = e.to_string()));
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

    /// Shows `doc` as an unsaved Untitled picture whose recovery file is `file`.
    fn show_rescued(&mut self, doc: Doc, file: PathBuf) {
        self.doc = doc;
        self.doc.dirty = true;
        self.path = None;
        self.stamp = None;
        self.zip_entry = None;
        self.rescued = Some(file);
        self.hscroll.top = 0;
        self.vscroll.top = 0;
    }

    /// The recovered picture was saved or let go: its recovery file goes.
    pub(crate) fn forget_rescued(&mut self) {
        if let Some(file) = self.rescued.take() {
            if let Err(e) = std::fs::remove_file(&file) {
                log::warn!("remove {}: {e}", file.display());
            }
            self.claims.retain(|c| c.path() != file);
        }
    }

    pub(crate) fn open_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.open.as_mut() else {
            return Reply::none();
        };
        let driven = (self.host).drive(dlg, &ev, &self.dialog_text, &self.forms, ctx);
        self.open_driven(driven, ctx)
    }

    /// A pick asks to save first when the picture has changes no No stands for (a paste answered
    /// late ends the No); Paste From's pick floats on the picture instead.
    pub(crate) fn open_driven(&mut self, driven: Driven, ctx: &Ctx) -> Reply {
        match driven {
            Driven::Reply(r) => *r,
            Driven::Picked(path) if self.paste_from => self.paste_picked(&path, ctx),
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
                self.paste_from = false;
                self.discarding = None;
                Reply::redraw_all()
            }
        }
    }

    pub(crate) fn paste_picked(&mut self, path: &Path, ctx: &Ctx) -> Reply {
        match file::load(path) {
            Ok(pic) => {
                self.open = None;
                self.paste_from = false;
                self.paste_picture(pic, ctx);
            }
            Err(e) => {
                self.error(tr!(
                    "open-failed",
                    path = path.display().to_string(),
                    error = e
                ));
            }
        }
        Reply::redraw_all()
    }

    /// Shows the picture in `path`, letting go of the one shown and its recovery file when a No
    /// stands; a failure keeps the No only while Open stays up for another pick. The recovery
    /// file itself opens as the unsaved Untitled picture it holds, still backed by that file.
    fn open_picked(&mut self, path: PathBuf) -> Reply {
        match file::open(&path) {
            Ok((doc, stamp)) => {
                let rescued = self.rescued.as_deref() == Some(path.as_path());
                if self.discarding.take().is_some() && !rescued {
                    self.forget_rescued();
                }
                self.open = None;
                self.zoom = view::ACTUAL;
                if rescued {
                    self.show_rescued(doc, path);
                    return Reply::redraw_all();
                }
                self.recent.record(&path);
                self.doc = doc;
                self.zip_entry = crate::zip_entry(&path);
                self.path = Some(path);
                self.stamp = stamp;
                self.hscroll.top = 0;
                self.vscroll.top = 0;
            }
            Err(e) => {
                if self.open.is_none() {
                    self.discarding = None;
                }
                self.error(tr!(
                    "open-failed",
                    path = path.display().to_string(),
                    error = e
                ));
            }
        }
        Reply::redraw_all()
    }

    pub(crate) fn saveas_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.saveas.as_mut() else {
            return Reply::none();
        };
        let driven = (self.host).drive(dlg, &ev, &self.dialog_text, &self.forms, ctx);
        self.saveas_driven(driven)
    }

    pub(crate) fn saveas_driven(&mut self, driven: Driven) -> Reply {
        let path = match driven {
            Driven::Reply(r) => return *r,
            Driven::Picked(path) => path,
            Driven::Cancelled => {
                self.saveas = None;
                self.copy_to = None;
                self.after_save = None;
                return Reply::redraw_all();
            }
        };
        let (path, how) = saveas::picked(self.saveas.as_ref(), path, self.quality);
        if self.refused(&path) {
            return Reply::redraw_all();
        }
        let own_file = self.copy_to.is_none() && self.path.as_deref() == Some(&path);
        if taken(&path) && !own_file {
            self.ask(
                tr!("overwrite", path = path.display().to_string()),
                vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                1,
                Prompt::Overwrite(path, how),
            );
            return Reply::redraw_all();
        }
        self.saveas_write(path, how)
    }

    /// Writes Save As's pick: the picture, or for Copy To its selection.
    fn saveas_write(&mut self, path: PathBuf, how: Still) -> Reply {
        let Some(pic) = self.copy_to.clone() else {
            return self.write(path, how, After::SaveAs);
        };
        if self.refused(&path) {
            return Reply::redraw_all();
        }
        self.encode_to(how, Dest::Copy(path, pic))
    }
}

/// Whether `a` and `b` name one file, through a link or not; false when either is missing.
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    id(a).is_some_and(|a| Some(a) == id(b))
}

/// How the recovery question names the picture kept in `file`: its name, and for an Untitled one
/// when it was kept.
fn recovered_name(file: &Path) -> String {
    let untitled = tr!("untitled");
    match reprisefs::recovery::stem(file) {
        Some(stem) if stem != untitled => stem.to_string(),
        _ => tr!(
            "recovered-untitled",
            when = reprisefs::recovery::kept_at(file)
        ),
    }
}
