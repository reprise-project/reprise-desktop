//! Window snapping on the scene: the drag outline, snap groups and their shared edges, and
//! `snap_to_zone`.
//!
//! The outline is `snapframe`'s four strips on the overlay layer, or under Glass a selection box
//! just under the window being moved; it never takes the pointer and stays out of what glass
//! blurs.

mod groups;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use reprisekit::classic::frame::{Edges, FrameGeometry};
use reprisekit::style::SelectionBox;
use reprisescene::{Input, RectId, TreeId};
use smithay::output::Output;

use crate::compositor::State;
use crate::input::Interaction;
use crate::output::upload_scaled;
use crate::raster::Rect;
use crate::snap::{ActiveLayout, Dir, KeyStep, Recents, Splits, Suggestion, Target, ZoneLayout};
use crate::theme::Metrics;
use crate::window::{Carried, Window, WindowId};

use groups::followed;
use groups::partner_sides;

/// Windows snapped together into one layout on one output. A drag sizing one along a shared
/// edge sizes the others too.
#[derive(Clone, Debug)]
struct Group {
    id: u64,
    output: String,
    desktop: usize,
    layout: ZoneLayout,
    /// Zones as this group's own resizes left them.
    splits: Splits,
    /// (zone, window)
    members: Vec<(usize, WindowId)>,
}

/// `Wm::snap`: the outline, snap groups, per-desktop active layouts and recent arrangements.
#[derive(Default)]
pub struct Snapping {
    tree: Option<TreeId>,
    /// What the outline shows, so an unchanged target is not redrawn on every motion.
    shown: Option<Rect>,
    groups: Vec<Group>,
    next_group: u64,
    /// Active layout per output name and desktop; dropped when no group there is left.
    active: HashMap<(String, usize), ActiveLayout>,
    /// The desktop on screen: whose active layouts count and where a new group forms.
    pub desktop: usize,
    pub recents: Recents,
    partners: Vec<Partner>,
    /// The grouped window a drag sizes: its start frame, dragged sides and last frame given.
    resize: Option<(WindowId, Rect, Edges)>,
    /// The open sides the drag sizes, each with how far it may go: sides no member follows
    /// whose split bounds no other shown member's zone, so moving it keeps the window snapped.
    open: Vec<(Edges, i32)>,
    last: Option<Rect>,
    /// A move's window, group, zone and active layout at its start, for Escape.
    move_undo: Option<MoveUndo>,
}

/// The snap groups windows left and the active layouts those groups held, for
/// [`Snapping::put_back`].
#[derive(Debug, Default)]
pub struct LeftGroups {
    groups: Vec<Group>,
    active: Vec<((String, usize), ActiveLayout)>,
}

/// Where a suggestion's pick puts its windows.
#[derive(Clone, Debug, PartialEq)]
pub struct SuggestionPick {
    pub zones: Vec<Rect>,
    pub members: Vec<(WindowId, Rect)>,
}

/// Where a Super and arrow step puts its window.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyLanding {
    pub zones: Vec<Rect>,
    pub swapped: Option<(WindowId, usize)>,
}

#[derive(Clone, Debug)]
struct MoveUndo {
    window: WindowId,
    group: Group,
    zone: usize,
    active: Option<ActiveLayout>,
}

/// A window sized along with the one a drag sizes.
#[derive(Clone, Copy, Debug)]
struct Partner {
    window: WindowId,
    /// The dragged window's side whose line it rides, and its own side on that line.
    side: Edges,
    edge: Edges,
    start: Rect,
}

/// A size that moved its window: the splits (vertical, from, to) its followed and open sides
/// moved, and whether any other side moved too, which took the window off its zone.
#[derive(Debug, PartialEq)]
struct SizeEnd {
    window: WindowId,
    start: Rect,
    moves: Vec<(bool, i32, i32)>,
    off_zone: bool,
}

/// `o` as a drag keeps it in `Interaction::Move` (which is `Copy`): a hash of its name, so a
/// change of its box mid-drag leaves it the same output.
fn output_key(o: &Output) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    o.name().hash(&mut h);
    h.finish()
}

/// A window's tiled sides: its zone's in a snap group (`sides`), none maximized or fullscreen.
fn tiled(maximized: bool, fullscreen: bool, sides: Option<Edges>) -> Edges {
    match maximized || fullscreen {
        true => Edges::NONE,
        false => sides.unwrap_or(Edges::NONE),
    }
}

/// The client size that makes `win`'s frame the size of `r`, within the client's limits.
fn client_for(m: &Metrics, win: &Window, r: Rect) -> (i32, i32) {
    let client = FrameGeometry::client_size_for_total(m, r.width, r.height, false, win.chrome());
    crate::snap::commit_size(client, win.size_limits())
}

