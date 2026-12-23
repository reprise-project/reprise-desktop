//! Names the file system of a drive cannot hold.

use super::copy::of_entry;
use crate::props::{FIXED_MODES, FUSE, fuseblk};
use reprisekit::tr;
use std::ffi::OsStr;
use std::io;
use std::path::Path;

/// `statfs` types of the shares that take fewer characters in a name than Linux does.
const SERVED: [u64; 2] = [
    0xff53_4d42, // CIFS
    0xfe53_4d42, // SMB2
];

/// Whether `dir` is on FAT, exFAT, NTFS (also through FUSE) or an SMB share.
fn picky(dir: &Path) -> bool {
    super::put::fs_type(dir).is_some_and(|t| {
        SERVED.contains(&t)
            || FIXED_MODES.iter().any(|&f| f as u64 == t)
            || t == FUSE as u64 && fuseblk(dir).is_some()
    })
}

/// The characters of `name` that FAT, exFAT and NTFS do not hold, or the space or dot it cannot
/// end with, as `copy-unfit-name` takes them: its `char` and its `chars`.
fn unfit(name: &str) -> Option<(String, String)> {
    let mut bad: Vec<String> = Vec::new();
    for c in name.chars() {
        if c.is_ascii_control() {
            return Some(("control".into(), String::new()));
        }
        if "\"*:<>?\\|".contains(c) && !bad.contains(&c.into()) {
            bad.push(c.into());
        }
    }
    let char = match (&bad[..], name.chars().last()) {
        ([], Some(' ')) => "space".into(),
        ([], Some('.')) => "dot".into(),
        ([], _) => return None,
        ([c], _) => c.clone(),
        _ => "several".into(),
    };
    let quoted: Vec<String> = (bad.iter())
        .map(|c| tr!("copy-unfit-char", char = c.as_str()))
        .collect();
    // No break between them: a line that starts with one reads as punctuation.
    Some((char, quoted.join("\u{a0}")))
}

/// `e`, met as an entry took `name` in the folder `dir`, saying what the name holds when that is
/// why the drive refused it.
pub(crate) fn met(e: io::Error, name: &OsStr, dir: &Path) -> io::Error {
    if e.raw_os_error() != Some(libc::EINVAL) {
        return e;
    }
    let Some((char, chars)) = unfit(&name.to_string_lossy()) else {
        return e;
    };
    match picky(dir) {
        true => of_entry(
            io::ErrorKind::InvalidFilename,
            tr!("copy-unfit-name", char = char, chars = chars),
        ),
        false => e,
    }
}

#[cfg(test)]
mod tests {
    use super::super::put::FS_TYPE;
    use super::*;

    fn said(name: &str, errno: i32, fs: u64) -> String {
        FS_TYPE.set(Some(fs));
        let e = met(
            io::Error::from_raw_os_error(errno),
            name.as_ref(),
            Path::new("/"),
        );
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
        assert_eq!(
            fat("a "),
            "This drive cannot hold a name that ends with a space."
        );
        assert_eq!(
            fat("a."),
            "This drive cannot hold a name that ends with a dot."
        );
        assert_eq!(fat("plain.txt"), "Invalid argument", "another cause");
        assert_eq!(
            said("a:b", libc::EINVAL, 0xef53),
            "Invalid argument",
            "ext4"
        );
        assert_eq!(
            said("a:b", libc::EINVAL, FUSE as u64),
            "Invalid argument",
            "sshfs"
        );
        assert_eq!(said("a:b", libc::EACCES, FAT), "Access is denied");
    }
}
