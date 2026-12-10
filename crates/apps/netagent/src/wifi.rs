//! The box that asks for a Wi-Fi network's key or password, an 802.1X password, private key
//! password or smart card PIN, a PPPoE, DSL or mobile broadband password, a SIM card's PIN, or a
//! MACsec key: the icon and the intro (with the WPS line while push-button pairing runs), a field
//! per secret (a TLS method's key file password beside its card's PIN), Show characters, Remember
//! (with a note when greyed, [`crate::remember`]), a status line for Caps Lock and the key's rule
//! or the note that keys came too early, Connect, greyed until NetworkManager would take every
//! field, and Cancel.

use std::cell::Cell;

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, CHECK, Control, Form, Item};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::{Limit, TextEdit};
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

use crate::need::{Secret, TlsSecret};
use crate::remember::{self, Row};

/// The box's and balloon's icon for a wired or a wireless connection.
pub fn icon_name(wired: bool) -> &'static str {
    if wired {
        "network-wired"
    } else {
        "network-wireless"
    }
}

/// A mobile broadband box's icon names, best first: themes name a modem's icon in several ways.
const MOBILE_ICONS: [&str; 4] = [
    "network-cellular-connected",
    "network-mobile-available",
    "modem",
    "network-wireless",
];

/// The box's icon names for `secret` of a wired or a wireless connection, best first.
pub fn icon_names(wired: bool, secret: Secret) -> &'static [&'static str] {
    match secret {
        Secret::MobilePassword | Secret::SimPin => &MOBILE_ICONS,
        _ if wired => &["network-wired"],
        _ => &["network-wireless"],
    }
}

pub const CLIENT_W: i32 = 380;
pub const MARGIN: i32 = 12;
pub const ICON: Rect = Rect::new(MARGIN, MARGIN, 32, 32);
pub const TEXT_X: i32 = 56;
/// The intro's column, which the host wraps it to.
pub const INTRO_W: i32 = CLIENT_W - TEXT_X - MARGIN;
/// The intro's cap top shares the icon's top (a 13 px label draws its caps 2 px into its rect).
pub const INTRO_Y: i32 = 10;
/// The key row's lowest top: clear of the icon.
pub const ROW_Y: i32 = ICON.y + ICON.height + 16;
pub const ROW_GAP: i32 = 12;
const LABEL_W: i32 = 84;
/// The label column for a private key's password, the longest label.
const KEY_LABEL_W: i32 = 132;
const FIELD_GAP: i32 = 4;
pub const FIELD_H: i32 = 20;
/// A 13 px label centred in its field.
const LABEL_DY: i32 = 4;
pub const CHECK_GAP: i32 = 7;
pub const CHECKS_GAP: i32 = 6;
pub const NOTE_GAP: i32 = 4;
pub const STATUS_GAP: i32 = 8;
/// The status line holds Caps Lock's notice and the key rule, or the note that the key was
/// cleared, which goes once the key is typed again.
pub const STATUS_LINES: i32 = 2;
pub const BUTTONS_GAP: i32 = 8;
pub const CANCEL_X: i32 = CLIENT_W - MARGIN - BUTTON_W;
pub const CONNECT_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// A box's button band for its buttons' row at `btn_y`, down to the client's foot.
pub fn band(btn_y: i32) -> Rect {
    let top = btn_y - form::BAND_ABOVE;
    Rect::new(0, top, CLIENT_W, btn_y + BUTTON_H + MARGIN - top)
}

/// The longest secret the field takes, in bytes: a WPA or WEP key is at most 64, a PIN 8 and a
/// password 1024.
fn key_max(secret: Secret) -> usize {
    match secret {
        Secret::Psk | Secret::Wep { .. } => 64,
        Secret::SimPin => 8,
        // Room past the key's length, so a longer paste shows the rule instead of being cut.
        Secret::MacsecCak => 2 * crate::need::CAK_LEN + 1,
        Secret::Sae
        | Secret::Leap
        | Secret::Password
        | Secret::KeyPassword
        | Secret::Phase2KeyPassword
        | Secret::CardPin { .. }
        | Secret::DslPassword
        | Secret::AdslPassword
        | Secret::MobilePassword => 1024,
    }
}

fn label_w(secret: Secret) -> i32 {
    match secret {
        Secret::KeyPassword | Secret::Phase2KeyPassword | Secret::CardPin { .. } => KEY_LABEL_W,
        _ => LABEL_W,
    }
}

pub fn title(network: &str) -> String {
    tr!("netagent-wifi-title", network = network)
}

/// The `$what` of the intro's and the Remember row's messages for `secret`.
pub fn what(secret: Secret) -> &'static str {
    match secret {
        Secret::Psk | Secret::Sae | Secret::Wep { .. } | Secret::MacsecCak => "key",
        Secret::SimPin | Secret::CardPin { .. } => "pin",
        _ => remember::PASSWORD,
    }
}

