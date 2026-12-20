//! One reading of the machine: every process with its share of the CPU since the last reading,
//! the CPU's and each core's load, memory, and the app scopes. [`Sampler`] keeps what the next
//! reading is measured against.

use std::collections::{HashMap, HashSet};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

pub mod watch;

use reprisebus::tray::AppWindow;

use crate::details::read::{Reader, Reading};
use crate::devices;
use crate::elevated;
use crate::procfs::{self, CpuTimes, MemInfo};
use crate::roles::Role;
use crate::scopes::{self, Scope};
use crate::sockets;
use watch::{Sockets, Tick, Watcher};

/// A process's storage reads and writes: bytes per second since the last reading, and bytes
/// since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io {
    pub read_rate: u64,
    pub write_rate: u64,
    pub read: u64,
    pub write: u64,
}

/// A process row. `cpu` is its share of the whole machine since the last reading, in percent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcRow {
    pub pid: i32,
    pub ppid: i32,
    /// When it started, in clock ticks after boot: with the pid, it names the process.
    pub start: u64,
    pub name: String,
    pub uid: u32,
    pub user: String,
    pub cpu: f64,
    /// Resident memory, in KiB.
    pub mem_kb: u64,
    pub threads: u32,
    pub cmdline: String,
    /// What its arguments say it is for ([`crate::roles`]).
    pub role: Option<Role>,
    pub hint: Option<String>,
    /// Bytes per second read from and written to storage since the last reading; None while no
    /// disk column is shown, or where `/proc/<pid>/io` is unreadable and no details helper runs.
    pub disk: Option<u64>,
    /// The reads and writes apart, read along with [`Self::disk`].
    pub io: Option<Io>,
    /// The share of its busiest GPU engine, 0 to 1; None while the GPU column is hidden or
    /// where none of its DRM clients we can read gives engine time.
    pub gpu: Option<f64>,
    /// Swapped out, in KiB; None while the Applications page is not read or for a kernel thread.
    pub swap_kb: Option<u64>,
    /// Bytes its DRM clients hold, or NVML's count on an NVIDIA card; None while
    /// neither the Applications page nor a GPU column is read, or where it holds none we can
    /// read.
    pub gpu_mem: Option<u64>,
    /// Its sockets and TCP rates; None while no socket column or the Networking page shows, or
    /// where its `fd` folder is unreadable.
    pub net: Option<sockets::ProcNet>,
    /// Its program file as the details helper read it, where `/proc` hides it from the user.
    pub exe: Option<PathBuf>,
    /// It is the user's and runs one of Reprise's binaries ([`procfs::is_reprise`]).
    pub reprise: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub procs: Vec<ProcRow>,
    /// The CPU's load across every core, 0 to 1; None on the first reading.
    pub cpu: Option<f64>,
    pub cores: Vec<f64>,
    pub mem: MemInfo,
    pub scopes: Vec<Scope>,
    /// The mapped windows ([`reprisebus::tray::windows_by_app`]); None when the
    /// compositor cannot say, which lists every scope.
    pub windows: Option<Vec<AppWindow>>,
    /// When the compositor was asked for the answer `windows` holds, which a late answer leaves
    /// samples old; None before any answer.
    pub listed: Option<Instant>,
    /// The clients of `windows` in no scope that run in a Flatpak or snap sandbox ([`sandboxed`]):
    /// Applications matches their windows to a program by app id.
    pub sandboxed: HashSet<u32>,
    pub devices: devices::Readings,
    /// The processes [`Sampler::watch`] names whose reading came in for this sample, each for
    /// its details sheet; None once it has ended. One whose read is stuck is left out.
    pub details: HashMap<Key, Option<Reading>>,
    /// Every socket; None while neither the Networking page nor a socket column shows.
    pub net: Option<sockets::Net>,
    /// The details helper failed during this reading and was let go.
    pub helper_lost: bool,
}

impl Snapshot {
    pub fn threads(&self) -> u64 {
        self.procs.iter().map(|p| u64::from(p.threads)).sum()
    }
}

/// The share of `now - prev` not spent idle, 0 to 1.
pub fn busy(prev: CpuTimes, now: CpuTimes) -> f64 {
    let total = now.total.saturating_sub(prev.total);
    if total == 0 {
        return 0.0;
    }
    let idle = now.idle.saturating_sub(prev.idle).min(total);
    1.0 - idle as f64 / total as f64
}

/// A process's share of the machine in percent: its ticks over every core's ticks in the same
/// stretch.
pub fn share(prev_ticks: u64, now_ticks: u64, machine_ticks: u64) -> f64 {
    if machine_ticks == 0 {
        return 0.0;
    }
    let used = now_ticks.saturating_sub(prev_ticks) as f64;
    (used / machine_ticks as f64 * 100.0).min(100.0)
}

/// A [`Watcher`] reading processes under `root` (`/proc`) with `reader`, and through the helper
/// where `/proc` denies a field.
fn watcher(root: &Path, reader: Reader) -> Watcher {
    let root = root.to_path_buf();
    Watcher::new(std::sync::Arc::new(
        move |key @ (pid, start), tick: Tick| {
            let sockets = tick.sockets.as_deref();
            let mut r = reader.read(&root, pid, start, tick.uptime, sockets)?;
            if let Some(link) = &tick.helper {
                elevated::fill(link, &root, key, &mut r, sockets);
            }
            Some(r)
        },
    ))
}

/// `root`'s (`/proc`'s) `uptime`, in whole seconds.
fn uptime(root: &Path) -> u64 {
    std::fs::read_to_string(root.join("uptime"))
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map_or(0, |s| s as u64)
}

/// A process the pid alone does not name once the pid is reused: pid and start time.
pub type Key = (i32, u64);

/// A process whose details sheet is open, and whether the sheet shows its Files and network
/// tab, which names its sockets from the socket list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watch {
    pub key: Key,
    pub sockets: bool,
}

/// The samples after a process's first that read its command line again, until it changes once:
/// a child caught before its exec, or a zygote's child before it retitles itself, reads as its
/// parent at first, and exec and retitling keep the pid and start time. An exec seen later (a
/// changed comm or argv address) starts the rereads over.
const REREADS: u8 = 2;

