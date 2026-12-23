use super::*;

/// A label wider than its column in the font drawn moves the field after it over, which
/// keeps its right edge; hits and `rect` follow the draw. Text that fits moves nothing.
#[test]
fn a_label_wider_than_its_column_moves_the_field_after_it() {
    let theme = Theme::default();
    let text = TextRenderer::stub(11, |_| 8);
    let form = |label: &str| {
        Form::new(vec![
            Item::label_at("l", 10, 14, 40, label),
            Item::edit("e", Rect::new(54, 10, 100, 20), "", true),
        ])
    };
    let mut c = Canvas::new(200, 40);
    let fits = form("Name");
    draw(&mut c, &text, &theme.paint(), &fits, false, 11);
    assert_eq!(fits.rect("e"), Some(Rect::new(54, 10, 100, 20)));

    let wide = form("&Long name:");
    draw(&mut c, &text, &theme.paint(), &wide, false, 11);
    assert_eq!(
        wide.rect("l"),
        Some(Rect::new(10, 14, 73, 13)),
        "nine 8 px glyphs and the last one's ink"
    );
    assert_eq!(wide.rect("e"), Some(Rect::new(87, 10, 67, 20)));
    assert_eq!(wide.hit(60, 20, &text, 11).map(|h| h.item), None);
    assert_eq!(wide.hit(100, 20, &text, 11).map(|h| h.item), Some(1));
    assert!(wide.overflows(&text, 11).is_empty());
    assert_eq!(fits.overflows(&text, 11), Vec::new());
}

#[test]
fn a_cjk_line_without_kana_draws_and_measures_in_its_label_s_language() {
    use crate::fontfallback::Lang::Ja;
    let text = TextRenderer::cjk_stub(9, 12);
    let theme = Theme::default();
    let form = Form::new(vec![Item::lines_at("n", 10, 10, 100, &["漢字", "字の"])]);
    let drawn = |r: &TextRenderer| {
        let mut c = Canvas::new(120, 50);
        draw(&mut c, r, &theme.paint(), &form, false, 11);
        c
    };
    let (got, want) = (drawn(&text), drawn(text.pinned(Some(Ja))));
    let ink = theme.colors.button_text.argb();
    let first: Vec<i32> = (0..120)
        .filter(|&x| (10..10 + LINE_H).any(|y| got.get(x, y) == ink))
        .collect();
    assert!(
        matches!(first[..], [a, b] if b - a == 12),
        "漢 drawn 12 px wide: {first:?}"
    );
    assert!(got.pixels == want.pixels, "drawn as in Japanese");

    let boxed = Form::new(vec![
        Item::group("g", Rect::new(0, 0, 60, 40), ""),
        Item::check("c", 6, 12, "漢字漢字漢字\n字の"),
    ]);
    let over = boxed.overflows(&text, 11);
    assert!(!over.is_empty(), "the premise");
    assert_eq!(over, boxed.overflows(text.pinned(Some(Ja)), 11));
}

/// "漢字漢字" inks 28 px unhinted and 37 px in Japanese, so only the Japanese label outgrows
/// its 30 px column and moves the field after it.
#[test]
fn a_label_given_a_language_measures_and_draws_in_it() {
    use crate::fontfallback::Lang::Ja;
    let text = TextRenderer::cjk_stub(9, 12);
    let theme = Theme::default();
    let form = |lang| {
        Form::new(vec![
            Item::label_at("l", 10, 14, 30, "漢字漢字").lang(lang),
            Item::edit("e", Rect::new(44, 10, 100, 20), "", true),
        ])
    };
    let drawn = |f: &Form, r: &TextRenderer| {
        let mut c = Canvas::new(160, 40);
        draw(&mut c, r, &theme.paint(), f, false, 11);
        (c, f.rect("e").expect("e"))
    };
    let (ja, guessed) = (form(Some(Ja)), form(None));
    let (got, got_e) = drawn(&ja, &text);
    let (want, want_e) = drawn(&guessed, text.pinned(Some(Ja)));
    assert_eq!(got_e, want_e, "the fit measures it in Japanese");
    assert_eq!(got_e.x, 10 + 37 + 4, "the field moves past 37 px of ink");
    assert!(got.pixels == want.pixels, "drawn as in Japanese");
    let (plain, plain_e) = drawn(&guessed, &text);
    assert_eq!(
        plain_e,
        Rect::new(44, 10, 100, 20),
        "unhinted, it fits its column"
    );
    assert!(plain.pixels != got.pixels);
}

