use super::*;
use crate::raster::Rect;
use crate::theme::Metrics;

/// Quick Launch button width at 100% text: 16 px icon, 3 px padding, 1 px frame each side. A
/// pager button is as wide. [`TaskbarShape::quick_w`] grows it with the icons.
pub const QUICK_W: i32 = 23;
/// Width at 100% text of the » cell ending a Quick Launch band too short for its buttons on a
/// Bottom or Top bar, growing with the icons; down a side bar it is a [`TaskbarShape::quick_w`] cell.
const QUICK_MORE_W: i32 = 14;
/// Width at 100% text of the » cell ending a Bottom or Top bar's task row too short for its
/// buttons, growing with the icons.
const TASK_MORE_W: i32 = 14;
const PAGER_GAP: i32 = 4;
/// Room a shared task button keeps round its icon before the row or column overflows.
const SHARED_PAD: i32 = 3;
const SIDE_TRAY_MARGIN: i32 = 2;
/// Px a side bar's Start keeps over and under its orb's disc.
const SIDE_ORB_AIR: i32 = 2;

/// Grip handle: 3 px wide, 18 px tall, 4 px before its band.
pub(super) const GRIP_W: i32 = 3;
const GRIP_H: i32 = 18;

pub const RESIZE_W: i32 = 3;
/// Gap between task buttons.
pub const TASK_GAP: i32 = 3;
const GRIP_GAP: i32 = 4;
const GRIP_LEAD: i32 = GRIP_W + GRIP_GAP;
/// After a band's content: locked, the next band starts 4 px on; unlocked, its grip sits 6 px on and its content 13 px on.
const BAND_GAP: i32 = 4;
const BAND_GAP_GRIP: i32 = 6 + GRIP_LEAD;
/// The task band's least length at 100% text, grown with the text as the task buttons are.
const TASKS_MIN_W: i32 = 66;

/// Room before the first band and round the tray on a bar with room for its live cells alone.
const TIGHT: i32 = 2;

/// What a bar is laid out with.
struct Parts {
    counts: TaskbarCounts,
    clock: Option<ClockText>,
    grips: bool,
}

/// What a bar too short for its parts gives up next.
#[derive(Clone, Copy)]
enum Give {
    Grips,
    /// One tray item goes behind the ^ cell or arrow.
    Fold,
    Meter,
    Quick,
    Pager,
    ShowDesktop,
    /// The last tray cell that is neither an item nor live is left out.
    Cell,
    Clock,
    Chevron,
    /// The room round the tray beyond [`TIGHT`].
    Margins,
    /// The live cells past the room are left out.
    Live,
}

impl Parts {
    /// Everything the bar can give up, in order.
    fn gives(&self) -> impl Iterator<Item = Give> + use<> {
        let live = self.counts.live.min(self.counts.tray);
        let items = self.counts.items.min(self.counts.tray - live);
        let cells = self.counts.tray - live - items;
        [Give::Grips]
            .into_iter()
            .chain(std::iter::repeat_n(Give::Fold, items))
            .chain([Give::Meter, Give::Quick, Give::Pager, Give::ShowDesktop])
            .chain(std::iter::repeat_n(Give::Cell, cells))
            .chain([Give::Clock, Give::Chevron, Give::Margins, Give::Live])
    }
}

struct Arranged {
    tools: i32,
    /// Length the tools band is laid in: its natural length, or less when shrunk.
    tools_len: i32,
    tasks: i32,
    tasks_end: i32,
    bands: Bands,
    grip: Option<i32>,
}

/// Lay the tools band (`tools`: least, natural length) and the task row from `band_x` to `limit` in `bands` order; the first is `first_width` long, clamped so the second keeps its least length. Without a dragged width the task row leaves the tools band whole.
fn arrange_bands(
    band_x: i32,
    limit: i32,
    tools: (i32, i32),
    task: (i32, i32),
    bands: Bands,
    locked: bool,
    tasks: usize,
) -> Arranged {
    if tools.1 == 0 {
        return Arranged {
            tools: band_x,
            tools_len: 0,
            tasks: band_x,
            tasks_end: limit,
            bands: Bands::default(),
            grip: None,
        };
    }
    let step = if locked { BAND_GAP } else { BAND_GAP_GRIP };
    // The task band gives up its least length before the tools lose theirs.
    let task_min = task.0.min(limit - band_x - step - tools.0).max(0);
    let (min, natural, second) = if bands.tasks_first {
        let second = if bands.first_width.is_some() {
            tools.0
        } else {
            tools.1
        };
        (task_min, task.1, second)
    } else {
        (tools.0, tools.1, 0)
    };
    let max = (limit - band_x - step - second).max(min);
    let w = bands.first_width.unwrap_or(natural).clamp(min, max);
    let end = band_x + w;
    let grip =
        (!locked && (tasks > 0 || bands.tasks_first) && end + step <= limit).then_some(end + 6);
    let laid = Bands {
        tasks_first: bands.tasks_first,
        first_width: Some(w),
    };
    if bands.tasks_first {
        Arranged {
            tools: end + step,
            tools_len: (limit - end - step).clamp(tools.0, tools.1),
            tasks: band_x,
            tasks_end: end.min(limit),
            bands: laid,
            grip,
        }
    } else {
        Arranged {
            tools: band_x,
            tools_len: w,
            tasks: end + step,
            tasks_end: limit,
            bands: laid,
            grip,
        }
    }
}

/// Where the tray row (less its 4 px lead) may start at the earliest so
/// `arrange_bands` still fits the tools band (`tools`: least, natural length)
/// whole, or as dragged when it comes first: `band_x` with no tools, else past
/// their smallest arrangement.
fn bands_floor(band_x: i32, tools: (i32, i32), task_min: i32, bands: Bands, locked: bool) -> i32 {
    if tools.1 == 0 {
        return band_x;
    }
    let step = if locked { BAND_GAP } else { BAND_GAP_GRIP };
    let first = match (bands.tasks_first, bands.first_width) {
        (true, _) => task_min + step + tools.1,
        (false, None) => tools.1 + step,
        (false, Some(w)) => w.clamp(tools.0, tools.1) + step,
    };
    band_x + first + 4
}

impl TaskbarLayout {
    pub fn compute(
        m: &Metrics,
        shape: &TaskbarShape,
        width: i32,
        locked: bool,
        counts: TaskbarCounts,
        clock_text_width: i32,
    ) -> Self {
        Self::compute_with(
            m,
            shape,
            width,
            locked,
            counts,
            clock_text_width,
            Bands::default(),
        )
    }

    pub fn compute_with(
        m: &Metrics,
        shape: &TaskbarShape,
        width: i32,
        locked: bool,
        counts: TaskbarCounts,
        clock_text_width: i32,
        bands: Bands,
    ) -> Self {
        let span = BarSpan {
            edge: Edge::Bottom,
            length: width,
            thickness: m.taskbar_height,
        };
        let clock = ClockText {
            time: clock_text_width,
            date: clock_text_width,
        };
        Self::compute_on(m, shape, span, locked, counts, clock, bands)
    }

