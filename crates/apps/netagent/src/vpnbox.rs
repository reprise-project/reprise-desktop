//! The box that asks for a VPN's secrets: the icon and the plugin's description (or Reprise's
//! intro), a labelled field per secret the plugin's auth dialog asks, filled with what it gave,
//! Show characters while one is a password, a status line for Caps Lock or the note that keys came
//! too early, Connect, greyed until every field holds something, and Cancel. The plugin's title,
//! description and labels are drawn as plain text, the description at most [`INTRO_LINES`] lines.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, CHECK, Control, Form, Item};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{TextRenderer, escape_mnemonic};
use reprisekit::textedit::{Limit, TextEdit};
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

use crate::vpn::{Asked, ROWS_MAX};
use crate::wifi::{
    BUTTONS_GAP, CANCEL_X, CHECK_GAP, CLIENT_W, CONNECT_X, FIELD_H, ICON, INTRO_W, INTRO_Y, MARGIN,
    ROW_GAP, ROW_Y, STATUS_GAP, TEXT_X,
};

pub const ICON_NAME: &str = "network-vpn";

/// The most lines of the intro shown.
pub const INTRO_LINES: usize = 6;
/// The longest secret a field takes, in bytes.
const VALUE_MAX: usize = 1024;
/// A label's top above its field.
const LABEL_H: i32 = LINE_H + 2;
/// From one row's label to the next.
const ROW_PITCH: i32 = LABEL_H + FIELD_H + 8;

const FIELDS: [&str; ROWS_MAX] = [
    "row0", "row1", "row2", "row3", "row4", "row5", "row6", "row7",
];
const LABELS: [&str; ROWS_MAX] = [
    "row0_l", "row1_l", "row2_l", "row3_l", "row4_l", "row5_l", "row6_l", "row7_l",
];

/// The box's title: the plugin's, else Reprise's for `network`.
pub fn title(asked: &Asked, network: &str) -> String {
    match asked.title.trim() {
        "" => tr!("netagent-vpn-title", network = network),
        t => t.to_owned(),
    }
}

/// The intro: the plugin's description, else Reprise's for `network`. A box asked `again` after
/// the secrets were refused says so above the plugin's description.
pub fn intro(asked: &Asked, network: &str, again: bool) -> String {
    match (asked.description.trim(), again) {
        ("", false) => tr!("netagent-vpn-intro", network = network),
        ("", true) => tr!("netagent-vpn-again", network = network),
        (d, false) => d.to_owned(),
        (d, true) => format!("{}\n{d}", tr!("netagent-vpn-again", network = network)),
    }
}

/// [`intro`] wrapped to `width` at `px`, cut to [`INTRO_LINES`].
pub fn intro_lines(
    text: &TextRenderer,
    asked: &Asked,
    network: &str,
    again: bool,
    width: i32,
    px: u32,
) -> Vec<String> {
    let intro = intro(asked, network, again);
    let lines = reprisekit::text::wrap_capped(text, &intro, width, px, false, INTRO_LINES);
    lines.into_iter().map(String::from).collect()
}

pub enum Outcome {
    None,
    Redraw,
    /// Each row's value, in order.
    Connect(Vec<Zeroizing<String>>),
    Cancel,
}

impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Outcome::None => f.write_str("None"),
            Outcome::Redraw => f.write_str("Redraw"),
            Outcome::Connect(v) => write!(f, "Connect(<{} redacted>)", v.len()),
            Outcome::Cancel => f.write_str("Cancel"),
        }
    }
}

pub struct VpnBox {
    pub form: Form,
    pub size: (i32, i32),
    pub title: String,
    rows: usize,
    caps_lock: bool,
    /// The status says the secrets were cleared ([`VpnBox::retyped`]) until a field changes.
    retyped: bool,
}

