use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use reprisekit::look::widgets::item::{self, Mark};
use reprisekit::tr;
use reprisescene::BufferId;

use crate::{
    compositor::State,
    desktop::{self, DesktopEntry, ICON_PX},
    desktopview::{DeskCell, DesktopView, desks},
    notifyview::OwnAction,
    output::upload_scaled,
    outputset::MonitorId,
    raster::{Rect, Target},
    textedit::{Caret, TextEdit},
};

/// The cell of `grid` over `area` an answer landing `name` at `wanted` takes: `wanted` unless
/// another icon is laid out there (`cells` runs parallel to `entries`; those off `area` stand on
/// another output), a widget covers it (`blocked`) or an earlier answer landed there since the
/// last read, else the free cell nearest it. A late answer never evicts an icon.
#[expect(clippy::too_many_arguments)]
pub(super) fn landing_cell(
    grid: desktop::Cell,
    area: Rect,
    entries: &[DesktopEntry],
    cells: &[Rect],
    landed: &[(i32, i32)],
    blocked: &std::collections::HashSet<(i32, i32)>,
    name: &str,
    wanted: (i32, i32),
) -> (i32, i32) {
    let taken: std::collections::HashSet<(i32, i32)> = entries
        .iter()
        .zip(cells)
        .filter(|(e, r)| e.name != name && area.contains(r.x, r.y))
        .map(|(_, r)| desktop::cell_at(grid, area, r.x, r.y))
        .chain(landed.iter().copied())
        .chain(blocked.iter().copied())
        .collect();
    desktop::free_cell_near(grid, area, &taken, wanted)
}

/// Everything a cell's pixels depend on besides the theme (`drawn_theme`). Equal
/// keys mean equal pixels. Built borrowed and stored owned, so an unchanged cell
/// costs no allocation.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CellKey<'a> {
    pub(super) label: Cow<'a, str>,
    pub(super) icon: Cow<'a, str>,
    /// The serial of the folder picture worn in place of `icon`.
    pub(super) picture: Option<u64>,
    pub(super) shortcut: bool,
    pub(super) broken: bool,
    pub(super) cell: Rect,
    pub(super) target: Target,
    pub(super) mark: Mark,
    pub(super) cut: bool,
    pub(super) editing: Option<(Cow<'a, str>, std::ops::Range<usize>, usize, Caret)>,
    pub(super) preedit: Option<reprisekit::textedit::Preedit>,
    /// The room a rename box stays in ([`desks::rename_room`]); None when not renaming.
    pub(super) room: Option<Rect>,
}

impl CellKey<'_> {
    pub(super) fn into_owned(self) -> CellKey<'static> {
        CellKey {
            label: Cow::Owned(self.label.into_owned()),
            icon: Cow::Owned(self.icon.into_owned()),
            editing: self
                .editing
                .map(|(t, sel, caret, on)| (Cow::Owned(t.into_owned()), sel, caret, on)),
            ..self
        }
    }
}

struct Redraw {
    index: usize,
    node: BufferId,
    cell: Rect,
    target: Target,
    label: String,
    icon: String,
    picture: Option<std::sync::Arc<reprisekit::raster::Canvas>>,
    shortcut: bool,
    broken: bool,
    cut: bool,
    mark: desktop::CellMark,
    editing: Option<(TextEdit, Caret)>,
    room: Option<Rect>,
}

/// A rename box laid out in device px at scale `s` over the layout (layout px times `s`), with
/// `font` px text and an input method's composition at bytes `run` of its laid text.
pub(crate) struct RenameBox {
    lay: desktop::EditLayout,
    s: i32,
    font: u32,
    run: Option<std::ops::Range<usize>>,
}

impl RenameBox {
    /// The box in layout px, rounded out to whole px.
    pub(crate) fn rect(&self) -> Rect {
        let (r, s) = (self.lay.rect, self.s);
        let (x, y) = (r.x.div_euclid(s), r.y.div_euclid(s));
        let right = (r.right() + s - 1).div_euclid(s);
        let bottom = (r.bottom() + s - 1).div_euclid(s);
        Rect::new(x, y, right - x, bottom - y)
    }

