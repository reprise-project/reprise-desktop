//! What `/proc` says of the processes, the CPU time counters and memory. The parsers take the
//! files' text; [`read_process`] and friends read them from a root, `/proc` outside tests.

use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::roles::{self, Role};

/// One process's `stat` line, the fields a task manager shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub pid: i32,
    pub comm: String,
    pub state: char,
    pub ppid: i32,
    /// User and system time, in clock ticks.
    pub ticks: u64,
    pub threads: u32,
    /// When it started, in clock ticks after boot: with the pid, it names one process.
    pub start: u64,
    pub rss_pages: u64,
    /// User and system time apart, in clock ticks.
    pub utime: u64,
    pub stime: u64,
    pub priority: i64,
    pub nice: i64,
    /// Page faults served from memory and those that read from storage.
    pub minflt: u64,
    pub majflt: u64,
    /// A kernel thread (`PF_KTHREAD`), which never execs.
    pub kernel: bool,
    /// Where its argv sits; an exec maps a new stack and moves it. 0 without ptrace access.
    pub arg_start: u64,
}

/// `PF_KTHREAD` in stat's flags field.
const PF_KTHREAD: u64 = 0x0020_0000;

/// `/proc/<pid>/stat`. The name sits in parentheses and may hold spaces and parentheses
/// itself, so the fields count from its last `)`.
pub fn parse_stat(s: &str) -> Option<Stat> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    let pid = s[..open].trim().parse().ok()?;
    let comm = s.get(open + 1..close)?.to_string();
    let f: Vec<&str> = s[close + 1..].split_whitespace().collect();
    let num = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok());
    let signed = |i: usize| f.get(i).and_then(|v| v.parse::<i64>().ok());
    Some(Stat {
        pid,
        comm,
        state: f.first()?.chars().next()?,
        ppid: f.get(1)?.parse().ok()?,
        ticks: num(11)? + num(12)?,
        threads: num(17)? as u32,
        start: num(19)?,
        rss_pages: num(21)?,
        utime: num(11)?,
        stime: num(12)?,
        priority: signed(15)?,
        nice: signed(16)?,
        minflt: num(7)?,
        majflt: num(9)?,
        kernel: num(6).is_some_and(|f| f & PF_KTHREAD != 0),
        arg_start: num(45).unwrap_or(0),
    })
}

/// One `cpu` line of `/proc/stat`: every tick counted, and those spent idle or waiting on I/O.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

/// `/proc/stat`'s `cpu` line, and its `cpuN` lines in order.
pub fn parse_cpu(s: &str) -> Option<(CpuTimes, Vec<CpuTimes>)> {
    let mut all = None;
    let mut cores = Vec::new();
    for line in s.lines() {
        let mut f = line.split_whitespace();
        let Some(name) = f.next().filter(|n| n.starts_with("cpu")) else {
            continue;
        };
        // guest and guest_nice are already inside user and nice.
        let v: Vec<u64> = f.take(8).filter_map(|x| x.parse().ok()).collect();
        if v.len() < 5 {
            continue;
        }
        let t = CpuTimes {
            total: v.iter().sum(),
            idle: v[3] + v[4],
        };
        if name == "cpu" {
            all = Some(t);
        } else {
            cores.push(t);
        }
    }
    Some((all?, cores))
}

/// `/proc/meminfo`'s figures a task manager shows, in KiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemInfo {
    pub total: u64,
    pub available: u64,
    pub cached: u64,
    /// The memory every process has asked for, `Committed_AS`.
    pub committed: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl MemInfo {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

pub fn parse_meminfo(s: &str) -> MemInfo {
    let mut m = MemInfo::default();
    for line in s.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let v = rest
            .split_whitespace()
            .next()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        match key {
            "MemTotal" => m.total = v,
            "MemAvailable" => m.available = v,
            "Cached" => m.cached = v,
            "Committed_AS" => m.committed = v,
            "SwapTotal" => m.swap_total = v,
            "SwapFree" => m.swap_free = v,
            _ => {}
        }
    }
    m
}

/// `/proc/<pid>/cmdline`: the arguments joined by spaces, the first alone, and what they say of
/// the process ([`crate::roles`], [`reprisefs::cmdline`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cmdline {
    pub line: String,
    pub argv0: String,
    pub role: Option<Role>,
    pub hint: Option<String>,
}

