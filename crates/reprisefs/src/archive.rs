//! An archive browsed as a read-only folder. `bsdtar -tv` lists its entries from their headers,
//! and `bsdtar -xqO` writes the files picked to its stdout in archive order, which Reprise splits
//! by their listed sizes into a fresh private folder: bsdtar itself writes nothing to disk. Both
//! run in the C.UTF-8 locale (names and dates read back exactly) under CPU and memory limits, and
//! die with the thread that started them. docs/security.md "Extracting archives" has the rules.

use crate::extract::{self, ArchiveEvent, ArchiveJob, Failure, MAX_ENTRIES, STDERR_TAIL};
use crate::flock::Locked;
use crate::progress::Meter;
use reprisekit::tr;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

mod store;
mod wrote;

pub use store::Store;
pub(crate) use store::{make_room, off_locked_drive, sealed_source};
pub(crate) use wrote::rewriting;

/// Folders under the scratch folder older than this are removed when another file is opened.
const SCRATCH_KEEP_SECS: u64 = 24 * 60 * 60;

/// CPU seconds any bsdtar child may take, before [`CPU_BYTES_PER_SEC`] adds to it.
const BASE_CPU_SECS: u64 = 60;

/// Archive bytes each further CPU second buys. A compressed tar decompresses whole to reach
/// its headers; xz, the slowest, writes 50 MB/s or more, so at a 10:1 ratio an honest archive
/// needs about 1 s per 5 MB, and this gives 2.5 times that. A small bomb still gets about a minute.
const CPU_BYTES_PER_SEC: u64 = 2 << 20;

/// The most listings one window keeps.
const KEPT_LISTINGS: usize = 4;

/// The most bytes one listing's names may add up to, which a window keeps [`KEPT_LISTINGS`] of.
const MAX_NAME_BYTES: usize = 128 << 20;

/// Address space a bsdtar child may map, in bytes.
const CHILD_MEMORY: u64 = 2 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    File,
    Folder,
}

/// One file or folder an archive holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its path inside the archive: plain names only, no `.`, `..` or root.
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<i64>,
    /// Its permission bits as listed.
    pub mode: u32,
    /// Its checksum by the central directory; none but a zip's has one.
    pub crc: Option<u32>,
}

/// An entry directly inside one of an archive's folders. A folder the archive holds only by the
/// paths below it is listed too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub name: OsString,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<i64>,
}

/// An encrypted zip's password, wiped when the last clone drops. bsdtar reads it from a pipe on
/// its stdin ([`extract::spawn_keyed`]); it never goes on a command line, into an environment or
/// into a log.
#[derive(Clone)]
pub struct Key(Zeroizing<String>);

impl Key {
    /// The longest passphrase bsdtar reads; it cuts a longer one short.
    pub const MOST_BYTES: usize = 1023;

    /// `typed` as a key, unless it is one bsdtar would read otherwise than typed.
    pub fn new(typed: Zeroizing<String>) -> Result<Key, Unkeyed> {
        if typed.is_empty() {
            Err(Unkeyed::Empty)
        } else if typed.len() > Key::MOST_BYTES {
            Err(Unkeyed::TooLong)
        } else if typed.contains(['\n', '\r', '\0']) {
            Err(Unkeyed::Breaks)
        } else {
            Ok(Key(typed))
        }
    }

    /// The line bsdtar reads.
    pub(crate) fn line(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new([self.0.as_bytes(), b"\n"].concat())
    }
}

/// Why typed text is no [`Key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unkeyed {
    Empty,
    /// Past [`Key::MOST_BYTES`].
    TooLong,
    /// It holds a line break or NUL, which would end it early.
    Breaks,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

/// Whether a file of `mime` opens as a compressed folder: an archive type bsdtar reads, with
/// bsdtar installed and no default program the user chose for it.
pub fn opens_as_folder(mime: &str, apps: &[crate::apps::AppEntry]) -> bool {
    extract::is_archive(mime) && crate::props::chosen_default(mime, apps).is_none() && has_bsdtar()
}

/// [`opens_as_folder`] with the user's choices looked up in `defaults`, a read the caller holds.
pub fn opens_as_folder_in(
    mime: &str,
    apps: &[crate::apps::AppEntry],
    defaults: &crate::props::Defaults,
) -> bool {
    extract::is_archive(mime) && defaults.chosen_default(mime, apps).is_none() && has_bsdtar()
}

/// Whether `bsdtar` is on `PATH`: compressed folders, Compress to and Extract need it.
pub fn has_bsdtar() -> bool {
    crate::search::which("bsdtar").is_some()
}

/// Writes the first file named `entry` to stdout.
pub fn open_argv(archive: &Path, entry: &Path) -> Vec<OsString> {
    members_argv(archive, [entry])
}

/// Writes the first file named each of `entries` to stdout, in archive order. bsdtar reads a
/// name as a pattern, so every byte but `/` is escaped, the closing `$` stops it matching what
/// lies below the name, and the leading `./` keeps a name like `-C` from reading as an option.
fn members_argv<'a>(archive: &Path, entries: impl IntoIterator<Item = &'a Path>) -> Vec<OsString> {
    ["bsdtar", "-xqO", "-f"]
        .map(OsString::from)
        .into_iter()
        .chain([archive.into()])
        .chain(
            entries
                .into_iter()
                .map(|e| member(e.as_os_str().as_bytes())),
        )
        .collect()
}

/// The pattern bsdtar picks the entry `name` alone by, as [`members_argv`] says.
pub(crate) fn member(name: &[u8]) -> OsString {
    OsString::from_vec([b"./".as_slice(), &escaped(name), b"$"].concat())
}

/// The `--exclude` pattern that leaves the entry `name` alone out: anchored at both ends.
pub(crate) fn excluding(name: &[u8]) -> OsString {
    OsString::from_vec([b"^".as_slice(), &escaped(name), b"$"].concat())
}

/// [`excluding`], and with it all below it.
pub(crate) fn excluding_below(name: &[u8]) -> OsString {
    OsString::from_vec([b"^".as_slice(), &escaped(name)].concat())
}

/// `name` with every byte but `/` escaped, so a pattern matches it as it is.
pub(crate) fn escaped(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 * name.len());
    for &b in name {
        if b != b'/' {
            out.push(b'\\');
        }
        out.push(b);
    }
    out
}

/// The most files one bsdtar run copies out, each run decompressing a compressed tar from its
/// start: more names cost each entry more pattern matches.
const BATCH_FILES: usize = 128;

/// The most bytes of escaped names (each with its pointer) one bsdtar run's arguments hold:
/// a quarter of what `ARG_MAX` leaves past the environment, between one name of the longest
/// path and 256 KiB.
pub(crate) fn batch_name_bytes() -> usize {
    // SAFETY: sysconf only reads a limit.
    let arg_max = usize::try_from(unsafe { libc::sysconf(libc::_SC_ARG_MAX) }).unwrap_or(0);
    let env: usize = (std::env::vars_os())
        .map(|(k, v)| k.len() + v.len() + 2 + 8)
        .sum();
    let longest = 2 * libc::PATH_MAX as usize + 3 + 8;
    (arg_max.saturating_sub(env) / 4).clamp(longest, 256 << 10)
}

/// The CPU seconds a child reading `bytes` of archive (and member) may take.
pub(crate) fn cpu_secs(bytes: u64) -> u64 {
    BASE_CPU_SECS.saturating_add(bytes / CPU_BYTES_PER_SEC)
}

pub(crate) fn archive_bytes(archive: &Path) -> u64 {
    std::fs::metadata(archive).map_or(0, |m| m.len())
}

/// Whether bsdtar was stopped for running over its CPU limit (SIGXCPU, then SIGKILL at the hard
/// limit), which a box words as taking too long.
pub(crate) fn ran_out(status: &std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    matches!(status.signal(), Some(libc::SIGXCPU | libc::SIGKILL))
}

/// Why a file operation failed, as a reason that ends its box's text.
pub(crate) fn io(e: std::io::Error) -> String {
    let why = reprisekit::ioerr::why(&e);
    format!("{}.", crate::ops::unstopped(&why))
}

/// Puts the child `cmd` starts under `cpu_secs` of CPU and [`CHILD_MEMORY`], with no core file,
/// and when set no file it writes past `file_bytes` (SIGXFSZ).
pub(crate) fn limit(cmd: &mut std::process::Command, cpu_secs: u64, file_bytes: Option<u64>) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook only makes async-signal-safe calls (setrlimit) in the child.
    unsafe {
        cmd.pre_exec(move || {
            let limit = |res, n: u64| {
                let r = libc::rlimit {
                    rlim_cur: n as libc::rlim_t,
                    rlim_max: n as libc::rlim_t,
                };
                match libc::setrlimit(res, &r) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            };
            limit(libc::RLIMIT_CPU, cpu_secs)?;
            limit(libc::RLIMIT_AS, CHILD_MEMORY)?;
            limit(libc::RLIMIT_CORE, 0)?;
            if let Some(n) = file_bytes {
                limit(libc::RLIMIT_FSIZE, n)?;
            }
            Ok(())
        });
    }
}

/// Starts `argv` with its output piped, in the C.UTF-8 locale and under [`limit`]'s `cpu_secs`,
/// with `keys` for an encrypted entry.
fn spawn(argv: &[OsString], cpu_secs: u64, keys: &[Key]) -> Result<std::process::Child, Failure> {
    #[cfg(test)]
    tests::RUNS.with(|r| r.borrow_mut().push(argv.to_vec()));
    extract::spawn_keyed(argv, true, keys, |cmd| {
        cmd.env_remove("LANGUAGE").env("LC_ALL", "C.UTF-8");
        limit(cmd, cpu_secs, None);
    })
}

/// [`spawn`] reading the zip open as `zip` through `/proc/self/fd`, which `argv` names.
fn spawn_on(
    argv: &[OsString],
    zip: &std::fs::File,
    cpu_secs: u64,
    keys: &[Key],
) -> Result<std::process::Child, Failure> {
    #[cfg(test)]
    tests::RUNS.with(|r| r.borrow_mut().push(argv.to_vec()));
    let fd = std::os::fd::AsRawFd::as_raw_fd(zip);
    extract::spawn_keyed(argv, true, keys, |cmd| {
        cmd.env_remove("LANGUAGE").env("LC_ALL", "C.UTF-8");
        limit(cmd, cpu_secs, None);
        keep_open(cmd, fd);
    })
}

/// Leaves the descriptor `fd` open across `cmd`'s exec.
pub(crate) fn keep_open(cmd: &mut std::process::Command, fd: std::os::fd::RawFd) {
    use std::os::unix::process::CommandExt;
    // SAFETY: fcntl is async-signal-safe, and the caller holds `fd` open until the spawn returns.
    unsafe {
        cmd.pre_exec(move || match libc::fcntl(fd, libc::F_SETFD, 0) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
}

/// Every file and folder `archive` holds, read from its headers in one `bsdtar -tv` pass. An
/// archive of more than [`MAX_ENTRIES`] entries, or whose names add up to more than
/// [`MAX_NAME_BYTES`], is refused as soon as the listing passes them; cancelling `m` stops it.
pub fn list(archive: &Path, m: &Meter) -> Result<Vec<Entry>, String> {
    list_keyed(archive, None, m)
}

/// [`list`]. An encrypted zip is refused unless a `key` is given; its names are not encrypted,
/// so listing does not check the key ([`try_key`] does). A zip's entries take their times to the
/// second from its central directory; any other archive's keep `-tv`'s, which
/// [`Listings`] fills in later for a compressed tar ([`seconds`]).
pub(crate) fn list_keyed(
    archive: &Path,
    key: Option<&Key>,
    m: &Meter,
) -> Result<Vec<Entry>, String> {
    list_with_links(archive, key, m).map(|(entries, _)| entries)
}

/// [`list_keyed`], and the paths of the links it leaves out.
fn list_with_links(
    archive: &Path,
    key: Option<&Key>,
    m: &Meter,
) -> Result<(Vec<Entry>, Vec<PathBuf>), String> {
    let dir = zip_directory(archive);
    let locked = dir.as_deref().and_then(|d| directory_locked(d, 0));
    if key.is_none() && locked.is_some_and(|(any, _)| any) {
        return Err(tr!("archive-locked"));
    }
    let mut links = Vec::new();
    let (mut entries, _) = list_within(archive, m, MAX_NAME_BYTES, &mut |path, link| {
        links.extend(path.filter(|_| link).map(Path::to_path_buf));
    })?;
    if let Some(dir) = dir {
        set_times(&mut entries, zip_times(&dir));
        set_sums(&mut entries, &dir);
    }
    Ok((entries, links))
}

/// The time to the second of each entry in a zip's central directory `dir`.
fn zip_times(dir: &[u8]) -> Vec<(PathBuf, i64)> {
    (zip_records(dir).flatten())
        .filter_map(|r| Some((clean(r.name)?, zip_time(&r)?)))
        .collect()
}

/// Gives `entries`, listed from the zip `zip` by [`list_counting`], the checksums [`list_keyed`]
/// gives them.
pub(crate) fn sum_as_listed(zip: &Path, entries: &mut [Entry]) {
    if let Some(dir) = zip_directory(zip) {
        set_sums(entries, &dir);
    }
}

/// Gives each of `entries` its checksum in a zip's central directory `dir`.
fn set_sums(entries: &mut [Entry], dir: &[u8]) {
    let sums = (zip_records(dir).flatten())
        .filter_map(|r| Some((clean(r.name)?, r.crc as u32)))
        .collect();
    set_each(entries, sums, |e, crc| e.crc = Some(crc));
}

/// Gives each of `entries` named in `times` that time.
fn set_times(entries: &mut [Entry], times: Vec<(PathBuf, i64)>) {
    set_each(entries, times, |e, t| e.modified = Some(t));
}

/// Calls `set` on each of `entries` named in `values` with its value; a name listed twice takes it
/// on its last row, the one Extract leaves on disk.
fn set_each<T: Copy>(entries: &mut [Entry], values: Vec<(PathBuf, T)>, set: fn(&mut Entry, T)) {
    let at: BTreeMap<&Path, usize> = (entries.iter().enumerate())
        .map(|(i, e)| (e.path.as_path(), i))
        .collect();
    let found: Vec<(usize, T)> = (values.iter())
        .filter_map(|(p, v)| Some((*at.get(p.as_path())?, *v)))
        .collect();
    for (i, v) in found {
        set(&mut entries[i], v);
    }
}

/// Whether `file` starts as a gzip, xz, zstd, bzip2 or lzip stream, by its magic bytes.
fn compressed(file: &Path) -> bool {
    const MAGIC: [&[u8]; 5] = [
        b"\x1f\x8b",
        b"\xfd7zXZ\x00",
        b"\x28\xb5\x2f\xfd",
        b"BZh",
        b"LZIP",
    ];
    let mut head = [0u8; 6];
    let n = regular(file).and_then(|mut f| f.read(&mut head).ok());
    n.is_some_and(|n| MAGIC.iter().any(|m| head[..n].starts_with(m)))
}

/// `file` opened to read when it is a regular file; nonblocking, so a FIFO under an archive's
/// name cannot hold the thread at the open.
fn regular(file: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NONBLOCK)
        .open(file)
        .ok()?;
    f.metadata().ok()?.is_file().then_some(f)
}

/// Whether `archive` is a compressed tar: a [`compressed`] stream whose first 512 bytes, as
/// `bsdcat` decompresses them, are a ustar header with its checksum. libarchive bids that
/// above an mtree text, so the mtree pass of [`seconds`] reads it as a tar and opens none of
/// the files an mtree text names. Cancelling `m` stops bsdcat's read, as on a mount that stopped
/// answering; the magic read before it has no such stop.
fn tar_inside(archive: &Path, m: &Meter) -> bool {
    if !compressed(archive) {
        return false;
    }
    let argv = [OsString::from("bsdcat"), "--".into(), archive.into()];
    let Ok(mut child) = spawn(&argv, BASE_CPU_SECS, &[]) else {
        return false;
    };
    drop(child.stderr.take());
    let mut head = Vec::with_capacity(512);
    if let Some(out) = child.stdout.take() {
        let _ = extract::chunks(
            &mut child,
            out,
            m,
            |chunk| {
                let room = 512 - head.len();
                head.extend_from_slice(&chunk[..chunk.len().min(room)]);
                head.len() < 512
            },
            || {},
        );
    }
    let _ = child.kill();
    let _ = child.wait();
    <[u8; 512]>::try_from(head).is_ok_and(|block| ustar_header(&block))
}

/// Whether `block` is a ustar or GNU tar header: its magic at 257 and its checksum at 148, the
/// sum of its bytes with the checksum's own read as spaces.
fn ustar_header(block: &[u8; 512]) -> bool {
    let sum: u32 = (block.iter().enumerate())
        .map(|(i, &b)| u32::from(if (148..156).contains(&i) { b' ' } else { b }))
        .sum();
    let field = String::from_utf8_lossy(&block[148..156]);
    let held = u32::from_str_radix(field.trim_matches([' ', '\0']), 8);
    block[257..262] == *b"ustar" && held == Ok(sum)
}

/// The path and time to the second of each entry of the compressed tar `archive`
/// ([`tar_inside`]), as Extract sets it, from bsdtar's mtree listing of it, which decompresses
/// the whole stream again. None for any other archive, or when the pass fails or `m` stops it.
fn seconds(archive: &Path, m: &Meter) -> Option<Vec<(PathBuf, i64)>> {
    if !tar_inside(archive, m) {
        return None;
    }
    let mut at = OsString::from("@");
    at.push(archive);
    let argv = [
        "bsdtar",
        "-cf",
        "-",
        "--format=mtree",
        "--options=!all,time",
    ]
    .map(OsString::from)
    .into_iter()
    .chain([at])
    .collect::<Vec<_>>();
    let mut child = spawn(&argv, cpu_secs(archive_bytes(archive)), &[]).ok()?;
    let out = child.stdout.take()?;
    let mut err = child.stderr.take()?;
    let drain = std::thread::spawn(move || extract::tail(&mut err, STDERR_TAIL));
    let mut times = Vec::new();
    let read = extract::lines(&mut child, out, m, |line| {
        if let Some((path, t)) = mtree_line(line).and_then(|(n, t)| Some((clean(&n)?, t))) {
            times.push((path, t));
        }
        true
    });
    let done = extract::finish(child, &read);
    let _ = drain.join();
    done.ok()?.then_some(times)
}

/// The name and whole seconds of an mtree line `name time=S.N`, its name's `\ooo` escapes read
/// back to bytes ([`unescape`]).
fn mtree_line(line: &[u8]) -> Option<(Vec<u8>, i64)> {
    let (name, rest) = line.split_at(line.iter().position(|&b| b == b' ')?);
    if name.starts_with(b"#") || name.starts_with(b"/") {
        return None;
    }
    let time = (rest.split(|&b| b == b' ')).find_map(|w| w.strip_prefix(b"time="))?;
    let secs = time.split(|&b| b == b'.').next()?;
    let secs = std::str::from_utf8(secs).ok()?.parse().ok()?;
    Some((unescape(name), secs))
}

/// [`list`], and the count of every entry the archive holds, links and others `list` leaves out
/// included, each of which is handed to `left_out` with its path, None for a name that leaves
/// the folder; their names count towards the listing's most. An encrypted zip is refused unless a
/// `key` is given, as [`list_keyed`] does.
pub(crate) fn list_counting(
    archive: &Path,
    key: Option<&Key>,
    m: &Meter,
    left_out: &mut dyn FnMut(Option<&Path>),
) -> Result<(Vec<Entry>, u64), String> {
    if key.is_none() && zip_encrypted(archive) {
        return Err(tr!("archive-locked"));
    }
    list_within(archive, m, MAX_NAME_BYTES, &mut |path, _| left_out(path))
}

/// [`list_counting`] with at most `most_names` bytes of names; `left_out` is also told whether the
/// entry is a link.
fn list_within(
    archive: &Path,
    m: &Meter,
    most_names: usize,
    left_out: &mut dyn FnMut(Option<&Path>, bool),
) -> Result<(Vec<Entry>, u64), String> {
    let why = |f: Failure| f.why();
    let budget = cpu_secs(archive_bytes(archive));
    let mut child = spawn(&extract::list_argv(archive), budget, &[]).map_err(why)?;
    let out = child.stdout.take().ok_or_else(|| why(extract::no_pipe()))?;
    let mut err = child.stderr.take().ok_or_else(|| why(extract::no_pipe()))?;
    let drain = std::thread::spawn(move || extract::tail(&mut err, STDERR_TAIL));
    let now = now();
    let mut entries = Vec::new();
    let mut seen = 0u64;
    let mut names = 0usize;
    let read = extract::lines(&mut child, out, m, |line| {
        seen += 1;
        if seen > MAX_ENTRIES {
            return false;
        }
        let Some(e) = listed_entry(line, now) else {
            let name = left_out_name(line).unwrap_or_default();
            let link = matches!(line.first(), Some(b'l' | b'h'));
            match clean(&name) {
                Some(path) => {
                    names += path.as_os_str().len();
                    left_out(Some(&path), link);
                }
                None if leaves(&name) => left_out(None, link),
                None => {}
            }
            return names <= most_names;
        };
        names += e.path.as_os_str().len();
        entries.push(e);
        names <= most_names
    });
    let status = match read {
        Ok(true) => child.wait().map_err(io),
        _ => Err(extract::finish(child, &read)
            .err()
            .map_or_else(String::new, why)),
    };
    let stderr = drain.join().unwrap_or_default();
    if seen > MAX_ENTRIES {
        return Err(tr!("archive-too-many", most = MAX_ENTRIES));
    }
    if names > most_names {
        let most = crate::props::short_size_floor(most_names as u64);
        return Err(tr!("archive-names-too-long", most = most));
    }
    match status? {
        s if s.success() => Ok((entries, seen)),
        s if ran_out(&s) => Err(tr!("archive-too-long")),
        _ if locked(&stderr) => Err(tr!("archive-locked")),
        _ => Err(extract::said(&stderr, &tr!("archive-unread"))),
    }
}

/// Whether bsdtar's `stderr` says an entry or the archive's header is encrypted: it wanted a
/// passphrase it had no way to read, or the format's decryption is not supported.
pub(crate) fn locked(stderr: &[u8]) -> bool {
    const SAID: [&str; 5] = [
        "Couldn't read passphrase",
        "Incorrect passphrase",
        "Passphrase required",
        "The archive header is encrypted",
        "The file content is encrypted",
    ];
    // Only as bsdtar's `<name>: <message>`, so an entry named for one of these is no error.
    let text = String::from_utf8_lossy(stderr);
    SAID.iter().any(|s| text.contains(&format!(": {s}")))
}

/// Whether bsdtar's `stderr` says a file it decrypted came out garbled: with a password given,
/// a wrong one that passed the check of its first bytes.
pub(crate) fn garbled(stderr: &[u8]) -> bool {
    const SAID: [&str; 7] = [
        "ZIP bad CRC",
        "ZIP decompression failed",
        "ZIP bad Authentication code",
        "Truncated ZIP file data",
        "ZIP compressed data is wrong size",
        "ZIP uncompressed data is wrong size",
        "ZIP uncompressed data is larger than the declared entry size",
    ];
    // An entry's own line, `<name>: <message>`; bsdtar's lines about its patterns start with
    // its name.
    let text = String::from_utf8_lossy(stderr);
    (text.lines())
        .filter(|l| !l.starts_with("bsdtar: "))
        .any(|l| SAID.iter().any(|s| l.contains(&format!(": {s}"))))
}

/// Why an encrypted entry did not come out: the archive is password-protected, or, read with a
/// `key`, that key does not open it.
pub fn refusal(key: Option<&Key>) -> String {
    match key {
        Some(_) => tr!("archive-wrong-key"),
        None => tr!("archive-locked"),
    }
}

/// The most central directory bytes [`zip_encrypted`] reads: about a million entries.
const MAX_ZIP_DIRECTORY: u64 = 64 << 20;

/// Whether `file` is a zip with an encrypted entry, by bit 0 of an entry's flags in its central
/// directory. A file that does not start as a zip, or whose end records do not read, is not.
pub fn zip_encrypted(file: &Path) -> bool {
    zip_locked(file, 0).is_some_and(|(any, _)| any)
}

/// How many of a zip's smallest encrypted files [`try_key`] reads: a wrong zip password passes
/// libarchive's check of one entry about once in 256 tries.
const KEY_CHECKS: usize = 3;

/// The most bytes [`try_key`] decrypts: once a file comes out that far, its password opened it.
const KEY_CHECK_BYTES: u64 = 64 << 20;

/// Whether the zip `file` has an encrypted entry, and the central directory names of its `most`
/// smallest files that vouch for a password ([`vouches`]) and that bsdtar reads back as they are
/// held (ASCII, or flagged and valid UTF-8), smallest first. Stops at the first encrypted entry when `most` is 0.
fn zip_locked(file: &Path, most: usize) -> Option<(bool, Vec<Vec<u8>>)> {
    directory_locked(&zip_directory(file)?, most)
}

/// The raw names of every encrypted entry of the zip `file`, by its central directory.
pub(crate) fn zip_locked_names(file: &Path) -> Option<Vec<Vec<u8>>> {
    let dir = zip_directory(file)?;
    let mut names = Vec::new();
    for r in zip_records(&dir) {
        let r = r?;
        if r.flags & 1 != 0 {
            names.push(r.name.to_vec());
        }
    }
    Some(names)
}

/// [`zip_locked`] for the central directory `dir`.
fn directory_locked(dir: &[u8], most: usize) -> Option<(bool, Vec<Vec<u8>>)> {
    let mut any = false;
    let mut smallest: Vec<(u64, Vec<u8>)> = Vec::new();
    for r in zip_records(dir) {
        let r = r?;
        if r.flags & 1 != 0 {
            any = true;
            if most == 0 {
                break;
            }
            let utf8 = r.flags & 0x800 != 0 && std::str::from_utf8(r.name).is_ok();
            if vouches(&r) && (r.name.is_ascii() || utf8) {
                smallest.push((r.size, r.name.to_vec()));
                smallest.sort();
                smallest.truncate(most);
            }
        }
    }
    Some((any, smallest.into_iter().map(|(_, n)| n).collect()))
}

/// Whether the record `r` can vouch for a password: an encrypted regular file with bytes. A link's
/// target comes out as held whatever the password, and an empty file has nothing to check.
fn vouches(r: &ZipRecord) -> bool {
    let regular = r
        .unix_mode
        .is_none_or(|m| matches!(m & 0o170000, 0 | 0o100000));
    r.flags & 1 != 0 && r.size > 0 && regular && !r.name.ends_with(b"/")
}

/// What a zip's central directory says of its entries' encryption and kinds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ZipLocks {
    /// An entry flags encryption.
    pub encrypted: bool,
    /// An entry has bytes; libarchive encrypts no entry without.
    pub files: bool,
    /// Every entry with bytes flags encryption.
    pub all_encrypted: bool,
    /// Every entry with bytes flags encryption with AES (method 99).
    pub all_aes: bool,
    /// An entry is a symbolic link or special file by its unix mode, whatever its name: one
    /// named as a folder (`x/`) lists as one.
    pub links: bool,
    /// An entry's name starts at the root or has a `..` step ([`leaves`]).
    pub outside: bool,
    /// An entry can vouch for a password ([`vouches`]).
    pub checkable: bool,
}