    fn device(&self, lx: f64, ly: f64) -> (i32, i32) {
        let s = f64::from(self.s);
        ((lx * s).floor() as i32, (ly * s).floor() as i32)
    }

    /// Whether layout (`lx`, `ly`) is inside the box.
    pub(crate) fn contains(&self, lx: f64, ly: f64) -> bool {
        let (x, y) = self.device(lx, ly);
        self.lay.rect.contains(x, y)
    }

    /// The committed text's index nearest layout (`lx`, `ly`); a point on the composition gives
    /// the index it sits at.
    pub(crate) fn index_at(
        &self,
        text: &reprisekit::text::TextRenderer,
        lx: f64,
        ly: f64,
    ) -> usize {
        let (x, y) = self.device(lx, ly);
        let i = self.lay.index_at(text.for_output(self.s), self.font, x, y);
        match &self.run {
            Some(run) if i >= run.end => i - run.len(),
            Some(run) => i.min(run.start),
            None => i,
        }
    }
}

impl DesktopView {
    /// Arranging moves the icons whose output is not in the layout onto the primary for good: they
    /// forget that output. An empty `present` keeps every output.
    fn keep_present_screens(&mut self, present: &[(Output, MonitorId)]) {
        if !present.is_empty() {
            let monitors = || present.iter().map(|(o, m)| (o, m.0.as_str()));
            (self.screens)
                .retain(|_, s| crate::outputset::find_monitor(&s.0, monitors()).is_some());
        }
    }
}

impl State {
    /// Whether the rename box holds the keyboard: it is the field the caret follows, no window
    /// or layer surface has the keyboard, and typing would reach it.
    pub(crate) fn rename_has_keyboard(&self) -> bool {
        self.editor() == Some(crate::caret::Editor::Rename)
            && self.desktop_has_keyboard()
            && self.field_letter_route() == crate::keyroute::KeyRoute::Rename
    }

    /// The rename's edit box as it is drawn ([`desktop::draw_cell_in`]): laid out at its desk's
    /// scale and kept inside that desk. None when nothing is being renamed.
    pub(crate) fn rename_box(&self) -> Option<RenameBox> {
        let view = self.desktop.as_ref()?;
        let (index, edit) = view.rename.as_ref()?;
        let cell = *view.cells.get(*index)?;
        let desks = self.desks();
        let on = (desks.iter()).find(|d| d.area.contains(cell.x, cell.y));
        let s = on.or(desks.last()).map_or(1, |d| d.scale);
        let (theme, text) = (&self.config.theme, self.text.for_output(s));
        let font = theme.fonts.size_px * s as u32;
        let grid = self.desktop_grid();
        let dropping;
        let (edit, caret) = match view.rename_drop {
            Some(at) => {
                let mut e = edit.clone();
                e.place(at, false);
                dropping = e;
                (&dropping, Caret::Shown)
            }
            None => (edit, Caret::new(self.rename_has_keyboard(), true)),
        };
        let preedit = self.ime_field_preedit(crate::caret::Editor::Rename);
        let (shown, run, _) = desktop::rename_shown(edit, preedit.as_ref(), caret);
        let mut lay = desktop::edit_layout_at(s, 1, font, theme.text, text, &shown, grid);
        let r = lay.rect;
        let room = desks::rename_room(&desks, cell).map(|room| room.scaled(s));
        let kept = room.map_or(r, |room| r.kept_in(room));
        lay.moved(cell.x * s + kept.x - r.x, cell.y * s + kept.y - r.y);
        Some(RenameBox { lay, s, font, run })
    }

    /// Lay out the desktop widgets, then the icons on each output round the cells they cover
    /// (`desks` has the rules), and ask a frame from the outputs whose pixels changed.
    pub fn relayout_desktop(&mut self) {
        self.redraw_changed(Self::lay_out_desktop);
    }

