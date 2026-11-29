//! The box that asks for a Wi-Fi network's key: the icon and the intro, the Network key field,
//! Connect, greyed until NetworkManager would take the key, and Cancel.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::{Limit, TextEdit};
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

use crate::need::Secret;

pub const ICON_NAME: &str = "network-wireless";

pub const CLIENT_W: i32 = 380;
const MARGIN: i32 = 12;
const ICON: Rect = Rect::new(MARGIN, MARGIN, 32, 32);
const TEXT_X: i32 = 56;
/// The intro's column, which the host wraps it to.
pub const INTRO_W: i32 = CLIENT_W - TEXT_X - MARGIN;
/// The intro's cap top shares the icon's top (a 13 px label draws its caps 2 px into its rect).
const INTRO_Y: i32 = 10;
/// The key row's lowest top: clear of the icon.
const ROW_Y: i32 = ICON.y + ICON.height + 16;
const ROW_GAP: i32 = 12;
const LABEL_W: i32 = 84;
const FIELD_X: i32 = TEXT_X + LABEL_W + 4;
const FIELD_W: i32 = CLIENT_W - MARGIN - FIELD_X;
const FIELD_H: i32 = 20;
/// A 13 px label centred in its field.
const LABEL_DY: i32 = 4;
const BUTTONS_GAP: i32 = 20;
const CANCEL_X: i32 = CLIENT_W - MARGIN - BUTTON_W;
const CONNECT_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// The longest key the field takes, in bytes: a WPA key is at most 64, a password at most 1024.
fn key_max(secret: Secret) -> usize {
    match secret {
        Secret::Psk => 64,
        Secret::Sae => 1024,
    }
}

pub fn title(network: &str) -> String {
    tr!("netagent-wifi-title", network = network)
}

/// The intro for `network`; `again` when the last key was refused.
pub fn intro(network: &str, again: bool) -> String {
    if again {
        tr!("netagent-wifi-again", network = network)
    } else {
        tr!("netagent-wifi-intro", network = network)
    }
}

pub enum Outcome {
    None,
    Redraw,
    Connect(Zeroizing<String>),
    Cancel,
}

// `Zeroizing` forwards `Debug` to its contents; this prints everything but the key.
impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Outcome::None => "None",
            Outcome::Redraw => "Redraw",
            Outcome::Connect(_) => "Connect(<redacted>)",
            Outcome::Cancel => "Cancel",
        })
    }
}

pub struct WifiBox {
    pub form: Form,
    pub size: (i32, i32),
    pub title: String,
    secret: Secret,
}

impl WifiBox {
    /// `intro` is [`intro`] already wrapped to [`INTRO_W`].
    pub fn new(title: String, intro: &[String], icon: Option<Canvas>, secret: Secret) -> WifiBox {
        let refs: Vec<&str> = intro.iter().map(|s| s.as_str()).collect();
        let intro_h = LINE_H * refs.len() as i32;
        let row_y = ROW_Y.max(INTRO_Y + intro_h + ROW_GAP);
        let btn_y = row_y + FIELD_H + BUTTONS_GAP;
        let mut edit = TextEdit::secret();
        edit.set_limit(Limit::Bytes(key_max(secret)));
        let items = vec![
            Item::picture("icon", ICON, icon),
            Item::lines("intro", Rect::new(TEXT_X, INTRO_Y, INTRO_W, intro_h), &refs),
            Item::label(
                "key_l",
                Rect::new(TEXT_X, row_y + LABEL_DY, LABEL_W, LINE_H),
                &tr!("netagent-key"),
            ),
            Item::new(
                "key",
                Rect::new(FIELD_X, row_y, FIELD_W, FIELD_H),
                Control::Edit {
                    edit,
                    first: Cell::new(0),
                    enabled: true,
                },
            ),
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
        ];
        let mut form = Form::new(items);
        form.focus_id("key");
        WifiBox {
            form,
            size: (CLIENT_W, btn_y + BUTTON_H + MARGIN),
            title,
            secret,
        }
    }

    /// A key or a click the host has already given the form, as an `Outcome`.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(_) => {
                self.sync_connect();
                Outcome::Redraw
            }
            form::Event::Pressed("connect") | form::Event::Default => {
                if !self.valid() {
                    return Outcome::None;
                }
                let key = Zeroizing::new(self.key().to_owned());
                self.wipe();
                Outcome::Connect(key)
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    fn key(&self) -> &str {
        self.form.edit_text("key")
    }

    fn valid(&self) -> bool {
        self.secret.valid(self.key())
    }

    fn sync_connect(&mut self) {
        let valid = self.valid();
        let focused = self.form.focus() == self.form.index_of("connect");
        self.form.set_enabled("connect", valid);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid {
            self.form.focus_id("key");
        }
    }

    /// Wipes the key field in place.
    pub fn wipe(&mut self) {
        if let Some(Control::Edit { edit, .. }) = self.form.item_mut("key").map(|i| &mut i.control)
        {
            edit.wipe();
        }
        self.sync_connect();
    }
}

impl Drop for WifiBox {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::interface::Interface;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;

    /// Characters that fit [`INTRO_W`] in the test font, for wrapping without a renderer.
    const INTRO_COLS: usize = 52;

