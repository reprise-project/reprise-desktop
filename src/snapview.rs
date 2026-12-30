//! Window snapping on the scene. The outline is `snapframe`'s four strips on the overlay layer, or
//! under Glass a selection box just under the window being moved; it never takes the pointer and
//! stays out of what glass blurs.

mod groups;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use reprisekit::classic::frame::{Edges, FrameGeometry};
use reprisekit::style::SelectionBox;
use reprisescene::{Input, RectId, TreeId};
use smithay::output::Output;
use smithay::utils::{Logical, Point};

use crate::compositor::State;
use crate::input::Interaction;
use crate::output::upload_scaled;
use crate::raster::Rect;
use crate::snap::{ActiveLayout, Dir, KeyStep, Recents, Splits, Suggestion, Target, ZoneLayout};
use crate::theme::Metrics;
use crate::window::{Carried, Window, WindowId};

use groups::followed;
use groups::partner_sides;

/// So a scroll bar at the neighbour's edge stays usable.
const GRIP_OVER_NEIGHBOUR: i32 = 4;

/// Windows snapped into one layout on one output; a drag sizing one along a shared edge sizes the
/// others too.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    id: u64,
    output: String,
    desktop: usize,
    layout: ZoneLayout,
    /// As this group's own resizes left them.
    splits: Splits,
    /// (zone, window)
    members: Vec<(usize, WindowId)>,
}

#[derive(Default)]
pub struct Snapping {
    tree: Option<TreeId>,
    /// So an unchanged target is not redrawn on every motion.
    shown: Option<Rect>,
    groups: Vec<Group>,
    next_group: u64,
    /// By output name and desktop; dropped when no group there is left.
    active: HashMap<(String, usize), ActiveLayout>,
    /// The desktop on screen.
    pub desktop: usize,
    pub recents: Recents,
    partners: Vec<Partner>,
    /// The window a drag sizes, its start frame and the dragged sides.
    resize: Option<(WindowId, Rect, Edges)>,
    /// Sides the drag may move this far and still keep the window snapped: no member follows them,
    /// and their split bounds no other shown member's zone.
    open: Vec<(Edges, i32)>,
    last: Option<Rect>,
    /// For Escape.
    /// The window and what it leaves.
    move_undo: Option<(WindowId, LeftGroups)>,
}

/// What [`Snapping::take_out`] took, for [`Snapping::put_back`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LeftGroups {
    groups: Vec<Group>,
    active: Vec<((String, usize), ActiveLayout)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SuggestionPick {
    pub zones: Vec<Rect>,
    pub members: Vec<(WindowId, Rect)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyLanding {
    pub zones: Vec<Rect>,
    pub swapped: Option<(WindowId, usize)>,
}

/// Sized along with the window a drag sizes.
#[derive(Clone, Copy, Debug)]
struct Partner {
    window: WindowId,
    /// The dragged window's side whose line it rides, and its own on that line.
    side: Edges,
    edge: Edges,
    start: Rect,
}

/// `moves` are the splits (vertical, from, to) its followed and open sides moved; any other moved
/// side took the window off its zone.
#[derive(Debug, PartialEq)]
struct SizeEnd {
    window: WindowId,
    start: Rect,
    moves: Vec<(bool, i32, i32)>,
    off_zone: bool,
}

/// Keeps an output in `Interaction::Move`, which is `Copy`: a hash of the name, so a change of its
/// box mid-drag leaves it the same output.
fn output_key(o: &Output) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    o.name().hash(&mut h);
    h.finish()
}

fn tiled(maximized: bool, fullscreen: bool, sides: Option<Edges>) -> Edges {
    match maximized || fullscreen {
        true => Edges::NONE,
        false => sides.unwrap_or(Edges::NONE),
    }
}

/// For `win` to show frame `r`, within the client's limits.
fn client_for(m: &Metrics, win: &Window, r: Rect) -> (i32, i32) {
    let r = win.with_shadow(r);
    let client = FrameGeometry::client_size_for_total(m, r.width, r.height, false, win.chrome());
    crate::snap::commit_size(client, win.size_limits())
}

/// Disabled until [`place_selection_box`] places them.
pub(crate) fn selection_box_nodes(
    scene: &mut crate::compositor::DeskScene,
    tree: TreeId,
) -> [RectId; 5] {
    std::array::from_fn(|_| {
        let n = scene.rect_create(tree, (0, 0), [0.0; 4]);
        scene.set_input(n, Input::Passthrough);
        scene.set_enabled(n, false);
        n
    })
}

/// The translucent fill and four 1 px lines; unneeded nodes are disabled.
pub(crate) fn place_selection_box(
    scene: &mut crate::compositor::DeskScene,
    nodes: &[RectId; 5],
    b: SelectionBox,
    r: Rect,
) {
    let rects = b.rects(r, 1);
    for (i, &n) in nodes.iter().enumerate() {
        let Some(&(q, color, alpha)) = rects.get(i) else {
            scene.set_enabled(n, false);
            continue;
        };
        let a = f32::from(alpha) / 255.0;
        let [cr, cg, cb, _] = color.as_f32();
        scene.rect_set_color(n, [cr * a, cg * a, cb * a, a]);
        scene.rect_set_size(n, (q.width, q.height));
        scene.set_position(n, q.x, q.y);
        scene.raise_to_top(n);
        scene.set_enabled(n, true);
    }
}

impl State {
    /// Runs on every settled motion.
    pub(crate) fn show_snap_outline(&mut self, target: Option<Rect>) {
        let Some(r) = target else {
            self.hide_snap_outline();
            return;
        };
        if self.wm.snap.shown == Some(r) && self.wm.snap.tree.is_some() {
            return;
        }
        self.hide_snap_outline();
        self.wm.snap.tree = self.outline_tree(r, reprisekit::classic::snapframe::BAND);
        self.wm.snap.shown = Some(r);
        self.put_preview_under_moved();
        let nodes: Vec<_> = self.wm.snap.tree.into_iter().map(Into::into).collect();
        self.redraw_nodes(Vec::new(), &nodes);
    }

    /// A filled selection box would tint the window being moved, so it goes under that window; the
    /// strips stay over it.
    fn put_preview_under_moved(&mut self) {
        let moved = match self.interaction {
            Interaction::Move { window, .. } => Some(window),
            _ => self.carried_by_drag().map(|(w, _)| w),
        };
        let (Some(preview), Some(window)) = (self.wm.snap.tree, moved) else {
            return;
        };
        if reprisekit::look::widgets::selection_box(&self.config.theme.look).is_none() {
            return;
        }
        let Some(win) = self.win(window).map(|x| x.tree) else {
            return;
        };
        let Some(parent) = self.scene.parent(win) else {
            return;
        };
        self.scene.reparent(preview, parent);
        self.scene.place_below(preview, win);
    }

