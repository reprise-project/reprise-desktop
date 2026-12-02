use std::borrow::Cow;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use reprisekit::look::widgets::item::{self, Mark};
use reprisescene::BufferId;

use crate::{
    compositor::State,
    desktop::{self, DesktopEntry, ICON_PX},
    output::upload_scaled,
    raster::Rect,
    textedit::{Caret, TextEdit},
};

/// The cell of `grid` an answer landing `name` at `wanted` takes: `wanted` unless another icon is
/// laid out there (`cells` runs parallel to `entries`), a widget covers it (`blocked`) or an
/// earlier answer landed there since the last read, else the free cell nearest it. A late answer never evicts an icon.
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
        .filter(|(e, _)| e.name != name)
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
    pub(super) cell: Rect,
    pub(super) mark: Mark,
    pub(super) cut: bool,
    pub(super) editing: Option<(Cow<'a, str>, std::ops::Range<usize>, usize, Caret)>,
    pub(super) preedit: Option<reprisekit::textedit::Preedit>,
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
    label: String,
    icon: String,
    picture: Option<std::sync::Arc<reprisekit::raster::Canvas>>,
    shortcut: bool,
    cut: bool,
    mark: desktop::CellMark,
    editing: Option<(TextEdit, Caret)>,
}

impl State {
    /// Whether the rename box holds the keyboard: it is the field the caret follows, no window
    /// or layer surface has the keyboard, and typing would reach it.
    pub(crate) fn rename_has_keyboard(&self) -> bool {
        self.editor() == Some(crate::caret::Editor::Rename)
            && self.desktop_has_keyboard()
            && self.field_letter_route() == crate::keyroute::KeyRoute::Rename
    }

