//! Keys and pointer hover on open menus.

use std::time::Duration;

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use reprisekit::controls::menu::{
    KeyAct, MenuKey, SCROLL_REPEAT, ScrollArrow, cascade_leads, key_act_in,
};

use crate::{
    compositor::State,
    keys,
    startmenu::{KeyStops, step_selection},
};

use super::*;

/// The letters Start took as access keys since it opened, in order: a key that then searches
/// hands them to the launcher ahead of itself, so the whole word typed reaches the search.
#[derive(Debug, Default)]
pub struct StartWord(String);

impl StartWord {
    /// Notes a key Start kept: a letter or digit joins the word, a menu key (an arrow, Enter,
    /// Escape) ends it, and any other key (a modifier) leaves it.
    pub fn kept(&mut self, key: Option<MenuKey>) {
        match key {
            Some(MenuKey::Char(c)) => self.0.push(c),
            Some(_) => self.0.clear(),
            None => {}
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn take(&mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl State {
    fn key_open_submenu(&mut self, depth: usize, row: usize) {
        if !self.submenu_open_for(depth, row) {
            if self.is_tray_menu(depth) {
                crate::tray::menu_hover(self, depth, Some(row));
                self.set_menu_hover(depth, Some(row));
                return;
            }
            self.open_submenu(depth, row);
        }
        self.light_first_row(depth + 1);
    }

    /// Lights the first row of menu `depth` the arrows stop on, as a menu opened from the keyboard
    /// shows.
    pub(crate) fn light_first_row(&mut self, depth: usize) {
        let Some(items) = self.menus.get(depth).map(|m| &m.items) else {
            return;
        };
        let first = step_selection(items, None, 1, KeyStops::of(&self.config.theme));
        self.set_menu_hover(depth, first);
    }

    /// Lights the row a menu the Menu key opened starts on: its bold default (a tray icon's
    /// Status), else its first. A window menu's bold row is what a double click does, so it
    /// starts on its first row, as Alt+Space opens it.
    pub(crate) fn light_default_row(&mut self, depth: usize) {
        let Some(m) = self.menus.get(depth) else {
            return;
        };
        let default = match m.kind {
            MenuKind::Window { .. } => None,
            _ => reprisekit::controls::menu::default_row(&m.items),
        };
        match default {
            Some(row) => self.set_menu_hover(depth, Some(row)),
            None => self.light_first_row(depth),
        }
    }

    pub fn menu_key(&mut self, sym: u32) {
        let Some(depth) = self.menus.len().checked_sub(1) else {
            return;
        };
        self.schedule_menu_hover(None);
        self.enter_menu_keys();
        if sym == crate::keys::KEY_Menu
            && let Some((row, at)) = self.lit_row_centre(depth)
            && self.open_row_menu(depth, row, at)
            && self.menus.len() > depth + 1
        {
            self.light_first_row(depth + 1);
            return;
        }
        if let Some(row) = self.menus[depth].hovered
            && self.start_row_key(depth, row, sym)
        {
            return;
        }
        let ch = smithay::input::keyboard::Keysym::new(sym)
            .key_char()
            .map(String::from);
        let Some(key) = MenuKey::from_keysym(sym, ch.as_deref()) else {
            return;
        };
        let menu = &self.menus[depth];
        let stops = KeyStops::of(&self.config.theme);
        let act = key_act_in(&menu.items, &menu.layout, menu.hovered, key, stops);
        self.apply_menu_key(depth, act);
    }

    /// Whether `sym`, pressed with Alt, Ctrl and Super up and no drag while Classic or Blue Start
    /// is on top, searches: a letter or digit no row there takes as its access key, or a dead or
    /// Compose key. Under a submenu or Blue flyout opened by hover with no lit row, a letter its
    /// parent menu or the Blue panel takes stays with them.
    pub fn start_key_searches(&self, sym: u32) -> bool {
        let held = (self.seat.get_keyboard()).is_some_and(|k| {
            let m = k.modifier_state();
            m.alt || m.ctrl || m.logo
        });
        let dragging = self.drag_running() || self.own_menu_drag();
        let depth = self.menus.len().checked_sub(1);
        if held || dragging || !self.start_on_top() {
            return false;
        }
        if (keys::KEY_dead_grave..=keys::KEY_dead_longsolidusoverlay).contains(&sym)
            || sym == keys::KEY_Multi_key
        {
            return true;
        }
        let ch = keys::key_char(sym).map(String::from);
        let Some(key @ MenuKey::Char(c)) = MenuKey::from_keysym(sym, ch.as_deref()) else {
            return false;
        };
        let panel_takes = (self.start_panel.as_ref()).is_some_and(|v| v.model.takes_letter(c));
        let Some(depth) = depth else {
            return !panel_takes;
        };
        let stops = KeyStops::of(&self.config.theme);
        let takes = |d: usize| {
            let m = &self.menus[d];
            !matches!(
                key_act_in(&m.items, &m.layout, m.hovered, key, stops),
                KeyAct::Nothing
            )
        };
        let parent_takes = match depth {
            0 => self.menus[0].from == MenuFrom::StartPanel && panel_takes,
            d => takes(d - 1),
        };
        let hover_opened = self.menus[depth].hovered.is_none();
        !takes(depth) && !(hover_opened && parent_takes)
    }

    /// Closes Start and opens the launcher for a key [`Self::start_key_searches`] picked, with the
    /// letters Start took before it ([`StartWord`]) in the field. The key then takes the
    /// launcher's own route, the input method's grab included.
    pub fn search_from_start(&mut self) {
        let word = self.key_input.start_word.take();
        self.close_menu();
        self.close_start_panel();
        if self.launcher.is_none() {
            self.toggle_launcher();
        }
        if !word.is_empty() {
            self.launcher_paste(&word);
        }
        // The input method serves the field before the key is routed, so it hears this one.
        self.ime_field_sync();
    }

    /// Notes `sym`, a key Start kept rather than searched with, in [`StartWord`]. A key with Alt,
    /// Ctrl or Super held, or one a menu outside Start's lists took (a row's menu), ends the word.
    pub fn start_key_kept(&mut self, sym: u32) {
        let held = (self.seat.get_keyboard()).is_some_and(|k| {
            let m = k.modifier_state();
            m.alt || m.ctrl || m.logo
        });
        let ch = keys::key_char(sym).map(String::from);
        let key = match held || !self.start_on_top() {
            true => Some(MenuKey::Escape),
            false => MenuKey::from_keysym(sym, ch.as_deref()),
        };
        self.key_input.start_word.kept(key);
    }

    /// Whether the keys reach Start's own rows: the top menu lists them, or no menu is open over
    /// the Blue panel.
    fn start_on_top(&self) -> bool {
        match self.menus.len().checked_sub(1) {
            Some(d) => self.lists_start(d),
            None => self.blue_start_panel(),
        }
    }

    /// Whether menu `depth` lists Start's own rows: in Classic the Start menu, Programs and its
    /// folders, Documents or Control Panel; in Blue All Programs and its folders or Recent Items.
    fn lists_start(&self, depth: usize) -> bool {
        let root = self.menus.first().is_some_and(|m| match m.from {
            MenuFrom::Bar => {
                self.start_panel.is_none()
                    && self.bars.iter().any(|b| b.start_pressed)
                    && matches!(m.kind, MenuKind::Entries(_))
            }
            MenuFrom::StartPanel => {
                self.blue_start_panel()
                    && matches!(m.kind, MenuKind::Groups { .. } | MenuKind::Documents { .. })
            }
            MenuFrom::Elsewhere => false,
        });
        let listing = self.menus.get(depth).is_some_and(|m| {
            matches!(
                m.kind,
                MenuKind::Entries(_)
                    | MenuKind::Groups { .. }
                    | MenuKind::Programs(_)
                    | MenuKind::Documents { .. }
            )
        });
        root && listing
    }

    fn blue_start_panel(&self) -> bool {
        (self.start_panel.as_ref())
            .is_some_and(|v| v.model.shape == reprisekit::startpanel::Shape::Blue)
    }

    /// Menu `depth`'s lit row and the middle of it on screen, where the Menu key opens its menu.
    fn lit_row_centre(&self, depth: usize) -> Option<(usize, (i32, i32))> {
        let m = self.menus.get(depth)?;
        let row = m.hovered?;
        let r = m.layout.rows.get(row)?;
        let (x, y) = (m.x + m.shift.0 + r.x, m.y + m.shift.1 + r.y);
        Some((row, (x + r.width / 2, y + r.height / 2)))
    }

    fn apply_menu_key(&mut self, depth: usize, act: KeyAct) {
        match act {
            KeyAct::Nothing => {}
            KeyAct::Select(row) => self.set_menu_hover(depth, row),
            KeyAct::SelectAnd(row, then) => {
                self.set_menu_hover(depth, Some(row));
                self.apply_menu_key(depth, *then);
            }
            KeyAct::CloseTopmost => self.close_topmost_menu(),
            KeyAct::CloseSubmenu => {
                if depth > 0 {
                    self.close_menus_above(depth - 1);
                } else if self.start_flyout().is_some() {
                    self.close_menu();
                }
            }
            KeyAct::OpenSubmenu(row) => self.key_open_submenu(depth, row),
            KeyAct::Activate(row) => self.menu_activate(depth, row),
        }
    }

    /// The pointer rests on row `idx` of menu `depth`: the row lights and its infotip comes up,
    /// and the menus under it light the rows their open submenus hang off.
    pub fn menu_hover(&mut self, depth: usize, idx: Option<usize>) {
        self.light_cascade_leads(depth);
        if self.is_tray_menu(depth) {
            crate::tray::menu_hover(self, depth, idx);
            self.set_menu_hover(depth, idx);
            crate::tooltip::hover_menu(self, depth, idx);
            return;
        }
        // A rename box keeps its menu and the menus under it open until it is saved or dropped.
        if let Some(i) = idx.filter(|_| self.start_renaming().is_none()) {
            let pending = if self.row_opens_submenu(depth, i) {
                (!self.submenu_open_for(depth, i)).then_some(MenuPending::Open { depth, row: i })
            } else {
                // A recent file's menu hangs off its row, which keeps it open.
                (self.menus.len() > depth + 1 && !self.submenu_open_for(depth, i))
                    .then_some(MenuPending::CloseAbove { depth })
            };
            self.schedule_menu_hover(pending);
        } else if idx.is_none()
            && matches!(self.menu_pending, Some(MenuPending::CloseAbove { depth: c }) if c < depth)
        {
            // Resting on a submenu's frame keeps it open, as its lead row is lit again.
            self.schedule_menu_hover(None);
        }
        self.set_menu_hover(depth, idx);
        crate::tooltip::hover_menu(self, depth, idx);
    }

    pub(super) fn schedule_menu_hover(&mut self, pending: Option<MenuPending>) {
        if self.menu_pending == pending {
            return;
        }
        self.menu_pending = pending;
        if let Some(t) = self.menu_timer.take() {
            self.handle.remove(t);
        }
        if pending.is_none() {
            return;
        }
        let ms = self.config.theme.metrics.menu_hover_ms.max(1) as u64;
        let token = self.handle.insert_source(
            Timer::from_duration(Duration::from_millis(ms)),
            |_, _, state| {
                state.menu_timer = None;
                state.menu_hover_fired();
                TimeoutAction::Drop
            },
        );
        match token {
            Ok(t) => self.menu_timer = Some(t),
            Err(e) => log::warn!("menu hover timer: {}", e.error),
        }
    }

    fn menu_hover_fired(&mut self) {
        match self.menu_pending.take() {
            Some(MenuPending::Open { depth, row }) => {
                let still = self
                    .menus
                    .get(depth)
                    .is_some_and(|m| m.hovered == Some(row));
                if still && !self.submenu_open_for(depth, row) {
                    self.open_submenu(depth, row);
                }
            }
            Some(MenuPending::CloseAbove { depth }) => self.close_menus_above(depth),
            None => {}
        }
    }

    /// The pointer left the menus: only the rows open submenus hang off stay lit, except those
    /// whose submenus a pending close is about to shut.
    pub fn clear_menu_hover(&mut self) {
        let top = self.menus.len().saturating_sub(1);
        let kept = match self.menu_pending {
            Some(MenuPending::CloseAbove { depth }) => depth,
            _ => top,
        };
        let mut lit = vec![None; self.menus.len()];
        for (depth, row) in cascade_leads(&self.menu_leads(), kept) {
            lit[depth] = Some(row);
        }
        for (depth, row) in lit.into_iter().enumerate() {
            self.set_menu_hover(depth, row);
        }
    }

    /// The row each menu's submenu hangs off ([`cascade_leads`]).
    fn menu_leads(&self) -> Vec<Option<usize>> {
        self.menus.iter().skip(1).map(|m| m.parent_row).collect()
    }

    fn light_cascade_leads(&mut self, depth: usize) {
        for (under, row) in cascade_leads(&self.menu_leads(), depth) {
            self.set_menu_hover(under, Some(row));
        }
    }

    /// Lights row `idx` of menu `depth`. A tip shows only for the pointer (`menu_hover`), so a
    /// move here takes down the menu's tip.
    pub(crate) fn set_menu_hover(&mut self, depth: usize, idx: Option<usize>) {
        let changed = match self.menus.get_mut(depth) {
            Some(m) if m.hovered != idx => {
                m.hovered = idx;
                if let Some(i) = idx {
                    m.layout.scroll_to_show(i);
                }
                true
            }
            _ => false,
        };
        if changed {
            self.redraw_menu(depth);
            crate::tooltip::hover_menu(self, depth, None);
        }
    }

    fn menu_arrow_at(&self, depth: usize, x: f64, y: f64) -> Option<ScrollArrow> {
        let m = self.menus.get(depth)?;
        m.layout
            .arrow_at(x as i32 - m.x - m.shift.0, y as i32 - m.y - m.shift.1)
    }

    /// Scrolls menu `depth` `rows` rows, closing the menus it had open; true when it moved. A
    /// menu under a rename box stays put.
    fn scroll_menu(&mut self, depth: usize, rows: i32) -> bool {
        if self.start_renaming().is_some_and(|d| d > depth) {
            return false;
        }
        let Some(m) = self.menus.get_mut(depth) else {
            return false;
        };
        if !m.layout.scroll_by(rows) {
            return false;
        }
        self.close_menus_above(depth);
        self.redraw_menu(depth);
        true
    }

    /// The pointer at (x, y) over menu `depth`: resting on a scroll arrow scrolls the menu a row
    /// at once and every [`SCROLL_REPEAT`] while it stays there.
    pub fn menu_arrow_hover(&mut self, depth: usize, x: f64, y: f64) {
        let on = self.menu_arrow_at(depth, x, y).map(|a| (depth, a));
        if on == self.menu_scrolling {
            return;
        }
        self.menu_scrolling = on;
        if let Some(t) = self.menu_scroll_timer.take() {
            self.handle.remove(t);
        }
        let Some((depth, arrow)) = on else {
            return;
        };
        if !self.scroll_menu(depth, arrow_step(arrow)) {
            return;
        }
        let token =
            self.handle
                .insert_source(Timer::from_duration(SCROLL_REPEAT), move |_, _, state| {
                    let p = state.pointer_location();
                    let still = state.menu_scrolling == Some((depth, arrow))
                        && state.menu_arrow_at(depth, p.x, p.y) == Some(arrow);
                    if still && state.scroll_menu(depth, arrow_step(arrow)) {
                        return TimeoutAction::ToDuration(SCROLL_REPEAT);
                    }
                    state.menu_scrolling = None;
                    state.menu_scroll_timer = None;
                    TimeoutAction::Drop
                });
        match token {
            Ok(t) => self.menu_scroll_timer = Some(t),
            Err(e) => log::warn!("menu scroll timer: {}", e.error),
        }
    }

    /// The wheel turned over menu `depth` (`v120` notches, `travel` px): a menu that scrolls
    /// takes it, and the row under the pointer lights. True when the menu scrolls at all.
    pub fn menu_wheel(&mut self, depth: usize, v120: i32, travel: f64) -> bool {
        if !self
            .menus
            .get(depth)
            .is_some_and(|m| m.layout.scroll.is_some())
        {
            return false;
        }
        let rows = self.panels.wheel.lines(v120, travel);
        if rows != 0 && self.scroll_menu(depth, rows) {
            let p = self.pointer_location();
            let row = self.menu_row_at(depth, p.x, p.y);
            self.menu_hover(depth, row);
        }
        true
    }

    pub fn menu_row_at(&self, depth: usize, x: f64, y: f64) -> Option<usize> {
        let m = self.menus.get(depth)?;
        m.layout
            .hit(x as i32 - m.x - m.shift.0, y as i32 - m.y - m.shift.1)
    }
}

fn arrow_step(arrow: ScrollArrow) -> i32 {
    match arrow {
        ScrollArrow::Up => -1,
        ScrollArrow::Down => 1,
    }
}