    fn lay_out_desktop(&mut self) {
        self.lay_out_widgets();
        let desks = self.desks();
        let blocked: Vec<_> = (desks.iter())
            .map(|d| self.icon_blocked_on(&d.output))
            .collect();
        let keyboard = self.rename_has_keyboard();
        let caret = Caret::new(keyboard, self.caret.on);
        let preedit = self.ime_field_preedit(crate::caret::Editor::Rename);
        let grid = self.desktop_grid();
        let under = self.laid_under(&desks);
        let mut spot = None;
        let pxs = self.desk_icon_sizes();
        // A Cut file shows its icon at half strength until it is pasted.
        let cut: Vec<PathBuf> = self
            .own_file_clip()
            .filter(|c| c.cut)
            .map(|c| c.paths)
            .unwrap_or_default();
        let Some(mut view) = self.desktop.take() else {
            return;
        };
        view.rename_keyed = keyboard;
        if let Some(under) = under {
            view.settle_primary(under);
        }
        // The icons' laid cells settle the conversion, so it waits for the first read.
        if let Some(primary) = desks.first()
            && view.unconverted
            && !view.icons_read.0.is_empty()
        {
            let keys: Vec<String> = (view.entries.iter()).map(|e| e.cell_key().into()).collect();
            let names: Vec<&str> = keys.iter().map(String::as_str).collect();
            view.convert_old_cells(grid, primary.area, &names, &blocked[0]);
        }
        let order = desktop::arrange_order(&view.entries, view.sort);
        let on: Vec<Option<(usize, bool)>> = (view.entries.iter())
            .map(|e| desks::desk_of(&desks, view.screens.get(e.cell_key().as_ref())))
            .collect();
        let settling = match view.auto_arrange || desks.is_empty() {
            true => None,
            false => {
                let areas: Vec<Rect> = desks.iter().map(|d| d.area).collect();
                view.area_settling(&areas, Instant::now())
            }
        };
        view.cells = match desks.is_empty() {
            true => Vec::new(),
            false => vec![Rect::default(); view.entries.len()],
        };
        let mut pinned = false;
        // The desk each icon is laid on: its own, the primary for one away from its own, or the
        // next one for one past the end of a desk's grid.
        let mut laid_on: Vec<usize> = on.iter().map(|o| o.map_or(0, |(k, _)| k)).collect();
        let at_home = |i: usize| on[i].is_some_and(|(_, home)| home);
        let mut carried: Vec<usize> = Vec::new();
        let mut strayed: Vec<(String, DeskCell)> = Vec::new();
        for (k, desk) in desks.iter().enumerate() {
            let mut here: Vec<usize> = (order.iter().copied())
                .filter(|&i| on[i].is_some_and(|(d, _)| d == k))
                .collect();
            let guests = std::mem::take(&mut carried);
            let laid = if view.auto_arrange {
                here.extend(&guests);
                desktop::layout_around(grid, desk.area, here.len(), &blocked[k])
            } else {
                // The desk's own icons take their saved cells before those away from their own.
                here.sort_by_key(|&i| !at_home(i));
                here.extend(&guests);
                let keys: Vec<_> = here.iter().map(|&i| view.entries[i].cell_key()).collect();
                let names: Vec<&str> = keys.iter().map(|k| k.as_ref()).collect();
                let saved: BTreeMap<String, (i32, i32)> = (here.iter().zip(&names))
                    .filter(|&(&i, _)| !guests.contains(&i))
                    .filter_map(|(_, n)| Some((n.to_string(), *view.positions.get(*n)?)))
                    .collect();
                let cells = desktop::layout_free(grid, desk.area, &names, &saved, &blocked[k]);
                if settling.is_none() {
                    let (homed, homed_cells): (Vec<&str>, Vec<Rect>) = (here.iter())
                        .zip(names.iter().zip(&cells))
                        .filter(|&(&i, _)| at_home(i) && !guests.contains(&i))
                        .map(|(_, (n, r))| (*n, *r))
                        .unzip();
                    let mut now = saved.clone();
                    if desktop::pin_flowed(grid, desk.area, &homed, &homed_cells, &mut now) {
                        for (name, cell) in now.into_iter().filter(|(n, _)| !saved.contains_key(n))
                        {
                            view.screens.insert(name.clone(), desk.screen.clone());
                            view.positions.insert(name, cell);
                        }
                        pinned = true;
                    }
                }
                cells
            };
            for (&i, r) in here.iter().zip(laid) {
                let inside = desktop::in_grid(grid, desk.area, r);
                if k + 1 < desks.len() && !inside {
                    carried.push(i);
                } else {
                    let flowed = inside && guests.contains(&i) && at_home(i);
                    if flowed && !view.auto_arrange && !view.unconverted {
                        let screen = Some(desk.screen.clone());
                        let cell = desktop::cell_at(grid, desk.area, r.x, r.y);
                        let name = view.entries[i].cell_key().into();
                        strayed.push((name, DeskCell { screen, cell }));
                    }
                    view.cells[i] = r;
                    laid_on[i] = k;
                }
            }
        }
        if pinned {
            view.save();
        }
        // Counted once the icons are read and the area has settled, and only with an output there.
        let countable = settling.is_none() && !desks.is_empty() && !view.icons_read.0.is_empty();
        let past = countable.then(|| {
            (view.cells.iter().zip(&laid_on))
                .filter(|&(r, &k)| !desktop::in_grid(grid, desks[k].area, *r))
                .count()
        });
        let full = past.is_some_and(|n| n > 0);
        let full_changed = past.is_some() && full != view.told_full;
        if full_changed {
            view.told_full = full;
        }
        let dir = view.dir.clone();
        if let Some(under) = view.laid_under.as_mut() {
            under.strayed = strayed;
        }
        let count = view.cells.len();
        let mut changed = view.nodes.len() != count;
        while view.nodes.len() > count {
            if let Some(n) = view.nodes.pop() {
                self.scene.destroy(n);
            }
        }
        while view.nodes.len() < count {
            view.nodes.push(self.scene.buffer_create(view.tree));
        }
        let base = &self.config.theme;
        if view.drawn_theme.as_ref().is_none_or(|(b, _)| b != base) {
            view.drawn_theme = Some((base.clone(), BTreeMap::new()));
            view.drawn.clear();
        }
        if let Some((_, themes)) = view.drawn_theme.as_mut() {
            for d in &desks {
                (themes.entry(d.scale)).or_insert_with(|| base.scaled(d.scale));
            }
        }
        view.drawn.resize(count, None);
        // Only a look with its own desktop box marks the icon under the pointer and greys the
        // selection while a window has the keyboard.
        let boxed = item::boxes_desktop(&base.paint());
        let keyed = boxed.then(|| self.desktop_has_keyboard());
        view.keyed = keyed;
        let mut redraw = Vec::new();
        // A folder whose picture has not landed at this size wears its icon meanwhile.
        let mut unworn = false;
        let dropping = view
            .rename
            .as_ref()
            .zip(view.rename_drop)
            .map(|((_, e), at)| {
                let mut e = e.clone();
                e.place(at, false);
                e
            });
        for (i, (e, cell)) in view.entries.iter().zip(&view.cells).enumerate() {
            let target = desks.get(laid_on[i]).map_or(Target::plain(1), |d| d.target);
            let px = ICON_PX * target.scale();
            let is_cut = cut.contains(&e.path);
            let editing = view
                .rename
                .as_ref()
                .filter(|(ri, _)| *ri == i)
                .map(|(_, edit)| match &dropping {
                    Some(d) => (d, Caret::Shown),
                    None => (edit, caret),
                });
            let mark = Mark {
                selected: view.selection.is(i) || view.drop_hilite == Some(i),
                hot: keyed.is_some() && view.hot == Some(i),
                ring: view.focus_ring && view.selection.focus == Some(i),
                dim: keyed == Some(false),
                lead: false,
            };
            let picture = (e.picture.as_ref()).and_then(|p| view.pictures.shown(&p.path, px));
            unworn |= e.picture.is_some() && picture.is_none();
            let room = editing.and_then(|_| desks::rename_room(&desks, *cell));
            let key = CellKey {
                label: Cow::Borrowed(&e.label),
                icon: Cow::Borrowed(&e.icon),
                picture: picture.as_ref().map(|(serial, _)| *serial),
                shortcut: e.shortcut,
                broken: e.broken,
                cell: *cell,
                target,
                mark,
                cut: is_cut,
                editing: editing
                    .map(|(ed, on)| (Cow::Borrowed(ed.text()), ed.selection(), ed.caret(), on)),
                preedit: editing.and(preedit.clone()),
                room,
            };
            if view.drawn[i].as_ref() == Some(&key) {
                continue;
            }
            view.drawn[i] = Some(key.into_owned());
            redraw.push(Redraw {
                index: i,
                node: view.nodes[i],
                cell: *cell,
                target,
                label: e.label.clone(),
                icon: e.icon.clone(),
                picture: picture.map(|(_, c)| c),
                shortcut: e.shortcut,
                broken: e.broken,
                cut: is_cut,
                mark: desktop::CellMark {
                    mark,
                    origin: (cell.x, cell.y),
                },
                editing: editing.map(|(ed, on)| (ed.clone(), on)),
                room,
            });
        }
        let (mut undecoded, mut waiting) = (false, false);
        if let Some((_, themes)) = view.drawn_theme.as_ref() {
            for r in &redraw {
                let scale = r.target.scale();
                let px = ICON_PX * scale;
                let Some(theme) = themes.get(&scale) else {
                    continue;
                };
                // Icon files are decoded by the desktop's read, never here: one not decoded at
                // this size (the scale changed, or the cache dropped it) shows no picture until
                // a read decodes it. A theme icon still decoding draws its cell again on landing.
                let mut icon = if let Some(p) = &r.picture {
                    Some(p.clone())
                } else if r.icon.starts_with('/') {
                    let put = self.icons.file_put(&r.icon, px);
                    if put.is_none() {
                        view.drawn[r.index] = None;
                        undecoded = true;
                    }
                    put.flatten()
                } else {
                    let got = self.icons.get_unread(&r.icon, px);
                    if got.is_none() {
                        view.drawn[r.index] = None;
                        waiting = true;
                    }
                    got.flatten()
                };
                if r.broken
                    && let Some(ic) = icon.as_mut()
                {
                    reprisekit::art::brokenmark::put_on_at(std::sync::Arc::make_mut(ic), scale);
                }
                if r.cut
                    && let Some(ic) = icon.as_mut()
                {
                    std::sync::Arc::make_mut(ic).fade(1, 2);
                }
                let text = self.text.for_target(r.target);
                let (label, icon) = (&r.label, icon.as_deref());
                let editing = r.editing.as_ref().map(|(ed, caret)| (ed, *caret));
                let (mut canvas, (dx, dy)) = match editing {
                    Some(rename) => desktop::draw_cell_in(
                        theme,
                        text,
                        label,
                        icon,
                        r.shortcut,
                        r.mark,
                        rename,
                        preedit.as_ref(),
                        r.room.map(|room| room.scaled(scale)),
                    ),
                    None => {
                        let c = desktop::draw_cell(
                            theme, text, label, icon, r.shortcut, r.mark, None, None,
                        );
                        (c, (0, 0))
                    }
                };
                let origin = (r.cell.x + dx, r.cell.y + dy);
                self.scene.set_position(r.node, origin.0, origin.1);
                // The rename box goes on top of its neighbours.
                if editing.is_some() {
                    self.scene.raise_to_top(r.node);
                    spot = Some((canvas.take_spot(), origin, scale));
                }
                upload_scaled(&mut self.scene, r.node, &canvas, scale);
            }
        }
        changed |= !redraw.is_empty();
        let reread = undecoded && view.icons_read != (pxs, self.icons.file_drops());
        self.desktop = Some(view);
        if reread {
            self.rescan_desktop();
        }
        if unworn {
            self.ask_desktop_pictures();
        }
        if waiting {
            self.wait_for_icons(crate::icon::IconWaiter::Desktop);
        }
        if let Some(left) = settling {
            self.relayout_desktop_after(left);
        }
        if let Some((spot, origin, scale)) = spot {
            self.ime_field_drawn(crate::caret::Editor::Rename, spot, origin, scale);
        }
        if changed {
            crate::access::frame_changed(self);
        }
        self.water_obstacles();
        if full_changed {
            let past = past.unwrap_or_default();
            self.handle
                .insert_idle(move |state| state.desktop_full(past, dir));
        }
    }

