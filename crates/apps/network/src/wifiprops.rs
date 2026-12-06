//! A saved wireless network's Properties, from the chooser's row menu: whether the profile a join
//! uses (the network's first) joins on its own when in range and, for a WPA or WPA3 passphrase
//! or a WEP key, its key and whether it is remembered. A typed key replaces the kept one wherever
//! it is kept, in the profile or the agent's keyring; Remember off leaves it to be asked at each
//! connect. The title names the profile, and OK waits for NetworkManager before the sheet closes.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, CHECK, Control, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use reprisekit::{kit_tr, tr};

use crate::chooser::NetRow;
use crate::nm::{Key, Psk, SavedProfile};
use crate::rules;

const W: i32 = 360;
const MARGIN: i32 = 12;
const LABEL_W: i32 = 124;
const FIELD_X: i32 = 140;
const FIELD_W: i32 = W - MARGIN - FIELD_X;
const FIELD_H: i32 = 20;
const LABEL_DY: i32 = 4;
const NAME_Y: i32 = MARGIN;
const SECURITY_Y: i32 = 32;
const KEY_Y: i32 = 60;
const CONFIRM_Y: i32 = 88;
const SHOW_Y: i32 = CONFIRM_Y + FIELD_H + 7;
const REMEMBER_Y: i32 = SHOW_Y + CHECK + 6;
/// Connect automatically's row below the security row, or below Remember.
const AUTO_GAP: i32 = 28;
const AUTO_GAP_KEYED: i32 = 14;
const BUTTON_GAP_Y: i32 = 20;
const CANCEL_X: i32 = W - MARGIN - BUTTON_W;
const OK_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// A profile's `key-mgmt` as the sheet names it.
fn security_name(key_mgmt: &str) -> String {
    match key_mgmt {
        "" => tr!("key-security-open"),
        "owe" => tr!("wifiprops-security-owe"),
        "wpa-psk" => tr!("key-security-psk"),
        "sae" => tr!("key-security-sae"),
        "none" => tr!("wifiprops-security-wep"),
        _ => tr!("key-security-enterprise"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// OK on a change: `key` is None when the key row was left empty, which keeps the kept key,
    /// and always when `remember` is off. OK with nothing changed is [`Outcome::Cancel`].
    Save {
        autoconnect: bool,
        remember: bool,
        key: Option<Key>,
    },
    Cancel,
}

/// The sheet's model; the host owns the window. `device` is the radio the chooser listed the
/// network on, `conn_path` the profile it edits.
pub struct WifiProps {
    pub device: String,
    pub conn_path: String,
    /// The profile as the chooser names it ([`rules::network_name`]).
    pub name: String,
    key_mgmt: String,
    /// A WEP profile's `wep-key-type`, which a typed key is checked as.
    wep_kind: u32,
    autoconnect: bool,
    /// The profile kept its key when the sheet opened (or has none), so an empty key row keeps it.
    remembered: bool,
    /// OK went out and NetworkManager has not answered yet.
    saving: bool,
    pub form: Form,
    pub client: (i32, i32),
}

impl WifiProps {
    /// None for a network with no saved profile.
    pub fn new(device: &str, row: &NetRow) -> Option<WifiProps> {
        let profile: &SavedProfile = row.profiles.first()?;
        let ssid = row.ssid.to_string();
        let name = rules::network_name(&ssid, &profile.id);
        let keyed = matches!(profile.key_mgmt.as_str(), "wpa-psk" | "sae" | "none");
        let label = |id, y, text: &str| Item::label_at(id, MARGIN, y, LABEL_W, text);
        let value = |id, y, text: &str| Item::label_at(id, FIELD_X, y, FIELD_W, text);
        let mut items = vec![
            label("name_l", NAME_Y, &tr!("wifiprops-name")),
            value("name", NAME_Y, &ssid),
            label("security_l", SECURITY_Y, &tr!("wifiprops-security")),
            value("security", SECURITY_Y, &security_name(&profile.key_mgmt)),
        ];
        let mut check_y = SECURITY_Y + AUTO_GAP;
        if keyed {
            let secret = |id, y, cue: String| {
                let mut edit = TextEdit::secret();
                edit.set_cue(cue);
                Item::new(
                    id,
                    Rect::new(FIELD_X, y, FIELD_W, FIELD_H),
                    Control::Edit {
                        edit,
                        first: Cell::new(0),
                        enabled: true,
                    },
                )
            };
            let cue = match profile.remembered {
                true => tr!("wifiprops-keep-key-cue"),
                false => String::new(),
            };
            // A shared profile's flags are every user's, so only its key may change here.
            items.extend([
                label("key_l", KEY_Y + LABEL_DY, &tr!("key-network-key")),
                secret("key", KEY_Y, cue),
                label("confirm_l", CONFIRM_Y + LABEL_DY, &tr!("key-confirm")),
                secret("confirm", CONFIRM_Y, String::new()),
                Item::check("show", FIELD_X, SHOW_Y, &tr!("eap-show")),
                Item::check("remember", FIELD_X, REMEMBER_Y, &tr!("key-remember"))
                    .checked(profile.remembered)
                    .enabled(profile.mine),
            ]);
            check_y = REMEMBER_Y + CHECK + AUTO_GAP_KEYED;
        }
        let btn_y = check_y + BUTTON_GAP_Y + FIELD_H;
        items.extend([
            Item::check("auto", MARGIN, check_y, &tr!("wifiprops-auto"))
                .checked(profile.autoconnect),
            Item::button(
                "ok",
                Rect::new(OK_X, btn_y, BUTTON_W, BUTTON_H),
                &kit_tr!("ok"),
                true,
                true,
            ),
            Item::button_at(
                "cancel",
                CANCEL_X,
                btn_y,
                BUTTON_W,
                &kit_tr!("cancel"),
                true,
            ),
        ]);
        let mut form = Form::new(items);
        let top = btn_y - form::BAND_ABOVE;
        form.band = Some(Rect::new(0, top, W, btn_y + BUTTON_H + MARGIN - top));
        let mut p = WifiProps {
            device: device.to_string(),
            conn_path: profile.path.clone(),
            name,
            key_mgmt: profile.key_mgmt.clone(),
            wep_kind: profile.wep_key_type,
            autoconnect: profile.autoconnect,
            remembered: !keyed || profile.remembered,
            saving: false,
            form,
            client: (W, btn_y + BUTTON_H + MARGIN),
        };
        p.sync_button();
        p.form.focus_id(if keyed { "key" } else { "auto" });
        Some(p)
    }

    /// OK went out (`true`) or came back refused (`false`): OK greys while NetworkManager answers.
    pub fn set_saving(&mut self, saving: bool) {
        self.saving = saving;
        self.sync_button();
    }

    pub fn saving(&self) -> bool {
        self.saving
    }

    pub fn title(&self) -> String {
        tr!("wifiprops-title", name = self.name.as_str())
    }

    fn shown(&self) -> bool {
        self.form.checked("show") == Some(true)
    }

    /// Remember is checked, or the sheet has no key rows.
    fn remember(&self) -> bool {
        self.form.checked("remember").unwrap_or(true)
    }

    /// Remember off needs no key; on, an empty row keeps a kept key and a typed one must be valid
    /// and, while masked, confirmed.
    fn valid(&self) -> bool {
        if !self.remember() {
            return true;
        }
        let key = self.form.edit_text("key");
        if !self.shown() && key != self.form.edit_text("confirm") {
            return false;
        }
        match (key.is_empty(), self.key_mgmt.as_str()) {
            (true, _) => self.remembered,
            (false, "sae") => rules::sae_valid(key),
            (false, "none") => rules::wep_valid(key, self.wep_kind),
            (false, _) => rules::psk_valid(key),
        }
    }

    fn sync_button(&mut self) {
        let valid = self.valid() && !self.saving;
        let focused = self.form.focus() == self.form.index_of("ok");
        self.form.set_enabled("ok", valid);
        let remember = self.remember();
        for id in ["key_l", "key", "show"] {
            self.form.set_enabled(id, remember);
        }
        for id in ["confirm_l", "confirm"] {
            self.form.set_enabled(id, remember && !self.shown());
        }
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid {
            self.form.focus_edge(false);
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed("show") => {
                self.form.set_shown("key", self.shown());
                self.sync_button();
                Outcome::Redraw
            }
            form::Event::Changed("remember") => {
                if !self.remember() {
                    self.wipe();
                }
                self.sync_button();
                Outcome::Redraw
            }
            form::Event::Changed(_) => {
                self.sync_button();
                Outcome::Redraw
            }
            form::Event::Pressed("ok") | form::Event::Default => {
                if !self.valid() || self.saving {
                    return Outcome::None;
                }
                let remember = self.remember();
                let key = self.form.edit_text("key");
                let key = (remember && !key.is_empty()).then(|| Psk::new(key));
                let autoconnect = self.form.checked("auto") == Some(true);
                if key.is_none() && autoconnect == self.autoconnect && remember == self.remembered {
                    return Outcome::Cancel;
                }
                Outcome::Save {
                    autoconnect,
                    remember,
                    key: key.map(|k| match self.key_mgmt.as_str() {
                        "sae" => Key::Sae(k),
                        "none" => Key::Wep(k),
                        _ => Key::Psk(k),
                    }),
                }
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    fn wipe(&mut self) {
        for id in ["key", "confirm"] {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
    }
}

// Wipes both key fields however the sheet closes.
impl Drop for WifiProps {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nm::Security;

    fn profile(id: &str, key_mgmt: &str, autoconnect: bool) -> SavedProfile {
        SavedProfile {
            path: format!("/settings/{id}"),
            id: id.into(),
            shared: false,
            autoconnect,
            key_mgmt: key_mgmt.into(),
            remembered: true,
            mine: true,
            ..SavedProfile::default()
        }
    }

    fn row(profiles: Vec<SavedProfile>) -> NetRow {
        NetRow {
            ap: "/ap/1".into(),
            ssid: "Home".into(),
            strength: 70,
            security: Security::Psk,
            known: true,
            keyless: false,
            manual: profiles.iter().all(|p| !p.autoconnect),
            profiles,
            active: false,
            tag: String::new(),
        }
    }

    /// Types `text` into the key row and the Confirm row.
    fn keyed(p: &mut WifiProps, text: &str) {
        typed(p, "key", text);
        typed(p, "confirm", text);
    }

    fn typed(p: &mut WifiProps, id: &str, text: &str) {
        p.form.focus_id(id);
        for ch in text.chars() {
            let ev = p.form.key(form::Key::Char(ch));
            p.event(ev);
        }
    }

    fn enabled(p: &WifiProps, id: &str) -> bool {
        matches!(
            p.form.item(id).unwrap().control,
            Control::Button { enabled: true, .. }
                | Control::Edit { enabled: true, .. }
                | Control::Check { enabled: true, .. }
        )
    }

    fn toggle(p: &mut WifiProps, id: &str) {
        p.form.focus_id(id);
        let ev = p.form.key(form::Key::Space);
        p.event(ev);
    }

    #[test]
    fn ok_keeps_the_key_saves_a_typed_one_and_sets_autoconnect() {
        let mut p =
            WifiProps::new("/dev/2", &row(vec![profile("Home 1", "wpa-psk", true)])).unwrap();
        assert_eq!(p.title(), "Home (Home 1) Properties");
        assert_eq!(p.conn_path, "/settings/Home 1");
        assert_eq!(
            p.form.checked("auto"),
            Some(true),
            "a profile that joins on its own"
        );
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Cancel,
            "OK with nothing changed writes nothing"
        );
        keyed(&mut p, "hunter2");
        assert!(!enabled(&p, "ok"), "a seven-character passphrase greys OK");
        assert_eq!(p.event(form::Event::Default), Outcome::None);
        typed(&mut p, "key", "2");
        assert!(!enabled(&p, "ok"), "an unconfirmed key greys OK");
        typed(&mut p, "confirm", "2");
        assert!(enabled(&p, "ok"));
        toggle(&mut p, "auto");
        assert_eq!(
            p.event(form::Event::Pressed("ok")),
            Outcome::Save {
                autoconnect: false,
                remember: true,
                key: Some(Key::Psk(Psk::new("hunter22")))
            }
        );
        p.set_saving(true);
        assert!(!enabled(&p, "ok"), "OK greys while NetworkManager answers");
        assert_eq!(p.event(form::Event::Default), Outcome::None);
        p.set_saving(false);
        assert!(
            enabled(&p, "ok"),
            "a refused save leaves the typed key to retry"
        );
        assert_eq!(p.event(form::Event::Cancel), Outcome::Cancel);
    }

    #[test]
    fn a_key_the_agent_keeps_can_be_retyped() {
        let mut p = WifiProps::new("/dev/2", &row(vec![profile("Home", "wpa-psk", true)])).unwrap();
        assert!(enabled(&p, "key"));
        keyed(&mut p, "hunter22");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: true,
                key: Some(Key::Psk(Psk::new("hunter22")))
            }
        );
    }

    #[test]
    fn show_characters_unmasks_the_key_and_greys_confirm() {
        let mut p = WifiProps::new("/dev/2", &row(vec![profile("Home", "wpa-psk", true)])).unwrap();
        let shown = |p: &WifiProps| match &p.form.item("key").unwrap().control {
            Control::Edit { edit, .. } => edit.is_shown(),
            _ => unreachable!(),
        };
        assert!(!shown(&p));
        typed(&mut p, "key", "hunter22");
        assert!(!enabled(&p, "ok"));
        toggle(&mut p, "show");
        assert!(shown(&p));
        assert!(!enabled(&p, "confirm"));
        assert!(enabled(&p, "ok"), "a shown key needs no confirming");
    }

    #[test]
    fn a_shared_profile_greys_remember_and_keeps_its_key_row() {
        let mut shared = profile("Home", "wpa-psk", true);
        shared.mine = false;
        let mut p = WifiProps::new("/dev/2", &row(vec![shared])).unwrap();
        assert_eq!(p.form.checked("remember"), Some(true));
        assert!(!enabled(&p, "remember"));
        assert!(enabled(&p, "key"));
        keyed(&mut p, "hunter22");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: true,
                key: Some(Key::Psk(Psk::new("hunter22")))
            }
        );
    }

    #[test]
    fn remember_off_greys_and_empties_the_key_and_saves_it_unremembered() {
        let mut p = WifiProps::new("/dev/2", &row(vec![profile("Home", "wpa-psk", true)])).unwrap();
        assert_eq!(p.form.checked("remember"), Some(true));
        keyed(&mut p, "hunter22");
        toggle(&mut p, "remember");
        assert_eq!(p.form.edit_text("key"), "");
        assert_eq!(p.form.edit_text("confirm"), "");
        for id in ["key", "confirm", "show"] {
            assert!(!enabled(&p, id), "{id}");
        }
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: false,
                key: None
            }
        );
    }

    #[test]
    fn remember_on_for_a_key_asked_each_time_needs_a_key() {
        let mut asked = profile("Home", "wpa-psk", true);
        asked.remembered = false;
        let mut p = WifiProps::new("/dev/2", &row(vec![asked])).unwrap();
        assert_eq!(p.form.checked("remember"), Some(false));
        assert!(!enabled(&p, "key"));
        assert_eq!(p.event(form::Event::Default), Outcome::Cancel);
        toggle(&mut p, "remember");
        assert!(!enabled(&p, "ok"), "nothing kept to remember yet");
        keyed(&mut p, "hunter22");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: true,
                key: Some(Key::Psk(Psk::new("hunter22")))
            }
        );
    }

    #[test]
    fn the_sheet_edits_and_shows_the_first_profile_only() {
        let two = row(vec![
            profile("Home manual", "wpa-psk", false),
            profile("Home auto", "wpa-psk", true),
        ]);
        let mut p = WifiProps::new("/dev/2", &two).unwrap();
        assert_eq!(p.title(), "Home (Home manual) Properties");
        assert_eq!(p.conn_path, "/settings/Home manual");
        assert_eq!(
            p.form.checked("auto"),
            Some(false),
            "the first profile's own state"
        );
        toggle(&mut p, "auto");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: true,
                key: None
            }
        );
    }

    #[test]
    fn an_802_1x_login_has_no_key_rows() {
        let psk =
            || WifiProps::new("/dev/2", &row(vec![profile("Home", "wpa-psk", true)])).unwrap();
        let mut p = WifiProps::new("/dev/2", &row(vec![profile("Home", "wpa-eap", true)])).unwrap();
        assert!(p.form.item("key").is_none());
        assert!(p.client.1 < psk().client.1);
        toggle(&mut p, "auto");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: false,
                remember: true,
                key: None
            }
        );
        assert!(WifiProps::new("/dev/2", &row(vec![])).is_none());
    }

    #[test]
    fn the_buttons_sit_on_a_band_to_the_foot() {
        let p = WifiProps::new("/dev/2", &row(vec![profile("Home", "wpa-psk", true)])).unwrap();
        let band = p.form.band.expect("a button band");
        let ok = p.form.item("ok").unwrap().rect;
        assert!(band.y < ok.y && band.bottom() == p.client.1 && band.width == p.client.0);
        let auto = p.form.item("auto").unwrap().rect;
        assert!(
            auto.bottom() <= band.y,
            "the band starts below the last row"
        );
    }

    #[test]
    fn the_key_follows_the_profile_s_key_management_not_the_access_point_s() {
        let sae = row(vec![profile("Home", "sae", true)]);
        assert_eq!(
            sae.security,
            Security::Psk,
            "a transition-mode access point"
        );
        let mut p = WifiProps::new("/dev/2", &sae).unwrap();
        keyed(&mut p, "x");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: true,
                key: Some(Key::Sae(Psk::new("x")))
            },
            "a WPA3 password of any length"
        );
    }

    #[test]
    fn a_wep_profile_takes_a_retyped_key_of_its_type() {
        let wep = |kind| {
            let profile = SavedProfile {
                wep_key_type: kind,
                ..profile("Work", "none", true)
            };
            WifiProps::new("/dev/2", &row(vec![profile])).unwrap()
        };
        let mut p = wep(rules::WEP_KEY);
        assert_eq!(p.form.focus(), p.form.index_of("key"));
        keyed(&mut p, "12345678");
        assert!(!enabled(&p, "ok"), "eight characters are no WEP key");
        let mut p = wep(rules::WEP_KEY);
        keyed(&mut p, "1234567890");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: true,
                key: Some(Key::Wep(Psk::new("1234567890")))
            }
        );
        let mut p = wep(rules::WEP_PASSPHRASE);
        keyed(&mut p, "12345678");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                remember: true,
                key: Some(Key::Wep(Psk::new("12345678")))
            },
            "a passphrase profile takes a passphrase"
        );
    }

    #[test]
    fn an_enhanced_open_profile_is_named_apart_from_an_open_one() {
        assert_eq!(security_name(""), "Open");
        assert_eq!(security_name("owe"), "Enhanced Open");
        assert_eq!(security_name("none"), "WEP");
    }
}
