//! One running copy of a program. The first start owns a well-known name
//! on the session bus and serves `org.freedesktop.Application` under it;
//! a later start hands its request to that copy ([`claim`]) and exits.
//! The later start's xdg-activation token and its by-key mark ride along as
//! platform data ([`Handoff`]), so the running copy can raise its window with
//! them. A start without a token (typed in a terminal) gets the compositor's for it.

use crate::mutex::lock;
use crate::peer::HostOnly;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::message::Header;
use zbus::{Connection, OwnedVariant, Variant};

const INTERFACE: &str = "org.freedesktop.Application";
const TOKEN: &str = "activation-token";
const BY_KEY: &str = "reprise-keyboard-launch";

/// Set to `1` on a program the desktop started from the keyboard: its first window opens
/// with cues showing.
pub const KEYBOARD_LAUNCH_ENV: &str = "REPRISE_KEYBOARD_LAUNCH";

/// What a start hands the running copy: its xdg-activation token, and whether
/// it came from the keyboard, so the raised window shows its cues.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Handoff {
    pub token: Option<String>,
    pub by_key: bool,
}

impl Handoff {
    /// This process's own start, from `XDG_ACTIVATION_TOKEN` and [`KEYBOARD_LAUNCH_ENV`].
    pub fn from_env() -> Handoff {
        Handoff {
            token: std::env::var("XDG_ACTIVATION_TOKEN").ok(),
            by_key: std::env::var_os(KEYBOARD_LAUNCH_ENV).is_some_and(|v| v == "1"),
        }
    }

    /// As `org.freedesktop.Application` platform data: `activation-token`
    /// and `reprise-keyboard-launch`.
    pub fn platform_data(&self) -> HashMap<&'static str, Variant<'static>> {
        let mut data = HashMap::new();
        if let Some(token) = &self.token {
            data.insert(TOKEN, Variant::from(token.clone()));
        }
        if self.by_key {
            data.insert(BY_KEY, Variant::from(true));
        }
        data
    }

    /// Hand this start to child `c`: the token as `XDG_ACTIVATION_TOKEN`, by key as
    /// [`KEYBOARD_LAUNCH_ENV`]. Unset ones and `DESKTOP_STARTUP_ID` are removed so ours never leak.
    pub fn apply(&self, c: &mut std::process::Command) {
        c.env_remove("DESKTOP_STARTUP_ID");
        match &self.token {
            Some(t) => c.env("XDG_ACTIVATION_TOKEN", t),
            None => c.env_remove("XDG_ACTIVATION_TOKEN"),
        };
        match self.by_key {
            true => c.env(KEYBOARD_LAUNCH_ENV, "1"),
            false => c.env_remove(KEYBOARD_LAUNCH_ENV),
        };
    }