    /// The outline, `band` px wide, or the selection box, on the overlay layer. The caller destroys
    /// it.
    pub(crate) fn outline_tree(&mut self, r: Rect, band: i32) -> Option<TreeId> {
        if r.width <= 0 || r.height <= 0 {
            return None;
        }
        let tree = self.scene.tree_create(self.layers.overlay);
        crate::glass::leave_out(&mut self.scene, tree);
        self.scene.set_position(tree, r.x, r.y);
        if let Some(b) = reprisekit::look::widgets::selection_box(&self.config.theme.look) {
            let nodes = selection_box_nodes(&mut self.scene, tree);
            place_selection_box(&mut self.scene, &nodes, b, Rect::new(0, 0, r.width, r.height));
            return Some(tree);
        }
        let out = self.output_at(r.x as f64 + 0.5, r.y as f64 + 0.5);
        let scale = self.draw_scale_at(out.as_ref());
        // Four small buffers, not one the size of the rect.
        for ((x, y), strip) in
            reprisekit::classic::snapframe::strips(r.width, r.height, band, scale)
        {
            let sb = self.scene.buffer_create(tree);
            self.scene.set_input(sb, Input::Passthrough);
            self.scene.set_position(sb, x, y);
            upload_scaled(&mut self.scene, sb, &strip, scale);
        }
        Some(tree)
    }

    pub fn hide_snap_outline(&mut self) {
        if let Some(tree) = self.wm.snap.tree.take() {
            self.destroy_redrawn(tree);
        }
        self.wm.snap.shown = None;
    }

    /// Rolls `w` down and makes the frame it shows fill `target`, within the client's limits.
    pub(crate) fn snap_commit(&mut self, w: WindowId, target: Rect) {
        self.set_shaded(w, false);
        self.snap_place(w, target);
    }

    /// As [`State::snap_commit`], but a rolled-up window stays so.
    pub(crate) fn snap_place(&mut self, w: WindowId, target: Rect) {
        let Some(win) = self.win(w) else {
            return;
        };
        let m = &self.config.theme.metrics;
        let (mx, my) = (target.x + target.width / 2, target.y + target.height / 2);
        let out = self.output_at(f64::from(mx), f64::from(my));
        let work = self.usable_area(out.as_ref());
        let room = work.width > 0 && work.height > 0;
        let (area, whole) = (win.with_shadow(work), win.with_shadow(target));
        let (zw, zh) =
            FrameGeometry::client_size_for_total(m, whole.width, whole.height, false, win.chrome());
        // The bounds go out with this ask, so a minimum past them stops there.
        let most = room.then(|| crate::window::area_client(m, area, win.chrome()));
        let limits = most.map_or(win.size_limits(), |most| win.limits_within(most));
        let (cw, ch) = crate::snap::commit_size((zw, zh), limits);
        // A larger minimum size sticks out of the zone but stays inside the work area.
        let size = (whole.width + (cw - zw).max(0), whole.height + (ch - zh).max(0));
        let (x, y) = match room {
            true => crate::window::keep_inside((whole.x, whole.y), size, area),
            false => (whole.x, whole.y),
        };
        let zone = (out.filter(|_| room)).map(|o| crate::window::SnapZone {
            output: o.name(),
            rect: target,
            area: work,
            put: target,
            at: (x, y),
        });
        let frame = win.frame_rect();
        if let Some(win) = self.win_mut(w) {
            win.zone = zone;
            win.bare_restore = false;
            if win.snapped.is_none() {
                win.snapped = Some(frame);
                win.restore_ways[2] = win.way.take();
            }
        }
        self.move_for_ask(w, (x, y), size);
        // Left from a drag-resize it would move the window off the zone on commit.
        if let Some(win) = self.win_mut(w) {
            win.resize_anchor = None;
        }
        // With the size, so a client that rounds to a grid takes the zone's size exactly.
        self.set_tiled(w, self.tiled_sides(w));
        self.request_size_within(w, (cw, ch), most);
    }

    /// In the pending configure; true when they changed.
    fn set_tiled(&self, w: WindowId, sides: Edges) -> bool {
        use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as S;
        let Some(t) = self.win(w).and_then(crate::window::Window::xdg) else {
            return false;
        };
        t.with_pending_state(|s| {
            let mut changed = false;
            for (state, side) in [
                (S::TiledLeft, Edges::LEFT),
                (S::TiledRight, Edges::RIGHT),
                (S::TiledTop, Edges::TOP),
                (S::TiledBottom, Edges::BOTTOM),
            ] {
                changed |= match sides.contains(side) {
                    true => s.states.set(state),
                    false => s.states.unset(state),
                };
            }
            changed
        })
    }

    /// A client draws no resize border on a tiled side.
    pub(crate) fn tiled_sides(&self, w: WindowId) -> Edges {
        let Some(win) = self.win(w) else {
            return Edges::NONE;
        };
        tiled(win.maximized, win.fullscreen, self.wm.snap.tiled_sides(w, &|m| self.tiles_beside(m)))
    }

    /// A group's members share its desktop, so a desktop switch changes nothing here.
    fn tiles_beside(&self, m: WindowId) -> bool {
        self.win(m)
            .is_some_and(|x| x.mapped && !x.hidden() && !x.shaded && !x.maximized && !x.fullscreen)
    }

    /// Runs with `settle_moves`.
    pub(crate) fn sync_tiled(&mut self) {
        let want: Vec<(WindowId, Edges)> =
            (self.windows.iter()).map(|x| (x.id, self.tiled_sides(x.id))).collect();
        for (w, sides) in want {
            if self.set_tiled(w, sides) {
                self.send_configure(w);
            }
            self.place_grip(w, sides);
        }
    }

    /// Sets what the pointer finds round `w`'s surface, by its `tiled` sides. A snapped window
    /// without our frame gets our grip past its inner sides: Chromium drops its own once tiled.
    pub(crate) fn place_grip(&mut self, w: WindowId, tiled: Edges) {
        let Some(win) = self.win(w) else {
            return;
        };
        let (surface, input) = (win.surface, win.surface_input(tiled, self.x11_drag_running()));
        let (grip, client) = (win.grip, win.shown_frame(win.geom.client));
        let on = tiled != Edges::NONE && !win.has_frame();
        self.scene.set_input(surface, input);
        self.scene.set_enabled(grip, on);
        let Some(outer) = self.wm.snap.tiled_sides(w, &|_| false).filter(|_| on) else {
            return;
        };
        let wide = crate::window::grip_width(&self.config.theme.metrics);
        let past = |side: Edges| match () {
            () if outer.contains(side) => 0,
            () if tiled.contains(side) => GRIP_OVER_NEIGHBOUR,
            () => wide,
        };
        let (l, t) = (past(Edges::LEFT), past(Edges::TOP));
        let size = (client.width + l + past(Edges::RIGHT), client.height + t + past(Edges::BOTTOM));
        self.scene.set_position(grip, client.x - l, client.y - t);
        self.scene.rect_set_size(grip, size);
    }

