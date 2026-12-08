use super::super::{ClickKind, TrayCommand, TrayEvent, TrayItem, bar_cell, headless};
use super::item_cells;
use crate::harness::Harness;
use crate::input::BTN_LEFT;
use reprisekit::taskbar::{TaskbarHit, TrayDrag};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::mpsc::Sender;

const KEY_ESC: u32 = 1;

/// A bar whose tray shows items `keys` in that order, and what the tray sends its items.
struct Row {
    h: Harness,
    heard: async_channel::Receiver<TrayCommand>,
    tx: Sender<TrayEvent>,
    wake: OwnedFd,
}

fn row(keys: &[&str]) -> Row {
    let items: Vec<(&str, &str)> = keys.iter().map(|k| (*k, *k)).collect();
    row_of(&items)
}

/// A row of items (id, key).
fn row_of(items: &[(&str, &str)]) -> Row {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.persisted = Some(Default::default());
    let (tx, wake, heard) = headless(&mut h.state);
    let mut r = Row { h, heard, tx, wake };
    let added = items.iter().map(|(id, key)| {
        TrayEvent::Added(TrayItem {
            id: (*id).into(),
            key: (*key).into(),
            ..Default::default()
        })
    });
    r.send(added.collect());
    r
}

impl Row {
    /// The tray thread sends `events`.
    fn send(&mut self, events: Vec<TrayEvent>) {
        for ev in events {
            self.tx.send(ev).expect("send");
        }
        // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
        let wrote = unsafe { libc::write(self.wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
        assert_eq!(wrote, 8);
        self.h.dispatch();
    }

    /// The middle of the cell showing item `n`.
    fn at(&self, n: usize) -> (f64, f64) {
        let s = &self.h.state;
        let bar = &s.bars[0];
        let cell = item_cells(s, bar).start + n;
        let r = bar_cell(s.bar_drawn(&bar.output).shown, bar.layout.tray[cell]);
        (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
    }

    fn shown(&self) -> Vec<&str> {
        let tray = self.h.state.tray.as_ref().expect("the tray");
        tray.items.iter().map(|i| i.id.as_str()).collect()
    }

    fn drawn(&self) -> Option<TrayDrag> {
        self.h.state.bars[0].tray_drag
    }

    fn clicks(&self) -> Vec<(String, ClickKind)> {
        std::iter::from_fn(|| self.heard.try_recv().ok())
            .filter_map(|c| match c {
                TrayCommand::Click { id, kind, .. } => Some((id, kind)),
                _ => None,
            })
            .collect()
    }

    /// A left press on item `n`, the pointer then at (`x`, `y`).
    fn drag(&mut self, n: usize, (x, y): (f64, f64)) {
        let (px, py) = self.at(n);
        self.h.pointer_to(px, py);
        self.h.button(BTN_LEFT, true);
        self.h.pointer_to(x, y);
    }
}

#[test]
fn a_drag_past_the_last_icon_moves_it_there_and_keeps_the_order() {
    let own = crate::harness::scratch().join("tray-drag-state.toml");
    crate::state::OWN_PATH.set(Some(own.clone()));
    let mut r = row(&["a", "b", "c"]);
    let start = item_cells(&r.h.state, &r.h.state.bars[0]).start;
    let (cx, cy) = r.at(2);
    r.drag(0, (cx + 4.0, cy));
    assert_eq!(
        r.drawn(),
        Some(TrayDrag {
            cell: start,
            gap: Some(start + 3)
        }),
        "a dims and the line stands after c"
    );
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["b", "c", "a"]);
    assert_eq!(r.drawn(), None, "the line goes");
    assert!(r.clicks().is_empty(), "a drag never activates");
    crate::state::flush();
    let saved = crate::state::load_from(&own);
    assert_eq!(
        saved.tray_row,
        Some(vec!["b".into(), "c".into(), "a".into()])
    );
    assert_eq!(
        saved.tray_order,
        ["a", "b", "c"],
        "first seen, as they came"
    );
}

#[test]
fn a_drag_to_the_first_gap_moves_the_icon_first() {
    let mut r = row(&["a", "b", "c"]);
    let (ax, ay) = r.at(0);
    r.drag(2, (ax - 3.0, ay));
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["c", "a", "b"]);
}

#[test]
fn a_click_that_moves_under_the_drag_distance_activates_on_the_release() {
    let mut r = row(&["a", "b"]);
    let (x, y) = r.at(1);
    r.drag(1, (x + 2.0, y));
    assert!(r.clicks().is_empty(), "nothing on the press");
    assert_eq!(r.drawn(), None, "no line under the drag distance");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.clicks(), [("b".to_string(), ClickKind::Activate)]);
    assert_eq!(r.shown(), ["a", "b"]);
}

