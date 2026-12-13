//! Classic's 3D edges for the generated GTK theme ([`crate::toolkit`]): `gtk3.css` and `gtk4.css` with their
//! placeholders filled in for a colour scheme, and the pictures they read (GTK3 reads no `data:` URLs, so
//! they are files in `gtk-3.0/`). An edge is a stack of 1 px inset box shadows; each ring's bottom-right
//! colour lies over its top-left one. GTK grows only its text with the text size, so the check boxes
//! and radio buttons are drawn, and their nodes sized, with the text ([`TextUnits::len`]); the menu
//! marks grow by its whole multiple ([`TextUnits::small`]), as Reprise's own menus do.

use crate::art::glyph::Glyph;
use crate::classic::trackbar::draw_thumb;
use crate::classic::widgets::{
    Arrow, CLOSE_H, CLOSE_W, CheckState, RADIO, dark_face, draw_arrow_h, draw_arrow_v, draw_bullet,
    draw_caption_button, draw_check, draw_checkbox_disabled, draw_checkbox_held, draw_list_check,
    draw_radio, draw_radio_disabled,
};
use crate::paint::{Backdrop, Look, Paint};
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::theme::{Color, ColorScheme, TextUnits};
use crate::trackbar::{CHANNEL_Y, THUMB_H, THUMB_W};

const RULES: &str = include_str!("gtk3.css");
const GTK4_RULES: &str = include_str!("gtk4.css");

/// GTK4 reads the pictures from the GTK3 half of the theme, beside its own `gtk-4.0/`.
const GTK4_ASSETS: &str = "../gtk-3.0/assets";

pub fn bevels(cs: &ColorScheme, u: TextUnits) -> String {
    filled(RULES, &fills(cs, &|file| format!("{ASSETS}/{file}"), u))
}

pub fn gtk4_bevels(cs: &ColorScheme, u: TextUnits) -> String {
    filled(
        GTK4_RULES,
        &fills(cs, &|file| format!("{GTK4_ASSETS}/{file}"), u),
    )
}