/// A process's command line and whether it runs Reprise's binary as last read, the comm and argv
/// address they were read under, and how many more samples read them again ([`REREADS`]).
struct Seen {
    cmdline: procfs::Cmdline,
    /// `None` while its program file is hidden.
    reprise: Option<bool>,
    comm: String,
    arg_start: u64,
    rereads: u8,
}

pub struct Sampler {
    root: PathBuf,
    slice: Option<PathBuf>,
    cpu: Option<(CpuTimes, Vec<CpuTimes>)>,
    ticks: HashMap<Key, u64>,
    cmdlines: HashMap<Key, Seen>,
    /// The user names seen so far, by uid; a uid missing here is looked up through `lookup`.
    users: HashMap<u32, String>,
    lookup: fn(u32) -> Option<String>,
    /// Asks the compositor for its windows ([`reprisebus::tray::windows_by_app`]); None asks
    /// nothing.
    ask_windows: Option<fn() -> WindowList>,
    /// How long a sample waits for the answer ([`WINDOWS_WAIT`]).
    windows_wait: Duration,
    /// The answer to the ask still out, and when it went out.
    asked: Option<(Instant, Receiver<WindowList>)>,
    /// The compositor's last list; None when it can't give one.
    windows: Option<Vec<AppWindow>>,
    /// When the ask that gave `windows` went out.
    listed: Option<Instant>,
    sandboxed: fn(u32) -> bool,
    page_kb: u64,
    /// Read `/proc/<pid>/io` too, for the disk columns.
    pub disk: bool,
    /// Read the swap of `uid`'s processes too, for the Applications page, which lists them.
    pub programs: bool,
    uid: u32,
    /// Where Reprise's binaries are installed ([`procfs::install_dirs`]); empty marks no process
    /// as Reprise's.
    install_dirs: Vec<PathBuf>,
    /// Each process's storage bytes at the last reading, and when that was.
    io: HashMap<Key, procfs::IoBytes>,
    /// Reads what `/proc` hides from the user through the details helper while one runs.
    pub elevated: elevated::Reader,
    at: Option<Instant>,
    /// Disks, adapters, GPUs and sensors; None reads only processes, CPU and memory.
    pub devices: Option<devices::Sampler>,
    /// The processes whose details sheets are open, read by [`Self::watcher`].
    pub watch: Vec<Watch>,
    pub watcher: Watcher,
    /// Lists the sockets for the sheets and the socket reading ([`sockets::list`]).
    list_sockets: fn() -> std::io::Result<Vec<sockets::Socket>>,
    /// Read the sockets too, for the Networking page and the socket columns.
    pub net: bool,
    sockets: sockets::Reader,
}

