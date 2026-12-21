use super::draw::{centred, draw_band};
use super::layout::{
    ARROW_SPACE, BANNER_PAD, BORDER, ICON_X, RIGHT_PAD, ROOT_RIGHT_PAD, SEPARATOR_H, TEXT_X,
};
use super::*;
use crate::access::{self, Tree};
use crate::controls::hosted::{Anchor, Spot};
use crate::text::Align;

fn th(m: &Metrics) -> Theme {
    Theme {
        metrics: m.clone(),
        ..Theme::default()
    }
}

fn wide_metrics() -> Metrics {
    Metrics {
        menu_width: 180,
        startmenu_width: 232,
        ..Metrics::default()
    }
}

pub(super) fn wide_theme() -> Theme {
    Theme {
        metrics: wide_metrics(),
        ..Theme::default()
    }
}
use crate::anim::{Unroll, UnrollFrom};
use crate::interface::Interface;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::{FontConfig, Metrics, Theme};

impl MenuItem {
    fn label_for_test(&self) -> String {
        match self {
            MenuItem::Entry { label, .. } => label.clone(),
            MenuItem::Separator | MenuItem::Heading(_) => String::new(),
        }
    }
}

fn items() -> Vec<MenuItem> {
    vec![
        MenuItem::entry("Terminal"),
        MenuItem::Separator,
        MenuItem::entry("Shut Down..."),
    ]
}

#[test]
fn expand_label_fills_in_the_user() {
    assert_eq!(expand_label("&Log Off {user}...", "jan"), "&Log Off jan...");
    assert_eq!(expand_label("&Run...", "jan"), "&Run...");
}

#[test]
fn context_style_uses_context_menu_metrics() {
    let m = wide_metrics();
    let plain = |label: &str| MenuItem::entry(label);
    let items = vec![plain("Open"), MenuItem::Separator, plain("Delete")];
    let style = MenuStyle::context_for(&wide_theme(), &items);
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
    assert_eq!(l.rows[0].height, 17);
    assert_eq!(l.rows[1].height, 9);
    assert_eq!(l.rows[2].y, BORDER + 17 + 9);
    assert_eq!(l.text_x, 17);
    assert_eq!(l.height, 2 * BORDER + 17 + 9 + 17);
    let mut with_icon = items.clone();
    if let MenuItem::Entry { icon, .. } = &mut with_icon[0] {
        *icon = Some(Canvas::new(16, 16));
    }
    let style = MenuStyle::context_for(&wide_theme(), &with_icon);
    let l = MenuLayout::compute_styled(&style, &with_icon, usize::MAX);
    assert_eq!(l.rows[0].height, 19);
    assert_eq!(l.rows[1].height, 9);
    assert_eq!(l.text_x, 28);
    assert_eq!(l.icon_x, 6);
    assert_eq!(l.scaled(2).icon_x, 12);
    let mut with_glyph = items.clone();
    if let MenuItem::Entry { glyph, .. } = &mut with_glyph[2] {
        *glyph = Some(MenuGlyph::Close);
    }
    let l = MenuLayout::compute_styled(
        &MenuStyle::context_for(&wide_theme(), &with_glyph),
        &with_glyph,
        usize::MAX,
    );
    assert_eq!(l.rows[0].height, 19);
    assert_eq!(l.text_x, 22);
    assert_eq!(l.icon_x, 2);
    let sub = MenuLayout::compute_styled(&MenuStyle::submenu(&th(&m)), &items, usize::MAX);
    assert_eq!(sub.rows[0].height, m.menu_item_height);
    assert_eq!(sub.rows[1].height, SEPARATOR_H);
}

#[test]
fn a_menu_level_names_its_rows_and_focuses_the_highlighted_one() {
    let items = vec![
        MenuItem::entry("Programs").submenu(true),
        MenuItem::Separator,
        MenuItem::entry("Run..."),
    ];
    let lay = MenuLayout::compute(&wide_metrics(), &items);
    let rect = Rect::new(10, 20, lay.width, lay.height);
    let mut t = Tree::window("", (400, 300));
    let (menu, rows, hot) = access_menu(
        &mut t,
        access::ROOT,
        0,
        &items,
        &lay,
        rect,
        Some(2),
        Some(0),
    );
    assert_eq!(rows[1], menu, "a separator row maps to its menu");
    assert_eq!(hot, Some(rows[2]), "the highlighted row has the focus");
    let run = t.get(rows[2]).unwrap();
    assert_eq!(run.label(), Some("Run..."));
    assert_eq!(
        run.bounds().unwrap().y0,
        f64::from(lay.rows[2].y + 20),
        "rows sit at the menu's corner"
    );
    let programs = t.get(rows[0]).unwrap();
    assert_eq!(programs.is_expanded(), Some(true), "its submenu is open");
}

#[test]
fn a_row_that_opens_a_submenu_is_a_menu_holding_the_submenus_rows() {
    use access::accesskit::Role;
    let items = vec![MenuItem::entry("Programs").submenu(true)];
    let sub = vec![MenuItem::entry("Notepad")];
    let lay = MenuLayout::compute(&wide_metrics(), &items);
    let sub_lay = MenuLayout::compute(&wide_metrics(), &sub);
    let rect = Rect::new(0, 0, lay.width, lay.height);
    let mut t = Tree::window("", (400, 300));
    let (_, rows, _) = access_menu(&mut t, access::ROOT, 0, &items, &lay, rect, None, Some(0));
    let (menu, sub_rows, hot) =
        access_menu(&mut t, rows[0], 1, &sub, &sub_lay, rect, Some(0), None);
    let programs = t.get(rows[0]).unwrap();
    assert_eq!(programs.role(), Role::Menu);
    assert_eq!(menu, rows[0], "the row stands for its submenu");
    assert_eq!(programs.children(), [sub_rows[0]]);
    assert_eq!(hot, Some(sub_rows[0]));
    assert_eq!(t.get(sub_rows[0]).unwrap().role(), Role::MenuItem);
}

#[test]
fn access_key_is_the_mnemonic_or_first_letter() {
    let (label, mnemonic) = split_mnemonic("Sear&ch");
    let searched = MenuItem::entry(label).mnemonic(mnemonic);
    assert_eq!(searched.access_key(), Some('c'));
    assert_eq!(MenuItem::entry("Run...").access_key(), Some('r'));
    assert_eq!(MenuItem::entry("...").access_key(), None);
    assert_eq!(MenuItem::Separator.access_key(), None);
    let items = vec![
        MenuItem::entry("Programs"),
        MenuItem::Separator,
        MenuItem::entry("Printers"),
        searched,
    ];
    let rows = |key| rows_for_key(&items, key).collect::<Vec<_>>();
    assert_eq!(rows('P'), vec![0, 2]);
    assert_eq!(rows('c'), vec![3]);
    assert!(rows('z').is_empty());
}

#[test]
fn a_keyless_row_takes_no_first_letter_and_others_keep_theirs() {
    let (label, mnemonic) = split_mnemonic("&Open");
    let open = MenuItem::entry(label).mnemonic(mnemonic);
    let items = vec![MenuItem::entry("Office"), open.clone()];
    let rows = |items: &[MenuItem], key| rows_for_key(items, key).collect::<Vec<_>>();
    assert_eq!(
        rows(&items, 'o'),
        vec![0, 1],
        "an unmarked row keeps its first letter next to a marked one"
    );
    let items = vec![MenuItem::entry("Office").keyless(true), open];
    assert_eq!(items[0].access_key(), None);
    assert_eq!(rows(&items, 'o'), vec![1]);
}

#[test]
fn step_selection_wraps_and_skips_separators() {
    let mut items = items(); // Terminal, ---, Shut Down...
    assert_eq!(step_selection(&items, None, 1, KeyStops::Enabled), Some(0));
    assert_eq!(step_selection(&items, None, -1, KeyStops::Enabled), Some(2));
    assert_eq!(
        step_selection(&items, Some(0), 1, KeyStops::Enabled),
        Some(2)
    );
    assert_eq!(
        step_selection(&items, Some(2), 1, KeyStops::Enabled),
        Some(0)
    );
    assert_eq!(
        step_selection(&items, Some(0), -1, KeyStops::Enabled),
        Some(2)
    );
    if let MenuItem::Entry { enabled, .. } = &mut items[2] {
        *enabled = false;
    }
    assert_eq!(
        step_selection(&items, Some(0), 1, KeyStops::Enabled),
        Some(0)
    );
    assert_eq!(
        step_selection(&[MenuItem::Separator], None, 1, KeyStops::Enabled),
        None
    );
}

#[test]
fn relisted_rows_close_up_open_up_and_the_hover_keeps_its_entry() {
    let m = Metrics::default();
    let (a, b, c) = (
        MenuItem::entry("a.txt"),
        MenuItem::entry("b.txt"),
        MenuItem::entry("c.txt"),
    );
    let launch = MenuItem::entry("Launch");
    let mut items = vec![a.clone(), b.clone(), MenuItem::Separator, launch.clone()];
    let mut layout = MenuLayout::compute(&m, &items);
    let mut hovered = Some(1);
    let new = vec![c.clone(), a.clone(), b.clone(), MenuItem::Separator, launch];
    let column = layout.column_width;
    relist(
        &mut items,
        &mut layout,
        &mut hovered,
        &["a", "b", "-", "L"],
        &["c", "a", "b", "-", "L"],
        new.clone(),
        column,
    );
    assert_eq!(items, new);
    assert_eq!(layout, MenuLayout::compute(&m, &items));
    assert_eq!(hovered, Some(2), "b.txt kept the hover a row down");

    let column = layout.column_width;

    relist(
        &mut items,
        &mut layout,
        &mut hovered,
        &["c", "a", "b", "-", "L"],
        &["c", "a", "-", "L"],
        vec![c, a, MenuItem::Separator, MenuItem::entry("Launch")],
        column,
    );
    assert_eq!(layout, MenuLayout::compute(&m, &items));
    assert_eq!(hovered, Some(3), "b.txt went: Launch slid into its place");

    let column = layout.column_width;

    relist(
        &mut items,
        &mut layout,
        &mut hovered,
        &["c", "a", "-", "L"],
        &["E"],
        vec![MenuItem::entry("(Empty)").enabled(false)],
        column,
    );
    assert_eq!(layout, MenuLayout::compute(&m, &items));
    assert_eq!(hovered, None, "(Empty) takes no hover");
}

#[test]
fn a_relisted_row_keeps_its_item_and_the_width_stays() {
    let m = Metrics::default();
    let style = MenuStyle::compact(&m);
    let wide = MenuStyle {
        width: style.width + 40,
        ..style
    };
    let iconed = MenuItem::entry("a.txt").icon(Some(Canvas::new(1, 1)));
    let mut items = vec![iconed.clone()];
    let mut layout = MenuLayout::compute_styled(&wide, &items, usize::MAX);
    let mut hovered = None;
    let column = layout.column_width;
    relist(
        &mut items,
        &mut layout,
        &mut hovered,
        &["a"],
        &["b", "a"],
        vec![MenuItem::entry("b.txt"), MenuItem::entry("a.txt")],
        column,
    );
    assert_eq!(items, [MenuItem::entry("b.txt"), iconed]);
    assert_eq!(
        layout,
        MenuLayout::compute_styled(&wide, &items, usize::MAX)
    );
}

#[test]
fn a_relisted_longer_name_widens_the_menu_as_an_open_would() {
    let m = Metrics {
        menu_width: 180,
        ..wide_metrics()
    };
    let text = TextRenderer::load(&FontConfig::default());
    let style = MenuStyle::submenu(&th(&m));
    let short = vec![MenuItem::entry("a.txt")];
    let mut items = short.clone();
    let mut layout =
        MenuLayout::compute_styled(&style.fit(&text, &items, 11, 640), &items, usize::MAX);
    let mut hovered = None;
    let long = vec![
        MenuItem::entry(format!("{}.txt", "x".repeat(40))),
        MenuItem::entry("a.txt"),
    ];
    let column = layout.fit_column(&text, &long, 11, 640);
    relist(
        &mut items,
        &mut layout,
        &mut hovered,
        &["a"],
        &["x", "a"],
        long.clone(),
        column,
    );
    let opened = MenuLayout::compute_styled(&style.fit(&text, &long, 11, 640), &long, usize::MAX);
    assert!(
        opened.width > m.menu_width,
        "the long name needs a wider menu"
    );
    assert_eq!(layout, opened);

    let column = layout.fit_column(&text, &short, 11, 640);
    relist(
        &mut items,
        &mut layout,
        &mut hovered,
        &["x", "a"],
        &["a"],
        short,
        column,
    );
    assert_eq!(
        layout.width, opened.width,
        "a relist never narrows the menu"
    );
}

#[test]
fn underline_sits_under_the_mnemonic_only_in_keyboard_mode() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let (label, mnemonic) = split_mnemonic("Sear&ch");
    let items = vec![MenuItem::entry(label).mnemonic(mnemonic)];
    let l = MenuLayout::compute(&theme.metrics, &items);
    let size = theme.fonts.size_px;
    let r = l.rows[0];
    let text_rect = Rect::new(r.x + l.text_x, r.y, r.width - l.text_x, r.height);
    let baseline = text.baseline(text_rect, false, size).unwrap();
    let (dx, w) = text.span("Search", 4, false, size);
    assert!(w > 0);
    let fg = theme.colors.menu_text.argb();
    for keyboard in [false, true] {
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(&mut c, &theme, &text, &l, &items, None, "", keyboard);
        let row: Vec<u32> = (0..w)
            .map(|i| c.get(text_rect.x + dx + i, baseline + 1))
            .collect();
        assert_eq!(
            row.iter().all(|&p| p == fg),
            keyboard,
            "keyboard={keyboard}"
        );
        assert_ne!(c.get(text_rect.x + dx - 1, baseline + 1), fg);
    }
}

#[test]
fn underline_is_dropped_when_the_ellipsis_cuts_the_mnemonic() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let label = "Averylongapplicationnamethatcannotfit";
    let underlined = |m: usize| {
        let items = vec![MenuItem::entry(label).mnemonic(Some(m))];
        let mut l = MenuLayout::compute(&theme.metrics, &items);
        l.width = 90;
        l.rows[0].width = 90 - 2 * BORDER;
        let draw = |keyboard| {
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            draw_menu(&mut c, &theme, &text, &l, &items, None, "", keyboard);
            c
        };
        let (plain, keyed) = (draw(false), draw(true));
        (0..l.height).any(|y| (0..l.width).any(|x| plain.get(x, y) != keyed.get(x, y)))
    };
    let text_x = MenuLayout::compute(&theme.metrics, &[MenuItem::entry(label)]).text_x;
    let width = 90 - 2 * BORDER - text_x;
    let shown = text.ellipsize(label, width - ARROW_SPACE, false, theme.fonts.size_px);
    let kept = shown.text.chars().count() - 3;
    assert!(kept > 0);
    for m in 0..label.chars().count() {
        assert_eq!(underlined(m), m < kept, "access key at char {m}");
    }
}

#[test]
fn a_label_narrower_than_its_dots_draws_the_dots_that_fit_without_an_underline() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let size = theme.fonts.size_px;
    let items = vec![MenuItem::entry("Open").mnemonic(Some(0))];
    let mut l = MenuLayout::compute(&theme.metrics, &items);
    let text_w = text.measure("..", false, size);
    l.rows[0].width = l.text_x + ARROW_SPACE + text_w;
    l.width = l.rows[0].width + 2 * BORDER;
    assert_eq!(text.ellipsize("Open", text_w, false, size), "..");
    let draw = |keyboard| {
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(&mut c, &theme, &text, &l, &items, None, "", keyboard);
        c
    };
    let (plain, keyed) = (draw(false), draw(true));
    let r = l.rows[0];
    let fg = theme.colors.menu_text.argb();
    let dots = (r.y..r.bottom())
        .flat_map(|y| (r.x + l.text_x..r.x + l.text_x + text_w).map(move |x| (x, y)))
        .filter(|&(x, y)| plain.get(x, y) == fg)
        .count();
    assert!(dots > 0, "the two dots are drawn");
    for y in 0..l.height {
        for x in 0..l.width {
            assert_eq!(
                keyed.get(x, y),
                plain.get(x, y),
                "no access-key underline at {x},{y}"
            );
        }
    }
}

