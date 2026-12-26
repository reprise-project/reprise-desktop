//! A caption tab through the style's [`crate::style::CaptionTabLook`]: rounded boxes laid over the
//! caption band, alpha and all, so they work on opaque bands and on glass. Rects are device px,
//! already scaled by `s`.

use crate::frame::CaptionTab;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{GlowMask, SHADOW_OFF, Style};
use crate::text::TextRenderer;
use crate::theme::Color;

const RADIUS: i32 = 3;
/// A side of the close box, design px.
pub const CLOSE: i32 = 14;

pub fn draw_caption_tab(
    st: &Style,
    c: &mut Canvas,
    text: &TextRenderer,
    r: Rect,
    tab: &CaptionTab,
    window_active: bool,
    s: i32,
) -> bool {
    let Some(l) = st.caption_tabs else {
        return false;
    };
    let radius = RADIUS * s;
    let fill = if tab.ghost {
        l.ghost
    } else if tab.selected {
        l.selected
    } else if tab.ptr != Interaction::Idle {
        l.hot
    } else {
        l.rest
    };
    lay(c, r, radius, 0, fill);
    if tab.selected || tab.ghost {
        lay(c, r, radius, s, l.outline);
    }
    let spec = &st.caption_text;
    let ink = match (tab.selected || tab.ghost, window_active) {
        (true, true) => spec.color,
        (true, false) => spec.inactive,
        (false, true) => l.other_ink.0,
        (false, false) => l.other_ink.1,
    };
    let mut x = r.x + 3 * s;
    if let Some(icon) = tab.icon {
        let (iw, ih) = icon.device_size();
        let at = (x, r.y + (r.height - ih as i32) / 2);
        let icon = crate::icon::on_canvas(icon, c, at, ink, s);
        c.blit_over(at.0, at.1, &icon);
        x += iw as i32 + 4 * s;
    }
    let end = tab.close.map_or(r.right() - 4 * s, |(b, _)| b.x - 2 * s);
    let room = Rect::new(x, r.y, (end - x).max(0), r.height);
    let size = spec.size_px * s as u32;
    let bold = spec.bold && tab.selected;
    let title = text.ellipsize(tab.title, room.width, bold, size);
    if let Some(baseline) = text.baseline(room, bold, size) {
        // The title's own glow, for a tab's wash is too thin to part it from every backdrop.
        if let Some(glow) = st.caption_title.glow.filter(|_| room.width > 0) {
            let (w, h) = (r.width as usize, r.height as usize);
            let coverage = Canvas::new(w as u32, h as u32).ink_coverage(|m, white| {
                let at = Rect::new(room.x - r.x, 0, room.width, r.height);
                text.inked().draw_run(m, at.x, baseline - r.y, at, &title, bold, white, size);
            });
            let alpha = (glow.alpha)(&GlowMask {
                coverage: &coverage,
                width: w,
                height: h,
                rows: (0, h),
                active: window_active,
                scale: s,
            });
            c.blit_mask(r.x, r.y, w, h, &alpha, glow.color, true, r);
        }
        if let Some(shadow) = spec.shadow.filter(|_| tab.selected && window_active) {
            let clip = Rect::new(
                room.x + SHADOW_OFF * s,
                room.y + SHADOW_OFF * s,
                room.width,
                room.height,
            );
            text.draw_run(
                c,
                clip.x,
                baseline + SHADOW_OFF * s,
                clip.intersect(&room),
                &title,
                bold,
                shadow,
                size,
            );
        }
        text.draw_run(c, room.x, baseline, room, &title, bold, ink, size);
    }
    if let Some((b, ptr)) = tab.close {
        let back = match ptr {
            Interaction::Idle => None,
            Interaction::Hot => Some(l.close_hot),
            Interaction::Pressed => Some((Color::rgb(0, 0, 0), 0x30)),
        };
        if let Some(back) = back {
            lay(c, b, 2 * s, 0, back);
        }
        draw_cross(c, b, s, ink);
    }
    true
}

/// `ring` > 0 lays only a line that thick round the edge.
fn lay(c: &mut Canvas, r: Rect, radius: i32, ring: i32, (color, alpha): (Color, u8)) {
    if alpha == 0 || r.is_empty() {
        return;
    }
    let inner = Rect::new(r.x + ring, r.y + ring, r.width - 2 * ring, r.height - 2 * ring);
    let inner_radius = (radius - ring).max(0);
    let (w, h) = (r.width as usize, r.height as usize);
    let mut mask = vec![0u8; w * h];
    for y in 0..r.height {
        for x in 0..r.width {
            let (px, py) = (r.x + x, r.y + y);
            let inside = rounded_has(r, radius, px, py)
                && (ring == 0 || !rounded_has(inner, inner_radius, px, py));
            if inside {
                mask[y as usize * w + x as usize] = alpha;
            }
        }
    }
    let all = c.bounds();
    c.blit_mask(r.x, r.y, w, h, &mask, color, true, all);
}

