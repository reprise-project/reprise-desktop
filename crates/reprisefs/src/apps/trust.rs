//! The trust marker `user.reprise.trusted`: an HMAC of the file's filesystem id, inode and
//! contents under a per-user key (docs/security.md).
use hmac::{Hmac, KeyInit, Mac};
use reprisekit::tr;
use sha2::{Digest, Sha256};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub(crate) const TRUST_XATTR: &std::ffi::CStr = c"user.reprise.trusted";
const KEY_LEN: usize = 32;
/// HMAC-SHA256's output.
const MARKER_LEN: usize = 32;
type Key = [u8; KEY_LEN];

/// The largest file [`set_trusted`] and a copy's carried marker hash, in bytes. A launcher only
/// runs up to the smaller size [`read_trusted`] reads.
const TRUST_HASH_MAX: u64 = 128 << 20;

/// What the marker covers: `f_fsid`, inode and the contents' SHA-256. Not st_dev, which btrfs
/// subvolumes and NVMe or dm devices can change at each boot; f_fsid follows the UUID.
#[derive(Debug, PartialEq, Eq)]
struct Ident {
    fsid: libc::c_ulong,
    ino: u64,
    contents: [u8; 32],
}

fn mac(key: &Key, id: &Ident) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    m.update(format!("{:x}:{}:", id.fsid, id.ino).as_bytes());
    m.update(&id.contents);
    m
}

/// The regular file at `path` (followed through a symlink), open to read; the open does not
/// block on a FIFO.
fn open(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// The [`Ident`] of the open `file`, whose contents are read from the start without moving its
/// offset. Reads the whole file, which must be regular and at most [`TRUST_HASH_MAX`].
fn ident_fd(file: &std::fs::File) -> io::Result<Ident> {
    use std::os::unix::fs::FileExt;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if meta.len() > TRUST_HASH_MAX {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "too large to hash for trust",
        ));
    }
    let fsid = fsid(file)?;
    let mut hash = Sha256::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut at = 0;
    // One byte past the size it had tells a file that grows while it is read.
    while at <= meta.len() {
        let want = chunk.len().min((meta.len() + 1 - at) as usize);
        match file.read_at(&mut chunk[..want], at) {
            Ok(0) => break,
            Ok(n) => {
                hash.update(&chunk[..n]);
                at += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    if at > meta.len() {
        return Err(io::Error::other("grew while hashed for trust"));
    }
    Ok(Ident {
        fsid,
        ino: meta.ino(),
        contents: hash.finalize().into(),
    })
}

fn fsid(file: &std::fs::File) -> io::Result<libc::c_ulong> {
    // SAFETY: an all-zero statvfs is a valid value of a plain C struct.
    let mut buf: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the fd is open and `buf` is writable across the call.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), &mut buf) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buf.f_fsid)
}

/// An HMAC under the per-user key, in hex, of `what` this user notes in an attribute of the file or
/// folder `held` (`O_PATH` too), its filesystem id and its inode: another user cannot write such a
/// note, and it is not good for another file.
pub(crate) fn note_mac(held: &std::fs::File, what: &[u8]) -> io::Result<String> {
    let mut m = Hmac::<Sha256>::new_from_slice(&key()?).expect("HMAC takes any key length");
    // No trust marker starts like this: its first field is hexadecimal.
    m.update(format!("note:{:x}:{}:", fsid(held)?, held.metadata()?.ino()).as_bytes());
    m.update(what);
    let mac = m.finalize().into_bytes();
    Ok(mac.iter().map(|b| format!("{b:02x}")).collect())
}

fn value(key: &Key, id: &Ident) -> Vec<u8> {
    mac(key, id).finalize().into_bytes().to_vec()
}

fn verifies_with(key: &Key, value: &[u8], id: &Ident) -> bool {
    mac(key, id).verify_slice(value).is_ok()
}

/// `$XDG_STATE_HOME/reprise/trust.key`, else `~/.local/state/reprise/trust.key`.
#[cfg(not(test))]
fn key_path() -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise/trust.key"))
}

#[cfg(not(test))]
static KEY: std::sync::OnceLock<Key> = std::sync::OnceLock::new();

