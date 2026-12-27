//! The colour picker: a loupe beside the point being picked on a still of the screens, each of its
//! cells one device pixel. It sits below right of the point, on the other side of each axis where
//! it would leave the output.
//!
//! Motion moves the point, the release of the primary button or Enter picks the pixel under it, that
//! of another button or Escape cancels, and the arrow keys nudge the point a device pixel. A tip
//! names the app that a pick is for.

use crate::access::{self, Tree};
use crate::controls::askingapp::AskingApp;
use crate::controls::regionselect::{ModeTip, Parts, mode_tip, parts_said, place_mode};
use crate::controls::tooltip::draw_noted_tip;
use crate::keycap::shown_chord;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::textedit::keysym;
use crate::theme::{Color, Theme, packed};
use accesskit::{NodeId, Role};

/// The loupe's cells a side (odd, so one sits under the point) and the least logical size of each
/// ([`cell`]).
const CELLS: i32 = 9;
const CELL: i32 = 12;
/// The loupe's gap from the point, and the readout strip under the grid.
const GAP: i32 = 20;
const READOUT_H: i32 = 22;

const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::rgb(255, 255, 255);

/// One output as the picker opened: opaque ARGB, row-major, `width` x `height` device pixels
/// showing `logical` px.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Still {
    pub logical: (i32, i32),
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

impl Still {
    /// Clamped into the still.
    pub fn device_point(&self, (x, y): (f64, f64)) -> (i32, i32) {
        let (w, h) = self.pixel_size();
        let along =
            |v: f64, size: f64, device: u32| ((v / size) as i32).clamp(0, device as i32 - 1);
        (along(x, w, self.width), along(y, h, self.height))
    }

    /// In logical px.
    fn pixel_size(&self) -> (f64, f64) {
        let size = |logical: i32, device: u32| f64::from(logical) / f64::from(device);
        (size(self.logical.0, self.width), size(self.logical.1, self.height))
    }

    /// The middle of the device pixel `by` on from the one under `p`, also past the still's edge.
    /// From its corner, steps at a fractional scale would round back into the same pixel.
    pub fn beside(&self, p: (f64, f64), by: (i32, i32)) -> (f64, f64) {
        let ((x, y), (w, h)) = (self.device_point(p), self.pixel_size());
        ((f64::from(x + by.0) + 0.5) * w, (f64::from(y + by.1) + 0.5) * h)
    }

    /// Clamped to the nearest edge.
    pub fn pixel(&self, x: i32, y: i32) -> u32 {
        let x = x.clamp(0, self.width as i32 - 1) as usize;
        let y = y.clamp(0, self.height as i32 - 1) as usize;
        self.pixels[y * self.width as usize + x]
    }

