use super::super::{ClickKind, TrayCommand, TrayEvent, TrayItem, bar_cell, headless};
use super::item_cells;
use crate::harness::Harness;
use crate::input::BTN_LEFT;
use reprisekit::controls::traycustomize::Behaviour;
use reprisekit::raster::Rect;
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
    let items: Vec<(&str, &str, bool)> = items.iter().map(|(id, key)| (*id, *key, false)).collect();
    tray_of(Harness::new(), &items)
}

/// A tray under `interface` with overflow on, its items (id, passive): the passive ones wait
/// behind the ^ cell or arrow.
fn overflow(interface: &str, items: &[(&str, bool)]) -> Row {
    overflow_with(interface, "", items)
}

/// `overflow` with more `[taskbar]` lines.
fn overflow_with(interface: &str, taskbar: &str, items: &[(&str, bool)]) -> Row {
    let text = format!(
        "[appearance]\ninterface = \"{interface}\"\n[taskbar]\ntray_overflow = true\n{taskbar}"
    );
    let config = crate::config::Config::parse(&text).expect("config");
    let items: Vec<(&str, &str, bool)> = items.iter().map(|(id, p)| (*id, *id, *p)).collect();
    tray_of(Harness::with_config(config), &items)
}

/// `h`'s tray with items (id, key, passive).
fn tray_of(h: Harness, items: &[(&str, &str, bool)]) -> Row {
    tray_on(h, 1024, items)
}

