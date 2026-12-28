//! The dialogs that create, change and remove your Remote Desktop password.

use repriseapp::keys::{Retyped, show_caps_note};
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, CANCEL, Form, Item, OK};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::remotepassword::Action;
use reprisekit::raster::Rect;
use reprisekit::{kit_tr, tr};
use repriselogin::account::{AccountRefusal, AccountRequest, MIN_REMOTE_PASSWORD};
use zeroize::Zeroizing;

const W: i32 = 360;
const MARGIN: i32 = 12;
const LABEL_W: i32 = 170;
const FIELD_X: i32 = MARGIN + LABEL_W + 4;
const FIELD_W: i32 = W - MARGIN - FIELD_X;
const ROW_H: i32 = 28;
const LABEL_DY: i32 = 4;
const CANCEL_X: i32 = W - MARGIN - BUTTON_W;
const OK_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

pub const LOGIN: &str = "login_password";
pub const NEW: &str = "remote_password";
pub const CONFIRM: &str = "confirm";
pub const WHY: &str = "why";
const CAPS: &str = "caps_lock";
/// All stay in a client cut short: the fields give up width.
const KEPT: [&str; 10] =
    ["login_label", LOGIN, "remote_label", NEW, "confirm_label", CONFIRM, CAPS, WHY, OK, CANCEL];

pub enum Outcome {
    None,
    Redraw,
    /// OK: the request to send; the dialog waits for its reply ([`RdPasswordDialog::refused`]).
    Send(AccountRequest),
    Cancel,
}

pub struct RdPasswordDialog {
    pub form: Form,
    pub action: Action,
    /// Tells this dialog's replies from those of a dialog closed before it.
    pub generation: u64,
    retyped: Retyped,
    waiting: bool,
}

pub fn refusal_text(r: AccountRefusal) -> String {
    match r {
        AccountRefusal::WrongPassword => tr!("rdpassword-wrong-password"),
        AccountRefusal::TooShort => {
            tr!("rdpassword-too-short", min = MIN_REMOTE_PASSWORD as i64)
        }
        AccountRefusal::SameAsLogin => tr!("rdpassword-same-as-login"),
        AccountRefusal::TooCommon => tr!("rdpassword-too-common"),
        AccountRefusal::NotRemoteUser => tr!("rdpassword-not-remote-user"),
        AccountRefusal::Busy | AccountRefusal::Failed => tr!("rdpassword-failed"),
    }
}

/// A field's label id, the field's id and the label's text.
fn fields() -> [(&'static str, &'static str, String); 3] {
    [
        ("login_label", LOGIN, tr!("rdpassword-login-password")),
        ("remote_label", NEW, tr!("rdpassword-new-password")),
        ("confirm_label", CONFIRM, tr!("rdpassword-confirm")),
    ]
}

fn secret((label_id, id, label): &(&'static str, &'static str, String), row: i32) -> [Item; 2] {
    let y = MARGIN + row * ROW_H;
    [
        Item::label_at(label_id, MARGIN, y + LABEL_DY, LABEL_W, label),
        Item::secret(id, Rect::new(FIELD_X, y, FIELD_W, 20)),
    ]
}

fn height(form: &Form) -> i32 {
    form.item(OK).map_or(0, |i| i.rect.bottom()) + MARGIN
}

