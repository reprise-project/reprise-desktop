//! The file dialog's places bar (`reprisefs::places::dialog_places` lists its tiles).

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::draw_disabled_label;
use crate::classic::widgets::{BarHit, ScrollParts, scrollbar_parts};
use crate::controls::iconview::wrap_label;
use crate::controls::scrollbar::{Press, ThumbDrag};
use crate::look::Paint;
use crate::metrics::{ControlMetrics, PlacesMetrics};
use crate::pointer::Axis;
use crate::raster::{Canvas, Rect};
use crate::style::State;
use crate::text::{Align, TextRenderer};
use crate::theme::Color;
use accesskit::{NodeId, Role};

pub const WIDTH: i32 = 87;

pub const TILE_H: i32 = PlacesMetrics::CLASSIC.tile;

/// An icon's side at 100%; [`PlacesMetrics::icon`] at the text size.
pub const ICON_PX: i32 = PlacesMetrics::CLASSIC.icon;

/// The panel's two sunken rings, unscaled.
const BORDER: i32 = 2;

/// The focus mark's gap beside the widest label line, unscaled.
const LABEL_RING_PAD: i32 = 2;

/// `icon: None` draws only the label. A `pinned` tile has its own menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub label: String,
    pub icon: Option<Canvas>,
    pub enabled: bool,
    pub pinned: bool,
}

/// `selected` is the folder shown, `top` the first tile in view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacesBar {
    pub places: Vec<Place>,
    pub selected: Option<usize>,
    pub hot: Option<usize>,
    pub pressed: Option<usize>,
    pub top: usize,
    /// The tile Up and Down moved to; `None` falls back as [`PlacesBar::keyed`] says.
    pub cursor: Option<usize>,
}

/// The tiles' metrics fitted to `r`, the scrollbar when they overflow, and the first tile in view.
fn fitted(pb: &PlacesBar, r: Rect, cm: &ControlMetrics) -> (PlacesMetrics, Option<Rect>, usize) {
    let pm = cm.places.fit(pb.places.len(), r.height);
    let bar = scrolls(pb, r.height, cm).then(|| {
        Rect::new(
            r.right() - BORDER - cm.scroll,
            r.y + BORDER,
            cm.scroll,
            r.height - 2 * BORDER,
        )
    });
    let top = pb.top.min(last_top(pb, &pm, bar, r));
    (pm, bar, top)
}

/// Whether a bar `h` tall needs a scrollbar; a host then widens the bar by it.
pub fn scrolls(pb: &PlacesBar, h: i32, cm: &ControlMetrics) -> bool {
    let n = pb.places.len();
    n as i32 * cm.places.fit(n, h).tile > h
}

fn last_top(pb: &PlacesBar, pm: &PlacesMetrics, bar: Option<Rect>, r: Rect) -> usize {
    match bar {
        Some(_) => pb.places.len().saturating_sub(in_view(pm, r)),
        None => 0,
    }
}

fn in_view(pm: &PlacesMetrics, r: Rect) -> usize {
    (r.height / pm.tile.max(1)).max(1) as usize
}

impl PlacesBar {
    pub fn state(&self, i: usize) -> Option<State> {
        let (selected, hot) = (self.selected == Some(i), self.hot == Some(i));
        match () {
            _ if self.pressed == Some(i) => Some(State::Pressed),
            _ if selected && hot => Some(State::CheckedHot),
            _ if selected => Some(State::Checked),
            _ if hot => Some(State::Hot),
            _ => None,
        }
    }

    /// The tile with the focus mark, which Enter and Space open.
    pub fn keyed(&self) -> Option<usize> {
        let live = |i: &usize| self.places.get(*i).is_some_and(|p| p.enabled);
        (self.cursor.filter(live))
            .or(self.selected.filter(live))
            .or_else(|| (0..self.places.len()).find(live))
    }

    /// The focus mark skips greyed tiles; the selection stays.
    pub fn step(&mut self, down: bool) -> Option<usize> {
        let from = self.keyed()?;
        let live = |i: &usize| self.places[*i].enabled;
        let next = match down {
            true => (from + 1..self.places.len()).find(live),
            false => (0..from).rev().find(live),
        }?;
        self.cursor = Some(next);
        Some(next)
    }

    /// Selects tile `i` and brings the focus mark back to it, as opening a place does.
    pub fn pick(&mut self, i: usize) {
        self.selected = Some(i);
        self.cursor = None;
    }

    /// True when the lit tile changed.
    pub fn hover(&mut self, i: Option<usize>) -> bool {
        let i = i.filter(|&i| self.places.get(i).is_some_and(|p| p.enabled));
        std::mem::replace(&mut self.hot, i) != i
    }

    /// True when the view moved.
    fn scroll_to(&mut self, top: isize, r: Rect, cm: &ControlMetrics) -> bool {
        let (pm, bar, _) = fitted(self, r, cm);
        let most = last_top(self, &pm, bar, r);
        let top = (top.max(0) as usize).min(most);
        std::mem::replace(&mut self.top, top) != top
    }