    /// Says that `past` icons do not fit on the desktop and offers its folder `dir`; for 0 the
    /// notice goes.
    fn desktop_full(&mut self, past: usize, dir: PathBuf) {
        let kind = crate::notifyview::Own::Desktop;
        if past == 0 {
            return crate::notifyview::withdraw(self, kind);
        }
        let body = tr!("desk-full-body", count = past);
        let open = OwnAction::Open(dir);
        let default = crate::tray::notify::DEFAULT_ACTION.to_string();
        let actions = vec![
            (default, String::new(), open.clone()),
            ("open".to_string(), tr!("desk-full-open"), open),
        ];
        crate::notifyview::notice_with_actions(self, kind, &tr!("desk-full"), &body, actions);
    }

    /// Lays the icons out again in `left`, once the area they stand in has settled
    /// ([`DesktopView::area_settling`]). One timer at a time; the layout it runs arms the next.
    fn relayout_desktop_after(&mut self, left: Duration) {
        let Some(view) = self.desktop.as_ref() else {
            return;
        };
        if view.area_timer.is_some() {
            return;
        }
        let token = self
            .handle
            .insert_source(Timer::from_duration(left), |_, _, state| {
                if let Some(view) = state.desktop.as_mut() {
                    view.area_timer = None;
                }
                state.relayout_desktop();
                TimeoutAction::Drop
            });
        match token {
            Ok(t) => {
                if let Some(view) = self.desktop.as_mut() {
                    view.area_timer = Some(t);
                }
            }
            Err(e) => log::warn!("desktop: no timer to pin new icons: {}", e.error),
        }
    }

