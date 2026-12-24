//! What the applet decides from UDisks2 snapshots, with no bus.

use std::path::{Path, PathBuf};

use reprisefs::netshare::{Problem, Share};
use reprisefs::portable::Device;
use reprisefs::udisks::{Disk, Image, Snapshot, Volume};
use reprisekit::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arrival {
    Mount(String),
    Unlock(String),
}

impl Arrival {
    pub fn volume(&self) -> &str {
        match self {
            Arrival::Mount(v) | Arrival::Unlock(v) => v,
        }
    }
}

/// `[drives] on_insert`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnInsert {
    #[default]
    Ask,
    Mount,
    Open,
    Nothing,
}

impl OnInsert {
    /// An unknown value is the default.
    pub fn parse(s: &str) -> OnInsert {
        match s {
            "mount" => OnInsert::Mount,
            "open" => OnInsert::Open,
            "nothing" => OnInsert::Nothing,
            _ => OnInsert::Ask,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Ask(Arrival),
    /// Mount (a locked container: the passphrase box, then mount), then
    /// open a window on it when `open`, else the "Mounted at" balloon.
    Go {
        arrival: Arrival,
        open: bool,
    },
    Nothing,
}

pub fn act(arrival: Arrival, mode: OnInsert) -> Act {
    match mode {
        OnInsert::Ask => Act::Ask(arrival),
        OnInsert::Mount => Act::Go {
            arrival,
            open: false,
        },
        OnInsert::Open => Act::Go {
            arrival,
            open: true,
        },
        OnInsert::Nothing => Act::Nothing,
    }
}

/// Whether `v` is the user's own removable volume and fine to act on without being asked. A
/// cleartext volume carries its container's hints. `HintAuto` is ignored: e2fsprogs and xfsprogs
/// clear it on every volume of their kind, and arrivals under a lock are already left alone
/// (watch.rs). A disk image is Explorer's to mount.
fn auto(snap: &Snapshot, v: &Volume) -> bool {
    snap.removable(v) && v.image.is_none()
}

/// What is new in `next` that the applet mounts or unlocks on its own: a volume, or one whose
/// file system or container side is new (a card put into a reader already plugged in). With no
/// `prev`, nothing: the drives there when the session starts are left as they are.
///
/// A cleartext volume is not one of them: the applet mounts it once its
/// own unlock returns. UDisks2 notes who unlocked it only then, and a
/// mount before that is asked for an administrator's password.
pub fn arrivals(prev: Option<&Snapshot>, next: &Snapshot) -> Vec<Arrival> {
    let Some(prev) = prev else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for v in &next.volumes {
        if !auto(next, v) {
            continue;
        }
        // Not by its UUID: a formatted drive has a new one and is no new drive.
        let before = (prev.volume(&v.path))
            .filter(|p| p.disk == v.disk && drive_size(prev, p) == drive_size(next, v));
        if v.filesystem
            && v.mounts.is_empty()
            && v.backing.is_none()
            && before.is_none_or(|p| !p.filesystem)
        {
            out.push(Arrival::Mount(v.path.clone()));
        }
        if v.encrypted && v.cleartext.is_none() && before.is_none_or(|p| !p.encrypted) {
            out.push(Arrival::Unlock(v.path.clone()));
        }
    }
    out
}

/// Of the whole drive `v` is on, in bytes: it tells two sticks without a serial number apart.
fn drive_size(snap: &Snapshot, v: &Volume) -> Option<u64> {
    let on = snap.volumes.iter().filter(|o| o.disk == v.disk);
    on.map(|o| o.size).max()
}

/// Whether `snap` still shows `named`, neither mounted nor unlocked since `a` offered that. A path
/// alone does not tell: the next drive plugged in can get it.
pub fn stands(snap: &Snapshot, a: &Arrival, named: &Volume) -> bool {
    snap.volume(a.volume()).is_some_and(|v| {
        v.same_as(named)
            && match a {
                Arrival::Mount(_) => v.mounts.is_empty(),
                Arrival::Unlock(_) => v.locked(),
            }
    })
}

/// What a Safely Remove row takes away.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// A removable drive, by its UDisks2 path.
    Disk(String),
    /// A disk image Explorer mounted, by its loop device's UDisks2 path.
    Image(String),
    /// A phone or camera gvfs mounted, by its FUSE folder.
    Mount(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub target: Target,
    pub label: String,
    /// It is being removed: a greyed row.
    pub removing: bool,
}

/// `entries` with those among `removing` (each with its drive's name) greyed as being removed.
/// One whose volumes are all unmounted by now has no entry of its own and goes last.
pub fn with_removing<'a>(
    mut entries: Vec<Entry>,
    removing: impl Iterator<Item = (&'a Target, &'a str)>,
) -> Vec<Entry> {
    let mut unmounted = Vec::new();
    for (target, name) in removing {
        let row = Entry {
            target: target.clone(),
            label: tr!("removing", device = name),
            removing: true,
        };
        match entries.iter_mut().find(|e| e.target == *target) {
            Some(e) => *e = row,
            None => unmounted.push(row),
        }
    }
    unmounted.sort_by(|a, b| a.label.cmp(&b.label));
    entries.extend(unmounted);
    entries
}

fn mounted_on<'a>(snap: &'a Snapshot, disk: &Disk) -> Vec<&'a Volume> {
    snap.volumes_on(&disk.path)
        .into_iter()
        .filter(|v| !v.mounts.is_empty() && snap.removable(v))
        .collect()
}

