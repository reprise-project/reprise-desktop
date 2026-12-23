//! Small coloured glyphs for commands no theme icon stands for: Cut, Copy, Paste and Delete, the
//! window's panes, the view modes and a viewer's paging, zoom and rotation. Each is drawn from
//! shapes on a 16-unit square, so any size and scale is a fresh drawing with anti-aliased
//! edges.

use crate::raster::Canvas;
use crate::shape::{self, Px, ellipse, over, polygon, premul, rounded, stroke};
use crate::theme::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CmdGlyph {
    Cut,
    Copy,
    Paste,
    Delete,
    /// The window with its navigation and details panes, for the Layout submenu's row.
    Layout,
    NavPane,
    DetailsPane,
    PreviewPane,
    LargeThumbnails,
    Thumbnails,
    Tiles,
    Icons,
    List,
    Details,
    PageUp,
    PageDown,
    ZoomIn,
    ZoomOut,
    FitPage,
    FitWidth,
    ActualSize,
    /// A page under an arrow curving counterclockwise.
    RotateLeft,
    /// A page under an arrow curving clockwise.
    RotateRight,
}

pub const ALL: [CmdGlyph; 23] = [
    CmdGlyph::Cut,
    CmdGlyph::Copy,
    CmdGlyph::Paste,
    CmdGlyph::Delete,
    CmdGlyph::Layout,
    CmdGlyph::NavPane,
    CmdGlyph::DetailsPane,
    CmdGlyph::PreviewPane,
    CmdGlyph::LargeThumbnails,
    CmdGlyph::Thumbnails,
    CmdGlyph::Tiles,
    CmdGlyph::Icons,
    CmdGlyph::List,
    CmdGlyph::Details,
    CmdGlyph::PageUp,
    CmdGlyph::PageDown,
    CmdGlyph::ZoomIn,
    CmdGlyph::ZoomOut,
    CmdGlyph::FitPage,
    CmdGlyph::FitWidth,
    CmdGlyph::ActualSize,
    CmdGlyph::RotateLeft,
    CmdGlyph::RotateRight,
];

/// The design square's side in units.
const UNIT: f64 = 16.0;

const STEEL: Color = Color::rgb(0x7C, 0x87, 0x94);
const PIVOT: Color = Color::rgb(0x4B, 0x55, 0x63);
const GRIP: Color = Color::rgb(0x2F, 0x6D, 0xB5);
const PAGE_EDGE: Color = Color::rgb(0x6E, 0x7F, 0x94);
const PAGE: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const PAGE_LINE: Color = Color::rgb(0x9D, 0xB3, 0xCC);
const BOARD_EDGE: Color = Color::rgb(0x7A, 0x52, 0x28);
const BOARD: Color = Color::rgb(0xC0, 0x8A, 0x4C);
const CLIP: Color = Color::rgb(0x8C, 0x96, 0xA3);
const CROSS_EDGE: Color = Color::rgb(0xA3, 0x24, 0x1B);
const CROSS: Color = Color::rgb(0xE0, 0x4A, 0x3A);
const FRAME: Color = Color::rgb(0x5D, 0x7E, 0xA6);
const PANE: Color = Color::rgb(0x8D, 0xBB, 0xEA);
const TILE_EDGE: Color = Color::rgb(0x2F, 0x5F, 0x98);
const TILE: Color = Color::rgb(0x7E, 0xB0, 0xE6);
const ROW_LINE: Color = Color::rgb(0x6B, 0x7C, 0x90);
const LENS_RIM: Color = Color::rgb(0x2F, 0x5F, 0x98);
const LENS: Color = Color::rgb(0xDD, 0xEE, 0xFF);
const HANDLE: Color = Color::rgb(0x4B, 0x55, 0x63);
const ZOOM_MARK: Color = Color::rgb(0x0E, 0x4F, 0xA8);

/// `g` drawn `px` logical px square on a canvas at `scale`.
pub fn canvas(g: CmdGlyph, px: i32, scale: i32) -> Canvas {
    canvas_inked(g, px, scale, None)
}

/// [`canvas`], with `ink` its outlines and rules and its pages left open: a glyph on a dark band.
pub fn canvas_inked(g: CmdGlyph, px: i32, scale: i32, ink: Option<Color>) -> Canvas {
    let s = scale.max(1);
    let dev = px.max(1) * s;
    let k = f64::from(dev) / UNIT;
    shape::draw(dev, dev, 1, |x, y| paint(g, &Pen { x, y, k, ink })).at_scale(s)
}

