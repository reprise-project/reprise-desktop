//! The password box of an encrypted zip, raised when the window opens it as a folder and when
//! Extract reaches it, and with a confirm field for Add a Password.... Remove Password... asks
//! the zip's password and Change Password... that one, then a new one with a confirm field; the
//! old one is checked on a job, the box staying up to try again when it is wrong. A password that
//! opens the zip on view is kept for the window ([`reprisefs::archive::Listings::keep`]); the
//! others go to their job and no further. Until one opens it, the view's note says the folder is
//! password-protected, its button asking again.

use crate::Explorer;
use crate::dialogs::Dialog;
use crate::extracting::Batch;
use crate::place::Place;
use repriseapp::unlock::{Confirm, Outcome, Unlock, Words};
use repriseapp::{Ctx, Event, Reply};
use reprisefs::archive::{self, Key, Opened, Unkeyed};
use reprisefs::extract::Ask;
use reprisefs::progress::{Asked, Meter};
use reprisefs::zipwrite::{self, Password, Rekey};
use reprisekit::controls::shellview;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The theme icons the box wears: a compressed folder's.
const ICONS: &[&str] = &["package-x-generic"];

/// What an Unlock box's passphrase opens.
pub(crate) enum Unlocks {
    /// A locked drive; while OK's job unlocks it, what tells that job its box was cancelled.
    Drive(Option<Arc<AtomicBool>>),
    /// The encrypted zip on view, to list it.
    Open(PathBuf),
    /// The encrypted zip an extraction waits on; dropping the question ends the job.
    Extract(Asked),
    /// The zip Remove Password... or Change Password... reads, asking its password; `check` is
    /// the check of the one typed last, while it runs.
    OldKey {
        zip: PathBuf,
        rekey: Rekey,
        check: Option<Check>,
    },
    /// The zip Add a Password... or Change Password... writes, asking the new password twice;
    /// Change holds the old one, checked.
    NewKey { zip: PathBuf, old: Option<Key> },
}

/// The check of an old password under way: its answer counts only while the box holds it, and
/// it stops when the box lets it go.
pub(crate) struct Check(Arc<Meter>);

impl Drop for Check {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Unlocks {
    pub(crate) fn holds_a_job(&self) -> bool {
        matches!(self, Unlocks::Extract(_))
    }
}

fn words(zip: &Path, extract: bool) -> Words {
    let name = zip.file_name().unwrap_or_default().to_string_lossy();
    let message = match extract {
        true => tr!("zipkey-extract", name = &*name),
        false => tr!("zipkey-open", name = &*name),
    };
    Words {
        title: tr!("zipkey-title"),
        message,
        label: tr!("zipkey-label"),
        confirm: None,
    }
}

/// The title of `rekey`'s boxes, its error boxes among them.
pub(crate) fn rekey_title(rekey: Rekey) -> String {
    match rekey {
        Rekey::Add => tr!("zipkey-add-title"),
        Rekey::Remove => tr!("zipkey-remove-title"),
        Rekey::Change => tr!("zipkey-change-title"),
    }
}

/// The words of the box asking `zip`'s password for Remove Password... or Change Password....
fn old_words(zip: &Path, rekey: Rekey) -> Words {
    let name = zip.file_name().unwrap_or_default().to_string_lossy();
    let message = match rekey {
        Rekey::Change => tr!("zipkey-change-old", name = &*name),
        _ => tr!("zipkey-remove", name = &*name),
    };
    Words {
        title: rekey_title(rekey),
        message,
        label: tr!("zipkey-label"),
        confirm: None,
    }
}

/// The words of the box asking a new password for `zip` twice: Add a Password...'s, or with
/// `change` Change Password...'s.
fn new_words(zip: &Path, change: bool) -> Words {
    let name = zip.file_name().unwrap_or_default().to_string_lossy();
    let (title, message, label) = match change {
        true => (
            tr!("zipkey-change-title"),
            tr!("zipkey-change-new", name = &*name),
            tr!("zipkey-new-label"),
        ),
        false => (
            tr!("zipkey-add-title"),
            tr!("zipkey-add", name = &*name),
            tr!("zipkey-label"),
        ),
    };
    Words {
        title,
        message,
        label,
        confirm: Some(Confirm {
            label: tr!("zipkey-confirm-label"),
            mismatch: tr!("zipkey-mismatch"),
        }),
    }
}

/// The view's note over a compressed folder that wants its password.
pub(crate) fn locked_note() -> shellview::Note {
    shellview::Note {
        text: tr!("zipkey-note"),
        labels: vec![tr!("zipkey-note-button")],
        button: Default::default(),
    }
}

fn wrong() -> String {
    tr!("zipkey-wrong")
}

/// The status line of a box asking again, `ask` saying why.
fn asked_again(ask: Ask) -> Option<String> {
    match ask {
        Ask::First => None,
        Ask::Wrong => Some(wrong()),
        Ask::Another => Some(tr!("zipkey-another")),
    }
}

/// What the box says of typed text that is no password bsdtar reads as typed.
fn unkeyed(why: Unkeyed) -> String {
    match why {
        Unkeyed::Empty | Unkeyed::Breaks => tr!("zipkey-breaks"),
        Unkeyed::TooLong => tr!("zipkey-too-long", most = Key::MOST_BYTES),
    }
}

impl Explorer {
    /// Asks for the password of the encrypted zip `zip` on view, unless its box is up already.
    /// Before the window first holds the keyboard the box waits ([`Explorer::keyboard_entered`]),
    /// so a password typed meanwhile cannot land in another program's window.
    pub(crate) fn ask_zip_key(&mut self, zip: PathBuf, ctx: &mut Ctx) -> Reply {
        if !self.entered {
            self.key_wait = Some(zip);
            return Reply::none();
        }
        if matches!(self.dialogs.up(), Some(Dialog::Unlock(_, Unlocks::Open(z))) if *z == zip) {
            return Reply::none();
        }
        let id = zip.to_string_lossy().into_owned();
        let u = Unlock::open_with(id, words(&zip, false), ICONS, ctx);
        self.raise(Dialog::Unlock(Box::new(u), Unlocks::Open(zip)))
    }