/// "漢字漢字" runs 36 px unhinted and 48 px in Japanese: only in Japanese does it outrun its
/// 40 px rect.
#[test]
fn a_note_given_a_language_wraps_and_draws_in_it() {
    use crate::fontfallback::Lang::Ja;
    let text = TextRenderer::cjk_stub(9, 12);
    let theme = Theme::default();
    let note = |lang| {
        Form::new(vec![
            Item::lines_at("n", 10, 10, 40, &["漢字漢字"]).lang(lang),
        ])
    };
    let (ja, guessed) = (note(Some(Ja)), note(None));
    let drawn = |f: &Form, r: &TextRenderer| {
        let mut c = Canvas::new(120, 50);
        draw(&mut c, r, &theme.paint(), f, false, 11);
        c
    };
    assert!(drawn(&ja, &text).pixels == drawn(&guessed, text.pinned(Some(Ja))).pixels);
    assert_eq!(
        guessed.overflows(&text, 11),
        [],
        "it fits on one row unpinned"
    );
    let over = ja.overflows(&text, 11);
    assert!(
        matches!(over[..], [("n", by)] if by >= LINE_H),
        "it rewraps onto a second row in Japanese: {over:?}"
    );
    assert_eq!(over, guessed.overflows(text.pinned(Some(Ja)), 11));
}

#[test]
fn a_greyed_note_is_drawn_grey_and_rewraps() {
    crate::pins::fonts();
    let text = tr();
    let theme = Theme::default();
    let cs = &theme.colors;
    let live = Item::lines_at("n", 10, 10, 60, &["one two three four"]);
    let note = live.clone().enabled(false);
    assert!(matches!(note.control, Control::GreyedLines(_)));
    assert_eq!(note.clone().enabled(true), live);
    let form = Form::new(vec![note]);
    let mut c = Canvas::new(200, 60);
    c.fill_rect(c.bounds(), cs.button_face);
    draw(&mut c, &text, &classic_paint(cs, 1), &form, false, PX);
    let count = |colour: Color| c.pixels.iter().filter(|&&p| p == colour.argb()).count();
    assert!(count(cs.gray_text) > 20);
    assert_eq!(count(cs.button_text), 0);
    assert!(
        matches!(form.overflows(&text, PX)[..], [("n", by)] if by >= LINE_H),
        "the note rewraps onto a row it was not built with"
    );
}

#[test]
fn a_greyed_note_draws_its_ampersand_like_the_live_note() {
    let text = tr();
    let theme = Theme::default();
    let cs = &theme.colors;
    let ink = |item: Item| {
        let mut c = Canvas::new(120, 30);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &Form::new(vec![item]),
            false,
            PX,
        );
        let cols: Vec<i32> = (0..c.width as i32)
            .filter(|&x| (0..c.height as i32).any(|y| c.get(x, y) != cs.button_face.argb()))
            .collect();
        (cols.first().copied(), cols.last().copied())
    };
    let live = Item::lines_at("n", 4, 4, 110, &["R&D notes"]);
    assert_eq!(ink(live.clone().enabled(false)), {
        let (l, r) = ink(live);
        (l, r.map(|r| r + 1))
    });
}

/// A two-line check box label fits line by line: its second line is no overflow, and a second
/// line too long for the group box is one.
#[test]
fn a_two_line_check_box_label_fits_each_line() {
    let theme = blue();
    let text = TextRenderer::stub(11, |_| 6);
    let form = |second: &str| {
        let label = format!("Do not move files to the bin.\n{second}");
        Form::new(vec![
            Item::group("g", Rect::new(0, 0, 300, 80), "Group"),
            Item::check("c", 10, 20, &label),
        ])
    };
    let fits = form("Remove them at once");
    fits.drawn_with(&theme.paint());
    assert_eq!(fits.overflows(&text, 11), Vec::new());
    let long = form(&"x".repeat(60));
    long.drawn_with(&theme.paint());
    assert_eq!(
        long.overflows(&text, 11).first().map(|(id, _)| *id),
        Some("c")
    );
}

