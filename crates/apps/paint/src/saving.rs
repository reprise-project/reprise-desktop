//! Saving the picture on a job of its own, so a drive that stopped answering never holds the
//! window. The windows take no input until the save lands, so the picture stays as it was written.
//! A slow save shows a box, whose Cancel stops a job that has not begun to write. A write already
//! under way runs to its end and counts as no save: until then another save to its file is refused,
//! and a quit waits for it with no window.

use super::*;
use crate::doc::Loss;
use crate::file::Said;
use crate::files::{After, Dest, same_file};
use reprisefs::exif::Fate;
use reprisefs::names;
use reprisefs::stillfile::{Coded, Still};
use reprisekit::controls::copyprogress::SHOW_AFTER;

use reprisexdg::worker::{Answer, Worker};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

/// Before a save's or an open's box comes up. Tests wait as long as it takes.
pub(crate) const WAIT: Duration = if cfg!(test) { Duration::from_secs(60) } else { SHOW_AFTER };

/// For what a job reads beside its own file, which may lie on a share that no longer answers.
const ASIDE_WAIT: Duration =
    if cfg!(test) { Duration::from_secs(60) } else { reprisexdg::worker::WAIT };

/// None past [`ASIDE_WAIT`].
pub(crate) fn aside<T: Send + 'static>(read: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    Worker::new("paint-aside").ask(ASIDE_WAIT, read)
}

/// By name, or through a link when both folders answer.
pub(crate) fn one_file(a: &Path, b: &Path) -> bool {
    let (x, y) = (a.to_path_buf(), b.to_path_buf());
    a == b || aside(move || same_file(&x, &y)) == Some(true)
}

/// None while `job` runs, Some(None) for one that died.
pub(crate) fn ended<T>(job: &Answer<T>) -> Option<Option<T>> {
    match job.try_take() {
        Ok(done) => Some(Some(done)),
        Err(TryRecvError::Disconnected) => Some(None),
        Err(TryRecvError::Empty) => None,
    }
}

pub(crate) struct Saving {
    job: Answer<Found>,
    how: Still,
    to: Dest,
    /// The main window's close box was pressed meanwhile: it is acted on once the save ends.
    pub(crate) close: bool,
    /// Set by the job as it begins to write or by Cancel, whichever comes first; the other gives up.
    settled: Arc<AtomicBool>,
}

/// A write that Cancel came too late for.
pub(crate) struct Late {
    path: PathBuf,
    job: Answer<Found>,
}

/// What a job looks at before it writes to `path`.
struct Look {
    path: PathBuf,
    /// The files that cancelled saves still write.
    late: Vec<PathBuf>,
    /// The recovery file the picture came from, whose name is refused: the save would end by
    /// deleting it.
    rescued: Option<PathBuf>,
    /// Whether another file having the name stops the write.
    taken: bool,
    /// The picture's own file.
    own: Option<PathBuf>,
    /// Copy To asks nothing about the picture's own file.
    copy: bool,
    /// What a save over the picture's own file loses.
    loses: Option<Loss>,
    /// That file as Paint last read or wrote it.
    stamp: Option<Stamp>,
    wrote: Wrote,
    /// What [`reprisefs::recovery::beside`] said of it.
    beside: Option<PathBuf>,
    /// The file whose comment the new one takes.
    comment_of: Option<PathBuf>,
}

/// The first look that stopped a save, or its end.
enum Found {
    StillWriting,
    /// `ReadOnlyFilesystem` for the drive, else the file's mode.
    ReadOnly(ErrorKind),
    Recovery,
    Taken,
    Loses(Loss),
    Changed(Seen),
    /// Before it wrote.
    Cancelled,
    /// For the zip, which has a job of its own.
    Encoded(Coded),
    Failed(String),
    /// A write that failed and left the file [`reprisefs::ops::damaged`].
    Damaged(String),
    Written {
        stamp: Option<Stamp>,
        /// What [`reprisefs::recovery::beside`] says of the file.
        beside: Option<PathBuf>,
        /// Over the picture's own file.
        own: bool,
        profile_refused: bool,
        /// Of the file written.
        exif: Fate,
    },
}

/// For a job that died.
fn stopped() -> Found {
    Found::Failed(reprisekit::kit_tr!("encode-stopped"))
}

fn ok() -> Vec<String> {
    vec![reprisekit::kit_tr!("ok")]
}