/// `tray_of` on an output `width` px wide.
fn tray_on(mut h: Harness, width: i32, items: &[(&str, &str, bool)]) -> Row {
    h.output("TEST-1", width, 768);
    h.state.persisted = Some(Default::default());
    let (tx, wake, heard) = headless(&mut h.state);
    let mut r = Row { h, heard, tx, wake };
    let added = items.iter().map(|(id, key, passive)| {
        TrayEvent::Added(TrayItem {
            id: (*id).into(),
            key: (*key).into(),
            passive: *passive,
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

    fn hidden(&self) -> Vec<&str> {
        let tray = self.h.state.tray.as_ref().expect("the tray");
        tray.hidden.iter().map(|i| i.id.as_str()).collect()
    }

    /// The middle of the bar's ^ cell or tray arrow.
    fn chevron(&self) -> (f64, f64) {
        let s = &self.h.state;
        let bar = &s.bars[0];
        let r = bar.layout.chevron.expect("the ^ cell");
        let r = bar_cell(s.bar_drawn(&bar.output).shown, r);
        (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
    }

    /// Opens the hidden icons' flyout from the bar's ^ cell.
    fn open_flyout(&mut self) {
        let bar = self.h.state.bars[0].tree;
        crate::trayflyout::chevron_press(&mut self.h.state, bar, BTN_LEFT, None);
        assert!(crate::trayflyout::open_on(&self.h.state).is_some(), "open");
    }

    /// A left press on flyout cell `i`.
    fn press_in_flyout(&mut self, i: usize) {
        let (x, y) = crate::trayflyout::cell_middle(&self.h.state, i).expect("the cell");
        self.h.pointer_to(x, y);
        self.h.button(BTN_LEFT, true);
    }

    /// The middle of bar cell `cell` (an index into the layout's tray cells).
    fn cell(&self, cell: usize) -> (f64, f64) {
        let s = &self.h.state;
        let bar = &s.bars[0];
        let r = bar_cell(s.bar_drawn(&bar.output).shown, bar.layout.tray[cell]);
        (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
    }

    /// The middle of the bar's tray well.
    fn well(&self) -> (f64, f64) {
        let s = &self.h.state;
        let bar = &s.bars[0];
        let r = bar_cell(s.bar_drawn(&bar.output).shown, bar.layout.notification);
        (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
    }

    /// Opens the run of hidden icons behind the tray arrow, at once.
    fn open_run(&mut self) {
        let tree = self.h.state.bars[0].tree;
        self.h.state.config.effects.reduce_motion = true;
        if !self.h.state.bars[0].tray_open {
            crate::trayreveal::toggle(&mut self.h.state, tree);
        }
        assert!(
            self.h.state.bars[0].layout.tray_hidden > 0,
            "the run is open"
        );
    }

    fn choice(&self, key: &str) -> Option<Behaviour> {
        let tray = self.h.state.tray.as_ref().expect("the tray");
        tray.choices.get(key).map(|r| r.behaviour)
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
            cell: Some(start),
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
            cell: Some(start + 1),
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
    assert_eq!(r.drawn().and_then(|d| d.cell), Some(start + 2));
    r.send(vec![TrayEvent::Removed("a".into())]);
    let drawn = r.drawn();
    assert_eq!(
        drawn.and_then(|d| d.cell),
        Some(start + 1),
        "c is second now"
    );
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

#[test]
fn an_icon_dropped_on_the_chevron_or_arrow_hides_and_keeps_the_choice() {
    for (interface, file) in [
        ("glass", "tray-hide-glass.toml"),
        ("classic", "tray-hide-classic.toml"),
    ] {
        let own = crate::harness::scratch().join(file);
        crate::state::OWN_PATH.set(Some(own.clone()));
        let mut r = overflow(interface, &[("a", false), ("b", false), ("p", true)]);
        assert_eq!(r.hidden(), ["p"], "{interface}");
        let (cx, cy) = r.chevron();
        r.drag(1, (cx, cy));
        assert_eq!(r.drawn().map(|d| d.gap), Some(None), "{interface}: no line");
        assert!(
            r.h.state.bars[0].tray_drop_hides,
            "{interface}: the ^ draws held"
        );
        r.h.button(BTN_LEFT, false);
        assert_eq!(r.shown(), ["a"], "{interface}");
        assert_eq!(
            r.hidden(),
            ["b", "p"],
            "{interface}: b keeps its place in the order"
        );
        assert_eq!(r.choice("b"), Some(Behaviour::Hide), "{interface}");
        assert!(!r.h.state.bars[0].tray_drop_hides, "{interface}");
        assert!(r.clicks().is_empty(), "{interface}: a drag never activates");
        crate::state::flush();
        let saved = crate::state::load_from(&own);
        let kept = saved.tray_icons.get("b").map(|c| c.behaviour);
        assert_eq!(kept, Some(Behaviour::Hide), "{interface}");
    }
}

#[test]
fn an_icon_dragged_from_the_flyout_to_a_gap_shows_there_and_keeps_both() {
    let own = crate::harness::scratch().join("tray-show-from-flyout.toml");
    crate::state::OWN_PATH.set(Some(own.clone()));
    let mut r = overflow("glass", &[("a", false), ("b", false), ("p", true)]);
    r.open_flyout();
    let start = item_cells(&r.h.state, &r.h.state.bars[0]).start;
    let (ax, ay) = r.at(0);
    let (bx, _) = r.at(1);
    r.press_in_flyout(0);
    r.h.pointer_to((ax + bx) / 2.0, ay);
    assert_eq!(
        r.drawn(),
        Some(TrayDrag {
            cell: None,
            gap: Some(start + 1)
        }),
        "the line stands between a and b"
    );
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "p", "b"]);
    assert!(r.hidden().is_empty());
    assert_eq!(r.choice("p"), Some(Behaviour::Show));
    assert!(r.clicks().is_empty(), "a drag never activates");
    crate::state::flush();
    let saved = crate::state::load_from(&own);
    assert_eq!(
        saved.tray_row,
        Some(vec!["a".into(), "p".into(), "b".into()])
    );
    let kept = saved.tray_icons.get("p").map(|c| c.behaviour);
    assert_eq!(kept, Some(Behaviour::Show));
}

#[test]
fn a_click_in_the_flyout_activates_on_the_release() {
    let mut r = overflow("glass", &[("a", false), ("p", true)]);
    r.open_flyout();
    r.press_in_flyout(0);
    assert!(r.clicks().is_empty(), "nothing on the press");
    assert!(
        crate::trayflyout::open_on(&r.h.state).is_some(),
        "still open"
    );
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.clicks(), [("p".to_string(), ClickKind::Activate)]);
    assert!(
        crate::trayflyout::open_on(&r.h.state).is_none(),
        "the click closes it"
    );

    r.open_flyout();
    r.press_in_flyout(0);
    let (x, y) = crate::trayflyout::cell_middle(&r.h.state, 0).unwrap();
    r.h.pointer_to(x, y - 5.0);
    r.h.pointer_to(x, y);
    r.h.button(BTN_LEFT, false);
    assert!(
        r.clicks().is_empty(),
        "a drag past the distance never activates"
    );
    assert_eq!(r.hidden(), ["p"]);
}

#[test]
fn escape_or_a_release_off_the_row_leaves_a_flyout_icon_hidden() {
    let mut r = overflow("glass", &[("a", false), ("p", true)]);
    r.open_flyout();
    let (ax, ay) = r.at(0);
    r.press_in_flyout(0);
    r.h.pointer_to(ax - 4.0, ay);
    assert!(r.drawn().is_some_and(|d| d.gap.is_some()));
    r.h.key(KEY_ESC, true);
    r.h.key(KEY_ESC, false);
    assert_eq!(r.drawn(), None, "Escape takes the line down");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.hidden(), ["p"]);
    assert!(
        crate::trayflyout::open_on(&r.h.state).is_some(),
        "the flyout stays"
    );

    r.press_in_flyout(0);
    r.h.pointer_to(ax, ay - 300.0);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.hidden(), ["p"]);
    assert_eq!(r.choice("p"), None, "nothing kept");
    assert!(r.clicks().is_empty());
}

#[test]
fn a_drag_with_nothing_hidden_lays_out_the_chevron_or_arrow_to_hide_on() {
    for interface in ["glass", "classic"] {
        let mut r = overflow(interface, &[("a", false), ("b", false)]);
        assert_eq!(
            r.h.state.bars[0].layout.chevron, None,
            "{interface}: nothing hidden"
        );
        let (ax, ay) = r.at(0);
        r.drag(1, (ax + 10.0, ay));
        assert!(
            r.h.state.bars[0].layout.chevron.is_some(),
            "{interface}: offered"
        );
        assert_eq!(r.at(0), (ax, ay), "{interface}: the row stays put");
        r.h.key(KEY_ESC, true);
        r.h.key(KEY_ESC, false);
        r.h.button(BTN_LEFT, false);
        assert_eq!(
            r.h.state.bars[0].layout.chevron, None,
            "{interface}: gone on Escape"
        );

        r.drag(1, (ax + 10.0, ay));
        let (cx, cy) = r.chevron();
        r.h.pointer_to(cx, cy);
        assert!(r.h.state.bars[0].tray_drop_hides, "{interface}: drawn held");
        r.h.button(BTN_LEFT, false);
        assert_eq!(r.shown(), ["a"], "{interface}");
        assert_eq!(r.hidden(), ["b"], "{interface}");
        assert_eq!(r.choice("b"), Some(Behaviour::Hide), "{interface}");
        assert!(
            r.h.state.bars[0].layout.chevron.is_some(),
            "{interface}: b is behind it"
        );
    }
}

#[test]
fn the_only_icon_hidden_by_drag_drags_back_out_into_the_empty_row() {
    let mut r = overflow("glass", &[("a", false)]);
    let (ax, ay) = r.at(0);
    r.drag(0, (ax - 10.0, ay));
    let (cx, cy) = r.chevron();
    r.h.pointer_to(cx, cy);
    r.h.button(BTN_LEFT, false);
    assert!(r.shown().is_empty());
    r.open_flyout();
    r.press_in_flyout(0);
    let (wx, wy) = r.well();
    r.h.pointer_to(wx, wy);
    let start = item_cells(&r.h.state, &r.h.state.bars[0]).start;
    assert_eq!(
        r.drawn().and_then(|d| d.gap),
        Some(start),
        "the empty row's gap"
    );
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a"]);
    assert_eq!(r.choice("a"), Some(Behaviour::Show));
}

#[test]
fn a_drop_while_customize_is_open_survives_its_ok() {
    use crate::dialog::Outcome;
    let mut r = overflow("glass", &[("a", false), ("b", false), ("p", true)]);
    super::super::customize(&mut r.h.state);
    let (ax, ay) = r.at(0);
    r.drag(1, (ax + 10.0, ay));
    let (cx, cy) = r.chevron();
    r.h.pointer_to(cx, cy);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.choice("b"), Some(Behaviour::Hide));
    let view = r.h.state.dialogs.views.last_mut().expect("Customize");
    let picked = view.dialog.tray_mut().expect("Customize").choices();
    assert!(
        picked.behaviours.contains(&("b".into(), Behaviour::Hide)),
        "the row shows the drop"
    );
    r.h.state.apply_dialog(Outcome::TrayChoices(picked));
    assert_eq!(r.choice("b"), Some(Behaviour::Hide), "OK keeps the drop");
    assert_eq!(r.hidden(), ["b", "p"]);
}

#[test]
fn the_classic_run_hides_on_its_cells_shows_out_of_them_and_clicks_on_the_release() {
    let mut r = overflow("classic", &[("a", false), ("b", false), ("p", true)]);
    r.open_run();
    let (px, py) = r.cell(0);
    r.h.pointer_to(px, py);
    r.h.button(BTN_LEFT, true);
    assert!(r.clicks().is_empty(), "nothing on the press");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.clicks(), [("p".to_string(), ClickKind::Activate)]);

    r.open_run();
    let (px, py) = r.cell(0);
    r.drag(0, (px, py));
    assert!(r.h.state.bars[0].tray_drop_hides, "a run cell takes a hide");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["b"]);
    assert_eq!(r.choice("a"), Some(Behaviour::Hide));

    r.open_run();
    let p = (0..r.h.state.bars[0].layout.tray_hidden)
        .find(|&c| {
            let t = r.h.state.tray.as_ref().unwrap();
            let b = &r.h.state.bars[0];
            t.item_at(&super::super::row_of(&r.h.state, &b.layout), c)
                .is_some_and(|i| i.id == "p")
        })
        .expect("p's run cell");
    let (px, py) = r.cell(p);
    let (bx, by) = r.at(0);
    r.h.pointer_to(px, py);
    r.h.button(BTN_LEFT, true);
    r.h.pointer_to(bx + 6.0, by);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["b", "p"], "p shows after b");
    assert_eq!(r.choice("p"), Some(Behaviour::Show));
    assert!(r.clicks().is_empty(), "a drag never activates");
}

