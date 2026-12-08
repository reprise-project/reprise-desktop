//! The Performance page's devices past the CPU and memory: disks, network adapters, GPUs and
//! sensors. [`Sampler`] looks for them every [`RESCAN`] and reads them on every sample.

pub mod cpu;
pub mod disk;
pub mod fdinfo;
pub mod gpu;
pub mod hwmon;
pub mod mem;
pub mod net;
mod nvml;
pub mod parts;
pub mod pcie;
mod wifi;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reprisefs::netspeed::{self, Counters, Rate};

/// How often the devices are looked for again: a disk or adapter that comes or goes shows by
/// then.
pub const RESCAN: Duration = Duration::from_secs(10);

/// The longest wait before an automount whose usage could not be read is read again.
const AUTO_RETRY_MAX: Duration = Duration::from_secs(600);

/// An automount's usage, read once when it shows up mounted, since each read keeps it from
/// idling out. A failed read is tried again at rescans twice as far apart each time, up to
/// [`AUTO_RETRY_MAX`].
#[derive(Clone, Copy, Debug)]
struct AutoUsage {
    usage: Option<(u64, u64)>,
    /// When a failed read is tried again, and the wait it came after.
    retry: (Instant, Duration),
}

impl AutoUsage {
    fn read(root: &Path, m: &parts::Mount, now: Instant, wait: Duration) -> AutoUsage {
        AutoUsage {
            usage: parts::usage(root, m),
            retry: (now + wait, wait),
        }
    }
}

