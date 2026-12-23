//! The programs the helper runs, each by its full path and with an environment of its own.

use std::io::Write;
use std::process::{Command, Stdio};

use crate::why;

/// Runs `program`, `stdin` written to its standard input; the error is what it says on stderr.
pub fn run(program: &str, args: &[&str], stdin: Option<&str>) -> Result<(), String> {
    let told = |e: std::io::Error| format!("{program}: {}", why(&e));
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        // adduser finds useradd and the like on it.
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .stdin(match stdin {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(told)?;
    // At most a line, so it fits the pipe whether it is read or not.
    let written = match (child.stdin.take(), stdin) {
        (Some(mut pipe), Some(text)) => pipe.write_all(text.as_bytes()),
        _ => Ok(()),
    };
    let out = child.wait_with_output().map_err(told)?;
    if out.status.success() {
        return written.map_err(told);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    match said.trim() {
        "" => Err(format!("{program}: {}", out.status)),
        said => Err(said.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_program_is_told_by_its_own_words_and_reads_its_input() {
        let sh = |script, stdin| run("/bin/sh", &["-c", script], stdin);
        assert_eq!(sh("read a; test \"$a\" = mia", Some("mia\n")), Ok(()));
        assert_eq!(sh("echo no >&2; exit 3", None), Err("no".into()));
        assert!(sh("exit 3", None).unwrap_err().starts_with("/bin/sh: "));
        assert!(run("/no/such/program", &[], None).is_err());
        assert_eq!(sh("test -z \"$HOME$USER\"", None), Ok(()));
    }
}
