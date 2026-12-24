use super::details::details_listview;
use super::*;
use crate::access::accesskit::Role;
use crate::classic::widgets::FIELD_PAD;
use crate::controls::iconview::{self, IconMove};
use crate::controls::shellgrid;
use crate::look::{Paint, classic_paint};
use crate::pointer::{COLUMN_PX, WHEEL_ROWS};
use crate::selection::Mods;
use crate::text::{Align, TextRenderer};
use crate::textedit::TextEdit;
use crate::theme::{ColorScheme, FontConfig, Theme};

#[test]
fn a_thumbnail_fits_the_frame_at_the_windows_scale() {
    let big = Canvas::from_pixels(256, 192, vec![0xff00_00ff; 256 * 192]);
    let one = fit_thumb(big.clone(), (800, 600), THUMB_INNER, 1);
    assert_eq!((one.width, one.height, one.scale()), (94, 71, 1));
    assert_eq!(one.get(10, 10), 0xff00_00ff);
    let two = fit_thumb(big, (800, 600), THUMB_INNER, 2);
    assert_eq!((two.width, two.height, two.scale()), (94, 71, 2));
    assert_eq!(two.device_size(), (188, 142));
    let small = Canvas::from_pixels(94, 71, vec![0xff00_00ff; 94 * 71]);
    assert_eq!(
        fit_thumb(small, (800, 600), THUMB_INNER, 2).device_size(),
        (188, 142)
    );
    let tiny = Canvas::from_pixels(16, 8, vec![1; 128]);
    let t = fit_thumb(tiny.clone(), (16, 8), THUMB_INNER, 1);
    assert_eq!(t, tiny);
    assert_eq!(
        fit_thumb(tiny, (16, 8), THUMB_INNER, 3).device_size(),
        (48, 24)
    );
}

#[test]
fn a_tile_thumbnail_fits_and_centres_in_the_tile_icon_square() {
    let pic = Canvas::from_pixels(120, 80, vec![0xff00_00ff; 120 * 80]);
    let one = tile_thumb(&pic, (600, 400), 1);
    assert_eq!((one.width, one.height, one.scale()), (48, 48, 1));
    assert_eq!(
        (
            one.get(0, 7),
            one.get(1, 9),
            one.get(46, 38),
            one.get(0, 40)
        ),
        (0, 0xff00_00ff, 0xff00_00ff, 0)
    );
    let edge = [(0, 8), (47, 8), (0, 39), (47, 39), (20, 8)].map(|(x, y)| one.get(x, y));
    assert_eq!(edge, [TILE_EDGE.argb(); 5], "an edge around the picture");
    let mut clear = pic.clone();
    clear.pixels[0] = 0;
    clear.pixels.iter_mut().take(360).for_each(|p| *p = 0);
    let logo = tile_thumb(&clear, (600, 400), 1);
    assert_eq!(
        logo.get(20, 39),
        0xff00_00ff,
        "no edge on a cut-out picture"
    );
    let two = tile_thumb(&pic, (600, 400), 2);
    assert_eq!((two.width, two.device_size()), (48, (96, 96)));
    let tiny = tile_thumb(&Canvas::from_pixels(8, 8, vec![0xff00_ff00; 64]), (8, 8), 1);
    assert_eq!(
        (
            tiny.get(19, 19),
            tiny.get(20, 20),
            tiny.get(27, 27),
            tiny.get(28, 28)
        ),
        (0, 0xff00_ff00, 0xff00_ff00, 0),
        "never past its own size"
    );
}

#[test]
fn a_tile_with_a_thumbnail_draws_it_in_place_of_its_icon() {
    crate::pins::fonts();
    let theme = Theme::default();
    let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
    let (icon, picture) = (Color::rgb(200, 0, 0), 0xff20_6040);
    let pic = Canvas::from_pixels(60, 40, vec![picture; 60 * 40]);
    let mut got = Vec::new();
    for s in [1, 2] {
        let mut sv = view(2);
        sv.mode = Mode::Tiles;
        for e in &mut sv.entries {
            e.icon48 = Some(std::rc::Rc::new(square(48, icon)));
        }
        sv.entries[1].tile = Some(std::rc::Rc::new(tile_thumb(&pic, (60, 40), 1)));
        let r = Rect::new(0, 0, 500, 120);
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
        let p = classic_paint(&theme.colors, s);
        draw(&mut c, &text, &p, &sv, &lay, None, px * s as u32);
        let count = |px: u32| c.pixels.iter().filter(|&&p| p == px).count();
        if s == 1 {
            assert_eq!(
                count(icon.argb()),
                48 * 48,
                "only the first tile wears its icon"
            );
            assert_eq!(count(picture), 46 * 30, "the second its thumbnail");
        }
        got.push((format!("@{s}"), fnv(&c)));
    }
    crate::pins::check("shellview/tile_thumbnail", &got);
}

pub(crate) fn rend() -> (TextRenderer, u32) {
    (
        TextRenderer::load(&FontConfig::default()),
        Theme::default().fonts.size_px,
    )
}

pub(crate) fn entry(name: &str) -> Entry {
    Entry {
        name: name.into(),
        kind: "File".into(),
        ..Default::default()
    }
}

pub(crate) fn view(n: usize) -> ShellView {
    ShellView {
        entries: (0..n).map(|i| entry(&format!("item{i}"))).collect(),
        ..Default::default()
    }
}

pub(crate) fn square(n: u32, color: Color) -> Canvas {
    let mut c = Canvas::new(n, n);
    c.fill_rect(Rect::new(0, 0, n as i32, n as i32), color);
    c
}

/// The cache hands back the same layout while nothing `layout` reads changes, and a fresh one equal to `layout`'s after any input does.
#[test]
fn layout_cache_rebuilds_only_when_an_input_changes() {
    let cache = LayoutCache::default();
    let mut sv = view(40);
    sv.mode = Mode::Icons;
    let r = Rect::new(0, 0, 300, 200);
    let first = cache.get(&sv, r, &ControlMetrics::CLASSIC);
    sv.selection.set_only(Some(3));
    sv.marquee = Some(Rect::new(1, 1, 5, 5));
    assert!(
        Rc::ptr_eq(&first, &cache.get(&sv, r, &ControlMetrics::CLASSIC)),
        "a selection or marquee change reuses the cached layout"
    );
    let changes: [fn(&mut ShellView, &mut Rect); 7] = [
        |_, r| r.width += 1,
        |sv, _| sv.set_mode(Mode::Details),
        |sv, _| sv.entries.truncate(10),
        |sv, _| sv.top = 1,
        |sv, _| sv.left = 5,
        |sv, _| sv.columns[0].width += 10,
        |sv, _| {
            sv.groups = vec![Group {
                title: "A".into(),
                first: 0,
            }]
        },
    ];
    let mut r = r;
    for (n, change) in changes.iter().enumerate() {
        let before = cache.get(&sv, r, &ControlMetrics::CLASSIC);
        change(&mut sv, &mut r);
        let after = cache.get(&sv, r, &ControlMetrics::CLASSIC);
        assert!(
            !Rc::ptr_eq(&before, &after),
            "change {n} rebuilds the layout"
        );
        assert_eq!(
            *after,
            layout(&sv, r, &ControlMetrics::CLASSIC),
            "change {n} caches layout's answer"
        );
    }
    let thick = ControlMetrics {
        scroll: 17,
        ..ControlMetrics::CLASSIC
    };
    let before = cache.get(&sv, r, &ControlMetrics::CLASSIC);
    let after = cache.get(&sv, r, &thick);
    assert!(!Rc::ptr_eq(&before, &after), "a look's sizes rebuild it");
    assert_eq!(*after, layout(&sv, r, &thick));
}

/// List's rows start [`LIST_TOP`] below the field, and each column is as wide as its widest
/// name past the icon plus the gap, held to half the view.
#[test]
fn list_columns_fit_their_widest_name_held_to_half_the_view() {
    let mut sv = view(5);
    sv.mode = Mode::List;
    // Two rows to a column: three columns of names 50 and 300, 20 and 10, then 900 px wide.
    let r = Rect::new(
        0,
        0,
        1000 + 2 * FIELD_PAD,
        2 * ROW_H + LIST_TOP + 2 * FIELD_PAD,
    );
    let lay = layout_with(&sv, r, &ControlMetrics::CLASSIC, &[50, 300, 20, 10, 900]);
    let lead = ICON_PX + listview::NAME_GAP + LIST_COL_GAP;
    let (x0, y0) = (lay.body.x, lay.body.y + LIST_TOP);
    assert_eq!(lay.cells[0], Rect::new(x0, y0, lead + 300, ROW_H));
    assert_eq!(lay.cells[1], Rect::new(x0, y0 + ROW_H, lead + 300, ROW_H));
    assert_eq!(
        lay.cells[2],
        Rect::new(x0 + lead + 300, y0, lead + 20, ROW_H)
    );
    assert_eq!(lay.cells[4].width, 500, "half the 1000 px view");
    assert_eq!(lay.content.0, 2 * lead + 320 + 500);
    assert!(lay.hscroll.is_none());
    let unmeasured = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(unmeasured.cells.iter().all(|c| c.width == COL_W));
    assert_eq!(unmeasured.cells[0].y, y0);
}

/// A view narrower than twice the fixed pitch still lets a long name take [`COL_W`].
#[test]
fn a_list_column_cap_never_drops_under_the_fixed_pitch() {
    let mut sv = view(1);
    sv.mode = Mode::List;
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout_with(&sv, r, &ControlMetrics::CLASSIC, &[1000]);
    assert_eq!(lay.cells[0].width, COL_W);
}

fn name_widths(sv: &ShellView, text: &TextRenderer, px: u32) -> Vec<i32> {
    (sv.entries.iter())
        .map(|e| text.measure(&e.name, false, px))
        .collect()
}

/// Names `f` has the cache measure.
fn measured(f: impl FnOnce()) -> usize {
    let before = MEASURED.get();
    f();
    MEASURED.get() - before
}

/// The cache lays List out with the widths it measured, and while the names, the face and the
/// size hold it measures nothing and hands back the same layout.
#[test]
fn the_layout_cache_fits_list_to_the_names_it_measured() {
    let (text, px) = rend();
    let cache = LayoutCache::default();
    let mut sv = view(3);
    sv.mode = Mode::List;
    let r = Rect::new(0, 0, 600, 200);
    let cm = ControlMetrics::CLASSIC;
    assert_eq!(*cache.get(&sv, r, &cm), layout(&sv, r, &cm), "unmeasured");
    assert_eq!(measured(|| cache.measure(&sv, &text, px)), 3);
    let fitted = cache.get(&sv, r, &cm);
    assert_eq!(
        *fitted,
        layout_with(&sv, r, &cm, &name_widths(&sv, &text, px))
    );
    assert!(fitted.cells[0].width < COL_W, "item0 is short");
    assert_eq!(measured(|| cache.measure(&sv, &text, px)), 0);
    assert!(Rc::ptr_eq(&fitted, &cache.get(&sv, r, &cm)), "same names");
}

/// A renamed entry measures only its own name, and the column it sits in widens to it whole.
#[test]
fn a_renamed_entry_measures_only_its_name() {
    let (text, px) = rend();
    let cache = LayoutCache::default();
    let mut sv = view(30);
    sv.mode = Mode::List;
    let (r, cm) = (Rect::new(0, 0, 900, 200), ControlMetrics::CLASSIC);
    cache.measure(&sv, &text, px);
    sv.entries[1].name = "Screenshot 2026-12-02 10-47-03.png".into();
    sv.names_changed();
    assert_eq!(measured(|| cache.measure(&sv, &text, px)), 1);
    let longer = cache.get(&sv, r, &cm);
    assert_eq!(
        *longer,
        layout_with(&sv, r, &cm, &name_widths(&sv, &text, px))
    );
    let label = label_rect(&sv, &longer, 1, &text, px);
    let whole = text.measure(&sv.entries[1].name, false, px);
    assert_eq!(label.width, whole, "the name reads whole");
}

/// A re-sort moves the measured widths with their names and measures none.
#[test]
fn a_resort_measures_no_name() {
    let (text, px) = rend();
    let cache = LayoutCache::default();
    let mut sv = view(30);
    sv.mode = Mode::List;
    sv.entries[0].name = "a much longer name than the others.txt".into();
    sv.names_changed();
    let (r, cm) = (Rect::new(0, 0, 900, 200), ControlMetrics::CLASSIC);
    cache.measure(&sv, &text, px);
    sv.sort = Some((0, true));
    sort_by_column(&mut sv, 0);
    assert_ne!(sv.entries[0].name, "a much longer name than the others.txt");
    assert_eq!(measured(|| cache.measure(&sv, &text, px)), 0);
    assert_eq!(
        *cache.get(&sv, r, &cm),
        layout_with(&sv, r, &cm, &name_widths(&sv, &text, px))
    );
}

/// Another renderer or text size measures every name again and lays List out afresh.
#[test]
fn a_face_or_size_change_measures_again() {
    let (text, px) = rend();
    let cache = LayoutCache::default();
    let mut sv = view(4);
    sv.mode = Mode::List;
    let (r, cm) = (Rect::new(0, 0, 900, 200), ControlMetrics::CLASSIC);
    cache.measure(&sv, &text, px);
    let before = cache.get(&sv, r, &cm);
    let other = TextRenderer::load(&FontConfig::default());
    assert_eq!(measured(|| cache.measure(&sv, &other, px)), 4);
    assert_eq!(measured(|| cache.measure(&sv, text.inked(), px)), 4);
    assert_eq!(
        measured(|| cache.measure(&sv, &text, px)),
        0,
        "a variant shares its renderer's widths"
    );
    let after = cache.get(&sv, r, &cm);
    assert!(!Rc::ptr_eq(&before, &after), "the layout follows the face");
    assert_eq!(measured(|| cache.measure(&sv, &text, px + 4)), 4);
    assert_eq!(
        *cache.get(&sv, r, &cm),
        layout_with(&sv, r, &cm, &name_widths(&sv, &text, px + 4))
    );
}

#[test]
fn a_view_with_another_thumbnail_size_drops_the_thumbnails_it_had() {
    let mut sv = view(2);
    sv.set_mode(Mode::Thumbnails);
    let thumb = || Some(Rc::new(square(94, Color::rgb(255, 0, 0))));
    for (mode, kept) in [
        (Mode::Tiles, true),
        (Mode::Thumbnails, true),
        (Mode::LargeThumbnails, false),
        (Mode::Details, false),
    ] {
        sv.entries[0].thumb = thumb();
        sv.set_mode(mode);
        assert_eq!(sv.entries[0].thumb.is_some(), kept, "{mode:?}");
        let largest = listing_px(mode, crate::theme::TextUnits::ONE)[3];
        assert_eq!(largest, mode.thumb_px() as i32, "{mode:?}");
    }
}

