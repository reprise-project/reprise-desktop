use super::*;
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::theme::{FontConfig, Theme};

use crate::pins::fnv;

fn facts() -> Facts {
    Facts {
        name: "Report & notes.dat".into(),
        kind: "DAT File".into(),
        size: Some("12.0 KB".into()),
        modified: "10/3/2026 4:05 PM".into(),
    }
}

/// A 120 x 80 picture: red to blue across, opaque.
fn picture(scale: i32) -> Canvas {
    let (w, h) = (120 * scale as u32, 80 * scale as u32);
    let px = (0..w * h)
        .map(|i| {
            let x = i % w;
            let r = 255 - x * 255 / w;
            0xFF00_0000 | r << 16 | (x * 255 / w)
        })
        .collect();
    Canvas::from_pixels(w, h, px).at_scale(scale)
}

fn icon() -> Rc<Canvas> {
    let mut c = Canvas::new(ICON_PX as u32, ICON_PX as u32);
    c.fill_rect(
        Rect::new(8, 4, 32, 40),
        crate::theme::Color::rgb(0x30, 0x60, 0xC0),
    );
    Rc::new(c)
}

fn metrics(theme: &Theme) -> Metrics {
    let mut m = Metrics {
        bars_always: false,
        ..Metrics::default()
    };
    m.follow_look(&theme.look.controls_at_100());
    m
}

#[test]
fn types_route_to_picture_text_font_or_a_sniff() {
    assert_eq!(route(Some("image/png")), Route::Picture);
    assert_eq!(route(Some("image/jpeg")), Route::Picture);
    assert_eq!(
        route(Some("image/svg+xml")),
        Route::Text,
        "SVG is text no decoder reads"
    );
    assert_eq!(route(Some("text/plain")), Route::Text);
    assert_eq!(route(Some("text/x-rust")), Route::Text);
    assert_eq!(route(Some("application/json")), Route::Text);
    assert_eq!(route(Some("application/x-shellscript")), Route::Text);
    assert_eq!(route(Some("application/xhtml+xml")), Route::Text);
    assert_eq!(route(Some("font/ttf")), Route::Font);
    assert_eq!(route(Some("font/collection")), Route::Font);
    assert_eq!(route(Some("application/x-font-otf")), Route::Font);
    assert_eq!(route(Some("application/pdf")), Route::Other);
    assert_eq!(route(Some("application/zip")), Route::Other);
    assert_eq!(route(None), Route::Other);
}

#[test]
fn a_sniff_takes_utf8_without_nul_and_forgives_a_cut_last_character() {
    assert!(looks_text(b"fn main() {}\n"));
    assert!(looks_text("caf\u{e9}".as_bytes()));
    assert!(
        looks_text(&"caf\u{e9}".as_bytes()[..4]),
        "the read cut the é in two"
    );
    assert!(!looks_text(b"PK\x03\x04\0\0"));
    assert!(!looks_text(b"\xff\xfe a"));
    assert!(looks_text(b""));
    assert_eq!(text_of(&"ab\u{e9}".as_bytes()[..3]), "ab");
    assert_eq!(text_of(b"a\xffb"), "a\u{fffd}b");
}

#[test]
fn space_and_escape_close_enter_opens_and_the_arrows_step() {
    assert_eq!(key(keysym::SPACE, false, false), Action::Close);
    assert_eq!(key(keysym::ESCAPE, false, false), Action::Close);
    assert_eq!(key(keysym::RETURN, false, false), Action::Open);
    assert_eq!(key(keysym::KP_ENTER, false, false), Action::Open);
    assert_eq!(key(keysym::LEFT, false, false), Action::Step(-1));
    assert_eq!(key(keysym::UP, false, false), Action::Step(-1));
    assert_eq!(key(keysym::RIGHT, false, false), Action::Step(1));
    assert_eq!(key(keysym::DOWN, false, false), Action::Step(1));
    assert_eq!(key(keysym::HOME, false, false), Action::Step(i64::MIN / 2));
    assert_eq!(key(keysym::END, false, false), Action::Step(i64::MAX / 2));
    assert_eq!(key(keysym::PAGE_DOWN, false, false), Action::Page(1));
    assert_eq!(key(keysym::PAGE_UP, false, false), Action::Page(-1));
    assert_eq!(key(keysym::END, true, false), Action::Page(i64::MAX / 2));
    assert_eq!(key(keysym::LEFT, true, false), Action::None);
    assert_eq!(
        key(keysym::RETURN, false, true),
        Action::None,
        "Alt+Enter is not Open"
    );
    assert_eq!(key('a' as u32, false, false), Action::None);
    assert_eq!(key('c' as u32, true, false), Action::Copy);
    assert_eq!(key('a' as u32, true, false), Action::SelectAll);
    assert_eq!(key('A' as u32, true, false), Action::SelectAll);
}

