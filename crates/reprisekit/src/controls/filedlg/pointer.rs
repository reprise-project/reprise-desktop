use super::{
    Bar, DlgMode, Event, FileDlg, Focus, Hit, TOOLBAR_BACK, TOOLBAR_NEW_FOLDER, TOOLBAR_UP,
    TOOLBAR_VIEWS, rows, views_items,
};
use crate::classic::widgets::{BarHit, bar_hit};
use crate::controls::combo::{self, Combo};
use crate::controls::form;
use crate::controls::hosted::Hosted;
use crate::controls::metrics::ControlMetrics;
use crate::controls::navrow;
use crate::controls::pathcomplete;
use crate::controls::placesbar;
use crate::controls::scrollbar::{Press, ThumbDrag};
use crate::controls::shellview;
use crate::controls::toolbar;
use crate::pointer::{Axis, Nav, Shape};
use crate::raster::Rect;
use crate::selection::Mods;
use crate::text::TextRenderer;

impl FileDlg {
    /// The pointer over `hit`: the I-beam on File name and the rename box, the column arrow on a
    /// Details divider and through its drag, and the extra controls' own ([`form::Form::shape`]).
    pub fn shape(&self, hit: Option<Hit>) -> Shape {
        match hit {
            _ if self.resizing.is_some() => Shape::ColResize,
            _ if self.context.is_some() => Shape::Default,
            Some(Hit::FileName | Hit::Rename(_)) => Shape::Text,
            Some(Hit::Shell(h)) if !self.off_list(hit) => h.shape(),
            Some(Hit::Extra(h)) => self
                .extra
                .as_ref()
                .map_or(Shape::Default, |(f, _)| f.shape(Some(h))),
            _ => Shape::Default,
        }
    }

    pub fn hit(&self, text: &TextRenderer, px: u32, r: Rect, x: i32, y: i32) -> Option<Hit> {
        let lay_cm = self.drawn.0.get();
        let levels = self.context_levels(text, px, r, lay_cm.text);
        if let Some(h) = self.context_hit(&levels, x, y) {
            return Some(h);
        }
        let lay = self.layout(text, px, r, &lay_cm);
        let complete = self.completion_layout(&lay, (!self.hosted).then_some(r));
        if let Some(row) = pathcomplete::list_hit(&self.complete, &complete, x, y) {
            return row.map(Hit::Completion);
        }
        if let Some((i, _)) = &self.shell.edit
            && shellview::rename_rect(&self.shell, &lay.shell, *i, text, px)
                .is_some_and(|b| b.contains(x, y))
        {
            let at = shellview::edit_index_at(&self.shell, &lay.shell, x, y, text, px);
            return Some(Hit::Rename(at.unwrap_or(0)));
        }
        if let Some((p, menu)) = &lay.views {
            return menu.hit(x - p.x, y - p.y).map(Hit::ViewsItem);
        }
        // An open Files of type list is drawn over the extra rows, so it takes
        // the click first unless an extra combo has its list open.
        if self.filetype.open.is_some()
            && !self.extra_list_open()
            && let Some(h) = combo::hit(&self.filetype, &lay.filetype, x, y)
        {
            return Some(Hit::FileType(h));
        }
        if let Some((f, _)) = &self.extra {
            let (fx, fy) = self.extra_point(r, x, y);
            if let Some(h) = f.hit(fx, fy, text, px) {
                return Some(Hit::Extra(h));
            }
        }
        if let Some(ch) = &lay.chrome
            && let Some(h) = self.chrome_hit(ch, text, px, x, y)
        {
            return Some(h);
        }
        if let Some(i) = toolbar::hit(&self.toolbar, &lay.toolbar_rects, x, y) {
            return Some(Hit::ToolBar(i));
        }
        if self.filetype.open.is_some()
            && let Some(h) = combo::hit(&self.filetype, &lay.filetype, x, y)
        {
            return Some(Hit::FileType(h));
        }
        if lay.filename.contains(x, y) {
            return Some(Hit::FileName);
        }
        if self.has_types()
            && let Some(h) = combo::hit(&self.filetype, &lay.filetype, x, y)
        {
            return Some(Hit::FileType(h));
        }
        if lay.accept.contains(x, y) {
            return Some(Hit::Accept);
        }
        if lay.cancel.contains(x, y) {
            return Some(Hit::Cancel);
        }
        // Cancel's right end overlaps the grip's square.
        if lay.grip.contains(x, y) {
            return Some(Hit::Grip);
        }
        if let Some(parts) = placesbar::bar_parts(&self.places, lay.places, &lay_cm)
            && (parts.back.x..parts.back.right()).contains(&x)
            && (parts.back.y..parts.forward.bottom()).contains(&y)
        {
            return Some(Hit::PlacesBar(bar_hit(&parts, x, y, false)));
        }
        if let Some(i) = placesbar::hit(&lay.places_rects, x, y) {
            return Some(Hit::Places(i));
        }
        // A dropped Look in list overhangs the shell view, whose `hit` answers
        // `Background` anywhere in its frame, so test the list first.
        if self.lookin.open.is_some()
            && let Some(h) = combo::hit(&self.lookin, &lay.lookin, x, y)
        {
            return Some(Hit::LookIn(h));
        }
        let h = shellview::hit(&self.shell, &lay.shell, x, y, text, px);
        if !matches!(h, shellview::Hit::Nothing) {
            return Some(Hit::Shell(h));
        }
        if let Some(h) = combo::hit(&self.lookin, &lay.lookin, x, y) {
            return Some(Hit::LookIn(h));
        }
        None
    }