/// [`ZipLocks`] of the zip `file`, unless its central directory does not read.
pub(crate) fn zip_locks(file: &Path) -> Option<ZipLocks> {
    let dir = zip_directory(file)?;
    let mut locks = ZipLocks {
        all_encrypted: true,
        all_aes: true,
        ..ZipLocks::default()
    };
    for r in zip_records(&dir) {
        let r = r?;
        let encrypted = r.flags & 1 != 0;
        locks.encrypted |= encrypted;
        if r.size != 0 {
            locks.files = true;
            locks.all_encrypted &= encrypted;
            locks.all_aes &= encrypted && r.method == 99;
        }
        let kind = r.unix_mode.map_or(0, |m| m & 0o170000);
        locks.links |= ![0, 0o100000, 0o040000].contains(&kind);
        locks.outside |= leaves(r.name);
        locks.checkable |= vouches(&r);
    }
    Some(locks)
}

/// Whether the zip `file` holds an entry with bytes and every such entry is encrypted with AES,
/// by its central directory.
pub(crate) fn zip_sealed(file: &Path) -> bool {
    zip_locks(file).is_some_and(|l| l.files && l.all_aes)
}

/// The little-endian number of `n` bytes at `at` of `b`.
fn le(b: &[u8], at: usize, n: usize) -> Option<u64> {
    let bytes = b.get(at..at.checked_add(n)?)?;
    Some(bytes.iter().rev().fold(0u64, |v, &x| v << 8 | u64::from(x)))
}

/// The central directory of the zip `file`, unless it does not start as a zip, its end records
/// do not read, or the directory passes [`MAX_ZIP_DIRECTORY`].
fn zip_directory(file: &Path) -> Option<Vec<u8>> {
    zip_directory_upto(file, None)
}

/// The most central directory bytes [`zip_flags_encryption`] reads.
const FLAGS_DIRECTORY: u64 = 64 << 10;

/// Whether the zip `file` flags an encrypted entry among the records of the first
/// [`FLAGS_DIRECTORY`] bytes of its central directory: [`zip_encrypted`] for a folder listing,
/// which reads it of every zip shown. An encrypted zip flags its first file in practice.
pub fn zip_flags_encryption(file: &Path) -> bool {
    let dir = zip_directory_upto(file, Some(FLAGS_DIRECTORY));
    dir.and_then(|d| directory_locked(&d, 0))
        .is_some_and(|(any, _)| any)
}

/// Whether the zip `file` has its end records and its central directory where they say, as one cut
/// short has not. An error when that can't be read.
pub(crate) fn zip_whole(file: &std::fs::File) -> std::io::Result<bool> {
    let start = directory_in(file, Some(4))?;
    Ok(start.is_some_and(|d| d.is_empty() || d == b"PK\x01\x02"))
}

/// [`zip_directory`], or with `most` its first `most` bytes whatever its size.
fn zip_directory_upto(file: &Path, most: Option<u64>) -> Option<Vec<u8>> {
    directory_in(&regular(file)?, most).ok()?
}

/// [`zip_directory_upto`] of an open file, a failed read told apart from a file that is no whole zip.
fn directory_in(f: &std::fs::File, most: Option<u64>) -> std::io::Result<Option<Vec<u8>>> {
    let Some((offset, size)) = directory_place(f)? else {
        return Ok(None);
    };
    match most {
        Some(most) => read_at(f, offset, size.min(most)).map(Some),
        None if size > MAX_ZIP_DIRECTORY => Ok(None),
        None => read_at(f, offset, size).map(Some),
    }
}

fn read_at(f: &std::fs::File, at: u64, n: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![0; n as usize];
    std::os::unix::fs::FileExt::read_exact_at(f, &mut bytes, at)?;
    Ok(bytes)
}

/// Where the zip `f` holds its central directory, as its offset and size, by its end records.
fn directory_place(f: &std::fs::File) -> std::io::Result<Option<(u64, u64)>> {
    const EOCD: usize = 22;
    let len = f.metadata()?.len();
    let read = |at: u64, n: u64| match at.checked_add(n).is_none_or(|end| end > len) {
        true => Ok(None),
        false => read_at(f, at, n).map(Some),
    };
    // An empty zip is its end record alone.
    let starts = [*b"PK\x03\x04", *b"PK\x05\x06"];
    if !read(0, 4)?.is_some_and(|magic| starts.iter().any(|s| magic == s)) {
        return Ok(None);
    }
    let tail_len = len.min((EOCD + 0xffff) as u64);
    let Some(tail) = read(len - tail_len, tail_len)? else {
        return Ok(None);
    };
    let Some(end) = (0..(tail.len() + 1).saturating_sub(EOCD))
        .rev()
        .find(|&i| tail[i..i + 4] == *b"PK\x05\x06")
    else {
        return Ok(None);
    };
    let mut place = le(&tail, end + 16, 4).zip(le(&tail, end + 12, 4));
    if place.is_some_and(|(offset, size)| size == 0xffff_ffff || offset == 0xffff_ffff) {
        let record = (end.checked_sub(20))
            .filter(|&at| tail[at..at + 4] == *b"PK\x06\x07")
            .and_then(|at| le(&tail, at + 8, 8));
        let record = match record {
            Some(at) => read(at, 56)?.filter(|r| r[..4] == *b"PK\x06\x06"),
            None => None,
        };
        place = record.and_then(|r| le(&r, 48, 8).zip(le(&r, 40, 8)));
    }
    Ok(place.filter(|(offset, size)| offset.checked_add(*size).is_some_and(|end| end <= len)))
}

/// Clears the UTF-8 flag bsdtar sets on every name of the zip `zip` that is not ASCII from those
/// that are not UTF-8: it refuses to list or extract an entry flagged so. `zip` is one that
/// bsdtar wrote, open for writing.
pub(crate) fn unflag_bad_names(zip: &std::fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    const UTF8: u8 = 0x08;
    let zip = (std::fs::OpenOptions::new().read(true).write(true))
        .open(format!("/proc/self/fd/{}", zip.as_raw_fd()))?;
    let Some((start, size)) = directory_place(&zip)? else {
        return Ok(());
    };
    let dir = read_at(&zip, start, size)?;
    for r in zip_records(&dir) {
        let odd = || std::io::Error::from(std::io::ErrorKind::InvalidData);
        let r = r.ok_or_else(odd)?;
        if r.flags & 0x800 == 0 || std::str::from_utf8(r.name).is_ok() {
            continue;
        }
        let local = zip64_offset(&r).ok_or_else(odd)?;
        let head = read_at(&zip, local, 8)?;
        if head[..4] != *b"PK\x03\x04" {
            return Err(odd());
        }
        zip.write_all_at(&[head[7] & !UTF8], local + 7)?;
        zip.write_all_at(&[(r.flags >> 8) as u8 & !UTF8], start + r.at as u64 + 9)?;
    }
    Ok(())
}

/// One entry's record in a zip's central directory.
struct ZipRecord<'a> {
    /// Where the directory's bytes hold it.
    at: usize,
    flags: u64,
    method: u64,
    /// The mode of an entry made on unix.
    unix_mode: Option<u32>,
    /// The MS-DOS time and date, as one little-endian word.
    dos: u64,
    crc: u64,
    /// The compressed size, all ones when its zip64 extra field holds it, as the two below.
    packed: u64,
    /// The uncompressed size.
    size: u64,
    /// Where the zip holds the entry's local header.
    offset: u64,
    name: &'a [u8],
    extra: &'a [u8],
}

/// The records of the central directory `dir`, in order; a record that does not read ends them
/// with None.
fn zip_records(dir: &[u8]) -> impl Iterator<Item = Option<ZipRecord<'_>>> {
    let mut at = Some(0usize);
    std::iter::from_fn(move || {
        let here = at?;
        if dir.get(here..here + 4) != Some(b"PK\x01\x02") {
            return None;
        }
        let record = (|| {
            let name_len = le(dir, here + 28, 2)? as usize;
            let extra_len = le(dir, here + 30, 2)? as usize;
            let comment_len = le(dir, here + 32, 2)? as usize;
            let name_at = here + 46;
            let r = ZipRecord {
                at: here,
                flags: le(dir, here + 8, 2)?,
                method: le(dir, here + 10, 2)?,
                unix_mode: match le(dir, here + 5, 1)? {
                    3 => Some((le(dir, here + 38, 4)? >> 16) as u32),
                    _ => None,
                },
                dos: le(dir, here + 12, 4)?,
                crc: le(dir, here + 16, 4)?,
                packed: le(dir, here + 20, 4)?,
                size: le(dir, here + 24, 4)?,
                offset: le(dir, here + 42, 4)?,
                name: dir.get(name_at..name_at + name_len)?,
                extra: dir.get(name_at + name_len..name_at + name_len + extra_len)?,
            };
            Some((r, name_at + name_len + extra_len + comment_len))
        })();
        at = record.as_ref().map(|(_, next)| *next);
        Some(record.map(|(r, _)| r))
    })
}

/// One entry of a zip by its central directory, links and the other entries [`list`] leaves out
/// included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stored {
    pub path: PathBuf,
    pub folder: bool,
    pub crc: u32,
    pub size: u64,
}

/// Every entry of the zip `file` by its central directory, in order, less one naming its top
/// folder (`./`). None when it does not read or names an entry outside its folder.
pub(crate) fn zip_stored(file: &Path) -> Option<Vec<Stored>> {
    let dir = zip_directory(file)?;
    let mut stored = Vec::new();
    for r in zip_records(&dir) {
        let r = r?;
        let Some(path) = clean(r.name) else {
            match leaves(r.name) {
                true => return None,
                false => continue,
            }
        };
        stored.push(Stored {
            path,
            folder: r.name.ends_with(b"/"),
            crc: r.crc as u32,
            size: zip64_size(&r)?,
        });
    }
    Some(stored)
}

/// A record's uncompressed size, from its zip64 extra field when the record's own is all ones.
fn zip64_size(r: &ZipRecord) -> Option<u64> {
    match r.size {
        ONES => le(zip64(r)?, 0, 8),
        size => Some(size),
    }
}

/// A record's local header offset, as [`zip64_size`] reads the size.
fn zip64_offset(r: &ZipRecord) -> Option<u64> {
    // The field holds, in this order, only those that are all ones.
    let before = [r.size, r.packed].iter().filter(|n| **n == ONES).count();
    match r.offset {
        ONES => le(zip64(r)?, 8 * before, 8),
        offset => Some(offset),
    }
}

const ONES: u64 = 0xffff_ffff;

/// What a record's zip64 extra field holds.
fn zip64<'a>(r: &ZipRecord<'a>) -> Option<&'a [u8]> {
    let mut x = r.extra;
    while let (Some(id), Some(n)) = (le(x, 0, 2), le(x, 2, 2)) {
        if id == 1 {
            return x.get(4..4 + n as usize);
        }
        x = x.get(4 + n as usize..)?;
    }
    None
}

/// A central directory record's modification time as libarchive reads it: the last NTFS time
/// its extra fields hold, before or after any other, else their last Unix time (extended
/// timestamp, PKWARE or Info-ZIP Unix), else its local MS-DOS time.
fn zip_time(r: &ZipRecord) -> Option<i64> {
    const NTFS_EPOCH: i64 = 11_644_473_600;
    let (mut unix, mut ntfs) = (None, None);
    let mut x = r.extra;
    while let (Some(id), Some(n)) = (le(x, 0, 2), le(x, 2, 2)) {
        let Some(data) = x.get(4..4 + n as usize) else {
            break;
        };
        match id {
            0x5455 if data.first().is_some_and(|f| f & 1 != 0) => {
                unix = le(data, 1, 4).map(|t| t as i64).or(unix);
            }
            0x000d | 0x5855 => unix = le(data, 4, 4).map(|t| t as i64).or(unix),
            0x000a => {
                let mut tags = data.get(4..).unwrap_or_default();
                while let (Some(tag), Some(len)) = (le(tags, 0, 2), le(tags, 2, 2)) {
                    if tag == 1 && len >= 24 {
                        let ticks = le(tags, 4, 8).map(|t| t as i64 / 10_000_000 - NTFS_EPOCH);
                        ntfs = ticks.or(ntfs);
                    }
                    tags = tags.get(4 + len as usize..).unwrap_or_default();
                }
            }
            _ => {}
        }
        x = &x[4 + n as usize..];
    }
    ntfs.or(unix).or_else(|| {
        let (time, date) = (r.dos & 0xffff, r.dos >> 16);
        let [year, mon, day] = [(date >> 9) + 1980, (date >> 5) & 15, date & 31];
        let [hour, min, sec] = [time >> 11, (time >> 5) & 63, (time & 31) * 2];
        let at = |v: u64| v as i32;
        local_time(at(year), at(mon) - 1, at(day), (at(hour), at(min), at(sec)))
    })
}