fn save_failed(path: &Path, why: &str) -> String {
    log::warn!("save {}: {why}", path.display());
    tr!("save-failed", path = reprisefs::netshare::shown_path(path), error = why)
}

fn save(l: Look, encode: impl FnOnce() -> Result<Coded, String>, settled: &AtomicBool) -> Found {
    let path = l.path.as_path();
    if l.late.iter().any(|late| one_file(late, path)) {
        return Found::StillWriting;
    }
    if let Some(why) = reprisefs::ops::write_refused(path) {
        return Found::ReadOnly(why);
    }
    if l.rescued.is_some_and(|rescued| one_file(&rescued, path)) {
        return Found::Recovery;
    }
    let unsaved = |e: &std::io::Error| Found::Failed(reprisefs::ops::save_why(path, e));
    let there = match reprisefs::ops::stat_there(path) {
        Ok(there) => there,
        Err(e) => return unsaved(&e),
    };
    // A link that leads nowhere has the name too.
    if l.taken && (there.is_some() || repriseapp::filedlg::taken(path)) {
        return Found::Taken;
    }
    let own = l.own.is_some_and(|own| one_file(&own, path));
    let over = own && !l.copy;
    if let Some(loss) = l.loses.filter(|_| over) {
        return Found::Loses(loss);
    }
    let away = || l.beside.as_deref().is_some_and(|folder| !reprisefs::recovery::private(folder));
    let now = there.as_ref().map(|there| Seen::there(path, there));
    match now {
        // Its encrypted drive went and may have left a folder on plain storage.
        None if over && away() => return Found::Failed(reprisekit::kit_tr!("folder-away")),
        Some(now)
            if over
                && !l.stamp.is_some_and(|s| s.holds(path, now))
                && !l.wrote.holds(path, now) =>
        {
            return Found::Changed(now);
        }
        // One that is gone is no change: the save replaces nothing.
        _ => {}
    }
    let coded = match encode() {
        Ok(coded) => coded,
        Err(why) => return Found::Failed(why),
    };
    if settled.swap(true, Ordering::AcqRel) {
        return Found::Cancelled;
    }
    let listed = now.and_then(|now| now.listed);
    let stamp = match l.wrote.write(path, there.as_ref(), listed, &coded.bytes) {
        Ok(stamp) => stamp,
        Err(e) if e.kind() == ErrorKind::WouldBlock => {
            let now = reprisefs::ops::stat_there(path).ok().flatten().or(there);
            return match now.filter(|_| over) {
                Some(now) => Found::Changed(Seen::there(path, &now)),
                None => Found::Taken,
            };
        }
        Err(e) if reprisefs::ops::damaged(&e) => {
            return Found::Damaged(reprisefs::ops::save_why(path, &e));
        }
        Err(e) => return unsaved(&e),
    };
    if let Some(from) = l.comment_of {
        let to = l.path.clone();
        if aside(move || reprisefs::meta::carry_summary(&from, &to)).is_none() {
            log::warn!("the old file does not answer; its comment is not carried");
        }
    }
    let beside = reprisefs::recovery::beside(path);
    let exif = Fate::of(&coded.bytes);
    Found::Written { stamp, beside, own, profile_refused: coded.profile_refused, exif }
}

impl Paint {
    /// Runs `work` on a thread of its own, which wakes the loop at its end.
    pub(crate) fn send<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Answer<T> {
        Worker::waking("paint-job", repriseapp::waker().waking()).send(work)
    }

    /// With the job's [`ended`] when that comes within [`Paint::wait`].
    pub(crate) fn job<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> (Answer<T>, Option<Option<T>>) {
        let job = self.send(work);
        let done = match self.wait.is_zero() {
            true => None,
            false => job.wait(self.wait).map(Some).or_else(|| ended(&job)),
        };
        (job, done)
    }

