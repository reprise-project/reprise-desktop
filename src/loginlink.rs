//! The session's link to reprise-login over `REPRISE_LOGIN_SOCKET`: Hello with the interface,
//! the outputs it runs, Switch User; the daemon tells it the login screen's High Contrast switch.
//! While the daemon is away it calls every 2 s, until `MAX_REFUSALS` in a row.
//! Without the link, Switch User asks the display manager's seat at `XDG_SEAT_PATH` for its
//! login screen, when the seat answers `CanSwitch` true.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use repriselogin::frame::{self, FrameReader, write_msg};
use repriselogin::machine::{LoginMode, MAX_OUTPUTS, ShownOutput};
use repriselogin::session::{SessionReply, SessionRequest};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{Interest, Mode, PostAction, RegistrationToken};
use smithay::reexports::rustix::net::sockopt;

use crate::compositor::State;
use crate::console::Side;
use crate::lockview::Origin;

/// The uid the daemon runs as.
const ROOT: u32 = 0;
const RETRY: Duration = Duration::from_secs(2);
/// Links in a row the daemon refuses, as not one of its sessions, before the link stops calling.
const MAX_REFUSALS: u32 = 5;

pub struct LoginLink {
    /// None for a link made from a stream, which never calls again.
    path: Option<PathBuf>,
    /// The uid the server must run as (`SO_PEERCRED`).
    server_uid: u32,
    stream: Option<UnixStream>,
    watch: Option<RegistrationToken>,
    retry: Option<RegistrationToken>,
    /// A refused server was logged at warn since the last link; later refusals log at debug.
    refusal_warned: bool,
    /// The daemon sent `Refused` on the current stream.
    refused: bool,
    /// Streams in a row the daemon refused.
    refusals: u32,
    /// The worker started the session in the background (`repriselogin::BACKGROUND_ENV`).
    background: bool,
    /// The outputs last sent on the current stream.
    shown: Option<Vec<ShownOutput>>,
    /// The login screen's High Contrast switch as the daemon last told it, kept while it is away;
    /// `None` while it was never switched.
    high_contrast: Option<bool>,
}

impl LoginLink {
    fn at(path: PathBuf, server_uid: u32) -> LoginLink {
        LoginLink {
            path: Some(path),
            server_uid,
            stream: None,
            watch: None,
            retry: None,
            refusal_warned: false,
            refused: false,
            refusals: 0,
            background: false,
            shown: None,
            high_contrast: None,
        }
    }

    /// Counts the stream that just closed; whether to call again.
    fn closed(&mut self) -> bool {
        if std::mem::take(&mut self.refused) {
            self.refusals += 1;
        } else {
            self.refusals = 0;
        }
        self.refusals < MAX_REFUSALS
    }

    /// A link over `stream`, with no uid check.
    #[cfg(test)]
    pub fn from_stream(stream: UnixStream) -> LoginLink {
        LoginLink {
            stream: Some(stream),
            path: None,
            ..LoginLink::at(PathBuf::new(), ROOT)
        }
    }
}

/// Link to the daemon when the session runs under reprise-login.
pub fn setup(state: &mut State) {
    if let Some(path) = std::env::var_os(repriselogin::SOCKET_ENV) {
        setup_at(state, PathBuf::from(path));
    }
    if let Some(link) = state.login_link.as_mut() {
        link.background = std::env::var_os(repriselogin::BACKGROUND_ENV).is_some();
    }
}

pub fn setup_at(state: &mut State, path: PathBuf) {
    install(state, LoginLink::at(path, ROOT));
}

pub(crate) fn install(state: &mut State, link: LoginLink) {
    let linked = link.stream.is_some();
    state.login_link = Some(link);
    if linked {
        on_linked(state);
    } else {
        call(state);
    }
}

pub fn connected(state: &State) -> bool {
    (state.login_link.as_ref()).is_some_and(|l| l.stream.is_some())
}

/// The login screen's High Contrast switch as the daemon last told it; `None` while it was never
/// switched or no daemon told it.
pub fn login_high_contrast(state: &State) -> Option<bool> {
    state.login_link.as_ref().and_then(|l| l.high_contrast)
}

/// The display manager's seat Switch User asks for its login screen: `seat` (`XDG_SEAT_PATH`)
/// unless `socket` (`REPRISE_LOGIN_SOCKET`) links the session to reprise-login.
fn seat_path(socket: Option<OsString>, seat: Option<OsString>) -> Option<String> {
    if socket.is_some() {
        return None;
    }
    seat?.into_string().ok().filter(|p| !p.is_empty())
}

/// The display manager's seat for Switch User, from the session's environment.
pub fn greeter_seat_path() -> Option<String> {
    seat_path(
        std::env::var_os(repriselogin::SOCKET_ENV),
        std::env::var_os("XDG_SEAT_PATH"),
    )
}

/// Whether a login screen can take the seat for Switch User: reprise-login's, or the display
/// manager's.
pub fn can_switch(state: &State) -> bool {
    connected(state) || state.power.greeter_switch
}

