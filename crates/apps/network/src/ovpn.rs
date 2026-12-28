//! An OpenVPN connection as NetworkManager's openvpn plugin keeps it: settings in `vpn.data`,
//! the password and the private key's password in `vpn.secrets`.

use std::collections::{BTreeSet, HashMap};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use reprisekit::tr;

use crate::nm::Psk;

reprisekit::names! {
    /// The plugin's `connection-type`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum Auth {
        #[default]
        Tls = "tls",
        Password = "password",
        PasswordTls = "password-tls",
        StaticKey = "static-key",
    }
}

impl Auth {
    pub fn label(self) -> String {
        match self {
            Auth::Tls => tr!("ovpn-auth-tls"),
            Auth::Password => tr!("ovpn-auth-password"),
            Auth::PasswordTls => tr!("ovpn-auth-password-tls"),
            Auth::StaticKey => tr!("ovpn-auth-static-key"),
        }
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

/// The values of `static-key-direction`, which may also be left out.
pub const DIRECTIONS: [&str; 2] = ["0", "1"];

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
    /// 0 for none, else one past an index into [`DIRECTIONS`].
    pub direction: usize,
    pub local_ip: String,
    pub remote_ip: String,
    /// Every other `vpn.data` key, kept as loaded.
    pub rest: Vec<(String, String)>,
    /// The `vpn.secrets` names NetworkManager gave out; None when the caller may not read them or
    /// the profile is new.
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

/// The keys whose file the plugin's import writes when the imported file holds it inline.
const FILE_KEYS: [&str; 9] = [
    "ca",
    "cert",
    "key",
    "static-key",
    "ta",
    "tls-crypt",
    "tls-crypt-v2",
    "extra-certs",
    "crl-verify-file",
];

/// Where the import writes them, below `$XDG_DATA_HOME`.
const IMPORT_DIR: &str = "networkmanagement/certificates/nm-openvpn";

pub fn named_files(data: &HashMap<String, String>) -> BTreeSet<PathBuf> {
    FILE_KEYS.iter().filter_map(|k| data.get(*k)).map(PathBuf::from).collect()
}

/// This user's own regular files among `files` directly in [`IMPORT_DIR`]. Empty where a link
/// stands in for a folder of it: that may lead to files no import wrote.
pub fn imported_files(data_home: &Path, files: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let dir = data_home.join(IMPORT_DIR);
    let real = data_home.canonicalize().map(|home| home.join(IMPORT_DIR));
    if !real.is_ok_and(|real| dir.canonicalize().is_ok_and(|d| d == real)) {
        return BTreeSet::new();
    }
    let me = rustix::process::geteuid().as_raw();
    let own = |f: &&PathBuf| {
        f.parent() == Some(&*dir)
            && f.symlink_metadata().is_ok_and(|m| m.is_file() && m.uid() == me)
    };
    files.iter().filter(own).cloned().collect()
}

/// Deletes the [`imported_files`] of `files` for good, less those a path in `named` leads to.
/// Gives each that could not go, and why.
pub fn delete_files(
    data_home: &Path,
    files: &BTreeSet<PathBuf>,
    named: &[PathBuf],
) -> Vec<(PathBuf, String)> {
    let mut files = imported_files(data_home, files);
    files.retain(|f| !named.iter().any(|n| reprisefs::ops::same_file(n, f)));
    let refused = |f: PathBuf| {
        let e = std::fs::remove_file(&f).err()?;
        Some((f, reprisekit::ioerr::why(&e)))
    };
    files.into_iter().filter_map(refused).collect()
}

pub fn from_data(name: &str, data: &[(String, String)]) -> Config {
    let get =
        |k: &str| data.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
    Config {
        name: name.to_string(),
        gateway: get("remote"),
        auth: Auth::named(&get("connection-type")).unwrap_or_default(),
        user: get("username"),
        ca: get("ca"),
        cert: get("cert"),
        key: get("key"),
        static_key: get("static-key"),
        direction: DIRECTIONS
            .iter()
            .position(|d| *d == get("static-key-direction"))
            .map_or(0, |i| i + 1),
        local_ip: get("local-ip"),
        remote_ip: get("remote-ip"),
        rest: data.iter().filter(|(k, _)| !FORM_KEYS.contains(&k.as_str())).cloned().collect(),
        ..Config::default()
    }
}

/// A typed secret's flags become 0, so NetworkManager stores it, unless they leave it to an agent.
pub fn to_data(cfg: &Config) -> Vec<(String, String)> {
    let mut stored = secrets(cfg);
    stored.retain(|(k, _)| !cfg.asked(&format!("{k}-flags")));
    let stores = |flags_key: &str| {
        let secret = flags_key.strip_suffix("-flags").unwrap_or(flags_key);
        stored.iter().any(|(k, _)| k == secret)
    };
    let mut out: Vec<(String, String)> =
        cfg.rest.iter().filter(|(k, _)| !stores(k)).cloned().collect();
    let direction = (cfg.direction.checked_sub(1)).and_then(|i| DIRECTIONS.get(i));
    let fields = [
        ("connection-type", cfg.auth.name()),
        ("remote", cfg.gateway.trim()),
        ("username", cfg.user.trim()),
        ("ca", cfg.ca.trim()),
        ("cert", cfg.cert.trim()),
        ("key", cfg.key.trim()),
        ("static-key", cfg.static_key.trim()),
        ("static-key-direction", direction.copied().unwrap_or_default()),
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

/// The typed secrets by their `vpn.secrets` names. One the profile leaves to an agent goes only
/// when the agent keeps it (AGENT_OWNED): NetworkManager hands it to SaveSecrets.
pub fn secrets(cfg: &Config) -> Vec<(String, Psk)> {
    [("password", &cfg.password), ("cert-pass", &cfg.cert_pass)]
        .into_iter()
        .filter(|(k, s)| !s.is_empty() && !cfg.greyed(&format!("{k}-flags")))
        .map(|(k, s)| (k.to_string(), s.clone()))
        .collect()
}

impl Config {
    pub fn lacks_user(&self) -> bool {
        self.auth.user() && self.user.trim().is_empty()
    }

    fn flags(&self, flags_key: &str) -> Option<u32> {
        (self.rest.iter())
            .find(|(k, _)| k == flags_key)
            .and_then(|(_, v)| v.trim().parse::<u32>().ok())
    }

    /// Whether an agent is asked for the secret ([`crate::nm::AGENT_FLAGS`]).
    pub fn asked(&self, flags_key: &str) -> bool {
        self.flags(flags_key).is_some_and(|f| crate::nm::agent_flags(f) != 0)
    }

    /// An agent asks for the secret at each connect; one it keeps (AGENT_OWNED) can be typed anew.
    pub fn greyed(&self, flags_key: &str) -> bool {
        self.asked(flags_key) && self.flags(flags_key) != Some(crate::rules::AGENT_OWNED)
    }

    /// With `held` unread, a secret counts as saved when its flags are 0, as the sheet writes them
    /// for one it stores.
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
        (true, cfg.gateway.as_str(), "gateway", tr!("ovpn-need-gateway")),
        (a.user(), cfg.user.as_str(), "user", tr!("ovpn-need-user")),
        (a.ca(), cfg.ca.as_str(), "ca", tr!("ovpn-need-ca")),
        (a.certs(), cfg.cert.as_str(), "cert", tr!("ovpn-need-cert")),
        (a.certs(), cfg.key.as_str(), "key", tr!("ovpn-need-key")),
        (a == Auth::StaticKey, cfg.static_key.as_str(), "static", tr!("ovpn-need-static-key")),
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
        p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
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
        assert_eq!(to_data(&cfg), data, "an untouched form saves what it loaded");
    }

    #[test]
    fn only_an_imports_own_files_that_nothing_else_names_are_deleted() {
        use crate::testdir::TestDir;
        use reprisebus::testsession::TestDir as _;
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = TestDir::new();
        let (home, certs) = (dir.path(), dir.path().join(IMPORT_DIR));
        let set_up = || {
            let _ = std::fs::remove_dir_all(home.join("networkmanagement"));
            for name in ["work.pem", "sub/work.pem"] {
                certs.file(name, name);
            }
            home.file("me.key", "me.key");
            symlink(home.join("me.key"), certs.join("link.pem")).unwrap();
            symlink(certs.join("work.pem"), certs.join("alias.pem")).unwrap();
        };
        let there = || {
            [certs.join("work.pem"), certs.join("sub/work.pem"), certs.join("link.pem")]
                .iter()
                .chain([&home.join("me.key")])
                .filter(|f| f.symlink_metadata().is_ok())
                .count()
        };
        let run = |file: &str, named: &[&str]| {
            let named: Vec<PathBuf> = named.iter().map(|n| certs.join(n)).collect();
            delete_files(home, &BTreeSet::from([certs.join(file)]), &named)
        };
        let outside = home.join("me.key").display().to_string();
        for (file, named, goes) in [
            ("work.pem", &[][..], true),
            ("work.pem", &["1194", "sub/work.pem"], true),
            ("work.pem", &["work.pem"], false),
            ("work.pem", &["alias.pem"], false),
            ("work.pem", &["sub/../work.pem"], false),
            (&outside, &[], false),
            ("../../../me.key", &[], false),
            ("link.pem", &[], false),
            ("sub/work.pem", &[], false),
            ("sub", &[], false),
            ("gone.pem", &[], false),
        ] {
            set_up();
            assert_eq!(run(file, named), [], "{file}, named: {named:?}");
            assert_eq!(certs.join("work.pem").exists(), !goes, "{file}, named: {named:?}");
            assert_eq!(there(), if goes { 3 } else { 4 }, "{file}, named: {named:?}");
        }

        set_up();
        let writable = |mode| std::fs::set_permissions(&certs, PermissionsExt::from_mode(mode));
        writable(0o555).unwrap();
        let denied = vec![(certs.join("work.pem"), "Access is denied".to_string())];
        assert_eq!(run("work.pem", &[]), denied);
        writable(0o755).unwrap();

        std::fs::rename(&certs, home.join("keys")).unwrap();
        symlink(home.join("keys"), &certs).unwrap();
        assert_eq!(run("work.pem", &[]), []);
        assert!(certs.join("work.pem").exists(), "the folder is a link");
    }

    #[test]
    fn a_typed_password_is_a_secret_stored_where_its_flags_say() {
        for (loaded, saved) in [(None, "0"), (Some("1"), "1")] {
            let mut data = pairs(&[("connection-type", "password")]);
            data.extend(loaded.map(|f| pairs(&[("password-flags", f)])).unwrap_or_default());
            let mut cfg = from_data("Work", &data);
            cfg.password = Psk::new("hunter2");
            assert_eq!(
                to_data(&cfg),
                pairs(&[("connection-type", "password"), ("password-flags", saved)])
            );
            assert_eq!(secrets(&cfg), vec![("password".to_string(), Psk::new("hunter2"))]);
        }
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
    fn an_unknown_type_reads_as_tls_and_a_cleared_field_drops_its_key() {
        let mut cfg = from_data("Work", &pairs(&[("connection-type", "odd"), ("cert", "/a.crt")]));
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
