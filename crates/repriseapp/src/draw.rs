//! Drawing a window into its shm buffers at the output scale, and the surface and output events.

use crate::changed::Due;
use crate::layer::Layer;
use crate::look::CAPTION_FIT;
use crate::motion::{Drawn, FrameStart, Moving, Only, Sides};
use crate::runloop::NoEvents;
use crate::sizing::draw_scale;
use crate::{Event, Host, MAIN, Scaling, Shell, WinId, filedlg, motion, shmpool};
use reprisekit::controls::form;
use reprisekit::controls::menu::MenuCtx;
use reprisekit::raster::{Canvas, Order, Rect, Target, Turn};
use reprisekit::textedit::TextSpot;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_output, wl_surface},
};

impl Host {
    pub(crate) fn scaling(&self, surface: &wl_surface::WlSurface) -> Scaling {
        Scaling {
            fraction_120: None,
            buffer_scale: self.output_scale,
            drawn: 0,
            layers: self.subcompositor.is_some(),
            viewport: self
                .viewporter
                .as_ref()
                .map(|v| v.get_viewport(surface, &self.qh, NoEvents)),
            fraction: self
                .fractional
                .as_ref()
                .map(|f| f.get_fractional_scale(surface, &self.qh, SurfaceOf(surface.clone()))),
        }
    }

    fn rescale(
        &mut self,
        surface: &wl_surface::WlSurface,
        fraction_120: Option<u32>,
        buffer_scale: Option<i32>,
    ) {
        let Some(id) = self.slot_of(surface) else {
            return;
        };
        let Some(s) = self.slot_mut(id) else {
            return;
        };
        let layer_was = s.scaling.layer_scale();
        if let Some(n) = fraction_120 {
            s.scaling.fraction_120 = Some(n);
        }
        if let Some(n) = buffer_scale {
            s.scaling.buffer_scale = n.max(1);
        }
        let drawn = draw_scale(s.scaling.fraction_120, s.scaling.buffer_scale, s.size);
        if drawn != s.scaling.drawn || s.scaling.layer_scale() != layer_was {
            s.dirty = true;
            s.layer_failed = None;
        }
    }

    /// What slot `i` draws for at `scale`: the target the outputs it is on agree on, or the only
    /// output's before it has entered one.
    fn target_for(&self, i: usize, scale: i32) -> Target {
        let s = &self.slots[i];
        let fractional = (s.scaling.fraction_120)
            .map_or(f64::from(s.scaling.buffer_scale), |n| f64::from(n) / 120.0);
        let all: Vec<wl_output::WlOutput>;
        let on = if s.outputs.is_empty() {
            all = self.output_state.outputs().collect();
            if all.len() == 1 { &all[..] } else { &[] }
        } else {
            &s.outputs[..]
        };
        let targets = on.iter().map(|o| {
            let info = self.output_state.info(o)?;
            let order = order(info.subpixel);
            Some(Target::client(
                self.look.subpixel,
                order,
                turn(info.transform),
                fractional,
            ))
        });
        shared(targets, scale)
    }

    /// Marks slot `i` for drawing when the target its text takes has changed.
    fn retarget(&mut self, i: usize) {
        let s = &self.slots[i];
        let scale = draw_scale(s.scaling.fraction_120, s.scaling.buffer_scale, s.size);
        if self.target_for(i, scale) != s.canvas.target() {
            self.slots[i].dirty = true;
        }
    }

    /// Keeps [`Ctx::output_size`](crate::Ctx::output_size) on the largest output but `gone`, which
    /// the output state still lists while it is being destroyed.
    fn outputs_changed(&mut self, gone: Option<&wl_output::WlOutput>) {
        let infos: Vec<_> = (self.output_state.outputs())
            .filter(|o| Some(o) != gone)
            .filter_map(|o| self.output_state.info(&o))
            .collect();
        self.ctx.output_size = (infos.iter())
            .filter_map(|i| i.logical_size)
            .max_by_key(|&(w, h)| i64::from(w) * i64::from(h));
        self.ctx.screens = infos.into_iter().filter_map(|i| i.name).collect();
    }

    /// Keeps [`Ctx::screen`](crate::Ctx::screen) on the main window's first output.
    fn follow_screen(&mut self) {
        let on = (self.slots.iter().find(|s| s.id == MAIN)).and_then(|s| s.outputs.first());
        let name = on.and_then(|o| self.output_state.info(o)?.name);
        self.ctx.screen = name;
    }

    /// Set slot `i`'s blur region to `rects` (logical px) for the commit that follows; none when
    /// empty. True when that changed them.
    fn set_glass(&mut self, i: usize, rects: Vec<Rect>, qh: &QueueHandle<Host>) -> bool {
        let Some(effects) = &self.effects else {
            return false;
        };
        let s = &mut self.slots[i];
        if s.blur == rects {
            return false;
        }
        s.blur = rects;
        let surface = s.window.wl_surface();
        let effect = s
            .glass
            .get_or_insert_with(|| effects.get_background_effect(surface, qh, NoEvents));
        if s.blur.is_empty() {
            effect.set_blur_region(None);
            return true;
        }
        match smithay_client_toolkit::compositor::Region::new(&self.compositor) {
            Ok(region) => {
                for r in &s.blur {
                    region.add(r.x, r.y, r.width, r.height);
                }
                effect.set_blur_region(Some(region.wl_region()));
            }
            Err(e) => log::warn!("blur region: {e}"),
        }
        true
    }

