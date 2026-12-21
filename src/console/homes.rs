//! Lock mode's window moves: as it begins, each window keeps its place on the computer's own
//! outputs as its [`Home`] and goes to a Remote output; as it ends, each goes back.

use reprisekit::classic::frame::FrameGeometry;
use smithay::output::Output;

use crate::compositor::State;
use crate::raster::Rect;
use crate::virtualout::{is_remote, remote_outputs};
use crate::window::way::{RESTORES, Taken, Way};
use crate::window::{Window, WindowId, keep_inside};

/// A rect as fractions of an area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RelRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl RelRect {
    pub fn of(r: Rect, area: Rect) -> RelRect {
        let (aw, ah) = (f64::from(area.width.max(1)), f64::from(area.height.max(1)));
        RelRect {
            x: f64::from(r.x - area.x) / aw,
            y: f64::from(r.y - area.y) / ah,
            w: f64::from(r.width) / aw,
            h: f64::from(r.height) / ah,
        }
    }

    pub fn at(self, area: Rect) -> Rect {
        let (aw, ah) = (f64::from(area.width), f64::from(area.height));
        Rect::new(
            area.x + (self.x * aw).round() as i32,
            area.y + (self.y * ah).round() as i32,
            (self.w * aw).round() as i32,
            (self.h * ah).round() as i32,
        )
    }
}

/// How a window fills its place. A window takes its home's frame back only in the same fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Normal,
    /// In a zone outside any snap group.
    Snapped,
    /// Its snap group sets its zone.
    Grouped,
    Maximized,
    Fullscreen,
}

/// Where a window was on the computer's own outputs as lock mode began.
#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    /// The monitor id (`outputlayouts::monitor_ids`) of the output under its frame's centre.
    pub monitor: String,
    /// That output's connector, for when the id changed (a twin monitor came or went).
    pub connector: String,
    /// Its frame, as fractions of that output's work area; so are the other rects.
    pub rel: RelRect,
    pub fit: Fit,
    pub saved_rel: Option<RelRect>,
    pub saved_fullscreen_rel: Option<RelRect>,
    /// The frame it unsnaps to.
    pub snapped_rel: Option<RelRect>,
}

/// Lock mode placed the Remote outputs: each window keeps its home and takes its relative place on
/// the client screen it left last, else its paired one ([`console_outputs`]), else the primary.
pub fn send_all(state: &mut State) {
    if !crate::console::remote_side(state) {
        return;
    }
    let held = std::mem::take(&mut state.console.held);
    let left = std::mem::take(&mut state.console.left);
    let remotes = remote_outputs(state);
    let Some(primary) = remotes.first().cloned() else {
        return;
    };
    let screen = |w: WindowId, paired: Option<usize>| {
        let i = (left.iter().find(|(l, _)| *l == w)).map(|(_, i)| *i);
        (i.or(paired).and_then(|i| remotes.get(i)))
            .unwrap_or(&primary)
            .clone()
    };
    let outs = console_outputs(state);
    let ids = crate::outputlayouts::monitor_ids(&outs.iter().collect::<Vec<_>>());
    for w in movable(state) {
        if let Some(h) = held.iter().find(|h| h.w == w) {
            if let Some(win) = state.win_mut(w) {
                win.home = h.home.clone();
            }
            carry(state, w, h.from, &screen(w, None), None);
            continue;
        }
        let Some(i) = under(state, w, &outs) else {
            continue;
        };
        let from = state.usable_area(Some(&outs[i]));
        let home = home_of(state, w, (&ids[i], &outs[i].name()), from);
        if let Some(win) = state.win_mut(w) {
            win.home = home;
        }
        withdraw_ask(state, w);
        carry(state, w, from, &screen(w, Some(i)), None);
    }
}

/// A normal window's unanswered size ask, which its home keeps ([`home_of`]), goes: the window
/// reaches the client screen at the size it has, and the end's ask for its home size is new.
fn withdraw_ask(state: &mut State, w: WindowId) {
    let Some(win) = state.win(w) else {
        return;
    };
    let own = (win.client_w, win.client_h);
    if win.asked_client() != own && fit_of(state, w) == Some(Fit::Normal) {
        state.request_size_kept(w, own.0, own.1);
    }
}

/// A window lock mode brought back: its Remote output's work area and its [`Home`].
pub struct Held {
    w: WindowId,
    from: Rect,
    home: Option<Home>,
}