    /// Windows of `w`'s group with a side on a dragged side's line come along.
    pub(crate) fn begin_group_resize(&mut self, w: WindowId, edges: Edges, start: Rect) {
        self.end_group_resize();
        self.widen_group_resize(w, edges, start);
    }

    /// A keyboard size picks its sides one by one; each brings its followers along.
    pub(crate) fn widen_group_resize(&mut self, w: WindowId, edges: Edges, start: Rect) {
        let had = (self.wm.snap.resize).filter(|r| r.0 == w).map_or(Edges::NONE, |r| r.2);
        let start = self.win(w).map_or(start, |x| x.shown_frame(start));
        // Also without a group: [`State::end_group_resize`] sees whether `w` left its zone.
        self.wm.snap.resize = Some((w, start, edges));
        let Some(g) = self.wm.snap.group_of(w) else {
            return;
        };
        let live = self.snap_live();
        let mut others: Vec<(WindowId, Rect)> = Vec::new();
        for win in &self.windows {
            let free = win.mapped && !win.hidden() && !win.maximized && !win.fullscreen;
            if win.id == w || !free || self.wm.snap.group_of(win.id) != Some(g) {
                continue;
            }
            if !self.on_current_desktop(win.id) || self.wm.snap.is_covered(win.id, &live) {
                continue;
            }
            others.push((win.id, win.shown_frame(win.frame_rect())));
        }
        let frames: Vec<Rect> = others.iter().map(|o| o.1).collect();
        let mut partners = Vec::new();
        for side in crate::snap::sides(edges).filter(|&s| !had.contains(s)) {
            for (i, edge) in crate::snap::line_followers(start, side, &frames) {
                partners.push(Partner { window: others[i].0, side, edge, start: others[i].1 });
            }
        }
        for p in &partners {
            self.set_resizing(p.window, true);
        }
        let open: Vec<(Edges, i32)> = (crate::snap::sides(edges))
            .filter(|&s| !had.contains(s) && !partners.iter().any(|p| p.side == s))
            .filter_map(|s| Some((s, self.open_wall(w, s, start)?)))
            .collect();
        self.wm.snap.partners.extend(partners);
        self.wm.snap.open.extend(open);
    }

    /// Holds the dragged window's shown frame `r` back so followers keep their smallest size.
    pub(crate) fn hold_for_partners(&self, mut r: Rect) -> Rect {
        for p in &self.wm.snap.partners {
            let Some(win) = self.win(p.window) else {
                continue;
            };
            r = crate::snap::hold_for(r, p.side, p.start, p.edge, win.least_shown());
        }
        // An open side has a wall only while the size keeps the window snapped.
        let snap = &self.wm.snap;
        if let Some((_, start, edges)) = snap.resize {
            let kept: Vec<Edges> = (snap.partners.iter().map(|p| p.side))
                .chain(snap.open.iter().map(|o| o.0))
                .collect();
            if !crate::snap::lone_side(start, r, edges, &kept) {
                for &(side, wall) in &snap.open {
                    r = crate::snap::hold_at(r, side, wall);
                }
            }
        }
        r
    }

    /// How far `w`'s side may go: each zone past it keeps [`crate::snap::OPEN_ZONE_MIN`] and its
    /// hidden members' smallest frame. None if not open.
    fn open_wall(&self, w: WindowId, side: Edges, start: Rect) -> Option<i32> {
        let line = crate::snap::side_at(start, side);
        let past = (self.wm.snap).open_past(w, side, line, &|m| self.tiles_beside(m))?;
        let vertical = side == Edges::LEFT || side == Edges::RIGHT;
        let floor = |members: &[WindowId]| {
            (members.iter().filter_map(|&m| self.win(m)))
                .map(|win| if vertical { win.least_shown().0 } else { win.least_shown().1 })
                .fold(crate::snap::OPEN_ZONE_MIN, i32::max)
        };
        let far = matches!(side, Edges::RIGHT | Edges::BOTTOM);
        let lines = past.iter().map(|(z, members)| {
            if far {
                crate::snap::side_at(*z, side) - floor(members)
            } else {
                crate::snap::side_at(*z, side) + floor(members)
            }
        });
        Some(if far { lines.min()?.max(line) } else { lines.max()?.min(line) })
    }

    /// Left and top sides are placed once the client's size lands.
    pub(crate) fn drag_partners(&mut self, r: Rect) {
        self.wm.snap.last = Some(r);
        for (window, start, sides) in partner_sides(&self.wm.snap.partners) {
            let (next, edges) = followed(start, &sides, r);
            let Some(win) = self.win(window) else {
                continue;
            };
            let (cw, ch) = client_for(&self.config.theme.metrics, win, next);
            let start = win.with_shadow(start);
            let anchored = edges.intersects(Edges::LEFT | Edges::TOP);
            if let Some(win) = self.win_mut(window) {
                win.resize_anchor = anchored.then_some(crate::window::ResizeAnchor {
                    edges,
                    right: start.right(),
                    bottom: start.bottom(),
                    from: (start.width, start.height),
                });
            }
            self.request_size(window, cw, ch);
        }
    }

    /// Escape on a keyboard size: the followers go back and the zones stay.
    pub(crate) fn cancel_group_resize(&mut self) {
        let partners = std::mem::take(&mut self.wm.snap.partners);
        self.wm.snap.resize = None;
        self.wm.snap.last = None;
        self.wm.snap.open.clear();
        for (window, start, _) in partner_sides(&partners) {
            self.set_resizing(window, false);
            let Some(win) = self.win(window) else {
                continue;
            };
            let (cw, ch) = client_for(&self.config.theme.metrics, win, start);
            let start = win.with_shadow(start);
            self.move_to(window, start.x, start.y);
            self.request_size(window, cw, ch);
            self.settle_anchor(window, false);
        }
    }

