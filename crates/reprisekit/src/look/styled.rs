//! The styled twin of each widget in `look::widgets`: it returns `false` when the style has no part
//! for the widget, and the caller falls back to Classic. A widget of one part has no twin and draws
//! it with [`Paint::part`].

pub mod balloon;
pub mod button;
pub mod captiontab;
pub mod checkbox;
pub mod combodrop;
pub mod doctab;
pub mod field;
pub mod groupbox;
pub mod header;
pub mod help;
pub mod item;
pub mod menu;
pub mod progress;
pub mod radio;
pub mod rebar;
pub mod scrollbar;
pub mod selbox;
pub mod spin;
pub mod statusbar;
pub mod tab;
pub mod taskpane;
pub mod toolbar;
pub mod tooltip;
pub mod trackbar;

use crate::classic::widgets::RingInk;
use crate::look::Paint;
use crate::pointer::Interaction;
use crate::style::{Part, State, Style};
use crate::theme::Color;

pub(crate) fn disabled_ink(st: &Style, part: Part, p: &Paint) -> Color {
    st.text_color(part, State::Disabled).unwrap_or(p.cs.gray_text)
}

/// Relative luminance above which a label is light, so the face under it is dark.
const LIGHT_INK: f64 = 0.18;

/// The dots of a focus ring round a `label` ink. High Contrast dots stay a scheme colour, and XOR
/// would leave them dark on a dark face.
pub(crate) fn ring_ink(st: &Style, p: &Paint, label: Color) -> RingInk {
    match st.high_contrast || label.luminance() > LIGHT_INK {
        true => RingInk::Solid(label),
        false => RingInk::Xor(p.cs.button_face),
    }
}

pub(crate) fn state(enabled: bool, ptr: Interaction) -> State {
    match (enabled, ptr) {
        (false, _) => State::Disabled,
        (true, Interaction::Pressed) => State::Pressed,
        (true, Interaction::Hot) => State::Hot,
        (true, Interaction::Idle) => State::Normal,
    }
}

