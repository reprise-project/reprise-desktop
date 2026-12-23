//! New, Open and Save as the document sees them, and the unsaved-changes prompt.

use super::*;
use std::time::Instant;

impl Notepad {
    /// Writes the document over its file, on the save job; a file another program wrote since it
    /// was opened or saved asks first. False when there is nowhere to write yet (the caller opens
    /// Save As), when it did not write, or while the write is out.
    pub(crate) fn save(&mut self) -> bool {
        self.save_in(self.format, Some(self.stamp))
    }

    /// The box over a save whose file another program wrote, with [`SHOW_OTHER`] unless it is
    /// `gone`.
    fn changed_box(&self, path: &Path, gone: bool) -> MsgBox {
        let name = file_label(path);
        let mut buttons = vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")];
        if !gone {
            buttons.push(tr!("show-other-text"));
        }
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text: tr!("changed-on-disk", name = name),
                icon: self.warn_icon.clone(),
                buttons,
                default: 1,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }

    /// Yes writes over the other program's change, the file as `seen` when the box came up, and runs
    /// the action waiting on the save; one that changed again asks again. No keeps the file and
    /// drops the action. [`SHOW_OTHER`] does as No and opens the file in a
    /// Notepad of its own, so both texts can be read and edited before the next save asks again.
    pub(crate) fn changed_answered(&mut self, seen: Option<Seen>, answer: Option<usize>) -> Reply {
        if answer != Some(0) {
            self.pending.cancelled();
            let show = self.path.as_ref().filter(|_| answer == Some(SHOW_OTHER));
            let argv = show
                .and_then(|p| std::path::absolute(p).ok())
                .map(|p| vec!["reprise-notepad".into(), p.into()]);
            return Reply {
                spawn: argv.into_iter().collect(),
                ..Reply::redraw_all()
            };
        }
        let ok = self.save_in(self.format, Some(seen.map(Stamp::from)));
        self.after_save(ok)
    }

    /// What follows a save that `ok` says wrote or not: nothing while a box or job it raised
    /// waits; else the action waiting on it runs, or is dropped when it did not write.
    pub(crate) fn after_save(&mut self, ok: bool) -> Reply {
        if self.save_waits() {
            return Reply::redraw_all();
        }
        match self.pending.saved(ok) {
            Some(action) => self.run_pending(action),
            None => Reply::redraw_all(),
        }
    }

    /// Writes the document over its file in `format` and adopts it; a file that is no longer as
    /// `unchanged` stamps it, None for one that was not there, asks first. A format that cannot hold the text writes nothing
    /// and asks whether to save in UTF-8.
    fn save_in(&mut self, format: Format, unchanged: Option<Option<Stamp>>) -> bool {
        let Some(p) = self.path.clone() else {
            return false;
        };
        // A file shown a page at a time is written only by Save As's copy.
        if self.paged.is_some() {
            return false;
        }
        self.origin_known();
        let plain = self.origin_read.is_none() && self.zip_entry.is_none();
        let bytes = match plain && format.holds(self.edit.lines()) {
            true => encode(self.edit.lines(), format),
            false => None,
        };
        let look = saving::Look {
            path: p.clone(),
            unchanged,
            rescued: None,
            read_only: plain,
            taken: false,
            bytes,
        };
        match self.start_save(saving::Kind::Save(format), look, self.event_win) {
            Some(found) => self.save_found(p, format, found),
            None => false,
        }
    }

    /// What a save's job found at `p`: a box, the loop's own checks, or the write adopted.
    pub(crate) fn save_found(&mut self, p: PathBuf, format: Format, found: saving::Found) -> bool {
        use saving::Found;
        match found {
            Found::Changed(seen) => {
                let b = self.changed_box(&p, seen.is_none());
                self.ask(b, Ask::Changed(seen));
                false
            }
            Found::ReadOnly(why) => {
                let b = match &self.locked_zip {
                    Some(zip) => self.locked_box(&p, zip),
                    None => self.read_only_box(&p, why),
                };
                self.ask(b, Ask::ReadOnly);
                false
            }
            Found::Recovery | Found::Taken | Found::Cancelled => false,
            Found::Clear => self.save_held(&p, format),
            Found::Written(Ok(()), stamp) => {
                self.format = format;
                self.recent.record(&p);
                self.stamp = stamp;
                self.edit.mark_saved();
                self.forget_rescued();
                true
            }
            Found::Written(Err(e), _) => {
                self.save_failed(&p, &e);
                false
            }
        }
    }

