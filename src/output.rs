//! Which mode, scale and transform a connector runs, where its output sits, and what the shell
//! redoes when that changes (`State::update_layout`). `backend` drives the connectors.
//!
//! Outputs line up left to right in the order they came, at y 0, unless a saved layout
//! (`outputlayouts`), `[[outputs]] position` or output management placed them: placed ones keep
//! their position and the others follow right of the rightmost (`place`). An output that comes back
//! without a configured position returns to where it was (`Places`).

use std::cell::Cell;

use reprisekit::controls::arrange;
use reprisekit::controls::{cliphistory::ClipHistory, emojipicker::EmojiPicker};
use reprisekit::raster::{Order, Subpixel as SubpixelSetting, Target, Turn, draw_scale, published};
use reprisekit::style::Part;
use reprisescene::{BufferId, TreeId};
use smithay::{
    backend::input::InputTime,
    output::{Output, Scale, Subpixel},
    utils::{Logical, Point, Rectangle, Size, Transform},
};

use crate::{
    backend::Enable,
    compositor::{DeskScene, State},
    config::{OutputConfig, OutputMode, VrrPolicy, primary_output},
    console::Side,
    outputlayouts::entry_of,
    raster::{Canvas, Rect},
    window::WindowId,
};

/// The connector's own subpixel order; wl_output carries the order [`published`] makes of it.
struct PanelOrder(Order);

/// Record `drm`, the connector's subpixel order, on a new monitor's `output`.
pub(crate) fn set_panel_order(output: &Output, drm: Order) {
    output.user_data().insert_if_missing(|| PanelOrder(drm));
}

/// Recorded at connect, else what wl_output carries.
fn panel_order(output: &Output) -> Order {
    match output.user_data().get::<PanelOrder>() {
        Some(PanelOrder(o)) => *o,
        None => order(output.physical_properties().subpixel),
    }
}

/// None when wl_output already carries it, or for an output without a recorded connector order.
fn republished(setting: SubpixelSetting, output: &Output) -> Option<Subpixel> {
    let PanelOrder(drm) = output.user_data().get::<PanelOrder>()?;
    let want = subpixel(published(setting, *drm, false));
    (output.physical_properties().subpixel != want).then_some(want)
}

pub(crate) fn republish_subpixel(state: &State) {
    let mut outputs = state.scene.outputs().to_vec();
    outputs.extend(crate::backend::parked_outputs(state));
    for o in outputs {
        if let Some(s) = republished(state.config.subpixel, &o) {
            o.set_subpixel(s);
        }
    }
}

pub(crate) fn order(s: Subpixel) -> Order {
    match s {
        Subpixel::Unknown => Order::Unknown,
        Subpixel::None => Order::None,
        Subpixel::HorizontalRgb => Order::Rgb,
        Subpixel::HorizontalBgr => Order::Bgr,
        Subpixel::VerticalRgb => Order::Vrgb,
        Subpixel::VerticalBgr => Order::Vbgr,
    }
}

pub(crate) fn subpixel(o: Order) -> Subpixel {
    match o {
        Order::Unknown => Subpixel::Unknown,
        Order::None => Subpixel::None,
        Order::Rgb => Subpixel::HorizontalRgb,
        Order::Bgr => Subpixel::HorizontalBgr,
        Order::Vrgb => Subpixel::VerticalRgb,
        Order::Vbgr => Subpixel::VerticalBgr,
    }
}

/// Smithay's transform as the kit names it; both follow wl_output.
pub(crate) fn turn(t: Transform) -> Turn {
    match t {
        Transform::Normal => Turn::Normal,
        Transform::_90 => Turn::R90,
        Transform::_180 => Turn::R180,
        Transform::_270 => Turn::R270,
        Transform::Flipped => Turn::Flipped,
        Transform::Flipped90 => Turn::Flipped90,
        Transform::Flipped180 => Turn::Flipped180,
        Transform::Flipped270 => Turn::Flipped270,
    }
}

/// Its shadow stops at the output's edge instead of drawing, and asking for frames, on a neighbour.
pub fn keep_on(scene: &mut DeskScene, tree: TreeId, output: &Output) {
    scene.set_kept_on(tree, Some(output));
}

/// Returns whether any pixel differs from those shown before.
pub fn upload_scaled(scene: &mut DeskScene, sb: BufferId, canvas: &Canvas, scale: i32) -> bool {
    let scale = scale.max(1);
    let (w, h) = (canvas.width as i32, canvas.height as i32);
    let changed = scene.buffer_set_canvas(sb, &canvas.pixels, w, h);
    scene.buffer_set_dest_size(sb, Some((w / scale, h / scale).into()));
    !changed.is_empty()
}

/// The compositor's own notes on an output, in its user data.
#[derive(Default)]
struct Spot {
    /// Set by output management; None when automatic.
    placement: Cell<Option<Point<i32, Logical>>>,
    /// A built-in panel's transform before auto-rotation turned it, and the turn.
    turned: Cell<Option<(Transform, Transform)>>,
    /// Where the layout has it, which need not begin at 0,0 ([`State::place_outputs`]).
    place: Cell<Point<i32, Logical>>,
    /// None before the output's first layout and once it leaves.
    laid_out: Cell<Option<Rect>>,
    /// What stands a panel upright that is mounted turned; Normal for any other.
    panel: Cell<Transform>,
}

fn spot(output: &Output) -> &Spot {
    output.user_data().get_or_insert(Spot::default)
}

/// Record how a new monitor's panel is mounted; it stands upright until something turns it.
pub(crate) fn set_panel_turn(output: &Output, t: Transform) {
    spot(output).panel.set(t);
    output.change_current_state(None, Some(t), None, None);
}

pub(crate) fn panel_turn(output: &Output) -> Transform {
    spot(output).panel.get()
}

/// Without auto-rotation's turn: what saved layouts keep.
pub fn chosen_transform(output: &Output) -> Transform {
    match spot(output).turned.get() {
        Some((base, turn)) if output.current_transform() == turn => base,
        _ => output.current_transform(),
    }
}

/// `asked` equal to a panel's turn, which output management publishes, keeps the turn; any other
/// forgets it.
fn asked_transform(output: &Output, asked: Transform) -> Transform {
    let now = output.current_transform();
    if let Some((_, turn)) = spot(output).turned.get()
        && now == turn
        && asked == turn
    {
        return now;
    }
    forget_turn(output);
    asked
}

/// True when a turn was forgotten.
pub fn forget_turn(output: &Output) -> bool {
    spot(output).turned.take().is_some()
}

/// The box `from` was last laid out at; the caller hands its windows over (`State::inherit_homes`).
pub fn inherit_box(to: &Output, from: &Output) {
    spot(to).laid_out.set(spot(from).laid_out.get());
}

/// `output`'s box as places are set and saved: it may be shown elsewhere.
pub fn placed_rect(output: &Output) -> Rectangle<i32, Logical> {
    Rectangle::new(spot(output).place.get(), reprisescene::output_rect(output).size)
}

fn tiles(outputs: &[Output]) -> Vec<arrange::Tile> {
    tiles_at(outputs, outputs.iter().map(|o| spot(o).place.get().into()))
}

fn tiles_at(
    outputs: &[Output],
    places: impl IntoIterator<Item = (i32, i32)>,
) -> Vec<arrange::Tile> {
    (outputs.iter().zip(places).zip(1..))
        .map(|((o, pos), number)| {
            let size = placed_rect(o).size.into();
            arrange::Tile { number, name: o.name(), pos, size }
        })
        .collect()
}

/// By name, with panels at their chosen transforms: a turned panel takes its upright size, and a
/// whole layout that parts or overlaps closes up around the first turned one ([`arrange::resize`]).
pub fn chosen_places(outputs: &[Output]) -> Vec<(String, (i32, i32))> {
    let sideways = |t: Transform| t.transform_size(Size::<i32, Logical>::from((0, 1))).w == 1;
    let mut t = tiles(outputs);
    let before = t.clone();
    let mut first = None;
    for (i, (o, tile)) in outputs.iter().zip(&mut t).enumerate() {
        let (now, base) = (o.current_transform(), chosen_transform(o));
        if now != base {
            first.get_or_insert(i);
            if sideways(now) != sideways(base) {
                tile.size = (tile.size.1, tile.size.0);
            }
        }
    }
    if let Some(first) = first
        && arrange::whole(&before)
        && !arrange::whole(&t)
    {
        arrange::resize(&before, &mut t, first);
    }
    t.into_iter().map(|t| (t.name, t.pos)).collect()
}

