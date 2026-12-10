//! Host glue for `shake`: a caption drag feeds the detector, and a shake
//! minimizes or puts back the other windows on the dragged one's desktop
//! and output. The `minimize-others` bind shakes the focused window from
//! the keyboard, sharing the shake's memo, so either undoes the other.

use std::time::Instant;

use smithay::output::Output;
use smithay::utils::{Logical, Point};

use crate::compositor::State;
use crate::input::Interaction;
use crate::shake::{Detector, Memo, Toggle};
use crate::window::WindowId;

#[derive(Debug, Default)]
pub struct Shaking {
    /// The caption drag under way and its detector.
    drag: Option<(WindowId, Detector)>,
    memo: Option<Memo<WindowId>>,
}

/// A move of `w` began; `caption` when a held button on its title bar started it.
pub fn begin(state: &mut State, w: WindowId, caption: bool) {
    state.wm.shake.drag = (caption && state.config.window_shake).then(|| (w, Detector::default()));
}

/// The pointer moved to `pos` while `w` is dragged.
pub fn motion(state: &mut State, w: WindowId, pos: Point<f64, Logical>) {
    let Some((dragged, detector)) = state.wm.shake.drag.as_mut() else {
        return;
    };
    if *dragged != w || !detector.feed((pos.x, pos.y), Instant::now()) {
        return;
    }
    if state.switcher.panel.is_some() || state.switcher.stack.is_some() {
        return;
    }
    let out = state.output_at(pos.x, pos.y);
    shake(state, w, out);
}