/// Lock mode ends, before the Remote outputs go: each window goes home, else to the console
/// primary at its relative place ([`land`]), else waits in `console.held`; the caller lays out.
pub fn bring_back(state: &mut State) {
    let remotes = remote_outputs(state);
    let mut left = Vec::new();
    let held = (movable(state).into_iter())
        .filter_map(|w| {
            let r = under(state, w, &remotes)?;
            left.push((w, r));
            let home = state.win(w)?.home.clone();
            let from = state.usable_area(Some(&remotes[r]));
            Some(Held { w, from, home })
        })
        .collect();
    state.console.left = left;
    for win in &mut state.windows {
        win.home = None;
    }
    state.console.held = held;
    // Every way and the last pass's layout were read against the Remote outputs.
    state.forget_layout();
    land(state, console_outputs(state));
}

/// At a turn's end with no scan or enable due: waiting windows go to the console outputs and are
/// laid out. Only an active session takes the standby; an inactive one waits for a monitor.
pub fn land_held(state: &mut State) {
    if state.console.held.is_empty()
        || crate::console::remote_side(state)
        || crate::backend::outputs_pending(state)
    {
        return;
    }
    let outs = console_outputs(state);
    let standby_only = outs.iter().all(crate::backend::is_virtual);
    if outs.is_empty() || (standby_only && !crate::backend::session_active(state)) {
        return;
    }
    land(state, outs);
    state.update_layout();
}

/// Whether `w` waits for an output; the layout leaves it where lock mode left it.
pub fn is_held(state: &State, w: WindowId) -> bool {
    state.console.held.iter().any(|h| h.w == w)
}

/// Each window in `console.held` goes home on `outs`, else to `outs[0]` at its relative place; a
/// snap group follows its first homed member. With no `outs` they keep waiting.
fn land(state: &mut State, outs: Vec<Output>) {
    if outs.is_empty() {
        return;
    }
    let ids = crate::outputlayouts::monitor_ids(&outs.iter().collect::<Vec<_>>());
    let mut held = std::mem::take(&mut state.console.held);
    held.sort_by_key(|h| h.home.is_none());
    for Held { w, from, home } in held {
        let at_home = (home.as_ref()).and_then(|h| {
            (ids.iter().position(|id| *id == h.monitor))
                .or_else(|| outs.iter().position(|o| o.name() == h.connector))
        });
        let to = outs[at_home.unwrap_or(0)].clone();
        carry(
            state,
            w,
            from,
            &to,
            home.as_ref().filter(|_| at_home.is_some()),
        );
    }
}

/// An output and its layout box.
type Placed = (Output, Rect);

/// The Remote outputs went from `before` to `after` and `console.gone` left: a window keeps its
/// relative place in the work area ([`carried`]), or goes to the remote primary when its output
/// left; a group refits its zones; each restore rect goes with the output under its centre.
pub fn refit_remote(state: &mut State, before: &[Placed], after: &[Placed]) {
    let gone = std::mem::take(&mut state.console.gone);
    let primary = (state.first_output()).map(|o| (o.clone(), state.layout_box(Some(&o))));
    // The output under a point, and that output now (the remote primary once it left).
    let moved = |(x, y): (i32, i32)| -> Option<(Placed, Placed)> {
        let (o, old) = before.iter().chain(&gone).find(|(_, b)| b.contains(x, y))?;
        let to = after.iter().find(|(n, _)| n == o).or(primary.as_ref())?;
        Some(((o.clone(), *old), to.clone()))
    };
    let changed = |(from, to): &(Placed, Placed)| from != to;
    // A hidden tab follows its shown tab, which carries it.
    let shown: Vec<WindowId> = (movable(state).into_iter())
        .filter(|&w| !state.tabs.groups.is_hidden(w))
        .collect();
    for &w in &shown {
        for i in 0..RESTORES {
            // A restore rect goes with the output under its centre, else with the window's.
            let on = |win: &Window| {
                let r = win.restore(i)?;
                moved((r.x + r.width / 2, r.y + r.height / 2)).or_else(|| moved(anchor(win)))
            };
            if let Some((from, to)) = state.win(w).and_then(on).filter(changed) {
                carry_restore(state, w, i, from, to);
            }
        }
    }
    let moves: Vec<(WindowId, Placed, Placed)> = (shown.into_iter())
        .filter_map(|w| {
            let (from, to) = moved(anchor(state.win(w)?)).filter(changed)?;
            Some((w, from, to))
        })
        .collect();
    for (w, (from, old), (to, new)) in moves {
        let Some(fit) = fit_of(state, w) else {
            continue;
        };
        let zone_area = (
            state.usable_area_at(Some(&from), old),
            state.usable_area_at(Some(&to), new),
        );
        let Some(frame) = state.win(w).map(Window::unshaded_frame) else {
            continue;
        };
        match fit {
            Fit::Maximized | Fit::Fullscreen => {
                centre(state, w, new);
                state.follow_tabs(w, false);
            }
            Fit::Grouped if from != to && state.wm.snap.group_output(w) == Some(&from.name()) => {
                state.wm.snap.move_group(w, &to.name());
            }
            Fit::Grouped => {}
            Fit::Snapped => {
                let zone = RelRect::of(frame, zone_area.0).at(zone_area.1);
                state.snap_commit(w, zone);
            }
            Fit::Normal => {
                let (r, pressed) = pressed_carry(frame, zone_area);
                if from == to {
                    carry_way(state, w, &to.name(), (old, new), zone_area, (r, pressed));
                }
                state.move_to(w, r.x, r.y);
            }
        }
    }
}

