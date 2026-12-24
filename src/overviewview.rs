//! The window overview on the scene: `reprisekit::overview` on every
//! output, a grid of live window pictures over the dimmed screen.
//!
//! Its tree in `layers.menu` is tagged `SceneOwner::Overview`: a dim rect
//! per output, then a cells' tree per output (the look's chrome in one
//! buffer, a `livepreview` picture per window above it). A window with
//! nothing to show gets its icon. While open it owns the pointer and the
//! keyboard; typed text closes it and goes on to the launcher's search.
//!
//! With more than one desktop each output also shows the desktops row (`overview::desktops_row`)
//! in a buffer of its own on the tree, above the dim and outside the grids, so it stays put while
//! a swipe slides them. Over each desktop's picture, a tree clipped to it holds a `livepreview`
//! picture of each of its top [`DESK_LIVE`] windows in its place, the whole window framed as on
//! screen; the rest, and a window with nothing to show yet, stay outlines
//! (`overview::draw_outline`), each a buffer stacked with the pictures in focus order. Under them
//! the box shows a still of the desktop's wallpaper on that output (`State::desk_still`), made on
//! a job when the row first wants it and kept until the picture, its placing or the output
//! changes; closing the overview drops them, but the wallpaper keeps the last one of the picture
//! each output shows for the next overview. Until a new still lands the desk shows the one it
//! showed of the same picture, resampled; a picture that does not decode leaves the colour.
//! The pictures redraw only when their window commits, at `[previews] fps` at most, and keep a
//! window on another desktop awake while the overview is open.
//!
//! A click on a desktop, or Enter on the one the keys moved to, shows it under the open overview;
//! a window's cell dragged there (its icon following the pointer) moves the window with
//! `move_seen_to_desktop`. The desktop binds
//! reach the open overview: `desktop-prev`/`-next` show another desktop, and
//! `desktop-carry-prev`/`-next` take the selected window along.
//!
//! Snap assist is the same model in a zone: after a snap that leaves zones
//! free (`apply_layout`, `key_into_zone`), the first free zone shows a panel 13 px in from
//! its edges with a card per other window of the desktop. Picking one snaps
//! it there and moves on to the next free zone, the zones after it outlined as a snap drag
//! outlines its target. It has no dim; under a glass look the panel is a glass sheet
//! (`glass::Backdrop`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use reprisekit::controls::overview::{self, Event, Key, Overview, OverviewLayout, Spot};
use reprisekit::interfaces;
use reprisekit::taskpreview::fit;
use reprisekit::textedit::EditKey;
use reprisekit::tr;
use reprisescene::{BufferId, NodeId, RectId, TreeId};
use smithay::backend::input::InputTime;
use smithay::output::Output;
use smithay::utils::Rectangle;

use crate::compositor::{SceneOwner, State};
use crate::dialogview::DialogKey;
use crate::glass::Backdrop;
use crate::input::BTN_LEFT;
use crate::keys;
use crate::livepreview::{Framing, ThumbId};
use crate::output::upload_scaled;
use crate::popups::Popup;
use crate::raster::{Canvas, Rect, Target};
use crate::snapview::Snapping;
use crate::wallpaper::{Cut, Position};
use crate::wallpaperview::{DeskSource, DeskStill, covering};
use crate::window::WindowId;

/// The overview's state on `State`. `taken` holds the buttons whose press
/// the overview took, so their releases reach no client.
#[derive(Default)]
pub struct Overviews {
    pub view: Option<OverviewView>,
    taken: Vec<u32>,
    pub corner: crate::hotcorner::Corner,
    /// The pictures `overview_hold_pictures` took out of the overview, until `overview_drop_held`.
    held: Vec<ThumbId>,
}

pub struct OverviewView {
    pub model: Overview,
    pub windows: Vec<WindowId>,
    /// One grid per output, its area the output's box in layout
    /// coordinates; `grids[i]` draws `layouts[i]`. Snap assist has exactly
    /// one, over its zone.
    layouts: Vec<OverviewLayout>,
    grids: Vec<Grid>,
    /// Each grid's output box and draw scale when the overview was last laid out over them.
    screens: Vec<(Rect, i32)>,
    /// Each grid's desktops row over its output's box (none under snap assist), and the buffer
    /// on `tree` it is drawn into.
    rows: Vec<OverviewLayout>,
    row_buffers: Vec<BufferId>,
    /// Each row's live pictures, above its buffer.
    row_pictures: Vec<RowPictures>,
    /// The dragged window's icon at the pointer, on `tree`, and the scale it was drawn at.
    drag_icon: Option<(BufferId, i32)>,
    /// What `row_buffers` and `row_pictures` were last drawn from; none to draw them again.
    rows_drawn: Option<RowsDrawn>,
    /// The wallpaper stills the rows show, one per desktop and output, made when a row first
    /// wants one and dropped once none does.
    walls: Vec<Wall>,
    /// The file decodes `walls` are composed from, one per file and placing however many
    /// desktops and outputs show it.
    sources: Vec<Decode>,
    /// Snap assist: the window the picker snapped, and the zones still
    /// empty as (zone, rect), the first being the grid's.
    assist: Option<(WindowId, Vec<(usize, Rect)>)>,
    /// The windows snap assist's close buttons asked to close, on this zone or one before.
    closing: Vec<WindowId>,
    /// Snap assist's outlines of the empty zones after the grid's, on the overlay layer.
    outlines: Vec<TreeId>,
    /// The dim over every output (none under snap assist) and each grid's `cells`.
    tree: TreeId,
    shade: Option<RectId>,
    fade: Option<FadeRun>,
    slide: Option<Slide>,
}

/// One file decode the rows' wallpaper stills share: dropping it (the overview closes, no still
/// wants the file any more, or a still wants more than `cut`) stops the decode.
struct Decode {
    source: DeskSource,
    /// What the file is reduced to; a still it does not cover starts a new decode.
    cut: Cut,
    stop: Arc<AtomicBool>,
    picture: Held,
}

/// A wallpaper still the desktops rows show, and how far it is made.
struct Wall {
    key: DeskStill,
    still: Still,
}

enum Still {
    /// Made on a job, or (`decode`) once its file's [`Decode`] lands. Meanwhile its desks show
    /// `stand_in`: a still of the same picture they showed before, resampled to this size.
    Making {
        decode: bool,
        stand_in: Option<Canvas>,
    },
    Made(Canvas),
    /// Its file does not decode: its desks show the desktop colour.
    Failed,
}

/// How far a [`Still`] is made.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Making,
    Made,
    Failed,
}

impl Still {
    fn stage(&self) -> Stage {
        match self {
            Still::Making { .. } => Stage::Making,
            Still::Made(_) => Stage::Made,
            Still::Failed => Stage::Failed,
        }
    }

    /// What its desks show.
    fn shown(&self) -> Option<&Canvas> {
        match self {
            Still::Making { stand_in, .. } => stand_in.as_ref(),
            Still::Made(c) => Some(c),
            Still::Failed => None,
        }
    }
}

/// What a [`Decode`] holds of its picture.
enum Held {
    Decoding,
    /// Decoded, for stills added later.
    Kept(Arc<Canvas>),
    /// Decoded and held only by the stills composing from it: Center and Tile cut the whole
    /// output box, too large to keep while the overview is open.
    Released,
    /// The file does not decode.
    Failed,
}

impl Drop for Decode {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The state the desktops rows show: drawing them again from the same draws nothing new.
#[derive(PartialEq)]
struct RowsDrawn {
    rows: Vec<OverviewLayout>,
    scales: Vec<i32>,
    names: Vec<String>,
    /// Per row, per desktop: `overview_map`, each window marked live or not.
    maps: Vec<Vec<Vec<Mapped>>>,
    current: usize,
    hot: Option<usize>,
    /// (row, desktop) the keys are on.
    focus: Option<(usize, usize)>,
    /// Per row, per desktop: the wallpaper still it shows, and how far that is made.
    walls: Vec<Vec<Option<(DeskStill, Stage)>>>,
}

/// The most windows of one desktop its cell in the row shows live, the top ones. Each wakes its
/// window while the overview is open; the rest stay outlines.
const DESK_LIVE: usize = 6;

/// A window in a desktop's picture: its frame in layout coordinates, and whether a live picture
/// shows it.
#[derive(Clone, Copy, PartialEq)]
struct Mapped {
    window: WindowId,
    frame: Rect,
    live: bool,
}

/// A desktops row's live pictures: a tree at the row's area, and per desktop a tree clipped to
/// its picture box.
struct RowPictures {
    tree: TreeId,
    desks: Vec<DeskPictures>,
}

/// One desktop's windows on its clipped `tree`, stacked as on screen: per window of its map a
/// live picture, or None for an outline, which is one of `outlines`.
struct DeskPictures {
    tree: TreeId,
    thumbs: Vec<Option<ThumbId>>,
    outlines: Vec<BufferId>,
}

/// A grid set the overview can show: the fields `OverviewView` swaps with a [`Slide`]'s.
struct Sheet {
    model: Overview,
    windows: Vec<WindowId>,
    layouts: Vec<OverviewLayout>,
    grids: Vec<Grid>,
}

/// A horizontal swipe under the open overview: the grids of `desktop`, the one sliding in or
/// (once the swipe commits) out, beside the open ones.
struct Slide {
    desktop: usize,
    other: Sheet,
    /// The open grids are the desktop the swipe leaves; false once it commits.
    leaving: bool,
}

/// Swap the open grids with `s`'s. The keys' place and the hovered desktop in a desktops row
/// stay, as the rows do.
fn swap_sheet(v: &mut OverviewView, s: &mut Sheet) {
    std::mem::swap(&mut v.model, &mut s.model);
    std::mem::swap(&mut v.model.desk_focus, &mut s.model.desk_focus);
    std::mem::swap(&mut v.model.hot_desk, &mut s.model.hot_desk);
    std::mem::swap(&mut v.windows, &mut s.windows);
    std::mem::swap(&mut v.layouts, &mut s.layouts);
    std::mem::swap(&mut v.grids, &mut s.grids);
}

/// The window or desktop at layout `(x, y)` of grids and rows at rest; none while the grids
/// slide, as a cell's resting place is not where it is drawn.
fn resting_hit(
    layouts: &[OverviewLayout],
    rows: &[OverviewLayout],
    sliding: bool,
    x: i32,
    y: i32,
) -> Option<Spot> {
    if sliding {
        return None;
    }
    overview::spot(layouts, rows, x, y)
}

/// A released vertical swipe's run-on: the fade eases over `span` (opacities) in `ms`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FadeRun {
    span: (f64, f64),
    ms: u32,
    started: Instant,
}

/// The run-on from `opacity` to shown (`open`) or gone, timed as a desktop swipe's run-on of `ms`.
fn fade_run(opacity: f32, open: bool, ms: u32) -> ((f64, f64), u32) {
    let (span, share) = crate::switchanim::drag_finish(f64::from(opacity), open);
    (span, ((f64::from(ms) * share).round() as u32).max(1))
}

/// The opacity `elapsed` ms into a run over `span` lasting `ms`; None once it has ended.
fn fade_at((from, to): (f64, f64), ms: u32, elapsed: f64) -> Option<f32> {
    let t = elapsed / f64::from(ms.max(1));
    (t < 1.0).then(|| (from + (to - from) * crate::windowanim::ease(t)) as f32)
}

struct Grid {
    output: Output,
    /// At the grid area's top-left: snap assist's glass, the chrome, then the pictures.
    cells: TreeId,
    /// Snap assist's glass: the backdrop's tree, at the panel's top-left, and the backdrop.
    glass: Option<(TreeId, Backdrop)>,
    chrome: BufferId,
    /// What `chrome` shows; none to draw it whole.
    drawn: Option<GridDrawn>,
    /// The live picture per cell; None where the window has nothing to show.
    thumbs: Vec<Option<ThumbId>>,
}

/// What a grid's cells are drawn from: a cell that differs is drawn again.
#[derive(PartialEq)]
struct GridDrawn {
    target: Target,
    cells: Vec<CellDrawn>,
    selected: usize,
    hot: Option<usize>,
}

#[derive(PartialEq)]
struct CellDrawn {
    title: String,
    icon: Option<Canvas>,
    /// The live picture's box in the grid's canvas.
    picture: Option<Rect>,
    stand_in: Option<Canvas>,
}

impl CellDrawn {
    /// The cell for a painter whose canvas has its top-left at `at` in the grid's.
    fn cell(&self, at: Rect) -> overview::Cell<'_> {
        overview::Cell {
            title: &self.title,
            icon: self.icon.as_ref(),
            picture: (self.picture).map(|r| Rect::new(r.x - at.x, r.y - at.y, r.width, r.height)),
            stand_in: self.stand_in.as_ref(),
        }
    }
}

impl GridDrawn {
    /// The cells drawn differently in `old`, which has as many.
    fn changed<'a>(&'a self, old: &'a GridDrawn) -> impl Iterator<Item = usize> + 'a {
        let lit = |d: &GridDrawn, i: usize| (d.selected == i, d.hot == Some(i));
        (0..self.cells.len())
            .filter(move |&i| self.cells[i] != old.cells[i] || lit(self, i) != lit(old, i))
    }
}

fn key_of(k: &DialogKey) -> Option<Key> {
    let shift = k.mods & keys::MOD_SHIFT != 0;
    k.syms.iter().find_map(|&sym| {
        Some(match sym {
            keys::KEY_Left | keys::KEY_KP_Left => Key::Left,
            keys::KEY_Right | keys::KEY_KP_Right => Key::Right,
            keys::KEY_Up | keys::KEY_KP_Up => Key::Up,
            keys::KEY_Down | keys::KEY_KP_Down => Key::Down,
            keys::KEY_Home | keys::KEY_KP_Home => Key::Home,
            keys::KEY_End | keys::KEY_KP_End => Key::End,
            keys::KEY_ISO_Left_Tab => Key::BackTab,
            keys::KEY_Tab if shift => Key::BackTab,
            keys::KEY_Tab => Key::Tab,
            keys::KEY_Return | keys::KEY_KP_Enter => Key::Enter,
            keys::KEY_Escape => Key::Escape,
            _ => return None,
        })
    })
}

impl State {
    /// Alt+Tab's windows (`switchable_windows`) without Reprise's dialogs, most recently focused
    /// first, minimized last.
    fn overview_windows(&self) -> Vec<WindowId> {
        self.overview_windows_on(self.desktops.current)
    }

    fn overview_windows_on(&self, n: usize) -> Vec<WindowId> {
        let mut v = self.switchable_windows_on(n);
        v.reverse();
        v.sort_by_key(|&w| self.win(w).is_some_and(|x| x.minimized));
        v
    }

    /// The grid of `count` windows over `area` under the desktops `row`; snap assist shapes the
    /// pictures like the usable area the zone is part of.
    fn overview_grid(
        &self,
        count: usize,
        area: Rect,
        row: Option<&OverviewLayout>,
        assist: bool,
    ) -> OverviewLayout {
        if !assist {
            let grow = self.config.theme.line_growth();
            return OverviewLayout::compute_under(
                count,
                area,
                grow,
                row.unwrap_or(&Default::default()),
            );
        }
        let (cx, cy) = (area.x + area.width / 2, area.y + area.height / 2);
        let work = self.usable_area(self.output_at(f64::from(cx), f64::from(cy)).as_ref());
        OverviewLayout::compute_assist(count, area, (work.width, work.height))
    }

    /// The desktops row over each of `boxes`.
    fn overview_rows(&self, boxes: &[Rect]) -> Vec<OverviewLayout> {
        let grow = self.config.theme.line_growth();
        let n = self.desktops.count;
        boxes
            .iter()
            .map(|&b| overview::desktops_row(n, b, grow))
            .collect()
    }

