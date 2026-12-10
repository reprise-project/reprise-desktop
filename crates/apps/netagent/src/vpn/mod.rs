//! VPN secrets, asked through the plugin's own auth dialog in its external UI mode: the dialog
//! reads the profile on stdin and answers with a key file, `[VPN Plugin UI]` (`Version=2`,
//! `Title`, `Description`) and one group per secret (`Value`, `Label`, `IsSecret`, `ShouldAsk`).
//! A secret it says to ask gets a row in the box, its value filled in; one it doesn't is given
//! as it is, unless empty. The reply carries them all as `vpn.secrets`. Each secret's flags are
//! `vpn.data["<key>-flags"]`. A plugin without the external UI mode asks in a window of its own
//! ([`oldstyle`]).

pub mod dialog;
pub mod oldstyle;
#[cfg(test)]
pub mod testdir;

use std::collections::HashMap;
use std::fmt;

use reprise_network::rules;
use serde::ser::{Serialize, SerializeMap, Serializer};
use zbus::zvariant::Type;
use zbus::{Signature, Variant};
use zeroize::Zeroizing;

use reprise_network::keyfile::{self, KeyFile};

pub const SETTING: &str = "vpn";
const UI: &str = "VPN Plugin UI";
/// The most secrets one box asks.
pub const ROWS_MAX: usize = 8;
/// The longest secret name taken from a dialog.
const KEY_MAX: usize = 256;
// The most characters kept of the dialog's title, a label and its description, which may come
// from the VPN server (`x-vpn-message`).
const TITLE_MAX: usize = 100;
const LABEL_MAX: usize = 60;
const DESCRIPTION_MAX: usize = 1000;

/// A secret the box asks for, as the dialog describes it.
#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    /// The secret's name in `vpn.secrets`.
    pub key: String,
    pub label: String,
    /// What the dialog filled in.
    pub value: Zeroizing<String>,
    /// Typed as a password, masked.
    pub secret: bool,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Row({:?}, {:?}, secret {})",
            self.key, self.label, self.secret
        )
    }
}

/// What a VPN box shows: the dialog's title and description, either of which may be empty,
/// and the rows it asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub title: String,
    pub description: String,
    pub rows: Vec<Row>,
}

/// A dialog's answer: the secrets it gave and what the box asks.
#[derive(Debug, Default)]
pub struct Answer {
    pub given: Secrets,
    pub asked: Asked,
    /// The row each secret in `given` would take in the box, its value empty.
    pub found: Vec<Row>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Bad {
    KeyFile(keyfile::Bad),
    Version(Option<i64>),
    Key(String),
    TooManyRows,
}

impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Bad::KeyFile(e) => e.fmt(f),
            Bad::Version(v) => write!(f, "version {v:?}, not 2"),
            Bad::Key(k) => write!(f, "{k:?} is no secret name"),
            Bad::TooManyRows => write!(f, "it asks more than {ROWS_MAX} secrets"),
        }
    }
}

impl From<keyfile::Bad> for Bad {
    fn from(e: keyfile::Bad) -> Bad {
        Bad::KeyFile(e)
    }
}

fn text(k: &KeyFile, group: &str, key: &str) -> Result<Option<String>, Bad> {
    Ok(k.string(group, key)?.map(|v| v.as_str().to_owned()))
}

/// Reads the dialog's answer `out`. An empty one asks and gives nothing: the dialog found every
/// secret it needs stored.
pub fn read(out: &[u8]) -> Result<Answer, Bad> {
    let mut answer = Answer::default();
    if out.is_empty() {
        return Ok(answer);
    }
    let k = KeyFile::parse(out)?;
    match k.integer(UI, "Version") {
        Some(2) => {}
        v => return Err(Bad::Version(v)),
    }
    let title = text(&k, UI, "Title")?.unwrap_or_default();
    answer.asked.title = crate::shown(&title, TITLE_MAX, false);
    let description = text(&k, UI, "Description")?.unwrap_or_default();
    answer.asked.description = crate::shown(&description, DESCRIPTION_MAX, true);
    for group in k.groups().filter(|g| *g != UI) {
        if group.is_empty() || group.len() > KEY_MAX {
            return Err(Bad::Key(group.to_owned()));
        }
        let value = k.string(group, "Value")?.unwrap_or_default();
        let row = Row {
            key: group.to_owned(),
            label: crate::shown(
                &text(&k, group, "Label")?.unwrap_or_else(|| group.to_owned()),
                LABEL_MAX,
                false,
            ),
            value: Zeroizing::default(),
            secret: k.boolean(group, "IsSecret") != Some(false),
        };
        if k.boolean(group, "ShouldAsk") == Some(true) {
            if answer.asked.rows.len() >= ROWS_MAX {
                return Err(Bad::TooManyRows);
            }
            answer.asked.rows.push(Row { value, ..row });
        } else if !value.is_empty() {
            answer.given.set(group, value);
            answer.found.push(row);
        }
    }
    Ok(answer)
}

