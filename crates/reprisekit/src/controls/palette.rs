//! A raster editor's colour box: the primary and secondary colours in a sunken box, then the
//! swatches in rows of sunken wells. Layout is logical and grows by the strip's whole-step `unit`,
//! frames kept; `draw` scales by `s`.

use crate::access::{self, Tree, accesskit};
use crate::gridstep::Step;
use crate::look::Paint;
use crate::look::widgets::{draw_field_frame, draw_focus_ring};
use crate::raster::{Canvas, Rect};
use crate::theme::Color;
use accesskit::{NodeId, Role};

const HEIGHT: i32 = 48;
const PAD: i32 = 4;
const CURRENT: (i32, i32) = (30, 31);
const CHIP: i32 = 15;
const PRIMARY_AT: (i32, i32) = (4, 4);
const SECONDARY_AT: (i32, i32) = (11, 12);
const GAP: i32 = 4;
pub const SWATCH: i32 = 16;
/// The focus mark's inset from a swatch's edge, inside its sunken frame.
const FOCUS_INSET: i32 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub swatches: Vec<(Color, String)>,
    pub rows: usize,
    pub primary: Color,
    pub secondary: Color,
    /// The swatch the keyboard is on, drawn with a focus mark.
    pub focus: Option<usize>,
    /// The whole multiple of its 100% size the strip is laid out at, the text's
    /// [`crate::theme::TextUnits::small`].
    pub unit: i32,
}

impl Palette {
    /// Swatch `k` becomes the primary colour, or the secondary one; false when nothing changed.
    pub fn pick(&mut self, k: usize, secondary: bool) -> bool {
        let Some(&(c, _)) = self.swatches.get(k) else {
            return false;
        };
        let slot = if secondary {
            &mut self.secondary
        } else {
            &mut self.primary
        };
        std::mem::replace(slot, c) != c
    }

