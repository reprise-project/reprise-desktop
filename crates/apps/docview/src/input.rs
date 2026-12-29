//! Keys and the pointer in the main window.

use super::*;
use menu::{KEYS, row, title};
use repriseapp::{BTN_LEFT, BTN_RIGHT, KeyInput, Mods, PointerInput};
use reprisekit::controls::explorerbar;
use reprisekit::controls::imageview::{self, LINE, WHEEL_STEP};
use reprisekit::controls::menubar::{Action, Key};
use reprisekit::controls::statusbar;
use reprisekit::pointer::{Nav, Shape, nav_button};
use reprisekit::textedit::keysym;

/// The menu row key `sym` stands for with `held` down. Home and End take any modifiers.
pub(crate) fn accel(sym: u32, held: Mods) -> Option<(usize, usize)> {
    match sym {
        keysym::HOME | keysym::KP_HOME => return Some((title::VIEW, row::FIRST)),
        keysym::END | keysym::KP_END => return Some((title::VIEW, row::LAST)),
        keysym::F3 if held.shift => return Some((title::EDIT, row::FIND_PREVIOUS)),
        keysym::F3 => return Some((title::EDIT, row::FIND_NEXT)),
        keysym::F5 | keysym::F11 => return Some((title::VIEW, row::FULL_SCREEN)),
        _ => {}
    }
    if let Some(at) = reprisekit::controls::accel::find(KEYS, held.into(), sym) {
        return Some(at);
    }
    if held.ctrl {
        // Plus is Shift+= and some layouts shift the digits, so Shift and Alt are free.
        return Some(match sym {
            0x2b | 0x3d | keysym::KP_ADD => (title::VIEW, row::ZOOM_IN),
            0x2d | keysym::KP_SUBTRACT => (title::VIEW, row::ZOOM_OUT),
            0x30 | keysym::KP_0 => (title::VIEW, row::ACTUAL),
            0x31 | keysym::KP_1 => (title::VIEW, row::FIT_PAGE),
            0x32 | keysym::KP_2 => (title::VIEW, row::FIT_WIDTH),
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
        if matches!(k.sym, keysym::ALT_L | keysym::ALT_R) {
            self.alt_arm.press_alt(k.mods);
            return Reply::none();
        }
        self.alt_arm.interrupt();
        if let Some(r) = self.context_key(&k, ctx) {
            return r;
        }
        if let Some(r) = self.bar_key(&k, ctx) {
            return r;
        }
        if matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB) && !k.mods.ctrl && !k.mods.alt {
            return self.tab(k.mods.shift || k.sym == keysym::ISO_LEFT_TAB, ctx);
        }
        let on_part = match self.focus {
            Focus::Commands => self.command_key(&k, ctx),
            Focus::Field => self.field_key(&k, ctx),
            Focus::Side if !k.mods.ctrl => self.side_key(&k, ctx),
            _ => None,
        };
        if let Some(r) = on_part {
            return r;
        }
        if matches!(k.sym, keysym::RETURN | keysym::KP_ENTER) && self.ask_again() {
            return Reply::none();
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
        if let Some(r) = self.scroll_key(k.sym, k.mods, ctx) {
            return r;
        }
        match accel(k.sym, k.mods) {
            Some((t, r)) => self.command(t, r, ctx),
            None => Reply::none(),
        }
    }

    fn scroll_key(&mut self, sym: u32, held: Mods, ctx: &Ctx) -> Option<Reply> {
        let f = self.frame(ctx)?;
        let line = imageview::device(LINE, self.d());
        let page = (f.lay.device_view().height - line).max(line);
        let (dx, dy) = match sym {
            keysym::LEFT | keysym::KP_LEFT if held.ctrl => (-line, 0),
            keysym::RIGHT | keysym::KP_RIGHT if held.ctrl => (line, 0),
            _ if held.ctrl => return None,
            keysym::UP | keysym::KP_UP => (0, -line),
            keysym::DOWN | keysym::KP_DOWN => (0, line),
            keysym::PAGE_UP | keysym::KP_PAGE_UP => (0, -page),
            keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => (0, page),
            keysym::SPACE if held.shift => (0, -page),
            keysym::SPACE => (0, page),
            _ => return None,
        };
        Some(Reply::redraw_if(self.pan_pages(dx, dy, ctx)))
    }

    /// Tab walks the pages, the command bar, the page field and the sidebar; Shift+Tab walks back.
    fn tab(&mut self, back: bool, ctx: &Ctx) -> Reply {
        let mut parts = vec![Focus::Pages];
        if self.cmdbar_layout(ctx).is_some() {
            parts.push(Focus::Commands);
        }
        if self.doc.is_some() {
            if self.page_field(ctx).is_some() {
                parts.push(Focus::Field);
            }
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
            self.leave_field();
        }
        self.commands.blur();
        if next == Focus::Commands {
            self.focus_commands(back, ctx);
        }
        self.focus = next;
        Reply::redraw()
    }

    fn bar_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt)?;
        let lay = self.bar_layout(ctx);
        match self.bar.key(bar_key, &lay, &ctx.text, &ctx.theme) {
            Action::Chosen { title, path } => Some(self.command(title, path[0], ctx)),
            Action::Redraw => Some(Reply::redraw()),
            Action::Ignored | Action::Passed => None,
        }
    }

    fn key_up(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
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
        self.bar.key(Key::Activate, &lay, &ctx.text, &ctx.theme);
        Reply::redraw()
    }

    fn lit(&self, changed: bool, ctx: &Ctx) -> Reply {
        Reply::redraw_if(changed && ctx.styled())
    }

    /// A toolbar or page arrow press hands the command bar's keyboard to the pages.
    fn press(&mut self, p: PointerInput, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let blay = self.bar_layout(ctx);
        let on_menus =
            (self.menu_shown(ctx)).then(|| self.bar.press(x, y, &blay, &ctx.text, &ctx.theme));
        match on_menus.unwrap_or(Action::Ignored) {
            Action::Chosen { title, path } => return self.command(title, path[0], ctx),
            Action::Redraw => return Reply::redraw(),
            Action::Passed => {
                return Reply { redraw: true, ..self.pointer(p, ctx) };
            }
            Action::Ignored => {}
        }
        let was = self.focus;
        let (time, shift) = match p {
            PointerInput::Press { time, mods, .. } => (time, mods.shift),
            _ => (0, false),
        };
        if let Some(r) = self.toolbar_press(x, y, (time, shift), ctx) {
            self.commands.blur();
            if self.focus == Focus::Commands {
                self.focus = Focus::Pages;
            }
            return r;
        }
        if let (Some(r), _) = self.command_pointer(&p, ctx) {
            return r;
        }
        if self.focus == Focus::Field {
            self.leave_field();
        }
        self.commands.blur();
        if let Some(r) = self.side_press(x, y, ctx) {
            return r;
        }
        if let Some((bar, r)) = self.status(ctx)
            && statusbar::hit_grip(&bar, r, x, y)
        {
            return Reply::resize();
        }
        self.focus = Focus::Pages;
        if self.ask_again() {
            return Reply::redraw();
        }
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
        Reply::redraw_if(moved || was != self.focus)
    }

    fn arrow_held(&self) -> bool {
        self.pages.ticking() || self.thumbs.ticking() || self.outline_thumb.ticking()
    }

    fn bars_tick(&mut self, ctx: &Ctx) -> Reply {
        let now = std::time::Instant::now();
        let paged = self.frame(ctx).is_some_and(|f| self.pages.tick(now, &f.lay));
        if paged {
            self.scrolled(ctx);
        }
        Reply { redraw: self.side_tick(now, ctx) || paged, tick: true, ..Reply::none() }
    }

    pub(crate) fn pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        if matches!(p, PointerInput::Press { .. }) {
            self.alt_arm.interrupt();
        }
        match p {
            PointerInput::Press { x, y, button: BTN_LEFT, .. } => self.press(p, x, y, ctx),
            PointerInput::Press { x, y, button: BTN_RIGHT, .. }
                if self.frame(ctx).is_some_and(|f| f.lay.view.contains(x, y)) =>
            {
                self.open_context(x, y, false, ctx)
            }
            PointerInput::Press { button, .. } => match nav_button(button) {
                Some(Nav::Back) => self.command(title::VIEW, row::PREVIOUS, ctx),
                Some(Nav::Forward) => self.command(title::VIEW, row::NEXT, ctx),
                None => Reply::none(),
            },
            PointerInput::Release { x, y, button, .. } => {
                if button == BTN_LEFT {
                    self.field_press.release();
                }
                if let (Some(r), _) = self.command_pointer(&p, ctx) {
                    return r;
                }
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
                let tools = self.tools.leave() | self.command_leave() | self.side_release();
                let title = self.bar.leave();
                let lit = self.pages.leave() | self.thumbs.leave() | title;
                let r = match tools {
                    true => Reply::redraw(),
                    false => self.lit(lit, ctx),
                };
                r.and(picked)
            }
            PointerInput::Motion { x, y } => {
                let reply = self.motion(p, x, y, ctx);
                Reply { pointer: self.shape_at(x, y, ctx), ..reply }
            }
            PointerInput::Scroll { x, y, rows } => self.wheel((x, y), (0, rows), ctx),
            PointerInput::ScrollAcross { x, y, cols } => self.wheel((x, y), (cols, 0), ctx),
            PointerInput::Wheel { .. } => Reply::none(),
        }
    }

    fn shape_at(&mut self, x: i32, y: i32, ctx: &Ctx) -> Shape {
        if self.side_drag.is_some() {
            return Shape::ColResize;
        }
        if self.selecting.is_some() || self.field_press.holding() {
            return Shape::Text;
        }
        let held = self.pages.dragging() || self.thumbs.dragging() || self.outline_thumb.holding();
        if held || self.bar.open.is_some() {
            return Shape::Default;
        }
        if let Some(bl) = self.side_layout(ctx) {
            match explorerbar::hit(&bl, x, y) {
                explorerbar::Hit::Nothing => {}
                hit => return hit.shape(),
            }
        }
        let on_field = self.page_field(ctx).is_some_and(|(f, _)| f.edit.contains(x, y));
        let on_view = self.frame(ctx).is_some_and(|f| f.lay.view.contains(x, y));
        match on_field || (on_view && self.spot_at(x, y, false, ctx).is_some()) {
            true => Shape::Text,
            false => Shape::Default,
        }
    }

    fn motion(&mut self, p: PointerInput, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let blay = self.bar_layout(ctx);
        let menus = self.menu_shown(ctx);
        if menus && self.bar.open.is_some() {
            let redraw = self.bar.motion(x, y, &blay, &ctx.text, &ctx.theme);
            return Reply { redraw, ..Reply::none() };
        }
        if self.field_press.holding() {
            return self.field_sweep(x, ctx);
        }
        if self.selecting.is_some() {
            let was = self.pick_shown(ctx);
            let tick = self.drag_text(x, y, ctx);
            return Reply { tick, ..self.pick_shown(ctx).changed(&was, ctx) };
        }
        let title = menus && self.bar.hover(x, y, &blay);
        if self.side_motion(x, y, ctx) {
            return Reply::redraw();
        }
        let dragging = self.pages.dragging();
        let (tools, tick) = match dragging {
            true => (false, false),
            false => self.toolbar_motion(x, y, ctx),
        };
        let tools = tools | (!dragging && self.command_pointer(&p, ctx).1);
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

    /// The drag's pick is offered as the primary selection.
    pub(crate) fn drag_ended(&mut self) -> Reply {
        match self.selecting.take() {
            Some(_) => self.offer_primary(),
            None => Reply::none(),
        }
    }

    /// Scrolls what is under the pointer; with Ctrl held, zooms at the pointer a notch at a time.
    fn wheel(&mut self, at: (i32, i32), (cols, rows): (i32, i32), ctx: &Ctx) -> Reply {
        if ctx.ctrl_held {
            let notches = self.wheel_rows.notches(rows);
            if notches == 0 || self.doc.is_none() {
                return Reply::none();
            }
            for _ in 0..notches.abs() {
                self.zoom_step(notches < 0, Some(at), ctx);
            }
            return Reply::redraw();
        }
        let by = |n: i32| imageview::device(n * WHEEL_STEP, self.d());
        let (dx, dy) = (by(cols), by(rows));
        let moved = match self.side_wheel(at, (cols, rows), ctx) {
            Some(moved) => moved,
            None => self.pan_pages(dx, dy, ctx),
        };
        Reply::redraw_if(moved)
    }

    pub(crate) fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Some(r) = self.command_menu_event(&ev, ctx) {
            return r;
        }
        let modal = || self.children(ctx).iter().any(|c| c.modal);
        if let Some((reply, path)) = repriseapp::opendrop::event(&ev, modal) {
            return match path {
                Some(path) => {
                    self.bar.close();
                    self.command_menu = None;
                    self.commands.menu_closed();
                    reply.and(self.open_picked(path))
                }
                None => reply,
            };
        }
        let acts = matches!(
            ev,
            Event::Key(_)
                | Event::Pointer(
                    PointerInput::Press { .. }
                        | PointerInput::Scroll { .. }
                        | PointerInput::ScrollAcross { .. }
                )
        );
        if acts && !self.full {
            self.back = None;
        }
        match ev {
            Event::Focus(true) => {
                self.recent.reread();
                self.keyboard_entered();
                Reply::redraw()
            }
            Event::Key(k) if self.full => self.full_key(&k, ctx),
            Event::Pointer(p) if self.full => self.full_pointer(p, ctx),
            Event::Key(k) => {
                let tip = self.tools.hide_tip();
                let r = self.key(k, ctx);
                Reply { redraw: r.redraw || tip, ..r }
            }
            Event::Suspended(true) => {
                self.cache.keep_drawn();
                Reply::none()
            }
            Event::KeyUp(k) => self.key_up(k, ctx),
            Event::Pointer(p) => {
                let r = self.pointer(p, ctx);
                let r = repriseapp::cmdbar::settle_menus(&mut self.bar, &p, r);
                Reply { tick: r.tick || self.arrow_held(), ..r }
            }
            Event::Wake => match self.drain() {
                true => {
                    if self.follow_head {
                        self.show_head(ctx);
                    }
                    let found = self.go_on_seeking();
                    let r = self.copied();
                    Reply { redraw: true, redraw_all: found || r.redraw_all, ..r }
                }
                false => Reply::none(),
            },
            Event::CloseRequest => Reply::quit(),
            Event::Focus(false) => {
                self.alt_arm.interrupt();
                self.bar.close();
                self.tools.leave();
                self.command_leave();
                let picked = self.drag_ended().and(self.shift_up());
                Reply::redraw().and(picked)
            }
            Event::Tick if self.selecting.is_some() => self.autoscroll(ctx),
            Event::Tick if self.arrow_held() => self.bars_tick(ctx),
            Event::Tick => self.tools.tick(),
            Event::Fullscreen(on) if self.full != on => {
                Reply { fullscreen: None, ..self.full_screen(on) }
            }
            Event::Resized => Reply::redraw(),
            _ => Reply::none(),
        }
    }
}