/// One device pixel (its top-left corner), the device px per design unit, and the ink that
/// stands in for outlines and rules.
struct Pen {
    x: f64,
    y: f64,
    k: f64,
    ink: Option<Color>,
}

impl Pen {
    /// `c`, an outline or rule's colour, in the pen's ink.
    fn edge(&self, c: Color) -> Color {
        self.ink.unwrap_or(c)
    }

    fn rect(&self, (x, y, w, h): (f64, f64, f64, f64), r: f64) -> f64 {
        let k = self.k;
        rounded(self.x - x * k, self.y - y * k, w * k, h * k, r * k)
    }

    fn line(&self, pts: &[(f64, f64)], width: f64) -> f64 {
        let k = self.k;
        let pts: Vec<(f64, f64)> = pts.iter().map(|&(a, b)| (a * k, b * k)).collect();
        stroke(self.x, self.y, &pts, width * k)
    }

    fn disc(&self, (cx, cy): (f64, f64), r: f64) -> f64 {
        let k = self.k;
        ellipse(self.x, self.y, cx * k, cy * k, r * k, r * k)
    }

    fn poly(&self, pts: &[(f64, f64)]) -> f64 {
        let k = self.k;
        let pts: Vec<(f64, f64)> = pts.iter().map(|&(a, b)| (a * k, b * k)).collect();
        polygon(self.x, self.y, &pts)
    }
}

/// A magnifier: a pale lens in a ring, its handle to the lower right.
fn lens(p: &Pen) -> [(Color, f64); 3] {
    let (at, r) = ((6.5, 6.5), 4.4);
    let ring = p.disc(at, r + 0.8) - p.disc(at, r - 0.8);
    [
        (p.edge(HANDLE), p.line(&[(10.0, 10.0), (14.3, 14.3)], 2.6)),
        (LENS, p.disc(at, r)),
        (p.edge(LENS_RIM), ring.max(0.0)),
    ]
}

/// `layers` laid bottom first, each its colour over the share of the pixel it covers.
fn layered(layers: &[(Color, f64)]) -> Px {
    (layers.iter()).fold(shape::CLEAR, |under, &(c, cov)| {
        over(shape::scale(premul(c, 0xFF), cov.clamp(0.0, 1.0)), under)
    })
}

/// A box `edge` coloured one unit round a `fill`.
fn boxed(
    p: &Pen,
    (x, y, w, h): (f64, f64, f64, f64),
    r: f64,
    edge: Color,
    fill: Color,
) -> [(Color, f64); 2] {
    let inside = p.rect((x + 1.0, y + 1.0, w - 2.0, h - 2.0), (r - 1.0).max(0.0));
    match (p.ink, fill == PAGE) {
        (Some(ink), true) => [(ink, p.rect((x, y, w, h), r) - inside), (fill, 0.0)],
        _ => [(p.edge(edge), p.rect((x, y, w, h), r)), (fill, inside)],
    }
}