#[test]
fn large_thumbnails_are_pinned_per_interface_and_scale() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let photo = square(400, Color::rgb(90, 140, 200));
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&base.fonts);
        let mut sv = sample(Mode::LargeThumbnails, false);
        let lay = layout(&sv, Rect::new(0, 0, 700, 500), &base.controls());
        for s in [1, 2] {
            sv.entries[2].thumb = Some(fit_thumb(photo.clone(), (400, 300), 190, s).into());
            let mut c = Canvas::new(700 * s as u32, 500 * s as u32);
            let theme = base.scaled(s);
            let px = theme.fonts.size_px;
            draw(&mut c, &text, &theme.paint(), &sv, &lay, None, px);
            got.push((format!("{look:?} x{s}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("shellview/large_thumbnails", &got);
}

#[test]
fn right_and_left_go_through_all_thumbnails_row_after_row() {
    let mut sv = view(8);
    sv.mode = Mode::Thumbnails;
    let lay = layout(&sv, Rect::new(0, 0, 400, 300), &ControlMetrics::CLASSIC);
    let across = (lay.cells.iter()).filter(|c| c.y == lay.cells[0].y).count();
    assert!((2..7).contains(&across), "{across} to a row");
    sv.selection.set_only(Some(0));
    for i in 1..8 {
        assert!(step(&mut sv, IconMove::Right, &lay, Mods::default()));
        assert_eq!(sv.selection.picked(), Some(i));
    }
    assert!(!step(&mut sv, IconMove::Right, &lay, Mods::default()));
    for i in (0..7).rev() {
        assert!(step(&mut sv, IconMove::Left, &lay, Mods::default()));
        assert_eq!(sv.selection.picked(), Some(i));
    }
    assert!(!step(&mut sv, IconMove::Left, &lay, Mods::default()));
}

/// List's wheel, the bar's arrows and a sideways scroll each land on the next column's edge, as
/// wide as the names fitted it, and back.
#[test]
fn list_steps_sideways_to_column_edges() {
    let mut sv = view(12);
    sv.mode = Mode::List;
    // Two rows to a column under the bar; the 300 px view caps a column at COL_W.
    let r = Rect::new(0, 0, 300, 2 * ROW_H + LIST_TOP + 2 * FIELD_PAD + 16);
    let cm = ControlMetrics::CLASSIC;
    let names = [10, 10, 200, 10, 30, 30, 250, 10, 40, 40, 60, 60];
    let lay = layout_with(&sv, r, &cm, &names);
    assert!(lay.hscroll.is_some());
    let lead = ICON_PX + listview::NAME_GAP + LIST_COL_GAP;
    let first = lead + 10;
    let end = lay.content.0 - lay.body.width;
    let edges = [first, first + COL_W, first + COL_W + lead + 30, end];
    assert!(edges[2] < end && end < edges[2] + COL_W);
    let steps: [fn(&mut ShellView, i32, &Layout) -> bool; 4] = [
        |sv, dir, lay| wheel(sv, dir * WHEEL_ROWS, lay),
        scroll,
        hstep,
        |sv, dir, lay| scroll_across(sv, dir * WHEEL_ROWS, lay),
    ];
    for (n, step) in steps.iter().enumerate() {
        sv.left = 0;
        for edge in edges {
            let lay = layout_with(&sv, r, &cm, &names);
            assert!(step(&mut sv, 1, &lay), "step {n} moves");
            assert_eq!(sv.left, edge, "step {n} lands on a column edge");
        }
        let lay = layout_with(&sv, r, &cm, &names);
        assert!(step(&mut sv, -1, &lay));
        assert_eq!(sv.left, edges[2], "step {n} goes back an edge");
    }
}

/// A List layout built before `entries` shrank draws the remaining entries and skips the stale cells.
#[test]
fn list_draw_skips_cells_past_the_entries() {
    let (text, px) = rend();
    let mut sv = view(6);
    let r = Rect::new(0, 0, 400, 200);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    sv.entries.truncate(2);
    let mut c = Canvas::new(400, 200);
    draw(
        &mut c,
        &text,
        &classic_paint(&ColorScheme::default(), 1),
        &sv,
        &lay,
        None,
        px,
    );
}

/// List flows down a column then into the next, at the 17 px row / 196 px column pitch.
#[test]
fn list_mode_flows_column_major() {
    const EXPECTED_ROW_H: i32 = 17;
    const EXPECTED_COL_W: i32 = 196;
    let sv = view(40);
    // A body exactly 3 rows tall (17 * 3 under the top margin, plus the field's 3 px inset each side), so a fourth entry wraps to x + 196.
    let r = Rect::new(0, 0, 3000, 3 * EXPECTED_ROW_H + LIST_TOP + 2 * FIELD_PAD);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lay.cells[0].y, lay.cells[1].y - EXPECTED_ROW_H);
    assert_eq!(
        lay.cells[3].y, lay.cells[0].y,
        "the fourth wraps to a new column"
    );
    assert_eq!(lay.cells[3].x, lay.cells[0].x + EXPECTED_COL_W);
}

/// More entries than fit gets a horizontal scrollbar; a view that holds them all gets none. List never scrolls vertically.
#[test]
fn list_mode_scrolls_horizontally_only_when_it_overflows() {
    let narrow = layout(
        &view(2),
        Rect::new(0, 0, 400, 200),
        &ControlMetrics::CLASSIC,
    );
    assert!(narrow.hscroll.is_none(), "two entries fit");
    assert!(narrow.vscroll.is_none());
    let full = layout(
        &view(400),
        Rect::new(0, 0, 400, 200),
        &ControlMetrics::CLASSIC,
    );
    assert!(full.hscroll.is_some());
    assert!(full.vscroll.is_none(), "List mode never scrolls vertically");
}

/// Right steps into the next column, Down within one, and neither walks off the end.
#[test]
fn arrows_walk_the_columns() {
    let mut sv = view(6);
    let r = Rect::new(0, 0, 400, 3 * ROW_H + LIST_TOP + 2 * FIELD_PAD);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    sv.selection.set_only(Some(0));
    assert!(step(&mut sv, IconMove::Down, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(1));
    assert!(step(&mut sv, IconMove::Right, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(4));
    sv.selection.set_only(Some(5));
    assert!(!step(&mut sv, IconMove::Right, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(5), "the last column stays put");
}

/// Typing a letter jumps to the next entry starting with it, wrapping round; the same letter
/// again goes to the next.
#[test]
fn type_ahead_jumps_to_the_next_match() {
    let mut sv = ShellView {
        entries: ["alpha", "beta", "bravo", "delta", "École"]
            .iter()
            .map(|n| entry(n))
            .collect(),
        ..view(0)
    };
    sv.selection.set_only(Some(0));
    assert!(type_ahead(&mut sv, 'é'));
    assert_eq!(sv.selection.focus, Some(4));
    sv.selection.set_only(Some(0));
    sv.typed = Default::default();
    assert!(type_ahead(&mut sv, 'b'));
    assert_eq!(sv.selection.focus, Some(1));
    assert!(type_ahead(&mut sv, 'b'));
    assert_eq!(
        sv.selection.focus,
        Some(2),
        "a second press goes to the next one"
    );
    assert!(!type_ahead(&mut sv, 'z'));
    assert_eq!(
        sv.selection.focus,
        Some(2),
        "no match leaves the selection alone"
    );
}

#[test]
fn list_and_details_fade_a_cut_or_hidden_entrys_icon() {
    let red = Color::rgb(255, 0, 0);
    for mode in [Mode::List, Mode::Details] {
        let mut sv = view(3);
        sv.mode = mode;
        for e in &mut sv.entries {
            e.icon = Some(Rc::new(square(16, red)));
        }
        sv.entries[1].cut = true;
        sv.entries[2].hidden = true;
        let (c, _, _) = render(&sv, Rect::new(0, 0, 400, 120));
        let solid = (0..120)
            .flat_map(|y| (0..400).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == red.argb())
            .count();
        assert_eq!(
            solid,
            16 * 16,
            "{mode:?}: only the plain entry's icon is solid red"
        );
        let half_red = |p: u32| {
            let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
            r == 0xff && g == b && (0x60..=0xa0).contains(&g)
        };
        let faded = (0..120)
            .flat_map(|y| (0..400).map(move |x| (x, y)))
            .filter(|&(x, y)| half_red(c.get(x, y)))
            .count();
        assert_eq!(
            faded,
            2 * 16 * 16,
            "{mode:?}: the cut and hidden entries' icons draw at half strength"
        );
    }
}

#[test]
fn every_mode_agrees_a_name_with_a_control_character_or_only_spaces_is_not_cut() {
    let (text, px) = rend();
    let long = "a rather long file name for wrapping tests at large text and a few words more.txt";
    let mut sv = ShellView {
        entries: vec![entry("a\tb.txt"), entry("   "), entry(long)],
        ..Default::default()
    };
    let modes = [
        Mode::Icons,
        Mode::List,
        Mode::Details,
        Mode::Tiles,
        Mode::Thumbnails,
    ];
    for mode in modes {
        sv.mode = mode;
        let lay = layout(&sv, Rect::new(0, 0, 600, 400), &ControlMetrics::CLASSIC);
        let cut: Vec<bool> = (0..3).map(|i| name_cut(&sv, &lay, i, &text, px)).collect();
        assert_eq!(cut, [false, false, true], "{mode:?}");
    }
}

/// List and Details draw an entry's 16 px icon at 100% and its 32 px one at 200%, in a
/// column grown to 32 px with the name starting past it.
/// A selected name keeps the same gap from its icon in List as in Details: the highlight starts
/// at the icon's edge and the name's ink a gap past it, at 1x and 2x.
#[test]
fn list_and_details_keep_the_same_gap_between_icon_and_name() {
    let (text, px) = rend();
    let red = Color::rgb(255, 0, 0);
    let mut gaps = Vec::new();
    for s in [1, 2] {
        for mode in [Mode::List, Mode::Details] {
            let cs = ColorScheme::default();
            let mut sv = view(1);
            sv.mode = mode;
            sv.entries[0].name = "Hb".into();
            sv.entries[0].icon = Some(Rc::new(square((16 * s) as u32, red)));
            sv.selection.set_only(Some(0));
            let r = Rect::new(0, 0, 400, 120);
            let lay = layout(&sv, r, &Theme::default().controls());
            let mut c = Canvas::new((400 * s) as u32, (120 * s) as u32);
            draw(&mut c, &text, &classic_paint(&cs, s), &sv, &lay, None, px);
            let reds: Vec<(i32, i32)> = (0..120 * s)
                .flat_map(|y| (0..400 * s).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == red.argb())
                .collect();
            let edge = reds.iter().map(|p| p.0).max().unwrap() + 1;
            let mid = reds[0].1 + 8 * s;
            assert_eq!(
                c.get(edge, mid),
                cs.hilight.argb(),
                "{mode:?} @{s}: the highlight starts at the icon's edge"
            );
            let ink = (edge..400 * s)
                .find(|&x| {
                    (reds[0].1..reds[0].1 + 16 * s).any(|y| c.get(x, y) == cs.hilight_text.argb())
                })
                .unwrap();
            gaps.push((mode, s, ink - edge));
        }
    }
    let list: Vec<i32> = gaps
        .iter()
        .filter(|g| g.0 == Mode::List)
        .map(|g| g.2)
        .collect();
    let details: Vec<i32> = gaps
        .iter()
        .filter(|g| g.0 == Mode::Details)
        .map(|g| g.2)
        .collect();
    assert_eq!(list, details, "List keeps Details' gap: {gaps:?}");
    assert!(list[0] >= 2, "a gap of at least 2 px at 1x: {gaps:?}");
}

#[test]
fn list_and_details_icons_grow_to_32_px_at_200_percent() {
    let (text, _) = rend();
    let (red, blue) = (Color::rgb(255, 0, 0), Color::rgb(0, 0, 255));
    for mode in [Mode::List, Mode::Details] {
        for (pct, side) in [(100, 16), (200, 32)] {
            let theme = Theme::default().with_text_size(pct);
            let cs = &theme.colors;
            let mut sv = view(1);
            sv.mode = mode;
            sv.entries[0].name = "WWW".into();
            sv.entries[0].icon = Some(Rc::new(square(16, red)));
            sv.entries[0].icon32 = Some(Rc::new(square(32, blue)));
            let r = Rect::new(0, 0, 400, 120);
            let lay = layout(&sv, r, &theme.controls());
            let mut c = Canvas::new(400, 120);
            let p = Paint {
                text: theme.text,
                ..classic_paint(cs, 1)
            };
            draw(&mut c, &text, &p, &sv, &lay, None, theme.fonts.size_px);
            let ink = if side == 16 { red } else { blue };
            let at: Vec<(i32, i32)> = (0..120)
                .flat_map(|y| (0..400).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == ink.argb())
                .collect();
            let xs = at.iter().map(|p| p.0);
            let ys = at.iter().map(|p| p.1);
            let (left, right) = (xs.clone().min().unwrap(), xs.max().unwrap());
            let (top, bottom) = (ys.clone().min().unwrap(), ys.max().unwrap());
            assert_eq!(
                (right - left + 1, bottom - top + 1),
                (side, side),
                "{mode:?} {pct}%: the icon's size"
            );
            let label = (right + 1..400)
                .find(|&x| (top..=bottom).any(|y| c.get(x, y) == cs.window_text.argb()));
            assert!(
                label.is_some_and(|x| x > right),
                "{mode:?} {pct}%: the name starts past the icon, got {label:?}"
            );
        }
    }
}

/// `sv`'s entries wearing a listing's icons at text `u` and scale `s` ([`listing_px`]): `icon`
/// red at List and Details' size, `icon32` blue at Icons' grown one.
fn listing_icons(sv: &mut ShellView, u: crate::theme::TextUnits, s: i32) {
    let [list, grid, ..] = listing_px(sv.mode, u);
    for e in &mut sv.entries {
        e.icon = Some(Rc::new(square((list * s) as u32, Color::rgb(255, 0, 0))));
        e.icon32 = Some(Rc::new(square((grid * s) as u32, Color::rgb(0, 0, 255))));
    }
}

#[test]
fn list_and_details_draw_the_list_sized_icon_and_never_icons_grown_one() {
    let (text, _) = rend();
    let (red, blue) = (Color::rgb(255, 0, 0).argb(), Color::rgb(0, 0, 255).argb());
    for mode in [Mode::List, Mode::Details] {
        for pct in [100, 150, 200] {
            for s in [1, 2] {
                let theme = Theme::default().with_text_size(pct);
                let cm = theme.controls();
                let mut sv = view(1);
                sv.mode = mode;
                listing_icons(&mut sv, cm.text, s);
                let r = Rect::new(0, 0, 400, 120);
                let lay = layout(&sv, r, &cm);
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                let p = Paint {
                    text: theme.text,
                    ..classic_paint(&theme.colors, s)
                };
                draw(
                    &mut c,
                    &text,
                    &p,
                    &sv,
                    &lay,
                    None,
                    theme.fonts.size_px * s as u32,
                );
                let px = |ink: u32| c.pixels.iter().filter(|&&v| v == ink).count();
                let side = (list_icon_px(cm.text) * s) as usize;
                assert_eq!(px(blue), 0, "{mode:?} {pct}% x{s}: Icons' icon stays out");
                assert_eq!(
                    px(red),
                    side * side,
                    "{mode:?} {pct}% x{s}: a {side} px icon"
                );
            }
        }
    }
}

/// List and Details with a listing's icons at text 100 and 200, in Classic and Glass at scale 1
/// and 2: the icon fills the grown column and the name starts past it.
#[test]
fn list_and_details_icons_at_text_100_and_200_draw_their_pixels() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Glass] {
        for pct in [100, 200] {
            let mut theme = crate::interfaces::theme_for(look).with_text_size(pct);
            let text = TextRenderer::load(&theme.fonts);
            let px = theme.fonts.size_px;
            let cm = theme.controls();
            for mode in [Mode::List, Mode::Details] {
                let sv0 = sample(mode, false);
                let r = Rect::new(0, 0, 520, 260);
                for s in [1, 2] {
                    let mut sv = sv0.clone();
                    listing_icons(&mut sv, cm.text, s);
                    let lay = layout(&sv, r, &cm);
                    theme.scale = s;
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    draw(
                        &mut c,
                        &text,
                        &theme.paint(),
                        &sv,
                        &lay,
                        None,
                        px * s as u32,
                    );
                    got.push((format!("{look:?} {pct}% {mode:?} x{s}"), fnv(&c)));
                }
            }
        }
    }
    crate::pins::check("shellview/list_icons_text", &got);
}

/// The selected entry's label is filled with the hilight colour and drawn in hilight text; nothing else is.
#[test]
fn the_selected_entry_is_filled_with_the_hilight() {
    const EXPECTED_ICON_PX: i32 = 16;
    let theme = Theme::default();
    let cs = &theme.colors;
    let (text, px) = rend();
    let mut sv = view(4);
    sv.selection.set_only(Some(1));
    let r = Rect::new(0, 0, 400, 100);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let mut c = Canvas::new(400, 100);
    draw(&mut c, &text, &classic_paint(cs, 1), &sv, &lay, None, px);
    let sel = lay.cells[1];
    assert_eq!(
        c.get(sel.x + EXPECTED_ICON_PX + 2, sel.y + 2),
        cs.hilight.argb()
    );
    let other = lay.cells[0];
    assert_eq!(
        c.get(other.x + EXPECTED_ICON_PX + 2, other.y + 2),
        cs.window.argb()
    );
}

#[test]
fn a_column_scrolled_part_way_off_draws_shifted_and_clipped_to_the_body() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let (text, px) = rend();
    let mut sv = view(12);
    let red = Color::rgb(0xff, 0, 0);
    for e in &mut sv.entries {
        e.icon = Some(std::rc::Rc::new(square(16, red)));
    }
    let r = Rect::new(0, 0, 320, 80);
    let drawn = |sv: &ShellView| {
        let lay = layout(sv, r, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(320, 80);
        draw(&mut c, &text, &classic_paint(cs, 1), sv, &lay, None, px);
        (c, lay.body)
    };
    let (whole, body) = drawn(&sv);
    // 10 px puts the icon across the frame, 30 px cuts into the label.
    for left in [10, 30] {
        sv.left = left;
        let (scrolled, _) = drawn(&sv);
        for y in body.y..body.bottom() {
            for x in body.x..body.x + COL_W - left {
                assert_eq!(
                    scrolled.get(x, y),
                    whole.get(x + left, y),
                    "({x}, {y}): the first column moved {left} px left"
                );
            }
            for x in 0..body.x {
                assert_ne!(
                    scrolled.get(x, y),
                    red.argb(),
                    "({x}, {y}): no icon on the frame"
                );
            }
        }
    }
}

/// Stepping to a cell beyond the visible columns scrolls it into view.
/// `shellview::step` must follow in px, since List scrolls by column pitch, not row count.
#[test]
fn stepping_past_the_visible_columns_scrolls_to_follow() {
    let mut sv = view(6);
    // One column wide, three rows tall once the scrollbar takes its thickness: column 1 (rows 3..6) is off screen.
    let r = Rect::new(
        0,
        0,
        COL_W + 2 * FIELD_PAD,
        3 * ROW_H + LIST_TOP + ControlMetrics::CLASSIC.scroll + 2 * FIELD_PAD,
    );
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    sv.selection.set_only(Some(2)); // column 0's last row, on screen
    assert!(step(&mut sv, IconMove::Right, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(5), "column 1's last row");
    assert!(
        sv.left > 0,
        "must scroll to bring the new selection into view"
    );

    // Re-laying out at the new scroll position must put the selected cell
    // inside the body: draw skips a cell with an empty intersection.
    let lay2 = layout(&sv, r, &ControlMetrics::CLASSIC);
    let cell = lay2.cells[5];
    assert!(cell.x >= lay2.body.x, "not scrolled off the left");
    assert!(
        cell.right() <= lay2.body.right(),
        "not scrolled off the right"
    );
}

/// A label too long for its 196 px column is ellipsized, not given a wider
/// column. Checks pixel-for-pixel that `draw` renders what `text::ellipsize`
/// computes for the 180 px label width (196 column - 16 icon).
#[test]
fn an_overrunning_label_is_ellipsized_to_the_fixed_column() {
    const EXPECTED_LABEL_W: i32 = 178; // 196 px column - 16 px icon - 2 px gap
    let theme = Theme::default();
    let cs = &theme.colors;
    let (text, px) = rend();
    let mut sv = view(1);
    let long = "Software Distribution and Setup Archive";
    sv.entries[0].name = long.into();
    assert!(
        text.measure(long, false, px) > EXPECTED_LABEL_W,
        "the name must not already fit, or this test proves nothing"
    );
    let shown = text.ellipsize_name(long, EXPECTED_LABEL_W, false, px);
    assert!(shown.text.len() < long.len(), "the shown text is trimmed");
    let (start, end) = shown.text.split_once("...").expect("an ellipsis");
    assert!(
        long.starts_with(start) && long.ends_with(end) && !end.is_empty(),
        "cut in the middle, keeping the end"
    );

    let r = Rect::new(0, 0, 400, 100);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let cell = lay.cells[0];

    let mut got = Canvas::new(400, 100);
    draw(&mut got, &text, &classic_paint(cs, 1), &sv, &lay, None, px);

    let mut want = Canvas::new(400, 100);
    want.fill_rect(Rect::new(0, 0, 400, 100), cs.window);
    let label = Rect::new(cell.x + 18, cell.y, EXPECTED_LABEL_W, cell.height);
    text.pinned(shown.lang).draw(
        &mut want,
        label,
        &shown.text,
        false,
        cs.window_text,
        Align::Left,
        px,
    );

    for y in cell.y..cell.bottom() {
        for x in cell.x..cell.right() {
            assert_eq!(
                got.get(x, y),
                want.get(x, y),
                "pixel ({x},{y}) differs: draw must show exactly the ellipsized text"
            );
        }
    }
}

/// A file's size rounds up to whole KB; a folder shows none.
#[test]
fn size_text_rounds_up_to_kb() {
    assert_eq!(size_text(0), "0 KB");
    assert_eq!(size_text(1), "1 KB");
    assert_eq!(size_text(1024), "1 KB");
    assert_eq!(size_text(1025), "2 KB");
    assert_eq!(size_text(6_500), "7 KB");
    assert_eq!(size_text(150_000), "147 KB");
    assert_eq!(size_text(1_024_000), "1,000 KB");
    assert_eq!(size_text(1_234_567), "1,206 KB");
    assert_eq!(size_text(12_345_678), "12,057 KB");
    assert_eq!(size_text(1 << 40), "1,073,741,824 KB");
}

#[test]
fn a_tile_names_a_folder_alone_and_a_file_with_its_kind_and_size() {
    let e = |is_dir, link, kind: &str, size| Entry {
        is_dir,
        link,
        kind: kind.into(),
        size,
        ..Default::default()
    };
    assert!(tile_detail(&e(true, false, "File Folder", 4096)).is_empty());
    let tile = |size| tile_detail(&e(false, false, "Text Document", size));
    assert_eq!(tile(2_048), ["Text Document", "2 KB"]);
    assert_eq!(tile(6_500)[1], "7 KB");
    assert_eq!(
        tile_detail(&e(true, true, "Shortcut", 4096)),
        ["Shortcut", "4 KB"]
    );
}

#[test]
fn tiles_writes_a_pictures_dimensions_over_its_kind() {
    assert_eq!(
        image_detail((800, 600), "JPEG Image"),
        ["800 x 600", "JPEG Image"]
    );
}

/// Details lays out over listview's grid: a row is its height and the first starts below the header.
#[test]
fn details_rows_sit_under_the_header() {
    const EXPECTED_HEADER_H: i32 = 17;
    const EXPECTED_ROW_H: i32 = 17;
    let mut sv = view(4);
    sv.mode = Mode::Details;
    let lay = layout(&sv, Rect::new(0, 0, 400, 200), &ControlMetrics::CLASSIC);
    assert_eq!(lay.cells[0].height, EXPECTED_ROW_H);
    assert_eq!(lay.cells[0].y, lay.body.y + EXPECTED_HEADER_H);
    assert_eq!(lay.cells[1].y, lay.cells[0].y + EXPECTED_ROW_H);
}

/// A folder shows no size and its type is "File Folder"; a shortcut to a folder and a sized folder show their own size.
#[test]
fn a_folder_has_no_size_column() {
    let mut sv = view(0);
    sv.mode = Mode::Details;
    sv.entries = vec![
        Entry {
            name: "Docs".into(),
            is_dir: true,
            kind: "File Folder".into(),
            modified: "1/1/2003 9:00 AM".into(),
            ..Default::default()
        },
        Entry {
            name: "Docs link".into(),
            is_dir: true,
            link: true,
            size: 4,
            kind: "Shortcut".into(),
            ..Default::default()
        },
        Entry {
            name: "Old".into(),
            is_dir: true,
            size: 8_893,
            sized: true,
            ..Default::default()
        },
    ];
    use listview::Rows;
    let rows = DetailsRows(&sv.entries, &sv.fields);
    assert_eq!(rows.cell(0, 1), "", "a folder shows no size");
    assert_eq!(rows.cell(0, 2), "File Folder");
    assert_eq!(rows.cell(1, 1), "1 KB", "a shortcut to a folder is sized");
    assert_eq!(rows.cell(2, 1), "9 KB", "a sized folder shows its size");
}

/// The Recycle Bin's columns: Name 178, Original Location 180, Date Deleted
/// 120, Size 96 right-aligned, Type 120, Date Modified 120; location and date from the entry's `folder` and `deleted`.
#[test]
fn bin_columns_show_where_and_when_an_item_was_deleted() {
    let cols = bin_columns();
    let shape: Vec<(&str, i32, bool)> = cols
        .iter()
        .map(|c| (c.title.as_str(), c.width, c.right))
        .collect();
    assert_eq!(
        shape,
        [
            ("Name", 178, false),
            ("Original Location", 180, false),
            ("Date Deleted", 120, false),
            ("Size", 96, true),
            ("Type", 120, false),
            ("Date Modified", 120, false),
        ]
    );
    let entries = vec![Entry {
        name: "notes.txt".into(),
        folder: "/home/u/Desktop".into(),
        deleted: "9/14/2026 3:43 PM".into(),
        size: 4096,
        ..Default::default()
    }];
    use listview::Rows;
    let fields = bin_fields();
    assert_eq!(fields.len(), cols.len());
    let rows = DetailsRows(&entries, &fields);
    assert_eq!(rows.cell(0, 1), "/home/u/Desktop");
    assert_eq!(rows.cell(0, 2), "9/14/2026 3:43 PM");
    assert_eq!(rows.cell(0, 3), "4 KB");
}

/// Clicking a row reports its index and a column header reports that column,
#[test]
fn search_columns_show_the_folder_each_result_is_in() {
    let cols = search_columns();
    let shape: Vec<(&str, i32, bool)> = cols
        .iter()
        .map(|c| (c.title.as_str(), c.width, c.right))
        .collect();
    assert_eq!(
        shape,
        [
            ("Name", 178, false),
            ("In Folder", 180, false),
            ("Size", 94, true),
            ("Type", 118, false),
            ("Date Modified", 120, false),
        ]
    );
    let entries = vec![Entry {
        name: "notes.txt".into(),
        folder: "/home/u/Documents/2026".into(),
        size: 4096,
        ..Default::default()
    }];
    use listview::Rows;
    let fields = search_fields();
    assert_eq!(fields.len(), cols.len());
    let rows = DetailsRows(&entries, &fields);
    assert_eq!(rows.cell(0, 1), "/home/u/Documents/2026");
    assert_eq!(rows.cell(0, 2), "4 KB");
}

#[test]
fn a_folder_path_ending_in_a_slash_keeps_its_last_folder() {
    use listview::Rows;
    let at = |folder: &str| Entry {
        folder: folder.into(),
        ..Default::default()
    };
    let (entries, fields) = ([at("/home/u/Week 3/"), at("/")], search_fields());
    let rows = DetailsRows(&entries, &fields);
    assert_eq!(rows.keep(0, 1), "/Week 3/".len());
    assert_eq!(rows.keep(1, 1), 0, "the root is cut at its end");
}

/// A long In Folder path is cut in its middle, its start and last folder kept, so results from
/// two folders under one parent read apart; pinned at scale 1 and 2.
#[test]
fn a_long_in_folder_path_keeps_its_start_and_last_folder() {
    crate::pins::fonts();
    let theme = Theme::default();
    let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
    let at = |week: &str| Entry {
        name: "lecture-03.txt".into(),
        folder: format!("/home/u/Documents/explore/courses/Semester 1/{week}"),
        size: 4096,
        ..Default::default()
    };
    let sv = ShellView {
        entries: vec![at("Week 3"), at("Week 4")],
        columns: search_columns(),
        fields: search_fields(),
        mode: Mode::Details,
        ..Default::default()
    };
    use listview::Rows;
    let rows = DetailsRows(&sv.entries, &sv.fields);
    assert_eq!(rows.keep(0, 1), "/Week 3".len());
    assert_eq!(rows.keep(0, 2), 0, "a size is cut at its end");
    let folder = rows.cell(0, 1);
    let cut = text.ellipsize_keeping(&folder, rows.keep(0, 1), 168, false, px);
    assert!(
        cut.text.starts_with("/home/u/") && cut.text.ends_with(".../Week 3"),
        "{}",
        cut.text
    );
    let r = Rect::new(0, 0, 420, 60);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let mut got = Vec::new();
    for s in [1, 2] {
        let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
        let p = classic_paint(&theme.colors, s);
        draw(&mut c, &text, &p, &sv, &lay, None, px * s as u32);
        got.push((format!("@{s}"), fnv(&c)));
    }
    crate::pins::check("shellview/in_folder_middle_cut", &got);
}

/// straight off the transient `ListView`; stepping Down moves the selection as `listview::ListView::step` would.
#[test]
fn details_hit_and_step_delegate_to_listview() {
    let mut sv = view(3);
    sv.mode = Mode::Details;
    let r = Rect::new(0, 0, 400, 200);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert_eq!(
        cell_hit(&sv, &lay, lay.cells[1].x + 5, lay.cells[1].y + 5),
        Hit::Entry(1)
    );
    assert_eq!(
        cell_hit(&sv, &lay, 5, lay.body.y + 2),
        Hit::Header(0),
        "the header, not a row"
    );
    sv.selection.set_only(Some(0));
    assert!(step(&mut sv, IconMove::Down, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(1));
    assert!(
        !step(&mut sv, IconMove::Left, &lay, Mods::default()),
        "a single-column Details view has no row to Left's left"
    );
}

pub(crate) fn render(sv: &ShellView, r: Rect) -> (Canvas, Layout, Theme) {
    let (text, px) = rend();
    let theme = Theme::default();
    let lay = layout(sv, r, &ControlMetrics::CLASSIC);
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    draw(
        &mut c,
        &text,
        &classic_paint(&theme.colors, 1),
        sv,
        &lay,
        None,
        px,
    );
    (c, lay, theme)
}

pub(crate) fn iconed(n: usize, mode: Mode) -> ShellView {
    let mut sv = view(n);
    sv.mode = mode;
    for e in &mut sv.entries {
        e.icon32 = Some(std::rc::Rc::new(square(32, Color::rgb(255, 0, 0))));
        e.icon48 = Some(std::rc::Rc::new(square(48, Color::rgb(255, 0, 0))));
    }
    sv
}

/// `hit` names the cell under the pointer, the background between them, a group header as background and the scrollbar's three parts.
#[test]
fn hit_maps_cells_headers_background_and_the_scrollbar() {
    let mut sv = iconed(60, Mode::Icons);
    sv.groups = vec![Group {
        title: "Folders".into(),
        first: 0,
    }];
    let r = Rect::new(0, 0, 400, 200);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let cell = lay.cells[1];
    let (text, px) = rend();
    let icon = cell.x + cell.width / 2;
    assert_eq!(hit(&sv, &lay, icon, cell.y + 10, &text, px), Hit::Entry(1));
    assert_eq!(
        hit(&sv, &lay, cell.x + 2, cell.y + 2, &text, px),
        Hit::Background,
        "beside the icon"
    );
    assert_eq!(
        cell_hit(&sv, &lay, cell.x + 2, cell.y + 2),
        Hit::Entry(1),
        "a drop takes the whole cell"
    );
    let header = lay.headers[0];
    assert_eq!(
        cell_hit(&sv, &lay, header.x + 2, header.y + 2),
        Hit::Background,
        "a group header is not an entry"
    );
    let vb = lay.vscroll.expect("60 icons overrun a 200 px body");
    assert_eq!(
        cell_hit(&sv, &lay, vb.x + 2, vb.y + 2),
        Hit::VBar(BarHit::Back)
    );
    assert_eq!(
        cell_hit(&sv, &lay, vb.x + 2, vb.bottom() - 2),
        Hit::VBar(BarHit::Forward)
    );
    // At the top the thumb sits under the up arrow: the track's middle is a
    // page down, the thumb reports its grab, and a drag to the track's end scrolls to the last page.
    assert_eq!(
        cell_hit(&sv, &lay, vb.x + 2, vb.y + vb.height / 2),
        Hit::VBar(BarHit::PageForward)
    );
    assert_eq!(
        cell_hit(
            &sv,
            &lay,
            vb.x + 2,
            vb.y + ControlMetrics::CLASSIC.scroll + 2
        ),
        Hit::VBar(BarHit::Thumb(2))
    );
    assert!(drag_thumb(&mut sv, vb.bottom(), 2, &lay));
    assert_eq!(sv.top, (lay.content.1 - lay.body.height) as usize);
    assert_eq!(
        cell_hit(
            &sv,
            &lay,
            vb.x + 2,
            vb.y + ControlMetrics::CLASSIC.scroll + 2
        ),
        Hit::VBar(BarHit::PageBack),
        "scrolled down, the track's top is a page up"
    );
    assert!(!drag_thumb(&mut sv, vb.bottom(), 2, &lay), "already there");
    assert_eq!(cell_hit(&sv, &lay, 0, 0), Hit::Nothing, "the frame itself");
}

/// List's range is the columns its body holds once the bar has taken its
/// height off the rows: scrolled to the far end, the last entry's column ends
/// at the body's edge. A wider window shows its own far end, and an arrow steps from there.
#[test]
fn list_mode_scrolls_to_its_last_column_and_no_further() {
    let mut sv = view(60);
    sv.mode = Mode::List;
    let cm = ControlMetrics::CLASSIC;
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&sv, r, &cm);
    let hb = lay.hscroll.expect("60 names overrun 300 px");
    drag_hthumb(&mut sv, hb.right(), 2, &lay);
    let lay = layout(&sv, r, &cm);
    assert_eq!(
        lay.cells[59].right(),
        lay.body.right(),
        "the last column ends there"
    );
    assert!(!hstep(&mut sv, 1, &lay), "and no further");

    let far = sv.left;
    let wide = layout(&sv, Rect::new(0, 0, 1000, 100), &cm);
    assert!(wide.hscroll.is_some());
    let end = wide.content.0 - wide.body.width;
    assert!(end < far);
    assert_eq!(wide.cells[59].right(), wide.body.right());
    assert!(!hstep(&mut sv, 1, &wide), "already at the far end");
    assert!(hstep(&mut sv, -1, &wide));
    assert_eq!(
        sv.left,
        (end - 1) / COL_W * COL_W,
        "back to the column edge before"
    );
}

/// In List the wheel scrolls sideways a column a notch, clamped.
#[test]
fn the_wheel_steps_list_mode_a_column_a_notch() {
    let mut sv = view(60);
    sv.mode = Mode::List;
    let lay = layout(&sv, Rect::new(0, 0, 300, 100), &ControlMetrics::CLASSIC);
    assert!(!wheel(&mut sv, -WHEEL_ROWS, &lay), "already at the left");
    assert!(wheel(&mut sv, WHEEL_ROWS, &lay));
    assert_eq!(sv.left, COL_W);
    assert!(wheel(&mut sv, 2 * WHEEL_ROWS, &lay));
    assert_eq!(sv.left, 3 * COL_W);
    assert!(!wheel(&mut sv, -1, &lay), "a part of a notch waits");
    assert!(!wheel(&mut sv, 0, &lay), "0 rows keep it");
    assert!(!scroll(&mut sv, 0, &lay), "and so does a clamp");
    assert!(!scroll_across(&mut sv, -1, &lay), "sideways counts apart");
    assert!(!wheel(&mut sv, -1, &lay));
    assert!(wheel(&mut sv, -1, &lay));
    assert_eq!(sv.left, 2 * COL_W);
    assert_eq!(sv.top, 0, "nothing scrolls down");
}

#[test]
fn a_notch_moves_an_icon_view_by_one_row_of_cells() {
    // The file dialog's list is this high.
    let r = Rect::new(0, 0, 500, 348);
    for mode in ICON_MODES {
        let mut sv = iconed(200, mode);
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let row = lay.cells.iter().find(|c| c.y > lay.cells[0].y).unwrap();
        let pitch = (row.y - lay.cells[0].y) as usize;
        let shown = |lay: &Layout| -> Vec<usize> {
            let on = |i: &usize| !lay.cells[*i].intersect(&lay.body).is_empty();
            (0..lay.cells.len()).filter(on).collect()
        };
        let before = shown(&lay);
        assert!(wheel(&mut sv, WHEEL_ROWS, &lay));
        assert_eq!(sv.top, pitch, "{mode:?}");
        let after = shown(&layout(&sv, r, &ControlMetrics::CLASSIC));
        assert!(before.iter().any(|i| after.contains(i)), "{mode:?}");
        assert!(wheel(&mut sv, -WHEEL_ROWS, &lay));
        assert_eq!(sv.top, 0, "{mode:?}");
        for _ in 0..WHEEL_ROWS {
            wheel(&mut sv, 1, &lay);
        }
        assert!(
            sv.top.abs_diff(pitch) <= 2,
            "{mode:?}: {} of {pitch}",
            sv.top
        );
    }
}

#[test]
fn the_wheel_scrolls_details_by_its_rows_and_list_by_a_column_a_notch() {
    let mut sv = view(60);
    let r = Rect::new(0, 0, 300, 100);
    sv.mode = Mode::Details;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(wheel(&mut sv, 2, &lay));
    assert_eq!(sv.top, 2);
    sv.mode = Mode::List;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(wheel(&mut sv, WHEEL_ROWS, &lay));
    assert_eq!(sv.left, COL_W);
}

#[test]
fn a_sideways_scroll_steps_list_a_column_a_notch_and_details_by_column_px() {
    let mut sv = view(60);
    sv.mode = Mode::List;
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(scroll_across(&mut sv, WHEEL_ROWS, &lay));
    assert_eq!(sv.left, COL_W, "a notch right is a column");
    sv.mode = Mode::Details;
    sv.left = 0;
    sv.columns[0].width = 400;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(scroll_across(&mut sv, 2, &lay));
    assert_eq!(sv.left, 2 * COLUMN_PX);
    assert!(scroll_across(&mut sv, -9, &lay));
    assert_eq!(sv.left, 0, "held at the left");
    sv.mode = Mode::Icons;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(
        !scroll_across(&mut sv, 3, &lay),
        "the icon modes never scroll sideways"
    );
}

/// List's bar: the arrows step a column, the track pages, the thumb reports
/// its grab and a drag to the track's end lands on the last page; Details' bar does the same through its `listview`.
#[test]
fn the_horizontal_bar_steps_pages_and_drags() {
    let mut sv = view(60);
    sv.mode = Mode::List;
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let hb = lay.hscroll.expect("60 names overrun 300 px");
    let max = lay.content.0 - lay.body.width;
    assert!(max > 0);
    assert_eq!(
        cell_hit(&sv, &lay, hb.x + 2, hb.y + 2),
        Hit::HBar(BarHit::Back)
    );
    assert_eq!(
        cell_hit(&sv, &lay, hb.right() - 2, hb.y + 2),
        Hit::HBar(BarHit::Forward)
    );
    assert_eq!(
        cell_hit(
            &sv,
            &lay,
            hb.x + ControlMetrics::CLASSIC.scroll + 2,
            hb.y + 2
        ),
        Hit::HBar(BarHit::Thumb(2))
    );
    assert_eq!(
        cell_hit(
            &sv,
            &lay,
            hb.right() - ControlMetrics::CLASSIC.scroll - 2,
            hb.y + 2
        ),
        Hit::HBar(BarHit::PageForward)
    );
    assert!(hstep(&mut sv, 1, &lay));
    assert_eq!(sv.left, COL_W);
    assert!(hpage(&mut sv, 1, &lay));
    assert_eq!(sv.left, COL_W + lay.body.width);
    assert!(drag_hthumb(&mut sv, hb.right(), 2, &lay));
    assert_eq!(sv.left, max, "the last page");
    assert!(!hstep(&mut sv, 1, &lay), "clamped");
    assert_eq!(
        cell_hit(
            &sv,
            &lay,
            hb.x + ControlMetrics::CLASSIC.scroll + 2,
            hb.y + 2
        ),
        Hit::HBar(BarHit::PageBack)
    );
    assert!(hpage(&mut sv, -99, &lay));
    assert_eq!(sv.left, 0);

    sv.mode = Mode::Details;
    sv.columns[0].width = 400;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let hb = lay.hscroll.expect("a 400 px column overruns 300 px");
    assert_eq!(
        cell_hit(
            &sv,
            &lay,
            hb.x + ControlMetrics::CLASSIC.scroll + 2,
            hb.y + 2
        ),
        Hit::HBar(BarHit::Thumb(2))
    );
    assert!(drag_hthumb(&mut sv, hb.right(), 2, &lay));
    assert!(sv.left > 0, "Details scrolled through its listview");
    assert!(hpage(&mut sv, -99, &lay));
    assert_eq!(sv.left, 0);
}

/// Details' widths are 100% px: at 200% every column, its divider and the
/// scrolled width are twice as wide, and at 100% they draw as saved.
#[test]
fn details_columns_draw_grown_by_the_text_size() {
    let mut sv = view(3);
    sv.mode = Mode::Details;
    let r = Rect::new(0, 0, 400, 200);
    let saved: i32 = sv.columns.iter().map(|c| c.width).sum();
    for (pct, k) in [(100, 1), (200, 2)] {
        let cm = crate::theme::Theme::default()
            .with_text_size(pct)
            .controls();
        let lay = layout(&sv, r, &cm);
        assert_eq!(lay.content.0, k * saved, "{pct}%: the columns' width");
        let edge = FIELD_PAD + k * 178;
        assert_eq!(
            cell_hit(&sv, &lay, edge, FIELD_PAD + 2),
            Hit::Divider(0),
            "{pct}%"
        );
        assert_eq!(Hit::Divider(0).shape(), Shape::ColResize);
        assert_eq!(Hit::Header(0).shape(), Shape::Default);
    }
    assert_eq!(sv.columns[0].width, 178, "laying out keeps the saved width");
}

/// A divider dragged 40 px at 200% widens its column by 20 100% px; the same drag at 100% by 40.
#[test]
fn a_divider_drag_saves_its_width_at_100_percent() {
    let mut sv = view(3);
    let big = crate::theme::Theme::default()
        .with_text_size(200)
        .controls()
        .text;
    assert!(resize_column(&mut sv, 2, 118, 40, big));
    assert_eq!(sv.columns[2].width, 138);
    assert!(
        !resize_column(&mut sv, 2, 118, 41, big),
        "the edge stays at or left of the pointer"
    );
    assert!(resize_column(&mut sv, 2, 138, 40, TextUnits::ONE));
    assert_eq!(sv.columns[2].width, 178);
    assert!(resize_column(&mut sv, 2, 178, -400, big));
    assert_eq!(sv.columns[2].width, listview::MIN_COL_W);
    assert!(!resize_column(&mut sv, 9, 100, 40, big), "no such column");
}

/// Details re-lays its list out at the sizes its layout was built with: at
/// 17 px the up arrow's last row, 16 px down the bar, is still the arrow, not the thumb.
#[test]
fn details_hits_a_17_px_bar_at_17_px() {
    let mut sv = view(40);
    sv.mode = Mode::Details;
    let cm = ControlMetrics {
        scroll: 17,
        ..ControlMetrics::CLASSIC
    };
    let lay = layout(&sv, Rect::new(0, 0, 300, 100), &cm);
    let vb = lay.vscroll.expect("40 rows overrun the body");
    assert_eq!(vb.width, 17);
    assert_eq!(
        cell_hit(&sv, &lay, vb.x + 2, vb.y + 16),
        Hit::VBar(BarHit::Back)
    );
    assert_eq!(
        cell_hit(&sv, &lay, vb.x + 2, vb.y + 17),
        Hit::VBar(BarHit::Thumb(0))
    );
}

/// The List rename box is one row tall at every scale: 34 px at scale 2, its bottom border on the box's last row.
#[test]
fn list_rename_box_is_a_row_tall_at_scale_2() {
    let (text, px) = rend();
    let theme = Theme::default();
    let cs = &theme.colors;
    let mut sv = view(3);
    sv.edit = Some((0, TextEdit::new("item0", true)));
    let r = Rect::new(0, 0, 300, 100);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let mut c = Canvas::new(600, 200);
    draw(&mut c, &text, &classic_paint(cs, 2), &sv, &lay, None, px);
    let label = label_rect(&sv, &lay, 0, &text, px).scaled(2);
    let (bx, by) = (label.x - listview::EDIT_BACK * 2, label.y - 2);
    assert_eq!(
        c.get(bx, by + 33),
        cs.window_frame.argb(),
        "border at row 33"
    );
    assert_ne!(c.get(bx, by + 34), cs.window_frame.argb(), "34 px tall");
}

#[test]
fn a_press_in_the_rename_box_finds_the_byte_under_it_in_every_mode() {
    let (text, px) = rend();
    for mode in [
        Mode::List,
        Mode::Details,
        Mode::Icons,
        Mode::Tiles,
        Mode::Thumbnails,
    ] {
        let mut sv = view(3);
        sv.mode = mode;
        sv.edit = Some((1, TextEdit::new("item1", true)));
        let lay = layout(&sv, Rect::new(0, 0, 400, 300), &ControlMetrics::CLASSIC);
        let (start, y) = match mode {
            Mode::Icons => {
                let cell = lay.cells[1];
                let el = iconview::edit_layout_at(
                    1,
                    1,
                    px,
                    lay.controls.text,
                    &text,
                    &sv.edit.as_ref().unwrap().1,
                    shellgrid::icons_cell(cell, lay.controls.text),
                );
                (cell.x + el.lines[0].x, cell.y + el.lines[0].y + 2)
            }
            Mode::Details => {
                let b = label_rect(&sv, &lay, 1, &text, px);
                (b.x + listview::EDIT_PAD_L, b.y + b.height / 2)
            }
            Mode::Thumbnails | Mode::Tiles => {
                let ed = &sv.edit.as_ref().unwrap().1;
                let el = super::rename::grid_box(&sv, &lay, 1, ed, &text, px).unwrap();
                (el.lines[0].x, el.lines[0].y + 2)
            }
            _ => {
                let l = label_rect(&sv, &lay, 1, &text, px);
                (
                    l.x - listview::EDIT_BACK + listview::EDIT_PAD_L,
                    l.y + l.height / 2,
                )
            }
        };
        let at = |x| edit_index_at(&sv, &lay, x, y, &text, px);
        assert_eq!(at(start), Some(0), "{mode:?}: the text's left edge");
        let it = text.measure("it", false, px);
        assert_eq!(at(start + it), Some(2), "{mode:?}: after \"it\"");
        assert_eq!(at(start + 200), Some(5), "{mode:?}: past the end");
        let off = |x, y| edit_index_at(&sv, &lay, x, y, &text, px);
        assert_eq!(
            off(start - 40, y - 60),
            Some(0),
            "{mode:?}: dragged above and left"
        );
        assert_eq!(
            off(start + 200, y + 60),
            Some(5),
            "{mode:?}: dragged below and right"
        );
    }
    assert_eq!(
        edit_index_at(
            &view(3),
            &layout(
                &view(3),
                Rect::new(0, 0, 400, 300),
                &ControlMetrics::CLASSIC
            ),
            0,
            0,
            &text,
            px
        ),
        None
    );
}

#[test]
fn the_rename_field_is_the_whole_box_in_every_mode() {
    let (text, px) = rend();
    let theme = Theme::default();
    for mode in [
        Mode::List,
        Mode::Details,
        Mode::Thumbnails,
        Mode::Tiles,
        Mode::Icons,
    ] {
        let mut sv = view(3);
        sv.mode = mode;
        sv.edit = Some((1, TextEdit::new("item1", true)));
        let lay = layout(&sv, Rect::new(0, 0, 400, 300), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(400, 300);
        draw(
            &mut c,
            &text,
            &classic_paint(&theme.colors, 1),
            &sv,
            &lay,
            None,
            px,
        );
        let spot = c.take_spot().expect("the rename box reports its field");
        let b = rename_rect(&sv, &lay, 1, &text, px).expect("entry 1 renames");
        assert_eq!(spot.field, b, "{mode:?}");
        assert_eq!(
            c.get(b.x, b.y + b.height / 2),
            theme.colors.window_frame.argb(),
            "{mode:?}: the box's left border"
        );
    }
}

#[test]
fn a_rename_box_growing_with_its_text_stays_one_field_for_the_input_method() {
    use crate::imeclient::{ImeClient, Request};
    use crate::textedit::Preedit;
    let (text, px) = rend();
    let theme = Theme::default();
    for mode in [
        Mode::List,
        Mode::Details,
        Mode::LargeThumbnails,
        Mode::Thumbnails,
        Mode::Tiles,
        Mode::Icons,
    ] {
        let drawn = |i: usize, name: &str, composed: &str| {
            let mut sv = view(3);
            sv.mode = mode;
            sv.edit = Some((i, TextEdit::new(name, false)));
            let lay = layout(&sv, Rect::new(0, 0, 800, 600), &ControlMetrics::CLASSIC);
            let mut c = Canvas::new(800, 600);
            let at = composed.len() as i32;
            c.set_preedit(Preedit::new(composed.into(), at, at));
            let p = classic_paint(&theme.colors, 1);
            draw(&mut c, &text, &p, &sv, &lay, None, px);
            c.take_spot().expect("the rename box reports its field")
        };
        let mut ime = ImeClient::default();
        assert_eq!(ime.sync(Some(drawn(1, "item1", "")))[0], Request::Enable);
        let mut fields = std::collections::HashSet::new();
        for (name, composed) in [
            ("item1", "n"),
            ("item1", "nihao wo men qu"),
            ("item1\u{4f60}\u{597d}", "zhong guo ren min"),
            ("item1\u{c9}\u{c2} a name that takes lines", ""),
        ] {
            let spot = drawn(1, name, composed);
            fields.insert((spot.field.x, spot.field.width, spot.field.height));
            let sent = ime.sync(Some(spot));
            assert!(
                !sent.contains(&Request::Disable) && !sent.contains(&Request::Enable),
                "{mode:?}: {name:?} composing {composed:?} sent {sent:?}"
            );
        }
        assert!(fields.len() > 1, "{mode:?}: the box grew");
        let next = ime.sync(Some(drawn(2, "item2", "")));
        assert_eq!(
            next[..3],
            [Request::Disable, Request::Commit, Request::Enable],
            "{mode:?}: the next entry's box is another field"
        );
    }
}

#[test]
fn a_thumbnail_or_tile_rename_box_wraps_a_long_name_inside_its_cell() {
    let (text, px) = rend();
    let name = "New Text Document with a name too long for one line.txt";
    for mode in [Mode::Thumbnails, Mode::Tiles] {
        let mut sv = view(3);
        sv.mode = mode;
        sv.edit = Some((1, TextEdit::new(name, true)));
        let lay = layout(&sv, Rect::new(0, 0, 600, 300), &ControlMetrics::CLASSIC);
        let ed = &sv.edit.as_ref().unwrap().1;
        let el = super::rename::grid_box(&sv, &lay, 1, ed, &text, px).unwrap();
        assert!(el.lines.len() > 1, "{mode:?}: the name wraps");
        let (b, cell) = (el.rect, lay.cells[1]);
        assert!(
            b.x >= cell.x && b.right() <= cell.right(),
            "{mode:?}: box {b:?} stays in cell {cell:?}"
        );
        let label = label_rect(&sv, &lay, 1, &text, px);
        assert_eq!(
            el.lines[0].y, label.y,
            "{mode:?}: on the label's first line"
        );
    }
}

#[test]
fn a_thumbnail_or_tile_rename_box_draws_its_pixels() {
    crate::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let mut got = Vec::new();
    for mode in [Mode::Thumbnails, Mode::Tiles] {
        let mut sv = view(3);
        sv.mode = mode;
        sv.entries[1].name = "New Text Document with a long name.txt".into();
        sv.selection.set_only(Some(1));
        let name = sv.entries[1].name.clone();
        sv.edit = Some((1, TextEdit::new(&name, true)));
        let r = Rect::new(0, 0, 500, 200);
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        for s in [1, 2] {
            let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
            let p = classic_paint(&theme.colors, s);
            draw(&mut c, &text, &p, &sv, &lay, None, px * s as u32);
            got.push((format!("{mode:?} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("shellview/rename_box", &got);
}

#[test]
fn an_icons_rename_box_of_three_lines_or_more_stays_over_the_icon_under_it() {
    crate::pins::fonts();
    let (c, lay, theme) = {
        let mut sv = view(4);
        sv.mode = Mode::Icons;
        sv.edit = Some((0, TextEdit::new("New Compressed (zipped) Folder", true)));
        let (c, lay, theme) = render(&sv, Rect::new(0, 0, 170, 240));
        let (text, px) = rend();
        let b = rename_rect(&sv, &lay, 0, &text, px).unwrap();
        assert!(
            b.bottom() > lay.cells[2].y,
            "the box runs into the row under it"
        );
        (c, b, theme)
    };
    let x = lay.x + lay.width / 2;
    assert_eq!(
        c.get(x, lay.bottom() - 1),
        theme.colors.window_text.argb(),
        "the border under its last line"
    );
}

/// Renaming in Details is the transient `ListView`'s own box, placed by `listview::ListView::edit_rect`.
#[test]
fn renaming_in_details_delegates_to_listview() {
    let mut sv = view(3);
    sv.mode = Mode::Details;
    sv.edit = Some((1, TextEdit::new("item1", true)));
    let (c, lay, theme) = render(&sv, Rect::new(0, 0, 400, 200));
    let cs = &theme.colors;
    let (text, px) = rend();
    let b = label_rect(&sv, &lay, 1, &text, px);
    assert_eq!(
        c.get(b.x, b.y + 2),
        cs.window_frame.argb(),
        "the rename box's left border"
    );
    assert_eq!(c.get(b.x + 1, b.y + 2), cs.window.argb(), "white inside");
}

const ICON_MODES: [Mode; 4] = [
    Mode::Icons,
    Mode::Tiles,
    Mode::Thumbnails,
    Mode::LargeThumbnails,
];

/// `iconed` entries of short names in `mode`, laid out at `pct` % text, and the font px there.
fn short_named(n: usize, mode: Mode, pct: u32) -> (ShellView, Layout, u32) {
    let mut sv = iconed(n, mode);
    for (i, e) in sv.entries.iter_mut().enumerate() {
        e.name = format!("{i}");
    }
    let theme = Theme::default().with_text_size(pct);
    let lay = layout(&sv, Rect::new(0, 0, 1400, 900), &theme.controls());
    (sv, lay, theme.fonts.size_px)
}

#[test]
fn an_icon_view_entry_is_hit_on_its_picture_and_name_only() {
    let (text, _) = rend();
    for (mode, pct) in ICON_MODES.into_iter().flat_map(|m| [(m, 100), (m, 200)]) {
        let (sv, lay, px) = short_named(3, mode, pct);
        let (cell, label) = (lay.cells[1], label_rect(&sv, &lay, 1, &text, px));
        let at = |x, y| hit(&sv, &lay, x, y, &text, px);
        let what = format!("{mode:?} at {pct}%");
        let middle = (label.x + label.width / 2, label.y + label.height / 2);
        assert_eq!(at(middle.0, middle.1), Hit::Entry(1), "{what}: the name");
        let icon_x = match mode {
            Mode::Tiles => cell.x + 20,
            _ => cell.x + cell.width / 2,
        };
        let top = match mode {
            Mode::Tiles => middle.1,
            _ => cell.y + 12,
        };
        for y in top..label.y.max(top + 1) {
            assert_eq!(at(icon_x, y), Hit::Entry(1), "{what}: the picture, {y}");
        }
        for (x, y) in [
            (label.right() + 2, middle.1),
            (cell.right() - 1, cell.y),
            (cell.x + cell.width / 2, cell.bottom() - 1),
        ] {
            assert_eq!(at(x, y), Hit::Background, "{what}: blank at {x}, {y}");
            assert_eq!(cell_hit(&sv, &lay, x, y), Hit::Entry(1), "{what}");
        }
    }
}

#[test]
fn a_band_takes_an_icon_view_entry_by_its_picture_or_name_not_its_cell() {
    let (text, _) = rend();
    for mode in ICON_MODES {
        let (mut sv, lay, px) = short_named(3, mode, 100);
        let (cell, label) = (lay.cells[1], label_rect(&sv, &lay, 1, &text, px));
        let from = (cell.right() - 1, cell.bottom() - 1);
        let mut m = MarqueeDrag::press(&sv, &lay, from, false);
        assert!(m.motion(&mut sv, &lay, (label.right() + 1, label.y), &text, px));
        assert!(sv.marquee.is_some());
        assert!(sv.selection.is_empty(), "{mode:?}: over blank space");
        m.motion(&mut sv, &lay, (label.right() - 2, label.y), &text, px);
        assert_eq!(sv.selection.single(), Some(1), "{mode:?}: over the name");
    }
}

#[test]
fn the_middle_of_an_entrys_published_bounds_hits_it() {
    let (text, _) = rend();
    for (mode, pct) in ICON_MODES.into_iter().flat_map(|m| [(m, 100), (m, 200)]) {
        let (mut sv, lay, px) = short_named(3, mode, pct);
        sv.entries[1].id = 1;
        let mut tree = crate::access::Tree::window("w", (1400, 900));
        let root = crate::access::ROOT;
        access(&sv, &lay, &text, px, &mut tree, root, "v", "Folder");
        let (_, node) = (tree.nodes())
            .find(|(_, n)| n.label() == Some("1"))
            .expect("the entry");
        let b = node.bounds().expect("its bounds");
        let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
        assert_eq!(
            hit(&sv, &lay, x as i32, y as i32, &text, px),
            Hit::Entry(1),
            "{mode:?} at {pct}%"
        );
    }
}

/// An entry is named by its icon and label.
#[test]
fn a_name_hit_needs_the_icon_or_the_label() {
    let (text, px) = rend();
    let r = Rect::new(0, 0, 500, 200);
    for mode in [Mode::List, Mode::Details] {
        let mut sv = view(3);
        sv.mode = mode;
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let label = label_rect(&sv, &lay, 1, &text, px);
        let y = label.y + label.height / 2;
        // Past the name but still on the entry: the end of a List cell, the Size column of a Details row.
        let past = match mode {
            Mode::List => lay.cells[1].right() - 1,
            _ => label.right() + 80,
        };
        assert!(past >= label.right());
        assert_eq!(cell_hit(&sv, &lay, past, y), Hit::Entry(1), "{mode:?}");
        assert_eq!(name_hit(&sv, &lay, label.x + 2, y, &text, px), Some(1));
        assert_eq!(name_hit(&sv, &lay, label.x - 8, y, &text, px), Some(1));
        assert_eq!(
            name_hit(&sv, &lay, past, y, &text, px),
            None,
            "{mode:?}: past the name"
        );
    }
    // A long name cut short in a narrow Name column names nothing past the column.
    let mut sv = view(3);
    sv.mode = Mode::Details;
    sv.entries[1].name = "a name far longer than its column".into();
    sv.columns[0].width = 80;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let label = label_rect(&sv, &lay, 1, &text, px);
    let y = label.y + label.height / 2;
    let size = lay.body.x + 80 + 10;
    assert_eq!(cell_hit(&sv, &lay, size, y), Hit::Entry(1));
    assert_eq!(
        name_hit(&sv, &lay, size, y, &text, px),
        None,
        "the Size cell"
    );
    assert_eq!(name_hit(&sv, &lay, label.x + 2, y, &text, px), Some(1));

    let mut sv = view(3);
    sv.mode = Mode::Icons;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let cell = lay.cells[1];
    let icon = cell.x + cell.width / 2;
    assert_eq!(name_hit(&sv, &lay, icon, cell.y + 10, &text, px), Some(1));
    assert_eq!(name_hit(&sv, &lay, cell.x + 1, cell.y + 1, &text, px), None);
}

/// `scroll` moves by a cell's height in the icon modes and whole rows in
/// Details; `ensure_visible` brings a cell below the body back into it.
#[test]
fn scrolling_moves_by_a_cell_and_ensure_visible_follows() {
    let mut sv = iconed(60, Mode::Icons);
    let r = Rect::new(0, 0, 400, 200);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(scroll(&mut sv, 1, &lay));
    assert_eq!(sv.top, ICON_CELL.1 as usize, "one cell down");
    sv.top = 0;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let last = sv.entries.len() - 1;
    assert!(
        lay.cells[last].bottom() > lay.body.bottom(),
        "the last cell starts off screen"
    );
    ensure_visible(&mut sv, last, &lay);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(lay.cells[last].bottom() <= lay.body.bottom());
    assert!(lay.cells[last].y >= lay.body.y);
}

#[test]
fn a_reader_scrolls_the_focused_entry_back_in_without_moving_the_pick_in_every_mode() {
    use crate::access::{Published, ROOT, Tree};
    let (text, px) = rend();
    let r = Rect::new(0, 0, 300, 120);
    for mode in [Mode::List, Mode::Details, Mode::Icons, Mode::Tiles] {
        let mut sv = iconed(200, mode);
        sv.selection.set_only(Some(0));
        let last = sv.entries.len() - 1;
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("", (300, 120));
        access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
        let first = tree.find(Role::ListBoxOption, &sv.entries[0].name).unwrap();
        assert_eq!(
            tree.find(Role::ListBoxOption, &sv.entries[last].name),
            None,
            "{mode:?}: an unfocused entry out of view is not published"
        );
        let mut p = Published::default();
        p.update(tree);
        assert_eq!(p.reveal(first), None, "{mode:?}: the first entry shows");
        assert!(reveal(&mut sv, last, &lay), "{mode:?}");
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("", (300, 120));
        access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
        let end = tree
            .find(Role::ListBoxOption, &sv.entries[last].name)
            .unwrap();
        let first = tree.find(Role::ListBoxOption, &sv.entries[0].name).unwrap();
        let mut p = Published::default();
        p.update(tree);
        assert_eq!(p.reveal(end), None, "{mode:?}: the last entry shows");
        assert_eq!(
            p.reveal(first).map(|r| r.row),
            Some(0),
            "{mode:?}: the focused first entry is out, counted by its index"
        );
        assert!(reveal(&mut sv, 0, &lay), "{mode:?}");
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("", (300, 120));
        access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
        let first = tree.find(Role::ListBoxOption, &sv.entries[0].name).unwrap();
        let mut p = Published::default();
        p.update(tree);
        assert_eq!(
            p.reveal(first),
            None,
            "{mode:?}: the first entry shows again"
        );
        assert_eq!(sv.selection.focus, Some(0), "{mode:?}: the pick stays");
    }
}

#[test]
fn a_folder_of_5000_publishes_the_entries_in_view_and_the_focused_one_in_every_mode() {
    use crate::access::{ROOT, Tree};
    let (text, px) = rend();
    let r = Rect::new(0, 0, 300, 120);
    let count = 5000;
    for mode in [
        Mode::List,
        Mode::Details,
        Mode::Icons,
        Mode::Tiles,
        Mode::Thumbnails,
    ] {
        let mut sv = iconed(count, mode);
        sv.selection.set_only(Some(4000));
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let area = cells_area(&sv, &lay);
        let in_view = lay.cells.iter().filter(|c| c.intersects(area)).count();
        assert!(
            (1..100).contains(&in_view),
            "{mode:?}: a screenful of entries, got {in_view}"
        );
        let mut tree = Tree::window("", (300, 120));
        let focus = access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
        let list = tree.find(Role::ListBox, "Folder").unwrap();
        let options: Vec<_> = tree
            .get(list)
            .unwrap()
            .children()
            .iter()
            .map(|&c| tree.get(c).unwrap())
            .filter(|n| n.role() == Role::ListBoxOption)
            .collect();
        assert_eq!(
            options.len(),
            in_view + 1,
            "{mode:?}: the entries in view and the focused one"
        );
        let first = options[0];
        assert_eq!(
            (first.label(), first.position_in_set(), first.size_of_set()),
            (Some(sv.entries[0].name.as_str()), Some(0), None),
            "{mode:?}: the first entry is at 0, the list holds the size"
        );
        assert_eq!(tree.get(list).unwrap().size_of_set(), Some(count));
        let first_id = tree.get(list).unwrap().children()[0];
        assert_eq!(
            crate::access::heard_place(&tree, first_id),
            (Some(1), Some(count)),
            "{mode:?}: a reader hears the first of {count}"
        );
        let focused = options[in_view];
        assert_eq!(
            (focused.label(), focused.position_in_set()),
            (Some(sv.entries[4000].name.as_str()), Some(4000)),
            "{mode:?}"
        );
        assert_eq!(
            tree.get(focus).unwrap().label(),
            focused.label(),
            "{mode:?}"
        );
    }
}

/// Writes target/shellview-preview.png: the five modes stacked, the last grouped, for a visual check.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_shellview() {
    let (text, px) = rend();
    let theme = Theme::default();
    let (w, h) = (700, 240);
    let views = [
        sample(Mode::List, false),
        sample(Mode::Details, false),
        sample(Mode::Icons, false),
        sample(Mode::Tiles, false),
        sample(Mode::Thumbnails, false),
        sample(Mode::Tiles, true),
    ];
    let mut c = Canvas::new(w as u32, (h * views.len() as i32) as u32);
    c.fill_rect(
        Rect::new(0, 0, w, h * views.len() as i32),
        theme.colors.button_face,
    );
    for (i, sv) in views.iter().enumerate() {
        let r = Rect::new(8, 8 + i as i32 * h, w - 16, h - 16);
        let lay = layout(sv, r, &ControlMetrics::CLASSIC);
        draw(
            &mut c,
            &text,
            &classic_paint(&theme.colors, 1),
            sv,
            &lay,
            None,
            px,
        );
    }
    crate::raster::write_preview(&c, "shellview-preview.png");
}

/// Details hands the lit bar part to the list it draws through: a Blue Details view lights its hot arrow, and `Hit::bar` names it.
#[test]
fn a_blue_details_view_lights_its_bar_part() {
    use crate::classic::widgets::{Axis, ScrollHit};
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let cm = theme.look.controls_at_100();
    let (text, px) = rend();
    let mut sv = view(80);
    sv.mode = Mode::Details;
    let r = Rect::new(0, 0, 300, 160);
    let lay = layout(&sv, r, &cm);
    let lv = details_listview(&sv);
    let sb = listview::layout(&lv, r, &cm)
        .scrollbar
        .expect("80 rows overflow");
    let up = cell_hit(&sv, &lay, sb.x + 8, sb.y + 2).bar();
    assert_eq!(up, Some((Axis::Vertical, ScrollHit::Back)));
    sv.bars.motion(up);
    let mut c = Canvas::new(300, 160);
    draw(&mut c, &text, &theme.paint(), &sv, &lay, sv.bars.lit(), px);
    assert_eq!(
        c.get(sb.x + 8, sb.y + 2),
        crate::look::styled::fixture::blue_pixel(
            crate::style::Part::ScrollArrowUp,
            crate::style::State::Hot,
            8,
            2
        ),
        "the hot up arrow"
    );
}

/// Silver's icon and List modes take its list line, as its Details view does, not its edit line.
#[test]
fn silvers_view_takes_its_list_line_in_every_mode() {
    let theme = crate::interfaces::blue_theme(crate::blue::Variant::Silver);
    let cm = theme.look.controls_at_100();
    let silver = crate::blue::Variant::Silver.scheme();
    let list = silver.list_border.as_ref().unwrap().normal.rim.argb();
    let (text, px) = rend();
    let r = Rect::new(0, 0, 300, 160);
    for mode in [Mode::Icons, Mode::Tiles, Mode::List] {
        let mut sv = view(3);
        sv.mode = mode;
        let lay = layout(&sv, r, &cm);
        let mut c = Canvas::new(300, 160);
        draw(&mut c, &text, &theme.paint(), &sv, &lay, None, px);
        let f = lay.frame;
        for (x, y) in [(f.x + 40, f.y), (f.x, f.y + 40), (f.right() - 1, f.y + 40)] {
            assert_eq!(c.get(x, y), list, "{mode:?} ({x}, {y})");
        }
    }
}

/// Type sorts case-insensitively and Date Modified by time, not text;
/// ascending keeps folders first, descending reverses it all. A view without a sort keeps the host's order.
#[test]
fn sort_orders_by_type_and_by_date() {
    let e = |name: &str, is_dir: bool, kind: &str, mtime: i64| Entry {
        name: name.into(),
        is_dir,
        kind: kind.into(),
        modified: format!("{mtime}"),
        mtime: Some(mtime),
        ..Default::default()
    };
    let mut sv = ShellView {
        entries: vec![
            e("notes", false, "text Document", 30),
            e("pics", true, "Folder", 10),
            e("a.jpg", false, "JPEG Image", 200),
            e("docs", true, "File Folder", 900),
        ],
        ..Default::default()
    };
    let names =
        |sv: &ShellView| -> Vec<String> { sv.entries.iter().map(|e| e.name.clone()).collect() };
    sort(&mut sv);
    assert_eq!(names(&sv), ["notes", "pics", "a.jpg", "docs"], "no sort");
    sv.sort = Some((2, true));
    sort(&mut sv);
    assert_eq!(names(&sv), ["docs", "pics", "a.jpg", "notes"], "Type");
    sv.sort = Some((3, true));
    sort(&mut sv);
    assert_eq!(names(&sv), ["pics", "docs", "notes", "a.jpg"], "Date");
    sv.sort = Some((3, false));
    sort(&mut sv);
    assert_eq!(
        names(&sv),
        ["a.jpg", "notes", "docs", "pics"],
        "Date, reversed"
    );
}

#[test]
fn size_sorts_folders_by_name_whatever_their_inode_size() {
    let e = |name: &str, is_dir: bool, size: u64| Entry {
        name: name.into(),
        is_dir,
        size,
        ..Default::default()
    };
    let mut sv = ShellView {
        entries: vec![
            e("b", true, 44),
            e("small", false, 10),
            e("a", true, 396),
            e("big", false, 900),
        ],
        fields: details_fields(),
        sort: Some((1, true)),
        ..Default::default()
    };
    sort(&mut sv);
    let names: Vec<&str> = sv.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "small", "big"]);
}

#[test]
fn numbered_names_sort_by_their_numbers_by_name_and_within_a_type() {
    let e = |name: &str| Entry {
        name: name.into(),
        kind: "File".into(),
        ..Default::default()
    };
    let mut sv = ShellView {
        entries: ["item10", "item2", "Item1", "item100"].map(e).to_vec(),
        fields: details_fields(),
        ..Default::default()
    };
    let names =
        |sv: &ShellView| -> Vec<String> { sv.entries.iter().map(|e| e.name.clone()).collect() };
    let want = ["Item1", "item2", "item10", "item100"];
    let kind = details_fields()
        .iter()
        .position(|f| *f == Field::Kind)
        .unwrap();
    for (col, asc, want) in [
        (0, true, want),
        (kind, true, want),
        (0, false, ["item100", "item10", "item2", "Item1"]),
    ] {
        sv.sort = Some((col, asc));
        sort(&mut sv);
        assert_eq!(names(&sv), want, "column {col} ascending {asc}");
    }
}

/// A shortcut to a folder sorts among the files, by name and type alike.
#[test]
fn a_shortcut_to_a_folder_sorts_among_the_files() {
    let e = |name: &str, is_dir: bool, link: bool, kind: &str| Entry {
        name: name.into(),
        is_dir,
        link,
        kind: kind.into(),
        ..Default::default()
    };
    let mut sv = ShellView {
        entries: vec![
            e("c", false, false, "Text Document"),
            e("b link", true, true, "Shortcut"),
            e("a", false, false, "Text Document"),
            e("mfolder", true, false, "File Folder"),
        ],
        sort: Some((0, true)),
        ..Default::default()
    };
    let names =
        |sv: &ShellView| -> Vec<String> { sv.entries.iter().map(|e| e.name.clone()).collect() };
    sort(&mut sv);
    assert_eq!(names(&sv), ["mfolder", "a", "b link", "c"], "Name");
    sv.sort = Some((2, true));
    sort(&mut sv);
    assert_eq!(names(&sv), ["mfolder", "b link", "a", "c"], "Type");
}

const DRAG_HALF: i32 = iconview::DRAG_IMAGE_MAX / 2;

use crate::pins::fnv;

/// Each picked entry's icon, its colour redrawn at `s` times the size its mode draws.
fn drag_icons(sv: &ShellView, picked: &[usize], s: i32) -> Vec<(usize, Canvas)> {
    let px = match sv.mode {
        Mode::Tiles => 48,
        Mode::Thumbnails => 80,
        _ => ICON_PX,
    };
    let n = (px * s) as u32;
    picked
        .iter()
        .map(|&i| {
            let argb = sv.entries[i].icon.as_ref().expect("an icon").pixels[0];
            (i, Canvas::from_pixels(n, n, vec![argb; (n * n) as usize]))
        })
        .collect()
}

fn drag_of(
    sv: &ShellView,
    lay: &Layout,
    picked: &[usize],
    pointer: (i32, i32),
    s: i32,
) -> Option<(Canvas, (i32, i32))> {
    let icons = drag_icons(sv, picked, s);
    let rows: Vec<DragRow> = icons
        .iter()
        .map(|(index, icon)| DragRow {
            index: *index,
            icon: Some(icon),
        })
        .collect();
    let (text, _) = rend();
    drag_image(&Theme::default().scaled(s), &text, sv, lay, &rows, pointer)
}

/// A List or Details drag image is each dragged row's icon and name where the row sits,
/// faded, held where the pointer is; Details rows start at the Name column's icon.
#[test]
fn a_rows_drag_image_holds_each_dragged_row_where_it_sits() {
    for mode in [Mode::List, Mode::Details] {
        let sv = sample(mode, false);
        let lay = layout(&sv, Rect::new(0, 0, 500, 200), &ControlMetrics::CLASSIC);
        let picked = [0, 2, 3];
        let (x0, w) = match mode {
            Mode::List => (lay.cells[0].x, lay.cells[0].width),
            _ => (
                lay.cells[0].x + listview::ICON_X,
                sv.columns[0].width - listview::ICON_X,
            ),
        };
        let row_h = lay.cells[0].height;
        let pointer = (x0 + 30, lay.cells[2].y + 5);
        let (img, grab) = drag_of(&sv, &lay, &picked, pointer, 1).expect("an image");
        assert_eq!(
            (img.width as i32, img.height as i32),
            (w, 4 * row_h),
            "{mode:?}"
        );
        assert_eq!(grab, (30, 2 * row_h + 5), "{mode:?}");
        let alpha = |x: i32, y: i32| img.get(x, y) >> 24;
        for (row, drawn) in [(0, true), (1, false), (2, true), (3, true)] {
            let y = row * row_h;
            let icon = alpha(8, y + 8);
            assert_eq!(icon > 0, drawn, "{mode:?}: row {row}'s icon");
            assert!(icon <= 128, "{mode:?}: row {row} faded");
            let ink = (16..w).any(|x| (0..row_h).any(|dy| alpha(x, y + dy) > 0));
            assert_eq!(ink, drawn, "{mode:?}: row {row}'s name");
        }
    }
}

/// A Tiles or Thumbnails drag image paints each dragged cell unselected where it sits: a
/// tile's icon left of its name and detail lines, a thumbnail's picture in its frame over its
/// name; with the pointer off every cell, a cell partly past the pointer's square is cut at it.
#[test]
fn a_grid_drag_image_paints_each_tile_or_thumbnail_in_its_cell() {
    for mode in [Mode::Tiles, Mode::Thumbnails] {
        let sv = sample(mode, false);
        let lay = layout(&sv, Rect::new(0, 0, 500, 400), &ControlMetrics::CLASSIC);
        let c = lay.cells[2];
        let mid = (c.x + c.width / 2, c.y + 20);
        let (img, grab) = drag_of(&sv, &lay, &[2], mid, 1).expect("an image");
        assert_eq!(
            (img.width as i32, img.height as i32),
            (c.width, c.height),
            "{mode:?}"
        );
        assert_eq!(grab, (c.width / 2, 20), "{mode:?}");
        let alpha = |x: i32, y: i32| img.get(x, y) >> 24;
        let ink = |r: Rect| (r.x..r.right()).any(|x| (r.y..r.bottom()).any(|y| alpha(x, y) > 0));
        let (picture, label) = match mode {
            Mode::Tiles => ((5 + 24, 4 + 24), Rect::new(58, 0, c.width - 58, c.height)),
            _ => (
                (17 + 48, 3 + 48),
                Rect::new(0, 3 + 96 + 4, c.width, c.height - 103),
            ),
        };
        let a = alpha(picture.0, picture.1);
        assert!(a > 0 && a <= 128, "{mode:?}: the picture, faded ({a})");
        assert!(ink(label), "{mode:?}: the name");
        if mode == Mode::Thumbnails {
            assert!(alpha(17 + 1, 3 + 1) > 0, "the frame round the picture");
            assert_eq!(alpha(2, 2), 0, "nothing outside the frame");
        }

        let far = (c.x + c.width + 100, c.y + 20);
        let (cut, _) = drag_of(&sv, &lay, &[2], far, 1).expect("a cut image");
        assert_eq!(
            cut.width as i32,
            c.right() - (far.0 - DRAG_HALF),
            "{mode:?}: off every cell, cut at the square's left edge"
        );
    }
}

/// A tile or thumbnail pressed near its edge shows whole; the square round the pressed cell's
/// centre keeps the other cells it holds whole (the tile below; no thumbnail) and drops the
/// ones it would cut.
#[test]
fn a_grid_drag_keeps_the_pressed_cell_whole_wherever_it_is_pressed() {
    for mode in [Mode::Tiles, Mode::Thumbnails] {
        let sv = sample(mode, false);
        let lay = layout(&sv, Rect::new(0, 0, 500, 400), &ControlMetrics::CLASSIC);
        let cells = &lay.cells;
        for (dx, dy) in [(2, 2), (cells[0].width - 3, cells[0].height - 3)] {
            let at = (cells[0].x + dx, cells[0].y + dy);
            let (img, grab) = drag_of(&sv, &lay, &[0], at, 1).expect("an image");
            assert_eq!(
                (img.width as i32, img.height as i32, grab),
                (cells[0].width, cells[0].height, (dx, dy)),
                "{mode:?} pressed at {dx},{dy}"
            );
        }
        let all: Vec<usize> = (0..cells.len()).collect();
        let at = (cells[0].x + 2, cells[0].y + 2);
        let (img, grab) = drag_of(&sv, &lay, &all, at, 1).expect("an image");
        let held = match mode {
            Mode::Tiles => cells[0].union(&cells[2]),
            _ => cells[0],
        };
        assert_eq!(
            (img.width as i32, img.height as i32, grab),
            (held.width, held.height, (2, 2)),
            "{mode:?}: the cells the square round cell 0 holds whole"
        );
    }
}

/// The Tiles and Thumbnails images' pixels in Tahoma at scale 1 and 2; scale 2 is twice the size.
#[test]
fn a_grid_drag_image_draws_its_pixels() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for mode in [Mode::Tiles, Mode::Thumbnails] {
        let sv = sample(mode, false);
        let lay = layout(&sv, Rect::new(0, 0, 500, 400), &ControlMetrics::CLASSIC);
        let pointer = (lay.cells[2].x + 30, lay.cells[2].y + 5);
        let (one, grab) = drag_of(&sv, &lay, &[2, 3, 5], pointer, 1).expect("an image");
        let (two, grab2) = drag_of(&sv, &lay, &[2, 3, 5], pointer, 2).expect("at scale 2");
        assert_eq!(grab2, grab, "{mode:?}");
        assert_eq!(
            (two.width, two.height),
            (one.width * 2, one.height * 2),
            "{mode:?}"
        );
        got.push((format!("{mode:?} @1"), fnv(&one)));
        got.push((format!("{mode:?} @2"), fnv(&two)));
    }
    crate::pins::check("shellview/grid_drag_image", &got);
}

/// Rows scrolled out of the body stay out of the image, and with none shown there is none.
#[test]
fn a_rows_drag_image_keeps_only_the_rows_on_screen() {
    let mut sv = sample(Mode::Details, false);
    sv.top = 2;
    let cm = ControlMetrics::CLASSIC;
    let r = Rect::new(0, 0, 500, 4 + cm.list_header + 2 * ROW_H + cm.scroll);
    let lay = layout(&sv, r, &cm);
    assert_eq!(lay.max_top, 4, "two of the six rows show");
    let row_h = lay.cells[2].height;
    let at = (lay.cells[2].x + 30, lay.cells[2].y + 4);
    let (img, grab) = drag_of(&sv, &lay, &[0, 1, 2, 3], at, 1).expect("an image");
    assert_eq!(img.height as i32, 2 * row_h, "rows 2 and 3");
    assert_eq!(grab.1, 4);
    sv.top = 4;
    let lay = layout(&sv, r, &cm);
    assert!(
        drag_of(&sv, &lay, &[0, 1], at, 1).is_none(),
        "both rows scrolled off"
    );
    let sv = sample(Mode::Icons, false);
    let lay = layout(&sv, Rect::new(0, 0, 500, 200), &ControlMetrics::CLASSIC);
    assert!(
        drag_of(&sv, &lay, &[0], at, 1).is_none(),
        "no rows image in Icons"
    );
}

/// The image's pixels in Tahoma, per mode at scale 1 and 2; scale 2 is twice the size.
#[test]
fn a_rows_drag_image_draws_its_pixels() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for mode in [Mode::List, Mode::Details] {
        let sv = sample(mode, false);
        let lay = layout(&sv, Rect::new(0, 0, 500, 200), &ControlMetrics::CLASSIC);
        let pointer = (lay.cells[2].x + 30, lay.cells[2].y + 5);
        let (one, grab) = drag_of(&sv, &lay, &[2, 3, 5], pointer, 1).expect("an image");
        let (two, grab2) = drag_of(&sv, &lay, &[2, 3, 5], pointer, 2).expect("at scale 2");
        assert_eq!(grab2, grab, "{mode:?}");
        assert_eq!(
            (two.width, two.height),
            (one.width * 2, one.height * 2),
            "{mode:?}"
        );
        got.push((format!("{mode:?} @1"), fnv(&one)));
        got.push((format!("{mode:?} @2"), fnv(&two)));
    }
    crate::pins::check("shellview/rows_drag_image", &got);
}

#[test]
fn computer_details_shows_each_drives_total_size_and_free_space() {
    use listview::Rows as _;
    let sv = drives_sample(Mode::Details);
    let rows = DetailsRows(&sv.entries, &sv.fields);
    let row = |i: usize| {
        (0..4)
            .map(|c| rows.cell(i, c).into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        row(0),
        ["Local Disk (/)", "Local Disk", "40.0 GB", "27.5 GB"]
    );
    assert_eq!(
        row(3),
        ["CD Drive (/dev/sr0)", "CD Drive", "", ""],
        "a drive without its space read shows blank"
    );
    let titles: Vec<&str> = sv.columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Name", "Type", "Total Size", "Free Space"]);
}

#[test]
fn a_drive_tile_reads_its_free_space_under_its_bar() {
    let sv = drives_sample(Mode::Tiles);
    assert_eq!(sv.entries[2].detail, ["6.9 GB free of 7.5 GB"]);
    assert_eq!(
        shellgrid::tile_lines(&sv.entries[2]),
        ["STICK (/run/media/u/STICK)", "", "6.9 GB free of 7.5 GB"]
    );
    assert!(
        sv.entries[3].detail.is_empty(),
        "the CD drive has no space line"
    );
    assert_eq!(shellgrid::tile_lines(&sv.entries[3]).len(), 1);
}

/// A fuller drive's bar carries more of the bar's ink, and the label box reaches past the bar.
#[test]
fn a_drive_tiles_bar_fills_its_used_share() {
    let (text, px) = rend();
    let theme = Theme::default();
    let ink = |free_gb: u64| {
        let mut sv = drives_sample(Mode::Tiles);
        sv.selection.clear();
        let sp = sv.entries[0].space.as_mut().unwrap();
        sp.total = 100 << 30;
        sp.free = free_gb << 30;
        let r = Rect::new(0, 0, 500, 200);
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(500, 200);
        let p = classic_paint(&theme.colors, 1);
        draw(&mut c, &text, &p, &sv, &lay, None, px);
        let label = label_rect(&sv, &lay, 0, &text, px);
        assert!(label.width >= shellgrid::TILE_BAR_W, "{label:?}");
        let bar_y = label.y + shellgrid::LINE_PITCH + shellgrid::TILE_BAR_Y + 4;
        (label.x..label.x + shellgrid::TILE_BAR_W)
            .filter(|&x| c.get(x, bar_y) == theme.colors.hilight.argb())
            .count()
    };
    let (quarter, most) = (ink(75), ink(25));
    assert!(quarter > 20, "a quarter used shows ink: {quarter}");
    assert!(
        most > 2 * quarter,
        "three quarters used: {most} against {quarter}"
    );
}

/// Computer's drives in Tiles and Details, per interface at scale 1 and 2.
#[test]
fn computer_drive_views_pin_in_each_interface() {
    use crate::interface::Interface;
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let cm = theme.controls();
        for mode in [Mode::Tiles, Mode::Details] {
            let sv = drives_sample(mode);
            let r = Rect::new(0, 0, 520, 200);
            let lay = layout(&sv, r, &cm);
            for s in [1, 2] {
                theme.scale = s;
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                draw(
                    &mut c,
                    &text,
                    &theme.paint(),
                    &sv,
                    &lay,
                    None,
                    px * s as u32,
                );
                got.push((format!("{look:?} {mode:?} {s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("shellview/drives", &got);
}

/// Details' header with Name sorted, at rest and with Size's title held, per interface at scale
/// 1 and 2; a held title draws apart from the one at rest in every look.
#[test]
fn a_details_header_draws_a_held_title_in_each_interface() {
    use crate::interface::Interface;
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let mut sv = drives_sample(Mode::Details);
        sv.sort = Some((0, true));
        let r = Rect::new(0, 0, 520, 200);
        let lay = layout(&sv, r, &theme.controls());
        for s in [1, 2] {
            theme.scale = s;
            let draw_at = |sv: &ShellView| {
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                draw(&mut c, &text, &theme.paint(), sv, &lay, None, px * s as u32);
                c
            };
            sv.header.clear();
            let rest = draw_at(&sv);
            sv.header.press(Some(1), false);
            let held = draw_at(&sv);
            assert!(held != rest, "{look:?} x{s}: the held title draws apart");
            got.push((format!("{look:?} rest {s}"), fnv(&rest)));
            got.push((format!("{look:?} held {s}"), fnv(&held)));
        }
    }
    crate::pins::check("shellview/details_held_header", &got);
}

#[test]
fn a_fitted_column_takes_its_widest_cell_and_never_less_than_its_title() {
    let (text, px) = rend();
    let cs = ColorScheme::default();
    let p = classic_paint(&cs, 1);
    let u = TextUnits::ONE;
    let long = "a name long enough to run past the column.txt";
    let mut sv = ShellView {
        entries: vec![entry("a"), entry(long)],
        mode: Mode::Details,
        ..Default::default()
    };
    assert!(fit_column(&mut sv, 0, &text, &p, px, u), "Name grows");
    let rows = DetailsRows(&sv.entries, &sv.fields);
    let widest = listview::cells_width(&rows, 0, &text, px, u);
    assert!(widest > 178, "the long name needs more than 178 px");
    assert_eq!(sv.columns[0].width, widest);

    sv.entries = vec![entry("a")];
    assert!(fit_column(&mut sv, 0, &text, &p, px, u), "Name shrinks");
    let title = listview::title_width("Name", &text, &p, px, u);
    assert_eq!(sv.columns[0].width, title.max(listview::MIN_COL_W));
}

#[test]
fn a_fitted_sorted_column_keeps_room_for_its_arrow_in_each_interface() {
    use crate::interface::Interface;
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 150] {
            let theme = crate::interfaces::theme_for(look).with_text_size(pct);
            let text = TextRenderer::load(&theme.fonts);
            let (px, u, p) = (theme.fonts.size_px, theme.text, theme.paint());
            let mut sv = ShellView {
                entries: vec![entry("a")],
                mode: Mode::Details,
                sort: Some((3, false)),
                ..Default::default()
            };
            for col in 0..sv.columns.len() {
                fit_column(&mut sv, col, &text, &p, px, u);
            }
            let fitted = sv.columns[3].width;
            assert!(
                fitted >= listview::title_width(&sv.columns[3].title, &text, &p, px, u),
                "{look:?}: the sorted column is at least its title wide"
            );
            let view = details_listview(&sv);
            let lay = listview::layout(&view, Rect::new(0, 0, 900, 300), &theme.controls());
            let over = listview::header_overflows(&view, &lay, &text, &p, px);
            assert!(
                over.is_empty(),
                "{look:?} {pct}%: no title is cut, got {over:?}"
            );
        }
    }
}

#[test]
fn an_opened_listing_widens_name_only_as_far_as_the_window_has_room() {
    let (text, px) = rend();
    let cm = ControlMetrics::CLASSIC;
    let long = "a name long enough to run past the column.txt";
    let mut sv = ShellView {
        entries: vec![entry(long)],
        mode: Mode::Details,
        ..Default::default()
    };
    let rows = DetailsRows(&sv.entries, &sv.fields);
    let widest = listview::cells_width(&rows, 0, &text, px, cm.text);
    let others: i32 = sv.columns[1..].iter().map(|c| c.width).sum();

    fit_name(&mut sv, 178, Rect::new(0, 0, 2000, 400), &cm, &text, px);
    assert_eq!(
        sv.columns[0].width, widest,
        "a wide window shows the name whole"
    );

    let narrow = 178 + others + 4 + cm.scroll + 40;
    fit_name(&mut sv, 178, Rect::new(0, 0, narrow, 400), &cm, &text, px);
    assert_eq!(sv.columns[0].width, 218, "Name takes the 40 px left over");

    fit_name(&mut sv, 178, Rect::new(0, 0, 300, 400), &cm, &text, px);
    assert_eq!(sv.columns[0].width, 178, "no room keeps the saved width");
}

fn noted(mode: Mode) -> ShellView {
    ShellView {
        mode,
        note: Some(Note {
            text: "This folder is password-protected.".into(),
            labels: vec!["&Enter Password...".into()],
            button: Default::default(),
        }),
        ..view(0)
    }
}

fn two_buttons(mode: Mode) -> ShellView {
    ShellView {
        mode,
        note: Some(Note {
            text: "No items match your search.".into(),
            labels: vec!["Search &Computer".into(), "Search H&ome".into()],
            button: Default::default(),
        }),
        ..view(0)
    }
}

/// A note sits centred at the top of the cells, under Details' header, its button under it,
/// which the pointer finds and a reader reads as a button.
#[test]
fn a_note_centres_its_text_and_button_at_the_top_of_the_cells() {
    use crate::access::{ROOT, Tree};
    let (text, px) = rend();
    let r = Rect::new(0, 0, 400, 200);
    for mode in [Mode::List, Mode::Details, Mode::Icons] {
        let sv = noted(mode);
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let (line, buttons) = note_rects(&sv, &lay, &text, px).expect("a note");
        let [button] = buttons[..] else {
            panic!("{mode:?}: one button");
        };
        let top = match mode {
            Mode::Details => lay.body.y + lay.controls.list_header,
            _ => lay.body.y,
        };
        assert_eq!(line.y, top + 12, "{mode:?}: 12 px under the cells' top");
        assert_eq!(button.y, line.bottom() + 8, "{mode:?}");
        assert!(
            button.width >= 75 && button.height == 23,
            "{mode:?}: a push button"
        );
        for rect in [line, button] {
            let mid = lay.body.x + lay.body.width / 2;
            assert!(
                (rect.x + rect.width / 2 - mid).abs() <= 1,
                "{mode:?}: centred"
            );
        }
        let (bx, by) = (button.x + 2, button.y + 2);
        assert_eq!(
            on_note_button(&sv, &lay, &text, px, bx, by),
            Some(0),
            "{mode:?}"
        );
        assert_eq!(
            on_note_button(&sv, &lay, &text, px, bx, line.y),
            None,
            "{mode:?}"
        );
        let mut tree = Tree::window("", (400, 200));
        access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
        assert!(
            tree.find(Role::Button, "Enter Password...").is_some(),
            "{mode:?}"
        );
    }
    let lay = layout(&view(0), r, &ControlMetrics::CLASSIC);
    assert_eq!(
        note_rects(&view(0), &lay, &text, px),
        None,
        "no note, no rects"
    );
}

/// Two buttons sit in one centred row 6 px apart, each found by the pointer and read by name.
#[test]
fn a_note_with_two_buttons_centres_them_in_a_row() {
    use crate::access::{ROOT, Tree};
    let (text, px) = rend();
    let r = Rect::new(0, 0, 400, 200);
    let sv = two_buttons(Mode::Details);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let (line, buttons) = note_rects(&sv, &lay, &text, px).expect("a note");
    let [a, b] = buttons[..] else {
        panic!("two buttons");
    };
    assert_eq!((a.y, b.y), (line.bottom() + 8, line.bottom() + 8));
    assert_eq!(b.x, a.right() + 6, "6 px apart");
    let mid = lay.body.x + lay.body.width / 2;
    assert!(
        ((a.x + b.right()) / 2 - mid).abs() <= 1,
        "the row is centred"
    );
    let hit = |x: i32| on_note_button(&sv, &lay, &text, px, x, a.y + 2);
    assert_eq!(
        (hit(a.x + 2), hit(b.x + 2), hit(a.right() + 3)),
        (Some(0), Some(1), None)
    );
    let mut tree = Tree::window("", (400, 200));
    access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
    for name in ["Search Computer", "Search Home"] {
        assert!(tree.find(Role::Button, name).is_some(), "{name}");
    }
}

/// A row wider than the cells stacks its buttons, each centred, 6 px apart; the pointer finds
/// only the part of a button inside the cells.
#[test]
fn a_note_too_narrow_for_its_row_stacks_the_buttons() {
    let (text, px) = rend();
    let r = Rect::new(0, 0, 150, 200);
    let sv = two_buttons(Mode::Icons);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let (line, buttons) = note_rects(&sv, &lay, &text, px).expect("a note");
    let [a, b] = buttons[..] else {
        panic!("two buttons");
    };
    assert_eq!(a.y, line.bottom() + 8);
    assert_eq!(b.y, a.bottom() + 6, "stacked 6 px apart");
    let area = cells_area(&sv, &lay);
    let mid = area.x + area.width / 2;
    for b in [a, b] {
        assert!((b.x + b.width / 2 - mid).abs() <= 1, "centred");
    }

    let mut cut = two_buttons(Mode::Icons);
    if let Some(n) = cut.note.as_mut() {
        n.labels[0] = "A label far wider than the cells".into();
    }
    let lay = layout(&cut, r, &ControlMetrics::CLASSIC);
    let (_, buttons) = note_rects(&cut, &lay, &text, px).expect("a note");
    let area = cells_area(&cut, &lay);
    assert!(buttons[0].x < area.x, "the label overflows the cells");
    let y = buttons[0].y + 2;
    assert_eq!(on_note_button(&cut, &lay, &text, px, area.x - 1, y), None);
    assert_eq!(
        on_note_button(&cut, &lay, &text, px, area.x + 1, y),
        Some(0)
    );
}

/// The note in each interface, at rest and pressed, at scale 1 and 2, and with two buttons.
#[test]
fn a_note_draws_its_pixels() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let cm = theme.controls();
        for mode in [Mode::List, Mode::Details] {
            let r = Rect::new(0, 0, 320, 120);
            for pressed in [false, true] {
                let mut sv = noted(mode);
                if pressed {
                    sv.note.as_mut().unwrap().button.press(Some(0), false);
                }
                let lay = layout(&sv, r, &cm);
                let mut shots = Vec::new();
                for s in [1, 2] {
                    theme.scale = s;
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    draw(
                        &mut c,
                        &text,
                        &theme.paint(),
                        &sv,
                        &lay,
                        None,
                        px * s as u32,
                    );
                    got.push((format!("{look:?} {mode:?} pressed {pressed} x{s}"), fnv(&c)));
                    shots.push(c);
                }
                let mut bare = Canvas::new(r.width as u32, r.height as u32);
                theme.scale = 1;
                let plain = ShellView {
                    note: None,
                    ..sv.clone()
                };
                draw(&mut bare, &text, &theme.paint(), &plain, &lay, None, px);
                assert_ne!(
                    fnv(&shots[0]),
                    fnv(&bare),
                    "{look:?} {mode:?}: the note draws"
                );
            }
        }
    }
    let differ = |a: usize, b: usize| got[a].1 != got[b].1;
    assert!(differ(0, 2), "a pressed button draws otherwise");
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let mut sv = two_buttons(Mode::Details);
        sv.note.as_mut().unwrap().button.press(Some(1), false);
        let rows = [(320, "in a row"), (160, "stacked")];
        for (r, how) in rows.map(|(w, how)| (Rect::new(0, 0, w, 120), how)) {
            let lay = layout(&sv, r, &theme.controls());
            for s in [1, 2] {
                theme.scale = s;
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                let px = px * s as u32;
                draw(&mut c, &text, &theme.paint(), &sv, &lay, None, px);
                let name = format!("{look:?} two buttons {how}, the second pressed x{s}");
                got.push((name, fnv(&c)));
            }
        }
    }
    crate::pins::check("shellview/note", &got);
}

/// A note without a button draws its text alone, offers no button to the pointer or a reader,
/// and pins in each mode at scale 1 and 2.
#[test]
fn a_note_without_a_button_shows_its_text_alone() {
    use crate::access::{ROOT, Tree};
    crate::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let r = Rect::new(0, 0, 300, 120);
    let mut got = Vec::new();
    for mode in [Mode::List, Mode::Details, Mode::Icons] {
        let sv = ShellView {
            mode,
            note: Some(Note {
                text: "No items match your search.".into(),
                ..Default::default()
            }),
            ..view(0)
        };
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let (line, buttons) = note_rects(&sv, &lay, &text, px).expect("a note");
        assert!(buttons.is_empty(), "{mode:?}: no button");
        assert_eq!(
            on_note_button(&sv, &lay, &text, px, line.x + 2, line.bottom() + 10),
            None
        );
        let bare = ShellView {
            note: None,
            ..sv.clone()
        };
        for s in [1, 2] {
            let p = classic_paint(&theme.colors, s);
            let draw_at = |sv: &ShellView| {
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                draw(&mut c, &text, &p, sv, &lay, None, px * s as u32);
                c
            };
            let said = draw_at(&sv);
            assert!(said != draw_at(&bare), "{mode:?} x{s}: the text draws");
            got.push((format!("{mode:?} @{s}"), crate::pins::fnv(&said)));
        }
        let mut tree = Tree::window("", (300, 120));
        access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
        assert!(
            tree.find(Role::Button, "").is_none(),
            "{mode:?}: no button node"
        );
    }
    crate::pins::check("shellview/empty_note", &got);
}

/// Entered with nothing focused, the keyboard is on the first entry, unselected: Up, Down and
/// Right select it, Shift takes it along, and a letter finds it first.
#[test]
fn a_view_entered_with_nothing_focused_steps_from_its_first_entry() {
    let shift = Mods {
        ctrl: false,
        shift: true,
    };
    for mode in [Mode::List, Mode::Details, Mode::Icons, Mode::Tiles] {
        let mut sv = sample(mode, false);
        sv.selection = Default::default();
        sv.selection.enter(sv.entries.len());
        assert_eq!(sv.selection.picked(), None, "{mode:?}: nothing selected");
        let lay = layout(&sv, Rect::new(0, 0, 520, 260), &ControlMetrics::CLASSIC);
        let mut up = sv.clone();
        assert!(
            step(&mut up, IconMove::Up, &lay, Mods::default()),
            "{mode:?}"
        );
        assert_eq!(
            up.selection.picked(),
            Some(0),
            "{mode:?}: Up selects the first"
        );
        let dir = match mode {
            Mode::List | Mode::Details => IconMove::Down,
            _ => IconMove::Right,
        };
        let mut wide = sv.clone();
        step(&mut wide, dir, &lay, shift);
        assert_eq!(
            wide.selection.len(),
            2,
            "{mode:?}: Shift takes the first along"
        );
        let mut typed = sv.clone();
        assert!(type_ahead(&mut typed, 'm'), "{mode:?}");
        assert_eq!(
            typed.selection.picked(),
            Some(0),
            "{mode:?}: M finds My Music"
        );
        step(&mut sv, dir, &lay, Mods::default());
        assert_eq!(sv.selection.picked(), Some(0), "{mode:?}");
    }
}

/// The first plain arrow selects an unselected focus the list placed, drawn or not, rather than
/// leaving it; Shift still ranges from it.
#[test]
fn the_first_arrow_on_a_focus_the_list_placed_selects_it() {
    for (mode, ring) in [Mode::List, Mode::Details, Mode::Icons, Mode::Tiles]
        .into_iter()
        .flat_map(|m| [(m, false), (m, true)])
    {
        let mut sv = sample(mode, false);
        sv.selection = Default::default();
        sv.selection.enter(sv.entries.len());
        sv.focus_ring = ring;
        let lay = layout(&sv, Rect::new(0, 0, 520, 260), &ControlMetrics::CLASSIC);
        let dir = match mode {
            Mode::List | Mode::Details => IconMove::Down,
            _ => IconMove::Right,
        };
        let shift = Mods {
            ctrl: false,
            shift: true,
        };
        let mut wide = sv.clone();
        step(&mut wide, dir, &lay, shift);
        assert_eq!(
            wide.selection.len(),
            2,
            "{mode:?} ring {ring}: Shift takes the first along"
        );
        assert!(step(&mut sv, dir, &lay, Mods::default()), "{mode:?}");
        assert_eq!(
            sv.selection.picked(),
            Some(0),
            "{mode:?} ring {ring}: the first, selected"
        );
        assert!(sv.focus_ring, "{mode:?}: its rectangle shows");
        step(&mut sv, dir, &lay, Mods::default());
        assert_eq!(
            sv.selection.picked(),
            Some(1),
            "{mode:?} ring {ring}: the next arrow moves on"
        );
    }
}

/// With its rectangle drawn, an unselected focus the user moved (a click with the selection
/// since cleared, Ctrl+Down from the focus the list placed) is left by the next arrow.
#[test]
fn an_arrow_moves_on_from_a_drawn_focus_the_user_moved() {
    let ctrl = Mods {
        ctrl: true,
        shift: false,
    };
    let mut clicked = sample(Mode::Details, false);
    clicked.selection = Default::default();
    clicked.selection.click(1, Mods::default());
    clicked.selection.set.clear();
    let mut ctrl_moved = sample(Mode::Details, false);
    ctrl_moved.selection = Default::default();
    ctrl_moved.selection.enter(ctrl_moved.entries.len());
    ctrl_moved.focus_ring = true;
    let lay = layout(
        &ctrl_moved,
        Rect::new(0, 0, 520, 260),
        &ControlMetrics::CLASSIC,
    );
    step(&mut ctrl_moved, IconMove::Down, &lay, ctrl);
    assert_eq!(ctrl_moved.selection.focus, Some(1));
    for (what, mut sv) in [("click", clicked), ("Ctrl+Down", ctrl_moved)] {
        sv.focus_ring = true;
        assert!(
            step(&mut sv, IconMove::Down, &lay, Mods::default()),
            "{what}"
        );
        assert_eq!(sv.selection.picked(), Some(2), "{what}");
    }
}

/// With nothing picked, a view whose focus rectangle shows draws it on its focused first entry,
/// and only there, in every look and mode at scale 1 and 2.
#[test]
fn a_focused_view_with_nothing_picked_rings_its_first_entry() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let cm = theme.controls();
        for mode in [Mode::List, Mode::Details, Mode::Icons, Mode::Tiles] {
            let mut sv = sample(mode, false);
            sv.selection = Default::default();
            sv.selection.enter(sv.entries.len());
            let r = Rect::new(0, 0, 520, 260);
            let lay = layout(&sv, r, &cm);
            for s in [1, 2] {
                theme.scale = s;
                let drawn = |ring: bool| {
                    let sv = ShellView {
                        focus_ring: ring,
                        ..sv.clone()
                    };
                    let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                    draw(
                        &mut c,
                        &text,
                        &theme.paint(),
                        &sv,
                        &lay,
                        None,
                        px * s as u32,
                    );
                    c
                };
                let (on, off) = (drawn(true), drawn(false));
                let at = format!("{look:?} {mode:?} x{s}");
                let first = lay.cells[0].scaled(s);
                let ring = on.differing_rect(&off);
                assert!(!ring.is_empty(), "{at}: the ring shows");
                assert!(
                    first.contains(ring.x, ring.y) && ring.bottom() <= first.bottom() + s,
                    "{at}: {ring:?} on the first entry {first:?}"
                );
                got.push((at, fnv(&on)));
            }
        }
    }
    crate::pins::check("shellview/current_ring", &got);
}

#[test]
fn a_sort_round_trips_through_its_launch_argument() {
    use super::details::Field;
    for field in [Field::Name, Field::Size, Field::Kind, Field::Modified] {
        for asc in [true, false] {
            assert_eq!(
                Field::from_sort_arg(&field.sort_arg(asc)),
                Some((field, asc))
            );
        }
    }
    assert_eq!(Field::Modified.sort_arg(false), "--sort=modified:desc");
    assert_eq!(Field::from_sort_arg("--sort=colour"), None);
    assert_eq!(Field::from_sort_arg("/home/u/a.png"), None);
}

/// A layout without a renderer lines List up again after a names change, measuring the new name
/// with the face the last `measure` gave.
#[test]
fn a_layout_without_a_renderer_fits_new_names() {
    let (text, px) = rend();
    let cache = LayoutCache::default();
    let mut sv = view(30);
    sv.mode = Mode::List;
    let (r, cm) = (Rect::new(0, 0, 900, 200), ControlMetrics::CLASSIC);
    cache.measure(&sv, &text, px);
    let mut entries = sv.entries.clone();
    entries.push(entry("Screenshot 2026-12-02 10-47-03.png"));
    sv.set_entries(entries);
    assert_eq!(measured(|| drop(cache.get(&sv, r, &cm))), 1);
    assert_eq!(
        *cache.get(&sv, r, &cm),
        layout_with(&sv, r, &cm, &name_widths(&sv, &text, px))
    );
}

#[test]
fn a_details_marquee_draws_over_the_rows_and_not_the_header() {
    use crate::interface::Interface;
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let cm = theme.controls();
        let mut sv = sample(Mode::Details, false);
        let r = Rect::new(0, 0, 520, 200);
        let lay = layout(&sv, r, &cm);
        let rows = cells_area(&sv, &lay);
        let header = Rect::new(lay.body.x, lay.body.y, lay.body.width, rows.y - lay.body.y);
        let band = Rect::new(rows.x + 20, header.y + 2, 120, rows.height - 4);
        for s in [1, 2] {
            theme.scale = s;
            let draw_at = |sv: &ShellView| {
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                draw(&mut c, &text, &theme.paint(), sv, &lay, None, px * s as u32);
                c
            };
            sv.marquee = None;
            let bare = draw_at(&sv);
            sv.marquee = Some(band);
            let banded = draw_at(&sv);
            let differs = |area: Rect| {
                let a = area.scaled(s);
                (a.y..a.bottom())
                    .any(|y| (a.x..a.right()).any(|x| bare.get(x, y) != banded.get(x, y)))
            };
            assert!(differs(rows), "{look:?} x{s}: the band shows over the rows");
            assert!(!differs(header), "{look:?} x{s}: the header stays clear");
            got.push((format!("{look:?} {s}"), fnv(&banded)));
        }
    }
    crate::pins::check("shellview/details_marquee", &got);
}

/// Presses `dir` with `mods` on `sv` laid out in `r` until it stops moving, returning the presses.
fn page_through(sv: &mut ShellView, r: Rect, dir: IconMove, mods: Mods) -> usize {
    let mut presses = 0;
    while step(sv, dir, &layout(sv, r, &ControlMetrics::CLASSIC), mods) {
        presses += 1;
        assert!(presses < 100, "{dir:?} must stop at the last page");
    }
    presses
}

/// Page Down and Page Up move the focus in Icons by as many whole rows as the body shows,
/// keeping the column; Shift extends the selection from the anchor, Ctrl moves only the focus,
/// and they end on the last and first icons.
#[test]
fn page_keys_move_icons_by_the_rows_that_fit() {
    let r = Rect::new(0, 0, 300, 220);
    let mut sv = view(60);
    sv.mode = Mode::Icons;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let per_row = lay.cells.iter().filter(|c| c.y == lay.cells[0].y).count();
    let pitch = lay.cells[per_row].y - lay.cells[0].y;
    let h = lay.cells[0].height;
    let fit = (1..)
        .take_while(|n| (n - 1) * pitch + h <= lay.body.height)
        .count();
    assert!(
        fit >= 1 && 60 / per_row > 3 * fit,
        "the folder spans several pages"
    );
    let (shift, ctrl) = (
        Mods {
            shift: true,
            ctrl: false,
        },
        Mods {
            shift: false,
            ctrl: true,
        },
    );
    let press = |sv: &mut ShellView, dir, mods| {
        let lay = layout(sv, r, &ControlMetrics::CLASSIC);
        step(sv, dir, &lay, mods)
    };

    sv.selection.set_only(Some(1));
    assert!(press(&mut sv, IconMove::PageDown, Mods::default()));
    let one = 1 + fit * per_row;
    assert_eq!(sv.selection.focus, Some(one), "a page down, same column");
    assert_eq!(sv.selection.set.len(), 1);
    assert!(sv.top > 0, "the view scrolls to show it");
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(lay.cells[one].y >= lay.body.y && lay.cells[one].bottom() <= lay.body.bottom());

    assert!(press(&mut sv, IconMove::PageDown, shift));
    let two = one + fit * per_row;
    assert_eq!(sv.selection.focus, Some(two));
    assert_eq!(
        sv.selection.set,
        (one..=two).collect(),
        "Shift selects from the anchor to the new focus"
    );

    assert!(press(&mut sv, IconMove::PageDown, ctrl));
    assert_eq!(sv.selection.focus, Some(two + fit * per_row));
    assert_eq!(
        sv.selection.set,
        (one..=two).collect(),
        "Ctrl leaves the selection"
    );

    page_through(&mut sv, r, IconMove::PageDown, Mods::default());
    assert_eq!(
        sv.selection.focus,
        Some(59),
        "Page Down ends on the last icon"
    );
    assert!(!press(&mut sv, IconMove::PageDown, Mods::default()));

    assert!(page_through(&mut sv, r, IconMove::PageUp, shift) >= 3);
    assert_eq!(
        sv.selection.focus,
        Some(0),
        "Page Up ends on the first icon"
    );
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(lay.cells[0].y >= lay.body.y, "scrolled back to it");
    assert_eq!(
        sv.selection.set,
        (0..=59).collect(),
        "Shift selects back to the anchor"
    );
}

/// In List, Page Down and Page Up move across by as many whole columns as the body shows,
/// keeping the row, and end on the last and first names.
#[test]
fn page_keys_move_list_by_the_columns_that_fit() {
    let r = Rect::new(0, 0, 340, 120);
    let mut sv = view(60);
    sv.mode = Mode::List;
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let per_col = lay.cells.iter().filter(|c| c.x == lay.cells[0].x).count();
    let col = |j: usize| lay.cells[j * per_col];
    let fit = (1..60 / per_col)
        .take_while(|&j| col(j).right() - col(1).x <= lay.body.width)
        .count();
    assert!(
        fit >= 1 && 60 / per_col > 2 * fit,
        "the folder spans several pages"
    );

    sv.selection.set_only(Some(1));
    assert!(step(&mut sv, IconMove::PageDown, &lay, Mods::default()));
    assert_eq!(
        sv.selection.focus,
        Some(1 + fit * per_col),
        "a page across, same row"
    );
    assert!(sv.left > 0, "the view scrolls to show it");

    page_through(&mut sv, r, IconMove::PageDown, Mods::default());
    assert_eq!(
        sv.selection.focus,
        Some(59),
        "Page Down ends on the last name"
    );

    let shift = Mods {
        shift: true,
        ctrl: false,
    };
    page_through(&mut sv, r, IconMove::PageUp, shift);
    assert_eq!(
        sv.selection.focus,
        Some(0),
        "Page Up ends on the first name"
    );
    assert_eq!(sv.left, 0);
    assert_eq!(
        sv.selection.set,
        (0..=59).collect(),
        "Shift selects back to the anchor"
    );
}

/// In Details, Page Down and Page Up move by the rows the body shows, as the list's own keys do.
#[test]
fn page_keys_move_details_by_the_rows_that_fit() {
    let r = Rect::new(0, 0, 400, 200);
    let mut sv = view(60);
    sv.mode = Mode::Details;
    let cm = ControlMetrics::CLASSIC;
    let lay = layout(&sv, r, &cm);
    let row_h = cm.text.len(listview::ROW_H);
    let rows = ((lay.body.height - cm.list_header) / row_h) as usize;
    assert!(rows >= 2 && 60 > 3 * rows, "the folder spans several pages");

    sv.selection.set_only(Some(0));
    assert!(step(&mut sv, IconMove::PageDown, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(rows));
    let shift = Mods {
        shift: true,
        ctrl: false,
    };
    let lay = layout(&sv, r, &cm);
    assert!(step(&mut sv, IconMove::PageDown, &lay, shift));
    assert_eq!(sv.selection.focus, Some(2 * rows));
    assert_eq!(sv.selection.set, (rows..=2 * rows).collect());

    page_through(&mut sv, r, IconMove::PageDown, Mods::default());
    assert_eq!(
        sv.selection.focus,
        Some(59),
        "Page Down ends on the last row"
    );
    page_through(&mut sv, r, IconMove::PageUp, shift);
    assert_eq!(sv.selection.focus, Some(0), "Page Up ends on the first row");
    assert_eq!(sv.selection.set, (0..=59).collect());
    assert_eq!(sv.top, 0);
}

/// Without the keyboard each mode's selection label is filled with the face colour and drawn in
/// button text, a thumbnail's ring greys with it and an icon is not blended; a drop target stays lit.
#[test]
fn an_inactive_view_greys_its_selection_but_not_its_drop_target() {
    let (text, px) = rend();
    let red = Color::rgb(255, 0, 0).argb();
    for mode in [Mode::List, Mode::Icons, Mode::Tiles, Mode::Thumbnails] {
        let mut sv = iconed(3, mode);
        for e in &mut sv.entries {
            e.icon = Some(std::rc::Rc::new(square(16, Color::rgb(255, 0, 0))));
        }
        sv.selection.set_only(Some(0));
        sv.drop_target = Some(1);
        sv.inactive = true;
        let (c, lay, theme) = render(&sv, Rect::new(0, 0, 600, 300));
        let cs = &theme.colors;
        let label = |i| label_rect(&sv, &lay, i, &text, px);
        let (grey, lit) = (label(0), label(1));
        assert_eq!(c.get(grey.x, grey.y), cs.button_face.argb(), "{mode:?}");
        assert_eq!(c.get(lit.x, lit.y), cs.hilight.argb(), "{mode:?}: drop");
        let inks = |r: Rect| {
            (r.y..r.bottom())
                .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                .map(|(x, y)| c.get(x, y))
                .collect::<Vec<_>>()
        };
        assert!(
            !inks(grey).contains(&cs.hilight_text.argb()),
            "{mode:?}: no hilight text on the grey"
        );
        assert!(inks(lit).contains(&cs.hilight_text.argb()), "{mode:?}");
        let cells = |i: usize| inks(lay.cells[i]);
        match mode {
            Mode::Icons => {
                assert!(
                    cells(0).contains(&red),
                    "the grey selection's icon is plain"
                );
                assert!(
                    !cells(1).contains(&red),
                    "the drop target's icon is blended"
                );
            }
            Mode::Thumbnails => {
                let ring = |i: usize| {
                    let f = shellgrid::thumb_frame(lay.cells[i], sv.mode.frame());
                    c.get(f.x - 1, f.y + f.height / 2)
                };
                assert_eq!(ring(0), cs.button_face.argb(), "the ring greys");
                assert_eq!(ring(1), cs.hilight.argb(), "the drop target's ring");
            }
            _ => {}
        }
    }
}

/// Each mode's selection and drop target in a view without the keyboard, at scale 1 and 2.
#[test]
fn inactive_selection_pin() {
    crate::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let mut got = Vec::new();
    for mode in [Mode::List, Mode::Icons, Mode::Tiles, Mode::Thumbnails] {
        let mut sv = iconed(3, mode);
        sv.selection.set_only(Some(0));
        sv.drop_target = Some(1);
        sv.inactive = true;
        let lay = layout(&sv, Rect::new(0, 0, 300, 160), &theme.controls());
        for s in [1, 2] {
            let mut c = Canvas::with_scale(300, 160, s);
            draw(&mut c, &text, &theme.paint(), &sv, &lay, None, px);
            got.push((format!("{mode:?} {s}"), fnv(&c)));
        }
    }
    crate::pins::check("shellview/inactive_selection", &got);
}

/// A view without the keyboard greys its pick to the face colour, unless the scheme's face is its
/// window colour: there the label and a thumbnail's ring keep the highlight.
#[test]
fn an_inactive_view_keeps_the_highlight_where_the_face_is_the_window() {
    let (text, px) = rend();
    for mode in [Mode::List, Mode::Thumbnails] {
        let mut sv = iconed(2, mode);
        sv.selection.set_only(Some(0));
        sv.inactive = true;
        let r = Rect::new(0, 0, 600, 300);
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let label = label_rect(&sv, &lay, 0, &text, px);
        for (name, lit) in [
            ("High Contrast Black", true),
            ("High Contrast White", true),
            ("Reprise Standard", false),
        ] {
            let cs = crate::schemes::scheme(name).expect("a scheme");
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            draw(&mut c, &text, &classic_paint(&cs, 1), &sv, &lay, None, px);
            let fill = match lit {
                true => cs.hilight,
                false => cs.button_face,
            };
            assert_eq!(c.get(label.x, label.y), fill.argb(), "{name} {mode:?}");
            if mode == Mode::Thumbnails {
                let f = shellgrid::thumb_frame(lay.cells[0], sv.mode.frame());
                let ring = c.get(f.x - 1, f.y + f.height / 2);
                assert_eq!(ring, fill.argb(), "{name}: the ring");
            }
        }
    }
}

#[test]
fn every_scrolling_mode_shows_its_first_entry_without_a_bar_once_a_scrolled_view_grows() {
    let cm = ControlMetrics::CLASSIC;
    for mode in [Mode::Details, Mode::Icons, Mode::Tiles, Mode::Thumbnails] {
        let fresh = || {
            let mut sv = view(12);
            sv.set_mode(mode);
            sv
        };
        let mut sv = fresh();
        let small = layout(&sv, Rect::new(0, 0, 300, 120), &cm);
        assert!(
            small.vscroll.is_some(),
            "{mode:?}: 12 entries overrun 120 px"
        );
        assert!(
            scroll(&mut sv, 1000, &small),
            "{mode:?}: scrolled to the end"
        );

        let r = Rect::new(0, 0, 1200, 1000);
        let big = layout(&sv, r, &cm);
        assert_eq!(big.vscroll, None, "{mode:?}: every entry fits");
        assert_eq!(top_in(&sv, &big), 0, "{mode:?}");
        assert_eq!(
            big.cells,
            layout(&fresh(), r, &cm).cells,
            "{mode:?}: as never scrolled"
        );
        assert!(
            !scroll(&mut sv, -1, &big),
            "{mode:?}: nothing above to scroll to"
        );
    }
}

/// The grouped sample in Details, Icons, Tiles and List, then scrolled sideways in List, per
/// interface at scale 1 and 2.
#[test]
fn grouped_views_pin_in_each_interface() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut theme = crate::interfaces::theme_for(look);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let cm = theme.controls();
        let views = [Mode::Details, Mode::Icons, Mode::Tiles, Mode::List].map(|mode| {
            (
                format!("{mode:?}"),
                sample(mode, true),
                Rect::new(0, 0, 420, 240),
            )
        });
        let (scrolled, scrolled_r) = scrolled_list_sample(&cm);
        let scrolled = ("List scrolled".to_string(), scrolled, scrolled_r);
        for (name, sv, r) in views.into_iter().chain([scrolled]) {
            let lay = layout(&sv, r, &cm);
            for s in [1, 2] {
                theme.scale = s;
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                draw(
                    &mut c,
                    &text,
                    &theme.paint(),
                    &sv,
                    &lay,
                    None,
                    px * s as u32,
                );
                got.push((format!("{look:?} {name} {s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("shellview/grouped", &got);
}

#[test]
fn grouped_details_heads_each_group_and_steps_across_them() {
    let mut sv = sample(Mode::Details, true);
    sv.selection.set_only(Some(1));
    let r = Rect::new(0, 0, 420, 240);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let area = cells_area(&sv, &lay);
    assert_eq!(lay.cells[0].y, area.y + listview::GROUP_H, "under a header");
    assert_eq!(
        lay.cells[1].y,
        lay.cells[0].bottom(),
        "no header inside a group"
    );
    assert_eq!(
        lay.cells[2].y,
        lay.cells[1].bottom() + listview::GROUP_H,
        "the second group's header"
    );
    let header_y = lay.cells[1].bottom() + 3;
    assert_eq!(cell_hit(&sv, &lay, area.x + 30, header_y), Hit::Background);
    assert_eq!(
        lay.content.1,
        2 * listview::GROUP_H + 6 * listview::ROW_H,
        "the rows and both headers"
    );
    assert!(step(&mut sv, IconMove::Down, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(2), "Down crosses into Files");
    assert!(step(&mut sv, IconMove::Up, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(1), "and Up back");
}

#[test]
fn a_grouped_details_view_scrolls_the_focused_row_and_its_header_in() {
    let mut sv = iconed(40, Mode::Details);
    sv.groups = (0..4)
        .map(|g| Group {
            title: format!("Group {g}"),
            first: g * 10,
        })
        .collect();
    let r = Rect::new(0, 0, 300, 160);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    ensure_visible(&mut sv, 39, &lay);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let area = cells_area(&sv, &lay);
    assert!(
        lay.cells[39].bottom() <= area.bottom(),
        "the last row shows"
    );
    assert!(lay.cells[39].y >= area.y);
    ensure_visible(&mut sv, 0, &lay);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert_eq!(
        lay.cells[0].y,
        area.y + listview::GROUP_H,
        "back under its header"
    );
}

/// Twenty entries in List under "A" (0-6) and "B" (7-19), in a field short enough that each
/// group takes more than one column.
fn grouped_list() -> (ShellView, Rect) {
    let mut sv = iconed(20, Mode::List);
    sv.groups = vec![
        Group {
            title: "A".into(),
            first: 0,
        },
        Group {
            title: "B".into(),
            first: 7,
        },
    ];
    (sv, Rect::new(0, 0, 300, 120))
}

#[test]
fn grouped_list_starts_each_group_in_a_new_column_under_its_heading() {
    let (mut sv, r) = grouped_list();
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let (a, b) = (lay.headers[0], lay.headers[1]);
    assert_eq!(a.y, lay.body.y, "the headings open the field");
    assert_eq!(a.height, listview::GROUP_H);
    assert_eq!(lay.cells[0].y, a.bottom(), "rows start under the heading");
    let rows = (lay.cells.iter())
        .take_while(|c| c.x == lay.cells[0].x)
        .count();
    assert!(rows < 7, "A wraps into a second column");
    assert_eq!(
        (a.x, a.right()),
        (lay.cells[0].x, lay.cells[6].right()),
        "A's heading spans its columns"
    );
    assert_eq!(
        (lay.cells[7].x, lay.cells[7].y),
        (b.x, lay.cells[0].y),
        "B starts a new column at the top"
    );
    assert_eq!(b.right(), lay.cells[19].right(), "and heads all of its own");
    assert_eq!(cell_hit(&sv, &lay, a.x + 20, a.y + 5), Hit::Background);

    sv.selection.set_only(Some(0));
    assert!(step(&mut sv, IconMove::Right, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(rows), "Right to A's next column");
    let a_last = 6 / rows * rows;
    sv.selection.set_only(Some(a_last));
    assert!(step(&mut sv, IconMove::Right, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(7), "from A's last column into B");
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(step(&mut sv, IconMove::Left, &lay, Mods::default()));
    assert_eq!(sv.selection.focus, Some(a_last), "and Left back into A");
}

#[test]
fn grouped_list_left_and_right_reach_a_short_column() {
    let mut sv = iconed(20, Mode::List);
    sv.groups = [("0 - 9", 0), ("A - H", 1), ("I - P", 12)]
        .map(|(title, first)| Group {
            title: title.into(),
            first,
        })
        .to_vec();
    let lay = layout_with(
        &sv,
        Rect::new(0, 0, 600, 200),
        &ControlMetrics::CLASSIC,
        &[20; 20],
    );
    assert_eq!(
        lay.cells[10].x, lay.cells[11].x,
        "A - H's short column holds 10 and 11"
    );
    assert_eq!(lay.cells[10].y, lay.cells[1].y, "9 rows a column");
    let mut go = |from: usize, dir: IconMove| {
        sv.selection.set_only(Some(from));
        step(&mut sv, dir, &lay, Mods::default());
        sv.selection.focus
    };
    assert_eq!(
        go(6, IconMove::Left),
        Some(0),
        "row 5 into the one-entry group"
    );
    assert_eq!(
        go(9, IconMove::Right),
        Some(11),
        "the last row to the short column's nearest"
    );
    assert_eq!(
        go(11, IconMove::Right),
        Some(13),
        "on into I - P on the same row"
    );
    assert_eq!(
        go(19, IconMove::Right),
        Some(19),
        "no column ahead: the focus stays"
    );
}

#[test]
fn grouped_list_scrolls_a_typed_entry_and_its_heading_in() {
    let (mut sv, r) = grouped_list();
    sv.entries[18].name = "zebra".into();
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert!(lay.hscroll.is_some(), "the columns overflow");
    assert!(type_ahead(&mut sv, 'z'));
    assert_eq!(sv.selection.focus, Some(18));
    follow(&mut sv, &lay);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    let (cell, b) = (lay.cells[18], lay.headers[1]);
    assert!(cell.x >= lay.body.x && cell.right() <= lay.body.right());
    assert!(
        b.intersect(&lay.body).x <= cell.x,
        "B's heading runs over the column"
    );
    ensure_visible(&mut sv, 0, &lay);
    let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
    assert_eq!(lay.headers[0].x, lay.body.x, "back to A's heading");
}

#[test]
fn a_band_in_grouped_list_picks_across_groups() {
    let (mut sv, _) = grouped_list();
    let lay = layout(&sv, Rect::new(0, 0, 1000, 120), &ControlMetrics::CLASSIC);
    let (from, to) = (lay.cells[6], lay.cells[7]);
    assert!(to.right() < lay.body.right(), "B's first column shows");
    let mut m = MarqueeDrag::press(&sv, &lay, (from.x + 2, lay.body.y + 2), false);
    let (text, px) = rend();
    m.motion(&mut sv, &lay, (to.x + 4, from.y + 4), &text, px);
    m.release(&mut sv);
    assert!(
        sv.selection.is(6) && sv.selection.is(7) && !sv.selection.is(0),
        "from over A's heading to B: the last of A and the first of B"
    );
}

#[test]
fn a_group_title_widens_its_last_column_until_it_fits() {
    let (sv, r) = grouped_list();
    let names = vec![20; 20];
    let plain = layout_titled(&sv, r, &ControlMetrics::CLASSIC, &names, &[]);
    let titled = layout_titled(&sv, r, &ControlMetrics::CLASSIC, &names, &[140, 10]);
    assert_eq!(
        titled.headers[1].width, plain.headers[1].width,
        "B's title fits already"
    );
    let need = listview::GROUP_TEXT_X + 140 + LIST_COL_GAP;
    assert!(plain.headers[0].width < need);
    assert_eq!(titled.headers[0].width, need, "A's columns make room");
    assert_eq!(
        titled.cells[0].width, plain.cells[0].width,
        "A's first column keeps its width"
    );
}

#[test]
fn a_scrolled_list_keeps_a_group_title_at_the_left_edge() {
    use crate::access::{ROOT, Tree};
    let cm = ControlMetrics::CLASSIC;
    let (sv, r) = scrolled_list_sample(&cm);
    let lay = layout(&sv, r, &cm);
    let (files, body) = (lay.headers[1], lay.body);
    assert!(
        lay.cells[2].x < body.x && lay.cells[2].right() > body.x,
        "Files' first column is half off the left edge"
    );
    assert_eq!(
        (files.x, files.right()),
        (body.x, lay.cells[5].right()),
        "Files' heading runs from the left edge to the end of its columns"
    );
    assert!(
        lay.headers[0].is_empty(),
        "Folders' heading leaves with its column"
    );
    assert_eq!(
        cell_hit(&sv, &lay, body.x + 20, files.y + 5),
        Hit::Background
    );

    let (text, px) = rend();
    let cs = ColorScheme::default();
    let mut c = Canvas::new(r.width as u32, r.height as u32);
    draw(&mut c, &text, &classic_paint(&cs, 1), &sv, &lay, None, px);
    let x0 = body.x + listview::GROUP_TEXT_X;
    let ink = (x0..x0 + 8)
        .flat_map(|x| (files.y..files.y + 16).map(move |y| (x, y)))
        .any(|(x, y)| c.get(x, y) == cs.window_text.argb());
    assert!(ink, "the title's first letter sits at the left edge");

    let mut tree = Tree::window("", (r.width, r.height));
    access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
    let group = tree.find(Role::Group, "Files").expect("the Files group");
    let top = tree.get(group).unwrap().bounds().expect("bounds").y0;
    assert_eq!(
        top,
        f64::from(files.y),
        "the Files group takes in its heading"
    );
}

#[test]
fn a_reader_hears_each_group_by_its_title() {
    use crate::access::{ROOT, Tree};
    let (text, px) = rend();
    let r = Rect::new(0, 0, 640, 480);
    for mode in [Mode::Details, Mode::Icons, Mode::Tiles, Mode::List] {
        let sv = sample(mode, true);
        let lay = layout(&sv, r, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("", (640, 480));
        access(&sv, &lay, &text, px, &mut tree, ROOT, "view", "Folder");
        let list = tree.find(Role::ListBox, "Folder").unwrap();
        let files = sv.entries[2].name.as_str();
        let option = tree.find(Role::ListBoxOption, files).unwrap();
        let group = tree.find(Role::Group, "Files").expect("the Files group");
        let names = |g| {
            (tree.get(g).unwrap().children().iter())
                .map(|&c| tree.get(c).unwrap().label().unwrap_or_default().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(group),
            ["hills.jpg", "notes.txt", "report.odt", "setup.exe"],
            "{mode:?}"
        );
        let folders = tree
            .find(Role::Group, "Folders")
            .expect("the Folders group");
        assert_eq!(names(list), ["Folders", "Files"], "{mode:?}");
        assert_eq!(names(folders), ["My Music", "My Pictures"], "{mode:?}");
        assert_eq!(
            crate::access::heard_place(&tree, option),
            (Some(3), Some(6)),
            "{mode:?}: the place in the whole folder"
        );
        let top = tree.get(group).unwrap().bounds().expect("bounds").y0;
        assert_eq!(
            top,
            f64::from(lay.headers[1].y),
            "{mode:?}: the Files group takes in its header"
        );
    }
}

#[test]
fn a_rename_box_and_the_labels_keep_accents_over_capitals_in_every_mode() {
    use crate::interface::Interface;
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass]
        .map(|i| (i, crate::interfaces::theme_for(i)));
    let mut got = Vec::new();
    for mode in [
        Mode::Details,
        Mode::Icons,
        Mode::Tiles,
        Mode::Thumbnails,
        Mode::List,
    ] {
        for selected in [true, false] {
            let mut sv = ShellView {
                mode,
                entries: ["Ünnepi Őr", "Őszi Ária", "Éva"].map(entry).into(),
                ..Default::default()
            };
            sv.selection.set_only(Some(1));
            sv.edit = Some((1, TextEdit::new("Őszi Ária", selected)));
            let drawn = |theme: &Theme, s: i32| {
                let text = TextRenderer::load(&theme.fonts);
                let r = Rect::new(0, 0, theme.text.len(400), theme.text.len(170));
                let lay = layout(&sv, r, &theme.controls());
                let mut c = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
                let px = theme.fonts.size_px * s as u32;
                draw(&mut c, &text, &theme.scaled(s).paint(), &sv, &lay, None, px);
                c
            };
            let name = format!("{mode:?} {}", if selected { "selected" } else { "caret" });
            for (look, h) in crate::pins::keeps_tall_ink(&looks, drawn) {
                got.push((format!("{name} {look} 100%"), h));
            }
            let big = crate::interfaces::theme_for(Interface::Classic).with_text_size(125);
            for s in [1, 2] {
                got.push((
                    format!("{name} Classic {s} 125%"),
                    crate::pins::fnv(&drawn(&big, s)),
                ));
            }
        }
    }
    crate::pins::check("controls/shellview_rename_accents", &got);
}

#[test]
fn a_grid_rename_box_keeps_the_name_on_its_label_at_grown_text() {
    let mut risen = false;
    // Stacked marks in DejaVu Sans reach past the line at 200%; the font's own accents do not.
    let name = "A\u{30a}\u{301}\u{302} Ấp";
    for size in [125, 150, 200] {
        let classic = crate::interfaces::theme_for(crate::interface::Interface::Classic);
        let mut theme = classic.with_text_size(size);
        theme.fonts.family = vec!["DejaVu Sans".into()];
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        for mode in [Mode::Tiles, Mode::Thumbnails] {
            let sv = ShellView {
                mode,
                entries: ["Ünnepi Őr", name].map(entry).into(),
                edit: Some((1, TextEdit::new(name, true))),
                ..Default::default()
            };
            let lay = layout(&sv, Rect::new(0, 0, 600, 400), &theme.controls());
            let ed = &sv.edit.as_ref().unwrap().1;
            let el = super::rename::grid_box(&sv, &lay, 1, ed, &text, px).unwrap();
            let label = label_rect(&sv, &lay, 1, &text, px);
            let at = format!("{mode:?} at {size}%");
            assert_eq!(
                el.lines[0].y, label.y,
                "{at}: the name stays where its label was"
            );
            risen |= el.rect.y < label.y - 2;
        }
    }
    assert!(risen, "a box reaches up past an accent at some size");
}
