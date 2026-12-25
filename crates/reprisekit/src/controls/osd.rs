//! The on-screen panel of the media keys, the lock keys and the keyboard layout: an icon, title,
//! device and bar, or a title over one line per display.

use crate::art::icons::Icon;
pub use crate::art::lockkey::LockKey;
use crate::look::widgets::draw_progress;
use crate::look::{Paint, panel};
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::text::{Align, TextRenderer, wrap_capped};
use crate::theme::{Color, TextUnits, Theme};

/// At 100% text.
pub const W: i32 = 260;
pub const H: i32 = 72;
const PAD: i32 = 12;
const TEXT_X: i32 = PAD + ICON + PAD;
const TITLE_Y: i32 = 16;
const TITLE_H: i32 = 13;
const BAR_GAP: i32 = 7;
const BAR_BELOW: i32 = 18;
const ICON: i32 = 32;
const BAR_H: i32 = 18;
const PERCENT_GAP: i32 = 8;
/// With a device line, the margin above the title and below the bar.
const DEVICE_PAD: i32 = 10;
const DEVICE_GAP: i32 = 2;
const DEVICE_BAR_GAP: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meter {
    /// The level, 0 to `top`.
    pub fraction: f64,
    pub enabled: bool,
    /// What a full bar stands for: 1, or more for a volume that runs past 100 %.
    pub top: f64,
}

