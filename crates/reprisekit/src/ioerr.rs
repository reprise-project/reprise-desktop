//! File errors in words for an error box, in place of the system's text and errno.

use std::io;

/// Why writing a file in `folder` failed, worded to end "Cannot save photo.png: ...". A failure
/// with no wording of its own keeps the error's text. `read_only` names the file when the caller
/// found it there and read-only, so a refusal blames the file and not the folder.
pub fn write_why(e: &io::Error, folder: &str, read_only: Option<&str>) -> String {
    use io::ErrorKind as K;
    let kind = match e.kind() {
        K::PermissionDenied if read_only.is_some() => "file-read-only",
        K::PermissionDenied => "denied",
        K::ReadOnlyFilesystem => "read-only",
        K::StorageFull => "full",
        K::QuotaExceeded => "quota",
        K::NotFound | K::NotADirectory => "missing",
        K::WouldBlock => "changed",
        _ => return e.to_string(),
    };
    let name = read_only.unwrap_or_default();
    tr!("write-why", kind = kind, folder = folder, name = name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(errno: i32) -> String {
        write_why(&io::Error::from_raw_os_error(errno), "/srv/pics/ro", None)
    }

    #[test]
    fn common_write_failures_say_why_without_the_errno() {
        assert_eq!(
            os(libc::EACCES),
            "you do not have permission to save in /srv/pics/ro."
        );
        assert_eq!(os(libc::EPERM), os(libc::EACCES));
        assert_eq!(os(libc::EROFS), "/srv/pics/ro is on a read-only drive.");
        assert_eq!(os(libc::ENOSPC), "the drive is full.");
        assert_eq!(
            os(libc::EDQUOT),
            "you have used all the space you are allowed on this drive."
        );
        assert_eq!(os(libc::ENOENT), "/srv/pics/ro no longer exists.");
        assert_eq!(os(libc::ENOTDIR), os(libc::ENOENT));
        assert_eq!(
            os(libc::EAGAIN),
            "the file changed while it was being saved. Try again."
        );
    }

    #[test]
    fn another_failure_keeps_its_own_text() {
        let e = io::Error::other("the encoder stopped");
        assert_eq!(write_why(&e, "/tmp", None), "the encoder stopped");
    }

    #[test]
    fn a_read_only_file_is_blamed_instead_of_its_folder() {
        let e = io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(
            write_why(&e, "/srv/pics", Some("b.png")),
            "b.png is read-only."
        );
        let full = io::Error::from_raw_os_error(libc::ENOSPC);
        assert_eq!(
            write_why(&full, "/srv/pics", Some("b.png")),
            "the drive is full.",
            "only a refusal is the file's"
        );
    }
}