/// A two-line check box label is one control: one reader node named by both lines, and its
/// second line takes the pointer for it.
#[test]
fn a_two_line_check_box_label_is_one_control() {
    use crate::access::{ROOT, Tree};
    let text = tr();
    let f = Form::new(vec![Item::check("c", 10, 20, "First line\nsecond line")]);
    let mut c = Canvas::new(200, 60);
    draw(&mut c, &text, &blue().paint(), &f, false, PX);
    let mut tree = Tree::window("Bin", (200, 60));
    f.access(&mut tree, ROOT, &text, PX);
    assert!(
        tree.find(Role::CheckBox, "First line second line")
            .is_some()
    );
    let boxes = tree.nodes().filter(|(_, n)| n.role() == Role::CheckBox);
    assert_eq!(boxes.count(), 1, "one check box node");
    let hit = f.hit(10 + 16 + 4, 20 + 13 + 4, &text, PX);
    assert_eq!(hit.map(|h| (h.item, h.part)), Some((0, Part::Body)));
}

/// In a view, the fit moves a field over first and a rewrapped note above it then moves it
/// A focused check box with an empty label still shows its focus rectangle.
#[test]
fn a_focused_check_box_with_an_empty_label_keeps_its_focus_ring() {
    let t = tr();
    let cs = &Theme::default().colors;
    let f = Form::new(vec![Item::check("c", 10, 10, "")]);
    let shot = |cues: bool| {
        let mut c = Canvas::new(60, 40);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, &t, &classic_paint(cs, 1), &f, cues, PX);
        c
    };
    assert_eq!(f.focus(), Some(0));
    assert_ne!(
        shot(true).pixels,
        shot(false).pixels,
        "the focus rectangle shows"
    );
}

/// down; `overflows` still reports the note's extra row.
#[test]
fn a_fitted_field_under_a_rewrapped_note_moves_over_and_down() {
    let theme = Theme::default();
    let text = TextRenderer::stub(11, |_| 8);
    let mut f = Form::new(vec![
        Item::lines(
            "note",
            Rect::new(10, 4, 100, LINE_H),
            &["aaaaaaaa bbbbbbbb"],
        ),
        Item::label_at("l", 10, 24, 40, "&Long name:"),
        Item::edit("e", Rect::new(54, 20, 100, 20), "", true),
    ]);
    f.view = Some(View {
        rect: Rect::new(0, 0, 200, 60),
        keep: &[],
    });
    let mut c = Canvas::new(200, 60);
    draw(&mut c, &text, &theme.paint(), &f, false, 11);
    assert_eq!(f.rect("note"), Some(Rect::new(10, 4, 100, 2 * LINE_H)));
    assert_eq!(f.rect("e"), Some(Rect::new(87, 20 + LINE_H, 67, 20)));
    assert_eq!(f.overflows(&text, 11), vec![("note", LINE_H)]);
}

/// A note line with a word wider than its rect runs over by the word's excess, though it
/// wraps to no more rows.
#[test]
fn a_note_word_wider_than_its_rect_breaks_inside_its_rect() {
    let text = TextRenderer::stub(11, |_| 8);
    let body = ["aaaaaaaaaaaaaa b".to_string()];
    assert_eq!(*note_lines(&text, &body, 100, 11), ["aaaaaaaaaaaa", "aa b"]);
    let f = Form::new(vec![Item::lines(
        "note",
        Rect::new(10, 4, 100, 2 * LINE_H),
        &[&body[0]],
    )]);
    f.drawn_with(&Theme::default().paint());
    assert!(f.overflows(&text, 11).is_empty());
}

#[test]
fn a_note_draws_its_short_wording_when_its_text_needs_more_rows_than_its_rect() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let stub = TextRenderer::stub(11, |_| 8);
    let text = TextRenderer::load(&FontConfig::default()).with_shell_dlg(stub);
    let long = "aaaa bbbb cccc dddd eeee ffff";
    let ink = |width: i32, note: &str, short: Option<&str>| -> Vec<(i32, i32)> {
        let rect = Rect::new(10, 4, width, 2 * LINE_H);
        let mut f = Form::new(vec![Item::lines("note", rect, &[])]).set_in(DialogFont::ShellDlg);
        f.set_note("note", note.to_string(), short.map(str::to_string));
        let mut c = Canvas::new(220, 40);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, &text, &classic_paint(cs, 1), &f, false, 11);
        assert!(f.overflows(&text, 11).is_empty(), "{note} at {width} px");
        (0..220)
            .flat_map(|x| (0..40).map(move |y| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == cs.button_text.argb())
            .collect()
    };
    assert_eq!(
        ink(100, long, Some("gg hh")),
        ink(100, "gg hh", None),
        "three rows of 12 glyphs draw the short wording"
    );
    assert_eq!(
        ink(200, long, Some("gg hh")),
        ink(200, long, None),
        "two rows of 25 glyphs draw the note's own text"
    );
    assert_eq!(ink(200, long, None).len(), 24, "one pixel per glyph");
}