    /// Forget what the cells were drawn from, so the next relayout redraws them all
    /// (a new icon cache or text renderer, which `CellKey` cannot see).
    pub fn invalidate_desktop(&mut self) {
        if let Some(view) = self.desktop.as_mut() {
            view.drawn.clear();
        }
    }

    /// The primary output's usable area, where a paste or a New with no point of its own lands.
    pub(crate) fn desktop_area(&self) -> Rect {
        let out = self.first_output();
        self.usable_area(out.as_ref())
    }

    /// The desktop's grid cell, grown with the text size like its labels.
    pub(crate) fn desktop_grid(&self) -> desktop::Cell {
        desktop::Cell::grown(self.config.theme.text)
    }

    /// The drop target of the desktop cell under (`x`, `y`) ([`State::desk_cell_at`]); None with no
    /// desk.
    pub(crate) fn desktop_drop_at(&self, x: i32, y: i32) -> Option<crate::dragview::DropTarget> {
        self.desk_cell_at(x, y)
            .map(crate::dragview::DropTarget::Desktop)
    }

    pub(crate) fn desktop_auto_arrange(&self) -> bool {
        self.desktop.as_ref().is_some_and(|d| d.auto_arrange)
    }

    pub(crate) fn place_icon(&mut self, name: &str, at: DeskCell) {
        self.pin_icon(name, at);
        self.relayout_desktop();
    }