    /// The blur region of slot `i` after a draw that reported `glass_top`: a toplevel's top rows
    /// under its frame's glass, or the border of the flyout's panel over a blurred backdrop.
    fn blur_region(&self, i: usize, glass_top: i32) -> Vec<Rect> {
        let s = &self.slots[i];
        let (w, h) = s.size;
        if s.window.toplevel().is_none() {
            let panel = (self.app.flyout())
                .filter(|f| f.id == s.id)
                .and_then(|f| f.panel);
            return match (panel, self.ctx.flyout_backdrop()) {
                (Some(p), reprisekit::flyout::Backdrop::Blurred) => {
                    ring(p, reprisekit::flyout::border(&self.ctx.theme))
                }
                _ => Vec::new(),
            };
        }
        let rows = match reprisekit::look::client_glass(&self.ctx.theme, true) {
            Some(_) => glass_top.clamp(0, h),
            None => 0,
        };
        match rows {
            0 => Vec::new(),
            rows => vec![Rect::new(0, 0, w, rows)],
        }
    }

    pub(crate) fn draw(&mut self, id: WinId, qh: &QueueHandle<Host>) {
        self.draw_frame(id, qh, None);
    }

    pub(crate) fn draw_due(&mut self, id: WinId, qh: &QueueHandle<Host>, due: Due) {
        match due {
            Due::Whole => self.draw_frame(id, qh, None),
            Due::Rects(rects) => self.draw_frame(id, qh, Some(&rects)),
        }
    }