#[test]
fn a_shrinking_note_takes_only_its_rows_and_its_group_shrinks_with_it() {
    let theme = Theme::default();
    let text = TextRenderer::stub(11, |_| 8);
    let build = |shrinks: bool, note: &[&str]| {
        let lines = Item::lines("note", Rect::new(10, 20, 120, 3 * LINE_H), note);
        let mut f = Form::new(vec![
            Item::group("group", Rect::new(4, 4, 140, 20 + 3 * LINE_H + 8), "Group"),
            if shrinks { lines.shrinks() } else { lines },
            Item::check("after", 10, 20 + 3 * LINE_H + 16, "After"),
        ]);
        f.view = Some(View {
            rect: Rect::new(0, 0, 200, 120),
            keep: &[],
        });
        let mut c = Canvas::new(200, 120);
        draw(&mut c, &text, &theme.paint(), &f, false, 11);
        f
    };
    let f = build(true, &["aaaa bbbb"]);
    let shrink = 2 * LINE_H;
    assert_eq!(f.rect("note"), Some(Rect::new(10, 20, 120, LINE_H)));
    assert_eq!(
        f.rect("group"),
        Some(Rect::new(4, 4, 140, 20 + 3 * LINE_H + 8 - shrink))
    );
    assert_eq!(
        f.rect("after").map(|r| r.y),
        Some(20 + 3 * LINE_H + 16 - shrink)
    );
    assert_eq!(
        build(true, &[]).rect("note"),
        Some(Rect::new(10, 20, 120, 0)),
        "an empty note takes no rows"
    );
    assert_eq!(
        build(false, &["aaaa bbbb"]).rect("note"),
        Some(Rect::new(10, 20, 120, 3 * LINE_H)),
        "a note that does not shrink keeps its rows"
    );
}

#[test]
fn an_item_built_shorter_than_its_least_height_grows_and_moves_what_is_under_it() {
    let theme = Theme::default();
    let text = TextRenderer::stub(11, |_| 8);
    let build = |view: bool| {
        let mut f = Form::new(vec![
            Item::new("list", Rect::new(10, 20, 120, 30), Control::Blank).least_height(70),
            Item::button_at("under", 10, 56, 75, "Under", true),
        ]);
        if view {
            f.view = Some(View {
                rect: Rect::new(0, 0, 200, 60),
                keep: &[],
            });
        }
        let mut c = Canvas::new(200, 120);
        draw(&mut c, &text, &theme.paint(), &f, false, 11);
        f
    };
    let f = build(true);
    assert_eq!(f.rect("list"), Some(Rect::new(10, 20, 120, 70)));
    assert_eq!(f.rect("under").map(|r| r.y), Some(96));
    let f = build(false);
    assert_eq!(
        f.rect("list"),
        Some(Rect::new(10, 20, 120, 30)),
        "a form that does not scroll keeps the rect as built"
    );
}

/// A note that rewraps past its rect and has a least height grows to the taller of the two, and
/// what lies under it moves by that much.
#[test]
fn a_growing_note_with_a_least_height_grows_to_the_taller_of_the_two() {
    let theme = Theme::default();
    let text = TextRenderer::stub(11, |_| 8);
    let build = |least: i32| {
        let note = Item::lines("note", Rect::new(10, 20, 120, LINE_H), &["a", "b", "c"]);
        let mut f = Form::new(vec![
            note.least_height(least),
            Item::button_at("under", 10, 20 + LINE_H + 6, 75, "Under", true),
        ]);
        f.view = Some(View {
            rect: Rect::new(0, 0, 200, 60),
            keep: &[],
        });
        let mut c = Canvas::new(200, 120);
        draw(&mut c, &text, &theme.paint(), &f, false, 11);
        f
    };
    for (least, want) in [(2 * LINE_H, 3 * LINE_H), (5 * LINE_H, 5 * LINE_H)] {
        let f = build(least);
        assert_eq!(
            f.rect("note").map(|r| r.height),
            Some(want),
            "a note of 3 lines at least {least} px tall"
        );
        assert_eq!(
            f.rect("under").map(|r| r.y),
            Some(20 + want + 6),
            "the button under a note of 3 lines at least {least} px tall"
        );
    }
}

