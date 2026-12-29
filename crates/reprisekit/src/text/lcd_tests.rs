use super::lcd::{Source, rasterize_lcd};
use super::*;
use crate::raster::{Lcd, Order, Subpixel, Target, Turn};
use crate::theme::Theme;

const SAMPLE: &str = "Reprise subpixel text";
const W: u32 = 170;
const H: u32 = 20;
const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

pub(crate) fn noto(antialias: bool) -> TextRenderer {
    crate::pins::fonts();
    TextRenderer::load(&FontConfig {
        family: vec!["Noto Sans".into()],
        size_px: 12,
        antialias,
        ..FontConfig::default()
    })
}

pub(crate) fn target(lcd: Option<Lcd>) -> Target {
    let setting = match lcd {
        Some(Lcd::Rgb) => Subpixel::Rgb,
        Some(Lcd::Bgr) => Subpixel::Bgr,
        None => Subpixel::Off,
    };
    Target::screen(setting, Order::Unknown, Turn::Normal, 1.0, false)
}

/// `draw(lcd, ground, text)` draws on a canvas filled with opaque `ground`, without the text when
/// `text` is false. The pixels the text touches are found on black, where the shadow cannot show;
/// outside them the drawing must not change with the order.
pub(crate) fn assert_shadow_grey(draw: impl Fn(Option<Lcd>, u32, bool) -> Vec<u32>) {
    let (black, grey) = (0xFF00_0000, 0xFF80_8080);
    let lit = (draw(Some(Lcd::Rgb), black, true), draw(None, black, true));
    assert_ne!(lit.0, lit.1, "the text draws per subpixel");
    let bare = draw(None, grey, false);
    let (on, off) = (draw(Some(Lcd::Rgb), grey, true), draw(None, grey, true));
    let mut shadow_seen = false;
    for i in 0..bare.len() {
        if lit.0[i] != black || lit.1[i] != black {
            continue;
        }
        assert_eq!(on[i], off[i], "pixel {i} of the shadow");
        shadow_seen |= off[i] != bare[i];
    }
    assert!(shadow_seen, "the shadow shows past the text");
}

fn line(t: &TextRenderer, lcd: Option<Lcd>, ground: u32, ink: Color, text: &str) -> Vec<u32> {
    let mut c = Canvas::with_target(W, H, target(lcd));
    c.pixels.fill(ground);
    let rect = Rect::new(2, 0, W as i32 - 4, H as i32);
    t.draw(&mut c, rect, text, false, ink, Align::Left, 12);
    c.pixels
}

#[test]
fn subpixel_text_draws_its_pinned_pixels() {
    let t = noto(true);
    let hl = Theme::default().colors.hilight.argb();
    let white = WHITE.argb();
    let drawn = [
        ("black on white rgb", line(&t, Some(Lcd::Rgb), white, BLACK, SAMPLE)),
        ("black on white bgr", line(&t, Some(Lcd::Bgr), white, BLACK, SAMPLE)),
        ("white on selection rgb", line(&t, Some(Lcd::Rgb), hl, WHITE, SAMPLE)),
    ];
    let ch = |p: u32, s: u32| (p >> s) & 0xFF;
    for (key, px) in &drawn {
        assert!(
            px.iter().any(|&p| ch(p, 16) != ch(p, 8) && ch(p, 8) != ch(p, 0)),
            "{key}: some pixel's red, green and blue differ"
        );
    }
    let got: Vec<(String, u64)> = (drawn.into_iter())
        .map(|(k, px)| (k.to_string(), crate::pins::hash(&Canvas::from_pixels(W, H, px))))
        .collect();
    crate::pins::check("text/subpixel", &got);
}

#[test]
fn bgr_text_is_rgb_text_with_red_and_blue_swapped() {
    let t = noto(true);
    let rgb = line(&t, Some(Lcd::Rgb), WHITE.argb(), BLACK, SAMPLE);
    let bgr = line(&t, Some(Lcd::Bgr), WHITE.argb(), BLACK, SAMPLE);
    let swap = |p: u32| p & 0xFF00_FF00 | (p >> 16 & 0xFF) | (p & 0xFF) << 16;
    assert!(rgb.iter().zip(&bgr).all(|(&a, &b)| swap(a) == b));
    assert_ne!(rgb, bgr);
}

#[test]
fn drawing_per_subpixel_leaves_measure_and_wrap_alone() {
    let t = noto(true);
    let body = "Reprise wraps this sentence across lines of subpixel text";
    let laid = |t: &TextRenderer| (t.measure(SAMPLE, false, 12), wrap(t, body, 90, 12));
    let before = laid(&t);
    line(&t, Some(Lcd::Rgb), WHITE.argb(), BLACK, body);
    assert_eq!(laid(&t), before);
    assert_eq!(laid(&noto(true)), before, "a renderer that drew no subpixel text");
}

