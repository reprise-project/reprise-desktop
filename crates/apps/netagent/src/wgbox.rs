//! The words and the fields of the box ([`crate::secretbox`]) for a WireGuard connection's keys:
//! the private key, and each peer's preshared key named by the start of the peer's public key.

use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::Item;
use reprisekit::raster::Rect;
use reprisekit::textedit::{Limit, TextEdit};
use reprisekit::tr;

use crate::secretbox::{self, FIELD_H, INTRO_W, ROW_Y, TEXT_X};
use crate::wireguard::{FIELDS_MAX, Field};

pub const ICON_NAME: &str = "network-vpn";

const LABEL_GAP: i32 = 3;
const FIELD_GAP: i32 = 8;
const PEER_CHARS: usize = 8;
/// A key is 44 bytes; the rest is room for stray spaces.
const KEY_MAX: usize = 64;

const FIELD_IDS: [&str; FIELDS_MAX] = ["key0", "key1", "key2", "key3", "key4", "key5"];
const LABEL_IDS: [&str; FIELDS_MAX] = ["key0_l", "key1_l", "key2_l", "key3_l", "key4_l", "key5_l"];

pub fn intro(network: &str, again: bool) -> String {
    match again {
        true => tr!("netagent-again", network = network),
        false => tr!("netagent-wg-intro", network = network),
    }
}

fn label(field: &Field) -> String {
    match field {
        Field::Private => tr!("netagent-wg-private"),
        Field::Preshared(public) => {
            let peer: String = public.chars().take(PEER_CHARS).collect();
            tr!("netagent-wg-preshared", peer = peer)
        }
    }
}

