//! The PackageKit side: distribution updates on the system bus. Every request is a transaction (`CreateTransaction`, a method on the object, answers as signals until `Finished`). Refreshing and listing need no password; installing asks polkit, which reprise-polkit prompts for.

use reprisekit::tr;
use std::collections::HashMap;
use std::time::Duration;

use futures_util::future::{Either, select};
use futures_util::stream::StreamExt;
use reprisebus::Signal;
use zbus::Connection;
use zbus::{OwnedObjectPath, OwnedVariant};

use crate::guard;
use crate::model::{Kind, Origin, Restart, Update, split_package_id};

pub const NAME: &str = "org.freedesktop.PackageKit";
pub const PATH: &str = "/org/freedesktop/PackageKit";
pub const IFACE: &str = "org.freedesktop.PackageKit";
const TX_IFACE: &str = "org.freedesktop.PackageKit.Transaction";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// `PK_FILTER_ENUM_NONE`'s bit: no filter.
const FILTER_NONE: u64 = 1 << 1;
/// `PK_FILTER_ENUM_INSTALLED`'s bit.
const FILTER_INSTALLED: u64 = 1 << 2;
/// `PK_TRANSACTION_FLAG_ENUM_ONLY_TRUSTED`'s bit: signed packages only.
const ONLY_TRUSTED: u64 = 1 << 1;
/// `PK_TRANSACTION_FLAG_ENUM_SIMULATE`'s bit: say what would change, change nothing.
const SIMULATE: u64 = 1 << 2;
/// `PK_TRANSACTION_FLAG_ENUM_ALLOW_REINSTALL`'s bit.
const ALLOW_REINSTALL: u64 = 1 << 4;
/// `PK_TRANSACTION_FLAG_ENUM_ALLOW_DOWNGRADE`'s bit.
const ALLOW_DOWNGRADE: u64 = 1 << 6;

const EXIT_SUCCESS: u32 = 1;
const EXIT_CANCELLED: u32 = 3;

/// `PK_ERROR_ENUM_NOT_AUTHORIZED`: polkit said no, for a dismissed prompt and
/// a refused password alike.
const ERROR_NOT_AUTHORIZED: u32 = 48;
/// `PK_ERROR_ENUM_CANNOT_REMOVE_SYSTEM_PACKAGE`: the backend holds the package (pacman's HoldPkg,
/// apt's essential ones).
const ERROR_SYSTEM_PACKAGE: u32 = 20;

const STATUS_REMOVE: u32 = 6;
const STATUS_DOWNLOAD: u32 = 8;
const STATUS_INSTALL: u32 = 9;
const STATUS_UPDATE: u32 = 10;

/// `Percentage` while PackageKit cannot tell.
const PERCENT_UNKNOWN: u32 = 101;

/// How long a transaction that cannot prompt runs before it is cancelled, so a wedged daemon
/// does not hold the worker for the rest of the session.
const UNATTENDED_LIMIT: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No PackageKit on this system: not an error, just nothing to ask.
    Unavailable,
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    /// The backend will not remove a package the system holds; the text names it.
    SystemPackage(String),
    Failed(String),
}

pub type Progress<'a> = &'a mut dyn FnMut(Option<f64>, Option<String>);

/// What a transaction says about itself besides its progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tx {
    /// Its object path, which [`cancel`] takes.
    Created(String),
    /// Whether it can be cancelled now (`AllowCancel`).
    Cancellable(bool),
}

pub type Watch<'a> = &'a mut dyn FnMut(Tx);

#[derive(Debug, Default)]
struct Said {
    packages: Vec<(u32, String, String)>,
    restart: Restart,
    /// The `size` of each `Details`, in bytes.
    sizes: Vec<u64>,
}

enum Request {
    Refresh,
    GetUpdates,
    Update(Vec<String>),
    /// The installed package that owns this file.
    SearchFile(String),
    /// The installed packages of this name.
    Resolve(String),
    GetDetails(Vec<String>),
    /// Remove these packages and any that need them.
    Remove {
        ids: Vec<String>,
        simulate: bool,
    },
    InstallFiles {
        files: Vec<String>,
        simulate: bool,
        /// The same or a newer version is installed, and the user agreed to replace it.
        replace: bool,
    },
}

/// `InstallFiles`' transaction flags.
fn install_files_flags(simulate: bool, replace: bool) -> u64 {
    let simulate = if simulate { SIMULATE } else { 0 };
    let replace = if replace {
        ALLOW_REINSTALL | ALLOW_DOWNGRADE
    } else {
        0
    };
    simulate | replace
}