    /// A reader asked to see entry `row` of the list at (`x`, `y`): the shell view, an open drop
    /// list, or a list on the extra rows, scrolls it in and nothing is picked.
    pub fn reveal(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        (x, y): (i32, i32),
        row: usize,
    ) -> Event {
        let cm = self.drawn.0.get();
        let moved = match self.hit(text, px, r, x, y) {
            Some(Hit::Shell(_)) => {
                let lay = self.shell_layout(r, &cm);
                shellview::reveal(&mut self.shell, row, &lay)
            }
            Some(Hit::LookIn(_)) => self.lookin.reveal(row),
            Some(Hit::FileType(_)) => self.filetype.reveal(row),
            Some(Hit::Extra(_)) => {
                let (fx, fy) = self.extra_point(r, x, y);
                (self.extra.as_mut())
                    .is_some_and(|(f, _)| f.reveal(fx, fy, row, text, px) != form::Event::None)
            }
            _ => false,
        };
        if moved { Event::Redraw } else { Event::None }
    }

    /// A reader's Focus on the control at (`x`, `y`): the keyboard moves there as Tab or the
    /// access key would, without opening, accepting or cancelling anything.
    pub fn focus_at(&mut self, text: &TextRenderer, px: u32, r: Rect, (x, y): (i32, i32)) -> Event {
        let focus = match self.hit(text, px, r, x, y) {
            Some(Hit::FileName) => Focus::FileName,
            Some(Hit::FileType(_)) => Focus::FileType,
            Some(Hit::LookIn(_)) => Focus::LookIn,
            Some(Hit::Accept) => Focus::Accept,
            Some(Hit::Cancel) => Focus::Cancel,
            Some(Hit::Shell(_)) => Focus::Shell,
            Some(Hit::NavPane(_)) => Focus::NavPane,
            Some(Hit::Commands(_)) => Focus::Commands,
            Some(Hit::Nav(navrow::Hit::Search(_))) if self.focus != Focus::Search => {
                self.chrome.nav.search.focus();
                Focus::Search
            }
            Some(Hit::Nav(navrow::Hit::Crumbs(_) | navrow::Hit::Field(_))) => {
                if !self.chrome.nav.crumbs.editing() {
                    self.chrome.nav.crumbs.start_edit();
                }
                Focus::Address
            }
            Some(Hit::Extra(_)) => {
                let (fx, fy) = self.extra_point(r, x, y);
                let Some((f, _)) = &mut self.extra else {
                    return Event::None;
                };
                let moved = f.focus_at(fx, fy, text, px) != form::Event::None;
                if !moved && self.focus == Focus::Extra {
                    return Event::None;
                }
                Focus::Extra
            }
            _ => return Event::None,
        };
        if focus == self.focus && focus != Focus::Extra {
            return Event::None;
        }
        self.lookin.open = None;
        self.filetype.open = None;
        self.focus = focus;
        Event::Redraw
    }

    /// Dispatches a hit from `hit` into the sub-control it named and
    /// returns the resulting `Event`. `r` is what `hit` was given.
    pub fn click(&mut self, r: Rect, hit: Option<Hit>, mods: Mods) -> Event {
        let before = self.filetype.selected;
        let cm = self.drawn.0.get();
        let ev = self.click_inner(r, hit, mods, None, &cm);
        self.filter_event(before, ev)
    }

    /// [`FileDlg::click`] pressed at `at`: in a dialog that picks several, a press on the list's
    /// background arms a marquee that the pointer drags out ([`FileDlg::motion`]).
    pub fn click_at(&mut self, r: Rect, hit: Option<Hit>, mods: Mods, at: (i32, i32)) -> Event {
        let before = self.filetype.selected;
        let cm = self.drawn.0.get();
        let ev = self.click_inner(r, hit, mods, Some(at), &cm);
        self.filter_event(before, ev)
    }

