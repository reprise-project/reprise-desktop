use super::*;
use crate::look::classic_paint;
use crate::theme::{FontConfig, Theme};

/// The header strip's top row, Name column's left edge, title ink start and sort arrow box.
const HEADER_Y: i32 = 83;
const COL0_X: i32 = 204;
const TITLE_X: i32 = 210;
const ARROW_BOX: (i32, i32, i32, i32) = (246, 89, 7, 4);
const HSCROLL: (i32, i32) = (558, 573);
/// The rename box, text origin inside it and the label it replaced.
const EDIT_BOX: (i32, i32, i32, i32) = (265, 217, 146, 17);
const EDIT_TEXT_X: i32 = 270;
const EDIT_LABEL_X: i32 = 268;
/// The group rule: left end at the body's edge, and 150 px along it.
const LINE_LEFT: Color = Color::rgb(166, 202, 240);
const LINE_MID: Color = Color::rgb(210, 228, 247);

fn view(n: usize) -> ListView {
    ListView {
        columns: vec![Column::new("Name", 120), Column::new("Size", 60)],
        rows: (0..n)
            .map(|i| Row {
                icon: None,
                cells: vec![format!("file{i}.txt"), format!("{i} KB")],
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn a_second_press_on_a_row_in_time_and_place_activates_it() {
    let mut lv = view(3);
    let lay = layout(&lv, Rect::new(0, 0, 200, 100), &ControlMetrics::CLASSIC);
    let (x, y) = (lay.body.x + 10, lay.body.y + 3);
    let press = |lv: &mut ListView, x: i32, y: i32, time: u32| {
        let at = Click {
            x,
            y,
            time,
            double_ms: 500,
        };
        lv.activated(lv.hit(&lay, x, y), at)
    };
    assert_eq!(press(&mut lv, x, y, 1000), None, "a first press");
    assert_eq!(press(&mut lv, x + 4, y + 4, 1499), Some(0), "the same row");
    assert_eq!(press(&mut lv, x + 4, y + 4, 1550), None, "a third press");

    press(&mut lv, x, y, 3000);
    assert_eq!(press(&mut lv, x, y + ROW_H, 3100), None, "another row");
    press(&mut lv, x, y, 5000);
    assert_eq!(press(&mut lv, x, y, 5500), None, "too slow");
    press(&mut lv, x, y, 7000);
    assert_eq!(press(&mut lv, x + 5, y, 7100), None, "too far");
    press(&mut lv, x, y, 9000);
    press(&mut lv, x, lay.body.bottom() - 2, 9100);
    assert_eq!(press(&mut lv, x, y, 9200), None, "the background between");
}

/// The vertical bar answers page and thumb hits; `top_at` maps a dragged thumb back to a row.
#[test]
fn the_track_pages_and_the_thumb_drags() {
    let mut lv = view(40);
    let r = Rect::new(0, 0, 200, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let sb = lay.scrollbar.expect("a vertical bar");
    assert_eq!(
        lv.hit(&lay, sb.x + 2, sb.bottom() - 3),
        Hit::VBar(BarHit::Forward)
    );
    assert_eq!(
        lv.hit(
            &lay,
            sb.x + 2,
            sb.bottom() - ControlMetrics::CLASSIC.scroll - 2
        ),
        Hit::VBar(BarHit::PageForward)
    );
    let p = scrollbar_parts(sb, 1, lv.top, lay.rows, lv.slots(), false, lay.thumb_min);
    let thumb = p.thumb.expect("a thumb");
    let Hit::VBar(BarHit::Thumb(grab)) = lv.hit(&lay, thumb.x + 2, thumb.y + 3) else {
        panic!("the thumb");
    };
    assert_eq!(grab, 3);
    assert_eq!(lv.top_at(&lay, thumb.y + 3, grab), 0, "not moved yet");
    let bottom = lv.top_at(&lay, sb.bottom(), grab);
    assert_eq!(bottom, lv.max_top(&lay), "dragged past the end clamps");
    lv.top = bottom;
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(
        lv.hit(&lay, sb.x + 2, sb.y + ControlMetrics::CLASSIC.scroll + 2),
        Hit::VBar(BarHit::PageBack)
    );
}

/// With groups the bar counts slots, headers included; `top_at` stays within `max_top`.
#[test]
fn a_grouped_thumb_drags_to_rows_within_max_top() {
    let mut lv = view(20);
    lv.groups = vec![
        Group {
            title: "A".into(),
            first: 0,
        },
        Group {
            title: "B".into(),
            first: 10,
        },
    ];
    let r = Rect::new(0, 0, 200, 4 + HEADER_H + 6 * ROW_H);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let sb = lay.scrollbar.expect("a vertical bar");
    let bottom = lv.top_at(&lay, sb.bottom(), 0);
    assert_eq!(bottom, lv.max_top(&lay), "dragged past the end clamps");
    lv.top = 12;
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let p = scrollbar_parts(
        sb,
        1,
        lv.top_slot(&lay),
        lay.rows,
        lv.slots(),
        false,
        lay.thumb_min,
    );
    let thumb = p.thumb.expect("a thumb");
    assert_eq!(lv.top_at(&lay, thumb.y, 0), 12, "the thumb stays put");
}

/// `follow` scrolls a grouped list just far enough that the focused row and its header fit.
#[test]
fn follow_brings_a_grouped_row_just_into_view() {
    let mut lv = view(20);
    lv.groups = vec![
        Group {
            title: "A".into(),
            first: 0,
        },
        Group {
            title: "B".into(),
            first: 10,
        },
    ];
    let r = Rect::new(0, 0, 200, 4 + HEADER_H + 6 * ROW_H);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    lv.select(Some(12), &lay);
    assert_eq!(lv.top, 9);
    lv.select(Some(19), &lay);
    assert_eq!(lv.top, 14, "the last six rows");
    lv.select(Some(11), &lay);
    assert_eq!(lv.top, 11, "up to the row itself");
    let short = layout(
        &lv,
        Rect::new(0, 0, 200, 4 + HEADER_H + ROW_H - 1),
        &ControlMetrics::CLASSIC,
    );
    lv.top = 0;
    lv.select(Some(10), &short);
    assert_eq!(lv.top, 10);
}

#[test]
fn slot_rects_place_each_row_where_row_rect_does() {
    let heads = |firsts: &[usize]| -> Vec<Group> {
        (firsts.iter())
            .map(|&first| Group {
                title: "G".into(),
                first,
            })
            .collect()
    };
    let r = Rect::new(0, 0, 200, 4 + HEADER_H + 6 * ROW_H);
    for groups in [heads(&[]), heads(&[0, 5, 10, 11]), heads(&[3, 10])] {
        for top in [0, 10, 12] {
            let mut lv = view(20);
            lv.groups = groups.clone();
            lv.top = top;
            let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
            assert_eq!(lv.top_in(&lay), top);
            let (rows, headers) = lv.slot_rects(&lay);
            let each: Vec<Rect> = (0..20).map(|i| lv.row_rect(&lay, i)).collect();
            assert_eq!(rows, each, "groups {groups:?}, top {top}");
            let over: Vec<Rect> = (groups.iter())
                .map(|g| {
                    let row = each[g.first];
                    Rect::new(row.x, row.y - GROUP_H, row.width, GROUP_H)
                })
                .collect();
            assert_eq!(headers, over, "each header sits on its first row");
        }
    }
}

#[test]
fn a_row_above_a_group_starting_at_top_sits_right_above_its_header() {
    let mut lv = view(20);
    lv.groups = vec![
        Group {
            title: "A".into(),
            first: 0,
        },
        Group {
            title: "B".into(),
            first: 10,
        },
    ];
    lv.top = 10;
    let lay = layout(
        &lv,
        Rect::new(0, 0, 200, 4 + HEADER_H + 6 * ROW_H),
        &ControlMetrics::CLASSIC,
    );
    assert_eq!(lv.top_in(&lay), 10);
    assert_eq!(lv.row_rect(&lay, 10).y, lay.body.y + GROUP_H);
    assert_eq!(lv.row_rect(&lay, 9).y, lay.body.y - ROW_H);
}

#[test]
fn a_reader_scrolls_a_row_out_of_view_in_without_picking_it() {
    use crate::access::{Published, ROOT, Tree};
    let mut lv = view(20);
    lv.selection.focus = Some(0);
    lv.top = 4;
    let r = Rect::new(0, 0, 200, 4 + HEADER_H + 6 * ROW_H);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let mut tree = Tree::window("", (200, 200));
    lv.access(&lay, &mut tree, ROOT, "list", "List");
    let row = |i| {
        tree.find(Role::ListBoxOption, &format!("file{i}.txt"))
            .unwrap()
    };
    let (above, shown, below) = (row(0), row(4), row(10));
    let mut p = Published::default();
    p.update(tree);
    assert_eq!(p.reveal(shown), None, "the top row shows");
    assert_eq!(
        p.reveal(above).map(|r| r.row),
        Some(0),
        "the focused row above the view"
    );
    assert_eq!(
        p.target(above),
        None,
        "a click there would land on the header"
    );
    assert_eq!(p.reveal(below).map(|r| r.row), Some(10));
    assert!(lv.reveal(15, &lay));
    assert_eq!(lv.top, 10, "row 15 is the last row shown");
    assert!(lv.reveal(3, &lay));
    assert_eq!(lv.top, 3);
    assert!(!lv.reveal(5, &lay), "a row in view stays put");
    assert_eq!(lv.selection.focus, Some(0), "the pick stays");
}

#[test]
fn a_long_list_publishes_the_rows_in_view_and_the_focused_row() {
    use crate::access::{ROOT, Tree};
    let mut lv = view(10_000);
    lv.selection.focus = Some(9_000);
    lv.top = 100;
    let r = Rect::new(0, 0, 200, 4 + HEADER_H + 30 * ROW_H);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let n = lay.rows;
    assert!((28..=30).contains(&n));
    let mut tree = Tree::window("", (200, r.height));
    lv.access(&lay, &mut tree, ROOT, "list", "List");
    let list = tree.get(ROOT).unwrap().children()[1];
    assert_eq!(
        tree.get(list).unwrap().role(),
        Role::ListBox,
        "after the header"
    );
    assert_eq!(
        tree.find(Role::ListBox, "List"),
        Some(list),
        "the list's name"
    );
    let node = tree.get(list).unwrap();
    let rows = node.children();
    assert_eq!(
        rows.len(),
        n + 2,
        "the rows in view, the one cut by the edge and the focused row"
    );
    let first = tree.get(rows[0]).unwrap();
    assert_eq!(first.label(), Some("file100.txt"));
    assert_eq!(
        crate::access::heard_place(&tree, rows[0]),
        (Some(101), Some(10_000)),
        "the 101st of 10,000 rows"
    );
    let last = tree.get(rows[n + 1]).unwrap();
    assert_eq!(last.label(), Some("file9000.txt"));
    let row_h = f64::from(lay.row_h());
    assert_eq!(node.scroll_y(), Some(100.0 * row_h));
    assert_eq!(node.scroll_y_max(), Some((10_000 - n) as f64 * row_h));
}

#[test]
fn an_open_name_edit_is_a_text_input_under_its_row_and_takes_the_focus() {
    use crate::access::{ROOT, Tree};
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(5);
    lv.selection.focus = Some(0);
    lv.edit = Some((2, TextEdit::new("file2.txt", true)));
    let lay = layout(&lv, Rect::new(0, 0, 200, 120), &ControlMetrics::CLASSIC);
    let mut tree = Tree::window("", (200, 120));
    let focus = lv.access_editing(&lay, &text, 11, &mut tree, ROOT, "list", "List");
    let row = tree.find(Role::ListBoxOption, "file2.txt").unwrap();
    assert_eq!(tree.get(focus).unwrap().role(), Role::TextInput);
    assert!(tree.get(row).unwrap().children().contains(&focus));
    let mut plain = Tree::window("", (200, 120));
    let focus = lv.access(&lay, &mut plain, ROOT, "list", "List");
    assert_eq!(plain.get(focus).unwrap().role(), Role::ListBoxOption);
}

fn render(lv: &ListView, r: Rect) -> (Canvas, Layout, Theme) {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let lay = layout(lv, r, &ControlMetrics::CLASSIC);
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        lv,
        &lay,
        None,
        theme.fonts.size_px,
    );
    (c, lay, theme)
}

/// The sorted column's band is the window colour 8/255 toward the window text.
#[test]
fn the_sort_band_tints_the_schemes_window() {
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(2);
    lv.sort = Some((1, true));
    lv.sort_tint = true;
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let mut dark = Theme::default().colors;
    dark.window = Color::rgb(32, 32, 32);
    dark.window_text = Color::rgb(255, 255, 255);
    for (cs, band) in [
        (Theme::default().colors, Color::rgb(247, 247, 247)),
        (dark, Color::rgb(39, 39, 39)),
    ] {
        let mut c = Canvas::new(300, 100);
        draw(&mut c, &text, &classic_paint(&cs, 1), &lv, &lay, None, 11);
        let y = lay.body.bottom() - 2;
        assert_eq!(c.get(150, y), band.argb(), "the Size column's band");
        assert_eq!(c.get(60, y), cs.window.argb(), "the Name column");
    }
}

/// A group's rule fades into the window colour, so on a dark window its far end is dark.
#[test]
fn the_group_rule_fades_into_a_dark_window() {
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(2);
    lv.groups = vec![Group {
        title: "A".into(),
        first: 0,
    }];
    let r = Rect::new(0, 0, 400, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let mut cs = Theme::default().colors;
    cs.window = Color::rgb(32, 32, 32);
    cs.window_text = Color::rgb(255, 255, 255);
    let mut c = Canvas::new(400, 100);
    draw(&mut c, &text, &classic_paint(&cs, 1), &lv, &lay, None, 11);
    let (x, y) = (lay.body.x + GROUP_LINE_W - 1, lay.body.y + GROUP_RULE_Y);
    assert_eq!(
        c.get(x, y),
        Color::rgb(33, 33, 33).argb(),
        "the rule's last px"
    );
}

#[test]
fn under_high_contrast_the_group_rule_fades_from_the_window_text() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(2);
    lv.groups = vec![Group {
        title: "A".into(),
        first: 0,
    }];
    let lay = layout(&lv, Rect::new(0, 0, 400, 100), &ControlMetrics::CLASSIC);
    for (name, theme) in crate::schemes::high_contrast_themes() {
        let p = theme.paint();
        let mut c = Canvas::new(400, 100);
        draw(&mut c, &text, &p, &lv, &lay, None, 11);
        let y = lay.body.y + GROUP_RULE_Y;
        assert_eq!(
            c.get(lay.body.x, y),
            p.cs.window_text.argb(),
            "{name}: the left end"
        );
        let odd = (lay.body.x..lay.body.right())
            .map(|x| c.get(x, y))
            .find(|&v| !crate::schemes::in_scheme(p.cs, v));
        assert_eq!(odd, None, "{name}: the rule is the scheme's");
    }
}

#[test]
fn layout_hits_and_scrolls() {
    let lv = view(3);
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lay.header, Rect::new(2, 2, 296, HEADER_H));
    assert_eq!(lay.body.y, 2 + HEADER_H);
    assert!(lay.scrollbar.is_none());
    assert!(lay.hscroll.is_none());
    assert_eq!(lay.total_w, 180);
    assert_eq!(lv.hit(&lay, 10, 5), Hit::Header(0));
    assert_eq!(lv.hit(&lay, 130, 5), Hit::Header(1));
    assert_eq!(lv.hit(&lay, 10, lay.body.y + ROW_H + 3), Hit::Row(1));
    assert_eq!(
        lv.hit(&lay, 10, lay.body.y + 3 * ROW_H + 3),
        Hit::Background
    );
    assert_eq!(lv.hit(&lay, 1, 1), Hit::Nothing);
    let mut many = view(20);
    let lay = layout(&many, r, &ControlMetrics::CLASSIC);
    assert!(lay.scrollbar.is_some());
    assert_eq!(lay.rows, (96 - HEADER_H) as usize / ROW_H as usize);
    assert!(many.step(1, &lay, Mods::default()));
    assert_eq!(many.selection.focus, Some(0));
    many.step(100, &lay, Mods::default());
    assert_eq!(many.selection.focus, Some(19));
    assert_eq!(many.top, 20 - lay.rows);
    many.step(-100, &lay, Mods::default());
    assert_eq!((many.selection.focus, many.top), (Some(0), 0));
    assert!(many.scroll(2, &lay));
    assert_eq!(
        lv.hit(&lay, lay.scrollbar.unwrap().x + 3, lay.body.y + 3),
        Hit::VBar(BarHit::Back)
    );
}

/// Scrolled columns, highlight, rename box and check box stay inside the rows' box and header strip.
#[test]
fn scrolled_contents_stay_inside_the_body_and_header() {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let mut lv = view(20);
    lv.resize_column(0, 400);
    lv.checks = Some(vec![true; 20]);
    lv.select(
        Some(3),
        &layout(&lv, Rect::new(0, 0, 1, 1), &ControlMetrics::CLASSIC),
    );
    lv.edit = Some((4, TextEdit::new("a long name that runs on", true)));
    let r = Rect::new(20, 30, 200, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    lv.hscroll(40, &lay);
    let sentinel = 0xFF12_3456;
    let mut c = Canvas::new(260, 160);
    c.pixels.fill(sentinel);
    let mut bare = c.clone();
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        &lv,
        &lay,
        None,
        theme.fonts.size_px,
    );
    let empty = ListView {
        columns: Vec::new(),
        ..view(0)
    };
    let bare_lay = Layout {
        total_w: lay.total_w,
        ..layout(&empty, r, &ControlMetrics::CLASSIC)
    };
    draw(
        &mut bare,
        &text,
        &classic_paint(&theme.colors, 1),
        &empty,
        &bare_lay,
        None,
        theme.fonts.size_px,
    );
    let inside = |x, y| lay.header.contains(x, y) || lay.body.contains(x, y);
    for y in 0..160 {
        for x in 0..260 {
            if !inside(x, y) && !r.contains(x, y) {
                assert_eq!(c.get(x, y), sentinel, "outside the rect at ({x}, {y})");
            }
        }
    }
    for y in r.y..r.y + 2 {
        for x in r.x..r.right() {
            assert_eq!(c.get(x, y), bare.get(x, y), "frame at ({x}, {y})");
        }
    }
    for y in r.y..r.bottom() {
        for x in [r.x, r.x + 1, r.right() - 2, r.right() - 1] {
            assert_eq!(c.get(x, y), bare.get(x, y), "frame at ({x}, {y})");
        }
    }
}

#[test]
fn shift_arrow_extends_the_selection() {
    let mut lv = view(6);
    let lay = layout(&lv, Rect::new(0, 0, 300, 200), &ControlMetrics::CLASSIC);
    lv.select(Some(1), &lay);
    let shift = Mods {
        ctrl: false,
        shift: true,
    };
    lv.step(2, &lay, shift);
    assert_eq!(
        lv.selection.set.iter().copied().collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(lv.selection.focus, Some(3));
}

#[test]
fn the_divider_wins_either_side_of_a_column_edge() {
    let lv = view(3);
    let lay = layout(&lv, Rect::new(0, 0, 300, 100), &ControlMetrics::CLASSIC);
    let edge = lay.header.x + lv.columns[0].width;
    for dx in -DIVIDER_GRAB..=DIVIDER_GRAB {
        assert_eq!(lv.hit(&lay, edge + dx, 5), Hit::Divider(0), "dx {dx}");
    }
    assert_eq!(lv.hit(&lay, edge - DIVIDER_GRAB - 1, 5), Hit::Header(0));
    assert_eq!(lv.hit(&lay, edge + DIVIDER_GRAB + 1, 5), Hit::Header(1));
    assert_eq!(lv.hit(&lay, edge, 5).shape(), Shape::ColResize);
    assert_eq!(
        lv.hit(&lay, edge + DIVIDER_GRAB + 1, 5).shape(),
        Shape::Default
    );
}

#[test]
fn columns_lay_out_grown_by_the_text_size() {
    let lv = view(3);
    let r = Rect::new(0, 0, 600, 200);
    for (pct, k) in [(100, 1), (200, 2)] {
        let cm = Theme::default().with_text_size(pct).controls();
        let lay = layout(&lv, r, &cm);
        assert_eq!(lay.total_w, k * 180, "{pct}%: the columns' width");
        let edge = lay.header.x + k * 120;
        assert_eq!(lv.hit(&lay, edge, 5), Hit::Divider(0), "{pct}%");
        assert_eq!(lv.hit(&lay, edge + k * 60, 5), Hit::Divider(1), "{pct}%");
    }
    assert_eq!(lv.columns[0].width, 120, "laying out keeps the 100% width");
}

/// A title or cell wider than its column widens it to show whole when drawn, a cell only up
/// to the cap; columns that fit keep their width.
#[test]
fn columns_widen_to_their_titles_and_cells() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let mut lv = view(2);
    lv.columns[1] = Column::new("Size on the disk", 30);
    lv.rows[1].cells[0] = "a rather long file name.txt".into();
    lv.fit_titles(&text, &theme.paint(), 11, TextUnits::ONE);
    assert_eq!(lv.columns[0].width, 120, "Name fits");
    let title = lv.columns[1].width;
    assert!(title > 30, "the title widened its column to {title}");
    lv.fit_cells(0, &text, 11, TextUnits::ONE, 400);
    let name = lv.columns[0].width;
    assert!(name > 120, "the long name widened Name to {name}");
    let ((), short) = crate::pins::shortened_text(|| {
        render(&lv, Rect::new(0, 0, 600, 120));
    });
    assert!(short.is_empty(), "nothing ellipsized: {short:?}");
    lv.columns[0].width = 120;
    lv.fit_cells(0, &text, 11, TextUnits::ONE, 130);
    assert_eq!(lv.columns[0].width, 130, "held to the cap");
}

/// A column fitted to its title with the sort arrow gives the arrow's room back when the sort
/// moves to another column, which takes the room for its own arrow.
#[test]
fn a_column_the_sort_leaves_gives_back_its_arrow_room() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default().with_text_size(150);
    let p = theme.paint();
    let mut lv = view(2);
    lv.columns = vec![Column::new("Memory", 10), Column::new("Processor", 10)];
    let fit = |lv: &mut ListView, sort: usize| {
        lv.sort = Some((sort, true));
        lv.fit_titles(&text, &p, 16, TextUnits::ONE);
        [lv.columns[0].width, lv.columns[1].width]
    };
    let plain = [0, 1].map(|i| title_width(&lv.columns[i].title, &text, &p, 16, TextUnits::ONE));
    let first = fit(&mut lv, 0);
    assert!(first[0] > plain[0], "the sorted Memory holds its arrow");
    assert_eq!(first[1], plain[1], "Processor fits its title");
    let moved = fit(&mut lv, 1);
    assert_eq!(moved[0], plain[0], "Memory gives the arrow room back");
    assert!(moved[1] > plain[1], "the sorted Processor holds its arrow");
    assert_eq!(fit(&mut lv, 1), moved, "a second fit keeps the widths");
}

#[test]
fn a_filled_column_takes_what_the_grown_columns_leave() {
    let mut lv = view(3);
    lv.fill_column(1, 300, TextUnits::ONE);
    assert_eq!(lv.columns[1].width, 180);
    let cm = Theme::default().with_text_size(200).controls();
    lv.fill_column(1, 301, cm.text);
    assert_eq!(lv.columns[1].width, 30, "half of 301 - 240, rounded down");
    assert_eq!(lv.columns[0].width, 120, "the other columns keep theirs");
    let lay = layout(&lv, Rect::new(0, 0, 305, 200), &cm);
    assert_eq!((lay.body.width, lay.total_w), (301, 300));
    assert!(lay.hscroll.is_none());
    lv.fill_column(1, 100, cm.text);
    assert_eq!(lv.columns[1].width, MIN_COL_W);
}

#[test]
fn a_column_filled_beside_the_bar_leaves_a_scrolled_list_one_bar() {
    let r = Rect::new(0, 0, 304, 100);
    for (pct, scroll) in [(100, 16), (100, 17), (150, 16), (200, 17)] {
        let cm = ControlMetrics {
            scroll,
            ..Theme::default().with_text_size(pct).controls()
        };
        let mut lv = view(40);
        lv.fill_beside_bar(1, r, &cm);
        let lay = layout(&lv, r, &cm);
        assert!(lay.scrollbar.is_some(), "{pct}% {scroll}");
        assert!(
            lay.hscroll.is_none(),
            "no horizontal bar at {pct}% {scroll}"
        );
        assert!(
            lay.body.width - lay.total_w <= 2,
            "filled to the bar at {pct}% {scroll}"
        );
    }
    let mut lv = view(1);
    lv.fill_beside_bar(1, r, &ControlMetrics::CLASSIC);
    assert_eq!(lv.columns[1].width, 300 - 16 - 120);
}

/// A look with a 17 px scrollbar lays both bars 17 px thick; the body gives up 17 px to each.
#[test]
fn a_17_px_scrollbar_takes_17_px_off_the_body_each_way() {
    let mut lv = view(20);
    lv.resize_column(0, 300);
    let r = Rect::new(0, 0, 300, 100);
    let cm = ControlMetrics {
        scroll: 17,
        ..ControlMetrics::CLASSIC
    };
    let lay = layout(&lv, r, &cm);
    let vb = lay.scrollbar.expect("20 rows overflow the body");
    let hb = lay.hscroll.expect("the columns overflow the body");
    assert_eq!(vb, Rect::new(281, 2 + HEADER_H, 17, lay.body.height));
    assert_eq!(hb, Rect::new(2, lay.body.bottom(), 279, 17));
    assert_eq!(vb.right(), r.right() - 2);
    assert_eq!(hb.bottom(), r.bottom() - 2);
}

/// A Blue list lays its bar 17 px thick with a 10 px thumb at least, draws the thumb on the rows
/// `hit` answers Thumb on, and pages either side. Classic's thumb stays 8 px.
#[test]
fn a_blue_bar_is_drawn_where_it_is_hit() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let cm = theme.look.controls_at_100();
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(500);
    lv.top = 250;
    let r = Rect::new(0, 0, 200, 150);
    let lay = layout(&lv, r, &cm);
    let sb = lay.scrollbar.expect("500 rows overflow the body");
    assert_eq!(sb.width, 17);
    let p = scrollbar_parts(sb, 1, lv.top_slot(&lay), lay.rows, lv.slots(), false, 10);
    let thumb = p.thumb.expect("a thumb");
    assert_eq!(thumb.height, 10, "never shorter than 10 px");
    let x = sb.x + sb.width / 2;
    assert_eq!(lv.hit(&lay, x, thumb.y), Hit::VBar(BarHit::Thumb(0)));
    assert_eq!(
        lv.hit(&lay, x, thumb.bottom() - 1),
        Hit::VBar(BarHit::Thumb(9))
    );
    assert_eq!(lv.hit(&lay, x, thumb.y - 1), Hit::VBar(BarHit::PageBack));
    assert_eq!(
        lv.hit(&lay, x, thumb.bottom()),
        Hit::VBar(BarHit::PageForward)
    );
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    draw(&mut c, &text, &theme.paint(), &lv, &lay, None, 11);
    let track = c.get(x, p.track.y);
    let drawn: Vec<i32> = (p.track.y..p.track.bottom())
        .filter(|&y| c.get(x, y) != track)
        .collect();
    assert_eq!(drawn.first(), Some(&thumb.y));
    assert_eq!(drawn.last(), Some(&(thumb.bottom() - 1)));

    let classic = layout(&lv, r, &ControlMetrics::CLASSIC);
    let sb = classic.scrollbar.expect("500 rows overflow the body");
    let p = scrollbar_parts(
        sb,
        1,
        lv.top_slot(&classic),
        classic.rows,
        lv.slots(),
        false,
        8,
    );
    assert_eq!(p.thumb.map(|t| t.height), Some(8));
    assert_eq!(classic.thumb_min, 8);
}

/// After scrolling to the far end, a widening list or narrowing column draws and hits as if
/// scrolled to its new far end (0 once the columns fit): no blank past the last column.
#[test]
fn a_wider_list_holds_its_sideways_scroll_to_the_columns() {
    let text = TextRenderer::load(&FontConfig::default());
    let cs = Theme::default().colors;
    let mut lv = view(3);
    lv.resize_column(0, 300);
    let lay = |r| layout(&lv, r, &ControlMetrics::CLASSIC);
    let narrow = lay(Rect::new(0, 0, 200, 100));
    let mut scrolled = lv.clone();
    scrolled.hscroll(1000, &narrow);
    let far = scrolled.left;
    assert_eq!(far, narrow.total_w - narrow.body.width);
    let shot = |lv: &ListView, l: &Layout| {
        let mut c = Canvas::new(500, 100);
        draw(&mut c, &text, &classic_paint(&cs, 1), lv, l, None, 11);
        c
    };

    let wider = lay(Rect::new(0, 0, 300, 100));
    let end = wider.total_w - wider.body.width;
    assert!((1..far).contains(&end), "still overflowing, by less");
    assert_eq!(scrolled.left_in(&wider), end);
    let held = ListView {
        left: end,
        ..scrolled.clone()
    };
    assert!(
        shot(&scrolled, &wider) == shot(&held, &wider),
        "drawn at the new far end"
    );
    let (x, y) = (wider.header.x + 5, wider.header.y + 5);
    assert_eq!(scrolled.hit(&wider, x, y), held.hit(&wider, x, y));
    assert!(!scrolled.hscroll(1, &wider), "already at the far end");

    scrolled.left = far;
    let roomy = lay(Rect::new(0, 0, 500, 100));
    assert!(roomy.hscroll.is_none());
    assert_eq!(scrolled.left_in(&roomy), 0);
    assert_eq!(
        scrolled.hit(&roomy, roomy.header.x + 5, roomy.header.y + 5),
        Hit::Header(0),
        "the Name column is back in reach"
    );
    assert!(shot(&scrolled, &roomy) == shot(&lv, &roomy));
}

#[test]
fn a_divider_dragged_through_the_pointer_resizes_its_column_at_the_text_size() {
    let u = TextUnits::new(22, 11);
    let cm = ControlMetrics::CLASSIC.grown(u);
    let mut lv = view(3);
    let r = Rect::new(0, 0, 400, 100);
    let lay = layout(&lv, r, &cm);
    let (edge, y) = (lay.header.x + lay.col_w(&lv.columns[0]), lay.header.y + 2);
    assert_eq!(lv.shape(&lay, edge, y), Shape::ColResize);
    assert_eq!(lv.shape(&lay, edge - 20, y), Shape::Default, "on the title");
    let mut ev = |ev: Input| lv.pointer(ev, &lay, r, false);
    assert_eq!(ev(Input::Press(edge, y)), Some(Took::Moved));
    assert_eq!(ev(Input::Motion(edge + 40, y + 30)), Some(Took::Moved));
    assert_eq!(ev(Input::Motion(edge - 400, y)), Some(Took::Moved));
    assert_eq!(ev(Input::Motion(edge + 40, y)), Some(Took::Moved));
    assert_eq!(ev(Input::Release(edge + 40, y)), Some(Took::Same));
    assert_eq!(ev(Input::Motion(edge + 90, y)), None, "the release lets go");
    assert_eq!(lv.columns[0].width, 140, "40 px at 200% is 20 at 100%");
    assert_eq!(lv.columns[1].width, 60);
    lv.pointer(Input::Press(edge + 40, y), &lay, r, false);
    lv.pointer(Input::Motion(edge - 400, y), &lay, r, false);
    assert_eq!(lv.columns[0].width, MIN_COL_W);
    assert_eq!(
        lv.shape(&lay, edge, y + 50),
        Shape::ColResize,
        "through the drag"
    );
    lv.cancel_pointer();
    assert_eq!(lv.shape(&lay, edge, y + 50), Shape::Default);
}

#[test]
fn resizing_a_column_grows_the_total_and_brings_the_hscroll() {
    let mut lv = view(3);
    let r = Rect::new(0, 0, 300, 100);
    assert!(layout(&lv, r, &ControlMetrics::CLASSIC).hscroll.is_none());
    lv.resize_column(0, 300);
    assert_eq!(lv.columns[0].width, 300);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lay.total_w, 360);
    let hb = lay.hscroll.expect("the columns overflow the body");
    assert_eq!(hb.height, HSCROLL.1 - HSCROLL.0 + 1);
    assert_eq!(
        hb,
        Rect::new(
            lay.body.x,
            lay.body.bottom(),
            lay.body.width,
            ControlMetrics::CLASSIC.scroll
        )
    );
    assert_eq!(hb.bottom(), lay.frame.bottom() - 2);
    assert_eq!(lv.hit(&lay, hb.x + 3, hb.y + 3), Hit::HBar(BarHit::Back));
    assert_eq!(
        lv.hit(&lay, hb.right() - 3, hb.y + 3),
        Hit::HBar(BarHit::Forward)
    );
    // The track pages; the thumb reports its grab offset; dragging it to the end scrolls to the last page.
    let p = scrollbar_parts(
        hb,
        1,
        0,
        lay.body.width as usize,
        lay.total_w as usize,
        true,
        lay.thumb_min,
    );
    let thumb = p.thumb.expect("a thumb");
    assert_eq!(
        lv.hit(&lay, thumb.x + 2, hb.y + 3),
        Hit::HBar(BarHit::Thumb(2))
    );
    assert_eq!(
        lv.hit(&lay, thumb.right() + 2, hb.y + 3),
        Hit::HBar(BarHit::PageForward)
    );
    assert_eq!(
        lv.left_at(&lay, p.track.right() + 2, 2),
        lay.total_w - lay.body.width
    );
    assert_eq!(lv.left_at(&lay, p.track.x, 2), 0);
    assert!(lv.hscroll(1000, &lay));
    assert_eq!(lv.left, lay.total_w - lay.body.width);
    assert!(!lv.hscroll(1, &lay));
    assert_eq!(
        lv.hit(&lay, hb.x + ControlMetrics::CLASSIC.scroll + 2, hb.y + 3),
        Hit::HBar(BarHit::PageBack)
    );
    lv.resize_column(0, 1);
    assert_eq!(lv.columns[0].width, MIN_COL_W);
}

