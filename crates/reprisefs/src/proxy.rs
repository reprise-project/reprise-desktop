//! The session proxy: `environment.d` variables the systemd user manager reads at login. Settings
//! writes the file and the compositor hands its variables to every program it starts.

use reprisekit::tr;
use std::io;
use std::path::{Path, PathBuf};

pub const FILE: &str = "60-reprise-proxy.conf";

/// Every variable the file may set; a change unsets the ones it stopped setting.
pub const NAMES: [&str; 11] = [
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "ftp_proxy",
    "FTP_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
    "auto_proxy",
];

/// What the ignore list holds before one was written.
pub const DEFAULT_IGNORE: &str = "localhost, 127.0.0.1, ::1";

pub fn path() -> PathBuf {
    reprisexdg::config_home().unwrap_or_default().join("environment.d").join(FILE)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    None,
    Manual,
    /// A proxy auto-config script, written as `auto_proxy`.
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Http,
    Https,
    Ftp,
    /// Written as `all_proxy`: what the other three leave unset goes through it.
    Socks,
}

impl Protocol {
    pub const ALL: [Protocol; 4] =
        [Protocol::Http, Protocol::Https, Protocol::Ftp, Protocol::Socks];

    pub fn label(self) -> &'static str {
        match self {
            Protocol::Http => "HTTP",
            Protocol::Https => "HTTPS",
            Protocol::Ftp => "FTP",
            Protocol::Socks => "SOCKS",
        }
    }

    /// The lowercase and uppercase names.
    fn names(self) -> [&'static str; 2] {
        let i = 2 * self as usize;
        [NAMES[i], NAMES[i + 1]]
    }

    /// The scheme a host typed without one gets.
    fn scheme(self) -> &'static str {
        match self {
            Protocol::Socks => "socks5://",
            _ => "http://",
        }
    }
}

/// A server as typed: `host` may carry a scheme and credentials, `port` is digits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub port: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    pub mode: Mode,
    /// In [`Protocol::ALL`] order.
    pub servers: [Server; 4],
    pub ignore: String,
    pub pac: String,
}

impl Default for Proxy {
    fn default() -> Proxy {
        Proxy {
            mode: Mode::None,
            servers: Default::default(),
            ignore: DEFAULT_IGNORE.into(),
            pac: String::new(),
        }
    }
}

/// Characters `environment.d` would expand or a shell-minded reader would split on.
fn unsafe_char(c: char) -> bool {
    c.is_whitespace() || c.is_control() || matches!(c, '$' | '\\' | '"' | '\'' | '`')
}

fn ignore_entries(ignore: &str) -> impl Iterator<Item = &str> {
    ignore.split(|c: char| c == ',' || c.is_whitespace()).filter(|e| !e.is_empty())
}

/// `host` without its scheme when it is `scheme`, a trailing slash, and the port off its end.
fn split(value: &str, scheme: &str) -> Server {
    let rest = value.strip_prefix(scheme).unwrap_or(value);
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    match rest.rsplit_once(':') {
        Some((host, port))
            if !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && !host.ends_with(':') =>
        {
            Server { host: host.into(), port: port.into() }
        }
        _ => Server { host: rest.into(), port: String::new() },
    }
}

impl Proxy {
    /// The variables the file sets, or what to tell the user is wrong.
    pub fn vars(&self) -> Result<Vec<(&'static str, String)>, String> {
        let mut out = Vec::new();
        match self.mode {
            Mode::None => {}
            Mode::Manual => {
                for (p, s) in Protocol::ALL.into_iter().zip(&self.servers) {
                    if let Some(url) = server_url(p, s)? {
                        for n in p.names() {
                            out.push((n, url.clone()));
                        }
                    }
                }
                if out.is_empty() {
                    return Err(tr!("proxy-no-server"));
                }
                if ignore_entries(&self.ignore).any(|e| e.chars().any(unsafe_char)) {
                    return Err(tr!("proxy-bad-ignore"));
                }
                let ignore: Vec<&str> = ignore_entries(&self.ignore).collect();
                if !ignore.is_empty() {
                    for n in ["no_proxy", "NO_PROXY"] {
                        out.push((n, ignore.join(",")));
                    }
                }
            }
            Mode::Auto => {
                let pac = self.pac.trim();
                if pac.is_empty() {
                    return Err(tr!("proxy-no-script"));
                }
                if pac.chars().any(unsafe_char) {
                    return Err(tr!("proxy-bad-script"));
                }
                if !pac.contains("://") {
                    return Err(tr!("proxy-bare-script"));
                }
                out.push(("auto_proxy", pac.into()));
            }
        }
        Ok(out)
    }

