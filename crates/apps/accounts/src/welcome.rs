//! Your account's picture for Welcome. Each call waits on AccountsService: run it off the loop.

use reprisekit::art::userpic::Picture;
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
use reprisekit::tr;
use std::path::Path;

use crate::acct::{self, Failure, Op};
use crate::picture;
pub use crate::picture::{Source, draw, load_file};

/// With the [`Picture`] when it is a stock one; None when AccountsService does not answer.
pub fn face(interface: Interface, px: u32) -> Option<(Canvas, Option<Picture>)> {
    match acct::own() {
        Ok(u) => Some(picture::own(&u, interface, px)),
        Err(e) => {
            log::warn!("reading your account: {e}");
            None
        }
    }
}

pub fn not_a_picture(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    tr!("accounts-not-a-picture", name = name.to_string_lossy().as_ref())
}

pub(crate) fn unread(e: &zbus::Error) -> String {
    match reprisebus::error::not_installed(e) {
        true => tr!("accounts-picture-no-service"),
        false => tr!("accounts-own-unreadable"),
    }
}

/// Err holds why it failed, None for a password prompt dismissed.
pub fn set(src: &Source) -> Result<(), Option<String>> {
    let you = acct::own().map_err(|e| {
        log::warn!("reading your account: {e}");
        Some(unread(&e))
    })?;
    let file = picture::save(src).map_err(Some)?;
    let op = Op::Picture { path: you.path, file, you: true };
    acct::apply(&[op]).map_err(Failure::text)
}
