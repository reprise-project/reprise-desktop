//! The toolbar and tab strip over the grid: over the frame's glass in a look that has it, plain
//! bars otherwise. A window with its tabs in the caption has no strip; its toolbar leads with
//! the new-tab split button. The pointer on them, the new-tab menu and the grid's menu.

use repriseapp::ctxmenu::{self, Popup, Step};
use repriseapp::{BTN_LEFT, BTN_RIGHT, Ctx, KeyInput, PointerInput, Reply};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::rebar;
use reprisekit::controls::tabstrip::{self, DocHit, DocLayout, Drag, TabStrip};
use reprisekit::controls::termgrid;
use reprisekit::controls::toolbar::{self, Item, Part, ToolBar};
use reprisekit::look::{self, Paint};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::theme::Theme;
use reprisekit::{kit_tr, tr};

use crate::Terminal;
use crate::newtab::{self, Choice};
use crate::pointer::TipOn;
use crate::{cwd, links, sshhosts};

pub const NEW: &str = "new";
pub const COPY: &str = "copy";
pub const PASTE: &str = "paste";
pub const FIND: &str = "find";
pub const SETTINGS: &str = "settings";
pub const SELECT_ALL: &str = "select-all";

pub const BTN_MIDDLE: u32 = 0x112;
/// How far a held tab moves before it is dragged, logical px.
const DRAG_PX: i32 = 4;
/// The terminal background between the chrome and the first row, logical px.
pub const GRID_GAP: i32 = 4;

pub struct Chrome {
    pub bar: ToolBar,
    pub press: Option<Press>,
    /// The new-tab menu or the grid's menu, open.
    pub menu: Option<Popup<Pick>>,
    /// The chrome is drawn again next frame.
    pub dirty: bool,
    /// The theme, active and maximized state the chrome was last drawn in (`Theme`'s
    /// equality leaves both states out).
    pub drawn: Option<(Theme, bool, bool)>,
    /// The size the toolbar's icons were fetched at ([`toolbar::big_icon`]); 0 before the first.
    pub icon_px: i32,
}

impl Chrome {
    pub fn new() -> Chrome {
        Chrome {
            bar: ToolBar {
                items: Vec::new(),
                hot: None,
                pressed: None,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            },
            press: None,
            menu: None,
            dirty: true,
            drawn: None,
            icon_px: 0,
        }
    }
}

/// What a row of [`Chrome::menu`] does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Tab(Choice),
    /// Open this link.
    Open(links::Target),
    /// Put this URI on the clipboard.
    Copy(String),
    /// Do what the toolbar button or grid menu row with this id does.
    Act(&'static str),
}

/// What a left press is holding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// A tab, `grab` px right of its left edge, pressed at `x`.
    Tab {
        tab: usize,
        x: i32,
        grab: i32,
    },
    Close(usize),
    Add,
    Arrow,
    Button(usize),
}

pub struct Layout {
    pub toolbar: Rect,
    /// The buttons that fit, Settings pinned to the right end unless some fold into a ».
    pub fit: toolbar::Fit,
    pub strip: DocLayout,
    /// The cells, [`GRID_GAP`] under the band.
    pub grid: Rect,
    /// The scrollback bar, from the band down the right edge.
    pub bar: Rect,
    /// The terminal background between the band and the grid.
    pub gap: Rect,
    /// The chrome's height: the toolbar and the strip.
    pub band: i32,
}

/// The key that does what toolbar button `id` does.
fn button_key(id: &str) -> Option<&'static str> {
    Some(match id {
        NEW => "Ctrl+Shift+T",
        COPY => "Ctrl+Shift+C",
        PASTE => "Ctrl+Shift+V",
        FIND => "Ctrl+Shift+F",
        SETTINGS => "Ctrl+Shift+,",
        _ => return None,
    })
}