#[test]
fn escape_or_a_release_off_the_row_leaves_the_icon_where_it_was() {
    let mut r = row(&["a", "b", "c"]);
    let (cx, cy) = r.at(2);
    r.drag(0, (cx + 4.0, cy));
    r.h.key(KEY_ESC, true);
    r.h.key(KEY_ESC, false);
    assert_eq!(r.drawn(), None, "Escape takes the line down");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "b", "c"]);

    r.drag(0, (cx + 4.0, cy));
    r.h.pointer_to(cx, cy - 200.0);
    assert_eq!(r.drawn().map(|d| d.gap), Some(None), "no line off the row");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "b", "c"]);
    assert!(r.clicks().is_empty());
}

#[test]
fn alt_and_an_arrow_move_the_focused_icon_and_the_focus_with_it() {
    use reprisekit::textedit::keysym::{LEFT, RIGHT};
    let mut r = row(&["a", "b", "c"]);
    let tree = r.h.state.bars[0].tree;
    let start = item_cells(&r.h.state, &r.h.state.bars[0]).start;
    r.h.state.focus_bar_item(tree, TaskbarHit::Tray(start));
    r.h.state.bar_key(RIGHT, crate::keys::MOD_ALT);
    assert_eq!(r.shown(), ["b", "a", "c"]);
    let at = r.h.state.bar_shared.keys.map(|k| k.at);
    assert_eq!(at, Some(TaskbarHit::Tray(start + 1)), "the focus follows a");
    r.h.state.bar_key(LEFT, crate::keys::MOD_ALT);
    r.h.state.bar_key(LEFT, crate::keys::MOD_ALT);
    assert_eq!(r.shown(), ["a", "b", "c"], "no further than the first cell");
    r.h.state.bar_key(RIGHT, 0);
    assert_eq!(
        r.shown(),
        ["a", "b", "c"],
        "a bare arrow only moves the focus"
    );
}

#[test]
fn a_held_click_stamps_the_tray_press_again_for_the_popup_it_opens() {
    let mut r = row(&["a", "b"]);
    let output = r.h.state.bars[0].output.clone();
    let (x, y) = r.at(1);
    r.drag(1, (x, y));
    crate::autohideview::age_tray_press(&mut r.h.state, std::time::Duration::from_secs(5));
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.clicks(), [("b".to_string(), ClickKind::Activate)]);
    assert!(
        crate::autohideview::would_hold_popup(&mut r.h.state, &output),
        "the popup of a click held 5 s keeps the bar up"
    );
}

#[test]
fn a_drop_among_items_of_one_program_keeps_them_together_in_place() {
    let mut r = row_of(&[("x1", "x"), ("x2", "x"), ("a", "a")]);
    let (x, y) = r.at(0);
    r.drag(1, (x - 3.0, y));
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["x1", "x2", "a"], "x stays before a");
    r.drag(2, (x - 3.0, y));
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "x1", "x2"]);
}

#[test]
fn a_wobble_across_the_row_still_clicks_and_a_release_off_the_icon_does_not() {
    let mut r = row(&["a", "b"]);
    let (x, y) = r.at(1);
    r.drag(1, (x, y + 4.0));
    assert_eq!(r.drawn(), None, "4 px across the bar is no drag");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.clicks(), [("b".to_string(), ClickKind::Activate)]);
    r.drag(1, (x, y - 200.0));
    r.h.button(BTN_LEFT, false);
    assert!(r.clicks().is_empty(), "released off the icon");
    assert_eq!(r.shown(), ["a", "b"]);
}