fn paint(g: CmdGlyph, p: &Pen) -> Px {
    let mut l: Vec<(Color, f64)> = Vec::new();
    match g {
        CmdGlyph::Cut => {
            l.push((p.edge(STEEL), p.line(&[(4.5, 1.5), (10.5, 10.0)], 1.6)));
            l.push((p.edge(STEEL), p.line(&[(11.5, 1.5), (5.5, 10.0)], 1.6)));
            l.push((p.edge(PIVOT), p.disc((8.0, 7.2), 1.0)));
            for cx in [4.5, 11.5] {
                let ring = p.disc((cx, 12.5), 2.8) - p.disc((cx, 12.5), 1.6);
                l.push((GRIP, ring.max(0.0)));
            }
        }
        CmdGlyph::Copy => {
            l.extend(boxed(p, (1.0, 1.0, 9.0, 11.0), 0.0, PAGE_EDGE, PAGE));
            l.extend(boxed(p, (6.0, 4.5, 9.0, 11.0), 0.0, PAGE_EDGE, PAGE));
            for i in 0..3 {
                l.push((
                    p.edge(PAGE_LINE),
                    p.rect((8.0, 7.5 + 2.0 * f64::from(i), 5.0, 1.0), 0.0),
                ));
            }
        }
        CmdGlyph::Paste => {
            l.extend(boxed(p, (1.5, 2.5, 11.0, 13.0), 1.5, BOARD_EDGE, BOARD));
            l.push((p.edge(CLIP), p.rect((4.5, 1.0, 5.0, 3.0), 1.0)));
            l.extend(boxed(p, (7.0, 6.0, 8.5, 9.5), 0.0, PAGE_EDGE, PAGE));
            for i in 0..3 {
                l.push((
                    p.edge(PAGE_LINE),
                    p.rect((9.0, 8.5 + 2.0 * f64::from(i), 4.5, 1.0), 0.0),
                ));
            }
        }
        CmdGlyph::Delete => {
            let a = [(3.5, 3.5), (12.5, 12.5)];
            let b = [(12.5, 3.5), (3.5, 12.5)];
            l.push((CROSS_EDGE, p.line(&a, 3.6)));
            l.push((CROSS_EDGE, p.line(&b, 3.6)));
            l.push((CROSS, p.line(&a, 2.0)));
            l.push((CROSS, p.line(&b, 2.0)));
        }
        CmdGlyph::Layout | CmdGlyph::NavPane | CmdGlyph::DetailsPane | CmdGlyph::PreviewPane => {
            l.extend(boxed(p, (0.5, 1.5, 15.0, 13.0), 1.0, FRAME, PAGE));
            let (nav, details) = (
                matches!(g, CmdGlyph::Layout | CmdGlyph::NavPane),
                matches!(g, CmdGlyph::Layout | CmdGlyph::DetailsPane),
            );
            if details {
                l.push((PANE, p.rect((1.5, 10.5, 13.0, 3.0), 0.0)));
                l.push((p.edge(FRAME), p.rect((1.5, 10.0, 13.0, 1.0), 0.0)));
            }
            if nav {
                l.push((PANE, p.rect((1.5, 2.5, 4.0, 11.0), 0.0)));
                l.push((p.edge(FRAME), p.rect((5.5, 2.5, 1.0, 11.0), 0.0)));
            }
            if g == CmdGlyph::PreviewPane {
                l.push((PANE, p.rect((10.0, 2.5, 4.5, 11.0), 0.0)));
                l.push((p.edge(FRAME), p.rect((9.5, 2.5, 1.0, 11.0), 0.0)));
            }
        }
        CmdGlyph::LargeThumbnails => {
            l.extend(boxed(p, (1.5, 1.5, 13.0, 13.0), 0.0, TILE_EDGE, TILE));
        }
        CmdGlyph::Thumbnails => {
            for (x, y) in [(1.0, 1.0), (8.5, 1.0), (1.0, 8.5), (8.5, 8.5)] {
                l.extend(boxed(p, (x, y, 6.5, 6.5), 0.0, TILE_EDGE, TILE));
            }
        }
        CmdGlyph::Icons => {
            for i in 0..9 {
                let (x, y) = (1.0 + 5.0 * f64::from(i % 3), 1.0 + 5.0 * f64::from(i / 3));
                l.extend(boxed(p, (x, y, 4.0, 4.0), 0.0, TILE_EDGE, TILE));
            }
        }
        CmdGlyph::Tiles => {
            for y in [1.5, 8.5] {
                l.extend(boxed(p, (1.0, y, 6.0, 6.0), 0.0, TILE_EDGE, TILE));
                l.push((p.edge(ROW_LINE), p.rect((8.5, y + 1.0, 6.5, 1.0), 0.0)));
                l.push((p.edge(ROW_LINE), p.rect((8.5, y + 3.5, 4.5, 1.0), 0.0)));
            }
        }
        CmdGlyph::List => {
            for i in 0..8 {
                let (x, y) = (1.0 + 8.0 * f64::from(i / 4), 1.0 + 3.75 * f64::from(i % 4));
                l.extend(boxed(p, (x, y, 3.0, 3.0), 0.0, TILE_EDGE, TILE));
                l.push((p.edge(ROW_LINE), p.rect((x + 4.0, y + 1.0, 2.5, 1.0), 0.0)));
            }
        }
        CmdGlyph::Details => {
            for i in 0..4 {
                let y = 1.0 + 3.75 * f64::from(i);
                l.extend(boxed(p, (1.0, y, 3.0, 3.0), 0.0, TILE_EDGE, TILE));
                l.push((p.edge(ROW_LINE), p.rect((5.0, y + 1.0, 4.5, 1.0), 0.0)));
                l.push((p.edge(ROW_LINE), p.rect((10.5, y + 1.0, 4.5, 1.0), 0.0)));
            }
        }
        CmdGlyph::PageUp | CmdGlyph::PageDown => {
            l.extend(boxed(p, (2.5, 1.0, 11.0, 14.0), 0.0, PAGE_EDGE, PAGE));
            let y = |v: f64| if g == CmdGlyph::PageUp { v } else { UNIT - v };
            let mark = p.edge(ZOOM_MARK);
            l.push((
                mark,
                p.poly(&[(8.0, y(2.5)), (12.5, y(7.5)), (3.5, y(7.5))]),
            ));
            let shaft = (y(7.0)).min(y(13.0));
            l.push((mark, p.rect((6.5, shaft, 3.0, 6.0), 0.0)));
        }
        CmdGlyph::ZoomIn | CmdGlyph::ZoomOut => {
            l.extend(lens(p));
            let mark = p.edge(ZOOM_MARK);
            l.push((mark, p.line(&[(4.3, 6.5), (8.7, 6.5)], 1.4)));
            if g == CmdGlyph::ZoomIn {
                l.push((mark, p.line(&[(6.5, 4.3), (6.5, 8.7)], 1.4)));
            }
        }
        CmdGlyph::FitPage => {
            l.extend(boxed(p, (4.5, 4.0, 7.0, 8.0), 0.0, PAGE_EDGE, PAGE));
            let mark = p.edge(ZOOM_MARK);
            for corner in [
                [(1.5, 5.0), (1.5, 1.5), (5.0, 1.5)],
                [(11.0, 1.5), (14.5, 1.5), (14.5, 5.0)],
                [(1.5, 11.0), (1.5, 14.5), (5.0, 14.5)],
                [(11.0, 14.5), (14.5, 14.5), (14.5, 11.0)],
            ] {
                l.push((mark, p.line(&corner, 1.6)));
            }
        }
        CmdGlyph::FitWidth => {
            l.extend(boxed(p, (3.5, 1.0, 9.0, 14.0), 0.0, PAGE_EDGE, PAGE));
            let mark = p.edge(ZOOM_MARK);
            l.push((mark, p.line(&[(1.5, 8.0), (14.5, 8.0)], 1.4)));
            l.push((mark, p.line(&[(4.0, 5.5), (1.5, 8.0), (4.0, 10.5)], 1.4)));
            l.push((mark, p.line(&[(12.0, 5.5), (14.5, 8.0), (12.0, 10.5)], 1.4)));
        }
        CmdGlyph::ActualSize => {
            let mark = p.edge(ZOOM_MARK);
            for x in [4.5, 13.0] {
                l.push((mark, p.line(&[(x - 1.6, 5.2), (x, 3.5), (x, 13.0)], 1.6)));
            }
            for y in [6.5, 11.5] {
                l.push((mark, p.disc((8.5, y), 1.0)));
            }
        }
        CmdGlyph::RotateLeft | CmdGlyph::RotateRight => {
            let x = |v: f64| {
                if g == CmdGlyph::RotateRight {
                    v
                } else {
                    UNIT - v
                }
            };
            let page = x(4.0).min(x(10.5));
            l.extend(boxed(p, (page, 7.0, 6.5, 8.0), 0.0, PAGE_EDGE, PAGE));
            let mark = p.edge(ZOOM_MARK);
            let arc: Vec<(f64, f64)> = (0..=12)
                .map(|i| {
                    let a = std::f64::consts::PI * (1.0 + f64::from(i) / 12.0);
                    (x(8.0 + 5.5 * a.cos()), 8.0 + 5.5 * a.sin())
                })
                .collect();
            l.push((mark, p.line(&arc, 1.6)));
            l.push((
                mark,
                p.poly(&[(x(11.2), 8.0), (x(15.8), 8.0), (x(13.5), 11.5)]),
            ));
        }
    }
    layered(&l)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::pins::fnv;

    #[test]
    fn each_glyph_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for g in ALL {
            for s in [1, 2] {
                got.push((format!("{g:?} {s}"), fnv(&canvas(g, 16, s))));
            }
        }
        crate::pins::check("art/cmdglyph", &got);
    }

    #[test]
    fn inked_glyphs_pin_at_scale_1_and_2() {
        let ink = Some(Color::rgb(0xE8, 0xF0, 0xF8));
        let mut got = Vec::new();
        for g in ALL {
            for s in [1, 2] {
                got.push((format!("{g:?} {s}"), fnv(&canvas_inked(g, 16, s, ink))));
            }
        }
        crate::pins::check("art/cmdglyph_inked", &got);
    }

    #[test]
    fn an_inked_glyph_takes_the_ink_for_its_outline_and_leaves_its_page_open() {
        let ink = Color::rgb(0xE8, 0xF0, 0xF8);
        let (plain, inked) = (
            canvas(CmdGlyph::PreviewPane, 16, 1),
            canvas_inked(CmdGlyph::PreviewPane, 16, 1, Some(ink)),
        );
        assert_eq!(plain.get(4, 7), 0xFFFF_FFFF, "a white page");
        assert_eq!(inked.get(4, 7) >> 24, 0, "an open page");
        let edge = inked.get(4, 1);
        let a = edge >> 24;
        assert!(a > 0, "the outline draws");
        let unmul = |sh: u32| ((edge >> sh & 0xFF) * 255 + a / 2) / a;
        for (sh, want) in [(16, 0xE8), (8, 0xF0), (0, 0xF8)] {
            assert!(unmul(sh).abs_diff(want) <= 2, "in the ink: {edge:08X}");
        }
        assert_eq!(
            canvas_inked(CmdGlyph::Cut, 16, 1, None).pixels,
            canvas(CmdGlyph::Cut, 16, 1).pixels,
            "no ink draws the glyph's own colours"
        );
    }

    #[test]
    fn the_viewer_glyphs_pin_at_the_toolbar_sizes() {
        let zoom = [
            CmdGlyph::PageUp,
            CmdGlyph::PageDown,
            CmdGlyph::ZoomIn,
            CmdGlyph::ZoomOut,
            CmdGlyph::FitPage,
            CmdGlyph::FitWidth,
            CmdGlyph::ActualSize,
            CmdGlyph::RotateLeft,
            CmdGlyph::RotateRight,
        ];
        let mut got = Vec::new();
        for g in zoom {
            for px in [24, 30, 36] {
                for s in [1, 2] {
                    got.push((format!("{g:?} {px} {s}"), fnv(&canvas(g, px, s))));
                }
            }
        }
        crate::pins::check("art/cmdglyph_zoom", &got);
    }

    #[test]
    fn a_glyph_is_as_big_as_asked_at_its_scale() {
        for (px, s) in [(16, 1), (16, 2), (20, 1), (24, 2)] {
            let c = canvas(CmdGlyph::Copy, px, s);
            assert_eq!((c.width, c.height, c.scale()), (px as u32, px as u32, s));
        }
    }

    #[test]
    fn the_glyphs_differ_and_leave_their_corners_clear() {
        let all: Vec<Canvas> = ALL.iter().map(|&g| canvas(g, 16, 1)).collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.pixels, b.pixels, "{:?} is drawn apart", ALL[i]);
            }
        }
        for g in [
            CmdGlyph::Cut,
            CmdGlyph::Delete,
            CmdGlyph::Paste,
            CmdGlyph::PageUp,
            CmdGlyph::PageDown,
            CmdGlyph::ZoomIn,
            CmdGlyph::ActualSize,
        ] {
            let c = canvas(g, 16, 1);
            assert_eq!(
                c.get(15, 0) >> 24,
                0,
                "{g:?}: the top right corner is clear"
            );
        }
    }

    #[test]
    fn page_down_is_page_up_upside_down() {
        for s in [1, 2] {
            let (up, down) = (
                canvas(CmdGlyph::PageUp, 16, s),
                canvas(CmdGlyph::PageDown, 16, s),
            );
            let side = 16 * s as usize;
            let rows = |c: &Canvas| -> Vec<Vec<u32>> {
                c.pixels.chunks(side).map(<[u32]>::to_vec).collect()
            };
            let mut flipped = rows(&down);
            flipped.reverse();
            assert_eq!(rows(&up), flipped, "scale {s}");
        }
    }

    #[test]
    fn rotate_left_is_rotate_right_mirrored_within_rounding() {
        for s in [1, 2] {
            let (left, right) = (
                canvas(CmdGlyph::RotateLeft, 16, s),
                canvas(CmdGlyph::RotateRight, 16, s),
            );
            let side = 16 * s as usize;
            let mirrored = (right.pixels.chunks(side)).flat_map(|row| row.iter().rev());
            for (i, (&a, &b)) in left.pixels.iter().zip(mirrored).enumerate() {
                let near = (0..4).all(|k| (a >> (8 * k) & 0xFF).abs_diff(b >> (8 * k) & 0xFF) <= 8);
                assert!(near, "scale {s}, pixel {i}: {a:08X} against {b:08X}");
            }
        }
    }

    #[test]
    fn curved_and_slanted_edges_are_partly_covered_at_scale_2() {
        for g in [
            CmdGlyph::Cut,
            CmdGlyph::Delete,
            CmdGlyph::ZoomIn,
            CmdGlyph::RotateRight,
        ] {
            let c = canvas(g, 16, 2);
            let partial = (c.pixels.iter())
                .filter(|&&v| (1..0xFF).contains(&(v >> 24)))
                .count();
            assert!(partial > 20, "{g:?}: {partial} partly covered pixels");
        }
    }
}