#[test]
fn both_bars_leave_each_other_room() {
    let mut lv = view(40);
    lv.resize_column(0, 300);
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let (sb, hb) = (lay.scrollbar.unwrap(), lay.hscroll.unwrap());
    assert_eq!(sb.x, lay.body.right());
    assert_eq!(sb.bottom(), hb.y);
    assert_eq!(hb.right(), sb.x);
    let (c, _, theme) = render(&lv, r);
    assert_eq!(c.get(sb.x + 3, hb.y + 3), theme.colors.button_face.argb());
}

/// Under Blue the header is 20 rows and the rows start right under it; the pointer's column draws
/// lit, the held one sunk.
#[test]
fn a_blue_header_lights_the_column_the_pointer_is_on() {
    let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
    let cm = theme.look.controls_at_100();
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(3);
    let r = Rect::new(0, 0, 200, 4 + 20 + 3 * ROW_H);
    let lay = layout(&lv, r, &cm);
    assert_eq!(lay.header, Rect::new(2, 2, 196, 20));
    assert_eq!(lay.body.y, 22, "the rows start under the header");
    let (x0, x1) = (lay.header.x + 10, lay.header.x + 130);
    assert_eq!(lv.hit(&lay, x1, 10).column(), Some(1));
    assert_eq!(lv.hit(&lay, x1, 30).column(), None, "a row is no column");
    let band = |lv: &ListView| {
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        draw(&mut c, &text, &theme.paint(), lv, &lay, None, 11);
        (c.get(x0, 2 + 17), c.get(x1, 2 + 17), c.get(x1, 2))
    };
    let faces = &crate::blue::Variant::Blue.scheme().header_item;
    let (rest, _, _) = band(&lv);
    lv.header.motion(Some(1));
    let (left, lit, _) = band(&lv);
    assert_eq!(left, rest, "the other column stays at rest");
    assert_ne!(lit, rest, "the lit column's band");
    assert!(
        (lit >> 16 & 0xFF) > (lit & 0xFF) + 0x40,
        "the lit column's band is orange"
    );
    lv.header.press(Some(1), false);
    let (_, _, top) = band(&lv);
    assert_eq!(
        top,
        faces.pressed.down[0].1.argb(),
        "the held column's shadow along its top"
    );
}

