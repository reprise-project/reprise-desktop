//! Phones and cameras through gvfs's MTP and PTP volume monitors: the devices plugged in, and
//! mounting one with `gio mount` onto a FUSE folder, which [`netshare::follow`] then lists.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use zbus::OwnedVariant;
use zbus::zvariant::Type;

use crate::netshare::{self, Problem, Share};
use crate::places::Gadget;
use crate::udisks::own_name;

/// Of gvfs-mtp and gvfs-gphoto2. A missing one answers with an error and lists nothing.
const MONITORS: [&str; 2] = [
    "org.gtk.vfs.MTPVolumeMonitor",
    "org.gtk.vfs.GPhoto2VolumeMonitor",
];
const MONITOR_PATH: &str = "/org/gtk/Private/RemoteVolumeMonitor";
const MONITOR: &str = "org.gtk.Private.RemoteVolumeMonitor";
/// The URI schemes, and gvfs backends, of the devices listed here.
pub const SCHEMES: &[&str] = &["mtp", "gphoto2"];
/// A plug or unplug costs one read after this pause.
const SETTLE: Duration = Duration::from_millis(150);
/// A phone can be slow to open its first session, so a mount gets this long.
const MOUNT_WAIT: Duration = Duration::from_secs(60);

/// A phone or camera, plugged in or mounted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// The volume monitor's name for it, else its mount's.
    pub name: String,
    pub kind: Gadget,
    /// The location `gio mount` takes: `mtp://SERIAL/`, `gphoto2://SERIAL/`.
    pub uri: String,
    /// Its FUSE folder while gvfs has it mounted.
    pub mount: Option<PathBuf>,
}

impl Device {
    /// Whether `share`'s backend and host are the URI's scheme and host.
    fn is_mounted_as(&self, share: &Share) -> bool {
        split(&self.uri).is_some_and(|(scheme, host)| share.backend == scheme && share.host == host)
    }
}

/// A URI's scheme and its host, percent-decoded.
fn split(uri: &str) -> Option<(&str, String)> {
    let (scheme, rest) = uri.split_once("://")?;
    let host = rest.split('/').next().unwrap_or_default();
    let host = crate::trash::percent_decode(host);
    Some((scheme, String::from_utf8_lossy(&host).into_owned()))
}

/// Gives gvfs's mounts of phones and cameras among `shares` their devices' names and icons:
/// gvfs names every MTP mount `mtp`. One no device matches is named after its host.
pub fn dress(shares: &mut [Share], devices: &[Device]) {
    for s in shares.iter_mut().filter(|s| s.is_portable()) {
        match devices.iter().find(|d| d.is_mounted_as(s)) {
            Some(d) => {
                s.name = d.name.clone();
                s.icon = crate::places::DriveKind::Portable(d.kind)
                    .icon()
                    .to_string();
            }
            None => s.name = mount_name(s),
        }
    }
}

/// Its own name, else its host's words: `Google_Pixel_7_2A0F` as `Google Pixel 7 2A0F`.
fn mount_name(s: &Share) -> String {
    let own = own_name(&s.name);
    match own.is_empty() || s.name == s.backend {
        true => own_name(&s.host.replace('_', " ")),
        false => own,
    }
}

/// `devices` with the FUSE folders of those gvfs mounted among `shares`, then the phones and
/// cameras mounted with no monitor listing them, by name.
pub fn with_mounts(devices: &[Device], shares: &[Share]) -> Vec<Device> {
    let mut out: Vec<Device> = devices
        .iter()
        .map(|d| Device {
            mount: (shares.iter())
                .find(|s| d.is_mounted_as(s))
                .map(|s| s.path.clone()),
            ..d.clone()
        })
        .collect();
    let mut alone: Vec<Device> = (shares.iter())
        .filter(|s| s.is_portable() && !devices.iter().any(|d| d.is_mounted_as(s)))
        .map(|s| Device {
            name: mount_name(s),
            kind: Gadget::from_icon(&s.icon),
            uri: format!("{}://{}/", s.backend, s.host),
            mount: Some(s.path.clone()),
        })
        .collect();
    alone.sort_by_key(|d| d.name.to_lowercase());
    out.extend(alone);
    out
}

/// The FUSE folder of the phone or camera holding `dir`, and its mount's name. Asks no monitor.
pub fn mount_holding(dir: &Path) -> Option<(PathBuf, String)> {
    let named = |n: &std::ffi::OsStr| (n.to_str()).is_some_and(|n| folder_spec(n).is_some());
    if !dir.iter().any(named) {
        return None;
    }
    let root = crate::ops::gvfs_root(dir)?;
    named_in(dir, &root, &[])
}

