//! One process read for its details sheet, on its own thread ([`crate::sample::watch`]): the
//! `/proc/<pid>` files the process list leaves alone, each parsed by a pure function. A file
//! `/proc` refuses (another user's process) reads as [`Got::Denied`], one a process has none of
//! (a kernel thread's program file) as [`Got::Absent`].

use std::ffi::CStr;
use std::io::{ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use reprisebus::peer::Placement;

use crate::procfs::{self, IoBytes};

/// What a file gave for one field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Got<T> {
    Value(T),
    Denied,
    #[default]
    Absent,
}

impl<T> Got<T> {
    fn of(r: std::io::Result<T>) -> Got<T> {
        match r {
            Ok(v) => Got::Value(v),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => Got::Denied,
            Err(_) => Got::Absent,
        }
    }

    fn and_then<U>(self, f: impl FnOnce(T) -> Option<U>) -> Got<U> {
        match self {
            Got::Value(v) => f(v).map_or(Got::Absent, Got::Value),
            Got::Denied => Got::Denied,
            Got::Absent => Got::Absent,
        }
    }
}

/// `/proc/<pid>/status`'s memory lines, in KiB, and whether it runs in a pid namespace below
/// ours. A kernel thread has no memory lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub rss: Option<u64>,
    pub peak: Option<u64>,
    pub swap: Option<u64>,
    pub nested: bool,
}

pub fn parse_status(s: &str) -> Status {
    let kb = |name: &str| {
        let v = s
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?;
        v.split_whitespace().next()?.parse::<u64>().ok()
    };
    let nspid = s.lines().find_map(|l| l.strip_prefix("NSpid:"));
    Status {
        rss: kb("VmRSS"),
        peak: kb("VmHWM"),
        swap: kb("VmSwap"),
        nested: nspid.is_some_and(|v| v.split_whitespace().count() > 1),
    }
}

/// `/proc/<pid>/smaps_rollup`'s sums, in KiB: what it has resident, its proportional share of
/// that, and the resident pages only it maps and those other processes map too. None for a
/// kernel thread, whose file is empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rollup {
    pub rss: u64,
    pub pss: u64,
    pub private: u64,
    pub shared: u64,
}

pub fn parse_rollup(s: &str) -> Option<Rollup> {
    let kb = |name: &str| {
        let v = s
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?;
        v.split_whitespace().next()?.parse::<u64>().ok()
    };
    Some(Rollup {
        rss: kb("Rss")?,
        pss: kb("Pss")?,
        private: kb("Private_Clean")? + kb("Private_Dirty")?,
        shared: kb("Shared_Clean")? + kb("Shared_Dirty")?,
    })
}

/// The systemd unit a `/proc/<pid>/cgroup` text puts its process in: the last `.service` or
/// `.scope` of its path. None for the root cgroup, as kernel threads have.
pub fn parse_unit(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    path.rsplit('/')
        .find(|p| p.ends_with(".service") || p.ends_with(".scope"))
        .map(str::to_string)
}

/// `/proc/stat`'s `btime`: when the machine booted, in seconds since the epoch.
pub fn parse_btime(s: &str) -> Option<u64> {
    s.lines()
        .find_map(|l| l.strip_prefix("btime ")?.trim().parse().ok())
}

/// `/proc/<pid>/oom_score`: how likely the kernel picks it when memory runs out, 0 to 2000.
pub fn parse_oom_score(s: &str) -> Option<u32> {
    s.trim().parse().ok()
}

/// The sandbox a process runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sandbox {
    None,
    Flatpak(Option<String>),
    Snap(Option<String>),
    /// A pid namespace, a mount namespace and a root of its own, no Flatpak's or snap's.
    Container,
    /// A pid namespace of its own without the rest of a container, as a browser's sandboxed
    /// processes and a service with `PrivatePIDs=` run in; or a container `/proc` hides.
    Namespace,
}

/// The sandbox [`reprisebus::peer::placement`] tells, else the status's `NSpid` (`nested`) and
/// whether its mount namespace and root differ from ours (`contained`). A process whose root
/// `/proc` hides, outside a pid namespace of its own, is not told apart.
pub fn sandbox(placement: Placement, nested: bool, contained: bool) -> Got<Sandbox> {
    match placement {
        Placement::Flatpak { app_id } => Got::Value(Sandbox::Flatpak(app_id)),
        Placement::Snap { app_id } => Got::Value(Sandbox::Snap(app_id)),
        _ if nested && contained => Got::Value(Sandbox::Container),
        _ if nested => Got::Value(Sandbox::Namespace),
        Placement::Host { .. } => Got::Value(Sandbox::None),
        Placement::Unknown => Got::Denied,
    }
}

