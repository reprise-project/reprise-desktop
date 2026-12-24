use super::*;
use crate::access::{Tree, accesskit::Role};
use crate::controls::droplist::{self, layout};
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::look::Paint;
use crate::pins::fnv;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::{FontConfig, Theme};

fn value(text: &str) -> TermValue {
    TermValue {
        label: text.to_uppercase(),
        text: text.into(),
    }
}

fn terms() -> SearchTerms {
    SearchTerms::new(vec![
        TermKey {
            label: "Kind:".into(),
            key: "kind:".into(),
            values: vec![value("folder"), value("picture"), value("program")],
        },
        TermKey {
            label: "Size:".into(),
            key: "size:".into(),
            values: vec![value("empty"), value("huge")],
        },
    ])
}

fn typed(text: &str) -> (SearchTerms, TextEdit) {
    let mut t = terms();
    let edit = TextEdit::new(text, false);
    t.follow(true, edit.text());
    (t, edit)
}

#[test]
fn the_keys_list_while_the_box_has_the_keyboard_and_its_text_ends_in_a_space() {
    let (mut t, _) = typed("");
    assert_eq!(t.list.rows(), ["Kind:", "Size:"]);
    assert!(t.follow(true, "holiday"), "a word closes it");
    assert!(!t.list.is_open());
    t.follow(true, "holiday ");
    assert_eq!(t.list.rows(), ["Kind:", "Size:"]);
    assert!(t.follow(false, "holiday "), "the box lost the keyboard");
    assert!(!t.list.is_open());
}

#[test]
fn picking_a_key_types_it_and_lists_its_values_and_a_value_types_it_and_a_space() {
    let (mut t, mut edit) = typed("beach ");
    t.take(&mut edit, 0);
    assert_eq!(edit.text(), "beach kind:");
    assert_eq!(t.list.rows(), ["FOLDER", "PICTURE", "PROGRAM"]);
    t.take(&mut edit, 1);
    assert_eq!(edit.text(), "beach kind:picture ");
    assert_eq!(
        t.list.rows(),
        ["Kind:", "Size:"],
        "the keys again, for the next term"
    );
}

#[test]
fn typing_after_a_key_lists_the_values_it_starts() {
    let (mut t, mut edit) = typed("KIND:pr");
    assert_eq!(t.list.rows(), ["PROGRAM"]);
    t.take(&mut edit, 0);
    assert_eq!(edit.text(), "KIND:program ");
    t.follow(true, "kind:program");
    assert!(!t.list.is_open(), "a whole value lists nothing");
    t.follow(true, "kind:x");
    assert!(!t.list.is_open());
}

#[test]
fn a_space_of_more_than_one_byte_ends_a_word_too() {
    for text in ["夏\u{3000}写", "a\u{a0}b", "a\u{202f}b"] {
        assert!(!typed(text).0.list.is_open(), "{text:?} lists nothing");
    }
    for space in ['\u{3000}', '\u{a0}'] {
        let (mut t, mut edit) = typed(&format!("a{space}kind:pr"));
        assert_eq!(t.list.rows(), ["PROGRAM"]);
        t.take(&mut edit, 0);
        assert_eq!(edit.text(), format!("a{space}kind:program "));
    }
}

#[test]
fn down_walks_enter_takes_and_escape_closes_until_down() {
    let (mut t, mut edit) = typed("");
    assert!(t.key(&mut edit, &form::Key::Down));
    assert!(t.key(&mut edit, &form::Key::Down));
    assert_eq!(t.list.hot(), Some(1));
    assert!(t.key(&mut edit, &form::Key::Enter));
    assert_eq!(edit.text(), "size:");
    assert!(t.key(&mut edit, &form::Key::Escape));
    assert!(!t.list.is_open());
    t.follow(true, edit.text());
    assert!(!t.list.is_open(), "stays shut while the text holds");
    assert!(t.key(&mut edit, &form::Key::Down), "Down opens it");
    assert_eq!((t.list.rows().len(), t.list.hot()), (2, Some(0)));
    assert!(t.key(&mut edit, &form::Key::Escape) && !t.list.is_open());
    assert!(
        !t.key(&mut edit, &form::Key::Escape),
        "Escape with the list closed goes on"
    );
}