    /// Draws window `id`; with `changed` nothing outside those rects differs from the last frame.
    pub(crate) fn draw_frame(
        &mut self,
        id: WinId,
        qh: &QueueHandle<Host>,
        changed: Option<&[Rect]>,
    ) {
        let Some(i) = self.slots.iter().position(|s| s.id == id) else {
            return;
        };
        if self.slots[i].frame_pending {
            match changed {
                Some(rects) => self.slots[i].changed.add(rects.iter().copied()),
                None => self.slots[i].dirty = true,
            }
            return;
        }
        let motion_only = self.slots[i].motion.only();
        let (w, h) = self.slots[i].size;
        let sc = &mut self.slots[i].scaling;
        let scale = draw_scale(sc.fraction_120, sc.buffer_scale, (w, h));
        if std::mem::replace(&mut sc.drawn, scale) != scale {
            self.slots[i].buffers = [None, None];
            self.slots[i].pool = None;
        }
        let (bw, bh) = (w * scale, h * scale);
        let slot = &mut self.slots[i];
        let (k, made) = match ready_buffer(
            &mut slot.pool,
            &mut slot.buffers,
            slot.attached,
            &self.shm,
            (bw, bh),
        ) {
            Ok(k) => k,
            Err(e) => return self.no_buffer(i, &e),
        };
        if self.shm_trouble.drawn() {
            log::info!("shm buffers are back");
        }
        self.ctx.icons.set_scale(scale);
        let target = self.target_for(i, scale);
        // Read once: the clear, the motion frame and the copy must agree on it.
        let keeps = self.app.keeps_canvas(id);
        let mut canvas = std::mem::replace(&mut self.slots[i].canvas, Canvas::new(0, 0));
        let mut fresh =
            (canvas.width, canvas.height, canvas.target()) == (w as u32, h as u32, target);
        let only = match motion_only {
            true => Some(Only::Motion),
            false => changed.map(Only::Rects),
        };
        let start = (self.slots[i].motion).start(fresh, keeps, only, (w, h));
        match start {
            FrameStart::New => canvas = Canvas::with_target(w as u32, h as u32, target),
            FrameStart::Clear => canvas.pixels.fill(0),
            FrameStart::Keep | FrameStart::Redraw(_) => {}
        }
        self.ctx.size = (w, h);
        self.ctx.maximized = self.slots[i].maximized;
        self.ctx.at_pick = self.slots[i].fit().at_pick();
        self.ctx.flyout = self.slots[i].flyout;
        self.ctx.reader = self.slots[i].access.state.active;
        let preedit = self
            .text_input
            .as_ref()
            .filter(|t| t.entered == Some(id))
            .and_then(|t| t.preedit().cloned());
        filedlg::follow_scale(&mut *self.app, id, scale, &mut self.ctx);
        let s = &mut self.slots[i];
        if s.layer_failed.is_some_and(|size| size != (w, h)) {
            s.layer_failed = None;
        }
        let fraction = match s.layer_failed {
            Some(_) => None,
            None => s.scaling.layer_scale(),
        };
        canvas.set_preedit(preedit.clone());
        let kept_motion = motion_only && fresh && keeps;
        // One time for each pass over the window, so its moving parts stay in step.
        let at = self.motion.now();
        let last = self.slots[i].last_drawn();
        let part_only = start.areas().is_some();
        let (mut drawn, mut moving, start) = motion::paint(&mut canvas, start, &last, |c| {
            self.draw_app(i, c, scale, fraction, kept_motion, at)
        });
        // A frame for moving parts alone leaves out what the program changed and did not say, and
        // a whole one would show it.
        let mut whole = None;
        if frame_checks()
            && start.areas().is_some()
            && !(motion_only && self.slots[i].changed.doubts())
        {
            let mut c = Canvas::with_target(w as u32, h as u32, target);
            c.set_preedit(preedit.clone());
            self.draw_app(i, &mut c, scale, fraction, kept_motion, at);
            whole = Some(c);
        }
        // The one area a frame for named rects keeps to is all of the layer that changed.
        let part = match start.areas() {
            Some(&[area]) if !motion_only => Some(area),
            _ => None,
        };
        // A layer that cannot show falls back at once: the window draws again without one, and
        // `draw_layer` has hidden it.
        if let Err(e) = self.draw_layer(i, fraction, part, qh) {
            log::warn!("layer: {e}");
            self.slots[i].layer_failed = Some((w, h));
            canvas = Canvas::with_scale(w as u32, h as u32, scale);
            canvas.set_preedit(preedit);
            (fresh, whole) = (false, None);
            (drawn, moving) = self.draw_app(i, &mut canvas, scale, None, false, at);
        }
        let areas = start.areas().filter(|_| fresh);
        let Drawn {
            spot, caret, sides, ..
        } = drawn;
        if self.focus == Some(id) && caret_moved(self.slots[i].spot.as_ref(), spot.as_ref()) {
            self.xkb.end_sequence();
        }
        self.slots[i].spot = spot.clone();
        if canvas.take_reread() {
            self.slots[i].access.state.dirty = true;
        }
        // The window's draw follows its model; so do its menu's popups. Motion alone leaves the
        // model, and so the popups, as they were.
        if !motion_only {
            self.menu_changed(id);
        }
        let blur = self.blur_region(i, sides.glass_top);
        self.slots[i].sides = sides;
        let glass_moved = self.set_glass(i, blur, qh);
        let motion = &mut self.slots[i].motion;
        let moved = motion.drawn(moving.ask, Instant::now());
        motion.rested(moving.rests, areas);
        let missed = areas.is_some_and(|a| self.slots[i].motion.outside(a));
        if missed {
            self.slots[i].dirty = true;
        }
        self.arm_motion();
        let told = canvas.take_damage();
        let damage = match areas {
            Some(areas) => (!glass_moved).then(|| areas.to_vec()),
            None => frame_damage(told, moved),
        };
        // A frame for moving parts alone leaves out what the program changed and did not say.
        let all = areas.is_none() || !motion_only;
        self.slots[i].blink.drawn(caret, all);
        if all {
            self.slots[i].changed.drawn();
        }
        self.arm_blink();
        if (self.text_input.as_mut()).is_some_and(|t| t.sync(id, spot)) {
            self.slots[i].dirty = true;
        }
        // After the draw: the tree reads layout the draw cached.
        let mapped = self.slots[i].mapped;
        self.slots[i].access.state.after_draw(mapped);
        self.publish(id);
        let slot = &mut self.slots[i];
        let pool = slot.pool.as_mut().expect("ready_buffer made the pool");
        let buffer = slot.buffers[k]
            .as_ref()
            .expect("ready_buffer made the buffer");
        let last = last_frame(slot.attached, (k, made), slot.mapped, glass_moved)
            .and_then(|a| slot.buffers[a].as_ref());
        let damage = surface_damage(damage, start.keeps_pixels() && fresh, scale, || {
            let shown = pool.raw_data_mut(&last?.slot());
            changed_rects(shown, &canvas.pixels, bw as usize)
        });
        let copy = stale_copy(&mut slot.stale, k, made, damage.clone());
        let target = pool.canvas(buffer).expect("a released buffer");
        copy_rects(target, &canvas.pixels, bw as usize, copy.as_deref());
        if part_only && frame_checks() {
            let off = whole.map(|whole| differs_in(target, &whole));
            count_frame(id, areas, off, missed);
        }
        let rects = damage.unwrap_or_else(|| vec![(0, 0, bw, bh)]);
        let s = &mut self.slots[i];
        s.attached = k;
        s.canvas = canvas;
        // The layer lies below the window's surface and shows only through non-opaque pixels,
        // whose tiles stay out of the region.
        s.opaque.update(&s.canvas.pixels, (bw, bh), &rects);
        if let Some(region) = s.opaque.changed((w, h)) {
            set_opaque(s.window.wl_surface(), &self.compositor, region);
        }
        let surface = s.window.wl_surface();
        match &s.scaling.viewport {
            Some(v) => v.set_destination(w, h),
            None => surface.set_buffer_scale(scale),
        }
        for (x, y, w, h) in rects {
            surface.damage_buffer(x, y, w, h);
        }
        surface.frame(qh, FrameCallbackData(surface.clone()));
        s.frame_pending = true;
        s.buffers[k]
            .as_ref()
            .expect("buffer")
            .attach_to(surface)
            .expect("attach");
        s.window.commit();
        if !std::mem::replace(&mut s.mapped, true) {
            self.sync_children();
        }
    }
}