impl Sampler {
    /// Reads processes under `root` (`/proc`) and app scopes under `slice`.
    pub fn new(root: &Path, slice: Option<PathBuf>, users: HashMap<u32, String>) -> Sampler {
        // SAFETY: sysconf only reads a configuration value.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        Sampler {
            root: root.to_path_buf(),
            slice,
            cpu: None,
            ticks: HashMap::new(),
            cmdlines: HashMap::new(),
            users,
            lookup: |_| None,
            ask_windows: None,
            windows_wait: WINDOWS_WAIT,
            asked: None,
            windows: None,
            listed: None,
            sandboxed: |_| false,
            page_kb: (page.max(4096) as u64) / 1024,
            disk: false,
            programs: false,
            // SAFETY: getuid has no failure case and touches no memory.
            uid: unsafe { libc::getuid() },
            install_dirs: Vec::new(),
            io: HashMap::new(),
            elevated: elevated::Reader::new(root),
            at: None,
            devices: None,
            watch: Vec::new(),
            watcher: watcher(
                root,
                Reader {
                    boot: Reader::boot_at(root),
                    placement: |_| reprisebus::peer::Placement::Unknown,
                    ..Reader::system()
                },
            ),
            list_sockets: || Ok(Vec::new()),
            net: false,
            sockets: sockets::Reader::new(root, None),
        }
    }

    /// The machine's processes, users and scopes as they are.
    pub fn system() -> Sampler {
        let slice = scopes::own_slice();
        if !slice.is_dir() {
            log::info!(
                "no user manager app.slice at {}: until one starts, Applications lists programs \
                 by their windows only, with no Background section",
                slice.display()
            );
        }
        Sampler {
            install_dirs: procfs::install_dirs(),
            devices: Some(devices::Sampler::new(Path::new("/"))),
            lookup: |uid| reprisefs::sysinfo::account(uid).map(|(login, _)| login),
            ask_windows: Some(|| {
                reprisebus::tray::windows_by_app().map_err(|e| {
                    if reprisebus::error::timed_out(&e) {
                        NoList::Late
                    } else {
                        log::debug!("no window list: {e}");
                        NoList::Failed
                    }
                })
            }),
            sandboxed,
            watcher: watcher(Path::new("/proc"), Reader::system()),
            sockets: sockets::Reader::new(Path::new("/proc"), readable_uid()),
            list_sockets: sockets::list,
            ..Sampler::new(Path::new("/proc"), Some(slice), HashMap::new())
        }
    }

    pub fn sample(&mut self) -> Snapshot {
        self.sample_at(Instant::now())
    }

    /// [`Self::sample`] taken at `now`, which times the disk rates.
    pub fn sample_at(&mut self, now: Instant) -> Snapshot {
        let until = Instant::now() + watch::WAIT;
        let uptime = if self.watch.is_empty() {
            0
        } else {
            uptime(&self.root)
        };
        let sockets = (self.net || self.watch.iter().any(|w| w.sockets))
            .then(|| std::sync::Arc::new(Sockets::new(self.list_sockets)));
        // Networking's rates divide by the time since the last sample's `now`, so its list is
        // taken next to `now` whichever sheets ask.
        if let Some(s) = sockets.as_ref().filter(|_| self.net) {
            s.all();
        }
        self.elevated.begin();
        let helper = self.elevated.link();
        let asks = (self.watch.iter())
            .map(|w| {
                let sockets = sockets.as_ref().filter(|_| w.sockets).cloned();
                let helper = helper.clone();
                (
                    w.key,
                    Tick {
                        uptime,
                        sockets,
                        helper,
                    },
                )
            })
            .collect();
        let asked = self.watcher.ask(asks);
        let lookup = self.lookup;
        let secs = (self.at)
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .filter(|s| *s > 0.0);
        let mut io = HashMap::new();
        let cpu = procfs::read_cpu(&self.root);
        let (load, cores, machine) = match (&self.cpu, &cpu) {
            (Some((p, pc)), Some((n, nc))) => (
                Some(busy(*p, *n)),
                pc.iter().zip(nc).map(|(a, b)| busy(*a, *b)).collect(),
                n.total.saturating_sub(p.total),
            ),
            _ => (None, Vec::new(), 0),
        };
        let mut ticks = HashMap::new();
        let mut procs = Vec::new();
        let mut hidden = Vec::new();
        for pid in procfs::pids(&self.root) {
            let Some(p) = procfs::read_process(&self.root, pid) else {
                continue;
            };
            let key = (pid, p.stat.start);
            let prev = self.ticks.get(&key).copied();
            ticks.insert(key, p.stat.ticks);
            let root = &self.root;
            let read = || procfs::read_cmdline(root, pid, &p.stat.comm);
            let dirs = &self.install_dirs;
            let reprise = || match p.uid == self.uid && !p.stat.kernel {
                true => procfs::runs_reprise(root, pid, dirs),
                false => Some(false),
            };
            let (cmdline, reprise) = match self.cmdlines.get_mut(&key) {
                Some(seen)
                    if !p.stat.kernel
                        && (seen.comm != p.stat.comm || seen.arg_start != p.stat.arg_start) =>
                {
                    *seen = Seen {
                        cmdline: read(),
                        reprise: reprise(),
                        comm: p.stat.comm.clone(),
                        arg_start: p.stat.arg_start,
                        rereads: REREADS,
                    };
                    (seen.cmdline.clone(), seen.reprise)
                }
                Some(seen) if seen.rereads > 0 => {
                    let now = read();
                    seen.rereads = if now == seen.cmdline {
                        seen.rereads - 1
                    } else {
                        0
                    };
                    seen.cmdline = now;
                    seen.reprise = reprise();
                    (seen.cmdline.clone(), seen.reprise)
                }
                Some(seen) => (seen.cmdline.clone(), seen.reprise),
                None => {
                    let seen = Seen {
                        cmdline: read(),
                        reprise: reprise(),
                        comm: p.stat.comm.clone(),
                        arg_start: p.stat.arg_start,
                        rereads: REREADS,
                    };
                    let got = (seen.cmdline.clone(), seen.reprise);
                    self.cmdlines.insert(key, seen);
                    got
                }
            };
            let read = if self.disk {
                self.elevated.io(pid)
            } else {
                None
            };
            let rates = read.map(|bytes| {
                io.insert(key, bytes);
                let rate =
                    |now: u64, then: u64, s: f64| (now.saturating_sub(then) as f64 / s) as u64;
                match (self.io.get(&key), secs) {
                    (Some(prev), Some(s)) => (
                        rate(bytes.read + bytes.write, prev.read + prev.write, s),
                        rate(bytes.read, prev.read, s),
                        rate(bytes.write, prev.write, s),
                    ),
                    _ => (0, 0, 0),
                }
            });
            let disk = rates.map(|(both, _, _)| both);
            let io_row = read.zip(rates).map(|(bytes, (_, r, w))| Io {
                read_rate: r,
                write_rate: w,
                read: bytes.read,
                write: bytes.write,
            });
            if reprise.is_none() && procfs::is_reprise(Path::new(&cmdline.argv0), dirs) {
                hidden.push(procs.len());
            }
            procs.push(ProcRow {
                pid,
                ppid: p.stat.ppid,
                start: p.stat.start,
                name: procfs::image_name(&p.stat.comm, &cmdline.argv0),
                uid: p.uid,
                user: self
                    .users
                    .entry(p.uid)
                    .or_insert_with(|| lookup(p.uid).unwrap_or_else(|| p.uid.to_string()))
                    .clone(),
                cpu: prev.map_or(0.0, |t| share(t, p.stat.ticks, machine)),
                mem_kb: p.stat.rss_pages * self.page_kb,
                threads: p.stat.threads,
                cmdline: cmdline.line,
                role: cmdline.role,
                hint: cmdline.hint,
                disk,
                io: io_row,
                gpu: None,
                swap_kb: (self.programs && p.uid == self.uid)
                    .then(|| procfs::read_swap(root, pid))
                    .flatten(),
                gpu_mem: None,
                net: None,
                exe: (!p.stat.kernel)
                    .then(|| self.elevated.exe(key, &p.stat.comm, p.stat.arg_start, now))
                    .flatten(),
                reprise: reprise.unwrap_or(false),
            });
        }
        // A confined child hides its program file; it counts when a Reprise process started it
        // from one of Reprise's binaries.
        let marked: HashSet<i32> = procs.iter().filter(|p| p.reprise).map(|p| p.pid).collect();
        for i in hidden {
            procs[i].reprise = marked.contains(&procs[i].ppid);
        }
        self.cmdlines.retain(|k, _| ticks.contains_key(k));
        self.elevated.keep_exes(|k| ticks.contains_key(k));
        self.ticks = ticks;
        self.io = io;
        self.at = Some(now);
        if cpu.is_some() {
            self.cpu = cpu;
        }
        let keys: Vec<(i32, u64)> = procs.iter().map(|p| (p.pid, p.start)).collect();
        let devices = (self.devices.as_mut())
            .map(|d| d.sample(now, &keys))
            .unwrap_or_default();
        if !self.net {
            self.sockets.forget_rates();
        }
        let elevated = &mut self.elevated;
        let net = (sockets.as_deref()).filter(|_| self.net).map(|listed| {
            (self.sockets).read(now, listed.all(), &keys, |unnamed| {
                elevated.socket_owners(now, unnamed, &keys)
            })
        });
        for p in &mut procs {
            p.gpu = devices.proc_gpu.get(&p.pid).copied();
            p.gpu_mem = devices.proc_gpu_mem.get(&p.pid).copied();
            p.net = net
                .as_ref()
                .and_then(|n| n.procs.get(&(p.pid, p.start)).copied());
        }
        let scopes = self.slice.as_deref().map(scopes::read).unwrap_or_default();
        let (windows, listed) = self.windows();
        let sandboxed = (windows.iter().flatten())
            .map(|w| w.pid)
            .filter(|&pid| {
                i32::try_from(pid)
                    .is_ok_and(|p| p != 0 && !scopes.iter().any(|s| s.pids.contains(&p)))
            })
            .filter(|&pid| (self.sandboxed)(pid))
            .collect();
        self.elevated.end();
        let details = self.watcher.collect(&asked, until);
        Snapshot {
            procs,
            details,
            cpu: load,
            cores,
            mem: procfs::read_meminfo(&self.root),
            scopes,
            windows,
            listed,
            sandboxed,
            devices,
            net,
            helper_lost: self.elevated.take_lost(),
        }
    }
}

