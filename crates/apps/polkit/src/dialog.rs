//! The password box for polkit: the key icon and polkit's message, then
//! "The following user:" with the identities polkitd offered in the User
//! name combo, the Password field, OK and Cancel. polkit picks who may
//! authenticate, so there is no "Current user" group or browse button.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::combo::{self, Combo, ListItem};
use reprisekit::controls::form::{self, Control, Form, Item};
#[cfg(test)]
use reprisekit::person;
use reprisekit::person::Named;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::TextEdit;
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

use crate::helper::{Prompt, Tag};

/// The client area for a message of one or two lines; see `client_size`.
pub const CLIENT: (i32, i32) = (378, 207);

const ICON: Rect = Rect::new(10, 12, 32, 32);
const MSG_X: i32 = 52;
/// The message's cap top shares the icon's top margin (a 13 px label draws
/// its caps 2 px into its rect).
const MSG_Y: i32 = 10;
pub const MSG_W: i32 = CLIENT.0 - MSG_X - 16;
/// Characters that fit `MSG_W`, for the char-wrap the tests use; the host
/// wraps by measured pixels.
#[cfg(test)]
const MSG_COLS: usize = 58;
const FOLLOWING_X: i32 = 20;
/// The "The following user:" caption's row; everything below sits relative to it.
const FOLLOWING_Y: i32 = 62;
const LABEL_X: i32 = 29;
const FIELD_X: i32 = 134;
const COMBO_Y: i32 = 90;
const COMBO_W: i32 = 207;
const EDIT_Y: i32 = 118;
const EDIT_W: i32 = COMBO_W;
const EDIT_H: i32 = 20;
/// A 13 px label centred in its field.
const LABEL_DY: i32 = 3;
const STATUS_Y: i32 = 146;
const BTN_Y: i32 = 172;
const OK_X: i32 = 208;
/// 4 px between these two, not the usual 6.
const CANCEL_X: i32 = 287;

pub fn failed() -> String {
    tr!("run-as-failed")
}

/// The status area's first line while Caps Lock is on.
fn caps_lock() -> String {
    tr!("run-as-caps-lock")
}

/// The label of [`Prompt::password`], with its access key.
fn password_label() -> String {
    tr!("run-as-password")
}

/// Rows the block under the message shifts down by: one per line past two.
fn extra_rows(lines: usize) -> i32 {
    lines.saturating_sub(2) as i32
}

pub fn client_size(lines: usize) -> (i32, i32) {
    (CLIENT.0, CLIENT.1 + extra_rows(lines) * LINE_H)
}

pub enum Outcome {
    None,
    Redraw,
    /// Try this user and password, typed under `tag`.
    Submit {
        user: String,
        tag: Tag,
        password: Zeroizing<String>,
    },
    /// Another user was picked: the conversation starts over for them.
    UserChanged(String),
    Cancel,
}

// `Zeroizing` forwards `Debug` to its contents, so a derived `Debug`
// here would print the password; this prints everything but it.
impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Outcome::None => write!(f, "None"),
            Outcome::Redraw => write!(f, "Redraw"),
            Outcome::Submit { user, tag, .. } => f
                .debug_struct("Submit")
                .field("user", user)
                .field("tag", tag)
                .field("password", &"<redacted>")
                .finish(),
            Outcome::UserChanged(user) => f.debug_tuple("UserChanged").field(user).finish(),
            Outcome::Cancel => write!(f, "Cancel"),
        }
    }
}

/// A user polkit offered: the box shows `shown`, and the password goes to `login`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub login: String,
    pub shown: Named,
}

#[cfg(test)]
impl From<&str> for User {
    fn from(login: &str) -> User {
        User {
            login: login.into(),
            shown: person::named("", login),
        }
    }
}

/// The dialog's model: the form, and the users polkit offered in combo order.
pub struct RunAs {
    pub form: Form,
    pub size: (i32, i32),
    users: Vec<User>,
    /// The prompt the field stands for.
    tag: Tag,
    busy: bool,
    status: String,
    caps_lock: bool,
}

