//! Whether a cache may hold what was made of a file: nothing of an encrypted drive goes to storage
//! that is not encrypted itself, where it could be read once the drive is locked.

use crate::places::{mount_by_id, mount_parent_by_id, mount_type_by_id};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::Metadata;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::sync::Mutex;

/// The file systems that show the files of an encrypted folder.
const ENCRYPTED_FS: [&str; 5] = [
    "fuse.gocryptfs",
    "fuse.cryfs",
    "fuse.encfs",
    "fuse.securefs",
    "ecryptfs",
];

/// How many devices a device may be stacked on, each on the next, for the search of an encrypted
/// one among them.
const STACK_MAX: usize = 8;

/// How many mounts' answers are remembered.
const HELD_MAX: usize = 256;

/// Whether a cache in `cache_root` may hold something made of the file at `path`, which `meta`
/// describes. Not when the file, or the link `path` is, lies on an encrypted drive or came out of
/// an archive on one, unless the cache is on one too; and not when the file at `path` is another one by now or its mount is gone.
pub fn may_keep(path: &Path, meta: &Metadata, cache_root: &Path) -> bool {
    let same = |now: Metadata| (now.dev(), now.ino()) == (meta.dev(), meta.ino());
    if !std::fs::metadata(path).is_ok_and(same) {
        return false;
    }
    let (Some(link), Some(file)) = (
        crate::ops::mount_of(path, false),
        crate::ops::mount_of(path, true),
    ) else {
        return false;
    };
    let of = |mount| match crate::archive::off_locked_drive(path) {
        true => Some(true),
        false => encrypted(mount),
    };
    keeps([of(link), of(file)], || {
        // The cache's folder may not be made yet.
        let on = |dir| crate::ops::mount_of(dir, true);
        let cache = cache_root.ancestors().find_map(on)?;
        Some(encrypted(cache)? || goes_first(&mounts()?, cache.id, [link, file]))
    })
}

fn mounts() -> Option<Vec<u8>> {
    std::fs::read("/proc/self/mountinfo").ok()
}

/// Whether mount `cache` is a tmpfs on the mount that all of `files` are on, per the mount table
/// `info`: a drive cannot be locked before what is mounted on it goes, and a tmpfs goes with all it
/// holds. Any other tmpfs (`/tmp`) is still there, and readable, once the drive is locked. So is
/// this one once an encrypted folder is, which takes no mount away.
fn goes_first(info: &[u8], cache: u64, files: [MountOf; 2]) -> bool {
    mount_type_by_id(info, cache).is_some_and(|(fs, _)| fs == "tmpfs")
        && mount_parent_by_id(info, cache)
            .is_some_and(|on| files.iter().all(|f| f.id == on && !f.encrypted))
}

/// Whether what is made of a file on mounts of which `file` says whether each is encrypted may go
/// to a cache on one that `cache` tells of; None is a mount nothing is known of.
fn keeps(file: [Option<bool>; 2], cache: impl FnOnce() -> Option<bool>) -> bool {
    file == [Some(false); 2] || cache() == Some(true)
}

/// The mount a path is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MountOf {
    /// Its id in mountinfo, which a later mount may get again.
    pub id: u64,
    /// The id no other mount gets, from a kernel that has them (6.8).
    pub unique: Option<u64>,
    /// Whether the file itself is encrypted, by its file system (fscrypt).
    pub encrypted: bool,
}

/// Whether the file `mount` was asked for is encrypted, or its mount shows the files of something
/// that is, remembered per mount; None when the mount table does not list it.
fn encrypted(mount: MountOf) -> Option<bool> {
    if mount.encrypted {
        return Some(true);
    }
    static HELD: Mutex<Option<HashMap<u64, bool>>> = Mutex::new(None);
    let held = |unique| {
        let held = reprisebus::mutex::lock(&HELD);
        held.as_ref().and_then(|h| h.get(&unique).copied())
    };
    if let Some(answer) = mount.unique.and_then(held) {
        return Some(answer);
    }
    let host = Host {
        info: &mounts()?,
        devices: Path::new("/sys/dev/block"),
        number: &device_number,
        mount_of: &|path| crate::ops::mount_of(path, true),
    };
    let answer = host.mount(mount.id, STACK_MAX)?;
    if let Some(unique) = mount.unique {
        let mut held = reprisebus::mutex::lock(&HELD);
        let held = held.get_or_insert_default();
        if held.len() >= HELD_MAX {
            held.clear();
        }
        held.insert(unique, answer);
    }
    Some(answer)
}

