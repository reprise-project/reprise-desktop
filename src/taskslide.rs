//! Task buttons in motion. While a drag reorders the row the dragged button floats under the
//! pointer (`Bar::task_float`) with the rest of its unit (`taskbar::row_units`); with `[effects]
//! taskbar_slide` on, moved buttons slide to their new x (`Bar::task_slides`) and the dropped button
//! glides into its slot. With `task_button_slide` on, a button that comes or goes as windows open,
//! close, group or split fades in or out (`Bar::task_fades`, `Bar::task_ghosts`) while the others
//! slide; a row that wraps or refits, a resized bar and a new [`RowSource`] snap. They step on the frame clock (`animclock`) while
//! anything moves.

use std::{sync::Arc, time::Instant};

use reprisekit::{
    anim::{Ease, Slide, Tween},
    raster::{Canvas, Rect},
    taskbar::TaskGhost,
};
use reprisescene::TreeId;

use crate::{
    animclock::Anim,
    compositor::{DeskScene, State},
    input::Interaction,
    taskbar::{Slot, TaskKey},
    taskbarview::Bar,
    window::WindowId,
};
const SLIDE_MS: u32 = 150;
const GLIDE_MS: u32 = 200;
/// A button coming or going fades over this.
const FADE_MS: u32 = 150;

pub type Key = TaskKey<WindowId>;

/// Each of `bar`'s task buttons by key, with its x in the last layout.
pub fn row(bar: &Bar) -> Vec<(Key, i32)> {
    (0..bar.layout.tasks.len())
        .filter_map(|i| {
            let k = crate::taskbar::task_key(&bar.slots, i)?;
            Some((k, bar.layout.to_along(bar.layout.tasks[i]).x))
        })
        .collect()
}

/// The buttons of `bar` that move with button `i` in a drag (its unit).
fn unit_mates(bar: &Bar, i: usize) -> impl Iterator<Item = usize> {
    crate::taskbar::row_units(&bar.slots)
        .into_iter()
        .find(|u| u.contains(&i))
        .unwrap_or(i..i + 1)
        .filter(move |&j| j != i)
}

/// A task button gone from the row, fading out where the bar showed it.
pub struct Ghost {
    picture: Arc<Canvas>,
    /// In the bar picture's px, at `scale`.
    at: Rect,
    scale: i32,
    fade: Tween,
}

/// What a bar's task row was laid out from besides its windows. A change snaps the row: a
/// desktop switch swaps every button, and pins renumbered by an unpin or reorder would pair the
/// wrong buttons.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowSource {
    pub desktop: usize,
    /// The pins' files, in order, while pins sit on the task row.
    pub pins: Vec<String>,
}

/// A bar's task row before it is laid out again: its shown slots, their rects in along/across
/// form, the bar's size and what the row came from.
pub struct Before {
    slots: Vec<Slot<WindowId>>,
    rects: Vec<Rect>,
    size: (i32, i32),
    source: RowSource,
}

impl Before {
    /// Takes the row's source out of `bar`; the caller sets the new one before [`row_changed`].
    pub fn of(bar: &mut Bar) -> Before {
        Before {
            slots: bar.slots.clone(),
            rects: bar.layout.along_rects(&bar.layout.tasks),
            size: (bar.layout.width, bar.layout.height),
            source: std::mem::take(&mut bar.task_row_source),
        }
    }
}

/// After `bar`'s row was laid out again from `old`, with `animate` (the flag on and no drag): the
/// buttons that stay slide from where they are drawn to their new x, a new button fades in and a
/// gone one fades out from its picture in the last draw at `scale`. A resized bar, a new
/// [`RowSource`], a refit row or a button changing rows snaps, dropping the running fades and
/// ghosts, as does `animate` off. Whether anything started.
pub fn row_changed(
    bar: &mut Bar,
    scene: &DeskScene,
    old: Before,
    now: Instant,
    scale: i32,
    animate: bool,
) -> bool {
    if !animate {
        bar.task_ghosts.clear();
        bar.task_fades.clear();
    }
    let new_rects = bar.layout.along_rects(&bar.layout.tasks);
    let size = (bar.layout.width, bar.layout.height);
    let resourced = old.source != bar.task_row_source;
    if old.slots == bar.slots && old.rects == new_rects && old.size == size && !resourced {
        return false;
    }
    if animate && resourced {
        bar.task_slides.clear();
    }
    let moves = (animate && old.size == size && !resourced)
        .then(|| start_moves(bar, scene, &old, &new_rects, now, scale))
        .flatten();
    if moves.is_none() {
        bar.task_ghosts.clear();
        bar.task_fades.clear();
    }
    moves.unwrap_or(false)
}