    /// Remember the cell `at` for the icon called `name` and save it, without redrawing. Under
    /// Auto Arrange only its output is kept.
    pub(crate) fn pin_icon(&mut self, name: &str, at: DeskCell) {
        let grid = self.desktop_grid();
        let desks = self.desks();
        let primary = desks.first().map(|d| d.screen.clone());
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        let screen = at.screen.or_else(|| primary.clone());
        match &screen {
            Some(s) => view.screens.insert(name.to_string(), s.clone()),
            None => view.screens.remove(name),
        };
        if view.auto_arrange {
            view.save();
            return;
        }
        // Before the first read converts the older build's cells (a file job answering first),
        // the cell joins them as one: the conversion maps it back, and each of them compares as
        // the cell it converts into.
        let unconverted = view.unconverted;
        let held = |c: (i32, i32)| match unconverted {
            true => desktop::from_saved(grid, c),
            false => c,
        };
        // One icon per cell: whoever held it before falls back into the flow.
        let screens = &view.screens;
        let on = |n: &str| screens.get(n).or(primary.as_ref());
        let here = |n: &str| match (on(n), screen.as_ref()) {
            (Some(a), Some(b)) => desks::same_screen(&desks, a, b),
            (a, b) => a == b,
        };
        (view.positions).retain(|n, c| !here(n) || held(*c) != at.cell);
        let saved = match unconverted {
            true => desktop::to_saved(grid, at.cell),
            false => at.cell,
        };
        view.positions.insert(name.to_string(), saved);
        view.save();
    }

