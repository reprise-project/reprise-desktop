//! A list of usage rows, as a disk's partitions show. A row is a name with an aside right of it,
//! wrapped lines under them with the share in use right of the first, a bar filled to the share,
//! and the used size with the whole size right of it. The aside and the whole size drop to a
//! line of their own when they don't fit beside. The caller words every text.

use crate::access::{self, Tree, accesskit::NodeId};
use crate::look::{Paint, widgets};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, Cut, TextRenderer};

/// One row's texts and its bar's fill (0 to 1); a row without a fill greys its bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub name: String,
    pub aside: String,
    pub lines: String,
    pub share: String,
    pub fill: Option<f64>,
    pub used: String,
    pub total: String,
}

/// The list's spacing in px: a line's height, the step from one line to the next, the gap
/// between two texts on one line, and the gap from a row's last line to the next row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spacing {
    pub line: i32,
    pub step: i32,
    pub gap: i32,
    pub between: i32,
}

/// A row's rects; `lines` holds each wrapped line with its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowAt {
    pub name: Rect,
    pub aside: Rect,
    pub lines: Vec<(Rect, Cut<'static>)>,
    pub share: Rect,
    pub bar: Rect,
    pub used: Rect,
    pub total: Rect,
}

impl RowAt {
    /// Everything the row covers.
    pub fn bounds(&self) -> Rect {
        (self.lines.iter())
            .fold(self.name.union(&self.aside), |r, (l, _)| r.union(l))
            .union(&self.share)
            .union(&self.bar)
            .union(&self.used)
            .union(&self.total)
    }
}

/// `rows` stacked from (`x`, `y`) down, `w` wide, measured with `text` at `px`.
pub fn layout(
    rows: &[Row],
    text: &TextRenderer,
    px: u32,
    (x, y): (i32, i32),
    w: i32,
    s: Spacing,
) -> Vec<RowAt> {
    let width = |t: &str| text.measure(t, false, px);
    let lead = s.step - s.line;
    let beside = |first: &str, second: &str, y: i32| {
        let line = Rect::new(x, y, w, s.line);
        match width(first) + s.gap + width(second) <= w {
            true => (line, line),
            false => (line, Rect::new(x, y + s.step, w, s.line)),
        }
    };
    let mut ry = y;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let (name, aside) = beside(&r.name, &r.aside, ry);
        let share_w = width(&r.share);
        let lw = if share_w > 0 { w - share_w - s.gap } else { w };
        let ly = aside.bottom() + lead;
        let mut wrapped = crate::text::wrap(text, &r.lines, lw.max(1), px);
        if wrapped.is_empty() {
            wrapped.push(Cut::default());
        }
        let lines: Vec<(Rect, Cut)> = (wrapped.into_iter().enumerate())
            .map(|(k, l)| (Rect::new(x, ly + k as i32 * s.step, lw.max(1), s.line), l))
            .collect();
        let under = ly + lines.len() as i32 * s.step;
        let (used, total) = beside(&r.used, &r.total, under + s.step);
        let at = RowAt {
            name,
            aside,
            share: Rect::new(x + w - share_w, ly, share_w, s.line),
            lines,
            bar: Rect::new(x, under + 1, w, s.line - 2),
            used,
            total,
        };
        ry = at.total.bottom() + s.between;
        out.push(at);
    }
    out
}

/// Draws `rows` at `lay` in the button text colour, each text ellipsized to its rect.
pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, rows: &[Row], lay: &[RowAt], px: u32) {
    let ink = p.cs.button_text;
    let put_in = |c: &mut Canvas, text: &TextRenderer, r: Rect, s: &str, align: Align| {
        let s = text.ellipsize(s, r.width, false, px);
        let text = text.pinned(s.lang);
        let at = text.ink_box(r, &s.text, false, px, c.scale());
        text.draw(c, at, &s.text, false, ink, align, px);
    };
    let put = |c: &mut Canvas, r: Rect, s: &str, align: Align| put_in(c, text, r, s, align);
    for (r, at) in rows.iter().zip(lay) {
        put(c, at.name, &r.name, Align::Left);
        put(c, at.aside, &r.aside, Align::Right);
        for (l, s) in &at.lines {
            put_in(c, text.pinned(s.lang), *l, &s.text, Align::Left);
        }
        put(c, at.share, &r.share, Align::Right);
        widgets::draw_share_bar(c, p, at.bar, r.fill.unwrap_or(0.0), r.fill.is_some());
        put(c, at.used, &r.used, Align::Left);
        put(c, at.total, &r.total, Align::Right);
    }
}

/// The row under (`x`, `y`).
pub fn hit(lay: &[RowAt], x: i32, y: i32) -> Option<usize> {
    lay.iter().position(|at| at.bounds().contains(x, y))
}