/// `/proc/<pid>` held open. Once that process is reaped a read through it fails, also after its
/// pid is reused, so every file one reading takes is the same process's.
struct Dir(std::fs::File);

impl Dir {
    fn open(path: &Path) -> std::io::Result<Dir> {
        std::fs::File::open(path).map(Dir)
    }

    fn bytes(&self, name: &CStr) -> std::io::Result<Vec<u8>> {
        // SAFETY: openat takes an open directory fd and a nul-terminated name.
        let fd = unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: openat returned a new fd that nothing else owns.
        let mut f = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        Ok(b)
    }

    fn text(&self, name: &CStr) -> std::io::Result<String> {
        String::from_utf8(self.bytes(name)?)
            .map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))
    }

    fn link(&self, name: &CStr) -> std::io::Result<PathBuf> {
        let mut buf = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: the buffer holds buf.len() bytes; readlinkat writes at most that many.
        let n = unsafe {
            libc::readlinkat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        let n = usize::try_from(n).map_err(|_| std::io::Error::last_os_error())?;
        buf.truncate(n);
        Ok(PathBuf::from(std::ffi::OsString::from_vec(buf)))
    }

    /// The device and inode of what link `name` leads to.
    fn target(&self, name: &CStr) -> Option<(u64, u64)> {
        // SAFETY: an all-zero stat is a valid value for fstatat to fill.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: fstatat takes an open directory fd, a nul-terminated name and a stat to fill.
        let r = unsafe { libc::fstatat(self.0.as_raw_fd(), name.as_ptr(), &mut st, 0) };
        (r == 0).then_some((st.st_dev, st.st_ino))
    }

    /// Whether its mount namespace and its root both differ from ours: false where `/proc`
    /// hides either.
    fn contained(&self) -> bool {
        let ours = |p: &str| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        let differs = |name: &CStr, p: &str| matches!((self.target(name), ours(p)), (Some(a), Some(b)) if a != b);
        differs(c"ns/mnt", "/proc/self/ns/mnt") && differs(c"root", "/")
    }
}

/// One process, as its sheet shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub ppid: i32,
    pub state: char,
    pub priority: i64,
    pub nice: i64,
    /// User and system time, in seconds.
    pub user_secs: u64,
    pub system_secs: u64,
    /// How long it has run, in seconds.
    pub run_secs: u64,
    /// When it started, in seconds since the epoch; None without the boot time.
    pub started: Option<u64>,
    pub minflt: u64,
    pub majflt: u64,
    pub exe: Got<PathBuf>,
    pub cwd: Got<PathBuf>,
    pub argv: Vec<String>,
    pub unit: Option<String>,
    pub sandbox: Got<Sandbox>,
    pub status: Status,
    pub rollup: Got<Rollup>,
    pub io: Got<IoBytes>,
    pub oom_score: Option<u32>,
}

/// How [`Reader::read`] reads: the clock tick rate, the boot time, and where a process runs
/// ([`sandbox`]).
#[derive(Clone, Copy)]
pub struct Reader {
    pub hz: u64,
    /// When the machine booted, in seconds since the epoch.
    pub boot: Option<u64>,
    pub placement: fn(i32) -> Placement,
}

