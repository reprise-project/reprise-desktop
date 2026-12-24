//! How a program here runs something as root through `pkexec`, and what pkexec says when it does
//! not. The waiting is each caller's own.

use std::io;
use std::path::Path;
use std::process::Command;

pub const PATH: &str = "/usr/bin/pkexec";
/// Its exit status when its prompt was dismissed.
pub const DISMISSED: i32 = 126;
/// Its exit status when polkit refused or when it could not ask.
pub const FAILED: i32 = 127;

/// Runs `program`, whose arguments the caller adds.
pub fn command(program: &Path) -> io::Result<Command> {
    command_by(Path::new(PATH), program)
}

/// [`command`] with another program in pkexec's place.
pub fn command_by(pkexec: &Path, program: &Path) -> io::Result<Command> {
    // pkexec would look a bare name up in the PATH of whoever asks.
    if !program.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut cmd = Command::new(pkexec);
    // pkexec refuses a shell that /etc/shells does not list.
    cmd.arg(program).env_remove("SHELL");
    Ok(cmd)
}

/// Whether polkit refused without a prompt, from the exit status and stderr.
pub fn not_authorized(code: Option<i32>, stderr: &str) -> bool {
    code == Some(FAILED) && stderr.contains("Not authorized")
}

/// `stderr` without the line that pkexec ends a refusal with.
pub fn said(stderr: &str) -> &str {
    let stderr = stderr.trim_end();
    let own = stderr.strip_suffix("This incident has been reported.");
    own.unwrap_or(stderr).trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_names_both_programs_by_path_and_carries_no_shell() {
        let cmd = command(Path::new("/usr/bin/true")).unwrap();
        assert_eq!(cmd.get_program(), PATH);
        assert!(cmd.get_args().eq(["/usr/bin/true"]));
        assert!(cmd.get_envs().any(|e| e == ("SHELL".as_ref(), None)));
        for bare in ["true", "bin/true", ""] {
            let refused = command(Path::new(bare)).map(drop).map_err(|e| e.kind());
            assert_eq!(refused, Err(io::ErrorKind::InvalidInput), "{bare:?}");
        }
    }

    #[test]
    fn what_pkexec_says_is_told_apart() {
        // The texts of polkit 128.
        let dismissed = "Error executing command as another user: Request dismissed\n";
        let refused = "Error executing command as another user: Not authorized\n\n\
                       This incident has been reported.\n";
        let shell = "The value for the SHELL variable was not found in the /etc/shells file\n\n\
                     This incident has been reported.\n";
        assert!(!not_authorized(Some(DISMISSED), dismissed));
        assert!(not_authorized(Some(FAILED), refused));
        assert!(!not_authorized(Some(1), refused), "the program's own words");
        assert!(!not_authorized(Some(FAILED), shell));
        assert_eq!(said(dismissed), dismissed.trim_end());
        assert_eq!(said(refused), refused.lines().next().unwrap());
        assert_eq!(said(shell), shell.lines().next().unwrap());
    }
}