    /// `c`'s swatch name, else `#rrggbb`.
    pub fn name_of(&self, c: Color) -> String {
        self.swatches
            .iter()
            .find(|(sc, _)| *sc == c)
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub bounds: Rect,
    pub current: Rect,
    pub primary: Rect,
    pub secondary: Rect,
    pub swatches: Vec<Rect>,
}

/// The height a host reserves for a strip laid out at `unit`.
pub fn height(unit: i32) -> i32 {
    HEIGHT * unit.max(1)
}

/// The width from a strip's left edge to the right of its last swatch column, at `unit`.
pub fn width(swatches: usize, rows: usize, unit: i32) -> i32 {
    let cols = swatches.div_ceil(rows.max(1)) as i32;
    (PAD + CURRENT.0 + GAP + cols * SWATCH) * unit.max(1)
}

/// The current-colours box at `r`'s left, the swatches right of it, both centred down `r`.
pub fn layout(pal: &Palette, r: Rect) -> Layout {
    let u = pal.unit.max(1);
    let rows = pal.rows.max(1) as i32;
    let cols = (pal.swatches.len() as i32 + rows - 1) / rows;
    let (cur_w, cur_h, swatch) = (CURRENT.0 * u, CURRENT.1 * u, SWATCH * u);
    let block = cur_h.max(rows * swatch);
    let y0 = r.y + (r.height - block) / 2;
    let current = Rect::new(r.x + PAD * u, y0 + (block - cur_h) / 2, cur_w, cur_h);
    let chip =
        |(x, y): (i32, i32)| Rect::new(current.x + x * u, current.y + y * u, CHIP * u, CHIP * u);
    let (sx, sy) = (current.right() + GAP * u, y0 + (block - rows * swatch) / 2);
    let swatches = (0..pal.swatches.len() as i32)
        .map(|k| {
            let (col, row) = (k % cols.max(1), k / cols.max(1));
            Rect::new(sx + col * swatch, sy + row * swatch, swatch, swatch)
        })
        .collect();
    Layout {
        bounds: r,
        current,
        primary: chip(PRIMARY_AT),
        secondary: chip(SECONDARY_AT),
        swatches,
    }
}

/// Swatch `at` of `swatches` in `rows` rows moved by an arrow, Home or End.
pub fn step(swatches: usize, rows: usize, at: usize, step: Step) -> usize {
    step.from(at, swatches, swatches.div_ceil(rows.max(1)))
}

/// The swatch under (`x`, `y`).
pub fn hit(lay: &Layout, x: i32, y: i32) -> Option<usize> {
    lay.swatches.iter().position(|r| r.contains(x, y))
}

/// A sunken well over logical rect `r` filled with `fill`: a swatch, or the current colours' box.
pub fn draw_swatch(c: &mut Canvas, p: &Paint, r: Rect, fill: Color) {
    let r = r.scaled(p.s);
    c.fill_rect(r, fill);
    draw_field_frame(c, p, r, fill);
}

pub fn draw(c: &mut Canvas, p: &Paint, pal: &Palette, lay: &Layout) {
    p.fill_back(c, lay.bounds.scaled(p.s));
    draw_swatch(c, p, lay.current, p.cs.button_face);
    draw_swatch(c, p, lay.secondary, pal.secondary);
    draw_swatch(c, p, lay.primary, pal.primary);
    for (k, ((color, _), &r)) in pal.swatches.iter().zip(&lay.swatches).enumerate() {
        draw_swatch(c, p, r, *color);
        if pal.focus == Some(k) {
            let ink = [Color::rgb(0, 0, 0), Color::rgb(0xFF, 0xFF, 0xFF)]
                .into_iter()
                .max_by(|a, b| a.contrast(*color).total_cmp(&b.contrast(*color)))
                .unwrap_or(p.cs.button_text);
            draw_focus_ring(c, p, r.scaled(p.s).inset(FOCUS_INSET * p.s), ink);
        }
    }
}

/// A group holding the current colours, read by name, and a button per swatch. Returns the node
/// the keyboard is on: the focused swatch's, else the group's.
pub fn access(pal: &Palette, lay: &Layout, tree: &mut Tree, parent: NodeId) -> NodeId {
    let group = tree.push(
        parent,
        "palette",
        access::named(Role::Group, lay.bounds, &tr!("palette-colors")),
    );
    let label = tr!(
        "palette-primary-secondary",
        primary = pal.name_of(pal.primary),
        secondary = pal.name_of(pal.secondary)
    );
    tree.push(
        group,
        "current",
        access::titled(Role::ColorWell, lay.current, &label),
    );
    let mut focus = group;
    for (k, ((_, name), &r)) in pal.swatches.iter().zip(&lay.swatches).enumerate() {
        let id = tree.push(group, ("swatch", k), access::button(r, name, true, false));
        if pal.focus == Some(k) {
            focus = id;
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::theme::Theme;

    use crate::pins::fnv;

    const BLACK: Color = Color::rgb(0, 0, 0);
    const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);
    const RED: Color = Color::rgb(0xFF, 0, 0);

    fn sample() -> Palette {
        let swatches = [
            (BLACK, "Black"),
            (WHITE, "White"),
            (Color::rgb(0x80, 0x80, 0x80), "Gray"),
            (Color::rgb(0xC0, 0xC0, 0xC0), "Silver"),
            (Color::rgb(0x80, 0, 0), "Maroon"),
            (RED, "Red"),
            (Color::rgb(0, 0x80, 0), "Green"),
            (Color::rgb(0, 0xFF, 0), "Lime"),
        ];
        Palette {
            swatches: swatches
                .into_iter()
                .map(|(c, n)| (c, n.to_string()))
                .collect(),
            rows: 2,
            primary: BLACK,
            secondary: WHITE,
            focus: None,
            unit: 1,
        }
    }

    #[test]
    fn width_reaches_the_right_of_the_last_swatch_column() {
        for unit in [1, 2] {
            let pal = Palette { unit, ..sample() };
            let lay = layout(&pal, Rect::new(10, 0, 400, height(unit)));
            let right = lay.swatches.iter().map(|r| r.right()).max().unwrap();
            assert_eq!(width(8, 2, unit), right - 10, "at unit {unit}");
        }
    }

    fn themes() -> [(&'static str, Theme); 3] {
        [
            ("classic", Theme::default()),
            ("blue", theme_for(Interface::Blue)),
            ("glass", theme_for(Interface::Glass)),
        ]
    }

    fn drawn(theme: &Theme, pal: &Palette) -> (Canvas, Layout) {
        let s = theme.scale.max(1);
        let (w, h) = (120 * pal.unit, height(pal.unit));
        let lay = layout(pal, Rect::new(0, 0, w, h));
        let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
        draw(&mut c, &theme.paint(), pal, &lay);
        (c, lay)
    }

    #[test]
    fn each_state_is_pinned_in_every_look_at_scale_1_and_2() {
        let mut got = Vec::new();
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let swapped = Palette {
                    primary: RED,
                    secondary: Color::rgb(0x12, 0x34, 0x56),
                    ..sample()
                };
                let grown = Palette {
                    unit: 2,
                    ..sample()
                };
                let on_black = Palette {
                    focus: Some(0),
                    ..sample()
                };
                let on_white = Palette {
                    focus: Some(1),
                    ..sample()
                };
                for (state, pal) in [
                    ("rest", sample()),
                    ("custom", swapped),
                    ("unit 2", grown),
                    ("focus on black", on_black),
                    ("focus on white", on_white),
                ] {
                    got.push((format!("{name} {s} {state}"), fnv(&drawn(&theme, &pal).0)));
                }
            }
        }
        crate::pins::check("controls/palette", &got);
    }

    #[test]
    fn the_primary_lies_over_the_secondary_and_swatches_hold_their_colours() {
        let pal = Palette {
            primary: RED,
            ..sample()
        };
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let (c, lay) = drawn(&theme, &pal);
                let cur = lay.current.scaled(s);
                let at = |x: i32, y: i32| c.get(cur.x + x * s, cur.y + y * s);
                assert_eq!(at(13, 14), RED.argb(), "{name} {s}: the overlap is primary");
                assert_eq!(at(7, 7), RED.argb(), "{name} {s}: the primary's corner");
                assert_eq!(at(22, 23), WHITE.argb(), "{name} {s}: the secondary shows");
                for ((color, _), r) in pal.swatches.iter().zip(&lay.swatches) {
                    let (x, y) = ((r.x + SWATCH / 2) * s, (r.y + SWATCH / 2) * s);
                    assert_eq!(c.get(x, y), color.argb(), "{name} {s}: swatch at {r:?}");
                }
            }
        }
    }

    #[test]
    fn the_focus_mark_reads_on_its_swatch_and_marks_no_other() {
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let (plain, lay) = drawn(&theme, &sample());
                for (k, ink) in [(0, WHITE), (1, BLACK), (5, BLACK)] {
                    let (c, _) = drawn(
                        &theme,
                        &Palette {
                            focus: Some(k),
                            ..sample()
                        },
                    );
                    let ring = lay.swatches[k].scaled(s).inset(FOCUS_INSET * s);
                    assert_eq!(c.get(ring.x, ring.y), ink.argb(), "{name} {s}: swatch {k}");
                    let mut got = c.clone();
                    let r = lay.swatches[k].scaled(s);
                    for y in r.y..r.bottom() {
                        for x in r.x..r.right() {
                            got.put_raw(x, y, plain.get(x, y));
                        }
                    }
                    assert_eq!(got, plain, "{name} {s}: only swatch {k} changes");
                }
            }
        }
    }

    #[test]
    fn arrows_walk_the_rows_and_stop_at_the_ends() {
        // Eight swatches in two rows of four.
        assert_eq!(step(8, 2, 0, Step::Down), 4);
        assert_eq!(step(8, 2, 3, Step::Right), 4);
        assert_eq!(step(8, 2, 6, Step::Up), 2);
        assert_eq!(step(8, 2, 7, Step::Right), 7);
        assert_eq!(step(8, 2, 5, Step::First), 0);
    }

    #[test]
    fn at_unit_2_the_current_box_chips_and_swatches_double() {
        let (one, two) = (
            sample(),
            Palette {
                unit: 2,
                ..sample()
            },
        );
        assert_eq!(height(2), 2 * height(1));
        let l1 = layout(&one, Rect::new(0, 0, 200, height(1)));
        let l2 = layout(&two, Rect::new(0, 0, 400, height(2)));
        let from = |o: &Rect, r: &Rect| (r.x - o.x, r.y - o.y, r.width, r.height);
        let rects = |l: &Layout| {
            let chips = [l.current, l.primary, l.secondary].map(|r| from(&l.current, &r));
            let swatches = l.swatches.iter().map(|r| from(&l.swatches[0], r));
            chips.into_iter().chain(swatches).collect::<Vec<_>>()
        };
        let doubled: Vec<_> = (rects(&l1).into_iter())
            .map(|(x, y, w, h)| (2 * x, 2 * y, 2 * w, 2 * h))
            .collect();
        assert_eq!(rects(&l2), doubled);
        assert_eq!(l2.current.x, 2 * l1.current.x);
        let gap = |l: &Layout| l.swatches[0].x - l.current.right();
        assert_eq!(gap(&l2), 2 * gap(&l1));
    }

    #[test]
    fn hit_maps_each_swatch_back_to_its_index() {
        let pal = sample();
        let lay = layout(&pal, Rect::new(5, 300, 200, height(1)));
        assert_eq!(lay.swatches[4].y, lay.swatches[0].bottom(), "four per row");
        for (k, r) in lay.swatches.iter().enumerate() {
            assert_eq!(hit(&lay, r.x, r.y), Some(k));
            assert_eq!(hit(&lay, r.right() - 1, r.bottom() - 1), Some(k));
        }
        let cur = lay.current;
        assert_eq!(hit(&lay, cur.x + 5, cur.y + 5), None, "the current box");
    }

    #[test]
    fn pick_sets_the_primary_or_the_secondary() {
        let mut pal = sample();
        assert!(pal.pick(5, false) && pal.primary == RED);
        assert!(!pal.pick(5, false), "the same colour again");
        assert!(pal.pick(0, true) && pal.secondary == BLACK);
        assert!(!pal.pick(99, true));
    }

    #[test]
    fn access_reads_the_current_colours_by_name_or_hex() {
        let pal = Palette {
            secondary: Color::rgb(0x12, 0x34, 0x56),
            ..sample()
        };
        let lay = layout(&pal, Rect::new(0, 0, 120, height(1)));
        let mut tree = Tree::new(access::node(Role::Window, lay.bounds));
        access(&pal, &lay, &mut tree, access::ROOT);
        assert!(
            tree.find(Role::ColorWell, "Primary Black, secondary #123456")
                .is_some()
        );
        assert!(tree.find(Role::Button, "Lime").is_some());
    }

    #[test]
    fn access_returns_the_focused_swatch_else_the_group() {
        for (focus, want) in [(None, Role::Group), (Some(5), Role::Button)] {
            let pal = Palette { focus, ..sample() };
            let lay = layout(&pal, Rect::new(0, 0, 120, height(1)));
            let mut tree = Tree::new(access::node(Role::Window, lay.bounds));
            let at = access(&pal, &lay, &mut tree, access::ROOT);
            let n = tree.get(at).unwrap();
            assert_eq!(n.role(), want);
            if focus.is_some() {
                assert_eq!(n.label(), Some("Red"));
            }
        }
    }
}
