use super::*;
use futures_util::stream::StreamExt;
use std::sync::mpsc::{Receiver, Sender, channel};
use zbus::Connection;

mod act;
mod addrage;
mod call;
mod follow;
mod keys;
mod snapshot;
mod wifi;
use act::command;
use call::{Failure, cmd_device, failure_title};
use snapshot::{build, saved};

const NAME: &str = "org.freedesktop.NetworkManager";
const MANAGER_PATH: &str = "/org/freedesktop/NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
const CONNECTION_IFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const ACTIVE_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
const WIRED_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wired";
const WIRELESS_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";
const IP4_IFACE: &str = "org.freedesktop.NetworkManager.IP4Config";
const IP6_IFACE: &str = "org.freedesktop.NetworkManager.IP6Config";
const DHCP4_IFACE: &str = "org.freedesktop.NetworkManager.DHCP4Config";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const LOGIND: &str = "org.freedesktop.login1";

/// So a wedged daemon cannot hold up exit.
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// A call that may open a password prompt has its own limit ([`call::call_auth`]).
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Debug)]
pub struct NmHandle {
    cmds: async_channel::Sender<Cmd>,
    done: Receiver<()>,
}

impl NmHandle {
    pub fn send(&self, cmd: Cmd) {
        if let Err(e) = self.cmds.send_blocking(cmd) {
            log::warn!("the NetworkManager thread is gone: {e}");
        }
    }

    #[cfg(test)]
    pub fn channel() -> (NmHandle, async_channel::Receiver<Cmd>) {
        let (cmds, rx) = async_channel::unbounded();
        (
            NmHandle {
                cmds,
                done: channel().1,
            },
            rx,
        )
    }

    pub fn quit(&self) {
        if self.cmds.send_blocking(Cmd::Quit).is_err() {
            return;
        }
        if let Err(e) = self.done.recv_timeout(QUIT_WAIT) {
            log::warn!("the NetworkManager thread did not answer ({e}); exiting anyway");
        }
    }
}

pub fn watch(waker: repriseapp::Waker) -> (Receiver<NmMsg>, NmHandle) {
    let (tx, rx) = channel();
    let (done_tx, done_rx) = channel();
    let (cmd_tx, cmd_rx) = async_channel::unbounded::<Cmd>();
    if let Err(e) = std::thread::Builder::new()
        .name("reprise-network-nm".into())
        .spawn(move || zbus::block_on(run(tx, waker, cmd_rx, done_tx)))
    {
        log::warn!("could not start the NetworkManager thread: {e}");
        cmd_tx.close();
    }
    (
        rx,
        NmHandle {
            cmds: cmd_tx,
            done: done_rx,
        },
    )
}

#[derive(Clone, Debug, PartialEq)]
enum Wake {
    Bus,
    Settings,
    Strength {
        path: String,
        strength: Option<u8>,
    },
    /// A radio's new bitrate (kbit/s) or the end of its scan (`LastScan`).
    Link {
        path: String,
        kbit: Option<u32>,
        scan: Option<i64>,
    },
    Ran {
        device: Option<String>,
        error: Option<String>,
        reply: Option<Box<NmMsg>>,
    },
    Quit,
}

/// A radio's bitrate and scan stamp and an access point's strength are patched in place; anything
/// else rebuilds.
fn wake_for_change(path: &str, iface: &str, changed: &Props) -> Option<Wake> {
    if iface == WIRELESS_IFACE
        && !changed.is_empty()
        && changed.keys().all(|k| k == "LastScan" || k == "Bitrate")
    {
        let kbit = changed.get("Bitrate").map(|v| u32::try_from(v.clone()));
        let scan = changed.get("LastScan").map(|v| i64::try_from(v.clone()));
        return Some(match (kbit.transpose(), scan.transpose()) {
            (Ok(kbit), Ok(scan)) => Wake::Link {
                path: path.to_string(),
                kbit,
                scan,
            },
            _ => Wake::Bus,
        });
    }
    if iface == AP_IFACE
        && !changed.is_empty()
        && changed.keys().all(|k| k == "Strength" || k == "LastSeen")
    {
        return Some(Wake::Strength {
            path: path.to_string(),
            strength: changed
                .get("Strength")
                .and_then(|v| u8::try_from(v.clone()).ok()),
        });
    }
    Some(Wake::Bus)
}