    fn click_inner(
        &mut self,
        r: Rect,
        hit: Option<Hit>,
        mods: Mods,
        at: Option<(i32, i32)>,
        cm: &ControlMetrics,
    ) -> Event {
        if !matches!(hit, Some(Hit::Completion(_))) {
            self.complete.close();
        }
        if self.context.is_some() {
            return self.context_click(hit, mods.shift);
        }
        if let Some((_, ed)) = &mut self.shell.edit {
            // A press outside the rename box closes it on the name typed, and goes no further.
            let Some(Hit::Rename(at)) = hit else {
                return self.commit_rename();
            };
            ed.place(at, mods.shift);
            return Event::Redraw;
        }
        if self.views_open {
            self.views_open = false;
            return match hit {
                Some(Hit::ViewsItem(i)) => {
                    if let Some((_, mode)) = views_items().get(i) {
                        self.pick_view(*mode);
                    }
                    Event::Redraw
                }
                _ => Event::Redraw,
            };
        }
        if self.off_list(hit) {
            self.lookin.open = None;
            self.filetype.open = None;
            if let Some((f, _)) = &mut self.extra {
                f.dismiss();
            }
            return Event::Redraw;
        }
        match hit {
            Some(Hit::Completion(i)) => {
                self.complete.take(&mut self.filename, i);
                self.typed = self.filename.text().to_string();
                Event::Redraw
            }
            Some(Hit::ToolBar(i)) => self.toolbar_click(i),
            Some(Hit::FileName) => {
                self.focus = Focus::FileName;
                Event::Redraw
            }
            Some(Hit::FileType(h)) => {
                self.focus = Focus::FileType;
                self.list_click(Bar::FileType, h);
                Event::Redraw
            }
            Some(Hit::LookIn(h)) => self.lookin_click(h),
            Some(Hit::Accept) => {
                self.focus = Focus::Accept;
                self.activate(true)
            }
            Some(Hit::Cancel) => Event::Cancel,
            Some(Hit::Grip) => Event::Resize,
            Some(Hit::Places(i)) => {
                if !self.places.places.get(i).is_some_and(|p| p.enabled) {
                    return Event::None;
                }
                self.focus = Focus::Places;
                self.places.pick(i);
                self.places.pressed = Some(i);
                Event::NeedPlace(i)
            }
            Some(Hit::PlacesBar(h)) => {
                self.press_scrollbar(Bar::Places, Axis::Vertical, h);
                let bar = self.places_rect(r, cm);
                if self.places.bar_press(h, bar, cm) {
                    Event::Redraw
                } else {
                    Event::None
                }
            }
            Some(Hit::Shell(h)) => {
                match (h, at) {
                    // The release on the same title sorts by it.
                    (shellview::Hit::Header(i), _) => {
                        self.shell.header.press(Some(i), false);
                    }
                    (shellview::Hit::Divider(i), Some((x, _))) => {
                        self.resizing = self.shell.columns.get(i).map(|c| (i, x, c.width));
                    }
                    _ => {}
                }
                let lay = self.shell_layout(r, cm);
                if let (shellview::Hit::Background, Some(at)) = (h, at)
                    && self.multi()
                {
                    return self.marquee_press(&lay, at, mods);
                }
                self.shell_click(h, &lay, mods)
            }
            Some(
                Hit::ViewsItem(_)
                | Hit::Menu { .. }
                | Hit::Rename(_)
                | Hit::Nav(_)
                | Hit::Commands(_)
                | Hit::NavPane(_),
            ) => Event::None,
            Some(Hit::Extra(h)) => {
                self.focus = Focus::Extra;
                let Some((f, _)) = &mut self.extra else {
                    return Event::None;
                };
                let a = f.click(Some(h));
                let b = f.release();
                if matches!((a, b), (form::Event::None, form::Event::None)) {
                    Event::None
                } else {
                    Event::Redraw
                }
            }
            None => Event::None,
        }
    }

    /// Whether Look in's or Files of type's list, or an extra row's list or colour popup, is
    /// open and `hit` is off its control. A press there only closes it and the pointer there
    /// lights nothing; an extra row's form judges its own rows ([`form::Form::click`]).
    fn off_list(&self, hit: Option<Hit>) -> bool {
        let extra = self.extra.as_ref().is_some_and(|(f, _)| f.popup_open());
        let open = self.lookin.open.is_some() || self.filetype.open.is_some() || extra;
        open && match hit {
            Some(Hit::LookIn(_)) => self.lookin.open.is_none(),
            Some(Hit::FileType(_)) => self.filetype.open.is_none(),
            Some(Hit::Extra(_)) => !extra,
            _ => true,
        }
    }

    pub(super) fn toolbar_click(&mut self, i: usize) -> Event {
        match i {
            TOOLBAR_BACK => self.nav(Nav::Back),
            TOOLBAR_UP => self.up(),
            TOOLBAR_NEW_FOLDER => Event::CreateFolder(tr!("filedlg-new-folder")),
            TOOLBAR_VIEWS => {
                self.views_open = true;
                self.views_at = None;
                Event::Redraw
            }
            _ => Event::None,
        }
    }

