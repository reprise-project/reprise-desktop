//! cups-pk-helper, a system service that makes the admin requests as root once polkit says yes.
//! cups.rs tries the socket's peer credentials first and comes here only when cupsd says no.

use reprisebus::mutex::lock;
use reprisekit::tr;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use reprisebus::polkit::{PROMPT_TIMEOUT, Refusal, asking};

use crate::cups::{Error, Result};

const DEST: &str = "org.opensuse.CupsPkHelper.Mechanism";
const PATH: &str = "/";
const IFACE: &str = "org.opensuse.CupsPkHelper.Mechanism";
/// What the service answers when polkit said no: the password prompt was
/// dismissed, or the password was wrong.
const NOT_PRIVILEGED: &str = "org.opensuse.CupsPkHelper.Mechanism.NotPrivileged";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    PrinterAdd {
        name: String,
        uri: String,
        ppd: String,
        info: String,
        location: String,
    },
    PrinterAddWithPpdFile {
        name: String,
        uri: String,
        file: String,
        info: String,
        location: String,
    },
    PrinterSetDevice(String, String),
    PrinterSetDefault(String),
    PrinterSetEnabled(String, bool),
    PrinterSetAcceptJobs(String, bool),
    PrinterRename(String, String),
    PrinterDelete(String),
    PrinterSetInfo(String, String),
    PrinterSetLocation(String, String),
    PrinterSetShared(String, bool),
    /// Sets the option's Default line in the queue's PPD.
    PrinterAddOption(String, String, Vec<String>),
    PrinterAddOptionDefault(String, String, Vec<String>),
    JobCancelPurge(i32, bool),
    JobRestart(i32),
    JobSetHoldUntil(i32, String),
}

impl Call {
    pub fn method(&self) -> &'static str {
        match self {
            Call::PrinterAdd { .. } => "PrinterAdd",
            Call::PrinterAddWithPpdFile { .. } => "PrinterAddWithPpdFile",
            Call::PrinterSetDevice(..) => "PrinterSetDevice",
            Call::PrinterSetDefault(_) => "PrinterSetDefault",
            Call::PrinterSetEnabled(..) => "PrinterSetEnabled",
            Call::PrinterSetAcceptJobs(..) => "PrinterSetAcceptJobs",
            Call::PrinterRename(..) => "PrinterRename",
            Call::PrinterDelete(_) => "PrinterDelete",
            Call::PrinterSetInfo(..) => "PrinterSetInfo",
            Call::PrinterSetLocation(..) => "PrinterSetLocation",
            Call::PrinterSetShared(..) => "PrinterSetShared",
            Call::PrinterAddOption(..) => "PrinterAddOption",
            Call::PrinterAddOptionDefault(..) => "PrinterAddOptionDefault",
            Call::JobCancelPurge(..) => "JobCancelPurge",
            Call::JobRestart(_) => "JobRestart",
            Call::JobSetHoldUntil(..) => "JobSetHoldUntil",
        }
    }
}

pub trait Helper: Send + Sync + std::fmt::Debug {
    fn installed(&self) -> bool;
    fn call(&self, call: &Call) -> Result<()>;
    fn devices(&self, timeout: i32, exclude: &[&str]) -> Result<BTreeMap<String, String>>;
}

pub fn run(h: &dyn Helper, calls: &[Call]) -> Result<()> {
    calls.iter().try_for_each(|c| h.call(c))
}

fn outcome(method: &str, error: &str) -> Result<()> {
    if error.is_empty() {
        return Ok(());
    }
    log::warn!("{method}: {error}");
    // A refusal that sets no status of its own leaves the last request's.
    if error == "successful-ok" {
        return Err(Error::Refused(tr!("pkhelper-failed")));
    }
    Err(Error::Refused(crate::cups::sentence(error)))
}

fn bus_error(method: &str, e: zbus::Error) -> Error {
    describe(method, e, reprisebus::polkit::dismissed)
}

fn describe(method: &str, e: zbus::Error, dismissed: impl FnOnce() -> bool) -> Error {
    match reprisebus::polkit::refusal(&e, |n| n == NOT_PRIVILEGED, dismissed) {
        Some(Refusal::Dismissed) => return Error::Dismissed,
        Some(Refusal::Denied) => return Error::NotAuthorized,
        Some(Refusal::TimedOut) if reprisebus::polkit::gave_up(&e) => {
            return Error::Refused(reprisekit::kit_tr!("polkit-gave-up"));
        }
        Some(Refusal::TimedOut) | None => {}
    }
    log::warn!("{method}: {e}");
    Error::Refused(tr!("pkhelper-failed-with", why = e.to_string()))
}