/// Five rects under `tree` for [`place_selection_box`], disabled until placed.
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

/// Show `b` over `r` in `nodes`: the translucent fill and four 1 px lines; unneeded nodes are
/// disabled.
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
    /// Outline `target`, or clear for None. Runs on every settled motion; an unchanged target
    /// costs nothing.
    fn show_snap_outline(&mut self, target: Option<Rect>) {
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

    /// A filled selection box would tint the window being moved: it goes just under that
    /// window. The strips stay on the overlay layer, over it.
    fn put_preview_under_moved(&mut self) {
        let (Some(preview), Interaction::Move { window, .. }) =
            (self.wm.snap.tree, &self.interaction)
        else {
            return;
        };
        if reprisekit::look::widgets::selection_box(&self.config.theme.look).is_none() {
            return;
        }
        let Some(win) = self.win(*window).map(|x| x.tree) else {
            return;
        };
        let Some(parent) = self.scene.parent(win) else {
            return;
        };
        self.scene.reparent(preview, parent);
        self.scene.place_below(preview, win);
    }

    /// A tree on the overlay layer at `r` holding the outline `band` px wide, or the selection
    /// box. None for an empty `r`; the caller destroys it.
    pub(crate) fn outline_tree(&mut self, r: Rect, band: i32) -> Option<TreeId> {
        if r.width <= 0 || r.height <= 0 {
            return None;
        }
        let tree = self.scene.tree_create(self.layers.overlay);
        crate::glass::leave_out(&mut self.scene, tree);
        self.scene.set_position(tree, r.x, r.y);
        if let Some(b) = reprisekit::look::widgets::selection_box(&self.config.theme.look) {
            let nodes = selection_box_nodes(&mut self.scene, tree);
            place_selection_box(
                &mut self.scene,
                &nodes,
                b,
                Rect::new(0, 0, r.width, r.height),
            );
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

    /// Fill `target` with `w`, rolled down: the client size that makes the frame the zone's size,
    /// within the client's limits.
    pub(crate) fn snap_commit(&mut self, w: WindowId, target: Rect) {
        self.set_shaded(w, false);
        self.snap_place(w, target);
    }

    /// [`State::snap_commit`] leaving a rolled-up window rolled up.
    pub(crate) fn snap_place(&mut self, w: WindowId, target: Rect) {
        let Some(win) = self.win(w) else {
            return;
        };
        let m = &self.config.theme.metrics;
        let (mx, my) = (target.x + target.width / 2, target.y + target.height / 2);
        let out = self.output_at(f64::from(mx), f64::from(my));
        let work = self.usable_area(out.as_ref());
        let room = work.width > 0 && work.height > 0;
        let (zw, zh) = FrameGeometry::client_size_for_total(
            m,
            target.width,
            target.height,
            false,
            win.chrome(),
        );
        // The bounds go out with this ask: a minimum declared under larger ones stops at them.
        let most = room.then(|| crate::window::area_client(m, work, win.chrome()));
        let limits = most.map_or(win.size_limits(), |most| win.limits_within(most));
        let (cw, ch) = crate::snap::commit_size((zw, zh), limits);
        // A minimum size past the zone's sticks out of it, but stays inside the work area.
        let size = (
            target.width + (cw - zw).max(0),
            target.height + (ch - zh).max(0),
        );
        let (x, y) = match room {
            true => crate::window::keep_inside((target.x, target.y), size, work),
            false => (target.x, target.y),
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
            win.carried = None;
            win.zone = zone;
            win.bare_restore = false;
            if win.snapped.is_none() {
                win.snapped = Some(frame);
                win.restore_ways[2] = win.way.take();
            }
        }
        self.move_for_ask(w, (x, y), size);
        // An anchor left from a drag-resize would move the window off the zone on commit.
        if let Some(win) = self.win_mut(w) {
            win.resize_anchor = None;
        }
        // Same configure as the size, so a client that rounds to a grid takes the zone's size
        // exactly.
        self.set_tiled(w, self.tiled_sides(w));
        self.request_size_within(w, (cw, ch), most);
    }

    /// Set the tiled states of `sides` in `w`'s pending xdg configure and clear the rest;
    /// whether they changed.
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

    /// `w`'s tiled sides: those of its zone on the work area's edge or against a shown member of
    /// its group. A client draws no resize border on a tiled side.
    pub(crate) fn tiled_sides(&self, w: WindowId) -> Edges {
        let Some(win) = self.win(w) else {
            return Edges::NONE;
        };
        tiled(
            win.maximized,
            win.fullscreen,
            self.wm.snap.tiled_sides(w, &|m| self.tiles_beside(m)),
        )
    }

    /// Whether a member `m` of a group tiles the sides of its members facing it. A group's
    /// members share its desktop, so a desktop switch leaves their sides alone.
    fn tiles_beside(&self, m: WindowId) -> bool {
        self.win(m)
            .is_some_and(|x| x.mapped && !x.minimized && !x.shaded && !x.maximized && !x.fullscreen)
    }

    /// Each window's tiled sides, and the pointer input its surface takes on them, follow its
    /// zone and its group's shown members. Runs with `settle_moves`.
    pub(crate) fn sync_tiled(&mut self) {
        let want: Vec<(WindowId, Edges)> = (self.windows.iter())
            .filter(|x| x.xdg().is_some())
            .map(|x| (x.id, self.tiled_sides(x.id)))
            .collect();
        for (w, sides) in want {
            if self.set_tiled(w, sides) {
                self.send_configure(w);
            }
            if let Some(win) = self.win(w) {
                let (surface, input) = (win.surface, win.surface_input(sides));
                self.scene.set_input(surface, input);
            }
        }
    }

    /// A drag starts sizing `w` along `edges` from `start`: windows of its group with a side on
    /// a dragged side's line come along.
    pub(crate) fn begin_group_resize(&mut self, w: WindowId, edges: Edges, start: Rect) {
        self.end_group_resize();
        self.widen_group_resize(w, edges, start);
    }

    /// A keyboard size of `w` that began at `start` now sizes `edges`: the sides it picks one
    /// by one bring their followers along, as a drag's do.
    pub(crate) fn widen_group_resize(&mut self, w: WindowId, edges: Edges, start: Rect) {
        let had = (self.wm.snap.resize)
            .filter(|r| r.0 == w)
            .map_or(Edges::NONE, |r| r.2);
        // Tracked for an ungrouped window too: `end_group_resize` sees whether it left its zone.
        self.wm.snap.resize = Some((w, start, edges));
        let Some(g) = self.wm.snap.group_of(w) else {
            return;
        };
        let mut others: Vec<(WindowId, Rect)> = Vec::new();
        for win in &self.windows {
            let free = win.mapped && !win.minimized && !win.maximized && !win.fullscreen;
            if win.id == w || !free || self.wm.snap.group_of(win.id) != Some(g) {
                continue;
            }
            if !self.on_current_desktop(win.id) {
                continue;
            }
            others.push((win.id, win.frame_rect()));
        }
        let frames: Vec<Rect> = others.iter().map(|o| o.1).collect();
        let mut partners = Vec::new();
        for side in crate::snap::sides(edges).filter(|&s| !had.contains(s)) {
            for (i, edge) in crate::snap::line_followers(start, side, &frames) {
                partners.push(Partner {
                    window: others[i].0,
                    side,
                    edge,
                    start: others[i].1,
                });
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

    /// `r`, the drag's frame for its window, held back so followers keep their smallest size.
    pub(crate) fn hold_for_partners(&self, mut r: Rect) -> Rect {
        for p in &self.wm.snap.partners {
            let Some(win) = self.win(p.window) else {
                continue;
            };
            let limits = win.size_limits();
            let pad = (
                win.geom.total.0 - win.geom.client.width,
                win.geom.total.1 - win.geom.client.height,
            );
            let min = (limits.min.0 + pad.0, limits.min.1 + pad.1);
            r = crate::snap::hold_for(r, p.side, p.start, p.edge, min);
        }
        // An open side stops at its wall only while the size keeps the window snapped.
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

    /// How far `w`'s open side `side` may go from `start`: each zone past it keeps
    /// [`crate::snap::OPEN_ZONE_MIN`] and its hidden members' smallest frame. None if not open.
    fn open_wall(&self, w: WindowId, side: Edges, start: Rect) -> Option<i32> {
        let line = crate::snap::side_at(start, side);
        let past = (self.wm.snap).open_past(w, side, line, &|m| self.tiles_beside(m))?;
        let vertical = side == Edges::LEFT || side == Edges::RIGHT;
        let floor = |members: &[WindowId]| {
            (members.iter().filter_map(|&m| self.win(m)))
                .map(|win| {
                    let min = win.size_limits().min;
                    let pad = (
                        win.geom.total.0 - win.geom.client.width,
                        win.geom.total.1 - win.geom.client.height,
                    );
                    if vertical {
                        min.0 + pad.0
                    } else {
                        min.1 + pad.1
                    }
                })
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
        Some(if far {
            lines.min()?.max(line)
        } else {
            lines.max()?.min(line)
        })
    }

    /// Move each follower's sides onto `r`; left and top sides are placed once the client's size
    /// lands.
    pub(crate) fn drag_partners(&mut self, r: Rect) {
        self.wm.snap.last = Some(r);
        for (window, start, sides) in partner_sides(&self.wm.snap.partners) {
            let (next, edges) = followed(start, &sides, r);
            let Some(win) = self.win(window) else {
                continue;
            };
            let (cw, ch) = client_for(&self.config.theme.metrics, win, next);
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

    /// Escape on a keyboard size: the followers go back to where they started, and the group's
    /// zones stay.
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
            self.move_to(window, start.x, start.y);
            self.request_size(window, cw, ch);
            self.settle_anchor(window, false);
        }
    }

    /// The size ended: the group's zones take the splits its followed or open sides moved; any
    /// other moved side takes the window out of its group, with no size from before the snap or
    /// from before a Cascade or Tile.
    pub(crate) fn end_group_resize(&mut self) {
        let (followers, end) = self.wm.snap.end_resize();
        for &w in &followers {
            self.set_resizing(w, false);
        }
        if let Some(end) = end {
            if let Some(out) = self.output_for_frame(end.start) {
                let work = self.usable_area(Some(&out));
                self.wm.snap.move_splits(end.window, work, &end.moves);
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

    /// After a settled motion: the snap bar follows the pointer, and the bar tile or drop under
    /// it becomes the release's.
    pub fn track_snap(&mut self, w: WindowId) {
        let pos = self.pointer_location();
        let Interaction::Move {
            mut armed,
            start,
            grabbed,
            ..
        } = self.interaction
        else {
            return;
        };
        // Over a bar tile the tile's zone is outlined, and nothing drops.
        let hot = crate::snapbarview::motion(self, w, pos.x, pos.y);
        let out = self.output_exactly_at(pos.x, pos.y);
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

    /// The drop and outline rect a release of `w` at (`cx`, `cy`) makes; None unless drag
    /// snapping is on and `w` is snappable.
    fn move_target(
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
        let out = self.output_exactly_at(cx, cy)?;
        let work = self.usable_area(Some(&out));
        if work.width <= 0 || work.height <= 0 {
            return None;
        }
        let (x, y) = (cx.floor() as i32, cy.floor() as i32);
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        let shift = (self.seat.get_keyboard()).is_some_and(|k| k.modifier_state().shift);
        let outputs: Vec<Rect> = (self.scene.outputs().iter())
            .map(|o| self.layout_box(Some(o)))
            .collect();
        let outer = crate::snap::outer_sides(self.layout_box(Some(&out)), &outputs, x, y);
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

    /// The release of a move: the snap bar's lit tile, else the drop, else, for a title-bar drag
    /// (`caption_drag`), the title bar kept in the usable area. A restore afterwards goes to
    /// `restore`, or, when the drop took the window to another output, to its size at the drop's
    /// place on that output ([`crate::snap::dropped`]).
    pub fn end_move(
        &mut self,
        w: WindowId,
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
            self.release_on(w, d);
        } else {
            self.fit_on_landing(w, restore, at);
            if caption_drag {
                self.keep_caption_in_work_area(w);
            }
            return;
        }
        let restore = self.restore_on_landing(restore, at);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if win.maximized {
            win.saved = Some(restore);
        } else if win.snapped.is_some() {
            win.snapped = Some(restore);
        }
    }

    /// Where a window maximized or snapped by a drop with its frame at `at` restores to instead
    /// of `restore`: `restore` while most of it lies on the output under the pointer, which the
    /// drop filled, else `restore`'s size at `at`, cut to and kept inside that output's usable area.
    fn restore_on_landing(&self, restore: Rect, at: Rect) -> Rect {
        let p = self.pointer_location();
        let to = self.output_exactly_at(p.x, p.y);
        let Some(tw) = to.and_then(|to| self.landing_area(restore, &to)) else {
            return restore;
        };
        crate::snap::dropped(Rect::new(at.x, at.y, restore.width, restore.height), tw)
    }

    /// A resizable window let go with most of its frame `at` on another output than its restore
    /// rect `restore`, and at `restore`'s size larger than that output's usable area, takes the
    /// size [`crate::snap::dropped`] gives it there, held where the pointer held it and kept
    /// inside the area. `restore`'s size counts: a client may already have shrunk to the new
    /// output's bounds on the way.
    fn fit_on_landing(&mut self, w: WindowId, restore: Rect, at: Rect) {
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
        let p = self.pointer_location();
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

    /// `to`'s usable area when most of `start` lies on another output, or on none; None when it
    /// lies mostly on `to` or `to` has no area.
    fn landing_area(&self, start: Rect, to: &Output) -> Option<Rect> {
        if self.output_most_over(start).as_ref() == Some(to) {
            return None;
        }
        let tw = self.usable_area(Some(to));
        (tw.width > 0 && tw.height > 0).then_some(tw)
    }

    /// The output whose box holds the largest share of `r`, a copy never; None when `r` lies on
    /// none.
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

    /// The output a frame `r` is on: the one under its centre, else the one most over it, else
    /// [`State::output_at`]'s fallback.
    pub(crate) fn output_for_frame(&self, r: Rect) -> Option<Output> {
        let (cx, cy) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        match self.output_exactly_at(cx, cy) {
            Some(_) => self.output_at(cx, cy),
            None => self.output_most_over(r).or_else(|| self.output_at(cx, cy)),
        }
    }

    /// A window let go with its top above the usable area of the output under the pointer comes
    /// down to the area's top, unless the window's top row lies in an output above's usable area
    /// for two caption heights or its whole width, enough to grab it there. The top is the frame's
    /// as it shows ([`Window::shown_frame`]).
    fn keep_caption_in_work_area(&mut self, w: WindowId) {
        let p = self.pointer_location();
        let Some(out) = self.output_exactly_at(p.x, p.y) else {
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
            && (self.scene.outputs().iter()).any(|o| o != &out && held(o));
        if r.y < work.y && !on_another {
            self.move_to(w, f.x, f.y + work.y - r.y);
        }
    }

    /// Let go of `w` on `target`: maximize, a quarter (becomes the active layout) or a zone of
    /// the active layout.
    fn release_on(&mut self, w: WindowId, target: Target) {
        let p = self.pointer_location();
        let Some(out) = self.output_exactly_at(p.x, p.y) else {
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
            // A corner drop into quarters already there, picked or not, leaves their origin.
            let made = matches!(target, Target::Corner { .. })
                && !(self.wm.snap).holds(&out.name(), &layout, &live);
            self.apply_layout(&out, layout, explicit, w, zone);
            if made {
                self.wm.snap.set_by_corner(&out.name(), true);
            }
        }
    }

    /// The edge band's drop at (`x`, `y`) in the active layout, as a drag would find it there,
    /// with its output's [`output_key`].
    pub(crate) fn band_drop(&self, x: f64, y: f64) -> Option<(u64, Target)> {
        let out = self.output_exactly_at(x, y)?;
        let work = self.usable_area(Some(&out));
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        let outputs: Vec<Rect> = (self.scene.outputs().iter())
            .map(|o| self.layout_box(Some(o)))
            .collect();
        let outer = crate::snap::outer_sides(self.layout_box(Some(&out)), &outputs, x, y);
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        let band = self.config.window_snapping.distance;
        let drop = (self.wm.snap).band_drop(&out.name(), work, band, outer, x, y, &live)?;
        Some((output_key(&out), drop))
    }

    pub(crate) fn output_exactly_at(&self, x: f64, y: f64) -> Option<Output> {
        self.scene
            .outputs()
            .iter()
            .find(|o| reprisescene::output_rect(o).is_some_and(|r| r.to_f64().contains((x, y))))
            .cloned()
    }

    /// `out`'s active zones over its usable area and whether a pick set them.
    fn active_zones(&self, out: &Output) -> (Vec<Rect>, bool) {
        let work = self.usable_area(Some(out));
        let live = self.snap_live();
        let live = |m| live.contains(&m);
        let (_, explicit, zones) = self.wm.snap.active_target(&out.name(), work, &live);
        (zones, explicit)
    }

    /// Snap `w` into zone `zone` of `layout` on `out`, join or start its group, and offer the
    /// group's free zones to other windows (snap assist).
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
        let Some(zones) = (self.wm.snap).apply(w, &name, layout, explicit, true, work, zone, |m| {
            live.contains(&m)
        }) else {
            return;
        };
        self.snap_to_zone(w, zones[zone]);
        let free = self.free_zones(w, &zones);
        self.open_snap_assist(w, free);
    }

    /// Snap `w` into zone `zone` of suggestion `s` on `out` and bring its other snappable
    /// members back into their zones in one group.
    pub fn apply_suggestion(&mut self, out: &Output, s: &Suggestion, w: WindowId, zone: usize) {
        let work = self.usable_area(Some(out));
        let live = self.snap_live();
        // One that cannot fill the zone neither joins nor claims it.
        let fills =
            |m: WindowId| self.win(m).is_some_and(|x| x.snappable()) && self.on_current_desktop(m);
        let fills: Vec<WindowId> = (s.filled.iter())
            .map(|f| f.1)
            .filter(|&m| fills(m))
            .collect();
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

    /// The zones of `w`'s group that snap assist offers: held by no member on screen, and with
    /// no other snapped window on screen lying on them ([`crate::snap::zone_taken`]).
    fn free_zones(&self, w: WindowId, zones: &[Rect]) -> Vec<(usize, Rect)> {
        let live = self.snap_live();
        let free = self
            .wm
            .snap
            .free_zones(w, zones.len(), |m| live.contains(&m));
        // The group's own members count by zone: a frame just snapped may not have its size yet.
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

    pub(crate) fn snap_live(&self) -> Vec<WindowId> {
        (self.windows.iter())
            .filter(|x| x.mapped && !x.minimized && self.on_current_desktop(x.id))
            .map(|x| x.id)
            .collect()
    }

    /// After a usable area may have moved: grouped windows on outputs whose area changed refill
    /// their zones, and a snapped window outside any group keeps its share of its output's.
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
            // The carry keeps reading the zone as first asked; `at` is where this place put it.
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

    /// Super and an arrow: the bind window (`bind_window`) steps across the active layout, on to
    /// the next output, then maximized; Down goes back to its pre-snap size, then minimizes.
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
        // Ahead of the snap checks: a fixed-size window minimizes too, as by its title bar.
        let restored =
            !win.maximized && win.snapped.is_none() && self.wm.snap.group_of(w).is_none();
        if dir == Dir::Down && restored {
            if crate::snap::down_minimizes(win.snap_traits()) {
                self.cancel_interaction_for(w);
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
        // A maximized window's frame keeps the maximized size until the client commits.
        let r = if maximized {
            win.saved.unwrap_or(win.frame_rect())
        } else {
            win.frame_rect()
        };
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
        // The group says which zone it is in; the frame only for a window in no group there.
        let live = self.snap_live();
        let member = (self.wm.snap).member_zone(w, &out.name(), &|m| live.contains(&m));
        let at = member.or_else(|| grouped.then(|| crate::snap::zone_of(&zones, r)).flatten());
        // From outside a zone, Super+Left and Right take a side of the screen, as on an empty
        // desktop: over quarters a corner drop made, that is a half, joining a halves group there.
        let side = matches!(dir, Dir::Left | Dir::Right) && (at.is_none() || maximized);
        let alive = |m| live.contains(&m);
        if side && self.wm.snap.by_corner(&out.name(), &alive) {
            let halves = crate::snap::ActiveLayout::default_for(work).layout;
            self.wm.snap.reactivate(&out.name(), &halves, &alive);
            let zones = (self.wm.snap)
                .landing(&out.name(), &halves, true, work, &alive)
                .1;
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
                let outs = self.scene.outputs().to_vec();
                let boxes: Vec<Rect> = outs.iter().map(|o| self.layout_box(Some(o))).collect();
                let Some(next) = crate::snap::beside(b, &boxes, dir == Dir::Right, r, cy)
                    .map(|i| outs[i].clone())
                else {
                    return;
                };
                let nwork = self.usable_area(Some(&next));
                let (nzones, _) = self.active_zones(&next);
                if let Some(i) = crate::snap::edge_zone(nwork, &nzones, dir == Dir::Right, cy) {
                    // The rect Super+Down restores goes along from the screen it left, as a
                    // carry to another screen takes it.
                    if self.key_into_zone(&next, w, i, maximized)
                        && let Some(win) = self.win_mut(w)
                        && let Some(r) = win.snapped
                        && b.contains(r.x + r.width / 2, r.y + r.height / 2)
                    {
                        win.snapped = Some(crate::snap::carried_frame(r, work, nwork));
                    }
                }
            }
            KeyStep::Maximize => {
                // The pre-snap rect survives the maximize.
                let kept = self.win(w).and_then(|x| x.snapped);
                self.set_maximized(w, true);
                if let Some(win) = self.win_mut(w)
                    && win.maximized
                {
                    win.snapped = kept;
                }
            }
            KeyStep::Unmaximize => {
                let kept = self.win(w).and_then(|x| x.snapped);
                self.set_maximized(w, false);
                if let Some(win) = self.win_mut(w) {
                    win.snapped = kept;
                }
            }
            KeyStep::Unsnap => self.unsnap(w),
            KeyStep::Minimize
                if self
                    .win(w)
                    .is_some_and(|x| crate::snap::down_minimizes(x.snap_traits())) =>
            {
                self.set_minimized(w, true)
            }
            KeyStep::Minimize | KeyStep::Nothing => {}
        }
    }

    /// The outputs a window can be carried to: shown on the desk, neither mirroring another nor
    /// empty.
    pub(crate) fn carry_outputs(&self) -> Vec<Output> {
        (self.scene.outputs().iter())
            .filter(|o| reprisescene::copied(o).is_none() && crate::console::on_desk(self, o))
            .filter(|o| self.layout_box(Some(o)).width > 0)
            .cloned()
            .collect()
    }

    /// Carry the bind's window to the output on side `dir` of its own
    /// ([`crate::snap::output_toward`], [`State::move_to_output`]).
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

    /// Carry window `w` to output `to`, fullscreen, maximized, snapped (with no snap assist) or as
    /// it was, at its size where that fits ([`crate::snap::carried_frame`]). A fullscreen
    /// window's normal and maximized frames go with it, so leaving fullscreen lands on `to`.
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
        let Some(win) = self.win(w) else {
            return;
        };
        let carry = |r: Rect| crate::snap::carried_frame(r, sw, tw);
        let snapped = win.snapped.map(carry);
        if win.fullscreen {
            let (saved, normal) = (win.saved.map(carry), win.saved_fullscreen.map(carry));
            let b = self.layout_box(Some(&to));
            // The group stays on the output it left.
            self.wm.snap.leave_group(w);
            if let Some(win) = self.win_mut(w) {
                (win.saved, win.saved_fullscreen, win.fullscreen_from) = (saved, normal, None);
                (win.x, win.y) = (b.x, b.y);
            }
            self.fit_maximized(w);
            return;
        }
        if win.maximized {
            let saved = win.saved.map(carry);
            // Its snap goes along as a restore rect; the group stays on the output it left.
            self.wm.snap.leave_group(w);
            if let Some(win) = self.win_mut(w) {
                win.saved = saved;
                win.snapped = snapped;
                (win.x, win.y) = (tw.x, tw.y);
            }
            self.fit_maximized(w);
            return;
        }
        let r = win.frame_rect();
        if let Some(zone) = self.carried_zone(w, &from, &to, r) {
            let live = self.snap_live();
            let landing =
                (self.wm.snap).key_zone(w, &to.name(), tw, zone, false, |m| live.contains(&m));
            if let Some(l) = landing {
                self.snap_to_zone(w, l.zones[zone]);
                if let Some(win) = self.win_mut(w) {
                    win.snapped = snapped;
                }
                return;
            }
        }
        self.wm.snap.leave_group(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.snapped = snapped;
        let keep = !win.is_resizable() || win.shaded;
        let chrome = win.chrome();
        let back = (win.carried.as_ref())
            .filter(|k| k.from == to.name() && k.area == tw && k.to == (r.x, r.y))
            .map(|k| Rect::new(tw.x + k.was.x, tw.y + k.was.y, k.was.width, k.was.height));
        let mut n = carry(r);
        if keep {
            n = crate::snap::carried(Rect::new(n.x, n.y, r.width, r.height), tw, tw);
        }
        let n = back.unwrap_or(n);
        win.carried = Some(Carried {
            from: from.name(),
            area: sw,
            was: Rect::new(r.x - sw.x, r.y - sw.y, r.width, r.height),
            to: (n.x, n.y),
        });
        let resized = (n.width, n.height) != (r.width, r.height);
        match resized {
            true => self.move_for_ask(w, (n.x, n.y), (n.width, n.height)),
            false => self.move_to(w, n.x, n.y),
        }
        if resized {
            let m = &self.config.theme.metrics;
            let (cw, ch) =
                FrameGeometry::client_size_for_total(m, n.width, n.height, false, chrome);
            let most = crate::window::area_client(m, tw, chrome);
            if let Some(win) = self.win_mut(w) {
                win.resize_anchor = None;
            }
            let sent = self.request_size_within(w, (cw, ch), Some(most));
            let (dw, dh) = (sent.0 - cw, sent.1 - ch);
            let frame = Rect::new(n.x, n.y, n.width + dw, n.height + dh);
            self.way_at(w, frame, sent);
        }
    }

    /// The zone of `to`'s active layout that snapped window `w`'s zone on `from` carries to: the
    /// one holding most of the carried zone. None for a window in no zone.
    fn carried_zone(&self, w: WindowId, from: &Output, to: &Output, r: Rect) -> Option<usize> {
        let win = self.win(w)?;
        let grouped = win.snapped.is_some() || self.wm.snap.group_of(w).is_some();
        let (zones, _) = self.active_zones(from);
        let live = self.snap_live();
        let member = (self.wm.snap).member_zone(w, &from.name(), &|m| live.contains(&m));
        let at = member.or_else(|| grouped.then(|| crate::snap::zone_of(&zones, r)).flatten())?;
        let (sw, tw) = (self.usable_area(Some(from)), self.usable_area(Some(to)));
        let carried = crate::snap::carried(*zones.get(at)?, sw, tw);
        crate::snap::zone_of(&self.active_zones(to).0, carried)
    }

    /// `w` into zone `zone` of `out`'s active layout, in the group a drop there joins; a member
    /// it swaps with fills the zone `w` left. Zones the group leaves free get snap assist. False
    /// when the zone takes nothing.
    fn key_into_zone(&mut self, out: &Output, w: WindowId, zone: usize, maximized: bool) -> bool {
        let work = self.usable_area(Some(out));
        let live = self.snap_live();
        let landing =
            (self.wm.snap).key_zone(w, &out.name(), work, zone, maximized, |m| live.contains(&m));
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

    /// Give snapped `w` back its rect from before the snap: Super+Down and the window menu's Restore.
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
        // The restore way's screen, which the passes after send, over the one under its centre.
        if self.way_output(w).is_some() {
            self.set_bounds(w);
        }
        let sent = self.request_size_kept(w, cw, ch);
        self.hold_restored(w, sent);
    }

    /// Fill `zone` with `w` from the snap picker or assist, focused and raised; minimized or
    /// maximized windows are restored first.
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
        // A maximized window's frame keeps the maximized size until the client commits.
        let before = win.snapped.or(if win.maximized { win.saved } else { None });
        // A pre-snap rect kept through a maximize keeps its way too: the unmaximize hands the
        // maximize's way to the snap, which would put the restore back where the maximize began.
        let way = win.snapped.is_some().then(|| win.restore_ways[2].clone());
        if win.maximized {
            self.set_maximized(w, false);
        }
        self.snap_commit(w, zone);
        if let Some(b) = before
            && let Some(win) = self.win_mut(w)
        {
            win.snapped = Some(b);
            if let Some(way) = way {
                win.restore_ways[2] = way;
            }
        }
        self.focus_family(w);
    }
}

impl State {
    /// Snapped window `m` as the session keeps it in its snap group: mapped, placeable, in no
    /// tab group, neither maximized nor full screen.
    fn snap_kept(&self, m: WindowId) -> Option<&Window> {
        let win = self.win(m).filter(|x| x.mapped && x.placeable())?;
        let grouped = self.tabs.groups.group_of(m).is_some();
        (!grouped && !win.maximized && !win.fullscreen).then_some(win)
    }

    /// The windows `snap_arrangements` keeps.
    pub(crate) fn snap_kept_windows(&self) -> std::collections::HashSet<WindowId> {
        (self.wm.snap.arrangements())
            .flat_map(|(.., members)| members.iter().map(|&(_, m)| m))
            .filter(|&m| self.snap_kept(m).is_some())
            .collect()
    }

    /// The snap groups to keep for the next login, by monitor id, with only the members `saving`
    /// keeps; windows in a tab group are left to the tab group's own restore, and a maximized or
    /// full-screen member comes back so.
    pub(crate) fn snap_arrangements(
        &self,
        saving: impl Fn(WindowId) -> bool,
    ) -> Vec<crate::sessionsnap::SavedSnap> {
        let monitors = self.monitors();
        let monitor = |name: &str| {
            (monitors.iter()).find_map(|(o, id)| (o.name() == name).then(|| id.clone()))
        };
        (self.wm.snap.arrangements())
            .filter_map(|(output, desktop, layout, members)| {
                let members = (members.iter())
                    .filter_map(|&(zone, m)| {
                        let win = self.snap_kept(m).filter(|_| saving(m))?;
                        Some(crate::sessionsnap::SavedZone {
                            zone,
                            app: win.app(),
                            mark: self.session.mark(&win.title()),
                        })
                    })
                    .collect();
                Some(crate::sessionsnap::SavedSnap {
                    monitor: monitor(output)?,
                    desktop,
                    columns: layout.columns,
                    bands: layout.bands.clone(),
                    members,
                })
            })
            .collect()
    }

    /// A window that just mapped and is in no tab group, nor waiting in a restored one's slot,
    /// goes back into the zone a restored session's snap group kept for it (`sessionsnap`), when
    /// its monitor is still there.
    pub(crate) fn snap_on_map(&mut self, w: WindowId) {
        if self.tabs.groups.group_of(w).is_some() || self.session.regrouping.holds(w) {
            return;
        }
        let Some((app, title)) = self.win(w).map(|x| (x.session_app(), x.title())) else {
            return;
        };
        let now = std::time::Instant::now();
        let mark = self.session.mark(&title);
        let Some(r) = self.session.resnapping.claim(&app, mark, w, now) else {
            return;
        };
        let Some(out) = self.output_of_monitor(&r.monitor) else {
            log::info!(
                "session: {app} {title:?} not snapped back, monitor {} is gone",
                r.monitor.0
            );
            return;
        };
        if !self.win(w).is_some_and(Window::snappable) {
            return;
        }
        let work = self.usable_area(Some(&out));
        let desktop = self.win(w).map_or(self.desktops.current, |x| x.desktop);
        let zones = (self.wm.snap).rejoin(w, &out.name(), desktop, &r.layout, work, r.zone, r.with);
        let Some(&zone) = zones.get(r.zone) else {
            return;
        };
        log::info!(
            "session: {app} {title:?} back in zone {} on {} (matched by {:?})",
            r.zone,
            out.name(),
            r.matched
        );
        self.snap_commit(w, zone);
    }
}
