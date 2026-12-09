//! Where the ribbon's rows, tabs, groups and commands sit, logical px. Heights grow with the text;
//! icons keep their 16 and 32 px.

use super::{Command, Group, Icon, Kind, Ribbon, Size, Tab, Target};
use crate::controls::palette::SWATCH;
use crate::metrics::ControlMetrics;
use crate::raster::Rect;
use crate::text::TextRenderer;
use crate::theme::TextUnits;

/// The quick access row, the tab row and the panel under them at 100% text.
pub const QUICK_H: i32 = 24;
pub const TAB_H: i32 = 24;
pub const PANEL_H: i32 = 94;
/// A small command's row; a group holds three.
pub const ROW_H: i32 = 22;
const ROWS: i32 = 3;
/// The panel's edge to a group's, top and bottom; the first group's left and the last's right.
const GROUP_TOP: i32 = 3;
const LEAD: i32 = 4;
/// A group's top to its commands, its sides to theirs, and the label row along its foot.
const CONTENT_TOP: i32 = 2;
const GROUP_PAD: i32 = 4;
pub const LABEL_H: i32 = 16;
/// Between two commands, and between two groups (where the separator runs).
const GAP: i32 = 2;
const GROUP_GAP: i32 = 2;
/// A small command's padding, its icon and the gap to its label; the arrow a menu adds.
const PAD: i32 = 3;
pub const ICON: i32 = 16;
pub const LARGE_ICON: i32 = 32;
const ICON_GAP: i32 = 4;
pub const ARROW_W: i32 = 11;
/// A large command's padding round its label, and its least width.
const LARGE_PAD: i32 = 5;
const LARGE_MIN: i32 = 40;
/// A large split command's button part: the icon and the rows round it.
pub const LARGE_MAIN_H: i32 = 38;
const FOLDED_MIN: i32 = 46;
const CHECK: i32 = 13;
const SWATCH_GAP: i32 = 2;
/// The application button's and a tab's padding round its label, and the gap after each.
const APP_PAD: i32 = 14;
const APP_MIN: i32 = 52;
const TAB_PAD: i32 = 11;
const TAB_GAP: i32 = 2;
/// A tab's top under the tab row's.
pub const TAB_TOP: i32 = 3;
const QUICK_W: i32 = 22;
const QUICK_MENU_W: i32 = 12;

/// One command's parts: its button, a split command's arrow, a swatch grid's cells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub main: Rect,
    pub drop: Option<Rect>,
    pub swatches: Vec<Rect>,
}

impl Slot {
    fn moved(&self, dx: i32, dy: i32) -> Slot {
        Slot {
            main: shift(self.main, dx, dy),
            drop: self.drop.map(|r| shift(r, dx, dy)),
            swatches: self.swatches.iter().map(|&r| shift(r, dx, dy)).collect(),
        }
    }
}

/// A group: all of it, its label row, and its commands' slots, or none when folded into one
/// button over `bounds`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupLayout {
    pub bounds: Rect,
    pub label: Rect,
    pub folded: bool,
    pub slots: Vec<Slot>,
}