/// Starts the moves from `old` to the row as laid out now; None when the row snaps
/// ([`crate::taskbar::row_change`] gives none), else whether anything started.
fn start_moves(
    bar: &mut Bar,
    scene: &DeskScene,
    old: &Before,
    new_rects: &[Rect],
    now: Instant,
    scale: i32,
) -> Option<bool> {
    let change = crate::taskbar::row_change((&old.slots, &old.rects), (&bar.slots, new_rects))?;
    for (k, _) in bar.task_fades.iter_mut() {
        if let Some(&(_, key, _, _)) = change.slides.iter().find(|s| s.0 == *k) {
            *k = key;
        }
    }
    let mut started = false;
    for (was, key, from, to) in change.slides {
        let running = bar.task_slides.iter().position(|(k, _)| *k == was);
        let slide = match running.map(|n| bar.task_slides.remove(n).1) {
            Some(mut s) => {
                s.retarget(to, now);
                s
            }
            None if from != to => Slide::new(from, to, now, SLIDE_MS, Ease::Out),
            None => continue,
        };
        bar.task_slides.push((key, slide));
        started = true;
    }
    for key in change.wrapped {
        bar.task_slides.retain(|(k, _)| *k != key);
    }
    for key in change.added {
        bar.task_fades.retain(|(k, _)| *k != key);
        bar.task_fades
            .push((key, Tween::new(0.0, 1.0, now, FADE_MS, Ease::Out)));
        started = true;
    }
    let picture = (!change.removed.is_empty()).then(|| bar.picture(scene));
    let ghosts: Vec<Ghost> = match picture.flatten().zip(bar.drawn.as_ref()) {
        Some((canvas, d))
            if d.target.scale() == scale && d.layout.tasks.len() == old.rects.len() =>
        {
            let (layout, state) = (&d.layout, &d.state);
            (change.removed.iter())
                .map(|&i| {
                    let slot = layout.tasks[i];
                    let at = match state.task_float {
                        Some((f, x)) if f == i => layout.placed_along(slot, x * scale),
                        _ => layout.moved_along(
                            slot,
                            state.task_shift.get(i).copied().unwrap_or(0) * scale,
                        ),
                    };
                    Ghost {
                        picture: Arc::new(canvas.copy_rect(at)),
                        at,
                        scale,
                        fade: Tween::new(1.0, 0.0, now, FADE_MS, Ease::InOut),
                    }
                })
                .collect()
        }
        _ => Vec::new(),
    };
    started |= !ghosts.is_empty();
    bar.task_ghosts.extend(ghosts);
    Some(started)
}

/// Forget the float of button `key` on `bar`; its window is gone. A running slide stays, so a
/// group that loses its first window slides on from where it is drawn.
pub fn forget(bar: &mut Bar, key: Key) {
    if bar.task_float.is_some_and(|(k, _)| k == key) {
        bar.task_float = None;
    }
}

/// What `bar`'s next draw shows at `now`, at `scale`.
pub struct Motion {
    /// Each task button's offset off its slot.
    pub shift: Vec<i32>,
    /// The floated button's index and x.
    pub float: Option<(usize, i32)>,
    /// Each task button's opacity.
    pub fade: Vec<f32>,
    pub ghosts: Vec<TaskGhost>,
}

