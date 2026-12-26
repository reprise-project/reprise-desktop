//! The words and the fields of the box ([`crate::secretbox`]) for a Wi-Fi, 802.1X, PPPoE, DSL,
//! mobile broadband or MACsec secret: a field per secret (a TLS method's key file password beside
//! its card's PIN).

use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::Item;
use reprisekit::raster::Rect;
use reprisekit::textedit::{Limit, TextEdit};
use reprisekit::tr;

use crate::need::{Secret, TlsSecret};
use crate::secretbox::{self, CLIENT_W, FIELD_H, MARGIN, ROW_Y, TEXT_X};

pub fn icon_name(wired: bool) -> &'static str {
    if wired { "network-wired" } else { "network-wireless" }
}

/// Best first: themes name a modem's icon in several ways.
const MOBILE_ICONS: [&str; 4] =
    ["network-cellular-connected", "network-mobile-available", "modem", "network-wireless"];

/// Best first.
pub fn icon_names(wired: bool, secret: Secret) -> &'static [&'static str] {
    match secret {
        Secret::MobilePassword | Secret::SimPin => &MOBILE_ICONS,
        _ if wired => &["network-wired"],
        _ => &["network-wireless"],
    }
}

const LABEL_W: i32 = 84;
/// Fits a private key's password, the longest label.
const KEY_LABEL_W: i32 = 132;
const FIELD_GAP: i32 = 4;
const LABEL_DY: i32 = 4;

/// In bytes.
fn key_max(secret: Secret) -> usize {
    match secret {
        Secret::Psk => 64,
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

/// The `$secret` of the balloon.
pub fn what(secret: Secret) -> &'static str {
    match secret {
        Secret::Psk | Secret::Sae | Secret::MacsecCak => "key",
        Secret::SimPin | Secret::CardPin { .. } => "pin",
        _ => "password",
    }
}

/// `identity` is the account or a MACsec key's name, empty for none; `again` after a refusal.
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
        (true, _) => tr!("netagent-again", network = network),
        (false, Secret::Psk | Secret::Sae) => tr!("netagent-wifi-intro", network = network),
        (false, Secret::Leap | Secret::Password) if identity.is_empty() => {
            tr!("netagent-eap-intro", network = network)
        }
        (false, Secret::Leap | Secret::Password) => {
            tr!("netagent-eap-intro-as", network = network, identity = identity)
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

/// While WPS push-button pairing runs.
pub fn wps() -> String {
    tr!("netagent-wps")
}

fn label(secret: Secret) -> String {
    match secret {
        Secret::Psk | Secret::Sae => tr!("netagent-key"),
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

/// `keys` is how many of the asked keys, in order, the value answers.
pub struct Field {
    pub secret: Secret,
    pub label: String,
    pub keys: usize,
}

pub fn field(secret: Secret) -> Field {
    Field { secret, label: label(secret), keys: 1 }
}

/// The most characters of a card's name a PIN row's label shows.
const CARD_MAX: usize = 16;

/// A key file's password, then one PIN per card, which answers each of its objects. With several
/// cards each PIN names its card.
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
                    tr!("netagent-card-pin-named", card = crate::shown(name, CARD_MAX, false))
                }
                _ => label(secret),
            };
            Field { secret, label, keys }
        })
        .collect()
}

pub fn tls_intro(network: &str, secrets: &[TlsSecret], again: bool) -> String {
    let key_file = secrets.iter().any(|(_, card)| card.is_none());
    match (again, key_file) {
        (false, false) => tr!("netagent-card-intro", network = network),
        (false, true) => tr!("netagent-tls-intro", network = network),
        (true, false) => tr!("netagent-again", network = network),
        (true, true) => tr!("netagent-tls-again", network = network),
    }
}

const FIELD_IDS: [(&str, &str); 4] =
    [("key", "key_l"), ("key1", "key1_l"), ("key2", "key2_l"), ("key3", "key3_l")];
const FIELDS_GAP: i32 = 6;