#[test]
fn a_glyph_over_one_translucent_pixel_draws_grey() {
    let t = noto(true);
    let white = WHITE.argb();
    let grey = line(&t, None, white, BLACK, "M");
    assert_ne!(
        line(&t, Some(Lcd::Rgb), white, BLACK, "M"),
        grey,
        "on an opaque ground the glyph draws per subpixel"
    );
    let inked = grey.iter().position(|&p| p != white).expect("M inks");
    let draw = |lcd| {
        let mut c = Canvas::with_target(W, H, target(lcd));
        c.pixels.fill(white);
        c.pixels[inked] = 0x8080_8080;
        let rect = Rect::new(2, 0, W as i32 - 4, H as i32);
        t.draw(&mut c, rect, "M", false, BLACK, Align::Left, 12);
        c.pixels
    };
    assert_eq!(draw(Some(Lcd::Rgb)), draw(None));
}

#[test]
fn subpixel_ink_centres_within_a_third_of_a_pixel_of_grey_ink() {
    let t = noto(true);
    let ink = |p: u32, s: u32| f64::from(255 - (p >> s & 0xFF));
    let grey = line(&t, None, WHITE.argb(), BLACK, SAMPLE);
    let lcd = line(&t, Some(Lcd::Rgb), WHITE.argb(), BLACK, SAMPLE);
    let (mut g, mut l) = ((0.0, 0.0), (0.0, 0.0));
    for (i, (&gp, &lp)) in grey.iter().zip(&lcd).enumerate() {
        let x = (i % W as usize) as f64;
        g = (g.0 + (x + 0.5) * ink(gp, 8), g.1 + ink(gp, 8));
        for (k, s) in [16, 8, 0].into_iter().enumerate() {
            let at = x + (2 * k + 1) as f64 / 6.0;
            l = (l.0 + at * ink(lp, s), l.1 + ink(lp, s));
        }
    }
    let (g, l) = (g.0 / g.1, l.0 / l.1);
    assert!((g - l).abs() <= 1.0 / 3.0, "grey ink centres at {g}, subpixel ink at {l}");
}

#[test]
fn only_a_smoothed_outline_glyph_has_a_subpixel_plane() {
    let smooth = noto(true);
    let has = |t: &TextRenderer, ch| t.with_glyph(ch, false, 12, 1, |g| g.source.is_some());
    assert_eq!(has(&smooth, 'M'), Some(true));
    assert_eq!(has(&noto(false), 'M'), Some(false), "a monochrome glyph");
    assert_eq!(has(&smooth, '😀'), Some(false), "a colour glyph");

    let (path, face) = super::tests::block_strike_face(22, '中');
    let index = face.get_char_index('中' as usize).expect("中");
    let strike = (smooth.rasterize(&face, index, 22, Some(22), true)).expect("the strike");
    assert!(strike.source.is_none(), "a strike");
    let src = Source { face, index, px: 22, thicker: 0 };
    assert!(rasterize_lcd(&src, false).is_none(), "a strike loads no outline");
    std::fs::remove_file(path).ok();

    let dir = crate::pins::fonts();
    let lib = Library::init().expect("FreeType");
    let emoji = fonts::open_face(&lib, &dir.join("NotoColorEmoji.ttf"), 0).expect("emoji face");
    let index = emoji.get_char_index('😀' as usize).expect("😀");
    let src = Source { face: emoji, index, px: 12, thicker: 0 };
    assert!(rasterize_lcd(&src, false).is_none(), "a colour glyph loads no outline");
}

#[test]
fn a_failed_subpixel_load_leaves_the_face_unwidened() {
    let t = noto(true);
    let face = t.face(false).expect("Noto Sans").clone();
    let index = face.get_char_index('M' as usize).expect("M");
    let advance = || t.rasterize(&face, index, 12, None, true).unwrap().advance;
    let before = advance();
    let missing =
        Source { face: face.clone(), index: face.num_glyphs() as u32 + 7, px: 12, thicker: 0 };
    assert!(rasterize_lcd(&missing, false).is_none());
    assert_eq!(advance(), before);
    let m = Source { face: face.clone(), index, px: 12, thicker: 0 };
    assert!(rasterize_lcd(&m, false).is_some());
    assert_eq!(advance(), before);
}

