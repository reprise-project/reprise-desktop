//! Printing: the document's pages handed to the shared print path ([`Doc::Pages`]), copied into
//! the job as they are, or, for a page that does not copy and in Print Preview, each drawn at
//! 300 dpi of the place Page Setup gives it. A renderer dies with the thread that started it,
//! and Print Preview and Print draw on threads of their own, so each thread that draws starts
//! its own renderer. A renderer lost to its CPU time over its life is started again for the
//! page, once; one the page itself brought down is not.

use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use repriseapp::print::{Doc, PageCopier, PageDrawer};

use crate::client::{Deadlines, PageError, Program, Session};
use crate::proto::{self, Ask, MAX_AREA, MAX_SIDE, Password};
use crate::turn::Turn;

/// The document of `bytes`, opened with `password`, its pages `sizes` points, to print.
pub fn doc(
    program: Program,
    deadlines: Deadlines,
    bytes: Arc<Vec<u8>>,
    password: Password,
    sizes: Vec<(f32, f32)>,
) -> Doc {
    let page_sizes = sizes.clone();
    let protected = !password.as_str().is_empty();
    let renderer = Arc::new(Renderer {
        program,
        deadlines,
        bytes,
        password,
        session: Mutex::new(None),
    });
    let drawing = renderer.clone();
    let draw: PageDrawer = Arc::new(move |i, px| {
        let size = *page_sizes.get(i as usize)?;
        let ask = ask_for(i, size, px);
        let pixels = drawing.run(&format!("page {}", i + 1), |s| s.render(&ask))?;
        Some(crate::view::canvas((ask.rect[2], ask.rect[3]), pixels))
    });
    let copy: PageCopier = Arc::new(move |pages: Range<u32>, first| {
        let first = u32::try_from(first).ok()?;
        renderer.run("the pages' copy", |s| s.copy(pages.clone(), first))
    });
    Doc::Pages {
        sizes,
        draw,
        copy: Some(copy),
        protected,
    }
}

/// The renderer of the thread that last asked, started again for a thread of another.
struct Renderer {
    program: Program,
    deadlines: Deadlines,
    bytes: Arc<Vec<u8>>,
    password: Password,
    session: Mutex<Option<(ThreadId, Session)>>,
}

impl Renderer {
    /// `ask` answered by this thread's renderer; `what` names it in the log.
    fn run<T>(&self, what: &str, ask: impl Fn(&mut Session) -> Result<T, PageError>) -> Option<T> {
        let mut s = self.session.lock().ok()?;
        let here = std::thread::current().id();
        for attempt in 0..2 {
            if s.as_ref().is_none_or(|(t, _)| *t != here) {
                let args = crate::worker::args(self.bytes.len() as u64);
                match Session::open_unless(
                    &self.program,
                    &args,
                    &self.bytes,
                    &self.password,
                    self.deadlines,
                    &AtomicBool::new(false),
                ) {
                    Ok(opened) => *s = Some((here, opened)),
                    Err(e) => {
                        log::warn!("print: the renderer did not start: {e:?}");
                        *s = None;
                        continue;
                    }
                }
            }
            let (_, session) = s.as_mut()?;
            let e = match ask(session) {
                Ok(answer) => return Some(answer),
                Err(e) => e,
            };
            log::warn!("print: {what} failed, try {}: {e:?}", attempt + 1);
            if session.is_lost() {
                *s = None;
            }
            if !matches!(e, PageError::Spent(_)) {
                return None;
            }
        }
        None
    }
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
        turn: Turn::UP,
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
