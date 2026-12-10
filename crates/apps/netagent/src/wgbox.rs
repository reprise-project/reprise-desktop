//! The box that asks for a WireGuard connection's keys: the icon and the intro, a labelled field
//! per key (the private key, each peer's preshared key named by the start of the peer's public
//! key), Show characters, Remember for every asked key (with a note when greyed,
//! [`crate::remember`]), a status line for Caps Lock and the key rule or the note that keys came
//! too early, Connect, greyed until every field holds a key, and Cancel.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, CHECK, Control, Form, Item};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::{Limit, TextEdit};
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

use crate::remember::{self, Row};
use crate::wifi::{
    BUTTONS_GAP, CANCEL_X, CHECK_GAP, CHECKS_GAP, CLIENT_W, CONNECT_X, FIELD_H, ICON, INTRO_W,
    INTRO_Y, MARGIN, NOTE_GAP, ROW_GAP, ROW_Y, STATUS_GAP, STATUS_LINES, TEXT_X,
};
use crate::wireguard::{FIELDS_MAX, Field};

pub const ICON_NAME: &str = "network-vpn";

/// The gap between a field's label and the field under it.
const LABEL_GAP: i32 = 3;
/// The gap between one field and the next key's label.
const FIELD_GAP: i32 = 8;
/// The characters of a peer's public key its label shows.
const PEER_CHARS: usize = 8;
/// A typed key's cap in bytes: a key is 44, with room for stray spaces.
const KEY_MAX: usize = 64;

const FIELD_IDS: [&str; FIELDS_MAX] = ["key0", "key1", "key2", "key3", "key4", "key5"];
const LABEL_IDS: [&str; FIELDS_MAX] = ["key0_l", "key1_l", "key2_l", "key3_l", "key4_l", "key5_l"];

