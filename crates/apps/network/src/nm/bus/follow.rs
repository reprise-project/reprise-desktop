//! An activation NetworkManager accepted, followed until it settles: a join or VPN that fails
//! after the call returned still says why.

use super::snapshot::get_all;
use super::*;
use futures_util::FutureExt;
use reprisekit::tr;

/// `NMActiveConnectionState`.
const ACTIVATED: u32 = 2;
const DEACTIVATED: u32 = 4;
/// `NMActiveConnectionStateReason`.
const UNKNOWN: u32 = 0;
/// `NMDeviceState`.
const DEVICE_FAILED: u32 = 120;
/// `NMVpnConnectionState`.
const VPN_NEED_AUTH: u32 = 2;
const VPN_CONNECT: u32 = 3;
const VPN_ACTIVATED: u32 = 5;
const VPN_IFACE: &str = "org.freedesktop.NetworkManager.VPN.Connection";

/// What an activation was for. A Wi-Fi join is named by [`crate::rules::network_name`], a
/// VPN by its active connection's `Id`. `asked`: the key is the secret agent's to ask (for a VPN,
/// also any secret this session's agent may box), so a missing one says nothing of the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Joining {
    Wifi { ssid: Ssid, asked: bool },
    Vpn { asked: bool },
}

/// Why an activation ended without connecting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// The saved key or password was refused, or none was there to send.
    Secrets,
    Login,
    NotFound,
    NoAddress,
    Other,
}

/// One `StateChanged`: the active connection's `(state, reason)`, the device's new state and
/// reason, or a VPN's new `VpnStateChanged` state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seen {
    Active(u32, u32),
    Device(u32, u32),
    Vpn(u32),
}

/// One activation's signals folded in order. A Wi-Fi failure shows on the device (`FAILED` with
/// its reason) just before the active connection deactivates as "device disconnected".
#[derive(Debug, Default)]
pub(super) struct Settle {
    /// A plugin VPN: NetworkManager ends one whose plugin failed by itself with reason UNKNOWN.
    pub(super) vpn: bool,
    device_failed: Option<u32>,
    vpn_connecting: bool,
    /// The VPN plugin asked again after it started connecting: the server refused its secrets.
    vpn_asked_again: bool,
}

impl Settle {
    /// None while the activation runs; `Some(None)` once it joined or was ended by a newer
    /// activation or the user; `Some(Some(why))` once it failed.
    pub(super) fn feed(&mut self, seen: Seen) -> Option<Option<Why>> {
        match seen {
            Seen::Device(DEVICE_FAILED, reason) => {
                self.device_failed = Some(reason);
                None
            }
            Seen::Vpn(VPN_CONNECT) => {
                self.vpn_connecting = true;
                None
            }
            Seen::Vpn(VPN_NEED_AUTH) => {
                self.vpn_asked_again |= self.vpn_connecting;
                None
            }
            Seen::Active(ACTIVATED, _) => Some(None),
            Seen::Active(DEACTIVATED, reason) => Some(match self.device_failed {
                Some(r) => Some(device_why(r)),
                None => match active_why(reason) {
                    Some(Why::Secrets) if self.vpn_asked_again => Some(Why::Login),
                    None if self.vpn && reason == UNKNOWN => Some(Why::Other),
                    why => why,
                },
            }),
            Seen::Device(..) | Seen::Active(..) | Seen::Vpn(_) => None,
        }
    }

    /// Takes the VPN's `VpnState` read after the signals queued before the read were fed.
    pub(super) fn vpn_read(&mut self, state: u32) {
        self.vpn_connecting |= (VPN_CONNECT..=VPN_ACTIVATED).contains(&state);
    }
}

/// What one signal does to [`settle`]: go on, end with how the activation settled, or end
/// because NetworkManager's owner changed or the stream ended.
enum Step {
    Go,
    Done(Option<Why>),
    Stop,
}

/// An `NMDeviceStateReason` the device failed with.
fn device_why(reason: u32) -> Why {
    match reason {
        7 => Why::Secrets,
        53 => Why::NotFound,
        5 | 6 | 15..=17 => Why::NoAddress,
        _ => Why::Other,
    }
}

/// An `NMActiveConnectionStateReason`; None for an end that is no failure (the user's own, a
/// device going away, a removed profile).
fn active_why(reason: u32) -> Option<Why> {
    match reason {
        9 => Some(Why::Secrets),
        10 => Some(Why::Login),
        5 => Some(Why::NoAddress),
        4 | 6..=8 | 12 | 13 => Some(Why::Other),
        _ => None,
    }
}

/// The balloon text for a failed activation of `name`.
pub(super) fn not_joined(joining: &Joining, name: &str, why: Why) -> String {
    match (why, joining) {
        (Why::Secrets, Joining::Wifi { asked: true, .. }) => tr!("nm-key-not-given", name = name),
        (Why::Secrets, Joining::Vpn { asked: true }) => tr!("nm-secret-not-given", name = name),
        (Why::Secrets, Joining::Wifi { .. }) => tr!("nm-key-rejected", name = name),
        (Why::Secrets, Joining::Vpn { .. }) => tr!("nm-no-saved-secret", name = name),
        (Why::Login, _) => tr!("nm-login-rejected", name = name),
        (Why::NotFound, _) => tr!("nm-not-found", name = name),
        (Why::NoAddress, _) => tr!("nm-no-address", name = name),
        (Why::Other, _) => tr!("nm-could-not-connect", name = name),
    }
}