    /// Lay the bar out along `span` in `shape`. Locked, the first band starts `start_gap` after Start and the second `BAND_GAP` after the first; unlocked, each band has a grip 7 px before its content. A Top bar is the Bottom bar turned over; a side bar is a column (see `column`). Without a clock (`None`) the tray runs to the bar's end.
    ///
    /// The task row takes the room the other parts leave. On a bar too short for those they give
    /// way in this order until none overlap: the grips, the tray items one by one, behind the ^
    /// cell or arrow ([`TaskbarLayout::tray_folded`]), the network meter, Quick Launch, the pager,
    /// Show desktop, the tray cells that cannot fold one by one from the last
    /// ([`TaskbarLayout::tray_dropped`]), the clock, the ^ cell or arrow, the margins round
    /// the tray and the live cells ([`TaskbarCounts::live`]) from the last.
    pub fn compute_on(
        m: &Metrics,
        shape: &TaskbarShape,
        span: BarSpan,
        locked: bool,
        counts: TaskbarCounts,
        clock: impl Into<Option<ClockText>>,
        bands: Bands,
    ) -> Self {
        let mut parts = Parts {
            counts,
            clock: clock.into(),
            grips: !locked,
        };
        let mut shape = *shape;
        let mut layout = Self::lay(m, &shape, span, &parts, bands);
        let mut all_cells = true;
        let (mut folded, mut dropped) = (0, 0);
        let mut give = parts.gives();
        while !layout.fits(&parts, all_cells) {
            let Some(next) = give.next() else { break };
            match next {
                Give::Grips => parts.grips = false,
                Give::Fold => {
                    let c = &mut parts.counts;
                    c.tray -= 1;
                    folded += 1;
                    // The folded items open with the hidden ones in the flyout, not in a run.
                    (c.chevron, c.hide_offer, c.hidden, c.reveal) = (true, false, 0, 0);
                }
                Give::Meter => parts.counts.meter = None,
                Give::Quick => parts.counts.quick = 0,
                Give::Pager => parts.counts.pager = 0,
                Give::ShowDesktop => parts.counts.show_desktop = false,
                Give::Cell => {
                    parts.counts.tray -= 1;
                    dropped += 1;
                }
                Give::Clock => parts.clock = None,
                Give::Chevron => (parts.counts.chevron, parts.counts.hide_offer) = (false, false),
                Give::Margins => {
                    shape.start_gap = shape.start_gap.min(TIGHT);
                    shape.well_lead = shape.well_lead.min(TIGHT);
                }
                Give::Live => all_cells = false,
            }
            layout = Self::lay(m, &shape, span, &parts, bands);
        }
        (layout.tray_folded, layout.tray_dropped) = (folded, dropped);
        layout.resize = (!locked).then(|| layout.resize_strip());
        layout
    }

    /// Along an unlocked bar's inner edge; on a Bottom or Top bar past Start, which keeps its own
    /// press.
    fn resize_strip(&self) -> Rect {
        let x = self.start.right();
        match self.edge {
            Edge::Bottom => Rect::new(x, 0, self.width - x, RESIZE_W),
            Edge::Top => Rect::new(x, self.height - RESIZE_W, self.width - x, RESIZE_W),
            Edge::Left => Rect::new(self.width - RESIZE_W, 0, RESIZE_W, self.height),
            Edge::Right => Rect::new(0, 0, RESIZE_W, self.height),
        }
    }

    /// Whether the parts beside the task row stand inside the bar clear of each other, with `all`
    /// the tray cells laid.
    fn fits(&self, parts: &Parts, all: bool) -> bool {
        let c = &parts.counts;
        let cells = self.tray.len() - self.tray_hidden;
        if all && (cells < c.tray || (c.chevron && self.chevron.is_none())) {
            return false;
        }
        let rects = self.fixed_parts(c.chevron);
        let bar = Rect::new(0, 0, self.width, self.height);
        rects.iter().enumerate().all(|(i, r)| {
            r.intersect(&bar) == *r && rects[..i].iter().all(|o| r.intersect(o).is_empty())
        })
    }

    /// The parts drawn beside the task row. The ^ cell or arrow a tray drag is offered lies over
    /// the bands' end, so it counts only as `chevron`.
    fn fixed_parts(&self, chevron: bool) -> Vec<Rect> {
        [self.start, self.clock]
            .into_iter()
            .chain(self.grips.iter().copied())
            .chain(self.pager.iter().copied())
            .chain(self.quick.iter().copied())
            .chain(self.quick_more)
            .chain(self.chevron.filter(|_| chevron))
            .chain(self.tray.iter().copied())
            .chain(self.meter)
            .chain(self.show_desktop)
            .filter(|r| !r.is_empty())
            .collect()
    }

