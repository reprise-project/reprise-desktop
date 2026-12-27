use std::io;
use std::path::{Path, PathBuf};

use super::*;

use repriseapp::print::cups::{SYSTEM_LPOPTIONS, lpoptions_path};
pub(super) use repriseapp::print::cups::{own_default_in, system_lpoptions_text};

/// The folders whose lpoptions name a default: the user's, then the system's.
pub fn lpoptions_folders() -> Vec<PathBuf> {
    let user = lpoptions_path().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    user.into_iter().chain([PathBuf::from(SYSTEM_LPOPTIONS)]).collect()
}

/// `text` with its `Default` line naming `name`. Other lines, other
/// destinations' options included, stay as they are.
pub fn with_user_default(text: &str, name: &str) -> String {
    let mut out = String::new();
    for l in text.lines() {
        match l.trim().strip_prefix("Default ") {
            // The options after the destination are its own; they move
            // to a Dest line so they stay with it.
            Some(rest) => {
                let mut parts = rest.splitn(2, char::is_whitespace);
                let dest = parts.next().unwrap_or_default();
                if let Some(opts) = parts.next().map(str::trim).filter(|o| !o.is_empty()) {
                    out.push_str(&format!("Dest {dest} {opts}\n"));
                }
            }
            None => {
                out.push_str(l);
                out.push('\n');
            }
        }
    }
    format!("Default {name}\n{out}")
}

/// The lpoptions `user` once `old` and its instances are called `new`. The file `system` is not the
/// user's to write, so a default that only it names becomes the user's own.
pub(super) fn with_renamed(user: &str, system: &str, old: &str, new: &str) -> String {
    let line = |l: &str| {
        let (kind, dest) = l.trim().split_once(char::is_whitespace)?;
        let rest = dest.trim_start().strip_prefix(old)?;
        let named = rest.is_empty() || rest.starts_with(['/', ' ', '\t']);
        (named && ["Default", "Dest"].contains(&kind)).then(|| format!("{kind} {new}{rest}"))
    };
    let own: String = user
        .split_inclusive('\n')
        .map(|l| match line(l) {
            Some(renamed) => renamed + "\n",
            None => l.to_string(),
        })
        .collect();
    match own_default_in(&own, system).as_deref() == Some(old) {
        true => with_user_default(&own, new),
        false => own,
    }
}

pub(super) fn own_lpoptions() -> Result<PathBuf> {
    lpoptions_path().ok_or_else(|| Error::Refused(tr!("cups-no-home")))
}

/// An absent file reads as empty; one that does not read is an error.
pub(super) fn read_lpoptions(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        r => r.map_err(|e| not_saved(&e)),
    }
}

/// A file that does not read is an error and stays as it is.
pub(super) fn edit_lpoptions(path: &Path, edit: impl FnOnce(&str) -> String) -> Result<()> {
    let edited = reprisefs::ops::locked_edit(path, false, |text| {
        Ok::<_, std::convert::Infallible>(edit(text))
    });
    match edited {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(never)) => match never {},
        Err(e) => Err(not_saved(&e)),
    }
}

fn not_saved(e: &io::Error) -> Error {
    Error::Refused(tr!("cups-default-not-saved", why = reprisekit::ioerr::why(e)))
}