/// What `bar`'s next draw shows at `now` and `scale`. Notes the float's x as drawn.
pub fn draw_state(bar: &mut Bar, now: Instant, scale: i32) -> Motion {
    let (shift, float) = slide_state(bar, now);
    let fade = if bar.task_fades.is_empty() {
        Vec::new()
    } else {
        (0..bar.layout.tasks.len())
            .map(|i| {
                let k = crate::taskbar::task_key(&bar.slots, i);
                k.and_then(|k| bar.task_fades.iter().find(|(f, _)| *f == k))
                    .map_or(1.0, |(_, t)| t.value(now) as f32)
            })
            .collect()
    };
    let ghosts = (bar.task_ghosts.iter())
        .filter(|g| g.scale == scale)
        .map(|g| TaskGhost {
            picture: g.picture.clone(),
            at: g.at,
            level: g.fade.value(now) as f32,
        })
        .collect();
    Motion {
        shift,
        float,
        fade,
        ghosts,
    }
}

fn slide_state(bar: &mut Bar, now: Instant) -> (Vec<i32>, Option<(usize, i32)>) {
    let float = bar.task_float.and_then(|(k, s)| {
        let i = crate::taskbar::find_task(&bar.slots, &k)?;
        let slot = bar.layout.to_along(*bar.layout.tasks.get(i)?).x;
        Some((i, s.x(now), slot))
    });
    // A relayout can push the floated button behind the » cell.
    if float.is_none() {
        bar.task_float = None;
    }
    bar.task_float_drawn = float.map(|(_, x, _)| x);
    let mut shift = if bar.task_slides.is_empty() {
        Vec::new()
    } else {
        (0..bar.layout.tasks.len())
            .map(|i| {
                let k = crate::taskbar::task_key(&bar.slots, i);
                k.and_then(|k| bar.task_slides.iter().find(|(s, _)| *s == k))
                    .map_or(0, |(_, s)| s.offset(now))
            })
            .collect()
    };
    if let Some((i, x, slot)) = float {
        let n = bar.layout.tasks.len();
        let mates: Vec<usize> = unit_mates(bar, i).filter(|&j| j < n).collect();
        if !mates.is_empty() {
            shift.resize(n, 0);
            for j in mates {
                shift[j] = x - slot;
            }
        }
    }
    (shift, float.map(|(i, x, _)| (i, x)))
}

impl State {
    /// After a drag moved the row of bar `tree` from `old` (see [`row`]), with the
    /// pins taking `order` (old indices in new order): every button outside the
    /// `dragged` unit whose x changed slides from where it is drawn. Running slides
    /// keep going (`pins_reordered` renamed their pins).
    pub fn slide_row_moved(
        &mut self,
        tree: TreeId,
        old: &[(Key, i32)],
        order: &[usize],
        dragged: Key,
    ) {
        if !self.config.effects.taskbar_slide {
            return;
        }
        let old: Vec<(Key, i32)> = old
            .iter()
            .filter_map(|&(k, x)| Some((crate::taskbar::pin_renamed(k, order)?, x)))
            .collect();
        let now = crate::animclock::now();
        let Some(bar) = self.bar_mut(tree) else {
            return;
        };
        let unit: Vec<Key> = crate::taskbar::find_task(&bar.slots, &dragged)
            .map(|i| {
                unit_mates(bar, i)
                    .filter_map(|j| crate::taskbar::task_key(&bar.slots, j))
                    .collect()
            })
            .unwrap_or_default();
        bar.task_slides.retain(|(k, _)| !unit.contains(k));
        let mut started = false;
        for (k, from, to) in crate::taskbar::moved_buttons(&old, &row(bar)) {
            if k == dragged || unit.contains(&k) {
                continue;
            }
            started = true;
            match bar.task_slides.iter_mut().find(|(s, _)| *s == k) {
                Some((_, s)) => s.retarget(to, now),
                None => bar
                    .task_slides
                    .push((k, Slide::new(from, to, now, SLIDE_MS, Ease::Out))),
            }
        }
        if started {
            self.redraw_taskbar(tree);
            self.animate(Anim::TaskSlide);
        }
    }