    /// [`Self::compute_on`] with every one of `parts`, room or not.
    fn lay(m: &Metrics, shape: &TaskbarShape, span: BarSpan, parts: &Parts, bands: Bands) -> Self {
        let Parts {
            counts,
            clock,
            grips,
        } = *parts;
        let locked = !grips;
        let TaskbarCounts {
            quick: quick_count,
            pager: pager_count,
            tasks: task_count,
            tray: tray_count,
            show_desktop,
            chevron,
            hide_offer,
            hidden: counts_hidden,
            reveal,
            meter: meter_size,
            items: _,
            live: _,
        } = counts;
        if span.edge.is_side() {
            return Self::column(m, shape, span, locked, counts, clock, bands);
        }
        let (width, height) = (span.length, span.thickness);
        let rows = bar_rows(m, height);
        let lines = shape.bar_clock_lines(m, height);
        let clock_w = clock.map(|c| match lines {
            Some(_) => c.time.max(c.date),
            None => c.time,
        });
        let row_h = if rows > 1 { m.taskbar_height } else { height };
        // Below row 0, from its top: the extra rows' height.
        let more_rows = height - row_h;
        let btn_h = row_h - shape.button_top - shape.button_bottom;
        let strip = show_desktop.then(|| {
            let w = shape.show_desktop_width.unwrap_or(btn_h);
            let margin = if shape.well_full_height { 0 } else { 2 };
            Rect::new(width - margin - w, shape.button_top, w, btn_h + more_rows)
        });
        let end = strip.map_or(width, |r| r.x);
        let start_h = if shape.start.height == 0 {
            btn_h
        } else {
            (shape.start.height + shape.line_growth).min(row_h - shape.start.y)
        };
        let start_w = m.start_button_width.min(width - shape.start.x);
        // An orb on a bar of rows stands whole inside it, its disc centred down the bar.
        let orb_inside = shape.orb && rows > 1;
        let start = if orb_inside {
            Rect::new(shape.start.x, 0, start_w, height)
        } else {
            Rect::new(shape.start.x, shape.start.y, start_w, start_h)
        };
        let mut grips = Vec::new();
        let grip_y = shape.button_top + (btn_h - GRIP_H) / 2;
        let mut x = start.right() + shape.start_gap;
        if !locked {
            grips.push(Rect::new(x + 2, grip_y, GRIP_W, GRIP_H + more_rows));
            x += 2 + GRIP_LEAD;
        }
        let band_x = x;
        let cb = shape.clock;
        let clock_w = clock_w.map_or(0, |w| (w + cb.pad).max(cb.min_width));
        let clock_x = (end - cb.right - clock_w).max(band_x);
        let clock = Rect::new(clock_x, shape.button_top, clock_w, btn_h + more_rows);
        let icon = shape.tray_icon();
        let tray_y = shape.button_top + (btn_h - icon + i32::from(shape.tray_low)) / 2;
        // Right to left from 6 px before the clock: shown cells, then the hidden cells whole inside the open run, then the ^ cell or arrow. Cells that would reach the clock are left out.
        let pitch = icon + shape.tray_gap;
        let arrow = shape.tray_arrow.filter(|_| chevron);
        let shown_n = tray_count as i32;
        let (tail, gap) = tray_tail(shape, clock_w == 0, clock.x, end);
        let meter_y = shape.button_top + more_rows / 2;
        let meter = meter_size.map(|(w, _)| Rect::new(tail - gap - w, meter_y, w, btn_h));
        let foot = meter.map_or(tail - gap, |r| r.x - 4);
        let cell_x = |k: i32| foot - icon - k * pitch;
        let q = shape.quick_w();
        // On a bar of rows the cells take every row, in as few columns as hold them.
        let quick_w = ceil_div(quick_count as i32, rows) * q;
        let pager_gap = if quick_count > 0 && pager_count > 0 {
            PAGER_GAP
        } else {
            0
        };
        let pager_cols = ceil_div(pager_count as i32, rows);
        let pager_w = pager_cols * q;
        let tools_w = quick_w + pager_gap + pager_w;
        let tools_least = if quick_count > 0 {
            pager_w + pager_gap + QUICK_MORE_W + shape.icon_grow
        } else {
            tools_w
        };
        // A capped run stops short of the tools band, so the arrow is never under it.
        let tasks_min = shape.text.len(TASKS_MIN_W);
        let floor = bands_floor(band_x, (tools_least, tools_w), tasks_min, bands, locked);
        // Columns of tray cells from `foot` back to `from` with `lead` px before them.
        let cols_to =
            |from: i32, lead: i32| ((foot - from - lead - icon).div_euclid(pitch) + 1).max(0);
        let hidden = arrow.map_or(0, |a| {
            let room = if rows > 1 {
                cols_to(floor, a.gap + a.size.0) * rows - shown_n
            } else {
                (cell_x(shown_n - 1) - a.gap - a.size.0 - floor).max(0) / pitch
            };
            counts_hidden.min(room.max(0) as usize)
        });
        let run_width = reveal_width(shape, hidden);
        let open = reveal.clamp(0, run_width);
        let run = revealed(shape, hidden, reveal) as i32;
        let cell = |x: i32| Rect::new(x, tray_y, icon, icon);
        let mut rects: Vec<Rect> = Vec::new();
        if chevron || tray_count > 0 {
            match arrow {
                Some(a) => {
                    // The arrow sits `gap` before the first cell, but shut never past the row's foot.
                    let lead = cell_x(shown_n - 1);
                    let (w, h) = a.size;
                    let y = tray_y + (icon - h).div_euclid(2);
                    let x = (lead - a.gap - w - open).min(foot - w);
                    rects.push(Rect::new(x, y, w, h));
                    rects.extend((0..run).rev().map(|j| cell(lead - (j + 1) * pitch)));
                }
                None if chevron => rects.push(cell(cell_x(shown_n))),
                None => {}
            }
            rects.extend((0..shown_n).rev().map(|k| cell(cell_x(k))));
        }
        let mut tray: Vec<Rect> = if rows > 1 {
            // A grid keeps the first cells its columns hold, as a row keeps its first ones.
            let lead = arrow.map_or(i32::from(chevron) * pitch, |a| a.gap + a.size.0);
            let keep = usize::from(chevron) + (cols_to(band_x, lead) * rows) as usize;
            let cut = keep < rects.len();
            rects.truncate(keep);
            if chevron && let [only] = &mut rects[..] {
                if cut {
                    only.x = foot - only.width;
                }
                if only.x < band_x {
                    rects.clear();
                }
            }
            rects
        } else {
            let shift = rects.first().map_or(0, |r| (band_x - r.x).max(0));
            (rects.into_iter())
                .map(|r| Rect::new(r.x + shift, r.y, r.width, r.height))
                .take_while(|r| r.right() <= foot)
                .collect()
        };
        let chevron = if chevron && !tray.is_empty() {
            Some(tray.remove(0))
        } else {
            None
        };
        let tray_hidden = (run as usize).min(tray.len());
        let (chevron, tray) = if rows > 1 {
            let grid = TrayGrid {
                rows,
                row_h,
                pitch,
                foot,
            };
            grid.wrap(chevron, tray)
        } else {
            (chevron, tray)
        };
        let row_x = chevron.or(tray.first().copied()).map(|r| r.x);
        // 4 px before the tray row, or 6 px before the clock without a tray.
        let limit = match row_x {
            Some(x) => x - 4,
            None => foot,
        };
        let a = arrange_bands(
            band_x,
            limit,
            (tools_least, tools_w),
            (tasks_min, m.task_button_max_width),
            bands,
            locked,
            task_count,
        );
        if let Some(g) = a.grip {
            grips.push(Rect::new(g, grip_y, GRIP_W, GRIP_H + more_rows));
        }
        let pager_x = a.tools;
        // Cell `i` of a grid `cols` wide from `x0`, row by row.
        let grid_cell = |x0: i32, cols: i32, i: i32| {
            let (col, row) = (i % cols.max(1), i / cols.max(1));
            Rect::new(x0 + col * q, shape.button_top + row * row_h, q, btn_h)
        };
        let pager: Vec<Rect> = (0..pager_count as i32)
            .map(|i| grid_cell(pager_x, pager_cols, i))
            .collect();
        let quick_x = pager_x + pager_w + pager_gap;
        let quick_room = a.tools_len - pager_w - pager_gap;
        let more_w = QUICK_MORE_W + shape.icon_grow;
        // A band longer than its grid takes more columns and fewer rows; one too short ends its
        // last row in the » cell.
        let (cols, shown) = if quick_room >= quick_w {
            let cols = (quick_room / q).clamp(quick_w / q, quick_count as i32);
            (cols, quick_count)
        } else {
            let cols = (quick_room - more_w).max(0) / q;
            (cols, ((cols * rows) as usize).min(quick_count))
        };
        let quick: Vec<Rect> = (0..shown as i32)
            .map(|i| grid_cell(quick_x, if rows > 1 { cols } else { shown as i32 }, i))
            .collect();
        let quick_more = (shown < quick_count).then(|| {
            let (x, y) = if rows > 1 {
                (quick_x + cols * q, shape.button_top + (rows - 1) * row_h)
            } else {
                (quick_x + shown as i32 * q, shape.button_top)
            };
            Rect::new(x, y, more_w, btn_h)
        });
        // One well around the tray and clock, starting `well_lead` left of the ^ cell or first icon; full height in `well_full_height` shapes, else sunken in the button row.
        let lead = match (arrow, chevron) {
            (Some(a), Some(_)) => a.well_lead,
            _ => shape.well_lead,
        };
        let well_x = row_x
            .map(|x| x - lead)
            .unwrap_or(meter.map_or(clock.x, |r| r.x));
        let notification = if clock.width == 0 && row_x.is_none() && meter.is_none() {
            Rect::new(clock.x, clock.y, 0, 0)
        } else if shape.well_full_height {
            Rect::new(well_x, 0, end - well_x, height)
        } else {
            Rect::new(well_x, clock.y, clock.right() - well_x, clock.height)
        };
        // Offered, the ^ cell or arrow goes where a hidden item would lay it, over the well's lead
        // and the task band's end.
        let chevron = chevron.or_else(|| {
            let first = tray.first().filter(|_| hide_offer)?;
            let r = match shape.tray_arrow {
                Some(a) => {
                    let (w, h) = a.size;
                    Rect::new(first.x - a.gap - w, tray_y + (icon - h).div_euclid(2), w, h)
                }
                None => cell(first.x - pitch),
            };
            let r = Rect::new(r.x, r.y + (rows - 1) * row_h / 2, r.width, r.height);
            (r.x >= band_x).then_some(r)
        });
        let mut layout = TaskbarLayout {
            width,
            edge: Edge::Bottom,
            height,
            start,
            grips,
            quick,
            quick_more,
            pager,
            tasks: Vec::with_capacity(task_count),
            stacks: Vec::with_capacity(task_count),
            icons_only: false,
            chevron,
            tray,
            tray_hidden,
            tray_folded: 0,
            tray_dropped: 0,
            run_width,
            tray_arrow: shape.tray_arrow.is_some(),
            meter,
            tasks_x: a.tasks,
            tasks_end: a.tasks_end,
            band_x,
            row: (shape.button_top, btn_h),
            rows,
            row_pitch: row_h,
            button: btn_h,
            labels: true,
            more: None,
            resize: None,
            clock_lines: lines.filter(|_| clock.width > 0),
            bands: a.bands,
            clock,
            notification,
            show_desktop: strip,
            start_above: (shape.orb_rise)
                .filter(|_| !orb_inside)
                .map(|o| Rect::new(start.x, -o.reach, start.width, o.reach)),
            start_disc: (shape.orb_rise.filter(|o| o.rise > 0 || orb_inside)).map(|o| {
                let y = if orb_inside {
                    (height - o.diameter) / 2
                } else {
                    -o.rise
                };
                let x = start.x + (start.width - o.diameter) / 2;
                Rect::new(x, y, o.diameter, o.diameter)
            }),
            disc_hang: (shape.orb_rise)
                .filter(|_| !orb_inside)
                .map_or(0, |o| o.rise.max(0)),
        };
        layout.lay_tasks(m, shape, &vec![1; task_count], TaskRow::Shared);
        layout.on_edge(span.edge)
    }

