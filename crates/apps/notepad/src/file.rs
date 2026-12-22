//! New, Open and Save as the document sees them, and the unsaved-changes prompt.

use super::*;
use std::time::Instant;

impl Notepad {
    /// Writes the document over its file, on the save job; a file another program wrote since it
    /// was opened or saved asks first. False when there is nowhere to write yet (the caller opens
    /// Save As), when it did not write, or while the write is out.
    pub(crate) fn save(&mut self) -> bool {
        self.save_in(self.format, true)
    }

    fn changed_box(&self, path: &Path) -> MsgBox {
        let name = file_label(path);
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text: tr!("changed-on-disk", name = name),
                icon: self.warn_icon.clone(),
                buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                default: 1,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
    }

    /// Yes writes over the other program's change and runs the action waiting on the save; No
    /// keeps the file and drops the action.
    pub(crate) fn changed_answered(&mut self, answer: Option<usize>) -> Reply {
        if answer != Some(0) {
            self.pending.cancelled();
            return Reply::redraw_all();
        }
        let ok = self.save_in(self.format, false);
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

    /// Writes the document over its file in `format` and adopts it; with `look_changed` a file
    /// another program wrote since asks first. A format that cannot hold the text writes nothing
    /// and asks whether to save in UTF-8.
    fn save_in(&mut self, format: Format, look_changed: bool) -> bool {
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
            unchanged: look_changed.then_some(self.stamp),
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
            Found::Changed => {
                let b = self.changed_box(&p);
                self.ask(b, Ask::Changed);
                false
            }
            Found::ReadOnly => {
                let b = match &self.locked_zip {
                    Some(zip) => self.locked_box(&p, zip),
                    None => self.read_only_box(&p),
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
        self.save_in(format, false)
    }

    /// Whether a save is waiting on a box (the file changed on disk, takes no writes, or its
    /// encoding cannot hold the text), on its job, or on its write into a zip.
    fn save_waits(&self) -> bool {
        self.saving()
            || self.zip_save.running()
            || (self.asks.iter()).any(|(_, ask)| {
                matches!(
                    ask,
                    Ask::Changed | Ask::ReadOnly | Ask::Update | Ask::Unheld(None)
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

    pub(crate) fn read_only_box(&self, path: &Path) -> MsgBox {
        let name = file_label(path);
        ok_box(tr!("read-only", name = name), self.warn_icon.clone())
            .sounding(repriseapp::sound::Event::Warning)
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
            (Some(path), Some(0)) => self.saveas_write_in(path, utf8),
            (None, Some(0)) => {
                let ok = self.save_in(utf8, false);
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
            std::io::ErrorKind::NotConnected => {
                tr!(
                    "save-no-server",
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

    /// Leaves unsaved text in the recovery dir, in place of the recovery file it was opened from.
    /// Empty text leaves no file, and removes the one it was opened from.
    pub(crate) fn rescue(&mut self) {
        self.rescue_within(repriseapp::rescue_wait());
    }

    /// [`Notepad::rescue`] written on a thread of its own, so no job held on `home` stands before
    /// it, waiting up to `wait`.
    pub(crate) fn rescue_within(&mut self, wait: std::time::Duration) {
        // A file shown a page at a time is all on disk already.
        let held = self.dirty() && self.paged.is_none();
        let Some(dir) = self.rescue_dir.as_deref().filter(|_| held) else {
            return;
        };
        if let [line] = self.edit.lines()
            && line.is_empty()
        {
            self.forget_rescued();
            return;
        }
        let stem = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("untitled"));
        let (dir, lines, format) = (dir.to_path_buf(), self.edit.lines().to_vec(), self.format);
        let at = dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(test)]
        let gate = self.rescue_gate.take();
        let write = move || {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv();
            }
            let _ = tx.send(write_recovery(
                &at,
                std::process::id(),
                &stem,
                &lines,
                format,
            ));
        };
        let spawned = std::thread::Builder::new()
            .name("notepad-rescue".into())
            .spawn(write);
        let kept = match spawned {
            Ok(_) => rx.recv_timeout(wait).ok(),
            Err(e) => Some(Err(e)),
        };
        match kept {
            Some(Ok(kept)) => {
                log::error!("unsaved text kept in {}", kept.display());
                if self.rescued.as_ref().is_some_and(|old| old.path() != kept) {
                    self.forget_rescued();
                }
            }
            Some(Err(e)) => log::error!("cannot keep the unsaved text in {}: {e}", dir.display()),
            None => log::error!(
                "the unsaved text did not reach {}; home does not answer",
                dir.display()
            ),
        }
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

    /// Whether `ev`, for window `win` at `now`, is typing under the recovery box and goes to the
    /// text. A letter and a paste always are, and once one was, so are Space, Enter, Tab and the
    /// keys that move the caret for as long as this box is up: a pause inside a sentence answers
    /// nothing. Before one, those keys are from the box first getting the keyboard until they
    /// rest for [`TYPING_REST`], a click, or the box losing the keyboard.
    pub(crate) fn types_under(&mut self, win: WinId, ev: &Event, now: Instant) -> bool {
        if !self.offers_in(win) {
            return false;
        }
        let starts = match ev {
            Event::Key(k) => starts_typing(k),
            Event::Pasted(_) => true,
            _ => false,
        };
        let goes_on = match self.typing {
            Typing::Begun => true,
            Typing::Since(t) => now.saturating_duration_since(t) < TYPING_REST,
            Typing::Offered | Typing::Over => false,
        };
        let typed = starts || (goes_on && matches!(ev, Event::Key(k) if types(k)));
        match ev {
            _ if starts || self.typing == Typing::Begun => self.typing = Typing::Begun,
            _ if typed => self.typing = Typing::Since(now),
            Event::Focus(true) if self.typing == Typing::Offered => {
                self.typing = Typing::Since(now);
            }
            Event::Focus(false) | Event::Pointer(PointerInput::Press { .. }) => {
                self.typing = Typing::Over;
            }
            _ => {}
        }
        typed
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

    /// Yes opens the text of the file `claim` holds as an unsaved Untitled document and offers no
    /// more files: here over an untouched Untitled, else in a Notepad of its own, which claims it
    /// in turn, so the document open stays. No sends the file to the Recycle Bin, or says it
    /// stays when the bin refuses it, and the next is offered. Closing the prompt keeps the files
    /// for the next start.
    pub(crate) fn recovered_answered(
        &mut self,
        claim: Claim,
        name: String,
        answer: Option<usize>,
    ) -> Reply {
        self.typing = Typing::Offered;
        match answer {
            Some(0) => {
                self.asks.withdraw(|ask| matches!(ask, Ask::Recovered(..)));
                let file = claim.path().to_path_buf();
                if self.path.is_some() || self.dirty() || self.opening() {
                    return Reply {
                        spawn: vec![recovered_argv(&file)],
                        ..Reply::redraw_all()
                    };
                }
                self.open_recovered(file, Some(claim));
            }
            Some(_) => self.recycle(claim, name),
            None => {
                self.asks.withdraw(|ask| matches!(ask, Ask::Recovered(..)));
            }
        }
        Reply::redraw_all()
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

    /// Opens recovery file `file`, directly in the recovery dir and not a link, as Untitled text,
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
            Some((claim, read)) => self.recovered_read(claim, read),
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
        let (file, _) = self.recovering.take()?;
        if self.path.is_some() || self.dirty() || self.opening() {
            return Some(Reply {
                spawn: vec![recovered_argv(&file)],
                ..Reply::redraw_all()
            });
        }
        self.recovered_read(claim, read);
        Some(Reply::redraw_all())
    }

    /// Shows what the read of the recovery file `claim` holds found, keeping the claim while the
    /// text is open; None is a file that is no recovery file.
    fn recovered_read(&mut self, claim: Claim, read: RecoveredRead) {
        let file = claim.path().to_path_buf();
        let Some(read) = read else {
            log::warn!("recover {}: not a recovery file", file.display());
            let path = file.display().to_string();
            self.fail(&tr!("recovered-refused", path = path));
            return;
        };
        match read {
            Ok(Recovered::Whole(text, format)) => {
                self.show_document(&text, format, None, None);
                self.edit.mark_unsaved();
                self.rescued = Some(claim);
            }
            Ok(Recovered::Paged(opened)) => {
                let name = unread_name(&file);
                self.open_paged_recovered(claim, &name, *opened);
            }
            Err(e) => self.recovery_failed(claim, &e),
        }
    }

    /// A damaged file offers its lossy copy; any other failure leaves the file for the next
    /// start.
    fn recovery_failed(&mut self, claim: Claim, e: &std::io::Error) {
        use std::io::ErrorKind;
        log::warn!("recover {}: {e}", claim.path().display());
        let name = unread_name(claim.path());
        if let Some(bad) = e.get_ref().and_then(|e| e.downcast_ref::<Undecodable>()) {
            let text = tr!(
                "recovered-undecodable",
                name = name,
                encoding = encoding_name(bad.encoding)
            );
            self.ask(
                self.lossy_box(text),
                Ask::Lossy(bad.lossy.clone(), Some(claim), None),
            );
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

    /// The recovered document was saved or discarded: its recovery file goes.
    pub(crate) fn forget_rescued(&mut self) {
        if let Some(claim) = self.rescued.take() {
            let home = self.home();
            let stuck = home.stuck();
            let removed = home.send(move || {
                let file = claim.path();
                if let Err(e) = std::fs::remove_file(file) {
                    log::warn!("remove {}: {e}", file.display());
                }
            });
            if !stuck {
                removed.wait(RECOVERY_WAIT);
            }
            self.writes = Some(removed);
        }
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
                    self.edit.mark_unsaved();
                    self.rescued = Some(file);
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
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return untitled;
    };
    let line = match line.char_indices().nth(LINE_CHARS) {
        Some((cut, _)) => format!("{}...", line[..cut].trim_end()),
        None => line.to_string(),
    };
    tr!("recovered-untitled", line = line)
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
    Whole(String, Format),
    Paged(Box<crate::paged::Opened>),
}

/// Reads recovery file `file` whole, or opens it a page at a time when it is too large to.
fn read_or_page_recovered(file: &Path) -> std::io::Result<Recovered> {
    match read_recovered(file, MAX_RECOVERED_BYTES) {
        Ok((text, format)) => Ok(Recovered::Whole(text, format)),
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
const RECOVERY_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    repriseapp::listjob::WAIT
};

/// Typing under the recovery box ([`Notepad::types_under`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Typing {
    /// The box up, or the next to come up, has not had the keyboard yet.
    #[default]
    Offered,
    /// When the box got the keyboard, or the last Space, Enter or caret key went to the text.
    Since(Instant),
    /// A letter or a paste went to the text.
    Begun,
    Over,
}

/// The pause after which the recovery box takes keys. Tests type as slowly as they run.
const TYPING_REST: std::time::Duration = if cfg!(test) {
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

/// Whether `k` types a character or pastes; a Space presses the box's button.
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
