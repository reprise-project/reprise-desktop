//! Writes of the picture: Save As, a JPEG's turned orientation and a PNG's turn over its file
//! (docs/programs.md has what each type gets). Each runs on a worker while the windows take no
//! input. When the file changed since it opened, nothing is written over it, and Save As under
//! another name writes it as it is now, unless the view is turned.

use super::*;
use crate::resize::Resize;
use image::RgbaImage;
use repriseapp::Waker;
use repriseapp::asks::Answer;
use repriseapp::decode::{Budget, Decoders};
use repriseapp::filedlg::{Driven, taken};
use repriseapp::saveas::{self, Worker};
use reprisefs::exif;
pub use reprisefs::exif::Fate as ExifFate;
use reprisefs::exif::Lost;
use reprisefs::icc::Embedded;
use reprisefs::orient::{self, Orient};
use reprisefs::phototext::PhotoText;
pub use reprisefs::pngturn::Over;
use reprisefs::pngturn::{self, Encoder, Stuck, encode_rgba};
use reprisefs::stillfile::{self, Coded, Pixels, Still};
use reprisekit::controls::dlgtemplate::{self, Template};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisekit::controls::msgbox::{self, Message};
use reprisekit::kit_tr;
use std::sync::Arc;

pub(crate) const SAVE_AS: WinId = WinId::named("saveas");
pub(crate) const QUESTION: WinId = WinId::named("question");

pub(crate) fn encode(
    px: Pixels<'_>,
    w: u32,
    h: u32,
    how: &Still,
    profile: Option<&[u8]>,
) -> Result<Coded, String> {
    stillfile::encode_in(px, w, h, how, profile).map_err(|e| e.to_string())
}

/// Tells the bytes a picture was decoded from apart from the file's bytes later.
pub(crate) fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::Hasher as _;
    let mut h = std::hash::DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

/// What turning or flipping the picture does to its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rewrite {
    /// A JPEG's Exif orientation changes.
    Exif,
    /// The file stays as it is and only the view turns.
    ScreenOnly(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Not a JPEG: no other type turns without coding its picture again.
    Type,
    /// A JPEG whose Exif cannot take the turn.
    Exif(orient::Stuck),
    ReadOnly,
    /// A copy out of a compressed folder.
    Copy,
}

impl Why {
    /// The `turned-on-screen` selector that words it.
    fn key(self) -> &'static str {
        match self {
            Why::Type => "type",
            Why::Exif(orient::Stuck::Unreadable) => "exif",
            Why::Exif(orient::Stuck::Full) => "exif-full",
            Why::Exif(orient::Stuck::Conflict) => "exif-conflict",
            Why::ReadOnly => "read-only",
            Why::Copy => "copy",
        }
    }
}

impl Rewrite {
    pub fn of(bytes: &[u8]) -> Rewrite {
        if !orient::is_jpeg(bytes) {
            return Rewrite::ScreenOnly(Why::Type);
        }
        match orient::jpeg_turn(bytes) {
            Ok(()) => Rewrite::Exif,
            Err(stuck) => Rewrite::ScreenOnly(Why::Exif(stuck)),
        }
    }
}

/// What a write acts on, taken when it was asked for.
#[derive(Clone)]
pub(crate) struct Shown {
    path: PathBuf,
    frame: Arc<Canvas>,
    fingerprint: u64,
    animated: bool,
    exif: ExifFate,
    text: Arc<PhotoText>,
    profile: Embedded,
    profile_lost: bool,
    /// The view's turns.
    by: Orient,
    /// The size and filter Save As writes it at, after Image > Resize.
    resize: Option<Resize>,
    /// The part Save As writes, px of the picture as it faces, after Image > Crop.
    crop: Option<Rect>,
}

impl Shown {
    pub(crate) fn faced_size(&self) -> (u32, u32) {
        faced_size(&self.frame, self.by)
    }

    pub(crate) fn resized(self, r: Resize) -> Shown {
        Shown {
            resize: Some(r),
            ..self
        }
    }

    pub(crate) fn cropped(self, r: Rect) -> Shown {
        Shown {
            crop: Some(r),
            ..self
        }
    }

    fn edited(&self) -> bool {
        self.resize.is_some() || self.crop.is_some()
    }
}

/// Where the viewer goes from a picture turned on screen only, once asked whether to save it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Leave {
    Step(Step),
    Show(PathBuf),
    Quit,
}

/// A question's payload: Save As replacing a file written as a type, or leaving an unsaved
/// turn, which Yes writes over its file or opens Save As for.
pub(crate) enum Question {
    Replace(PathBuf, Still),
    Leave(Leave, Over),
    /// Set as Desktop Background's choice of screens for the picture, named by
    /// [`answered_screens`] when the answer comes.
    Background(PathBuf),
}