/// False when no device lists the access point: the snapshot is behind and wants a read.
fn patch_strength(snapshot: &mut Snapshot, path: &str, strength: Option<u8>) -> bool {
    let Some(wifi) = snapshot
        .devices
        .iter_mut()
        .filter_map(|d| d.wifi.as_mut())
        .find(|w| w.aps.iter().any(|a| a.path == path))
    else {
        return false;
    };
    let Some(strength) = strength else {
        return true;
    };
    for ap in wifi.aps.iter_mut().filter(|a| a.path == path) {
        ap.strength = strength;
        if ap.active {
            wifi.strength = strength;
        }
    }
    sort_aps(&mut wifi.aps);
    true
}

/// `kbit` is the new bitrate in kbit/s, `scan` a `LastScan`; false when no radio has `path`.
fn patch_link(snapshot: &mut Snapshot, path: &str, kbit: Option<u32>, scan: Option<i64>) -> bool {
    let Some(d) = (snapshot.devices.iter_mut()).find(|d| d.path == path && d.kind == Kind::Wifi)
    else {
        return false;
    };
    if let Some(kbit) = kbit {
        d.speed_mbit = kbit / 1000;
    }
    if let (Some(scan), Some(w)) = (scan, d.wifi.as_mut()) {
        w.last_scan = scan;
    }
    true
}

async fn run(
    tx: Sender<NmMsg>,
    waker: repriseapp::Waker,
    cmds: async_channel::Receiver<Cmd>,
    done: Sender<()>,
) {
    let send = |m: NmMsg| {
        if tx.send(m).is_ok() {
            waker.wake();
        }
    };
    let conn = zbus::connection::Builder::system()
        .method_timeout(CALL_TIMEOUT)
        .build()
        .await;
    let conn = match conn {
        Ok(c) => c,
        Err(e) => {
            log::info!("no system bus ({e}); no network to show");
            send(NmMsg::Snapshot(Snapshot::default()));
            while let Ok(cmd) = cmds.recv().await {
                if cmd == Cmd::Quit {
                    let _ = done.send(());
                    return;
                }
                log::warn!("no system bus; dropping {}", logged(&cmd));
                if let Some(refused) = save_answer(&cmd, Some(tr!("nm-save-no-bus")), None) {
                    send(refused);
                }
            }
            return;
        }
    };
    let mut snapshot = Snapshot::default();
    // Saved connections are read once and kept until a settings signal says otherwise.
    let mut saved_cache: Option<Vec<(String, HashMap<String, Props>)>> = None;
    let (wake_tx, wake_rx) = async_channel::unbounded::<Wake>();
    let _pump = pump(&conn, wake_tx.clone()).await;
    follow_switches(wake_tx.clone());
    let _commands = commands(&conn, cmds, wake_tx);
    let me = wifi::login_name(&conn).await;
    let mut rebuild = true;
    loop {
        if rebuild {
            let saved = match &saved_cache {
                Some(s) => s,
                None => saved_cache.insert(saved(&conn).await),
            };
            snapshot = build(&conn, &snapshot, saved, me.as_deref()).await;
        }
        send(NmMsg::Snapshot(snapshot.clone()));
        let Ok(first) = wake_rx.recv().await else {
            log::warn!("nothing left to watch; the network store stops here");
            let _ = done.send(());
            return;
        };
        // A wireless scan fires a signal per access point; drain what is pending so ten cost one
        // rebuild.
        let mut wakes = vec![first];
        while let Ok(w) = wake_rx.try_recv() {
            wakes.push(w);
        }
        rebuild = false;
        for wake in wakes {
            match wake {
                Wake::Bus => rebuild = true,
                Wake::Settings => {
                    saved_cache = None;
                    rebuild = true;
                }
                Wake::Strength { path, strength } => {
                    if !patch_strength(&mut snapshot, &path, strength) {
                        rebuild = true;
                    }
                }
                Wake::Link { path, kbit, scan } => {
                    if !patch_link(&mut snapshot, &path, kbit, scan) {
                        rebuild = true;
                    }
                }
                Wake::Ran {
                    device,
                    error,
                    reply,
                } => {
                    rebuild = true;
                    if let Some(msg) = reply {
                        send(*msg);
                    }
                    if let Some(body) = error {
                        send(NmMsg::Failed {
                            title: failure_title(device.as_deref(), &snapshot),
                            body,
                        });
                    }
                }
                Wake::Quit => {
                    let _ = done.send(());
                    return;
                }
            }
        }
    }
}

