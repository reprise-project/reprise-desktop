//! Printing: the document's pages handed to the shared print path ([`Doc::Pages`]), each drawn
//! at 300 dpi of the place Page Setup gives it. A renderer dies with the thread that started
//! it, and Print Preview and Print draw on threads of their own, so each thread that draws
//! starts its own renderer. A renderer lost to its CPU time over its life is started again for
//! the page, once; one the page itself brought down is not.

use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use repriseapp::print::{Doc, PageDrawer};

use crate::client::{Deadlines, PageError, Program, Session};
use crate::proto::{self, Ask, MAX_AREA, MAX_SIDE};

/// The document of `bytes`, its pages `sizes` points, to print.
pub fn doc(
    program: Program,
    deadlines: Deadlines,
    bytes: Arc<Vec<u8>>,
    sizes: Vec<(f32, f32)>,
) -> Doc {
    let page_sizes = sizes.clone();
    let session: Mutex<Option<(ThreadId, Session)>> = Mutex::new(None);
    let draw: PageDrawer = Arc::new(move |i, px| {
        let size = *page_sizes.get(i as usize)?;
        let ask = ask_for(i, size, px);
        let mut s = session.lock().ok()?;
        let here = std::thread::current().id();
        for attempt in 0..2 {
            if s.as_ref().is_none_or(|(t, _)| *t != here) {
                let args = crate::worker::args(bytes.len() as u64);
                match Session::open(&program, &args, &bytes, deadlines) {
                    Ok(opened) => *s = Some((here, opened)),
                    Err(e) => {
                        log::warn!("print: the renderer did not start: {e:?}");
                        *s = None;
                        continue;
                    }
                }
            }
            let (_, session) = s.as_mut()?;
            let e = match session.render(&ask) {
                Ok(pixels) => {
                    return Some(crate::view::canvas((ask.rect[2], ask.rect[3]), pixels));
                }
                Err(e) => e,
            };
            log::warn!(
                "print: page {} not drawn, try {}: {e:?}",
                i + 1,
                attempt + 1
            );
            if session.is_lost() {
                *s = None;
            }
            if !matches!(e, PageError::Spent(_)) {
                return None;
            }
        }
        None
    });
    Doc::Pages { sizes, draw }
}

/// The whole of page `page`, `size` points, drawn to fill `px` with its shape kept, held to
/// the renderer's limits.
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
    Ask {
        page,
        scale,
        rect: [0, 0, pw, ph],
    }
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