/// The intro for `network`'s `fields`; `again` when the last ones were refused.
pub fn intro(network: &str, fields: &[Field], again: bool) -> String {
    let what = match fields {
        [Field::Private] => "private",
        [Field::Preshared(_)] => "preshared",
        _ => "keys",
    };
    match again {
        true => tr!("netagent-wg-again", network = network, what = what),
        false => tr!("netagent-wg-intro", network = network, what = what),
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

pub enum Outcome {
    None,
    Redraw,
    /// One key per field, in order, and whether Remember is checked.
    Connect(Vec<Zeroizing<String>>, bool),
    Cancel,
}

pub struct WgBox {
    pub form: Form,
    pub size: (i32, i32),
    pub title: String,
    fields: usize,
    caps_lock: bool,
    /// The status says the keys were cleared ([`WgBox::retyped`]) until a field changes.
    retyped: bool,
}

impl WgBox {
    /// `intro` is [`intro`] and `note` the greyed row's [`crate::remember::note`], each already
    /// wrapped to [`INTRO_W`]; `fields` holds 1 to [`FIELDS_MAX`] keys.
    pub fn new(
        title: String,
        intro: &[String],
        icon: Option<Canvas>,
        fields: &[Field],
        remember: Row,
        note: &[String],
    ) -> WgBox {
        let fields = &fields[..fields.len().min(FIELDS_MAX)];
        let refs: Vec<&str> = intro.iter().map(|s| s.as_str()).collect();
        let note: Vec<&str> = note.iter().map(|s| s.as_str()).collect();
        let intro_h = LINE_H * refs.len() as i32;
        let mut y = ROW_Y.max(INTRO_Y + intro_h + ROW_GAP);
        let mut items = vec![
            Item::picture("icon", ICON, icon),
            Item::lines("intro", Rect::new(TEXT_X, INTRO_Y, INTRO_W, intro_h), &refs),
        ];
        for (i, field) in fields.iter().enumerate() {
            let label_r = Rect::new(TEXT_X, y, INTRO_W, LINE_H);
            items.push(Item::label(LABEL_IDS[i], label_r, &label(field)));
            y += LINE_H + LABEL_GAP;
            let mut edit = TextEdit::secret();
            edit.set_limit(Limit::Bytes(KEY_MAX));
            let edit = Control::Edit {
                edit,
                first: Cell::new(0),
                enabled: true,
            };
            items.push(Item::new(
                FIELD_IDS[i],
                Rect::new(TEXT_X, y, INTRO_W, FIELD_H),
                edit,
            ));
            y += FIELD_H + FIELD_GAP;
        }
        let check_y = y - FIELD_GAP + CHECK_GAP;
        let remember_y = check_y + CHECK + CHECKS_GAP;
        let note_y = remember_y + CHECK + NOTE_GAP;
        let note_h = LINE_H * note.len() as i32;
        let status_y = match note_h {
            0 => remember_y + CHECK,
            h => note_y + h,
        } + STATUS_GAP;
        let btn_y = status_y + STATUS_LINES * LINE_H + BUTTONS_GAP;
        items.extend([
            Item::check("show", TEXT_X, check_y, &tr!("netagent-show")),
            Item::check(
                "remember",
                TEXT_X,
                remember_y,
                &tr!("netagent-remember", what = remember::keys(fields.len())),
            )
            .checked(remember.checked)
            .enabled(remember.greyed.is_none()),
            Item::lines("note", Rect::new(TEXT_X, note_y, INTRO_W, note_h), &note),
            Item::lines(
                "status",
                Rect::new(TEXT_X, status_y, INTRO_W, STATUS_LINES * LINE_H),
                &[],
            )
            .live(),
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
        form.focus_id(FIELD_IDS[0]);
        form.band = Some(crate::wifi::band(btn_y));
        WgBox {
            form,
            size: (CLIENT_W, btn_y + BUTTON_H + MARGIN),
            title,
            fields: fields.len(),
            caps_lock: false,
            retyped: false,
        }
    }

    fn ids(&self) -> &'static [&'static str] {
        &FIELD_IDS[..self.fields]
    }

    /// A key or a click the host has already given the form, as an `Outcome`.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed("show") => {
                let shown = self.form.checked("show") == Some(true);
                for id in self.ids() {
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
                let keys = (self.ids().iter())
                    .map(|id| Zeroizing::new(self.form.edit_text(id).trim().to_owned()))
                    .collect();
                self.wipe();
                Outcome::Connect(keys, self.form.checked("remember") == Some(true))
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

    /// Enter came after keys the box dropped ([`Form::take_retype`]): every key is cleared.
    pub fn retyped(&mut self) {
        self.retyped = true;
        self.wipe();
    }

    fn valid(&self) -> bool {
        (self.ids().iter()).all(|id| crate::wireguard::valid(self.form.edit_text(id)))
    }

    /// Connect and the status line, after a key or Caps Lock changed.
    fn sync(&mut self) {
        let valid = self.valid();
        let focused = self.form.focus() == self.form.index_of("connect");
        self.form.set_enabled("connect", valid);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid {
            self.form.focus_id(FIELD_IDS[0]);
        }
        let wrong = self.ids().iter().any(|id| {
            let key = self.form.edit_text(id);
            !key.is_empty() && !crate::wireguard::valid(key)
        });
        let lines: Vec<String> = [
            self.caps_lock.then(|| tr!("netagent-caps")),
            (self.retyped).then(|| tr!("netagent-retype", what = remember::keys(self.fields))),
            wrong.then(|| tr!("netagent-wg-rule")),
        ]
        .into_iter()
        .flatten()
        .collect();
        self.form.set_lines("status", &lines);
    }

    /// Wipes every key field in place.
    pub fn wipe(&mut self) {
        for id in self.ids() {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
        self.sync();
    }
}

impl Drop for WgBox {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remember::{Greyed, keys, note};
    use reprisekit::interface::Interface;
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

    const REMEMBERED: Row = Row {
        checked: true,
        greyed: None,
    };

    fn wg_box(fields: &[Field]) -> WgBox {
        remembering(fields, REMEMBERED)
    }

    fn remembering(fields: &[Field], row: Row) -> WgBox {
        let lines = reprisekit::text::wrap_chars(&intro("Office", fields, false), INTRO_COLS);
        let note = (row.greyed)
            .map(|g| reprisekit::text::wrap_chars(&note(g, keys(fields.len())), INTRO_COLS))
            .unwrap_or_default();
        WgBox::new(
            crate::wifi::title("Office"),
            &lines,
            None,
            fields,
            row,
            &note,
        )
    }

    fn type_into(b: &mut WgBox, id: &'static str, s: &str) -> Outcome {
        b.form.focus_id(id);
        let mut out = Outcome::None;
        for c in s.chars() {
            let ev = b.form.key(form::Key::Char(c));
            out = b.event(ev);
        }
        out
    }

    fn rect(b: &WgBox, id: &str) -> Rect {
        b.form.item(id).unwrap().rect
    }

    fn text_of(b: &WgBox, id: &str) -> String {
        match &b.form.item(id).unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => panic!("a label"),
        }
    }

    fn status(b: &WgBox) -> Vec<String> {
        match b.form.item("status").map(|i| &i.control) {
            Some(Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        }
    }

    fn connect_enabled(b: &WgBox) -> bool {
        matches!(
            b.form.item("connect").map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    #[test]
    fn the_intro_says_which_keys() {
        assert_eq!(
            intro("Office", &[Field::Private], false),
            "The WireGuard connection 'Office' needs its private key."
        );
        assert_eq!(
            intro("Office", &[psk(PEER_A)], false),
            "The WireGuard connection 'Office' needs the preshared key below."
        );
        assert_eq!(
            intro("Office", &all(), false),
            "The WireGuard connection 'Office' needs the keys below."
        );
        assert_eq!(
            intro("Office", &[Field::Private], true),
            "The private key for the WireGuard connection 'Office' was not accepted. Type it \
             again."
        );
        assert_eq!(
            intro("Office", &all(), true),
            "The keys for the WireGuard connection 'Office' were not accepted. Type them again."
        );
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
        assert!(
            rect(&b, "key0_l").y >= ICON.bottom(),
            "the rows clear the icon"
        );
        for (label, field) in [("key0_l", "key0"), ("key1_l", "key1"), ("key2_l", "key2")] {
            let (l, f) = (rect(&b, label), rect(&b, field));
            assert!(l.y >= above, "{label} sits below the row above");
            assert!(
                f.y > l.bottom() - 1 && f.x == l.x,
                "{field} sits under its label"
            );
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
        assert_eq!(b.form.edit_text("key0"), "", "the fields are wiped");
        assert_eq!(b.form.edit_text("key1"), "");
    }

    #[test]
    fn remember_goes_out_with_the_keys_and_a_greyed_one_stays_put() {
        let mut b = wg_box(&[Field::Private]);
        b.form.focus_id("remember");
        let ev = b.form.key(form::Key::Space);
        b.event(ev);
        type_into(&mut b, "key0", KEY);
        assert!(matches!(
            b.event(form::Event::Default),
            Outcome::Connect(_, false)
        ));
        let shared = Row {
            checked: true,
            greyed: Some(Greyed::Shared),
        };
        let b = remembering(&[Field::Private], shared);
        assert!(matches!(
            &b.form.item("remember").unwrap().control,
            Control::Check {
                checked: true,
                enabled: false,
                ..
            }
        ));
        let note = rect(&b, "note");
        assert!(note.y > rect(&b, "remember").bottom() && note.height > 0);
        assert!(rect(&b, "status").y > note.bottom());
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
        b.wipe();
        assert_eq!(status(&b), ["Caps Lock is on."]);
    }

    #[test]
    fn show_characters_unmasks_every_field() {
        let mut b = wg_box(&[Field::Private, psk(PEER_A)]);
        b.form.focus_id("show");
        let ev = b.form.key(form::Key::Space);
        assert!(matches!(b.event(ev), Outcome::Redraw));
        for id in ["key0", "key1"] {
            assert!(matches!(
                &b.form.item(id).unwrap().control,
                Control::Edit { edit, .. } if edit.is_secret() && !edit.is_masked()
            ));
        }
    }

    #[test]
    fn cancel_passes_through() {
        let mut b = wg_box(&[Field::Private]);
        assert!(matches!(b.event(form::Event::Cancel), Outcome::Cancel));
        assert!(matches!(
            b.event(form::Event::Pressed("cancel")),
            Outcome::Cancel
        ));
    }

    /// The box fits its text under every interface and text size, its intro wrapped as the host
    /// wraps it.
    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, theme, text| {
            let px = theme.fonts.size_px;
            let w = theme.paint().text.len(INTRO_W);
            let wrap = |s: &str| {
                reprisekit::text::wrap(text, s, w, px)
                    .into_iter()
                    .map(String::from)
                    .collect::<Vec<_>>()
            };
            let lines = wrap(&intro("Office", &all(), true));
            let note = wrap(&note(Greyed::NoKeyring, "keys"));
            let row = Row {
                checked: false,
                greyed: Some(Greyed::NoKeyring),
            };
            let title = crate::wifi::title("Office");
            let mut b = WgBox::new(title, &lines, None, &all(), row, &note);
            type_into(&mut b, "key0", "short");
            b.set_caps_lock(true);
            vec![("keys".to_owned(), b.form.clone())]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// The box asking the private key empty, typed and shown, and asking the private key and two
    /// preshared keys with Caps Lock and a short key on a shared profile, in Classic, Blue and
    /// Glass at scale 1 and 2.
    fn drawn() -> Vec<(String, Canvas)> {
        /// What is typed into the first field, Show and Caps Lock.
        struct Typed(&'static str, bool, bool);
        let mut out = Vec::new();
        let shared = Row {
            checked: true,
            greyed: Some(Greyed::Shared),
        };
        let states = [
            (
                "private",
                vec![Field::Private],
                Typed("", false, false),
                REMEMBERED,
            ),
            (
                "typed",
                vec![Field::Private],
                Typed(KEY, false, false),
                REMEMBERED,
            ),
            (
                "shown",
                vec![Field::Private],
                Typed(KEY, true, false),
                REMEMBERED,
            ),
            ("peers", all(), Typed("short", false, true), shared),
        ];
        for (name, fields, Typed(typed, show, caps), row) in states {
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
                let wrap = |s: &str| {
                    reprisekit::text::wrap(&text, s, INTRO_W, px)
                        .into_iter()
                        .map(String::from)
                        .collect::<Vec<_>>()
                };
                let lines = wrap(&intro("Office", &fields, false));
                let note = row
                    .greyed
                    .map(|g| wrap(&note(g, keys(fields.len()))))
                    .unwrap_or_default();
                let title = crate::wifi::title("Office");
                let mut b = WgBox::new(title, &lines, None, &fields, row, &note);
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
        let got: Vec<(String, u64)> = (drawn().iter())
            .map(|(k, c)| (k.clone(), reprisekit::pins::fnv(c)))
            .collect();
        let file = reprisekit::crate_dir!().join("tests/pins/wg.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}