/// The flags of secret `key` in `vpn.data`; 0, NetworkManager's default, when not given.
pub fn flags(data: &HashMap<String, Zeroizing<String>>, key: &str) -> u32 {
    data.get(&format!("{key}-flags"))
        .and_then(|f| f.trim().parse().ok())
        .unwrap_or(0)
}

/// The secrets `vpn.data`'s flags leave to the agent to keep, sorted.
pub fn kept(data: &HashMap<String, Zeroizing<String>>) -> Vec<String> {
    let mut out: Vec<String> = data
        .keys()
        .filter_map(|k| k.strip_suffix("-flags"))
        .filter(|k| !k.is_empty() && flags(data, k) == rules::AGENT_OWNED)
        .map(str::to_owned)
        .collect();
    out.sort();
    out
}

/// The secrets the plugin's `hints` name: a hint is a secret's name, or `x-dynamic-challenge*:`
/// and the challenge's name.
pub fn named(hints: &[String]) -> Vec<&str> {
    (hints.iter())
        .filter_map(|h| match h.strip_prefix("x-") {
            None => Some(h.as_str()),
            Some(rest) if rest.starts_with("dynamic-challenge") => h.rsplit(':').next(),
            Some(_) => None,
        })
        .collect()
}

/// The `kept` secrets an interactive request with `hints` may come back for after a refusal:
/// those [`named`]. Hints that name none (only `x-vpn-message:`) leave every one open to a
/// refusal; no hints (NetworkManager's own first ask) leave none.
pub fn refusable<'a>(kept: &'a [String], hints: &[String]) -> Vec<&'a str> {
    if hints.is_empty() {
        return Vec::new();
    }
    let named = named(hints);
    (kept.iter())
        .map(String::as_str)
        .filter(|k| named.is_empty() || named.contains(k))
        .collect()
}

/// The secrets a request says were refused, by the rule in `agent/vpn_secrets.rs`'s header.
/// `answered`: whether the agent answered a secret within its window.
pub fn refused(
    kept: &[String],
    given: &[String],
    hints: &[String],
    flags: u32,
    answered: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut all: Vec<String> = kept.iter().chain(given).cloned().collect();
    if flags & rules::REQUEST_NEW != 0 {
        all.sort();
        all.dedup();
        return all;
    }
    if flags & rules::ALLOW_INTERACTION == 0 {
        return Vec::new();
    }
    // A challenge is fresh each time it is asked, so asking it again refuses nothing.
    let challenges: Vec<&str> = (hints.iter())
        .filter(|h| h.starts_with("x-dynamic-challenge"))
        .filter_map(|h| h.rsplit(':').next())
        .collect();
    let named: Vec<&str> = (named(hints).into_iter())
        .filter(|n| !challenges.contains(n))
        .collect();
    all.extend(named.iter().map(|n| n.to_string()));
    all.sort();
    all.dedup();
    (refusable(&all, hints).into_iter())
        .filter(|k| !challenges.contains(k))
        .filter(|k| answered(k) || (given.iter().any(|g| g == k) && named.contains(k)))
        .map(str::to_owned)
        .collect()
}

/// Whether a secret of `vpn.data` is never saved, so it is asked at each connect.
pub fn never_saved(data: &HashMap<String, Zeroizing<String>>) -> bool {
    data.iter().any(|(k, _)| {
        k.ends_with("-flags") && flags(data, &k[..k.len() - 6]) & rules::NOT_SAVED != 0
    })
}

/// VPN secrets by name, and the `GetSecrets` reply that carries them: `vpn.secrets`, an `a{ss}`.
#[derive(Default, PartialEq, Eq)]
pub struct Secrets(pub Vec<(String, Zeroizing<String>)>);

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(self.0.iter().map(|(k, _)| k))
            .finish()
    }
}

impl Secrets {
    /// Sets `key` to `value`, in place of an earlier value.
    pub fn set(&mut self, key: &str, value: Zeroizing<String>) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    #[cfg(test)]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Type for Secrets {
    const SIGNATURE: &'static Signature = crate::dict::Decoded::SIGNATURE;
}

impl Serialize for Secrets {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut outer = s.serialize_map(Some(1))?;
        outer.serialize_entry(SETTING, &Group(self))?;
        outer.end()
    }
}

struct Group<'a>(&'a Secrets);