    /// The button of the view's note at (`x`, `y`), by index.
    pub(crate) fn on_note_button(&self, x: i32, y: i32, ctx: &Ctx) -> Option<usize> {
        self.sv.note.as_ref()?;
        let sl = self.view_layout(self.layout(ctx).view, ctx);
        let px = ctx.theme.fonts.size_px;
        shellview::on_note_button(&self.sv, &sl, &ctx.text, px, x, y)
    }

    /// The note's button, or Enter on its view: the password box of the compressed folder on
    /// view comes up again.
    pub(crate) fn ask_zip_key_again(&mut self, ctx: &mut Ctx) -> Reply {
        match (&self.place, &self.sv.note) {
            (Place::Archive(zip, _), Some(n)) if !n.labels.is_empty() => {
                self.ask_zip_key(zip.clone(), ctx)
            }
            _ => Reply::none(),
        }
    }

    /// The folder window took the keyboard: the first time, a password box waiting for it comes
    /// up while the zip is still on view.
    pub(crate) fn keyboard_entered(&mut self, ctx: &mut Ctx) -> Reply {
        if std::mem::replace(&mut self.entered, true) {
            return Reply::none();
        }
        match self.key_wait.take() {
            Some(zip) if matches!(&self.place, Place::Archive(f, _) if *f == zip) => {
                self.ask_zip_key(zip, ctx)
            }
            _ => Reply::none(),
        }
    }

    /// Asks for a password of `zip`, which the extraction holding `asked` waits on, `ask` saying
    /// why.
    pub(crate) fn ask_extract_key(
        &mut self,
        zip: &Path,
        ask: Ask,
        asked: Asked,
        ctx: &mut Ctx,
    ) -> Reply {
        if self.closing {
            return Reply::none();
        }
        let id = zip.to_string_lossy().into_owned();
        let mut u = Unlock::open_with(id, words(zip, true), ICONS, ctx);
        if let Some(why) = asked_again(ask) {
            u.fail(&why);
        }
        self.raise(Dialog::Unlock(Box::new(u), Unlocks::Extract(asked)))
    }

    /// Add a Password..., Remove Password... or Change Password... on the one zip picked: what
    /// [`zipwrite::refused`] reads off the loop refuses it in a box, else the box asks for the
    /// zip's password or a new one.
    pub(crate) fn zip_password(&mut self, rekey: Rekey, ctx: &mut Ctx) -> Reply {
        let zip = {
            let mut picked = self.picked().map(|(_, it)| it);
            match (picked.next(), picked.next()) {
                (Some(it), None) if self.takes_into_zip(it) => it.path.clone(),
                _ => return Reply::none(),
            }
        };
        self.zip_password_on(zip, rekey, ctx)
    }