    /// A press on Look in or Files of type: `bar` is its open list's.
    fn list_click(&mut self, bar: Bar, h: combo::Hit) {
        if let combo::Hit::Bar(b) = h {
            self.press_scrollbar(bar, Axis::Vertical, b);
        }
        let combo = match bar {
            Bar::LookIn => &mut self.lookin,
            _ => &mut self.filetype,
        };
        if combo.open.is_some() {
            combo.press_list(h);
        } else if matches!(h, combo::Hit::Field | combo::Hit::Drop) {
            combo.toggle();
        }
    }

    /// A press on part `hit` of `bar`: on the thumb it holds it for [`FileDlg::drag_thumb`].
    pub(super) fn press_scrollbar(&mut self, bar: Bar, axis: Axis, hit: BarHit) -> Press {
        let mut thumb = ThumbDrag::default();
        let press = thumb.press(axis, hit);
        self.thumb = thumb.holding().then_some((bar, thumb));
        press
    }

    /// The held `thumb` of `bar` follows the pointer to (`x`, `y`); true when its view scrolled.
    fn drag_thumb(
        &mut self,
        (bar, thumb): (Bar, ThumbDrag),
        text: &TextRenderer,
        px: u32,
        r: Rect,
        (x, y): (i32, i32),
    ) -> bool {
        let cm = self.drawn.0.get();
        let (down, across) = (thumb.grab(Axis::Vertical), thumb.grab(Axis::Horizontal));
        match bar {
            Bar::Shell => {
                let lay = self.shell_layout(r, &cm);
                match (down, across) {
                    (Some(grab), _) => shellview::drag_thumb(&mut self.shell, y, grab, &lay),
                    (_, Some(grab)) => shellview::drag_hthumb(&mut self.shell, x, grab, &lay),
                    _ => false,
                }
            }
            Bar::Pane => {
                let Some(lay) = self.chrome_parts(text, px, r, &cm).tree else {
                    return false;
                };
                let tree = &mut self.chrome.tree;
                match (down, across) {
                    (Some(grab), _) => {
                        let to = tree.top_at(&lay, y, grab);
                        tree.scroll(to as i64 - tree.top as i64, &lay)
                    }
                    (_, Some(grab)) => {
                        let to = tree.left_at(&lay, x, grab);
                        tree.hscroll(to - tree.left_in(&lay), &lay)
                    }
                    _ => false,
                }
            }
            Bar::Places => {
                let rect = self.places_rect(r, &cm);
                self.places.drag_bar(&thumb, y, rect, &cm)
            }
            Bar::LookIn => {
                let lay = self.layout(text, px, r, &cm).lookin;
                self.lookin.drag_bar(&lay, &thumb, y)
            }
            Bar::FileType => {
                let lay = self.layout(text, px, r, &cm).filetype;
                self.filetype.drag_bar(&lay, &thumb, y)
            }
        }
    }

    fn lookin_click(&mut self, h: combo::Hit) -> Event {
        self.focus = Focus::LookIn;
        self.list_click(Bar::LookIn, h);
        if let combo::Hit::Row(i) = h
            && let Some(id) = self.lookin_target(i)
        {
            return Event::NeedListing(id);
        }
        Event::Redraw
    }

    fn shell_click(&mut self, h: shellview::Hit, lay: &shellview::Layout, mods: Mods) -> Event {
        self.focus = Focus::Shell;
        match h {
            // A hit taken before `set_listing` shrank the folder names no
            // entry, and lands as one on the background.
            shellview::Hit::Entry(i) => {
                // Whatever is selected goes into File name, directory or not:
                // `activate` prefers the field, so a stale name there would
                // accept that file instead of entering the folder.
                if i < self.shell.entries.len() {
                    let mods = self.sel_mods(mods);
                    self.shell.selection.click(i, mods);
                    self.sync_name_field();
                }
            }
            shellview::Hit::VBar(b) => {
                match self.press_scrollbar(Bar::Shell, Axis::Vertical, b) {
                    Press::Lines(n) => shellview::scroll(&mut self.shell, n as i32, lay),
                    Press::Pages(n) => shellview::page(&mut self.shell, n as i32, lay),
                    Press::Grab | Press::Nothing => false,
                };
            }
            shellview::Hit::HBar(b) => {
                match self.press_scrollbar(Bar::Shell, Axis::Horizontal, b) {
                    Press::Lines(n) => shellview::hstep(&mut self.shell, n as i32, lay),
                    Press::Pages(n) => shellview::hpage(&mut self.shell, n as i32, lay),
                    Press::Grab | Press::Nothing => false,
                };
            }
            _ => {}
        }
        Event::Redraw
    }