    /// The group's zones take the splits its followed or open sides moved. Any other moved side
    /// takes the window out of its group and forgets its size from before the snap.
    pub(crate) fn end_group_resize(&mut self) {
        let (followers, end) = self.wm.snap.end_resize();
        for &w in &followers {
            self.set_resizing(w, false);
        }
        if let Some(end) = end {
            if let Some(out) = self.output_for_frame(end.start) {
                let work = self.usable_area(Some(&out));
                self.wm.snap.move_splits(end.window, work, &end.moves);
                // A member that did not follow, covered or minimized, takes its zone once.
                let rest: Vec<(WindowId, Rect)> = (self.windows.iter())
                    .filter(|x| x.mapped && !x.maximized && !x.fullscreen)
                    .filter(|x| x.id != end.window && !followers.contains(&x.id))
                    .filter(|x| self.wm.snap.shares_group(end.window, x.id))
                    .filter_map(|x| Some((x.id, self.wm.snap.member_rect(x.id, work)?)))
                    .collect();
                for (m, r) in rest {
                    self.snap_place(m, r);
                }
            }
            if end.off_zone {
                self.wm.snap.leave_group(end.window);
                if let Some(win) = self.win_mut(end.window) {
                    win.snapped = None;
                    win.arranged = None;
                }
            }
        }
        for w in followers {
            self.settle_anchor(w, false);
        }
    }

    /// Runs after a settled motion of a move.
    pub fn track_snap(&mut self, w: WindowId) {
        let pos = self.pointer_location();
        let Interaction::Move { mut armed, start, grabbed, .. } = self.interaction else {
            return;
        };
        // Over a bar tile nothing drops.
        let hot = crate::snapbarview::motion(self, w, pos.x, pos.y);
        let out = self.output_under(pos.x, pos.y);
        let bar = (out.as_ref()).and_then(|o| crate::snapbarview::bar_rect(self, o));
        let target = match hot {
            Some(_) => None,
            None => self.move_target(w, pos.x, pos.y, bar, (&mut armed, start.free), grabbed),
        };
        if let Interaction::Move { snap, armed: a, .. } = &mut self.interaction {
            *snap = target.map(|(d, _)| d);
            *a = armed;
        }
        self.show_snap_outline(hot.or(target.map(|(_, r)| r)));
    }

    /// The drop a release at (`cx`, `cy`) makes, and its outline.
    pub(crate) fn move_target(
        &mut self,
        w: WindowId,
        cx: f64,
        cy: f64,
        bar: Option<Rect>,
        arming: (&mut bool, bool),
        grabbed: Option<(u64, Target)>,
    ) -> Option<(Target, Rect)> {
        if !self.config.window_snapping.enabled || !self.win(w).is_some_and(|x| x.snappable()) {
            return None;
        }
        let out = self.output_under(cx, cy)?;
        let work = self.usable_area(Some(&out));
        if work.width <= 0 || work.height <= 0 {
            return None;
        }
        let (x, y) = (cx.floor() as i32, cy.floor() as i32);
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        let shift = self.keyboard().modifier_state().shift;
        let outer = self.outer_sides_at(&out, x, y);
        let here = output_key(&out);
        let grabbed = grabbed.filter(|&(k, _)| k == here).map(|(_, t)| t);
        let band = self.config.window_snapping.distance;
        (self.wm.snap).outlined_target(
            &out.name(),
            work,
            band,
            shift,
            bar,
            outer,
            arming,
            grabbed,
            x,
            y,
            &live,
        )
    }

    /// Let go at `p`. The snap bar's lit tile wins over the drop; without either a title-bar drag
    /// (`caption_drag`) keeps the title bar in the usable area. `restore` is for a later restore.
    pub fn end_move(
        &mut self,
        w: WindowId,
        p: Point<f64, Logical>,
        target: Option<Target>,
        restore: Rect,
        caption_drag: bool,
    ) {
        self.wm.snap.end_move();
        self.hide_snap_outline();
        let Some(at) = self.win(w).map(Window::frame_rect) else {
            return;
        };
        if let Some((out, cell, zone)) = crate::snapbarview::take_pick(self) {
            crate::snappickerview::pick(self, w, &out, &cell, zone);
        } else if let Some(d) = target {
            self.release_on(w, p, d);
        } else {
            self.fit_on_landing(w, p, restore, at);
            if caption_drag {
                self.keep_caption_in_work_area(w, p);
            }
            return;
        }
        let restore = self.restore_on_landing(p, restore, at);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if win.maximized {
            win.saved = Some(restore);
        } else if win.snapped.is_some() {
            win.snapped = Some(restore);
        }
    }

    /// `restore`, or its size at the drop's place `at` when the drop took the window to another
    /// output.
    fn restore_on_landing(&self, p: Point<f64, Logical>, restore: Rect, at: Rect) -> Rect {
        let to = self.output_under(p.x, p.y);
        let Some(tw) = to.and_then(|to| self.landing_area(restore, &to)) else {
            return restore;
        };
        crate::snap::dropped(Rect::new(at.x, at.y, restore.width, restore.height), tw)
    }

    /// Cuts a window dropped on a smaller output to fit, held where the pointer held it.
    /// `restore`'s size counts, as a client may already have shrunk to the new output's bounds.
    fn fit_on_landing(&mut self, w: WindowId, p: Point<f64, Logical>, restore: Rect, at: Rect) {
        let to = self.output_most_over(at);
        let Some(tw) = to.and_then(|to| self.landing_area(restore, &to)) else {
            return;
        };
        let Some(win) = self.win(w) else {
            return;
        };
        let fits = restore.width <= tw.width && restore.height <= tw.height;
        if fits || win.maximized || win.fullscreen || win.shaded || !win.is_resizable() {
            return;
        }
        let chrome = win.chrome();
        let n = crate::snap::dropped(Rect::new(at.x, at.y, restore.width, restore.height), tw);
        let (gx, gy) = crate::snap::drag_out_grab(at, n, (p.x, p.y));
        let origin = ((p.x - gx).round() as i32, (p.y - gy).round() as i32);
        let (x, y) = crate::window::keep_inside(origin, (n.width, n.height), tw);
        let m = &self.config.theme.metrics;
        let (cw, ch) = FrameGeometry::client_size_for_total(m, n.width, n.height, false, chrome);
        self.move_for_ask(w, (x, y), (n.width, n.height));
        if let Some(win) = self.win_mut(w) {
            win.resize_anchor = None;
        }
        self.request_size(w, cw, ch);
    }

    /// `to`'s usable area, unless most of `start` already lies on `to`.
    fn landing_area(&self, start: Rect, to: &Output) -> Option<Rect> {
        if self.output_most_over(start).as_ref() == Some(to) {
            return None;
        }
        let tw = self.usable_area(Some(to));
        (tw.width > 0 && tw.height > 0).then_some(tw)
    }