/// Whether `side`'s lock offers Switch User: only the computer's own, never a remote viewer's.
pub fn offered(state: &State, side: Side) -> bool {
    side == Side::Console && can_switch(state)
}

/// Whether the desktop offers Switch User (Log Off, Start's options, the security page): not
/// where Disconnect takes its place, so a remote never pulls the seat to the login screen.
pub fn desk_offers(state: &State) -> bool {
    can_switch(state) && !crate::console::disconnect_offered(state)
}

/// Whether a logind Unlock is refused: off the seat it comes from the daemon resuming the
/// session, and without a link no daemon is resuming it.
pub fn refuses_unlock(state: &State) -> bool {
    state.login_link.is_some() && !connected(state) && state.lock.seat_away
}

/// A session reprise-login started on a VT nobody shows comes up locked: Ctrl+Alt+Fn at the
/// computer must not show its desktop. `active` is the seat's state at start.
pub fn born(state: &mut State, active: bool) {
    let Some(link) = state.login_link.as_ref() else {
        return;
    };
    if active && !link.background {
        return;
    }
    if !active {
        crate::lockview::seat_away(state, true);
    }
    crate::lockview::lock(state);
}

/// Lock the console with its screen hidden, then ask the daemon, or the display manager's seat,
/// for the login screen. No-op with neither, and from the desktop where Disconnect takes its
/// place: only the computer's own lock switches then.
pub fn switch_user(state: &mut State, origin: Origin) {
    let allowed = match origin {
        Origin::Console => can_switch(state),
        Origin::Desktop => desk_offers(state),
    };
    if !allowed {
        return;
    }
    crate::lockview::lock(state);
    crate::lockview::hide_for_switch(state);
    if connected(state) {
        send(state, &SessionRequest::SwitchUser);
        log::info!("reprise-login: Switch User");
    } else {
        crate::power::switch_to_greeter(state);
        log::info!("Switch User: the display manager's login screen");
    }
}

/// logind reports the session `closing`: under reprise-login, its worker is gone and nothing
/// will end the session's scope, so the compositor ends itself.
pub fn session_closing(state: &mut State) {
    if state.login_link.is_none() || crate::crash::is_ending() {
        return;
    }
    log::info!("reprise-login: the logind session is closing; ending the session");
    crate::sessionend::quit(state);
}

/// The daemon's socket at `path`, refused unless the server runs as `server_uid`.
fn open(path: &Path, server_uid: u32) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    let uid = sockopt::socket_peercred(&stream)?.uid.as_raw();
    if uid != server_uid {
        let e = format!("the server runs as uid {uid}, not {server_uid}");
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, e));
    }
    Ok(stream)
}

