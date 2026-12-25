//! The `TabItem` (Normal, Hot, Checked) and `TabPane` atlases. A closed tab ends in a clear gap
//! column against its right neighbour; the open tab has none since it grows over both neighbours.

use crate::blue::Tone;
use crate::blue::scheme::{Face, stops};
use crate::raster::Insets;
use crate::shape::{self, CLEAR, Px, Stops};
use crate::style::{Layout, Part, PartImage, State};

const TAB_LEFT: i32 = 5;
const TAB_RIGHT: i32 = 6;
const TAB_W: i32 = TAB_LEFT + 1 + TAB_RIGHT;
const TAB_H: i32 = 18;
const TAB_TOP: i32 = 3;
const LIT_ROWS: f64 = 3.0;

const PANE_LEFT: i32 = 4;
const PANE_TOP: i32 = 4;
const PANE_RIGHT: i32 = 4;
const PANE_BOTTOM: i32 = 4;
const PANE_W: i32 = PANE_LEFT + 1 + PANE_RIGHT;
const PANE_H: i32 = 360;
const SHADOW: i32 = 2;

pub(super) fn parts(v: Tone, d: i32) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    let faces = [
        (State::Normal, &s.tab_item.normal),
        (State::Hot, &s.tab_item.hot),
        (State::Checked, &s.tab_item.checked),
    ];
    let r = f64::from(s.metrics.radii.tab_item);
    vec![(Part::TabItem, tab_item(&faces, r, d)), (Part::TabPane, tab_pane(&s.tab_pane, d))]
}

fn tinted(body: Px, tint: Px) -> Px {
    (body.0, std::array::from_fn(|i| body.1[i] * tint.1[i] / 255.0))
}

fn tab_item(faces: &[(State, &Face)], r: f64, d: i32) -> PartImage {
    let k = f64::from(d);
    let frames: Vec<_> = faces
        .iter()
        .map(|&(state, f)| {
            let lit = f.mark.unwrap_or(f.rim);
            let w = if state == State::Checked { TAB_W } else { TAB_W - 1 };
            (
                f64::from(w) * k,
                shape::premul(f.rim, 255),
                shape::premul(lit, 255),
                stops(f.down),
                stops(f.across),
            )
        })
        .collect();
    // The outline runs past the frame's bottom: a tab has no bottom edge.
    let tall = f64::from(TAB_H) * k + r * k;
    let rr = [r * k, r * k, 0.0, 0.0];
    let ri = [(r - 1.0) * k, (r - 1.0) * k, 0.0, 0.0];
    let fh = TAB_H * d;
    let states: Vec<State> = faces.iter().map(|f| f.0).collect();
    let n = states.len() as i32;
    let atlas = shape::draw(TAB_W, TAB_H * n, d, |x, y| {
        let i = (y as i32 / fh) as usize;
        let y = y - f64::from(i as i32 * fh);
        let (w, rim, lit, down, across) = &frames[i];
        let outer = shape::rounded4(x, y, *w, tall, rr);
        if outer == 0.0 {
            return CLEAR;
        }
        let inner = shape::rounded4(x - k, y - k, w - 2.0 * k, tall, ri);
        let (cx, cy) = (shape::centre(x as i32, d), shape::centre(y as i32, d));
        let rim = if cy < LIT_ROWS - 0.5 { *lit } else { *rim };
        let body = tinted(
            Stops(down).at((cy + 0.5) / f64::from(TAB_H)),
            Stops(across).at((cx + 0.5) / f64::from(TAB_W)),
        );
        shape::shares(&[(rim, outer - inner), (body, inner)])
    });
    PartImage::new(atlas, &states, Layout::Vertical)
        .sizing(Insets::new(TAB_LEFT, TAB_TOP, TAB_RIGHT, 0))
        .content(Insets::new(1, 2, 0, 0))
        .at_scale(d)
}