    /// A double click at `at`: on an entry it enters a folder, or accepts a file (outside folder
    /// mode); on a Details divider it fits the column to its title and cells, and the press still
    /// drags from there; anywhere else it is one more press ([`FileDlg::click_at`]).
    pub fn double_click(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        hit: Option<Hit>,
        at: (i32, i32),
    ) -> Event {
        let busy = self.context.is_some() || self.shell.edit.is_some();
        if let Some(Hit::Shell(shellview::Hit::Divider(col))) = hit {
            let ev = self.click_at(r, hit, Mods::default(), at);
            let held = self.resizing.is_some_and(|(c, _, _)| c == col);
            return match held && self.fit_column(text, px, col) {
                true => Event::Redraw,
                false => ev,
            };
        }
        let (false, Some(Hit::Shell(shellview::Hit::Entry(i)))) = (busy, hit) else {
            return self.click_at(r, hit, Mods::default(), at);
        };
        let Some(entry) = self.shell.entries.get(i) else {
            return Event::None;
        };
        let (id, name, is_dir) = (entry.id, entry.name.clone(), entry.is_dir);
        let pick = self.pick_name(entry);
        self.focus = Focus::Shell;
        self.shell.selection.set_only(Some(i));
        if is_dir {
            return self.enter(id, &name);
        }
        if self.fields.mode == DlgMode::Folder {
            return Event::Redraw;
        }
        Event::Accept(vec![pick])
    }

    /// Fits Details' column `col` to its title and cells, from there on the width a held divider
    /// drags from. Whether the width changed.
    fn fit_column(&mut self, text: &TextRenderer, px: u32, col: usize) -> bool {
        let theme = self.menu_theme(self.drawn.0.get().text);
        if !shellview::fit_column(&mut self.shell, col, text, &theme.paint(), px, theme.text) {
            return false;
        }
        if let Some((_, _, width)) = &mut self.resizing {
            *width = self.shell.columns[col].width;
        }
        true
    }

    /// The wheel turned `rows` rows (down is positive) over `hit`. An open
    /// list scrolls wherever the pointer is (extra rows' lists go to their
    /// form); otherwise the shell view scrolls, and a focused closed Look in
    /// or Files of type under the pointer steps per notch like Down and Up.
    pub fn wheel(&mut self, r: Rect, hit: Option<Hit>, rows: i32) -> Event {
        let before = self.filetype.selected;
        let at = self.shell_offset();
        let ev = self.wheel_inner(r, hit, rows);
        self.shell_scrolled(at);
        self.filter_event(before, ev)
    }

    pub(super) fn shell_offset(&self) -> (usize, i32) {
        (self.shell.top, self.shell.left)
    }

    /// The files moved under the pointer: none is hot until it moves again.
    fn shell_scrolled(&mut self, from: (usize, i32)) {
        if self.shell_offset() != from {
            self.shell.hot = None;
        }
    }

    /// A sideways scroll of `cols` columns (right is positive) over `hit`: the shell view
    /// scrolls, unless a list or menu is open.
    pub fn wheel_across(&mut self, r: Rect, hit: Option<Hit>, cols: i32) -> Event {
        let open = self.lookin.open.is_some() || self.filetype.open.is_some();
        if self.views_open || self.context.is_some() || open || self.extra_list_open() {
            return Event::None;
        }
        if !matches!(hit, Some(Hit::Shell(_))) {
            return Event::None;
        }
        let cm = self.drawn.0.get();
        let lay = self.shell_layout(r, &cm);
        if shellview::scroll_across(&mut self.shell, cols, &lay) {
            self.shell.hot = None;
            Event::Redraw
        } else {
            Event::None
        }
    }