#[test]
fn the_sort_arrow_sits_after_the_title() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(3);
    lv.sort = Some((0, true));
    let r = Rect::new(0, 0, 300, 100);
    let (c, lay, theme) = render(&lv, r);
    let cs = &theme.colors;
    let dx = lay.header.x - COL0_X;
    let dy = lay.header.y - HEADER_Y;
    assert_eq!(
        lay.header.x + HEADER_TEXT_X,
        TITLE_X + dx,
        "the title starts at the expected x"
    );
    let title_w = text.measure("Name", false, theme.fonts.size_px);
    let (ax, ay) = (
        lay.header.x + HEADER_TEXT_X + title_w + ARROW_GAP,
        lay.header.y + ARROW_BOX.1 - HEADER_Y,
    );
    assert_eq!((ax, ay), (ARROW_BOX.0 + dx, ARROW_BOX.1 + dy));
    let (arrow_w, arrow_h) = (ARROW_BOX.2, ARROW_BOX.3);
    for row in 0..arrow_h {
        let (w, inset) = (1 + 2 * row, arrow_h - 1 - row);
        assert_eq!(c.get(ax + inset - 1, ay + row), cs.button_face.argb());
        for k in 0..w {
            assert_eq!(
                c.get(ax + inset + k, ay + row),
                cs.button_shadow.argb(),
                "row {row} px {k}"
            );
        }
        assert_eq!(c.get(ax + inset + w, ay + row), cs.button_face.argb());
    }
    assert_eq!(arrow_w, 7, "the arrow's widest row");
    assert_eq!(c.get(ax + 3, ay - 1), cs.button_face.argb());
    assert_eq!(c.get(ax + 3, ay + arrow_h), cs.button_face.argb());
    lv.sort = Some((0, false));
    let (c, ..) = render(&lv, r);
    assert_eq!(c.get(ax + 3, ay), cs.button_shadow.argb());
    assert_eq!(c.get(ax, ay), cs.button_shadow.argb());
    assert_eq!(c.get(ax, ay + arrow_h - 1), cs.button_face.argb());
}

/// A right-aligned 96 px column, sorted: the arrow ends where the unsorted title's ink did, 7 px
/// short of the column's end, and the title ends its ink 10 px before the arrow.
#[test]
fn a_right_aligned_sorted_column_puts_its_arrow_after_the_title() {
    crate::pins::fonts();
    let mut lv = view(0);
    lv.columns = vec![
        Column::new("Name", 180),
        Column {
            right: true,
            ..Column::new("Size", 96)
        },
    ];
    let r = Rect::new(0, 0, 400, 100);
    let inks = |lv: &ListView| {
        let (c, lay, theme) = render(lv, r);
        let x0 = lay.header.x + 180;
        let y = lay.header.y;
        let cols = |ink: Color| -> Vec<i32> {
            (x0..x0 + 96)
                .filter(|&x| (y + 2..y + 15).any(|y| c.get(x, y) == ink.argb()))
                .map(|x| x - x0)
                .collect()
        };
        let cs = &theme.colors;
        (cols(cs.button_text), cols(cs.button_shadow))
    };
    let (title, _) = inks(&lv);
    assert_eq!(
        title.last(),
        Some(&88),
        "the unsorted title's last ink column"
    );
    lv.sort = Some((1, true));
    let (title, arrow) = inks(&lv);
    assert_eq!(
        title.last(),
        Some(&71),
        "the sorted title's last ink column"
    );
    let arrow: Vec<i32> = arrow.into_iter().filter(|&x| x < 90).collect();
    assert_eq!(arrow, (82..89).collect::<Vec<_>>(), "the arrow's columns");
}

/// Blue's Details header with Name 180, Size 96 (right-aligned) and Type 120, sorted by `sort`:
/// per column, the title and arrow ink columns from the left edge.
fn blue_header_inks(sort: Option<(usize, bool)>) -> Vec<(Vec<i32>, Vec<i32>)> {
    let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(0);
    lv.columns = vec![
        Column::new("Name", 180),
        Column {
            right: true,
            ..Column::new("Size", 96)
        },
        Column::new("Type", 120),
    ];
    lv.sort = sort;
    let r = Rect::new(0, 0, 500, 100);
    let lay = layout(&lv, r, &theme.look.controls_at_100());
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    draw(
        &mut c,
        &text,
        &theme.paint(),
        &lv,
        &lay,
        None,
        theme.fonts.size_px,
    );
    let y = lay.header.y;
    let ink = |x0: i32, w: i32, ink: u32| -> Vec<i32> {
        (x0..x0 + w)
            .filter(|&x| (y + 3..y + 16).any(|y| c.get(x, y) == ink))
            .map(|x| x - x0)
            .collect()
    };
    let text_ink = theme.colors.button_text.argb();
    let arrow_ink = crate::blue::Variant::Blue.scheme().system.gray_text.argb();
    [(0, 180), (180, 96), (276, 120)]
        .into_iter()
        .map(|(x, w)| {
            let x0 = lay.header.x + x;
            (ink(x0, w, text_ink), ink(x0, w, arrow_ink))
        })
        .collect()
}

/// Under Blue a sorted left-aligned title sits 3 px further in (ink from 9 to 12 px) with the arrow
/// 10 px after its ink; a sorted right-aligned one stops its 9 px arrow against the column's 2 px
/// divider (85..93 of 96) and ends its ink 10 px before it, at 74 (unsorted: 88).
#[test]
fn blue_sorted_titles_move_in_and_a_right_aligned_arrow_meets_the_divider() {
    crate::pins::fonts();
    let rest = blue_header_inks(None);
    assert_eq!(rest[0].0.first(), Some(&9), "Name at rest");
    assert_eq!(rest[1].0.last(), Some(&88), "Size at rest");
    assert_eq!(rest[2].0.first(), Some(&9), "Type at rest");
    assert!(rest.iter().all(|(_, a)| a.is_empty()), "no arrow at rest");
    for (ci, name) in [(0, "Name"), (2, "Type")] {
        for asc in [true, false] {
            let inks = blue_header_inks(Some((ci, asc)));
            let (title, arrow) = &inks[ci];
            assert_eq!(title.first(), Some(&12), "sorted {name} moves in");
            let end = *title.last().unwrap();
            assert_eq!(
                *arrow,
                (end + 11..end + 20).collect::<Vec<_>>(),
                "{name}'s arrow 10 px after its ink"
            );
        }
    }
    for asc in [true, false] {
        let inks = blue_header_inks(Some((1, asc)));
        let (title, arrow) = &inks[1];
        assert_eq!(*arrow, (85..94).collect::<Vec<_>>(), "Size's arrow");
        assert_eq!(title.last(), Some(&74), "Size's title");
    }
}

#[test]
fn every_selected_row_gets_the_highlight() {
    let mut lv = view(4);
    let r = Rect::new(0, 0, 300, 200);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    lv.select(Some(1), &lay);
    lv.selection.click(
        3,
        Mods {
            ctrl: true,
            shift: false,
        },
    );
    let (c, lay, theme) = render(&lv, r);
    let cs = &theme.colors;
    let at = |c: &Canvas, k: i32| c.get(lay.body.x + NAME_X - 1, lay.body.y + k * ROW_H + 8);
    assert_eq!(at(&c, 0), cs.window.argb());
    assert_eq!(at(&c, 1), cs.hilight.argb());
    assert_eq!(at(&c, 2), cs.window.argb());
    assert_eq!(at(&c, 3), cs.hilight.argb());
    let mut lv = view(4);
    lv.drop_row = Some(2);
    lv.focus_ring = true;
    let (c, ..) = render(&lv, r);
    assert_eq!(at(&c, 2), cs.hilight.argb());
}

#[test]
fn a_full_row_selection_highlights_every_column_in_highlight_text() {
    crate::pins::fonts();
    let r = Rect::new(0, 0, 300, 100);
    let mut pins = Vec::new();
    for full_row in [false, true] {
        let mut lv = ListView {
            full_row,
            ..view(3)
        };
        let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
        lv.select(Some(1), &lay);
        let (c, lay, theme) = render(&lv, r);
        let cs = &theme.colors;
        let mid = lay.body.y + ROW_H + 8;
        let end = lay.body.x + 120 + 60;
        let lit = if full_row { cs.hilight } else { cs.window };
        assert_eq!(c.get(end - 1, mid), lit.argb(), "the Size cell's end");
        assert_eq!(c.get(end, mid), cs.window.argb(), "past the last column");
        let mut size =
            (lay.body.x + 120..end).flat_map(|x| (mid - 6..mid + 6).map(move |y| (x, y)));
        let black_ink = size.any(|(x, y)| c.get(x, y) == cs.button_text.argb());
        assert_eq!(
            black_ink, !full_row,
            "the Size text leaves black for highlight text"
        );
        let row_0 = (lay.body.x + 120..end).all(|x| c.get(x, mid - ROW_H) != cs.hilight.argb());
        assert!(row_0, "an unselected row stays unlit");
        pins.push((format!("full_row {full_row}"), crate::pins::fnv(&c)));
    }
    crate::pins::check("controls/listview_full_row", &pins);
}

#[test]
fn a_classic_list_without_the_keyboard_fills_its_selection_with_the_face_colour() {
    crate::pins::fonts();
    let r = Rect::new(0, 0, 300, 100);
    for full_row in [false, true] {
        let mut lv = ListView {
            full_row,
            inactive: true,
            ..view(3)
        };
        let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
        lv.select(Some(1), &lay);
        let (c, lay, theme) = render(&lv, r);
        let cs = &theme.colors;
        let mid = lay.body.y + ROW_H + 8;
        let end = lay.body.x + 120 + 60;
        let name = c.get(lay.body.x + NAME_X - 1, mid);
        assert_eq!(name, cs.button_face.argb(), "full_row {full_row}: the name");
        let size = if full_row { cs.button_face } else { cs.window };
        assert_eq!(
            c.get(end - 1, mid),
            size.argb(),
            "full_row {full_row}: Size"
        );
        let row = (lay.body.x..end).flat_map(|x| (mid - 8..mid + 8).map(move |y| (x, y)));
        let lit = row
            .filter(|&(x, y)| c.get(x, y) == cs.hilight.argb())
            .count();
        assert_eq!(lit, 0, "full_row {full_row}: no highlight left");
        let ink = (lay.body.x + 120..end)
            .any(|x| (mid - 6..mid + 6).any(|y| c.get(x, y) == cs.button_text.argb()));
        assert!(ink, "full_row {full_row}: the Size text is button text");
    }
    let lv = ListView {
        drop_row: Some(2),
        inactive: true,
        ..view(4)
    };
    let (c, lay, theme) = render(&lv, r);
    let at = c.get(lay.body.x + NAME_X - 1, lay.body.y + 2 * ROW_H + 8);
    assert_eq!(at, theme.colors.hilight.argb(), "a drop target stays lit");
}