/// The intro for `network`'s `secret`, naming the account it logs on as (or a MACsec key's name)
/// when `identity` isn't empty; `again` when the last one was refused.
pub fn intro(network: &str, identity: &str, secret: Secret, again: bool) -> String {
    let intro = paragraph(network, identity, secret, again);
    match secret {
        Secret::MacsecCak if !identity.is_empty() => {
            format!("{intro}\n{}", tr!("netagent-macsec-ckn", ckn = identity))
        }
        _ => intro,
    }
}

fn paragraph(network: &str, identity: &str, secret: Secret, again: bool) -> String {
    match (again, secret) {
        (true, _) => tr!(
            "netagent-wifi-again",
            network = network,
            secret = what(secret)
        ),
        (false, Secret::Psk | Secret::Sae) => tr!("netagent-wifi-intro", network = network),
        (false, Secret::Wep { .. }) => tr!("netagent-wep-intro", network = network),
        (false, Secret::Leap | Secret::Password) if identity.is_empty() => {
            tr!("netagent-eap-intro", network = network)
        }
        (false, Secret::Leap | Secret::Password) => {
            tr!(
                "netagent-eap-intro-as",
                network = network,
                identity = identity
            )
        }
        (false, Secret::KeyPassword | Secret::Phase2KeyPassword) => {
            tr!("netagent-key-password-intro", network = network)
        }
        (false, Secret::CardPin { .. }) => tr!("netagent-card-intro", network = network),
        (false, Secret::DslPassword) => tr!("netagent-dsl-intro", network = network),
        (false, Secret::AdslPassword) => tr!("netagent-adsl-intro", network = network),
        (false, Secret::MobilePassword) => tr!("netagent-mobile-intro", network = network),
        (false, Secret::SimPin) => tr!("netagent-pin-intro", network = network),
        (false, Secret::MacsecCak) => tr!("netagent-macsec-intro", network = network),
    }
}

/// The note under a MACsec box's Remember row: a wrong key still connects.
pub fn macsec_note() -> String {
    tr!("netagent-macsec-note")
}

/// The intro's last paragraph while WPS push-button pairing runs.
pub fn wps() -> String {
    tr!("netagent-wps")
}

fn label(secret: Secret) -> String {
    match secret {
        Secret::Psk | Secret::Sae => tr!("netagent-key"),
        Secret::Wep { .. } => tr!("netagent-wep-key"),
        Secret::Leap
        | Secret::Password
        | Secret::DslPassword
        | Secret::AdslPassword
        | Secret::MobilePassword => {
            tr!("netagent-password")
        }
        Secret::KeyPassword | Secret::Phase2KeyPassword => tr!("netagent-key-password"),
        Secret::CardPin { .. } => tr!("netagent-card-pin"),
        Secret::SimPin => tr!("netagent-pin"),
        Secret::MacsecCak => tr!("netagent-cak"),
    }
}

pub enum Outcome {
    None,
    Redraw,
    /// The typed value for each asked key, in order, and whether Remember is checked.
    Connect(Vec<Zeroizing<String>>, bool),
    Cancel,
}

// `Zeroizing` forwards `Debug` to its contents; this prints everything but the key.
impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Outcome::None => "None",
            Outcome::Redraw => "Redraw",
            Outcome::Connect(..) => "Connect(<redacted>)",
            Outcome::Cancel => "Cancel",
        })
    }
}

/// A field of the box: the secret whose rule it takes, its label, and how many of the asked keys,
/// in order, its value answers.
pub struct Field {
    pub secret: Secret,
    pub label: String,
    pub keys: usize,
}

/// The field for one `secret`.
pub fn field(secret: Secret) -> Field {
    Field {
        secret,
        label: label(secret),
        keys: 1,
    }
}

/// The most characters of a card's name a PIN row's label shows.
const CARD_MAX: usize = 16;

/// The fields of a TLS method's box ([`crate::need::Asked::Tls`]): a key file's password, then one
/// PIN per card, which answers each of its objects. With several cards each PIN names its card.
pub fn tls_fields(secrets: &[TlsSecret]) -> Vec<Field> {
    let mut fields: Vec<(Secret, Option<&str>, usize)> = Vec::new();
    for (secret, card) in secrets {
        match fields.last_mut() {
            Some((_, last, n)) if card.is_some() && *last == card.as_deref() => *n += 1,
            _ => fields.push((*secret, card.as_deref(), 1)),
        }
    }
    let cards = fields.iter().filter(|(_, c, _)| c.is_some()).count();
    (fields.into_iter())
        .map(|(secret, card, keys)| {
            let label = match card {
                Some(name) if cards > 1 && !name.is_empty() => {
                    tr!(
                        "netagent-card-pin-named",
                        card = crate::shown(name, CARD_MAX, false)
                    )
                }
                _ => label(secret),
            };
            Field {
                secret,
                label,
                keys,
            }
        })
        .collect()
}