#[test]
fn a_muted_icon_dragged_out_of_the_flyout_shows_with_its_balloons() {
    let mut r = overflow("glass", &[("a", false), ("m", false)]);
    super::super::customize::pick(&mut r.h.state, "m".into(), Behaviour::Mute);
    assert_eq!(r.hidden(), ["m"]);
    r.open_flyout();
    r.press_in_flyout(0);
    let (ax, ay) = r.at(0);
    r.h.pointer_to(ax + 6.0, ay);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "m"]);
    assert_eq!(r.choice("m"), Some(Behaviour::Show));
}

#[test]
fn the_line_goes_when_the_held_icon_goes() {
    let mut r = row(&["a", "b", "c"]);
    let (cx, cy) = r.at(2);
    r.drag(0, (cx + 4.0, cy));
    assert!(r.drawn().is_some_and(|d| d.gap.is_some()));
    r.send(vec![TrayEvent::Removed("a".into())]);
    assert_eq!(r.drawn().and_then(|d| d.gap), None);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["b", "c"]);
}

#[test]
fn on_a_glass_side_bar_a_short_drag_of_the_first_icon_hides_it_only_on_the_offered_cell() {
    let mut r = overflow_with(
        "glass",
        "position = \"left\"\n",
        &[("a", false), ("b", false)],
    );
    let before = r.h.state.bars[0].layout.clone();
    assert!(before.edge.is_side());
    assert_eq!(before.chevron, None, "nothing hidden");
    let (ax, ay) = r.at(0);
    r.drag(0, (ax, ay - 6.0));
    let l = &r.h.state.bars[0].layout;
    assert!(l.chevron.is_some(), "offered");
    assert_eq!(
        (&l.tray, &l.tasks, l.clock),
        (&before.tray, &before.tasks, before.clock),
        "the icons, the task band and the clock stay put"
    );
    assert!(!r.h.state.bars[0].tray_drop_hides, "not over the ^ cell");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "b"]);
    assert_eq!(r.choice("a"), None, "nothing kept");
    assert_eq!(r.h.state.bars[0].layout.chevron, None, "gone with the drag");

    r.drag(0, (ax, ay - 6.0));
    let (cx, cy) = r.chevron();
    r.h.pointer_to(cx, cy);
    assert!(r.h.state.bars[0].tray_drop_hides, "drawn held");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["b"]);
    assert_eq!(r.choice("a"), Some(Behaviour::Hide));
}

