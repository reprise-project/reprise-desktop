//! Dragging an unlocked taskbar: from empty bar space to another edge of
//! the output, or by its inner edge to a new size: a side bar's width, a
//! top or bottom bar's rows. The edge drag outlines the bar where it would
//! land (`State::outline_tree`) and leaves the bars where they are until
//! the release, which moves every output's bar. The size drag lays the bars
//! out at the dragged size while they reserve the old one
//! (`barplace::place_resizing`), so windows refit once, on the release. A
//! release applies `[taskbar]` as a reload of the file would
//! (`configwatch::reload`) and writes the key on the config writer thread,
//! so the reload the write brings finds nothing new.
//! Escape, or anything else that takes the pointer, drops a drag
//! unapplied.

use reprisescene::TreeId;
use toml_edit::Value;

use crate::compositor::State;
use crate::config::TaskbarConfig;
use crate::input::Interaction;
use crate::raster::Rect;

impl State {
    /// A left press on empty space of unlocked bar `tree`: held, until the
    /// pointer moves `desktop::DRAG_PX` away, then an edge drag.
    pub(crate) fn begin_bar_move(&mut self, tree: TreeId) {
        let p = self.pointer_location();
        self.interaction = Interaction::BarMove {
            bar: tree,
            p0: (p.x, p.y),
            target: None,
        };
    }

    /// The pointer moved during a drag of the bar: an edge drag aims at
    /// an edge (`bar_move_moved`), a size drag relays the bars out
    /// (`bar_size_moved`).
    pub(crate) fn bar_drag_moved(&mut self) {
        match self.interaction {
            Interaction::BarMove { bar, p0, target } => self.bar_move_moved(bar, p0, target),
            Interaction::BarSize { bar, grab } => self.bar_size_moved(bar, grab),
            _ => {}
        }
    }

    /// An edge drag's motion: past the slop it aims at the edge whose
    /// triangle holds the pointer on the output under it, with the `move`
    /// cursor and the outline there.
    fn bar_move_moved(
        &mut self,
        bar: TreeId,
        p0: (f64, f64),
        target: Option<reprisekit::taskbar::Edge>,
    ) {
        let p = self.pointer_location();
        let slop = f64::from(crate::desktop::DRAG_PX);
        if target.is_none() && (p.x - p0.0).abs() < slop && (p.y - p0.1).abs() < slop {
            return;
        }
        let Some(out) = self.output_at(p.x, p.y) else {
            return;
        };
        let b = self.layout_box(Some(&out));
        let edge = crate::barplace::edge_for(b, p.x, p.y);
        self.interaction = Interaction::BarMove {
            bar,
            p0,
            target: Some(edge),
        };
        if target.is_none() {
            self.set_cursor("move");
        }
        let (theme, tb) = (&self.config.theme, &self.config.taskbar);
        let t = crate::barplace::thickness(
            edge,
            &theme.metrics,
            &theme.taskbar_shape(),
            (tb.side_width, tb.rows),
            self.side_clock_w(),
            b,
        );
        self.show_bar_outline(crate::barplace::place(b, edge, t).shown);
    }

    /// A size drag's motion: the bars relay out at the width or rows the
    /// pointer gives the dragged bar's output, when that changed.
    fn bar_size_moved(&mut self, bar: TreeId, grab: i32) {
        let Some(output) = self.bar(bar).map(|b| b.output.clone()) else {
            return;
        };
        let p = self.pointer_location();
        let b = self.layout_box(Some(&output));
        let (theme, tb) = (&self.config.theme, &self.config.taskbar);
        let at = (p.x as i32, p.y as i32);
        let edge = tb.position;
        let size = if edge.is_side() {
            let shape = theme.taskbar_shape();
            let w = crate::barplace::dragged_width(edge, &theme.metrics, &shape, b, at, grab);
            (w, tb.rows)
        } else {
            let rows = crate::barplace::dragged_rows(edge, &theme.metrics, b, at, grab);
            (tb.side_width, rows)
        };
        if self.bar_shared.size_drag != Some(size) {
            self.bar_shared.size_drag = Some(size);
            self.redraw_taskbars();
        }
    }