/// None goes back to automatic placement.
pub fn set_placement(output: &Output, pos: Option<Point<i32, Logical>>) {
    spot(output).placement.set(pos);
}

/// Where each connector was placed when it left the layout, for the session.
#[derive(Default)]
pub struct Places {
    left: std::collections::HashMap<String, Point<i32, Logical>>,
    /// The connectors in the order they first joined.
    joined: Vec<String>,
}

impl Places {
    /// Sorts `outputs` as they first joined: one placed automatically that was unplugged comes
    /// back between the same neighbours.
    fn sort(&mut self, outputs: &mut [Output]) {
        for o in outputs.iter() {
            if !self.joined.contains(&o.name()) {
                self.joined.push(o.name());
            }
        }
        outputs.sort_by_key(|o| self.joined.iter().position(|n| *n == o.name()));
    }

    /// `name` left the layout placed at `at` (None: automatic).
    pub fn left(&mut self, name: &str, at: Option<Point<i32, Logical>>) {
        match at {
            Some(p) => self.left.insert(name.to_string(), p),
            None => self.left.remove(name),
        };
    }
}

/// An output's fixed position (None for automatic) and logical size.
pub type Slot = (Option<(i32, i32)>, (i32, i32));

/// Fixed outputs where they asked, the automatic ones left to right from the right edge of the
/// rightmost fixed one at its y ((0, 0) when none is fixed).
pub fn place(outputs: &[Slot]) -> Vec<(i32, i32)> {
    let mut right: Option<(i32, i32)> = None;
    for &(fixed, (w, _)) in outputs {
        if let Some((x, y)) = fixed
            && right.is_none_or(|(r, _)| x.saturating_add(w) > r)
        {
            right = Some((x.saturating_add(w), y));
        }
    }
    let (mut x, y) = right.unwrap_or((0, 0));
    outputs
        .iter()
        .map(|&(fixed, (w, _))| {
            fixed.unwrap_or_else(|| {
                let at = (x, y);
                x = x.saturating_add(w);
                at
            })
        })
        .collect()
}

/// Where the placements put `outputs`; `close` for ones from different arrangements
/// ([`arrange::close_up`]).
fn stand(outputs: &[Output], close: bool) -> Vec<(i32, i32)> {
    let slots: Vec<Slot> = (outputs.iter())
        .map(|o| (spot(o).placement.get().map(Into::into), placed_rect(o).size.into()))
        .collect();
    let places = place(&slots);
    if !close {
        return places;
    }
    let mut tiles = tiles_at(outputs, places);
    arrange::close_up(&mut tiles);
    tiles.into_iter().map(|t| t.pos).collect()
}

/// The asked positions shifted as a block, its top-left corner at `origin`.
pub fn place_block(origin: (i32, i32), asked: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let left = asked.iter().map(|p| p.0).min().unwrap_or(0);
    let top = asked.iter().map(|p| p.1).min().unwrap_or(0);
    (asked.iter())
        .map(|&(x, y)| {
            let at = |o: i32, v: i32, min: i32| o.saturating_add(v.saturating_sub(min));
            (at(origin.0, x, left), at(origin.1, y, top))
        })
        .collect()
}

fn move_output(output: &Output, (x, y): (i32, i32)) {
    if output.current_location() != Point::from((x, y)) {
        output.change_current_state(None, None, None, Some((x, y).into()));
    }
}

/// At the same share of the box's width and height, so a scale change leaves the pointer over what
/// it was over rather than in a corner.
pub fn kept_on(pos: (f64, f64), was: Rect, now: Rect) -> (f64, f64) {
    if was == now || was.width <= 0 || was.height <= 0 || now.width <= 0 || now.height <= 0 {
        return pos;
    }
    let along = |p: f64, a: i32, al: i32, b: i32, bl: i32| {
        f64::from(b) + (p - f64::from(a)) * f64::from(bl) / f64::from(al)
    };
    (
        along(pos.0, was.x, was.width, now.x, now.width),
        along(pos.1, was.y, was.height, now.y, now.height),
    )
}