/// A frame of `items` unrolling from `from` halfway in at scale `s`: the menu and its
/// shadow moved by the frame's shift and cut to its clip, as the compositor's scene shows it.
fn unrolled(theme: &Theme, items: &[MenuItem], from: UnrollFrom, s: i32) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let mut theme = theme.clone();
    theme.metrics.menu_width = 120;
    let theme = &theme;
    let layout = MenuLayout::compute_styled(&MenuStyle::submenu(theme), items, 99);
    let reach = shadow_reach(theme);
    let size = (layout.width + reach, layout.height + reach);
    let frame = Unroll::at(from, size, 0.5);
    let (theme, layout) = (theme.scaled(s), layout.scaled(s));
    let mut menu = Canvas::new(layout.width as u32, layout.height as u32);
    draw_menu(&mut menu, &theme, &text, &layout, items, Some(0), "", false);
    let shadow = draw_menu_shadow(&theme, layout.width, layout.height, i32::MAX);
    let (dx, dy) = (frame.shift.0 * s, frame.shift.1 * s);
    let c = frame.clip;
    let clip = Rect::new(c.x * s + dx, c.y * s + dy, c.width * s, c.height * s);
    let mut out = Canvas::new((size.0 * s) as u32, (size.1 * s) as u32);
    out.blit_over_clipped(dx, dy, &shadow, clip);
    out.blit_over_clipped(dx, dy, &menu, clip);
    out
}

#[test]
fn half_unrolled_menus_at_scale_1_and_2() {
    let items = [
        MenuItem::entry("").submenu(true),
        MenuItem::Separator,
        MenuItem::entry("").checked(true),
        MenuItem::entry(""),
    ];
    let glass = crate::interfaces::theme_with(
        crate::interface::Interface::Glass,
        Default::default(),
        false,
        &Default::default(),
    );
    let mut got = Vec::new();
    for (look, theme) in [("Classic", Theme::default()), ("Glass", glass)] {
        for from in [
            UnrollFrom::Top,
            UnrollFrom::Bottom,
            UnrollFrom::Left,
            UnrollFrom::Right,
        ] {
            for s in [1, 2] {
                let c = unrolled(&theme, &items, from, s);
                let clear = |x: i32, y: i32| c.get(x, y) >> 24 == 0;
                let (w, h) = (c.width as i32, c.height as i32);
                let (near, far) = match from {
                    UnrollFrom::Top => ((w / 4, 0), (w / 4, h - 1)),
                    UnrollFrom::Bottom => ((w / 4, h - 1), (w / 4, 0)),
                    UnrollFrom::Left => ((0, h / 4), (w - 1, h / 4)),
                    UnrollFrom::Right => ((w - 1, h / 4), (0, h / 4)),
                };
                assert!(
                    !clear(near.0, near.1),
                    "{look} {from:?} {s}: the near edge shows menu"
                );
                assert!(
                    clear(far.0, far.1),
                    "{look} {from:?} {s}: the far edge is still empty"
                );
                got.push((format!("{look} {from:?} {s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("menu_unroll", &got);
}

use crate::pins::fnv;

#[test]
fn shadow_fades_outward_and_spares_the_menu() {
    let c = draw_shadow(20, 10, 4);
    assert_eq!((c.width, c.height), (24, 14));
    assert_eq!(c.get(5, 5), 0);
    assert_eq!(c.get(21, 1), 0);
    assert_eq!(c.get(1, 11), 0);
    let alpha = |x: i32, y: i32| c.get(x, y) >> 24;
    assert_eq!(alpha(20, 5), 128);
    assert_eq!(alpha(23, 5), 32);
    assert!(alpha(20, 5) > alpha(21, 5) && alpha(21, 5) > alpha(23, 5));
    assert_eq!(alpha(5, 10), 128);
    assert!(alpha(21, 11) < alpha(21, 5));
    assert_eq!(c.get(20, 5) & 0x00FF_FFFF, 0);
    assert_eq!(draw_shadow(20, 10, 0).get(19, 9), 0);
}

#[test]
fn a_shadow_cut_at_a_floor_keeps_only_the_rows_above_it() {
    let full = draw_shadow(20, 10, 4);
    let c = draw_shadow_above(20, 10, 4, 10);
    assert_eq!((c.width, c.height), (24, 10), "cut at the menu's foot");
    for y in 0..10 {
        for x in 0..24 {
            assert_eq!(c.get(x, y), full.get(x, y), "({x}, {y}) as uncut");
        }
    }
    assert_eq!(
        draw_shadow_above(20, 10, 4, 99),
        full,
        "a floor past the shadow cuts nothing"
    );
}

#[test]
fn a_150_percent_context_menu_grows_its_rows_around_its_labels() {
    let theme = Theme::default().with_text_size(150);
    let items = vec![
        MenuItem::entry("Open"),
        MenuItem::Separator,
        MenuItem::entry("Paste"),
    ];
    let style = MenuStyle::context_for(&theme, &items);
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
    assert_eq!(l.rows[0].height, 24);
    assert_eq!(l.rows[1].height, 9, "separators keep their size");
    assert_eq!(l.height, 2 * BORDER + 24 + 9 + 24);
    crate::pins::fonts();
    let text = TextRenderer::load(&theme.fonts);
    let l = MenuLayout::compute_styled(&style.fit(&text, &items, 17, 400), &items, usize::MAX);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let ink = theme.colors.menu_text.argb();
    for (i, want) in [(0, (6, 22)), (2, (6, 18))] {
        let r = l.rows[i];
        let rows: Vec<i32> = (r.y - 3..r.bottom() + 3)
            .filter(|&y| (r.x..r.right()).any(|x| c.get(x, y) == ink))
            .collect();
        let (top, bottom) = (rows[0] - r.y, rows[rows.len() - 1] - r.y);
        assert_eq!((top, bottom), want, "row {i}'s ink rows");
    }
}

#[test]
fn disabled_text_is_etched_and_long_labels_get_an_ellipsis() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let mut off = MenuItem::entry("Off");
    if let MenuItem::Entry { enabled, .. } = &mut off {
        *enabled = false;
    }
    let items = vec![off];
    let l = MenuLayout::compute(&theme.metrics, &items);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let gray = theme.colors.gray_text.argb();
    let white = theme.colors.button_hilight.argb();
    let r = l.rows[0];
    let text_rect = Rect::new(r.x + l.text_x, r.y, r.width - l.text_x, r.height);
    let mut etched = false;
    let mut whites = 0;
    for y in text_rect.y..text_rect.bottom() {
        for x in text_rect.x..text_rect.right() {
            if c.get(x, y) == white {
                whites += 1;
            }
            if c.get(x, y) == gray && c.get(x + 1, y + 1) == white {
                etched = true;
            }
        }
    }
    assert!(etched && whites > 0);

    let long = MenuItem::entry("A very long application name that cannot fit");
    let items = vec![long];
    let mut l = MenuLayout::compute(&theme.metrics, &items);
    let narrow = 90;
    l.width = narrow;
    for r in &mut l.rows {
        r.width = narrow - 2 * BORDER;
    }
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let mut ref_c = Canvas::new(l.width as u32, l.height as u32);
    let r = l.rows[0];
    let text_rect = Rect::new(
        r.x + l.text_x,
        r.y,
        (r.width - l.text_x - ARROW_SPACE).max(0),
        r.height,
    );
    ref_c.fill_rect(ref_c.bounds(), theme.colors.menu);
    let shown = text.ellipsize(
        "A very long application name that cannot fit",
        text_rect.width,
        false,
        theme.fonts.size_px,
    );
    assert!(shown.text.ends_with("..."));
    text.pinned(shown.lang).draw(
        &mut ref_c,
        text_rect,
        &shown.text,
        false,
        theme.colors.menu_text,
        Align::Left,
        theme.fonts.size_px,
    );
    for y in text_rect.y..text_rect.bottom() {
        for x in text_rect.x..text_rect.right() {
            assert_eq!(c.get(x, y), ref_c.get(x, y), "at {x},{y}");
        }
    }
}

#[test]
fn layout_rows() {
    let m = wide_metrics();
    let l = MenuLayout::compute(&m, &items());
    assert_eq!(l.width, 180);
    assert_eq!(l.rows[0], Rect::new(3, 3, 174, 20));
    assert_eq!(l.rows[1], Rect::new(3, 23, 174, 8));
    assert_eq!(l.rows[2], Rect::new(3, 31, 174, 20));
    assert_eq!(l.height, 3 + 20 + 8 + 20 + 3);
    assert_eq!(l.columns, 1);
}

#[test]
fn compute_columns_wraps_by_count() {
    let m = Metrics {
        menu_width: 180,
        ..wide_metrics()
    };
    let entries: Vec<MenuItem> = (0..5).map(|i| MenuItem::entry(i.to_string())).collect();
    let l = MenuLayout::compute_columns(&m, &entries, 2);
    assert_eq!(l.columns, 3);
    assert_eq!(l.width, 3 * m.menu_width);
    assert_eq!(l.rows[2].x, BORDER + m.menu_width);
    assert_eq!(l.rows[3].x, BORDER + m.menu_width);
    assert_eq!(l.height, 2 * m.menu_item_height + 2 * BORDER);
}

#[test]
fn compute_columns_counts_separators_as_rows() {
    // A separator still ends a column at max_rows, even though its own
    // height differs from an entry's.
    let m = Metrics {
        menu_width: 180,
        ..wide_metrics()
    };
    let items = vec![
        MenuItem::entry("a"),
        MenuItem::Separator,
        MenuItem::entry("b"),
    ];
    let l = MenuLayout::compute_columns(&m, &items, 2);
    assert_eq!(l.columns, 2);
    assert_eq!(l.rows[0].x, BORDER);
    assert_eq!(l.rows[1].x, BORDER);
    assert_eq!(l.rows[2].x, BORDER + m.menu_width);
}

#[test]
fn a_column_holds_the_rows_inside_its_insets() {
    let m = wide_metrics();
    let style = MenuStyle::compact(&m);
    assert_eq!(style.rows_in(2 * BORDER + 3 * m.menu_item_height), 3);
    assert_eq!(style.rows_in(2 * BORDER + 3 * m.menu_item_height - 1), 2);
    assert_eq!(style.rows_in(0), 1);
}

#[test]
fn place_submenu_aligns_row_and_clamps() {
    let usable = Rect::new(0, 0, 800, 600);
    let parent = Rect::new(100, 50, 180, 200);
    let row = Rect::new(103, 90, 174, 20);
    let (x, y) = place_submenu(parent, row, (180, 100), usable);
    assert_eq!((x, y), (parent.right() - 2 * BORDER, row.y - 3));
    let (_, y) = place_submenu(parent, row, (180, 550), usable);
    assert_eq!(y, usable.bottom() - 550);
    let far_right = Rect::new(700, 50, 180, 200);
    let far_row = Rect::new(703, 90, 174, 20);
    let (x, _) = place_submenu(far_right, far_row, (180, 100), usable);
    assert_eq!(x, far_right.x - 180 + 2 * BORDER);
}

#[test]
fn popup_opens_at_the_pointer_and_flips_up_over_the_taskbar() {
    let usable = Rect::new(0, 0, 1920, 1050);
    assert_eq!(place_popup((100, 100), (150, 116), usable), (100, 100));
    assert_eq!(place_popup((120, 1066), (150, 116), usable), (120, 934));
    assert_eq!(place_popup((1900, 100), (150, 116), usable), (1750, 100));
    assert_eq!(place_popup((10, 10), (150, 2000), usable), (10, 0));
}

#[test]
fn a_child_menu_overlaps_its_parent_by_both_borders() {
    const PARENT_X: i32 = 68;
    const PARENT_W: i32 = 127;
    const CHILD_X: i32 = 189;
    const ROW_Y: i32 = 180;
    const CHILD_Y: i32 = 177;
    let usable = Rect::new(0, 0, 792, 573);
    let parent = Rect::new(PARENT_X, 22, PARENT_W, 238);
    let row = Rect::new(parent.x + BORDER, ROW_Y, PARENT_W - 2 * BORDER, 17);
    assert_eq!(
        place_submenu(parent, row, (118, 120), usable),
        (CHILD_X, CHILD_Y)
    );
    assert_eq!(CHILD_X + BORDER, parent.right() - BORDER);
}

#[test]
fn place_submenu_pins_to_usable_left_when_flip_still_overflows() {
    // A submenu wider than the usable area: after flipping left of the
    // parent it would still start left of `usable.x`, so it pins there
    // instead of running off-screen.
    let usable = Rect::new(0, 0, 400, 600);
    let parent = Rect::new(0, 50, 180, 200);
    let row = Rect::new(3, 90, 174, 20);
    let wide_3col = (3 * 180, 300); // three columns, wider than `usable`
    let (x, _) = place_submenu(parent, row, wide_3col, usable);
    assert_eq!(x, usable.x);
}

#[test]
fn open_submenu_wiring_aligns_first_entry_with_programs_row() {
    // Composes a root row layout, the row-to-absolute translation and
    // `place_submenu`; the row must be absolute, not menu-local.
    let m = wide_metrics();
    let root_items = vec![
        MenuItem::entry("Programs"),
        MenuItem::Separator,
        MenuItem::entry("Terminal"),
    ];
    let root_layout = MenuLayout::compute(&m, &root_items);
    let parent = Rect::new(0, 600, root_layout.width, root_layout.height);
    let local_row = root_layout.rows[0]; // the "Programs" row
    assert_eq!(local_row.y, BORDER); // the first row sits right under the border
    let row = Rect::new(
        parent.x + local_row.x,
        parent.y + local_row.y,
        local_row.width,
        local_row.height,
    );

    let apps: Vec<MenuItem> = (0..5).map(|i| MenuItem::entry(format!("app{i}"))).collect();
    let submenu_layout =
        MenuLayout::compute_columns(&m, &apps, MenuStyle::compact(&m).rows_in(720));
    let usable = Rect::new(0, 0, 800, 720);
    let (_, y) = place_submenu(
        parent,
        row,
        (submenu_layout.width, submenu_layout.height),
        usable,
    );
    assert_eq!(y, 600 + BORDER - 3);
}

#[test]
fn hit_skips_separators() {
    let m = wide_metrics();
    let l = MenuLayout::compute(&m, &items());
    assert_eq!(l.hit(50, 10), Some(0));
    assert_eq!(l.hit(50, 26), None);
    assert_eq!(l.hit(50, 40), Some(2));
    assert_eq!(l.hit(-1, 10), None);
    assert_eq!(l.hit(50, 200), None);
}

#[test]
fn hit_uses_kind_not_height() {
    // menu_item_height equal to the separator height must not make
    // entries unclickable or the separator clickable.
    let m = Metrics {
        menu_item_height: 8,
        ..wide_metrics()
    };
    let l = MenuLayout::compute(&m, &items());
    assert_eq!(l.hit(50, l.rows[0].y + 2), Some(0));
    assert_eq!(l.hit(50, l.rows[1].y + 2), None);
}

#[test]
fn compute_with_no_items() {
    let m = wide_metrics();
    let l = MenuLayout::compute(&m, &[]);
    assert_eq!(l.height, 2 * BORDER);
    assert!(l.rows.is_empty());
    assert_eq!(l.hit(5, 5), None);
}

#[test]
fn hovered_row_uses_hilight() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let l = MenuLayout::compute(&theme.metrics, &items());
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items(), Some(2), "", false);
    assert_eq!(c.get(5, l.rows[2].y + 2), theme.colors.hilight.argb());
    assert_eq!(c.get(5, l.rows[0].y + 2), theme.colors.menu.argb());
    assert_eq!(c.get(0, 10), theme.colors.button_face.argb());
    assert_eq!(c.get(1, 10), theme.colors.button_hilight.argb());
}

#[test]
fn a_symbolic_icon_on_a_lit_row_takes_the_rows_ink() {
    use crate::icon::testing::{dark_glyph, drawn_contrast};
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let rows = |icon: Option<Canvas>| {
        vec![
            MenuItem::entry("Search").icon(icon),
            MenuItem::entry("Help"),
        ]
    };
    let drawn = |icon: Option<Canvas>, hovered: Option<usize>| {
        let l = MenuLayout::compute(&theme.metrics, &rows(icon.clone()));
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(&mut c, &theme, &text, &l, &rows(icon), hovered, "", false);
        c
    };
    let glyph = dark_glyph(16, 1);
    for hovered in [None, Some(0)] {
        let contrast = drawn_contrast(&drawn(None, hovered), &drawn(Some(glyph.clone()), hovered));
        assert!(contrast >= 3.0, "lit {hovered:?}: {contrast:.2}");
    }
}

#[test]
fn scaled_layout_doubles_rows() {
    let m = wide_metrics();
    let l = MenuLayout::compute(&m, &items());
    let s = l.scaled(2);
    assert_eq!(s.width, 360);
    assert_eq!(s.height, l.height * 2);
    assert_eq!(s.rows[0], Rect::new(6, 6, 348, 40));
    assert_eq!(s.selectable, l.selectable);
    assert_eq!(s.columns, 1);
}

#[test]
fn hovered_row_at_scale_two() {
    let theme = wide_theme().scaled(2);
    let text = TextRenderer::load(&FontConfig::default());
    let l = MenuLayout::compute(&wide_theme().metrics, &items()).scaled(2);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items(), Some(2), "", false);
    assert_eq!(c.get(10, l.rows[2].y + 4), theme.colors.hilight.argb());
    assert_eq!(c.get(10, l.rows[0].y + 4), theme.colors.menu.argb());
    assert_eq!(c.get(0, 20), theme.colors.button_face.argb());
    assert_eq!(c.get(1, 20), theme.colors.button_face.argb());
    assert_eq!(c.get(2, 20), theme.colors.button_hilight.argb());
    assert_eq!(c.get(3, 20), theme.colors.button_hilight.argb());
    let sep = l.rows[1];
    let y = sep.y + sep.height / 2 - 2;
    assert_eq!(c.get(40, y), theme.colors.button_shadow.argb());
    assert_eq!(c.get(40, y + 1), theme.colors.button_shadow.argb());
    assert_eq!(c.get(40, y + 2), theme.colors.button_hilight.argb());
}

#[test]
fn root_style_reserves_band_and_tall_rows() {
    let m = Metrics {
        startmenu_width: 232,
        ..wide_metrics()
    };
    let style = MenuStyle::root(&th(&m));
    assert_eq!(style.icon_px(), 24);
    assert_eq!(MenuStyle::submenu(&th(&m)).icon_px(), 16);
    let l = MenuLayout::compute_styled(&style, &items(), usize::MAX);
    assert_eq!(l.width, m.startmenu_width);
    assert_eq!(l.band, m.startmenu_band_width);
    assert_eq!(
        l.rows[0],
        Rect::new(
            m.startmenu_band_width + BORDER,
            BORDER,
            m.startmenu_width - m.startmenu_band_width - 2 * BORDER,
            m.startmenu_item_height
        )
    );
    assert_eq!(l.text_x, 42);
    let s = l.scaled(2);
    assert_eq!(s.band, 2 * m.startmenu_band_width);
    assert_eq!(s.text_x, 2 * 42);
    assert_eq!(s.column_width, 2 * l.column_width);
}

#[test]
fn fit_widens_for_long_labels_only() {
    let m = Metrics {
        menu_width: 180,
        ..wide_metrics()
    };
    let text = TextRenderer::load(&FontConfig::default());
    let style = MenuStyle::submenu(&th(&m));
    assert_eq!(style.fit(&text, &items(), 11, i32::MAX).width, m.menu_width);
    let long = vec![MenuItem::entry("x".repeat(80))];
    let wide = style.fit(&text, &long, 11, i32::MAX);
    let label_w = text.measure(&long[0].label_for_test(), false, 11);
    assert_eq!(wide.width, BORDER + TEXT_X + label_w + RIGHT_PAD + BORDER);
    assert!(wide.width > m.menu_width);
    let fitted = MenuStyle::submenu(&Theme::default()).fit(&text, &items(), 11, i32::MAX);
    let longest = items()
        .iter()
        .map(|it| match it {
            MenuItem::Entry { label, .. } => text.measure(label, false, 11),
            MenuItem::Separator | MenuItem::Heading(_) => 0,
        })
        .max()
        .unwrap();
    assert_eq!(fitted.width, BORDER + TEXT_X + longest + RIGHT_PAD + BORDER);
    let root = MenuStyle::root(&Theme::default()).fit(&text, &items(), 11, i32::MAX);
    assert_eq!(
        root.width,
        Metrics::default().startmenu_band_width + BORDER + 42 + longest + ROOT_RIGHT_PAD + BORDER
    );
}

#[test]
fn fit_stops_at_the_max_width_but_keeps_the_minimum() {
    let m = Metrics {
        menu_width: 180,
        ..wide_metrics()
    };
    let text = TextRenderer::load(&FontConfig::default());
    let style = MenuStyle::submenu(&th(&m));
    let long = vec![MenuItem::entry("x".repeat(1000))];
    assert_eq!(style.fit(&text, &long, 11, 640).width, 640);
    assert_eq!(style.fit(&text, &long, 11, 100).width, 180);
}

#[test]
fn band_is_drawn_with_gradient_and_banner() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let l = MenuLayout::compute_styled(&MenuStyle::root(&theme), &items(), usize::MAX);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items(), None, "Reprise", false);
    let cs = &theme.colors;
    assert_eq!(
        c.get(BORDER + 1, l.height - BORDER - 1),
        cs.menu_band.argb()
    );
    assert_eq!(c.get(BORDER + 1, BORDER), cs.menu_band_top.argb());
    let third_up = l.height - BORDER - (l.height - 2 * BORDER) / 3;
    assert_eq!(c.get(BORDER + 1, third_up), cs.gradient_menu_band.argb());
    assert_eq!(c.get(l.rows[0].x, l.rows[0].y), cs.menu.argb());
    let white = cs.menu_band_text.argb();
    let has_text = (BORDER..BORDER + l.band)
        .any(|x| (BORDER..l.height - BORDER).any(|y| c.get(x, y) == white));
    assert!(has_text, "expected banner pixels in the band");
}