/// Carries `w`'s way, taken first when pressed or missing, from Remote output `on`'s box and work
/// area (`old`, `from`) to `new` and `area`, with `to` as the last pass's place for the next pass.
fn carry_way(
    state: &mut State,
    w: WindowId,
    on: &str,
    (old, new): (Rect, Rect),
    (from, area): (Rect, Rect),
    (to, pressed): (Rect, bool),
) {
    let had = state
        .win_mut(w)
        .is_some_and(|win| way_on(win, on).is_some());
    if pressed || !had {
        state.note_way(w);
    }
    let Some(k) = state.win_mut(w).and_then(|win| way_on(win, on)) else {
        return;
    };
    carry_user_place(k, (old, new), (from, area), !pressed && !had);
    // A way under the hand keeps no `put`: its release settles it.
    k.put = k.put.map(|_| (to, area));
}

/// `win`'s way, when its home is Remote output `on` and the last pass left the frame at its place.
fn way_on<'a>(win: &'a mut Window, on: &str) -> Option<&'a mut Way> {
    let frame = win.unshaded_frame();
    (win.way.as_mut())
        .filter(|k| k.home.as_ref().is_some_and(|s| s.connector == on))
        .filter(|k| k.put.is_none_or(|(p, _)| (p.x, p.y) == (frame.x, frame.y)))
}

/// Carries `w`'s restore rect `i` ([`Window::restore_ways`]) from Remote output `on` at box `old`
/// to `to` at `new`, and on the same output its way, as [`carry_way`] does for the frame.
fn carry_restore(state: &mut State, w: WindowId, i: usize, (on, old): Placed, (to, new): Placed) {
    let Some(was) = state.win(w).and_then(|win| win.restore(i)) else {
        return;
    };
    let from = state.usable_area_at(Some(&on), old);
    let area = state.usable_area_at(Some(&to), new);
    let (r, pressed) = pressed_carry(was, (from, area));
    let name = on.name();
    let had = (state.win_mut(w)).is_some_and(|win| restore_way_on(win, i, &name, was).is_some());
    if on == to && (pressed || !had) {
        state.note_restore_way(w, i);
    }
    let Some(win) = state.win_mut(w) else {
        return;
    };
    *win.restore_rect(i) = Some(r);
    let Some(k) = restore_way_on(win, i, &name, was).filter(|_| on == to) else {
        return;
    };
    carry_user_place(k, (old, new), (from, area), !pressed && !had);
    k.put = Some((r, area));
}

/// `win`'s way for restore rect `i`, when its home is Remote output `on` and the last pass left
/// the rect at `was`.
fn restore_way_on<'a>(win: &'a mut Window, i: usize, on: &str, was: Rect) -> Option<&'a mut Way> {
    (win.restore_ways[i].as_mut())
        .filter(|k| k.home.as_ref().is_some_and(|s| s.connector == on))
        .filter(|k| k.put.is_none_or(|(p, _)| p == was))
}