/// The update kind `Package`'s `info` gives. Since PackageKit 1.2.6 the low 16 bits are the info and the high ones a severity; None for a row that is no installable update.
fn kind(info: u32) -> Option<Kind> {
    Some(match info & 0xffff {
        3 => Kind::Low,
        4 => Kind::Enhancement,
        6 => Kind::Bugfix,
        7 | 26 => Kind::Important,
        8 => Kind::Security,
        0 | 2 | 5 => Kind::Normal,
        _ => return None,
    })
}

fn restart(kind: u32) -> Restart {
    match kind {
        3 | 5 => Restart::Session,
        4 | 6 => Restart::System,
        _ => Restart::None,
    }
}

fn step(status: u32, package_id: &str) -> Option<String> {
    let (name, _) = split_package_id(package_id);
    match status {
        STATUS_DOWNLOAD => Some(tr!("step-download", name = name)),
        STATUS_INSTALL | STATUS_UPDATE => Some(tr!("step-install", name = name)),
        STATUS_REMOVE => Some(tr!("step-remove", name = name)),
        _ => None,
    }
}

/// Whether a transaction in `status` works on its packages: its percentage then measures that
/// work, not the dependency resolve before it.
fn stepping(status: u32) -> bool {
    matches!(
        status,
        STATUS_REMOVE | STATUS_DOWNLOAD | STATUS_INSTALL | STATUS_UPDATE
    )
}

/// `SearchFiles`' and `Resolve`'s arguments: installed packages only, and a list of paths or
/// names.
fn search_files(file: &str) -> (u64, Vec<&str>) {
    (FILTER_INSTALLED, vec![file])
}

fn hints(interactive: bool) -> Vec<String> {
    let mut out = vec![
        format!("interactive={interactive}"),
        format!("background={}", !interactive),
    ];
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()));
    if let Some(l) = locale {
        out.push(format!("locale={l}"));
    }
    out
}

fn failed(e: zbus::Error) -> Error {
    if matches!(
        reprisebus::error::name(&e).as_deref(),
        Some(
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        )
    ) {
        return Error::Unavailable;
    }
    Error::Failed(e.to_string())
}

async fn transaction(
    conn: &Connection,
    request: Request,
    interactive: bool,
    progress: Progress<'_>,
    watch: Option<Watch<'_>>,
) -> Result<Said, Error> {
    let limit = (!interactive).then_some(UNATTENDED_LIMIT);
    transaction_within(conn, request, interactive, limit, progress, watch).await
}