/// A row per removable drive with something mounted, or that may still be written to (`unsure`, by
/// its path), in drive order: "Safely remove <drive> - <volume names>"; one per disk image with something
/// mounted, named after its file; then one per phone or camera gvfs mounted
/// among `shares`: "Safely remove <device>".
pub fn entries(snap: &Snapshot, shares: &[Share], unsure: &dyn Fn(&str) -> bool) -> Vec<Entry> {
    let mut out = drive_entries(snap, unsure);
    out.extend(image_entries(snap));
    out.extend(shares.iter().filter(|s| s.is_portable()).map(|s| Entry {
        target: Target::Mount(s.path.clone()),
        label: tr!("safely-remove", device = s.name.as_str()),
        removing: false,
    }));
    out
}

fn drive_entries(snap: &Snapshot, unsure: &dyn Fn(&str) -> bool) -> Vec<Entry> {
    snap.disks
        .iter()
        .filter(|d| d.removable)
        .filter_map(|d| {
            let mounted = mounted_on(snap, d);
            let names: Vec<String> = mounted.iter().map(|v| v.name(Some(d))).collect();
            let label = match names.is_empty() {
                false => with_volumes(&d.name(), &names),
                true if unsure(&d.path) => tr!("safely-remove", device = d.name()),
                true => return None,
            };
            Some(Entry {
                target: Target::Disk(d.path.clone()),
                label,
                removing: false,
            })
        })
        .collect()
}

fn with_volumes(drive: &str, names: &[String]) -> String {
    tr!(
        "safely-remove-drive",
        drive = drive,
        volumes = names.join(", ")
    )
}

pub fn mounted_in<'a>(snap: &'a Snapshot, loop_path: &str) -> Vec<&'a Volume> {
    (snap.volumes.iter())
        .filter(|v| v.image.as_ref().is_some_and(|i| i.loop_path == loop_path))
        .filter(|v| !v.mounts.is_empty() && snap.removable(v))
        .collect()
}

fn image_entries(snap: &Snapshot) -> Vec<Entry> {
    let mut images: Vec<&Image> = Vec::new();
    for image in snap.volumes.iter().filter_map(|v| v.image.as_ref()) {
        if !images.iter().any(|i| i.loop_path == image.loop_path) {
            images.push(image);
        }
    }
    (images.into_iter())
        .filter_map(|image| {
            let mounted = mounted_in(snap, &image.loop_path);
            if mounted.is_empty() {
                return None;
            }
            let file = image.name();
            // A volume with no label goes by the file's name.
            let names: Vec<String> = (mounted.iter().map(|v| v.name(None)))
                .filter(|n| *n != file)
                .collect();
            Some(Entry {
                target: Target::Image(image.loop_path.clone()),
                label: match names.is_empty() {
                    true => tr!("safely-remove", device = file),
                    false => with_volumes(&file, &names),
                },
                removing: false,
            })
        })
        .collect()
}

pub fn volume_name(snap: &Snapshot, v: &Volume) -> String {
    v.name(snap.disk_of(v))
}

