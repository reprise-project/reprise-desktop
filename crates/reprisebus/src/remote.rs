//! Reprise's Remote Desktop server, `reprise-rdp`, from a program on the session bus: what it
//! reports, ending its connections, a new certificate, turning its user unit on or off, and why
//! that unit failed.

use crate::{Props, prop};
use zbus::Connection;

pub const NAME: &str = "org.reprise.RemoteDesktop";
pub const PATH: &str = "/org/reprise/RemoteDesktop";
pub const INTERFACE: &str = NAME;
/// The server's user unit; enabled means remote connections are allowed.
pub const UNIT: &str = "app-org.reprise.RemoteDesktop.service";

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
/// The server's exit while another process holds [`NAME`]: [`UNIT`]'s `RestartPreventExitStatus=`
/// keeps systemd from restarting it into the start limit, which would fail the hand-over socket.
pub const NAME_HELD: u8 = 75;
/// The session server's exit when no display answers at start. [`UNIT`]'s
/// `RestartPreventExitStatus=` fails the unit at once: a retry can wait 30 s for the display.
pub const NO_DISPLAY: u8 = 76;
/// systemd's reply for a unit it has not loaded.
const NO_SUCH_UNIT: &str = "org.freedesktop.systemd1.NoSuchUnit";
/// The dynamic loader's exit status when a library does not load.
const LIBRARY_MISSING: i32 = 127;
/// The summary of [`tell_failed`]'s notice.
const FAILED_SUMMARY: &str = "Remote Desktop could not start";
/// [`Error::NoClient`]'s name.
pub const NO_CLIENT: &str = "org.reprise.RemoteDesktop.Error.NoClient";

/// The server's own error replies.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.reprise.RemoteDesktop.Error")]
pub enum Error {
    /// `DisconnectClient` named an address no client is at.
    NoClient(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Where it listens (`0.0.0.0:3389`), or `error: ` and why it cannot.
    pub listening: String,
    pub clients: Vec<Client>,
    /// The video encoder it runs.
    pub encoder: String,
    /// The `[remote_desktop] encoder` values that work there besides `auto`.
    pub encoders: Vec<String>,
    /// SHA-256 of its certificate, hex pairs joined by `:`.
    pub fingerprint: String,
    /// SHA-1 of its certificate, 40 lowercase hex digits.
    pub thumbprint: String,
    /// Whether the desktop its clients are shown is locked.
    pub locked: bool,
    /// The last client it turned away.
    pub last_refused: Option<Refused>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub address: String,
    pub user: String,
    /// Unix seconds.
    pub since: u64,
}

/// A client the server turned away before or at its login.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// Its IP address, without the port.
    pub address: String,
    /// Unix seconds.
    pub at: u64,
    pub why: Refusal,
}

/// Why the server turned a client away. `LastRefused` carries it by [`Refusal::name`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It asked for NLA or RDP security; the server takes TLS security only.
    Nla,
    WrongPassword,
    /// It logged in as a user other than the session's.
    OtherUser,
    NoPassword,
    /// PAM refused the account or asked for more than the password.
    NotAllowed,
    /// Its address still waits after failed logins.
    BackedOff,
    /// Every login waits after many failures.
    Paused,
    Full,
    /// Too many connections from its address were logging in.
    LoggingIn,
    TimedOut,
    /// A name this program does not know, from a newer server.
    Other,
}

impl Refusal {
    pub fn name(self) -> &'static str {
        match self {
            Refusal::Nla => "nla",
            Refusal::WrongPassword => "wrong-password",
            Refusal::OtherUser => "other-user",
            Refusal::NoPassword => "no-password",
            Refusal::NotAllowed => "not-allowed",
            Refusal::BackedOff => "backed-off",
            Refusal::Paused => "paused",
            Refusal::Full => "full",
            Refusal::LoggingIn => "logging-in",
            Refusal::TimedOut => "timed-out",
            Refusal::Other => "other",
        }
    }

    pub fn from_name(name: &str) -> Refusal {
        match name {
            "nla" => Refusal::Nla,
            "wrong-password" => Refusal::WrongPassword,
            "other-user" => Refusal::OtherUser,
            "no-password" => Refusal::NoPassword,
            "not-allowed" => Refusal::NotAllowed,
            "backed-off" => Refusal::BackedOff,
            "paused" => Refusal::Paused,
            "full" => Refusal::Full,
            "logging-in" => Refusal::LoggingIn,
            "timed-out" => Refusal::TimedOut,
            _ => Refusal::Other,
        }
    }
}