#[test]
fn select_all_takes_the_whole_text_for_a_copy() {
    let mut qv = FilePreview::new(facts(), None);
    assert!(!qv.select_all(), "no text to select on the card");
    qv.set_body(Body::Text(MultiEdit::new("alpha\nbeta")));
    assert!(qv.select_all());
    assert_eq!(qv.copy().as_deref(), Some("alpha\nbeta"));
    assert!(!qv.select_all(), "already all selected");
}

/// The preview's text with its selection, in the pane at `r`, on a canvas holding `preedit`.
fn pane_with_selection(c: &mut Canvas, preedit: Option<crate::textedit::Preedit>) {
    let text = TextRenderer::stub(13, |_| 8);
    let theme = Theme::default();
    let m = metrics(&theme);
    let mut qv = FilePreview::new(facts(), None);
    qv.set_body(Body::Text(MultiEdit::new("alpha beta\ngamma")));
    qv.select_all();
    c.set_preedit(preedit);
    draw_pane(
        c,
        &theme.paint(),
        &text,
        11,
        &text,
        &m,
        &qv,
        Rect::new(0, 0, 200, 120),
    );
}

#[test]
fn the_preview_text_takes_no_preedit_and_reports_no_spot() {
    let mut plain = Canvas::new(200, 120);
    pane_with_selection(&mut plain, None);
    assert_eq!(
        plain.take_spot(),
        None,
        "the input method stays off the preview"
    );
    let mut composing = Canvas::new(200, 120);
    pane_with_selection(
        &mut composing,
        crate::textedit::Preedit::new("hao".into(), 3, 3),
    );
    assert_eq!(composing.take_spot(), None);
    assert!(
        composing.pixels == plain.pixels,
        "a composition draws in the focused field, not in the preview"
    );
}

#[test]
fn a_focused_field_keeps_its_spot_when_the_pane_draws_after_it() {
    let text = TextRenderer::stub(13, |_| 8);
    let theme = Theme::default();
    let mut c = Canvas::new(200, 160);
    let field = crate::textedit::TextEdit::new("C:\\", false);
    let inner = Rect::new(2, 2, 196, 18);
    crate::look::widgets::draw_edit_text(
        &mut c,
        &text,
        &field,
        inner,
        11,
        &theme.paint(),
        Caret::Shown,
        0,
    );
    let mut alone = c.clone();
    let want = alone.take_spot().expect("a focused field reports");
    pane_with_selection(&mut c, None);
    assert_eq!(
        c.take_spot(),
        Some(want),
        "the field's spot, not the pane's"
    );
}

#[test]
fn the_window_fits_its_body_inside_the_work_areas_share() {
    let text = TextRenderer::stub(13, |_| 8);
    let m = Metrics {
        line_h: 13,
        bar: 16,
        ..Metrics::default()
    };
    let mut qv = FilePreview::new(facts(), None);
    assert_eq!(qv.size(&text, &m, (1344, 756)), CARD);

    qv.set_body(Body::Picture(picture(1)));
    assert_eq!(
        qv.size(&text, &m, (1344, 756)),
        MIN_PICTURE,
        "a small one held to the least"
    );
    qv.set_body(Body::Picture(Canvas::new(400, 300)));
    assert_eq!(
        qv.size(&text, &m, (1344, 756)),
        (400 + 2 * PAD, 300 + 2 * PAD)
    );
    qv.set_body(Body::Picture(Canvas::new(2000, 1500)));
    assert_eq!(
        qv.size(&text, &m, (1344, 756)),
        (1344, 756),
        "held to the share"
    );

    qv.set_body(Body::Text(MultiEdit::new("a\nb")));
    let w = TEXT_COLS * 8 + 6 + 16 + 2 * PAD;
    let h = TEXT_ROWS * 13 + 6 + 16 + 2 * PAD;
    assert_eq!(qv.size(&text, &m, (1344, 756)), (w, h));
    assert_eq!(qv.size(&text, &m, (500, 300)), (500, 300));
}