impl Host {
    /// Has the program draw slot `i` into `canvas` at `scale`, laid out for a layer at `fraction`
    /// ([`Extended::follow_fraction`](crate::Extended::follow_fraction)), with the edit menu and
    /// a form's or a list cell's tip over it, its moving parts as they are at host clock `at`.
    fn draw_app(
        &mut self,
        i: usize,
        canvas: &mut Canvas,
        scale: i32,
        fraction: Option<f64>,
        motion_only: bool,
        at: Duration,
    ) -> (Drawn, Moving) {
        let id = self.slots[i].id;
        // Only the active window draws as active (a dialog's default
        // button): a toplevel as the compositor
        // says while the keys reach it, a flyout while it has the keyboard.
        self.ctx.theme.active = match self.slots[i].window {
            Shell::Toplevel(_) => self.slots[i].activation.shows(),
            Shell::Layer(_) => self.focus == Some(id),
        };
        // A window that is not active has no clock: its parts keep still.
        let clock = self.ctx.theme.active.then_some(at);
        canvas.set_clock(clock);
        if let Some(p) = self.slots[i].motion.pulse(clock) {
            canvas.set_pulse(p);
        }
        canvas.set_reduce_motion(self.look.reduce_motion);
        canvas.set_caret_on(self.ctx.caret_on);
        canvas.set_motion_only(motion_only);
        self.ctx.theme.access_keys = self.slots[i].cues.keys;
        self.ctx.theme.maximized = self.slots[i].maximized;
        self.app.follow_fraction(id, fraction);
        self.app.follow_scale(id, scale, &mut self.ctx);
        let paste = self.edit_menu.is_pending(id) && self.clipboard_text();
        let within = self.menu_within(self.slots[i].size);
        let box_owner = crate::filebox::owner(&self.file_box, id);
        let app = &mut self.app;
        let menu = &mut self.edit_menu;
        let slot = &mut self.slots[i];
        let (last_tip, offered) = (&mut slot.tip, &mut slot.offered);
        let pointer_here = self.pointer_in == Some(id);
        let spot = self.ctx.at_scale(scale, |ctx| {
            match box_owner {
                Some(owner) => Host::draw_file_box(&mut **app, owner, canvas, ctx),
                None => app.draw(id, canvas, ctx),
            }
            let offer = canvas.take_offer().filter(|_| pointer_here);
            *offered = form::OfferedTip::follow(offered.take(), offer);
            let cell = || offered.as_ref().and_then(|o| o.shown()).cloned();
            if let Some(tip) = canvas.take_tip().or_else(cell) {
                canvas.report_tip(tip);
            }
            // A form's label tip goes over everything; a kept canvas would keep its pixels.
            if app.keeps_canvas(id) {
                canvas.take_tip();
            } else {
                let tip = form::draw_tip(canvas, &ctx.text, &ctx.forms());
                for r in tip.iter().chain(last_tip.iter()) {
                    canvas.widen_damage(*r);
                }
                *last_tip = tip;
            }
            let spot = canvas.take_spot();
            let cx = MenuCtx {
                text: &ctx.text,
                theme: &ctx.theme,
                px: ctx.theme.fonts.size_px,
                within,
            };
            menu.drawn(id, spot.as_ref(), paste, &cx);
            spot
        });
        self.arm_blink();
        let drawn = Drawn {
            spot,
            tip: self.slots[i].tip,
            caret: canvas.take_caret(),
            sides: Sides {
                glass_top: canvas.take_glass_top(),
                layer: fraction.and_then(|_| self.app.layer(id)),
                fraction,
                active: std::mem::replace(&mut self.ctx.theme.active, true),
                access_keys: std::mem::take(&mut self.ctx.theme.access_keys),
                maximized: std::mem::take(&mut self.ctx.theme.maximized),
                preedit: canvas.preedit().cloned(),
            },
        };
        (drawn, Moving::take(canvas))
    }

    /// Slot `i`'s [`Extended::layer`](crate::Extended::layer) at `fraction`, for the window's
    /// commit that follows; hidden while it has none, or after an error. With `part` nothing
    /// outside that rect of the window changed since the last frame.
    fn draw_layer(
        &mut self,
        i: usize,
        fraction: Option<f64>,
        part: Option<Rect>,
        qh: &QueueHandle<Host>,
    ) -> Result<(), String> {
        let id = self.slots[i].id;
        let shown = (fraction.zip(self.app.layer(id)))
            .filter(|&(f, at)| !at.is_empty() && !at.scaled_by(f).is_empty());
        let (Some((f, at)), Some(sub), Some(viewporter)) =
            (shown, &self.subcompositor, &self.viewporter)
        else {
            if let Some(layer) = &mut self.slots[i].layer {
                layer.hide();
            }
            return Ok(());
        };
        let key = self.app.layer_key(id, &self.ctx);
        let s = &mut self.slots[i];
        let layer = s.layer.get_or_insert_with(|| {
            Layer::new(s.window.wl_surface(), sub, &self.compositor, viewporter, qh)
        });
        let (app, ctx) = (&mut self.app, &self.ctx);
        let shown = layer.show(&self.shm, at, f, key, part, |c| app.draw_layer(id, c, ctx));
        if shown.is_err() {
            layer.hide();
        }
        shown
    }