/// A form set in the second dialog font draws its items in it; the
/// same form in the UI font draws the UI font's.
#[test]
fn a_form_draws_in_its_dialog_font() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let stub = TextRenderer::stub(11, |ch| if ch == 'E' { 7 } else { 8 });
    let text = TextRenderer::load(&FontConfig::default()).with_shell_dlg(stub);
    let ink = |font: DialogFont| -> Vec<(i32, i32)> {
        let form = Form::new(vec![Item::label_at("l", 10, 10, 60, "EN")]).set_in(font);
        let mut c = Canvas::new(80, 30);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, &text, &classic_paint(cs, 1), &form, false, 11);
        (0..80)
            .flat_map(|x| (0..30).map(move |y| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == cs.button_text.argb())
            .collect()
    };
    let pens: Vec<i32> = ink(DialogFont::ShellDlg).iter().map(|p| p.0).collect();
    assert_eq!(pens, vec![10, 17]);
    assert!(
        ink(DialogFont::Ui).len() > 2,
        "the UI font inks whole glyphs"
    );
}

/// A group box's label, and a label in a form that lays labels out at their ink, ink from
/// the same column in the second dialog font as in the UI font. In the second font the line's
/// break opens 7 px in, in the UI font 8.
#[test]
fn labels_at_their_ink_start_on_the_same_column_in_either_dialog_font() {
    let path = "/usr/share/wine/fonts/sserife.fon";
    crate::pins::fonts();
    if !std::path::Path::new(path).exists() {
        crate::pins::skip!(face path);
    }
    let theme = Theme::default();
    let cs = &theme.colors;
    let tahoma = TextRenderer::load(&FontConfig::default());
    let second = TextRenderer::load(&FontConfig {
        shell_dlg: Some(path.into()),
        ..FontConfig::default()
    });
    let frame = Rect::new(20, 30, 200, 60);
    let items = || {
        vec![
            Item::group("g", frame, "Sound playback"),
            Item::label_at("l", 7, 100, 60, "Fi&nd what:"),
        ]
    };
    let draw_with = |text: &TextRenderer, form: Form| {
        let mut c = Canvas::new(240, 120);
        c.fill_rect(c.bounds(), cs.button_face);
        draw(&mut c, text, &classic_paint(cs, 1), &form, false, 11);
        c
    };
    // The first column with label ink in rows `ys`.
    let first_ink = |c: &Canvas, ys: std::ops::Range<i32>| {
        (0..240).find(|&x| ys.clone().any(|y| c.get(x, y) == cs.button_text.argb()))
    };
    // The first column of the frame's top line that is not its shadow.
    let gap = |c: &Canvas| {
        (frame.x..frame.right()).find(|&x| c.get(x, frame.y) != cs.button_shadow.argb())
    };
    let at_ink = || {
        Form::new(items())
            .set_in(DialogFont::ShellDlg)
            .labels_at_ink()
    };
    for (name, text, break_at) in [("second", &second, 27), ("Tahoma", &tahoma, 28)] {
        let c = draw_with(text, at_ink());
        assert_eq!(first_ink(&c, 22..38), Some(30), "{name}: the group label");
        assert_eq!(gap(&c), Some(break_at), "{name}: the break");
        assert_eq!(first_ink(&c, 95..115), Some(7), "{name}: the label");
    }
    let at_pen = Form::new(items()).set_in(DialogFont::ShellDlg);
    let c = draw_with(&second, at_pen);
    assert_eq!(first_ink(&c, 95..115), Some(8), "a label at its pen");
}