/// Copy, Paste and Find, then Settings (laid out at the right edge); with the tabs in the
/// caption, New Tab and its menu first.
pub fn toolbar_items(ctx: &mut Ctx, caption: bool) -> Vec<Item> {
    let px = toolbar::big_icon(ctx.theme.text);
    let mut icon =
        |icons: &[&str]| (ctx.icons.rank(icons).into_iter()).find_map(|n| ctx.icons.get(n, px));
    let new = Item::DropButton {
        id: NEW,
        icon: icon(&["tab-new", "list-add"]),
        label: Some(tr!("new-tab")),
        enabled: true,
    };
    let mut button = |id, label: &str, icons: &[&str]| Item::Button {
        id,
        icon: icon(icons),
        label: Some(label.into()),
        enabled: true,
    };
    let lead = match caption {
        true => vec![new, Item::Separator],
        false => Vec::new(),
    };
    lead.into_iter()
        .chain([
            button(COPY, &tr!("copy"), &["edit-copy"]),
            button(PASTE, &tr!("paste"), &["edit-paste"]),
            button(FIND, &tr!("find"), &["edit-find", "system-search"]),
            button(
                SETTINGS,
                &tr!("settings"),
                &["preferences-system", "preferences-other"],
            ),
        ])
        .collect()
}

pub fn on_glass(ctx: &Ctx) -> bool {
    look::client_glass(&ctx.theme, true).is_some()
}

/// The toolbar's and the strip's heights; no strip with the tabs in the caption.
fn heights(theme: &Theme, caption: bool) -> (i32, i32) {
    (
        toolbar::height(true, &theme.controls()),
        if caption {
            0
        } else {
            tabstrip::doc_height(theme.text)
        },
    )
}

/// The client height the chrome takes in `theme`.
pub fn band_height(theme: &Theme, caption: bool) -> i32 {
    let (tb, st) = heights(theme, caption);
    tb + st
}

/// Where the first row starts: the chrome's height and the gap under it.
pub fn grid_top(theme: &Theme, caption: bool) -> i32 {
    band_height(theme, caption) + GRID_GAP
}

/// The client under the chrome: the cells under the gap, and the scrollback bar beside them.
fn below(ctx: &Ctx, caption: bool) -> (Rect, Rect) {
    let band = band_height(&ctx.theme, caption);
    let (w, h) = ctx.size;
    let area = Rect::new(0, band, w, (h - band).max(0));
    let (cells, bar) = termgrid::split(area, ctx.theme.controls().scroll);
    let gap = GRID_GAP.min(cells.height);
    let grid = Rect::new(cells.x, cells.y + gap, cells.width, cells.height - gap);
    (grid, bar)
}

/// Where the cells go: the client under the chrome and the gap, left of the scrollback bar.
pub fn grid_rect(ctx: &Ctx, caption: bool) -> Rect {
    below(ctx, caption).0
}

pub fn bar_rect(ctx: &Ctx, caption: bool) -> Rect {
    below(ctx, caption).1
}

pub fn layout(bar: &ToolBar, strip: &TabStrip, caption: bool, ctx: &Ctx) -> Layout {
    let (tb, st) = heights(&ctx.theme, caption);
    let w = ctx.size.0;
    let px = ctx.theme.fonts.size_px;
    let toolbar = Rect::new(0, 0, w, tb);
    let buttons = toolbar::layout(bar, &ctx.text, px, toolbar, &ctx.theme.controls());
    let mut fit = toolbar::Fit::new(bar, buttons, toolbar);
    let lead = fit.rects.first().map_or(0, |r| r.x);
    if fit.more.is_none()
        && let Some(last) = fit.rects.last_mut()
    {
        last.x = (toolbar.right() - lead - last.width).max(last.x);
    }
    let area = Rect::new(0, tb, w, st);
    let (grid, bar) = below(ctx, caption);
    Layout {
        toolbar,
        fit,
        strip: tabstrip::doc_layout(&ctx.text, px, strip, area, ctx.theme.text),
        grid,
        bar,
        gap: Rect::new(0, tb + st, grid.width, grid.y - tb - st),
        band: tb + st,
    }
}

impl Terminal {
    pub(crate) fn chrome_layout(&self, ctx: &Ctx) -> Layout {
        layout(&self.w.chrome.bar, &self.w.tabs.strip, self.w.caption, ctx)
    }