/// The intro of a TLS method's box asking `secrets`; `again` when the last were refused.
pub fn tls_intro(network: &str, secrets: &[TlsSecret], again: bool) -> String {
    let key_file = secrets.iter().any(|(_, card)| card.is_none());
    match (again, key_file) {
        (false, false) => tr!("netagent-card-intro", network = network),
        (false, true) => tr!("netagent-tls-intro", network = network),
        (true, false) => tr!("netagent-wifi-again", network = network, secret = "pin"),
        (true, true) => tr!("netagent-tls-again", network = network),
    }
}

/// The ids of each field and its label, in order.
const FIELD_IDS: [(&str, &str); 4] = [
    ("key", "key_l"),
    ("key1", "key1_l"),
    ("key2", "key2_l"),
    ("key3", "key3_l"),
];
/// The gap between one field and the next.
const FIELDS_GAP: i32 = 6;

pub struct WifiBox {
    pub form: Form,
    pub size: (i32, i32),
    pub title: String,
    fields: Vec<Field>,
    caps_lock: bool,
    /// The status says the key was cleared ([`WifiBox::retyped`]) until a field changes.
    retyped: bool,
}

impl WifiBox {
    /// The box asking one `secret`, as [`WifiBox::with_fields`].
    pub fn new(
        title: String,
        intro: &[String],
        icon: Option<Canvas>,
        secret: Secret,
        remember: Row,
        note: &[String],
    ) -> WifiBox {
        WifiBox::with_fields(title, intro, icon, vec![field(secret)], remember, note)
    }

