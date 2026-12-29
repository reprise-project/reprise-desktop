//! Names the file system of a drive cannot hold.

use super::copy::of_entry;
use crate::props::{FUSE, fuseblk};
use reprisekit::tr;
use std::ffi::OsStr;
use std::io;
use std::path::Path;

/// `statfs` types of the shares that take fewer characters in a name than Linux does.
pub(crate) const SERVED: [u64; 2] = [
    0xff53_4d42, // CIFS
    0xfe53_4d42, // SMB2
];

/// The `statfs` type of FAT12, FAT16 and FAT32.
pub(crate) const FAT: u64 = 0x4d44;

pub(crate) const EXFAT: u64 = 0x2011_bab0;

/// `statfs` types of FAT and exFAT, which refuse every name [`unfit`] finds fault with.
pub(crate) const FATS: [u64; 2] = [FAT, EXFAT];

/// Whether the drive that has the item `path` gives it another inode number each time the kernel
/// reads it in again, as FAT and exFAT do.
pub(crate) fn renumbers(path: &Path) -> bool {
    path.parent().and_then(super::put::fs_type).is_some_and(|t| FATS.contains(&t))
}

/// Whether `file` is on an SMB share. Such a share says ENOENT for the type of a file that is open
/// here while nothing has its name.
pub(crate) fn on_share(file: impl std::os::fd::AsFd) -> bool {
    match super::at::fs_type(file) {
        Ok(t) => SERVED.contains(&t),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// How a drive that ignores case in names takes the characters [`unfit`] finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picky {
    Strict,
    /// NTFS drives and shares may take them, by how they are mounted.
    Lenient,
}

/// None when `dir` is on none of FAT, exFAT, NTFS (also through FUSE) and SMB (also through gvfs).
/// Asks the drive.
pub fn picky(dir: &Path) -> Option<Picky> {
    let t = super::put::fs_type(dir)?;
    if FATS.contains(&t) {
        return Some(Picky::Strict);
    }
    let lenient = SERVED.contains(&t)
        || super::put::no_journal(t)
        || fuse_block(dir, t)
        || crate::netshare::address_of(dir).is_some_and(|uri| uri.starts_with("smb:"));
    lenient.then_some(Picky::Lenient)
}

/// Whether a FUSE program mounts the drive of `dir`, of the `statfs` type `fs`, from a device, as
/// ntfs-3g does.
pub(super) fn fuse_block(dir: &Path, fs: u64) -> bool {
    #[cfg(test)]
    if super::at::NAMELESS.get() == Some(libc::ENOENT) {
        return true;
    }
    fs == FUSE as u64 && fuseblk(dir).is_some()
}

/// Whether the drive of `dir`, one without a journal ([`super::mounted`]), is NTFS. `dev` is its
/// device.
pub(super) fn ntfs(dir: &Path, dev: u64) -> bool {
    match super::put::fs_type(dir) {
        Some(fs) if super::put::no_journal(fs) => !FATS.contains(&fs),
        // The mount of ntfs-3g reads as that of any other FUSE program for a drive.
        _ => {
            let at = format!("/sys/dev/block/{}:{}", libc::major(dev), libc::minor(dev));
            let kind = crate::sysinfo::udev_prop(Path::new("/"), 'b', at.as_ref(), "ID_FS_TYPE");
            kind.as_deref() == Some("ntfs")
        }
    }
}

/// What a drive refuses in a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit {
    /// Each character once, with a space between them.
    Chars(String),
    Control,
    /// At its end.
    Space,
    /// At its end.
    Dot,
}

impl Unfit {
    /// The word or characters a message selects on, as `copy-unfit-name` does.
    pub fn word(&self) -> &str {
        match self {
            Unfit::Chars(c) => c,
            Unfit::Control => "control",
            Unfit::Space => "space",
            Unfit::Dot => "dot",
        }
    }
}

/// What FAT, exFAT and NTFS do not hold: a character, or a space or dot at the end.
pub fn unfit(name: &str) -> Option<Unfit> {
    let mut bad: Vec<String> = Vec::new();
    for c in name.chars() {
        if c.is_ascii_control() {
            return Some(Unfit::Control);
        }
        if "\"*:<>?\\|".contains(c) && !bad.contains(&c.into()) {
            bad.push(c.into());
        }
    }
    match (&bad[..], name.chars().last()) {
        ([], Some(' ')) => Some(Unfit::Space),
        ([], Some('.')) => Some(Unfit::Dot),
        ([], _) => None,
        _ => Some(Unfit::Chars(bad.join(" "))),
    }
}

