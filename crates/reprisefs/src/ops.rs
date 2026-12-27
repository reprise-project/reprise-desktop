//! File operations, and the argument vectors and shell quoting around them.

pub(crate) mod at;
mod copy;
mod cut;
mod erase;
mod fileio;
pub(crate) mod foreign;
mod left;
pub(crate) mod links;
mod mounts;
mod parts;
mod put;
pub mod unfit;

#[cfg(test)]
pub(crate) use copy::BEFORE_READ;
pub use copy::copy_dir_all;
pub(crate) use copy::{
    Declined, Ident, Top, build_dir, copy_dir_until, copy_new, copy_read, in_tree, of_entry,
    open_source,
};
#[cfg(test)]
pub(crate) use cut::LOST;
#[cfg(test)]
pub(crate) use erase::{BREAKS_OFF, LISTED};
pub(crate) use erase::{
    Failures, Mount, OPEN_LEVELS, entries_at, erase_asked, erase_at, erase_made, erase_wholly_at,
    parent_and_name, remove_built, remove_dir, still_asked, unlink_at,
};
pub use erase::{Marked, erase};
#[cfg(test)]
pub(crate) use fileio::AFTER_STAT;
pub(crate) use fileio::mount_of;
#[cfg(test)]
pub(crate) use fileio::{EUID, MODE_FAILS, REFILL_FAILS, RENAME_FAILS, TIMES_FAIL};
pub(crate) use fileio::{
    clear_stale_temps, create_temp_ending, gadget_folder, gvfs_root, left_temps, listed_ino,
    on_a_drive, open_now, open_regular_nofollow_as, read_held, rename_over, stat_now, take_mode,
    take_undated, temp_part,
};
pub use fileio::{
    copy_xattrs, create_temp_beside, is_read_only, locked_edit, locked_with, open_regular,
    open_regular_nofollow, open_regular_stat, read_opened, read_regular, read_regular_nofollow,
    real_path, save_why, umask, write_atomic, write_beside, write_document,
    write_document_making_folders, write_document_stat, write_document_with, write_private,
    write_refused,
};
pub(crate) use left::ByReason;
pub use left::{Left, LeftOut, Reason, Stayed, Told, Why, on_a_line};
pub use mounts::{
    Drive, file_system_of, is_mount_point, mount_points, mount_root, refuse_holding_mount,
    refuse_mount_point,
};
pub(crate) use mounts::{crosses_mounts, mount_root_error, mounted_at};
pub(crate) use parts::{Part, collect_left, settle_left};
pub(crate) use put::make_stage;
pub(crate) use put::refused_there;
#[cfg(test)]
pub(crate) use put::{
    AFTER_BINNING, AFTER_SWAP, FLUSHES, FS_TYPE, GROWS, IN_FLUSH, NO_EXCHANGE, NO_LINK, SYNCED,
};
pub use put::{
    CopyNote, Over, PutError, copy_newer, into_own_tree, put_in, put_in_with, put_program_in,
    same_device, same_file, same_folder, sync_renamed,
};
pub(crate) use put::{
    Landing, Unlanded, go_on, land_part, make_room, merge_back, merge_clashes, merge_restoring,
    put_in_until, put_restored, refuse_stuck_move, remove_moved, rename2, sync_each, sync_landed,
    unsupported,
};

use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

/// `s` in single quotes with embedded quotes escaped, safe for `sh -c`.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// [`shell_quote`] for a word that may not be UTF-8.
pub(crate) fn shell_quoted(word: &OsStr) -> OsString {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let parts: Vec<&[u8]> = word.as_bytes().split(|&b| b == b'\'').collect();
    OsString::from_vec([&b"'"[..], &parts.join(&b"'\\''"[..]), b"'"].concat())
}

/// Copy as Path's text: the paths joined by spaces, so a paste never ends a line. A path a shell
/// would split or expand goes in single quotes ([`shell_quote`]), which also keep `!` from history
/// expansion. One holding a control character or a backslash goes in `$'...'` with it escaped:
/// nothing reaches the terminal raw, and fish, which reads `\'` inside single quotes as a quote,
/// refuses the word instead of ending it early. A name that is not UTF-8 is copied lossily.
pub fn shell_paths<'a>(paths: impl IntoIterator<Item = &'a Path>) -> String {
    let words: Vec<String> = paths
        .into_iter()
        .map(|p| {
            let s = p.to_string_lossy();
            if s.chars().all(shell_plain) {
                s.into_owned()
            } else if s.chars().any(|c| c.is_control() || c == '\\') {
                ansi_c_quote(&s)
            } else {
                shell_quote(&s)
            }
        })
        .collect();
    words.join(" ")
}

