//! The modes that read an AppImage inside the thumbnailers' jail.

use std::ffi::OsString;
use std::path::Path;

use reprisefs::appimage;
use reprisekit::icontheme::decode_file;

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