/// [`transaction`], cancelled once `limit` passes without `Finished`.
async fn transaction_within(
    conn: &Connection,
    request: Request,
    interactive: bool,
    limit: Option<Duration>,
    progress: Progress<'_>,
    watch: Option<Watch<'_>>,
) -> Result<Said, Error> {
    let tid: OwnedObjectPath = conn
        .call_method(Some(NAME), PATH, Some(IFACE), "CreateTransaction", &())
        .await
        .and_then(|m| m.body().deserialize())
        .map_err(failed)?;
    let mut watch = watch;
    if let Some(w) = watch.as_mut() {
        w(Tx::Created(tid.to_string()));
    }
    // Subscribed before the request goes out, so no signal of it is lost.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(NAME)
        .path(tid.as_str())
        .build()
        .map(Into::into)
        .map_err(|e| Error::Failed(e.to_string()))?;
    let mut signals = reprisebus::signals(conn, NAME, vec![rule]).await;
    // Old daemons lack some hints; none is worth failing over.
    if let Err(e) = conn
        .call_method(
            Some(NAME),
            tid.as_str(),
            Some(TX_IFACE),
            "SetHints",
            &(hints(interactive),),
        )
        .await
    {
        log::debug!("SetHints: {e}");
    }
    let sent = match &request {
        Request::Refresh => {
            conn.call_method(
                Some(NAME),
                tid.as_str(),
                Some(TX_IFACE),
                "RefreshCache",
                &(false,),
            )
            .await
        }
        Request::GetUpdates => {
            conn.call_method(
                Some(NAME),
                tid.as_str(),
                Some(TX_IFACE),
                "GetUpdates",
                &(FILTER_NONE,),
            )
            .await
        }
        Request::Update(ids) => {
            conn.call_method(
                Some(NAME),
                tid.as_str(),
                Some(TX_IFACE),
                "UpdatePackages",
                &(ONLY_TRUSTED, ids),
            )
            .await
        }
        Request::SearchFile(text) | Request::Resolve(text) => {
            let method = match &request {
                Request::Resolve(_) => "Resolve",
                _ => "SearchFiles",
            };
            conn.call_method(
                Some(NAME),
                tid.as_str(),
                Some(TX_IFACE),
                method,
                &search_files(text),
            )
            .await
        }
        Request::GetDetails(ids) => {
            conn.call_method(
                Some(NAME),
                tid.as_str(),
                Some(TX_IFACE),
                "GetDetails",
                &(ids,),
            )
            .await
        }
        Request::Remove { ids, simulate } => {
            let flags = if *simulate { SIMULATE } else { 0 };
            conn.call_method(
                Some(NAME),
                tid.as_str(),
                Some(TX_IFACE),
                "RemovePackages",
                &(flags, ids, true, false),
            )
            .await
        }
        // Not ONLY_TRUSTED: a downloaded package carries no repository signature, so polkit
        // asks for an administrator's password for it.
        Request::InstallFiles {
            files,
            simulate,
            replace,
        } => {
            let flags = install_files_flags(*simulate, *replace);
            conn.call_method(
                Some(NAME),
                tid.as_str(),
                Some(TX_IFACE),
                "InstallFiles",
                &(flags, files),
            )
            .await
        }
    };
    sent.map_err(failed)?;

    let mut said = Said::default();
    let mut error: Option<(u32, String)> = None;
    // The percentage runs 0 to 100 through the dependency resolve before it restarts for download and install; it is shown only once the packages' own steps begin, so the bar never goes back.
    let mut stepped = false;
    let mut timer = limit.map_or_else(async_io::Timer::never, async_io::Timer::after);
    loop {
        let sig = match select(signals.next(), &mut timer).await {
            Either::Left((Some(sig), _)) => sig,
            Either::Left((None, _)) => break,
            Either::Right(_) => {
                if let Err(e) = cancel(conn, tid.as_str()).await {
                    log::debug!("Cancel: {e}");
                }
                return Err(Error::Failed(tr!("pk-timeout")));
            }
        };
        let m = match sig {
            Signal::OwnerChanged => {
                return Err(Error::Failed(tr!("pk-stopped")));
            }
            Signal::Message(m) => m,
        };
        let hdr = m.header();
        let (Some(iface), Some(member)) = (hdr.interface(), hdr.member()) else {
            continue;
        };
        let body = m.body();
        match (iface.as_str(), member.as_str()) {
            (TX_IFACE, "Package") => {
                if let Ok(row) = body.deserialize::<(u32, String, String)>() {
                    said.packages.push(row);
                }
            }
            (TX_IFACE, "Details") => {
                if let Ok(d) = body.deserialize::<HashMap<String, OwnedVariant>>() {
                    let size = d.get("size").and_then(|v| u64::try_from(v).ok());
                    said.sizes.push(size.unwrap_or(0));
                }
            }
            (TX_IFACE, "ErrorCode") => {
                if let Ok(code) = body.deserialize::<(u32, String)>() {
                    error = Some(code);
                }
            }
            (TX_IFACE, "RequireRestart") => {
                if let Ok((kind, _)) = body.deserialize::<(u32, String)>() {
                    said.restart = said.restart.max(restart(kind));
                }
            }
            (TX_IFACE, "ItemProgress") => {
                if let Ok((id, status, _)) = body.deserialize::<(String, u32, u32)>()
                    && let Some(line) = step(status, &id)
                {
                    stepped = true;
                    progress(None, Some(line));
                }
            }
            (TX_IFACE, "Finished") => {
                let (exit, _) = body.deserialize::<(u32, u32)>().unwrap_or((0, 0));
                return match exit {
                    EXIT_SUCCESS => Ok(said),
                    EXIT_CANCELLED => Err(Error::Failed(cancelled(&request))),
                    _ => Err(refusal(error, reprisebus::polkit::dismissed)),
                };
            }
            (PROPERTIES, "PropertiesChanged") => {
                let Ok((_, changed, _)) =
                    body.deserialize::<(String, HashMap<String, OwnedVariant>, Vec<String>)>()
                else {
                    continue;
                };
                if let Some(status) = changed.get("Status").and_then(|v| u32::try_from(v).ok())
                    && stepping(status)
                {
                    stepped = true;
                }
                if let Some(pct) = changed
                    .get("Percentage")
                    .and_then(|v| u32::try_from(v).ok())
                    && stepped
                    && pct < PERCENT_UNKNOWN
                {
                    progress(Some(f64::from(pct) / 100.0), None);
                }
                if let Some(can) = changed
                    .get("AllowCancel")
                    .and_then(|v| bool::try_from(v).ok())
                    && let Some(w) = watch.as_mut()
                {
                    w(Tx::Cancellable(can));
                }
            }
            _ => {}
        }
    }
    Err(Error::Failed(tr!("pk-quiet")))
}

/// The package updates there are. With `refresh`, the lists are downloaded first, unless an offline update is prepared: PackageKit discards that update once the lists change. A refresh that fails (no network) leaves the old lists, still worth reading.
pub async fn updates(conn: &Connection, refresh: bool) -> Result<Vec<Update>, Error> {
    let prepared = refresh
        && reprisebus::offline::status(conn)
            .await
            .is_some_and(|s| s.prepared);
    if prepared {
        log::info!("an offline update is prepared; the package lists stay as they are");
    }
    if refresh && !prepared {
        match transaction(conn, Request::Refresh, false, &mut |_, _| {}, None).await {
            Ok(_) | Err(Error::Dismissed) => {}
            Err(Error::Unavailable) => return Err(Error::Unavailable),
            Err(Error::Failed(e) | Error::SystemPackage(e)) => {
                log::info!("refreshing the package lists: {e}")
            }
        }
    }
    let said = transaction(conn, Request::GetUpdates, false, &mut |_, _| {}, None).await?;
    Ok(fold(said.packages))
}