/// The Start menu's band and its banner grow with the text size, and the labels start past the
/// grown icons: the banner keeps its ink across the band at every size and at scale 2.
#[test]
fn the_start_band_grows_with_the_text_and_holds_the_banner() {
    crate::pins::fonts();
    let start = vec![
        MenuItem::entry("Programs").submenu(true),
        MenuItem::entry("Documents").submenu(true),
        MenuItem::entry("Settings").submenu(true),
        MenuItem::entry("Run..."),
        MenuItem::Separator,
        MenuItem::entry("Shut Down..."),
    ];
    let (mut sizes, mut cut, mut hashes) = (Vec::new(), Vec::new(), Vec::new());
    for pct in [100, 125, 150, 175, 200] {
        let base = Theme::default().with_text_size(pct);
        let style = MenuStyle::root(&base);
        sizes.push((pct, style.band, style.icon_px(), style.text_x));
        let text = TextRenderer::load(&base.fonts);
        let style = style.fit(&text, &start, base.fonts.size_px, i32::MAX);
        for s in [1, 2] {
            let theme = base.scaled(s);
            let text = text.for_output(s);
            let l = MenuLayout::compute_styled(&style, &start, usize::MAX).scaled(s);
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            let ((), cuts) = crate::pins::clipped_ink(|| {
                draw_menu(
                    &mut c,
                    &theme,
                    text,
                    &l,
                    &start,
                    None,
                    "Reprise Desktop",
                    false,
                );
            });
            cut.extend(
                cuts.into_iter()
                    .filter(|c| c.rows > 0)
                    .map(|c| (pct, s, c.text, c.rows)),
            );
            if pct == 100 || pct == 200 {
                let band = c.copy_rect(Rect::new(
                    l.inset.left,
                    l.inset.top,
                    l.band,
                    l.height - l.inset.top - l.inset.bottom,
                ));
                let hash = crate::pins::fnv(&band);
                hashes.push((format!("{pct}% {s}"), hash));
            }
        }
    }
    assert_eq!(cut, Vec::new(), "(text size, scale, line, ink rows cut)");
    assert_eq!(
        sizes,
        vec![
            (100, 21, 24, 42),
            (125, 27, 27, 45),
            (150, 32, 31, 49),
            (175, 36, 33, 51),
            (200, 42, 37, 55)
        ],
        "(text size, band, icon, label x)"
    );
    crate::pins::check("classic/start_band", &hashes);
}

#[test]
fn a_start_menu_with_no_rows_stands_as_tall_as_its_banner() {
    crate::pins::fonts();
    let banner = "Reprise Desktop";
    let full = vec![MenuItem::entry("Programs"); 8];
    let mut cut = Vec::new();
    for pct in [100, 200] {
        let base = Theme::default().with_text_size(pct);
        let px = base.fonts.size_px;
        let text = TextRenderer::load(&base.fonts);
        let fitted = MenuStyle::root(&base).fit(&text, &[], px, i32::MAX);
        for s in [1, 2] {
            let theme = base.scaled(s);
            let text = text.for_output(s);
            let style = fitted.hold_banner(&theme, text, banner);
            assert_eq!(
                MenuLayout::compute_styled(&style, &full, usize::MAX).height,
                MenuLayout::compute_styled(&fitted, &full, usize::MAX).height,
                "a full menu keeps its rows' height"
            );
            let one = MenuLayout::compute_styled(&style, &items()[..1], usize::MAX);
            for rows in [&[][..], &items()[..1]] {
                let l = MenuLayout::compute_styled(&style, rows, usize::MAX).scaled(s);
                assert_eq!(
                    l.height,
                    one.height * s,
                    "one row or none, the banner sets the height"
                );
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                let ((), cuts) = crate::pins::clipped_ink(|| {
                    draw_menu(&mut c, &theme, text, &l, rows, None, banner, false);
                });
                cut.extend(
                    cuts.into_iter()
                        .map(|c| (pct, s, rows.len(), c.text, c.cols)),
                );
                let white = theme.colors.menu_band_text.argb();
                let band = l.inset.left..l.inset.left + l.band;
                let rows = l.inset.top..l.height - l.inset.bottom;
                let top = rows
                    .into_iter()
                    .find(|&y| band.clone().any(|x| c.get(x, y) == white));
                assert!(
                    top.is_some_and(|y| y >= l.inset.top + base.text.len(BANNER_PAD) * s),
                    "{pct}% scale {s}: the banner's last letter ends a pad under the top, not at {top:?}"
                );
            }
        }
    }
    assert_eq!(
        cut,
        Vec::new(),
        "(text size, scale, rows, line, ink columns cut)"
    );
}

#[test]
fn each_blue_schemes_start_band_pins_at_scale_1_and_2() {
    use crate::blue::Variant;
    let text = TextRenderer::load(&FontConfig::default());
    let mut got = Vec::new();
    for v in Variant::ALL {
        for d in [1, 2] {
            let theme = crate::interfaces::blue_theme(v).scaled(d);
            let style = MenuStyle {
                width: 120 * d,
                ..MenuStyle::root(&theme)
            };
            let l = MenuLayout::compute_styled(&style, &items(), usize::MAX);
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            draw_menu(&mut c, &theme, &text, &l, &items(), None, "", false);
            let (inset, h) = (l.inset, l.height);
            let band = c.copy_rect(Rect::new(
                inset.left,
                inset.top,
                l.band,
                h - inset.top - inset.bottom,
            ));
            let hash = crate::pins::fnv(&band);
            got.push((format!("{v:?} {d}"), hash));
        }
    }
    crate::pins::check("blue/start_band", &got);
}

#[test]
fn entry_constructor_defaults() {
    let e = MenuItem::entry("x");
    assert!(matches!(
        e,
        MenuItem::Entry { ref label, icon: None, enabled: true, checked: false, toggle: false, radio: false, submenu: false, mnemonic: None, shortcut: None, bold: false, glyph: None, enter_only: false, detail: None, detail_unseen: false, keyless: false, shield: false } if label == "x"
    ));
}

#[test]
fn a_detail_set_after_a_note_shows() {
    let e = MenuItem::entry("x")
        .note(Some("a".into()))
        .detail(Some("b".into()));
    assert!(matches!(
        e,
        MenuItem::Entry { ref detail, detail_unseen: false, .. } if detail.as_deref() == Some("b")
    ));
}

#[test]
fn a_check_row_publishes_its_state_checked_or_not() {
    use access::accesskit::{Role, Toggled};
    let r = Rect::new(0, 0, 80, 18);
    let node = |item: MenuItem| access_row(&item, r, false).expect("a node");
    let off = node(MenuItem::entry("Preview pane").checked(false));
    assert_eq!(off.role(), Role::MenuItemCheckBox);
    assert_eq!(off.toggled(), Some(Toggled::False));
    let on = node(MenuItem::entry("Preview pane").checked(true));
    assert_eq!(on.role(), Role::MenuItemCheckBox);
    assert_eq!(on.toggled(), Some(Toggled::True));
    let mut set = MenuItem::entry("Status bar");
    set.set_checked(false);
    assert_eq!(node(set).role(), Role::MenuItemCheckBox);
    let plain = node(MenuItem::entry("Open"));
    assert_eq!(plain.role(), Role::MenuItem);
    assert_eq!(plain.toggled(), None);
    let radio = node(MenuItem::entry("Tiles").radio(true).checked(false));
    assert_eq!(radio.role(), Role::MenuItemRadio);
    assert_eq!(radio.toggled(), Some(Toggled::False));
}

#[test]
fn entry_icon_is_drawn_in_the_gutter() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.icon_size() as u32;
    let mut red = Canvas::new(px, px);
    red.fill_rect(red.bounds(), crate::theme::Color::rgb(255, 0, 0));
    let items = vec![MenuItem::entry("App").icon(Some(red))];
    let l = MenuLayout::compute(&theme.metrics, &items);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let r = l.rows[0];
    assert_eq!(c.get(r.x + ICON_X + 8, r.y + r.height / 2), 0xFFFF_0000);
    assert_eq!(
        c.get(r.x + ICON_X + 16 + 2, r.y + r.height / 2),
        theme.colors.menu.argb()
    );
}

#[test]
fn disabled_entry_uses_gray_text_even_when_hovered() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![MenuItem::entry("Off").enabled(false)];
    let l = MenuLayout::compute(&theme.metrics, &items);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, Some(0), "", false);
    let r = l.rows[0];
    assert_eq!(c.get(r.x + 2, r.y + 2), theme.colors.hilight.argb());
    let gray = theme.colors.gray_text.argb();
    let white = theme.colors.button_hilight.argb();
    let label = (r.x + TEXT_X..r.right()).flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)));
    let (mut has_gray, mut has_white) = (false, false);
    for (x, y) in label {
        has_gray |= c.get(x, y) == gray;
        has_white |= c.get(x, y) == white;
    }
    assert!(has_gray && !has_white, "gray {has_gray} white {has_white}");
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    assert_eq!(c.get(r.x + 2, r.y + 2), theme.colors.menu.argb());
}

#[test]
fn a_hovered_disabled_entry_on_a_dark_scheme_reads_at_2_to_1_on_the_row() {
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![MenuItem::entry("Off").enabled(false)];
    for (name, cs) in crate::schemes::SCHEMES {
        if !crate::classic::widgets::dark_face(cs) {
            continue;
        }
        let theme = Theme {
            colors: cs.clone(),
            ..wide_theme()
        };
        let paint = theme.paint();
        let (lit, ink) = (
            crate::look::widgets::menu_row_lit(&paint),
            crate::look::widgets::menu_row_lit_greyed(&paint),
        );
        let on_row = ink.contrast(lit);
        assert!(
            on_row >= 2.0,
            "{name}: the label is 2:1 on the row, got {on_row:.2}"
        );
        let l = MenuLayout::compute(&theme.metrics, &items);
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(&mut c, &theme, &text, &l, &items, Some(0), "", false);
        let r = l.rows[0];
        let inked =
            (r.x + TEXT_X..r.right()).any(|x| (r.y..r.bottom()).any(|y| c.get(x, y) == ink.argb()));
        assert!(
            inked,
            "{name}: the label inks {:06X}",
            ink.argb() & 0xFF_FFFF
        );
    }
}

#[test]
fn context_menus_fit_their_labels() {
    crate::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let fit = |items: &[MenuItem]| {
        let style =
            MenuStyle::context_for(&theme, items).fit(&text, items, theme.fonts.size_px, i32::MAX);
        MenuLayout::compute_styled(&style, items, usize::MAX)
    };
    let e = MenuItem::entry;
    let view = [
        e("Toolbars").submenu(true),
        e("Status Bar").checked(true),
        e("Explorer Bar").submenu(true),
        MenuItem::Separator,
        e("Thumbnails"),
        e("Tiles").radio(true).checked(true),
        e("Icons"),
        e("List"),
        e("Details"),
        MenuItem::Separator,
        e("Arrange Icons by").submenu(true),
        MenuItem::Separator,
        e("Choose Details..."),
        e("Go To").submenu(true),
        e("Refresh"),
    ];
    assert_eq!(fit(&view).width, 127);
    let arrange = [
        e("Name"),
        e("Size"),
        e("Type"),
        e("Modified"),
        MenuItem::Separator,
        e("Show in Groups").enabled(false),
        e("Auto Arrange"),
        e("Align to Grid").checked(true),
        MenuItem::Separator,
        e("Show Desktop Icons").checked(true),
        e("Lock Web Items on Desktop"),
        e("Run Desktop Cleanup Wizard"),
    ];
    assert_eq!(fit(&arrange).width, 183);
    let icon = || Some(Canvas::new(16, 16));
    let new = [
        e("Folder").icon(icon()),
        e("Shortcut").icon(icon()),
        MenuItem::Separator,
        e("Text Document").icon(icon()),
        e("Compressed (zipped) Folder").icon(icon()),
    ];
    let l = fit(&new);
    assert_eq!((l.width, l.rows[0].height), (199, 19));
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &new, None, "", false);
    let r = l.rows[0];
    let ink = theme.colors.menu_text.argb();
    let first =
        (l.icon_x + 16..r.width).find(|&x| (0..r.height).any(|y| c.get(r.x + x, r.y + y) == ink));
    assert_eq!(first, Some(28), "Folder's first inked column");
}