/// Whether `key` opens the encrypted zip `archive`: whether bsdtar reads one of its
/// [`KEY_CHECKS`] smallest encrypted files whose names read back with it, else the start of the
/// whole zip, decrypting up to [`KEY_CHECK_BYTES`]. One that opens one of those files and not the
/// rest opens the zip as far as Extract then asks for another; the whole zip opens only when
/// every encrypted file reached opens. Err says why it could not tell;
/// cancelling `m` stops it.
pub fn try_key(archive: &Path, key: &Key, m: &Meter) -> Result<bool, String> {
    let names = zip_locked(archive, KEY_CHECKS).map_or_else(Vec::new, |(_, n)| n);
    let checked: Vec<PathBuf> = names.iter().filter_map(|n| clean(n)).collect();
    if checked.is_empty() {
        let whole = ["bsdtar", "-xO", "-f"]
            .map(OsString::from)
            .into_iter()
            .chain([archive.into()])
            .collect::<Vec<_>>();
        return opens(archive, &whole, key, m);
    }
    for name in &checked {
        if opens(archive, &members_argv(archive, [name.as_path()]), key, m)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether bsdtar running `argv` on `archive` decrypts with `key`: it ends cleanly, or writes
/// [`KEY_CHECK_BYTES`] after asking for the key with no error so far.
fn opens(archive: &Path, argv: &[OsString], key: &Key, m: &Meter) -> Result<bool, String> {
    let budget = cpu_secs(archive_bytes(archive).saturating_add(KEY_CHECK_BYTES));
    let why = |f: Failure| f.why();
    let mut child = spawn(argv, budget, std::slice::from_ref(key)).map_err(why)?;
    let out = child.stdout.take().ok_or_else(|| why(extract::no_pipe()))?;
    let mut err = child.stderr.take().ok_or_else(|| why(extract::no_pipe()))?;
    let drain = std::thread::spawn(move || extract::tail(&mut err, STDERR_TAIL));
    let mut out_bytes = 0u64;
    let read = extract::chunks(
        &mut child,
        out,
        m,
        |chunk| {
            out_bytes = out_bytes.saturating_add(chunk.len() as u64);
            out_bytes < KEY_CHECK_BYTES
        },
        || {},
    );
    let far_enough = out_bytes >= KEY_CHECK_BYTES;
    if far_enough {
        let _ = child.kill();
    }
    let status = match far_enough {
        true => child.wait().map_err(io),
        false => extract::finish_status(child, &read).map_err(why),
    };
    let stderr = drain.join().unwrap_or_default();
    let refused = locked(&stderr) || garbled(&stderr);
    match status? {
        // The bytes past the ask may still be an unencrypted file's, or a wrong password's that
        // passed the check of the first bytes; with no ask yet they say nothing.
        _ if far_enough => Ok(asked(&stderr) && !refused),
        _ if refused => Ok(false),
        s if s.success() => Ok(true),
        s if ran_out(&s) => Err(tr!("archive-too-long")),
        _ => Err(extract::said(&stderr, &tr!("archive-unread"))),
    }
}

/// Whether every file of the zip open as `zip` decrypts whole with `key`, each one's CRC or
/// authentication code holding, by bsdtar's `-x -O` under `cpu` seconds. A copy (`-c @zip`)
/// before libarchive 3.8.11 passes over a failed authentication code and exits 0, so a rewrite
/// cannot tell by itself. `read` takes the bytes decrypted so far. Err says why it could not
/// tell; cancelling `m` stops it.
pub(crate) fn decrypts_whole(
    zip: &std::fs::File,
    key: &Key,
    (cpu, read): (u64, &mut dyn FnMut(u64)),
    m: &Meter,
) -> Result<bool, String> {
    let fd = std::os::fd::AsRawFd::as_raw_fd(zip);
    let argv: Vec<OsString> = (["bsdtar", "-xO", "-f"].map(OsString::from).into_iter())
        .chain([format!("/proc/self/fd/{fd}").into()])
        .collect();
    let why = |f: Failure| f.why();
    let mut child = spawn_on(&argv, zip, cpu, std::slice::from_ref(key)).map_err(why)?;
    let out = child.stdout.take().ok_or_else(|| why(extract::no_pipe()))?;
    let mut err = child.stderr.take().ok_or_else(|| why(extract::no_pipe()))?;
    let drain = std::thread::spawn(move || extract::tail(&mut err, STDERR_TAIL));
    let mut bytes = 0u64;
    let chunked = |chunk: &[u8]| {
        bytes = bytes.saturating_add(chunk.len() as u64);
        read(bytes);
        true
    };
    let read = extract::chunks(&mut child, out, m, chunked, || {});
    let status = extract::finish_status(child, &read).map_err(why);
    let stderr = drain.join().unwrap_or_default();
    match status? {
        _ if locked(&stderr) || garbled(&stderr) => Ok(false),
        s if s.success() => Ok(true),
        s if ran_out(&s) => Err(tr!("archive-too-long")),
        _ => Err(extract::said(&stderr, &tr!("archive-unread"))),
    }
}

/// Whether bsdtar asked for a passphrase: it reached an encrypted file and read the key.
fn asked(stderr: &[u8]) -> bool {
    stderr.windows(17).any(|w| w == b"Enter passphrase:")
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The eight words a `bsdtar -tv --numeric-owner` line starts with (mode, links, uid, gid, size
/// and a three-word date), then the rest: the name after a space.
fn line_words(line: &[u8]) -> Option<([&[u8]; 8], &[u8])> {
    let mut rest = line;
    let mut words = [&line[..0]; 8];
    for w in &mut words {
        rest = &rest[rest.iter().position(|&b| b != b' ')?..];
        (*w, rest) = rest.split_at(rest.iter().position(|&b| b == b' ')?);
    }
    Some((words, rest))
}

/// The file or folder a `bsdtar -tv --numeric-owner` line lists ([`line_words`]). Links, devices
/// and names that leave the folder give `None`.
fn listed_entry(line: &[u8], now: i64) -> Option<Entry> {
    let (words, rest) = line_words(line)?;
    let kind = match words[0].first()? {
        b'-' => Kind::File,
        b'd' => Kind::Folder,
        _ => return None,
    };
    let size = std::str::from_utf8(words[4]).ok()?.parse().ok()?;
    let [month, day, third] = [words[5], words[6], words[7]].map(|w| std::str::from_utf8(w).ok());
    Some(Entry {
        path: clean(&unescape(rest.strip_prefix(b" ")?))?,
        kind,
        size: if kind == Kind::File { size } else { 0 },
        modified: listed_time(month?, day?, third?, now),
        mode: listed_mode(line),
        crc: None,
    })
}

/// The name of an entry [`listed_entry`] leaves out, unescaped: a symlink's without its last
/// ` -> target`, a hard link's without its last ` link to target`, a device's as it is.
fn left_out_name(line: &[u8]) -> Option<Vec<u8>> {
    let (words, rest) = line_words(line)?;
    let name = rest.strip_prefix(b" ")?;
    let before = |sep: &[u8]| {
        let at = name.windows(sep.len()).rposition(|w| w == sep);
        at.map_or(name, |at| &name[..at])
    };
    let name = match words[0].first()? {
        b'l' => before(b" -> "),
        b'h' => before(b" link to "),
        _ => name,
    };
    Some(unescape(name))
}

/// Whether `name` starts at the root or has a `..` step.
fn leaves(name: &[u8]) -> bool {
    (Path::new(OsStr::from_bytes(name)).components())
        .any(|c| matches!(c, Component::RootDir | Component::ParentDir))
}

/// The permission bits of a listing's line, read off its `-rwxr-xr-x` word.
fn listed_mode(line: &[u8]) -> u32 {
    let word = line.get(1..10).unwrap_or_default();
    (word.iter().enumerate()).fold(0, |mode, (i, &b)| {
        let on = match i % 3 {
            0 => b == b'r',
            1 => b == b'w',
            _ => matches!(b, b'x' | b's' | b't'),
        };
        mode | (u32::from(on) << (8 - i))
    })
}

/// A listing's local date, `Mon D` then `HH:MM` within half a year of `now` or the year further
/// off, as seconds since the epoch.
fn listed_time(month: &str, day: &str, third: &str, now: i64) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mon = MONTHS.iter().position(|m| *m == month)? as i32;
    let day: i32 = day.parse().ok()?;
    let at = |year: i32, hour: i32, min: i32| local_time(year, mon, day, (hour, min, 0));
    match third.split_once(':') {
        None => at(third.parse().ok()?, 0, 0),
        Some((h, m)) => {
            let (h, m) = (h.parse().ok()?, m.parse().ok()?);
            let year = crate::locale::localtime(now).tm_year + 1900;
            (year - 1..=year + 1)
                .filter_map(|y| at(y, h, m))
                .min_by_key(|t| (t - now).abs())
        }
    }
}

/// The local time `year`, `mon` (0 for January), `day` at `(hour, min, sec)`, as seconds since
/// the epoch.
fn local_time(year: i32, mon: i32, day: i32, (hour, min, sec): (i32, i32, i32)) -> Option<i64> {
    // SAFETY: `tm` is a zeroed struct mktime reads and normalises in place.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday) = (year - 1900, mon, day);
    (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (hour, min, sec, -1);
    // SAFETY: as above.
    let t = unsafe { libc::mktime(&mut tm) };
    (t != -1).then_some(t as i64)
}

/// A listed name with bsdtar's escapes read back to bytes: `\\`, the C control letters and
/// `\ooo` octal for every other byte it does not print.
pub(crate) fn unescape(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    let mut i = 0;
    while i < name.len() {
        if name[i] != b'\\' {
            out.push(name[i]);
            i += 1;
            continue;
        }
        let octal = name
            .get(i + 1..i + 4)
            .filter(|d| d.iter().all(|b| (b'0'..=b'7').contains(b)));
        if let Some(d) = octal {
            out.push(d.iter().fold(0u8, |n, b| n.wrapping_mul(8) + (b - b'0')));
            i += 4;
            continue;
        }
        let byte = match name.get(i + 1) {
            Some(b'\\') => b'\\',
            Some(b'a') => 0x07,
            Some(b'b') => 0x08,
            Some(b'f') => 0x0c,
            Some(b'n') => b'\n',
            Some(b'r') => b'\r',
            Some(b't') => b'\t',
            Some(b'v') => 0x0b,
            _ => {
                out.push(b'\\');
                i += 1;
                continue;
            }
        };
        out.push(byte);
        i += 2;
    }
    out
}

/// `name` without its leading `./` and trailing `/`, when every step of it is a plain name;
/// `None` for the top folder itself and for a path from the root or with a `..` step.
pub(crate) fn clean(name: &[u8]) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for c in Path::new(OsStr::from_bytes(name)).components() {
        match c {
            Component::Normal(n) => path.push(n),
            Component::CurDir => {}
            Component::RootDir | Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

/// An archive as it was listed: its device, inode, size and modification time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp(u64, u64, u64, i64, i64);

impl Stamp {
    fn of(file: &Path) -> Option<Stamp> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(file).ok()?;
        Some(Stamp(m.dev(), m.ino(), m.size(), m.mtime(), m.mtime_nsec()))
    }
}

/// One window's archive listings: each archive's entries, kept while it is unchanged, so moving
/// around inside it lists it once. Clones share them. Made [`Listings::waking`], they fill a
/// compressed tar's times in to the second after it lists ([`seconds`]).
#[derive(Clone, Default)]
pub struct Listings(Arc<Mutex<ListingsInner>>);

/// One archive's listing, or why it failed.
type Listed = Result<Arc<Vec<Entry>>, String>;

#[derive(Default)]
struct ListingsInner {
    /// The last [`KEPT_LISTINGS`] archives listed, oldest first; a failure is kept as well, so
    /// a visit back does not pay for it again.
    listed: VecDeque<(PathBuf, Stamp, Listed)>,
    /// The view's listing under way, which readers beside join.
    running: Option<(PathBuf, Stamp, Arc<Flight>)>,
    /// The last [`KEPT_LISTINGS`] archives [`Listings::entries_beside`] listed, apart from
    /// `listed` so they never push the view's out.
    beside: VecDeque<(PathBuf, Stamp, Listed)>,
    /// The links each archive last listed holds, oldest first ([`Listings::links_in`]).
    links: VecDeque<(PathBuf, Vec<PathBuf>)>,
    /// Where the entries of each archive the view last showed may be copied, oldest first
    /// ([`Listings::store`]).
    stores: VecDeque<(PathBuf, Store)>,
    /// The listings beside under way, one per archive, which its other readers and the view join.
    flights: Vec<(PathBuf, Stamp, Arc<Flight>)>,
    /// Cancelled by [`Listings::close_beside`]: no listing beside starts again, and readers
    /// beside stop waiting.
    closed: Arc<Meter>,
    /// Runs on a listing's thread before bsdtar starts, for tests to hold one there.
    #[cfg(test)]
    before_list: Option<BeforeList>,
    /// The password checks running ([`Listings::check_key`]).
    checking: Vec<Arc<Meter>>,
    /// The passwords [`Listings::keep`] was given, kept while the window lasts and the zip is
    /// unchanged.
    keys: Vec<(PathBuf, Stamp, Key)>,
    /// Compressed tars listed with `-tv`'s times, which [`Listings::fill_times`] has yet to
    /// fill in.
    untimed: Vec<(PathBuf, Stamp)>,
    /// The pass filling an archive's times in, one at a time.
    timing: Option<(PathBuf, Stamp, Arc<Meter>)>,
    /// The archives whose times were filled in since [`Listings::take_timed`].
    timed: Vec<PathBuf>,
    /// Runs on the pass's thread once it filled an archive's times in.
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl ListingsInner {
    /// `archive`'s password while it is as `stamp` says; a password of the zip before it
    /// changed goes.
    fn key(&mut self, archive: &Path, stamp: Option<Stamp>) -> Option<Key> {
        self.keys
            .retain(|(p, s, _)| p != archive || Some(*s) == stamp);
        let held = self.keys.iter().find(|(p, ..)| p == archive);
        held.map(|(_, _, k)| k.clone())
    }

    /// Keeps the view's `listed` of `archive` as `stamp`, in place of one kept beside it.
    fn keep_listed(&mut self, archive: &Path, stamp: Stamp, listed: Listed) {
        self.beside.retain(|(p, ..)| p != archive);
        self.listed.retain(|(p, ..)| p != archive);
        if self.listed.len() >= KEPT_LISTINGS {
            self.listed.pop_front();
        }
        self.untimed.retain(|(p, _)| p != archive);
        if listed.is_ok() && compressed(archive) {
            self.untimed.push((archive.to_path_buf(), stamp));
        }
        (self.listed).push_back((archive.to_path_buf(), stamp, listed));
    }

    /// Stops the view's listing, and wakes the flights it may be waiting on.
    fn stop_running(&self) {
        if let Some((.., f)) = &self.running {
            f.meter.cancel();
        }
        for (.., f) in &self.flights {
            f.wake();
        }
    }
}

#[cfg(test)]
type BeforeList = Arc<dyn Fn(&Path, &Meter) + Send + Sync>;

/// One listing under way, the view's or one beside it, and its outcome once it lands or is
/// cancelled.
#[derive(Default)]
struct Flight {
    meter: Meter,
    landed: Mutex<Option<Listed>>,
    cv: std::sync::Condvar,
}

impl Flight {
    /// Sets the outcome unless one is set, and wakes the readers waiting on it.
    fn land(&self, listed: Listed) {
        let mut landed = self.landed.lock().unwrap_or_else(|e| e.into_inner());
        landed.get_or_insert(listed);
        self.cv.notify_all();
    }

    /// The outcome once it lands, or None once `stop` is cancelled first; the canceller calls
    /// [`Flight::wake`].
    fn wait_unless(&self, stop: &Meter) -> Option<Listed> {
        let landed = self.landed.lock().unwrap_or_else(|e| e.into_inner());
        let landed = (self
            .cv
            .wait_while(landed, |l| l.is_none() && !stop.cancelled()))
        .unwrap_or_else(|e| e.into_inner());
        landed.clone().filter(|_| !stop.cancelled())
    }

    /// Wakes the readers waiting on this flight to look at their stop again. The lock keeps a
    /// reader between its look and its wait from missing the wake.
    fn wake(&self) {
        let _landed = self.landed.lock().unwrap_or_else(|e| e.into_inner());
        self.cv.notify_all();
    }
}

/// A password [`Listings::check_key`] found opens a zip as it was then, for [`Listings::keep`].
#[derive(Debug)]
pub struct Opened(PathBuf, Stamp, Key);

impl Listings {
    /// Listings that fill each compressed tar's times in on a thread after it lists, calling
    /// `wake` there when they land: [`Listings::take_timed`] names the archive, which lists
    /// again with them.
    pub fn waking(wake: impl Fn() + Send + Sync + 'static) -> Listings {
        let inner = ListingsInner {
            wake: Some(Arc::new(wake)),
            ..Default::default()
        };
        Listings(Arc::new(Mutex::new(inner)))
    }

    /// `archive`'s entries, listed again only when it changed. A listing started here cancels
    /// the one running, which [`Listings::cancel`] also stops.
    pub fn entries(&self, archive: &Path) -> Listed {
        self.listing(archive)
            .unwrap_or_else(|| Err(Failure::Cancelled.why()))
    }

    /// [`Listings::entries`] for a reader beside the view (a folder tree): a listing the view
    /// keeps is taken, and an archive it does not keep lists without stopping the view's listing,
    /// kept beside it while unchanged. Readers of one archive share one listing, the view's
    /// included, and other archives list at once beside it. [`Listings::close_beside`] stops
    /// them.
    pub fn entries_beside(&self, archive: &Path) -> Listed {
        let Some(stamp) = Stamp::of(archive) else {
            return Err(tr!("archive-missing"));
        };
        let flight = Arc::new(Flight::default());
        let (key, closed) = loop {
            let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let held = (inner.listed.iter().chain(&inner.beside))
                .find(|(p, s, _)| p == archive && *s == stamp);
            if let Some((.., listed)) = held {
                return listed.clone();
            }
            let closed = inner.closed.clone();
            if closed.cancelled() {
                return Err(Failure::Cancelled.why());
            }
            let flying = (inner.flights.iter().chain(&inner.running))
                .find(|(p, s, _)| p == archive && *s == stamp);
            if let Some((.., other)) = flying {
                let other = other.clone();
                drop(inner);
                let Some(listed) = other.wait_unless(&closed) else {
                    return Err(Failure::Cancelled.why());
                };
                // The view stopped its listing, or a password came: this reader still wants one.
                if other.meter.cancelled() && !closed.cancelled() {
                    continue;
                }
                return listed;
            }
            (inner.flights).push((archive.to_path_buf(), stamp, flight.clone()));
            break (inner.key(archive, Some(stamp)), closed);
        };
        self.before_list(archive, &flight.meter);
        let listed = self.list(archive, key.as_ref(), &flight.meter);
        drop(key);
        let listed = match flight.meter.cancelled() {
            true => Err(Failure::Cancelled.why()),
            false => listed,
        };
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.flights.retain(|(.., f)| !Arc::ptr_eq(f, &flight));
        if !flight.meter.cancelled() {
            inner.beside.retain(|(p, ..)| p != archive);
            if inner.beside.len() >= KEPT_LISTINGS {
                inner.beside.pop_front();
            }
            (inner.beside).push_back((archive.to_path_buf(), stamp, listed.clone()));
        }
        drop(inner);
        flight.land(listed.clone());
        // Listings::keep stopped it for a password: list again with it.
        if flight.meter.cancelled() && !closed.cancelled() {
            return self.entries_beside(archive);
        }
        listed
    }

    /// Stops the listings beside under way, so their readers return at once, and every later
    /// one: the window closes.
    pub fn close_beside(&self) {
        let inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.closed.cancel();
        for (.., flight) in &inner.flights {
            flight.meter.cancel();
            flight.land(Err(Failure::Cancelled.why()));
        }
        if let Some((.., view)) = &inner.running {
            view.wake();
        }
    }

    /// [`Listings::entries`], or None when another listing or [`Listings::cancel`] stopped it.
    pub fn listing(&self, archive: &Path) -> Option<Listed> {
        let stamp = match Stamp::of(archive) {
            Some(s) => s,
            None => return Some(Err(tr!("archive-missing"))),
        };
        let store = Store::of(archive);
        let flight = Arc::new(Flight::default());
        let beside = {
            let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
            inner.stores.retain(|(p, _)| p != archive);
            if inner.stores.len() >= 2 * KEPT_LISTINGS {
                inner.stores.pop_front();
            }
            inner.stores.push_back((archive.to_path_buf(), store));
            if let Some((_, _, listed)) =
                (inner.listed.iter()).find(|(p, s, _)| p == archive && *s == stamp)
            {
                let listed = listed.clone();
                drop(inner);
                self.fill_times(archive, stamp);
                return Some(listed);
            }
            let kept = (inner.beside.iter()).find(|(p, s, _)| p == archive && *s == stamp);
            if let Some((.., listed)) = kept {
                let listed = listed.clone();
                inner.keep_listed(archive, stamp, listed.clone());
                drop(inner);
                self.fill_times(archive, stamp);
                return Some(listed);
            }
            inner.stop_running();
            inner.running = Some((archive.to_path_buf(), stamp, flight.clone()));
            let beside = (inner.flights.iter()).find(|(p, s, _)| p == archive && *s == stamp);
            beside.map(|(.., f)| f.clone())
        };
        // A listing beside that close_beside or keep stopped leaves this one to list on its own.
        let joined =
            beside.and_then(|b| (b.wait_unless(&flight.meter)).filter(|_| !b.meter.cancelled()));
        let listed = match joined {
            Some(listed) => listed,
            None if flight.meter.cancelled() => Err(Failure::Cancelled.why()),
            None => {
                let key =
                    (self.0.lock().unwrap_or_else(|e| e.into_inner())).key(archive, Some(stamp));
                self.before_list(archive, &flight.meter);
                self.list(archive, key.as_ref(), &flight.meter)
            }
        };
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if (inner.running.as_ref()).is_some_and(|(.., r)| Arc::ptr_eq(r, &flight)) {
            inner.running = None;
        }
        if flight.meter.cancelled() {
            drop(inner);
            flight.land(Err(Failure::Cancelled.why()));
            return None;
        }
        inner.keep_listed(archive, stamp, listed.clone());
        drop(inner);
        flight.land(listed.clone());
        self.fill_times(archive, stamp);
        Some(listed)
    }

    /// [`list_with_links`], keeping the links for [`Listings::links_in`].
    fn list(&self, archive: &Path, key: Option<&Key>, m: &Meter) -> Listed {
        let (entries, links) = list_with_links(archive, key, m)?;
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.links.retain(|(p, _)| p != archive);
        if inner.links.len() >= 2 * KEPT_LISTINGS {
            inner.links.pop_front();
        }
        inner.links.push_back((archive.to_path_buf(), links));
        Ok(Arc::new(entries))
    }

    /// Where the entries of `archive`, as the view last listed it, may be copied ([`Store::of`]):
    /// without asking its mount, so for a program's loop. One not listed goes to memory.
    pub fn store(&self, archive: &Path) -> Store {
        let inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let known = inner.stores.iter().find(|(p, _)| p == archive);
        known.map_or(Store::Memory(None), |(_, store)| store.clone())
    }

    /// The links directly in the folder `inner` of `archive` as last listed, which its entries
    /// leave out and extracting the whole archive brings out; those with a dot name only with
    /// `hidden`.
    pub fn links_in(&self, archive: &Path, inner: &Path, hidden: bool) -> usize {
        let dotted = |p: &Path| {
            p.file_name()
                .is_some_and(|n| n.as_bytes().starts_with(b"."))
        };
        self.count_links(archive, |p| {
            p.parent() == Some(inner) && (hidden || !dotted(p))
        })
    }

    /// The links below the entries `picked` of `archive` as last listed, which a copy of those
    /// leaves out ([`copy_job`]).
    pub fn links_below(&self, archive: &Path, picked: &[PathBuf]) -> usize {
        self.count_links(archive, |p| picked.iter().any(|top| p.starts_with(top)))
    }

    fn count_links(&self, archive: &Path, counts: impl Fn(&Path) -> bool) -> usize {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let links = state.links.iter().find(|(p, _)| p == archive);
        links.map_or(0, |(_, links)| links.iter().filter(|p| counts(p)).count())
    }

    #[cfg(test)]
    fn before_list(&self, archive: &Path, meter: &Meter) {
        let before = self.0.lock().unwrap().before_list.clone();
        if let Some(before) = before {
            before(archive, meter);
        }
    }

    #[cfg(not(test))]
    fn before_list(&self, _: &Path, _: &Meter) {}

    /// Starts the pass filling in the times of `archive`, listed as `stamp`, when it is a
    /// compressed tar not yet filled in and no pass for it runs; it stops the pass of another
    /// archive. A pass [`Listings::cancel`] stops starts again at the next listing.
    fn fill_times(&self, archive: &Path, stamp: Stamp) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let this = (archive.to_path_buf(), stamp);
        let Some(wake) = inner.wake.clone() else {
            return;
        };
        let running = (inner.timing.as_ref())
            .is_some_and(|(p, s, m)| (p, s) == (&this.0, &this.1) && !m.cancelled());
        if running || !inner.untimed.contains(&this) {
            return;
        }
        let meter = Arc::new(Meter::default());
        let old = inner.timing.replace((this.0.clone(), stamp, meter.clone()));
        if let Some((_, _, m)) = old {
            m.cancel();
        }
        drop(inner);
        let listings = self.clone();
        std::thread::spawn(move || {
            let times = seconds(&this.0, &meter);
            let mut inner = listings.0.lock().unwrap_or_else(|e| e.into_inner());
            if (inner.timing.as_ref()).is_some_and(|(_, _, m)| Arc::ptr_eq(m, &meter)) {
                inner.timing = None;
            }
            if meter.cancelled() {
                return;
            }
            inner.untimed.retain(|u| *u != this);
            let held = (inner.listed.iter_mut())
                .find(|(p, s, _)| (p, s) == (&this.0, &this.1))
                .and_then(|(_, _, l)| l.as_mut().ok());
            let (Some(entries), Some(times)) = (held, times) else {
                return;
            };
            set_times(Arc::<Vec<Entry>>::make_mut(entries), times);
            inner.timed.push(this.0);
            drop(inner);
            wake();
        });
    }

    /// The archives whose times were filled in since the last take.
    pub fn take_timed(&self) -> Vec<PathBuf> {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut inner.timed)
    }

    /// The entries `archive` was last listed with, without asking whether it changed since: what
    /// a compressed folder on view shows.
    pub fn kept(&self, archive: &Path) -> Option<Arc<Vec<Entry>>> {
        let inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let listed = inner.listed.iter().rev().find(|(p, ..)| p == archive);
        listed.and_then(|(_, _, l)| l.as_ref().ok().cloned())
    }

    /// The password this window opened `archive` with, while it is unchanged.
    pub fn key(&self, archive: &Path) -> Option<Key> {
        let stamp = Stamp::of(archive);
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.key(archive, stamp)
    }

    /// Whether this window holds a password for `archive`, without asking whether it changed
    /// since, so no stat runs.
    pub fn holds_key(&self, archive: &Path) -> bool {
        let inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.keys.iter().any(|(p, ..)| p == archive)
    }

    /// Whether `archive` is an encrypted zip the window holds no password for, so opening it
    /// asks for one.
    pub fn wants_key(&self, archive: &Path) -> bool {
        zip_encrypted(archive) && self.key(archive).is_none()
    }

    /// Whether `key` opens `archive` ([`try_key`]), Some when it does. [`Listings::cancel`] stops
    /// the check.
    pub fn check_key(&self, archive: &Path, key: Key) -> Result<Option<Opened>, String> {
        let stamp = Stamp::of(archive).ok_or_else(|| tr!("archive-missing"))?;
        let meter = Arc::new(Meter::default());
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.checking.push(meter.clone());
        drop(inner);
        let opens = try_key(archive, &key, &meter);
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.checking.retain(|m| !Arc::ptr_eq(m, &meter));
        match opens {
            _ if meter.cancelled() => Err(Failure::Cancelled.why()),
            Ok(true) => Ok(Some(Opened(archive.to_path_buf(), stamp, key))),
            Ok(false) => Ok(None),
            Err(why) => Err(why),
        }
    }

    /// Keeps the password `opened` for the window, and has its zip listed again: a listing beside
    /// under way stops, and its readers list again with the password.
    pub fn keep(&self, Opened(archive, stamp, key): Opened) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.keys.retain(|(p, ..)| *p != archive);
        inner.listed.retain(|(p, ..)| *p != archive);
        inner.beside.retain(|(p, ..)| *p != archive);
        for (.., f) in inner.flights.iter().filter(|(p, ..)| *p == archive) {
            f.meter.cancel();
            f.land(Err(Failure::Cancelled.why()));
        }
        inner.flights.retain(|(p, ..)| *p != archive);
        inner.keys.push((archive, stamp, key));
    }

    /// Stops the listing, the password checks and the times pass running: the window has left
    /// the archive, or closes.
    pub fn cancel(&self) {
        let inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.stop_running();
        let timing = inner.timing.iter().map(|(_, _, m)| m);
        for m in inner.checking.iter().chain(timing) {
            m.cancel();
        }
    }
}

/// Types that run when opened besides [`crate::program::opens_as_a_program`]'s: launchers,
/// scripts and binaries, which a desktop opens by running them or handing them to an interpreter.
const RUN_TYPES: [&str; 11] = [
    "application/x-desktop",
    "application/x-shellscript",
    "application/x-executable",
    "application/x-pie-executable",
    "application/x-sharedlib",
    "application/x-perl",
    "application/x-ruby",
    "text/x-python",
    "text/x-python3",
    "application/x-java-jnlp-file",
    "application/x-msdos-program",
];

/// Name suffixes that run whatever type the MIME database gives them, as an interpreter or a
/// Windows layer registered for them would.
const RUN_SUFFIXES: [&str; 22] = [
    "desktop", "sh", "py", "rb", "pl", "jnlp", "exe", "com", "scr", "pif", "bat", "cmd", "vbs",
    "vbe", "msi", "msp", "lnk", "reg", "url", "hta", "jar", "appimage",
];

/// Whether `copy`, a file copied out of an archive with the type `mime` by its name, would run
/// as a program where it lies: a runnable type or suffix, a type whose default program in `apps`
/// runs it, or an ELF binary or `#!` script by its head.
pub fn runs_as_a_program(copy: &Path, mime: Option<&str>, apps: &[crate::apps::AppEntry]) -> bool {
    let mut head = [0u8; 4];
    let read = std::fs::File::open(copy).and_then(|mut f| f.read(&mut head));
    let head = &head[..read.unwrap_or(0)];
    let suffix = copy
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    let app = mime.and_then(|m| crate::props::default_app_entry(m, apps));
    crate::program::opens_as_a_program(copy, mime, app)
        || mime.is_some_and(|m| RUN_TYPES.contains(&m.to_ascii_lowercase().as_str()))
        || suffix.is_some_and(|s| RUN_SUFFIXES.contains(&s.as_str()))
        || head.starts_with(b"\x7fELF")
        || head.starts_with(b"#!")
}

/// The file and the path inside it an address names when `path` reaches below a file: `path`'s
/// nearest ancestor (or itself) that is a file, and the plain names under it. `None` when the
/// nearest that exists is a folder, or the rest holds a `..`.
pub fn address(path: &Path) -> Option<(PathBuf, PathBuf)> {
    // Rebuilt from its steps, so a trailing `/` cannot make the file read as missing.
    let path: PathBuf = path.components().collect();
    let mut file = path.as_path();
    loop {
        match std::fs::metadata(file) {
            Ok(m) if m.is_file() => break,
            Ok(_) => return None,
            Err(_) => file = file.parent()?,
        }
    }
    let mut inner = PathBuf::new();
    for c in path.strip_prefix(file).ok()?.components() {
        match c {
            Component::Normal(n) => inner.push(n),
            Component::CurDir => {}
            Component::RootDir | Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    Some((file.to_path_buf(), inner))
}

/// Whether `inner` is a folder of the archive `entries` list: its top (empty), a folder entry, or
/// a folder the paths below it imply.
pub fn holds_folder(entries: &[Entry], inner: &Path) -> bool {
    inner.as_os_str().is_empty()
        || entries.iter().any(|e| match e.path.strip_prefix(inner) {
            Ok(rest) => e.kind == Kind::Folder || !rest.as_os_str().is_empty(),
            Err(_) => false,
        })
}

/// What the folder `inner` of the archive holds directly, by name. An entry listed twice keeps
/// its first listing, and a folder another entry implies is a [`Kind::Folder`] of size 0.
pub fn children(entries: &[Entry], inner: &Path) -> Vec<Child> {
    let mut kids: BTreeMap<OsString, Child> = BTreeMap::new();
    for e in entries {
        let Ok(rest) = e.path.strip_prefix(inner) else {
            continue;
        };
        let mut steps = rest.components();
        let Some(Component::Normal(name)) = steps.next() else {
            continue;
        };
        let below = steps.next().is_some();
        let child = match below {
            true => Child {
                name: name.to_owned(),
                kind: Kind::Folder,
                size: 0,
                modified: None,
            },
            false => Child {
                name: name.to_owned(),
                kind: e.kind,
                size: e.size,
                modified: e.modified,
            },
        };
        match kids.get_mut(name) {
            None => {
                kids.insert(name.to_owned(), child);
            }
            // A folder's own entry gives it its date when another entry named it first.
            Some(k) if !below && k.kind == Kind::Folder && e.kind == Kind::Folder => {
                k.modified = e.modified;
            }
            Some(_) => {}
        }
    }
    kids.into_values().collect()
}

/// A fresh folder in `store` that only this user can enter, to copy a file to. Copies an earlier
/// open left there over a day ago are removed first. [`seal`] it before a program gets the copy.
pub fn scratch(store: &Store) -> std::io::Result<PathBuf> {
    scratch_in(&store.base()?, SCRATCH_KEEP_SECS, store)
}

/// Closes the finished scratch folder `dir` to saves when it is in memory ([`Store::Memory`]).
pub fn seal(dir: &Path) {
    if store::in_memory(dir) {
        wrote::seal(dir);
    }
}

/// Removes the scratch folder `dir`, whose copy no program was told of.
pub fn discard(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_file(wrote::record_of(dir));
}

/// Removes what came out of archives on encrypted drives that are gone by now, and says whether
/// some of that is left: an open or changed copy, or one still held ([`Scratch`]).
fn sweep_locked() -> bool {
    let Some(base) = store::memory_base().filter(|b| b.is_dir()) else {
        return false;
    };
    if let Err(e) = sweep_scratch(&base, SCRATCH_KEEP_SECS) {
        log::debug!("archive: cannot sweep {}: {e}", base.display());
    }
    store::left_behind(&base)
}

/// Runs [`sweep_locked`] and `then` at each change of the mount table, on a thread that lives as
/// long as the program. Any unmount shows there, also one UDisks2 knows nothing of.
pub fn sweep_at_unmounts(then: impl Fn() + Send + 'static) {
    let sweep = move || {
        let left = sweep_locked();
        then();
        left
    };
    let swept = std::thread::Builder::new()
        .name("archive-sweep".into())
        .spawn(|| {
            if let Err(e) = store::at_each_unmount(sweep) {
                log::warn!("archive: copies off a locked drive stay until the next one: {e}");
            }
        });
    if let Err(e) = swept {
        log::warn!("archive: no sweep of copies off locked drives: {e}");
    }
}

/// Whether `path` is a copy [`copy_out`] made in a [`scratch`] folder, which Recent files skips.
/// The path is made absolute with `..` dropped by name first.
pub fn is_copy(path: &Path) -> bool {
    let Ok(joined) = std::path::absolute(path) else {
        return false;
    };
    let mut clean = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                clean.pop();
            }
            c => clean.push(c),
        }
    }
    store::bases().any(|base| clean.starts_with(base))
}

fn scratch_in(base: &Path, keep_secs: u64, store: &Store) -> std::io::Result<PathBuf> {
    sweep_scratch(base, keep_secs)?;
    make_scratch(base, "XXXXXX", store)
}

/// A fresh scratch folder in `base`, which is `store`'s, marked unfinished ([`wrote::begin`]).
fn make_scratch(base: &Path, template: &str, store: &Store) -> std::io::Result<PathBuf> {
    let dir = make_temp(base, template)?;
    if let Err(e) = store.note(&dir) {
        let _ = std::fs::remove_dir(&dir);
        return Err(e);
    }
    wrote::begin(&dir);
    Ok(dir)
}

/// A fresh folder named after `template` (ending in `XXXXXX`) in the private folder `base`.
fn make_temp(base: &Path, template: &str) -> std::io::Result<PathBuf> {
    let mut template = base.join(template).into_os_string().into_vec();
    template.push(0);
    // SAFETY: `template` is a writable NUL-terminated buffer that mkdtemp fills in place.
    let made = unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) };
    if made.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    template.pop();
    Ok(PathBuf::from(OsString::from_vec(template)))
}

