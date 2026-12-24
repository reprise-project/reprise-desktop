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
    /// Removing the target takes a while; its answer is still to come.
    Slow(Target),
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
    /// False when `f` does not run.
    fn spawn(&self, name: &str, f: impl FnOnce(&Udisks, &Poster) + Send + 'static) -> bool {
        let Some(u) = self.udisks.clone() else {
            log::warn!("no system bus; {name} dropped");
            return false;
        };
        let p = self.poster.clone();
        let ran = std::thread::Builder::new()
            .name(format!("reprise-drives-{name}"))
            .spawn(move || f(&u, &p));
        if let Err(e) = &ran {
            log::warn!("could not start {name}: {e}");
        }
        ran.is_ok()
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
    /// False when no answer will come.
    pub fn unmount(&self, at: PathBuf, force: bool) -> bool {
        let p = self.poster.clone();
        let ran = std::thread::Builder::new()
            .name("reprise-drives-unmount".into())
            .spawn(move || {
                let slow = || p.post(Msg::Slow(Target::Mount(at.clone())));
                let result = udisks::telling_when_slow(|| netshare::unmount(&at, force), slow);
                p.post(Msg::Unmounted { at, result });
            });
        if let Err(e) = &ran {
            log::warn!("could not start unmount: {e}");
        }
        ran.is_ok()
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

    /// Safely removes the drive or disk image `target`. False when no answer will come.
    pub fn remove(&self, target: Target) -> bool {
        self.spawn("remove", move |u, p| {
            let result = match &target {
                Target::Disk(disk) => udisks::telling_when_slow(
                    || u.safely_remove(&u.snapshot(), disk),
                    || p.post(Msg::Slow(target.clone())),
                ),
                Target::Image(loop_path) => u.eject_image(&u.snapshot(), loop_path),
                Target::Mount(_) => return,
            };
            p.post(Msg::Removed { target, result });
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::mpsc;
    use zbus::OwnedObjectPath;

    /// A UDisks2 that lists its drives only once told to.
    struct Late(Mutex<mpsc::Receiver<()>>);

    #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl Late {
        fn get_managed_objects(&self) -> HashMap<OwnedObjectPath, HashMap<String, u8>> {
            let _ = reprisebus::mutex::lock(&self.0).recv();
            HashMap::new()
        }
    }

    #[test]
    fn a_removal_is_told_of_while_udisks_has_not_listed_its_drives() {
        let Some(bus) = reprisebus::testbus::bus() else {
            return;
        };
        let (go, wait) = mpsc::channel();
        let connect = |b: zbus::connection::Builder<'static>| {
            zbus::block_on(b.build()).expect("a connection")
        };
        let _service = connect(
            zbus::connection::Builder::address(bus.1.as_str())
                .name("org.freedesktop.UDisks2")
                .serve_at("/org/freedesktop/UDisks2", Late(Mutex::new(wait))),
        );
        let client = connect(zbus::connection::Builder::address(bus.1.as_str()));
        let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
        let calls = Calls {
            udisks: Some(Udisks::on(client)),
            poster,
        };
        assert!(calls.remove(Target::Disk("stick".into())));
        let first = rx.recv_timeout(std::time::Duration::from_secs(10));
        go.send(()).expect("the service waits");
        assert!(matches!(first, Ok(Msg::Slow(_))), "{first:?}");
        let last = rx.recv_timeout(std::time::Duration::from_secs(60));
        assert!(matches!(last, Ok(Msg::Removed { .. })), "{last:?}");
    }
}