impl Sampler {
    /// The compositor's windows, asked on a thread of its own: the last list stands while the
    /// answer is late or timed out, and any other failure gives None, which lists every scope.
    /// Returns the list with when it was asked ([`Snapshot::listed`]).
    fn windows(&mut self) -> (Option<Vec<AppWindow>>, Option<Instant>) {
        let Some(ask) = self.ask_windows else {
            return (None, None);
        };
        let (at, asked) = self.asked.get_or_insert_with(|| {
            // Stamped before the thread starts, so `listed` never postdates the ask.
            let at = Instant::now();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(ask());
            });
            (at, rx)
        });
        let at = *at;
        match asked.recv_timeout(self.windows_wait) {
            Err(RecvTimeoutError::Timeout) => return (self.windows.clone(), self.listed),
            Err(RecvTimeoutError::Disconnected) | Ok(Err(NoList::Late)) => {}
            Ok(Ok(w)) => (self.windows, self.listed) = (Some(w), Some(at)),
            Ok(Err(NoList::Failed)) => (self.windows, self.listed) = (None, Some(at)),
        }
        self.asked = None;
        (self.windows.clone(), self.listed)
    }
}

/// The compositor's answer to a window list ask.
type WindowList = Result<Vec<AppWindow>, NoList>;

/// Why the compositor gave no window list.
#[derive(Clone, Copy, Debug)]
enum NoList {
    /// The call timed out: the compositor may answer later.
    Late,
    /// It can't say: not Reprise, or too old to know the call.
    Failed,
}

/// How long a sample waits for the compositor's windows before it takes the last list.
const WINDOWS_WAIT: Duration = Duration::from_millis(200);

/// Whether process `pid` runs in a Flatpak or snap sandbox, by the rules the compositor's sandbox
/// filter reads ([`reprisebus::peer::placement`]); one gone or hiding in a pid namespace counts.
fn sandboxed(pid: u32) -> bool {
    let (Ok(fd), Ok(p)) = (reprisebus::pidfd::open(pid), i32::try_from(pid)) else {
        return true;
    };
    !matches!(
        reprisebus::peer::placement(fd.as_fd(), p, Path::new("/proc")),
        reprisebus::peer::Placement::Host { .. }
    )
}