/// The command line of a process named `comm`, its arguments as [`args`] splits them.
pub fn parse_cmdline(b: &[u8], comm: &str) -> Cmdline {
    let s = String::from_utf8_lossy(b);
    let line = (s.split('\0').filter(|a| !a.is_empty()))
        .collect::<Vec<_>>()
        .join(" ");
    let args = args(&s, comm);
    let words: Vec<&str> = (args.first().into_iter())
        .chain(args.iter().skip(1).filter(|a| !a.is_empty()))
        .copied()
        .collect();
    Cmdline {
        line,
        argv0: args.first().map_or_else(String::new, |a| a.to_string()),
        role: roles::role(&words),
        hint: reprisefs::cmdline::hint(&words),
    }
}

/// The arguments in `cmdline`, a process named `comm`'s NUL-separated `/proc/<pid>/cmdline`. One
/// that retitled itself as Chromium's children do leaves its arguments as one string joined by
/// spaces: that string is split again when it holds `--type=` or begins with the program `comm`
/// names, while titles such as sshd's or nginx's stay whole. An empty argument is kept.
pub fn args<'a>(cmdline: &'a str, comm: &str) -> Vec<&'a str> {
    let cmdline = cmdline.trim_end_matches('\0');
    if cmdline.is_empty() {
        return Vec::new();
    }
    let args: Vec<&str> = cmdline.split('\0').collect();
    if let [one] = args[..]
        && let Some((first, _)) = one.split_once(' ')
        && (one.contains(" --type=") || names(comm, first))
    {
        return split_title(one);
    }
    args
}

/// A retitled command line's words. A word not starting with `-` stays on the `--key=value`
/// before it, so a `--user-data-dir=` path with a space in it is one argument.
fn split_title(title: &str) -> Vec<&str> {
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    for word in title.split(' ') {
        let (start, end) = (at, at + word.len());
        at = end + 1;
        if word.is_empty() {
            continue;
        }
        match words.last_mut() {
            Some((from, to))
                if !word.starts_with('-')
                    && title[*from..*to].starts_with("--")
                    && title[*from..*to].contains('=') =>
            {
                *to = end;
            }
            _ => words.push((start, end)),
        }
    }
    words
        .into_iter()
        .map(|(from, to)| &title[from..to])
        .collect()
}

/// The bytes of a `comm` the kernel keeps (`TASK_COMM_LEN` less its NUL).
const COMM_MAX: usize = 15;

/// The name a process shows: its `comm`, or where the kernel cut that short, the longer file
/// name of `argv0` it begins.
pub fn image_name(comm: &str, argv0: &str) -> String {
    let file = argv0.rsplit('/').next().unwrap_or_default();
    if cut_to(comm, file) {
        file.to_string()
    } else {
        comm.to_string()
    }
}

/// Whether `comm` is the program `path` names, whole or as the kernel cut it short.
fn names(comm: &str, path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or_default();
    !comm.is_empty() && (file == comm || cut_to(comm, file))
}

/// Whether `comm` is the longer `file` cut at [`COMM_MAX`] bytes, less a letter split there
/// ([`stat_text`]).
fn cut_to(comm: &str, file: &str) -> bool {
    file.len() > COMM_MAX && file[..file.floor_char_boundary(COMM_MAX)] == *comm
}

/// The most of a command line read: a process sets its length. The kernel bounds the other
/// `/proc` files, which are read whole.
pub const MAX_CMDLINE: u64 = 64 << 10;

/// A `cmdline` file's first [`MAX_CMDLINE`] bytes. A line longer than that ends at its last
/// whole argument.
pub fn read_cmdline_bytes(file: impl std::io::Read) -> std::io::Result<Vec<u8>> {
    let mut b = Vec::new();
    file.take(MAX_CMDLINE + 1).read_to_end(&mut b)?;
    if b.len() as u64 > MAX_CMDLINE {
        b.truncate(MAX_CMDLINE as usize);
        if let Some(end) = b.iter().rposition(|&c| c == 0) {
            b.truncate(end + 1);
        }
    }
    Ok(b)
}

/// The file at `path` as text, a byte outside UTF-8 read as U+FFFD.
fn lossy_text(path: &Path) -> std::io::Result<String> {
    Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned())
}

