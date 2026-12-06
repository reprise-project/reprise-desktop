//! Keys and the pointer in the main window.

use super::*;
use menu::{row, title};
use repriseapp::{BTN_LEFT, KeyInput, PointerInput};
use reprisekit::controls::imageview::{self, LINE};
use reprisekit::controls::menubar::{Action, Key};
use reprisekit::controls::statusbar;
use reprisekit::pointer::{Nav, WHEEL_ROWS, nav_button};
use reprisekit::textedit::keysym;

/// The menu row key `sym` stands for, with Ctrl held or not. Home and End take Ctrl or not.
pub(crate) fn accel(sym: u32, ctrl: bool) -> Option<(usize, usize)> {
    match sym {
        keysym::HOME | keysym::KP_HOME => return Some((title::VIEW, row::FIRST)),
        keysym::END | keysym::KP_END => return Some((title::VIEW, row::LAST)),
        keysym::F3 => return Some((title::EDIT, row::FIND_NEXT)),
        _ => {}
    }
    if ctrl {
        return Some(match sym | 0x20 {
            0x6f => (title::FILE, row::OPEN),
            0x66 => (title::EDIT, row::FIND),
            0x63 => (title::EDIT, row::COPY),
            0x61 => (title::EDIT, row::SELECT_ALL),
            0x70 => (title::FILE, row::PRINT),
            0x67 => (title::VIEW, row::GO_TO),
            0x30 => (title::VIEW, row::ACTUAL),
            0x31 => (title::VIEW, row::FIT_PAGE),
            0x32 => (title::VIEW, row::FIT_WIDTH),
            0x2b | 0x3d | keysym::KP_ADD => (title::VIEW, row::ZOOM_IN),
            0x2d | keysym::KP_SUBTRACT => (title::VIEW, row::ZOOM_OUT),
            _ => return None,
        });
    }
    Some(match sym {
        keysym::LEFT | keysym::KP_LEFT => (title::VIEW, row::PREVIOUS),
        keysym::RIGHT | keysym::KP_RIGHT => (title::VIEW, row::NEXT),
        _ => return None,
    })
}