impl VpnBox {
    /// `intro` is [`intro_lines`]; `asked` holds at most [`ROWS_MAX`] rows.
    pub fn new(title: String, intro: &[String], icon: Option<Canvas>, asked: &Asked) -> VpnBox {
        let refs: Vec<&str> = intro.iter().map(|s| s.as_str()).collect();
        let intro_h = LINE_H * refs.len() as i32;
        // The first field's top is the Wi-Fi box's, clear of the icon, unless the intro is longer.
        let rows_y = (ROW_Y - LABEL_H).max(INTRO_Y + intro_h + ROW_GAP);
        let rows = asked.rows.len().min(ROWS_MAX);
        let any_secret = asked.rows.iter().take(rows).any(|r| r.secret);
        let mut items = vec![
            Item::picture("icon", ICON, icon),
            Item::lines("intro", Rect::new(TEXT_X, INTRO_Y, INTRO_W, intro_h), &refs),
        ];
        for (i, row) in asked.rows.iter().take(rows).enumerate() {
            let y = rows_y + i as i32 * ROW_PITCH;
            let mut edit = if row.secret {
                TextEdit::secret()
            } else {
                TextEdit::new("", false)
            };
            edit.set_limit(Limit::Bytes(VALUE_MAX));
            edit.paste(&row.value, &[]);
            items.push(Item::label(
                LABELS[i],
                Rect::new(TEXT_X, y, INTRO_W, LINE_H),
                &escape_mnemonic(&row.label),
            ));
            items.push(Item::new(
                FIELDS[i],
                Rect::new(TEXT_X, y + LABEL_H, INTRO_W, FIELD_H),
                Control::Edit {
                    edit,
                    first: Cell::new(0),
                    enabled: true,
                },
            ));
        }
        let fields_end = rows_y + rows as i32 * ROW_PITCH - 8;
        let mut y = fields_end + CHECK_GAP;
        if any_secret {
            items.push(Item::check("show", TEXT_X, y, &tr!("netagent-show")));
            y += CHECK + STATUS_GAP;
        }
        items.push(Item::lines("status", Rect::new(TEXT_X, y, INTRO_W, LINE_H), &[]).live());
        let btn_y = y + LINE_H + BUTTONS_GAP;
        items.extend([
            Item::button(
                "connect",
                Rect::new(CONNECT_X, btn_y, BUTTON_W, BUTTON_H),
                &tr!("netagent-connect"),
                false,
                true,
            ),
            Item::button(
                "cancel",
                Rect::new(CANCEL_X, btn_y, BUTTON_W, BUTTON_H),
                &kit_tr!("cancel"),
                true,
                false,
            ),
        ]);
        let mut form = Form::new(items);
        form.band = Some(crate::wifi::band(btn_y));
        let mut b = VpnBox {
            form,
            size: (CLIENT_W, btn_y + BUTTON_H + MARGIN),
            title,
            rows,
            caps_lock: false,
            retyped: false,
        };
        let first_empty = (0..rows).find(|&i| b.value(i).is_empty()).unwrap_or(0);
        if rows > 0 {
            b.form.focus_id(FIELDS[first_empty]);
        }
        b.sync();
        b
    }

    fn value(&self, i: usize) -> &str {
        self.form.edit_text(FIELDS[i])
    }

    fn valid(&self) -> bool {
        (0..self.rows).all(|i| !self.value(i).is_empty())
    }

