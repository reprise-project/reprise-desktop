//! A saved wireless network's Properties, from the chooser's row menu: whether the profile a join
//! uses (the network's first) joins on its own when in range, and its key while NetworkManager
//! keeps it. A key a secret agent keeps is the agent's to ask, so the sheet has no key rows for it.
//! The title names the profile, and OK waits for NetworkManager before the sheet closes.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Control, Form, Item};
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
const KEY_Y: [i32; 2] = [60, 88];
/// The check box's row below the last row above it.
const CHECK_GAP: i32 = 28;
const BUTTON_GAP_Y: i32 = 20;
const CANCEL_X: i32 = W - MARGIN - BUTTON_W;
const OK_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// A profile's `key-mgmt` as the sheet names it.
fn security_name(key_mgmt: &str) -> String {
    match key_mgmt {
        "" | "owe" => tr!("key-security-open"),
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
    /// OK on a change: `key` is None when the key rows were left empty, which keeps the saved key.
    /// OK with nothing changed is [`Outcome::Cancel`].
    Save {
        autoconnect: bool,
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
    autoconnect: bool,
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
        let keyed = profile.has_key && matches!(profile.key_mgmt.as_str(), "wpa-psk" | "sae");
        let label = |id, y, text: &str| Item::label_at(id, MARGIN, y, LABEL_W, text);
        let value = |id, y, text: &str| Item::label_at(id, FIELD_X, y, FIELD_W, text);
        let mut items = vec![
            label("name_l", NAME_Y, &tr!("wifiprops-name")),
            value("name", NAME_Y, &ssid),
            label("security_l", SECURITY_Y, &tr!("wifiprops-security")),
            value("security", SECURITY_Y, &security_name(&profile.key_mgmt)),
        ];
        let mut last = SECURITY_Y;
        if keyed {
            let secret = |id, y, cue: &str| {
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
            items.extend([
                label("key_l", KEY_Y[0] + LABEL_DY, &tr!("key-network-key")),
                secret("key", KEY_Y[0], &tr!("wifiprops-keep-key-cue")),
                label("confirm_l", KEY_Y[1] + LABEL_DY, &tr!("key-confirm")),
                secret("confirm", KEY_Y[1], ""),
            ]);
            last = KEY_Y[1];
        }
        let check_y = last + CHECK_GAP;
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
        let mut p = WifiProps {
            device: device.to_string(),
            conn_path: profile.path.clone(),
            name,
            key_mgmt: profile.key_mgmt.clone(),
            autoconnect: profile.autoconnect,
            saving: false,
            form: Form::new(items),
            client: (W, btn_y + BUTTON_H + MARGIN),
        };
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

    fn field(&self, id: &str) -> &str {
        self.form.edit_text(id)
    }

    /// Both key rows empty keep the saved key; a typed one is confirmed and NetworkManager takes it.
    fn valid(&self) -> bool {
        let key = self.field("key");
        let ok = match self.key_mgmt.as_str() {
            "sae" => rules::sae_valid(key),
            _ => rules::psk_valid(key),
        };
        (key.is_empty() || ok) && key == self.field("confirm")
    }

    fn sync_button(&mut self) {
        let valid = self.valid() && !self.saving;
        let focused = self.form.focus() == self.form.index_of("ok");
        self.form.set_enabled("ok", valid);
        if focused && !valid {
            self.form.focus_edge(false);
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(_) => {
                self.sync_button();
                Outcome::Redraw
            }
            form::Event::Pressed("ok") | form::Event::Default => {
                if !self.valid() || self.saving {
                    return Outcome::None;
                }
                let key = self.field("key");
                let key = (!key.is_empty()).then(|| Psk::new(key));
                let autoconnect = self.form.checked("auto") == Some(true);
                if key.is_none() && autoconnect == self.autoconnect {
                    return Outcome::Cancel;
                }
                Outcome::Save {
                    autoconnect,
                    key: key.map(|k| match self.key_mgmt.as_str() {
                        "sae" => Key::Sae(k),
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
            has_key: true,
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

    fn typed(p: &mut WifiProps, id: &str, text: &str) {
        p.form.focus_id(id);
        for ch in text.chars() {
            let ev = p.form.key(form::Key::Char(ch));
            p.event(ev);
        }
    }

    fn ok_enabled(p: &WifiProps) -> bool {
        matches!(
            p.form.item("ok").unwrap().control,
            Control::Button { enabled: true, .. }
        )
    }

    fn toggle_auto(p: &mut WifiProps) {
        p.form.focus_id("auto");
        let ev = p.form.key(form::Key::Space);
        p.event(ev);
    }

    #[test]
    fn ok_keeps_the_key_saves_a_confirmed_one_and_sets_autoconnect() {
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
        typed(&mut p, "key", "hunter22");
        assert!(!ok_enabled(&p), "an unconfirmed key greys OK");
        assert_eq!(p.event(form::Event::Default), Outcome::None);
        typed(&mut p, "confirm", "hunter22");
        assert!(ok_enabled(&p));
        toggle_auto(&mut p);
        assert_eq!(
            p.event(form::Event::Pressed("ok")),
            Outcome::Save {
                autoconnect: false,
                key: Some(Key::Psk(Psk::new("hunter22")))
            }
        );
        p.set_saving(true);
        assert!(!ok_enabled(&p), "OK greys while NetworkManager answers");
        assert_eq!(p.event(form::Event::Default), Outcome::None);
        p.set_saving(false);
        assert!(
            ok_enabled(&p),
            "a refused save leaves the typed key to retry"
        );
        assert_eq!(p.event(form::Event::Cancel), Outcome::Cancel);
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
        toggle_auto(&mut p);
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                key: None
            }
        );
    }

    #[test]
    fn a_key_an_agent_keeps_or_an_802_1x_login_has_no_key_rows() {
        let psk =
            || WifiProps::new("/dev/2", &row(vec![profile("Home", "wpa-psk", true)])).unwrap();
        let mut held = profile("Home", "wpa-psk", true);
        held.has_key = false;
        for (r, why) in [
            (row(vec![held]), "the agent asks"),
            (row(vec![profile("Home", "wpa-eap", true)]), "802.1X"),
        ] {
            let p = WifiProps::new("/dev/2", &r).unwrap();
            assert!(p.form.item("key").is_none(), "{why}");
            assert!(p.client.1 < psk().client.1);
        }
        assert!(WifiProps::new("/dev/2", &row(vec![])).is_none());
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
        typed(&mut p, "key", "x");
        typed(&mut p, "confirm", "x");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save {
                autoconnect: true,
                key: Some(Key::Sae(Psk::new("x")))
            },
            "a WPA3 password of any length"
        );
    }
}