    /// Arrange Icons By `by`: the icons flow down the columns of their outputs in its order, and
    /// the next layout saves their cells as a drag's are.
    pub(crate) fn arrange_by(&mut self, by: desktop::ArrangeBy) {
        let present = self.desk_screens();
        if let Some(view) = self.desktop.as_mut() {
            view.sort = by;
            view.positions.clear();
            view.parked.clear();
            view.keep_present_screens(&present);
            view.save();
        }
        self.relayout_desktop();
    }

    /// Toggle Auto Arrange. Turning it on also drops the positions; the icons keep their outputs.
    pub(super) fn toggle_auto_arrange(&mut self) {
        let present = self.desk_screens();
        if let Some(view) = self.desktop.as_mut() {
            view.auto_arrange = !view.auto_arrange;
            if view.auto_arrange {
                view.positions.clear();
                view.parked.clear();
                view.keep_present_screens(&present);
            }
            view.save();
        }
        self.relayout_desktop();
    }

    /// The outputs an Arrange keeps icons on ([`DesktopView::keep_present_screens`]); none on the
    /// remote side, whose desks leave the console's monitors out.
    fn desk_screens(&self) -> Vec<(Output, MonitorId)> {
        if crate::console::remote_side(self) {
            return Vec::new();
        }
        self.desks()
            .into_iter()
            .map(|d| (d.output, d.screen))
            .collect()
    }

    /// Pin `name`, which an answer from the file jobs just put on the desktop, to `wanted`, the
    /// cell picked when the job was asked, or to the free cell nearest it on that output when an
    /// icon took it while the answer was pending. An output gone meanwhile keeps the cell asked
    /// for, to take once it is back.
    pub(crate) fn land_icon(&mut self, name: &str, wanted: DeskCell) {
        let grid = self.desktop_grid();
        let desks = self.desks();
        let desk = desks::desk_of(&desks, wanted.screen.as_ref())
            .filter(|&(_, home)| home)
            .map(|(k, _)| &desks[k]);
        let Some(desk) = desk.filter(|_| !self.desktop_auto_arrange()) else {
            return self.pin_icon(name, wanted);
        };
        let blocked = self.icon_blocked_on(&desk.output);
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        let screen = Some(desk.screen.clone());
        let landed: Vec<(i32, i32)> = (view.landed.iter())
            .filter(|c| c.screen == screen)
            .map(|c| c.cell)
            .collect();
        let cell = landing_cell(
            grid,
            desk.area,
            &view.entries,
            &view.cells,
            &landed,
            &blocked,
            name,
            wanted.cell,
        );
        let at = DeskCell { screen, cell };
        view.landed.push(at.clone());
        self.pin_icon(name, at);
    }
}
