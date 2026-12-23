//! A blink drawn only where the edit reported its caret looks as a whole frame does.

use super::*;
use crate::controls::multiedit;
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::raster::{Order, Subpixel, Target, Turn};
use crate::textedit::{Caret, TextEdit};

const SIZE: (u32, u32) = (160, 40);

/// Draws the caret shown, then blinks it off and on again in the rect it reported, each time as
/// a whole new frame draws it.
fn blinks_in_place(what: &str, target: Target, draw: impl Fn(&mut Canvas, Caret)) {
    let whole = |caret| {
        let mut c = Canvas::with_target(SIZE.0, SIZE.1, target);
        c.fill_rect(c.bounds(), Color::rgb(0x30, 0x80, 0xC0));
        draw(&mut c, caret);
        c
    };
    let mut kept = whole(Caret::Shown);
    let blinks = kept.take_caret().expect("a focused edit reports its caret");
    assert!(
        blinks.width <= 8,
        "{what}: {blinks:?} is about a caret wide"
    );
    for caret in [Caret::Hidden, Caret::Shown] {
        kept.with_clip(blinks, |c| {
            c.fill_rect(blinks, Color::rgb(0x30, 0x80, 0xC0));
            draw(c, caret);
        });
        let mut full = whole(caret);
        assert_eq!(kept.take_caret(), Some(blinks), "{what} {caret:?}");
        full.take_caret();
        assert!(
            kept.pixels == full.pixels,
            "{what} {caret:?} {target:?}: differs in {:?}",
            kept.differing_rect(&full)
        );
    }
}

fn targets() -> [Target; 3] {
    [
        Target::plain(1),
        Target::plain(2),
        Target::client(Subpixel::Rgb, Order::Rgb, Turn::Normal, 1.0),
    ]
}

/// Letters whose ink reaches past their pen, accents, a tab, an emoji and right-to-left text.
const TEXTS: [&str; 5] = [
    "Afj WAVy/_",
    "Étől ŰÁjg",
    "",
    "a\u{2764}\u{FE0F}b",
    "ab שלום cd",
];

/// Every caret and selection of a few chars in `text`, as (anchor, caret).
fn spots(text: &str) -> Vec<(usize, usize)> {
    let mut at: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    at.push(text.len());
    let spans = at.iter().flat_map(|&a| at.iter().map(move |&b| (a, b)));
    spans.filter(|(a, b)| a.abs_diff(*b) < 5).collect()
}

#[test]
fn a_blink_in_place_looks_as_a_whole_frame_does() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    for (look, target) in [Interface::Classic, Interface::Glass]
        .into_iter()
        .flat_map(|l| targets().map(|t| (l, t)))
    {
        let theme = theme_for(look);
        let p = theme.paint();
        let r = Rect::new(4, 6, 60, 20);
        for (t, (anchor, caret)) in
            (TEXTS.iter()).flat_map(|t| spots(t).into_iter().map(move |s| (*t, s)))
        {
            let what = format!("{look:?} {t:?} {anchor}..{caret}");
            let mut edit = TextEdit::new(t, false);
            edit.set_selection(anchor, caret);
            blinks_in_place(&format!("edit {what}"), target, |c, on| {
                c.fill_rect(r, p.cs.window);
                let first = crate::textedit::edit_first_visible(&text, &edit, r.width - 6, 11, 0);
                crate::paint::draw_edit(c, &text, &edit, r.inset(3), 11, &p, on, first);
            });
            let mut multi = multiedit::MultiEdit::new(t);
            multi.place(
                multiedit::Pos {
                    line: 0,
                    col: anchor,
                },
                false,
            );
            multi.place(
                multiedit::Pos {
                    line: 0,
                    col: caret,
                },
                true,
            );
            let m = multiedit::Metrics::default();
            let lay = multiedit::layout(&text, &m, &multi, Rect::new(2, 2, 90, 36), 1);
            blinks_in_place(&format!("multi {what}"), target, |c, on| {
                multiedit::draw(c, &text, &p, &m, &multi, Default::default(), &lay, on, None);
            });
        }
    }
}