    /// Never one that copies another.
    fn output_most_over(&self, r: Rect) -> Option<Output> {
        let share = |o: &Output| {
            let i = r.intersect(&self.layout_box(Some(o)));
            i64::from(i.width) * i64::from(i.height)
        };
        (self.scene.outputs().iter())
            .filter(|o| reprisescene::copied(o).is_none())
            .map(|o| (share(o), o))
            .filter(|&(a, _)| a > 0)
            .max_by_key(|&(a, _)| a)
            .map(|(_, o)| o.clone())
    }

    /// The output under the frame's centre, else the one most over it.
    pub(crate) fn output_for_frame(&self, r: Rect) -> Option<Output> {
        let (cx, cy) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        match self.output_under(cx, cy) {
            Some(_) => self.output_at(cx, cy),
            None => self.output_most_over(r).or_else(|| self.output_at(cx, cy)),
        }
    }

    /// A window let go with its top above the usable area comes down to it, unless enough of its
    /// top row lies on an output above to grab it there.
    fn keep_caption_in_work_area(&mut self, w: WindowId, p: Point<f64, Logical>) {
        let Some(out) = self.output_under(p.x, p.y) else {
            return;
        };
        let Some(win) = self.win(w).filter(|x| !x.maximized && !x.fullscreen) else {
            return;
        };
        let f = win.frame_rect();
        let r = win.shown_frame(f);
        let work = self.usable_area(Some(&out));
        let top = Rect::new(r.x, r.y, r.width, 1);
        let grab = (2 * self.config.theme.metrics.caption_height).min(r.width);
        let held = |o: &Output| {
            let i = self.usable_area(Some(o)).intersect(&top);
            i.height > 0 && i.width >= grab
        };
        let on_another = r.y < self.layout_box(Some(&out)).y
            && self.carry_outputs().iter().any(|o| o != &out && held(o));
        if r.y < work.y && !on_another {
            self.move_to(w, f.x, f.y + work.y - r.y);
        }
    }

    fn release_on(&mut self, w: WindowId, p: Point<f64, Logical>, target: Target) {
        let Some(out) = self.output_under(p.x, p.y) else {
            return;
        };
        if target == Target::Maximize {
            self.set_maximized_on(w, true, Some(&out));
            return;
        }
        let work = self.usable_area(Some(&out));
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        if let Some((layout, explicit, zone)) =
            (self.wm.snap).target_layout(&out.name(), work, target, &live)
        {
            // A drop into quarters already there leaves their origin.
            let made = matches!(target, Target::Corner { .. })
                && !(self.wm.snap).holds(&out.name(), &layout, &live);
            self.apply_layout(&out, layout, explicit, w, zone);
            if made {
                self.wm.snap.set_by_corner(&out.name(), true);
            }
        }
    }

    /// The sides of `out` no other output of the desk continues past, at the row and column of
    /// (`x`, `y`).
    pub(crate) fn outer_sides_at(&self, out: &Output, x: i32, y: i32) -> Edges {
        crate::snap::outer_sides(self.layout_box(Some(out)), &self.desk_boxes(), x, y)
    }

    /// As a drag would find it there, with its output's [`output_key`].
    pub(crate) fn band_drop(&self, x: f64, y: f64) -> Option<(u64, Target)> {
        let out = self.output_under(x, y)?;
        let work = self.usable_area(Some(&out));
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        let outer = self.outer_sides_at(&out, x, y);
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        let band = self.config.window_snapping.distance;
        let drop = (self.wm.snap).band_drop(&out.name(), work, band, outer, x, y, &live)?;
        Some((output_key(&out), drop))
    }

    /// Over its usable area; true when a pick set them.
    fn active_zones(&self, out: &Output) -> (Vec<Rect>, bool) {
        let work = self.usable_area(Some(out));
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        let (_, explicit, zones) = self.wm.snap.active_target(&out.name(), work, &live);
        (zones, explicit)
    }

    /// Joins or starts `w`'s group and offers its free zones to other windows.
    pub fn apply_layout(
        &mut self,
        out: &Output,
        layout: ZoneLayout,
        explicit: bool,
        w: WindowId,
        zone: usize,
    ) {
        let work = self.usable_area(Some(out));
        let name = out.name();
        let live = self.snap_live();
        let Some(zones) = (self.wm.snap)
            .apply(w, &name, layout, explicit, true, work, zone, |m| live.contains(&m))
        else {
            return;
        };
        self.snap_to_zone(w, zones[zone]);
        let free = self.free_zones(w, &zones);
        self.open_snap_assist(w, free);
    }

    /// Also brings the suggestion's other snappable members back into their zones, in one group.
    pub fn apply_suggestion(&mut self, out: &Output, s: &Suggestion, w: WindowId, zone: usize) {
        let work = self.usable_area(Some(out));
        let live = self.snap_live();
        // One that cannot fill the zone neither joins nor claims it.
        let fills =
            |m: WindowId| self.win(m).is_some_and(|x| x.snappable()) && self.on_current_desktop(m);
        let fills: Vec<WindowId> = (s.filled.iter()).map(|f| f.1).filter(|&m| fills(m)).collect();
        let Some(SuggestionPick { zones, members }) = (self.wm.snap).apply_suggestion(
            w,
            &out.name(),
            s,
            work,
            zone,
            |m| live.contains(&m),
            |m| fills.contains(&m),
        ) else {
            return;
        };
        for (m, r) in members {
            self.snap_to_zone(m, r);
        }
        // Last, so it has the focus.
        self.snap_to_zone(w, zones[zone]);
        let free = self.free_zones(w, &zones);
        self.open_snap_assist(w, free);
    }

    /// What snap assist offers: zones no member on screen holds and no other snapped window on
    /// screen lies on.
    fn free_zones(&self, w: WindowId, zones: &[Rect]) -> Vec<(usize, Rect)> {
        let live = self.snap_live();
        let free = self.wm.snap.free_zones(w, zones.len(), |m| live.contains(&m));
        // Members count by zone: a frame just snapped may not have its size yet.
        let snapped: Vec<Rect> = (self.windows.iter())
            .filter(|x| x.snapped.is_some() && !x.maximized && !x.fullscreen)
            .filter(|x| live.contains(&x.id) && !self.wm.snap.shares_group(w, x.id))
            .map(|x| x.frame_rect())
            .collect();
        (free.into_iter())
            .filter(|&i| !crate::snap::zone_taken(zones[i], &snapped))
            .map(|i| (i, zones[i]))
            .collect()
    }

    /// The windows on screen, the lowest first.
    pub(crate) fn snap_live(&self) -> Vec<WindowId> {
        crate::window::stacked(&self.scene, &self.windows)
            .filter(|x| x.mapped && !x.hidden() && self.on_current_desktop(x.id))
            .map(|x| x.id)
            .collect()
    }

