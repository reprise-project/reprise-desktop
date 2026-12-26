//! fprintd on the system bus: whether a user has a finger, and the caller's own fingers.
//! Verification runs in PAM (`pam_fprintd`), never here.

use std::cell::Cell;

use crate::METHOD_TIMEOUT;
use crate::polkit::{self, PROMPT_TIMEOUT};
use futures_util::StreamExt;
use futures_util::future::{AbortHandle, AbortRegistration, Abortable};
use zbus::{Connection, OwnedObjectPath, Proxy};

pub const NAME: &str = "net.reactivated.Fprint";
const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
const MANAGER: &str = "net.reactivated.Fprint.Manager";
const DEVICE: &str = "net.reactivated.Fprint.Device";

/// [`enrolled`], blocking, each call cut off after 5 s (false).
pub fn has_finger(user: &str) -> bool {
    zbus::block_on(async {
        let Ok(conn) =
            zbus::connection::Builder::system().method_timeout(METHOD_TIMEOUT).build().await
        else {
            return false;
        };
        enrolled(&conn, user).await
    })
}

/// On the default reader. False without fprintd or a reader, or when the caller may not ask about
/// `user`.
pub async fn enrolled(conn: &Connection, user: &str) -> bool {
    let device = match default_device(conn).await {
        Ok(d) => d,
        Err(e) => {
            log::info!("fprint: no fingerprint reader ({e})");
            return false;
        }
    };
    match device.call::<_, _, Vec<String>>("ListEnrolledFingers", &(user,)).await {
        Ok(fingers) => !fingers.is_empty(),
        Err(e) => {
            log::info!("fprint: no enrolled finger for {user} ({e})");
            false
        }
    }
}

async fn default_device(conn: &Connection) -> zbus::Result<Proxy<'static>> {
    let manager = Proxy::new(conn, NAME, MANAGER_PATH, MANAGER).await?;
    let path: OwnedObjectPath = manager.call("GetDefaultDevice", &()).await?;
    Proxy::new(conn, NAME, path, DEVICE).await
}

fn error_name(e: &zbus::Error) -> Option<String> {
    crate::error::name(e).map(|n| n.to_string())
}

const NO_SERVICE: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
const NO_DEVICE: &str = "net.reactivated.Fprint.Error.NoSuchDevice";
const NO_PRINTS: &str = "net.reactivated.Fprint.Error.NoEnrolledPrints";
const DENIED: &str = "net.reactivated.Fprint.Error.PermissionDenied";

/// The default reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reader {
    pub name: String,
    /// The reader takes a swiped finger, not one laid on it.
    pub swipe: bool,
    /// Scans to add a finger; 0 when the reader doesn't say.
    pub stages: u32,
    /// The caller's, by fprintd's names.
    pub fingers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    NoService,
    NoReader,
    /// polkit refused the read: the caller is outside the seat's active session.
    NotAuthorized,
    /// fprintd failed or gave no answer in time.
    Silent,
    Reader(Reader),
}

/// [`read_on`], blocking, each call cut off after 5 s.
pub fn read() -> Found {
    match crate::system() {
        Ok(conn) => crate::wait(read_on(&conn)),
        Err(e) => {
            log::warn!("no system bus ({e})");
            Found::Silent
        }
    }
}

pub async fn read_on(conn: &Connection) -> Found {
    let missing = |e: zbus::Error| match error_name(&e).as_deref() {
        Some(NO_SERVICE) => Found::NoService,
        Some(NO_DEVICE) => Found::NoReader,
        Some(DENIED) => Found::NotAuthorized,
        _ => {
            log::warn!("fprint: the reader can't be read ({e})");
            Found::Silent
        }
    };
    let device = match default_device(conn).await {
        Ok(d) => d,
        Err(e) => return missing(e),
    };
    let fingers = match device.call::<_, _, Vec<String>>("ListEnrolledFingers", &("",)).await {
        Ok(f) => f,
        Err(e) if error_name(&e).as_deref() == Some(NO_PRINTS) => Vec::new(),
        Err(e) => return missing(e),
    };
    let props = match crate::props(conn, NAME, device.path().as_str(), DEVICE).await {
        Ok(p) => p,
        Err(e) => return missing(e),
    };
    let Some(name) = crate::prop::<String>(&props, "name") else {
        return missing(zbus::Error::MissingField);
    };
    let stages = crate::prop::<i32>(&props, "num-enroll-stages");
    let stages = stages.and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    let swipe = crate::prop::<String>(&props, "scan-type").is_some_and(|t| t == "swipe");
    Found::Reader(Reader { name, swipe, stages, fingers })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// polkit refused, or its password prompt was cancelled.
    NotAuthorized,
    /// Another program holds the reader.
    InUse,
    /// The password prompt was open too long.
    TimedOut,
    Failed,
}

