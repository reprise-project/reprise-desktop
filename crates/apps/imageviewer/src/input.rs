//! Keys and the pointer in the main window.

use super::*;
use menu::{KEYS, row, title};
use repriseapp::ctxmenu::Step as MenuStep;
use repriseapp::{BTN_LEFT, BTN_RIGHT, KeyInput, Mods, PointerInput};
use reprisekit::controls::editmenu;
use reprisekit::controls::imageview::LINE;
use reprisekit::controls::menubar::{Action, Key};
use reprisekit::controls::statusbar;
use reprisekit::pointer::{Nav, nav_button};
use reprisekit::textedit::keysym;

/// The menu row key `sym` stands for with `held` down. Home and End take any modifiers.
pub(crate) fn accel(sym: u32, held: Mods) -> Option<(usize, usize)> {
    match sym {
        keysym::HOME | keysym::KP_HOME => return Some((title::VIEW, row::FIRST)),
        keysym::END | keysym::KP_END => return Some((title::VIEW, row::LAST)),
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
            0x30 => (title::VIEW, row::ACTUAL),
            0x31 => (title::VIEW, row::FIT),
            _ => return None,
        });
    }
    Some(match sym {
        keysym::DELETE | keysym::KP_DELETE if !held.alt => (title::EDIT, row::DELETE),
        keysym::LEFT
        | keysym::KP_LEFT
        | keysym::PAGE_UP
        | keysym::KP_PAGE_UP
        | keysym::BACKSPACE => (title::VIEW, row::PREVIOUS),
        keysym::RIGHT
        | keysym::KP_RIGHT
        | keysym::PAGE_DOWN
        | keysym::KP_PAGE_DOWN
        | keysym::SPACE => (title::VIEW, row::NEXT),
        0x2b | 0x3d | keysym::KP_ADD => (title::VIEW, row::ZOOM_IN),
        0x2d | keysym::KP_SUBTRACT => (title::VIEW, row::ZOOM_OUT),
        keysym::F11 => (title::VIEW, row::FULL_SCREEN),
        keysym::F5 => (title::VIEW, row::SLIDESHOW),
        _ => return None,
    })
}

