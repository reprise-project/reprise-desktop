use super::*;
use crate::access::{self, accesskit::Role};
use crate::controls::breadcrumb::Crumb;
use crate::interface::Interface;
use crate::interfaces;
use crate::pins::fnv;
use crate::theme::{Color, TextUnits, Theme};

const PX: u32 = 11;
const ROW_W: i32 = 792;

/// Every character 6 px wide.
fn stub() -> TextRenderer {
    TextRenderer::stub(PX, |_| 6)
}

fn glass(mode: crate::glass::Mode) -> Theme {
    let g = crate::glass::Settings {
        mode,
        ..Default::default()
    };
    interfaces::theme_with(Interface::Glass, Default::default(), false, &g)
}

fn cm() -> ControlMetrics {
    glass(crate::glass::Mode::Light)
        .look
        .controls_at_100()
        .grown(TextUnits::default())
}

fn lay() -> Layout {
    let cm = cm();
    layout(Rect::new(0, 0, ROW_W, height(&cm)), &cm)
}

/// Control Panel > Network > Network Connections.
fn trail() -> NavRow {
    let mut nr = NavRow::default();
    let crumb = |label: &str| Crumb {
        label: label.into(),
        target: label.into(),
    };
    let crumbs = vec![
        crumb("Control Panel"),
        crumb("Network"),
        crumb("Network Connections"),
    ];
    nr.crumbs.set_place(crumbs, None, "Network Connections");
    nr.search.set_cue("Network Connections");
    nr
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn hit_at(nr: &NavRow, field: Option<&AddressBar>, (x, y): (i32, i32)) -> Option<Hit> {
    hit(nr, &lay(), field, &stub(), PX, &cm(), x, y)
}

#[test]
fn the_buttons_address_and_search_share_one_row() {
    let l = lay();
    assert_eq!(l.row.height, 34);
    assert_eq!(l.back_fwd(), Rect::new(2, 3, 72, 29));
    assert_eq!(l.address, Rect::new(76, 6, 599, 22), "the spare width");
    assert_eq!(l.search, Rect::new(681, 6, 109, 22), "109 wide, 2 px in");
}

#[test]
fn at_the_least_width_the_address_keeps_its_least_and_nothing_overlaps() {
    for pct in [100, 150, 200] {
        let cm = glass(crate::glass::Mode::Light)
            .with_text_size(pct)
            .controls();
        let w = min_width(&cm);
        let l = layout(Rect::new(0, 0, w, height(&cm)), &cm);
        assert_eq!(l.address.width, cm.text.len(ADDRESS_MIN), "{pct}%");
        assert!(l.back_fwd().right() <= l.address.x, "{pct}%");
        assert!(l.address.right() < l.search.x, "{pct}%");
        assert!(l.search.right() < w, "{pct}%");
    }
}

#[test]
fn a_point_hits_the_part_under_it_and_the_field_while_the_host_edits() {
    let nr = trail();
    let l = lay();
    let bl = nr.crumbs_layout(&l, &stub(), PX, &cm());
    let back = mid(l.buttons.back);
    assert_eq!(
        hit_at(&nr, None, back),
        Some(Hit::Buttons(navbuttons::Hit::Back))
    );
    let seg = mid(bl.segments[1].button);
    assert_eq!(
        hit_at(&nr, None, seg),
        Some(Hit::Crumbs(breadcrumb::Hit::Segment(1)))
    );
    assert_eq!(
        hit_at(&nr, None, mid(l.search)),
        Some(Hit::Search(searchfield::Hit::Field))
    );
    let gap = (l.address.right() + 2, l.address.y + 4);
    assert_eq!(hit_at(&nr, None, gap), Some(Hit::Row));
    assert_eq!(hit_at(&nr, None, (10, l.row.bottom() + 1)), None);
    let edit = AddressBar::new(Vec::new(), 0, None);
    assert!(
        matches!(hit_at(&nr, Some(&edit), seg), Some(Hit::Field(_))),
        "the host's field covers the crumbs"
    );
}

#[test]
fn a_crumb_fires_on_a_release_over_itself_and_the_icon_starts_the_edit() {
    let mut nr = trail();
    let l = lay();
    let (text, cm) = (stub(), cm());
    let bl = nr.crumbs_layout(&l, &text, PX, &cm);
    let (x, y) = mid(bl.segments[0].button);
    let h = hit(&nr, &l, None, &text, PX, &cm, x, y).expect("on the row");
    assert_eq!(
        nr.press(h, x, false, &l, &text, PX, &cm),
        Event::Crumb(breadcrumb::Event::Redraw)
    );
    assert_eq!(nr.held(), Some(Held::Crumbs));
    let go = breadcrumb::Event::Go("Control Panel".into());
    assert_eq!(nr.release(&l, &text, PX, &cm, x, y), Some(Event::Crumb(go)));
    assert_eq!(nr.release(&l, &text, PX, &cm, x, y), None, "nothing held");
    let icon = Hit::Crumbs(breadcrumb::Hit::Icon);
    assert_eq!(
        nr.press(icon, bl.icon.x, false, &l, &text, PX, &cm),
        Event::EditAddress
    );
}

#[test]
fn back_is_greyed_with_no_place_behind_and_the_clear_button_empties_the_search() {
    let mut nr = trail();
    let l = lay();
    let (text, cm) = (stub(), cm());
    let back = Hit::Buttons(navbuttons::Hit::Back);
    assert_eq!(nr.press(back, 0, false, &l, &text, PX, &cm), Event::Redraw);
    assert_eq!(nr.held(), None, "a greyed Back holds nothing");
    let recent = Hit::Buttons(navbuttons::Hit::Recent);
    assert_eq!(
        nr.press(recent, 0, false, &l, &text, PX, &cm),
        Event::Redraw,
        "nothing recent"
    );
    let field = Hit::Search(searchfield::Hit::Field);
    assert_eq!(
        nr.press(field, l.search.x + 9, false, &l, &text, PX, &cm),
        Event::SearchFocus
    );
    nr.search.edit = crate::textedit::TextEdit::new("wire", false);
    let (x, y) = mid(searchfield::clear_rect(l.search, cm.text));
    let clear = hit(&nr, &l, None, &text, PX, &cm, x, y).expect("on the row");
    assert_eq!(clear, Hit::Search(searchfield::Hit::Clear));
    nr.press(clear, x, false, &l, &text, PX, &cm);
    assert_eq!(nr.held(), Some(Held::Clear));
    assert_eq!(
        nr.release(&l, &text, PX, &cm, x, y),
        Some(Event::SearchCleared)
    );
    assert_eq!(nr.search.text(), "");
}

#[test]
fn hover_lights_a_crumb_only_while_the_address_is_not_edited() {
    let mut nr = trail();
    let l = lay();
    let (text, cm) = (stub(), cm());
    let bl = nr.crumbs_layout(&l, &text, PX, &cm);
    let (x, y) = mid(bl.segments[2].button);
    assert!(nr.hover(&l, false, &text, PX, &cm, x, y));
    assert_eq!(nr.crumbs.hot, Some(breadcrumb::Part::Segment(2)));
    assert!(
        nr.hover(&l, true, &text, PX, &cm, x, y),
        "editing puts it out"
    );
    assert_eq!(nr.crumbs.hot, None);
    nr.hover(&l, false, &text, PX, &cm, x, y);
    assert!(nr.leave());
    assert!(!nr.leave());
}

#[test]
fn access_names_the_buttons_each_crumb_and_the_search_field() {
    let nr = trail();
    let l = lay();
    let mut t = Tree::window("Network Connections", (ROW_W, 40));
    let nodes = access(&nr, &l, None, &stub(), PX, &cm(), &mut t, access::ROOT);
    t.find(Role::Button, "Back").expect("Back");
    t.find(Role::Button, "Forward").expect("Forward");
    for name in ["Control Panel", "Network", "Network Connections"] {
        t.find(Role::Button, name).expect(name);
    }
    assert_eq!(t.get(nodes.address).map(|n| n.role()), Some(Role::Toolbar));
    let search = t.get(nodes.search).expect("the search field");
    assert_eq!(search.role(), Role::TextInput);
}

fn split(search_w: i32) -> Layout {
    let cm = cm();
    split_layout(Rect::new(0, 0, ROW_W, height(&cm)), search_w, &cm)
}

fn click(x: i32, time: u32) -> Click {
    Click {
        x,
        y: 10,
        time,
        double_ms: 500,
    }
}

#[test]
fn the_split_layout_at_the_default_width_is_the_plain_one_with_the_gap_a_splitter() {
    let (l, plain) = (split(searchfield::NAV_WIDTH), lay());
    assert_eq!((l.address, l.search), (plain.address, plain.search));
    assert_eq!(plain.splitter, None);
    assert_eq!(l.splitter, Some(Rect::new(675, 0, 6, 34)));
}

#[test]
fn a_split_search_field_keeps_its_least_and_leaves_the_address_its_least() {
    for pct in [100, 150, 200] {
        let cm = glass(crate::glass::Mode::Light)
            .with_text_size(pct)
            .controls();
        let row = Rect::new(0, 0, ROW_W, height(&cm));
        let wide = split_layout(row, 5000, &cm);
        assert_eq!(wide.address.width, cm.text.len(ADDRESS_MIN), "{pct}%");
        assert_eq!(wide.search.right(), ROW_W - 2, "{pct}%");
        let narrow = split_layout(row, 1, &cm);
        assert_eq!(narrow.search.width, cm.text.len(SEARCH_MIN), "{pct}%");
        let s = narrow.splitter.expect("the splitter");
        assert_eq!(
            (s.x, s.right()),
            (narrow.address.right(), narrow.search.x),
            "{pct}%"
        );
    }
}

#[test]
fn the_gap_hits_the_splitter_with_the_sideways_arrow_only_in_the_split_layout() {
    let (nr, l) = (trail(), split(searchfield::NAV_WIDTH));
    let (x, y) = (677, 2);
    let at = |l: &Layout| hit(&nr, l, None, &stub(), PX, &cm(), x, y);
    assert_eq!(at(&l), Some(Hit::Splitter));
    assert_eq!(at(&lay()), Some(Hit::Row));
    assert_eq!(
        shape(&nr, &l, None, &stub(), PX, &cm(), x, y),
        Some(Shape::ColResize)
    );
}

#[test]
fn a_held_splitter_gives_the_width_under_the_pointer_and_lets_go_on_release() {
    let mut nr = trail();
    let l = split(searchfield::NAV_WIDTH);
    assert_eq!(nr.press_splitter(&l, click(677, 0)), Event::Redraw);
    assert_eq!(nr.held(), Some(Held::Splitter));
    assert_eq!(nr.splitter_drag(&l, 627, &cm()), Some(159), "50 px left");
    assert_eq!(nr.splitter_drag(&l, 0, &cm()), Some(790 - 76 - 120 - 6));
    assert_eq!(nr.splitter_drag(&l, 2000, &cm()), Some(SEARCH_MIN));
    let release = nr.release(&l, &stub(), PX, &cm(), 627, 10);
    assert_eq!(release, Some(Event::SplitterReleased));
    assert_eq!(nr.held(), None);
    assert_eq!(nr.splitter_drag(&l, 627, &cm()), None);
}

#[test]
fn a_drag_at_any_text_size_lands_the_splitter_on_the_pointer_and_keeps_the_address_least() {
    for pct in [100, 150, 200] {
        let cm = glass(crate::glass::Mode::Light)
            .with_text_size(pct)
            .controls();
        let row = Rect::new(0, 0, ROW_W, height(&cm));
        let l = split_layout(row, searchfield::NAV_WIDTH, &cm);
        let s = l.splitter.expect("the splitter");
        let mut nr = trail();
        nr.press_splitter(&l, click(s.x + 2, 0));
        for x in [s.x - 101, s.x - 50, s.x + 7] {
            let w = nr.splitter_drag(&l, x, &cm).expect("held");
            let to = split_layout(row, w, &cm).splitter.expect("the splitter");
            let off = to.x - (x - 2);
            assert!((0..cm.text.len(2)).contains(&off), "{pct}% x {x}: {off}");
        }
        let w = nr.splitter_drag(&l, 0, &cm).expect("held");
        let wide = split_layout(row, w, &cm);
        assert_eq!(wide.address.width, cm.text.len(ADDRESS_MIN), "{pct}%");
    }
}

#[test]
fn a_press_elsewhere_breaks_a_double_click_on_the_splitter() {
    let mut nr = trail();
    let l = split(searchfield::NAV_WIDTH);
    nr.press_splitter(&l, click(677, 1000));
    nr.release(&l, &stub(), PX, &cm(), 677, 10);
    nr.press_elsewhere();
    assert_eq!(nr.press_splitter(&l, click(677, 1100)), Event::Redraw);
}

#[test]
fn a_double_click_on_the_splitter_asks_for_the_default_width_and_holds_nothing() {
    let mut nr = trail();
    let l = split(200);
    nr.press_splitter(&l, click(677, 1000));
    nr.release(&l, &stub(), PX, &cm(), 677, 10);
    assert_eq!(
        nr.press_splitter(&l, click(677, 1200)),
        Event::SplitterReset
    );
    assert_eq!(nr.held(), None);
    assert_eq!(
        nr.press_splitter(&l, click(677, 1300)),
        Event::Redraw,
        "a third press starts over"
    );
}

#[test]
fn access_names_the_splitter_only_in_the_split_layout() {
    let nr = trail();
    for (l, shown) in [(lay(), false), (split(searchfield::NAV_WIDTH), true)] {
        let mut t = Tree::window("Network Connections", (ROW_W, 40));
        access(&nr, &l, None, &stub(), PX, &cm(), &mut t, access::ROOT);
        let node = t.find(Role::Splitter, "Resize the search box");
        assert_eq!(node.is_some(), shown);
    }
}

/// The glass's own blue, which the row lies over.
const GLASS: Color = Color::rgb(0x23, 0x60, 0x9C);

fn drawn(theme: &Theme, nr: &NavRow, focus: Option<Focus>, s: i32) -> Canvas {
    let text = TextRenderer::load(&theme.fonts);
    let cm = theme.controls();
    let l = layout(Rect::new(0, 0, 400, height(&cm)), &cm);
    let scaled = theme.scaled(s);
    let mut c = Canvas::new((400 * s) as u32, ((l.row.height + 2) * s) as u32);
    c.fill_rect(c.bounds(), GLASS);
    let px = theme.fonts.size_px;
    let caret = Caret::new(true, true);
    draw(
        &mut c,
        &text,
        &scaled.paint(),
        nr,
        &l,
        None,
        focus,
        caret,
        px,
        &cm,
    );
    c
}

#[test]
fn the_row_clears_its_whole_rect_at_scale_2() {
    let theme = glass(crate::glass::Mode::Light);
    let c = drawn(&theme, &trail(), None, 2);
    let h = height(&theme.controls());
    assert_eq!(c.get(399 * 2, h), 0, "the row's far right is clear");
}

#[test]
fn the_row_pins_over_glass_light_and_dark_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut hot = trail();
    hot.crumbs.hot = Some(breadcrumb::Part::Segment(1));
    let mut typed = trail();
    typed.search.edit = crate::textedit::TextEdit::new("wire", false);
    let states = [
        ("rest", trail(), None),
        ("crumb hot", hot, None),
        ("search", typed, Some(Focus::Search)),
    ];
    let mut got = Vec::new();
    for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
        let theme = glass(mode);
        for (name, nr, focus) in &states {
            for s in [1, 2] {
                let c = drawn(&theme, nr, *focus, s);
                got.push((format!("{mode:?} {name} @{s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("controls/navrow", &got);
}

#[test]
fn under_glass_the_closing_rows_carry_the_client_top_edge_on_the_glass() {
    let theme = glass(crate::glass::Mode::Light);
    let h = height(&theme.controls());
    let closing = theme.controls().rebar.closing;
    for s in [1, 2] {
        let mut c = drawn(&theme, &trail(), None, s);
        assert_eq!(
            c.take_glass_top(),
            h + closing,
            "the glass runs down the closing rows"
        );
        let scaled = theme.scaled(s);
        let edge = scaled
            .look
            .style()
            .unwrap()
            .part(Part::ClientTopEdge)
            .unwrap();
        let state = match theme.active {
            true => State::Normal,
            false => State::Inactive,
        };
        let f = edge.frame(state);
        for row in 0..closing * s {
            assert_eq!(
                c.get(200 * s, h * s + row),
                edge.atlas.get(f.x, f.y + row),
                "at {s}: closing row {row} is the edge's"
            );
        }
    }
}