#[cfg(not(test))]
fn key() -> io::Result<Key> {
    if let Some(k) = KEY.get() {
        return Ok(*k);
    }
    let path = key_path().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home"))?;
    let k = load_or_create_key(&path)?;
    Ok(*KEY.get_or_init(|| k))
}

#[cfg(not(test))]
fn cached_key() -> Option<Key> {
    KEY.get().copied()
}

#[cfg(test)]
fn key() -> io::Result<Key> {
    Ok([7; KEY_LEN])
}

#[cfg(test)]
fn cached_key() -> Option<Key> {
    key().ok()
}

/// Reads the per-user key, which lives under home, into memory for [`read_trusted_cached`];
/// false when it does not read. Run it where a wait on home holds nothing back.
pub fn warm_key() -> bool {
    key().is_ok()
}

/// Whether [`warm_key`] has read the key.
pub fn key_cached() -> bool {
    cached_key().is_some()
}

/// The key was not read yet ([`warm_key`]).
#[derive(Debug, PartialEq, Eq)]
pub struct NoKey;

/// [`read_trusted`] with the key only once [`warm_key`] read it: Err before then, without a
/// read of the key under home.
pub fn read_trusted_cached(path: &Path) -> Result<Option<String>, NoKey> {
    Ok(read_trusted_with(&cached_key().ok_or(NoKey)?, path))
}

/// The key at `path`, made with fresh random bytes (mode 0600) when there is none. A key
/// another process lands first wins: the new one is written beside it and hard-linked in.
fn load_or_create_key(path: &Path) -> io::Result<Key> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    match read_key(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        r => return r,
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut k = [0u8; KEY_LEN];
    // SAFETY: `k` is writable for its length.
    let n = unsafe { libc::getrandom(k.as_mut_ptr().cast(), k.len(), 0) };
    if n != KEY_LEN as isize {
        return Err(io::Error::last_os_error());
    }
    // Threads of one process may make a key at once, so the name holds this one's own bytes too.
    let tag = u32::from_ne_bytes([k[0], k[1], k[2], k[3]]);
    let tmp = dir.join(format!(".trust.key.{}.{tag:08x}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let made = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&k)?;
        f.sync_all()?;
        std::fs::hard_link(&tmp, path)
    })();
    let _ = std::fs::remove_file(&tmp);
    match made {
        Ok(()) => Ok(k),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => read_key(path),
        Err(e) => Err(e),
    }
}

fn read_key(path: &Path) -> io::Result<Key> {
    let bytes = std::fs::read(path)?;
    bytes
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "trust.key is not 32 bytes"))
}

#[cfg(test)]
fn cpath(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path holds a NUL"))
}

/// Whether the file at `path` (followed through a symlink) carries a marker that verifies.
#[cfg(test)]
pub(crate) fn is_trusted(path: &Path) -> bool {
    key().is_ok_and(|k| is_trusted_with(&k, path))
}

#[cfg(test)]
fn is_trusted_with(key: &Key, path: &Path) -> bool {
    let Ok(file) = open(path) else {
        return false;
    };
    let Some(marker) = marker_of(&file) else {
        return false;
    };
    ident_fd(&file).is_ok_and(|id| verifies_with(key, &marker, &id))
}

/// The text of the `.desktop` file at `path` when the user allowed it to launch, read once and
/// the marker checked on the bytes returned. None for an untrusted file or one past 64 KiB.
pub fn read_trusted(path: &Path) -> Option<String> {
    read_trusted_with(&key().ok()?, path)
}

fn read_trusted_with(key: &Key, path: &Path) -> Option<String> {
    use std::io::Read;
    let file = open(path).ok()?;
    let marker = marker_of(&file)?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > super::DESKTOP_FILE_MAX {
        return None;
    }
    let mut bytes = Vec::new();
    (&file)
        .take(super::DESKTOP_FILE_MAX + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > super::DESKTOP_FILE_MAX {
        return None;
    }
    let id = Ident {
        fsid: fsid(&file).ok()?,
        ino: meta.ino(),
        contents: Sha256::digest(&bytes).into(),
    };
    if !verifies_with(key, &marker, &id) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Whether the file at `path`, whose marker [`read_trusted`] found wanting, still looks allowed
/// to launch: it carries a marker, or its owner's execute bit, as Allow Launching and a launcher's
/// copy leave it. Such a file was moved, restored or changed since, or marked under another key.
pub fn looks_allowed(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(file) = open(path) else {
        return false;
    };
    // SAFETY: the fd is open and the attribute name is NUL-terminated; a zero size asks only
    // for the value's length and writes nothing.
    let marked = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            TRUST_XATTR.as_ptr(),
            std::ptr::null_mut(),
            0,
        )
    } >= 0;
    marked
        || file
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o100 != 0)
}

