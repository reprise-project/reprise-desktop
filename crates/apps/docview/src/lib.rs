//! Document Viewer: a PDF's pages in one scrolled column, zoomed to the page, to the width or in
//! steps, with page thumbnails and the outline beside them, printed through the shared print
//! path. The file is read and drawn by a confined renderer ([`render`]), never by the viewer.

reprisekit::strings!("docview");

pub mod client;
mod fonts;
mod outline;
pub mod print;
pub mod proto;
pub mod render;
pub mod view;
pub mod worker;

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;

use std::ffi::OsString;

/// The name the viewer runs as, and the renderer too.
pub const PROGRAM: &str = "reprise-docview";

/// Runs the program; `args` are the command line after its name: the file to show, or
/// `--render` and the renderer's arguments.
pub fn main(args: Vec<OsString>) {
    if args.first().is_some_and(|a| a == "--render") {
        std::process::exit(render::main(&args[1..]));
    }
}