/// The socket uid whose processes' `fd` folders we may read: our own, or any as root.
fn readable_uid() -> Option<u32> {
    // SAFETY: geteuid has no failure case and touches no memory.
    let uid = unsafe { libc::geteuid() };
    (uid != 0).then_some(uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn t(total: u64, idle: u64) -> CpuTimes {
        CpuTimes { total, idle }
    }

    #[test]
    fn load_is_the_share_not_spent_idle_between_two_readings() {
        assert_eq!(busy(t(1000, 800), t(1400, 900)), 0.75);
        assert_eq!(busy(t(1000, 800), t(1000, 800)), 0.0, "no time passed");
        assert_eq!(
            busy(t(1000, 800), t(1100, 950)),
            0.0,
            "idle past total is clamped"
        );
    }

    #[test]
    fn a_process_share_is_of_every_core_together() {
        assert_eq!(share(100, 150, 400), 12.5);
        assert_eq!(share(100, 100, 400), 0.0);
        assert_eq!(
            share(100, 90, 400),
            0.0,
            "a counter going back reads as idle"
        );
        assert_eq!(share(0, 10, 0), 0.0);
    }

    fn stat(pid: i32, comm: &str, ticks: u64, start: u64) -> String {
        format!("{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0 3 0 {start} 1000 250 0")
    }

    fn write(root: &Path, cpu: &str, procs: &[(i32, String)]) {
        std::fs::write(root.join("stat"), cpu).unwrap();
        std::fs::write(
            root.join("meminfo"),
            "MemTotal: 1000 kB\nMemAvailable: 250 kB\n",
        )
        .unwrap();
        for (pid, s) in procs {
            let d = root.join(pid.to_string());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("stat"), s).unwrap();
            std::fs::write(d.join("cmdline"), format!("prog{pid}\0-x\0")).unwrap();
        }
    }

    #[test]
    fn a_new_process_reads_its_command_line_again_until_it_changes_once() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 100 0 0 900 0 0 0 0\ncpu0 100 0 0 900 0 0 0 0\n";
        write(
            r,
            cpu,
            &[
                (20, stat(20, "chromium", 1, 5)),
                (21, stat(21, "chromium", 1, 6)),
            ],
        );
        let set = |pid: i32, line: &str| {
            std::fs::write(r.join(pid.to_string()).join("cmdline"), line).unwrap();
        };
        let marks = "--crashpad-handler-pid=9 --field-trial-handle=3,i,1,2,262144";
        // A zygote's child before it retitles itself, and a child forked before its exec.
        set(
            20,
            &format!("/usr/lib/chromium/chromium --type=zygote {marks}\0"),
        );
        set(21, "/usr/lib/chromium/chromium\0https://example.org/\0");
        let mut s = Sampler::new(r, None, HashMap::new());
        let role = |snap: &Snapshot, pid: i32| {
            (snap.procs.iter().find(|p| p.pid == pid))
                .map(|p| (p.role.clone(), p.hint.clone()))
                .unwrap()
        };
        let first = s.sample();
        assert_eq!(role(&first, 20).0, Some(Role::Zygote));
        assert_eq!(role(&first, 21), (None, Some("example.org".into())));
        set(
            20,
            &format!("/usr/lib/chromium/chromium --type=renderer {marks}\0"),
        );
        set(
            21,
            &format!("/usr/lib/chromium/chromium\0--type=gpu-process\0{marks}\0"),
        );
        let next = s.sample();
        assert_eq!(
            role(&next, 20).0,
            Some(Role::Renderer),
            "the retitle is read"
        );
        assert_eq!(role(&next, 21), (Some(Role::Gpu), None), "the exec is read");
        set(
            20,
            &format!("/usr/lib/chromium/chromium --type=zygote {marks}\0"),
        );
        assert_eq!(
            role(&s.sample(), 20).0,
            Some(Role::Renderer),
            "a command line that changed once is kept"
        );
    }

    #[test]
    fn a_process_that_execs_after_its_rereads_reads_its_new_name_and_command_line() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 100 0 0 900 0 0 0 0\ncpu0 100 0 0 900 0 0 0 0\n";
        let helper = "/usr/lib/reprise/reprise-taskmgr-helper";
        write(r, cpu, &[(30, stat(30, "pkexec", 1, 5))]);
        let cmdline = r.join("30").join("cmdline");
        std::fs::write(&cmdline, format!("pkexec\0{helper}\0")).unwrap();
        let mut s = Sampler::new(r, None, HashMap::new());
        for _ in 0..=REREADS {
            s.sample();
        }
        write(r, cpu, &[(30, stat(30, "reprise-taskmgr", 1, 5))]);
        std::fs::write(&cmdline, format!("{helper}\0--serve\0")).unwrap();
        let snap = s.sample();
        let p = snap.procs.iter().find(|p| p.pid == 30).unwrap();
        assert_eq!(p.name, "reprise-taskmgr-helper");
        assert_eq!(p.cmdline, format!("{helper} --serve"));
    }

    #[test]
    fn a_process_with_a_cut_name_is_listed() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 100 0 0 900 0 0 0 0\ncpu0 100 0 0 900 0 0 0 0\n";
        write(r, cpu, &[(42, stat(42, "x", 1, 5))]);
        let file = "программа";
        let mut line = b"42 (".to_vec();
        line.extend_from_slice(&file.as_bytes()[..15]);
        line.extend_from_slice(b") S 1 1 1 0 -1 0 0 0 0 0 1 0 0 0 20 0 3 0 5 1000 250 0");
        std::fs::write(r.join("42/stat"), line).unwrap();
        std::fs::write(r.join("42/cmdline"), format!("/tmp/{file}\0")).unwrap();
        let snap = Sampler::new(r, None, HashMap::new()).sample();
        let p = snap.procs.iter().find(|p| p.pid == 42).unwrap();
        assert_eq!(p.name, file);
    }

    /// A whole stat line with stat's `flags` and `arg_start`.
    fn stat_exec(pid: i32, comm: &str, flags: u64, arg_start: u64) -> String {
        let zeros = vec!["0"; 23].join(" ");
        format!(
            "{pid} ({comm}) S 2 0 0 0 -1 {flags} 0 0 0 0 1 0 0 0 20 0 1 0 5 0 0 {zeros} {arg_start}"
        )
    }

    #[test]
    fn an_exec_that_keeps_the_comm_is_seen_by_its_moved_argv() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 100 0 0 900 0 0 0 0\ncpu0 100 0 0 900 0 0 0 0\n";
        let cmdline = r.join("30").join("cmdline");
        let run = |arg_start: u64, script: &str| {
            write(r, cpu, &[(30, stat_exec(30, "python3", 0, arg_start))]);
            std::fs::write(&cmdline, format!("python3\0{script}\0")).unwrap();
        };
        run(0x7ffd_0000, "a.py");
        let mut s = Sampler::new(r, None, HashMap::new());
        for _ in 0..=REREADS {
            s.sample();
        }
        run(0x7ffe_0000, "b.py");
        let snap = s.sample();
        let p = snap.procs.iter().find(|p| p.pid == 30).unwrap();
        assert_eq!(p.cmdline, "python3 b.py");
    }

    #[test]
    fn a_kernel_thread_whose_comm_changes_is_not_read_again() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 100 0 0 900 0 0 0 0\ncpu0 100 0 0 900 0 0 0 0\n";
        let kworker = |queue: &str| {
            let comm = format!("kworker/u16:3-{queue}");
            write(r, cpu, &[(40, stat_exec(40, &comm, 0x0020_0040, 0))]);
        };
        kworker("events_unbound");
        let mut s = Sampler::new(r, None, HashMap::new());
        for _ in 0..=REREADS {
            s.sample();
        }
        kworker("kcryptd");
        std::fs::write(r.join("40").join("cmdline"), "reread").unwrap();
        let snap = s.sample();
        let p = snap.procs.iter().find(|p| p.pid == 40).unwrap();
        assert_eq!(p.cmdline, "prog40 -x", "the command line read first");
    }

    #[test]
    fn a_kernel_thread_whose_comm_changes_never_asks_the_helper_for_its_file() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 100 0 0 900 0 0 0 0\ncpu0 100 0 0 900 0 0 0 0\n";
        let asks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = std::sync::Arc::clone(&asks);
        let helper = elevated::tests::served_with(r, move |asked| {
            counted.fetch_add(usize::from(asked), std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
        let mut s = Sampler::new(r, None, HashMap::new());
        s.elevated.set_helper(Some(helper));
        for queue in ["events_unbound", "kcryptd", "writeback", "mm_percpu_wq"] {
            let comm = format!("kworker/u16:3-{queue}");
            write(r, cpu, &[(40, stat_exec(40, &comm, 0x0020_0040, 0))]);
            let snap = s.sample();
            assert!(
                snap.procs.iter().any(|p| p.pid == 40),
                "the kworker is listed"
            );
        }
        assert_eq!(
            asks.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "a kernel thread has no program file to ask for"
        );
    }

    #[test]
    fn cpu_shares_come_from_the_ticks_between_two_samples() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        write(
            r,
            "cpu 100 0 0 900 0 0 0 0\ncpu0 50 0 0 450 0 0 0 0\ncpu1 50 0 0 450 0 0 0 0\n",
            &[(10, stat(10, "busy", 100, 5)), (11, stat(11, "idle", 7, 6))],
        );
        let owner = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(r).unwrap());
        let mut s = Sampler::new(r, None, HashMap::from([(owner, "u".into())]));
        let first = s.sample();
        assert_eq!(first.cpu, None, "nothing to measure against yet");
        assert!(first.procs.iter().all(|p| p.cpu == 0.0));
        write(
            r,
            "cpu 300 0 0 1100 0 0 0 0\ncpu0 250 0 0 450 0 0 0 0\ncpu1 50 0 0 650 0 0 0 0\n",
            &[(10, stat(10, "busy", 300, 5)), (11, stat(11, "idle", 7, 6))],
        );
        let next = s.sample();
        assert_eq!(next.cpu, Some(0.5));
        assert_eq!(next.cores, [1.0, 0.0]);
        let busy = next.procs.iter().find(|p| p.pid == 10).unwrap();
        assert_eq!(busy.cpu, 50.0, "200 of the machine's 400 ticks");
        assert_eq!(busy.cmdline, "prog10 -x");
        assert_eq!(busy.mem_kb, 250 * s.page_kb);
        assert_eq!(busy.user, "u");
        assert_eq!(next.mem.used(), 750);
    }

    #[test]
    fn a_reused_pid_starts_over() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = |n: u64| format!("cpu {n} 0 0 1000 0 0 0 0\n");
        write(r, &cpu(0), &[(10, stat(10, "old", 500, 5))]);
        let mut s = Sampler::new(r, None, HashMap::new());
        s.sample();
        write(r, &cpu(100), &[(10, stat(10, "new", 20, 99))]);
        let p = s.sample().procs.remove(0);
        assert_eq!(p.name, "new");
        assert_eq!(p.cpu, 0.0, "not measured against the old process");
        assert_eq!(
            p.user,
            p.uid.to_string(),
            "an unknown uid reads as its number"
        );
    }

    #[test]
    fn the_socket_list_is_read_once_a_sample_for_the_sheets_and_the_networking_page() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static LISTS: AtomicUsize = AtomicUsize::new(0);
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let procs = [(10, stat(10, "a", 0, 5)), (11, stat(11, "b", 0, 6))];
        write(r, "cpu 0 0 0 1000 0 0 0 0\n", &procs);
        for pid in [10, 11] {
            let fd = r.join(pid.to_string()).join("fd");
            std::fs::create_dir(&fd).unwrap();
            std::os::unix::fs::symlink(format!("socket:[{}]", 100 + pid), fd.join("3")).unwrap();
        }
        let mut s = Sampler::new(r, None, HashMap::new());
        s.list_sockets = || {
            LISTS.fetch_add(1, SeqCst);
            Ok(Vec::new())
        };
        let watch = |sockets| {
            [(10, 5), (11, 6)]
                .map(|key| Watch { key, sockets })
                .to_vec()
        };
        s.watch = watch(false);
        s.sample();
        assert_eq!(LISTS.load(SeqCst), 0, "no sheet shows its sockets");
        s.watch = watch(true);
        let snap = s.sample();
        assert_eq!(snap.details.len(), 2);
        assert_eq!(LISTS.load(SeqCst), 1, "one list for both sheets");
        s.sample();
        assert_eq!(LISTS.load(SeqCst), 2, "a list a sample");
        s.net = true;
        let snap = s.sample();
        assert_eq!(
            LISTS.load(SeqCst),
            3,
            "one list for the sheets and the page"
        );
        assert!(snap.net.is_some());
        s.watch.clear();
        s.sample();
        assert_eq!(LISTS.load(SeqCst), 4, "the page alone lists them too");
    }

    #[test]
    fn with_networking_on_the_socket_list_is_taken_before_the_sheets_are_read() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static LISTS: AtomicUsize = AtomicUsize::new(0);
        static SEEN: AtomicUsize = AtomicUsize::new(usize::MAX);
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        write(r, "cpu 0 0 0 1000 0 0 0 0\n", &[(10, stat(10, "a", 0, 5))]);
        let mut s = Sampler::new(r, None, HashMap::new());
        s.list_sockets = || {
            LISTS.fetch_add(1, SeqCst);
            Ok(Vec::new())
        };
        s.watcher = Watcher::new(std::sync::Arc::new(|_, _| {
            SEEN.store(LISTS.load(SeqCst), SeqCst);
            Some(Reading::default())
        }));
        s.watch = vec![Watch {
            key: (10, 5),
            sockets: false,
        }];
        s.net = true;
        s.sample();
        assert_eq!(
            (LISTS.load(SeqCst), SEEN.load(SeqCst)),
            (1, 1),
            "listed before the sheet's read began"
        );
    }

    #[test]
    fn a_stuck_details_read_holds_up_neither_the_list_nor_the_other_sheets() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let procs = [(10, stat(10, "stuck", 0, 5)), (11, stat(11, "fine", 0, 6))];
        write(r, "cpu 0 0 0 1000 0 0 0 0\n", &procs);
        let mut s = Sampler::new(r, None, HashMap::new());
        let (release, gate) = channel::<()>();
        let gate = std::sync::Mutex::new(gate);
        let (returned, stuck_returned) = channel::<()>();
        s.watcher = Watcher::new(std::sync::Arc::new(move |key: Key, _| {
            if key.0 == 10 {
                let _ = gate.lock().unwrap().recv();
                let _ = returned.send(());
            }
            Some(Reading::default())
        }));
        let (stuck, fine) = ((10, 5), (11, 6));
        let watch = |key| Watch {
            key,
            sockets: false,
        };
        s.watch = vec![watch(stuck), watch(fine)];
        let mut fine_read = 0;
        for _ in 0..3 {
            let at = Instant::now();
            let snap = s.sample();
            assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
            assert_eq!(snap.procs.len(), 2, "the list keeps updating");
            assert!(!snap.details.contains_key(&stuck));
            fine_read += usize::from(snap.details.contains_key(&fine));
        }
        assert!(
            fine_read >= 2,
            "the other sheet keeps updating: {fine_read} of 3"
        );

        s.watch = vec![watch(fine)];
        s.sample();
        s.watch = vec![watch(stuck), watch(fine)];
        s.sample();
        assert_eq!(
            s.watcher.threads(),
            2,
            "a sheet closed and opened again on a stuck process waits for its thread"
        );
        drop(release);
        let until = Instant::now() + Duration::from_secs(5);
        (stuck_returned.recv_timeout(Duration::from_secs(5))).expect("the stuck read returns");
        let mut read = false;
        while !read && Instant::now() < until {
            read = s.sample().details.contains_key(&stuck);
        }
        assert!(read, "read again once the stuck read returns");
    }

    #[test]
    fn gpu_shares_are_read_only_for_the_gpu_column() {
        let root = tempfile::tempdir().unwrap();
        let proc = root.path().join("proc");
        std::fs::create_dir_all(&proc).unwrap();
        let cpu = "cpu 0 0 0 1000 0 0 0 0\n";
        write(
            &proc,
            cpu,
            &[(10, stat(10, "game", 1, 5)), (11, stat(11, "shell", 1, 6))],
        );
        std::fs::create_dir_all(proc.join("10/fd")).unwrap();
        std::fs::create_dir_all(proc.join("10/fdinfo")).unwrap();
        std::os::unix::fs::symlink("/dev/dri/renderD128", proc.join("10/fd/3")).unwrap();
        let fdinfo = |ns: u64| {
            format!(
                "drm-driver:\ti915\ndrm-client-id:\t4\ndrm-pdev:\t0000:00:02.0\n\
                 drm-engine-render:\t{ns} ns\ndrm-resident-system0:\t64 KiB\n"
            )
        };
        std::fs::write(proc.join("10/fdinfo/3"), fdinfo(0)).unwrap();
        let mut s = Sampler {
            devices: Some(devices::Sampler::new(root.path())),
            ..Sampler::new(&proc, None, HashMap::new())
        };
        let t0 = Instant::now();
        let gpu = |snap: &Snapshot, pid: i32| snap.procs.iter().find(|p| p.pid == pid).unwrap().gpu;
        s.sample_at(t0);
        std::fs::write(proc.join("10/fdinfo/3"), fdinfo(500_000_000)).unwrap();
        let hidden = s.sample_at(t0 + std::time::Duration::from_secs(1));
        assert_eq!(gpu(&hidden, 10), None, "the column is hidden");
        let mem =
            |snap: &Snapshot, pid: i32| snap.procs.iter().find(|p| p.pid == pid).unwrap().gpu_mem;
        assert_eq!(mem(&hidden, 10), None, "nor is its memory read");
        s.devices.as_mut().unwrap().proc_gpu = true;
        s.sample_at(t0 + std::time::Duration::from_secs(2));
        std::fs::write(proc.join("10/fdinfo/3"), fdinfo(750_000_000)).unwrap();
        let next = s.sample_at(t0 + std::time::Duration::from_secs(3));
        assert_eq!(
            gpu(&next, 10),
            Some(0.25),
            "a quarter second busy in a second"
        );
        assert_eq!(gpu(&next, 11), None, "no DRM client");
        assert_eq!((mem(&next, 10), mem(&next, 11)), (Some(64 * 1024), None));
    }

    #[test]
    fn reprises_binaries_are_marked_by_program_file_for_the_users_own_processes() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 0 0 0 1000 0 0 0 0\n";
        let procs = |child: &str| {
            [
                (10, stat(10, "reprise", 1, 5)),
                (11, stat(11, "reprise-sound", 1, 6)),
                (12, stat(12, child, 1, 7)),
            ]
        };
        write(r, cpu, &procs("reprise"));
        let exe = |pid: i32, to: &str| {
            let link = r.join(format!("{pid}/exe"));
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(to, link).unwrap();
        };
        exe(10, "/usr/bin/reprise");
        exe(11, "/home/u/bin/reprise-sound");
        exe(12, "/usr/bin/reprise");
        let sampler = || Sampler {
            install_dirs: vec![PathBuf::from("/usr/bin")],
            ..Sampler::new(r, None, HashMap::new())
        };
        let marks = |s: &mut Sampler| {
            let mut procs = s.sample().procs;
            procs.sort_by_key(|p| p.pid);
            procs.iter().map(|p| p.reprise).collect::<Vec<_>>()
        };
        let mut s = sampler();
        assert_eq!(
            marks(&mut s),
            [true, false, true],
            "the child before its exec"
        );
        write(r, cpu, &procs("Xwayland"));
        exe(12, "/usr/bin/Xwayland");
        assert_eq!(
            marks(&mut s),
            [true, false, false],
            "the child after its exec"
        );
        let mut other = sampler();
        other.uid += 1;
        assert_eq!(marks(&mut other), [false; 3], "another user's processes");
    }

    #[test]
    fn a_hidden_program_file_counts_as_reprises_when_a_reprise_parent_started_one_of_its_binaries()
    {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let child = |pid: i32, ppid: i32| {
            format!("{pid} (child) S {ppid} 1 1 0 -1 0 0 0 0 0 1 0 0 0 20 0 3 0 {pid} 1000 250 0")
        };
        write(
            r,
            "cpu 0 0 0 1000 0 0 0 0\n",
            &[
                (10, stat(10, "reprise", 1, 5)),
                (13, child(13, 10)),
                (14, child(14, 10)),
                (15, child(15, 1)),
            ],
        );
        std::os::unix::fs::symlink("/usr/bin/reprise", r.join("10/exe")).unwrap();
        let argv = |pid: i32, argv0: &str| {
            std::fs::write(
                r.join(format!("{pid}/cmdline")),
                format!("{argv0}\0--serve\0"),
            )
            .unwrap();
        };
        argv(13, "/usr/bin/reprise-decode");
        argv(14, "/usr/bin/Xwayland");
        argv(15, "/usr/bin/reprise-decode");
        let mut s = Sampler {
            install_dirs: vec![PathBuf::from("/usr/bin")],
            ..Sampler::new(r, None, HashMap::new())
        };
        let mut procs = s.sample().procs;
        procs.sort_by_key(|p| p.pid);
        let marks: Vec<bool> = procs.iter().map(|p| p.reprise).collect();
        assert_eq!(
            marks,
            [true, true, false, false],
            "a hidden child counts only with a Reprise binary as argv0 and a Reprise parent"
        );
    }

    #[test]
    fn swap_is_read_only_for_applications_and_the_users_own_processes() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        write(
            r,
            "cpu 0 0 0 1000 0 0 0 0\n",
            &[(10, stat(10, "editor", 1, 5))],
        );
        std::fs::write(r.join("10/status"), "Name:\teditor\nVmSwap:\t  2048 kB\n").unwrap();
        let mut s = Sampler::new(r, None, HashMap::new());
        let swap = |s: &mut Sampler| s.sample().procs[0].swap_kb;
        assert_eq!(swap(&mut s), None, "Applications is not shown");
        s.programs = true;
        assert_eq!(swap(&mut s), Some(2048));
        s.uid += 1;
        assert_eq!(swap(&mut s), None, "another user's process is not listed");
    }

    #[test]
    fn disk_rates_are_read_only_for_the_disk_column_and_blank_where_unreadable() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let cpu = "cpu 0 0 0 1000 0 0 0 0\n";
        write(
            r,
            cpu,
            &[
                (10, stat(10, "writer", 1, 5)),
                (11, stat(11, "other", 1, 6)),
            ],
        );
        let io = |bytes: u64| format!("read_bytes: 0\nwrite_bytes: {bytes}\n");
        let io_of =
            |snap: &Snapshot, pid: i32| snap.procs.iter().find(|p| p.pid == pid).unwrap().io;
        std::fs::write(r.join("10/io"), io(1 << 20)).unwrap();
        let mut s = Sampler::new(r, None, HashMap::new());
        let t0 = Instant::now();
        let disk =
            |snap: &Snapshot, pid: i32| snap.procs.iter().find(|p| p.pid == pid).unwrap().disk;
        assert_eq!(disk(&s.sample_at(t0), 10), None, "the column is hidden");
        s.disk = true;
        let first = s.sample_at(t0 + std::time::Duration::from_secs(1));
        assert_eq!(disk(&first, 10), Some(0), "nothing to measure against yet");
        assert_eq!(
            io_of(&first, 10),
            Some(Io {
                write: 1 << 20,
                ..Io::default()
            }),
            "the totals show from the first reading"
        );
        std::fs::write(r.join("10/io"), "read_bytes: 4096\nwrite_bytes: 3145728\n").unwrap();
        let next = s.sample_at(t0 + std::time::Duration::from_secs(3));
        assert_eq!(
            disk(&next, 10),
            Some((1 << 20) + 2048),
            "2 MiB and 4 KiB over 2 s"
        );
        assert_eq!(
            io_of(&next, 10),
            Some(Io {
                read_rate: 2048,
                write_rate: 1 << 20,
                read: 4096,
                write: 3 << 20,
            }),
            "each direction over the same 2 s"
        );
        assert_eq!(disk(&next, 11), None, "no io file to read");
        assert_eq!(io_of(&next, 11), None);
    }

    #[test]
    fn only_window_clients_in_no_scope_are_looked_up_for_a_sandbox() {
        let root = tempfile::tempdir().unwrap();
        let slice = root.path().join("app.slice");
        let unit = slice.join("app-reprise-org.kde.ark-1ax2x3.scope");
        std::fs::create_dir_all(&unit).unwrap();
        std::fs::write(unit.join("cgroup.procs"), "41\n").unwrap();
        let mut s = Sampler {
            ask_windows: Some(|| {
                Ok(vec![
                    crate::tests::window("org.kde.ark", 41),
                    crate::tests::window("flatpak", 50),
                    crate::tests::window("host", 60),
                    crate::tests::window("unknown", 0),
                ])
            }),
            windows_wait: ANSWER_WAIT,
            sandboxed: |pid| {
                assert!(pid == 50 || pid == 60, "pid {pid} is looked up");
                pid == 50
            },
            ..Sampler::new(root.path(), Some(slice), HashMap::new())
        };
        assert_eq!(s.sample().sandboxed, HashSet::from([50]));
    }

    /// A window list wait that an ask answered on a free thread cannot miss.
    const ANSWER_WAIT: Duration = Duration::from_secs(30);

    /// What each window list ask answers in turn, after how many milliseconds.
    static ANSWERS: std::sync::Mutex<VecDeque<(u64, WindowList)>> =
        std::sync::Mutex::new(VecDeque::new());
    /// When each window list ask began, in turn.
    static BEGAN: std::sync::Mutex<Vec<Instant>> = std::sync::Mutex::new(Vec::new());

    #[test]
    fn a_late_window_list_keeps_the_last_one_and_holds_no_sample_up() {
        let root = tempfile::tempdir().unwrap();
        let first = vec![crate::tests::window("first", 1)];
        let next = vec![crate::tests::window("next", 2)];
        ANSWERS.lock().unwrap().extend([
            (0, Ok(first.clone())),
            (2000, Ok(next.clone())),
            (0, Err(NoList::Late)),
            (0, Err(NoList::Failed)),
        ]);
        let mut s = Sampler {
            ask_windows: Some(|| {
                BEGAN.lock().unwrap().push(Instant::now());
                let (ms, got) = ANSWERS.lock().unwrap().pop_front().unwrap();
                std::thread::sleep(Duration::from_millis(ms));
                got
            }),
            windows_wait: ANSWER_WAIT,
            ..Sampler::new(root.path(), None, HashMap::new())
        };
        let first_asked = Instant::now();
        let got = s.sample();
        assert_eq!(got.windows, Some(first.clone()));
        let listed = got.listed.expect("a list says when it was asked");
        assert!(listed >= first_asked);
        let asked = Instant::now();
        s.windows_wait = WINDOWS_WAIT;
        let got = s.sample();
        s.windows_wait = ANSWER_WAIT;
        assert_eq!(
            (got.windows, got.listed),
            (Some(first.clone()), Some(listed)),
            "a slow answer leaves the last list, asked when it was, and does not hold the sample up"
        );
        loop {
            let got = s.sample();
            if got.windows == Some(next.clone()) {
                let late = got.listed.expect("the late list says when it was asked");
                let began = BEGAN.lock().unwrap()[1];
                assert!(
                    asked <= late && late <= began,
                    "the late list is stamped when it was asked, before its answer began"
                );
                break;
            }
            assert!(
                asked.elapsed() < Duration::from_secs(10),
                "the slow answer is taken once it comes"
            );
        }
        assert_eq!(
            s.sample().windows,
            Some(next),
            "a timed-out call leaves the last list"
        );
        assert_eq!(s.sample().windows, None, "a failure lists every scope");
        assert!(ANSWERS.lock().unwrap().is_empty(), "one ask at a time");
    }
}
