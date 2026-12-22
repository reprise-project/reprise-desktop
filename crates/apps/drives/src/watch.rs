//! The UDisks2 side: [`udisks::follow`] hands the app a whole [`Snapshot`] after
//! every change, and the calls the app asks for, each on its own thread (any can wait on polkit).
//! gvfs's mounts and its phones and cameras come the same way, for the devices to unmount.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use reprisefs::netshare::{self, Problem, Share};
use reprisefs::udisks::{self, Error, Snapshot, Udisks};
use zeroize::Zeroizing;

use crate::model::Target;

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const LOGIN: &str = "org.freedesktop.login1";
const SESSION_IFACE: &str = "org.freedesktop.login1.Session";

#[derive(Debug)]
pub enum Msg {
    Snapshot(Snapshot),
    Locked(String),
    Arrived(crate::model::Arrival),
    Mounted {
        volume: String,
        result: Result<PathBuf, Error>,
    },
    Unlocked {
        volume: String,
        result: Result<String, Error>,
    },
    Removed {
        target: Target,
        result: Result<(), Error>,
    },
    /// gvfs's mounts, after every change.
    Shares(Vec<Share>),
    /// The phones and cameras plugged in, after every change.
    Devices(Vec<reprisefs::portable::Device>),
    Unmounted {
        at: PathBuf,
        result: Result<(), Problem>,
    },
    /// A phone or camera mounted to open, by its URI.
    DeviceMounted {
        uri: String,
        result: Result<PathBuf, Problem>,
    },
}

type Poster = repriseapp::Poster<Msg>;

#[derive(Clone)]
pub struct Calls {
    udisks: Option<Udisks>,
    poster: Poster,
}

impl Calls {
    fn spawn(&self, name: &str, f: impl FnOnce(&Udisks, &Poster) + Send + 'static) {
        let Some(u) = self.udisks.clone() else {
            log::warn!("no system bus; {name} dropped");
            return;
        };
        let p = self.poster.clone();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("reprise-drives-{name}"))
            .spawn(move || f(&u, &p))
        {
            log::warn!("could not start {name}: {e}");
        }
    }

    pub fn arrived(&self, arrival: crate::model::Arrival) {
        self.spawn("arrival", move |u, p| {
            if session_locked(u) {
                p.post(Msg::Locked(arrival.volume().to_string()));
            } else {
                p.post(Msg::Arrived(arrival));
            }
        });
    }

    pub fn mount(&self, volume: String) {
        self.spawn("mount", move |u, p| {
            let result = u.mount(&volume);
            p.post(Msg::Mounted { volume, result });
        });
    }

    pub fn unlock(&self, volume: String, passphrase: Zeroizing<String>) {
        self.spawn("unlock", move |u, p| {
            let result = u.unlock(&volume, &passphrase);
            p.post(Msg::Unlocked { volume, result });
        });
    }

    pub fn lock(&self, volume: String) {
        self.spawn("lock", move |u, _| {
            if let Err(e) = u.lock(&volume) {
                log::warn!("locking {volume}: {e}");
            }
        });
    }

    /// Unmounts the phone or camera gvfs mounted at `at`; `force` drops what is still open on it.
    pub fn unmount(&self, at: PathBuf, force: bool) {
        let p = self.poster.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("reprise-drives-unmount".into())
            .spawn(move || {
                let result = netshare::unmount(&at, force);
                p.post(Msg::Unmounted { at, result });
            })
        {
            log::warn!("could not start unmount: {e}");
        }
    }

    /// Mounts the phone or camera at `uri` through gvfs.
    pub fn mount_device(&self, uri: String) {
        let p = self.poster.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("reprise-drives-mount-device".into())
            .spawn(move || {
                let result = reprisefs::portable::mount(&uri);
                p.post(Msg::DeviceMounted { uri, result });
            })
        {
            log::warn!("could not start a device mount: {e}");
        }
    }

    /// Safely removes the drive or disk image `target`.
    pub fn remove(&self, target: Target) {
        self.spawn("remove", move |u, p| {
            let snap = u.snapshot();
            let result = match &target {
                Target::Disk(disk) => u.safely_remove(&snap, disk),
                Target::Image(loop_path) => u.eject_image(&snap, loop_path),
                Target::Mount(_) => return,
            };
            p.post(Msg::Removed { target, result });
        });
    }
}

fn session_locked(u: &Udisks) -> bool {
    let conn = u.connection();
    let reply = reprisebus::wait(conn.call_method(
        Some(LOGIN),
        "/org/freedesktop/login1/session/auto",
        Some(PROPERTIES),
        "Get",
        &(SESSION_IFACE, "LockedHint"),
    ));
    reply
        .and_then(|m| m.body().deserialize::<zbus::OwnedVariant>())
        .ok()
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

pub fn watch(waker: repriseapp::Waker) -> (Receiver<Msg>, Calls) {
    let (poster, rx) = Poster::channel(waker);
    let calls = Calls {
        udisks: Udisks::system(),
        poster: poster.clone(),
    };
    let shares = poster.clone();
    netshare::follow(move |s| {
        shares.post(Msg::Shares(s.shares));
        true
    });
    let devices = poster.clone();
    reprisefs::portable::follow(move |d| devices.post(Msg::Devices(d)));
    udisks::follow(move |s| poster.post(Msg::Snapshot(s)));
    (rx, calls)
}