    /// Refused while a save runs. `taken`: a file that has the name is asked about first.
    pub(crate) fn start_save(&mut self, how: Still, to: Dest, taken: bool) -> Reply {
        if self.saving.is_some() || self.zip_save.running() {
            return Reply::redraw_all();
        }
        self.reap();
        let (img, said) = match &to {
            Dest::Copy(_, pic) => (pic.clone(), Said::color_of(&self.doc)),
            _ => {
                // A paste may have landed under the box that asked.
                self.doc.finish();
                (self.doc.img.clone(), Said::of(&self.doc))
            }
        };
        let encoder = self.encoder;
        let encode = move || file::encode_with(&img, &how, &said, encoder);
        let loses = self.doc.untold_loss(&how);
        let copy = matches!(to, Dest::Copy(..));
        let look = to.path().map(|path| {
            let elsewhere = self.path.as_deref() != Some(path);
            Look {
                path: path.to_path_buf(),
                late: self.late.iter().map(|late| late.path.clone()).collect(),
                rescued: self.rescued.clone(),
                taken: taken && (copy || elsewhere),
                own: self.path.clone(),
                copy,
                loses,
                stamp: self.stamp,
                wrote: self.wrote.clone(),
                beside: self.beside.clone(),
                comment_of: (self.path.clone())
                    .filter(|_| elsewhere && matches!(to, Dest::File(_, After::SaveAs))),
            }
        });
        let settled = Arc::<AtomicBool>::default();
        let job_settled = settled.clone();
        let (job, done) = self.job(move || match (look, loses) {
            (Some(look), _) => save(look, encode, &job_settled),
            (None, Some(loss)) => Found::Loses(loss),
            (None, None) => encode().map_or_else(Found::Failed, Found::Encoded),
        });
        if let Some(found) = done {
            return self.save_found(how, to, found.unwrap_or_else(stopped));
        }
        self.working(tr!("saving", name = names::of(&self.file_of(&to))));
        self.saving = Some(Saving { job, how, to, close: false, settled });
        Reply::redraw_all()
    }

    fn file_of(&self, to: &Dest) -> PathBuf {
        (to.path().or(self.path.as_deref())).map_or_else(PathBuf::new, Path::to_path_buf)
    }

    /// The box, above any other, whose Cancel lets go of the save or the open it names. It leaves
    /// the main window its close box, so nothing else lets go of a button held there.
    pub(crate) fn working(&mut self, text: String) {
        self.bar.close();
        self.ribbon.close();
        self.let_go();
        let b = MsgBox::ask(tr!("name"), text, Some(repriseapp::box_icon(repriseapp::INFO_ICON)))
            .buttons(vec![reprisekit::kit_tr!("cancel")], 0);
        self.prompt.ask_first_over(MAIN, b, Prompt::Working);
    }

    /// `win` shows [`Paint::working`]'s box.
    pub(crate) fn is_working(&self, win: WinId) -> bool {
        self.prompt.win() == Some(win) && matches!(self.prompt.up(), Some((_, Prompt::Working)))
    }

    /// What waited on the save is dropped, and the picture stays unsaved.
    pub(crate) fn stop_working(&mut self) {
        self.prompt.withdraw(|p| *p == Prompt::Working);
        self.stop_loading();
        let Some(Saving { job, to, settled, .. }) = self.saving.take() else {
            return;
        };
        self.after_save = None;
        if settled.swap(true, Ordering::AcqRel)
            && let Some(path) = to.path()
        {
            // The file may end as something else than the picture shown.
            if self.path.as_deref() == Some(path) {
                self.doc.file_changed();
            }
            let path = path.to_path_buf();
            self.late.push(Late { path, job });
        }
    }

    /// Lets go of the cancelled saves whose write ended. Only one that damaged the file says so.
    pub(crate) fn reap(&mut self) {
        for late in std::mem::take(&mut self.late) {
            match ended(&late.job).map(|found| found.unwrap_or_else(stopped)) {
                None => self.late.push(late),
                Some(Found::Damaged(why)) => {
                    if self.path.as_ref() == Some(&late.path) {
                        self.doc.file_changed();
                    }
                    // A No to "Save changes" would let the changes go before this is read.
                    let b = self.question(save_failed(&late.path, &why), ok(), 0);
                    self.prompt.ask_ahead(b, Prompt::NotSaved);
                }
                Some(_) => {}
            }
        }
    }

    /// On `Event::Wake`; None while the save is still out. A close box pressed meanwhile follows
    /// the save, unless the save raises a box: Paint would end before anyone reads it.
    pub(crate) fn save_woke(&mut self) -> Option<Reply> {
        self.reap();
        let found = ended(&self.saving.as_ref()?.job)?.unwrap_or_else(stopped);
        let Saving { how, to, close, .. } = self.saving.take()?;
        self.prompt.withdraw(|p| *p == Prompt::Working);
        let to = match to {
            Dest::Zip(_) if close => Dest::Zip(Some(Then::Quit)),
            Dest::File(path, After::Then(None)) if close => {
                Dest::File(path, After::Then(Some(Then::Quit)))
            }
            to => to,
        };
        let boxes = self.prompt.len();
        let landed = self.save_found(how, to, found);
        let boxed = self.prompt.len() > boxes;
        Some(match close && !boxed && !self.zip_save.running() {
            true => landed.and(self.confirm(Then::Quit)),
            false => landed,
        })
    }