    /// The loop's checks that held a save's write: the zip the copy came out of is still read,
    /// `format` cannot hold the text, or the copy goes back into its zip.
    fn save_held(&mut self, p: &Path, format: Format) -> bool {
        self.origin_known();
        if let Some((zip, _)) = &self.origin_read {
            let b = self.still_reading_box(p, zip);
            self.ask(b, Ask::ReadOnly);
            return false;
        }
        if !format.holds(self.edit.lines()) {
            let b = self.unheld_box(p, format);
            self.ask(b, Ask::Unheld(None));
            return false;
        }
        if self.zip_entry.is_some() {
            self.format = format;
            if self.zip_entry.as_ref().is_some_and(|z| z.2) {
                self.update_zip();
            } else {
                let b = self.update_box(p);
                self.ask(b, Ask::Update);
            }
            return false;
        }
        // The zip's read ended as no zip while the job looked: the write is still to do.
        self.save_in(format, None)
    }

    /// Whether a save is waiting on a box (the file changed on disk, takes no writes, or its
    /// encoding cannot hold the text), on its job, or on its write into a zip.
    fn save_waits(&self) -> bool {
        self.saving()
            || self.zip_save.running()
            || (self.asks.iter()).any(|(_, ask)| {
                matches!(
                    ask,
                    Ask::Changed(_) | Ask::ReadOnly | Ask::Update | Ask::Unheld(None)
                )
            })
    }

    fn update_box(&self, path: &Path) -> MsgBox {
        let zip = self
            .zip_entry
            .as_ref()
            .map_or_else(String::new, |(z, _, _)| file_label(z));
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text: tr!("update-archive", name = file_label(path), archive = zip),
                icon: self.warn_icon.clone(),
                buttons: vec![
                    reprisekit::kit_tr!("yes"),
                    reprisekit::kit_tr!("no"),
                    reprisekit::kit_tr!("cancel"),
                ],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }

    /// Yes starts writing the document into its zip, and the action waiting on the save waits on
    /// that; No opens Save As as a read-only file's OK does; Cancel, Escape and the close box
    /// drop the action.
    pub(crate) fn update_answered(&mut self, answer: Option<usize>) -> Reply {
        match answer {
            Some(0) if self.zip_save.running() => return Reply::redraw_all(),
            Some(0) => self.agree_to_zip(),
            Some(1) => return self.read_only_answered(Some(0)),
            _ => {
                self.pending.cancelled();
                return Reply::redraw_all();
            }
        }
        if !self.update_zip() {
            self.pending.cancelled();
        }
        Reply::redraw_all()
    }

    /// Notes a Yes to updating the zip the document came out of, so its saves stop asking.
    fn agree_to_zip(&mut self) {
        if let Some(z) = &mut self.zip_entry {
            z.2 = true;
        }
    }

    /// Starts the job writing the document into the zip it came out of, and then over its copy.
    /// Its windows take no input until it ends ([`Notepad::zip_saved`]); refused while one runs.
    pub(crate) fn update_zip(&mut self) -> bool {
        let (Some(p), Some((zip, inner, _))) = (self.path.clone(), self.zip_entry.clone()) else {
            return false;
        };
        if self.zip_save.running() {
            return false;
        }
        let Some(bytes) = encode(self.edit.lines(), self.format) else {
            return false;
        };
        let names = (file_label(&p), file_label(&zip));
        let wake = self.waker.clone();
        let undo = match cfg!(test) {
            true => reprisefs::undo::SharedUndo::default(),
            false => reprisefs::undo::SharedUndo::session(),
        };
        let job = reprisefs::extract::ArchiveJob::update_entry(
            zip,
            inner,
            bytes,
            Some(p),
            undo,
            move || {
                if let Some(w) = &wake {
                    w.wake();
                }
            },
        );
        let kind = reprisekit::controls::copyprogress::Kind::Compress;
        self.zip_save.start(job, kind, names, self.waker.as_ref())
    }

    /// The save into a zip ended: once it landed the document is saved and the action waiting
    /// on the save runs; a failure raises its box, and it and a Cancel drop the action.
    pub(crate) fn zip_saved(&mut self, ended: repriseapp::jobbox::Ended) -> Reply {
        use repriseapp::jobbox::Ended;
        match ended {
            Ended::Done => {
                self.stamped_anew(self.path.as_deref().and_then(Stamp::of));
                self.edit.mark_saved();
                self.forget_rescued();
                match self.pending.saved(true) {
                    Some(action) => self.run_pending(action),
                    None => Reply::redraw_all(),
                }
            }
            Ended::Failed(text) => {
                log::warn!("update a zip: {text}");
                self.fail(&text);
                self.pending.cancelled();
                Reply::redraw_all()
            }
            Ended::Cancelled => {
                self.pending.cancelled();
                Reply::redraw_all()
            }
        }
    }