#[test]
fn scrolling_left_shifts_the_header_and_the_cells() {
    let mut lv = view(3);
    let r = Rect::new(0, 0, 300, 100);
    lv.resize_column(0, 300);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let (before, ..) = render(&lv, r);
    assert!(lv.hscroll(4, &lay));
    let (after, ..) = render(&lv, r);
    let theme = Theme::default();
    let black = theme.colors.button_text.argb();
    let ink = |c: &Canvas, y: i32| {
        (lay.header.x..lay.header.right())
            .find(|&x| c.get(x, y) == black)
            .expect("the title's ink")
    };
    let hy = lay.header.y + 8;
    assert_eq!(ink(&after, hy), ink(&before, hy) - 4);
    let ry = lay.body.y + 8;
    assert_eq!(ink(&after, ry), ink(&before, ry) - 4);
    for y in lay.header.y..lay.body.bottom() {
        assert_eq!(
            after.get(0, y),
            theme.colors.button_shadow.argb(),
            "frame at y {y}"
        );
    }
}

#[test]
fn the_rename_box_is_a_black_border_on_white_over_the_name() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let px = theme.fonts.size_px;
    let cs = &theme.colors;
    let mut lv = view(3);
    lv.edit = Some((1, TextEdit::new("supermium_144_32_setup", true)));
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let b = lv.edit_rect(&lay, 1, &text, px);
    let name_x = lay.body.x + NAME_X;
    assert_eq!(name_x - b.x, EDIT_LABEL_X - EDIT_BOX.0);
    assert_eq!(b.x + EDIT_PAD_L - name_x, EDIT_TEXT_X - EDIT_LABEL_X);
    assert_eq!((b.width, b.height), (EDIT_BOX.2, EDIT_BOX.3));
    assert_eq!(b.y, lay.body.y + ROW_H);
    let (c, ..) = render(&lv, r);
    let mid = b.y + b.height / 2;
    assert_eq!(c.get(b.x, mid), cs.window_frame.argb(), "left border");
    assert_eq!(c.get(b.right() - 1, mid), cs.window_frame.argb());
    assert_eq!(c.get(b.x + 2, b.y), cs.window_frame.argb(), "top border");
    assert_eq!(c.get(b.x + 2, b.bottom() - 1), cs.window_frame.argb());
    assert_eq!(c.get(b.x + 1, mid), cs.window.argb(), "white inside");
    // The whole name is selected: text sits on the highlight from EDIT_PAD_L, a pixel before it
    // when the first glyph inks its pen's column, EDIT_PAD_R of white after.
    let sel_y = b.y + EDIT_INSET;
    let hl_x = b.x + EDIT_PAD_L - i32::from(text.inks_at_pen('s', px));
    assert_eq!(c.get(hl_x, sel_y), cs.hilight.argb());
    assert_eq!(c.get(hl_x - 1, sel_y), cs.window.argb());
    assert_eq!(c.get(b.right() - 3, mid), cs.window.argb());
    assert_eq!(c.get(b.x - 1, mid), cs.window.argb());
}

#[test]
fn the_rename_box_hides_its_selection_while_its_window_is_inactive() {
    crate::pins::fonts();
    let theme = Theme::default();
    let mut lv = view(3);
    lv.edit = Some((1, TextEdit::new("notes.txt", true)));
    let r = Rect::new(0, 0, 300, 100);
    let px = theme.fonts.size_px;
    let text = TextRenderer::load(&FontConfig::default());
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let b = lv.edit_rect(&lay, 1, &text, px);
    let lit = |active: bool| {
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        let p = Paint {
            active,
            ..classic_paint(&theme.colors, 1)
        };
        draw(&mut c, &text, &p, &lv, &lay, None, px);
        (b.x..b.right())
            .any(|x| (b.y..b.bottom()).any(|y| c.get(x, y) == theme.colors.hilight.argb()))
    };
    assert!(lit(true), "active");
    assert!(!lit(false), "inactive");
}

#[test]
fn check_rect_sits_8_px_in_and_3_px_down() {
    let mut lv = view(3);
    lv.checks = Some(vec![false; 3]);
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lv.check_rect(&lay, 0), Rect::new(8, lay.body.y + 3, 13, 13));
    assert_eq!(
        lv.check_rect(&lay, 1),
        Rect::new(8, lay.body.y + ROW_H + 3, 13, 13)
    );
}

/// At 150% and 200% the header, rows and group headers grow with the text; the check box
/// keeps its 13 px, centred down its taller row, and a selected name's highlight fills the row.
#[test]
fn grown_text_grows_rows_and_group_headers() {
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &Theme::default().colors;
    for (pct, px) in [(100, 11), (150, 17), (200, 22)] {
        let u = TextUnits::new(px, 11);
        let cm = ControlMetrics::CLASSIC.grown(u);
        let (row_h, group_h) = (u.len(ROW_H), u.len(GROUP_H));
        let lv = grouped();
        let lay = layout(&lv, Rect::new(0, 0, 400, 400), &cm);
        assert_eq!(lay.header.height, u.len(HEADER_H), "{pct}%");
        let at = |y: i32| lv.hit(&lay, 30, lay.body.y + y);
        assert_eq!(at(group_h - 1), Hit::Background, "{pct}%: the header");
        assert_eq!(at(group_h), Hit::Row(0), "{pct}%");
        assert_eq!(at(group_h + row_h), Hit::Row(1), "{pct}%");
        assert_eq!(at(2 * group_h + 2 * row_h), Hit::Row(2), "{pct}%");

        let mut lv = view(3);
        lv.checks = Some(vec![true; 3]);
        lv.selection.set_only(Some(1));
        let lay = layout(&lv, Rect::new(0, 0, 400, 200), &cm);
        let b = lv.check_rect(&lay, 1);
        assert_eq!(b.width, u.len(13), "{pct}%");
        assert_eq!(
            b.y,
            lay.body.y + row_h + 3 + (row_h - ROW_H) / 2 - (u.len(13) - 13) / 2,
            "{pct}%: centred down the row as at 100%"
        );
        let mut c = Canvas::new(400, 200);
        let p = Paint {
            text: u,
            ..classic_paint(cs, 1)
        };
        draw(&mut c, &text, &p, &lv, &lay, None, px);
        assert_eq!(
            c.get(b.x, b.y),
            cs.button_shadow.argb(),
            "{pct}%: the box's edge"
        );
        let hx = b.right() + u.len(CHECK_TEXT_GAP);
        let top = lay.body.y + row_h;
        assert_eq!(c.get(hx, top), cs.hilight.argb(), "{pct}%");
        assert_eq!(c.get(hx, top + row_h - 1), cs.hilight.argb(), "{pct}%");
        assert_ne!(c.get(hx, top + row_h), cs.hilight.argb(), "{pct}%");
    }
}

#[test]
fn a_check_box_takes_the_looks_side() {
    let mut lv = view(3);
    lv.checks = Some(vec![false; 3]);
    let cm = ControlMetrics {
        check: 11,
        ..ControlMetrics::CLASSIC
    };
    let lay = layout(&lv, Rect::new(0, 0, 300, 100), &cm);
    assert_eq!(lv.check_rect(&lay, 0), Rect::new(8, lay.body.y + 3, 11, 11));
    let y = lay.body.y + 3 + 10;
    assert_eq!(
        lv.hit(&lay, 8 + 10, y),
        Hit::Check(0),
        "the box's last column"
    );
    assert_eq!(lv.hit(&lay, 8 + 11, y), Hit::Row(0), "the row past it");
}

#[test]
fn hit_on_the_box_gives_check() {
    let mut lv = view(3);
    lv.checks = Some(vec![false; 3]);
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let cr = lv.check_rect(&lay, 1);
    assert_eq!(lv.hit(&lay, cr.x + 1, cr.y + 1), Hit::Check(1));
}

#[test]
fn a_layout_taken_at_another_top_still_draws_every_check_box() {
    let mut lv = view(10);
    lv.checks = Some(vec![false; 10]);
    let r = Rect::new(0, 0, 300, 4 + HEADER_H + 8 * ROW_H);
    lv.top = 5;
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lay.rows, 8);
    lv.top = 0;
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        &lv,
        &lay,
        None,
        theme.fonts.size_px,
    );
    let cr = lv.check_rect(&lay, 7);
    assert_eq!(cr, Rect::new(8, lay.body.y + 7 * ROW_H + 3, 13, 13));
    assert_eq!(c.get(cr.x + 6, cr.y + 6), theme.colors.window.argb());
    assert_ne!(c.get(cr.x, cr.y), theme.colors.window.argb());
}

#[test]
fn toggle_flips_a_row_and_reports_whether_it_could() {
    let mut lv = view(3);
    assert!(!lv.toggle(0), "no checks column yet");
    lv.checks = Some(vec![false, false, false]);
    assert!(lv.toggle(0));
    assert!(lv.checks.as_ref().unwrap()[0]);
    assert!(lv.toggle(0));
    assert!(!lv.checks.as_ref().unwrap()[0]);
    assert!(!lv.toggle(3), "row out of range");
}

/// A row's check box acts on release: the press holds it, a release over it toggles, a release
/// after dragging off changes nothing, and dragging back on re-arms it.
#[test]
fn a_row_check_box_toggles_on_the_release_over_it() {
    use crate::pointer::Interaction;
    let mut lv = view(3);
    lv.checks = Some(vec![false; 3]);
    let on = |lv: &ListView, i: usize| lv.checks.as_ref().unwrap()[i];

    assert!(lv.press_check(Hit::Check(1)), "the press draws it held");
    assert_eq!(lv.held_check.of(1), Interaction::Pressed);
    assert!(!on(&lv, 1), "the press waits for the release");
    assert_eq!(lv.release_check(Hit::Check(1)), Some(1));
    assert!(on(&lv, 1), "the release over it toggles it");
    assert_eq!(lv.held_check.of(1), Interaction::Idle, "at rest after");

    for off in [Hit::Row(1), Hit::Check(2), Hit::Background] {
        lv.press_check(Hit::Check(1));
        assert!(lv.motion_check(off), "{off:?}: dragged off");
        assert_eq!(lv.held_check.of(1), Interaction::Idle, "{off:?}");
        assert_eq!(lv.release_check(off), None, "{off:?}");
        assert_eq!(lv.checks, Some(vec![false, true, false]), "{off:?}");
    }

    lv.press_check(Hit::Check(1));
    lv.motion_check(Hit::Row(1));
    assert!(lv.motion_check(Hit::Check(1)), "back on");
    assert_eq!(lv.held_check.of(1), Interaction::Pressed);
    assert_eq!(lv.release_check(Hit::Check(1)), Some(1));
    assert!(!on(&lv, 1), "back on, the release toggles it");

    assert!(!lv.press_check(Hit::Row(0)), "the row's text holds no box");
    assert!(!lv.motion_check(Hit::Check(0)), "nothing held lights");
    assert_eq!(lv.release_check(Hit::Check(0)), None);
    assert_eq!(lv.checks, Some(vec![false; 3]));
}

/// A held row box draws the Pressed frame with its old state; the release draws the new one at rest.
#[test]
fn a_held_blue_row_box_draws_pressed_and_ticks_on_the_release() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let cm = theme.look.controls_at_100();
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(3);
    lv.checks = Some(vec![false; 3]);
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &cm);
    let cr = lv.check_rect(&lay, 0);
    let px = |lv: &ListView, dx: i32, dy: i32| {
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        draw(&mut c, &text, &theme.paint(), lv, &lay, None, 11);
        c.get(cr.x + dx, cr.y + dy)
    };
    let mut ticked = lv.clone();
    ticked.checks = Some(vec![true; 3]);
    let faces = &crate::blue::Variant::Blue.scheme().check_box;
    let rest = px(&lv, 6, 6);
    lv.press_check(Hit::Check(0));
    assert_ne!(px(&lv, 1, 1), px(&ticked, 1, 1), "the pressed well");
    assert_ne!(px(&lv, 6, 6), rest, "the pressed fill");
    assert_ne!(
        px(&lv, 6, 7),
        0xFF00_0000 | faces.pressed_checked.mark.unwrap().argb(),
        "no tick while held"
    );
    lv.release_check(Hit::Check(0));
    assert_eq!(px(&lv, 1, 1), px(&ticked, 1, 1), "a ticked box at rest");
    assert_eq!(
        px(&lv, 6, 7),
        0xFF00_0000 | faces.normal_checked.mark.unwrap().argb(),
        "the tick"
    );
}

#[test]
fn without_checks_the_box_spot_hits_the_row() {
    let lv = view(3);
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lv.hit(&lay, 10, lay.body.y + 3), Hit::Row(0));
}

#[test]
fn draws_the_selected_name_on_the_highlight() {
    let mut lv = view(3);
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    lv.select(Some(1), &lay);
    let (c, lay, theme) = render(&lv, r);
    let cs = &theme.colors;
    let y = lay.body.y + ROW_H + 8;
    assert_eq!(c.get(lay.body.x + NAME_X - 1, y), cs.hilight.argb());
    assert_eq!(c.get(lay.body.x + NAME_X - 3, y), cs.window.argb());
    assert_eq!(c.get(lay.body.x + 1, lay.body.y + 8), cs.window.argb());
    assert_eq!(c.get(lay.header.x, lay.header.y), cs.button_hilight.argb());
}

/// A grouped list: two groups over four rows.
fn grouped() -> ListView {
    let mut lv = view(4);
    lv.groups = vec![
        Group {
            title: "LAN or High-Speed Internet".into(),
            first: 0,
        },
        Group {
            title: "Wizard".into(),
            first: 2,
        },
    ];
    lv
}

#[test]
fn group_headers_take_a_taller_row() {
    let lv = grouped();
    let lay = layout(&lv, Rect::new(0, 0, 300, 200), &ControlMetrics::CLASSIC);
    assert_eq!(lv.slots(), 6, "four rows and a header over each group");
    let at = |y: i32| lv.hit(&lay, 10, lay.body.y + y + 3);
    // Slots down the body: a 31 px header, two rows, the second header, two more rows.
    assert_eq!(at(0), Hit::Background, "the first group's header");
    assert_eq!(at(GROUP_H), Hit::Row(0));
    assert_eq!(at(GROUP_H + ROW_H), Hit::Row(1));
    assert_eq!(
        at(GROUP_H + 2 * ROW_H),
        Hit::Background,
        "the second header"
    );
    assert_eq!(at(2 * GROUP_H + 2 * ROW_H), Hit::Row(2));
    assert_eq!(at(2 * GROUP_H + 3 * ROW_H), Hit::Row(3));
    assert_eq!(
        at(2 * GROUP_H + 4 * ROW_H),
        Hit::Background,
        "past the last"
    );
    assert_eq!(
        lv.hit(&lay, 10, lay.body.y + GROUP_H + 2 * ROW_H - 1),
        Hit::Row(1)
    );
    assert_eq!(view(4).slots(), 4);
    let plain = layout(
        &view(4),
        Rect::new(0, 0, 300, 200),
        &ControlMetrics::CLASSIC,
    );
    assert_eq!(
        plain.rows,
        layout(
            &view(99),
            Rect::new(0, 0, 300, 200),
            &ControlMetrics::CLASSIC
        )
        .rows
    );
}

