//! Your account's picture for Welcome. Each call waits on AccountsService: run it off the loop.

use reprisekit::art::userpic::Picture;
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
use reprisekit::tr;
use std::path::Path;

use crate::acct::{self, Failure, Op};
use crate::picture;
pub use crate::picture::Source;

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

pub fn load_file(path: &Path, px: u32) -> Option<Canvas> {
    picture::load_file(path, px)
}

pub fn not_a_picture(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    tr!(
        "accounts-not-a-picture",
        name = name.to_string_lossy().as_ref()
    )
}

/// Err holds why it failed, None for a password prompt dismissed.
pub fn set(src: &Source) -> Result<(), Option<String>> {
    let you = acct::own().map_err(|e| {
        log::warn!("reading your account: {e}");
        Some(tr!("accounts-own-unreadable"))
    })?;
    let file = picture::save(src).map_err(Some)?;
    let op = Op::Picture {
        path: you.path,
        file,
        you: true,
    };
    acct::apply(&[op], &|_| {}).map_err(|f| match f {
        Failure::Dismissed => None,
        Failure::Text(t) => Some(t),
    })
}