/// Bluetooth's switch counts towards airplane mode, and NetworkManager does not report it.
fn follow_switches(wakes: async_channel::Sender<Wake>) {
    let spawned = std::thread::Builder::new()
        .name("reprise-network-rfkill".into())
        .spawn(move || {
            if let Err(e) = reprisebus::rfkill::follow(|| wakes.send_blocking(Wake::Bus).is_ok()) {
                log::info!("radio switches are not followed: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("could not start the rfkill thread: {e}");
    }
}

/// Runs the commands in order beside the connection, so the loop keeps reading while a call waits
/// on the authentication dialog. The returned task must be kept alive.
fn commands(
    conn: &Connection,
    cmds: async_channel::Receiver<Cmd>,
    wakes: async_channel::Sender<Wake>,
) -> zruntime::Task<(), zruntime::Shared> {
    let bus = conn.clone();
    zruntime::spawn(async move {
        while let Ok(cmd) = cmds.recv().await {
            let wake = match cmd {
                Cmd::Quit => Wake::Quit,
                Cmd::Refresh => Wake::Settings,
                _ => ran(&cmd, command(&bus, &cmd, &wakes).await),
            };
            if wakes.send(wake).await.is_err() || cmd == Cmd::Quit {
                return;
            }
        }
    })
}

/// A command in the log: its name and device, never its fields.
fn logged(cmd: &Cmd) -> String {
    match cmd_device(cmd) {
        Some(device) => format!("{} on {device}", cmd.name()),
        None => cmd.name().to_string(),
    }
}

/// The answer an open sheet waits for; None for a command no sheet waits on.
fn save_answer(cmd: &Cmd, why: Option<String>, note: Option<String>) -> Option<NmMsg> {
    let vpn = |sheet: u64, name: &str, why, note| NmMsg::VpnSaved {
        sheet,
        name: name.trim().to_string(),
        why,
        note,
    };
    Some(match cmd {
        Cmd::SaveIp4 { conn_path, .. } => NmMsg::Ip4Saved {
            conn_path: conn_path.clone(),
            why,
        },
        Cmd::SaveWifi { conn_path, .. } => NmMsg::WifiSaved {
            conn_path: conn_path.clone(),
            why,
            note,
        },
        Cmd::SaveWireGuard { sheet, cfg, .. } => vpn(*sheet, &cfg.name, why, note),
        Cmd::SavePluginVpn { sheet, name, .. } => vpn(*sheet, name, why, note),
        _ => return None,
    })
}

/// A save's reason goes to its sheet and not to the log: NetworkManager may quote a typed value.
fn ran(cmd: &Cmd, result: Result<Option<NmMsg>, Failure>) -> Wake {
    if save_answer(cmd, None, None).is_some() {
        let (why, note) = match result {
            Ok(Some(NmMsg::WifiSaved { note, .. } | NmMsg::VpnSaved { note, .. })) => (None, note),
            Ok(_) => (None, None),
            Err(failure) => {
                log::warn!("{} did not go through", logged(cmd));
                match failure {
                    Failure::Dismissed => (Some(String::new()), None),
                    Failure::Text(why) => (Some(why), None),
                }
            }
        };
        return Wake::Ran {
            device: cmd_device(cmd).map(str::to_string),
            error: None,
            reply: save_answer(cmd, why, note).map(Box::new),
        };
    }
    let (reply, error) = match result {
        Ok(reply) => (reply.map(Box::new), None),
        Err(Failure::Dismissed) => {
            log::info!("{}: the password prompt was dismissed", logged(cmd));
            (None, None)
        }
        Err(Failure::Text(why)) => {
            log::warn!("{} failed: {why}", logged(cmd));
            match cmd {
                Cmd::Scan(_) => (None, None),
                Cmd::RenameProfile { device, .. } => {
                    let device = device.clone();
                    (Some(Box::new(NmMsg::RenameRefused { device, why })), None)
                }
                _ => (None, Some(why)),
            }
        }
    };
    Wake::Ran {
        device: cmd_device(cmd).map(str::to_string),
        error,
        reply,
    }
}

/// Drains into an unbounded channel, as a full 64-slot `MessageStream` would block zbus's socket
/// reader and the replies [`build`] awaits. The returned task must be kept alive.
async fn pump(
    conn: &Connection,
    wakes: async_channel::Sender<Wake>,
) -> zruntime::Task<(), zruntime::Shared> {
    let mut streams = subscribe(conn).await;
    zruntime::spawn(async move {
        while let Some(wake) = streams.next().await {
            if wakes.send(wake).await.is_err() {
                return;
            }
        }
        log::warn!("the network store's signal streams all ended");
    })
}

/// Matched by member alone: `StateChanged` and `PropertiesChanged` ride on many objects.
const SIGNALS: &[(&str, Wake)] = &[
    ("PropertiesChanged", Wake::Bus),
    ("StateChanged", Wake::Bus),
    ("DeviceAdded", Wake::Bus),
    ("DeviceRemoved", Wake::Bus),
    ("AccessPointAdded", Wake::Bus),
    ("AccessPointRemoved", Wake::Bus),
    ("NewConnection", Wake::Settings),
    ("ConnectionRemoved", Wake::Settings),
    ("Updated", Wake::Settings),
];

/// Built before the first snapshot. The rules match a path namespace, so later objects are watched.
async fn subscribe(conn: &Connection) -> futures_util::stream::BoxStream<'static, Wake> {
    let mut rules = Vec::new();
    for (member, _) in SIGNALS {
        match zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
            .path_namespace(MANAGER_PATH)
            .member(*member)
            .build()
        {
            Ok(r) => rules.push(r.into()),
            Err(e) => log::warn!("no match rule for {member}: {e}"),
        }
    }
    reprisebus::signals(conn, NAME, rules)
        .await
        .filter_map(|s| {
            std::future::ready(match s {
                reprisebus::Signal::OwnerChanged => Some(Wake::Settings),
                reprisebus::Signal::Message(m) => signal_wake(&m),
            })
        })
        .boxed()
}

fn signal_wake(m: &zbus::Message) -> Option<Wake> {
    let header = m.header();
    let member = header.member().map(|m| m.as_str());
    if member == Some("PropertiesChanged") {
        return property_wake(m);
    }
    Some(
        SIGNALS
            .iter()
            .find(|(name, _)| Some(*name) == member)
            .map_or(Wake::Bus, |(_, wake)| wake.clone()),
    )
}

fn property_wake(m: &zbus::Message) -> Option<Wake> {
    let header = m.header();
    let Some(path) = header.path() else {
        return Some(Wake::Bus);
    };
    match m.body().deserialize::<(String, Props, Vec<String>)>() {
        Ok((iface, changed, _invalidated)) => wake_for_change(path.as_str(), &iface, &changed),
        Err(_) => Some(Wake::Bus),
    }
}

#[cfg(test)]
mod tests;