/// Call the daemon, or try again in `RETRY`.
fn call(state: &mut State) {
    let Some(link) = state.login_link.as_mut() else {
        return;
    };
    let Some(path) = link.path.clone() else {
        return;
    };
    match open(&path, link.server_uid) {
        Ok(stream) => {
            link.stream = Some(stream);
            on_linked(state);
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && !link.refusal_warned => {
            link.refusal_warned = true;
            log::warn!("reprise-login: {}: {e}", path.display());
            retry(state);
        }
        Err(e) => {
            log::debug!("reprise-login: {}: {e}", path.display());
            retry(state);
        }
    }
}

fn retry(state: &mut State) {
    let Some(link) = state.login_link.as_mut() else {
        return;
    };
    if link.retry.is_some() {
        return;
    }
    let token = state
        .handle
        .insert_source(Timer::from_duration(RETRY), |_, _, state| {
            if let Some(link) = state.login_link.as_mut() {
                link.retry = None;
            }
            call(state);
            TimeoutAction::Drop
        });
    match token {
        Ok(t) => link.retry = Some(t),
        Err(e) => log::warn!("reprise-login: cannot time the next call: {}", e.error),
    }
}

/// Watch the new stream for the daemon going, say hello, and offer Switch User.
fn on_linked(state: &mut State) {
    let Some(link) = state.login_link.as_mut() else {
        return;
    };
    link.refusal_warned = false;
    link.shown = None;
    let Some(stream) = link.stream.as_ref() else {
        return;
    };
    let watched = stream
        .set_nonblocking(true)
        .and_then(|()| stream.try_clone());
    let watched = match watched {
        Ok(s) => s,
        Err(e) => {
            log::warn!("reprise-login: cannot watch the link: {e}");
            lost(state);
            return;
        }
    };
    let mut frames = FrameReader::new();
    let token = state.handle.insert_source(
        Generic::new(watched, Interest::READ, Mode::Level),
        move |_, stream, state| {
            let mut buf = [0; 256];
            match (&**stream).read(&mut buf) {
                Ok(n) if n > 0 => {
                    heard(state, &mut frames, &buf[..n]);
                    return Ok(PostAction::Continue);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    return Ok(PostAction::Continue);
                }
                _ => {}
            }
            if let Some(link) = state.login_link.as_mut() {
                link.watch = None;
            }
            log::info!("reprise-login: the link closed");
            lost(state);
            Ok(PostAction::Remove)
        },
    );
    match token {
        Ok(t) => {
            if let Some(link) = state.login_link.as_mut() {
                link.watch = Some(t);
            }
        }
        Err(e) => {
            log::warn!("reprise-login: cannot watch the link: {}", e.error);
            lost(state);
            return;
        }
    }
    let interface = crate::greeter::wire_interface(state.config.interface);
    if send(state, &SessionRequest::Hello { interface }) {
        log::info!("reprise-login: linked");
        // An earlier daemon may have unlocked the session for a resume and died. Like `born`,
        // this locks the console only: a connected client keeps its desktop.
        if state.lock.seat_away {
            crate::lockview::lock(state);
        }
        crate::lockview::redraw(state);
        outputs_changed(state);
    }
}

/// `[appearance] interface` changed: the daemon's login screen follows the session's.
pub fn interface_changed(state: &mut State) {
    if connected(state) {
        let interface = crate::greeter::wire_interface(state.config.interface);
        send(state, &SessionRequest::Hello { interface });
    }
}

/// The layout changed: tell the daemon what each connector runs now, for its login screen.
pub fn outputs_changed(state: &mut State) {
    if !connected(state) {
        return;
    }
    let outputs = shown_outputs(state);
    let link = state.login_link.as_ref();
    if outputs.is_empty() || link.is_some_and(|l| l.shown.as_ref() == Some(&outputs)) {
        return;
    }
    if send(
        state,
        &SessionRequest::Outputs {
            outputs: outputs.clone(),
        },
    ) && let Some(link) = state.login_link.as_mut()
    {
        link.shown = Some(outputs);
    }
}

/// The connectors driven now, each with its mode, its scale rounded to quarters and its monitor.
fn shown_outputs(state: &State) -> Vec<ShownOutput> {
    let heads = crate::backend::heads(state);
    let outputs: Vec<_> = heads.iter().map(|h| &h.output).collect();
    let ids = crate::outputlayouts::monitor_ids(&outputs);
    let shown = |(h, monitor): (crate::backend::HeadState, String)| {
        let m = h.modes.get(h.current?)?;
        let quarters = (h.output.current_scale().fractional_scale() * 4.0).round();
        Some(ShownOutput {
            name: h.output.name(),
            mode: LoginMode {
                width: m.width.try_into().ok()?,
                height: m.height.try_into().ok()?,
                refresh_mhz: u32::try_from(m.refresh_mhz).ok().filter(|&r| r > 0),
            },
            quarters: quarters.clamp(4.0, 16.0) as u8,
            monitor: match repriselogin::machine::monitor_ok(&monitor) {
                true => monitor,
                false => String::new(),
            },
        })
    };
    (heads.into_iter().zip(ids))
        .filter(|(h, _)| h.enabled)
        .filter_map(shown)
        .take(MAX_OUTPUTS)
        .collect()
}

/// Notes a `Refused` and the login screen's High Contrast switch among `bytes`, reading the
/// lock's login picture again when the switch changes; a reply it does not know is skipped.
fn heard(state: &mut State, frames: &mut FrameReader, bytes: &[u8]) {
    if frames.push(bytes).is_err() {
        return;
    }
    while let Some(body) = frames.next_frame() {
        let Some(link) = state.login_link.as_mut() else {
            return;
        };
        match frame::decode(&body) {
            Ok(SessionReply::Refused) => link.refused = true,
            Ok(SessionReply::LoginScreen { high_contrast }) => {
                if std::mem::replace(&mut link.high_contrast, high_contrast) != high_contrast {
                    crate::lockback::read(state);
                }
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Whether the console was locked as each request went out.
    static SENT_LOCKED: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Send `msg`; a failure drops the link. Whether it went.
fn send(state: &mut State, msg: &SessionRequest) -> bool {
    #[cfg(test)]
    SENT_LOCKED.with_borrow_mut(|v| v.push(state.console_locked()));
    let Some(stream) = state.login_link.as_mut().and_then(|l| l.stream.as_mut()) else {
        return false;
    };
    match write_msg(stream, msg) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("reprise-login: the link failed: {e}");
            drain(state);
            lost(state);
            false
        }
    }
}

/// Reads what the daemon sent before the stream broke, so a `Refused` the watch has not read
/// yet still counts.
fn drain(state: &mut State) {
    let Some(stream) = state.login_link.as_mut().and_then(|l| l.stream.as_mut()) else {
        return;
    };
    let mut bytes = Vec::new();
    if stream.set_nonblocking(true).is_ok() {
        let _ = stream.read_to_end(&mut bytes);
    }
    heard(state, &mut FrameReader::new(), &bytes);
}

/// The daemon went or dropped the session: forget the stream, take Switch User away, lock the
/// console off the seat, ask logind whether the session is closing and call again.
fn lost(state: &mut State) {
    let Some(link) = state.login_link.as_mut() else {
        return;
    };
    link.stream = None;
    let again = link.closed();
    if let Some(t) = link.watch.take() {
        state.handle.remove(t);
    }
    // A daemon that died between unlocking this session for a resume and switching to it left
    // it unlocked on a VT anyone can reach. Like `born`, a connected client keeps its desktop.
    if state.lock.seat_away {
        crate::lockview::lock(state);
    }
    crate::lockview::redraw(state);
    crate::power::check_closing(state);
    if again {
        retry(state);
    } else {
        log::warn!(
            "reprise-login: refused {MAX_REFUSALS} times in a row as not its session; no more calls"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    use repriselogin::Interface;
    use repriselogin::frame::{FrameError, read_msg};
    use repriselogin::session::SessionRequest;

    use super::*;
    use crate::config::{Action, Config};
    use crate::harness::Harness;

    fn own_uid() -> u32 {
        // SAFETY: getuid has no preconditions.
        unsafe { libc::getuid() }
    }

    fn socket_path(name: &str) -> PathBuf {
        let dir = crate::harness::scratch().join(format!("loginlink-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("session.sock")
    }

    /// The longest a test waits for the link's side of a socket.
    const CEILING: Duration = Duration::from_secs(10);

    fn heard(theirs: &mut UnixStream) -> SessionRequest {
        theirs.set_read_timeout(Some(CEILING)).unwrap();
        read_msg(theirs).expect("a request")
    }

    /// The daemon's end of the link closes. A child another test forks holds a copy of every fd
    /// until it execs, so a drop alone can leave the socket open past the next loop turn.
    fn hang_up(theirs: UnixStream) {
        theirs.shutdown(std::net::Shutdown::Both).unwrap();
    }

    fn hello(interface: Interface) -> SessionRequest {
        SessionRequest::Hello { interface }
    }

    /// A harness with one output and a link over a socket pair, its Hello read.
    fn linked() -> (Harness, UnixStream) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        install(&mut h.state, LoginLink::from_stream(ours));
        assert_eq!(heard(&mut theirs), hello(Interface::Classic));
        (h, theirs)
    }

    fn log_off_offers(h: &mut Harness) -> bool {
        offers_on(h, |s| s.run_action(&Action::LogOff, 0))
    }

    /// Whether the Log Off panel `open` opens offers Switch User.
    fn offers_on(h: &mut Harness, open: fn(&mut State)) -> bool {
        open(&mut h.state);
        let d = &h
            .state
            .dialogs
            .views
            .last()
            .expect("Log Off is open")
            .dialog;
        let offered = (d.buttons.iter())
            .any(|b| b.enabled && b.choice == Some(reprisekit::powerpanel::Choice::SwitchUser));
        h.state.apply_dialog(crate::dialog::Outcome::Close);
        offered
    }

    #[test]
    fn the_link_refuses_a_server_that_is_not_root() {
        if own_uid() == ROOT {
            return;
        }
        let path = socket_path("not-root");
        let listener = UnixListener::bind(&path).unwrap();
        let mut h = Harness::new();
        setup_at(&mut h.state, path);
        assert!(
            h.state.login_link.is_some(),
            "the session runs under reprise-login"
        );
        assert!(!connected(&h.state));
        let (mut theirs, _) = listener.accept().unwrap();
        theirs.set_read_timeout(Some(CEILING)).unwrap();
        assert_eq!(
            read_msg::<SessionRequest>(&mut theirs),
            Err(FrameError::Closed),
            "the link hangs up without a Hello"
        );
    }

    #[test]
    fn the_link_says_hello_with_the_interface() {
        let config = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        let mut h = Harness::with_config(config);
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        install(&mut h.state, LoginLink::from_stream(ours));
        assert!(connected(&h.state));
        assert_eq!(heard(&mut theirs), hello(Interface::Glass));
    }

    #[test]
    fn switch_user_locks_then_asks_the_daemon() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        switch_user(&mut h.state, Origin::Desktop);
        assert!(!h.state.console_locked(), "no link, no Switch User");

        let (mut h, mut theirs) = linked();
        SENT_LOCKED.with_borrow_mut(Vec::clear);
        switch_user(&mut h.state, Origin::Desktop);
        assert_eq!(heard(&mut theirs), SessionRequest::SwitchUser);
        assert_eq!(
            SENT_LOCKED.take(),
            [true],
            "the console was locked as the request went out"
        );
    }

    #[test]
    fn log_off_offers_switch_user_only_with_a_login_screen_to_switch_to() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        assert!(
            !log_off_offers(&mut h),
            "Switch User is greyed with neither a link nor a display manager seat"
        );

        let (mut h, mut theirs) = linked();
        assert!(log_off_offers(&mut h));
        h.state.run_action(&Action::LogOff, 0);
        let outcome = (h.state.dialogs.views.last_mut().unwrap().dialog).press(0);
        assert_eq!(outcome, crate::dialog::Outcome::SwitchUser);
        h.state.apply_dialog(outcome);
        assert!(h.state.dialogs.views.is_empty(), "the panel closes");
        assert!(h.state.console_locked());
        assert_eq!(heard(&mut theirs), SessionRequest::SwitchUser);
    }

    #[test]
    fn a_refusal_sent_before_the_hello_still_counts() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        frame::write_msg(&mut theirs, &SessionReply::Refused).unwrap();
        hang_up(theirs);
        install(&mut h.state, LoginLink::from_stream(ours));
        assert!(!connected(&h.state), "the Hello found the stream closed");
        assert_eq!(h.state.login_link.as_ref().unwrap().refusals, 1);
    }

    #[test]
    fn the_link_sends_the_driven_outputs_after_hello_and_on_each_change() {
        use smithay::output::Scale;
        let mut h = Harness::new();
        let dp = h.head("DP-1", 1920, 1080);
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        install(&mut h.state, LoginLink::from_stream(ours));
        assert_eq!(heard(&mut theirs), hello(Interface::Classic));
        let layout = |quarters| SessionRequest::Outputs {
            outputs: vec![ShownOutput {
                name: "DP-1".into(),
                mode: LoginMode {
                    width: 1920,
                    height: 1080,
                    refresh_mhz: Some(60_000),
                },
                quarters,
                monitor: "Reprise|Test|0".into(),
            }],
        };
        assert_eq!(heard(&mut theirs), layout(4));
        crate::outputmgmt::publish(&mut h.state);
        dp.change_current_state(None, None, Some(Scale::Fractional(1.6)), None);
        crate::outputmgmt::publish(&mut h.state);
        assert_eq!(
            heard(&mut theirs),
            layout(6),
            "an unchanged layout is not sent again, and 1.6 rounds to 1.5"
        );
    }

    #[test]
    fn a_reloaded_interface_says_hello_again() {
        let (mut h, mut theirs) = linked();
        let glass = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        crate::configwatch::reload(&mut h.state, glass);
        assert_eq!(heard(&mut theirs), hello(Interface::Glass));
    }

    #[test]
    fn a_remote_viewer_is_never_offered_switch_user() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        install(&mut h.state, LoginLink::from_stream(ours));
        assert_eq!(heard(&mut theirs), hello(Interface::Classic));
        assert!(
            !log_off_offers(&mut h),
            "the remote's Log Off offers Disconnect instead"
        );
        crate::lockview::lock_remote(&mut h.state);
        let switch_on = |side| {
            let l = h.state.lock.on(side).expect("locked");
            l.part(reprisekit::logon::Part::SwitchUser).is_some()
        };
        assert!(
            switch_on(Side::Console),
            "the computer's own lock offers it"
        );
        assert!(!switch_on(Side::Remote));
    }

    #[test]
    fn switch_user_hides_the_lock_screen_until_the_seat_comes_back_or_the_wait_ends() {
        let shown = |h: &Harness| crate::lockview::desk_screen_shows(&h.state);
        let (mut h, _theirs) = linked();
        h.state.lock.helpers.switch_wait = std::time::Duration::from_millis(50);
        switch_user(&mut h.state, Origin::Desktop);
        assert!(h.state.console_locked());
        assert!(!shown(&h), "the login screen comes next, not the lock");
        crate::lockview::seat_away(&mut h.state, true);
        crate::lockview::seat_away(&mut h.state, false);
        assert!(
            shown(&h),
            "back on the seat, the lock asks for the password"
        );

        let (mut h, _theirs) = linked();
        h.state.lock.helpers.switch_wait = std::time::Duration::from_millis(50);
        switch_user(&mut h.state, Origin::Desktop);
        h.run_for(100);
        assert!(
            shown(&h),
            "no login screen came: the lock shows after the wait"
        );
    }

    #[test]
    fn switch_user_wait_ends_off_the_seat_and_the_finger_starts_on_return() {
        let (mut h, _theirs) = linked();
        h.state.lock.helpers.finger = |_| {
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg("echo 'I ready'; exec sleep 60");
            Some(c)
        };
        h.state.lock.helpers.switch_wait = std::time::Duration::from_millis(50);
        crate::lockview::lock(&mut h.state);
        crate::lockview::seat_away(&mut h.state, true);
        crate::lockview::hide_for_switch(&mut h.state);
        h.run_for(100);
        assert!(
            crate::lockview::desk_screen_shows(&h.state),
            "the wait ended: the screen shows although the seat is away"
        );
        let finger =
            |h: &Harness| (h.state.lock.console.as_ref()).is_some_and(|l| l.finger.is_some());
        assert!(!finger(&h), "no reader conversation while off the seat");
        crate::lockview::seat_away(&mut h.state, false);
        assert!(finger(&h), "back on the seat, the conversation starts");
        crate::lockview::unlock(&mut h.state);
    }

    #[test]
    fn a_second_switch_user_replaces_the_armed_wait() {
        let (mut h, _theirs) = linked();
        h.state.lock.helpers.switch_wait = std::time::Duration::from_millis(50);
        crate::lockview::lock(&mut h.state);
        crate::lockview::hide_for_switch(&mut h.state);
        h.state.lock.helpers.switch_wait = std::time::Duration::from_secs(60);
        crate::lockview::hide_for_switch(&mut h.state);
        h.run_for(150);
        assert!(
            !crate::lockview::desk_screen_shows(&h.state),
            "the first timer is gone; the second is still running"
        );
    }

    #[test]
    fn the_lock_screens_switch_user_asks_the_daemon() {
        let (mut h, mut theirs) = linked();
        crate::lockview::lock(&mut h.state);
        let l = h.state.lock.console.as_ref().unwrap();
        let at = l.part(reprisekit::logon::Part::SwitchUser);
        let at = at.expect("Switch User shows");
        crate::lockview::button(&mut h.state, Side::Console, crate::input::BTN_LEFT, at);
        assert!(h.state.console_locked(), "the lock stays up");
        assert_eq!(heard(&mut theirs), SessionRequest::SwitchUser);
    }

    #[test]
    fn a_session_born_in_the_background_under_reprise_login_starts_locked() {
        let (mut h, _theirs) = linked();
        born(&mut h.state, false);
        assert!(h.state.console_locked());
        assert!(
            h.state.lock.seat_away,
            "the lock starts no reader conversation"
        );

        let (mut h, _theirs) = linked();
        born(&mut h.state, true);
        assert!(
            !h.state.console_locked(),
            "a session born on the monitor opens"
        );
    }

    #[test]
    fn a_background_start_locks_even_when_its_vt_is_on_the_monitor_at_start() {
        let (mut h, _theirs) = linked();
        h.state.login_link.as_mut().unwrap().background = true;
        born(&mut h.state, true);
        assert!(
            h.state.console_locked(),
            "a VT switched to before the compositor started shows the lock"
        );
        assert!(
            !h.state.lock.seat_away,
            "on the monitor, the lock starts its reader conversation"
        );
    }

    #[test]
    fn a_session_born_locked_tells_logind_once_power_is_set_up() {
        let (mut h, _theirs) = linked();
        born(&mut h.state, false);
        let calls = crate::power::capture_calls(&mut h.state);
        assert_eq!(
            calls.try_recv(),
            Ok(crate::power::Call::Hint(crate::power::Hint::Locked(true)))
        );
        assert_eq!(
            calls.try_recv(),
            Ok(crate::power::Call::Hint(crate::power::Hint::Idle(false)))
        );
        crate::lockview::lock(&mut h.state);
        assert!(calls.try_recv().is_err(), "still locked: nothing new");
    }

    #[test]
    fn a_session_born_in_the_background_after_a_locked_log_off_is_saved_locked() {
        let (mut h, _theirs) = linked();
        h.state.session.was_locked = true;
        crate::crash::on_start(&mut h.state, false, false, false);
        assert!(h.state.console_locked());
        assert_eq!(crate::state::SCREEN_LOCKED.get(), Some(true));
    }

    #[test]
    fn without_reprise_login_an_inactive_start_locks_nothing() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        born(&mut h.state, false);
        assert!(!h.state.console_locked());
    }

    #[test]
    fn a_seat_pause_under_reprise_login_locks() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::backend::pause_session(&mut h.state);
        assert!(!h.state.console_locked(), "a plain session stays open");

        let (mut h, theirs) = linked();
        hang_up(theirs);
        h.dispatch();
        assert!(!connected(&h.state), "the daemon went");
        crate::backend::pause_session(&mut h.state);
        assert!(
            h.state.console_locked(),
            "under reprise-login the session locks"
        );
    }

    #[test]
    fn the_lock_leaves_the_reader_alone_while_the_session_is_off_the_seat() {
        let (mut h, _theirs) = linked();
        h.state.lock.helpers.finger = |_| {
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg("echo 'I ready'; exec sleep 60");
            Some(c)
        };
        let finger =
            |h: &Harness| (h.state.lock.console.as_ref()).is_some_and(|l| l.finger.is_some());
        crate::backend::pause_session(&mut h.state);
        assert!(h.state.console_locked());
        assert!(!finger(&h), "a paused session starts no conversation");
        crate::backend::activate_session(&mut h.state);
        assert!(finger(&h), "the session back on the seat starts one");
        crate::backend::pause_session(&mut h.state);
        assert!(!finger(&h), "a pause ends the running one");
        crate::backend::activate_session(&mut h.state);
        assert!(finger(&h));
        crate::lockview::unlock(&mut h.state);
    }

    #[test]
    fn the_blue_log_off_offers_switch_user_only_with_a_login_screen_to_switch_to() {
        let offers = |h: &mut Harness| offers_on(h, State::blue_log_off);
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        assert!(!offers(&mut h), "Switch User is greyed without a link");
        let (mut h, _theirs) = linked();
        assert!(offers(&mut h));
    }

    /// A harness with one output, no link, and a display manager seat that can switch.
    fn under_a_display_manager() -> Harness {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::power::report(&mut h.state, crate::power::Report::GreeterSwitch);
        h
    }

    #[test]
    fn switch_user_asks_the_display_managers_seat_only_without_reprise_login() {
        const SEAT: &str = "/org/freedesktop/DisplayManager/Seat0";
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(seat_path(None, os(SEAT)).as_deref(), Some(SEAT));
        assert_eq!(
            seat_path(os("/run/reprise-login/session.sock"), os(SEAT)),
            None,
            "reprise-login brings its own login screen"
        );
        assert_eq!(seat_path(None, None), None);
        assert_eq!(seat_path(None, os("")), None);
    }

    #[test]
    fn a_display_manager_seat_that_can_switch_offers_switch_user() {
        let mut h = under_a_display_manager();
        assert!(log_off_offers(&mut h));
        assert!(offers_on(&mut h, State::blue_log_off));
        crate::lockview::lock(&mut h.state);
        let l = h.state.lock.console.as_ref().unwrap();
        assert!(
            l.part(reprisekit::logon::Part::SwitchUser).is_some(),
            "the lock offers it too"
        );
    }

    #[test]
    fn a_remote_viewer_is_never_offered_the_display_managers_switch_user() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        crate::power::report(&mut h.state, crate::power::Report::GreeterSwitch);
        assert!(
            !log_off_offers(&mut h),
            "the remote's Log Off offers Disconnect instead"
        );
        crate::lockview::lock_remote(&mut h.state);
        let switch_on = |side| {
            let l = h.state.lock.on(side).expect("locked");
            l.part(reprisekit::logon::Part::SwitchUser).is_some()
        };
        assert!(
            switch_on(Side::Console),
            "the computer's own lock offers it"
        );
        assert!(!switch_on(Side::Remote));
    }

    #[test]
    fn in_lock_mode_only_the_computers_own_lock_switches_users() {
        use crate::power::Call;
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        crate::power::report(&mut h.state, crate::power::Report::GreeterSwitch);
        let calls = crate::power::capture_calls(&mut h.state);
        switch_user(&mut h.state, Origin::Desktop);
        assert!(
            crate::power::calls_but_hints(&calls).is_empty(),
            "the remote's desktop asks for nothing"
        );
        switch_user(&mut h.state, Origin::Console);
        assert_eq!(
            crate::power::calls_but_hints(&calls),
            [Call::SwitchToGreeter]
        );
    }

    #[test]
    fn switch_user_under_a_display_manager_locks_then_asks_its_seat() {
        use crate::power::{Call, Hint};
        let shown = |h: &Harness| crate::lockview::desk_screen_shows(&h.state);
        let mut h = under_a_display_manager();
        h.state.lock.helpers.switch_wait = std::time::Duration::from_millis(50);
        let calls = crate::power::capture_calls(&mut h.state);
        while calls.try_recv().is_ok() {}
        switch_user(&mut h.state, Origin::Desktop);
        assert!(h.state.console_locked());
        let sent: Vec<Call> = std::iter::from_fn(|| calls.try_recv().ok()).collect();
        assert_eq!(
            sent,
            [Call::Hint(Hint::Locked(true)), Call::SwitchToGreeter],
            "locked before the seat is asked"
        );
        assert!(!shown(&h), "the login screen comes next, not the lock");
        h.run_for(100);
        assert!(
            shown(&h),
            "no login screen came: the lock shows after the wait"
        );
    }

    #[test]
    fn losing_the_link_asks_logind_whether_the_session_is_closing() {
        let (mut h, theirs) = linked();
        let calls = crate::power::capture_calls(&mut h.state);
        hang_up(theirs);
        h.dispatch();
        assert!(!connected(&h.state));
        assert_eq!(
            crate::power::calls_but_hints(&calls),
            [crate::power::Call::State]
        );
    }

    #[test]
    fn a_closing_logind_session_ends_the_compositor_only_under_reprise_login() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        session_closing(&mut h.state);
        assert!(!crate::crash::is_ending(), "a plain session stays");

        let (mut h, _theirs) = linked();
        session_closing(&mut h.state);
        assert!(crate::crash::is_ending(), "the session ends");
    }

    #[test]
    fn a_refused_link_counts_toward_the_refusals_that_stop_its_calls() {
        let (mut h, mut theirs) = linked();
        write_msg(&mut theirs, &SessionReply::Refused).unwrap();
        hang_up(theirs);
        h.dispatch();
        h.dispatch();
        assert!(!connected(&h.state));
        assert_eq!(h.state.login_link.as_ref().unwrap().refusals, 1);
    }

    #[test]
    fn the_link_stops_calling_after_refusals_in_a_row_and_a_plain_close_resets_them() {
        let mut link = LoginLink::at(PathBuf::new(), ROOT);
        let refuse = |link: &mut LoginLink| {
            link.refused = true;
            link.closed()
        };
        for _ in 1..MAX_REFUSALS {
            assert!(refuse(&mut link));
        }
        assert!(link.closed(), "a close without a refusal");
        assert_eq!(link.refusals, 0);
        for _ in 1..MAX_REFUSALS {
            assert!(refuse(&mut link));
        }
        assert!(!refuse(&mut link), "no more calls");
    }

    #[test]
    fn relinking_away_from_the_seat_locks_the_console_side_only() {
        let path = socket_path("relink-away");
        let listener = UnixListener::bind(&path).unwrap();
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        install(&mut h.state, LoginLink::at(path.clone(), own_uid()));
        let (mut first, _) = listener.accept().unwrap();
        assert_eq!(heard(&mut first), hello(Interface::Classic));
        crate::backend::pause_session(&mut h.state);
        hang_up(first);
        drop(listener);
        std::fs::remove_file(&path).unwrap();
        h.dispatch();
        assert!(!connected(&h.state), "the daemon went");
        crate::lockview::unlock(&mut h.state);
        assert!(!h.state.console_locked(), "unlocked while unlinked");
        let _listener = UnixListener::bind(&path).unwrap();
        h.until("the link calls again", connected);
        assert!(h.state.console_locked(), "relinked away from the seat");

        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        crate::lockview::seat_away(&mut h.state, true);
        let (ours, _theirs) = UnixStream::pair().unwrap();
        install(&mut h.state, LoginLink::from_stream(ours));
        assert!(h.state.console_locked());
        assert!(
            !h.state.desktop_locked(),
            "the connected client keeps its desktop"
        );
    }

    #[test]
    fn a_link_lost_off_the_seat_locks_the_console() {
        let (mut h, theirs) = linked();
        crate::lockview::seat_away(&mut h.state, true);
        assert!(!h.state.console_locked(), "unlocked for a resume");
        hang_up(theirs);
        h.dispatch();
        assert!(!connected(&h.state), "the daemon went");
        assert!(h.state.console_locked());
    }

    #[test]
    fn a_link_lost_in_lock_mode_leaves_the_remote_side_unlocked() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        let (ours, theirs) = UnixStream::pair().unwrap();
        install(&mut h.state, LoginLink::from_stream(ours));
        crate::lockview::seat_away(&mut h.state, true);
        hang_up(theirs);
        h.dispatch();
        assert!(!connected(&h.state), "the daemon went");
        assert!(h.state.console_locked());
        assert!(
            !h.state.desktop_locked(),
            "the connected client keeps its desktop"
        );
    }

    #[test]
    fn a_link_lost_on_the_seat_locks_nothing() {
        let (mut h, theirs) = linked();
        hang_up(theirs);
        h.dispatch();
        assert!(!connected(&h.state), "the daemon went");
        assert!(!h.state.console_locked());
    }

    #[test]
    fn a_logind_unlock_off_the_seat_waits_for_the_link() {
        let (mut h, theirs) = linked();
        crate::backend::pause_session(&mut h.state);
        hang_up(theirs);
        h.dispatch();
        assert!(!connected(&h.state), "the daemon went");
        crate::power::report(&mut h.state, crate::power::Report::Unlock);
        assert!(
            h.state.console_locked(),
            "no daemon is resuming the session"
        );

        let (mut h, _theirs) = linked();
        crate::backend::pause_session(&mut h.state);
        crate::power::report(&mut h.state, crate::power::Report::Unlock);
        assert!(!h.state.console_locked(), "the daemon resumes the session");
    }

    #[test]
    fn the_link_reconnects_after_the_daemon_goes() {
        let path = socket_path("reconnect");
        let listener = UnixListener::bind(&path).unwrap();
        let mut h = Harness::new();
        install(&mut h.state, LoginLink::at(path.clone(), own_uid()));
        assert!(connected(&h.state));
        let (mut first, _) = listener.accept().unwrap();
        assert_eq!(heard(&mut first), hello(Interface::Classic));

        hang_up(first);
        drop(listener);
        std::fs::remove_file(&path).unwrap();
        let gone = std::time::Instant::now();
        h.dispatch();
        assert!(!connected(&h.state), "the link sees the daemon go");

        let listener = UnixListener::bind(&path).unwrap();
        h.run_for(1000);
        assert!(
            !connected(&h.state) || gone.elapsed() >= RETRY,
            "no call before 2 s"
        );
        h.until("the link calls again", connected);
        assert!(gone.elapsed() >= RETRY, "no call before 2 s");
        let (mut second, _) = listener.accept().unwrap();
        assert_eq!(heard(&mut second), hello(Interface::Classic));
        let mut rest = [0; 1];
        second.set_nonblocking(true).unwrap();
        assert!(second.read(&mut rest).is_err(), "one Hello per call");
    }
}
