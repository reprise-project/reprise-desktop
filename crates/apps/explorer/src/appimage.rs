//! The modes that read an AppImage inside the thumbnailers' jail, and the one that adds one to the
//! Start menu with no folder window.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::Explorer;
use repriseapp::{Ctx, Reply};
use reprisefs::appimage;
use reprisekit::icontheme::decode_file;

impl Explorer {
    /// [`appimage::ADD_FLAG`] on the file at `path`: a box says where the Start menu has it, or why
    /// not.
    pub(crate) fn add_appimage(&mut self, path: PathBuf, ctx: &mut Ctx) -> Reply {
        self.spawn_job(ctx, move || {
            let done = match appimage::is_own_image(&path) {
                true => appimage::add(&path),
                false => Err(std::io::ErrorKind::InvalidData.into()),
            };
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match done {
                Ok(added) => ex.start_menu_changed(path, Some(added), ctx),
                Err(e) => {
                    let (title, text) = appimage::failed_box(&path, &e);
                    ex.message_box(&title, text, ctx)
                }
            })
        });
        Reply::none()
    }
}

/// Runs [`appimage::ICON_FLAG`] or [`appimage::ENTRY_FLAG`], `args` starting with the flag.
pub(crate) fn serve(args: &[OsString]) -> Result<(), String> {
    match args {
        [_, file] => {
            let text = appimage::entry_text(Path::new(file)).map_err(|e| e.to_string())?;
            print!("{}", text.unwrap_or_default());
            Ok(())
        }
        [_, edge, file, out] => {
            let edge = (edge.to_str().and_then(|e| e.parse::<i32>().ok()))
                .ok_or("EDGE is a number")?
                .clamp(1, reprisefs::thumbnailers::MAX_SIDE as i32);
            // The jail's scratch folder.
            let scratch = std::env::current_dir().map_err(|e| e.to_string())?;
            let icon = appimage::icon(Path::new(file), &scratch, |f| decode_file(f, edge, 1))
                .map_err(|e| e.to_string())?
                .ok_or("it holds no icon")?;
            std::fs::write(out, reprisekit::raster::to_png_with_alpha(&icon))
                .map_err(|e| e.to_string())
        }
        _ => Err("usage: --appimage-icon EDGE FILE OUT, or --appimage-entry FILE".into()),
    }
}