fn fold(rows: Vec<(u32, String, String)>) -> Vec<Update> {
    rows.into_iter()
        .filter_map(|(info, id, summary)| {
            let kind = kind(info)?;
            let (name, version) = split_package_id(&id);
            Some(Update {
                name: name.to_string(),
                current: String::new(),
                version: version.to_string(),
                id,
                summary,
                kind,
                origin: Origin::Package,
            })
        })
        .collect()
}

/// Why a transaction failed, from its last `ErrorCode`.
fn refusal(error: Option<(u32, String)>, dismissed: impl FnOnce() -> bool) -> Error {
    match error {
        Some((ERROR_NOT_AUTHORIZED, _)) if dismissed() => Error::Dismissed,
        Some((ERROR_SYSTEM_PACKAGE, details)) => Error::SystemPackage(details),
        Some((_, details)) => Error::Failed(details),
        None => Error::Failed(tr!("pk-unfinished")),
    }
}

pub async fn install(
    conn: &Connection,
    ids: Vec<String>,
    progress: Progress<'_>,
) -> Result<Restart, Error> {
    let said = transaction(conn, Request::Update(ids), true, progress, None).await?;
    Ok(said.restart)
}

/// What a cancelled `request` says.
fn cancelled(request: &Request) -> String {
    match request {
        Request::Remove { .. } => tr!("cancelled-uninstall"),
        Request::InstallFiles { .. } => tr!("cancelled-install"),
        _ => tr!("cancelled-update"),
    }
}

/// The installed package that owns `file`, by package id; None when no package does.
pub async fn owner(conn: &Connection, file: &str) -> Result<Option<String>, Error> {
    let said = transaction(
        conn,
        Request::SearchFile(file.into()),
        false,
        &mut |_, _| {},
        None,
    )
    .await?;
    Ok(said.packages.into_iter().next().map(|(_, id, _)| id))
}

/// The installed package `name`, as [`crate::guard::package_name`] spells it; None unless there is
/// exactly one.
pub async fn named(conn: &Connection, name: &str, native: &str) -> Result<Option<String>, Error> {
    Ok(only_named(resolved(conn, name).await?, name, native))
}

async fn is_installed(conn: &Connection, name: &str, native: &str) -> Result<bool, Error> {
    let ids = resolved(conn, name).await?;
    Ok((ids.iter()).any(|id| guard::package_name(id, native) == name))
}

/// The installed packages `name`, of any version and architecture, by package id.
async fn resolved(conn: &Connection, name: &str) -> Result<Vec<String>, Error> {
    let plain = name.split_once(':').map_or(name, |(plain, _)| plain);
    let request = Request::Resolve(plain.into());
    let said = transaction(conn, request, false, &mut |_, _| {}, None).await?;
    Ok(said.packages.into_iter().map(|(_, id, _)| id).collect())
}

fn only_named(mut ids: Vec<String>, name: &str, native: &str) -> Option<String> {
    ids.retain(|id| crate::guard::package_name(id, native) == name);
    ids.dedup();
    match &mut ids[..] {
        [id] => Some(std::mem::take(id)),
        _ => None,
    }
}

/// The installed size of package `id`, in bytes, when PackageKit says.
pub async fn size(conn: &Connection, id: &str) -> Result<Option<u64>, Error> {
    let said = transaction(
        conn,
        Request::GetDetails(vec![id.into()]),
        false,
        &mut |_, _| {},
        None,
    )
    .await?;
    Ok(said.sizes.into_iter().next().filter(|&s| s > 0))
}

/// The other packages a change touches, besides the package itself, as its dry run lists them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Touched {
    /// Package ids it installs, updates, reinstalls or downgrades.
    pub added: Vec<String>,
    /// Package ids it removes or obsoletes.
    pub removed: Vec<String>,
}

// PackageKit's info values a dry run's rows carry.
const INFO_UPDATING: u32 = 11;
const INFO_INSTALLING: u32 = 12;
const INFO_REMOVING: u32 = 13;
const INFO_OBSOLETING: u32 = 15;
const INFO_REINSTALLING: u32 = 19;
const INFO_DOWNGRADING: u32 = 20;