/// Moves the user's place in `k` from box `old` and work area `from` to `new` and `area`, or
/// from [`Way::taken`] once a carry took them, scaled as [`Taken::by_area`] says.
fn carry_user_place(
    k: &mut Way,
    (old, new): (Rect, Rect),
    (from, area): (Rect, Rect),
    by_area: bool,
) {
    let first = Taken {
        user: k.user_frame(),
        home_box: old,
        area: from,
        by_area,
    };
    let taken = *k.taken.get_or_insert(first);
    let (x, y) = if taken.by_area {
        relative_origin(taken.user, taken.area, area)
    } else {
        let scaled = RelRect::of(taken.user, taken.home_box).at(new);
        edges_kept(taken.user, (scaled.x, scaled.y), taken.area, area)
    };
    k.home_box = new;
    k.at = (x - new.x, y - new.y);
}

/// `r` at its [`relative_origin`] in `to`, inside `to`, and whether that pressed it against an
/// edge or it no longer fits: then it keeps its place as a way.
fn pressed_carry(r: Rect, (from, to): (Rect, Rect)) -> (Rect, bool) {
    let at = relative_origin(r, from, to);
    let (x, y) = keep_inside(at, (r.width, r.height), to);
    let fits = r.width <= to.width && r.height <= to.height;
    (Rect::new(x, y, r.width, r.height), at != (x, y) || !fits)
}

/// The computer's own outputs in the layout: the console primary first, then left to right.
fn console_outputs(state: &State) -> Vec<Output> {
    let primary = state.console_primary();
    let mut outs: Vec<Output> = (state.scene.outputs().iter())
        .filter(|o| !is_remote(o) && state.layout_box(Some(o)).width > 0)
        .cloned()
        .collect();
    outs.sort_by_key(|o| {
        let b = state.layout_box(Some(o));
        (primary.as_ref() != Some(o), b.x, b.y)
    });
    outs
}

/// Every mapped window but X11 menus and tooltips, minimized and on other desktops too.
fn movable(state: &State) -> Vec<WindowId> {
    (state.windows.iter())
        .filter(|w| w.mapped && !w.override_redirect)
        .map(|w| w.id)
        .collect()
}

/// Which of `outs` has `w`'s [`anchor`].
fn under(state: &State, w: WindowId, outs: &[Output]) -> Option<usize> {
    let (x, y) = anchor(state.win(w)?);
    (outs.iter()).position(|o| state.layout_box(Some(o)).contains(x, y))
}

/// The point that says which output a window is on: its frame's centre, or the origin of a
/// maximized or full screen one, whose size lags its output's until the client commits.
fn anchor(win: &Window) -> (i32, i32) {
    let f = win.frame_rect();
    if win.maximized || win.fullscreen {
        (f.x, f.y)
    } else {
        (f.x + f.width / 2, f.y + f.height / 2)
    }
}

fn fit_of(state: &State, w: WindowId) -> Option<Fit> {
    let win = state.win(w)?;
    Some(if win.fullscreen {
        Fit::Fullscreen
    } else if win.maximized {
        Fit::Maximized
    } else if state.wm.snap.group_of(w).is_some() {
        Fit::Grouped
    } else if win.snapped.is_some() {
        Fit::Snapped
    } else {
        Fit::Normal
    })
}

fn home_of(
    state: &State,
    w: WindowId,
    (monitor, connector): (&str, &str),
    area: Rect,
) -> Option<Home> {
    let win = state.win(w)?;
    let rel = |r: Option<Rect>| r.map(|r| RelRect::of(r, area));
    Some(Home {
        monitor: monitor.to_string(),
        connector: connector.to_string(),
        rel: RelRect::of(win.asked_frame(), area),
        fit: fit_of(state, w)?,
        saved_rel: rel(win.saved),
        saved_fullscreen_rel: rel(win.saved_fullscreen),
        snapped_rel: rel(win.snapped),
    })
}

/// `r` at its [`relative_origin`] in `to`, its size kept, inside `to`; where that place would
/// push it past an edge of `to`, it keeps its gap to that edge from `from` ([`gaps_kept`]).
fn carried(r: Rect, from: Rect, to: Rect) -> Rect {
    let at = gaps_kept(r, relative_origin(r, from, to), from, to);
    let (x, y) = keep_inside(at, (r.width, r.height), to);
    Rect::new(x, y, r.width, r.height)
}

/// `at`, except on an axis where `r` placed there would stick out past an edge of `to` that it
/// kept a gap to in `from`: there it keeps that gap.
fn gaps_kept(r: Rect, at: (i32, i32), from: Rect, to: Rect) -> (i32, i32) {
    let axis = |v: i32, len: i32, at: i32, (lo, end): (i32, i32), (to_lo, to_end): (i32, i32)| {
        if at + len > to_end && v + len < end {
            to_end - (end - v - len) - len
        } else if at < to_lo && v > lo {
            to_lo + (v - lo)
        } else {
            at
        }
    };
    (
        axis(
            r.x,
            r.width,
            at.0,
            (from.x, from.right()),
            (to.x, to.right()),
        ),
        axis(
            r.y,
            r.height,
            at.1,
            (from.y, from.bottom()),
            (to.y, to.bottom()),
        ),
    )
}

