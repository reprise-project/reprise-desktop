//! Whole disks: which block devices are disks (`/sys/block`) and their counters
//! (`/proc/diskstats`).

use std::collections::HashMap;
use std::path::Path;

/// Bytes per sector in `diskstats` and `size`, whatever the disk's own sector size.
pub const SECTOR: u64 = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    Nvme,
    #[default]
    Ssd,
    Hdd,
    /// A USB stick or card reader, which may report itself rotational.
    Removable,
    Sd,
    Emmc,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Disk {
    /// The kernel's name: `nvme0n1`, `sda`, `vda`.
    pub name: String,
    pub model: String,
    pub bytes: u64,
    pub kind: Kind,
    pub serial: Option<String>,
    pub wwn: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub read_sectors: u64,
    pub written_sectors: u64,
    /// Milliseconds with I/O in flight.
    pub busy_ms: u64,
    /// Reads and writes completed, and the milliseconds they took together.
    pub ios: u64,
    pub io_ms: u64,
}

/// Whether block device `name` is a whole disk: backed by a device (not a partition, mapper or
/// software RAM disk), holding something, and neither an optical drive nor an eMMC's boot or
/// replay-protected area.
pub fn whole(name: &str, has_device: bool, sectors: u64) -> bool {
    let emmc_area = name.starts_with("mmcblk") && (name.contains("boot") || name.ends_with("rpmb"));
    has_device
        && sectors > 0
        && !emmc_area
        && !["loop", "ram", "zram", "sr"]
            .iter()
            .any(|p| name.starts_with(p))
}

