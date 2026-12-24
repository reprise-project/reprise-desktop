//! The Network place's listings: gvfs's `network:///` and Avahi's SMB and SFTP servers, or an SMB
//! server's shares through `gio list`. Each call blocks for seconds, so it runs off the loop.

use std::collections::{BTreeSet, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use reprisebus::avahi::{self, IPV4, Service};
use zbus::Connection;

use super::{Address, GIO_WAIT, Problem, run_gio};

pub const ROOT: &str = "network:///";
/// How long Avahi gets to browse and resolve what it has seen, and the system then to resolve the
/// servers' names.
const AVAHI_BUDGET: Duration = Duration::from_secs(3);
/// What of [`AVAHI_BUDGET`] is left for the names.
const NAMES_WAIT: Duration = Duration::from_secs(1);
/// The most names looked up, each on a thread of its own.
const NAMES_MOST: usize = 64;
const TYPES: [&str; 2] = ["_smb._tcp", "_sftp-ssh._tcp"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An SMB server or workgroup, which lists its shares.
    Server,
    /// Opens as a folder once mounted.
    Share,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub uri: String,
    pub kind: Kind,
}

impl Kind {
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Server => "network-server",
            Kind::Share => "folder-remote",
        }
    }

    fn of(uri: &str) -> Kind {
        match Address::parse(uri) {
            Some(a) if a.is_server() => Kind::Server,
            None if uri.starts_with("smb:///") => Kind::Server,
            _ => Kind::Share,
        }
    }
}

/// What is not installed, so [`ROOT`] lists fewer servers than there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    Gvfs,
    /// gvfs is there without its SMB backend.
    Smb,
}

/// What `uri` holds: [`ROOT`]'s servers with what finding them misses, or a mounted SMB server's
/// shares. Sorted by name.
pub fn list(uri: &str) -> Result<(Vec<Entry>, Option<Missing>), Problem> {
    let mut missing = None;
    let mut out = if uri == ROOT {
        let avahi = std::thread::spawn(avahi);
        let listed = run_gio(
            &["list", "-l", "-d", "-a", "standard::target-uri", ROOT],
            GIO_WAIT,
        )
        .map(|o| parse_list(&o));
        missing = match listed.as_ref().err().cloned().map(without_gvfs) {
            Some(Problem::NoGio) => Some(Missing::Gvfs),
            Some(_) => None,
            None => reprisebus::wait(without_smb()).then_some(Missing::Smb),
        };
        let mut found = listed.unwrap_or_default();
        for e in avahi.join().unwrap_or_default() {
            if !found.iter().any(|f| f.uri == e.uri) {
                found.push(e);
            }
        }
        found
    } else {
        parse_list(&run_gio(
            &["list", "-l", "-d", "-a", "standard::target-uri", "--", uri],
            GIO_WAIT,
        )?)
    };
    out.sort_by_key(|e| e.name.to_lowercase());
    Ok((out, missing))
}

/// Whether the gvfs that just listed [`ROOT`] says it has no SMB backend.
async fn without_smb() -> bool {
    let Ok(conn) = reprisebus::session() else {
        return false;
    };
    let path = super::TRACKER_PATH;
    let reply = (conn.call_method(
        Some(super::DAEMON),
        path,
        Some(super::TRACKER),
        "ListMountableInfo",
        &(),
    ))
    .await;
    match reply.and_then(|m| m.body().deserialize::<Vec<Mountable>>()) {
        Ok(kinds) => lacks_smb(&kinds),
        Err(e) => {
            log::info!("no list of gvfs's backends ({e})");
            false
        }
    }
}

/// `ListMountableInfo`'s item: `(type, scheme, scheme_aliases, default_port, host_is_inet)`.
type Mountable = (String, String, Vec<String>, i32, bool);

fn lacks_smb(kinds: &[Mountable]) -> bool {
    !kinds.is_empty() && !kinds.iter().any(|k| k.0.starts_with("smb"))
}

/// gio without gvfs knows no `network` address, which it words as an operation not supported.
fn without_gvfs(p: Problem) -> Problem {
    match p {
        Problem::Other(why) if why.ends_with("not supported") => Problem::NoGio,
        p => p,
    }
}