/// `pos` itself inside a rect, else the closest point on an edge (right and bottom excluded).
pub fn closest_point(rects: &[Rect], pos: (f64, f64)) -> Option<(f64, f64)> {
    rects
        .iter()
        .filter(|r| r.width > 0 && r.height > 0)
        .map(|r| {
            let max_x = f64::from(r.x + r.width - 1);
            let max_y = f64::from(r.y + r.height - 1);
            let p = (pos.0.clamp(f64::from(r.x), max_x), pos.1.clamp(f64::from(r.y), max_y));
            let d = (p.0 - pos.0).powi(2) + (p.1 - pos.1).powi(2);
            (d, p)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
}

pub fn transform(t: crate::config::Transform) -> Transform {
    use crate::config::Transform as T;
    match t {
        T::Normal => Transform::Normal,
        T::Rotate90 => Transform::_90,
        T::Rotate180 => Transform::_180,
        T::Rotate270 => Transform::_270,
        T::Flipped => Transform::Flipped,
        T::Flipped90 => Transform::Flipped90,
        T::Flipped180 => Transform::Flipped180,
        T::Flipped270 => Transform::Flipped270,
    }
}

pub fn config_transform(t: Transform) -> crate::config::Transform {
    use crate::config::Transform as T;
    (T::ALL.into_iter()).find(|c| transform(*c) == t).unwrap_or_default()
}

/// What one head of an output-management configuration asks for (`outputmgmt`).
#[derive(Clone, Debug, PartialEq)]
pub struct HeadRequest {
    pub enabled: bool,
    /// None keeps the current one, or picks the configured one for an output coming back.
    pub mode: Option<usize>,
    /// None places it automatically.
    pub position: Option<(i32, i32)>,
    pub transform: Transform,
    pub scale: f64,
    /// None keeps the policy the output runs.
    pub adaptive_sync: Option<VrrPolicy>,
}

impl State {
    pub fn output_added(&mut self, output: &Output) {
        let replaced = crate::standby::monitor_added(self, output);
        crate::idle::output_added(self, output);
        self.cancel_switch_anim();
        self.close_overview();
        self.finish_window_anims();
        self.update_layout();
        if replaced.is_some() {
            crate::notifyview::output_removed(self);
        }
        crate::autorotate::outputs_changed(self);
    }

    pub fn output_removed(&mut self, output: &Output) {
        crate::standby::monitor_removed(self, output);
        self.forget_output(output);
        self.update_layout();
        crate::notifyview::output_removed(self);
    }

    /// `output` is gone from the scene; the caller lays out.
    pub fn forget_output(&mut self, output: &Output) {
        self.cancel_switch_anim();
        self.close_overview();
        self.finish_window_anims();
        self.magnifier.retain(self.scene.outputs());
        self.sync_focus_reports();
        self.sync_grey_text();
        self.glass.output_removed(output);
        crate::popupfade::output_gone(self, output);
        spot(output).laid_out.set(None);
        reprisescene::set_copied(output, None);
        let bar = self.bars.iter().find(|b| &b.output == output).map(|b| b.tree);
        if bar.is_some() && self.interaction.bar() == bar {
            self.abort_interaction();
        }
    }

    /// With its `[[outputs]]` settings. Ends in `output_added` or `output_removed`.
    pub fn set_in_layout(&mut self, output: &Output, on: bool) {
        let name = output.name();
        if !on {
            log::info!("output {name}: leaving the layout");
            self.leave_layout(output);
            return;
        }
        if self.scene.outputs().contains(output) {
            return;
        }
        if self.saved_layout_of(output).is_some_and(|m| !m.enabled) {
            log::info!("output {name}: off in the saved layout");
            crate::outputmgmt::publish(self);
            return;
        }
        // Asked now: it counts as back as soon as it is on.
        let held_out = crate::power::lid_took(self, &name);
        match self.enable_configured(output) {
            Enable::Driven => {}
            Enable::Queued => {
                log::info!("output {name}: joins the layout once its display is free");
                return;
            }
            Enable::Refused => {
                log::error!("output {name}: no output state accepted, leaving it out");
                return;
            }
        }
        log::info!("output {name}: in the layout");
        // What was asked while the lid was closed moved the panel's own place along.
        if !held_out {
            // Only a monitor that is on has a size.
            set_placement(output, self.back_place(output).map(Point::from));
        }
        self.output_added(output);
    }

    /// The saved layout's place, else the file's, else where the connector's last monitor stood.
    fn back_place(&self, output: &Output) -> Option<(i32, i32)> {
        let saved = self.saved_layout_of(output);
        if let Some(m) = saved.filter(|m| m.enabled) {
            return Some(m.position);
        }
        let set = |o: &Output| entry_of(&self.config.outputs, o).and_then(|o| o.position);
        let configured = set(output).filter(|_| saved.is_none());
        // Two that the file puts at one corner show the same on purpose.
        let taken = |at: (i32, i32)| {
            (self.scene.outputs().iter())
                .filter(|o| *o != output && !crate::backend::is_virtual(o))
                .filter(|o| configured.is_none() || set(o) != configured)
                .any(|o| spot(o).placement.get().unwrap_or(placed_rect(o).loc) == at.into())
        };
        let left = || self.output_places.left.get(&output.name()).map(|&at| at.into());
        if let Some((x, y)) = configured.or_else(left) {
            // Another stands at that corner in an arrangement without this one: this one goes left
            // of it as the gaps and overlaps close.
            return Some((if taken((x, y)) { x - 1 } else { x }, y));
        }
        saved.map(|m| m.position).filter(|at| !taken(*at))
    }

    /// The mode `output` comes on in when none is asked: the saved layout's, else the
    /// `[[outputs]]` one. `pick_mode` takes the preferred mode when this is None or not listed.
    fn saved_mode(&self, output: &Output) -> Option<OutputMode> {
        (self.saved_layout_of(output).and_then(|m| m.mode))
            .or_else(|| entry_of(&self.config.outputs, output)?.mode)
    }

    pub fn leave_layout(&mut self, output: &Output) {
        if self.scene.outputs().contains(output) {
            let at = spot(output).placement.get();
            let copy = |o: &Output| o != output && spot(o).placement.get() == at;
            // A copy has no place of its own to come back to.
            let own = at.filter(|_| !self.physical_outputs().iter().any(copy));
            self.output_places.left(&output.name(), own);
        }
        if crate::backend::disable(self, output) {
            self.output_removed(output);
        }
    }

    /// Drive the parked `output` as the saved layout or else the config has it, in the preferred
    /// mode when that one is refused. A queued enable has no fallback: `Step::Reenable` comes back.
    fn enable_configured(&mut self, output: &Output) -> Enable {
        let name = output.name();
        let Some(head) = crate::backend::heads(self).into_iter().find(|h| &h.output == output)
        else {
            return Enable::Refused;
        };
        let saved = self.saved_layout_of(output).cloned();
        let want = self.saved_mode(output);
        let Some(index) = pick_mode(&head.modes, want.as_ref()) else {
            return Enable::Refused;
        };
        if let Some(want) = want.filter(|w| !want_matches(&head.modes[index], w)) {
            log::warn!("{name}: no {}x{} mode, using the preferred one", want.width, want.height);
        }
        let entry = entry_of(&self.config.outputs, output).filter(|_| saved.is_none());
        let (set, t) = match &saved {
            Some(m) => (Some(m.scale), Some(m.transform)),
            None => (entry.and_then(OutputConfig::set_scale), entry.and_then(|o| o.transform)),
        };
        let own = saved.is_some() || entry.is_some_and(|o| o.monitor.is_some());
        let greeter = self.host == crate::compositor::Host::Greeter;
        let scale = |mode: &ModeInfo| {
            let scale = scale_in(output, mode, &head.modes, (set, want, own), greeter);
            Some(Scale::Fractional(f64::from(scale)))
        };
        output.change_current_state(
            None,
            Some(t.map_or_else(|| panel_turn(output), transform)),
            scale(&head.modes[index]),
            None,
        );
        let mut enabled = crate::backend::enable(self, output, index);
        if enabled == Enable::Refused {
            log::warn!(
                "output {name}: the configured output state was refused, trying the preferred mode"
            );
            let Some(preferred) = pick_mode(&head.modes, None) else {
                return Enable::Refused;
            };
            output.change_current_state(None, None, scale(&head.modes[preferred]), None);
            enabled = crate::backend::enable(self, output, preferred);
        }
        if enabled == Enable::Driven {
            self.vrr_policy.remove(&name);
            self.sync_vrr();
        }
        enabled
    }

    /// Returns whether it took; the caller lays out once at the end.
    pub fn apply_head(&mut self, output: &Output, req: &HeadRequest) -> bool {
        self.try_head(output, req) == Enable::Driven
    }

    /// [`State::apply_head`], telling a refused head from one whose enable waits for its display.
    pub(crate) fn try_head(&mut self, output: &Output, req: &HeadRequest) -> Enable {
        let name = output.name();
        let driven = self.scene.outputs().contains(output);
        if let Some(p) = req.adaptive_sync {
            self.vrr_policy.insert(name.clone(), p);
        }
        if !req.enabled {
            if driven {
                log::info!("output {name}: leaving the layout");
                self.leave_layout(output);
            }
            return Enable::Driven;
        }
        let scale = Scale::Fractional(f64::from(quarter_scale(req.scale as f32)));
        self.set_transform_scale(output, asked_transform(output, req.transform), scale);
        // Before `asked_on`, which has the layout say that the monitor is on.
        let at = req.position.or_else(|| self.back_place(output));
        set_placement(output, at.map(Point::from));
        self.saved_layouts.asked_on(&name);
        if driven {
            if let Some(i) = req.mode {
                if !crate::backend::set_mode(self, output, i) {
                    return Enable::Refused;
                }
                self.mode_set(&name);
            }
            let took = match req.adaptive_sync {
                Some(VrrPolicy::On) => crate::backend::set_vrr(self, output, true),
                Some(_) => {
                    self.sync_vrr();
                    true
                }
                None => true,
            };
            return if took { Enable::Driven } else { Enable::Refused };
        }
        let enabled = match req.mode {
            Some(i) => crate::backend::enable(self, output, i),
            None => {
                let heads = crate::backend::heads(self);
                let want = self.saved_mode(output);
                heads
                    .iter()
                    .find(|h| &h.output == output)
                    .and_then(|h| pick_mode(&h.modes, want.as_ref()))
                    .map_or(Enable::Refused, |i| crate::backend::enable(self, output, i))
            }
        };
        if enabled != Enable::Driven {
            return enabled;
        }
        self.mode_set(&name);
        log::info!("output {name}: back in the layout");
        self.output_added(output);
        self.sync_vrr();
        Enable::Driven
    }

    fn set_transform_scale(&mut self, output: &Output, t: Transform, scale: Scale) {
        if output.current_transform() != t
            || output.current_scale().fractional_scale() != scale.fractional_scale()
        {
            output.change_current_state(None, Some(t), Some(scale), None);
            crate::capture::constraints_changed(self, output);
        }
    }

    /// Turn the built-in panels in the layout to `t` and lay out. When outputs placed by hand
    /// touched before and the turn parts or overlaps them, they close up around the first panel
    /// ([`arrange::resize`]).
    pub fn turn_panels(&mut self, t: Transform) {
        let shown = self.physical_outputs();
        let turning: Vec<usize> = (0..shown.len())
            .filter(|&i| repriseconf::displays::is_built_in(&shown[i].name()))
            .filter(|&i| shown[i].current_transform() != t)
            .collect();
        let Some(&first) = turning.first() else {
            return;
        };
        let before = tiles(&shown);
        for &i in &turning {
            log::info!("output {}: turned to {t:?}", shown[i].name());
            let base = chosen_transform(&shown[i]);
            spot(&shown[i]).turned.set((base != t).then_some((base, t)));
            let scale = shown[i].current_scale();
            self.set_transform_scale(&shown[i], t, scale);
        }
        let mut after = tiles(&shown);
        let placed = shown.iter().any(|o| spot(o).placement.get().is_some());
        if placed && arrange::whole(&before) && !arrange::whole(&after) {
            arrange::resize(&before, &mut after, first);
            for (o, tile) in shown.iter().zip(&after) {
                set_placement(o, Some(Point::from(tile.pos)));
            }
        }
        self.update_layout();
    }

    /// Commits, on each driven output, the config keys that differ from `old`'s and from what it
    /// runs, so what output management set stays under an unchanged key. While the display is busy
    /// or the session is off its seat it all waits for `backend::on_quiet`, and a scale no output
    /// draws at yet waits while a job paints its art. A refused mode saves no layout and is tried
    /// again at each later `[[outputs]]` change until it runs, `[[outputs]]` drops it or output
    /// management sets the connector's mode. Returns whether any output's geometry changed.
    pub fn apply_output_config(&mut self, old: &crate::config::Config) -> bool {
        self.apply_outputs(old, true)
    }

    /// The scale `[[outputs]]` gives `head` in the mode it runs. One that it runs already stays:
    /// Settings writes what it applied, and names no monitor that has no EDID.
    fn configured_scale(&self, head: &crate::backend::HeadState) -> f32 {
        let entry = entry_of(&self.config.outputs, &head.output);
        let set = entry.and_then(OutputConfig::set_scale).map(quarter_scale);
        let runs = head.output.current_scale().fractional_scale() as f32;
        if set == Some(runs) {
            return runs;
        }
        let Size { w: width, h: height, .. } = reprisescene::mode(&head.output).size;
        let mode = ModeInfo { width, height, refresh_mhz: 0, preferred: false };
        let own = entry.is_some_and(|o| o.monitor.is_some());
        let asked = (set, entry.and_then(|o| o.mode), own);
        scale_in(&head.output, &mode, &head.modes, asked, false)
    }

    fn apply_outputs(&mut self, old: &crate::config::Config, warm: bool) -> bool {
        if !crate::backend::modes_settle(self) {
            crate::backend::defer_output_config(self, old);
            return false;
        }
        if warm {
            if self.scale_warm.is_none() {
                let scales: Vec<f32> = (crate::backend::heads(self).iter())
                    .filter(|h| h.enabled)
                    .filter(|h| {
                        crate::configwatch::output_change(old, &self.config, &h.output).scale
                    })
                    .map(|h| self.configured_scale(h))
                    .collect();
                self.start_scale_warm(scales);
            }
            if let Some(w) = self.scale_warm.as_mut() {
                w.old.get_or_insert_with(|| Box::new(old.clone()));
                return false;
            }
        }
        let mut geometry_changed = false;
        let mut refused = Vec::new();
        let heads = crate::backend::heads(self);
        // The places count from one origin: with one edited, each output that has one goes there.
        let rearranged = heads
            .iter()
            .any(|h| crate::configwatch::output_change(old, &self.config, &h.output).position);
        let open = self.begin_asking();
        for head in heads {
            if !head.enabled {
                continue;
            }
            let output = head.output.clone();
            let name = output.name();
            let mut change = crate::configwatch::output_change(old, &self.config, &output);
            let entry = entry_of(&self.config.outputs, &output).cloned().unwrap_or_default();
            change.position |= rearranged && entry.position.is_some();
            let retry = self.mode_refused(&name);
            if !change.any() && !retry {
                continue;
            }
            if (change.mode || retry)
                && let Some(want) = entry.mode
                && let Some(i) = pick_mode(&head.modes, Some(&want))
                && head.current != Some(i)
            {
                if crate::backend::set_mode(self, &output, i) {
                    geometry_changed = true;
                } else {
                    log::warn!("output {name}: the configured mode was refused");
                    refused.push(name.clone());
                }
            }
            if change.transform {
                let asked = entry.transform.map_or_else(|| panel_turn(&output), transform);
                let t = asked_transform(&output, asked);
                if t != output.current_transform() {
                    output.change_current_state(None, Some(t), None, None);
                    crate::capture::constraints_changed(self, &output);
                    geometry_changed = true;
                }
            }
            if change.scale {
                let want = f64::from(self.configured_scale(&head));
                if want != output.current_scale().fractional_scale() {
                    output.change_current_state(None, None, Some(Scale::Fractional(want)), None);
                    geometry_changed = true;
                }
            }
            if change.adaptive_sync {
                self.vrr_policy.remove(&name);
                self.sync_vrr();
            }
            if change.position {
                self.saved_layouts.loose = false;
                set_placement(&output, entry.position.map(Point::from));
                geometry_changed = true;
            }
        }
        self.end_asking(&open);
        let primary = |c: &crate::config::Config| {
            primary_output(&c.outputs, self.connected_monitors()).map(str::to_string)
        };
        let moved_primary = primary(old) != primary(&self.config);
        if !refused.is_empty() {
            self.outputs_refused(refused, moved_primary);
        } else {
            self.outputs_reloaded(moved_primary);
        }
        geometry_changed
    }

    /// Paints, on a job, the art of the scales no output runs at and loads the desktop's theme
    /// icons at them. Meanwhile `scale_warm` holds the output changes.
    pub fn start_scale_warm(&mut self, scales: Vec<f32>) {
        let reprisekit::look::Look::Styled(style) = &self.config.theme.look else {
            return;
        };
        let style = style.clone();
        let used: Vec<i32> =
            (self.scene.outputs().iter()).map(|o| self.draw_scale_at(Some(o))).collect();
        let scales = new_draw_scales(&used, scales);
        // The warm paints the orb with start-here in it, not a stand-in: a start icon the cache
        // lacks is loaded on the job, whose orb is warmed there.
        let start = crate::taskbarview::START_ICON;
        let side = reprisekit::frame::button_side(&self.config.theme.metrics);
        let mut warm = Vec::new();
        let mut orbs = Vec::new();
        for &n in &scales {
            match crate::taskbarview::start_icon_px(&self.config, n) {
                Some(px) => match self.icons.held(start, px) {
                    Some(icon) => warm.extend(style.warm(n, icon)),
                    None => orbs.push((n, px)),
                },
                None => warm.extend(style.warm(n, None)),
            }
            warm.extend(style.warm_button_side(n, side));
        }
        if warm.is_empty() && orbs.is_empty() {
            return;
        }
        let mut desk: Vec<(String, i32)> =
            (scales.iter()).flat_map(|&n| self.desktop_theme_icons(n)).collect();
        desk.extend(orbs.iter().map(|&(_, px)| (start.to_owned(), px)));
        let (theme, icon_scale) = (self.icons.theme(), self.icons.scale());
        log::debug!("output scales {scales:?}: painting their art before the change");
        self.scale_warm = Some(ScaleWarm { old: None, heads: Vec::new(), scales });
        let spawned = self.try_job(move || {
            let desk: Vec<_> = (desk.into_iter())
                .map(|(name, px)| {
                    let icon = reprisekit::icontheme::load_icon(&theme, &name, px, icon_scale);
                    (name, px, icon)
                })
                .collect();
            let orbs = orbs.into_iter().filter_map(|(n, px)| {
                let icon = (desk.iter())
                    .find(|(name, at, _)| name == start && *at == px)
                    .and_then(|(_, _, icon)| icon.clone().map(std::sync::Arc::new));
                style.warm(n, icon)
            });
            for w in warm.into_iter().chain(orbs) {
                w.paint();
            }
            Box::new(move |state: &mut State| {
                state.icons.put_icons(&theme, desk);
                finish_scale_warm(state);
            })
        });
        if !spawned {
            self.scale_warm = None;
        }
    }

    pub fn update_layout(&mut self) {
        let pos = self.pointer_location();
        let pointed = (self.scene.outputs().iter()).find_map(|o| {
            let r = spot(o).laid_out.get()?;
            let (x, y) = (pos.x.floor() as i32, pos.y.floor() as i32);
            r.contains(x, y).then(|| (o.clone(), r))
        });
        // A locked or confined pointer stays where it is over its window, which keeps its place.
        let pointed = pointed.filter(|_| self.pointers.constrained.is_none());
        let moved = self.place_outputs();
        self.note_primary();
        self.drop_unused_scales();
        self.warm_popup_parts();
        self.settle_moves();
        // Before the placing pass in `outputs_changed`: a gone output's snap layouts go first.
        self.snap_outputs_changed();
        crate::layer::outputs_changed(self);
        self.move_dialogs_off_scene();
        self.keep_dialogs_inside();
        self.show_consent_forms();
        crate::tray::forget_output(self);
        crate::tray::sync_icon_sizes(self);
        crate::popups::Popup::close_misplaced(self, &moved);
        crate::displays::outputs_changed(self);
        crate::netspeed::sync(self);
        crate::screenrecord::outputs_changed(self);
        crate::tooltip::output_gone(self);
        crate::miniview::output_gone(self);
        self.relayout_desktop();
        self.sync_x11_scale();
        // An output's scale can change under a window (wlr-randr --scale).
        // X11 menus and tooltips keep the client's own placement.
        let mapped: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|w| w.mapped && !w.override_redirect)
            .map(|w| w.id)
            .collect();
        for w in mapped {
            self.refit_scale(w);
        }
        self.sync_bars();
        crate::notifyview::reposition(self);
        crate::notifycenter::retarget(self);
        self.retarget_picker::<ClipHistory>();
        self.retarget_picker::<EmojiPicker>();
        self.refit_menus();
        for depth in 0..self.menus.len() {
            self.redraw_menu(depth);
        }
        self.redraw_start_panel();
        self.retry_wallpaper();
        self.overview_outputs_changed();
        crate::greeterview::refit(self);
        crate::outputmgmt::publish(self);
        let kept = pointed.and_then(|(o, was)| {
            let now = self.layout_box(Some(&o));
            self.scene.outputs().contains(&o).then(|| kept_on((pos.x, pos.y), was, now))
        });
        let want = kept.unwrap_or((pos.x, pos.y));
        let rects: Vec<Rect> =
            self.scene.outputs().iter().map(|o| self.layout_box(Some(o))).collect();
        let now = self.pointer_location();
        if let Some(p) = closest_point(&rects, want)
            && p != (now.x, now.y)
        {
            crate::shakeview::layout_moved_pointer(self);
            self.repoint(p.into(), InputTime::now());
            // No one rests the pointer where its screen's going put it.
            if kept.is_none() {
                crate::peek::leave(self);
            }
        }
        self.redraw_switcher();
        if self.flip_misplaced() {
            self.switcher_cancel();
        }
        self.input_layout_changed();
        self.redraw_all();
        let order = self.toolkit_rgba_order();
        if self.toolkits.told_order.is_some_and(|told| told != order) {
            let look = crate::tray::settings::Appearance::live(self);
            crate::tray::send_look(self, look);
        }
        // Last: the lid may take a panel in or out, which runs this again.
        crate::idle::outputs_changed(self);
    }

    /// Where each output stands once the lid is open. Empty while the closed lid holds no panel out.
    pub(crate) fn places_with_lid_open(&mut self) -> Vec<(Output, (i32, i32))> {
        let mut outputs = crate::power::held_out(self);
        if outputs.is_empty() {
            return Vec::new();
        }
        outputs.extend(self.physical_outputs());
        self.output_places.sort(&mut outputs);
        let places = stand(&outputs, self.saved_layouts.loose);
        outputs.into_iter().zip(places).collect()
    }

    fn physical_outputs(&self) -> Vec<Output> {
        (self.scene.outputs().iter()).filter(|o| !crate::backend::is_virtual(o)).cloned().collect()
    }

    /// Places asked while the lid is closed count from the ones shown then, with the panel's gap
    /// closed: call this before they are set and [`State::end_asking`] with the result after.
    pub(crate) fn begin_asking(&mut self) -> Vec<(Output, Rectangle<i32, Logical>)> {
        let open = self.places_with_lid_open();
        if !open.is_empty() {
            for o in self.physical_outputs() {
                set_placement(&o, Some(spot(&o).place.get()));
            }
        }
        let sized = |(o, at): (Output, (i32, i32))| {
            let size = placed_rect(&o).size;
            (o, Rectangle::new(at.into(), size))
        };
        open.into_iter().map(sized).collect()
    }

    /// The panel keeps its place beside the others, or goes right of them when it would part them
    /// from where they were asked.
    pub(crate) fn end_asking(&mut self, open: &[(Output, Rectangle<i32, Logical>)]) {
        if open.is_empty() {
            return;
        }
        let panels = crate::power::held_out(self);
        let shown = self.physical_outputs();
        let asked: Vec<_> = shown.iter().map(|o| spot(o).placement.get()).collect();
        // A tool that sets one's scale asks for the others where they were.
        let closed = stand(&shown, true);
        let (mut along, mut first) = (None, None);
        let mut moved = Vec::new();
        for (o, r) in open.iter().filter(|(o, _)| shown.contains(o)) {
            let was = spot(o).place.get();
            let by = spot(o).placement.get().unwrap_or(was) - was;
            if r.loc != was {
                along.get_or_insert(by);
            }
            first.get_or_insert(by);
            set_placement(o, Some(r.loc + by));
            moved.push((*r, Rectangle::new(r.loc + by, placed_rect(o).size)));
        }
        // The ones past the gap were shown nearer: the panel goes with them.
        let by = along.or(first).unwrap_or_default();
        let right = |r: Rectangle<i32, Logical>| r.loc.x + r.size.w;
        let bounds = moved.iter().copied().reduce(|a, b| (a.0.merge(b.0), a.1.merge(b.1)));
        for (o, r) in open.iter().filter(|(o, _)| panels.contains(o)) {
            let mut at = r.loc + by;
            let taken = moved.iter().any(|(_, m)| m.overlaps(Rectangle::new(at, r.size)));
            // At an end of them all it goes with that edge, not in between.
            if let Some((was, now)) = bounds.filter(|_| taken) {
                if right(*r) <= was.loc.x {
                    at.x = r.loc.x + now.loc.x - was.loc.x;
                } else if r.loc.x >= right(was) {
                    at.x = r.loc.x + right(now) - right(was);
                }
            }
            set_placement(o, Some(at));
        }
        let all = [shown.as_slice(), &panels].concat();
        let together = stand(&all, true);
        for (o, at) in all.iter().zip(&together) {
            set_placement(o, Some((*at).into()));
        }
        // Beside a panel at the left end they stand further right than they were shown and asked.
        let alone = stand(&shown, true).into_iter().zip(closed);
        let mut by = alone.map(|(at, asked)| Point::from(asked) - Point::from(at));
        let shift = by.next().unwrap_or_default();
        let as_asked = by.all(|by| by == shift);
        if as_asked && !arrange::overlapping(&tiles_at(&all, together.iter().copied())) {
            for (o, at) in all.iter().zip(together) {
                set_placement(o, Some(Point::from(at) + shift));
            }
            return;
        }
        for (o, at) in shown.iter().zip(asked) {
            set_placement(o, at);
        }
        for o in &panels {
            set_placement(o, None);
        }
    }

    /// The remote screens from 0,0 on, then the physical outputs beside them, wherever their places
    /// begin. Returns those that had another box before.
    fn place_outputs(&mut self) -> Vec<Output> {
        let outputs = self.scene.outputs().to_vec();
        let before: Vec<(Output, Rect)> =
            outputs.iter().filter_map(|o| Some((o.clone(), spot(o).laid_out.get()?))).collect();
        let (remote, mut physical): (Vec<Output>, Vec<Output>) =
            outputs.iter().cloned().partition(crate::virtualout::is_remote);
        self.output_places.sort(&mut physical);
        let covered = !crate::power::held_out(self).is_empty();
        let places = stand(&physical, self.saved_layouts.loose || covered);
        for (o, at) in physical.iter().zip(&places) {
            spot(o).place.set((*at).into());
        }
        let asked: Vec<(i32, i32)> = (remote.iter())
            .map(|o| spot(o).placement.get().map_or((0, 0), |p| (p.x, p.y)))
            .collect();
        // X11 programs get no pointer below 0. Wine counts from the primary and never anew
        // (`xwayland::wine`), so lock mode leaves the primary where it was.
        let mut right = 0;
        for (side, places) in [(&remote, &asked), (&physical, &places)] {
            for (o, at) in side.iter().zip(place_block((right, 0), places)) {
                move_output(o, at);
                right = right.max(at.0.saturating_add(reprisescene::output_rect(o).size.w));
            }
        }
        self.sync_copies();
        let after: Vec<(Output, Rect)> =
            outputs.iter().map(|o| (o.clone(), self.layout_box(Some(o)))).collect();
        for (o, r) in &after {
            spot(o).laid_out.set(Some(*r));
        }
        crate::console::pointer::carry(self, &before, &after);
        self.carry_windows(&before, &after);
        let moved: Vec<(Output, (i32, i32))> = (before.into_iter())
            .filter_map(|(o, was)| {
                let (_, now) = after.iter().find(|(a, now)| *a == o && *now != was)?;
                Some((o, (now.x - was.x, now.y - was.y)))
            })
            .collect();
        self.carry_menus(&moved);
        self.carry_dialogs(&moved);
        moved.into_iter().map(|(o, _)| o).collect()
    }

    /// On Remote outputs windows keep their relative place (`homes::refit_remote`,
    /// `homes::send_all`); elsewhere the placing pass moves them with their output.
    fn carry_windows(&mut self, before: &[(Output, Rect)], after: &[(Output, Rect)]) {
        let remote: Vec<(Output, Rect)> =
            (before.iter()).filter(|(o, _)| crate::virtualout::is_remote(o)).cloned().collect();
        crate::console::homes::refit_remote(self, &remote, after);
        if remote.is_empty() {
            crate::console::homes::send_all(self, before);
        }
    }

    /// Whether the centre of `r` lies on an output; in lock mode, on a Remote output.
    pub fn centre_on_an_output(&self, r: Rect) -> bool {
        self.on_an_output(r.x + r.width / 2, r.y + r.height / 2)
    }

    pub fn on_an_output(&self, x: i32, y: i32) -> bool {
        let remote = crate::console::remote_side(self);
        (self.scene.outputs().iter())
            .filter(|o| !remote || crate::virtualout::is_remote(o))
            .any(|o| self.layout_box(Some(o)).contains(x, y))
    }

    /// The boxes of the desktop's outputs (`console::on_desk`).
    pub fn desk_boxes(&self) -> Vec<Rect> {
        (self.scene.outputs().iter())
            .filter(|o| crate::console::on_desk(self, o))
            .map(|o| self.layout_box(Some(o)))
            .collect()
    }

    /// In layout coordinates; the whole layout for None.
    pub fn layout_box(&self, output: Option<&Output>) -> Rect {
        let b = match output {
            Some(o) => reprisescene::output_rect(o),
            None => (self.scene.outputs().iter())
                .map(reprisescene::output_rect)
                .reduce(|a, b| a.merge(b))
                .unwrap_or_default(),
        };
        Rect::new(b.loc.x, b.loc.y, b.size.w, b.size.h)
    }

    /// The seat pointer's position held on the desktop's outputs (`console::on_desk`): itself on
    /// one, else the nearest point of any (0,0 with none); a non-finite one keeps the pointer's.
    pub fn clamp_to_layout(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        if !(pos.x.is_finite() && pos.y.is_finite()) {
            return self.pointer_location();
        }
        self.clamp_to_outputs(pos, |o| crate::console::on_desk(self, o))
    }

    /// [`State::clamp_to_layout`] on the console's outputs.
    pub fn clamp_to_console(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        self.clamp_to_outputs(pos, |o| crate::console::side_of(o) == Side::Console)
    }

    fn clamp_to_outputs(
        &self,
        pos: Point<f64, Logical>,
        take: impl Fn(&Output) -> bool,
    ) -> Point<f64, Logical> {
        let rects: Vec<Rect> = (self.scene.outputs().iter())
            .filter(|o| take(o))
            .map(|o| self.layout_box(Some(o)))
            .collect();
        closest_point(&rects, (pos.x, pos.y)).map_or_else(
            || crate::input::clamp_to(pos, Rectangle::from_size((1, 1).into())),
            Point::from,
        )
    }

    pub(crate) fn pointer_output(&self) -> Option<Output> {
        let p = self.pointer_location();
        self.output_at(p.x, p.y)
    }

    /// One that copies none before its copies.
    pub fn output_under(&self, lx: f64, ly: f64) -> Option<Output> {
        let outputs = self.scene.outputs();
        let under = |o: &&Output| reprisescene::output_rect(o).to_f64().contains((lx, ly));
        (outputs.iter())
            .filter(|o| reprisescene::copied(o).is_none())
            .find(under)
            .or_else(|| outputs.iter().find(under))
            .cloned()
    }

    /// [`State::output_under`], falling back to the first output.
    pub fn output_at(&self, lx: f64, ly: f64) -> Option<Output> {
        self.output_under(lx, ly).or_else(|| self.scene.outputs().first().cloned())
    }

    /// `layer::arrange`'s last record, else the output's box less its taskbar and its panels' zones
    /// (all of it on the login screen). Empty is real: a full-height zone is honoured.
    pub fn usable_area(&self, output: Option<&Output>) -> Rect {
        self.usable_area_at(output, self.layout_box(output))
    }

    /// [`State::usable_area`] for `output` laid out at `b`, its box before or after a relayout. A
    /// copy leaves what the output it copies leaves.
    pub fn usable_area_at(&self, output: Option<&Output>, b: Rect) -> Rect {
        if b.width <= 0 || self.host == crate::compositor::Host::Greeter {
            return b;
        }
        let output = output.map(|o| self.copy_source(o).unwrap_or(o));
        output.and_then(|o| self.layers_shell.usable(o, b)).unwrap_or_else(|| {
            let tb = &self.config.taskbar;
            let t = self.bar_thickness(tb.position, (tb.side_width, tb.rows), b);
            let p = crate::barplace::place_hiding(b, tb.position, t, tb.auto_hide.then_some(0.0));
            let barless = output.is_some_and(|o| !self.has_bar(o));
            let u = if barless { b } else { crate::barplace::usable(b, &p) };
            output.map_or(u, |o| crate::layer::reserved(self, o, b, u))
        })
    }

    fn drop_unused_scales(&self) {
        let used: Vec<i32> =
            self.scene.outputs().iter().map(|o| self.draw_scale_at(Some(o))).collect();
        let warming = self.scale_warm.as_ref().map_or(&[][..], |w| &w.scales[..]);
        if let reprisekit::look::Look::Styled(s) = &self.config.theme.look {
            s.keep_scales(|n| used.contains(&n) || warming.contains(&n));
        }
    }

    /// Paints, on a job, the popups' art and a grown caption's buttons at each draw scale the
    /// outputs run at, so the first Alt+Tab, preview, Start menu or frame of a session, look, text
    /// size or scale finds them painted.
    fn warm_popup_parts(&mut self) {
        if self.config.theme.look.style().is_none() {
            return;
        }
        let mut scales: Vec<i32> =
            (self.scene.outputs().iter()).map(|o| self.draw_scale_at(Some(o))).collect();
        scales.sort_unstable();
        scales.dedup();
        self.warm_user_pictures(&scales);
        let reprisekit::look::Look::Styled(style) = &self.config.theme.look else {
            return;
        };
        let side = reprisekit::frame::button_side(&self.config.theme.metrics);
        let warm: Vec<_> = (scales.iter())
            .flat_map(|&n| [style.warm_parts(n, &POPUP_PARTS), style.warm_button_side(n, side)])
            .flatten()
            .collect();
        if warm.is_empty() {
            return;
        }
        self.spawn_job(move || {
            for w in &warm {
                w.paint();
            }
            Box::new(|_| ())
        });
    }

    /// What chrome on `output` draws for: its draw scale and the subpixel order of its text,
    /// grey while the output is magnified or streamed.
    pub fn target_at(&self, output: Option<&Output>) -> Target {
        output.map_or(Target::plain(1), |o| {
            let t = Target::screen(
                self.config.subpixel,
                panel_order(o),
                turn(o.current_transform()),
                o.current_scale().fractional_scale(),
                crate::backend::is_virtual(o),
            );
            if self.grey_text.contains(o) { Target::plain(t.scale()) } else { t }
        })
    }

    /// [`State::target_at`] while its scale is still `kept`'s, so text follows a turn, a zoom or a
    /// stream; else `kept`.
    pub fn target_keeping(&self, output: Option<&Output>, kept: Target) -> Target {
        let now = self.target_at(output);
        if now.scale() == kept.scale() { now } else { kept }
    }

    /// Text on an output the magnifier zooms or the remote desktop server streams draws grey, as
    /// its fringes enlarge or halo there. Called as either starts or stops.
    pub fn sync_grey_text(&mut self) {
        let grey: Vec<Output> = (self.scene.outputs().iter())
            .filter(|o| self.magnifier.zooms(o) || self.captures.streams_remotely(o))
            .cloned()
            .collect();
        if grey == self.grey_text {
            return;
        }
        let targets = |s: &Self| -> Vec<Target> {
            (s.scene.outputs().iter()).map(|o| s.target_at(Some(o))).collect()
        };
        let before = targets(self);
        self.grey_text = grey;
        if targets(self) == before {
            return;
        }
        self.update_layout();
        crate::configwatch::redraw_for_scale(self);
        crate::configwatch::redraw_panels(self);
        crate::trayflyout::redraw(self);
        crate::tooltip::refont(self);
    }

    /// For sizes and art.
    pub fn draw_scale_at(&self, output: Option<&Output>) -> i32 {
        self.target_at(output).scale()
    }

    /// The subpixel order toolkits are told: the primary output's across its turn, "rgb" while
    /// `[fonts] subpixel` is off or the order is not known.
    pub fn toolkit_rgba_order(&self) -> &'static str {
        if self.config.subpixel == SubpixelSetting::Off {
            return "rgb";
        }
        let Some(o) = self.console_primary() else {
            return "rgb";
        };
        let drm = published(self.config.subpixel, panel_order(&o), false);
        match drm.turned(turn(o.current_transform())) {
            Order::Bgr => "bgr",
            Order::Vrgb => "vrgb",
            Order::Vbgr => "vbgr",
            Order::Rgb | Order::None | Order::Unknown => "rgb",
        }
    }
}