impl RunAs {
    /// `message` is polkit's message already wrapped to `MSG_W`. The combo
    /// starts on `users[selected]`.
    pub fn new(
        message: &[String],
        users: &[User],
        selected: usize,
        key: Option<Canvas>,
        user_icon: Option<Canvas>,
    ) -> RunAs {
        let refs: Vec<&str> = message.iter().map(|s| s.as_str()).collect();
        let size = client_size(refs.len().max(1));
        let extra = size.1 - CLIENT.1;
        let mut combo = Combo::with_items(
            users
                .iter()
                .map(|u| ListItem {
                    keep: u.shown.keep,
                    ..ListItem::shell(u.shown.text.clone(), user_icon.clone(), 0)
                })
                .collect(),
            selected.min(users.len().saturating_sub(1)),
            8,
        );
        combo.enabled = users.len() > 1;
        // The closed field draws this icon; the open list's rows use the one above.
        combo.icon = user_icon.clone();
        let items = vec![
            Item::picture("icon", ICON, key),
            Item::lines(
                "message",
                Rect::new(MSG_X, MSG_Y, MSG_W, LINE_H * refs.len() as i32),
                &refs,
            ),
            Item::label(
                "following",
                Rect::new(FOLLOWING_X, FOLLOWING_Y + extra, 200, LINE_H),
                &match users.len() {
                    0 | 1 => tr!("run-as-only-user"),
                    _ => tr!("run-as-following-user"),
                },
            ),
            Item::label(
                "user_l",
                Rect::new(LABEL_X, COMBO_Y + extra + LABEL_DY, 100, LINE_H),
                &tr!("run-as-user-name"),
            ),
            Item::new(
                "user",
                Rect::new(FIELD_X, COMBO_Y + extra, COMBO_W, combo::COMBO_H),
                Control::Combo(combo),
            ),
            Item::label(
                "password_l",
                Rect::new(LABEL_X, EDIT_Y + extra + LABEL_DY, 100, LINE_H),
                &password_label(),
            ),
            Item::new(
                "password",
                Rect::new(FIELD_X, EDIT_Y + extra, EDIT_W, EDIT_H),
                Control::Edit {
                    edit: TextEdit::secret(),
                    first: Cell::new(0),
                    enabled: true,
                },
            ),
            // A long PAM or helper message runs onto a second line, which ends at the buttons' top.
            Item::lines(
                "status",
                Rect::new(
                    LABEL_X,
                    STATUS_Y + extra,
                    CLIENT.0 - LABEL_X - 16,
                    2 * LINE_H,
                ),
                &[],
            )
            .live(),
            Item::button(
                "ok",
                Rect::new(OK_X, BTN_Y + extra, BUTTON_W, BUTTON_H),
                &kit_tr!("ok"),
                false,
                true,
            ),
            Item::button(
                "cancel",
                Rect::new(CANCEL_X, BTN_Y + extra, BUTTON_W, BUTTON_H),
                &kit_tr!("cancel"),
                true,
                false,
            ),
        ];
        let mut form = Form::new(items);
        form.focus_id("password");
        // Any program can start a request while the user types; a queued one opens in the
        // window the last one had, which gets no new focus, so its wait starts here.
        form.set_armed();
        form.consent_focused(std::time::Instant::now());
        RunAs {
            form,
            size,
            users: users.to_vec(),
            tag: Tag {
                n: 1,
                prompt: Prompt::password(),
            },
            busy: false,
            status: String::new(),
            caps_lock: false,
        }
    }