    /// A left press on the inner edge of unlocked bar `tree`: the bars
    /// take the width or rows the pointer gives them until the release.
    pub(crate) fn begin_bar_size(&mut self, tree: TreeId) {
        let Some(output) = self.bar(tree).map(|b| b.output.clone()) else {
            return;
        };
        let p = self.pointer_location();
        let b = self.layout_box(Some(&output));
        let placed = self.bar_placement(&output);
        let depth = crate::barplace::depth(self.config.taskbar.position, b, p.x as i32, p.y as i32);
        self.interaction = Interaction::BarSize {
            bar: tree,
            grab: placed.thickness - depth,
        };
        self.set_cursor(crate::taskbar::size_cursor(self.config.taskbar.position));
    }

    /// The last button came up during a drag of the bar (`was`, already
    /// taken off `interaction`): an edge drag aimed at another edge moves
    /// every bar there; one released on its own edge, or before it
    /// started, does nothing. A size drag keeps the width or rows it gave,
    /// written as `side_width` or `rows` when it differs from the
    /// configured one.
    pub(crate) fn end_bar_drag(&mut self, was: Interaction) {
        self.hide_bar_outline();
        match was {
            Interaction::BarMove {
                target: Some(edge), ..
            } if edge != self.config.taskbar.position => {
                self.set_taskbar("position", Value::from(edge.name()), |t| t.position = edge);
            }
            Interaction::BarSize { bar, .. } => {
                let Some(size @ (w, rows)) = self.bar_shared.size_drag.take() else {
                    return;
                };
                // The dragged bar's output is gone: drop the drag.
                let Some(output) = self.bar(bar).map(|b| b.output.clone()) else {
                    self.redraw_taskbars();
                    return;
                };
                let b = self.layout_box(Some(&output));
                let (theme, tb) = (&self.config.theme, &self.config.taskbar);
                let live = crate::barplace::thickness(
                    tb.position,
                    &theme.metrics,
                    &theme.taskbar_shape(),
                    size,
                    self.side_clock_w(),
                    b,
                );
                // The configured size on the dragged bar's output.
                if self.bar_placement(&output).thickness == live {
                    self.redraw_taskbars();
                } else if tb.position.is_side() {
                    self.set_taskbar("side_width", Value::from(i64::from(w)), |t| {
                        t.side_width = w
                    });
                } else {
                    self.set_taskbar("rows", Value::from(i64::from(rows)), |t| t.rows = rows);
                }
            }
            _ => {}
        }
    }

    /// A drag of the bar cut short (`cancel_interaction`): nothing is
    /// applied; the outline goes and the bars take their configured
    /// size back.
    pub(crate) fn cancel_bar_drag(&mut self) {
        self.hide_bar_outline();
        if self.bar_shared.size_drag.take().is_some() {
            self.redraw_taskbars();
        }
    }

    /// Apply `change` to `[taskbar]` live, every bar, popup and window
    /// following as on a reload of the file, then write `name = value`
    /// into `config.toml` on the writer thread.
    pub(crate) fn set_taskbar(
        &mut self,
        name: &'static str,
        value: Value,
        change: impl FnOnce(&mut TaskbarConfig),
    ) {
        let mut cfg = self.config.clone();
        change(&mut cfg.taskbar);
        crate::configwatch::reload(self, cfg);
        let key = repriseconf::key("taskbar", name);
        crate::configwrite::save_value(&self.config_path, key, value);
    }