/// Makes the private scratch folder `base`.
fn make_base(base: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(base)
}

/// Makes the private scratch folder `base` and sweeps the folders in it nothing holds. An
/// unfinished one goes whole; another loses what [`wrote::settle`] takes.
fn sweep_scratch(base: &Path, keep_secs: u64) -> std::io::Result<()> {
    sweep_at(base, keep_secs, std::time::SystemTime::now())
}

fn sweep_at(base: &Path, keep_secs: u64, now: std::time::SystemTime) -> std::io::Result<()> {
    make_base(base)?;
    let until = std::time::Instant::now() + wrote::CLOSING;
    let mounts = store::mounts();
    for e in std::fs::read_dir(base)?.flatten() {
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let (name, path) = (e.file_name(), e.path());
        let gone = name.as_bytes().ends_with(GONE_SUFFIX.as_bytes());
        let meta = e.metadata().ok();
        let age = (meta.as_ref().and_then(|m| m.modified().ok()))
            .and_then(|t| now.duration_since(t).ok())
            .map_or(0, |age| age.as_secs());
        // A held folder is locked from a moment after it is made until its last holder ends,
        // unless it was handed over ([`Scratch::hand_over`]).
        let held = name.as_bytes().starts_with(HELD_PREFIX.as_bytes())
            && !meta.as_ref().is_some_and(handed_over);
        // A folder of that name with neither mark is one the person put back: its day counts.
        let ours = || wrote::unfinished(&path) || wrote::recorded(&path);
        let locked = || (mounts.as_deref()).is_some_and(|info| store::drive_went(&path, info));
        let sweep =
            age > keep_secs || ((gone || (held && age > ORPHAN_SECS)) && ours()) || locked();
        if !sweep {
            continue;
        }
        // The lock stays until the folder is gone, so no hold is taken on it meanwhile.
        if let Some(d) = open_dir(&path).and_then(|d| Locked::try_new(d, libc::LOCK_EX).ok()) {
            if wrote::unfinished(&path) {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let before = now - std::time::Duration::from_secs(keep_secs);
                wrote::settle(&path, before, until);
            }
            drop(d);
        }
    }
    wrote::drop_stray(base);
    Ok(())
}

/// Names of the folders a [`Scratch`] makes; other scratch folders hold copies opened in programs.
const HELD_PREFIX: &str = "copy-";

/// How old a [`Scratch`] folder nothing holds must be before a sweep takes it: one made this
/// moment is not locked yet.
const ORPHAN_SECS: u64 = 60;

/// The mode of a scratch folder handed over ([`Scratch::hand_over`]): its sticky bit says so.
const HANDED_OVER: u32 = 0o1700;

/// [`HANDED_OVER`] for the scratch folder `dir`, which stays closed to saves in memory.
fn handed_mode(dir: &Path) -> std::fs::Permissions {
    let shut = if store::in_memory(dir) { 0o222 } else { 0 };
    std::os::unix::fs::PermissionsExt::from_mode(HANDED_OVER & !shut)
}

/// Whether a scratch folder's metadata `m` marks it handed over.
fn handed_over(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o1000 != 0
}

/// What an unfinished [`Scratch`]'s folder is renamed to end with while it is removed.
const GONE_SUFFIX: &str = ".gone";

/// A private folder under the scratch folder that copies out of an archive go into, held by each
/// consumer of the copies: the job writing them, the clipboard or drag offering them, each put
/// reading them, in this process or another ([`Scratch::hold`]). When the last holder anywhere
/// lets go, the copies nobody changed and no program has open are erased; any other file keeps the
/// folder, handed over. The sweep only catches folders whose holders all died.
#[derive(Clone)]
pub struct Scratch(Arc<Held>);

/// One process's hold: a shared `flock` on its open folder. The last holder to let go takes the
/// exclusive lock and empties the folder on a thread ([`wrote::settle`]), or removes it whole when
/// it is unfinished, renamed to end in [`GONE_SUFFIX`] first.
struct Held {
    path: PathBuf,
    dir: Option<Locked>,
    /// The folder itself for one [`Scratch::beside`] made, which has no lock and goes whole.
    stage: Mutex<Option<crate::ops::Part>>,
}

/// How many threads are emptying a folder nothing holds any more ([`erasing`]).
static ERASING: (Mutex<usize>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());

/// Runs `erase` on a thread that [`wait_erased`] waits for.
fn erasing(erase: impl FnOnce() + Send + 'static) {
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            *ERASING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
            ERASING.1.notify_all();
        }
    }
    *ERASING.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    let done = Done;
    std::thread::spawn(move || {
        let _done = done;
        erase();
    });
}

/// Waits up to `most` for the copies let go of to be erased, before the program ends.
pub fn wait_erased(most: std::time::Duration) {
    let going = ERASING.0.lock().unwrap_or_else(|e| e.into_inner());
    let _ = ERASING.1.wait_timeout_while(going, most, |n| *n > 0);
}

impl Scratch {
    /// A fresh, empty, held folder in `store`. Folders left there by crashes are swept on a thread.
    pub fn new(store: &Store) -> std::io::Result<Scratch> {
        let base = store.base()?;
        let swept = base.clone();
        std::thread::spawn(move || sweep_scratch(&swept, SCRATCH_KEEP_SECS));
        Self::new_in(&base, store)
    }

    /// [`Scratch::new`] without its sweep, so a test's own sweep is the only one in `base`.
    fn new_in(base: &Path, store: &Store) -> std::io::Result<Scratch> {
        make_base(base)?;
        let path = make_scratch(base, &format!("{HELD_PREFIX}XXXXXX"), store)?;
        let dir = open_dir(&path).ok_or_else(std::io::Error::last_os_error)?;
        let dir = Locked::try_new(dir, libc::LOCK_SH)?;
        Ok(Scratch(Arc::new(Held {
            path,
            dir: Some(dir),
            stage: Mutex::new(None),
        })))
    }

    /// A held folder in `dest` for copies a put takes on into it, gone whole with its last holder,
    /// or after a crash with the next put there. Asks `dest`'s mount, which may not answer.
    pub fn beside(dest: &Path) -> std::io::Result<Scratch> {
        let stage = crate::ops::make_stage(dest)?;
        Ok(Scratch(Arc::new(Held {
            path: stage.to_path_buf(),
            dir: None,
            stage: Mutex::new(Some(stage)),
        })))
    }

    /// Holds the [`Scratch`] folder `path` lies in, for as long as the value lives. None when
    /// `path` is in none, or it is gone or going.
    pub fn hold(path: &Path) -> Option<Scratch> {
        store::bases().find_map(|base| Self::hold_in(&base, path))
    }

    fn hold_in(base: &Path, path: &Path) -> Option<Scratch> {
        let Some(Component::Normal(name)) = path.strip_prefix(base).ok()?.components().next()
        else {
            return None;
        };
        let held = name.as_bytes();
        if !held.starts_with(HELD_PREFIX.as_bytes()) || held.ends_with(GONE_SUFFIX.as_bytes()) {
            return None;
        }
        let path = base.join(name);
        let dir = Locked::try_new(open_dir(&path)?, libc::LOCK_SH).ok()?;
        Some(Scratch(Arc::new(Held {
            path,
            dir: Some(dir),
            stage: Mutex::new(None),
        })))
    }

    /// Lets go of the folder for a program that may read it at any later time: it goes with the
    /// sweep [`SCRATCH_KEEP_SECS`] after the hand-over, or once its encrypted drive goes.
    pub fn hand_over(self) {
        let mode = handed_mode(self.path());
        // The sweep ages a folder by its mtime, which the chmod leaves alone.
        let touched =
            (self.0.dir.as_ref()).map_or(Ok(()), |d| d.set_modified(std::time::SystemTime::now()));
        if let Err(e) = touched.and_then(|()| std::fs::set_permissions(self.path(), mode)) {
            log::debug!("archive: cannot hand over {}: {e}", self.path().display());
        }
    }

    pub fn path(&self) -> &Path {
        &self.0.path
    }

    /// Whether the copies came off an encrypted drive that is locked or taken out by now.
    pub fn drive_went(&self) -> bool {
        store::drive_is_gone(self.path())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let stage = self.stage.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(stage) = stage.take() {
            return erasing(move || stage.give_up());
        }
        let Some(dir) = self.dir.take() else {
            return;
        };
        if !dir.try_exclusive() {
            return;
        }
        if dir.metadata().is_ok_and(|m| handed_over(&m)) && !store::drive_is_gone(&self.path) {
            return;
        }
        if !wrote::unfinished(&self.path) {
            let path = std::mem::take(&mut self.path);
            erasing(move || {
                let keep = std::time::Duration::from_secs(SCRATCH_KEEP_SECS);
                let until = std::time::Instant::now() + wrote::CLOSING;
                wrote::settle(&path, std::time::SystemTime::now() - keep, until);
                drop(dir);
            });
            return;
        }
        let mut gone = self.path.clone().into_os_string();
        gone.push(GONE_SUFFIX);
        let gone = PathBuf::from(gone);
        if let Err(e) = std::fs::rename(&self.path, &gone) {
            log::debug!("archive: cannot remove {}: {e}", self.path.display());
            return;
        }
        // The lock stays until the folder is gone, so no sweep removes it twice.
        erasing(move || {
            let _ = std::fs::remove_dir_all(&gone);
            drop(dir);
        });
    }
}

impl PartialEq for Scratch {
    fn eq(&self, other: &Scratch) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Scratch {}

impl std::fmt::Debug for Scratch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Scratch").field(&self.0.path).finish()
    }
}

/// The folder `path` opened to lock, never through a link.
fn open_dir(path: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .ok()
}

/// The box after a copy out of `archive` that left `links` of them out ([`Listings::links_below`]):
/// its title and text; None for no links.
pub fn links_left(archive: &Path, links: usize) -> Option<(String, String)> {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let text = || tr!("archive-links-left", links = links, name = name.as_ref());
    (links > 0).then(|| (tr!("left-out-copy-title"), text()))
}

/// [`copy_tree_out`] into the empty folder of `scratch` on a job, which holds it while it runs,
/// the copies going on to `dest`: each copy as an [`ArchiveEvent::Landed`], or one
/// [`ArchiveEvent::Failed`] saying why. A drag's copy (`drag_most`) is refused past that many
/// bytes. A cancelled job lands nothing. `key` opens an encrypted zip.
pub fn copy_job(
    (archive, key): (PathBuf, Option<Key>),
    entries: Arc<Vec<Entry>>,
    picked: Vec<PathBuf>,
    (scratch, dest): (Scratch, Option<PathBuf>),
    drag_most: Option<u64>,
    wake: impl Fn() + Send + 'static,
) -> ArchiveJob {
    let meter = Arc::new(Meter::default());
    ArchiveJob::on_thread("reprisefs-copy-out", meter, wake, move |m, send| {
        let into = scratch.path();
        let to = (into, dest.as_deref());
        let from = (archive.as_path(), key.as_ref());
        let copied = copy_tree_within(from, &entries, &picked, to, drag_most, m);
        drop(key);
        // A folder that could not be told finished would be erased whole, edits and all.
        let copied = match copied {
            Ok(copies) if !m.cancelled() => (wrote::finish(into))
                .map(|()| seal(into))
                .map(|()| copies)
                .map_err(io),
            other => other,
        };
        // Let go before the end is told, so the host's holds decide when the folder goes.
        drop(scratch);
        match copied {
            Ok(_) if m.cancelled() => {}
            Ok(copies) => {
                for (index, into) in copies.into_iter().enumerate() {
                    if !send(ArchiveEvent::Landed {
                        index,
                        into,
                        undo: extract::ForUndo::Nothing,
                    }) {
                        return;
                    }
                }
            }
            Err(_) if m.cancelled() => {}
            Err(text) => {
                send(ArchiveEvent::Failed {
                    index: 0,
                    text,
                    why: None,
                });
            }
        }
        send(ArchiveEvent::Finished);
    })
}

/// Copies the file `entry` of `archive` read-only into the empty [`scratch`] or [`Scratch`] folder
/// `into`, finished with it. Refused past [`make_room`], or when its size is not the listed one.
pub fn copy_out(
    archive: (&Path, Option<&Key>),
    entry: &Entry,
    into: &Path,
) -> Result<PathBuf, String> {
    let copy = copy_out_within(archive, entry, into, make_room(into, entry.size, archive.0))?;
    wrote::finish(into).map_err(io)?;
    Ok(copy)
}

/// The first `cap` bytes of the file `entry` of `archive`, for a preview: bsdtar is stopped once
/// they are in, and the read given up at `end`. `key` opens an encrypted zip.
pub fn read_head(
    (archive, key): (&Path, Option<&Key>),
    entry: &Path,
    cap: u64,
    end: std::time::Instant,
) -> Result<Vec<u8>, String> {
    let cap = usize::try_from(cap).unwrap_or(usize::MAX);
    let budget = cpu_secs(archive_bytes(archive).saturating_add(cap as u64));
    let keys = key.map_or(&[][..], std::slice::from_ref);
    let mut child = spawn(&open_argv(archive, entry), budget, keys).map_err(|f| f.why())?;
    let no_pipe = || extract::no_pipe().why();
    let out = child.stdout.take().ok_or_else(no_pipe)?;
    let mut err = child.stderr.take().ok_or_else(no_pipe)?;
    let drain = std::thread::spawn(move || extract::tail(&mut err, STDERR_TAIL));
    let (m, mut head) = (Meter::default(), Vec::new());
    let read = extract::chunks(
        &mut child,
        out,
        &m,
        |chunk| {
            let room = cap.saturating_sub(head.len());
            head.extend_from_slice(&chunk[..chunk.len().min(room)]);
            head.len() < cap
        },
        || {
            if std::time::Instant::now() >= end {
                m.cancel();
            }
        },
    );
    if !matches!(read, Ok(true)) {
        let _ = child.kill();
    }
    let status = child.wait();
    let stderr = drain.join().unwrap_or_default();
    match read {
        Err(e) => Err(io(e)),
        Ok(_) if head.len() >= cap => Ok(head),
        Ok(false) => Err(tr!("archive-too-long")),
        Ok(true) => match status {
            Ok(s) if s.success() => Ok(head),
            _ if locked(&stderr) => Err(refusal(key)),
            _ => Err(extract::said(&stderr, &tr!("archive-unread"))),
        },
    }
}

fn copy_out_within(
    archive: (&Path, Option<&Key>),
    entry: &Entry,
    into: &Path,
    room: u64,
) -> Result<PathBuf, String> {
    let name = entry
        .path
        .file_name()
        .ok_or_else(|| tr!("archive-unread"))?;
    if entry.size > room {
        return Err(store::no_room(into, entry.size, room));
    }
    let to = into.join(name);
    write_entries(
        archive,
        into,
        &[(entry, to.clone())],
        |_| 0o400,
        &Meter::default(),
        |_| {},
    )?;
    Ok(to)
}

/// What a copy out did to the file at an index of its list.
enum Put {
    Wrote(usize, u64),
    /// It is whole and has its date.
    Landed(usize),
}

/// Writes `files`, in archive order, to their new paths in the scratch folder `into`, telling
/// `landed` as they grow. None is left when their sizes are not the listed ones or `m` stops it.
fn write_entries(
    (archive, key): (&Path, Option<&Key>),
    into: &Path,
    files: &[(&Entry, PathBuf)],
    mode: fn(&Entry) -> u32,
    m: &Meter,
    mut landed: impl FnMut(Put),
) -> Result<(), String> {
    let mut to = Landing {
        memory: store::in_memory(into).then_some(into),
        files,
        mode,
        made: 0,
        file: None,
        left: 0,
    };
    let failed = |made: usize, why: String| {
        for (_, path) in &files[..made] {
            let _ = std::fs::remove_file(path);
        }
        why
    };
    // The first file is made before bsdtar runs, so a paused copy shows it begun.
    to.step(&mut landed).map_err(|why| failed(to.made, why))?;
    let made = to.made;
    let tool = |f: Failure| failed(made, f.why());
    let bytes = (files.iter()).fold(0u64, |n, (e, _)| n.saturating_add(e.size));
    let budget = cpu_secs(archive_bytes(archive).saturating_add(bytes));
    let argv = members_argv(archive, files.iter().map(|(e, _)| e.path.as_path()));
    let keys = key.map_or(&[][..], std::slice::from_ref);
    let mut child = spawn(&argv, budget, keys).map_err(tool)?;
    let out = child
        .stdout
        .take()
        .ok_or_else(|| tool(extract::no_pipe()))?;
    let mut err = child
        .stderr
        .take()
        .ok_or_else(|| tool(extract::no_pipe()))?;
    let drain = std::thread::spawn(move || extract::tail(&mut err, STDERR_TAIL));
    let mut wrong = None;
    let read = extract::chunks(
        &mut child,
        out,
        m,
        |chunk| {
            let wrote = to.write(chunk, &mut landed);
            wrote.map_err(|e| wrong = Some(e)).is_ok()
        },
        || {},
    );
    let copied = match (read, wrong) {
        (_, Some(why)) => Err(why),
        (Err(e), None) => Err(io(e)),
        (Ok(false), None) => Err(Failure::Cancelled.why()),
        (Ok(true), None) => Ok(()),
    };
    if copied.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let stderr = drain.join().unwrap_or_default();
    let made = to.made;
    // A child killed here for writing too much died of SIGKILL too, not of its CPU limit.
    if let Ok(s) = &status
        && copied.is_ok()
        && ran_out(s)
    {
        return Err(failed(made, tr!("archive-too-long")));
    }
    let wrong = key.is_some() && garbled(&stderr);
    if status.as_ref().is_ok_and(|s| !s.success()) && (locked(&stderr) || wrong) {
        return Err(failed(made, refusal(key)));
    }
    copied.map_err(|why| failed(made, why))?;
    let finished = to.finish(&mut landed);
    let made = to.made;
    finished.map_err(|why| failed(made, why))?;
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err(failed(made, extract::said(&stderr, &tr!("archive-unread")))),
        Err(e) => Err(failed(made, io(e))),
    }
}

/// The files [`write_entries`] fills from one stream, each taking its listed size in turn.
struct Landing<'a> {
    /// The scratch folder when it is in memory, which others fill at the same time.
    memory: Option<&'a Path>,
    files: &'a [(&'a Entry, PathBuf)],
    mode: fn(&Entry) -> u32,
    /// How many of `files` were made.
    made: usize,
    /// The last one made, while bytes are still `left` for it.
    file: Option<std::fs::File>,
    left: u64,
}

impl Landing<'_> {
    /// Gives the file made last its date once it is full, and makes the next ones until one still
    /// takes bytes or none is left.
    fn step(&mut self, landed: &mut impl FnMut(Put)) -> Result<(), String> {
        use std::os::unix::fs::OpenOptionsExt;
        loop {
            if self.file.is_some() && self.left > 0 {
                return Ok(());
            }
            if let Some(file) = self.file.take() {
                set_listed_time(&file, self.files[self.made - 1].0);
                landed(Put::Landed(self.made - 1));
            }
            let Some((entry, to)) = self.files.get(self.made) else {
                return Ok(());
            };
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode((self.mode)(entry))
                .custom_flags(libc::O_NOFOLLOW)
                .open(to)
                .map_err(io)?;
            self.made += 1;
            self.file = Some(file);
            self.left = entry.size;
        }
    }

    fn write(&mut self, mut chunk: &[u8], landed: &mut impl FnMut(Put)) -> Result<(), String> {
        while !chunk.is_empty() {
            self.step(landed)?;
            let Some(file) = self.file.as_mut() else {
                return Err(tr!("archive-more-than-listed"));
            };
            let n = chunk
                .len()
                .min(usize::try_from(self.left).unwrap_or(usize::MAX));
            if let Some(into) = self.memory
                && let Some(most) = store::room(into)
                    .map(|(room, _)| room)
                    .filter(|&room| room < n as u64)
            {
                let bytes = self.files.iter().map(|(e, _)| e.size).sum();
                return Err(store::no_room(into, bytes, most));
            }
            file.write_all(&chunk[..n]).map_err(io)?;
            landed(Put::Wrote(self.made - 1, n as u64));
            self.left -= n as u64;
            chunk = &chunk[n..];
        }
        Ok(())
    }

    /// Makes and lands the empty files at the end; a file still short of its size fails.
    fn finish(&mut self, landed: &mut impl FnMut(Put)) -> Result<(), String> {
        self.step(landed)?;
        match self.file {
            Some(_) => Err(tr!("archive-other-size")),
            None => Ok(()),
        }
    }
}

/// A name [`copy_tree_out`] makes: a folder, with its own entry when the archive lists one, or a
/// file with its entry and that entry's index in the listing, and its own names in listing order
/// (indices into [`TreePlan::nodes`]).
struct Node<'a> {
    name: &'a OsStr,
    file: Option<(usize, &'a Entry)>,
    folder: Option<&'a Entry>,
    kids: Vec<usize>,
}

/// What [`copy_tree_out`] makes under its folder (node 0), as the compressed folder shows it:
/// each name keeps its first listing, a folder another entry implies included, and an entry
/// under a name first listed as a file is left out.
struct TreePlan<'a> {
    nodes: Vec<Node<'a>>,
    bytes: u64,
}

/// The [`TreePlan`] for the entries `picked` of the listing `entries`, each path under the
/// folder at most `room` bytes long, refused as soon as it passes `most` items; cancelling `m`
/// stops it.
fn tree_plan<'a>(
    entries: &'a [Entry],
    picked: &[PathBuf],
    room: usize,
    most: u64,
    m: &Meter,
) -> Result<TreePlan<'a>, String> {
    use std::collections::{HashMap, HashSet};
    let mut names: BTreeMap<&Path, HashSet<&OsStr>> = BTreeMap::new();
    for p in picked {
        let name = p.file_name().ok_or_else(|| tr!("archive-unread"))?;
        let parent = p.parent().unwrap_or(Path::new(""));
        names.entry(parent).or_default().insert(name);
    }
    let mut nodes = vec![Node {
        name: OsStr::new(""),
        file: None,
        folder: None,
        kids: Vec::new(),
    }];
    let mut named: HashMap<(usize, &OsStr), usize> = HashMap::new();
    let mut bytes = 0u64;
    for (i, e) in entries.iter().enumerate() {
        if i % 4096 == 0 && m.cancelled() {
            return Err(Failure::Cancelled.why());
        }
        let rest = names.iter().find_map(|(parent, names)| {
            let rest = e.path.strip_prefix(parent).ok()?;
            names.contains(rest.iter().next()?).then_some(rest)
        });
        let Some(rest) = rest else {
            continue;
        };
        if rest.as_os_str().len() > room {
            return Err(tr!("archive-path-too-long"));
        }
        let mut at = 0;
        let mut steps = rest.iter().peekable();
        while let Some(name) = steps.next() {
            let last = steps.peek().is_none();
            let own = (last && e.kind == Kind::Folder).then_some(e);
            at = match named.get(&(at, name)) {
                Some(&n) if last => {
                    if nodes[n].file.is_none() {
                        nodes[n].folder = nodes[n].folder.or(own);
                    }
                    break;
                }
                Some(&n) if nodes[n].file.is_some() => break,
                Some(&n) => n,
                None => {
                    if nodes.len() as u64 > most {
                        return Err(tr!("archive-too-many", most = most));
                    }
                    let file = (last && e.kind == Kind::File).then_some((i, e));
                    bytes = bytes.saturating_add(file.map_or(0, |(_, e)| e.size));
                    nodes.push(Node {
                        name,
                        file,
                        folder: own,
                        kids: Vec::new(),
                    });
                    let n = nodes.len() - 1;
                    nodes[at].kids.push(n);
                    named.insert((at, name), n);
                    n
                }
            };
        }
    }
    for p in picked {
        let name = p.file_name().unwrap_or_default();
        if !named.contains_key(&(0, name)) {
            return Err(tr!(
                "archive-not-held",
                name = name.to_string_lossy().into_owned()
            ));
        }
    }
    Ok(TreePlan { nodes, bytes })
}

/// The mode a copy out of an archive is made with, which the umask then narrows as it does an
/// extraction's: its entry's, and always the owner's to read, a folder also to fill and enter, so
/// the copy goes on to where it is put.
fn copied_mode(e: &Entry) -> u32 {
    let own = match e.kind {
        Kind::File => 0o400,
        Kind::Folder => 0o700,
    };
    e.mode & 0o777 | own
}

/// Gives the open copy `file` the date `e` was listed with, best effort.
fn set_listed_time(file: &std::fs::File, e: &Entry) {
    let Some(secs) = e.modified else {
        return;
    };
    let from_1970 = std::time::Duration::from_secs(secs.unsigned_abs());
    let Some(t) = (match secs < 0 {
        true => std::time::UNIX_EPOCH.checked_sub(from_1970),
        false => std::time::UNIX_EPOCH.checked_add(from_1970),
    }) else {
        return;
    };
    let _ = file.set_times(std::fs::FileTimes::new().set_modified(t));
}