    /// A side bar's column along `span`, in its own x/y: x across from its left, y down. From the top: Start, the bands (Quick Launch and pager in rows of [`TaskbarShape::quick_w`] cells, then the task row); at the foot the tray grid, the clock and the Show desktop strip. With an orb Start the grids are centred.
    fn column(
        m: &Metrics,
        shape: &TaskbarShape,
        span: BarSpan,
        locked: bool,
        counts: TaskbarCounts,
        clock: Option<ClockText>,
        bands: Bands,
    ) -> Self {
        let TaskbarCounts {
            quick: quick_count,
            pager: pager_count,
            tasks: task_count,
            tray: tray_count,
            show_desktop,
            chevron,
            hide_offer,
            hidden: counts_hidden,
            reveal,
            meter: meter_size,
            items: _,
            live: _,
        } = counts;
        let (t, len) = (span.thickness, span.length);
        let btn = m.taskbar_height - shape.button_top - shape.button_bottom;
        let (left, right) = if span.edge == Edge::Left {
            (shape.button_bottom, shape.button_top)
        } else {
            (shape.button_top, shape.button_bottom)
        };
        let room = (t - left - right).max(1);
        let (s_out, s_h) = shape.start_across(m);
        let sw = m.start_button_width.min(t);
        let sx = if shape.orb {
            (t - sw) / 2
        } else {
            let x = if span.edge == Edge::Left {
                s_out
            } else {
                t - s_out - sw
            };
            x.clamp(0, t - sw)
        };
        // An orb stands whole in a Start of its own height, whatever a row's height is.
        let disc_d = shape.orb_rise.map(|o| o.diameter);
        let start_h = disc_d.map_or(s_h, |d| d + 2 * SIDE_ORB_AIR);
        let start = Rect::new(sx, shape.start.x, sw, start_h);
        let mut grips = Vec::new();
        let gw = GRIP_H.min(room);
        let grip = |y: i32| Rect::new(left + (room - gw) / 2, y, gw, GRIP_W);
        let mut y = start.bottom() + shape.start_gap;
        if !locked {
            grips.push(grip(y + 2));
            y += 2 + GRIP_LEAD;
        }
        let band_y = y;
        let strip = show_desktop.then(|| {
            let h = shape.show_desktop_width.unwrap_or(btn);
            if shape.well_full_height {
                Rect::new(0, len - h, t, h)
            } else {
                Rect::new(left, len - 2 - h, room, h)
            }
        });
        let end = strip.map_or(len, |r| r.y);
        let cb = shape.clock;
        let date = clock.is_some_and(|c| c.date > 0 && c.date + cb.pad <= room);
        let clock_lines =
            date.then(|| shape.grown_lines(shape.two_line_clock.unwrap_or(SIDE_CLOCK_LINES)));
        let clock_h = match clock_lines {
            _ if clock.is_none() => 0,
            Some(l) => btn.max(l.height),
            None => btn,
        };
        let clock_r = Rect::new(left, (end - cb.right - clock_h).max(band_y), room, clock_h);
        // Start x of a grid: widest row centred with an orb, else on the row's left.
        let grid_x = |n: i32, per: i32, pitch: i32, gap: i32| {
            if shape.orb {
                left + (room - n.min(per) * pitch + gap) / 2
            } else {
                left
            }
        };
        let icon = shape.tray_icon();
        let pitch = icon + shape.tray_gap;
        let margin = if shape.orb {
            SIDE_TRAY_MARGIN
        } else {
            shape.side_tray_inset
        };
        let per_row = ((room - 2 * margin + shape.tray_gap) / pitch).max(1);
        let (tail, gap) = tray_tail(shape, clock_h == 0, clock_r.y, end);
        let meter = meter_size.map(|(_, h)| Rect::new(left, tail - gap - h, room, h));
        let foot = meter.map_or(tail - gap, |r| r.y - 4);
        // An open run lays the hidden cells ahead of the shown ones, so the grid grows up from the clock.
        let arrow = shape.tray_arrow.filter(|_| chevron);
        let q = shape.quick_w();
        let per_line = (room / q).max(1);
        let lines = |n: usize| n.div_ceil(per_line as usize) as i32 * q;
        let pager_gap = if quick_count > 0 && pager_count > 0 {
            PAGER_GAP
        } else {
            0
        };
        let tools = lines(quick_count) + pager_gap + lines(pager_count);
        let tools_least = if quick_count > 0 {
            lines(pager_count) + pager_gap + q
        } else {
            tools
        };
        let floor = bands_floor(band_y, (tools_least, tools), btn, bands, locked);
        let fit = arrow.map_or(0, |a| {
            let high = foot - floor - a.side_size.1 - a.side_gap;
            let rows = ((high + shape.tray_gap).max(0) / pitch) as usize;
            counts_hidden.min((rows * per_row as usize).saturating_sub(tray_count))
        });
        let run_width = reveal_width(shape, fit);
        let hidden = if reveal > 0 { fit } else { 0 };
        let (well_x, well_w) = if shape.well_full_height {
            (0, t)
        } else {
            (left, room)
        };
        // A ^ cell leads the grid; a tray arrow heads it `side_gap` over its first row and is left out if it would reach into the clock.
        let cells = (tray_count + hidden + usize::from(chevron && arrow.is_none())) as i32;
        let rows = (cells as usize).div_ceil(per_row as usize) as i32;
        let grid_h = (rows * pitch - shape.tray_gap).max(0);
        // The arrow with its foot at `bottom`.
        let arrow_at = |a: TrayArrow, bottom: i32| {
            let (w, h) = a.side_size;
            let w = w.unwrap_or(well_w - 4);
            let inner = if span.edge == Edge::Right {
                a.side_inset
            } else {
                0
            };
            Rect::new(
                well_x + inner + (well_w - a.side_inset - w) / 2,
                bottom - h,
                w,
                h,
            )
        };
        let arrow_r = arrow
            .map(|a| {
                let below = if cells > 0 { a.side_gap + grid_h } else { 0 };
                let r = arrow_at(a, foot - below);
                Rect::new(r.x, r.y.max(band_y), r.width, r.height)
            })
            .filter(|r| r.bottom() <= foot);
        let mut tray = Vec::with_capacity(cells as usize);
        let inset = if shape.orb { 0 } else { shape.side_tray_inset };
        if cells > 0 {
            let top = match (arrow, arrow_r) {
                (Some(a), Some(r)) => r.bottom() + a.side_gap,
                _ => (foot - grid_h).max(band_y),
            };
            let x0 = grid_x(cells, per_row, pitch, shape.tray_gap) + inset;
            for i in 0..cells {
                let r = Rect::new(
                    x0 + i % per_row * pitch,
                    top + i / per_row * pitch,
                    icon,
                    icon,
                );
                if r.bottom() > foot {
                    break;
                }
                tray.push(r);
            }
        }
        let chevron = if arrow.is_some() {
            arrow_r
        } else if chevron && !tray.is_empty() {
            Some(tray.remove(0))
        } else {
            None
        };
        let tray_hidden = hidden.min(tray.len());
        let row_y = chevron.or(tray.first().copied()).map(|r| r.y);
        let limit = match row_y {
            Some(y) => y - 4,
            None => foot,
        };
        let lead = arrow.map_or(shape.well_lead, |a| a.side_lead);
        let well_y = row_y.map_or(meter.map_or(clock_r.y, |r| r.y), |y| y - lead);
        let notification = if clock_h == 0 && row_y.is_none() && meter.is_none() {
            Rect::new(left, clock_r.y, 0, 0)
        } else if shape.well_full_height {
            Rect::new(0, well_y, t, (end - well_y).max(0))
        } else {
            Rect::new(left, well_y, room, clock_r.bottom() - well_y)
        };
        let a = arrange_bands(
            band_y,
            limit,
            (tools_least, tools),
            (btn, btn),
            bands,
            locked,
            task_count,
        );
        if let Some(g) = a.grip {
            grips.push(grip(g));
        }
        let cell = |top: i32, n: usize, i: usize| {
            let i = i as i32;
            Rect::new(
                grid_x(n as i32, per_line, q, 0) + i % per_line * q,
                top + i / per_line * q,
                q,
                q,
            )
        };
        let pager = (0..pager_count)
            .map(|i| cell(a.tools, pager_count, i))
            .collect();
        let quick_y = a.tools + lines(pager_count) + pager_gap;
        let fits = ((a.tools_len - lines(pager_count) - pager_gap) / q).max(1) as usize
            * per_line as usize;
        let shown = if fits >= quick_count {
            quick_count
        } else {
            fits - 1
        };
        let quick = (0..shown).map(|i| cell(quick_y, quick_count, i)).collect();
        let quick_more = (shown < quick_count).then(|| cell(quick_y, quick_count, shown));
        // Offered, the ^ cell or arrow goes in a row of its own ahead of the grid, over the well's
        // lead and the task band's end.
        let chevron = chevron.or_else(|| {
            let first = tray.first().filter(|_| hide_offer)?;
            let r = match shape.tray_arrow {
                Some(a) => arrow_at(a, first.y - a.side_gap),
                None => {
                    let x = grid_x(1, per_row, pitch, shape.tray_gap) + inset;
                    Rect::new(x, first.y - pitch, icon, icon)
                }
            };
            (r.y >= band_y).then_some(r)
        });
        let mut layout = TaskbarLayout {
            width: t,
            height: len,
            edge: span.edge,
            start,
            grips,
            quick,
            quick_more,
            pager,
            tasks: Vec::with_capacity(task_count),
            stacks: Vec::with_capacity(task_count),
            icons_only: false,
            chevron,
            tray,
            tray_hidden,
            tray_folded: 0,
            tray_dropped: 0,
            run_width,
            tray_arrow: shape.tray_arrow.is_some(),
            meter,
            clock: clock_r,
            notification,
            show_desktop: strip,
            more: None,
            resize: None,
            clock_lines,
            start_above: None,
            start_disc: disc_d.map(|d| Rect::new(sx + (sw - d) / 2, start.y + SIDE_ORB_AIR, d, d)),
            disc_hang: 0,
            tasks_x: a.tasks,
            tasks_end: a.tasks_end,
            band_x: band_y,
            row: (left, room),
            rows: 1,
            row_pitch: t,
            button: btn,
            labels: room >= shape.labelled.text_x + LABEL_ROOM,
            bands: a.bands,
        };
        layout.lay_tasks(m, shape, &vec![1; task_count], TaskRow::Shared);
        layout
    }

