//! Add Account: the box behind Add.... Create stays greyed until the fields hold together; a line says what is missing.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

use crate::acct::Op;

pub const CLIENT: (i32, i32) = (372, 362);

const FULL: &str = "full";
const LOGIN: &str = "login";
const ADMIN: &str = "admin";
const PASSWORD: &str = "password";
const CONFIRM: &str = "confirm";
const AT_LOGIN: &str = "at_login";
const HINT: &str = "hint";
const STANDARD_D: &str = "standard_d";
const ADMIN_D: &str = "admin_d";
const CREATE: &str = "create";
const CANCEL: &str = "cancel";

const X: i32 = 12;
const FIELD_X: i32 = 120;
const FIELD_W: i32 = CLIENT.0 - X - FIELD_X;
const CANCEL_X: i32 = CLIENT.0 - X - BUTTON_W;
const CREATE_X: i32 = CANCEL_X - 6 - BUTTON_W;
const FIELD_H: i32 = 21;
/// The hint's line, kept whether or not it shows: tall enough for its ink in every look, and
/// ending where the view above Create and Cancel ends.
const HINT_Y: i32 = 304;
const HINT_H: i32 = 16;
/// The most [`lay`] narrows the form by; past it the view scrolls across too.
const NARROW_MAX: i32 = 60;

const LOGIN_MAX: usize = 32;
/// The indent and width of what an account type can do, under its radio.
const DESC_X: i32 = X + 30;
const DESC_W: i32 = CLIENT.0 - X - 8 - DESC_X;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Create(Op),
    Cancel,
}

pub struct AddUser {
    pub form: Form,
    /// In a client cut short the fields scroll above Create and Cancel.
    pub fit: FormScroll,
    taken: Vec<String>,
    login_edited: bool,
    /// A change is under way: Create greys until it lands.
    busy: bool,
}

fn field(id: &'static str, y: i32, secret: bool) -> Item {
    Item::new(
        id,
        Rect::new(FIELD_X, y, FIELD_W, FIELD_H),
        Control::Edit {
            edit: if secret {
                TextEdit::secret()
            } else {
                TextEdit::new("", false)
            },
            first: Cell::new(0),
            enabled: true,
        },
    )
}

fn desc(id: &'static str, y: i32, text: &str) -> Item {
    Item::lines_at(id, DESC_X, y, DESC_W, &[text])
}

/// Lays the form out `room.0` wide, as far as [`NARROW_MAX`] under [`CLIENT`]: the intro, groups,
/// fields and hint narrow and Create and Cancel move left by as much.
fn lay(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    let narrow = (CLIENT.0 - room.0).clamp(0, NARROW_MAX);
    for it in &mut form.items {
        let r = &mut it.rect;
        match it.id {
            "intro" | "kind_g" | "password_g" | HINT => r.width = CLIENT.0 - 2 * X - narrow,
            FULL | LOGIN => r.width = FIELD_W - narrow,
            PASSWORD | CONFIRM => r.width = FIELD_W - 12 - narrow,
            STANDARD_D | ADMIN_D => r.width = DESC_W - narrow,
            CREATE => r.x = CREATE_X - narrow,
            CANCEL => r.x = CANCEL_X - narrow,
            _ => {}
        }
    }
    (CLIENT.0 - narrow, CLIENT.1)
}

/// A user name made from a full name: its first word, lower case, kept
/// to the letters and digits a login takes.
pub fn suggest(full: &str) -> String {
    let word = full.split_whitespace().next().unwrap_or("");
    let s: String = word
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-' || *c == '_')
        .collect();
    let s = s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
    s.chars().take(LOGIN_MAX).collect()
}

pub fn login_problem(login: &str, taken: &[String]) -> Option<String> {
    let mut chars = login.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_');
    let rest_ok = login
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if login.is_empty() {
        Some(tr!("add-account-type-name"))
    } else if login.len() > LOGIN_MAX {
        Some(tr!("add-account-name-too-long"))
    } else if !first_ok || !rest_ok {
        Some(tr!("add-account-name-rules"))
    } else if taken.iter().any(|t| t == login) {
        Some(tr!("add-account-name-taken"))
    } else {
        None
    }
}

