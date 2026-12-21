//! `reprise-docview --thumbnail EDGE INPUT OUTPUT`: the first page of the PDF at INPUT, drawn by
//! the confined renderer and fitted inside an EDGE square, written to OUTPUT as a PNG. The
//! freedesktop thumbnailer entry `data/thumbnailers/reprise-docview.thumbnailer` runs it.

use std::ffi::OsString;
use std::path::Path;

use reprisekit::raster::Canvas;

use crate::client::{DEADLINES, Program, Session};
use crate::proto::{self, Ask};
use crate::render::{Args, Limits};
use crate::turn::Turn;

pub const FLAG: &str = "--thumbnail";

/// The renderer's CPU time. Well under the jail's deadline, so a page too heavy to draw ends
/// the renderer and the run fails, which the thumbnail cache keeps, rather than timing out.
const CPU_SECONDS: u64 = 5;
const _: () = assert!(2 * CPU_SECONDS <= reprisefs::thumbnailers::DEADLINE.as_secs());

/// Runs the mode with the arguments after [`FLAG`]; the exit code.
pub fn main(args: &[OsString]) -> i32 {
    match run(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("reprise-docview {FLAG}: {e}");
            1
        }
    }
}

fn run(args: &[OsString]) -> Result<(), String> {
    let [edge, input, output] = args else {
        return Err(format!("usage: {FLAG} EDGE INPUT OUTPUT"));
    };
    let edge = (edge.to_str().and_then(|e| e.parse::<u32>().ok()))
        .ok_or("EDGE is a number")?
        .clamp(1, reprisefs::thumbnailers::MAX_SIDE);
    let file = reprisefs::ops::open_regular(Path::new(input)).map_err(|e| e.to_string())?;
    let most = repriseapp::decode::Budget::THUMBNAIL.file;
    let bytes = repriseapp::decode::read_capped_from(file, most).map_err(|e| e.to_string())?;
    let args = Args {
        limits: Limits {
            file: bytes.len() as u64,
            cpu_seconds: CPU_SECONDS,
        },
        faces: crate::fonts::system().to_vec(),
    };
    let page = first_page(&Program::this(), &args, &bytes, edge)?;
    std::fs::write(output, reprisekit::raster::to_png(&page)).map_err(|e| e.to_string())
}

/// The first page of the PDF `bytes`, drawn by `program` with `args` and fitted inside an
/// `edge` square.
pub fn first_page(
    program: &Program,
    args: &Args,
    bytes: &[u8],
    edge: u32,
) -> Result<Canvas, String> {
    let mut s = Session::open(program, args, bytes, DEADLINES).map_err(|e| format!("{e:?}"))?;
    let &(w, h) = s.doc.pages.first().ok_or("no pages")?;
    let scale = edge as f32 / w.max(h);
    let (pw, ph) = proto::page_px((w, h), scale);
    let (pw, ph) = (pw.min(edge), ph.min(edge));
    let ask = Ask {
        page: 0,
        scale,
        rect: [0, 0, pw, ph],
        turn: Turn::UP,
    };
    let px = s.render(&ask).map_err(|e| format!("{e:?}"))?;
    Ok(Canvas::from_pixels(pw, ph, px))
}
