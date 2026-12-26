//! The files of any process under `/proc` that hold its name: bytes that it picks, cut by the
//! kernel inside a letter.

use std::path::Path;

/// The bytes of a name the kernel keeps (`TASK_COMM_LEN` less its NUL).
pub const COMM_MAX: usize = 15;

/// A letter cut at the end is dropped, any other byte outside UTF-8 reads as U+FFFD.
pub fn comm_text(comm: &[u8]) -> String {
    let kept = match comm.utf8_chunks().last() {
        Some(c)
            if comm.len() == COMM_MAX
                && std::str::from_utf8(c.invalid()).is_err_and(|e| e.error_len().is_none()) =>
        {
            comm.len() - c.invalid().len()
        }
        _ => comm.len(),
    };
    String::from_utf8_lossy(&comm[..kept]).into_owned()
}

/// The name of the process whose `/proc/PID` is `dir`; None once it is gone.
pub fn comm(dir: impl AsRef<Path>) -> Option<String> {
    let line = std::fs::read(dir.as_ref().join("comm")).ok()?;
    Some(comm_text(line.strip_suffix(b"\n").unwrap_or(&line))).filter(|c| !c.is_empty())
}

/// A `stat` or `status`, for the fields beside the name.
pub fn text(path: impl AsRef<Path>) -> std::io::Result<String> {
    std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsession::TestDir as _;

    #[test]
    fn a_name_cut_inside_a_letter_reads_without_that_letter() {
        let dir = tempfile::tempdir().unwrap();
        let cut = &"Калькулятор".as_bytes()[..COMM_MAX];
        dir.file("comm", [cut, b"\n"].concat());
        let stat = dir.file("stat", [b"42 (", cut, b") S 1 42\n"].concat());
        assert_eq!(comm(dir.path()).as_deref(), Some("Калькул"));
        assert!(text(stat).unwrap().ends_with(") S 1 42\n"));
        dir.file("comm", b"caf\xe9\n");
        assert_eq!(comm(dir.path()).as_deref(), Some("caf\u{FFFD}"));
        assert_eq!(comm(dir.path().join("gone")), None);
    }
}