/// `LastRefused`'s `(sts)`: an address that is not an IP address reads as no refusal.
fn refused_from((address, at, why): (String, u64, String)) -> Option<Refused> {
    let ip = address.parse::<std::net::IpAddr>().ok()?;
    Some(Refused {
        address: ip.to_canonical().to_string(),
        at,
        why: Refusal::from_name(&why),
    })
}

/// The status a `GetAll` of [`INTERFACE`] describes; a missing or mistyped property reads empty.
pub fn from_props(props: &Props) -> Status {
    let text = |k: &str| prop::<String>(props, k).unwrap_or_default();
    // `Clients` is `a(sst)`: address, user, since.
    let clients = prop::<Vec<(String, String, u64)>>(props, "Clients")
        .unwrap_or_default()
        .into_iter()
        .map(|(address, user, since)| Client {
            address,
            user,
            since,
        })
        .collect();
    Status {
        listening: text("Listening"),
        clients,
        encoder: text("Encoder"),
        encoders: prop(props, "Encoders").unwrap_or_default(),
        fingerprint: text("Fingerprint"),
        thumbprint: text("Thumbprint"),
        locked: prop(props, "Locked").unwrap_or_default(),
        last_refused: prop(props, "LastRefused").and_then(refused_from),
    }
}

/// How the server's last run ended, as systemd tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    /// The service's `Result`: `success`, `exit-code`, `signal`, `start-limit-hit`, ...
    pub result: String,
    pub exit: Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Status(i32),
    Signal,
    /// systemd did not say how it ended.
    Unknown,
}

impl Ended {
    /// From the `$MONITOR_SERVICE_RESULT`, `$MONITOR_EXIT_CODE` and `$MONITOR_EXIT_STATUS` that
    /// systemd gives an `OnFailure=` unit, as `var` reads them.
    pub fn from_monitor(var: impl Fn(&str) -> Option<String>) -> Ended {
        let status = var("MONITOR_EXIT_STATUS");
        let exit = match var("MONITOR_EXIT_CODE").as_deref() {
            Some("exited") => status
                .and_then(|s| s.parse().ok())
                .map_or(Exit::Unknown, Exit::Status),
            Some("killed" | "dumped") => Exit::Signal,
            _ => Exit::Unknown,
        };
        Ended {
            result: var("MONITOR_SERVICE_RESULT").unwrap_or_default(),
            exit,
        }
    }

    /// From the service's `Result`, `ExecMainCode` (a `CLD_*` code, 0 before any run) and
    /// `ExecMainStatus`.
    pub fn from_main(result: String, code: i32, status: i32) -> Ended {
        let exit = match code {
            libc::CLD_EXITED => Exit::Status(status),
            libc::CLD_KILLED | libc::CLD_DUMPED => Exit::Signal,
            _ => Exit::Unknown,
        };
        Ended { result, exit }
    }

    /// Why the server is off, in plain words; None for an end not to tell of: a clean stop, or
    /// [`NAME_HELD`].
    pub fn why(&self) -> Option<String> {
        match self.exit {
            _ if self.result == "success" => None,
            Exit::Status(s) if s == i32::from(NAME_HELD) => None,
            Exit::Status(LIBRARY_MISSING) => Some("A library it needs did not load.".into()),
            Exit::Status(s) => Some(format!("It stopped with status {s}.")),
            Exit::Signal | Exit::Unknown => Some("It kept crashing.".into()),
        }
    }
}

/// How [`UNIT`] ended while systemd holds it failed; None while it runs, starts or is off.
pub fn failed() -> Option<Ended> {
    let read = || -> zbus::Result<Option<Ended>> {
        let conn = crate::session()?;
        let unit = crate::units::unit_interface(&conn, UNIT, "Unit")?;
        if crate::wait(unit.get_property::<String>("ActiveState"))? != "failed" {
            return Ok(None);
        }
        let service = crate::units::unit_interface(&conn, UNIT, "Service")?;
        Ok(Some(Ended::from_main(
            crate::wait(service.get_property("Result"))?,
            crate::wait(service.get_property("ExecMainCode"))?,
            crate::wait(service.get_property("ExecMainStatus"))?,
        )))
    };
    read().unwrap_or_else(|e| {
        log::debug!("{UNIT}: {e}");
        None
    })
}

