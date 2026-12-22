//! The password box of a protected document, raised when a file asks for a password as it opens
//! and again from the page left blank. A wrong password asks again; Cancel leaves the window as
//! it was. The password goes to the renderer over its stdin and stays with the document while it
//! is open ([`Doc::password`]); nothing writes it down.

use super::*;
use repriseapp::unlock::{self, Outcome, Unlock, Words};
use zeroize::Zeroizing;

/// The theme icons the box wears.
const ICONS: &[&str] = &["application-pdf", "x-office-document"];

/// Where asking for a password stands.
#[derive(Default)]
pub(crate) struct Lock {
    unlock: Option<Box<Unlock>>,
    /// A box is wanted. It waits for the main window to have held the keyboard, so a password
    /// typed meanwhile cannot land in another program's window.
    wanted: bool,
    /// The main window held the keyboard.
    entered: bool,
    /// The password the open under way was given.
    tried: Password,
}

impl Lock {
    /// Another file opens, or this one failed for another reason: the box and the password go.
    pub(crate) fn reset(&mut self) {
        self.close();
        self.tried = Password::default();
    }

    #[cfg(test)]
    pub(crate) fn tried(&self) -> &Password {
        &self.tried
    }

    /// The box goes; the password tried stays for the document it opened.
    fn close(&mut self) {
        self.unlock = None;
        self.wanted = false;
    }

    /// The document opened: the password it took.
    pub(crate) fn opened(&mut self) -> Password {
        let took = std::mem::take(&mut self.tried);
        self.reset();
        took
    }
}

fn words(path: &Path) -> Words {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Words {
        title: tr!("password-title"),
        message: tr!("password-message", name = &*name),
        label: tr!("password-label"),
        confirm: None,
    }
}

impl Viewer {
    /// The file opening in place of `replacing`'s document, or on the blank page, wants a
    /// password, or another one than the box gave.
    pub(crate) fn locked(&mut self, replacing: Option<PathBuf>, dialog: bool) {
        self.lock.tried = Password::default();
        match replacing.is_some() {
            true => self.wants.clear(),
            false => self.blank = Blank::Locked,
        }
        self.opening = replacing;
        self.from_dialog = dialog;
        match &mut self.lock.unlock {
            Some(u) => u.fail(&tr!("password-wrong")),
            None => self.lock.wanted = true,
        }
        self.sync_menus();
    }

    /// Enter or a click on the page area: asks again for the document the blank page is locked
    /// on. Whether it is.
    pub(crate) fn ask_again(&mut self) -> bool {
        let locked = self.doc.is_none() && self.blank == Blank::Locked;
        self.lock.wanted |= locked;
        locked
    }

    pub(crate) fn keyboard_entered(&mut self) {
        self.lock.entered = true;
    }

    /// Puts up the box once one is wanted, and its icon once that has decoded. Whether the box
    /// changed.
    pub(crate) fn raise_password(&mut self, ctx: &mut Ctx) -> bool {
        if let Some(u) = &mut self.lock.unlock {
            self.lock.wanted = false;
            return u.land_icon(ctx);
        }
        let path = self.opening.as_ref().or(self.path.as_ref());
        let Some(path) = path.filter(|_| self.lock.wanted && self.lock.entered) else {
            return false;
        };
        let id = path.to_string_lossy().into_owned();
        let u = Unlock::open_with(id, words(path), ICONS, ctx);
        self.lock.unlock = Some(Box::new(u));
        self.lock.wanted = false;
        true
    }

    pub(crate) fn password_child(&self) -> Option<Child> {
        let u = self.lock.unlock.as_ref()?;
        Some(Child {
            id: PASSWORD,
            title: u.title().to_string(),
            size: self.forms.text.size(unlock::CLIENT),
            fixed: true,
            modal: true,
        })
    }

    pub(crate) fn password_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(u) = &mut self.lock.unlock else {
            return Reply::none();
        };
        let clip = repriseapp::keys::form_clipboard(u.form.focused_edit(), &ev);
        let reply = match u.input(ev, ctx) {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Cancel => self.password_cancelled(),
            Outcome::Submit(typed) => {
                self.try_password(typed);
                Reply::redraw()
            }
        };
        reply.with_clipboard(clip)
    }

    /// Opens the document again with the password typed; the box stays up until it answers.
    fn try_password(&mut self, typed: Zeroizing<String>) {
        let Some(path) = self.opening.clone().or_else(|| self.path.clone()) else {
            return;
        };
        self.lock.tried = Password::new(typed);
        self.generation += 1;
        self.wants.clear();
        if let Some(w) = &self.worker {
            w.open_with(self.generation, path, self.lock.tried.clone());
        }
    }

    /// Cancel gives up a try under way and leaves the document shown, or the blank page that
    /// says the file is protected. A try that has opened the document by then shows it.
    fn password_cancelled(&mut self) -> Reply {
        let stays = (self.worker.as_ref()).is_none_or(|w| w.stay(self.generation + 1));
        if !stays {
            self.lock.close();
            return Reply::redraw_all();
        }
        self.lock.reset();
        self.opening = None;
        self.from_dialog = false;
        self.generation += 1;
        self.wants.clear();
        Reply::redraw_all()
    }

    pub(crate) fn draw_password(&mut self, c: &mut Canvas, ctx: &Ctx) {
        if let Some(u) = &mut self.lock.unlock {
            u.set_caps_lock(repriseapp::caps_lock());
            u.draw(c, ctx);
        }
    }

    pub(crate) fn access_password(&self, tree: &mut Tree, ctx: &Ctx) {
        if let Some(u) = &self.lock.unlock {
            u.access(tree, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, forms, text| {
            let words = words(Path::new("/d/Payslip for the month of December, final.pdf"));
            let lines = unlock::wrapped(&words.message, text, forms);
            let mut u = Unlock::new(String::new(), words, &lines, None);
            let asked = u.form.clone();
            u.fail(&tr!("password-wrong"));
            let wrong = u.form.clone();
            u.set_caps_lock(true);
            vec![
                ("asked".into(), asked),
                ("wrong".into(), wrong),
                ("caps lock".into(), u.form.clone()),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }
}