impl Meter {
    pub fn new(fraction: f64, enabled: bool) -> Meter {
        Meter { fraction, enabled, top: 1.0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Osd {
    pub title: String,
    pub meter: Option<Meter>,
    /// The sound device the panel is about, on its own line under the title.
    pub device: Option<String>,
}

pub struct Layout {
    pub icon: Rect,
    pub title: Rect,
    pub device: Option<Rect>,
    pub bar: Rect,
}

/// [`W`] x [`H`] at 100%.
pub fn size(u: TextUnits, device: bool) -> (i32, i32) {
    let bar = layout(u, device).bar;
    let below = if device { DEVICE_PAD } else { BAR_BELOW };
    (bar.right() + PAD, bar.bottom() + below)
}

pub fn layout(u: TextUnits, device: bool) -> Layout {
    let text_w = u.len(W - TEXT_X - PAD);
    let row = u.len(TITLE_H);
    let (title, device, bar_y, below) = if device {
        let title = Rect::new(TEXT_X, DEVICE_PAD, text_w, row);
        let device = Rect::new(TEXT_X, title.bottom() + DEVICE_GAP, text_w, row);
        let bar_y = device.bottom() + DEVICE_BAR_GAP;
        (title, Some(device), bar_y, DEVICE_PAD)
    } else {
        let title = Rect::new(TEXT_X, TITLE_Y, text_w, row);
        (title, None, title.bottom() + BAR_GAP, BAR_BELOW)
    };
    let bar = Rect::new(TEXT_X, bar_y, text_w, BAR_H);
    let h = bar.bottom() + below;
    Layout { icon: Rect::new(PAD, (h - ICON) / 2, ICON, ICON), title, device, bar }
}

pub fn lock_key(key: LockKey, on: bool) -> Osd {
    let name = match key {
        LockKey::Caps => tr!("key-caps-lock"),
        LockKey::Num => tr!("key-num-lock"),
    };
    Osd {
        title: if on {
            tr!("osd-lock-on", name = name.as_str())
        } else {
            tr!("osd-lock-off", name = name.as_str())
        },
        meter: None,
        device: None,
    }
}

pub fn draw_lock_key(theme: &Theme, text: &TextRenderer, key: LockKey, on: bool) -> Canvas {
    let icon = crate::art::lockkey::draw(key, on, theme.paint().s);
    panel_with(theme, text, &lock_key(key, on), Some(&icon))
}

/// `icon` is 32 px at the theme's scale; a grey one takes the panel's
/// [`glyph_ink`](crate::style::PanelSpec::glyph_ink). Under a look with glass the canvas reaches
/// [`panel::margin`] past the panel for its shadow.
pub fn draw(theme: &Theme, text: &TextRenderer, osd: &Osd, icon: Option<&Canvas>) -> Canvas {
    let ink = panel::glass(theme).and_then(|(_, spec)| spec.glyph_ink);
    let inked = icon.zip(ink).and_then(|(i, ink)| crate::icon::inked_greys(i, ink));
    panel_with(theme, text, osd, inked.as_ref().or(icon))
}

/// An alert saying `says` over `rect`.
pub fn access(
    says: &str,
    rect: Rect,
    tree: &mut crate::access::Tree,
    parent: crate::access::accesskit::NodeId,
) {
    use crate::access::accesskit::{Live, Role};
    let mut alert = crate::access::node(Role::Alert, rect);
    alert.set_label(says);
    alert.set_live(Live::Polite);
    tree.push(parent, "alert", alert);
}

fn panel_with(theme: &Theme, text: &TextRenderer, osd: &Osd, icon: Option<&Canvas>) -> Canvas {
    let p = &theme.paint();
    let (cs, s) = (p.cs, p.s);
    let px = theme.fonts.size_px;
    let (w, h) = size(theme.text, osd.device.is_some());
    if let Some((style, spec)) = panel::glass(theme) {
        return panel::draw_inked(style, spec, w, h, s, |c| {
            body(c, p, text, px, theme.text, osd, icon, true)
        });
    }
    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
    c.fill_rect(c.bounds(), cs.button_face);
    c.edge_t(c.bounds(), EdgeStyle::WindowRaised, cs, s);
    body(&mut c, p, text, px, theme.text, osd, icon, false);
    c
}

/// `glass` writes in [`panel::ink`] and always adds the percentage.
#[expect(clippy::too_many_arguments)]
fn body(
    c: &mut Canvas,
    p: &Paint,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
    osd: &Osd,
    icon: Option<&Canvas>,
    glass: bool,
) {
    let (cs, s) = (p.cs, p.s);
    let lay = layout(u, osd.device.is_some());
    let ink = if glass { panel::ink(p) } else { cs.button_text };
    if let Some(ic) = icon {
        let at = (lay.icon.x * s, lay.icon.y * s);
        let ic = crate::icon::on_canvas_once(ic, c, at, cs.button_text, s);
        c.blit_over(at.0, at.1, &ic);
    }
    if osd.meter.is_none() && osd.device.is_none() {
        let lines = wrap_capped(text, &osd.title, lay.title.width * s, px, true, 2);
        if let [first, second] = &lines[..] {
            let h = lay.title.height;
            let y = (size(u, false).1 - 2 * h - DEVICE_GAP) / 2;
            for (line, y) in [(first, y), (second, y + h + DEVICE_GAP)] {
                let r = Rect::new(lay.title.x, y, lay.title.width, h).scaled(s);
                let text = text.pinned(line.lang);
                put(c, text, r, &line.text, true, ink, Align::Left, px, glass);
            }
            return;
        }
    }
    // With no meter the title and device lines sit centred in the panel.
    let shift = match (osd.meter, lay.device) {
        (Some(_), _) => 0,
        (None, device) => {
            let block = device.map_or(lay.title, |d| d.union(&lay.title));
            (size(u, device.is_some()).1 - block.height) / 2 - block.y
        }
    };
    let down = |r: Rect| Rect::new(r.x, r.y + shift, r.width, r.height).scaled(s);
    let title_r = down(lay.title);
    if let (Some(name), Some(r)) = (osd.device.as_deref(), lay.device) {
        let r = down(r);
        let name = text.ellipsize(name, r.width, false, px);
        let pinned = text.pinned(name.lang);
        put(c, pinned, r, &name.text, false, ink, Align::Left, px, glass);
    }
    let percent = osd
        .meter
        .filter(|m| glass || m.top > 1.0)
        .map(|m| format!("{}%", (m.fraction.clamp(0.0, m.top) * 100.0).round()));
    let percent_w = percent.as_deref().map_or(0, |t| text.measure(t, true, px) + PERCENT_GAP * s);
    // A long title (a player's Identity, say).
    let title = text.ellipsize(&osd.title, title_r.width - percent_w, true, px);
    let title_r = text.pinned(title.lang).ink_box(title_r, &title.text, true, px, c.scale());
    let title_r = text.ink_box(title_r, percent.as_deref().unwrap_or(""), true, px, c.scale());
    if glass {
        let baseline = text.baseline(title_r, true, px).unwrap_or(title_r.bottom());
        text.pinned(title.lang).draw_run(
            c,
            title_r.x,
            baseline,
            title_r,
            &title.text,
            true,
            ink,
            px,
        );
        if let Some(t) = percent.as_deref() {
            let x = title_r.right() - text.measure(t, true, px);
            text.draw_run(c, x, baseline, title_r, t, true, ink, px);
        }
    } else {
        text.pinned(title.lang).draw(
            c,
            title_r,
            &title.text,
            true,
            cs.button_text,
            Align::Left,
            px,
        );
        if let Some(t) = percent.as_deref() {
            text.draw(c, title_r, t, true, cs.button_text, Align::Right, px);
        }
    }
    if let Some(m) = osd.meter {
        draw_progress(c, p, lay.bar, m.fraction / m.top.max(1.0), m.enabled);
        if glass && !m.enabled {
            // Glass's greyed bar fills as an enabled one does; a muted
            // sink's bar goes grey all the same.
            grey_out(c, lay.bar.scaled(s));
        }
    }
}

fn grey_out(c: &mut Canvas, r: Rect) {
    let r = r.intersect(&c.bounds());
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let px = c.get(x, y);
            let [red, g, b] = [16, 8, 0].map(|sh| (px >> sh) & 0xFF);
            let l = (red * 77 + g * 150 + b * 29) >> 8;
            c.put_raw(x, y, px & 0xFF00_0000 | l << 16 | l << 8 | l);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Unread,
    At(u8),
    Fixed,
}

pub struct Line {
    pub icon: &'static Icon,
    pub label: String,
    pub level: Level,
}

/// The panel with a title over one [`Line`] per display.
pub struct Lines {
    pub title: String,
    pub lines: Vec<Line>,
}

pub fn not_adjustable() -> String {
    tr!("osd-not-adjustable")
}
const TITLE_GAP: i32 = 6;
/// At 100% text.
const LINE_H: i32 = 24;
const LABEL_X: i32 = 36;
const LABEL_W: i32 = 120;
const BAR_W: i32 = 142;
const LEVEL_GAP: i32 = 8;
const PERCENT_W: i32 = 34;
const LINE_ICON: i32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineLayout {
    pub icon: Rect,
    pub label: Rect,
    pub bar: Rect,
    pub percent: Rect,
}

pub struct LinesLayout {
    pub title: Rect,
    pub lines: Vec<LineLayout>,
}

/// At scale 1 for `n` displays.
pub fn lines_size(n: usize, u: TextUnits) -> (i32, i32) {
    let title_h = u.len(TITLE_H);
    let line_h = LINE_H - TITLE_H + title_h;
    (
        LABEL_X + u.len(LABEL_W) + LEVEL_GAP + BAR_W + LEVEL_GAP + u.len(PERCENT_W) + PAD,
        2 * PAD + title_h + TITLE_GAP + line_h * n as i32,
    )
}

pub fn lines_layout(n: usize, u: TextUnits) -> LinesLayout {
    let (w, _) = lines_size(n, u);
    let title_h = u.len(TITLE_H);
    let line_h = LINE_H - TITLE_H + title_h;
    let y_first = PAD + title_h + TITLE_GAP;
    let label_w = u.len(LABEL_W);
    let bar_x = LABEL_X + label_w + LEVEL_GAP;
    let mid = |h: i32| (line_h - h) / 2;
    LinesLayout {
        title: Rect::new(PAD, PAD, w - 2 * PAD, title_h),
        lines: (0..n as i32)
            .map(|i| {
                let y = y_first + line_h * i;
                let label = Rect::new(LABEL_X, y + mid(title_h), label_w, title_h);
                let bar = Rect::new(bar_x, y + mid(LINE_ICON), BAR_W, LINE_ICON);
                LineLayout {
                    icon: Rect::new(PAD, y + mid(LINE_ICON), LINE_ICON, LINE_ICON),
                    label,
                    bar,
                    percent: Rect::new(bar.right() + LEVEL_GAP, label.y, u.len(PERCENT_W), title_h),
                }
            })
            .collect(),
    }
}

/// The panel for `lines`; the canvas reaches [`panel::margin`] past the box under glass, as [`draw`].
pub fn draw_lines(theme: &Theme, text: &TextRenderer, lines: &Lines) -> Canvas {
    let p = &theme.paint();
    let (cs, s) = (p.cs, p.s);
    let (w, h) = lines_size(lines.lines.len(), theme.text);
    if let Some((style, spec)) = panel::glass(theme) {
        return panel::draw_inked(style, spec, w, h, s, |c| {
            lines_body(c, p, text, theme.fonts.size_px, theme.text, lines, true)
        });
    }
    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
    c.fill_rect(c.bounds(), cs.button_face);
    c.edge_t(c.bounds(), EdgeStyle::WindowRaised, cs, s);
    lines_body(&mut c, p, text, theme.fonts.size_px, theme.text, lines, false);
    c
}

#[expect(clippy::too_many_arguments)]
fn put(
    c: &mut Canvas,
    text: &TextRenderer,
    r: Rect,
    t: &str,
    bold: bool,
    ink: Color,
    align: Align,
    px: u32,
    glass: bool,
) {
    let r = text.ink_box(r, t, bold, px, c.scale());
    if !glass {
        return text.draw(c, r, t, bold, ink, align, px);
    }
    let baseline = text.baseline(r, bold, px).unwrap_or(r.bottom());
    let x = match align {
        Align::Right => r.right() - text.measure(t, bold, px),
        _ => r.x,
    };
    text.draw_run(c, x, baseline, r, t, bold, ink, px);
}

fn lines_body(
    c: &mut Canvas,
    p: &Paint,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
    lines: &Lines,
    glass: bool,
) {
    let (cs, s) = (p.cs, p.s);
    let lay = lines_layout(lines.lines.len(), u);
    let (ink, dim) =
        if glass { (panel::ink(p), panel::dim_ink(p)) } else { (cs.button_text, cs.gray_text) };
    let title_r = lay.title.scaled(s);
    let title = text.ellipsize(&lines.title, title_r.width, true, px);
    let title_text = text.pinned(title.lang);
    put(c, title_text, title_r, &title.text, true, ink, Align::Left, px, glass);
    for (line, l) in lines.lines.iter().zip(&lay.lines) {
        line.icon.paint(c, l.icon.x * s, l.icon.y * s, s);
        let label_r = l.label.scaled(s);
        let label = text.ellipsize(&line.label, label_r.width, false, px);
        let label_ink = if line.level == Level::Fixed { dim } else { ink };
        put(
            c,
            text.pinned(label.lang),
            label_r,
            &label.text,
            false,
            label_ink,
            Align::Left,
            px,
            glass,
        );
        match line.level {
            Level::Unread => {}
            Level::At(v) => {
                draw_progress(c, p, l.bar, f64::from(v) / 100.0, true);
                let t = format!("{v}%");
                put(c, text, l.percent.scaled(s), &t, false, ink, Align::Right, px, glass);
            }
            Level::Fixed => {
                let r = Rect::new(l.bar.x, l.label.y, l.percent.right() - l.bar.x, l.label.height);
                put(c, text, r.scaled(s), &not_adjustable(), false, dim, Align::Left, px, glass);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::icons;
    use crate::theme::FontConfig;

    /// A near-black speaker, `muted` with a red slash that leaves the grey under three quarters of
    /// the icon. Its edges fade at alpha 10, where premultiplied rounding gives the grey a cast.
    fn speaker(s: i32, muted: bool) -> Canvas {
        let (grey, red, blend) = (0xFF23_2629, 0xFFDA_4453, 0xFF7E_353E);
        let (faint_blue, faint_red) = (0x0A01_0102, 0x0A02_0101);
        let side = ICON * s;
        let mut c = Canvas::new(side as u32, side as u32);
        for y in 0..side {
            for x in 0..side {
                let (u, v) = (x / s, y / s);
                let body = (2..24).contains(&u) && (6..26).contains(&v);
                c.pixels[(y * side + x) as usize] = match (u - v).abs() {
                    d if muted && d <= 2 => red,
                    3 if muted && body => blend,
                    _ if body => grey,
                    _ if u == 1 && (6..26).contains(&v) => faint_blue,
                    _ if u == 24 && (6..26).contains(&v) => faint_red,
                    _ => 0,
                };
            }
        }
        c
    }

    #[test]
    fn under_onyx_the_speaker_turns_light_with_and_without_its_mute_slash() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let onyx = crate::glass::Settings {
            style: crate::glass::Style::Onyx,
            ..crate::glass::Settings::default()
        };
        let onyx =
            crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &onyx);
        let osd = |muted: bool| Osd {
            title: if muted { "Muted" } else { "Volume" }.into(),
            meter: Some(Meter::new(0.5, !muted)),
            device: None,
        };
        let mut got = Vec::new();
        for scale in [1, 2] {
            let theme = onyx.scaled(scale);
            let text = TextRenderer::load(&theme.fonts);
            for muted in [false, true] {
                let c = draw(&theme, &text, &osd(muted), Some(&speaker(scale, muted)));
                got.push((format!("{scale} muted={muted}"), fnv(&c)));
            }
        }
        crate::pins::check("controls/osd_onyx_speaker", &got);

        let glass = crate::interfaces::theme_for(Interface::Glass);
        let grey = speaker(1, true);
        let mut two_hues = grey.clone();
        two_hues.fill_rect(Rect::new(4, 20, 4, 4), Color::rgb(0x30, 0x60, 0xC0));
        for (name, theme, icon, kept) in [
            ("Onyx, grey and red", &onyx, &grey, false),
            ("Onyx, grey, red and blue", &onyx, &two_hues, true),
            ("Glass, grey and red", &glass, &grey, true),
        ] {
            let text = TextRenderer::load(&theme.fonts);
            let as_it_is = panel_with(theme, &text, &osd(true), Some(icon));
            let drawn = draw(theme, &text, &osd(true), Some(icon));
            assert_eq!(drawn.pixels == as_it_is.pixels, kept, "{name}");
        }
    }

    #[test]
    fn a_lock_key_says_which_key_and_which_way() {
        assert_eq!(lock_key(LockKey::Caps, true).title, "Caps Lock On");
        assert_eq!(lock_key(LockKey::Caps, false).title, "Caps Lock Off");
        assert_eq!(lock_key(LockKey::Num, true).title, "Num Lock On");
        assert_eq!(lock_key(LockKey::Num, false).title, "Num Lock Off");
        assert_eq!(lock_key(LockKey::Num, true).meter, None);
    }

    const LONG_DEVICE: &str = "Bluetooth Headphones WH-1000XM4 Hands-Free Headset Unit";

    fn with_device(title: &str, meter: Option<Meter>, device: &str) -> Osd {
        Osd { title: title.into(), meter, device: Some(device.into()) }
    }

    #[test]
    fn a_device_line_fits_between_the_title_and_the_bar_in_the_same_72_px() {
        let lay = layout(TextUnits::ONE, true);
        assert_eq!(lay.title, Rect::new(56, 10, 192, 13));
        assert_eq!(lay.device, Some(Rect::new(56, 25, 192, 13)));
        assert_eq!(lay.bar, Rect::new(56, 44, 192, BAR_H));
        assert_eq!(size(TextUnits::ONE, true), (W, H));
        assert_eq!(lay.icon.y, (H - ICON) / 2);
        let u = Theme::default().with_text_size(200).text;
        let lay = layout(u, true);
        assert_eq!(lay.device, Some(Rect::new(56, 38, 384, 26)));
        assert_eq!(size(u, true), (452, 98));
    }

    #[test]
    fn without_a_meter_the_title_and_device_lines_sit_centred() {
        let theme = Theme::default();
        let ink = theme.colors.button_text.argb();
        let text = TextRenderer::load(&FontConfig::default());
        let c = draw(
            &theme,
            &text,
            &with_device("Microphone muted", None, "Built-in Microphone"),
            None,
        );
        let rows: Vec<i32> =
            (0..H).filter(|&y| (TEXT_X..W - PAD).any(|x| c.get(x, y) == ink)).collect();
        let (top, bottom) = (rows[0], *rows.last().unwrap());
        assert!(top >= 22 && bottom < 22 + 28, "ink rows {top}..={bottom} in 22..50");
        assert!(
            (top - (H - 1 - bottom)).abs() <= 3,
            "about as much room above as below: {top}, {bottom}"
        );
    }

    use crate::pins::fnv;

    #[test]
    fn panels_pin_in_every_interface_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let boosted = Meter { top: 1.5, ..Meter::new(0.75, true) };
        let panels = [
            ("volume", with_device("Volume", Some(Meter::new(0.45, true)), "Speakers")),
            ("muted", with_device("Muted", Some(Meter::new(0.45, false)), LONG_DEVICE)),
            ("mic", with_device("Microphone muted", None, "Built-in Microphone")),
            ("plain", Osd { meter: Some(Meter::new(1.0, true)), ..alone("Volume") }),
            ("boosted", Osd { meter: Some(boosted), ..alone("Volume") }),
        ];
        let mut long = three();
        long.lines[0].label = "A monitor with an extremely long model name".repeat(3);
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let mut push = |name: &str, c: Canvas| {
                    got.push((format!("{look:?} {scale} {name}"), fnv(&c)));
                };
                for (name, osd) in &panels {
                    push(name, draw(&theme, &text, osd, None));
                }
                push("lines", draw_lines(&theme, &text, &three()));
                push("long label", draw_lines(&theme, &text, &long));
            }
        }
        crate::pins::check("controls/osd_device", &got);
    }

    #[test]
    fn lock_key_panels_pin_in_every_interface_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                for (key, on) in [(LockKey::Caps, true), (LockKey::Num, false)] {
                    let c = draw_lock_key(&theme, &text, key, on);
                    got.push((format!("{look:?} {scale} {key:?} on={on}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("controls/lock_key_panels", &got);
    }

    const LONG_LAYOUT: &str = "Portuguese (Brazil, IBM/Lenovo ThinkPad, no dead keys)";

    fn alone(title: &str) -> Osd {
        Osd { title: title.into(), meter: None, device: None }
    }

    #[test]
    fn a_long_layout_name_reads_whole_on_two_lines_in_every_interface_and_text_size() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150, 200] {
                for scale in [1, 2] {
                    let theme =
                        crate::interfaces::theme_for(look).with_text_size(pct).scaled(scale);
                    let text = TextRenderer::load(&theme.fonts);
                    let w = layout(theme.text, false).title.width * scale;
                    let lines = wrap_capped(&text, LONG_LAYOUT, w, theme.fonts.size_px, true, 2);
                    let case = format!("{look:?} {pct}% x{scale}");
                    assert_eq!(lines.len(), 2, "{case}");
                    assert!(!lines[1].text.ends_with("..."), "{case}: {:?}", lines[1].text);
                    if pct != 150 {
                        let c = draw(&theme, &text, &alone(LONG_LAYOUT), None);
                        got.push((case, fnv(&c)));
                    }
                }
            }
        }
        crate::pins::check("controls/osd_long_title", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_osd_preview() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let osd = Osd { title: "Volume".into(), meter: Some(Meter::new(0.45, true)), device: None };
        crate::raster::write_preview(&draw(&theme, &text, &osd, None), "osd-preview.png");
    }

    fn three() -> Lines {
        Lines {
            title: "Brightness".into(),
            lines: vec![
                Line {
                    icon: &icons::LAPTOP,
                    label: "Built-in display".into(),
                    level: Level::At(100),
                },
                Line { icon: &icons::MONITOR, label: "DELL U2720Q".into(), level: Level::Fixed },
                Line { icon: &icons::MONITOR, label: "LG 27GL850".into(), level: Level::Unread },
            ],
        }
    }

    fn any_px(c: &Canvas, r: Rect, f: impl Fn(u32) -> bool) -> bool {
        (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| f(c.get(x, y))))
    }

    #[test]
    fn lines_grow_by_24_px_a_display() {
        assert_eq!(lines_size(1, TextUnits::ONE), (360, 67));
        assert_eq!(lines_size(3, TextUnits::ONE), (360, 115));
        let l = lines_layout(2, TextUnits::ONE);
        assert_eq!(l.title, Rect::new(12, 12, 336, 13));
        assert_eq!(
            l.lines[1],
            LineLayout {
                icon: Rect::new(12, 59, 16, 16),
                label: Rect::new(36, 60, 120, 13),
                bar: Rect::new(164, 59, 142, 16),
                percent: Rect::new(314, 60, 34, 13),
            }
        );
    }

    #[test]
    fn at_200_percent_text_the_title_rows_and_text_columns_double_and_the_bars_keep_their_size() {
        let u = Theme::default().with_text_size(200).text;
        assert_eq!(size(TextUnits::ONE, false), (W, H));
        let lay = layout(u, false);
        assert_eq!(lay.title, Rect::new(56, 16, 384, 26));
        assert_eq!(lay.bar, Rect::new(56, 49, 384, BAR_H));
        assert_eq!(size(u, false), (452, 85));
        assert_eq!(lay.icon.y, (85 - ICON) / 2, "the icon stays centred");
        assert_eq!(lines_size(2, u), (36 + 240 + 8 + 142 + 8 + 68 + 12, 2 * 12 + 26 + 6 + 2 * 37));
        let line = lines_layout(2, u).lines[1];
        assert_eq!(line.label, Rect::new(36, 12 + 26 + 6 + 37 + 5, 240, 26));
        assert_eq!(line.bar, Rect::new(284, 12 + 26 + 6 + 37 + 10, 142, 16));
        assert_eq!(line.percent, Rect::new(434, line.label.y, 68, 26));
    }

    #[test]
    fn the_panels_keep_their_ink_at_every_text_size_and_scale() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut cut = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150, 175, 200] {
                for scale in [1, 2] {
                    let theme =
                        crate::interfaces::theme_for(look).with_text_size(pct).scaled(scale);
                    let text = TextRenderer::load(&theme.fonts);
                    let volume = Osd {
                        title: "Volume gypsy".into(),
                        meter: Some(Meter::new(1.0, true)),
                        device: None,
                    };
                    let ((), cuts) = crate::pins::clipped_ink(|| {
                        draw(&theme, &text, &volume, None);
                        draw(
                            &theme,
                            &text,
                            &with_device("Volume", Some(Meter::new(1.0, true)), "Speakers gypsy"),
                            None,
                        );
                        draw(&theme, &text, &with_device("Microphone on", None, "Mic gypsy"), None);
                        draw(&theme, &text, &alone(LONG_LAYOUT), None);
                        draw_lock_key(&theme, &text, LockKey::Caps, true);
                        draw_lines(&theme, &text, &three());
                    });
                    cut.extend(
                        cuts.into_iter()
                            .map(|c| (format!("{look:?} {pct}% x{scale}"), c.text, c.rows)),
                    );
                }
            }
        }
        assert_eq!(cut, Vec::new(), "(look, text size, scale, line, ink rows cut)");
    }

    #[test]
    fn panels_at_200_percent_text_pin_in_every_interface() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).with_text_size(200).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let volume = Osd {
                    title: "Volume".into(),
                    meter: Some(Meter::new(1.0, true)),
                    device: None,
                };
                let key = format!("{look:?}@{scale}");
                got.push((format!("{key} volume"), fnv(&draw(&theme, &text, &volume, None))));
                let caps = draw_lock_key(&theme, &text, LockKey::Caps, true);
                got.push((format!("{key} caps"), fnv(&caps)));
                got.push((format!("{key} lines"), fnv(&draw_lines(&theme, &text, &three()))));
            }
        }
        crate::pins::check("osd_text_200", &got);
    }

    /// Glass's panel is see-through, so its icon draws as it comes.
    #[test]
    fn a_dark_symbolic_icon_takes_the_title_ink_on_a_dark_panel() {
        use crate::icon::testing::{dark_glyph_hash, dark_themes};
        crate::pins::fonts();
        let osd = Osd { title: "Volume".into(), meter: Some(Meter::new(0.5, true)), device: None };
        let mut got = Vec::new();
        for (name, base) in dark_themes() {
            if panel::glass(&base).is_some() {
                continue;
            }
            for s in [1, 2] {
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let drawn = |icon: Canvas| draw(&theme, &text, &osd, Some(&icon));
                let hash = dark_glyph_hash(&format!("{name} @{s}"), 32 * s, 1, drawn);
                got.push((format!("{name} {s}"), hash));
            }
        }
        crate::pins::check("controls/osd_dark_icon", &got);
    }

    /// A grey icon takes Onyx's own ink.
    #[test]
    fn under_high_contrast_glass_every_notice_writes_in_the_schemes_text() {
        crate::pins::fonts();
        let layout_name = Osd { title: "Hungarian".into(), meter: None, device: None };
        let volume = Osd {
            title: "Volume".into(),
            meter: Some(Meter::new(0.5, true)),
            device: Some("Speakers".into()),
        };
        let mut got = Vec::new();
        for (name, base) in crate::schemes::high_contrast_glass() {
            let (ink, face) = (base.colors.button_text, base.colors.button_face);
            for s in [1, 2] {
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let icon = speaker(s, false);
                let m = panel::margin(&theme);
                let notice = lay_of(false);
                let named = lay_of(true);
                for (what, c, at) in [
                    (
                        "layout",
                        draw(&theme, &text, &layout_name, Some(&icon)),
                        [notice.title.union(&notice.bar)].to_vec(),
                    ),
                    (
                        "caps",
                        draw_lock_key(&theme, &text, LockKey::Caps, true),
                        [notice.title.union(&notice.bar)].to_vec(),
                    ),
                    (
                        "volume",
                        draw(&theme, &text, &volume, Some(&icon)),
                        [named.title, named.device.unwrap()].to_vec(),
                    ),
                    (
                        "lines",
                        draw_lines(&theme, &text, &three()),
                        [lines_layout(3, TextUnits::ONE).title].to_vec(),
                    ),
                ] {
                    for r in at {
                        let r = Rect::new(r.x + m.left, r.y + m.top, r.width, r.height).scaled(s);
                        assert!(
                            any_px(&c, r, |p| p == ink.argb())
                                && any_px(&c, r, |p| p == face.argb()),
                            "{name} {s} {what}: {ink:?} on {face:?} in {r:?}"
                        );
                    }
                    got.push((format!("{name} {s} {what}"), fnv(&c)));
                }
            }
        }
        crate::pins::check_onyx_apart("controls/osd_high_contrast", &got);
    }

    fn lay_of(device: bool) -> Layout {
        layout(TextUnits::ONE, device)
    }
}
