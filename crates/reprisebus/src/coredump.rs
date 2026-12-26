//! Keeps the memory of a process that holds passwords out of crash dumps.

use std::io;
use std::process::Command;
use std::sync::OnceLock;

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

/// The limit before [`off`].
static BEFORE: OnceLock<Rlimit> = OnceLock::new();

/// Also for the programs it starts, but [`restore_in`] one. At a soft limit of 1 the kernel starts
/// no crash handler, at 0 it does. `PR_SET_DUMPABLE` would hide `/proc/<pid>/exe` from Reprise.
pub fn off() {
    let before = BEFORE.get_or_init(|| getrlimit(Resource::Core));
    let one = before.maximum.map_or(1, |most| most.min(1));
    if let Err(e) = setrlimit(Resource::Core, Rlimit { current: Some(one), ..*before }) {
        log::warn!("cannot turn off core dumps: {e}");
    }
}

/// Takes [`off`] back, but leaves a limit that something else set since, as `pam_limits` does.
/// Async-signal-safe. Cannot fail, as it stays within the hard limit.
pub fn restore() -> io::Result<()> {
    let now = getrlimit(Resource::Core);
    if let Some(before) = BEFORE.get()
        && now.current == Some(1)
    {
        let current = [before.current, now.maximum].into_iter().flatten().min();
        setrlimit(Resource::Core, Rlimit { current, ..now })?;
    }
    Ok(())
}

/// For a program that gets no password: it dumps as before [`off`].
pub fn restore_in(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    if BEFORE.get().is_some() {
        // SAFETY: `restore` is async-signal-safe.
        unsafe { cmd.pre_exec(restore) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_before_comes_back_unless_another_was_set_since() {
        // The limit is the whole process's.
        if !crate::testsession::alone(|_| ()) {
            return;
        }
        let before = getrlimit(Resource::Core);
        off();
        assert_eq!(getrlimit(Resource::Core), Rlimit { current: Some(1), ..before });
        restore().unwrap();
        assert_eq!(getrlimit(Resource::Core), before);
        let another = Rlimit { current: Some(4096), ..before };
        setrlimit(Resource::Core, another).unwrap();
        restore().unwrap();
        assert_eq!(getrlimit(Resource::Core), another);
    }
}