    /// The pointer moved while task button `key` on bar `tree` is dragged, grabbed
    /// `grab` px into it: it floats under the pointer.
    pub fn slide_follow(&mut self, tree: TreeId, key: Key, grab: i32) {
        let p = self.pointer_location();
        let Some(bar) = self.bar(tree) else {
            return;
        };
        let Some(i) = crate::taskbar::find_task(&bar.slots, &key) else {
            return;
        };
        let pointer = self.bar_along(bar, p.x, p.y);
        let row = bar.layout.along_rects(&bar.layout.tasks);
        let unit = crate::taskbar::row_units(&bar.slots)
            .into_iter()
            .find(|u| u.contains(&i))
            .unwrap_or(i..i + 1);
        let Some(x) = crate::taskbar::float_x(&row, unit, i, pointer, grab) else {
            return;
        };
        let Some(bar) = self.bar_mut(tree) else {
            return;
        };
        bar.task_float = Some((key, Slide::at(x)));
        if bar.task_float_drawn != Some(x) {
            self.animate(Anim::TaskSlide);
        }
    }

    /// The drag on bar `tree` ended with a release: the floated button glides into
    /// its slot, or lands at once with `taskbar_slide` off.
    pub fn slide_release(&mut self, tree: TreeId) {
        let slide = self.config.effects.taskbar_slide;
        let Some(bar) = self.bar_mut(tree) else {
            return;
        };
        let Some((key, at)) = bar.task_float else {
            return;
        };
        let slot = crate::taskbar::find_task(&bar.slots, &key)
            .and_then(|i| bar.layout.tasks.get(i))
            .map(|r| bar.layout.to_along(*r).x);
        // From where the float is on screen; a motion since the last frame has not
        // moved it yet.
        let now = crate::animclock::now();
        let from = bar.task_float_drawn.unwrap_or(at.x(now));
        match slot.filter(|&to| slide && to != from) {
            Some(to) => {
                bar.task_float = Some((key, Slide::new(from, to, now, GLIDE_MS, Ease::InOut)));
                self.animate(Anim::TaskSlide);
            }
            None => {
                bar.task_float = None;
                self.redraw_taskbar(tree);
            }
        }
    }

    /// A task button on bar `tree` is being dragged.
    pub fn task_dragging(&self, tree: TreeId) -> bool {
        matches!(
            self.interaction,
            Interaction::TaskPress { bar, dragging: true, .. } if bar == tree
        )
    }

    /// Settle bar `tree` at `now`: drop arrived slides and a landed float. Returns
    /// whether it wants a redraw, and whether it still moves.
    fn settle_slides(&mut self, tree: TreeId, now: Instant) -> (bool, bool) {
        let held = self.task_dragging(tree);
        let Some(bar) = self.bar_mut(tree) else {
            return (false, false);
        };
        let before = bar.task_slides.len() + bar.task_fades.len() + bar.task_ghosts.len();
        bar.task_slides.retain(|(_, s)| !s.settled(now));
        bar.task_fades.retain(|(_, t)| !t.settled(now));
        bar.task_ghosts.retain(|g| !g.fade.settled(now));
        let after = bar.task_slides.len() + bar.task_fades.len() + bar.task_ghosts.len();
        let mut redraw = after != before || after > 0;
        if let Some((_, s)) = bar.task_float {
            if !held && s.settled(now) {
                bar.task_float = None;
                redraw = true;
            } else if bar.task_float_drawn != Some(s.x(now)) {
                redraw = true;
            }
        }
        let gliding = bar.task_float.is_some_and(|(_, s)| !s.settled(now));
        (redraw, after > 0 || gliding)
    }

    /// One frame of every bar in motion; whether anything still moves.
    pub(crate) fn slide_step(&mut self, now: Instant) -> bool {
        let trees: Vec<TreeId> = self.bars.iter().map(|b| b.tree).collect();
        let mut moving = false;
        for tree in trees {
            let (redraw, still) = self.settle_slides(tree, now);
            if redraw {
                self.redraw_taskbar(tree);
            }
            // A step that moves nothing a whole px still asks the next frame, of no output where
            // the bar lies covered (a locked monitor).
            if still {
                let on = self.bar_outputs(tree);
                crate::backend::schedule_on(self, &on, crate::backend::Ask::Scene);
            }
            moving |= still;
        }
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_task_button_glides_on_its_bars_frames_until_it_lands() {
        let mut config = crate::config::Config::default();
        config.effects.taskbar_slide = true;
        config.effects.task_button_slide = false;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "a.app", 300, 200);
        h.map_toplevel(&mut c, "b.app", 300, 200);
        let tree = h.state.bars[0].tree;
        let output = h.state.bars[0].output.name();
        let (key, x) = row(h.state.bar(tree).unwrap())[0];
        h.pointer_to(f64::from(x + 200), 768.0 - 15.0);
        h.state.slide_follow(tree, key, 0);
        assert!(h.state.bar(tree).unwrap().task_float.is_some(), "it floats");
        let from = Instant::now();
        h.state.slide_release(tree);
        let end = Instant::now() + std::time::Duration::from_millis(u64::from(GLIDE_MS));
        crate::animclock::assert_steps_until(&mut h.state, Anim::TaskSlide, &[&output], from, end);
        assert!(h.state.bar(tree).unwrap().task_float.is_none(), "it landed");
    }