/// The monitors' name for the device mounted at `folder`; None when none answers for it. Waits on
/// the bus, never on the mount.
pub fn device_name(folder: &Path) -> Option<String> {
    listed_name(folder, &plugged())
}

fn listed_name(folder: &Path, devices: &[Device]) -> Option<String> {
    let share = share_holding(folder, folder.parent()?)?;
    (devices.iter().find(|d| d.is_mounted_as(&share))).map(|d| d.name.clone())
}

/// [`mount_holding`] in gvfs's mount at `root`, named after its device in `devices`.
fn named_in(dir: &Path, root: &Path, devices: &[Device]) -> Option<(PathBuf, String)> {
    let mut share = [share_holding(dir, root)?];
    dress(&mut share, devices);
    let [s] = share;
    Some((s.path, s.name))
}

/// `gphoto2:host=%5Busb%3A001%2C005%5D` as `gphoto2` and `[usb:001,005]`, for a phone or camera.
fn folder_spec(name: &str) -> Option<(&str, String)> {
    let (backend, spec) = name.split_once(':')?;
    let host = spec.split(',').find_map(|kv| kv.strip_prefix("host="))?;
    let host = crate::trash::percent_decode(host);
    (SCHEMES.contains(&backend)).then(|| (backend, String::from_utf8_lossy(&host).into_owned()))
}

/// The unnamed share of the phone or camera whose folder in gvfs's mount `root` holds `dir`.
fn share_holding(dir: &Path, root: &Path) -> Option<Share> {
    let folder = dir.strip_prefix(root).ok()?.iter().next()?;
    let (backend, host) = folder_spec(folder.to_str()?)?;
    Some(Share {
        name: String::new(),
        icon: String::new(),
        path: root.join(folder),
        backend: backend.to_string(),
        host,
    })
}

/// The phones and cameras plugged in now; none without a session bus or the monitors.
fn plugged() -> Vec<Device> {
    let Ok(conn) = reprisebus::session() else {
        return Vec::new();
    };
    (MONITORS.iter())
        .filter_map(|m| zbus::block_on(read(&conn, m)).ok())
        .flatten()
        .collect()
}

/// Mounts the device at `uri` and gives its FUSE folder. Runs `gio` and waits on it.
pub fn mount(uri: &str) -> Result<PathBuf, Problem> {
    let ran = netshare::run_gio(&["mount", "--", uri], MOUNT_WAIT).map(|_| ());
    mounted(ran, || netshare::local_path(uri))
}

/// The folder `folder` reads after a `gio mount` that ended with `ran`. gio refuses a device
/// already mounted in the session's language, so a failure whose folder is there counts as mounted.
fn mounted(
    ran: Result<(), Problem>,
    folder: impl FnOnce() -> Option<PathBuf>,
) -> Result<PathBuf, Problem> {
    match ran {
        Ok(()) => folder().ok_or(Problem::NoFolder),
        Err(Problem::Other(why)) => folder().filter(|p| p.is_dir()).ok_or(Problem::Other(why)),
        Err(e) => Err(e),
    }
}

/// `(id, name, gicon, symbolic_gicon, uuid, activation_uri, can_mount, should_automount,
/// drive_id, mount_id, identifiers, sort_key, expansion)`.
type Volume = (
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
    bool,
    String,
    String,
    HashMap<String, String>,
    String,
    HashMap<String, OwnedVariant>,
);

/// A drive's 17 fields, read only to reach the volumes after them.
#[allow(dead_code)]
#[derive(Deserialize, Type)]
#[cfg_attr(test, derive(serde::Serialize))]
struct Drive(
    String,
    String,
    String,
    String,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    u32,
    Vec<String>,
    HashMap<String, String>,
    String,
    HashMap<String, OwnedVariant>,
);

/// `(id, name, gicon, symbolic_gicon, uuid, root_uri, can_unmount, volume_id, x_content_types,
/// sort_key, expansion)`.
type Mount = (
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
    String,
    Vec<String>,
    String,
    HashMap<String, OwnedVariant>,
);