/// The body of the notice for `ended`, unless the user turned the server off (`enabled` false),
/// the session is ending (`session` false) or [`Ended::why`] has nothing to tell.
pub fn failed_notice(ended: &Ended, enabled: bool, session: bool) -> Option<String> {
    let why = ended.why().filter(|_| enabled && session)?;
    Some(format!("{why} The journal has the details."))
}

/// The `OnFailure=` handler of [`UNIT`] (data/systemd/reprise-rdp-failed.service): a notice
/// saying why the server is off, per [`failed_notice`]. The process's exit status.
pub fn tell_failed() -> i32 {
    let ended = Ended::from_monitor(|k| std::env::var(k).ok());
    let enabled = enabled();
    let session = crate::units::session_running();
    let Some(body) = failed_notice(&ended, enabled, session) else {
        log::info!(
            "{UNIT} stopped ({ended:?}); no notice (enabled: {enabled}, session running: {session})"
        );
        return 0;
    };
    log::warn!("{UNIT} could not start ({ended:?}); `journalctl --user -u {UNIT}` has its output");
    match crate::notify::notify("Remote Desktop", "reprise", FAILED_SUMMARY, &body) {
        Ok(()) => 0,
        Err(e) => {
            log::warn!("{FAILED_SUMMARY}: no notice: {e}");
            1
        }
    }
}

/// The unique name of the server on `conn`: [`NAME`]'s owner, unless nothing owns it (the server
/// is off) or the owner is sandboxed ([`crate::peer::sandboxed`]): Flatpak lets an app own it
/// under its app id, and a snap without AppArmor owns any name.
pub async fn server(conn: &Connection) -> Result<String, String> {
    server_under(conn, std::path::Path::new("/proc")).await
}

async fn server_under(conn: &Connection, proc: &std::path::Path) -> Result<String, String> {
    let Some(owner) = crate::name_owner(conn, NAME).await else {
        return Err("the Remote Desktop server is not running".into());
    };
    if crate::peer::sandboxed_under(conn, &owner, proc).await {
        return Err(format!(
            "{NAME} is held by a sandboxed program, not the server"
        ));
    }
    Ok(owner)
}

/// The server's status on `conn`; None while no [`server`] runs.
pub async fn read(conn: &Connection) -> Option<Status> {
    let server = server(conn).await.ok()?;
    let reply = conn
        .call_method(
            Some(server.as_str()),
            PATH,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(INTERFACE,),
        )
        .await;
    match reply.and_then(|m| m.body().deserialize::<Props>()) {
        Ok(props) => Some(from_props(&props)),
        Err(e) => {
            log::info!("{NAME} does not report its status: {e}");
            None
        }
    }
}

/// [`read`] on the program's session bus connection, blocking.
pub fn status() -> Option<Status> {
    let conn = crate::session().ok()?;
    crate::wait(read(&conn))
}

/// Calls `changed` once subscribed and then each time the server starts, stops or changes what
/// it reports, until `changed` returns false, connecting again after the session bus goes. The
/// first call covers what changed before the subscription. Blocks.
pub fn follow(mut changed: impl FnMut() -> bool) {
    let mut pause = std::time::Duration::ZERO;
    loop {
        let start = std::time::Instant::now();
        let gone = match crate::session() {
            Ok(conn) => crate::wait(changes(&conn, &mut changed)),
            Err(e) => {
                log::info!("no session bus: {e}");
                false
            }
        };
        if gone {
            return;
        }
        pause = crate::reconnect_pause(pause, start.elapsed());
        std::thread::sleep(pause);
    }
}

/// [`follow`] on `conn` until the stream ends; true once `changed` returned false.
async fn changes(conn: &Connection, changed: &mut impl FnMut() -> bool) -> bool {
    use futures_util::StreamExt as _;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path(PATH)
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .add_arg(INTERFACE)
        .build()
        .map(Into::into);
    let rules = rule
        .inspect_err(|e| log::warn!("no match rule: {e}"))
        .into_iter()
        .collect();
    let mut signals = crate::signals(conn, NAME, rules).await;
    if !changed() {
        return true;
    }
    while signals.next().await.is_some() {
        if !changed() {
            return true;
        }
    }
    false
}