#[test]
fn escape_in_an_empty_box_goes_on_past_the_list() {
    let (mut t, mut edit) = typed("");
    assert!(t.list.is_open());
    assert!(!t.key(&mut edit, &form::Key::Escape));
    let (mut t, mut edit) = typed("");
    t.key(&mut edit, &form::Key::Down);
    assert!(
        t.key(&mut edit, &form::Key::Escape) && !t.list.is_open(),
        "with a row Down lit, Escape closes the list"
    );
    let (mut t, mut edit) = typed("");
    t.hover(Some(0));
    assert!(
        !t.key(&mut edit, &form::Key::Escape),
        "a row the pointer lit leaves Escape to the box"
    );
    let (mut t, mut edit) = typed("beach ");
    assert!(
        t.key(&mut edit, &form::Key::Escape) && !t.list.is_open(),
        "with text, Escape closes the list"
    );
}

#[test]
fn enter_with_nothing_lit_closes_the_list_and_goes_on() {
    let (mut t, mut edit) = typed("beach ");
    assert!(!t.key(&mut edit, &form::Key::Enter));
    assert!(!t.list.is_open());
    assert_eq!(edit.text(), "beach ");
    let (mut t, mut edit) = typed("beach");
    assert!(
        !t.key(&mut edit, &form::Key::Down),
        "nothing to list: Down goes on"
    );
}

#[test]
fn the_list_reads_as_a_list_box_under_the_box() {
    let (t, _) = typed("");
    let lay = layout(
        &t.list,
        Rect::new(0, 0, 160, 21),
        None,
        &Theme::default().controls(),
    );
    let mut tree = Tree::window("", (200, 300));
    droplist::access(&t.list, &lay, &mut tree, crate::access::ROOT);
    let list = Tree::id_of(crate::access::ROOT, "completions");
    assert_eq!(tree.get(list).map(|n| n.role()), Some(Role::ListBox));
    let row = Tree::id_of(list, 1usize);
    assert_eq!(tree.get(row).and_then(|n| n.label()), Some("Size:"));
}

#[test]
fn the_keys_list_pins_in_each_interface_at_scale_1_and_2() {
    crate::pins::fonts();
    let (mut t, mut edit) = typed("");
    t.key(&mut edit, &form::Key::Down);
    let text = TextRenderer::load(&FontConfig::default());
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = theme_for(i);
        let lay = layout(&t.list, Rect::new(4, -17, 160, 21), None, &theme.controls());
        for s in [1, 2] {
            let w = (lay.list.right() + 8) as u32;
            let h = (lay.list.bottom() + 8) as u32;
            let mut c = Canvas::with_scale(w * s as u32, h * s as u32, s);
            let p = Paint { s, ..theme.paint() };
            droplist::draw(
                &t.list,
                &mut c,
                &text,
                &p,
                &lay,
                theme.fonts.size_px * s as u32,
            );
            let lit = Rect::new(
                lay.list.x + 1,
                lay.list.y + 1,
                lay.list.width - 2,
                lay.row_h,
            );
            assert_eq!(
                c.get((lit.right() - 2) * s, (lit.y + lit.height / 2) * s),
                theme.colors.hilight.argb(),
                "{i:?} @{s}: Down lit the first row"
            );
            got.push((format!("{i:?} {s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/searchterms", &got);
}

#[test]
fn a_list_wider_than_its_field_ends_at_the_fields_right_edge() {
    use crate::controls::hosted::{Anchor, Hosted};
    let (mut t, _) = typed("");
    let field = Rect::new(100, 10, 60, 21);
    let cm = Theme::default().controls();
    t.list.min_width = 90;
    let lay = layout(&t.list, field, None, &cm);
    assert_eq!((lay.list.x, lay.list.right()), (70, 160));
    let popped = droplist::Popped {
        owner: &mut t,
        field,
        cm,
        px: 11,
    };
    assert!(popped.under_typing(), "its popup leaves the box the keys");
    let spots = popped.spots();
    assert!(
        matches!(spots[0].anchor, Anchor::Below(r) if (r.x, r.right()) == (70, 160)),
        "the popup opens under the list's own span"
    );
}