#[test]
fn a_borderless_list_lays_out_on_the_rect() {
    // A borderless list puts the header and body on the rect's own top and left.
    let mut lv = view(4);
    lv.frame = false;
    let r = Rect::new(20, 30, 300, 200);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lay.header, Rect::new(20, 30, 300, HEADER_H));
    assert_eq!(lay.body.x, 20);
    assert_eq!(lay.body.y, 30 + HEADER_H);
    assert_eq!(lay.body.width, 300);
    lv.frame = true;
    let framed = layout(&lv, r, &ControlMetrics::CLASSIC);
    assert_eq!(framed.header, Rect::new(22, 32, 296, HEADER_H));
    assert_eq!(framed.body.x, 22);
    crate::pins::fonts();
    lv.frame = false;
    let (c, _, theme) = render(&lv, Rect::new(0, 0, 300, 200));
    assert_ne!(
        c.get(0, 0),
        theme.colors.button_shadow.argb(),
        "no sunken edge"
    );
}

#[test]
fn a_group_header_is_bold_over_the_gradient_rule() {
    crate::pins::fonts();
    let lv = grouped();
    let r = Rect::new(0, 0, 400, 200);
    let (c, lay, theme) = render(&lv, r);
    let cs = &theme.colors;
    let mid = lay.body.y + ROW_H / 2;
    let ink = (lay.body.x..lay.body.right())
        .find(|&x| c.get(x, mid) == cs.window_text.argb())
        .expect("the title's ink");
    assert_eq!(ink, lay.body.x + GROUP_TEXT_X, "inks 14 px in");
    // The rule from that edge: three pixels at 0, 150 and 300 px in.
    let ly = lay.body.y + GROUP_RULE_Y;
    assert_eq!(c.get(lay.body.x, ly), LINE_LEFT.argb(), "the left end");
    assert_eq!(c.get(lay.body.x + 150, ly), LINE_MID.argb(), "half way");
    assert_eq!(
        c.get(lay.body.x + GROUP_LINE_W, ly),
        cs.window.argb(),
        "white once the fade is spent"
    );
    assert_eq!(c.get(lay.body.x, ly - 1), cs.window.argb());
    assert_eq!(c.get(lay.body.x, ly + 1), cs.window.argb());
    assert_eq!(
        c.get(lay.body.x + 1, lay.body.y + ROW_H + 8),
        cs.window.argb()
    );
}

#[test]
fn a_look_with_pane_faces_heads_a_group_as_the_grid_does() {
    crate::pins::fonts();
    let lv = grouped();
    let r = Rect::new(0, 0, 400, 200);
    let mut got = Vec::new();
    for style in crate::glass::Style::ALL {
        for mode in crate::glass::Mode::ALL {
            let g = crate::glass::Settings {
                mode,
                style,
                ..Default::default()
            };
            let theme = crate::interfaces::theme_with(
                crate::interface::Interface::Glass,
                Default::default(),
                false,
                &g,
            );
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let heading = p
                .look
                .style()
                .and_then(|st| st.panes)
                .expect("pane faces")
                .heading;
            let lay = layout(&lv, r, &p.look.controls_at_100());
            for s in [1, 2] {
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                let px = theme.fonts.size_px * s as u32;
                draw(&mut c, &text, &Paint { s, ..p }, &lv, &lay, None, px);
                got.push((format!("{style:?} {mode:?} @{s}"), crate::pins::fnv(&c)));
            }
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            draw(&mut c, &text, &p, &lv, &lay, None, theme.fonts.size_px);
            let title = Rect::new(lay.body.x, lay.body.y, lay.body.width, ROW_H);
            let inks = |col: Color| {
                (title.y..title.bottom())
                    .any(|y| (title.x..title.right()).any(|x| c.get(x, y) == col.argb()))
            };
            assert!(
                inks(heading),
                "{style:?} {mode:?}: the title is in the heading ink"
            );
            assert!(
                !inks(theme.colors.window_text),
                "{style:?} {mode:?}: no stem of the title is in the text ink"
            );
            let before = (title.y..title.bottom())
                .flat_map(|y| (title.x..title.x + 10).map(move |x| (x, y)))
                .all(|(x, y)| c.get(x, y) == theme.colors.window.argb());
            assert!(before, "{style:?} {mode:?}: no triangle before the title");
        }
    }
    crate::pins::check("listview_pane_headings", &got);
}

#[test]
fn a_header_at_the_top_pushes_its_own_rows_down() {
    let mut lv = view(10);
    lv.groups = vec![Group {
        title: "LAN or High-Speed Internet".into(),
        first: 0,
    }];
    let r = Rect::new(0, 0, 300, 4 + HEADER_H + 5 * ROW_H);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    // The 31 px header slot against 17 px rows: four slots fill what held five rows.
    assert_eq!(lay.rows, 4);
    assert_eq!(
        lv.hit(&lay, 10, lay.body.y + GROUP_H + 2 * ROW_H + 3),
        Hit::Row(2)
    );
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    assert_eq!(lv.edit_rect(&lay, 0, &text, px).y, lay.body.y + GROUP_H);
    assert_eq!(
        lv.edit_rect(&lay, 1, &text, px).y,
        lay.body.y + GROUP_H + ROW_H
    );
    // Focus scrolls one row sooner than without the header.
    lv.select(Some(4), &lay);
    assert_eq!(lv.top, 1, "row 4 sits below the header at top 0");
    // Scrolled past the group's start the header is gone: row 4 is three slots down, row 0 one above.
    assert_eq!(lv.edit_rect(&lay, 4, &text, px).y, lay.body.y + 3 * ROW_H);
    assert_eq!(lv.edit_rect(&lay, 0, &text, px).y, lay.body.y - ROW_H);
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_listview() {
    let (c, ..) = render(&sample(), Rect::new(0, 0, 320, 130));
    crate::raster::write_preview(&c, "listview-preview.png");
}

/// The bar part the host lights draws its Blue Hot frame, a held one Pressed; `Hit::bar` names it.
#[test]
fn a_blue_lists_lit_bar_part_draws_hot_or_pressed() {
    use crate::classic::widgets::{Axis, ScrollHit};
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let cm = theme.look.controls_at_100();
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(500);
    let r = Rect::new(0, 0, 200, 150);
    let lay = layout(&lv, r, &cm);
    let sb = lay.scrollbar.expect("500 rows overflow the body");
    let up = Some((Axis::Vertical, ScrollHit::Back));
    assert_eq!(lv.hit(&lay, sb.x + 8, sb.y + 2).bar(), up);
    let drawn = |lv: &ListView| {
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        draw(&mut c, &text, &theme.paint(), lv, &lay, lv.bars.lit(), 11);
        c.get(sb.x + 8, sb.y + 2)
    };
    assert!(lv.bars.motion(up));
    assert_eq!(
        drawn(&lv),
        crate::look::styled::fixture::blue_pixel(
            crate::style::Part::ScrollArrowUp,
            crate::style::State::Hot,
            8,
            2
        ),
        "the hot up arrow"
    );
    assert!(lv.bars.press_bar(up));
    assert_eq!(
        drawn(&lv),
        crate::look::styled::fixture::blue_pixel(
            crate::style::Part::ScrollArrowUp,
            crate::style::State::Pressed,
            8,
            2
        ),
        "the held up arrow"
    );
    assert!(lv.bars.release_bar(), "back to hot");
    assert!(lv.bars.leave());
    assert_eq!(
        drawn(&lv),
        crate::look::styled::fixture::blue_pixel(
            crate::style::Part::ScrollArrowUp,
            crate::style::State::Normal,
            8,
            2
        ),
        "the up arrow at rest"
    );
}

/// Rows whose second cell is a bar of the share in `shares`.
#[derive(Default)]
struct Shares(Vec<f64>);

impl Rows for Shares {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn icon(&self, _: usize) -> Option<&Canvas> {
        None
    }
    fn cell(&self, _: usize, _: usize) -> Cow<'_, str> {
        Cow::Borrowed("")
    }
    fn bar(&self, row: usize, col: usize) -> Option<f64> {
        (col == 1).then(|| self.0[row])
    }
}

use crate::pins::fnv;

/// A bar cell fills its share of the cell less 6 px each side (to a whole Classic block), 3 px
/// clear above and below, in every look and at scale 2.
#[test]
fn a_bar_cell_fills_its_share_in_every_look_and_scale() {
    use crate::interface::Interface;
    let text = TextRenderer::load(&FontConfig::default());
    let lv: ListView<Shares> = ListView {
        columns: vec![Column::new("", 40), Column::new("", 120)],
        rows: Shares(vec![1.0, 0.5, 0.0, 2.0]),
        frame: false,
        ..Default::default()
    };
    let r = Rect::new(0, 0, 180, 100);
    let mut pins = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for s in [1, 2] {
            let mut theme = crate::interfaces::theme_for(i);
            theme.look = theme.look.at_scale(s);
            let lay = layout(&lv, r, &theme.look.controls_at_100());
            let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
            let p = Paint { s, ..theme.paint() };
            draw(&mut c, &text, &p, &lv, &lay, None, 11);
            let window = theme.colors.window.argb();
            let body = lay.body.scaled(s);
            let row_h = lay.row_h() * s;
            let cell_x = body.x + lay.col_w(&lv.columns[0]) * s;
            let cell_w = lay.col_w(&lv.columns[1]) * s;
            assert_eq!(cell_w, 120 * s, "{i:?} x{s}");
            // How far right row `row`'s middle differs from the empty bar's, from the bar's left.
            let filled = |row: i32| {
                let at = |r: i32, x: i32| c.get(x, body.y + r * row_h + row_h / 2);
                (cell_x..cell_x + cell_w)
                    .filter(|&x| at(row, x) != at(2, x))
                    .max()
                    .map_or(0, |x| x + 1 - cell_x - CELL_X * s)
            };
            let full = filled(0);
            assert!(
                full > 96 * s && full <= 108 * s,
                "{i:?} x{s}: the full bar {full}"
            );
            assert!(
                (filled(1) - full / 2).abs() <= 8 * s,
                "{i:?} x{s}: half the bar, {} of {full}",
                filled(1)
            );
            assert_eq!(filled(3), full, "{i:?} x{s}: a share past 1 is a full bar");
            assert!(
                (cell_x..cell_x + 120 * s)
                    .any(|x| c.get(x, body.y + 2 * row_h + row_h / 2) != window),
                "{i:?} x{s}: an empty bar still draws its frame"
            );
            let clear = |y: i32| (cell_x..cell_x + 120 * s).all(|x| c.get(x, y) == window);
            assert!(clear(body.y + 2 * s), "{i:?} x{s}: clear above the bar");
            assert!(
                clear(body.y + row_h - 3 * s),
                "{i:?} x{s}: clear below the bar"
            );
            pins.push((format!("{i:?} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/listview_bar_cells", &pins);
}

#[test]
fn tree_rows_grow_their_icon_column_with_the_text() {
    for pct in [100, 125, 150, 175, 200] {
        let u = Theme::default().with_text_size(pct).controls().text;
        assert_eq!(TreeRows::default().icon_slot(u), icon_px(u), "at {pct}%");
    }
}

/// Draws icon rows ([`IconRows`]) in each look at 100-200% text, scale 1 and 2: the icon column
/// grows with the text, each icon stands whole in its row, the name starts 2 px past it with no
/// ink before it, and no line's ink is cut. A plain `Vec<Row>` keeps the 100% column and icon
/// rows given no icons keep none. Hashes each list at 200%.
#[test]
fn icon_rows_grow_their_icons_with_the_text_and_names_clear_them() {
    use crate::interface::Interface;
    crate::pins::fonts();
    const INK: u32 = 0xFF12_3456;
    let (mut hashes, mut cut) = (Vec::new(), Vec::new());
    let names = ["Notepad", "Paint", "Terminal"];
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 125, 150, 175, 200] {
            let base = crate::interfaces::theme_for(interface).with_text_size(pct);
            let cm = base.controls();
            let icon = icon_px(cm.text);
            assert_eq!(icon, cm.text.icon(16), "{interface:?} at {pct}%");
            assert_eq!(IconRows::default().icon_slot(cm.text), 0);
            for s in [1, 2] {
                let at = format!("{interface:?} at {pct}% scale {s}");
                let theme = base.scaled(s);
                let text = TextRenderer::load(&base.fonts);
                let text = text.for_output(s);
                let px = theme.fonts.size_px;
                let mut ic = Canvas::new((icon * s) as u32, (icon * s) as u32);
                ic.pixels.fill(INK);
                let ic = std::rc::Rc::new(ic);
                let rows = |label: bool| -> Vec<Row> {
                    (names.iter())
                        .map(|n| Row {
                            icon: Some(ic.clone()),
                            cells: vec![if label { n.to_string() } else { String::new() }],
                        })
                        .collect()
                };
                assert_eq!(
                    rows(true).icon_slot(cm.text),
                    ICON_PX,
                    "{at}: a plain Vec<Row>"
                );
                let lv = |label| ListView {
                    columns: vec![Column::new("Program", 200)],
                    rows: IconRows::from(rows(label)),
                    ..ListView::default()
                };
                let shown = lv(true);
                assert_eq!(shown.rows.icon_slot(cm.text), icon, "{at}: the column");
                let frame = Rect::new(
                    0,
                    0,
                    base.text.len(220),
                    cm.list_header + 3 * cm.text.len(ROW_H) + 4,
                );
                let lay = layout(&shown, frame, &cm);
                let drawn = |lv: &ListView<IconRows>| {
                    let mut c = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                    draw(&mut c, text, &theme.paint(), lv, &lay, None, px);
                    c
                };
                let (c, cuts) = crate::pins::clipped_ink(|| drawn(&shown));
                cut.extend(
                    (cuts.into_iter())
                        .filter(|c| c.rows > 0 || c.cols > 0)
                        .map(|c| (at.clone(), c.text)),
                );
                let bare = drawn(&lv(false));
                for k in 0..3 {
                    let band = Rect::new(
                        lay.body.x * s,
                        (lay.body.y + k * lay.row_h()) * s,
                        lay.body.width * s,
                        lay.row_h() * s,
                    );
                    let inked: Vec<(i32, i32)> = (band.y..band.bottom())
                        .flat_map(|y| (band.x..band.right()).map(move |x| (x, y)))
                        .filter(|&(x, y)| c.get(x, y) == INK)
                        .collect();
                    assert_eq!(
                        inked.len(),
                        (icon * s * icon * s) as usize,
                        "{at} row {k}: the icon is whole and in its row"
                    );
                    let ix = (lay.body.x + ICON_X) * s;
                    let iy = band.y + (band.height - icon * s) / 2;
                    assert_eq!(inked[0], (ix, iy), "{at} row {k}: the icon's corner");
                    let tx = (lay.body.x + name_x(icon)) * s;
                    assert_eq!(
                        tx - (ix + icon * s),
                        2 * s,
                        "{at} row {k}: 2 px past the icon"
                    );
                    let name_ink = (band.y..band.bottom())
                        .flat_map(|y| (band.x..tx).map(move |x| (x, y)))
                        .filter(|&(x, y)| c.get(x, y) != bare.get(x, y))
                        .count();
                    assert_eq!(name_ink, 0, "{at} row {k}: the name's ink clears the icon");
                }
                if pct == 200 {
                    hashes.push((at, crate::pins::fnv(&c)));
                }
            }
        }
    }
    assert_eq!(cut, Vec::new(), "(list, line)");
    crate::pins::check("controls/listview_icons_200", &hashes);
}

/// A held Classic title is flat in a shadow outline with its title a pixel down and right, sorted
/// or not; the arrow follows the title. Pinned at rest, sorted, held and held sorted, at scale 1 and 2.
#[test]
fn a_classic_header_draws_its_held_and_sorted_titles_at_both_scales() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let cs = &theme.colors;
    let r = Rect::new(0, 0, 200, 40);
    let lay = layout(&view(1), r, &ControlMetrics::CLASSIC);
    let mut pins = Vec::new();
    for s in [1, 2] {
        let draw_at = |lv: &ListView| {
            let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
            draw(
                &mut c,
                &text,
                &classic_paint(cs, s),
                lv,
                &lay,
                None,
                theme.fonts.size_px,
            );
            c
        };
        let head = lay.header.scaled(s);
        // Name's title button: its top-left corner and the first title ink column.
        let ink = |c: &Canvas| {
            (head.x..head.x + 60 * s)
                .find(|&x| (head.y..head.bottom()).any(|y| c.get(x, y) == cs.button_text.argb()))
        };
        let mut lv = view(1);
        let rest = draw_at(&lv);
        assert_eq!(rest.get(head.x, head.y), cs.button_hilight.argb(), "x{s}");
        lv.sort = Some((0, true));
        let sorted = draw_at(&lv);
        lv.header.press(Some(0), false);
        let held_sorted = draw_at(&lv);
        lv.sort = None;
        let held = draw_at(&lv);
        for c in [&held, &held_sorted] {
            assert_eq!(c.get(head.x, head.y), cs.button_shadow.argb(), "x{s}");
            let bottom = head.bottom() - 1;
            assert_eq!(
                c.get(head.x + 4 * s, bottom),
                cs.button_shadow.argb(),
                "x{s}"
            );
        }
        assert_eq!(
            ink(&held).unwrap(),
            ink(&rest).unwrap() + s,
            "x{s}: the held title moves right a pixel"
        );
        let arrow = |c: &Canvas| {
            (head.x + 2 * s..head.x + 110 * s)
                .rev()
                .find(|&x| c.get(x, head.y + 9 * s) == cs.button_shadow.argb())
        };
        assert_eq!(
            arrow(&held_sorted).unwrap(),
            arrow(&sorted).unwrap() + s,
            "x{s}: the arrow follows the held title"
        );
        for (name, c) in [
            ("rest", &rest),
            ("sorted", &sorted),
            ("held", &held),
            ("held sorted", &held_sorted),
        ] {
            pins.push((format!("{name} @{s}"), fnv(c)));
        }
    }
    crate::pins::check("controls/listview_classic_header", &pins);
}