#[test]
fn a_context_rows_label_inks_17_px_in() {
    const EXPECTED_INK_X: i32 = 17;
    crate::pins::fonts();
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    for (label, top) in [("Properties", 4), ("New", 4), ("List", 4), ("Refresh", 3)] {
        let items = vec![MenuItem::entry(label)];
        let style = MenuStyle::context(&theme, ContextBitmaps::None);
        let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
        let r = l.rows[0];
        let ink = theme.colors.menu_text.argb();
        let inked = |x: i32, y: i32| c.get(r.x + x, r.y + y) == ink;
        let first = (0..r.width).find(|&x| (0..r.height).any(|y| inked(x, y)));
        assert_eq!(first, Some(EXPECTED_INK_X), "{label}'s first inked column");
        let first_row = (0..r.height).find(|&y| (0..r.width).any(|x| inked(x, y)));
        assert_eq!(first_row, Some(top), "{label}'s first inked row");
    }
}

#[test]
fn a_checked_row_inks_its_mark_4_px_in_and_6_down() {
    const EXPECTED_ROW_H: i32 = 17;
    const EXPECTED_INK: (i32, i32) = (4, 6);
    const EXPECTED_MARK: [&str; 7] = [
        "......X", ".....XX", "X...XXX", "XX.XXX.", "XXXXX..", ".XXX...", "..X....",
    ];
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![MenuItem::entry("Lock the Taskbar").checked(true)];
    let style = MenuStyle::context(&theme, ContextBitmaps::None);
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let r = l.rows[0];
    assert_eq!(r.height, EXPECTED_ROW_H);
    let ink = theme.colors.menu_text.argb();
    for y in 0..r.height {
        for x in 0..l.text_x - 2 {
            let (gx, gy) = (x - EXPECTED_INK.0, y - EXPECTED_INK.1);
            let want = (0..7).contains(&gx)
                && (0..7).contains(&gy)
                && EXPECTED_MARK[gy as usize].as_bytes()[gx as usize] == b'X';
            assert_eq!(c.get(r.x + x, r.y + y) == ink, want, "row pixel ({x}, {y})");
        }
    }
}

#[test]
fn a_radio_entry_draws_a_bullet_instead_of_a_check() {
    const ROW_X: i32 = 163;
    const ROW_Y: i32 = 213;
    const ROW_H: i32 = 17;
    const EXPECTED_BULLET_X: i32 = 168;
    const EXPECTED_BULLET_Y: i32 = 218;
    const EXPECTED_BULLET_D: i32 = 6;
    const CHECK_ROW_X: i32 = 284;
    const EXPECTED_CHECK_X: i32 = 288;
    assert_eq!(
        BULLET_X - CHECK_X,
        (EXPECTED_BULLET_X - ROW_X) - (EXPECTED_CHECK_X - CHECK_ROW_X)
    );
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![MenuItem::entry("Tiles").checked(true).radio(true)];
    let style = MenuStyle::context(&theme, ContextBitmaps::None);
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let r = l.rows[0];
    assert_eq!(r.height, ROW_H, "a context menu's rows");
    let ink = theme.colors.menu_text.argb();
    let gutter = Rect::new(r.x, r.y, l.text_x, r.height);
    let cols: Vec<i32> = (gutter.x..gutter.right())
        .filter(|&x| (gutter.y..gutter.bottom()).any(|y| c.get(x, y) == ink))
        .collect();
    let rows: Vec<i32> = (gutter.y..gutter.bottom())
        .filter(|&y| (gutter.x..gutter.right()).any(|x| c.get(x, y) == ink))
        .collect();
    assert_eq!(cols.len(), EXPECTED_BULLET_D as usize);
    assert_eq!(rows.len(), EXPECTED_BULLET_D as usize);
    assert_eq!(cols[0] - r.x, BULLET_X);
    assert_eq!(rows[0] - r.y, EXPECTED_BULLET_Y - ROW_Y);
    assert_eq!(c.get(cols[0], rows[0]), theme.colors.menu.argb());
    assert_eq!(c.get(cols[1], rows[0]), ink);
    for x in &cols {
        assert_eq!(c.get(*x, rows[2]), ink);
    }
    let (gx, gy) = (r.x + CHECK_X, r.y + (r.height - 7) / 2);
    assert_eq!(c.get(gx + 6, gy), theme.colors.menu.argb());
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_menu_radio() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let row = |label: &str, checked: bool, radio: bool| {
        MenuItem::entry(label).checked(checked).radio(radio)
    };
    let items = vec![
        row("Thumbnails", false, true),
        row("Tiles", true, true),
        row("Icons", false, true),
        MenuItem::Separator,
        row("Status Bar", true, false),
    ];
    let style = MenuStyle::context(&theme, ContextBitmaps::None);
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, Some(1), "", false);
    crate::raster::write_preview(&c, "menu-radio-preview.png");
}

pub(super) fn nested_tree() -> MenuTree {
    let arrange = MenuTree::flat(vec![
        MenuItem::item("&Name"),
        MenuItem::item("Si&ze"),
        MenuItem::item("T&ype"),
    ]);
    let mut t = MenuTree::new();
    t.push(MenuItem::item("Status &Bar"));
    t.push_sub(MenuItem::item("Arrange &Icons by"), arrange);
    t.push(MenuItem::Separator);
    t.push(MenuItem::item("R&efresh"));
    t
}

pub(super) fn nested_ctx<'a>(theme: &'a Theme, text: &'a TextRenderer) -> MenuCtx<'a> {
    MenuCtx {
        text,
        theme,
        px: theme.fonts.size_px,
        within: Rect::new(0, 0, 800, 600),
    }
}

pub(super) fn row_point(p: &PopupMenu, lvl: usize, i: usize) -> (i32, i32) {
    let level = &p.levels()[lvl];
    let r = level.layout.rows[i];
    (
        level.origin.0 + r.x + 5,
        level.origin.1 + r.y + r.height / 2,
    )
}

/// The nested chain with its submenu open, from the keyboard.
fn opened_nested(t: &MenuTree, cx: &MenuCtx) -> PopupMenu {
    let mut p = PopupMenu::open(t, (100, 50), cx, true);
    p.key(t, MenuKey::Down, cx);
    p.key(t, MenuKey::Right, cx);
    assert_eq!(p.depth(), 2);
    p
}

#[test]
fn a_hosted_chain_draws_nothing_in_its_window_and_opens_off_the_point_asked() {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let cx = MenuCtx {
        within: Rect::new(0, 0, 120, 80),
        ..nested_ctx(&theme, &text)
    };
    let t = nested_tree();
    let mut p = PopupMenu::open(&t, (100, 70), &cx, false);
    assert_ne!(
        (p.rect().x, p.rect().y),
        (100, 70),
        "pushed inside the window"
    );
    assert_eq!(
        p.spots(),
        [Spot {
            rect: p.rect(),
            anchor: Anchor::Point(100, 70)
        }]
    );
    let drawn = |p: &PopupMenu| {
        let mut c = Canvas::new(300, 200);
        p.draw(&mut c, &theme, &text, false);
        c.pixels.iter().any(|&px| px != 0)
    };
    assert!(drawn(&p));
    p.host();
    assert!(!drawn(&p));
    p.place(0, (100, 70));
    assert_eq!(p.rect().x, 100);
    assert_eq!(p.hit(101, 72), Some((0, None)), "hit where it was put");
}

#[test]
fn levels_drawn_alone_and_stacked_make_the_whole_chain() {
    let text = TextRenderer::load(&FontConfig::default());
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(interface);
        let cx = nested_ctx(&base, &text);
        let t = nested_tree();
        let p = opened_nested(&t, &cx);
        let m = level_shadow(&base);
        for s in [1, 2] {
            let theme = base.scaled(s);
            let mut whole = Canvas::new(800 * s as u32, 600 * s as u32);
            p.draw(&mut whole, &theme, &text, false);
            let mut stacked = Canvas::new(800 * s as u32, 600 * s as u32);
            for (i, level) in p.levels().iter().enumerate() {
                let r = level.rect();
                let mut own = Canvas::new(((r.width + m) * s) as u32, ((r.height + m) * s) as u32);
                p.draw_level(i, (-r.x, -r.y), &mut own, &theme, &text, false);
                stacked.blit_over(r.x * s, r.y * s, &own);
            }
            let off = whole
                .pixels
                .iter()
                .zip(&stacked.pixels)
                .filter(|(a, b)| {
                    a.to_le_bytes()
                        .iter()
                        .zip(b.to_le_bytes())
                        .any(|(x, y)| x.abs_diff(y) > 1)
                })
                .count();
            assert_eq!(
                off, 0,
                "{interface:?} at {s}: no pixel off by more than a rounding step"
            );
        }
    }
}

#[test]
fn a_level_shadow_reaches_as_far_as_the_look_casts_it() {
    assert_eq!(
        level_shadow(&Theme::default()),
        4,
        "Classic and Blue chains reach metrics.menu_shadow"
    );
    let glass = crate::interfaces::theme_for(Interface::Glass);
    assert_eq!(level_shadow(&glass), crate::style::DropShadow::N as i32);
    let mut none = Theme::default();
    none.metrics.menu_shadow = 0;
    assert_eq!(level_shadow(&none), 0, "menu_shadow = 0 casts none");
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(interface);
        assert_eq!(
            level_shadow(&base.scaled(2)),
            level_shadow(&base),
            "{interface:?}: a level's reach is logical px"
        );
        assert_eq!(
            level_shadow(&base) * 2,
            shadow_reach(&base.scaled(2)),
            "{interface:?}: a chain's level reaches as far as the shell's menu shadow"
        );
    }
}

#[test]
fn a_chain_level_casts_the_shells_menu_shadow() {
    let text = TextRenderer::load(&FontConfig::default());
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(interface);
        let cx = nested_ctx(&base, &text);
        let t = nested_tree();
        let p = opened_nested(&t, &cx);
        for s in [1, 2] {
            let theme = base.scaled(s);
            let reach = shadow_reach(&theme);
            for (i, level) in p.levels().iter().enumerate() {
                let r = level.rect();
                let (w, h) = (r.width * s, r.height * s);
                let mut drawn = Canvas::new((w + reach) as u32, (h + reach) as u32);
                p.draw_level(i, (-r.x, -r.y), &mut drawn, &theme, &text, false);
                let mut shell = draw_menu_shadow(&theme, w, h, i32::MAX);
                let mut menu = Canvas::new(w as u32, h as u32);
                draw_menu(
                    &mut menu,
                    &theme,
                    &text,
                    &level.layout.scaled(s),
                    &level.items,
                    level.hovered,
                    "",
                    p.keys,
                );
                shell.blit_over(0, 0, &menu);
                assert!(
                    drawn.pixels == shell.pixels,
                    "{interface:?} at {s}, level {i}: the menu over the shell's menu shadow"
                );
                if interface != Interface::Glass {
                    assert_ne!(
                        drawn.get(w + 1, h / 2) >> 24,
                        0,
                        "{interface:?} at {s}: shadow right of the frame"
                    );
                    assert_ne!(
                        drawn.get(w / 2, h + 1) >> 24,
                        0,
                        "{interface:?} at {s}: shadow below the frame"
                    );
                }
            }
        }
    }
}

#[test]
fn a_placed_level_is_hit_where_it_was_put() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let mut p = opened_nested(&t, &cx);
    let before = row_point(&p, 1, 0);
    p.place(1, (-300, 900));
    assert_eq!(p.levels()[1].origin, (-300, 900));
    assert_ne!(p.hit(before.0, before.1), Some((1, Some(0))));
    let (x, y) = row_point(&p, 1, 0);
    assert_eq!(
        p.hit(x, y),
        Some((1, Some(0))),
        "the moved row takes the point"
    );
    assert_eq!(
        p.click(&t, x, y, &cx),
        MenuAction::Chosen(vec![1, 0]),
        "a press on it picks it"
    );
}

#[test]
fn a_submenu_anchor_puts_the_child_where_place_submenu_does() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let mut p = opened_nested(&t, &cx);
    p.place(0, (400, 50));
    assert_eq!(p.submenu_anchor(0), None, "the root opens at its point");
    let (anchor, dy) = p.submenu_anchor(1).expect("the submenu's anchor");
    let (parent, child) = (p.levels()[0].rect(), p.levels()[1].rect());
    let row = p.levels()[0].layout.rows[1];
    let row_abs = Rect::new(parent.x + row.x, parent.y + row.y, row.width, row.height);
    let size = (child.width, child.height);
    // Anchored on the rect's right end, growing right and down; flipped, on its left end
    // growing left.
    let right = (parent.x + anchor.right(), parent.y + anchor.y + dy);
    let left = (parent.x + anchor.x - child.width, right.1);
    let open = Rect::new(0, 0, 800, 600);
    assert_eq!(right, place_submenu(parent, row_abs, size, open));
    let tight = Rect::new(0, 0, parent.right() + 10, 600);
    assert_eq!(left, place_submenu(parent, row_abs, size, tight));
}

#[test]
fn a_chain_opened_from_the_keyboard_underlines_without_the_hosts_cue() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let drawn = |p: &PopupMenu, cue: bool| {
        let mut c = Canvas::new(800, 600);
        p.draw(&mut c, &theme, &text, cue);
        c.pixels
    };
    let by_pointer = PopupMenu::open(&t, (100, 50), &cx, false);
    assert!(
        drawn(&by_pointer, false) != drawn(&by_pointer, true),
        "pointer: the cue decides"
    );
    let by_key = PopupMenu::open(&t, (100, 50), &cx, true);
    assert!(
        drawn(&by_key, false) == drawn(&by_key, true),
        "keyboard: underlined"
    );
}

#[test]
fn an_open_chain_wears_the_icons_its_tree_swapped_in_and_keeps_its_layout() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let tree = |argb: u32| {
        let mut icon = Canvas::new(16, 16);
        icon.pixels.fill(argb);
        let arrange = MenuTree::flat(vec![
            MenuItem::item("&Name"),
            MenuItem::item("Si&ze"),
            MenuItem::item("T&ype").icon(Some(icon.clone())),
        ]);
        let mut t = MenuTree::new();
        t.push(MenuItem::item("Status &Bar").icon(Some(icon)));
        t.push_sub(MenuItem::item("Arrange &Icons by"), arrange);
        t.push(MenuItem::Separator);
        t.push(MenuItem::item("R&efresh"));
        t
    };
    let mut p = opened_nested(&tree(0), &cx);
    let layouts: Vec<_> = p.levels().iter().map(|l| l.layout.clone()).collect();
    p.wear_icons(&tree(0xff20_40c0));
    let worn = |level: usize, row: usize| match &p.levels()[level].items[row] {
        MenuItem::Entry { icon, .. } => icon.as_ref().map(|c| c.get(8, 8)),
        MenuItem::Separator | MenuItem::Heading(_) => None,
    };
    assert_eq!(worn(0, 0), Some(0xff20_40c0), "the root's row");
    assert_eq!(worn(1, 2), Some(0xff20_40c0), "the open submenu's row");
    assert_eq!(worn(1, 0), None, "a row with no icon keeps none");
    let kept: Vec<_> = p.levels().iter().map(|l| l.layout.clone()).collect();
    assert_eq!(kept, layouts);
}