    pub(crate) fn read_only_box(&self, path: &Path, why: std::io::ErrorKind) -> MsgBox {
        let name = file_label(path);
        let text = match why {
            std::io::ErrorKind::ReadOnlyFilesystem => tr!("read-only-drive", name = name),
            _ => tr!("read-only", name = name),
        };
        ok_box(text, self.warn_icon.clone()).sounding(repriseapp::sound::Event::Warning)
    }

    /// The read-only box of a copy out of the password-protected zip `zip`.
    fn locked_box(&self, path: &Path, zip: &Path) -> MsgBox {
        let text = tr!(
            "locked-archive",
            name = file_label(path),
            archive = file_label(zip)
        );
        ok_box(text, self.warn_icon.clone()).sounding(repriseapp::sound::Event::Warning)
    }

    /// Save's box while [`crate::read_origin`] still reads the zip the copy came out of.
    fn still_reading_box(&self, path: &Path, zip: &Path) -> MsgBox {
        let text = tr!(
            "archive-still-reading",
            name = file_label(path),
            archive = file_label(zip)
        );
        ok_box(text, self.warn_icon.clone()).sounding(repriseapp::sound::Event::Warning)
    }

    /// OK opens Save As on the file's name; Escape and the close box drop the action waiting.
    pub(crate) fn read_only_answered(&mut self, answer: Option<usize>) -> Reply {
        if answer != Some(0) {
            self.pending.cancelled();
            return Reply::redraw_all();
        }
        self.saveas_dialog();
        Reply::redraw_all()
    }

    pub(crate) fn unheld_box(&self, path: &Path, format: Format) -> MsgBox {
        let name = file_label(path);
        let encoding = encoding_name(format.encoding);
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text: tr!("cannot-hold", name = name, encoding = encoding),
                icon: self.warn_icon.clone(),
                buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }

    /// Yes saves in UTF-8 instead, to `save_as` (Save As's pick) or else over the document's
    /// file. No writes nothing: Save As stays up, and a Save says the file was not saved and drops
    /// the action waiting on it.
    pub(crate) fn unheld_answered(
        &mut self,
        save_as: Option<PathBuf>,
        answer: Option<usize>,
    ) -> Reply {
        let utf8 = self.format.utf8();
        match (save_as, answer) {
            (Some(path), Some(0)) => {
                self.pending.becomes_utf8(&path);
                self.saveas_write_in(path, utf8)
            }
            (None, Some(0)) => {
                if let Some(path) = &self.path {
                    self.pending.becomes_utf8(path);
                }
                let ok = self.save_in(utf8, None);
                self.after_save(ok)
            }
            (Some(_), _) => Reply::redraw_all(),
            (None, _) => {
                self.pending.cancelled();
                let name = self.path.as_deref().map(file_label).unwrap_or_default();
                self.fail(&tr!("not-saved", name = name));
                Reply::redraw_all()
            }
        }
    }

    pub(crate) fn save_failed(&mut self, path: &Path, e: &std::io::Error) {
        log::warn!("save {}: {e}", path.display());
        self.fail(&match e.kind() {
            std::io::ErrorKind::NotConnected
            | std::io::ErrorKind::ReadOnlyFilesystem
            | std::io::ErrorKind::StorageFull
            | std::io::ErrorKind::QuotaExceeded => {
                tr!(
                    "save-failed-why",
                    name = file_label(path),
                    why = reprisekit::ioerr::why(e)
                )
            }
            _ => tr!("save-failed", path = path.display().to_string()),
        });
    }