#[test]
fn icon_rows_given_no_icons_set_their_names_past_no_icon_column() {
    let plain = view(2);
    let mut bare = ListView {
        columns: plain.columns.clone(),
        rows: IconRows::from(plain.rows.clone()),
        ..Default::default()
    };
    let r = Rect::new(0, 0, 300, 80);
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let lay = layout(&bare, r, &ControlMetrics::CLASSIC);
    bare.select(Some(0), &lay);
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    let paint = classic_paint(&theme.colors, 1);
    draw(
        &mut c,
        &text,
        &paint,
        &bare,
        &lay,
        None,
        theme.fonts.size_px,
    );
    let at = |x: i32| c.get(lay.body.x + x, lay.body.y + 8);
    assert_eq!(at(ICON_X - 1), theme.colors.window.argb());
    assert_eq!(
        at(ICON_X),
        theme.colors.hilight.argb(),
        "the highlight starts 2 px in"
    );
    let name = bare.name_rect(&lay, 0, &text, theme.fonts.size_px);
    assert_eq!(name.x, lay.body.x + ICON_X, "the name box 2 px in");
}

/// Each interface's dark theme, and its light one: Classic in its dark colour scheme.
fn dark_and_light(i: crate::interface::Interface) -> [(Theme, bool); 2] {
    let glass = crate::glass::Settings::default();
    let theme = |dark| {
        let mut t = crate::interfaces::theme_with(i, crate::blue::Variant::Blue, dark, &glass);
        if dark && i == crate::interface::Interface::Classic {
            t.colors = crate::schemes::scheme("One Dark").expect("One Dark is a Classic scheme");
        }
        t
    };
    [(theme(true), true), (theme(false), false)]
}

#[test]
fn a_black_outlined_icon_gets_a_light_halo_on_a_dark_list_only() {
    use crate::interface::Interface;
    let mut hashes = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for (base, dark) in dark_and_light(i) {
            assert_eq!(base.colors.is_dark(), dark, "{i:?} dark {dark}");
            let cm = base.controls();
            for s in [1, 2] {
                let at = format!("{i:?} {} scale {s}", if dark { "dark" } else { "light" });
                let theme = base.scaled(s);
                let text = TextRenderer::load(&base.fonts);
                let text = text.for_output(s);
                let n = ICON_PX * s;
                let mut ic = Canvas::new(n as u32, n as u32);
                ic.fill_rect(Rect::new(s, s, n - 2 * s, n - 2 * s), Color::rgb(0, 0, 0));
                ic.fill_rect(
                    Rect::new(2 * s, 2 * s, n - 4 * s, n - 4 * s),
                    Color::rgb(0xFF, 0xFF, 0xFF),
                );
                let lv = ListView {
                    columns: vec![Column::new("Program", 200)],
                    rows: IconRows::from(vec![Row {
                        icon: Some(std::rc::Rc::new(ic)),
                        cells: vec!["Notepad".into()],
                    }]),
                    ..ListView::default()
                };
                let frame = Rect::new(
                    0,
                    0,
                    base.text.len(220),
                    cm.list_header + cm.text.len(ROW_H) + 4,
                );
                let lay = layout(&lv, frame, &cm);
                let mut c = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                draw(
                    &mut c,
                    text,
                    &theme.paint(),
                    &lv,
                    &lay,
                    None,
                    theme.fonts.size_px,
                );
                let ix = (lay.body.x + ICON_X) * s;
                let iy = lay.body.y * s + (lay.row_h() * s - n) / 2;
                let ring = c.get(ix, iy + n / 2);
                assert_eq!(
                    ring != theme.colors.window.argb(),
                    dark,
                    "{at}: a halo only on the dark list"
                );
                assert_eq!(
                    c.get(ix + s, iy + n / 2),
                    0xFF00_0000,
                    "{at}: the outline stays black"
                );
                hashes.push((at, crate::pins::fnv(&c)));
            }
        }
    }
    crate::pins::check("controls/listview_dark_icons", &hashes);
}