    /// [`Explorer::zip_password`] on the zip `zip`, as `--zip-password` asks with no folder
    /// window: the same refusals come first.
    pub(crate) fn zip_password_on(&mut self, zip: PathBuf, rekey: Rekey, ctx: &mut Ctx) -> Reply {
        let action = crate::acting::Action::reads(rekey_title(rekey));
        let checked = zip.clone();
        let work = move |_: &reprisefs::deadline::Gate| zipwrite::refused(&checked, rekey);
        self.act(ctx, action, work, move |ex, refused, ctx| {
            if let Some(text) = refused {
                return ex.message_box(&rekey_title(rekey), text, ctx);
            }
            let id = zip.to_string_lossy().into_owned();
            let (words, unlocks) = match rekey {
                Rekey::Add => (new_words(&zip, false), Unlocks::NewKey { zip, old: None }),
                _ => {
                    let check = None;
                    (
                        old_words(&zip, rekey),
                        Unlocks::OldKey { zip, rekey, check },
                    )
                }
            };
            let u = Unlock::open_with(id, words, ICONS, ctx);
            ex.raise(Dialog::Unlock(Box::new(u), unlocks))
        })
    }

    /// The check `ticket` of `key`, the password of `zip` that the box for `rekey` asked for,
    /// came back: wrong keeps the box up to try again, and one that opens it goes to Remove's job
    /// or to Change's box for the new one. An answer the box no longer waits for is let go.
    fn old_key_tried(
        &mut self,
        (zip, rekey, ticket): (PathBuf, Rekey, Arc<Meter>),
        key: Key,
        opens: Result<bool, String>,
        ctx: &mut Ctx,
    ) -> Reply {
        let Some(Dialog::Unlock(u, Unlocks::OldKey { check, .. })) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        if !check.as_ref().is_some_and(|c| Arc::ptr_eq(&c.0, &ticket)) {
            return Reply::none();
        }
        *check = None;
        if let Ok(false) = opens {
            u.fail(&wrong());
            return Reply::redraw_all();
        }
        self.take_up();
        let reply = match (opens, rekey) {
            (Err(why), _) => {
                let text = zipwrite::key_failure(rekey, &zip, &why);
                self.message_box(&rekey_title(rekey), text, ctx)
            }
            (_, Rekey::Change) => {
                let id = zip.to_string_lossy().into_owned();
                let u = Unlock::open_with(id, new_words(&zip, true), ICONS, ctx);
                let unlocks = Unlocks::NewKey {
                    zip,
                    old: Some(key),
                };
                self.raise(Dialog::Unlock(Box::new(u), unlocks))
            }
            _ => {
                let password = Password::Remove(key);
                self.queue_archive_job(Batch::Password { zip, password }, ctx);
                Reply::none()
            }
        };
        Reply {
            redraw_all: true,
            ..reply
        }
    }

    /// The zip password box's window. Opening checks the password on a job, the box staying
    /// up to try again when it is wrong; Extract's job checks its own.
    pub(crate) fn zip_key_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::Unlock(u, _)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        let clip = repriseapp::keys::form_clipboard(u.form.focused_edit(), &ev);
        let reply = match u.input(ev, ctx) {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Cancel => self.zip_key_cancelled(),
            Outcome::Submit(typed) => match Key::new(typed) {
                Ok(key) => self.zip_key_given(key, ctx),
                Err(why) => {
                    u.fail(&unkeyed(why));
                    Reply::redraw()
                }
            },
        };
        reply.with_clipboard(clip)
    }