impl Viewer {
    fn key(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        if matches!(k.sym, keysym::CONTROL_L | keysym::CONTROL_R) {
            self.ctrl = true;
            return Reply::none();
        }
        if matches!(k.sym, keysym::ALT_L | keysym::ALT_R) {
            self.alt_arm.press_alt();
            return Reply::none();
        }
        self.alt_arm.interrupt();
        if let Some(r) = self.bar_key(&k, ctx) {
            return r;
        }
        if matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB) && !k.mods.ctrl && !k.mods.alt {
            return self.tab(k.mods.shift || k.sym == keysym::ISO_LEFT_TAB);
        }
        let on_part = match self.focus {
            Focus::Field => self.field_key(&k, ctx),
            Focus::Side if !k.mods.ctrl => self.side_key(k.sym, ctx),
            _ => None,
        };
        if let Some(r) = on_part {
            return r;
        }
        if k.sym == keysym::ESCAPE && (self.seek.is_some() || self.copying.is_some()) {
            self.seek = None;
            self.copying = None;
            return Reply::none();
        }
        if k.mods.shift
            && let Some(r) = self.extend_key(k.sym, k.mods.ctrl, ctx)
        {
            return r;
        }
        if !k.mods.ctrl
            && let Some(r) = self.scroll_key(k.sym, k.mods.shift, ctx)
        {
            return r;
        }
        match accel(k.sym, k.mods.ctrl) {
            Some((t, r)) => self.command(t, r, ctx),
            None => Reply::none(),
        }
    }

    /// The arrows, Page Up and Down and Space scroll the pages.
    fn scroll_key(&mut self, sym: u32, shift: bool, ctx: &Ctx) -> Option<Reply> {
        let f = self.frame(ctx)?;
        let line = imageview::device(LINE, self.d());
        let page = (f.lay.device_view().height - line).max(line);
        let by = match sym {
            keysym::UP | keysym::KP_UP => -line,
            keysym::DOWN | keysym::KP_DOWN => line,
            keysym::PAGE_UP | keysym::KP_PAGE_UP => -page,
            keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => page,
            keysym::SPACE if shift => -page,
            keysym::SPACE => page,
            _ => return None,
        };
        Some(match self.pages.pan(0, by, &f.lay) {
            true => {
                self.scrolled(ctx);
                Reply::redraw()
            }
            false => Reply::none(),
        })
    }

    /// Tab walks the pages, the page field and the sidebar; Shift+Tab walks back.
    fn tab(&mut self, back: bool) -> Reply {
        let mut parts = vec![Focus::Pages];
        if self.doc.is_some() {
            parts.push(Focus::Field);
            if self.side.is_some() {
                parts.push(Focus::Side);
            }
        }
        let at = parts.iter().position(|p| *p == self.focus).unwrap_or(0);
        let n = parts.len();
        let next = parts[if back { (at + n - 1) % n } else { (at + 1) % n }];
        if next == Focus::Field {
            self.field.enter();
        } else {
            self.field.leave();
        }
        self.focus = next;
        Reply::redraw()
    }

    /// The menu bar's keys: F10, Escape and the arrows while it is active, Alt+letter.
    fn bar_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt)?;
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        match self.bar.key(bar_key, &lay, &ctx.text, &ctx.theme, px) {
            Action::Chosen { title, row, .. } => Some(self.command(title, row, ctx)),
            Action::Redraw => Some(Reply::redraw()),
            Action::Ignored | Action::Passed => None,
        }
    }

    fn key_up(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        if matches!(k.sym, keysym::CONTROL_L | keysym::CONTROL_R) {
            self.ctrl = false;
            return Reply::none();
        }
        if matches!(k.sym, keysym::SHIFT_L | keysym::SHIFT_R) {
            self.alt_arm.interrupt();
            return self.shift_up();
        }
        if k.sym != keysym::ALT_L && k.sym != keysym::ALT_R {
            self.alt_arm.interrupt();
            return Reply::none();
        }
        if !self.alt_arm.release_alt() {
            return Reply::none();
        }
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        self.bar.key(Key::Activate, &lay, &ctx.text, &ctx.theme, px);
        Reply::redraw()
    }

    fn lit(&self, changed: bool, ctx: &Ctx) -> Reply {
        if changed && ctx.styled() {
            Reply::redraw()
        } else {
            Reply::none()
        }
    }

    /// A left press: the menu bar, the toolbar, the sidebar, the grip, then the pages, which
    /// take the keyboard.
    fn press(&mut self, p: PointerInput, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let (blay, px) = (self.bar_layout(ctx), ctx.theme.fonts.size_px);
        match self.bar.press(x, y, &blay, &ctx.text, &ctx.theme, px) {
            Action::Chosen { title, row, .. } => return self.command(title, row, ctx),
            Action::Redraw => return Reply::redraw(),
            Action::Passed => {
                return Reply {
                    redraw: true,
                    ..self.pointer(p, ctx)
                };
            }
            Action::Ignored => {}
        }
        let was = self.focus;
        if let Some(r) = self.toolbar_press(x, y, ctx) {
            return r;
        }
        if self.focus == Focus::Field {
            self.field.leave();
        }
        if let Some(r) = self.side_press(x, y, ctx) {
            return r;
        }
        if let Some((bar, r)) = self.status(ctx)
            && statusbar::hit_grip(&bar, r, x, y)
        {
            return Reply::resize();
        }
        self.focus = Focus::Pages;
        let shift = matches!(p, PointerInput::Press { mods, .. } if mods.shift);
        let in_view = self.frame(ctx).is_some_and(|f| f.lay.view.contains(x, y));
        let had = self.selection.is_some();
        let clicks = match p {
            PointerInput::Press { time, .. } if in_view => {
                self.clicks.press(ctx.theme.metrics.click(x, y, time))
            }
            _ => 1,
        };
        if in_view && self.press_text(x, y, shift, clicks, ctx) {
            return Reply::redraw();
        }
        let moved = match self.frame(ctx) {
            Some(f) => self.pages.press(x, y, &f.lay),
            None => false,
        };
        let moved = moved || had != self.selection.is_some();
        if moved {
            self.scrolled(ctx);
        }
        match moved || was != self.focus {
            true => Reply::redraw(),
            false => Reply::none(),
        }
    }

    pub(crate) fn pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        if matches!(p, PointerInput::Press { .. }) {
            self.alt_arm.interrupt();
        }
        match p {
            PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                ..
            } => self.press(p, x, y, ctx),
            PointerInput::Press { button, .. } => match nav_button(button) {
                Some(Nav::Back) => self.command(title::VIEW, row::PREVIOUS, ctx),
                Some(Nav::Forward) => self.command(title::VIEW, row::NEXT, ctx),
                None => Reply::none(),
            },
            PointerInput::Release { x, y, button, .. } => {
                if button == BTN_LEFT
                    && let Some(r) = self.toolbar_release(x, y, ctx)
                {
                    return r;
                }
                if self.selecting.is_some() {
                    return self.drag_ended();
                }
                let side = self.side_release();
                let lit = self.pages.release();
                match side {
                    true => Reply::redraw(),
                    false => self.lit(lit, ctx),
                }
            }
            PointerInput::Leave => {
                let picked = self.drag_ended();
                let tools = self.toolbar_leave();
                let title = self.bar.leave();
                let lit = self.pages.leave() | self.thumbs.leave() | title;
                let r = match tools {
                    true => Reply::redraw(),
                    false => self.lit(lit, ctx),
                };
                r.and(picked)
            }
            PointerInput::Motion { x, y } => self.motion(x, y, ctx),
            PointerInput::Scroll { x, y, rows } => self.wheel(x, y, rows, ctx),
            PointerInput::ScrollAcross { .. } | PointerInput::Wheel { .. } => Reply::none(),
        }
    }

    fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let blay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        if self.bar.open.is_some() {
            self.bar.motion(x, y, &blay, &ctx.text, &ctx.theme, px);
            return Reply::redraw();
        }
        if self.selecting.is_some() {
            let tick = self.drag_text(x, y, ctx);
            return Reply {
                tick,
                ..Reply::redraw()
            };
        }
        let title = self.bar.hover(x, y, &blay);
        if self.side_motion(x, y, ctx) {
            return Reply::redraw();
        }
        let dragging = self.pages.dragging();
        let (tools, tick) = match dragging {
            true => (false, false),
            false => self.toolbar_motion(x, y, ctx),
        };
        let moved = match self.frame(ctx) {
            Some(f) if self.tools.held.is_none() => self.pages.motion(x, y, &f.lay),
            _ => false,
        };
        if dragging && moved {
            self.scrolled(ctx);
        }
        let reply = match (dragging && moved) || tools {
            true => Reply::redraw(),
            false => self.lit(moved || title, ctx),
        };
        Reply { tick, ..reply }
    }

    /// Ends a drag on the pages, by a release, the pointer leaving or the focus going: its pick
    /// is offered as the primary selection.
    fn drag_ended(&mut self) -> Reply {
        match self.selecting.take() {
            Some(_) => self.offer_primary(),
            None => Reply::none(),
        }
    }

    /// The wheel scrolls what is under the pointer; with Ctrl held it zooms at the pointer a
    /// notch at a time.
    fn wheel(&mut self, x: i32, y: i32, rows: i32, ctx: &Ctx) -> Reply {
        if self.ctrl {
            self.wheel_rows += rows;
            if self.wheel_rows.abs() < WHEEL_ROWS || self.doc.is_none() {
                return Reply::none();
            }
            let up = self.wheel_rows < 0;
            self.wheel_rows = 0;
            self.zoom_step(up, Some((x, y)), ctx);
            return Reply::redraw();
        }
        let moved = match self.side_wheel(x, y, rows, ctx) {
            Some(moved) => moved,
            None => self.wheel_pages(rows, ctx),
        };
        match moved {
            true => Reply::redraw(),
            false => Reply::none(),
        }
    }

    pub(crate) fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        match ev {
            Event::Key(k) => {
                let tip = self.hide_tip();
                let r = self.key(k, ctx);
                Reply {
                    redraw: r.redraw || tip,
                    ..r
                }
            }
            Event::KeyUp(k) => self.key_up(k, ctx),
            Event::Pointer(p) => self.pointer(p, ctx),
            Event::Wake => match self.drain() {
                true => {
                    if self.follow_head {
                        self.show_head(ctx);
                    }
                    let found = self.go_on_seeking();
                    let r = self.copied();
                    Reply {
                        redraw: true,
                        redraw_all: found || r.redraw_all,
                        ..r
                    }
                }
                false => Reply::none(),
            },
            Event::CloseRequest => Reply {
                quit: true,
                ..Reply::none()
            },
            Event::Focus(false) => {
                self.alt_arm.interrupt();
                self.bar.close();
                self.toolbar_leave();
                self.ctrl = false;
                let picked = self.drag_ended().and(self.shift_up());
                Reply::redraw().and(picked)
            }
            Event::Tick if self.selecting.is_some() => self.autoscroll(ctx),
            Event::Tick => self.toolbar_tick(),
            Event::Resized | Event::Focus(_) => Reply::redraw(),
            _ => Reply::none(),
        }
    }
}