    /// The toolbar, then the strip under it, each in its look's own way.
    pub(crate) fn draw_chrome(&self, c: &mut Canvas, ctx: &Ctx, lay: &Layout) {
        let px = ctx.theme.fonts.size_px;
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        let bar = &self.w.chrome.bar;
        let ink = on_glass(ctx)
            .then(|| look::ink_on_glass(&ctx.theme))
            .flatten();
        let strip = lay.strip.area;
        match ink {
            Some(ink) => {
                c.clear_rect(Rect::new(0, 0, lay.toolbar.width, lay.band));
                let (r, rects) = (lay.toolbar, &lay.fit.rects);
                toolbar::draw_over_glass(c, &ctx.text, &paint, bar, r, rects, ink, px);
                look::glow_on_glass(c, &ctx.theme, r);
                toolbar::draw_glass_separators(c, &paint, bar, rects);
                if let Some(more) = lay.fit.more {
                    toolbar::draw_more(c, &paint, bar, more, bar.more_held, Some(ink));
                }
            }
            None => {
                // A style's toolbar leaves its background to the rebar behind it.
                let band = rebar::Rebar {
                    bands: vec![rebar::Band {
                        height: lay.toolbar.height,
                    }],
                };
                rebar::draw(c, &paint, &band, lay.toolbar);
                let held = bar.more_held;
                toolbar::draw_fit(
                    c,
                    &ctx.text,
                    &paint,
                    bar,
                    lay.toolbar,
                    &lay.fit,
                    held,
                    None,
                    px,
                );
                c.fill_rect(strip, paint.cs.button_face);
            }
        }
        if !self.w.caption {
            let tabs = &self.w.tabs.strip;
            tabstrip::doc_draw(c, &ctx.text, &paint, tabs, &lay.strip, ink.is_some(), px);
        }
    }

    pub(crate) fn chrome_pointer(&mut self, p: PointerInput, ctx: &mut Ctx) -> Reply {
        let lay = self.chrome_layout(ctx);
        if self.w.chrome.menu.is_some() {
            return self.menu_pointer(p, ctx);
        }
        let strip_hit = |x, y| match lay.strip.area.contains(x, y) {
            true => tabstrip::doc_hit(&lay.strip, x, y),
            false => DocHit::Empty,
        };
        match p {
            PointerInput::Motion { x, y } => {
                if let Some(Press::Tab { tab, x: x0, grab }) = self.w.chrome.press {
                    if self.w.tabs.strip.dragging.is_none() && (x - x0).abs() >= DRAG_PX {
                        self.w.tabs.strip.dragging = Some(Drag { tab, grab, x });
                    }
                    if self.w.tabs.strip.dragging.is_some() {
                        self.w.tabs.drag_to(&lay.strip, x);
                        return self.chrome_changed();
                    }
                    return Reply::none();
                }
                let on = lay.fit.hit(&self.w.chrome.bar, x, y);
                let (hot, more) = (
                    on.and_then(toolbar::Hit::item),
                    on == Some(toolbar::Hit::More),
                );
                let bar = &mut self.w.chrome.bar;
                let relit = std::mem::replace(&mut bar.more_hot, more) != more;
                let lit = std::mem::replace(&mut bar.hot, hot) != hot || relit;
                if self.w.tabs.strip.doc_hover(strip_hit(x, y)) || lit {
                    return self.chrome_changed();
                }
                Reply::none()
            }
            PointerInput::Press { x, y, button, .. } => {
                let hit = strip_hit(x, y);
                if let Some((r, part)) = self.new_button_at(&lay, x, y, ctx)
                    && (button == BTN_RIGHT || (button == BTN_LEFT && part == Part::Drop))
                {
                    self.open_menu((r.x, r.bottom()), ctx, false);
                    return Reply::redraw();
                }
                if let Some(more) = lay.fit.more.filter(|m| m.contains(x, y))
                    && button == BTN_LEFT
                {
                    self.open_more(&lay.fit, more, ctx);
                    return self.chrome_changed();
                }
                match (button, hit) {
                    (BTN_MIDDLE, DocHit::Tab(i) | DocHit::Close(i)) => self.ask_close(i, ctx),
                    (BTN_RIGHT, DocHit::Add) | (BTN_LEFT, DocHit::Menu) => {
                        self.open_menu((lay.strip.menu.x, lay.strip.menu.bottom()), ctx, false);
                        Reply::redraw()
                    }
                    (BTN_LEFT, _) => self.left_press(x, y, hit, &lay),
                    _ => Reply::none(),
                }
            }
            PointerInput::Release { x, y, button, .. } if button == BTN_LEFT => {
                let Some(press) = self.chrome_let_go() else {
                    return Reply::none();
                };
                let changed = self.chrome_changed();
                match press {
                    Press::Close(i) if strip_hit(x, y) == DocHit::Close(i) => {
                        self.ask_close(i, ctx)
                    }
                    Press::Add if strip_hit(x, y) == DocHit::Add => self.new_tab(&Choice::Shell),
                    Press::Button(i)
                        if toolbar::hit(&self.w.chrome.bar, &lay.fit.rects, x, y) == Some(i) =>
                    {
                        changed.and(self.button(i))
                    }
                    _ => changed,
                }
            }
            PointerInput::Leave if self.w.chrome.press.is_none() => {
                self.w.chrome.bar.hot = None;
                self.w.chrome.bar.more_hot = false;
                self.w.tabs.strip.doc_hover(DocHit::Empty);
                self.chrome_changed()
            }
            _ => Reply::none(),
        }
    }