    fn wheel_inner(&mut self, r: Rect, hit: Option<Hit>, rows: i32) -> Event {
        let redraw = |moved: bool| if moved { Event::Redraw } else { Event::None };
        if self.views_open || self.context.is_some() {
            return Event::None;
        }
        for c in [&mut self.lookin, &mut self.filetype] {
            if c.open.is_some() {
                return redraw(c.scroll(rows));
            }
        }
        if self.extra_list_open() || matches!(hit, Some(Hit::Extra(_))) {
            let h = match hit {
                Some(Hit::Extra(h)) => Some(h),
                _ => None,
            };
            return match &mut self.extra {
                Some((f, _)) => redraw(!matches!(f.wheel(h, rows), form::Event::None)),
                None => Event::None,
            };
        }
        let step = |c: &mut Combo, notches: i32| {
            let mut changed = false;
            for _ in 0..notches.abs() {
                changed |= c.step(notches > 0);
            }
            changed
        };
        match hit {
            Some(Hit::Shell(_)) => {
                let cm = self.drawn.0.get();
                let lay = self.shell_layout(r, &cm);
                redraw(shellview::wheel(&mut self.shell, rows, &lay))
            }
            Some(Hit::Places(_) | Hit::PlacesBar(_)) => {
                let cm = self.drawn.0.get();
                let bar = self.places_rect(r, &cm);
                let notches = self.wheel.notches(Focus::Places, rows);
                redraw(self.places.scroll(notches as isize, bar, &cm))
            }
            Some(Hit::NavPane(_)) => {
                let cm = self.drawn.0.get();
                let frame = self.chrome_frame(r, &cm);
                let Some(pane) = frame.pane else {
                    return Event::None;
                };
                let tree = &mut self.chrome.tree;
                let tl = crate::controls::treeview::layout_without_text(tree, pane, &cm);
                redraw(tree.scroll(rows as i64, &tl))
            }
            Some(Hit::FileType(_)) if self.focus == Focus::FileType => {
                let notches = self.wheel.notches(Focus::FileType, rows);
                redraw(step(&mut self.filetype, notches))
            }
            Some(Hit::LookIn(_)) if self.focus == Focus::LookIn => {
                let notches = self.wheel.notches(Focus::LookIn, rows);
                if !step(&mut self.lookin, notches) {
                    return Event::None;
                }
                match self.lookin_target(self.lookin.selected) {
                    Some(id) => Event::NeedListing(id),
                    None => Event::Redraw,
                }
            }
            _ => Event::None,
        }
    }

    /// A press on the list's background at `at`: the selection clears (unless Ctrl is held)
    /// and a marquee waits for the pointer to move.
    fn marquee_press(&mut self, lay: &shellview::Layout, at: (i32, i32), mods: Mods) -> Event {
        self.focus = Focus::Shell;
        if !mods.ctrl {
            self.shell.selection.clear();
            self.sync_name_field();
        }
        self.marquee = Some(shellview::MarqueeDrag::press(
            &self.shell,
            lay,
            at,
            mods.ctrl,
        ));
        Event::Redraw
    }

    /// The marquee follows the pointer at `at`.
    fn marquee_motion(&mut self, text: &TextRenderer, px: u32, r: Rect, at: (i32, i32)) -> Event {
        let cm = self.drawn.0.get();
        let lay = self.shell_layout(r, &cm);
        let Some(m) = &mut self.marquee else {
            return Event::None;
        };
        if !m.motion(&mut self.shell, &lay, at, text, px) {
            return Event::None;
        }
        self.sync_name_field();
        Event::Redraw
    }

    /// Whether a marquee's pointer is past the list's edge, so a host ticks
    /// [`FileDlg::marquee_tick`].
    pub fn marquee_scrolls(&self, r: Rect) -> bool {
        let Some(m) = &self.marquee else {
            return false;
        };
        let lay = self.shell_layout(r, &self.drawn.0.get());
        m.edge(&self.shell, &lay).is_some()
    }

    /// A host's tick while [`FileDlg::marquee_scrolls`]: the list scrolls a step toward the
    /// pointer and the band takes what scrolled in. True when it scrolled.
    pub fn marquee_tick(&mut self, text: &TextRenderer, px: u32, r: Rect) -> bool {
        let cm = self.drawn.0.get();
        let lay = self.shell_layout(r, &cm);
        let Some(m) = &mut self.marquee else {
            return false;
        };
        if !m.scroll_step(&mut self.shell, &lay) {
            return false;
        }
        let lay = self.shell_layout(r, &cm);
        if let Some(m) = &mut self.marquee {
            m.follow(&mut self.shell, &lay, text, px);
        }
        self.sync_name_field();
        true
    }

    /// Escape during a marquee: the selection the press found comes back.
    pub(super) fn cancel_marquee(&mut self) -> bool {
        let Some(m) = self.marquee.take() else {
            return false;
        };
        m.cancel(&mut self.shell);
        self.sync_name_field();
        true
    }

    /// Escape during a divider drag or with a column title held: the column's width at the
    /// press comes back, or the title lets go without sorting.
    pub(super) fn cancel_column(&mut self) -> bool {
        if let Some((col, _, width)) = self.resizing.take() {
            if let Some(c) = self.shell.columns.get_mut(col) {
                c.width = width;
            }
            return true;
        }
        self.shell.header.holding() && {
            self.shell.header.clear();
            true
        }
    }

    /// Let go of the pointer outright, for a host whose window will not see the release: a
    /// marquee keeps the selection it reached and a divider drag its width, as a release does,
    /// and no button, title or place stays held.
    pub fn cancel_pointer(&mut self) {
        if let Some(m) = self.marquee.take() {
            m.release(&mut self.shell);
        }
        self.resizing = None;
        self.thumb = None;
        self.release_fields();
        self.toolbar.pressed = None;
        self.shell.header.clear();
        self.places.pressed = None;
        self.chrome.bar.pressed = None;
        let nav = &mut self.chrome.nav;
        (nav.buttons.pressed, nav.crumbs.pressed, nav.search.clearing) = (None, None, false);
    }

