//! The words and the fields of the box ([`crate::secretbox`]) for a VPN's secrets, a labelled field
//! for each the plugin's auth dialog asks. The plugin's title, description and labels are drawn as
//! plain text.

use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::Item;
use reprisekit::raster::Rect;
use reprisekit::text::escape_mnemonic;
use reprisekit::textedit::{Limit, TextEdit};
use reprisekit::tr;

use crate::secretbox::{self, FIELD_H, INTRO_W, ROW_Y, TEXT_X};
use crate::vpn::{Asked, ROWS_MAX};

pub const ICON_NAME: &str = "network-vpn";

/// Bytes.
const VALUE_MAX: usize = 1024;
const LABEL_H: i32 = LINE_H + 2;
const ROW_PITCH: i32 = LABEL_H + FIELD_H + 8;

const FIELDS: [&str; ROWS_MAX] = ["row0", "row1", "row2", "row3", "row4", "row5", "row6", "row7"];
const LABELS: [&str; ROWS_MAX] =
    ["row0_l", "row1_l", "row2_l", "row3_l", "row4_l", "row5_l", "row6_l", "row7_l"];

pub fn title(asked: &Asked, network: &str) -> String {
    match asked.title.trim() {
        "" => tr!("netagent-vpn-title", network = network),
        t => t.to_owned(),
    }
}

/// The plugin's description, else Reprise's. A refusal (`again`) is said above it.
pub fn intro(asked: &Asked, network: &str, again: bool) -> String {
    match (asked.description.trim(), again) {
        ("", false) => tr!("netagent-vpn-intro", network = network),
        ("", true) => tr!("netagent-vpn-again", network = network),
        (d, false) => d.to_owned(),
        (d, true) => format!("{}\n{d}", tr!("netagent-vpn-again", network = network)),
    }
}