/// Under an intro of `intro` lines; `fields` holds 1 to 4.
pub fn rows(fields: &[Field], intro: usize) -> Vec<secretbox::Field> {
    let top = secretbox::fields_y(ROW_Y, intro);
    let label_w = (fields.iter().map(|f| label_w(f.secret)).max()).unwrap_or(LABEL_W);
    let x = TEXT_X + label_w + FIELD_GAP;
    (fields.iter().zip(FIELD_IDS).enumerate())
        .map(|(i, (f, (id, label_id)))| {
            let y = top + i as i32 * (FIELD_H + FIELDS_GAP);
            let label_r = Rect::new(TEXT_X, y + LABEL_DY, label_w, LINE_H);
            let label = Item::label(label_id, label_r, &f.label);
            let rect = Rect::new(x, y, CLIENT_W - MARGIN - x, FIELD_H);
            let mut edit = TextEdit::secret();
            edit.set_limit(Limit::Bytes(key_max(f.secret)));
            secretbox::Field { keys: f.keys, ..secretbox::Field::new(label, id, rect, edit) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::need::Asked;
    use crate::remember::{Greyed, Row, note};
    use crate::secretbox::{ICON, INTRO_W, Outcome, ROW_GAP, SecretBox};
    use reprisekit::controls::form::{self, Control};
    use reprisekit::interface::Interface;
    use reprisekit::raster::Canvas;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;

    /// Characters that fit [`INTRO_W`] in the test font, for wrapping without a renderer.
    const INTRO_COLS: usize = 52;

    const REMEMBERED: Row = Row { checked: true, greyed: None };

    fn boxed(lines: &[String], asked: &Asked, row: Row, note: &[String]) -> SecretBox {
        let fields = match asked {
            Asked::One(secret) => vec![field(*secret)],
            Asked::Tls(secrets) => tls_fields(secrets),
            _ => panic!("no Wi-Fi box"),
        };
        let fields = rows(&fields, lines.len());
        SecretBox::new(title("Home"), lines, None, fields, asked, row, note)
    }

    fn wifi_box(network: &str, again: bool, secret: Secret) -> SecretBox {
        remembering(network, again, secret, REMEMBERED)
    }

    fn remembering(network: &str, again: bool, secret: Secret, row: Row) -> SecretBox {
        let lines = reprisekit::text::wrap_chars(&intro(network, "", secret, again), INTRO_COLS);
        let note = row.greyed.map(|g| reprisekit::text::wrap_chars(&note(g), INTRO_COLS));
        boxed(&lines, &Asked::One(secret), row, &note.unwrap_or_default())
    }

    fn status(b: &SecretBox) -> Vec<String> {
        match b.form.item("status").map(|i| &i.control) {
            Some(Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        }
    }

    fn type_into(b: &mut SecretBox, s: &str) -> Outcome {
        b.form.focus_id("key");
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

    fn connect_enabled(b: &SecretBox) -> bool {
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
            "'Home' did not accept it. Type it again."
        );
    }

    #[test]
    fn each_secret_has_its_own_label_and_rule() {
        let label_of = |b: &SecretBox| match &b.form.item("key_l").unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => panic!("a label"),
        };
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
        let mut b = wifi_box("Office", false, Secret::Password);
        type_into(&mut b, &"p".repeat(1100));
        assert_eq!(b.form.edit_text("key").len(), 1024, "a password stops at 1024 bytes");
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
        let b = wifi_box("Dial", false, Secret::SimPin);
        assert!(matches!(
            &b.form.item("key_l").unwrap().control,
            Control::Label { text, .. } if text == "&PIN:"
        ));
        assert_eq!(icon_names(true, Secret::DslPassword), ["network-wired"]);
        assert_eq!(icon_names(false, Secret::SimPin)[0], "network-cellular-connected");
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
        let edit = |b: &SecretBox| match &b.form.item("key").unwrap().control {
            Control::Edit { edit, .. } => edit.clone(),
            _ => panic!("an edit"),
        };
        assert!(edit(&b).is_masked());
        b.form.focus_id("show");
        let ev = b.form.key(form::Key::Space);
        assert!(matches!(b.event(ev), Outcome::Redraw));
        assert!(edit(&b).is_secret() && !edit(&b).is_masked(), "shown, still secret");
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
        assert_eq!(status(&b), ["Caps Lock is on."], "a valid key needs no rule");
        b.set_caps_lock(false);
        assert!(status(&b).is_empty());
        let mut b = wifi_box("Home", false, Secret::Sae);
        type_into(&mut b, "x");
        assert!(status(&b).is_empty(), "an SAE password has no rule");
    }

    #[test]
    fn the_rows_stack_inside_the_client() {
        let shared = Row { checked: true, greyed: Some(Greyed::Shared) };
        let b = remembering("A network with a rather long name indeed", false, Secret::Psk, shared);
        let (w, h) = b.size;
        let intro = rect(&b, "intro");
        let key = rect(&b, "key");
        assert!(key.y >= intro.bottom() + ROW_GAP);
        assert!(key.y >= ICON.bottom(), "the field clears the icon");
        assert!(rect(&b, "key_l").right() < key.x);
        assert_eq!(key.right(), w - MARGIN);
        let show = rect(&b, "show");
        assert!(show.y > key.bottom() && show.x == key.x, "Show sits under the field");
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
        assert!(matches!(b.event(form::Event::Default), Outcome::Connect(_, false)));

        let shared = Row { checked: true, greyed: Some(Greyed::Shared) };
        let mut b = remembering("Home", false, Secret::Psk, shared);
        assert!(matches!(
            &b.form.item("remember").unwrap().control,
            Control::Check { checked: true, enabled: false, .. }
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
        assert!(matches!(b.event(form::Event::Default), Outcome::Connect(_, true)));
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
    }

    #[test]
    fn an_sae_password_takes_any_length_up_to_its_cap() {
        let mut b = wifi_box("Home", false, Secret::Sae);
        type_into(&mut b, "x");
        assert!(connect_enabled(&b));
        let mut b = wifi_box("Home", false, Secret::Psk);
        type_into(&mut b, &"a".repeat(80));
        assert_eq!(b.form.edit_text("key").len(), 64, "the field stops at 64 bytes");
    }

    #[test]
    fn the_key_field_is_secret_and_cancel_passes_through() {
        let mut b = wifi_box("Home", false, Secret::Psk);
        assert!(matches!(
            &b.form.item("key").unwrap().control,
            Control::Edit { edit, .. } if edit.is_secret()
        ));
        assert!(matches!(b.event(form::Event::Cancel), Outcome::Cancel));
        assert!(matches!(b.event(form::Event::Pressed("cancel")), Outcome::Cancel));
        type_into(&mut b, "hunter22");
        assert!(!format!("{:?}", b.event(form::Event::Default)).contains("hunter22"));
    }

    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, theme, text| {
            let px = theme.fonts.size_px;
            let w = theme.paint().text.len(INTRO_W);
            let mut out = Vec::new();
            let greyed = [Greyed::Shared, Greyed::NoKeyring];
            let secrets = [
                Secret::Psk,
                Secret::Leap,
                Secret::KeyPassword,
                Secret::DslPassword,
                Secret::MobilePassword,
                Secret::SimPin,
            ];
            for (secret, why) in secrets.into_iter().zip(greyed.into_iter().cycle()) {
                for again in [false, true] {
                    let wrap = |s: &str| {
                        reprisekit::text::wrap(text, s, w, px).into_iter().collect::<Vec<_>>()
                    };
                    let mut lines = wrap(&intro("Home", "", secret, again));
                    lines.extend(wrap(&wps()));
                    let row = Row { checked: false, greyed: Some(why) };
                    let note = wrap(&note(why));
                    let mut b = boxed(&lines, &Asked::One(secret), row, &note);
                    type_into(&mut b, "short");
                    b.set_caps_lock(true);
                    out.push((format!("{secret:?} again {again}"), b.form.clone()));
                }
            }
            out
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    struct State {
        name: &'static str,
        secret: Secret,
        identity: &'static str,
        /// Empty for a box of `secret` alone.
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

    fn wifi_states() -> Vec<State> {
        vec![
            EMPTY,
            State { name: "typed", typed: "hunter22", ..EMPTY },
            State { name: "shown", typed: "hunter22", show: true, ..EMPTY },
            State { name: "refused", again: true, ..EMPTY },
            State { name: "wps", wps: true, ..EMPTY },
            State { name: "caps", typed: "short", caps: true, ..EMPTY },
            State { name: "leap", secret: Secret::Leap, ..EMPTY },
            State { name: "forget", remember: Row { checked: false, greyed: None }, ..EMPTY },
            State {
                name: "shared",
                remember: Row { checked: true, greyed: Some(Greyed::Shared) },
                ..EMPTY
            },
            State {
                name: "no keyring",
                remember: Row { checked: false, greyed: Some(Greyed::NoKeyring) },
                ..EMPTY
            },
        ]
    }

    const CARD_CERT: Secret =
        Secret::CardPin { object: crate::need::CardObject::ClientCert, phase2: false };
    const CARD_CA: Secret =
        Secret::CardPin { object: crate::need::CardObject::CaCert, phase2: false };

    fn eap_states() -> Vec<State> {
        let password = State { name: "password", secret: Secret::Password, ..EMPTY };
        let card = State {
            name: "card",
            secret: Secret::CardPin { object: crate::need::CardObject::Key, phase2: false },
            ..EMPTY
        };
        vec![
            State { name: "typed", typed: "hunter22", ..password },
            State { name: "refused", again: true, ..password },
            State { name: "key", secret: Secret::KeyPassword, ..EMPTY },
            State {
                name: "phase2 key",
                secret: Secret::Phase2KeyPassword,
                typed: "hunter22",
                ..EMPTY
            },
            State {
                name: "key shared",
                secret: Secret::KeyPassword,
                remember: Row { checked: false, greyed: Some(Greyed::Shared) },
                ..EMPTY
            },
            State { name: "card typed", typed: "1234", caps: true, ..card },
            State { name: "card refused", again: true, ..card },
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

    fn ppp_states() -> Vec<State> {
        let dsl = State { name: "dsl", secret: Secret::DslPassword, ..EMPTY };
        let pin = State { name: "pin", secret: Secret::SimPin, ..EMPTY };
        vec![
            State { name: "dsl refused", again: true, ..dsl },
            State {
                name: "mobile typed",
                secret: Secret::MobilePassword,
                typed: "hunter22",
                ..EMPTY
            },
            State { name: "pin short", typed: "12", caps: true, ..pin },
            State { name: "pin refused", again: true, ..pin },
            State {
                name: "pin shared",
                remember: Row { checked: false, greyed: Some(Greyed::Shared) },
                ..pin
            },
            State {
                name: "pin no keyring",
                remember: Row { checked: false, greyed: Some(Greyed::NoKeyring) },
                ..pin
            },
            dsl,
            pin,
        ]
    }

    fn macsec_states() -> Vec<State> {
        let macsec = State {
            name: "macsec",
            secret: Secret::MacsecCak,
            identity: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            ..EMPTY
        };
        vec![
            State { name: "macsec short", typed: "0123abcd", caps: true, ..macsec },
            State { name: "macsec refused", again: true, ..macsec },
            State { name: "macsec unnamed", identity: "", ..macsec },
            macsec,
        ]
    }

    fn drawn(states: Vec<State>) -> Vec<(String, Canvas)> {
        let mut out = Vec::new();
        for st in states {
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
                let tls: Vec<TlsSecret> =
                    (st.tls.iter()).map(|(s, card)| (*s, card.map(str::to_owned))).collect();
                let mut lines = match tls.is_empty() {
                    true => wrap(&intro("Home", st.identity, st.secret, st.again)),
                    false => wrap(&tls_intro("Home", &tls, st.again)),
                };
                if st.wps {
                    lines.extend(wrap(&wps()));
                }
                let mut note = st.remember.greyed.map(|g| wrap(&note(g))).unwrap_or_default();
                if st.secret == Secret::MacsecCak {
                    // A wrong MACsec key still connects.
                    note.extend(wrap(&tr!("netagent-macsec-note")));
                }
                let asked = match tls.is_empty() {
                    true => Asked::One(st.secret),
                    false => Asked::Tls(tls),
                };
                let mut b = boxed(&lines, &asked, st.remember, &note);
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
        let got: Vec<(String, u64)> =
            (drawn(states).iter()).map(|(k, c)| (k.clone(), reprisekit::pins::fnv(c))).collect();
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
        assert_eq!(b.form.edit_text("key").len(), 64);
    }
}