fn tab_pane(f: &Face, d: i32) -> PartImage {
    let k = f64::from(d);
    let (fw, fh) = (PANE_W - SHADOW, PANE_H - SHADOW);
    let body = stops(f.down);
    let shadow = Stops(&stops(f.across));
    let (near, far) = (shadow.at(0.0), shadow.at(1.0));
    let (border, inner) = (shape::premul(f.rim, 255), shape::premul(f.inner, 255));
    let (w, h) = (f64::from(fw) * k, f64::from(fh) * k);
    let ring = |x: f64, y: f64, i: f64| {
        shape::rounded(x - i * k, y - i * k, w - 2.0 * i * k, h - 2.0 * i * k, 0.0)
    };
    let body_h = f64::from(fh - 4);
    let atlas = shape::draw(PANE_W, PANE_H, d, |x, y| {
        let soft = shape::over(
            shape::scale(near, shape::rounded(x - k, y - k, w, h, k)),
            shape::scale(far, shape::rounded(x - 2.0 * k, y - 2.0 * k, w, h, 2.0 * k)),
        );
        let (a, b, c) = (ring(x, y, 0.0), ring(x, y, 1.0), ring(x, y, 2.0));
        if a == 0.0 {
            return soft;
        }
        let t = (shape::centre(y as i32, d) - 1.5) / body_h;
        let page = shape::shares(&[(border, a - b), (inner, b - c), (Stops(&body).at(t), c)]);
        shape::over(page, soft)
    });
    PartImage::new(atlas, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(PANE_LEFT, PANE_TOP, PANE_RIGHT, PANE_BOTTOM))
        .at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;
    use crate::look::widgets::draw_page;
    use crate::raster::{Canvas, Rect};
    use crate::style::Style;
    use std::sync::Arc;

    fn style(v: Tone, d: i32) -> Arc<Style> {
        crate::blue::style_for(v).at_scale(d)
    }

    fn tab(v: Tone, state: State, d: i32) -> Canvas {
        let mut c = Canvas::new((TAB_W * d) as u32, (TAB_H * d) as u32);
        let r = Rect::new(0, 0, TAB_W * d, TAB_H * d);
        style(v, d).draw(&mut c, r, Part::TabItem, state, d);
        c
    }

    fn page(v: Tone, w: i32, h: i32, s: i32) -> Canvas {
        let mut theme = crate::interfaces::blue_theme_in(v.variant, v.dark);
        theme.scale = s;
        let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
        draw_page(&mut c, &theme.paint(), Rect::new(0, 0, w, h).scaled(s));
        c
    }

    fn frame(v: Tone, part: Part, state: State, d: i32) -> Canvas {
        let st = style(v, d);
        let img = st.part(part).expect("the part is built");
        let r = img.frame(state);
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        for y in 0..r.height {
            for x in 0..r.width {
                c.put_raw(x, y, img.atlas.get(r.x + x, r.y + y));
            }
        }
        c
    }

    use crate::pins::fnv;

    const STATES: [State; 3] = [State::Normal, State::Hot, State::Checked];

    #[test]
    fn tab_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            for d in [1, 2] {
                for state in STATES {
                    let h = fnv(&frame(v, Part::TabItem, state, d));
                    got.push((format!("{v:?} TabItem {state:?} {d}"), h));
                }
                let h = fnv(&frame(v, Part::TabPane, State::Normal, d));
                got.push((format!("{v:?} TabPane {d}"), h));
            }
        }
        crate::pins::check("blue/tab", &got);
    }

    #[test]
    fn the_open_tab_is_the_pages_colour() {
        for v in Tone::ALL {
            let s = v.scheme();
            let c = tab(v, State::Checked, 1);
            let body = s.tab_pane.down[0].1;
            assert_eq!(c.get(5, 10), body.argb(), "{v:?}");
        }
    }

    #[test]
    fn a_page_has_a_border_an_inner_line_and_a_soft_shadow() {
        let (w, h) = (120, 90);
        for v in Tone::ALL {
            let f = &v.scheme().tab_pane;
            let rgb = |c: crate::theme::Color| c.argb();
            let (near, far) = (f.across[0].1, f.across[f.across.len() - 1].1);
            let c = page(v, w, h, 1);
            for (x, y, want, what) in [
                (0, 0, rgb(f.rim), "the top-left corner"),
                (50, 0, rgb(f.rim), "the top border"),
                (50, 1, rgb(f.inner), "the inner line under the top border"),
                (0, 40, rgb(f.rim), "the left border"),
                (1, 40, rgb(f.inner), "the inner line inside the left border"),
                (w - 4, 40, rgb(f.inner), "the inner line inside the right border"),
                (w - 3, 40, rgb(f.rim), "the right border"),
                (w - 2, 40, rgb(near), "the shadow's first column"),
                (w - 1, 40, rgb(far), "the shadow's second column"),
                (50, h - 3, rgb(f.rim), "the bottom border"),
                (50, h - 2, rgb(near), "the shadow's first row"),
                (50, h - 1, rgb(far), "the shadow's second row"),
                (50, 2, rgb(f.down[0].1), "the body starts at its top colour"),
            ] {
                assert_eq!(c.get(x, y), want, "{v:?} ({x}, {y}): {what}");
            }
            assert!(c.get(w - 1, 0) >> 24 == 0, "{v:?}: the shadow starts below the top");
            assert!(
                c.get(w - 1, h - 1) >> 24 < 255,
                "{v:?}: the shadow rounds off at the bottom-right"
            );
        }
    }

    #[test]
    fn a_navy_page_fades_60_percent_down_at_any_height() {
        let f = &Variant::Blue.scheme().tab_pane;
        let grey = f.down[f.down.len() - 1].1.argb();
        for h in [120, 360, 720] {
            let c = page(Variant::Blue.into(), 40, h, 1);
            let (top, bottom) = (2, h - 4);
            let first = (top..bottom)
                .find(|&y| c.get(20, y) == grey)
                .expect("the fade reaches its bottom colour");
            let share = f64::from(first - top) / f64::from(bottom - top);
            assert!((0.57..=0.62).contains(&share), "a {h} px page: {share:.3}");
            assert!((first..bottom).all(|y| c.get(20, y) == grey), "a {h} px page stays");
        }
    }
}
