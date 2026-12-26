//! The keyboard shortcut sheet: groups of bindings in columns. A group breaks across two only where
//! the sheet is taller than its room otherwise. It takes no clicks.

use crate::access::{self, Tree, accesskit};
use crate::look::{Paint, panel};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, TextUnits, Theme};
use accesskit::{NodeId, Role};
use std::ops::Range;

pub fn title() -> String {
    tr!("keysheet-title")
}

const PAD: i32 = 12;
const TITLE_H: i32 = 24;
const HEAD_H: i32 = 20;
const LINE_H: i32 = 16;
const GROUP_GAP: i32 = 8;
const COL_GAP: i32 = 24;
const KEY_GAP: i32 = 12;
const KEYS_MAX: i32 = 200;
const WHAT_MAX: i32 = 240;
/// Between a heading's label and its rule.
const RULE_GAP: i32 = 6;
/// Percent of the room's height past which groups go into another column while the width allows.
pub const TALL: i32 = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// "Super+Shift+B", or several chords joined ("Alt+F4, Super+Q").
    pub keys: String,
    pub what: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    pub rows: Vec<Binding>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeySheet {
    pub groups: Vec<Group>,
}

/// Logical px in the sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub title: Rect,
    pub parts: Vec<Part>,
    pub columns: usize,
}

/// The rows of one group that stand in one column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Its place in [`KeySheet::groups`].
    pub group: usize,
    /// The group's first row here.
    pub first: usize,
    /// The full column width.
    pub heading: Rect,
    /// The keys' rect and the description's.
    pub rows: Vec<(Rect, Rect)>,
}

/// Logical px of a heading, of a row and between two groups.
#[derive(Clone, Copy)]
struct Steps {
    head: i32,
    line: i32,
    gap: i32,
}

struct Span {
    group: usize,
    rows: Range<usize>,
    col: i32,
    /// From the top of the columns.
    y: i32,
}

/// The groups in order in columns no taller than `limit`. One that does not fit goes into the next
/// column whole, or with `breaks` from the first row that is past the limit.
fn stack(groups: &[Group], m: Steps, limit: i32, breaks: bool) -> Vec<Span> {
    let mut spans = Vec::new();
    let (mut col, mut y) = (0, 0);
    for (group, g) in groups.iter().enumerate() {
        let mut first = 0;
        loop {
            let top = if y > 0 { y + m.gap } else { 0 };
            let left = g.rows.len() - first;
            let room = (limit - top - m.head).div_euclid(m.line);
            let n = if left as i32 <= room {
                left
            } else if breaks && room > 0 {
                room as usize
            } else if y > 0 {
                (col, y) = (col + 1, 0);
                continue;
            } else {
                left
            };
            spans.push(Span { group, rows: first..first + n, col, y: top });
            y = top + m.head + n as i32 * m.line;
            first += n;
            if first == g.rows.len() {
                break;
            }
        }
    }
    spans
}

fn columns(spans: &[Span]) -> i32 {
    spans.last().map_or(1, |s| s.col + 1)
}

