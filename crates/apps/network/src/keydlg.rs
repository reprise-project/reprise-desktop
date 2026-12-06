pub mod eap;

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use reprisekit::{kit_tr, tr};

use crate::nm::{Key, Psk, Security, Ssid};
use crate::rules;

pub const CLIENT: (i32, i32) = (380, 240);

const MARGIN: i32 = 12;
const INTRO_Y: i32 = MARGIN;
const INTRO_W: i32 = CLIENT.0 - 2 * MARGIN;
const INTRO_COLS: usize = 62;

const LABEL_X: i32 = MARGIN;
const LABEL_W: i32 = 124;
const FIELD_X: i32 = 140;
const FIELD_W: i32 = CLIENT.0 - MARGIN - FIELD_X;
const FIELD_H: i32 = 20;
const ROW_Y: [i32; 2] = [112, 140];
const LABEL_DY: i32 = 4;
/// The Remember row's gap under the confirmation field.
const REMEMBER_DY: i32 = 7;
/// The status line between Remember and the buttons, which says why the keys were cleared.
const STATUS_Y: i32 = 186;
const HIDDEN_STATUS_Y: i32 = 174;

const BTN_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const CANCEL_X: i32 = CLIENT.0 - MARGIN - BUTTON_W;
const CONNECT_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// The hidden-network dialog: the name and security rows above the two key rows.
pub const HIDDEN_CLIENT: (i32, i32) = (CLIENT.0, 224);
const HIDDEN_ROW_Y: [i32; 4] = [48, 76, 104, 132];
const HIDDEN_SECURITY_COUNT: usize = 4;

fn hidden_security() -> [String; HIDDEN_SECURITY_COUNT] {
    [
        tr!("key-security-open"),
        tr!("key-security-psk"),
        tr!("key-security-sae"),
        tr!("key-security-enterprise"),
    ]
}
const HIDDEN_KINDS: [Security; 4] = [
    Security::Open,
    Security::Psk,
    Security::Sae,
    Security::Enterprise,
];
/// The longest SSID in bytes, 802.11's limit.
const SSID_MAX: usize = 32;