    fn release_fields(&mut self) {
        self.name_press.release();
        self.rename_press.release();
    }

    /// Ends the presses the dialog tracks: a scrollbar thumb's drag, a sweep in a text field, a
    /// toolbar button, a Details column title (sorting by it when released on it), a divider
    /// drag, a place or a marquee.
    pub fn release(&mut self) -> Event {
        self.release_fields();
        if self.thumb.take().is_some() {
            return Event::None;
        }
        if let Some(m) = self.marquee.take() {
            m.release(&mut self.shell);
            return Event::Redraw;
        }
        if self.resizing.take().is_some() {
            return Event::None;
        }
        let column = self.shell.header.holding();
        let sorted = self.shell.header.release();
        if let Some(i) = sorted {
            shellview::sort_by_column(&mut self.shell, i);
        }
        let place = self.places.pressed.take().is_some();
        if sorted.is_some()
            || self.toolbar.pressed.take().is_some()
            || ((column || place) && self.drawn.1.get())
        {
            Event::Redraw
        } else {
            Event::None
        }
    }

    /// The pointer moved to (`x`, `y`) in `r`: a held scrollbar thumb scrolls its view, a sweep in
    /// File name or the rename box extends its selection, a held Details divider sizes its column,
    /// the column title or the place under it lights, or the held title follows it. A redraw only
    /// when that changed and the look draws it lit.
    /// The extra rows light their own control under it, and a cut label there times its tip
    /// ([`FileDlg::blink`]). While a list is open only that list lights, and no label tips.
    pub fn motion(&mut self, text: &TextRenderer, px: u32, r: Rect, x: i32, y: i32) -> Event {
        if self.marquee.is_some() {
            return self.marquee_motion(text, px, r, (x, y));
        }
        if let Some((col, from, width)) = self.resizing {
            let u = self.drawn.0.get().text;
            return match shellview::resize_column(&mut self.shell, col, width, x - from, u) {
                true => Event::Redraw,
                false => Event::None,
            };
        }
        let dragged = (self.thumb).map(|held| self.drag_thumb(held, text, px, r, (x, y)));
        if let Some(moved) = dragged.or_else(|| self.sweep_field(text, px, r, x, y)) {
            return match moved {
                true => Event::Redraw,
                false => Event::None,
            };
        }
        let hit = self.hit(text, px, r, x, y);
        let listed = self.lookin.open.is_some() || self.filetype.open.is_some();
        let (ex, ey) = self.extra_point(r, x, y);
        let extra = match hit {
            Some(Hit::Extra(h)) => Some(h),
            _ => None,
        };
        let lit = self.extra.as_mut().map(|(f, _)| {
            if listed {
                f.leave()
            } else {
                f.motion(ex, ey, extra)
            }
        });
        let chrome = self.context.is_none() && !listed && self.chrome_motion(text, px, r, x, y);
        match self.hover(hit) {
            Event::None if chrome || lit.is_some_and(|e| e != form::Event::None) => Event::Redraw,
            e => e,
        }
    }

    /// A sweep in the rename box or File name follows the pointer to (`x`, `y`), past either edge
    /// of File name to that end of the name: whether its selection moved. `None` with none held.
    fn sweep_field(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        x: i32,
        y: i32,
    ) -> Option<bool> {
        if self.rename_press.holding() {
            let cm = self.drawn.0.get();
            let lay = self.shell_layout(r, &cm);
            let at = shellview::edit_index_at(&self.shell, &lay, x, y, text, px)?;
            let (_, ed) = self.shell.edit.as_mut()?;
            return Some(self.rename_press.motion(ed, at));
        }
        if !self.name_press.holding() {
            return None;
        }
        let field = self.layout(text, px, r, &self.drawn.0.get()).filename;
        let at = match x {
            _ if x < field.x => 0,
            _ if x >= field.right() => self.filename.text().len(),
            _ => self.name_at(text, px, r, x),
        };
        Some(self.name_press.motion(&mut self.filename, at))
    }