/// The open `file`'s marker, None when it has none of the HMAC's length.
fn marker_of(file: &std::fs::File) -> Option<Vec<u8>> {
    let mut buf = [0u8; 64];
    // SAFETY: the fd is open, the attribute name is NUL-terminated and `buf` is writable for
    // its length, all live across the call.
    let n = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            TRUST_XATTR.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    let n = usize::try_from(n).ok().filter(|&n| n == MARKER_LEN)?;
    Some(buf[..n].to_vec())
}

/// Mark the file at `path` trusted as it is now; any later change to its contents drops it.
#[cfg(test)]
pub(crate) fn set_trusted(path: &Path) -> io::Result<()> {
    let file = open(path)?;
    mark(&file)
}

/// Allow the launcher this process just wrote as `bytes` through `file` to launch: the marker over
/// those bytes, then the owner's execute bit, both on that open file, so a file put in its place
/// meanwhile is never marked.
pub fn allow_written(file: &std::fs::File, bytes: &[u8]) -> io::Result<()> {
    mark_written(file, bytes)?;
    allow_exec(file)
}

/// What Allow Launching from the box that asks ([`allow_shown`]) did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Allowed {
    /// Marked and executable: launch this entry, parsed from the bytes the marker covers.
    Launches(super::AppEntry),
    /// The file holds other bytes than the box showed, and nothing changed: ask about these.
    Changed(super::Unlaunched),
}

/// Allow Launching on the `.desktop` file at `path`, which the box showed as holding the bytes
/// whose SHA-256 is `shown` ([`super::launchable`]). Reads it once from one open file (a
/// symlink refused), marks those bytes and sets the owner's execute bit, unless they differ.
pub fn allow_shown(path: &Path, shown: &[u8; 32]) -> io::Result<Allowed> {
    use std::io::Read;
    let not_a_program =
        || io::Error::new(io::ErrorKind::InvalidData, tr!("launcher-not-a-program"));
    let file = open_own(path)?;
    let mut bytes = Vec::new();
    (&file)
        .take(super::DESKTOP_FILE_MAX + 1)
        .read_to_end(&mut bytes)?;
    let text = (bytes.len() as u64 <= super::DESKTOP_FILE_MAX)
        .then(|| String::from_utf8(bytes).ok())
        .flatten()
        .ok_or_else(not_a_program)?;
    let name = path.file_name().map(|n| n.to_string_lossy());
    let id = (name.and_then(|n| super::DesktopId::from_file_name(&n))).ok_or_else(not_a_program)?;
    let found = super::unlaunched(&text, &id).ok_or_else(not_a_program)?;
    if found.digest != *shown {
        return Ok(Allowed::Changed(super::Unlaunched {
            changed: true,
            ..found
        }));
    }
    mark_written(&file, text.as_bytes())?;
    allow_exec(&file)?;
    Ok(Allowed::Launches(found.entry))
}

/// The text for why Allow Launching failed with `e`: a file system that holds no marker says so.
pub fn allow_failed_why(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(libc::EOPNOTSUPP) => tr!("launcher-no-marker"),
        Some(libc::ELOOP) => tr!("launcher-is-a-link"),
        _ => e.to_string(),
    }
}