/// `e`, met as `name` was made in `dir`, telling what the name holds when that is why.
pub(crate) fn met(e: io::Error, name: &OsStr, dir: &Path) -> io::Error {
    // exFAT refuses bytes that are no Unicode text with EILSEQ.
    if !matches!(e.raw_os_error(), Some(libc::EINVAL | libc::EILSEQ)) {
        return e;
    }
    let Some(unfit) = unfit(&name.to_string_lossy()) else {
        return match name.to_str().is_none() && picky(dir).is_some() {
            true => of_entry(io::ErrorKind::InvalidFilename, tr!("copy-unread-name")),
            false => e,
        };
    };
    let quoted: Vec<String> =
        (unfit.word().split(' ')).map(|c| tr!("copy-unfit-char", char = c)).collect();
    match picky(dir).is_some() {
        true => of_entry(
            io::ErrorKind::InvalidFilename,
            tr!(
                "copy-unfit-name",
                char = match &unfit {
                    Unfit::Chars(c) if c.contains(' ') => "several",
                    one => one.word(),
                },
                // No break between them: a line that starts with one reads as punctuation.
                chars = quoted.join("\u{a0}")
            ),
        ),
        false => e,
    }
}

#[cfg(test)]
mod tests {
    use super::super::put::FS_TYPE;
    use super::*;

    fn said(name: impl AsRef<OsStr>, errno: i32, fs: u64) -> String {
        FS_TYPE.set(Some(fs));
        let e = met(io::Error::from_raw_os_error(errno), name.as_ref(), Path::new("/"));
        FS_TYPE.set(None);
        reprisekit::ioerr::why(&e)
    }

    #[test]
    fn a_name_the_drive_cannot_hold_says_which_character_it_refuses() {
        const FAT: u64 = 0x4d44;
        let fat = |name| said(name, libc::EINVAL, FAT);
        let with = |c| format!("This drive cannot hold a name with the character '{c}'.");
        assert_eq!(fat("What: when.txt"), with(':'));
        assert_eq!(
            fat("What: when?? now: here.txt"),
            "This drive cannot hold a name with the characters ':'\u{a0}'?'."
        );
        assert_eq!(fat("when?.txt"), with('?'));
        assert_eq!(
            fat("a\nb"),
            "This drive cannot hold a name with a line break or another control character."
        );
        assert_eq!(fat("a "), "This drive cannot hold a name that ends with a space.");
        assert_eq!(fat("a."), "This drive cannot hold a name that ends with a dot.");
        assert_eq!(fat("plain.txt"), "Invalid argument", "another cause");
        let latin = <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"Caf\xe9.txt");
        assert_eq!(said(latin, libc::EINVAL, FAT), tr!("copy-unread-name"));
        assert_eq!(said(latin, libc::EILSEQ, 0x2011_bab0), tr!("copy-unread-name"));
        assert_eq!(said(latin, libc::EINVAL, 0xef53), "Invalid argument");
        assert_eq!(said("a:b", libc::EINVAL, 0xef53), "Invalid argument", "ext4");
        assert_eq!(said("a:b", libc::EINVAL, FUSE as u64), "Invalid argument", "sshfs");
        assert_eq!(said("a:b", libc::EACCES, FAT), "Access is denied");
    }

    #[test]
    fn only_fat_and_exfat_surely_refuse_a_character() {
        let how = |fs| {
            FS_TYPE.set(Some(fs));
            let how = picky(Path::new("/"));
            FS_TYPE.set(None);
            how
        };
        assert_eq!([0x4d44, 0x2011_bab0].map(how), [Some(Picky::Strict); 2]);
        let ntfs = [0x7366_746e, 0x5346_544e];
        assert_eq!(ntfs.map(how), [Some(Picky::Lenient); 2]);
        assert_eq!(SERVED.map(how), [Some(Picky::Lenient); 2]);
        assert_eq!(how(0xef53), None, "ext4");
        let gvfs = |mount: &str| {
            FS_TYPE.set(Some(FUSE as u64));
            let how = picky(&Path::new("/run/user/1000/gvfs").join(mount).join("Letters"));
            FS_TYPE.set(None);
            how
        };
        assert_eq!(gvfs("smb-share:server=nas,share=public"), Some(Picky::Lenient));
        assert_eq!(gvfs("sftp:host=nas"), None);
    }
}