    pub fn from_platform_data(data: &HashMap<String, OwnedVariant>) -> Handoff {
        Handoff {
            token: data
                .get(TOKEN)
                .and_then(|v| <&str>::try_from(&**v).ok())
                .map(str::to_string),
            by_key: data
                .get(BY_KEY)
                .and_then(|v| bool::try_from(&**v).ok())
                .unwrap_or(false),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// An action and its string parameters (`ActivateAction`), None for a
    /// plain `Activate`.
    pub action: Option<(String, Vec<String>)>,
    pub handoff: Handoff,
}

/// What [`claim`] found.
pub enum Claim {
    First(Requests),
    /// Another copy runs and took the request: exit.
    Handed,
    /// No session bus, or no answer from the copy that owns the name: run
    /// as if alone.
    Alone,
}

type Wake = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

pub struct Requests {
    rx: Receiver<Request>,
    wake: Wake,
}

impl Requests {
    /// Call `wake` after each request from now on. One that came before
    /// waits in [`Requests::next`] without a call.
    pub fn wake_with(&self, wake: impl Fn() + Send + 'static) {
        *lock(&self.wake) = Some(Box::new(wake));
    }

    pub fn next(&self) -> Option<Request> {
        self.rx.try_recv().ok()
    }
}

/// Own `name`, or hand `action` (None: just raise the window) and this
/// start's [`Handoff`] to the copy that owns it. An owner in a sandbox gets nothing, and this
/// copy runs alone. The first copy owns the name again on each session bus connection made after
/// its own closes.
pub fn claim(name: &str, action: Option<(String, Vec<String>)>) -> Claim {
    claim_on(name, action, crate::session)
}

fn claim_on(
    name: &str,
    action: Option<(String, Vec<String>)>,
    connect: impl Fn() -> zbus::Result<Connection> + Send + 'static,
) -> Claim {
    claim_in(name, action, connect, Path::new("/proc"))
}

/// [`claim_on`] judging the owner by its process under `proc`.
fn claim_in(
    name: &str,
    action: Option<(String, Vec<String>)>,
    connect: impl Fn() -> zbus::Result<Connection> + Send + 'static,
    proc: &Path,
) -> Claim {
    let conn = match connect() {
        Ok(c) => c,
        Err(e) => {
            log::info!("no session bus, so no single instance: {e}");
            return Claim::Alone;
        }
    };
    let (tx, rx) = channel();
    let wake = Wake::default();
    let app = Application {
        tx,
        wake: wake.clone(),
        host_only: HostOnly::default(),
    };
    match own(&conn, name, app.clone()) {
        Ok(true) => {
            keep(name.to_string(), conn, app, connect);
            return Claim::First(Requests { rx, wake });
        }
        Ok(false) => {}
        Err(e) => {
            log::warn!("could not own {name}: {e}");
            return Claim::Alone;
        }
    }
    let Some(owner) = crate::wait(crate::peer::owner(&conn, name)) else {
        log::info!("{name} lost its owner; running alone");
        return Claim::Alone;
    };
    if crate::wait(crate::peer::sandboxed_under(&conn, &owner, proc)) {
        log::warn!("{name} is owned by a sandboxed program, which gets nothing; running alone");
        return Claim::Alone;
    }
    match hand(&conn, &owner, name, action) {
        Ok(()) => Claim::Handed,
        Err(e) => {
            log::warn!("the running copy of {name} did not answer: {e}");
            Claim::Alone
        }
    }
}

/// Sends `action` (None: Activate) and this start's [`Handoff`] to `name`'s object at the
/// checked unique name `owner`, as the well-known name may change hands meanwhile.
fn hand(
    conn: &Connection,
    owner: &str,
    name: &str,
    action: Option<(String, Vec<String>)>,
) -> zbus::Result<()> {
    let path = path(name);
    let data = Handoff::from_env().platform_data();
    match action {
        Some((action, params)) => {
            let params: Vec<Variant> = params.into_iter().map(Variant::from).collect();
            crate::wait(conn.call_method(
                Some(owner),
                path.as_str(),
                Some(INTERFACE),
                "ActivateAction",
                &(action, params, data),
            ))
        }
        None => crate::wait(conn.call_method(
            Some(owner),
            path.as_str(),
            Some(INTERFACE),
            "Activate",
            &(data,),
        )),
    }
    .map(drop)
}

/// Serves `app` on `conn`, then asks for `name`: whether this copy owns it. Served first, so no
/// caller finds the name without it, and taken off again when another copy owns the name.
fn own(conn: &Connection, name: &str, app: Application) -> zbus::Result<bool> {
    let path = path(name);
    crate::wait(conn.object_server().at(path.as_str(), app))?;
    match crate::wait(conn.request_name_with_flags(name, RequestNameFlags::DO_NOT_QUEUE)) {
        Ok(RequestNameReply::PrimaryOwner) => Ok(true),
        Ok(_) | Err(zbus::Error::NameTaken) => {
            let _ = crate::wait(conn.object_server().remove::<Application, _>(path.as_str()));
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// Each time `conn` closes, owns `name` again serving `app` on the connection `connect` makes
/// next, with [`crate::reconnect_pause`] between tries; stops once another copy owns the name.
fn keep(
    name: String,
    conn: Connection,
    app: Application,
    connect: impl Fn() -> zbus::Result<Connection> + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            let (mut conn, mut pause) = (conn, Duration::ZERO);
            loop {
                let up = Instant::now();
                crate::wait(conn.closed());
                log::warn!("{name}: lost the session bus connection");
                pause = crate::reconnect_pause(pause, up.elapsed());
                conn = loop {
                    std::thread::sleep(pause);
                    let owned = connect().and_then(|c| Ok((own(&c, &name, app.clone())?, c)));
                    match owned {
                        Ok((true, c)) => break c,
                        Ok((false, _)) => {
                            log::warn!("{name}: another copy owns the name now");
                            return;
                        }
                        Err(e) => log::warn!("{name}: could not own the name again: {e}"),
                    }
                    pause = crate::reconnect_pause(pause, Duration::ZERO);
                };
            }
        });
    if let Err(e) = spawned {
        log::warn!("no thread to own a single-instance name again after a bus restart: {e}");
    }
}

/// The object path `org.freedesktop.Application` names for a bus name:
/// `/org/reprise/Settings` for `org.reprise.Settings`.
fn path(name: &str) -> String {
    format!("/{}", name.replace('.', "/"))
}

/// How long a hand-off waits for the compositor's token: well under the second start's
/// [`crate::METHOD_TIMEOUT`], so its `Activate` never times out into a second running copy.
const MINT_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone)]
struct Application {
    tx: Sender<Request>,
    wake: Wake,
    host_only: HostOnly,
}

impl Application {
    /// Hands the request on with the compositor's token for its caller, given while the caller's
    /// process holds the keyboard ([`crate::tray::activation_for`]), else the one it brought (which
    /// may be spent: a shell can inherit its terminal's).
    async fn send(
        &self,
        conn: &Connection,
        header: &Header<'_>,
        action: Option<(String, Vec<String>)>,
        data: &HashMap<String, OwnedVariant>,
    ) {
        let mut handoff = Handoff::from_platform_data(data);
        if let Some(caller) = header.sender() {
            let minted = crate::tray::activation_for(conn, caller);
            let late = async {
                async_io::Timer::after(MINT_WAIT).await;
                log::info!("no activation for {caller} within {MINT_WAIT:?}");
                None
            };
            if let Some(t) = futures_lite::future::or(minted, late).await {
                handoff.token = Some(t);
            }
        }
        if self.tx.send(Request { action, handoff }).is_ok()
            && let Some(wake) = &*lock(&self.wake)
        {
            wake();
        }
    }
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    async fn activate(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, &header).await?;
        self.send(conn, &header, None, &platform_data).await;
        Ok(())
    }