#[test]
fn a_submenu_opens_on_right_and_closes_on_left() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    assert_eq!((p.depth(), p.hovered()), (1, Some(0)));
    assert_eq!(p.key(&t, MenuKey::Right, &cx), MenuAction::None);
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(p.hovered(), Some(1));
    assert_eq!(p.key(&t, MenuKey::Right, &cx), MenuAction::Redraw);
    assert_eq!(p.depth(), 2);
    assert_eq!(p.hovered(), Some(0), "the child's first row is picked");
    let parent = p.levels()[0].rect();
    let r = p.levels()[0].layout.rows[1];
    let row = Rect::new(parent.x + r.x, parent.y + r.y, r.width, r.height);
    let child = p.levels()[1].rect();
    assert_eq!(
        (child.x, child.y),
        place_submenu(parent, row, (child.width, child.height), cx.within)
    );
    assert_eq!(child.x + BORDER, parent.right() - BORDER);
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(
        p.key(&t, MenuKey::Enter, &cx),
        MenuAction::Chosen(vec![1, 1])
    );
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    p.key(&t, MenuKey::Down, &cx);
    p.key(&t, MenuKey::Right, &cx);
    assert_eq!(p.key(&t, MenuKey::Left, &cx), MenuAction::Redraw);
    assert_eq!(p.depth(), 1);
    assert_eq!(p.key(&t, MenuKey::Left, &cx), MenuAction::None);
    assert_eq!(p.key(&t, MenuKey::Escape, &cx), MenuAction::Close);
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    assert_eq!(p.key(&t, MenuKey::Char('i'), &cx), MenuAction::Redraw);
    assert_eq!(p.depth(), 2);
    assert_eq!(
        p.key(&t, MenuKey::Char('z'), &cx),
        MenuAction::Chosen(vec![1, 1])
    );
}

fn drop_rows(default_enabled: bool) -> Vec<MenuItem> {
    vec![
        MenuItem::item("&Copy Here"),
        MenuItem::item("&Move Here")
            .bold(true)
            .enabled(default_enabled),
        MenuItem::item("Create &Shortcuts Here"),
        MenuItem::Separator,
        MenuItem::item("Cancel"),
    ]
}

#[test]
fn enter_takes_the_highlighted_row_else_the_bold_one() {
    assert_eq!(default_row(&drop_rows(true)), Some(1));
    assert_eq!(enter_row(&drop_rows(true), None), Some(1));
    assert_eq!(enter_row(&drop_rows(true), Some(4)), Some(4));
    assert_eq!(default_row(&drop_rows(false)), None, "a greyed default");
    assert_eq!(enter_row(&drop_rows(false), None), None);
    assert_eq!(enter_row(&items(), None), None, "no bold row");

    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = MenuTree::flat(drop_rows(true));
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    assert_eq!(p.key(&t, MenuKey::Enter, &cx), MenuAction::Chosen(vec![1]));
    assert_eq!(p.hovered(), Some(1), "the default row lights up");
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    p.key(&t, MenuKey::Up, &cx);
    assert_eq!(p.key(&t, MenuKey::Enter, &cx), MenuAction::Chosen(vec![4]));
    let t = MenuTree::flat(drop_rows(false));
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    assert_eq!(p.key(&t, MenuKey::Enter, &cx), MenuAction::Redraw);
    assert_eq!(p.hovered(), None);
}

#[test]
fn glass_arrow_keys_light_greyed_rows_and_enter_on_one_does_nothing() {
    use crate::interface::Interface;
    let edit = || {
        vec![
            MenuItem::item("&Undo").enabled(false),
            MenuItem::Separator,
            MenuItem::item("Cu&t").enabled(false),
            MenuItem::item("&Paste"),
        ]
    };
    let text = TextRenderer::load(&FontConfig::default());
    let t = MenuTree::flat(edit());
    let glass = crate::interfaces::theme_for(Interface::Glass);
    assert_eq!(KeyStops::of(&glass), KeyStops::Entries);
    let cx = nested_ctx(&glass, &text);
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    assert_eq!(
        p.hovered(),
        Some(0),
        "opened from the keys on a greyed Undo"
    );
    assert_eq!(p.key(&t, MenuKey::Enter, &cx), MenuAction::None);
    assert_eq!(p.depth(), 1, "the menu stays open");
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(
        p.hovered(),
        Some(2),
        "Down passes the separator onto a greyed Cut"
    );
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(p.key(&t, MenuKey::Enter, &cx), MenuAction::Chosen(vec![3]));
    let (x, y) = row_point(&p, 0, 2);
    assert_eq!(
        p.click(&t, x, y, &cx),
        MenuAction::None,
        "a click on a greyed row"
    );

    for interface in [Interface::Classic, Interface::Blue] {
        let theme = crate::interfaces::theme_for(interface);
        assert_eq!(KeyStops::of(&theme), KeyStops::Enabled, "{interface:?}");
        let cx = nested_ctx(&theme, &text);
        let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
        assert_eq!(p.hovered(), Some(3), "{interface:?} opens on Paste");
        p.key(&t, MenuKey::Up, &cx);
        assert_eq!(p.hovered(), Some(3), "{interface:?} skips the greyed rows");
    }
}

#[test]
fn enter_opens_a_bold_submenu_row() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let mut t = nested_tree();
    t[1] = t[1].clone().bold(true);
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    assert_eq!(p.key(&t, MenuKey::Enter, &cx), MenuAction::Redraw);
    assert_eq!(p.depth(), 2);
    assert_eq!(p.levels()[0].hovered, Some(1));
    assert_eq!(p.hovered(), Some(0));
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_nested_menu() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let arrange = MenuTree::flat(vec![
        MenuItem::item("&Name"),
        MenuItem::item("Si&ze"),
        MenuItem::item("T&ype"),
        MenuItem::item("Modified"),
    ]);
    let mut view = MenuTree::new();
    view.push(MenuItem::item("&Toolbars"));
    view.push(MenuItem::item("Status &Bar"));
    view.push(MenuItem::Separator);
    view.push_sub(MenuItem::item("Arrange &Icons by"), arrange);
    view.push(MenuItem::Separator);
    view.push(MenuItem::item("R&efresh"));
    let cx = MenuCtx {
        text: &text,
        theme: &theme,
        px: theme.fonts.size_px,
        within: Rect::new(0, 0, 400, 300),
    };
    let mut p = PopupMenu::open(&view, (10, 10), &cx, false);
    p.key(&view, MenuKey::Down, &cx);
    p.key(&view, MenuKey::Down, &cx);
    p.key(&view, MenuKey::Down, &cx);
    p.key(&view, MenuKey::Right, &cx);
    let mut c = Canvas::new(400, 300);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    p.draw(&mut c, &theme, &text, true);
    crate::raster::write_preview(&c, "menu-nested-preview.png");
}

#[test]
fn popup_levels_are_scaled_to_the_theme() {
    let mut theme = wide_theme().scaled(2);
    theme.metrics.menu_shadow = 0;
    let text = TextRenderer::load(&FontConfig::default());
    let mut view = MenuTree::new();
    view.push(MenuItem::item("&Open"));
    view.push(MenuItem::item("E&xit"));
    let cx = MenuCtx {
        text: &text,
        theme: &wide_theme(),
        px: wide_theme().fonts.size_px,
        within: Rect::new(0, 0, 400, 300),
    };
    let p = PopupMenu::open(&view, (10, 10), &cx, false);
    let level = p.levels[0].rect();
    let fill = crate::theme::Color::rgb(1, 2, 3);
    let mut c = Canvas::new(800, 600);
    c.fill_rect(c.bounds(), fill);
    p.draw(&mut c, &theme, &text, false);
    let (far_x, far_y) = (level.right() * 2 - 1, level.bottom() * 2 - 1);
    assert_ne!(
        c.get(far_x, far_y),
        fill.argb(),
        "frame reaches the scaled edge"
    );
    assert_eq!(c.get(far_x + 1, far_y), fill.argb(), "and stops there");
    assert_eq!(
        c.get(20, 20),
        theme.colors.menu.argb(),
        "origin is scaled too"
    );
    assert_eq!(c.get(12, 12), fill.argb());
}

#[test]
fn draw_menu_at_matches_a_blit_of_draw_menu() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![
        MenuItem::item("&Open"),
        MenuItem::Separator,
        MenuItem::item("Pr&operties"),
    ];
    let l = MenuLayout::compute(&theme.metrics, &items);
    let mut local = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut local, &theme, &text, &l, &items, Some(2), "", true);
    let mut copied = Canvas::new(200, 120);
    copied.blit_canvas(13, 7, &local);
    let mut direct = Canvas::new(200, 120);
    draw_menu_at(
        &mut direct,
        (13, 7),
        &theme,
        &text,
        &l,
        &items,
        Some(2),
        "",
        true,
    );
    assert_eq!(direct.pixels, copied.pixels);
}

#[test]
fn submenu_entry_draws_right_arrow() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![MenuItem::entry("More").submenu(true)];
    let l = MenuLayout::compute(&theme.metrics, &items);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let r = l.rows[0];
    let ax = r.right() - ARROW_RIGHT_INSET;
    let ay = r.y + (r.height - 7) / 2;
    assert_eq!(c.get(ax, ay), theme.colors.menu_text.argb());
    assert_eq!(c.get(ax, ay + 6), theme.colors.menu_text.argb());
    assert_eq!(c.get(ax + 3, ay + 3), theme.colors.menu_text.argb());
    assert_eq!(c.get(ax + 3, ay + 2), theme.colors.menu.argb());
}

fn flat_theme(v: crate::blue::Variant) -> Theme {
    let mut t = crate::interfaces::blue_theme(v);
    t.colors.menu_hilight = crate::theme::Color::rgb(0xBB, 0xB7, 0xC7);
    t.colors.hilight = crate::theme::Color::rgb(0xB2, 0xB4, 0xBF);
    t.colors.button_hilight = crate::theme::Color::rgb(0xF0, 0x10, 0x10);
    t
}

fn chrome_rows() -> Vec<MenuItem> {
    vec![
        MenuItem::entry(""),
        MenuItem::entry("").checked(true),
        MenuItem::entry("").checked(true).radio(true),
        MenuItem::Separator,
        MenuItem::entry("").enabled(false),
        MenuItem::entry("").submenu(true),
    ]
}

#[test]
fn a_flat_menu_has_a_one_px_border_a_one_line_separator_and_a_framed_lit_row() {
    let text = TextRenderer::load(&FontConfig::default());
    for v in crate::blue::Variant::ALL {
        let theme = flat_theme(v);
        let cs = &theme.colors;
        let items = vec![
            MenuItem::item("&Toolbars"),
            MenuItem::item("Status &Bar"),
            MenuItem::Separator,
            MenuItem::item("&Details"),
        ];
        let style = MenuStyle::context_for(&theme, &items).fit(&text, &items, 11, 400);
        let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(&mut c, &theme, &text, &l, &items, Some(0), "", false);
        let (w, h) = (l.width, l.height);
        for (x, y) in [
            (0, 0),
            (w - 1, 0),
            (0, h - 1),
            (w - 1, h - 1),
            (0, h / 2),
            (w / 2, 0),
        ] {
            assert_eq!(
                c.get(x, y),
                cs.button_shadow.argb(),
                "{v:?}: border at {x},{y}"
            );
        }
        for (x, y) in [(1, 1), (2, 2), (w - 2, h - 2), (w - 3, h / 2)] {
            assert_eq!(
                c.get(x, y),
                cs.menu.argb(),
                "{v:?}: menu inside the border at {x},{y}"
            );
        }
        let lit = l.rows[0];
        assert_eq!((lit.x, lit.y), (3, 3), "{v:?}: the rows start 3 px in");
        for (x, y) in [(lit.x, lit.y), (lit.right() - 1, lit.bottom() - 1)] {
            assert_eq!(
                c.get(x, y),
                cs.hilight.argb(),
                "{v:?}: the lit row's frame at {x},{y}"
            );
        }
        assert_eq!(
            c.get(lit.x + 1, lit.y + 1),
            cs.menu_hilight.argb(),
            "{v:?}: its fill"
        );
        let sep = l.rows[2];
        assert_eq!(sep.height, 9);
        let y = sep.y + 3;
        assert_eq!(
            c.get(sep.x, y),
            cs.menu.argb(),
            "{v:?}: the line starts a pixel in"
        );
        assert_eq!(
            c.get(sep.x + 1, y),
            cs.button_shadow.argb(),
            "{v:?}: the separator line"
        );
        assert_eq!(
            c.get(sep.right() - 2, y),
            cs.button_shadow.argb(),
            "{v:?}: its last pixel"
        );
        assert_eq!(
            c.get(sep.right() - 1, y),
            cs.menu.argb(),
            "{v:?}: a pixel short"
        );
        for dy in [-1, 1] {
            assert_eq!(
                c.get(sep.x + 5, y + dy),
                cs.menu.argb(),
                "{v:?}: one line, no etch"
            );
        }
    }
}

#[test]
fn a_flat_menus_greyed_label_has_no_etched_copy() {
    crate::pins::fonts();
    let theme = flat_theme(crate::blue::Variant::Blue);
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![
        MenuItem::item("&Delete")
            .enabled(false)
            .shortcut(Some("Del".into())),
    ];
    let style = MenuStyle::context_for(&theme, &items).fit(&text, &items, 11, 400);
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let px = |col: crate::theme::Color| {
        (0..l.width)
            .flat_map(|x| (0..l.height).map(move |y| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == col.argb())
            .count()
    };
    assert!(px(theme.colors.gray_text) > 20, "the label inks gray_text");
    assert_eq!(px(theme.colors.button_hilight), 0, "no etched copy");
}

#[test]
fn blues_start_menu_rows_sit_inside_a_1_px_border() {
    let theme = crate::interfaces::blue_theme(crate::blue::Variant::Blue);
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![
        MenuItem::entry("").submenu(true),
        MenuItem::Separator,
        MenuItem::entry(""),
    ];
    let style = MenuStyle {
        width: 194,
        ..MenuStyle::root(&theme)
    };
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX);
    assert_eq!(l.rows[0], Rect::new(22, 2, 171, 32));
    assert_eq!(l.rows[1], Rect::new(22, 34, 171, 8));
    assert_eq!(l.height, 2 + 32 + 8 + 32 + 1);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
    let cs = &theme.colors;
    assert_eq!(c.get(0, 5), cs.button_shadow.argb(), "the border");
    assert_eq!(c.get(1, 1), cs.menu_band_top.argb(), "the band's top-left");
    assert_eq!(
        c.get(1, l.height - 2),
        cs.menu_band.argb(),
        "the band's bottom-left"
    );
    assert_eq!(c.get(100, 1), cs.menu.argb(), "the row of menu on top");
    let line = |x| c.get(x, 37) == cs.button_shadow.argb();
    assert!(
        !line(23) && line(24) && line(190) && !line(191),
        "separator"
    );
    let ink = |x| (2..34).any(|y| c.get(x, y) == cs.menu_text.argb());
    assert!(!ink(183) && ink(184) && ink(187) && !ink(188), "the arrow");

    let sub = MenuStyle {
        width: 161,
        ..MenuStyle::submenu(&theme)
    };
    let sl = MenuLayout::compute_styled(&sub, &items[..1], usize::MAX);
    assert_eq!(sl.rows[0], Rect::new(1, 1, 159, 20));
    assert_eq!(sl.height, 22);
    let parent = Rect::new(0, 783, l.width, l.height);
    let row = Rect::new(22, 785, 171, 32);
    assert_eq!(
        place_submenu_inset(
            parent,
            row,
            (sl.width, sl.height),
            Rect::new(0, 0, 1920, 1050),
            l.inset.right,
            sl.inset,
        ),
        (192, 784)
    );
}

fn lit_arrow_ink(theme: &Theme, style: MenuStyle, s: i32) -> u32 {
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![MenuItem::entry("").submenu(true)];
    let theme = Theme {
        scale: s,
        ..theme.clone()
    };
    let style = MenuStyle {
        width: 160,
        ..style
    };
    let l = MenuLayout::compute_styled(&style, &items, usize::MAX).scaled(s);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_menu(&mut c, &theme, &text, &l, &items, Some(0), "", false);
    let r = l.rows[0];
    c.get(r.right() - ARROW_RIGHT_INSET * s, centred(&r, 7, s))
}

#[test]
fn a_lit_start_menu_row_keeps_its_arrow_black_under_blue() {
    for v in crate::blue::Variant::ALL {
        let theme = crate::interfaces::blue_theme(v);
        let cs = &theme.colors;
        for s in [1, 2] {
            for style in [MenuStyle::root(&theme), MenuStyle::submenu(&theme)] {
                assert_eq!(
                    lit_arrow_ink(&theme, style, s),
                    cs.menu_text.argb(),
                    "{v:?} s={s}: a Start menu's lit arrow"
                );
            }
            let context = MenuStyle::context(&theme, ContextBitmaps::None);
            assert_eq!(
                lit_arrow_ink(&theme, context, s),
                cs.hilight_text.argb(),
                "{v:?} s={s}: a context menu's lit arrow"
            );
        }
    }
    let classic = wide_theme();
    for style in [MenuStyle::root(&classic), MenuStyle::submenu(&classic)] {
        assert_eq!(
            lit_arrow_ink(&classic, style, 1),
            classic.colors.hilight_text.argb(),
            "Classic's Start menu"
        );
    }
}