    /// Runs after a usable area may have moved. A snapped window outside any group keeps its share
    /// of its output's area.
    pub fn refit_snapped(&mut self) {
        let outputs: Vec<Output> = self.scene.outputs().to_vec();
        let mut moves = Vec::new();
        for out in &outputs {
            let work = self.usable_area(Some(out));
            for (w, r) in self.wm.snap.refit(&out.name(), work) {
                if (self.win(w)).is_some_and(|x| x.mapped && !x.maximized && !x.fullscreen) {
                    moves.push((w, r));
                }
            }
        }
        for (w, r) in moves {
            self.snap_place(w, r);
        }
        let lone: Vec<(WindowId, crate::window::SnapZone)> = (self.windows.iter())
            .filter(|x| x.mapped && x.snapped.is_some() && !x.maximized && !x.fullscreen)
            .filter(|x| self.wm.snap.group_of(x.id).is_none() && !self.interaction.acts_on(x.id))
            .filter_map(|x| {
                let z = x.zone.clone().filter(|z| (x.x, x.y) == z.at)?;
                let out = outputs.iter().find(|o| o.name() == z.output)?;
                let work = self.usable_area(Some(out));
                let put = crate::snap::carried(z.rect, z.area, work);
                (work.width > 0 && work.height > 0 && put != z.put)
                    .then_some((x.id, crate::window::SnapZone { put, ..z }))
            })
            .collect();
        for (w, z) in lone {
            self.snap_place(w, z.put);
            // Later carries go on from the zone as first asked.
            if let Some(win) = self.win_mut(w) {
                win.zone = (win.zone.take()).map(|n| crate::window::SnapZone { at: n.at, ..z });
            }
        }
    }

    pub fn snap_outputs_changed(&mut self) {
        self.session.owe();
        self.hide_snap_outline();
        crate::snapbarview::end(self);
        if let Interaction::Move { snap, .. } = &mut self.interaction {
            *snap = None;
        }
        let live: Vec<String> = self.scene.outputs().iter().map(|o| o.name()).collect();
        self.wm.snap.outputs_gone(&live);
    }

    /// Super and an arrow.
    pub fn key_snap(&mut self, dir: Dir) {
        if self.snap_assist_open() {
            self.close_overview();
        }
        let Some(w) = self.bind_window() else {
            return;
        };
        let Some(win) = self.win(w) else {
            return;
        };
        // Before the snap checks: a fixed-size window minimizes too.
        let restored =
            !win.maximized && win.snapped.is_none() && self.wm.snap.group_of(w).is_none();
        if dir == Dir::Down && restored {
            if win.down_minimizes() {
                self.set_minimized(w, true);
            }
            return;
        }
        if !win.snappable() {
            return;
        }
        self.cancel_interaction_for(w);
        let Some(win) = self.win(w) else {
            return;
        };
        let maximized = win.maximized;
        // Its frame keeps the maximized size until the client commits.
        let r = if maximized { win.saved.unwrap_or(win.frame_rect()) } else { win.frame_rect() };
        let grouped = win.snapped.is_some() || self.wm.snap.group_of(w).is_some();
        let cy = r.y + r.height / 2;
        let Some(out) = self.output_for_frame(r) else {
            return;
        };
        let work = self.usable_area(Some(&out));
        if work.width <= 0 || work.height <= 0 {
            return;
        }
        let (zones, _) = self.active_zones(&out);
        // The frame tells the zone only for a window in no group there.
        let live = self.snap_live();
        let member = (self.wm.snap).member_zone(w, &out.name(), &|m| live.contains(&m));
        let at = member.or_else(|| grouped.then(|| crate::snap::zone_of(&zones, r)).flatten());
        // From outside a zone, Super+Left and Right take a side of the screen: over quarters a
        // corner drop made, a half.
        let side = matches!(dir, Dir::Left | Dir::Right) && (at.is_none() || maximized);
        let alive = |m| live.contains(&m);
        if side && self.wm.snap.by_corner(&out.name(), &alive) {
            let halves = crate::snap::ActiveLayout::default_for(work).layout;
            self.wm.snap.reactivate(&out.name(), &halves, &alive);
            let zones = (self.wm.snap).landing(&out.name(), &halves, true, work, &alive).1;
            if let Some(i) = crate::snap::edge_zone(work, &zones, dir == Dir::Left, cy) {
                self.apply_layout(&out, halves, false, w, i);
            }
            return;
        }
        let snapped = self.win(w).is_some_and(|x| x.snapped.is_some());
        match crate::snap::key_step(work, &zones, at, maximized, snapped, cy, dir) {
            KeyStep::Zone(i) => {
                self.key_into_zone(&out, w, i, maximized);
            }
            KeyStep::NextOutput => {
                let b = self.layout_box(Some(&out));
                let outs = self.carry_outputs();
                let boxes: Vec<Rect> = outs.iter().map(|o| self.layout_box(Some(o))).collect();
                let Some(next) = crate::snap::beside(b, &boxes, dir == Dir::Right, r, cy)
                    .map(|i| outs[i].clone())
                else {
                    return;
                };
                let nwork = self.usable_area(Some(&next));
                let (nzones, _) = self.active_zones(&next);
                if let Some(i) = crate::snap::edge_zone(nwork, &nzones, dir == Dir::Right, cy)
                    && self.key_into_zone(&next, w, i, maximized)
                {
                    self.carry_own(w, &out, &next);
                }
            }
            KeyStep::Maximize => self.set_maximized(w, true),
            KeyStep::Unmaximize => self.set_maximized(w, false),
            KeyStep::Unsnap => self.unsnap(w),
            KeyStep::Minimize if self.win(w).is_some_and(|x| x.down_minimizes()) => {
                self.set_minimized(w, true)
            }
            KeyStep::Minimize | KeyStep::Nothing => {}
        }
    }

    /// Those of [`State::carry_outputs`], each with its number in Display settings, if it has one,
    /// and its name there.
    pub(crate) fn named_screens(&self) -> Vec<(Output, Option<usize>, String)> {
        let connected = crate::backend::heads(self);
        let heads: Vec<_> =
            (connected.iter()).map(|h| crate::displays::Head::of(&h.output)).collect();
        let names = crate::displays::labels(&heads);
        (self.carry_outputs().into_iter())
            .map(|o| match connected.iter().position(|h| h.output == o) {
                Some(n) => (o, Some(n + 1), names[n].clone()),
                None => {
                    let name = o.name();
                    (o, None, name)
                }
            })
            .collect()
    }