fn device_number(source: &str) -> Option<u64> {
    let meta = std::fs::metadata(source).ok()?;
    meta.file_type().is_block_device().then(|| meta.rdev())
}

/// Where [`encrypted`] looks a mount up.
struct Host<'a> {
    /// The mount table.
    info: &'a [u8],
    /// Sysfs's folder of the block devices by number.
    devices: &'a Path,
    /// The number of a device file.
    number: &'a dyn Fn(&str) -> Option<u64>,
    /// The mount a disk image is on; None when it is gone.
    mount_of: &'a dyn Fn(&Path) -> Option<MountOf>,
}

impl Host<'_> {
    /// [`encrypted`] for the mount with id `id`, looking through `depth` devices.
    fn mount(&self, id: u64, depth: usize) -> Option<bool> {
        let (fs, source) = mount_type_by_id(self.info, id)?;
        if ENCRYPTED_FS.contains(&fs.as_str()) {
            return Some(true);
        }
        if !source.starts_with('/') {
            return Some(false);
        }
        // The table's own number is the file system's, which on btrfs is no device's.
        let device = match (self.number)(&source) {
            Some(device) => device,
            None => mount_by_id(self.info, id)?.0,
        };
        let (major, minor) = (libc::major(device), libc::minor(device));
        let device = self.devices.join(format!("{major}:{minor}"));
        Some(self.on_crypt(&device, depth))
    }

    /// Whether the block device whose sysfs folder is `device` is an unlocked container, or is
    /// stacked on one within `depth` devices (LVM on LUKS, a disk image on an encrypted drive).
    fn on_crypt(&self, device: &Path, depth: usize) -> bool {
        if device.join("partition").exists() {
            // The kernel follows the link `device` is before the `..`: the whole disk's folder.
            return self.on_crypt(&device.join(".."), depth);
        }
        let read = |file| std::fs::read(device.join(file)).unwrap_or_default();
        // A VeraCrypt volume has no such uuid. With a cipher the kernel lacks it is a loop device
        // on a file of VeraCrypt's own file system.
        let vera = b"/.veracrypt_aux_mnt";
        let image = read("loop/backing_file");
        if read("dm/uuid").starts_with(b"CRYPT-")
            || read("dm/name").starts_with(b"veracrypt")
            || image.windows(vera.len()).any(|w| w == vera)
        {
            return true;
        }
        if depth == 0 {
            return false;
        }
        let image = image.strip_suffix(b"\n").unwrap_or(&image);
        if !image.is_empty() && self.image_on_crypt(Path::new(OsStr::from_bytes(image)), depth - 1)
        {
            return true;
        }
        let below = std::fs::read_dir(device.join("slaves"));
        (below.into_iter().flatten().flatten()).any(|slave| self.on_crypt(&slave.path(), depth - 1))
    }

    /// Whether the disk image `image` is encrypted or lies on something that is. One that is gone,
    /// or on a mount nothing is known of, counts as encrypted.
    fn image_on_crypt(&self, image: &Path, depth: usize) -> bool {
        (self.mount_of)(image)
            .is_none_or(|on| on.encrypted || self.mount(on.id, depth).unwrap_or(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &[u8] = b"\
22 1 0:25 /@home /home rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw,subvol=/@home\n\
23 22 8:17 / /run/media/u/STICK rw shared:2 - vfat /dev/sdb1 rw\n\
24 22 0:51 / /run/media/u/VAULT rw shared:3 - btrfs /dev/mapper/luks-1 rw\n\
25 22 253:2 / /mnt/lvm rw - ext4 /dev/mapper/vg-data rw\n\
26 22 253:3 / /mnt/plainlvm rw - ext4 /dev/mapper/vg-plain rw\n\
27 22 0:60 / /home/u/Vault rw - fuse.gocryptfs /home/u/.vault rw\n\
28 22 0:61 / /tmp rw - tmpfs tmpfs rw\n\
29 22 253:1 / /mnt/gone rw - ext4 /dev/mapper/renamed rw\n\
31 22 253:4 / /mnt/veracrypt1 rw - fuseblk /dev/mapper/veracrypt1 rw\n\
32 22 7:1 / /mnt/veracrypt2 rw - vfat /dev/loop1 rw\n\
33 22 7:2 / /run/media/u/iso ro - iso9660 /dev/loop2 ro\n\
34 22 0:62 / /home/u/.cache rw - tmpfs tmpfs rw\n\
35 24 0:63 / /run/media/u/VAULT/.cache rw - tmpfs tmpfs rw\n\
36 22 7:3 / /run/media/u/inluks ro - iso9660 /dev/loop3 ro\n\
37 22 259:9 / /run/media/u/part rw - ext4 /dev/loop3p1 rw\n\
38 22 7:4 / /run/media/u/infolder ro - iso9660 /dev/loop4 ro\n\
39 22 7:5 / /run/media/u/gone ro - iso9660 /dev/loop5 ro\n\
40 22 7:6 / /run/media/u/fscrypt ro - iso9660 /dev/loop6 ro\n\
41 22 7:7 / /run/media/u/inimage ro - iso9660 /dev/loop7 ro\n\
42 22 7:8 / /run/media/u/inplain ro - iso9660 /dev/loop8 ro\n";

    /// Whether each mount of [`INFO`] is encrypted. Devices are given with their dm name and uuid.
    fn told(id: u64) -> Option<bool> {
        let sys = tempfile::tempdir().unwrap();
        let device = |number: &str, dm: Option<(&str, &str)>, on: &[&str]| {
            let dir = sys.path().join(number);
            std::fs::create_dir_all(dir.join("slaves")).unwrap();
            if let Some((name, uuid)) = dm {
                std::fs::create_dir(dir.join("dm")).unwrap();
                std::fs::write(dir.join("dm/name"), format!("{name}\n")).unwrap();
                std::fs::write(dir.join("dm/uuid"), format!("{uuid}\n")).unwrap();
            }
            for below in on {
                let link = dir.join("slaves").join(below);
                std::os::unix::fs::symlink(sys.path().join(below), link).unwrap();
            }
        };
        device("8:17", None, &[]);
        device("259:2", None, &[]);
        device(
            "253:1",
            Some(("luks-1", "CRYPT-LUKS2-0123-luks-1")),
            &["8:17"],
        );
        device("253:2", Some(("vg-data", "LVM-abc")), &["253:1"]);
        device("253:3", Some(("vg-plain", "LVM-def")), &["259:2"]);
        device("253:4", Some(("veracrypt1", "")), &["8:17"]);
        for (number, file) in [
            ("7:1", "/tmp/.veracrypt_aux_mnt1/volume"),
            ("7:2", "/home/u/disc.iso"),
            ("7:3", "/run/media/u/VAULT/disc.iso"),
            ("7:4", "/home/u/Vault/disc.iso"),
            ("7:5", "/home/u/disc.iso (deleted)"),
            ("7:6", "/home/u/private/disc.iso"),
            ("7:7", "/run/media/u/inluks/inner.iso"),
            ("7:8", "/run/media/u/iso/inner.iso"),
        ] {
            device(number, None, &[]);
            std::fs::create_dir(sys.path().join(number).join("loop")).unwrap();
            let backing = sys.path().join(number).join("loop/backing_file");
            std::fs::write(backing, format!("{file}\n")).unwrap();
        }
        let part = sys.path().join("7:3/loop3p1");
        std::fs::create_dir(&part).unwrap();
        std::fs::write(part.join("partition"), "1\n").unwrap();
        std::os::unix::fs::symlink(&part, sys.path().join("259:9")).unwrap();
        let mount_of = |image: &Path| {
            let (id, encrypted) = match image.to_str().unwrap() {
                "/home/u/disc.iso" => (22, false),
                "/home/u/private/disc.iso" => (22, true),
                "/home/u/Vault/disc.iso" => (27, false),
                "/run/media/u/VAULT/disc.iso" => (24, false),
                "/run/media/u/inluks/inner.iso" => (36, false),
                "/run/media/u/iso/inner.iso" => (33, false),
                _ => return None,
            };
            Some(MountOf {
                id,
                unique: None,
                encrypted,
            })
        };
        let number = |source: &str| {
            let (major, minor) = match source {
                "/dev/nvme0n1p2" => (259, 2),
                "/dev/sdb1" => (8, 17),
                "/dev/mapper/luks-1" => (253, 1),
                "/dev/mapper/vg-data" => (253, 2),
                "/dev/mapper/vg-plain" => (253, 3),
                "/dev/mapper/veracrypt1" => (253, 4),
                "/dev/loop1" => (7, 1),
                "/dev/loop2" => (7, 2),
                "/dev/loop3p1" => (259, 9),
                _ => return None,
            };
            Some(libc::makedev(major, minor))
        };
        let host = Host {
            info: INFO,
            devices: sys.path(),
            number: &number,
            mount_of: &mount_of,
        };
        host.mount(id, STACK_MAX)
    }

    #[test]
    fn luks_lvm_on_luks_and_an_encrypted_folder_are_encrypted_and_plain_drives_are_not() {
        assert_eq!(told(22), Some(false), "a btrfs home on a plain disk");
        assert_eq!(told(23), Some(false), "a plain stick");
        assert_eq!(
            told(24),
            Some(true),
            "btrfs on LUKS, whose table number is no device's"
        );
        assert_eq!(told(25), Some(true), "LVM on LUKS");
        assert_eq!(told(26), Some(false), "LVM on a plain disk");
        assert_eq!(told(27), Some(true), "gocryptfs");
        assert_eq!(told(28), Some(false), "tmpfs");
        assert_eq!(told(29), Some(true), "a device file that is gone");
        assert_eq!(told(30), None, "a mount the table does not list");
    }

    #[test]
    fn a_veracrypt_volume_is_encrypted_with_the_kernel_s_cipher_and_with_its_own() {
        assert_eq!(told(31), Some(true), "a device of that name without a uuid");
        assert_eq!(
            told(32),
            Some(true),
            "a loop device on the file it decrypts into"
        );
    }

    #[test]
    fn a_disk_image_is_as_encrypted_as_what_it_lies_on() {
        assert_eq!(told(33), Some(false), "on a plain disk");
        assert_eq!(told(42), Some(false), "in an image on a plain disk");
        assert_eq!(told(36), Some(true), "on LUKS");
        assert_eq!(told(37), Some(true), "a partition of an image on LUKS");
        assert_eq!(told(38), Some(true), "in a gocryptfs folder");
        assert_eq!(told(40), Some(true), "in a folder its file system encrypts");
        assert_eq!(told(41), Some(true), "in an image on LUKS");
        assert_eq!(told(39), Some(true), "one that is gone");
    }

    #[test]
    fn nothing_of_an_encrypted_drive_goes_to_a_plain_cache() {
        const HOME: u64 = 22;
        let keep = |file, cache| keeps([told(HOME), told(file)], || told(cache));
        assert!(keep(HOME, HOME), "one device");
        assert!(keep(23, HOME), "a plain stick");
        for file in [24, 25, 27] {
            assert!(!keep(file, HOME), "{file}");
            assert!(keep(file, 24), "{file}, with the cache on LUKS");
        }
        assert!(!keep(30, HOME), "a mount that is gone");
        let link = keeps([told(24), told(HOME)], || told(HOME));
        assert!(!link, "a link on the encrypted drive names it");
    }

    #[test]
    fn a_tmpfs_on_the_file_s_own_drive_takes_what_goes_before_the_drive_is_locked() {
        const VAULT: u64 = 24;
        let on = |id| MountOf {
            id,
            unique: None,
            encrypted: false,
        };
        assert!(goes_first(INFO, 35, [on(VAULT); 2]));
        assert!(!goes_first(INFO, 34, [on(VAULT); 2]), "a tmpfs elsewhere");
        assert!(!goes_first(INFO, 35, [on(VAULT), on(25)]), "another drive");
        assert!(!goes_first(INFO, 25, [on(22); 2]), "a disk");
        let own = MountOf {
            encrypted: true,
            ..on(VAULT)
        };
        assert!(!goes_first(INFO, 35, [own; 2]), "an encrypted folder");
    }

    #[test]
    fn a_file_its_file_system_encrypts_is_encrypted_on_any_mount() {
        let file = MountOf {
            id: u64::MAX,
            unique: None,
            encrypted: true,
        };
        assert_eq!(encrypted(file), Some(true));
        let plain = MountOf {
            encrypted: false,
            ..file
        };
        assert_eq!(encrypted(plain), None);
    }

    #[test]
    fn a_file_of_the_cache_s_own_mount_is_kept_while_it_is_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let meta = std::fs::metadata(&a).unwrap();
        let cache = dir.path().join("cache/thumbnails");
        assert!(may_keep(&a, &meta, &cache));
        std::fs::rename(&b, &a).unwrap();
        assert!(!may_keep(&a, &meta, &cache), "another file took the name");
        std::fs::remove_file(&a).unwrap();
        assert!(!may_keep(&a, &meta, &cache));
    }
}