#[derive(Debug, Default)]
pub struct Bus {
    conn: Mutex<Option<zbus::Connection>>,
}

impl Bus {
    fn conn(&self) -> Result<zbus::Connection> {
        let mut c = lock(&self.conn);
        if let Some(c) = c.as_ref() {
            return Ok(c.clone());
        }
        let conn = reprisebus::connect(zbus::connection::Builder::system())
            .map_err(|e| Error::Refused(tr!("pkhelper-no-bus", why = e.to_string())))?;
        *c = Some(conn.clone());
        Ok(conn)
    }

    fn proxy(&self) -> Result<zbus::Proxy<'static>> {
        let conn = self.conn()?;
        reprisebus::wait(
            zbus::proxy::Builder::new(&conn)
                .destination(DEST)
                .path(PATH)
                .interface(IFACE)
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build(),
        )
        .map_err(|e| bus_error("proxy", e))
    }

    fn send<B>(&self, method: &str, body: &B) -> Result<()>
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        let proxy = self.proxy()?;
        let call = || {
            let call = proxy.call_with_flags(
                method,
                zbus::proxy::MethodFlags::ALLOW_INTERACTIVE_AUTH,
                body,
            );
            reprisebus::wait(asking(PROMPT_TIMEOUT, true, call)).map(Option::unwrap_or_default)
        };
        send_with(method, call, || self.running())
    }

    fn running(&self) -> bool {
        let Ok(conn) = self.conn() else {
            return false;
        };
        let Ok(name) = zbus::names::BusName::try_from(DEST) else {
            return false;
        };
        reprisebus::wait(async {
            match zbus::fdo::DBusProxy::new(&conn).await {
                Ok(d) => d.name_has_owner(name).await.unwrap_or(false),
                Err(_) => false,
            }
        })
    }
}

/// `call` once more when the service quit under it. cups-pk-helper exits 30 s after
/// its last request, counted through a password prompt, so a call queued behind
/// one can reach it as it goes: the bus answers NoReply, or the instance, its
/// object already gone, UnknownMethod. The service is bus-activated, so a send
/// after the old instance left starts a new one.
fn send_with(
    method: &str,
    call: impl FnMut() -> zbus::Result<String>,
    running: impl Fn() -> bool,
) -> Result<()> {
    let error = resent(method, call, running)?;
    outcome(method, &error)
}

/// [`send_with`]'s answer before its outcome is read.
fn resent<T>(
    method: &str,
    mut call: impl FnMut() -> zbus::Result<T>,
    running: impl Fn() -> bool,
) -> Result<T> {
    match call() {
        Err(e) if quit_under(&e, running) => {
            log::info!("{method}: cups-pk-helper quit under the call ({e}), sending it again");
            call()
        }
        r => r,
    }
    .map_err(|e| bus_error(method, e))
}

