//! Drives and volumes as UDisks2 reports them, and the calls that mount, unlock and safely remove
//! them. [`fold`] reads the map `GetManagedObjects` returns without a bus, so it is testable;
//! [`Udisks`] is a blocking client over the system bus for callers without an executor of their
//! own; [`follow`] posts a fresh [`Snapshot`] after each change. Polkit decides every call; the
//! session's agent prompts when it has to. A disk image is set up read-only on a loop device
//! ([`Udisks::mount_image`]) and stands in for a drive.

use crate::names::{Who, said_name};
use crate::places::{self, DriveKind};
use reprisekit::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reprisebus::{appslice, polkit};
use reprisekit::textedit::Limit;
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

pub const NAME: &str = "org.freedesktop.UDisks2";
pub const ROOT: &str = "/org/freedesktop/UDisks2";
pub const BLOCK_IFACE: &str = "org.freedesktop.UDisks2.Block";
pub const FILESYSTEM_IFACE: &str = "org.freedesktop.UDisks2.Filesystem";
pub const ENCRYPTED_IFACE: &str = "org.freedesktop.UDisks2.Encrypted";
pub const DRIVE_IFACE: &str = "org.freedesktop.UDisks2.Drive";
pub const LOOP_IFACE: &str = "org.freedesktop.UDisks2.Loop";
pub const PARTITION_IFACE: &str = "org.freedesktop.UDisks2.Partition";
pub const SWAPSPACE_IFACE: &str = "org.freedesktop.UDisks2.Swapspace";
pub const MANAGER: &str = "/org/freedesktop/UDisks2/Manager";
pub const MANAGER_IFACE: &str = "org.freedesktop.UDisks2.Manager";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// How long a call waits: a mount or an unlock can hold on a polkit
/// prompt the user is still reading. Past it the prompt is withdrawn.
const CALL_TIMEOUT: Duration = Duration::from_secs(300);
/// The connection's own limit, which no call under [`polkit::asking`] may meet first.
const BUS_TIMEOUT: Duration = CALL_TIMEOUT.saturating_add(polkit::LAST_ANSWER.saturating_mul(2));

/// How long a new loop device's file systems take to be probed and announced. The tests' fake
/// UDisks2 announces them with the setup's reply.
const PROBE_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
const PROBE_POLL: Duration = Duration::from_millis(100);

/// The types Explorer mounts as disk images, under their current and their older names.
pub const IMAGE_MIMES: [&str; 5] = [
    "application/vnd.efi.iso",
    "application/x-cd-image",
    "application/x-iso9660-image",
    "application/vnd.efi.img",
    "application/x-raw-disk-image",
];

pub fn is_disk_image(mime: &str) -> bool {
    IMAGE_MIMES.contains(&mime)
}

/// The caption of the question before a disk image is mounted.
pub fn mount_title() -> String {
    tr!("mount-image-title")
}

/// The question's buttons, Mount first and the default.
pub fn mount_buttons() -> [String; 2] {
    [tr!("mount-image-mount"), reprisekit::kit_tr!("cancel")]
}

/// The question's text for the disk image `name`.
pub fn mount_text(name: &str) -> String {
    tr!("mount-image-text", name = name)
}

/// One interface's properties as `GetManagedObjects` returns them.
pub type Props = HashMap<String, OwnedVariant>;
/// Every object UDisks2 has, by path, with its interfaces.
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// A drive: the stick, card reader or disk that holds volumes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Disk {
    pub path: String,
    pub vendor: String,
    pub model: String,
    /// The drive or its media can come out: `Removable`, `MediaRemovable`
    /// or `Ejectable`, or it sits on USB, SDIO or FireWire.
    pub removable: bool,
    pub optical: bool,
    pub can_power_off: bool,
    pub ejectable: bool,
}

impl Disk {
    /// "Vendor Model", or a generic name when the drive reports neither.
    pub fn name(&self) -> String {
        let name = format!("{} {}", self.vendor.trim(), self.model.trim());
        match name.trim() {
            "" if self.optical => DriveKind::Optical.label(),
            "" => tr!("places-drive-usb"),
            n => n.to_string(),
        }
    }
}

/// A block device: a whole disk, a partition, or the cleartext side of
/// an unlocked encrypted volume.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    pub path: String,
    /// `/dev/sdb1`.
    pub device: String,
    /// The name the system mounts it by, where that differs from
    /// `device`: `/dev/mapper/luks-...` for a cleartext volume.
    pub preferred: String,
    /// The drive it lives on. A cleartext volume has none of its own, so
    /// it takes its encrypted backing volume's.
    pub disk: Option<String>,
    pub label: Option<String>,
    /// `IdLabel` whole, without control or format characters; empty when it has none.
    pub full_label: String,
    /// `IdType`: `vfat`, `ext4`, `crypto_LUKS`.
    pub fs_type: String,
    /// `IdUUID`; empty when it has none.
    pub uuid: String,
    pub size: u64,
    /// It carries a file system UDisks2 can mount.
    pub filesystem: bool,
    /// Where it is mounted now; empty when it is not.
    pub mounts: Vec<PathBuf>,
    /// Where `/etc/fstab` mounts it (UDisks2's `Configuration`).
    pub fstab: Vec<PathBuf>,
    /// It is swap space in use.
    pub swap: bool,
    pub encrypted: bool,
    /// For an unlocked container: its cleartext volume.
    pub cleartext: Option<String>,
    /// For a cleartext volume: the container it was unlocked from.
    pub backing: Option<String>,
    /// `HintIgnore`: not to be shown.
    pub ignore: bool,
    /// `HintSystem`: part of the system, not the user's to mount. UDisks2 sets it on every loop
    /// device; it is false on one this user set up and on its partitions.
    pub system: bool,
    /// `HintAuto`: fine to mount on its own when it appears.
    pub auto: bool,
    /// `ReadOnly`, the device takes no writes, as a disk image Mount set up does, or it is mounted
    /// read-only. UDisks2 answers a relabel of such a device as done and leaves the label.
    pub read_only: bool,
    /// The disk image this user set up the volume's loop device on, the volume itself or a
    /// partition of it.
    pub image: Option<Image>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Image {
    pub file: PathBuf,
    /// The loop device's block object.
    pub loop_path: String,
}

impl Image {
    pub fn name(&self) -> String {
        let name = self.file.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }
}

/// Where the system's own file systems are mounted: the root, boot and `/usr`, an image-based
/// system's physical root, and a live system's boot medium and the space its changes persist in.
const SYSTEM_MOUNTS: [&str; 11] = [
    "/",
    "/boot",
    "/efi",
    "/boot/efi",
    "/usr",
    "/sysroot",
    "/cdrom",
    "/run/live/medium",
    "/run/initramfs/live",
    "/run/archiso/bootmnt",
    "/run/archiso/cowspace",
];
/// Under which a live system mounts each persistence volume, one directory per volume.
const PERSISTENCE: &str = "/run/live/persistence";
/// Where the running system keeps its users' and its own changing files.
const SYSTEM_DATA: [&str; 2] = ["/home", "/var"];

impl Volume {
    /// Part of the system: UDisks2's `HintSystem`, or mounted where the system boots from.
    pub fn holds_system(&self) -> bool {
        let system = |m: &PathBuf| {
            SYSTEM_MOUNTS.iter().any(|s| m == Path::new(s))
                || (m.parent()).is_some_and(|p| p == Path::new(PERSISTENCE))
        };
        self.system || self.mounts.iter().any(system)
    }

    /// The running system needs it, so its drive is not safely removed: it holds the system, or
    /// it is mounted or listed in fstab where the system boots from, at `/home` or at `/var`.
    pub fn system_needs(&self) -> bool {
        let needed =
            |m: &PathBuf| (SYSTEM_MOUNTS.iter().chain(&SYSTEM_DATA)).any(|s| m == Path::new(s));
        self.holds_system() || self.mounts.iter().chain(&self.fstab).any(needed)
    }

    /// The same file system as `other`, as far as UDisks2 tells them apart.
    pub fn same_as(&self, other: &Volume) -> bool {
        self.same_but_label(other) && self.full_label == other.full_label
    }

    /// [`Volume::same_as`], a label written since or not.
    pub fn same_but_label(&self, other: &Volume) -> bool {
        self.path == other.path && self.same_plugged_in_again(other)
    }

    /// [`Volume::same_but_label`], as `/dev/sdb1` or since then as `/dev/sdc1`.
    pub fn same_plugged_in_again(&self, other: &Volume) -> bool {
        (self.disk == other.disk && self.uuid == other.uuid)
            && (self.size == other.size && self.fs_type == other.fs_type)
    }

    /// An encrypted container with no cleartext volume.
    pub fn locked(&self) -> bool {
        self.encrypted && self.cleartext.is_none()
    }

    /// Whether `device` is it, as `/proc/mounts` names it: `/dev/sdb1`, `/dev/mapper/luks-...`.
    fn is_device(&self, device: &str) -> bool {
        self.device == device || self.preferred == device
    }

    fn on_loop(&self, loop_path: &str) -> bool {
        self.image.as_ref().is_some_and(|i| i.loop_path == loop_path)
    }

    pub fn name(&self, disk: Option<&Disk>) -> String {
        let image = self.image.as_ref().and_then(|i| i.file.file_name());
        match &self.label {
            Some(l) => l.clone(),
            None if image.is_some() => image.unwrap_or_default().to_string_lossy().into_owned(),
            None if disk.is_some_and(|d| d.optical) => DriveKind::Optical.label(),
            None => DriveKind::Removable.label(),
        }
    }
}

/// The longest label an `fs_type` file system takes, within what UDisks2's label check allows.
/// NTFS and exFAT labels are UTF-16 and count units; NTFS is held to 32 of the 128 it could take.
pub fn label_limit(fs_type: &str) -> Option<Limit> {
    Some(match fs_type {
        "vfat" => Limit::Bytes(11),
        "exfat" => Limit::Utf16(11),
        "ntfs" => Limit::Utf16(32),
        "ext2" | "ext3" | "ext4" => Limit::Bytes(16),
        "xfs" => Limit::Bytes(12),
        "btrfs" => Limit::Bytes(255),
        "nilfs2" => Limit::Bytes(80),
        _ => return None,
    })
}

/// A character the label tool UDisks2 runs for a file system refuses, whatever the length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadLabelChar {
    /// A control character, which no file system's label takes.
    Control,
    /// One of the characters listed, which a FAT or exFAT label cannot hold.
    Listed(&'static str),
    /// A space, which an XFS label cannot hold.
    Space,
}

/// libblockdev's `"*/:<>?\|` and fatlabel's own `.,;+=[]`.
const FAT_REFUSES: &str = "*?.,;:/\\|+=<>[]\"";
const EXFAT_REFUSES: &str = "\"*/:<>?\\|";

/// The first kind of character in `label` that an `fs_type` file system refuses, if any.
pub fn label_refuses(fs_type: &str, label: &str) -> Option<BadLabelChar> {
    if label.chars().any(char::is_control) {
        return Some(BadLabelChar::Control);
    }
    let listed = match fs_type {
        "vfat" => FAT_REFUSES,
        "exfat" => EXFAT_REFUSES,
        "xfs" => return label.contains(' ').then_some(BadLabelChar::Space),
        _ => return None,
    };
    label.contains(|c| listed.contains(c)).then_some(BadLabelChar::Listed(listed))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// By path.
    pub disks: Vec<Disk>,
    /// By device.
    pub volumes: Vec<Volume>,
    /// The file system types UDisks2 has the tools for (the Manager's `SupportedFilesystems`).
    pub filesystems: Vec<String>,
}

impl Snapshot {
    pub fn disk(&self, path: &str) -> Option<&Disk> {
        self.disks.iter().find(|d| d.path == path)
    }

    pub fn volume(&self, path: &str) -> Option<&Volume> {
        self.volumes.iter().find(|v| v.path == path)
    }

    pub fn volume_by_device(&self, device: &str) -> Option<&Volume> {
        self.volumes.iter().find(|v| v.is_device(device))
    }

    /// Whether the device `/proc/mounts` names is a removable volume (a cleartext one included).
    pub fn removable_device(&self, device: &str) -> bool {
        self.volume_by_device(device).is_some_and(|v| self.removable(v))
    }

    pub fn disk_of(&self, v: &Volume) -> Option<&Disk> {
        v.disk.as_deref().and_then(|p| self.disk(p))
    }

    /// Whether `v` is the user's to mount and remove: shown, and on a disk image the user set up
    /// or not the system's on a removable drive.
    pub fn removable(&self, v: &Volume) -> bool {
        !v.ignore
            && (v.image.is_some() || (!v.system && self.disk_of(v).is_some_and(|d| d.removable)))
    }

    /// Whether `v`'s label can be set: a file system UDisks2 has the tools for. F2FS takes its
    /// label only when it is made.
    pub fn can_label(&self, v: &Volume) -> bool {
        v.filesystem
            && !matches!(v.fs_type.as_str(), "f2fs" | "swap")
            && self.filesystems.contains(&v.fs_type)
    }

    /// The loop device this user set up on `file`. UDisks2 goes on naming a file that was replaced:
    /// `holds` tells which one a device (`/dev/loop0`) has now, None when it cannot.
    pub fn image_of(&self, file: &Path, holds: impl Fn(&str) -> Option<PathBuf>) -> Option<&str> {
        self.volumes
            .iter()
            .filter_map(|v| v.image.as_ref())
            .filter(|i| i.file == file)
            .find(|i| {
                let now = self.volume(&i.loop_path).and_then(|v| holds(&v.device));
                now.is_none_or(|now| now == file)
            })
            .map(|i| i.loop_path.as_str())
    }

    /// The file systems on loop device `loop_path`, its own, or else each partition's, those
    /// unlocked from one of them, and the containers still locked.
    pub fn image_volumes(&self, loop_path: &str) -> Vec<&Volume> {
        (self.volumes.iter())
            .filter(|v| v.on_loop(loop_path) && (v.filesystem || v.locked()) && !v.ignore)
            .collect()
    }

    /// A drive for every mounted disk image volume, which `/proc/mounts` alone leaves out with
    /// every other loop device. It lists one unlocked from an image itself.
    pub fn image_drives(&self) -> Vec<crate::places::Drive> {
        self.volumes
            .iter()
            .filter(|v| v.image.is_some() && v.backing.is_none() && !v.ignore)
            .filter_map(|v| {
                Some(crate::places::Drive {
                    mount: v.mounts.first()?.clone(),
                    device: v.device.clone(),
                    fs: v.fs_type.clone(),
                    label: Some(v.name(None)),
                    removable: true,
                    optical: matches!(v.fs_type.as_str(), "iso9660" | "udf"),
                    space: crate::places::Space { total: v.size, ..Default::default() },
                    twin: false,
                })
            })
            .collect()
    }

    /// Removable volumes with a file system that is not mounted, and
    /// removable containers still locked.
    pub fn unmounted(&self) -> Vec<&Volume> {
        self.volumes
            .iter()
            .filter(|v| (v.filesystem || v.locked()) && v.mounts.is_empty() && self.removable(v))
            .collect()
    }

    /// Every volume on drive `disk`, cleartext ones included.
    pub fn volumes_on(&self, disk: &str) -> Vec<&Volume> {
        self.volumes.iter().filter(|v| v.disk.as_deref() == Some(disk)).collect()
    }
}

fn flag(p: &Props, key: &str) -> bool {
    p.get(key).and_then(|v| bool::try_from(v.clone()).ok()).unwrap_or(false)
}

fn text(p: &Props, key: &str) -> String {
    p.get(key).and_then(|v| String::try_from(v.clone()).ok()).unwrap_or_default()
}

/// An object path property, None for `/` (UDisks2's "none").
fn object(p: &Props, key: &str) -> Option<String> {
    p.get(key)
        .and_then(|v| OwnedObjectPath::try_from(v.clone()).ok())
        .map(|o| o.as_str().to_string())
        .filter(|o| o != "/")
}