/// The name the passphrase box gives a locked container: its label, else
/// its drive's name, since a container's label is often empty.
pub fn container_name(snap: &Snapshot, volume: &str) -> String {
    let v = snap.volume(volume);
    let label = v.and_then(|v| v.label.clone());
    let disk = v.and_then(|v| snap.disk_of(v)).map(Disk::name);
    label.or(disk).unwrap_or_else(|| tr!("removable-disk"))
}

/// How the ask balloon names a new volume: its label, else its size and
/// its drive's name ("7.45 GB Kingston DataTraveler").
pub fn arrival_name(snap: &Snapshot, volume: &str) -> String {
    let Some(v) = snap.volume(volume) else {
        return tr!("removable-disk");
    };
    if let Some(l) = &v.label {
        return l.clone();
    }
    let disk = snap
        .disk_of(v)
        .map_or_else(|| tr!("removable-disk"), Disk::name);
    if v.size == 0 {
        return disk;
    }
    tr!(
        "arrival-name",
        size = reprisefs::props::short_size(v.size),
        drive = disk
    )
}

/// Button 0 opens a window once the drive is mounted.
pub struct AskBalloon {
    pub summary: String,
    pub body: String,
    pub buttons: [String; 2],
}

pub fn ask_balloon(name: &str, locked: bool) -> AskBalloon {
    if locked {
        AskBalloon {
            summary: tr!("new-drive", name = name),
            body: tr!("locked-body"),
            buttons: [tr!("unlock-and-open"), tr!("unlock")],
        }
    } else {
        AskBalloon {
            summary: tr!("new-drive", name = name),
            body: tr!("mount-body"),
            buttons: [tr!("mount-and-open"), tr!("mount")],
        }
    }
}

pub fn mounted_balloon(name: &str, at: &Path) -> (String, String) {
    (
        name.to_string(),
        tr!("mounted-body", path = at.display().to_string()),
    )
}

pub fn busy_balloon(disk: &str, volumes: &str) -> (String, String) {
    (
        tr!("eject-failed", disk = disk),
        tr!("busy-body", volumes = volumes),
    )
}

/// The phones and cameras in `next` that `prev` did not list, by URI. With no `prev`, none: the
/// devices plugged in when the session starts get no balloon.
pub fn device_arrivals(prev: Option<&[Device]>, next: &[Device]) -> Vec<Device> {
    let Some(prev) = prev else {
        return Vec::new();
    };
    (next.iter())
        .filter(|d| !prev.iter().any(|p| p.uri == d.uri))
        .cloned()
        .collect()
}

pub fn device_balloon(name: &str) -> (String, String) {
    (tr!("new-device", name = name), tr!("open-device-body"))
}

pub fn open_problem_balloon(disk: &str, problem: &Problem) -> (String, String) {
    let failed = || tr!("open-problem-failed", disk = disk);
    (
        tr!("open-device-failed", disk = disk),
        problem_body(disk, problem, failed),
    )
}

pub fn eject_problem_balloon(disk: &str, problem: &Problem) -> (String, String) {
    let failed = || tr!("eject-problem-failed", disk = disk);
    (
        tr!("eject-failed", disk = disk),
        problem_body(disk, problem, failed),
    )
}

