//! The processor's figures: its layout and caches from sysfs topology, its speeds and policy
//! from cpufreq, its package power from powercap's RAPL counters, which only root can read.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::disk::read_trim;

/// What the processor is, read once per rescan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub sockets: usize,
    pub cores: usize,
    pub logical: usize,
    /// The hardware's virtualization extension: "VT-x" or "AMD-V".
    pub virtualization: Option<&'static str>,
    pub guest: bool,
    /// Each level's size in bytes over the whole machine, L1 data and instruction together.
    pub caches: [Option<u64>; 3],
    /// In kHz.
    pub base_khz: Option<u64>,
    pub driver: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    /// The mean of every logical processor's current speed, in kHz.
    pub khz: Option<u64>,
    pub governor: Option<String>,
    pub energy_preference: Option<String>,
    /// The package's draw in watts: RAPL's where it is readable, else the CPU sensor chip's.
    pub watts: Option<f64>,
    pub uptime_secs: Option<u64>,
}

pub fn cpus(root: &Path) -> Vec<PathBuf> {
    let dir = root.join("sys/devices/system/cpu");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<_> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.strip_prefix("cpu")
                .is_some_and(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
                && e.path().join("topology").exists()
        })
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// The core a logical processor with topology directory `t` in package `pkg` belongs to, as
/// the list of its threads. `core_id` alone repeats across an arm cluster or an older kernel's
/// dies, so it is the last resort.
fn core(t: &Path, pkg: &str) -> String {
    (["core_cpus_list", "thread_siblings_list"].iter())
        .find_map(|f| read_trim(&t.join(f)))
        .unwrap_or_else(|| {
            let id = read_trim(&t.join("core_id")).unwrap_or_default();
            format!("{pkg}/{id}")
        })
}

/// `size` as sysfs writes a cache's: "48K", "2048K", "32M".
fn cache_bytes(s: &str) -> Option<u64> {
    let (n, mul) = match s.as_bytes().last()? {
        b'K' => (&s[..s.len() - 1], 1 << 10),
        b'M' => (&s[..s.len() - 1], 1 << 20),
        b'G' => (&s[..s.len() - 1], 1 << 30),
        _ => (s, 1),
    };
    Some(n.parse::<u64>().ok()? * mul)
}

/// The processor under `root` (`/` on a live system) with logical processors `cpus`; `cpuinfo`
/// is `/proc/cpuinfo`'s text.
pub fn layout(root: &Path, cpus: &[PathBuf], cpuinfo: &str) -> Layout {
    let mut packages = BTreeSet::new();
    let mut cores = BTreeSet::new();
    let mut caches: [BTreeSet<(String, String)>; 3] = Default::default();
    let mut sizes = [None::<u64>; 3];
    for c in cpus {
        let t = c.join("topology");
        let pkg = read_trim(&t.join("physical_package_id")).unwrap_or_default();
        packages.insert(pkg.clone());
        cores.insert(core(&t, &pkg));
        let Ok(idx) = std::fs::read_dir(c.join("cache")) else {
            continue;
        };
        for e in idx
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("index"))
        {
            let at = e.path();
            let Some(level) = read_trim(&at.join("level")).and_then(|l| l.parse::<usize>().ok())
            else {
                continue;
            };
            let (Some(ty), Some(shared), Some(size)) = (
                read_trim(&at.join("type")),
                read_trim(&at.join("shared_cpu_list")),
                read_trim(&at.join("size")).and_then(|s| cache_bytes(&s)),
            ) else {
                continue;
            };
            let Some(slot) = level.checked_sub(1).filter(|l| *l < 3) else {
                continue;
            };
            if caches[slot].insert((ty, shared)) {
                *sizes[slot].get_or_insert(0) += size;
            }
        }
    }
    let flags: Vec<&str> = (cpuinfo.lines())
        .find_map(|l| l.split_once(':').filter(|(k, _)| k.trim() == "flags"))
        .map(|(_, v)| v.split_whitespace().collect())
        .unwrap_or_default();
    let has = |f: &str| flags.contains(&f);
    let freq = root.join("sys/devices/system/cpu/cpu0/cpufreq");
    let base_khz = ["base_frequency", "amd_pstate_nominal_freq"]
        .iter()
        .find_map(|f| read_trim(&freq.join(f))?.parse().ok());
    Layout {
        sockets: packages.len(),
        cores: cores.len(),
        logical: cpus.len(),
        virtualization: if has("vmx") {
            Some("VT-x")
        } else if has("svm") {
            Some("AMD-V")
        } else {
            None
        },
        guest: has("hypervisor"),
        caches: sizes,
        base_khz,
        driver: read_trim(&freq.join("scaling_driver")),
    }
}

/// The packages' energy counters together, from powercap's RAPL zones; None where `energy_uj`
/// is root's alone. The MMIO zones repeat the MSR ones and are left out.
fn energy_uj(root: &Path) -> Option<u64> {
    let dir = std::fs::read_dir(root.join("sys/class/powercap")).ok()?;
    let mut total = None;
    for e in dir.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let package = name.starts_with("intel-rapl:")
            && name.matches(':').count() == 1
            && read_trim(&e.path().join("name")).is_some_and(|n| n.starts_with("package"));
        if package
            && let Some(v) =
                read_trim(&e.path().join("energy_uj")).and_then(|v| v.parse::<u64>().ok())
        {
            *total.get_or_insert(0) += v;
        }
    }
    total
}

fn mean(v: &[u64]) -> Option<u64> {
    (!v.is_empty()).then(|| v.iter().sum::<u64>() / v.len() as u64)
}

/// Each processor's `cpu MHz` in `/proc/cpuinfo` text, in kHz: the speed where cpufreq is
/// missing, as in a virtual machine.
fn cpuinfo_khz(s: &str) -> Vec<u64> {
    (s.lines())
        .filter_map(|l| l.split_once(':').filter(|(k, _)| k.trim() == "cpu MHz"))
        .filter_map(|(_, v)| v.trim().parse::<f64>().ok())
        .map(|mhz| (mhz * 1000.0).round() as u64)
        .collect()
}

/// Reads [`Live`], keeping the last energy reading to make watts of the next.
#[derive(Debug, Default)]
pub struct Meter {
    energy: Option<(Instant, u64)>,
}

impl Meter {
    /// `cpus` as [`cpus`] found them at the last rescan.
    pub fn sample(&mut self, root: &Path, cpus: &[PathBuf], now: Instant) -> Live {
        let speeds: Vec<u64> = (cpus.iter())
            .filter_map(|c| read_trim(&c.join("cpufreq/scaling_cur_freq"))?.parse().ok())
            .collect();
        let freq = root.join("sys/devices/system/cpu/cpu0/cpufreq");
        let energy = energy_uj(root);
        let watts = match (self.energy, energy) {
            (Some((then, a)), Some(b)) if b >= a => {
                let secs = now.saturating_duration_since(then).as_secs_f64();
                (secs > 0.0).then(|| (b - a) as f64 / 1e6 / secs)
            }
            _ => None,
        };
        self.energy = energy.map(|e| (now, e));
        Live {
            khz: mean(&speeds).or_else(|| {
                let info = std::fs::read_to_string(root.join("proc/cpuinfo")).ok()?;
                mean(&cpuinfo_khz(&info))
            }),
            governor: read_trim(&freq.join("scaling_governor")),
            energy_preference: read_trim(&freq.join("energy_performance_preference")),
            watts,
            uptime_secs: std::fs::read_to_string(root.join("proc/uptime"))
                .ok()
                .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
                .map(|s| s as u64),
        }
    }
}