/// Under an intro of `intro` lines; `fields` holds 1 to [`FIELDS_MAX`] keys.
pub fn rows(fields: &[Field], intro: usize) -> Vec<secretbox::Field> {
    let top = secretbox::fields_y(ROW_Y, intro);
    (fields.iter().zip(LABEL_IDS.into_iter().zip(FIELD_IDS)).enumerate())
        .map(|(i, (field, (label_id, id)))| {
            let y = top + i as i32 * (LINE_H + LABEL_GAP + FIELD_H + FIELD_GAP);
            let label_r = Rect::new(TEXT_X, y, INTRO_W, LINE_H);
            let label = Item::label(label_id, label_r, &label(field));
            let rect = Rect::new(TEXT_X, y + LINE_H + LABEL_GAP, INTRO_W, FIELD_H);
            let mut edit = TextEdit::secret();
            edit.set_limit(Limit::Bytes(KEY_MAX));
            secretbox::Field::new(label, id, rect, edit)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::need::Asked;
    use crate::remember::{Greyed, Row, note};
    use crate::secretbox::{ICON, MARGIN, Outcome, SecretBox};
    use reprisekit::controls::form::{self, Control};
    use reprisekit::interface::Interface;
    use reprisekit::kit_tr;
    use reprisekit::raster::Canvas;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;

    const KEY: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    const PEER_A: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";
    const PEER_B: &str = "HIgo9xNzJMWLKASShiTqIybxZ0U3wGLiUeJ1PKf8ykw=";
    /// Characters that fit [`INTRO_W`] in the test font, for wrapping without a renderer.
    const INTRO_COLS: usize = 52;

    fn psk(public: &str) -> Field {
        Field::Preshared(public.to_owned())
    }

    fn all() -> Vec<Field> {
        vec![Field::Private, psk(PEER_A), psk(PEER_B)]
    }

    const REMEMBERED: Row = Row { checked: true, greyed: None };

    fn boxed(lines: &[String], fields: &[Field], row: Row, note: &[String]) -> SecretBox {
        let (rows, asked) = (rows(fields, lines.len()), Asked::WireGuard(fields.to_vec()));
        SecretBox::new(crate::wifi::title("Office"), lines, None, rows, &asked, row, note)
    }

    fn wg_box(fields: &[Field]) -> SecretBox {
        remembering(fields, REMEMBERED)
    }

    fn remembering(fields: &[Field], row: Row) -> SecretBox {
        let lines = reprisekit::text::wrap_chars(&intro("Office", false), INTRO_COLS);
        let note = (row.greyed)
            .map(|g| reprisekit::text::wrap_chars(&note(g), INTRO_COLS))
            .unwrap_or_default();
        boxed(&lines, fields, row, &note)
    }

    fn type_into(b: &mut SecretBox, id: &'static str, s: &str) -> Outcome {
        b.form.focus_id(id);
        let mut out = Outcome::None;
        for c in s.chars() {
            let ev = b.form.key(form::Key::Edit(reprisekit::textedit::EditKey::Insert(c.into())));
            out = b.event(ev);
        }
        out
    }

    fn rect(b: &SecretBox, id: &str) -> Rect {
        b.form.item(id).unwrap().rect
    }

    fn text_of(b: &SecretBox, id: &str) -> String {
        match &b.form.item(id).unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => panic!("a label"),
        }
    }

    fn status(b: &SecretBox) -> Vec<String> {
        match b.form.item("status").map(|i| &i.control) {
            Some(Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        }
    }

    fn connect_enabled(b: &SecretBox) -> bool {
        matches!(
            b.form.item("connect").map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    #[test]
    fn each_key_has_a_labelled_field_and_a_peer_is_named_by_its_public_key() {
        let b = wg_box(&all());
        assert_eq!(text_of(&b, "key0_l"), "&Private key:");
        assert_eq!(text_of(&b, "key1_l"), "Preshared key for peer xTIBA5rb…:");
        assert_eq!(text_of(&b, "key2_l"), "Preshared key for peer HIgo9xNz…:");
        assert!(b.form.item("key3").is_none(), "three keys, three fields");
        for id in ["key0", "key1", "key2"] {
            assert!(matches!(
                &b.form.item(id).unwrap().control,
                Control::Edit { edit, .. } if edit.is_secret()
            ));
        }
    }

    #[test]
    fn the_rows_stack_inside_the_client() {
        let b = wg_box(&all());
        let (w, h) = b.size;
        let mut above = rect(&b, "intro").bottom();
        assert!(rect(&b, "key0_l").y >= ICON.bottom(), "the rows clear the icon");
        for (label, field) in [("key0_l", "key0"), ("key1_l", "key1"), ("key2_l", "key2")] {
            let (l, f) = (rect(&b, label), rect(&b, field));
            assert!(l.y >= above, "{label} sits below the row above");
            assert!(f.y > l.bottom() - 1 && f.x == l.x, "{field} sits under its label");
            assert_eq!(f.right(), w - MARGIN);
            above = f.bottom();
        }
        let show = rect(&b, "show");
        assert!(show.y > above);
        let remember = rect(&b, "remember");
        assert!(remember.y > show.bottom() && remember.x == show.x);
        assert!(rect(&b, "status").y > remember.bottom());
        for id in ["connect", "cancel"] {
            assert_eq!(rect(&b, id).bottom(), h - MARGIN, "{id}");
        }
    }

    #[test]
    fn connect_waits_for_every_key_and_sends_them_in_order() {
        let mut b = wg_box(&[Field::Private, psk(PEER_A)]);
        assert!(!connect_enabled(&b), "greyed while empty");
        type_into(&mut b, "key0", KEY);
        assert!(!connect_enabled(&b), "the preshared key is missing");
        type_into(&mut b, "key1", &format!("{PEER_A} "));
        assert!(connect_enabled(&b));
        let Outcome::Connect(keys, true) = b.event(form::Event::Default) else {
            panic!("Enter connects, remembering");
        };
        let keys: Vec<&str> = keys.iter().map(|k| k.as_str()).collect();
        assert_eq!(keys, [KEY, PEER_A], "trimmed, in field order");
    }

    #[test]
    fn the_status_line_says_caps_lock_and_the_key_rule() {
        let mut b = wg_box(&[Field::Private]);
        assert!(status(&b).is_empty());
        type_into(&mut b, "key0", "short");
        let rule = "A WireGuard key is 44 characters of base64 ending in \"=\".";
        assert_eq!(status(&b), [rule]);
        b.set_caps_lock(true);
        assert_eq!(status(&b), ["Caps Lock is on.", rule]);
        b.retyped();
        assert_eq!(status(&b), ["Caps Lock is on.", &kit_tr!("keys-too-early")]);
    }

    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, theme, text| {
            let px = theme.fonts.size_px;
            let w = theme.paint().text.len(INTRO_W);
            let wrap =
                |s: &str| reprisekit::text::wrap(text, s, w, px).into_iter().collect::<Vec<_>>();
            let lines = wrap(&intro("Office", true));
            let note = wrap(&note(Greyed::NoKeyring));
            let row = Row { checked: false, greyed: Some(Greyed::NoKeyring) };
            let mut b = boxed(&lines, &all(), row, &note);
            type_into(&mut b, "key0", "short");
            b.set_caps_lock(true);
            vec![("keys".to_owned(), b.form.clone())]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    fn drawn() -> Vec<(String, Canvas)> {
        /// What is typed into the first field, Show and Caps Lock.
        struct Typed(&'static str, bool, bool);
        let mut out = Vec::new();
        let shared = Row { checked: true, greyed: Some(Greyed::Shared) };
        let states = [
            ("private", vec![Field::Private], Typed("", false, false), REMEMBERED),
            ("typed", vec![Field::Private], Typed(KEY, false, false), REMEMBERED),
            ("shown", vec![Field::Private], Typed(KEY, true, false), REMEMBERED),
            ("peers", all(), Typed("short", false, true), shared),
        ];
        for (name, fields, Typed(typed, show, caps), row) in states {
            for (look, i) in [
                ("Classic", Interface::Classic),
                ("Blue", Interface::Blue),
                ("Glass", Interface::Glass),
            ] {
                let theme = Theme { access_keys: true, ..reprisekit::interfaces::theme_for(i) };
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                let wrap = |s: &str| {
                    reprisekit::text::wrap(&text, s, INTRO_W, px).into_iter().collect::<Vec<_>>()
                };
                let lines = wrap(&intro("Office", false));
                let note = row.greyed.map(|g| wrap(&note(g))).unwrap_or_default();
                let mut b = boxed(&lines, &fields, row, &note);
                type_into(&mut b, "key0", typed);
                if show {
                    b.form.focus_id("show");
                    let ev = b.form.key(form::Key::Space);
                    b.event(ev);
                    b.form.focus_id("key0");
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
        let file = reprisekit::crate_dir!().join("tests/pins/wg.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}