/// A `stat` file's text. Its name is raw bytes a process picks; the kernel cuts it at
/// [`COMM_MAX`] bytes, so a letter split there is dropped, and any other byte outside UTF-8
/// reads as U+FFFD.
pub fn stat_text(b: &[u8]) -> String {
    let name = (b.iter().position(|&c| c == b'('))
        .zip(b.iter().rposition(|&c| c == b')'))
        .filter(|(open, close)| open < close);
    let Some((open, close)) = name else {
        return String::from_utf8_lossy(b).into_owned();
    };
    let comm = &b[open + 1..close];
    let kept = match comm.utf8_chunks().last() {
        Some(c)
            if comm.len() == COMM_MAX
                && std::str::from_utf8(c.invalid()).is_err_and(|e| e.error_len().is_none()) =>
        {
            comm.len() - c.invalid().len()
        }
        _ => comm.len(),
    };
    let mut s = String::from_utf8_lossy(&b[..open + 1 + kept]).into_owned();
    s.push_str(&String::from_utf8_lossy(&b[close..]));
    s
}

/// [`parse_stat`] of the `stat` file at `path`; None where it does not parse.
pub fn read_stat(path: &Path) -> std::io::Result<Option<Stat>> {
    Ok(parse_stat(&stat_text(&std::fs::read(path)?)))
}

/// A process as read: its stat line and its owner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Process {
    pub stat: Stat,
    pub uid: u32,
}

/// The numbered directories of `root`.
pub fn pids(root: &Path) -> Vec<i32> {
    let Ok(dir) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .collect()
}

/// Process `pid` under `root`; None once it is gone.
pub fn read_process(root: &Path, pid: i32) -> Option<Process> {
    let dir = root.join(pid.to_string());
    let uid = std::fs::metadata(&dir).ok()?.uid();
    let stat = read_stat(&dir.join("stat")).ok()??;
    Some(Process { stat, uid })
}

pub fn read_cmdline(root: &Path, pid: i32, comm: &str) -> Cmdline {
    std::fs::File::open(root.join(pid.to_string()).join("cmdline"))
        .and_then(read_cmdline_bytes)
        .map(|b| parse_cmdline(&b, comm))
        .unwrap_or_default()
}

/// The bytes a process read from and wrote to storage since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IoBytes {
    pub read: u64,
    pub write: u64,
}

/// `/proc/<pid>/io`'s `read_bytes` and `write_bytes`. None when a field is missing.
pub fn parse_io(s: &str) -> Option<IoBytes> {
    let field = |name: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    Some(IoBytes {
        read: field("read_bytes")?,
        write: field("write_bytes")?,
    })
}

/// [`parse_io`] of process `pid`; None where the file is unreadable, as another user's is.
pub fn read_io(root: &Path, pid: i32) -> Option<IoBytes> {
    parse_io(&std::fs::read_to_string(root.join(pid.to_string()).join("io")).ok()?)
}

/// `/proc/<pid>/status`'s VmSwap: the process's memory swapped out, in KiB. None for a kernel
/// thread, which has no such line.
pub fn parse_swap(s: &str) -> Option<u64> {
    let v = s.lines().find_map(|l| l.strip_prefix("VmSwap:"))?;
    v.split_whitespace().next()?.parse().ok()
}

pub fn read_swap(root: &Path, pid: i32) -> Option<u64> {
    parse_swap(&lossy_text(&root.join(pid.to_string()).join("status")).ok()?)
}

/// The program file `/proc/<pid>/exe` names in `link`, kept when it is an absolute path and not
/// a deleted file's. The path is never looked up, since it may lead through a stopped network
/// mount or an automount: Explorer reports a file that is not there.
pub fn program_file(link: PathBuf) -> Option<PathBuf> {
    let deleted = link.as_os_str().as_bytes().ends_with(b" (deleted)");
    (link.is_absolute() && !deleted).then_some(link)
}

/// The file names of Reprise's binaries a session runs as its user: the compositor, the
/// programs' shared binary ([`reprisefs::multicall::BINARY`]) and the services.
const BINARIES: [&str; 7] = [
    "reprise",
    reprisefs::multicall::BINARY,
    "reprise-portal",
    "reprise-rdp",
    "reprise-record",
    "reprise-encode",
    "reprise-decode",
];

/// The directories Reprise's binaries may run from: the package's, the local override's and the
/// one this program runs from.
pub fn install_dirs() -> Vec<PathBuf> {
    let own = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.to_path_buf()));
    let mut dirs: Vec<PathBuf> = ["/usr/bin", "/usr/local/bin"].map(PathBuf::from).into();
    dirs.extend(own.filter(|d| !dirs.contains(d)));
    dirs
}