    /// Where a window can be carried to.
    pub(crate) fn carry_outputs(&self) -> Vec<Output> {
        (self.scene.outputs().iter())
            .filter(|o| reprisescene::copied(o).is_none() && crate::console::on_desk(self, o))
            .cloned()
            .collect()
    }

    /// Super, Shift and an arrow.
    pub fn key_move_output(&mut self, dir: Dir) {
        let Some(w) = self.bind_window() else {
            return;
        };
        let Some(from) = self.fit_output(w) else {
            return;
        };
        let outs = self.carry_outputs();
        let boxes: Vec<Rect> = outs.iter().map(|o| self.layout_box(Some(o))).collect();
        if let Some(to) = (outs.iter().position(|o| *o == from))
            .and_then(|i| crate::snap::output_toward(&boxes, i, dir))
            .map(|j| outs[j].clone())
        {
            self.move_to_output(w, &to);
        }
    }

    /// Keeps `w` fullscreen, maximized or snapped (with no snap assist), and its size where that
    /// fits. A fullscreen window's other frames go with it, so leaving fullscreen lands on `to`.
    pub fn move_to_output(&mut self, w: WindowId, to: &Output) {
        if self.win(w).is_none_or(|x| x.override_redirect) {
            return;
        }
        let Some(from) = self.fit_output(w) else {
            return;
        };
        if from == *to || !self.carry_outputs().contains(to) {
            return;
        }
        let to = to.clone();
        let (sw, tw) = (self.usable_area(Some(&from)), self.usable_area(Some(&to)));
        if [sw, tw].iter().any(|a| a.width <= 0 || a.height <= 0) {
            return;
        }
        self.cancel_interaction_for(w);
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        let zone = self.carried_zone(w, &from, &to);
        let Some(own) = self.carry_own(w, &from, &to) else {
            return;
        };
        let Some(win) = self.win(w) else {
            return;
        };
        if win.maximized || win.fullscreen {
            // The frame under it: a snapped window's is its zone.
            let under = match zone {
                Some((l, z)) => {
                    win.with_shadow(self.wm.snap.landing(&to.name(), &l, true, tw, &live).1[z])
                }
                None if win.snapped.is_some() => self.carried_rect(win, win.normal_frame(), sw, tw),
                None => own,
            };
            let at = if win.fullscreen { self.layout_box(Some(&to)) } else { tw };
            // The group stays behind.
            self.wm.snap.leave_group(w);
            if let Some(win) = self.win_mut(w) {
                match win.maximized {
                    true => win.saved = Some(under),
                    false => win.saved_fullscreen = Some(under),
                }
                win.fullscreen_from = None;
                (win.x, win.y) = (at.x, at.y);
            }
            self.fit_maximized(w);
            return;
        }
        let (r, chrome) = (win.frame_rect(), win.chrome());
        let rolled_up = win.shaded.then_some(win.client_h);
        let n = match win.snapped {
            Some(_) => self.carried_rect(win, r, sw, tw),
            None => own,
        };
        if let Some((layout, zone)) = zone {
            let (snap, name) = (&mut self.wm.snap, to.name());
            let explicit = layout != ActiveLayout::default_for(tw).layout;
            let corner = snap.by_corner(&from.name(), &live) && !snap.holds(&name, &layout, &live);
            if let Some(zones) = snap.apply(w, &name, layout, explicit, true, tw, zone, live) {
                if corner {
                    snap.set_by_corner(&name, true);
                }
                self.snap_to_zone(w, zones[zone]);
                return;
            }
        }
        self.wm.snap.leave_group(w);
        if (n.width, n.height) == (r.width, r.height) {
            return self.move_to(w, n.x, n.y);
        }
        self.move_for_ask(w, (n.x, n.y), (n.width, n.height));
        if let Some(win) = self.win_mut(w) {
            win.resize_anchor = None;
        }
        let m = &self.config.theme.metrics;
        let (cw, ch) = FrameGeometry::client_size_for_total(m, n.width, n.height, false, chrome);
        let client = (cw, rolled_up.unwrap_or(ch));
        let most = crate::window::area_client(m, tw, chrome);
        let sent = self.request_size_within(w, client, Some(most));
        self.way_at(w, n, sent);
    }

    /// Frame `r` of `win` from work area `from` to `to`, at a size its client takes there.
    fn carried_rect(&self, win: &Window, r: Rect, from: Rect, to: Rect) -> Rect {
        let n = crate::snap::carried_frame(r, from, to);
        if win.shaded {
            return crate::snap::dropped(Rect::new(n.x, n.y, r.width, r.height), to);
        }
        let (m, chrome) = (&self.config.theme.metrics, win.normal_chrome());
        let ask = FrameGeometry::client_size_for_total(m, n.width, n.height, false, chrome);
        let limits = win.limits_within(crate::window::area_client(m, to, chrome));
        let (cw, ch) = crate::snap::commit_size(ask, limits);
        Rect::new(n.x, n.y, n.width + cw - ask.0, n.height + ch - ask.1).kept_in(to)
    }

    /// Takes [`Window::own_frame`] to `to`, or back to where its last carry took it from; one
    /// already there stays. Returns it.
    fn carry_own(&mut self, w: WindowId, from: &Output, to: &Output) -> Option<Rect> {
        let (sw, tw) = (self.usable_area(Some(from)), self.usable_area(Some(to)));
        let win = self.win(w)?;
        let r = match win.shaded && win.snapped.is_none() {
            true => win.frame_rect(),
            false => win.own_frame(),
        };
        if self.layout_box(Some(to)).contains(r.x + r.width / 2, r.y + r.height / 2) {
            return Some(r);
        }
        let back = (win.carried.as_ref())
            .filter(|k| k.from == to.name() && k.area == tw && k.to == (r.x, r.y))
            .map(|k| Rect::new(tw.x + k.was.x, tw.y + k.was.y, k.was.width, k.was.height));
        let n = back.unwrap_or_else(|| self.carried_rect(win, r, sw, tw));
        let win = self.win_mut(w)?;
        win.carried = Some(Carried {
            from: from.name(),
            area: sw,
            was: Rect::new(r.x - sw.x, r.y - sw.y, r.width, r.height),
            to: (n.x, n.y),
        });
        win.snapped = win.snapped.map(|_| n);
        Some(n)
    }