impl Reader {
    pub fn system() -> Reader {
        // SAFETY: sysconf only reads a configuration value.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        Reader {
            hz: u64::try_from(hz).ok().filter(|h| *h > 0).unwrap_or(100),
            boot: Reader::boot_at(Path::new("/proc")),
            placement: |pid| {
                let fd = u32::try_from(pid)
                    .ok()
                    .and_then(|p| reprisebus::pidfd::open(p).ok());
                fd.map_or(Placement::Unknown, |fd| {
                    reprisebus::peer::placement(fd.as_fd(), pid, Path::new("/proc"))
                })
            },
        }
    }

    /// The `btime` of `root`'s (`/proc`'s) `stat`.
    pub fn boot_at(root: &Path) -> Option<u64> {
        let stat = std::fs::read_to_string(root.join("stat")).ok()?;
        parse_btime(&stat)
    }

    /// Process `pid` under `root` (`/proc`), while it is the one that started at `start` clock
    /// ticks after boot, with the machine up `uptime` seconds; None once it has ended.
    pub fn read(&self, root: &Path, pid: i32, start: u64, uptime: u64) -> Option<Reading> {
        let dir = root.join(pid.to_string());
        let fd = Dir::open(&dir).ok()?;
        let stat = || {
            let s = procfs::parse_stat(&fd.text(c"stat").ok()?)?;
            (s.start == start).then_some(s)
        };
        stat()?;
        let text = |name: &CStr| fd.text(name);
        let status = text(c"status")
            .map(|s| parse_status(&s))
            .unwrap_or_default();
        let argv = fd
            .bytes(c"cmdline")
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .split('\0')
                    .filter(|a| !a.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let nested = status.nested;
        let exe = Got::of(fd.link(c"exe"));
        let cwd = Got::of(fd.link(c"cwd"));
        let unit = text(c"cgroup").ok().and_then(|c| parse_unit(&c));
        let sandbox = sandbox((self.placement)(pid), nested, nested && fd.contained());
        let rollup = Got::of(text(c"smaps_rollup")).and_then(|s| parse_rollup(&s));
        let io = Got::of(text(c"io")).and_then(|s| procfs::parse_io(&s));
        let oom_score = text(c"oom_score").ok().and_then(|s| parse_oom_score(&s));
        // Read last, so the state and times are those the other files were read in, and a
        // process reaped meanwhile reads as ended.
        let stat = stat()?;
        Some(Reading {
            ppid: stat.ppid,
            state: stat.state,
            priority: stat.priority,
            nice: stat.nice,
            user_secs: stat.utime / self.hz,
            system_secs: stat.stime / self.hz,
            run_secs: uptime.saturating_sub(stat.start / self.hz),
            started: self.boot.map(|boot| boot + stat.start / self.hz),
            minflt: stat.minflt,
            majflt: stat.majflt,
            exe,
            cwd,
            argv,
            unit,
            sandbox,
            status,
            rollup,
            io,
            oom_score,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "Name:\tfoot\nUmask:\t0022\nState:\tS (sleeping)\nTgid:\t4242\n\
        NSpid:\t4242\nUid:\t1000\t1000\t1000\t1000\nVmPeak:\t  300000 kB\nVmHWM:\t   60000 kB\n\
        VmRSS:\t   51200 kB\nRssAnon:\t   30000 kB\nRssFile:\t   20000 kB\nRssShmem:\t    1200 kB\n\
        VmSwap:\t    1024 kB\nThreads:\t3\n";

    const ROLLUP: &str = "55d0c0000000-7ffd5c3fe000 ---p 00000000 00:00 0 [rollup]\n\
        Rss:               51200 kB\nPss:               40960 kB\nPss_Dirty:         30000 kB\n\
        Shared_Clean:      12000 kB\nShared_Dirty:       1000 kB\nPrivate_Clean:      8000 kB\n\
        Private_Dirty:     30200 kB\nReferenced:        51000 kB\nSwap:               1024 kB\n";

    #[test]
    fn status_reads_resident_peak_shared_and_swap() {
        let s = parse_status(STATUS);
        assert_eq!(s.rss, Some(51200));
        assert_eq!(s.peak, Some(60000));
        assert_eq!(s.swap, Some(1024));
        assert!(!s.nested, "one NSpid: the pid namespace we see");
        let kthread = parse_status("Name:\tkworker/0:1\nNSpid:\t12\nThreads:\t1\n");
        assert_eq!(
            kthread,
            Status::default(),
            "a kernel thread has no memory lines"
        );
        assert!(parse_status("NSpid:\t90311\t2\n").nested);
    }

    #[test]
    fn smaps_rollup_reads_proportional_and_private_memory() {
        assert_eq!(
            parse_rollup(ROLLUP),
            Some(Rollup {
                rss: 51200,
                pss: 40960,
                private: 38200,
                shared: 13000,
            }),
            "Private_Clean 8000 + Private_Dirty 30200, Shared_Clean 12000 + Shared_Dirty 1000"
        );
        assert_eq!(parse_rollup(""), None, "a kernel thread's file is empty");
    }

    #[test]
    fn the_unit_is_the_last_service_or_scope_of_the_cgroup_path() {
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                   app-reprise-foot-1ax2.scope\n";
        assert_eq!(
            parse_unit(app).as_deref(),
            Some("app-reprise-foot-1ax2.scope")
        );
        assert_eq!(
            parse_unit("0::/system.slice/sshd.service\n").as_deref(),
            Some("sshd.service")
        );
        assert_eq!(
            parse_unit("0::/system.slice/docker-ab12.scope/init.d\n").as_deref(),
            Some("docker-ab12.scope"),
            "a cgroup the unit made below itself"
        );
        assert_eq!(parse_unit("0::/\n"), None, "a kernel thread");
    }

    #[test]
    fn the_boot_time_is_read_from_the_btime_line() {
        let stat = "cpu  100 5 50 800 20 3 2 0 40 0\nintr 12345\nbtime 1764950400\nprocesses 9\n";
        assert_eq!(parse_btime(stat), Some(1_764_950_400));
        assert_eq!(parse_btime("cpu 1 2 3\n"), None);
    }

    #[test]
    fn the_oom_score_is_one_number() {
        assert_eq!(parse_oom_score("667\n"), Some(667));
        assert_eq!(parse_oom_score(""), None);
    }

    #[test]
    fn a_container_takes_a_pid_and_mount_namespace_and_root_of_its_own() {
        let host = || Placement::Host { desktop_id: None };
        assert_eq!(sandbox(host(), false, false), Got::Value(Sandbox::None));
        assert_eq!(sandbox(host(), true, true), Got::Value(Sandbox::Container));
        assert_eq!(
            sandbox(host(), true, false),
            Got::Value(Sandbox::Namespace),
            "a browser's renderer or a PrivatePIDs= service: its own pid namespace alone"
        );
        let flatpak = Placement::Flatpak {
            app_id: Some("org.gnome.Maps".into()),
        };
        assert_eq!(
            sandbox(flatpak, true, true),
            Got::Value(Sandbox::Flatpak(Some("org.gnome.Maps".into())))
        );
        assert_eq!(
            sandbox(Placement::Unknown, true, false),
            Got::Value(Sandbox::Namespace),
            "its mount namespace and root hidden: not called a container"
        );
        assert_eq!(
            sandbox(Placement::Unknown, false, false),
            Got::Denied,
            "its root hidden and no namespace of its own: not told"
        );
    }

    fn reader() -> Reader {
        Reader {
            hz: 100,
            boot: Some(1_764_950_400),
            placement: |_| Placement::Host { desktop_id: None },
        }
    }

    #[test]
    fn a_process_reads_from_its_directory_and_a_reused_pid_reads_as_ended() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("4242");
        std::fs::create_dir(&dir).unwrap();
        let stat = "4242 (foot) S 1 4242 4242 0 -1 4194560 700 0 12 0 250 50 0 0 20 0 3 0 \
                    98765 123456789 12800 18446744073709551615 1 1 0 0 0 0 0 4096 0 0 0 0 17 3";
        std::fs::write(dir.join("stat"), stat).unwrap();
        std::fs::write(dir.join("status"), STATUS).unwrap();
        std::fs::write(dir.join("smaps_rollup"), ROLLUP).unwrap();
        std::fs::write(dir.join("cmdline"), b"foot\0--server\0").unwrap();
        std::fs::write(dir.join("cgroup"), "0::/system.slice/foot.service\n").unwrap();
        std::fs::write(dir.join("oom_score"), "667\n").unwrap();
        std::fs::write(dir.join("io"), "read_bytes: 4096\nwrite_bytes: 8192\n").unwrap();
        std::os::unix::fs::symlink("/usr/bin/foot", dir.join("exe")).unwrap();
        let r = reader().read(root.path(), 4242, 98765, 1500).unwrap();
        assert_eq!((r.ppid, r.state, r.priority, r.nice), (1, 'S', 20, 0));
        assert_eq!(
            (r.user_secs, r.system_secs),
            (2, 0),
            "250 and 50 ticks at 100 Hz"
        );
        assert_eq!(r.run_secs, 1500 - 987, "uptime less the start");
        assert_eq!(
            r.started,
            Some(1_764_950_400 + 987),
            "boot time plus the start"
        );
        assert_eq!((r.minflt, r.majflt), (700, 12));
        assert_eq!(r.exe, Got::Value("/usr/bin/foot".into()));
        assert_eq!(r.cwd, Got::Absent, "no cwd link");
        assert_eq!(r.argv, ["foot", "--server"]);
        assert_eq!(r.unit.as_deref(), Some("foot.service"));
        assert_eq!(r.sandbox, Got::Value(Sandbox::None));
        assert_eq!(r.status.rss, Some(51200));
        assert_eq!(r.rollup, Got::Value(parse_rollup(ROLLUP).unwrap()));
        assert_eq!(
            r.io,
            Got::Value(IoBytes {
                read: 4096,
                write: 8192
            })
        );
        assert_eq!(r.oom_score, Some(667));
        assert_eq!(
            reader().read(root.path(), 4242, 1, 1500),
            None,
            "another start is another process"
        );
        assert_eq!(reader().read(root.path(), 99, 0, 1500), None);
    }

    #[test]
    fn another_users_process_reads_its_refused_files_as_denied() {
        let Ok(r) = std::fs::read_to_string("/proc/1/stat") else {
            return;
        };
        let start = procfs::parse_stat(&r).unwrap().start;
        let owner = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata("/proc/1").unwrap());
        // SAFETY: geteuid has no failure case and touches no memory.
        let me = unsafe { libc::geteuid() };
        if me == 0 || me == owner {
            return;
        }
        let r = reader().read(Path::new("/proc"), 1, start, 0).unwrap();
        assert_eq!(r.exe, Got::Denied);
        assert_eq!(r.cwd, Got::Denied);
        assert_eq!(r.io, Got::Denied);
        assert_eq!(r.rollup, Got::Denied);
        assert!(r.status.rss.is_some(), "status stays readable");
    }
}