#[test]
fn a_picture_centres_and_shrinks_into_a_smaller_window() {
    let pic = picture(1);
    assert_eq!(
        picture_rect(&pic, Rect::new(0, 0, 200, 120)),
        Rect::new(40, 20, 120, 80)
    );
    assert_eq!(
        picture_rect(&pic, Rect::new(0, 0, 76, 200)),
        Rect::new(8, 80, 60, 40),
        "fitted inside the margin, aspect kept"
    );
}

#[test]
fn text_scrolls_by_wheel_page_and_end_but_a_picture_does_not() {
    let text = TextRenderer::stub(13, |_| 8);
    let m = Metrics {
        line_h: 13,
        bars_always: false,
        ..Metrics::default()
    };
    let r = Rect::new(0, 0, 400, 13 * 10 + 6 + 2 * PAD);
    let doc: Vec<String> = (0..100).map(|i| format!("line {i}")).collect();
    let mut qv = FilePreview::new(facts(), None);
    qv.set_body(Body::Text(MultiEdit::new(&doc.join("\n"))));
    let rows = qv.text_layout(&text, &m, r).expect("text").rows;

    assert!(qv.scroll(3, &text, &m, r));
    assert_eq!(qv.view.top, 3);
    assert!(qv.page(1, &text, &m, r));
    assert_eq!(qv.view.top, 3 + rows);
    assert!(qv.page(i64::MAX / 2, &text, &m, r));
    assert_eq!(qv.view.top, 100 - rows, "the last line at the bottom");
    assert!(!qv.scroll(1, &text, &m, r));
    assert!(qv.page(i64::MIN / 2, &text, &m, r));
    assert_eq!(qv.view.top, 0);

    qv.set_body(Body::Picture(picture(1)));
    assert!(!qv.scroll(3, &text, &m, r));
}

#[test]
fn a_drag_over_the_text_selects_it_and_the_release_offers_it_once() {
    let text = TextRenderer::stub(13, |_| 8);
    let m = Metrics {
        line_h: 13,
        bars_always: false,
        ..Metrics::default()
    };
    let r = Rect::new(0, 0, 400, 13 * 10 + 6 + 2 * PAD);
    let mut qv = FilePreview::new(facts(), None);
    qv.set_body(Body::Text(MultiEdit::new("alpha beta\ngamma")));
    let inner = qv.text_layout(&text, &m, r).expect("text").inner;
    let at = |col: i32, row: i32| (inner.x + 1 + col * 8, inner.y + 1 + row * 13 + 6);

    qv.press(at(6, 0), false, &text, &m, r);
    assert_eq!(qv.copy(), None, "a click selects nothing");
    assert!(qv.motion(at(3, 1), &text, &m, r));
    assert_eq!(qv.copy().as_deref(), Some("beta\ngam"));
    assert_eq!(qv.release().as_deref(), Some("beta\ngam"));
    assert!(
        !qv.motion(at(0, 0), &text, &m, r),
        "the release ends the drag"
    );
    assert_eq!(qv.release(), None, "offered once");

    assert!(qv.press(at(10, 0), true, &text, &m, r), "Shift extends");
    assert_eq!(qv.release().as_deref(), Some("beta"));
}