    /// A key or a click the host has already given the form, as an `Outcome`.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        // In the pick's own event, so no key typed after it reaches the list.
        if self.form.take_chosen() == Some("user") {
            self.form.focus_id("password");
        }
        if self.form.take_retype() {
            self.take_password();
            self.set_status(&tr!("run-as-retype"));
            self.sync_ok();
            return Outcome::Redraw;
        }
        match ev {
            form::Event::Changed("user") => {
                self.sync_ok();
                Outcome::UserChanged(self.user())
            }
            form::Event::Changed(_) => {
                self.sync_ok();
                Outcome::Redraw
            }
            form::Event::Pressed("ok") | form::Event::Default => {
                if !self.can_submit() {
                    return Outcome::None;
                }
                let user = self.user();
                let password = self.take_password();
                Outcome::Submit {
                    user,
                    tag: self.tag.clone(),
                    password,
                }
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// The user name of the picked user.
    pub fn user(&self) -> String {
        self.form
            .combo_selected("user")
            .and_then(|i| self.users.get(i))
            .map(|u| u.login.clone())
            .unwrap_or_default()
    }

    /// The helper is running: OK stays greyed until it answers.
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        self.sync_ok();
    }

    /// The attempt failed: empty field, focus back in it, and `pam_text`
    /// (the helper's PAM text, if any) or the generic failure in the status line.
    pub fn fail(&mut self, pam_text: Option<&str>) {
        self.set_busy(false);
        self.take_password();
        self.set_status(pam_text.unwrap_or(&failed()));
        self.form.focus_id("password");
    }

    /// A new conversation: the field, emptied and not busy, stands for its first prompt, which
    /// is expected to be `prompt`. It opens hidden whatever `prompt`'s echo: only PAM asking a
    /// shown prompt (`ask`) makes it plain, so a stale or forged memory never shows a password.
    pub fn open(&mut self, prompt: &Prompt) {
        let label = if *prompt == Prompt::password() {
            password_label()
        } else {
            reprisekit::text::escape_mnemonic(&prompt.text)
        };
        self.show(&label, false);
        self.take_password();
        self.tag = Tag {
            n: 1,
            prompt: prompt.clone(),
        };
        self.set_busy(false);
    }

    /// PAM asks `tag`: the field takes its text and echo, emptied, unless it already stands for
    /// it (an opening field then keeps its text, hidden), and is open for the answer.
    pub fn ask(&mut self, tag: Tag) {
        if self.tag != tag {
            self.show(
                &reprisekit::text::escape_mnemonic(&tag.prompt.text),
                tag.prompt.echo,
            );
            self.take_password();
            self.tag = tag;
        }
        self.set_busy(false);
        self.set_status("");
        self.form.focus_id("password");
    }

    pub fn tag(&self) -> &Tag {
        &self.tag
    }

    /// Label the field; `echo` shows the answer as it is typed, and a change of it empties
    /// the field.
    fn show(&mut self, label: &str, echo: bool) {
        self.form.set_text("password_l", label);
        if let Some(Control::Edit { edit, .. }) =
            self.form.item_mut("password").map(|i| &mut i.control)
            && edit.is_secret() == echo
        {
            edit.wipe();
            *edit = if echo {
                TextEdit::default()
            } else {
                TextEdit::secret()
            };
        }
    }

    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.busy
    }