    fn save_found(&mut self, how: Still, to: Dest, found: Found) -> Reply {
        let path = self.file_of(&to);
        match found {
            Found::Cancelled => {}
            Found::StillWriting => {
                self.save_refused(tr!("save-still-writing", name = names::of(&path)));
            }
            Found::ReadOnly(why) => self.read_only(&path, why, to),
            Found::Recovery => {
                self.save_refused(tr!("saveas-recovery-file", path = path.display().to_string()))
            }
            Found::Taken => {
                let text = reprisefs::dialogops::taken_text(&path);
                self.ask_to_lose(text, Prompt::Overwrite(path, how));
            }
            Found::Loses(loss) => {
                let (said, text) = loss.said.selectors();
                let gone = |gone: bool| if gone { "lost" } else { "none" };
                let text = tr!(
                    "save-loses",
                    name = names::of(&path),
                    lost = said,
                    text = text,
                    frames = gone(loss.frames),
                    depth = gone(loss.depth)
                );
                self.ask_to_lose(text, Prompt::Loses(how, to));
            }
            Found::Changed(seen) => {
                let text = reprisekit::kit_tr!("changed-on-disk", name = names::of(&path));
                self.ask_to_lose(text, Prompt::Changed(how, to, seen));
            }
            Found::Encoded(coded) => {
                self.profile_refused = coded.profile_refused;
                if let Dest::Zip(then) = to {
                    self.update_zip(coded.bytes, then);
                }
            }
            Found::Failed(why) | Found::Damaged(why) => match (&to, &self.zip_entry) {
                (Dest::Zip(_), Some((entry, _))) => {
                    let text = reprisefs::zipwrite::failure(&entry.zip, &why);
                    log::warn!("save into a zip: {why}");
                    self.save_refused(text);
                }
                _ => {
                    if self.doc.dirty && self.path.as_ref() == Some(&path) {
                        self.doc.file_changed();
                    }
                    self.save_refused(save_failed(&path, &why));
                }
            },
            Found::Written { stamp, beside, own, profile_refused, exif } => {
                self.profile_refused = profile_refused;
                let copy = !own && how != Still::Bmp && matches!(to, Dest::File(..));
                let untold = self.doc.untold.filter(|_| copy);
                self.left_out = untold
                    .map(|u| (u.exif.missing_in(exif), self.doc.text.lost_beside(&how)))
                    .unwrap_or_default();
                return self.written(to, stamp, beside, own);
            }
        }
        Reply::redraw_all()
    }

    fn written(
        &mut self,
        to: Dest,
        stamp: Option<Stamp>,
        beside: Option<PathBuf>,
        own: bool,
    ) -> Reply {
        let (path, after) = match to {
            Dest::File(path, after) => (path, after),
            Dest::Copy(..) => {
                if own {
                    self.doc.file_changed();
                    self.stamp = stamp;
                }
                self.close_saveas();
                return Reply::redraw_all();
            }
            Dest::Zip(_) => return Reply::redraw_all(),
        };
        self.recent.record(&path);
        self.doc.dirty = false;
        self.doc.untold = None;
        self.stamp = stamp;
        self.beside = beside;
        self.forget_rescued();
        let then = match after {
            After::Then(then) => then,
            After::SaveAs => {
                self.close_saveas();
                self.path = Some(path);
                self.zip_entry = None;
                self.locked_zip = None;
                self.after_save.take()
            }
        };
        self.saved(then)
    }

    /// For the picture's own file the box's OK opens Save As.
    fn read_only(&mut self, path: &Path, why: ErrorKind, to: Dest) {
        let name = names::of(path);
        let own = self.path.as_deref() == Some(path);
        let text = match self.locked_zip.as_deref().filter(|_| own) {
            Some(zip) => tr!("locked-archive", name = name, archive = names::of(zip)),
            None if why == ErrorKind::ReadOnlyFilesystem => tr!("read-only-drive", name = name),
            None => tr!("read-only", name = name),
        };
        match to {
            Dest::File(_, After::Then(then)) => {
                self.ask(text, ok(), 0, Prompt::ReadOnly(then));
            }
            _ => self.save_refused(text),
        }
    }