    /// A right press at `at` on `hit`: on an entry it selects the entry unless it is selected
    /// already and opens the entries' menu, on the list's background it clears the selection and
    /// opens the background's. On File name, which takes the focus, and in the open rename box
    /// it moves the caret there unless it lands in the selection, for the host's edit menu.
    /// Outside its box a rename closes on the name typed, an open menu closes first.
    pub fn right_click(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        hit: Option<Hit>,
        at: (i32, i32),
    ) -> Event {
        self.context = None;
        if let Some((_, ed)) = &mut self.shell.edit {
            return match hit {
                Some(Hit::Rename(at)) => {
                    ed.press_for_menu(at);
                    Event::Redraw
                }
                _ => self.commit_rename(),
            };
        }
        match hit {
            Some(Hit::Shell(shellview::Hit::Entry(i))) if i < self.shell.entries.len() => {
                self.focus = Focus::Shell;
                if self.shell.selection.is(i) {
                    self.shell.selection.focus = Some(i);
                } else {
                    self.shell.selection.set_only(Some(i));
                    self.sync_name_field();
                }
                self.open_context(true, at, false);
                Event::Redraw
            }
            Some(Hit::Shell(shellview::Hit::Background)) => {
                self.focus = Focus::Shell;
                self.shell.selection.clear();
                self.sync_name_field();
                self.open_context(false, at, false);
                Event::Redraw
            }
            Some(Hit::Places(i)) if self.places.places.get(i).is_some_and(|p| p.pinned) => {
                self.open_place_context(i, at, false);
                Event::Redraw
            }
            Some(Hit::FileName) => {
                if !self.popup_open() {
                    let at = self.name_at(text, px, r, at.0);
                    self.filename.press_for_menu(at);
                }
                let ev = self.click(r, hit, Mods::default());
                self.left_address(ev)
            }
            Some(Hit::NavPane(h)) => self.pane_context(h, at),
            _ => Event::None,
        }
    }

    /// (`x`, `y`) in `r` as the extra rows' form takes it.
    fn extra_point(&self, r: Rect, x: i32, y: i32) -> (i32, i32) {
        let (ox, oy) = self.extra_origin(r);
        (x - ox, y - oy)
    }

    /// Where the extra rows' form has its (0, 0) when the dialog draws in `r`.
    pub(super) fn extra_origin(&self, r: Rect) -> (i32, i32) {
        if self.glass() {
            return self.chrome_extra_origin(r);
        }
        let cm = self.drawn.0.get();
        let shift = self.places_shift(r, &cm);
        (r.x + shift, rows(r, &cm).y + self.grow(r, &cm))
    }

    /// One caret blink went by: the focused field's caret flips as the canvas says
    /// ([`Canvas::set_caret_on`](crate::raster::Canvas::set_caret_on)), and it times the tip of a
    /// cut label in the extra rows ([`form::Form::tip_tick`]), which [`FileDlg::draw`] reports to
    /// its canvas.
    pub fn blink(&mut self) -> Event {
        let tip = (self.extra.as_mut()).is_some_and(|(f, _)| f.tip_tick());
        if tip || self.keyboard && self.caret_shows() {
            Event::Redraw
        } else {
            Event::None
        }
    }

    /// [`FileDlg::motion`] for a host that hit-tested the point already.
    /// An open combo's highlight follows the pointer down its list.
    pub fn hover(&mut self, hit: Option<Hit>) -> Event {
        if self.context.is_some() {
            return self.context_hover(hit);
        }
        let followed = match hit {
            Some(Hit::LookIn(combo::Hit::Row(i))) => self.lookin.hover(i),
            Some(Hit::FileType(combo::Hit::Row(i))) => self.filetype.hover(i),
            Some(Hit::Extra(form::Hit {
                item,
                part: form::Part::Combo(combo::Hit::Row(i)),
                ..
            })) => match self.extra.as_mut().and_then(|(f, _)| f.items.get_mut(item)) {
                Some(form::Item {
                    control: form::Control::Combo(c),
                    ..
                }) => c.hover(i),
                _ => false,
            },
            _ => false,
        };
        if followed {
            return Event::Redraw;
        }
        let hit = if self.off_list(hit) { None } else { hit };
        let column = match hit {
            Some(Hit::Shell(shellview::Hit::Header(i))) => Some(i),
            _ => None,
        };
        let place = match hit {
            Some(Hit::Places(i)) => Some(i),
            _ => None,
        };
        let entry = match hit {
            Some(Hit::Shell(shellview::Hit::Entry(i))) if self.drawn.0.get().item_box => Some(i),
            _ => None,
        };
        let entry = std::mem::replace(&mut self.shell.hot, entry) != entry;
        let changed = self.shell.header.motion(column) | self.places.hover(place) | entry;
        self.lit(changed)
    }

    pub fn leave(&mut self) -> Event {
        self.release_fields();
        let hid = (self.extra.as_mut()).is_some_and(|(f, _)| f.leave() != form::Event::None);
        let changed = self.shell.header.leave()
            | self.places.hover(None)
            | self.shell.unhover()
            | self.chrome_leave();
        match self.lit(changed) {
            Event::None if hid => Event::Redraw,
            e => e,
        }
    }

    fn lit(&self, changed: bool) -> Event {
        if changed && self.drawn.1.get() {
            Event::Redraw
        } else {
            Event::None
        }
    }
}