/// End every client's session.
pub fn disconnect_all() -> Result<(), String> {
    call("Disconnect")
}

/// End every client's session, telling each that this session is logging off.
pub fn session_ending() -> Result<(), String> {
    call("SessionEnding")
}

/// [`session_ending`] for the computer turning off or restarting; the server takes it from any
/// of the user's sessions. A server started before `PowerEnding` existed gets `SessionEnding`.
pub fn power_ending() -> Result<(), String> {
    let conn = session()?;
    crate::wait(power_ending_on(&conn))
}

async fn power_ending_on(conn: &Connection) -> Result<(), String> {
    let server =
        (server(conn).await).inspect_err(|e| log::warn!("remote desktop, PowerEnding: {e}"))?;
    let call = |method| conn.call_method(Some(server.as_str()), PATH, Some(INTERFACE), method, &());
    match call("PowerEnding").await {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == UNKNOWN_METHOD) => {
            told("SessionEnding", call("SessionEnding").await)
        }
        reply => told("PowerEnding", reply),
    }
}

/// End the session of the client at `address`, as [`Client::address`] gives it; Ok too when the
/// client left before the call came.
pub fn disconnect_client(address: &str) -> Result<(), String> {
    let conn = session()?;
    let server = found("DisconnectClient", &conn)?;
    disconnected(crate::wait(conn.call_method(
        Some(server.as_str()),
        PATH,
        Some(INTERFACE),
        "DisconnectClient",
        &(address,),
    )))
}

fn disconnected(reply: zbus::Result<zbus::Message>) -> Result<(), String> {
    match reply {
        Err(e) if crate::error::name(&e).is_some_and(|n| n == NO_CLIENT) => Ok(()),
        reply => told("DisconnectClient", reply),
    }
}

/// Replace the server's certificate with a new one.
pub fn regenerate() -> Result<(), String> {
    call("RegenerateCertificate")
}

fn call(method: &str) -> Result<(), String> {
    let conn = session()?;
    let server = found(method, &conn)?;
    let reply = conn.call_method(Some(server.as_str()), PATH, Some(INTERFACE), method, &());
    told(method, crate::wait(reply))
}

/// The [`server`] a call to `method` goes to.
fn found(method: &str, conn: &Connection) -> Result<String, String> {
    crate::wait(server(conn)).inspect_err(|e| log::warn!("remote desktop, {method}: {e}"))
}

/// Whether [`UNIT`] is enabled; false when the user manager does not answer.
pub fn enabled() -> bool {
    let state = crate::session().and_then(|conn| {
        crate::wait(conn.call_method(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            Some(MANAGER),
            "GetUnitFileState",
            &(UNIT,),
        ))?
        .body()
        .deserialize::<String>()
    });
    match state {
        Ok(s) => s == "enabled",
        Err(e) => {
            log::info!("{UNIT}: {e}");
            false
        }
    }
}

/// Enable and start [`UNIT`], or disable and stop it, as `systemctl --user enable --now` and
/// `disable --now` do. A start first clears the unit's failed state and start count, so turning it
/// back on is never refused at the start limit.
pub fn set_enabled(on: bool) -> Result<(), String> {
    let conn = session()?;
    crate::wait(set_enabled_on(&conn, on))
}

async fn set_enabled_on(conn: &Connection, on: bool) -> Result<(), String> {
    let units = [UNIT];
    let manager = Some(MANAGER);
    let files = if on {
        let body = &(&units[..], false, false);
        conn.call_method(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            manager,
            "EnableUnitFiles",
            body,
        )
        .await
    } else {
        let body = &(&units[..], false);
        conn.call_method(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            manager,
            "DisableUnitFiles",
            body,
        )
        .await
    };
    told("the unit file", files)?;
    let reload = conn.call_method(Some(SYSTEMD), SYSTEMD_PATH, manager, "Reload", &());
    told("Reload", reload.await)?;
    let job = |method| {
        conn.call_method(
            Some(SYSTEMD),
            SYSTEMD_PATH,
            manager,
            method,
            &(UNIT, "replace"),
        )
    };
    if !on {
        return told("StopUnit", job("StopUnit").await);
    }
    let reset = conn.call_method(
        Some(SYSTEMD),
        SYSTEMD_PATH,
        manager,
        "ResetFailedUnit",
        &(UNIT,),
    );
    match reset.await {
        Err(e) if crate::error::name(&e).is_none_or(|n| n != NO_SUCH_UNIT) => {
            log::warn!("remote desktop, ResetFailedUnit: {e}");
        }
        _ => {}
    }
    told("StartUnit", job("StartUnit").await)
}