    fn left_press(&mut self, x: i32, y: i32, hit: DocHit, lay: &Layout) -> Reply {
        if let Some(i) = toolbar::hit(&self.w.chrome.bar, &lay.fit.rects, x, y) {
            self.w.chrome.bar.pressed = Some(i);
            self.w.chrome.press = Some(Press::Button(i));
            return self.chrome_changed();
        }
        let strip = &mut self.w.tabs.strip;
        match hit {
            DocHit::Close(i) => {
                strip.press(DocHit::Close(i));
                self.w.chrome.press = Some(Press::Close(i));
                self.chrome_changed()
            }
            DocHit::Add => {
                strip.press(DocHit::Add);
                self.w.chrome.press = Some(Press::Add);
                self.chrome_changed()
            }
            DocHit::Tab(i) => {
                let grab = x - lay.strip.tabs[i].x;
                self.w.chrome.press = Some(Press::Tab { tab: i, x, grab });
                if i == self.w.tabs.strip.open {
                    return self.chrome_changed();
                }
                self.w.tabs.select(i);
                self.switched()
            }
            DocHit::Back | DocHit::Forward => {
                strip.press_arrow(&lay.strip, hit == DocHit::Forward);
                self.w.chrome.press = Some(Press::Arrow);
                self.chrome_changed()
            }
            DocHit::Menu | DocHit::Empty => Reply::none(),
        }
    }

    /// What a tip would name at `(x, y)` off the grid: a toolbar button, the strip's + or the
    /// new-tab menu's arrow. None while a press is held.
    pub(crate) fn tip_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<TipOn> {
        if self.w.chrome.press.is_some() {
            return None;
        }
        let lay = self.chrome_layout(ctx);
        if let Some((_, Part::Drop)) = self.new_button_at(&lay, x, y, ctx) {
            return Some(TipOn::Menu);
        }
        if let Some(i) = toolbar::hit(&self.w.chrome.bar, &lay.fit.rects, x, y) {
            return Some(TipOn::Button(i));
        }
        match lay.strip.area.contains(x, y) {
            true => match tabstrip::doc_hit(&lay.strip, x, y) {
                DocHit::Add => Some(TipOn::Add),
                DocHit::Menu => Some(TipOn::Menu),
                _ => None,
            },
            false => None,
        }
    }

    /// The tip of `on`: its name, and its key when it has one.
    pub(crate) fn button_tip(&self, on: TipOn) -> Option<String> {
        let (name, key) = match on {
            TipOn::Link(_) => return None,
            TipOn::Add => (kit_tr!("tabstrip-new-tab"), Some("Ctrl+Shift+T")),
            TipOn::Menu => (kit_tr!("tabstrip-new-tab-menu"), Some("Ctrl+Shift+Space")),
            TipOn::Button(i) => match self.w.chrome.bar.items.get(i)? {
                Item::Button { id, label, .. } | Item::DropButton { id, label, .. } => {
                    (label.clone()?, button_key(id))
                }
                _ => return None,
            },
        };
        let key = key.map(reprisekit::keycap::shown_chord);
        Some(repriseapp::menutools::tip_text(&name, key.as_deref()))
    }

    /// The new-tab split button's rect and half under `(x, y)`, when that is where it is.
    fn new_button_at(&self, lay: &Layout, x: i32, y: i32, ctx: &Ctx) -> Option<(Rect, Part)> {
        let bar = &self.w.chrome.bar;
        let (i, part) = toolbar::hit_part(bar, &lay.fit.rects, x, y, &ctx.theme.controls())?;
        match bar.items.get(i) {
            Some(Item::DropButton { id: NEW, .. }) => Some((lay.fit.rects[i], part)),
            _ => None,
        }
    }

