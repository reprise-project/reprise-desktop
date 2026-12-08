use super::layout::GRIP_W;
use super::*;
use crate::raster::Rect;

impl TaskbarLayout {
    /// Rows an auto-hidden bar leaves on its output: its inner edge, `REVEAL_LINE` thick.
    pub fn reveal_line(&self) -> Rect {
        let t = self.thickness();
        let h = REVEAL_LINE.min(t).max(0);
        match self.edge {
            Edge::Bottom => Rect::new(0, 0, self.width, h),
            Edge::Top => Rect::new(0, t - h, self.width, h),
            Edge::Left => Rect::new(t - h, 0, h, self.height),
            Edge::Right => Rect::new(0, 0, h, self.height),
        }
    }

    /// Where bar-local (x, y) lies along the task buttons, whatever its distance across the bar;
    /// None before the first or past the last.
    /// On a bar of rows, only the buttons in the row across from (x, y) count.
    pub fn along_tasks(&self, x: i32, y: i32) -> Option<AlongTasks> {
        let p = self.to_along(Rect::new(x, y, 1, 1));
        let rows = self.task_rows();
        let (at, row) = (p.x, rows.row_at(p.y));
        let spans: Vec<(usize, Rect)> = (self.along_rects(&self.tasks).into_iter().enumerate())
            .filter(|(_, r)| rows.row_at(r.y) == row)
            .collect();
        if let Some(&(i, _)) = spans.iter().find(|(_, r)| at >= r.x && at < r.right()) {
            return Some(AlongTasks::Button(i));
        }
        let first = spans.iter().map(|(_, r)| r.x).min()?;
        let last = spans.iter().map(|(_, r)| r.right()).max()?;
        (first..last).contains(&at).then_some(AlongTasks::Gap)
    }

    /// The cell under (x, y); a point between the screen edge and a cell, with nothing between them, takes that cell.
    /// On a bar of rows only the outermost row reaches the screen edge: an empty spot in a row
    /// above it is empty.
    pub fn hit(&self, x: i32, y: i32) -> TaskbarHit {
        let hit = self.hit_drawn(x, y);
        let last_row = self.row.0 + (self.rows - 1) * self.row_pitch;
        let past_rows = |x: i32, y: i32| self.to_along(Rect::new(x, y, 1, 1)).y >= last_row;
        let inside = |x: i32, y: i32| {
            x >= 0
                && x < self.width
                && y >= 0
                && y < self.height
                && (self.rows == 1 || past_rows(x, y))
        };
        if hit != TaskbarHit::Nothing || !inside(x, y) {
            return hit;
        }
        let (dx, dy) = match self.edge {
            Edge::Bottom => (0, -1),
            Edge::Top => (0, 1),
            Edge::Left => (1, 0),
            Edge::Right => (-1, 0),
        };
        let (mut wx, mut wy) = (x + dx, y + dy);
        while inside(wx, wy) {
            match self.hit_drawn(wx, wy) {
                TaskbarHit::Nothing => (wx, wy) = (wx + dx, wy + dy),
                TaskbarHit::Resize => break,
                hit => return hit,
            }
        }
        // Start stands in the first row, so the outermost row's empty spots under it, down to the
        // screen's corner, still open it.
        let along = self.to_along(Rect::new(x, y, 1, 1)).x;
        let start = self.to_along(self.start);
        if self.rows > 1 && along >= start.x && along < start.right() {
            return TaskbarHit::Start;
        }
        TaskbarHit::Nothing
    }

    fn hit_drawn(&self, x: i32, y: i32) -> TaskbarHit {
        if self.disc_past_bar().is_some_and(|d| d.contains(x, y)) && self.on_disc(x, y) {
            return TaskbarHit::Start;
        }
        if y < 0 || y >= self.height || x < 0 || x >= self.width {
            return TaskbarHit::Nothing;
        }
        if self.resize.is_some_and(|r| r.contains(x, y)) {
            return TaskbarHit::Resize;
        }
        if self.start.contains(x, y) {
            return TaskbarHit::Start;
        }
        // A drag's offered ^ cell or arrow lies over the bands' end.
        if self.chevron.is_some_and(|r| r.contains(x, y)) {
            return TaskbarHit::Chevron;
        }
        // A grip takes 2 px more each way along the bar, and the bar's
        // thickness but 2 px each side across it.
        let p = self.to_along(Rect::new(x, y, 1, 1));
        let t = self.thickness();
        for (i, g) in self.grips.iter().enumerate() {
            let g = self.to_along(*g);
            if p.x >= g.x - 2 && p.x < g.x + GRIP_W + 2 && p.y >= 2 && p.y < t - 2 {
                return TaskbarHit::Grip(i);
            }
        }
        for (i, r) in self.quick.iter().enumerate() {
            if r.contains(x, y) {
                return TaskbarHit::Quick(i);
            }
        }
        if self.quick_more.is_some_and(|r| r.contains(x, y)) {
            return TaskbarHit::QuickMore;
        }
        for (i, r) in self.pager.iter().enumerate() {
            if r.contains(x, y) {
                return TaskbarHit::Pager(i);
            }
        }
        if self.clock.contains(x, y) {
            return TaskbarHit::Clock;
        }
        if self.meter.is_some_and(|r| r.contains(x, y)) {
            return TaskbarHit::Meter;
        }
        if self.show_desktop.is_some_and(|r| r.contains(x, y)) {
            return TaskbarHit::ShowDesktop;
        }
        for (i, r) in self.tray.iter().enumerate() {
            if r.contains(x, y) {
                return TaskbarHit::Tray(i);
            }
        }
        for (i, r) in self.tasks.iter().enumerate() {
            if r.contains(x, y) {
                return TaskbarHit::Task(i);
            }
        }
        if self.more.is_some_and(|r| r.contains(x, y)) {
            return TaskbarHit::More;
        }
        TaskbarHit::Nothing
    }

    /// Disc rows past the bar's screen-side edge (`disc_hang`); None for a disc inside the bar.
    pub fn disc_past_bar(&self) -> Option<Rect> {
        let d = self.start_disc?;
        let y = match self.edge {
            Edge::Bottom => -self.disc_hang,
            Edge::Top => self.height,
            Edge::Left | Edge::Right => return None,
        };
        (self.disc_hang > 0).then(|| Rect::new(d.x, y, d.width, self.disc_hang))
    }

    /// Rect of the orb's own buffer: the rows past the bar and, while its menu is open, the Start rect too.
    pub fn start_orb(&self, held: bool) -> Option<Rect> {
        self.start_above
            .map(|a| if held { a.union(&self.start) } else { a })
    }

    pub fn on_disc(&self, x: i32, y: i32) -> bool {
        self.start_disc.is_some_and(|d| {
            // Doubled, so the half-pixel centres stay whole.
            let (dx, dy) = (
                2 * x + 1 - (2 * d.x + d.width),
                2 * y + 1 - (2 * d.y + d.height),
            );
            dx * dx + dy * dy <= d.width * d.width
        })
    }
}

/// Gap among `rects` that x falls in: 0 before the first, `rects.len()` after the last.
pub fn slot_at(rects: &[Rect], x: i32) -> usize {
    rects.iter().filter(|r| x >= r.x + r.width / 2).count()
}