    fn wifi_box(network: &str, again: bool, secret: Secret) -> WifiBox {
        let lines = reprisekit::text::wrap_chars(&intro(network, again), INTRO_COLS);
        WifiBox::new(title(network), &lines, None, secret)
    }

    fn type_into(b: &mut WifiBox, s: &str) -> Outcome {
        b.form.focus_id("key");
        let mut out = Outcome::None;
        for c in s.chars() {
            let ev = b.form.key(form::Key::Char(c));
            out = b.event(ev);
        }
        out
    }

    fn rect(b: &WifiBox, id: &str) -> Rect {
        b.form.item(id).unwrap().rect
    }

    fn connect_enabled(b: &WifiBox) -> bool {
        matches!(
            b.form.item("connect").map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    #[test]
    fn the_box_is_titled_and_introduced_by_the_connection_name() {
        assert_eq!(title("Home"), "Connect to Home");
        assert!(intro("Home", false).starts_with("The network \"Home\" needs a network key"));
        assert_eq!(
            intro("Home", true),
            "The key for \"Home\" was not accepted. Type it again."
        );
    }

    #[test]
    fn the_rows_stack_inside_the_client() {
        let b = wifi_box(
            "A network with a rather long name indeed",
            false,
            Secret::Psk,
        );
        let (w, h) = b.size;
        let intro = rect(&b, "intro");
        let key = rect(&b, "key");
        assert!(key.y >= intro.bottom() + ROW_GAP);
        assert!(key.y >= ICON.bottom(), "the field clears the icon");
        assert!(rect(&b, "key_l").right() < key.x);
        assert_eq!(key.right(), w - MARGIN);
        for id in ["connect", "cancel"] {
            let r = rect(&b, id);
            assert!(r.y > key.bottom());
            assert_eq!(r.bottom(), h - MARGIN, "{id}");
        }
        assert_eq!(rect(&b, "cancel").right(), w - MARGIN);
        assert!(rect(&b, "connect").right() < rect(&b, "cancel").x);
        assert!(intro.right() <= w - MARGIN);
    }

    #[test]
    fn connect_waits_for_a_key_networkmanager_takes() {
        let mut b = wifi_box("Home", false, Secret::Psk);
        assert!(!connect_enabled(&b), "greyed while empty");
        assert!(matches!(type_into(&mut b, "short"), Outcome::Redraw));
        assert!(!connect_enabled(&b));
        assert!(matches!(b.event(form::Event::Default), Outcome::None));
        type_into(&mut b, "er!!");
        assert!(connect_enabled(&b), "eight bytes");
        let Outcome::Connect(key) = b.event(form::Event::Default) else {
            panic!("Enter connects");
        };
        assert_eq!(key.as_str(), "shorter!!");
        assert_eq!(b.form.edit_text("key"), "", "the field is wiped");
    }

    #[test]
    fn an_sae_password_takes_any_length_up_to_its_cap() {
        let mut b = wifi_box("Home", false, Secret::Sae);
        type_into(&mut b, "x");
        assert!(connect_enabled(&b));
        let mut b = wifi_box("Home", false, Secret::Psk);
        type_into(&mut b, &"a".repeat(80));
        assert_eq!(
            b.form.edit_text("key").len(),
            64,
            "the field stops at 64 bytes"
        );
    }

    #[test]
    fn the_key_field_is_secret_and_cancel_passes_through() {
        let mut b = wifi_box("Home", false, Secret::Psk);
        assert!(matches!(
            &b.form.item("key").unwrap().control,
            Control::Edit { edit, .. } if edit.is_secret()
        ));
        assert!(matches!(b.event(form::Event::Cancel), Outcome::Cancel));
        assert!(matches!(
            b.event(form::Event::Pressed("cancel")),
            Outcome::Cancel
        ));
        type_into(&mut b, "hunter22");
        assert!(!format!("{:?}", b.event(form::Event::Default)).contains("hunter22"));
    }

    /// The box fits its text under every interface and text size, its intro wrapped as the host
    /// wraps it.
    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, theme, text| {
            [false, true]
                .map(|again| {
                    let px = theme.fonts.size_px;
                    let w = theme.paint().text.len(INTRO_W);
                    let lines = reprisekit::text::wrap(text, &intro("Home", again), w, px);
                    let b = WifiBox::new(title("Home"), &lines, None, Secret::Psk);
                    (format!("again {again}"), b.form.clone())
                })
                .into()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// The box empty, typed into and after a refused key, in Classic, Blue and Glass at scale 1
    /// and 2.
    fn drawn() -> Vec<(String, Canvas)> {
        let mut out = Vec::new();
        let states: [(&str, bool, &str); 3] = [
            ("empty", false, ""),
            ("typed", false, "hunter22"),
            ("refused", true, ""),
        ];
        for (state, again, typed) in states {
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
                let lines = reprisekit::text::wrap(&text, &intro("Home", again), INTRO_W, px);
                let mut b = WifiBox::new(title("Home"), &lines, None, Secret::Psk);
                type_into(&mut b, typed);
                for s in [1, 2] {
                    let (w, h) = b.size;
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    form::draw(&mut c, &text, &theme.paint(), &b.form, true, px);
                    out.push((format!("{state} {look} {s}"), c));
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
        let file = reprisekit::crate_dir!().join("tests/pins/wifi.txt");
        reprisekit::pins::check_file(&file, &got);
    }
}