/// `groups` in at most `cols` columns, the tallest as short as can be.
fn balanced(groups: &[Group], m: Steps, cols: i32, breaks: bool) -> Vec<Span> {
    let heights = || groups.iter().map(|g| m.head + g.rows.len() as i32 * m.line);
    let least = if breaks { m.head + m.line } else { heights().max().unwrap_or(0) };
    let (mut lo, mut hi) = (least, heights().sum::<i32>() + m.gap * groups.len() as i32);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if columns(&stack(groups, m, mid, breaks)) <= cols {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    stack(groups, m, lo, breaks)
}

/// `text`'s width in logical px, measured at `theme`'s scale and text size.
fn width_of(text: &TextRenderer, theme: &Theme, s: &str, bold: bool) -> i32 {
    let scale = theme.scale;
    let w = text.measure(s, bold, theme.fonts.size_px);
    (w + scale - 1) / scale
}

/// [`layout`] at the largest text up to `theme`'s, never under 100%, that fits `room`, with the
/// theme that draws it.
pub fn fitted(
    k: &KeySheet,
    theme: &Theme,
    text: &TextRenderer,
    room: (i32, i32),
) -> (Theme, Layout) {
    let base = theme.text.base_px(theme.fonts.size_px);
    let mut theme = theme.clone();
    let mut lay = layout(k, &theme, text, room);
    for u in theme.text.smaller() {
        if lay.width <= room.0 && lay.height <= room.1 {
            break;
        }
        theme.text = u;
        theme.fonts.size_px = u.px(base);
        lay = layout(k, &theme, text, room);
    }
    (theme, lay)
}

/// The fewest columns that keep the sheet within [`TALL`] of `room`'s height, at most as many as
/// fit its width.
pub fn layout(k: &KeySheet, theme: &Theme, text: &TextRenderer, room: (i32, i32)) -> Layout {
    let u: TextUnits = theme.text;
    let pad = u.len(PAD);
    let m = Steps { head: u.len(HEAD_H), line: u.len(LINE_H), gap: u.len(GROUP_GAP) };
    let rows = k.groups.iter().flat_map(|g| &g.rows);
    let keys_need = (rows.clone()).map(|b| width_of(text, theme, &b.keys, true)).max().unwrap_or(0);
    let heads = k.groups.iter().map(|g| width_of(text, theme, &g.title, true));
    let what_w = (rows.map(|b| width_of(text, theme, &b.what, false)))
        .chain(heads)
        .max()
        .unwrap_or(0)
        .min(u.len(WHAT_MAX));
    let key_gap = u.len(KEY_GAP);
    let keys_least = keys_need.min(u.len(KEYS_MAX));
    let col_gap = u.len(COL_GAP);
    let title_h = u.len(TITLE_H);
    let least_col = keys_least + key_gap + what_w;
    let max_cols = ((room.0 - 2 * pad + col_gap) / (least_col + col_gap)).max(1);
    let fit_h = room.1 * TALL / 100 - 2 * pad - title_h;
    let top = pad + title_h;
    let bottom = |spans: &[Span]| {
        let ends = spans.iter().map(|s| s.y + m.head + s.rows.len() as i32 * m.line);
        top + ends.max().unwrap_or(0)
    };
    let placed = |breaks: bool| {
        let cols = columns(&stack(&k.groups, m, fit_h, breaks)).min(max_cols);
        (cols, balanced(&k.groups, m, cols, breaks))
    };
    let (mut cols, mut spans) = placed(false);
    if bottom(&spans) + pad > room.1 {
        (cols, spans) = placed(true);
    }
    // The columns come first; the chords take what room each has left, at least KEYS_MAX.
    let per_col = (room.0 - 2 * pad - (cols - 1) * col_gap) / cols;
    let keys_w = keys_need.min((per_col - key_gap - what_w).max(u.len(KEYS_MAX)));
    let col_w = keys_w + key_gap + what_w;
    let part = |s: &Span| {
        let (x, y) = (pad + s.col * (col_w + col_gap), top + s.y);
        let rows = (0..s.rows.len() as i32).map(|i| {
            let ry = y + m.head + i * m.line;
            let keys = Rect::new(x, ry, keys_w, m.line);
            (keys, Rect::new(x + keys_w + key_gap, ry, what_w, m.line))
        });
        Part {
            group: s.group,
            first: s.rows.start,
            heading: Rect::new(x, y, col_w, m.head),
            rows: rows.collect(),
        }
    };
    let used_cols = columns(&spans);
    let width = 2 * pad + used_cols * col_w + (used_cols - 1) * col_gap;
    let width = width.max(2 * pad + width_of(text, theme, &title(), true));
    Layout {
        width,
        height: bottom(&spans) + pad,
        title: Rect::new(pad, pad, width - 2 * pad, title_h),
        parts: spans.iter().map(part).collect(),
        columns: used_cols as usize,
    }
}

/// Under glass the canvas reaches [`panel::margin`] past the sheet for its shadow.
pub fn draw(theme: &Theme, text: &TextRenderer, k: &KeySheet, lay: &Layout) -> Canvas {
    let paint = &theme.paint();
    panel::canvas(theme, (lay.width, lay.height), true, |c, glass| {
        body(c, paint, text, theme.fonts.size_px, k, lay, glass.then(|| panel::ink(paint)))
    })
}

/// The text and rules; `ink` is the glass panel's, None for the face colours.
fn body(
    c: &mut Canvas,
    paint: &Paint,
    text: &TextRenderer,
    px: u32,
    k: &KeySheet,
    lay: &Layout,
    ink: Option<Color>,
) {
    let (cs, s) = (paint.cs, paint.s);
    let put = |c: &mut Canvas, r: Rect, t: &str, bold: bool| -> i32 {
        let r = r.scaled(s);
        let t = text.ellipsize(t, r.width, bold, px);
        match ink {
            Some(ink) => {
                let base = text.baseline(r, bold, px).unwrap_or(r.bottom());
                text.draw_run(c, r.x, base, r, &t, bold, ink, px);
            }
            None => text.draw(c, r, &t, bold, cs.button_text, Align::Left, px),
        }
        text.measure(&t, bold, px)
    };
    put(c, lay.title, &title(), true);
    for p in &lay.parts {
        let (g, head) = (&k.groups[p.group], p.heading);
        let label_w = put(c, head, &g.title, true);
        let x0 = head.x * s + label_w + RULE_GAP * s;
        let (x1, y) = (head.right() * s, (head.y + head.height / 2) * s);
        if x0 < x1 {
            match ink {
                Some(_) => c.fill_rect(Rect::new(x0, y, x1 - x0, s), panel::dim_ink(paint)),
                None => c.etched_hline_t(x0, x1, y, cs, s),
            }
        }
        for (b, (keys, what)) in g.rows[p.first..].iter().zip(&p.rows) {
            put(c, *keys, &b.keys, true);
            put(c, *what, &b.what, false);
        }
    }
}

/// A group per heading with a "keys: what" label per row. `at` is the sheet's rect.
pub fn access(k: &KeySheet, lay: &Layout, at: Rect, tree: &mut Tree, parent: NodeId) -> NodeId {
    let shift = |r: Rect| Rect::new(at.x + r.x, at.y + r.y, r.width, r.height);
    let id = tree.push(parent, "keysheet", access::named(Role::Group, at, &title()));
    for (pi, p) in lay.parts.iter().enumerate() {
        let g = &k.groups[p.group];
        let span = p.rows.iter().fold(p.heading, |r, (keys, what)| r.union(keys).union(what));
        let gid = tree.push(id, pi, access::named(Role::Group, shift(span), &g.title));
        for (i, (b, (keys, what))) in g.rows[p.first..].iter().zip(&p.rows).enumerate() {
            let line = format!("{}: {}", b.keys, b.what);
            tree.push(gid, i, access::static_text(shift(keys.union(what)), &line, true));
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::pins::text as fonts;

    fn group(title: &str, n: usize) -> Group {
        Group {
            title: title.into(),
            rows: (0..n)
                .map(|i| Binding {
                    keys: format!("Super+{}", (b'A' + i as u8) as char),
                    what: format!("Action {i}"),
                })
                .collect(),
        }
    }

    pub(crate) fn sample() -> KeySheet {
        KeySheet {
            groups: vec![
                group("Windows", 6),
                group("Desktops", 4),
                group("Launch and search", 3),
                group("Screenshots", 4),
                Group {
                    title: "System".into(),
                    rows: vec![Binding { keys: "Super+L".into(), what: "Lock the screen".into() }],
                },
            ],
        }
    }

    #[test]
    fn a_short_room_takes_more_columns_and_evens_their_heights() {
        let theme = Theme::default();
        let lay = layout(&sample(), &theme, &fonts(), (1920, 500));
        assert_eq!(lay.columns, 2, "the fewest columns within 300 px");
        let xs: Vec<i32> = lay.parts.iter().map(|p| p.heading.x).collect();
        assert_eq!(xs[0], xs[1]);
        assert!(xs[2] > xs[0], "Launch and search starts the second column");
        assert!(lay.height <= 500 * TALL / 100);
        let first_col_bottom = lay.parts[1].rows.last().unwrap().0.bottom();
        let second_col_bottom = lay.parts[4].rows.last().unwrap().0.bottom();
        assert!((first_col_bottom - second_col_bottom).abs() <= 2 * LINE_H + HEAD_H);
        assert_eq!(xs[2] - xs[0], lay.parts[0].heading.width + COL_GAP);
    }

    #[test]
    fn a_narrow_room_keeps_one_column_and_runs_past_the_height() {
        let theme = Theme::default();
        let lay = layout(&sample(), &theme, &fonts(), (200, 300));
        assert_eq!(lay.columns, 1);
        assert!(lay.height > 300);
    }

    #[test]
    fn long_chords_take_their_width_unless_the_room_is_narrow() {
        let mut k = sample();
        let chords = "Super+Ctrl+Left, Super+Ctrl+Wheel Up, Super+Ctrl+Page Up";
        k.groups[1].rows[0].keys = chords.into();
        let (theme, text) = (Theme::default(), fonts());
        let need = width_of(&text, &theme, chords, true);
        assert!(need > KEYS_MAX, "the chords are wider than the least column");
        let lay = layout(&k, &theme, &text, (1920, 1080));
        assert_eq!(lay.parts[1].rows[0].0.width, need, "a wide room holds every chord");
        let narrow = layout(&k, &theme, &text, (300, 1080));
        assert_eq!(narrow.parts[1].rows[0].0.width, KEYS_MAX, "a narrow room cuts them");
    }

    #[test]
    fn long_chords_never_cost_a_column_the_height_needs() {
        let mut k = sample();
        let chords = "Super+Ctrl+Left, Super+Ctrl+Wheel Up, Super+Ctrl+Page Up";
        k.groups[1].rows[0].keys = chords.into();
        let (theme, text) = (Theme::default(), fonts());
        let room = (800, 500);
        let lay = layout(&k, &theme, &text, room);
        assert!(lay.columns >= 2, "the room is too short for one column");
        assert!(lay.height <= room.1 * TALL / 100, "the sheet keeps to its height");
        assert!(lay.width <= room.0);
    }

    #[test]
    fn a_group_breaks_only_where_the_sheet_is_too_tall_otherwise() {
        let k = KeySheet { groups: vec![group("A", 14), group("B", 6)] };
        let whole: &[(usize, usize, usize, i32)] = &[(0, 0, 14, 0), (1, 0, 6, 1)];
        let broken: &[(usize, usize, usize, i32)] = &[(0, 0, 11, 0), (0, 11, 3, 1), (1, 0, 6, 1)];
        for (height, want) in [(292, whole), (291, broken), (100, broken)] {
            let lay = layout(&k, &Theme::default(), &fonts(), (300, height));
            let col = |p: &Part| (p.heading.x - PAD) / (p.heading.width + COL_GAP);
            let got: Vec<_> =
                lay.parts.iter().map(|p| (p.group, p.first, p.rows.len(), col(p))).collect();
            assert_eq!(got, want, "{height} px");
        }
    }

    #[test]
    fn the_layout_grows_with_the_text_size() {
        let base = Theme::default();
        let big = base.with_text_size(200);
        let small = layout(&sample(), &base, &fonts(), (4000, 4000));
        let lay = layout(&sample(), &big, &fonts(), (4000, 4000));
        assert_eq!(lay.parts[0].heading.y, 2 * small.parts[0].heading.y);
        assert_eq!(lay.parts[0].rows[0].0.height, 2 * LINE_H);
    }

    #[test]
    fn the_reader_hears_each_group_and_its_rows() {
        let k = sample();
        let lay = layout(&k, &Theme::default(), &fonts(), (1920, 1080));
        let mut t = Tree::window("", (lay.width, lay.height));
        access(&k, &lay, Rect::new(0, 0, lay.width, lay.height), &mut t, crate::access::ROOT);
        assert!(t.find(Role::Group, "Desktops").is_some());
        let lock = t.nodes().find(|(_, n)| n.value() == Some("Super+L: Lock the screen"));
        assert_eq!(lock.map(|(_, n)| n.role()), Some(Role::Label));
    }

    use crate::pins::fnv;

    fn drawn(i: Interface, scale: i32) -> (Canvas, Layout, Theme) {
        drawn_in(theme_for(i), scale)
    }

    fn drawn_in(theme: Theme, scale: i32) -> (Canvas, Layout, Theme) {
        let theme = theme.scaled(scale);
        let text = TextRenderer::load(&theme.fonts);
        let k = sample();
        let lay = layout(&k, &theme, &text, (1920, 500));
        (draw(&theme, &text, &k, &lay), lay, theme)
    }

    #[test]
    fn the_sheet_pins_in_each_look_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                got.push((format!("{i:?} {scale}"), fnv(&drawn(i, scale).0)));
            }
        }
        let dark = crate::interfaces::glass_theme(crate::glass::Mode::Dark);
        for scale in [1, 2] {
            let c = drawn_in(dark.clone(), scale).0;
            got.push((format!("Glass Dark {scale}"), fnv(&c)));
        }
        crate::pins::check("keysheet", &got);
    }
}