/// The volumes a monitor lists that `gio mount` can take, ordered as the monitor sorts them.
fn devices(mut volumes: Vec<Volume>) -> Vec<Device> {
    volumes.sort_by(|a, b| a.11.cmp(&b.11).then_with(|| a.1.cmp(&b.1)));
    volumes
        .into_iter()
        .filter(|v| v.6 && split(&v.5).is_some_and(|(scheme, _)| SCHEMES.contains(&scheme)))
        .map(|v| Device {
            kind: Gadget::from_icon(netshare::themed_icon(&v.2).unwrap_or_default()),
            name: own_name(&v.1),
            uri: v.5,
            mount: None,
        })
        .filter(|d| !d.name.is_empty())
        .collect()
}

/// Posts the plugged-in devices once each monitor answered or is not installed, then after a burst
/// of plugs and unplugs, from its own thread. Asking starts an installed monitor that has not run.
pub fn follow(post: impl FnMut(Vec<Device>) + Send + 'static) {
    if let Err(e) = std::thread::Builder::new()
        .name("gvfs-devices".into())
        .spawn(move || zbus::block_on(run(post)))
    {
        log::warn!("could not start the gvfs devices thread: {e}");
    }
}

async fn run(mut post: impl FnMut(Vec<Device>)) {
    match reprisebus::session() {
        Ok(conn) => run_on(&conn, post).await,
        Err(e) => {
            log::info!("no session bus ({e}); no phones or cameras to follow");
            post(Vec::new());
        }
    }
}

async fn run_on(conn: &zbus::Connection, mut post: impl FnMut(Vec<Device>)) {
    let mut signals = futures_util::stream::SelectAll::new();
    for name in MONITORS {
        let mut rules = Vec::new();
        for member in ["VolumeAdded", "VolumeRemoved", "VolumeChanged"] {
            match zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(name)
                .interface(MONITOR)
                .member(member)
                .build()
            {
                Ok(r) => rules.push(r.into()),
                Err(e) => log::warn!("no match rule for {name} {member}: {e}"),
            }
        }
        signals.push(reprisebus::signals(conn, name, rules).await);
    }
    let mut reading = reprisebus::Reading::default();
    // None for a monitor that has not answered: its devices would read as plugged in later.
    let mut lists: [Option<Vec<Device>>; MONITORS.len()] = Default::default();
    loop {
        let read = async {
            let mut failed = false;
            for (name, list) in MONITORS.iter().zip(&mut lists) {
                match read(conn, name).await {
                    Ok(read) => *list = Some(read),
                    // One that is not installed is not asked again: one that comes takes its
                    // name, which is a signal. One with devices may only have failed to start.
                    Err(e)
                        if reprisebus::error::no_service(&e)
                            && list.as_ref().is_none_or(Vec::is_empty) =>
                    {
                        *list = Some(Vec::new());
                    }
                    Err(_) => failed = true,
                }
            }
            failed
        };
        let Some((failed, again)) = reprisebus::while_reading(&mut signals, read, |_| true).await
        else {
            break;
        };
        if let Some(all) = lists.iter().cloned().collect::<Option<Vec<_>>>() {
            post(all.concat());
        }
        if !again && !reading.due(&mut signals, failed).await {
            break;
        }
        reprisebus::draining(&mut signals, async_io::Timer::after(SETTLE), |_| {}).await;
    }
    log::warn!("the gvfs volume monitor streams all ended");
}

/// None without a session bus or gvfs-gphoto2's monitor. Waits on the bus.
pub fn cameras() -> Vec<Device> {
    let Ok(conn) = reprisebus::session() else {
        return Vec::new();
    };
    zbus::block_on(read(&conn, MONITORS[1])).unwrap_or_default()
}