    /// `intro` is [`intro`], and [`wps`] after it, and `note` the greyed row's
    /// [`crate::remember::note`], each already wrapped to [`INTRO_W`]; `fields` holds 1 to 4.
    pub fn with_fields(
        title: String,
        intro: &[String],
        icon: Option<Canvas>,
        mut fields: Vec<Field>,
        remember: Row,
        note: &[String],
    ) -> WifiBox {
        fields.truncate(FIELD_IDS.len());
        let refs: Vec<&str> = intro.iter().map(|s| s.as_str()).collect();
        let note: Vec<&str> = note.iter().map(|s| s.as_str()).collect();
        let intro_h = LINE_H * refs.len() as i32;
        let row_y = ROW_Y.max(INTRO_Y + intro_h + ROW_GAP);
        let rows = fields.len().max(1) as i32;
        let last_y = row_y + (rows - 1) * (FIELD_H + FIELDS_GAP);
        let check_y = last_y + FIELD_H + CHECK_GAP;
        let remember_y = check_y + CHECK + CHECKS_GAP;
        let note_y = remember_y + CHECK + NOTE_GAP;
        let note_h = LINE_H * note.len() as i32;
        let status_y = match note_h {
            0 => remember_y + CHECK,
            h => note_y + h,
        } + STATUS_GAP;
        let btn_y = status_y + STATUS_LINES * LINE_H + BUTTONS_GAP;
        let label_w = (fields.iter().map(|f| label_w(f.secret)).max()).unwrap_or(LABEL_W);
        let field_x = TEXT_X + label_w + FIELD_GAP;
        let mut items = vec![
            Item::picture("icon", ICON, icon),
            Item::lines("intro", Rect::new(TEXT_X, INTRO_Y, INTRO_W, intro_h), &refs),
        ];
        for (i, (f, (id, label_id))) in fields.iter().zip(FIELD_IDS).enumerate() {
            let y = row_y + i as i32 * (FIELD_H + FIELDS_GAP);
            let mut edit = TextEdit::secret();
            edit.set_limit(Limit::Bytes(key_max(f.secret)));
            items.push(Item::label(
                label_id,
                Rect::new(TEXT_X, y + LABEL_DY, label_w, LINE_H),
                &f.label,
            ));
            items.push(Item::new(
                id,
                Rect::new(field_x, y, CLIENT_W - MARGIN - field_x, FIELD_H),
                Control::Edit {
                    edit,
                    first: Cell::new(0),
                    enabled: true,
                },
            ));
        }
        let what = fields
            .first()
            .map_or(remember::PASSWORD, |f| what(f.secret));
        items.extend([
            Item::check("show", field_x, check_y, &tr!("netagent-show")),
            Item::check(
                "remember",
                field_x,
                remember_y,
                &tr!("netagent-remember", what = what),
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
        form.focus_id("key");
        form.band = Some(band(btn_y));
        WifiBox {
            form,
            size: (CLIENT_W, btn_y + BUTTON_H + MARGIN),
            title,
            fields,
            caps_lock: false,
            retyped: false,
        }
    }

    fn ids(&self) -> impl Iterator<Item = &'static str> + use<> {
        FIELD_IDS
            .into_iter()
            .take(self.fields.len())
            .map(|(id, _)| id)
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
                let mut values = Vec::new();
                for (f, id) in self.fields.iter().zip(self.ids()) {
                    let value = Zeroizing::new(self.form.edit_text(id).to_owned());
                    values.extend(std::iter::repeat_n(value, f.keys));
                }
                self.wipe();
                Outcome::Connect(values, self.form.checked("remember") == Some(true))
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

    /// Enter came after keys the box dropped ([`Form::take_retype`]): the key is cleared.
    pub fn retyped(&mut self) {
        self.retyped = true;
        self.wipe();
    }

    #[cfg(test)]
    fn key(&self) -> &str {
        self.form.edit_text("key")
    }

    fn valid(&self) -> bool {
        (self.fields.iter().zip(self.ids())).all(|(f, id)| f.secret.valid(self.form.edit_text(id)))
    }

    /// Connect and the status line, after a field or Caps Lock changed.
    fn sync(&mut self) {
        let valid = self.valid();
        let focused = self.form.focus() == self.form.index_of("connect");
        self.form.set_enabled("connect", valid);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid {
            self.form.focus_id("key");
        }
        let wrong = (self.fields.iter().zip(self.ids())).find(|(f, id)| {
            let text = self.form.edit_text(id);
            !text.is_empty() && !f.secret.valid(text)
        });
        let rule = match wrong.map(|(f, _)| f.secret) {
            Some(Secret::Psk) => Some(tr!("netagent-psk-rule")),
            Some(Secret::SimPin) => Some(tr!("netagent-pin-rule")),
            Some(Secret::MacsecCak) => Some(tr!("netagent-cak-rule")),
            _ => None,
        };
        let typed =
            (self.fields.iter()).any(|f| !matches!(f.secret, Secret::SimPin | Secret::MacsecCak));
        let caps = self.caps_lock && typed;
        let what = match &self.fields[..] {
            [field] => what(field.secret),
            _ => "typed",
        };
        let retyped = (self.retyped).then(|| tr!("netagent-retype", what = what));
        let lines: Vec<String> = [caps.then(|| tr!("netagent-caps")), retyped, rule]
            .into_iter()
            .flatten()
            .collect();
        self.form.set_lines("status", &lines);
    }

    /// Wipes every field in place.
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

impl Drop for WifiBox {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remember::{Greyed, note};
    use reprisekit::interface::Interface;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;

    /// Characters that fit [`INTRO_W`] in the test font, for wrapping without a renderer.
    const INTRO_COLS: usize = 52;

    const WEP: Secret = Secret::Wep {
        index: 0,
        kind: crate::need::WepKind::Key,
    };

    const REMEMBERED: Row = Row {
        checked: true,
        greyed: None,
    };

    fn wifi_box(network: &str, again: bool, secret: Secret) -> WifiBox {
        remembering(network, again, secret, REMEMBERED)
    }

    fn remembering(network: &str, again: bool, secret: Secret, row: Row) -> WifiBox {
        let lines = reprisekit::text::wrap_chars(&intro(network, "", secret, again), INTRO_COLS);
        let note = row
            .greyed
            .map(|g| reprisekit::text::wrap_chars(&note(g, what(secret)), INTRO_COLS));
        WifiBox::new(
            title(network),
            &lines,
            None,
            secret,
            row,
            &note.unwrap_or_default(),
        )
    }

    fn status(b: &WifiBox) -> Vec<String> {
        match b.form.item("status").map(|i| &i.control) {
            Some(Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        }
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
        let psk = intro("Home", "", Secret::Psk, false);
        assert!(psk.starts_with("The network 'Home' needs a network key"));
        assert_eq!(
            intro("Home", "", Secret::Psk, true),
            "The key for 'Home' was not accepted. Type it again."
        );
        assert_eq!(
            intro("Home", "", WEP, false),
            "The network 'Home' needs a WEP key."
        );
        assert_eq!(
            intro("Home", "", Secret::Leap, true),
            "The password for 'Home' was not accepted. Type it again."
        );
    }

    #[test]
    fn each_secret_has_its_own_label_and_rule() {
        let label_of = |b: &WifiBox| match &b.form.item("key_l").unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => panic!("a label"),
        };
        let mut b = wifi_box("Lab", false, WEP);
        assert_eq!(label_of(&b), "&WEP key:");
        type_into(&mut b, "abcd");
        assert!(!connect_enabled(&b));
        type_into(&mut b, "e");
        assert!(connect_enabled(&b), "five characters are a WEP key");
        let Outcome::Connect(keys, true) = b.event(form::Event::Default) else {
            panic!("Enter connects, remembering");
        };
        assert_eq!(keys[0].as_str(), "abcde");
        for (secret, label) in [
            (Secret::Leap, "&Password:"),
            (Secret::Password, "&Password:"),
            (Secret::KeyPassword, "Private key pass&word:"),
            (Secret::Phase2KeyPassword, "Private key pass&word:"),
        ] {
            let mut b = wifi_box("Lab", false, secret);
            assert_eq!(label_of(&b), label, "{secret:?}");
            assert!(rect(&b, "key_l").right() < rect(&b, "key").x, "{secret:?}");
            assert_eq!(rect(&b, "show").x, rect(&b, "key").x, "{secret:?}");
            type_into(&mut b, "x");
            assert!(connect_enabled(&b), "{secret:?} takes any password");
            assert!(status(&b).is_empty(), "no key rule for a password");
        }
    }

    #[test]
    fn an_eap_box_asks_for_the_password_it_needs() {
        assert_eq!(
            intro("Office", "", Secret::Password, false),
            "'Office' needs your password to log on."
        );
        assert_eq!(
            intro("Office", "alice", Secret::Password, false),
            "'Office' needs the password for 'alice' to log on."
        );
        assert_eq!(
            intro("Office", "alice", Secret::Leap, false),
            "'Office' needs the password for 'alice' to log on."
        );
        assert_eq!(
            intro("Office", "", Secret::Phase2KeyPassword, false),
            "'Office' needs the password of your private key to log on."
        );
        assert_eq!(
            intro("Office", "", Secret::KeyPassword, true),
            "The password for 'Office' was not accepted. Type it again."
        );
        let mut b = wifi_box("Office", false, Secret::Password);
        type_into(&mut b, &"p".repeat(1100));
        assert_eq!(
            b.form.edit_text("key").len(),
            1024,
            "a password stops at 1024 bytes"
        );
    }

    #[test]
    fn a_dial_up_box_asks_for_its_password_or_the_sim_pin() {
        assert_eq!(
            intro("Dial", "", Secret::DslPassword, false),
            "The PPPoE connection 'Dial' needs your password."
        );
        assert_eq!(
            intro("Dial", "", Secret::AdslPassword, false),
            "The DSL connection 'Dial' needs your password."
        );
        assert_eq!(
            intro("Dial", "", Secret::MobilePassword, false),
            "The mobile broadband connection 'Dial' needs your password."
        );
        assert_eq!(
            intro("Dial", "", Secret::SimPin, false),
            "The SIM card for 'Dial' is locked. Type its PIN to unlock it."
        );
        assert_eq!(
            intro("Dial", "", Secret::SimPin, true),
            "The PIN for 'Dial' was not accepted. Type it again."
        );
        let b = wifi_box("Dial", false, Secret::SimPin);
        assert!(matches!(
            &b.form.item("key_l").unwrap().control,
            Control::Label { text, .. } if text == "&PIN:"
        ));
        assert!(matches!(
            &b.form.item("remember").unwrap().control,
            Control::Check { label, .. } if label == "&Remember this PIN"
        ));
        assert_eq!(icon_names(true, Secret::DslPassword), ["network-wired"]);
        assert_eq!(
            icon_names(false, Secret::SimPin)[0],
            "network-cellular-connected"
        );
        assert_eq!(icon_names(false, Secret::MobilePassword), MOBILE_ICONS);
    }

    #[test]
    fn a_sim_pin_takes_four_to_eight_digits_and_says_so() {
        let mut b = wifi_box("Dial", false, Secret::SimPin);
        type_into(&mut b, "123");
        assert!(!connect_enabled(&b));
        assert_eq!(status(&b), ["A PIN is 4 to 8 digits."]);
        b.set_caps_lock(true);
        assert_eq!(status(&b), ["A PIN is 4 to 8 digits."], "no Caps Lock line");
        type_into(&mut b, "4");
        assert!(connect_enabled(&b), "four digits");
        assert!(status(&b).is_empty());
        type_into(&mut b, "x");
        assert!(!connect_enabled(&b), "a letter is no digit");
        let mut b = wifi_box("Dial", false, Secret::SimPin);
        type_into(&mut b, "1234567890");
        assert_eq!(b.form.edit_text("key"), "12345678", "the field stops at 8");
        let Outcome::Connect(pins, _) = b.event(form::Event::Default) else {
            panic!("Enter connects");
        };
        assert_eq!(pins[0].as_str(), "12345678");
    }

    #[test]
    fn show_characters_unmasks_the_field_and_it_stays_secret() {
        let mut b = wifi_box("Home", false, Secret::Psk);
        type_into(&mut b, "hunter22");
        let edit = |b: &WifiBox| match &b.form.item("key").unwrap().control {
            Control::Edit { edit, .. } => edit.clone(),
            _ => panic!("an edit"),
        };
        assert!(edit(&b).is_masked());
        b.form.focus_id("show");
        let ev = b.form.key(form::Key::Space);
        assert!(matches!(b.event(ev), Outcome::Redraw));
        assert!(
            edit(&b).is_secret() && !edit(&b).is_masked(),
            "shown, still secret"
        );
        let ev = b.form.key(form::Key::Space);
        b.event(ev);
        assert!(edit(&b).is_masked(), "unchecked, bullets again");
    }

    #[test]
    fn the_status_line_says_caps_lock_and_the_wpa_key_rule() {
        let mut b = wifi_box("Home", false, Secret::Psk);
        assert!(status(&b).is_empty());
        type_into(&mut b, "short");
        let rule = "A WPA key is 8 to 63 characters, or 64 hexadecimal digits.";
        assert_eq!(status(&b), [rule]);
        b.set_caps_lock(true);
        assert_eq!(status(&b), ["Caps Lock is on.", rule]);
        type_into(&mut b, "er!!");
        assert_eq!(
            status(&b),
            ["Caps Lock is on."],
            "a valid key needs no rule"
        );
        b.set_caps_lock(false);
        assert!(status(&b).is_empty());
        let mut b = wifi_box("Home", false, Secret::Sae);
        type_into(&mut b, "x");
        assert!(status(&b).is_empty(), "an SAE password has no rule");
    }

    #[test]
    fn the_rows_stack_inside_the_client() {
        let shared = Row {
            checked: true,
            greyed: Some(Greyed::Shared),
        };
        let b = remembering(
            "A network with a rather long name indeed",
            false,
            Secret::Psk,
            shared,
        );
        let (w, h) = b.size;
        let intro = rect(&b, "intro");
        let key = rect(&b, "key");
        assert!(key.y >= intro.bottom() + ROW_GAP);
        assert!(key.y >= ICON.bottom(), "the field clears the icon");
        assert!(rect(&b, "key_l").right() < key.x);
        assert_eq!(key.right(), w - MARGIN);
        let show = rect(&b, "show");
        assert!(
            show.y > key.bottom() && show.x == key.x,
            "Show sits under the field"
        );
        let remember = rect(&b, "remember");
        assert!(remember.y > show.bottom() && remember.x == key.x);
        let note = rect(&b, "note");
        assert!(note.y > remember.bottom() && note.height > 0);
        let status = rect(&b, "status");
        assert!(status.y > note.bottom());
        for id in ["connect", "cancel"] {
            let r = rect(&b, id);
            assert!(r.y > status.bottom());
            assert_eq!(r.bottom(), h - MARGIN, "{id}");
        }
        assert_eq!(rect(&b, "cancel").right(), w - MARGIN);
        assert!(rect(&b, "connect").right() < rect(&b, "cancel").x);
        assert!(intro.right() <= w - MARGIN);
    }

    #[test]
    fn remember_goes_out_with_the_key_and_a_greyed_one_stays_put() {
        let mut b = wifi_box("Home", false, Secret::Psk);
        type_into(&mut b, "hunter22");
        b.form.focus_id("remember");
        let ev = b.form.key(form::Key::Space);
        b.event(ev);
        assert!(matches!(
            b.event(form::Event::Default),
            Outcome::Connect(_, false)
        ));

        let shared = Row {
            checked: true,
            greyed: Some(Greyed::Shared),
        };
        let mut b = remembering("Home", false, Secret::Psk, shared);
        assert!(matches!(
            &b.form.item("remember").unwrap().control,
            Control::Check {
                checked: true,
                enabled: false,
                ..
            }
        ));
        assert!(
            matches!(&b.form.item("note").unwrap().control, Control::Lines(l) if !l.is_empty()),
            "a greyed row says why"
        );
        type_into(&mut b, "hunter22");
        b.form.focus_id("show");
        let ev = b.form.key(form::Key::Tab { back: false });
        b.event(ev);
        assert_ne!(b.form.focus(), b.form.index_of("remember"), "no tab stop");
        assert!(matches!(
            b.event(form::Event::Default),
            Outcome::Connect(_, true)
        ));
    }

    #[test]
    fn a_network_keys_remember_row_and_its_note_say_key() {
        let no_keyring = Row {
            checked: false,
            greyed: Some(Greyed::NoKeyring),
        };
        let texts = |b: &WifiBox| {
            let Control::Check { label, .. } = &b.form.item("remember").unwrap().control else {
                panic!("a check box");
            };
            let Control::Lines(note) = &b.form.item("note").unwrap().control else {
                panic!("a note");
            };
            (label.clone(), note.join(" "))
        };
        for secret in [Secret::Psk, Secret::Sae, WEP] {
            let (label, note) = texts(&remembering("Home", false, secret, no_keyring));
            assert_eq!(label, "&Remember this key", "{secret:?}");
            assert_eq!(
                note, "No keyring is running, so this key can't be remembered.",
                "{secret:?}"
            );
        }
        let (label, _) = texts(&remembering("Home", false, Secret::Password, no_keyring));
        assert_eq!(label, "&Remember this password");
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
        let Outcome::Connect(keys, _) = b.event(form::Event::Default) else {
            panic!("Enter connects");
        };
        assert_eq!(keys[0].as_str(), "shorter!!");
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
            let px = theme.fonts.size_px;
            let w = theme.paint().text.len(INTRO_W);
            let mut out = Vec::new();
            let greyed = [Greyed::Shared, Greyed::NoKeyring];
            let secrets = [
                Secret::Psk,
                WEP,
                Secret::Leap,
                Secret::KeyPassword,
                Secret::DslPassword,
                Secret::MobilePassword,
                Secret::SimPin,
            ];
            for (secret, why) in secrets.into_iter().zip(greyed.into_iter().cycle()) {
                for again in [false, true] {
                    let wrap = |s: &str| {
                        reprisekit::text::wrap(text, s, w, px)
                            .into_iter()
                            .map(String::from)
                            .collect::<Vec<_>>()
                    };
                    let mut lines = wrap(&intro("Home", "", secret, again));
                    lines.extend(wrap(&wps()));
                    let row = Row {
                        checked: false,
                        greyed: Some(why),
                    };
                    let note = wrap(&note(why, what(secret)));
                    let mut b = WifiBox::new(title("Home"), &lines, None, secret, row, &note);
                    type_into(&mut b, "short");
                    b.set_caps_lock(true);
                    out.push((format!("{secret:?} again {again}"), b.form.clone()));
                }
            }
            out
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// One state of the box: its secret, whether the last was refused, WPS, what is typed, Show,
    /// Caps Lock and the Remember row.
    struct State {
        name: &'static str,
        secret: Secret,
        identity: &'static str,
        /// A TLS box's secrets and cards; empty for a box of `secret` alone.
        tls: &'static [(Secret, Option<&'static str>)],
        again: bool,
        wps: bool,
        typed: &'static str,
        show: bool,
        caps: bool,
        remember: Row,
    }

    const EMPTY: State = State {
        name: "empty",
        secret: Secret::Psk,
        identity: "",
        tls: &[],
        again: false,
        wps: false,
        typed: "",
        show: false,
        caps: false,
        remember: REMEMBERED,
    };

    /// The Wi-Fi box empty, typed into, shown, after a refused key, with WPS, Caps Lock and a
    /// short key, asking a WEP key and a LEAP password, and with Remember unchecked, greyed on a
    /// shared profile and greyed without a keyring.
    fn wifi_states() -> Vec<State> {
        vec![
            EMPTY,
            State {
                name: "typed",
                typed: "hunter22",
                ..EMPTY
            },
            State {
                name: "shown",
                typed: "hunter22",
                show: true,
                ..EMPTY
            },
            State {
                name: "refused",
                again: true,
                ..EMPTY
            },
            State {
                name: "wps",
                wps: true,
                ..EMPTY
            },
            State {
                name: "caps",
                typed: "short",
                caps: true,
                ..EMPTY
            },
            State {
                name: "wep",
                secret: WEP,
                ..EMPTY
            },
            State {
                name: "leap",
                secret: Secret::Leap,
                ..EMPTY
            },
            State {
                name: "forget",
                remember: Row {
                    checked: false,
                    greyed: None,
                },
                ..EMPTY
            },
            State {
                name: "shared",
                remember: Row {
                    checked: true,
                    greyed: Some(Greyed::Shared),
                },
                ..EMPTY
            },
            State {
                name: "no keyring",
                remember: Row {
                    checked: false,
                    greyed: Some(Greyed::NoKeyring),
                },
                ..EMPTY
            },
        ]
    }

    const CARD_CERT: Secret = Secret::CardPin {
        object: crate::need::CardObject::ClientCert,
        phase2: false,
    };
    const CARD_CA: Secret = Secret::CardPin {
        object: crate::need::CardObject::CaCert,
        phase2: false,
    };

    /// The 802.1X box asking a password, typed into, after a refused one, and asking a private
    /// key's password, a phase 2 key's, a key password with Remember greyed on a shared
    /// profile, a smart card's PIN empty, typed under Caps Lock and after a refused one, a key
    /// file's password beside a card's PIN, and the PINs of two cards after a refusal.
    fn eap_states() -> Vec<State> {
        let password = State {
            name: "password",
            secret: Secret::Password,
            ..EMPTY
        };
        let card = State {
            name: "card",
            secret: Secret::CardPin {
                object: crate::need::CardObject::Key,
                phase2: false,
            },
            ..EMPTY
        };
        vec![
            State {
                name: "typed",
                typed: "hunter22",
                ..password
            },
            State {
                name: "refused",
                again: true,
                ..password
            },
            State {
                name: "key",
                secret: Secret::KeyPassword,
                ..EMPTY
            },
            State {
                name: "phase2 key",
                secret: Secret::Phase2KeyPassword,
                typed: "hunter22",
                ..EMPTY
            },
            State {
                name: "key shared",
                secret: Secret::KeyPassword,
                remember: Row {
                    checked: false,
                    greyed: Some(Greyed::Shared),
                },
                ..EMPTY
            },
            State {
                name: "card typed",
                typed: "1234",
                caps: true,
                ..card
            },
            State {
                name: "card refused",
                again: true,
                ..card
            },
            State {
                name: "key and card",
                secret: Secret::KeyPassword,
                tls: &[(Secret::KeyPassword, None), (CARD_CERT, Some("Card A"))],
                typed: "pw",
                ..EMPTY
            },
            State {
                name: "two cards refused",
                secret: CARD_CERT,
                tls: &[(CARD_CERT, Some("Card A")), (CARD_CA, Some("System Trust"))],
                again: true,
                ..EMPTY
            },
            card,
            password,
        ]
    }

    /// The PPPoE box empty and after a refused password, the mobile broadband box typed into, and
    /// the SIM PIN box empty, short of digits under Caps Lock, after a refused PIN, and with
    /// Remember greyed on a shared profile and without a keyring.
    fn ppp_states() -> Vec<State> {
        let dsl = State {
            name: "dsl",
            secret: Secret::DslPassword,
            ..EMPTY
        };
        let pin = State {
            name: "pin",
            secret: Secret::SimPin,
            ..EMPTY
        };
        vec![
            State {
                name: "dsl refused",
                again: true,
                ..dsl
            },
            State {
                name: "mobile typed",
                secret: Secret::MobilePassword,
                typed: "hunter22",
                ..EMPTY
            },
            State {
                name: "pin short",
                typed: "12",
                caps: true,
                ..pin
            },
            State {
                name: "pin refused",
                again: true,
                ..pin
            },
            State {
                name: "pin shared",
                remember: Row {
                    checked: false,
                    greyed: Some(Greyed::Shared),
                },
                ..pin
            },
            State {
                name: "pin no keyring",
                remember: Row {
                    checked: false,
                    greyed: Some(Greyed::NoKeyring),
                },
                ..pin
            },
            dsl,
            pin,
        ]
    }

    /// The MACsec box naming its key, short of digits under Caps Lock, after a refused key, and
    /// for a profile with no key name.
    fn macsec_states() -> Vec<State> {
        let macsec = State {
            name: "macsec",
            secret: Secret::MacsecCak,
            identity: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            ..EMPTY
        };
        vec![
            State {
                name: "macsec short",
                typed: "0123abcd",
                caps: true,
                ..macsec
            },
            State {
                name: "macsec refused",
                again: true,
                ..macsec
            },
            State {
                name: "macsec unnamed",
                identity: "",
                ..macsec
            },
            macsec,
        ]
    }

    /// Each of `states` in Classic, Blue and Glass at scale 1 and 2.
    fn drawn(states: Vec<State>) -> Vec<(String, Canvas)> {
        let mut out = Vec::new();
        for st in states {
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
                let tls: Vec<TlsSecret> = (st.tls.iter())
                    .map(|(s, card)| (*s, card.map(str::to_owned)))
                    .collect();
                let mut lines = match tls.is_empty() {
                    true => wrap(&intro("Home", st.identity, st.secret, st.again)),
                    false => wrap(&tls_intro("Home", &tls, st.again)),
                };
                if st.wps {
                    lines.extend(wrap(&wps()));
                }
                let mut note = st
                    .remember
                    .greyed
                    .map(|g| wrap(&note(g, what(st.secret))))
                    .unwrap_or_default();
                if st.secret == Secret::MacsecCak {
                    note.extend(wrap(&macsec_note()));
                }
                let fields = match tls.is_empty() {
                    true => vec![field(st.secret)],
                    false => tls_fields(&tls),
                };
                let mut b =
                    WifiBox::with_fields(title("Home"), &lines, None, fields, st.remember, &note);
                type_into(&mut b, st.typed);
                if st.show {
                    b.form.focus_id("show");
                    let ev = b.form.key(form::Key::Space);
                    b.event(ev);
                    b.form.focus_id("key");
                }
                b.set_caps_lock(st.caps);
                for s in [1, 2] {
                    let (w, h) = b.size;
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    form::draw(&mut c, &text, &theme.paint(), &b.form, true, px);
                    out.push((format!("{} {look} {s}", st.name), c));
                }
            }
        }
        out
    }

    fn pin(states: Vec<State>, file: &str) {
        reprisekit::pins::fonts();
        let got: Vec<(String, u64)> = (drawn(states).iter())
            .map(|(k, c)| (k.clone(), reprisekit::pins::fnv(c)))
            .collect();
        let file = reprisekit::crate_dir!().join("tests/pins").join(file);
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn the_box_pins_its_pixels_in_every_look() {
        pin(wifi_states(), "wifi.txt");
    }

    #[test]
    fn the_eap_box_pins_its_pixels_in_every_look() {
        pin(eap_states(), "eap.txt");
    }

    #[test]
    fn the_dial_up_box_pins_its_pixels_in_every_look() {
        pin(ppp_states(), "ppp.txt");
    }

    #[test]
    fn the_macsec_box_pins_its_pixels_in_every_look() {
        pin(macsec_states(), "macsec.txt");
    }

    #[test]
    fn the_macsec_box_takes_32_hex_digits_and_names_its_key() {
        let text = intro("Wired", "ab12", Secret::MacsecCak, false);
        assert!(text.ends_with("\nKey name (CKN): ab12"), "{text}");
        let mut b = wifi_box("Wired", false, Secret::MacsecCak);
        type_into(&mut b, &"0".repeat(31));
        assert!(!connect_enabled(&b));
        type_into(&mut b, "f");
        assert!(connect_enabled(&b));
        type_into(&mut b, &"0".repeat(32));
        assert!(!connect_enabled(&b), "a 64-digit paste isn't cut to a key");
        assert_eq!(b.key().len(), 64);
    }
}
