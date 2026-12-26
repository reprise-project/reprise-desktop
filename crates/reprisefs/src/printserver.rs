//! The print server the account's programs use, picked as libcups picks it.

use std::path::Path;

/// `CUPS_SERVER`, else the last `ServerName` of `client.conf`, the account's own file read after
/// the system's: a socket path or `host[:port]`. `None` for this computer's cupsd.
pub fn named() -> Option<String> {
    let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(".cups"));
    let confs: Vec<String> = ([Path::new("/etc/cups").to_path_buf()].into_iter().chain(home))
        .filter_map(|dir| std::fs::read(dir.join("client.conf")).ok())
        .map(|text| String::from_utf8_lossy(&text).into_owned())
        .collect();
    named_in(std::env::var("CUPS_SERVER").ok().as_deref(), &confs.join("\n"))
}

fn named_in(var: Option<&str>, confs: &str) -> Option<String> {
    let mut set = confs.lines().filter_map(|l| {
        let (key, value) = l.split('#').next()?.trim().split_once(char::is_whitespace)?;
        key.eq_ignore_ascii_case("ServerName").then(|| value.trim())
    });
    let name = var.map(str::trim).filter(|v| !v.is_empty()).or_else(|| set.next_back())?;
    // The HTTP version libcups takes behind a host's name: `print.lan/version=1.1`.
    Some(name.split_once("/version=").map_or(name, |(host, _)| host).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_then_the_last_server_name_of_client_conf() {
        let system = "# ServerName old.lan\nServerName print.lan:8631 # the office\n";
        let own = format!("{system}Encryption IfRequested\n\tservername /run/own.sock\n");
        for (var, confs, want) in [
            (None, "", None),
            (None, "ServerName\nServerNames x\n", None),
            (Some("  "), "", None),
            (None, system, Some("print.lan:8631")),
            (None, &own, Some("/run/own.sock")),
            (Some(" "), system, Some("print.lan:8631")),
            (Some("desk.lan"), &own, Some("desk.lan")),
            (None, "ServerName print.lan/version=1.1", Some("print.lan")),
            (Some("print.lan:631/version=1.1"), "", Some("print.lan:631")),
        ] {
            assert_eq!(named_in(var, confs).as_deref(), want, "{var:?} {confs:?}");
        }
    }
}