    pub fn sample(&self, p: (f64, f64)) -> u32 {
        let (x, y) = self.device_point(p);
        self.pixel(x, y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorPick {
    /// In logical px; None until the pointer is over the overlay or a key places it.
    point: Option<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    None,
    Redraw,
    Cancel,
    Pick((f64, f64)),
}

impl ColorPick {
    pub fn point(&self) -> Option<(f64, f64)> {
        self.point
    }

    pub fn motion(&mut self, p: (f64, f64)) -> Event {
        self.point = Some(p);
        Event::Redraw
    }

    /// `step` gives the point some device pixels on, None where no screen is. An arrow with no
    /// point yet starts from `middle`.
    pub fn key(
        &mut self,
        sym: u32,
        middle: (f64, f64),
        step: impl FnOnce((f64, f64), (i32, i32)) -> Option<(f64, f64)>,
    ) -> Event {
        let by = match sym {
            keysym::LEFT | keysym::KP_LEFT => (-1, 0),
            keysym::RIGHT | keysym::KP_RIGHT => (1, 0),
            keysym::UP | keysym::KP_UP => (0, -1),
            keysym::DOWN | keysym::KP_DOWN => (0, 1),
            keysym::ESCAPE => return Event::Cancel,
            keysym::RETURN | keysym::KP_ENTER => {
                return self.point.map_or(Event::None, Event::Pick);
            }
            _ => return Event::None,
        };
        step(self.point.unwrap_or(middle), by).map_or(Event::None, |p| self.motion(p))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub loupe: Rect,
    /// The grid's first cell; cell (i, j) is that many cells on from it.
    pub grid: Rect,
    pub center: Rect,
    pub swatch: Rect,
    pub label: Rect,
}

/// The logical size of a loupe's cell at text size `px`: the readout holds every code.
pub fn cell(text: &TextRenderer, px: u32) -> i32 {
    let wide = |c| text.advance(c, false, px);
    let digit = "0123456789ABCDEF".chars().map(wide).max().unwrap_or(0);
    let missing = wide('#') + 6 * digit - layout((0.0, 0.0), (0, 0), CELL).label.width;
    CELL + (missing.max(0) + CELLS - 1) / CELLS
}

/// Beside `point` on an output of logical `size`.
pub fn layout(point: (f64, f64), size: (i32, i32), cell: i32) -> Layout {
    let place = |p: f64, len: i32, room: i32| {
        let p = p as i32;
        if p + GAP + len <= room { p + GAP } else { (p - GAP - len).max(0) }
    };
    let w = CELLS * cell + 2;
    let h = w + READOUT_H;
    parts(Rect::new(place(point.0, w, size.0), place(point.1, h, size.1), w, h), cell)
}

fn parts(loupe: Rect, cell: i32) -> Layout {
    let grid = Rect::new(loupe.x + 1, loupe.y + 1, cell, cell);
    let half = CELLS / 2;
    let center = Rect::new(grid.x + half * cell, grid.y + half * cell, cell, cell);
    let strip = Rect::new(loupe.x + 1, loupe.bottom() - READOUT_H, loupe.width - 2, READOUT_H - 1);
    let swatch = Rect::new(strip.x + 3, strip.y + 3, strip.height - 6, strip.height - 6);
    let label =
        Rect::new(swatch.right() + 6, strip.y, strip.right() - swatch.right() - 6, strip.height);
    Layout { loupe, grid, center, swatch, label }
}

pub fn hex(argb: u32) -> String {
    let [_, r, g, b] = argb.to_be_bytes();
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Fills `c`, of the size of [`layout`]'s loupe at the [`cell`] of `px` and at any scale: a cell is
/// one device pixel of the still at every scale.
pub fn draw(c: &mut Canvas, text: &TextRenderer, px: u32, still: &Still, p: (f64, f64)) {
    let size = cell(text, px);
    let lay = parts(Rect::new(0, 0, c.width as i32, c.height as i32), size);
    let (cx, cy) = still.device_point(p);
    let half = CELLS / 2;
    c.fill_rect(lay.loupe, BLACK);
    for j in 0..CELLS {
        for i in 0..CELLS {
            let cell = Rect::new(lay.grid.x + i * size, lay.grid.y + j * size, size, size);
            c.fill_rect(cell, packed(still.pixel(cx + i - half, cy + j - half)));
        }
    }
    c.ring_t(lay.center.inset(-1), BLACK, BLACK, 1);
    c.ring_t(lay.center, WHITE, WHITE, 1);
    let argb = still.pixel(cx, cy);
    c.fill_rect(lay.swatch, packed(argb));
    c.ring_t(lay.swatch, WHITE, WHITE, 1);
    text.draw(c, lay.label, &hex(argb), false, WHITE, Align::Left, px);
}

fn tip_parts(app: &AskingApp) -> Parts {
    let mode = match app.said().as_str() {
        "" => tr!("colorpick-for-app"),
        app => tr!("colorpick-for", app = app),
    };
    let keys = tr!("colorpick-keys", enter = shown_chord("Enter"), esc = shown_chord("Esc"));
    let id = app.id_under(&mode);
    (mode, id, keys)
}

/// `theme` and `text` are at scale 1, whatever `scale` is.
pub fn tip(
    app: &AskingApp,
    text: &TextRenderer,
    theme: &Theme,
    screen_w: i32,
    scale: i32,
) -> ModeTip {
    mode_tip(&tip_parts(app), text, theme, screen_w, scale)
}

/// `theme` and `text` are at the scale the tip was made for.
pub fn draw_tip(tip: &ModeTip, theme: &Theme, text: &TextRenderer) -> Canvas {
    draw_noted_tip(theme, text, &tip.label, tip.id)
}

/// At the top of an output of `size`, or at its bottom while the point or its `loupe` is at the
/// top.
pub fn tip_rect(tip: &ModeTip, p: (f64, f64), loupe: Rect, size: (i32, i32)) -> Rect {
    let taken = loupe.union(&Rect::new(p.0 as i32, p.1 as i32, 1, 1));
    place_mode(tip.size, Rect::new(0, 0, size.0, size.1), Some(taken), None, false).0
}

/// The tip of a pick for `app` at `r`, which a reader says as the picker opens.
pub fn access_tip(app: &AskingApp, r: Rect, tree: &mut Tree, parent: NodeId) {
    let said = parts_said(&tip_parts(app));
    tree.push(parent, "tip", access::static_text(r, &said, true));
    tree.ask(said);
}

/// A focused colour well named and valued `#rrggbb`: AT-SPI shows a colour well's name, not its
/// value.
pub fn access(
    m: &ColorPick,
    still: &Still,
    size: (i32, i32),
    cell: i32,
    tree: &mut Tree,
    parent: NodeId,
) -> Option<NodeId> {
    let p = m.point?;
    let mut n = access::node(Role::ColorWell, layout(p, size, cell).loupe);
    let value = hex(still.sample(p)).to_lowercase();
    n.set_label(value.as_str());
    n.set_value(value);
    let id = tree.push(parent, "loupe", n);
    tree.set_focus(id);
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::FontConfig;

    /// Pixel (x, y) is 0xff_00_yy_xx.
    fn ramp(logical: (i32, i32), w: u32, h: u32) -> Still {
        let pixels = (0..h).flat_map(|y| (0..w).map(move |x| 0xff00_0000 | (y << 8) | x)).collect();
        Still { logical, width: w, height: h, pixels }
    }

    #[test]
    fn a_point_samples_the_device_pixel_under_it() {
        // A 100x50 output captured at scale 2.
        let s = ramp((100, 50), 200, 100);
        assert_eq!(s.device_point((10.0, 5.0)), (20, 10));
        assert_eq!(s.sample((10.5, 5.0)), 0xff00_0a15);
        assert_eq!(s.device_point((100.0, -3.0)), (199, 0));
        assert_eq!(s.pixel(-5, 500), 0xff00_6300);
    }

    #[test]
    fn steps_reach_every_device_pixel_at_every_scale() {
        for (logical, w) in [(100, 100), (100, 125), (100, 150), (103, 180), (100, 200)] {
            let s = ramp((logical, 10), w, 10);
            let mut p = (0.0, 0.0);
            for x in 0..w as i32 {
                assert_eq!(s.device_point(p), (x, 0), "{w} on {logical}");
                assert_eq!(s.device_point(s.beside(p, (0, 1))), (x, 1));
                p = s.beside(p, (1, 0));
            }
            assert!(p.0 > f64::from(logical), "past the edge: {p:?}");
        }
    }

    #[test]
    fn the_loupe_sits_below_right_and_flips_off_the_edges() {
        let loupe = |(x, y): (i32, i32), screen| layout((x.into(), y.into()), screen, CELL).loupe;
        assert_eq!(loupe((10, 10), (1920, 1080)), Rect::new(30, 30, 110, 132));
        assert_eq!(loupe((1915, 1075), (1920, 1080)), Rect::new(1785, 923, 110, 132));
        // No room either side: pinned to the top-left.
        assert_eq!(loupe((50, 50), (120, 140)), Rect::new(0, 0, 110, 132));
    }

    #[test]
    fn the_readout_holds_every_code_at_each_text_size() {
        let text = TextRenderer::load(&FontConfig::default());
        assert_eq!(cell(&text, 11), CELL);
        for px in [11, 14, 17, 22] {
            let label = layout((10.0, 10.0), (1920, 1080), cell(&text, px)).label;
            for digit in "0123456789ABCDEF".chars() {
                let code = format!("#{}", digit.to_string().repeat(6));
                assert!(text.measure(&code, false, px) <= label.width, "{code} at {px} px");
            }
        }
    }

    #[test]
    fn the_tip_leaves_the_edge_of_the_screen_that_the_point_or_the_loupe_is_at() {
        let app = AskingApp { name: "Paint".into(), id: "org.example.Paint".into() };
        let text = TextRenderer::load(&FontConfig::default());
        let size = (1280, 720);
        let tip = tip(&app, &text, &Theme::default(), size.0, 1);
        let at = |p| tip_rect(&tip, p, layout(p, size, CELL).loupe, size);
        let (top, low) = (at((640.0, 400.0)), at((640.0, 60.0)));
        assert!(top.y < 100 && low.bottom() > 620, "{top:?} {low:?}");
        for (x, y) in [(top.x - 40, 30), (top.right() - 1, top.bottom() - 1), (640, 0)] {
            assert_eq!(at((x.into(), y.into())), low, "at {x}, {y}");
        }
        assert_eq!(at((640.0, 719.0)), top);
    }

    fn lit(c: &Canvas, r: Rect) -> usize {
        let w = c.device_size().0 as i32;
        (r.y..r.bottom())
            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| c.pixels[(y * w + x) as usize] == 0xffff_ffff)
            .count()
    }

    #[test]
    fn the_loupe_shows_the_pixels_round_the_point_with_a_readout() {
        let text = TextRenderer::load(&FontConfig::default());
        let still = ramp((200, 190), 200, 190);
        let mut c = Canvas::new(110, 132);
        draw(&mut c, &text, 11, &still, (40.0, 30.0));
        // Cell (0, 0) is the pixel 4 up and 4 left.
        assert_eq!(c.get(0, 0), 0xff00_0000);
        assert_eq!(c.get(1, 1), 0xff00_1a24);
        assert_eq!(c.get(1 + 8 * CELL + 11, 1 + 8 * CELL + 11), 0xff00_222c);
        // The centre cell's rings, then the point's pixel inside.
        assert_eq!(c.get(49, 49), 0xffff_ffff);
        assert_eq!(c.get(48, 48), 0xff00_0000);
        assert_eq!(c.get(50, 50), 0xff00_1e28);
        // The swatch's ring, then the point's pixel.
        assert_eq!(c.get(4, 113), 0xffff_ffff);
        assert_eq!(c.get(5, 114), 0xff00_1e28);
        assert_eq!(c.get(3, 112), 0xff00_0000);
        let label = Rect::new(25, 110, 84, 21);
        assert!(lit(&c, label) > 20, "the label draws white glyphs");
    }

    #[test]
    fn at_scale_2_a_cell_is_still_one_device_pixel_of_the_still() {
        let text = TextRenderer::load(&FontConfig::default());
        // A 100x95 output captured at scale 2.
        let still = ramp((100, 95), 200, 190);
        let mut c = Canvas::with_scale(110, 132, 2);
        draw(&mut c, &text, 11, &still, (20.0, 15.0));
        let at = |x: i32, y: i32| c.pixels[(y * 220 + x) as usize];
        assert_eq!(c.device_size(), (220, 264));
        assert_eq!(at(1, 1), 0xff00_0000, "the frame is 2 device px");
        // Logical (20, 15) is device (40, 30), so cell (0, 0) is device (36, 26).
        assert_eq!(at(2, 2), 0xff00_1a24);
        assert_eq!(at(25, 25), 0xff00_1a24);
        assert_eq!(at(26, 2), 0xff00_1a25);
        // The centre cell's rings are 2 px each.
        assert_eq!(at(97, 97), 0xff00_0000);
        assert_eq!(at(98, 98), 0xffff_ffff);
        assert_eq!(at(99, 99), 0xffff_ffff);
        assert_eq!(at(100, 100), 0xff00_1e28);
        assert_eq!(at(10, 228), 0xff00_1e28, "the swatch");
        assert!(lit(&c, Rect::new(50, 220, 168, 42)) > 80, "the label at scale 2");
    }

    #[test]
    fn keys_nudge_pick_and_cancel() {
        let mut m = ColorPick::default();
        let still = ramp((100, 50), 200, 100);
        let key = |m: &mut ColorPick, sym| {
            m.key(sym, (50.0, 25.0), |p, by| Some(still.beside(p, by)).filter(|p| p.0 > 0.0))
        };
        assert_eq!(key(&mut m, keysym::RETURN), Event::None);
        assert_eq!(key(&mut m, keysym::RIGHT), Event::Redraw);
        assert_eq!(m.point(), Some((50.75, 25.25)), "from the middle");
        m.motion((0.0, 40.0));
        assert_eq!(key(&mut m, keysym::LEFT), Event::None, "no screen there");
        assert_eq!(key(&mut m, keysym::KP_ENTER), Event::Pick((0.0, 40.0)));
        assert_eq!(key(&mut m, keysym::ESCAPE), Event::Cancel);
    }

    #[test]
    fn the_loupe_reads_as_a_colour_well_of_the_point() {
        let still = ramp((100, 50), 100, 50);
        let mut tree = Tree::window("Pick a colour", (100, 50));
        let mut m = ColorPick::default();
        assert_eq!(access(&m, &still, (100, 50), CELL, &mut tree, access::ROOT), None);
        m.motion((10.0, 20.0));
        let id = access(&m, &still, (100, 50), CELL, &mut tree, access::ROOT).unwrap();
        let n = tree.get(id).unwrap();
        assert_eq!(n.role(), Role::ColorWell);
        assert_eq!(n.value(), Some("#00140a"));
        assert_eq!(n.label(), Some("#00140a"));
        assert_eq!(tree.focus(), id);
    }
}