    /// The windows desktop `n` shows on `screen`, the most recently focused last, the top
    /// [`DESK_LIVE`] of those with something to show live. Hidden tabs and minimized owners'
    /// dialogs are left out.
    fn overview_map(&self, n: usize, screen: Rect) -> Vec<Mapped> {
        let mut map: Vec<Mapped> = (self.focus_order.iter())
            .filter_map(|&w| {
                let x = self.win(w)?;
                let shown = x.mapped && !x.override_redirect && !self.minimized_along_chain(w);
                let here = self.desktop_of(w).is_none_or(|d| d == n);
                let frame = x.frame_rect();
                (shown && here && frame.intersects(screen)).then_some(Mapped {
                    window: w,
                    frame,
                    live: false,
                })
            })
            .collect();
        // A window on every desktop is pictured once, in the current desktop's cell.
        let here = n == self.desktops.current;
        let mut left = DESK_LIVE;
        for m in map.iter_mut().rev() {
            if left == 0 {
                break;
            }
            let pictured = here || self.desktop_of(m.window).is_some();
            m.live = pictured && self.has_picture(m.window);
            left -= usize::from(m.live);
        }
        map
    }

    fn overview_outputs(&self) -> Vec<(Output, Rect)> {
        self.scene
            .outputs()
            .iter()
            .map(|o| (o.clone(), self.layout_box(Some(o))))
            .filter(|(_, b)| b.width > 0 && b.height > 0)
            .collect()
    }

    /// `windows` grouped by the output each lies mostly on, in the order of
    /// `boxes`; and each group's size.
    fn overview_grouped(
        &self,
        windows: &[WindowId],
        boxes: &[Rect],
    ) -> (Vec<WindowId>, Vec<usize>) {
        let frames: Vec<Rect> = windows
            .iter()
            .map(|&w| self.win(w).map(|x| x.frame_rect()).unwrap_or_default())
            .collect();
        let to = overview::assign(&frames, boxes);
        let mut out = Vec::with_capacity(windows.len());
        let mut counts = vec![0; boxes.len()];
        for (g, count) in counts.iter_mut().enumerate() {
            for (i, &w) in windows.iter().enumerate() {
                if to[i] == g {
                    out.push(w);
                    *count += 1;
                }
            }
        }
        (out, counts)
    }

    pub fn toggle_overview(&mut self) {
        self.overview_fade_settle();
        if self.overview.view.is_some() {
            self.close_overview();
        } else {
            self.open_overview();
        }
    }

    /// Open the overview, the most recently focused window selected. No-op
    /// while locked, while a switcher or the security page is up or already open.
    pub fn open_overview(&mut self) {
        if self.overview.view.is_some()
            || self.desktop_locked()
            || self.switcher.is_open()
            || self.security.is_open()
        {
            return;
        }
        let outputs = self.overview_outputs();
        if outputs.is_empty() {
            return;
        }
        let order = self.overview_windows();
        let boxes: Vec<Rect> = outputs.iter().map(|(_, b)| *b).collect();
        let (windows, counts) = self.overview_grouped(&order, &boxes);
        let rows = self.overview_rows(&boxes);
        let grids: Vec<(Output, OverviewLayout)> = (outputs.into_iter().zip(counts).zip(&rows))
            .map(|(((output, b), n), row)| (output, self.overview_grid(n, b, Some(row), false)))
            .collect();
        let mut model = Overview::new(windows.len());
        if let Some(first) = order.first() {
            model.selected = windows.iter().position(|w| w == first).unwrap_or(0);
        }
        let all = self.layout_box(None);
        self.show_overview(all, model, windows, grids, rows, None);
    }

    pub fn snap_assist_open(&self) -> bool {
        self.overview
            .view
            .as_ref()
            .is_some_and(|v| v.assist.is_some())
    }

    /// A managed window `w` maps, or End Program opens over it: snap assist waiting on a card it
    /// asked to close of `w`'s program goes, so the program's question gets the keyboard.
    pub(crate) fn snap_assist_answered(&mut self, w: WindowId) {
        let answered = self
            .overview
            .view
            .as_ref()
            .is_some_and(|v| (v.closing.iter()).any(|&c| self.same_program_as(w, c)));
        if answered {
            self.close_overview();
        }
    }

    /// The zones snap assist offers, or None while it is closed.
    #[cfg(test)]
    pub(crate) fn assist_zones(&self) -> Option<Vec<usize>> {
        let v = self.overview.view.as_ref()?;
        let (_, zones) = v.assist.as_ref()?;
        Some(zones.iter().map(|z| z.0).collect())
    }

    /// The middle of the cell of `w`'s card in snap assist, and of the card's close button.
    #[cfg(test)]
    pub(crate) fn assist_card(&self, w: WindowId) -> Option<[(f64, f64); 2]> {
        let v = self.overview.view.as_ref().filter(|v| v.assist.is_some())?;
        let i = v.windows.iter().position(|&x| x == w)?;
        let l = &v.layouts[0];
        Some([*l.cells.get(i)?, l.assist_close(i)?].map(|r| {
            let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
            (f64::from(l.area.x + x), f64::from(l.area.y + y))
        }))
    }

    /// Snap assist after `snapped` filled a zone from the snap layout
    /// picker: offers the desktop's other snappable windows outside
    /// `snapped`'s group for the first of `zones`.
    pub fn open_snap_assist(&mut self, snapped: WindowId, zones: Vec<(usize, Rect)>) {
        if self.overview.view.is_some() || self.desktop_locked() || self.switcher.is_open() {
            return;
        }
        self.snap_assist_at(snapped, zones);
    }

    /// Snap assist for the first of `zones`: a single grid over the zone, on the output under
    /// its centre, offering the desktop's other snappable windows outside `leader`'s group, as
    /// many as its panel holds.
    fn snap_assist_at(&mut self, leader: WindowId, zones: Vec<(usize, Rect)>) {
        let Some(&(_, area)) = zones.first() else {
            return;
        };
        let mut windows: Vec<WindowId> = (self.overview_windows().into_iter())
            .filter(|&w| {
                !self.wm.snap.shares_group(leader, w) && self.win(w).is_some_and(|x| x.snappable())
            })
            .collect();
        if windows.is_empty() || area.width <= 0 || area.height <= 0 {
            return;
        }
        let (cx, cy) = (area.x + area.width / 2, area.y + area.height / 2);
        let Some(output) = self.output_at(f64::from(cx), f64::from(cy)) else {
            return;
        };
        let work = self.usable_area(Some(&output));
        let fits = OverviewLayout::assist_fits(windows.len(), area, (work.width, work.height));
        windows.truncate(fits);
        if windows.is_empty() {
            return;
        }
        let layout = self.overview_grid(windows.len(), area, None, true);
        let model = Overview::new(windows.len());
        let grids = vec![(output, layout)];
        self.show_overview(
            area,
            model,
            windows,
            grids,
            Vec::new(),
            Some((leader, zones)),
        );
    }

    /// Put the overview of `windows` up, a grid per `(output, layout)` and its desktops row in
    /// `rows` over `dim`; `assist` for snap assist, which dims nothing and has no rows.
    fn show_overview(
        &mut self,
        dim: Rect,
        model: Overview,
        windows: Vec<WindowId>,
        grids: Vec<(Output, OverviewLayout)>,
        rows: Vec<OverviewLayout>,
        assist: Option<(WindowId, Vec<(usize, Rect)>)>,
    ) {
        self.cancel_interaction();
        // A window the preview panel shows stays awake until its cell shows it.
        crate::taskpreview::hold(self);
        for p in Popup::ALL {
            if !matches!(p, Popup::Overview | Popup::Security) {
                p.close(self);
            }
        }
        let tree = self.scene.tree_create(self.layers.menu);
        self.scene.set_data(tree, Some(SceneOwner::Overview));
        crate::glass::leave_out(&mut self.scene, tree);
        self.scene.raise_to_top(tree);
        let shade = assist.is_none().then(|| {
            let colour =
                reprisekit::interfaces::overview_dim(&self.config.theme, &self.config.glass);
            let shade = self
                .scene
                .rect_create(tree, (dim.width, dim.height), colour);
            self.scene.set_position(shade, dim.x, dim.y);
            shade
        });
        let (row_buffers, row_pictures) = (rows.iter())
            .map(|r| {
                let b = self.scene.buffer_create(tree);
                self.scene.set_position(b, r.area.x, r.area.y);
                let pictures = self.scene.tree_create(tree);
                self.scene.set_position(pictures, r.area.x, r.area.y);
                let pictures = RowPictures {
                    tree: pictures,
                    desks: Vec::new(),
                };
                (b, pictures)
            })
            .unzip();
        let waiting = assist
            .as_ref()
            .map_or_else(Vec::new, |(_, z)| waiting_zones(z));
        let outlines = waiting
            .into_iter()
            .filter_map(|r| self.outline_tree(r, reprisekit::classic::snapframe::BAND))
            .collect();
        let mut layouts = Vec::with_capacity(grids.len());
        let screens = self.overview_screens(grids.iter().map(|(o, _)| o));
        let grids = grids
            .into_iter()
            .map(|(output, layout)| {
                let grid = self.overview_grid_nodes(tree, output, layout.area, assist.is_some());
                layouts.push(layout);
                grid
            })
            .collect();
        self.overview.view = Some(OverviewView {
            model,
            windows,
            layouts,
            grids,
            screens,
            rows,
            row_buffers,
            row_pictures,
            drag_icon: None,
            rows_drawn: None,
            walls: Vec::new(),
            sources: Vec::new(),
            assist,
            closing: Vec::new(),
            outlines,
            tree,
            shade,
            fade: None,
            slide: None,
        });
        self.clear_pointer_focus();
        self.set_cursor("default");
        self.redraw_overview();
        crate::taskpreview::release(self);
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
    }

    /// A grid's nodes on `tree`, its cells at `area`'s top-left; `glass` for snap assist's.
    fn overview_grid_nodes(
        &mut self,
        tree: TreeId,
        output: Output,
        area: Rect,
        glass: bool,
    ) -> Grid {
        let cells = self.scene.tree_create(tree);
        self.scene.set_position(cells, area.x, area.y);
        let glass = glass.then(|| {
            let t = self.scene.tree_create(cells);
            (t, Backdrop::new(&self.glass))
        });
        let chrome = self.scene.buffer_create(cells);
        Grid {
            output,
            cells,
            glass,
            chrome,
            drawn: None,
            thumbs: Vec::new(),
        }
    }

    /// A horizontal swipe heads for desktop `to`: lay out its grids beside the open
    /// overview's, hidden until `overview_slide_place` puts them. Not under snap assist.
    pub fn overview_slide_target(&mut self, to: usize) {
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        if v.assist.is_some() || v.slide.as_ref().is_some_and(|s| s.desktop == to) {
            return;
        }
        let tree = v.tree;
        let boxes: Vec<Rect> = v.layouts.iter().map(|l| l.area).collect();
        let outputs: Vec<Output> = v.grids.iter().map(|g| g.output.clone()).collect();
        let rows = v.rows.clone();
        self.overview_slide_drop();
        let order = self.overview_windows_on(to);
        let (windows, counts) = self.overview_grouped(&order, &boxes);
        let mut layouts = Vec::with_capacity(boxes.len());
        let mut grids = Vec::with_capacity(boxes.len());
        for (g, ((output, b), n)) in outputs.into_iter().zip(boxes).zip(counts).enumerate() {
            let grid = self.overview_grid_nodes(tree, output, b, false);
            self.scene.set_enabled(grid.cells, false);
            grids.push(grid);
            layouts.push(self.overview_grid(n, b, rows.get(g), false));
        }
        let mut model = Overview::new(windows.len());
        if let Some(first) = order.first() {
            model.selected = windows.iter().position(|w| w == first).unwrap_or(0);
        }
        let mut other = Sheet {
            model,
            windows,
            layouts,
            grids,
        };
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        swap_sheet(v, &mut other);
        let mut first = 0;
        for g in 0..other.grids.len() {
            first += self.redraw_overview_grid(g, first);
        }
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        swap_sheet(v, &mut other);
        v.slide = Some(Slide {
            desktop: to,
            other,
            leaving: true,
        });
    }

    /// Move each sliding grid on an output of `shifts` across by that output's shift
    /// for the desktop the swipe leaves and for the one it heads to, clipped to its output.
    pub fn overview_slide_place(&mut self, shifts: &[(Output, (i32, i32))]) {
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let Some(slide) = v.slide.as_ref() else {
            return;
        };
        let mut moves = Vec::new();
        let sheets = [
            (&v.layouts, &v.grids, slide.leaving),
            (&slide.other.layouts, &slide.other.grids, !slide.leaving),
        ];
        for (layouts, grids, leaving) in sheets {
            for (l, g) in layouts.iter().zip(grids) {
                if let Some((_, (out, inn))) = shifts.iter().find(|(o, _)| *o == g.output) {
                    let dx = if leaving { *out } else { *inn };
                    moves.push((g.cells, l.area, dx));
                }
            }
        }
        for (cells, area, dx) in moves {
            self.scene.set_position(cells, area.x + dx, area.y);
            let clip = Rectangle::new((-dx, 0).into(), (area.width, area.height).into());
            self.scene.set_clip(cells, Some(clip));
            self.scene.set_enabled(cells, true);
        }
    }