impl RdPasswordDialog {
    pub fn new(action: Action, generation: u64) -> RdPasswordDialog {
        let all = fields();
        let fields = match action {
            Action::Create | Action::Change => &all[..],
            Action::Remove => &all[..1],
        };
        let mut items: Vec<Item> = (0..).zip(fields).flat_map(|(row, f)| secret(f, row)).collect();
        let rows = fields.len() as i32;
        let caps_y = MARGIN + rows * ROW_H;
        let why_y = caps_y + LINE_H;
        let btn_y = why_y + LINE_H + MARGIN;
        items.extend([
            Item::label_at(CAPS, FIELD_X, caps_y, FIELD_W, "").live(),
            Item::label_at(WHY, MARGIN, why_y, W - 2 * MARGIN, "").live(),
            Item::push_button(OK, OK_X, btn_y, &kit_tr!("ok")).enabled(false).default(),
            Item::push_button(CANCEL, CANCEL_X, btn_y, &kit_tr!("cancel")),
        ]);
        let fit = FormScroll::new(&KEPT, |form, _| (W, height(form)));
        let mut form = Form::new(items).fits(fit);
        form.focus_id(LOGIN);
        let retyped = Retyped::new(NEW, CONFIRM);
        RdPasswordDialog { form, action, generation, retyped, waiting: false }
    }

    pub fn title(&self) -> String {
        match self.action {
            Action::Create => tr!("rdpassword-title-create"),
            Action::Change => tr!("rdpassword-title-change"),
            Action::Remove => tr!("rdpassword-title-remove"),
        }
    }

    pub fn client(&self) -> (i32, i32) {
        (W, height(&self.form))
    }

    pub fn show_caps_lock(&mut self, on: bool) {
        show_caps_note(&mut self.form, CAPS, on);
    }

    /// A key or a click the host has already given the form, as what it should do about it.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(_) => {
                self.tell(ev);
                self.follow();
                Outcome::Redraw
            }
            form::Event::Pressed(OK) | form::Event::Default => match self.request() {
                Some(req) => {
                    self.waiting = true;
                    self.form.set_text(WHY, "");
                    self.follow();
                    Outcome::Send(req)
                }
                None => self.moved(ev),
            },
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => self.moved(ev),
            _ => Outcome::None,
        }
    }

    /// Says why, and empties the fields it was about.
    pub fn refused(&mut self, r: AccountRefusal) {
        self.waiting = false;
        self.form.set_text(WHY, &refusal_text(r));
        let wrong: &[&str] = match r {
            AccountRefusal::WrongPassword => &[LOGIN],
            AccountRefusal::TooShort | AccountRefusal::SameAsLogin | AccountRefusal::TooCommon => {
                &[NEW, CONFIRM]
            }
            _ => &[],
        };
        for id in wrong {
            if let Some(edit) = self.form.edit_mut(id) {
                edit.wipe();
            }
        }
        if let Some(id) = wrong.first() {
            self.form.focus_id(id);
        }
        self.follow();
    }

    #[cfg(test)]
    pub fn why(&self) -> String {
        reprisekit::interfaces::read_out(&self.form).concat()
    }

    fn follow(&mut self) {
        let ready = !self.waiting && self.complete();
        self.form.set_enabled(OK, ready);
    }

    fn complete(&self) -> bool {
        let text = |id| self.form.edit_text(id);
        if text(LOGIN).is_empty() {
            return false;
        }
        match self.action {
            Action::Remove => true,
            Action::Create | Action::Change => {
                text(NEW).chars().count() >= MIN_REMOTE_PASSWORD && text(NEW) == text(CONFIRM)
            }
        }
    }

    /// After an event that changed no field. With the same password twice a refusal may stand there.
    fn moved(&mut self, ev: form::Event) -> Outcome {
        if self.form.edit_text(NEW) != self.form.edit_text(CONFIRM) {
            self.tell(ev);
        }
        Outcome::Redraw
    }

    /// Says why the new password typed so far keeps OK greyed.
    fn tell(&mut self, ev: form::Event) {
        let new = self.form.edit_text(NEW);
        let why = match !new.is_empty() && new.chars().count() < MIN_REMOTE_PASSWORD {
            true => refusal_text(AccountRefusal::TooShort),
            false => String::new(),
        };
        self.retyped.follow(&mut self.form, ev, WHY, why, tr!("rdpassword-differ"));
    }

    fn request(&self) -> Option<AccountRequest> {
        if self.waiting || !self.complete() {
            return None;
        }
        let secret = |id| Zeroizing::new(self.form.edit_text(id).to_owned());
        Some(match self.action {
            Action::Create | Action::Change => AccountRequest::SetRemotePassword {
                login_password: secret(LOGIN),
                remote_password: secret(NEW),
            },
            Action::Remove => AccountRequest::ClearRemotePassword { login_password: secret(LOGIN) },
        })
    }
}