#[test]
fn a_list_without_rows_draws_its_note_atop_the_body_and_rows_hide_it() {
    crate::pins::fonts();
    let msg = "No items match your search.";
    let mut lv = view(0);
    lv.note = Some(msg.into());
    let r = Rect::new(0, 0, 300, 120);
    let mut got = Vec::new();
    for mode in crate::glass::Mode::ALL {
        let g = crate::glass::Settings {
            mode,
            ..Default::default()
        };
        let theme = crate::interfaces::theme_with(
            crate::interface::Interface::Glass,
            Default::default(),
            false,
            &g,
        );
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let lay = layout(&lv, r, &p.look.controls_at_100());
        for s in [1, 2] {
            let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
            let px = theme.fonts.size_px * s as u32;
            draw(&mut c, &text, &Paint { s, ..p }, &lv, &lay, None, px);
            got.push((format!("{mode:?} @{s}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("listview_note", &got);
    let (c, lay, theme) = render(&lv, r);
    let band = note::band(lay.body, lay.text);
    let ink = theme.colors.window_text.argb();
    let inked = (band.y..band.bottom()).any(|y| (band.x..band.right()).any(|x| c.get(x, y) == ink));
    assert!(inked, "the note is drawn in its band");
    let (bare, ..) = render(&view(0), r);
    let below = Rect::new(
        lay.body.x,
        band.bottom(),
        lay.body.width,
        lay.body.bottom() - band.bottom(),
    );
    for y in below.y..below.bottom() {
        for x in below.x..below.right() {
            assert_eq!(
                c.get(x, y),
                bare.get(x, y),
                "nothing under the note's band at ({x}, {y})"
            );
        }
    }
    let mut full = view(1);
    full.note = Some(msg.into());
    assert_eq!(
        render(&full, r).0.pixels,
        render(&view(1), r).0.pixels,
        "a row hides the note"
    );
    let mut tree = Tree::window("Network Connections", (300, 120));
    lv.access(&lay, &mut tree, access::ROOT, "list", "List");
    let said = tree
        .nodes()
        .any(|(_, n)| n.role() == Role::Label && n.value() == Some(msg));
    assert!(said, "a reader hears the note");
}

#[test]
fn tree_step_opens_closes_and_walks_the_tree() {
    let mut lv = tree_sample();
    let step = |lv: &ListView<TreeRows>, row, open| lv.tree_step(row, open);
    assert_eq!(step(&lv, 5, true), Some(TreeStep::Toggle(5)), "Right opens");
    assert_eq!(
        step(&lv, 0, true),
        Some(TreeStep::Select(1)),
        "Right enters"
    );
    assert_eq!(step(&lv, 2, true), None, "Right on a leaf");
    assert_eq!(
        step(&lv, 1, false),
        Some(TreeStep::Toggle(1)),
        "Left closes"
    );
    assert_eq!(
        step(&lv, 3, false),
        Some(TreeStep::Select(1)),
        "Left to the parent"
    );
    assert_eq!(
        step(&lv, 4, false),
        Some(TreeStep::Select(0)),
        "past the siblings' children"
    );
    assert_eq!(step(&lv, 5, false), None, "a closed root has no parent");
    lv.rows[3].1.open = Some(true);
    assert_eq!(
        step(&lv, 3, true),
        None,
        "an open branch with no children shown"
    );
    assert_eq!(view(3).tree_step(0, true), None, "a flat list");
}

#[test]
fn expander_at_hits_a_branchs_cell_and_misses_its_name() {
    let lv = tree_sample();
    let lay = layout(&lv, Rect::new(0, 0, 300, 200), &ControlMetrics::CLASSIC);
    let mid = |row: i32| lay.body.y + row * ROW_H + ROW_H / 2;
    let x = lay.body.x;
    assert_eq!(lv.expander_at(&lay, x + 9, mid(0)), Some(0));
    assert_eq!(
        lv.expander_at(&lay, x + 2 + 16 + 7, mid(1)),
        Some(1),
        "one level in"
    );
    assert_eq!(
        lv.expander_at(&lay, x + 9, mid(1)),
        None,
        "the parent's cell"
    );
    assert_eq!(lv.expander_at(&lay, x + 2 + 32 + 7, mid(2)), None, "a leaf");
    let name = lv.name_rect(&lay, 1, &TextRenderer::load(&FontConfig::default()), 11);
    assert_eq!(
        name.x + 2,
        x + name_x(ICON_PX) + 32,
        "the name past indent and cell"
    );
    assert_eq!(lv.expander_at(&lay, name.x + 4, mid(1)), None, "the name");
    assert_eq!(
        lv.hit(&lay, x + 9, mid(0)),
        Hit::Row(0),
        "the cell is still the row"
    );
}

#[test]
fn a_tree_rows_node_carries_its_level_and_whether_it_is_open() {
    use crate::access::{ROOT, Tree};
    let lv = tree_sample();
    let lay = layout(&lv, Rect::new(0, 0, 300, 200), &ControlMetrics::CLASSIC);
    let mut tree = Tree::window("", (300, 200));
    lv.access(&lay, &mut tree, ROOT, "list", "List");
    let node = |name: &str| {
        let (_, n) = (tree.nodes())
            .find(|(_, n)| n.role() == Role::ListBoxOption && n.label() == Some(name))
            .unwrap();
        (n.level(), n.is_expanded())
    };
    assert_eq!(node("Terminal"), (Some(1), Some(true)));
    assert_eq!(node("bash"), (Some(2), Some(true)));
    assert_eq!(node("top"), (Some(3), None));
    assert_eq!(node("Files"), (Some(1), Some(false)));
}

#[test]
fn a_branch_row_offers_the_toggle_a_reader_clicks_on_its_expander() {
    use crate::access::{Act, Published, ROOT, Request, Route, Tree};
    let lv = tree_sample();
    let lay = layout(&lv, Rect::new(0, 0, 300, 200), &ControlMetrics::CLASSIC);
    let mut tree = Tree::window("", (300, 200));
    lv.access(&lay, &mut tree, ROOT, "list", "List");
    let row = |name: &str| {
        (tree.nodes())
            .find(|(_, n)| n.role() == Role::ListBoxOption && n.label() == Some(name))
            .map(|(id, n)| (id, n.clone()))
            .unwrap()
    };
    let (terminal, open) = row("Terminal");
    let (files, closed) = row("Files");
    let (top, leaf) = row("top");
    let box_name = |row| {
        tree.get(Tree::id_of(row, "expander"))
            .and_then(|n| n.label())
    };
    assert_eq!(box_name(terminal), Some("Collapse Terminal"));
    assert_eq!(box_name(files), Some("Expand Files"));
    assert!(open.supports_action(accesskit::Action::Collapse));
    assert!(!open.supports_action(accesskit::Action::Expand));
    assert!(closed.supports_action(accesskit::Action::Expand));
    assert!(
        !leaf.supports_action(accesskit::Action::Expand),
        "a leaf has nothing to open"
    );
    let mut p = Published::default();
    p.update(tree);
    let at = |node, act| match p.route(Request { node, act }) {
        Route::Act(t) => Some(t.at),
        _ => None,
    };
    for (node, act, i) in [(terminal, Act::Collapse, 0), (files, Act::Expand, 5)] {
        let (x, y) = at(node, act).expect("the toggle lands on the row's expander");
        assert_eq!(lv.expander_at(&lay, x as i32, y as i32), Some(i));
    }
    assert_eq!(
        at(files, Act::Collapse),
        None,
        "a closed row does not collapse"
    );
    assert_eq!(at(top, Act::Expand), None);
    let triangle = Tree::id_of(files, "expander");
    let (x, y) = at(triangle, Act::Click).expect("a click on the triangle lands");
    assert_eq!(lv.expander_at(&lay, x as i32, y as i32), Some(5));
}

#[test]
fn a_branch_row_whose_column_hides_its_expander_offers_no_toggle() {
    use crate::access::{ROOT, Tree};
    let mut lv = tree_sample();
    lv.columns[0].width = 10;
    let lay = layout(&lv, Rect::new(0, 0, 300, 200), &ControlMetrics::CLASSIC);
    let mut tree = Tree::window("", (300, 200));
    lv.access(&lay, &mut tree, ROOT, "list", "List");
    let row = |name: &str| tree.find(Role::ListBoxOption, name).unwrap();
    let node = |id| tree.nodes().find(|(i, _)| *i == id).map(|(_, n)| n.clone());
    let (terminal, bash) = (node(row("Terminal")).unwrap(), node(row("bash")).unwrap());
    assert!(
        terminal.supports_action(accesskit::Action::Collapse),
        "a sliver of the root's expander shows"
    );
    assert_eq!(bash.is_expanded(), Some(true));
    assert!(
        !bash.supports_action(accesskit::Action::Collapse),
        "bash's expander lies past the column's edge"
    );
    assert!(node(Tree::id_of(row("bash"), "expander")).is_none());
}

#[test]
fn collapse_scrolls_an_expander_scrolled_out_sideways_back_in_and_lands_on_it() {
    use crate::access::{Act, Published, ROOT, Request, Route};
    let mut lv = tree_sample();
    let r = Rect::new(0, 0, 150, 200);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    lv.left = 100;
    let route = |lv: &ListView<TreeRows>| {
        let mut tree = crate::access::Tree::window("", (150, 200));
        lv.access(&lay, &mut tree, ROOT, "list", "List");
        let terminal = tree.find(Role::ListBoxOption, "Terminal").unwrap();
        let mut p = Published::default();
        p.update(tree);
        p.route(Request {
            node: terminal,
            act: Act::Collapse,
        })
    };
    let Route::Reveal { reveal, then: true } = route(&lv) else {
        panic!("the row shows and its expander doesn't: {:?}", route(&lv));
    };
    assert_eq!(reveal.row, 0);
    assert!(lv.reveal(reveal.row, &lay), "the list scrolls sideways");
    assert_eq!(
        lv.left_in(&lay),
        2,
        "the expander's left edge meets the body's"
    );
    let Route::Act(t) = route(&lv) else {
        panic!("the expander shows: {:?}", route(&lv));
    };
    assert_eq!(lv.expander_at(&lay, t.at.0 as i32, t.at.1 as i32), Some(0));
    assert!(!lv.reveal(0, &lay), "an expander in view stays put");
}

/// The tree sample with an icon per row in each look at scale 1 and 2: a branch's cell holds its
/// expander (Classic's 9 px box with its plus only while closed), a leaf's cell stays clear and a
/// leaf's icon lines up with its branch siblings'.
#[test]
fn a_tree_draws_expanders_and_indents_down_the_first_column() {
    use crate::interface::Interface;
    crate::pins::fonts();
    const INK: u32 = 0xFF12_3456;
    let mut hashes = Vec::new();
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(interface);
        let cm = base.controls();
        for s in [1, 2] {
            let at = format!("{interface:?} x{s}");
            let theme = base.scaled(s);
            let text = TextRenderer::load(&base.fonts);
            let text = text.for_output(s);
            let mut lv = tree_sample();
            let mut ic = Canvas::new((ICON_PX * s) as u32, (ICON_PX * s) as u32);
            ic.pixels.fill(INK);
            let ic = std::rc::Rc::new(ic);
            for (row, _) in lv.rows.iter_mut() {
                row.icon = Some(ic.clone());
            }
            let frame = Rect::new(0, 0, 300, cm.list_header + 6 * ROW_H + 4);
            let lay = layout(&lv, frame, &cm);
            assert_eq!(lay.rows, 6, "{at}: every row shows");
            let mut c = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
            draw(
                &mut c,
                text,
                &theme.paint(),
                &lv,
                &lay,
                None,
                theme.fonts.size_px,
            );
            let window = theme.colors.window.argb();
            let cell = |row: i32, depth: i32| {
                let x = (lay.body.x + ICON_X + 16 * depth) * s;
                let y = (lay.body.y + row * ROW_H) * s;
                Rect::new(x, y, 16 * s, ROW_H * s)
            };
            let inked = |r: Rect| {
                (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) != window))
            };
            for (row, depth) in [(0, 0), (1, 1), (5, 0)] {
                assert!(inked(cell(row, depth)), "{at}: row {row}'s expander");
            }
            assert!(!inked(cell(4, 1)), "{at}: a leaf's cell is clear");
            let icon_x = |row: i32| {
                let y = (lay.body.y + row * ROW_H + ROW_H / 2) * s;
                (0..c.width as i32).find(|&x| c.get(x, y) == INK)
            };
            assert_eq!(
                icon_x(4),
                icon_x(1),
                "{at}: a leaf's icon under its sibling's"
            );
            assert_eq!(
                icon_x(1),
                Some((lay.body.x + ICON_X + 32) * s),
                "{at}: one level and the cell in"
            );
            if interface == Interface::Classic {
                let shadow = theme.colors.button_shadow.argb();
                let ink = theme.colors.button_text.argb();
                for (row, depth, open) in [(0, 0, true), (5, 0, false)] {
                    let (cx, mid) = (
                        cell(row, depth).x + 7 * s,
                        cell(row, depth).y + ROW_H * s / 2,
                    );
                    assert_eq!(c.get(cx - 4 * s, mid), shadow, "{at}: row {row}'s ring");
                    assert_eq!(c.get(cx + 4 * s, mid), shadow, "{at}: row {row}'s ring");
                    assert_eq!(c.get(cx - 2 * s, mid), ink, "{at}: row {row}'s minus");
                    let plus = c.get(cx, mid - 2 * s);
                    assert_eq!(
                        plus == ink,
                        !open,
                        "{at}: row {row}'s plus only while closed"
                    );
                }
            }
            hashes.push((at, crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("controls/listview_tree", &hashes);
}

#[test]
fn a_list_with_check_boxes_draws_no_tree() {
    let mut lv = tree_sample();
    lv.checks = Some(vec![false; lv.rows.len()]);
    let flat = ListView {
        rows: lv.rows.iter().map(|(r, _)| r.clone()).collect::<Vec<Row>>(),
        columns: lv.columns.clone(),
        selection: lv.selection.clone(),
        checks: lv.checks.clone(),
        ..Default::default()
    };
    let lay = layout(&lv, Rect::new(0, 0, 300, 200), &ControlMetrics::CLASSIC);
    let x = lay.body.x;
    assert_eq!(lv.expander_at(&lay, x + 9, lay.body.y + ROW_H / 2), None);
    assert_eq!(lv.tree_step(0, true), None);
    assert_eq!(lv.tree_step(2, false), None);
    let text = TextRenderer::load(&FontConfig::default());
    assert_eq!(
        lv.name_rect(&lay, 2, &text, 11),
        flat.name_rect(&lay, 2, &text, 11)
    );
    let theme = Theme::default();
    let drawn = |draw_one: &dyn Fn(&mut Canvas)| {
        let mut c = Canvas::new(300, 200);
        draw_one(&mut c);
        c.pixels
    };
    let p = theme.paint();
    assert!(
        drawn(&|c| draw(c, &text, &p, &lv, &lay, None, 11))
            == drawn(&|c| draw(c, &text, &p, &flat, &lay, None, 11)),
        "the same pixels as the flat list"
    );
}

/// Name 60, Size 40, Type 50 and Date 50 wide, column moves on: their edges sit at x 62, 102,
/// 152 and 202 inside the 2 px frame.
fn movable() -> ListView {
    ListView {
        columns: vec![
            Column::new("Name", 60),
            Column::new("Size", 40),
            Column::new("Type", 50),
            Column::new("Date", 50),
        ],
        rows: (0..3)
            .map(|i| Row {
                icon: None,
                cells: vec![
                    format!("file{i}"),
                    "1 KB".into(),
                    "Text".into(),
                    "Today".into(),
                ],
            })
            .collect(),
        reorder: true,
        ..Default::default()
    }
}

const MOVE_R: Rect = Rect::new(0, 0, 220, 80);

/// Press `from`'s title at `x`, drag it to `to` and let go: the move the release reports.
fn drag_title(
    lv: &mut ListView,
    lay: &Layout,
    from: usize,
    x: i32,
    to: i32,
) -> Option<(usize, usize)> {
    lv.header.press(Some(from), false);
    lv.press_header(from, x);
    lv.drag_header(lay, to);
    lv.drop_header()
}

#[test]
fn a_title_wiggled_less_than_the_move_distance_is_still_a_click() {
    let mut lv = movable();
    let lay = layout(&lv, MOVE_R, &ControlMetrics::CLASSIC);
    lv.header.press(Some(1), false);
    lv.press_header(1, 80);
    assert!(
        !lv.drag_header(&lay, 80 + MOVE_PX - 1),
        "a wiggle draws nothing new"
    );
    assert_eq!(lv.header.release(), Some(1), "the release on it clicks");
    assert_eq!(lv.drop_header(), None);
    assert_eq!(lv.moving, None);
}

#[test]
fn a_title_dragged_past_the_move_distance_follows_and_its_release_sorts_nothing() {
    let mut lv = movable();
    let lay = layout(&lv, MOVE_R, &ControlMetrics::CLASSIC);
    lv.header.press(Some(1), false);
    lv.press_header(1, 80);
    assert!(
        lv.drag_header(&lay, 80 + MOVE_PX + 1),
        "the title goes live"
    );
    assert!(lv.moving.is_some_and(|m| m.live));
    assert!(lv.drag_header(&lay, 90), "the ghost follows");
    assert!(!lv.drag_header(&lay, 90), "the same spot draws nothing new");
    assert_eq!(lv.header.release(), None, "the release sorts nothing");
}

#[test]
fn a_title_drops_at_the_column_edge_nearest_the_pointer() {
    let lay = layout(&movable(), MOVE_R, &ControlMetrics::CLASSIC);
    for (from, to_x, want) in [
        (1, 150, Some((1, 2))),
        (1, 200, Some((1, 3))),
        (1, 500, Some((1, 3))),
        (2, 64, Some((2, 1))),
        (3, 70, Some((3, 1))),
        (2, 5, Some((2, 1))),
        (1, 60, None),
        (1, 104, None),
        (3, 210, None),
    ] {
        let mut lv = movable();
        assert_eq!(
            drag_title(&mut lv, &lay, from, 1000, to_x),
            want,
            "column {from} dropped at x {to_x}"
        );
        assert_eq!(lv.moving, None, "the release lets go");
    }
}

#[test]
fn the_first_column_never_moves_and_a_list_without_reorder_moves_none() {
    let mut lv = movable();
    let lay = layout(&lv, MOVE_R, &ControlMetrics::CLASSIC);
    lv.press_header(0, 20);
    assert_eq!(lv.moving, None, "Name stays first");
    assert!(!lv.drag_header(&lay, 140));
    let mut fixed = movable();
    fixed.reorder = false;
    assert_eq!(drag_title(&mut fixed, &lay, 2, 120, 64), None);
    assert_eq!(fixed.moving, None);
}

#[test]
fn esc_and_a_lost_pointer_drop_a_held_title_where_it_was() {
    let mut lv = movable();
    let lay = layout(&lv, MOVE_R, &ControlMetrics::CLASSIC);
    lv.header.press(Some(2), false);
    lv.press_header(2, 120);
    lv.drag_header(&lay, 64);
    assert!(lv.cancel_move());
    assert_eq!(lv.drop_header(), None);
    assert!(!lv.cancel_move(), "nothing left to drop");
    lv.press_header(2, 120);
    lv.header.press(Some(2), false);
    assert!(lv.cancel_move(), "a held title's click goes too");
    assert_eq!(lv.header.release(), None);
    lv.press_header(2, 120);
    lv.drag_header(&lay, 64);
    lv.cancel_pointer();
    assert_eq!(lv.moving, None);
}

#[test]
fn a_scrolled_list_at_twice_the_text_drops_at_its_drawn_edges() {
    let cm = ControlMetrics {
        text: TextUnits::new(22, 11),
        ..ControlMetrics::CLASSIC
    };
    let mut lv = movable();
    lv.left = 50;
    let lay = layout(&lv, MOVE_R, &cm);
    assert!(lv.left_in(&lay) == 50, "the columns overflow and scroll");
    // At 200% the edges sit at 122, 202, 302 and 402, 50 px further left.
    let edge = |k: i32| lay.header.x + [120, 200, 300, 400][k as usize] - 50;
    assert_eq!(drag_title(&mut lv, &lay, 1, 100, edge(2) + 3), Some((1, 2)));
    assert_eq!(drag_title(&mut lv, &lay, 2, 200, edge(0) - 3), Some((2, 1)));
    assert_eq!(
        drag_title(&mut lv, &lay, 1, 100, edge(3)),
        Some((1, 2)),
        "past the strip's right end the pointer holds to it"
    );
}

#[test]
fn a_drop_edge_scrolled_just_out_of_the_header_marks_the_header_end() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let cm = ControlMetrics {
        text: TextUnits::new(22, 11),
        ..ControlMetrics::CLASSIC
    };
    let mut lv = movable();
    lv.left = 125;
    let lay = layout(&lv, MOVE_R, &cm);
    assert_eq!(lv.left_in(&lay), 125);
    // Name's right edge sits 5 px left of the header; Type's title starts at 75.
    lv.press_header(2, lay.header.x + 100);
    lv.drag_header(&lay, lay.header.x + 10);
    assert_eq!(lv.move_gap(&lay), Some(1), "after Name");
    let mut c = Canvas::new(MOVE_R.width as u32, MOVE_R.height as u32);
    draw(
        &mut c,
        &text,
        &theme.paint(),
        &lv,
        &lay,
        None,
        theme.fonts.size_px,
    );
    let ink = theme.colors.window_text.argb();
    let head = lay.header;
    let marked: Vec<i32> = (head.x..head.right())
        .filter(|&x| (head.y..head.bottom()).all(|y| c.get(x, y) == ink))
        .collect();
    assert_eq!(
        marked,
        [head.x, head.x + 1],
        "the mark at the header's left end"
    );
}

#[test]
fn a_held_title_in_a_header_squeezed_narrower_than_the_mark_drops_nowhere_and_draws() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let mut lv = movable();
    let mut lay = layout(&lv, MOVE_R, &ControlMetrics::CLASSIC);
    lv.press_header(1, lay.header.x + 80);
    lv.drag_header(&lay, lay.header.x + 145);
    assert_eq!(lv.move_gap(&lay), Some(3));
    let mut c = Canvas::new(MOVE_R.width as u32, MOVE_R.height as u32);
    for w in [1, 0] {
        lay.header.width = w;
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &lv,
            &lay,
            None,
            theme.fonts.size_px,
        );
        lv.drag_header(&lay, lay.header.x + 100);
        assert_eq!(lv.move_gap(&lay), None, "{w} px wide");
    }
}

#[test]
fn moved_index_shifts_the_columns_between_from_and_to() {
    for (i, from, to, want) in [
        (1, 1, 3, 3),
        (2, 1, 3, 1),
        (3, 1, 3, 2),
        (0, 1, 3, 0),
        (4, 1, 3, 4),
        (3, 3, 1, 1),
        (1, 3, 1, 2),
        (2, 3, 1, 3),
        (0, 3, 1, 0),
        (2, 2, 2, 2),
    ] {
        assert_eq!(moved_index(i, from, to), want, "column {i}, {from} to {to}");
    }
}

#[test]
fn move_column_moves_the_column_and_the_sort_follows_it() {
    let mut lv = movable();
    lv.sort = Some((2, false));
    lv.move_column(2, 1);
    let titles: Vec<&str> = lv.columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Name", "Type", "Size", "Date"]);
    assert_eq!(lv.sort, Some((1, false)), "Type stays sorted");
    lv.move_column(1, 3);
    assert_eq!(lv.sort, Some((3, false)));
    lv.move_column(0, 9);
    assert_eq!(lv.columns.len(), 4, "a column out of range moves nothing");
}

#[test]
fn a_columns_figure_shows_after_its_title_and_reads_as_the_headers_description() {
    let mut lv = movable();
    lv.columns[1].figure = Some("34%".into());
    assert_eq!(lv.columns[1].header_text(), "Size 34%");
    assert_eq!(lv.columns[2].header_text(), "Type");
    lv.rows[0].cells[1] = "4 KB".into();
    let lay = layout(&lv, MOVE_R, &ControlMetrics::CLASSIC);
    let mut t = Tree::window("list", (220, 80));
    lv.access(&lay, &mut t, crate::access::ROOT, "list", "List");
    let size = t
        .find(Role::ColumnHeader, "Size")
        .expect("named by its title");
    assert_eq!(t.get(size).unwrap().description(), Some("34%"));
    let row = (t.nodes())
        .find(|(_, n)| n.role() == Role::ListBoxOption)
        .map(|(_, n)| n.description().unwrap_or_default().to_string())
        .unwrap();
    assert!(
        row.starts_with("Size: 4 KB"),
        "a row names the column alone: {row}"
    );
}

#[test]
fn the_header_is_a_group_of_column_headers_in_their_order() {
    use crate::access::accesskit::{Action, SortDirection};
    let mut lv = movable();
    lv.sort = Some((2, true));
    lv.sorts = true;
    let lay = layout(&lv, MOVE_R, &ControlMetrics::CLASSIC);
    let headers = |lv: &ListView| {
        let mut t = Tree::window("list", (220, 80));
        lv.access(&lay, &mut t, crate::access::ROOT, "list", "List");
        let group = t
            .nodes()
            .find(|(_, n)| n.role() == Role::Group)
            .map(|(id, _)| id)
            .expect("the header group");
        let kids: Vec<NodeId> = t.get(group).unwrap().children().to_vec();
        kids.iter()
            .map(|&k| {
                let n = t.get(k).unwrap();
                assert_eq!(n.role(), Role::ColumnHeader);
                assert_eq!(n.supports_action(Action::Click), lv.sorts);
                (
                    n.label().unwrap_or_default().to_string(),
                    n.sort_direction(),
                    k,
                )
            })
            .collect::<Vec<_>>()
    };
    let got = headers(&lv);
    let names: Vec<&str> = got.iter().map(|(l, ..)| l.as_str()).collect();
    assert_eq!(names, ["Name", "Size", "Type", "Date"]);
    assert_eq!(got[2].1, Some(SortDirection::Ascending));
    assert_eq!(got[1].1, None);
    let type_id = got[2].2;
    lv.move_column(2, 1);
    lv.sort = lv.sort.map(|(i, _)| (i, false));
    let got = headers(&lv);
    let names: Vec<&str> = got.iter().map(|(l, ..)| l.as_str()).collect();
    assert_eq!(names, ["Name", "Type", "Size", "Date"], "the moved order");
    assert_eq!(got[1].1, Some(SortDirection::Descending));
    assert_eq!(got[1].2, type_id, "Type keeps its node through the move");
    lv.sorts = false;
    headers(&lv);
}

/// Pinned per look at scale 1 and 2: Size dragged over Type, and dragged where it would stay,
/// which draws no mark.
#[test]
fn a_title_held_for_a_move_draws_its_ghost_and_drop_mark_in_every_look() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let glass = crate::glass::Settings::default();
    let looks = [
        (Interface::Classic, false),
        (Interface::Blue, false),
        (Interface::Blue, true),
        (Interface::Glass, false),
    ];
    let mut pins = Vec::new();
    for (i, dark) in looks {
        let base = crate::interfaces::theme_with(i, crate::blue::Variant::Blue, dark, &glass);
        for s in [1, 2] {
            let theme = base.scaled(s);
            let p = Paint { s, ..theme.paint() };
            let at = format!("{i:?}{} @{s}", if dark { " dark" } else { "" });
            let lay = layout(&movable(), MOVE_R, &base.look.controls_at_100());
            let render = |lv: &ListView| {
                let mut c = Canvas::new((MOVE_R.width * s) as u32, (MOVE_R.height * s) as u32);
                draw(&mut c, &text, &p, lv, &lay, None, theme.fonts.size_px);
                c
            };
            let head = lay.header.scaled(s);
            let row = |c: &Canvas, y: i32| -> Vec<u32> {
                (head.x..head.right()).map(|x| c.get(x, y)).collect()
            };
            let plain = render(&movable());
            let mut lv = movable();
            lv.press_header(1, lay.header.x + 80);
            lv.drag_header(&lay, lay.header.x + 145);
            assert_eq!(lv.move_gap(&lay), Some(3), "{at}");
            let moving = render(&lv);
            let mid = head.y + head.height / 2;
            assert_ne!(row(&moving, mid), row(&plain, mid), "{at}: the ghost shows");
            let ink = if i == Interface::Classic {
                theme.colors.window_text
            } else {
                theme.colors.hilight
            }
            .argb();
            let edge = (lay.header.x + 150) * s;
            let marked: Vec<i32> = (head.x..head.right())
                .filter(|&x| (head.y..head.bottom()).all(|y| moving.get(x, y) == ink))
                .collect();
            assert_eq!(
                marked,
                (edge - s..edge + s).collect::<Vec<_>>(),
                "{at}: the mark straddles Type's far edge"
            );
            let mut home = movable();
            home.press_header(1, lay.header.x + 80);
            home.drag_header(&lay, lay.header.x + 100);
            assert_eq!(home.move_gap(&lay), None, "{at}");
            let stays = render(&home);
            assert!(
                !(head.x..head.right())
                    .any(|x| (head.y..head.bottom()).all(|y| stays.get(x, y) == ink)),
                "{at}: no mark where the title would stay"
            );
            pins.push((at.clone(), fnv(&moving)));
            pins.push((format!("{at} in place"), fnv(&stays)));
        }
    }
    crate::pins::check("controls/listview_header_move", &pins);
}

/// A window draws on a canvas that carries its scale, the paint at scale 1: the ghost and the
/// mark land in device pixels there too.
#[test]
fn a_title_held_for_a_move_draws_on_a_canvas_at_scale_2() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let lay = layout(&movable(), MOVE_R, &ControlMetrics::CLASSIC);
    let mut lv = movable();
    lv.press_header(1, lay.header.x + 80);
    lv.drag_header(&lay, lay.header.x + 145);
    let mut c = Canvas::with_scale(MOVE_R.width as u32, MOVE_R.height as u32, 2);
    let p = classic_paint(&theme.colors, 1);
    draw(&mut c, &text, &p, &lv, &lay, None, theme.fonts.size_px);
    let ink = theme.colors.window_text.argb();
    let (dw, _) = c.device_size();
    let head = lay.header.scaled(2);
    let at = |x: i32, y: i32| c.pixels[(y * dw as i32 + x) as usize];
    let marked: Vec<i32> = (head.x..head.right())
        .filter(|&x| (head.y..head.bottom()).all(|y| at(x, y) == ink))
        .collect();
    let edge = (lay.header.x + 150) * 2;
    assert_eq!(marked, (edge - 2..edge + 2).collect::<Vec<_>>());
}

#[test]
fn a_scroll_leaves_no_row_hot_until_the_pointer_moves() {
    let mut lv = view(40);
    let lay = layout(&lv, Rect::new(0, 0, 200, 100), &ControlMetrics::CLASSIC);
    let (x, y) = (lay.body.x + 10, lay.body.y + 3);
    lv.hover(&lay, x, y);
    assert_eq!(lv.hot, Some(0));
    assert!(lv.scroll(3, &lay));
    assert_eq!(lv.hot, None, "the row under the pointer moved away");
    lv.hover(&lay, x, y);
    assert_eq!(lv.hot, Some(3));
}

/// Greyed rows of a name and a detail.
#[derive(Default)]
struct GreyedRows;

impl Rows for GreyedRows {
    fn len(&self) -> usize {
        2
    }
    fn icon(&self, _: usize) -> Option<&Canvas> {
        None
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        Cow::Borrowed(["Cut file", "Hidden file", "Moved", "Kept"][col * 2 + row])
    }
    fn greyed(&self, _: usize) -> bool {
        true
    }
}

#[test]
fn dark_glass_lightens_a_greyed_row_on_its_selection_box() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv: ListView<GreyedRows> = ListView {
        columns: vec![Column::new("Name", 80), Column::new("Detail", 80)],
        frame: false,
        ..Default::default()
    };
    let r = Rect::new(0, 0, 180, 80);
    let mut got = Vec::new();
    for (mode, on_box) in [
        (crate::glass::Mode::Light, None),
        (
            crate::glass::Mode::Dark,
            Some(crate::glass::DARK_DIMMED_ON_SELECTION),
        ),
    ] {
        let g = crate::glass::Settings {
            mode,
            ..Default::default()
        };
        let theme = crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        let lay = layout(&lv, r, &theme.look.controls_at_100());
        lv.select(Some(0), &lay);
        for (active, s) in [true, false].into_iter().flat_map(|a| [(a, 1), (a, 2)]) {
            lv.inactive = !active;
            let p = Paint {
                s,
                active,
                ..theme.paint()
            };
            let px = theme.fonts.size_px * s as u32;
            let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
            draw(&mut c, &text, &p, &lv, &lay, None, px);
            let at = format!("{mode:?} active {active} scale {s}");
            got.push((at.clone(), fnv(&c)));
            let detail = |row: usize| {
                let x = (lay.body.x + lay.col_w(&lv.columns[0]) + CELL_X) * s;
                let w = text.measure(&lv.rows.cell(row, 1), false, px);
                let y = lay.body.y * s + row as i32 * lay.row_h() * s;
                Rect::new(x, y, w, lay.row_h() * s)
            };
            let pixels = |r: Rect| {
                (r.y..r.bottom()).flat_map(move |y| (r.x..r.right()).map(move |x| (x, y)))
            };
            let lightest = |r: Rect| pixels(r).map(|(x, y)| (c.get(x, y) >> 16) & 0xFF).max();
            let grey = u32::from(p.cs.gray_text.r);
            match on_box {
                // Grey ink blended over a darker ground never comes out lighter than itself.
                Some(ink) => {
                    assert!(
                        lightest(detail(0)).unwrap() > (grey + u32::from(ink.r)) / 2,
                        "{at}: the selected row is lighter than gray_text"
                    );
                    assert!(
                        lightest(detail(1)).unwrap() <= grey,
                        "{at}: a row off the box keeps gray_text"
                    );
                }
                None => {
                    let keeps_grey =
                        |r: Rect| pixels(r).any(|(x, y)| c.get(x, y) == p.cs.gray_text.argb());
                    assert!(
                        keeps_grey(detail(0)),
                        "{at}: the selected row keeps gray_text"
                    );
                }
            }
        }
    }
    crate::pins::check("controls/listview_glass_greyed_on_selection", &got);
}