/// The packages a simulation touches, besides those `own` names.
fn touched(said: Said, own: impl Fn(&str) -> bool) -> Touched {
    let mut t = Touched::default();
    for (info, id, _) in said.packages {
        let to = match info & 0xffff {
            INFO_UPDATING | INFO_INSTALLING | INFO_REINSTALLING | INFO_DOWNGRADING => &mut t.added,
            INFO_REMOVING | INFO_OBSOLETING => &mut t.removed,
            _ => continue,
        };
        if !own(&id) {
            to.push(id);
        }
    }
    t
}

/// Remove package `id` and any package that needs it, unless it went meanwhile: a backend may ask
/// for the password and report a removal all the same. With `simulate` nothing changes, and the
/// answer lists those other packages.
pub async fn remove(
    conn: &Connection,
    id: &str,
    simulate: bool,
    progress: Progress<'_>,
    watch: Watch<'_>,
) -> Result<Vec<String>, Error> {
    let native = guard::native_arch();
    let name = guard::package_name(id, native);
    if !simulate && !is_installed(conn, &name, native).await? {
        return Err(Error::Failed(tr!("installer-note-not-there")));
    }
    let request = Request::Remove {
        ids: vec![id.into()],
        simulate,
    };
    let said = transaction(conn, request, !simulate, progress, Some(watch)).await?;
    let t = touched(said, |o| guard::package_name(o, native) == name);
    Ok(t.removed.into_iter().chain(t.added).collect())
}

/// Install the package in `file` with what it needs; with `replace`, also over the same or a
/// newer installed version. With `simulate` nothing changes, and the answer lists the other
/// packages it would touch, without the one named `name` (as [`guard::arch_name`] gives it).
pub async fn install_file(
    conn: &Connection,
    file: &str,
    name: &str,
    simulate: bool,
    replace: bool,
    progress: Progress<'_>,
    watch: Watch<'_>,
) -> Result<Touched, Error> {
    let request = Request::InstallFiles {
        files: vec![file.into()],
        simulate,
        replace,
    };
    let said = transaction(conn, request, !simulate, progress, Some(watch)).await?;
    let native = guard::native_arch();
    Ok(touched(said, |o| guard::package_name(o, native) == name))
}

/// The content types the backend installs files of (`MimeTypes`).
pub async fn file_types(conn: &Connection) -> Result<Vec<String>, Error> {
    let reply = conn
        .call_method(
            Some(NAME),
            PATH,
            Some(PROPERTIES),
            "Get",
            &(IFACE, "MimeTypes"),
        )
        .await
        .map_err(failed)?;
    let v: OwnedVariant = reply
        .body()
        .deserialize()
        .map_err(|e| Error::Failed(e.to_string()))?;
    Vec::<String>::try_from(v).map_err(|e| Error::Failed(e.to_string()))
}