impl AddUser {
    pub fn new(taken: Vec<String>) -> AddUser {
        let gy = 104;
        let py = 208;
        let by = CLIENT.1 - X - BUTTON_H;
        let intro = tr!("add-account-intro");
        let items = vec![
            Item::lines_at(
                "intro",
                X,
                12,
                CLIENT.0 - 2 * X,
                &intro.lines().collect::<Vec<_>>(),
            ),
            Item::label_at("full_l", X, 52, 100, &tr!("add-account-full-name")),
            field(FULL, 48, false),
            Item::label_at("login_l", X, 80, 100, &tr!("add-account-user-name")),
            field(LOGIN, 76, false),
            Item::group(
                "kind_g",
                Rect::new(X, gy, CLIENT.0 - 2 * X, 94),
                &tr!("add-account-type"),
            ),
            Item::radio(
                "standard",
                X + 12,
                gy + 18,
                &tr!("add-account-standard"),
                "kind",
            )
            .checked(true),
            desc(STANDARD_D, gy + 36, &tr!("props-standard-desc")),
            Item::radio(ADMIN, X + 12, gy + 54, &tr!("add-account-admin"), "kind"),
            desc(ADMIN_D, gy + 72, &tr!("props-admin-desc")),
            Item::group(
                "password_g",
                Rect::new(X, py, CLIENT.0 - 2 * X, 92),
                &tr!("add-account-password-group"),
            ),
            Item::label_at(
                "password_l",
                X + 12,
                py + 22,
                96,
                &tr!("add-account-password"),
            ),
            Item::new(
                PASSWORD,
                Rect::new(FIELD_X, py + 18, FIELD_W - 12, FIELD_H),
                Control::Edit {
                    edit: TextEdit::secret(),
                    first: Cell::new(0),
                    enabled: true,
                },
            ),
            Item::label_at(
                "confirm_l",
                X + 12,
                py + 48,
                96,
                &tr!("add-account-confirm"),
            ),
            Item::new(
                CONFIRM,
                Rect::new(FIELD_X, py + 44, FIELD_W - 12, FIELD_H),
                Control::Edit {
                    edit: TextEdit::secret(),
                    first: Cell::new(0),
                    enabled: true,
                },
            ),
            Item::check(AT_LOGIN, X + 12, py + 72, &tr!("add-account-at-login")),
            Item::label(HINT, Rect::new(X, HINT_Y, CLIENT.0 - 2 * X, HINT_H), ""),
            Item::button(
                CREATE,
                Rect::new(CREATE_X, by, BUTTON_W, BUTTON_H),
                &tr!("add-account-create"),
                false,
                true,
            ),
            Item::button_at(CANCEL, CANCEL_X, by, BUTTON_W, &kit_tr!("cancel"), true),
        ];
        let mut d = AddUser {
            form: Form::new(items),
            fit: FormScroll::new(&[CREATE, CANCEL], lay),
            taken,
            login_edited: false,
            busy: false,
        };
        d.form.focus_id(FULL);
        d.sync();
        d
    }

    fn text(&self, id: &str) -> &str {
        self.form.edit_text(id)
    }

    fn at_login(&self) -> bool {
        self.form.checked(AT_LOGIN) == Some(true)
    }

    pub fn problem(&self) -> Option<String> {
        if self.text(FULL).contains([':', ',']) {
            return Some(tr!("add-account-full-name-chars"));
        }
        if let Some(p) = login_problem(self.text(LOGIN), &self.taken) {
            return Some(p);
        }
        if self.text(PASSWORD).is_empty() {
            Some(tr!("add-account-type-password"))
        } else if self.text(PASSWORD) != self.text(CONFIRM) {
            Some(tr!("add-account-passwords-differ"))
        } else {
            None
        }
    }

    fn sync(&mut self) {
        let problem = self.problem();
        let typed = !self.text(FULL).is_empty() || !self.text(LOGIN).is_empty();
        self.form.set_text(
            HINT,
            if typed {
                problem.as_deref().unwrap_or("")
            } else {
                ""
            },
        );
        self.form
            .set_enabled(CREATE, problem.is_none() && !self.busy);
    }

    /// Create carries the administrator shield unless the user is an `admin`: the helper
    /// that makes the account asks for an administrator's password.
    pub fn shield_create(&mut self, admin: bool) {
        self.form.set_shield(CREATE, !admin);
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        self.sync();
    }

    /// The user names in use as last read, such as one a failed Create made.
    pub fn set_taken(&mut self, taken: Vec<String>) {
        self.taken = taken;
        self.sync();
    }

