//! A file Explorer copied out of a compressed folder ([`crate::archive::copy_out`] into a
//! [`crate::archive::scratch`] folder) is read-only and goes with its folder a day later, so a
//! program saves it elsewhere and keeps nothing pointing at it.

use crate::archive::is_copy;
use crate::ops::at::c_path;
use reprisekit::tr;
use std::ffi::{CStr, OsString};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// The xattr on a copy's scratch folder naming the compressed folder it came from; the copy
/// itself is read-only, and a read-only file takes no user xattrs.
const ORIGIN: &CStr = c"user.reprise.archive";

/// The xattr beside [`ORIGIN`] naming the copy's path inside the archive.
const ENTRY: &CStr = c"user.reprise.archive-entry";

/// The xattr on a copy's scratch folder naming the archive it came out of when that is a copy
/// too, and the one naming its path inside it ([`holder`]).
const HOLDER: &CStr = c"user.reprise.archive-holder";
const HOLDER_ENTRY: &CStr = c"user.reprise.archive-holder-entry";

/// Notes on `copy`'s scratch folder that it came out of `archive` as its file `entry`, for
/// [`origin`], [`origin_entry`] and [`holder`]. An `archive` that is itself a copy (a compressed
/// folder inside another) is noted as the holder alone; the origin is the outer archive it came
/// from, with no entry, or nothing when that is not known.
pub fn set_origin(copy: &Path, archive: &Path, entry: &Path) -> io::Result<()> {
    let dir = c_path(copy.parent().ok_or_else(|| io::Error::other("no folder"))?)?;
    let set = |name, value: &Path| set_xattr(&dir, name, value.as_os_str().as_bytes());
    if !is_copy(archive) {
        set(ORIGIN, archive)?;
        return set(ENTRY, entry);
    }
    set(HOLDER, archive)?;
    set(HOLDER_ENTRY, entry)?;
    origin(archive).map_or(Ok(()), |outer| set(ORIGIN, &outer))
}