/// A check box's label starts 5 px past the 13 px box: "Read-only"
/// inks its first column 18 px right of the box's left edge, and a
/// three-state box draws its indeterminate state with the checkerboard.
#[test]
fn a_check_boxs_label_starts_five_px_past_the_box() {
    let text = TextRenderer::load(&FontConfig::default());
    crate::pins::fonts();
    let theme = Theme::default();
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let mut form = Form::new(vec![Item::check("ro", 10, 10, "&Read-only")]);
    let mut c = Canvas::new(100, 40);
    c.fill_rect(c.bounds(), cs.button_face);
    draw(&mut c, &text, &classic_paint(cs, 1), &form, false, px);
    let ink = (24..60).find(|&x| (8..26).any(|y| c.get(x, y) == cs.button_text.argb()));
    assert_eq!(ink, Some(28));
    if let Some(Control::Check { mixed, .. }) = form.item_mut("ro").map(|i| &mut i.control) {
        *mixed = Some(true);
    }
    draw(&mut c, &text, &classic_paint(cs, 1), &form, false, px);
    assert_eq!(c.get(12, 12), cs.window.argb());
    assert_eq!(c.get(13, 12), cs.button_face.argb(), "the checkerboard");
    assert_eq!(form.check_state("ro"), Some(CheckState::Mixed));
}

/// A form hit-tests its radios at the sizes of the look it last drew
/// in: after a Blue draw, the 13 px circle's first column, a pixel
/// left of the item, hits the radio; before any draw, Classic's 12 px
/// circle at the item leaves that column empty.
#[test]
fn a_form_hits_its_radios_at_its_last_draws_sizes() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let f = radio_form();
    let up = f.index_of("up");
    assert_eq!(f.hit(9, 12, &tr(), PX).map(|h| h.item), None);
    let mut c = Canvas::new(120, 120);
    draw(&mut c, &tr(), &theme.paint(), &f, false, PX);
    assert_eq!(
        f.hit(9, 12, &tr(), PX).map(|h| h.item),
        up,
        "the circle's first column"
    );
}

/// `access` and `hit` follow the look of the form's latest draw: a
/// Blue draw ends the radio and the check box 2 px further left than
/// Classic, and a later Classic draw puts their ends back.
#[test]
fn a_forms_access_and_hit_follow_its_latest_draw() {
    use crate::access::{ROOT, Tree};
    let blue = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let classic = Theme::default();
    let text = tr();
    let f = Form::new(vec![
        Item::radio("up", 10, 10, "&Up", "dir"),
        Item::check("case", 10, 40, "Match &case"),
    ]);
    let (up, case) = (f.index_of("up"), f.index_of("case"));
    // The right edge of the radio's and the check box's nodes, whose
    // bounds run from the box to the end of the label.
    let right_edges = || {
        let mut tree = Tree::window("Find", (200, 80));
        f.access(&mut tree, ROOT, &text, PX);
        let x1 = |role, name| {
            let id = tree.find(role, name).expect("the node");
            tree.get(id).unwrap().bounds().expect("bounds").x1
        };
        (
            x1(Role::RadioButton, "Up"),
            x1(Role::CheckBox, "Match case"),
        )
    };
    let hit = |x, y| f.hit(x, y, &text, PX).map(|h| h.item);
    let mut c = Canvas::new(200, 80);
    draw(&mut c, &text, &classic.paint(), &f, false, PX);
    let (radio, check) = right_edges();
    draw(&mut c, &text, &blue.paint(), &f, false, PX);
    assert_eq!(
        right_edges(),
        (radio - 2.0, check - 2.0),
        "Blue labels end 2 px further left"
    );
    let (r, k) = (radio as i32, check as i32);
    assert_eq!(hit(r - 3, 12), up, "the Blue radio's last column");
    assert_eq!(hit(r - 2, 12), None, "past the Blue radio");
    assert_eq!(hit(k - 3, 42), case, "the Blue check box's last column");
    assert_eq!(hit(k - 2, 42), None, "past the Blue check box");
    draw(&mut c, &text, &classic.paint(), &f, false, PX);
    assert_eq!(right_edges(), (radio, check), "Classic's edges again");
    assert_eq!(hit(r - 1, 12), up, "the Classic radio's last column");
    assert_eq!(hit(r, 12), None, "past the Classic radio");
    assert_eq!(hit(k - 1, 42), case, "the Classic check box's last column");
    assert_eq!(hit(k, 42), None, "past the Classic check box");
}