/// A NUL-terminated byte string (`ay`) as a path.
fn bytes_path(b: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    PathBuf::from(std::ffi::OsString::from_vec(b[..end].to_vec()))
}

/// A device node property (`ay`) as text; the kernel names them in ASCII.
fn dev_name(p: &Props, key: &str) -> String {
    p.get(key)
        .and_then(|v| Vec::<u8>::try_from(v.clone()).ok())
        .map(|b| bytes_path(b).to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `text`, which a drive, phone or camera names itself by, as one line of at most 40 characters: as
/// many as an ATA or NVMe model has.
pub(crate) fn own_name(text: &str) -> String {
    crate::names::shown_line(text, 40)
}

fn disk_of(path: &str, p: &Props) -> Disk {
    let bus = text(p, "ConnectionBus");
    Disk {
        path: path.to_string(),
        vendor: own_name(&text(p, "Vendor")),
        model: own_name(&text(p, "Model")),
        removable: flag(p, "Removable")
            || flag(p, "MediaRemovable")
            || flag(p, "Ejectable")
            || matches!(bus.as_str(), "usb" | "sdio" | "ieee1394"),
        optical: flag(p, "Optical"),
        can_power_off: flag(p, "CanPowerOff"),
        ejectable: flag(p, "Ejectable"),
    }
}

/// The most of a drive's label shown, in characters.
const LABEL_MAX: usize = 32;

/// The mount points of a block's fstab entries: its `Configuration` is `a(sa{sv})`, an
/// `("fstab", {"dir": ay, ..})` per entry.
fn fstab_dirs(block: &Props) -> Vec<PathBuf> {
    type Entries = Vec<(String, HashMap<String, OwnedVariant>)>;
    let entries = block
        .get("Configuration")
        .and_then(|v| Entries::try_from(v.clone()).ok())
        .unwrap_or_default();
    (entries.into_iter())
        .filter(|(kind, _)| kind == "fstab")
        .filter_map(|(_, e)| Vec::<u8>::try_from(e.get("dir")?.clone()).ok())
        .map(bytes_path)
        .collect()
}

fn volume_of(path: &str, ifaces: &HashMap<String, Props>, block: &Props) -> Volume {
    let fs = ifaces.get(FILESYSTEM_IFACE);
    let crypt = ifaces.get(ENCRYPTED_IFACE);
    let full_label = crate::names::shown_line(&text(block, "IdLabel"), usize::MAX);
    let shown = |key| Some(crate::names::shown_line(&text(block, key), LABEL_MAX));
    let label = shown("IdLabel")
        .filter(|l| !l.is_empty())
        .or_else(|| shown("HintName").filter(|l| !l.is_empty()));
    Volume {
        path: path.to_string(),
        device: dev_name(block, "Device"),
        preferred: dev_name(block, "PreferredDevice"),
        disk: object(block, "Drive"),
        label,
        full_label,
        fs_type: text(block, "IdType"),
        uuid: text(block, "IdUUID"),
        size: block.get("Size").and_then(|v| u64::try_from(v.clone()).ok()).unwrap_or(0),
        filesystem: fs.is_some(),
        mounts: fs
            .and_then(|f| f.get("MountPoints"))
            .and_then(|v| Vec::<Vec<u8>>::try_from(v.clone()).ok())
            .map(|ms| ms.into_iter().map(bytes_path).collect())
            .unwrap_or_default(),
        fstab: fstab_dirs(block),
        swap: ifaces.get(SWAPSPACE_IFACE).is_some_and(|s| flag(s, "Active")),
        encrypted: crypt.is_some(),
        cleartext: crypt.and_then(|c| object(c, "CleartextDevice")),
        backing: object(block, "CryptoBackingDevice"),
        ignore: flag(block, "HintIgnore"),
        system: flag(block, "HintSystem"),
        auto: flag(block, "HintAuto"),
        read_only: flag(block, "ReadOnly"),
        image: None,
    }
}

/// The image file behind a loop device this user set up. UDisks2 reports `SetupByUID` 0 for
/// root and for one not set up through it (losetup, fstab, snaps), so root owns none.
fn own_loop(lp: &Props, uid: u32) -> Option<PathBuf> {
    let by = lp.get("SetupByUID").and_then(|v| u32::try_from(v.clone()).ok());
    let file = dev_name(lp, "BackingFile");
    (uid != 0 && by == Some(uid) && !file.is_empty()).then(|| PathBuf::from(file))
}

/// What is on a loop device that this user set up carries its [`Image`] and is not the system's.
/// The partitions of one that is a file system itself (a hybrid ISO) are ignored.
pub fn fold(objects: &Objects) -> Snapshot {
    fold_for(objects, rustix::process::getuid().as_raw())
}

fn fold_for(objects: &Objects, uid: u32) -> Snapshot {
    let mut disks: Vec<Disk> = objects
        .iter()
        .filter_map(|(p, ifaces)| ifaces.get(DRIVE_IFACE).map(|d| disk_of(p.as_str(), d)))
        .collect();
    disks.sort_by(|a, b| a.path.cmp(&b.path));
    let mut volumes: Vec<Volume> = objects
        .iter()
        .filter_map(|(p, ifaces)| ifaces.get(BLOCK_IFACE).map(|b| volume_of(p.as_str(), ifaces, b)))
        .collect();
    let images: HashMap<String, (PathBuf, bool)> = objects
        .iter()
        .filter_map(|(p, ifaces)| {
            let file = own_loop(ifaces.get(LOOP_IFACE)?, uid)?;
            Some((p.to_string(), (file, ifaces.contains_key(FILESYSTEM_IFACE))))
        })
        .collect();
    let tables: HashMap<String, String> = objects
        .iter()
        .filter_map(|(p, ifaces)| {
            Some((p.to_string(), object(ifaces.get(PARTITION_IFACE)?, "Table")?))
        })
        .collect();
    for v in &mut volumes {
        let table = tables.get(&v.path).cloned();
        let whole = table.as_deref().unwrap_or(&v.path);
        if let Some((file, whole_fs)) = images.get(whole) {
            v.image = Some(Image { file: file.clone(), loop_path: whole.to_string() });
            v.system = false;
            v.ignore |= table.is_some() && *whole_fs;
        }
    }
    let containers: HashMap<String, Volume> =
        volumes.iter().filter(|v| v.encrypted).map(|v| (v.path.clone(), v.clone())).collect();
    for v in &mut volumes {
        // UDisks2 gives a cleartext volume no drive, so it would read as the system's.
        if let Some(c) = v.backing.as_ref().and_then(|b| containers.get(b)) {
            v.disk = v.disk.take().or_else(|| c.disk.clone());
            v.image = c.image.clone();
            v.ignore = c.ignore;
            v.system = c.system;
            v.auto = c.auto;
        }
    }
    volumes.sort_by(|a, b| a.device.cmp(&b.device));
    let filesystems = objects
        .iter()
        .find(|(p, _)| p.as_str() == MANAGER)
        .and_then(|(_, ifaces)| ifaces.get(MANAGER_IFACE)?.get("SupportedFilesystems"))
        .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
        .unwrap_or_default();
    Snapshot { disks, volumes, filesystems }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// Something still has a file open on the volume.
    Busy,
    /// Polkit said no.
    NotAuthorized,
    /// The user dismissed the prompt.
    Cancelled,
    /// The volume asked about is gone, or another is in its place.
    Changed,
    /// The call's password prompt was open too long and was withdrawn: it changed nothing.
    TimedOut,
    /// The call ended with no answer; the change may have been made.
    GaveUp,
    /// UDisks2 is not on the bus and the bus cannot start it.
    NoService,
    /// Another program mounted the volume first.
    AlreadyMounted,
    /// Nothing on the disk image can be mounted.
    NoFileSystem,
    /// The disk image is encrypted, and was given no passphrase or one that did not unlock it.
    Locked,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// The volumes a removal had unmounted before it stopped, by [`Volume::name`].
    pub came_off: Vec<String>,
    /// The volume a removal stopped at, by [`Volume::name`].
    pub stuck: Option<String>,
    /// The user's programs on a volume in use, by name; empty when others hold it.
    pub programs: Vec<String>,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub fn classify(name: &str, message: &str) -> Error {
    let kind = match name.strip_prefix("org.freedesktop.UDisks2.Error.") {
        Some("DeviceBusy") => ErrorKind::Busy,
        Some("AlreadyMounted") => ErrorKind::AlreadyMounted,
        Some("Cancelled" | "NotAuthorizedDismissed") => ErrorKind::Cancelled,
        Some(n) if n.starts_with("NotAuthorized") => ErrorKind::NotAuthorized,
        _ => ErrorKind::Other,
    };
    Error { message: message.trim().to_string(), ..bare(kind) }
}

impl From<zbus::Error> for Error {
    fn from(e: zbus::Error) -> Error {
        let late = |kind, message| Error { message, ..bare(kind) };
        if polkit::unanswered(&e) {
            return late(ErrorKind::TimedOut, reprisekit::kit_tr!("polkit-timed-out"));
        }
        // UDisks2 quitting under the call says as little of the change as a timeout.
        if reprisebus::error::timed_out(&e) {
            return late(ErrorKind::GaveUp, tr!("no-answer"));
        }
        if reprisebus::error::not_installed(&e) {
            return Error { message: tr!("udisks-missing"), ..bare(ErrorKind::NoService) };
        }
        if reprisebus::error::no_service(&e) {
            return Error::no_service();
        }
        match reprisebus::error::name(&e) {
            Some(name) => classify(&name, reprisebus::error::message(&e).unwrap_or("")),
            None => Error { message: e.to_string(), ..bare(ErrorKind::Other) },
        }
    }
}

impl Error {
    pub fn no_service() -> Error {
        Error { message: reprisekit::kit_tr!("polkit-no-service"), ..bare(ErrorKind::NoService) }
    }

    /// This error of a call whose prompt was open too long in the call's own words: `nothing` for
    /// one that changed nothing, `unsure` for one that may have.
    fn late(self, nothing: String, unsure: String) -> Error {
        match self.kind {
            ErrorKind::TimedOut => Error { message: nothing, ..self },
            ErrorKind::GaveUp => Error { message: unsure, ..self },
            _ => self,
        }
    }
}

fn io_error(e: std::io::Error) -> Error {
    Error { message: reprisekit::ioerr::why(&e), ..bare(ErrorKind::Other) }
}

fn bare(kind: ErrorKind) -> Error {
    Error { kind, message: String::new(), came_off: Vec::new(), stuck: None, programs: Vec::new() }
}

/// What Unlock Drive says of a drive still locked as its administrator prompt was open too long,
/// and of one that no answer came about.
pub fn unlock_late() -> [String; 2] {
    [tr!("unlock-late"), tr!("unlock-unsure")]
}

type Options = HashMap<&'static str, Variant<'static>>;

/// The empty `a{sv}` every call takes: UDisks2 picks the mount point and options itself.
fn no_options() -> Options {
    HashMap::new()
}

/// A mount point appears a moment after the signal that announced the
/// device; a burst of signals costs one read after this pause.
const SETTLE: Duration = Duration::from_millis(150);

/// `post` gets a whole [`Snapshot`] at once and after every burst of changes, nothing for a read
/// that failed, which is tried again, and one empty snapshot without a system bus.
pub fn follow(post: impl FnMut(Snapshot) + Send + 'static) {
    reprisebus::thread::start("udisks", move || zbus::block_on(run(post)));
}

async fn run(mut post: impl FnMut(Snapshot)) {
    let bus = zbus::connection::Builder::system().method_timeout(reprisebus::METHOD_TIMEOUT);
    match reprisebus::connect(bus) {
        Ok(conn) => run_on(&conn, post).await,
        Err(e) => {
            log::info!("no system bus ({e}); no drives to follow");
            post(Snapshot::default());
        }
    }
}

async fn run_on(conn: &zbus::Connection, mut post: impl FnMut(Snapshot)) {
    // Subscribed before the first read, so no change slips between.
    let rules = ["InterfacesAdded", "InterfacesRemoved", "PropertiesChanged"];
    let rules = rules.map(|member| reprisebus::On::signal("", "", member));
    let mut signals = reprisebus::signals(conn, NAME, &rules).await;
    let mut reading = reprisebus::Reading::default();
    let mut listed = false;
    while let Some((read, again)) =
        reprisebus::while_reading(&mut signals, read(conn), |_| true).await
    {
        let failed = match read {
            Ok(snapshot) => {
                post(snapshot);
                listed = true;
                false
            }
            Err(e) => {
                log::info!("no UDisks2 objects ({e})");
                // One that is not installed is not asked again: one that comes takes its name,
                // which is a signal. One that listed before may only have failed to start.
                listed || !reprisebus::error::no_service(&e)
            }
        };
        if !again && !reading.due(&mut signals, failed).await {
            break;
        }
        reprisebus::draining(&mut signals, async_io::Timer::after(SETTLE), |_| {}).await;
    }
    log::warn!("the UDisks2 signal streams all ended");
}

async fn read(conn: &zbus::Connection) -> zbus::Result<Snapshot> {
    let reply =
        conn.call_method(Some(NAME), ROOT, Some(OBJECT_MANAGER), "GetManagedObjects", &()).await?;
    let mut snap = fold(&reply.body().deserialize::<Objects>()?);
    for v in &mut snap.volumes {
        v.read_only |= v.mounts.iter().any(|at| crate::props::Mount::by_statfs(at).read_only);
    }
    Ok(snap)
}

#[derive(Clone)]
pub struct Udisks {
    conn: zbus::Connection,
    /// Where sysfs is: `/sys`, or a test's stand-in.
    sys: PathBuf,
    /// Where the user's programs run, or a test's stand-in.
    slice: PathBuf,
    /// How long a call waits, the count it is in, and what takes its prompt back then.
    limit: Duration,
    flight: &'static polkit::InFlight,
    withdraw: fn() -> Option<u32>,
}

impl Udisks {
    /// Connect to the system bus. None without one.
    pub fn system() -> Option<Udisks> {
        let conn =
            reprisebus::connect(zbus::connection::Builder::system().method_timeout(BUS_TIMEOUT));
        match conn {
            Ok(conn) => Some(Udisks::on(conn)),
            Err(e) => {
                log::info!("no system bus ({e}); no drives from UDisks2");
                None
            }
        }
    }

    pub fn on(conn: zbus::Connection) -> Udisks {
        Udisks {
            conn,
            sys: PathBuf::from("/sys"),
            slice: appslice::own_slice(),
            limit: CALL_TIMEOUT,
            flight: &polkit::IN_FLIGHT,
            withdraw: polkit::withdraw,
        }
    }

    /// The system bus connection, for a caller's own calls beside these.
    pub fn connection(&self) -> &zbus::Connection {
        &self.conn
    }

    pub fn snapshot(&self) -> Result<Snapshot, Error> {
        Ok(reprisebus::wait(read(&self.conn))?)
    }

    fn call<B>(
        &self,
        path: &str,
        iface: &str,
        method: &str,
        body: &B,
    ) -> Result<zbus::Message, Error>
    where
        B: serde::ser::Serialize + zbus::DynamicType,
    {
        let path = ObjectPath::try_from(path)?;
        let call = (self.conn).call_method(Some(NAME), &path, Some(iface), method, body);
        Ok(reprisebus::wait(polkit::asking_by(self.limit, self.flight, self.withdraw, call))?)
    }

    /// Mount the file system on `volume`; where it went.
    pub fn mount(&self, volume: &str) -> Result<PathBuf, Error> {
        self.mount_with(volume, no_options())
    }

    /// [`Udisks::mount`] read-only.
    pub fn mount_read_only(&self, volume: &str) -> Result<PathBuf, Error> {
        self.mount_with(volume, HashMap::from([("options", Variant::from("ro"))]))
    }

    fn mount_with(&self, volume: &str, options: Options) -> Result<PathBuf, Error> {
        match self.call(volume, FILESYSTEM_IFACE, "Mount", &(options,)) {
            Ok(reply) => Ok(PathBuf::from(reply.body().deserialize::<String>()?)),
            Err(e) if e.kind == ErrorKind::AlreadyMounted => {
                let now = self.snapshot()?;
                now.volume(volume).and_then(|v| v.mounts.first().cloned()).ok_or(e)
            }
            Err(e) => Err(e),
        }
    }

    pub fn unmount(&self, volume: &str) -> Result<(), Error> {
        self.call(volume, FILESYSTEM_IFACE, "Unmount", &(no_options(),)).map(|_| ())
    }

    /// [`Udisks::unmount`], and on a volume in use the programs that use it.
    fn take_down(&self, v: &Volume) -> Result<(), Error> {
        // Once it is off, no flush tells that all of a killed program's job is on the drive.
        v.mounts.iter().for_each(|at| _ = crate::ops::cut_off_on(at));
        self.unmount(&v.path).map_err(|e| match e.kind {
            ErrorKind::Busy => Error { programs: programs_on(&self.slice, &v.mounts), ..e },
            _ => e,
        })
    }

    /// Unlock the encrypted `volume`; its cleartext volume.
    pub fn unlock(&self, volume: &str, passphrase: &str) -> Result<String, Error> {
        let body = (passphrase, no_options());
        let reply = (self.call(volume, ENCRYPTED_IFACE, "Unlock", &body)).map_err(|e| {
            let [locked, unsure] = unlock_late();
            e.late(locked, unsure)
        })?;
        let o: OwnedObjectPath = reply.body().deserialize()?;
        Ok(o.as_str().to_string())
    }

    /// Set the label of the file system on `picked`, if it is still there as UDisks2 is asked. One
    /// that takes its place while the password prompt is up gets the label.
    pub fn set_label(&self, picked: &Volume, label: &str) -> Result<(), Error> {
        self.still(picked)?;
        let body = (label, no_options());
        self.call(&picked.path, FILESYSTEM_IFACE, "SetLabel", &body).map(|_| ())
    }

    /// Whether a fresh snapshot still shows `picked`, whatever its label is
    /// ([`ErrorKind::Changed`] when it does not).
    fn still(&self, picked: &Volume) -> Result<(), Error> {
        let snap = self.snapshot()?;
        match (snap.volume(&picked.path)).is_some_and(|v| v.same_but_label(picked)) {
            true => Ok(()),
            false => Err(bare(ErrorKind::Changed)),
        }
    }

    pub fn lock(&self, volume: &str) -> Result<(), Error> {
        self.call(volume, ENCRYPTED_IFACE, "Lock", &(no_options(),)).map(|_| ())
    }

    /// Mount what disk image `file` holds read-only, `passphrase` unlocking the first container
    /// when all is encrypted; where the first went. A failure leaves no loop device on it.
    pub fn mount_image(&self, file: &Path, passphrase: Option<&str>) -> Result<PathBuf, Error> {
        let file = std::fs::canonicalize(file).map_err(io_error)?;
        let holds =
            |device: &str| crate::places::loop_file(&self.sys, device.strip_prefix("/dev/")?);
        let loop_path = match self.snapshot()?.image_of(&file, holds) {
            Some(l) => l.to_string(),
            None => self.loop_setup(&file)?,
        };
        let mounted = self.mount_loop(&file, &loop_path, passphrase);
        if mounted.is_err()
            && let Err(e) = self.snapshot().and_then(|now| self.eject_image(&now, &loop_path))
        {
            log::info!("{loop_path} stayed set up: {e}");
        }
        mounted
    }

    fn mount_loop(
        &self,
        file: &Path,
        loop_path: &str,
        passphrase: Option<&str>,
    ) -> Result<PathBuf, Error> {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let mut volumes = self.probed(loop_path)?;
        if let Some(container) = volumes.first().filter(|_| volumes.iter().all(Volume::locked)) {
            let message = tr!("mount-image-locked", name = &*name);
            let passphrase = passphrase.ok_or(Error { message, ..bare(ErrorKind::Locked) })?;
            self.unlock(&container.path, passphrase).map_err(|e| match e.kind {
                ErrorKind::Cancelled => e,
                _ => Error { kind: ErrorKind::Locked, ..e },
            })?;
            volumes = self.probed(loop_path)?;
        }
        let mut first = Err(Error {
            message: tr!("mount-image-empty", name = name),
            ..bare(ErrorKind::NoFileSystem)
        });
        for v in volumes.iter().filter(|v| v.filesystem) {
            let at = match v.mounts.first() {
                Some(m) => Ok(m.clone()),
                None => self.mount_read_only(&v.path),
            };
            if let Err(e) = &at {
                log::info!("mounting {} of {}: {e}", v.device, file.display());
            }
            if first.is_err() {
                first = at;
            }
        }
        first
    }

    fn loop_setup(&self, file: &Path) -> Result<String, Error> {
        let f = std::fs::File::open(file).map_err(io_error)?;
        let options = HashMap::from([("read-only", Variant::from(true))]);
        let reply =
            self.call(MANAGER, MANAGER_IFACE, "LoopSetup", &(zbus::Fd::from(&f), options))?;
        let o: OwnedObjectPath = reply.body().deserialize()?;
        Ok(o.as_str().to_string())
    }

    /// The [`Snapshot::image_volumes`] of a loop device once probed: UDisks2 announces them a
    /// moment after the setup or an unlock returns.
    fn probed(&self, loop_path: &str) -> Result<Vec<Volume>, Error> {
        let end = std::time::Instant::now() + PROBE_WAIT;
        loop {
            let listed = |s: Snapshot| !s.image_volumes(loop_path).is_empty();
            let found = self.snapshot().is_ok_and(listed);
            if found || std::time::Instant::now() >= end {
                if found {
                    std::thread::sleep(SETTLE);
                }
                let snap = self.snapshot()?;
                return Ok((snap.image_volumes(loop_path).into_iter()).cloned().collect());
            }
            std::thread::sleep(PROBE_POLL);
        }
    }

    fn delete_loop(&self, loop_path: &str) -> Result<(), Error> {
        self.call(loop_path, LOOP_IFACE, "Delete", &(no_options(),)).map(|_| ())
    }

    /// Unmount every file system on loop device `loop_path`, partitions first, lock its containers
    /// and remove it. A refusal names the volume it stopped at and those that had come off.
    pub fn eject_image(&self, snap: &Snapshot, loop_path: &str) -> Result<(), Error> {
        let mut on: Vec<&Volume> = (snap.volumes.iter())
            .filter(|v| v.on_loop(loop_path) && !v.mounts.is_empty())
            .collect();
        on.sort_by_key(|v| v.path == loop_path);
        // The image is only read, so a call without an answer leaves no data to wait for.
        let unsure = |e: Error, message: String| match e.kind {
            ErrorKind::GaveUp => Error { kind: ErrorKind::Other, message, ..e },
            _ => e,
        };
        let mut came_off = Vec::new();
        for v in on {
            let name = v.name(None);
            self.take_down(v).map_err(|e| {
                let text = tr!("eject-image-unsure", volume = name.as_str());
                stopped(unsure(e, text), name.clone(), &came_off)
            })?;
            came_off.push(name);
        }
        (snap.volumes.iter().filter(|v| v.on_loop(loop_path) && v.cleartext.is_some()))
            .try_for_each(|v| self.lock(&v.path))
            .and_then(|()| self.delete_loop(loop_path))
            .map_err(|e| unsure(e, tr!("no-answer")))
    }

    /// Make drive `disk` safe to pull out. What is seen to stand in the way is refused before any
    /// call; with the volumes off, UDisks2 still refuses to stop a drive that something else holds.
    pub fn safely_remove(&self, snap: &Snapshot, disk: &str) -> Result<(), Error> {
        let refused = |message: &str| Error { message: message.into(), ..bare(ErrorKind::Other) };
        let Some(d) = snap.disk(disk).filter(|d| d.removable) else {
            return Err(refused(&tr!("eject-not-removable")));
        };
        let on = snap.volumes_on(disk);
        if on.iter().any(|v| v.system_needs()) {
            return Err(refused(&tr!("eject-holds-system")));
        }
        let name = |v: &Volume| Path::new(&v.device).file_name().map(|n| n.to_owned());
        let own: Vec<_> = on.iter().filter_map(|v| name(v)).collect();
        let held = on.iter().any(|v| {
            v.swap
                || (name(v))
                    .is_some_and(|n| holders(&self.sys, &n).iter().any(|h| !own.contains(h)))
        });
        if held {
            return Err(refused(&tr!("eject-held")));
        }
        let programs = keeping(&self.slice, &on);
        if !programs.is_empty() {
            return Err(Error { programs, ..bare(ErrorKind::Busy) });
        }
        let its_own = on.iter().filter(|v| v.backing.is_none());
        let blocks: Vec<_> = its_own.filter_map(|v| name(v)).collect();
        match cut_short(&self.sys, &blocks, || self.take_off(d, &on)) {
            (_, true) => Err(refused(&tr!("eject-cut-short"))),
            (removed, false) => removed.map(|_| ()),
        }
    }

    /// False when the volumes came off and the drive can neither eject nor power off.
    fn take_off(&self, d: &Disk, on: &[&Volume]) -> Result<bool, Error> {
        let (clear, plain): (Vec<&&Volume>, Vec<&&Volume>) =
            on.iter().partition(|v| v.backing.is_some());
        let mut came_off = Vec::new();
        for v in clear.iter().chain(plain.iter()) {
            if !v.mounts.is_empty() {
                (self.take_down(v)).map_err(|e| stopped(e, v.name(Some(d)), &came_off))?;
                came_off.push(v.name(Some(d)));
            }
        }
        for v in on {
            if v.cleartext.is_some() {
                (self.lock(&v.path)).map_err(|e| stopped(e, v.name(Some(d)), &came_off))?;
            }
        }
        // A USB optical drive can power off too; Eject is what brings its disc out.
        let method = if d.ejectable && (d.optical || !d.can_power_off) {
            "Eject"
        } else if d.can_power_off {
            "PowerOff"
        } else {
            return Ok(false);
        };
        let off = self.call(&d.path, DRIVE_IFACE, method, &(no_options(),));
        off.map(|_| true).map_err(|e| {
            log::info!("{} stayed in after its volumes came off: {e}", d.path);
            match e.kind {
                ErrorKind::Other => {
                    Error { message: tr!("eject-not-stopped"), ..bare(ErrorKind::Other) }
                }
                ErrorKind::TimedOut => {
                    Error { message: tr!("eject-not-stopped-late"), ..bare(ErrorKind::Other) }
                }
                ErrorKind::GaveUp => {
                    Error { message: tr!("eject-not-stopped-unsure"), ..bare(ErrorKind::GaveUp) }
                }
                _ => e,
            }
        })
    }
}

/// The kernel names of the devices stacked on block device `name` (`sdb1`): an LVM volume, a
/// RAID array or a container's cleartext.
fn holders(sys: &Path, name: &std::ffi::OsStr) -> Vec<std::ffi::OsString> {
    let dir = sys.join("class/block").join(name).join("holders");
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.file_name()).collect()
}

/// The names of the programs under `slice` that run from `mounts`, work in them or have a file open
/// there. It reads `/proc`'s links and follows none, as the drive may not answer.
fn programs_on(slice: &Path, mounts: &[PathBuf]) -> Vec<String> {
    let on = |link: PathBuf| {
        std::fs::read_link(link).is_ok_and(|at| mounts.iter().any(|m| at.starts_with(m)))
    };
    programs(slice, |pid| {
        let dir = PathBuf::from(format!("/proc/{pid}"));
        let open = std::fs::read_dir(dir.join("fd")).into_iter().flatten().flatten();
        on(dir.join("exe")) || on(dir.join("cwd")) || open.map(|e| e.path()).any(on)
    })
}

/// The names of the programs under `slice` whose sandbox has one of `volumes` mounted for itself.
/// One mounted there on the same file system as here is ours, and goes with our unmount.
fn keeping(slice: &Path, volumes: &[&Volume]) -> Vec<String> {
    let mounted_on = |process: &str| -> Vec<u64> {
        let table = std::fs::read(format!("/proc/{process}/mountinfo")).unwrap_or_default();
        (places::mountinfo(&table))
            .filter(|m| m.source().to_str().is_some_and(|s| volumes.iter().any(|v| v.is_device(s))))
            .filter_map(|m| Some(places::mount_by_id(&table, m.parent)?.dev))
            .collect()
    };
    let here = mounted_on("self");
    programs(slice, |pid| mounted_on(&pid.to_string()).iter().any(|dev| !here.contains(dev)))
}

/// The names of the programs under `slice` with a process that `holds`.
fn programs(slice: &Path, holds: impl Fn(i32) -> bool) -> Vec<String> {
    let apps = appslice::running(slice, |unit, app| {
        appslice::pids(slice, unit)?.into_iter().any(&holds).then(|| app.to_string())
    });
    if apps.is_empty() {
        return Vec::new();
    }
    let entries = crate::apps::scan(&crate::apps::default_dirs());
    let name = |app: &String| said_name(&crate::apps::app_name(&entries, app));
    let mut names: Vec<String> = apps.iter().map(name).collect();
    names.sort();
    names.dedup();
    names
}

const LOOK_EVERY: Duration = Duration::from_millis(100);
/// How soon after its last writes a drive has to be gone for them to have been cut short: a few
/// looks, and less than anyone takes to pull a drive once they are through.
const CUT_WITHIN: Duration = Duration::from_millis(500);

/// What `remove` gave, and whether the drive of `blocks` (kernel names under `sys`) was pulled out
/// under its writes. `remove` gives true when it stopped the drive, which then goes by itself.
fn cut_short(
    sys: &Path,
    blocks: &[std::ffi::OsString],
    remove: impl FnOnce() -> Result<bool, Error>,
) -> (Result<bool, Error>, bool) {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Instant;
    let (stopped, wait) = channel::<()>();
    std::thread::scope(|s| {
        let look = move || {
            let mut wrote: Option<Instant> = None;
            let mut end: Option<Instant> = None;
            loop {
                match writing(sys, blocks) {
                    Some(true) => wrote = Some(Instant::now()),
                    Some(false) => {}
                    None => return wrote.is_some_and(|at| at.elapsed() <= CUT_WITHIN),
                }
                match wait.recv_timeout(LOOK_EVERY) {
                    Ok(()) => return false,
                    Err(RecvTimeoutError::Timeout) => {}
                    // The removal failed, perhaps as the drive is on its way out.
                    Err(RecvTimeoutError::Disconnected) => {
                        let now = Instant::now();
                        if now >= *end.get_or_insert(now + CUT_WITHIN) || wrote.is_none() {
                            return false;
                        }
                        std::thread::sleep(LOOK_EVERY);
                    }
                }
            }
        };
        let looks = std::thread::Builder::new().name("removal-writes".into()).spawn_scoped(s, look);
        let removed = remove();
        let by_itself = matches!(removed, Ok(true));
        if by_itself {
            let _ = stopped.send(());
        }
        drop(stopped);
        let cut = match looks {
            Ok(looks) => looks.join().unwrap_or(false),
            Err(e) => {
                log::warn!("no thread to look at a removal's writes: {e}");
                false
            }
        };
        (removed, cut && !by_itself)
    })
}

/// Whether writes are under way (`inflight` counts reads, then writes); None once no block is there.
fn writing(sys: &Path, blocks: &[std::ffi::OsString]) -> Option<bool> {
    let counts = blocks.iter().filter_map(|name| {
        let count = sys.join("class/block").join(name).join("inflight");
        let count = std::fs::read_to_string(count).ok()?;
        let writes = count.split_ascii_whitespace().nth(1);
        Some(writes.is_some_and(|n| n.parse::<u64>().is_ok_and(|n| n > 0)))
    });
    counts.reduce(|a, b| a | b)
}

/// `e` from a removal that stopped at volume `stuck` after `came_off` had come off.
fn stopped(mut e: Error, stuck: String, came_off: &[String]) -> Error {
    e.stuck = Some(stuck);
    e.came_off = came_off.to_vec();
    e
}

/// How long a removal runs before [`writing_balloon`] says that the drive is still written to.
const WRITING_AFTER: Duration = Duration::from_secs(1);

/// Runs `remove`, and `slow` beside it once it has run for [`WRITING_AFTER`]. A `slow` that began
/// has ended when this returns.
pub fn telling_when_slow<T>(remove: impl FnOnce() -> T, slow: impl FnOnce() + Send) -> T {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let (done, wait) = channel::<()>();
    std::thread::scope(|s| {
        let told =
            std::thread::Builder::new().name("removal-notice".into()).spawn_scoped(s, move || {
                if wait.recv_timeout(WRITING_AFTER) == Err(RecvTimeoutError::Timeout) {
                    slow();
                }
            });
        if let Err(e) = told {
            log::warn!("no thread to tell of a slow removal: {e}");
        }
        let removed = remove();
        drop(done);
        removed
    })
}

/// The title and body of the notice while drive or device `disk` is still written to.
pub fn writing_balloon(disk: &str) -> (String, String) {
    (tr!("writing-title", disk = disk), tr!("writing-body"))
}

/// The title and body of the balloon once drive or device `disk` can be pulled out.
pub fn safe_balloon(disk: &str) -> (String, String) {
    (tr!("safe-title"), tr!("safe-body", disk = disk))
}

/// The title and body of the balloon once disk image `image` came off.
pub fn image_balloon(image: &str) -> (String, String) {
    (image.to_string(), tr!("image-body"))
}

/// What [`mount_failed_text`] tells of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mounting {
    Drive,
    /// A drive with NTFS, which the kernel does not mount after a pull cut a write off.
    Ntfs,
    Image,
}

impl Mounting {
    pub fn of(v: &Volume) -> Mounting {
        if v.fs_type == "ntfs" { Mounting::Ntfs } else { Mounting::Drive }
    }
}

/// How UDisks2 says in English that a file system is damaged or of an unknown kind. It answers in
/// the daemon's language, so elsewhere its own reason is shown.
const DAMAGED: [&str; 6] = [
    "wrong fs type",
    "bad superblock",
    "can't read superblock",
    "corrupted filesystem",
    "structure needs cleaning",
    "unknown filesystem type",
];
/// Whether a read-only mount can open `v`, which [`Udisks::mount`] refused with `e`: the kernel
/// refuses NTFS that was not ejected for writing only, and libmount words that as this.
pub fn opens_read_only(v: &Volume, e: &Error) -> bool {
    Mounting::of(v) == Mounting::Ntfs && e.message.contains("wrong fs type")
}

/// The most of UDisks2's own reason shown, in characters.
const REASON_MAX: usize = 200;

/// Why a drive or disk image did not open, in words; `None` when the user dismissed the prompt.
pub fn mount_failed_text(what: Mounting, e: &Error) -> Option<String> {
    let what = match what {
        Mounting::Drive => "drive",
        Mounting::Ntfs => "ntfs",
        Mounting::Image => "image",
    };
    Some(match e.kind {
        ErrorKind::Cancelled => return None,
        ErrorKind::NotAuthorized => tr!("mount-denied", what = what),
        ErrorKind::TimedOut => tr!("mount-late", what = what),
        ErrorKind::GaveUp => tr!("mount-unsure", what = what),
        ErrorKind::NoService | ErrorKind::NoFileSystem | ErrorKind::Locked => e.message.clone(),
        ErrorKind::Busy | ErrorKind::Changed | ErrorKind::AlreadyMounted | ErrorKind::Other => {
            let said = e.message.to_lowercase();
            // "Error mounting /dev/sdb1 at /run/media/ann/STICK: " comes before the reason.
            let why = e.message.rsplit(": ").next().unwrap_or_default();
            let why = crate::names::shown_line(why, REASON_MAX);
            match why.trim_end_matches('.') {
                _ if DAMAGED.iter().any(|w| said.contains(w)) => tr!("mount-damaged", what = what),
                "" => tr!("mount-failed", what = what),
                why => tr!("mount-failed-why", what = what, why = why),
            }
        }
    })
}

/// The most programs that a volume in use names; past it none is named.
const PROGRAMS_NAMED: usize = 3;

/// Why `volume`, or the volume the removal stopped at, stayed in after Eject or Safely Remove
/// Hardware, in words, naming the volumes that had already come off; `None` when the user
/// dismissed the prompt.
pub fn eject_failed_text(volume: &str, e: &Error) -> Option<String> {
    let volume = e.stuck.as_deref().unwrap_or(volume);
    let why = match e.kind {
        ErrorKind::Cancelled => return None,
        ErrorKind::Busy => {
            let named = e.programs.len() <= PROGRAMS_NAMED;
            let who = Who::of(if named { &e.programs } else { &[] });
            tr!("eject-busy", volume = volume, count = who.count, rest = who.rest, last = who.last)
        }
        ErrorKind::NotAuthorized => tr!("eject-denied", volume = volume),
        ErrorKind::Other | ErrorKind::Changed if e.message.is_empty() => {
            tr!("eject-failed", volume = volume)
        }
        ErrorKind::TimedOut => tr!("eject-late", volume = volume),
        ErrorKind::GaveUp if e.stuck.is_some() => tr!("eject-unsure", volume = volume),
        ErrorKind::GaveUp
        | ErrorKind::NoService
        | ErrorKind::NoFileSystem
        | ErrorKind::Locked
        | ErrorKind::AlreadyMounted
        | ErrorKind::Other
        | ErrorKind::Changed => e.message.clone(),
    };
    Some(why + &already_off(&e.came_off))
}

/// " 'A' was already unmounted.", " 'A' and 'B' were ...", or nothing for no volumes.
fn already_off(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => format!(" {}", tr!("already-unmounted-one", name = one.as_str())),
        [rest @ .., last] => {
            let quoted = |n: &String| tr!("already-unmounted-name", name = n.as_str());
            let rest: Vec<String> = rest.iter().map(quoted).collect();
            let rest = rest.join(", ");
            format!(
                " {}",
                tr!("already-unmounted-many", rest = rest.as_str(), last = last.as_str())
            )
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn only_a_removal_that_takes_a_while_is_told_of_and_before_it_ends() {
        let (tell, told) = std::sync::mpsc::channel();
        assert_eq!(telling_when_slow(|| 1, || tell.send(()).unwrap()), 1);
        assert!(told.try_recv().is_err(), "a quick one says nothing");
        let waits = || told.recv_timeout(Duration::from_secs(60)).is_ok();
        assert!(telling_when_slow(waits, || tell.send(()).unwrap()));
        assert_eq!(
            writing_balloon("Kingston DataTraveler"),
            ("Writing to Kingston DataTraveler".to_string(), "Do not unplug it yet.".to_string())
        );
    }

    fn props(pairs: Vec<(&str, OwnedVariant)>) -> Props {
        pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    }

    fn s(v: &str) -> OwnedVariant {
        OwnedVariant::try_from(Variant::from(v)).unwrap()
    }

    fn o(v: &str) -> OwnedVariant {
        OwnedVariant::try_from(Variant::from(ObjectPath::try_from(v).unwrap())).unwrap()
    }

    fn ay(v: &str) -> OwnedVariant {
        let mut b = v.as_bytes().to_vec();
        b.push(0);
        OwnedVariant::try_from(Variant::from(b)).unwrap()
    }

    fn aay(vs: &[&str]) -> OwnedVariant {
        let list: Vec<Vec<u8>> = vs
            .iter()
            .map(|v| {
                let mut b = v.as_bytes().to_vec();
                b.push(0);
                b
            })
            .collect();
        OwnedVariant::try_from(Variant::from(list)).unwrap()
    }

    fn b(v: bool) -> OwnedVariant {
        OwnedVariant::from(v)
    }

    fn drive(vendor: &str, model: &str, removable: bool, bus: &str) -> HashMap<String, Props> {
        HashMap::from([(
            DRIVE_IFACE.to_string(),
            props(vec![
                ("Vendor", s(vendor)),
                ("Model", s(model)),
                ("Removable", b(removable)),
                ("MediaRemovable", b(removable)),
                ("Ejectable", b(removable)),
                ("CanPowerOff", b(removable)),
                ("Optical", b(false)),
                ("ConnectionBus", s(bus)),
            ]),
        )])
    }

    fn block(dev: &str, drive: &str, label: &str, id_type: &str, system: bool) -> Props {
        props(vec![
            ("Device", ay(dev)),
            ("Drive", o(drive)),
            ("IdLabel", s(label)),
            ("IdType", s(id_type)),
            ("IdUUID", s(&format!("uuid{dev}"))),
            ("HintIgnore", b(false)),
            ("HintSystem", b(system)),
            ("HintAuto", b(!system)),
            ("CryptoBackingDevice", o("/")),
            ("Size", OwnedVariant::from(64u64 << 20)),
        ])
    }

    const BD: &str = "/org/freedesktop/UDisks2/block_devices";
    const DR: &str = "/org/freedesktop/UDisks2/drives";

    /// A partitioned USB stick with a mounted FAT partition, a LUKS
    /// stick unlocked to a cleartext ext4, and the internal disk.
    pub(crate) fn objects() -> Objects {
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let mut m = Objects::new();
        m.insert(path(&format!("{DR}/Stick")), drive("Kingston", "DataTraveler", true, "usb"));
        m.insert(path(&format!("{DR}/Vault")), drive("", "", true, "usb"));
        m.insert(path(&format!("{DR}/Ssd")), drive("ATA", "Samsung SSD", false, ""));
        m.insert(
            path(&format!("{BD}/sdb")),
            HashMap::from([(
                BLOCK_IFACE.to_string(),
                block("/dev/sdb", &format!("{DR}/Stick"), "", "", false),
            )]),
        );
        m.insert(
            path(&format!("{BD}/sdb1")),
            HashMap::from([
                (
                    BLOCK_IFACE.to_string(),
                    block("/dev/sdb1", &format!("{DR}/Stick"), "KINGSTON", "vfat", false),
                ),
                (
                    FILESYSTEM_IFACE.to_string(),
                    props(vec![("MountPoints", aay(&["/run/media/u/KINGSTON"]))]),
                ),
            ]),
        );
        m.insert(
            path(&format!("{BD}/sdc")),
            HashMap::from([
                (
                    BLOCK_IFACE.to_string(),
                    block("/dev/sdc", &format!("{DR}/Vault"), "", "crypto_LUKS", false),
                ),
                (
                    ENCRYPTED_IFACE.to_string(),
                    props(vec![("CleartextDevice", o(&format!("{BD}/dm_2d0")))]),
                ),
            ]),
        );
        let mut clear = block("/dev/dm-0", "/", "SECRET", "ext4", true);
        clear.insert("CryptoBackingDevice".into(), o(&format!("{BD}/sdc")));
        clear.insert("PreferredDevice".into(), ay("/dev/mapper/luks-1"));
        m.insert(
            path(&format!("{BD}/dm_2d0")),
            HashMap::from([
                (BLOCK_IFACE.to_string(), clear),
                (FILESYSTEM_IFACE.to_string(), props(vec![("MountPoints", aay(&[]))])),
            ]),
        );
        m.insert(
            path(&format!("{BD}/sda2")),
            HashMap::from([
                (
                    BLOCK_IFACE.to_string(),
                    block("/dev/sda2", &format!("{DR}/Ssd"), "", "ext4", true),
                ),
                (FILESYSTEM_IFACE.to_string(), props(vec![("MountPoints", aay(&[]))])),
            ]),
        );
        m
    }

    #[test]
    fn fold_reads_drives_volumes_mounts_and_cleartext() {
        let snap = fold(&objects());
        assert_eq!(snap.disks.len(), 3);
        let fat = snap.volume_by_device("/dev/sdb1").unwrap();
        assert!(fat.filesystem && !fat.encrypted);
        assert_eq!(fat.label.as_deref(), Some("KINGSTON"));
        assert_eq!(fat.mounts, [PathBuf::from("/run/media/u/KINGSTON")]);
        assert_eq!(snap.disk_of(fat).unwrap().name(), "Kingston DataTraveler");
        let luks = snap.volume_by_device("/dev/sdc").unwrap();
        assert!(luks.encrypted && !luks.filesystem);
        assert_eq!(luks.cleartext.as_deref(), Some(&*format!("{BD}/dm_2d0")));
        let clear = snap.volume_by_device("/dev/dm-0").unwrap();
        assert_eq!(
            clear.disk.as_deref(),
            Some(&*format!("{DR}/Vault")),
            "a cleartext volume takes its container's drive"
        );
        assert!(
            !clear.system && clear.auto,
            "and its container's hints, not the system hint of a volume with no drive"
        );
        assert_eq!(snap.disk_of(clear).unwrap().name(), "USB Mass Storage Device");
    }

    #[test]
    fn unmounted_lists_only_removable_file_systems_not_mounted() {
        let snap = fold(&objects());
        let names: Vec<&str> = snap.unmounted().iter().map(|v| v.device.as_str()).collect();
        assert_eq!(
            names,
            ["/dev/dm-0"],
            "the mounted FAT, the container, the partition table and the internal disk stay out"
        );
        assert_eq!(snap.volumes_on(&format!("{DR}/Vault")).len(), 2);
    }

    #[test]
    fn a_locked_container_is_listed_as_unmounted() {
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let mut m = objects();
        m.remove(&path(&format!("{BD}/dm_2d0")));
        m.get_mut(&path(&format!("{BD}/sdc")))
            .unwrap()
            .insert(ENCRYPTED_IFACE.to_string(), props(vec![("CleartextDevice", o("/"))]));
        let snap = fold(&m);
        let names: Vec<&str> = snap.unmounted().iter().map(|v| v.device.as_str()).collect();
        assert_eq!(names, ["/dev/sdc"]);
        assert!(snap.unmounted()[0].locked());
    }

    #[test]
    fn a_mounted_device_is_found_by_either_of_its_names() {
        let snap = fold(&objects());
        assert!(snap.removable_device("/dev/mapper/luks-1"));
        assert!(snap.removable_device("/dev/dm-0"));
        assert!(snap.removable_device("/dev/sdb1"));
        assert!(!snap.removable_device("/dev/sda2"), "the internal disk");
    }

    #[test]
    fn udisks_errors_are_classified_by_name() {
        let e = classify(
            "org.freedesktop.UDisks2.Error.DeviceBusy",
            "Error unmounting /dev/sdb1: target is busy",
        );
        assert_eq!(e.kind, ErrorKind::Busy);
        assert_eq!(e.message, "Error unmounting /dev/sdb1: target is busy");
        assert_eq!(
            classify("org.freedesktop.UDisks2.Error.NotAuthorizedDismissed", "").kind,
            ErrorKind::Cancelled
        );
        assert_eq!(
            classify("org.freedesktop.UDisks2.Error.NotAuthorizedCanObtain", "").kind,
            ErrorKind::NotAuthorized
        );
        assert_eq!(classify("org.freedesktop.UDisks2.Error.Failed", "x").kind, ErrorKind::Other);
    }

    #[test]
    fn a_reply_named_in_the_dbus_namespace_reads_as_its_message() {
        let e = Error::from(reprisebus::error::reply(
            "org.freedesktop.DBus.Error.UnknownObject",
            "No such interface on object",
        ));
        assert_eq!(e.kind, ErrorKind::Other);
        assert_eq!(e.message, "No such interface on object");
    }

    /// Lists `drives` drives, or fails while there are none, each time behind `burst` signals.
    struct Bursty {
        drives: Arc<AtomicUsize>,
        burst: Arc<AtomicUsize>,
        reads: Arc<AtomicUsize>,
    }

    #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl Bursty {
        async fn get_managed_objects(
            &self,
            #[zbus(connection)] conn: &zbus::Connection,
        ) -> zbus::fdo::Result<Objects> {
            for _ in 0..self.burst.swap(0, Ordering::SeqCst) {
                interface_added(conn).await;
            }
            self.reads.fetch_add(1, Ordering::SeqCst);
            match self.drives.load(Ordering::SeqCst) {
                0 => Err(zbus::fdo::Error::Failed("out of memory".into())),
                n => Ok((0..n)
                    .map(|i| {
                        let path = format!("/org/freedesktop/UDisks2/drives/d{i}");
                        let path = OwnedObjectPath::try_from(path).unwrap();
                        (path, drive("Kingston", "DataTraveler", true, "usb"))
                    })
                    .collect()),
            }
        }
    }

    async fn interface_added(conn: &zbus::Connection) {
        let path = OwnedObjectPath::try_from(format!("{ROOT}/drives/new")).unwrap();
        let added = (path, HashMap::<String, Props>::new());
        conn.emit_signal(None::<&str>, ROOT, OBJECT_MANAGER, "InterfacesAdded", &added)
            .await
            .unwrap();
    }

    #[test]
    fn the_follower_reads_on_after_a_failed_read_and_through_a_flood_of_signals() {
        use reprisebus::testbus;
        let bus = testbus::bus_with_no_services();
        let [drives, burst, reads] = [1, 0, 0].map(|n| Arc::new(AtomicUsize::new(n)));
        let manager = Bursty { drives: drives.clone(), burst: burst.clone(), reads: reads.clone() };
        let service = zbus::block_on(async {
            let c = testbus::connect(&bus.1).await;
            testbus::serve(&c, ROOT, manager).await;
            c.request_name(NAME).await.unwrap();
            c
        });
        let changed = || zbus::block_on(interface_added(&service));
        let (tx, rx) = std::sync::mpsc::channel();
        let address = bus.1.clone();
        std::thread::spawn(move || {
            zbus::block_on(async {
                let conn = testbus::connect(&address).await;
                let post = |s: Snapshot| {
                    let _ = tx.send(s.disks.len());
                };
                run_on(&conn, post).await;
            })
        });
        let next = || rx.recv_timeout(testbus::CEILING).expect("a list");
        assert_eq!(next(), 1);

        drives.store(0, Ordering::SeqCst);
        let before = reads.load(Ordering::SeqCst);
        changed();
        testbus::until("the failed read", || reads.load(Ordering::SeqCst) > before);
        drives.store(2, Ordering::SeqCst);
        burst.store(200, Ordering::SeqCst);
        changed();
        assert_eq!(next(), 2, "nothing for the failed read");
        testbus::until("the flood", || burst.load(Ordering::SeqCst) == 0);
        drives.store(3, Ordering::SeqCst);
        changed();
        while next() != 3 {}

        drives.store(0, Ordering::SeqCst);
        let before = reads.load(Ordering::SeqCst);
        changed();
        testbus::until("a failed read", || reads.load(Ordering::SeqCst) > before);
        drives.store(4, Ordering::SeqCst);
        while next() != 4 {}
    }

    #[test]
    fn a_failed_mount_says_why_in_words() {
        let reply = |name: &str, said: &str| Error::from(reprisebus::error::reply(name, said));
        let udisks =
            |name: &str, said: &str| reply(&format!("org.freedesktop.UDisks2.Error.{name}"), said);
        let at = "Error mounting /dev/sdb1 at /run/media/ann/STICK: ";
        let failed = |said: &str| udisks("Failed", &format!("{at}{said}"));
        let missing = "UDisks2, which opens drives and disk images, is not installed. Install the \
                       udisks2 package, then try again.";
        let stopped = "The system service that does this is not running. Start the service or \
                       restart the computer, then try again.";
        let damaged = "The file system on this drive is damaged, or of a kind this computer cannot \
                       read.";
        for (e, told) in [
            (udisks("NotAuthorizedDismissed", ""), None),
            (
                udisks("NotAuthorized", "Not authorized to perform operation"),
                Some("You do not have permission to open this drive."),
            ),
            (
                reply("org.freedesktop.DBus.Error.ServiceUnknown", "The name is not activatable"),
                Some(missing),
            ),
            (reply("org.freedesktop.DBus.Error.NameHasNoOwner", ""), Some(stopped)),
            (failed("wrong fs type, bad option, bad superblock on /dev/sdb1"), Some(damaged)),
            (failed("unknown filesystem type 'x'"), Some(damaged)),
            // What libmount 2.42.4 says on EUCLEAN, EBADMSG and EIO.
            (failed("fsconfig() failed: Structure needs cleaning"), Some(damaged)),
            (failed("cannot mount; probably corrupted filesystem on /dev/sdb1"), Some(damaged)),
            (failed("can't read superblock on /dev/sdb1"), Some(damaged)),
            (
                failed("Das Dateisystem ist beschädigt."),
                Some("The drive could not be opened: Das Dateisystem ist beschädigt."),
            ),
            (udisks("Failed", ""), Some("The drive could not be opened.")),
            (
                bare(ErrorKind::GaveUp),
                Some("No answer came, so the drive may not be open. Check it and try again."),
            ),
            (
                io_error(std::io::Error::from_raw_os_error(libc::EACCES)),
                Some("The drive could not be opened: Access is denied."),
            ),
        ] {
            assert_eq!(mount_failed_text(Mounting::Drive, &e).as_deref(), told);
            let ntfs = Mounting::of(&Volume { fs_type: "ntfs".into(), ..Default::default() });
            let same = mount_failed_text(ntfs, &e).as_deref() == told;
            assert_eq!(same, told != Some(damaged), "{e}");
            let image = mount_failed_text(Mounting::Image, &e);
            assert!(!image.is_some_and(|t| t.contains("this drive") || t.contains("the drive")));
        }
    }

    #[test]
    fn a_call_with_no_answer_says_the_change_may_not_have_been_made() {
        let io = zbus::Error::from(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"));
        let late = Error::from(io);
        assert_eq!(late.kind, ErrorKind::GaveUp);
        assert_eq!(
            late.message,
            "No answer came, so the change may not have been made. Check it and try again."
        );
        let quit = Error::from(reprisebus::error::reply(
            "org.freedesktop.DBus.Error.NoReply",
            "Message recipient disconnected from message bus without replying",
        ));
        assert_eq!(quit, late, "UDisks2 quit under the call");
        let other = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::ConnectionReset));
        assert_eq!(Error::from(other).kind, ErrorKind::Other);
    }

    fn u(v: u32) -> OwnedVariant {
        OwnedVariant::from(v)
    }

    /// Loop device `name` set up on `file` by `uid`, with an iso9660 file system when `fs`.
    fn loop_dev(name: &str, file: &str, uid: u32, fs: bool) -> HashMap<String, Props> {
        let mut ifaces = HashMap::from([
            (
                BLOCK_IFACE.to_string(),
                block(&format!("/dev/{name}"), "/", "", if fs { "iso9660" } else { "" }, true),
            ),
            (
                LOOP_IFACE.to_string(),
                props(vec![("BackingFile", ay(file)), ("SetupByUID", u(uid))]),
            ),
        ]);
        if fs {
            let block = ifaces.get_mut(BLOCK_IFACE).unwrap();
            block.insert("IdLabel".into(), s("DEBIAN_13"));
            ifaces.insert(FILESYSTEM_IFACE.to_string(), props(vec![("MountPoints", aay(&[]))]));
        }
        ifaces
    }

    fn partition(
        name: &str,
        table: &str,
        fs_type: &str,
        mounted: &[&str],
    ) -> HashMap<String, Props> {
        HashMap::from([
            (BLOCK_IFACE.to_string(), block(&format!("/dev/{name}"), "/", "", fs_type, true)),
            (PARTITION_IFACE.to_string(), props(vec![("Table", o(&format!("{BD}/{table}")))])),
            (FILESYSTEM_IFACE.to_string(), props(vec![("MountPoints", aay(mounted))])),
        ])
    }

    fn uid() -> u32 {
        rustix::process::getuid().as_raw()
    }

    #[test]
    fn a_loop_device_this_user_set_up_is_a_removable_image_and_anyone_elses_is_not() {
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let mut m = Objects::new();
        m.insert(
            path(&format!("{BD}/loop0")),
            loop_dev("loop0", "/home/u/debian.iso", uid(), true),
        );
        m.insert(
            path(&format!("{BD}/loop1")),
            loop_dev("loop1", "/var/lib/snapd/snaps/core.snap", uid() + 1, true),
        );
        let snap = fold(&m);
        let iso = snap.volume_by_device("/dev/loop0").unwrap();
        assert_eq!(
            iso.image,
            Some(Image { file: "/home/u/debian.iso".into(), loop_path: format!("{BD}/loop0") })
        );
        assert!(snap.removable(iso), "though UDisks2 calls it the system's");
        assert!(!iso.holds_system(), "set up by this user, so theirs");
        assert_eq!(iso.name(None), "DEBIAN_13");
        let other = snap.volume_by_device("/dev/loop1").unwrap();
        assert_eq!(other.image, None);
        assert!(!snap.removable(other));
        assert!(other.holds_system(), "another user's loop device keeps HintSystem");
        let root = fold_for(&m, 0);
        assert!(
            root.volumes.iter().all(|v| v.image.is_none() && v.holds_system()),
            "SetupByUID 0 is also a loop device not set up through UDisks2"
        );
        assert_eq!(snap.image_of(Path::new("/var/lib/snapd/snaps/core.snap"), |_| None), None);
        assert_eq!(
            snap.image_of(Path::new("/home/u/debian.iso"), |_| None),
            Some(&*format!("{BD}/loop0"))
        );
        let names: Vec<&str> = snap.unmounted().iter().map(|v| v.device.as_str()).collect();
        assert_eq!(names, ["/dev/loop0"], "an image not mounted yet is listed like a stick");
    }

    #[test]
    fn a_loop_device_is_an_images_only_while_the_kernel_names_its_file() {
        let iso = "/home/u/debian.iso";
        let gone = "/home/u/debian.iso (deleted)";
        let loops = ["loop0", "loop7"].map(|n| {
            let path = OwnedObjectPath::try_from(format!("{BD}/{n}")).unwrap();
            (path, loop_dev(n, iso, uid(), true))
        });
        let snap = fold(&loops.into());
        for (first, second, found) in [
            (None, None, Some("loop0")),
            (Some(iso), None, Some("loop0")),
            (Some(gone), Some(iso), Some("loop7")),
            (Some(gone), Some(gone), None),
        ] {
            let holds = |device: &str| match device {
                "/dev/loop0" => first.map(PathBuf::from),
                _ => second.map(PathBuf::from),
            };
            let found = found.map(|n| format!("{BD}/{n}"));
            assert_eq!(snap.image_of(Path::new(iso), holds), found.as_deref());
        }
    }

    /// An encrypted image set up on loop0, and its cleartext volume mounted at `mounts` once it is
    /// `unlocked`.
    fn vault(file: &str, unlocked: bool, mounts: OwnedVariant) -> Objects {
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let mut luks = loop_dev("loop0", file, uid(), false);
        luks.get_mut(BLOCK_IFACE).unwrap().insert("IdType".into(), s("crypto_LUKS"));
        let inside = if unlocked { format!("{BD}/dm_2d0") } else { "/".into() };
        luks.insert(ENCRYPTED_IFACE.to_string(), props(vec![("CleartextDevice", o(&inside))]));
        let mut m = Objects::from([(path(&format!("{BD}/loop0")), luks)]);
        if unlocked {
            let mut clear = block("/dev/dm-0", "/", "VAULT", "ext4", true);
            clear.insert("CryptoBackingDevice".into(), o(&format!("{BD}/loop0")));
            let clear = HashMap::from([
                (BLOCK_IFACE.to_string(), clear),
                (FILESYSTEM_IFACE.to_string(), props(vec![("MountPoints", mounts)])),
            ]);
            m.insert(path(&inside), clear);
        }
        m
    }

    #[test]
    fn a_volume_unlocked_from_this_users_image_is_not_the_systems_and_ejects_with_it() {
        let snap = fold(&vault("/home/u/vault.img", true, aay(&["/run/media/u/VAULT"])));
        let vault = snap.volume_by_device("/dev/dm-0").unwrap();
        assert_eq!(vault.backing, Some(format!("{BD}/loop0")));
        assert!(!vault.holds_system(), "its container is the user's image");
        assert!(snap.removable(vault));
        assert_eq!(vault.image.as_ref().unwrap().loop_path, format!("{BD}/loop0"));
        assert!(snap.image_drives().is_empty(), "the mount table lists it");
    }

    #[test]
    fn a_partitioned_images_partitions_carry_it_and_a_hybrid_isos_are_ignored() {
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let mut m = Objects::new();
        m.insert(path(&format!("{BD}/loop0")), loop_dev("loop0", "/home/u/disk.img", uid(), false));
        m.insert(
            path(&format!("{BD}/loop0p1")),
            partition("loop0p1", "loop0", "vfat", &["/run/media/u/BOOT"]),
        );
        m.insert(path(&format!("{BD}/loop0p2")), partition("loop0p2", "loop0", "ext4", &[]));
        m.insert(
            path(&format!("{BD}/loop1")),
            loop_dev("loop1", "/home/u/hybrid.iso", uid(), true),
        );
        m.insert(path(&format!("{BD}/loop1p1")), partition("loop1p1", "loop1", "iso9660", &[]));
        let snap = fold(&m);
        let parts: Vec<&str> =
            snap.image_volumes(&format!("{BD}/loop0")).iter().map(|v| v.device.as_str()).collect();
        assert_eq!(parts, ["/dev/loop0p1", "/dev/loop0p2"]);
        assert_eq!(
            snap.volume_by_device("/dev/loop0p2").unwrap().name(None),
            "disk.img",
            "an unlabelled partition is named after its image"
        );
        let hybrid: Vec<&str> =
            snap.image_volumes(&format!("{BD}/loop1")).iter().map(|v| v.device.as_str()).collect();
        assert_eq!(hybrid, ["/dev/loop1"], "the whole ISO, not its partition");
        let drives = snap.image_drives();
        assert_eq!(drives.len(), 1, "only what is mounted");
        assert_eq!(drives[0].mount, PathBuf::from("/run/media/u/BOOT"));
        assert_eq!(drives[0].device, "/dev/loop0p1");
        assert!(
            !snap.volume_by_device("/dev/loop0p1").unwrap().holds_system(),
            "an image's partition is the user's too"
        );
        assert!(drives[0].removable && !drives[0].optical);
    }

    #[test]
    fn a_drives_label_and_maker_lose_control_and_bidi_characters_and_a_long_tail() {
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let mut m = Objects::new();
        for (dev, label) in [
            ("sdc1", "\u{202e}gpj.exe\tHome\u{7}"),
            ("sdd1", "\u{2066}\n\u{200f}"),
            ("sde1", &"x".repeat(40)),
        ] {
            let mut p = partition(dev, "sdc", "vfat", &[]);
            let block = p.get_mut(BLOCK_IFACE).unwrap();
            block.insert("IdLabel".into(), s(label));
            m.insert(path(&format!("{BD}/{dev}")), p);
        }
        let (odd, long) = ("/org/freedesktop/UDisks2/drives/odd", "y".repeat(100));
        m.insert(path(odd), drive("\u{202e}Acme\n", &long, true, "usb"));
        let snap = fold(&m);
        let maker = snap.disk(odd).unwrap().name();
        assert_eq!(maker, format!("Acme {}", "y".repeat(40)));
        let name = |d: &str| snap.volume_by_device(d).unwrap().name(None);
        assert_eq!(name("/dev/sdc1"), "gpj.exeHome");
        assert_eq!(name("/dev/sdd1"), "Removable Disk", "nothing left to show");
        assert_eq!(name("/dev/sde1"), "x".repeat(32));
        let full = |d: &str| snap.volume_by_device(d).unwrap().full_label.clone();
        assert_eq!(full("/dev/sde1"), "x".repeat(40), "Rename edits it whole");
        assert_eq!(full("/dev/sdc1"), "gpj.exeHome");
    }

    #[test]
    fn only_a_file_system_udisks_has_the_tools_for_takes_a_label() {
        let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
        let mut objs = objects();
        assert!(fold(&objs).filesystems.is_empty(), "no Manager, no types");
        let stick = |snap: &Snapshot| snap.volume(&format!("{BD}/sdb1")).unwrap().clone();
        assert!(!fold(&objs).can_label(&stick(&fold(&objs))));
        let types: Vec<String> = ["ext4", "vfat", "f2fs"].map(String::from).to_vec();
        objs.insert(
            path(MANAGER),
            HashMap::from([(
                MANAGER_IFACE.to_string(),
                props(vec![(
                    "SupportedFilesystems",
                    OwnedVariant::try_from(Variant::from(types.clone())).unwrap(),
                )]),
            )]),
        );
        let snap = fold(&objs);
        assert_eq!(snap.filesystems, types);
        assert!(snap.can_label(&stick(&snap)), "the FAT stick");
        let locked = snap.volume(&format!("{BD}/sdc")).unwrap();
        assert!(!snap.can_label(locked), "an encrypted container has no file system");
        let f2fs = Volume { fs_type: "f2fs".into(), ..stick(&snap) };
        assert!(!snap.can_label(&f2fs), "F2FS is labelled only when made");
        let xfs = Volume { fs_type: "xfs".into(), ..stick(&snap) };
        assert!(!snap.can_label(&xfs), "a type UDisks2 does not list");
    }

    #[test]
    fn a_label_is_refused_for_the_characters_its_file_system_refuses() {
        let fat = Some(BadLabelChar::Listed(FAT_REFUSES));
        assert_eq!(label_refuses("vfat", "PHOTOS 2026"), None);
        for bad in ["A:B", "MY.DISK", "A+B", "[X]", "Q?", "\"Q\""] {
            assert_eq!(label_refuses("vfat", bad), fat, "{bad}");
        }
        assert_eq!(label_refuses("exfat", "A*B"), Some(BadLabelChar::Listed(EXFAT_REFUSES)));
        assert_eq!(label_refuses("exfat", "Photos 2026.1"), None);
        assert_eq!(label_refuses("xfs", "DATA 2"), Some(BadLabelChar::Space));
        assert_eq!(label_refuses("xfs", "DATA:2"), None);
        assert_eq!(label_refuses("ext4", "a:b*c?"), None, "ext takes any byte");
        for fs in ["ext4", "btrfs", "vfat"] {
            assert_eq!(label_refuses(fs, "A\nB"), Some(BadLabelChar::Control), "{fs}");
        }
    }

    #[test]
    fn a_volume_the_system_is_on_holds_the_system() {
        let snap = fold(&objects());
        let stick = snap.volume(&format!("{BD}/sdb1")).unwrap();
        assert!(!stick.holds_system(), "the FAT stick");
        let ssd = snap.volume(&format!("{BD}/sda2")).unwrap();
        assert!(ssd.holds_system(), "HintSystem on the internal disk");
        for at in SYSTEM_MOUNTS {
            let v = Volume { mounts: vec![at.into()], ..stick.clone() };
            assert!(v.holds_system(), "mounted at {at}");
        }
        let persistence =
            Volume { mounts: vec!["/run/live/persistence/sdb3".into()], ..stick.clone() };
        assert!(persistence.holds_system(), "a live system's persistence");
        let home = Volume { mounts: vec!["/home".into()], ..stick.clone() };
        assert!(!home.holds_system(), "mounted at /home");
    }

    /// A block's `Configuration` with one fstab entry mounting it at `dir`.
    fn fstab(dir: &str) -> OwnedVariant {
        let entry =
            HashMap::from([("dir".to_string(), Variant::from(format!("{dir}\0").into_bytes()))]);
        OwnedVariant::try_from(Variant::from(vec![("fstab".to_string(), entry)])).unwrap()
    }

    #[test]
    fn a_volume_the_running_system_needs_is_told_by_its_mounts_and_fstab() {
        let mut m = objects();
        let sdb1 = OwnedObjectPath::try_from(format!("{BD}/sdb1")).unwrap();
        let block = m.get_mut(&sdb1).unwrap().get_mut(BLOCK_IFACE).unwrap();
        block.insert("Configuration".into(), fstab("/home"));
        m.get_mut(&sdb1).unwrap().insert(SWAPSPACE_IFACE.into(), props(vec![("Active", b(true))]));
        let snap = fold(&m);
        let stick = snap.volume(&sdb1).unwrap();
        assert_eq!(stick.fstab, [PathBuf::from("/home")]);
        assert!(stick.swap, "Swapspace.Active");
        assert!(stick.system_needs(), "listed in fstab at /home");
        let plain = Volume { fstab: vec![], ..stick.clone() };
        assert!(!plain.system_needs(), "mounted under /run/media");
        for at in SYSTEM_MOUNTS.iter().chain(&SYSTEM_DATA) {
            let v = Volume { mounts: vec![at.into()], ..plain.clone() };
            assert!(v.system_needs(), "mounted at {at}");
        }
        let ssd = snap.volume(&format!("{BD}/sda2")).unwrap();
        assert!(ssd.system_needs(), "HintSystem");
    }

    #[test]
    fn an_eject_refusal_reads_in_words() {
        let text = |kind, message: &str| {
            let e = Error { message: message.into(), ..bare(kind) };
            eject_failed_text("STICK", &e)
        };
        assert_eq!(
            text(ErrorKind::Busy, "Error unmounting /dev/sdb1: target is busy").as_deref(),
            Some(
                "'STICK' is in use: a program is using a file on it. Close any program or window \
                 using it, and then try again."
            )
        );
        assert_eq!(
            text(ErrorKind::NotAuthorized, "Not authorized to perform operation").as_deref(),
            Some("You do not have permission to eject 'STICK'.")
        );
        assert_eq!(text(ErrorKind::Cancelled, ""), None, "a dismissed prompt");
        let nothing = reprisekit::kit_tr!("polkit-timed-out");
        assert_eq!(
            text(ErrorKind::TimedOut, &nothing).as_deref(),
            Some("The password prompt was open too long, so 'STICK' was not ejected. Try again."),
            "another volume may have come off before"
        );
        let unmounting = Error { stuck: Some("STICK".into()), ..bare(ErrorKind::GaveUp) };
        assert_eq!(
            eject_failed_text("Kingston", &unmounting).as_deref(),
            Some(
                "No answer came, so data may still be written to 'STICK'. Do not unplug it. \
                 Eject it again in a while."
            )
        );
        assert_eq!(
            text(ErrorKind::Other, "Error ejecting: no medium").as_deref(),
            Some("Error ejecting: no medium"),
            "UDisks2's own reason"
        );
        assert_eq!(
            text(ErrorKind::Other, "").as_deref(),
            Some("'STICK' could not be ejected."),
            "UDisks2 gave no reason"
        );
        let after = |came_off: &[&str]| {
            let came_off = came_off.iter().map(|n| n.to_string()).collect();
            let e = Error { came_off, ..bare(ErrorKind::Busy) };
            let text = eject_failed_text("STICK", &e).unwrap();
            text.strip_prefix(
                "'STICK' is in use: a program is using a file on it. Close any program or window \
                 using it, and then try again.",
            )
            .unwrap()
            .to_string()
        };
        assert_eq!(after(&["DATA"]), " 'DATA' was already unmounted.");
        assert_eq!(
            after(&["DATA", "MUSIC", "BACKUP"]),
            " 'DATA', 'MUSIC' and 'BACKUP' were already unmounted."
        );
    }

    #[test]
    fn a_volume_is_the_same_while_its_uuid_size_type_and_label_are() {
        let snap = fold(&objects());
        let stick = snap.volume(&format!("{BD}/sdb1")).unwrap();
        assert_eq!(stick.uuid, "uuid/dev/sdb1");
        let mounted_elsewhere = Volume { mounts: Vec::new(), ..stick.clone() };
        assert!(stick.same_as(&mounted_elsewhere), "a mount is not the drive");
        let others = [
            Volume { uuid: "other".into(), ..stick.clone() },
            Volume { size: stick.size + 1, ..stick.clone() },
            Volume { fs_type: "exfat".into(), ..stick.clone() },
            Volume { full_label: String::new(), ..stick.clone() },
            Volume { path: format!("{BD}/sdc1"), ..stick.clone() },
            Volume { disk: Some(format!("{DR}/Another_Stick")), ..stick.clone() },
        ];
        for other in &others {
            assert!(!stick.same_as(other), "{other:?}");
        }
    }

    #[test]
    fn a_volume_without_a_label_is_named_by_its_drive() {
        let v = Volume::default();
        assert_eq!(v.name(None), "Removable Disk");
        let cd = Disk { optical: true, ..Disk::default() };
        assert_eq!(v.name(Some(&cd)), "CD Drive");
    }

    /// An `app.slice` with an app scope for each of `units`, which all hold this process.
    fn running(units: &[&str]) -> tempfile::TempDir {
        let slice = tempfile::tempdir().unwrap();
        for unit in units {
            let unit = slice.folder(format!("app-reprise-{unit}.scope"));
            unit.file("cgroup.procs", std::process::id().to_string());
            unit.file("cgroup.events", "populated 1\n");
        }
        slice
    }

    fn mounted_at(snap: &mut Snapshot, volume: &str, at: &Path) {
        let path = format!("{BD}/{volume}");
        let v = snap.volumes.iter_mut().find(|v| v.path == path).unwrap();
        v.mounts = vec![at.into()];
    }

    /// A fake UDisks2 on a private bus: the calls `mount_image` and `eject_image` make, in order.
    mod bus {
        use super::*;
        use std::sync::Mutex;

        use reprisebus::testbus::{Bus, bus};

        #[derive(Clone, Copy, PartialEq)]
        enum Image {
            Iso,
            Partitioned,
            Blank,
            /// Encrypted, its passphrase "secret".
            Vault,
            /// The same, with nothing to mount inside.
            BlankVault,
        }

        struct State {
            image: Image,
            file: String,
            set_up: bool,
            unlocked: bool,
            mounted: Vec<String>,
            /// The volume whose unmount UDisks2 refuses as busy.
            busy: Option<&'static str>,
            /// Another file system is in loop0's place.
            swapped: bool,
            /// How the prompt a container's Unlock waits on ended: whether its password was typed.
            unlock_prompt: Option<bool>,
            calls: Vec<String>,
        }

        type Shared = Arc<Mutex<State>>;

        fn mounts_of(st: &State, name: &str) -> OwnedVariant {
            let at = format!("/run/media/u/{name}");
            let list: Vec<&str> = match st.mounted.iter().any(|m| m == name) {
                true => vec![at.as_str()],
                false => vec![],
            };
            aay(&list)
        }

        fn objects(st: &State) -> Objects {
            let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
            let mut m = Objects::new();
            if !st.set_up {
                return m;
            }
            if matches!(st.image, Image::Vault | Image::BlankVault) {
                let mut m = vault(&st.file, st.unlocked, mounts_of(st, "dm_2d0"));
                if st.image == Image::BlankVault
                    && let Some(clear) = m.get_mut(&path(&format!("{BD}/dm_2d0")))
                {
                    clear.remove(FILESYSTEM_IFACE);
                }
                return m;
            }
            let mut whole = loop_dev("loop0", &st.file, uid(), st.image == Image::Iso);
            if let Some(fs) = whole.get_mut(FILESYSTEM_IFACE) {
                fs.insert("MountPoints".into(), mounts_of(st, "loop0"));
            }
            if st.swapped {
                let block = whole.get_mut(BLOCK_IFACE).unwrap();
                block.insert("IdUUID".into(), s("uuid-another"));
            }
            m.insert(path(&format!("{BD}/loop0")), whole);
            if st.image == Image::Partitioned {
                for (p, label) in [("loop0p1", "NEWDATA"), ("loop0p2", "PHOTOS")] {
                    let mut part = partition(p, "loop0", "vfat", &[]);
                    let block = part.get_mut(BLOCK_IFACE).unwrap();
                    block.insert("IdLabel".into(), s(label));
                    let fs = part.get_mut(FILESYSTEM_IFACE).unwrap();
                    fs.insert("MountPoints".into(), mounts_of(st, p));
                    m.insert(path(&format!("{BD}/{p}")), part);
                }
            }
            m
        }

        struct ObjectManager(Shared);

        #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
        impl ObjectManager {
            fn get_managed_objects(&self) -> Objects {
                objects(&self.0.lock().unwrap())
            }
        }

        struct Manager(Shared);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Manager")]
        impl Manager {
            fn loop_setup(
                &self,
                _fd: zbus::OwnedFd,
                options: HashMap<String, OwnedVariant>,
            ) -> OwnedObjectPath {
                let ro = options.get("read-only").and_then(|v| bool::try_from(v.clone()).ok());
                let mut st = self.0.lock().unwrap();
                st.calls.push(format!("LoopSetup read-only={ro:?}"));
                st.set_up = true;
                OwnedObjectPath::try_from(format!("{BD}/loop0")).unwrap()
            }
        }

        struct Filesystem(Shared, &'static str);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
        impl Filesystem {
            fn mount(&self, options: HashMap<String, OwnedVariant>) -> Result<String, FakeError> {
                let how = options.get("options").and_then(|v| String::try_from(v.clone()).ok());
                let mut st = self.0.lock().unwrap();
                st.calls.push(format!("Mount {} options={how:?}", self.1));
                if st.mounted.iter().any(|m| m == self.1) {
                    return Err(FakeError::AlreadyMounted(format!(
                        "Device /dev/{0} is already mounted at `/run/media/u/{0}'.",
                        self.1
                    )));
                }
                st.mounted.push(self.1.to_string());
                Ok(format!("/run/media/u/{}", self.1))
            }

            fn unmount(&self, _options: HashMap<String, OwnedVariant>) -> Result<(), FakeError> {
                let mut st = self.0.lock().unwrap();
                if st.busy == Some(self.1) {
                    return Err(FakeError::DeviceBusy(format!(
                        "Error unmounting /dev/{}: target is busy",
                        self.1
                    )));
                }
                st.calls.push(format!("Unmount {}", self.1));
                st.mounted.retain(|m| m != self.1);
                Ok(())
            }

            /// Refuses a VFAT label past 11 characters, and "forbidden" as polkit's no.
            fn set_label(
                &self,
                label: String,
                _options: HashMap<String, OwnedVariant>,
            ) -> Result<(), FakeError> {
                if label == "forbidden" {
                    return Err(FakeError::NotAuthorized(
                        "Not authorized to perform operation".into(),
                    ));
                }
                if label.chars().count() > 11 {
                    return Err(FakeError::Failed(
                        "Label for VFAT filesystem must be at most 11 characters long.".into(),
                    ));
                }
                self.0.lock().unwrap().calls.push(format!("SetLabel {} {label}", self.1));
                Ok(())
            }
        }

        #[derive(Debug, zbus::DBusError)]
        #[zbus(prefix = "org.freedesktop.UDisks2.Error")]
        enum FakeError {
            #[zbus(error)]
            ZBus(zbus::Error),
            AlreadyMounted(String),
            DeviceBusy(String),
            Failed(String),
            NotAuthorized(String),
            NotAuthorizedDismissed(String),
        }

        /// A locked container whose Unlock waits on polkit's prompt until [`take_back`] ends it.
        struct Encrypted(Shared);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
        impl Encrypted {
            fn unlock(
                &self,
                _passphrase: String,
                _options: HashMap<String, OwnedVariant>,
            ) -> Result<OwnedObjectPath, FakeError> {
                let typed = loop {
                    if let Some(typed) = self.0.lock().unwrap().unlock_prompt.take() {
                        break typed;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                };
                if !typed {
                    return Err(FakeError::NotAuthorizedDismissed("dismissed".into()));
                }
                self.0.lock().unwrap().calls.push("Unlock vault".into());
                Ok(OwnedObjectPath::try_from(format!("{BD}/clear")).unwrap())
            }
        }

        thread_local! {
            /// What [`take_back`] finds: the fake, whether the password was typed just before,
            /// and the prompts still up.
            static PROMPT_UP: std::cell::RefCell<Option<(Shared, bool, Option<u32>)>> =
                const { std::cell::RefCell::new(None) };
        }

        /// Withdraws the prompt, as reprise-polkit does; with none there it stays up.
        fn take_back() -> Option<u32> {
            PROMPT_UP.with_borrow(|p| {
                let (state, typed, up) = p.as_ref().expect("a prompt");
                if up.is_some() {
                    state.lock().unwrap().unlock_prompt = Some(*typed);
                }
                *up
            })
        }

        #[test]
        fn an_unlock_that_waited_too_long_says_what_became_of_the_drive() {
            let mut f = fake(Image::Iso, true);
            // A call of another test under way in the process's own count leaves the prompt up.
            static ALONE: polkit::InFlight = polkit::InFlight::new();
            f.udisks.flight = &ALONE;
            f.udisks.limit = Duration::from_millis(20);
            f.udisks.withdraw = take_back;
            let unlock = |typed, up| {
                PROMPT_UP.set(Some((f.state.clone(), typed, up)));
                f.udisks.unlock(&format!("{BD}/vault"), "secret")
            };
            let e = unlock(false, Some(1)).expect_err("the prompt was withdrawn");
            assert_eq!(e.kind, ErrorKind::TimedOut);
            assert_eq!(e.message, "The prompt was open too long. The drive is still locked.");
            assert!(calls(&f).is_empty());

            let clear = unlock(true, Some(0)).expect("typed as the box gave up");
            assert_eq!(clear, format!("{BD}/clear"));
            assert_eq!(calls(&f), ["Unlock vault"]);

            let e = unlock(false, None).expect_err("the prompt is not Reprise's");
            assert_eq!(e.kind, ErrorKind::GaveUp);
            assert_eq!(e.message, "No answer came. Check the drive.");
            f.state.lock().unwrap().unlock_prompt = Some(false);
        }

        struct Container(Shared);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
        impl Container {
            fn unlock(
                &self,
                passphrase: String,
                _options: HashMap<String, OwnedVariant>,
            ) -> Result<OwnedObjectPath, FakeError> {
                let mut st = self.0.lock().unwrap();
                st.calls.push(format!("Unlock loop0 {passphrase}"));
                st.unlocked = passphrase == "secret";
                match st.unlocked {
                    true => Ok(OwnedObjectPath::try_from(format!("{BD}/dm_2d0")).unwrap()),
                    false => Err(FakeError::Failed(
                        "Error unlocking /dev/loop0: Failed to activate device: \
                         Incorrect passphrase"
                            .into(),
                    )),
                }
            }

            fn lock(&self, _options: HashMap<String, OwnedVariant>) {
                let mut st = self.0.lock().unwrap();
                st.calls.push("Lock loop0".into());
                st.unlocked = false;
            }
        }

        struct Loop(Shared);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Loop")]
        impl Loop {
            fn delete(&self, _options: HashMap<String, OwnedVariant>) {
                let mut st = self.0.lock().unwrap();
                st.calls.push("Delete loop0".into());
                st.set_up = false;
                st.mounted.clear();
            }
        }

        struct Fake {
            udisks: Udisks,
            state: Shared,
            file: PathBuf,
            _service: zbus::Connection,
            _dir: tempfile::TempDir,
            _bus: Bus,
        }

        fn fake(image: Image, set_up: bool) -> Fake {
            let bus = bus();
            let dir = tempfile::tempdir().unwrap();
            let file = dir.file("disk.img", b"image");
            let file = std::fs::canonicalize(&file).unwrap();
            let state = Arc::new(Mutex::new(State {
                image,
                file: file.to_string_lossy().into_owned(),
                set_up,
                unlocked: false,
                mounted: Vec::new(),
                busy: None,
                swapped: false,
                unlock_prompt: None,
                calls: Vec::new(),
            }));
            let service = zbus::block_on(async {
                let mut b = zbus::connection::Builder::address(bus.1.as_str())
                    .name(NAME)
                    .serve_at(ROOT, ObjectManager(state.clone()))
                    .serve_at(MANAGER, Manager(state.clone()))
                    .serve_at(format!("{BD}/vault"), Encrypted(state.clone()))
                    .serve_at(format!("{BD}/loop0"), Container(state.clone()))
                    .serve_at(format!("{BD}/loop0"), Loop(state.clone()));
                for name in ["loop0", "loop0p1", "loop0p2", "dm_2d0"] {
                    b = b.serve_at(format!("{BD}/{name}"), Filesystem(state.clone(), name));
                }
                b.build().await.expect("serve")
            });
            let client = zbus::block_on(async { reprisebus::testbus::connect(&bus.1).await });
            Fake {
                udisks: Udisks { sys: dir.path().join("sys"), ..Udisks::on(client) },
                state,
                file,
                _service: service,
                _dir: dir,
                _bus: bus,
            }
        }

        fn calls(f: &Fake) -> Vec<String> {
            f.state.lock().unwrap().calls.clone()
        }

        #[test]
        fn an_image_is_set_up_read_only_and_each_of_its_file_systems_mounted() {
            for (image, mounts) in
                [(Image::Iso, &["loop0"][..]), (Image::Partitioned, &["loop0p1", "loop0p2"])]
            {
                let f = fake(image, false);
                let at = f.udisks.mount_image(&f.file, None).expect("mounted");
                assert_eq!(at, Path::new("/run/media/u").join(mounts[0]));
                let mut want = vec!["LoopSetup read-only=Some(true)".to_string()];
                want.extend(mounts.iter().map(|m| format!("Mount {m} options=Some(\"ro\")")));
                assert_eq!(calls(&f), want);
            }
        }

        #[test]
        fn a_volume_another_program_mounted_first_opens_where_that_put_it() {
            let f = fake(Image::Iso, true);
            let mount = || f.udisks.mount(&format!("{BD}/loop0"));
            let at = mount().expect("mounted");
            assert_eq!(mount().expect("mounted already"), at);
        }

        #[test]
        fn an_image_already_set_up_gets_a_second_loop_device_only_once_it_was_replaced() {
            let f = fake(Image::Iso, true);
            f.udisks.mount_image(&f.file, None).expect("mounted");
            let mounted = "Mount loop0 options=Some(\"ro\")";
            assert_eq!(calls(&f), [mounted]);

            let held = f.udisks.sys.folder("block/loop0/loop");
            let gone = format!("{} (deleted)\n", f.file.display());
            held.file("backing_file", gone);
            f.state.lock().unwrap().mounted.clear();
            f.udisks.mount_image(&f.file, None).expect("mounted");
            assert_eq!(calls(&f), [mounted, "LoopSetup read-only=Some(true)", mounted]);
        }

        #[test]
        fn an_image_with_no_file_system_is_refused_and_its_loop_device_removed() {
            let f = fake(Image::Blank, false);
            let e = f.udisks.mount_image(&f.file, None).expect_err("nothing to mount");
            assert_eq!(
                mount_failed_text(Mounting::Image, &e).as_deref(),
                Some("disk.img holds no file system that can be opened.")
            );
            assert_eq!(calls(&f), ["LoopSetup read-only=Some(true)", "Delete loop0"]);
        }

        #[test]
        fn an_encrypted_image_opens_with_its_passphrase_alone_and_leaves_no_loop_device_without() {
            let set_up = "LoopSetup read-only=Some(true)";
            let f = fake(Image::Vault, false);
            for (typed, message) in [
                (None, "disk.img is encrypted. Open it in Explorer and type its passphrase there."),
                (
                    Some("guess"),
                    "Error unlocking /dev/loop0: Failed to activate device: Incorrect passphrase",
                ),
            ] {
                let e = f.udisks.mount_image(&f.file, typed).expect_err("locked");
                assert_eq!((e.kind, e.message.as_str()), (ErrorKind::Locked, message));
                assert!(!f.state.lock().unwrap().set_up, "{typed:?}");
            }
            f.state.lock().unwrap().calls.clear();
            let at = f.udisks.mount_image(&f.file, Some("secret")).expect("mounted");
            assert_eq!(at, PathBuf::from("/run/media/u/dm_2d0"));
            let opened = [set_up, "Unlock loop0 secret", "Mount dm_2d0 options=Some(\"ro\")"];
            assert_eq!(calls(&f), opened);
            assert_eq!(f.udisks.mount_image(&f.file, None).expect("open already"), at);
            assert_eq!(calls(&f), opened);

            f.state.lock().unwrap().calls.clear();
            let snap = f.udisks.snapshot().unwrap();
            f.udisks.eject_image(&snap, &format!("{BD}/loop0")).expect("ejected");
            assert_eq!(calls(&f), ["Unmount dm_2d0", "Lock loop0", "Delete loop0"]);

            let f = fake(Image::BlankVault, false);
            let e = f.udisks.mount_image(&f.file, Some("secret")).expect_err("nothing to mount");
            assert_eq!(e.kind, ErrorKind::NoFileSystem);
            assert_eq!(calls(&f), [set_up, "Unlock loop0 secret", "Lock loop0", "Delete loop0"]);
        }

        #[test]
        fn set_label_sends_the_label_and_relays_udisks_refusals() {
            let f = fake(Image::Iso, true);
            // Picked before an earlier rename landed.
            let at = Volume { full_label: "OLD".into(), ..loop0(&f) };
            f.udisks.set_label(&at, "PHOTOS").expect("labelled");
            assert_eq!(calls(&f), ["SetLabel loop0 PHOTOS"]);
            let long = f.udisks.set_label(&at, "HOLIDAY PHOTOS").expect_err("too long");
            assert_eq!(long.kind, ErrorKind::Other);
            assert_eq!(
                long.message,
                "Label for VFAT filesystem must be at most 11 characters long."
            );
            let forbidden = f.udisks.set_label(&at, "forbidden").expect_err("refused");
            assert_eq!(forbidden.kind, ErrorKind::NotAuthorized);
            f.state.lock().unwrap().swapped = true;
            let swapped = f.udisks.set_label(&at, "MUSIC").expect_err("swapped");
            assert_eq!(swapped.kind, ErrorKind::Changed);
            assert_eq!(calls(&f), ["SetLabel loop0 PHOTOS"], "the other volume keeps its label");
        }

        fn loop0(f: &Fake) -> Volume {
            let snap = f.udisks.snapshot().unwrap();
            snap.volume(&format!("{BD}/loop0")).cloned().expect("loop0")
        }

        #[test]
        fn eject_unmounts_the_partitions_then_removes_the_loop_device() {
            let f = fake(Image::Partitioned, false);
            f.udisks.mount_image(&f.file, None).expect("mounted");
            f.state.lock().unwrap().calls.clear();
            let snap = f.udisks.snapshot().unwrap();
            f.udisks.eject_image(&snap, &format!("{BD}/loop0")).expect("ejected");
            assert_eq!(calls(&f), ["Unmount loop0p1", "Unmount loop0p2", "Delete loop0"]);
        }

        #[test]
        fn a_busy_partition_stops_the_eject_and_is_named_after_those_that_came_off() {
            let mut f = fake(Image::Partitioned, false);
            f.udisks.mount_image(&f.file, None).expect("mounted");
            f.state.lock().unwrap().calls.clear();
            f.state.lock().unwrap().busy = Some("loop0p2");
            let slice = running(&["a-1"]);
            f.udisks.slice = slice.path().to_path_buf();
            let mut snap = f.udisks.snapshot().unwrap();
            mounted_at(&mut snap, "loop0p2", &std::env::current_dir().unwrap());
            let e =
                f.udisks.eject_image(&snap, &format!("{BD}/loop0")).expect_err("PHOTOS is busy");
            assert_eq!(calls(&f), ["Unmount loop0p1"], "the loop device stays");
            assert_eq!(
                eject_failed_text("NEWDATA", &e).as_deref(),
                Some(
                    "'PHOTOS' is in use: a is using a file on it. Close any program or window \
                     using it, and then try again. 'NEWDATA' was already unmounted."
                )
            );
        }
    }

    /// A fake UDisks2 on a private bus, every file system mounted: a two-partition USB stick, a USB
    /// optical drive holding a disc, an unlocked LUKS stick, a card reader that ejects but cannot
    /// power off, a USB bay that does neither, and the internal disk. The tests read the calls
    /// `safely_remove` makes, in order.
    mod drive_bus {
        use super::*;
        use std::sync::Mutex;

        use reprisebus::testbus::{Bus, bus};

        /// Each file system's object name, its drive, and its device.
        const VOLUMES: [(&str, &str, &str); 7] = [
            ("sdb1", "Stick", "/dev/sdb1"),
            ("sdb2", "Stick", "/dev/sdb2"),
            ("sr0", "Cd", "/dev/sr0"),
            ("sda2", "Ssd", "/dev/sda2"),
            ("dm_2d0", "Vault", "/dev/dm-0"),
            ("mmcblk0p1", "Reader", "/dev/mmcblk0p1"),
            ("sdd1", "Bay", "/dev/sdd1"),
        ];

        /// The drives, and whether each ejects and powers off.
        const DRIVES: [(&str, bool, bool); 6] = [
            ("Stick", true, true),
            ("Cd", true, true),
            ("Ssd", false, false),
            ("Vault", true, true),
            ("Reader", true, false),
            ("Bay", false, false),
        ];

        /// When a block with writes under way goes.
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Goes {
            Never,
            UnderItsWrites,
            AfterItsWrites,
            ByPowerOff,
        }

        #[derive(Default)]
        struct State {
            /// The file system a program holds open.
            busy: Option<&'static str>,
            /// The file system polkit refuses to unmount.
            /// The file system fstab mounts at /home.
            home: Option<&'static str>,
            /// The block in use as swap.
            swap: Option<&'static str>,
            /// Lock fails as it does with an LVM volume active inside.
            lock_fails: bool,
            /// PowerOff fails as it does with the device held open.
            power_off_fails: bool,
            /// PowerOff ends without an answer.
            power_off_silent: bool,
            /// The sysfs folder of a block with writes under way, and when it goes.
            block: Option<(PathBuf, Goes)>,
            calls: Vec<String>,
        }

        type Shared = Arc<Mutex<State>>;

        fn objects(st: &State) -> Objects {
            let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
            let mut m = Objects::new();
            for (name, ejects, powers_off) in DRIVES {
                let mut d =
                    drive("Vendor", name, name != "Ssd", if name == "Ssd" { "" } else { "usb" });
                let p = d.get_mut(DRIVE_IFACE).unwrap();
                p.insert("Optical".into(), b(name == "Cd"));
                p.insert("Ejectable".into(), b(ejects));
                p.insert("CanPowerOff".into(), b(powers_off));
                m.insert(path(&format!("{DR}/{name}")), d);
            }
            let mut sdc = block("/dev/sdc", &format!("{DR}/Vault"), "", "crypto_LUKS", false);
            sdc.insert("Size".into(), OwnedVariant::from(1u64 << 30));
            m.insert(
                path(&format!("{BD}/sdc")),
                HashMap::from([
                    (BLOCK_IFACE.to_string(), sdc),
                    (
                        ENCRYPTED_IFACE.to_string(),
                        props(vec![("CleartextDevice", o(&format!("{BD}/dm_2d0")))]),
                    ),
                ]),
            );
            for (name, disk, dev) in VOLUMES {
                let system = disk == "Ssd";
                let fs = if disk == "Cd" { "iso9660" } else { "vfat" };
                let at = match system {
                    true => "/".to_string(),
                    false => format!("/run/media/u/{name}"),
                };
                let mut blk = match disk {
                    "Vault" => {
                        let mut c = block(dev, "/", "", "ext4", false);
                        c.insert("CryptoBackingDevice".into(), o(&format!("{BD}/sdc")));
                        c
                    }
                    _ => block(dev, &format!("{DR}/{disk}"), "", fs, system),
                };
                if st.home == Some(name) {
                    blk.insert("Configuration".into(), fstab("/home"));
                }
                let mut ifaces = HashMap::from([
                    (BLOCK_IFACE.to_string(), blk),
                    (FILESYSTEM_IFACE.to_string(), props(vec![("MountPoints", aay(&[&at]))])),
                ]);
                if st.swap == Some(name) {
                    ifaces.remove(FILESYSTEM_IFACE);
                    ifaces.insert(SWAPSPACE_IFACE.into(), props(vec![("Active", b(true))]));
                }
                m.insert(path(&format!("{BD}/{name}")), ifaces);
            }
            m
        }

        struct ObjectManager(Shared);

        #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
        impl ObjectManager {
            fn get_managed_objects(&self) -> Objects {
                objects(&self.0.lock().unwrap())
            }
        }

        #[derive(Debug, zbus::DBusError)]
        #[zbus(prefix = "org.freedesktop.UDisks2.Error")]
        enum FakeError {
            #[zbus(error)]
            ZBus(zbus::Error),
            DeviceBusy(String),
            Failed(String),
            NotAuthorizedCanObtain(String),
        }

        struct Filesystem(Shared, &'static str);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Filesystem")]
        impl Filesystem {
            /// Refuses as UDisks2 does with a file open on the volume, and as polkit's "deny".
            fn unmount(&self, _options: HashMap<String, OwnedVariant>) -> Result<(), FakeError> {
                let mut st = self.0.lock().unwrap();
                if st.busy == Some(self.1) {
                    return Err(FakeError::DeviceBusy(format!(
                        "Error unmounting /dev/{}: target is busy",
                        self.1
                    )));
                }
                st.calls.push(format!("Unmount {}", self.1));
                if let Some((block, goes)) = &st.block {
                    std::thread::sleep(LOOK_EVERY * 3);
                    if *goes == Goes::AfterItsWrites {
                        block.file("inflight", "0 0");
                        std::thread::sleep(CUT_WITHIN + LOOK_EVERY * 3);
                    }
                    if matches!(goes, Goes::UnderItsWrites | Goes::AfterItsWrites) {
                        std::fs::remove_dir_all(block).unwrap();
                        st.block = None;
                    }
                }
                Ok(())
            }
        }

        struct Encrypted(Shared);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Encrypted")]
        impl Encrypted {
            fn lock(&self, _options: HashMap<String, OwnedVariant>) -> Result<(), FakeError> {
                let mut st = self.0.lock().unwrap();
                if st.lock_fails {
                    return Err(FakeError::Failed(
                        "Error locking /dev/dm-0: Device or resource busy".into(),
                    ));
                }
                st.calls.push("Lock sdc".into());
                Ok(())
            }
        }

        struct Drive(Shared, &'static str);

        #[zbus::interface(name = "org.freedesktop.UDisks2.Drive")]
        impl Drive {
            fn eject(&self, _options: HashMap<String, OwnedVariant>) {
                let mut st = self.0.lock().unwrap();
                st.calls.push(format!("Eject {}", self.1));
            }

            fn power_off(&self, _options: HashMap<String, OwnedVariant>) -> Result<(), FakeError> {
                let mut st = self.0.lock().unwrap();
                if st.power_off_silent {
                    let silent = zbus::fdo::Error::NoReply("no reply".into());
                    return Err(FakeError::ZBus(silent.into()));
                }
                if st.power_off_fails {
                    return Err(FakeError::Failed(
                        "Error opening /dev/sdb: Device or resource busy".into(),
                    ));
                }
                if let Some((block, Goes::ByPowerOff)) = &st.block {
                    std::fs::remove_dir_all(block).unwrap();
                    std::thread::sleep(LOOK_EVERY * 3);
                }
                st.calls.push(format!("PowerOff {}", self.1));
                Ok(())
            }
        }

        struct Fake {
            udisks: Udisks,
            state: Shared,
            /// The sysfs `udisks` reads holders from.
            sys: tempfile::TempDir,
            _service: zbus::Connection,
            _bus: Bus,
        }

        fn fake(state: State) -> Fake {
            let bus = bus();
            let state = Arc::new(Mutex::new(state));
            let service = zbus::block_on(async {
                let mut b = zbus::connection::Builder::address(bus.1.as_str())
                    .name(NAME)
                    .serve_at(ROOT, ObjectManager(state.clone()))
                    .serve_at(format!("{BD}/sdc"), Encrypted(state.clone()));
                for (name, _, _) in VOLUMES {
                    b = b.serve_at(format!("{BD}/{name}"), Filesystem(state.clone(), name));
                }
                for (disk, _, _) in DRIVES {
                    b = b.serve_at(format!("{DR}/{disk}"), Drive(state.clone(), disk));
                }
                b.build().await.expect("serve")
            });
            let client = zbus::block_on(async { reprisebus::testbus::connect(&bus.1).await });
            let sys = tempfile::tempdir().unwrap();
            let mut udisks = Udisks::on(client);
            udisks.sys = sys.path().to_path_buf();
            Fake { udisks, state, sys, _service: service, _bus: bus }
        }

        impl Fake {
            fn remove(&self, disk: &str) -> Result<(), Error> {
                let snap = self.udisks.snapshot().unwrap();
                self.udisks.safely_remove(&snap, &format!("{DR}/{disk}"))
            }

            fn calls(&self) -> Vec<String> {
                self.state.lock().unwrap().calls.clone()
            }

            /// Stacks kernel device `holder` on block device `name` in the fake sysfs.
            fn hold(&self, name: &str, holder: &str) {
                let dir = self.sys.path().join("class/block").join(name).join("holders");
                std::fs::create_dir_all(dir.join(holder)).unwrap();
            }
        }

        #[test]
        fn a_removed_drive_is_unmounted_then_powered_off_or_ejected_where_it_can_be() {
            for (drive, calls) in [
                ("Stick", &["Unmount sdb1", "Unmount sdb2", "PowerOff Stick"][..]),
                ("Cd", &["Unmount sr0", "Eject Cd"]),
                ("Vault", &["Unmount dm_2d0", "Lock sdc", "PowerOff Vault"]),
                ("Reader", &["Unmount mmcblk0p1", "Eject Reader"]),
                ("Bay", &["Unmount sdd1"]),
            ] {
                let f = fake(State::default());
                f.hold("sdc", "dm-0");
                f.remove(drive).expect("removed");
                assert_eq!(f.calls(), calls, "{drive}");
            }
        }

        #[test]
        fn a_killed_copy_that_landed_leaves_a_removed_stick_trusted() {
            let (f, t) = (fake(State::default()), tempfile::tempdir().unwrap());
            crate::ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
            let note = crate::ops::killed_job(t.path());
            let mut snap = f.udisks.snapshot().unwrap();
            mounted_at(&mut snap, "sdb1", t.path());
            f.udisks.safely_remove(&snap, &format!("{DR}/Stick")).expect("removed");
            crate::ops::FS_TYPE.set(None);
            assert!(note.symlink_metadata().is_err());
        }

        #[test]
        fn a_refused_lock_leaves_the_encrypted_stick_powered() {
            let f = fake(State { lock_fails: true, ..State::default() });
            let e = f.remove("Vault").expect_err("not locked");
            assert_eq!(e.message, "Error locking /dev/dm-0: Device or resource busy");
            assert_eq!(f.calls(), ["Unmount dm_2d0"]);
        }

        #[test]
        fn a_refused_power_off_is_an_error_rather_than_safe_to_remove() {
            let f = fake(State { power_off_fails: true, ..State::default() });
            let e = f.remove("Stick").expect_err("still held");
            assert_eq!(e.kind, ErrorKind::Other);
            assert_eq!(
                e.message,
                "Its volumes were unmounted, but the drive could not be stopped and may still be \
                 in use."
            );
            assert_eq!(f.calls(), ["Unmount sdb1", "Unmount sdb2"]);
        }

        #[test]
        fn only_a_stick_pulled_while_written_to_says_its_files_may_be_damaged() {
            const CUT: &str = "The drive was removed while data was still being written to it. \
                               Files on it may be incomplete or damaged.";
            const REFUSED: &str = "Its volumes were unmounted, but the drive could not be stopped \
                                   and may still be in use.";
            for (inflight, goes, says) in [
                ("0 2", Goes::UnderItsWrites, Some(CUT)),
                ("3 0", Goes::UnderItsWrites, Some(REFUSED)),
                ("0 2", Goes::AfterItsWrites, Some(REFUSED)),
                ("0 2", Goes::Never, Some(REFUSED)),
                ("0 2", Goes::ByPowerOff, None),
            ] {
                let f = fake(State { power_off_fails: says.is_some(), ..State::default() });
                let block = f.sys.folder("class/block/sdb1");
                block.file("inflight", inflight);
                f.state.lock().unwrap().block = Some((block, goes));
                let said = f.remove("Stick").err();
                let said = said.and_then(|e| eject_failed_text("Kingston", &e));
                assert_eq!(said.as_deref(), says, "{inflight} {goes:?}");
            }
        }

        #[test]
        fn a_power_off_without_an_answer_says_not_to_unplug_the_drive() {
            let f = fake(State { power_off_silent: true, ..State::default() });
            let e = f.remove("Stick").expect_err("no answer");
            assert_eq!(e.kind, ErrorKind::GaveUp);
            assert_eq!(
                eject_failed_text("Kingston", &e).as_deref(),
                Some(
                    "Its volumes were unmounted, but no answer came about stopping the drive, so \
                     data may still be written to it. Do not unplug it. Eject it again in a while."
                )
            );
        }

        #[test]
        fn a_fixed_drive_is_refused_before_any_call() {
            let f = fake(State::default());
            f.remove("Ssd").expect_err("not removable");
            f.remove("Gone").expect_err("unknown");
            assert!(f.calls().is_empty(), "{:?}", f.calls());
        }

        #[test]
        fn a_stick_holding_a_system_volume_is_refused_before_any_call() {
            let f = fake(State { home: Some("sdb2"), ..State::default() });
            let e = f.remove("Stick").expect_err("holds /home");
            assert_eq!(
                e.message,
                "This drive holds part of the system, so it cannot be removed safely."
            );
            assert!(f.calls().is_empty(), "{:?}", f.calls());
        }

        #[test]
        fn a_stick_with_swap_or_a_volume_stacked_on_it_is_refused_before_any_call() {
            const HELD: &str = "Part of this drive is in use as swap space or by an LVM or RAID \
                                volume, so it cannot be removed safely.";
            let f = fake(State { swap: Some("sdb2"), ..State::default() });
            assert_eq!(f.remove("Stick").expect_err("swap").message, HELD);
            f.state.lock().unwrap().swap = None;
            f.hold("sdb1", "dm-3");
            assert_eq!(f.remove("Stick").expect_err("an LVM volume").message, HELD);
            assert!(f.calls().is_empty(), "{:?}", f.calls());
        }

        #[test]
        fn a_busy_file_system_stops_the_removal_with_udisks_reason() {
            let f = fake(State { busy: Some("sdb2"), ..State::default() });
            let e = f.remove("Stick").expect_err("busy");
            assert_eq!(e.kind, ErrorKind::Busy);
            assert_eq!(e.message, "Error unmounting /dev/sdb2: target is busy");
            assert_eq!(e.came_off, ["Removable Disk"], "sdb1 came off first");
            assert_eq!(e.stuck.as_deref(), Some("Removable Disk"), "at sdb2");
            assert_eq!(f.calls(), ["Unmount sdb1"], "the stick stays powered");
        }

        #[test]
        fn a_busy_file_system_names_up_to_three_of_the_persons_programs_on_it() {
            let apps = crate::apps::user_applications_dir().unwrap();
            let calc = "[Desktop Entry]\nType=Application\nName=Calc One\nExec=calc\n";
            let entry = apps.file("held-calc.desktop", calc);
            let dir = |d: &Path| std::fs::canonicalize(d).unwrap();
            let (stick, empty) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let _open = std::fs::File::open(stick.file("sub/a.ods", "")).unwrap();
            let opened = dir(stick.path());
            let ran = dir(std::env::current_exe().unwrap().parent().unwrap());
            let worked_in = std::env::current_dir().unwrap();
            let mut f = fake(State { busy: Some("sdb2"), ..State::default() });
            for (on, units, by) in [
                (&opened, &["held\\x2dcalc-1"][..], "Calc One is using a file"),
                (&worked_in, &["held\\x2dcalc-1"], "Calc One is using a file"),
                (&ran, &["held\\x2dcalc-1"], "Calc One is using a file"),
                (&dir(empty.path()), &["held\\x2dcalc-1"], "a program is using a file"),
                (&opened, &["b-1", "a-1", "a-2"], "a and b are using files"),
                (&opened, &["a-1", "b-1", "c-1"], "a, b and c are using files"),
                (&opened, &["a-1", "b-1", "c-1", "d-1"], "a program is using a file"),
            ] {
                let slice = running(units);
                f.udisks.slice = slice.path().to_path_buf();
                let mut snap = f.udisks.snapshot().unwrap();
                mounted_at(&mut snap, "sdb2", on);
                let e = f.udisks.safely_remove(&snap, &format!("{DR}/Stick")).unwrap_err();
                let said = eject_failed_text("Kingston", &e).unwrap();
                let start = format!("'Removable Disk' is in use: {by} on it. Close any program");
                assert!(said.starts_with(&start), "{units:?} on {}: {said}", on.display());
            }
            std::fs::remove_file(entry).unwrap();
        }

        #[test]
        fn a_stick_that_a_sandbox_has_mounted_for_itself_is_refused_before_any_call() {
            use std::io::BufRead;
            use std::process::{Command, Stdio};
            let table = std::fs::read("/proc/self/mountinfo").unwrap();
            let root = places::mountinfo(&table).find(|m| m.point() == Path::new("/")).unwrap();
            let own = ["--tmpfs", "/run", "--ro-bind", "/", "/run/stick"];
            let sandbox = |args: &[&str]| {
                let mut c = Command::new("bwrap");
                c.args(["--unshare-user", "--dev-bind", "/", "/"]).args(args);
                c
            };
            if !sandbox(&own).arg("true").status().expect("bubblewrap").success() {
                return reprisebus::testbus::skipped("bubblewrap does not run here");
            }
            let mut f = fake(State::default());
            let slice = running(&["calc-1"]);
            f.udisks.slice = slice.path().to_path_buf();
            let mut snap = f.udisks.snapshot().unwrap();
            let sdb2 = format!("{BD}/sdb2");
            let stick = snap.volumes.iter_mut().find(|v| v.path == sdb2).unwrap();
            stick.device = root.source().into_string().unwrap();
            let held = "'Kingston' is in use: calc is using a file on it. Close any program or \
                        window using it, and then try again.";
            for (args, says) in [(&own[..], Some(held)), (&[], None)] {
                let mut child = sandbox(args)
                    .args(["sh", "-c", "echo $$; exec cat"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut pid = String::new();
                std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut pid).unwrap();
                slice.file("app-reprise-calc-1.scope/cgroup.procs", &pid);
                let removed = f.udisks.safely_remove(&snap, &format!("{DR}/Stick"));
                drop(child.stdin.take());
                child.wait().unwrap();
                let said = removed.err().and_then(|e| eject_failed_text("Kingston", &e));
                assert_eq!(said.as_deref(), says, "{args:?}");
                assert_eq!(f.calls().is_empty(), says.is_some(), "{args:?}");
            }
        }
    }
}
