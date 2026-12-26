//! Landlock rulesets and seccomp filters for the programs Reprise confines. Each layer binds the
//! calling thread and those it starts later, so a program confines itself before it starts any.

use std::io;

pub mod child;
pub mod helper;
pub mod landlock;
pub mod seccomp;
#[doc(hidden)]
pub mod testing;

/// Turns core dumps off until an exec, or until the process acts under another uid or gid, as some
/// PAM modules make it do for a moment. Hides `/proc/<pid>/exe`.
pub fn no_dumps() {
    use rustix::process::{DumpableBehavior, set_dumpable_behavior};
    set_dumpable_behavior(DumpableBehavior::NotDumpable).expect("only an unknown state is refused");
}

/// Sets `PR_SET_NO_NEW_PRIVS`, which a seccomp filter or Landlock ruleset of an unprivileged
/// process needs.
pub fn no_new_privs() -> io::Result<()> {
    // SAFETY: PR_SET_NO_NEW_PRIVS takes no pointers; the unused arguments are zero.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