/// A reader hears that a shielded button or link asks for an administrator; a plain one has no
/// description.
#[test]
fn a_shielded_button_or_link_tells_a_reader_it_needs_an_administrator() {
    use crate::access::{ROOT, Tree};
    let text = tr();
    let f = Form::new(vec![
        Item::button("apply", Rect::new(10, 10, 75, 23), "&Apply", true, false).shielded(),
        Item::button("ok", Rect::new(90, 10, 75, 23), "OK", true, false),
        Item::task_at("add", 10, 40, 120, "Add an account").shielded(),
        Item::task_at("change", 10, 60, 120, "Change the account"),
    ]);
    let mut tree = Tree::window("Settings", (200, 80));
    f.access(&mut tree, ROOT, &text, PX);
    let described = |name| {
        let id = [Role::Button, Role::DefaultButton, Role::Link]
            .into_iter()
            .find_map(|role| tree.find(role, name))
            .expect("the control");
        tree.get(id).unwrap().description().map(str::to_string)
    };
    let needs = Some("Needs an administrator's password");
    assert_eq!(described("Apply").as_deref(), needs);
    assert_eq!(described("OK"), None);
    assert_eq!(described("Add an account").as_deref(), needs);
    assert_eq!(described("Change the account"), None);
}

#[test]
fn lines_wider_than_their_rect_wrap_inside_it() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let text = TextRenderer::load(&FontConfig::default());
    let lines = [
        "Shift five times turns StickyKeys on",
        "or off, right Shift held down",
    ];
    let w = text.measure(lines[0], false, 11) - 20;
    let f = Form::new(vec![Item::new(
        "note",
        Rect::new(10, 10, w, 2 * LINE_H),
        Control::Lines(lines.iter().map(|l| l.to_string()).collect()),
    )]);
    let mut c = Canvas::new(400, 100);
    c.fill_rect(c.bounds(), cs.button_face);
    draw(&mut c, &text, &classic_paint(cs, 1), &f, false, 11);
    let ink = cs.button_text.argb();
    let inked =
        |x0: i32, x1: i32, y0: i32, y1: i32| (y0..y1).any(|y| (x0..x1).any(|x| c.get(x, y) == ink));
    assert!(!inked(10 + w, 400, 0, 100), "no ink right of the rect");
    assert!(
        inked(10, 10 + w, 10 + 2 * LINE_H, 10 + 3 * LINE_H),
        "the overflow wraps onto a third line"
    );
}

/// In a form with a view, a note rewrapped onto a third line grows a line: what lies under it
/// moves down a line, a group around it grows and a kept button stays. Without a view
/// nothing moves.
#[test]
fn a_rewrapped_note_in_a_view_pushes_what_lies_under_it() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let lines = [
        "Shift five times turns StickyKeys on",
        "or off, right Shift held down",
    ];
    let w = text.measure(lines[0], false, 11) - 20;
    let items = || {
        vec![
            Item::new(
                "group",
                Rect::new(4, 4, w + 12, 4 * LINE_H),
                Control::Group {
                    title: "G".into(),
                    enabled: true,
                },
            ),
            Item::lines("note", Rect::new(10, 20, w, 2 * LINE_H), &lines),
            Item::check("beside", w + 20, 20, "B"),
            Item::check("below", 10, 20 + 2 * LINE_H, "Below"),
            Item::button("ok", Rect::new(10, 100, 75, 23), "OK", true, true),
        ]
    };
    let mut f = Form::new(items());
    f.view = Some(View {
        rect: Rect::new(0, 0, 400, 90),
        keep: &["ok"],
    });
    let mut c = Canvas::new(400, 140);
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        &f,
        false,
        11,
    );
    assert_eq!(f.rect("note").unwrap().height, 3 * LINE_H);
    assert_eq!(f.rect("group").unwrap().height, 5 * LINE_H);
    assert_eq!(f.rect("beside").unwrap().y, 20);
    assert_eq!(f.rect("below").unwrap().y, 20 + 3 * LINE_H);
    assert_eq!(f.rect("ok").unwrap().y, 100);

    let plain = Form::new(items());
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        &plain,
        false,
        11,
    );
    assert_eq!(plain.rect("below").unwrap().y, 20 + 2 * LINE_H);
}