fn refusal(doing: &str, e: &zbus::Error) -> Refusal {
    if crate::polkit::gave_up(e) {
        log::warn!("fprint: {doing}: {e}");
        return Refusal::TimedOut;
    }
    match error_name(e).as_deref() {
        Some(DENIED) => Refusal::NotAuthorized,
        Some("net.reactivated.Fprint.Error.AlreadyInUse") => Refusal::InUse,
        _ => {
            log::warn!("fprint: {doing}: {e}");
            Refusal::Failed
        }
    }
}

async fn asking(work: impl AsyncFnOnce(Connection) -> Result<(), Refusal>) -> Result<(), Refusal> {
    let built = zbus::connection::Builder::system().method_timeout(METHOD_TIMEOUT).build().await;
    match built {
        Ok(conn) => work(conn).await,
        Err(e) => Err(refusal("system bus", &e)),
    }
}

/// fprintd may ask for a password first; given up on after [`PROMPT_TIMEOUT`].
async fn interactive(device: &Proxy<'_>, method: &str, arg: Option<&str>) -> zbus::Result<()> {
    match arg {
        Some(a) => polkit::call(device, method, &(a,), PROMPT_TIMEOUT).await,
        None => polkit::call(device, method, &(), PROMPT_TIMEOUT).await,
    }
}

/// By fprintd's name, or all of the caller's fingers with `None`. Blocks.
pub fn delete(finger: Option<&str>) -> Result<(), Refusal> {
    zbus::block_on(asking(async |conn| delete_on(&conn, finger).await))
}