/// `r`'s origin at the same relative place in `to` as in `from`, but for [`edges_kept`].
fn relative_origin(r: Rect, from: Rect, to: Rect) -> (i32, i32) {
    let at = RelRect::of(r, from).at(to);
    edges_kept(r, (at.x, at.y), from, to)
}

/// `at`, a new origin for `r`, except on an axis where an edge of `r` lies on that edge of `from`:
/// there it lies on that edge of `to`.
fn edges_kept(r: Rect, at: (i32, i32), from: Rect, to: Rect) -> (i32, i32) {
    let axis = |v: i32, len: i32, at: i32, (lo, end): (i32, i32), (to_lo, to_end): (i32, i32)| {
        if v == lo {
            to_lo
        } else if v + len == end {
            to_end - len
        } else {
            at
        }
    };
    (
        axis(
            r.x,
            r.width,
            at.0,
            (from.x, from.right()),
            (to.x, to.right()),
        ),
        axis(
            r.y,
            r.height,
            at.1,
            (from.y, from.bottom()),
            (to.y, to.bottom()),
        ),
    )
}

/// `w` from the work area `from` to `to`'s: each rect where `home` has it, else at the same
/// relative place.
fn carry(state: &mut State, w: WindowId, from: Rect, to: &Output, home: Option<&Home>) {
    let area = state.usable_area(Some(to));
    let Some(fit) = fit_of(state, w) else {
        return;
    };
    let side = if is_remote(to) {
        remote_outputs(state)
    } else {
        console_outputs(state)
    };
    let group_away =
        (state.wm.snap.group_output(w)).is_some_and(|name| !side.iter().any(|o| o.name() == name));
    let Some(win) = state.win_mut(w) else {
        return;
    };
    win.fit_on_hints = false;
    let moved =
        |r: Rect, kept: Option<RelRect>| kept.map_or(carried(r, from, area), |k| k.at(area));
    win.saved = (win.saved).map(|r| moved(r, home.and_then(|h| h.saved_rel)));
    win.saved_fullscreen =
        (win.saved_fullscreen).map(|r| moved(r, home.and_then(|h| h.saved_fullscreen_rel)));
    win.snapped = (win.snapped).map(|r| moved(r, home.and_then(|h| h.snapped_rel)));
    let frame = win.unshaded_frame();
    let exact = home.filter(|h| h.fit == fit).map(|h| h.rel.at(area));
    match fit {
        Fit::Maximized | Fit::Fullscreen => {
            let b = state.layout_box(Some(to));
            centre(state, w, b);
        }
        Fit::Grouped if group_away => {
            state.wm.snap.move_group(w, &to.name());
        }
        Fit::Grouped => {}
        Fit::Snapped => {
            let zone = exact.unwrap_or_else(|| RelRect::of(frame, from).at(area));
            state.snap_commit(w, zone);
        }
        Fit::Normal => match exact {
            Some(r) => put(state, w, r),
            None => {
                let r = carried(frame, from, area);
                state.move_to(w, r.x, r.y);
            }
        },
    }
}

/// Centre maximized or full screen `w` on `b` for the layout's `refit_maximized` to fill; a fit
/// here too would leave the old size at the output's origin, its centre maybe off the output.
fn centre(state: &mut State, w: WindowId, b: Rect) {
    let Some(win) = state.win_mut(w) else {
        return;
    };
    let f = win.frame_rect();
    win.x = b.x + (b.width - f.width) / 2;
    win.y = b.y + (b.height - f.height) / 2;
}

/// `w`'s frame to `r`, asking the client for `r`'s size when it differs.
fn put(state: &mut State, w: WindowId, r: Rect) {
    state.move_to(w, r.x, r.y);
    let Some(win) = state.win(w) else {
        return;
    };
    if win.shaded || win.geom.total == (r.width, r.height) {
        return;
    }
    let m = &state.config.theme.metrics;
    let (cw, ch) = FrameGeometry::client_size_for_total(m, r.width, r.height, false, win.chrome());
    state.request_size(w, cw, ch);
}

#[cfg(test)]
mod tests;