    /// Lay out the desktop widgets, then the icons round the cells they cover, and redraw what
    /// changed.
    pub fn relayout_desktop(&mut self) {
        self.lay_out_widgets();
        let blocked = self.icon_blocked();
        let out = self.first_output();
        let (area, scale) = match &out {
            Some(o) => (self.usable_area(Some(o)), self.draw_scale_at(Some(o))),
            None => (Rect::default(), 1),
        };
        let keyboard = self.rename_has_keyboard();
        let caret = Caret::new(keyboard, self.caret.on);
        let preedit = self.ime_field_preedit(crate::caret::Editor::Rename);
        let grid = self.desktop_grid();
        let mut spot = None;
        let px = ICON_PX * scale;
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
        let was = self.scene.outputs_of(view.tree);
        // The icons' laid cells settle the conversion, so it waits for the first read.
        if out.is_some() && view.unconverted && view.icons_read.0 > 0 {
            let keys: Vec<String> = (view.entries.iter()).map(|e| e.cell_key().into()).collect();
            let names: Vec<&str> = keys.iter().map(String::as_str).collect();
            view.convert_old_cells(grid, area, &names, &blocked);
        }
        let order = desktop::arrange_order(&view.entries, view.sort);
        let mut settling = None;
        let laid = if out.is_none() {
            Vec::new()
        } else if view.auto_arrange {
            desktop::layout_around(grid, area, view.entries.len(), &blocked)
        } else {
            settling = view.area_settling(area, Instant::now());
            let keys: Vec<_> = order.iter().map(|&i| view.entries[i].cell_key()).collect();
            let names: Vec<&str> = keys.iter().map(|k| k.as_ref()).collect();
            let cells = desktop::layout_free(grid, area, &names, &view.positions, &blocked);
            if settling.is_none()
                && desktop::pin_flowed(grid, area, &names, &cells, &mut view.positions)
            {
                view.save();
            }
            cells
        };
        // `laid` runs in `order`; the cells run parallel to the entries.
        view.cells = vec![Rect::default(); laid.len()];
        for (&i, r) in order.iter().zip(laid) {
            view.cells[i] = r;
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
        if view
            .drawn_theme
            .as_ref()
            .is_none_or(|(b, t)| b != base || t.scale != scale.max(1))
        {
            view.drawn_theme = Some((base.clone(), base.scaled(scale)));
            view.drawn.clear();
        }
        view.drawn.resize(count, None);
        // Only a look with its own desktop box marks the icon under the pointer and greys the
        // selection while a window has the keyboard.
        let boxed =
            (view.drawn_theme.as_ref()).is_some_and(|(_, t)| item::boxes_desktop(&t.paint()));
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
            let key = CellKey {
                label: Cow::Borrowed(&e.label),
                icon: Cow::Borrowed(&e.icon),
                picture: picture.as_ref().map(|(serial, _)| *serial),
                shortcut: e.shortcut,
                cell: *cell,
                mark,
                cut: is_cut,
                editing: editing.map(|(ed, on)| {
                    (
                        Cow::Borrowed(ed.text.as_str()),
                        ed.selection(),
                        ed.caret(),
                        on,
                    )
                }),
                preedit: editing.and(preedit.clone()),
            };
            if view.drawn[i].as_ref() == Some(&key) {
                continue;
            }
            view.drawn[i] = Some(key.into_owned());
            redraw.push(Redraw {
                index: i,
                node: view.nodes[i],
                cell: *cell,
                label: e.label.clone(),
                icon: e.icon.clone(),
                picture: picture.map(|(_, c)| c),
                shortcut: e.shortcut,
                cut: is_cut,
                mark: desktop::CellMark {
                    mark,
                    origin: (cell.x, cell.y),
                },
                editing: editing.map(|(ed, on)| (ed.clone(), on)),
            });
        }
        let (mut undecoded, mut waiting) = (false, false);
        if let Some((_, theme)) = view.drawn_theme.as_ref() {
            for r in &redraw {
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
                if r.cut
                    && let Some(ic) = icon.as_mut()
                {
                    std::sync::Arc::make_mut(ic).fade(1, 2);
                }
                let editing = r.editing.as_ref().map(|(ed, caret)| (ed, *caret));
                let mut canvas = desktop::draw_cell(
                    theme,
                    self.text.for_output(theme.scale),
                    &r.label,
                    icon.as_deref(),
                    r.shortcut,
                    r.mark,
                    editing,
                    editing.and(preedit.as_ref()),
                );
                // A rename box wider than the cell comes back on a wider
                // canvas centred on the cell; it goes on top of its
                // neighbours.
                let extra = (canvas.width as i32 - grid.w * scale) / (2 * scale.max(1));
                self.scene.set_position(r.node, r.cell.x - extra, r.cell.y);
                if editing.is_some() {
                    self.scene.raise_to_top(r.node);
                    let origin = (r.cell.x - extra, r.cell.y);
                    spot = Some((canvas.take_spot(), origin));
                }
                upload_scaled(&mut self.scene, r.node, &canvas, scale);
            }
        }
        changed |= !redraw.is_empty();
        let reread = undecoded && view.icons_read != (px, self.icons.file_drops());
        let tree = view.tree;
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
        if let Some((spot, origin)) = spot {
            self.ime_field_drawn(crate::caret::Editor::Rename, spot, origin, scale);
        }
        if changed {
            self.redraw_nodes(was, &[tree.into()]);
            crate::access::frame_changed(self);
        }
        self.water_obstacles();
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

    pub(crate) fn desktop_area(&self) -> Rect {
        let out = self.first_output();
        self.usable_area(out.as_ref())
    }

    /// The desktop's grid cell, grown with the text size like its labels.
    pub(crate) fn desktop_grid(&self) -> desktop::Cell {
        desktop::Cell::grown(self.config.theme.text)
    }

    /// The drop target of the desktop cell under (`x`, `y`).
    pub(crate) fn desktop_drop_at(&self, x: i32, y: i32) -> crate::dragview::DropTarget {
        let grid = self.desktop_grid();
        let cell = desktop::cell_at(grid, self.desktop_area(), x, y);
        crate::dragview::DropTarget::Desktop(cell)
    }

    pub(crate) fn desktop_auto_arrange(&self) -> bool {
        self.desktop.as_ref().is_some_and(|d| d.auto_arrange)
    }

    pub(crate) fn place_icon(&mut self, name: &str, cell: (i32, i32)) {
        self.pin_icon(name, cell);
        self.relayout_desktop();
    }

    /// Remember grid cell `cell` for the icon called `name` and save it, without redrawing.
    pub(crate) fn pin_icon(&mut self, name: &str, cell: (i32, i32)) {
        let grid = self.desktop_grid();
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        // Before the first read converts the older build's cells (a file job answering first),
        // the cell joins them as one: the conversion maps it back, and each of them compares as
        // the cell it converts into.
        let unconverted = view.unconverted;
        let held = |c: (i32, i32)| match unconverted {
            true => desktop::from_saved(grid, c),
            false => c,
        };
        // One icon per cell: whoever held it before falls back into the flow.
        view.positions.retain(|_, c| held(*c) != cell);
        let saved = match unconverted {
            true => desktop::to_saved(grid, cell),
            false => cell,
        };
        view.positions.insert(name.to_string(), saved);
        view.save();
    }

    /// Arrange Icons By `by`: the icons flow down the columns in its order, and the next layout
    /// saves their cells as a drag's are.
    pub(crate) fn arrange_by(&mut self, by: desktop::ArrangeBy) {
        if let Some(view) = self.desktop.as_mut() {
            view.sort = by;
            view.positions.clear();
            view.parked.clear();
            view.save();
        }
        self.relayout_desktop();
    }

    /// Toggle Auto Arrange. Turning it on also drops the positions.
    pub(super) fn toggle_auto_arrange(&mut self) {
        if let Some(view) = self.desktop.as_mut() {
            view.auto_arrange = !view.auto_arrange;
            if view.auto_arrange {
                view.positions.clear();
                view.parked.clear();
            }
            view.save();
        }
        self.relayout_desktop();
    }

    /// Pin `name`, which an answer from the file jobs just put on the desktop, to `wanted`, the
    /// cell picked when the job was asked, or to the free cell nearest it when an icon took it
    /// while the answer was pending.
    pub(crate) fn land_icon(&mut self, name: &str, wanted: (i32, i32)) {
        let (area, grid) = (self.desktop_area(), self.desktop_grid());
        let blocked = self.icon_blocked();
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        let cell = landing_cell(
            grid,
            area,
            &view.entries,
            &view.cells,
            &view.landed,
            &blocked,
            name,
            wanted,
        );
        view.landed.push(cell);
        self.pin_icon(name, cell);
    }
}