#[test]
fn a_start_submenu_draws_the_glass_and_onyx_menu_with_its_gutter() {
    let text = TextRenderer::load(&FontConfig::default());
    let items = [MenuItem::entry("Accessories"), MenuItem::entry("Games")];
    for style in crate::glass::Style::ALL {
        let g = crate::glass::Settings {
            style,
            ..Default::default()
        };
        let base = crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        let ml = base.look.style().and_then(|st| st.menu).unwrap();
        let menu = MenuStyle::submenu(&base);
        assert_eq!(
            menu,
            MenuStyle::context(&base, ContextBitmaps::Icons),
            "{style:?}"
        );
        let room = (i32::MAX, i32::MAX);
        let layout = menu.layout_within(&text, &items, base.fonts.size_px, room);
        for s in [1, 2] {
            let l = layout.scaled(s);
            assert!(l.gutter > 0, "{style:?} s={s}: a gutter");
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            draw_menu(&mut c, &base.scaled(s), &text, &l, &items, None, "", false);
            let r = l.rows[1];
            assert_eq!(
                c.get(r.x + s, r.y + s),
                ml.gutter_fill.argb(),
                "{style:?} s={s}: the gutter's fill"
            );
        }
    }
}

#[test]
fn a_flat_menu_doubles_at_scale_2() {
    let text = TextRenderer::load(&FontConfig::default());
    let items = chrome_rows();
    let draw = |c: &mut Canvas, p: &crate::look::Paint| {
        let theme = Theme::for_draw(p, 11 * p.s as u32);
        let style = MenuStyle::context(&Theme::default(), ContextBitmaps::None);
        let style = MenuStyle { width: 80, ..style };
        let l = MenuLayout::compute_styled(&style, &items, usize::MAX).scaled(p.s);
        draw_menu_at(
            c,
            (2 * p.s, 2 * p.s),
            &theme,
            &text,
            &l,
            &items,
            Some(0),
            "",
            false,
        );
    };
    assert!(crate::look::styled::fixture::blue_doubles_at_paint_scale_2(
        90, 110, draw
    ));
}

#[test]
fn a_level_taller_than_the_screen_wraps_into_columns_inside_it() {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = Theme::default();
    let cx = MenuCtx {
        within: Rect::new(0, 0, 800, 300),
        ..nested_ctx(&theme, &text)
    };
    let t = MenuTree::flat(
        (0..40)
            .map(|i| MenuItem::entry(format!("Window {i}")))
            .collect(),
    );
    let mut p = PopupMenu::open(&t, (10, 200), &cx, true);
    let level = &p.levels()[0];
    let rect = level.rect();
    assert!(rect.height <= 300, "the level is {} px tall", rect.height);
    assert!(
        rect.y >= 0 && rect.bottom() <= 300,
        "the level lies inside within"
    );
    assert!(
        level.layout.columns >= 2,
        "40 rows take more than one column"
    );
    for (i, r) in level.layout.rows.iter().enumerate() {
        let abs = Rect::new(rect.x + r.x, rect.y + r.y, r.width, r.height);
        assert!(
            rect.x <= abs.x
                && abs.right() <= rect.right()
                && rect.y <= abs.y
                && abs.bottom() <= rect.bottom(),
            "row {i} at {abs:?} lies inside {rect:?}"
        );
    }
    let per_col = level
        .layout
        .rows
        .iter()
        .filter(|r| r.x == level.layout.rows[0].x)
        .count();
    assert_eq!(p.hovered(), Some(0));
    for _ in 0..per_col {
        p.key(&t, MenuKey::Down, &cx);
    }
    let first_of_second = p.levels()[0].layout.rows[per_col];
    assert_eq!(p.hovered(), Some(per_col), "Down from column 1's last row");
    assert_eq!(
        first_of_second.y,
        p.levels()[0].layout.rows[0].y,
        "lands on column 2's top row"
    );
    assert!(first_of_second.x > p.levels()[0].layout.rows[0].x);
}

/// Draws a submenu and a context menu with icons in each look at 100-200% text, scale 1 and 2:
/// the icon column grows with the text, each icon stands whole in its row with no label ink on it,
/// and no line's ink is cut. Hashes each menu at 200%.
#[test]
fn menu_icons_grow_with_the_text_and_labels_clear_them() {
    crate::pins::fonts();
    const INK: u32 = 0xFF12_3456;
    let labels = ["Accessories", "Documents", "Games"];
    let (mut sizes, mut cut, mut hashes) = (Vec::new(), Vec::new(), Vec::new());
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 125, 150, 175, 200] {
            let base = crate::interfaces::theme_for(interface).with_text_size(pct);
            let text = TextRenderer::load(&base.fonts);
            let styles = [
                ("submenu", MenuStyle::submenu(&base)),
                ("context", MenuStyle::context(&base, ContextBitmaps::Icons)),
            ];
            for (kind, style) in styles {
                let icon = style.icon_px();
                assert_eq!(icon, base.text.icon(16), "{interface:?} {kind} at {pct}%");
                sizes.push((interface, kind, pct, icon));
                for s in [1, 2] {
                    let mut ic = Canvas::new((icon * s) as u32, (icon * s) as u32);
                    ic.pixels.fill(INK);
                    let mut items: Vec<MenuItem> = (labels.iter())
                        .map(|&l| MenuItem::entry(l).icon(Some(ic.clone())))
                        .collect();
                    items[1] = items[1].clone().submenu(true);
                    let style = style.fit(&text, &items, base.fonts.size_px, i32::MAX);
                    let l = MenuLayout::compute_styled(&style, &items, usize::MAX).scaled(s);
                    let theme = base.scaled(s);
                    let text = text.for_output(s);
                    let mut c = Canvas::new(l.width as u32, l.height as u32);
                    let ((), cuts) = crate::pins::clipped_ink(|| {
                        draw_menu(&mut c, &theme, text, &l, &items, None, "", false);
                    });
                    cut.extend(
                        (cuts.into_iter())
                            .filter(|c| c.rows > 0 || c.cols > 0)
                            .map(|c| (interface, kind, pct, s, c.text)),
                    );
                    let at = format!("{interface:?} {kind} at {pct}% scale {s}");
                    for r in &l.rows {
                        let y = r.y + (r.height - icon * s) / 2;
                        let x = r.x + l.icon_x;
                        assert!(
                            y >= r.y && y + icon * s <= r.bottom(),
                            "{at}: the icon stands in its row"
                        );
                        let row = c.copy_rect(*r);
                        let inked = row.pixels.iter().filter(|&&p| p == INK).count();
                        assert_eq!(
                            inked,
                            (icon * s * icon * s) as usize,
                            "{at}: the icon is whole and no label ink lies on it"
                        );
                        let label = c.copy_rect(Rect::new(x + icon * s, r.y, s, r.height));
                        assert!(
                            label.pixels.iter().all(|&p| p != INK),
                            "{at}: the icon ends at its column"
                        );
                    }
                    if pct == 200 {
                        hashes.push((format!("{interface:?} {kind} {s}"), crate::pins::fnv(&c)));
                    }
                }
            }
        }
    }
    assert_eq!(cut, Vec::new(), "(look, menu, text size, scale, line)");
    let at = |pct| {
        (sizes.iter())
            .filter(|&&(_, _, p, _)| p == pct)
            .map(|&(_, _, _, icon)| icon)
            .collect::<Vec<_>>()
    };
    assert_eq!(at(100), vec![16; 6], "16 px at 100% in every look");
    assert_eq!(at(200), vec![32; 6], "32 px at 200%");
    crate::pins::check("controls/menu_icons_200", &hashes);
}

/// Twenty-four program folders, the second greyed, each with an icon `icon` px square.
fn folders(icon: i32) -> Vec<MenuItem> {
    const INK: u32 = 0xFF3A_6EA5;
    let mut ic = Canvas::new(icon as u32, icon as u32);
    ic.pixels.fill(INK);
    (0..24)
        .map(|i| {
            MenuItem::entry(format!("Folder {i}"))
                .icon(Some(ic.clone()))
                .submenu(i % 3 == 0)
                .enabled(i != 1)
        })
        .collect()
}

/// The two short work areas (logical width, height) a 200% menu wraps in.
const SHORT_ROOMS: [(i32, i32); 2] = [(720, 410), (960, 500)];

/// A Start submenu's and a context menu's style in each look at 200% text.
fn styles_at_200() -> Vec<(String, Theme, MenuStyle)> {
    let mut out = Vec::new();
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(interface).with_text_size(200);
        let styles = [
            ("submenu", MenuStyle::submenu(&theme)),
            ("context", MenuStyle::context(&theme, ContextBitmaps::Icons)),
        ];
        for (kind, style) in styles {
            out.push((format!("{interface:?} {kind}"), theme.clone(), style));
        }
    }
    out
}

#[test]
fn a_menu_taller_than_its_room_wraps_into_columns_that_fit_it() {
    let text = TextRenderer::load(&FontConfig::default());
    for (name, theme, style) in styles_at_200() {
        let items = folders(style.icon_px());
        let px = theme.fonts.size_px;
        for room in SHORT_ROOMS {
            let at = format!("{name} in {room:?}");
            let l = style.layout_within(&text, &items, px, room);
            assert!(l.columns >= 2, "{at}: {} columns", l.columns);
            assert!(
                l.width <= room.0 && l.height <= room.1,
                "{at}: {}x{}",
                l.width,
                l.height
            );
            let first = (0..items.len()).filter(|&i| l.column_of(i) == 0).count();
            assert_eq!(first, l.rows_per_column, "{at}: the first column is full");
            assert_eq!(l.rows_per_column, style.rows_in(room.1), "{at}");
            for (i, r) in l.rows.iter().enumerate() {
                assert!(
                    r.x >= 0 && r.right() <= l.width && r.y >= 0 && r.bottom() <= l.height,
                    "{at}: row {i} at {r:?} in {}x{}",
                    l.width,
                    l.height
                );
            }
        }
        let tall = style.layout_within(&text, &items, px, (720, 2000));
        let one =
            MenuLayout::compute_styled(&style.fit(&text, &items, px, 720), &items, usize::MAX);
        assert_eq!(tall.columns, 1, "{name}: fits in one column");
        assert_eq!(
            (tall.width, tall.height, &tall.rows),
            (one.width, one.height, &one.rows),
            "{name}: a menu that fits is laid out as before"
        );
    }
}

#[test]
fn left_and_right_cross_the_columns_level_with_the_highlight() {
    let text = TextRenderer::load(&FontConfig::default());
    for (name, theme, style) in styles_at_200() {
        let items = folders(style.icon_px());
        let stops = KeyStops::of(&theme);
        for room in SHORT_ROOMS {
            let at = format!("{name} in {room:?}");
            let l = style.layout_within(&text, &items, theme.fonts.size_px, room);
            let per = l.rows_per_column;
            let act = |row, key| key_act_in(&items, &l, Some(row), key, stops);
            // Row 2 is plain, row 3 opens a submenu.
            assert_eq!(
                act(2, MenuKey::Right),
                KeyAct::Select(Some(per + 2)),
                "{at}"
            );
            assert_eq!(act(3, MenuKey::Right), KeyAct::OpenSubmenu(3), "{at}");
            assert_eq!(act(per + 2, MenuKey::Left), KeyAct::Select(Some(2)), "{at}");
            assert_eq!(act(2, MenuKey::Left), KeyAct::CloseSubmenu, "{at}");
            let last = items.len() - 1;
            if l.column_of(last) == l.columns - 1 && !row_has_submenu(&items, last) {
                assert_eq!(act(last, MenuKey::Right), KeyAct::Nothing, "{at}");
            }
            let grey = act(per + 1, MenuKey::Left);
            let want = match stops {
                KeyStops::Entries => 1,
                KeyStops::Enabled => 0,
            };
            assert_eq!(grey, KeyAct::Select(Some(want)), "{at}: past a greyed row");
            assert_eq!(
                act(per - 1, MenuKey::Down),
                KeyAct::Select(Some(per)),
                "{at}: Down runs on into the next column"
            );
            assert_eq!(act(per, MenuKey::Up), KeyAct::Select(Some(per - 1)), "{at}");
        }
    }
}

#[test]
fn a_submenu_in_columns_keeps_left_for_its_columns_and_closes_from_the_first() {
    let text = TextRenderer::load(&FontConfig::default());
    let theme = crate::interfaces::theme_for(Interface::Classic).with_text_size(200);
    let mut t = MenuTree::new();
    t.push_sub(MenuItem::entry("Programs"), MenuTree::flat(folders(32)));
    t.push(MenuItem::entry("Run..."));
    let cx = MenuCtx {
        text: &text,
        theme: &theme,
        px: theme.fonts.size_px,
        within: Rect::new(0, 0, 720, 410),
    };
    let mut p = PopupMenu::open(&t, (0, 0), &cx, true);
    p.key(&t, MenuKey::Right, &cx);
    assert_eq!(p.depth(), 2);
    let per = p.levels()[1].layout.rows_per_column;
    assert!(p.levels()[1].layout.columns >= 2);
    p.key(&t, MenuKey::Down, &cx);
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(p.hovered(), Some(3), "Down passes the greyed row");
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(p.key(&t, MenuKey::Right, &cx), MenuAction::Redraw);
    assert_eq!(
        p.hovered(),
        Some(per + 4),
        "Right crosses to the next column"
    );
    assert_eq!(p.key(&t, MenuKey::Left, &cx), MenuAction::Redraw);
    assert_eq!((p.depth(), p.hovered()), (2, Some(4)), "Left crosses back");
    p.key(&t, MenuKey::Left, &cx);
    assert_eq!(p.depth(), 1, "Left in the first column closes the submenu");
}

#[test]
fn a_menu_in_columns_gives_each_row_its_place_to_a_reader() {
    let text = TextRenderer::load(&FontConfig::default());
    for (name, theme, style) in styles_at_200() {
        let items = folders(style.icon_px());
        let l = style.layout_within(&text, &items, theme.fonts.size_px, SHORT_ROOMS[0]);
        let rect = Rect::new(4, 0, l.width, l.height);
        let mut t = Tree::window("", SHORT_ROOMS[0]);
        let hot = l.rows_per_column + 2;
        let (menu, rows, focus) =
            access_menu(&mut t, access::ROOT, 0, &items, &l, rect, Some(hot), None);
        assert_eq!(focus, Some(rows[hot]), "{name}");
        let b = |id| t.get(id).unwrap().bounds().unwrap();
        let whole = b(menu);
        for (i, &id) in rows.iter().enumerate() {
            let r = b(id);
            assert!(
                r.x0 >= whole.x0 && r.x1 <= whole.x1 && r.y0 >= whole.y0 && r.y1 <= whole.y1,
                "{name}: row {i} {r:?} in {whole:?}"
            );
        }
        let (a, c) = (b(rows[2]), b(rows[hot]));
        assert!(c.x0 >= a.x1 && c.y0 == a.y0, "{name}: {c:?} beside {a:?}");
        let label = format!("Folder {hot}");
        assert_eq!(t.get(rows[hot]).unwrap().label(), Some(label.as_str()));
    }
}

/// A 200% menu of twenty-four folders wrapped into the 720x410 room, in each look at scale 1 and 2.
#[test]
fn a_menu_in_columns_draws_its_columns_whole() {
    crate::pins::fonts();
    let mut hashes = Vec::new();
    let mut cut = Vec::new();
    for (name, base, style) in styles_at_200() {
        let text = TextRenderer::load(&base.fonts);
        for s in [1, 2] {
            let items = folders(style.icon_px() * s);
            let l = style
                .layout_within(&text, &items, base.fonts.size_px, SHORT_ROOMS[0])
                .scaled(s);
            let theme = base.scaled(s);
            let text = text.for_output(s);
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            let hot = Some(l.rows_per_column + 2);
            let ((), cuts) = crate::pins::clipped_ink(|| {
                draw_menu(&mut c, &theme, text, &l, &items, hot, "", false);
            });
            cut.extend(
                (cuts.into_iter())
                    .filter(|c| c.rows > 0)
                    .map(|c| (name.clone(), s, c.text)),
            );
            hashes.push((format!("{name} {s}"), crate::pins::fnv(&c)));
        }
    }
    assert_eq!(cut, Vec::new(), "(menu, scale, line) cut above or below");
    crate::pins::check("controls/menu_columns_200", &hashes);
}