    /// Says why the open of `path` failed. `no` is the No answered before it, which the
    /// undecodable file's question and the Open dialog carry on.
    pub(crate) fn open_failed(&mut self, path: &Path, e: &std::io::Error, no: Option<Discard>) {
        log::warn!("open {}: {e}", path.display());
        if let Some(bad) = e
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Undecodable>())
        {
            let text = tr!(
                "undecodable",
                path = path.display().to_string(),
                encoding = encoding_name(bad.encoding)
            );
            self.ask(
                self.lossy_box(text),
                Ask::Lossy(bad.lossy.clone(), None, no),
            );
            return;
        }
        self.keep_discarding(no);
        self.fail(&open_failed_text(path, e));
    }

    /// Asks whether to open a lossy copy, `text` saying of what.
    fn lossy_box(&self, text: String) -> MsgBox {
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text,
                icon: self.warn_icon.clone(),
                buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }

    /// The lossy copy's Yes: shown as Untitled, so a save cannot write the replaced characters
    /// over the file.
    pub(crate) fn show_lossy(&mut self, text: &str) {
        let line_end = document::LineEnd::of(text);
        let format = Format {
            line_end,
            ..Format::default()
        };
        self.show_document(text, format, None, None);
    }

    /// Reads the settings file on [`Notepad::home`], waiting [`START_WAIT`]; past it this run keeps
    /// the defaults and never writes the file, which holds settings it did not read.
    pub(crate) fn load_settings(&mut self) {
        let Some(path) = self.settings_path.clone() else {
            return;
        };
        match self.home().ask(START_WAIT, move || settings::load(&path)) {
            Some(s) => self.take_settings(s),
            None => {
                log::warn!("the settings file does not answer; this run keeps the defaults");
                self.settings_path = None;
            }
        }
    }

    /// Writes the settings on [`Notepad::home`]; a close waits for it.
    pub(crate) fn save_settings(&mut self) {
        if let Some(path) = self.settings_path.clone() {
            let s = self.settings.clone();
            self.writes = Some(self.home().send(move || settings::save(&path, &s)));
        }
    }

    /// Whether a write queued on [`Notepad::home`] has not landed.
    pub(crate) fn writing(&self) -> bool {
        !self.recycling.is_empty() || (self.writes.as_ref()).is_some_and(|w| !w.finished())
    }

    /// Offers the recovery files no other Notepad holds, one prompt at a time, each claimed while
    /// its prompt waits; one without text is removed instead. The dir is listed on
    /// [`Notepad::home`] for [`START_WAIT`], and past it they are offered at the next start.
    pub(crate) fn offer_recovered(&mut self) {
        let Some(dir) = self.rescue_dir.clone() else {
            return;
        };
        let files = self.home().ask(START_WAIT, move || {
            let claims = reprisefs::recovery::claim_found(&dir, "txt").into_iter();
            claims
                .filter(|c| {
                    let empty = document::recovered_nothing(c.path());
                    if empty && let Err(e) = std::fs::remove_file(c.path()) {
                        log::warn!("remove {}: {e}", c.path().display());
                    }
                    !empty
                })
                .map(|c| (recovered_name(c.path()), c))
                .collect::<Vec<_>>()
        });
        let files = files.unwrap_or_else(|| {
            log::warn!("the recovery dir does not answer; its files are offered at the next start");
            Vec::new()
        });
        let count = files.len();
        for (i, (name, claim)) in files.into_iter().enumerate() {
            let prompt = self.recovered_box(&name, i + 1, count);
            self.ask(prompt, Ask::Recovered(claim, name));
        }
    }

    /// Whom `ev`, for window `win` at `now`, is for. The recovery box has its keys, but who types as
    /// the first one comes up may not have seen it: a letter it has no button for, or any within
    /// [`TYPING_REST`], starts typing in the text, and then only a click, Escape, Alt with a letter
    /// or losing the keyboard ends that.
    pub(crate) fn meant_for(&mut self, win: WinId, ev: &Event, now: Instant) -> MeantFor {
        if !self.offers_in(win) {
            return MeantFor::Box;
        }
        let Typing { answered, keys } = self.typing;
        let since = |t| now.saturating_duration_since(t);
        let resting = matches!(keys, Keys::Rest(t) if since(t) < TYPING_REST);
        match ev {
            Event::Key(k) if types(k) => {
                let starts = !answered && starts_typing(k) && (resting || !self.answers(k));
                if starts || keys == Keys::Text {
                    self.typing.keys = Keys::Text;
                    return MeantFor::Text;
                }
                if !resting {
                    return MeantFor::Box;
                }
                // Typing that runs on into a later box must not come to answer it.
                if answered {
                    self.typing.keys = Keys::Rest(now);
                }
                MeantFor::Nobody
            }
            // The box asks for no paste, so this is the one a Ctrl+V in the text asked for.
            Event::Pasted(_) => MeantFor::Text,
            Event::Focus(true) if keys == Keys::New => {
                self.typing.keys = Keys::Rest(now);
                MeantFor::Box
            }
            Event::Focus(false) | Event::Pointer(PointerInput::Press { .. }) => {
                self.typing.keys = Keys::Box;
                MeantFor::Box
            }
            _ => MeantFor::Box,
        }
    }

    /// Whether `k` is the underlined letter of a button of the box up.
    fn answers(&self, k: &KeyInput) -> bool {
        let Some(EditKey::Insert(typed)) = &k.edit else {
            return false;
        };
        // The box takes no longer text, as an input method commits it, for a letter.
        let mut chars = typed.chars();
        let (Some(letter), None) = (chars.next(), chars.next()) else {
            return false;
        };
        let letter = letter.to_lowercase().next();
        let buttons = self.asks.up().map(|(b, _)| &b.fields.buttons);
        buttons.is_some_and(|b| b.iter().any(|label| access_key(label) == letter))
    }

    /// Whether the recovery box is up in `win`.
    fn offers_in(&self, win: WinId) -> bool {
        self.asks.win() == Some(win) && matches!(self.asks.up(), Some((_, Ask::Recovered(..))))
    }

    fn recovered_box(&self, name: &str, index: usize, count: usize) -> MsgBox {
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text: tr!("recovered", name = name, index = index, count = count),
                icon: self.warn_icon.clone(),
                buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }

    /// Yes opens the text of the file `claim` holds as an unsaved document of the file it belongs
    /// to ([`document::Origin`]), else as an Untitled one: here over an untouched Untitled, else in
    /// a Notepad of its own ([`Notepad::open_accepted`]), so the document open stays. No sends the
    /// file to the Recycle Bin, or says it stays when the bin refuses it. After either the next
    /// file is offered. Closing the prompt keeps the files not answered for the next start.
    pub(crate) fn recovered_answered(
        &mut self,
        claim: Claim,
        name: String,
        answer: Option<usize>,
    ) -> Reply {
        self.typing = Typing {
            answered: true,
            keys: Keys::New,
        };
        match answer {
            Some(0) => {
                let file = claim.path().to_path_buf();
                let opening = self.opening() || self.recovering.is_some();
                if self.path.is_some() || self.dirty() || opening {
                    self.accepted.push(claim);
                } else {
                    self.open_recovered(file, Some(claim));
                }
            }
            Some(_) => self.recycle(claim, name),
            None => {
                self.asks.withdraw(|ask| matches!(ask, Ask::Recovered(..)));
            }
        }
        Reply::redraw_all()
    }

    /// Opens the texts answered Yes that this window has no room for, each in a Notepad of its own,
    /// which claims its file in turn. They wait for the last box: a window that came up before
    /// would cover the next question and take the keys meant for it.
    pub(crate) fn open_accepted(&mut self) -> Reply {
        if !self.asks.is_empty() {
            return Reply::none();
        }
        let accepted = std::mem::take(&mut self.accepted);
        Reply {
            spawn: accepted.iter().map(|c| recovered_argv(c.path())).collect(),
            ..Reply::none()
        }
    }

    /// The worker that reads and writes Notepad's files under home, waking the loop after each
    /// job once the loop runs.
    pub(crate) fn home(&mut self) -> &reprisexdg::worker::Worker {
        let wake = self.home_wake.clone();
        self.home.get_or_insert_with(|| {
            reprisexdg::worker::Worker::waking("notepad-home", move || {
                if let Some(w) = wake.get() {
                    w.wake();
                }
            })
        })
    }

    /// Sends the file `claim` holds, offered as `name`, to the Recycle Bin, waiting
    /// [`RECOVERY_WAIT`] for it; a refusal that comes later is told on a wake
    /// ([`Notepad::take_recycled`]).
    fn recycle(&mut self, claim: Claim, name: String) {
        let home = self.home();
        let stuck = home.stuck();
        let answer = home.send(move || {
            let file = claim.path();
            reprisefs::recovery::recycle(file, &recycled_name(file))
        });
        match (!stuck).then(|| answer.wait(RECOVERY_WAIT)).flatten() {
            Some(Err(e)) => self.fail(&recycle_failed(&name, &e)),
            Some(Ok(())) => {}
            None => self.recycling.push((name, answer)),
        }
    }

    /// Tells each refusal of the Recycle Bin that came since, a recycle that panicked as one;
    /// whether one did.
    pub(crate) fn take_recycled(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let mut refused = Vec::new();
        self.recycling.retain(|(name, a)| {
            let error = match a.try_take() {
                Ok(Ok(())) => return false,
                Err(TryRecvError::Empty) => return true,
                Ok(Err(e)) => e,
                Err(TryRecvError::Disconnected) => std::io::ErrorKind::Interrupted.into(),
            };
            refused.push(recycle_failed(name, &error));
            false
        });
        for text in &refused {
            self.fail(text);
        }
        !refused.is_empty()
    }

    /// Opens recovery file `file`, directly in the recovery dir and not a link, as unsaved text,
    /// read on [`Notepad::home`] and claimed there unless `claim` holds it already; past
    /// [`RECOVERY_WAIT`], [`Notepad::take_recovering`] opens it.
    pub(crate) fn open_recovered(&mut self, file: PathBuf, claim: Option<Claim>) {
        let (dir, at) = (self.rescue_dir.clone(), file.clone());
        let home = self.home();
        let stuck = home.stuck();
        let answer = home.send(move || {
            if !dir.as_deref().is_some_and(|dir| is_recovery_file(dir, &at)) {
                return (Claim::unlocked(&at), None);
            }
            let claim = claim.or_else(|| reprisefs::recovery::claim(&at));
            let claim = claim.unwrap_or_else(|| Claim::unlocked(&at));
            (claim, Some(read_or_page_recovered(&at)))
        });
        match (!stuck).then(|| answer.wait(RECOVERY_WAIT)).flatten() {
            Some((claim, read)) => self.recovered_read(claim, read, true),
            None => self.recovering = Some((file, answer)),
        }
    }

    /// A recovery file's read that came after [`RECOVERY_WAIT`]: its text opens over an untouched
    /// Untitled with no open out, else in a Notepad of its own, so the document open stays.
    pub(crate) fn take_recovering(&mut self) -> Option<Reply> {
        use std::sync::mpsc::TryRecvError;
        let (claim, read) = match self.recovering.as_ref()?.1.try_take() {
            Ok(read) => read,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                let file = &self.recovering.as_ref()?.0;
                let interrupted = std::io::ErrorKind::Interrupted.into();
                (Claim::unlocked(file), Some(Err(interrupted)))
            }
        };
        self.recovering = None;
        if self.path.is_some() || self.dirty() || self.opening() {
            self.accepted.push(claim);
        } else {
            self.recovered_read(claim, read, false);
        }
        Some(Reply::redraw_all())
    }

    /// Shows what the read of the recovery file `claim` holds found, keeping the claim while the
    /// text is open; None is a file that is no recovery file. A damaged file's question comes
    /// before the next offer when the read is `at_once`, while that offer has not shown.
    fn recovered_read(&mut self, claim: Claim, read: RecoveredRead, at_once: bool) {
        let file = claim.path().to_path_buf();
        let Some(read) = read else {
            log::warn!("recover {}: not a recovery file", file.display());
            let path = file.display().to_string();
            self.fail(&tr!("recovered-refused", path = path));
            return;
        };
        match read {
            Ok(Recovered::Whole(text, format, None)) => {
                self.show_document(&text, format, None, None);
                self.recovered_shown(claim);
            }
            Ok(Recovered::Whole(text, _, Some(of))) => {
                self.show_document(&text, of.format, Some(of.path), of.stamp);
                self.recovered_shown(claim);
            }
            Ok(Recovered::Paged(opened)) => {
                let name = unread_name(&file);
                self.open_paged_recovered(claim, &name, *opened);
            }
            Err(e) => self.recovery_failed(claim, &e, at_once),
        }
    }

    /// A damaged file offers its lossy copy; any other failure leaves the file for the next
    /// start.
    fn recovery_failed(&mut self, claim: Claim, e: &std::io::Error, at_once: bool) {
        use std::io::ErrorKind;
        log::warn!("recover {}: {e}", claim.path().display());
        let name = unread_name(claim.path());
        if let Some(bad) = e.get_ref().and_then(|e| e.downcast_ref::<Undecodable>()) {
            let text = tr!(
                "recovered-undecodable",
                name = name,
                encoding = encoding_name(bad.encoding)
            );
            let (b, k) = (
                self.lossy_box(text),
                Ask::Lossy(bad.lossy.clone(), Some(claim), None),
            );
            match at_once {
                true => self.asks.ask_first_over(self.event_win, b, k),
                false => self.ask(b, k),
            }
            return;
        }
        match e.kind() {
            ErrorKind::NotFound => self.fail(&tr!("recovered-gone", name = name)),
            _ => self.fail(&tr!("recovered-unread", name = name, error = e.to_string())),
        }
    }

    /// Whether `path` names the recovery file of the document shown, through a link or not.
    pub(crate) fn rescued_is(&self, path: &Path) -> bool {
        (self.rescued.as_ref()).is_some_and(|r| document::same_file(r.path(), path))
    }

    /// Save changes; for a copy out of a zip it names, its Yes also updates the zip, so the save
    /// asks nothing more. A zip read only after the box went up gets its own question.
    fn savechanges_box(&self) -> MsgBox {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let doc = (self.path.as_deref())
            .and_then(name)
            .unwrap_or_else(|| tr!("untitled"));
        let text = match self.zip_entry.as_ref().and_then(|(zip, _, _)| name(zip)) {
            Some(zip) => reprisekit::kit_tr!(
                "save-changes-archive",
                kind = "text",
                name = doc,
                archive = zip
            ),
            None => reprisekit::kit_tr!("save-changes", kind = "text", name = doc),
        };
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text,
                icon: self.warn_icon.clone(),
                buttons: vec![
                    reprisekit::kit_tr!("yes"),
                    reprisekit::kit_tr!("no"),
                    reprisekit::kit_tr!("cancel"),
                ],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }

    /// Runs `action` on a clean document; on a dirty one it waits on Save changes, which is
    /// asked once however often the action is. Open closes first, since the prompt's Yes may
    /// open Save As.
    pub(crate) fn confirm_then(&mut self, action: PendingAction) -> Reply {
        let Some(action) = self.pending.ask(action, self.dirty()) else {
            self.open = None;
            self.discarding = None;
            if !(self.asks.iter()).any(|(_, ask)| matches!(ask, Ask::SaveChanges(_))) {
                self.ask_savechanges();
            }
            return Reply::redraw_all();
        };
        self.run_pending(action)
    }

    /// Raises Save changes over the text as it is now: its No discards only that text.
    fn ask_savechanges(&mut self) {
        self.origin_known();
        let b = self.savechanges_box();
        self.ask(b, Ask::SaveChanges(Discard::of(self.edit.lines())));
    }

    pub(crate) fn run_pending(&mut self, action: PendingAction) -> Reply {
        match action {
            // The window hides and the wake that lands the last write quits, or the one at
            // CLOSE_WAIT.
            PendingAction::Quit if self.writing() || self.still_writing() => {
                if let Some(path) = self.still_writing_to() {
                    log::warn!("notepad: quit waits for the write to {}", path.display());
                }
                let wait = repriseapp::CLOSE_WAIT;
                self.closing = Some(std::time::Instant::now() + wait);
                if let Some(waker) = &self.waker {
                    waker.wake_after(wait);
                }
                Reply::redraw_all()
            }
            PendingAction::Quit => Reply {
                quit: true,
                ..Default::default()
            },
            PendingAction::New => {
                self.edit = MultiEdit::new("");
                self.paged = None;
                self.format = Format::default();
                self.view = View::default();
                self.path = None;
                self.adopt_origin(None);
                Reply::redraw_all()
            }
            PendingAction::Open => {
                self.open_dialog();
                Reply::redraw_all()
            }
            PendingAction::OpenFile(path) => {
                self.open_file(path, None, crate::opening::Missing::New);
                Reply::redraw_all()
            }
            PendingAction::OpenRecent(path) => {
                self.open_file(path, None, crate::opening::Missing::Fails);
                Reply::redraw_all()
            }
            PendingAction::Pick(path, read_as) => self.open_picked(path, read_as),
            PendingAction::Lossy(text, recovered) => {
                self.show_lossy(&text);
                if let Some(file) = recovered {
                    self.recovered_shown(file);
                }
                Reply::redraw_all()
            }
        }
    }

    /// With nowhere to write yet, Save As opens and the action keeps waiting on it.
    pub(crate) fn savechanges_yes(&mut self) -> Reply {
        if self.path.is_none() {
            self.saveas_dialog();
            return Reply::redraw_all();
        }
        self.agree_to_zip();
        let ok = self.save();
        self.after_save(ok)
    }

    /// Yes saves, No discards the changes, and either runs the action waiting; Cancel, Escape and
    /// the close box drop it. A No after the text changed under the box (`asked`), such as by a
    /// late paste, asks again rather than discard what was never asked about.
    pub(crate) fn savechanges_answered(&mut self, asked: Discard, button: Option<usize>) -> Reply {
        match button {
            Some(0) => self.savechanges_yes(),
            Some(1) if !asked.covers(self.edit.lines()) => {
                self.ask_savechanges();
                Reply::redraw_all()
            }
            Some(1) => {
                let action = self.pending.discarded();
                // An open discards the text once a file opens: a Cancel or a failure keeps it.
                match &action {
                    Some(
                        PendingAction::Open
                        | PendingAction::OpenFile(_)
                        | PendingAction::OpenRecent(_)
                        | PendingAction::Pick(..),
                    ) => {
                        self.discarding = Some(asked);
                    }
                    _ => {
                        self.edit.mark_saved();
                        self.forget_rescued();
                    }
                }
                match action {
                    Some(action) => self.run_pending(action),
                    None => Reply::redraw_all(),
                }
            }
            _ => {
                self.pending.cancelled();
                Reply::redraw_all()
            }
        }
    }
}