    /// The swipe under the overview committed: the incoming grids become the open ones.
    pub fn overview_slide_commit(&mut self) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let Some(mut slide) = v.slide.take() else {
            return;
        };
        swap_sheet(v, &mut slide.other);
        slide.leaving = false;
        v.slide = Some(slide);
        self.redraw_overview();
    }

    /// The desktop slide ended: drop the other grids and settle the open ones in place.
    pub fn overview_slide_end(&mut self) {
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        if v.slide.is_none() {
            return;
        }
        let homes: Vec<(TreeId, Rect)> = (v.grids.iter().zip(&v.layouts))
            .map(|(g, l)| (g.cells, l.area))
            .collect();
        self.overview_slide_drop();
        for (cells, a) in homes {
            self.scene.set_position(cells, a.x, a.y);
            self.scene.set_clip(cells, None);
        }
        self.redraw_all();
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
    }

    fn overview_slide_drop(&mut self) {
        let Some(slide) = self.overview.view.as_mut().and_then(|v| v.slide.take()) else {
            return;
        };
        for g in slide.other.grids {
            for id in g.thumbs.into_iter().flatten() {
                self.thumb_drop(id);
            }
            self.scene.destroy(g.cells);
        }
    }

    /// Show the open overview at `opacity`, dim and all (the swipe fade).
    pub fn set_overview_fade(&mut self, opacity: f32) {
        if let Some(v) = self.overview.view.as_ref() {
            self.scene.set_opacity(v.tree, opacity);
            self.redraw_all();
        }
    }

    /// Ease the open overview from its opacity to shown (`open`) or gone, closing it at the end.
    pub fn overview_fade_to(&mut self, open: bool) {
        let ms = self.config.workspace_animation.ms;
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let opacity = self.scene.opacity(v.tree).unwrap_or(1.0);
        let (span, ms) = fade_run(opacity, open, ms);
        v.fade = Some(FadeRun {
            span,
            ms,
            started: Instant::now(),
        });
        self.redraw_all();
    }

    /// Called from each output's render: the next step of a fade run-on.
    pub fn overview_fade_frame(&mut self) {
        let Some(run) = self.overview.view.as_ref().and_then(|v| v.fade) else {
            return;
        };
        let elapsed = run.started.elapsed().as_secs_f64() * 1000.0;
        match fade_at(run.span, run.ms, elapsed) {
            Some(opacity) => self.set_overview_fade(opacity),
            None => self.overview_fade_settle(),
        }
    }

    /// End a running fade run-on where it was heading.
    pub fn overview_fade_settle(&mut self) {
        let Some(run) = self.overview.view.as_mut().and_then(|v| v.fade.take()) else {
            return;
        };
        if run.span.1 > 0.0 {
            self.set_overview_fade(1.0);
        } else {
            self.close_overview();
        }
    }

    /// Close the overview without changing the focus.
    pub fn close_overview(&mut self) {
        self.overview_slide_drop();
        let Some(v) = self.overview.view.take() else {
            return;
        };
        self.scene.destroy(v.tree);
        for t in v.outlines {
            self.scene.destroy(t);
        }
        self.redraw_all();
        crate::access::touch(self);
        // The pictures go after the repoint, so a task button the pointer rests on keeps the
        // windows they show awake for its panel (`taskpreview::hover`).
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
        let rows = (v.row_pictures.into_iter())
            .flat_map(|r| r.desks)
            .flat_map(|d| d.thumbs);
        let grids = v.grids.into_iter().flat_map(|g| g.thumbs);
        for id in grids.chain(rows).flatten() {
            self.thumb_drop(id);
        }
    }

    /// Close the overview and bring up window `i`. Under snap assist it
    /// fills the zone instead and the next empty zone offers the rest.
    pub(crate) fn overview_activate(&mut self, i: usize) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let w = v.windows.get(i).copied();
        let assist = v.assist.clone();
        let closing = std::mem::take(&mut v.closing);
        self.input_to_reprise();
        self.overview_hold_pictures();
        self.close_overview();
        if let Some(w) = w {
            self.overview_bring_up(w, assist);
            if let Some(v) = self.overview.view.as_mut() {
                v.closing = closing;
            }
        }
        self.overview_drop_held();
    }

    /// Take the pictures out of the open overview before closing it for something that brings a
    /// window up or shows it again; `overview_drop_held` drops them after, so a minimized window is
    /// never suspended in between.
    pub fn overview_hold_pictures(&mut self) {
        self.overview_drop_held();
        let o = &mut self.overview;
        if let Some(v) = o.view.as_mut() {
            o.held = (v.grids.iter_mut())
                .flat_map(|g| std::mem::take(&mut g.thumbs))
                .flatten()
                .collect();
        }
    }

    pub fn overview_drop_held(&mut self) {
        for id in std::mem::take(&mut self.overview.held) {
            self.thumb_drop(id);
        }
    }

    /// Bring up `w`, picked in the overview, or under snap assist fill the next zone with it. The
    /// overview opens on the current window, so picking that one leaves the keyboard where it was.
    fn overview_bring_up(&mut self, w: WindowId, assist: Option<(WindowId, Vec<(usize, Rect)>)>) {
        if let Some((leader, zones)) = assist {
            if let Some((&(zone, rect), rest)) = zones.split_first() {
                self.wm.snap.join_group(leader, w, zone);
                self.snap_to_zone(w, rect);
                self.snap_assist_at(leader, rest.to_vec());
            }
            return;
        }
        self.bring_up_with(w, crate::focus::Keys::LastHolder);
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
    }

    fn apply_overview(&mut self, e: Event) {
        match e {
            Event::None => {}
            // Only the selection or the hover moved: a grid drawn as it was asks for no frame.
            Event::Redraw => self.redraw_changed(|s| s.draw_overview()),
            Event::Activate(i) => self.overview_activate(i),
            Event::Close => self.close_overview(),
            Event::Switch(n) => self.overview_show_desktop(n, None),
            Event::MoveTo(i, n) => {
                self.overview_drag_icon();
                let w = self
                    .overview
                    .view
                    .as_ref()
                    .and_then(|v| v.windows.get(i).copied());
                if let Some(w) = w {
                    self.move_seen_to_desktop(&[w], n);
                }
                // A drop on the desktop it is on moves nothing and refreshes nothing.
                self.redraw_overview();
            }
        }
    }

    /// Show desktop `n` under the open overview, which goes on with its windows; `keep`, a
    /// window carried there, stays selected.
    fn overview_show_desktop(&mut self, n: usize, keep: Option<WindowId>) {
        self.cancel_switch_anim();
        self.switch_desktop_as(n, false);
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        if let Some(i) = keep.and_then(|w| v.windows.iter().position(|&x| x == w))
            && v.model.select(i) != Event::None
        {
            self.redraw_overview();
        }
    }

    /// A desktop bind under the open overview: show the desktop `step` leads to, the selected
    /// window carried along with `carry`. False without an overview or under snap assist.
    pub fn overview_step(&mut self, step: crate::desktops::Step, carry: bool) -> bool {
        let Some(v) = self.overview.view.as_ref().filter(|v| v.assist.is_none()) else {
            return false;
        };
        let w = (v.windows.get(v.model.selected).copied()).filter(|_| carry);
        let Some(n) = self.desktops.step(step) else {
            return true;
        };
        if let Some(w) = w {
            self.move_seen_to_desktop(&[w], n);
        }
        self.overview_show_desktop(n, w);
        true
    }

    /// Show the dragged window's icon at the pointer, drawn at the scale of the output under it,
    /// and drop it once no window is dragged.
    fn overview_drag_icon(&mut self) {
        let p = self.pointer_location();
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let dragged = (v.model.dragging()).and_then(|i| v.windows.get(i).copied());
        let (tree, had) = (v.tree, v.drag_icon);
        if dragged.is_none() && had.is_none() {
            return;
        }
        let scale = self.target_at(self.output_at(p.x, p.y).as_ref()).scale();
        self.redraw_changed(|s| {
            let icon = match (dragged, had) {
                (Some(_), Some((b, at))) if at == scale => Some((b, at)),
                (dragged, had) => {
                    if let Some((b, _)) = had {
                        s.scene.destroy(b);
                    }
                    dragged.map(|w| {
                        let px = overview::STAND_IN_PX * scale;
                        let picture = (s.window_icon(w, px)).unwrap_or_else(|| {
                            reprisekit::icon::fallback(&s.config.theme.scaled(scale), px)
                        });
                        let b = s.scene.buffer_create(tree);
                        upload_scaled(&mut s.scene, b, &picture, scale);
                        (b, scale)
                    })
                }
            };
            if let Some((b, _)) = icon {
                let half = overview::STAND_IN_PX / 2;
                s.scene
                    .set_position(b, p.x as i32 - half, p.y as i32 - half);
            }
            if let Some(v) = s.overview.view.as_mut() {
                v.drag_icon = icon;
            }
        });
    }

    /// Let go of the press on a window's cell without its release, when a touch is cancelled or
    /// the seat drops its buttons: nothing activates or moves.
    pub fn overview_cancel_press(&mut self) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let e = v.model.cancel();
        self.overview_drag_icon();
        if e != Event::None {
            self.set_cursor("default");
        }
        self.apply_overview(e);
    }

    /// Whether a window's cell is being dragged in the open overview.
    pub fn overview_dragging(&self) -> bool {
        (self.overview.view.as_ref()).is_some_and(|v| v.model.dragging().is_some())
    }

    /// A press the open overview took. Typed text closes it and starts
    /// the launcher's search with it; under snap assist it only closes.
    pub fn overview_key(&mut self, k: &DialogKey) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        if let Some(key) = key_of(k) {
            let e = v.model.key(&v.layouts, &v.rows, key);
            self.apply_overview(e);
            return;
        }
        let assist = v.assist.is_some();
        if let Some(EditKey::Insert(_)) = &k.edit
            && k.mods & (keys::MOD_CTRL | keys::MOD_ALT | keys::MOD_LOGO) == 0
        {
            self.close_overview();
            if !assist {
                self.toggle_launcher();
                self.launcher_key(k);
            }
        }
    }

    /// A reader's focus on cell `i`: it takes the selection, and no window activates.
    pub fn overview_select(&mut self, i: usize) {
        if let Some(v) = self.overview.view.as_mut() {
            let e = v.model.select(i);
            self.apply_overview(e);
        }
    }

    /// A reader's focus on desktop `n` of the row `overview_access` lists: the keys move there,
    /// and no desktop shows.
    pub fn overview_select_desk(&mut self, n: usize) {
        if let Some(v) = self.overview.view.as_mut() {
            let r = access_row(&v.model, &v.rows);
            let e = v.model.select_desk(r, n);
            self.apply_overview(e);
        }
    }

    pub fn overview_hit(&self, lx: f64, ly: f64) -> Option<Spot> {
        let v = self.overview.view.as_ref()?;
        resting_hit(&v.layouts, &v.rows, v.slide.is_some(), lx as i32, ly as i32)
    }

    /// The pointer is on `spot`: it lights the cell and carries a held window's drag on.
    pub fn overview_hover(&mut self, spot: Option<Spot>) {
        let p = self.pointer_location();
        if let Some(v) = self.overview.view.as_mut() {
            let drops = v.rows.iter().any(|r| !r.cells.is_empty());
            let moved = v.model.motion((p.x as i32, p.y as i32), spot, drops);
            let lit = v.model.hover(spot);
            self.overview_drag_icon();
            self.apply_overview(if moved == Event::None { lit } else { moved });
        }
    }

    /// A button pressed while the overview is up: a left press on a cell holds its window for
    /// `overview_release`, any other press closes it, and none does anything while the grids slide.
    pub fn overview_press(&mut self, button: u32) {
        if !self.overview.taken.contains(&button) {
            self.overview.taken.push(button);
        }
        if self
            .overview
            .view
            .as_ref()
            .is_some_and(|v| v.slide.is_some())
        {
            return;
        }
        // Snap assist's close button closes the hot card's window. A reader's
        // click reaches any card's button: it has no pointer to make one hot.
        if button == BTN_LEFT
            && let Some(v) = self.overview.view.as_ref()
            && v.assist.is_some()
        {
            let p = self.pointer_location();
            let l = &v.layouts[0];
            let (x, y) = (p.x as i32 - l.area.x, p.y as i32 - l.area.y);
            let card = match self.access.click_at {
                Some(_) => overview::hit(l, x, y),
                None => v.model.hot,
            };
            if let Some(i) = overview::assist_close_hit(l, card, x, y)
                && let Some(&w) = v.windows.get(i)
            {
                if let Some(v) = self.overview.view.as_mut() {
                    v.closing.push(w);
                }
                self.close_from_outside(&[w]);
                return;
            }
        }
        let p = self.pointer_location();
        let spot = self.overview_hit(p.x, p.y).filter(|_| button == BTN_LEFT);
        if let Some(v) = self.overview.view.as_mut() {
            let e = v.model.press(spot, (p.x as i32, p.y as i32));
            self.apply_overview(e);
        }
    }

    /// Whether the release of `button` belongs to a press the overview took. The left one
    /// activates the window pressed on, or drops the dragged one.
    pub fn overview_release(&mut self, button: u32) -> bool {
        let taken = &mut self.overview.taken;
        let had = taken.contains(&button);
        taken.retain(|&b| b != button);
        if had && button == BTN_LEFT {
            let p = self.pointer_location();
            let spot = self.overview_hit(p.x, p.y);
            if let Some(v) = self.overview.view.as_mut() {
                let dragged = v.model.dragging().is_some();
                let e = v.model.release(spot);
                self.overview_drag_icon();
                if dragged {
                    self.set_cursor("default");
                }
                self.apply_overview(e);
            }
        }
        had
    }

    /// The window list may have changed: keep the open overview's order,
    /// drop gone windows, append new ones to their output's grid. Snap
    /// assist keeps the windows offered at the pick (`assist_offer`). The grids stay over the
    /// output boxes they were laid out over; `overview_outputs_changed` moves them.
    pub fn overview_refresh(&mut self) {
        self.overview_lay_out(false);
    }

    /// The outputs were laid out again (a scale, mode or turn changed): the open overview lays
    /// out over their new boxes and draws at their scales. Snap assist, over a zone of the old
    /// layout, closes; a swipe under the overview ends, and so does a press on a window, its
    /// start point being in the old layout.
    pub(crate) fn overview_outputs_changed(&mut self) {
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let screens = self.overview_screens(v.grids.iter().map(|g| &g.output));
        if screens == v.screens {
            return;
        }
        if let Some(v) = self.overview.view.as_mut() {
            v.screens = screens;
        }
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        if v.assist.is_some() {
            self.close_overview();
            return;
        }
        if v.slide.is_some() {
            self.cancel_switch_anim();
        }
        self.overview_cancel_press();
        self.overview_lay_out(true);
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
    }

    /// Each of `outputs`' box in the layout and draw scale.
    fn overview_screens<'a>(&self, outputs: impl Iterator<Item = &'a Output>) -> Vec<(Rect, i32)> {
        outputs
            .map(|o| (self.layout_box(Some(o)), self.target_at(Some(o)).scale()))
            .collect()
    }

    /// [`State::overview_refresh`] over `OverviewView::screens`; `fresh` lays out and draws again
    /// even when the windows and rows stay.
    fn overview_lay_out(&mut self, fresh: bool) {
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let now = self.overview_windows();
        let boxes: Vec<Rect> = match v.assist {
            Some(_) => v.layouts.iter().map(|l| l.area).collect(),
            None => v.screens.iter().map(|&(b, _)| b).collect(),
        };
        if boxes.iter().any(|b| b.width <= 0 || b.height <= 0) {
            self.close_overview();
            return;
        }
        let selected = v.windows.get(v.model.selected).copied();
        let rows = match v.assist {
            Some(_) => Vec::new(),
            None => self.overview_rows(&boxes),
        };
        let (windows, counts) = match v.assist {
            Some((leader, _)) => {
                let Some(offer) = assist_offer(&self.wm.snap, leader, &v.windows, &now) else {
                    self.close_overview();
                    return;
                };
                let n = offer.len();
                (offer, vec![n])
            }
            None => {
                let mut order: Vec<WindowId> = (v.windows.iter().copied())
                    .filter(|w| now.contains(w))
                    .collect();
                order.extend(now.iter().copied().filter(|w| !v.windows.contains(w)));
                self.overview_grouped(&order, &boxes)
            }
        };
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        if !fresh && windows == v.windows && rows == v.rows {
            // The desktops' pictures, or which one is current, may have changed.
            self.redraw_changed(|s| s.draw_overview_rows());
            return;
        }
        let held = (v.model.drag).and_then(|d| v.windows.get(d.cell).copied());
        let held = held.and_then(|w| windows.iter().position(|&x| x == w));
        v.model.set_rows(&v.rows, &rows);
        v.rows.clone_from(&rows);
        v.windows = windows;
        v.model.set_len(v.windows.len(), held);
        if let Some(i) = selected.and_then(|w| v.windows.iter().position(|&x| x == w)) {
            v.model.selected = i;
        }
        let assist = v.assist.is_some();
        let layouts = (boxes.iter().zip(counts).enumerate())
            .map(|(g, (&b, n))| self.overview_grid(n, b, rows.get(g), assist))
            .collect();
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        v.layouts = layouts;
        let dim = self.layout_box(None);
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let mut places: Vec<(NodeId, Rect)> = (v.grids.iter().zip(&v.layouts))
            .map(|(g, l)| (g.cells.into(), l.area))
            .collect();
        for ((&b, p), r) in v.row_buffers.iter().zip(&v.row_pictures).zip(&v.rows) {
            places.extend([(b.into(), r.area), (p.tree.into(), r.area)]);
        }
        if let Some(shade) = v.shade {
            self.scene.rect_set_size(shade, (dim.width, dim.height));
            places.push((shade.into(), dim));
        }
        for (node, at) in places {
            self.scene.set_position(node, at.x, at.y);
        }
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let old: Vec<ThumbId> = v
            .grids
            .iter_mut()
            .flat_map(|g| std::mem::take(&mut g.thumbs))
            .flatten()
            .collect();
        self.redraw_overview();
        // The dragged window may be gone.
        self.overview_drag_icon();
        // After the new pictures, so a minimized window is never suspended in between.
        for id in old {
            self.thumb_drop(id);
        }
    }

    /// Draw the open overview again.
    pub(crate) fn redraw_overview(&mut self) {
        if let Some(v) = self.overview.view.as_mut() {
            v.rows_drawn = None;
            for g in &mut v.grids {
                g.drawn = None;
            }
            self.draw_overview();
            self.redraw_all();
        }
    }

    fn draw_overview(&mut self) {
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let mut first = 0;
        for g in 0..v.grids.len() {
            first += self.redraw_overview_grid(g, first);
        }
        self.draw_overview_rows();
        crate::access::touch(self);
    }

    /// A window was minimized, restored, moved or resized: the open overview's rows follow.
    pub(crate) fn overview_rows_changed(&mut self) {
        if self.overview.view.is_some() {
            self.redraw_changed(|s| s.draw_overview_rows());
        }
    }

    /// Draw each output's desktops row: every desktop by its name over a picture of its windows
    /// on that output, the current one selected and the one under the pointer lit. Rows drawn from
    /// the same state are left as they are.
    pub(crate) fn draw_overview_rows(&mut self) {
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let outputs: Vec<Output> = v.grids.iter().map(|g| g.output.clone()).collect();
        let count = v.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        let maps = (v.rows.iter())
            .map(|r| {
                (0..r.cells.len())
                    .map(|n| self.overview_map(n, r.area))
                    .collect()
            })
            .collect();
        let scales: Vec<i32> = (outputs.iter())
            .map(|o| self.target_at(Some(o)).scale())
            .collect();
        let rows = v.rows.clone();
        let wanted: Vec<Vec<Option<DeskStill>>> = (rows.iter().zip(&outputs).zip(&scales))
            .map(|((r, o), &s)| {
                (r.scaled(s).pictures.iter().enumerate())
                    .map(|(n, &p)| {
                        let b = overview::wallpaper_box(p, s);
                        self.desk_still(o, n, b.width, b.height)
                    })
                    .collect()
            })
            .collect();
        self.keep_overview_walls(&wanted);
        let Some(v) = self.overview.view.as_ref() else {
            return;
        };
        let walls = (wanted.into_iter())
            .map(|r| {
                (r.into_iter())
                    .map(|k| {
                        let k = k?;
                        let wall = v.walls.iter().find(|w| w.key == k)?;
                        Some((k, wall.still.stage()))
                    })
                    .collect()
            })
            .collect();
        let now = RowsDrawn {
            rows,
            scales,
            names: (0..count).map(|n| self.desktop_name(n)).collect(),
            maps,
            current: self.desktops.current,
            hot: v.model.hot_desk,
            focus: v.model.desk_focus,
            walls,
        };
        let last = v.rows_drawn.as_ref();
        if last == Some(&now) {
            return;
        }
        let moved = last
            .is_none_or(|d| (&d.rows, &d.scales, &d.maps) != (&now.rows, &now.scales, &now.maps));
        let buffers = v.row_buffers.clone();
        if moved {
            let mut unused = Vec::new();
            for g in 0..now.rows.len() {
                unused.extend(self.place_desk_pictures(
                    g,
                    &now.rows[g],
                    &now.maps[g],
                    now.scales[g],
                ));
            }
            // After every row, so a window moving between desktops is never suspended in between.
            for id in unused {
                self.thumb_drop(id);
            }
        }
        for (g, (row, buffer)) in now.rows.iter().zip(buffers).enumerate() {
            self.scene.set_enabled(buffer, !row.cells.is_empty());
            if row.cells.is_empty() {
                continue;
            }
            let walls = self
                .overview
                .view
                .as_ref()
                .map_or(&[][..], |v| &v.walls[..]);
            // The windows are on the desktops' trees, above this buffer.
            let desks: Vec<overview::Desk> = (now.names.iter().zip(&now.walls[g]))
                .map(|(name, wall)| overview::Desk {
                    name,
                    windows: &[],
                    live: &[],
                    icons: &[],
                    wallpaper: wall.as_ref().and_then(|(k, _)| {
                        walls
                            .iter()
                            .find(|w| w.key == *k)
                            .and_then(|w| w.still.shown())
                    }),
                })
                .collect();
            let target = self.target_at(Some(&outputs[g]));
            let scale = now.scales[g];
            let theme = self.config.theme.scaled(scale);
            let layout = row.scaled(scale);
            let bottom = layout.cells.iter().map(|c| c.bottom()).max().unwrap_or(1);
            let mut canvas = Canvas::new(layout.area.width.max(1) as u32, bottom.max(1) as u32);
            interfaces::draw_overview_desktops(
                &mut canvas,
                &theme,
                self.text.for_target(target),
                &layout,
                &desks,
                row.area,
                now.current,
                now.hot,
                now.focus.filter(|f| f.0 == g).map(|f| f.1),
            );
            upload_scaled(&mut self.scene, buffer, &canvas, scale);
        }
        if let Some(v) = self.overview.view.as_mut() {
            v.rows_drawn = Some(now);
        }
        crate::access::touch(self);
    }

    /// Keep the wallpaper stills `wanted` holds, dropping the rest, and start making those not
    /// kept yet.
    fn keep_overview_walls(&mut self, wanted: &[Vec<Option<DeskStill>>]) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let all: Vec<&DeskStill> = wanted.iter().flatten().flatten().collect();
        let mut fresh: Vec<Wall> = Vec::new();
        for &k in &all {
            if (v.walls.iter().chain(&fresh)).any(|w| w.key == *k) {
                continue;
            }
            let stand_in = (v.walls.iter())
                .filter(|w| w.key.same_picture(k))
                .find_map(|w| w.still.shown())
                .map(|c| {
                    let (w, h) = k.size();
                    c.resample_box(w, h)
                });
            fresh.push(Wall {
                key: k.clone(),
                still: Still::Making {
                    decode: true,
                    stand_in,
                },
            });
        }
        v.walls.retain(|w| all.contains(&&w.key));
        v.sources
            .retain(|d| all.iter().any(|k| k.source() == d.source));
        let fresh: Vec<DeskStill> = fresh
            .into_iter()
            .map(|w| {
                let k = w.key.clone();
                v.walls.push(w);
                k
            })
            .collect();
        // Every still made without a new decode first, so the decode cuts below cover only the
        // stills left waiting.
        let mut waiting = Vec::new();
        for k in fresh {
            if self.make_desk_still(k.clone(), State::overview_wall_made) {
                self.overview_wall_composing(&k);
                continue;
            }
            let Some(v) = self.overview.view.as_ref() else {
                return;
            };
            let kept = (v.sources.iter())
                .find(|d| d.source == k.source() && Cut::covers(Some(d.cut), k.cut()))
                .and_then(|d| match &d.picture {
                    Held::Kept(src) => Some(src.clone()),
                    _ => None,
                });
            match kept {
                Some(src) => {
                    self.overview_wall_composing(&k);
                    self.compose_desk_still(k, src, State::overview_wall_made);
                }
                None => waiting.push(k),
            }
        }
        for k in waiting {
            let source = k.source();
            let Some(v) = self.overview.view.as_mut() else {
                return;
            };
            let covered = (v.sources.iter())
                .find(|d| d.source == source && Cut::covers(Some(d.cut), k.cut()));
            match covered.map(|d| &d.picture) {
                Some(Held::Decoding) => continue,
                Some(Held::Failed) => {
                    if let Some(w) = v.walls.iter_mut().find(|w| w.key == k) {
                        w.still = Still::Failed;
                    }
                    continue;
                }
                Some(Held::Kept(_) | Held::Released) | None => {}
            }
            // Stills composed from the decode replaced here stay shown; those waiting for it
            // are composed from the new one.
            let cut = (v.walls.iter())
                .filter(|w| w.key.source() == source)
                .filter(|w| matches!(w.still, Still::Making { decode: true, .. }))
                .fold(k.cut(), |c, w| covering(c, w.key.cut()));
            let stop = Arc::new(AtomicBool::new(false));
            let d = Decode {
                source: source.clone(),
                cut,
                stop: stop.clone(),
                picture: Held::Decoding,
            };
            v.sources.retain(|d| d.source != source);
            v.sources.push(d);
            self.decode_desk_source(source, cut, stop, State::overview_source_decoded);
        }
    }

    /// A job makes the rows' still `key`: it waits for no decode.
    fn overview_wall_composing(&mut self, key: &DeskStill) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let wall = v.walls.iter_mut().find(|w| w.key == *key);
        if let Some(Still::Making { decode, .. }) = wall.map(|w| &mut w.still) {
            *decode = false;
        }
    }

    /// A file the rows' wallpaper stills share is decoded: each still waiting for it is composed
    /// from it, unless the rows want it no more or a later decode replaced this one. When it
    /// does not decode, they show the desktop colour.
    fn overview_source_decoded(
        &mut self,
        source: DeskSource,
        stop: &Arc<AtomicBool>,
        picture: Option<Arc<Canvas>>,
    ) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let Some(d) =
            (v.sources.iter_mut()).find(|d| d.source == source && Arc::ptr_eq(&d.stop, stop))
        else {
            return;
        };
        d.picture = match &picture {
            None => Held::Failed,
            Some(_) if matches!(d.cut.position, Position::Center | Position::Tile) => {
                Held::Released
            }
            Some(p) => Held::Kept(p.clone()),
        };
        let mut waiting = Vec::new();
        for w in (v.walls.iter_mut()).filter(|w| w.key.source() == source) {
            if let Still::Making { decode, .. } = &mut w.still
                && *decode
            {
                *decode = false;
                waiting.push(w.key.clone());
            }
        }
        let Some(picture) = picture else {
            for w in (v.walls.iter_mut()).filter(|w| waiting.contains(&w.key)) {
                w.still = Still::Failed;
            }
            self.redraw_changed(|s| s.draw_overview_rows());
            return;
        };
        for k in waiting {
            self.compose_desk_still(k, picture.clone(), State::overview_wall_made);
        }
    }

    /// A wallpaper still the rows wanted is made: they show it, unless they want it no more. One of
    /// a picture its output shows is kept for the next overview.
    fn overview_wall_made(&mut self, key: DeskStill, still: Option<Canvas>) {
        let wanted =
            (self.overview.view.as_ref()).is_some_and(|v| v.walls.iter().any(|w| w.key == key));
        if !wanted {
            return;
        }
        if let Some(made) = &still {
            self.keep_desk_still(&key, made);
        }
        let Some(w) =
            (self.overview.view.as_mut()).and_then(|v| v.walls.iter_mut().find(|w| w.key == key))
        else {
            return;
        };
        w.still = still.map_or(Still::Failed, Still::Made);
        self.redraw_changed(|s| s.draw_overview_rows());
    }

    /// Keep row `g`'s live pictures on `maps` at `scale`, a desktop tree per picture box of `row`,
    /// each window a picture or an outline stacked as on screen; returns the pictures no window
    /// kept, for the caller to drop once every row is placed.
    fn place_desk_pictures(
        &mut self,
        g: usize,
        row: &OverviewLayout,
        maps: &[Vec<Mapped>],
        scale: i32,
    ) -> Vec<ThumbId> {
        let Some(v) = self.overview.view.as_mut() else {
            return Vec::new();
        };
        let parent = v.row_pictures[g].tree;
        let mut desks = std::mem::take(&mut v.row_pictures[g].desks);
        let gone = desks.split_off(row.pictures.len().min(desks.len()));
        while desks.len() < row.pictures.len() {
            desks.push(DeskPictures {
                tree: self.scene.tree_create(parent),
                thumbs: Vec::new(),
                outlines: Vec::new(),
            });
        }
        let mut unused = Vec::new();
        for d in gone {
            self.scene.destroy(d.tree);
            unused.extend(d.thumbs.into_iter().flatten());
        }
        for (desk, (&p, map)) in desks.iter_mut().zip(row.pictures.iter().zip(maps)) {
            self.scene.set_position(desk.tree, p.x, p.y);
            let size = Rect::new(0, 0, p.width, p.height);
            let clip = Rectangle::new((0, 0).into(), (p.width, p.height).into());
            self.scene.set_clip(desk.tree, Some(clip));
            let wells: Vec<Rect> = (map.iter())
                .map(|m| overview::map_box(size, row.area, m.frame, 1))
                .collect();
            let cells: Vec<_> = (map.iter().zip(&wells))
                .map(|(m, &well)| m.live.then_some((m.window, well)))
                .collect();
            let old = std::mem::take(&mut desk.thumbs);
            let (placed, left) =
                self.place_thumbs_keeping(old, desk.tree, &cells, scale, Framing::Framed);
            desk.thumbs = placed;
            unused.extend(left);
            for b in std::mem::take(&mut desk.outlines) {
                self.scene.destroy(b);
            }
            let mut stack: Vec<NodeId> = Vec::with_capacity(map.len());
            for (i, &well) in wells.iter().enumerate() {
                if let Some(b) = desk.thumbs[i].and_then(|id| self.thumb_buffer(id)) {
                    stack.push(b.into());
                    continue;
                }
                // Framed where the picture box cuts it, as `overview::draw_map` draws it.
                let shown = well.intersect(&size);
                if shown.is_empty() {
                    continue;
                }
                let b = self.scene.buffer_create(desk.tree);
                let icon = self.window_icon(map[i].window, overview::ICON_PX * scale);
                self.draw_desk_outline(b, shown, i + 1 == map.len(), icon.as_ref(), scale);
                desk.outlines.push(b);
                stack.push(b.into());
            }
            if self.scene.children(desk.tree) != &stack[..] {
                self.scene.reorder_in_place(&stack);
            }
        }
        if let Some(v) = self.overview.view.as_mut() {
            v.row_pictures[g].desks = desks;
        }
        unused
    }

    /// Draw outline buffer `b` of a window at `well` in its desktop's picture, `active` for the
    /// desktop's top window, with its `icon`, at `scale`.
    fn draw_desk_outline(
        &mut self,
        b: BufferId,
        well: Rect,
        active: bool,
        icon: Option<&Canvas>,
        scale: i32,
    ) {
        let (w, h) = (well.width * scale, well.height * scale);
        let mut canvas = Canvas::new(w.max(1) as u32, h.max(1) as u32);
        let colors = &self.config.theme.colors;
        let all = canvas.bounds();
        overview::draw_outline(&mut canvas, colors, all, active, icon, scale);
        self.scene.set_position(b, well.x, well.y);
        upload_scaled(&mut self.scene, b, &canvas, scale);
    }

    /// Draw grid `g`, whose first window is `windows[first]`; returns how
    /// many windows it shows.
    fn redraw_overview_grid(&mut self, g: usize, first: usize) -> usize {
        let Some(v) = self.overview.view.as_ref() else {
            return 0;
        };
        let output = v.grids[g].output.clone();
        let n = v.layouts[g].cells.len();
        let windows: Vec<WindowId> = v.windows[first..first + n].to_vec();
        let target = self.target_at(Some(&output));
        let scale = target.scale();
        self.place_overview_thumbs(g, &windows, scale);
        self.place_assist_glass(g);
        let theme = self.config.theme.scaled(scale);
        let pictured: Vec<bool> = self.overview.view.as_ref().map_or_else(Vec::new, |v| {
            v.grids[g].thumbs.iter().map(Option::is_some).collect()
        });
        let icons: Vec<[Option<Canvas>; 2]> = (windows.iter().enumerate())
            .map(|(i, &w)| {
                let stand_in = pictured.get(i) != Some(&true);
                [
                    self.window_icon(w, overview::ICON_PX * scale),
                    stand_in
                        .then(|| self.window_icon(w, overview::STAND_IN_PX * scale))
                        .flatten(),
                ]
            })
            .collect();
        let Some(v) = self.overview.view.as_ref() else {
            return n;
        };
        let grid = &v.grids[g];
        let logical = &v.layouts[g];
        let layout = logical.scaled(scale);
        let text = self.text.for_target(target);
        let mut titles: Vec<(String, bool)> = (windows.iter().zip(&icons))
            .map(|(&w, [icon, _])| {
                let title = self.win(w).map(|x| x.shown_title()).unwrap_or_default();
                (title, icon.is_some())
            })
            .collect();
        if v.assist.is_none() {
            let shown = interfaces::overview_titles(&theme, text, &layout, &titles);
            (titles.iter_mut().zip(shown)).for_each(|(t, shown)| t.0 = shown);
        }
        let mut titles = titles.into_iter().map(|t| t.0);
        let cells: Vec<CellDrawn> = (icons.into_iter().enumerate())
            .map(|(i, [icon, stand_in])| {
                let win = self.win(windows[i]);
                let picture = match (grid.thumbs.get(i), win, logical.well(i)) {
                    (Some(Some(_)), Some(x), Some(well)) => {
                        Some(fit(x.client_w, x.client_h, well, 1).scaled(scale))
                    }
                    _ => None,
                };
                CellDrawn {
                    title: titles.next().unwrap_or_default(),
                    icon,
                    picture,
                    stand_in,
                }
            })
            .collect();
        let local = |i: usize| i.checked_sub(first).filter(|&i| i < n);
        let now = GridDrawn {
            target,
            cells,
            selected: local(v.model.selected).unwrap_or(usize::MAX),
            hot: v.model.hot.and_then(local),
        };
        if grid.drawn.as_ref() == Some(&now) {
            return n;
        }
        let canvas_for = |l: &OverviewLayout| {
            Canvas::new(l.area.width.max(1) as u32, l.area.height.max(1) as u32)
        };
        let chrome = grid.chrome;
        let at_origin = Rect::new(0, 0, 0, 0);
        match &grid.drawn {
            Some(old)
                if v.assist.is_none()
                    && old.target == now.target
                    && old.cells.len() == now.cells.len() =>
            {
                for i in now.changed(old) {
                    let Some(one) = layout.alone(i) else {
                        continue;
                    };
                    let mut canvas = canvas_for(&one);
                    interfaces::draw_overview(
                        &mut canvas,
                        &theme,
                        text,
                        &one,
                        &[now.cells[i].cell(one.area)],
                        if now.selected == i { 0 } else { usize::MAX },
                        (now.hot == Some(i)).then_some(0),
                    );
                    self.scene.buffer_patch_canvas(
                        chrome,
                        (one.area.x, one.area.y).into(),
                        &canvas.pixels,
                        canvas.width as i32,
                    );
                }
            }
            _ => {
                let cells: Vec<_> = now.cells.iter().map(|c| c.cell(at_origin)).collect();
                let mut canvas = canvas_for(&layout);
                if v.assist.is_some() {
                    // A card lights for the keyboard only while none is hovered.
                    let lit = Some(now.selected).filter(|&i| i < n && now.hot.is_none());
                    interfaces::draw_snap_assist(
                        &mut canvas,
                        &theme,
                        text,
                        &layout,
                        &cells,
                        lit,
                        now.hot,
                    );
                } else {
                    interfaces::draw_overview(
                        &mut canvas,
                        &theme,
                        text,
                        &layout,
                        &cells,
                        now.selected,
                        now.hot,
                    );
                }
                upload_scaled(&mut self.scene, chrome, &canvas, scale);
            }
        }
        if let Some(v) = self.overview.view.as_mut() {
            v.grids[g].drawn = Some(now);
        }
        n
    }

    /// Show snap assist's glass under grid `g`'s panel (none without a glass look).
    fn place_assist_glass(&mut self, g: usize) {
        let wanted = crate::glass::wanted(&self.config);
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let area = v.layouts[g].area;
        let Some((tree, backdrop)) = v.grids[g].glass.as_mut() else {
            return;
        };
        let panel = overview::assist_panel((area.width, area.height), 1);
        self.scene.set_position(*tree, panel.x, panel.y);
        let pane = wanted.then(|| {
            crate::glass::sheet_pane(
                (panel.width, panel.height),
                reprisekit::snaplayouts::PANEL_CORNER,
            )
        });
        backdrop.set(&mut self.scene, &self.glass, *tree, pane);
    }

    /// Keep a live picture in each cell's well of grid `g`: one already
    /// showing that window at `scale` is kept, the rest made anew or dropped.
    fn place_overview_thumbs(&mut self, g: usize, windows: &[WindowId], scale: i32) {
        let Some(v) = self.overview.view.as_mut() else {
            return;
        };
        let (parent, old) = (v.grids[g].cells, std::mem::take(&mut v.grids[g].thumbs));
        let cells: Vec<_> = (windows.iter().enumerate())
            .map(|(i, &w)| v.layouts[g].well(i).map(|well| (w, well)))
            .collect();
        let thumbs = self.place_thumbs(old, parent, &cells, scale, Framing::Client);
        if let Some(v) = self.overview.view.as_mut() {
            v.grids[g].thumbs = thumbs;
        }
    }

    /// The open overview's tree: windows by title and a row's desktops, the selected window or the
    /// desktop the keys are on focused.
    pub fn overview_access(&self) -> Option<reprisekit::access::Tree> {
        use reprisekit::access::{ROOT, accesskit::Role};
        let v = self.overview.view.as_ref()?;
        let titles: Vec<String> = v
            .windows
            .iter()
            .map(|&w| self.win(w).map(|x| x.shown_title()).unwrap_or_default())
            .collect();
        let (name, bounds) = match &v.assist {
            Some(_) => (tr!("bar-overview-snap-assist"), v.layouts[0].area),
            None => (tr!("bar-overview-windows"), self.layout_box(None)),
        };
        let mut tree = crate::access::root(Role::Window, &name, bounds);
        let focus = overview::access(
            &titles,
            v.model.selected,
            v.assist.is_some(),
            &v.layouts,
            bounds,
            &mut tree,
            ROOT,
        );
        let r = access_row(&v.model, &v.rows);
        let desk = v.rows.get(r).and_then(|row| {
            let names: Vec<String> = (0..row.cells.len()).map(|n| self.desktop_name(n)).collect();
            let current = self.desktops.current;
            let keys = v.model.desk_focus.filter(|f| f.0 == r).map(|f| f.1);
            overview::access_desktops(&names, current, keys, row, bounds, &mut tree, ROOT)
        });
        tree.set_focus(desk.unwrap_or(focus));
        Some(tree)
    }

    /// The pointer moved to `pos`: the hot corner opens the overview only for a
    /// free pointer (no console lock, button, drag, move, modal or fullscreen window).
    pub fn hot_corner_motion(&mut self, x: f64, y: f64) {
        let corner = self.config.hot_corner;
        if corner == crate::config::HotCorner::None {
            return;
        }
        let outputs = self.desk_boxes();
        let fired = self.overview.corner.motion(corner, (x, y), &outputs);
        if !fired
            || self.desktop_locked()
            || self.overview.view.is_some()
            || self.buttons_down > 0
            || self.drag_running()
            || self.panels.takes_pointer()
            || !matches!(self.interaction, crate::input::Interaction::Idle)
        {
            return;
        }
        let out = self.output_at(x, y);
        let b = self.layout_box(out.as_ref());
        if self.fullscreen_on(b) {
            return;
        }
        self.open_overview();
    }
}