    /// A key or a click the host has already given the form, as an `Outcome`.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed("show") => {
                let shown = self.form.checked("show") == Some(true);
                for id in &FIELDS[..self.rows] {
                    self.form.set_shown(id, shown);
                }
                Outcome::Redraw
            }
            form::Event::Changed(_) => {
                self.retyped = false;
                self.sync();
                Outcome::Redraw
            }
            form::Event::Pressed("connect") | form::Event::Default => {
                if !self.valid() {
                    return Outcome::None;
                }
                let values = (0..self.rows)
                    .map(|i| Zeroizing::new(self.value(i).to_owned()))
                    .collect();
                self.wipe();
                Outcome::Connect(values)
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// Caps Lock's state, read as the box draws.
    pub fn set_caps_lock(&mut self, on: bool) {
        if self.caps_lock != on {
            self.caps_lock = on;
            self.sync();
        }
    }

    /// Connect and the status line, after a field or Caps Lock changed.
    fn sync(&mut self) {
        let valid = self.valid();
        let focused = self.form.focus() == self.form.index_of("connect");
        self.form.set_enabled("connect", valid);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid && self.rows > 0 {
            self.form.focus_id(FIELDS[0]);
        }
        // One line: the note that keys came too early stands in for Caps Lock's until it goes.
        let status = match (self.retyped, self.caps_lock) {
            (true, _) => {
                let what = if self.secrets().count() == 1 {
                    "password"
                } else {
                    "passwords"
                };
                Some(tr!("netagent-retype", what = what))
            }
            (false, caps) => caps.then(|| tr!("netagent-caps")),
        };
        let lines: Vec<String> = status.into_iter().collect();
        self.form.set_lines("status", &lines);
    }

    /// The masked fields' edits, which Enter after dropped keys clears.
    fn secrets(&mut self) -> impl Iterator<Item = &mut TextEdit> {
        (self.form.items.iter_mut())
            .filter(|it| FIELDS[..self.rows].contains(&it.id))
            .filter_map(|it| match &mut it.control {
                Control::Edit { edit, .. } if edit.is_secret() => Some(edit),
                _ => None,
            })
    }

    /// Enter came after keys the box dropped ([`Form::take_retype`]): every secret is cleared,
    /// and the rest, drawn as typed, stays for the user to check.
    pub fn retyped(&mut self) {
        self.secrets().for_each(TextEdit::wipe);
        self.retyped = true;
        self.sync();
    }

    /// Wipes every field in place.
    pub fn wipe(&mut self) {
        for id in &FIELDS[..self.rows] {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
        self.sync();
    }
}

impl Drop for VpnBox {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vpn::Row;
    use reprisekit::interface::Interface;
    use reprisekit::theme::Theme;

    const INTRO_COLS: usize = 52;

    fn row(key: &str, label: &str, value: &str, secret: bool) -> Row {
        Row {
            key: key.into(),
            label: label.into(),
            value: Zeroizing::new(value.into()),
            secret,
        }
    }

    fn asked(rows: Vec<Row>) -> Asked {
        Asked {
            title: "Authenticate VPN Office".into(),
            description: "You need to authenticate to access the Virtual Private Network “Office”."
                .into(),
            rows,
        }
    }

    fn vpn_box(a: &Asked) -> VpnBox {
        let lines = reprisekit::text::wrap_chars(&intro(a, "Office", false), INTRO_COLS);
        VpnBox::new(title(a, "Office"), &lines, None, a)
    }

    fn type_into(b: &mut VpnBox, id: &str, s: &str) {
        b.form.focus_id(id);
        for c in s.chars() {
            let ev = b.form.key(form::Key::Char(c));
            b.event(ev);
        }
    }

    #[test]
    fn enter_after_dropped_keys_clears_the_secrets_and_keeps_the_rest() {
        let a = asked(vec![
            row("user", "User name", "alice", false),
            row("password", "Password", "", true),
        ]);
        let mut b = vpn_box(&a);
        b.set_caps_lock(true);
        type_into(&mut b, "row1", "hunter22");
        b.retyped();
        assert_eq!((b.value(0), b.value(1)), ("alice", ""));
        let status = |b: &VpnBox| match b.form.item("status").map(|i| &i.control) {
            Some(Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        };
        let note = tr!("netagent-retype", what = "password");
        assert_eq!(status(&b), [note], "the note stands in for Caps Lock's");
        type_into(&mut b, "row1", "h");
        assert_eq!(status(&b), [tr!("netagent-caps")]);
    }

    fn connect_enabled(b: &VpnBox) -> bool {
        matches!(
            b.form.item("connect").map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    fn rect(b: &VpnBox, id: &str) -> Rect {
        b.form.item(id).unwrap().rect
    }

    #[test]
    fn the_plugins_title_and_description_are_used_else_reprises() {
        let a = asked(vec![]);
        assert_eq!(title(&a, "Office"), "Authenticate VPN Office");
        assert!(intro(&a, "Office", false).starts_with("You need to authenticate"));
        let bare = Asked::default();
        assert_eq!(title(&bare, "Office"), "Connect to Office");
        assert_eq!(
            intro(&bare, "Office", false),
            "Type the password for the VPN connection 'Office'."
        );
        let refused =
            "The password for the VPN connection 'Office' was not accepted. Type it again.";
        assert_eq!(intro(&bare, "Office", true), refused);
        let again = intro(&a, "Office", true);
        assert_eq!(
            again.lines().next(),
            Some(refused),
            "above the plugin's text"
        );
        assert!(again.contains("You need to authenticate"));
    }

    #[test]
    fn each_asked_secret_gets_a_field_filled_with_what_the_plugin_gave() {
        let a = asked(vec![
            row("password", "Password", "", true),
            row("user", "User name", "alice", false),
        ]);
        let b = vpn_box(&a);
        assert_eq!(b.form.edit_text("row1"), "alice");
        assert!(matches!(
            &b.form.item("row0").unwrap().control,
            Control::Edit { edit, .. } if edit.is_secret()
        ));
        assert!(matches!(
            &b.form.item("row1").unwrap().control,
            Control::Edit { edit, .. } if !edit.is_secret()
        ));
        assert_eq!(
            b.form.focus(),
            b.form.index_of("row0"),
            "the first empty field"
        );
        assert!(b.form.item("row2").is_none());
    }

    #[test]
    fn a_label_with_an_ampersand_is_drawn_as_given() {
        let b = vpn_box(&asked(vec![row("pin", "PIN & token", "", true)]));
        let Control::Label { text, .. } = &b.form.item("row0_l").unwrap().control else {
            panic!("a label");
        };
        assert_eq!(
            reprisekit::text::split_mnemonic(text),
            ("PIN & token".into(), None)
        );
    }

    #[test]
    fn connect_waits_for_every_field_and_returns_them_in_order() {
        let a = asked(vec![
            row("password", "Password", "", true),
            row("otp", "One-time code", "", true),
        ]);
        let mut b = vpn_box(&a);
        assert!(!connect_enabled(&b));
        type_into(&mut b, "row0", "hunter22");
        assert!(!connect_enabled(&b), "the code is still empty");
        assert!(matches!(b.event(form::Event::Default), Outcome::None));
        type_into(&mut b, "row1", "123456");
        assert!(connect_enabled(&b));
        let Outcome::Connect(v) = b.event(form::Event::Default) else {
            panic!("Enter connects");
        };
        let v: Vec<&str> = v.iter().map(|s| s.as_str()).collect();
        assert_eq!(v, ["hunter22", "123456"]);
        assert_eq!(b.form.edit_text("row0"), "", "the fields are wiped");
        assert!(!format!("{:?}", Outcome::Connect(vec![Zeroizing::new("x".into())])).contains('x'));
    }

    #[test]
    fn show_characters_unmasks_every_secret_field_and_comes_only_with_one() {
        let a = asked(vec![
            row("password", "Password", "", true),
            row("cert-pass", "Certificate password", "", true),
        ]);
        let mut b = vpn_box(&a);
        b.form.focus_id("show");
        let ev = b.form.key(form::Key::Space);
        b.event(ev);
        for id in ["row0", "row1"] {
            assert!(matches!(
                &b.form.item(id).unwrap().control,
                Control::Edit { edit, .. } if edit.is_secret() && !edit.is_masked()
            ));
        }
        let plain = vpn_box(&asked(vec![row("user", "User name", "", false)]));
        assert!(plain.form.item("show").is_none());
    }

    #[test]
    fn the_rows_stack_inside_the_client() {
        let a = asked(
            (0..ROWS_MAX)
                .map(|i| row(&format!("s{i}"), "Secret", "", true))
                .collect(),
        );
        let b = vpn_box(&a);
        let (w, h) = b.size;
        let intro = rect(&b, "intro");
        let mut last = intro.bottom();
        for i in 0..ROWS_MAX {
            let (l, f) = (rect(&b, LABELS[i]), rect(&b, FIELDS[i]));
            assert!(l.y >= last, "row {i}");
            assert!(f.y >= l.bottom());
            assert_eq!(f.right(), w - MARGIN);
            last = f.bottom();
        }
        assert!(
            rect(&b, FIELDS[0]).y >= ICON.bottom(),
            "the field clears the icon"
        );
        let show = rect(&b, "show");
        assert!(show.y > last);
        assert!(rect(&b, "status").y > show.bottom());
        for id in ["connect", "cancel"] {
            assert_eq!(rect(&b, id).bottom(), h - MARGIN, "{id}");
        }
    }

    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, theme, text| {
            let px = theme.fonts.size_px;
            let w = theme.paint().text.len(INTRO_W);
            let a = asked(vec![
                row("password", "Password", "", true),
                row("cert-pass", "Certificate password", "", true),
            ]);
            let lines = intro_lines(text, &a, "Office", false, w, px);
            let mut b = VpnBox::new(title(&a, "Office"), &lines, None, &a);
            b.set_caps_lock(true);
            let long = Asked {
                description: "The server says: ".repeat(200),
                ..a.clone()
            };
            let cut = intro_lines(text, &long, "Office", false, w, px);
            assert_eq!(cut.len(), INTRO_LINES);
            assert!(cut[INTRO_LINES - 1].ends_with("..."), "{cut:?}");
            let long = VpnBox::new(title(&long, "Office"), &cut, None, &long);
            vec![
                ("vpn".to_owned(), b.form.clone()),
                ("long".to_owned(), long.form.clone()),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// The box asking one password, typed into and shown, two secrets, with Caps Lock, and with
    /// Reprise's own intro, in Classic, Blue and Glass at scale 1 and 2.
    fn drawn() -> Vec<(String, Canvas)> {
        let one = asked(vec![row("password", "Password", "", true)]);
        let two = asked(vec![
            row("password", "Password", "", true),
            row("cert-pass", "Certificate password", "", true),
        ]);
        let bare = Asked {
            rows: vec![row("password", "Password", "", true)],
            ..Asked::default()
        };
        let states: [(&str, &Asked, &str, bool, bool); 6] = [
            ("empty", &one, "", false, false),
            ("typed", &one, "hunter22", false, false),
            ("shown", &one, "hunter22", true, false),
            ("two", &two, "", false, false),
            ("caps", &one, "", false, true),
            ("bare", &bare, "", false, false),
        ];
        let mut out = Vec::new();
        for (name, a, typed, show, caps) in states {
            for (look, i) in [
                ("Classic", Interface::Classic),
                ("Blue", Interface::Blue),
                ("Glass", Interface::Glass),
            ] {
                let theme = Theme {
                    access_keys: true,
                    ..reprisekit::interfaces::theme_for(i)
                };
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                let lines = intro_lines(&text, a, "Office", false, INTRO_W, px);
                let mut b = VpnBox::new(title(a, "Office"), &lines, None, a);
                type_into(&mut b, "row0", typed);
                if show {
                    b.form.focus_id("show");
                    let ev = b.form.key(form::Key::Space);
                    b.event(ev);
                    b.form.focus_id("row0");
                }
                b.set_caps_lock(caps);
                for s in [1, 2] {
                    let (w, h) = b.size;
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    form::draw(&mut c, &text, &theme.paint(), &b.form, true, px);
                    out.push((format!("{name} {look} {s}"), c));
                }
            }
        }
        out
    }

    #[test]
    fn the_box_pins_its_pixels_in_every_look() {
        reprisekit::pins::fonts();
        let got: Vec<(String, u64)> = (drawn().iter())
            .map(|(k, c)| (k.clone(), reprisekit::pins::fnv(c)))
            .collect();
        let file = reprisekit::crate_dir!().join("tests/pins/vpn.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}