/// Whether `link`, what `/proc/<pid>/exe` names, is one of Reprise's [`BINARIES`] in one of
/// `dirs`. A binary replaced since the process started still counts; the name alone does not.
pub fn is_reprise(link: &Path, dirs: &[PathBuf]) -> bool {
    let bytes = link.as_os_str().as_bytes();
    let path = Path::new(std::ffi::OsStr::from_bytes(
        bytes.strip_suffix(b" (deleted)").unwrap_or(bytes),
    ));
    let named = (path.file_name()).is_some_and(|n| BINARIES.iter().any(|b| n == *b));
    named && path.parent().is_some_and(|d| dirs.iter().any(|x| x == d))
}

/// Whether process `pid` under `root` runs one of Reprise's binaries in `dirs` ([`is_reprise`]);
/// `None` when its program file is hidden (a non-dumpable process).
pub fn runs_reprise(root: &Path, pid: i32, dirs: &[PathBuf]) -> Option<bool> {
    let link = std::fs::read_link(root.join(pid.to_string()).join("exe")).ok()?;
    Some(is_reprise(&link, dirs))
}

pub fn read_cpu(root: &Path) -> Option<(CpuTimes, Vec<CpuTimes>)> {
    parse_cpu(&std::fs::read_to_string(root.join("stat")).ok()?)
}

