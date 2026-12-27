//! File errors in words for an error box, in place of the system's text and errno.

use std::io;

/// Whether `errno` is one of a share or another mount whose server is gone or does not answer: a
/// call that the end of a FUSE mount cut off gets ECONNABORTED, each one after it ENOTCONN.
pub fn no_answer(errno: i32) -> bool {
    matches!(
        errno,
        libc::ENOTCONN
            | libc::ECONNABORTED
            | libc::ESTALE
            | libc::ETIMEDOUT
            | libc::ESHUTDOWN
            | libc::EHOSTDOWN
            | libc::EHOSTUNREACH
            | libc::ENETUNREACH
    )
}

/// The wording a file error takes; None for one that has none.
fn kind_of(e: &io::Error) -> Option<&'static str> {
    use io::ErrorKind as K;
    Some(match e.kind() {
        _ if e.raw_os_error() == Some(libc::EIO) => "device",
        K::PermissionDenied => "denied",
        K::NotFound => "missing",
        K::NotADirectory => "not-a-folder",
        K::ReadOnlyFilesystem => "read-only",
        K::StorageFull => "full",
        K::QuotaExceeded => "quota",
        K::FileTooLarge => "too-large",
        K::InvalidFilename => "long-name",
        K::ResourceBusy | K::ExecutableFileBusy => "busy",
        _ if e.raw_os_error().is_some_and(no_answer) => "silent",
        K::TimedOut | K::NotConnected => "silent",
        _ => return None,
    })
}

/// Worded to end "Cannot save photo.png: ...". `read_only` names a file the caller found read-only,
/// so a refusal blames that and not the folder.
pub fn write_why(e: &io::Error, folder: &str, read_only: Option<&str>) -> String {
    use io::ErrorKind as K;
    let kind = match (e.kind(), kind_of(e)) {
        (K::PermissionDenied, _) if read_only.is_some() => "file-read-only",
        (K::WouldBlock, _) => "changed",
        (_, Some(kind @ ("denied" | "read-only" | "full" | "quota" | "missing"))) => kind,
        (_, Some(kind)) if e.get_ref().is_none() => kind,
        _ => return why_ended(e),
    };
    let name = read_only.unwrap_or_default();
    tr!("write-why", kind = kind, folder = folder, name = name)
}

/// Why a file operation failed, worded to end "Cannot copy photo.png: ...". An error with a message
/// of its own keeps it, as does a failure with no wording here, less its errno.
pub fn why(e: &io::Error) -> String {
    if let Some(inner) = e.get_ref() {
        return match inner.downcast_ref::<io::Error>() {
            Some(e) => why(e),
            None => e.to_string(),
        };
    }
    if let Some(kind) = kind_of(e) {
        return tr!("io-why", kind = kind);
    }
    let text = e.to_string();
    match text.rsplit_once(" (os error ") {
        Some((said, _)) => said.to_string(),
        None => text,
    }
}

/// [`why`] for a program that did not start: what is missing is the program.
pub fn start_why(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound if e.get_ref().is_none() => tr!("io-why-no-program"),
        _ => why(e),
    }
}

/// [`why`] with one full stop, for a message that ends on it.
pub fn why_ended(e: &io::Error) -> String {
    tr!("io-why-ended", why = why(e).trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(errno: i32) -> String {
        write_why(&io::Error::from_raw_os_error(errno), "/srv/pics/ro", None)
    }

    #[test]
    fn common_write_failures_say_why_without_the_errno() {
        assert_eq!(os(libc::EACCES), "you do not have permission to save in /srv/pics/ro.");
        assert_eq!(os(libc::EPERM), os(libc::EACCES));
        assert_eq!(os(libc::EROFS), "/srv/pics/ro is on a read-only drive.");
        assert_eq!(os(libc::ENOSPC), "the drive is full.");
        assert_eq!(os(libc::EDQUOT), "you have used all the space you are allowed on this drive.");
        assert_eq!(os(libc::ENOENT), "/srv/pics/ro no longer exists.");
        assert_eq!(os(libc::ENOTDIR), "/srv/pics/ro is not a folder.");
        assert_eq!(os(libc::EAGAIN), "the file changed while it was being saved. Try again.");
    }

    #[test]
    fn another_failure_keeps_its_own_text_and_ends_in_one_full_stop() {
        let e = io::Error::other("the encoder stopped");
        assert_eq!(write_why(&e, "/tmp", None), "the encoder stopped.");
        let e = io::Error::new(io::ErrorKind::TimedOut, "the encoder is stuck.");
        assert_eq!(write_why(&e, "/tmp", None), "the encoder is stuck.");
        assert_eq!(os(libc::ELOOP), "Too many levels of symbolic links.");
    }

    #[test]
    fn a_failed_save_never_shows_its_errno() {
        for errno in 1..134 {
            let said = os(errno);
            assert!(!said.is_empty() && !said.contains("os error"), "{errno}: {said}");
        }
        assert_eq!(os(libc::EIO), "the drive cannot be read or written.");
        assert_eq!(os(libc::EFBIG), "the file is too large for the drive.");
        assert_eq!(os(libc::ENAMETOOLONG), "the name is too long.");
        assert_eq!(os(libc::EBUSY), "the file is in use.");
        assert_eq!(os(libc::ESTALE), "/srv/pics/ro is not responding.");
        assert_eq!(os(libc::ETIMEDOUT), os(libc::ESTALE));
    }

    #[test]
    fn a_failure_never_shows_its_errno_and_a_message_of_its_own_stays() {
        let os = |errno| why(&io::Error::from_raw_os_error(errno));
        assert_eq!(os(libc::EACCES), "Access is denied");
        assert_eq!(os(libc::EPERM), "Access is denied");
        assert_eq!(os(libc::ENOENT), "The file or folder no longer exists");
        assert_eq!(os(libc::ENOTDIR), "A file is where a folder should be");
        assert_eq!(os(libc::EFBIG), "The file is too large for the drive");
        assert_eq!(os(libc::EIO), "The drive cannot be read or written");
        for errno in [libc::ESTALE, libc::ECONNABORTED, libc::EHOSTDOWN] {
            assert_eq!(os(errno), "The location is not responding");
        }
        assert_eq!(os(libc::ELOOP), "Too many levels of symbolic links");
        for errno in 1..134 {
            let said = os(errno);
            assert!(!said.is_empty() && !said.contains("os error"), "{errno}: {said}");
        }
        assert_eq!(why(&io::Error::other("the copy stopped")), "the copy stopped");
        let gone = io::Error::other(io::Error::from_raw_os_error(libc::ENOENT));
        assert_eq!(why(&gone), "The file or folder no longer exists");
        let start = |errno| start_why(&io::Error::from_raw_os_error(errno));
        assert_eq!(start(libc::ENOENT), "The program is not installed");
        assert_eq!(start(libc::EACCES), "Access is denied");
        let named = io::Error::new(io::ErrorKind::NotFound, "The helper is gone.");
        assert_eq!(start_why(&named), "The helper is gone.");
    }

    #[test]
    fn a_read_only_file_is_blamed_instead_of_its_folder() {
        let e = io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(write_why(&e, "/srv/pics", Some("b.png")), "b.png is read-only.");
        let full = io::Error::from_raw_os_error(libc::ENOSPC);
        assert_eq!(
            write_why(&full, "/srv/pics", Some("b.png")),
            "the drive is full.",
            "only a refusal is the file's"
        );
    }
}
