//! The helper's Landlock ruleset: it reads files and lists directories beneath `/proc` and
//! nothing else, and writes, makes or runs nothing anywhere. Landlock checks the file an open
//! resolves to, so `/proc/<pid>/root/...`, `cwd/...` and `fd/N` lead nowhere outside `/proc`.
//! Only End Process takes it: a ruleset also cuts ptrace access to `/proc/<pid>`, which
//! inspecting needs.

use std::fs::OpenOptions;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use repriseconfine::landlock::{
    self, ACCESS_FS_READ_DIR, ACCESS_FS_READ_FILE, Handled, Ruleset, SCOPE_SIGNAL,
};

/// Whether the kernel runs Landlock.
pub fn available() -> bool {
    landlock::abi() > 0
}

/// Restricts the calling thread to reading beneath `root`. Signals stay unscoped: End Process
/// sends them outside the ruleset's domain.
pub fn to(root: &Path) -> io::Result<()> {
    let all = Handled::all(landlock::abi());
    let rules = Ruleset::new(Handled {
        scoped: all.scoped & !SCOPE_SIGNAL,
        ..all
    })?;
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(root)?;
    rules.add_rule(&dir, ACCESS_FS_READ_FILE | ACCESS_FS_READ_DIR)?;
    rules.restrict_self()
}
