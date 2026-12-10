//! A disk's partitions: their file systems, where they are mounted (through any LUKS or LVM
//! device on top) and how full each is.

use std::path::{Path, PathBuf};

use super::read_trim;

/// A mounted file system: the block device it is on (`nvme0n1p2`, `dm-0`), where, and its type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub block: String,
    pub target: String,
    pub fs: String,
    /// The block device's number, "259:2", which `target` reports while the mount stands. None
    /// for btrfs, whose files report an anonymous one.
    pub dev: Option<String>,
    /// Mounted on demand through an autofs mount at the same place or above it (an ESP or `/boot`
    /// behind a systemd automount, a stick under an indirect map), which every path walk through
    /// it keeps from idling out. Its usage is read when it shows up mounted, and again only after
    /// a failed read (`AutoUsage`).
    pub automount: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Partition {
    pub name: String,
    pub bytes: u64,
    /// The file system mounted from it, else the one udev found on it.
    pub fs: Option<String>,
    /// Every mount point of it or of a device on top of it, in mount order.
    pub mounts: Vec<String>,
}

/// A mount table's escapes undone: `\040` is a space.
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let oct = rest
            .get(i + 1..i + 4)
            .and_then(|o| u8::from_str_radix(o, 8).ok());
        match oct {
            Some(b) => {
                out.push(b as char);
                rest = &rest[i + 4..];
            }
            None => {
                out.push('\\');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `M:m`, as sysfs writes a device number.
fn dev_text(dev: u64) -> String {
    format!("{}:{}", libc::major(dev), libc::minor(dev))
}

fn dev_of(p: &Path) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::dev(
        &std::fs::metadata(p).ok()?,
    ))
}

/// The block device numbered `dev` under `root`, by name.
fn block_of_dev(root: &Path, dev: &str) -> Option<String> {
    let to = std::fs::read_link(root.join("sys/dev/block").join(dev)).ok()?;
    Some(to.file_name()?.to_str()?.to_string())
}

/// The mounts in `/proc/self/mounts` text whose source is a block device under `root`'s `/dev`.
/// A source that is a link (`/dev/mapper/root`, `/dev/disk/by-uuid/...`) is named by its target.
/// One with no block device of its name (`/dev/root` without an initramfs) is named by the
/// device number its mount point reports.
pub fn parse_mounts(root: &Path, s: &str) -> Vec<Mount> {
    let fields = |l: &str| {
        let mut f = l.split_whitespace();
        Some((
            f.next()?.to_string(),
            unescape(f.next()?),
            f.next()?.to_string(),
        ))
    };
    let autofs: Vec<String> = (s.lines().filter_map(fields))
        .filter(|(_, _, fs)| fs == "autofs")
        .map(|(_, target, _)| target)
        .collect();
    s.lines()
        .filter_map(|l| {
            let (source, target, fs) = fields(l)?;
            let fs = fs.as_str();
            let dev = source.strip_prefix("/dev/")?;
            let automount = autofs.iter().any(|a| Path::new(&target).starts_with(a));
            let at = root.join("dev").join(dev);
            let mut block = match std::fs::read_link(&at) {
                Ok(to) => to.file_name()?.to_str()?.to_string(),
                Err(_) => Path::new(dev).file_name()?.to_str()?.to_string(),
            };
            let btrfs = fs == "btrfs";
            let class = root.join("sys/class/block");
            if !btrfs && !automount && !fs.starts_with("fuse") && !class.join(&block).exists() {
                let at = root.join(target.trim_start_matches('/'));
                if let Some(b) = dev_of(&at).and_then(|d| block_of_dev(root, &dev_text(d))) {
                    block = b;
                }
            }
            let dev = (!btrfs)
                .then(|| read_trim(&class.join(&block).join("dev")))
                .flatten();
            Some(Mount {
                block,
                target,
                fs: fs.to_string(),
                dev,
                automount,
            })
        })
        .collect()
}

/// The mounts `root`'s `/proc/self/mounts` lists; a mount point named outside UTF-8 holds U+FFFD.
pub fn read_mounts(root: &Path) -> Vec<Mount> {
    std::fs::read(root.join("proc/self/mounts"))
        .map(|b| parse_mounts(root, &String::from_utf8_lossy(&b)))
        .unwrap_or_default()
}