#[test]
fn a_greyed_check_or_bullet_is_etched_in_classic() {
    crate::pins::fonts();
    let items = vec![
        MenuItem::entry("Word Wrap").checked(true).enabled(false),
        MenuItem::entry("Status Bar")
            .radio(true)
            .checked(true)
            .enabled(false),
    ];
    let base = crate::interfaces::theme_for(Interface::Classic);
    let text = TextRenderer::load(&base.fonts);
    let style =
        MenuStyle::context_for(&base, &items).fit(&text, &items, base.fonts.size_px, i32::MAX);
    let mut hashes = Vec::new();
    for s in [1, 2] {
        let l = MenuLayout::compute_styled(&style, &items, usize::MAX).scaled(s);
        let theme = base.scaled(s);
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_menu(
            &mut c,
            &theme,
            text.for_output(s),
            &l,
            &items,
            None,
            "",
            false,
        );
        let (gray, white) = (
            theme.colors.gray_text.argb(),
            theme.colors.button_hilight.argb(),
        );
        for (i, r) in l.rows.iter().enumerate() {
            let gutter = Rect::new(r.x, r.y, l.text_x, r.height);
            let at = |x, y| c.get(gutter.x + x, gutter.y + y);
            let marked: Vec<(i32, i32)> = (0..gutter.height)
                .flat_map(|y| (0..gutter.width).map(move |x| (x, y)))
                .filter(|&(x, y)| at(x, y) == gray)
                .collect();
            assert!(!marked.is_empty(), "row {i} at {s}: the mark is gray_text");
            assert!(
                marked.iter().any(|&(x, y)| at(x + s, y + s) == white),
                "row {i} at {s}: a hilight copy sits one pixel down-right"
            );
        }
        hashes.push((format!("Classic@{s}"), crate::pins::fnv(&c)));
    }
    crate::pins::check("controls/menu_greyed_marks", &hashes);
}