pub fn read_meminfo(root: &Path) -> MemInfo {
    std::fs::read_to_string(root.join("meminfo"))
        .map(|s| parse_meminfo(&s))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const STAT: &str = "4242 (Web Content (x)) S 1 4242 4242 0 -1 4194560 \
        100 0 0 0 250 50 0 0 20 0 7 0 98765 123456789 3000 18446744073709551615 1 1 0 0 0 0 0 \
        4096 0 0 0 0 17 3 0 0 0 0 0";

    #[test]
    fn a_reprise_binary_is_known_by_its_name_in_an_install_directory() {
        let dirs = [PathBuf::from("/usr/bin"), PathBuf::from("/opt/reprise/bin")];
        let is = |l: &str| is_reprise(Path::new(l), &dirs);
        assert!(is("/usr/bin/reprise"));
        assert!(
            is("/usr/bin/reprise-apps"),
            "every program runs the shared binary"
        );
        assert!(is("/opt/reprise/bin/reprise-portal"));
        assert!(is("/usr/bin/reprise (deleted)"), "replaced by an update");
        assert!(
            !is("/home/u/bin/reprise-apps"),
            "outside the install directories"
        );
        assert!(
            !is("/usr/bin/reprise-sound"),
            "a program's link resolves to the shared binary"
        );
        assert!(!is("/usr/bin/Xwayland"));
        assert!(!is("/usr/bin/sub/reprise"));
    }

    #[test]
    fn a_program_file_is_kept_unlooked_while_absolute_and_not_deleted() {
        let kept = |p: &str| program_file(PathBuf::from(p)).is_some();
        assert!(kept("/nonexistent/mnt/nas/sshd"), "never looked up");
        assert!(!kept("/usr/bin/sshd (deleted)"));
        assert!(!kept("--select"));
        assert!(!kept("bin/sshd"));
    }

    #[test]
    fn a_stat_line_reads_past_a_name_with_spaces_and_parentheses() {
        let s = parse_stat(STAT).unwrap();
        assert_eq!(s.pid, 4242);
        assert_eq!(s.comm, "Web Content (x)");
        assert_eq!(s.state, 'S');
        assert_eq!(s.ppid, 1);
        assert_eq!(s.ticks, 300, "utime 250 + stime 50");
        assert_eq!(s.threads, 7);
        assert_eq!(s.start, 98765);
        assert_eq!(s.rss_pages, 3000);
        assert_eq!((s.utime, s.stime), (250, 50));
        assert_eq!((s.priority, s.nice), (20, 0));
        assert_eq!((s.minflt, s.majflt), (100, 0));
        assert_eq!(parse_stat("12 (cut"), None);
    }

    #[test]
    fn the_cpu_lines_count_iowait_as_idle_and_leave_out_guest_time() {
        let text = "cpu  100 5 50 800 20 3 2 0 40 0\n\
                    cpu0 60 5 25 400 10 2 1 0 40 0\n\
                    cpu1 40 0 25 400 10 1 1 0 0 0\n\
                    intr 12345\n";
        let (all, cores) = parse_cpu(text).unwrap();
        assert_eq!(
            all,
            CpuTimes {
                total: 980,
                idle: 820
            }
        );
        assert_eq!(cores.len(), 2);
        assert_eq!(cores[1].idle, 410);
        assert_eq!(parse_cpu("intr 1\n"), None);
    }

    #[test]
    fn meminfo_reads_memory_and_swap() {
        let text = "MemTotal:       16000000 kB\nMemFree:  1000 kB\n\
                    MemAvailable:   12000000 kB\nCached:  3000000 kB\n\
                    SwapTotal:       8000000 kB\nSwapFree:        6000000 kB\n\
                    Committed_AS:   21000000 kB\n";
        let m = parse_meminfo(text);
        assert_eq!(m.used(), 4_000_000);
        assert_eq!(m.cached, 3_000_000);
        assert_eq!(m.swap_used(), 2_000_000);
        assert_eq!(m.committed, 21_000_000);
    }

    #[test]
    fn a_command_line_joins_its_arguments() {
        let c = parse_cmdline(b"/usr/bin/foo\0x y\0--bar\0", "foo");
        assert_eq!(c.line, "/usr/bin/foo x y --bar");
        assert_eq!(c.argv0, "/usr/bin/foo");
        assert_eq!(
            c.hint.as_deref(),
            Some("x y"),
            "an argument keeps its spaces"
        );
        assert_eq!(parse_cmdline(b"", "foo"), Cmdline::default());
        assert_eq!(
            parse_cmdline(b"foo\0\0file.txt\0", "foo").hint.as_deref(),
            Some("file.txt"),
            "an empty argument is passed over"
        );
    }

    #[test]
    fn an_empty_argument_is_kept_and_trailing_nuls_end_the_list() {
        assert_eq!(args("foo\0\0bar\0", "foo"), ["foo", "", "bar"]);
        assert_eq!(args("sshd: u@pts/0\0\0\0", "sshd"), ["sshd: u@pts/0"]);
        assert!(args("\0\0", "foo").is_empty());
    }

    #[test]
    fn a_retitled_path_with_a_space_stays_on_its_option() {
        let title = "/opt/chromium/chromium --type=renderer \
                     --user-data-dir=/home/u/.config/Some App --lang=en-US";
        assert_eq!(
            args(title, "chromium"),
            [
                "/opt/chromium/chromium",
                "--type=renderer",
                "--user-data-dir=/home/u/.config/Some App",
                "--lang=en-US"
            ]
        );
    }

    #[test]
    fn a_chromium_childs_title_is_split_and_other_titles_stay_whole() {
        let line = "/usr/lib/chromium/chromium --type=renderer --lang=en-US \
                    --field-trial-handle=3,i,1,2,262144";
        let c = parse_cmdline(format!("{line}\0").as_bytes(), "chromium");
        assert_eq!(c.line, line, "the column keeps the title as it is");
        assert_eq!(c.argv0, "/usr/lib/chromium/chromium");
        assert_eq!(c.role, Some(Role::Renderer));
        let c = parse_cmdline(
            b"/opt/Mattermost/mattermost-desktop --no-sandbox\0",
            "mattermost-desk",
        );
        assert_eq!(
            image_name("mattermost-desk", &c.argv0),
            "mattermost-desktop",
            "a long name cut short is taken whole from the split title"
        );
        for (title, comm) in [
            (
                r"C:\Program Files (x86)\Steam\steam.exe -silent",
                "steam.exe",
            ),
            (
                "sshd: /usr/bin/sshd -D [listener] 0 of 10-100 startups",
                "sshd",
            ),
            (
                "nginx: master process /usr/bin/nginx -g daemon on;",
                "nginx",
            ),
        ] {
            let c = parse_cmdline(format!("{title}\0").as_bytes(), comm);
            assert_eq!(c.argv0, title, "{comm}'s title stays one argument");
            assert_eq!((c.role, c.hint), (None, None), "{comm}");
        }
    }

    #[test]
    fn a_name_the_kernel_cut_at_15_bytes_reads_whole_from_argv0() {
        let name = image_name("reprise-explore", "/usr/bin/reprise-explorer");
        assert_eq!(name, "reprise-explorer");
        let name = image_name("xdg-desktop-por", "/usr/lib/xdg-desktop-portal-gtk");
        assert_eq!(name, "xdg-desktop-portal-gtk");
        assert_eq!(
            image_name("Web Content", "/usr/lib/firefox/firefox"),
            "Web Content",
            "a name shorter than 15 bytes was not cut"
        );
        assert_eq!(
            image_name("Isolated Web Co", "/usr/lib/firefox/firefox"),
            "Isolated Web Co",
            "a thread name argv0 does not begin keeps its comm"
        );
        assert_eq!(
            image_name("kworker/u16:3-e", ""),
            "kworker/u16:3-e",
            "a kernel thread has no argv0"
        );
    }

    #[test]
    fn io_reads_the_bytes_read_from_and_written_to_storage() {
        let text = "rchar: 900\nwchar: 800\nsyscr: 3\nsyscw: 2\nread_bytes: 4096\n\
                    write_bytes: 8192\ncancelled_write_bytes: 0\n";
        assert_eq!(
            parse_io(text),
            Some(IoBytes {
                read: 4096,
                write: 8192
            })
        );
        assert_eq!(parse_io("rchar: 900\n"), None);
    }

    #[test]
    fn swap_is_read_from_vmswap_and_a_kernel_thread_has_none() {
        let text = "Name:\tfoot\nVmRSS:\t  51200 kB\nVmSwap:\t    1024 kB\nThreads:\t3\n";
        assert_eq!(parse_swap(text), Some(1024));
        assert_eq!(parse_swap("Name:\tkworker/0:1\nThreads:\t1\n"), None);
    }

    #[test]
    fn a_process_is_read_from_its_directory() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("4242");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("stat"), STAT).unwrap();
        std::fs::write(dir.join("cmdline"), b"firefox\0-contentproc\0").unwrap();
        std::fs::create_dir(root.path().join("self")).unwrap();
        assert_eq!(pids(root.path()), [4242]);
        let p = read_process(root.path(), 4242).unwrap();
        assert_eq!(p.stat.comm, "Web Content (x)");
        assert_eq!(
            read_cmdline(root.path(), 4242, "Web Content (x)").line,
            "firefox -contentproc"
        );
        assert_eq!(read_process(root.path(), 1), None);
    }

    #[test]
    fn a_huge_cmdline_is_read_to_the_cap() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("42");
        std::fs::create_dir(&dir).unwrap();
        let mut cmdline = vec![0u8; 8 << 20];
        cmdline.extend_from_slice(b"a\0");
        std::fs::write(dir.join("cmdline"), cmdline).unwrap();
        let c = read_cmdline(root.path(), 42, "a");
        assert_eq!(c.line, "", "the argument past the cap is not read");
        assert_eq!(c.argv0, "");

        let mut cmdline = b"/usr/bin/java\0-cp\0".to_vec();
        cmdline.resize(1 << 20, b'x');
        std::fs::write(dir.join("cmdline"), cmdline).unwrap();
        let c = read_cmdline(root.path(), 42, "java");
        assert_eq!(
            c.line, "/usr/bin/java -cp",
            "an argument the cap cuts is dropped"
        );
    }

    #[test]
    fn a_stat_name_outside_utf8_reads_with_a_replacement() {
        let line = |comm: &[u8]| {
            let mut b = b"42 (".to_vec();
            b.extend_from_slice(comm);
            b.extend_from_slice(&STAT.as_bytes()[STAT.rfind(')').unwrap()..]);
            parse_stat(&stat_text(&b)).unwrap()
        };
        let s = line(b"caf\xe9");
        assert_eq!(
            (s.pid, s.comm.as_str(), s.start),
            (42, "caf\u{FFFD}", 98765)
        );
        let cut = &"программа".as_bytes()[..COMM_MAX];
        assert_eq!(
            line(cut).comm,
            "програм",
            "a letter the kernel cut at 15 bytes is dropped"
        );
        assert_eq!(line(b"\xff\xfebad").comm, "\u{FFFD}\u{FFFD}bad");
    }

    #[test]
    fn a_name_cut_inside_a_letter_reads_whole_from_argv0() {
        assert_eq!(
            image_name("програм", "/tmp/программа"),
            "программа",
            "15 bytes cut inside the eighth letter"
        );
        assert_eq!(image_name("програм", "/tmp/програм"), "програм");
        assert_eq!(
            image_name("прог", "/tmp/программа"),
            "прог",
            "a name shorter than the cut is its own"
        );
        let args = args("/tmp/программа --x\0", "програм");
        assert_eq!(
            args,
            ["/tmp/программа", "--x"],
            "a retitle by the cut name is split"
        );
    }
}