impl Viewer {
    fn key(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        if matches!(k.sym, keysym::CONTROL_L | keysym::CONTROL_R) {
            self.ctrl = true;
            return Reply::none();
        }
        let is_alt = k.sym == keysym::ALT_L || k.sym == keysym::ALT_R;
        if is_alt && !self.full {
            self.alt_arm.press_alt(k.mods);
            return Reply::none();
        }
        self.alt_arm.interrupt();
        if editmenu::opens(k.sym, k.mods.shift) {
            self.bar.close();
            let v = self.view_layout(ctx).view;
            return self.open_context(v.x + v.width / 2, v.y + v.height / 2, true, ctx);
        }
        if !self.full
            && let Some(r) = self.bar_key(&k, ctx)
        {
            return r;
        }
        let tab = matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB);
        if tab && !k.mods.ctrl && !k.mods.alt && self.glass(ctx) {
            return self.tab(k.mods.shift || k.sym == keysym::ISO_LEFT_TAB, ctx);
        }
        let on_pane = match self.pane {
            strip::Pane::Commands => self.command_key(&k, ctx),
            strip::Pane::Strip => self.strip_key(&k, ctx),
            strip::Pane::Picture => None,
        };
        if let Some(r) = on_pane {
            return r;
        }
        if let Some(r) = self.crop_key(&k, ctx) {
            return r;
        }
        if k.sym == keysym::ESCAPE {
            return match (self.slides.on, self.full) {
                (_, true) => self.full_screen(false),
                (true, false) => self.slideshow(false),
                _ => Reply::none(),
            };
        }
        if !k.mods.ctrl
            && !k.mods.alt
            && let Some(r) = self.slide_key(k.sym)
        {
            return r;
        }
        if k.is_delete() && k.mods.shift {
            return self.ask_delete(true);
        }
        let lay = self.view_layout(ctx);
        let pan = match k.sym {
            keysym::UP | keysym::KP_UP => Some((0, -LINE)),
            keysym::DOWN | keysym::KP_DOWN => Some((0, LINE)),
            _ => None,
        };
        if let Some((dx, dy)) = pan {
            return match self.view.pan(dx, dy, &lay) {
                true => Reply::redraw(),
                false => Reply::none(),
            };
        }
        match accel(k.sym, k.mods) {
            Some((t, r)) => self.command(t, r, ctx),
            None => Reply::none(),
        }
    }

    /// The menu bar's keys: F10, Escape and the arrows while it is active, Alt+letter.
    fn bar_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt)?;
        let lay = self.bar_layout(ctx);
        let px = ctx.theme.fonts.size_px;
        match self.bar.key(bar_key, &lay, &ctx.text, &ctx.theme, px) {
            Action::Chosen { title, row, .. } => Some(self.chosen(title, row, ctx)),
            Action::Redraw => Some(Reply::redraw()),
            Action::Ignored | Action::Passed => None,
        }
    }

    /// A menu bar row picked: the bar redraws with its menu closed, whatever the command asks.
    fn chosen(&mut self, title: usize, row: usize, ctx: &Ctx) -> Reply {
        Reply {
            redraw: true,
            ..self.command(title, row, ctx)
        }
    }

    fn key_up(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        if matches!(k.sym, keysym::CONTROL_L | keysym::CONTROL_R) {
            self.ctrl = false;
            return Reply::none();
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

    pub(crate) fn lit(&self, changed: bool, ctx: &Ctx) -> Reply {
        if changed && ctx.styled() {
            Reply::redraw()
        } else {
            Reply::none()
        }
    }

    pub(crate) fn pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        if matches!(p, PointerInput::Press { .. }) {
            self.alt_arm.interrupt();
        }
        let blay = self.bar_layout(ctx);
        let menus = self.menu_shown(ctx);
        let (m, px) = (&ctx.theme, ctx.theme.fonts.size_px);
        let lay = self.view_layout(ctx);
        match p {
            PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time,
                ..
            } => {
                if !self.full {
                    let on_menus = menus.then(|| self.bar.press(x, y, &blay, &ctx.text, m, px));
                    match on_menus.unwrap_or(Action::Ignored) {
                        Action::Chosen { title, row, .. } => return self.chosen(title, row, ctx),
                        Action::Redraw => return Reply::redraw(),
                        Action::Passed => {
                            return Reply {
                                redraw: true,
                                ..self.pointer(p, ctx)
                            };
                        }
                        Action::Ignored => {}
                    }
                    if let (Some(r), _) = self.command_pointer(&p, ctx) {
                        return r;
                    }
                    if let Some(r) = self.toolbar_press(x, y, ctx) {
                        return r;
                    }
                    if self.pane != strip::Pane::Picture {
                        self.focus_pane(strip::Pane::Picture, false, ctx);
                    }
                    if let Some((bar, r)) = self.status(ctx)
                        && statusbar::hit_grip(&bar, r, x, y)
                    {
                        return Reply::resize();
                    }
                }
                if let Some(r) = self.crop_press(p, &lay, ctx) {
                    return r;
                }
                let on_bars = self.view.bar_at(&lay, x, y).is_some();
                if !on_bars
                    && lay.view.contains(x, y)
                    && self.clicks.press((), m.metrics.click(x, y, time))
                {
                    self.view.release();
                    return self.full_screen(!self.full);
                }
                match self.view.press(x, y, &lay) {
                    true => Reply::redraw(),
                    false => Reply::none(),
                }
            }
            PointerInput::Press {
                x,
                y,
                button: BTN_RIGHT,
                ..
            } if lay.view.contains(x, y) && self.view.bar_at(&lay, x, y).is_none() => {
                self.view.release();
                self.open_context(x, y, false, ctx)
            }
            PointerInput::Press { button, .. } => match nav_button(button) {
                Some(Nav::Back) => self.go(Step::Previous),
                Some(Nav::Forward) => self.go(Step::Next),
                None => Reply::none(),
            },
            PointerInput::Release { x, y, button, .. } => {
                if let (Some(r), _) = self.command_pointer(&p, ctx) {
                    return r;
                }
                if button == BTN_LEFT
                    && let Some(r) = self.toolbar_release(x, y, ctx)
                {
                    return r;
                }
                if button == BTN_LEFT
                    && let Some(r) = self.crop_release(p, ctx)
                {
                    return r;
                }
                let lit = self.view.release();
                self.lit(lit, ctx)
            }
            PointerInput::Leave => {
                let bar = self.crop_bar_event(&Event::Pointer(p), ctx).redraw;
                let tools = self.toolbar_leave() | self.command_leave() | bar;
                let title = self.bar.leave();
                let lit = self.view.leave() || title;
                match tools {
                    true => Reply::redraw(),
                    false => self.lit(lit, ctx),
                }
            }
            PointerInput::Motion { x, y } => {
                if menus && self.bar.open.is_some() {
                    self.bar.motion(x, y, &blay, &ctx.text, m, px);
                    return Reply::redraw();
                }
                if let Some(r) = self.crop_drag((x, y), &lay) {
                    return r;
                }
                let title = menus && self.bar.hover(x, y, &blay);
                let dragging = self.view.dragging();
                let (tools, tick) = match dragging {
                    true => (false, false),
                    false => self.toolbar_motion(x, y, ctx),
                };
                let tools = tools | (!dragging && self.command_pointer(&p, ctx).1);
                let moved = self.tools.held.is_none() && self.view.motion(x, y, &lay);
                let reply = match (dragging && moved) || tools {
                    true => Reply::redraw(),
                    false => self.lit(moved || title, ctx),
                };
                let (shape, bar) = self.crop_hover(p, &lay, ctx);
                Reply {
                    tick,
                    pointer: shape,
                    redraw: reply.redraw || bar,
                    ..reply
                }
            }
            PointerInput::Scroll { x, y, rows } => self.wheel(x, y, rows, ctx),
            PointerInput::ScrollAcross { .. } | PointerInput::Wheel { .. } => Reply::none(),
        }
    }

    /// The wheel steps through the folder a notch at a time; with Ctrl held it zooms at the
    /// pointer, and under a crop's frame it pans.
    fn wheel(&mut self, x: i32, y: i32, rows: i32, ctx: &Ctx) -> Reply {
        let notches = self.wheel_rows.notches(rows);
        if notches == 0 {
            return Reply::none();
        }
        let back = notches < 0;
        if self.ctrl {
            if self.picture.is_none() {
                return Reply::none();
            }
            for _ in 0..notches.abs() {
                self.zoom_step(back, Some((x, y)), ctx);
            }
            return Reply::redraw();
        }
        if self.crop.is_some() {
            let lay = self.view_layout(ctx);
            return match self.view.pan(0, notches.saturating_mul(LINE), &lay) {
                true => Reply::redraw(),
                false => Reply::none(),
            };
        }
        let step = if back { Step::Previous } else { Step::Next };
        (0..notches.abs()).fold(Reply::none(), |reply, _| reply.and(self.go(step)))
    }

    fn open_context(&mut self, x: i32, y: i32, by_keyboard: bool, ctx: &Ctx) -> Reply {
        let rows = match self.slides.on {
            true => self.slide_rows(),
            false => self.context_rows(),
        };
        self.context = Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    /// An event while the context menu is open: it takes the pointer and the keys.
    fn context_event(&mut self, ev: &Event, ctx: &Ctx) -> Option<Reply> {
        let menu = self.context.as_mut()?;
        let step = match ev {
            Event::Pointer(PointerInput::Press { x, y, .. }) => menu.press(*x, *y, ctx),
            Event::Pointer(PointerInput::Motion { x, y }) => {
                return Some(match menu.motion(*x, *y, ctx) {
                    true => Reply::redraw(),
                    false => Reply::none(),
                });
            }
            Event::Key(k) => menu.key(k, ctx),
            Event::Focus(false) => MenuStep::Closed,
            Event::Pointer(_) | Event::KeyUp(_) => return Some(Reply::none()),
            _ => return None,
        };
        Some(match step {
            MenuStep::Chosen(row) => {
                self.context = None;
                self.command_menu_closed();
                match row {
                    Some((t, r)) => self.command(t, r, ctx),
                    None => Reply::redraw(),
                }
            }
            MenuStep::Closed => {
                self.context = None;
                self.command_menu_closed();
                Reply::redraw()
            }
            MenuStep::Redraw => Reply::redraw(),
            MenuStep::None => Reply::none(),
        })
    }

    pub(crate) fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Some(r) = self.context_event(&ev, ctx) {
            return r;
        }
        let modal = || self.children().iter().any(|c| c.modal);
        if let Some((reply, path)) = repriseapp::opendrop::event(&ev, modal) {
            return match path {
                Some(path) => {
                    self.bar.close();
                    self.context = None;
                    self.command_menu_closed();
                    reply.and(self.leave(save::Leave::Show(path)))
                }
                None => reply,
            };
        }
        let acts = matches!(
            ev,
            Event::Key(_) | Event::Pointer(PointerInput::Press { .. })
        );
        if acts && !self.full {
            self.slides.held = None;
        }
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
                true => Reply::redraw(),
                false => Reply::none(),
            },
            Event::CloseRequest => self.leave(save::Leave::Quit),
            Event::Focus(true) => {
                self.stale = true;
                Reply::redraw()
            }
            Event::Focus(false) => {
                self.alt_arm.interrupt();
                self.bar.close();
                self.toolbar_leave();
                self.command_leave();
                self.ctrl = false;
                Reply::redraw()
            }
            Event::Tick => {
                let scrolled = self.crop_tick(ctx);
                scrolled.and(self.toolbar_tick())
            }
            Event::Fullscreen(on) if self.full != on => self.follow_full_screen(on),
            Event::Resized => Reply::redraw(),
            _ => Reply::none(),
        }
    }
}