    /// `by` tiles, down positive. True when the view moved.
    pub fn scroll(&mut self, by: isize, r: Rect, cm: &ControlMetrics) -> bool {
        let top = fitted(self, r, cm).2;
        self.scroll_to(top as isize + by, r, cm)
    }

    /// As little as it takes; true when the view moved.
    pub fn reveal(&mut self, i: usize, r: Rect, cm: &ControlMetrics) -> bool {
        let (pm, _, now) = fitted(self, r, cm);
        let n = in_view(&pm, r);
        let top = if i < now {
            i
        } else if i >= now + n {
            i + 1 - n
        } else {
            now
        };
        self.scroll_to(top as isize, r, cm)
    }

    /// Holds `top` inside the tiles after they or `r` changed.
    pub fn clamp(&mut self, r: Rect, cm: &ControlMetrics) {
        self.scroll_to(self.top as isize, r, cm);
    }

    pub fn bar_press(&mut self, hit: BarHit, r: Rect, cm: &ControlMetrics) -> bool {
        let (pm, _, _) = fitted(self, r, cm);
        let page = in_view(&pm, r) as i64;
        self.scroll(Press::of(hit).by(1, page) as isize, r, cm)
    }

    /// The scrollbar's held `thumb` follows the pointer to `y`; true when the view moved.
    pub fn drag_bar(&mut self, thumb: &ThumbDrag, y: i32, r: Rect, cm: &ControlMetrics) -> bool {
        let shown = in_view(&fitted(self, r, cm).0, r);
        let top = bar_parts(self, r, cm)
            .and_then(|parts| thumb.pos(Axis::Vertical, &parts, (0, y), shown, self.places.len()));
        top.is_some_and(|top| self.scroll_to(top as isize, r, cm))
    }
}

pub fn bar_parts(pb: &PlacesBar, r: Rect, cm: &ControlMetrics) -> Option<ScrollParts> {
    let (pm, bar, top) = fitted(pb, r, cm);
    let n = pb.places.len();
    Some(scrollbar_parts(
        bar?,
        1,
        top,
        in_view(&pm, r),
        n,
        false,
        cm.thumb_min,
    ))
}

/// Each tile's rect cut to `r`, empty when scrolled out. It spans the panel's border, so a click
/// anywhere in the band selects the tile.
pub fn layout(pb: &PlacesBar, r: Rect, cm: &ControlMetrics) -> Vec<Rect> {
    let (pm, bar, top) = fitted(pb, r, cm);
    let w = bar.map_or(r.width, |b| b.x - r.x);
    (0..pb.places.len())
        .map(|i| {
            let y = r.y + (i as i32 - top as i32) * pm.tile;
            Rect::new(r.x, y, w, pm.tile).intersect(&r)
        })
        .collect()
}

pub fn hit(rects: &[Rect], x: i32, y: i32) -> Option<usize> {
    rects.iter().position(|r| r.contains(x, y))
}

pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, pb: &PlacesBar, r: Rect, px: u32) {
    draw_focused(c, text, p, pb, r, false, px);
}