/// Under an intro of `intro` lines; each field holds what the plugin gave for it.
pub fn rows(asked: &Asked, intro: usize) -> Vec<secretbox::Field> {
    // The first field's top is the Wi-Fi box's, clear of the icon, unless the intro is longer.
    let top = secretbox::fields_y(ROW_Y - LABEL_H, intro);
    (asked.rows.iter().zip(LABELS.into_iter().zip(FIELDS)).enumerate())
        .map(|(i, (row, (label_id, id)))| {
            let y = top + i as i32 * ROW_PITCH;
            let label_r = Rect::new(TEXT_X, y, INTRO_W, LINE_H);
            let label = Item::label(label_id, label_r, &escape_mnemonic(&row.label));
            let mut edit = if row.secret { TextEdit::secret() } else { TextEdit::new("", false) };
            edit.set_limit(Limit::Bytes(VALUE_MAX));
            edit.paste(&row.value, &[]);
            let rect = Rect::new(TEXT_X, y + LABEL_H, INTRO_W, FIELD_H);
            secretbox::Field::new(label, id, rect, edit)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::need;
    use crate::secretbox::{ICON, MARGIN, Outcome, SecretBox};
    use crate::vpn::Row;
    use reprisekit::controls::form::{self, Control};
    use reprisekit::interface::Interface;
    use reprisekit::kit_tr;
    use reprisekit::raster::Canvas;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;
    use zeroize::Zeroizing;

    const INTRO_COLS: usize = 52;

    fn row(key: &str, label: &str, value: &str, secret: bool) -> Row {
        Row { key: key.into(), label: label.into(), value: Zeroizing::new(value.into()), secret }
    }

    fn asked(rows: Vec<Row>) -> Asked {
        Asked {
            title: "Authenticate VPN Office".into(),
            description: "You need to authenticate to access the Virtual Private Network “Office”."
                .into(),
            rows,
        }
    }

    fn boxed(lines: &[String], a: &Asked) -> SecretBox {
        let (rows, asked) = (rows(a, lines.len()), need::Asked::Vpn(a.clone()));
        SecretBox::new(title(a, "Office"), lines, None, rows, &asked, Default::default(), &[])
    }

    fn vpn_box(a: &Asked) -> SecretBox {
        let lines = reprisekit::text::wrap_chars(&intro(a, "Office", false), INTRO_COLS);
        boxed(&lines, a)
    }

    fn type_into(b: &mut SecretBox, id: &str, s: &str) {
        b.form.focus_id(id);
        for c in s.chars() {
            let ev = b.form.key(form::Key::Edit(reprisekit::textedit::EditKey::Insert(c.into())));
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
        assert_eq!((b.form.edit_text("row0"), b.form.edit_text("row1")), ("alice", ""));
        let status = |b: &SecretBox| match b.form.item("status").map(|i| &i.control) {
            Some(Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        };
        let note = kit_tr!("keys-too-early");
        assert_eq!(status(&b), [note], "the note stands in for Caps Lock's");
        type_into(&mut b, "row1", "h");
        assert_eq!(status(&b), [kit_tr!("caps-lock-on")]);
    }

    fn connect_enabled(b: &SecretBox) -> bool {
        matches!(
            b.form.item("connect").map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    fn rect(b: &SecretBox, id: &str) -> Rect {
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
        assert_eq!(again.lines().next(), Some(refused), "above the plugin's text");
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
        assert_eq!(b.form.focus(), b.form.index_of("row0"), "the first empty field");
        assert!(b.form.item("row2").is_none());
    }

    #[test]
    fn a_label_with_an_ampersand_is_drawn_as_given() {
        let b = vpn_box(&asked(vec![row("pin", "PIN & token", "", true)]));
        let Control::Label { text, .. } = &b.form.item("row0_l").unwrap().control else {
            panic!("a label");
        };
        assert_eq!(reprisekit::text::split_mnemonic(text), ("PIN & token".into(), None));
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
        let Outcome::Connect(v, false) = b.event(form::Event::Default) else {
            panic!("Enter connects");
        };
        let v: Vec<&str> = v.iter().map(|s| s.as_str()).collect();
        assert_eq!(v, ["hunter22", "123456"]);
        assert!(
            !format!("{:?}", row("password", "Password", "hunter22", true)).contains("hunter22")
        );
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
        let a = asked((0..ROWS_MAX).map(|i| row(&format!("s{i}"), "Secret", "", true)).collect());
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
        assert!(rect(&b, FIELDS[0]).y >= ICON.bottom(), "the field clears the icon");
        let show = rect(&b, "show");
        assert!(show.y > last);
        assert!(rect(&b, "status").y > show.bottom());
        for id in ["connect", "cancel"] {
            assert_eq!(rect(&b, id).bottom(), h - MARGIN, "{id}");
        }
    }

    fn intro_lines(text: &TextRenderer, asked: &Asked, w: i32, px: u32) -> Vec<String> {
        let intro = intro(asked, "Office", false);
        reprisekit::text::wrap_capped(text, &intro, w, px, false, crate::INTRO_LINES)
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
            let lines = intro_lines(text, &a, w, px);
            let mut b = boxed(&lines, &a);
            b.set_caps_lock(true);
            let long = Asked { description: "The server says: ".repeat(200), ..a.clone() };
            let cut = intro_lines(text, &long, w, px);
            assert_eq!(cut.len(), crate::INTRO_LINES);
            assert!(cut[crate::INTRO_LINES - 1].ends_with("..."), "{cut:?}");
            let long = boxed(&cut, &long);
            vec![("vpn".to_owned(), b.form.clone()), ("long".to_owned(), long.form.clone())]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    fn drawn() -> Vec<(String, Canvas)> {
        let one = asked(vec![row("password", "Password", "", true)]);
        let two = asked(vec![
            row("password", "Password", "", true),
            row("cert-pass", "Certificate password", "", true),
        ]);
        let bare = Asked { rows: vec![row("password", "Password", "", true)], ..Asked::default() };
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
                let theme = Theme { access_keys: true, ..reprisekit::interfaces::theme_for(i) };
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                let lines = intro_lines(&text, a, INTRO_W, px);
                let mut b = boxed(&lines, a);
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
        let got: Vec<(String, u64)> =
            (drawn().iter()).map(|(k, c)| (k.clone(), reprisekit::pins::fnv(c))).collect();
        let file = reprisekit::crate_dir!().join("tests/pins/vpn.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}