#[test]
fn a_flyout_icon_that_turns_active_while_held_still_keeps_show_on_the_drop() {
    let mut r = overflow(
        "glass",
        &[("a", false), ("b", false), ("p", true), ("q", true)],
    );
    r.open_flyout();
    r.press_in_flyout(0);
    let (ax, ay) = r.at(0);
    r.h.pointer_to(ax + 6.0, ay);
    r.send(vec![TrayEvent::Updated(TrayItem {
        id: "p".into(),
        key: "p".into(),
        passive: false,
        ..Default::default()
    })]);
    assert_eq!(r.hidden(), ["q"], "p shows on its own");
    assert_eq!(r.shown(), ["a", "b", "p"]);
    let (ax, ay) = r.at(0);
    r.h.pointer_to(ax + 6.0, ay);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a", "p", "b"]);
    assert_eq!(
        r.choice("p"),
        Some(Behaviour::Show),
        "hidden at the press, so the drop keeps Show"
    );
}

#[test]
fn a_drop_on_the_offered_arrow_over_a_squeezed_quick_launch_band_hides() {
    let mut r = overflow("classic", &[("a", false), ("b", false)]);
    r.h.state.quicklaunch = (0..60)
        .map(|i| {
            let file = format!("q{i}.desktop");
            let text = format!("[Desktop Entry]\nType=Application\nName={file}\nExec=run\n");
            let id = file.parse().unwrap();
            crate::quicklaunch::QuickItem {
                entry: crate::quicklaunch::parse(&text, &id, "foot", false).unwrap(),
                app: reprisefs::apps::parse_desktop(&text, &id),
                file,
            }
        })
        .collect();
    r.h.state.bar_shared.bands = reprisekit::taskbar::Bands {
        tasks_first: true,
        first_width: None,
    };
    let tree = r.h.state.bars[0].tree;
    r.h.state.redraw_taskbar(tree);
    r.h.dispatch();
    let (ax, ay) = r.at(0);
    r.drag(1, (ax + 10.0, ay));
    let s = &r.h.state;
    let l = &s.bars[0].layout;
    let cell = l.chevron.expect("offered");
    let band = l
        .quick_more
        .or(l.quick.last().copied())
        .expect("Quick Launch");
    let (x, y) = (cell.x, cell.y + cell.height / 2);
    assert!(band.contains(x, y), "the band's end lies under the arrow");
    let under = bar_cell(s.bar_drawn(&s.bars[0].output).shown, Rect::new(x, y, 1, 1));
    r.h.pointer_to(f64::from(under.x), f64::from(under.y));
    assert!(r.h.state.bars[0].tray_drop_hides, "drawn held");
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown(), ["a"]);
    assert_eq!(r.choice("b"), Some(Behaviour::Hide));
}