/// The button of [`Notepad::changed_box`] that opens the file as it is on disk.
const SHOW_OTHER: usize = 2;

/// The command line of a Notepad that opens the text of recovery file `file` ([`RECOVERED`]).
pub(crate) fn recovered_argv(file: &Path) -> Vec<std::ffi::OsString> {
    vec!["reprise-notepad".into(), RECOVERED.into(), file.into()]
}

/// How a recovery prompt names `file`: its document's name, and an Untitled one's first line,
/// read from the file, so only jobs on [`Notepad::home`] call it.
fn recovered_name(file: &Path) -> String {
    const LINE_CHARS: usize = 40;
    let untitled = tr!("untitled");
    let stem = reprisefs::recovery::stem(file).unwrap_or(&untitled);
    if stem != untitled {
        return stem.to_string();
    }
    let Ok((text, _)) = read_recovered(file, document::MAX_OPEN_BYTES) else {
        return untitled;
    };
    match first_words(text.lines(), LINE_CHARS) {
        Some(line) => tr!("recovered-untitled", line = line),
        None => untitled,
    }
}

/// The first of `lines` that is not blank, cut to `max` characters: how a text with no file is
/// told from another.
pub(crate) fn first_words(
    lines: impl IntoIterator<Item = impl AsRef<str>>,
    max: usize,
) -> Option<String> {
    lines.into_iter().find_map(|line| {
        let line = line.as_ref().trim();
        match line.char_indices().nth(max) {
            Some((cut, _)) => Some(format!("{}...", line[..cut].trim_end())),
            None => (!line.is_empty()).then(|| line.to_string()),
        }
    })
}