    /// What `vars` (as [`read`] gives them) stand for; fields they leave out keep their defaults.
    pub fn from_vars(vars: &[(String, String)]) -> Proxy {
        let get = |name: &str| {
            vars.iter().find(|(k, v)| k == name && !v.is_empty()).map(|(_, v)| v.as_str())
        };
        let mut proxy = Proxy::default();
        if let Some(pac) = get("auto_proxy") {
            proxy.mode = Mode::Auto;
            proxy.pac = pac.into();
            return proxy;
        }
        for (p, s) in Protocol::ALL.into_iter().zip(&mut proxy.servers) {
            if let Some(v) = p.names().into_iter().find_map(get) {
                *s = split(v, p.scheme());
                proxy.mode = Mode::Manual;
            }
        }
        if proxy.mode == Mode::Manual {
            proxy.ignore = ["no_proxy", "NO_PROXY"]
                .into_iter()
                .find_map(get)
                .map(|v| ignore_entries(v).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
        }
        proxy
    }
}

fn server_url(p: Protocol, s: &Server) -> Result<Option<String>, String> {
    let host = s.host.trim();
    let port = s.port.trim();
    if host.is_empty() {
        return Ok(None);
    }
    let label = p.label();
    if host.chars().any(unsafe_char) {
        return Err(tr!("proxy-bad-address", label = label));
    }
    let bare_v6 = host.parse::<std::net::Ipv6Addr>().is_ok();
    let bracketed = if bare_v6 { &format!("[{host}]") } else { host };
    let Server { host, port: typed_port } = split(bracketed, p.scheme());
    let port = if port.is_empty() { &typed_port } else { port };
    let name = host.split_once("://").map_or(&*host, |(_, rest)| rest);
    let name = name.rsplit_once('@').map_or(name, |(_, name)| name);
    let v6 = name.starts_with('[') && name.ends_with(']');
    if name.is_empty() || name.contains(['/', '?', '#']) || (name.contains(':') && !v6) {
        return Err(tr!("proxy-bad-host", label = label));
    }
    if !port.parse::<u16>().is_ok_and(|n| n > 0) {
        return Err(tr!("proxy-bad-port", label = label));
    }
    let scheme = if host.contains("://") { "" } else { p.scheme() };
    Ok(Some(format!("{scheme}{host}:{port}")))
}

/// `KEY=VALUE` lines of the file's own variables ([`NAMES`]); comments and others are skipped, and
/// a value with a control character: no program starts with a NUL in its environment.
pub fn parse(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .filter(|(k, v)| NAMES.contains(&k.trim()) && !v.trim().contains(char::is_control))
        .map(|(k, v)| (k.trim().into(), v.trim().into()))
        .collect()
}

/// The file's variables; none when it is missing or unreadable.
pub fn read(path: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default()
}

pub fn text(vars: &[(&str, String)]) -> String {
    let mut out = String::from("# Reprise Settings > Network writes this file.\n");
    for (k, v) in vars {
        out.push_str(&format!("{k}={v}\n"));
    }
    out
}

/// Readable by its owner only, as a proxy URL may carry a password; no `vars` removes the file.
pub fn write(path: &Path, vars: &[(&str, String)]) -> io::Result<()> {
    if vars.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
    }
    crate::ops::write_private(path, text(vars).as_bytes())
}

