use super::Mode;
use super::dark::remap_color;
use super::panel::{self, Fade, LightBox};
use crate::style::{BalloonLook, BalloonShadow, Layout, Part, PartImage, State};
use crate::theme::Color;

const CROSS: [u16; 8] = [
    0b1_1100_0111,
    0b0_1110_1110,
    0b0_0111_1100,
    0b0_0011_1000,
    0b0_0011_1000,
    0b0_0111_1100,
    0b0_1110_1110,
    0b1_1100_0111,
];

const LOOK: BalloonLook = BalloonLook {
    frame: Color::rgb(0, 0, 0),
    fill: (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0xE9, 0xEA, 0xF4)),
    corner: &[5, 3, 2, 1, 1, 0],
    tail: (16, 19, 19),
    title: Color::rgb(0x00, 0x2A, 0x95),
    title_px: 16,
    title_y: 11,
    text: Color::rgb(0, 0, 0),
    body_y: 32,
    line_h: 15,
    bottom: 8,
    icon_at: (13, 12),
    text_x: 53,
    right: 10,
    close: (27, 9, 17, 16),
    cross_at: (4, 4),
    cross: &CROSS,
    cross_ink: (Color::rgb(0x93, 0x94, 0x94), Color::rgb(0xB4, 0x41, 0x3B)),
    icon: 32,
    shadow: Some(SHADOW),
};

/// Half black, softened over 1.2 px, 2 px right and down of the outline: the menus' shadow cast
/// by the balloon's own shape.
const SHADOW: BalloonShadow = BalloonShadow {
    opacity: 0.5,
    blur: 1.2,
    offset: 2.0,
};

pub fn look(mode: Mode) -> BalloonLook {
    let light = LOOK;
    match mode {
        Mode::Light => light,
        Mode::Dark => BalloonLook {
            frame: remap_color(light.frame),
            fill: (remap_color(light.fill.0), remap_color(light.fill.1)),
            title: remap_color(light.title),
            text: remap_color(light.text),
            cross_ink: (remap_color(light.cross_ink.0), light.cross_ink.1),
            ..light
        },
    }
}

const fn ink(v: u32) -> (Color, u8) {
    (Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8), 255)
}

const CLOSE_HOT: LightBox = LightBox {
    outline: ink(0x939494),
    line: Some((ink(0xFFFFFF), ink(0xE9EAEC))),
    fill: (ink(0xF7F8F8), ink(0xDEDFE2)),
    radius: 2.0,
    fade: Fade::Ring,
};