/// [`recovered_name`] without a read: an Untitled document is named so.
fn unread_name(file: &Path) -> String {
    let untitled = tr!("untitled");
    reprisefs::recovery::stem(file)
        .unwrap_or(&untitled)
        .to_string()
}

fn recycle_failed(name: &str, e: &std::io::Error) -> String {
    tr!("recycle-failed", name = name, error = e.to_string())
}

/// Whether `file` is a recovery file directly in `dir`, and not a link; a file gone meanwhile
/// passes, so its read says it is gone.
fn is_recovery_file(dir: &Path, file: &Path) -> bool {
    file.parent() == Some(dir)
        && reprisefs::recovery::stem(file).is_some()
        && match file.symlink_metadata() {
            Ok(meta) => meta.is_file(),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
}

/// A recovery file's read: None for a file that is no recovery file.
pub(crate) type RecoveredRead = Option<std::io::Result<Recovered>>;

/// What [`Notepad::open_recovered`]'s job answers: the claim on the file, unlocked when another
/// holds it, and its read.
pub(crate) type Rescue = (Claim, RecoveredRead);

/// A recovery file's text, or one too large to read whole opened a page at a time.
pub(crate) enum Recovered {
    /// With the file it belongs to.
    Whole(String, Format, Option<document::Origin>),
    Paged(Box<crate::paged::Opened>),
}

/// Reads recovery file `file` whole, or opens it a page at a time when it is too large to.
fn read_or_page_recovered(file: &Path) -> std::io::Result<Recovered> {
    match read_recovered(file, MAX_RECOVERED_BYTES) {
        Ok((text, format)) => Ok(Recovered::Whole(text, format, document::Origin::of(file))),
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Ok(Recovered::Paged(Box::new(
            crate::paged::page_recovered(file),
        ))),
        Err(e) => Err(e),
    }
}

/// How long the start waits for the settings file and the recovery dir's listing before it goes
/// on without them. Tests wait as long as it takes.
const START_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    reprisexdg::worker::WAIT
};

