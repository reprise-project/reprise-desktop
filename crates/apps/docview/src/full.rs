//! View > Full Screen, F11 or F5: the current page alone on black, as large as the screen holds
//! it. The arrows, Space, Page Up and Down, Enter, Backspace, Home and End, a click and the wheel
//! go from page to page, and Esc, F11 or F5 ends it on the page shown. The zoom, the two-page view
//! and the bars come back with the window.

use super::*;
use crate::menu::{row, title};
use crate::pages::Frame;
use crate::view::{POINT, max_ratio};
use repriseapp::{BTN_LEFT, KeyInput, PointerInput};
use reprisekit::controls::imageview;
use reprisekit::controls::pagecolumn::{self, Spread};
use reprisekit::pointer::{Nav, WHEEL_ROWS, nav_button};
use reprisekit::textedit::keysym;

impl Viewer {
    pub(crate) fn full_screen(&mut self, on: bool) -> Reply {
        self.full = on;
        self.bar.close();
        self.focus = Focus::Pages;
        self.commands.blur();
        self.hide_tip();
        self.wheel_rows = 0;
        self.selecting = None;
        self.side_release();
        self.pages.release();
        self.find = None;
        self.seek = None;
        self.copying = None;
        self.follow_head = false;
        self.resume = Some(self.current);
        Reply {
            fullscreen: Some(on),
            ..Reply::redraw_all()
        }
    }

    /// The current page alone, fitted to the window and centred in it.
    pub(crate) fn full_frame(&self, ctx: &Ctx) -> Option<Frame> {
        let doc = self.doc.as_ref()?;
        let page = doc.shown.get(self.current..=self.current)?;
        let (area, d) = (self.client(ctx), self.d());
        let room = area.scaled_by(d);
        let fit = pagecolumn::fit_page(page, Spread::One, (room.width, room.height), 0.0, 0.0);
        let most = max_ratio(page, f64::from(page[0].1), d) * POINT * d;
        let scale = fit.min(most);
        let mut col = pagecolumn::pages(page, Spread::One, scale, 0.0, 0.0);
        let r = col.rects[0];
        let at = (
            (room.width - r.width) / 2 - r.x,
            (room.height - r.height) / 2 - r.y,
        );
        col.rects = vec![r; doc.shown.len()];
        let mut screen = scroller();
        screen.size = (room.width.max(1) as u32, room.height.max(1) as u32);
        let cm = ctx.theme.controls();
        Some(Frame {
            lay: imageview::layout_at(&screen, area, self.scale, d, &cm),
            col,
            scale,
            origin: (room.x + at.0, room.y + at.1),
            gap: 0,
            turn: doc.turn,
            only: Some(self.current),
        })
    }

    /// Goes `by` pages on, held to the first and the last.
    fn turn_page(&mut self, by: isize, ctx: &Ctx) -> Reply {
        let last = self.page_count().saturating_sub(1);
        let to = self.current.saturating_add_signed(by).min(last);
        if to == self.current {
            return Reply::none();
        }
        self.go_to(to, ctx);
        Reply::redraw()
    }

    pub(crate) fn full_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Reply {
        let by = match k.sym {
            keysym::ESCAPE | keysym::F5 | keysym::F11 => return self.full_screen(false),
            keysym::SPACE if k.mods.shift => -1,
            keysym::LEFT | keysym::KP_LEFT | keysym::UP | keysym::KP_UP => -1,
            keysym::PAGE_UP | keysym::KP_PAGE_UP | keysym::BACKSPACE => -1,
            keysym::RIGHT | keysym::KP_RIGHT | keysym::DOWN | keysym::KP_DOWN => 1,
            keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN | keysym::SPACE => 1,
            keysym::RETURN | keysym::KP_ENTER => 1,
            _ => {
                let rows = [row::FIRST, row::LAST, row::ROTATE_LEFT, row::ROTATE_RIGHT];
                return match input::accel(k.sym, k.mods) {
                    Some((title::VIEW, r)) if rows.contains(&r) => {
                        self.command(title::VIEW, r, ctx)
                    }
                    _ => Reply::none(),
                };
            }
        };
        self.turn_page(by, ctx)
    }

    pub(crate) fn full_pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        match p {
            PointerInput::Press { button, .. } => match nav_button(button) {
                Some(Nav::Back) => self.turn_page(-1, ctx),
                Some(Nav::Forward) => self.turn_page(1, ctx),
                None if button == BTN_LEFT => self.turn_page(1, ctx),
                None => Reply::none(),
            },
            PointerInput::Scroll { rows, .. } => {
                self.wheel_rows += rows;
                let by = self.wheel_rows / WHEEL_ROWS;
                self.wheel_rows %= WHEEL_ROWS;
                self.turn_page(by as isize, ctx)
            }
            _ => Reply::none(),
        }
    }
}