/// The parts of the popups a key, click or hover opens, painted ahead by `warm_popup_parts`.
const POPUP_PARTS: [Part; 13] = [
    Part::SwitcherFrame,
    Part::SwitcherIconFrame,
    Part::SwitcherSelect,
    Part::SwitcherHot,
    Part::SwitcherShadow,
    Part::PreviewFrame,
    Part::InkPanel,
    Part::OnyxPreviewFrame,
    Part::PreviewThumb,
    Part::PreviewClose,
    Part::SnapFrame,
    Part::FlyoutShadow,
    Part::StartPanel,
];

/// Output changes waiting for a job painting the art of new draw scales.
pub struct ScaleWarm {
    /// The config before the first reload whose changes wait.
    old: Option<Box<crate::config::Config>>,
    /// Output management applies, in arrival order.
    heads: Vec<crate::outputmgmt::Pending>,
    /// Kept by `drop_unused_scales` while the job paints them.
    scales: Vec<i32>,
}

impl ScaleWarm {
    pub fn wait(&mut self, p: crate::outputmgmt::Pending) {
        self.heads.push(p);
    }
}

/// Applies what waited.
fn finish_scale_warm(state: &mut State) {
    let Some(w) = state.scale_warm.take() else {
        return;
    };
    // The reload rethemed at the old scale: lay out at the new one, which draws the bars,
    // frames and desktop, then what the layout leaves at the old scale.
    if let Some(old) = w.old
        && state.apply_outputs(&old, false)
    {
        state.update_layout();
        crate::configwatch::redraw_for_scale(state);
    }
    for p in w.heads {
        crate::outputmgmt::answer(state, p);
    }
}

