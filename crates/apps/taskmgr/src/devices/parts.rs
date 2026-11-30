//! A disk's partitions: their file systems, where they are mounted (through any LUKS or LVM
//! device on top) and how full each is.

use std::path::Path;

use super::disk::read_trim;

/// A mounted file system: the block device it is on (`nvme0n1p2`, `dm-0`), where, and its type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub block: String,
    pub target: String,
    pub fs: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Partition {
    /// `nvme0n1p2`.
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

/// The mounts in `/proc/self/mounts` text whose source is a block device under `root`'s `/dev`.
/// A source that is a link (`/dev/mapper/root`, `/dev/disk/by-uuid/...`) is named by its target.
pub fn parse_mounts(root: &Path, s: &str) -> Vec<Mount> {
    s.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (source, target, fs) = (f.next()?, f.next()?, f.next()?);
            let dev = source.strip_prefix("/dev/")?;
            let at = root.join("dev").join(dev);
            let block = match std::fs::read_link(&at) {
                Ok(to) => to.file_name()?.to_str()?.to_string(),
                Err(_) => Path::new(dev).file_name()?.to_str()?.to_string(),
            };
            Some(Mount {
                block,
                target: unescape(target),
                fs: fs.to_string(),
            })
        })
        .collect()
}

pub fn read_mounts(root: &Path) -> Vec<Mount> {
    std::fs::read_to_string(root.join("proc/self/mounts"))
        .map(|s| parse_mounts(root, &s))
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

/// `name` and every device stacked on it, through each one's `holders`.
fn stack(root: &Path, at: &Path, name: &str, out: &mut Vec<String>) {
    if out.iter().any(|n| n == name) || out.len() > 32 {
        return;
    }
    out.push(name.to_string());
    let Ok(dir) = std::fs::read_dir(at.join("holders")) else {
        return;
    };
    for e in dir.flatten() {
        if let Some(h) = e.file_name().to_str() {
            stack(root, &root.join("sys/block").join(h), h, out);
        }
    }
}

/// The mount points of block device `name` at `at`, or of anything stacked on it.
fn mounts_of<'a>(root: &Path, at: &Path, name: &str, mounts: &'a [Mount]) -> Vec<&'a Mount> {
    let mut names = Vec::new();
    stack(root, at, name, &mut names);
    mounts.iter().filter(|m| names.contains(&m.block)).collect()
}

/// Disk `disk`'s partitions under `root`, by name, with `mounts` placed on them. A disk with a
/// file system and no partition table is its own one partition.
pub fn scan(root: &Path, disk: &str, mounts: &[Mount]) -> Vec<Partition> {
    let at = root.join("sys/block").join(disk);
    let mut found: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(&at)
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().join("partition").exists())
                .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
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
            Partition {
                fs: (on.first().map(|m| m.fs.clone()))
                    .or_else(|| udev_prop(root, &p, "ID_FS_TYPE")),
                mounts: on.iter().map(|m| m.target.clone()).collect(),
                bytes: sectors * super::disk::SECTOR,
                name,
            }
        })
        .collect()
}

/// The used and whole bytes of the file system mounted at `target`, under `root`.
pub fn usage(root: &Path, target: &str) -> Option<(u64, u64)> {
    let p = root.join(target.trim_start_matches('/'));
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