    /// No shm buffer for slot `i`'s frame: it stays dirty and a timer tries again shortly. The
    /// first failure of a run is logged; a run that goes on is told to the program
    /// ([`Extended::draw_failed`](crate::Extended::draw_failed)).
    fn no_buffer(&mut self, i: usize, e: &str) {
        self.slots[i].dirty = true;
        let (log, tell) = self.shm_trouble.failed();
        if log {
            log::warn!("no shm buffer for a frame, trying again: {e}");
        }
        if !self.shm_retry {
            let timer = Timer::from_duration(SHM_RETRY);
            let armed = self
                .loop_handle
                .insert_source(timer, |_, _, host: &mut Host| {
                    host.shm_retry = false;
                    TimeoutAction::Drop
                });
            self.shm_retry = armed.is_ok();
        }
        if tell {
            self.heard(false);
            let reply = self.app.draw_failed(e);
            self.apply(MAIN, reply);
        }
    }
}

/// The wait before a frame that found no shm buffer tries again.
const SHM_RETRY: Duration = Duration::from_millis(100);

/// Failed tries in a row after which the program hears that its windows cannot draw: 5 s.
pub(crate) const SHM_TELL_AFTER: u32 = 50;

/// A run of frames that found no shm buffer (out of memory or file descriptors).
#[derive(Debug, Default)]
pub(crate) struct ShmTrouble {
    failures: u32,
}

impl ShmTrouble {
    /// One more failed try: whether to log it (the first of a run) and whether to tell the
    /// program (once, at [`SHM_TELL_AFTER`]).
    pub(crate) fn failed(&mut self) -> (bool, bool) {
        self.failures = self.failures.saturating_add(1);
        (self.failures == 1, self.failures == SHM_TELL_AFTER)
    }

    /// A frame got its buffer; whether that ended a run.
    pub(crate) fn drawn(&mut self) -> bool {
        std::mem::take(&mut self.failures) > 0
    }
}

/// Set `surface`'s opaque region to `rects` (surface-local) from the next commit; none unsets it.
fn set_opaque(
    surface: &wl_surface::WlSurface,
    compositor: &CompositorState,
    rects: &[(i32, i32, i32, i32)],
) {
    if rects.is_empty() {
        surface.set_opaque_region(None);
        return;
    }
    match smithay_client_toolkit::compositor::Region::new(compositor) {
        Ok(region) => {
            for &(x, y, w, h) in rects {
                region.add(x, y, w, h);
            }
            surface.set_opaque_region(Some(region.wl_region()));
        }
        Err(e) => log::warn!("opaque region: {e}"),
    }
}

/// Whether the caret went to another field between two draws, into the first one or out of the last.
fn caret_moved(was: Option<&TextSpot>, now: Option<&TextSpot>) -> bool {
    match (was, now) {
        (Some(was), Some(now)) => !was.same_field(now),
        _ => was.is_some() != now.is_some(),
    }
}

/// Which of `buffers` the next `bw` x `bh` frame goes into, made in `pool` (made too) when needed,
/// and whether it was made.
pub(crate) fn ready_buffer(
    pool: &mut Option<SlotPool>,
    buffers: &mut [Option<Buffer>; 2],
    attached: usize,
    shm: &Shm,
    (bw, bh): (i32, i32),
) -> Result<(usize, bool), String> {
    if pool.is_none() {
        let made = shmpool::new_pool(bw as usize * bh as usize * 4, shm)
            .map_err(|e| format!("shm pool: {e}"))?;
        *pool = Some(made);
    }
    let pool = pool.as_mut().expect("made above");
    let free = buffers
        .each_ref()
        .map(|b| b.as_ref().map(|b| b.canvas(pool).is_some()));
    let (k, make) = next_buffer(free, attached);
    if make {
        let (buffer, _) =
            shmpool::create_buffer(pool, bw, bh).map_err(|e| format!("shm buffer: {e}"))?;
        buffers[k] = Some(buffer);
    }
    Ok((k, make))
}

/// Buffer-px rects `(x, y, width, height)` of a shm buffer that lag the canvas; `None`: all of it.
pub(crate) type Stale = Option<Vec<(i32, i32, i32, i32)>>;

/// Past this many rects a buffer's stale list becomes their bounding box.
const STALE_RECTS: usize = 32;

/// The rects a frame copies into buffer `k`: what `k` lags (all of it when `made`) and the
/// frame's damage (`None`: drawn whole). `k` then matches the canvas, and the other buffer
/// lags it by the frame's damage too.
pub(crate) fn stale_copy(stale: &mut [Stale; 2], k: usize, made: bool, frame: Stale) -> Stale {
    let lagged = if made { None } else { stale[k].take() };
    stale[k] = Some(Vec::new());
    let other = &mut stale[1 - k];
    *other = joined(other.take(), frame.clone());
    joined(lagged, frame)
}

/// `a` and `b` together, leaving out a rect that another one holds.
fn joined(a: Stale, b: Stale) -> Stale {
    let mut rects = a?;
    for r in b? {
        if !rects.iter().any(|&o| holds(o, r)) {
            rects.retain(|&o| !holds(r, o));
            rects.push(r);
        }
    }
    if rects.len() <= STALE_RECTS {
        return Some(rects);
    }
    let (x0, y0, x1, y1) = rects.iter().fold(
        (i32::MAX, i32::MAX, i32::MIN, i32::MIN),
        |(x0, y0, x1, y1), &(x, y, w, h)| {
            (
                x0.min(x),
                y0.min(y),
                x1.max(x.saturating_add(w)),
                y1.max(y.saturating_add(h)),
            )
        },
    );
    Some(vec![(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))])
}