/// A context menu with a check mark, a radio dot and a submenu arrow at 200% text, in each look at
/// scale 1 and 2: the marks and the arrow draw at twice their 100% size, and Classic's 7x7 check
/// mark inks a 14x14 box clear of the label.
#[test]
fn menu_marks_and_arrows_grow_twice_at_200_percent() {
    crate::pins::fonts();
    const INK: u32 = 0xFF00_0000;
    let items = vec![
        MenuItem::entry("Word Wrap").checked(true),
        MenuItem::entry("Status Bar").radio(true).checked(true),
        MenuItem::Separator,
        MenuItem::entry("Zoom").submenu(true),
    ];
    let mut hashes = Vec::new();
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(interface).with_text_size(200);
        let text = TextRenderer::load(&base.fonts);
        let style =
            MenuStyle::context_for(&base, &items).fit(&text, &items, base.fonts.size_px, i32::MAX);
        for s in [1, 2] {
            let l = MenuLayout::compute_styled(&style, &items, usize::MAX).scaled(s);
            let theme = base.scaled(s);
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            draw_menu(
                &mut c,
                &theme,
                text.for_output(s),
                &l,
                &items,
                None,
                "",
                false,
            );
            if interface == Interface::Classic && s == 1 {
                let r = l.rows[0];
                let mark = c.copy_rect(Rect::new(r.x, r.y, l.text_x, r.height));
                let inked: Vec<(i32, i32)> = (0..mark.height as i32)
                    .flat_map(|y| (0..mark.width as i32).map(move |x| (x, y)))
                    .filter(|&(x, y)| mark.get(x, y) == INK)
                    .collect();
                let xs = inked.iter().map(|p| p.0);
                let ys = inked.iter().map(|p| p.1);
                let w = xs.clone().max().unwrap() - xs.min().unwrap() + 1;
                let h = ys.clone().max().unwrap() - ys.min().unwrap() + 1;
                assert_eq!((w, h), (14, 14), "the check mark is 7x7 doubled");
                assert!(
                    inked.iter().all(|p| p.0 < l.text_x - 2),
                    "the mark ends before the label's column"
                );
            }
            hashes.push((format!("{interface:?}@{s}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("controls/menu_marks_200", &hashes);
}

/// A jump list's Recent and Tasks headings in each look at scale 1 and 2: the title inks, a rule
/// runs on past it, the pointer and the arrows pass over it, and a reader hears a heading.
#[test]
fn a_heading_sets_its_title_before_a_rule_and_takes_no_hover_or_key() {
    crate::pins::fonts();
    let mut hashes = Vec::new();
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(interface);
        let text = TextRenderer::load(&base.fonts);
        let style = MenuStyle::context(&base, ContextBitmaps::Icons);
        for s in [1, 2] {
            let side = (style.icon_px() * s) as u32;
            let mut ic = Canvas::new(side, side);
            ic.pixels.fill(0xFF20_70C0);
            let file = |l: &str| MenuItem::entry(l).icon(Some(ic.clone()));
            let items = vec![
                MenuItem::heading("Recent"),
                file("notes.txt"),
                file("todo.txt"),
                MenuItem::heading("Tasks"),
                file("New Window"),
                MenuItem::Separator,
                MenuItem::entry("Notepad"),
                MenuItem::entry("Close window"),
            ];
            let fitted = style.fit(&text, &items, base.fonts.size_px, i32::MAX);
            let l = MenuLayout::compute_styled(&fitted, &items, usize::MAX);
            let at = format!("{interface:?} at {s}");
            let head = l.rows[0];
            let mid = (head.x + head.width / 2, head.y + head.height / 2);
            assert_eq!(l.hit(mid.0, mid.1), None, "{at}: no hover on a heading");
            for stops in [KeyStops::Enabled, KeyStops::Entries] {
                assert_eq!(step_selection(&items, None, 1, stops), Some(1), "{at}");
                assert_eq!(step_selection(&items, Some(2), 1, stops), Some(4), "{at}");
            }
            let node = access_row(&items[3], head, false).expect("a node");
            assert_eq!(node.role(), access::accesskit::Role::Heading, "{at}");
            assert_eq!(node.label(), Some("Tasks"), "{at}");

            let l = l.scaled(s);
            let theme = base.scaled(s);
            let face = text.for_output(s);
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            draw_menu(&mut c, &theme, face, &l, &items, None, "", false);
            let r = l.rows[0];
            let paper = c.get(r.right() - 4 * s, r.y + s);
            let x = r.x + r.width * 3 / 4;
            let ruled = (r.y..r.bottom()).filter(|&y| c.get(x, y) != paper).count() as i32;
            assert!(
                (1..=2 * s).contains(&ruled),
                "{at}: a rule {ruled} rows deep runs past the title"
            );
            let title = Rect::new(r.x + l.text_x, r.y, 20 * s, r.height);
            assert!(
                (title.y..title.bottom())
                    .any(|y| (title.x..title.right()).any(|x| c.get(x, y) != paper)),
                "{at}: the title inks"
            );
            hashes.push((format!("{interface:?} {s}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("controls/menu_headings", &hashes);
}

fn long_programs(n: usize) -> Vec<MenuItem> {
    (1..=n)
        .map(|i| MenuItem::entry(format!("Test Program Number {i:02} With A Long Name")))
        .collect()
}

/// Thirty long labels in a 300x200 room: too wide for columns, so one column that scrolls.
fn scrolling(theme: &Theme, text: &TextRenderer) -> MenuLayout {
    let items = long_programs(30);
    MenuStyle::submenu(theme).layout_within(text, &items, theme.fonts.size_px, (300, 200))
}

#[test]
fn a_folder_too_wide_for_columns_scrolls_in_one_column_with_every_label_whole() {
    let theme = Theme::default().with_text_size(200);
    let text = TextRenderer::load(&theme.fonts);
    let style = MenuStyle::submenu(&theme);
    let size = theme.fonts.size_px;
    let items = long_programs(60);
    let l = style.layout_within(&text, &items, size, (720, 450));
    assert_eq!((l.columns, l.height), (1, 450));
    assert_eq!(l.scroll.map(|sc| sc.first), Some(0));
    assert!(l.shown(0) && !l.shown(59));
    assert_eq!(l.width, style.fit(&text, &items, size, 720).width);
    let short: Vec<_> = (0..60).map(|i| MenuItem::entry(format!("P{i}"))).collect();
    let l = style.layout_within(&text, &short, size, (720, 450));
    assert!(l.columns > 1, "short labels still wrap into columns");
    assert_eq!(l.scroll, None);
}

#[test]
fn a_scrolling_menu_moves_a_row_at_a_time_and_brings_a_row_into_view() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut l = scrolling(&theme, &text);
    let first = |l: &MenuLayout| l.scroll.unwrap().first;
    let last_shown = |l: &MenuLayout| (0..30).rfind(|&i| l.shown(i)).unwrap();
    assert!(!l.can_scroll(ScrollArrow::Up) && l.can_scroll(ScrollArrow::Down));
    assert!(l.scroll_by(1));
    assert_eq!(first(&l), 1);
    assert!(!l.shown(0) && l.shown(1));
    let r = l.rows[0];
    assert_eq!(
        l.hit(r.x + 2, r.y + 2),
        None,
        "a row scrolled away takes no pointer"
    );
    assert!(l.scroll_by(-5));
    assert_eq!(first(&l), 0);
    assert!(!l.scroll_by(-1), "nothing above the first row");
    assert!(l.scroll_by(1000));
    assert!(l.shown(29) && !l.can_scroll(ScrollArrow::Down));
    assert!(l.scroll_to_show(0));
    assert_eq!(first(&l), 0);
    let below = last_shown(&l) + 3;
    assert!(l.scroll_to_show(below));
    assert_eq!(
        last_shown(&l),
        below,
        "it scrolls as little as shows the row"
    );
    assert!(!l.scroll_to_show(below));
    assert_eq!(l.arrow_at(10, 1), Some(ScrollArrow::Up));
    assert_eq!(l.arrow_at(10, l.height - 1), Some(ScrollArrow::Down));
    assert_eq!(l.arrow_at(10, l.height / 2), None);
    let doubled = l.scaled(2);
    assert!(
        (0..30).all(|i| doubled.shown(i) == l.shown(i)),
        "scale 2 shows the same rows"
    );
}

#[test]
fn a_relisted_scrolling_menu_keeps_its_height_and_top_row() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut items = long_programs(30);
    let mut l = scrolling(&theme, &text);
    l.scroll_to(4);
    let (height, width) = (l.height, l.column_width);
    let keys: Vec<usize> = (0..30).collect();
    let more: Vec<usize> = (0..31).collect();
    let mut hovered = None;
    relist(
        &mut items,
        &mut l,
        &mut hovered,
        &keys,
        &more,
        long_programs(31),
        width,
    );
    assert_eq!((l.height, l.scroll.map(|sc| sc.first)), (height, Some(4)));
}

/// A scrolled menu in each look at scale 1 and 2: both arrows inked, the top one greyed once
/// the menu is back at its first row, and only whole rows between them.
#[test]
fn a_scrolling_menu_pins_in_each_look_at_scale_1_and_2() {
    crate::pins::fonts();
    let glass = crate::interfaces::theme_with(
        crate::interface::Interface::Glass,
        Default::default(),
        false,
        &Default::default(),
    );
    let looks = [
        ("Classic", Theme::default()),
        (
            "Blue",
            crate::interfaces::blue_theme(crate::blue::Variant::Blue),
        ),
        ("Glass", glass),
    ];
    let items = long_programs(30);
    let mut got = Vec::new();
    for (look, base) in looks {
        let text = TextRenderer::load(&base.fonts);
        for s in [1, 2] {
            let theme = base.scaled(s);
            let draw = |first: usize| {
                let mut l = scrolling(&base, &text);
                l.scroll_to(first);
                let l = l.scaled(s);
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                draw_menu(
                    &mut c,
                    &theme,
                    &text,
                    &l,
                    &items,
                    Some(first + 1),
                    "",
                    false,
                );
                (l, c)
            };
            let (l, c) = draw(5);
            let band = |c: &Canvas, a| c.copy_rect(l.arrow_rect(a).unwrap());
            for a in [ScrollArrow::Up, ScrollArrow::Down] {
                let b = band(&c, a);
                assert!(
                    b.pixels.iter().any(|&p| p != b.pixels[0]),
                    "{look} {s}: the {a:?} arrow is drawn"
                );
            }
            let (_, top) = draw(0);
            assert_ne!(
                band(&c, ScrollArrow::Up).pixels,
                band(&top, ScrollArrow::Up).pixels,
                "{look} {s}: the up arrow greys at the first row"
            );
            got.push((format!("{look} {s}"), fnv(&c)));
        }
    }
    crate::pins::check("menu_scroll", &got);
}

#[test]
fn a_popup_scrolls_under_its_arrows_by_the_wheel_and_to_a_key_picked_row() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let tree = MenuTree::flat(long_programs(30));
    let cx = MenuCtx {
        text: &text,
        theme: &theme,
        px: theme.fonts.size_px,
        within: Rect::new(0, 0, 300, 200),
    };
    let mut p = PopupMenu::open(&tree, (0, 0), &cx, false);
    let first = |p: &PopupMenu| p.levels()[0].layout.scroll.expect("it scrolls").first;
    let (ox, oy) = p.levels()[0].origin;
    let h = p.levels()[0].layout.height;
    let t0 = std::time::Instant::now();
    assert!(p.motion_at(&tree, ox + 20, oy + h - 2, &cx, t0));
    assert_eq!(
        first(&p),
        1,
        "resting on the down arrow scrolls a row at once"
    );
    assert_eq!(p.due(), Some(t0 + SCROLL_REPEAT));
    assert!(p.settle(t0 + SCROLL_REPEAT));
    assert_eq!(first(&p), 2, "and a row each repeat");
    p.motion_at(&tree, ox + 20, oy + h / 2, &cx, t0 + SCROLL_REPEAT);
    assert_eq!(p.due(), None, "off the arrow it stops");
    assert!(p.wheel(ox + 20, oy + h / 2, -3));
    assert_eq!(first(&p), 0);
    p.key(&tree, MenuKey::End, &cx);
    let l = &p.levels()[0];
    assert_eq!(l.hovered, Some(29));
    assert!(
        l.layout.shown(29),
        "End lights the last row and scrolls it into view"
    );
}

/// DejaVu Sans' hinted glyphs at 44 px run wider than twice its 22 px ones, so a menu fitted at
/// 200% text for scale 2 measures its labels there.
#[test]
fn a_menu_fitted_for_scale_2_draws_every_label_whole_there() {
    let items = vec![
        MenuItem::entry("Sound and Video").submenu(true),
        MenuItem::entry("Test Program Number 01 With A Long Name"),
        MenuItem::entry("Properties").shortcut(Some("Alt+Enter".into())),
    ];
    crate::pins::without_tahoma(|| {
        crate::pins::fonts();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let base = crate::interfaces::theme_for(interface).with_text_size(200);
            let text = TextRenderer::load(&base.fonts);
            let size = base.fonts.size_px;
            for (name, style) in [
                ("submenu", MenuStyle::submenu(&base)),
                ("context", MenuStyle::context_for(&base, &items)),
            ] {
                let l = style
                    .at_scale(2)
                    .layout_within(&text, &items, size, (1920, 1080))
                    .scaled(2);
                let theme = base.scaled(2);
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                let ((), cut) = crate::pins::shortened_text(|| {
                    draw_menu(
                        &mut c,
                        &theme,
                        text.for_output(2),
                        &l,
                        &items,
                        None,
                        "",
                        false,
                    )
                });
                assert_eq!(cut, vec![], "{interface:?} {name}: no label ellipsized");
            }
        }
    });
}

/// Glass rows wearing glyphs in the gutter, lit, greyed, and checked (the glyph in the check's
/// box), with a plain checked row, in light and dark at scale 1 and 2.
#[test]
fn glass_icon_rows_pin_in_light_and_dark_at_scale_1_and_2() {
    use crate::art::cmdglyph::{self, CmdGlyph};
    crate::pins::fonts();
    let mut got = Vec::new();
    for mode in crate::glass::Mode::ALL {
        let g = crate::glass::Settings {
            mode,
            ..Default::default()
        };
        let base = crate::interfaces::theme_with(
            crate::interface::Interface::Glass,
            Default::default(),
            false,
            &g,
        );
        let text = TextRenderer::load(&base.fonts);
        for s in [1, 2] {
            let theme = base.scaled(s);
            let glyph = |c| Some(cmdglyph::canvas(c, 16, s).at_scale(1));
            let items = vec![
                MenuItem::entry("Cut").icon(glyph(CmdGlyph::Cut)),
                MenuItem::entry("Paste")
                    .icon(glyph(CmdGlyph::Paste))
                    .enabled(false),
                MenuItem::entry("Details")
                    .icon(glyph(CmdGlyph::Details))
                    .checked(true)
                    .radio(true),
                MenuItem::entry("Navigation pane").checked(true),
                MenuItem::entry("Delete").icon(glyph(CmdGlyph::Delete)),
            ];
            let style = MenuStyle {
                width: 180,
                ..MenuStyle::context(&base, ContextBitmaps::Icons)
            };
            let l = MenuLayout::compute_styled(&style, &items, usize::MAX).scaled(s);
            for lit in [None, Some(0), Some(2)] {
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                draw_menu(&mut c, &theme, &text, &l, &items, lit, "", false);
                got.push((format!("{mode:?} {s} lit {lit:?}"), crate::pins::fnv(&c)));
                if lit.is_none() {
                    let (cut, details) = (l.rows[0], l.rows[2]);
                    let at = |r: Rect| (r.x + l.icon_x + 8 * s, r.y + r.height / 2);
                    let mut gc = Canvas::new(l.width as u32, l.height as u32);
                    let bare = vec![MenuItem::entry("Cut"); items.len()];
                    draw_menu(&mut gc, &theme, &text, &l, &bare, None, "", false);
                    let differs = |r: Rect| {
                        let (x, y) = at(r);
                        (x - 6 * s..x + 6 * s).any(|x| c.get(x, y) != gc.get(x, y))
                    };
                    assert!(
                        differs(cut),
                        "{mode:?} {s}: the glyph is drawn in the gutter"
                    );
                    let corner = (details.x + details.height - 2 * s, details.bottom() - 2 * s);
                    assert_ne!(
                        c.get(corner.0, corner.1),
                        gc.get(corner.0, corner.1),
                        "{mode:?} {s}: a checked row's glyph sits in the check's box"
                    );
                }
            }
        }
    }
    crate::pins::check("menu/glass_icon_rows", &got);
}

#[test]
fn a_detail_draws_dimmed_after_its_label_and_widens_the_menu() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let items = vec![
        MenuItem::entry("notes.txt").detail(Some("~/docs".into())),
        MenuItem::entry("notes.txt").detail(Some("~/work/old".into())),
    ];
    let bare = [MenuItem::entry("notes.txt")];
    let mut got = Vec::new();
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(interface);
        let size = base.fonts.size_px;
        let style = MenuStyle::context_for(&base, &items);
        let wide = style.fit(&text, &items, size, 400);
        assert!(
            wide.width > style.fit(&text, &bare, size, 400).width,
            "{interface:?}: the detail widens the menu"
        );
        let l = MenuLayout::compute_styled(&wide, &items, usize::MAX);
        for s in [1, 2] {
            let (theme, layout) = (base.scaled(s), l.scaled(s));
            let mut c = Canvas::new(layout.width as u32, layout.height as u32);
            draw_menu(&mut c, &theme, &text, &layout, &items, Some(1), "", false);
            got.push((format!("{interface:?} {s}"), fnv(&c)));
            if interface == Interface::Classic {
                let r = layout.rows[0];
                let label_end =
                    r.x + layout.text_x + text.measure("notes.txt", false, theme.fonts.size_px);
                let grey = theme.colors.gray_text.argb();
                let greyed: Vec<i32> = (r.x..r.right())
                    .filter(|&x| (r.y..r.bottom()).any(|y| c.get(x, y) == grey))
                    .collect();
                assert!(
                    greyed.first().is_some_and(|&x| x > label_end),
                    "{s}: the unlit detail is grey, right of the label: {greyed:?}"
                );
                let lit = layout.rows[1];
                let ink =
                    |x: i32, colour: u32| (lit.y..lit.bottom()).any(|y| c.get(x, y) == colour);
                assert!(
                    !(lit.x..lit.right()).any(|x| ink(x, grey)),
                    "{s}: no grey on the lit row"
                );
                let white = theme.colors.hilight_text.argb();
                assert!(
                    (label_end + 4 * s..lit.right()).any(|x| ink(x, white)),
                    "{s}: the lit row's detail is drawn in the lit text colour"
                );
            }
        }
    }
    crate::pins::check("menu/detail", &got);
    let lay = MenuLayout::compute_styled(
        &MenuStyle::context(&Theme::default(), ContextBitmaps::None),
        &items,
        99,
    );
    let mut t = Tree::window("", (400, 300));
    let (_, rows, _) = access_menu(
        &mut t,
        access::ROOT,
        0,
        &items,
        &lay,
        Rect::new(0, 0, 9, 9),
        None,
        None,
    );
    let row = t.get(rows[0]).unwrap();
    assert_eq!(row.label(), Some("notes.txt"));
    assert_eq!(
        row.description(),
        Some("~/docs"),
        "the reader hears the detail"
    );
}

#[test]
fn a_cut_detail_keeps_its_end() {
    crate::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let size = Theme::default().fonts.size_px;
    let folder = "~/work/clients/acme/2026/q1";
    let room = text.measure(folder, false, size) / 2;
    let cut = super::draw::cut_detail(&text, folder, room, size);
    assert!(
        cut.text.starts_with("...") && cut.text.ends_with("/2026/q1"),
        "the start goes, the end stays: {cut:?}"
    );
    assert!(text.pinned(cut.lang).measure(&cut.text, false, size) <= room);
    assert_eq!(super::draw::cut_detail(&text, folder, 999, size), folder);
}

#[test]
fn a_dragged_row_drops_into_a_folders_middle_half_else_before_or_after_the_row() {
    let items = [
        MenuItem::entry("Programs").submenu(true),
        MenuItem::entry("Documents"),
    ];
    let l = MenuLayout::compute(&wide_metrics(), &items);
    let at = |row: usize, along: f64, folder| {
        let r = l.rows[row];
        l.drop_at(row, f64::from(r.y) + f64::from(r.height) * along, folder)
    };
    assert_eq!(at(0, 0.5, true), Some(RowDrop::Into(0)));
    assert_eq!(at(0, 0.1, true), Some(RowDrop::Before(0)));
    assert_eq!(at(0, 0.9, true), Some(RowDrop::Before(1)));
    assert_eq!(at(1, 0.4, false), Some(RowDrop::Before(1)));
    assert_eq!(at(1, 0.6, false), Some(RowDrop::Before(2)));
    assert_eq!(l.drop_at(2, 0.0, false), None, "no such row");
}

#[test]
fn a_rename_box_and_a_drop_mark_draw_over_their_rows_at_scale_1_and_2() {
    use crate::textedit::TextEdit;
    crate::pins::fonts();
    let glass = crate::interfaces::theme_with(
        Interface::Glass,
        Default::default(),
        false,
        &Default::default(),
    );
    let items = [
        MenuItem::entry("Programs").submenu(true),
        MenuItem::entry("Documents"),
        MenuItem::Separator,
        MenuItem::entry("Run..."),
    ];
    let edit = TextEdit::new("Documents", true);
    let mut got = Vec::new();
    for (look, theme) in [("Classic", wide_theme()), ("Glass", glass)] {
        let text = TextRenderer::load(&theme.fonts);
        let style = MenuStyle::submenu(&theme).fit(&text, &items, theme.fonts.size_px, 400);
        let one = MenuLayout::compute_styled(&style, &items, usize::MAX);
        for s in [1, 2] {
            let (theme, l) = (theme.scaled(s), one.scaled(s));
            let draw = |slot: Option<usize>, caret: bool| {
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                draw_menu(&mut c, &theme, &text, &l, &items, None, "", false);
                match slot {
                    Some(slot) => draw_drop_mark(&mut c, &theme, &l, slot),
                    None => draw_row_rename(&mut c, &theme, &text, &l, 1, &edit, caret, None),
                }
                c
            };
            let renamed = draw(None, true);
            let mut composing = Canvas::new(l.width as u32, l.height as u32);
            draw_menu(&mut composing, &theme, &text, &l, &items, None, "", false);
            let pre = crate::textedit::Preedit::new("ni".into(), 2, 2);
            draw_row_rename(
                &mut composing,
                &theme,
                &text,
                &l,
                1,
                &edit,
                true,
                pre.as_ref(),
            );
            assert_ne!(
                fnv(&composing),
                fnv(&renamed),
                "{look} @{s}: the preedit shows"
            );
            assert!(
                composing.preedit().is_none(),
                "the preedit stays with the box"
            );
            let r = l.rows[1];
            let frame = theme.colors.window_frame.argb();
            let left = r.x + l.text_x - 5 * s;
            assert_eq!(
                renamed.get(left, r.y + r.height / 2),
                frame,
                "{look} @{s}: the box's left edge"
            );
            assert_ne!(
                fnv(&renamed),
                fnv(&draw(None, false)),
                "{look} @{s}: the caret blinks"
            );
            let ink = theme.colors.menu_text.argb();
            for slot in [0, 3, 4] {
                let marked = draw(Some(slot), true);
                let r = l.rows[slot.min(3)];
                let y = if slot == 4 { r.bottom() - 1 } else { r.y };
                assert_eq!(
                    marked.get(r.x + r.width / 2, y),
                    ink,
                    "{look} @{s}: slot {slot}'s mark"
                );
                got.push((format!("{look} mark {slot} @{s}"), fnv(&marked)));
            }
            got.push((format!("{look} rename @{s}"), fnv(&renamed)));
            if s == 1 {
                let b = l.rename_rect(1, 1).unwrap();
                let px = theme.fonts.size_px;
                let at = |x| l.rename_index_at(1, &edit, &text, px, x);
                assert_eq!(at(b.x + 5), Some(0), "{look}: the text's left is its start");
                assert_eq!(
                    at(b.right() - 1),
                    Some(edit.text().len()),
                    "{look}: past it, its end"
                );
                assert_eq!(at(b.x - 1), None, "{look}: left of the box");
            }
        }
    }
    crate::pins::check("menu_row_edit", &got);
}

#[test]
fn the_turned_banner_draws_grey_for_a_subpixel_renderer() {
    use crate::raster::Lcd;
    use crate::text::lcd_tests::{noto, target};
    let t = noto(true);
    let theme = Theme::default();
    let band = Rect::new(0, 0, 21, 160);
    let draw = |text: &crate::text::TextRenderer| {
        let mut c = Canvas::new(21, 160);
        draw_band(&mut c, &theme, text, band, "Reprise Desktop");
        c.pixels
    };
    assert_eq!(draw(t.for_target(target(Some(Lcd::Rgb)))), draw(&t));
}

/// A window menu's caption glyphs in each look at 100% and 200% text, scale 1 and 2: at 200% each
/// glyph's ink is twice its 100% size, as the check marks are, and stays clear of the label.
#[test]
fn window_menu_glyphs_grow_with_the_text() {
    crate::pins::fonts();
    let glyphs = [
        MenuGlyph::Restore,
        MenuGlyph::Minimize,
        MenuGlyph::Maximize,
        MenuGlyph::Close,
    ];
    let rows = |glyph: bool| -> Vec<MenuItem> {
        (glyphs.iter())
            .map(|&g| MenuItem::entry("Move").glyph(glyph.then_some(g)))
            .collect()
    };
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut sizes = Vec::new();
        for pct in [100, 200] {
            let base = crate::interfaces::theme_for(interface).with_text_size(pct);
            let text = TextRenderer::load(&base.fonts);
            let style = MenuStyle::context_for(&base, &rows(true));
            let style = style.fit(&text, &rows(true), base.fonts.size_px, i32::MAX);
            for s in [1, 2] {
                let theme = base.scaled(s);
                let text = text.for_output(s);
                let l = MenuLayout::compute_styled(&style, &rows(true), usize::MAX).scaled(s);
                let draw = |items: &[MenuItem]| {
                    let mut c = Canvas::new(l.width as u32, l.height as u32);
                    draw_menu(&mut c, &theme, text, &l, items, None, "", false);
                    c
                };
                let (with, without) = (draw(&rows(true)), draw(&rows(false)));
                let at = format!("{interface:?} at {pct}% scale {s}");
                for (i, r) in l.rows.iter().enumerate() {
                    let inked: Vec<(i32, i32)> = (r.y..r.bottom())
                        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                        .filter(|&(x, y)| with.get(x, y) != without.get(x, y))
                        .collect();
                    let xs = inked.iter().map(|p| p.0);
                    let ys = inked.iter().map(|p| p.1);
                    let (x0, x1) = (xs.clone().min().unwrap(), xs.max().unwrap());
                    let (y0, y1) = (ys.clone().min().unwrap(), ys.max().unwrap());
                    assert!(
                        x1 < r.x + l.text_x,
                        "{at} {:?}: clear of the label",
                        glyphs[i]
                    );
                    assert!(y0 > r.y && y1 < r.bottom() - 1, "{at}: inside its row");
                    sizes.push(((pct, s, i), (x1 - x0 + 1, y1 - y0 + 1)));
                }
            }
        }
        let size = |pct, s, i| sizes.iter().find(|e| e.0 == (pct, s, i)).unwrap().1;
        for s in [1, 2] {
            for (i, glyph) in glyphs.iter().enumerate() {
                let (w, h) = size(100, s, i);
                assert_eq!(
                    size(200, s, i),
                    (2 * w, 2 * h),
                    "{interface:?} scale {s} {glyph:?}: twice its 100% size at 200%"
                );
            }
        }
    }
}

/// A printer's menu with Set as Default Printer and a greyed Pause Printing shielded when `on`.
fn printer_rows(on: bool) -> Vec<MenuItem> {
    vec![
        MenuItem::item("&Open").bold(true),
        MenuItem::Separator,
        MenuItem::item("Set as De&fault Printer").shield(on),
        MenuItem::item("Pa&use Printing").shield(on).enabled(false),
        MenuItem::item("P&roperties"),
    ]
}

#[test]
fn a_shielded_row_draws_the_shield_in_its_icon_slot_in_every_look() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, base) in crate::interfaces::every_look() {
        let (on, off) = (printer_rows(true), printer_rows(false));
        let style = MenuStyle::context_for(&base, &on);
        assert_eq!(
            style,
            MenuStyle::context(&base, ContextBitmaps::Icons),
            "{name}: a shield takes the icon column"
        );
        let text = TextRenderer::load(&base.fonts);
        let fitted = style.fit(&text, &on, base.fonts.size_px, 400);
        let l = MenuLayout::compute_styled(&fitted, &on, usize::MAX);
        for s in [1, 2] {
            let (theme, lay) = (base.scaled(s), l.scaled(s));
            let text = TextRenderer::load(&theme.fonts);
            let drawn = |items: &[MenuItem], lit: Option<usize>| {
                let mut c = Canvas::new(lay.width as u32, lay.height as u32);
                draw_menu(&mut c, &theme, &text, &lay, items, lit, "", false);
                c
            };
            let slots: Vec<Rect> = [2, 3]
                .map(|i| {
                    let r = lay.rows[i];
                    Rect::new(r.x + lay.icon_x, r.y, lay.icon, r.height)
                })
                .into();
            for lit in [None, Some(2)] {
                let (shielded, plain) = (drawn(&on, lit), drawn(&off, lit));
                for slot in &slots {
                    let inked = (slot.x..slot.right())
                        .flat_map(|x| (slot.y..slot.bottom()).map(move |y| (x, y)))
                        .any(|(x, y)| shielded.get(x, y) != plain.get(x, y));
                    assert!(inked, "{name} {s} {lit:?}: the shield fills its row's slot");
                }
                for y in 0..lay.height {
                    for x in 0..lay.width {
                        if !slots.iter().any(|sl| sl.contains(x, y)) {
                            assert_eq!(
                                shielded.get(x, y),
                                plain.get(x, y),
                                "{name} {s} {lit:?}: ({x}, {y}) is outside the slots"
                            );
                        }
                    }
                }
                got.push((format!("{name} {s} lit {lit:?}"), fnv(&shielded)));
            }
        }
    }
    crate::pins::check("menu/shield", &got);
}

#[test]
fn a_shielded_row_reads_the_shield_out_after_its_detail() {
    let mut items = printer_rows(true);
    items[3] = items[3].clone().detail(Some("Offline".into()));
    let style = MenuStyle::context_for(&Theme::default(), &items);
    let lay = MenuLayout::compute_styled(&style, &items, 99);
    let mut t = Tree::window("", (400, 300));
    let (_, rows, _) = access_menu(
        &mut t,
        access::ROOT,
        0,
        &items,
        &lay,
        Rect::new(0, 0, 9, 9),
        None,
        None,
    );
    let described: Vec<Option<String>> = (rows.iter())
        .map(|id| t.get(*id).unwrap().description().map(str::to_string))
        .collect();
    let shield = tr!("shield-button-description");
    let both = format!("Offline, {shield}");
    assert_eq!(described, [None, None, Some(shield), Some(both), None]);
}