pub async fn delete_on(conn: &Connection, finger: Option<&str>) -> Result<(), Refusal> {
    let device = default_device(conn).await.map_err(|e| refusal("no reader", &e))?;
    interactive(&device, "Claim", Some("")).await.map_err(|e| refusal("claim", &e))?;
    let deleted = match finger {
        Some(f) => interactive(&device, "DeleteEnrolledFinger", Some(f)).await,
        None => interactive(&device, "DeleteEnrolledFingers2", None).await,
    }
    .map_err(|e| refusal("delete", &e));
    if let Err(e) = device.call::<_, _, ()>("Release", &()).await {
        log::debug!("fprint: release: {e}");
    }
    deleted
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Adding {
    /// The reader waits for the finger.
    Started,
    /// fprintd's result for a scan; `done` ends the add.
    Status { result: String, done: bool },
}

/// Stops an add from another thread, also when dropped.
pub struct Stop(AbortHandle);

pub struct StopSignal(AbortRegistration);

impl Stop {
    pub fn new() -> (Stop, StopSignal) {
        let (handle, registration) = AbortHandle::new_pair();
        (Stop(handle), StopSignal(registration))
    }

    pub fn stop(&self) {
        self.0.abort();
    }
}

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// `finger` is fprintd's name. Blocks, telling `tell` each step, until fprintd is done or `stop`
/// is stopped.
pub fn add(finger: &str, stop: StopSignal, tell: impl FnMut(Adding)) -> Result<(), Refusal> {
    zbus::block_on(asking(async |conn| add_on(&conn, finger, stop, tell).await))
}

pub async fn add_on(
    conn: &Connection,
    finger: &str,
    stop: StopSignal,
    mut tell: impl FnMut(Adding),
) -> Result<(), Refusal> {
    let device = default_device(conn).await.map_err(|e| refusal("no reader", &e))?;
    let (claimed, started) = (Cell::new(false), Cell::new(false));
    let run = async {
        interactive(&device, "Claim", Some("")).await.map_err(|e| refusal("claim", &e))?;
        claimed.set(true);
        let rule = crate::On::signal(device.path().as_str(), DEVICE, "EnrollStatus");
        let (mut status, lost) = crate::owner_stream(conn, NAME, &[rule], true).await;
        if let Some(e) = lost {
            return Err(refusal("follow", &e));
        }
        interactive(&device, "EnrollStart", Some(finger))
            .await
            .map_err(|e| refusal("start", &e))?;
        started.set(true);
        tell(Adding::Started);
        while let Some(crate::Signal::Message(msg)) = status.next().await {
            let Ok((result, done)) = msg.body().deserialize::<(String, bool)>() else {
                continue;
            };
            tell(Adding::Status { result, done });
            if done {
                return Ok(());
            }
        }
        log::warn!("fprint: the reader stopped answering");
        Err(Refusal::Failed)
    };
    let added = Abortable::new(run, stop.0).await.unwrap_or(Ok(()));
    // fprintd wants EnrollStop after the final status as well as on a stop.
    if started.get()
        && let Err(e) = device.call::<_, _, ()>("EnrollStop", &()).await
    {
        log::debug!("fprint: stop: {e}");
    }
    // A claim cut short by the stop ends with this connection.
    if claimed.get()
        && let Err(e) = device.call::<_, _, ()>("Release", &()).await
    {
        log::debug!("fprint: release: {e}");
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testbus::bus;

    use crate::testbus::connect;

    const DEVICE_PATH: &str = "/net/reactivated/Fprint/Device/0";

    struct Manager;

    #[zbus::interface(name = "net.reactivated.Fprint.Manager")]
    impl Manager {
        fn get_default_device(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from(DEVICE_PATH).unwrap()
        }
    }

    struct FakeDevice(Vec<String>);

    #[zbus::interface(name = "net.reactivated.Fprint.Device")]
    impl FakeDevice {
        fn list_enrolled_fingers(&self, user: &str) -> Vec<String> {
            if user == "someone" { self.0.clone() } else { Vec::new() }
        }
    }

    fn ask(fingers: Option<&[&str]>, user: &str) -> bool {
        let bus = bus();
        zbus::block_on(async move {
            let _fprintd = match fingers {
                Some(fingers) => {
                    let c = connect(&bus.1).await;
                    crate::testbus::serve(&c, MANAGER_PATH, Manager).await;
                    let device = FakeDevice(fingers.iter().map(|f| f.to_string()).collect());
                    crate::testbus::serve(&c, DEVICE_PATH, device).await;
                    c.request_name(NAME).await.unwrap();
                    Some(c)
                }
                None => None,
            };
            let conn = connect(&bus.1).await;
            enrolled(&conn, user).await
        })
    }

    #[test]
    fn a_user_with_a_finger_has_one_enrolled() {
        assert!(ask(Some(&["right-index-finger"]), "someone"));
        assert!(!ask(Some(&["right-index-finger"]), "other"));
        assert!(!ask(Some(&[]), "someone"));
        assert!(!ask(None, "someone"), "no fprintd");
    }

    use std::sync::{Arc, Mutex};
    use zbus::object_server::SignalEmitter;

    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "net.reactivated.Fprint.Error")]
    enum FprintError {
        #[zbus(error)]
        ZBus(zbus::Error),
        PermissionDenied(String),
        NoEnrolledPrints(String),
    }

    /// Adds a finger in two scans, or with `hang` waits for one forever and with `quits` leaves the
    /// bus, and logs every call.
    #[derive(Clone, Default)]
    struct Reader {
        fingers: Arc<Mutex<Vec<String>>>,
        calls: Arc<Mutex<Vec<String>>>,
        deny: bool,
        hang: bool,
        quits: bool,
    }

    impl Reader {
        fn log(&self, call: String) {
            self.calls.lock().unwrap().push(call);
        }
    }

    #[zbus::interface(name = "net.reactivated.Fprint.Device")]
    impl Reader {
        fn claim(
            &self,
            user: &str,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
        ) -> Result<(), FprintError> {
            self.log(format!("Claim {user:?}{}", crate::testbus::may_ask_mark(&hdr)));
            if self.deny {
                return Err(FprintError::PermissionDenied("Not Authorized".into()));
            }
            Ok(())
        }

        fn release(&self) {
            self.log("Release".into());
        }

        fn list_enrolled_fingers(&self, user: &str) -> Result<Vec<String>, FprintError> {
            assert_eq!(user, "", "only the caller's own");
            if self.deny {
                return Err(FprintError::PermissionDenied("Not Authorized".into()));
            }
            let f = self.fingers.lock().unwrap().clone();
            if f.is_empty() {
                return Err(FprintError::NoEnrolledPrints("none".into()));
            }
            Ok(f)
        }

        async fn enroll_start(
            &self,
            finger: &str,
            #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        ) -> Result<(), FprintError> {
            self.log(format!("EnrollStart {finger}"));
            if self.quits {
                emitter.connection().release_name(NAME).await?;
            }
            if self.hang || self.quits {
                return Ok(());
            }
            for (result, done) in [
                ("enroll-stage-passed", false),
                ("enroll-finger-not-centered", false),
                ("enroll-stage-passed", false),
                ("enroll-completed", true),
            ] {
                Self::enroll_status(&emitter, result, done).await?;
            }
            self.fingers.lock().unwrap().push(finger.into());
            Ok(())
        }

        fn enroll_stop(&self) {
            self.log("EnrollStop".into());
        }

        fn delete_enrolled_finger(&self, finger: &str) {
            self.log(format!("DeleteEnrolledFinger {finger}"));
            self.fingers.lock().unwrap().retain(|f| f != finger);
        }

        fn delete_enrolled_fingers2(&self) {
            self.log("DeleteEnrolledFingers2".into());
            self.fingers.lock().unwrap().clear();
        }

        #[zbus(signal)]
        async fn enroll_status(
            emitter: &SignalEmitter<'_>,
            result: &str,
            done: bool,
        ) -> zbus::Result<()>;

        #[zbus(property, name = "name")]
        fn name(&self) -> String {
            "Virtual reader".into()
        }

        #[zbus(property, name = "num-enroll-stages")]
        fn stages(&self) -> i32 {
            2
        }

        #[zbus(property, name = "scan-type")]
        fn scan_type(&self) -> String {
            "swipe".into()
        }
    }

    /// `reader` is fprintd's default device on a bus of its own.
    fn with_reader<T>(reader: &Reader, test: impl AsyncFnOnce(&Connection) -> T) -> T {
        let bus = bus();
        zbus::block_on(async move {
            let c = connect(&bus.1).await;
            crate::testbus::serve(&c, MANAGER_PATH, Manager).await;
            crate::testbus::serve(&c, DEVICE_PATH, reader.clone()).await;
            c.request_name(NAME).await.unwrap();
            let conn = connect(&bus.1).await;
            let out = test(&conn).await;
            drop(c);
            out
        })
    }

    fn calls(r: &Reader) -> Vec<String> {
        r.calls.lock().unwrap().clone()
    }

    #[test]
    fn a_read_finds_the_reader_and_your_fingers() {
        let r = Reader::default();
        let found = with_reader(&r, async |c| read_on(c).await);
        assert_eq!(
            found,
            Found::Reader(super::Reader {
                name: "Virtual reader".into(),
                swipe: true,
                stages: 2,
                fingers: Vec::new(),
            }),
            "no prints is no fingers"
        );
        r.fingers.lock().unwrap().push("left-thumb".into());
        let found = with_reader(&r, async |c| read_on(c).await);
        assert!(
            matches!(found, Found::Reader(super::Reader { fingers, .. }) if fingers == ["left-thumb"])
        );
    }

    #[test]
    fn a_read_polkit_refuses_finds_not_authorized() {
        let r = Reader { deny: true, ..Reader::default() };
        let found = with_reader(&r, async |c| read_on(c).await);
        assert_eq!(found, Found::NotAuthorized);
    }

    #[test]
    fn without_fprintd_a_read_finds_no_service() {
        let bus = bus();
        let found = zbus::block_on(async { read_on(&connect(&bus.1).await).await });
        assert_eq!(found, Found::NoService);
    }

    #[test]
    fn an_add_claims_for_you_tells_each_scan_and_lets_the_reader_go() {
        let r = Reader::default();
        let (_stop, signal) = Stop::new();
        let mut told = Vec::new();
        let out = with_reader(&r, async |c| {
            add_on(c, "right-index-finger", signal, |a| told.push(a)).await
        });
        assert_eq!(out, Ok(()));
        let status = |result: &str, done| Adding::Status { result: result.into(), done };
        assert_eq!(
            told,
            [
                Adding::Started,
                status("enroll-stage-passed", false),
                status("enroll-finger-not-centered", false),
                status("enroll-stage-passed", false),
                status("enroll-completed", true),
            ]
        );
        assert_eq!(
            calls(&r),
            ["Claim \"\" (may ask)", "EnrollStart right-index-finger", "EnrollStop", "Release"]
        );
    }

    #[test]
    fn a_stopped_add_stops_the_reader_and_lets_it_go() {
        let r = Reader { hang: true, ..Reader::default() };
        let (stop, signal) = Stop::new();
        let mut stop = Some(stop);
        let out = with_reader(&r, async |c| {
            add_on(c, "left-thumb", signal, |a| {
                if a == Adding::Started {
                    stop.take();
                }
            })
            .await
        });
        assert_eq!(out, Ok(()));
        assert_eq!(
            calls(&r),
            ["Claim \"\" (may ask)", "EnrollStart left-thumb", "EnrollStop", "Release"]
        );
    }

    #[test]
    fn an_add_fails_once_fprintd_leaves_the_bus() {
        let r = Reader { quits: true, ..Reader::default() };
        let (_stop, signal) = Stop::new();
        let out = with_reader(&r, async |c| {
            let added = add_on(c, "left-thumb", signal, |_| {});
            crate::or_late(std::time::Duration::from_secs(60), added).await
        });
        assert_eq!(out, Some(Err(Refusal::Failed)));
    }

    #[test]
    fn a_refused_claim_reads_as_not_authorized() {
        let r = Reader { deny: true, ..Reader::default() };
        let (_stop, signal) = Stop::new();
        let out = with_reader(&r, async |c| add_on(c, "left-thumb", signal, |_| {}).await);
        assert_eq!(out, Err(Refusal::NotAuthorized));
        let out = with_reader(&r, async |c| delete_on(c, None).await);
        assert_eq!(out, Err(Refusal::NotAuthorized));
        assert_eq!(
            calls(&r),
            ["Claim \"\" (may ask)", "Claim \"\" (may ask)"],
            "nothing past the claim"
        );
    }

    #[test]
    fn a_claim_that_gave_up_on_its_prompt_reads_as_timed_out() {
        let late = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert_eq!(refusal("claim", &late), Refusal::TimedOut);
        let quit = crate::error::reply("org.freedesktop.DBus.Error.NoReply", "disconnected");
        assert_eq!(refusal("claim", &quit), Refusal::Failed);
    }

    #[test]
    fn a_delete_claims_deletes_and_lets_the_reader_go() {
        let r = Reader::default();
        r.fingers.lock().unwrap().extend(["left-thumb".into(), "right-index-finger".into()]);
        let out = with_reader(&r, async |c| delete_on(c, Some("left-thumb")).await);
        assert_eq!(out, Ok(()));
        assert_eq!(*r.fingers.lock().unwrap(), ["right-index-finger"]);
        assert_eq!(with_reader(&r, async |c| delete_on(c, None).await), Ok(()));
        assert!(r.fingers.lock().unwrap().is_empty());
        assert_eq!(
            calls(&r),
            [
                "Claim \"\" (may ask)",
                "DeleteEnrolledFinger left-thumb",
                "Release",
                "Claim \"\" (may ask)",
                "DeleteEnrolledFingers2",
                "Release"
            ]
        );
    }
}