/// Ask transaction `tid` ([`Tx::Created`]) to stop; it then finishes as cancelled.
pub async fn cancel(conn: &Connection, tid: &str) -> zbus::Result<()> {
    conn.call_method(Some(NAME), tid, Some(TX_IFACE), "Cancel", &())
        .await
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_install_over_the_installed_version_allows_a_reinstall_and_a_downgrade() {
        assert_eq!(install_files_flags(false, false), 0);
        assert_eq!(install_files_flags(true, false), 1 << 2);
        assert_eq!(install_files_flags(false, true), (1 << 4) | (1 << 6));
        assert_eq!(
            install_files_flags(true, true),
            (1 << 2) | (1 << 4) | (1 << 6)
        );
    }

    #[test]
    fn a_daemon_the_bus_cannot_reach_is_unavailable() {
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
        ] {
            let e = reprisebus::error::reply(name, "The name is not activatable");
            assert_eq!(failed(e), Error::Unavailable, "{name}");
        }
    }

    #[test]
    fn not_authorized_is_a_dismissal_or_a_refusal() {
        let denied = || {
            Some((
                ERROR_NOT_AUTHORIZED,
                "Failed to obtain authentication.".into(),
            ))
        };
        assert_eq!(refusal(denied(), || true), Error::Dismissed);
        assert_eq!(
            refusal(denied(), || false),
            Error::Failed("Failed to obtain authentication.".into())
        );
        let other = refusal(Some((2, "No network.".into())), || {
            panic!("only NotAuthorized asks whether the prompt was dismissed")
        });
        assert_eq!(other, Error::Failed("No network.".into()));
    }

    #[test]
    fn a_held_system_package_is_its_own_error() {
        let held = Some((20, "glibc: could not remove HoldPkg".into()));
        assert_eq!(
            refusal(held, || panic!("only NotAuthorized asks")),
            Error::SystemPackage("glibc: could not remove HoldPkg".into())
        );
    }

    #[test]
    fn package_rows_become_updates_and_blocked_ones_are_left_out() {
        let rows = vec![
            (8, "openssl;3.3.2-1;x86_64;core".into(), "TLS".into()),
            // Info in the low bits, a severity above them.
            (
                (3 << 16) | 6,
                "bash;5.2-1;x86_64;core".into(),
                String::new(),
            ),
            (9, "kernel;6.11-1;x86_64;core".into(), String::new()),
        ];
        let u = fold(rows);
        assert_eq!(u.len(), 2, "the blocked row is dropped");
        assert_eq!(u[0].name, "openssl");
        assert_eq!(u[0].version, "3.3.2-1");
        assert_eq!(u[0].kind, Kind::Security);
        assert_eq!(u[0].id, "openssl;3.3.2-1;x86_64;core");
        assert_eq!(u[1].kind, Kind::Bugfix);
    }

    #[test]
    fn restarts_rank_by_what_they_ask() {
        assert_eq!(restart(1), Restart::None);
        assert_eq!(restart(2), Restart::None, "an application restart");
        assert_eq!(restart(3), Restart::Session);
        assert_eq!(restart(6), Restart::System);
        assert!(Restart::System > Restart::Session);
    }

    #[test]
    fn item_progress_names_the_package() {
        assert_eq!(
            step(STATUS_DOWNLOAD, "firefox;131;x86_64;extra").as_deref(),
            Some("Downloading firefox")
        );
        assert_eq!(
            step(STATUS_UPDATE, "firefox;131;x86_64;extra").as_deref(),
            Some("Installing firefox")
        );
        assert_eq!(step(2, "firefox;131;x86_64;extra"), None);
    }

    #[test]
    fn a_name_stands_for_a_package_only_when_exactly_one_has_it() {
        let ids = |all: &[&str]| all.iter().map(|i| i.to_string()).collect::<Vec<_>>();
        let hexyl = "hexyl;0.17;amd64;installed";
        let foreign = "hexyl;0.17;i386;installed";
        let named = |all: &[&str], name| only_named(ids(all), name, "amd64");
        assert_eq!(named(&[hexyl, foreign], "hexyl").as_deref(), Some(hexyl));
        assert_eq!(
            named(&[hexyl, foreign], "hexyl:i386").as_deref(),
            Some(foreign)
        );
        assert_eq!(named(&["hexyl-doc;1;all;installed"], "hexyl"), None);
        assert_eq!(named(&[hexyl, "hexyl;0.18;amd64;installed"], "hexyl"), None);
        assert_eq!(named(&[], "hexyl"), None);
    }

    #[test]
    fn search_files_sends_a_filter_and_a_list_of_paths() {
        use zbus::zvariant::DynamicType;
        assert_eq!(search_files("/x").signature().to_string(), "(tas)");
    }

    #[test]
    fn a_simulation_lists_the_other_packages_it_adds_and_removes_apart() {
        let row = |info, id: &str| (info, id.to_string(), String::new());
        let said = Said {
            packages: vec![
                row(INFO_REMOVING, "foot;1.28.0-2;x86_64;installed"),
                row(INFO_REMOVING, "foot-terminfo;1.28.0-2;x86_64;installed"),
                row(INFO_INSTALLING, "libfoo;2-1;amd64;local"),
                row(INFO_UPDATING, "libbar;3-1;amd64;local"),
                row(INFO_OBSOLETING, "oldbar;1-1;amd64;installed"),
                row(1, "glibc;2.42-1;x86_64;installed"),
            ],
            ..Said::default()
        };
        let own = |id: &str| split_package_id(id).0 == "foot";
        assert_eq!(
            touched(said, own),
            Touched {
                added: vec![
                    "libfoo;2-1;amd64;local".into(),
                    "libbar;3-1;amd64;local".into()
                ],
                removed: vec![
                    "foot-terminfo;1.28.0-2;x86_64;installed".into(),
                    "oldbar;1-1;amd64;installed".into(),
                ],
            }
        );
    }

    #[test]
    fn a_crossgrade_s_removal_of_the_native_instance_stays_in_the_simulation() {
        let row = |info, id: &str| (info, id.to_string(), String::new());
        let said = Said {
            packages: vec![
                row(INFO_INSTALLING, "bash;5.3-1;i386;local"),
                row(INFO_REMOVING, "bash;5.3-1;amd64;installed"),
            ],
            ..Said::default()
        };
        let own = |id: &str| guard::package_name(id, "amd64") == "bash:i386";
        assert_eq!(
            touched(said, own),
            Touched {
                added: vec![],
                removed: vec!["bash;5.3-1;amd64;installed".into()],
            }
        );
    }

    #[test]
    fn removing_and_the_work_after_the_resolve_show_their_steps() {
        assert_eq!(
            step(STATUS_REMOVE, "foot;1.28.0-2;x86_64;installed").as_deref(),
            Some("Removing foot")
        );
        assert!(stepping(STATUS_REMOVE) && stepping(STATUS_DOWNLOAD));
        assert!(!stepping(13), "the dependency resolve");
    }

    #[test]
    fn an_install_may_prompt_and_a_check_may_not() {
        assert!(hints(true).contains(&"interactive=true".to_string()));
        assert!(hints(false).contains(&"background=true".to_string()));
    }

    mod bus {
        use std::collections::HashMap;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        use zbus::{OwnedObjectPath, Variant};

        use super::super::{
            EXIT_CANCELLED, EXIT_SUCCESS, Error, NAME, PATH, PROPERTIES, Request, STATUS_DOWNLOAD,
            TX_IFACE, Tx, cancel, install_file, remove, transaction_within, updates,
        };

        use reprisebus::testbus::bus;

        use reprisebus::testbus::connect;

        const TID: &str = "/1";

        struct Daemon;

        #[zbus::interface(name = "org.freedesktop.PackageKit")]
        impl Daemon {
            fn create_transaction(&self) -> OwnedObjectPath {
                OwnedObjectPath::try_from(TID).unwrap()
            }
        }

        /// A transaction whose install starts downloading and whose update list never comes,
        /// and which finishes as cancelled when asked to.
        #[derive(Default)]
        struct Transaction {
            cancelled: Arc<AtomicBool>,
        }

        #[zbus::interface(name = "org.freedesktop.PackageKit.Transaction")]
        impl Transaction {
            fn set_hints(&self, _hints: Vec<String>) {}

            fn get_updates(&self, _filter: u64) {}

            async fn install_files(
                &self,
                #[zbus(connection)] conn: &zbus::Connection,
                _flags: u64,
                _files: Vec<String>,
            ) {
                let changed = HashMap::from([
                    ("Status", Variant::from(STATUS_DOWNLOAD)),
                    ("Percentage", Variant::from(10u32)),
                    ("AllowCancel", Variant::from(true)),
                ]);
                let body = (TX_IFACE, changed, Vec::<String>::new());
                conn.emit_signal(None::<&str>, TID, PROPERTIES, "PropertiesChanged", &body)
                    .await
                    .unwrap();
            }

            async fn cancel(&self, #[zbus(connection)] conn: &zbus::Connection) {
                self.cancelled.store(true, Ordering::SeqCst);
                let body = (EXIT_CANCELLED, 0u32);
                conn.emit_signal(None::<&str>, TID, TX_IFACE, "Finished", &body)
                    .await
                    .unwrap();
            }
        }

        /// PackageKit's offline update, prepared or not.
        struct Offline(bool);

        #[zbus::interface(name = "org.freedesktop.PackageKit.Offline")]
        impl Offline {
            #[zbus(property)]
            fn update_prepared(&self) -> bool {
                self.0
            }
        }

        /// A transaction that records what it was asked and finishes at once, listing nothing.
        #[derive(Default)]
        struct Lists {
            asked: Arc<Mutex<Vec<&'static str>>>,
        }

        impl Lists {
            async fn finish(&self, conn: &zbus::Connection, asked: &'static str) {
                self.asked.lock().unwrap().push(asked);
                let body = (EXIT_SUCCESS, 0u32);
                conn.emit_signal(None::<&str>, TID, TX_IFACE, "Finished", &body)
                    .await
                    .unwrap();
            }
        }

        #[zbus::interface(name = "org.freedesktop.PackageKit.Transaction")]
        impl Lists {
            fn set_hints(&self, _hints: Vec<String>) {}

            async fn refresh_cache(
                &self,
                #[zbus(connection)] conn: &zbus::Connection,
                _force: bool,
            ) {
                self.finish(conn, "RefreshCache").await;
            }

            async fn get_updates(&self, #[zbus(connection)] conn: &zbus::Connection, _filter: u64) {
                self.finish(conn, "GetUpdates").await;
            }
        }

        #[test]
        fn a_check_leaves_the_package_lists_alone_while_an_offline_update_is_prepared() {
            for (prepared, asked) in [
                (true, &["GetUpdates"][..]),
                (false, &["RefreshCache", "GetUpdates"][..]),
            ] {
                let Some(bus) = bus() else {
                    return;
                };
                zbus::block_on(async {
                    let services = connect(&bus.1).await;
                    let lists = Lists::default();
                    let seen = lists.asked.clone();
                    reprisebus::testbus::serve(&services, PATH, Daemon).await;
                    reprisebus::testbus::serve(&services, PATH, Offline(prepared)).await;
                    reprisebus::testbus::serve(&services, TID, lists).await;
                    services.request_name(NAME).await.unwrap();
                    let conn = connect(&bus.1).await;
                    assert_eq!(updates(&conn, true).await, Ok(Vec::new()));
                    assert_eq!(*seen.lock().unwrap(), asked, "prepared: {prepared}");
                });
            }
        }

        /// A computer with the package `x` or without it, which says that a removal went through
        /// either way.
        struct Removes {
            there: bool,
            asked: Arc<AtomicBool>,
        }

        #[zbus::interface(name = "org.freedesktop.PackageKit.Transaction")]
        impl Removes {
            fn set_hints(&self, _hints: Vec<String>) {}

            async fn resolve(
                &self,
                #[zbus(connection)] conn: &zbus::Connection,
                _filter: u64,
                _names: Vec<String>,
            ) {
                if self.there {
                    let row = (1u32, "x;1;any;installed", "");
                    conn.emit_signal(None::<&str>, TID, TX_IFACE, "Package", &row)
                        .await
                        .unwrap();
                }
                self.finish(conn).await;
            }

            async fn remove_packages(
                &self,
                #[zbus(connection)] conn: &zbus::Connection,
                _flags: u64,
                _ids: Vec<String>,
                _deps: bool,
                _autoremove: bool,
            ) {
                self.asked.store(true, Ordering::SeqCst);
                self.finish(conn).await;
            }
        }

        impl Removes {
            async fn finish(&self, conn: &zbus::Connection) {
                let body = (EXIT_SUCCESS, 0u32);
                conn.emit_signal(None::<&str>, TID, TX_IFACE, "Finished", &body)
                    .await
                    .unwrap();
            }
        }

        #[test]
        fn a_package_that_went_meanwhile_is_not_removed_again() {
            for there in [true, false] {
                let Some(bus) = bus() else {
                    return;
                };
                zbus::block_on(async {
                    let services = connect(&bus.1).await;
                    let asked = Arc::<AtomicBool>::default();
                    let tx = Removes {
                        there,
                        asked: asked.clone(),
                    };
                    reprisebus::testbus::serve(&services, PATH, Daemon).await;
                    reprisebus::testbus::serve(&services, TID, tx).await;
                    services.request_name(NAME).await.unwrap();
                    let conn = connect(&bus.1).await;
                    let id = "x;1;any;installed";
                    let ended = remove(&conn, id, false, &mut |_, _| {}, &mut |_| {}).await;
                    let gone = Error::Failed("It is not installed any more.".into());
                    assert_eq!(ended, if there { Ok(Vec::new()) } else { Err(gone) });
                    assert_eq!(asked.load(Ordering::SeqCst), there);
                });
            }
        }

        #[test]
        fn cancel_mid_download_ends_the_install_as_cancelled() {
            let Some(bus) = bus() else {
                return;
            };
            zbus::block_on(async {
                let services = connect(&bus.1).await;
                reprisebus::testbus::serve(&services, PATH, Daemon).await;
                reprisebus::testbus::serve(&services, TID, Transaction::default()).await;
                services.request_name(NAME).await.unwrap();
                let conn = connect(&bus.1).await;
                let mut tid = None;
                let mut asked = None;
                let mut shown = Vec::new();
                let ended = install_file(
                    &conn,
                    "/d/x-1-1-any.pkg.tar.xz",
                    "x",
                    false,
                    false,
                    &mut |f, _| shown.push(f),
                    &mut |tx| match tx {
                        Tx::Created(t) => tid = Some(t),
                        Tx::Cancellable(true) => {
                            let (t, address) = (tid.clone().unwrap(), bus.1.clone());
                            asked = Some(std::thread::spawn(move || {
                                zbus::block_on(async { cancel(&connect(&address).await, &t).await })
                            }));
                        }
                        Tx::Cancellable(false) => {}
                    },
                )
                .await;
                let asked = asked.expect("Cancel was offered").join().unwrap();
                assert!(asked.is_ok(), "{asked:?}");
                assert_eq!(shown, [Some(0.1)], "the download's progress showed");
                assert_eq!(
                    ended,
                    Err(Error::Failed("The install was cancelled.".into()))
                );
            });
        }

        #[test]
        fn an_unattended_transaction_that_never_finishes_is_cancelled_at_its_limit() {
            let Some(bus) = bus() else {
                return;
            };
            zbus::block_on(async {
                let services = connect(&bus.1).await;
                let tx = Transaction::default();
                let cancelled = tx.cancelled.clone();
                reprisebus::testbus::serve(&services, PATH, Daemon).await;
                reprisebus::testbus::serve(&services, TID, tx).await;
                services.request_name(NAME).await.unwrap();
                let conn = connect(&bus.1).await;
                let ended = transaction_within(
                    &conn,
                    Request::GetUpdates,
                    false,
                    Some(Duration::from_millis(200)),
                    &mut |_, _| {},
                    None,
                )
                .await;
                assert!(
                    matches!(&ended, Err(Error::Failed(m)) if m == "PackageKit took too long and was stopped."),
                    "{ended:?}"
                );
                assert!(cancelled.load(Ordering::SeqCst), "Cancel was sent");
            });
        }
    }
}