    #[cfg(test)]
    pub fn label(&self) -> &str {
        match self.form.item("password_l").map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text,
            _ => "",
        }
    }

    /// Wipe the password field in place, for a request that ends without a submit.
    pub fn wipe(&mut self) {
        if let Some(Control::Edit { edit, .. }) =
            self.form.item_mut("password").map(|i| &mut i.control)
        {
            edit.wipe();
        }
    }

    /// The message wrapped anew to `MSG_W`; what is under it moves with its lines.
    pub fn set_message(&mut self, message: &[String]) {
        let size = client_size(message.len());
        let moved = size.1 - self.size.1;
        self.size = size;
        for item in &mut self.form.items {
            match item.id {
                "icon" => {}
                "message" => item.rect.height = LINE_H * message.len() as i32,
                _ => item.rect.y += moved,
            }
        }
        self.form.set_lines("message", message);
    }

    pub fn set_status(&mut self, s: &str) {
        self.status = s.to_string();
        self.show_status();
    }

    pub fn set_caps_lock(&mut self, on: bool) {
        if self.caps_lock != on {
            self.caps_lock = on;
            self.show_status();
        }
    }

    /// The status area: the Caps Lock notice on its first line while it is on, then the status.
    fn show_status(&mut self) {
        match (self.caps_lock, self.status.is_empty()) {
            (false, _) => self.form.set_text("status", &self.status),
            (true, true) => self.form.set_text("status", &caps_lock()),
            (true, false) => self
                .form
                .set_lines("status", &[caps_lock(), self.status.clone()]),
        }
    }

    #[cfg(test)]
    pub fn status(&self) -> &str {
        &self.status
    }

    #[cfg(test)]
    fn status_lines(&self) -> &[String] {
        match self.form.item("status").map(|i| &i.control) {
            Some(Control::Lines(lines)) => lines,
            _ => &[],
        }
    }

    pub fn password(&self) -> &str {
        self.form.edit_text("password")
    }

    fn can_submit(&self) -> bool {
        !self.busy && !self.password().is_empty()
    }

    fn take_password(&mut self) -> Zeroizing<String> {
        let out = Zeroizing::new(self.password().to_string());
        if let Some(Control::Edit { edit, .. }) =
            self.form.item_mut("password").map(|i| &mut i.control)
        {
            edit.wipe();
        }
        self.sync_ok();
        out
    }

    fn sync_ok(&mut self) {
        let on = self.can_submit();
        let focused = self.form.focus() == self.form.index_of("ok");
        self.form.set_enabled("ok", on);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !on {
            self.form.focus_id("password");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::text::wrap_chars;

    fn dialog(users: &[&str]) -> RunAs {
        let users: Vec<User> = users.iter().map(|&s| s.into()).collect();
        RunAs::new(
            &wrap_chars("Authentication is required to mount the disk.", MSG_COLS),
            &users,
            0,
            None,
            None,
        )
    }

    fn dialog_with(message: &str) -> RunAs {
        RunAs::new(
            &wrap_chars(message, MSG_COLS),
            &["root".into()],
            0,
            None,
            None,
        )
    }

    fn type_into(d: &mut RunAs, id: &str, s: &str) -> Outcome {
        d.form.focus_id(id);
        let mut last = Outcome::None;
        for ch in s.chars() {
            let ev = d.form.key(form::Key::Char(ch));
            last = d.event(ev);
        }
        last
    }

    fn rect(d: &RunAs, id: &str) -> Rect {
        d.form.item(id).unwrap_or_else(|| panic!("no {id}")).rect
    }

    fn button_enabled(d: &RunAs, id: &str) -> bool {
        match d.form.item(id).unwrap().control {
            Control::Button { enabled, .. } => enabled,
            _ => panic!("{id} is no button"),
        }
    }

    #[test]
    fn the_layout_places_the_rows() {
        let d = dialog(&["root"]);
        assert_eq!(rect(&d, "icon"), ICON);
        assert_eq!(rect(&d, "message").x, MSG_X);
        assert_eq!(rect(&d, "following").x, FOLLOWING_X);
        assert_eq!(
            rect(&d, "user"),
            Rect::new(FIELD_X, COMBO_Y, COMBO_W, combo::COMBO_H)
        );
        assert_eq!(
            rect(&d, "password"),
            Rect::new(FIELD_X, EDIT_Y, EDIT_W, EDIT_H)
        );
        assert_eq!(rect(&d, "ok"), Rect::new(OK_X, BTN_Y, BUTTON_W, BUTTON_H));
        assert_eq!(
            rect(&d, "cancel"),
            Rect::new(CANCEL_X, BTN_Y, BUTTON_W, BUTTON_H)
        );
        assert_eq!(rect(&d, "cancel").right(), CLIENT.0 - 16);
        assert_eq!(
            rect(&d, "status").bottom(),
            BTN_Y,
            "two status lines end at the buttons"
        );
        assert_eq!(rect(&d, "ok").bottom(), CLIENT.1 - 12);
        assert!(matches!(
            &d.form.item("password").unwrap().control,
            Control::Edit { edit, .. } if edit.is_secret()
        ));
        // The password field takes the first keystroke.
        assert_eq!(d.form.focus(), d.form.index_of("password"));
    }

    #[test]
    fn one_identity_greys_the_combo_and_several_do_not() {
        let one = dialog(&["root"]);
        let Control::Combo(c) = &one.form.item("user").unwrap().control else {
            panic!("no combo");
        };
        assert!(!c.enabled);
        assert_eq!(c.items.len(), 1);
        let two = dialog(&["root", "alice"]);
        let Control::Combo(c) = &two.form.item("user").unwrap().control else {
            panic!("no combo");
        };
        assert!(c.enabled);
        assert_eq!(c.items[1].text, "alice");

        let users = vec![User::from("root")];
        let iconed = RunAs::new(
            &wrap_chars("Authentication is required to mount the disk.", MSG_COLS),
            &users,
            0,
            None,
            Some(Canvas::new(16, 16)),
        );
        let Control::Combo(c) = &iconed.form.item("user").unwrap().control else {
            panic!("no combo");
        };
        assert!(c.icon.is_some());
        assert!(c.items[0].icon.is_some());
    }

    #[test]
    fn ok_waits_for_a_password_and_submits_the_picked_user() {
        let mut d = dialog(&["root", "alice"]);
        assert!(!button_enabled(&d, "ok"));
        assert!(matches!(d.event(form::Event::Default), Outcome::None));
        type_into(&mut d, "password", "hunter2");
        assert!(button_enabled(&d, "ok"));
        d.form.set_combo("user", 1);
        match d.event(form::Event::Default) {
            Outcome::Submit { user, password, .. } => {
                assert_eq!(user, "alice");
                assert_eq!(&*password, "hunter2");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_box_shows_full_names_and_submits_the_user_name() {
        let mia = User {
            login: "mia".into(),
            shown: person::named("Mia Long", "mia"),
        };
        let users = [User::from("root"), mia.clone()];
        let caption = |d: &RunAs| match d.form.item("following").map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            _ => panic!("a caption"),
        };
        for (users, asked) in [
            (&users[..], "The following user:"),
            (&users[1..], "Type the password of this user:"),
        ] {
            let mut d = RunAs::new(&[], users, users.len() - 1, None, None);
            assert_eq!(caption(&d), asked);
            let Some(Control::Combo(c)) = d.form.item("user").map(|i| &i.control) else {
                panic!("a combo")
            };
            let row = &c.items[c.selected];
            assert_eq!(row.text, "Mia Long (mia)");
            assert_eq!(row.keep, " (mia)".len(), "a narrow box cuts the full name");
            type_into(&mut d, "password", "hunter2");
            match d.event(form::Event::Default) {
                Outcome::Submit { user, .. } => assert_eq!(user, "mia"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn ok_submits_the_preselected_user_untouched() {
        let users = ["alice", "bob"].map(User::from);
        let mut d = RunAs::new(&wrap_chars("Mount.", MSG_COLS), &users, 1, None, None);
        type_into(&mut d, "password", "hunter2");
        match d.event(form::Event::Default) {
            Outcome::Submit { user, .. } => assert_eq!(user, "bob"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn picking_another_user_says_who() {
        let mut d = dialog(&["root", "alice"]);
        assert_eq!(d.user(), "root");
        d.form.set_combo("user", 1);
        match d.event(form::Event::Changed("user")) {
            Outcome::UserChanged(user) => assert_eq!(user, "alice"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            d.event(form::Event::Changed("password")),
            Outcome::Redraw
        ));
    }

    /// The own Password field draws its access key and stands for PAM's "Password: " trimmed;
    /// another remembered prompt draws its text as PAM sent it.
    #[test]
    fn the_own_password_field_is_pams_password_prompt() {
        let label = |d: &RunAs| match d.form.item("password_l").map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            _ => String::new(),
        };
        let mut d = dialog(&["root"]);
        assert_eq!(label(&d), "&Password:");
        assert_eq!(
            reprisekit::text::split_mnemonic(&password_label()).0,
            Prompt::password().text
        );
        let code = Prompt {
            text: "Code & PIN:".into(),
            echo: true,
        };
        d.open(&code);
        assert_eq!(label(&d), "Code && PIN:");
        assert_eq!(*d.tag(), Tag { n: 1, prompt: code });
        d.open(&Prompt::password());
        assert_eq!(label(&d), "&Password:");
    }

    #[test]
    fn caps_lock_puts_its_notice_above_the_status() {
        let mut d = dialog(&["root"]);
        d.set_caps_lock(true);
        assert_eq!(d.status_lines(), [caps_lock()]);
        d.fail(None);
        assert_eq!(d.status_lines(), [caps_lock(), failed()]);
        d.set_caps_lock(false);
        assert_eq!(d.status_lines(), [failed()]);
        d.set_status("");
        assert_eq!(d.status_lines(), [""]);
    }

    #[test]
    fn a_failure_clears_the_field_and_says_so() {
        let mut d = dialog(&["root"]);
        type_into(&mut d, "password", "wrong");
        d.set_busy(true);
        assert!(!button_enabled(&d, "ok"), "busy greys OK");
        d.fail(None);
        assert_eq!(d.password(), "");
        assert!(!button_enabled(&d, "ok"));
        assert_eq!(d.status(), failed());
        assert_eq!(d.form.focus(), d.form.index_of("password"));
        d.set_status("Try again");
        assert_eq!(d.status(), "Try again");
    }

    #[test]
    fn a_pam_error_message_replaces_the_generic_failure_text() {
        let mut d = dialog(&["root"]);
        type_into(&mut d, "password", "wrong");
        d.fail(Some("Account locked."));
        assert_eq!(d.status(), "Account locked.");
    }

    #[test]
    fn wipe_empties_the_field_in_place() {
        let mut d = dialog(&["root"]);
        type_into(&mut d, "password", "hunter2");
        d.wipe();
        assert_eq!(d.password(), "");
        assert!(!button_enabled(&d, "ok") || d.password().is_empty());
    }

    #[test]
    fn cancel_and_redraw_pass_through() {
        let mut d = dialog(&["root"]);
        assert!(matches!(
            d.event(form::Event::Pressed("cancel")),
            Outcome::Cancel
        ));
        assert!(matches!(d.event(form::Event::Cancel), Outcome::Cancel));
        assert!(matches!(d.event(form::Event::Redraw), Outcome::Redraw));
        assert!(matches!(d.event(form::Event::None), Outcome::None));
    }

    #[test]
    fn the_message_wraps_inside_its_column() {
        let long = "Authentication is required to change the system time zone and this program needs it now";
        let lines = wrap_chars(long, MSG_COLS);
        assert!(lines.len() >= 2);
        assert!(lines.iter().all(|l| l.chars().count() <= MSG_COLS));
        let d = dialog_with(long);
        assert_eq!(rect(&d, "message").height, lines.len() as i32 * LINE_H);
    }

    #[test]
    fn a_taller_message_grows_the_client_and_pushes_the_rows_below_it() {
        let one_line = "Authentication is required.";
        assert_eq!(client_size(1), CLIENT, "one line is the baseline too");
        let d = dialog_with(one_line);
        assert_eq!(d.size, CLIENT);
        assert_eq!(rect(&d, "following").y, FOLLOWING_Y);

        let three_lines = "Authentication is required to change the system time zone \
            for this program and it needs your password right now to make sure you \
            are authorized";
        assert_eq!(wrap_chars(three_lines, MSG_COLS).len(), 3);
        assert_eq!(client_size(3), (CLIENT.0, CLIENT.1 + LINE_H));
        let d = dialog_with(three_lines);
        assert_eq!(d.size, (CLIENT.0, CLIENT.1 + LINE_H));
        assert_eq!(rect(&d, "following").y, FOLLOWING_Y + LINE_H);
    }

    #[test]
    fn a_message_wrapped_anew_moves_what_is_under_it() {
        let lines = |n: usize| vec!["line".to_string(); n];
        let made = |n: usize| RunAs::new(&lines(n), &["root".into()], 0, None, None);
        let mut d = made(1);
        for n in [4, 2, 3, 1] {
            d.set_message(&lines(n));
            let fresh = made(n);
            assert_eq!(d.size, fresh.size, "{n} lines");
            let rects =
                |d: &RunAs| -> Vec<_> { d.form.items.iter().map(|i| (i.id, i.rect)).collect() };
            assert_eq!(rects(&d), rects(&fresh), "{n} lines");
        }
    }

    /// The box fits a long action message, an End Process list at its cap with the longest names
    /// under the could-not-check line and the longest End message the agent shows whole, wrapped
    /// as the host wraps them, several identities with a long user name, and each status line the
    /// agent shows, under every interface and text size.
    #[test]
    fn the_box_fits_its_text() {
        let users = ["root", "alice", "maintenance-administrator", "backup"].map(User::from);
        let message = "Authentication is required to mount Kingston DataTraveler 3.0 \
            (/dev/sdc1) referenced in the /etc/fstab file as a removable drive";
        let long = "W".repeat(40) + "...";
        let row = tr!(
            "polkit-end-process-row",
            name = long.clone(),
            pid = 2147483647u32,
            user = long,
        );
        let count = crate::taskmgr::MAX_TARGETS;
        let list = [
            tr!("polkit-process-unchecked", count = count),
            tr!("polkit-end-processes", signal = "kill", count = count),
        ]
        .into_iter()
        .chain(std::iter::repeat_n(row, count))
        .collect::<Vec<_>>()
        .join("\n");
        let unparsed = format!(
            "{}\n{}",
            crate::taskmgr::longest_end_message(),
            tr!("polkit-process-unchecked", count = 0)
        );
        let statuses = [
            &failed(),
            &tr!("run-as-retype"),
            "The account is locked due to 3 failed logins.",
            "(9 minutes left to unlock)",
            "Place your finger on the fingerprint reader",
            "Failed to match fingerprint",
            "The polkit helper could not be started.",
            "Cannot reach the polkit helper: No such file or directory (os error 2)",
        ];
        let over = reprisekit::interfaces::form_overflows(|_, forms, text| {
            let width = forms.text.len(MSG_W);
            let mut forms_drawn = Vec::new();
            let end_lists = [("end list", &list[..]), ("unparsed end", &unparsed[..])];
            for (what, message) in std::iter::once(("message", message)).chain(end_lists) {
                let lines = reprisekit::text::wrap(text, message, width, forms.fonts.size_px);
                let lines: Vec<String> = lines.into_iter().map(String::from).collect();
                forms_drawn.extend(
                    statuses
                        .iter()
                        .flat_map(|status| [(status, false), (status, true)])
                        .map(|(status, caps)| {
                            let icon = Some(Canvas::new(16, 16));
                            let mut d = RunAs::new(&lines, &users, 2, None, icon);
                            d.set_status(status);
                            d.set_caps_lock(caps);
                            (format!("runas {what} \"{status}\" caps {caps}"), d.form)
                        }),
                );
            }
            forms_drawn
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_runas() {
        let theme = reprisekit::theme::Theme {
            access_keys: true,
            ..reprisekit::theme::Theme::default()
        };
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut d = dialog(&["root"]);
        type_into(&mut d, "password", "hunter2");
        d.form
            .consent_settle(std::time::Instant::now() + form::CONSENT_ARM);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(
            &mut c,
            &text,
            &theme.paint(),
            &d.form,
            false,
            theme.fonts.size_px,
        );
        reprisekit::raster::write_preview(&c, "runas.png");
    }
}