/// The regular file at `path` itself, never a symlink's target, open to read without blocking.
fn open_own(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// The owner's execute bit on the open `file`, its other permission bits kept and the set-id and
/// sticky bits dropped.
fn allow_exec(file: &std::fs::File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file.metadata()?.permissions().mode() & 0o777;
    file.set_permissions(std::fs::Permissions::from_mode(mode | 0o100))
}

/// Mark `file` trusted as holding `bytes`, which this process wrote into it or read once from it.
/// The marker covers those bytes, not another read, so a write by anyone else leaves it
/// unverified.
pub(crate) fn mark_written(file: &std::fs::File, bytes: &[u8]) -> io::Result<()> {
    let id = Ident {
        fsid: fsid(file)?,
        ino: file.metadata()?.ino(),
        contents: Sha256::digest(bytes).into(),
    };
    set_marker(file, &value(&key()?, &id))
}

/// Mark `to`, a fresh copy of the open file `src`, trusted when `src` carries a marker that covers
/// what `to` holds. `to` is read once, and its marker is made from that same read.
pub(crate) fn carry_trust(src: &std::fs::File, to: &std::fs::File) -> io::Result<()> {
    let Some(marker) = marker_of(src) else {
        return Ok(());
    };
    let key = key()?;
    let landed = ident_fd(&open(Path::new(&format!(
        "/proc/self/fd/{}",
        to.as_raw_fd()
    )))?)?;
    let source = Ident {
        fsid: fsid(src)?,
        ino: src.metadata()?.ino(),
        contents: landed.contents,
    };
    if !verifies_with(&key, &marker, &source) {
        return Ok(());
    }
    set_marker(to, &value(&key, &landed))
}

/// Mark `file` with the marker of what it holds.
#[cfg(test)]
fn mark(file: &std::fs::File) -> io::Result<()> {
    set_marker(file, &value(&key()?, &ident_fd(file)?))
}

fn set_marker(target: &std::fs::File, v: &[u8]) -> io::Result<()> {
    // SAFETY: the fd is open for the call, the name is NUL-terminated and
    // the value is readable for its length.
    let rc = unsafe {
        libc::fsetxattr(
            target.as_raw_fd(),
            TRUST_XATTR.as_ptr(),
            v.as_ptr().cast(),
            v.len(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(dir: &Path) -> Option<PathBuf> {
        let path = dir.join("app.desktop");
        std::fs::write(&path, "[Desktop Entry]\nExec=true\n").unwrap();
        set_trusted(&path)
            .inspect_err(|e| eprintln!("SKIPPED: {} takes no user xattrs ({e})", dir.display()))
            .ok()?;
        Some(path)
    }

    fn raw(path: &Path) -> Vec<u8> {
        let c = cpath(path).unwrap();
        let mut buf = [0u8; 64];
        // SAFETY: both strings are NUL-terminated and `buf` is writable for its length.
        let n = unsafe {
            libc::getxattr(
                c.as_ptr(),
                TRUST_XATTR.as_ptr(),
                buf.as_mut_ptr().cast(),
                64,
            )
        };
        buf[..usize::try_from(n).unwrap()].to_vec()
    }

    fn put_raw(path: &Path, v: &[u8]) {
        let c = cpath(path).unwrap();
        // SAFETY: both strings are NUL-terminated and `v` is readable for its length.
        let rc = unsafe {
            libc::setxattr(
                c.as_ptr(),
                TRUST_XATTR.as_ptr(),
                v.as_ptr().cast(),
                v.len(),
                0,
            )
        };
        assert_eq!(rc, 0);
    }

    #[test]
    fn the_literal_true_marker_is_not_trusted() {
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        put_raw(&path, b"true");
        assert!(!is_trusted(&path));
    }

    #[test]
    fn a_marked_file_renamed_on_its_drive_stays_trusted() {
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        let moved = t.path().join("moved.desktop");
        std::fs::rename(&path, &moved).unwrap();
        assert!(is_trusted(&moved));
    }

    #[test]
    fn editing_a_trusted_file_in_place_drops_its_trust() {
        use std::os::unix::fs::MetadataExt;
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        let ino = std::fs::metadata(&path).unwrap().ino();
        std::fs::write(&path, "[Desktop Entry]\nExec=false\n").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().ino(),
            ino,
            "the same inode"
        );
        assert!(!is_trusted(&path));
    }

    #[test]
    fn a_marker_copied_raw_onto_another_file_is_not_trusted() {
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        let other = t.path().join("other.desktop");
        std::fs::write(&other, "x").unwrap();
        put_raw(&other, &raw(&path));
        assert!(!is_trusted(&other));
    }

    #[test]
    fn the_marker_covers_the_filesystem_id_the_inode_and_the_contents() {
        let k = key().unwrap();
        let id = |fsid, ino, contents| Ident {
            fsid,
            ino,
            contents,
        };
        let v = value(&k, &id(0x1234_5678_9abc_def0, 42, [1; 32]));
        assert!(verifies_with(
            &k,
            &v,
            &id(0x1234_5678_9abc_def0, 42, [1; 32])
        ));
        assert!(!verifies_with(
            &k,
            &v,
            &id(0x1234_5678_9abc_def1, 42, [1; 32])
        ));
        assert!(!verifies_with(
            &k,
            &v,
            &id(0x1234_5678_9abc_def0, 43, [1; 32])
        ));
        assert!(!verifies_with(
            &k,
            &v,
            &id(0x1234_5678_9abc_def0, 42, [2; 32])
        ));
    }

    #[test]
    fn a_marked_file_verifies_through_its_path_and_its_fd() {
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        let file = std::fs::File::open(&path).unwrap();
        let id = ident_fd(&open(&path).unwrap()).unwrap();
        assert_eq!(id, ident_fd(&file).unwrap());
        assert!(verifies_with(&key().unwrap(), &raw(&path), &id));
    }

    #[test]
    fn read_trusted_returns_the_marked_text_and_nothing_once_it_changes() {
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        assert_eq!(
            read_trusted(&path).as_deref(),
            Some("[Desktop Entry]\nExec=true\n")
        );
        assert_eq!(read_trusted_with(&[8; KEY_LEN], &path), None, "another key");
        std::fs::write(&path, "[Desktop Entry]\nExec=ruin\n").unwrap();
        assert_eq!(read_trusted(&path), None);
    }

    #[test]
    fn a_marker_made_from_the_written_bytes_does_not_cover_a_write_in_between() {
        use std::os::unix::fs::FileExt;
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(b"[Desktop Entry]\nExec=ruin\n", 0)
            .unwrap();
        mark_written(&file, b"[Desktop Entry]\nExec=true\n").unwrap();
        assert!(!is_trusted(&path));
        file.write_all_at(b"[Desktop Entry]\nExec=true\n", 0)
            .unwrap();
        assert!(is_trusted(&path), "the bytes the marker covers");
    }

    #[test]
    fn another_key_does_not_verify_the_marker() {
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        assert!(is_trusted_with(&key().unwrap(), &path));
        assert!(!is_trusted_with(&[8; KEY_LEN], &path));
    }

    #[test]
    fn a_file_past_the_hash_cap_is_never_trusted_even_with_a_right_marker() {
        let t = tempfile::tempdir().unwrap();
        let Some(path) = marked(t.path()) else { return };
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(TRUST_HASH_MAX + 1).unwrap();
        let mut hash = Sha256::new();
        hash.update(b"[Desktop Entry]\nExec=true\n");
        let zeros = vec![0u8; 1 << 20];
        let mut left = TRUST_HASH_MAX + 1 - 26;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            hash.update(&zeros[..n]);
            left -= n as u64;
        }
        // SAFETY: an all-zero statvfs is a valid value of a plain C struct.
        let mut buf: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: the fd is open and `buf` is writable across the call.
        assert_eq!(unsafe { libc::fstatvfs(file.as_raw_fd(), &mut buf) }, 0);
        let id = Ident {
            fsid: buf.f_fsid,
            ino: std::fs::metadata(&path).unwrap().ino(),
            contents: hash.finalize().into(),
        };
        put_raw(&path, &value(&key().unwrap(), &id));
        assert!(!is_trusted(&path));
        assert!(set_trusted(&path).is_err(), "nor can it be marked");
    }

    #[test]
    fn the_key_is_made_once_private_and_then_read_back() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("reprise/trust.key");
        let first = load_or_create_key(&path).unwrap();
        assert_eq!(load_or_create_key(&path).unwrap(), first);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            std::fs::read_dir(t.path().join("reprise")).unwrap().count(),
            1
        );
    }
}