    /// The layout and zone `w` takes on `to`: its own, but from the halves each output starts with
    /// the zone of `to`'s active layout holding most of its zone, carried over.
    fn carried_zone(&self, w: WindowId, from: &Output, to: &Output) -> Option<(ZoneLayout, usize)> {
        let win = self.win(w)?;
        let (sw, tw) = (self.usable_area(Some(from)), self.usable_area(Some(to)));
        let halves = ActiveLayout::default_for(tw).layout;
        if let Some(own) = self.wm.snap.own_zone(w).filter(|(l, _)| *l != halves) {
            return Some(own);
        }
        let grouped = win.snapped.is_some() || self.wm.snap.group_of(w).is_some();
        let (zones, _) = self.active_zones(from);
        let live = self.snap_live();
        let member = (self.wm.snap).member_zone(w, &from.name(), &|m| live.contains(&m));
        let own = || crate::snap::zone_of(&zones, win.normal_frame());
        let at = member.or_else(|| grouped.then(own).flatten())?;
        let carried = crate::snap::carried(*zones.get(at)?, sw, tw);
        let (layout, _, zones) = self.wm.snap.active_target(&to.name(), tw, &|m| live.contains(&m));
        crate::snap::zone_of(&zones, carried).map(|z| (layout, z))
    }

    /// Joins the group a drop there joins; a member it swaps with fills the zone `w` left. False
    /// when the zone takes nothing.
    fn key_into_zone(&mut self, out: &Output, w: WindowId, zone: usize, maximized: bool) -> bool {
        let work = self.usable_area(Some(out));
        let live = self.snap_live();
        let landing = (self.wm.snap).key_zone(w, &out.name(), work, zone, maximized, &live);
        let Some(l) = landing else {
            return false;
        };
        if let Some((o, from)) = l.swapped {
            self.snap_to_zone(o, l.zones[from]);
        }
        self.snap_to_zone(w, l.zones[zone]);
        let free = self.free_zones(w, &l.zones);
        self.open_snap_assist(w, free);
        true
    }

    /// Super+Down and the window menu's Restore.
    pub(crate) fn unsnap(&mut self, w: WindowId) {
        self.wm.snap.leave_group(w);
        let Some(prev) = self.win_mut(w).and_then(|x| x.snapped.take()) else {
            return;
        };
        let prev = self.caption_clear(prev);
        let m = &self.config.theme.metrics;
        let Some(chrome) = self.win(w).map(|x| x.chrome()) else {
            return;
        };
        let (cw, ch) =
            FrameGeometry::client_size_for_total(m, prev.width, prev.height, false, chrome);
        if let Some(win) = self.win_mut(w) {
            win.resize_anchor = None;
            win.way = win.restore_ways[2].take();
        }
        self.move_for_ask(w, (prev.x, prev.y), (prev.width, prev.height));
        // The bounds of the restore way's screen, which the passes after send too, not of the one under
        // its centre.
        if self.way_output(w).is_some() {
            self.set_bounds(w);
        }
        let sent = self.request_size_kept(w, cw, ch);
        self.hold_restored(w, sent);
    }

    /// For the snap picker or assist: focused, raised, and restored first when minimized or
    /// maximized.
    pub fn snap_to_zone(&mut self, w: WindowId, zone: Rect) {
        let Some(win) = self.win(w) else {
            return;
        };
        if !win.snappable() {
            return;
        }
        self.cancel_interaction_for(w);
        if self.win(w).is_some_and(|x| x.minimized) {
            self.set_minimized(w, false);
        }
        let Some(win) = self.win(w) else {
            return;
        };
        if win.maximized {
            let saved = win.saved;
            self.set_maximized(w, false);
            // Its frame keeps the maximized size until the client commits.
            if let Some(win) = self.win_mut(w)
                && win.snapped.is_none()
            {
                win.snapped = saved;
                win.restore_ways[2] = win.way.take();
            }
        }
        self.snap_commit(w, zone);
        self.focus_family(w);
    }
}

impl State {
    /// Only one the session keeps in its snap group.
    fn snap_kept(&self, m: WindowId) -> Option<&Window> {
        let win = self.win(m).filter(|x| x.mapped && x.placeable())?;
        (!win.maximized && !win.fullscreen).then_some(win)
    }

    /// The groups to keep for the next login, each with its members by zone. A tab group's is the
    /// tab that shows.
    pub(crate) fn snap_arrangements(
        &self,
    ) -> Vec<(crate::sessionsnap::SavedSnap, Vec<(usize, WindowId)>)> {
        let monitors = self.monitors();
        let monitor = |name: &str| {
            (monitors.iter()).find_map(|(o, id)| (o.name() == name).then(|| id.clone()))
        };
        (self.wm.snap.groups.iter())
            .filter_map(|g| {
                let snap = crate::sessionsnap::SavedSnap {
                    monitor: monitor(&g.output)?,
                    desktop: g.desktop,
                    columns: g.layout.columns,
                    bands: g.layout.bands.clone(),
                    splits: Some(g.splits.clone()),
                };
                let kept = g.members.iter().copied().filter(|&(_, m)| self.snap_kept(m).is_some());
                Some((snap, kept.collect()))
            })
            .collect()
    }

    /// Puts a window that just mapped back into the zone a restored snap group kept for it
    /// (`sessionsnap`), unless a tab group has it or its monitor is gone.
    pub(crate) fn snap_on_map(&mut self, w: WindowId) {
        if self.tabs.groups.group_of(w).is_some() {
            return;
        }
        let app = self.win(w).map(|x| x.session_app()).unwrap_or_default();
        if let Some(r) = self.session.restoring.resnap(w) {
            self.snap_back(w, &app, r);
        }
    }

    /// Window `w` of `app` into the zone `r` of its desktop, joining the members back.
    pub(crate) fn snap_back(&mut self, w: WindowId, app: &str, mut r: crate::sessionsnap::Resnap) {
        let Some(out) = self.output_of_monitor(&r.monitor) else {
            log::info!("session: {app} {w:?} not snapped back, monitor {} is gone", r.monitor.0);
            return;
        };
        if !self.win(w).is_some_and(Window::snappable) {
            return;
        }
        let work = self.usable_area(Some(&out));
        let desktop = self.win(w).map_or(self.desktops.current, |x| x.desktop);
        // A hidden tab is in no snap group.
        for m in &mut r.with {
            *m = self.tabs.groups.shown_of(*m);
        }
        let zones = self.wm.snap.rejoin(w, &out.name(), desktop, work, &r);
        let Some(&zone) = zones.get(r.zone) else {
            return;
        };
        log::info!(
            "session: {app} {w:?} back in zone {} on {}{}",
            r.zone,
            out.name(),
            if r.guessed { ", by order alone" } else { "" }
        );
        self.snap_commit(w, zone);
        let before = r.before.and_then(|f| self.restored_rect(w, &f));
        if before.is_some()
            && let Some(win) = self.win_mut(w)
        {
            win.snapped = before;
            win.restore_ways[2] = None;
        }
    }
}
