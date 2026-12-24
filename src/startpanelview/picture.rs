//! The user picture and full name, read off the loop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::compositor::State;
use crate::raster::Canvas;

use super::PICTURE;

pub(super) fn picture_paths(home: Option<&Path>, user: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = home.map(|h| h.join(".face")).into_iter().collect();
    if !user.is_empty() && !user.contains('/') {
        v.push(Path::new("/var/lib/AccountsService/icons").join(user));
    }
    v
}

/// None in tests, so no test shows the user's picture.
fn user_picture_paths() -> Vec<PathBuf> {
    #[cfg(test)]
    return Vec::new();
    #[cfg(not(test))]
    picture_paths(
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
        &crate::lock::current_user(),
    )
}

/// The icon cache takes no file without an extension, which the picture files are.
pub(crate) fn read_picture(path: &Path) -> Option<Vec<u8>> {
    const MAX_BYTES: u64 = 4 << 20;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}

/// A shrink decodes row by row into the small size; a grow, or an interlaced picture the row
/// decoder refuses, decodes whole and is resampled.
pub(crate) fn picture_at(bytes: &[u8], w: u32, h: u32) -> Result<Canvas, String> {
    use reprisekit::icontheme::{png_to_canvas, png_to_canvas_resampled};
    match png_to_canvas_resampled(bytes, 4096, |_, _| (w, h)) {
        Ok(c) if (c.width, c.height) == (w, h) => Ok(c),
        _ => Ok(png_to_canvas(bytes, 4096)?.resample_box(w, h)),
    }
}

/// Any local user sets the picture the login screen decodes, so a panic counts as a failed
/// decode and leaves the stock picture.
pub(crate) fn decode_picture(
    bytes: &[u8],
    decode: impl FnOnce(&[u8]) -> Result<Canvas, String>,
) -> Result<Canvas, String> {
    crate::crash::guarded(|| decode(bytes)).unwrap_or_else(|_| Err("the decoder panicked".into()))
}

pub(super) fn read_pictures(paths: &[PathBuf], sizes: &[i32]) -> Vec<(i32, Option<Canvas>)> {
    let found = paths.iter().find_map(|p| {
        let bytes = read_picture(p)?;
        (sizes.iter())
            .map(|&px| decode_picture(&bytes, |b| picture_at(b, px as u32, px as u32)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| log::debug!("user picture {}: {e}", p.display()))
            .ok()
    });
    match found {
        Some(found) => sizes
            .iter()
            .copied()
            .zip(found.into_iter().map(Some))
            .collect(),
        None => sizes.iter().map(|&px| (px, None)).collect(),
    }
}

/// Read on a file job: `~/.face` lives in home, which may be a mount that never answers.
#[derive(Default)]
pub struct UserPictures {
    /// By device pixels; None where the read found no picture.
    read: HashMap<i32, Option<Canvas>>,
    reads: crate::fsjobs::Reads,
}

impl UserPictures {
    /// None before any read at that size.
    pub(super) fn at(&self, px: i32) -> Option<Option<&Canvas>> {
        self.read.get(&px).map(Option::as_ref)
    }

    /// While `px` is still unread, the largest picture read at another size, resampled. None shows
    /// avatar-default.
    pub(super) fn shown(&self, px: i32) -> Option<Canvas> {
        match self.at(px) {
            Some(found) => found.cloned(),
            None => (self.read.values().flatten())
                .max_by_key(|c| c.width)
                .map(|c| c.resample_box(px as u32, px as u32)),
        }
    }

    pub(crate) fn largest(&self) -> Option<Canvas> {
        (self.read.values().flatten())
            .max_by_key(|c| c.width)
            .cloned()
    }

    /// None while a read runs and is not stuck.
    pub(super) fn start(&mut self, mut sizes: Vec<i32>, now: Instant) -> Option<(u64, Vec<i32>)> {
        let id = self.reads.start(now, ())?;
        sizes.sort_unstable();
        sizes.dedup();
        Some((id, sizes))
    }

    /// False when a newer read landed first.
    pub(super) fn land(&mut self, id: u64, found: Vec<(i32, Option<Canvas>)>) -> bool {
        let current = self.reads.land(id);
        if current {
            self.read.extend(found);
        }
        current
    }
}

impl State {
    /// At `sizes` device pixels, with the user's full name. Each Start open and lock reads again.
    pub fn read_user_pictures(&mut self, sizes: Vec<i32>) {
        let Some((id, sizes)) = self.start_pictures.start(sizes, Instant::now()) else {
            return;
        };
        self.spawn_fs_job(move || {
            let paths = user_picture_paths();
            let found = read_pictures(&paths, &sizes);
            let renamed = reprisefs::sysinfo::reread_own_name();
            Box::new(move |state: &mut State| {
                // The name is kept whichever read landed last.
                if renamed {
                    state.show_user_name();
                }
                if state.start_pictures.land(id, found) {
                    crate::lockview::user_read(state);
                    state.show_start_picture();
                }
            })
        });
    }

    /// After an account changed.
    pub fn read_user_name(&mut self) {
        self.spawn_fs_job(|| {
            let renamed = reprisefs::sysinfo::reread_own_name();
            Box::new(move |state: &mut State| {
                if renamed {
                    state.show_user_name();
                }
            })
        });
    }

    /// A Start menu needs no call: it writes its rows anew at each open.
    pub(crate) fn show_user_name(&mut self) {
        if let Some(p) = self.start_panel.as_mut() {
            p.model.user = crate::lock::shown_name();
            self.redraw_start_panel();
            self.relist_start_places();
        }
        crate::lockview::user_read(self);
        self.rescan_desktop();
    }

    pub(crate) fn show_start_picture(&mut self) {
        let Some(p) = self.start_panel.as_ref() else {
            return;
        };
        let px = PICTURE * self.draw_scale_at(Some(&p.output)).max(1);
        let picture = self.start_user_picture(px);
        if let Some(p) = self.start_panel.as_mut()
            && p.model.user_picture != picture
        {
            p.model.user_picture = picture;
            self.redraw_start_panel();
        }
    }

    /// Without one, Blue shows the stock picture its lock and login screen give the user.
    pub(super) fn start_user_picture(&mut self, px: i32) -> Option<Canvas> {
        if let Some(p) = self.start_pictures.shown(px) {
            return Some(p);
        }
        if self.config.interface == reprisekit::interface::Interface::Blue {
            use reprisekit::art::userpic::{ALL, draw};
            let stock = crate::lock::stock_pictures().of(&crate::lock::current_user());
            return Some(draw(ALL[stock], px as u32));
        }
        super::lists::unread(&mut self.icons, "avatar-default", px)
    }

    /// Reads the user picture ahead at the Start sizes of each of draw `scales`.
    pub fn warm_user_pictures(&mut self, scales: &[i32]) {
        self.read_user_pictures(scales.iter().map(|n| PICTURE * n).collect());
    }
}