    /// `lay_tasks` on a side bar: one button per row, labelled when `labels`. When they do not fit they shrink to icon plus 3 px each side, then the rest wait behind the » cell.
    fn lay_column(&mut self, shape: &TaskbarShape, stacks: &[u8], row: TaskRow) {
        let (x, w) = self.row;
        let full = self.button;
        self.icons_only = self.column_icons_only(row);
        let gap = self.column_gap(shape, row);
        let least = least_shared(shape, full);
        let room = (self.tasks_end - self.tasks_x).max(0);
        let n = stacks.len() as i32;
        let takes = |h: i32| n * h + (n - 1).max(0) * gap;
        let h = if takes(full) <= room {
            full
        } else {
            ((room - (n - 1) * gap) / n).clamp(least, full)
        };
        self.tasks.clear();
        self.stacks.clear();
        self.more = None;
        let mut end = self.tasks_end;
        if takes(h) > room && least <= room {
            let more = Rect::new(x, self.tasks_end - least, w, least);
            end = more.y - gap;
            self.more = Some(more);
        }
        let mut y = self.tasks_x;
        for &stack in stacks {
            if y + h > end {
                break;
            }
            self.tasks.push(Rect::new(x, y, w, h));
            self.stacks.push(stack);
            y += h + gap;
        }
    }

    fn column_icons_only(&self, row: TaskRow) -> bool {
        row == TaskRow::Icons || !self.labels
    }

    /// Gap between a side bar's task buttons: the icon button gap when icons only, else `labelled.gap`.
    pub fn column_gap(&self, shape: &TaskbarShape, row: TaskRow) -> i32 {
        if self.column_icons_only(row) {
            let (w, pitch) = self.icon_step(shape);
            pitch - w
        } else {
            shape.labelled.gap
        }
    }