pub(crate) fn set_xattr(dir: &CStr, name: &CStr, value: &[u8]) -> io::Result<()> {
    // SAFETY: `dir` and `name` are NUL-terminated, and `value` is valid for its length.
    let set = unsafe {
        libc::setxattr(dir.as_ptr(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0)
    };
    if set == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

pub(crate) fn remove_xattr(dir: &CStr, name: &CStr) -> io::Result<()> {
    // SAFETY: `dir` and `name` are NUL-terminated.
    match unsafe { libc::removexattr(dir.as_ptr(), name.as_ptr()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

pub(crate) fn get_xattr(dir: &CStr, name: &CStr) -> io::Result<PathBuf> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: `dir` and `name` are NUL-terminated, and `buf` is writable for its length.
    let got =
        unsafe { libc::getxattr(dir.as_ptr(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    buf.truncate(usize::try_from(got).map_err(|_| io::Error::last_os_error())?);
    Ok(PathBuf::from(OsString::from_vec(buf)))
}

/// The compressed folder `path` was copied out of, when it is an archive copy whose folder
/// says ([`set_origin`]).
pub fn origin(path: &Path) -> Option<PathBuf> {
    if !is_copy(path) {
        return None;
    }
    let archive = get_xattr(&c_path(path.parent()?).ok()?, ORIGIN).ok()?;
    archive.is_absolute().then_some(archive)
}

/// The compressed folder `path` was copied out of and its path inside it, when it is an archive
/// copy whose folder says both ([`set_origin`]): plain names only, ending in `path`'s own.
pub fn origin_entry(path: &Path) -> Option<(PathBuf, PathBuf)> {
    Some((origin(path)?, entry(path, ENTRY)?))
}

/// The archive the archive copy `path` was opened from and its path inside it: [`origin_entry`],
/// or the copy of a compressed folder it was in.
pub fn holder(path: &Path) -> Option<(PathBuf, PathBuf)> {
    if !is_copy(path) {
        return None;
    }
    match get_xattr(&c_path(path.parent()?).ok()?, HOLDER) {
        Ok(holder) if is_copy(&holder) => Some((holder, entry(path, HOLDER_ENTRY)?)),
        _ => origin_entry(path),
    }
}

/// The path inside an archive that the copy `path`'s folder notes as `name`.
fn entry(path: &Path, name: &CStr) -> Option<PathBuf> {
    let entry = get_xattr(&c_path(path.parent()?).ok()?, name).ok()?;
    let plain = (entry.components()).all(|c| matches!(c, std::path::Component::Normal(_)));
    (plain && entry.file_name().is_some() && entry.file_name() == path.file_name()).then_some(entry)
}

/// The bytes of a file in a zip, as its central directory tells them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sum {
    pub size: u64,
    /// None where the directory writes the name otherwise than bsdtar lists it.
    pub crc: Option<u32>,
}

impl Sum {
    pub fn of(bytes: &[u8]) -> Sum {
        Sum { size: bytes.len() as u64, crc: Some(crc32fast::hash(bytes)) }
    }

    fn of_file(path: &Path) -> io::Result<Sum> {
        let mut file = crate::ops::open_regular(path)?;
        let (mut hash, mut size) = (crc32fast::Hasher::new(), 0);
        let mut block = vec![0u8; 64 * 1024];
        loop {
            match file.read(&mut block)? {
                0 => return Ok(Sum { size, crc: Some(hash.finalize()) }),
                n => {
                    hash.update(&block[..n]);
                    size += n as u64;
                }
            }
        }
    }
}

/// The file of a zip that a save of its copy replaces
/// ([`crate::extract::ArchiveJob::update_entry`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    pub zip: PathBuf,
    pub inner: PathBuf,
    /// What the person opened, saved last or agreed to write over: only that is replaced. None
    /// when they agreed to put back a file that the zip no longer has.
    pub seen: Option<Sum>,
}

/// What a save of an archive copy may do with the zip it came out of ([`zip_origin`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZipOrigin {
    Updatable(ZipEntry),
    /// A password-protected zip, which a save cannot write into.
    Locked(PathBuf),
}

/// The zip the archive copy `path` came out of, its central directory and the copy read once;
/// None for any other file, and for a copy out of a tar or 7z archive, which keep Save As.
pub fn zip_origin(path: &Path) -> Option<ZipOrigin> {
    let zip = origin(path).filter(|zip| crate::zipwrite::is_zip(zip))?;
    if crate::archive::zip_encrypted(&zip) {
        return Some(ZipOrigin::Locked(zip));
    }
    let (zip, inner) = origin_entry(path)?;
    // The zip may hold another file by now: the copy tells what the person saw.
    let seen = Some(Sum::of_file(path).ok()?);
    Some(ZipOrigin::Updatable(ZipEntry { zip, inner, seen }))
}

/// Writes `bytes` over the read-only archive copy `copy`: a new read-only file renamed over it in
/// its private folder, so the copy holds what its zip now holds.
pub fn rewrite_copy(copy: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    if !is_copy(copy) {
        return Err(io::Error::other("not an archive copy"));
    }
    crate::archive::rewriting(copy, || {
        let mode = std::fs::Permissions::from_mode(0o444);
        let mut wrote = None;
        crate::ops::write_beside(copy, Some(mode), |f| {
            f.write_all(bytes)?;
            wrote = Some(f.metadata()?);
            Ok(())
        })?;
        Ok(wrote)
    })
}

/// The folder a file dialog starts in for the document at `path`: its own, or for an archive
/// copy the folder holding the archive. None when the copy does not say, and for any folder in
/// the scratch folders, which go a day later.
pub fn dialog_folder(path: &Path) -> Option<PathBuf> {
    let folder = if is_copy(path) {
        origin(path)?.parent()?.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    (!is_copy(&folder)).then_some(folder)
}

/// What `[wallpaper] image` points at for `picture`: itself, or for an archive copy a file in the
/// data folder that outlives the scratch folder, unless its archive's drive can be locked.
pub fn lasting_background(picture: &Path) -> io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    if !is_copy(picture) {
        return Ok(picture.to_path_buf());
    }
    let dir = reprisexdg::data_home()
        .ok_or_else(|| io::Error::other(tr!("background-no-data-dir")))?
        .join("reprise/backgrounds");
    let name = picture.file_name().ok_or_else(|| io::Error::other(tr!("background-no-name")))?;
    // The config holds the path as UTF-8.
    let name = OsString::from(name.to_string_lossy().into_owned());
    if !crate::thumbnails::may_keep(picture, &std::fs::metadata(picture)?, &dir) {
        return Err(io::Error::other(tr!("background-encrypted")));
    }
    let bytes = std::fs::read(picture)?;
    std::fs::create_dir_all(&dir)?;
    let same = |p: &Path| {
        let len = bytes.len() as u64;
        std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.nlink() == 1 && m.len() == len)
            && holds(p, &bytes)
    };
    let first = dir.join(crate::names::first_free(&name, |n| {
        let p = dir.join(n);
        std::fs::symlink_metadata(&p).is_ok() && !same(&p)
    }));
    match same(&first) {
        true => Ok(first),
        false => crate::ops::write_numbered(&dir.join(&name), |f| f.write_all(&bytes)),
    }
}

/// Whether the file at `path` holds exactly `bytes`, read a block at a time.
fn holds(path: &Path, bytes: &[u8]) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut block = vec![0u8; 64 * 1024];
    let mut at = 0;
    loop {
        match file.read(&mut block) {
            Ok(0) => return at == bytes.len(),
            Ok(n) if bytes.get(at..at + n) == Some(&block[..n]) => at += n,
            _ => return false,
        }
    }
}