/// Follow the active connection at `active` and its device on a task of its own: `device` for a
/// join, the active connection's own for a WireGuard VPN, whose failures show only there. A
/// failure comes back as a [`Wake::Ran`] carrying the balloon text, and a refused saved Wi-Fi
/// key also as [`NmMsg::KeyRefused`].
pub(super) fn follow(
    conn: &Connection,
    active: String,
    device: Option<String>,
    joining: Joining,
    wakes: async_channel::Sender<Wake>,
) {
    let conn = conn.clone();
    zruntime::spawn(async move {
        let Some((why, id)) = settle(&conn, &active, device.as_deref()).await else {
            return;
        };
        let name = match &joining {
            Joining::Wifi { ssid, .. } => crate::rules::network_name(&ssid.to_string(), &id),
            Joining::Vpn { .. } => id,
        };
        log::info!("{name} did not connect: {why:?}");
        let reply = match (&joining, why) {
            (Joining::Wifi { ssid, asked: false }, Why::Secrets) => {
                Some(Box::new(NmMsg::KeyRefused(ssid.clone())))
            }
            _ => None,
        };
        let _ = wakes
            .send(Wake::Ran {
                device,
                error: Some(not_joined(&joining, &name, why)),
                reply,
            })
            .await;
    })
    .detach();
}

/// How the activation at `active` failed and its `Id`; None once it joined, was ended without
/// failing, or was gone before it could be read.
async fn settle(conn: &Connection, active: &str, device: Option<&str>) -> Option<(Why, String)> {
    let watch = |path: Option<&str>, iface: &'static str, member: &'static str| {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
            .interface(iface)
            .member(member);
        let rule = match path {
            Some(p) => rule.path(p),
            None => rule,
        };
        rule.build().map(zbus::OwnedMatchRule::from)
    };
    // A VPN's device is known only from the first read: every device's signals come, and those
    // of the others are dropped.
    let mut rules = Vec::new();
    for (path, iface, member) in [
        (Some(active), ACTIVE_IFACE, "StateChanged"),
        (device, DEVICE_IFACE, "StateChanged"),
        (Some(active), VPN_IFACE, "VpnStateChanged"),
    ] {
        match watch(path, iface, member) {
            Ok(rule) => rules.push(rule),
            Err(e) => log::warn!("cannot follow {path:?}: {e}"),
        }
    }
    // Subscribed before the first read, so a change in between is seen.
    let mut signals = reprisebus::signals(conn, NAME, rules).await;
    let props = get_all(conn, active, ACTIVE_IFACE).await?;
    let id = text(&props, "Id");
    let own_device = || {
        let devices = props.get("Devices")?;
        let devices = Vec::<zbus::OwnedObjectPath>::try_from(devices.clone()).ok()?;
        devices.first().map(|p| p.as_str().to_string())
    };
    // A plugin VPN's device is the one it runs over, whose state is not the VPN's.
    let device = match device {
        Some(d) => Some(d.to_string()),
        None if flag(&props, "Vpn") => None,
        None => own_device(),
    };
    let mut settle = Settle {
        vpn: flag(&props, "Vpn"),
        ..Settle::default()
    };
    if let Some(done) = settle.feed(Seen::Active(uint(&props, "State"), 0)) {
        return done.map(|why| (why, id));
    }
    let step = |settle: &mut Settle, signal: reprisebus::Signal| {
        let reprisebus::Signal::Message(m) = signal else {
            return Step::Stop;
        };
        let from = m.header().path().map(|p| p.as_str().to_string());
        let from_active = from.as_deref() == Some(active);
        if !from_active && from != device {
            return Step::Go;
        }
        let from_vpn = m
            .header()
            .interface()
            .is_some_and(|i| i.as_str() == VPN_IFACE);
        let seen = if from_active && from_vpn {
            m.body()
                .deserialize::<(u32, u32)>()
                .map(|(state, _)| Seen::Vpn(state))
        } else if from_active {
            m.body()
                .deserialize::<(u32, u32)>()
                .map(|(state, reason)| Seen::Active(state, reason))
        } else {
            m.body()
                .deserialize::<(u32, u32, u32)>()
                .map(|(state, _, reason)| Seen::Device(state, reason))
        };
        match seen.map(|s| settle.feed(s)) {
            Ok(Some(done)) => Step::Done(done),
            Ok(None) => Step::Go,
            Err(e) => {
                log::debug!("an unreadable StateChanged: {e}");
                Step::Go
            }
        }
    };
    // A CONNECT may come before the subscription. The signals queued by the time the read
    // answers are older than it, so they are folded before it.
    if flag(&props, "Vpn") {
        let vpn = get_all(conn, active, VPN_IFACE).await;
        while let Some(Some(signal)) = signals.next().now_or_never() {
            match step(&mut settle, signal) {
                Step::Go => {}
                Step::Done(done) => return done.map(|why| (why, id)),
                Step::Stop => return None,
            }
        }
        if let Some(vpn) = vpn {
            settle.vpn_read(uint(&vpn, "VpnState"));
        }
    }
    while let Some(signal) = signals.next().await {
        match step(&mut settle, signal) {
            Step::Go => {}
            Step::Done(done) => return done.map(|why| (why, id)),
            Step::Stop => return None,
        }
    }
    None
}