fn rounded_has(r: Rect, radius: i32, x: i32, y: i32) -> bool {
    if !r.contains(x, y) {
        return false;
    }
    let radius = radius.min(r.width / 2).min(r.height / 2);
    if radius <= 0 {
        return true;
    }
    // In half pixels, so a radius of 2 cuts the corner pixel alone.
    let centre = |p: i32, lo: i32, hi: i32| {
        if p < lo + radius {
            Some(2 * (lo + radius))
        } else if p >= hi - radius {
            Some(2 * (hi - radius))
        } else {
            None
        }
    };
    match (centre(x, r.x, r.right()), centre(y, r.y, r.bottom())) {
        (Some(cx), Some(cy)) => {
            let (dx, dy) = (2 * x + 1 - cx, 2 * y + 1 - cy);
            dx * dx + dy * dy <= 4 * radius * radius
        }
        _ => true,
    }
}

fn draw_cross(c: &mut Canvas, b: Rect, s: i32, ink: Color) {
    let n = (b.width.min(b.height) - 8 * s).max(2 * s);
    let (x0, y0) = (b.x + (b.width - n) / 2, b.y + (b.height - n) / 2);
    for i in 0..n {
        let w = (s + 1).min(n - i);
        c.fill_rect(Rect::new(x0 + i, y0 + i, w, 1), ink);
        c.fill_rect(Rect::new(x0 + n - i - w, y0 + i, w, 1), ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tabs_title_reads_at_4_5_to_1_where_the_band_is_lightest_and_over_any_backdrop() {
        use crate::controls::captiontabs::{self, CaptionTabs, TabEntry};
        use crate::frame::{Chrome, FrameGeometry, FrameState, Glow};
        use crate::glass::{Material, Mode, Settings};
        use crate::interfaces::{blue_theme, theme_with};
        use crate::theme::{FontConfig, Theme, packed};
        let mut looks = vec![Theme::default(), blue_theme(crate::blue::Variant::Silver)];
        for mode in [Mode::Light, Mode::Dark] {
            for material in [Material::Frosted, Material::Smoked, Material::Molten] {
                let s = Settings { mode, material, ..Default::default() };
                let glass = crate::interface::Interface::Glass;
                looks.push(theme_with(glass, Default::default(), false, &s));
            }
        }
        let text = TextRenderer::load(&FontConfig::default());
        for (i, theme) in looks.iter().enumerate() {
            let glass = i > 1;
            let style = theme.look.style().map(|st| st.caption_text.font());
            let caption_text = TextRenderer::load(&style.unwrap_or_default());
            for (active, maximized) in [(true, false), (true, true), (false, false), (false, true)]
            {
                if !active && !glass {
                    continue;
                }
                let g = FrameGeometry::layout(&theme.metrics, 500, 40, maximized, Chrome::WINDOW);
                let st = FrameState {
                    title: "",
                    active,
                    maximized,
                    pressed: None,
                    glow: Glow::lit(None),
                    icon: None,
                    tabbed: true,
                };
                let mut c = Canvas::new(g.total.0 as u32, g.total.1 as u32);
                crate::look::draw_frame(&mut c, theme, &text, &caption_text, &g, &st);
                let tabs = CaptionTabs {
                    tabs: (0..4).map(|_| TabEntry { title: "l l l l l l", icon: None }).collect(),
                    selected: 2,
                    ..Default::default()
                };
                captiontabs::draw(&mut c, theme, &text, &caption_text, &g, &tabs, active);
                for (n, r) in captiontabs::layout(theme, &g, 4).tabs.iter().enumerate() {
                    for back in [0, 255] {
                        // Ink and ground, along the letters' middle.
                        let row = (r.x + 6..r.x + 24).map(|x| {
                            let px = c.get(x, r.y + r.height / 2);
                            let under = back * (255 - (px >> 24)) / 255;
                            packed(px + under * 0x01_01_01).luminance()
                        });
                        let (dark, light) =
                            row.fold((1.0, 0.0), |(d, l), v| (f64::min(d, v), f64::max(l, v)));
                        let reads = crate::theme::contrast_of(dark, light);
                        let at = format!("look {i} active {active} maximized {maximized} tab {n}");
                        assert!(reads >= 4.5, "{at} over {back}: {reads:.2}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_radius_of_2_cuts_the_corner_pixel_alone() {
        let r = Rect::new(0, 0, 10, 10);
        assert!(!rounded_has(r, 2, 0, 0));
        assert!(rounded_has(r, 2, 1, 0));
        assert!(rounded_has(r, 2, 0, 1));
        assert!(rounded_has(r, 2, 1, 1));
        assert!(!rounded_has(r, 2, 9, 9));
        assert!(rounded_has(r, 0, 0, 0), "no radius, a square box");
    }
}