/// The sensor chips that measure the CPU package.
const CPU_CHIPS: [&str; 4] = ["k10temp", "coretemp", "zenpower", "cpu_thermal"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskRates {
    /// The share of the time with I/O in flight, 0 to 1.
    pub active: f64,
    /// Bytes per second.
    pub read: u64,
    pub write: u64,
    /// The mean time a request took, None without requests.
    pub response_ms: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartReading {
    pub part: parts::Partition,
    /// Used and whole bytes of its file systems together, while one is mounted.
    pub usage: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskReading {
    pub disk: disk::Disk,
    /// None on the first sample.
    pub rates: Option<DiskRates>,
    /// Bytes since boot.
    pub read_total: u64,
    pub written_total: u64,
    pub parts: Vec<PartReading>,
    /// It holds the root file system.
    pub system: bool,
    pub temp: Option<f64>,
}

impl DiskReading {
    /// The bytes of its mounted file systems together.
    pub fn formatted(&self) -> Option<u64> {
        let sizes = self.parts.iter().filter_map(|p| p.usage.map(|(_, t)| t));
        sizes.reduce(|a, b| a + b)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NetReading {
    pub adapter: net::Adapter,
    /// None while it is down, and on the first sample.
    pub rate: Option<Rate>,
    /// Bytes since the interface came up.
    pub total: Counters,
    pub up: bool,
    /// In Mb/s.
    pub speed: Option<u64>,
    pub hw_address: Option<String>,
    pub addresses: net::Addresses,
}

/// Where a GPU's usage comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The driver's own counter for the whole device (amdgpu, NVML).
    Device,
    /// The busy time of the DRM clients of the processes we can read.
    OwnProcesses,
    #[default]
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GpuReading {
    pub card: gpu::Card,
    pub busy: Option<f64>,
    pub source: Source,
    /// Video memory in use and in all, in bytes.
    pub vram: Option<(u64, u64)>,
    pub temp: Option<f64>,
    /// The fan as its chip gives it: "1,200 RPM", or NVML's "40%".
    pub fan: Option<String>,
    /// Runtime suspended: nothing is read, so it stays asleep.
    pub asleep: bool,
    pub extra: gpu::Extra,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readings {
    pub cpu_name: String,
    pub cpu: cpu::Layout,
    pub cpu_live: cpu::Live,
    pub modules: mem::Modules,
    pub cpu_temp: Option<f64>,
    pub cpu_fan: Option<f64>,
    pub disks: Vec<DiskReading>,
    pub nets: Vec<NetReading>,
    pub gpus: Vec<GpuReading>,
    pub sensors: Vec<hwmon::Chip>,
    /// Each process's share of its busiest GPU engine, 0 to 1, when asked for.
    pub proc_gpu: HashMap<i32, f64>,
    /// Each process's GPU memory in bytes, read along with [`Self::proc_gpu`].
    pub proc_gpu_mem: HashMap<i32, u64>,
}

/// The CPU's name in `/proc/cpuinfo` text.
pub fn cpu_name(s: &str) -> Option<String> {
    s.lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| matches!(k.trim(), "model name" | "Model" | "Hardware"))
        .map(|(_, v)| v.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|v| !v.is_empty())
}

/// The sampler's device side, on the sampling thread.
pub struct Sampler {
    root: PathBuf,
    cpu_name: String,
    cpu: cpu::Layout,
    cpu_meter: cpu::Meter,
    modules: mem::Modules,
    parts: HashMap<String, Vec<(parts::Partition, Vec<parts::Mount>)>>,
    /// Each automount's usage by mount point.
    auto_usage: HashMap<String, AutoUsage>,
    scanned: Option<Instant>,
    cpus: Vec<PathBuf>,
    /// Each disk with its device, resolved, to find its sensor chip.
    disks: Vec<(disk::Disk, Option<PathBuf>)>,
    /// Each adapter with its hardware address.
    nets: Vec<(net::Adapter, Option<String>)>,
    /// Each card with its PCIe link, unread while the card slept.
    cards: Vec<(gpu::Card, Option<pcie::Link>)>,
    chips: Vec<hwmon::ChipLayout>,
    names: gpu::Names,
    /// Opened at the first NVIDIA card; `Some(None)` once it failed.
    nvml: Option<Option<nvml::Nvml>>,
    disk_prev: Option<(Instant, HashMap<String, disk::Stat>)>,
    net_meter: netspeed::Meter,
    /// Wi-Fi link speeds; None off the live system, whose NetworkManager knows other adapters.
    wifi: Option<wifi::Bitrates>,
    gpu_meter: fdinfo::Meter,
    /// Each process's DRM fds, by pid and start time.
    drm_fds: HashMap<(i32, u64), Vec<u32>>,
    /// Whether every process's GPU share is wanted (the Processes page's GPU column).
    pub proc_gpu: bool,
    /// Running in a nested pid namespace, where NVML's pids would name other processes.
    nested_pids: bool,
}

impl Sampler {
    /// Reads devices under `root`: `/` on a live system.
    pub fn new(root: &Path) -> Sampler {
        let cpu_name = std::fs::read_to_string(root.join("proc/cpuinfo"))
            .ok()
            .and_then(|s| cpu_name(&s))
            .unwrap_or_else(|| reprisekit::tr!("cpu-fallback"));
        Sampler {
            root: root.to_path_buf(),
            cpu_name,
            cpu: cpu::Layout::default(),
            cpu_meter: cpu::Meter::default(),
            modules: mem::Modules::default(),
            parts: HashMap::new(),
            auto_usage: HashMap::new(),
            scanned: None,
            cpus: Vec::new(),
            disks: Vec::new(),
            nets: Vec::new(),
            cards: Vec::new(),
            chips: Vec::new(),
            names: gpu::Names::default(),
            nvml: None,
            disk_prev: None,
            net_meter: netspeed::Meter::default(),
            wifi: (root == Path::new("/")).then(wifi::Bitrates::from_network_manager),
            gpu_meter: fdinfo::Meter::default(),
            drm_fds: HashMap::new(),
            proc_gpu: false,
            nested_pids: std::fs::read_to_string(root.join("proc/self/status"))
                .is_ok_and(|s| nested_pids(&s)),
        }
    }

    fn rescan(&mut self, now: Instant) -> bool {
        if self
            .scanned
            .is_some_and(|t| now.saturating_duration_since(t) < RESCAN)
        {
            return false;
        }
        self.scanned = Some(now);
        let root = &self.root;
        let cpuinfo = std::fs::read_to_string(root.join("proc/cpuinfo")).unwrap_or_default();
        self.cpus = cpu::cpus(root);
        self.cpu = cpu::layout(root, &self.cpus, &cpuinfo);
        self.disks = (disk::scan(root, self.cpu.guest).into_iter())
            .map(|d| {
                let dev =
                    std::fs::canonicalize(root.join("sys/block").join(&d.name).join("device"));
                (d, dev.ok())
            })
            .collect();
        self.modules = mem::read(root);
        let mounts = parts::read_mounts(root);
        let was = std::mem::take(&mut self.auto_usage);
        for m in mounts.iter().filter(|m| m.automount) {
            let usage = match was.get(&m.target) {
                Some(u) if u.usage.is_some() || now < u.retry.0 => *u,
                Some(u) => AutoUsage::read(root, m, now, (u.retry.1 * 2).min(AUTO_RETRY_MAX)),
                None => AutoUsage::read(root, m, now, RESCAN),
            };
            self.auto_usage.insert(m.target.clone(), usage);
        }
        self.parts = (self.disks.iter())
            .map(|(d, _)| (d.name.clone(), parts::scan(root, &d.name, &mounts)))
            .collect();
        self.nets = (net::scan(root).into_iter())
            .map(|a| {
                let mac = net::hw_address(root, &a.name);
                (a, mac)
            })
            .collect();
        self.cards = (gpu::scan(root, &mut self.names).into_iter())
            .map(|c| {
                let link = (!hwmon::suspended(&c.dev)).then(|| gpu::link(&c)).flatten();
                (c, link)
            })
            .collect();
        self.chips = hwmon::scan(root);
        if self.nvml.is_none() && self.cards.iter().any(|(c, _)| c.driver == "nvidia") {
            self.nvml = Some(nvml::Nvml::open());
        }
        true
    }

    /// Reads every device at `now`; `procs` are the processes running (pid, start time), whose
    /// DRM clients give the GPUs without a counter of their own.
    pub fn sample(&mut self, now: Instant, procs: &[(i32, u64)]) -> Readings {
        let rescanned = self.rescan(now);
        let sensors = hwmon::read(&self.chips);
        let cpu_chips = || (sensors.iter()).filter(|c| CPU_CHIPS.contains(&c.name.as_str()));
        let cpu_chip = cpu_chips().next();
        let mut cpu_live = self.cpu_meter.sample(&self.root, &self.cpus, now);
        if cpu_live.watts.is_none() {
            cpu_live.watts = cpu_chips().find_map(|c| c.first(hwmon::Unit::Watts));
        }
        let mut r = Readings {
            cpu_name: self.cpu_name.clone(),
            cpu_temp: cpu_chip.and_then(|c| c.first(hwmon::Unit::Celsius)),
            cpu_fan: cpu_chip.and_then(|c| c.first(hwmon::Unit::Rpm)),
            cpu: self.cpu.clone(),
            cpu_live,
            modules: self.modules.clone(),
            disks: self.disks(now, &sensors),
            nets: self.nets(now),
            ..Readings::default()
        };
        let mut gpus: Vec<GpuReading> = (self.cards.iter())
            .map(|(c, link)| self.gpu(c, *link, &sensors))
            .collect();
        let fdinfo = self.proc_gpu || gpus.iter().any(|g| g.source == Source::None && !g.asleep);
        if fdinfo {
            let nv = nvml_cards(&gpus, self.proc_gpu && !self.nested_pids);
            let usage = self.clients(now, procs, rescanned, &nv);
            for g in &mut gpus {
                if g.source != Source::None || g.asleep {
                    continue;
                }
                if let Some(u) = (g.card.pci.as_ref()).and_then(|p| usage.devices.get(p)) {
                    g.busy = Some(*u);
                    g.source = Source::OwnProcesses;
                }
            }
            r.proc_gpu = usage.procs;
            r.proc_gpu_mem = usage.memory;
        } else {
            self.gpu_meter = fdinfo::Meter::default();
            self.drm_fds.clear();
        }
        r.gpus = gpus;
        r.sensors = sensors;
        r
    }

    fn disks(&mut self, now: Instant, sensors: &[hwmon::Chip]) -> Vec<DiskReading> {
        let stats = disk::read_stats(&self.root);
        let prev = self.disk_prev.replace((now, stats.clone()));
        (self.disks.iter())
            .filter_map(|(d, dev)| {
                let s = *stats.get(&d.name)?;
                let rates = prev.as_ref().and_then(|(then, p)| {
                    let p = p.get(&d.name)?;
                    let secs = now.saturating_duration_since(*then).as_secs_f64();
                    (secs > 0.0).then(|| disk_rates(*p, s, secs))
                });
                let parts: Vec<PartReading> = (self.parts.get(&d.name).into_iter().flatten())
                    .map(|(p, on)| PartReading {
                        usage: parts::usage_of(on, |m| match m.automount {
                            true => self.auto_usage.get(&m.target).and_then(|u| u.usage),
                            false => parts::usage(&self.root, m),
                        }),
                        part: p.clone(),
                    })
                    .collect();
                let temp = (sensors.iter())
                    .find(|c| dev.is_some() && c.device == *dev)
                    .and_then(|c| c.first(hwmon::Unit::Celsius));
                Some(DiskReading {
                    disk: d.clone(),
                    rates,
                    read_total: s.read_sectors * disk::SECTOR,
                    written_total: s.written_sectors * disk::SECTOR,
                    system: parts.iter().any(|p| p.part.mounts.iter().any(|m| m == "/")),
                    parts,
                    temp,
                })
            })
            .collect()
    }

    fn nets(&mut self, now: Instant) -> Vec<NetReading> {
        let counters: Vec<(String, Counters)> = (self.nets.iter())
            .filter_map(|(a, _)| Some((a.name.clone(), netspeed::read_iface(&self.root, &a.name)?)))
            .collect();
        let found = net::pick(&net::addresses());
        let rates = self
            .net_meter
            .sample_each(now, &counters)
            .unwrap_or_default();
        if let Some(w) = self.wifi.as_mut() {
            let up_wifi = (self.nets.iter())
                .filter(|(a, _)| a.kind == net::Kind::WiFi && net::up(&self.root, &a.name));
            w.ask(up_wifi.map(|(a, _)| a.name.clone()).collect());
        }
        let mut out: Vec<NetReading> = (self.nets.iter())
            .filter_map(|(a, mac)| {
                let total = counters.iter().find(|(n, _)| *n == a.name)?.1;
                let up = net::up(&self.root, &a.name);
                let wifi = self.wifi.as_ref().filter(|_| a.kind == net::Kind::WiFi);
                Some(NetReading {
                    adapter: a.clone(),
                    rate: (rates.iter())
                        .find(|(n, _)| *n == a.name && up)
                        .map(|(_, r)| *r),
                    total,
                    up,
                    speed: up
                        .then(|| net::speed(&self.root, &a.name).or_else(|| wifi?.get(&a.name)))
                        .flatten(),
                    hw_address: mac.clone(),
                    addresses: found.get(&a.name).cloned().unwrap_or_default(),
                })
            })
            .collect();
        out.sort_by_key(|n| !n.up);
        out
    }

    fn gpu(&self, c: &gpu::Card, link: Option<pcie::Link>, sensors: &[hwmon::Chip]) -> GpuReading {
        let mut g = GpuReading {
            card: c.clone(),
            busy: None,
            source: Source::None,
            vram: None,
            temp: None,
            fan: None,
            asleep: hwmon::suspended(&c.dev),
            extra: gpu::Extra::default(),
        };
        if g.asleep {
            return g;
        }
        g.extra = gpu::Extra {
            link,
            ..gpu::extra(&self.root, c)
        };
        if let Some(chip) = sensors
            .iter()
            .find(|s| s.device.as_deref() == Some(c.dev.as_path()))
        {
            g.temp = chip.first(hwmon::Unit::Celsius);
            g.extra.watts = chip.first(hwmon::Unit::Watts);
            g.fan = chip
                .first(hwmon::Unit::Rpm)
                .map(|v| hwmon::Unit::Rpm.text(v));
        }
        if c.driver == "amdgpu" {
            g.busy = gpu::amd_busy(&c.dev);
            g.vram = gpu::amd_vram(&c.dev);
        } else if let Some(Some(nv)) = &self.nvml
            && let Some(n) = c.pci.as_deref().and_then(|p| nv.card(p))
        {
            g.card.name = n.name.unwrap_or(g.card.name);
            g.busy = n.busy;
            g.vram = n.vram;
            g.temp = n.temp.or(g.temp);
            g.fan = n.fan.map(|f| reprisekit::tr!("percent", n = f)).or(g.fan);
            g.extra.core_mhz = n.core_mhz.or(g.extra.core_mhz);
            g.extra.mem_mhz = n.mem_mhz.or(g.extra.mem_mhz);
            g.extra.watts = n.watts.or(g.extra.watts);
            g.extra.video = n.video;
        }
        if g.busy.is_some() {
            g.source = Source::Device;
        }
        g
    }

    /// Every visible DRM client's usage since the last call, with NVML's process memory on the
    /// cards at `nvml_cards`. A process's DRM fds are looked for when it is first seen and again
    /// at each rescan.
    fn clients(
        &mut self,
        now: Instant,
        procs: &[(i32, u64)],
        rescanned: bool,
        nvml_cards: &[String],
    ) -> fdinfo::Usage {
        let proc = self.root.join("proc");
        if rescanned {
            self.drm_fds.clear();
        }
        let running: std::collections::HashSet<&(i32, u64)> = procs.iter().collect();
        self.drm_fds.retain(|k, _| running.contains(k));
        let mut clients = Vec::new();
        for &(pid, start) in procs {
            let fds = self
                .drm_fds
                .entry((pid, start))
                .or_insert_with(|| fdinfo::drm_fds(&proc, pid));
            for &fd in fds.iter() {
                if let Some(c) = fdinfo::read_client(&proc, pid, fd) {
                    clients.push((pid, c));
                }
            }
        }
        let mut usage = self.gpu_meter.sample(now, &clients).unwrap_or_default();
        let nvml: HashMap<String, HashMap<i32, u64>> = match &self.nvml {
            Some(Some(nv)) => (nvml_cards.iter())
                .filter_map(|pci| Some((pci.clone(), nv.process_memory(pci)?)))
                .collect(),
            _ => HashMap::new(),
        };
        usage.memory = fdinfo::memory_with(&clients, &nvml);
        usage
    }
}

/// The PCI addresses of the NVIDIA cards whose process lists NVML is asked for: none unless
/// per-process figures are `wanted`, and never a sleeping card, which the query would wake.
fn nvml_cards(gpus: &[GpuReading], wanted: bool) -> Vec<String> {
    if !wanted {
        return Vec::new();
    }
    (gpus.iter())
        .filter(|g| g.card.driver == "nvidia" && !g.asleep)
        .filter_map(|g| g.card.pci.clone())
        .collect()
}

/// Whether a `/proc/<pid>/status` puts its process in a nested pid namespace: `NSpid` lists a
/// pid per namespace level.
fn nested_pids(status: &str) -> bool {
    (status.lines())
        .find_map(|l| l.strip_prefix("NSpid:"))
        .is_some_and(|v| v.split_whitespace().count() > 1)
}

/// A disk's rates between two readings `secs` apart.
pub fn disk_rates(prev: disk::Stat, now: disk::Stat, secs: f64) -> DiskRates {
    let per =
        |a: u64, b: u64| (b.saturating_sub(a) as f64 * disk::SECTOR as f64 / secs).round() as u64;
    let ios = now.ios.saturating_sub(prev.ios);
    DiskRates {
        active: (now.busy_ms.saturating_sub(prev.busy_ms) as f64 / (secs * 1000.0)).clamp(0.0, 1.0),
        read: per(prev.read_sectors, now.read_sectors),
        write: per(prev.written_sectors, now.written_sectors),
        response_ms: (ios > 0).then(|| now.io_ms.saturating_sub(prev.io_ms) as f64 / ios as f64),
    }
}

/// The text of sysfs or procfs file `p`, trimmed.
pub(crate) fn read_trim(p: &Path) -> Option<String> {
    Some(std::fs::read_to_string(p).ok()?.trim().to_string())
}

#[cfg(test)]
mod tests;