/// Without the keyboard a pick greys to the face colour, unless the scheme's face is its window
/// colour: there it keeps the highlight.
#[test]
fn an_inactive_pick_keeps_the_highlight_where_the_face_is_the_window() {
    let text = TextRenderer::load(&FontConfig::default());
    let mut lv = view(2);
    lv.inactive = true;
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    lv.select(Some(0), &lay);
    for (name, lit) in [
        ("High Contrast Black", true),
        ("High Contrast White", true),
        ("Reprise Standard", false),
    ] {
        let cs = crate::schemes::scheme(name).expect("a scheme");
        let mut c = Canvas::new(300, 100);
        draw(&mut c, &text, &classic_paint(&cs, 1), &lv, &lay, None, 11);
        let row = Rect::new(lay.body.x, lay.body.y, lay.body.width, lay.row_h());
        let has = |color: Color| {
            (row.y..row.bottom()).any(|y| (row.x..row.right()).any(|x| c.get(x, y) == color.argb()))
        };
        let (fill, ink) = match lit {
            true => (cs.hilight, cs.hilight_text),
            false => (cs.button_face, cs.button_text),
        };
        assert!(has(fill), "{name}: the pick's fill");
        assert!(has(ink), "{name}: the pick's ink");
        if !lit {
            assert!(!has(cs.hilight), "{name}: no highlight");
        }
    }
}

#[test]
fn a_list_scrolled_to_its_end_draws_from_the_row_that_fills_the_body_after_it_grows() {
    let cm = ControlMetrics::CLASSIC;
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let paint = classic_paint(&theme.colors, 1);
    let mut lv = view(30);
    let small = layout(&lv, Rect::new(0, 0, 200, 120), &cm);
    assert!(lv.scroll(100, &small));
    assert_eq!(lv.top, 30 - small.rows, "scrolled to the last row");

    let r = Rect::new(0, 0, 200, 600);
    let tall = layout(&lv, r, &cm);
    assert_eq!(tall.scrollbar, None, "every row fits");
    let (x, y) = (tall.body.x + 10, tall.body.y + 3);
    assert_eq!(
        lv.hit(&tall, x, y),
        Hit::Row(0),
        "the first row tops the body"
    );
    let drawn = |lv: &ListView| {
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        draw(&mut c, &text, &paint, lv, &layout(lv, r, &cm), None, 11);
        c
    };
    assert!(
        drawn(&lv) == drawn(&view(30)),
        "drawn as a list never scrolled"
    );

    let mid = layout(&lv, Rect::new(0, 0, 200, 300), &cm);
    assert_eq!(
        lv.top_in(&mid),
        30 - mid.rows,
        "the last row still ends the body"
    );
    assert!(lv.scroll(-1, &mid), "the wheel moves up from there");
    assert_eq!(lv.top, 30 - mid.rows - 1);
}

#[test]
fn a_cut_cell_tips_its_whole_text_and_an_uncut_one_none() {
    const NAME: &str = "a file name far too long for its column.txt";
    const VERSION: &str = "3.24.41-4ubuntu1.2 to 3.24.41-4ubuntu1.3";
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let mut lv = view(2);
    lv.rows[0].cells = vec![NAME.into(), VERSION.into()];
    let r = Rect::new(0, 0, 220, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let (cut, short) = (lv.row_rect(&lay, 0), lv.row_rect(&lay, 1));
    let name_x = lay.body.x + 30;
    let size_x = lay.body.x + lay.col_w(&lv.columns[0]) + 10;
    let tip = |x, y| lv.cell_tip(&lay, x, y, &text, px);
    assert_eq!(tip(name_x, cut.y + 2).as_deref(), Some(NAME));
    assert_eq!(tip(size_x, cut.y + 2).as_deref(), Some(VERSION));
    assert_eq!(tip(name_x, short.y + 2), None, "file1.txt fits");
    assert_eq!(tip(size_x, short.y + 2), None, "1 KB fits");

    assert!(lv.rest_at(&lay, size_x, cut.y + 2, &text, px));
    assert!(
        !lv.rest_at(&lay, size_x + 3, cut.y + 4, &text, px),
        "the same cell keeps its rest"
    );
    let offered = |lv: &ListView| render(lv, r).0.take_offer();
    let whole = ReportedTip {
        text: VERSION.into(),
        at: (size_x, cut.y + 2),
    };
    assert_eq!(offered(&lv), Some(whole));
    assert!(lv.rest_at(&lay, size_x, short.y + 2, &text, px));
    assert_eq!(offered(&lv), None);
}

#[test]
fn a_cut_name_keeps_its_rows_mark_whole() {
    const MARK: &str = " (not found)";
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let row = |name: &str| Row {
        icon: None,
        cells: vec![name.into()],
    };
    let marked = format!("Nextcloud Desktop Client{MARK}");
    let lv = ListView {
        columns: vec![Column::new("Startup Item", 160)],
        rows: IconRows {
            rows: vec![row(&marked), row("A long name with no mark at its end")],
            kept: vec![MARK.len()],
        },
        ..ListView::default()
    };
    let lay = layout(&lv, Rect::new(0, 0, 220, 100), &ControlMetrics::CLASSIC);
    let shown = |i: usize| {
        let name = lv.rows.cell(i, 0).into_owned();
        lv.cut_name(&name, i, lv.name_room(&lay, i).1, &text, px)
            .text
            .into_owned()
    };
    let cut = shown(0);
    assert!(
        cut.starts_with("Nextcloud") && cut.ends_with(&format!("...{MARK}")),
        "{cut}"
    );
    let plain = shown(1);
    assert!(
        plain.starts_with("A long") && plain.ends_with("..."),
        "{plain}"
    );
}

#[test]
fn a_list_with_cell_tips_off_never_rests_on_a_cut_cell() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let mut lv = view(1);
    lv.rows[0].cells[0] = "a file name far too long for its column.txt".into();
    lv.cell_tips = false;
    let r = Rect::new(0, 0, 220, 100);
    let lay = layout(&lv, r, &ControlMetrics::CLASSIC);
    let y = lv.row_rect(&lay, 0).y + 2;
    for x in [lay.body.x + 30, lay.body.x + 40] {
        assert!(!lv.rest_at(&lay, x, y, &text, px), "no change at x {x}");
    }
    assert_eq!(lv.tip, None);
    assert_eq!(render(&lv, r).0.take_offer(), None);
}

#[test]
fn scrolling_sideways_drops_the_cell_tip() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let mut lv = view(1);
    lv.rows[0].cells[0] = "a file name far too long for its column.txt".into();
    let lay = layout(&lv, Rect::new(0, 0, 150, 100), &ControlMetrics::CLASSIC);
    let (x, y) = (lay.body.x + 30, lv.row_rect(&lay, 0).y + 2);
    assert!(lv.rest_at(&lay, x, y, &text, px));
    assert!(!lv.hscroll(-10, &lay), "already at the left edge");
    assert!(lv.tip.is_some(), "a scroll that goes nowhere keeps the tip");
    assert!(lv.hscroll(10, &lay));
    assert_eq!(lv.tip, None);
}
