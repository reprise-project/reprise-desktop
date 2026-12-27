//! The words and the fields of the box ([`crate::secretbox`]) for a Wi-Fi, 802.1X, PPPoE, DSL,
//! mobile broadband or MACsec secret: a field per secret (a TLS method's key file password beside
//! its card's PIN).

use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::Item;
use reprisekit::raster::Rect;
use reprisekit::text::escape_mnemonic;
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
        // NetworkManager asks again after any failed login, a server of another domain too.
        (true, Secret::Password) => tr!("netagent-eap-again", network = network),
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
                    tr!(
                        "netagent-card-pin-named",
                        card = escape_mnemonic(&crate::shown(name, CARD_MAX, false))
                    )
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
    use crate::need::{Asked, CardObject};
    use crate::remember::{Greyed, Row, note};
    use crate::secretbox::tests::pin_in_every_look;
    use crate::secretbox::{ICON, INTRO_W, Outcome, ROW_GAP, SecretBox};
    use reprisekit::controls::form::{self, Control};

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
        b.form.lines("status").unwrap().to_vec()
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

    #[test]
    fn the_box_says_which_connection_needs_which_secret() {
        assert_eq!(title("Home"), "Connect to Home");
        assert!(
            intro("Home", "", Secret::Psk, false)
                .starts_with("The network 'Home' needs a network key")
        );
        for (secret, identity, again, text) in [
            (Secret::Psk, "", true, "'Home' did not accept it. Type it again."),
            (
                Secret::Password,
                "ann",
                true,
                "Logging on to 'Home' failed. Type the password again. If it was right, click \
                 Cancel and check the user name and the domain in the connection's properties.",
            ),
            (Secret::Password, "", false, "'Home' needs your password to log on."),
            (Secret::Password, "ann", false, "'Home' needs the password for 'ann' to log on."),
            (Secret::Leap, "ann", false, "'Home' needs the password for 'ann' to log on."),
            (
                Secret::Phase2KeyPassword,
                "",
                false,
                "'Home' needs the password of your private key to log on.",
            ),
            (Secret::DslPassword, "", false, "The PPPoE connection 'Home' needs your password."),
            (Secret::AdslPassword, "", false, "The DSL connection 'Home' needs your password."),
            (
                Secret::MobilePassword,
                "",
                false,
                "The mobile broadband connection 'Home' needs your password.",
            ),
            (
                Secret::SimPin,
                "",
                false,
                "The SIM card for 'Home' is locked. Type its PIN to unlock it.",
            ),
        ] {
            assert_eq!(intro("Home", identity, secret, again), text);
        }
    }

    #[test]
    fn each_secret_has_its_own_label_and_rule() {
        for (secret, label) in [
            (Secret::Leap, "&Password:"),
            (Secret::Password, "&Password:"),
            (Secret::KeyPassword, "Private key pass&word:"),
            (Secret::Phase2KeyPassword, "Private key pass&word:"),
        ] {
            let mut b = wifi_box("Lab", false, secret);
            assert_eq!(b.form.label("key_l"), Some(label), "{secret:?}");
            assert!(rect(&b, "key_l").right() < rect(&b, "key").x, "{secret:?}");
            assert_eq!(rect(&b, "show").x, rect(&b, "key").x, "{secret:?}");
            type_into(&mut b, "x");
            assert_eq!(b.form.enabled("connect"), Some(true), "{secret:?} takes any password");
            assert!(status(&b).is_empty(), "no key rule for a password");
        }
        assert_eq!(wifi_box("Lab", false, Secret::SimPin).form.label("key_l"), Some("&PIN:"));
    }

    #[test]
    fn a_dial_up_box_wears_the_icon_of_its_connection() {
        assert_eq!(icon_names(true, Secret::DslPassword), ["network-wired"]);
        assert_eq!(icon_names(false, Secret::SimPin)[0], "network-cellular-connected");
        assert_eq!(icon_names(false, Secret::MobilePassword), MOBILE_ICONS);
    }

    #[test]
    fn a_sim_pin_takes_four_to_eight_digits_and_says_so() {
        let mut b = wifi_box("Dial", false, Secret::SimPin);
        type_into(&mut b, "123");
        assert_eq!(b.form.enabled("connect"), Some(false));
        assert_eq!(status(&b), ["A PIN is 4 to 8 digits."]);
        b.set_caps_lock(true);
        assert_eq!(status(&b), ["A PIN is 4 to 8 digits."], "no Caps Lock line");
        type_into(&mut b, "4");
        assert_eq!(b.form.enabled("connect"), Some(true), "four digits");
        assert!(status(&b).is_empty());
        type_into(&mut b, "x");
        assert_eq!(b.form.enabled("connect"), Some(false), "a letter is no digit");
        let mut b = wifi_box("Dial", false, Secret::SimPin);
        type_into(&mut b, "1234567890");
        assert_eq!(b.form.edit_text("key"), "12345678");
        let Outcome::Connect(pins, _) = b.event(form::Event::Default) else {
            panic!("Enter connects");
        };
        assert_eq!(pins[0].as_str(), "12345678");
    }

    #[test]
    fn show_characters_unmasks_the_field_and_it_stays_secret() {
        let mut b = wifi_box("Home", false, Secret::Psk);
        type_into(&mut b, "hunter22");
        let edit = |b: &SecretBox| b.form.edit("key").unwrap().clone();
        assert!(edit(&b).is_masked());
        b.form.focus_id("show");
        let ev = b.form.key(form::Key::Space);
        assert!(matches!(b.event(ev), Outcome::Redraw));
        assert!(edit(&b).is_secret() && !edit(&b).is_masked());
        let ev = b.form.key(form::Key::Space);
        b.event(ev);
        assert!(edit(&b).is_masked());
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
        assert_eq!(b.form.enabled("connect"), Some(true));
    }

    #[test]
    fn the_rows_stack_inside_the_client() {
        let shared = Row { checked: true, greyed: Some(Greyed::Shared) };
        let b = remembering("A network with a rather long name indeed", false, Secret::Psk, shared);
        let (w, h) = b.size;
        let intro = rect(&b, "intro");
        let key = rect(&b, "key");
        assert!(key.y >= intro.bottom() + ROW_GAP);
        assert!(key.y >= ICON.bottom());
        assert!(rect(&b, "key_l").right() < key.x);
        assert_eq!(key.right(), w - MARGIN);
        let show = rect(&b, "show");
        assert!(show.y > key.bottom() && show.x == key.x);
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
        assert!(!b.form.lines("note").unwrap().is_empty(), "a greyed row says why");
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
        assert!(matches!(b.event(form::Event::Cancel), Outcome::Cancel));
        assert!(matches!(b.event(form::Event::Pressed("cancel")), Outcome::Cancel));
        assert_eq!(b.form.enabled("connect"), Some(false));
        assert!(matches!(type_into(&mut b, "short"), Outcome::Redraw));
        assert_eq!(b.form.enabled("connect"), Some(false));
        assert!(matches!(b.event(form::Event::Default), Outcome::None));
        type_into(&mut b, "er!!");
        assert_eq!(b.form.enabled("connect"), Some(true), "eight bytes");
        assert!(!format!("{:?}", b.event(form::Event::Default)).contains("shorter!!"));
        let Outcome::Connect(keys, _) = b.event(form::Event::Default) else {
            panic!("Enter connects");
        };
        assert_eq!(keys[0].as_str(), "shorter!!");
    }

    #[test]
    fn a_field_takes_no_more_than_networkmanager_does() {
        for (secret, max) in [(Secret::Psk, 64), (Secret::Password, 1024)] {
            let mut b = wifi_box("Home", false, secret);
            type_into(&mut b, &"a".repeat(1100));
            assert_eq!(b.form.edit_text("key").len(), max, "{secret:?}");
        }
    }

    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, theme, text| {
            let px = theme.fonts.size_px;
            let w = theme.paint().text.len(INTRO_W);
            let mut out = Vec::new();
            let greyed = [Some(Greyed::Shared), Some(Greyed::NoKeyring), None];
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
                    let row = Row { checked: false, greyed: why };
                    let note = why.map_or(Vec::new(), |why| wrap(&note(why)));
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
        asked: Asked,
        /// The user name, or the MACsec key's name.
        identity: &'static str,
        again: bool,
        typed: &'static str,
        caps: bool,
        remember: Row,
    }

    /// One state for each way the rows lie.
    fn states() -> Vec<State> {
        let state = |name, asked| State {
            name,
            asked,
            identity: "",
            again: false,
            typed: "",
            caps: false,
            remember: REMEMBERED,
        };
        let one = |name| state(name, Asked::One(Secret::Psk));
        let pin = |object| Secret::CardPin { object, phase2: false };
        let (cert, ca) = (pin(CardObject::ClientCert), pin(CardObject::CaCert));
        let on = |card: &str| Some(card.to_owned());
        let key_and_card = vec![(Secret::KeyPassword, None), (cert, on("Card A"))];
        let two_cards = vec![(cert, on("Card A")), (ca, on("System Trust"))];
        vec![
            one("empty"),
            State { typed: "short", caps: true, ..one("caps") },
            State {
                remember: Row { checked: true, greyed: Some(Greyed::Shared) },
                ..one("shared")
            },
            State { typed: "pw", ..state("key and card", Asked::Tls(key_and_card)) },
            State { again: true, ..state("two cards refused", Asked::Tls(two_cards)) },
            State {
                identity: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                ..state("macsec", Asked::One(Secret::MacsecCak))
            },
        ]
    }

    #[test]
    fn the_box_pins_its_pixels_in_every_look() {
        pin_in_every_look("wifi", |text, px| {
            let wrap = |s: &str| {
                reprisekit::text::wrap(text, s, INTRO_W, px).into_iter().collect::<Vec<_>>()
            };
            let drawn = |st: State| {
                let mut note = st.remember.greyed.map(|g| wrap(&note(g))).unwrap_or_default();
                let lines = match &st.asked {
                    Asked::Tls(tls) => wrap(&tls_intro("Home", tls, st.again)),
                    Asked::One(secret) => {
                        if *secret == Secret::MacsecCak {
                            // A wrong MACsec key still connects.
                            note.extend(wrap(&tr!("netagent-macsec-note")));
                        }
                        wrap(&intro("Home", st.identity, *secret, st.again))
                    }
                    _ => panic!("no Wi-Fi box"),
                };
                let mut b = boxed(&lines, &st.asked, st.remember, &note);
                type_into(&mut b, st.typed);
                b.set_caps_lock(st.caps);
                (st.name, b)
            };
            states().into_iter().map(drawn).collect()
        });
    }

    #[test]
    fn the_macsec_box_takes_32_hex_digits_and_names_its_key() {
        let text = intro("Wired", "ab12", Secret::MacsecCak, false);
        assert!(text.ends_with("\nKey name (CKN): ab12"), "{text}");
        let mut b = wifi_box("Wired", false, Secret::MacsecCak);
        type_into(&mut b, &"0".repeat(31));
        assert_eq!(b.form.enabled("connect"), Some(false));
        type_into(&mut b, "f");
        assert_eq!(b.form.enabled("connect"), Some(true));
        type_into(&mut b, &"0".repeat(32));
        assert_eq!(b.form.enabled("connect"), Some(false), "a 64-digit paste isn't cut to a key");
        assert_eq!(b.form.edit_text("key").len(), 64);
    }
}