fn new_draw_scales(used: &[i32], scales: impl IntoIterator<Item = f32>) -> Vec<i32> {
    let mut out = Vec::new();
    for s in scales {
        let n = draw_scale(quarter_scale(s).into());
        if !used.contains(&n) && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

pub(crate) use repriseconf::config::quarter_scale;

/// Refresh is in mHz.
pub type ModeInfo = crate::config::OfferedMode;

/// The scale `output` starts `mode` at while nothing sets one.
fn start_scale(output: &Output, mode: (i32, i32)) -> f32 {
    let mm = output.physical_properties().size;
    repriseconf::displays::default_scale(mode, (mm.w, mm.h))
}

/// Of a layout or entry with (scale, mode, whether for this monitor alone): a scale counts with its
/// mode, else only where it leaves a desktop, as the display may refuse the mode.
fn scale_in(
    output: &Output,
    mode: &ModeInfo,
    modes: &[ModeInfo],
    (set, want, own): (Option<f32>, Option<OutputMode>, bool),
    greeter: bool,
) -> f32 {
    let start = || start_scale(output, (mode.width, mode.height));
    let scale = quarter_scale(set.unwrap_or_else(start));
    let other = want.is_some_and(|w| !want_matches(mode, &w));
    if !greeter && !other && (own || want.is_some()) {
        return scale;
    }
    let offered = want.is_none_or(|w| w.pick(modes).is_some());
    crate::greeter::login_scale(mode, other && (greeter || !own && !offered), scale)
}

pub fn want_matches(mode: &ModeInfo, want: &OutputMode) -> bool {
    mode.width == want.width && mode.height == want.height
}

/// The `[[outputs]]` mode when the connector has it (`OutputMode::pick`), else the preferred mode,
/// else the first.
pub fn pick_mode(modes: &[ModeInfo], want: Option<&OutputMode>) -> Option<usize> {
    if let Some(i) = want.and_then(|w| w.pick(modes)) {
        return Some(i);
    }
    modes.iter().position(|m| m.preferred).or((!modes.is_empty()).then_some(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::Subpixel as Setting;

    #[test]
    fn a_screen_that_was_magnified_as_it_left_draws_per_subpixel_when_it_is_back() {
        let (mut h, _one) = crate::harness::Harness::subpixel_rgb();
        let two = h.head("TEST-2", 1024, 768);
        set_panel_order(&two, Order::Rgb);
        h.pointer_to(1500.0, 400.0);
        h.state.zoom(crate::magnifier::ZoomStep::In);
        assert_eq!(h.state.target_at(Some(&two)).lcd(), None, "grey while it is zoomed");
        for on in [false, true] {
            h.state.set_in_layout(&two, on);
            h.dispatch();
        }
        assert!(h.state.target_at(Some(&two)).lcd().is_some());
    }

    #[test]
    fn toolkits_are_told_the_primary_outputs_order_across_its_turn() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        set_panel_order(&o, Order::Bgr);
        assert_eq!(h.state.toolkit_rgba_order(), "rgb", "off tells rgb");
        h.state.config.subpixel = Setting::Auto;
        assert_eq!(h.state.toolkit_rgba_order(), "bgr");
        o.change_current_state(None, Some(Transform::_90), None, None);
        assert_eq!(h.state.toolkit_rgba_order(), "vbgr", "turned 90");
        h.state.config.subpixel = Setting::Rgb;
        assert_eq!(h.state.toolkit_rgba_order(), "vrgb", "the setting's order, turned");

        let (_events, heard) = crate::tray::headless(&mut h.state);
        let told = |h: &mut crate::harness::Harness| {
            h.state.update_layout();
            std::iter::from_fn(|| heard.try_recv().ok())
                .filter_map(|c| match c {
                    crate::tray::TrayCommand::Appearance(a) => Some(a.rgba_order),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        h.state.toolkits.told_order = Some("vrgb");
        assert!(told(&mut h).is_empty(), "nothing moved");
        o.change_current_state(None, Some(Transform::Normal), None, None);
        assert_eq!(told(&mut h), ["rgb"]);
        assert!(told(&mut h).is_empty());
    }

    #[test]
    fn a_reload_republishes_a_monitors_order_only_when_the_setting_moves_it() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        set_panel_order(&o, Order::Unknown);
        let mut reload = |setting| {
            let mut cfg = h.state.config.clone();
            cfg.subpixel = setting;
            crate::configwatch::reload(&mut h.state, cfg);
            o.physical_properties().subpixel
        };
        assert_eq!(reload(Setting::Rgb), Subpixel::HorizontalRgb);
        assert_eq!(reload(Setting::Bgr), Subpixel::HorizontalBgr);
        assert_eq!(reload(Setting::Auto), Subpixel::Unknown, "the panel's own");
        assert_eq!(republished(Setting::Auto, &o), None, "already published");
        let unrecorded = h.output("TEST-2", 800, 600);
        assert_eq!(
            republished(Setting::Rgb, &unrecorded),
            None,
            "an output without a connector order keeps what it carries"
        );
    }

    #[test]
    fn each_transform_reads_the_panel_order_the_way_the_scene_lays_the_canvas() {
        // The GLES renderer projects through `transform.invert().matrix()` with y flipped.
        use reprisekit::raster::Lcd;
        let all = [
            Transform::Normal,
            Transform::_90,
            Transform::_180,
            Transform::_270,
            Transform::Flipped,
            Transform::Flipped90,
            Transform::Flipped180,
            Transform::Flipped270,
        ];
        for t in all {
            let x = t.invert().matrix().x_axis;
            let step = (x.x.round() as i32, -x.y.round() as i32);
            let (rgb, vrgb) = match step {
                (1, 0) => (Some(Lcd::Rgb), None),
                (-1, 0) => (Some(Lcd::Bgr), None),
                (0, 1) => (None, Some(Lcd::Rgb)),
                (0, -1) => (None, Some(Lcd::Bgr)),
                other => panic!("{t:?} steps {other:?}"),
            };
            let lcd = |o| Target::screen(Setting::Auto, o, turn(t), 1.0, false).lcd();
            assert_eq!(lcd(Order::Rgb), rgb, "an RGB panel at {t:?}");
            assert_eq!(lcd(Order::Vrgb), vrgb, "a VRGB panel at {t:?}");
        }
    }

    #[test]
    fn the_taskbar_keys_on_an_unplugged_bar_go_back_to_the_window() {
        let mut h = crate::harness::Harness::new();
        h.output("DP-1", 1920, 1080);
        let two = h.output("DP-2", 1280, 1024);
        let (_c, t) = h.client("test.app", 300, 200);
        assert_eq!(h.state.focused, Some(t.id));
        let bar = (h.state.bars.iter()).find(|b| b.output == two).unwrap().tree;
        h.state.focus_bar_item(bar, reprisekit::taskbar::TaskbarHit::Start);
        assert!(h.state.bar_shared.keys.is_some(), "DP-2's bar has the keys");
        assert_eq!(h.state.focused, None);
        h.unplug(&two);
        assert_eq!(h.state.bar_shared.keys, None);
        assert_eq!(h.state.focused, Some(t.id));
    }

    #[test]
    fn a_scale_change_warms_each_draw_scale_no_output_runs_at_once() {
        assert_eq!(new_draw_scales(&[1], [1.25, 1.5, 1.0, 2.2, 1.1]), vec![2, 3]);
        assert_eq!(new_draw_scales(&[1, 2], [2.0, 1.75]), Vec::<i32>::new());
    }

    fn mode(width: i32, height: i32, hz: i32, preferred: bool) -> ModeInfo {
        ModeInfo { width, height, refresh_mhz: hz * 1000, preferred }
    }

    fn want(width: i32, height: i32, hz: Option<i32>) -> OutputMode {
        OutputMode { width, height, refresh_mhz: hz.map(|hz| hz * 1000) }
    }

    #[test]
    fn a_missing_mode_falls_back_to_the_preferred_then_the_first() {
        let modes = [mode(800, 600, 60, false), mode(1024, 768, 60, true)];
        assert_eq!(pick_mode(&modes, Some(&want(1920, 1080, None))), Some(1));
        assert_eq!(pick_mode(&modes, None), Some(1));
        assert_eq!(pick_mode(&modes[..1], None), Some(0));
        assert_eq!(pick_mode(&[], None), None);
        let modes =
            [mode(1024, 768, 60, true), mode(1920, 1080, 30, false), mode(1920, 1080, 60, false)];
        for (refresh, picked) in [(Some(60), 2), (Some(29), 1), (None, 2)] {
            let asked = want(1920, 1080, refresh);
            assert_eq!(pick_mode(&modes, Some(&asked)), Some(picked), "{refresh:?} Hz");
        }
    }

    #[test]
    fn scale_rounds_to_a_quarter_within_one_to_four() {
        assert_eq!(quarter_scale(1.0), 1.0);
        assert_eq!(quarter_scale(1.3), 1.25);
        assert_eq!(quarter_scale(1.5), 1.5);
        assert_eq!(quarter_scale(1.875), 2.0);
        assert_eq!(quarter_scale(0.5), 1.0);
        assert_eq!(quarter_scale(9.0), 4.0);
        assert_eq!(quarter_scale(f32::NAN), 1.0);
    }

    #[test]
    fn outputs_line_up_left_to_right_in_the_order_they_came() {
        assert_eq!(
            place(&[(None, (1920, 1080)), (None, (1280, 1024)), (None, (800, 600))]),
            vec![(0, 0), (1920, 0), (3200, 0)]
        );
        assert_eq!(place(&[]), Vec::<(i32, i32)>::new());
    }

    #[test]
    fn placed_outputs_stay_and_the_rest_follow_the_rightmost() {
        assert_eq!(
            place(&[(None, (1920, 1080)), (Some((-1280, -200)), (1280, 1024))]),
            vec![(0, -200), (-1280, -200)],
            "an automatic output follows the placed one's right edge, at its y"
        );
        assert_eq!(
            place(&[
                (Some((0, 0)), (1920, 1080)),
                (Some((1920, 100)), (1280, 1024)),
                (None, (800, 600)),
            ]),
            vec![(0, 0), (1920, 100), (3200, 100)],
            "after the rightmost placed one"
        );
    }

    #[test]
    fn the_pointer_stays_on_the_union_of_the_outputs() {
        // A tall output left, a short one right, bottoms not aligned: the
        // corner under the short one belongs to neither.
        let rects = [Rect::new(0, 0, 1000, 1000), Rect::new(1000, 0, 800, 600)];
        assert_eq!(closest_point(&rects, (1500.0, 300.0)), Some((1500.0, 300.0)));
        assert_eq!(
            closest_point(&rects, (1500.0, 900.0)),
            Some((1500.0, 599.0)),
            "below the short output: up onto its bottom row"
        );
        assert_eq!(closest_point(&rects, (-5.0, 2000.0)), Some((0.0, 999.0)));
        assert_eq!(closest_point(&rects, (5000.0, 10.0)), Some((1799.0, 10.0)));
        assert_eq!(closest_point(&[], (1.0, 1.0)), None);
    }

    #[test]
    fn a_larger_scale_keeps_the_pointer_at_its_share_of_the_output() {
        let mut h = crate::harness::Harness::new();
        h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
        let two = h.add_output("TEST-2", 1440, 900, Some((1920, 0)));
        h.dispatch();
        h.pointer_to(1920.0 + 1200.0, 750.0);
        h.rescale(&two, 1.5);
        let p = h.state.pointer_location();
        assert_eq!((p.x, p.y), (1920.0 + 800.0, 500.0), "two thirds of the way, as before");
    }
}