/// A udev property of block device `at` (its sysfs directory), from its database entry.
pub fn udev_prop(root: &Path, at: &Path, key: &str) -> Option<String> {
    let dev = read_trim(&at.join("dev"))?;
    let db = std::fs::read_to_string(root.join(format!("run/udev/data/b{dev}"))).ok()?;
    db.lines()
        .filter_map(|l| l.strip_prefix("E:")?.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_string())
        .filter(|v| !v.is_empty())
}

/// `name` and every device stacked on it, through each one's `holders` and a holder's own
/// partitions (a partitioned md array on whole disks).
fn stack(root: &Path, at: &Path, name: &str, out: &mut Vec<String>) {
    if out.iter().any(|n| n == name) || out.len() > 32 {
        return;
    }
    out.push(name.to_string());
    for (n, p) in partitions(at) {
        stack(root, &p, &n, out);
    }
    let Ok(dir) = std::fs::read_dir(at.join("holders")) else {
        return;
    };
    for e in dir.flatten() {
        if let Some(h) = e.file_name().to_str() {
            stack(root, &root.join("sys/block").join(h), h, out);
        }
    }
}

fn partitions(at: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(at)
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().join("partition").exists())
                .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// The mounts of block device `name` at `at`, or of anything stacked on it.
fn mounts_of(root: &Path, at: &Path, name: &str, mounts: &[Mount]) -> Vec<Mount> {
    let mut names = Vec::new();
    stack(root, at, name, &mut names);
    (mounts.iter())
        .filter(|m| names.contains(&m.block))
        .cloned()
        .collect()
}

/// Disk `disk`'s partitions under `root`, by name, each with the mounts of `mounts` on it. A
/// disk with a file system and no partition table is its own one partition.
pub fn scan(root: &Path, disk: &str, mounts: &[Mount]) -> Vec<(Partition, Vec<Mount>)> {
    let at = root.join("sys/block").join(disk);
    let mut found = partitions(&at);
    if found.is_empty() && !mounts_of(root, &at, disk, mounts).is_empty() {
        found.push((disk.to_string(), at.clone()));
    }
    found
        .into_iter()
        .map(|(name, p)| {
            let on = mounts_of(root, &p, &name, mounts);
            let sectors: u64 = read_trim(&p.join("size"))
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let part = Partition {
                fs: (on.first().map(|m| m.fs.clone()))
                    .or_else(|| udev_prop(root, &p, "ID_FS_TYPE")),
                mounts: on.iter().map(|m| m.target.clone()).collect(),
                bytes: sectors * super::disk::SECTOR,
                name,
            };
            (part, on)
        })
        .collect()
}

/// The used and whole bytes of the file systems in `on` together, through `stat`: once per
/// block device, at its first mount that answers (btrfs subvolumes share one file system). FUSE
/// is left out, as `statvfs` waits on its daemon.
pub fn usage_of(on: &[Mount], stat: impl Fn(&Mount) -> Option<(u64, u64)>) -> Option<(u64, u64)> {
    let mut seen: Vec<&str> = Vec::new();
    let mut sum = None;
    for m in on.iter().filter(|m| !m.fs.starts_with("fuse")) {
        if seen.contains(&m.block.as_str()) {
            continue;
        }
        if let Some((u, t)) = stat(m) {
            seen.push(&m.block);
            let (u0, t0) = sum.unwrap_or((0, 0));
            sum = Some((u0 + u, t0 + t));
        }
    }
    sum
}

/// The used and whole bytes of the file system of `m` under `root`, None once its mount point
/// reports another device, or for btrfs the device of the directory it is in (unmounted since
/// the mount table was read).
pub fn usage(root: &Path, m: &Mount) -> Option<(u64, u64)> {
    let p = root.join(m.target.trim_start_matches('/'));
    match &m.dev {
        Some(dev) if dev_of(&p).map(dev_text).as_ref() != Some(dev) => return None,
        None if m.fs == "btrfs" && m.target != "/" && dev_of(&p) == p.parent().and_then(dev_of) => {
            return None;
        }
        _ => {}
    }
    let c = std::ffi::CString::new(p.into_os_string().into_encoded_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: c is a NUL-terminated path and st is valid for statvfs to write.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so it filled st.
    let st = unsafe { st.assume_init() };
    let frag = st.f_frsize;
    let total = st.f_blocks * frag;
    let free = st.f_bfree * frag;
    (total > 0).then(|| (total.saturating_sub(free), total))
}