fn holds((x, y, w, h): (i32, i32, i32, i32), (rx, ry, rw, rh): (i32, i32, i32, i32)) -> bool {
    rx >= x
        && ry >= y
        && rx.saturating_add(rw) <= x.saturating_add(w)
        && ry.saturating_add(rh) <= y.saturating_add(h)
}

/// Copies the buffer-px `rects` of `pixels`, `width` px a row, into `target`; `None`, or rects
/// whose parts inside the buffer add up to its area, copy all.
pub(crate) fn copy_rects(
    target: &mut [u8],
    pixels: &[u32],
    width: usize,
    rects: Option<&[(i32, i32, i32, i32)]>,
) {
    let Some(rects) = rects else {
        return copy_pixels(target, pixels);
    };
    let height = pixels.len().checked_div(width).unwrap_or(0);
    let span = |at: i32, len: i32, end: usize| {
        let clamp = |v: i32| (v.max(0) as usize).min(end);
        (clamp(at), clamp(at.saturating_add(len)))
    };
    let spans: Vec<_> = rects
        .iter()
        .map(|&(x, y, w, h)| (span(x, w, width), span(y, h, height)))
        .collect();
    let area: usize = spans
        .iter()
        .map(|&((x0, x1), (y0, y1))| x1.saturating_sub(x0) * y1.saturating_sub(y0))
        .sum();
    if area >= pixels.len() {
        return copy_pixels(target, pixels);
    }
    for ((x0, x1), (y0, y1)) in spans {
        for row in y0..y1 {
            let (a, b) = (row * width + x0, row * width + x1);
            if let Some(t) = target.get_mut(a * 4..b * 4) {
                copy_pixels(t, &pixels[a..b]);
            }
        }
    }
}

/// Which of a slot's two buffers the next frame goes into, and whether to
/// make it. `free[k]` is `None` for a buffer not made yet, else whether the
/// compositor released it. Reuse a released one, else make a missing one,
/// else replace the one not attached last.
pub(crate) fn next_buffer(free: [Option<bool>; 2], attached: usize) -> (usize, bool) {
    if let Some(k) = free.iter().position(|f| *f == Some(true)) {
        (k, false)
    } else if let Some(k) = free.iter().position(Option::is_none) {
        (k, true)
    } else {
        (1 - attached, true)
    }
}

/// Reported logical rects as buffer-px `(x, y, width, height)` at `scale`.
pub(crate) fn buffer_damage(rects: &[Rect], scale: i32) -> Vec<(i32, i32, i32, i32)> {
    rects
        .iter()
        .map(|r| (r.x * scale, r.y * scale, r.width * scale, r.height * scale))
        .collect()
}

/// The damage of a frame drawn whole or over a kept canvas: what the canvas reported (None: all
/// of it) and where moving parts moved.
pub(crate) fn frame_damage(
    canvas: Option<Vec<Rect>>,
    moved: Option<Vec<Rect>>,
) -> Option<Vec<Rect>> {
    let mut rects = canvas?;
    rects.extend(moved.into_iter().flatten());
    Some(rects)
}

/// Whether `REPRISE_CHECK_FRAMES` is set: each frame that draws less than its window is drawn a
/// second time whole, and one that differs is logged.
fn frame_checks() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("REPRISE_CHECK_FRAMES").is_some());
    *ON
}

/// Where a buffer's bytes `shown` differ from the canvas `whole`, in logical px; empty when they
/// do not.
pub(crate) fn differs_in(shown: &[u8], whole: &Canvas) -> Rect {
    let mut c = Canvas::with_target(whole.width, whole.height, whole.target());
    for (px, b) in c.pixels.iter_mut().zip(shown.as_chunks::<4>().0) {
        *px = u32::from_le_bytes(*b);
    }
    c.differing_rect(whole)
}

/// The frames begun for a part of a window, for `REPRISE_CHECK_FRAMES`.
#[derive(Clone, Copy)]
struct FrameCount {
    all: u32,
    wrong: u32,
    /// Those that drew the whole window after all, or have a whole frame follow.
    whole: u32,
}

/// Counts a frame of window `id` begun for a part of it that drew `areas` alone, or all of it when
/// `None`: `off` is where its buffer differs from a whole frame, if that was compared, and `missed`
/// says that a whole frame follows. Logs one that differs, and the count every 50 frames.
fn count_frame(id: WinId, areas: Option<&[Rect]>, off: Option<Rect>, missed: bool) {
    static COUNT: Mutex<FrameCount> = Mutex::new(FrameCount {
        all: 0,
        wrong: 0,
        whole: 0,
    });
    let off = off.filter(|r| !r.is_empty());
    let FrameCount { all, wrong, whole } = {
        let mut count = COUNT.lock().unwrap_or_else(|e| e.into_inner());
        count.all += 1;
        count.wrong += u32::from(off.is_some());
        count.whole += u32::from(missed || areas.is_none());
        *count
    };
    if let Some(off) = off {
        log::error!("frame check: window {id:?} drew {areas:?} and is wrong in {off:?}");
    }
    if all % 50 == 0 {
        log::info!(
            "frame check: {all} frames for a part of a window, {wrong} wrong, {whole} made whole"
        );
    }
}