/// The devices monitor `name` lists. On an error (restarting, or not installed) its last list
/// stands, so that its devices do not read as plugged in again.
async fn read(conn: &zbus::Connection, name: &str) -> zbus::Result<Vec<Device>> {
    let reply = conn
        .call_method(Some(name), MONITOR_PATH, Some(MONITOR), "List", &())
        .await
        .inspect_err(|e| log::debug!("no volumes from {name} ({e})"))?;
    let (_, volumes, _): (Vec<Drive>, Vec<Volume>, Vec<Mount>) = reply.body().deserialize()?;
    Ok(devices(volumes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_device_already_mounted_opens_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let at = || Some(dir.path().to_path_buf());
        let refused = || Err(Problem::Other("Location is already mounted".into()));
        assert_eq!(mounted(refused(), at), Ok(dir.path().to_path_buf()));
        assert_eq!(mounted(Ok(()), at), Ok(dir.path().to_path_buf()));
        let gone = || Some(dir.path().join("gone"));
        assert_eq!(
            mounted(refused(), gone),
            Err(Problem::Other("Location is already mounted".into()))
        );
        assert_eq!(mounted(Ok(()), || None), Err(Problem::NoFolder));
        assert_eq!(mounted(Err(Problem::NoGio), at), Err(Problem::NoGio));
    }

    fn volume(name: &str, icon: &str, uri: &str, sort: &str) -> Volume {
        (
            "0x55d1".into(),
            name.into(),
            icon.into(),
            String::new(),
            String::new(),
            uri.into(),
            true,
            true,
            String::new(),
            String::new(),
            HashMap::new(),
            sort.into(),
            HashMap::new(),
        )
    }

    /// Refuses its first listing.
    #[derive(Default)]
    struct Busy(AtomicBool);

    #[zbus::interface(name = "org.gtk.Private.RemoteVolumeMonitor")]
    impl Busy {
        fn list(&self) -> zbus::fdo::Result<(Vec<Drive>, Vec<Volume>, Vec<Mount>)> {
            match self.0.swap(true, Ordering::SeqCst) {
                false => Err(zbus::fdo::Error::Failed("busy".into())),
                true => Ok((
                    Vec::new(),
                    vec![volume("Pixel 8", "phone", "mtp://Pixel_8/", "")],
                    Vec::new(),
                )),
            }
        }
    }

    #[test]
    fn nothing_is_posted_until_a_monitor_that_did_not_answer_is_asked_again() {
        use reprisebus::testbus;
        let Some(bus) = testbus::bus_with_no_services() else {
            return;
        };
        let (conn, _monitor) = zbus::block_on(async {
            let monitor = testbus::connect(&bus.1).await;
            testbus::serve(&monitor, MONITOR_PATH, Busy::default()).await;
            monitor.request_name(MONITORS[0]).await.unwrap();
            (testbus::connect(&bus.1).await, monitor)
        });
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            zbus::block_on(run_on(&conn, |d| _ = tx.send(d.len())));
        });
        assert_eq!(rx.recv_timeout(testbus::CEILING), Ok(1));
    }

    fn share(name: &str, backend: &str, host: &str, path: &str) -> Share {
        Share {
            name: name.into(),
            icon: "multimedia-player".into(),
            path: path.into(),
            backend: backend.into(),
            host: host.into(),
        }
    }

    #[test]
    fn a_monitors_volumes_list_as_devices_named_and_iconed_by_it() {
        let got = devices(vec![
            volume(
                "\u{202e}Pixel 7\n",
                ". GThemedIcon phone multimedia-player",
                "mtp://Google_Pixel_7_2A0F/",
                "b",
            ),
            volume("\u{200f}", "phone", "mtp://Nameless/", "d"),
            volume(
                "Canon EOS 250D",
                "camera-photo",
                "gphoto2://%5Busb%3A001%2C005%5D/",
                "a",
            ),
            volume("Some Disk", "drive-harddisk", "file:///run/media/u/X", "c"),
        ]);
        assert_eq!(
            got,
            vec![
                Device {
                    name: "Canon EOS 250D".into(),
                    kind: Gadget::Camera,
                    uri: "gphoto2://%5Busb%3A001%2C005%5D/".into(),
                    mount: None,
                },
                Device {
                    name: "Pixel 7".into(),
                    kind: Gadget::Phone,
                    uri: "mtp://Google_Pixel_7_2A0F/".into(),
                    mount: None,
                },
            ]
        );
    }

    #[test]
    fn a_volume_that_cannot_mount_or_has_no_name_is_left_out() {
        let mut locked = volume("Pixel 7", "phone", "mtp://P/", "");
        locked.6 = false;
        assert!(devices(vec![locked, volume("", "phone", "mtp://Q/", "")]).is_empty());
    }

    #[test]
    fn a_mounted_device_gets_its_fuse_folder_from_the_mount_with_its_host() {
        let plugged = devices(vec![
            volume(
                "Pixel 7",
                "multimedia-player",
                "mtp://Google_Pixel_7_2A0F/",
                "a",
            ),
            volume(
                "EOS",
                "camera-photo",
                "gphoto2://%5Busb%3A001%2C005%5D/",
                "b",
            ),
        ]);
        let shares = [
            share(
                "Pixel 7",
                "mtp",
                "Google_Pixel_7_2A0F",
                "/run/user/1000/gvfs/mtp:host=Google_Pixel_7_2A0F",
            ),
            share(
                "public on nas",
                "smb-share",
                "nas",
                "/run/user/1000/gvfs/smb-share:server=nas,share=public",
            ),
        ];
        let got = with_mounts(&plugged, &shares);
        assert_eq!(
            got[0].mount.as_deref(),
            Some(std::path::Path::new(
                "/run/user/1000/gvfs/mtp:host=Google_Pixel_7_2A0F"
            ))
        );
        assert_eq!(got[0].kind, Gadget::Player);
        assert_eq!(got[1].mount, None, "the camera is not mounted");
        assert_eq!(got.len(), 2, "the SMB share is no device");
        let camera = share(
            "EOS",
            "gphoto2",
            "[usb:001,005]",
            "/run/user/1000/gvfs/gphoto2:host=%5Busb%3A001%2C005%5D",
        );
        assert!(with_mounts(&plugged, &[camera])[1].mount.is_some());
    }

    #[test]
    fn a_phones_mount_takes_its_devices_name_and_icon_or_its_hosts_words() {
        let plugged = devices(vec![volume(
            "Test Phone",
            "phone",
            "mtp://Reprise_Test_Test_Phone_RPT0001/",
            "",
        )]);
        let mut shares = vec![
            share(
                "mtp",
                "mtp",
                "Reprise_Test_Test_Phone_RPT0001",
                "/run/user/1000/gvfs/mtp:host=Reprise_Test_Test_Phone_RPT0001",
            ),
            share(
                "mtp",
                "mtp",
                "Other_Phone\u{202e}",
                "/run/user/1000/gvfs/mtp:host=Other_Phone",
            ),
            share(
                "public on nas",
                "smb-share",
                "nas",
                "/run/user/1000/gvfs/smb",
            ),
        ];
        dress(&mut shares, &plugged);
        assert_eq!(
            (shares[0].name.as_str(), shares[0].icon.as_str()),
            ("Test Phone", "phone")
        );
        assert_eq!(shares[1].name, "Other Phone");
        assert_eq!(shares[2].name, "public on nas");
        let once = shares.clone();
        dress(&mut shares, &[]);
        assert_eq!(
            shares, once,
            "a dressed mount keeps its name when the device list changes"
        );
    }

    #[test]
    fn a_folder_in_a_cameras_mount_names_the_camera() {
        let root = Path::new("/run/user/1000/gvfs");
        let plugged = devices(vec![volume(
            "Test Camera",
            "camera-photo",
            "gphoto2://%5Busb%3A001%2C005%5D/",
            "",
        )]);
        let named = |dir: &str, plugged: &[Device]| {
            let (path, name) = named_in(Path::new(dir), root, plugged)?;
            Some((path.display().to_string(), name))
        };
        let folder = "/run/user/1000/gvfs/gphoto2:host=%5Busb%3A001%2C005%5D";
        let want = Some((folder.to_string(), "Test Camera".to_string()));
        assert_eq!(named(&format!("{folder}/DCIM/100CANON"), &plugged), want);
        assert_eq!(named(folder, &plugged), want);
        assert_eq!(
            listed_name(Path::new(folder), &plugged).as_deref(),
            Some("Test Camera"),
            "the device's folder alone names the device"
        );
        assert_eq!(
            listed_name(Path::new(folder), &[]),
            None,
            "no monitor lists it, so no name stands in for the monitor's"
        );
        assert_eq!(
            named(
                "/run/user/1000/gvfs/mtp:host=Google_Pixel_7_2A0F/Music",
                &[]
            ),
            Some((
                "/run/user/1000/gvfs/mtp:host=Google_Pixel_7_2A0F".to_string(),
                "Google Pixel 7 2A0F".to_string()
            )),
            "a phone no monitor lists is named after its host"
        );
        assert_eq!(
            named("/run/user/1000/gvfs/smb-share:server=nas,share=public", &[]),
            None
        );
        assert_eq!(named("/home/u/mtp:host=Pixel", &[]), None);
    }

    #[test]
    fn a_mounted_phone_no_monitor_lists_still_shows() {
        let shares = [share(
            "Galaxy S24",
            "mtp",
            "SAMSUNG_SAMSUNG_Android_R5C",
            "/run/user/1000/gvfs/mtp:host=SAMSUNG_SAMSUNG_Android_R5C",
        )];
        let got = with_mounts(&[], &shares);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "Galaxy S24");
        assert_eq!(got[0].uri, "mtp://SAMSUNG_SAMSUNG_Android_R5C/");
        assert!(got[0].mount.is_some());
    }
}