/// The screens a Set as Desktop Background answer gives the picture, read when it comes; This
/// Screen with the window on no screen gives every connected screen the picture.
pub(crate) fn answered_screens(this_screen: bool, ctx: &Ctx) -> Screens {
    match &ctx.screen {
        Some(screen) if this_screen => Screens::One(screen.clone()),
        _ => Screens::All(ctx.screens.clone()),
    }
}

pub(crate) struct SaveAs {
    pub(crate) dlg: FileDlg,
    from: Shown,
    /// Where the viewer goes once the picture is saved: set by Yes on leaving a turn, or by a
    /// close pressed meanwhile.
    then: Option<Leave>,
}

pub(crate) struct Saving {
    job: Worker<Saved>,
    path: PathBuf,
    /// The close box was pressed meanwhile: the viewer quits once the write ends.
    pub(crate) close: bool,
    /// Where the viewer goes once a turn written over its file on leaving it lands.
    then: Option<Leave>,
}

pub(crate) enum Saved {
    /// Save As's copy, without the picture's color profile when the encoder refused it, and under
    /// another name without its Exif when that cannot be read.
    As {
        profile_refused: bool,
        exif_lost: bool,
    },
    /// The picture's file turned: the picture as it now shows, and the file's size and
    /// fingerprint.
    Turned {
        canvas: Canvas,
        bytes: u64,
        fingerprint: u64,
    },
    /// The file changed after it opened, so the turn wrote nothing.
    Changed,
}

fn faced_size(c: &Canvas, by: Orient) -> (u32, u32) {
    by.size((c.width, c.height))
}

fn faced(c: &Canvas, by: Orient) -> Canvas {
    let (w, h) = by.size((c.width, c.height));
    Canvas::from_pixels(w, h, by.apply(&c.pixels, (c.width, c.height)))
}

/// `c` as straight RGBA.
fn rgba(c: &Canvas) -> RgbaImage {
    let mut px = c.to_argb_be();
    px.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|p| p.rotate_left(1));
    RgbaImage::from_raw(c.width, c.height, px).expect("4 bytes a pixel")
}

fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    let (file, _) = reprisefs::ops::open_regular_stat(path);
    repriseapp::decode::read_capped_from(file?, Budget::viewer().file)
}

fn write(to: &Path, bytes: &[u8]) -> Result<(), String> {
    reprisefs::ops::write_document(to, bytes).map_err(|e| write_failed(to, &e))
}

/// Why writing `to` failed, worded for the file `to` links to when it is a link, else for `to`
/// in the folder as picked. A link the save refused to follow is worded by its own folder, as the
/// walk reached it.
pub(crate) fn write_failed(to: &Path, e: &std::io::Error) -> String {
    let link = std::fs::symlink_metadata(to).is_ok_and(|m| m.file_type().is_symlink());
    let refused = (e.get_ref()).and_then(|i| i.downcast_ref::<reprisefs::ops::LinkRefused>());
    let target = (link && refused.is_none())
        .then(|| std::fs::canonicalize(to).ok())
        .flatten()
        .unwrap_or_else(|| to.to_path_buf());
    let at = refused.map_or(target.as_path(), |r| r.link.as_path());
    let folder = at.parent().unwrap_or(Path::new("/"));
    let name = reprisefs::bincap::label(to);
    let read_only = reprisefs::ops::is_read_only(&target).then_some(name.as_str());
    reprisekit::ioerr::write_why(e, &folder.display().to_string(), read_only)
}