/// The bar of an output `width` px wide under `interface` with items a to h, h passive, `overflow` on or off.
fn narrow(interface: &str, width: i32, overflow: bool) -> Row {
    let text =
        format!("[appearance]\ninterface = \"{interface}\"\n[taskbar]\ntray_overflow = {overflow}");
    let config = crate::config::Config::parse(&text).expect("config");
    let items = ["a", "b", "c", "d", "e", "f", "g", "h"].map(|k| (k, k, k == "h"));
    tray_on(Harness::with_config(config), width, &items)
}

#[test]
fn a_200_px_bar_opens_the_icons_it_has_no_room_for_in_the_flyout_in_every_interface() {
    for interface in ["classic", "blue", "glass"] {
        for overflow in [true, false] {
            let mut r = narrow(interface, 200, overflow);
            let l = &r.h.state.bars[0].layout;
            let shown = if overflow { 7 } else { 8 };
            assert!(l.tray_folded > 0, "{interface}: some fold");
            let folded = l.tray_folded;
            let (x, y) = r.chevron();
            r.h.pointer_to(x, y);
            r.h.button(BTN_LEFT, true);
            r.h.button(BTN_LEFT, false);
            assert!(!r.h.state.bars[0].tray_open, "{interface}: no run");
            // The hidden item, if any, comes first and the folded ones follow it.
            let first = 8 - shown;
            assert!(
                crate::trayflyout::cell_middle(&r.h.state, first + folded - 1).is_some(),
                "{interface}: a cell for each"
            );
            assert!(crate::trayflyout::cell_middle(&r.h.state, first + folded).is_none());
            r.press_in_flyout(first);
            r.h.button(BTN_LEFT, false);
            let items = r.shown()[0].to_string();
            assert_eq!(r.clicks(), [(items, ClickKind::Activate)], "{interface}");
        }
    }
}

