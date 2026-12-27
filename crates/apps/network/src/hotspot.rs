//! "Create Hotspot": turns a Wi-Fi radio into an access point sharing this computer's connection.

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, CANCEL, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::raster::Rect;
use reprisekit::{kit_tr, tr};

use crate::nm::{Band, Hotspot, Psk};

pub const CLIENT: (i32, i32) = (360, 247);

const MARGIN: i32 = 12;
const LABEL_W: i32 = 96;
const FIELD_X: i32 = 110;
const FIELD_W: i32 = CLIENT.0 - MARGIN - FIELD_X;
const FIELD_H: i32 = 20;
const ROW_Y: [i32; 4] = [40, 70, 120, 150];
const SHOW_Y: i32 = ROW_Y[1] + FIELD_H + 7;
const LABEL_DY: i32 = 4;
const HINT_Y: i32 = ROW_Y[3] + 30;
const CAPS_Y: i32 = HINT_Y + LINE_H;
const BTN_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const CANCEL_X: i32 = CLIENT.0 - MARGIN - BUTTON_W;
const START_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// Fits the dialog's width at every text size.
const WARNING_COLS: usize = 60;
const WARNING_GAP: i32 = 8;

fn security() -> [String; 2] {
    [tr!("hotspot-security-wpa2"), tr!("hotspot-security-wpa3")]
}

/// In [`bands`]' order.
const BANDS: [Band; 3] = [Band::Auto, Band::Bg, Band::A];

fn bands() -> [String; 3] {
    [tr!("hotspot-band-automatic"), tr!("hotspot-band-24"), tr!("hotspot-band-5")]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// `psk` is None to keep the saved password.
    Start {
        spot: Hotspot,
        psk: Option<Psk>,
    },
    Cancel,
}

/// 8 to 63 characters is what both WPA2 and WPA3 clients take. None keeps the saved password.
fn valid(ssid: &str, password: Option<&str>) -> bool {
    (1..=32).contains(&ssid.len()) && password.is_none_or(|p| (8..=63).contains(&p.len()))
}

/// `device` is the radio it was opened for.
pub struct HotspotDialog {
    pub device: String,
    pub form: Form,
    /// Taller by the warning a joined radio gets.
    pub client: (i32, i32),
    opened: Hotspot,
    /// The profile keeps a password.
    kept: bool,
}

fn warning(joined: &str) -> Vec<String> {
    reprisekit::text::wrap_chars(&tr!("hotspot-warning", joined = joined), WARNING_COLS)
}