/// A file that changed after it opened goes as it is now. Its color profile, Exif (set to upright),
/// words ([`PhotoText`]) and what Properties says go along where `how` can hold them.
fn save_copy(from: &Shown, to: &Path, how: &Still, encode: Encoder) -> Result<Saved, String> {
    let over = reprisefs::ops::same_file(to, &from.path);
    let file = match read(&from.path) {
        Ok(bytes) => Some(bytes),
        // Its Exif would be gone.
        Err(why) if from.crop.is_some() => {
            log::warn!("imageviewer: {} for a crop: {why}", from.path.display());
            return Err(tr!(
                "crop-unreadable",
                name = reprisefs::bincap::label(&from.path)
            ));
        }
        Err(e) if over && e.kind() != std::io::ErrorKind::NotFound => {
            log::warn!("imageviewer: {} to save over it: {e}", from.path.display());
            return Err(tr!(
                "over-unreadable",
                name = reprisefs::bincap::label(&from.path)
            ));
        }
        Err(_) => None,
    };
    let changed = (file.as_ref()).is_some_and(|bytes| fingerprint(bytes) != from.fingerprint);
    if changed && over && from.crop.is_none() {
        return Err(tr!(
            "over-changed",
            name = reprisefs::bincap::label(&from.path)
        ));
    }
    // Only the screen still holds a picture turned there.
    let file = file.filter(|_| !changed || from.by == Orient::UPRIGHT || from.crop.is_some());
    let fresh = match &file {
        // The frame was put on another picture.
        Some(_) if changed && from.crop.is_some() => {
            return Err(tr!(
                "crop-changed",
                name = reprisefs::bincap::label(&from.path)
            ));
        }
        Some(bytes) if changed => Some(
            Decoders::viewer_set()
                .decode_to_save(bytes, Budget::viewer())
                .map_err(|_| {
                    tr!(
                        "changed-unreadable",
                        name = reprisefs::bincap::label(&from.path)
                    )
                })?,
        ),
        _ => None,
    };
    let (picture, profile) = match &fresh {
        Some(d) => (&d.canvas, &d.profile),
        None => (&*from.frame, &from.profile),
    };
    let resize = match from.resize {
        Some(r) => Some(r.rescaled(from.faced_size(), faced_size(picture, from.by))?),
        None => None,
    };
    let mut img = rgba(&faced(picture, from.by));
    if let Some(r) = resize {
        img = repriseapp::picture::resize(&img, r.size.0, r.size.1, r.filter);
    }
    if let Some(r) = from.crop {
        let (x, y) = (r.x as u32, r.y as u32);
        img = image::imageops::crop_imm(&img, x, y, r.width as u32, r.height as u32).to_image();
    }
    let coded = encode_rgba(&img, how, profile.rgb(), encode)?;
    let tiff = file.as_deref().and_then(exif::tiff_of);
    let tiff = tiff.as_deref();
    // Exif can hold a picture of what was cut off.
    let cut = from.crop.and(tiff).and_then(orient::without_pictures);
    let tiff = match from.crop {
        Some(_) => cut.as_deref(),
        None => tiff,
    };
    let text = file.as_deref().map(PhotoText::of);
    let text = text.as_ref().unwrap_or(&from.text);
    let bytes = text.carried(coded.bytes, how);
    let bytes = exif::carried(bytes, how, tiff, img.dimensions());
    write(to, &bytes)?;
    let renamed = *to != from.path;
    if renamed && file.is_some() {
        reprisefs::meta::carry_summary(&from.path, to);
    }
    let unread = match &file {
        Some(bytes) => ExifFate::of(bytes) == ExifFate::Lost,
        None => from.exif != ExifFate::None,
    };
    Ok(Saved::As {
        profile_refused: coded.profile_refused,
        exif_lost: renamed && unread && *how != Still::Bmp,
    })
}

/// Writes nothing when the file changed after it opened.
fn turn_file(from: &Shown, by: Orient) -> Result<Saved, String> {
    let file = read(&from.path).map_err(|e| e.to_string())?;
    if fingerprint(&file) != from.fingerprint {
        return Ok(Saved::Changed);
    }
    let bytes = orient::turned_jpeg(&file, by)
        .map_err(|stuck| tr!("turned-on-screen", why = Why::Exif(stuck).key()))?;
    write(&from.path, &bytes)?;
    Ok(Saved::Turned {
        canvas: faced(&from.frame, by),
        bytes: bytes.len() as u64,
        fingerprint: fingerprint(&bytes),
    })
}

/// Decoded again from the file, so no pixel passes through the screen's copy
/// ([`pngturn::turned_png`]). Writes nothing when the file changed after it opened.
fn turn_png(from: &Shown, encode: Encoder) -> Result<Saved, String> {
    let file = read(&from.path).map_err(|e| e.to_string())?;
    if fingerprint(&file) != from.fingerprint {
        return Ok(Saved::Changed);
    }
    let bytes = pngturn::turned_png(&file, from.by, encode).map_err(|stuck| match stuck {
        Stuck::Unreadable => tr!("turn-unreadable"),
        Stuck::Coding(e) => e,
        Stuck::Never | Stuck::Loses(_) | Stuck::NotWhole => tr!("turn-not-whole"),
    })?;
    drop(file);
    write(&from.path, &bytes)?;
    Ok(Saved::Turned {
        canvas: faced(&from.frame, from.by),
        bytes: bytes.len() as u64,
        fingerprint: fingerprint(&bytes),
    })
}