#[cfg(test)]
pub(crate) fn type_into(d: &mut RdPasswordDialog, id: &'static str, text: &str) -> Outcome {
    use reprisekit::textedit::EditKey;
    d.form.focus_id(id);
    let ev = d.form.key(form::Key::Edit(EditKey::Insert(text.into())));
    d.event(ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_needs_matching_new_passwords_of_12_or_more() {
        let mut d = RdPasswordDialog::new(Action::Create, 1);
        assert_eq!(d.form.enabled(OK), Some(false), "greyed when empty");
        type_into(&mut d, LOGIN, "hunter2");
        type_into(&mut d, NEW, "swordfish12");
        type_into(&mut d, CONFIRM, "swordfish12");
        assert_eq!(d.form.enabled(OK), Some(false), "11 characters");
        assert!(matches!(d.event(form::Event::Default), Outcome::Redraw));
        type_into(&mut d, NEW, "é");
        assert_eq!(d.form.enabled(OK), Some(false), "the two differ");
        type_into(&mut d, CONFIRM, "é");
        assert_eq!(d.form.enabled(OK), Some(true), "12 characters, the same twice");
        match d.event(form::Event::Pressed(OK)) {
            Outcome::Send(req) => assert_eq!(
                req,
                AccountRequest::SetRemotePassword {
                    login_password: Zeroizing::new("hunter2".into()),
                    remote_password: Zeroizing::new("swordfish12é".into()),
                }
            ),
            _ => panic!("OK sends the request"),
        }
        assert_eq!(d.form.enabled(OK), Some(false), "greyed while the request is out");
        assert!(matches!(d.event(form::Event::Default), Outcome::Redraw));
        d.refused(AccountRefusal::TooCommon);
        assert_eq!(d.why(), "That password is too common. Use another.");
        assert_eq!(d.form.edit_text(NEW), "");
        assert_eq!(d.form.edit_text(CONFIRM), "");
        d.refused(AccountRefusal::TooShort);
        assert_eq!(d.why(), "Use 12 or more characters.");
        d.refused(AccountRefusal::SameAsLogin);
        assert_eq!(d.why(), "Use a password other than your login password.");
        assert_eq!(d.form.edit_text(NEW), "");
        assert_eq!(d.form.edit_text(CONFIRM), "");
        assert_eq!(d.form.edit_text(LOGIN), "hunter2");
        assert_eq!(d.form.enabled(OK), Some(false));
    }

    #[test]
    fn a_new_password_that_keeps_ok_greyed_says_why() {
        const SHORT: &str = "Use 12 or more characters.";
        const DIFFER: &str = "The two new passwords do not match.";
        let mut d = RdPasswordDialog::new(Action::Change, 1);
        type_into(&mut d, LOGIN, "hunter2");
        assert_eq!(d.why(), "", "nothing typed yet");
        type_into(&mut d, NEW, "swordfish12");
        assert_eq!(d.why(), SHORT);
        type_into(&mut d, CONFIRM, "swordfish12");
        assert_eq!(d.why(), SHORT, "short twice");
        type_into(&mut d, NEW, "34");
        assert_eq!(d.why(), DIFFER);
        type_into(&mut d, CONFIRM, "3");
        assert_eq!(d.why(), "", "it may still become the same");
        let ev = d.form.key(form::Key::Tab { back: true });
        d.event(ev);
        assert_eq!(d.why(), DIFFER, "left too short");
        type_into(&mut d, CONFIRM, "4");
        assert_eq!(d.why(), "");
        assert_eq!(d.form.enabled(OK), Some(true));
        d.refused(AccountRefusal::WrongPassword);
        assert_eq!(d.why(), "The password is incorrect.");
        type_into(&mut d, LOGIN, "h");
        assert_eq!(d.why(), "", "typing again clears the refusal");
    }

    #[test]
    fn clear_asks_only_for_the_login_password() {
        let mut d = RdPasswordDialog::new(Action::Remove, 1);
        assert!(d.form.item(NEW).is_none() && d.form.item(CONFIRM).is_none());
        assert_eq!(d.form.enabled(OK), Some(false));
        type_into(&mut d, LOGIN, "hunter2");
        assert_eq!(d.form.enabled(OK), Some(true));
        match d.event(form::Event::Default) {
            Outcome::Send(req) => assert_eq!(
                req,
                AccountRequest::ClearRemotePassword {
                    login_password: Zeroizing::new("hunter2".into()),
                }
            ),
            _ => panic!("Enter sends the request"),
        }
        assert!(matches!(d.event(form::Event::Cancel), Outcome::Cancel));
    }

    #[test]
    fn the_dialogs_fit_their_text_under_every_interface() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            [Action::Create, Action::Change, Action::Remove]
                .into_iter()
                .flat_map(|a| {
                    [
                        AccountRefusal::SameAsLogin,
                        AccountRefusal::TooShort,
                        AccountRefusal::TooCommon,
                    ]
                    .map(|r| {
                        let mut d = RdPasswordDialog::new(a, 1);
                        d.refused(r);
                        d.form.focus_id(LOGIN);
                        d.show_caps_lock(true);
                        assert_eq!(d.form.label(CAPS), Some("Caps Lock is on."));
                        (format!("{} {r:?}", d.title()), d.form)
                    })
                })
                .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn at_200_percent_text_on_a_640_px_screen_every_field_and_button_shows() {
        let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic)
            .with_form_text(200);
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let mut d = RdPasswordDialog::new(Action::Create, 1);
        d.form.drawn_with(&theme.paint());
        let mut fit = d.form.fit.take().unwrap();
        fit.fit(&mut d.form, (634, 420), &text, theme.fonts.size_px);
        for it in &d.form.items {
            assert!(it.rect.x >= 0 && it.rect.right() <= 317, "{}: {:?}", it.id, it.rect);
        }
    }

    fn pins(d: &RdPasswordDialog) -> [u64; 3] {
        use reprisekit::interface::Interface;
        use reprisekit::raster::Canvas;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::Theme;
        let mut got = [0; 3];
        for (k, i) in
            [Interface::Classic, Interface::Blue, Interface::Glass].into_iter().enumerate()
        {
            let theme = Theme { access_keys: true, ..reprisekit::interfaces::theme_for(i) };
            let text = TextRenderer::load(&theme.fonts);
            let (w, h) = d.client();
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            form::draw(&mut c, &text, &theme.paint(), &d.form, false, theme.fonts.size_px);
            got[k] = reprisekit::pins::fnv(&c);
        }
        got
    }

    #[test]
    fn the_dialogs_pin_their_pixels_in_every_look() {
        let mut got = Vec::new();
        for a in [Action::Create, Action::Remove] {
            let mut d = RdPasswordDialog::new(a, 1);
            got.push((format!("{a:?} empty"), pins(&d)));
            for id in [LOGIN, NEW, CONFIRM] {
                if d.form.item(id).is_some() {
                    type_into(&mut d, id, "swordfish-12");
                }
            }
            got.push((format!("{a:?} typed"), pins(&d)));
            d.refused(AccountRefusal::NotRemoteUser);
            got.push((format!("{a:?} refused"), pins(&d)));
        }
        let got: Vec<_> = got
            .into_iter()
            .flat_map(|(state, h)| {
                ["Classic", "Blue", "Glass"]
                    .into_iter()
                    .zip(h)
                    .map(move |(look, h)| (format!("{state} {look}"), h))
            })
            .collect();
        reprisekit::check_pins!("remote_password_dialogs", &got);
    }
}