/// Whether `key` joins a network of `security`, a WEP one of `wep-key-type` `wep_kind`.
fn key_ok(key: &str, security: Security, wep_kind: u32) -> bool {
    match security {
        Security::Sae => rules::sae_valid(key),
        Security::Wep => rules::wep_valid(key, wep_kind),
        _ => rules::psk_valid(key),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// Join with this key, None for an open hidden network.
    Connect(Option<Key>),
    /// A hidden 802.1X network: its login goes on in the enterprise dialog.
    Enterprise,
    Cancel,
}

/// The key dialog for a network in the list, or for a hidden one (`hidden`), which adds the
/// network's name and a choice of security above the key rows.
pub struct KeyDialog {
    /// The radio it was raised for, which its key dials on.
    pub device: String,
    ssid: Ssid,
    pub ap: String,
    security: Security,
    pub hidden: bool,
    pub form: Form,
    shared: bool,
    /// The saved WEP profile's `wep-key-type` ([`KeyDialog::wep_kind`]).
    wep_kind: u32,
}

impl KeyDialog {
    pub fn new(device: &str, ssid: &Ssid, ap: &str, security: Security) -> KeyDialog {
        let intro = intro_lines(&ssid.to_string());
        let refs: Vec<&str> = intro.iter().map(|s| s.as_str()).collect();
        let items = vec![
            Item::lines_at("intro", MARGIN, INTRO_Y, INTRO_W, &refs),
            Item::label_at(
                "key_l",
                LABEL_X,
                ROW_Y[0] + LABEL_DY,
                LABEL_W,
                &tr!("key-network-key"),
            ),
            field("key", ROW_Y[0]),
            Item::label_at(
                "confirm_l",
                LABEL_X,
                ROW_Y[1] + LABEL_DY,
                LABEL_W,
                &tr!("key-confirm"),
            ),
            field("confirm", ROW_Y[1]),
            remember(ROW_Y[1]),
            status(STATUS_Y, INTRO_W),
            connect_button(false),
            Item::button_at(
                "cancel",
                CANCEL_X,
                BTN_Y,
                BUTTON_W,
                &kit_tr!("cancel"),
                true,
            ),
        ];
        KeyDialog {
            device: device.into(),
            ssid: ssid.clone(),
            ap: ap.into(),
            security,
            hidden: false,
            form: armed(items),
            shared: false,
            wep_kind: 0,
        }
    }

    /// The prompt for a network whose saved profile isn't this user's alone (`shared`): its flags
    /// are every user's, so Remember stays greyed, checked as the profile keeps the key
    /// (`remembered`).
    pub fn shared(mut self, shared: bool, remembered: bool) -> KeyDialog {
        self.shared = shared;
        if shared {
            self.form.set_check("remember", remembered);
            self.sync_button();
        }
        self
    }

    /// The prompt for a saved WEP profile of `wep-key-type` `kind`, which the key is checked as.
    pub fn wep_kind(mut self, kind: u32) -> KeyDialog {
        self.wep_kind = kind;
        self
    }

    /// The dialog for a network that is in no scan, joined through no access point ("/").
    pub fn hidden(device: &str) -> KeyDialog {
        let label = |id, i: usize, text: &str| {
            Item::label_at(id, LABEL_X, HIDDEN_ROW_Y[i] + LABEL_DY, LABEL_W, text)
        };
        let key = field("key", HIDDEN_ROW_Y[2]);
        let confirm = field("confirm", HIDDEN_ROW_Y[3]);
        let btn_y = HIDDEN_CLIENT.1 - MARGIN - BUTTON_H;
        let mut connect = connect_button(false);
        connect.rect.y = btn_y;
        let intro = tr!("key-hidden-intro");
        let items = vec![
            Item::lines_at(
                "intro",
                MARGIN,
                INTRO_Y,
                INTRO_W,
                &intro.lines().collect::<Vec<_>>(),
            ),
            label("ssid_l", 0, &tr!("key-ssid")),
            Item::edit(
                "ssid",
                Rect::new(FIELD_X, HIDDEN_ROW_Y[0], FIELD_W, FIELD_H),
                "",
                true,
            ),
            label("security_l", 1, &tr!("key-security")),
            Item::combo(
                "security",
                FIELD_X,
                HIDDEN_ROW_Y[1],
                FIELD_W,
                &hidden_security().each_ref().map(String::as_str),
                HIDDEN_SECURITY_COUNT,
            ),
            label("key_l", 2, &tr!("key-network-key")),
            key,
            label("confirm_l", 3, &tr!("key-confirm")),
            confirm,
            remember(HIDDEN_ROW_Y[3]),
            status(HIDDEN_STATUS_Y, INTRO_W),
            connect,
            Item::button_at(
                "cancel",
                CANCEL_X,
                btn_y,
                BUTTON_W,
                &kit_tr!("cancel"),
                true,
            ),
        ];
        let mut d = KeyDialog {
            device: device.into(),
            ssid: Ssid::default(),
            ap: "/".into(),
            security: Security::Open,
            hidden: true,
            form: armed(items),
            shared: false,
            wep_kind: 0,
        };
        d.sync_button();
        d
    }

    pub fn client(&self) -> (i32, i32) {
        if self.hidden { HIDDEN_CLIENT } else { CLIENT }
    }

    /// The network to join: the one picked, or the name typed for a hidden one.
    pub fn ssid(&self) -> Ssid {
        if self.hidden {
            Ssid(self.field("ssid").as_bytes().to_vec())
        } else {
            self.ssid.clone()
        }
    }

    fn security(&self) -> Security {
        if self.hidden {
            let i = self.form.combo_selected("security").unwrap_or(0);
            HIDDEN_KINDS.get(i).copied().unwrap_or_default()
        } else {
            self.security
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        if too_early(&mut self.form, &ev, || tr!("key-retype")) {
            self.wipe();
            self.sync_button();
            return Outcome::Redraw;
        }
        match ev {
            form::Event::Changed("remember") => {
                if !self.remembered() {
                    self.wipe();
                }
                self.sync_button();
                Outcome::Redraw
            }
            form::Event::Changed(_) => {
                self.sync_button();
                Outcome::Redraw
            }
            form::Event::Pressed("connect") | form::Event::Default => {
                if !self.valid() {
                    Outcome::None
                } else {
                    match self.security() {
                        Security::Open | Security::Owe => Outcome::Connect(None),
                        Security::Enterprise => Outcome::Enterprise,
                        Security::Sae => {
                            Outcome::Connect(Some(Key::Sae(Psk::new(self.field("key")))))
                        }
                        Security::Psk => {
                            Outcome::Connect(Some(Key::Psk(Psk::new(self.field("key")))))
                        }
                        Security::Wep => {
                            Outcome::Connect(Some(Key::Wep(Psk::new(self.field("key")))))
                        }
                    }
                }
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    pub fn valid(&self) -> bool {
        if self.hidden && !(1..=SSID_MAX).contains(&self.field("ssid").len()) {
            return false;
        }
        let key = self.field("key");
        match self.security() {
            Security::Open | Security::Owe | Security::Enterprise => true,
            _ if !self.remembered() => true,
            security => key == self.field("confirm") && key_ok(key, security, self.wep_kind),
        }
    }

    /// Whether Remember this key is checked; off, the join saves the key NOT_SAVED and the
    /// secret agent asks for it at each connect, the first included.
    pub fn remembered(&self) -> bool {
        self.form.checked("remember") == Some(true)
    }

    pub fn sync_button(&mut self) {
        let valid = self.valid();
        let focused = self.form.focus() == self.form.index_of("connect");
        let security = self.security();
        let keyed = !matches!(
            security,
            Security::Open | Security::Owe | Security::Enterprise
        );
        let remembered = self.remembered();
        for id in ["key_l", "key", "confirm_l", "confirm"] {
            self.form.set_enabled(id, keyed && remembered);
        }
        self.form.set_enabled("remember", keyed && !self.shared);
        let word = if security == Security::Enterprise {
            tr!("key-next")
        } else {
            tr!("key-connect")
        };
        if let Some(Control::Button { enabled, label, .. }) =
            self.form.item_mut("connect").map(|i| &mut i.control)
        {
            *enabled = valid;
            *label = word;
        }
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid {
            self.form.focus_edge(false);
        }
    }

    pub fn wipe(&mut self) {
        for id in ["key", "confirm"] {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
    }

    fn field(&self, id: &str) -> &str {
        self.form.edit_text(id)
    }

    pub fn window_title() -> String {
        tr!("key-title")
    }
}

// Wipes both key fields however the dialog closes.
impl Drop for KeyDialog {
    fn drop(&mut self) {
        self.wipe();
    }
}

pub fn intro_lines(ssid: &str) -> Vec<String> {
    let mut out = reprisekit::text::wrap_chars(&tr!("key-intro", ssid = ssid), INTRO_COLS);
    out.push(String::new());
    out.push(tr!("key-type-key"));
    out
}

/// A form of `items` armed ([`Form::set_armed`]): a key typed for another window as the dialog
/// takes the keyboard would land in a field that hides it.
fn armed(items: Vec<Item>) -> Form {
    let mut form = Form::new(items);
    form.set_armed();
    form
}

/// Whether `ev` is the first submit after keys an armed form dropped ([`Form::take_retype`]); the
/// form's status line then says `why`, and the next change clears it.
fn too_early(form: &mut Form, ev: &form::Event, why: impl FnOnce() -> String) -> bool {
    if form.take_retype() {
        form.set_lines("status", &[why()]);
        return true;
    }
    if let form::Event::Changed(_) = ev {
        form.set_lines("status", &[]);
    }
    false
}

/// The status line at `y`, `w` wide, which says why the secrets were cleared.
fn status(y: i32, w: i32) -> Item {
    Item::lines("status", Rect::new(MARGIN, y, w, LINE_H), &[]).live()
}

fn field(id: &'static str, y: i32) -> Item {
    Item::new(
        id,
        Rect::new(FIELD_X, y, FIELD_W, FIELD_H),
        Control::Edit {
            edit: TextEdit::secret(),
            first: Cell::new(0),
            enabled: true,
        },
    )
}

/// Remember this key, checked, under the confirmation field at `confirm_y`.
fn remember(confirm_y: i32) -> Item {
    Item::check(
        "remember",
        FIELD_X,
        confirm_y + FIELD_H + REMEMBER_DY,
        &tr!("key-remember"),
    )
    .checked(true)
}

fn connect_button(enabled: bool) -> Item {
    Item::new(
        "connect",
        Rect::new(CONNECT_X, BTN_Y, BUTTON_W, BUTTON_H),
        Control::Button {
            label: tr!("key-connect"),
            enabled,
            default: true,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::Canvas;

    fn dialog() -> KeyDialog {
        KeyDialog::new("/dev/1", &"Neighbour".into(), "/ap/5", Security::Psk)
    }

    /// The dialog fits its text under every interface and text size.
    #[test]
    fn the_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            vec![("key".into(), dialog().form.clone())]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// Type `s` into the field called `id`, as the form's own key
    /// handling would.
    fn type_into(d: &mut KeyDialog, id: &str, s: &str) {
        d.form.focus_id(id);
        for ch in s.chars() {
            let ev = d.form.key(form::Key::Char(ch));
            d.event(ev);
        }
    }

    fn rect(d: &KeyDialog, id: &str) -> Rect {
        d.form.item(id).unwrap_or_else(|| panic!("no {id}")).rect
    }

    fn enabled(d: &KeyDialog, id: &str) -> bool {
        match d.form.item(id).unwrap().control {
            Control::Button { enabled, .. } => enabled,
            _ => panic!("{id} is no button"),
        }
    }

    #[test]
    fn key_dialog_validates() {
        let mut d = dialog();
        assert!(!d.valid(), "empty");
        assert!(!enabled(&d, "connect"));
        assert_eq!(d.event(form::Event::Pressed("connect")), Outcome::None);
        type_into(&mut d, "key", "12345678");
        assert!(!d.valid(), "the confirmation is still empty");
        type_into(&mut d, "confirm", "1234567");
        assert!(!d.valid(), "the two do not match");
        assert!(!enabled(&d, "connect"));
        type_into(&mut d, "confirm", "8");
        assert!(d.valid());
        assert!(enabled(&d, "connect"));
        assert_eq!(
            d.event(form::Event::Pressed("connect")),
            Outcome::Connect(Some(Key::Psk(Psk::new("12345678"))))
        );
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::Connect(Some(Key::Psk(Psk::new("12345678"))))
        );
        let mut short = dialog();
        type_into(&mut short, "key", "1234567");
        type_into(&mut short, "confirm", "1234567");
        assert!(!short.valid());
        let long = "x".repeat(64);
        let mut over = dialog();
        type_into(&mut over, "key", &long);
        type_into(&mut over, "confirm", &long);
        assert!(!over.valid());
        assert!(!enabled(&over, "connect"));
        let mut edge = dialog();
        let max = "x".repeat(63);
        type_into(&mut edge, "key", &max);
        type_into(&mut edge, "confirm", &max);
        assert!(edge.valid());
        let raw = "0123456789abcdef".repeat(4);
        let mut hex = dialog();
        type_into(&mut hex, "key", &raw);
        type_into(&mut hex, "confirm", &raw);
        assert!(hex.valid());
        assert!(enabled(&hex, "connect"));
        let mut upper = dialog();
        type_into(&mut upper, "key", &raw.to_uppercase());
        type_into(&mut upper, "confirm", &raw.to_uppercase());
        assert!(upper.valid());
    }

    #[test]
    fn remember_off_greys_and_empties_the_key_and_joins_without_one() {
        let mut d = dialog();
        assert!(d.remembered(), "Remember starts checked");
        type_into(&mut d, "key", "hunter22");
        d.form.set_check("remember", false);
        d.event(form::Event::Changed("remember"));
        assert!(!live(&d, "key") && !live(&d, "confirm"));
        assert_eq!(d.field("key"), "", "the typed key is wiped");
        assert!(enabled(&d, "connect"), "no key is needed now");
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::Connect(Some(Key::Psk(Psk::new(""))))
        );
        let mut open = KeyDialog::hidden("/dev/1");
        assert!(
            !matches!(
                open.form.item("remember").unwrap().control,
                Control::Check { enabled: true, .. }
            ),
            "an open network keeps no key"
        );
        pick_security(&mut open, 1);
        assert!(matches!(
            open.form.item("remember").unwrap().control,
            Control::Check { enabled: true, .. }
        ));
    }

    #[test]
    fn the_hidden_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            vec![("hidden".into(), KeyDialog::hidden("/dev/1").form.clone())]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    fn pick_security(d: &mut KeyDialog, i: usize) {
        d.form.set_combo("security", i);
        d.event(form::Event::Changed("security"));
    }

    #[test]
    fn a_hidden_network_takes_a_name_and_its_security() {
        let mut d = KeyDialog::hidden("/dev/1");
        assert_eq!(d.ap, "/");
        assert_eq!(d.client(), HIDDEN_CLIENT);
        assert!(!enabled(&d, "connect"), "no name yet");
        assert!(!live(&d, "key"), "an open network takes no key");
        type_into(&mut d, "ssid", "Attic");
        assert_eq!(d.ssid(), "Attic".into());
        assert_eq!(d.event(form::Event::Default), Outcome::Connect(None));
        pick_security(&mut d, 1);
        assert!(live(&d, "key") && live(&d, "confirm"));
        assert!(!enabled(&d, "connect"), "WPA-PSK waits for its key");
        type_into(&mut d, "key", "hunter22");
        type_into(&mut d, "confirm", "hunter22");
        assert_eq!(
            d.event(form::Event::Pressed("connect")),
            Outcome::Connect(Some(Key::Psk(Psk::new("hunter22"))))
        );
        pick_security(&mut d, 2);
        assert!(live(&d, "key"), "WPA3-SAE takes a key");
        assert_eq!(
            d.event(form::Event::Pressed("connect")),
            Outcome::Connect(Some(Key::Sae(Psk::new("hunter22"))))
        );
        pick_security(&mut d, 3);
        assert!(!live(&d, "key"));
        assert_eq!(label(&d, "connect"), "&Next >");
        assert_eq!(d.event(form::Event::Default), Outcome::Enterprise);
        let mut long = KeyDialog::hidden("/dev/1");
        type_into(&mut long, "ssid", &"x".repeat(33));
        assert!(!long.valid(), "33 bytes is one past an SSID");
    }

    fn live(d: &KeyDialog, id: &str) -> bool {
        matches!(
            d.form.item(id).unwrap().control,
            Control::Edit { enabled: true, .. }
        )
    }

    fn label(d: &KeyDialog, id: &str) -> String {
        match &d.form.item(id).unwrap().control {
            Control::Button { label, .. } => label.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_hidden_rows_stack_inside_the_client() {
        let d = KeyDialog::hidden("/dev/1");
        let r = |id: &str| rect(&d, id);
        let rows = [
            "intro", "ssid", "security", "key", "confirm", "remember", "connect",
        ];
        for w in rows.windows(2) {
            assert!(r(w[1]).y > r(w[0]).bottom(), "{} sits below {}", w[1], w[0]);
        }
        assert_eq!(r("cancel").bottom(), HIDDEN_CLIENT.1 - MARGIN);
        assert_eq!(r("connect").y, r("cancel").y);
    }

    #[test]
    fn a_passphrase_is_measured_in_bytes() {
        let wide = "é".repeat(32);
        let mut d = dialog();
        type_into(&mut d, "key", &wide);
        type_into(&mut d, "confirm", &wide);
        assert!(!d.valid(), "64 bytes is one past the limit");
        let short = "éééé";
        let mut d = dialog();
        type_into(&mut d, "key", short);
        type_into(&mut d, "confirm", short);
        assert!(d.valid(), "8 bytes is the minimum");
    }

    #[test]
    fn a_wep_network_takes_a_key_or_passphrase_of_its_profiles_type() {
        let wep =
            |kind| KeyDialog::new("/dev/1", &"Work".into(), "/ap/4", Security::Wep).wep_kind(kind);
        let mut d = wep(rules::WEP_KEY);
        type_into(&mut d, "key", "12345678");
        type_into(&mut d, "confirm", "12345678");
        assert!(!d.valid(), "eight characters are no WEP key");
        type_into(&mut d, "key", "90");
        type_into(&mut d, "confirm", "90");
        assert_eq!(
            d.event(form::Event::Pressed("connect")),
            Outcome::Connect(Some(Key::Wep(Psk::new("1234567890"))))
        );
        let mut d = wep(rules::WEP_PASSPHRASE);
        type_into(&mut d, "key", "12345678");
        type_into(&mut d, "confirm", "12345678");
        assert_eq!(
            d.event(form::Event::Pressed("connect")),
            Outcome::Connect(Some(Key::Wep(Psk::new("12345678")))),
            "a passphrase of any length up to 64"
        );
    }

    #[test]
    fn an_sae_password_takes_any_nonzero_length() {
        let mut d = KeyDialog::new("/dev/1", &"Lab".into(), "/ap/7", Security::Sae);
        assert!(!d.valid(), "an empty password is refused");
        type_into(&mut d, "key", "abc");
        type_into(&mut d, "confirm", "abc");
        assert!(d.valid());
        let long = "x".repeat(100);
        let mut d = KeyDialog::new("/dev/1", &"Lab".into(), "/ap/7", Security::Sae);
        type_into(&mut d, "key", &long);
        type_into(&mut d, "confirm", &long);
        assert!(d.valid());
    }

    #[test]
    fn a_paste_into_both_fields_enables_connect() {
        let mut d = dialog();
        for id in ["key", "confirm"] {
            d.form.focus_id(id);
            d.form.ask_paste();
            let ev = d.form.paste("correct horse\n".into());
            d.event(ev);
        }
        assert!(d.valid());
        assert_eq!(d.field("key"), "correct horse");
        assert!(enabled(&d, "connect"));
    }

    #[test]
    fn wipe_empties_both_key_fields_in_place() {
        let mut d = dialog();
        type_into(&mut d, "key", "hunter22");
        type_into(&mut d, "confirm", "hunter22");
        d.wipe();
        assert_eq!(d.field("key"), "");
        assert_eq!(d.field("confirm"), "");
    }

    #[test]
    fn cancel_and_redraw_pass_through() {
        let mut d = dialog();
        assert_eq!(d.event(form::Event::Pressed("cancel")), Outcome::Cancel);
        assert_eq!(d.event(form::Event::Cancel), Outcome::Cancel);
        assert_eq!(d.event(form::Event::Redraw), Outcome::Redraw);
        assert_eq!(d.event(form::Event::None), Outcome::None);
        assert_eq!(d.event(form::Event::Changed("key")), Outcome::Redraw);
        assert_eq!(d.ssid, "Neighbour".into());
        assert_eq!(d.ap, "/ap/5");
    }

    #[test]
    fn the_key_dialog_has_its_own_title_apart_from_the_network_list() {
        assert_eq!(KeyDialog::window_title(), "Wireless Network Key");
    }

    #[test]
    fn the_form_fits_the_client() {
        let d = dialog();
        for id in ["key", "confirm"] {
            assert!(matches!(
                &d.form.item(id).unwrap().control,
                Control::Edit { edit, .. } if edit.is_secret()
            ));
            let r = rect(&d, id);
            assert_eq!(r.right(), CLIENT.0 - MARGIN);
            assert!(r.x > rect(&d, "key_l").right());
        }
        assert!(rect(&d, "confirm").y > rect(&d, "key").bottom());
        assert!(
            rect(&d, "key").y > rect(&d, "intro").bottom(),
            "the fields clear the paragraphs"
        );
        assert!(rect(&d, "remember").y > rect(&d, "confirm").bottom());
        for id in ["connect", "cancel"] {
            let r = rect(&d, id);
            assert!(r.right() <= CLIENT.0 && r.bottom() <= CLIENT.1);
            assert!(r.y > rect(&d, "remember").bottom());
        }
        assert_eq!(rect(&d, "cancel").right(), CLIENT.0 - MARGIN);
        assert!(rect(&d, "connect").right() < rect(&d, "cancel").x);
        let intro = intro_lines("Neighbour");
        assert!(intro[0].starts_with("The network 'Neighbour' requires"));
        assert!(intro.iter().all(|l| l.chars().count() <= INTRO_COLS));
        assert_eq!(intro[intro.len() - 2], "");
        assert_eq!(
            intro[intro.len() - 1],
            "Type the key, and then click Connect."
        );
        assert_eq!(rect(&d, "intro").height, intro.len() as i32 * LINE_H);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_keydlg() {
        let theme = reprisekit::theme::Theme {
            access_keys: true,
            ..reprisekit::theme::Theme::default()
        };
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut d = dialog();
        type_into(&mut d, "key", "hunter22");
        type_into(&mut d, "confirm", "hunter22");
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(
            &mut c,
            &text,
            &theme.paint(),
            &d.form,
            false,
            theme.fonts.size_px,
        );
        reprisekit::raster::write_preview(&c, "wireless-key.png");
    }
}