/// The picture, the text box and the card in each interface at 1 and 2.
#[test]
fn the_preview_is_pinned_per_interface_body_and_scale() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let doc = "fn main() {\n    println!(\"Reprise\");\n}\n\n// a second paragraph\tand a tab";
    let mut got = Vec::new();
    for (name, i) in [
        ("classic", Interface::Classic),
        ("blue", Interface::Blue),
        ("glass", Interface::Glass),
    ] {
        let mut theme = theme_for(i);
        let m = metrics(&theme);
        for s in [1, 2] {
            theme.look = theme.look.at_scale(s);
            let p = theme.paint();
            let bodies = [
                ("picture", Body::Picture(picture(s))),
                ("text", Body::Text(MultiEdit::new(doc))),
                ("card", Body::Card),
            ];
            for (body_name, body) in bodies {
                let mut qv = FilePreview::new(facts(), Some(icon()));
                qv.set_body(body);
                let (w, h) = qv.size(&text, &m, (320, 160));
                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                let r = Rect::new(0, 0, w, h);
                draw(&mut c, &p, &text, 11, &text, &m, &qv, r);
                assert_eq!(
                    c.get(1, 1) | 0xFF00_0000,
                    p.cs.button_face.argb() | 0xFF00_0000,
                    "{name} {body_name} @{s}: the face behind it"
                );
                got.push((format!("{name} {body_name} @{s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("filepreview", &got);
    let distinct: std::collections::HashSet<_> = got.iter().map(|g| g.1).collect();
    assert_eq!(distinct.len(), got.len(), "every state draws apart");
}

#[test]
fn the_picture_lands_centred_and_the_card_draws_its_icon() {
    let theme = Theme::default();
    let p = theme.paint();
    let text = TextRenderer::stub(11, |_| 6);
    let m = metrics(&theme);
    let mut qv = FilePreview::new(facts(), Some(icon()));
    qv.set_body(Body::Picture(picture(1)));
    let r = Rect::new(0, 0, 200, 120);
    let mut c = Canvas::new(200, 120);
    draw(&mut c, &p, &text, 11, &text, &m, &qv, r);
    assert_eq!(c.get(40, 20), picture(1).get(0, 0), "the picture's corner");
    assert_eq!(
        c.get(39, 20) | 0xFF00_0000,
        p.cs.button_face.argb() | 0xFF00_0000
    );

    qv.set_body(Body::Card);
    let mut c = Canvas::new(CARD.0 as u32, CARD.1 as u32);
    draw(
        &mut c,
        &p,
        &text,
        11,
        &text,
        &m,
        &qv,
        Rect::new(0, 0, CARD.0, CARD.1),
    );
    let (at, _) = card_layout(Rect::new(0, 0, CARD.0, CARD.1), 4);
    assert_eq!(c.get(at.x + 20, at.y + 20), icon().get(20, 20));
}

#[test]
fn the_card_names_the_file_and_each_fact_to_a_reader() {
    let qv = FilePreview::new(facts(), None);
    let text = TextRenderer::stub(13, |_| 8);
    let mut tree = Tree::window("Report & notes.dat", CARD);
    access(
        &mut tree,
        access::ROOT,
        &qv,
        &text,
        &Metrics::default(),
        Rect::new(0, 0, CARD.0, CARD.1),
    );
    let values: Vec<String> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::Label)
        .filter_map(|(_, n)| n.value().map(str::to_string))
        .collect();
    assert_eq!(
        values,
        [
            "Report & notes.dat",
            "Type: DAT File",
            "Size: 12.0 KB",
            "Modified: 10/3/2026 4:05 PM"
        ]
    );
}

/// The pane's note, picture and text on the window colour in Glass light and dark at 1 and 2.
#[test]
fn the_pane_is_pinned_per_body_mode_and_scale() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let mut got = Vec::new();
    for mode in crate::glass::Mode::ALL {
        let g = crate::glass::Settings {
            mode,
            ..Default::default()
        };
        let mut theme =
            crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        let m = metrics(&theme);
        for s in [1, 2] {
            theme.look = theme.look.at_scale(s);
            let p = theme.paint();
            let bodies = [
                ("note", Body::Note("Select a file to preview.".into())),
                ("blank", Body::Note(String::new())),
                ("picture", Body::Picture(picture(s))),
                ("text", Body::Text(MultiEdit::new("one\ntwo"))),
            ];
            for (body_name, body) in bodies {
                let mut qv = FilePreview::new(facts(), Some(icon()));
                qv.set_body(body);
                let r = Rect::new(0, 0, 200, 240);
                let mut c = Canvas::with_scale(200, 240, s);
                draw_pane(&mut c, &p, &text, 11, &text, &m, &qv, r);
                assert_eq!(
                    c.get(1, 1),
                    p.cs.window.argb(),
                    "{mode:?} {body_name} @{s}: the window colour behind it"
                );
                got.push((format!("{mode:?} {body_name} @{s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("filepreview_pane", &got);
}

#[test]
fn a_pane_note_reads_as_a_label_and_leaves_the_focus() {
    let text = TextRenderer::load(&FontConfig::default());
    let m = metrics(&Theme::default());
    let mut qv = FilePreview::new(facts(), None);
    qv.set_body(Body::Note("No preview available.".into()));
    let mut t = Tree::window("Explorer", (200, 200));
    let r = Rect::new(0, 0, 200, 200);
    assert_eq!(
        access_pane(&mut t, crate::access::ROOT, &qv, &text, &m, r),
        None
    );
    let labels: Vec<_> = t
        .nodes()
        .filter_map(|(_, n)| n.value().map(str::to_string))
        .collect();
    assert_eq!(labels, ["No preview available."]);
    qv.set_body(Body::Text(MultiEdit::new("text")));
    let mut t = Tree::window("Explorer", (200, 200));
    assert!(access_pane(&mut t, crate::access::ROOT, &qv, &text, &m, r).is_some());
}

#[test]
fn a_shrunk_picture_is_made_once_per_size_and_scale() {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let m = metrics(&theme);
    let p = theme.paint();
    let mut qv = FilePreview::new(facts(), None);
    qv.set_body(Body::Picture(picture(1)));
    let small = Rect::new(0, 0, 80, 60);
    let mut c = Canvas::new(80, 60);
    draw_pane(&mut c, &p, &text, 11, &text, &m, &qv, small);
    let key = |qv: &FilePreview| qv.fitted.borrow().as_ref().map(|(k, _)| *k);
    let first = key(&qv).expect("shrunk once");
    let ptr = qv.fitted.borrow().as_ref().map(|(_, c)| c.pixels.as_ptr());
    draw_pane(&mut c, &p, &text, 11, &text, &m, &qv, small);
    assert_eq!(
        qv.fitted.borrow().as_ref().map(|(_, c)| c.pixels.as_ptr()),
        ptr,
        "reused"
    );
    let mut big = Canvas::new(100, 80);
    draw_pane(
        &mut big,
        &p,
        &text,
        11,
        &text,
        &m,
        &qv,
        Rect::new(0, 0, 100, 80),
    );
    assert_ne!(key(&qv), Some(first), "made again for a new size");
    qv.set_body(Body::Note(String::new()));
    assert_eq!(key(&qv), None, "a new body drops it");
}

/// A one-grey file-type icon on a dark card takes window text, at scale 1 and 2.
#[test]
fn a_dark_symbolic_icon_takes_window_text_on_a_dark_card() {
    use crate::icon::testing::{dark_glyph_hash, dark_themes};
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let mut got = Vec::new();
    for (name, mut theme) in dark_themes() {
        let m = metrics(&theme);
        for s in [1, 2] {
            theme.look = theme.look.at_scale(s);
            let p = theme.paint();
            let drawn = |icon: Canvas| {
                let mut qv = FilePreview::new(facts(), Some(Rc::new(icon)));
                qv.set_body(Body::Card);
                let (w, h) = qv.size(&text, &m, (320, 160));
                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                draw(&mut c, &p, &text, 11, &text, &m, &qv, Rect::new(0, 0, w, h));
                c
            };
            let hash = dark_glyph_hash(&format!("{name} @{s}"), ICON_PX * s, s, drawn);
            got.push((format!("{name} {s}"), hash));
        }
    }
    crate::pins::check("controls/filepreview_dark_icon", &got);
}