/// The desktops row the overview's tree lists: the one the keys are on, else the first.
fn access_row(model: &Overview, rows: &[OverviewLayout]) -> usize {
    model
        .desk_focus
        .map_or(0, |f| f.0)
        .min(rows.len().saturating_sub(1))
}

/// Snap assist's cards once the window list is `now`: the `offered`
/// windows still open, or None to close it when none is left or `leader`
/// has left its group, which a pick would join.
fn assist_offer(
    snap: &Snapping,
    leader: WindowId,
    offered: &[WindowId],
    now: &[WindowId],
) -> Option<Vec<WindowId>> {
    snap.group_of(leader)?;
    let left: Vec<WindowId> = (offered.iter().copied())
        .filter(|w| now.contains(w))
        .collect();
    (!left.is_empty()).then_some(left)
}

/// The empty zones snap assist outlines: every one after the zone its grid fills.
fn waiting_zones(zones: &[(usize, Rect)]) -> Vec<Rect> {
    zones.iter().skip(1).map(|&(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(syms: &[u32], mods: u32) -> DialogKey {
        DialogKey {
            syms: syms.to_vec(),
            mods,
            edit: None,
        }
    }

    #[test]
    fn a_hover_asks_for_frames_only_on_the_output_of_the_grid_it_lights() {
        use crate::backend::take_asked_outputs;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.open_overview();
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert_eq!(v.layouts.len(), 2, "a grid per output");
        assert_eq!(v.layouts[0].cells.len(), 2, "both windows on TEST-1's grid");
        take_asked_outputs();
        h.state.overview_hover(Some(Spot::Window(1)));
        assert_eq!(take_asked_outputs(), ["TEST-1"], "a cell lights on TEST-1");
        h.state.overview_hover(None);
        assert_eq!(take_asked_outputs(), ["TEST-1"], "and goes dark");
    }

    /// Each grid's chrome.
    fn chromes(h: &crate::harness::Harness) -> Vec<Vec<u32>> {
        let v = h.state.overview.view.as_ref().expect("the overview");
        (v.grids.iter())
            .map(|g| h.state.scene.buffer_canvas(g.chrome).expect("drawn"))
            .collect()
    }

    #[test]
    fn every_step_of_the_overview_shows_what_a_whole_redraw_shows() {
        use smithay::output::Scale;
        for look in ["classic", "blue", "glass"] {
            for scale in [
                Scale::Integer(1),
                Scale::Fractional(1.25),
                Scale::Integer(2),
            ] {
                let config = format!("[appearance]\ninterface = \"{look}\"\n");
                let config = crate::config::Config::parse(&config).expect("a config");
                let mut h = crate::harness::Harness::with_config(config);
                let o = h.output("TEST-1", 1600, 900);
                o.change_current_state(None, None, Some(scale), None);
                h.state.update_layout();
                let mut c = h.connect();
                let titles = ["Terminal", "A title far too long for its row", "Files"];
                let tops: Vec<_> = (titles.iter())
                    .map(|t| h.map_titled(&mut c, "app", t, (300, 200)))
                    .collect();
                h.state.open_overview();
                let same = |h: &mut crate::harness::Harness, step: &str| {
                    let patched = chromes(h);
                    h.state.redraw_overview();
                    let whole = chromes(h);
                    assert!(patched == whole, "{look} at {scale:?}: {step}");
                };
                same(&mut h, "opened");
                for i in [Some(0), Some(1), Some(2), Some(1), None, Some(0)] {
                    h.state.overview_hover(i.map(Spot::Window));
                    same(&mut h, "a hover");
                }
                h.state.overview_select(2);
                same(&mut h, "the selection moved");
                // Nothing redraws for a new title or picture until the next step.
                c.side.shells[tops[0].shell]
                    .toplevel
                    .set_title("Renamed".into());
                h.roundtrip(&mut c);
                h.state.overview_hover(Some(Spot::Window(0)));
                same(&mut h, "a window renamed");
                h.map_titled(&mut c, "app", "New", (200, 300));
                h.state.overview_refresh();
                same(&mut h, "a window opened");
                h.state.overview_hover(Some(Spot::Window(3)));
                same(&mut h, "the new window lit");
            }
        }
    }

    #[test]
    fn a_hover_after_the_output_turned_draws_every_title_in_the_new_order() {
        let (mut h, out) = crate::harness::Harness::subpixel_rgb();
        let mut c = h.connect();
        for t in ["Terminal", "Files", "Letters"] {
            h.map_titled(&mut c, "app", t, (300, 200));
        }
        h.state.open_overview();
        let before = chromes(&h);
        let half = smithay::utils::Transform::_180;
        out.change_current_state(None, Some(half), None, None);
        h.state.overview_hover(Some(Spot::Window(1)));
        let hovered = chromes(&h);
        assert!(hovered != before, "the output's text order changed");
        h.state.redraw_overview();
        assert!(hovered == chromes(&h), "what a whole redraw shows");
    }

    #[test]
    fn a_hover_draws_only_the_cells_it_moves_between() {
        const UNDRAWN: u32 = 0x0102_0304;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        for name in ["one", "two", "three", "four"] {
            h.map_toplevel(&mut c, name, 300, 200);
        }
        h.state.open_overview();
        h.state.overview_hover(Some(Spot::Window(1)));
        let v = h.state.overview.view.as_ref().expect("the overview");
        let layout = v.layouts[0].clone();
        let sizes: Vec<_> = v
            .layouts
            .iter()
            .map(|l| (l.area.width, l.area.height))
            .collect();
        let buffers: Vec<_> = v.grids.iter().map(|g| g.chrome).collect();
        let drawn = |h: &mut crate::harness::Harness, to: Option<Spot>| -> Vec<Vec<usize>> {
            for (&b, &(w, hh)) in buffers.iter().zip(&sizes) {
                let blank = vec![UNDRAWN; (w * hh) as usize];
                h.state.scene.buffer_set_canvas(b, &blank, w, hh);
            }
            h.state.overview_hover(to);
            (chromes(h).iter())
                .map(|px| (0..px.len()).filter(|&i| px[i] != UNDRAWN).collect())
                .collect()
        };
        let got = drawn(&mut h, Some(Spot::Window(2)));
        let width = layout.area.width;
        let boxes = [1, 2].map(|i| layout.alone(i).expect("a cell").area);
        assert!(!got[0].is_empty(), "the lit cell moved");
        assert!(
            (got[0].iter()).all(|&i| boxes
                .iter()
                .any(|b| b.contains(i as i32 % width, i as i32 / width))),
            "only the cell left and the one entered"
        );
        assert!(got[1].is_empty(), "nothing on the other output");
        let got = drawn(&mut h, Some(Spot::Window(2)));
        assert!(
            got.iter().all(Vec::is_empty),
            "the same hover draws nothing"
        );
    }

    #[test]
    fn the_overviews_pictures_are_cells_of_one_texture() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        for name in ["one", "two", "three"] {
            h.map_toplevel(&mut c, name, 300, 200);
        }
        h.state.open_overview();
        let v = h.state.overview.view.as_ref().expect("the overview");
        let ids: Vec<ThumbId> = v.grids[0].thumbs.iter().flatten().copied().collect();
        assert_eq!(ids.len(), 3, "a picture per window");
        let sheets: Vec<Option<u64>> = ids.iter().map(|&id| h.state.thumb_sheet(id)).collect();
        assert!(sheets[0].is_some(), "drawn into a shared texture");
        assert!(sheets.iter().all(|s| *s == sheets[0]), "one: {sheets:?}");
    }

    #[test]
    fn a_window_mapped_under_the_overview_sends_a_minimized_one_no_configure() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.set_minimized(a.id, true);
        h.state.open_overview();
        h.roundtrip(&mut c);
        assert!(h.state.live_previews.shows(a.id), "its cell shows it live");
        let before = c.side.shells[a.shell].configures;
        h.map_toplevel(&mut c, "three", 300, 200);
        h.state.overview_refresh();
        h.roundtrip(&mut c);
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert_eq!(v.windows.len(), 3, "the new window joined");
        assert_eq!(c.side.shells[a.shell].configures, before);
    }

    #[test]
    fn opening_the_overview_over_a_minimized_windows_preview_panel_never_suspends_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.set_minimized(a.id, true);
        let bar = &h.state.bars[0];
        let i = (bar.slots.iter().position(|s| s.windows == [a.id])).expect("its task button");
        let tree = bar.tree;
        crate::taskpreview::hover(&mut h.state, tree, crate::taskbar::TaskbarHit::Task(i));
        h.until("the panel", |s| s.task_preview.is_shown());
        h.roundtrip(&mut c);
        let heard = &c.side.shells[a.shell].suspended;
        assert_eq!(
            heard.last(),
            Some(&false),
            "its picture in the panel wakes it"
        );
        let heard = heard.len();
        h.state.open_overview();
        h.roundtrip(&mut c);
        assert!(
            !h.state.task_preview.is_shown(),
            "the overview takes the panel down"
        );
        assert!(h.state.live_previews.shows(a.id), "its cell shows it live");
        assert_eq!(
            c.side.shells[a.shell].suspended[heard..],
            [false; 0],
            "the panel's picture hands over to the cell's with no configure"
        );
    }

    #[test]
    fn picking_a_minimized_window_in_the_overview_never_suspends_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.set_minimized(a.id, true);
        h.state.open_overview();
        h.roundtrip(&mut c);
        assert_eq!(c.side.shells[a.shell].suspended.last(), Some(&false));
        let heard = c.side.shells[a.shell].suspended.len();
        let v = h.state.overview.view.as_ref().expect("the overview");
        let i = v.windows.iter().position(|&w| w == a.id).unwrap();
        h.state.overview_activate(i);
        h.roundtrip(&mut c);
        assert!(!h.state.win(a.id).unwrap().minimized, "it came up");
        assert!(
            !c.side.shells[a.shell].suspended[heard..].contains(&true),
            "never suspended between the pictures and the restore"
        );
    }

    #[test]
    fn grids_take_no_hits_while_they_slide() {
        let layout = OverviewLayout::compute(2, Rect::new(0, 0, 1000, 600), 0);
        let c = layout.cells[0];
        let (x, y) = (c.x + c.width / 2, c.y + c.height / 2);
        let layouts = [layout];
        assert_eq!(
            resting_hit(&layouts, &[], false, x, y),
            Some(Spot::Window(0))
        );
        assert_eq!(resting_hit(&layouts, &[], true, x, y), None);
    }

    #[test]
    fn a_released_fade_runs_on_from_where_the_fingers_left_it() {
        let (span, ms) = fade_run(0.6, true, 200);
        assert!((span.0 - 0.6).abs() < 1e-6);
        assert_eq!((span.1, ms), (1.0, 80));
        assert_eq!(fade_at(span, ms, 0.0), Some(0.6));
        let mid = fade_at(span, ms, 40.0).unwrap();
        assert!(mid > 0.8 && mid < 1.0, "eased past halfway: {mid}");
        assert_eq!(fade_at(span, ms, 80.0), None);
        let (span, ms) = fade_run(0.6, false, 200);
        assert_eq!((span.1, ms), (0.0, 120));
        assert!(fade_at(span, ms, 60.0).unwrap() < 0.3);
        assert_eq!(fade_run(1.0, true, 200).1, 40, "the shortest run");
        assert_eq!(
            fade_run(0.5, false, 0).1,
            1,
            "no animation ends on the next frame"
        );
    }

    #[test]
    fn keys_map_to_the_overview_s_own() {
        assert_eq!(key_of(&press(&[keys::KEY_Left], 0)), Some(Key::Left));
        assert_eq!(key_of(&press(&[keys::KEY_KP_Down], 0)), Some(Key::Down));
        assert_eq!(key_of(&press(&[keys::KEY_Tab], 0)), Some(Key::Tab));
        assert_eq!(
            key_of(&press(&[keys::KEY_Tab], keys::MOD_SHIFT)),
            Some(Key::BackTab)
        );
        assert_eq!(
            key_of(&press(&[keys::KEY_ISO_Left_Tab], keys::MOD_SHIFT)),
            Some(Key::BackTab)
        );
        assert_eq!(key_of(&press(&[keys::KEY_Return], 0)), Some(Key::Enter));
        assert_eq!(key_of(&press(&[keys::KEY_Escape], 0)), Some(Key::Escape));
        assert_eq!(key_of(&press(&[keys::KEY_a], 0)), None, "text goes on");
    }

    #[test]
    fn snap_assist_outlines_the_empty_zones_after_the_one_it_fills() {
        let (a, b, c) = (
            Rect::new(0, 0, 640, 1032),
            Rect::new(640, 0, 640, 1032),
            Rect::new(1280, 0, 640, 1032),
        );
        assert_eq!(waiting_zones(&[(0, a), (1, b), (2, c)]), vec![b, c]);
        assert_eq!(
            waiting_zones(&[(2, c)]),
            Vec::<Rect>::new(),
            "the last zone"
        );
        assert_eq!(waiting_zones(&[]), Vec::<Rect>::new());
    }

    #[test]
    fn snap_assist_closes_once_its_snapped_window_leaves_the_group() {
        use crate::snap::{Splits, ZoneLayout};
        let (a, b, c, d) = (
            WindowId::next(),
            WindowId::next(),
            WindowId::next(),
            WindowId::next(),
        );
        let thirds = ZoneLayout::parse("1|1|1").unwrap();
        let splits = Splits::new(&thirds, Rect::new(0, 0, 1920, 1032));
        let mut snap = Snapping::default();
        snap.new_group(a, "DP-1", &thirds, splits, 0);
        snap.join_group(a, b, 1);
        assert_eq!(
            assist_offer(&snap, a, &[c, d], &[a, b, d]),
            Some(vec![d]),
            "a closed card goes"
        );
        assert_eq!(assist_offer(&snap, a, &[c], &[a, b]), None, "no card left");
        snap.forget_window(a);
        assert_eq!(
            assist_offer(&snap, a, &[c, d], &[b, c, d]),
            None,
            "the snapped window closed, though its group has another member"
        );
    }

    /// The overview's opacity, `None` while it is closed; panics on a fade still running.
    fn shown(s: &State) -> Option<f32> {
        let v = s.overview.view.as_ref()?;
        assert!(v.fade.is_none(), "no fade runs on");
        Some(s.scene.opacity(v.tree).unwrap_or(1.0))
    }

    #[test]
    fn a_key_mid_overview_swipe_settles_the_swipe_and_acts_on_the_overview_shown() {
        const KEY_ESC: u32 = 1;
        const KEY_ENTER: u32 = 28;
        const KEY_RIGHT: u32 = 106;
        for opening in [true, false] {
            for (name, key, stays_open) in [
                ("Enter", KEY_ENTER, false),
                ("Escape", KEY_ESC, false),
                ("Right", KEY_RIGHT, true),
            ] {
                let what = format!(
                    "{name} mid {} swipe",
                    if opening { "opening" } else { "closing" }
                );
                let config = crate::config::Config {
                    base: repriseconf::config::Config {
                        workspaces: 4,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut h = crate::harness::Harness::with_config(config);
                h.output("TEST-1", 1024, 768);
                let mut c = h.connect();
                let a = h.map_toplevel(&mut c, "test.app", 300, 200);
                let b = h.map_toplevel(&mut c, "test.other", 300, 200);
                h.dispatch();
                if !opening {
                    h.state.open_overview();
                }
                let step = if opening { (0.0, -60.0) } else { (0.0, 60.0) };
                let mut picked = None;
                let held = |h: &mut crate::harness::Harness| {
                    let v = h.state.overview.view.as_ref().expect("the overview shows");
                    let o = h.state.scene.opacity(v.tree).unwrap_or(1.0);
                    assert!(
                        o > 0.0 && o < 1.0,
                        "{what}: the overview is part faded: {o}"
                    );
                    picked = Some(v.windows[v.model.selected]);
                    h.key(key, true);
                    h.key(key, false);
                    assert!(
                        h.state.pointers.swipe.is_none(),
                        "{what}: the key settles the swipe"
                    );
                    assert_eq!(
                        shown(&h.state),
                        stays_open.then_some(1.0),
                        "{what}: the overview is fully open or closed"
                    );
                };
                h.swipe_around(3, &[step; 2], held, &[step; 2]);
                assert_eq!(
                    shown(&h.state),
                    stays_open.then_some(1.0),
                    "{what}: the fingers moving on and lifting leave the overview as the key did"
                );
                assert_eq!(
                    h.state.desktops.current, 0,
                    "{what}: the lift switches nothing"
                );
                match key {
                    KEY_ENTER => assert_eq!(h.state.focused, picked, "{what}: brings up the pick"),
                    KEY_ESC => assert_eq!(h.state.focused, Some(b.id), "{what}: b keeps the focus"),
                    _ => {
                        h.key(KEY_ENTER, true);
                        h.key(KEY_ENTER, false);
                        assert_eq!(h.state.focused, Some(a.id), "{what}: Right picked a");
                        assert_eq!(shown(&h.state), None, "{what}: Enter closes the overview");
                    }
                }
                h.swipe(3, &[(60.0, 0.0); 6]);
                assert_eq!(
                    h.state.desktops.current, 1,
                    "{what}: the next swipe switches"
                );
                assert!(h.state.pointers.swipe.is_none(), "{what}: and is let go");
            }
        }
    }

    /// Four desktops, windows "one" and "two" mapped on the first and the overview open.
    fn four_desktops() -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        WindowId,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        let one = h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.open_overview();
        (h, c, one.id)
    }

    fn middle(r: Rect) -> (f64, f64) {
        (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2))
    }

    #[test]
    fn a_scale_change_lays_the_open_overview_out_over_the_outputs_new_box() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1920, 1080);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        h.state.open_overview();
        h.state.overview.view.as_mut().unwrap().model.desk_focus = Some((0, 3));
        o.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
        h.state.update_layout();
        let screen = h.state.layout_box(Some(&o));
        assert_eq!((screen.width, screen.height), (960, 540));
        let v = h
            .state
            .overview
            .view
            .as_ref()
            .expect("the overview stays open");
        let (row, grid) = (&v.rows[0], &v.layouts[0]);
        assert_eq!(row.area, screen);
        assert!(
            (row.cells.iter()).all(|c| c.x >= 0 && c.right() <= screen.width),
            "every desktop on the screen"
        );
        assert!(grid.area.width <= screen.width && grid.area.height <= screen.height);
        assert!((grid.cells.iter()).all(|c| c.right() <= grid.area.width));
        let at = h.state.scene.position(v.row_buffers[0]).unwrap();
        assert_eq!(
            (at.x, at.y),
            (screen.x, screen.y),
            "the row's buffer moves with it"
        );
        let at = h.state.scene.position(v.grids[0].cells).unwrap();
        assert_eq!((at.x, at.y), (grid.area.x, grid.area.y));
        let shade = h.state.scene.rect_size(v.shade.unwrap()).unwrap();
        assert_eq!((shade.w, shade.h), (960, 540), "the dim covers the screen");
        assert_eq!(
            v.model.desk_focus,
            Some((0, 3)),
            "the keys stay on the last desktop"
        );
    }

    #[test]
    fn a_refresh_keeps_the_grids_over_the_boxes_they_were_laid_out_over() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1920, 1080);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        h.state.open_overview();
        let old = h.state.overview.view.as_ref().unwrap().rows[0].area;
        o.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.overview_refresh();
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert_eq!(v.windows.len(), 2, "the new window joined");
        assert_eq!(v.rows[0].area, old, "the row stays until the layout pass");
        h.state.update_layout();
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert_eq!(v.rows[0].area, h.state.layout_box(Some(&o)));
    }

    #[test]
    fn a_refresh_while_a_screen_has_no_mode_keeps_the_overview_open() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        h.state.open_overview();
        let mode = o.current_mode().unwrap();
        o.delete_mode(mode);
        h.state.overview_refresh();
        assert!(h.state.overview.view.is_some());
        o.change_current_state(Some(mode), None, None, None);
    }

    #[test]
    fn a_scale_change_lets_go_of_a_press_on_a_window() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        let one = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.open_overview();
        let (x, y) = press_cell(&mut h, one);
        h.pointer_to(x, y + 30.0);
        assert!(h.state.overview_dragging());
        o.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
        h.state.update_layout();
        let v = h
            .state
            .overview
            .view
            .as_ref()
            .expect("the overview stays open");
        assert!(v.model.drag.is_none());
        assert!(v.drag_icon.is_none(), "its icon goes");
        h.button(BTN_LEFT, false);
        assert_eq!(
            h.state.desktop_of(one),
            Some(0),
            "the release drops nothing"
        );
    }

    #[test]
    fn a_swipe_committing_under_the_overview_keeps_the_keys_in_the_row() {
        let (mut h, _c, _) = four_desktops();
        let v = h.state.overview.view.as_mut().unwrap();
        (v.model.desk_focus, v.model.hot_desk) = (Some((0, 2)), Some(3));
        h.state.overview_slide_target(1);
        h.state.overview_slide_commit();
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert!(
            v.windows.is_empty(),
            "the second desktop's grids are the open ones"
        );
        assert_eq!(
            (v.model.desk_focus, v.model.hot_desk),
            (Some((0, 2)), Some(3))
        );
    }

    #[test]
    fn one_desktop_shows_no_row() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(1);
        h.state.open_overview();
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert!(v.rows.iter().all(|r| r.cells.is_empty()));
    }

    #[test]
    fn a_click_on_a_desktop_shows_it_under_the_open_overview() {
        let (mut h, _c, _) = four_desktops();
        let v = h.state.overview.view.as_ref().expect("the overview");
        let row = v.rows[0].clone();
        assert_eq!(row.cells.len(), 4, "a cell per desktop");
        let below = row.cells[0].bottom();
        assert!(
            v.layouts[0].cells.iter().all(|c| c.y > below),
            "the grid under the row"
        );
        let (x, y) = middle(row.cells[2]);
        h.click(x, y);
        assert_eq!(h.state.desktops.current, 2);
        let v = h
            .state
            .overview
            .view
            .as_ref()
            .expect("the overview stays open");
        assert!(v.windows.is_empty(), "the third desktop holds no window");
    }

    #[test]
    fn a_window_dragged_onto_a_desktop_moves_there() {
        let (mut h, _c, one) = four_desktops();
        let v = h.state.overview.view.as_ref().expect("the overview");
        let i = v.windows.iter().position(|&w| w == one).unwrap();
        let (x, y) = middle(v.layouts[0].cells[i]);
        let (dx, dy) = middle(v.rows[0].cells[3]);
        h.pointer_to(x, y);
        h.button(BTN_LEFT, true);
        h.pointer_to(x + 20.0, y);
        assert!(h.state.overview_dragging());
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(v.drag_icon.is_some(), "its icon follows the pointer");
        h.pointer_to(dx, dy);
        h.button(BTN_LEFT, false);
        assert_eq!(h.state.desktop_of(one), Some(3));
        assert_eq!(h.state.desktops.current, 0, "the desktop stays");
        let v = h
            .state
            .overview
            .view
            .as_ref()
            .expect("the overview stays open");
        assert!(!v.windows.contains(&one), "it left this desktop's grid");
        assert!(v.drag_icon.is_none());
    }

    fn cursor(name: &str) -> smithay::input::pointer::CursorImageStatus {
        smithay::input::pointer::CursorImageStatus::Named(name.parse().unwrap())
    }

    /// Press the middle of window `w`'s cell on the open overview's first grid.
    fn press_cell(h: &mut crate::harness::Harness, w: WindowId) -> (f64, f64) {
        let v = h.state.overview.view.as_ref().expect("the overview");
        let i = v.windows.iter().position(|&x| x == w).unwrap();
        let l = &v.layouts[0];
        let (x, y) = middle(l.cells[i]);
        let (x, y) = (x + f64::from(l.area.x), y + f64::from(l.area.y));
        h.pointer_to(x, y);
        h.button(BTN_LEFT, true);
        (x, y)
    }

    #[test]
    fn a_window_dropped_off_the_desktops_stays_and_nothing_activates() {
        let (mut h, _c, one) = four_desktops();
        let (x, y) = press_cell(&mut h, one);
        h.pointer_to(x, 2.0);
        assert_eq!(h.state.cursor, cursor("move"));
        h.button(BTN_LEFT, false);
        assert_eq!(h.state.desktop_of(one), Some(0));
        assert!(h.state.overview.view.is_some(), "nothing activates");
        assert_eq!(h.state.cursor, cursor("default"), "the drag's cursor goes");
        press_cell(&mut h, one);
        h.pointer_to(x, 2.0);
        h.pointer_to(x, y);
        h.button(BTN_LEFT, false);
        assert!(
            h.state.overview.view.is_some(),
            "a drag back onto its cell activates nothing"
        );
    }

    #[test]
    fn a_click_that_drifts_on_its_cell_activates_the_window() {
        let (mut h, _c, one) = four_desktops();
        let (x, y) = press_cell(&mut h, one);
        h.pointer_to(x + 5.0, y);
        h.button(BTN_LEFT, false);
        assert!(h.state.overview.view.is_none(), "the overview closed");
        assert_eq!(h.state.focused, Some(one));
    }

    #[test]
    fn a_layout_pass_that_moves_no_screen_leaves_snap_assist_open() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "a", 300, 200).id;
        h.map_toplevel(&mut c, "b", 300, 200);
        h.state
            .open_snap_assist(a, vec![(1, Rect::new(512, 0, 512, 700))]);
        let thumbs = |h: &crate::harness::Harness| {
            let v = h.state.overview.view.as_ref().expect("snap assist");
            v.grids[0].thumbs.clone()
        };
        let before = thumbs(&h);
        h.state.update_layout();
        assert!(h.state.snap_assist_open());
        assert_eq!(thumbs(&h), before, "the pictures kept");
        o.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
        h.state.update_layout();
        assert!(!h.state.snap_assist_open(), "a new scale closes it");
    }

    #[test]
    fn under_snap_assist_a_drifting_click_picks_the_window_without_a_drag() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "a", 300, 200).id;
        let b = h.map_toplevel(&mut c, "b", 300, 200).id;
        h.state
            .open_snap_assist(a, vec![(1, Rect::new(512, 0, 512, 700))]);
        assert!(h.state.snap_assist_open());
        let (x, y) = press_cell(&mut h, b);
        h.pointer_to(x + 5.0, y);
        assert!(!h.state.overview_dragging(), "nowhere to drop");
        assert_eq!(h.state.cursor, cursor("default"));
        h.button(BTN_LEFT, false);
        assert!(!h.state.snap_assist_open(), "b was picked");
        let r = h.state.win(b).expect("b").frame_rect();
        assert!(r.x >= 512, "b fills the zone: {r:?}");
    }

    #[test]
    fn a_cancelled_touch_activates_and_moves_nothing() {
        let (mut h, _c, one) = four_desktops();
        h.add_touchscreen();
        let v = h.state.overview.view.as_ref().expect("the overview");
        let i = v.windows.iter().position(|&w| w == one).unwrap();
        let (x, y) = middle(v.layouts[0].cells[i]);
        let (dx, dy) = middle(v.rows[0].cells[3]);
        h.finger_down(0, x, y);
        h.finger_cancel(0);
        assert!(
            h.state.overview.view.is_some(),
            "a cancelled tap activates nothing"
        );
        h.finger_down(0, x, y);
        h.finger_to(0, x, y + 30.0);
        h.finger_to(0, dx, dy);
        assert!(h.state.overview_dragging());
        h.finger_cancel(0);
        assert_eq!(
            h.state.desktop_of(one),
            Some(0),
            "a cancelled drag moves nothing"
        );
        let v = h.state.overview.view.as_ref().expect("the overview stays");
        assert!(v.drag_icon.is_none());
    }

    #[test]
    fn a_seat_letting_go_of_its_buttons_cancels_the_drag() {
        let (mut h, _c, one) = four_desktops();
        let (x, y) = press_cell(&mut h, one);
        let (dx, dy) = middle(h.state.overview.view.as_ref().unwrap().rows[0].cells[3]);
        h.pointer_to(x, y + 30.0);
        h.pointer_to(dx, dy);
        h.state.release_all_buttons(InputTime::now());
        assert_eq!(h.state.desktop_of(one), Some(0));
        assert!(!h.state.overview_dragging());
        h.button(BTN_LEFT, false);
        assert_eq!(
            h.state.desktop_of(one),
            Some(0),
            "the late release drops nothing"
        );
    }

    #[test]
    fn a_window_mapping_mid_drag_keeps_it_and_the_dragged_window_closing_ends_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "two", 300, 200);
        let t = h.map_toplevel(&mut c, "one", 300, 200);
        let one = t.id;
        h.state.open_overview();
        let (x, y) = press_cell(&mut h, one);
        h.pointer_to(x, y + 30.0);
        assert!(h.state.overview_dragging());
        let three = h.map_toplevel(&mut c, "three", 300, 200).id;
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(v.windows.contains(&three));
        let held = v.model.dragging().map(|i| v.windows[i]);
        assert_eq!(held, Some(one), "still dragging the same window");
        c.destroy(t);
        h.roundtrip(&mut c);
        h.dispatch();
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(!v.windows.contains(&one), "it closed");
        assert!(v.model.drag.is_none());
        assert!(v.drag_icon.is_none(), "its icon goes");
    }

    #[test]
    fn switching_between_empty_desktops_redraws_the_row_for_the_reader() {
        let (mut h, _c, _) = four_desktops();
        h.state.switch_desktop_as(2, false);
        h.dispatch();
        assert!(!crate::access::sync_queued(&h.state));
        h.state.switch_desktop_as(3, false);
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(v.windows.is_empty());
        assert_eq!(v.rows_drawn.as_ref().map(|d| d.current), Some(3));
        assert!(crate::access::sync_queued(&h.state));
    }

    #[test]
    fn renaming_a_desktop_redraws_the_open_row() {
        let (mut h, _c, _) = four_desktops();
        h.state.rename_desktop(1, "Mail".into());
        let v = h.state.overview.view.as_ref().unwrap();
        let names = v.rows_drawn.as_ref().map(|d| d.names[1].clone());
        assert_eq!(names.as_deref(), Some("Mail"));
    }

    #[test]
    fn hovering_one_desktop_draws_the_row_once() {
        let (mut h, _c, _) = four_desktops();
        let (x, y) = middle(h.state.overview.view.as_ref().unwrap().rows[0].cells[1]);
        h.pointer_to(x, y);
        let drawn = |h: &crate::harness::Harness| {
            let v = h.state.overview.view.as_ref().unwrap();
            v.rows_drawn.as_ref().map(|d| d.hot)
        };
        assert_eq!(drawn(&h), Some(Some(1)));
        let v = h.state.overview.view.as_mut().unwrap();
        v.rows_drawn.as_mut().unwrap().hot = Some(9);
        h.pointer_to(x + 1.0, y);
        assert_eq!(drawn(&h), Some(Some(9)), "the same state draws nothing");
    }

    #[test]
    fn the_carry_bind_takes_the_selected_window_to_the_next_desktop() {
        let (mut h, _c, one) = four_desktops();
        let v = h.state.overview.view.as_ref().expect("the overview");
        let i = v.windows.iter().position(|&w| w == one).unwrap();
        h.state.overview_select(i);
        const META: u32 = 125;
        const CTRL: u32 = 29;
        const SHIFT: u32 = 42;
        const RIGHT: u32 = 106;
        for m in [META, CTRL, SHIFT] {
            h.key(m, true);
        }
        h.key(RIGHT, true);
        h.key(RIGHT, false);
        for m in [SHIFT, CTRL, META] {
            h.key(m, false);
        }
        assert_eq!(h.state.desktops.current, 1);
        assert_eq!(h.state.desktop_of(one), Some(1));
        let v = h
            .state
            .overview
            .view
            .as_ref()
            .expect("the overview stays open");
        assert_eq!(v.windows, [one], "alone on the second desktop");
        assert_eq!(v.model.selected, 0, "still selected");
    }

    #[test]
    fn the_overview_names_the_desktops_for_a_reader() {
        let (h, _c, _) = four_desktops();
        let tree = h.state.overview_access().expect("a tree");
        use reprisekit::access::accesskit::{Role, Toggled};
        let first = tree
            .find(Role::Button, &h.state.desktop_name(0))
            .expect("desktop 1");
        assert_eq!(tree.get(first).unwrap().toggled(), Some(Toggled::True));
    }

    /// The live pictures of desktop `n` on the open overview's first row, bottom window first.
    fn desk_pictures(h: &crate::harness::Harness, n: usize) -> Vec<Option<ThumbId>> {
        let v = h.state.overview.view.as_ref().expect("the overview");
        v.row_pictures[0].desks[n].thumbs.clone()
    }

    #[test]
    fn a_window_on_another_desktop_shows_live_in_the_row_and_sleeps_once_the_overview_closes() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        let two = h.map_toplevel(&mut c, "two", 300, 200);
        h.state.move_to_desktop(&[two.id], 2);
        h.roundtrip(&mut c);
        assert!(c.heard_suspended(two), "asleep on its hidden desktop");
        h.state.open_overview();
        h.roundtrip(&mut c);
        let pictures = desk_pictures(&h, 2);
        assert!(matches!(pictures[..], [Some(_)]), "{pictures:?}");
        assert!(!c.heard_suspended(two), "its picture wakes it");
        assert!(desk_pictures(&h, 1).is_empty());
        h.state.close_overview();
        h.roundtrip(&mut c);
        assert!(c.heard_suspended(two), "asleep again");
        assert!(!h.state.live_previews.shows(two.id));
    }

    #[test]
    fn a_desktop_shows_its_top_windows_live_and_outlines_the_rest() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(2);
        let mut c = h.connect();
        for i in 0..DESK_LIVE + 2 {
            h.map_toplevel(&mut c, &format!("w{i}"), 300, 200);
        }
        h.state.open_overview();
        let live: Vec<bool> = desk_pictures(&h, 0).iter().map(Option::is_some).collect();
        let mut want = vec![false; 2];
        want.resize(DESK_LIVE + 2, true);
        assert_eq!(live, want);
    }

    #[test]
    fn a_hover_and_a_desktop_switch_keep_the_same_row_pictures() {
        let (mut h, _c, _) = four_desktops();
        let before = desk_pictures(&h, 0);
        assert_eq!(before.iter().flatten().count(), 2);
        let (x, y) = middle(h.state.overview.view.as_ref().unwrap().rows[0].cells[1]);
        h.pointer_to(x, y);
        h.state.switch_desktop_as(2, false);
        assert_eq!(h.state.desktops.current, 2);
        assert_eq!(desk_pictures(&h, 0), before);
    }

    /// The windows desktop `n`'s cell on the first row shows live, bottom first.
    fn live_on(h: &crate::harness::Harness, n: usize) -> Vec<WindowId> {
        let v = h.state.overview.view.as_ref().expect("the overview");
        let maps = &v.rows_drawn.as_ref().expect("a drawn row").maps[0][n];
        maps.iter().filter(|m| m.live).map(|m| m.window).collect()
    }

    #[test]
    fn hidden_tabs_on_a_hidden_desktop_stay_asleep_and_take_no_picture() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        let tabs: Vec<crate::harness::Toplevel> = (0..3)
            .map(|i| h.map_toplevel(&mut c, &format!("tab{i}"), 300, 200))
            .collect();
        for t in &tabs[1..] {
            h.state.join_tabs(t.id, tabs[0].id, usize::MAX, false);
        }
        let other = h.map_toplevel(&mut c, "other", 300, 200);
        h.state.move_to_desktop(&[tabs[0].id, other.id], 2);
        let shown = h.state.tabs.groups.shown_of(tabs[0].id);
        h.state.open_overview();
        h.roundtrip(&mut c);
        assert_eq!(live_on(&h, 2), [shown, other.id]);
        for t in tabs.iter().filter(|t| t.id != shown) {
            assert!(!h.state.live_previews.shows(t.id));
            assert!(c.heard_suspended(*t), "a hidden tab sleeps");
        }
    }

    /// Three windows in one tab group and one other window, on a 1024x768 output.
    fn three_tabs_and_another() -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        Vec<crate::harness::Toplevel>,
        crate::harness::Toplevel,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let tabs: Vec<crate::harness::Toplevel> = (0..3)
            .map(|i| h.map_toplevel(&mut c, &format!("tab{i}"), 300, 200))
            .collect();
        for t in &tabs[1..] {
            h.state.join_tabs(t.id, tabs[0].id, usize::MAX, false);
        }
        let other = h.map_toplevel(&mut c, "other", 300, 200);
        h.roundtrip(&mut c);
        (h, c, tabs, other)
    }

    #[test]
    fn a_tab_group_takes_one_cell_its_shown_tab() {
        let (mut h, mut c, tabs, other) = three_tabs_and_another();
        let shown = h.state.tabs.groups.shown_of(tabs[0].id);
        h.state.open_overview();
        h.roundtrip(&mut c);
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert_eq!(v.windows, [other.id, shown], "most recently focused first");
        let cells: usize = v.layouts.iter().map(|l| l.cells.len()).sum();
        assert_eq!(cells, 2, "a cell per listed window");
        let tree = h.state.overview_access().expect("a tree");
        let options = (tree.nodes())
            .filter(|(_, n)| n.role() == reprisekit::access::accesskit::Role::ListBoxOption)
            .count();
        assert_eq!(options, 2, "a reader's option per cell");
        for t in tabs.iter().filter(|t| t.id != shown) {
            assert!(!h.state.live_previews.shows(t.id));
            assert!(c.heard_suspended(*t), "a hidden tab sleeps");
        }
    }

    #[test]
    fn picking_a_tab_groups_cell_focuses_its_shown_tab() {
        let (mut h, mut c, tabs, _) = three_tabs_and_another();
        let shown = h.state.tabs.groups.shown_of(tabs[0].id);
        h.state.open_overview();
        let v = h.state.overview.view.as_ref().expect("the overview");
        let i = v.windows.iter().position(|&w| w == shown).unwrap();
        h.state.overview_activate(i);
        h.roundtrip(&mut c);
        assert!(h.state.overview.view.is_none(), "the overview closed");
        assert_eq!(h.state.focused, Some(shown));
        assert_eq!(
            h.state.tabs.groups.shown_of(tabs[0].id),
            shown,
            "the same tab shows"
        );
    }

    #[test]
    fn a_tab_coming_to_show_under_the_overview_takes_its_groups_cell() {
        let (mut h, _c, tabs, other) = three_tabs_and_another();
        let shown = h.state.tabs.groups.shown_of(tabs[0].id);
        let next = tabs.iter().map(|t| t.id).find(|&t| t != shown).unwrap();
        h.state.open_overview();
        h.state.select_tab(next);
        h.dispatch();
        let v = h.state.overview.view.as_ref().expect("the overview");
        assert!(v.windows.contains(&next), "the tab shown now");
        assert!(!v.windows.contains(&shown), "the tab hidden now");
        assert!(v.windows.contains(&other.id));
        assert_eq!(v.windows.len(), 2);
    }

    #[test]
    fn a_window_minimized_under_the_overview_leaves_the_row_and_sleeps() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        let two = h.map_toplevel(&mut c, "two", 300, 200);
        h.state.move_to_desktop(&[two.id], 2);
        h.state.open_overview();
        h.roundtrip(&mut c);
        assert!(h.state.live_previews.shows(two.id));
        h.state.set_minimized(two.id, true);
        h.roundtrip(&mut c);
        assert!(desk_pictures(&h, 2).is_empty());
        assert!(!h.state.live_previews.shows(two.id));
        assert!(c.heard_suspended(two));
    }

    #[test]
    fn a_window_on_every_desktop_shows_live_only_in_the_current_desktops_cell() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        let all = h.map_toplevel(&mut c, "all", 300, 200);
        h.state.set_all_desktops(all.id, true);
        h.state.open_overview();
        assert_eq!(live_on(&h, 0), [all.id]);
        assert!(live_on(&h, 1).is_empty(), "an outline elsewhere");
    }

    #[test]
    fn an_outlined_window_above_a_live_one_stacks_above_its_picture() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        let mut c = h.connect();
        let low = h.map_toplevel(&mut c, "low", 300, 200);
        h.state.move_to_desktop(&[low.id], 1);
        let all = h.map_toplevel(&mut c, "all", 300, 200);
        h.state.set_all_desktops(all.id, true);
        h.roundtrip(&mut c);
        h.state.open_overview();
        h.roundtrip(&mut c);
        assert_eq!(live_on(&h, 1), [low.id]);
        let v = h.state.overview.view.as_ref().unwrap();
        let desk = &v.row_pictures[0].desks[1];
        let picture = (desk.thumbs[0].and_then(|id| h.state.thumb_buffer(id))).expect("live");
        assert_eq!(desk.outlines.len(), 1, "the window on every desktop");
        let want: [reprisescene::NodeId; 2] = [picture.into(), desk.outlines[0].into()];
        assert_eq!(h.state.scene.children(desk.tree), &want[..]);
    }

    /// Whether a desk of a drawn row showed its still made.
    fn drawn_made(w: &Option<(DeskStill, Stage)>) -> bool {
        matches!(w, Some((_, Stage::Made)))
    }

    #[test]
    fn a_desktop_with_its_own_wallpaper_shows_a_still_of_it_in_the_row() {
        let dir = std::env::temp_dir().join(format!("reprise-row-wall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(64, 48, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(2);
        h.state.config.wallpaper.desktops = vec![None, Some(a.clone())];
        h.state.open_overview();
        h.until("the still is made", |s| {
            let v = s.overview.view.as_ref().unwrap();
            v.walls.iter().any(|w| matches!(w.still, Still::Made(_)))
        });
        let v = h.state.overview.view.as_ref().unwrap();
        assert_eq!(
            v.walls.len(),
            1,
            "the first desktop shows the desktop colour"
        );
        let walls = &v.rows_drawn.as_ref().expect("a drawn row").walls[0];
        assert!(walls[0].is_none());
        assert!(drawn_made(&walls[1]), "drawn with the still");
        let Still::Made(still) = &v.walls[0].still else {
            panic!("the still is made");
        };
        let p = overview::wallpaper_box(v.rows[0].pictures[1], 1);
        assert_eq!(
            (still.width as i32, still.height as i32),
            (p.width, p.height)
        );
        let mid = still.get(p.width / 2, p.height / 2);
        assert_eq!(mid, 0xFF28_5078, "the picture, shrunk");
        h.state.close_overview();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_shown_pictures_still_is_kept_for_the_next_overview_once_its_pixels_go() {
        let dir = std::env::temp_dir().join(format!("reprise-row-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(64, 48, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(2);
        h.state.config.wallpaper.image = Some(a);
        h.state.apply_wallpaper_config();
        h.until("the wallpaper shows", |s| s.wallpaper_ready(&o));
        h.state.wallpaper_warm();
        h.until("the pixels go", |s| s.wallpaper_let_go());
        let made = |s: &State| {
            let v = s.overview.view.as_ref().unwrap();
            v.walls.iter().all(|w| matches!(w.still, Still::Made(_)))
        };
        h.state.open_overview();
        let v = h.state.overview.view.as_ref().unwrap();
        assert_eq!(v.sources.len(), 1, "its pixels went, so the file decodes");
        h.until("the still is made", made);
        h.state.close_overview();
        h.state.open_overview();
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(v.sources.is_empty(), "the kept still needs no decode");
        h.until("the kept still shows", made);
        h.state.close_overview();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn desktops_sharing_one_picture_decode_it_once() {
        let dir = std::env::temp_dir().join(format!("reprise-row-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(64, 48, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(4);
        h.state.config.wallpaper.desktops = vec![None, Some(a.clone()), Some(a.clone()), Some(a)];
        h.state.open_overview();
        assert_eq!(h.state.overview.view.as_ref().unwrap().sources.len(), 1);
        h.until("the still is made", |s| {
            let v = s.overview.view.as_ref().unwrap();
            v.walls.iter().all(|w| matches!(w.still, Still::Made(_)))
        });
        let v = h.state.overview.view.as_ref().unwrap();
        assert_eq!(v.sources.len(), 1, "one decode for the three desktops");
        assert_eq!(
            v.walls.len(),
            1,
            "alike on one output, they share one still"
        );
        let walls = &v.rows_drawn.as_ref().expect("a drawn row").walls[0];
        assert!(walls[1..].iter().all(drawn_made));
        let stop = v.sources[0].stop.clone();
        h.state.close_overview();
        assert!(stop.load(Ordering::Relaxed), "closing stops it");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An overview over three desktops on a 1024x768 output, the last two showing one `size`
    /// picture placed by `position`, its stills made.
    fn shared_wall(
        name: &str,
        size: (u32, u32),
        position: Position,
    ) -> (crate::harness::Harness, Output, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("reprise-row-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        image::RgbaImage::from_pixel(size.0, size.1, image::Rgba([40, 80, 120, 255]))
            .save(&a)
            .unwrap();
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(3);
        h.state.config.wallpaper.position = position;
        h.state.config.wallpaper.desktops = vec![None, Some(a.clone()), Some(a)];
        h.state.open_overview();
        h.until("the stills are made", |s| {
            let v = s.overview.view.as_ref().unwrap();
            !v.walls.is_empty() && v.walls.iter().all(|w| matches!(w.still, Still::Made(_)))
        });
        (h, o, dir)
    }

    #[test]
    fn a_still_wanting_more_than_the_decode_holds_is_composed_from_a_new_decode() {
        let (mut h, o, dir) = shared_wall("grow", (1600, 1200), Position::Fill);
        let v = h.state.overview.view.as_ref().unwrap();
        let (old_cut, old_stop) = (v.sources[0].cut, v.sources[0].stop.clone());
        o.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
        h.state.update_layout();
        h.state.draw_overview_rows();
        h.until("the stills at scale 2 are made", |s| {
            let v = s.overview.view.as_ref().unwrap();
            v.walls.iter().all(|w| matches!(w.still, Still::Made(_)))
        });
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(
            old_stop.load(Ordering::Relaxed),
            "the smaller decode is stopped"
        );
        assert_eq!(v.sources.len(), 1);
        let want = v.walls[0].key.cut();
        assert!(!Cut::covers(Some(old_cut), want), "scale 2 wants more");
        assert_eq!(v.sources[0].cut, want);
        let Held::Kept(picture) = &v.sources[0].picture else {
            panic!("a Fill decode is kept");
        };
        assert!(
            picture.width >= want.w && picture.height >= want.h,
            "composed from a picture covering {want:?}"
        );
        h.state.close_overview();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_center_or_tile_decode_lets_its_picture_go_once_its_stills_are_composed() {
        for (name, position) in [("center", Position::Center), ("tile", Position::Tile)] {
            let (mut h, _, dir) = shared_wall(name, (64, 48), position);
            let v = h.state.overview.view.as_ref().unwrap();
            assert_eq!(v.sources.len(), 1);
            assert!(
                matches!(v.sources[0].picture, Held::Released),
                "{name}: no picture held"
            );
            h.state.close_overview();
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn a_center_or_tile_desk_shows_its_old_still_until_the_new_one_is_composed() {
        for (name, position) in [
            ("old-center", Position::Center),
            ("old-tile", Position::Tile),
        ] {
            let (mut h, o, dir) = shared_wall(name, (64, 48), position);
            // Jobs from here on land on the loop, not at once.
            crate::fsjobs::setup(&mut h.state);
            o.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
            h.state.update_layout();
            let v = h.state.overview.view.as_ref().unwrap();
            assert_eq!(v.walls.len(), 1);
            let Still::Making {
                stand_in: Some(old),
                ..
            } = &v.walls[0].still
            else {
                panic!("{name}: the new still is made from a new decode");
            };
            let (sw, sh) = v.walls[0].key.size();
            assert_eq!(
                (old.width, old.height),
                (sw, sh),
                "{name}: resampled to the new box"
            );
            let mid = old.get(sw as i32 / 2, sh as i32 / 2);
            assert_eq!(mid, 0xFF28_5078, "{name}: the picture");
            let walls = &v.rows_drawn.as_ref().unwrap().walls[0];
            assert!(
                matches!(walls[1], Some((_, Stage::Making))),
                "{name}: drawn with the old still"
            );
            h.until("the new still is made", |s| {
                let v = s.overview.view.as_ref().unwrap();
                v.walls.iter().all(|w| matches!(w.still, Still::Made(_)))
            });
            let v = h.state.overview.view.as_ref().unwrap();
            assert!(drawn_made(&v.rows_drawn.as_ref().unwrap().walls[0][1]));
            h.state.close_overview();
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn a_new_decode_covers_the_stills_waiting_for_one_and_not_those_composing() {
        let (mut h, o, dir) = shared_wall("fold", (1600, 1200), Position::Fill);
        let still =
            |h: &crate::harness::Harness, w: i32| h.state.desk_still(&o, 1, w, w * 3 / 4).unwrap();
        let (composing, waiting, fresh) = (still(&h, 1000), still(&h, 500), still(&h, 400));
        let v = h.state.overview.view.as_mut().unwrap();
        assert!(!Cut::covers(Some(v.sources[0].cut), fresh.cut()));
        for (key, decode) in [(composing.clone(), false), (waiting.clone(), true)] {
            let still = Still::Making {
                decode,
                stand_in: None,
            };
            v.walls.push(Wall { key, still });
        }
        let wanted = [vec![Some(composing), Some(waiting.clone()), Some(fresh)]];
        h.state.keep_overview_walls(&wanted);
        let v = h.state.overview.view.as_ref().unwrap();
        assert_eq!(v.sources.len(), 1);
        assert_eq!(
            v.sources[0].cut,
            waiting.cut(),
            "the waiting still's cut, the larger"
        );
        h.state.close_overview();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_still_composed_from_the_kept_decode_leaves_a_new_decodes_cut_alone() {
        let (mut h, o, dir) = shared_wall("kept", (1600, 1200), Position::Fill);
        crate::fsjobs::setup(&mut h.state);
        let v = h.state.overview.view.as_ref().unwrap();
        let (w, ht) = v.walls[0].key.size();
        let (w, ht) = (w as i32, ht as i32);
        let wide = h.state.desk_still(&o, 1, w * 2, ht / 2).unwrap();
        let near = h.state.desk_still(&o, 1, w - 1, ht).unwrap();
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(Cut::covers(Some(v.sources[0].cut), near.cut()));
        assert!(!Cut::covers(Some(v.sources[0].cut), wide.cut()));
        let wanted = [vec![Some(wide.clone()), Some(near.clone())]];
        h.state.keep_overview_walls(&wanted);
        let v = h.state.overview.view.as_ref().unwrap();
        assert_eq!(v.sources[0].cut, wide.cut(), "the wide still's cut alone");
        let near = v.walls.iter().find(|w| w.key == near).unwrap();
        assert!(
            matches!(near.still, Still::Making { decode: false, .. }),
            "composed from the decode kept"
        );
        h.state.close_overview();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_center_or_tile_desk_drops_its_old_still_when_the_colour_changes() {
        for (name, position) in [
            ("colour-center", Position::Center),
            ("colour-tile", Position::Tile),
        ] {
            let (mut h, _, dir) = shared_wall(name, (64, 48), position);
            crate::fsjobs::setup(&mut h.state);
            h.state.config.theme.colors.background = crate::theme::Color::rgb(32, 64, 96);
            h.state.draw_overview_rows();
            let v = h.state.overview.view.as_ref().unwrap();
            assert_eq!(v.walls.len(), 1);
            assert!(
                matches!(v.walls[0].still, Still::Making { stand_in: None, .. }),
                "{name}: no still over the old colour"
            );
            h.state.close_overview();
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn a_desk_whose_picture_does_not_decode_shows_the_desktop_colour() {
        let dir = std::env::temp_dir().join(format!("reprise-row-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("a.png");
        std::fs::write(&bad, b"not a picture").unwrap();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(2);
        h.state.config.wallpaper.desktops = vec![None, Some(bad)];
        h.state.open_overview();
        h.until("the decode fails", |s| {
            let v = s.overview.view.as_ref().unwrap();
            v.walls.iter().all(|w| matches!(w.still, Still::Failed))
        });
        let v = h.state.overview.view.as_ref().unwrap();
        assert!(matches!(v.sources[0].picture, Held::Failed));
        let walls = &v.rows_drawn.as_ref().expect("a drawn row").walls[0];
        assert!(
            matches!(walls[1], Some((_, Stage::Failed))),
            "drawn in the desktop colour"
        );
        h.state.close_overview();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn closing_the_top_window_brings_the_next_picture_in_under_the_others() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(2);
        let mut c = h.connect();
        let windows: Vec<crate::harness::Toplevel> = (0..=DESK_LIVE)
            .map(|i| h.map_toplevel(&mut c, &format!("w{i}"), 300, 200))
            .collect();
        h.state.open_overview();
        assert!(
            desk_pictures(&h, 0)[0].is_none(),
            "the bottom one is an outline"
        );
        c.destroy(*windows.last().unwrap());
        h.roundtrip(&mut c);
        h.dispatch();
        let pictures: Vec<ThumbId> = desk_pictures(&h, 0).into_iter().flatten().collect();
        assert_eq!(pictures.len(), DESK_LIVE, "the bottom one comes in");
        let buffers: Vec<reprisescene::NodeId> = (pictures.iter())
            .map(|&id| h.state.thumb_buffer(id).expect("a well picture").into())
            .collect();
        let v = h.state.overview.view.as_ref().unwrap();
        let desk = v.row_pictures[0].desks[0].tree;
        assert_eq!(
            h.state.scene.children(desk),
            &buffers[..],
            "stacked bottom to top"
        );
    }

    #[test]
    fn each_desktops_pictures_are_clipped_to_its_picture_box() {
        let (h, _c, _) = four_desktops();
        let v = h.state.overview.view.as_ref().unwrap();
        for (desk, p) in v.row_pictures[0].desks.iter().zip(&v.rows[0].pictures) {
            let at = h.state.scene.position(desk.tree).map(|p| (p.x, p.y));
            assert_eq!(at, Some((p.x, p.y)));
            let clip = Rectangle::new((0, 0).into(), (p.width, p.height).into());
            assert_eq!(h.state.scene.clip(desk.tree), Some(clip));
        }
    }
}