/// [`draw`] with, for `ring`, a dotted rect round [`PlacesBar::keyed`]'s label.
pub fn draw_focused(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    pb: &PlacesBar,
    r: Rect,
    ring: bool,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let ringed = pb.keyed().filter(|_| ring);
    let cm = p.look.controls_at_100().grown(p.text);
    let (pm, bar, top) = fitted(pb, r, &cm);
    let sr = r.scaled(s);
    crate::look::widgets::placesbar::draw_panel(c, p, sr);
    let content_x = sr.x + BORDER * s;
    let content_w = sr.width - 2 * BORDER * s - bar.map_or(0, |b| b.width * s);
    let band_w = sr.width - bar.map_or(0, |b| (b.width + BORDER) * s);
    let step = px as i32 + 2 * s;
    let stride = px as i32 + pm.line_lead * s;
    let inner = Rect::new(
        sr.x,
        sr.y + BORDER * s,
        sr.width,
        sr.height - 2 * BORDER * s,
    );
    let tiles = |c: &mut Canvas| {
        for (i, place) in pb.places.iter().enumerate().skip(top) {
            let tile_y = sr.y + (i - top) as i32 * pm.tile * s;
            if tile_y >= sr.bottom() {
                break;
            }
            let tile_h = pm.tile * s;
            if let Some(state) = pb.state(i) {
                let band = Rect::new(sr.x, tile_y, band_w, tile_h);
                crate::look::widgets::placesbar::draw_tile(c, p, band, state);
            }
            if let Some(icon) = &place.icon {
                // In `c`'s units, as `icon.width` is: a program's scaled canvas draws at s = 1.
                let side = pm.icon * s;
                let shrunk =
                    (icon.width as i32 > side).then(|| icon.resample_box(side as u32, side as u32));
                let icon = shrunk.as_ref().unwrap_or(icon);
                let ix = content_x + (content_w - icon.width as i32) / 2;
                let iy = tile_y + pm.icon_top * s;
                // The panel is art: read the ground under the icon's middle.
                let (mx, my) = (ix + icon.width as i32 / 2, iy + icon.height as i32 / 2);
                let mid = (c.bounds().contains(mx, my).then(|| c.get(mx, my)))
                    .filter(|p| p >> 24 == 0xff);
                let ground = mid.map_or(cs.button_face, |p| {
                    Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8)
                });
                let icon = &*crate::icon::on_ground(icon, ground, cs.button_text, s);
                if place.enabled {
                    c.blit_over(ix, iy, icon);
                } else {
                    c.blit_over_faded(ix, iy, icon, 1, 2);
                }
            }
            let max_w = content_w - 4 * s;
            let lines = wrap_label(text, &place.label, max_w, px);
            let label_y = tile_y + (pm.icon_top + pm.icon + pm.label_gap) * s;
            if ringed == Some(i)
                && let Some(w) = lines.iter().map(|l| text.measure(l, false, px)).max()
            {
                let pad = LABEL_RING_PAD * s;
                let h = (lines.len() as i32 - 1) * stride + step;
                let ring = Rect::new(
                    content_x + (content_w - w) / 2 - pad,
                    label_y - s,
                    w + 2 * pad,
                    h + 2 * s,
                );
                let band = Rect::new(sr.x, tile_y, band_w, tile_h);
                crate::look::widgets::draw_focus_ring(c, p, ring.intersect(&band), cs.button_text);
            }
            for (j, line) in lines.iter().enumerate() {
                let ly = label_y + j as i32 * stride;
                let lr = Rect::new(content_x, ly, content_w, step);
                let lr = text.ink_box(lr, line, false, px, c.scale());
                if place.enabled {
                    text.draw(c, lr, line, false, cs.button_text, Align::Center, px);
                } else {
                    // Etched: gray_text equals this panel's button_shadow fill.
                    draw_disabled_label(c, text, p, lr, line, Align::Center, px);
                }
            }
        }
    };
    // Only a scrolled bar cuts its tiles at the border: a fitted one's last band may touch it.
    match bar {
        Some(_) => c.with_clip(inner, tiles),
        None => tiles(c),
    }
    if let Some(bar) = bar {
        let n = pb.places.len();
        let shown = in_view(&pm, r);
        crate::look::widgets::draw_scrollbar(c, p, bar.scaled(s), top, shown, n, None);
    }
}

/// How far the lowest label runs past its tile's bottom, in px at 1x: for an audit.
pub fn overflow(pb: &PlacesBar, text: &TextRenderer, r: Rect, cm: &ControlMetrics, px: u32) -> i32 {
    let (pm, bar, _) = fitted(pb, r, cm);
    let max_w = r.width - 2 * BORDER - 4 - bar.map_or(0, |b| b.width);
    let step = px as i32 + 2;
    let stride = px as i32 + pm.line_lead;
    pb.places
        .iter()
        .map(|place| {
            let lines = wrap_label(text, &place.label, max_w, px).len() as i32;
            let label = (lines - 1) * stride + step;
            pm.icon_top + pm.icon + pm.label_gap + label - pm.tile
        })
        .max()
        .unwrap_or(0)
}