impl HotspotDialog {
    /// `kept` is whether `spot` has a saved password; `joined` is the network the radio is on,
    /// which the hotspot would take it off.
    pub fn new(device: &str, spot: Hotspot, kept: bool, joined: Option<&str>) -> HotspotDialog {
        let warning = joined.map(warning).unwrap_or_default();
        let grow = match warning.len() as i32 {
            0 => 0,
            n => n * LINE_H + WARNING_GAP,
        };
        let btn_y = BTN_Y + grow;
        let ssid_field =
            Item::edit("ssid", Rect::new(FIELD_X, ROW_Y[0], FIELD_W, FIELD_H), &spot.ssid, true);
        let password_field =
            Item::secret("password", Rect::new(FIELD_X, ROW_Y[1], FIELD_W, FIELD_H));
        let label = |id, i: usize, text: &str| {
            Item::label_at(id, MARGIN, ROW_Y[i] + LABEL_DY, LABEL_W, text)
        };
        let mut items = vec![
            Item::lines(
                "intro",
                Rect::new(MARGIN, MARGIN, CLIENT.0 - 2 * MARGIN, 2 * LINE_H),
                &[&tr!("hotspot-intro")],
            ),
            label("ssid_l", 0, &tr!("hotspot-ssid")),
            ssid_field,
            label("password_l", 1, &tr!("hotspot-password")),
            password_field,
            Item::check("show", FIELD_X, SHOW_Y, &tr!("hotspot-show")),
            label("security_l", 2, &tr!("hotspot-security")),
            Item::combo(
                "security",
                FIELD_X,
                ROW_Y[2],
                FIELD_W,
                &security().each_ref().map(String::as_str),
                2,
            ),
            label("band_l", 3, &tr!("hotspot-band")),
            Item::combo(
                "band",
                FIELD_X,
                ROW_Y[3],
                FIELD_W,
                &bands().each_ref().map(String::as_str),
                3,
            ),
            Item::lines_at("hint", MARGIN, HINT_Y, CLIENT.0 - 2 * MARGIN, &[&tr!("hotspot-hint")]),
            crate::caps_note(MARGIN, CAPS_Y, CLIENT.0 - 2 * MARGIN),
            Item::push_button("start", START_X, btn_y, &tr!("hotspot-start"))
                .enabled(false)
                .default(),
            Item::push_button(CANCEL, CANCEL_X, btn_y, &kit_tr!("cancel")),
        ];
        if !warning.is_empty() {
            let lines: Vec<&str> = warning.iter().map(String::as_str).collect();
            let y = CAPS_Y + LINE_H + WARNING_GAP;
            items.push(Item::lines_at("warning", MARGIN, y, CLIENT.0 - 2 * MARGIN, &lines));
        }
        let fit = FormScroll::new(&["start", CANCEL], |form, _| {
            let end = form.item(CANCEL).map_or(0, |it| it.rect.bottom());
            (CLIENT.0, end + MARGIN)
        });
        let mut d = HotspotDialog {
            device: device.to_string(),
            form: Form::new(items).fits(fit.inset(0, BTN_Y - (CAPS_Y + LINE_H))),
            client: (CLIENT.0, CLIENT.1 + grow),
            opened: spot,
            kept,
        };
        d.form.set_combo("security", usize::from(d.opened.wpa3));
        let band = BANDS.iter().position(|b| *b == d.opened.band);
        d.form.set_combo("band", band.unwrap_or_default());
        if let Some(edit) = d.form.edit_mut("password").filter(|_| kept) {
            edit.set_cue(tr!("vpn-keep-password-cue"));
        }
        d.form.focus_id("password");
        d.sync_button();
        d
    }

    pub fn window_title() -> String {
        tr!("hotspot-title")
    }

    fn spot(&self) -> Hotspot {
        let band = self.form.combo_selected("band").and_then(|i| BANDS.get(i));
        Hotspot {
            ssid: self.form.edit_text("ssid").into(),
            wpa3: self.form.combo_selected("security") == Some(1),
            band: band.copied().unwrap_or_default(),
        }
    }

    pub fn edited(&self) -> bool {
        !self.form.edit_text("password").is_empty() || self.spot() != self.opened
    }

    /// None for an empty field that keeps the saved password.
    fn password(&self) -> Option<&str> {
        Some(self.form.edit_text("password")).filter(|p| !(self.kept && p.is_empty()))
    }

    fn valid(&self) -> bool {
        valid(self.form.edit_text("ssid"), self.password())
    }

    fn sync_button(&mut self) {
        let ok = self.valid();
        self.form.set_enabled("start", ok);
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed("show") => {
                let shown = self.form.checked("show") == Some(true);
                self.form.set_shown("password", shown);
                Outcome::Redraw
            }
            form::Event::Changed(_) => {
                self.sync_button();
                Outcome::Redraw
            }
            form::Event::Pressed("start") | form::Event::Default => {
                if !self.valid() {
                    return Outcome::None;
                }
                Outcome::Start { spot: self.spot(), psk: self.password().map(Psk::new) }
            }
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }
}