/// The whole disks under `root` (`/` on a live system), by name.
pub fn scan(root: &Path) -> Vec<Disk> {
    let block = root.join("sys/block");
    let Ok(dir) = std::fs::read_dir(&block) else {
        return Vec::new();
    };
    let mut out: Vec<Disk> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let at = block.join(&name);
            let sectors: u64 = read_trim(&at.join("size"))?.parse().ok()?;
            if !whole(&name, at.join("device").exists(), sectors) {
                return None;
            }
            let first = |files: &[&str], udev: &str| {
                (files.iter())
                    .find_map(|f| read_trim(&at.join(f)).filter(|s| !s.is_empty()))
                    .or_else(|| super::parts::udev_prop(root, &at, udev))
            };
            let model = first(&["device/model", "device/name"], "ID_MODEL").unwrap_or_default();
            let flag = |f: &str| read_trim(&at.join(f)).as_deref() == Some("1");
            let kind = if name.starts_with("nvme") || at.join("device/transport").exists() {
                Kind::Nvme
            } else if name.starts_with("mmcblk") {
                match read_trim(&at.join("device/type")).as_deref() {
                    Some("SD") => Kind::Sd,
                    _ => Kind::Emmc,
                }
            } else if flag("removable") {
                Kind::Removable
            } else if flag("queue/rotational") {
                Kind::Hdd
            } else {
                Kind::Ssd
            };
            Some(Disk {
                serial: first(&["device/serial"], "ID_SERIAL_SHORT"),
                wwn: first(&["wwid", "device/wwid"], "ID_WWN"),
                name,
                model,
                bytes: sectors * SECTOR,
                kind,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Every device's counters in `diskstats` text, by name.
pub fn parse_diskstats(s: &str) -> HashMap<String, Stat> {
    s.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = |i: usize| f.get(i)?.parse::<u64>().ok();
            Some((
                f.get(2)?.to_string(),
                Stat {
                    read_sectors: n(5)?,
                    written_sectors: n(9)?,
                    busy_ms: n(12)?,
                    ios: n(3)? + n(7)?,
                    io_ms: n(6)? + n(10)?,
                },
            ))
        })
        .collect()
}

pub fn read_stats(root: &Path) -> HashMap<String, Stat> {
    std::fs::read_to_string(root.join("proc/diskstats"))
        .map(|s| parse_diskstats(&s))
        .unwrap_or_default()
}

pub(crate) fn read_trim(p: &Path) -> Option<String> {
    Some(std::fs::read_to_string(p).ok()?.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diskstats_reads_sectors_and_busy_time_per_device() {
        let s = " 259       0 nvme0n1 4595064 261606 365914559 5687675 8882645 2974645 \
                 1151529675 38947798 0 3251644 44906566 0 0 0 0 109429 271092\n   \
                 8       1 sda1 41 0 3344 19 0 0 0 0 0 13 19\n";
        let got = parse_diskstats(s);
        assert_eq!(
            got["nvme0n1"],
            Stat {
                read_sectors: 365_914_559,
                written_sectors: 1_151_529_675,
                busy_ms: 3_251_644,
                ios: 4_595_064 + 8_882_645,
                io_ms: 5_687_675 + 38_947_798,
            }
        );
        assert_eq!(
            got["sda1"].read_sectors, 3344,
            "a kernel with fewer fields still reads"
        );
    }

    #[test]
    fn partitions_mappers_and_ram_disks_are_not_whole_disks() {
        let root = tempfile::tempdir().unwrap();
        let block = root.path().join("sys/block");
        let disk = |name: &str, device: bool, size: u64, model: Option<&str>| {
            let d = block.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("size"), format!("{size}\n")).unwrap();
            if device {
                std::fs::create_dir(d.join("device")).unwrap();
                if let Some(m) = model {
                    std::fs::write(d.join("device/model"), format!("{m}   \n")).unwrap();
                }
            }
        };
        disk(
            "nvme0n1",
            true,
            2_000_409_264,
            Some("SKHynix_HFS001TDE9X081N"),
        );
        disk("vda", true, 41_943_040, None);
        disk("sr0", true, 2_097_152, Some("QEMU DVD-ROM"));
        disk("dm-0", false, 1_996_178_030, None);
        disk("zram0", true, 57_088_000, None);
        disk("loop0", false, 100, None);
        disk("mmcblk0", true, 122_126_336, None);
        disk("mmcblk0boot0", true, 8192, None);
        let got = scan(root.path());
        let names: Vec<&str> = got.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            ["mmcblk0", "nvme0n1", "vda"],
            "optical drives and an eMMC's boot area are left out too"
        );
        assert_eq!(got[1].model, "SKHynix_HFS001TDE9X081N");
        assert_eq!(got[1].bytes, 2_000_409_264 * 512);
        assert_eq!(got[2].model, "", "no model file");
    }

    #[test]
    fn a_removable_or_mmc_disk_is_told_before_a_rotational_one() {
        let root = tempfile::tempdir().unwrap();
        let block = root.path().join("sys/block");
        let disk = |name: &str, files: &[(&str, &str)]| {
            let d = block.join(name);
            std::fs::create_dir_all(d.join("device")).unwrap();
            std::fs::create_dir_all(d.join("queue")).unwrap();
            std::fs::write(d.join("size"), "1000\n").unwrap();
            for (f, v) in files {
                std::fs::write(d.join(f), format!("{v}\n")).unwrap();
            }
        };
        disk("mmcblk0", &[("device/type", "MMC"), ("removable", "0")]);
        disk(
            "mmcblk1",
            &[("device/type", "SD"), ("queue/rotational", "1")],
        );
        disk("sda", &[("removable", "1"), ("queue/rotational", "1")]);
        disk("sdb", &[("removable", "0"), ("queue/rotational", "1")]);
        disk("sdc", &[("removable", "0"), ("queue/rotational", "0")]);
        let kinds: Vec<Kind> = scan(root.path()).into_iter().map(|d| d.kind).collect();
        assert_eq!(
            kinds,
            [Kind::Emmc, Kind::Sd, Kind::Removable, Kind::Hdd, Kind::Ssd]
        );
    }
}