/// The buffer-px rects a frame damages: the reported ones on a `kept` canvas, else what `changed`
/// finds, as a canvas cleared for the draw may differ anywhere. `None`: the whole buffer.
pub(crate) fn surface_damage(
    damage: Option<Vec<Rect>>,
    kept: bool,
    scale: i32,
    changed: impl FnOnce() -> Stale,
) -> Stale {
    match kept.then_some(damage).flatten() {
        Some(rects) => Some(buffer_damage(&rects, scale)),
        None => changed(),
    }
}

/// The buffer to compare a frame going into buffer `k` with: the `attached` one, which holds the
/// last frame unless `k` was `made` in its place. `None` when the frame counts as changed whole:
/// the window's first, and one whose glass region moved.
pub(crate) fn last_frame(
    attached: usize,
    (k, made): (usize, bool),
    mapped: bool,
    glass_moved: bool,
) -> Option<usize> {
    let replaced = made && k == attached;
    (mapped && !glass_moved && !replaced).then_some(attached)
}

/// Unchanged rows between two changed ones that [`changed_rects`] still puts in one rect: the gaps
/// inside a line of text.
const ROW_GAP: usize = 16;

/// Where `pixels`, `width` px a row, differ from `shown`, the bytes of the last frame's buffer: a
/// rect per band of rows. A frame like the last one damages its first pixel, as the compositor
/// takes a new buffer under no damage for changed whole. `None`, all of it, when the bands
/// take up half the rows (the rest is not compared) or the two cannot be compared.
pub(crate) fn changed_rects(shown: &[u8], pixels: &[u32], width: usize) -> Stale {
    let shown = shown.get(..pixels.len() * 4)?.as_chunks::<4>().0;
    if width == 0 || pixels.is_empty() {
        return None;
    }
    // Left, top, right and bottom, the last two past the end.
    let mut bands: Vec<[usize; 4]> = Vec::new();
    let (rows, mut covered) = (pixels.len() / width, 0);
    for (y, (was, now)) in (shown.chunks_exact(width).zip(pixels.chunks_exact(width))).enumerate() {
        let diff = |(a, b): (&[u8; 4], &u32)| u32::from_le_bytes(*a) ^ b;
        // Most rows are the same: a fold over a whole one vectorizes, a search does not.
        if was.iter().zip(now).fold(0, |d, px| d | diff(px)) == 0 {
            continue;
        }
        let differs = |px| diff(px) != 0;
        let x0 = was.iter().zip(now).position(differs).unwrap_or(0);
        let x1 = was
            .iter()
            .zip(now)
            .rposition(differs)
            .map_or(width, |x| x + 1);
        match bands.last_mut() {
            Some(b) if y - b[3] < ROW_GAP => {
                covered += y + 1 - b[3];
                *b = [b[0].min(x0), b[1], b[2].max(x1), y + 1];
            }
            _ => {
                covered += 1;
                bands.push([x0, y, x1, y + 1]);
            }
        }
        if covered * 2 >= rows {
            return None;
        }
    }
    if bands.is_empty() {
        return Some(vec![(0, 0, 1, 1)]);
    }
    let rect =
        |[x0, y0, x1, y1]: [usize; 4]| (x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32);
    Some(bands.into_iter().map(rect).collect())
}