    fn fill_login(&mut self) {
        if self.login_edited {
            return;
        }
        let s = suggest(self.text(FULL));
        if let Some(Control::Edit { edit, .. }) = self.form.item_mut(LOGIN).map(|i| &mut i.control)
        {
            *edit = TextEdit::new(s, false);
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(FULL) => {
                self.fill_login();
                self.sync();
                Outcome::Redraw
            }
            form::Event::Changed(LOGIN) => {
                self.login_edited = true;
                self.sync();
                Outcome::Redraw
            }
            form::Event::Changed(_) => {
                self.sync();
                Outcome::Redraw
            }
            form::Event::Pressed(CREATE) | form::Event::Default => {
                if self.problem().is_some() || self.busy {
                    return Outcome::None;
                }
                Outcome::Create(Op::Create {
                    login: self.text(LOGIN).to_string(),
                    real_name: self.text(FULL).trim().to_string(),
                    admin: self.form.checked(ADMIN) == Some(true),
                    password: Zeroizing::new(self.text(PASSWORD).to_string()),
                    expire: self.at_login(),
                })
            }
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

impl Drop for AddUser {
    fn drop(&mut self) {
        for id in [PASSWORD, CONFIRM] {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::theme::Theme;

    fn type_into(d: &mut AddUser, id: &str, s: &str) {
        d.form.focus_id(id);
        for ch in s.chars() {
            let ev = d.form.key(form::Key::Char(ch));
            d.event(ev);
        }
    }

    fn create_live(d: &AddUser) -> bool {
        matches!(
            d.form.item(CREATE).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    /// The dialog fits its text under every interface and text size.
    #[test]
    fn the_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut d = AddUser::new(vec![]);
            d.shield_create(false);
            vec![("add".into(), d.form.clone())]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_dialog() {
        use reprisekit::raster::Canvas;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::FontConfig;
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let mut d = AddUser::new(vec!["jo".into()]);
        type_into(&mut d, FULL, "Jo Doe");
        let (w, h) = CLIENT;
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), &d.form, false, 11);
        reprisekit::raster::write_preview(&c, "accounts-add-preview.png");
    }

    #[test]
    fn create_is_shielded_only_for_a_standard_account() {
        let mut d = AddUser::new(Vec::new());
        let shield = |d: &AddUser| d.form.item(CREATE).expect("Create").shield;
        assert!(!shield(&d), "no shield until asked");
        d.shield_create(false);
        assert!(shield(&d));
        d.shield_create(true);
        assert!(!shield(&d));
    }

    #[test]
    fn a_client_cut_short_scrolls_the_fields_above_create_and_cancel() {
        use reprisekit::look::Paint;
        use reprisekit::text::TextRenderer;
        let theme = Theme::default().with_form_text(150);
        let text = TextRenderer::load(&theme.fonts);
        let (u, px) = (theme.text, theme.fonts.size_px);
        let mut d = AddUser::new(Vec::new());
        d.form.drawn_with(&Paint {
            s: 1,
            ..theme.paint()
        });
        let (w, full) = u.size(CLIENT);
        d.fit.fit(&mut d.form, (w, full), &text, px);
        assert!(!d.fit.scrolls(&d.form), "the full client holds the form");
        type_into(&mut d, FULL, "Jo Doe");
        assert_eq!(
            d.problem().as_deref(),
            Some("Type a password for the account.")
        );
        d.fit.fit(&mut d.form, (w, full), &text, px);
        assert!(
            !d.fit.scrolls(&d.form),
            "the full client holds the form with the hint's descenders"
        );
        d.fit.fit(&mut d.form, (w, 464), &text, px);
        assert!(d.fit.scrolls(&d.form), "a short one scrolls it");
        let bar = d.fit.bar(&d.form).expect("a bar down the fields");
        for id in [CREATE, CANCEL] {
            let r = u.rect(d.form.item(id).unwrap().rect);
            assert!(
                r.bottom() <= 464 && r.y > bar.bottom(),
                "{id} {r:?} under {bar:?}"
            );
        }
    }

    /// The form fitted to the whole client at `size`% text under `look`, the hint shown.
    fn fitted_with_hint(
        look: reprisekit::interface::Interface,
        size: u32,
    ) -> (AddUser, Theme, reprisekit::text::TextRenderer) {
        use reprisekit::look::Paint;
        use reprisekit::text::TextRenderer;
        let theme = Theme {
            access_keys: true,
            ..reprisekit::interfaces::theme_for(look).with_form_text(size)
        };
        let text = TextRenderer::load(&theme.fonts);
        let mut d = AddUser::new(Vec::new());
        d.form.drawn_with(&Paint {
            s: 1,
            ..theme.paint()
        });
        let client = theme.text.size(CLIENT);
        d.fit.fit(&mut d.form, client, &text, theme.fonts.size_px);
        type_into(&mut d, FULL, "Bob");
        assert_eq!(
            d.problem().as_deref(),
            Some("Type a password for the account.")
        );
        (d, theme, text)
    }

    #[test]
    fn the_hint_keeps_its_line_and_the_full_client_never_scrolls() {
        use reprisekit::interface::Interface;
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for size in [100, 125, 150] {
                let case = format!("{look:?} at {size}%");
                let (mut d, theme, text) = fitted_with_hint(look, size);
                let hint = d.form.index_of(HINT).unwrap();
                d.form.lay_out_notes(&text, 1, theme.fonts.size_px);
                assert_eq!(
                    d.form.ink_below(hint),
                    0,
                    "{case}: the hint's line holds it"
                );
                assert!(!d.fit.scrolls(&d.form), "{case}: shown, nothing scrolls");
                assert_eq!(d.fit.offset(), (0, 0), "{case}");
                type_into(&mut d, PASSWORD, "pw12345!");
                type_into(&mut d, CONFIRM, "pw12345!");
                assert_eq!(d.problem(), None);
                assert!(!d.fit.scrolls(&d.form), "{case}: cleared, nothing scrolls");
                assert_eq!(d.fit.offset(), (0, 0), "{case}: the intro shows whole");
            }
        }
    }

    #[test]
    fn the_form_with_its_hint_pins_its_pixels_in_every_look() {
        use reprisekit::interface::Interface;
        use reprisekit::raster::Canvas;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for (name, look) in [
            ("Classic", Interface::Classic),
            ("Blue", Interface::Blue),
            ("Glass", Interface::Glass),
        ] {
            let (d, theme, text) = fitted_with_hint(look, 100);
            let (w, h) = theme.text.size(CLIENT);
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            let paint = theme.paint();
            form::draw(&mut c, &text, &paint, &d.form, true, theme.fonts.size_px);
            d.fit.draw(&mut c, &paint, &d.form);
            got.push((format!("hint {name}"), reprisekit::pins::fnv(&c)));
        }
        let file = reprisekit::crate_dir!().join("tests/pins/add_account.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn a_client_cut_short_narrows_the_fields_beside_the_bar_and_scrolls_only_down() {
        use reprisekit::interface::Interface;
        use reprisekit::look::Paint;
        use reprisekit::text::TextRenderer;
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for size in [100, 125, 150] {
                let theme = reprisekit::interfaces::theme_for(look).with_form_text(size);
                let text = TextRenderer::load(&theme.fonts);
                let mut d = AddUser::new(Vec::new());
                d.form.drawn_with(&Paint {
                    s: 1,
                    ..theme.paint()
                });
                let (w, full) = theme.text.size(CLIENT);
                d.fit
                    .fit(&mut d.form, (w, full * 3 / 4), &text, theme.fonts.size_px);
                let case = format!("{look:?} at {size}%");
                assert!(
                    d.fit.bar(&d.form).is_some(),
                    "{case}: the fields scroll down"
                );
                assert_eq!(d.fit.hbar(&d.form), None, "{case}: and not across");
            }
        }
    }

    #[test]
    fn a_user_name_is_suggested_from_the_full_name() {
        assert_eq!(suggest("Jo Doe"), "jo");
        assert_eq!(suggest("  Ádám Kovács"), "dm");
        assert_eq!(suggest("42nd Street"), "nd");
        assert_eq!(suggest(""), "");
    }

    #[test]
    fn user_names_follow_the_login_rules() {
        let taken = vec!["jo".to_string()];
        assert_eq!(login_problem("sam_2-b", &taken), None);
        assert_eq!(
            login_problem("jo", &taken).as_deref(),
            Some("That user name is taken.")
        );
        assert!(login_problem("Sam", &taken).is_some());
        assert!(login_problem("2sam", &taken).is_some());
        assert!(login_problem(&"a".repeat(33), &taken).is_some());
        assert_eq!(
            login_problem("", &taken),
            Some(tr!("add-account-type-name"))
        );
    }

    #[test]
    fn create_waits_for_a_name_and_a_matching_password() {
        let mut d = AddUser::new(vec!["jo".into()]);
        assert!(!create_live(&d));
        type_into(&mut d, FULL, "Sam Lee");
        assert_eq!(d.text(LOGIN), "sam", "filled in from the full name");
        assert_eq!(
            d.problem().as_deref(),
            Some("Type a password for the account.")
        );
        type_into(&mut d, PASSWORD, "pw12345!");
        type_into(&mut d, CONFIRM, "pw12345?");
        assert_eq!(d.problem().as_deref(), Some("The passwords do not match."));
        if let Some(Control::Edit { edit, .. }) = d.form.item_mut(CONFIRM).map(|i| &mut i.control) {
            edit.wipe();
        }
        type_into(&mut d, CONFIRM, "pw12345!");
        assert!(create_live(&d));
        assert_eq!(
            d.event(form::Event::Pressed(CREATE)),
            Outcome::Create(Op::Create {
                login: "sam".into(),
                real_name: "Sam Lee".into(),
                admin: false,
                password: Zeroizing::new("pw12345!".into()),
                expire: false,
            })
        );
    }

    #[test]
    fn create_greys_while_a_change_is_under_way_and_takes_names_made_since() {
        let mut d = AddUser::new(Vec::new());
        type_into(&mut d, FULL, "Sam Lee");
        type_into(&mut d, PASSWORD, "pw12345!");
        type_into(&mut d, CONFIRM, "pw12345!");
        d.set_busy(true);
        assert!(!create_live(&d));
        assert_eq!(d.event(form::Event::Default), Outcome::None);
        d.set_busy(false);
        assert!(create_live(&d));
        d.set_taken(vec!["sam".into()]);
        assert_eq!(d.problem().as_deref(), Some("That user name is taken."));
        assert!(!create_live(&d));
    }

    #[test]
    fn a_second_enter_on_create_during_a_job_does_nothing_and_create_gets_the_focus_back() {
        let mut d = AddUser::new(Vec::new());
        type_into(&mut d, FULL, "Sam Lee");
        type_into(&mut d, PASSWORD, "pw12345!");
        type_into(&mut d, CONFIRM, "pw12345!");
        d.form.focus_id(CREATE);
        let ev = d.form.key(form::Key::Enter);
        assert!(matches!(d.event(ev), Outcome::Create(_)));
        d.set_busy(true);
        let ev = d.form.key(form::Key::Enter);
        assert_eq!(d.event(ev), Outcome::None);
        assert_eq!(d.form.focus(), None, "no other button holds the focus");
        d.set_busy(false);
        assert_eq!(d.form.focus(), d.form.index_of(CREATE));
        d.set_busy(true);
        d.set_busy(false);
        d.set_taken(vec![d.text(LOGIN).to_string()]);
        assert_eq!(
            d.form.focus(),
            None,
            "a login the failed job made greys Create again"
        );
        let ev = d.form.key(form::Key::Enter);
        assert_eq!(d.event(ev), Outcome::None, "and Enter cancels nothing");
    }

    fn tick(d: &mut AddUser, id: &str) {
        d.form.focus_id(id);
        let ev = d.form.key(form::Key::Space);
        d.event(ev);
    }

    #[test]
    fn a_new_account_always_gets_a_password_even_one_asked_for_again_at_login() {
        let mut d = AddUser::new(Vec::new());
        type_into(&mut d, LOGIN, "lee");
        type_into(&mut d, FULL, "Sam");
        assert_eq!(d.text(LOGIN), "lee", "a typed user name stays");
        tick(&mut d, AT_LOGIN);
        tick(&mut d, ADMIN);
        assert_eq!(
            d.problem().as_deref(),
            Some("Type a password for the account.")
        );
        assert!(!create_live(&d));
        assert_eq!(d.event(form::Event::Default), Outcome::None);
        type_into(&mut d, PASSWORD, "first-pw1");
        type_into(&mut d, CONFIRM, "first-pw1");
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::Create(Op::Create {
                login: "lee".into(),
                real_name: "Sam".into(),
                admin: true,
                password: Zeroizing::new("first-pw1".into()),
                expire: true,
            })
        );
    }
}