    fn button(&mut self, i: usize) -> Reply {
        match self.w.chrome.bar.items.get(i) {
            Some(Item::Button { id, .. } | Item::DropButton { id, .. }) => self.act(id),
            _ => Reply::none(),
        }
    }

    fn act(&mut self, id: &str) -> Reply {
        match id {
            NEW => self.new_tab(&Choice::Shell),
            COPY => self.copy(),
            PASTE => self.paste(),
            FIND => self.open_find(),
            SETTINGS => self.open_options(),
            SELECT_ALL => self.select_all(),
            _ => Reply::none(),
        }
    }

    /// Ends a press on the toolbar or the tab strip, a dragged tab left where the drag put it; the
    /// press it ended.
    pub(crate) fn chrome_let_go(&mut self) -> Option<Press> {
        let press = self.w.chrome.press.take()?;
        self.w.tabs.strip.held = None;
        self.w.tabs.strip.dragging = None;
        self.w.chrome.bar.pressed = None;
        Some(press)
    }

    /// A reader's reveal of tab `row` of the strip at (`x`, `y`): it scrolls the tab into view.
    /// True when the strip moved.
    pub(crate) fn reveal_tab(&mut self, x: i32, y: i32, row: usize, ctx: &Ctx) -> bool {
        let caption = self.w.caption;
        if caption || !self.chrome_layout(ctx).strip.area.contains(x, y) {
            return false;
        }
        let bar = &self.w.chrome.bar;
        let moved = (self.w.tabs.strip).reveal(row, |s| layout(bar, s, caption, ctx).strip);
        self.w.chrome.dirty |= moved;
        moved
    }

    pub(crate) fn chrome_changed(&mut self) -> Reply {
        self.w.chrome.dirty = true;
        Reply::redraw()
    }

    /// Open the new-tab menu under its arrow with its first row lit.
    pub(crate) fn open_menu_by_key(&mut self, ctx: &Ctx) -> Reply {
        let lay = self.chrome_layout(ctx);
        let items = &self.w.chrome.bar.items;
        let drop = items
            .iter()
            .position(|i| matches!(i, Item::DropButton { id: NEW, .. }));
        let under = drop.and_then(|i| lay.fit.rects.get(i)).copied();
        let r = under.unwrap_or(lay.strip.menu);
        self.open_menu((r.x, r.bottom()), ctx, true);
        Reply::redraw()
    }

    /// Open the new-tab menu at `at`, the hosts read from `~/.ssh/config` afresh; `by_key` lights
    /// its first row.
    fn open_menu(&mut self, at: (i32, i32), ctx: &Ctx, by_key: bool) {
        let hosts = std::env::var_os("HOME")
            .map(|h| sshhosts::read(&std::path::Path::new(&h).join(".ssh")))
            .unwrap_or_default();
        let (items, choices) = newtab::menu(&self.settings, &hosts);
        let rows = items
            .into_iter()
            .zip(choices.into_iter().map(|c| c.map(Pick::Tab)))
            .collect();
        self.w.chrome.menu = Popup::open(rows, at.0, at.1, ctx, by_key);
        self.w.full = true;
    }

    /// Open the » menu under `more`: a row for each button `fit` folded.
    fn open_more(&mut self, fit: &toolbar::Fit, more: Rect, ctx: &Ctx) {
        let bar = &self.w.chrome.bar;
        let rows = (fit.folded(bar))
            .filter_map(|i| {
                let (Item::Button { id, enabled, .. } | Item::DropButton { id, enabled, .. }) =
                    &bar.items[i]
                else {
                    return None;
                };
                let label = match *id {
                    NEW => tr!("menu-new-tab"),
                    COPY => tr!("menu-copy"),
                    PASTE => tr!("menu-paste"),
                    FIND => tr!("menu-find"),
                    SETTINGS => tr!("menu-settings"),
                    _ => return None,
                };
                Some((ctxmenu::item(&label, *enabled), Some(Pick::Act(id))))
            })
            .collect();
        self.w.chrome.menu = Popup::open(rows, more.x, more.bottom(), ctx, false);
        self.w.chrome.bar.more_held = self.w.chrome.menu.is_some();
        self.w.full = true;
    }