/// The `minimize-others` bind: a shake of the focused window on the output
/// holding its frame centre. Off with `[windows] shake`.
pub fn key(state: &mut State) {
    if !state.config.window_shake {
        return;
    }
    let Some(w) = state.focused else {
        return;
    };
    let Some(r) = state.win(w).map(|x| x.frame_rect()) else {
        return;
    };
    let out = state.output_at(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    shake(state, w, out);
}

/// The layout moved the pointer under a drag: the jump is no stroke of a shake.
pub fn layout_moved_pointer(state: &mut State) {
    if let Some((_, detector)) = state.wm.shake.drag.as_mut() {
        detector.restart_strokes();
    }
}

/// Whether the drag of `w` is shaking: its snap outline, snap bar and tab
/// drop stay away meanwhile, so a shake never ends in a snap or a group.
pub fn shaking(state: &State, w: WindowId) -> bool {
    (state.wm.shake.drag.as_ref())
        .is_some_and(|(d, detector)| *d == w && detector.shaking(Instant::now()))
}

/// Takes down the snap outline, snap bar and tab drop `track_move` showed.
pub fn hold_drops(state: &mut State) {
    state.end_tab_drop();
    state.hide_snap_outline();
    crate::snapbarview::end(state);
    if let Interaction::Move { snap, .. } = &mut state.interaction {
        *snap = None;
    }
}

/// The memo is keyed on `w`'s owner chain top, so a shake or chord from a
/// window's dialog and one from the window itself undo each other.
fn shake(state: &mut State, w: WindowId, out: Option<Output>) {
    let home = state.home(w);
    let others = others(state, w, out.as_ref());
    let minimized = |x| state.win(x).is_some_and(|x| x.minimized);
    match crate::shake::toggle(state.wm.shake.memo.as_ref(), home, minimized, &others) {
        Toggle::Minimize(list) => {
            let mut done = Vec::new();
            state.bulk_minimize(&list, |state| {
                for &x in &list {
                    state.set_minimized(x, true);
                    if state.win(x).is_some_and(|x| x.minimized) {
                        done.push(x);
                    }
                }
            });
            log::info!("shake {w:?}: minimized {}", done.len());
            state.wm.shake.memo = Some(Memo {
                window: home,
                minimized: done,
            });
        }
        Toggle::Restore(list) => {
            log::info!("shake {w:?}: restoring {}", list.len());
            state.bulk_minimize(&list, |state| {
                for &x in &list {
                    state.set_minimized(x, false);
                }
            });
            state.wm.shake.memo = None;
            state.focus_window(w);
        }
        Toggle::Nothing => {}
    }
}

/// The windows a shake of `w` minimizes, bottom to top: task windows on
/// `out`, visible and not kept on top.
fn others(state: &State, w: WindowId, out: Option<&Output>) -> Vec<WindowId> {
    let home = state.home(w);
    let mut list: Vec<WindowId> = (state.task_windows().into_iter())
        .filter(|&x| x != home)
        .filter(|&x| {
            state.win(x).is_some_and(|x| {
                let r = x.frame_rect();
                let centre = (r.x + r.width / 2, r.y + r.height / 2);
                !x.hidden()
                    && !x.on_top
                    && !x.skips_taskbar()
                    && state
                        .output_at(f64::from(centre.0), f64::from(centre.1))
                        .as_ref()
                        == out
            })
        })
        .collect();
    let at = |x: &WindowId| state.focus_order.iter().position(|f| f == x);
    list.sort_by_key(at);
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Action;
    use crate::harness::{Harness, TestClient, Toplevel};

    /// Two side-by-side outputs with `[windows] shake` set to `on`.
    fn two_outputs(on: bool) -> (Harness, TestClient) {
        let text = format!("[windows]\nshake = {on}\n");
        let mut h = Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.add_output("TEST-1", 1024, 768, Some((0, 0)));
        h.add_output("TEST-2", 1024, 768, Some((1024, 0)));
        h.dispatch();
        let c = h.connect();
        (h, c)
    }

    /// Notepad, Explorer and Terminal on the first output, Clock on the second.
    fn four_toplevels(h: &mut Harness, c: &mut TestClient) -> [Toplevel; 4] {
        let all =
            ["notepad", "explorer", "terminal", "clock"].map(|id| h.map_toplevel(c, id, 300, 200));
        for (t, x) in all.iter().zip([100, 200, 300, 1124]) {
            h.state.move_to(t.id, x, 100);
        }
        all
    }

    fn four_windows(h: &mut Harness, c: &mut TestClient) -> [WindowId; 4] {
        four_toplevels(h, c).map(|t| t.id)
    }

    fn minimized(h: &Harness, w: WindowId) -> bool {
        h.state.win(w).is_some_and(|x| x.minimized)
    }

    /// A caption drag of `w` that turns three times 50 px apart around x = 400.
    fn shake_caption(h: &mut Harness, w: WindowId) {
        begin(&mut h.state, w, true);
        for x in [400.0, 450.0, 400.0, 450.0, 400.0] {
            motion(&mut h.state, w, Point::from((x, 120.0)));
        }
        h.state.wm.shake.drag = None;
    }

    #[test]
    fn the_chord_minimizes_the_others_on_the_focused_output_and_a_second_press_restores_them() {
        let (mut h, mut c) = two_outputs(true);
        let [notepad, explorer, terminal, clock] = four_windows(&mut h, &mut c);
        h.state.focus_window(notepad);
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(minimized(&h, explorer) && minimized(&h, terminal));
        assert!(!minimized(&h, notepad), "the focused window stays up");
        assert!(
            !minimized(&h, clock),
            "a window on the other output stays up"
        );
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(
            [notepad, explorer, terminal, clock]
                .iter()
                .all(|&w| !minimized(&h, w))
        );
        assert_eq!(h.state.focused, Some(notepad));
    }

    #[test]
    fn a_shake_after_the_chord_restores_what_the_chord_minimized() {
        let (mut h, mut c) = two_outputs(true);
        let [notepad, explorer, terminal, _] = four_windows(&mut h, &mut c);
        h.state.focus_window(notepad);
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(minimized(&h, explorer) && minimized(&h, terminal));
        shake_caption(&mut h, notepad);
        assert!(!minimized(&h, explorer) && !minimized(&h, terminal));
    }

    #[test]
    fn the_chord_after_a_shake_restores_what_the_shake_minimized() {
        let (mut h, mut c) = two_outputs(true);
        let [notepad, explorer, terminal, _] = four_windows(&mut h, &mut c);
        h.state.focus_window(notepad);
        shake_caption(&mut h, notepad);
        assert!(minimized(&h, explorer) && minimized(&h, terminal));
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(!minimized(&h, explorer) && !minimized(&h, terminal));
    }

    #[test]
    fn the_chord_does_nothing_with_no_window_focused_or_shake_off() {
        let (mut h, mut c) = two_outputs(true);
        let all = four_windows(&mut h, &mut c);
        h.state.focus_desktop();
        assert_eq!(h.state.focused, None);
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(all.iter().all(|&w| !minimized(&h, w)));

        let (mut h, mut c) = two_outputs(false);
        let all = four_windows(&mut h, &mut c);
        h.state.focus_window(all[0]);
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(all.iter().all(|&w| !minimized(&h, w)));
    }

    #[test]
    fn the_chord_from_a_closed_dialog_is_undone_from_its_owner() {
        let (mut h, mut c) = two_outputs(true);
        let [notepad, explorer, terminal, _] = four_toplevels(&mut h, &mut c);
        let find = h.map_dialog(&mut c, "notepad", Some(notepad), "", (200, 100));
        h.state.focus_window(find.id);
        assert_eq!(h.state.focused, Some(find.id));
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(minimized(&h, explorer.id) && minimized(&h, terminal.id));
        assert!(!minimized(&h, notepad.id), "the dialog's owner stays up");
        c.destroy(find);
        h.roundtrip(&mut c);
        h.state.focus_window(notepad.id);
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(!minimized(&h, explorer.id) && !minimized(&h, terminal.id));
    }

    #[test]
    fn the_chord_from_a_modal_undoes_a_shake_of_its_owner() {
        let (mut h, mut c) = two_outputs(true);
        let [notepad, explorer, terminal, _] = four_toplevels(&mut h, &mut c);
        let save = h.map_modal(&mut c, "notepad", notepad, (200, 100));
        shake_caption(&mut h, notepad.id);
        assert!(minimized(&h, explorer.id) && minimized(&h, terminal.id));
        h.state.focus_window(notepad.id);
        assert_eq!(h.state.focused, Some(save.id), "the modal has the keyboard");
        h.state.run_action(&Action::MinimizeOthers, 0);
        assert!(!minimized(&h, explorer.id) && !minimized(&h, terminal.id));
    }
}
