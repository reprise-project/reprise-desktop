//! Whole disks: which block devices are disks (`/sys/block`) and their counters
//! (`/proc/diskstats`).

use std::collections::HashMap;
use std::path::Path;

use super::{pcie, read_trim};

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
    pub link: Option<Link>,
    pub bottleneck: Option<Bottleneck>,
}

/// The bus link a disk runs at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// An NVMe drive's PCIe link now, and the most the drive supports.
    Pcie {
        now: pcie::Link,
        max: Option<pcie::Link>,
    },
    /// A SATA port's rate in Mb/s.
    Sata(u32),
    /// A USB device's speed in Mb/s.
    Usb(u32),
}

/// How the bus holds a drive back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bottleneck {
    /// The PCIe link trained to fewer lanes than both the drive and its slot support.
    Lanes { now: u32, of: u32 },
    /// The slot's PCIe link supports less than the drive's.
    Slot { slot: pcie::Link, drive: pcie::Link },
    /// A USB 3 drive running at USB 2 speed or slower.
    Usb2,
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

/// The whole disks under `root` (`/` on a live system), by name; `guest` when it is a virtual
/// machine.
pub fn scan(root: &Path, guest: bool) -> Vec<Disk> {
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
            let (link, bottleneck) = bus_link(root, &at, guest);
            Some(Disk {
                link,
                bottleneck,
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

/// The link block device `at` runs at: its NVMe controller's PCIe link, its SATA port's rate,
/// or its USB device's speed; none on other buses (virtio, SD, eMMC, NVMe over a network). A
/// `guest`'s PCIe links are its hypervisor's virtual ones, so they warn of nothing.
fn bus_link(root: &Path, at: &Path, guest: bool) -> (Option<Link>, Option<Bottleneck>) {
    if let Some(ctrl) = nvme_controller(at) {
        if read_trim(&ctrl.join("transport")).as_deref() != Some("pcie") {
            return (None, None);
        }
        let pci = ctrl.join("device");
        let Some(now) = pcie::current(&pci) else {
            return (None, None);
        };
        let max = pcie::max(&pci);
        let slot = (std::fs::canonicalize(&pci).ok()).and_then(|p| pcie::max(p.parent()?));
        let warn = (!guest).then(|| pcie_bottleneck(now, max, slot)).flatten();
        return (Some(Link::Pcie { now, max }), warn);
    }
    let Ok(dev) = std::fs::canonicalize(at) else {
        return (None, None);
    };
    let names: Vec<&str> = dev.iter().filter_map(|c| c.to_str()).collect();
    let port = (names.iter().enumerate()).find_map(|(i, c)| {
        Some((
            i,
            c.strip_prefix("ata").filter(|n| n.parse::<u32>().is_ok())?,
        ))
    });
    if let Some((i, n)) = port {
        return (sata_link(root, n, &names[i..]).map(Link::Sata), None);
    }
    let top = root.join("sys/devices");
    let top = std::fs::canonicalize(&top).unwrap_or(top);
    let usb = (dev.ancestors().take_while(|p| p.starts_with(&top)))
        .find(|p| p.join("speed").is_file() && p.join("version").is_file());
    let Some(usb) = usb else {
        return (None, None);
    };
    let Some(mbps) = read_trim(&usb.join("speed")).and_then(|s| s.parse::<u32>().ok()) else {
        return (None, None);
    };
    let version = read_trim(&usb.join("version")).unwrap_or_default();
    let major = version
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok());
    let usb3 = major.is_some_and(|m| m >= 3)
        || (version == "2.10"
            && std::fs::read(usb.join("bos_descriptors")).is_ok_and(|b| superspeed_capable(&b)));
    let slow = usb3 && mbps <= 480;
    (Some(Link::Usb(mbps)), slow.then_some(Bottleneck::Usb2))
}

/// The rate in Mb/s of SATA port `ataN`'s link, `below` being the path from `ataN` down: the
/// drive's own link `linkN.P` behind a port multiplier, the SCSI channel `P` in `H:C:T:L`.
fn sata_link(root: &Path, n: &str, below: &[&str]) -> Option<u32> {
    let class = root.join("sys/class/ata_link");
    let channel = (below.iter())
        .map(|c| c.split(':').collect::<Vec<_>>())
        .find(|f| f.len() == 4 && f.iter().all(|x| x.parse::<u32>().is_ok()))
        .map(|f| f[1]);
    let link = (channel.map(|c| class.join(format!("link{n}.{c}"))))
        .filter(|l| l.is_dir())
        .unwrap_or_else(|| class.join(format!("link{n}")));
    let gbps: f64 = read_trim(&link.join("sata_spd"))?
        .strip_suffix(" Gbps")?
        .parse()
        .ok()?;
    Some((gbps * 1000.0).round() as u32)
}

/// Whether a BOS descriptor set, as `bos_descriptors` holds it, lists the SuperSpeed USB device
/// capability: a USB 3 device on a USB 2 link reports version 2.10 and keeps that capability.
fn superspeed_capable(bos: &[u8]) -> bool {
    const BOS: u8 = 0x0f;
    const DEVICE_CAPABILITY: u8 = 0x10;
    const SUPERSPEED: u8 = 0x03;
    if bos.len() < 5 || bos[1] != BOS {
        return false;
    }
    let end = usize::from(u16::from_le_bytes([bos[2], bos[3]])).min(bos.len());
    let mut at = usize::from(bos[0]);
    while at + 3 <= end {
        let len = usize::from(bos[at]);
        if len < 3 {
            return false;
        }
        if bos[at + 1] == DEVICE_CAPABILITY && bos[at + 2] == SUPERSPEED {
            return true;
        }
        at += len;
    }
    false
}

/// The NVMe controller behind block device `at`: its `device`, or under native multipath, where
/// `device` is the subsystem, the lowest-numbered controller in it.
fn nvme_controller(at: &Path) -> Option<std::path::PathBuf> {
    let dev = at.join("device");
    if dev.join("transport").is_file() {
        return Some(dev);
    }
    let number = |p: &Path| {
        p.file_name()?
            .to_str()?
            .strip_prefix("nvme")?
            .parse::<u32>()
            .ok()
    };
    (std::fs::read_dir(&dev).ok()?.flatten())
        .map(|e| e.path())
        .filter(|p| p.join("transport").is_file())
        .filter_map(|p| Some((number(&p)?, p)))
        .min_by_key(|(n, _)| *n)
        .map(|(_, p)| p)
}

/// How a PCIe link running at `now` holds back a drive supporting `drive` in the slot it sits in
/// supporting `slot` (the slot alone, not the links above it). A link running slower on every
/// lane it should have is left alone: a drive may drop its link speed while idle.
fn pcie_bottleneck(
    now: pcie::Link,
    drive: Option<pcie::Link>,
    slot: Option<pcie::Link>,
) -> Option<Bottleneck> {
    let drive = drive?;
    let of = slot.map_or(drive.1, |s| s.1.min(drive.1));
    if now.1 < of {
        return Some(Bottleneck::Lanes { now: now.1, of });
    }
    let slot = slot?;
    (slot.0 < drive.0 || slot.1 < drive.1).then_some(Bottleneck::Slot { slot, drive })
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
        let got = scan(root.path(), false);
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
        let kinds: Vec<Kind> = scan(root.path(), false)
            .into_iter()
            .map(|d| d.kind)
            .collect();
        assert_eq!(
            kinds,
            [Kind::Emmc, Kind::Sd, Kind::Removable, Kind::Hdd, Kind::Ssd]
        );
    }

    /// A block device at `block` on device `dev` (both under `sys/devices`), linked from
    /// `sys/block` as the kernel links it.
    fn block(r: &Path, block: &str, dev: &str) {
        let (block, dev) = (
            r.join("sys/devices").join(block),
            r.join("sys/devices").join(dev),
        );
        std::fs::create_dir_all(&block).unwrap();
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(block.join("size"), "1000\n").unwrap();
        std::os::unix::fs::symlink(&dev, block.join("device")).unwrap();
        let list = r.join("sys/block");
        std::fs::create_dir_all(&list).unwrap();
        std::os::unix::fs::symlink(&block, list.join(block.file_name().unwrap())).unwrap();
    }

    fn write(r: &Path, files: &[(&str, &str)]) {
        for (f, v) in files {
            let p = r.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, format!("{v}\n")).unwrap();
        }
    }

    /// An NVMe drive `n` in the slot at bridge `port`, its link now and at most and the slot's.
    fn nvme(r: &Path, n: u32, port: &str, now: (&str, u32), max: (&str, u32), slot: (&str, u32)) {
        let bridge = format!("pci0000:00/{port}");
        let pci = format!("{bridge}/0000:0{n}:00.0");
        let ctrl = format!("{pci}/nvme/nvme{n}");
        block(r, &format!("{ctrl}/nvme{n}n1"), &ctrl);
        let at = |d: &str, f: &str| format!("sys/devices/{d}/{f}");
        write(
            r,
            &[
                (&at(&ctrl, "transport"), "pcie"),
                (
                    &at(&pci, "current_link_speed"),
                    &format!("{} GT/s PCIe", now.0),
                ),
                (&at(&pci, "current_link_width"), &now.1.to_string()),
                (&at(&pci, "max_link_speed"), &format!("{} GT/s PCIe", max.0)),
                (&at(&pci, "max_link_width"), &max.1.to_string()),
                (
                    &at(&bridge, "max_link_speed"),
                    &format!("{} GT/s PCIe", slot.0),
                ),
                (&at(&bridge, "max_link_width"), &slot.1.to_string()),
            ],
        );
        let dev = r.join("sys/devices");
        std::os::unix::fs::symlink(dev.join(&pci), dev.join(&ctrl).join("device")).unwrap();
    }

    fn links(r: &Path, guest: bool) -> Vec<(String, Option<Link>, Option<Bottleneck>)> {
        (scan(r, guest).into_iter())
            .map(|d| (d.name, d.link, d.bottleneck))
            .collect()
    }

    fn pcie(now: pcie::Link, max: pcie::Link) -> Option<Link> {
        Some(Link::Pcie {
            now,
            max: Some(max),
        })
    }

    #[test]
    fn an_nvme_drive_reads_its_pcie_link_and_what_holds_it_back() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        nvme(r, 1, "0000:00:01.1", ("16.0", 4), ("16.0", 4), ("16.0", 4));
        nvme(r, 2, "0000:00:01.2", ("16.0", 2), ("16.0", 4), ("16.0", 4));
        nvme(r, 3, "0000:00:01.3", ("8.0", 4), ("16.0", 4), ("8.0", 4));
        nvme(r, 4, "0000:00:01.4", ("2.5", 4), ("16.0", 4), ("16.0", 4));
        nvme(r, 5, "0000:00:01.5", ("16.0", 2), ("16.0", 4), ("16.0", 2));
        let slot = |slot, drive| Some(Bottleneck::Slot { slot, drive });
        let want = [
            ("nvme1n1".into(), pcie((4, 4), (4, 4)), None),
            (
                "nvme2n1".into(),
                pcie((4, 2), (4, 4)),
                Some(Bottleneck::Lanes { now: 2, of: 4 }),
            ),
            ("nvme3n1".into(), pcie((3, 4), (4, 4)), slot((3, 4), (4, 4))),
            ("nvme4n1".into(), pcie((1, 4), (4, 4)), None),
            ("nvme5n1".into(), pcie((4, 2), (4, 4)), slot((4, 2), (4, 4))),
        ];
        assert_eq!(
            links(r, false),
            want,
            "a link slower on all its lanes may be idling; a narrow slot is not a narrow link"
        );
        let guest: Vec<_> = want.into_iter().map(|(n, l, _)| (n, l, None)).collect();
        assert_eq!(
            links(r, true),
            guest,
            "a virtual machine's slots are not real"
        );
    }

    #[test]
    fn a_multipath_disk_reads_its_lowest_numbered_controller_and_a_fabric_one_has_no_link() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        nvme(r, 2, "0000:00:01.2", ("8.0", 4), ("8.0", 4), ("8.0", 4));
        let dev = r.join("sys/devices");
        let fabric = "virtual/nvme-fabrics/ctl/nvme10";
        block(r, &format!("{fabric}/nvme10n1"), fabric);
        write(r, &[(&format!("sys/devices/{fabric}/transport"), "tcp")]);
        let subsys = "virtual/nvme-subsystem/nvme-subsys0";
        block(r, &format!("{subsys}/nvme0n1"), subsys);
        let ctrl2 = dev.join("pci0000:00/0000:00:01.2/0000:02:00.0/nvme/nvme2");
        std::os::unix::fs::symlink(ctrl2, dev.join(subsys).join("nvme2")).unwrap();
        std::os::unix::fs::symlink(dev.join(fabric), dev.join(subsys).join("nvme10")).unwrap();
        assert_eq!(
            links(r, false),
            [
                ("nvme0n1".into(), pcie((3, 4), (3, 4)), None),
                ("nvme10n1".into(), None, None),
                ("nvme2n1".into(), pcie((3, 4), (3, 4)), None),
            ]
        );
    }

    /// A BOS descriptor set: the header, a USB 2.0 extension and, if `superspeed`, the
    /// SuperSpeed device capability.
    fn bos(superspeed: bool) -> Vec<u8> {
        let mut caps = vec![7, 0x10, 0x02, 0x06, 0, 0, 0];
        if superspeed {
            caps.extend([10, 0x10, 0x03, 0, 0x0e, 0, 1, 0x0a, 0xff, 0x07]);
        }
        let total = 5 + caps.len() as u8;
        let count = 1 + u8::from(superspeed);
        [vec![5, 0x0f, total, 0, count], caps].concat()
    }

    #[test]
    fn a_bos_set_is_walked_within_its_bounds() {
        assert!(superspeed_capable(&bos(true)));
        assert!(!superspeed_capable(&bos(false)));
        let cut = &bos(true)[..14];
        assert!(!superspeed_capable(cut), "a capability cut short");
        assert!(
            !superspeed_capable(&[5, 0x0f, 0xff, 0xff, 1, 0, 0x10, 0x03]),
            "a zero length"
        );
        assert!(!superspeed_capable(&[5, 0x0f]), "a header cut short");
    }

    #[test]
    fn sata_and_usb_disks_read_their_port_rate_and_device_speed() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let scsi = |at: &str, h: u32, c: u32| format!("{at}/host{h}/target{h}:{c}:0/{h}:{c}:0:0");
        let sata = |name: &str, port: u32, channel: u32| {
            let lun = scsi(&format!("pci0000:00/0000:00:17.0/ata{port}"), port, channel);
            block(r, &format!("{lun}/block/{name}"), &lun);
        };
        sata("sda", 3, 0);
        sata("sdb", 4, 0);
        sata("sdi", 5, 1);
        let usb = |name: &str, n: u32, speed: &str, version: &str, bos: Option<Vec<u8>>| {
            let hub = if speed == "480" { "usb1/1" } else { "usb2/2" };
            let dev = format!("pci0000:00/0000:00:14.0/{hub}-{n}");
            let lun = scsi(&format!("{dev}/{}-{n}:1.0", &hub[5..]), 10 + n, 0);
            block(r, &format!("{lun}/block/{name}"), &lun);
            write(
                r,
                &[
                    (&format!("sys/devices/{dev}/speed"), speed),
                    (&format!("sys/devices/{dev}/version"), version),
                    ("sys/devices/pci0000:00/0000:00:14.0/usb1/speed", "480"),
                    ("sys/devices/pci0000:00/0000:00:14.0/usb1/version", " 2.00"),
                    ("sys/devices/pci0000:00/0000:00:14.0/usb2/speed", "10000"),
                    ("sys/devices/pci0000:00/0000:00:14.0/usb2/version", " 3.10"),
                ],
            );
            if let Some(b) = bos {
                std::fs::write(r.join("sys/devices").join(dev).join("bos_descriptors"), b).unwrap();
            }
        };
        usb("sdc", 1, "5000", " 3.20", Some(bos(true)));
        usb("sdd", 2, "480", " 3.10", None);
        usb("sde", 3, "480", " 2.00", None);
        usb("sdf", 4, "480", " 2.10", Some(bos(true)));
        usb("sdg", 5, "480", " 2.10", Some(bos(false)));
        usb("sdh", 6, "480", " 2.10", None);
        let virtio = "pci0000:00/0000:00:02.3/0000:04:00.0/virtio3";
        block(r, &format!("{virtio}/block/vda"), virtio);
        write(
            r,
            &[
                ("sys/class/ata_link/link3/sata_spd", "3.0 Gbps"),
                ("sys/class/ata_link/link4/sata_spd", "<unknown>"),
                ("sys/class/ata_link/link5/sata_spd", "6.0 Gbps"),
                ("sys/class/ata_link/link5.1/sata_spd", "1.5 Gbps"),
            ],
        );
        let slow = Some(Bottleneck::Usb2);
        assert_eq!(
            links(r, false),
            [
                ("sda".into(), Some(Link::Sata(3000)), None),
                ("sdb".into(), None, None),
                ("sdc".into(), Some(Link::Usb(5000)), None),
                ("sdd".into(), Some(Link::Usb(480)), slow),
                ("sde".into(), Some(Link::Usb(480)), None),
                ("sdf".into(), Some(Link::Usb(480)), slow),
                ("sdg".into(), Some(Link::Usb(480)), None),
                ("sdh".into(), Some(Link::Usb(480)), None),
                ("sdi".into(), Some(Link::Sata(1500)), None),
                ("vda".into(), None, None),
            ],
            "a USB 3 drive on a USB 2 link says 2.10 and keeps its SuperSpeed capability; \
             behind a port multiplier the drive's own link counts"
        );
    }
}