    /// Lay the task row again, one button per entry of `stacks` (windows each stands for). A stack of 0 (a pinned app) takes an icon button's size. Labelled buttons shrink to their least width (icon plus 3 px each side when shared); past that the buttons that fit are laid and the rest wait behind the » cell ending the row.
    pub fn lay_tasks(&mut self, m: &Metrics, shape: &TaskbarShape, stacks: &[u8], row: TaskRow) {
        if self.edge.is_side() {
            self.lay_column(shape, stacks, row);
            return;
        }
        if self.rows > 1 {
            self.lay_rows(m, shape, stacks, row);
            return;
        }
        let (icon_w, icon_pitch) = self.icon_step(shape);
        let limit = self.tasks_limit();
        let bare = stacks.iter().filter(|&&s| s == 0).count() as i32;
        let n = stacks.len() as i32 - bare;
        let gap = shape.labelled.gap;
        // A labelled button followed by a bare pinned icon is `icon_gap`
        // from it rather than `gap`.
        let icon_gap = icon_pitch - icon_w;
        let before_bare = stacks.windows(2).filter(|p| p[0] != 0 && p[1] == 0).count() as i32;
        let shared = || {
            if n == 0 {
                return 1;
            }
            let gaps = gap * (n - 1) + (icon_gap - gap) * before_bare;
            ((limit - self.tasks_x - bare * icon_pitch - gaps) / n).min(m.task_button_max_width)
        };
        let (w, pitch) = match row {
            TaskRow::Shared => {
                let least = least_shared(shape, m.task_button_max_width);
                let w = shared().max(least).max(1);
                (w, w + gap)
            }
            TaskRow::AtLeast(min) => {
                let w = shared().max(min).min(m.task_button_max_width).max(1);
                (w, w + gap)
            }
            TaskRow::Icons => (icon_w, icon_pitch),
        };
        let after = pitch - w;
        let room = shape.stack_room;
        // A button's length along the row and its step to the next.
        let step = |i: usize, w: i32| match stacks[i] {
            0 => (icon_w, icon_pitch),
            n if row == TaskRow::Icons && n >= 2 => (w + room, w + room + after),
            _ if row != TaskRow::Icons && stacks.get(i + 1) == Some(&0) => (w, w + icon_gap),
            _ => (w, w + after),
        };
        let mut steps: Vec<(i32, i32)> = (0..stacks.len()).map(|i| step(i, w)).collect();
        let span = |steps: &[(i32, i32)]| {
            steps.iter().map(|s| s.1).sum::<i32>() - steps.last().map_or(0, |s| s.1 - s.0)
        };
        self.tasks.clear();
        self.stacks.clear();
        self.more = None;
        self.icons_only = row == TaskRow::Icons;
        let mut end = limit;
        let more_w = TASK_MORE_W + shape.icon_grow;
        if self.tasks_x + span(&steps) > limit && limit - self.tasks_x >= more_w {
            let more = Rect::new(limit - more_w, self.row.0, more_w, self.row.1);
            end = more.x - gap;
            self.more = Some(self.to_xy(more));
            // The buttons shown take the room up to the » between them, the odd pixels going one
            // each to the first ones, so no hole opens before it.
            let shown = (1..=steps.len())
                .take_while(|&k| self.tasks_x + span(&steps[..k]) <= end)
                .last()
                .unwrap_or(0);
            let labelled: Vec<usize> = (0..shown).filter(|&i| stacks[i] != 0).collect();
            if row != TaskRow::Icons && !labelled.is_empty() {
                let n = labelled.len() as i32;
                let spare = end - self.tasks_x - span(&steps[..shown]);
                let (each, odd) = (w + spare / n, spare % n);
                for (k, &i) in labelled.iter().enumerate() {
                    let wide = (each + i32::from((k as i32) < odd)).min(m.task_button_max_width);
                    steps[i] = step(i, wide.max(w));
                }
            }
        }
        let mut x = self.tasks_x;
        for (&stack, (w, pitch)) in stacks.iter().zip(steps) {
            if x + w > end {
                break;
            }
            let r = self.to_xy(Rect::new(x, self.row.0, w, self.row.1));
            self.tasks.push(r);
            self.stacks.push(stack);
            x += pitch;
        }
    }

    /// `lay_tasks` on a bar of rows: each row shares its length among its share of the buttons,
    /// and the buttons fill the top row first. The ones the last row cannot hold wait behind the
    /// » cell ending it.
    fn lay_rows(&mut self, m: &Metrics, shape: &TaskbarShape, stacks: &[u8], row: TaskRow) {
        let (icon_w, icon_pitch) = self.icon_step(shape);
        let limit = self.tasks_limit();
        let gap = shape.labelled.gap;
        let rows = self.rows as usize;
        let labelled = stacks.iter().filter(|&&s| s != 0).count();
        let per_row = labelled.div_ceil(rows) as i32;
        let bare_row = (stacks.len() - labelled).div_ceil(rows) as i32;
        let shared = if per_row == 0 {
            1
        } else {
            let room = limit - self.tasks_x - bare_row * icon_pitch - gap * (per_row - 1);
            (room / per_row).min(m.task_button_max_width)
        };
        let (w, after) = match row {
            TaskRow::Shared => {
                let least = least_shared(shape, m.task_button_max_width);
                (shared.max(least).max(1), gap)
            }
            TaskRow::AtLeast(min) => (shared.max(min).min(m.task_button_max_width).max(1), gap),
            TaskRow::Icons => (icon_w, icon_pitch - icon_w),
        };
        let step = |s: u8| match s {
            0 => (icon_w, icon_pitch),
            n if row == TaskRow::Icons && n >= 2 => {
                (w + shape.stack_room, w + shape.stack_room + after)
            }
            _ => (w, w + after),
        };
        let y = |r: i32| self.row.0 + r * self.row_pitch;
        // The buttons laid with the last row ending at `last_end`, and whether every one fit.
        let lay = |last_end: i32| {
            let mut out = Vec::with_capacity(stacks.len());
            let (mut r, mut x) = (0, self.tasks_x);
            for &s in stacks {
                let (bw, pitch) = step(s);
                let end = |r: i32| if r == self.rows - 1 { last_end } else { limit };
                if x + bw > end(r) && x > self.tasks_x {
                    r += 1;
                    x = self.tasks_x;
                }
                if r >= self.rows || x + bw > end(r) {
                    return (out, false);
                }
                out.push((Rect::new(x, y(r), bw, self.row.1), s));
                x += pitch;
            }
            (out, true)
        };
        let more_w = TASK_MORE_W + shape.icon_grow;
        let (mut laid, all) = lay(limit);
        self.more = None;
        if !all && limit - self.tasks_x >= more_w {
            let more = Rect::new(limit - more_w, y(self.rows - 1), more_w, self.row.1);
            self.more = Some(self.to_xy(more));
            laid = lay(more.x - gap).0;
        }
        self.icons_only = row == TaskRow::Icons;
        self.tasks = laid.iter().map(|&(r, _)| self.to_xy(r)).collect();
        self.stacks = laid.iter().map(|&(_, s)| s).collect();
    }

    /// Rows of a Bottom or Top bar; 1 on a side bar.
    pub fn rows(&self) -> i32 {
        self.rows
    }

    /// Where the rows of task buttons lie across the bar.
    pub fn task_rows(&self) -> TaskRows {
        TaskRows {
            top: self.row.0,
            pitch: self.row_pitch,
            count: self.rows,
        }
    }