    /// A box that holds a quit and a log off until it is read.
    pub(crate) fn save_refused(&mut self, text: String) {
        self.ask(text, ok(), 0, Prompt::NotSaved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitmap::BLACK;
    use crate::files::Loaded;
    use crate::tests::{answer, key, press_close, prompt_text, test_ctx};
    use repriseapp::filedlg::Driven;
    use reprisebus::testbus::until;
    use std::sync::mpsc::{Receiver, Sender, channel};

    const PNG: Still = Still::Png(reprisefs::stillfile::PngLevel::Default);

    /// Holds the next save's encoder until its sender lets it go.
    static HELD: Mutex<Option<Receiver<()>>> = Mutex::new(None);
    /// One test at a time holds a save.
    static TURN: Mutex<()> = Mutex::new(());

    fn held_encoder(img: &Bitmap, how: &Still, profile: Option<&[u8]>) -> Result<Coded, String> {
        let held = reprisebus::mutex::lock(&HELD).take();
        if let Some(held) = held {
            let _ = held.recv();
        }
        file::encode(img, how, profile)
    }

    /// `photo.png`, changed since it was opened, that came from the recovery file `kept.png`, with
    /// Ctrl+S pressed on it and its encoder held.
    fn held_save(dir: &Path) -> (Paint, Ctx, Sender<()>) {
        let (path, kept) = (dir.join("photo.png"), dir.join("kept.png"));
        for file in [&path, &kept] {
            file::save(&Bitmap::new(3, 2, WHITE), file, &PNG).unwrap();
        }
        let mut p = Paint::new(Some(path));
        p.rescued = Some(kept);
        p.doc.img.set(1, 1, BLACK);
        p.doc.dirty = true;
        p.encoder = held_encoder;
        p.wait = Duration::ZERO;
        let (go, held) = channel();
        *reprisebus::mutex::lock(&HELD) = Some(held);
        let mut ctx = test_ctx();
        p.event(MAIN, key(0x73, true), &mut ctx);
        assert!(p.saving.is_some(), "the save is out");
        // Another save's encoder must not take the hold.
        while reprisebus::mutex::lock(&HELD).is_some() {
            std::thread::yield_now();
        }
        (p, ctx, go)
    }

    /// As the job does right before its write.
    fn begin_write(p: &Paint) -> Arc<AtomicBool> {
        let settled = p.saving.as_ref().unwrap().settled.clone();
        settled.store(true, Ordering::Release);
        settled
    }

    fn escape(p: &mut Paint, ctx: &mut Ctx) {
        let win = p.prompt.win().expect("a box is up");
        p.event(win, key(0xff1b, false), ctx);
    }

    fn wake_until(p: &mut Paint, ctx: &mut Ctx, done: impl Fn(&Paint, &Reply) -> bool) {
        until("its end", || {
            let reply = p.event(MAIN, Event::Wake, ctx);
            done(p, &reply)
        });
    }

    #[test]
    fn a_save_that_does_not_end_refuses_keys_and_cancel_gives_the_changed_picture_back() {
        let _turn = reprisebus::mutex::lock(&TURN);
        let dir = tempfile::tempdir().unwrap();
        let (mut p, mut ctx, _go) = held_save(dir.path());
        assert_eq!(prompt_text(&p).as_deref(), Some("Saving photo.png..."));
        let invert = |p: &mut Paint, ctx: &mut Ctx| {
            p.event(MAIN, key(0x69, true), ctx);
            p.fx.applying
        };
        assert!(!invert(&mut p, &mut ctx));
        press_close(&mut p, &mut ctx);
        escape(&mut p, &mut ctx);
        assert!(p.saving.is_none() && p.prompt.is_empty() && p.late.is_empty());
        assert!(p.doc.dirty && p.rescued.as_ref().unwrap().exists());
        assert!(invert(&mut p, &mut ctx), "the window takes keys again");
    }

    #[test]
    fn a_save_that_a_drive_or_a_locked_zip_refuses_names_it_and_ok_opens_save_as() {
        use reprisefs::archivecopy::ZipOrigin;
        let path = PathBuf::from("/run/media/ann/DISC/dunes.png");
        let mut p = Paint::new(None);
        for (zip, said) in [
            (
                Some(ZipOrigin::Locked("/home/u/Locked.zip".into())),
                "dunes.png came out of the password-protected compressed folder Locked.zip, which \
                 cannot be updated.",
            ),
            (None, "The drive dunes.png is on is read-only."),
        ] {
            let (doc, stamp) = (Doc::new(Bitmap::new(2, 2, BLACK)), None);
            p.opened(path.clone(), Ok(Loaded { doc, stamp, beside: None, zip }), false);
            let to = Dest::File(path.clone(), After::Then(Some(Then::Quit)));
            let refused = Found::ReadOnly(ErrorKind::ReadOnlyFilesystem);
            assert!(!p.save_found(PNG, to, refused).quit);
            let text = prompt_text(&p).unwrap();
            assert_eq!(text.lines().next(), Some(said));
            answer(&mut p, Some(0));
            assert!(p.saveas.take().is_some());
            assert_eq!(p.after_save.take(), Some(Then::Quit));
        }
    }

    #[test]
    fn a_save_writes_nothing_into_the_folder_that_an_encrypted_drive_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.png");
        file::save(&Bitmap::new(3, 2, WHITE), &path, &PNG).unwrap();
        let mut p = Paint::new(Some(path.clone()));
        p.beside = Some(dir.path().to_path_buf());
        std::fs::remove_file(&path).unwrap();
        p.doc.dirty = true;
        p.save();
        let text = prompt_text(&p).unwrap();
        assert!(text.ends_with("not there. Its drive may be locked or unplugged."), "{text}");
        assert!(!path.exists() && p.doc.dirty);
    }

    fn look(path: &Path) -> Look {
        Look {
            path: path.to_path_buf(),
            late: Vec::new(),
            rescued: None,
            taken: false,
            own: None,
            copy: false,
            loses: None,
            stamp: None,
            wrote: Wrote::default(),
            beside: None,
            comment_of: None,
        }
    }

    #[test]
    fn save_as_asks_about_a_file_that_got_the_name_while_the_picture_was_encoded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.png");
        let encode = || {
            std::fs::write(&path, "theirs").unwrap();
            Ok(b"ours".to_vec().into())
        };
        let found = save(Look { taken: true, ..look(&path) }, encode, &AtomicBool::new(false));
        assert!(matches!(found, Found::Taken));
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
    }