pub(crate) fn copy_pixels(target: &mut [u8], pixels: &[u32]) {
    let n = pixels.len().min(target.len() / 4);
    #[cfg(target_endian = "little")]
    {
        // SAFETY: `u32` has no padding and any bit pattern is a valid
        // byte; the slice covers exactly `n` words of `pixels`.
        let bytes = unsafe { std::slice::from_raw_parts(pixels.as_ptr() as *const u8, n * 4) };
        target[..n * 4].copy_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    for (dst, px) in target.as_chunks_mut::<4>().0.iter_mut().zip(&pixels[..n]) {
        *dst = px.to_le_bytes();
    }
}

impl CompositorHandler for Host {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if !self.rescale_drag_icon(surface, factor) {
            self.rescale(surface, None, Some(factor));
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        let Some(id) = self.slot_of(surface) else {
            return;
        };
        let Some(s) = self.slot_mut(id) else {
            return;
        };
        s.frame_pending = false;
        if let Some(due) = s.take_due() {
            self.draw_due(id, qh, due);
        } else if s.motion.waiting() {
            self.draw_motion(id, qh);
        }
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if let Some(i) = (self.slots.iter()).position(|s| s.window.wl_surface() == surface)
            && !self.slots[i].outputs.contains(output)
        {
            self.slots[i].outputs.push(output.clone());
            self.retarget(i);
            self.follow_screen();
        }
        let info = self.output_state.info(output);
        if let Some(size) = info.as_ref().and_then(|i| i.logical_size)
            && self
                .slots
                .iter()
                .any(|s| s.id == MAIN && s.window.wl_surface() == surface)
        {
            CAPTION_FIT.with_borrow_mut(|(_, w)| *w = Some(size.0));
            self.send(MAIN, Event::Output(size));
        }
        if let Some((origin, size)) =
            info.and_then(|i| Some((i.logical_position?, i.logical_size?)))
            && let Some(s) = self
                .slots
                .iter_mut()
                .find(|s| s.window.wl_surface() == surface)
            && let Some(p) = &mut s.flyout
            && p.entered(origin, size)
        {
            s.dirty = true;
        }
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if let Some(i) = (self.slots.iter()).position(|s| s.window.wl_surface() == surface) {
            self.slots[i].outputs.retain(|o| o != output);
            self.retarget(i);
            self.follow_screen();
        }
    }
}

impl OutputHandler for Host {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.outputs_changed(None);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        self.outputs_changed(None);
        self.follow_screen();
        // A turn may lay the panel's subpixels another way across the windows on it.
        for i in 0..self.slots.len() {
            if self.slots[i].outputs.contains(&o) {
                self.retarget(i);
            }
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        self.outputs_changed(Some(&o));
        for i in 0..self.slots.len() {
            if self.slots[i].outputs.contains(&o) {
                self.slots[i].outputs.retain(|x| x != &o);
                self.retarget(i);
            }
        }
        self.follow_screen();
    }
}

impl ShmHandler for Host {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

struct SurfaceOf(wl_surface::WlSurface);

impl Dispatch2<wp_fractional_scale_v1::WpFractionalScaleV1, Host> for SurfaceOf {
    fn event(
        &self,
        host: &mut Host,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Host>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            host.rescale(&self.0, Some(scale), None);
        }
    }
}

/// `panel`'s border, `border` px wide, as four rects that do not overlap; all of `panel` when the
/// border leaves nothing inside.
pub(crate) fn ring(panel: Rect, border: i32) -> Vec<Rect> {
    let mut rects = panel.around(&panel.inset(border)).to_vec();
    rects.retain(|r| !r.is_empty());
    rects
}

/// The target every one of `targets` agrees on at `scale`, else grey text at `scale`; `None` is an
/// output not described yet.
fn shared(targets: impl IntoIterator<Item = Option<Target>>, scale: i32) -> Target {
    let mut targets = targets.into_iter();
    let first = targets.next().flatten();
    first
        .filter(|t| t.scale() == scale && targets.all(|o| o == Some(*t)))
        .unwrap_or(Target::plain(scale))
}

/// wl_output's subpixel order as the kit names it.
fn order(s: wl_output::Subpixel) -> Order {
    match s {
        wl_output::Subpixel::None => Order::None,
        wl_output::Subpixel::HorizontalRgb => Order::Rgb,
        wl_output::Subpixel::HorizontalBgr => Order::Bgr,
        wl_output::Subpixel::VerticalRgb => Order::Vrgb,
        wl_output::Subpixel::VerticalBgr => Order::Vbgr,
        _ => Order::Unknown,
    }
}

/// wl_output's transform as the kit names it.
fn turn(t: wl_output::Transform) -> Turn {
    match t {
        wl_output::Transform::_90 => Turn::R90,
        wl_output::Transform::_180 => Turn::R180,
        wl_output::Transform::_270 => Turn::R270,
        wl_output::Transform::Flipped => Turn::Flipped,
        wl_output::Transform::Flipped90 => Turn::Flipped90,
        wl_output::Transform::Flipped180 => Turn::Flipped180,
        wl_output::Transform::Flipped270 => Turn::Flipped270,
        _ => Turn::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::{Lcd, Subpixel};

    fn on(order: Order) -> Option<Target> {
        Some(Target::client(Subpixel::Auto, order, Turn::Normal, 1.0))
    }

    #[test]
    fn the_caret_moves_between_fields_and_from_or_to_none() {
        let spot = |x, text| {
            let field = Rect::new(x, 0, 80, 20);
            reprisekit::textedit::TextEdit::new(text, false).spot(field, field)
        };
        let (name, typed, other) = (spot(0, ""), spot(0, "a"), spot(100, ""));
        assert!(!caret_moved(Some(&name), Some(&typed)));
        assert!(caret_moved(Some(&name), Some(&other)));
        assert!(caret_moved(None, Some(&name)), "from a list");
        assert!(caret_moved(Some(&name), None));
        assert!(!caret_moved(None, None));
    }

    #[test]
    fn a_window_on_outputs_that_agree_takes_their_order() {
        let t = shared([on(Order::Rgb), on(Order::Rgb)], 1);
        assert_eq!(t.lcd(), Some(Lcd::Rgb));
    }

    #[test]
    fn a_window_across_outputs_whose_orders_differ_draws_grey() {
        assert_eq!(
            shared([on(Order::Rgb), on(Order::Bgr)], 1),
            Target::plain(1)
        );
        assert_eq!(shared([on(Order::Rgb), None], 1), Target::plain(1));
    }

    #[test]
    fn a_window_on_no_output_or_at_another_scale_draws_grey() {
        assert_eq!(shared([], 1), Target::plain(1));
        assert_eq!(shared([on(Order::Rgb)], 2), Target::plain(2));
    }
}