impl Viewer {
    pub(crate) fn shown(&self) -> Option<Shown> {
        let p = self.picture.as_ref()?;
        Some(Shown {
            path: self.folder.current()?.to_path_buf(),
            frame: p.frames[self.frame.min(p.frames.len() - 1)].0.clone(),
            fingerprint: p.fingerprint,
            animated: p.animated_file,
            exif: p.exif,
            text: p.text.clone(),
            profile: p.profile.clone(),
            profile_lost: p.profile_lost,
            by: Orient::turns(self.view.turns),
            resize: None,
            crop: None,
        })
    }

    /// In the shown picture's folder on its name: its own type when Save As writes it, else a PNG.
    pub(crate) fn saveas_dialog(&mut self) {
        if let Some(from) = self.shown() {
            self.saveas_of(from);
        }
    }

    pub(crate) fn saveas_of(&mut self, from: Shown) {
        let path = &from.path;
        let fields = Fields {
            title: tr!("title-save-as"),
            accept_label: tr!("save-button"),
            mode: DlgMode::Save,
            multiple: false,
            filters: saveas::filters(),
        };
        let units = self.forms.text;
        let start = reprisefs::archivecopy::dialog_folder(path);
        let mut dlg =
            (self.host).open_at(start.as_deref(), crate::dialogs::pictures, fields, units);
        saveas::add_quality_row(&mut dlg, self.quality);
        saveas::start_on(&mut dlg, path, self.quality);
        self.saveas = Some(SaveAs {
            dlg,
            from,
            then: None,
        });
    }