#[test]
fn an_icon_left_on_a_short_bar_takes_its_own_click_and_a_folded_one_drops_beside_it() {
    let mut r = narrow("classic", 280, false);
    let folded = r.h.state.bars[0].layout.tray_folded;
    assert!(
        (1..8).contains(&folded),
        "some stay on the bar: {folded} fold"
    );
    let (x, y) = r.at(0);
    r.h.pointer_to(x, y);
    r.h.button(BTN_LEFT, true);
    r.h.button(BTN_LEFT, false);
    let first = r.shown()[folded].to_string();
    assert_eq!(r.clicks(), [(first, ClickKind::Activate)]);

    r.open_flyout();
    r.press_in_flyout(0);
    let (x, y) = r.at(7 - folded);
    r.h.pointer_to(x + 6.0, y);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.shown().last(), Some(&"a"), "a moves past the last icon");
    assert_eq!(r.choice("a"), None, "a move alone picks nothing");
}

#[test]
fn a_drop_on_the_arrow_of_a_short_bar_hides_the_icon_only_with_overflow_on() {
    for overflow in [true, false] {
        let mut r = narrow("classic", 280, overflow);
        let to = r.chevron();
        r.drag(0, to);
        assert_eq!(r.h.state.bars[0].tray_drop_hides, overflow);
        r.h.button(BTN_LEFT, false);
        let hidden = ["a", "b", "c", "d", "e", "f", "g"]
            .into_iter()
            .filter(|k| r.choice(k) == Some(Behaviour::Hide))
            .count();
        assert_eq!(hidden, usize::from(overflow), "overflow {overflow}");
    }
}

#[test]
fn an_icon_that_calls_for_attention_stays_on_a_short_bar_and_takes_its_own_click() {
    let mut r = narrow("classic", 280, false);
    let folded = r.h.state.bars[0].layout.tray_folded;
    assert!((1..7).contains(&folded), "{folded} fold");
    r.send(vec![TrayEvent::Updated(TrayItem {
        id: "a".into(),
        key: "a".into(),
        needs_attention: true,
        ..Default::default()
    })]);
    assert_eq!(r.h.state.bars[0].layout.tray_folded, folded);
    let (x, y) = r.at(0);
    r.h.pointer_to(x, y);
    r.h.button(BTN_LEFT, true);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.clicks(), [("a".to_string(), ClickKind::Activate)]);
    r.open_flyout();
    r.press_in_flyout(0);
    r.h.button(BTN_LEFT, false);
    assert_eq!(r.clicks(), [("b".to_string(), ClickKind::Activate)]);
}