/// `gio list -l -d -a standard::target-uri`'s lines: `name\tsize\t(type)\tattributes`.
fn parse_list(out: &str) -> Vec<Entry> {
    out.lines()
        .filter_map(|line| {
            let mut cols = line.splitn(4, '\t');
            let name = cols.next()?.to_string();
            let attrs = cols.nth(2)?;
            let at = attrs.find("standard::target-uri=")? + "standard::target-uri=".len();
            let uri = attrs[at..].split(" standard::").next()?.trim().to_string();
            (!uri.is_empty() && !name.is_empty()).then(|| Entry {
                kind: Kind::of(&uri),
                name,
                uri,
            })
        })
        .collect()
}

/// Over IPv4, by their announced names. Empty without Avahi.
fn avahi() -> Vec<Entry> {
    avahi::with_system_bus(AVAHI_BUDGET, async |conn, deadline| {
        avahi_on(conn, deadline, super::mount::addresses).await
    })
}

async fn avahi_on(
    conn: &Connection,
    deadline: Instant,
    resolve: impl Fn(&str) -> Vec<IpAddr> + Clone + Send + 'static,
) -> Vec<Entry> {
    let found = avahi::browse_on(conn, &TYPES, IPV4, deadline - NAMES_WAIT).await;
    entries(&found, &named(&found, deadline, resolve))
}

/// The host names among `found` that `resolve` gives their server's address by `deadline`. A
/// password is kept under the name an entry has, and the address can be another machine's next.
fn named(
    found: &[Service],
    deadline: Instant,
    resolve: impl Fn(&str) -> Vec<IpAddr> + Clone + Send + 'static,
) -> HashSet<(String, String)> {
    // Any machine on the network can announce any text as its name.
    let plain = |host: &str| {
        let ok = |c: char| c.is_ascii_alphanumeric() || "-._".contains(c);
        host.starts_with(|c: char| c.is_ascii_alphanumeric()) && host.chars().all(ok)
    };
    let hosts: BTreeSet<&str> = (found.iter().map(|s| s.host.as_str()))
        .filter(|h| plain(h))
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    for host in hosts.into_iter().take(NAMES_MOST) {
        let (tx, resolve, host) = (tx.clone(), resolve.clone(), host.to_string());
        let _ = std::thread::Builder::new()
            .name("resolve".into())
            .spawn(move || {
                let at = resolve(&host);
                tx.send((host, at))
            });
    }
    drop(tx);
    let answers = std::iter::from_fn(|| {
        let left = deadline.saturating_duration_since(Instant::now());
        rx.recv_timeout(left).ok()
    });
    answers
        .flat_map(|(host, at)| at.into_iter().map(move |ip| (host.clone(), ip.to_string())))
        .collect()
}