/// A field has no held look of its own: Pressed draws Hot.
pub(crate) fn field_state(focused: bool, ptr: Interaction) -> State {
    match (focused, ptr) {
        (true, _) => State::Focused,
        (false, Interaction::Hot | Interaction::Pressed) => State::Hot,
        (false, Interaction::Idle) => State::Normal,
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    use crate::raster::{Canvas, Rect};
    use crate::style::{Part, PartImage, State, Style, TextSpec};
    use crate::theme::{Color, ColorScheme, FontConfig, Metrics};
    use std::sync::Arc;

    pub fn blue_pixel(part: Part, state: crate::style::State, x: i32, y: i32) -> u32 {
        let st = crate::blue::style();
        let img = st.part(part).expect("a Blue part");
        let f = img.frame(state);
        img.atlas.get(f.x + x, f.y + y)
    }

    pub fn one_part_style(part: Part, img: PartImage) -> Style {
        let spec = TextSpec {
            family: FontConfig::default().family,
            size_px: 11,
            family_sizes: Vec::new(),
            bold: false,
            italic: false,
            antialias: false,
            full_hinting: false,
            color: Color::rgb(0, 0, 0),
            inactive: Color::rgb(0, 0, 0),
            shadow: None,
            ink_gamma: 1.0,
        };
        Style::new(
            "Test",
            ColorScheme::default(),
            Metrics::default(),
            spec.clone(),
            spec,
            Color::rgb(0, 0, 0),
            crate::taskbar::TaskbarShape::CLASSIC,
        )
        .with_part(part, img)
    }

    pub fn doubles(one: &Canvas, two: &Canvas) -> bool {
        let (w, h) = two.device_size();
        let bytes = two.to_argb_be();
        (0..h as i32).all(|y| {
            (0..w as i32).all(|x| {
                let i = 4 * (y as usize * w as usize + x as usize);
                u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) == one.get(x / 2, y / 2)
            })
        })
    }

    pub fn doubles_at_scale_1(one: &Canvas, two: &Canvas) -> bool {
        two.width == 2 * one.width
            && two.height == 2 * one.height
            && (0..two.height as i32)
                .all(|y| (0..two.width as i32).all(|x| two.get(x, y) == one.get(x / 2, y / 2)))
    }

    /// Whether `two` is `one`'s design painted at scale 2: each pixel within a level of the nearest
    /// 2x2 pixels of `one`, and equal where `one` is flat. Skips pixels near one where `skip(x, y)`
    /// holds; errors with the first pixel that broke.
    pub fn twice_over(
        one: &Canvas,
        two: &Canvas,
        skip: impl Fn(i32, i32) -> bool,
    ) -> Result<(), String> {
        let (w, h) = (one.width as i32, one.height as i32);
        if (two.width as i32, two.height as i32) != (2 * w, 2 * h) {
            return Err(format!("{}x{} is not twice {w}x{h}", two.width, two.height));
        }
        let near = |v: i32, len: i32| {
            let c = (f64::from(v) + 0.5) / 2.0 - 0.5;
            [c.floor() as i32, c.ceil() as i32].map(|n| n.clamp(0, len - 1))
        };
        for y in 0..2 * h {
            for x in 0..2 * w {
                let ([y0, y1], [x0, x1]) = (near(y, h), near(x, w));
                if [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].iter().any(|&(sx, sy)| skip(sx, sy)) {
                    continue;
                }
                let got = two.get(x, y);
                let around =
                    [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(sx, sy)| one.get(sx, sy));
                let flat = ((y0 - 1).max(0)..=(y1 + 1).min(h - 1)).all(|sy| {
                    ((x0 - 1).max(0)..=(x1 + 1).min(w - 1)).all(|sx| one.get(sx, sy) == around[0])
                });
                if flat {
                    if got != around[0] {
                        return Err(format!("({x}, {y}): {got:08X}, not {:08X}", around[0]));
                    }
                    continue;
                }
                for sh in [24, 16, 8, 0] {
                    let ch = |p: u32| ((p >> sh) & 0xFF) as i32;
                    let lo = around.iter().map(|&p| ch(p)).min().unwrap_or(0);
                    let hi = around.iter().map(|&p| ch(p)).max().unwrap_or(0);
                    if !(lo - 1..=hi + 1).contains(&ch(got)) {
                        return Err(format!(
                            "({x}, {y}): {got:08X} channel {sh} outside {lo}..={hi} of {around:08X?}"
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// [`twice_over`] for every frame of `one`, a part drawn into a `w` x `h` rect at scale 1,
    /// against `two`, painted at scale 2; `skip` takes (state, nth, x, y).
    pub fn part_twice_over(
        one: &crate::style::PartImage,
        two: &crate::style::PartImage,
        (w, h): (i32, i32),
        skip: impl Fn(crate::style::State, usize, i32, i32) -> bool,
    ) -> Result<(), String> {
        let part = Part::TaskButton;
        let (s1, s2) = (one_part_style(part, one.clone()), one_part_style(part, two.clone()));
        let r = Rect::new(0, 0, w, h);
        for (i, &state) in one.states.iter().enumerate() {
            let nth = one.states[..i].iter().filter(|&&s| s == state).count();
            let mut a = Canvas::new(w as u32, h as u32);
            s1.draw_nth(&mut a, r, part, state, nth, 1);
            let mut b = Canvas::new(2 * w as u32, 2 * h as u32);
            s2.draw_nth(&mut b, r.scaled(2), part, state, nth, 2);
            twice_over(&a, &b, |x, y| skip(state, nth, x, y))
                .map_err(|e| format!("{state:?} #{nth} at {w}x{h}: {e}"))?;
        }
        Ok(())
    }

    pub fn clear_corner(c: &Canvas) -> bool {
        let (r, b) = (c.width as i32 - 1, c.height as i32 - 1);
        [(0, 0), (r, 0), (0, b), (r, b)].iter().any(|&(x, y)| c.get(x, y) >> 24 < 8)
    }

    /// Whether some pixel is partly covered.
    pub fn soft_edge(c: &Canvas) -> bool {
        let most = c.pixels.iter().map(|p| p >> 24).max().unwrap();
        c.pixels.iter().any(|p| (8..most).contains(&(p >> 24)))
    }

    /// The parts of a look that a rule of [`broken_rules`] leaves out.
    pub struct Exceptions<'a> {
        /// Painted at scale 1 and magnified by the draw.
        pub magnified: &'a [Part],
        pub square: &'a dyn Fn(Part) -> bool,
        /// Clear corners without a soft curve.
        pub cut: &'a [Part],
        pub twins: &'a dyn Fn(Part, State, State) -> bool,
    }

    /// Where a part is not the same design at scale 2, draws two states alike, or has no clear
    /// corner beside a soft curve.
    pub fn broken_rules(st: &Arc<Style>, but: &Exceptions) -> Vec<String> {
        let two = st.at_scale(2);
        let mut broken = Vec::new();
        let design = |p: &PartImage| {
            let size = [p.atlas.width, p.atlas.height].map(|v| v as i32 / p.scale);
            let p = PartImage { atlas: Canvas::new(1, 1), scale: 1, ..p.clone() };
            let fields = format!("{p:?}");
            format!("{size:?} {}", &fields[fields.find("states").unwrap()..])
        };
        for part in st.part_keys() {
            let (a, b) = (st.part(part).unwrap(), two.part(part).unwrap());
            let scale = if but.magnified.contains(&part) { 1 } else { 2 };
            if (a.scale, b.scale) != (1, scale) || design(a) != design(b) {
                broken.push(format!("{part:?} at 1 {}, at {} {}", design(a), b.scale, design(b)));
            }
            let mut frames = b.frames();
            frames.retain(|(_, c)| c.pixels.iter().any(|p| p >> 24 > 0));
            for (i, (s, first)) in frames.iter().enumerate() {
                for (t, _) in frames[i + 1..].iter().filter(|(_, c)| c == first) {
                    if !(but.twins)(part, *s, *t) {
                        broken.push(format!("{part:?} draws {s:?} and {t:?} alike"));
                    }
                }
            }
            if scale == 1 || frames.is_empty() {
                continue;
            }
            let round: Vec<_> = frames.iter().filter(|(_, c)| clear_corner(c)).collect();
            if round.is_empty() != (but.square)(part) {
                broken.push(format!("{part:?} has a clear corner: {}", !round.is_empty()));
            } else if !round.is_empty()
                && !but.cut.contains(&part)
                && !round.iter().any(|(_, c)| soft_edge(c))
            {
                broken.push(format!("{part:?} has no soft curve"));
            }
        }
        broken
    }

    /// Whether every frame of `part` at `s = 2` is its `s = 1` draw with each pixel a 2x2 block.
    pub fn part_doubles_at_scale_2(st: &Style, part: Part, w: i32, h: i32) -> Result<(), String> {
        let Some(img) = st.part(part) else {
            return Ok(());
        };
        let r = Rect::new(0, 0, w, h);
        for (i, &state) in img.states.iter().enumerate() {
            let nth = img.states[..i].iter().filter(|&&s| s == state).count();
            let check = img.checks.get(i).copied();
            let draw = |c: &mut Canvas, r: Rect, s: i32| match check {
                Some(k) => st.draw_check(c, r, part, k, state, s),
                None => st.draw_nth(c, r, part, state, nth, s),
            };
            let mut one = Canvas::new(w as u32, h as u32);
            draw(&mut one, r, 1);
            let mut two = Canvas::new(2 * w as u32, 2 * h as u32);
            draw(&mut two, r.scaled(2), 2);
            if !doubles_at_scale_1(&one, &two) {
                return Err(format!("{part:?} {state:?} #{nth} {check:?} at {w}x{h}"));
            }
        }
        Ok(())
    }

    pub fn blue_paints(
        w: u32,
        h: u32,
        draw: impl Fn(&mut Canvas, &crate::look::Paint),
        want: impl Fn(&mut Canvas, &Style),
    ) -> bool {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let mut got = Canvas::new(w, h);
        got.fill_rect(got.bounds(), theme.colors.button_face);
        let mut frame = got.clone();
        draw(&mut got, &theme.paint());
        want(&mut frame, theme.look.style().unwrap());
        got == frame
    }

    pub fn blue_doubles_at_paint_scale_2(
        w: u32,
        h: u32,
        draw: impl Fn(&mut Canvas, &crate::look::Paint),
    ) -> bool {
        doubles_at_paint_scale_2(crate::interface::Interface::Blue, w, h, draw)
    }

    /// Whether `draw` at `s = 2` is its `s = 1` draw with every pixel a 2x2 block. Panics when the
    /// `s = 1` draw leaves the face untouched.
    pub fn doubles_at_paint_scale_2(
        look: crate::interface::Interface,
        w: u32,
        h: u32,
        draw: impl Fn(&mut Canvas, &crate::look::Paint),
    ) -> bool {
        theme_doubles_at_paint_scale_2(crate::interfaces::theme_for(look), w, h, draw)
    }

    pub fn variant_doubles_at_paint_scale_2(
        v: crate::blue::Variant,
        w: u32,
        h: u32,
        draw: impl Fn(&mut Canvas, &crate::look::Paint),
    ) -> bool {
        theme_doubles_at_paint_scale_2(crate::interfaces::blue_theme(v), w, h, draw)
    }

    fn theme_doubles_at_paint_scale_2(
        mut theme: crate::theme::Theme,
        w: u32,
        h: u32,
        draw: impl Fn(&mut Canvas, &crate::look::Paint),
    ) -> bool {
        let face = theme.colors.button_face;
        let mut one = Canvas::new(w, h);
        one.fill_rect(Rect::new(0, 0, w as i32, h as i32), face);
        let blank = one.clone();
        draw(&mut one, &theme.paint());
        assert!(one != blank, "the s = 1 draw paints over the face");
        theme.scale = 2;
        let mut two = Canvas::new(2 * w, 2 * h);
        two.fill_rect(Rect::new(0, 0, 2 * w as i32, 2 * h as i32), face);
        draw(&mut two, &theme.paint());
        doubles_at_scale_1(&one, &two)
    }

    pub fn one_part_look(part: Part) -> crate::look::Look {
        let img = PartImage::new(
            solid_frames(&[Color::rgb(10, 0, 0)]),
            &[crate::style::State::Normal],
            1,
        );
        one_part_look_with(part, img)
    }

    pub fn one_part_look_with(part: Part, img: PartImage) -> crate::look::Look {
        crate::look::Look::Styled(std::sync::Arc::new(one_part_style(part, img)))
    }

    pub fn solid_frames(inks: &[Color]) -> Canvas {
        let mut atlas = Canvas::new(4, 4 * inks.len() as u32);
        for (i, &ink) in inks.iter().enumerate() {
            atlas.fill_rect(Rect::new(0, 4 * i as i32, 4, 4), ink);
        }
        atlas
    }
}
