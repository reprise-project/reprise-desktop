//! Pages are copied into the job as they are, or, for one that does not copy and in Print Preview,
//! drawn at 300 dpi of the place Page Setup gives it. A renderer dies with the thread that started
//! it, so each thread that draws starts its own. One lost to its CPU time over its life is started
//! again for the page, once; one the page itself brought down is not.

use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use repriseapp::print::{Doc, PageCopier, PageDrawer};
use reprisekit::raster::Canvas;

use crate::client::{Deadlines, PageError, Program, Renderer, Session};
use crate::proto::{self, Ask, MAX_AREA, MAX_SIDE, Password};
use crate::turn::Turn;

pub fn doc(
    program: Program,
    deadlines: Deadlines,
    bytes: Arc<Vec<u8>>,
    password: Password,
    sizes: Vec<(f32, f32)>,
) -> Doc {
    let page_sizes = sizes.clone();
    let protected = !password.as_str().is_empty();
    let renderer = Renderer { program, deadlines, bytes, password, session: None };
    let held = Arc::new(Mutex::new((None, renderer)));
    let drawing = held.clone();
    let draw: PageDrawer = Arc::new(move |i, px| {
        let size = *page_sizes.get(i as usize)?;
        let ask = ask_for(i, size, px);
        let pixels = run(&drawing, &format!("page {}", i + 1), |s| s.render(&ask))?;
        Some(Canvas::from_pixels(ask.rect[2], ask.rect[3], pixels))
    });
    let copy: PageCopier = Arc::new(move |pages: Range<u32>, first| {
        let first = u32::try_from(first).ok()?;
        run(&held, "the pages' copy", |s| s.copy(pages.clone(), first))
    });
    Doc::Pages { sizes, draw, copy: Some(copy), protected }
}

/// `what` names the ask in the log. The first of `held` is the thread that last asked.
fn run<T>(
    held: &Mutex<(Option<ThreadId>, Renderer)>,
    what: &str,
    ask: impl Fn(&mut Session) -> Result<T, PageError>,
) -> Option<T> {
    let mut held = held.lock().ok()?;
    let (thread, renderer) = &mut *held;
    let here = Some(std::thread::current().id());
    if *thread != here {
        renderer.session = None;
        *thread = here;
    }
    (renderer.ask(&AtomicBool::new(false), ask))
        .inspect_err(|e| log::warn!("print: {what} failed: {e:?}"))
        .ok()
}

/// All of the page, `size` points, filling `px` with its shape kept, within the renderer's limits.
pub fn ask_for(page: u32, size: (f32, f32), px: (u32, u32)) -> Ask {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let mut scale = (f64::from(px.0) / w).min(f64::from(px.1) / h);
    scale = scale.min(f64::from(MAX_SIDE) / w.max(h));
    scale = scale.min((MAX_AREA as f64 / (w * h)).sqrt());
    let mut scale = scale as f32;
    let fits = |s: f32| {
        let (pw, ph) = proto::page_px(size, s);
        pw <= MAX_SIDE && ph <= MAX_SIDE && u64::from(pw) * u64::from(ph) <= MAX_AREA
    };
    while !fits(scale) {
        scale *= 0.999;
    }
    let (pw, ph) = proto::page_px(size, scale);
    Ask { page, scale, rect: [0, 0, pw, ph], turn: Turn::UP }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_asked_for_whole_at_the_size_of_its_place() {
        let a = ask_for(2, (612.0, 792.0), (2550, 3300));
        assert_eq!((a.page, a.rect), (2, [0, 0, 2550, 3300]));
        assert!(a.fits((612.0, 792.0)));
        let wide = ask_for(0, (612.0, 792.0), (5000, 3300));
        assert_eq!(wide.rect[3], 3300, "the shape kept, the height filled");
    }

    #[test]
    fn a_huge_place_is_held_to_the_renderer_limits() {
        let poster = (14_400.0, 14_400.0);
        let a = ask_for(0, poster, (60_000, 60_000));
        assert!(a.fits(poster), "{a:?}");
        assert!(a.rect[2] <= MAX_SIDE && a.area() <= MAX_AREA);
    }
}