    /// Open the grid's menu by key under the text cursor's cell, or the last row's first cell
    /// while the cursor is hidden or out of view, with its first row lit.
    pub(crate) fn open_grid_menu_by_key(&mut self, ctx: &Ctx) -> Reply {
        let Some(tab) = self.w.tabs.current() else {
            return Reply::none();
        };
        let selected = tab.selection().is_some_and(|s| !s.is_empty());
        let m = self.metrics(self.w.scale);
        let s = self.w.scale.max(1);
        let area = grid_rect(ctx, self.w.caption);
        let (row, col) = match self.w.snap.cursor {
            (row, col, shape) if shape != termgrid::CursorShape::Hidden => (row, col),
            _ => (self.w.snap.rows.saturating_sub(1), 0),
        };
        let at = (
            area.x + col as i32 * m.cell_w / s,
            area.y + (row as i32 + 1) * m.cell_h / s,
        );
        self.open_grid_menu(None, selected, at, ctx, true)
    }

    /// Open the grid's menu at `at`: the rows of the link `uri` first when the press is on one
    /// (Open Link greys for a link a click does not open), then the edit rows, Copy greyed
    /// without a selection; `by_key` lights its first row.
    pub(crate) fn open_grid_menu(
        &mut self,
        uri: Option<String>,
        selected: bool,
        at: (i32, i32),
        ctx: &Ctx,
        by_key: bool,
    ) -> Reply {
        let mut rows = Vec::new();
        if let Some(uri) = uri {
            let target = links::target(&uri, &cwd::hostname());
            rows.push((
                ctxmenu::item(&tr!("link-open"), target.is_some()),
                target.map(Pick::Open),
            ));
            rows.push((
                ctxmenu::item(&tr!("link-copy"), true),
                Some(Pick::Copy(uri)),
            ));
            rows.push((MenuItem::Separator, None));
        }
        let act = |label: String, on: bool, id| (ctxmenu::item(&label, on), Some(Pick::Act(id)));
        rows.extend([
            act(tr!("menu-copy"), selected, COPY),
            act(tr!("menu-paste"), true, PASTE),
            (MenuItem::Separator, None),
            act(tr!("menu-select-all"), true, SELECT_ALL),
            act(tr!("menu-find"), true, FIND),
            (MenuItem::Separator, None),
            act(tr!("menu-new-tab"), true, NEW),
        ]);
        self.w.chrome.menu = Popup::open(rows, at.0, at.1, ctx, by_key);
        self.w.full = true;
        Reply::redraw()
    }

    fn menu_pointer(&mut self, p: PointerInput, ctx: &Ctx) -> Reply {
        let Some(m) = &mut self.w.chrome.menu else {
            return Reply::none();
        };
        let step = match p {
            PointerInput::Motion { x, y } if m.motion(x, y, ctx) => Step::Redraw,
            PointerInput::Press { x, y, .. } => m.press(x, y, ctx),
            _ => Step::None,
        };
        self.menu_step(step)
    }

    pub(crate) fn menu_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Reply {
        let Some(m) = &mut self.w.chrome.menu else {
            return Reply::none();
        };
        let step = m.key(k, ctx);
        self.menu_step(step)
    }

    fn menu_step(&mut self, step: Step<Pick>) -> Reply {
        match step {
            Step::None => Reply::none(),
            Step::Redraw => Reply::redraw(),
            Step::Closed => self.close_menu(),
            Step::Chosen(pick) => {
                let closed = self.close_menu();
                match pick {
                    Some(Pick::Tab(c)) => closed.and(self.new_tab(&c)),
                    Some(Pick::Open(target)) => closed.and(self.open_target(target)),
                    Some(Pick::Copy(uri)) => Reply {
                        copy: Some(uri),
                        ..closed
                    },
                    Some(Pick::Act(id)) => closed.and(self.act(id)),
                    None => closed,
                }
            }
        }
    }

    fn close_menu(&mut self) -> Reply {
        self.w.chrome.menu = None;
        self.w.chrome.bar.more_held = false;
        self.w.chrome.dirty = true;
        self.w.full = true;
        Reply::redraw()
    }

    pub(crate) fn draw_menu(&self, c: &mut Canvas, ctx: &Ctx) {
        if let Some(m) = &self.w.chrome.menu {
            m.draw(c, ctx);
        }
    }
}