/// A combo whose value is wider than its field widens to the form's right edge; an eliding one
/// keeps its field and cuts the value instead.
#[test]
fn an_eliding_combo_keeps_its_width_for_a_long_value() {
    let theme = Theme::default();
    let text = TextRenderer::stub(11, |_| 8);
    let form = |elide: bool| {
        let mut c = crate::controls::combo::Combo::new(&["A rather long profile name"], 0, 1);
        c.elide = elide;
        Form::new(vec![
            Item::new("c", Rect::new(10, 10, 100, 21), Control::Combo(c)),
            Item::label_at("note", 10, 40, 300, "A note"),
        ])
    };
    let mut canvas = Canvas::new(320, 60);
    let wide = form(false);
    draw(&mut canvas, &text, &theme.paint(), &wide, false, 11);
    assert!(wide.rect("c").unwrap().width > 100);
    let cut = form(true);
    draw(&mut canvas, &text, &theme.paint(), &cut, false, 11);
    assert_eq!(cut.rect("c"), Some(Rect::new(10, 10, 100, 21)));
    assert!(cut.overflows(&text, 11).is_empty());
}

#[test]
fn an_editable_combo_keeps_room_for_three_digits_in_a_form_too_narrow() {
    use crate::controls::combo::{self, Combo};
    let theme = Theme::default();
    let text = TextRenderer::stub(11, |_| 8);
    let fitted = |width: i32| {
        let mut size = Combo::new(&["8", "300"], 0, 2);
        size.edit = Some(TextEdit::new("300", true));
        let names = Combo::new(&["A rather long font name"], 0, 1);
        let f = Form::new(vec![
            Item::new("name", Rect::new(8, 7, 100, 21), Control::Combo(names)),
            Item::new("size", Rect::new(114, 7, width, 21), Control::Combo(size)),
            Item::check("bold", 180, 10, "Bold"),
        ]);
        let mut canvas = Canvas::new(240, 36);
        draw(&mut canvas, &text, &theme.paint(), &f, false, 11);
        let r = f.rect("size").unwrap();
        let Control::Combo(c) = &f.item("size").unwrap().control else {
            unreachable!()
        };
        (r, combo::layout(c, r, &theme.controls()).text.width)
    };
    let (built, _) = fitted(60);
    assert_eq!(built, Rect::new(114, 7, 60, 21), "beside a wider value");
    let (grown, room) = fitted(30);
    assert!(grown.right() < 180 && room >= 3 * 8, "{grown:?} {room}");
}

#[test]
fn a_named_picture_is_an_image_node_and_an_unnamed_one_is_left_out() {
    use crate::access::{ROOT, Tree};
    let f = Form::new(vec![
        Item::picture("folder", Rect::new(10, 10, 32, 32), None).named("Test folder"),
        Item::picture("art", Rect::new(50, 10, 32, 32), None),
    ]);
    let mut tree = Tree::window("Mouse", (100, 60));
    f.access(&mut tree, ROOT, &tr(), PX);
    assert!(tree.find(Role::Image, "Test folder").is_some());
    let images = tree.nodes().filter(|(_, n)| n.role() == Role::Image);
    assert_eq!(images.count(), 1, "one image node");
}

#[test]
fn moving_an_item_keeps_each_items_fitted_rect() {
    let mut f = Form::new(vec![
        Item::button("deny", Rect::new(200, 40, 75, 23), "&Deny", true, true),
        Item::button(
            "allow",
            Rect::new(10, 40, 75, 23),
            "&Allow this request for good",
            true,
            false,
        ),
    ]);
    drawn(&f, &Theme::default());
    let rects = |f: &Form| ["allow", "deny"].map(|id| f.at(f.item(id).unwrap()));
    let before = rects(&f);
    assert!(before[0].width > 75, "the draw widens Allow for its label");
    f.move_item("allow", 0);
    assert_eq!(rects(&f), before);
}

/// An accent stacked above a capital, which rises past the line, adds nothing to the ink a label
/// draws below its rect.
#[test]
fn an_accent_above_a_label_adds_no_ink_below_it() {
    crate::pins::fonts();
    let theme = Theme::default().with_form_text(125);
    let text = TextRenderer::load(&theme.fonts);
    let below = |label: &str| {
        let mut f = Form::new(vec![Item::label_at("l", 10, 10, 200, label)]);
        f.view = Some(View {
            rect: Rect::new(0, 0, 220, 40),
            keep: &[],
        });
        f.drawn_with(&theme.paint());
        f.lay_out_notes(&text, 1, theme.fonts.size_px);
        f.ink_below(0)
    };
    assert_eq!(below("\u{1ea4}\u{1fa}"), below("AA"));
}