/// Whether `a` and `b` are on one file system.
fn same_device(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// Copies the entries `picked` of `archive` (paths inside it, each a file or a folder with all
/// that `entries` lists below it) into the empty private folder `into` under their own names,
/// with their listed dates and modes ([`copied_mode`]), laid out as [`TreePlan`] says: the
/// folders first, then the files in archive order, up to [`BATCH_FILES`] per [`write_entries`]
/// and a name listed twice alone, then the folders' dates. Refused past
/// [`extract::FREE_SHARE_PERCENT`] of the free space, [`MAX_ENTRIES`] or a path longer than the
/// system takes. When the copies then go on to the folder `dest`, they must fit there too: twice
/// over when it shares `into`'s file system, unless a put moves them on ([`Scratch::beside`]). Cancelling `m` stops it, part way through a file
/// too. Returns each picked entry's copy.
pub fn copy_tree_out(
    archive: &Path,
    entries: &[Entry],
    picked: &[PathBuf],
    into: &Path,
    dest: Option<&Path>,
    m: &Meter,
) -> Result<Vec<PathBuf>, String> {
    copy_tree_within((archive, None), entries, picked, (into, dest), None, m)
}

/// [`copy_tree_out`], refused past `drag_most` bytes when it is a drag's.
fn copy_tree_within(
    archive: (&Path, Option<&Key>),
    entries: &[Entry],
    picked: &[PathBuf],
    (into, dest): (&Path, Option<&Path>),
    drag_most: Option<u64>,
    m: &Meter,
) -> Result<Vec<PathBuf>, String> {
    use crate::progress::{Phase, Totals};
    use std::os::unix::fs::DirBuilderExt;
    let room = (libc::PATH_MAX as usize).saturating_sub(into.as_os_str().len() + 2);
    let limits = store::limits(into);
    let TreePlan { nodes, bytes } = tree_plan(entries, picked, room, limits.entries, m)?;
    if let Some(most) = drag_most.filter(|&most| bytes > most) {
        return Err(tr!(
            "archive-drag-too-large",
            size = crate::props::short_size(bytes),
            most = crate::props::short_size_floor(most)
        ));
    }
    let items = (nodes.len() - 1) as u64;
    // A put moves what comes out in a folder of `dest` itself ([`Scratch::beside`]).
    let beside = dest.is_some() && into.parent() == dest;
    let twice = !beside && dest.is_some_and(|d| same_device(into, d));
    let fits_dest = || dest.is_none_or(|d| twice || bytes <= extract::Limits::of(d).bytes);
    let need = if twice {
        bytes.saturating_mul(2)
    } else {
        bytes
    };
    let most = make_room(into, need, archive.0);
    if need > most {
        return Err(store::no_room(into, bytes, most));
    }
    if !fits_dest() {
        return Err(tr!(
            "archive-no-room",
            size = crate::props::short_size(bytes)
        ));
    }
    m.add_totals(Totals { bytes, items });
    m.set_phase(Phase::Copying);
    let mut done = Totals::default();
    let mut files = Vec::new();
    let mut folders = Vec::new();
    let mut path = into.to_path_buf();
    // Each folder being filled, with the next of its names to make.
    let mut open = vec![(0, 0)];
    while let Some(top) = open.last_mut() {
        let (n, next) = *top;
        top.1 += 1;
        let Some(&kid) = nodes[n].kids.get(next) else {
            open.pop();
            path.pop();
            continue;
        };
        path.push(nodes[kid].name);
        if let Some((i, e)) = nodes[kid].file {
            files.push((i, (e, path.clone())));
            path.pop();
            continue;
        }
        if m.cancelled() {
            return Err(Failure::Cancelled.why());
        }
        let own = nodes[kid].folder;
        let mode = own.map_or(0o755, copied_mode);
        (std::fs::DirBuilder::new().mode(mode).create(&path)).map_err(io)?;
        folders.extend(own.map(|e| (path.clone(), e)));
        m.set_current(path.strip_prefix(into).unwrap_or(&path).as_os_str());
        done.items += 1;
        m.settle(done);
        open.push((kid, 0));
    }
    // bsdtar writes the files it finds in archive order, the listing's.
    files.sort_unstable_by_key(|&(i, _)| i);
    let files: Vec<(&Entry, PathBuf)> = files.into_iter().map(|(_, f)| f).collect();
    // With several names bsdtar goes on to the end of its last match, writing a later copy of a
    // name it already matched too: a name listed twice gets a run of its own, which stops at its
    // first copy.
    let mut listed: std::collections::HashMap<&Path, bool> = Default::default();
    for e in entries {
        (listed.entry(&e.path))
            .and_modify(|twice| *twice = true)
            .or_insert(false);
    }
    let twice = |e: &Entry| listed.get(e.path.as_path()).copied().unwrap_or(false);
    let most_names = batch_name_bytes();
    let mut rest = files.as_slice();
    while !rest.is_empty() {
        if m.cancelled() {
            return Err(Failure::Cancelled.why());
        }
        let mut names = 0;
        let take = (rest.iter().take(BATCH_FILES))
            .take_while(|(e, _)| {
                names += 2 * e.path.as_os_str().len() + 3 + 8;
                names <= most_names && !twice(e)
            })
            .count()
            .max(1);
        let (batch, after) = rest.split_at(take);
        write_entries(archive, into, batch, copied_mode, m, |put| {
            let k = match put {
                Put::Wrote(k, n) => {
                    done.bytes = done.bytes.saturating_add(n);
                    k
                }
                Put::Landed(k) => {
                    done.items += 1;
                    k
                }
            };
            let path = &batch[k].1;
            m.set_current(path.strip_prefix(into).unwrap_or(path).as_os_str());
            m.settle(done);
        })?;
        rest = after;
    }
    if m.cancelled() {
        return Err(Failure::Cancelled.why());
    }
    // Each file landing moved its folder's date; a folder comes after the folders inside it.
    for (path, e) in folders.iter().rev() {
        if let Ok(dir) = std::fs::File::open(path) {
            set_listed_time(&dir, e);
        }
    }
    Ok((picked.iter())
        .filter_map(|p| Some(into.join(p.file_name()?)))
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    thread_local! {
        /// The argv of every bsdtar or bsdcat this thread started ([`spawn`]).
        pub(super) static RUNS: std::cell::RefCell<Vec<Vec<OsString>>> = Default::default();
    }

    /// The runs this thread started since the last call.
    fn runs() -> Vec<Vec<OsString>> {
        RUNS.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    fn mtree_pass(argv: &[OsString]) -> bool {
        argv.iter().any(|a| a == "--format=mtree")
    }

    fn bsdtar(dir: &Path, args: &[&str]) {
        let st = Command::new("bsdtar")
            .current_dir(dir)
            .args(args)
            .status()
            .expect("bsdtar runs");
        assert!(st.success(), "bsdtar {args:?}");
    }

    fn entry(path: &str, kind: Kind, size: u64) -> Entry {
        Entry {
            path: path.into(),
            kind,
            size,
            modified: None,
            mode: 0o644,
            crc: None,
        }
    }

    fn listed(archive: &Path) -> Vec<Entry> {
        list(archive, &Meter::default()).expect("listed")
    }

    #[test]
    fn the_argv_opens_one_name_with_every_byte_escaped_and_its_end_anchored() {
        assert_eq!(
            open_argv(Path::new("/d/-x.zip"), Path::new("d/a$")),
            ["bsdtar", "-xqO", "-f", "/d/-x.zip", "./\\d/\\a\\$$"]
        );
    }

    #[test]
    fn listed_lines_read_names_back_and_skip_links_and_paths_that_leave() {
        let now = 1_800_000_000;
        let line = |l: &str| listed_entry(l.as_bytes(), now);
        let e = line("-rw-r--r--  0 1000   1000        2 Jan  2  2020 ./n\\nl \\303\\251\\\\x")
            .expect("a file");
        assert_eq!(e.path, Path::new("n\nl é\\x"));
        assert_eq!((e.kind, e.size), (Kind::File, 2));
        assert_eq!(
            line("drwxr-xr-x  0 1000   1000        0 Jan  2  2020 ./x -> y/").map(|e| e.path),
            Some("x -> y".into())
        );
        for skipped in [
            "lrwxrwxrwx  0 1000   1000        0 Jan  2  2020 l -> /etc/passwd",
            "hrw-r--r--  0 1000   1000        0 Jan  2  2020 h link to f",
            "crw-r--r--  0 0      0         1,3 Jan  2  2020 null",
            "drwxr-xr-x  0 1000   1000        0 Jan  2  2020 ./",
            "-rw-r--r--  0 1000   1000        1 Jan  2  2020 a/../../up",
            "-rw-r--r--  0 1000   1000        1 Jan  2  2020 ../evil",
            "-rw-r--r--  0 1000   1000        1 Jan  2  2020 /etc/abs",
        ] {
            assert_eq!(line(skipped), None, "{skipped}");
        }
    }

    #[test]
    fn a_left_out_name_with_a_dotdot_step_or_from_the_root_leaves_the_folder() {
        let leaving = |l: &str| left_out_name(l.as_bytes()).is_some_and(|n| leaves(&n));
        for (line, want) in [
            ("lrwxrwxrwx  0 1000 1000 0 Jan  2  2020 x/.. -> t", true),
            ("lrwxrwxrwx  0 1000 1000 0 Jan  2  2020 /l -> t", true),
            (
                "hrw-r--r--  0 1000 1000 0 Jan  2  2020 a/../h link to f",
                true,
            ),
            ("lrwxrwxrwx  0 1000 1000 0 Jan  2  2020 l -> ../t", false),
            ("drwxr-xr-x  0 1000 1000 0 Jan  2  2020 ./", false),
        ] {
            assert_eq!(leaving(line), want, "{line}");
        }
    }

    #[test]
    fn a_left_out_lines_path_is_its_name_without_the_link_target() {
        let path = |l: &str| left_out_name(l.as_bytes()).and_then(|n| clean(&n));
        for (line, want) in [
            (
                "lrwxrwxrwx  0 1000 1000 0 Jan  2  2020 a/l -> /etc",
                Some("a/l"),
            ),
            (
                "lrwxrwxrwx  0 1000 1000 0 Jan  2  2020 x -> y -> z",
                Some("x -> y"),
            ),
            (
                "hrw-r--r--  0 1000 1000 0 Jan  2  2020 ./h link to f",
                Some("h"),
            ),
            (
                "crw-r--r--  0 0    0  1,3 Jan  2  2020 dev/null",
                Some("dev/null"),
            ),
            ("lrwxrwxrwx  0 1000 1000 0 Jan  2  2020 ../up -> x", None),
        ] {
            assert_eq!(path(line), want.map(PathBuf::from), "{line}");
        }
    }

    #[test]
    fn a_listed_mode_reads_the_permission_bits() {
        let mode = |l: &str| listed_mode(l.as_bytes());
        assert_eq!(mode("-rwxr-xr-x  0 1000 1000 2 Jan  2  2020 run.sh"), 0o755);
        assert_eq!(mode("-rw-r-----  0 1000 1000 2 Jan  2  2020 a"), 0o640);
        assert_eq!(mode("-rwsr-xr-T  0 1000 1000 2 Jan  2  2020 a"), 0o754);
        assert_eq!(mode("drwx------  0 1000 1000 0 Jan  2  2020 d/"), 0o700);
    }

    #[test]
    fn a_listed_clock_time_takes_the_year_nearest_now() {
        let now = 1_800_000_000;
        let year = |t: i64| crate::locale::localtime(t).tm_year + 1900;
        let this = year(now);
        let t = listed_time("Mar", "5", "2020", now).expect("a time");
        let tm = crate::locale::localtime(t);
        assert_eq!((tm.tm_year + 1900, tm.tm_mon, tm.tm_mday), (2020, 2, 5));
        let tm = crate::locale::localtime(now);
        let month = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ][tm.tm_mon as usize];
        let t = listed_time(month, &tm.tm_mday.to_string(), "00:00", now).expect("a time");
        assert_eq!(year(t), this);
        assert!((now - t).abs() < 2 * 86_400);
        assert_eq!(listed_time("Foo", "5", "2020", now), None);
    }

    #[test]
    fn children_list_one_level_and_imply_folders() {
        let entries = [
            entry("a.txt", Kind::File, 3),
            entry("deep/sub/f", Kind::File, 1),
            entry("dir", Kind::Folder, 0),
            entry("dir/x", Kind::File, 5),
            entry("a.txt", Kind::File, 9),
        ];
        let names = |inner: &str| -> Vec<(String, Kind, u64)> {
            children(&entries, Path::new(inner))
                .into_iter()
                .map(|c| (c.name.to_string_lossy().into_owned(), c.kind, c.size))
                .collect()
        };
        assert_eq!(
            names(""),
            [
                ("a.txt".into(), Kind::File, 3),
                ("deep".into(), Kind::Folder, 0),
                ("dir".into(), Kind::Folder, 0),
            ]
        );
        assert_eq!(names("deep"), [("sub".into(), Kind::Folder, 0)]);
        assert_eq!(names("dir"), [("x".into(), Kind::File, 5)]);
        assert!(names("dir/x").is_empty());
    }

    #[test]
    fn every_name_lists_as_stored_and_opens_its_own_bytes() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir_all(work.join("dir")).unwrap();
        let names = [
            "a",
            "a$",
            "dir/a*b.txt",
            "dir/a?b.txt",
            "-C",
            "é.txt",
            "n\nl",
            "t\tb",
            "b\\x",
            "q[1]",
            "x -> y",
        ];
        for n in names {
            std::fs::write(work.join(n), format!("<{n}>")).unwrap();
        }
        for (name, format) in [("t.zip", "zip"), ("t.tar.gz", "ustar")] {
            let st = Command::new("bsdtar")
                .current_dir(&work)
                .args(["--format", format, "-a", "-cf"])
                .arg(t.path().join(name))
                .args(["."])
                .status()
                .unwrap();
            assert!(st.success());
            let archive = t.path().join(name);
            let entries = listed(&archive);
            for n in names {
                let e = (entries.iter())
                    .find(|e| e.path == Path::new(n))
                    .unwrap_or_else(|| panic!("{name} lists {n:?}: {entries:?}"));
                let into = tempfile::tempdir().unwrap();
                let got = copy_out((&archive, None), e, into.path()).expect("copied");
                assert_eq!(
                    std::fs::read_to_string(&got).unwrap(),
                    format!("<{n}>"),
                    "{name}"
                );
                let mode = std::fs::metadata(&got).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o400, "the copy opens read-only");
            }
        }
    }

    #[test]
    fn a_zip_lists_from_its_headers_without_reading_member_data() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("big"), vec![0u8; 4 << 20]).unwrap();
        bsdtar(t.path(), &["-a", "-cf", "t.zip", "big"]);
        let zip = t.path().join("t.zip");
        let mut bytes = std::fs::read(&zip).unwrap();
        let field = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
        let data = 30 + field(26) + field(28);
        for b in &mut bytes[data + 8..data + 64] {
            *b = 0xff;
        }
        std::fs::write(&zip, &bytes).unwrap();
        let entries = listed(&zip);
        assert_eq!(
            entries,
            [entry("big", Kind::File, 4 << 20)].map(|e| Entry {
                modified: entries[0].modified,
                mode: entries[0].mode,
                crc: entries[0].crc,
                ..e
            })
        );
        let into = tempfile::tempdir().unwrap();
        assert!(
            copy_out((&zip, None), &entries[0], into.path()).is_err(),
            "the data is damaged: only reading it fails"
        );
    }

    #[test]
    fn a_read_head_gives_an_entrys_first_bytes_up_to_its_cap() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("d")).unwrap();
        std::fs::write(t.path().join("d/notes.txt"), "0123456789").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "d"]);
        let tar = t.path().join("t.tar");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let read = |cap| read_head((&tar, None), Path::new("d/notes.txt"), cap, end);
        assert_eq!(
            read(64).as_deref(),
            Ok(&b"0123456789"[..]),
            "the whole file"
        );
        assert_eq!(read(4).as_deref(), Ok(&b"0123"[..]), "cut at the cap");
        let missing = read_head((&tar, None), Path::new("d/other"), 64, end);
        assert!(
            missing.is_err(),
            "an entry not held is an error: {missing:?}"
        );
    }

    #[test]
    fn a_copy_out_larger_than_listed_or_than_the_room_is_refused_and_removed() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("big"), "0123456789").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "big"]);
        let tar = t.path().join("t.tar");
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let lying = entry("big", Kind::File, 4);
        assert!(copy_out_within((&tar, None), &lying, &into, u64::MAX).is_err());
        assert!(!into.join("big").exists(), "a refused copy leaves nothing");
        let honest = entry("big", Kind::File, 10);
        assert!(copy_out_within((&tar, None), &honest, &into, 9).is_err());
        assert!(!into.join("big").exists());
        assert!(copy_out_within((&tar, None), &honest, &into, 10).is_ok());
    }

    #[test]
    fn a_name_listed_twice_opens_its_first_copy_and_a_file_named_like_a_folder_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let (one, two) = (t.path().join("one"), t.path().join("two"));
        std::fs::create_dir_all(one.join("b")).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        std::fs::write(one.join("a"), "first").unwrap();
        std::fs::write(two.join("a"), "second!").unwrap();
        std::fs::write(one.join("b/y"), "below").unwrap();
        std::fs::write(two.join("b"), "file b").unwrap();
        let tar = t.path().join("t.tar");
        bsdtar(&one, &["-cf", tar.to_str().unwrap(), "a", "b"]);
        bsdtar(&two, &["-rf", tar.to_str().unwrap(), "a", "b"]);
        let entries = listed(&tar);
        let first = |p: &str| entries.iter().find(|e| e.path == Path::new(p)).unwrap();
        let into = tempfile::tempdir().unwrap();
        let a = copy_out((&tar, None), first("a"), into.path()).unwrap();
        assert_eq!(std::fs::read_to_string(a).unwrap(), "first");
        let file_b = (entries.iter())
            .find(|e| e.path == Path::new("b") && e.kind == Kind::File)
            .unwrap();
        assert!(
            copy_out((&tar, None), file_b, into.path()).is_err(),
            "the folder `b` is the first match, so the copy comes out short and is refused"
        );
        assert!(!into.path().join("b").exists());
    }

    #[test]
    fn a_copy_out_never_writes_through_a_link_in_its_folder() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("f"), "new").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "f"]);
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let victim = t.path().join("victim");
        std::fs::write(&victim, "old").unwrap();
        std::os::unix::fs::symlink(&victim, into.join("f")).unwrap();
        let e = entry("f", Kind::File, 3);
        assert!(copy_out((&t.path().join("t.tar"), None), &e, &into).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "old");
    }

    #[test]
    fn a_hostile_archive_lists_without_its_climbing_and_rooted_entries() {
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir(&work).unwrap();
        for n in ["evil", "abs", "fine"] {
            std::fs::write(work.join(n), "x").unwrap();
        }
        bsdtar(
            &work,
            &[
                "-cf",
                "../t.tar",
                "-P",
                "-s",
                ",^evil,../evil,",
                "-s",
                ",^abs,/etc/abs,",
                "evil",
                "abs",
                "fine",
            ],
        );
        let raw = Command::new("bsdtar")
            .args(["-tf", "t.tar"])
            .current_dir(t.path())
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&raw.stdout),
            "../evil\n/etc/abs\nfine\n"
        );
        let names: Vec<PathBuf> = (listed(&t.path().join("t.tar")).into_iter())
            .map(|e| e.path)
            .collect();
        assert_eq!(names, [PathBuf::from("fine")]);
    }

    #[test]
    fn a_listing_past_the_cap_or_cancelled_stops_and_a_file_that_is_no_archive_says_so() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("x.zip");
        std::fs::write(&f, "not a zip").unwrap();
        assert!(list(&f, &Meter::default()).is_err());
        std::fs::write(t.path().join("a"), "a").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "a"]);
        let m = Meter::default();
        m.cancel();
        assert!(list(&t.path().join("t.tar"), &m).is_err());
    }

    #[test]
    fn a_listing_whose_names_pass_their_most_is_refused_as_it_passes_them() {
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let names: Vec<String> = (0..50)
            .map(|i| format!("{i:02}{}", "n".repeat(98)))
            .collect();
        for n in &names {
            std::fs::write(work.join(n), "").unwrap();
        }
        let args: Vec<&str> = ["-czf", "../many.tar.gz"]
            .into_iter()
            .chain(names.iter().map(String::as_str))
            .collect();
        bsdtar(&work, &args);
        let archive = t.path().join("many.tar.gz");
        let m = Meter::default();
        assert_eq!(
            list_within(&archive, &m, 5000, &mut |_, _| {}).map(|(e, _)| e.len()),
            Ok(50)
        );
        assert_eq!(
            list_within(&archive, &m, 4000, &mut |_, _| {}).map(|(e, _)| e),
            Err("its names add up to more than 3.90 KB.".into())
        );
    }

    #[test]
    fn listings_are_kept_until_the_archive_changes() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "a"]);
        let tar = t.path().join("t.tar");
        let l = Listings::default();
        let one = l.entries(&tar).unwrap();
        assert!(
            Arc::ptr_eq(&one, &l.clone().entries(&tar).unwrap()),
            "listed once"
        );
        std::fs::write(t.path().join("b"), "b").unwrap();
        bsdtar(t.path(), &["-rf", "t.tar", "b"]);
        let two = l.entries(&tar).unwrap();
        assert_eq!(two.len(), 2, "a changed archive lists again");
    }

    #[test]
    fn a_listing_counts_the_links_a_folder_of_the_archive_holds() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        for link in ["l", ".dot", "d/one", "d/two"] {
            std::os::unix::fs::symlink("a", t.path().join(link)).unwrap();
        }
        std::fs::hard_link(t.path().join("a"), t.path().join("same")).unwrap();
        let names = ["a", "l", ".dot", "d"];
        bsdtar(t.path(), &[&["-a", "-cf", "t.zip"][..], &names].concat());
        bsdtar(
            t.path(),
            &[&["-cf", "t.tar"][..], &names, &["same"]].concat(),
        );
        let (zip, tar) = (t.path().join("t.zip"), t.path().join("t.tar"));
        let l = Listings::default();
        let top = Path::new("");
        assert_eq!(l.links_in(&zip, top, true), 0, "not listed yet");
        l.entries(&zip).unwrap();
        l.entries_beside(&tar).unwrap();
        assert_eq!(l.links_in(&zip, top, false), 1);
        assert_eq!(l.links_in(&zip, top, true), 2, "the dot name too");
        assert_eq!(l.links_in(&zip, Path::new("d"), false), 2);
        assert_eq!(l.links_in(&tar, top, false), 2, "a hard link is one");
        assert_eq!(l.links_below(&zip, &["a".into(), "d".into()]), 2);
        assert_eq!(l.links_below(&zip, &["a".into()]), 0);
        std::fs::remove_file(&zip).unwrap();
        bsdtar(t.path(), &["-a", "-cf", "t.zip", "a"]);
        l.entries(&zip).unwrap();
        assert_eq!(l.links_in(&zip, top, true), 0, "listed again");
    }

    #[test]
    fn a_listing_beside_takes_one_kept_and_leaves_the_running_one_and_the_kept_alone() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "a"]);
        bsdtar(t.path(), &["-cf", "u.tar", "a"]);
        let (tar, other) = (t.path().join("t.tar"), t.path().join("u.tar"));
        let l = Listings::default();
        let kept = l.entries(&tar).unwrap();
        assert!(Arc::ptr_eq(&kept, &l.entries_beside(&tar).unwrap()));

        let running = Arc::new(Flight::default());
        let stamp = Stamp::of(&tar).unwrap();
        l.0.lock().unwrap().running = Some((tar.clone(), stamp, running.clone()));
        assert_eq!(l.entries_beside(&other).unwrap().len(), 1);
        assert!(!running.meter.cancelled(), "the running listing goes on");
        let inner = l.0.lock().unwrap();
        assert!(
            !inner.listed.iter().any(|(p, ..)| *p == other),
            "a listing beside is not kept with the view's"
        );
    }

    #[test]
    fn a_listing_beside_is_kept_beside_until_the_archive_changes() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "a"]);
        let tar = t.path().join("t.tar");
        let l = Listings::default();
        let one = l.entries_beside(&tar).unwrap();
        assert!(
            Arc::ptr_eq(&one, &l.clone().entries_beside(&tar).unwrap()),
            "listed once"
        );
        std::fs::write(t.path().join("b"), "b").unwrap();
        bsdtar(t.path(), &["-rf", "t.tar", "b"]);
        assert_eq!(
            l.entries_beside(&tar).unwrap().len(),
            2,
            "a changed archive lists again"
        );
    }

    /// Listings whose listing of `held` waits until `go` is set or it is cancelled, and the
    /// number of listings started.
    fn holding(held: &Path, go: &Arc<AtomicBool>) -> (Listings, Arc<AtomicUsize>) {
        let l = Listings::default();
        let started = Arc::new(AtomicUsize::new(0));
        let (held, go, count) = (held.to_path_buf(), go.clone(), started.clone());
        l.0.lock().unwrap().before_list = Some(Arc::new(move |archive: &Path, m: &Meter| {
            count.fetch_add(1, SeqCst);
            while archive == held && !go.load(SeqCst) && !m.cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }));
        (l, started)
    }

    /// `read` on a thread, answered within ten seconds or not at all.
    fn read_beside(l: &Listings, archive: &Path) -> std::sync::mpsc::Receiver<Listed> {
        let (tx, rx) = std::sync::mpsc::channel();
        let (l, archive) = (l.clone(), archive.to_path_buf());
        std::thread::spawn(move || {
            let _ = tx.send(l.entries_beside(&archive));
        });
        rx
    }

    fn until(done: impl Fn() -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < end, "in time");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    const ANSWER: std::time::Duration = std::time::Duration::from_secs(10);

    /// Two tars of one file `a`: `t.tar` and `u.tar`.
    fn two_tars() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        bsdtar(t.path(), &["-cf", "t.tar", "a"]);
        bsdtar(t.path(), &["-cf", "u.tar", "a"]);
        let (tar, other) = (t.path().join("t.tar"), t.path().join("u.tar"));
        (t, tar, other)
    }

    #[test]
    fn an_archive_listing_beside_slowly_does_not_hold_another() {
        let (_t, tar, other) = two_tars();
        let go = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &go);
        let slow = read_beside(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let quick = read_beside(&l, &other).recv_timeout(ANSWER);
        assert_eq!(quick.expect("answered").unwrap().len(), 1);
        go.store(true, SeqCst);
        assert_eq!(slow.recv_timeout(ANSWER).unwrap().unwrap().len(), 1);
    }

    #[test]
    fn readers_of_one_archive_beside_share_its_listing() {
        let (_t, tar, _) = two_tars();
        let go = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &go);
        let first = read_beside(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let flight = l.0.lock().unwrap().flights[0].2.clone();
        let second = read_beside(&l, &tar);
        until(|| Arc::strong_count(&flight) == 4);
        go.store(true, SeqCst);
        let (one, two) = (first.recv_timeout(ANSWER), second.recv_timeout(ANSWER));
        assert!(Arc::ptr_eq(&one.unwrap().unwrap(), &two.unwrap().unwrap()));
        assert_eq!(started.load(SeqCst), 1, "listed once");
    }

    #[test]
    fn closing_stops_a_listing_beside_its_readers_and_later_ones() {
        let (_t, tar, other) = two_tars();
        let never = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &never);
        let first = read_beside(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let flight = l.0.lock().unwrap().flights[0].2.clone();
        let second = read_beside(&l, &tar);
        until(|| Arc::strong_count(&flight) == 4);
        l.close_beside();
        let cancelled = Err(Failure::Cancelled.why());
        assert_eq!(first.recv_timeout(ANSWER).unwrap(), cancelled);
        assert_eq!(second.recv_timeout(ANSWER).unwrap(), cancelled);
        assert_eq!(l.entries_beside(&other), cancelled, "no later one lists");
        assert_eq!(started.load(SeqCst), 1);
        assert!(l.0.lock().unwrap().beside.is_empty());
    }

    /// `entries` on a thread, answered within ten seconds or not at all.
    fn read_view(l: &Listings, archive: &Path) -> std::sync::mpsc::Receiver<Listed> {
        let (tx, rx) = std::sync::mpsc::channel();
        let (l, archive) = (l.clone(), archive.to_path_buf());
        std::thread::spawn(move || {
            let _ = tx.send(l.entries(&archive));
        });
        rx
    }

    /// Whether `archive` is kept for the view and beside it.
    fn kept_where(l: &Listings, archive: &Path) -> (bool, bool) {
        let inner = l.0.lock().unwrap();
        (
            inner.listed.iter().any(|(p, ..)| p == archive),
            inner.beside.iter().any(|(p, ..)| p == archive),
        )
    }

    #[test]
    fn an_archive_is_listed_once_for_view_and_tree() {
        let (_t, tar, _) = two_tars();
        let go = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &go);
        let beside = read_beside(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let flight = l.0.lock().unwrap().flights[0].2.clone();
        let view = read_view(&l, &tar);
        until(|| Arc::strong_count(&flight) == 4);
        go.store(true, SeqCst);
        let beside = beside.recv_timeout(ANSWER).unwrap().unwrap();
        let view = view.recv_timeout(ANSWER).unwrap().unwrap();
        assert!(Arc::ptr_eq(&view, &beside), "one listing for both");
        assert_eq!(started.load(SeqCst), 1, "listed once");
        assert_eq!(
            kept_where(&l, &tar),
            (true, false),
            "kept once, for the view"
        );
    }

    #[test]
    fn a_reader_beside_joins_the_views_listing() {
        let (_t, tar, _) = two_tars();
        let go = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &go);
        let view = read_view(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let flight = l.0.lock().unwrap().running.as_ref().unwrap().2.clone();
        let beside = read_beside(&l, &tar);
        until(|| Arc::strong_count(&flight) == 4);
        go.store(true, SeqCst);
        let view = view.recv_timeout(ANSWER).unwrap().unwrap();
        let beside = beside.recv_timeout(ANSWER).unwrap().unwrap();
        assert!(Arc::ptr_eq(&view, &beside), "one listing for both");
        assert_eq!(started.load(SeqCst), 1, "listed once");
        assert_eq!(kept_where(&l, &tar), (true, false));
    }

    #[test]
    fn the_view_takes_a_listing_kept_beside() {
        let (_t, tar, _) = two_tars();
        let go = Arc::new(AtomicBool::new(true));
        let (l, started) = holding(&tar, &go);
        let beside = l.entries_beside(&tar).unwrap();
        let view = l.entries(&tar).unwrap();
        assert!(Arc::ptr_eq(&beside, &view));
        assert_eq!(started.load(SeqCst), 1, "listed once");
        assert_eq!(kept_where(&l, &tar), (true, false));
    }

    #[test]
    fn a_reader_beside_lists_on_its_own_once_the_view_stops_its_listing() {
        let (_t, tar, _) = two_tars();
        let never = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &never);
        let view = read_view(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let flight = l.0.lock().unwrap().running.as_ref().unwrap().2.clone();
        let beside = read_beside(&l, &tar);
        until(|| Arc::strong_count(&flight) == 4);
        l.0.lock().unwrap().before_list = None;
        l.cancel();
        let cancelled = Err(Failure::Cancelled.why());
        assert_eq!(view.recv_timeout(ANSWER).unwrap(), cancelled);
        assert_eq!(beside.recv_timeout(ANSWER).unwrap().unwrap().len(), 1);
        assert_eq!(kept_where(&l, &tar), (false, true));
    }

    #[test]
    fn stopping_the_view_ends_its_wait_on_a_listing_beside() {
        let (_t, tar, _) = two_tars();
        let go = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &go);
        let beside = read_beside(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let flight = l.0.lock().unwrap().flights[0].2.clone();
        let view = read_view(&l, &tar);
        until(|| Arc::strong_count(&flight) == 4);
        l.cancel();
        let cancelled = Err(Failure::Cancelled.why());
        assert_eq!(view.recv_timeout(ANSWER).unwrap(), cancelled);
        assert!(!flight.meter.cancelled(), "the listing beside goes on");
        go.store(true, SeqCst);
        assert_eq!(beside.recv_timeout(ANSWER).unwrap().unwrap().len(), 1);
    }

    #[test]
    fn closing_beside_ends_a_wait_on_the_views_listing() {
        let (_t, tar, _) = two_tars();
        let go = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&tar, &go);
        let view = read_view(&l, &tar);
        until(|| started.load(SeqCst) == 1);
        let flight = l.0.lock().unwrap().running.as_ref().unwrap().2.clone();
        let beside = read_beside(&l, &tar);
        until(|| Arc::strong_count(&flight) == 4);
        l.close_beside();
        let cancelled = Err(Failure::Cancelled.why());
        assert_eq!(beside.recv_timeout(ANSWER).unwrap(), cancelled);
        assert!(!flight.meter.cancelled(), "the view's listing goes on");
        go.store(true, SeqCst);
        assert_eq!(view.recv_timeout(ANSWER).unwrap().unwrap().len(), 1);
    }

    #[test]
    fn a_password_kept_during_a_listing_beside_lists_it_again() {
        let t = tempfile::tempdir().unwrap();
        let zip = locked_zip(t.path(), "zipcrypt", "");
        let go = Arc::new(AtomicBool::new(false));
        let (l, started) = holding(&zip, &go);
        let beside = read_beside(&l, &zip);
        until(|| started.load(SeqCst) == 1);
        let first = l.0.lock().unwrap().flights[0].2.clone();
        let opened = l.check_key(&zip, key("pw")).expect("checked");
        l.keep(opened.expect("pw opens it"));
        assert!(first.meter.cancelled(), "keep stops the listing without it");
        until(|| started.load(SeqCst) == 2);
        go.store(true, SeqCst);
        let names = |listed: Listed| {
            let entries = listed.expect("it lists with the password");
            entries.iter().map(|e| e.path.clone()).collect::<Vec<_>>()
        };
        let a = vec![PathBuf::from("a.txt")];
        assert_eq!(names(beside.recv_timeout(ANSWER).unwrap()), a);
        assert_eq!(names(l.entries(&zip)), a);
        assert_eq!(started.load(SeqCst), 2, "listed again with the password");
    }

    #[test]
    fn listings_keep_the_last_few_archives_and_their_failures() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        let l = Listings::default();
        for n in 0..=KEPT_LISTINGS {
            bsdtar(t.path(), &["-cf", &format!("{n}.tar"), "a"]);
            l.entries(&t.path().join(format!("{n}.tar"))).unwrap();
        }
        let kept = |l: &Listings| l.0.lock().unwrap().listed.len();
        assert_eq!(kept(&l), KEPT_LISTINGS);
        let bad = t.path().join("bad.zip");
        std::fs::write(&bad, "not a zip").unwrap();
        assert!(l.entries(&bad).is_err());
        let inner = l.0.lock().unwrap();
        assert!(
            inner.listed.iter().any(|(p, _, r)| *p == bad && r.is_err()),
            "the failure is kept for a visit back"
        );
        drop(inner);
        assert_eq!(
            l.entries(&t.path().join("gone.zip")).unwrap_err(),
            tr!("archive-missing")
        );
    }

    #[test]
    fn a_child_over_its_cpu_limit_reads_as_taking_too_long() {
        let argv = ["sh", "-c", "while :; do :; done"].map(OsString::from);
        let mut child = spawn(&argv, 1, &[]).unwrap();
        let status = child.wait().unwrap();
        assert!(ran_out(&status), "{status:?}");
        assert_eq!(cpu_secs(0), BASE_CPU_SECS);
        assert_eq!(cpu_secs(1 << 30), BASE_CPU_SECS + 512);
    }

    #[test]
    fn programs_scripts_and_launchers_run_and_documents_do_not() {
        let t = tempfile::tempdir().unwrap();
        let put = |name: &str, body: &[u8]| {
            let p = t.path().join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let elf = put("tool", b"\x7fELF\x02\x01");
        let script = put("run", b"#!/bin/sh\n");
        let note = put("note.txt", b"hello");
        assert!(runs_as_a_program(&elf, None, &[]));
        assert!(runs_as_a_program(&script, Some("text/plain"), &[]));
        assert!(runs_as_a_program(&note, Some("application/x-desktop"), &[]));
        assert!(runs_as_a_program(
            &note,
            Some("application/x-msdownload"),
            &[]
        ));
        assert!(!runs_as_a_program(&note, Some("text/plain"), &[]));
        for name in [
            "tool.py",
            "Setup.CMD",
            "a.vbs",
            "b.VBE",
            "x.scr",
            "y.pif",
            "z.com",
            "app.jnlp",
            "fix.msp",
            "keys.REG",
            "site.url",
            "page.hta",
        ] {
            let p = put(name, b"plain");
            assert!(runs_as_a_program(&p, Some("text/plain"), &[]), "{name}");
        }
        let js = put("x.js", b"plain");
        let app = |id: &str, exec: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=E\nExec={exec}\nMimeType=text/javascript;\n"
            );
            crate::apps::parse_desktop(&text, &id.parse().unwrap()).unwrap()
        };
        let wine = app(
            "wine-extension-js.desktop",
            "wine start /ProgIDOpen JSFile %f",
        );
        let pad = app("pad.desktop", "pad %f");
        assert!(runs_as_a_program(&js, Some("text/javascript"), &[wine]));
        assert!(!runs_as_a_program(&js, Some("text/javascript"), &[pad]));
    }

    #[test]
    fn scratch_folders_are_private_and_old_ones_go() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("archives");
        let one = scratch_in(&base, 3600, &Store::Cache).unwrap();
        assert!(one.starts_with(&base));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&one), 0o700);
        assert_eq!(mode(&base), 0o700);
        std::fs::write(one.join("f"), "x").unwrap();
        let two = scratch_in(&base, 3600, &Store::Cache).unwrap();
        assert_ne!(one, two);
        assert!(one.exists(), "a folder opened within the hour stays");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        std::fs::File::open(&one)
            .unwrap()
            .set_modified(old)
            .unwrap();
        scratch_in(&base, 3600, &Store::Cache).unwrap();
        assert!(!one.exists(), "an older folder goes");
        assert!(two.exists());
    }

    /// A zip of `a.txt` encrypted with `how` (`zipcrypt` or `aes256`), in `dir`.
    fn locked_zip(dir: &Path, how: &str, extra: &str) -> PathBuf {
        std::fs::write(dir.join("a.txt"), "secret").unwrap();
        let options = format!("zip:encryption={how}{extra}");
        let args = [
            "--options",
            &options,
            "--passphrase",
            "pw",
            "-a",
            "-cf",
            "locked.zip",
        ];
        bsdtar(dir, &[&args[..], &["a.txt"]].concat());
        dir.join("locked.zip")
    }

    #[test]
    fn the_whole_decrypt_check_reads_the_open_zip_and_not_its_name() {
        let t = tempfile::tempdir().unwrap();
        let zip = locked_zip(t.path(), "aes256", "");
        let open = std::fs::File::open(&zip).unwrap();
        let other = t.path().join("other");
        std::fs::write(&other, b"not a zip").unwrap();
        std::fs::rename(&other, &zip).unwrap();
        let m = Meter::default();
        let mut read = 0;
        let mut seen = |n| read = n;
        assert_eq!(
            decrypts_whole(&open, &key("pw"), (60, &mut seen), &m),
            Ok(true)
        );
        assert_eq!(read, 6, "the check counts the bytes it decrypts");
        assert_eq!(
            decrypts_whole(&open, &key("nope"), (60, &mut |_| {}), &m),
            Ok(false)
        );
    }

    #[test]
    fn an_encrypted_zip_lists_and_opens_as_password_protected_at_once() {
        for how in ["zipcrypt", "aes256"] {
            let t = tempfile::tempdir().unwrap();
            let zip = locked_zip(t.path(), how, "");
            assert!(zip_encrypted(&zip), "{how}");
            let started = std::time::Instant::now();
            assert_eq!(
                list(&zip, &Meter::default()),
                Err("it is password-protected.".into()),
                "{how}"
            );
            let into = tempfile::tempdir().unwrap();
            let e = entry("a.txt", Kind::File, 6);
            assert_eq!(
                copy_out((&zip, None), &e, into.path()),
                Err("it is password-protected.".into()),
                "bsdtar asks for no passphrase ({how})"
            );
            assert!(
                started.elapsed().as_secs() < 10,
                "{how} took {:?}",
                started.elapsed()
            );
            assert!(!into.path().join("a.txt").exists());
        }
    }

    fn key(typed: &str) -> Key {
        Key::new(Zeroizing::new(typed.into())).expect("a key")
    }

    #[test]
    fn a_window_keeps_the_password_that_opens_an_encrypted_zip() {
        for how in ["zipcrypt", "aes256"] {
            let t = tempfile::tempdir().unwrap();
            let zip = locked_zip(t.path(), how, "");
            let window = Listings::default();
            assert!(window.wants_key(&zip), "{how}");
            let started = std::time::Instant::now();
            assert!(
                matches!(window.check_key(&zip, key("nope")), Ok(None)),
                "{how}"
            );
            assert!(
                started.elapsed().as_secs() < 10,
                "a wrong password ends bsdtar at once ({how}): {:?}",
                started.elapsed()
            );
            assert!(window.wants_key(&zip), "{how}");
            assert_eq!(
                window.entries(&zip),
                Err("it is password-protected.".into()),
                "{how}"
            );
            let opened = window.check_key(&zip, key("pw")).expect("checked");
            assert!(
                window.wants_key(&zip),
                "a check alone keeps nothing ({how})"
            );
            window.keep(opened.expect("pw opens it"));
            assert!(!window.wants_key(&zip), "{how}");
            let entries = window.entries(&zip).expect("it lists once opened");
            let a = (entries.iter())
                .find(|e| e.path == Path::new("a.txt"))
                .expect("a.txt");
            let into = tempfile::tempdir().unwrap();
            let held = window.key(&zip);
            let got = copy_out((&zip, held.as_ref()), a, into.path()).expect("copied");
            assert_eq!(std::fs::read_to_string(got).unwrap(), "secret", "{how}");
            let other = tempfile::tempdir().unwrap();
            assert_eq!(
                copy_out((&zip, Some(&key("nope"))), a, other.path()),
                Err("the password given does not open it.".into()),
                "{how}"
            );
            assert!(Listings::default().wants_key(&zip), "another window asks");
            let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
            let f = std::fs::File::options().append(true).open(&zip).unwrap();
            f.set_modified(later).unwrap();
            assert!(
                window.key(&zip).is_none(),
                "a changed zip's password goes ({how})"
            );
            assert!(window.wants_key(&zip), "{how}");
        }
    }

    /// A zip of each `(name, body, password)` of `parts` in turn (no password: not encrypted),
    /// joined from zips bsdtar writes (no zip64, no comment), as `dir`'s `out`.
    pub(crate) fn joined_zip(
        dir: &Path,
        parts: &[(&OsStr, &str, Option<&str>)],
        out: &str,
    ) -> PathBuf {
        let zips: Vec<Vec<u8>> = (parts.iter())
            .map(|&(name, body, pw)| one_zip(dir, name, body, pw))
            .collect();
        join_zips(dir, &zips, out)
    }

    /// The zip bsdtar writes of the file `name` holding `body`, encrypted with ZipCrypto by `pw`.
    fn one_zip(dir: &Path, name: &OsStr, body: &str, pw: Option<&str>) -> Vec<u8> {
        std::fs::write(dir.join(name), body).unwrap();
        let mut args: Vec<OsString> = Vec::new();
        if let Some(pw) = pw {
            let lock = ["--options", "zip:encryption=zipcrypt", "--passphrase", pw];
            args.extend(lock.map(OsString::from));
        }
        args.extend(["-a", "-cf", "one.zip"].map(OsString::from));
        args.push(name.into());
        let st = Command::new("bsdtar")
            .current_dir(dir)
            .args(&args)
            .status()
            .unwrap();
        assert!(st.success());
        std::fs::remove_file(dir.join(name)).unwrap();
        let zip = std::fs::read(dir.join("one.zip")).unwrap();
        std::fs::remove_file(dir.join("one.zip")).unwrap();
        zip
    }

    fn le(z: &[u8], at: usize, n: usize) -> usize {
        (z[at..at + n].iter().rev()).fold(0usize, |v, &x| v << 8 | usize::from(x))
    }

    /// The single-file zips `zips` joined into one, as `dir`'s `out`.
    fn join_zips(dir: &Path, zips: &[Vec<u8>], out: &str) -> PathBuf {
        let (mut data, mut dir_bytes, mut count) = (Vec::new(), Vec::new(), 0);
        for z in zips {
            let end = z.len() - 22;
            assert_eq!(&z[end..end + 4], b"PK\x05\x06");
            let (n, size, off) = (le(z, end + 10, 2), le(z, end + 12, 4), le(z, end + 16, 4));
            let mut cd = z[off..off + size].to_vec();
            let mut at = 0;
            while at < cd.len() {
                let local = (le(&cd, at + 42, 4) + data.len()) as u32;
                cd[at + 42..at + 46].copy_from_slice(&local.to_le_bytes());
                at += 46 + le(&cd, at + 28, 2) + le(&cd, at + 30, 2) + le(&cd, at + 32, 2);
            }
            data.extend_from_slice(&z[..off]);
            dir_bytes.extend_from_slice(&cd);
            count += n;
        }
        let dir_at = data.len() as u32;
        let mut end = b"PK\x05\x06\0\0\0\0".to_vec();
        end.extend_from_slice(&(count as u16).to_le_bytes());
        end.extend_from_slice(&(count as u16).to_le_bytes());
        end.extend_from_slice(&(dir_bytes.len() as u32).to_le_bytes());
        end.extend_from_slice(&dir_at.to_le_bytes());
        end.extend_from_slice(&[0, 0]);
        let zip = dir.join(out);
        std::fs::write(&zip, [data, dir_bytes, end].concat()).unwrap();
        zip
    }

    /// Whether `pw` passes the ZipCrypto check of the single-file zip `z`: the last byte of the
    /// decrypted 12-byte header against the CRC's top byte, or the time's with a data descriptor
    /// (APPNOTE 6.1).
    fn zipcrypto_passes(z: &[u8], pw: &str) -> bool {
        let crc32 = |crc: u32, b: u8| {
            let mut c = (crc ^ u32::from(b)) & 0xff;
            for _ in 0..8 {
                c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
            }
            (crc >> 8) ^ c
        };
        let mut keys = [0x1234_5678u32, 0x2345_6789, 0x3456_7890];
        let update = |keys: &mut [u32; 3], b: u8| {
            keys[0] = crc32(keys[0], b);
            keys[1] = (keys[1].wrapping_add(keys[0] & 0xff))
                .wrapping_mul(134_775_813)
                .wrapping_add(1);
            keys[2] = crc32(keys[2], (keys[1] >> 24) as u8);
        };
        for &b in pw.as_bytes() {
            update(&mut keys, b);
        }
        let (flags, time, crc) = (le(z, 6, 2), le(z, 10, 2), le(z, 14, 4));
        let data = 30 + le(z, 26, 2) + le(z, 28, 2);
        let mut last = 0;
        for &b in &z[data..data + 12] {
            let t = (keys[2] | 2) & 0xffff;
            last = b ^ (t.wrapping_mul(t ^ 1) >> 8) as u8;
            update(&mut keys, last);
        }
        let check = if flags & 8 != 0 { time >> 8 } else { crc >> 24 };
        usize::from(last) == check
    }

    /// A zip of `a.txt` encrypted with `pw1` and `b.txt` with `pw2`, each password refused by
    /// the other file's check.
    pub(crate) fn two_password_zip(dir: &Path) -> PathBuf {
        let parts = [
            (OsStr::new("a.txt"), "first", Some("pw1")),
            (OsStr::new("b.txt"), "second", Some("pw2")),
        ];
        // ZipCrypto checks a password against one byte of a random header, so 1 in 256 wrong
        // ones pass it and decrypt the file garbled.
        let refused = |zip: &Path, pw: &str, name: &str| {
            let out = Command::new("bsdtar")
                .args(["-xO", "--passphrase", pw, "-f"])
                .arg(zip)
                .arg(name)
                .output()
                .unwrap();
            locked(&out.stderr)
        };
        for _ in 0..32 {
            let zip = joined_zip(dir, &parts, "two.zip");
            if refused(&zip, "pw1", "b.txt") && refused(&zip, "pw2", "a.txt") {
                return zip;
            }
        }
        panic!("no two-password zip in 32 refused both crossed passwords");
    }

    /// A zip of `a.txt` encrypted with `pw1` and the file `b` with `pw2`, where `pw1` passes
    /// `b`'s check and decrypts it garbled, and `pw2` is refused by `a.txt`'s.
    pub(crate) fn garbling_zip(dir: &Path, b: &str) -> PathBuf {
        if let Some(parent) = Path::new(b).parent() {
            std::fs::create_dir_all(dir.join(parent)).unwrap();
        }
        let parts = [
            (OsStr::new("a.txt"), "first", Some("pw1")),
            (OsStr::new(b), "second", Some("pw2")),
        ];
        let stderr = |zip: &Path, pw: &str, name: Option<&str>| {
            let out = Command::new("bsdtar")
                .args(["-xO", "--passphrase", pw, "-f"])
                .arg(zip)
                .args(name)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            out.stderr
        };
        // 1 in 256 headers passes a wrong password: b's zip is made again until pw1 passes its
        // check, and a's while pw2 passes a's.
        let one = |&(name, body, pw): &(&OsStr, &str, Option<&str>)| one_zip(dir, name, body, pw);
        let mut a = one(&parts[0]);
        for _ in 0..4096 {
            let b = one(&parts[1]);
            if !zipcrypto_passes(&b, "pw1") {
                continue;
            }
            let zip = join_zips(dir, &[a.clone(), b], "garbling.zip");
            if !locked(&stderr(&zip, "pw2", Some("a.txt"))) {
                a = one(&parts[0]);
            } else if garbled(&stderr(&zip, "pw1", None)) {
                return zip;
            }
        }
        panic!("no zip in 4096 whose {b} pw1 garbles");
    }

    #[test]
    fn the_whole_zip_check_takes_no_unencrypted_file_for_an_open_one() {
        let t = tempfile::tempdir().unwrap();
        // The encrypted file's flagged name is not UTF-8, so the check reads the whole zip.
        let odd = OsString::from_vec(vec![b'f', 0xe9]);
        let parts = [
            (OsStr::new("plain.txt"), "plain text first", None),
            (odd.as_os_str(), "secret", Some("pw")),
        ];
        let zip = joined_zip(t.path(), &parts, "mixed.zip");
        // Unflagged, as a zip from a program writing names in a code page holds them.
        let mut bytes = std::fs::read(&zip).unwrap();
        for (sig, flags) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
            let at = bytes.windows(4).rposition(|w| w == sig).unwrap();
            bytes[at + flags + 1] &= !0x08;
        }
        std::fs::write(&zip, bytes).unwrap();
        assert_eq!(
            zip_locked(&zip, KEY_CHECKS),
            Some((true, vec![])),
            "no name to check"
        );
        assert_eq!(try_key(&zip, &key("nope"), &Meter::default()), Ok(false));
        assert_eq!(try_key(&zip, &key("pw"), &Meter::default()), Ok(true));
        assert!(asked(b"Enter passphrase:"));
        assert!(!asked(b"bsdtar: Couldn't read passphrase"));
    }

    #[test]
    fn a_password_opening_some_files_of_a_zip_opens_it_and_a_garbled_one_does_not() {
        let t = tempfile::tempdir().unwrap();
        let zip = two_password_zip(t.path());
        let m = Meter::default();
        assert_eq!(try_key(&zip, &key("pw1"), &m), Ok(true), "a.txt opens");
        assert_eq!(try_key(&zip, &key("pw2"), &m), Ok(true), "b.txt opens");
        assert_eq!(try_key(&zip, &key("nope"), &m), Ok(false));
        assert!(garbled(
            b"a.txt: ZIP decompression failed (-3): Unknown error -1\n"
        ));
        assert!(garbled(b"a.txt: ZIP bad CRC\n"));
        assert!(!garbled(b"bsdtar: ZIP bad CRC.txt: Not found in archive\n"));
    }

    /// `a.txt` holding "secret" under the password `pw`, whose encryption header `nope` also
    /// passes; `nope` decrypts its data to a deflate stream that runs past the entry's size.
    const NOPE_RUNS_LONG: [u8; 200] = [
        0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x09, 0x00, 0x08, 0x00, 0x81, 0xa4, 0x8b, 0x5d, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x20, 0x00,
        0x61, 0x2e, 0x74, 0x78, 0x74, 0x75, 0x78, 0x0b, 0x00, 0x01, 0x04, 0xe8, 0x03, 0x00, 0x00,
        0x04, 0xe8, 0x03, 0x00, 0x00, 0x55, 0x54, 0x0d, 0x00, 0x07, 0xa2, 0x50, 0x1c, 0x6b, 0xbb,
        0x50, 0x1c, 0x6b, 0xa2, 0x50, 0x1c, 0x6b, 0x45, 0x89, 0x7b, 0x31, 0x92, 0x31, 0x8e, 0xe5,
        0x0e, 0xdf, 0x5e, 0x1b, 0x9b, 0xf0, 0xe7, 0x7f, 0x34, 0x5d, 0x58, 0x6c, 0x50, 0x4b, 0x07,
        0x08, 0xe5, 0xe8, 0xa2, 0x5c, 0x14, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x50, 0x4b,
        0x01, 0x02, 0x14, 0x03, 0x14, 0x00, 0x09, 0x00, 0x08, 0x00, 0x81, 0xa4, 0x8b, 0x5d, 0xe5,
        0xe8, 0xa2, 0x5c, 0x14, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x05, 0x00, 0x18, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xa4, 0x81, 0x00, 0x00, 0x00, 0x00, 0x61,
        0x2e, 0x74, 0x78, 0x74, 0x75, 0x78, 0x0b, 0x00, 0x01, 0x04, 0xe8, 0x03, 0x00, 0x00, 0x04,
        0xe8, 0x03, 0x00, 0x00, 0x55, 0x54, 0x05, 0x00, 0x01, 0xa2, 0x50, 0x1c, 0x6b, 0x50, 0x4b,
        0x05, 0x06, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x4b, 0x00, 0x00, 0x00, 0x67,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    #[test]
    fn a_wrong_password_whose_garbled_file_runs_past_its_size_is_wrong() {
        let t = tempfile::tempdir().unwrap();
        let zip = t.path().join("locked.zip");
        std::fs::write(&zip, NOPE_RUNS_LONG).unwrap();
        assert_eq!(try_key(&zip, &key("nope"), &Meter::default()), Ok(false));
        assert_eq!(try_key(&zip, &key("pw"), &Meter::default()), Ok(true));
        let said = [
            "ZIP compressed data is wrong size (read 9, expected 8)",
            "ZIP uncompressed data is wrong size (read 7, expected 6)",
            "ZIP uncompressed data is larger than the declared entry size (read at least 7, expected 6)",
        ];
        for s in said {
            assert!(
                garbled(format!("a.txt: {s}: Unknown error -1\n").as_bytes()),
                "{s}"
            );
        }
    }

    #[test]
    fn the_check_reads_files_whose_names_read_back_and_stops_when_cancelled() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        // Three small files whose flagged names are not UTF-8, and a larger plain one.
        let odd: Vec<std::ffi::OsString> = (0..3)
            .map(|i| OsString::from_vec(vec![b'f', 0xe9, b'0' + i]))
            .collect();
        for n in &odd {
            std::fs::write(d.join(n), "x").unwrap();
        }
        std::fs::write(d.join("plain.txt"), "plain".repeat(100)).unwrap();
        let mut args: Vec<OsString> = ["--options", "zip:encryption=aes256", "--passphrase"]
            .map(OsString::from)
            .to_vec();
        args.extend(["pw", "-a", "-cf", "odd.zip", "plain.txt"].map(OsString::from));
        args.extend(odd.iter().cloned());
        let st = Command::new("bsdtar")
            .current_dir(d)
            .args(&args)
            .status()
            .unwrap();
        assert!(st.success());
        let zip = d.join("odd.zip");
        let (any, names) = zip_locked(&zip, KEY_CHECKS).expect("a zip");
        assert!(any);
        assert_eq!(names, [b"plain.txt".to_vec()], "the names that read back");
        assert_eq!(try_key(&zip, &key("pw"), &Meter::default()), Ok(true));
        assert_eq!(try_key(&zip, &key("nope"), &Meter::default()), Ok(false));
        let cancelled = Meter::default();
        cancelled.cancel();
        assert_eq!(
            try_key(&zip, &key("pw"), &cancelled),
            Err(Failure::Cancelled.why()),
            "a cancelled check says so"
        );
    }

    #[test]
    fn a_key_refuses_what_bsdtar_would_cut_short() {
        let refused = |typed: &str| Key::new(Zeroizing::new(typed.into())).err();
        assert_eq!(refused(""), Some(Unkeyed::Empty));
        for typed in ["a\nb", "a\rb", "a\0b"] {
            assert_eq!(refused(typed), Some(Unkeyed::Breaks), "{typed:?}");
        }
        assert_eq!(refused(&"x".repeat(1024)), Some(Unkeyed::TooLong));
        assert_eq!(refused(&"x".repeat(1023)), None);
        assert_eq!(format!("{:?}", key("pw")), "Key(..)");
    }

    #[test]
    fn a_zip64_directory_is_read_for_encrypted_entries() {
        let t = tempfile::tempdir().unwrap();
        let zip = locked_zip(t.path(), "zipcrypt", ",zip:zip64");
        let mut bytes = std::fs::read(&zip).unwrap();
        let end = bytes.len() - 22;
        assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
        bytes[end + 12..end + 20].fill(0xff);
        std::fs::write(&zip, &bytes).unwrap();
        assert!(zip_encrypted(&zip), "found through the zip64 record");
    }

    #[test]
    fn a_name_that_is_not_utf8_loses_its_flag_wherever_its_header_is() {
        let t = tempfile::tempdir().unwrap();
        let bad = OsStr::from_bytes(b"caf\x82");
        std::fs::write(t.path().join("a"), "a").unwrap();
        std::fs::write(t.path().join(bad), "bad").unwrap();
        let zip = t.path().join("a.zip");
        // The size, the compressed size and the offset, by where a record holds them.
        for in_zip64 in [&[][..], &[42], &[24, 42], &[24, 20, 42]] {
            let made = std::process::Command::new("bsdtar")
                .args(["-c", "--format", "zip", "-f"])
                .arg(&zip)
                .arg("-C")
                .arg(t.path())
                .args([OsStr::new("a"), bad])
                .env("LC_ALL", "C.UTF-8")
                .status();
            assert!(made.unwrap().success());
            let mut bytes = std::fs::read(&zip).unwrap();
            let at = (bytes.windows(4))
                .rposition(|w| w == b"PK\x01\x02")
                .unwrap();
            let mut extra = vec![1, 0, 8 * in_zip64.len() as u8, 0];
            for field in in_zip64 {
                let value = le(&bytes, at + field, 4) as u64;
                extra.extend(value.to_le_bytes());
                bytes[at + field..at + field + 4].fill(0xff);
            }
            let more = extra.len() as u16;
            let end = bytes.len() - 22;
            for (count, by) in [(at + 30, more), (end + 12, more)] {
                let sum = le(&bytes, count, 2) as u16 + by;
                bytes[count..count + 2].copy_from_slice(&sum.to_le_bytes());
            }
            bytes.splice(at + 50..at + 50, extra);
            std::fs::write(&zip, &bytes).unwrap();
            let names = || {
                let listed = list(&zip, &Meter::default())?;
                Ok::<_, String>(listed.into_iter().map(|e| e.path).collect::<Vec<_>>())
            };
            assert!(names().is_err(), "{in_zip64:?}: bsdtar refuses its own zip");
            unflag_bad_names(&std::fs::File::options().write(true).open(&zip).unwrap()).unwrap();
            assert_eq!(
                names().unwrap(),
                [Path::new("a"), Path::new(bad)],
                "{in_zip64:?}"
            );
        }
    }

    #[test]
    fn plain_zips_tars_and_truncated_files_are_not_encrypted() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "plain").unwrap();
        bsdtar(t.path(), &["-a", "-cf", "plain.zip", "a.txt"]);
        bsdtar(t.path(), &["-czf", "plain.tar.gz", "a.txt"]);
        for name in ["plain.zip", "plain.tar.gz", "a.txt"] {
            assert!(!zip_encrypted(&t.path().join(name)), "{name}");
        }
        let zip = std::fs::read(t.path().join("plain.zip")).unwrap();
        for cut in [4, 30, zip.len() - 10] {
            std::fs::write(t.path().join("cut.zip"), &zip[..cut]).unwrap();
            assert!(!zip_encrypted(&t.path().join("cut.zip")), "cut at {cut}");
        }
        let fifo = std::ffi::CString::new(t.path().join("fifo.zip").into_os_string().into_vec());
        // SAFETY: a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.unwrap().as_ptr(), 0o600) }, 0);
        assert!(
            !zip_encrypted(&t.path().join("fifo.zip")),
            "a FIFO is not read"
        );
    }

    #[test]
    fn a_zip_is_sealed_only_when_every_entry_with_bytes_is_aes() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(d.join("a.txt"), "secret").unwrap();
        std::fs::write(d.join("e.txt"), "").unwrap();
        let made = |zip: &str, how: Option<&str>| {
            let options = how.map(|h| format!("zip:encryption={h}"));
            let mut args = vec!["--format", "zip"];
            if let Some(o) = &options {
                args.extend(["--options", o, "--passphrase", "pw"]);
            }
            bsdtar(d, &[&args[..], &["-cf", zip, "a.txt", "e.txt"]].concat());
            d.join(zip)
        };
        assert!(
            zip_sealed(&made("aes.zip", Some("aes256"))),
            "AES, the empty file plain"
        );
        assert!(
            !zip_sealed(&made("crypt.zip", Some("zipcrypt"))),
            "the traditional encryption"
        );
        assert!(!zip_sealed(&made("plain.zip", None)));
        std::fs::write(d.join("a.txt"), "").unwrap();
        assert!(
            !zip_sealed(&made("empty.zip", Some("aes256"))),
            "nothing with bytes to seal"
        );
    }

    #[test]
    fn bsdtar_saying_a_passphrase_or_encryption_reads_as_locked() {
        for said in [
            "bsdtar: Couldn't read passphrase: Bad file descriptor",
            "a.txt: Incorrect passphrase: Unknown error -1",
            "bsdtar: The archive header is encrypted, but currently not supported",
            "a.txt: The file content is encrypted, but currently not supported",
        ] {
            assert!(locked(said.as_bytes()), "{said}");
        }
        assert!(!locked(
            b"bsdtar: Error opening archive: Unrecognized archive format"
        ));
        assert!(!locked(b"x Incorrect passphrase\n"), "an entry's name");
    }

    #[test]
    fn an_address_below_a_file_splits_into_the_file_and_its_inner_path() {
        let t = tempfile::tempdir().unwrap();
        let zip = t.path().join("a.zip");
        std::fs::write(&zip, "x").unwrap();
        std::fs::create_dir(t.path().join("dir")).unwrap();
        let split = |rest: &str| address(&t.path().join(rest));
        assert_eq!(split("a.zip"), Some((zip.clone(), PathBuf::new())));
        assert_eq!(split("a.zip/"), Some((zip.clone(), PathBuf::new())));
        assert_eq!(split("a.zip/docs"), Some((zip.clone(), "docs".into())));
        assert_eq!(
            split("a.zip/docs/./more/"),
            Some((zip.clone(), "docs/more".into()))
        );
        assert_eq!(split("a.zip/docs/../.."), None, "no step climbs out");
        assert_eq!(split("dir"), None, "a folder is no archive");
        assert_eq!(
            split("dir/none/deeper"),
            None,
            "the nearest there is a folder"
        );
        assert_eq!(split("gone.zip/docs"), None);
    }

    #[test]
    fn an_archive_holds_its_listed_and_implied_folders_only() {
        let entries = [
            entry("docs", Kind::Folder, 0),
            entry("docs/a.txt", Kind::File, 1),
            entry("deep/er/b.txt", Kind::File, 1),
            entry("note.txt", Kind::File, 1),
        ];
        for (inner, held) in [
            ("", true),
            ("docs", true),
            ("deep", true),
            ("deep/er", true),
            ("note.txt", false),
            ("docs/a.txt", false),
            ("doc", false),
            ("missing", false),
        ] {
            assert_eq!(holds_folder(&entries, Path::new(inner)), held, "{inner:?}");
        }
    }

    /// `pack.tar.gz` in `dir` holding `docs/` (with an awkward name and a nested folder), a top
    /// file and an empty folder.
    fn pack(dir: &Path) -> PathBuf {
        let work = dir.join("work");
        std::fs::create_dir_all(work.join("docs/deep")).unwrap();
        std::fs::create_dir_all(work.join("empty")).unwrap();
        std::fs::write(work.join("docs/a.txt"), "a").unwrap();
        std::fs::write(work.join("docs/deep/-C n\nl"), "odd").unwrap();
        std::fs::write(work.join("top.txt"), "top").unwrap();
        bsdtar(
            &work,
            &["-czf", "../pack.tar.gz", "docs", "top.txt", "empty"],
        );
        dir.join("pack.tar.gz")
    }

    #[test]
    fn picked_files_and_folders_copy_out_whole_as_plain_files_and_folders() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let archive = pack(t.path());
        let entries = listed(&archive);
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let picked = ["docs", "top.txt", "empty"].map(PathBuf::from);
        let m = Meter::default();
        let got = copy_tree_out(&archive, &entries, &picked, &into, None, &m).expect("copied");
        assert_eq!(got, ["docs", "top.txt", "empty"].map(|n| into.join(n)));
        let read = |p: &str| std::fs::read_to_string(into.join(p)).unwrap();
        assert_eq!(read("docs/a.txt"), "a");
        assert_eq!(read("docs/deep/-C n\nl"), "odd");
        assert_eq!(read("top.txt"), "top");
        assert!(into.join("empty").is_dir());
        let mode = |p: &str| {
            std::fs::metadata(into.join(p))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode("top.txt"), 0o644);
        assert_eq!(mode("docs/deep") & 0o700, 0o700);
        let s = m.snapshot();
        assert_eq!(
            (s.items, s.bytes),
            (6, 7),
            "three folders and three files, seven bytes"
        );
    }

    /// Runs the umask test again in a process of its own under each umask, which is process-wide.
    #[test]
    fn a_copy_out_keeps_each_entrys_listed_date_and_its_mode_under_the_umask() {
        const NAME: &str =
            "archive::tests::a_copy_out_keeps_each_entrys_listed_date_and_its_mode_under_the_umask";
        if let Ok(umask) = std::env::var("COPY_OUT_UMASK") {
            let umask = u32::from_str_radix(&umask, 8).unwrap();
            // SAFETY: umask has no preconditions; this process runs this test alone.
            unsafe { libc::umask(umask) };
            return copies_out_dated_under(umask);
        }
        for umask in ["022", "077"] {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME, "--quiet"])
                .env("COPY_OUT_UMASK", umask)
                .status()
                .unwrap();
            assert!(status.success(), "passes under umask {umask}");
        }
    }

    #[test]
    fn a_copy_out_of_an_entry_dated_before_1970_keeps_the_date() {
        use std::os::unix::fs::MetadataExt;
        let file = tempfile::tempfile().unwrap();
        for secs in [-300_000_000, 0, 300_000_000] {
            let e = Entry {
                path: "old.txt".into(),
                kind: Kind::File,
                size: 0,
                modified: Some(secs),
                mode: 0o644,
                crc: None,
            };
            set_listed_time(&file, &e);
            assert_eq!(file.metadata().unwrap().mtime(), secs);
        }
    }

    #[test]
    fn an_entry_a_year_back_lists_and_copies_with_its_seconds() {
        use std::os::unix::fs::MetadataExt;
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let old = (now() - 400 * 24 * 60 * 60) | 1;
        let f = std::fs::File::create(work.join("old.txt")).unwrap();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(old as u64);
        f.set_times(std::fs::FileTimes::new().set_modified(at))
            .unwrap();
        for name in ["old.zip", "old.tar.gz"] {
            bsdtar(&work, &["-a", "-cf", &format!("../{name}"), "old.txt"]);
            let archive = t.path().join(name);
            let (tx, rx) = std::sync::mpsc::channel();
            let tx = Mutex::new(tx);
            let l = Listings::waking(move || {
                let _ = tx.lock().unwrap().send(());
            });
            runs();
            let entries = l.entries(&archive).expect("listed");
            assert_eq!(runs().len(), 1, "{name} lists in one bsdtar run");
            let entries = match name.ends_with(".zip") {
                true => entries,
                false => {
                    let day = entries[0].modified.expect("a date");
                    assert_eq!(day % 60, 0, "the tar lists -tv's date at once");
                    rx.recv_timeout(std::time::Duration::from_secs(60))
                        .expect("the seconds land");
                    assert_eq!(l.take_timed(), std::slice::from_ref(&archive));
                    l.entries(&archive).expect("listed")
                }
            };
            assert_eq!(entries[0].modified, Some(old), "{name} lists the second");
            let into = tempfile::tempdir().unwrap();
            let got = copy_out((&archive, None), &entries[0], into.path()).expect("copied");
            let copied = std::fs::metadata(&got).unwrap().mtime();
            assert_eq!(copied, old, "{name}'s copy keeps the second");
            bsdtar(into.path(), &["-xf", archive.to_str().unwrap()]);
            let extracted = std::fs::metadata(into.path().join("old.txt")).unwrap();
            assert_eq!(
                extracted.mtime(),
                old,
                "{name} extracts with the same second"
            );
        }
    }

    #[test]
    fn a_compressed_tar_entry_with_a_non_ascii_name_gets_its_seconds() {
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let old = (now() - 400 * 24 * 60 * 60) | 1;
        let name = "ä ñ€\u{1f600}.txt";
        let f = std::fs::File::create(work.join(name)).unwrap();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(old as u64);
        f.set_times(std::fs::FileTimes::new().set_modified(at))
            .unwrap();
        bsdtar(&work, &["-czf", "../old.tar.gz", name]);
        let archive = t.path().join("old.tar.gz");
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let l = Listings::waking(move || {
            let _ = tx.lock().unwrap().send(());
        });
        assert_eq!(
            l.entries(&archive).expect("listed")[0].path,
            Path::new(name)
        );
        rx.recv_timeout(std::time::Duration::from_secs(60))
            .expect("the seconds land");
        let entries = l.entries(&archive).expect("listed");
        assert_eq!(
            entries[0].modified,
            Some(old),
            "the name matched its mtree line"
        );
    }

    #[test]
    fn a_big_plain_tar_lists_in_one_bsdtar_run_and_starts_no_times_pass() {
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join("big.bin"), vec![1u8; 32 << 20]).unwrap();
        std::fs::write(work.join("a.txt"), "a").unwrap();
        bsdtar(&work, &["-cf", "../big.tar", "big.bin", "a.txt"]);
        let archive = t.path().join("big.tar");
        let l = Listings::waking(|| {});
        runs();
        assert_eq!(l.entries(&archive).expect("listed").len(), 2);
        assert_eq!(runs().len(), 1, "one bsdtar -tv run");
        let inner = l.0.lock().unwrap();
        assert!(inner.timing.is_none() && inner.untimed.is_empty());
    }

    #[test]
    fn the_tar_check_reads_nothing_once_cancelled() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        bsdtar(t.path(), &["-czf", "real.tar.gz", "a.txt"]);
        let real = t.path().join("real.tar.gz");
        assert!(tar_inside(&real, &Meter::default()));
        let cancelled = Meter::default();
        cancelled.cancel();
        assert!(
            !tar_inside(&real, &cancelled),
            "a cancelled check reads nothing"
        );
    }

    #[test]
    fn an_mtree_text_never_reaches_the_mtree_pass() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        let text = t.path().join("text.tar");
        std::fs::write(&text, "#mtree\n./a.txt type=file contents=/dev/zero\n").unwrap();
        bsdtar(
            t.path(),
            &["--format=mtree", "-czf", "text.tar.gz", "a.txt"],
        );
        bsdtar(t.path(), &["-czf", "real.tar.gz", "a.txt"]);
        let (gz_text, real) = (t.path().join("text.tar.gz"), t.path().join("real.tar.gz"));
        runs();
        assert!(!compressed(&text), "plain mtree text is no compressed tar");
        assert_eq!(seconds(&text, &Meter::default()), None);
        assert!(compressed(&gz_text) && !tar_inside(&gz_text, &Meter::default()));
        assert_eq!(seconds(&gz_text, &Meter::default()), None);
        assert!(!runs().iter().any(|a| mtree_pass(a)), "no mtree pass ran");
        let times = seconds(&real, &Meter::default()).expect("a tar.gz's seconds");
        assert_eq!(times.len(), 1);
        assert!(
            runs().iter().any(|a| mtree_pass(a)),
            "a real tar.gz takes the pass"
        );
    }

    #[test]
    fn a_ustar_header_holds_its_magic_and_checksum() {
        let mut block = [0u8; 512];
        block[..5].copy_from_slice(b"a.txt");
        block[257..263].copy_from_slice(b"ustar\0");
        let sum: u32 = block.iter().map(|&b| u32::from(b)).sum::<u32>() + 8 * u32::from(b' ');
        block[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        assert!(ustar_header(&block));
        block[0] = b'b';
        assert!(!ustar_header(&block), "a wrong checksum");
        block[148..155].copy_from_slice(format!("{:06o}\0", sum + 1).as_bytes());
        block[257] = b'x';
        assert!(!ustar_header(&block), "no magic");
    }

    #[test]
    fn a_zip_time_reads_its_unix_field_else_its_dos_time() {
        let dos = |y: u64, mo: u64, d: u64, h: u64, mi: u64, s: u64| {
            (((y - 1980) << 9 | mo << 5 | d) << 16) | h << 11 | mi << 5 | (s / 2)
        };
        let record = |extra: &'static [u8]| ZipRecord {
            at: 0,
            flags: 0,
            method: 0,
            unix_mode: None,
            dos: dos(2020, 1, 2, 3, 4, 5),
            crc: 0,
            packed: 0,
            size: 0,
            offset: 0,
            name: b"a",
            extra,
        };
        let local = local_time(2020, 0, 2, (3, 4, 4));
        assert_eq!(
            zip_time(&record(b"")),
            local,
            "MS-DOS time is to two seconds"
        );
        let ut = b"UT\x05\x00\x01\x45\x5e\x0d\x5e";
        assert_eq!(zip_time(&record(ut)), Some(0x5e0d_5e45));
        let mut ntfs = b"\x0a\x00\x20\x00\0\0\0\0\x01\x00\x18\x00".to_vec();
        let ticks: u64 = (1_577_930_645 + 11_644_473_600) * 10_000_000 + 1234;
        ntfs.extend(ticks.to_le_bytes());
        ntfs.extend([0; 16]);
        let ntfs: &'static [u8] = ntfs.leak();
        assert_eq!(zip_time(&record(ntfs)), Some(1_577_930_645));
        assert_eq!(
            zip_time(&record(b"UT\x09\x00\x01")),
            local,
            "a short field reads nothing"
        );
    }

    /// A stored zip of `f.txt` ("hi") dated 2001-02-03 04:05:06 in MS-DOS time, both of its
    /// records carrying `extra`.
    fn zip_with_extra(extra: &[u8]) -> Vec<u8> {
        let data = b"hi";
        let crc = !data.iter().fold(!0u32, |mut c, &b| {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg());
            }
            c
        });
        let (time, date) = (4u16 << 11 | 5 << 5 | 3, 21u16 << 9 | 2 << 5 | 3);
        let name = b"f.txt";
        let common = |z: &mut Vec<u8>| {
            for v in [20u16, 0, 0, time, date] {
                z.extend(v.to_le_bytes());
            }
            for v in [crc, data.len() as u32, data.len() as u32] {
                z.extend(v.to_le_bytes());
            }
            z.extend((name.len() as u16).to_le_bytes());
            z.extend((extra.len() as u16).to_le_bytes());
        };
        let mut z = 0x0403_4b50u32.to_le_bytes().to_vec();
        common(&mut z);
        z.extend(name);
        z.extend(extra);
        z.extend(data);
        let dir_at = z.len() as u32;
        z.extend(0x0201_4b50u32.to_le_bytes());
        z.extend(0x031eu16.to_le_bytes());
        common(&mut z);
        z.extend([0; 6]);
        z.extend((0o100644u32 << 16).to_le_bytes());
        z.extend(0u32.to_le_bytes());
        z.extend(name);
        z.extend(extra);
        let dir_len = z.len() as u32 - dir_at;
        z.extend(0x0605_4b50u32.to_le_bytes());
        z.extend([0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend(dir_len.to_le_bytes());
        z.extend(dir_at.to_le_bytes());
        z.extend([0, 0]);
        z
    }

    #[test]
    fn a_zip_lists_and_copies_out_the_time_bsdtar_extracts_whatever_fields_it_carries() {
        use std::os::unix::fs::MetadataExt;
        let (a, b) = (1_577_930_645u32, 1_600_000_000u32);
        let field = |id: u16, data: &[u8]| {
            let mut f = id.to_le_bytes().to_vec();
            f.extend((data.len() as u16).to_le_bytes());
            f.extend(data);
            f
        };
        let ntfs = |t: u32| {
            let ticks = (u64::from(t) + 11_644_473_600) * 10_000_000;
            let mut d = vec![0, 0, 0, 0, 1, 0, 24, 0];
            (0..3).for_each(|_| d.extend(ticks.to_le_bytes()));
            field(0x000a, &d)
        };
        let ut = |t: u32| field(0x5455, &[&[1][..], &t.to_le_bytes()].concat());
        let unix = |id, t: u32| field(id, &[t.to_le_bytes(), t.to_le_bytes(), [0; 4]].concat());
        let cases = [
            ("no field", vec![]),
            ("NTFS", ntfs(a)),
            ("PKWARE", unix(0x000d, a)),
            ("Info-ZIP Unix", unix(0x5855, a)),
            ("NTFS then UT", [ntfs(a), ut(b)].concat()),
            ("UT then NTFS", [ut(a), ntfs(b)].concat()),
            ("NTFS then PKWARE", [ntfs(a), unix(0x000d, b)].concat()),
            ("PKWARE then UT", [unix(0x000d, a), ut(b)].concat()),
            ("UT then Info-ZIP Unix", [ut(a), unix(0x5855, b)].concat()),
        ];
        for (what, extra) in cases {
            let t = tempfile::tempdir().unwrap();
            let archive = t.path().join("f.zip");
            std::fs::write(&archive, zip_with_extra(&extra)).unwrap();
            let into = t.path().join("x");
            std::fs::create_dir(&into).unwrap();
            bsdtar(&into, &["-xf", archive.to_str().unwrap()]);
            let want = std::fs::metadata(into.join("f.txt")).unwrap().mtime();
            let l = Listings::waking(|| {});
            let entries = l.entries(&archive).expect("listed");
            assert_eq!(entries[0].modified, Some(want), "{what}: listed");
            let out = tempfile::tempdir().unwrap();
            let got = copy_out((&archive, None), &entries[0], out.path()).expect("copied");
            let copied = std::fs::metadata(&got).unwrap().mtime();
            assert_eq!(copied, want, "{what}: copied out");
        }
    }

    #[test]
    fn an_mtree_line_gives_its_name_and_seconds() {
        assert_eq!(
            mtree_line(b"./d/sp\\040ace\\134tb time=1577930645.250000000 type=file"),
            Some((b"./d/sp ace\\tb".to_vec(), 1_577_930_645))
        );
        assert_eq!(mtree_line(b"#mtree"), None);
        assert_eq!(mtree_line(b"/set type=file"), None);
        assert_eq!(mtree_line(b"./a type=file"), None);
    }

    fn copies_out_dated_under(umask: u32) {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir_all(work.join("d/inner")).unwrap();
        let files = [
            ("d/run.sh", 0o755),
            ("d/inner/locked.txt", 0o444),
            ("shared.txt", 0o666),
        ];
        let day_ago = now() - 24 * 60 * 60;
        let at = |secs: i64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64);
        let date = |p: &str, secs: i64| {
            let f = std::fs::File::open(work.join(p)).unwrap();
            f.set_times(std::fs::FileTimes::new().set_modified(at(secs)))
                .unwrap();
        };
        for (name, mode) in files {
            std::fs::write(work.join(name), name).unwrap();
            date(name, day_ago);
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(work.join(name), mode).unwrap();
        }
        date("d/inner", day_ago - 3600);
        date("d", day_ago - 7200);
        std::fs::set_permissions(work.join("d"), std::fs::Permissions::from_mode(0o750)).unwrap();
        bsdtar(
            &work,
            &["-cf", "../dated.zip", "--format", "zip", "d", "shared.txt"],
        );
        let archive = t.path().join("dated.zip");
        let entries = listed(&archive);
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let picked = ["d", "shared.txt"].map(PathBuf::from);
        copy_tree_out(&archive, &entries, &picked, &into, None, &Meter::default()).expect("copied");
        let listed_at = |p: &str| {
            let e = entries.iter().find(|e| e.path == Path::new(p)).unwrap();
            e.modified.unwrap()
        };
        for p in [
            "d",
            "d/inner",
            "d/run.sh",
            "d/inner/locked.txt",
            "shared.txt",
        ] {
            let meta = std::fs::metadata(into.join(p)).unwrap();
            assert_eq!(meta.mtime(), listed_at(p), "{p} keeps its listed date");
        }
        assert_eq!(listed_at("d/run.sh"), day_ago, "a date lists to the second");
        let mode = |p: &str| std::fs::metadata(into.join(p)).unwrap().mode() & 0o777;
        let want: [(&str, u32); 4] = match umask {
            0o022 => [
                ("d/run.sh", 0o755),
                ("d/inner/locked.txt", 0o444),
                ("shared.txt", 0o644),
                ("d", 0o750),
            ],
            _ => [
                ("d/run.sh", 0o700),
                ("d/inner/locked.txt", 0o400),
                ("shared.txt", 0o600),
                ("d", 0o700),
            ],
        };
        for (p, want) in want {
            assert_eq!(mode(p), want, "{p} under umask {umask:o}");
        }
    }

    #[test]
    fn a_tree_copies_out_in_archive_order_across_batches_each_file_with_its_own_bytes() {
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("work");
        std::fs::create_dir_all(work.join("a")).unwrap();
        std::fs::create_dir_all(work.join("b")).unwrap();
        // The archive interleaves the folders, and some files are empty.
        let mut names = Vec::new();
        for i in 0..BATCH_FILES + 5 {
            let name = format!("{}/{i}", ["a", "b"][i % 2]);
            std::fs::write(work.join(&name), format!("{i}-").repeat(i % 4)).unwrap();
            names.push(name);
        }
        let mut args = vec!["-czf", "../p.tar.gz"];
        args.extend(names.iter().map(String::as_str));
        bsdtar(&work, &args);
        let archive = t.path().join("p.tar.gz");
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let picked = ["a", "b"].map(PathBuf::from);
        let m = Meter::default();
        copy_tree_out(&archive, &listed(&archive), &picked, &into, None, &m).expect("copied");
        for (i, name) in names.iter().enumerate() {
            let got = std::fs::read_to_string(into.join(name)).unwrap();
            assert_eq!(got, format!("{i}-").repeat(i % 4), "{name}");
        }
        assert_eq!(m.snapshot().items, 2 + names.len() as u64);
    }

    #[test]
    fn a_batch_whose_bytes_fall_short_of_the_listing_leaves_none_of_its_files() {
        let t = tempfile::tempdir().unwrap();
        let archive = pack(t.path());
        let mut entries = listed(&archive);
        let a = (entries.iter_mut()).find(|e| e.path == Path::new("docs/a.txt"));
        a.expect("listed").size += 1;
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let picked = [PathBuf::from("docs")];
        assert_eq!(
            copy_tree_out(&archive, &entries, &picked, &into, None, &Meter::default()),
            Err("it holds less than its listing says.".into())
        );
        assert!(!into.join("docs/a.txt").exists() && !into.join("docs/deep/-C n\nl").exists());
    }

    #[test]
    fn a_copy_out_takes_the_first_of_a_name_listed_twice_and_no_file_under_a_folder() {
        let t = tempfile::tempdir().unwrap();
        let (one, two) = (t.path().join("one"), t.path().join("two"));
        std::fs::create_dir_all(one.join("d/b")).unwrap();
        std::fs::create_dir_all(two.join("d")).unwrap();
        std::fs::write(one.join("d/a"), "first").unwrap();
        std::fs::write(two.join("d/a"), "second!").unwrap();
        std::fs::write(one.join("d/b/y"), "below").unwrap();
        std::fs::write(two.join("d/b"), "file b").unwrap();
        std::fs::write(two.join("d/c"), "after").unwrap();
        let tar = t.path().join("t.tar");
        bsdtar(&one, &["-cf", tar.to_str().unwrap(), "d"]);
        // An updated file appended, then a new one: the batch holding `d/a` ends past the copy.
        bsdtar(&two, &["-rf", tar.to_str().unwrap(), "d/a", "d/b"]);
        bsdtar(&two, &["-rf", tar.to_str().unwrap(), "d/c"]);
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let picked = [PathBuf::from("d")];
        copy_tree_out(&tar, &listed(&tar), &picked, &into, None, &Meter::default())
            .expect("copied");
        let read = |p: &str| std::fs::read_to_string(into.join(p)).unwrap();
        assert_eq!(read("d/a"), "first");
        assert_eq!(read("d/b/y"), "below");
        assert_eq!(read("d/c"), "after");
    }

    #[test]
    fn a_copy_out_takes_the_first_of_x_and_dot_slash_x() {
        let t = tempfile::tempdir().unwrap();
        let (one, two) = (t.path().join("one"), t.path().join("two"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        std::fs::write(one.join("x"), "plain").unwrap();
        std::fs::write(two.join("x"), "dotted!").unwrap();
        std::fs::write(two.join("z"), "last").unwrap();
        let tar = t.path().join("t.tar");
        bsdtar(&one, &["-cf", tar.to_str().unwrap(), "x"]);
        bsdtar(&two, &["-rf", tar.to_str().unwrap(), "./x", "z"]);
        let entries = listed(&tar);
        let xs = entries.iter().filter(|e| e.path == Path::new("x")).count();
        assert_eq!(xs, 2, "both list as x");
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let picked = ["x", "z"].map(PathBuf::from);
        copy_tree_out(&tar, &entries, &picked, &into, None, &Meter::default()).expect("copied");
        assert_eq!(std::fs::read_to_string(into.join("x")).unwrap(), "plain");
        assert_eq!(std::fs::read_to_string(into.join("z")).unwrap(), "last");
    }

    #[test]
    fn a_copy_out_of_an_unlisted_entry_too_large_or_lying_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let archive = pack(t.path());
        let entries = listed(&archive);
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let m = Meter::default();
        let copy = |entries: &[Entry], picked: &str| {
            copy_tree_out(&archive, entries, &[PathBuf::from(picked)], &into, None, &m)
        };
        assert_eq!(
            copy(&entries, "gone"),
            Err("it no longer holds gone.".into())
        );
        let huge = [entry("top.txt", Kind::File, u64::MAX / 2)];
        assert!(copy(&huge, "top.txt").unwrap_err().starts_with("it takes "));
        let short = [entry("top.txt", Kind::File, 2)];
        assert_eq!(
            copy(&short, "top.txt"),
            Err("it holds more than its listing says.".into())
        );
        assert!(
            !into.join("top.txt").exists(),
            "a refused copy leaves nothing"
        );
        m.cancel();
        assert!(copy(&entries, "docs").is_err(), "a cancelled copy stops");
        assert!(!into.join("docs/a.txt").exists());
    }

    /// Runs `job` to its end, returning its events.
    fn job_events(mut job: ArchiveJob, woke: std::sync::mpsc::Receiver<()>) -> Vec<ArchiveEvent> {
        let mut events = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(std::time::Duration::from_secs(30))
                .expect("a wake");
            events.extend(job.poll());
        }
        events
    }

    /// The wake a job sends, and where it lands.
    fn waker() -> (impl Fn() + Send + 'static, std::sync::mpsc::Receiver<()>) {
        let (wtx, woke) = std::sync::mpsc::channel();
        (
            move || {
                let _ = wtx.send(());
            },
            woke,
        )
    }

    /// Waits until `path` is gone.
    fn until_gone(path: &Path) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while path.exists() {
            assert!(std::time::Instant::now() < end, "{} goes", path.display());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_copy_job_lands_each_picked_copy_in_its_private_scratch_folder() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("archives");
        let archive = pack(t.path());
        let entries = Arc::new(listed(&archive));
        let picked = ["top.txt", "docs"].map(PathBuf::from).to_vec();
        let scratch = Scratch::new_in(&base, &Store::Cache).unwrap();
        let dir = scratch.path().to_path_buf();
        let (wake, woke) = waker();
        let job = copy_job(
            (archive.clone(), None),
            entries.clone(),
            picked,
            (scratch.clone(), None),
            None,
            wake,
        );
        let landed: Vec<PathBuf> = (job_events(job, woke).into_iter())
            .filter_map(|ev| match ev {
                ArchiveEvent::Landed { into, .. } => Some(into),
                ArchiveEvent::Failed { text, .. } => panic!("{text}"),
                ArchiveEvent::Left { .. }
                | ArchiveEvent::Unread { .. }
                | ArchiveEvent::Unflushed { .. }
                | ArchiveEvent::Locked { .. }
                | ArchiveEvent::Unkept { .. }
                | ArchiveEvent::Finished => None,
            })
            .collect();
        let [top, docs] = &landed[..] else {
            panic!("{landed:?}")
        };
        assert_eq!((top.parent(), docs.parent()), (Some(&*dir), Some(&*dir)));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&base)), (0o700, 0o700));
        assert_eq!(std::fs::read_to_string(docs.join("a.txt")).unwrap(), "a");

        let failed = Scratch::new_in(&base, &Store::Cache).unwrap();
        let (wake, woke) = waker();
        let gone = vec![PathBuf::from("gone")];
        let job = copy_job((archive, None), entries, gone, (failed, None), None, wake);
        let events = job_events(job, woke);
        assert!(
            matches!(&events[..], [ArchiveEvent::Failed { text, .. }, ArchiveEvent::Finished]
                if text == "it no longer holds gone."),
            "{events:?}"
        );
        assert!(top.exists(), "the first copies stay while held");
    }

    /// `big.tar.gz` in `dir`, holding `big`: `size` zero bytes.
    fn big_pack(dir: &Path, size: usize) -> PathBuf {
        let work = dir.join("big-work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("big"), vec![0u8; size]).unwrap();
        bsdtar(&work, &["-czf", "../big.tar.gz", "big"]);
        std::fs::remove_file(work.join("big")).unwrap();
        dir.join("big.tar.gz")
    }

    #[test]
    fn a_copy_out_paused_mid_file_stops_writing_and_a_cancel_then_leaves_nothing() {
        use std::time::Duration;
        let t = tempfile::tempdir().unwrap();
        let archive = big_pack(t.path(), 64 << 20);
        let entries = listed(&archive);
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let m = Arc::new(Meter::default());
        m.set_paused(true);
        let copy = {
            let (m, into) = (m.clone(), into.clone());
            std::thread::spawn(move || {
                let picked = [PathBuf::from("big")];
                copy_tree_out(&archive, &entries, &picked, &into, None, &m)
            })
        };
        let size = || std::fs::metadata(into.join("big")).map_or(0, |m| m.len());
        std::thread::sleep(Duration::from_millis(300));
        let held = size();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(size(), held, "nothing is written while paused");
        assert!(held < 64 << 20, "the file is not out yet");
        m.cancel();
        assert_eq!(
            copy.join().unwrap(),
            Err("the operation was cancelled.".into())
        );
        assert!(!into.join("big").exists(), "the part written is removed");
    }

    #[test]
    fn a_copy_job_cancelled_during_its_last_file_lands_nothing() {
        let t = tempfile::tempdir().unwrap();
        let archive = big_pack(t.path(), 64 << 20);
        let entries = Arc::new(listed(&archive));
        let scratch = Scratch::new_in(&t.path().join("archives"), &Store::Cache).unwrap();
        let dir = scratch.path().to_path_buf();
        let picked = vec![PathBuf::from("big")];
        let (wake, woke) = waker();
        let job = copy_job(
            (archive, None),
            entries,
            picked,
            (scratch, None),
            None,
            wake,
        );
        job.meter().set_paused(true);
        for _ in 0..2000 {
            if dir.join("big").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(dir.join("big").exists(), "the file is being written");
        job.meter().cancel();
        let events = job_events(job, woke);
        assert!(
            matches!(&events[..], [ArchiveEvent::Finished]),
            "{events:?}"
        );
        until_gone(&dir);
    }

    #[test]
    fn a_scratch_folder_stays_while_any_holder_holds_it_and_goes_with_the_last() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("archives");
        let owner = Scratch::new_in(&base, &Store::Cache).unwrap();
        let dir = owner.path().to_path_buf();
        assert!(dir.file_name().unwrap().as_bytes().starts_with(b"copy-"));
        std::fs::create_dir(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs/a.txt"), "a").unwrap();
        // A hold opens the folder again, as a put in another process does.
        let reader = Scratch::hold_in(&base, &dir.join("docs/a.txt")).expect("held");
        assert_eq!(reader.path(), dir);
        let clone = owner.clone();
        drop(owner);
        drop(clone);
        assert!(dir.join("docs/a.txt").exists(), "the reader still holds it");
        drop(reader);
        assert!(
            !dir.exists(),
            "the last holder's drop takes it away at once"
        );
        until_gone(&base.join(format!("{}.gone", dir.file_name().unwrap().display())));
        assert!(
            Scratch::hold_in(&base, &dir.join("docs")).is_none(),
            "a folder that went is not held again"
        );
    }

    #[test]
    fn a_handed_over_scratch_folder_outlives_its_holders_and_goes_with_the_day_old_sweep() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("archives");
        let owner = Scratch::new_in(&base, &Store::Cache).unwrap();
        let dir = owner.path().to_path_buf();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        wrote::finish(&dir).unwrap();
        let reader = Scratch::hold_in(&base, &dir.join("a.txt")).expect("held");
        let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        std::fs::File::open(&dir)
            .unwrap()
            .set_modified(day_ago)
            .unwrap();
        owner.hand_over();
        drop(reader);
        assert!(dir.join("a.txt").exists(), "no holder removes it");
        sweep_scratch(&base, 3600).unwrap();
        assert!(
            dir.exists(),
            "its age counts from the hand-over, not its last copy"
        );
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        std::fs::File::open(&dir)
            .unwrap()
            .set_modified(hour_ago)
            .unwrap();
        sweep_scratch(&base, 3600).unwrap();
        assert!(dir.exists(), "nor does the sweep of folders nobody holds");
        std::fs::File::open(&dir)
            .unwrap()
            .set_modified(day_ago)
            .unwrap();
        sweep_scratch(&base, 3600).unwrap();
        assert!(!dir.exists(), "the age sweep takes it");
    }

    #[test]
    fn every_way_out_of_an_archive_records_its_copies_for_the_sweep() {
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let base = t.path().join("archives");
        let archive = pack(t.path());
        let entries = Arc::new(listed(&archive));
        let top = (entries.iter())
            .find(|e| e.path == Path::new("top.txt"))
            .unwrap();
        let opened = scratch_in(&base, 3600, &Store::Cache).unwrap();
        copy_out((&archive, None), top, &opened).unwrap();
        let dragged = Scratch::new_in(&base, &Store::Cache).unwrap();
        let dir = dragged.path().to_path_buf();
        let picked = ["top.txt", "docs"].map(PathBuf::from).to_vec();
        let (wake, woke) = waker();
        let to = (dragged.clone(), None);
        job_events(
            copy_job((archive, None), entries, picked, to, None, wake),
            woke,
        );
        dragged.hand_over();
        assert!(dir.join("docs/a.txt").exists());
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        for d in [&opened, &dir] {
            std::fs::File::open(d).unwrap().set_modified(old).unwrap();
        }
        sweep_scratch(&base, 3600).unwrap();
        let left: Vec<_> = std::fs::read_dir(&base).unwrap().flatten().collect();
        assert!(left.is_empty(), "folders and records go: {left:?}");
        assert!(!t.path().join("Trash/files").exists(), "nothing is binned");
    }

    #[test]
    fn only_a_held_scratch_folder_is_held_and_a_sweep_leaves_held_folders() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("archives");
        let opened = scratch_in(&base, 3600, &Store::Cache).unwrap();
        assert!(
            Scratch::hold_in(&base, &opened.join("f")).is_none(),
            "a file opened in a program is no held copy"
        );
        assert!(Scratch::hold_in(&base, t.path()).is_none());
        let held = Scratch::new_in(&base, &Store::Cache).unwrap();
        let dir = held.path().to_path_buf();
        let crashed = make_scratch(&base, "copy-XXXXXX", &Store::Cache).unwrap();
        let fresh = make_scratch(&base, "copy-XXXXXX", &Store::Cache).unwrap();
        let removing = make_scratch(&base, "copy-XXXXXX", &Store::Cache).unwrap();
        let left = PathBuf::from(format!("{}.gone", removing.display()));
        std::fs::rename(&removing, &left).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        for d in [&dir, &crashed] {
            std::fs::File::open(d).unwrap().set_modified(old).unwrap();
        }
        sweep_scratch(&base, 3600).unwrap();
        assert!(dir.exists(), "a held folder stays");
        assert!(!crashed.exists(), "one whose holders died goes");
        assert!(fresh.exists(), "one being made is left to be locked");
        assert!(!left.exists(), "one a removal left goes at once");
    }

    #[test]
    fn a_copy_out_plans_one_step_per_name_and_refuses_a_path_too_long_up_front() {
        let chain = |first: char, depth: usize| {
            let mut p = String::from(first);
            p.push_str(&"/a".repeat(depth));
            p
        };
        let firsts: Vec<char> = ('b'..='z').collect();
        let entries: Vec<Entry> = (firsts.iter())
            .map(|&c| entry(&chain(c, 1000), Kind::File, 1))
            .collect();
        let picked: Vec<PathBuf> = firsts
            .iter()
            .map(|c| PathBuf::from(c.to_string()))
            .collect();
        let plan =
            tree_plan(&entries, &picked, 4000, MAX_ENTRIES, &Meter::default()).expect("planned");
        assert_eq!(
            plan.nodes.len(),
            firsts.len() * 1001 + 1,
            "each step of each chain once, and the folder itself"
        );
        // 64 KB names, where a plan holding each step's whole path would take 1 GB per entry.
        let long: Vec<Entry> = (firsts.iter())
            .map(|&c| entry(&chain(c, 32_000), Kind::File, 1))
            .collect();
        let into = tempfile::tempdir().unwrap();
        let started = std::time::Instant::now();
        let refused = copy_tree_out(
            Path::new("/nowhere.tar"),
            &long,
            &picked,
            into.path(),
            None,
            &Meter::default(),
        );
        assert_eq!(refused, Err("it holds a path too long to copy out.".into()));
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        assert_eq!(std::fs::read_dir(into.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_copy_out_plan_stops_at_the_entry_limit() {
        let deep = "/a".repeat(1990);
        let mut entries: Vec<Entry> = (0..600)
            .map(|i| entry(&format!("Photos/{i}{deep}/f"), Kind::File, 0))
            .collect();
        // Refused for its length too, so only a stop at the limit says too many.
        entries.push(entry(
            &format!("Photos/{}", "b".repeat(4001)),
            Kind::File,
            0,
        ));
        let picked = [PathBuf::from("Photos")];
        let plan = |n, most| tree_plan(&entries[..n], &picked, 4000, most, &Meter::default());
        // Photos, 0, 1,990 folders and f.
        assert_eq!(plan(1, 1993).map(|p| p.nodes.len()), Ok(1994));
        assert_eq!(
            plan(1, 1992).map(|p| p.nodes.len()),
            Err("it holds more than 1992 items.".into())
        );
        assert_eq!(
            plan(601, 1000).map(|p| p.nodes.len()),
            Err("it holds more than 1000 items.".into())
        );
    }

    #[test]
    fn a_name_first_listed_as_a_file_copies_out_as_that_file_as_the_folder_shows_it() {
        let t = tempfile::tempdir().unwrap();
        let (one, two) = (t.path().join("one"), t.path().join("two"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(two.join("docs")).unwrap();
        std::fs::write(one.join("docs"), "a file").unwrap();
        std::fs::write(two.join("docs/x"), "below").unwrap();
        let tar = t.path().join("t.tar");
        bsdtar(&one, &["-cf", tar.to_str().unwrap(), "docs"]);
        bsdtar(&two, &["-rf", tar.to_str().unwrap(), "docs/x"]);
        let entries = listed(&tar);
        let shown = children(&entries, Path::new(""));
        assert_eq!(shown[0].kind, Kind::File, "{shown:?}");
        let into = t.path().join("into");
        std::fs::create_dir(&into).unwrap();
        let picked = [PathBuf::from("docs")];
        copy_tree_out(&tar, &entries, &picked, &into, None, &Meter::default()).expect("copied");
        assert_eq!(
            std::fs::read_to_string(into.join("docs")).unwrap(),
            "a file"
        );
    }

    #[test]
    fn a_copy_out_going_on_to_a_folder_on_its_own_file_system_must_fit_there_twice() {
        let t = tempfile::tempdir().unwrap();
        let archive = pack(t.path());
        let (into, dest) = (t.path().join("into"), t.path().join("dest"));
        std::fs::create_dir(&into).unwrap();
        std::fs::create_dir(&dest).unwrap();
        let share = extract::Limits::of(&into).bytes;
        let sized = [entry("top.txt", Kind::File, share / 10 * 6)];
        let picked = [PathBuf::from("top.txt")];
        let m = Meter::default();
        assert_eq!(
            copy_tree_out(&archive, &sized, &picked, &into, None, &m),
            Err("it holds less than its listing says.".into()),
            "alone it fits, and bsdtar runs"
        );
        let twice = copy_tree_out(&archive, &sized, &picked, &into, Some(&dest), &m);
        assert!(twice.unwrap_err().starts_with("it takes "), "refused unrun");
        let beside = dest.join("staged");
        std::fs::create_dir(&beside).unwrap();
        runs();
        let once = copy_tree_out(&archive, &sized, &picked, &beside, Some(&dest), &m);
        assert!(
            once.is_err() && !runs().is_empty(),
            "a put moves it on, so once fits"
        );
    }
}