/// What a reader hears for a row's three parts: its name line, its wrapped lines with the
/// share, and its sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    pub title: String,
    pub lines: String,
    pub sizes: String,
}

/// A static text node per row part under `parent`, keyed by `key` and the part's top.
pub fn access(
    tree: &mut Tree,
    parent: NodeId,
    key: &str,
    lay: &[RowAt],
    names: impl IntoIterator<Item = Names>,
) {
    for (at, n) in lay.iter().zip(names) {
        let lines = (at.lines.iter()).fold(at.share, |r, (l, _)| r.union(l));
        for (r, s) in [
            (at.name.union(&at.aside), n.title),
            (lines, n.lines),
            (at.used.union(&at.total), n.sizes),
        ] {
            tree.push(parent, (key, r.y), access::static_text(r, &s, true));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::pins::fnv;
    use crate::theme::FontConfig;

    const SPACING: Spacing = Spacing {
        line: 13,
        step: 15,
        gap: 8,
        between: 9,
    };

    fn rows() -> Vec<Row> {
        let row = |name: &str, aside: &str, lines: &str, fill: Option<f64>| Row {
            name: name.into(),
            aside: aside.into(),
            lines: lines.into(),
            share: fill.map_or_else(String::new, |f| format!("{:.0}%", f * 100.0)),
            fill,
            used: fill.map_or_else(String::new, |f| format!("{:.0} GB", f * 512.0)),
            total: "512 GB".into(),
        };
        vec![
            row("/dev/sda1", "vfat", "/boot", Some(0.11)),
            row(
                "/dev/sda2",
                "btrfs",
                "/, /home, /srv, /var/lib/containers/storage",
                Some(0.62),
            ),
            row("/dev/sda3", "", "Not mounted", None),
        ]
    }

    #[test]
    fn a_narrow_list_drops_the_aside_and_wraps_the_lines_clear_of_the_share() {
        let text = TextRenderer::load(&FontConfig::default());
        let rows = rows();
        let wide = layout(&rows, &text, 11, (0, 0), 400, SPACING);
        let narrow = layout(&rows, &text, 11, (0, 0), 60, SPACING);
        assert_eq!(wide[1].aside.y, wide[1].name.y, "the aside fits beside");
        assert_eq!(wide[1].lines.len(), 1);
        assert!(narrow[1].aside.y > narrow[1].name.y, "the aside drops");
        assert!(narrow[1].lines.len() > 1, "the lines wrap");
        for (r, _) in &narrow[1].lines {
            assert!(
                r.right() <= narrow[1].share.x,
                "a line stays clear of the share"
            );
        }
        assert_eq!(
            narrow[1].name.y,
            narrow[0].total.bottom() + SPACING.between,
            "rows stack with the gap between"
        );
        assert_eq!(
            wide[2].share.width, 0,
            "a row without a fill shows no share"
        );
    }

    #[test]
    fn a_point_hits_its_row_and_each_row_gives_three_named_nodes() {
        let text = TextRenderer::load(&FontConfig::default());
        let rows = rows();
        let lay = layout(&rows, &text, 11, (10, 10), 200, SPACING);
        assert_eq!(hit(&lay, lay[1].bar.x + 1, lay[1].bar.y), Some(1));
        assert_eq!(hit(&lay, 5, 5), None);
        let mut t = Tree::window("", (220, 400));
        let names = (0..rows.len()).map(|i| Names {
            title: format!("title {i}"),
            lines: format!("lines {i}"),
            sizes: format!("sizes {i}"),
        });
        let from = t.pushed();
        access(&mut t, access::ROOT, "row", &lay, names);
        assert_eq!(t.pushed() - from, 3 * rows.len());
        let id = Tree::id_of(access::ROOT, ("row", lay[2].used.y));
        let n = t.get(id).expect("the last row's sizes node");
        assert_eq!(n.value(), Some("sizes 2"));
    }

    #[test]
    fn the_list_is_pinned_per_interface_at_1_and_2() {
        crate::pins::fonts();
        let rows = rows();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for d in [1, 2] {
                let theme = crate::interfaces::theme_for(i);
                let look = theme.look.at_scale(d);
                let p = Paint {
                    look: &look,
                    ..theme.paint()
                };
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                let lay = layout(&rows, &text, px, (5, 5), 150, SPACING);
                let mut c = Canvas::with_scale(160, 200, d);
                c.fill_rect(Rect::new(0, 0, 160, 200), theme.colors.button_face);
                draw(&mut c, &text, &p, &rows, &lay, px);
                got.push((format!("{i:?} @{d}"), fnv(&c)));
            }
        }
        crate::pins::check("controls/usage_list", &got);
    }
}