#[test]
fn no_line_stands_beside_the_held_icons_own_cell() {
    let mut r = row(&["a", "b", "c"]);
    let start = item_cells(&r.h.state, &r.h.state.bars[0]).start;
    let (bx, by) = r.at(1);
    let (ax, _) = r.at(0);
    r.drag(1, (ax + 2.0, by));
    assert_eq!(
        r.drawn(),
        Some(TrayDrag {
            cell: start + 1,
            gap: None
        }),
        "a drop here moves nothing: b only dims"
    );
    r.h.pointer_to(bx + 2.0, by);
    assert_eq!(r.drawn().map(|d| d.gap), Some(None));
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "b", "c"]);
    assert!(r.clicks().is_empty());
}

#[test]
fn the_line_and_the_dimmed_icon_follow_a_row_that_changes_mid_drag() {
    let mut r = row(&["a", "b", "c"]);
    let start = item_cells(&r.h.state, &r.h.state.bars[0]).start;
    let (bx, by) = r.at(1);
    r.drag(2, (bx - 3.0, by));
    assert_eq!(r.drawn().map(|d| d.cell), Some(start + 2));
    r.send(vec![TrayEvent::Removed("a".into())]);
    let drawn = r.drawn();
    assert_eq!(drawn.map(|d| d.cell), Some(start + 1), "c is second now");
    r.h.pointer_to(bx - 3.0, by);
    assert_eq!(
        r.drawn(),
        drawn,
        "the line already stands where a move puts it"
    );
}

#[test]
fn alt_and_an_arrow_on_a_cell_with_no_item_walk_the_focus() {
    use reprisekit::textedit::keysym::LEFT;
    let mut r = row(&["a", "b"]);
    r.h.state.notify.log.dnd = true;
    r.h.state.redraw_taskbars();
    let b = &r.h.state.bars[0];
    let (tree, cells, laid) = (b.tree, item_cells(&r.h.state, b), b.layout.tray.len());
    let other = (0..laid)
        .rfind(|c| !cells.contains(c))
        .expect("the bell's cell");
    let walk = |r: &mut Row, mods| {
        r.h.state.focus_bar_item(tree, TaskbarHit::Tray(other));
        r.h.state.bar_key(LEFT, mods);
        r.h.state.bar_shared.keys.map(|k| k.at)
    };
    let bare = walk(&mut r, 0);
    assert_ne!(bare, Some(TaskbarHit::Tray(other)), "a bare Left walks");
    assert_eq!(walk(&mut r, crate::keys::MOD_ALT), bare);
    assert_eq!(r.shown(), ["a", "b"]);
}

#[test]
fn alt_and_an_arrow_move_icons_sharing_a_key_from_either_end() {
    use reprisekit::textedit::keysym::{LEFT, RIGHT};
    let mut r = row_of(&[("x1", "x"), ("x2", "x"), ("a", "a")]);
    let b = &r.h.state.bars[0];
    let (tree, start) = (b.tree, item_cells(&r.h.state, b).start);
    r.h.state.focus_bar_item(tree, TaskbarHit::Tray(start));
    r.h.state.bar_key(RIGHT, crate::keys::MOD_ALT);
    assert_eq!(r.shown(), ["a", "x1", "x2"], "x1 takes x2 past a");
    let at = r.h.state.bar_shared.keys.map(|k| k.at);
    assert_eq!(
        at,
        Some(TaskbarHit::Tray(start + 1)),
        "the focus follows x1"
    );
    r.h.state.focus_bar_item(tree, TaskbarHit::Tray(start + 2));
    r.h.state.bar_key(LEFT, crate::keys::MOD_ALT);
    assert_eq!(r.shown(), ["x1", "x2", "a"], "x2 takes x1 back past a");
}