/// `s` as a bash `$'...'` word: each control character, backslash, `'` and `!` becomes `\NNN`
/// octal escapes of its UTF-8 bytes, three digits so a digit after one never extends it.
fn ansi_c_quote(s: &str) -> String {
    let mut q = String::from("$'");
    for c in s.chars() {
        if c.is_control() || matches!(c, '\\' | '\'' | '!') {
            let mut buf = [0; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                q.push_str(&format!("\\{b:03o}"));
            }
        } else {
            q.push(c);
        }
    }
    q.push('\'');
    q
}

/// A character a shell reads as itself anywhere in a word: ASCII letters, digits and
/// `/ . _ - + , : @ % =`, and non-ASCII characters that are neither whitespace nor control.
fn shell_plain(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '/' | '.' | '_' | '-' | '+' | ',' | ':' | '@' | '%' | '=')
        || (!c.is_ascii() && !c.is_whitespace() && !c.is_control())
}

/// How deep [`copy_dir_all`] recurses before giving up: a backstop for a tree
/// that grows under the walk.
pub(crate) const MAX_DEPTH: usize = 256;

/// `path` with `.` and `..` resolved: through the file system when it is
/// there (which also resolves symlinks), lexically when it is not.
fn resolved(path: &Path) -> PathBuf {
    #[cfg(test)]
    crate::testfs::dead::stall(path);
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    lexical(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// `path` with `.` dropped and each `..` taking off the part before it,
/// without asking the file system: `a/b/../c` is `a/c` even where `b` is
/// a symlink. A `..` with nothing before it is dropped.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Whether `dir` is `src` itself or somewhere under it. Copying a folder into its own tree would
/// copy the copy, and so on until the name runs out of room, so [`put_in`] refuses it. With
/// `as_link`, a link is the link: only its folder is resolved, so its target is never looked at.
/// Besides the paths, each folder from `dir` up is compared with `src` by device and inode, which
/// catches `src` reached through a bind mount, or under another case on a drive that ignores case.
pub fn inside(src: &Path, dir: &Path, as_link: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    let at = match (src.parent(), src.file_name()) {
        (Some(parent), Some(name)) if as_link => {
            let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
            resolved(parent).join(name)
        }
        _ => resolved(src),
    };
    let dir = resolved(dir);
    if dir.starts_with(&at) {
        return true;
    }
    let meta = match as_link {
        true => std::fs::symlink_metadata(src),
        false => std::fs::metadata(src),
    };
    let id_of = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    meta.is_ok_and(|m| m.is_dir() && under_by_id((m.dev(), m.ino()), &dir, id_of))
}

/// Whether `dir`, or a folder above it, is the folder `id` names, as `id_of` reads each path.
fn under_by_id(
    id: crate::undo::FileId,
    dir: &Path,
    id_of: impl Fn(&Path) -> Option<crate::undo::FileId>,
) -> bool {
    dir.ancestors().any(|p| id_of(p) == Some(id))
}

/// Whether this process may create entries in `dir`: write and search permission for its effective
/// ids, as the kernel judges them, so root ownership, ACLs and a read-only mount all count. False
/// for a path that holds a NUL.
pub fn can_write(dir: &Path) -> bool {
    check_write(dir).is_ok()
}

/// [`can_write`], with what refuses it.
pub(crate) fn check_write(dir: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: `c` is a NUL-terminated path that outlives the call.
    let r = unsafe {
        libc::faccessat(libc::AT_FDCWD, c.as_ptr(), libc::W_OK | libc::X_OK, libc::AT_EACCESS)
    };
    match r {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `why` without its full stop, for a message that ends in one of its own.
pub fn unstopped(why: &str) -> &str {
    why.strip_suffix('.').unwrap_or(why)
}

/// `dir/name`, numbered `name (2)`... ([`crate::names::first_free`]) if taken.
pub fn unique_path(dir: &Path, name: impl AsRef<OsStr>) -> PathBuf {
    dir.join(crate::names::first_free(name.as_ref(), |c| dir.join(c).exists()))
}

/// Runs `put` at `dir/name`, then at "name (2)" and on while it fails with `AlreadyExists`, which
/// has to mean the name: one that builds a tree goes through [`put::at_free_name`].
pub fn try_numbered<T>(
    dir: &Path,
    name: &OsStr,
    folder: bool,
    mut put: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<(T, PathBuf)> {
    let mut last = None;
    for candidate in crate::names::numbered_as(name, folder).take(1000) {
        let path = dir.join(candidate);
        match put(&path) {
            Ok(made) => return Ok((made, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.expect("the loop ran"))
}

/// Create a new file at the first free name of [`unique_path`]'s numbering, for a writer whose name
/// another user or a sandboxed app can predict. `O_EXCL` means a file or symlink already at a name
/// is never opened or followed: that name counts as taken and the next is tried.
pub fn create_new_numbered(dir: &Path, name: &str) -> io::Result<(std::fs::File, PathBuf)> {
    try_numbered(dir, OsStr::new(name), false, |path| {
        std::fs::OpenOptions::new().write(true).create_new(true).open(path)
    })
}

/// Rename `from` to the first free name of [`unique_path`]'s numbering of `to`, never over a file
/// that took a name meanwhile.
pub fn rename_numbered(from: &Path, to: &Path) -> io::Result<PathBuf> {
    let dir = to.parent().unwrap_or(Path::new("."));
    let rename = |to: &Path| {
        let linked = match rename2(from, to, libc::RENAME_NOREPLACE) {
            Err(e) if unsupported(&e) => link_over(from, to),
            renamed => return renamed,
        };
        match linked {
            // Neither RENAME_NOREPLACE nor hard links: the check and the rename can race.
            Err(e) if no_links(&e) => match to.symlink_metadata() {
                Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
                Err(_) => std::fs::rename(from, to),
            },
            linked => linked,
        }
    };
    try_numbered(dir, to.file_name().unwrap_or_default(), false, rename).map(|(_, path)| path)
}

/// [`rename_numbered`] of a new file that `write` filled, synced first, so no half-written file
/// ever has the name. A failure leaves nothing.
pub fn write_numbered(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let (mut file, tmp) = create_temp_beside(path, None)?;
    write(&mut file)
        .and_then(|()| file.sync_all())
        .and_then(|()| rename_numbered(&tmp, path))
        .inspect_err(|_| drop(std::fs::remove_file(&tmp)))
        .and_then(|landed| {
            sync_renamed(&tmp, &landed).inspect_err(|_| drop(std::fs::remove_file(&landed)))?;
            Ok(landed)
        })
}

/// `from` linked to `to`, which link(2) refuses with EEXIST when taken, then `from` unlinked.
fn link_over(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::hard_link(from, to)?;
    if let Err(e) = std::fs::remove_file(from) {
        log::warn!("file ops: {} stays beside {}: {e}", from.display(), to.display());
    }
    Ok(())
}

/// Whether link(2) failed because the file system has no hard links.
fn no_links(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::EPERM | libc::EOPNOTSUPP | libc::ENOSYS))
}

/// The folder of `paths`, items of one folder, and their names as bsdtar takes them after
/// `-C folder --`: bsdtar reads `-C dir` and `@archive` among the names even past `--`, so a
/// name starting with `-` or `@` goes in as `./name`.
pub(crate) fn members(paths: &[PathBuf]) -> (&Path, Vec<OsString>) {
    let dir = paths.first().and_then(|p| p.parent()).unwrap_or(Path::new("."));
    let names = paths
        .iter()
        .map(|p| {
            let name = p.file_name().unwrap_or_default();
            match name.as_encoded_bytes().first() {
                Some(b'-' | b'@') => Path::new(".").join(name).into_os_string(),
                _ => name.to_os_string(),
            }
        })
        .collect();
    (dir, names)
}

/// Delete `path`: into its drive's trash through `trashing`, or for good through
/// [`crate::trash::erase_with_record`], as `plan` says. A path already gone is not an error when
/// trashing. One on a drive without a Recycle Bin is refused with `CrossesDevices`; the caller asks
/// to erase it instead.
pub(crate) fn delete(
    path: &Path,
    plan: crate::bincap::Plan,
    trashing: &mut crate::trash::Trashing,
) -> io::Result<()> {
    match plan {
        crate::bincap::Plan::Erase(asked) => crate::trash::erase_with_record(path, asked, None),
        crate::bincap::Plan::Trash(known) => gone_is_done(trashing.trash(path, known), path),
    }
}

/// [`delete`]'s trashing, into the trash at `root`.
#[cfg(test)]
fn trash_in(root: &Path, path: &Path) -> io::Result<()> {
    gone_is_done(crate::trash::trash_in(root, path), path)
}

/// A trashing's result, with `path` already gone taken as done.
fn gone_is_done(r: io::Result<crate::trash::Trashed>, path: &Path) -> io::Result<()> {
    match r {
        Err(e)
            if e.kind() == io::ErrorKind::NotFound && std::fs::symlink_metadata(path).is_err() =>
        {
            Ok(())
        }
        r => r.map(drop),
    }
}

reprisexdg::names! {
    /// The right-drag menu's choice; a left drop takes the natural one.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum DropOp {
        Copy = "copy",
        Move = "move",
        Shortcut = "link",
    }
}

/// The op the held modifiers force on a drop, the same everywhere a drag
/// lands: Ctrl copies, Shift moves, Alt or Ctrl+Shift makes a shortcut.
/// None when no modifier picks one, so the drop takes its natural op.
pub fn modifier_op(ctrl: bool, shift: bool, alt: bool) -> Option<DropOp> {
    match (ctrl, shift, alt) {
        (_, _, true) | (true, true, false) => Some(DropOp::Shortcut),
        (true, false, false) => Some(DropOp::Copy),
        (false, true, false) => Some(DropOp::Move),
        (false, false, false) => None,
    }
}

impl DropOp {
    /// The error box's title and text when this op on `name` fails with
    /// `error`, which names the entry inside `name` it was met at by its path.
    pub fn failure(self, name: &str, error: &PutError) -> (String, String) {
        let (name, why) = match error.met_in_tree() {
            Some((under, why)) => (Path::new(name).join(under), why),
            None => (name.into(), error.to_string()),
        };
        let (name, why) = (on_a_line(&name.to_string_lossy()), unstopped(&why));
        let text = match self {
            DropOp::Move => tr!("move-failed", name = name, why = why),
            DropOp::Copy => tr!("copy-failed", name = name, why = why),
            DropOp::Shortcut => tr!("shortcut-failed", name = name, why = why),
        };
        (self.failure_title(), text)
    }

    /// [`DropOp::failure`] of an item that did nothing, which stays out whole for the entry `error`
    /// names.
    pub fn whole_failure(self, name: &str, error: &PutError) -> (String, String) {
        let Some((under, why)) = error.met_in_tree() else {
            return self.failure(name, error);
        };
        let (name, item) = (on_a_line(name), on_a_line(&under.to_string_lossy()));
        let why = unstopped(&why);
        let text = match self {
            DropOp::Move => tr!("move-failed-whole", name = name, item = item, why = why),
            DropOp::Copy | DropOp::Shortcut => {
                tr!("copy-failed-whole", name = name, item = item, why = why)
            }
        };
        (self.failure_title(), text)
    }

    /// The error box's title and text when the drive this op wrote to reports `error` after the
    /// items landed ([`crate::jobs::PutEvent::Unflushed`]).
    pub fn unflushed(self, error: &dyn std::fmt::Display) -> (String, String) {
        let why = error.to_string();
        (self.failure_title(), tr!("put-unflushed", why = why.as_str()))
    }

    /// The box naming what this op left out of `name` when it landed ([`LeftOut`]), as its title
    /// and text.
    pub fn left_out(
        self,
        name: &str,
        left: &LeftOut,
    ) -> (String, reprisekit::controls::msgbox::Message) {
        match self == DropOp::Move {
            true => (tr!("left-out-move-title"), left.text(name, true)),
            false => (tr!("left-out-copy-title"), left.text(name, false)),
        }
    }

    /// The box telling that this op on `name`, reported as not responding, landed after all
    /// ([`crate::jobs::PutJob::late`]) but for `left`, as its title and text.
    pub fn landed_late(self, name: &str, left: &LeftOut) -> (String, String) {
        let op = if left.copied_only() { DropOp::Copy } else { self }.name();
        (tr!("landed-late-title", op = op), tr!("landed-late", op = op, name = name))
    }

    /// The title of this op's error box.
    pub fn failure_title(self) -> String {
        match self {
            DropOp::Move => tr!("move-failed-title"),
            DropOp::Copy => tr!("copy-failed-title"),
            DropOp::Shortcut => tr!("shortcut-failed-title"),
        }
    }
}

#[cfg(test)]
mod tests;