    /// This layout without what `lay_tasks` sets per button: two layouts equal here differ only
    /// in their task buttons and » cell.
    pub(crate) fn but_task_row(&self) -> TaskbarLayout {
        TaskbarLayout {
            tasks: Vec::new(),
            stacks: Vec::new(),
            more: None,
            ..self.clone()
        }
    }

    /// Icon-only task button length and step to the next one.
    pub fn icon_step(&self, shape: &TaskbarShape) -> (i32, i32) {
        let (w, pitch) = shape
            .icon_button
            .unwrap_or((self.button, self.button + TASK_GAP));
        if self.edge.is_side() {
            (self.button, self.button + pitch - w)
        } else {
            (w, pitch)
        }
    }

    /// Least room along the bar a labelled button takes before one app's windows share a button.
    pub fn least_button(&self, row_least: i32) -> i32 {
        if self.edge.is_side() {
            self.button
        } else {
            row_least
        }
    }

    pub fn pinned_idle(&self, i: usize) -> bool {
        self.stacks.get(i) == Some(&0)
    }

    pub fn tasks_x(&self) -> i32 {
        self.tasks_x
    }

    /// The gap among tray cells `cells` a tray icon dragged to bar-local (`x`, `y`) drops into, as
    /// the index of the cell after it. None off the row or over half a cell past either end.
    pub fn tray_gap(&self, x: i32, y: i32, cells: std::ops::Range<usize>) -> Option<usize> {
        let rects = self.tray.get(cells.clone())?;
        let first = rects.first()?;
        let span = rects.iter().fold(*first, |u, r| u.union(r));
        let on_row = if self.edge.is_side() {
            (0..self.width).contains(&x)
                && (span.y - first.height / 2..span.bottom() + first.height / 2).contains(&y)
        } else {
            (0..self.height).contains(&y)
                && (span.x - first.width / 2..span.right() + first.width / 2).contains(&x)
        };
        if !on_row {
            return None;
        }
        let off = |lo: i32, hi: i32, v: i32| (lo - v).max(v - (hi - 1)).max(0);
        let (k, r) = (rects.iter().enumerate())
            .min_by_key(|(_, r)| (off(r.y, r.bottom(), y), (x - (r.x + r.width / 2)).abs()))?;
        let after = x >= r.x + r.width / 2;
        Some(cells.start + k + usize::from(after))
    }

    /// Gap a Quick Launch button dragged to bar-local (`x`, `y`) drops into: 0 before the first, `quick.len()` after the last.
    pub fn drop_slot(&self, x: i32, y: i32) -> usize {
        if self.edge.is_side() {
            return self
                .quick
                .iter()
                .filter(|r| r.bottom() <= y || (y >= r.y && x >= r.x + r.width / 2))
                .count();
        }
        if self.rows > 1 {
            // Along a bar of rows the cells run row by row from the row nearest the windows.
            let p = self.to_along(Rect::new(x, y, 1, 1));
            return (self.along_rects(&self.quick).iter())
                .filter(|r| r.bottom() <= p.y || (p.y >= r.y && p.x >= r.x + r.width / 2))
                .count();
        }
        slot_at(&self.along_rects(&self.quick), self.along(x, y))
    }

    /// End of the task band when first, else 4 px before the tray row or 6 px before the clock.
    pub fn tasks_limit(&self) -> i32 {
        self.tasks_end
    }

    /// Whether (`x`, `y`) is on the Quick Launch band, so a drop there adds a button.
    pub fn on_quick_band(&self, x: i32, y: i32) -> bool {
        let at = self.along(x, y);
        let along = |r: Rect| self.to_along(r);
        let pager_end = self.pager.last().map(|&p| along(p).right());
        let last = (self.quick_more.or(self.quick.last().copied())).map(|r| along(r).right());
        let end = if self.bands.tasks_first {
            let tray = match self.chevron.or(self.tray.first().copied()) {
                Some(t) => along(t).x - 4,
                None => along(self.meter.unwrap_or(self.clock)).x - 6,
            };
            tray.max(last.or(pager_end).unwrap_or(tray))
        } else {
            self.tasks_x
        };
        match (self.quick.first().or(self.quick_more.as_ref()), pager_end) {
            (Some(&first), _) => {
                let start = pager_end.unwrap_or(along(first).x - GRIP_LEAD);
                at >= start && at < end
            }
            (None, Some(p)) => at >= p && at < end,
            (None, None) => at < self.tasks_x,
        }
    }

    pub fn band_at_grip(&self, index: usize) -> Band {
        match (index == 0, self.bands.tasks_first) {
            (true, false) | (false, true) => Band::Quick,
            _ => Band::Tasks,
        }
    }

    /// Arrangement after `band`'s grip is dragged to `grip_at`: the second band's grip sets the first band's width; the first band's grip does nothing until it passes the second's, which swaps them.
    pub fn drag_band(&self, bands: Bands, band: Band, grip_at: i32) -> Bands {
        if self.grips.len() < 2 {
            return bands;
        }
        let width = Some(grip_at - 6 - self.band_x);
        if band != self.band_at_grip(0) {
            Bands {
                tasks_first: bands.tasks_first,
                first_width: width,
            }
        } else if grip_at >= self.to_along(self.grips[1]).x {
            Bands {
                tasks_first: !bands.tasks_first,
                first_width: width,
            }
        } else {
            bands
        }
    }

    pub fn length(&self) -> i32 {
        if self.edge.is_side() {
            self.height
        } else {
            self.width
        }
    }

    pub fn thickness(&self) -> i32 {
        if self.edge.is_side() {
            self.width
        } else {
            self.height
        }
    }

    pub fn to_xy(&self, r: Rect) -> Rect {
        self.edge.to_xy(r, self.thickness())
    }

    pub fn to_along(&self, r: Rect) -> Rect {
        self.edge.to_xy(r, self.thickness())
    }

    pub fn along_rects(&self, v: &[Rect]) -> Vec<Rect> {
        v.iter().map(|&r| self.to_along(r)).collect()
    }

    pub fn along(&self, x: i32, y: i32) -> i32 {
        self.to_along(Rect::new(x, y, 1, 1)).x
    }

    /// Pointer coordinate along the bar's axis, unrounded.
    pub fn along_f(&self, x: f64, y: f64) -> f64 {
        if self.edge.is_side() { y } else { x }
    }

    pub fn quick_drag(&self, dx: f64, dy: f64) -> f64 {
        if self.edge.is_side() {
            dx.abs().max(dy.abs())
        } else {
            dx.abs()
        }
    }

    pub fn moved_along(&self, r: Rect, by: i32) -> Rect {
        let a = self.to_along(r);
        self.to_xy(Rect::new(a.x + by, a.y, a.width, a.height))
    }

    pub fn placed_along(&self, r: Rect, at: i32) -> Rect {
        let a = self.to_along(r);
        self.to_xy(Rect::new(at, a.y, a.width, a.height))
    }

