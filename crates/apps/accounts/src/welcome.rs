//! What Welcome shares with User Accounts: your account's picture, read and set as the Picture
//! tab does. Each call waits on AccountsService, so the host makes it off its loop.

use reprisekit::art::userpic::Picture;
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
use reprisekit::tr;
use std::path::Path;

use crate::acct::{self, Failure, Op};
use crate::picture;
pub use crate::picture::Source;

/// Your account's picture at `px`, as the Picture tab shows it under `interface`, with the stock
/// picture it is when it is one; None when AccountsService does not answer.
pub fn face(interface: Interface, px: u32) -> Option<(Canvas, Option<Picture>)> {
    match acct::own() {
        Ok(u) => Some(picture::own(&u, interface, px)),
        Err(e) => {
            log::warn!("reading your account: {e}");
            None
        }
    }
}

/// `path` cut to its middle square at `px`; None when it is no picture Reprise reads.
pub fn load_file(path: &Path, px: u32) -> Option<Canvas> {
    picture::load_file(path, px)
}

/// Why a browsed file at `path` is not taken as a picture.
pub fn not_a_picture(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    tr!(
        "accounts-not-a-picture",
        name = name.to_string_lossy().as_ref()
    )
}

/// Make `src` your account's picture, saved as the Picture tab saves it. Err holds why it
/// failed, or None for a password prompt dismissed.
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
