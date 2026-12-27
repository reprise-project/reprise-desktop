//! The box that asks for a connection's secrets: its fields, Show characters, Remember
//! ([`crate::remember`]) but for a VPN, and Connect, greyed until every field is taken
//! ([`Asked::valid`]). [`crate::wifi`], [`crate::wgbox`] and [`crate::vpnbox`] word it and lay out
//! its fields.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, CANCEL, CHECK, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::TextEdit;
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

use crate::need::{Asked, Secret};
use crate::remember::Row;

pub const CLIENT_W: i32 = 380;
pub const MARGIN: i32 = 12;
pub const ICON: Rect = Rect::new(MARGIN, MARGIN, 32, 32);
pub const TEXT_X: i32 = 56;
/// The intro's column, which the host wraps it to.
pub const INTRO_W: i32 = CLIENT_W - TEXT_X - MARGIN;
/// The intro's cap top shares the icon's top (a 13 px label draws its caps 2 px into its rect).
const INTRO_Y: i32 = 10;
/// Clear of the icon.
pub const ROW_Y: i32 = ICON.y + ICON.height + 16;
pub const ROW_GAP: i32 = 12;
pub const FIELD_H: i32 = 20;
const CHECK_GAP: i32 = 7;
const CHECKS_GAP: i32 = 6;
const NOTE_GAP: i32 = 4;
const STATUS_GAP: i32 = 8;
const BUTTONS_GAP: i32 = 8;
const CANCEL_X: i32 = CLIENT_W - MARGIN - BUTTON_W;
const CONNECT_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// The top of the fields under an intro of `lines`, at least `min`.
pub fn fields_y(min: i32, lines: usize) -> i32 {
    min.max(INTRO_Y + LINE_H * lines as i32 + ROW_GAP)
}

pub struct Field {
    pub label: Item,
    pub edit: Item,
    /// How many of the asked keys, in order, its text answers.
    pub keys: usize,
}

impl Field {
    pub fn new(label: Item, id: &'static str, rect: Rect, edit: TextEdit) -> Field {
        let edit = Control::Edit { edit, first: Cell::new(0), enabled: true };
        Field { label, edit: Item::new(id, rect, edit), keys: 1 }
    }
}

#[derive(Debug)]
pub enum Outcome {
    None,
    Redraw,
    /// One value per asked key, in its order, and whether Remember is checked.
    Connect(Vec<Zeroizing<String>>, bool),
    Cancel,
}

pub struct SecretBox {
    pub form: Form,
    pub size: (i32, i32),
    pub title: String,
    /// A VPN's without its rows, whose values only the fields hold.
    asked: Asked,
    /// By id, with [`Field::keys`].
    fields: Vec<(&'static str, usize)>,
    caps_lock: bool,
    /// The status says the secrets were cleared ([`SecretBox::retyped`]) until a field changes.
    retyped: bool,
}

impl SecretBox {
    /// `intro` and `note` come wrapped to [`INTRO_W`]; `fields` holds at least one, top to bottom.
    pub fn new(
        title: String,
        intro: &[String],
        icon: Option<Canvas>,
        fields: Vec<Field>,
        asked: &Asked,
        remember: Row,
        note: &[String],
    ) -> SecretBox {
        let lines = |id, y, lines: &[String]| {
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            Item::lines(id, Rect::new(TEXT_X, y, INTRO_W, LINE_H * lines.len() as i32), &refs)
        };
        let vpn = matches!(asked, Asked::Vpn(_));
        let last = fields.last().expect("a box asks for something").edit.rect;
        let ids: Vec<_> = fields.iter().map(|f| (f.edit.id, f.keys)).collect();
        let secret =
            |f: &Field| matches!(&f.edit.control, Control::Edit { edit, .. } if edit.is_secret());
        let masked = fields.iter().any(secret);
        let mut items = vec![Item::picture("icon", ICON, icon), lines("intro", INTRO_Y, intro)];
        items.extend(fields.into_iter().flat_map(|f| [f.label, f.edit]));
        let mut y = last.bottom() + CHECK_GAP;
        if masked {
            items.push(Item::check("show", last.x, y, &tr!("netagent-show")));
            y += CHECK + if vpn { STATUS_GAP } else { CHECKS_GAP };
        }
        if !vpn {
            items.push(
                Item::check("remember", last.x, y, &tr!("netagent-remember"))
                    .checked(remember.checked)
                    .enabled(remember.greyed.is_none()),
            );
            y += CHECK;
            if !note.is_empty() {
                let note = lines("note", y + NOTE_GAP, note);
                y = note.rect.bottom();
                items.push(note);
            }
            y += STATUS_GAP;
        }
        let status_h = LINE_H * if vpn { 1 } else { 2 };
        let btn_y = y + status_h + BUTTONS_GAP;
        items.extend([
            Item::lines("status", Rect::new(TEXT_X, y, INTRO_W, status_h), &[]).live(),
            Item::push_button("connect", CONNECT_X, btn_y, &tr!("netagent-connect")).default(),
            Item::push_button(CANCEL, CANCEL_X, btn_y, &kit_tr!("cancel")),
        ]);
        let height = btn_y + BUTTON_H + MARGIN;
        let top = btn_y - form::BAND_ABOVE;
        // The status says that Caps Lock is on.
        let keep = &["status", "connect", CANCEL];
        let mut form = Form::new(items).fits(FormScroll::new(keep, |form, _| {
            form.band.map_or((0, 0), |b| (b.right(), b.bottom()))
        }));
        form.band = Some(Rect::new(0, top, CLIENT_W, height - top));
        let empty = ids.iter().find(|(id, _)| form.edit_text(id).is_empty());
        form.focus_id(empty.unwrap_or(&ids[0]).0);
        form.set_question(&["intro", "note"]);
        let asked = if vpn { Asked::Vpn(Default::default()) } else { asked.clone() };
        let size = (CLIENT_W, height);
        let (caps_lock, retyped) = (false, false);
        let mut b = SecretBox { form, size, title, asked, fields: ids, caps_lock, retyped };
        b.sync();
        b
    }