    /// This layout on a bar along `edge`: Bottom to Top turns every rect over, the orb's rows too. A side bar is laid out by `compute_on`; turning to or from one panics.
    pub fn on_edge(self, edge: Edge) -> TaskbarLayout {
        if edge == self.edge {
            return self;
        }
        assert!(
            !edge.is_side() && !self.edge.is_side(),
            "on_edge turns a Bottom bar into a Top one and back; compute_on lays a side bar out"
        );
        let (from, t) = (self.edge, self.thickness());
        let m = move |r: Rect| edge.to_xy(from.to_xy(r, t), t);
        let down = if edge == Edge::Top {
            self.disc_hang
        } else {
            -self.disc_hang
        };
        let all = move |v: Vec<Rect>| -> Vec<Rect> { v.into_iter().map(m).collect() };
        TaskbarLayout {
            edge,
            start: m(self.start),
            grips: all(self.grips),
            quick: all(self.quick),
            quick_more: self.quick_more.map(m),
            pager: all(self.pager),
            tasks: all(self.tasks),
            chevron: self.chevron.map(m),
            tray: all(self.tray),
            meter: self.meter.map(m),
            clock: m(self.clock),
            notification: m(self.notification),
            show_desktop: self.show_desktop.map(m),
            resize: self.resize.map(m),
            start_above: self.start_above.map(m),
            start_disc: self
                .start_disc
                .map(|d| Rect::new(d.x, d.y + down, d.width, d.height)),
            ..self
        }
    }

    pub fn scaled(&self, n: i32) -> TaskbarLayout {
        let n = n.max(1);
        TaskbarLayout {
            width: self.width * n,
            height: self.height * n,
            edge: self.edge,
            start: self.start.scaled(n),
            grips: self.grips.iter().map(|r| r.scaled(n)).collect(),
            quick: self.quick.iter().map(|r| r.scaled(n)).collect(),
            quick_more: self.quick_more.map(|r| r.scaled(n)),
            pager: self.pager.iter().map(|r| r.scaled(n)).collect(),
            tasks: self.tasks.iter().map(|r| r.scaled(n)).collect(),
            stacks: self.stacks.clone(),
            icons_only: self.icons_only,
            chevron: self.chevron.map(|r| r.scaled(n)),
            tray: self.tray.iter().map(|r| r.scaled(n)).collect(),
            tray_hidden: self.tray_hidden,
            tray_folded: self.tray_folded,
            tray_dropped: self.tray_dropped,
            run_width: self.run_width * n,
            tray_arrow: self.tray_arrow,
            meter: self.meter.map(|r| r.scaled(n)),
            clock: self.clock.scaled(n),
            notification: self.notification.scaled(n),
            show_desktop: self.show_desktop.map(|r| r.scaled(n)),
            more: self.more.map(|r| r.scaled(n)),
            resize: self.resize.map(|r| r.scaled(n)),
            clock_lines: self.clock_lines,
            labels: self.labels,
            start_above: self.start_above.map(|r| r.scaled(n)),
            start_disc: self.start_disc.map(|r| r.scaled(n)),
            disc_hang: self.disc_hang * n,
            tasks_x: self.tasks_x * n,
            tasks_end: self.tasks_end * n,
            band_x: self.band_x * n,
            row: (self.row.0 * n, self.row.1 * n),
            rows: self.rows,
            row_pitch: self.row_pitch * n,
            button: self.button * n,
            bands: Bands {
                tasks_first: self.bands.tasks_first,
                first_width: self.bands.first_width.map(|w| w * n),
            },
        }
    }
}

/// The rows of a bar's task buttons across it, in along/across form: row `k` starts `top + k *
/// pitch` px from the inner edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskRows {
    pub top: i32,
    pub pitch: i32,
    pub count: i32,
}

impl TaskRows {
    /// One row, which every point and button is in.
    pub const ONE: TaskRows = TaskRows {
        top: 0,
        pitch: 1,
        count: 1,
    };

    /// The row `across` px from the inner edge lies in: a gap between two rows belongs to the row
    /// before it, and a point past either end to the end row.
    pub fn row_at(self, across: i32) -> i32 {
        ((across - self.top).div_euclid(self.pitch.max(1))).clamp(0, self.count - 1)
    }

    /// The gap among `units` (along/across form, in row order) that the point `along`, `across`
    /// falls in: every unit in an earlier row, then each unit in the point's row whose centre
    /// `along` has reached. On one row it is [`slot_at`].
    pub fn gap(self, units: &[Rect], along: i32, across: i32) -> usize {
        let row = self.row_at(across);
        (units.iter())
            .filter(|r| match self.row_at(r.y).cmp(&row) {
                std::cmp::Ordering::Less => true,
                std::cmp::Ordering::Equal => along >= r.x + r.width / 2,
                std::cmp::Ordering::Greater => false,
            })
            .count()
    }
}

/// `n / d` rounded up, for `n` >= 0 and `d` > 0.
fn ceil_div(n: i32, d: i32) -> i32 {
    (n + d - 1) / d
}

/// Rows a Bottom or Top bar `thickness` px across holds: whole rows of `taskbar_height`, at least one.
pub fn bar_rows(m: &Metrics, thickness: i32) -> i32 {
    (thickness / m.taskbar_height.max(1)).max(1)
}

/// The tray of a bar of rows: one row of cells per bar row, in as few columns as hold them,
/// ending at `foot`.
struct TrayGrid {
    rows: i32,
    row_h: i32,
    pitch: i32,
    foot: i32,
}

impl TrayGrid {
    /// The one-row tray `cells` (left to right) laid row by row from the top row; the `chevron`
    /// (the ^ cell or tray arrow) keeps its gap before the grid, centred down the rows.
    fn wrap(&self, chevron: Option<Rect>, cells: Vec<Rect>) -> (Option<Rect>, Vec<Rect>) {
        let first_x = cells.first().map(|r| r.x);
        let cols = ceil_div(cells.len() as i32, self.rows).max(1);
        let cells: Vec<Rect> = (cells.into_iter().enumerate())
            .map(|(i, r)| {
                let (col, row) = (i as i32 % cols, i as i32 / cols);
                let x = self.foot - r.width - (cols - 1 - col) * self.pitch;
                Rect::new(x, r.y + row * self.row_h, r.width, r.height)
            })
            .collect();
        let chevron = chevron.map(|c| {
            let x = match (cells.first(), first_x) {
                (Some(f), Some(x0)) => f.x - (x0 - c.x),
                _ => c.x,
            };
            Rect::new(x, c.y + (self.rows - 1) * self.row_h / 2, c.width, c.height)
        });
        (chevron, cells)
    }
}

/// Where the tray's row or grid ends along the bar, and the gap it keeps before that: 6 px before
/// the clock at `clock`; without a clock, `well_lead` before the well's end (`end` in a
/// full-height well). With no tray arrow leading the cells, the well then ends as far past the
/// last cell as it starts before the first.
fn tray_tail(shape: &TaskbarShape, off: bool, clock: i32, end: i32) -> (i32, i32) {
    match off {
        false => (clock, 6),
        true if shape.well_full_height => (end, shape.well_lead),
        true => (clock, shape.well_lead),
    }
}

pub fn reveal_width(shape: &TaskbarShape, hidden: usize) -> i32 {
    hidden as i32 * (shape.tray_icon() + shape.tray_gap)
}

pub fn revealed(shape: &TaskbarShape, hidden: usize, reveal: i32) -> usize {
    (reveal.clamp(0, reveal_width(shape, hidden)) / (shape.tray_icon() + shape.tray_gap)) as usize
}

/// The least a shared task button shrinks to before the rest wait behind the » cell: its icon with
/// [`SHARED_PAD`] each side, at most `max`.
fn least_shared(shape: &TaskbarShape, max: i32) -> i32 {
    (shape.task_icon + 2 * SHARED_PAD).min(max)
}