impl Serialize for Group<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        // Borrowed, so the secrets are copied only into the message.
        let dict: HashMap<&str, &str> = (self.0.0.iter())
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let mut group = s.serialize_map(Some(1))?;
        group.serialize_entry("secrets", &Variant::from(dict))?;
        group.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(pairs: &[(&str, &str)]) -> HashMap<String, Zeroizing<String>> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Zeroizing::new(v.to_string())))
            .collect()
    }

    const OPENVPN: &[u8] =
        b"[VPN Plugin UI]\nVersion=2\nDescription=You need to authenticate to access the \
        Virtual Private Network \xe2\x80\x9cOffice\xe2\x80\x9d.\nTitle=Authenticate VPN Office\n\n\
        [password]\nValue=\nLabel=Password\nIsSecret=true\nShouldAsk=true\n\n\
        [cert-pass]\nValue=stored\nLabel=Certificate password\nIsSecret=true\nShouldAsk=false\n\n\
        [x-proxy]\nValue=\nShouldAsk=false\n";

    #[test]
    fn the_dialogs_text_is_plain_capped_and_its_title_and_labels_one_line() {
        let long = "x".repeat(5000);
        let out = format!(
            "[VPN Plugin UI]\nVersion=2\nTitle=Office\\nVPN\x07\nDescription=Line 1\\n{long}\n\
             [password]\nShouldAsk=true\nLabel={long}\n"
        );
        let a = read(out.as_bytes()).unwrap().asked;
        assert_eq!(a.title, "Office VPN");
        assert!(
            a.description.starts_with("Line 1\nxx"),
            "{:?}",
            &a.description[..9]
        );
        assert_eq!(a.description.chars().count(), DESCRIPTION_MAX);
        assert!(a.description.ends_with("x..."));
        assert_eq!(a.rows[0].label.chars().count(), LABEL_MAX);
        assert_eq!(
            crate::shown(&"é".repeat(TITLE_MAX), TITLE_MAX, false),
            "é".repeat(TITLE_MAX)
        );
    }

    #[test]
    fn an_answer_gives_what_it_doesnt_ask_and_rows_for_what_it_does() {
        let a = read(OPENVPN).unwrap();
        assert_eq!(a.asked.title, "Authenticate VPN Office");
        assert!(a.asked.description.ends_with("Network “Office”."));
        assert_eq!(
            a.asked.rows,
            [Row {
                key: "password".into(),
                label: "Password".into(),
                value: Zeroizing::new(String::new()),
                secret: true,
            }]
        );
        assert_eq!(a.given.get("cert-pass"), Some("stored"));
        assert_eq!(a.given.0.len(), 1, "an empty value given is no secret");
        let found: Vec<_> = (a.found.iter())
            .map(|r| (r.key.as_str(), r.label.as_str(), r.value.as_str()))
            .collect();
        assert_eq!(found, [("cert-pass", "Certificate password", "")]);
    }

    #[test]
    fn a_row_takes_its_name_without_a_label_and_is_masked_unless_said_otherwise() {
        let a = read(b"[VPN Plugin UI]\nVersion=2\n[otp]\nShouldAsk=true\n[user]\nValue=alice\nIsSecret=false\nShouldAsk=true\n").unwrap();
        let rows = &a.asked.rows;
        assert_eq!((rows[0].label.as_str(), rows[0].secret), ("otp", true));
        assert_eq!((rows[1].value.as_str(), rows[1].secret), ("alice", false));
        assert_eq!(a.asked.title, "", "the box titles it");
    }

    #[test]
    fn an_empty_answer_gives_and_asks_nothing() {
        let a = read(b"").unwrap();
        assert!(a.given.is_empty() && a.asked.rows.is_empty());
    }

    #[test]
    fn an_answer_of_another_version_or_past_the_row_cap_is_refused() {
        assert_eq!(
            read(b"[VPN Plugin UI]\nVersion=1\n").err(),
            Some(Bad::Version(Some(1)))
        );
        assert_eq!(read(b"\n").err(), Some(Bad::Version(None)), "no version");
        let mut many = String::from("[VPN Plugin UI]\nVersion=2\n");
        for i in 0..=ROWS_MAX {
            many.push_str(&format!("[s{i}]\nShouldAsk=true\n"));
        }
        assert_eq!(read(many.as_bytes()).err(), Some(Bad::TooManyRows));
        let long = format!(
            "[VPN Plugin UI]\nVersion=2\n[{}]\nValue=x\n",
            "k".repeat(KEY_MAX + 1)
        );
        assert!(matches!(read(long.as_bytes()), Err(Bad::Key(_))));
    }

    #[test]
    fn the_kept_secrets_are_those_the_agent_owns_alone() {
        let d = data(&[
            ("password-flags", "1"),
            ("cert-pass-flags", "0"),
            ("http-proxy-password-flags", "3"),
            ("otp-flags", "2"),
            ("remote", "gw"),
            ("-flags", "1"),
        ]);
        assert_eq!(kept(&d), ["password"]);
        assert_eq!(flags(&d, "otp"), 2);
        assert_eq!(flags(&d, "missing"), 0);
        assert!(never_saved(&d));
        assert!(!never_saved(&data(&[("password-flags", "1")])));
    }

    #[test]
    fn a_refusal_counts_for_the_kept_secrets_the_hints_name() {
        let kept = ["password".to_owned(), "cert-pass".to_owned()];
        let hints = |h: &[&str]| h.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(refusable(&kept, &[]).is_empty(), "NetworkManager's own ask");
        let refused = hints(&["password", "x-vpn-message:A password is required."]);
        assert_eq!(refusable(&kept, &refused), ["password"]);
        let message = hints(&["x-vpn-message:Try again."]);
        assert_eq!(refusable(&kept, &message), ["password", "cert-pass"]);
        let challenge = hints(&[
            "x-dynamic-challenge:challenge-response",
            "x-vpn-message:Enter the code",
        ]);
        assert!(refusable(&kept, &challenge).is_empty(), "a second factor");
    }

    #[test]
    fn a_vpn_secret_asked_again_after_its_answer_or_one_the_plugin_had_is_refused() {
        use crate::answered::{Answered, vpn_window};
        use crate::keyring::Slot;
        use std::time::{Duration, Instant};
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let reask = s(&["password", "x-vpn-message:A password is required."]);
        let asks = rules::ALLOW_INTERACTION | rules::USER_REQUESTED;
        let window = vpn_window(&crate::dict::Settings(HashMap::new()));
        let (a, t) = (Answered::default(), Instant::now());
        let at = |uuid: &'static str, when: Instant| {
            let a = a.clone();
            move |k: &str| a.repeated(uuid, &Slot::new(SETTING, k), when)
        };
        let none: [String; 0] = [];
        assert!(
            refused(&none, &none, &reask, asks, at("u", t)).is_empty(),
            "nothing answered or sent before"
        );
        a.note("u", &Slot::new(SETTING, "password"), t, window);
        assert_eq!(
            refused(&none, &none, &reask, asks, at("u", t)),
            ["password"]
        );
        assert!(
            refused(&none, &none, &reask, asks, at("v", t)).is_empty(),
            "another connection"
        );
        let late = t + window + Duration::from_secs(1);
        assert!(
            refused(&none, &none, &reask, asks, at("u", late)).is_empty(),
            "the answer's window ended"
        );
        let given = s(&["password", "cert-pass"]);
        assert_eq!(
            refused(&none, &given, &reask, asks, at("v", t)),
            ["password"],
            "the saved password the plugin had and asks for again"
        );
        let message = s(&["x-vpn-message:Try again."]);
        assert!(
            refused(&none, &given, &message, asks, at("v", t)).is_empty(),
            "a sent secret counts only when named"
        );
        assert!(
            refused(&none, &given, &[], asks, at("v", t)).is_empty(),
            "NetworkManager's own ask"
        );
        assert!(
            refused(&none, &given, &reask, 0, at("u", t)).is_empty(),
            "a request that may not interact"
        );
        let kept = s(&["password"]);
        assert_eq!(
            refused(&kept, &given, &[], rules::REQUEST_NEW, at("v", t)),
            ["cert-pass", "password"]
        );
        assert!(
            refused(&none, &none, &message, asks, at("u", t)).is_empty(),
            "hints naming nothing count only kept and sent secrets: a typed one has no name here"
        );
        a.note("u", &Slot::new(SETTING, "challenge-response"), t, window);
        let challenge = s(&[
            "x-dynamic-challenge:challenge-response",
            "x-vpn-message:Enter the code",
        ]);
        assert!(
            refused(&none, &none, &challenge, asks, at("u", t)).is_empty(),
            "a challenge asked again within the window is a new one"
        );
    }

    #[test]
    fn the_reply_is_vpn_secrets_as_a_string_dict() {
        let mut s = Secrets::default();
        s.set("password", Zeroizing::new("old".into()));
        s.set("password", Zeroizing::new("hunter22".into()));
        s.set("otp", Zeroizing::new("123456".into()));
        let ctx = zbus::wire::serialized::Context::new(zbus::wire::LE, 0);
        let bytes = zbus::wire::to_bytes(ctx, &s).unwrap();
        type Dict = HashMap<String, HashMap<String, zbus::OwnedVariant>>;
        let (dict, _): (Dict, _) = bytes.deserialize().unwrap();
        let secrets = HashMap::<String, String>::try_from(dict["vpn"]["secrets"].clone()).unwrap();
        assert_eq!(
            secrets,
            HashMap::from([
                ("password".to_owned(), "hunter22".to_owned()),
                ("otp".to_owned(), "123456".to_owned())
            ])
        );
        assert!(!format!("{s:?}").contains("hunter22"));
    }
}
