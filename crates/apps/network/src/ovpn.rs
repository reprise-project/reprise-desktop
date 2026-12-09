//! An OpenVPN connection as NetworkManager's openvpn plugin keeps it: settings in `vpn.data`,
//! the password and the private key's password in `vpn.secrets`.

use reprisekit::tr;

use crate::nm::Psk;

/// `connection-type`: how the client proves who it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Auth {
    #[default]
    Tls,
    Password,
    PasswordTls,
    StaticKey,
}

impl Auth {
    pub const ALL: [Auth; 4] = [
        Auth::Tls,
        Auth::Password,
        Auth::PasswordTls,
        Auth::StaticKey,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Auth::Tls => "tls",
            Auth::Password => "password",
            Auth::PasswordTls => "password-tls",
            Auth::StaticKey => "static-key",
        }
    }

    pub fn label(self) -> String {
        match self {
            Auth::Tls => tr!("ovpn-auth-tls"),
            Auth::Password => tr!("ovpn-auth-password"),
            Auth::PasswordTls => tr!("ovpn-auth-password-tls"),
            Auth::StaticKey => tr!("ovpn-auth-static-key"),
        }
    }

    /// The plugin reads a missing or unknown type as TLS.
    fn from_key(key: &str) -> Auth {
        Auth::ALL
            .into_iter()
            .find(|a| a.key() == key)
            .unwrap_or_default()
    }

    pub fn index(self) -> usize {
        Auth::ALL.iter().position(|&a| a == self).unwrap_or(0)
    }

    pub fn user(self) -> bool {
        matches!(self, Auth::Password | Auth::PasswordTls)
    }

    pub fn ca(self) -> bool {
        self != Auth::StaticKey
    }

    pub fn certs(self) -> bool {
        matches!(self, Auth::Tls | Auth::PasswordTls)
    }
}

/// `static-key-direction`: none, 0 or 1.
pub const DIRECTIONS: [&str; 3] = ["None", "0", "1"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub name: String,
    pub gateway: String,
    pub auth: Auth,
    pub user: String,
    /// A new password; empty keeps the saved one.
    pub password: Psk,
    pub ca: String,
    pub cert: String,
    pub key: String,
    /// A new password for the private key; empty keeps the saved one.
    pub cert_pass: Psk,
    pub static_key: String,
    /// An index into [`DIRECTIONS`].
    pub direction: usize,
    pub local_ip: String,
    pub remote_ip: String,
    /// Every other `vpn.data` key, kept as loaded.
    pub rest: Vec<(String, String)>,
    /// The `vpn.secrets` names NetworkManager gave out for the saved profile; `None` when it
    /// gave none out (the caller may not read them) or the profile is new.
    pub held: Option<Vec<String>>,
}

const FORM_KEYS: [&str; 10] = [
    "connection-type",
    "remote",
    "username",
    "ca",
    "cert",
    "key",
    "static-key",
    "static-key-direction",
    "local-ip",
    "remote-ip",
];