    /// Outline `r`, the bar's landing place; an unchanged one costs
    /// nothing.
    fn show_bar_outline(&mut self, r: Rect) {
        if self.bar_shared.outline.is_some_and(|(_, s)| s == r) {
            return;
        }
        self.hide_bar_outline();
        self.bar_shared.outline = self
            .outline_tree(r, reprisekit::classic::snapframe::BAR_BAND)
            .map(|t| (t, r));
        self.redraw_all();
    }

    fn hide_bar_outline(&mut self) {
        if let Some((tree, _)) = self.bar_shared.outline.take() {
            self.scene.destroy(tree);
            self.redraw_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::Harness;
    use crate::input::BTN_LEFT;
    use crate::raster::Rect;
    use smithay::output::Output;

    const ROW: i32 = 28;
    const KEY_ESC: u32 = 1;

    /// A desktop on an 800 x 600 output with its bottom bar unlocked.
    fn unlocked() -> (Harness, Output) {
        unlocked_with(crate::config::Config::default())
    }

    /// [`unlocked`] under `config`.
    fn unlocked_with(config: crate::config::Config) -> (Harness, Output) {
        let mut h = Harness::with_config(config);
        let out = h.output("TEST-1", 800, 600);
        h.state.toggle_taskbar_lock();
        h.dispatch();
        (h, out)
    }

    /// Press the bar's inner edge at x 400 and move the pointer to `y`.
    fn drag_edge_to(h: &mut Harness, out: &Output, y: f64) {
        let shown = h.state.bar_placement(out).shown;
        let edge = match h.state.config.taskbar.position {
            reprisekit::taskbar::Edge::Top => shown.bottom() - 1,
            _ => shown.y,
        };
        h.pointer_to(f64::from(shown.x + 400), f64::from(edge));
        h.button(BTN_LEFT, true);
        h.pointer_to(f64::from(shown.x + 400), y);
    }

    fn drawn_height(h: &Harness, out: &Output) -> i32 {
        h.state.bar_drawn(out).shown.height
    }

    #[test]
    fn a_dragged_edge_snaps_to_rows_and_writes_them_on_release() {
        let (mut h, out) = unlocked();
        // Its own file: the other drags write the shared scratch config.
        let dir = crate::harness::scratch().join("bardrag-snap");
        std::fs::create_dir_all(&dir).unwrap();
        h.state.config_path = dir.join("config.toml");
        assert_eq!(drawn_height(&h, &out), ROW);
        drag_edge_to(&mut h, &out, f64::from(600 - ROW - ROW / 2 + 1));
        assert_eq!(drawn_height(&h, &out), ROW, "short of half a row");
        h.pointer_to(400.0, f64::from(600 - 2 * ROW - ROW / 2 - 1));
        assert_eq!(
            drawn_height(&h, &out),
            3 * ROW,
            "the bar follows, in whole rows"
        );
        assert_eq!(
            h.state.config.taskbar.rows, 1,
            "nothing applies before the release"
        );
        h.button(BTN_LEFT, false);
        assert_eq!(h.state.config.taskbar.rows, 3);
        crate::configwrite::flush();
        let text = std::fs::read_to_string(&h.state.config_path).unwrap();
        assert!(text.contains("rows = 3"), "{text}");
    }

    #[test]
    fn escape_drops_a_rows_drag() {
        let (mut h, out) = unlocked();
        drag_edge_to(&mut h, &out, 500.0);
        assert!(drawn_height(&h, &out) > ROW);
        h.key(KEY_ESC, true);
        h.key(KEY_ESC, false);
        h.button(BTN_LEFT, false);
        assert_eq!(drawn_height(&h, &out), ROW);
        assert_eq!(h.state.config.taskbar.rows, 1);
    }

    #[test]
    fn a_locked_bar_keeps_its_rows() {
        let (mut h, out) = unlocked();
        h.state.toggle_taskbar_lock();
        h.dispatch();
        drag_edge_to(&mut h, &out, 500.0);
        h.button(BTN_LEFT, false);
        assert_eq!(drawn_height(&h, &out), ROW);
        assert_eq!(h.state.config.taskbar.rows, 1);
    }

    #[test]
    fn a_drag_stops_at_half_the_output() {
        let (mut h, out) = unlocked();
        drag_edge_to(&mut h, &out, 10.0);
        assert_eq!(drawn_height(&h, &out), 10 * ROW, "ten rows fit in 300 px");
        h.button(BTN_LEFT, false);
        assert_eq!(h.state.config.taskbar.rows, 10);
    }

    #[test]
    fn a_top_bar_drags_its_rows_down_by_its_foot() {
        let mut config = crate::config::Config::default();
        config.taskbar.position = reprisekit::taskbar::Edge::Top;
        let (mut h, out) = unlocked_with(config);
        drag_edge_to(&mut h, &out, f64::from(3 * ROW - 4));
        assert_eq!(drawn_height(&h, &out), 3 * ROW);
        h.button(BTN_LEFT, false);
        assert_eq!(h.state.config.taskbar.rows, 3);
        let shown = h.state.bar_placement(&out).shown;
        assert_eq!(
            (shown.y, shown.height),
            (0, 3 * ROW),
            "still on the top edge"
        );
    }

    #[test]
    fn a_shorter_output_shows_the_dragged_rows_up_to_its_own_half() {
        let (mut h, out) = unlocked();
        let short = h.output("TEST-2", 800, 200);
        assert_eq!(drawn_height(&h, &short), ROW);
        drag_edge_to(&mut h, &out, f64::from(600 - 5 * ROW));
        assert_eq!(drawn_height(&h, &out), 5 * ROW);
        assert_eq!(
            drawn_height(&h, &short),
            3 * ROW,
            "three rows fit in half of 200 px"
        );
        h.button(BTN_LEFT, false);
        assert_eq!(h.state.config.taskbar.rows, 5);
        assert_eq!(drawn_height(&h, &out), 5 * ROW);
        assert_eq!(drawn_height(&h, &short), 3 * ROW, "and keeps them capped");
    }

    #[test]
    fn an_auto_hidden_bar_stays_shown_through_a_rows_drag() {
        let mut config = crate::config::Config::default();
        config.taskbar.auto_hide = true;
        let (mut h, out) = unlocked_with(config);
        h.run_for(200);
        drag_edge_to(&mut h, &out, 300.0);
        let wait = crate::autohide::HIDE_DELAY.as_millis() as u64 + 200;
        h.run_for(wait);
        assert!(
            !h.state.bar_hide.headed_out(&out),
            "the pointer off the bar holds it while the drag lasts"
        );
        assert_eq!(h.state.bar_hide.drawn(&out), 0.0);
        h.button(BTN_LEFT, false);
        h.run_for(wait);
        assert!(
            h.state.bar_hide.headed_out(&out),
            "it hides after the release"
        );
    }

    #[test]
    fn windows_refit_to_the_new_rows_once_on_the_release() {
        let (mut h, out) = unlocked();
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.state.set_maximized(t.id, true);
        h.roundtrip(&mut c);
        let frame = |h: &Harness| h.state.win(t.id).expect("the window").frame_rect();
        let full = frame(&h);
        let usable = |h: &Harness| h.state.usable_area(Some(&out));
        assert_eq!(usable(&h), Rect::new(0, 0, 800, 600 - ROW));
        drag_edge_to(&mut h, &out, 500.0);
        h.roundtrip(&mut c);
        assert_eq!(usable(&h).height, 600 - ROW, "the old rows stay reserved");
        assert_eq!(frame(&h), full, "the window waits for the release");
        h.button(BTN_LEFT, false);
        h.roundtrip(&mut c);
        h.roundtrip(&mut c);
        assert_eq!(usable(&h).height, 600 - 4 * ROW);
        assert_eq!(
            frame(&h).bottom(),
            600 - 4 * ROW,
            "the window fits the new reserve"
        );
    }
}