    /// Files are not something a Reprise program opens this way; the
    /// window is raised.
    async fn open(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        _uris: Vec<String>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, &header).await?;
        self.send(conn, &header, None, &platform_data).await;
        Ok(())
    }

    async fn activate_action(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(header)] header: Header<'_>,
        action_name: String,
        parameter: Vec<OwnedVariant>,
        platform_data: HashMap<String, OwnedVariant>,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, &header).await?;
        let params = parameter
            .iter()
            .filter_map(|v| <&str>::try_from(&**v).ok().map(str::to_string))
            .collect();
        self.send(conn, &header, Some((action_name, params)), &platform_data)
            .await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(h: &Handoff) -> Handoff {
        let data = h
            .platform_data()
            .into_iter()
            .map(|(k, v)| (k.to_string(), OwnedVariant::try_from(v).expect("owned")))
            .collect();
        Handoff::from_platform_data(&data)
    }

    #[test]
    fn a_child_gets_the_handed_token_and_by_key_mark_and_never_this_process_s_own() {
        let env = |handoff: &Handoff| {
            let mut c = std::process::Command::new("true");
            handoff.apply(&mut c);
            let mut envs: Vec<_> = c
                .get_envs()
                .map(|(k, v)| (k.to_os_string(), v.map(|v| v.to_os_string())))
                .collect();
            envs.sort();
            envs
        };
        let given = Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        assert_eq!(
            env(&given),
            [
                ("DESKTOP_STARTUP_ID".into(), None),
                ("REPRISE_KEYBOARD_LAUNCH".into(), Some("1".into())),
                ("XDG_ACTIVATION_TOKEN".into(), Some("t".into())),
            ]
        );
        assert_eq!(
            env(&Default::default()),
            [
                ("DESKTOP_STARTUP_ID".into(), None),
                ("REPRISE_KEYBOARD_LAUNCH".into(), None),
                ("XDG_ACTIVATION_TOKEN".into(), None),
            ]
        );
    }

    #[test]
    fn a_handoff_survives_the_platform_data() {
        let h = Handoff {
            token: Some("t-1".into()),
            by_key: true,
        };
        assert_eq!(received(&h), h);
        let pointer = Handoff {
            token: Some("t-2".into()),
            by_key: false,
        };
        assert!(!pointer.platform_data().contains_key(BY_KEY));
        assert_eq!(received(&pointer), pointer);
        assert_eq!(received(&Handoff::default()), Handoff::default());
    }

    async fn call(
        conn: &Connection,
        (to, path, member): (&str, &str, &str),
        body: &(impl serde::Serialize + zbus::DynamicType),
    ) -> zbus::Result<()> {
        conn.call_method(Some(to), path, Some(INTERFACE), member, body)
            .await
            .map(drop)
    }

    /// What a call of `member` from another peer on `bus` leaves: its reply and the requests an
    /// [`Application`] reading processes under `proc` received.
    fn activated(
        bus: &crate::peer::tests::Bus,
        proc: &std::path::Path,
        member: &str,
    ) -> (zbus::Result<()>, Vec<Request>) {
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (server, caller) = (connect(), connect());
        let (tx, rx) = channel();
        let app = Application {
            tx,
            wake: Wake::default(),
            host_only: HostOnly::under(proc),
        };
        let path = path("org.example.App");
        let server_name = server.unique_name().unwrap().to_string();
        let data = Handoff::default().platform_data();
        let reply = zbus::block_on(async {
            crate::testbus::serve(&server, path.as_str(), app).await;
            let to = (server_name.as_str(), path.as_str(), member);
            match member {
                "ActivateAction" => {
                    let params: Vec<Variant> = vec![Variant::from("x")];
                    call(&caller, to, &("new", params, data)).await
                }
                "Open" => call(&caller, to, &(Vec::<String>::new(), data)).await,
                _ => call(&caller, to, &(data,)).await,
            }
        });
        (reply, rx.try_iter().collect())
    }

    /// A first copy whose bus went away owns its name on the bus that replaced it, where a later
    /// start hands it its request.
    #[test]
    fn the_first_copy_owns_its_name_again_on_a_restarted_bus() {
        let Some(first) = crate::testbus::bus() else {
            return;
        };
        let address = Arc::new(Mutex::new(first.1.clone()));
        let at = address.clone();
        let connect = move || {
            let address = lock(&at).clone();
            crate::connect(zbus::connection::Builder::address(address.as_str()))
        };
        let name = "org.example.Single";
        let Claim::First(requests) = claim_on(name, None, connect.clone()) else {
            panic!("the first start owns the name");
        };
        let Some(second) = crate::testbus::bus() else {
            return;
        };
        *lock(&address) = second.1.clone();
        drop(first);
        let probe = connect().unwrap();
        let dbus = crate::wait(zbus::fdo::DBusProxy::new(&probe)).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !crate::wait(dbus.name_has_owner(name.try_into().unwrap())).unwrap() {
            assert!(Instant::now() < until, "the name is owned again");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(matches!(claim_on(name, None, connect), Claim::Handed));
        assert_eq!(requests.next(), Some(Request::default()));
    }

    #[test]
    fn a_start_hands_nothing_to_a_sandboxed_owner() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let address = bus.1.clone();
        let connect = move || crate::connect(zbus::connection::Builder::address(address.as_str()));
        let name = "org.example.Shadowed";
        let Claim::First(requests) = claim_on(name, None, connect.clone()) else {
            panic!("the first start owns the name");
        };
        let sandboxed = crate::peer::tests::sandboxed_proc();
        let action = Some(("new".to_string(), Vec::new()));
        assert!(matches!(
            claim_in(name, action, connect.clone(), sandboxed.path()),
            Claim::Alone
        ));
        assert_eq!(requests.next(), None, "the owner heard nothing");
        assert!(matches!(claim_on(name, None, connect), Claim::Handed));
        assert_eq!(requests.next(), Some(Request::default()));
    }

    #[test]
    fn a_start_hands_its_request_to_the_owner_it_checked() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (checked, later, caller) = (connect(), connect(), connect());
        let name = "org.example.Moved";
        let serve = |conn: &Connection| {
            let (tx, rx) = channel();
            let app = Application {
                tx,
                wake: Wake::default(),
                host_only: HostOnly::default(),
            };
            zbus::block_on(crate::testbus::serve(conn, path(name).as_str(), app));
            rx
        };
        let (heard_checked, heard_later) = (serve(&checked), serve(&later));
        zbus::block_on(checked.request_name(name)).unwrap();
        let owner = crate::wait(crate::peer::owner(&caller, name)).unwrap();
        zbus::block_on(checked.release_name(name)).unwrap();
        zbus::block_on(later.request_name(name)).unwrap();
        hand(&caller, &owner, name, None).unwrap();
        assert_eq!(heard_checked.try_iter().count(), 1, "the checked owner");
        assert_eq!(heard_later.try_iter().count(), 0, "the name's next owner");
    }

    /// The compositor's `org.reprise.Tray`: after `delay`, a token named for the caller it is
    /// asked for, or none (an empty string) unless `mints`.
    struct Minter {
        mints: bool,
        delay: Duration,
    }

    #[zbus::interface(name = "org.reprise.Tray")]
    impl Minter {
        async fn activation_for(&self, caller: String) -> String {
            async_io::Timer::after(self.delay).await;
            if self.mints {
                format!("for {caller}")
            } else {
                String::new()
            }
        }
    }

    /// The tokens an Application hands on for `starts` sent to it in turn, with `minter` serving
    /// as the compositor, and the caller's name.
    fn handed(
        bus: &crate::testbus::Bus,
        minter: Minter,
        starts: &[Handoff],
    ) -> (Vec<Option<String>>, String) {
        let connect = || zbus::block_on(crate::testbus::connect(&bus.1));
        let (tray, server, caller) = (connect(), connect(), connect());
        let (tx, rx) = channel();
        let app = Application {
            tx,
            wake: Wake::default(),
            host_only: HostOnly::under(std::path::Path::new("/proc")),
        };
        let path = path("org.example.App");
        let server_name = server.unique_name().unwrap().to_string();
        let caller_name = caller.unique_name().unwrap().to_string();
        zbus::block_on(async {
            crate::testbus::serve(&tray, crate::tray::PATH, minter).await;
            tray.request_name(crate::tray::NAME).await.unwrap();
            crate::testbus::serve(&server, path.as_str(), app).await;
            let to = (server_name.as_str(), path.as_str(), "Activate");
            for handoff in starts {
                call(&caller, to, &(handoff.platform_data(),))
                    .await
                    .unwrap();
            }
        });
        (
            rx.try_iter().map(|r| r.handoff.token).collect(),
            caller_name,
        )
    }

    fn own() -> Handoff {
        Handoff {
            token: Some("own".into()),
            by_key: false,
        }
    }

    #[test]
    fn a_start_hands_on_the_token_the_compositor_mints_for_it_over_its_own() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let minter = Minter {
            mints: true,
            delay: Duration::ZERO,
        };
        let (tokens, caller) = handed(&bus, minter, &[Handoff::default(), own()]);
        let minted = Some(format!("for {caller}"));
        assert_eq!(tokens, [minted.clone(), minted]);
    }

    #[test]
    fn a_start_keeps_its_own_token_when_the_compositor_mints_none_in_time() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        let none = Minter {
            mints: false,
            delay: Duration::ZERO,
        };
        let (tokens, _) = handed(&bus, none, &[own()]);
        assert_eq!(tokens, [Some("own".into())], "none minted");
        let late = Minter {
            mints: true,
            delay: MINT_WAIT * 3,
        };
        let start = Instant::now();
        let (tokens, _) = handed(&bus, late, &[own()]);
        assert_eq!(tokens, [Some("own".into())], "minted too late");
        assert!(
            start.elapsed() < MINT_WAIT * 2,
            "Activate answers within MINT_WAIT"
        );
    }

    #[test]
    fn a_sandboxed_peer_is_refused_every_application_method() {
        let Some(bus) = crate::peer::tests::bus() else {
            return;
        };
        let sandboxed = crate::peer::tests::sandboxed_proc();
        for member in ["Activate", "Open", "ActivateAction"] {
            let (reply, requests) = activated(&bus, sandboxed.path(), member);
            let refusal = reply.as_ref().err().and_then(crate::error::name);
            assert_eq!(
                refusal.as_deref(),
                Some("org.freedesktop.DBus.Error.AccessDenied"),
                "{member} answers AccessDenied"
            );
            assert_eq!(requests, [], "{member} hands nothing on");
            let (reply, requests) = activated(&bus, std::path::Path::new("/proc"), member);
            assert!(reply.is_ok(), "{member} from the host: {reply:?}");
            assert_eq!(
                requests.len(),
                1,
                "{member} from the host hands one request on"
            );
        }
    }
}