impl GroupLayout {
    pub fn moved(&self, dx: i32, dy: i32) -> GroupLayout {
        GroupLayout {
            bounds: shift(self.bounds, dx, dy),
            label: shift(self.label, dx, dy),
            folded: self.folded,
            slots: self.slots.iter().map(|s| s.moved(dx, dy)).collect(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub bounds: Rect,
    pub quick_row: Rect,
    pub quick: Vec<Rect>,
    pub tab_row: Rect,
    pub app: Rect,
    pub tabs: Vec<Rect>,
    /// The current tab's panel; none while minimized, or when some tab's groups do not fit even
    /// folded, which lays the ribbon out as minimized.
    pub panel: Option<Rect>,
    pub groups: Vec<GroupLayout>,
    /// Every tab's groups fit the width, folded where they must; without room there is no panel
    /// to minimize.
    pub fits: bool,
}

fn shift(r: Rect, dx: i32, dy: i32) -> Rect {
    Rect::new(r.x + dx, r.y + dy, r.width, r.height)
}

pub fn panel_h(cm: &ControlMetrics) -> i32 {
    cm.text.len(PANEL_H)
}

fn menu_arrow(c: &Command) -> bool {
    matches!(c.kind, Kind::Menu(_))
}

/// A small command's (button, arrow) widths in a column.
fn small_width(c: &Command, text: &TextRenderer, px: u32, u: TextUnits) -> (i32, i32) {
    let label = text.measure(&c.label, false, px);
    let icon = match c.icon {
        Icon::None => 0,
        _ => ICON + u.len(ICON_GAP),
    };
    let arrow = u.len(ARROW_W);
    let main = match (c.size, &c.kind) {
        (_, Kind::Check(_)) => u.len(PAD) + CHECK + u.len(ICON_GAP) + label + u.len(PAD),
        (Size::Bare, _) => u.len(PAD) + ICON + u.len(PAD),
        _ => u.len(PAD) + icon + label + u.len(PAD),
    };
    match &c.kind {
        Kind::Menu(_) => (main + arrow, 0),
        Kind::Split(_) => (main, arrow),
        _ => (main, 0),
    }
}

fn large_width(label: &str, text: &TextRenderer, px: u32, u: TextUnits, least: i32) -> i32 {
    (text.measure(label, false, px) + 2 * u.len(LARGE_PAD)).max(u.len(least))
}

/// `g` laid out with its top-left at (`x`, `y`), every command shown, `h` tall.
fn group_at(
    g: &Group,
    (x, y): (i32, i32),
    h: i32,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
) -> GroupLayout {
    let row_h = u.len(ROW_H);
    let top = y + u.len(CONTENT_TOP);
    let content_h = ROWS * row_h;
    let gap = u.len(GAP);
    let mut slots = vec![Slot::default(); g.commands.len()];
    let mut at = x + u.len(GROUP_PAD);
    let mut column: Vec<usize> = Vec::new();
    let flush = |column: &mut Vec<usize>, slots: &mut Vec<Slot>, at: &mut i32| {
        if column.is_empty() {
            return;
        }
        let mut widest = 0;
        for (row, &i) in column.iter().enumerate() {
            let (main, drop) = small_width(&g.commands[i], text, px, u);
            let ry = top + row as i32 * row_h;
            slots[i].main = Rect::new(*at, ry, main, row_h);
            slots[i].drop = (drop > 0).then(|| Rect::new(*at + main, ry, drop, row_h));
            widest = widest.max(main + drop);
        }
        *at += widest + gap;
        column.clear();
    };
    for (i, c) in g.commands.iter().enumerate() {
        match (&c.kind, c.size) {
            (Kind::Swatches { colors, cols }, _) => {
                flush(&mut column, &mut slots, &mut at);
                let cols = (*cols).max(1) as i32;
                let rows = (colors.len() as i32 + cols - 1) / cols;
                let pitch = SWATCH + SWATCH_GAP;
                let gy = top + (content_h - rows * pitch + SWATCH_GAP) / 2;
                let cells = (0..colors.len() as i32)
                    .map(|k| {
                        Rect::new(at + k % cols * pitch, gy + k / cols * pitch, SWATCH, SWATCH)
                    })
                    .collect();
                let w = cols * pitch - SWATCH_GAP;
                slots[i] = Slot {
                    main: Rect::new(at, top, w, content_h),
                    drop: None,
                    swatches: cells,
                };
                at += w + gap;
            }
            (_, Size::Large) => {
                flush(&mut column, &mut slots, &mut at);
                let w = large_width(&c.label, text, px, u, LARGE_MIN);
                let main_h = u.len(LARGE_MAIN_H);
                slots[i] = match c.kind {
                    Kind::Split(_) => Slot {
                        main: Rect::new(at, top, w, main_h),
                        drop: Some(Rect::new(at, top + main_h, w, content_h - main_h)),
                        swatches: Vec::new(),
                    },
                    _ => Slot {
                        main: Rect::new(at, top, w, content_h),
                        ..Slot::default()
                    },
                };
                at += w + gap;
            }
            _ => {
                column.push(i);
                if column.len() == ROWS as usize {
                    flush(&mut column, &mut slots, &mut at);
                }
            }
        }
    }
    flush(&mut column, &mut slots, &mut at);
    let pad = u.len(GROUP_PAD);
    let content_w = (at - gap - x - pad).max(0);
    let label_w = text.measure(&g.label, false, px) + 2 * pad;
    let width = (content_w + 2 * pad).max(label_w);
    let centre = (width - 2 * pad - content_w) / 2;
    let bounds = Rect::new(x, y, width, h);
    let label_h = u.len(LABEL_H);
    GroupLayout {
        bounds,
        label: Rect::new(x, bounds.bottom() - label_h, width, label_h),
        folded: false,
        slots: slots.iter().map(|s| s.moved(centre, 0)).collect(),
    }
}

fn group_h(u: TextUnits) -> i32 {
    u.len(PANEL_H) - 2 * u.len(GROUP_TOP)
}

fn folded_at(
    g: &Group,
    (x, y): (i32, i32),
    h: i32,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
) -> GroupLayout {
    let w = large_width(&g.label, text, px, u, FOLDED_MIN);
    GroupLayout {
        bounds: Rect::new(x, y, w, h),
        label: Rect::default(),
        folded: true,
        slots: Vec::new(),
    }
}

/// `tab`'s groups across a panel `width` wide from its corner, the rightmost folded first while
/// they do not fit; none when they do not fit all folded.
pub fn groups(
    tab: &Tab,
    width: i32,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
) -> Option<Vec<GroupLayout>> {
    let u = cm.text;
    let (lead, top, h, between) = (u.len(LEAD), u.len(GROUP_TOP), group_h(u), u.len(GROUP_GAP));
    let full: Vec<i32> = (tab.groups.iter())
        .map(|g| group_at(g, (0, 0), h, text, px, u).bounds.width)
        .collect();
    let narrow: Vec<i32> = (tab.groups.iter())
        .map(|g| folded_at(g, (0, 0), h, text, px, u).bounds.width)
        .collect();
    let n = full.len();
    let room = width - 2 * lead;
    let need = |folded: usize| -> i32 {
        let ws = (0..n).map(|i| if i >= n - folded { narrow[i] } else { full[i] });
        ws.sum::<i32>() + between * n.saturating_sub(1) as i32
    };
    let folded = (0..=n).find(|&f| need(f) <= room)?;
    let mut x = lead;
    let laid = (tab.groups.iter().enumerate())
        .map(|(i, g)| {
            let gl = match i >= n - folded {
                true => folded_at(g, (x, top), h, text, px, u),
                false => group_at(g, (x, top), h, text, px, u),
            };
            x = gl.bounds.right() + between;
            gl
        })
        .collect();
    Some(laid)
}

/// `tab`'s groups all unfolded from a drawer's corner, and the drawer's width.
pub fn unfolded(
    tab: &Tab,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
) -> (Vec<GroupLayout>, i32) {
    let u = cm.text;
    let (top, h, between) = (u.len(GROUP_TOP), group_h(u), u.len(GROUP_GAP));
    let mut x = u.len(LEAD);
    let laid: Vec<GroupLayout> = (tab.groups.iter())
        .map(|g| {
            let gl = group_at(g, (x, top), h, text, px, u);
            x = gl.bounds.right() + between;
            gl
        })
        .collect();
    let right = laid.last().map_or(0, |g| g.bounds.right());
    (laid, right + u.len(LEAD))
}

/// A folded group as its drawer shows it, from the drawer's corner, and the drawer's size.
pub fn drawer_group(
    g: &Group,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
) -> (GroupLayout, (i32, i32)) {
    let u = cm.text;
    let (lead, top) = (u.len(LEAD), u.len(GROUP_TOP));
    let gl = group_at(g, (lead, top), group_h(u), text, px, u);
    let size = (gl.bounds.right() + lead, u.len(PANEL_H));
    (gl, size)
}

/// Lays `rb` out over `r`'s width from its top; its height is the layout's `bounds`.
pub fn layout(rb: &Ribbon, r: Rect, text: &TextRenderer, px: u32, cm: &ControlMetrics) -> Layout {
    let u = cm.text;
    let quick_row = Rect::new(r.x, r.y, r.width, u.len(QUICK_H));
    let mut x = quick_row.x + u.len(LEAD);
    let quick = (rb.quick.iter())
        .map(|c| {
            let face = match c.icon {
                Icon::None => text.measure(&c.label, false, px) + 2 * u.len(PAD),
                _ => u.len(QUICK_W),
            };
            let w = face
                + if menu_arrow(c) {
                    u.len(QUICK_MENU_W)
                } else {
                    0
                };
            let b = Rect::new(x, quick_row.y + 1, w, quick_row.height - 2);
            x += w;
            b
        })
        .collect();
    let tab_row = Rect::new(r.x, quick_row.bottom(), r.width, u.len(TAB_H));
    let app_w = (text.measure(&rb.app_label, false, px) + 2 * u.len(APP_PAD)).max(u.len(APP_MIN));
    let app = Rect::new(r.x, tab_row.y + 1, app_w, tab_row.height - 1);
    let mut x = app.right() + u.len(TAB_GAP) * 2;
    let tab_top = tab_row.y + u.len(TAB_TOP);
    let tabs = (rb.tabs.iter())
        .map(|t| {
            let w = text.measure(&t.label, false, px) + 2 * u.len(TAB_PAD);
            let b = Rect::new(x, tab_top, w, tab_row.bottom() - tab_top);
            x += w + u.len(TAB_GAP);
            b
        })
        .collect();
    let fit = |t: &Tab| groups(t, r.width, text, px, cm);
    let fits = rb.tabs.iter().all(|t| fit(t).is_some());
    let fitted = match rb.tabs.get(rb.current) {
        Some(tab) if !rb.minimized && fits => fit(tab),
        _ => None,
    };
    let panel = fitted
        .is_some()
        .then(|| Rect::new(r.x, tab_row.bottom(), r.width, panel_h(cm)));
    let groups = match (panel, fitted) {
        (Some(p), Some(gs)) => gs.iter().map(|g| g.moved(p.x, p.y)).collect(),
        _ => Vec::new(),
    };
    let bottom = panel.map_or(tab_row.bottom(), |p| p.bottom());
    Layout {
        bounds: Rect::new(r.x, r.y, r.width, bottom - r.y),
        quick_row,
        quick,
        tab_row,
        app,
        tabs,
        panel,
        groups,
        fits,
    }
}

/// The part of the ribbon itself under (`x`, `y`), drawers aside.
pub(super) fn hit(rb: &Ribbon, l: &Layout, x: i32, y: i32) -> Option<Target> {
    if l.app.contains(x, y) {
        return Some(Target::App);
    }
    let live = |i: usize| rb.quick.get(i).is_some_and(|c| c.enabled);
    if let Some(i) = l.quick.iter().position(|r| r.contains(x, y)) {
        return live(i).then_some(Target::Quick(i));
    }
    if let Some(i) = l.tabs.iter().position(|r| r.contains(x, y)) {
        return Some(Target::Tab(i));
    }
    (l.groups.iter().enumerate()).find_map(|(g, gl)| rb.hit_group(g, gl, x, y))
}
