//! The print server the account's programs use, picked as libcups picks it.

use std::path::{Path, PathBuf};

const SOCKET: &str = "/run/cups/cups.sock";
const LOCAL: &str = "localhost:631";
/// Other names of this computer's cupsd, which knows who asks only over its socket.
const HERE: [&str; 7] = [
    "localhost",
    LOCAL,
    "127.0.0.1",
    "127.0.0.1:631",
    "[::1]",
    "[::1]:631",
    "/var/run/cups/cups.sock",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    Socket(PathBuf),
    /// `host:port`.
    Tcp(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub at: Address,
    /// This computer's own cupsd. Any other socket may be forwarded from another computer, as may
    /// a port that is not root's to open.
    pub own: bool,
    /// It takes encrypted connections alone.
    pub encrypted: bool,
}

impl Server {
    pub fn find() -> Server {
        let encryption = setting(var("CUPS_ENCRYPTION").as_deref(), "Encryption", &confs());
        Server::of(named().as_deref(), encryption.as_deref())
    }

    /// `named` is a socket path or `host[:port]`, nothing for this computer's cupsd.
    pub fn of(named: Option<&str>, encryption: Option<&str>) -> Server {
        let at = match named {
            Some(p) if p.starts_with('/') => Address::Socket(p.into()),
            Some(host) if host.contains(':') => Address::Tcp(host.into()),
            Some(host) => Address::Tcp(format!("{host}:631")),
            None if Path::new(SOCKET).exists() => Address::Socket(SOCKET.into()),
            None => Address::Tcp(LOCAL.into()),
        };
        let wants = |v: &str| ["required", "always"].iter().any(|w| v.eq_ignore_ascii_case(w));
        let (own, encrypted) = match &at {
            Address::Socket(p) => (p == Path::new(SOCKET), false),
            // libcups speaks TLS to the https port whatever `Encryption` says.
            Address::Tcp(a) => (a == LOCAL, encryption.is_some_and(wants) || a.ends_with(":443")),
        };
        Server { at, own, encrypted }
    }

    /// This computer's cupsd is one server at its socket and, while that is away, at its port.
    pub fn same(&self, other: &Server) -> bool {
        self.own && other.own || self.at == other.at
    }
}

/// Where cupsd's socket is or will be made; `None` when the server set up is a host.
pub fn socket_path() -> Option<PathBuf> {
    match named() {
        Some(p) => p.starts_with('/').then(|| p.into()),
        None => Some(SOCKET.into()),
    }
}

fn named() -> Option<String> {
    name_in(var("CUPS_SERVER").as_deref(), &confs())
}

/// None for this computer's cupsd.
fn name_in(var: Option<&str>, confs: &str) -> Option<String> {
    let name = setting(var, "ServerName", confs)?;
    // The HTTP version libcups takes behind a host's name: `print.lan/version=1.1`.
    let host = name.split_once("/version=").map_or(name.as_str(), |(host, _)| host);
    (!host.is_empty() && !HERE.contains(&host)).then(|| host.into())
}

/// client.conf, the account's own behind the system's.
fn confs() -> String {
    let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(".cups"));
    let confs: Vec<String> = ([Path::new("/etc/cups").to_path_buf()].into_iter().chain(home))
        .filter_map(|dir| std::fs::read(dir.join("client.conf")).ok())
        .map(|text| String::from_utf8_lossy(&text).into_owned())
        .collect();
    confs.join("\n")
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// `var`, an empty one too, wins over the last `key` in `confs`.
fn setting(var: Option<&str>, key: &str, confs: &str) -> Option<String> {
    let mut set = confs.lines().filter_map(|l| {
        let (k, value) = l.split('#').next()?.trim().split_once(char::is_whitespace)?;
        k.eq_ignore_ascii_case(key).then_some(value)
    });
    var.or_else(|| set.next_back()).map(|v| v.trim().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_even_empty_then_the_last_line_of_client_conf() {
        let system = "# ServerName old.lan\nServerName print.lan:8631 # the office\n";
        let own = format!("{system}Encryption IfRequested\n\tservername /run/own.sock\n");
        for (var, confs, want) in [
            (None, "", None),
            (None, "ServerName\nServerNames x\n", None),
            (None, system, Some("print.lan:8631")),
            (None, &own, Some("/run/own.sock")),
            (Some(""), system, Some("")),
            (Some("desk.lan "), &own, Some("desk.lan")),
        ] {
            let got = setting(var, "ServerName", confs);
            assert_eq!(got.as_deref(), want, "{var:?} over {confs:?}");
        }
        assert_eq!(setting(None, "Encryption", &own).as_deref(), Some("IfRequested"));
    }

    #[test]
    fn a_named_host_has_a_port_and_loses_its_http_version() {
        for (named, want) in [
            ("ServerName print.lan/version=1.1", Some("print.lan")),
            ("ServerName /run/own.sock", Some("/run/own.sock")),
            ("ServerName localhost:8631", Some("localhost:8631")),
            ("ServerName localhost", None),
            ("ServerName 127.0.0.1:631", None),
            ("", None),
        ] {
            assert_eq!(name_in(None, named).as_deref(), want);
        }
        assert_eq!(name_in(Some(""), "ServerName print.lan"), None, "this computer's");
        let at = |named| Server::of(Some(named), None).at;
        assert_eq!(at("print.lan"), Address::Tcp("print.lan:631".into()));
        assert_eq!(at("print.lan:8631"), Address::Tcp("print.lan:8631".into()));
        assert_eq!(at("/tmp/c.sock"), Address::Socket("/tmp/c.sock".into()));
    }

    #[test]
    fn only_cupsds_own_socket_and_port_are_this_computers() {
        for (named, own) in [
            (None, true),
            (Some(SOCKET), true),
            (Some("localhost"), true),
            (Some("/run/user/1000/office.sock"), false),
            (Some("localhost:8631"), false),
            (Some("print.lan"), false),
        ] {
            assert_eq!(Server::of(named, None).own, own, "{named:?}");
        }
    }

    #[test]
    fn a_server_is_another_one_by_its_address_but_for_this_computers() {
        for (was, now, same) in [
            (SOCKET, "localhost", true),
            (SOCKET, "print.lan", false),
            ("localhost", "/run/user/1000/office.sock", false),
            ("print.lan", "print.lan:631", true),
            ("print.lan", "print.lan:8631", false),
        ] {
            let of = |named| Server::of(Some(named), None);
            assert_eq!(of(was).same(&of(now)), same, "{was} then {now}");
        }
    }

    #[test]
    fn a_host_is_encrypted_when_client_conf_says_so_or_by_its_port() {
        for (named, encryption, encrypted) in [
            ("print.lan", None, false),
            ("print.lan", Some("IfRequested"), false),
            ("print.lan", Some("Never"), false),
            ("print.lan", Some("required"), true),
            ("print.lan", Some("Always"), true),
            ("print.lan:443", None, true),
            (SOCKET, Some("Required"), false),
        ] {
            let got = Server::of(Some(named), encryption).encrypted;
            assert_eq!(got, encrypted, "{named} {encryption:?}");
        }
    }
}