    fn zip_key_given(&mut self, key: Key, ctx: &mut Ctx) -> Reply {
        match self.dialogs.up_mut() {
            Some(Dialog::Unlock(_, Unlocks::Open(zip))) => {
                let (zip, archives) = (zip.clone(), self.archives.clone());
                self.spawn_job(ctx, move || {
                    let opened = archives.check_key(&zip, key);
                    Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                        ex.zip_key_tried(&zip, opened, ctx)
                    })
                });
                Reply::redraw()
            }
            Some(Dialog::Unlock(_, Unlocks::Extract(_))) => self.answer_extract(Some(key)),
            Some(Dialog::Unlock(_, Unlocks::OldKey { zip, rekey, check })) => {
                let ticket = Arc::new(Meter::default());
                *check = Some(Check(ticket.clone()));
                let asked = (zip.clone(), *rekey, ticket);
                self.spawn_job(ctx, move || {
                    let opens = archive::try_key(&asked.0, &key, &asked.2);
                    Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                        ex.old_key_tried(asked, key, opens, ctx)
                    })
                });
                Reply::redraw()
            }
            Some(Dialog::Unlock(_, Unlocks::NewKey { .. })) => {
                let Some(Dialog::Unlock(_, Unlocks::NewKey { zip, old })) = self.take_up() else {
                    return Reply::none();
                };
                let password = match old {
                    Some(old) => Password::Change { old, new: key },
                    None => Password::Add(key),
                };
                self.queue_archive_job(Batch::Password { zip, password }, ctx);
                Reply::redraw_all()
            }
            _ => Reply::none(),
        }
    }

    /// Cancel: opening stops a check under way, whose answer is then let go, and leaves the
    /// view's note saying the zip is password-protected.
    fn zip_key_cancelled(&mut self) -> Reply {
        match self.dialogs.up() {
            Some(Dialog::Unlock(_, Unlocks::Open(_))) => {
                self.take_up();
                self.archives.cancel();
                Reply::redraw_all()
            }
            Some(Dialog::Unlock(_, Unlocks::Extract(_))) => self.answer_extract(None),
            Some(Dialog::Unlock(_, Unlocks::OldKey { .. } | Unlocks::NewKey { .. })) => {
                self.take_up();
                Reply::redraw_all()
            }
            _ => Reply::none(),
        }
    }

    /// Hands the password typed, or None for Cancel, to the extraction the box holds.
    fn answer_extract(&mut self, key: Option<Key>) -> Reply {
        if let Some(Dialog::Unlock(_, Unlocks::Extract(asked))) = self.take_up() {
            match &self.extracting {
                Some(ex) if asked.is_for(ex.job.meter()) => ex.job.unlock(key, asked),
                _ => drop(asked),
            }
            self.show_progress_dialogs();
        }
        Reply::redraw_all()
    }

    /// The check of a password for `zip` came back to the box that asked: wrong keeps it up to
    /// try again, and one that opens it is kept for the window and lists the zip again where the
    /// window still shows it. With the box gone the answer is let go.
    fn zip_key_tried(
        &mut self,
        zip: &Path,
        opened: Result<Option<Opened>, String>,
        ctx: &mut Ctx,
    ) -> Reply {
        let up = matches!(self.dialogs.up(), Some(Dialog::Unlock(_, Unlocks::Open(z))) if z == zip);
        if !up {
            return Reply::none();
        }
        if let (Ok(None), Some(Dialog::Unlock(u, _))) = (&opened, self.dialogs.up_mut()) {
            u.fail(&wrong());
            return Reply::redraw_all();
        }
        self.take_up();
        let reply = match opened {
            Ok(Some(opened)) => {
                self.archives.keep(opened);
                match matches!(&self.place, Place::Archive(f, _) if f == zip) {
                    true => self.refresh(ctx),
                    false => Reply::none(),
                }
            }
            Ok(None) => Reply::none(),
            Err(why) => self.archive_open_failed(zip, why, ctx),
        };
        Reply {
            redraw_all: true,
            ..reply
        }
    }

    /// A box saying the compressed folder `zip` did not open, and `why`.
    pub(crate) fn archive_open_failed(&mut self, zip: &Path, why: String, ctx: &mut Ctx) -> Reply {
        let name = zip.file_name().unwrap_or_default().to_string_lossy();
        let text = tr!("archive-open-failed", name = &*name, why = why);
        self.message_box(&tr!("archive-open-failed-title"), text, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The box fits its text, a long name wrapped and each status line shown, under every
    /// interface and text size.
    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, forms, text| {
            let zip = Path::new("/d/Quarterly figures for the board, final.zip");
            let statuses = [
                None,
                Some(wrong()),
                Some(tr!("zipkey-another")),
                Some(unkeyed(Unkeyed::TooLong)),
                Some(unkeyed(Unkeyed::Breaks)),
                Some(tr!("zipkey-mismatch")),
            ];
            let mut forms_seen = Vec::new();
            let boxes = [
                ("open", words(zip, false)),
                ("extract", words(zip, true)),
                ("add", new_words(zip, false)),
                ("remove", old_words(zip, Rekey::Remove)),
                ("change old", old_words(zip, Rekey::Change)),
                ("change new", new_words(zip, true)),
            ];
            for (what, words) in boxes {
                for (i, status) in statuses.iter().enumerate() {
                    let lines = repriseapp::unlock::wrapped(&words.message, text, forms);
                    let mut u = Unlock::new(String::new(), words.clone(), &lines, None);
                    if let Some(why) = status {
                        u.fail(why);
                    }
                    forms_seen.push((format!("{what} status {i}"), u.form.clone()));
                }
            }
            forms_seen
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }
}
