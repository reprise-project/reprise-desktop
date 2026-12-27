use super::{
    MAX_SIDE, PAST_BUILD, SPENT, SVG_MAX_BYTES, SVG_MAX_IMAGES, SVG_MAX_PICTURE_PIXELS,
    SVG_MAX_WORK, Svg, parse_xml, sheet_parse_work, svg_over_budget, svg_side,
};
use resvg::tiny_skia::{IntRect, Transform};
use std::fs;

struct Image {
    side: u32,
    pixels: Vec<u32>,
}

impl Image {
    fn get(&self, x: u32, y: u32) -> u32 {
        self.pixels[(y * self.side + x) as usize]
    }
}

fn drawn(bytes: &[u8], px: u32) -> Option<Image> {
    let pixels = Svg::parse(bytes).ok()?.draw(px).ok()?;
    Some(Image { side: px, pixels })
}

/// The side `svg` is drawn at before it is scaled up to `px`.
fn drawn_side(svg: &str, px: u32) -> Result<u32, &'static str> {
    let svg = Svg::parse(svg.as_bytes()).unwrap();
    svg_side(&svg.tree, px, SVG_MAX_WORK - svg.built)
}

/// An 8x8 baseline JPEG of #ff0000.
const RED_JPEG: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAAIAAgDAREAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAACP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAVAQEBAAAAAAAAAAAAAAAAAAAHCf/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/ADoDFU3/2Q==";

fn base64(s: &str) -> Vec<u8> {
    let digit = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    } as u32;
    let digits: Vec<u32> = s.bytes().filter(|&c| c != b'=').map(digit).collect();
    digits
        .chunks(4)
        .flat_map(|q| {
            let n = (q.iter().enumerate()).fold(0, |n, (i, d)| n | d << (18 - 6 * i));
            n.to_be_bytes()[1..q.len()].to_vec()
        })
        .collect()
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    let data: String = bytes.iter().map(|b| format!("%{b:02X}")).collect();
    format!("data:{mime},{data}")
}

/// A 16x16 SVG drawing `body` after defining `<image id="i">` from `bytes` of type `mime`.
fn embedding(mime: &str, bytes: &[u8], body: &str) -> String {
    let href = data_url(mime, bytes);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="16" height="16"><defs><image id="i" width="16" height="16" href="{href}"/></defs>{body}</svg>"##
    )
}

/// Runs `f` and returns the pictures it decoded and the bytes usvg handed the resolver.
fn spent<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    SPENT.with(|s| s.set((0, 0)));
    let out = f();
    let (decoded, handed) = SPENT.with(|s| s.get());
    (out, decoded, handed)
}

const USE: &str = r##"<use xlink:href="#i"/>"##;

#[test]
fn a_host_svg_embedding_a_png_or_a_jpeg_draws_its_pixels() {
    let red_png = png_bytes(2, 2, &[255, 0, 0, 255].repeat(4));
    let png = embedding("image/png", &red_png, USE);
    assert_eq!(drawn(png.as_bytes(), 16).unwrap().get(8, 8), 0xFFFF_0000);

    let jpeg = embedding("image/jpeg", &base64(RED_JPEG), USE);
    let px = drawn(jpeg.as_bytes(), 16).unwrap().get(8, 8);
    let [a, r, g, b] = px.to_be_bytes();
    assert!(a == 0xFF && r > 0xF0 && g < 0x10 && b < 0x10, "opaque red, not {px:08x}");
}

#[test]
fn an_svg_drawn_at_no_size_or_past_the_largest_side_is_refused() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16"/></svg>"#;
    assert!(drawn(svg, 0).is_none(), "0 px is refused");
    assert!(drawn(svg, MAX_SIDE + 1).is_none(), "1025 px is refused");
    assert!(drawn(svg, MAX_SIDE).is_some(), "1024 px draws");
}

#[test]
fn an_svg_wider_or_higher_than_square_keeps_its_shape_centred() {
    // Its shape spills over its edges, which the square around it does not show.
    let filled = |w: u32, h: u32| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect x="-99" y="-99" width="999" height="999"/></svg>"#
        )
    };
    let rows = |svg: String, px: u32| -> Vec<bool> {
        let image = drawn(svg.as_bytes(), px).unwrap();
        (0..px).map(|y| (0..px).all(|x| image.get(x, y) == 0xFF00_0000)).collect()
    };
    let middle =
        |px: u32, clear: u32| (0..px).map(|y| (clear..px - clear).contains(&y)).collect::<Vec<_>>();
    assert_eq!(rows(filled(32, 16), 32), middle(32, 8));
    assert_eq!(rows(filled(16, 16), 32), middle(32, 0));
    let high = drawn(filled(16, 32).as_bytes(), 32).unwrap();
    assert_eq!([7, 8, 23, 24].map(|x| high.get(x, 0) >> 24), [0, 0xFF, 0xFF, 0]);
}

#[test]
fn an_svg_embedding_an_image_past_the_limits_is_refused() {
    let within = |svg: String, budget: f64| {
        let tree =
            resvg::usvg::Tree::from_data(svg.as_bytes(), &Default::default(), &Default::default())
                .unwrap();
        svg_over_budget(&tree, 16, budget)
    };
    let over = |svg: String| within(svg, SVG_MAX_WORK);
    let side = MAX_SIDE as usize;
    let wide = png_bytes(side as u32 + 1, 1, &vec![0; (side + 1) * 4]);
    assert_eq!(
        over(embedding("image/png", &wide, USE)),
        Some("an embedded image past the size limit")
    );
    let mut tall = base64(RED_JPEG);
    let sof = tall.windows(2).position(|m| m == [0xFF, 0xC0]).unwrap();
    tall[sof + 5..sof + 7].copy_from_slice(&(side as u16 + 1).to_be_bytes());
    assert_eq!(
        over(embedding("image/jpeg", &tall, USE)),
        Some("an embedded image past the size limit")
    );
    let dot = png_bytes(1, 1, &[255, 0, 0, 255]);
    let mut bad_crc = dot.clone();
    bad_crc[29] ^= 0xFF;
    assert_eq!(over(embedding("image/png", &bad_crc, USE)), Some("an unreadable embedded image"));

    let uses = |n: usize| over(embedding("image/png", &dot, &USE.repeat(n)));
    assert_eq!(uses(SVG_MAX_IMAGES), None);
    assert_eq!(uses(SVG_MAX_IMAGES + 1), Some("too many embedded images"));

    let side = SVG_MAX_PICTURE_PIXELS.isqrt() as u32;
    let square = png_bytes(side, side, &vec![0; (side * side * 4) as usize]);
    let squares = |n: usize| over(embedding("image/png", &square, &USE.repeat(n)));
    assert_eq!(squares(1), None);
    assert_eq!(squares(2), Some("embedded pictures past the pixel budget"));
    let one = embedding("image/png", &square, USE);
    assert_eq!(within(one, SVG_MAX_WORK / 5.0), Some("past the render budget"));

    let nested = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect width="1" height="1"/></svg>"#;
    let svgs = |n: usize| over(embedding("image/svg+xml", nested.as_bytes(), &USE.repeat(n)));
    assert_eq!(svgs(SVG_MAX_IMAGES), None);
    assert_eq!(svgs(SVG_MAX_IMAGES + 1), Some("too many embedded images"));
}

#[test]
fn a_host_svg_embedding_a_gif_draws_all_but_the_gif() {
    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
    let body = r##"<rect width="8" height="16" fill="#0000ff"/><use xlink:href="#i" x="8"/>"##;
    let svg = embedding("image/gif", GIF, body);
    let c = drawn(svg.as_bytes(), 16).expect("the icon draws");
    assert_eq!((c.get(4, 8), c.get(12, 8)), (0xFF00_00FF, 0));
}