/// How long an instance that dropped its object may take to leave the bus.
const LEAVING: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether `e` came from an instance that was exiting, and it has left. NoReply
/// from a running service is a prompt left open past the call's timeout.
fn quit_under(e: &zbus::Error, running: impl Fn() -> bool) -> bool {
    match reprisebus::error::name(e).as_deref() {
        Some("org.freedesktop.DBus.Error.NoReply") => !running(),
        Some("org.freedesktop.DBus.Error.UnknownMethod") => {
            let until = std::time::Instant::now() + LEAVING;
            while running() {
                if std::time::Instant::now() >= until {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            true
        }
        _ => false,
    }
}

impl Helper for Bus {
    fn installed(&self) -> bool {
        let Ok(conn) = self.conn() else {
            return false;
        };
        let Ok(dbus) = reprisebus::wait(zbus::fdo::DBusProxy::new(&conn)) else {
            return false;
        };
        let has = |names: Vec<zbus::names::OwnedBusName>| names.iter().any(|n| n.as_str() == DEST);
        reprisebus::wait(dbus.list_activatable_names()).is_ok_and(has)
            || reprisebus::wait(dbus.list_names()).is_ok_and(has)
    }

    fn call(&self, call: &Call) -> Result<()> {
        let m = call.method();
        match call {
            Call::PrinterAdd {
                name,
                uri,
                ppd: file,
                info,
                location,
            }
            | Call::PrinterAddWithPpdFile {
                name,
                uri,
                file,
                info,
                location,
            } => self.send(m, &(name, uri, file, info, location)),
            Call::PrinterSetDefault(n) | Call::PrinterDelete(n) => self.send(m, &(n,)),
            Call::PrinterSetDevice(n, s)
            | Call::PrinterRename(n, s)
            | Call::PrinterSetInfo(n, s)
            | Call::PrinterSetLocation(n, s) => self.send(m, &(n, s)),
            Call::PrinterSetEnabled(n, b) | Call::PrinterSetShared(n, b) => self.send(m, &(n, b)),
            Call::PrinterSetAcceptJobs(n, b) => self.send(m, &(n, b, "")),
            Call::PrinterAddOption(n, o, v) | Call::PrinterAddOptionDefault(n, o, v) => {
                self.send(m, &(n, o, v))
            }
            Call::JobCancelPurge(id, purge) => self.send(m, &(id, purge)),
            Call::JobRestart(id) => self.send(m, &(id,)),
            Call::JobSetHoldUntil(id, when) => self.send(m, &(id, when)),
        }
    }

    fn devices(&self, timeout: i32, exclude: &[&str]) -> Result<BTreeMap<String, String>> {
        let none: &[&str] = &[];
        let proxy = self.proxy()?;
        let body = (timeout, 0i32, none, exclude);
        // The search runs for `timeout` seconds once the prompt is answered.
        let limit = PROMPT_TIMEOUT + Duration::from_secs(u64::try_from(timeout).unwrap_or(0));
        let call = || {
            let call = proxy.call_with_flags(
                "DevicesGet",
                zbus::proxy::MethodFlags::ALLOW_INTERACTIVE_AUTH,
                &body,
            );
            reprisebus::wait(asking(limit, true, call)).map(Option::unwrap_or_default)
        };
        let (error, found): (String, BTreeMap<String, String>) =
            resent("DevicesGet", call, || self.running())?;
        outcome("DevicesGet", &error).map(|()| found)
    }
}

/// DevicesGet's dictionary as one map per device, in the service's
/// order: "device-uri:3" is the fourth device's address.
pub fn devices_from(found: &BTreeMap<String, String>) -> Vec<BTreeMap<String, String>> {
    let mut by: BTreeMap<usize, BTreeMap<String, String>> = BTreeMap::new();
    for (k, v) in found {
        if let Some((attr, i)) = k.rsplit_once(':')
            && let Ok(i) = i.parse::<usize>()
        {
            by.entry(i).or_default().insert(attr.to_string(), v.clone());
        }
    }
    by.into_values().collect()
}

#[cfg(test)]
pub mod fake {
    use super::*;

    #[derive(Debug, Default)]
    pub struct Fake {
        pub installed: bool,
        pub answer: Option<Error>,
        /// The calls before this many go through; `answer` answers the rest.
        pub answer_from: usize,
        pub calls: Mutex<Vec<Call>>,
        pub found: BTreeMap<String, String>,
        /// How many DevicesGet calls, each a password prompt, were made.
        pub scans: Mutex<usize>,
    }

    impl Fake {
        pub fn installed() -> Fake {
            Fake {
                installed: true,
                ..Fake::default()
            }
        }

        pub fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Helper for Fake {
        fn installed(&self) -> bool {
            self.installed
        }

        fn call(&self, call: &Call) -> Result<()> {
            let mut calls = self.calls.lock().unwrap();
            calls.push(call.clone());
            match calls.len() > self.answer_from {
                true => self.answer.clone().map_or(Ok(()), Err),
                false => Ok(()),
            }
        }

        fn devices(&self, _: i32, _: &[&str]) -> Result<BTreeMap<String, String>> {
            *self.scans.lock().unwrap() += 1;
            Ok(self.found.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::error::reply;

    #[test]
    fn the_error_argument_is_the_outcome() {
        assert_eq!(outcome("PrinterDelete", ""), Ok(()));
        assert_eq!(
            outcome("PrinterDelete", "printer not found"),
            Err(Error::Refused("Printer not found.".into()))
        );
        assert_eq!(
            outcome("PrinterRename", "successful-ok"),
            Err(Error::Refused(
                "cups-pk-helper could not make the change.".into()
            ))
        );
    }

    #[test]
    fn not_privileged_is_a_dismissal_or_a_refusal() {
        let error = |name| reply(name, "Not authorized");
        let not_privileged = || error(NOT_PRIVILEGED);
        assert_eq!(
            describe("PrinterDelete", not_privileged(), || true),
            Error::Dismissed
        );
        assert_eq!(
            describe("PrinterDelete", not_privileged(), || false),
            Error::NotAuthorized
        );
        let other = describe(
            "PrinterDelete",
            error("org.opensuse.CupsPkHelper.Mechanism.CupsError"),
            || panic!("only NotPrivileged asks whether the prompt was dismissed"),
        );
        assert!(matches!(other, Error::Refused(_)));
    }

    #[test]
    fn a_call_that_gave_up_says_the_change_may_not_have_been_made() {
        let late = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert_eq!(
            describe("PrinterAdd", late, || panic!("a timeout is no dismissal")),
            Error::Refused(reprisekit::kit_tr!("polkit-gave-up"))
        );
    }

    fn no_reply() -> zbus::Error {
        reply(
            "org.freedesktop.DBus.Error.NoReply",
            "Remote peer disconnected",
        )
    }

    #[test]
    fn a_call_an_exiting_instance_lost_is_sent_after_it_leaves() {
        let mut sent = 0;
        let call = || {
            sent += 1;
            if sent == 1 {
                Err(reply(
                    "org.freedesktop.DBus.Error.UnknownMethod",
                    "Object does not exist at path \u{201c}/\u{201d}",
                ))
            } else {
                Ok(String::new())
            }
        };
        let asked = std::cell::Cell::new(0);
        let running = || {
            asked.set(asked.get() + 1);
            asked.get() < 3
        };
        assert_eq!(send_with("PrinterSetEnabled", call, running), Ok(()));
        assert_eq!(sent, 2, "sent again once the old instance left");
        assert_eq!(asked.get(), 3, "waited while it was still on the bus");
    }

    #[test]
    fn a_call_the_service_quit_under_is_sent_again() {
        let mut sent = 0;
        let call = || {
            sent += 1;
            if sent == 1 {
                Err(no_reply())
            } else {
                Ok(String::new())
            }
        };
        assert_eq!(send_with("PrinterSetEnabled", call, || false), Ok(()));
        assert_eq!(sent, 2, "the second send reaches the started service");
    }

    #[test]
    fn no_reply_from_a_running_service_is_not_sent_again() {
        let mut sent = 0;
        let call = || {
            sent += 1;
            Err(no_reply())
        };
        let r = send_with("PrinterSetEnabled", call, || true);
        assert!(matches!(r, Err(Error::Refused(_))), "{r:?}");
        assert_eq!(sent, 1, "a prompt left open too long is not asked again");
    }

    #[test]
    fn a_failed_call_stops_the_rest() {
        let f = fake::Fake {
            answer: Some(Error::NotAuthorized),
            ..fake::Fake::installed()
        };
        let r = run(
            &f,
            &[
                Call::PrinterDelete("A".into()),
                Call::PrinterDelete("B".into()),
            ],
        );
        assert_eq!(r, Err(Error::NotAuthorized));
        assert_eq!(f.calls(), [Call::PrinterDelete("A".into())]);
    }

    #[test]
    fn found_devices_group_by_their_index() {
        let found: BTreeMap<String, String> = [
            ("device-uri:0", "usb://HP/LaserJet"),
            ("device-class:0", "direct"),
            ("device-uri:10", "socket://10.0.0.9"),
            ("device-uri:2", "ipp://10.0.0.5/ipp/print"),
            ("device-info:2", "Lab"),
            ("junk", "x"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let d = devices_from(&found);
        assert_eq!(d.len(), 3);
        assert_eq!(d[0]["device-uri"], "usb://HP/LaserJet");
        assert_eq!(d[0]["device-class"], "direct");
        assert_eq!(d[1]["device-info"], "Lab");
        assert_eq!(d[2]["device-uri"], "socket://10.0.0.9");
    }
}