/// [`gtk4_bevels`] with each picture inline as a `data:` URL, for a sheet with no theme beside it.
pub fn gtk4_inline_bevels(cs: &ColorScheme, u: TextUnits) -> String {
    let pictures = assets(cs, u);
    let url = |file: &str| {
        let (_, png) = pictures
            .iter()
            .find(|(name, _)| name == file)
            .expect("every picture the rules name is drawn");
        format!("data:image/png;base64,{}", base64(png))
    };
    filled(GTK4_RULES, &fills(cs, &url, u))
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                DIGITS[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// `rules` with each `%name%` naming one of `fills` replaced by its text; any other `%` stays.
fn filled(rules: &str, fills: &[(&str, String)]) -> String {
    let mut out = String::from("\n");
    let mut rest = rules;
    while let Some(start) = rest.find('%') {
        out += &rest[..start];
        let after = &rest[start + 1..];
        let len = name_len(after);
        match fills.iter().find(|(n, _)| *n == &after[..len]) {
            Some((_, text)) if after[len..].starts_with('%') => {
                out += text;
                rest = &after[len + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out += rest;
    out
}

fn name_len(s: &str) -> usize {
    s.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(s.len())
}

const CHECK: i32 = 13;
/// The radio menu item's dot inset in its check-sized node, so it sits where the check does.
const BULLET_AT: i32 = 4;

/// The placeholders' texts; `url` gives a picture file's URL.
fn fills(
    cs: &ColorScheme,
    url: &dyn Fn(&str) -> String,
    u: TextUnits,
) -> Vec<(&'static str, String)> {
    let field = u.len(FIELD_H) | 1;
    let mut v = vec![
        ("check_px", format!("{}px", u.len(CHECK))),
        ("radio_px", format!("{}px", u.len(RADIO))),
        ("mark_px", format!("{}px", u.small() * CHECK)),
        ("field_h", format!("{field}px")),
        // GTK4's field holds its text with no padding: the GTK3 field's 3 px above and below.
        ("field_box", format!("{}px", field + 6)),
        ("raised", stack(&edge_rings(cs, EdgeStyle::ButtonRaised))),
        (
            "window_raised",
            stack(&edge_rings(cs, EdgeStyle::WindowRaised)),
        ),
        ("sunken", stack(&edge_rings(cs, EdgeStyle::ButtonSunken))),
        ("pushed", stack(&edge_rings(cs, EdgeStyle::ButtonPushed))),
        ("thin_raised", stack(&edge_rings(cs, EdgeStyle::ThinRaised))),
        ("thin_sunken", stack(&edge_rings(cs, EdgeStyle::ThinSunken))),
        ("etched", stack(&etched_rings(cs))),
        // Greyed text as `greyed_passes` draws it: etched on a light face, `gray_text` on a dark one.
        ("greyed", greyed_ink(cs).into()),
        ("greyed_etch", greyed_etch(cs).into()),
        (
            "pressed",
            stack(&[
                (cs.window_frame, cs.window_frame),
                (cs.button_shadow, cs.button_shadow),
            ]),
        ),
        // The default button: a text-coloured ring round the raised edge.
        ("default", {
            let mut rings = vec![(cs.button_text, cs.button_text)];
            rings.extend(edge_rings(cs, EdgeStyle::ButtonRaised));
            stack(&rings)
        }),
    ];
    v.extend(thumb_fills(u.small()));
    v.extend(ART.iter().map(|&name| {
        let text = format!(
            "-gtk-scaled(url(\"{}\"), url(\"{}\"))",
            url(&format!("{name}.png")),
            url(&format!("{name}@2.png"))
        );
        (name, text)
    }));
    v
}

fn greyed_ink(cs: &ColorScheme) -> &'static str {
    match dark_face(cs) {
        true => "@insensitive_fg_color",
        false => "@reprise_shadow",
    }
}

fn greyed_etch(cs: &ColorScheme) -> &'static str {
    match dark_face(cs) {
        true => "none",
        false => "1px 1px @reprise_hilight",
    }
}

/// The sheet's scale trough height, which does not grow with the text.
const TROUGH: i32 = 4;
/// The scale's padding round its trough, which the thumb may not reach past.
const SCALE_PAD: i32 = 12;
/// A field's text height at 100% text. It is kept odd at every text size, so a spin button,
/// 2 px shorter than its field's padded height, is odd too.
const FIELD_H: i32 = 15;

/// A scale thumb's size and margins at `k` times its 100% size: the pointed thumb's top lies
/// [`CHANNEL_Y`] rows above the trough, as on the trackbar; a square thumb is centred on it. The
/// side margins leave GTK a thumb at least 1 px long, which it draws at its full width.
fn thumb_fills(k: i32) -> [(&'static str, String); 8] {
    let (w, h) = (k * THUMB_W, k * THUMB_H);
    let side = (w - 1) / 2;
    let (above, below, square) = (
        k * CHANNEL_Y,
        h - TROUGH - k * CHANNEL_Y,
        (h - TROUGH + 1) / 2,
    );
    let pad = |reach: i32| format!("{}px", reach.max(SCALE_PAD));
    [
        ("thumb_w", format!("{w}px")),
        ("thumb_h", format!("{h}px")),
        (
            "thumb_margin",
            format!("-{above}px -{side}px -{below}px -{side}px"),
        ),
        ("square_margin", format!("-{square}px -{side}px")),
        ("vsquare_margin", format!("-{side}px -{square}px")),
        ("scale_pad_above", pad(above.max(square))),
        ("scale_pad_below", pad(below.max(square))),
        ("scale_pad_across", pad(square)),
    ]
}

pub const ASSETS: &str = "assets";

const ART: [&str; 39] = [
    "check_off",
    "check_on",
    "check_mixed",
    "check_off_held",
    "check_on_held",
    "check_off_greyed",
    "check_on_greyed",
    "radio_off",
    "radio_on",
    "radio_off_greyed",
    "radio_on_greyed",
    "list_check_off",
    "list_check_on",
    "menu_check",
    "menu_check_lit",
    "menu_check_greyed",
    "menu_radio",
    "menu_radio_lit",
    "menu_radio_greyed",
    "arrow_up",
    "arrow_down",
    "arrow_left",
    "arrow_right",
    "arrow_up_greyed",
    "arrow_down_greyed",
    "arrow_left_greyed",
    "arrow_right_greyed",
    "dither",
    "etched_border",
    "scale_thumb",
    "scale_thumb_speckled",
    "caption_close",
    "caption_maximize",
    "caption_restore",
    "caption_minimize",
    "caption_close_pressed",
    "caption_maximize_pressed",
    "caption_restore_pressed",
    "caption_minimize_pressed",
];

pub fn assets(cs: &ColorScheme, u: TextUnits) -> Vec<(String, Vec<u8>)> {
    [(1, ""), (2, "@2")]
        .into_iter()
        .flat_map(|(s, tag)| {
            ART.iter()
                .zip(art(cs, s, u))
                .map(move |(name, c)| (format!("{name}{tag}.png"), rgba_png(&c)))
        })
        .collect()
}

fn edge_rings(cs: &ColorScheme, style: EdgeStyle) -> Vec<(Color, Color)> {
    rings_of(|c, r| c.edge_t(r, style, cs, 1))
}

fn etched_rings(cs: &ColorScheme) -> Vec<(Color, Color)> {
    rings_of(|c, r| c.etched_frame_t(r, cs, 1))
}

fn rings_of(draw: impl FnOnce(&mut Canvas, Rect)) -> Vec<(Color, Color)> {
    let mut c = Canvas::new(6, 6);
    let r = c.bounds();
    draw(&mut c, r);
    let color = |p: u32| Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
    (0..2)
        .map(|i| (c.get(i, 2), c.get(5 - i, 2)))
        .take_while(|&(tl, _)| tl >> 24 != 0)
        .map(|(tl, br)| (color(tl), color(br)))
        .collect()
}

/// `rings` as a `box-shadow` list, innermost ring first, each ring's bottom-right after its top-left.
fn stack(rings: &[(Color, Color)]) -> String {
    rings
        .iter()
        .enumerate()
        .rev()
        .map(|(i, ring)| (ring, i + 1))
        .map(|(&(tl, br), n)| {
            format!(
                "inset {n}px {n}px {}, inset -{n}px -{n}px {}",
                hex(tl),
                hex(br)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// [`ART`] at scale `s` for text grown by `u`.
fn art(cs: &ColorScheme, s: i32, u: TextUnits) -> Vec<Canvas> {
    let k = u.small();
    let p = Paint {
        cs,
        look: &Look::Classic,
        s: s * k,
        back: Backdrop::Face,
        active: true,
        access_keys: true,
        maximized: false,
        text: crate::theme::TextUnits::ONE,
    };
    let draw = |w: i32, h: i32, f: &dyn Fn(&mut Canvas, Rect)| {
        let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
        let r = c.bounds();
        f(&mut c, r);
        c
    };
    let (check_px, radio_px, mark_px) = (u.len(CHECK), u.len(RADIO), k * CHECK);
    let check = |state, held| {
        draw(check_px, check_px, &|c, r| {
            draw_checkbox_held(c, &p, r, state, held)
        })
    };
    let arrow = |dir: Arrow, greyed: bool| {
        draw(16, 16, &|c, r| {
            let one = |c: &mut Canvas, r: Rect, ink| match dir {
                Arrow::Up => draw_arrow_v(c, r, s, false, ink),
                Arrow::Down => draw_arrow_v(c, r, s, true, ink),
                Arrow::Left => draw_arrow_h(c, r, s, false, ink),
                Arrow::Right => draw_arrow_h(c, r, s, true, ink),
            };
            if greyed {
                let down_right = Rect::new(r.x + s, r.y + s, r.width, r.height);
                one(c, down_right, cs.button_hilight);
                one(c, r, cs.button_shadow);
            } else {
                one(c, r, cs.button_text);
            }
        })
    };
    let greyed_check = |on| {
        draw(check_px, check_px, &|c, r| {
            draw_checkbox_disabled(c, &p, r, on)
        })
    };
    let radio = |on| draw(radio_px, radio_px, &|c, r| draw_radio(c, &p, r, on));
    let greyed_radio = |on| {
        draw(radio_px, radio_px, &|c, r| {
            draw_radio_disabled(c, &p, r, on)
        })
    };
    let list_check = |on| draw(check_px, check_px, &|c, r| draw_list_check(c, &p, r, on));
    let menu_check = |ink| draw(mark_px, mark_px, &|c, r| draw_check(c, r, s * k, ink));
    let greyed_menu_check = draw(mark_px, mark_px, &|c, r| {
        let down_right = Rect::new(r.x + s, r.y + s, r.width, r.height);
        draw_check(c, down_right, s * k, cs.button_hilight);
        draw_check(c, r, s * k, cs.button_shadow);
    });
    let bullet = |c: &mut Canvas, r: Rect, ink| {
        let at = BULLET_AT * s * k;
        draw_bullet(c, r.x + at, r.y + at, s * k, ink);
    };
    let menu_radio = |ink| draw(mark_px, mark_px, &|c, r| bullet(c, r, ink));
    let thumb = |enabled| {
        draw(k * THUMB_W, k * THUMB_H, &|c, _| {
            draw_thumb(c, cs, Rect::new(0, 0, THUMB_W, THUMB_H), enabled, s, k)
        })
    };
    let caption = |glyph, pressed| {
        draw(CLOSE_W, CLOSE_H, &|c, r| {
            draw_caption_button(c, cs, r, glyph, pressed, s)
        })
    };
    let greyed_menu_radio = draw(mark_px, mark_px, &|c, r| {
        let down_right = Rect::new(r.x + s, r.y + s, r.width, r.height);
        bullet(c, down_right, cs.button_hilight);
        bullet(c, r, cs.button_shadow);
    });
    vec![
        check(CheckState::Off, false),
        check(CheckState::On, false),
        check(CheckState::Mixed, false),
        check(CheckState::Off, true),
        check(CheckState::On, true),
        greyed_check(false),
        greyed_check(true),
        radio(false),
        radio(true),
        greyed_radio(false),
        greyed_radio(true),
        list_check(false),
        list_check(true),
        menu_check(cs.menu_text),
        menu_check(cs.hilight_text),
        greyed_menu_check,
        menu_radio(cs.menu_text),
        menu_radio(cs.hilight_text),
        greyed_menu_radio,
        arrow(Arrow::Up, false),
        arrow(Arrow::Down, false),
        arrow(Arrow::Left, false),
        arrow(Arrow::Right, false),
        arrow(Arrow::Up, true),
        arrow(Arrow::Down, true),
        arrow(Arrow::Left, true),
        arrow(Arrow::Right, true),
        draw(2, 2, &|c, r| {
            c.dither_rect_t(r, cs.button_face, cs.button_hilight, s)
        }),
        draw(5, 5, &|c, r| c.etched_frame_t(r, cs, s)),
        thumb(true),
        thumb(false),
        caption(Glyph::Close, false),
        caption(Glyph::Maximize, false),
        caption(Glyph::Restore, false),
        caption(Glyph::Minimize, false),
        caption(Glyph::Close, true),
        caption(Glyph::Maximize, true),
        caption(Glyph::Restore, true),
        caption(Glyph::Minimize, true),
    ]
}

fn rgba_png(c: &Canvas) -> Vec<u8> {
    let (w, h) = c.device_size();
    let rgba: Vec<u8> = c
        .pixels
        .iter()
        .flat_map(|&p| {
            let a = p >> 24;
            // Premultiplied to straight; a clear pixel stays zero.
            let un = |v: u32| ((v & 0xff) * 255).checked_div(a).unwrap_or(0) as u8;
            [un(p >> 16), un(p >> 8), un(p), a as u8]
        })
        .collect();
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    // Writing a few hundred bytes into a Vec cannot fail.
    let mut wr = enc.write_header().expect("png header");
    wr.write_image_data(&rgba).expect("png data");
    wr.finish().expect("png end");
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(cs: &ColorScheme) -> String {
        let css = bevels(cs, TextUnits::ONE);
        assert_filled(&css);
        css
    }

    fn assert_filled(css: &str) {
        for (i, _) in css.match_indices('%') {
            let after = &css[i + 1..];
            let len = name_len(after);
            assert!(
                !after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'),
                "%{}% is left",
                &after[..len]
            );
        }
    }

    fn rule<'a>(css: &'a str, selector: &str) -> &'a str {
        let at = css
            .find(&format!("\n{selector}"))
            .unwrap_or_else(|| panic!("no rule for {selector}"));
        let end = css[at..].find('}').unwrap();
        &css[at..at + end]
    }

    /// The first rule starting with `selector` that sets a box shadow.
    fn shadowed<'a>(css: &'a str, selector: &str) -> &'a str {
        let mut from = 0;
        while let Some(at) = css[from..].find(&format!("\n{selector}")) {
            let at = from + at;
            let r = &css[at..at + css[at..].find('}').unwrap()];
            if r.contains("box-shadow") {
                return r;
            }
            from = at + 1;
        }
        panic!("no shadowed rule for {selector}")
    }

    #[test]
    fn standard_edges() {
        let css = sheet(&ColorScheme::default());
        let raised = "inset 2px 2px #d4d0c8, inset -2px -2px #808080, \
                      inset 1px 1px #ffffff, inset -1px -1px #404040";
        assert!(rule(&css, "button, button:hover").contains(&format!("box-shadow: {raised};")));
        assert!(rule(&css, "entry, entry:focus").contains(
            "box-shadow: inset 2px 2px #404040, inset -2px -2px #d4d0c8, \
             inset 1px 1px #808080, inset -1px -1px #ffffff;"
        ));
        assert!(
            rule(&css, "button:active, button:backdrop:active").contains(
                "box-shadow: inset 2px 2px #808080, inset -2px -2px #808080, \
             inset 1px 1px #000000, inset -1px -1px #000000;"
            )
        );
        assert!(rule(&css, "button.default").contains(
            "box-shadow: inset 3px 3px #d4d0c8, inset -3px -3px #808080, \
             inset 2px 2px #ffffff, inset -2px -2px #404040, \
             inset 1px 1px #000000, inset -1px -1px #000000;"
        ));
        assert!(rule(&css, "scrollbar slider").contains(
            "box-shadow: inset 2px 2px #ffffff, inset -2px -2px #808080, \
             inset 1px 1px #d4d0c8, inset -1px -1px #404040;"
        ));
        assert!(
            rule(&css, "button.flat:hover")
                .contains("box-shadow: inset 1px 1px #ffffff, inset -1px -1px #808080;")
        );
    }

    #[test]
    fn a_disabled_progress_bar_draws_grey_blocks_along_its_orientation() {
        let css = sheet(&ColorScheme::default());
        let grey = "@insensitive_fg_color 0, @insensitive_fg_color 6px, transparent 6px";
        assert!(
            rule(
                &css,
                "progressbar.horizontal > trough > progress:disabled {"
            )
            .contains(&format!("repeating-linear-gradient(to right, {grey}"))
        );
        assert!(
            rule(&css, "progressbar.vertical > trough > progress:disabled {")
                .contains(&format!("repeating-linear-gradient(to bottom, {grey}"))
        );
    }

    #[test]
    fn the_sheet_reads_only_defined_colours() {
        let cs = ColorScheme::default();
        let css = crate::toolkit::gtk3_css(&cs, crate::interface::Interface::Classic, 100);
        let defined: Vec<&str> = css
            .lines()
            .filter_map(|l| l.strip_prefix("@define-color "))
            .filter_map(|l| l.split(' ').next())
            .collect();
        for word in RULES.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@')) {
            if let Some(name) = word.strip_prefix('@') {
                assert!(defined.contains(&name), "@{name} is not defined");
            }
        }
        assert!(
            css.ends_with(&bevels(&cs, TextUnits::ONE)),
            "the edges come last"
        );
        let gtk4 = crate::toolkit::gtk4_theme_css(&cs, crate::interface::Interface::Classic, 100);
        for word in GTK4_RULES.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@')) {
            if let Some(name) = word.strip_prefix('@') {
                assert!(defined.contains(&name), "GTK4: @{name} is not defined");
            }
        }
        assert!(
            gtk4.ends_with(&gtk4_bevels(&cs, TextUnits::ONE)),
            "GTK4: the edges come last"
        );
    }

    #[test]
    fn gtk4_draws_the_same_edges_as_gtk3() {
        let cs = ColorScheme::default();
        let (gtk3, gtk4) = (sheet(&cs), gtk4_bevels(&cs, TextUnits::ONE));
        assert_filled(&gtk4);
        let shadow = |css: &str, sel: &str| {
            let r = rule(css, sel);
            let at = r.find("box-shadow: ").unwrap() + "box-shadow: ".len();
            r[at..at + r[at..].find(';').unwrap()].to_string()
        };
        for (sel3, sel4) in [
            ("button, button:hover", "button, button:hover"),
            (
                "button:active, button:backdrop:active",
                "button:active, button.keyboard-activating",
            ),
            (
                "button:checked, button:checked:hover",
                "button:checked, button:checked:hover",
            ),
            ("button.default", "button.default"),
            ("button.flat:hover", "button.flat:hover"),
            ("entry, entry:focus", "entry, entry:focus-within"),
            ("scrollbar slider", "scrollbar > range > trough > slider"),
            (
                ".frame, .frame:backdrop",
                ".frame, .frame:backdrop, scrolledwindow.frame",
            ),
            (".csd menu", "popover.menu.background > contents"),
            ("menubar > menuitem:hover", "menubar > item:hover"),
            (
                "notebook > header.top > tabs > tab:checked",
                "notebook > header.top > tabs > tab:checked",
            ),
            (
                "treeview.view header button",
                "columnview.view > header > button",
            ),
            ("progressbar trough", "progressbar > trough"),
            (
                "combobox button.combo",
                "dropdown > button, combobox > box > button.combo, dropdown > button:hover",
            ),
            ("combobox arrow", "dropdown arrow"),
            ("scale trough", "scale > trough"),
            (
                "scale.horizontal.marks-before slider",
                "scale.horizontal.marks-before > trough > slider",
            ),
        ] {
            assert_eq!(shadow(&gtk4, sel4), shadow(&gtk3, sel3), "{sel4}");
        }
        assert!(rule(&gtk4, "check, check:hover, check:backdrop {").contains("check_off.png"));
        assert!(rule(&gtk4, "radio:checked, radio:checked:hover").contains("radio_on.png"));
        assert!(rule(&gtk4, "scrollbar, scrollbar.top").contains("dither.png"));
    }

    #[test]
    fn side_and_bottom_tabs_draw_their_own_edges() {
        let cs = ColorScheme::default();
        let flat = |r: &str| r.split_whitespace().collect::<Vec<_>>().join(" ");
        let (hi, sh, dk) = ("@reprise_hilight", "@reprise_shadow", "@reprise_dk_shadow");
        for css in [sheet(&cs), gtk4_bevels(&cs, TextUnits::ONE)] {
            for (sel, edge) in [
                (
                    "notebook > header.bottom > tabs > tab:checked",
                    format!("inset 1px 0 {hi}, inset -2px -2px {sh}, inset -1px -1px {dk}"),
                ),
                (
                    "notebook > header.left > tabs > tab:checked",
                    format!("inset 1px 1px {hi}, inset 0 -2px {sh}, inset 0 -1px {dk}"),
                ),
                (
                    "notebook > header.right > tabs > tab:checked",
                    format!("inset 0 1px {hi}, inset -2px -2px {sh}, inset -1px -1px {dk}"),
                ),
                (
                    "notebook > stack:not(:only-child)",
                    format!("inset -2px -2px {sh}, inset 1px 1px {hi}, inset -1px -1px {dk}"),
                ),
                (
                    "notebook > header.top + stack",
                    format!("inset -2px -2px {sh}, inset 1px 0 {hi}, inset -1px -1px {dk}"),
                ),
                (
                    "notebook > header.left + stack",
                    format!("inset -2px -2px {sh}, inset 0 1px {hi}, inset -1px -1px {dk}"),
                ),
                ("notebook > header.left {", format!("inset -1px 0 {hi}")),
            ] {
                assert!(
                    flat(rule(&css, sel)).contains(&format!("box-shadow: {edge};")),
                    "{sel}: {edge}"
                );
            }
            for (side, edge) in [
                ("top", format!("inset 0 -1px {hi}")),
                ("bottom", format!("inset 0 2px {dk}, inset 0 1px {sh}")),
                ("left", format!("inset -1px 0 {hi}")),
                ("right", format!("inset 2px 0 {dk}, inset 1px 0 {sh}")),
            ] {
                let unpicked = flat(shadowed(
                    &css,
                    &format!("notebook > header.{side} > tabs > tab, "),
                ));
                assert!(
                    unpicked.contains(&format!("{edge};")),
                    "an unpicked {side} tab paints the page's edge over its own sides"
                );
            }
            assert!(rule(&css, "notebook > header.bottom {").contains("margin-top: -2px;"));
            assert!(rule(&css, "notebook > header.right {").contains("margin-left: -2px;"));
        }
    }

    #[test]
    fn a_linked_groups_end_buttons_are_square() {
        let css = sheet(&ColorScheme::default());
        let ends = rule(
            &css,
            ".linked > button:first-child, .linked > button:last-child,",
        );
        for sel in [
            ".linked > button:only-child",
            ".linked.vertical > button:first-child",
            ".linked.vertical > button:last-child",
            ".linked:not(.vertical) > entry:first-child",
        ] {
            assert!(ends.contains(sel), "{sel}");
        }
        assert!(ends.contains("border-radius: 0;") && ends.contains("-gtk-outline-radius: 0;"));
    }

    #[test]
    fn a_checked_header_bar_toggle_draws_pushed_in() {
        let cs = ColorScheme::default();
        // The whole selector list of the rule holding `anchor`, from the end of the rule before it.
        let selectors = |css: &str, anchor: &str| -> Vec<String> {
            let at = css
                .find(anchor)
                .unwrap_or_else(|| panic!("no rule for {anchor}"));
            let before = &css[..at];
            let start = before.rfind('}').map_or(0, |i| i + 1);
            let start = before[start..].rfind("*/").map_or(start, |i| start + i + 2);
            css[start..at + css[at..].find('{').unwrap()]
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let shaded = selectors(
            include_str!("../toolkit/gtk3.css"),
            ".titlebar:not(headerbar) stackswitcher button:checked,",
        );
        let pushed = format!(
            "box-shadow: {};",
            stack(&edge_rings(&cs, EdgeStyle::ButtonPushed))
        );
        for css in [sheet(&cs), gtk4_bevels(&cs, TextUnits::ONE)] {
            let anchor = "button:checked, button:checked:hover, button:backdrop:checked,";
            let checked = selectors(&css, anchor);
            let greyed = selectors(&css, "button:disabled, button:backdrop:disabled,");
            let flat = selectors(&css, "button.flat:checked, button.flat:checked:hover,");
            for sel in &shaded {
                assert!(checked.contains(sel), "{sel} draws pushed in");
                let disabled = match sel.strip_suffix(":checked:backdrop") {
                    Some(base) => format!("{base}:backdrop:disabled:checked"),
                    None => sel.replace(":checked", ":disabled:checked"),
                };
                assert!(greyed.contains(&disabled), "{disabled} draws greyed");
                if sel.contains("button.toggle") {
                    let thin = sel.replace("button.toggle", "button.flat.toggle");
                    assert!(flat.contains(&thin), "{thin} draws thin sunken");
                }
            }
            let body = rule(&css, anchor);
            assert!(
                body.contains(&pushed) && body.contains("dither.png"),
                "the checked rule draws a pushed edge over the dither"
            );
        }
    }

    #[test]
    fn a_popover_is_a_square_raised_box_with_no_arrow() {
        let cs = ColorScheme::default();
        let raised = "box-shadow: inset 2px 2px #ffffff, inset -2px -2px #808080, \
                      inset 1px 1px #d4d0c8, inset -1px -1px #404040;";
        let gtk3 = sheet(&cs);
        let node = rule(&gtk3, ".csd popover.background, popover.background");
        for want in ["border: none;", "border-radius: 0;", raised] {
            assert!(node.contains(want), "GTK3: {want}");
        }
        let item = rule(&gtk3, "modelbutton.flat, modelbutton.flat:hover");
        for want in [
            "min-height: 13px;",
            "padding: 2px 6px;",
            "border-radius: 0;",
        ] {
            assert!(item.contains(want), "GTK3 menu item: {want}");
        }
        for (sel, pic) in [
            (
                "modelbutton check, modelbutton check:hover, modelbutton check:backdrop,\nmodelbutton check:active {",
                "check_off",
            ),
            ("modelbutton check:checked, ", "check_on"),
            ("modelbutton check:checked:disabled {", "check_on_greyed"),
            (
                "modelbutton radio, modelbutton radio:hover, modelbutton radio:backdrop,\nmodelbutton radio:active {",
                "radio_off",
            ),
            ("modelbutton radio:checked, ", "radio_on"),
        ] {
            assert!(
                rule(&gtk3, sel).contains(&format!("assets/{pic}.png")),
                "{sel}"
            );
        }
        let gtk4 = gtk4_bevels(&cs, TextUnits::ONE);
        let node = rule(&gtk4, "popover.background, popover.background:backdrop {");
        for want in [
            "border: none;",
            "background-color: transparent;",
            "box-shadow: none;",
        ] {
            assert!(node.contains(want), "GTK4 node: {want}");
        }
        let contents = rule(&gtk4, "popover.background > contents {");
        for want in ["border: none;", "border-radius: 0;", raised] {
            assert!(contents.contains(want), "GTK4 contents: {want}");
        }
        let arrow = rule(&gtk4, "popover.background > arrow, popover.menu > arrow {");
        for none in ["border: none;", "background: none;", "box-shadow: none;"] {
            assert!(arrow.contains(none), "GTK4 arrow: {none}");
        }
    }

    #[test]
    fn gtk4_reads_the_pictures_beside_gtk3s() {
        let cs = ColorScheme::default();
        let gtk4 = gtk4_bevels(&cs, TextUnits::ONE);
        let names: Vec<String> = assets(&cs, TextUnits::ONE)
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        let mut used = 0;
        for url in gtk4.split("url(\"").skip(1) {
            let path = &url[..url.find('"').unwrap()];
            let name = path
                .strip_prefix("../gtk-3.0/assets/")
                .unwrap_or_else(|| panic!("{path} is not in gtk-3.0/assets"));
            assert!(names.iter().any(|n| n == name), "{name} is not written");
            used += 1;
        }
        assert!(used > 0);
    }

    #[test]
    fn inline_bevels_carry_the_theme_pictures_as_data() {
        let (cs, u) = (ColorScheme::default(), TextUnits::new(150, 100));
        let (files, inline) = (gtk4_bevels(&cs, u), gtk4_inline_bevels(&cs, u));
        let pictures = assets(&cs, u);
        let (files, inline): (Vec<&str>, Vec<&str>) = (
            files.split("url(\"").collect(),
            inline.split("url(\"").collect(),
        );
        assert_eq!(files.len(), inline.len());
        assert!(files.len() > 1);
        assert_eq!(files[0], inline[0]);
        for (file, data) in files[1..].iter().zip(&inline[1..]) {
            let (path, rest) = file.split_once('"').unwrap();
            let name = path.strip_prefix("../gtk-3.0/assets/").unwrap();
            let png = &pictures.iter().find(|(n, _)| n == name).unwrap().1;
            let want = format!("data:image/png;base64,{}\"{rest}", base64(png));
            assert!(
                *data == want,
                "{name} is inline, the rest of the rule unchanged"
            );
        }
    }

    #[test]
    fn base64_pads_to_whole_quads() {
        for (bytes, want) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(bytes.as_bytes()), want);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn a_scheme_brings_its_own_edges() {
        let cs = crate::schemes::scheme("High Contrast Black").unwrap();
        let css = sheet(&cs);
        let want = format!(
            "inset 2px 2px {}, inset -2px -2px {}, inset 1px 1px {}, inset -1px -1px {}",
            hex(cs.button_light),
            hex(cs.button_shadow),
            hex(cs.button_hilight),
            hex(cs.button_dk_shadow),
        );
        assert!(rule(&css, "button, button:hover").contains(&want));
    }

    #[test]
    fn the_art_is_classics_own_drawing() {
        let cs = ColorScheme::default();
        let files = assets(&cs, TextUnits::ONE);
        let css = sheet(&cs);
        assert_eq!(files.len(), 2 * ART.len());
        for (name, _) in &files {
            assert!(
                css.contains(&format!("url(\"{ASSETS}/{name}\")")),
                "{name} unused"
            );
        }
        let decode = |name: &str| {
            let bytes = &files.iter().find(|(n, _)| n == name).unwrap().1;
            let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut buf = vec![0; r.output_buffer_size().unwrap()];
            let info = r.next_frame(&mut buf).unwrap();
            (info.width, buf)
        };
        let px = |(w, buf): &(u32, Vec<u8>), x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };
        let on = decode("check_on.png");
        assert_eq!(on.0, 13);
        assert_eq!(
            px(&on, 0, 0),
            [0x80, 0x80, 0x80, 255],
            "shadow at the top-left"
        );
        assert_eq!(
            px(&on, 1, 1),
            [0x40, 0x40, 0x40, 255],
            "dark shadow inside it"
        );
        assert_eq!(
            px(&on, 12, 12),
            [255, 255, 255, 255],
            "hilight at the bottom-right"
        );
        assert_eq!(px(&on, 3, 5), [0, 0, 0, 255], "the mark's first stroke");
        assert_eq!(px(&decode("check_off.png"), 3, 5), [255, 255, 255, 255]);
        let on2 = decode("check_on@2.png");
        assert_eq!(on2.0, 26);
        assert_eq!(px(&on2, 7, 11), px(&on, 3, 5));
        assert_eq!(px(&on2, 3, 3), px(&on, 1, 1));
        let radio = decode("radio_on.png");
        assert_eq!(radio.0, 12);
        assert_eq!(px(&radio, 0, 0)[3], 0, "a round radio's corner is clear");
        assert_eq!(px(&radio, 5, 5), [0, 0, 0, 255], "the dot");
        let dither = decode("dither.png");
        assert_eq!(px(&dither, 0, 0)[..3], px(&dither, 1, 1)[..3]);
        assert_ne!(px(&dither, 0, 0)[..3], px(&dither, 1, 0)[..3]);
        let greyed = decode("arrow_up_greyed.png");
        assert_eq!(px(&greyed, 4, 9), [0x80, 0x80, 0x80, 255]);
        assert_eq!(px(&greyed, 4, 10)[3], 0);
        assert_eq!(px(&greyed, 11, 10), [255, 255, 255, 255]);
    }

    #[test]
    fn a_greyed_menu_check_is_etched() {
        let cs = ColorScheme::default();
        let css = sheet(&cs);
        let greyed = "menu menuitem check:checked:disabled, .menu menuitem check:checked:disabled,";
        assert!(rule(&css, greyed).contains("menu_check_greyed.png"));
        assert!(rule(&css, "menu menuitem:hover check:checked,").contains("menu_check_lit.png"));
        let files = assets(&cs, TextUnits::ONE);
        let px = |name: &str, x: u32, y: u32| {
            let bytes = &files.iter().find(|(n, _)| n == name).unwrap().1;
            let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut buf = vec![0; r.output_buffer_size().unwrap()];
            let info = r.next_frame(&mut buf).unwrap();
            let i = ((y * info.width + x) * 4) as usize;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };
        assert_eq!(
            px("menu_check.png", 9, 3),
            [0, 0, 0, 255],
            "the mark's last stroke"
        );
        assert_eq!(px("menu_check.png", 10, 6)[3], 0, "clear beside it");
        assert_eq!(px("menu_check_lit.png", 9, 3), [255, 255, 255, 255]);
        let greyed = "menu_check_greyed.png";
        assert_eq!(
            px(greyed, 9, 3),
            [0x80, 0x80, 0x80, 255],
            "the mark in shadow"
        );
        assert_eq!(
            px(greyed, 10, 6),
            [255, 255, 255, 255],
            "its hilight a pixel down-right"
        );
    }

    #[test]
    fn a_greyed_menu_radio_dot_is_etched() {
        let cs = ColorScheme::default();
        let css = sheet(&cs);
        let greyed = "menu menuitem radio:checked:disabled, .menu menuitem radio:checked:disabled,";
        assert!(rule(&css, greyed).contains("menu_radio_greyed.png"));
        assert!(rule(&css, "menu menuitem:hover radio:checked,").contains("menu_radio_lit.png"));
        assert!(rule(&css, "menu menuitem radio:checked,").contains("menu_radio.png"));
        let unchecked = rule(&css, "menu menuitem check, .menu menuitem check,");
        assert!(unchecked.contains("menu menuitem radio:disabled,"));
        assert!(unchecked.contains("-gtk-icon-source: none;"));
        let files = assets(&cs, TextUnits::ONE);
        let px = |name: &str, x: u32, y: u32| {
            let bytes = &files.iter().find(|(n, _)| n == name).unwrap().1;
            let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut buf = vec![0; r.output_buffer_size().unwrap()];
            let info = r.next_frame(&mut buf).unwrap();
            let node = if name.contains("@2") { 26 } else { 13 };
            assert_eq!(info.width, node, "{name} fills the check's node");
            let i = ((y * info.width + x) * 4) as usize;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };
        assert_eq!(
            px("menu_radio.png", 4, 5),
            [0, 0, 0, 255],
            "the dot's left edge"
        );
        assert_eq!(
            px("menu_radio.png", 9, 5),
            [0, 0, 0, 255],
            "the dot's right edge"
        );
        assert_eq!(px("menu_radio.png", 4, 4)[3], 0, "a clear corner");
        assert_eq!(px("menu_radio.png", 10, 6)[3], 0, "clear beside it");
        assert_eq!(px("menu_radio_lit.png", 9, 5), [255, 255, 255, 255]);
        assert_eq!(
            px("menu_radio@2.png", 8, 10),
            [0, 0, 0, 255],
            "at scale 2 the dot's left edge"
        );
        assert_eq!(
            px("menu_radio@2.png", 8, 8)[3],
            0,
            "a clear corner at scale 2"
        );
        assert_eq!(
            px("menu_radio@2.png", 20, 10)[3],
            0,
            "clear beside it at scale 2"
        );
        let greyed = "menu_radio_greyed.png";
        assert_eq!(
            px(greyed, 9, 5),
            [0x80, 0x80, 0x80, 255],
            "the dot in shadow"
        );
        assert_eq!(
            px(greyed, 10, 6),
            [255, 255, 255, 255],
            "its hilight a pixel down-right"
        );
    }

    /// At 200% text the check boxes, radio buttons and menu marks are their 100% pictures doubled
    /// pixel for pixel, in nodes twice as large; the arrows and the dither keep their size.
    #[test]
    fn at_200_percent_the_check_boxes_and_radios_double() {
        let cs = ColorScheme::default();
        let double = TextUnits::new(200, 100);
        let (one, two) = (assets(&cs, TextUnits::ONE), assets(&cs, double));
        let decode = |files: &[(String, Vec<u8>)], name: &str| {
            let bytes = &files.iter().find(|(n, _)| n == name).unwrap().1;
            let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut buf = vec![0; r.output_buffer_size().unwrap()];
            let info = r.next_frame(&mut buf).unwrap();
            (info.width, info.height, buf)
        };
        for name in [
            "check_on",
            "check_mixed",
            "radio_on",
            "list_check_on",
            "menu_check",
            "menu_radio",
            "menu_radio_lit",
            "arrow_up",
            "dither",
        ] {
            for tag in ["", "@2"] {
                let file = format!("{name}{tag}.png");
                let (w, h, small) = decode(&one, &file);
                let (gw, gh, big) = decode(&two, &file);
                if matches!(name, "arrow_up" | "dither") {
                    assert_eq!((gw, gh), (w, h), "{file} keeps its size");
                    continue;
                }
                assert_eq!((gw, gh), (2 * w, 2 * h), "{file} doubles");
                for y in 0..gh {
                    for x in 0..gw {
                        let at = |buf: &[u8], w: u32, x: u32, y: u32| {
                            let i = ((y * w + x) * 4) as usize;
                            buf[i..i + 4].to_vec()
                        };
                        assert_eq!(
                            at(&big, gw, x, y),
                            at(&small, w, x / 2, y / 2),
                            "{file} ({x}, {y})"
                        );
                    }
                }
            }
        }
        let (gtk3, gtk4) = (bevels(&cs, double), gtk4_bevels(&cs, double));
        let nodes = [
            (
                &gtk3,
                "checkbutton check, checkbutton check:hover, checkbutton check:backdrop,",
                26,
            ),
            (
                &gtk3,
                "radiobutton radio, radiobutton radio:hover, radiobutton radio:backdrop, radiobutton radio:active {",
                24,
            ),
            (&gtk4, "check, radio, check:hover", 26),
            (
                &gtk4,
                "radio, radio:hover, radio:active, radio:checked,",
                24,
            ),
        ];
        for (css, selector, px) in nodes {
            assert_filled(css);
            let r = rule(css, selector);
            assert!(
                r.contains(&format!("min-width: {px}px;\n  min-height: {px}px;")),
                "{selector}: {px} px"
            );
        }
    }

    #[test]
    fn at_150_percent_the_check_boxes_and_radios_grow_with_the_text_and_menu_marks_stay() {
        let cs = ColorScheme::default();
        let u = TextUnits::new(150, 100);
        let (gtk3, gtk4) = (bevels(&cs, u), gtk4_bevels(&cs, u));
        let nodes = [
            (
                &gtk3,
                "checkbutton check, checkbutton check:hover, checkbutton check:backdrop,",
                20,
            ),
            (
                &gtk3,
                "radiobutton radio, radiobutton radio:hover, radiobutton radio:backdrop, radiobutton radio:active {",
                18,
            ),
            (&gtk3, "menu menuitem check, .menu menuitem check,", 13),
            (&gtk4, "check, radio, check:hover", 20),
            (
                &gtk4,
                "radio, radio:hover, radio:active, radio:checked,",
                18,
            ),
        ];
        for (css, selector, px) in nodes {
            assert_filled(css);
            assert!(
                rule(css, selector).contains(&format!("min-width: {px}px;\n  min-height: {px}px;")),
                "{selector}: {px} px"
            );
        }
        let mut got = Vec::new();
        for s in [1, 2] {
            for (name, c) in ART.iter().zip(art(&cs, s, u)) {
                let side = match *name {
                    n if n.starts_with("menu_") => 13,
                    n if n.starts_with("radio_") => 18,
                    n if n.contains("check_") => 20,
                    _ => continue,
                };
                assert_eq!(
                    c.device_size(),
                    (side * s as u32, side * s as u32),
                    "{name} at scale {s}"
                );
                got.push((format!("{name} s{s}"), crate::pins::hash(&c)));
            }
        }
        crate::pins::check("classic/gtk_choices_150", &got);
    }

    /// Decodes picture `name` of `files` into its width, height and straight RGBA bytes.
    fn decoded(files: &[(String, Vec<u8>)], name: &str) -> (u32, u32, Vec<u8>) {
        let bytes = &files.iter().find(|(n, _)| n == name).unwrap().1;
        let mut r = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        (info.width, info.height, buf)
    }

    fn rgba((w, _, buf): &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    fn opaque(c: Color) -> [u8; 4] {
        [c.r, c.g, c.b, 255]
    }

    #[test]
    fn a_horizontal_scale_takes_the_trackbars_pointed_thumb() {
        let cs = ColorScheme::default();
        let raised = format!(
            "box-shadow: {};",
            stack(&edge_rings(&cs, EdgeStyle::ButtonRaised))
        );
        let gtk4 = gtk4_bevels(&cs, TextUnits::ONE);
        assert_filled(&gtk4);
        for (css, assets, [thumb, speckled, square, held, vertical]) in [
            (
                sheet(&cs),
                "assets",
                [
                    "scale slider, scale slider:hover",
                    "scale slider:active, scale slider:disabled",
                    "scale.horizontal.marks-before slider, ",
                    "scale.horizontal.marks-before slider:active",
                    "scale.vertical slider, scale.vertical slider:hover, scale.vertical slider:active",
                ],
            ),
            (
                gtk4,
                "../gtk-3.0/assets",
                [
                    "scale > trough > slider, scale > trough > slider:hover",
                    "scale > trough > slider:active, scale > trough > slider:disabled",
                    "scale.horizontal.marks-before > trough > slider, ",
                    "scale.horizontal.marks-before > trough > slider:active",
                    "scale.vertical > trough > slider, scale.vertical > trough > slider:hover,\n\
                     scale.vertical > trough > slider:active",
                ],
            ),
        ] {
            let pointed = rule(&css, thumb);
            for want in [
                "min-width: 11px;\n  min-height: 21px;".to_string(),
                "margin: -7px -5px -10px -5px;".to_string(),
                format!(
                    "background-image: -gtk-scaled(url(\"{assets}/scale_thumb.png\"), url(\"{assets}/scale_thumb@2.png\"));"
                ),
                "box-shadow: none;".to_string(),
            ] {
                assert!(pointed.contains(&want), "{thumb}: {want}");
            }
            assert!(rule(&css, speckled).contains("/scale_thumb_speckled.png"));
            let square = rule(&css, square);
            for want in ["background-image: none;", "margin: -9px -5px;", &raised] {
                assert!(square.contains(want), "square thumb: {want}");
            }
            for want in [
                "margin: -9px -5px;",
                "dither.png",
                "background-repeat: repeat;",
                "background-position: 0 0;",
            ] {
                assert!(rule(&css, held).contains(want), "held square thumb: {want}");
            }
            assert!(
                rule(&css, vertical)
                    .contains("min-width: 21px;\n  min-height: 11px;\n  margin: -5px -9px;"),
                "{vertical}"
            );
            assert!(
                rule(&css, "scale.horizontal {")
                    .contains("padding-top: 12px; padding-bottom: 12px;")
            );
        }

        let files = assets(&cs, TextUnits::ONE);
        let tb = crate::trackbar::TrackBar::new(13, 18);
        let lay = crate::trackbar::layout(&tb, 69, 315, 71);
        for (name, enabled) in [
            ("scale_thumb.png", true),
            ("scale_thumb_speckled.png", false),
        ] {
            let mut own = Canvas::new(200, 400);
            own.fill_rect(own.bounds(), cs.button_face);
            crate::classic::trackbar::draw(
                &mut own,
                &crate::paint::classic_paint(&cs, 1),
                &lay,
                enabled,
            );
            let pic = decoded(&files, name);
            assert_eq!((pic.0, pic.1), (11, 21), "{name}");
            for y in 0..21 {
                for x in 0..11 {
                    let got = rgba(&pic, x, y);
                    if got[3] == 0 {
                        continue;
                    }
                    let at = own.get(lay.thumb.x + x as i32, lay.thumb.y + y as i32);
                    let c = Color::rgb((at >> 16) as u8, (at >> 8) as u8, at as u8);
                    assert_eq!(
                        got,
                        opaque(c),
                        "{name} ({x}, {y}) is the trackbar's own pixel"
                    );
                }
            }
            assert_eq!(rgba(&pic, 0, 20)[3], 0, "{name}: clear beside the point");
            assert_eq!(
                rgba(&pic, 5, 20),
                opaque(cs.button_dk_shadow),
                "{name}: the point"
            );
        }
        assert_ne!(
            decoded(&files, "scale_thumb.png").2,
            decoded(&files, "scale_thumb_speckled.png").2
        );
    }

    #[test]
    fn at_200_percent_the_scale_thumb_doubles() {
        let cs = ColorScheme::default();
        let double = TextUnits::new(200, 100);
        let css = bevels(&cs, double);
        let thumb = rule(&css, "scale slider, scale slider:hover");
        assert!(
            thumb.contains(
                "min-width: 22px;\n  min-height: 42px;\n  margin: -14px -10px -24px -10px;"
            )
        );
        assert!(
            rule(&css, "scale.horizontal.marks-before slider").contains("margin: -19px -10px;")
        );
        assert!(
            rule(&css, "scale.horizontal {").contains("padding-top: 19px; padding-bottom: 24px;"),
            "the scale holds the grown thumb"
        );
        assert!(
            rule(&css, "scale.vertical {").contains("padding-left: 19px; padding-right: 19px;")
        );
        let one = decoded(&assets(&cs, TextUnits::ONE), "scale_thumb.png");
        let two = decoded(&assets(&cs, double), "scale_thumb.png");
        assert_eq!((two.0, two.1), (22, 42));
        for (x, y) in [(0, 0), (5, 10), (10, 15), (5, 20)] {
            assert_eq!(
                rgba(&two, 2 * x + 1, 2 * y + 1),
                rgba(&one, x, y),
                "({x}, {y})"
            );
        }
    }

    #[test]
    fn a_frame_border_is_the_group_boxs_etched_line_broken_by_its_label() {
        let cs = ColorScheme::default();
        let css = sheet(&cs);
        let border = rule(&css, "frame > border, frame > border:backdrop {");
        for want in [
            "border-style: solid;",
            "border-width: 2px;",
            "border-image-source: -gtk-scaled(url(\"assets/etched_border.png\"), url(\"assets/etched_border@2.png\"));",
            "border-image-slice: 2;",
            "padding: 0;",
            "box-shadow: none;",
        ] {
            assert!(border.contains(want), "{want}");
        }
        assert!(
            rule(&css, "frame > border.flat {")
                .contains("margin: 0 -6px; border: none; border-image: none;")
        );
        assert!(
            rule(&css, "frame > border.flat ~ label {").contains("margin-left: -6px; padding: 0;")
        );
        assert!(
            rule(&css, "frame > border.flat ~ label:dir(rtl)")
                .contains("margin-left: 0; margin-right: -6px;")
        );
        assert!(rule(&css, "frame {").contains("padding: 0 6px;"));
        assert!(rule(&css, "frame > border {").contains("margin: 0 -6px;"));
        assert!(rule(&css, "frame > label {").contains("padding: 0 2px;"));

        let files = assets(&cs, TextUnits::ONE);
        let pic = decoded(&files, "etched_border.png");
        assert_eq!((pic.0, pic.1), (5, 5));
        let (sh, hi) = (opaque(cs.button_shadow), opaque(cs.button_hilight));
        for (x, y, want) in [
            (2, 0, sh),
            (2, 1, hi),
            (2, 3, sh),
            (2, 4, hi),
            (0, 2, sh),
            (1, 2, hi),
            (3, 2, sh),
            (4, 2, hi),
        ] {
            assert_eq!(rgba(&pic, x, y), want, "({x}, {y})");
        }
        let two = decoded(&files, "etched_border@2.png");
        assert_eq!((two.0, rgba(&two, 4, 1), rgba(&two, 4, 2)), (10, sh, hi));
    }

    #[test]
    fn spin_buttons_hide_gtks_icons_under_the_classic_arrows() {
        let cs = ColorScheme::default();
        let b4 = "spinbutton:not(.vertical) > button.image-button";
        for (css, assets, button, [up, down, up_off, down_off, held, last]) in [
            (
                sheet(&cs),
                "assets",
                "spinbutton:not(.vertical) button, spinbutton:not(.vertical) button:hover,".to_string(),
                [
                    "spinbutton:not(.vertical) button.up, ".to_string(),
                    "spinbutton:not(.vertical) button.down, ".to_string(),
                    "spinbutton:not(.vertical) button.up:disabled".to_string(),
                    "spinbutton:not(.vertical) button.down:disabled".to_string(),
                    "spinbutton:not(.vertical) button:active, spinbutton:not(.vertical) button:backdrop:active".to_string(),
                    "spinbutton:not(.vertical) button:dir(ltr):last-child".to_string(),
                ],
            ),
            (
                gtk4_bevels(&cs, TextUnits::ONE),
                "../gtk-3.0/assets",
                format!("{b4}.up:not(.flat),\n{b4}.down:not(.flat),"),
                [
                    format!("{b4}.up:not(.flat) {{ background"),
                    format!("{b4}.down:not(.flat) {{ background"),
                    format!("{b4}.up:not(.flat):disabled {{ background"),
                    format!("{b4}.down:not(.flat):disabled {{ background"),
                    format!("{b4}.up:not(.flat):active,\n{b4}.down:not(.flat):active {{"),
                    format!("{b4}.up:not(.flat):dir(rtl), "),
                ],
            ),
        ] {
            let node = rule(&css, &button);
            for want in [
                "color: transparent;",
                "-gtk-icon-shadow: none;",
                "background-position: 50% calc(50% - 0.5px);",
            ] {
                assert!(node.contains(want), "{button}: {want}");
            }
            for (sel, pic) in [
                (&up, "arrow_up"),
                (&down, "arrow_down"),
                (&up_off, "arrow_up_greyed"),
                (&down_off, "arrow_down_greyed"),
            ] {
                assert!(
                    rule(&css, sel).contains(&format!(
                        "background-image: -gtk-scaled(url(\"{assets}/{pic}.png\")"
                    )),
                    "{sel}"
                );
            }
            assert!(
                rule(&css, &held)
                    .contains("background-position: calc(50% + 1px) calc(50% + 0.5px);")
            );
            assert!(rule(&css, &last).contains("border-radius: 0;"), "{last}");
        }
        assert!(
            rule(
                &gtk4_bevels(&cs, TextUnits::ONE),
                "spinbutton:not(.vertical) > button.image-button > image {"
            )
            .contains("opacity: 0;"),
            "GTK4 draws its icon whatever the colour"
        );
    }

    #[test]
    fn a_field_is_odd_at_every_text_size_so_the_spin_arrows_sit_on_whole_pixels() {
        let cs = ColorScheme::default();
        for (size, field) in [(100, 15), (125, 19), (150, 23), (200, 31)] {
            let u = TextUnits::new(size, 100);
            let gtk3 = bevels(&cs, u);
            for sel in ["entry, entry:focus", "spinbutton:not(.vertical) entry, "] {
                assert!(
                    rule(&gtk3, sel).contains(&format!("min-height: {field}px;")),
                    "{size}%: {sel}"
                );
            }
            assert!(
                rule(&gtk4_bevels(&cs, u), "entry, entry:focus-within")
                    .contains(&format!("min-height: {}px;", field + 6)),
                "{size}%: GTK4"
            );
        }
    }

    #[test]
    fn a_switch_is_a_sunken_well_with_a_raised_thumb() {
        let cs = ColorScheme::default();
        for css in [sheet(&cs), gtk4_bevels(&cs, TextUnits::ONE)] {
            switch_rules(&cs, &css);
        }
    }

    fn switch_rules(cs: &ColorScheme, css: &str) {
        let well = rule(css, "switch, switch:hover");
        assert!(well.contains(&format!(
            "box-shadow: {};",
            stack(&edge_rings(cs, EdgeStyle::ButtonSunken))
        )));
        assert!(well.contains("background-color: @theme_base_color;"));
        assert!(well.contains("border-radius: 0;"));
        assert!(
            rule(css, "switch:checked, switch:backdrop:checked")
                .contains("background-color: @theme_selected_bg_color;")
        );
        assert!(
            rule(css, "switch:disabled, switch:backdrop:disabled {")
                .contains("background-color: @theme_bg_color;")
        );
        let slider = rule(css, "switch slider, switch:hover slider");
        assert!(slider.contains(&format!(
            "box-shadow: {};",
            stack(&edge_rings(cs, EdgeStyle::ButtonRaised))
        )));
        assert!(slider.contains("margin: 2px;"));
        assert!(
            rule(
                css,
                "switch:disabled slider, switch:backdrop:disabled slider"
            )
            .contains("dither.png")
        );
    }

    #[test]
    fn title_buttons_are_the_captions_own_buttons() {
        let cs = ColorScheme::default();
        let css = sheet(&cs);
        let button = rule(&css, "button.titlebutton, button.titlebutton:hover");
        for want in [
            "padding: 0;",
            "box-shadow: none;",
            "background-image: none;",
        ] {
            assert!(button.contains(want), "{want}");
        }
        assert!(button.contains("button.titlebutton:not(.appmenu),"));
        assert!(
            rule(
                &css,
                "button.titlebutton.minimize + button.titlebutton.maximize"
            )
            .contains("margin-left: -6px;")
        );
        assert!(
            rule(
                &css,
                "button.titlebutton.maximize + button.titlebutton.close,"
            )
            .contains("margin-left: -4px;")
        );
        assert!(
            rule(
                &css,
                "button.titlebutton.maximize + button.titlebutton.minimize:dir(rtl)"
            )
            .contains("margin-left: -6px;")
        );
        assert!(
            rule(
                &css,
                "button.titlebutton.close + button.titlebutton.maximize:dir(rtl),\nbutton.titlebutton.close + button.titlebutton.minimize:dir(rtl) {"
            )
            .contains("margin-left: -4px;")
        );
        let icon = rule(
            &css,
            "button.titlebutton.close > image, button.titlebutton.maximize > image",
        );
        assert!(icon.contains("margin: -1px 0;"));
        assert!(icon.contains("color: transparent;"));
        for (sel, pic) in [
            ("button.titlebutton.close > image {", "caption_close"),
            ("button.titlebutton.maximize > image {", "caption_maximize"),
            (
                ".maximized button.titlebutton.maximize > image {",
                "caption_restore",
            ),
            ("button.titlebutton.minimize > image {", "caption_minimize"),
            (
                "button.titlebutton.close:active > image",
                "caption_close_pressed",
            ),
            (
                "button.titlebutton.maximize:active > image",
                "caption_maximize_pressed",
            ),
            (
                ".maximized button.titlebutton.maximize:active",
                "caption_restore_pressed",
            ),
            (
                "button.titlebutton.minimize:active > image",
                "caption_minimize_pressed",
            ),
        ] {
            assert!(
                rule(&css, sel).contains(&format!("assets/{pic}.png")),
                "{sel}"
            );
        }
        let files = assets(&cs, TextUnits::ONE);
        for (name, glyph) in [
            ("close", Glyph::Close),
            ("maximize", Glyph::Maximize),
            ("restore", Glyph::Restore),
            ("minimize", Glyph::Minimize),
        ] {
            for pressed in [false, true] {
                let tag = if pressed { "_pressed" } else { "" };
                let pic = decoded(&files, &format!("caption_{name}{tag}.png"));
                assert_eq!((pic.0, pic.1), (16, 14));
                let mut own = Canvas::new(16, 14);
                let r = own.bounds();
                draw_caption_button(&mut own, &cs, r, glyph, pressed, 1);
                assert_eq!(
                    pic.2,
                    rgba_bytes(&own),
                    "{name}{tag} is the caption's own button"
                );
            }
        }
        let pressed = decoded(&files, "caption_close_pressed.png");
        assert_eq!(
            rgba(&pressed, 0, 0),
            opaque(cs.button_shadow),
            "pressed: sunken"
        );
        let up = decoded(&files, "caption_close.png");
        assert_eq!(rgba(&up, 0, 0), opaque(cs.button_hilight), "raised");
    }

    #[test]
    fn gtk4_title_buttons_are_the_captions_own_buttons() {
        let css = gtk4_bevels(&ColorScheme::default(), TextUnits::ONE);
        assert!(rule(&css, "windowcontrols {").contains("border-spacing: 0;"));
        let button = rule(&css, "windowcontrols button, windowcontrols button:hover");
        for want in ["min-width: 0;", "padding: 0;", "background: none;"] {
            assert!(button.contains(want), "{want}");
        }
        assert!(button.contains("headerbar windowcontrols.end > button:last-child,"));
        let icon = rule(
            &css,
            "windowcontrols button > image, windowcontrols button:hover > image",
        );
        for want in [
            "min-width: 16px;",
            "min-height: 14px;",
            "color: transparent;",
        ] {
            assert!(icon.contains(want), "{want}");
        }
        assert!(
            rule(&css, "windowcontrols > button.maximize + button.close,")
                .contains("margin-left: 2px;")
        );
        assert!(
            rule(
                &css,
                "windowcontrols > button.maximize + button.close:dir(rtl),"
            )
            .contains("margin-left: 0; margin-right: 2px;")
        );
        for (sel, pic) in [
            ("windowcontrols > button.close > image", "caption_close"),
            (
                "windowcontrols > button.maximize > image",
                "caption_maximize",
            ),
            (
                ".maximized windowcontrols > button.maximize > image",
                "caption_restore",
            ),
            (
                "windowcontrols > button.minimize > image",
                "caption_minimize",
            ),
            (
                "windowcontrols > button.close:active",
                "caption_close_pressed",
            ),
            (
                "windowcontrols > button.maximize:active",
                "caption_maximize_pressed",
            ),
            (
                ".maximized windowcontrols > button.maximize:active",
                "caption_restore_pressed",
            ),
            (
                "windowcontrols > button.minimize:active",
                "caption_minimize_pressed",
            ),
        ] {
            assert!(
                rule(&css, sel).contains(&format!("../gtk-3.0/assets/{pic}.png")),
                "{sel}"
            );
        }
    }

    fn rgba_bytes(c: &Canvas) -> Vec<u8> {
        c.pixels
            .iter()
            .flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8])
            .collect()
    }

    #[test]
    fn the_new_pictures_pin_at_scale_1_and_2() {
        let cs = ColorScheme::default();
        let mut got = Vec::new();
        for s in [1, 2] {
            for (name, c) in ART.iter().zip(art(&cs, s, TextUnits::ONE)) {
                if name.starts_with("caption_")
                    || matches!(
                        *name,
                        "etched_border" | "scale_thumb" | "scale_thumb_speckled"
                    )
                {
                    got.push((format!("{name} s{s}"), crate::pins::hash(&c)));
                }
            }
        }
        assert_eq!(got.len(), 2 * 11);
        crate::pins::check("classic/gtk_parts", &got);
    }

    #[test]
    fn greyed_text_is_etched_on_a_light_face_and_plain_grey_text_on_a_dark_one() {
        let selectors = [
            "label:disabled, label:disabled:backdrop {",
            "button.flat:disabled, button.flat:backdrop:disabled {",
        ];
        for (name, cs) in crate::schemes::SCHEMES {
            let dark = cs.button_face.luminance() <= 0.18;
            for css in [bevels(cs, TextUnits::ONE), gtk4_bevels(cs, TextUnits::ONE)] {
                for selector in selectors {
                    let r = rule(&css, selector);
                    let (ink, etch) = match dark {
                        true => ("@insensitive_fg_color", false),
                        false => ("@reprise_shadow", true),
                    };
                    assert!(
                        r.contains(&format!("color: {ink};")),
                        "{name} {selector} is {ink}: {r}"
                    );
                    assert!(
                        etch || !r.contains("@reprise_hilight"),
                        "{name} {selector} etched only on a light face: {r}"
                    );
                }
                let label = rule(&css, selectors[0]);
                assert_eq!(
                    label.contains("text-shadow: 1px 1px @reprise_hilight;"),
                    !dark,
                    "{name}: a greyed label is etched on a light face: {label}"
                );
                assert_eq!(
                    css.matches("color: @reprise_shadow;").count() == 0,
                    dark,
                    "{name}: no greyed text in the shadow colour on a dark face"
                );
            }
        }
    }
}