/// Why gio could not reach phone or camera `disk`; `failed` words a refusal.
fn problem_body(disk: &str, problem: &Problem, failed: impl FnOnce() -> String) -> String {
    match problem {
        Problem::NoGio => tr!("device-problem-no-gio"),
        Problem::UnknownHost | Problem::Refused | Problem::NoAnswer => {
            tr!("device-problem-no-answer", disk = disk)
        }
        Problem::Denied | Problem::NoFolder => failed(),
        Problem::Other(detail) => tr!("device-problem-other", disk = disk, detail = detail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn disk(path: &str, removable: bool) -> Disk {
        Disk {
            path: path.into(),
            vendor: "Kingston".into(),
            model: "DataTraveler".into(),
            removable,
            can_power_off: removable,
            ..Disk::default()
        }
    }

    fn fat(path: &str, disk: &str, mounted: bool) -> Volume {
        Volume {
            path: path.into(),
            device: format!("/dev/{path}"),
            disk: Some(disk.into()),
            label: Some("KINGSTON".into()),
            filesystem: true,
            mounts: if mounted {
                vec![PathBuf::from("/run/media/u/KINGSTON")]
            } else {
                Vec::new()
            },
            auto: true,
            ..Volume::default()
        }
    }

    fn snap(disks: Vec<Disk>, volumes: Vec<Volume>) -> Snapshot {
        Snapshot {
            disks,
            volumes,
            filesystems: Vec::new(),
        }
    }

    #[test]
    fn the_first_snapshot_mounts_nothing() {
        let s = snap(vec![disk("d", true)], vec![fat("sdb1", "d", false)]);
        assert!(arrivals(None, &s).is_empty());
    }

    #[test]
    fn a_new_stick_is_mounted_and_an_internal_disk_is_not() {
        let before = snap(vec![], vec![]);
        let after = snap(
            vec![disk("d", true), disk("ssd", false)],
            vec![fat("sdb1", "d", false), fat("sda2", "ssd", false)],
        );
        assert_eq!(
            arrivals(Some(&before), &after),
            [Arrival::Mount("sdb1".into())]
        );
    }

    #[test]
    fn a_volume_the_user_unmounted_stays_unmounted() {
        let before = snap(vec![disk("d", true)], vec![fat("sdb1", "d", true)]);
        let after = snap(vec![disk("d", true)], vec![fat("sdb1", "d", false)]);
        assert!(arrivals(Some(&before), &after).is_empty());
    }

    #[test]
    fn a_drive_that_took_the_path_of_another_arrives_and_a_formatted_one_does_not() {
        let on = |drive: &str, size: u64, v: &Volume| {
            let whole = Volume {
                filesystem: false,
                size,
                ..fat("sdb", drive, false)
            };
            let v = Volume {
                disk: Some(drive.into()),
                ..v.clone()
            };
            snap(vec![disk(drive, true)], vec![whole, v])
        };
        let container = Volume {
            encrypted: true,
            filesystem: false,
            ..fat("sdb1", "d", false)
        };
        for (was, arrival) in [
            (fat("sdb1", "d", true), Arrival::Mount("sdb1".into())),
            (container, Arrival::Unlock("sdb1".into())),
        ] {
            let before = on("d", 8, &was);
            let now = Volume {
                uuid: "B".into(),
                fs_type: "new".into(),
                full_label: "NEW".into(),
                size: 7,
                mounts: Vec::new(),
                ..was
            };
            for (what, drive, size, arrives) in [
                ("formatted", "d", 8, false),
                ("another drive", "e", 8, true),
                ("another of its model, with no serial number", "d", 16, true),
            ] {
                let got = arrivals(Some(&before), &on(drive, size, &now));
                assert_eq!(got.contains(&arrival), arrives, "{what}: {got:?}");
            }
        }
    }

    #[test]
    fn a_file_system_found_after_the_block_mounts_then() {
        let mut bare = fat("sdb1", "d", false);
        bare.filesystem = false;
        let before = snap(vec![disk("d", true)], vec![bare]);
        let after = snap(vec![disk("d", true)], vec![fat("sdb1", "d", false)]);
        assert_eq!(
            arrivals(Some(&before), &after),
            [Arrival::Mount("sdb1".into())]
        );
    }

    #[test]
    fn a_disk_image_explorer_set_up_is_no_arrival() {
        let before = snap(vec![], vec![]);
        let iso = Volume {
            disk: None,
            image: Some(reprisefs::udisks::Image {
                file: "/home/u/debian.iso".into(),
                loop_path: "loop0".into(),
            }),
            ..fat("loop0", "", false)
        };
        let after = snap(vec![], vec![iso]);
        assert!(arrivals(Some(&before), &after).is_empty());
    }

    #[test]
    fn hidden_or_system_volumes_are_left_alone() {
        let before = snap(vec![], vec![]);
        let mut ignored = fat("sdb1", "d", false);
        ignored.ignore = true;
        let mut system = fat("sdb2", "d", false);
        system.system = true;
        let after = snap(vec![disk("d", true)], vec![ignored, system]);
        assert!(arrivals(Some(&before), &after).is_empty());
    }

    #[test]
    fn a_stick_mounts_though_its_auto_hint_is_cleared() {
        let before = snap(vec![], vec![]);
        let stick = |path: &str, fs_type: &str| Volume {
            fs_type: fs_type.into(),
            auto: false,
            ..fat(path, "d", false)
        };
        let after = snap(
            vec![disk("d", true)],
            vec![
                stick("sdb1", "ext4"),
                stick("sdb2", "xfs"),
                stick("sdb3", "vfat"),
            ],
        );
        assert_eq!(
            arrivals(Some(&before), &after),
            [
                Arrival::Mount("sdb1".into()),
                Arrival::Mount("sdb2".into()),
                Arrival::Mount("sdb3".into())
            ]
        );
    }

    #[test]
    fn a_locked_container_asks_once() {
        let luks = Volume {
            path: "sdc".into(),
            disk: Some("v".into()),
            encrypted: true,
            auto: true,
            ..Volume::default()
        };
        let before = snap(vec![], vec![]);
        let locked = snap(vec![disk("v", true)], vec![luks.clone()]);
        assert_eq!(
            arrivals(Some(&before), &locked),
            [Arrival::Unlock("sdc".into())]
        );
        let clear = Volume {
            path: "dm0".into(),
            disk: Some("v".into()),
            backing: Some("sdc".into()),
            filesystem: true,
            auto: true,
            ..Volume::default()
        };
        let unlocked = snap(
            vec![disk("v", true)],
            vec![
                Volume {
                    cleartext: Some("dm0".into()),
                    ..luks
                },
                clear,
            ],
        );
        assert!(
            arrivals(Some(&locked), &unlocked).is_empty(),
            "the container is not asked again, and its cleartext waits for the unlock to return"
        );
    }

    #[test]
    fn each_mode_decides_what_an_arrival_does() {
        let m = Arrival::Mount("sdb1".into());
        let u = Arrival::Unlock("sdc".into());
        assert_eq!(OnInsert::parse("bogus"), OnInsert::Ask);
        assert_eq!(OnInsert::default(), OnInsert::Ask);
        for (name, mode) in [
            ("ask", OnInsert::Ask),
            ("mount", OnInsert::Mount),
            ("open", OnInsert::Open),
            ("nothing", OnInsert::Nothing),
        ] {
            assert_eq!(OnInsert::parse(name), mode);
        }
        for a in [m, u] {
            assert_eq!(act(a.clone(), OnInsert::Ask), Act::Ask(a.clone()));
            assert_eq!(
                act(a.clone(), OnInsert::Mount),
                Act::Go {
                    arrival: a.clone(),
                    open: false
                }
            );
            assert_eq!(
                act(a.clone(), OnInsert::Open),
                Act::Go {
                    arrival: a.clone(),
                    open: true
                }
            );
            assert_eq!(act(a, OnInsert::Nothing), Act::Nothing);
        }
    }

    #[test]
    fn a_device_that_will_not_eject_says_why_with_gios_words_last() {
        assert_eq!(
            eject_problem_balloon("Pixel 9", &Problem::NoAnswer),
            (
                "Problem Ejecting Pixel 9".into(),
                "'Pixel 9' did not answer.".into()
            )
        );
        let other = Problem::Other("Input/output error".into());
        assert_eq!(
            eject_problem_balloon("Pixel 9", &other).1,
            "Something went wrong with 'Pixel 9' (Input/output error)."
        );
    }

    #[test]
    fn a_device_not_listed_before_arrives_and_the_first_list_brings_none() {
        let dev = |name: &str, uri: &str| Device {
            name: name.into(),
            kind: reprisefs::places::Gadget::Phone,
            uri: uri.into(),
            mount: None,
        };
        let pixel = dev("Pixel 9", "mtp://Pixel/");
        let camera = dev("Camera", "gphoto2://Cam/");
        let both = [pixel.clone(), camera.clone()];
        assert!(device_arrivals(None, &both).is_empty());
        assert_eq!(device_arrivals(Some(&[pixel.clone()][..]), &both), [camera]);
        assert!(device_arrivals(Some(&both[..]), &[pixel]).is_empty());
        assert_eq!(
            device_balloon("Pixel 9"),
            (
                "New device: Pixel 9".into(),
                "Click here to open it.".into()
            )
        );
    }

    #[test]
    fn a_device_that_will_not_open_says_so_and_not_eject() {
        assert_eq!(
            open_problem_balloon("Pixel 9", &Problem::NoFolder),
            (
                "Could not open Pixel 9".into(),
                "Reprise could not open 'Pixel 9'.".into()
            )
        );
    }

    #[test]
    fn the_ask_balloon_offers_mount_or_unlock() {
        let b = ask_balloon("KINGSTON", false);
        assert_eq!(b.summary, "New drive: KINGSTON");
        assert_eq!(b.buttons, ["Mount and Open", "Mount"]);
        let b = ask_balloon("VAULT", true);
        assert_eq!(b.summary, "New drive: VAULT");
        assert_eq!(b.buttons, ["Unlock and Open", "Unlock"]);
    }

    #[test]
    fn a_new_drive_is_named_by_label_else_size_and_drive() {
        let mut bare = fat("sdb1", "d", false);
        bare.label = None;
        bare.size = 8_000_000_000;
        let s = snap(
            vec![disk("d", true)],
            vec![fat("sdc1", "d", false), bare.clone()],
        );
        assert_eq!(arrival_name(&s, "sdc1"), "KINGSTON");
        assert_eq!(arrival_name(&s, "sdb1"), "7.46 GB Kingston DataTraveler");
        bare.size = 0;
        let s = snap(vec![disk("d", true)], vec![bare]);
        assert_eq!(arrival_name(&s, "sdb1"), "Kingston DataTraveler");
        assert_eq!(arrival_name(&s, "gone"), "Removable Disk");
    }

    #[test]
    fn the_menu_has_a_row_per_removable_drive_with_something_mounted() {
        let mut second = fat("sdb2", "d", true);
        second.label = None;
        let s = snap(
            vec![disk("d", true), disk("e", true), disk("ssd", false)],
            vec![
                fat("sdb1", "d", true),
                second,
                fat("sdc1", "e", false),
                fat("sda2", "ssd", true),
            ],
        );
        assert_eq!(
            entries(&s, &[], &|_| false),
            [Entry {
                target: Target::Disk("d".into()),
                label: "Safely remove Kingston DataTraveler - KINGSTON, Removable Disk".into(),
                removing: false,
            }]
        );
        assert!(entries(&snap(vec![], vec![]), &[], &|_| false).is_empty());
    }

    #[test]
    fn a_mounted_disk_image_gets_a_row_named_after_its_file() {
        let on = |path: &str, loop_path: &str, label: Option<&str>, mounted: bool| Volume {
            disk: None,
            label: label.map(String::from),
            image: Some(Image {
                file: format!("/home/u/{loop_path}.img").into(),
                loop_path: loop_path.into(),
            }),
            ..fat(path, "", mounted)
        };
        let s = snap(
            vec![disk("d", true)],
            vec![
                on("loop0p1", "loop0", Some("BOOT"), true),
                on("loop0p2", "loop0", None, true),
                on("loop0p3", "loop0", Some("DATA"), true),
                on("loop1", "loop1", None, true),
                on("loop2", "loop2", Some("OFF"), false),
                fat("sdb1", "d", true),
            ],
        );
        let rows: Vec<(Target, String)> = (entries(&s, &[], &|_| false).into_iter())
            .map(|e| (e.target, e.label))
            .collect();
        assert_eq!(
            rows[1..],
            [
                (
                    Target::Image("loop0".into()),
                    "Safely remove loop0.img - BOOT, DATA".into()
                ),
                (
                    Target::Image("loop1".into()),
                    "Safely remove loop1.img".into()
                ),
            ],
            "after the drives, and none for an image with nothing mounted"
        );
        assert_eq!(rows[0].0, Target::Disk("d".into()));
    }

    #[test]
    fn a_mounted_phone_gets_a_row_after_the_drives_and_a_network_share_does_not() {
        let share = |name: &str, backend: &str, path: &str| Share {
            name: name.into(),
            icon: String::new(),
            path: path.into(),
            backend: backend.into(),
            host: "h".into(),
        };
        let shares = [
            share(
                "public on nas",
                "smb-share",
                "/run/user/1000/gvfs/smb-share:server=nas",
            ),
            share("Pixel 7", "mtp", "/run/user/1000/gvfs/mtp:host=h"),
        ];
        let s = snap(vec![disk("d", true)], vec![fat("sdb1", "d", true)]);
        let got = entries(&s, &shares, &|_| false);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[1],
            Entry {
                target: Target::Mount("/run/user/1000/gvfs/mtp:host=h".into()),
                label: "Safely remove Pixel 7".into(),
                removing: false,
            }
        );
    }
}