/// A 16x16 SVG whose `kib` KiB picture is drawn `10^levels` times through nested `<use>` groups.
fn fan_out(kib: usize, levels: u32) -> String {
    let mut payload = png_bytes(1, 1, &[255, 0, 0, 255]);
    payload.resize(kib << 10, 0);
    let mut groups = String::new();
    for l in 1..=levels {
        let uses = format!(r##"<use xlink:href="#l{}"/>"##, l - 1).repeat(10);
        groups += &format!(r#"<g id="l{l}">{uses}</g>"#);
    }
    let image = embedding("image/png", &payload, "");
    let image = image.replacen(r#"id="i""#, r#"id="l0""#, 1);
    image.replacen("</defs>", &format!(r##"{groups}</defs><use xlink:href="#l{levels}"/>"##), 1)
}

#[test]
fn an_svg_drawing_its_picture_a_thousand_times_decodes_it_once() {
    let thousand = fan_out(16, 3);
    assert!(thousand.len() < SVG_MAX_BYTES);
    let (image, decoded, handed) = spent(|| drawn(thousand.as_bytes(), 16));
    assert_eq!(image.map(|c| c.get(8, 8)), Some(0xFFFF_0000));
    assert_eq!(decoded, 1);
    assert!(
        handed < 16 << 10,
        "usvg reads the 16 KiB picture's bytes less than once, not {handed} bytes"
    );
}

#[test]
fn an_svg_that_only_wraps_a_picture_draws_it_or_says_why_not() {
    let wrapped = |side: u32, n: usize| {
        let png = png_bytes(side, side, &[255, 0, 0, 255].repeat((side * side) as usize));
        let svg = embedding("image/png", &png, &USE.repeat(n));
        Svg::parse(svg.as_bytes()).unwrap().draw(48)
    };
    for side in [512, MAX_SIDE] {
        assert_eq!(wrapped(side, 1).unwrap()[24 * 48 + 24], 0xFFFF_0000, "{side} px");
    }
    let why = wrapped(MAX_SIDE + 1, 1).unwrap_err();
    assert!(why.contains("a picture too large"), "{why}");
    // The second is past the pixels of one icon, and the first still draws.
    assert_eq!(wrapped(MAX_SIDE, 2).unwrap()[24 * 48 + 24], 0xFFFF_0000);
}

#[test]
fn a_small_svg_averages_a_larger_picture_it_holds_within_the_budget() {
    // A black line on white. Of 512 px, a 16 px drawing takes none that lie on it.
    let lined = |side: u32| {
        let line = side * 6 / 16..side * 6 / 16 + (side / 40).max(1);
        let row =
            (0..side).flat_map(|x| [[255; 4], [0, 0, 0, 255]][usize::from(line.contains(&x))]);
        png_bytes(side, side, &row.collect::<Vec<u8>>().repeat(side as usize))
    };
    for (what, picture, layers, line) in [
        ("averaged", 512, 0, 128..=192),
        ("too costly at 64 px", 512, 1000, 255..=255),
        ("the picture's own size", 16, 0, 0..=0),
    ] {
        let layers = format!(r##"<g opacity=".5">{SHAPE}</g>"##).repeat(layers);
        let svg = embedding("image/png", &lined(picture), &(layers + USE));
        let image = drawn(svg.as_bytes(), 16).unwrap();
        let darkest = (0..16).map(|x| image.get(x, 8) & 0xFF).min().unwrap();
        assert!(line.contains(&darkest), "{what}: {darkest}");
    }
}

#[test]
fn an_svg_decodes_only_the_pictures_it_draws() {
    let nested = |i: usize| {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect width="1" height="1" fill="red" data-i="{i}"/></svg>"#
        );
        data_url("image/svg+xml", svg.as_bytes())
    };
    let mut defs: String = (0..50)
        .map(|i| format!(r#"<image id="i{i}" width="16" height="16" href="{}"/>"#, nested(i)))
        .collect();
    defs += &format!(r#"<foo href="{}"/>"#, nested(50));
    let svg = |body: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="16" height="16"><defs>{defs}</defs><a href="{}"><rect width="8" height="16" fill="#0000ff"/></a>{body}</svg>"##,
            nested(51)
        )
    };
    let (none, decoded, _) = spent(|| drawn(svg("").as_bytes(), 16));
    assert_eq!(none.map(|c| (c.get(4, 8), c.get(12, 8))), Some((0xFF00_00FF, 0)));
    assert_eq!(decoded, 0);
    let one = svg(r##"<use xlink:href="#i7" x="8"/>"##);
    let (one, decoded, _) = spent(|| drawn(one.as_bytes(), 16));
    assert_eq!(one.map(|c| c.get(12, 8)), Some(0xFFFF_0000));
    assert_eq!(decoded, 1);
}

#[test]
fn a_host_svg_draws_without_an_embedded_svg_past_the_budget() {
    let mut nested = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><defs><rect id="r0" width="1" height="1" fill="red"/>"#,
    );
    for l in 1..=4 {
        let uses = format!(r##"<use href="#r{}"/>"##, l - 1).repeat(10);
        nested += &format!(r#"<g id="r{l}">{uses}</g>"#);
    }
    nested += r##"</defs><use href="#r4"/></svg>"##;
    let body = r##"<rect width="8" height="16" fill="#0000ff"/><use xlink:href="#i" x="8"/>"##;
    let svg = embedding("image/svg+xml", nested.as_bytes(), body);
    let c = drawn(svg.as_bytes(), 16).expect("the icon draws");
    assert_eq!((c.get(4, 8), c.get(12, 8)), (0xFF00_00FF, 0));
}

fn warnings<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    use std::sync::{Mutex, Once};
    use std::thread::{ThreadId, current};
    static LINES: Mutex<Vec<(ThreadId, String)>> = Mutex::new(Vec::new());
    struct Capture;
    impl log::Log for Capture {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= log::Level::Warn
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                let line = format!("{}: {}", r.target(), r.args());
                LINES.lock().unwrap().push((current().id(), line));
            }
        }
        fn flush(&self) {}
    }
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        log::set_logger(&Capture).expect("no other reprisesvg test sets a logger");
        log::set_max_level(log::LevelFilter::Warn);
    });
    let me = current().id();
    let out = f();
    let mut lines = LINES.lock().unwrap();
    let mine = lines.iter().filter(|(t, _)| *t == me);
    let mine = mine.map(|(_, l)| l.clone()).collect();
    lines.retain(|(t, _)| *t != me);
    (out, mine)
}

#[test]
fn a_host_svg_draws_its_filtered_masks_past_the_picture_budgets_blank_without_a_warning() {
    let side = SVG_MAX_PICTURE_PIXELS.isqrt() as u32 + 44;
    let head = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><filter id="a" x="0%" y="0%" width="100%" height="100%"><feColorMatrix in="SourceGraphic" values="0 0 0 0 1 0 0 0 0 1 0 0 0 0 1 0 0 0 1 0"/></filter><rect width="8" height="16" fill="#0000ff"/>"##;
    let mut masks = String::new();
    for i in 0..9u8 {
        let mut white = vec![255; (side * side * 4) as usize];
        white[0] = i;
        let href = data_url("image/png", &png_bytes(side, side, &white));
        masks += &format!(
            r##"<mask id="m{i}"><g filter="url(#a)"><image width="16" height="16" href="{href}"/></g></mask><rect x="8" width="8" height="16" fill="red" mask="url(#m{i})"/>"##
        );
    }
    let svg = format!("{head}{masks}</svg>");
    assert!(svg.len() < SVG_MAX_BYTES);
    let unmasked = format!("{head}</svg>");
    for px in [16, 48] {
        let (c, warned) = warnings(|| drawn(svg.as_bytes(), px));
        assert_eq!(warned, Vec::<String>::new());
        let c = c.expect("the icon draws");
        let unmasked = drawn(unmasked.as_bytes(), px).unwrap();
        assert!(c.pixels == unmasked.pixels, "the masked rects draw nothing");
    }
}

#[test]
fn an_svg_whose_entities_expand_past_the_file_cap_is_refused() {
    let doc = |decls: &str, body: &str| {
        format!(
            r#"<!DOCTYPE svg [{decls}]><svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="red"/>{body}</svg>"#
        )
    };
    let elements = doc(&format!(r#"<!ENTITY e "{}">"#, "<g/>".repeat(1000)), &"&e;".repeat(100));
    let text = doc(
        &format!(r#"<!ENTITY t "{}">"#, "A".repeat(1000)),
        &format!("<desc>{}</desc>", "&t;".repeat(2000)),
    );
    for svg in [elements, text] {
        assert!(drawn(svg.as_bytes(), 16).is_none());
    }
    let uri = r#"<!DOCTYPE svg [<!ENTITY ns "http://www.w3.org/2000/svg">]><svg xmlns="&ns;" width="16" height="16"><rect width="16" height="16" fill="red"/></svg>"#;
    assert_eq!(drawn(uri.as_bytes(), 16).map(|c| c.get(8, 8)), Some(0xFFFF_0000));
}

#[test]
fn an_svg_draws_a_picture_named_through_an_entity_or_both_href_attributes() {
    let red = data_url("image/png", &png_bytes(1, 1, &[255, 0, 0, 255]));
    let head = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="16" height="16">"#;
    let entity = format!(
        r#"<!DOCTYPE svg [<!ENTITY u "{red}">]>{head}<image width="4" height="16" href="&u;"/><image x="6" width="4" height="16" href="&u;"/><image x="12" width="4" height="16" href="&u;"/></svg>"#
    );
    let (c, decoded, _) = spent(|| drawn(entity.as_bytes(), 16));
    let c = c.expect("the icon draws");
    assert_eq!([2, 8, 14].map(|x| c.get(x, 8)), [0xFFFF_0000; 3], "each expansion draws");
    assert_eq!(decoded, 1, "the entity's one picture");

    let both =
        format!(r#"{head}<image width="16" height="16" xlink:href="{red}" href="{red}"/></svg>"#);
    assert_eq!(drawn(both.as_bytes(), 16).map(|c| c.get(8, 8)), Some(0xFFFF_0000));
}

#[test]
fn an_svg_draws_a_picture_whose_href_has_an_overlong_name_or_spacing() {
    let red = data_url("image/png", &png_bytes(1, 1, &[255, 0, 0, 255]));
    let svg = |prefix: &str, space: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><image xmlns:{prefix}="http://www.w3.org/1999/xlink" width="16" height="16" {prefix}:href{space}={space}"{red}"/></svg>"#
        )
    };
    for (prefix, space) in [
        ("q".to_owned(), String::new()),
        ("q".repeat(70_000), String::new()),
        ("q".to_owned(), " ".repeat(300)),
    ] {
        let text = svg(&prefix, &space);
        assert!(text.len() < SVG_MAX_BYTES);
        assert_eq!(
            drawn(text.as_bytes(), 16).map(|c| c.get(8, 8)),
            Some(0xFFFF_0000),
            "a {}-byte prefix and {} spaces around = draw the red picture",
            prefix.len(),
            space.len()
        );
    }
}

#[test]
fn cargo_lock_holds_one_png_and_one_zune_jpeg() {
    let lock =
        fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock")).unwrap();
    for name in ["png", "zune-jpeg"] {
        let entry = format!("name = \"{name}\"\n");
        assert_eq!(
            lock.matches(&entry).count(),
            1,
            "one {name}, so the embedded picture's header is read by the decoder resvg draws with"
        );
    }
}

fn png_bytes(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
    writer.finish().unwrap();
    out
}

fn budget_svg(body: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="16" height="16">{body}</svg>"##
    )
}

fn budget_tree(body: &str) -> resvg::usvg::Tree {
    resvg::usvg::Tree::from_str(&budget_svg(body), &Default::default(), &Default::default())
        .unwrap()
}

const SHAPE: &str = r##"<rect width="14" height="14" fill="#f00"/>"##;

#[test]
fn an_icon_with_a_blur_and_a_faded_layer_draws_at_its_size() {
    // Stock icons blur a shadow and fade a layer or two.
    let icon = budget_tree(&format!(
        r##"<filter id="f"><feGaussianBlur stdDeviation="1"/></filter><g filter="url(#f)">{SHAPE}</g><g opacity=".5">{SHAPE}</g>"##
    ));
    assert_eq!(svg_side(&icon, 48, SVG_MAX_WORK), Ok(48));
    assert_eq!(svg_side(&icon, 256, SVG_MAX_WORK), Ok(256));
}

#[test]
fn an_svg_whose_pixels_cost_past_the_budget_draws_smaller_and_is_scaled_up() {
    // Each takes a large part of a second to draw at its size without the budget.
    let blurs = budget_tree(&format!(
        r##"<filter id="f">{}</filter><g filter="url(#f)">{SHAPE}</g>"##,
        r#"<feGaussianBlur stdDeviation="4"/>"#.repeat(1024)
    ));
    assert_eq!(svg_side(&blurs, 16, SVG_MAX_WORK), Ok(16));
    let side = svg_side(&blurs, 128, SVG_MAX_WORK).unwrap();
    assert!((32..128).contains(&side), "drawn between 32 and 127 px, not {side}");
    assert!(svg_side(&blurs, 512, SVG_MAX_WORK).is_err());

    let layers = budget_tree(&format!(r##"<g opacity=".5">{SHAPE}</g>"##).repeat(300));
    assert!(svg_side(&layers, 256, SVG_MAX_WORK).is_ok_and(|s| s < 256));

    let svg = budget_svg(&format!(
        r##"<filter id="f">{}</filter><g filter="url(#f)"><rect width="16" height="16" fill="#00f"/></g>"##,
        r#"<feOffset dx="0"/>"#.repeat(1000)
    ));
    assert!(drawn_side(&svg, 256).is_ok_and(|side| side < 256));
    let c = drawn(svg.as_bytes(), 256).expect("drawn smaller");
    assert_eq!((c.pixels.len(), c.get(128, 128)), (256 * 256, 0xFF00_00FF));
}

#[test]
fn an_svgs_own_size_changes_neither_what_it_draws_nor_what_it_may_cost() {
    let sized = |w: &str, h: &str, body: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 16 16">{body}</svg>"##
        )
    };
    let circle = r##"<circle cx="8" cy="8" r="7" fill="#0a0"/>"##;
    let small = drawn(sized("16", "16", circle).as_bytes(), 48).unwrap();
    for side in ["1110", "65536", "1e9"] {
        let svg = sized(side, side, circle);
        assert_eq!(drawn_side(&svg, 48), Ok(48), "{side}");
        let c =
            drawn(svg.as_bytes(), 48).unwrap_or_else(|| panic!("an icon of {side} px draws at 48"));
        assert_eq!(c.get(24, 24), 0xFF00_AA00, "{side}: its middle");
        assert_eq!(c.get(0, 0), 0, "{side}: its corner");
        let off = (c.pixels.iter().zip(&small.pixels)).filter(|(a, b)| {
            (a.to_be_bytes().iter().zip(b.to_be_bytes())).any(|(a, b)| a.abs_diff(b) > 2)
        });
        assert_eq!(off.count(), 0, "{side}: the 16 px icon's picture");
    }
    for (w, h) in [("3e38", "3e38"), ("1e-30", "1e-30"), ("3e38", "1e-30")] {
        if let Some(c) = drawn(sized(w, h, circle).as_bytes(), 48) {
            assert_eq!(c.pixels.len(), 48 * 48, "{w}x{h}");
        }
    }

    let blurs = format!(
        r##"<filter id="f">{}</filter><g filter="url(#f)">{SHAPE}</g>"##,
        r#"<feGaussianBlur stdDeviation="4"/>"#.repeat(1024)
    );
    let side = |own: &str, px: u32| {
        let svg = sized(own, own, &blurs);
        let tree =
            resvg::usvg::Tree::from_str(&svg, &Default::default(), &Default::default()).unwrap();
        svg_side(&tree, px, SVG_MAX_WORK)
    };
    assert_eq!(side("4096", 128), side("16", 128));
    assert!(side("4096", 128).is_ok_and(|s| s < 128), "drawn smaller");
    assert!(side("4096", 512).is_err(), "still past the budget");
}

#[test]
fn an_svg_of_two_hundred_clipped_layers_draws_smaller_at_96_px() {
    // Each group draws into a layer of its own, and its clip path into two more pixmaps.
    let groups = (0..200).map(|i| {
        format!(
            r##"<clipPath id="k{i}"><circle cx="8" cy="8" r="7.5"/></clipPath><g opacity=".95" clip-path="url(#k{i})"><rect width="16" height="16" fill="#0a0"/></g>"##
        )
    });
    let clipped = budget_tree(&groups.collect::<String>());
    assert_eq!(svg_side(&clipped, 48, SVG_MAX_WORK), Ok(48));
    assert!(svg_side(&clipped, 96, SVG_MAX_WORK).is_ok_and(|s| (24..96).contains(&s)));
}

#[test]
fn an_svg_whose_cost_does_not_shrink_with_its_size_is_refused() {
    // The rasterizer sorts a path's crossing edges against each other.
    let zigzag = format!("M0 0{}", "L16 16L0 16L16 0L0 0".repeat(10_000));
    let crossing = budget_tree(&format!(r##"<path d="{zigzag}"/>"##));
    assert_eq!(svg_side(&crossing, 16, SVG_MAX_WORK), Err("past the render budget"));
    // 0.0005 units of dash and gap on 61 units of path: about 120 000 dashes.
    let dashes = budget_tree(
        r##"<path d="M0 0L16 16L0 16L16 0" stroke="#000" stroke-dasharray="0.00025 0.00025"/>"##,
    );
    assert_eq!(svg_side(&dashes, 16, SVG_MAX_WORK), Err("past the render budget"));
    // resvg draws a pattern tile at the device scale: 4000 px a side even at 16 px, a quarter
    // of 64.
    let tile = budget_tree(&format!(
        r##"<pattern id="p" width="4000" height="4000" patternUnits="userSpaceOnUse">{SHAPE}</pattern><rect width="16" height="16" fill="url(#p)"/>"##
    ));
    assert_eq!(svg_side(&tile, 64, SVG_MAX_WORK), Err("past the render budget"));
    // Infinity times nothing: a tile endlessly wide and no pixel high, and no curve in endless
    // dashes.
    let wide = format!(
        r##"<pattern id="p" width="3e38" height="1e-3" patternUnits="userSpaceOnUse">{SHAPE}</pattern><path d="M0 0H1V1z" fill="url(#p)"/><path d="{zigzag}"/>"##
    );
    let tiny = r##"<path d="M0 0H16" stroke="#000" stroke-dasharray="1e-38 1e-38"/>"##;
    for body in [&wide, tiny] {
        let side = svg_side(&budget_tree(body), 48, SVG_MAX_WORK);
        assert_eq!(side, Err("past the render budget"), "{}", &body[..60]);
    }
}

#[test]
fn a_curved_stroke_that_reaches_too_far_is_refused() {
    // The stroker halves a curve until it fits, which an f32 past a million never tells.
    let circle = |r: &str| format!(r##"<circle r="{r}" stroke="#000"/>"##);
    let parsed = |body: &str| Svg::parse(budget_svg(body).as_bytes());
    assert!(parsed(&circle("1e4")).unwrap().draw(16).is_ok());
    // usvg outlines a stroke for the bounds of a layer over it.
    let faded = |inside: &str| format!(r#"<g opacity=".5">{inside}</g>"#);
    let masks = format!(
        r##"<mask id="a">{}</mask><mask id="b" mask="url(#a)">{SHAPE}</mask><mask id="c" mask="url(#b)">{SHAPE}</mask><g mask="url(#c)">{SHAPE}</g>"##,
        faded(&circle("1e12"))
    );
    // No curve in endless dashes: beside a path that takes seconds to draw.
    let zigzag = format!(r#"<path d="M0 0{}"/>"#, "L16 16L0 16L16 0L0 0".repeat(40_000));
    let dashed =
        r##"<path d="M0 0H16" stroke="#000" stroke-dasharray="1e-38" visibility="hidden"/>"##;
    for body in [
        circle("1e12"),
        faded(&circle("1e12")),
        circle("1e5").repeat(200),
        masks,
        format!("{dashed}{zigzag}"),
    ] {
        let why = parsed(&body).err().map(|e| e.contains(PAST_BUILD));
        assert_eq!(why, Some(true), "{body:.80}");
    }
    let picture = |body: &str| {
        let href = data_url("image/svg+xml", budget_svg(body).as_bytes());
        format!(r#"<image width="16" height="16" href="{href}"/>"#)
    };
    let enlarged = format!(r#"<g transform="scale(1e6)">{}</g>"#, circle("16"));
    for body in [enlarged, format!("{}{zigzag}", picture(dashed))] {
        let why = parsed(&body).unwrap().draw(16).err();
        assert!(why.is_some_and(|e| e.contains("past the render budget")), "{body:.80}");
    }

    let beside = format!("{SHAPE}{}", picture(&circle("1e5").repeat(200)));
    let c = drawn(budget_svg(&beside).as_bytes(), 16).expect("the icon draws without it");
    assert_eq!(c.get(8, 8), 0xFFFF_0000);
}

/// A shadow over a region four times the icon's size each way, as a flag theme draws one.
fn shadowed_tree() -> resvg::usvg::Tree {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256"><filter id="f" x="-200%" y="-200%" width="400%" height="400%" color-interpolation-filters="sRGB"><feGaussianBlur in="SourceGraphic" stdDeviation="4.3"/><feOffset dy="4" result="o"/><feFlood flood-opacity=".4"/><feComposite in2="o" operator="in" result="s"/><feBlend in="SourceGraphic" in2="s"/></filter><g filter="url(#f)"><rect x="6" y="14" width="244" height="228" fill="#c00"/></g></svg>"##;
    resvg::usvg::Tree::from_str(svg, &Default::default(), &Default::default()).unwrap()
}

#[test]
fn a_shadow_over_a_wide_region_draws_at_its_size_up_to_256_px() {
    // A shadow's offset and flood cost a few percent of its blur.
    let shadowed = shadowed_tree();
    for px in [16, 24, 32, 48, 96, 128, 256] {
        assert_eq!(svg_side(&shadowed, px, SVG_MAX_WORK), Ok(px));
    }
    let side = svg_side(&shadowed, 320, SVG_MAX_WORK).unwrap();
    assert!((192..320).contains(&side), "drawn between 192 and 319 px, not {side}");
}

#[test]
fn every_filter_primitive_is_priced_by_its_attributes() {
    let filtered = |primitive: &str| {
        budget_tree(&format!(
            r##"<rect id="r" width="8" height="8" fill="#0f0"/><filter id="f">{primitive}</filter><g filter="url(#f)">{SHAPE}</g>"##
        ))
    };
    for cheap in [
        r#"<feMorphology radius="1"/>"#,
        r#"<feConvolveMatrix order="3" kernelMatrix="0 1 0 1 1 1 0 1 0"/>"#,
        r#"<feTurbulence baseFrequency=".1" numOctaves="2"/>"#,
        r#"<feDiffuseLighting><feDistantLight azimuth="45" elevation="45"/></feDiffuseLighting>"#,
        r#"<feSpecularLighting><fePointLight x="4" y="4" z="10"/></feSpecularLighting>"#,
        r#"<feDisplacementMap in2="SourceGraphic" scale="4"/>"#,
        r##"<feImage href="#r"/>"##,
    ] {
        let tree = filtered(cheap);
        assert_eq!(svg_side(&tree, 48, SVG_MAX_WORK), Ok(48), "{cheap}");
    }
    // Turbulence draws 24 octaves at most.
    let octaves = |n: u32| {
        let tree = filtered(&format!(r#"<feTurbulence baseFrequency=".1" numOctaves="{n}"/>"#));
        least_budget(&tree, 48)
    };
    assert!(octaves(2) < octaves(24));
    assert_eq!(octaves(1_000_000), octaves(24));
    let kernel = vec!["1"; 99 * 99].join(" ");
    let order = filtered(&format!(r#"<feConvolveMatrix order="99" kernelMatrix="{kernel}"/>"#));
    assert_eq!(svg_side(&order, 48, SVG_MAX_WORK), Ok(48));
    let side = svg_side(&order, 192, SVG_MAX_WORK).unwrap();
    assert!((48..192).contains(&side), "drawn between 48 and 191 px, not {side}");
    let radius = |r: u32| {
        let tree = filtered(&format!(r#"<feMorphology radius="{r}"/>"#));
        least_budget(&tree, 256)
    };
    assert_eq!(radius(1000), radius(1));
}

fn column_blur_tree(transform: &str, deviation: &str) -> resvg::usvg::Tree {
    budget_tree(&format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="-1e5" width="0.001" height="2e5"><feGaussianBlur stdDeviation="{deviation}"/></filter><g transform="{transform}"><g filter="url(#f)">{SHAPE}</g></g>"##
    ))
}

#[test]
fn a_one_axis_blur_over_a_narrow_column_is_priced_per_row_and_level() {
    // Such a blur passes over every row of the other axis at each level, down and back up.
    let blur = |deviation: &str| least_budget(&column_blur_tree("skewX(0)", deviation), 48);
    let (unhalved, halved) = (blur("2 0"), blur("1e11 0"));
    assert!(halved > 5.0 * unhalved, "36 halvings priced at {halved}, none at {unhalved}");
    let upright = column_blur_tree("skewX(0)", "1e11 0");
    assert_eq!(svg_side(&upright, 16, SVG_MAX_WORK), Ok(16));
    // About 150 000 rows: drawn whole unblurred, and one halving pads them past the cap.
    let skewed =
        |deviation: &str| svg_side(&column_blur_tree("skewX(89.97)", deviation), 16, SVG_MAX_WORK);
    assert_eq!(skewed("0"), Ok(16));
    for deviation in ["1e11 0", "2.1 0"] {
        assert!(
            skewed(deviation).map_or(true, |side| side < 16),
            "{deviation} under skewX(89.97) is not drawn at 16 px"
        );
    }
}

#[test]
fn a_filter_row_is_priced_in_whole_chunks_of_8_pixels() {
    let matrices = |width: u32, n: usize| {
        budget_tree(&format!(
            r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="{width}" height="16">{}</filter><g filter="url(#f)">{SHAPE}</g>"##,
            r#"<feColorMatrix type="saturate" values=".5"/>"#.repeat(n)
        ))
    };
    let cost = |width: u32| {
        least_budget(&matrices(width, 201), 16) - least_budget(&matrices(width, 1), 16)
    };
    let (one, eight, nine) = (cost(1), cost(8), cost(9));
    assert!((one / eight - 1.0).abs() < 0.05, "{one} against {eight}");
    assert!(nine > 1.2 * eight, "{nine} against {eight}");
}

#[test]
fn a_merge_is_priced_per_piece_its_inputs_split_a_row_into() {
    // The price grows with the square of the inputs until the pieces are single pixels.
    let merge = |n: usize| {
        let tree = budget_tree(&format!(
            r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="16" height="16"><feMerge>{}</feMerge></filter><g filter="url(#f)">{SHAPE}</g>"##,
            r#"<feMergeNode in="SourceGraphic"/>"#.repeat(n)
        ));
        least_budget(&tree, 48)
    };
    let base = merge(1);
    let (eight, thirty_two) = (merge(8) - base, merge(32) - base);
    assert!(thirty_two > 6.0 * eight, "{thirty_two} against {eight}");
}

#[test]
fn a_linear_rgb_mask_is_priced_per_pixel_over_an_srgb_one() {
    let mask = |space: &str| {
        let tree = budget_tree(&format!(
            r##"<mask id="m" color-interpolation="{space}"><rect width="16" height="16" fill="#888"/></mask><rect width="16" height="16" fill="#0a0" mask="url(#m)"/>"##
        ));
        least_budget(&tree, 48)
    };
    let (linear, srgb) = (mask("linearRGB"), mask("sRGB"));
    assert!(linear - srgb > 48.0 * 48.0 * 10.0, "{linear} against {srgb}");
}

#[test]
fn a_linear_rgb_gradient_is_priced_per_path_it_paints() {
    let paths = |space: &str, n: usize| {
        let tree = budget_tree(&format!(
            r##"<linearGradient id="g" color-interpolation="{space}"><stop stop-color="#00f"/><stop offset=".25" stop-color="#f00"/><stop offset=".5" stop-color="#00f"/><stop offset=".75" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>{}"##,
            r##"<rect width=".01" height=".01" fill="url(#g)"/>"##.repeat(n)
        ));
        least_budget(&tree, 16)
    };
    let expansion = |n: usize| paths("linearRGB", n) - paths("sRGB", n);
    let (hundred, two_hundred) = (expansion(100), expansion(200));
    assert!(
        hundred > 100.0 * 4.0 * 1_000.0,
        "four pairs of stops on 100 paths priced at {hundred}"
    );
    assert!(two_hundred > 1.9 * hundred, "{two_hundred} for 200 paths against {hundred} for 100");
}

/// The least budget `tree` draws within at `px`, to a thousandth; 1e13 when no budget does.
fn least_budget(tree: &resvg::usvg::Tree, px: u32) -> f64 {
    let (mut lo, mut hi) = (0.0, 1e13);
    while hi - lo > 1e3 + hi * 1e-3 {
        let mid = (lo + hi) / 2.0;
        match svg_over_budget(tree, px, mid) {
            None => hi = mid,
            Some(_) => lo = mid,
        }
    }
    hi
}

/// This thread's CPU time in ns.
fn thread_time() -> f64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid timespec for the call to write.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as f64 * 1e9 + t.tv_nsec as f64
}

/// resvg's CPU time to draw `tree` at `px` square, in ns: the median of `runs` after one warm-up.
fn draw_time(tree: &resvg::usvg::Tree, px: u32, runs: usize) -> f64 {
    use resvg::tiny_skia::Pixmap;
    let ts =
        Transform::from_scale(px as f32 / tree.size().width(), px as f32 / tree.size().height());
    let mut times: Vec<f64> = (0..=runs)
        .map(|_| {
            let mut pixmap = Pixmap::new(px, px).unwrap();
            let start = thread_time();
            resvg::render(tree, ts, &mut pixmap.as_mut());
            thread_time() - start
        })
        .skip(1)
        .collect();
    times.sort_by(f64::total_cmp);
    times[runs / 2]
}

/// Where a timing case's filter runs at `w` px: over the canvas, a column 1 px wide or a row 1 px
/// tall as long as resvg's layer reaches (five canvases), or five canvases a side.
#[derive(Clone, Copy)]
enum Region {
    Canvas,
    Column,
    Row,
    Wide,
}

impl Region {
    fn rect(self, w: u32) -> (i64, i64, i64, i64) {
        let w = i64::from(w);
        match self {
            Region::Canvas => (0, 0, w, w),
            Region::Column => (0, -2 * w, 1, 5 * w),
            Region::Row => (-2 * w, 0, 5 * w, 1),
            Region::Wide => (-2 * w, -2 * w, 5 * w, 5 * w),
        }
    }

    fn pixels(self, w: u32) -> f64 {
        let (_, _, width, height) = self.rect(w);
        (width * height) as f64
    }
}

#[test]
#[ignore = "timing, run by hand"]
fn svg_price_timings() {
    // The method behind the work weights in lib.rs. Each case is drawn 64 and 256 px square with its
    // primitive (or element) once and 17 times over (5 over a wide region, within the pixmap cap); the
    // CPU time of the copies past the first, per region pixel or path, is printed next to the price's
    // work and their ratio. A primitive chains onto the copy before (`{i}` and `{p}` name the results;
    // one without an input feeds an arithmetic composite of it), since filtra skips a result no
    // primitive reads.
    //
    // `REPRISE_PRICE_CASE=<part of a name> cargo test --profile vm -p reprisesvg --lib
    // svg_price_timings -- --ignored --nocapture`
    type Make = Box<dyn Fn(u32, usize) -> String>;
    let svg = |w: u32, defs: &str, body: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{w}"><defs><rect id="r" width="8" height="8" fill="#0f0"/>{defs}</defs>{body}</svg>"##
        )
    };
    let content = |w: u32| {
        format!(
            r##"<rect width="{w}" height="{w}" fill="#36c" fill-opacity=".8"/><circle cx="{c}" cy="{c}" r="{c}" fill="#c63"/>"##,
            c = w / 2
        )
    };
    // `prefix` runs once ahead of the copies.
    let filtered = |space: &'static str,
                    region: Region,
                    prefix: fn(u32) -> String,
                    primitive: String|
     -> Make {
        Box::new(move |w: u32, k: usize| {
            let (x, y, width, height) = region.rect(w);
            let defs = format!(
                r#"<filter id="f" filterUnits="userSpaceOnUse" primitiveUnits="userSpaceOnUse" x="{x}" y="{y}" width="{width}" height="{height}" color-interpolation-filters="{space}">{}{}</filter>"#,
                prefix(w),
                (0..k)
                    .map(|i| {
                        let p = if i == 0 { "SourceGraphic".into() } else { format!("r{}", i - 1) };
                        primitive.replace("{i}", &format!("r{i}")).replace("{p}", &p)
                    })
                    .collect::<String>()
            );
            svg(w, &defs, &format!(r#"<g filter="url(#f)">{}</g>"#, content(w)))
        })
    };
    let none = |_: u32| String::new();
    let drawn = |defs: &'static str, element: &'static str| -> Make {
        Box::new(move |w: u32, k: usize| {
            let element = element.replace("{w}", &w.to_string());
            svg(w, defs, &format!("{}{}", content(w), element.repeat(k)))
        })
    };
    // A case's name, its unit (a region's pixel, or `None` for one copy) and its SVG.
    type Case = (String, Option<Region>, Make);
    let primitives: [(&str, &str); 33] = [
        (
            "flood",
            r#"<feFlood flood-color="red" flood-opacity=".5"/><feComposite in2="{p}" result="{i}" operator="arithmetic" k2=".5" k3=".5"/>"#,
        ),
        ("offset", r#"<feOffset dx="1" dy="1"/>"#),
        ("composite", r#"<feComposite in2="SourceGraphic" operator="in"/>"#),
        (
            "composite arithmetic",
            r#"<feComposite in2="SourceGraphic" operator="arithmetic" k1=".1" k2=".5" k3=".5"/>"#,
        ),
        ("blend", r#"<feBlend in2="SourceGraphic" mode="multiply"/>"#),
        ("merge of 2", r#"<feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>"#),
        ("color matrix", r#"<feColorMatrix type="saturate" values=".5"/>"#),
        (
            "component transfer table",
            r#"<feComponentTransfer><feFuncR type="table" tableValues="0 .5 1"/><feFuncA type="table" tableValues="0 1 .5"/></feComponentTransfer>"#,
        ),
        (
            "component transfer gamma",
            r#"<feComponentTransfer><feFuncR type="gamma" exponent="2"/><feFuncG type="gamma" exponent="2"/><feFuncB type="gamma" exponent="2"/><feFuncA type="gamma" exponent="2"/></feComponentTransfer>"#,
        ),
        ("tile", r#"<feOffset dx="0" width="7" height="5"/><feTile/>"#),
        ("morphology r1", r#"<feMorphology operator="dilate" radius="1"/>"#),
        ("morphology r8", r#"<feMorphology operator="dilate" radius="8"/>"#),
        ("morphology r100", r#"<feMorphology operator="erode" radius="100"/>"#),
        ("convolve 3x3", r#"<feConvolveMatrix order="3" kernelMatrix="1 2 1 2 4 2 1 2 1"/>"#),
        (
            "convolve 9x9",
            r#"<feConvolveMatrix order="9" kernelMatrix="1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1"/>"#,
        ),
        (
            "turbulence 1 octave",
            r#"<feTurbulence baseFrequency=".05" numOctaves="1"/><feComposite in2="{p}" result="{i}" operator="arithmetic" k2=".5" k3=".5"/>"#,
        ),
        (
            "turbulence 4 octaves",
            r#"<feTurbulence baseFrequency=".05" numOctaves="4"/><feComposite in2="{p}" result="{i}" operator="arithmetic" k2=".5" k3=".5"/>"#,
        ),
        (
            "turbulence 4 stitched",
            r#"<feTurbulence baseFrequency=".05" numOctaves="4" stitchTiles="stitch"/><feComposite in2="{p}" result="{i}" operator="arithmetic" k2=".5" k3=".5"/>"#,
        ),
        (
            "diffuse distant",
            r#"<feDiffuseLighting><feDistantLight azimuth="45" elevation="45"/></feDiffuseLighting>"#,
        ),
        (
            "specular point",
            r#"<feSpecularLighting specularExponent="20"><fePointLight x="4" y="4" z="10"/></feSpecularLighting>"#,
        ),
        (
            "specular spot",
            r#"<feSpecularLighting specularExponent="20"><feSpotLight x="4" y="4" z="10" pointsAtX="20" pointsAtY="20" specularExponent="3" limitingConeAngle="30"/></feSpecularLighting>"#,
        ),
        (
            "displacement map",
            r#"<feDisplacementMap in2="SourceGraphic" scale="4" xChannelSelector="R" yChannelSelector="G"/>"#,
        ),
        ("blur 0.5", r#"<feGaussianBlur stdDeviation="0.5"/>"#),
        ("blur 1.9", r#"<feGaussianBlur stdDeviation="1.9"/>"#),
        ("blur 2", r#"<feGaussianBlur stdDeviation="2"/>"#),
        ("blur 4", r#"<feGaussianBlur stdDeviation="4"/>"#),
        ("blur 30", r#"<feGaussianBlur stdDeviation="30"/>"#),
        ("blur 1e6", r#"<feGaussianBlur stdDeviation="1000000"/>"#),
        ("blur 4 x only", r#"<feGaussianBlur stdDeviation="4 0"/>"#),
        ("blur 0.5 x 30", r#"<feGaussianBlur stdDeviation="0.5 30"/>"#),
        ("drop shadow 2", r#"<feDropShadow stdDeviation="2" dx="2" dy="2"/>"#),
        ("drop shadow 0.5", r#"<feDropShadow stdDeviation="0.5" dx="2" dy="2"/>"#),
        (
            "image",
            r##"<feImage xlink:href="#r"/><feComposite in2="{p}" result="{i}" operator="arithmetic" k2=".5" k3=".5"/>"##,
        ),
    ];
    let mut cases: Vec<Case> = Vec::new();
    for (region, suffix) in [(Region::Canvas, ""), (Region::Column, " column")] {
        for (name, primitive) in primitives {
            let make = filtered("sRGB", region, none, primitive.into());
            cases.push((format!("{name}{suffix}"), Some(region), make));
        }
    }
    let blur = |name: &str, region: Region, deviation: &str| -> Case {
        let primitive = format!(r#"<feGaussianBlur stdDeviation="{deviation}"/>"#);
        (name.into(), Some(region), filtered("sRGB", region, none, primitive))
    };
    cases.extend([
        blur("blur 1e11 0", Region::Canvas, "1e11 0"),
        blur("blur 3 0 column", Region::Column, "3 0"),
        blur("blur 1e11 0 column", Region::Column, "1e11 0"),
        blur("blur 0 3 row", Region::Row, "0 3"),
        blur("blur 0 1e11 row", Region::Row, "0 1e11"),
        blur("blur 2 wide", Region::Wide, "2"),
        // 32 inputs 1 px wide split every row into 65 pieces.
        (
            "merge of 33, 1 px inputs".into(),
            Some(Region::Canvas),
            filtered(
                "sRGB",
                Region::Canvas,
                |w| {
                    (0..32)
                        .map(|j| {
                            format!(
                                r#"<feOffset in="SourceGraphic" x="{}" width="1" result="s{j}"/>"#,
                                j * w / 32
                            )
                        })
                        .collect()
                },
                format!(
                    r#"<feMerge result="{{i}}"><feMergeNode in="{{p}}"/>{}</feMerge>"#,
                    (0..32).map(|j| format!(r#"<feMergeNode in="s{j}"/>"#)).collect::<String>()
                ),
            ),
        ),
    ]);
    // A map of noise sends each pixel far off, past the caches.
    for (region, suffix) in [(Region::Canvas, ""), (Region::Wide, " wide")] {
        cases.push((
            format!("displacement map scale 1000{suffix}"),
            Some(region),
            filtered(
                "sRGB",
                region,
                |_| r#"<feTurbulence baseFrequency=".05" numOctaves="1" result="t"/>"#.into(),
                r#"<feDisplacementMap in="{p}" in2="t" result="{i}" scale="1000" xChannelSelector="R" yChannelSelector="G"/>"#.into(),
            ),
        ));
    }
    let linear = |primitive: &str| filtered("linearRGB", Region::Canvas, none, primitive.into());
    cases.extend([
        (
            "linearRGB color matrix".into(),
            Some(Region::Canvas),
            linear(r#"<feColorMatrix type="saturate" values=".5"/>"#),
        ),
        (
            "linearRGB composite".into(),
            Some(Region::Canvas),
            linear(r#"<feComposite in2="SourceGraphic" operator="in"/>"#),
        ),
        (
            "color matrices converting".into(),
            Some(Region::Canvas),
            filtered(
                "sRGB",
                Region::Canvas,
                none,
                r#"<feColorMatrix type="saturate" values=".5"/><feColorMatrix type="saturate" values=".5" color-interpolation-filters="linearRGB"/>"#.into(),
            ),
        ),
    ]);
    let drawn_cases: [(&str, Option<Region>, &str, &str); 9] = [
        ("content only", Some(Region::Canvas), "", ""),
        (
            "layer",
            Some(Region::Canvas),
            "",
            r##"<g opacity=".5"><rect width="{w}" height="{w}" fill="#0a0"/></g>"##,
        ),
        (
            "mask",
            Some(Region::Canvas),
            r##"<mask id="m"><rect width="9999" height="9999" fill="#888"/></mask>"##,
            r##"<rect width="{w}" height="{w}" fill="#0a0" mask="url(#m)"/>"##,
        ),
        (
            "mask linearRGB",
            Some(Region::Canvas),
            r##"<mask id="m" color-interpolation="linearRGB"><rect width="9999" height="9999" fill="#888"/></mask>"##,
            r##"<rect width="{w}" height="{w}" fill="#0a0" mask="url(#m)"/>"##,
        ),
        (
            "gradient 2 stops",
            Some(Region::Canvas),
            r##"<linearGradient id="g"><stop stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>"##,
            r##"<rect width="{w}" height="{w}" fill="url(#g)"/>"##,
        ),
        (
            "gradient 2 stops linearRGB",
            Some(Region::Canvas),
            r##"<linearGradient id="g" color-interpolation="linearRGB"><stop stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>"##,
            r##"<rect width="{w}" height="{w}" fill="url(#g)"/>"##,
        ),
        (
            "gradient 8 stops linearRGB",
            Some(Region::Canvas),
            r##"<radialGradient id="g" color-interpolation="linearRGB"><stop stop-color="#f00"/><stop offset=".2" stop-color="#0f0"/><stop offset=".3" stop-color="#00f"/><stop offset=".4" stop-color="#ff0"/><stop offset=".5" stop-color="#0ff"/><stop offset=".6" stop-color="#f0f"/><stop offset=".8" stop-color="#000"/><stop offset="1" stop-color="#fff"/></radialGradient>"##,
            r##"<rect width="{w}" height="{w}" fill="url(#g)"/>"##,
        ),
        // Blue to red takes the most stops between a pair; each path pays them again.
        (
            "linearRGB stops per path",
            None,
            r##"<linearGradient id="g" color-interpolation="linearRGB"><stop stop-color="#00f"/><stop offset=".25" stop-color="#f00"/><stop offset=".5" stop-color="#00f"/><stop offset=".75" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>"##,
            r##"<rect width=".01" height=".01" fill="url(#g)"/>"##,
        ),
        (
            "linearRGB stops per stroke",
            None,
            r##"<linearGradient id="g" color-interpolation="linearRGB"><stop stop-color="#00f"/><stop offset=".25" stop-color="#f00"/><stop offset=".5" stop-color="#00f"/><stop offset=".75" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>"##,
            r##"<rect width=".01" height=".01" fill="url(#g)" stroke="url(#g)" stroke-width=".01"/>"##,
        ),
    ];
    for (name, unit, defs, element) in drawn_cases {
        cases.push((name.into(), unit, drawn(defs, element)));
    }
    let tree = |text: &str| {
        resvg::usvg::Tree::from_str(text, &Default::default(), &Default::default()).unwrap()
    };
    println!(
        "{:32} {:>5} {:>10} {:>10} {:>6} {:>10} {:>10} {:>6}",
        "case", "px", "ns/unit", "work/unit", "ratio", "1x ns/u", "1x w/u", "ratio"
    );
    let only = std::env::var("REPRISE_PRICE_CASE").unwrap_or_default();
    for (name, unit, make) in cases.iter().filter(|(name, ..)| name.contains(only.as_str())) {
        for w in [64, 256] {
            let runs = 15;
            let copies = match unit {
                Some(Region::Wide) => 5,
                _ => 17,
            };
            let (one, many) = (tree(&make(w, 1)), tree(&make(w, copies)));
            let units = unit.map_or(1.0, |r| r.pixels(w));
            let extra = (copies - 1) as f64;
            let (t1, tn) = (draw_time(&one, w, runs), draw_time(&many, w, runs));
            let (p1, pn) = (least_budget(&one, w), least_budget(&many, w));
            let (ns, work) = ((tn - t1) / extra / units, (pn - p1) / extra / units);
            println!(
                "{name:32} {w:5} {ns:10.2} {work:10.1} {:6.2} {:10.2} {:10.1} {:6.2}",
                work / ns,
                t1 / units,
                p1 / units,
                p1 / t1
            );
        }
    }
}

/// A flood and three colour matrices over a region of 2e5 units a side, under `transform`.
fn wide_filter_tree(transform: &str) -> resvg::usvg::Tree {
    budget_tree(&format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="-1e5" y="-1e5" width="2e5" height="2e5"><feFlood flood-color="#f00"/>{}</filter><g transform="{transform}"><g filter="url(#f)">{SHAPE}</g></g>"##,
        r#"<feColorMatrix type="saturate" values=".5"/>"#.repeat(3)
    ))
}

/// Work per pixel of [`wide_filter_tree`]'s layer: the layer, the filter, the flood, three
/// colour matrices and the flood converted to linearRGB and the result back.
const WIDE_FILTER_WORK: f64 = 18.0 + 8.0 + 1.0 + 3.0 * 5.0 + 2.0 * 5.0;

/// resvg 0.51's `render_group` for a filtered group under `ts` in `bound`: the bound inside it,
/// its layer's pixels and the transform inside it. None when resvg skips the group.
fn resvg_filter_layer(
    ts: resvg::tiny_skia::Transform,
    region: resvg::tiny_skia::Rect,
    bound: resvg::tiny_skia::IntRect,
) -> Option<(resvg::tiny_skia::IntRect, f64, resvg::tiny_skia::Transform)> {
    let sx = ts.sx.hypot(ts.ky);
    let sy = ts.kx.hypot(ts.sy);
    let rest = Transform::from_row(ts.sx / sx, ts.ky / sx, ts.kx / sy, ts.sy / sy, 0.0, 0.0);
    let inv = rest.invert()?;
    let bound = bound.to_rect().transform(inv)?.round_out()?;
    let ts = inv.pre_concat(ts);
    let bbox = region.transform(ts)?;
    let ibbox = IntRect::from_xywh(
        bbox.x().floor() as i32,
        bbox.y().floor() as i32,
        bbox.width().ceil().max(1.0) as u32,
        bbox.height().ceil().max(1.0) as u32,
    )?;
    let layer = IntRect::from_ltrb(
        ibbox.left().max(bound.left()),
        ibbox.top().max(bound.top()),
        ibbox.right().min(bound.right()),
        ibbox.bottom().min(bound.bottom()),
    )?;
    let dx = bbox.x() - (bbox.x() - layer.x() as f32);
    let dy = bbox.y() - (bbox.y() - layer.y() as f32);
    let shifted = Transform::from_translate(-dx, -dy).pre_concat(ts);
    Some((bound, layer.width() as f64 * layer.height() as f64, shifted))
}

/// The resvg and filtra versions `Cost` and [`resvg_filter_layer`] were last checked against.
const RESVG_CHECKED: &str = "0.51.0";
const FILTRA_CHECKED: &str = "0.1.1";

#[test]
fn cargo_lock_holds_the_resvg_the_svg_price_was_checked_against() {
    let lock =
        fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock")).unwrap();
    let locked = |name: &str| -> Vec<String> {
        lock.split(&format!("name = \"{name}\"\nversion = \""))
            .skip(1)
            .filter_map(|rest| rest.split('"').next().map(String::from))
            .collect()
    };
    assert_eq!(
        locked("resvg"),
        [RESVG_CHECKED],
        "Cargo.lock holds another resvg; the SVG price transcribes resvg {RESVG_CHECKED}'s layer \
         bound. Recheck the new resvg's src/render.rs `render_group` and `render_layer` (the layer \
         bound under `inv_rest`, `fit_to_rect` to `max_bbox` and `needed_bbox`, the +2 px pad) and \
         src/lib.rs `max_filter_bbox` against crates/reprisesvg/src/lib.rs \
         `layer_bound`, `unrotation`, `stretched` and `Cost::group`, and against \
         `resvg_filter_layer` in {}; update them and the \"resvg 0.51\" notes there if they \
         differ, then set RESVG_CHECKED there",
        file!()
    );
    for name in ["filtra", "filtra_core", "filtra_kernels", "filtra_types"] {
        assert_eq!(
            locked(name),
            [FILTRA_CHECKED],
            "Cargo.lock holds another {name}; the SVG price's `Cost::filter` transcribes filtra \
             {FILTRA_CHECKED}'s src/plan/planner.rs, `Cost::blur` filtra_core's src/blur.rs, and \
             the work weights in crates/reprisesvg/src/lib.rs are filtra_kernels' \
             times. Recheck the plan and the blur's passes, rerun `svg_price_timings` in {} and \
             set FILTRA_CHECKED there",
            file!()
        );
    }
}

/// The wide region at 16 px: its canvas bound and region.
fn wide_region() -> (resvg::tiny_skia::IntRect, resvg::tiny_skia::Rect) {
    use resvg::tiny_skia::Rect;
    let bound = IntRect::from_xywh(-32, -32, 80, 80).unwrap();
    (bound, Rect::from_xywh(-1e5, -1e5, 2e5, 2e5).unwrap())
}

#[test]
fn a_steeply_skewed_filter_region_draws_smaller_or_is_refused() {
    // resvg stretches a skewed group's layer by about tan(angle) each way: 9000 px at 89.5 deg.
    assert_eq!(svg_side(&wide_filter_tree("skewX(0)"), 16, SVG_MAX_WORK), Ok(16));
    for angle in [88.0, 89.0, 89.5, 89.99, 89.9999] {
        let tree = wide_filter_tree(&format!("skewX({angle})"));
        assert!(
            !matches!(svg_side(&tree, 16, SVG_MAX_WORK), Ok(16)),
            "skewX({angle}) is not drawn at 16 px"
        );
    }
    let svg = budget_svg(&format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="-1e5" y="-1e5" width="2e5" height="2e5"><feFlood flood-color="#f00"/>{}</filter><g transform="skewX(89.5)"><g filter="url(#f)">{SHAPE}</g></g>"##,
        r#"<feColorMatrix type="saturate" values=".5"/>"#.repeat(3)
    ));
    assert!(drawn(svg.as_bytes(), 16).is_none());
}

#[test]
fn a_skewed_or_rotated_filter_region_is_priced_at_least_at_the_layer_resvg_draws() {
    // The price never falls as a skew steepens, so no angle between two priced ones slips by.
    let (bound, region) = wide_region();
    let covers = |transform: &str, ts: Transform| {
        let price = least_budget(&wide_filter_tree(transform), 16);
        if let Some((_, pixels, _)) = resvg_filter_layer(ts, region, bound) {
            assert!(price >= pixels * WIDE_FILTER_WORK, "{transform}: {price} covers {pixels} px");
        }
        price
    };
    for (kind, skew) in [
        ("skewX", Transform::from_row(1.0, 0.0, 1.0, 1.0, 0.0, 0.0)),
        ("skewY", Transform::from_row(1.0, 1.0, 0.0, 1.0, 0.0, 0.0)),
    ] {
        let mut last = 0.0;
        for step in 0..900 {
            let angle = step as f32 / 10.0;
            let tan = angle.to_radians().tan();
            let ts = Transform::from_row(1.0, skew.ky * tan, skew.kx * tan, 1.0, 0.0, 0.0);
            let price = covers(&format!("{kind}({angle})"), ts);
            assert!(
                price >= last * 0.998,
                "{kind}({angle}) costs {price}, at least the {last} of a shallower one"
            );
            last = price;
        }
    }
    for angle in 0..360 {
        let ts = Transform::from_rotate_at(angle as f32, 8.0, 8.0);
        covers(&format!("rotate({angle} 8 8)"), ts);
    }
}

#[test]
fn nested_skewed_filter_regions_are_priced_at_least_at_the_layers_resvg_draws() {
    // A skewed filtered group inside another stretches the bound again.
    let (bound, region) = wide_region();
    for angle in [10.0f32, 30.0, 45.0, 60.0, 70.0, 75.0, 80.0] {
        let tree = budget_tree(&format!(
            r##"<filter id="f" filterUnits="userSpaceOnUse" x="-1e5" y="-1e5" width="2e5" height="2e5"><feFlood/></filter><g transform="skewX({angle})"><g filter="url(#f)"><g transform="skewY({angle})"><g filter="url(#f)">{SHAPE}</g></g></g></g>"##
        ));
        let tan = angle.to_radians().tan();
        let outer = Transform::from_row(1.0, 0.0, tan, 1.0, 0.0, 0.0);
        let (bound, first, inside) = resvg_filter_layer(outer, region, bound).unwrap();
        let inner = inside.pre_concat(Transform::from_row(1.0, tan, 0.0, 1.0, 0.0, 0.0));
        let (_, second, _) = resvg_filter_layer(inner, region, bound).unwrap();
        let pixels = first + second;
        let price = least_budget(&tree, 16);
        assert!(
            price >= pixels * (18.0 + 8.0 + 1.0),
            "skewX then skewY({angle}): {price} covers {pixels} px"
        );
    }
}

#[test]
fn a_pattern_tile_rounded_up_prices_its_content_at_the_scale_resvg_draws_it() {
    // resvg rounds a tile of half a pixel to one and draws its content at twice the scale.
    let tree = budget_tree(&format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="20" height="20"><feFlood flood-color="#f00"/>{}</filter><pattern id="p" patternUnits="userSpaceOnUse" width="0.5" height="0.5"><g filter="url(#f)">{SHAPE}</g></pattern><rect width="16" height="16" fill="url(#p)"/>"##,
        r#"<feColorMatrix type="saturate" values=".5"/>"#.repeat(3)
    ));
    let pixels = 40.0 * 40.0;
    let price = least_budget(&tree, 16);
    assert!(price >= pixels * WIDE_FILTER_WORK, "{price} covers a {pixels} px layer");
}

#[test]
fn an_svg_picture_in_a_wide_layer_is_priced_with_the_layers_it_draws() {
    // resvg bounds the picture's layers by five times the pixmap it lands in.
    let picture = budget_svg(&format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="-1e5" y="-1e5" width="2e5" height="2e5"><feFlood/>{}</filter><g filter="url(#f)">{SHAPE}</g>"##,
        r#"<feComponentTransfer><feFuncR type="gamma" exponent="2"/></feComponentTransfer>"#
            .repeat(20)
    ));
    let href = data_url("image/svg+xml", picture.as_bytes());
    let at_canvas = budget_tree(&format!(r#"<image width="16" height="16" href="{href}"/>"#));
    assert_eq!(svg_side(&at_canvas, 16, SVG_MAX_WORK), Ok(16));
    let in_layer = budget_tree(&format!(
        r#"<filter id="o" filterUnits="userSpaceOnUse" x="-32" y="-32" width="80" height="80"><feOffset/></filter><g filter="url(#o)"><image x="-32" y="-32" width="80" height="80" href="{href}"/></g>"#
    ));
    let side = svg_side(&in_layer, 16, SVG_MAX_WORK).unwrap();
    assert!((4..16).contains(&side), "drawn between 4 and 15 px, not {side}");
}

#[test]
fn an_svg_whose_pixmaps_pass_the_size_limit_draws_smaller() {
    // A merge keeps each flood it stacks: 300 over five times a 48 px canvas take about 66 MiB.
    let floods: String =
        (0..300).map(|i| format!(r#"<feFlood flood-color="red" result="f{i}"/>"#)).collect();
    let nodes: String = (0..300).map(|i| format!(r#"<feMergeNode in="f{i}"/>"#)).collect();
    let floods = budget_tree(&format!(
        r##"<filter id="f" filterUnits="userSpaceOnUse" x="-32" y="-32" width="80" height="80">{floods}<feMerge>{nodes}</feMerge></filter><g filter="url(#f)">{SHAPE}</g>"##
    ));
    assert_eq!(svg_side(&floods, 16, SVG_MAX_WORK), Ok(16));
    assert_eq!(svg_over_budget(&floods, 48, f64::INFINITY), Some("pixmaps past the size limit"));
    let side = svg_side(&floods, 48, SVG_MAX_WORK).unwrap();
    assert!((12..48).contains(&side), "drawn between 12 and 47 px, not {side}");
}

#[test]
fn an_svg_whose_build_and_draw_together_pass_the_budget_is_refused() {
    let rects = |n| budget_svg(&r##"<rect width="16" height="16" fill="#f00"/>"##.repeat(n));
    assert!(drawn(rects(4_000).as_bytes(), 16).is_some());
    let many = rects(8_000);
    let tree =
        resvg::usvg::Tree::from_str(&many, &Default::default(), &Default::default()).unwrap();
    assert_eq!(svg_side(&tree, 16, SVG_MAX_WORK), Ok(16), "its draw alone fits");
    let (_, built) = parse_xml(&many, SVG_MAX_WORK).unwrap();
    assert!(built < SVG_MAX_WORK, "its build alone fits");
    assert!(drawn(many.as_bytes(), 16).is_none());
}

#[test]
fn an_svg_whose_pictures_build_past_the_budget_together_draws_the_last_blank() {
    let picture = |fill: &str| {
        let unused = "<g/>".repeat(10_000);
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="16"><defs>{unused}</defs><rect width="8" height="16" fill="{fill}"/></svg>"#
        )
    };
    let red = data_url("image/svg+xml", picture("red").as_bytes());
    let blue = data_url("image/svg+xml", picture("blue").as_bytes());
    let svg = budget_svg(&format!(
        r#"<image width="8" height="16" href="{red}"/><image x="8" width="8" height="16" href="{blue}"/>"#
    ));
    assert!(svg.len() < SVG_MAX_BYTES);
    let c = drawn(svg.as_bytes(), 16).expect("the icon draws");
    assert_eq!((c.get(4, 8), c.get(12, 8)), (0xFFFF_0000, 0));
}

#[test]
fn an_svg_usvg_would_build_too_much_from_is_refused_before_it_does() {
    // Each would become a tree of hundreds of thousands of nodes, in a second or more.
    let refused = |body: &str| parse_xml(&budget_svg(body), SVG_MAX_WORK).err();
    let why = Some(PAST_BUILD);
    let mut uses = String::from(r##"<rect id="g0" width="1" height="1"/>"##);
    for i in 1..=5 {
        let copies = format!(r##"<use xlink:href="#g{}"/>"##, i - 1).repeat(10);
        uses += &format!(r##"<g id="g{i}">{copies}</g>"##);
    }
    assert_eq!(refused(&uses), why);

    let mut patterns = format!(r##"<pattern id="p0" width="16" height="16">{SHAPE}</pattern>"##);
    for i in 1..=5 {
        let fills = format!(r##"<rect width="16" height="16" fill="url(#p{})"/>"##, i - 1);
        patterns += &format!(
            r##"<pattern id="p{i}" width="16" height="16">{}</pattern>"##,
            fills.repeat(10)
        );
    }
    assert_eq!(
        refused(&format!(r##"{patterns}<rect width="16" height="16" fill="url(#p5)"/>"##)),
        why
    );

    let masked = format!(
        r##"<mask id="m">{}</mask>{}"##,
        SHAPE.repeat(100),
        r##"<rect width="4" height="4" mask="url(#m)"/>"##.repeat(300)
    );
    assert_eq!(refused(&masked), why);

    let vertices = "L1 1L2 2".repeat(5_000);
    let markers = format!(
        r##"<marker id="m"><rect width="1" height="1"/><rect width="1" height="1"/></marker><path d="M0 0{vertices}" style="stroke:#000;marker-mid:url(#m)"/>"##
    );
    assert_eq!(refused(&markers), why);
    // `marker:none` among a style's declarations names no marker.
    let filled = format!(
        r##"<linearGradient id="g"><stop offset="0"/></linearGradient><path d="M0 0{vertices}" style="fill:url(#g);marker:none"/>"##
    );
    assert_eq!(refused(&filled), None);
    let marker = format!(r##"<marker id="m">{}</marker>"##, SHAPE.repeat(1_000));
    let marks = r##"stroke="#000" marker-mid="url(#m)" marker-end="url(#m)""##;
    for shape in [
        format!(r#"<path d="M0 0{}" {marks}/>"#, ".1".repeat(50_000)),
        format!(r#"<line x2="9" {marks}/>"#).repeat(3_000),
        format!(r#"<rect width="9" height="9" rx="1" {marks}/>"#).repeat(500),
    ] {
        assert_eq!(refused(&format!("{marker}{shape}")), why, "{shape:.60}");
    }

    // An arc becomes more curves the larger its radius is: one can fill the decoder's memory.
    let arc = |r: &str| format!(r#"<path d="M0 0A{r} {r} 0 1 0 {r} {r}"/>"#);
    let circles = |r: &str| format!(r#"<circle r="{r}"/>"#).repeat(1_000);
    let ellipses = r#"<ellipse rx="99%" ry="99%"/>"#.repeat(1_000);
    let nested = |open: &str, inside: &str, close: &str| {
        format!("{}{inside}{}", open.repeat(10), close.repeat(10))
    };
    for body in [
        arc("1e60"),
        arc(&"9".repeat(60)),
        circles("1e30"),
        format!(r#"<svg viewBox="0 0 1e18 1e18">{}</svg>"#, circles("1e14%")),
        nested(r#"<g font-size="999em">"#, &circles("9em"), "</g>"),
        nested(r#"<svg width="99999%" height="99999%">"#, &ellipses, "</svg>"),
        r#"<rect width="1e30" height="1e30" rx="1e30"/>"#.repeat(1_000),
    ] {
        assert_eq!(refused(&body), why, "{body:.60}");
    }
    assert_eq!(refused(&(arc("99").repeat(1_000) + &circles("50%"))), None);
}

#[test]
fn an_svg_whose_text_costs_past_the_budget_is_refused_before_usvg_reads_it() {
    let refused = |body: &str| parse_xml(&budget_svg(body), SVG_MAX_WORK).err();
    let sheet = |css: &str, body: &str| format!("<style>{css}</style>{body}");
    let nested = format!("{}{}", "<g>".repeat(40), "</g>".repeat(40));
    let groups = "<g/>".repeat(2_000);
    let lines = r##"<path d="M0 0H9" stroke="#000"/>"##.repeat(1_000);
    let defined = |content: &str| format!("<defs>{content}</defs>");
    let uses = r##"<use xlink:href="#x"/>"##.repeat(1_000);
    let numbered =
        |name: &str, n: usize| -> String { (0..n).map(|i| format!("{name}{i}='' ")).collect() };
    let dashes = "9 ".repeat(50_000);
    let blurs = "blur(0)".repeat(200);
    let declarations = "a:b;".repeat(50_000);
    let comments = "<!---->".repeat(100_000);
    let floods = "<feFlood/>".repeat(1_000);
    let copied = format!(r#"<g id="x">{comments}</g>"#) + &uses.repeat(8);
    let letters = "a".repeat(900_000);
    let spaces = " ".repeat(700_000);
    let fills = "url(#x)".repeat(6_000);
    for (what, body) in [
        ("comments in each copy", copied),
        ("text in each copy", defined(&format!(r#"<text id="x">{letters}</text>"#)) + &uses),
        (
            "text of a definition in each copy",
            format!(r#"<g id="x"><mask><text>{letters}</text></mask></g>{uses}"#),
        ),
        (
            "spaces before each part of a text",
            format!(
                r#"<text><tspan xml:space="preserve">{spaces}x</tspan>{}</text>"#,
                " <tspan> </tspan>".repeat(15_000)
            ),
        ),
        (
            "a path read for each reference past the budget",
            format!(
                r#"<svg fill="{fills}"><g style="{}"/><path id="x" d="{}"/></svg>"#,
                ":".repeat(11_000),
                "1 ".repeat(250_000)
            ),
        ),
        (
            "a long style above many elements",
            format!(r#"<g style="fill{spaces}">{}</g>"#, "<g/>".repeat(18_000)),
        ),
        (
            "ancestors for each combinator",
            sheet(&format!("a{}{{fill:red}}", " *".repeat(20)), &nested),
        ),
        ("declarations on each element", sheet(&format!("*{{{}}}", "x:y;".repeat(800)), &groups)),
        ("places a sheet does not read", sheet(&"a{!}".repeat(20_000), "")),
        (
            "a long value on each element",
            sheet(&format!("*{{stroke-dasharray:{}}}", &dashes[..7_000]), &lines),
        ),
        (
            "classes for each rule",
            sheet(
                &format!("{}.z{{fill:red}}", ".z,".repeat(500)),
                &format!(r#"<g class="{}"/>"#, "a ".repeat(100_000)),
            ),
        ),
        (
            "values for each rule",
            sheet(
                &format!("{}*{{fill:red}}", "[id~='z'],".repeat(500)),
                &format!(r#"<g id="{}"/>"#, "a ".repeat(100_000)),
            ),
        ),
        (
            "nodes before an element",
            sheet(&format!("{}g{{fill:red}}", "*+*,".repeat(500)), &format!("<g/>{comments}<g/>")),
        ),
        (
            "a long value in each copy",
            defined(&format!(r#"<g id="x" transform="{}"/>"#, "scale(1)".repeat(5_000))) + &uses,
        ),
        ("a long style", format!(r#"<g style="{declarations}"/>"#)),
        ("a long style in a definition", defined(&format!(r#"<g style="{declarations}"/>"#))),
        ("dashes in each child", format!(r#"<g stroke-dasharray="{dashes}">{lines}</g>"#)),
        (
            "dashes in each copy",
            format!(
                r##"<g id="y">{lines}</g><g stroke-dasharray="{dashes}"><use xlink:href="#y"/></g>"##
            ),
        ),
        ("filter functions", format!(r#"<g filter="{blurs}"/>"#).repeat(200)),
        ("filter functions in a sheet", sheet(&format!("*{{filter:{blurs}}}"), &groups[..800])),
        (
            "a filter each child inherits",
            format!(
                r##"<filter id="f">{floods}</filter><g filter="url(#f)">{}</g>"##,
                r#"<g filter="inherit"/>"#.repeat(100)
            ),
        ),
        ("many of one id", r#"<g id="a"/>"#.repeat(17) + r##"<g fill="url(#a)"/>"##),
        (
            "attributes in each copy",
            defined(&format!(r#"<g id="x" {}/>"#, numbered("a", 3_000))) + &uses,
        ),
    ] {
        let start = thread_time();
        assert!(refused(&body).is_some(), "{what}");
        assert!(thread_time() - start < 2e9, "{what}: past the decoder's deadline");
    }
    let spaces = format!(
        "<g {}>{}</g>",
        numbered("xmlns:a", 2_000).replace("''", "'b'"),
        r#"<g xmlns:b="b"/>"#.repeat(9_000)
    );
    for body in [format!("<g {}/>", numbered("a", 9_000)), spaces] {
        assert_eq!(refused(&body), Some("too many attributes or namespaces"), "{body:.40}");
    }
    // Before simplecss copies the declarations for each selector.
    let copied = format!("{}*{{{}}}", "*,".repeat(1_000), "a:b;".repeat(1_000));
    assert!(sheet_parse_work(&[copied]).is_infinite());

    let classes: String =
        (0..100).map(|i| format!(".a{i}{{fill:#123456;stroke:none;stroke-width:2}}")).collect();
    let shapes: String =
        (0..500).map(|i| format!(r#"<path class="a{}" d="M0 0H9V9z"/>"#, i % 100)).collect();
    assert_eq!(refused(&sheet(&classes, &shapes)), None);
}

#[test]
fn a_chain_of_markers_is_refused_however_its_names_are_written() {
    // usvg converts a marker once per vertex it is drawn at: 14 of 20 vertices make 18^14 parts.
    let refused = |body: &str| parse_xml(&budget_svg(body), SVG_MAX_WORK).err();
    let why = Some(PAST_BUILD);
    let d = format!("M0 0{}", "L1 1".repeat(19));
    let chain = |marker: &dyn Fn(usize) -> String, uses: &dyn Fn(usize) -> String| {
        let mut body = format!(r#"<marker id="m0"><path d="{d}"/></marker>"#);
        for k in 1..14 {
            let path = format!(r#"<path d="{d}" {}/>"#, uses(k - 1));
            body += &format!("{}{path}</marker>", marker(k));
        }
        body + &format!(r#"<path d="{d}" {}/>"#, uses(13))
    };
    let plain = |k: usize| format!(r#"<marker id="m{k}">"#);
    let attribute = |k: usize| format!(r##"marker-mid="url(#m{k})""##);
    assert_eq!(refused(&chain(&plain, &attribute)), why);

    let namespaced = |k: usize| format!(r#"<marker xmlns:a="urn:a" a:id="z{k}" id="m{k}">"#);
    assert_eq!(refused(&chain(&namespaced, &attribute)), why, "namespaced id first");
    for style in ["/**/marker-mid", "*marker-mid", " /* ; */ marker-mid /**/"] {
        let declared = |k: usize| format!(r##"style="{style}:url(#m{k})""##);
        assert_eq!(refused(&chain(&plain, &declared)), why, "{style}");
    }
}

#[test]
fn an_svg_whose_pictures_name_nested_groups_is_refused_before_usvg_builds_it() {
    // usvg searches each element an `<feImage>` names for loops: here 4000 rects 60 times.
    let refused = |body: &str| parse_xml(&budget_svg(body), SVG_MAX_WORK).err();
    let why = Some(PAST_BUILD);
    let rects = r#"<rect width="1" height="1"/>"#.repeat(4_000);
    let groups = |n: usize, inside: &str| {
        let open: String = (0..n).map(|i| format!(r#"<g id="g{i}">"#)).collect();
        format!("{open}{inside}{}", "</g>".repeat(n))
    };
    let pictures = |n: usize| {
        let named: String = (0..n).map(|i| format!(r##"<feImage xlink:href="#g{i}"/>"##)).collect();
        format!(r#"<filter id="f">{named}</filter>"#)
    };
    let unused = |n: usize| format!("<defs>{}</defs>{}", pictures(n), groups(60, &rects));
    assert_eq!(refused(&unused(1)), None);
    assert_eq!(refused(&unused(60)), why);
    // A picture can name a group its own filter stands in.
    let inside = format!("{}{rects}", pictures(60));
    assert_eq!(refused(&groups(60, &inside)), why);
}

#[test]
fn an_svg_nested_deeper_than_icons_nest_is_refused() {
    // usvg looks an inherited style up through all ancestors: here a third of a second.
    let nested = |depth: usize, rects: usize| {
        let (open, close) = ("<g>".repeat(depth), "</g>".repeat(depth));
        let rects = r#"<rect width="1" height="1"/>"#.repeat(rects);
        budget_svg(&format!("{open}{rects}{close}"))
    };
    assert!(drawn(nested(60, 1).as_bytes(), 16).is_some());
    let deep = nested(1000, 18_000);
    assert!(drawn(deep.as_bytes(), 16).is_none());
}

#[test]
fn parse_xml_refuses_references_nested_too_deep() {
    fn chain(defs: &str, levels: usize) -> String {
        let last = levels - 1;
        budget_svg(&format!(r##"{defs}<rect width="16" height="16" fill="url(#p{last})"/>"##))
    }
    fn pattern_defs(levels: usize, nest: usize) -> String {
        let mut s = format!(r##"<pattern id="p0" width="1" height="1">{SHAPE}</pattern>"##);
        for k in 1..levels {
            s += &format!(
                r##"<pattern id="p{k}" width="1" height="1">{}<rect width="9" height="9" fill="url(#p{})"/>{}</pattern>"##,
                "<g>".repeat(nest),
                k - 1,
                "</g>".repeat(nest)
            );
        }
        s
    }
    fn patterns(levels: usize, nest: usize) -> String {
        chain(&pattern_defs(levels, nest), levels)
    }
    fn shared_ids(levels: usize) -> String {
        let empty: String = (0..levels).map(|k| format!(r##"<pattern id="p{k}"/>"##)).collect();
        chain(&(empty + &pattern_defs(levels, 0)), levels)
    }
    fn spaced_hrefs(levels: usize) -> String {
        let mut s = format!(r##"<pattern id="p0" width="1" height="1">{SHAPE}</pattern>"##);
        for k in 1..levels {
            s += &format!(
                r##"<pattern id="p{k}" href=" #c{k}"/><pattern id="c{k}" width="1" height="1"><rect width="9" height="9" fill="url(#p{})"/></pattern>"##,
                k - 1
            );
        }
        chain(&s, levels)
    }
    fn inherited(levels: usize, attr: &str, tag: &str) -> String {
        let shape = r##"<path d="M1 1L9 9"/>"##;
        let mut s = format!(r##"<{tag} id="d0">{shape}</{tag}>"##);
        for k in 1..levels {
            s += &format!(
                r##"<g {attr}="url(#d{})"><{tag} id="d{k}" width="1" height="1">{shape}</{tag}></g>"##,
                k - 1
            );
        }
        let last = levels - 1;
        budget_svg(&format!(r##"{s}<path d="M1 1L9 9" {attr}="url(#d{last})"/>"##))
    }
    fn masks(levels: usize) -> String {
        let mut s = format!(r##"<mask id="m0">{SHAPE}</mask>"##);
        for k in 1..levels {
            s += &format!(r##"<mask id="m{k}"><g mask="url(#m{})">{SHAPE}</g></mask>"##, k - 1);
        }
        let last = levels - 1;
        budget_svg(&format!(r##"{s}<g mask="url(#m{last})">{SHAPE}</g>"##))
    }
    fn pictures(levels: usize) -> String {
        let mut s = r##"<filter id="f0"><feFlood flood-color="#f00"/></filter>"##.to_string();
        for k in 1..levels {
            s += &format!(
                r##"<filter id="f{k}"><feImage href="#g{k}"/></filter><g id="g{k}" filter="url(#f{})">{SHAPE}</g>"##,
                k - 1
            );
        }
        let last = levels - 1;
        budget_svg(&format!(r##"<defs>{s}</defs><g filter="url(#f{last})">{SHAPE}</g>"##))
    }
    fn used_patterns(levels: usize) -> String {
        let mut s = format!(r##"<pattern id="p0" width="1" height="1">{SHAPE}</pattern>"##);
        for k in 1..levels {
            s += &format!(
                r##"<pattern id="p{k}" width="1" height="1"><use href="#u{k}"/></pattern><g id="u{k}"><rect width="9" height="9" fill="url(#p{})"/></g>"##,
                k - 1
            );
        }
        chain(&format!("<defs>{s}</defs>"), levels)
    }
    fn clips(levels: usize) -> String {
        let mut s = format!(r##"<clipPath id="c0">{SHAPE}</clipPath>"##);
        for k in 1..levels {
            s += &format!(
                r##"<clipPath id="c{k}" clip-path="url(#c{})">{SHAPE}</clipPath>"##,
                k - 1
            );
        }
        let last = levels - 1;
        budget_svg(&format!(r##"{s}<g clip-path="url(#c{last})">{SHAPE}</g>"##))
    }
    fn styled(levels: usize, lead: &str, between: &str) -> String {
        let mut css = lead.to_string();
        let mut s = format!(r##"<pattern id="p0" width="1" height="1">{SHAPE}</pattern>"##);
        for k in 1..levels {
            if k > 1 {
                css += between;
            }
            css += &format!(".c{k}{{fill:url(#p{})}}", k - 1);
            s += &format!(
                r##"<pattern id="p{k}" width="1" height="1"><rect class="c{k}" width="9" height="9"/></pattern>"##
            );
        }
        let last = levels - 1;
        budget_svg(&format!(
            r##"<style>{css}</style>{s}<rect width="16" height="16" fill="url(#p{last})"/>"##
        ))
    }
    fn gradients(n: usize) -> String {
        let (mut css, mut s) = (String::new(), String::new());
        for k in 0..n {
            css += &format!(".st{k}{{fill:url(#g{k});}}");
            s += &format!(
                r##"<linearGradient id="g{k}"><stop offset="0"/><stop offset="1" stop-color="#fff"/></linearGradient><rect class="st{k}" width="9" height="9"/>"##
            );
        }
        budget_svg(&format!("<style>{css}</style><g>{s}</g>"))
    }
    fn clipped_gradients(n: usize) -> String {
        let (mut css, mut s) = (String::new(), String::new());
        for k in 0..n {
            css += &format!(".st{k}{{fill:url(#g{k});}}");
            s += &format!(
                r##"<linearGradient id="g{k}"><stop offset="0"/></linearGradient><clipPath id="c{k}">{SHAPE}</clipPath><rect class="st{k}" clip-path="url(#c{k})" width="9" height="9"/>"##
            );
        }
        budget_svg(&format!("<style>{css}</style><g>{s}</g>"))
    }
    let accepted = |svg: &str| parse_xml(svg, SVG_MAX_WORK).is_ok();
    assert!(!accepted(&patterns(600, 0)));
    assert!(!accepted(&clips(2_500)));
    assert!(!accepted(&patterns(32, 58)), "32 patterns nested 58 deep are refused");
    assert!(!accepted(&styled(60, "", "")), "60 patterns a style chains are refused");
    assert!(
        !accepted(&styled(60, "<!---->", "")),
        "60 patterns a style chains after a comment are refused"
    );
    assert!(
        !accepted(&styled(60, "", "<!---->")),
        "60 patterns a style chains between comments are refused"
    );
    assert!(
        !accepted(&shared_ids(600)),
        "600 patterns each sharing its id with an empty pattern are refused"
    );
    assert!(
        !accepted(&spaced_hrefs(600)),
        "600 patterns named through an href with spaces are refused"
    );
    for (attr, tag) in [
        ("fill", "pattern"),
        ("stroke", "pattern"),
        ("marker-start", "marker"),
        ("marker-mid", "marker"),
        ("marker-end", "marker"),
    ] {
        assert!(
            !accepted(&inherited(600, attr, tag)),
            "600 of {tag} each inside a group whose {attr} names the one before are refused"
        );
    }
    let context = format!(
        r##"<pattern id="p" width="1" height="1">{SHAPE}</pattern><marker id="m"><path d="M0 0L1 1" fill="context-fill"/></marker><path d="M1 1L9 9" fill="url(#p)" marker-start="url(#m)"/>"##
    );
    assert!(
        !accepted(&budget_svg(&context)),
        "a marker's context paint beside a pattern is refused"
    );
    assert!(accepted(&patterns(10, 0)));
    assert!(accepted(&clips(10)));
    assert!(accepted(&patterns(2, 58)), "2 patterns nested 58 deep are accepted");
    assert!(accepted(&styled(6, "", "")), "6 patterns a style chains are accepted");
    assert!(accepted(&gradients(30)), "30 gradients a style names are accepted");
    assert!(
        accepted(&clipped_gradients(30)),
        "30 clip paths beside 30 gradients a style names are accepted"
    );
    let longest = |chain: &dyn Fn(usize) -> String| {
        (2..).take_while(|&n| accepted(&chain(n))).last().unwrap()
    };
    let flat = |n| patterns(n, 0);
    let nested = |n| patterns(n, 58);
    let css = |n| styled(n, "", "");
    let filled = |n| inherited(n, "fill", "pattern");
    let marked = |n| inherited(n, "marker-start", "marker");
    let masked = |n| masks(n);
    let pictured = |n| pictures(n);
    let used = |n| used_patterns(n);
    for svg in [
        flat(longest(&flat)),
        nested(longest(&nested)),
        clips(longest(&clips)),
        css(longest(&css)),
        filled(longest(&filled)),
        marked(longest(&marked)),
        masked(longest(&masked)),
        pictured(longest(&pictured)),
        used(longest(&used)),
    ] {
        let svg = svg.clone();
        let drew = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || drawn(svg.as_bytes(), 16).is_some())
            .unwrap()
            .join()
            .unwrap();
        assert!(drew, "the deepest references accepted draw on a 512 KiB stack");
    }
}

#[test]
fn parse_xml_refuses_a_link_back_into_an_element_being_priced() {
    // The pricing walk reads links usvg ignores, so a loop it meets need not be one usvg cuts.
    let refused = |body: &str| parse_xml(&budget_svg(body), SVG_MAX_WORK).is_err();
    let deep = |inside: &str| format!("{}{inside}{}", "<g>".repeat(58), "</g>".repeat(58));
    let named: String = (1..=100).map(|k| format!(" url(#c{k})")).collect();
    let mut nested = format!(
        r##"<g data-x="{named}"/><pattern id="p0" width="1" height="1">{SHAPE}</pattern>"##
    );
    let mut used = nested.clone();
    for k in 1..=100 {
        let rect = format!(r##"<rect width="9" height="9" fill="url(#p{})"/>"##, k - 1);
        let group = format!(r##"<g id="c{k}" data-y="url(#p{k})">{}</g>"##, deep(&rect));
        nested += &format!(r##"<pattern id="p{k}" width="1" height="1">{group}</pattern>"##);
        used += &format!(
            r##"<pattern id="p{k}" width="1" height="1"><use href="#c{k}"/></pattern><defs>{group}</defs>"##
        );
    }
    let fill = r##"<rect width="16" height="16" fill="url(#p100)"/>"##;
    assert!(
        refused(&format!("{nested}{fill}")),
        "100 patterns whose groups name them back are refused"
    );
    assert!(
        refused(&format!("{used}{fill}")),
        "100 patterns whose used groups name them back are refused"
    );
    let rects = r#"<rect width="1" height="1"/>"#.repeat(8_000);
    let masked = r##"<rect width="9" height="9" mask="url(#m)"/>"##.repeat(5_000);
    let mask = format!(
        r##"<g data-x="url(#c)"/><mask id="m"><g id="c" data-y="url(#m)">{rects}</g></mask>{masked}"##
    );
    assert!(refused(&mask), "a mask whose group names it back is refused");
}

#[test]
fn parse_xml_refuses_a_text_reference() {
    let body = r##"<text id="t">text</text><text><tref href="#t"/></text>"##;
    assert_eq!(parse_xml(&budget_svg(body), SVG_MAX_WORK).err(), Some("a text reference"));
}

#[test]
fn a_marker_too_deep_to_price_on_a_shape_without_vertices_is_refused() {
    let deep = format!("{}{SHAPE}{}", "<g>".repeat(1100), "</g>".repeat(1100));
    let body = format!(
        r##"<marker id="m">{deep}</marker><rect width="1" height="1" marker-start="url(#m)"/>"##
    );
    assert_eq!(parse_xml(&budget_svg(&body), SVG_MAX_WORK).err(), Some(PAST_BUILD));
}

#[test]
fn an_svg_past_the_byte_cap_is_refused_before_it_is_parsed() {
    let head = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16"/>"##;
    assert!(drawn(format!("{head}</svg>").as_bytes(), 16).is_some());
    let padded = format!("{head}{}</svg>", " ".repeat(SVG_MAX_BYTES));
    assert!(drawn(padded.as_bytes(), 16).is_none());
}

#[test]
fn an_svg_does_not_read_the_files_it_names() {
    let png = std::env::temp_dir().join(format!("reprisesvg-{}-secret.png", std::process::id()));
    fs::write(&png, png_bytes(2, 2, &[0, 0, 255, 255].repeat(4))).unwrap();
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><image xlink:href="{}" width="4" height="4"/></svg>"##,
        png.display()
    );
    let c = drawn(svg.as_bytes(), 4).unwrap();
    fs::remove_file(&png).unwrap();
    assert!(c.pixels.iter().all(|&px| px == 0), "the file's pixels leaked in");
}

#[test]
fn an_icon_costing_what_user_trash_full_does_draws_at_96_px() {
    // Adwaita's user-trash-full costs about 28e6 work at 96 px, the 48 px desktop at scale 2.
    let svg = trash_shaped(47, 95);
    let (_, built) = parse_xml(&svg, SVG_MAX_WORK).unwrap();
    let tree = resvg::usvg::Tree::from_str(&svg, &Default::default(), &Default::default()).unwrap();
    assert!(
        svg_over_budget(&tree, 96, 45e6 - built).is_some(),
        "its build and draw pass 45e6 together"
    );
    assert_eq!(svg_side(&tree, 96, SVG_MAX_WORK - built), Ok(96));
}

/// An icon shaped as Adwaita's user-trash-full: masks whose content is a recoloured layer, and
/// paths under clip paths, on a 128-unit canvas.
fn trash_shaped(masks: usize, clips: usize) -> String {
    let mut body = String::from(
        r#"<filter id="a" width="100%" height="100%" x="0%" y="0%"><feColorMatrix in="SourceGraphic" values="0 0 0 0 1 0 0 0 0 1 0 0 0 0 1 0 0 0 1 0"/></filter>"#,
    );
    for i in 0..masks {
        body += &format!(
            r##"<mask id="m{i}"><g filter="url(#a)"><rect width="128" height="128" fill-opacity="0.2"/></g></mask><g mask="url(#m{i})"><path d="M20 20h88v88H20z" fill="#3d3846"/></g>"##
        );
    }
    for i in 0..clips {
        body += &format!(
            r##"<clipPath id="c{i}"><rect width="192" height="152"/></clipPath><g clip-path="url(#c{i})"><path d="M30 40h60v50H30z" fill="#9a9996"/></g>"##
        );
    }
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128">{body}</svg>"#)
}