    #[test]
    fn a_cancelled_job_leaves_the_file_alone_and_a_save_keeps_its_link_and_mode() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let (file, path) = (dir.path().join("photo.png"), dir.path().join("link.png"));
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o640)).unwrap();
        symlink("photo.png", &path).unwrap();
        for cancelled in [true, false] {
            let encode = || Ok(b"new".to_vec().into());
            let found = save(look(&path), encode, &AtomicBool::new(cancelled));
            assert_eq!(matches!(found, Found::Cancelled), cancelled);
            let held: &[u8] = if cancelled { b"old" } else { b"new" };
            assert_eq!(std::fs::read(&file).unwrap(), held);
        }
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!((path.is_symlink(), mode & 0o777), (true, 0o640));
    }

    #[test]
    fn a_write_that_lands_after_cancel_is_no_save_and_no_other_save_overtakes_it() {
        let _turn = reprisebus::mutex::lock(&TURN);
        let dir = tempfile::tempdir().unwrap();
        let (mut p, mut ctx, go) = held_save(dir.path());
        let (path, kept) = (p.path.clone().unwrap(), p.rescued.clone().unwrap());
        press_close(&mut p, &mut ctx);
        let settled = begin_write(&p);
        escape(&mut p, &mut ctx);
        assert_eq!(p.holds_log_off().unwrap(), "The picture is still being saved");

        p.wait = WAIT;
        let link = dir.path().join("link.png");
        std::os::unix::fs::symlink("photo.png", &link).unwrap();
        for same in [path.clone(), link] {
            p.start_save(PNG, Dest::File(same, After::Then(None)), false);
            assert!(
                prompt_text(&p).is_some_and(|t| t.starts_with("An earlier save is still writing "))
            );
            answer(&mut p, Some(0));
        }
        p.saveas_dialog();
        p.saveas.as_mut().unwrap().1 = Some(p.doc.img.clone());
        let elsewhere = dir.path().join("copy.png");
        p.saveas_driven(Driven::Picked(elsewhere.clone()));
        assert!(elsewhere.exists(), "a save to another file waits for nothing");

        assert_ne!(file::load(&path).unwrap(), p.doc.img);
        settled.store(false, Ordering::Release);
        go.send(()).unwrap();
        wake_until(&mut p, &mut ctx, |p, reply| {
            assert!(!reply.quit);
            p.late.is_empty()
        });
        assert_eq!(file::load(&path).unwrap(), p.doc.img);
        assert!(p.doc.dirty && p.prompt.is_empty() && kept.exists());
        p.event(MAIN, key(0x73, true), &mut ctx);
        assert!(p.prompt.is_empty() && !p.doc.dirty, "no other program wrote the file");
    }

    #[test]
    fn a_quit_waits_with_no_window_for_a_cancelled_saves_write_and_comes_back_when_it_damaged_the_file()
     {
        let _turn = reprisebus::mutex::lock(&TURN);
        for damages in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (mut p, mut ctx, go) = held_save(dir.path());
            let path = p.path.clone().unwrap();
            let settled = begin_write(&p);
            escape(&mut p, &mut ctx);
            press_close(&mut p, &mut ctx);
            assert!(!answer(&mut p, Some(1)).quit);
            assert!(p.hidden());
            if damages {
                p.late[0].job = p.send(|| Found::Damaged("gone".into()));
            }
            settled.store(false, Ordering::Release);
            go.send(()).unwrap();
            wake_until(&mut p, &mut ctx, |p, reply| reply.quit || !p.hidden());
            assert_eq!(p.hidden(), !damages);
            if damages {
                assert!(prompt_text(&p).unwrap().starts_with("Paint cannot save "));
                assert!(p.doc.dirty, "a close asks again");
            } else {
                assert_eq!(file::load(&path).unwrap(), p.doc.img);
            }
        }
    }

    #[test]
    fn a_cancelled_write_that_fails_says_so_ahead_of_save_changes_only_if_it_damaged_the_file() {
        let _turn = reprisebus::mutex::lock(&TURN);
        for damages in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (mut p, mut ctx, go) = held_save(dir.path());
            let settled = begin_write(&p);
            escape(&mut p, &mut ctx);
            press_close(&mut p, &mut ctx);
            let asked = p.prompt.win();
            if damages {
                p.late[0].job = p.send(|| Found::Damaged("gone".into()));
            }
            std::fs::remove_dir_all(dir.path()).unwrap();
            settled.store(false, Ordering::Release);
            go.send(()).unwrap();
            wake_until(&mut p, &mut ctx, |p, _| p.late.is_empty());
            if damages {
                assert!(prompt_text(&p).unwrap().starts_with("Paint cannot save "));
                assert_ne!(p.prompt.win(), asked, "no box turns into another");
                answer(&mut p, Some(0));
            }
            let up = p.prompt.up().map(|(_, what)| what);
            assert_eq!(up, Some(&Prompt::SaveChanges(Then::Quit)));
        }
    }

    #[test]
    fn a_file_not_there_yet_is_the_one_of_its_name_through_a_linked_folder() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("real")).unwrap();
        std::os::unix::fs::symlink("real", at("linked")).unwrap();
        std::fs::write(at("real/old.png"), "old").unwrap();
        for (a, b, one) in [
            ("real/new.png", "linked/new.png", true),
            ("real/old.png", "linked/old.png", true),
            ("real/new.png", "linked/other.png", false),
            ("real/old.png", "linked/new.png", false),
            ("real/new.png", "new.png", false),
            ("gone/new.png", "missing/new.png", false),
        ] {
            assert_eq!(one_file(&at(a), &at(b)), one, "{a} {b}");
        }
    }

    #[test]
    fn a_copy_over_the_pictures_own_file_cancelled_as_it_writes_marks_the_picture_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.png");
        file::save(&Bitmap::new(3, 2, WHITE), &path, &PNG).unwrap();
        let mut p = Paint::new(Some(path.clone()));
        p.wait = Duration::ZERO;
        let turn_and_back = |p: &mut Paint| {
            p.doc.turn(reprisefs::orient::Orient::CW);
            p.doc.undo();
            p.doc.dirty
        };
        assert!(!turn_and_back(&mut p));
        p.start_save(PNG, Dest::Copy(path, Bitmap::new(1, 1, BLACK)), false);
        begin_write(&p);
        p.stop_working();
        assert!(p.doc.dirty && turn_and_back(&mut p));
    }
}