pub fn parts(d: i32) -> [(Part, PartImage); 1] {
    let (_, _, w, h) = LOOK.close;
    let a = panel::light_box(&CLOSE_HOT, w, h, d);
    let close = PartImage::new(a, &[State::Hot], Layout::Vertical).at_scale(d);
    [(Part::BalloonClose, close)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::tooltip::{
        NotifyHit, balloon_size, draw_balloon_tip, draw_notify_balloon, notify_hit, notify_layout,
    };
    use crate::interface::Interface;
    use crate::interfaces::{theme_for, theme_with};
    use crate::raster::{Canvas, Rect};
    use crate::taskbar::Edge;
    use crate::text::TextRenderer;
    use crate::theme::Theme;

    fn rgb(v: u32) -> u32 {
        0xFF00_0000 | v
    }

    fn text(theme: &Theme) -> TextRenderer {
        TextRenderer::load(&theme.fonts)
    }

    /// The opaque pixels of row `y`: `#` the frame, `.` anything else; the shadow is blank.
    fn frame_row(c: &Canvas, y: i32, xs: std::ops::Range<i32>) -> String {
        xs.map(|x| match c.get(x, y) {
            v if v >> 24 < 255 => ' ',
            v if v == rgb(0) => '#',
            _ => '.',
        })
        .collect()
    }

    fn alpha(c: &Canvas, x: i32, y: i32) -> u32 {
        c.get(x, y) >> 24
    }

    #[test]
    fn the_notification_balloon_is_a_shaded_bubble_with_stepped_corners() {
        let theme = theme_for(Interface::Glass);
        let t = text(&theme);
        let lay = notify_layout(
            &theme,
            &t,
            "Update",
            "Ready to install.",
            &[],
            &[],
            None,
            false,
        );
        assert_eq!(
            (lay.bubble_w, lay.bubble_h),
            (200, 55),
            "the least width, one body line"
        );
        assert_eq!((lay.width, lay.height), (205, 55 + 19 + 5));
        let w = lay.bubble_w;
        let c = draw_notify_balloon(&theme, &t, &lay, None, &[], None, None, None);
        let corner: Vec<String> = (0..7).map(|y| frame_row(&c, y, 0..7)).collect();
        assert_eq!(
            corner,
            [
                "     ##", "   ###.", "  ##...", " ##....", " #.....", "##.....", "#......"
            ],
            "the top-left corner"
        );
        let foot: Vec<String> = (48..55).rev().map(|y| frame_row(&c, y, w - 7..w)).collect();
        assert_eq!(
            foot,
            [
                "##     ", ".###   ", "...##  ", "....## ", ".....# ", ".....##", "......#"
            ],
            "the bottom-right corner, turned"
        );
        assert_eq!(c.get(w / 2, 1), rgb(0xFFFFFF), "the fill's first row");
        assert_eq!(c.get(w / 2, 53), rgb(0xE9EAF4), "the fill's last row");
        let v = w - 1 - 16;
        assert_eq!(frame_row(&c, 54, v - 19..v + 2), "##.................##");
        assert_eq!(frame_row(&c, 55, v - 18..v + 1), "##................#");
        assert_eq!(frame_row(&c, 70, v - 4..v + 1), " ##.#");
        assert_eq!(frame_row(&c, 71, v - 2..v + 1), "###");
        assert_eq!(frame_row(&c, 72, v - 2..v + 1), " ##");
        assert_eq!(
            frame_row(&c, 73, v - 2..v + 1),
            "  #",
            "the tail's last row"
        );
        assert_eq!(c.get(v - 3, 56), rgb(0xE9EAF4), "the tail's fill");
    }

    #[test]
    fn the_shadow_follows_the_rounded_bubble_and_the_tail() {
        let theme = theme_for(Interface::Glass);
        let t = text(&theme);
        let lay = notify_layout(
            &theme,
            &t,
            "Update",
            "Ready to install.",
            &[],
            &[],
            None,
            false,
        );
        let c = draw_notify_balloon(&theme, &t, &lay, None, &[], None, None, None);
        let (w, h) = (lay.bubble_w, lay.bubble_h);
        let right: Vec<u32> = (w..w + 5).map(|x| alpha(&c, x, h / 2)).collect();
        assert!(
            right.windows(2).all(|p| p[0] > p[1]),
            "fades out: {right:?}"
        );
        assert!(
            right[0] > 80 && right[4] < 8,
            "from dark to nothing: {right:?}"
        );
        let below: Vec<u32> = (h..h + 5).map(|y| alpha(&c, 40, y)).collect();
        assert_eq!(right, below, "below as beside");
        assert!(
            alpha(&c, w, 1) < right[0] / 2,
            "lighter where the top corner turns"
        );
        assert!(
            alpha(&c, w + 1, h + 1) < alpha(&c, w + 1, h / 2),
            "the bottom corner rounds"
        );
        for (x, y) in [(0, 0), (lay.width - 1, 0), (0, lay.height - 1)] {
            assert_eq!(c.get(x, y), 0, "a clear corner at ({x}, {y})");
        }
        let v = w - 1 - 16;
        assert!(alpha(&c, v + 2, h + 10) > 60, "the tail casts a shadow");
        assert!(alpha(&c, v + 2, h + 19) > 0, "past its tip");
        assert_eq!(alpha(&c, v - 13, h + 10), 0, "nothing left of its slope");
    }

    #[test]
    fn at_scale_2_the_shadow_is_drawn_again_with_soft_curved_edges() {
        let theme = theme_for(Interface::Glass);
        let t = text(&theme);
        let one = notify_layout(&theme, &t, "Update", "Ready.", &[], &[], None, false);
        let two_theme = theme.scaled(2);
        let lay = notify_layout(&two_theme, &t, "Update", "Ready.", &[], &[], None, false);
        assert_eq!((lay.width, lay.height), (2 * one.width, 2 * one.height));
        let c = draw_notify_balloon(&two_theme, &t, &lay, None, &[], None, None, None);
        let (w, h) = (lay.bubble_w, lay.bubble_h);
        // Round the bottom-right corner, each step out along the diagonal is lighter, and no two
        // device px of a design px match as a doubled drawing's would.
        let diag: Vec<u32> = (0..10).map(|k| alpha(&c, w - 4 + k, h - 4 + k)).collect();
        assert!(diag.windows(2).all(|p| p[0] >= p[1]), "{diag:?}");
        let partial = (w..w + 10)
            .flat_map(|x| (h - 12..h + 10).map(move |y| (x, y)))
            .filter(|&(x, y)| (1..255).contains(&alpha(&c, x, y)))
            .count();
        assert!(
            partial > 150,
            "the curved edge is partly covered: {partial}"
        );
        let mut fresh = 0;
        for x in (w..w + 10).step_by(2) {
            for y in (h - 12..h + 10).step_by(2) {
                if alpha(&c, x, y) != alpha(&c, x + 1, y + 1) {
                    fresh += 1;
                }
            }
        }
        assert!(fresh > 20, "not the scale-1 drawing doubled: {fresh}");
    }

    #[test]
    fn the_balloon_pins_each_state_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for scale in [1, 2] {
            let theme = theme_for(Interface::Glass).scaled(scale);
            let t = text(&theme);
            let short = notify_layout(&theme, &t, "Update", "Ready.", &[], &[], None, false);
            let long = notify_layout(
                &theme,
                &t,
                "Updates are ready to install on this computer",
                "Reprise downloaded new versions of three programs. They are installed the \
                 next time you shut down.",
                &["Install now", "Later"],
                &[],
                None,
                false,
            );
            let mut icon = Canvas::new((32 * scale) as u32, (32 * scale) as u32);
            icon.fill_rect(icon.bounds(), Color::rgb(0x30, 0x80, 0xD0));
            let states = [
                ("short", short.clone(), None),
                ("close-hot", short.clone(), Some(NotifyHit::Close)),
                ("top", short.on_edge(Edge::Top), None),
                ("long", long.clone(), Some(NotifyHit::Button(0))),
            ];
            for (name, lay, hot) in states {
                let c = draw_notify_balloon(&theme, &t, &lay, Some(&icon), &[], None, hot, None);
                got.push((format!("{name}@{scale}"), crate::pins::fnv(&c)));
            }
            let tip = crate::controls::tooltip::draw_balloon_tip(
                &theme,
                &t,
                "Turn Off",
                "Ends your session and shuts down the computer.",
            );
            got.push((format!("tip@{scale}"), crate::pins::fnv(&tip)));
        }
        crate::pins::check("glass_balloon", &got);
    }

    #[test]
    fn icon_text_and_close_cross_sit_where_glass_puts_them() {
        let theme = theme_for(Interface::Glass);
        let t = text(&theme);
        let lay = notify_layout(
            &theme,
            &t,
            "Update",
            "Ready to install.",
            &[],
            &[],
            None,
            false,
        );
        assert_eq!(lay.icon_px, 32);
        let mut icon = Canvas::new(32, 32);
        icon.fill_rect(icon.bounds(), Color::rgb(0xFA, 12, 0));
        let c = draw_notify_balloon(&theme, &t, &lay, Some(&icon), &[], None, None, None);
        assert_eq!(c.get(13, 12), rgb(0xFA0C00), "the icon's top-left");
        assert_eq!(c.get(44, 43), rgb(0xFA0C00), "the icon's bottom-right");
        assert_ne!(c.get(12, 12), rgb(0xFA0C00));
        let w = lay.bubble_w;
        let ink = |v: u32, ys: std::ops::Range<i32>| {
            let pts: Vec<(i32, i32)> = ys
                .flat_map(|y| (45..w - 30).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    crate::pins::inks(
                        c.get(x, y),
                        Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
                    )
                })
                .collect();
            let x = pts.iter().map(|p| p.0).min();
            let y = pts.iter().map(|p| p.1).min();
            (x, y)
        };
        let (tx, ty) = ink(0x002A95, 0..30);
        let (bx, by) = ink(0x000000, 30..50);
        assert!(
            tx.is_some_and(|x| (53..=55).contains(&x)),
            "the title from 53 px in, its first glyph's ink past its side bearing: {tx:?}"
        );
        assert!(
            bx.is_some_and(|x| (53..=54).contains(&x)),
            "the body: {bx:?}"
        );
        if t.has_face("Segoe UI") {
            assert_eq!(
                by.zip(ty).map(|(b, t)| b - t),
                Some(19),
                "the body's capitals 19 px under the title's"
            );
        }
        let cross = |c: &Canvas, ink: u32| -> Vec<String> {
            (13..21)
                .map(|y| {
                    (w - 23..w - 14)
                        .map(|x| if c.get(x, y) == rgb(ink) { '#' } else { '.' })
                        .collect()
                })
                .collect()
        };
        let want = [
            "###...###",
            ".###.###.",
            "..#####..",
            "...###...",
            "...###...",
            "..#####..",
            ".###.###.",
            "###...###",
        ];
        assert_eq!(cross(&c, 0x939494), want, "the cross at rest");
        assert_eq!(lay.close, Rect::new(w - 27, 9, 17, 16), "the close box");

        let hot = draw_notify_balloon(
            &theme,
            &t,
            &lay,
            Some(&icon),
            &[],
            None,
            Some(NotifyHit::Close),
            None,
        );
        assert_eq!(cross(&hot, 0xB4413B), want, "the cross under the pointer");
        let b = lay.close;
        assert_eq!(hot.get(b.x, b.y + 8), rgb(0x939494), "the box's left side");
        assert_eq!(hot.get(b.x + 8, b.y), rgb(0x939494), "its top");
        assert_eq!(hot.get(b.x + 8, b.bottom() - 1), rgb(0x939494), "its foot");
        assert_eq!(hot.get(b.x + 8, b.y + 1), rgb(0xFFFFFF), "the line inside");
        assert_eq!(hot.get(b.x + 8, b.y + 2), rgb(0xF7F8F8), "the fill's top");
        assert_ne!(hot.get(b.x, b.y), rgb(0x939494), "a rounded corner");
        let rest = draw_notify_balloon(
            &theme,
            &t,
            &lay,
            Some(&icon),
            &[],
            None,
            Some(NotifyHit::Body),
            None,
        );
        assert_eq!(rest.pixels, c.pixels, "the body lights nothing");
    }

    #[test]
    fn hits_follow_the_glass_layout_on_either_edge() {
        let theme = theme_for(Interface::Glass);
        let t = text(&theme);
        let lay = notify_layout(
            &theme,
            &t,
            "Mail",
            "New message",
            &["Open", "Reply"],
            &[],
            None,
            false,
        );
        let close = lay.close;
        assert_eq!(notify_hit(&lay, close.x, close.y), NotifyHit::Close);
        assert_eq!(
            notify_hit(&lay, close.right() - 1, close.bottom() - 1),
            NotifyHit::Close
        );
        assert_eq!(notify_hit(&lay, close.x - 1, close.y + 4), NotifyHit::Body);
        let [open, reply] = lay.buttons[..] else {
            panic!("two buttons: {:?}", lay.buttons);
        };
        let w = lay.bubble_w;
        assert_eq!(reply.right(), w - 10, "10 px in from the right");
        assert_eq!(open.y, 32 + 15 + 8, "8 px under the body's line");
        assert_eq!(reply.bottom(), lay.bubble_h - 10);
        let top = lay.clone().on_edge(Edge::Top);
        assert_eq!(top.bubble_y, 19);
        assert_eq!(top.height, 19 + lay.bubble_h + 5, "the shadow under it");
        assert_eq!(top.close.y, close.y + 19);
        let b = top.buttons[1];
        assert_eq!(notify_hit(&top, b.x + 3, b.y + 3), NotifyHit::Button(1));
        let rest = draw_notify_balloon(&theme, &t, &top, None, &[], None, None, None);
        let lit = draw_notify_balloon(
            &theme,
            &t,
            &top,
            None,
            &[],
            None,
            Some(NotifyHit::Button(1)),
            None,
        );
        assert_ne!(rest.get(b.x + 5, b.y + 3), lit.get(b.x + 5, b.y + 3), "lit");
        assert_eq!(frame_row(&rest, 0, w - 20..w - 15), "   # ");
        assert_eq!(
            frame_row(&rest, 19, w - 40..w - 33),
            "######.",
            "the frame opens"
        );
    }

    #[test]
    fn the_balloon_tip_is_the_same_bubble_under_its_stem() {
        let theme = theme_for(Interface::Glass);
        let t = text(&theme);
        let body = "Ends your session and shuts down the computer.";
        let (w, h) = balloon_size(&t, &theme, "Turn Off", body);
        let c = draw_balloon_tip(&theme, &t, "Turn Off", body);
        assert_eq!((c.width as i32, c.height as i32), (w, h));
        assert_eq!(h, 19 + 32 + 15 + 8 + 5, "stem, one line, shadow");
        assert_eq!(frame_row(&c, 0, 15..18), " # ", "the stem's tip");
        assert_eq!(frame_row(&c, 19, 14..18), "###.", "the frame opens");
        assert_eq!(frame_row(&c, 19, 0..6), "     #", "the stepped corner");
        assert_ne!(c.get(w - 3, h / 2), 0, "the shadow");
        let has = |v: u32| {
            let ink = Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
            (0..h).any(|y| (13..w).any(|x| crate::pins::inks(c.get(x, y), ink)))
        };
        assert!(has(0x002A95), "the title");
        let left = (19 + 30..19 + 48)
            .flat_map(|y| (2..w - 8).map(move |x| (x, y)))
            .filter(|&(x, y)| crate::pins::inks(c.get(x, y), Color::rgb(0, 0, 0)))
            .map(|(x, _)| x)
            .min();
        assert!(
            left.is_some_and(|x| (13..=14).contains(&x)),
            "the body: {left:?}"
        );
    }

    #[test]
    fn dark_and_scale_2_balloons() {
        let dark = theme_with(
            Interface::Glass,
            crate::blue::Variant::default(),
            false,
            &super::super::Settings {
                mode: Mode::Dark,
                ..super::super::Settings::default()
            },
        );
        let t = text(&dark);
        let lay = notify_layout(&dark, &t, "Update", "Ready.", &[], &[], None, false);
        let c = draw_notify_balloon(&dark, &t, &lay, None, &[], None, None, None);
        assert_eq!(c.get(150, 53), remap_color(LOOK.fill.1).argb(), "dark fill");
        assert_eq!(c.get(150, 0), remap_color(LOOK.frame).argb(), "dark frame");

        let theme = theme_for(Interface::Glass);
        let t = text(&theme);
        let two = theme.scaled(2);
        let lay = notify_layout(&two, &t, "Update", "Ready.", &[], &[], None, false);
        assert_eq!((lay.bubble_w, lay.bubble_h), (400, 110));
        assert_eq!(lay.close, Rect::new(346, 18, 34, 32));
        let c = draw_notify_balloon(&two, &t, &lay, None, &[], None, None, None);
        assert_eq!(frame_row(&c, 0, 8..12), "  ##", "the corner, doubled");
        assert_eq!(frame_row(&c, 2, 4..12), "  ######");
        let v = 398 - 32;
        assert_eq!(frame_row(&c, 109 + 38, v..v + 2), "##", "the tail's tip");
    }

    #[test]
    fn under_a_high_contrast_scheme_the_balloon_is_the_window_colours_in_a_text_outline() {
        use crate::glass::contrast::Contrast;
        crate::pins::fonts();
        let mut got = Vec::new();
        for look in [super::super::Style::Glass, super::super::Style::Onyx] {
            for c in Contrast::ALL {
                let cs = c.colors();
                let glass = super::super::Settings {
                    style: look,
                    contrast: Some(c),
                    ..super::super::Settings::default()
                };
                for s in [1, 2] {
                    let what = format!("{look:?} {}@{s}", c.name());
                    let theme =
                        theme_with(Interface::Glass, Default::default(), false, &glass).scaled(s);
                    let t = text(&theme);
                    let lay = notify_layout(&theme, &t, "Update", "Ready.", &[], &[], None, false);
                    assert_eq!(lay.width, lay.bubble_w, "{what}: no shadow");
                    let draw =
                        |hot| draw_notify_balloon(&theme, &t, &lay, None, &[], None, hot, None);
                    let (rest, lit) = (draw(None), draw(Some(NotifyHit::Close)));
                    assert_eq!(
                        rest.get(lay.bubble_w / 2, 2 * s),
                        cs.window.argb(),
                        "{what}: fill"
                    );
                    assert_eq!(rest.get(5 * s, 0), cs.window_text.argb(), "{what}: outline");
                    for (y, &step) in LOOK.corner.iter().enumerate() {
                        let y = y as i32 * s;
                        let first = (0..10 * s).find(|&x| alpha(&rest, x, y) == 255);
                        assert_eq!(
                            first,
                            Some(step * s),
                            "{what}: the stepped corner at row {y}"
                        );
                    }
                    let lit_px = |c: &Canvas| {
                        let r = lay.close;
                        (r.y..r.bottom())
                            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                            .filter(|&(x, y)| c.get(x, y) == cs.hilight.argb())
                            .count()
                    };
                    assert!(
                        lit_px(&lit) > lit_px(&rest),
                        "{what}: the lit close box is outlined in the highlight"
                    );
                    let tip = crate::controls::tooltip::draw_balloon_tip(
                        &theme,
                        &t,
                        "Turn Off",
                        "Ends your session and shuts down the computer.",
                    );
                    for (name, canvas) in [("rest", &rest), ("close-hot", &lit), ("tip", &tip)] {
                        got.push((format!("{what} {name}"), crate::pins::fnv(canvas)));
                    }
                }
            }
        }
        crate::pins::check("glass/balloon_contrast", &got);
    }
}
