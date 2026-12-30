//! Keys and the pointer in the main window.

use super::*;
use crate::doc::{Effect, Ink, Mods};
use crate::mapping::Zoom;
use crate::view::{self, Options, options_of};
use repriseapp::fielddrop::accept_as;
use repriseapp::{
    Actions, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, DragAction, DropKind, Dropped, KeyInput, Offered,
    PointerInput, Uri,
};
use reprisekit::controls::menubar::{Action, Key};
use reprisekit::controls::multiedit::MultiKey;
use reprisekit::controls::palette;
use reprisekit::controls::statusbar;
use reprisekit::controls::toolbox::{self, Hit};
use reprisekit::gridstep::Step;
use reprisekit::pointer::Shape;
use reprisekit::textedit::{EditKey, keysym};
use reprisekit::trackbar;
use std::time::Instant;

/// Window px a tick, past the view's edge.
const SIZING_STEP: i32 = 32;

/// Refused by the host when the drag offers no picture.
fn web_accept(modal: bool) -> Reply {
    let picture = accept_as(DropKind::Picture, Actions::default());
    Reply::drag_accept((!modal).then_some(picture))
}

impl Paint {
    pub(crate) fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        self.focus_cue |= matches!(ev, Event::Key(_)) || repriseapp::focus_cues();
        let modal = || self.children(ctx).iter().any(|c| c.modal);
        match &ev {
            Event::DragEnter { offered: Offered { link: true, .. }, .. } => {
                return web_accept(modal());
            }
            Event::DragFiles { paths } if paths.is_empty() => return web_accept(modal()),
            Event::DragDrop { data: Dropped::Uris(items), action, .. } if !modal() => {
                return self.web_drop(items.first(), *action, ctx);
            }
            _ => {}
        }
        if let Some((reply, path)) = repriseapp::opendrop::event(&ev, modal) {
            return match path {
                Some(path) => {
                    self.bar.close();
                    self.ribbon.close();
                    reply.and(self.confirm(Then::Pick(path)))
                }
                None => reply,
            };
        }
        match ev {
            Event::Key(k) => self.key(k, ctx),
            Event::KeyUp(k) => self.key_up(k, ctx),
            Event::Pointer(p) => self.pointer(p, ctx),
            Event::Pasted(text) | Event::PastedPrimary(text) => {
                let Some(b) = self.doc.text_box else {
                    return Reply::none();
                };
                let lines = (self.doc.img.h - b.y) / self.text.line_h() + 1;
                if self.text.paste(&text, lines.max(1) as usize, b.width) {
                    return Reply::redraw();
                }
                Reply::none()
            }
            Event::PastedImage(bytes) => self.paste_image(&bytes, ctx),
            Event::PastedFiles(clip, _) => match &clip.paths[..] {
                [path] => self.paste_picked(path, ctx),
                _ => {
                    self.error(tr!("paste-failed"));
                    Reply::redraw_all()
                }
            },
            Event::Tick => self.tick(ctx),
            Event::CloseRequest => self.confirm(Then::Quit),
            Event::Focus(false) => {
                self.alt_arm.interrupt();
                self.bar.close();
                self.ribbon.close();
                Reply::redraw()
            }
            Event::Resized => {
                self.ribbon.close();
                self.hold_scroll(ctx);
                Reply::redraw()
            }
            Event::Focus(true) => {
                self.recent.reread();
                Reply::redraw()
            }
            Event::Blink => Reply::redraw(),
            _ => Reply::none(),
        }
    }

    /// A link to a file of this computer opens nothing: the page may have written it.
    fn web_drop(&mut self, item: Option<&Uri>, action: DragAction, ctx: &Ctx) -> Reply {
        self.bar.close();
        self.ribbon.close();
        let took = match item {
            Some(Uri::Picture { name, bytes }) => {
                self.paste_dropped(name, bytes.clone(), ctx);
                true
            }
            _ => {
                self.error(tr!("unreadable"));
                false
            }
        };
        let asked = action == DragAction::Ask;
        let answer_drop = asked.then_some(took.then_some(DragAction::Copy));
        Reply { answer_drop, ..Reply::redraw_all() }
    }

    fn paste_image(&mut self, bytes: &[u8], ctx: &Ctx) -> Reply {
        if bytes.is_empty() {
            return Reply::none();
        }
        match file::decode_with(&self.decoders, bytes) {
            Ok(pic) => {
                self.paste_picture(pic, ctx);
            }
            Err(e) => {
                log::info!("paste: {e}");
                self.error(tr!("paste-failed"));
            }
        }
        Reply::redraw_all()
    }

    /// Floats `pic` at the top left of the view, with the Select tool picked.
    /// False, with a box, when the picture would grow past memory to hold it.
    pub(crate) fn paste_picture(&mut self, pic: Bitmap, ctx: &Ctx) -> bool {
        if let Some((dialogs::Kind::Effect(_), _)) = self.dialog {
            self.close_dialog();
        }
        self.commit_text();
        self.pick_tool(Tool::Select);
        let l = self.lay(ctx);
        let corner = l.view.scaled_by(self.d());
        let (x, y) = l.map.picture_of((corner.x, corner.y));
        let at = (x.max(0), y.max(0));
        let (img, size) = (&self.doc.img, self.doc.pasted_size(&pic, at));
        if !effects::takes_size((img.w, img.h), size, self.memory_cap) {
            self.error(tr!("picture-too-large"));
            return false;
        }
        self.doc.paste(pic, at);
        self.hold_scroll(ctx);
        true
    }

    fn tick(&mut self, ctx: &Ctx) -> Reply {
        if self.sizing.is_some() {
            return self.sizing_tick(ctx);
        }
        if self.doc.spraying() {
            let l = self.lay(ctx);
            let was = self.marked(&l, ctx);
            self.doc.tick();
            let changed = self.marked(&l, ctx).changed(&was, true, ctx);
            return Reply { tick: true, ..changed.map_or_else(Reply::redraw, Reply::changed) };
        }
        let moved = self.scroll.tick(&self.lay(ctx).frame, Instant::now());
        Reply { redraw: moved != (0, 0), tick: self.scroll.ticking(), ..Reply::none() }
    }

    pub(crate) fn key(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        if keysym::is_shift(k.sym) {
            self.shift = true;
        }
        if matches!(k.sym, keysym::ALT_L | keysym::ALT_R) {
            self.alt_arm.press_alt(k.mods);
            return Reply::none();
        }
        self.alt_arm.interrupt();
        let lay = self.bar_layout(ctx);
        let ribbon = crate::ribbon::shown(&ctx.theme);
        if ribbon && let Some(r) = self.ribbon_key(&k, ctx) {
            return r;
        }
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt);
        if !ribbon && let Some(bk) = bar_key {
            match self.bar.key(bk, &lay, &ctx.text, &ctx.theme) {
                Action::Chosen { title, path } => return self.command(title, path[0], ctx),
                Action::Redraw => return Reply::redraw(),
                Action::Ignored | Action::Passed => {}
            }
        }
        let boxed = self.doc.text_box.is_some();
        if boxed && let Some(r) = self.text_key(&k, ctx) {
            return r;
        }
        if let Some(r) = self.accel(&k, ctx) {
            return r;
        }
        if boxed {
            return Reply::none();
        }
        if !ribbon && let Some(r) = self.box_key(&k, ctx) {
            return r;
        }
        match k.sym {
            keysym::ESCAPE if self.sizing.take().is_some() => {
                self.hold_scroll(ctx);
                Reply::redraw()
            }
            keysym::ESCAPE => {
                self.doc.cancel();
                Reply::redraw()
            }
            keysym::RETURN | keysym::KP_ENTER => {
                self.doc.finish();
                Reply::redraw()
            }
            _ => Reply::none(),
        }
    }

    /// Enter on the current tool or an option, or in the colour box while a polygon or curve waits
    /// for points, is left to finish the shape.
    fn box_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let m = k.mods;
        if matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB) {
            if m.ctrl || m.alt {
                return None;
            }
            let back = m.shift || k.sym == keysym::ISO_LEFT_TAB;
            let bare = matches!(options_of(self.tool), Options::None);
            let order = [KeysIn::Tools, KeysIn::Options, KeysIn::Colors];
            let stops = |at| !(bare && at == KeysIn::Options);
            self.keys_in = form::next_focus(&order, self.keys_in, back, stops);
            return Some(Reply::redraw());
        }
        let enter = matches!(k.sym, keysym::RETURN | keysym::KP_ENTER);
        let space = k.sym == keysym::SPACE;
        match (self.keys_in, Step::of_key(k.sym).filter(|s| !s.pages())) {
            (KeysIn::Tools, Some(step)) => {
                self.tool_focus = toolbox::step(doc::TOOLS.len(), self.tool_focus, step);
            }
            (KeysIn::Options, Some(step)) => {
                let (choices, picked, cols) = self.choices(None, ctx);
                self.pick_option(step.from(picked?, choices.len(), cols), ctx);
            }
            (KeysIn::Options, None) => return None,
            (KeysIn::Colors, Some(step)) => {
                let n = self.wells.len();
                self.well_focus = palette::step(n, view::PALETTE_ROWS, self.well_focus, step);
            }
            (KeysIn::Tools, None) => {
                let tool = *doc::TOOLS.get(self.tool_focus)?;
                if !(space || (enter && tool != self.tool)) {
                    return None;
                }
                self.pick_tool(tool);
            }
            (KeysIn::Colors, None) => {
                if !(space || enter) || (enter && !m.ctrl && self.doc.pending()) {
                    return None;
                }
                let c = self.wells.get(self.well_focus)?.argb();
                match if space { m.shift } else { m.ctrl } {
                    true => self.doc.secondary = c,
                    false => self.doc.primary = c,
                }
            }
        }
        Some(Reply::redraw())
    }

    /// None when the text box has no use for the key.
    fn text_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        if k.sym == keysym::ESCAPE {
            // It belongs to the text being composed, even when the input method passes it on.
            if self.text.composing() {
                return Some(Reply::none());
            }
            self.doc.text_box = None;
            self.text.clear();
            return Some(Reply::redraw());
        }
        Some(self.text_edit(textbox::key_of(k)?, ctx))
    }

    pub(crate) fn text_edit(&mut self, key: MultiKey, ctx: &Ctx) -> Reply {
        let l = self.lay(ctx);
        let was = self.marked(&l, ctx);
        let mut reply = Reply::none();
        match &key {
            MultiKey::Edit(EditKey::Copy | EditKey::Cut) => {
                reply.copy = Some(self.text.edit.selected_text()).filter(|s| !s.is_empty());
            }
            MultiKey::Edit(EditKey::Paste) => reply.paste = true,
            _ => {}
        }
        let w = self.doc.text_box.map_or(1, |b| self.text.fit(b).width);
        self.text.key(key, w);
        // A box out of the view still tells its caret with a draw.
        let changed = self.marked(&l, ctx).changed(&was, true, ctx).filter(|r| !r.is_empty());
        reply.and(changed.map_or_else(Reply::redraw, Reply::changed))
    }

    fn key_up(&mut self, k: KeyInput, ctx: &Ctx) -> Reply {
        let shift = keysym::is_shift(k.sym);
        if shift {
            self.shift = false;
        }
        if !matches!(k.sym, keysym::ALT_L | keysym::ALT_R) {
            self.alt_arm.interrupt();
            let boxed = self.doc.text_box.is_some();
            return Reply {
                unchanged: boxed,
                copy_primary: (boxed && shift).then(|| self.text.edit.settle_pick()).flatten(),
                ..Reply::none()
            };
        }
        if !self.alt_arm.release_alt() {
            return Reply::none();
        }
        if crate::ribbon::shown(&ctx.theme) {
            let a = self.ribbon.alt();
            return self.ribbon_act(a, ctx);
        }
        let lay = self.bar_layout(ctx);
        self.bar.key(Key::Activate, &lay, &ctx.text, &ctx.theme);
        Reply::redraw()
    }

    /// Finishes what the old tool had going and sets the text box.
    pub(crate) fn pick_tool(&mut self, tool: Tool) {
        if tool == self.tool {
            return;
        }
        self.commit_text();
        if !(tool.selects() && self.tool.selects()) {
            self.doc.finish();
        }
        if tool == Tool::Picker {
            self.before_pick = self.tool;
        }
        self.tool = tool;
        self.tool_focus = tool as usize;
        if tool != Tool::Text {
            self.fonts = None;
        } else if self.fonts.is_none() && !self.fonts_closed {
            self.open_fonts();
        }
    }

    /// Leaves out what an input method is still composing.
    pub(crate) fn commit_text(&mut self) {
        self.text.compose(None);
        let Some(b) = self.text_ink_box() else {
            return;
        };
        if self.text.is_empty() || b.is_empty() {
            self.doc.text_box = None;
        } else {
            let text = self.text.drawn(b.width, b.height, self.doc.primary);
            self.doc.ink_text(b, &text, self.text.font.opaque);
        }
        self.text.clear();
    }

    /// Picks row `i` of the tool's option box; a magnifier zoom applies at once.
    pub(crate) fn pick_option(&mut self, i: usize, ctx: &Ctx) {
        let o = &mut self.doc.opts;
        match options_of(self.tool) {
            Options::None => {}
            Options::Opaque => o.opaque = i == 0,
            Options::TextOpaque => {
                self.text.font.opaque = i == 0;
                if self.fonts.is_some() {
                    self.open_fonts();
                }
            }
            Options::Eraser => o.eraser = view::ERASERS[i],
            Options::Zoom => {
                self.magnify = view::MAGNIFY[i];
                self.zoom_to(Zoom::times(self.magnify), None, ctx);
            }
            Options::Tips => {
                let (tip, size) = view::TIPS[i];
                o.brush = crate::shapes::Brush { tip, size };
            }
            Options::Spray => o.spray = view::SPRAYS[i],
            Options::Widths => o.width = view::WIDTHS[i],
            Options::Fills => o.fill = view::FILLS[i],
        }
    }

    fn effect(&mut self, fx: Effect, ctx: &Ctx) -> Reply {
        match fx {
            Effect::None => Reply::none(),
            Effect::Redraw => Reply::redraw(),
            Effect::Picked(ink, c) => {
                match ink {
                    Ink::Primary => self.doc.primary = c,
                    Ink::Secondary => self.doc.secondary = c,
                }
                self.pick_tool(self.before_pick);
                Reply::redraw()
            }
            Effect::Magnify(at) => {
                let z = match self.zoom {
                    view::ACTUAL => Zoom::times(self.magnify),
                    _ => view::ACTUAL,
                };
                self.held = None;
                self.zoom_to(z, Some(at), ctx);
                Reply::redraw()
            }
        }
    }

    fn mods(&self, m: repriseapp::Mods) -> Mods {
        Mods { shift: m.shift, ctrl: m.ctrl, cell: self.zoom.q }
    }

    /// A motion brings no keys of its own.
    fn motion_mods(&self) -> Mods {
        self.mods(repriseapp::Mods { shift: self.shift, ..Default::default() })
    }

    /// True when a scrollbar part or the zoom slider let go.
    fn release_bars(&mut self) -> bool {
        self.tool_pressed = None;
        let slider = self.zoom_thumb == Interaction::Pressed;
        if slider {
            self.zoom_thumb = Interaction::Idle;
        }
        self.scroll.release() | slider
    }

    /// The status bar's zoom slider, when the bar shows it.
    fn zoom_slider(&self, l: &view::Lay, ctx: &Ctx) -> Option<trackbar::Layout> {
        let (bar, r) = self.status(l, ctx)?;
        statusbar::slider_layout(&bar, r, ctx.theme.text)
    }

    /// Commits the drag on the picture at `at` as its button's release would.
    fn release_held(&mut self, at: (i32, i32), m: Mods) -> Effect {
        self.held = None;
        if self.doc.text_box.is_some() {
            return Effect::None;
        }
        let fx = self.doc.release(self.tool, at, m);
        if let Some(b) = self.doc.text_box {
            let bounds = self.doc.img.bounds();
            let b = self.text.opened(b, bounds.right() - b.x);
            self.doc.text_box = Some(b.intersect(&bounds));
        }
        fx
    }

    /// Under a modal child or a job's box the window will not see the release: the drag on the
    /// picture ends where the pointer last took it, and a sizing drag is dropped.
    pub(crate) fn let_go(&mut self) {
        self.release_bars();
        self.sizing = None;
        if let Some((_, at)) = self.held {
            self.release_held(at, self.motion_mods());
        }
    }

    /// One undo step; the new area takes the background colour.
    fn finish_sizing(&mut self, ctx: &Ctx) {
        let Some(d) = self.sizing.take() else {
            return;
        };
        if d.resized() {
            let (w, h) = d.size;
            self.doc.replace(self.doc.img.with_size(w, h, self.doc.secondary));
            self.hold_scroll(ctx);
        }
    }

    pub(crate) fn pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        let (took, lit) = self.ribbon_pointer(p, ctx);
        if let Some(r) = took {
            return r;
        }
        let reply = self.pointer_input(p, ctx);
        let reply = Reply { redraw: reply.redraw || lit, ..reply };
        match p {
            PointerInput::Motion { x, y } => Reply { pointer: self.shape_at(x, y, ctx), ..reply },
            _ => reply,
        }
    }

    /// A sizing handle's arrow shows over it and through its drag.
    fn shape_at(&self, x: i32, y: i32, ctx: &Ctx) -> Shape {
        if let Some(d) = self.sizing {
            return d.handle.shape();
        }
        if self.bar.open.is_some() || self.held.is_some() {
            return Shape::Default;
        }
        let l = self.lay(ctx);
        if !l.view.contains(x, y) || self.bar_at(&l, x, y, ctx).is_some() {
            return Shape::Default;
        }
        self.handle_at(&l, x, y).map_or(Shape::Default, |h| h.shape())
    }

    /// Past the view's edge the view starts following ([`Paint::sizing_tick`]). The drag runs in
    /// device px, where a picture px is whole.
    fn sizing_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Reply {
        let l = self.lay(ctx);
        let at = Some(self.to_picture(&l, x, y));
        let moved = std::mem::replace(&mut self.hover, at) != at;
        let device = self.to_device(&l, x, y);
        let Some(d) = &mut self.sizing else {
            return Reply::none();
        };
        let before = d.size;
        d.motion(device, (l.map.zoom.p, l.map.zoom.q), dialogs::MAX_SIDE);
        d.size = effects::held_size(d.size, d.from, self.memory_cap);
        let changed = d.size != before;
        Reply {
            redraw: changed || moved,
            tick: d.past(l.view.scaled_by(l.map.d)) != (0, 0),
            ..Reply::none()
        }
    }

    /// While a sizing drag rests past the view's edge the view scrolls toward it, and the size
    /// grows with what scrolled under the pointer.
    fn sizing_tick(&mut self, ctx: &Ctx) -> Reply {
        let l = self.lay(ctx);
        let Some(d) = self.sizing else {
            return Reply::none();
        };
        let (dx, dy) = d.past(l.view.scaled_by(l.map.d));
        let step = |v: i32| {
            let logical = (f64::from(v.abs()) / l.map.d).ceil() as i32 * v.signum();
            logical.clamp(-SIZING_STEP, SIZING_STEP)
        };
        let (left, top) = self.scroll.offset();
        let moved = (
            self.scroll.scroll_across(&l.frame, left + step(dx)),
            self.scroll.scroll_to(&l.frame, top + step(dy)),
        );
        if moved == (0, 0) {
            return Reply::none();
        }
        let after = self.lay(ctx).map;
        let by = (l.map.origin.0 - after.origin.0, l.map.origin.1 - after.origin.1);
        if let Some(d) = &mut self.sizing {
            d.scrolled(by, (after.zoom.p, after.zoom.q), dialogs::MAX_SIDE);
            d.size = effects::held_size(d.size, d.from, self.memory_cap);
        }
        self.hover = Some(after.picture_of(d.at));
        Reply { redraw: true, tick: true, ..Reply::none() }
    }

    fn pointer_input(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        if matches!(p, PointerInput::Press { .. }) {
            self.alt_arm.interrupt();
        }
        let lay = self.bar_layout(ctx);
        let l = self.lay(ctx);
        match p {
            PointerInput::Press { x, y, button, time, mods }
                if button == BTN_LEFT || button == BTN_RIGHT =>
            {
                if button == BTN_LEFT {
                    match self.bar.press(x, y, &lay, &ctx.text, &ctx.theme) {
                        Action::Chosen { title, path } => {
                            return self.command(title, path[0], ctx);
                        }
                        Action::Redraw => return Reply::redraw(),
                        Action::Passed => {
                            return Reply { redraw: true, ..self.pointer(p, ctx) };
                        }
                        Action::Ignored => {}
                    }
                    if let Some((bar, r)) = self.status(&l, ctx)
                        && statusbar::hit_grip(&bar, r, x, y)
                    {
                        return Reply::resize();
                    }
                    if let Some(lay) = self.zoom_slider(&l, ctx)
                        && let Some(hit) = trackbar::hit(&lay, x, y)
                    {
                        match hit {
                            trackbar::Hit::Thumb => self.zoom_thumb = Interaction::Pressed,
                            trackbar::Hit::Left => self.zoom_out(ctx),
                            trackbar::Hit::Right => self.zoom_in(ctx),
                        }
                        return Reply::redraw();
                    }
                }
                if l.tools.contains(x, y) {
                    match self.tool_at(&l, x, y, ctx) {
                        Some(Hit::Tool(i)) => {
                            self.keys_in = KeysIn::Tools;
                            self.tool_focus = i;
                            self.tool_pressed = Some(i);
                            self.pick_tool(doc::TOOLS[i]);
                        }
                        Some(Hit::Option(i)) => self.pick_option(i, ctx),
                        None => return Reply::none(),
                    }
                    return Reply::redraw();
                }
                if l.colors.contains(x, y) {
                    let pal = self.palette(ctx);
                    if let Some(i) = palette::hit(&palette::layout(&pal, l.colors), x, y) {
                        self.keys_in = KeysIn::Colors;
                        self.well_focus = i;
                        let c = self.wells[i].argb();
                        let secondary = button != BTN_LEFT;
                        if secondary {
                            self.doc.secondary = c;
                        } else {
                            self.doc.primary = c;
                        }
                        let click = ctx.theme.metrics.click(x, y, time);
                        if self.well_clicks.press((i, button), click) {
                            self.commit_text();
                            self.open_colors(secondary, Some(i));
                            return Reply::redraw_all();
                        }
                        return Reply::redraw();
                    }
                    return Reply::none();
                }
                if let Some(hit) = self.bar_at(&l, x, y, ctx) {
                    if button == BTN_LEFT {
                        self.scroll.press(&l.frame, hit);
                        return Reply {
                            redraw: true,
                            tick: self.scroll.ticking(),
                            ..Reply::none()
                        };
                    }
                    return Reply::none();
                }
                if !l.view.contains(x, y) || self.held.is_some() || self.sizing.is_some() {
                    return Reply::none();
                }
                if button == BTN_LEFT
                    && let Some(h) = self.handle_at(&l, x, y)
                {
                    self.commit_text();
                    self.doc.finish();
                    let size = (self.doc.img.w, self.doc.img.h);
                    let at = self.to_device(&l, x, y);
                    self.sizing = Some(sizehandles::Drag::new(h, at, size));
                    return Reply::redraw();
                }
                let at = self.to_picture(&l, x, y);
                if self.doc.text_box.is_some() {
                    let inside =
                        self.doc.text_box.is_some_and(|b| self.text.fit(b).contains(at.0, at.1));
                    if inside && self.tool == Tool::Text {
                        // The input method's text would stay where it was composed.
                        if button == BTN_LEFT
                            && !self.text.composing()
                            && let Some(pos) = self.text_pos(at)
                        {
                            if self.clicks.press((), ctx.theme.metrics.click(x, y, time)) {
                                self.text.edit.select_word_at(pos);
                            } else {
                                self.text.edit.place(pos, mods.shift);
                                self.held = Some((button, at));
                            }
                            return Reply::redraw();
                        }
                        return Reply::none();
                    }
                    self.commit_text();
                    if self.tool == Tool::Text {
                        return Reply::redraw();
                    }
                }
                let double = self.clicks.press((), ctx.theme.metrics.click(x, y, time));
                let ink = if button == BTN_LEFT { Ink::Primary } else { Ink::Secondary };
                self.held = Some((button, at));
                self.shift = mods.shift;
                let fx = self.doc.press(self.tool, at, ink, self.mods(mods), double);
                let reply = self.effect(fx, ctx);
                Reply { tick: self.doc.spraying(), ..reply }
            }
            PointerInput::Press { x, y, button: BTN_MIDDLE, .. } => {
                let at = self.to_picture(&l, x, y);
                let boxed = self.doc.text_box.map(|b| self.text.fit(b));
                let inside = boxed.is_some_and(|b| b.contains(at.0, at.1));
                let composing = self.text.composing();
                if !inside || composing || self.tool != Tool::Text || !l.view.contains(x, y) {
                    return Reply::none();
                }
                let took = self.text_pos(at).is_some_and(|pos| self.text.edit.press_middle(pos));
                Reply { redraw: true, paste_primary: took, ..Reply::none() }
            }
            PointerInput::Release { x, y, button, mods, .. } => {
                let bars = self.release_bars();
                let copy_primary = self.text.edit.settle_pick();
                if button == BTN_LEFT && self.sizing.is_some() {
                    self.finish_sizing(ctx);
                    return Reply::redraw();
                }
                if self.held.map(|(b, _)| b) != Some(button) {
                    return Reply { redraw: bars, copy_primary, ..Reply::none() };
                }
                let at = self.to_picture(&l, x, y);
                let fx = self.release_held(at, self.mods(mods));
                Reply { copy_primary, ..self.effect(fx, ctx) }
            }
            PointerInput::Motion { x, y } => {
                if self.bar.open.is_some() {
                    let redraw = self.bar.motion(x, y, &lay, &ctx.text, &ctx.theme);
                    return Reply { redraw, ..Reply::none() };
                }
                let title = self.bar.hover(x, y, &lay);
                let near = l.status.is_some_and(|r| r.contains(x, y));
                let slider = (near || self.zoom_thumb != Interaction::Idle)
                    .then(|| self.zoom_slider(&l, ctx))
                    .flatten();
                if self.zoom_thumb == Interaction::Pressed {
                    let z = slider.map_or(self.zoom, |s| view::ZOOMS[trackbar::position_at(&s, x)]);
                    if z == self.zoom {
                        return Reply::none();
                    }
                    self.zoom_to(z, None, ctx);
                    return Reply::redraw();
                }
                if self.sizing.is_some() {
                    return self.sizing_motion(x, y, ctx);
                }
                let thumb_min = ctx.theme.controls().thumb_min;
                if (self.scroll.drag(&l.frame, &l.bars, thumb_min, x, y)).is_some() {
                    return Reply::redraw();
                }
                let over = self.bar_at(&l, x, y, ctx);
                let lit = self.scroll.motion(over);
                let hot = match self.tool_at(&l, x, y, ctx) {
                    Some(Hit::Tool(i)) => Some(i),
                    _ => None,
                };
                let tool_lit = std::mem::replace(&mut self.tool_hot, hot) != hot;
                let thumb = match slider.is_some_and(|s| s.thumb.contains(x, y)) {
                    true => Interaction::Hot,
                    false => Interaction::Idle,
                };
                let thumb_lit = std::mem::replace(&mut self.zoom_thumb, thumb) != thumb;
                let was = self.marked(&l, ctx);
                let at = self.to_picture(&l, x, y);
                let on = (l.view.contains(x, y) || self.held.is_some()).then_some(at);
                let moved = std::mem::replace(&mut self.hover, on) != on;
                let drew = if let Some((_, last)) = &mut self.held {
                    *last = at;
                    match self.text_pos(at) {
                        Some(pos) => self.text.edit.place(pos, true),
                        None => {
                            let m = self.motion_mods();
                            self.doc.motion(self.tool, at, m) != Effect::None
                        }
                    }
                } else {
                    false
                };
                // Classic raises the tool under the pointer too.
                if tool_lit || (lit || thumb_lit || title) && ctx.styled() {
                    return Reply::redraw();
                }
                if !(drew || moved) {
                    return Reply::none();
                }
                let changed = self.marked(&l, ctx).changed(&was, drew, ctx);
                changed.map_or_else(Reply::redraw, Reply::changed)
            }
            PointerInput::Scroll { x, y, rows }
                if ctx.ctrl_held && self.held.is_none() && l.view.contains(x, y) =>
            {
                self.zoom_wheel((x, y), rows, ctx);
                Reply::redraw()
            }
            PointerInput::Scroll { rows, .. } => {
                // The wheel's own turn sideways is not for a picture that fits downwards.
                if l.frame.range().1 > 0 {
                    self.scroll.wheel(&l.frame, rows);
                }
                Reply::redraw()
            }
            PointerInput::ScrollAcross { cols, .. } => {
                self.scroll.wheel_across(&l.frame, cols);
                Reply::redraw()
            }
            PointerInput::Leave => {
                let title = self.bar.leave();
                let bars = self.scroll.leave();
                let hot = self.tool_hot.take().is_some();
                let thumb = self.zoom_thumb == Interaction::Hot;
                if thumb {
                    self.zoom_thumb = Interaction::Idle;
                }
                let hover = self.hover.take().is_some() && self.held.is_none();
                Reply::redraw_if(hover || hot || ((title || bars || thumb) && ctx.styled()))
            }
            _ => Reply::none(),
        }
    }
}