/// What the user manager's environment changes by. No `Debug`, so its values never reach a log.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Change {
    pub set: Vec<String>,
    pub unset: Vec<String>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.unset.is_empty()
    }

    /// The names it sets and unsets, without their values.
    pub fn names(&self) -> Vec<&str> {
        let set = self.set.iter().map(|a| a.split_once('=').map_or(a.as_str(), |(k, _)| k));
        set.chain(self.unset.iter().map(String::as_str)).collect()
    }
}

/// From `old` to `new`: sets what `new` sets, unsets what only `old` set.
pub fn change(old: &[(String, String)], new: &[(&str, String)]) -> Change {
    Change {
        set: new.iter().map(|(k, v)| format!("{k}={v}")).collect(),
        unset: NAMES
            .into_iter()
            .filter(|n| old.iter().any(|(k, _)| k == n) && !new.iter().any(|(k, _)| k == n))
            .map(String::from)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manual(servers: [(&str, &str); 4], ignore: &str) -> Proxy {
        Proxy {
            mode: Mode::Manual,
            servers: servers.map(|(h, p)| Server { host: h.into(), port: p.into() }),
            ignore: ignore.into(),
            pac: String::new(),
        }
    }

    fn owned(vars: &[(&str, String)]) -> Vec<(String, String)> {
        vars.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn manual_servers_set_both_cases_and_the_ignore_list() {
        let p = manual(
            [("proxy.lan", "3128"), ("https://secure.lan", "443"), ("", ""), ("socks.lan", "1080")],
            "localhost,  127.0.0.1 ,::1",
        );
        let vars = p.vars().unwrap();
        let want = [
            ("http_proxy", "http://proxy.lan:3128"),
            ("HTTP_PROXY", "http://proxy.lan:3128"),
            ("https_proxy", "https://secure.lan:443"),
            ("HTTPS_PROXY", "https://secure.lan:443"),
            ("all_proxy", "socks5://socks.lan:1080"),
            ("ALL_PROXY", "socks5://socks.lan:1080"),
            ("no_proxy", "localhost,127.0.0.1,::1"),
            ("NO_PROXY", "localhost,127.0.0.1,::1"),
        ];
        assert_eq!(
            vars,
            want.map(|(k, v)| (k, v.to_string())).to_vec(),
            "an unset FTP proxy writes nothing"
        );
    }

    #[test]
    fn a_written_proxy_reads_back_as_typed() {
        let p = manual(
            [
                ("user@proxy.lan", "3128"),
                ("https://secure.lan", "443"),
                ("[fd00::1]", "21"),
                ("socks.lan", "1080"),
            ],
            "localhost, .corp",
        );
        let file = parse(&text(&p.vars().unwrap()));
        assert_eq!(Proxy::from_vars(&file), p);
        let auto =
            Proxy { mode: Mode::Auto, pac: "http://wpad.lan/wpad.dat".into(), ..Proxy::default() };
        assert_eq!(Proxy::from_vars(&parse(&text(&auto.vars().unwrap()))), auto);
        assert_eq!(Proxy::from_vars(&[]), Proxy::default(), "no file: no proxy");
    }

    #[test]
    fn an_address_with_a_slash_a_port_or_a_path_gives_one_clean_url_or_is_refused() {
        for (host, port, want) in [
            ("proxy.lan:8080", "", Some("http://proxy.lan:8080")),
            ("proxy.lan:8080", "3128", Some("http://proxy.lan:3128")),
            ("http://proxy.lan/", "3128", Some("http://proxy.lan:3128")),
            ("https://proxy.lan:3128/", "", Some("https://proxy.lan:3128")),
            ("fd00::1", "3128", Some("http://[fd00::1]:3128")),
            ("[2001:db8::5:1]:8080", "", Some("http://[2001:db8::5:1]:8080")),
            ("user:pass@proxy.lan", "3128", Some("http://user:pass@proxy.lan:3128")),
            ("proxy.lan/path", "3128", None),
            ("proxy.lan:80:81", "3128", None),
            ("http://", "3128", None),
        ] {
            let got = manual([(host, port), ("", ""), ("", ""), ("", "")], "").vars();
            let both = |url: &str| ["http_proxy", "HTTP_PROXY"].map(|n| (n, url.into())).to_vec();
            assert_eq!(got.ok(), want.map(both), "{host} with {port:?}");
        }
    }

    #[test]
    fn wrong_fields_say_what_is_wrong() {
        let err = |servers, ignore| manual(servers, ignore).vars().unwrap_err();
        let none = ("", "");
        assert_eq!(err([none; 4], ""), "Type the address of at least one proxy server.");
        assert_eq!(
            err([none, ("secure.lan", ""), none, none], ""),
            "Type the HTTPS proxy's port, a number from 1 to 65535."
        );
        assert_eq!(
            err([("proxy.lan", "70000"), none, none, none], ""),
            "Type the HTTP proxy's port, a number from 1 to 65535."
        );
        assert_eq!(
            err([none, none, none, ("$HOST", "1080")], ""),
            "The SOCKS proxy's address can't hold spaces, quotes, $ or \\."
        );
        assert_eq!(
            err([("proxy.lan/path", "3128"), none, none, none], ""),
            "Type the HTTP proxy's address alone, like proxy.example.com. Its port goes into the Port box."
        );
        assert_eq!(
            err([("proxy.lan", "3128"), none, none, none], "a,\"b\""),
            "The ignored hosts can't hold quotes, $ or \\."
        );
        let auto =
            |pac: &str| Proxy { mode: Mode::Auto, pac: pac.into(), ..Proxy::default() }.vars();
        assert!(auto("").is_err());
        assert!(auto("wpad.lan/wpad.dat").is_err(), "a scheme is required");
        assert_eq!(
            auto("file:///etc/proxy.pac").unwrap(),
            vec![("auto_proxy", "file:///etc/proxy.pac".to_string())]
        );
    }

    #[test]
    fn the_manager_sets_the_new_and_unsets_what_only_the_old_file_set() {
        let old = owned(&manual([("a", "1"), ("b", "2"), ("", ""), ("", "")], "x").vars().unwrap());
        let new = manual([("a", "1"), ("", ""), ("", ""), ("", "")], "").vars().unwrap();
        let c = change(&old, &new);
        assert_eq!(c.set, ["http_proxy=http://a:1", "HTTP_PROXY=http://a:1"]);
        assert_eq!(c.unset, ["https_proxy", "HTTPS_PROXY", "no_proxy", "NO_PROXY"]);
        let none = change(&old, &[]);
        assert!(none.set.is_empty());
        assert_eq!(
            none.unset[..2],
            ["http_proxy", "HTTP_PROXY"],
            "No proxy unsets every variable the file had"
        );
        assert!(change(&[], &[]).is_empty());
    }

    #[test]
    fn a_change_names_its_variables_without_their_values() {
        let old = vec![("ftp_proxy".to_string(), "http://u:pw@f:1".to_string())];
        let c = change(&old, &[("http_proxy", "http://u:pw@p:1".into())]);
        assert_eq!(c.names(), ["http_proxy", "ftp_proxy"]);
    }

    #[test]
    fn write_removes_the_file_for_no_proxy_and_parse_skips_strangers() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("environment.d").join(FILE);
        write(&path, &[("http_proxy", "http://a:1".into())]).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600, "only its owner reads it");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write(&path, &[("http_proxy", "http://a:1".into())]).unwrap();
        assert_eq!(mode(&path), 0o600, "a file once readable by others is not kept so");
        assert_eq!(read(&path), vec![("http_proxy".into(), "http://a:1".into())]);
        write(&path, &[]).unwrap();
        assert!(!path.exists());
        write(&path, &[]).unwrap();
        assert_eq!(
            parse("# c\nPATH=/bin\n no_proxy = a,b \nhttp_proxy=http://a:1\0\0"),
            vec![("no_proxy".into(), "a,b".into())]
        );
    }
}