/// Each resolved service as an entry, one per URI: by its host name where `named` has that with its
/// IPv4 address, else by the address.
fn entries(found: &[Service], named: &HashSet<(String, String)>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for s in found {
        let (scheme, default) = match s.kind.as_str() {
            "_sftp-ssh._tcp" => ("sftp", 22),
            _ => ("smb", 445),
        };
        let port = if s.port != default {
            format!(":{}", s.port)
        } else {
            String::new()
        };
        let host = match named.contains(&(s.host.clone(), s.address.clone())) {
            true => &s.host,
            false => &s.address,
        };
        let uri = format!("{scheme}://{host}{port}/");
        if !out.iter().any(|e| e.uri == uri) {
            out.push(Entry {
                name: s.name.clone(),
                kind: Kind::of(&uri),
                uri,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_network_address_gio_does_not_support_means_no_gvfs() {
        let says = |text| without_gvfs(Problem::of_gio(text));
        assert_eq!(
            says("gio: network:///: Operation not supported\n"),
            Problem::NoGio
        );
        let other = Problem::Other("Input/output error".into());
        assert_eq!(says("gio: network:///: Input/output error\n"), other);
    }

    #[test]
    fn gvfs_without_an_smb_backend_is_told_from_one_that_lists_none() {
        let kinds = |names: &[&str]| -> Vec<Mountable> {
            let kind = |n: &&str| (n.to_string(), n.to_string(), Vec::new(), 0, true);
            names.iter().map(kind).collect()
        };
        assert!(lacks_smb(&kinds(&["sftp", "network"])));
        assert!(!lacks_smb(&kinds(&["sftp", "smb-share", "smb-browse"])));
        assert!(!lacks_smb(&[]), "nothing known");
    }

    #[test]
    fn a_server_is_listed_by_a_name_that_resolves_to_it_and_silent_ones_end_at_the_deadline() {
        use reprisebus::avahi::fake::{Announced, Daemon};
        use reprisebus::testbus;
        let Some(bus) = testbus::bus() else {
            return;
        };
        let silent = (0..100).map(|i| Announced {
            kind: TYPES[i % 2],
            name: format!("Asleep {i}"),
            at: None,
        });
        let nas = Announced {
            kind: "_smb._tcp",
            name: "NAS".into(),
            at: Some(("10.0.0.5", 445)),
        };
        let pi = Announced {
            kind: "_sftp-ssh._tcp",
            name: "Pi".into(),
            at: Some(("10.0.0.6", 2222)),
        };
        let bad = Announced {
            kind: "_smb._tcp",
            name: "a/b@evil".into(),
            at: Some(("10.0.0.7", 445)),
        };
        let (_hold, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        let resolve = move |host: &str| -> Vec<IpAddr> {
            match host {
                "nas.local" => vec!["fe80::5".parse().unwrap(), "10.0.0.5".parse().unwrap()],
                "other.local" => vec!["10.0.0.99".parse().unwrap()],
                "pi.local" => {
                    let _ = reprisebus::mutex::lock(&wait).recv();
                    vec!["10.0.0.6".parse().unwrap()]
                }
                _ => vec!["10.0.0.7".parse().unwrap()],
            }
        };
        let other = Announced {
            kind: "_smb._tcp",
            name: "Other".into(),
            at: Some(("10.0.0.8", 445)),
        };
        let budget = NAMES_WAIT + Duration::from_millis(1500);
        let (got, took) = zbus::block_on(async {
            let avahi = testbus::connect(&bus.1).await;
            let found = [nas, pi, other, bad].into_iter().chain(silent);
            Daemon::serve(&avahi, found.collect()).await;
            let me = testbus::connect(&bus.1).await;
            let start = Instant::now();
            let got = avahi_on(&me, start + budget, resolve).await;
            (got, start.elapsed())
        });
        let mut uris: Vec<&str> = got.iter().map(|e| e.uri.as_str()).collect();
        uris.sort_unstable();
        assert_eq!(
            uris,
            [
                "sftp://10.0.0.6:2222/",
                "smb://10.0.0.7/",
                "smb://10.0.0.8/",
                "smb://nas.local/"
            ],
            "by number: a name that never resolves, one no host has, another machine's"
        );
        assert!(
            took < budget + Duration::from_millis(400),
            "100 names that never resolve end with the budget: {took:?}"
        );
    }

    #[test]
    fn gio_list_lines_give_each_entry_its_name_target_and_kind() {
        let out = "public\t0\t(mountable)\tstandard::name=public standard::target-uri=smb://nas/public\n\
                   my files\t0\t(mountable)\tstandard::target-uri=smb://nas/my%20files standard::name=my files\n\
                   Local Network\t0\t(shortcut)\tstandard::name=smb-root standard::target-uri=smb:///\n\
                   files on box\t0\t(shortcut)\tstandard::target-uri=sftp://box/\n\
                   no target\t0\t(directory)\tstandard::name=x\n";
        let got = parse_list(out);
        let want = [
            ("public", "smb://nas/public", Kind::Share),
            ("my files", "smb://nas/my%20files", Kind::Share),
            ("Local Network", "smb:///", Kind::Server),
            ("files on box", "sftp://box/", Kind::Share),
        ];
        assert_eq!(got.len(), want.len());
        for (e, (name, uri, kind)) in got.iter().zip(want) {
            assert_eq!((e.name.as_str(), e.uri.as_str(), e.kind), (name, uri, kind));
        }
    }
}