pub fn from_data(name: &str, data: &[(String, String)]) -> Config {
    let get = |k: &str| {
        data.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    Config {
        name: name.to_string(),
        gateway: get("remote"),
        auth: Auth::from_key(&get("connection-type")),
        user: get("username"),
        ca: get("ca"),
        cert: get("cert"),
        key: get("key"),
        static_key: get("static-key"),
        direction: DIRECTIONS
            .iter()
            .skip(1)
            .position(|d| *d == get("static-key-direction"))
            .map_or(0, |i| i + 1),
        local_ip: get("local-ip"),
        remote_ip: get("remote-ip"),
        rest: data
            .iter()
            .filter(|(k, _)| !FORM_KEYS.contains(&k.as_str()))
            .cloned()
            .collect(),
        ..Config::default()
    }
}

/// `vpn.data` for `cfg`: the kept keys, the form's non-empty fields, and a typed secret's flags
/// set to 0 so NetworkManager stores it. Flags that leave a secret to an agent stay as they are.
pub fn to_data(cfg: &Config) -> Vec<(String, String)> {
    let mut stored = secrets(cfg);
    stored.retain(|(k, _)| !cfg.asked(&format!("{k}-flags")));
    let stores = |flags_key: &str| {
        let secret = flags_key.strip_suffix("-flags").unwrap_or(flags_key);
        stored.iter().any(|(k, _)| k == secret)
    };
    let mut out: Vec<(String, String)> = cfg
        .rest
        .iter()
        .filter(|(k, _)| !stores(k))
        .cloned()
        .collect();
    let direction = DIRECTIONS[cfg.direction.min(DIRECTIONS.len() - 1)];
    let fields = [
        ("connection-type", cfg.auth.key()),
        ("remote", cfg.gateway.trim()),
        ("username", cfg.user.trim()),
        ("ca", cfg.ca.trim()),
        ("cert", cfg.cert.trim()),
        ("key", cfg.key.trim()),
        ("static-key", cfg.static_key.trim()),
        (
            "static-key-direction",
            if cfg.direction == 0 { "" } else { direction },
        ),
        ("local-ip", cfg.local_ip.trim()),
        ("remote-ip", cfg.remote_ip.trim()),
    ];
    for (k, v) in fields {
        if !v.is_empty() {
            out.push((k.into(), v.into()));
        }
    }
    for (k, _) in &stored {
        out.push((format!("{k}-flags"), "0".into()));
    }
    out.sort();
    out
}

/// The secrets typed into the sheet that go to NetworkManager, by their `vpn.secrets` names. One
/// the profile leaves to an agent goes only when the agent keeps it (AGENT_OWNED): NetworkManager
/// hands it to the agent's SaveSecrets.
pub fn secrets(cfg: &Config) -> Vec<(String, Psk)> {
    [("password", &cfg.password), ("cert-pass", &cfg.cert_pass)]
        .into_iter()
        .filter(|(k, s)| !s.is_empty() && !cfg.greyed(&format!("{k}-flags")))
        .map(|(k, s)| (k.to_string(), s.clone()))
        .collect()
}

impl Config {
    fn flags(&self, flags_key: &str) -> Option<u32> {
        (self.rest.iter())
            .find(|(k, _)| k == flags_key)
            .and_then(|(_, v)| v.trim().parse::<u32>().ok())
    }

    /// Whether the profile leaves the secret whose flags are `flags_key` to a secret agent
    /// ([`crate::nm::AGENT_FLAGS`]).
    pub fn asked(&self, flags_key: &str) -> bool {
        self.flags(flags_key)
            .is_some_and(|f| crate::nm::agent_flags(f) != 0)
    }

    /// Whether the sheet can't take the secret whose flags are `flags_key`: an agent asks for it
    /// at each connect. One the agent keeps (AGENT_OWNED) can be typed anew.
    pub fn greyed(&self, flags_key: &str) -> bool {
        self.asked(flags_key) && self.flags(flags_key) != Some(crate::rules::AGENT_OWNED)
    }

    /// Whether a secret is saved for `flags_key`: the profile's agent keeps it (AGENT_OWNED),
    /// or NetworkManager gave one out. Unread, one counts as saved when its flags are set to 0, as
    /// the sheet writes them when it stores a typed secret.
    pub fn saved(&self, flags_key: &str) -> bool {
        let secret = flags_key.strip_suffix("-flags").unwrap_or(flags_key);
        let flags = self.flags(flags_key);
        flags == Some(crate::rules::AGENT_OWNED)
            || match &self.held {
                Some(held) => held.iter().any(|h| h == secret),
                None => flags == Some(0),
            }
    }
}

/// The first field the plugin cannot connect without, as its form id and what to say.
pub fn check(cfg: &Config) -> Option<(&'static str, String)> {
    let a = cfg.auth;
    let missing = [
        (true, cfg.name.as_str(), "name", tr!("ovpn-need-name")),
        (
            true,
            cfg.gateway.as_str(),
            "gateway",
            tr!("ovpn-need-gateway"),
        ),
        (a.user(), cfg.user.as_str(), "user", tr!("ovpn-need-user")),
        (a.ca(), cfg.ca.as_str(), "ca", tr!("ovpn-need-ca")),
        (a.certs(), cfg.cert.as_str(), "cert", tr!("ovpn-need-cert")),
        (a.certs(), cfg.key.as_str(), "key", tr!("ovpn-need-key")),
        (
            a == Auth::StaticKey,
            cfg.static_key.as_str(),
            "static",
            tr!("ovpn-need-static-key"),
        ),
    ];
    missing
        .into_iter()
        .find(|(needed, v, _, _)| *needed && v.trim().is_empty())
        .map(|(_, _, id, text)| (id, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(p: &[(&str, &str)]) -> Vec<(String, String)> {
        p.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_plugins_keys_load_into_fields_and_the_rest_rides_along() {
        let data = pairs(&[
            ("ca", "/etc/vpn/ca.crt"),
            ("connection-type", "password-tls"),
            ("dev", "tun"),
            ("password-flags", "1"),
            ("remote", "vpn.example.org:1194"),
            ("username", "u"),
        ]);
        let cfg = from_data("Work", &data);
        assert_eq!(cfg.auth, Auth::PasswordTls);
        assert_eq!(cfg.gateway, "vpn.example.org:1194");
        assert_eq!(cfg.ca, "/etc/vpn/ca.crt");
        assert_eq!(cfg.rest, pairs(&[("dev", "tun"), ("password-flags", "1")]));
        assert_eq!(
            to_data(&cfg),
            data,
            "an untouched form saves what it loaded"
        );
    }

    #[test]
    fn a_typed_password_is_a_secret_with_its_flags_set_to_stored() {
        let mut cfg = from_data("Work", &pairs(&[("connection-type", "password")]));
        cfg.password = Psk::new("hunter2");
        assert_eq!(
            to_data(&cfg),
            pairs(&[("connection-type", "password"), ("password-flags", "0")])
        );
        assert_eq!(
            secrets(&cfg),
            vec![("password".to_string(), Psk::new("hunter2"))]
        );
    }

    #[test]
    fn a_password_asked_at_each_connect_is_never_saved() {
        for flags in ["2", "3"] {
            let data = pairs(&[
                ("cert-pass-flags", flags),
                ("connection-type", "password-tls"),
                ("password-flags", flags),
            ]);
            let mut cfg = from_data("Work", &data);
            cfg.password = Psk::new("hunter2");
            cfg.cert_pass = Psk::new("swordfish");
            assert_eq!(to_data(&cfg), data, "flags {flags} stay as they were");
            assert_eq!(secrets(&cfg), vec![], "flags {flags}: no secret goes out");
        }
    }

    #[test]
    fn a_password_the_agent_keeps_goes_to_its_save_and_keeps_its_flags() {
        let data = pairs(&[("connection-type", "password"), ("password-flags", "1")]);
        let mut cfg = from_data("Work", &data);
        cfg.password = Psk::new("hunter2");
        assert_eq!(to_data(&cfg), data);
        assert_eq!(
            secrets(&cfg),
            vec![("password".to_string(), Psk::new("hunter2"))]
        );
    }

    #[test]
    fn an_unknown_type_reads_as_tls_and_a_cleared_field_drops_its_key() {
        let mut cfg = from_data(
            "Work",
            &pairs(&[("connection-type", "odd"), ("cert", "/a.crt")]),
        );
        assert_eq!(cfg.auth, Auth::Tls);
        cfg.cert.clear();
        assert_eq!(to_data(&cfg), pairs(&[("connection-type", "tls")]));
    }

    #[test]
    fn the_static_key_direction_round_trips() {
        let data = pairs(&[
            ("connection-type", "static-key"),
            ("static-key", "/k"),
            ("static-key-direction", "1"),
        ]);
        let cfg = from_data("S", &data);
        assert_eq!(cfg.direction, 2);
        assert_eq!(to_data(&cfg), data);
    }

    #[test]
    fn check_asks_for_no_password_an_agent_keeps() {
        for flags in ["0", "1", "2", "3", "4"] {
            let cfg = from_data(
                "Work",
                &pairs(&[
                    ("connection-type", "password"),
                    ("remote", "gw"),
                    ("ca", "/ca"),
                    ("username", "u"),
                    ("password-flags", flags),
                ]),
            );
            assert_eq!(check(&cfg), None, "flags {flags}");
        }
    }

    #[test]
    fn check_names_the_first_missing_field_the_type_needs() {
        let mut cfg = from_data("Work", &pairs(&[("remote", "gw")]));
        assert_eq!(check(&cfg).map(|p| p.0), Some("ca"));
        cfg.auth = Auth::Password;
        assert_eq!(check(&cfg).map(|p| p.0), Some("user"));
        cfg.auth = Auth::StaticKey;
        assert_eq!(check(&cfg).map(|p| p.0), Some("static"));
        cfg.static_key = "/k".into();
        assert_eq!(check(&cfg), None);
    }

    #[test]
    fn a_secret_is_saved_when_networkmanager_gave_it_out_or_the_agent_keeps_it() {
        let mut cfg = from_data("", &pairs(&[("cert-pass-flags", "1")]));
        assert!(!cfg.saved("password-flags"));
        assert!(cfg.saved("cert-pass-flags"), "the agent keeps it");
        cfg.held = Some(vec!["password".into()]);
        assert!(cfg.saved("password-flags"));
        cfg.held = Some(vec![]);
        assert!(!cfg.saved("password-flags"));
    }

    #[test]
    fn an_unread_secret_is_saved_when_its_flags_say_networkmanager_stores_it() {
        let cfg = from_data("", &pairs(&[("password-flags", "0")]));
        assert!(cfg.saved("password-flags"));
        assert!(!cfg.saved("cert-pass-flags"), "no flags: none was stored");
    }
}