    #[test]
    fn a_float_pushed_behind_the_overflow_cell_is_dropped() {
        let config = crate::config::Config::parse("[taskbar]\nbuttons = \"never\"\n").unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 640, 480);
        let mut c = h.connect();
        for i in 0..12 {
            h.map_titled(&mut c, &format!("app{i}"), &format!("w{i}"), (300, 200));
        }
        h.dispatch();
        h.state.redraw_taskbars();
        let tree = h.state.bars[0].tree;
        let bar = h.state.bar(tree).unwrap();
        assert!(bar.layout.more.is_some(), "twelve buttons overrun 640 px");
        let (key, x) = *row(bar).last().unwrap();
        h.pointer_to(f64::from(x - 40), 480.0 - 15.0);
        h.state.interaction = Interaction::TaskPress {
            bar: tree,
            key,
            along0: f64::from(x),
            grab: 0,
            dragging: true,
            listed: false,
        };
        h.state.slide_follow(tree, key, 0);
        assert!(h.state.bar(tree).unwrap().task_float.is_some(), "it floats");

        h.map_titled(&mut c, "app12", "w12", (300, 200));
        h.dispatch();
        h.state.redraw_taskbars();
        let bar = h.state.bar(tree).unwrap();
        let i = crate::taskbar::find_task(&bar.slots, &key).unwrap();
        assert!(i >= bar.layout.tasks.len(), "the dragged button is hidden");
        assert!(bar.task_float.is_none(), "its float is dropped");
    }

    /// Three windows' buttons on a bar at rest under a held animation clock; the harness, its
    /// output's name and the toplevels.
    fn three_at_rest(
        config: crate::config::Config,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        String,
        Vec<crate::harness::Toplevel>,
    ) {
        crate::animclock::hold_clock();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let tops = ["a.app", "b.app", "c.app"]
            .map(|app| h.map_toplevel(&mut c, app, 300, 200))
            .into();
        settle(&mut h);
        let output = h.state.bars[0].output.name();
        (h, c, output, tops)
    }

    #[test]
    fn a_closed_middle_button_fades_out_while_the_last_slides_into_its_place() {
        let (mut h, mut c, output, mut tops) = three_at_rest(crate::config::Config::default());
        let tree = h.state.bars[0].tree;
        let last_x = row(h.state.bar(tree).unwrap())[1].1;
        let from = crate::animclock::now();
        c.destroy(tops.remove(1));
        h.roundtrip(&mut c);
        let bar = h.state.bar(tree).unwrap();
        assert_eq!(bar.task_ghosts.len(), 1, "the closed button fades out");
        let (key, x) = row(bar)[1];
        assert_eq!(
            x, last_x,
            "the last button's slot is the closed one's at once"
        );
        let motion = draw_state(h.state.bar_mut(tree).unwrap(), from, 1);
        assert!(
            motion.shift[1] > 0,
            "it is drawn where it was: {:?}",
            motion.shift
        );
        assert_eq!(motion.ghosts[0].level, 1.0);
        assert!(
            h.state
                .bar(tree)
                .unwrap()
                .task_slides
                .iter()
                .any(|(k, _)| *k == key)
        );
        let end = from + std::time::Duration::from_millis(u64::from(FADE_MS.max(SLIDE_MS)));
        crate::animclock::assert_steps_until(&mut h.state, Anim::TaskSlide, &[&output], from, end);
        let bar = h.state.bar(tree).unwrap();
        assert!(bar.task_ghosts.is_empty() && bar.task_slides.is_empty());
    }

    #[test]
    fn a_new_button_fades_in_from_clear() {
        let (mut h, mut c, _, _) = three_at_rest(crate::config::Config::default());
        let tree = h.state.bars[0].tree;
        let from = crate::animclock::now();
        h.map_toplevel(&mut c, "d.app", 300, 200);
        let motion = draw_state(h.state.bar_mut(tree).unwrap(), from, 1);
        assert_eq!(motion.fade, [1.0, 1.0, 1.0, 0.0]);
        let later = from + std::time::Duration::from_millis(u64::from(FADE_MS));
        let motion = draw_state(h.state.bar_mut(tree).unwrap(), later, 1);
        assert_eq!(motion.fade, [1.0; 4]);
    }

    #[test]
    fn with_the_slide_off_buttons_come_and_go_at_once() {
        let mut config = crate::config::Config::default();
        config.effects.task_button_slide = false;
        let (mut h, mut c, _, mut tops) = three_at_rest(config);
        c.destroy(tops.remove(1));
        h.roundtrip(&mut c);
        h.map_toplevel(&mut c, "d.app", 300, 200);
        let bar = &h.state.bars[0];
        assert!(
            bar.task_ghosts.is_empty() && bar.task_fades.is_empty() && bar.task_slides.is_empty()
        );
        assert!(!h.state.anim_clock.running(Anim::TaskSlide));
    }

    fn config(toml: &str) -> crate::config::Config {
        crate::config::Config::parse(toml).unwrap()
    }

    /// Moves the held clock well past every animation's end and steps them there.
    fn settle(h: &mut crate::harness::Harness) {
        crate::animclock::pass(1000);
        crate::animclock::step(&mut h.state, crate::animclock::now());
    }

    fn still(bar: &Bar) -> bool {
        bar.task_ghosts.is_empty() && bar.task_fades.is_empty() && bar.task_slides.is_empty()
    }

    fn shown(h: &crate::harness::Harness) -> Canvas {
        (h.state.bars[0].picture(&h.state.scene)).expect("the bar's picture")
    }

    /// The first bar's picture drawn whole from what the one shown was drawn from.
    fn drawn_whole(h: &crate::harness::Harness) -> Canvas {
        let d = h.state.bars[0].drawn.as_ref().expect("drawn");
        let mut want = Canvas::new(d.layout.width as u32, d.layout.height as u32);
        reprisekit::look::draw_taskbar(
            &mut want,
            &h.state.config.theme.scaled(d.target.scale()),
            h.state.text.for_target(d.target),
            h.state.start_text.for_target(d.target),
            &d.layout,
            &d.state,
        );
        want
    }

    #[test]
    fn a_button_closed_mid_slide_fades_out_from_where_it_was_drawn() {
        let (mut h, mut c, _, mut tops) =
            three_at_rest(config("[appearance]\ninterface = \"classic\"\n"));
        let tree = h.state.bars[0].tree;
        let (picture, slot) = {
            let d = h.state.bars[0].drawn.as_ref().expect("drawn");
            let slot = d.layout.tasks[2];
            (shown(&h).copy_rect(slot), slot)
        };
        let old_x = row(h.state.bar(tree).unwrap())[2].1;
        c.destroy(tops.remove(1));
        h.roundtrip(&mut c);
        let bar = h.state.bar_mut(tree).unwrap();
        let (key, new_x) = row(bar)[1];
        assert!(
            new_x < old_x,
            "the last button moved into the closed one's slot"
        );
        // Held where it started, so the frame draws it a whole slot off its new one.
        let later = Instant::now() + std::time::Duration::from_secs(3600);
        bar.task_slides = vec![(key, Slide::new(old_x, new_x, later, SLIDE_MS, Ease::Out))];
        bar.task_ghosts.clear();
        h.state.redraw_taskbars();
        c.destroy(tops.remove(1));
        h.roundtrip(&mut c);
        let bar = h.state.bar(tree).unwrap();
        assert_eq!(
            bar.task_ghosts.len(),
            1,
            "the button closed mid-slide fades out"
        );
        let ghost = &bar.task_ghosts[0];
        assert_eq!(ghost.at, slot, "where it was drawn");
        assert!(
            ghost.picture.pixels == picture.pixels,
            "the ghost holds that button's picture"
        );
    }

    #[test]
    fn a_desktop_switch_snaps_the_row() {
        let (mut h, mut c, _, tops) = three_at_rest(config("[workspaces]\ncount = 2\n"));
        let other = h.map_toplevel(&mut c, "d.app", 300, 200);
        h.state.move_to_desktop(&[tops[2].id, other.id], 1);
        h.dispatch();
        settle(&mut h);
        h.state.switch_desktop(1);
        h.dispatch();
        let bar = &h.state.bars[0];
        assert_eq!(bar.slots.len(), 2, "desktop 2's buttons show");
        assert!(still(bar), "nothing fades or slides");
    }

    fn pin(id: &str) -> crate::quicklaunch::QuickItem {
        let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec=x\n");
        let file = format!("{id}.desktop");
        crate::quicklaunch::QuickItem {
            entry: crate::quicklaunch::parse(&text, &file.parse().unwrap(), "foot", false).unwrap(),
            app: reprisefs::apps::parse_desktop(&text, &file.parse().unwrap()),
            file,
        }
    }

    #[test]
    fn unpinning_a_middle_pin_snaps_the_row() {
        crate::animclock::hold_clock();
        let mut h = crate::harness::Harness::with_config(config("[taskbar]\npinned = true\n"));
        h.state.quicklaunch = ["one", "two", "three", "four"].map(pin).into();
        h.output("TEST-1", 1024, 768);
        h.state.redraw_taskbars();
        settle(&mut h);
        assert_eq!(h.state.bars[0].slots.len(), 4);
        h.state.quicklaunch.remove(1);
        h.state.redraw_taskbars();
        let bar = &h.state.bars[0];
        assert_eq!(bar.slots.len(), 3);
        assert!(still(bar), "no ghost of a renumbered pin");
    }

    #[test]
    fn a_row_that_refits_drops_its_ghosts_and_fades() {
        let (mut h, mut c, _, mut tops) = three_at_rest(crate::config::Config::default());
        let width = h.state.bars[0].layout.tasks[0].width;
        c.destroy(tops.remove(1));
        h.roundtrip(&mut c);
        assert_eq!(h.state.bars[0].task_ghosts.len(), 1);
        for n in 0..7 {
            h.map_toplevel(&mut c, &format!("more{n}.app"), 300, 200);
        }
        let bar = &h.state.bars[0];
        assert!(
            bar.layout.tasks[0].width < width,
            "the buttons narrowed to fit"
        );
        assert!(
            bar.task_ghosts.is_empty() && bar.task_fades.is_empty(),
            "the refit snaps"
        );
    }

    #[test]
    fn a_settled_row_draws_as_with_the_slide_off() {
        for interface in ["classic", "blue", "glass"] {
            let pictures = [true, false].map(|on| {
                let toml = format!(
                    "[appearance]\ninterface = \"{interface}\"\n[effects]\ntask_button_slide = {on}\n"
                );
                let (mut h, mut c, _, mut tops) = three_at_rest(config(&toml));
                c.destroy(tops.remove(1));
                h.roundtrip(&mut c);
                h.map_toplevel(&mut c, "d.app", 300, 200);
                settle(&mut h);
                assert!(still(&h.state.bars[0]), "{interface}: settled");
                shown(&h).pixels
            });
            assert!(
                pictures[0] == pictures[1],
                "{interface}: the settled frame is the frame without the slide"
            );
        }
    }

    #[test]
    fn a_closing_button_redraws_only_the_task_row_while_it_moves() {
        // DejaVu Sans draws the bar per subpixel; the test set's Tahoma draws it grey.
        let rgb = "[fonts]\nfamily = [\"DejaVu Sans\"]\nantialias = true\nsubpixel = \"rgb\"\n";
        for (interface, fonts) in ["classic", "blue", "glass"]
            .into_iter()
            .flat_map(|i| [(i, ""), (i, rgb)])
        {
            let toml = format!("[appearance]\ninterface = \"{interface}\"\n{fonts}");
            let (mut h, mut c, _, mut tops) = three_at_rest(config(&toml));
            let target = h.state.bars[0].drawn.as_ref().expect("drawn").target;
            assert_eq!(target.lcd().is_some(), !fonts.is_empty(), "{interface}");
            h.state.bars[0].drawn_parts.clear();
            c.destroy(tops.remove(1));
            h.roundtrip(&mut c);
            for _ in 0..3 {
                crate::animclock::pass(u64::from(FADE_MS) / 4);
                crate::animclock::step(&mut h.state, crate::animclock::now());
                let bar = &h.state.bars[0];
                assert!(!bar.task_ghosts.is_empty(), "{interface}: still fading");
                assert!(
                    shown(&h).pixels == drawn_whole(&h).pixels,
                    "{interface}: the bar as a full draw gives it"
                );
            }
            let bar = &h.state.bars[0];
            let l = &bar.layout;
            assert!(
                bar.drawn_parts.len() >= 3,
                "{interface}: {:?}",
                bar.drawn_parts
            );
            for part in bar.drawn_parts.iter() {
                let part = part.expect("a part drawn");
                assert!(
                    part.x > l.start.right() && part.right() < l.clock.x,
                    "{interface}: Start and the clock stay: {part:?} {l:?}"
                );
            }
        }
    }

    /// Under combined buttons, a fourth app's first window just mapped and fading in from `from`.
    fn fading_group() -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        crate::harness::Toplevel,
        Instant,
    ) {
        let (mut h, mut c, _, _) = three_at_rest(config("[taskbar]\nbuttons = \"combine\"\n"));
        let from = crate::animclock::now();
        let first = h.map_toplevel(&mut c, "d.app", 300, 200);
        (h, c, first, from)
    }

    fn fade_of_last(h: &mut crate::harness::Harness, at: Instant) -> Vec<f32> {
        let tree = h.state.bars[0].tree;
        draw_state(h.state.bar_mut(tree).unwrap(), at, 1).fade
    }

    #[test]
    fn a_window_joining_a_combined_button_mid_fade_keeps_the_fade() {
        let (mut h, mut c, _, from) = fading_group();
        assert_eq!(fade_of_last(&mut h, from), [1.0, 1.0, 1.0, 0.0]);
        h.map_toplevel(&mut c, "d.app", 300, 200);
        assert_eq!(h.state.bars[0].slots[3].windows.len(), 2, "one button");
        assert_eq!(fade_of_last(&mut h, from), [1.0, 1.0, 1.0, 0.0]);
    }

    #[test]
    fn a_group_whose_first_window_closes_mid_fade_keeps_the_fade() {
        let (mut h, mut c, first, from) = fading_group();
        h.map_toplevel(&mut c, "d.app", 300, 200);
        c.destroy(first);
        h.roundtrip(&mut c);
        assert_eq!(h.state.bars[0].slots[3].windows.len(), 1);
        assert_eq!(fade_of_last(&mut h, from), [1.0, 1.0, 1.0, 0.0]);
    }

    #[test]
    fn a_window_closing_while_starts_glow_fades_leaves_a_ghost_and_the_kept_picture_holds() {
        let toml = "[appearance]\ninterface = \"blue\"\n[effects]\nhover_fade = true\n";
        let (mut h, mut c, _, mut tops) = three_at_rest(config(toml));
        let fading = |h: &crate::harness::Harness| {
            let glow = &h.state.bars[0].start_glow;
            !glow.settled(crate::animclock::now())
        };
        h.pointer_to(4.0, 764.0);
        assert!(fading(&h), "Start's glow fades in");
        settle(&mut h);
        assert!(
            shown(&h).pixels == drawn_whole(&h).pixels,
            "the settled glow is the kept picture"
        );
        h.pointer_to(512.0, 300.0);
        assert!(fading(&h), "Start's glow fades out");
        let at = {
            let d = h.state.bars[0].drawn.as_ref().expect("the bar is drawn");
            let (l, st) = (&d.layout, &d.state);
            l.moved_along(l.tasks[1], st.task_shift.get(1).copied().unwrap_or(0))
        };
        c.destroy(tops.remove(1));
        h.roundtrip(&mut c);
        let bar = &h.state.bars[0];
        assert_eq!(bar.task_ghosts.len(), 1, "the closed button fades out");
        assert_eq!(bar.task_ghosts[0].at, at, "where it was drawn");
    }
}