pub fn default_ssid() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty() && h.len() <= 32)
        .unwrap_or_else(|| "Reprise".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::Canvas;

    fn desk() -> Hotspot {
        Hotspot { ssid: "desk".into(), ..Hotspot::default() }
    }

    fn dialog(joined: Option<&str>) -> HotspotDialog {
        HotspotDialog::new("/dev/3", desk(), false, joined)
    }

    #[test]
    fn a_saved_hotspot_starts_as_it_was_with_its_password_left_empty() {
        let saved = Hotspot { wpa3: true, band: Band::Bg, ..desk() };
        let open = |kept| HotspotDialog::new("/dev/3", saved.clone(), kept, None);
        let mut d = open(true);
        assert!(!d.edited());
        assert_eq!(d.form.enabled("start"), Some(true));
        let start = Outcome::Start { spot: saved.clone(), psk: None };
        assert_eq!(d.event(form::Event::Default), start);
        type_into(&mut d, "password", "1234567");
        assert!(d.edited());
        assert_eq!(d.form.enabled("start"), Some(false), "a new one needs eight characters");
        assert_eq!(open(false).form.enabled("start"), Some(false), "no password is kept");
        d.form.edit_mut("password").unwrap().wipe();
        d.form.set_combo("band", 0);
        assert!(d.edited());
    }

    #[test]
    fn the_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let joined = "Library Guest Wireless Long Name";
            vec![
                ("hotspot".into(), dialog(None).form),
                ("joined".into(), dialog(Some(joined)).form),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_joined_radio_warns_above_start_that_it_leaves_its_network() {
        let d = dialog(None);
        assert!(d.form.item("warning").is_none());
        assert_eq!(d.client, CLIENT);
        let d = dialog(Some("Home"));
        let lines = d.form.lines("warning").unwrap();
        assert_eq!(
            lines.join(" "),
            "Starting the hotspot disconnects this computer from Home. It stays off that network \
             until the hotspot stops."
        );
        let (warning, start) =
            (d.form.item("warning").unwrap().rect, d.form.item("start").unwrap().rect);
        assert!(warning.bottom() < start.y);
        assert!(warning.y > d.form.item("hint").unwrap().rect.bottom());
        assert_eq!(start.bottom(), d.client.1 - MARGIN, "the dialog grows by the warning");
    }

    fn type_into(d: &mut HotspotDialog, id: &str, s: &str) {
        d.form.focus_id(id);
        for ch in s.chars() {
            let ev = d.form.key(form::Key::Edit(reprisekit::textedit::EditKey::Insert(ch.into())));
            d.event(ev);
        }
    }

    #[test]
    fn start_waits_for_a_long_enough_password() {
        let mut d = dialog(None);
        assert_eq!(d.form.enabled("start"), Some(false));
        assert_eq!(d.event(form::Event::Default), Outcome::None);
        type_into(&mut d, "password", "1234567");
        assert_eq!(d.form.enabled("start"), Some(false), "seven characters is one short");
        type_into(&mut d, "password", "8");
        assert_eq!(d.form.enabled("start"), Some(true));
        assert_eq!(
            d.event(form::Event::Pressed("start")),
            Outcome::Start { spot: desk(), psk: Some(Psk::new("12345678")) }
        );
    }

    #[test]
    fn the_combos_pick_wpa3_and_the_band() {
        let mut d = dialog(None);
        type_into(&mut d, "password", "correct horse");
        d.form.set_combo("security", 1);
        d.form.set_combo("band", 2);
        assert!(matches!(
            d.event(form::Event::Default),
            Outcome::Start { spot: Hotspot { wpa3: true, band: Band::A, .. }, .. }
        ));
        assert_eq!(d.event(form::Event::Cancel), Outcome::Cancel);
    }

    #[test]
    fn the_password_is_a_secret_field_until_show_characters() {
        let mut d = dialog(None);
        type_into(&mut d, "password", "correct horse");
        let shown = |d: &HotspotDialog| d.form.edit("password").unwrap().is_shown();
        assert!(d.form.edit("password").unwrap().is_secret() && !shown(&d));
        assert_eq!(d.password(), Some("correct horse"));
        for want in [true, false] {
            d.form.focus_id("show");
            let ev = d.form.key(form::Key::Space);
            d.event(ev);
            assert_eq!(shown(&d), want);
        }
    }

    #[test]
    fn a_name_takes_one_to_32_bytes() {
        assert!(valid("a", Some("12345678")));
        assert!(!valid("", Some("12345678")));
        assert!(!valid(&"x".repeat(33), None));
        assert!(!valid("a", Some(&"x".repeat(64))));
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_hotspot() {
        let theme =
            reprisekit::theme::Theme { access_keys: true, ..reprisekit::theme::Theme::default() };
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut d = dialog(None);
        type_into(&mut d, "password", "correct horse");
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), &d.form, true, theme.fonts.size_px);
        reprisekit::raster::write_preview(&c, "create-hotspot.png");
    }
}