    /// `ev` has already been through the form.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        if self.form.take_retype() {
            self.retyped();
            return Outcome::Redraw;
        }
        match ev {
            form::Event::Changed("show") => {
                let shown = self.form.checked("show") == Some(true);
                for (id, _) in &self.fields {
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
                let mut values = Vec::new();
                for (id, keys) in &self.fields {
                    let text = match (&self.asked, self.form.edit_text(id)) {
                        (Asked::WireGuard(_), key) => key.trim(),
                        (_, text) => text,
                    };
                    values.extend(std::iter::repeat_n(Zeroizing::new(text.to_owned()), *keys));
                }
                Outcome::Connect(values, self.form.checked("remember") == Some(true))
            }
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// Read as the box draws.
    pub fn set_caps_lock(&mut self, on: bool) {
        if self.caps_lock != on {
            self.caps_lock = on;
            self.sync();
        }
    }

    /// The Enter or Connect click came after keys the arm dropped ([`Form::take_retype`]). What a
    /// VPN's plain fields hold, drawn as typed, stays for the user to check.
    pub(crate) fn retyped(&mut self) {
        edits(&mut self.form).filter(|e| e.is_secret()).for_each(TextEdit::wipe);
        self.retyped = true;
        self.sync();
    }

    fn valid(&self) -> bool {
        self.fields.iter().all(|(id, _)| self.asked.valid(self.form.edit_text(id)))
    }

    /// After a field or Caps Lock changed.
    fn sync(&mut self) {
        let refused = |t: &str| !t.is_empty() && !self.asked.valid(t);
        let wrong = self.fields.iter().any(|(id, _)| refused(self.form.edit_text(id)));
        let rule = match &self.asked {
            _ if !wrong => None,
            Asked::One(Secret::Psk) => Some(kit_tr!("wpa-key-rule")),
            Asked::One(Secret::SimPin) => Some(tr!("netagent-pin-rule")),
            Asked::One(Secret::MacsecCak) => Some(tr!("netagent-cak-rule")),
            Asked::WireGuard(_) => Some(tr!("netagent-wg-rule")),
            _ => None,
        };
        let caps = self.caps_lock
            && match &self.asked {
                Asked::One(Secret::SimPin | Secret::MacsecCak) => false,
                // Its one line holds the note that keys came too early until that goes.
                Asked::Vpn(_) => !self.retyped,
                _ => true,
            };
        let lines: Vec<String> = [
            caps.then(|| kit_tr!("caps-lock-on")),
            self.retyped.then(|| kit_tr!("keys-too-early")),
            rule,
        ]
        .into_iter()
        .flatten()
        .collect();
        let valid = self.valid();
        self.form.set_enabled_or("connect", valid, self.fields[0].0);
        self.form.set_lines("status", &lines);
    }
}

fn edits(form: &mut Form) -> impl Iterator<Item = &mut TextEdit> {
    form.items.iter_mut().filter_map(|it| match &mut it.control {
        Control::Edit { edit, .. } => Some(edit),
        _ => None,
    })
}

/// However the box closes. A VPN's plain fields, a user name say, are not wiped by themselves.
impl Drop for SecretBox {
    fn drop(&mut self) {
        edits(&mut self.form).for_each(TextEdit::wipe);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reprisekit::interface::Interface;
    use reprisekit::raster::Canvas;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;

    /// Pins in `tests/pins/FILE` the named boxes that `boxes` lays out in the text of each look, at
    /// its size in pixels.
    pub(crate) fn pin_in_every_look(
        pins: &str,
        boxes: impl Fn(&TextRenderer, u32) -> Vec<(&'static str, SecretBox)>,
    ) {
        let mut got = Vec::new();
        for (look, i) in [
            ("Classic", Interface::Classic),
            ("Blue", Interface::Blue),
            ("Glass", Interface::Glass),
        ] {
            let theme = Theme { access_keys: true, ..reprisekit::interfaces::theme_for(i) };
            let text = TextRenderer::load(&theme.fonts);
            let px = theme.fonts.size_px;
            for (name, b) in boxes(&text, px) {
                for s in [1, 2] {
                    let (w, h) = b.size;
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    form::draw(&mut c, &text, &theme.paint(), &b.form, true, px);
                    got.push((format!("{name} {look} {s}"), reprisekit::pins::fnv(&c)));
                }
            }
        }
        reprisekit::check_pins!(pins, &got);
    }
}