/// Returns the node with the focus when the bar has it: [`PlacesBar::keyed`]'s place, else the bar.
pub fn access(
    pb: &PlacesBar,
    r: Rect,
    cm: &ControlMetrics,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let mut n = access::named(Role::ListBox, r, &tr!("placesbar-name"));
    access::focusable(&mut n, true);
    let id = tree.push(parent, key, n);
    let mut focus = id;
    let keyed = pb.keyed();
    for (i, (place, tile)) in pb.places.iter().zip(layout(pb, r, cm)).enumerate() {
        let mut o = access::titled(Role::ListBoxOption, tile, &place.label);
        if !place.enabled {
            o.set_disabled();
        }
        o.set_selected(pb.selected == Some(i));
        let oid = tree.push(id, i, o);
        if keyed == Some(i) {
            focus = oid;
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, Theme};

    #[test]
    fn a_disabled_tile_etches_its_label() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;
        assert_eq!(
            cs.gray_text.argb(),
            cs.button_shadow.argb(),
            "the premise: flat grey would be invisible here"
        );
        let mut pb = sample();
        pb.places[0].enabled = false;
        let r = Rect::new(0, 0, WIDTH, 5 * TILE_H);
        let mut c = Canvas::new(WIDTH as u32, (5 * TILE_H) as u32);
        draw(&mut c, &text, &classic_paint(cs, 1), &pb, r, px);
        let rects = layout(&pb, r, &ControlMetrics::CLASSIC);
        // The label area only: the panel's sunken border is `button_hilight` too.
        let band = |t: Rect| {
            let (mut hilight, mut ink) = (0, 0);
            for y in (t.y + PlacesMetrics::CLASSIC.icon_top + ICON_PX)..t.bottom() {
                for x in (t.x + BORDER)..(t.right() - BORDER) {
                    let p = c.get(x, y);
                    if p == cs.button_hilight.argb() {
                        hilight += 1;
                    } else if p == cs.button_text.argb() {
                        ink += 1;
                    }
                }
            }
            (hilight, ink)
        };
        let (disabled_hilight, disabled_ink) = band(rects[0]);
        let (enabled_hilight, enabled_ink) = band(rects[1]);
        assert!(
            disabled_hilight > 0,
            "the disabled label's white copy is what makes it readable"
        );
        assert_eq!(disabled_ink, 0, "and none of it is drawn in button_text");
        assert!(enabled_ink > 0, "an enabled tile draws its label normally");
        assert_eq!(enabled_hilight, 0, "and needs no white copy");
    }

    #[test]
    fn tiles_stack_down_the_bar() {
        const EXPECTED_TILE_H: i32 = 65;
        const EXPECTED_WIDTH: i32 = 87;
        let pb = sample();
        let r = Rect::new(0, 0, EXPECTED_WIDTH, 5 * EXPECTED_TILE_H);
        let rects = layout(&pb, r, &ControlMetrics::CLASSIC);
        assert_eq!(rects.len(), 5);
        assert_eq!(rects[0].height, EXPECTED_TILE_H);
        assert_eq!(rects[1].y, rects[0].bottom());
        assert_eq!(rects[4].bottom(), r.bottom());
    }

    #[test]
    fn the_selected_tile_is_sunken() {
        const EXPECTED_BORDER: i32 = 2;
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;
        let mut pb = sample();
        pb.selected = Some(2);
        let r = Rect::new(0, 0, WIDTH, 5 * TILE_H);
        let mut c = Canvas::new(WIDTH as u32, (5 * TILE_H) as u32);
        draw(&mut c, &text, &classic_paint(cs, 1), &pb, r, px);
        let rects = layout(&pb, r, &ControlMetrics::CLASSIC);
        let t = rects[2];
        assert_eq!(
            c.get(t.x + EXPECTED_BORDER, t.y),
            cs.button_dk_shadow.argb(),
            "the frame's top-left corner"
        );
        assert_eq!(
            c.get(t.right() - EXPECTED_BORDER - 1, t.bottom() - 1),
            cs.button_hilight.argb(),
            "the frame's bottom-right corner"
        );
        let u = rects[0];
        assert_eq!(
            c.get(u.x + EXPECTED_BORDER, u.y),
            cs.button_shadow.argb(),
            "an unselected tile stays plain fill"
        );
    }

    #[test]
    fn hit_picks_the_tile() {
        let pb = sample();
        let r = Rect::new(0, 0, WIDTH, 5 * TILE_H);
        let rects = layout(&pb, r, &ControlMetrics::CLASSIC);
        assert_eq!(hit(&rects, 4, rects[0].y + 2), Some(0));
        assert_eq!(hit(&rects, 4, rects[3].y + 2), Some(3));
        assert_eq!(hit(&rects, 4, r.bottom() + 5), None);
    }

    #[test]
    fn blues_tiles_are_67_px_with_the_icon_5_px_down() {
        use crate::theme::Color;
        const ICON: Color = Color::rgb(1, 2, 3);
        let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
        let text = TextRenderer::load(&theme.fonts);
        let mut pb = sample();
        let mut icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        icon.fill_rect(icon.bounds(), ICON);
        for p in &mut pb.places {
            p.icon = Some(icon.clone());
        }
        let r = Rect::new(0, 0, WIDTH, 338);
        let rects = layout(&pb, r, &theme.look.controls_at_100());
        assert_eq!(rects[1], Rect::new(0, 67, WIDTH, 67));
        let mut c = Canvas::new(WIDTH as u32, 338);
        draw(&mut c, &text, &theme.paint(), &pb, r, theme.fonts.size_px);
        let x = WIDTH / 2;
        for (y, want) in [(4, false), (5, true), (36, true), (37, false)] {
            for tile in [0, 1, 4] {
                let y = tile * 67 + y;
                assert_eq!(c.get(x, y) == ICON.argb(), want, "tile {tile} row {y}");
            }
        }
        let px = theme.fonts.size_px;
        let max_w = WIDTH - 2 * BORDER - 4;
        assert!(
            (pb.places.iter()).any(|p| wrap_label(&text, &p.label, max_w, px).len() == 2),
            "a label wraps onto two lines"
        );
        let cm = theme.look.controls_at_100();
        assert!(
            overflow(&pb, &text, r, &cm, px) <= 0,
            "two-line labels fit a 67 px tile"
        );
    }

    #[test]
    fn a_bar_short_of_the_last_label_scrolls_and_draws_nothing_below_it() {
        let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
        let cm = theme.look.controls_at_100();
        let text = TextRenderer::load(&theme.fonts);
        let mut pb = sample();
        let icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        for p in &mut pb.places {
            p.icon = Some(icon.clone());
        }
        let pm = cm.places;
        let r = Rect::new(0, 0, WIDTH, 4 * pm.tile + pm.icon_top + pm.icon + 4);
        assert!(
            bar_parts(&pb, r, &cm).is_some(),
            "the fifth label needs a scrollbar"
        );
        let mut c = Canvas::new(WIDTH as u32, (r.height + 20) as u32);
        draw(&mut c, &text, &theme.paint(), &pb, r, theme.fonts.size_px);
        for y in r.bottom()..r.bottom() + 20 {
            for x in 0..WIDTH {
                assert_eq!(c.get(x, y), 0, "nothing at ({x}, {y}), under the bar");
            }
        }
    }

    #[test]
    fn a_scale_2_canvas_draws_a_scale_2_icon_its_full_32_px() {
        use crate::theme::Color;
        const ICON: Color = Color::rgb(1, 2, 3);
        let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
        let text = TextRenderer::load(&theme.fonts);
        let mut pb = sample();
        let mut icon = Canvas::with_scale(ICON_PX as u32, ICON_PX as u32, 2);
        icon.fill_rect(icon.bounds(), ICON);
        pb.places[0].icon = Some(icon);
        let r = Rect::new(0, 0, WIDTH, 338);
        let mut c = Canvas::with_scale(WIDTH as u32, 338, 2);
        draw(&mut c, &text, &theme.paint(), &pb, r, theme.fonts.size_px);
        let lit = |y: i32| (0..WIDTH).filter(|&x| c.get(x, y) == ICON.argb()).count();
        assert_eq!([lit(4), lit(5), lit(36), lit(37)], [0, 32, 32, 0]);
    }

    #[test]
    fn a_tile_shows_held_then_selected_then_lit() {
        let mut pb = sample();
        pb.places[4].enabled = false;
        assert_eq!(pb.state(0), None);
        assert!(pb.hover(Some(0)), "lighting a place is a change");
        assert!(!pb.hover(Some(0)), "lighting it again is not");
        assert_eq!(pb.state(0), Some(State::Hot));
        pb.selected = Some(0);
        assert_eq!(pb.state(0), Some(State::CheckedHot));
        assert!(pb.hover(Some(1)));
        assert_eq!(pb.state(0), Some(State::Checked));
        assert_eq!(pb.state(1), Some(State::Hot));
        pb.pressed = Some(1);
        assert_eq!(pb.state(1), Some(State::Pressed));
        assert!(pb.hover(Some(4)), "a greyed place does not light");
        assert_eq!(pb.hot, None);
        assert!(!pb.hover(None));
    }

    #[test]
    fn classic_leaves_a_lit_tile_plain() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let r = Rect::new(0, 0, WIDTH, 5 * TILE_H);
        let draw_with = |hot| {
            let mut c = Canvas::new(WIDTH as u32, (5 * TILE_H) as u32);
            let pb = PlacesBar { hot, ..sample() };
            draw(&mut c, &text, &classic_paint(&theme.colors, 1), &pb, r, 11);
            c
        };
        assert_eq!(draw_with(Some(1)).pixels, draw_with(None).pixels);
    }

    #[test]
    fn glass_tiles_are_61_px_with_the_icon_2_px_down() {
        use crate::theme::Color;
        const ICON: Color = Color::rgb(1, 2, 3);
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let cm = theme.look.controls_at_100();
        let pm = cm.places;
        assert_eq!((pm.tile, pm.icon_top, pm.label_gap), (61, 2, 1));
        let text = TextRenderer::load(&theme.fonts);
        let mut pb = sample();
        let mut icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        icon.fill_rect(icon.bounds(), ICON);
        for p in &mut pb.places {
            p.icon = Some(icon.clone());
        }
        let r = Rect::new(0, 0, WIDTH, 5 * 61);
        assert_eq!(layout(&pb, r, &cm)[1], Rect::new(0, 61, WIDTH, 61));
        let px = theme.fonts.size_px;
        assert!(overflow(&pb, &text, r, &cm, px) <= 0, "two-line labels fit");
        let mut c = Canvas::new(WIDTH as u32, (5 * 61) as u32);
        draw(&mut c, &text, &theme.paint(), &pb, r, px);
        let x = WIDTH / 2;
        for (y, want) in [(1, false), (2, true), (33, true), (34, false)] {
            for tile in [0, 1, 4] {
                let y = tile * 61 + y;
                assert_eq!(c.get(x, y) == ICON.argb(), want, "tile {tile} row {y}");
            }
        }
    }

    #[test]
    fn at_200_percent_the_icon_grows_and_the_label_sits_under_it() {
        use crate::theme::{Color, TextUnits};
        const ICON: Color = Color::rgb(1, 2, 3);
        let u = TextUnits::new(22, 11);
        let theme = Theme::default();
        let p = Paint {
            text: u,
            ..classic_paint(&theme.colors, 1)
        };
        let cm = p.look.controls_at_100().grown(u);
        let pm = cm.places;
        assert_eq!((pm.tile, pm.icon), (127, 64));
        let text = TextRenderer::load(&FontConfig::default());
        let mut pb = sample();
        let mut icon = Canvas::new(64, 64);
        icon.fill_rect(icon.bounds(), ICON);
        for place in &mut pb.places {
            place.icon = Some(icon.clone());
        }
        let (w, h) = (2 * WIDTH, 5 * pm.tile);
        let r = Rect::new(0, 0, w, h);
        let mut c = Canvas::new(w as u32, h as u32);
        draw(&mut c, &text, &p, &pb, r, 22);
        let x = w / 2;
        for (y, want) in [(2, false), (3, true), (66, true), (67, false)] {
            assert_eq!(c.get(x, 127 + y) == ICON.argb(), want, "row {y}");
        }
        let ink = |y: i32| (0..w).any(|x| c.get(x, y) == theme.colors.button_text.argb());
        let label_top = (127..2 * 127)
            .find(|&y| ink(y))
            .expect("the label is drawn");
        assert!(
            label_top >= 127 + 3 + 64 + 3,
            "the label starts at {label_top}, under the icon"
        );
        assert!(
            overflow(&pb, &text, r, &cm, 22) <= 0,
            "the labels fit their tiles"
        );

        let squeezed = PlacesMetrics {
            tile: 100,
            icon: 37,
            ..pm
        };
        assert_eq!(pm.fit(5, 500), squeezed, "five tiles in 500 px");
        assert_eq!(pm.fit(5, 10).icon, 32, "never under 32 px");
        let mut c = Canvas::new(w as u32, 500);
        draw(&mut c, &text, &p, &pb, Rect::new(0, 0, w, 500), 22);
        let red = (0..w).filter(|&x| c.get(x, 100 + 3) == ICON.argb()).count();
        assert_eq!(red, 37, "a squeezed tile draws its icon at 37 px");
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_placesbar_blue() {
        let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
        let text = TextRenderer::load(&theme.fonts);
        let mut c = Canvas::new(WIDTH as u32, 338);
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &sample(),
            Rect::new(0, 0, WIDTH, 338),
            theme.fonts.size_px,
        );
        crate::raster::write_preview(&c, "placesbar-blue-preview.png");
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_placesbar_glass() {
        let mut icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
        icon.fill_rect(
            Rect::new(3, 5, 26, 22),
            crate::theme::Color::rgb(0xE8, 0xC0, 0x50),
        );
        let mut pb = PlacesBar {
            selected: Some(2),
            hot: Some(0),
            pressed: Some(3),
            ..sample()
        };
        for p in &mut pb.places {
            p.icon = Some(icon.clone());
        }
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let text = TextRenderer::load(&theme.fonts);
        let r = Rect::new(0, 0, WIDTH, 5 * 61);
        let mut out = Canvas::new(WIDTH as u32, r.height as u32);
        draw(&mut out, &text, &theme.paint(), &pb, r, theme.fonts.size_px);
        crate::raster::write_preview(&out, "placesbar-glass-preview.png");
    }

    #[test]
    fn the_labels_keep_their_ink_at_every_text_size_and_scale() {
        use crate::theme::{TextUnits, text_px};
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &Theme::default().colors;
        let mut pb = sample();
        pb.places[0].enabled = false;
        let mut cut = Vec::new();
        for pct in [100, 125, 150, 175, 200] {
            let px = text_px(11, pct);
            let u = TextUnits::new(px, 11);
            let tile = ControlMetrics::CLASSIC.grown(u).places.tile;
            let r = Rect::new(0, 0, 2 * WIDTH, 5 * tile);
            for (s, by_canvas) in [(1, false), (2, false), (2, true)] {
                let (ps, cs_) = if by_canvas { (1, s) } else { (s, 1) };
                let p = Paint {
                    text: u,
                    ..classic_paint(cs, ps)
                };
                let (w, h) = (r.width * ps, r.height * ps);
                let mut c = Canvas::with_scale(w as u32, h as u32, cs_);
                let ((), cuts) = crate::pins::clipped_ink(|| {
                    draw(&mut c, &text, &p, &pb, r, px * ps as u32);
                });
                cut.extend(
                    cuts.into_iter()
                        .map(|c| (pct, s, by_canvas, c.text, c.rows)),
                );
            }
        }
        assert_eq!(
            cut,
            Vec::new(),
            "(text size, scale, by the canvas, line, ink rows cut)"
        );
    }

    fn sample() -> PlacesBar {
        PlacesBar {
            places: [
                "My Recent Documents",
                "Desktop",
                "My Documents",
                "My Computer",
                "My Network Places",
            ]
            .iter()
            .map(|l| Place {
                label: (*l).into(),
                icon: None,
                enabled: true,
                pinned: false,
            })
            .collect(),
            ..PlacesBar::default()
        }
    }

    #[test]
    fn a_scrolled_bar_made_wider_by_its_scrollbar_keeps_its_labels_whole() {
        let text = TextRenderer::load(&FontConfig::default());
        for pct in [100, 150, 200] {
            let theme = Theme::default().with_form_text(pct);
            let cm = ControlMetrics::CLASSIC.grown(theme.text);
            let mut pb = with_pins(3);
            pb.places[0].label = "Documents".into();
            let h = theme.text.len(300);
            assert!(scrolls(&pb, h, &cm), "the premise: the tiles overflow");
            let r = Rect::new(0, 0, theme.text.len(WIDTH) + cm.scroll, h);
            let bar = fitted(&pb, r, &cm).1.expect("a scrollbar");
            let max_w = r.width - 2 * BORDER - 4 - bar.width;
            let lines = wrap_label(&text, "Documents", max_w, theme.fonts.size_px);
            assert_eq!(lines, ["Documents"], "{pct}%");
        }
    }

    /// The six built-in tiles and `pins` pinned folders, the last pinned one missing.
    fn with_pins(pins: usize) -> PlacesBar {
        let mut pb = sample();
        pb.places.push(Place {
            label: "Computer".into(),
            enabled: true,
            ..Place::default()
        });
        for i in 0..pins {
            pb.places.push(Place {
                label: format!("Pin {i}"),
                enabled: i + 1 < pins,
                pinned: true,
                ..Place::default()
            });
        }
        pb
    }

    const BAR: Rect = Rect::new(0, 0, WIDTH, 403);

    #[test]
    fn pins_past_the_built_in_tiles_scroll_under_a_bar() {
        let cm = ControlMetrics::CLASSIC;
        let mut pb = with_pins(4);
        let rects = layout(&pb, BAR, &cm);
        let bar_x = WIDTH - BORDER - cm.scroll;
        assert_eq!(
            rects[0],
            Rect::new(0, 0, bar_x, 65),
            "tiles stop at the bar"
        );
        assert_eq!(
            rects[6],
            Rect::new(0, 390, bar_x, 13),
            "the seventh shows cut"
        );
        assert!(rects[7].is_empty(), "the eighth is out of view");
        let parts = bar_parts(&pb, BAR, &cm).expect("a scrollbar");
        assert_eq!(parts.back.x, bar_x);

        assert!(pb.scroll(1, BAR, &cm));
        assert_eq!(pb.top, 1);
        assert!(layout(&pb, BAR, &cm)[0].is_empty());
        assert!(pb.scroll(100, BAR, &cm));
        assert_eq!(pb.top, 4, "ten tiles, six in view");
        assert!(!pb.scroll(1, BAR, &cm));
        assert!(pb.reveal(0, BAR, &cm));
        assert_eq!(pb.top, 0);
        assert!(pb.reveal(8, BAR, &cm));
        assert_eq!(pb.top, 3, "the ninth tile ends the view");
        assert!(pb.bar_press(BarHit::PageBack, BAR, &cm));
        assert_eq!(pb.top, 0);
        assert!(pb.bar_press(BarHit::Forward, BAR, &cm));
        assert_eq!(pb.top, 1);

        pb.places.truncate(6);
        assert_eq!(
            layout(&pb, BAR, &cm)[0],
            Rect::new(0, 0, WIDTH, 65),
            "unpinned down to the built-in tiles, the bar shows from the first again"
        );
        pb.clamp(BAR, &cm);
        assert_eq!(pb.top, 0, "nothing to scroll once they fit");
        let blue = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let blue = blue.look.controls_at_100();
        assert!(
            bar_parts(&pb, BAR, &blue).is_none(),
            "Blue's six built-in tiles fit the bar whole"
        );
        let short = Rect::new(0, 0, WIDTH, 5 * 65);
        assert!(
            bar_parts(&pb, short, &cm).is_some(),
            "built-in tiles taller than the bar scroll too"
        );
        assert!(bar_parts(&pb, BAR, &cm).is_none());
        assert_eq!(layout(&pb, BAR, &cm)[0].width, WIDTH);
    }

    use crate::pins::fnv;

    /// Labels are left blank so the pins hold under any font.
    #[test]
    fn a_scrolled_bar_draws_its_tiles_and_scrollbar_in_every_interface() {
        use crate::interface::Interface;
        use crate::theme::Color;
        const ICON: Color = Color::rgb(0xE8, 0xC0, 0x50);
        let mut got = Vec::new();
        let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
        for (i, scale) in looks.into_iter().flat_map(|i| [(i, 1), (i, 2)]) {
            let theme = crate::interfaces::theme_for(i).scaled(scale);
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let cm = p.look.controls_at_100().grown(p.text);
            let mut pb = with_pins(3);
            let mut icon = Canvas::new((ICON_PX * scale) as u32, (ICON_PX * scale) as u32);
            icon.fill_rect(icon.bounds(), ICON);
            for place in &mut pb.places {
                place.label.clear();
                place.icon = Some(icon.clone());
            }
            pb.selected = Some(7);
            pb.scroll(100, BAR, &cm);
            assert_eq!(pb.top, 9 - (403 / cm.places.tile) as usize, "{i:?}@{scale}");
            let mut c = Canvas::new((WIDTH * scale) as u32, (403 * scale) as u32);
            draw(&mut c, &text, &p, &pb, BAR, theme.fonts.size_px);
            let bar = bar_parts(&pb, BAR, &cm).expect("a scrollbar");
            let thumb = bar.thumb.expect("a thumb");
            assert!(
                thumb.y > bar.track.y,
                "{i:?}@{scale}: scrolled down, the thumb is low"
            );
            let tile = layout(&pb, BAR, &cm)[pb.top];
            assert_eq!(tile.y, 0, "{i:?}@{scale}");
            let ink = c.get((tile.x + tile.width / 2) * scale, (tile.y + 10) * scale);
            assert_eq!(
                ink,
                ICON.argb(),
                "{i:?}@{scale}: the first tile in view tops it"
            );
            got.push((format!("{i:?} @{scale}"), fnv(&c)));
        }
        crate::pins::check("controls/places_bar_scrolled", &got);
    }

    #[test]
    fn the_marked_tile_rings_its_label_in_every_interface() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
        for (i, scale) in looks.into_iter().flat_map(|i| [(i, 1), (i, 2)]) {
            let theme = crate::interfaces::theme_for(i).scaled(scale);
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let cm = p.look.controls_at_100().grown(p.text);
            let pb = PlacesBar {
                selected: Some(2),
                cursor: Some(3),
                ..sample()
            };
            let r = Rect::new(0, 0, WIDTH, 5 * cm.places.tile);
            let paint = |ring| {
                let mut c = Canvas::new((WIDTH * scale) as u32, (r.height * scale) as u32);
                draw_focused(&mut c, &text, &p, &pb, r, ring, theme.fonts.size_px);
                c
            };
            let (plain, marked) = (paint(false), paint(true));
            let tiles = layout(&pb, r, &cm);
            let changed: Vec<usize> = (0..tiles.len())
                .filter(|&t| {
                    let band = tiles[t].scaled(scale);
                    (band.y..band.bottom()).any(|y| {
                        (band.x..band.right()).any(|x| plain.get(x, y) != marked.get(x, y))
                    })
                })
                .collect();
            assert_eq!(changed, [3], "{i:?}@{scale}: only the marked tile changes");
            got.push((format!("{i:?} @{scale}"), fnv(&marked)));
        }
        crate::pins::check("controls/places_bar_focused", &got);
    }

    #[test]
    fn the_focus_mark_steps_over_greyed_tiles_and_leaves_the_selection() {
        let mut pb = sample();
        pb.places[1].enabled = false;
        assert_eq!(
            pb.keyed(),
            Some(0),
            "nothing selected marks the first live tile"
        );
        pb.selected = Some(2);
        assert_eq!(pb.keyed(), Some(2), "else the selected one");
        assert_eq!(pb.step(false), Some(0), "Up skips the greyed tile");
        assert_eq!(pb.step(false), None, "and stops at the top");
        assert_eq!(pb.step(true), Some(2));
        assert_eq!(pb.selected, Some(2), "the selection stays");
        pb.pick(4);
        assert_eq!((pb.selected, pb.keyed()), (Some(4), Some(4)));
    }

    /// Labels are left blank so the pins hold under any font.
    #[test]
    fn a_dark_glyph_reads_on_every_blue_twins_bar() {
        use crate::icon::testing::{dark_glyph, drawn_contrast};
        let mut got = Vec::new();
        for v in crate::blue::Variant::ALL {
            for scale in [1, 2] {
                let theme = crate::interfaces::blue_theme_in(v, true).scaled(scale);
                let text = TextRenderer::stub(theme.fonts.size_px, |_| 6);
                let p = theme.paint();
                let r = Rect::new(0, 0, WIDTH, 338);
                for selected in [None, Some(0)] {
                    let mut bare = sample();
                    bare.selected = selected;
                    for place in &mut bare.places {
                        place.label.clear();
                    }
                    let mut pb = bare.clone();
                    pb.places[0].icon = Some(dark_glyph(ICON_PX * scale, 1));
                    let canvas = || Canvas::new((WIDTH * scale) as u32, (338 * scale) as u32);
                    let (mut before, mut after) = (canvas(), canvas());
                    draw(&mut before, &text, &p, &bare, r, theme.fonts.size_px);
                    draw(&mut after, &text, &p, &pb, r, theme.fonts.size_px);
                    let k = drawn_contrast(&before, &after);
                    assert!(k >= 3.0, "{v:?}@{scale} {selected:?}: reads at {k:.2}:1");
                    got.push((format!("{v:?} @{scale} {selected:?}"), fnv(&after)));
                }
            }
        }
        crate::pins::check("controls/places_bar_dark_glyph", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_placesbar_pinned() {
        use crate::interface::Interface;
        let mut out = Canvas::new((3 * WIDTH + 20) as u32, 403);
        for (k, i) in [Interface::Classic, Interface::Blue, Interface::Glass]
            .into_iter()
            .enumerate()
        {
            let theme = crate::interfaces::theme_for(i);
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let cm = p.look.controls_at_100().grown(p.text);
            let mut pb = with_pins(3);
            let mut icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
            icon.fill_rect(
                Rect::new(3, 5, 26, 22),
                crate::theme::Color::rgb(0xE8, 0xC0, 0x50),
            );
            for place in &mut pb.places {
                place.icon = Some(icon.clone());
            }
            pb.selected = Some(6);
            pb.scroll(1, BAR, &cm);
            let r = Rect::new(k as i32 * (WIDTH + 10), 0, WIDTH, 403);
            draw(&mut out, &text, &p, &pb, r, theme.fonts.size_px);
        }
        crate::raster::write_preview(&out, "placesbar-pinned-preview.png");
    }
}