#[test]
fn a_sheared_glyph_s_plane_leans_with_its_grey_glyph() {
    crate::pins::fonts();
    let upright = TextRenderer::load(&FontConfig { antialias: true, ..FontConfig::default() });
    let t = upright.italic();
    assert!(t.sheared, "Tahoma has no slanted face");
    let draw = |lcd| {
        let mut c = Canvas::with_target(W, H, target(lcd));
        c.pixels.fill(WHITE.argb());
        let rect = Rect::new(2, 0, W as i32 - 4, H as i32);
        t.draw(&mut c, rect, "lll", false, BLACK, Align::Left, 14);
        c.pixels
    };
    let (grey, lcd) = (draw(None), draw(Some(Lcd::Rgb)));
    assert_ne!(grey, lcd);
    let ink = |p: u32, s: u32| f64::from(255 - (p >> s & 0xFF));
    let mut rows = 0;
    for (y, (g, l)) in grey.chunks(W as usize).zip(lcd.chunks(W as usize)).enumerate() {
        let (mut gs, mut ls) = ((0.0, 0.0), (0.0, 0.0));
        for (x, (&gp, &lp)) in g.iter().zip(l).enumerate() {
            let x = x as f64;
            gs = (gs.0 + (x + 0.5) * ink(gp, 8), gs.1 + ink(gp, 8));
            for (k, s) in [16, 8, 0].into_iter().enumerate() {
                let at = x + (2 * k + 1) as f64 / 6.0;
                ls = (ls.0 + at * ink(lp, s), ls.1 + ink(lp, s));
            }
        }
        if gs.1 < 3.0 * 255.0 {
            continue;
        }
        rows += 1;
        let (g, l) = (gs.0 / gs.1, ls.0 / ls.1);
        assert!((g - l).abs() <= 1.0 / 3.0, "row {y}: grey ink at {g}, subpixel ink at {l}");
    }
    assert!(rows >= 8, "the stems span {rows} rows");
}

#[test]
fn ink_coverage_reads_grey_ink_on_a_canvas_with_a_subpixel_order() {
    let t = noto(true);
    let cover = |lcd| {
        Canvas::with_target(W, H, target(lcd)).ink_coverage(|c, white| {
            c.pixels.fill(0xFF00_0000);
            let rect = Rect::new(2, 0, W as i32 - 4, H as i32);
            t.draw(c, rect, SAMPLE, false, white, Align::Left, 12);
        })
    };
    assert_eq!(cover(Some(Lcd::Rgb)), cover(None));
}

#[test]
fn a_scratch_keeps_its_canvas_s_subpixel_order() {
    let c = Canvas::with_target(8, 8, target(Some(Lcd::Bgr)));
    assert_eq!(c.scratch(4, 4).target().lcd(), Some(Lcd::Bgr));
    assert_eq!(Canvas::new(8, 8).scratch(4, 4).target().lcd(), None);
}

#[test]
fn a_renderer_for_a_subpixel_target_draws_per_subpixel_on_an_opaque_scale_one_canvas() {
    let t = noto(true);
    let rgb = t.for_target(target(Some(Lcd::Rgb)));
    let draw = |c: &mut Canvas| {
        c.pixels.fill(0xFFFF_FFFF);
        let rect = Rect::new(2, 0, W as i32 - 4, H as i32);
        rgb.draw(c, rect, SAMPLE, false, BLACK, Align::Left, 12);
        c.pixels.clone()
    };
    let white = 0xFFFF_FFFF;
    let plain = draw(&mut Canvas::new(W, H));
    assert_eq!(plain, line(&t, Some(Lcd::Rgb), white, BLACK, SAMPLE));
    let bgr = line(&t, Some(Lcd::Bgr), white, BLACK, SAMPLE);
    assert_eq!(
        draw(&mut Canvas::with_target(W, H, target(Some(Lcd::Bgr)))),
        bgr,
        "a canvas's own order before the renderer's"
    );
    let grey = line(&t, None, white, BLACK, SAMPLE);
    let mut c = Canvas::new(W, H);
    assert_eq!(c.without_lcd(|c| draw(c)), grey, "inside without_lcd");
    let mut two = Canvas::with_scale(W, H, 2);
    let mut want = Canvas::with_scale(W, H, 2);
    want.pixels.fill(white);
    let rect = Rect::new(2, 0, W as i32 - 4, H as i32);
    t.draw(&mut want, rect, SAMPLE, false, BLACK, Align::Left, 12);
    assert_eq!(draw(&mut two), want.pixels, "a scale-2 canvas");
}

#[test]
fn a_tree_a_tip_and_slanted_text_take_the_window_s_subpixel_order() {
    use crate::controls::{tooltip, treeview};
    let t = noto(true);
    let theme = Theme::default();
    let rows = Rect::new(0, 0, 120, 60);
    let documents = treeview::Node::new("Documents", false);
    let tree = treeview::TreeView::new(vec![documents], treeview::Style::default());
    let lay = treeview::layout(&tree, &t, 12, rows, &theme.controls());
    let shown = |lcd: Option<Lcd>| {
        let to = target(lcd);
        let mut c = Canvas::with_target(120, 60, to);
        treeview::draw(&mut c, &t, &theme.paint(), &tree, &lay, None, 12);
        let tip = tooltip::draw_tip_at(&theme, &t, SAMPLE, to);
        let mut line = Canvas::new(W, H).filled(WHITE);
        let slanted = t.for_target(to).italic();
        slanted.draw(&mut line, Rect::new(2, 0, 160, 20), SAMPLE, false, BLACK, Align::Left, 12);
        [c.pixels, tip.pixels, line.pixels]
    };
    for (i, (lit, grey)) in shown(Some(Lcd::Rgb)).into_iter().zip(shown(None)).enumerate() {
        assert!(lit != grey, "{}", ["the tree", "the tip", "slanted text"][i]);
    }
}