fn session() -> Result<Connection, String> {
    crate::session().map_err(|e| e.to_string())
}

/// A call's reply as the user is told it: a method error's message, or the error itself.
fn told(what: &str, reply: zbus::Result<zbus::Message>) -> Result<(), String> {
    let e = match reply {
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    log::warn!("remote desktop, {what}: {e}");
    Err(crate::error::message(&e).map_or_else(|| e.to_string(), String::from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peer::tests::{bus, sandboxed_proc};
    use std::collections::HashMap;
    use zbus::{OwnedVariant, Variant};

    fn owned(v: Variant<'_>) -> OwnedVariant {
        v.try_to_owned().unwrap()
    }

    fn monitor(result: &str, code: &str, status: &str) -> Ended {
        let env = HashMap::from([
            ("MONITOR_SERVICE_RESULT", result),
            ("MONITOR_EXIT_CODE", code),
            ("MONITOR_EXIT_STATUS", status),
        ]);
        Ended::from_monitor(|k| env.get(k).map(|v| v.to_string()))
    }

    fn notice(ended: &Ended) -> Option<String> {
        failed_notice(ended, true, true)
    }

    #[test]
    fn a_library_that_did_not_load_is_named_as_the_reason() {
        assert_eq!(
            notice(&monitor("start-limit-hit", "exited", "127")).as_deref(),
            Some("A library it needs did not load. The journal has the details.")
        );
        assert_eq!(
            notice(&Ended::from_main("exit-code".into(), libc::CLD_EXITED, 127)).as_deref(),
            Some("A library it needs did not load. The journal has the details.")
        );
    }

    #[test]
    fn another_exit_status_is_named_by_its_number() {
        assert_eq!(
            notice(&monitor("start-limit-hit", "exited", "1")).as_deref(),
            Some("It stopped with status 1. The journal has the details.")
        );
    }

    #[test]
    fn a_signal_or_a_start_limit_without_an_exit_reads_as_crashing() {
        let crashing = Some("It kept crashing. The journal has the details.");
        assert_eq!(
            notice(&monitor("start-limit-hit", "dumped", "SEGV")).as_deref(),
            crashing
        );
        assert_eq!(
            notice(&monitor("signal", "killed", "KILL")).as_deref(),
            crashing
        );
        let limit = Ended::from_monitor(|k| {
            (k == "MONITOR_SERVICE_RESULT").then(|| "start-limit-hit".to_string())
        });
        assert_eq!(limit.exit, Exit::Unknown);
        assert_eq!(notice(&limit).as_deref(), crashing);
        assert_eq!(
            Ended::from_main("signal".into(), libc::CLD_KILLED, libc::SIGSEGV).exit,
            Exit::Signal
        );
    }

    #[test]
    fn no_notice_for_a_held_name_a_clean_stop_a_server_turned_off_or_an_ending_session() {
        assert_eq!(notice(&monitor("exit-code", "exited", "75")), None);
        assert_eq!(notice(&Ended::from_main("success".into(), 0, 0)), None);
        let library = monitor("start-limit-hit", "exited", "127");
        assert_eq!(failed_notice(&library, false, true), None);
        assert_eq!(failed_notice(&library, true, false), None);
    }

    #[test]
    fn clients_parse_from_the_bus_signature() {
        let wire = vec![(
            "192.168.1.30:51234".to_string(),
            "user".to_string(),
            1_762_000_000u64,
        )];
        let clients = owned(Variant::from(wire));
        assert_eq!(clients.value_signature(), "a(sst)");
        let props = HashMap::from([
            (
                "Listening".to_string(),
                owned(Variant::from("0.0.0.0:3389")),
            ),
            ("Clients".to_string(), clients),
            ("Encoder".to_string(), owned(Variant::from("VA-API H.264"))),
            ("Fingerprint".to_string(), owned(Variant::from("AB:CD"))),
            ("Thumbprint".to_string(), owned(Variant::from("abcd"))),
            ("Locked".to_string(), owned(Variant::from(true))),
        ]);
        assert_eq!(
            from_props(&props),
            Status {
                listening: "0.0.0.0:3389".into(),
                clients: vec![Client {
                    address: "192.168.1.30:51234".into(),
                    user: "user".into(),
                    since: 1_762_000_000,
                }],
                encoder: "VA-API H.264".into(),
                encoders: Vec::new(),
                fingerprint: "AB:CD".into(),
                thumbprint: "abcd".into(),
                locked: true,
                last_refused: None,
            }
        );
        assert_eq!(
            from_props(&HashMap::new()),
            Status::default(),
            "a missing property reads empty"
        );
    }

    #[test]
    fn the_last_refusal_parses_from_the_bus_signature() {
        let read = |address: &str, why: &str| {
            let wire = owned(Variant::from((address, 1_762_000_000u64, why)));
            assert_eq!(wire.value_signature(), "(sts)");
            from_props(&HashMap::from([("LastRefused".to_string(), wire)])).last_refused
        };
        assert_eq!(
            read("192.0.2.7", "nla"),
            Some(Refused {
                address: "192.0.2.7".into(),
                at: 1_762_000_000,
                why: Refusal::Nla,
            })
        );
        assert_eq!(
            read("2001:db8::1", "a-reason-from-a-newer-server").map(|r| r.why),
            Some(Refusal::Other)
        );
        assert_eq!(read("", ""), None, "none yet");
        assert_eq!(read("<b>192.0.2.7</b>", "nla"), None, "only an IP address");
    }

    #[test]
    fn every_refusal_but_other_round_trips_through_its_name() {
        use Refusal::*;
        let known = [
            Nla,
            WrongPassword,
            OtherUser,
            NoPassword,
            NotAllowed,
            BackedOff,
            Paused,
            Full,
            LoggingIn,
            TimedOut,
        ];
        for r in known {
            // A new variant fails to compile here until it joins `known`.
            match r {
                Nla | WrongPassword | OtherUser | NoPassword | NotAllowed | BackedOff | Paused
                | Full | LoggingIn | TimedOut => {}
                Other => unreachable!(),
            }
            assert_ne!(r.name(), Other.name(), "{r:?} has a name of its own");
            assert_eq!(Refusal::from_name(r.name()), r);
        }
        assert_eq!(Refusal::from_name(Other.name()), Other);
    }

    #[test]
    fn encoders_parse_from_the_bus() {
        let wire = owned(Variant::from(vec!["vaapi", "software", "none"]));
        assert_eq!(wire.value_signature(), "as");
        let props = HashMap::from([("Encoders".to_string(), wire)]);
        assert_eq!(from_props(&props).encoders, ["vaapi", "software", "none"]);
    }

    struct FakeServer;

    #[zbus::interface(name = "org.reprise.RemoteDesktop")]
    impl FakeServer {
        #[zbus(property)]
        fn listening(&self) -> String {
            "0.0.0.0:3389".into()
        }
        #[zbus(property)]
        fn clients(&self) -> Vec<(String, String, u64)> {
            vec![("192.168.1.30:51234".into(), "user".into(), 1_762_000_000)]
        }
        #[zbus(property)]
        fn encoder(&self) -> String {
            "VA-API H.264".into()
        }
        #[zbus(property)]
        fn fingerprint(&self) -> String {
            "AB:CD".into()
        }
    }

    #[test]
    fn the_status_is_read_from_the_server_and_none_while_it_is_off() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async move {
            let connect = || crate::testbus::connect(&bus.1);
            let conn = connect().await;
            assert_eq!(read(&conn).await, None, "nothing owns the name");
            let server = connect().await;
            crate::testbus::serve(&server, PATH, FakeServer).await;
            server.request_name(NAME).await.unwrap();
            let status = read(&conn).await.expect("the server answers");
            assert_eq!(status.listening, "0.0.0.0:3389");
            assert_eq!(status.clients.len(), 1);
            assert_eq!(status.clients[0].user, "user");
        });
    }

    struct OlderServer(std::sync::Arc<std::sync::atomic::AtomicBool>);

    #[zbus::interface(name = "org.reprise.RemoteDesktop")]
    impl OlderServer {
        fn session_ending(&self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn a_client_that_already_left_counts_as_disconnected() {
        let gone = Error::NoClient("no client at 192.0.2.8:1".into());
        assert_eq!(zbus::DBusError::name(&gone).as_str(), NO_CLIENT);
        assert_eq!(
            disconnected(Err(crate::error::reply(NO_CLIENT, "gone"))),
            Ok(())
        );
        let e = crate::error::reply("org.freedesktop.DBus.Error.Failed", "the server is busy");
        assert_eq!(disconnected(Err(e)), Err("the server is busy".into()));
    }

    #[test]
    fn a_failed_call_tells_the_servers_message() {
        let e = crate::error::reply(
            "org.freedesktop.DBus.Error.Failed",
            "no client at 192.0.2.8:1",
        );
        assert_eq!(
            told("DisconnectClient", Err(e)),
            Err("no client at 192.0.2.8:1".into())
        );
    }

    /// systemd's manager as `set_enabled` calls it: notes each method, and has not loaded the
    /// unit when its failed state is reset.
    #[derive(Clone, Default)]
    struct Manager(std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>);

    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "org.freedesktop.systemd1")]
    enum ManagerError {
        NoSuchUnit(String),
    }

    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl Manager {
        fn enable_unit_files(&self, _units: Vec<String>, _runtime: bool, _force: bool) {
            self.0.lock().unwrap().push("EnableUnitFiles");
        }
        fn disable_unit_files(&self, _units: Vec<String>, _runtime: bool) {
            self.0.lock().unwrap().push("DisableUnitFiles");
        }
        fn reload(&self) {
            self.0.lock().unwrap().push("Reload");
        }
        fn reset_failed_unit(&self, unit: String) -> Result<(), ManagerError> {
            self.0.lock().unwrap().push("ResetFailedUnit");
            Err(ManagerError::NoSuchUnit(format!("Unit {unit} not loaded.")))
        }
        fn start_unit(&self, _unit: String, _mode: String) {
            self.0.lock().unwrap().push("StartUnit");
        }
        fn stop_unit(&self, _unit: String, _mode: String) {
            self.0.lock().unwrap().push("StopUnit");
        }
    }

    #[test]
    fn turning_it_on_resets_the_units_failed_state_before_the_start() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async move {
            let connect = || crate::testbus::connect(&bus.1);
            let conn = connect().await;
            let systemd = connect().await;
            let manager = Manager::default();
            crate::testbus::serve(&systemd, SYSTEMD_PATH, manager.clone()).await;
            systemd.request_name(SYSTEMD).await.unwrap();
            assert_eq!(set_enabled_on(&conn, true).await, Ok(()));
            assert_eq!(set_enabled_on(&conn, false).await, Ok(()));
            assert_eq!(
                *manager.0.lock().unwrap(),
                [
                    "EnableUnitFiles",
                    "Reload",
                    "ResetFailedUnit",
                    "StartUnit",
                    "DisableUnitFiles",
                    "Reload",
                    "StopUnit"
                ]
            );
        });
    }

    #[test]
    fn power_ending_on_a_server_without_it_ends_the_session_instead() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async move {
            let connect = || crate::testbus::connect(&bus.1);
            let conn = connect().await;
            let server = connect().await;
            let told = std::sync::Arc::default();
            let older = OlderServer(std::sync::Arc::clone(&told));
            crate::testbus::serve(&server, PATH, older).await;
            server.request_name(NAME).await.unwrap();
            assert_eq!(power_ending_on(&conn).await, Ok(()));
            assert!(told.load(std::sync::atomic::Ordering::SeqCst));
        });
    }

    #[test]
    fn a_sandboxed_owner_of_the_name_is_not_the_server() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async move {
            let connect = || crate::testbus::connect(&bus.1);
            let conn = connect().await;
            let server = connect().await;
            server.request_name(NAME).await.unwrap();
            let proc = sandboxed_proc();
            assert!(server_under(&conn, proc.path()).await.is_err());
            assert_eq!(
                server_under(&conn, std::path::Path::new("/proc")).await,
                Ok(server.unique_name().unwrap().to_string())
            );
        });
    }
}