/// How long a change to the recovery dir is waited for before the loop goes on. Tests wait as
/// long as it takes.
pub(crate) const RECOVERY_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    repriseapp::listjob::WAIT
};

/// Where the keys go while a recovery box is up ([`Notepad::meant_for`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Typing {
    /// A box was answered, so whoever did it knows of the next: no key starts typing under it.
    pub(crate) answered: bool,
    pub(crate) keys: Keys,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Keys {
    /// The box has not had the keyboard yet.
    #[default]
    New,
    /// The box got the keyboard then: within [`TYPING_REST`] no key answers.
    Rest(Instant),
    Text,
    Box,
}

/// Whom an event for a box's window is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeantFor {
    Box,
    Text,
    /// Too soon after the box came up to answer it, and no typing either.
    Nobody,
}

/// How long after a recovery box came up a key is still not an answer. Tests type as slowly as
/// they run.
pub(crate) const TYPING_REST: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    form::CONSENT_ARM
};

/// Whether `k` types in the text or moves the caret there; a copy or cut does not.
fn types(k: &KeyInput) -> bool {
    let entered = matches!(k.sym, keysym::RETURN | keysym::KP_ENTER | keysym::TAB);
    let edits = (k.edit.as_ref()).is_some_and(|e| !matches!(e, EditKey::Copy | EditKey::Cut));
    !k.mods.alt && (entered || edits)
}

/// Whether `k` types a character or pastes; a Space alone is no typing yet.
fn starts_typing(k: &KeyInput) -> bool {
    let starts = match &k.edit {
        Some(EditKey::Insert(s)) => s != " ",
        Some(EditKey::Paste) => true,
        _ => false,
    };
    !k.mods.alt && starts
}

/// The name a declined recovery file takes in the Recycle Bin: its document's, and for an
/// Untitled one the time its text was kept.
fn recycled_name(file: &Path) -> String {
    let name = reprisefs::recovery::binned_name(file, &tr!("untitled"));
    tr!("recycled-name", name = name)
}

/// `p`'s file name as the boxes show it; empty for a path with none.
fn file_label(p: &Path) -> String {
    (p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}