    pub(crate) fn saveas_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(s) = self.saveas.as_mut() else {
            return Reply::none();
        };
        match (self.host).drive(&mut s.dlg, &ev, &self.dialog_text, &self.forms, ctx) {
            Driven::Reply(r) => *r,
            Driven::Picked(path) => self.saveas_picked(path),
            Driven::Cancelled => {
                self.saveas = None;
                Reply::redraw_all()
            }
        }
    }

    /// The name Save As took: a file there is replaced only once the user agrees, saying what
    /// is lost when it is the picture Save As was opened on.
    pub(crate) fn saveas_picked(&mut self, path: PathBuf) -> Reply {
        let Some(s) = self.saveas.as_ref() else {
            return Reply::none();
        };
        let (path, how) = saveas::picked(Some(&s.dlg), path, self.quality);
        if !taken(&path) {
            return self.save_as(path, how);
        }
        let text = match path == s.from.path {
            true => {
                let alpha = s.from.frame.pixels.iter().any(|p| p >> 24 != 0xff);
                let bmp = how == Still::Bmp;
                let lost = Lost {
                    profile: s.from.profile_lost || (bmp && s.from.profile.rgb().is_some()),
                    exif: s.from.exif.lost_in(&how),
                    text: s.from.text.lost_in(&how),
                };
                let why = match how {
                    _ if s.from.animated => "animated",
                    Still::Jpg(_) => "jpeg",
                    Still::Bmp if alpha => "white",
                    _ => "other",
                };
                let (lost, text) = lost.selectors();
                tr!(
                    "replace-shown",
                    name = reprisefs::bincap::label(&path),
                    why = why,
                    lost = lost,
                    text = text
                )
            }
            false => tr!("replace", path = path.display().to_string()),
        };
        let text = match path == s.from.path && s.from.crop.is_some() {
            true => format!("{}\n\n{text}", tr!("crop-over")),
            false => text,
        };
        self.ask_replace(text, path, how);
        Reply::redraw_all()
    }

    fn save_as(&mut self, path: PathBuf, how: Still) -> Reply {
        let Some(s) = &self.saveas else {
            return Reply::redraw_all();
        };
        if let Some(q) = saveas::quality(&s.dlg) {
            self.quality = q;
        }
        let (from, to, encode) = (s.from.clone(), path.clone(), self.encoder);
        self.start_save(path, move || save_copy(&from, &to, &how, encode));
        Reply::redraw_all()
    }

    /// Image > Rotate and Flip: a JPEG's file is written facing `by` more; any other picture
    /// turns on screen and says so, and does not flip.
    pub(crate) fn turn(&mut self, by: Orient) -> Reply {
        match self.rewrite() {
            Some(Rewrite::Exif) => self.write_turn(by),
            Some(Rewrite::ScreenOnly(why)) => {
                let cw = match by {
                    Orient::CW => true,
                    Orient::CCW => false,
                    _ => return Reply::none(),
                };
                self.view.turn(cw);
                let why = match (why, self.over()) {
                    (Why::Type, Over::Whole) => "over",
                    _ => why.key(),
                };
                self.note = Some(tr!("turned-on-screen", why = why));
                Reply::redraw()
            }
            None => Reply::none(),
        }
    }

    pub(crate) fn rewrite(&self) -> Option<Rewrite> {
        let p = self.picture.as_ref()?;
        Some(match self.walk {
            Some(_) => Rewrite::ScreenOnly(Why::Copy),
            None => p.rewrite,
        })
    }

    fn write_turn(&mut self, by: Orient) -> Reply {
        let Some(from) = self.shown() else {
            return Reply::none();
        };
        self.start_save(from.path.clone(), move || turn_file(&from, by));
        Reply::redraw_all()
    }

    fn start_save(
        &mut self,
        path: PathBuf,
        work: impl FnOnce() -> Result<Saved, String> + Send + 'static,
    ) {
        let waker = self.waker.clone().unwrap_or_else(Waker::noop);
        match Worker::spawn("imageviewer-save", waker, work) {
            Ok(job) => {
                self.saving = Some(Saving {
                    job,
                    path,
                    close: false,
                    then: None,
                })
            }
            Err(e) => self.save_failed(&path, e.to_string()),
        }
    }

    fn save_failed(&mut self, path: &Path, error: String) {
        log::warn!("save {}: {error}", path.display());
        self.fail_save(&tr!(
            "save-failed",
            name = reprisefs::bincap::label(path),
            error = error
        ));
    }

    fn fail_save(&mut self, text: &str) {
        self.save_unread = true;
        match self.saveas.is_some() {
            true => self.fail_over(SAVE_AS, text),
            false => self.fail(text),
        }
    }

    pub(crate) fn holds_log_off(&self) -> Option<String> {
        if self.saving.is_some() {
            return Some(tr!("logout-saving"));
        }
        if self.save_unread {
            return Some(tr!("logout-save-unread"));
        }
        self.turn_unsaved().then(|| tr!("logout-turned"))
    }

    /// `path` holds a crop or a resized copy of the picture shown, which stays, so Next goes on
    /// from it.
    fn saved_beside(&mut self, path: &Path) {
        self.slide_due = None;
        self.end_crop();
        if self.in_folder() {
            self.folder.add(path);
            self.list_folder();
        }
        self.recent.record(path);
        self.note = Some(tr!("saved-as", name = reprisefs::bincap::label(path)));
    }

    /// A close box pressed meanwhile quits once the write lands with nothing to say; after a failed
    /// one the box shows and Save As stays.
    pub(crate) fn save_woke(&mut self) -> Option<Reply> {
        let done = self.saving.as_ref()?.job.ended()?;
        let Saving {
            path,
            mut close,
            then,
            ..
        } = self.saving.take()?;
        let missing = match done {
            Ok(Saved::As {
                profile_refused,
                exif_lost,
            }) => {
                let name = reprisefs::bincap::label(&path);
                let said = [
                    profile_refused.then(|| tr!("saved-without-profile", name = name.as_str())),
                    exif_lost.then(|| tr!("saved-without-exif", name = name.as_str())),
                ];
                let said: Vec<String> = said.into_iter().flatten().collect();
                (!said.is_empty()).then(|| said.join("\n\n"))
            }
            _ => None,
        };
        match done {
            Ok(Saved::As { .. }) => {
                let saved = self.saveas.take();
                let beside =
                    (saved.as_ref()).is_some_and(|s| s.from.edited() && s.from.path != path);
                match saved.and_then(|s| s.then) {
                    Some(Leave::Quit) if missing.is_none() => close = true,
                    Some(to @ (Leave::Step(_) | Leave::Show(_))) => {
                        let before = self.folder.current().map(Path::to_path_buf);
                        let stepping = matches!(to, Leave::Step(_));
                        if self.in_folder() {
                            self.folder.add(&path);
                            if self.order != crate::folder::BY_NAME {
                                self.list_folder();
                            }
                        }
                        self.go_to(to);
                        if stepping && self.folder.current() == before.as_deref() {
                            self.slide_due = None;
                            self.show(path);
                        }
                    }
                    Some(Leave::Quit) | None if beside => self.saved_beside(&path),
                    Some(Leave::Quit) | None => {
                        self.slide_due = None;
                        self.show_saved(path);
                    }
                }
            }
            Ok(Saved::Turned {
                canvas,
                bytes,
                fingerprint,
            }) => {
                self.turned(&path, canvas, bytes, fingerprint);
                match then {
                    Some(Leave::Quit) => close = true,
                    Some(to) => {
                        self.go_to(to);
                    }
                    None => {}
                }
            }
            // Only the screen still holds this picture, so it goes on to Save As.
            Ok(Saved::Changed) if self.turn_unsaved() => {
                if let Some(p) = &mut self.picture {
                    p.over = Over::Never;
                }
                self.saveas_dialog();
                if let Some(s) = &mut self.saveas {
                    s.then = match std::mem::take(&mut close) {
                        true => Some(Leave::Quit),
                        false => then,
                    };
                }
                self.fail_save(&tr!("over-changed", name = reprisefs::bincap::label(&path)));
            }
            Ok(Saved::Changed) => {
                close = false;
                self.fail_save(&tr!("file-changed", name = reprisefs::bincap::label(&path)));
                if self.folder.current() == Some(path.as_path()) {
                    self.load_current();
                }
            }
            Err(e) => {
                if then.is_some()
                    && let Some(p) = &mut self.picture
                {
                    p.over = Over::Never;
                }
                if std::mem::take(&mut close)
                    && let Some(s) = &mut self.saveas
                {
                    s.then = Some(Leave::Quit);
                }
                self.save_failed(&path, e);
            }
        }
        if let Some(text) = missing {
            close = false;
            self.fail_save(&text);
        }
        Some(Reply {
            quit: close,
            ..Reply::redraw_all()
        })
    }

    /// Keeps the zoom.
    fn turned(&mut self, path: &Path, canvas: Canvas, bytes: u64, fingerprint: u64) {
        if self.folder.current() != Some(path) {
            return;
        }
        if let Some(p) = self.picture.take() {
            self.reshow(Picture {
                frames: vec![(Arc::new(canvas), 0)],
                bytes,
                fingerprint,
                ..p
            });
        }
    }

    /// Whether a dialog or question is up or a Delete under way, which holds a slideshow on its
    /// picture.
    pub(crate) fn asking(&self) -> bool {
        self.open.is_some()
            || self.saveas.is_some()
            || self.resize.is_some()
            || self.saving.is_some()
            || !self.questions.is_empty()
            || !self.delete.is_empty()
            || !self.deleting.is_empty()
            || self.error.is_shown()
    }

    fn ask_replace(&mut self, text: String, path: PathBuf, how: Still) {
        let fields = msgbox::Fields {
            text,
            icon: self.warn_icon.clone(),
            buttons: vec![dlgtemplate::yes(), dlgtemplate::no()],
            default: 1,
            ..Default::default()
        };
        let b = MsgBox::on_template(tr!("name"), Template::MessageBox, fields);
        self.questions
            .ask_over(SAVE_AS, b, Question::Replace(path, how));
    }

    pub(crate) fn turn_unsaved(&self) -> bool {
        self.view.turns != 0 && matches!(self.rewrite(), Some(Rewrite::ScreenOnly(_)))
    }

    fn over(&self) -> Over {
        match (self.rewrite(), &self.picture) {
            (Some(Rewrite::ScreenOnly(Why::Type)), Some(p)) => p.over,
            _ => Over::Never,
        }
    }

    /// Asks first while the picture is turned on screen only. Yes writes the turn over the file
    /// when [`Over::Whole`], else opens Save As, and goes on once it is saved; No drops the turn.
    /// With Save As already up, a close waits for its save and a step does nothing.
    pub(crate) fn leave(&mut self, to: Leave) -> Reply {
        if !self.turn_unsaved() {
            return self.go_to(to);
        }
        if let Some(s) = &mut self.saveas {
            if to == Leave::Quit {
                s.then = Some(to);
            }
            return Reply::none();
        }
        if (self.questions.iter()).any(|(_, q)| matches!(q, Question::Leave(..))) {
            return Reply::none();
        }
        let name = (self.folder.current())
            .map(reprisefs::bincap::label)
            .unwrap_or_default();
        let over = self.over();
        let Message { text, lists, .. } = match over {
            Over::Whole => tr!("save-turn-over", name = name).into(),
            Over::Loses(l) => {
                let lines = [
                    (l.deep, "deep"),
                    (l.profile, "profile"),
                    (l.exif, "exif"),
                    (l.details, "details"),
                    (l.animated, "animated"),
                ];
                let lost: Vec<_> = (lines.into_iter())
                    .filter(|(lost, _)| *lost)
                    .map(|(_, what)| tr!("turn-loss", what = what))
                    .collect();
                Message::from(tr!("save-turn-loses", name = name))
                    .then(Message::list(&lost, 0))
                    .then(tr!("save-turn-copy"))
            }
            Over::Never => tr!("save-turn", name = name).into(),
        };
        let fields = msgbox::Fields {
            text,
            lists,
            icon: self.warn_icon.clone(),
            buttons: vec![dlgtemplate::yes(), dlgtemplate::no(), kit_tr!("cancel")],
            default: 0,
            ..Default::default()
        };
        let b = MsgBox::on_template(tr!("name"), Template::MessageBox, fields);
        self.questions.ask(b, Question::Leave(to, over));
        Reply::redraw_all()
    }

    fn go_to(&mut self, to: Leave) -> Reply {
        match to {
            Leave::Step(step) => self.step(step),
            Leave::Show(path) => {
                self.slide_due = None;
                self.show(path);
                Reply::redraw_all()
            }
            Leave::Quit => Reply {
                quit: true,
                ..Reply::none()
            },
        }
    }

    pub(crate) fn question_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self
            .questions
            .event(win, &ev, &self.dialog_text, &self.forms)
        {
            Answer::Closed(Question::Replace(path, how), Some(0)) => self.save_as(path, how),
            Answer::Closed(Question::Leave(to, Over::Whole), Some(0)) => {
                let Some(from) = self.shown() else {
                    return Reply::redraw_all();
                };
                let encode = self.encoder;
                self.start_save(from.path.clone(), move || turn_png(&from, encode));
                if let Some(s) = &mut self.saving {
                    s.then = Some(to);
                }
                Reply::redraw_all()
            }
            Answer::Closed(Question::Leave(to, _), Some(0)) => {
                self.saveas_dialog();
                if let Some(s) = &mut self.saveas {
                    s.then = Some(to);
                }
                Reply::redraw_all()
            }
            Answer::Closed(Question::Leave(to, _), Some(1)) => self.go_to(to),
            Answer::Closed(Question::Background(path), Some(b @ (0 | 1))) => self
                .background_on(&path, &answered_screens(b == 1, ctx))
                .and(Reply::redraw_all()),
            Answer::Closed(..) => Reply::redraw_all(),
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder as _;
    use reprisefs::pngturn::{Losses, chunk, crc32, with_chunks};

    #[test]
    fn only_a_jpeg_turns_in_its_file() {
        let jpeg = |exif: Option<&[u8]>| {
            let mut b = Vec::new();
            let mut enc = image::codecs::jpeg::JpegEncoder::new(&mut b);
            if let Some(exif) = exif {
                enc.set_exif_metadata(exif.to_vec()).unwrap();
            }
            enc.write_image(&[0; 12], 2, 2, image::ExtendedColorType::Rgb8)
                .unwrap();
            b
        };
        let tagged = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        assert_eq!(Rewrite::of(&jpeg(Some(tagged))), Rewrite::Exif);
        assert_eq!(Rewrite::of(&jpeg(None)), Rewrite::Exif, "a new segment");
        assert_eq!(
            Rewrite::of(&jpeg(Some(b"MM\0*\0\0\x10\0"))),
            Rewrite::ScreenOnly(Why::Exif(orient::Stuck::Unreadable)),
            "IFD0 past the segment"
        );
        let png = encode(Pixels::Rgb(&[0; 12]), 2, 2, &saveas::types(90)[0], None)
            .unwrap()
            .bytes;
        assert_eq!(Rewrite::of(&png), Rewrite::ScreenOnly(Why::Type));
        let bmp = encode(Pixels::Rgb(&[0; 12]), 2, 2, &Still::Bmp, None)
            .unwrap()
            .bytes;
        assert_eq!(Rewrite::of(&bmp), Rewrite::ScreenOnly(Why::Type));
    }

    #[test]
    fn a_jpeg_xl_copy_with_its_exif_box_still_decodes() {
        let tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        let how = saveas::types(90)[2];
        // Only where reprise-encode is installed: a build tree's test binary has none beside it.
        let Ok(coded) = encode(Pixels::Rgb(&[200; 12]), 2, 2, &how, None) else {
            return;
        };
        let tagged = exif::with_exif(&coded.bytes, &how, tiff).expect("a container");
        let d = (Decoders::default_set())
            .decode(&tagged, (u32::MAX, u32::MAX), Budget::viewer())
            .expect("decodes");
        assert_eq!((d.canvas.width, d.canvas.height), (2, 2));
        assert_eq!(exif::tiff_of(&tagged).as_deref(), Some(&tiff[..]));
    }

    #[test]
    fn only_a_png_of_pixel_chunks_alone_is_written_over_whole() {
        let png = encode(Pixels::Rgba(&[9; 16]), 2, 2, &saveas::types(90)[0], None)
            .unwrap()
            .bytes;
        assert_eq!(Over::of(&png), Over::Whole);
        let bmp = encode(Pixels::Rgb(&[0; 12]), 2, 2, &Still::Bmp, None)
            .unwrap()
            .bytes;
        assert_eq!(Over::of(&bmp), Over::Never, "not a PNG");
        assert_eq!(Over::of(&png[..png.len() - 6]), Over::Never, "cut short");
        let after_ihdr = |kind: &[u8; 4]| {
            let mut b = png[..33].to_vec();
            b.extend([0, 0, 0, 0]);
            b.extend(kind);
            b.extend(crc32(kind).to_be_bytes());
            b.extend(&png[33..]);
            b
        };
        assert_eq!(
            Over::of(&after_ihdr(b"ABCD")),
            Over::Never,
            "an unknown critical chunk"
        );
        let trailer = [&png[..], b"PK\x03\x04"].concat();
        assert_eq!(Over::of(&trailer), Over::Never, "bytes past the end");
        let lost = |kinds: &[&[u8; 4]]| {
            let mut b = png.clone();
            for k in kinds {
                b = [&b[..33], &after_ihdr(k)[33..45], &b[33..]].concat();
            }
            Over::of(&b)
        };
        assert_eq!(
            lost(&[b"sBIT", b"cICP"]),
            Over::Loses(Losses {
                profile: true,
                details: true,
                ..Losses::default()
            })
        );
        assert_eq!(
            lost(&[b"iCCP", b"sRGB"]),
            Over::Loses(Losses {
                profile: true,
                ..Losses::default()
            })
        );
        assert_eq!(lost(&[b"sRGB", b"gAMA", b"cHRM", b"pHYs"]), Over::Whole);
        let tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let exif = chunk(*b"eXIf", tiff).unwrap();
        assert_eq!(
            Over::of(&with_chunks(&png, std::slice::from_ref(&exif)).unwrap()),
            Over::Whole
        );
        let exif_lost = Over::Loses(Losses {
            exif: true,
            ..Losses::default()
        });
        let mut bad_crc = exif.clone();
        *bad_crc.last_mut().unwrap() ^= 1;
        let long = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x04\0\0\0\x01\0\0\0\x06\0\0\0\0";
        let end = png.len() - 12;
        let (kept, unread) = (ExifFate::Kept, ExifFate::Lost);
        for (file, want, fate, why) in [
            (
                with_chunks(&png, &[exif.clone(), exif.clone()]),
                Over::Whole,
                kept,
                "twice",
            ),
            (
                with_chunks(&png, &[chunk(*b"eXIf", long).unwrap()]),
                Over::Whole,
                kept,
                "a LONG Orientation",
            ),
            (
                Some([&png[..end], &exif, &png[end..]].concat()),
                exif_lost,
                kept,
                "after IDAT, where the screen shows no facing from it",
            ),
            (
                with_chunks(&png, &[bad_crc]),
                exif_lost,
                unread,
                "a wrong CRC",
            ),
            (
                with_chunks(&png, &[chunk(*b"eXIf", b"").unwrap()]),
                exif_lost,
                unread,
                "an IFD0 that does not parse",
            ),
        ] {
            let file = file.unwrap();
            assert_eq!(Over::of(&file), want, "{why}");
            assert_eq!(
                ExifFate::of(&file),
                fate,
                "{why}: what Save As does with it"
            );
        }
        let details = Over::Loses(Losses {
            details: true,
            ..Losses::default()
        });
        assert_eq!(lost(&[b"pHYs", b"pHYs"]), details, "twice");
        let phys = |crc: u32| {
            let mut c = [0, 0, 0, 9].to_vec();
            c.extend(b"pHYs\0\0\0\x01\0\0\x10\0\x01");
            c.extend(crc.wrapping_add(crc32(&c[4..])).to_be_bytes());
            [&png[..33], &c, &png[33..]].concat()
        };
        assert_eq!(Over::of(&phys(0)), Over::Whole);
        assert_eq!(Over::of(&phys(1)), details, "a wrong CRC");
        let end = png.len() - 12;
        let after_idat = [&png[..end], &after_ihdr(b"gAMA")[33..45], &png[end..]].concat();
        assert_eq!(Over::of(&after_idat), details, "out of its place");
        assert_eq!(
            Over::of(&[&after_ihdr(b"pHYs")[..45], &after_ihdr(b"ABCD")[33..]].concat()),
            Over::Never,
            "an unknown critical chunk beside a carried one"
        );
        assert_eq!(
            lost(&[b"acTL"]),
            Over::Loses(Losses {
                animated: true,
                ..Losses::default()
            })
        );
    }
}
