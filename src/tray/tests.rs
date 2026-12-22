use super::builtin::Builtin as Own;
use super::customize::{live_icon, past_art, past_icon, refill_past, remember, repicture, reword};
use super::icons::icon_sizes;
use super::icons::pixmap_to_source;
use super::menu::{SubmenuRequest, menu_items, split_mnemonic};
use super::place::{Change, Order, Place, arrange, merge_item, muted, placement, shows_chevron};
use super::pointer::click_command;
use crate::icontheme::IconCache;
use crate::input::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use crate::raster::{Canvas, Rect};
use reprisekit::controls::shellview;
use reprisekit::controls::traycustomize::{self, Behaviour, Entry, TrayCustomize};
use reprisekit::icon::IconSource;
use reprisekit::interface::Interface;
use reprisekit::trayart::NetIcon;
use reprisekit::trayart::TrayArt;

#[test]
fn a_remembered_icon_file_is_never_read_on_the_loop() {
    let file = "/srv/icons/tray.png";
    let mut icons = IconCache::new(crate::icontheme::IconTheme::load("none", &[]));
    assert!(past_icon(&mut icons, Some(file), 16).is_empty());
    assert_eq!(
        icons.take_wanted(),
        [(file.to_string(), 16), (file.to_string(), 32)]
    );
    icons.put_file(file, 16, Some(Canvas::new(16, 16)));
    icons.put_file(file, 32, None);
    let widths: Vec<u32> = past_icon(&mut icons, Some(file), 16)
        .iter()
        .map(|s| s.width)
        .collect();
    assert_eq!(widths, [16]);
}

#[test]
fn icon_sizes_are_the_cell_and_list_px_at_each_scale() {
    assert_eq!(icon_sizes(&[1], 16, 16), [16]);
    assert_eq!(icon_sizes(&[1, 2], 16, 24), [16, 24, 32, 48]);
    assert_eq!(icon_sizes(&[2, 2], 16, 16), [32]);
    assert_eq!(icon_sizes(&[1, 2], 23, 25), [23, 25, 46, 50]);
}

#[test]
fn a_text_size_or_scale_change_sends_the_new_icon_sizes() {
    use smithay::output::Scale;
    let mut h = crate::harness::Harness::new();
    let output = h.output("TEST-1", 1024, 768);
    let (_tx, _wake, heard) = headless(&mut h.state);
    let sizes = || {
        std::iter::from_fn(|| heard.try_recv().ok())
            .filter_map(|c| match c {
                TrayCommand::IconSizes(s) => Some(s),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    crate::configwatch::redraw_for_scale(&mut h.state);
    assert!(sizes().is_empty(), "nothing sent while the sizes stand");

    let large = crate::config::Config::parse("[accessibility]\ntext_size = 150\n").unwrap();
    crate::configwatch::reload(&mut h.state, large);
    let list = shellview::list_icon_px(h.state.config.theme.controls().text);
    let cell = h.state.config.theme.icon_size();
    assert_eq!(
        (cell, list),
        (23, 25),
        "the cell and list icons grow at 150%"
    );
    assert_eq!(sizes(), [vec![cell, list]]);

    output.change_current_state(None, None, Some(Scale::Fractional(2.0)), None);
    h.state.update_layout();
    assert_eq!(sizes(), [vec![2 * cell, 2 * list]]);
}

#[test]
fn a_remembered_icon_is_fetched_at_the_lists_grown_icon_size() {
    let mut icons = IconCache::new(crate::icontheme::IconTheme::load("none", &[]));
    past_icon(&mut icons, Some("/srv/icons/tray.png"), 24);
    let sizes: Vec<i32> = icons.take_wanted().into_iter().map(|(_, px)| px).collect();
    assert_eq!(sizes, [16, 24, 32, 48]);
}

#[test]
fn a_remembered_row_takes_its_icon_file_when_it_lands() {
    let file = "/srv/icons/tray.png";
    let mut icons = IconCache::new(crate::icontheme::IconTheme::load("none", &[]));
    let entry = |key: &str, icon: Vec<IconSource>| Entry {
        key: key.into(),
        name: key.into(),
        detail: String::new(),
        icon: icon.into(),
        passive: false,
        behaviour: Behaviour::Hide,
    };
    let past = past_icon(&mut icons, Some(file), 16);
    assert!(past.is_empty());
    let mut t = TrayCustomize::new(
        traycustomize::Wording::Classic,
        vec![entry("live", Vec::new())],
        vec![
            entry("gone", past),
            entry("other", Vec::new()),
            entry("phone", Vec::new()),
        ],
        None,
        reprisekit::metrics::ControlMetrics::CLASSIC,
    );
    let kept = |icon: &str| Remembered {
        behaviour: Behaviour::Hide,
        name: String::new(),
        icon: Some(icon.into()),
        icon_trusted: true,
        app_id: None,
        art: None,
    };
    let choices = [
        ("live".to_string(), kept(file)),
        ("gone".to_string(), kept(file)),
        ("other".to_string(), kept("/srv/icons/other.png")),
        (
            "phone".to_string(),
            Remembered {
                art: Some(TrayArt::Phone.id()),
                ..kept(file)
            },
        ),
    ]
    .into_iter()
    .collect();
    icons.put_file(file, 16, Some(Canvas::new(16, 16)));
    let glass = Interface::Glass;
    assert!(!refill_past(
        &mut t,
        &choices,
        &mut icons,
        "/srv/icons/else.png",
        glass
    ));
    assert!(refill_past(&mut t, &choices, &mut icons, file, glass));
    let widths: Vec<Vec<u32>> = (t.entries.iter())
        .map(|e| e.icon.iter().map(|s| s.width).collect())
        .collect();
    assert_eq!(
        widths,
        [vec![], vec![16], vec![], vec![]],
        "a row Glass draws the art of keeps it"
    );
}

#[test]
fn a_remembered_reprise_item_shows_the_interfaces_own_picture() {
    let row = |art: &str| Remembered {
        behaviour: Behaviour::Hide,
        name: String::new(),
        icon: Some("phone".into()),
        icon_trusted: true,
        app_id: None,
        art: Some(art.into()),
    };
    let phone = row(&TrayArt::Phone.id());
    let mut seen = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let drawn = past_art(i, &phone, 24).expect("draws the phone");
        let widths: Vec<u32> = drawn.iter().map(|s| s.width).collect();
        assert_eq!(widths, [16, 24, 32, 48], "{i:?}");
        let own = reprisekit::interfaces::tray_art(i, TrayArt::Phone, 24);
        assert_eq!(drawn[1].to_canvas(24), own, "{i:?}");
        assert!(!seen.contains(&drawn), "{i:?} draws its own");
        seen.push(drawn);
    }
    let bell = row(&TrayArt::Bell {
        unseen: 0,
        dnd: false,
    }
    .id());
    assert_eq!(
        past_art(Interface::Glass, &bell, 24),
        None,
        "a compositor cell's id is refused"
    );
}

#[test]
fn an_open_customize_list_repictures_its_rows_for_a_new_interface() {
    let mut icons = IconCache::new(crate::icontheme::IconTheme::load("none", &[]));
    let entry = |key: &str| Entry {
        key: key.into(),
        name: key.into(),
        detail: String::new(),
        icon: Vec::new().into(),
        passive: false,
        behaviour: Behaviour::Hide,
    };
    let mut t = TrayCustomize::new(
        traycustomize::Wording::Classic,
        vec![entry("live")],
        vec![entry("phone")],
        None,
        reprisekit::metrics::ControlMetrics::CLASSIC,
    );
    let file = "/srv/icons/phone.png";
    let phone = Remembered {
        behaviour: Behaviour::Hide,
        name: String::new(),
        icon: Some(file.into()),
        icon_trusted: true,
        app_id: None,
        art: Some(TrayArt::Phone.id()),
    };
    let choices = [("phone".to_string(), phone.clone())].into_iter().collect();
    let list = shellview::list_icon_px(t.metrics.text);
    let live_icon: Arc<[IconSource]> = vec![IconSource::from(Canvas::new(16, 16))].into();
    let live = |key: &str, _| (key == "live").then(|| live_icon.clone());
    icons.put_file(file, 16, Some(Canvas::new(16, 16)));
    repicture(&mut t, live, &choices, &mut icons, Interface::Glass);
    let glass = past_art(Interface::Glass, &phone, list).expect("Glass draws the phone");
    assert_eq!(*t.entries[1].icon, glass[..], "Glass's picture");
    assert_eq!(
        t.entries[0].icon, live_icon,
        "a live row takes what it draws"
    );
    repicture(&mut t, live, &choices, &mut icons, Interface::Classic);
    let classic = past_art(Interface::Classic, &phone, list).expect("Classic draws the phone");
    assert_ne!(classic, glass);
    assert_eq!(*t.entries[1].icon, classic[..], "Classic's picture");
}

#[test]
fn a_live_row_shows_the_interfaces_own_picture_over_its_named_icon() {
    let stand_in: Arc<[IconSource]> = vec![IconSource::from(Canvas::new(16, 16))].into();
    let restart = TrayItem {
        art: Some(TrayArt::Updates(reprisekit::trayart::Updates::Restart)),
        named: vec![IconSource::from(Canvas::new(20, 20))].into(),
        ..item("updates", false)
    };
    let mut seen = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let shown = live_icon(i, &restart, 16, &stand_in);
        assert_ne!(shown, stand_in, "{i:?}");
        assert_ne!(shown, restart.named, "{i:?}");
        assert!(!seen.contains(&shown), "{i:?} draws its own");
        seen.push(shown);
    }
}

#[test]
fn an_open_customize_list_rewords_its_rows_for_a_new_interface() {
    use traycustomize::Wording;
    let volume = TrayItem {
        title: "Volume".into(),
        tooltip: "Volume: 100%".into(),
        ..item("volume", false)
    };
    let entry = |key: &str| Entry {
        key: key.into(),
        name: key.into(),
        detail: String::new(),
        icon: Vec::new().into(),
        passive: false,
        behaviour: Behaviour::Hide,
    };
    let mut t = TrayCustomize::new(
        Wording::Glass,
        vec![entry("volume")],
        vec![entry("phone")],
        None,
        reprisekit::metrics::ControlMetrics::CLASSIC,
    );
    let phone = Remembered {
        behaviour: Behaviour::Hide,
        name: "Phone".into(),
        icon: None,
        icon_trusted: true,
        app_id: None,
        art: None,
    };
    let choices = [("phone".to_string(), phone)].into_iter().collect();
    let words = |t: &TrayCustomize| -> Vec<(String, String)> {
        (t.entries.iter())
            .map(|e| (e.name.clone(), e.detail.clone()))
            .collect()
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    reword(&mut t, Wording::Classic, &[&volume], &choices);
    assert_eq!(
        words(&t),
        [pair("Volume: 100%", ""), pair("Phone", "")],
        "Classic lists a live item by its tip"
    );
    reword(&mut t, Wording::Glass, &[&volume], &choices);
    assert_eq!(
        words(&t),
        [pair("Volume", "Volume: 100%"), pair("Phone", "Phone")],
        "Glass names it by its title, its tip under that"
    );
}

#[test]
fn a_balloon_about_a_tray_picture_draws_the_interfaces_own_at_each_size() {
    let theme_icon = vec![IconSource::from(Canvas::new(16, 16))];
    let mut n = Notification::new(1, "Low battery".into(), String::new());
    n.app_icon = theme_icon.clone();
    let sent = super::closest(&theme_icon, 18);
    assert_eq!(
        n.app_icon().at(Interface::Glass, 18),
        sent,
        "no art, the sent icon"
    );
    n.art = Some(TrayArt::Phone);
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for px in [18, 46, 50, 100] {
            let own = reprisekit::interfaces::tray_art(i, TrayArt::Phone, px);
            assert_eq!(n.app_icon().at(i, px), Some(own), "{i:?} at {px}");
        }
    }
    assert_eq!(
        n.app_icon.as_slice(),
        theme_icon.as_slice(),
        "the sent icon is kept"
    );
}

#[test]
fn the_balloon_icon_is_the_picture_else_the_app_icon() {
    let src = |w: u32| IconSource {
        width: w,
        height: w,
        pixels: Vec::new(),
    };
    let mut n = Notification::new(1, "s".into(), "b".into());
    n.app_icon = vec![src(16)];
    n.art = Some(TrayArt::Phone);
    assert_eq!(n.balloon_icon(), n.app_icon());
    n.image = vec![src(32)];
    assert_eq!(n.balloon_icon().sent, &n.image[..]);
    assert_eq!(n.balloon_icon().art, None, "a picture wears no art");
}

use super::*;
use crate::startmenu::MenuItem;

#[test]
fn a_tray_cell_is_placed_from_the_bars_own_strip() {
    let right = crate::barplace::place(
        Rect::new(0, 0, 1920, 1080),
        reprisekit::taskbar::Edge::Right,
        60,
    );
    assert_eq!(
        bar_cell(right.shown, Rect::new(4, 1000, 16, 16)),
        Rect::new(1864, 1000, 16, 16),
        "a right bar's cell is right of the output's left edge"
    );
    let bottom = crate::barplace::place(
        Rect::new(1920, 0, 1280, 720),
        reprisekit::taskbar::Edge::Bottom,
        30,
    );
    assert_eq!(
        bar_cell(bottom.shown, Rect::new(1200, 7, 16, 16)),
        Rect::new(3120, 697, 16, 16)
    );
}

#[test]
fn a_click_reaches_the_item_at_the_cells_centre_on_the_bars_screen_side_edge() {
    use reprisekit::taskbar::Edge;
    let screen = Rect::new(0, 0, 1920, 1080);
    let bottom = crate::barplace::place(screen, Edge::Bottom, 30);
    let cell = Rect::new(1841, 1057, 16, 16);
    assert_eq!(
        bottom.click_point(cell),
        (1849, 1050),
        "a bottom bar's top edge"
    );
    let top = crate::barplace::place(screen, Edge::Top, 30);
    let cell = Rect::new(1841, 7, 16, 16);
    assert_eq!(top.click_point(cell), (1849, 30), "a top bar's foot");
    let left = crate::barplace::place(screen, Edge::Left, 60);
    let cell = Rect::new(22, 1000, 16, 16);
    assert_eq!(
        left.click_point(cell),
        (60, 1008),
        "a left bar's right edge"
    );
}

#[test]
fn an_item_hears_a_click_at_the_point_it_is_given() {
    for (button, has_menu, want) in [
        (BTN_LEFT, true, ClickKind::Activate),
        (BTN_MIDDLE, true, ClickKind::SecondaryActivate),
        (BTN_RIGHT, false, ClickKind::ContextMenu),
    ] {
        match click_command("a".into(), (1849, 1050), button, has_menu, false, || {
            "t".into()
        }) {
            Some(TrayCommand::Click { id, x, y, kind, .. }) => assert_eq!(
                (id.as_str(), x, y, kind),
                ("a", 1849, 1050, want),
                "{want:?} is heard at (1849, 1050)"
            ),
            other => panic!("{want:?}: a click at (1849, 1050), not {other:?}"),
        }
    }
    assert!(
        matches!(
            click_command("a".into(), (1849, 1050), BTN_RIGHT, true, false, || "t"
                .into()),
            Some(TrayCommand::GetLayout { parent: 0, .. })
        ),
        "a right click on an item with a menu asks for the menu's layout"
    );
    assert!(
        click_command("a".into(), (1849, 1050), 0x113, false, false, || "t".into()).is_none(),
        "a side button asks nothing"
    );
}

#[test]
fn an_activation_carries_a_token_and_a_context_menu_none() {
    for (button, want) in [
        (BTN_LEFT, Some("t")),
        (BTN_MIDDLE, Some("t")),
        (BTN_RIGHT, None),
    ] {
        match click_command("a".into(), (0, 0), button, false, false, || "t".into()) {
            Some(TrayCommand::Click { token, .. }) => {
                assert_eq!(
                    token.as_deref(),
                    want,
                    "button {button:#x} carries {want:?}"
                )
            }
            other => panic!("button {button:#x}: a click, not {other:?}"),
        }
    }
}

#[test]
fn clip_cuts_on_a_char_boundary() {
    assert_eq!(clip("héllo".into(), 2), "hé");
    assert_eq!(clip("hi".into(), 5), "hi");
    assert_eq!(
        clip("x".repeat(1000), BODY_CHARS).chars().count(),
        BODY_CHARS
    );
}

#[test]
fn clip_releases_the_cut_off_capacity() {
    let clipped = clip("x".repeat(1 << 20), 255);
    assert!(
        clipped.capacity() < 1024,
        "clip kept {}",
        clipped.capacity()
    );
}

fn request(id: &str, node: i32, depth: usize, row: usize) -> SubmenuRequest {
    SubmenuRequest {
        id: id.into(),
        node,
        depth,
        row,
    }
}

#[test]
fn submenu_reply_is_accepted_only_for_the_node_still_wanted() {
    let mut s = Submenus::default();
    s.request(request("a", 5, 0, 2));
    // A reply for the row the pointer has already left: dropped, and the
    // request in flight survives it.
    assert_eq!(s.accept("a", 9), None);
    assert_eq!(s.accept("b", 5), None);
    assert_eq!(s.accept("a", 5), Some((0, 2)));
    assert_eq!(s.accept("a", 5), None);
}

#[test]
fn hovering_does_not_re_request_an_open_or_in_flight_submenu() {
    let mut s = Submenus::default();
    assert!(s.needs_request("a", 0, 2));
    s.request(request("a", 5, 0, 2));
    assert!(!s.needs_request("a", 0, 2));
    assert!(s.needs_request("a", 0, 3));
    s.accept("a", 5);
    s.opened(0, 2);
    assert!(!s.needs_request("a", 0, 2));
    assert!(s.needs_request("a", 1, 0));
}

#[test]
fn closing_menus_drops_the_requests_they_belong_to() {
    let mut s = Submenus::default();
    s.request(request("a", 5, 0, 2));
    s.accept("a", 5);
    s.opened(0, 2);
    s.request(request("a", 7, 1, 0));
    s.closed_above(0);
    assert_eq!(s.pending, None);
    assert!(s.needs_request("a", 0, 2));

    s.request(request("a", 5, 0, 2));
    s.clear();
    assert_eq!(s, Submenus::default());

    s.request(request("a", 5, 0, 2));
    s.forget_item("b");
    assert!(s.pending.is_some());
    s.forget_item("a");
    assert_eq!(s.pending, None);
}

#[test]
fn split_mnemonic_keys_the_first_single_underscore_and_keeps_doubles() {
    assert_eq!(split_mnemonic("_File"), ("File".into(), Some(0)));
    assert_eq!(
        split_mnemonic("Save _As..."),
        ("Save As...".into(), Some(5))
    );
    assert_eq!(split_mnemonic("100__percent"), ("100_percent".into(), None));
    assert_eq!(split_mnemonic("a__b _c _d"), ("a_b c d".into(), Some(4)));
    assert_eq!(split_mnemonic("Café _Öl"), ("Café Öl".into(), Some(5)));
    assert_eq!(split_mnemonic("trailing_"), ("trailing".into(), None));
    assert_eq!(split_mnemonic(""), (String::new(), None));
}

fn merge(bar: &mut Vec<TrayItem>, hidden: &mut Vec<TrayItem>, it: TrayItem) -> bool {
    merge_in(bar, hidden, &mut Order::default(), it) != Change::None
}

/// What the tray does with a registration: note the key in `order`, then place the item.
fn merge_in(
    bar: &mut Vec<TrayItem>,
    hidden: &mut Vec<TrayItem>,
    order: &mut Order,
    it: TrayItem,
) -> Change {
    order.note(&it.key, it.ours, |_| true);
    let place = placement(&it, Behaviour::Auto, true);
    merge_item([bar, hidden, &mut Vec::new()], order, it, place)
}

fn ids(l: &[TrayItem]) -> Vec<&str> {
    l.iter().map(|i| i.id.as_str()).collect()
}

fn item(id: &str, passive: bool) -> TrayItem {
    TrayItem {
        id: id.into(),
        key: id.into(),
        service: ":1.1".into(),
        path: "/StatusNotifierItem".into(),
        title: String::new(),
        tooltip: String::new(),
        icon_name: None,
        icon_theme_path: None,
        pixmaps: Arc::from([]),
        named: Arc::from([]),
        menu_path: None,
        passive,
        pid: None,
        ..Default::default()
    }
}

/// The cells of a row with `items` tray items, none calling for attention, and `own` built-in
/// cells, past `revealed` hidden ones.
fn cells(
    revealed: usize,
    items: usize,
    own: &[Own],
    left_out: (usize, usize),
) -> Vec<Option<Cell>> {
    let row = Row::new(revealed, &vec![false; items], own, left_out);
    (0..revealed + items + own.len())
        .map(|i| row.at(i))
        .collect()
}

#[test]
fn revealed_cells_lead_then_the_leading_cells_the_items_and_the_other_cells() {
    use Cell::{Builtin, Hidden, Item};
    let own = [Own::Layout, Own::Displays, Own::Sharing];
    assert_eq!(
        cells(2, 2, &own, (0, 0)),
        [
            Hidden(0),
            Hidden(1),
            Builtin(0),
            Item(0),
            Item(1),
            Builtin(1),
            Builtin(2)
        ]
        .map(Some)
    );
    assert_eq!(
        cells(0, 0, &own[1..], (0, 0)),
        [Builtin(0), Builtin(1)].map(Some)
    );
}

#[test]
fn a_short_bar_drops_its_ordinary_cells_from_the_last_and_keeps_the_live_ones() {
    use Cell::{Builtin, Item};
    let own = [
        Own::Layout,
        Own::Displays,
        Own::Notifications,
        Own::Recording,
        Own::Countdown,
        Own::Sharing,
    ];
    let left =
        |left_out| -> Vec<Cell> { cells(0, 3, &own, left_out).into_iter().flatten().collect() };
    assert_eq!(
        left((2, 0)),
        [
            Builtin(0),
            Item(2),
            Builtin(1),
            Builtin(2),
            Builtin(3),
            Builtin(4),
            Builtin(5)
        ]
    );
    assert_eq!(left((3, 1)), [0, 1, 2, 3, 5].map(Builtin));
    assert_eq!(left((3, 2)), [0, 1, 3, 5].map(Builtin));
    assert_eq!(left((3, 4)), [3, 5].map(Builtin));
}

#[test]
fn an_item_that_calls_for_attention_folds_after_the_others() {
    let calling = [true, false, true, false];
    assert_eq!(kept_items(&calling, 0), [0, 1, 2, 3]);
    assert_eq!(kept_items(&calling, 1), [0, 2, 3]);
    assert_eq!(kept_items(&calling, 2), [0, 2]);
    assert_eq!(kept_items(&calling, 3), [2]);
    assert_eq!(kept_items(&calling, 4), [0; 0]);
}

#[test]
fn a_revealed_cell_maps_to_the_hidden_items_nearest_the_icons() {
    assert_eq!(hidden_index(4, 2, 0), Some(2));
    assert_eq!(hidden_index(4, 2, 1), Some(3));
    assert_eq!(hidden_index(1, 2, 0), None, "the run shrank under the draw");
    assert_eq!(
        hidden_index(1, 2, 1),
        Some(0),
        "the cell nearest the shown icons keeps the last item"
    );
}

#[test]
fn a_cut_run_draws_the_items_its_cells_click() {
    let hidden = ["a", "b", "c", "d", "e"];
    let mut icons: Vec<&str> = hidden[2..].to_vec();
    icons.push("shown");
    keep_run(&mut icons, 3, 2);
    assert_eq!(icons, ["d", "e", "shown"]);
    for (i, icon) in icons.iter().take(2).enumerate() {
        assert_eq!(Some(icon), hidden_index(5, 2, i).map(|k| &hidden[k]));
    }
}

#[test]
fn a_whole_run_keeps_every_picture() {
    let mut icons = vec![1, 2, 3];
    keep_run(&mut icons, 2, 2);
    assert_eq!(icons, [1, 2, 3]);
}

#[test]
fn passive_items_are_hidden_and_the_rest_stay_on_the_bar() {
    assert_eq!(
        placement(&item("a", true), Behaviour::Auto, true),
        Place::Hidden
    );
    assert_eq!(
        placement(&item("a", false), Behaviour::Auto, true),
        Place::Bar
    );
}

#[test]
fn a_choice_overrides_the_status_only_with_overflow_on() {
    let (busy, idle) = (item("a", false), item("b", true));
    assert_eq!(placement(&busy, Behaviour::Hide, true), Place::Hidden);
    assert_eq!(placement(&busy, Behaviour::Mute, true), Place::Hidden);
    assert_eq!(placement(&idle, Behaviour::Show, true), Place::Bar);
    assert_eq!(placement(&busy, Behaviour::Hide, false), Place::Bar);
    assert_eq!(placement(&idle, Behaviour::Auto, false), Place::Bar);
}

fn mute(app_id: Option<&str>) -> Remembered {
    Remembered {
        behaviour: Behaviour::Mute,
        name: String::new(),
        icon: None,
        icon_trusted: true,
        app_id: app_id.map(Into::into),
        art: None,
    }
}

fn balloon(key: &str, app_id: Option<&str>, pid: i32) -> Notification {
    Notification {
        key: key.into(),
        app_id: app_id.map(Into::into),
        pid: Some(pid),
        ..Notification::new(1, "New mail".into(), String::new())
    }
}

#[test]
fn a_muted_app_stays_muted_after_it_restarts() {
    let choices = BTreeMap::from([("mailer".to_string(), mute(Some("org.example.Mail")))]);
    let restarted = balloon("Mail", Some("org.example.Mail"), 300);
    assert!(
        muted(&choices, [], &restarted),
        "muted with no item of it registered yet"
    );
    let mut item = item(":1.9/StatusNotifierItem", false);
    (item.key, item.app_id, item.pid) =
        ("mailer".into(), Some("org.example.Mail".into()), Some(300));
    let unpicked = BTreeMap::from([("mailer".to_string(), mute(None))]);
    assert!(
        muted(&unpicked, [&item], &restarted),
        "muted through its registered item"
    );
}

#[test]
fn a_helper_balloon_of_a_muted_app_is_muted() {
    let mut item = item(":1.4/StatusNotifierItem", false);
    (item.key, item.app_id, item.pid) =
        ("mailer".into(), Some("org.example.Mail".into()), Some(100));
    let choices = BTreeMap::from([("mailer".to_string(), mute(None))]);
    let helper = balloon("notify-send", Some("org.example.Mail"), 101);
    assert!(muted(&choices, [&item], &helper));
}

#[test]
fn another_app_is_not_muted() {
    let mut item = item(":1.4/StatusNotifierItem", false);
    (item.key, item.app_id, item.pid) =
        ("mailer".into(), Some("org.example.Mail".into()), Some(100));
    let choices = BTreeMap::from([("mailer".to_string(), mute(Some("org.example.Mail")))]);
    let other = balloon("chat", Some("org.example.Chat"), 200);
    assert!(!muted(&choices, [&item], &other));
    let unscoped = balloon("chat", None, 201);
    assert!(!muted(&choices, [&item], &unscoped));
    let hidden = BTreeMap::from([(
        "mailer".to_string(),
        Remembered {
            behaviour: Behaviour::Hide,
            ..mute(Some("org.example.Mail"))
        },
    )]);
    let own = balloon("Mail", Some("org.example.Mail"), 100);
    assert!(!muted(&hidden, [&item], &own), "Hide keeps the balloons");
}

#[test]
fn without_an_app_a_mute_goes_by_program_key_then_process() {
    let mut item = item(":1.4/StatusNotifierItem", false);
    (item.key, item.pid) = ("nm-applet".into(), Some(100));
    let choices = BTreeMap::from([("nm-applet".to_string(), mute(None))]);
    assert!(muted(
        &choices,
        [&item],
        &balloon("NetworkManager", None, 100)
    ));
    assert!(muted(&choices, [], &balloon("nm-applet", None, 400)));
    assert!(!muted(
        &choices,
        [&item],
        &balloon("NetworkManager", None, 101)
    ));
}

#[test]
fn an_item_needing_attention_leaves_the_overflow_unless_muted() {
    let mut calling = item("a", false);
    calling.needs_attention = true;
    assert_eq!(placement(&calling, Behaviour::Hide, true), Place::Bar);
    assert_eq!(placement(&calling, Behaviour::Auto, true), Place::Bar);
    assert_eq!(placement(&calling, Behaviour::Mute, true), Place::Hidden);
    let (mut bar, mut hidden) = (Vec::new(), vec![item("a", false)]);
    assert!(
        merge(&mut bar, &mut hidden, calling),
        "the status change redraws"
    );
    assert_eq!((bar.len(), hidden.len()), (1, 0));
}

#[test]
fn new_choices_move_items_and_keep_the_order_in_each_list() {
    let order = Order::new(["a", "b", "c", "p"].map(String::from).to_vec());
    let mut bar = vec![item("a", false), item("b", false), item("c", false)];
    let mut hidden = vec![item("p", true)];
    let mut choices = BTreeMap::new();
    let keep = |b| Remembered {
        behaviour: b,
        name: String::new(),
        icon: None,
        icon_trusted: true,
        app_id: None,
        art: None,
    };
    choices.insert("b".to_string(), keep(Behaviour::Hide));
    choices.insert("p".to_string(), keep(Behaviour::Show));
    let mut off = Vec::new();
    arrange(
        [&mut bar, &mut hidden, &mut off],
        &choices,
        &order,
        true,
        &[],
    );
    assert_eq!((ids(&bar), ids(&hidden)), (vec!["a", "c", "p"], vec!["b"]));
    arrange(
        [&mut bar, &mut hidden, &mut off],
        &choices,
        &order,
        false,
        &[],
    );
    assert_eq!(
        (ids(&bar), ids(&hidden)),
        (vec!["a", "b", "c", "p"], vec![])
    );
}

#[test]
fn a_system_icon_turned_off_leaves_the_bar_and_the_flyout_and_comes_back() {
    use reprisekit::trayart::{SystemIcon, Volume};
    let mut volume = item("volume", true);
    volume.art = Some(TrayArt::Volume(Volume::High));
    let mut phone = item("phone", false);
    phone.art = Some(TrayArt::Phone);
    let mut order = Order::default();
    for k in ["volume", "phone"] {
        order.note(k, false, |_| true);
    }
    let (mut bar, mut hidden, mut off) = (vec![phone], vec![volume], Vec::new());
    let choices = BTreeMap::new();
    let turned_off = [SystemIcon::Volume, SystemIcon::Clock];
    arrange(
        [&mut bar, &mut hidden, &mut off],
        &choices,
        &order,
        true,
        &turned_off,
    );
    let none: Vec<&str> = Vec::new();
    assert_eq!(
        (ids(&bar), ids(&hidden), ids(&off)),
        (vec!["phone"], none.clone(), vec!["volume"])
    );
    arrange(
        [&mut bar, &mut hidden, &mut off],
        &choices,
        &order,
        true,
        &[],
    );
    assert_eq!(
        (ids(&bar), ids(&hidden), ids(&off)),
        (vec!["phone"], vec!["volume"], none.clone()),
        "back behind the arrow, as its status puts it"
    );
    let mut busy = item("volume", false);
    busy.art = Some(TrayArt::Volume(Volume::High));
    let at = super::place::place(&busy, Behaviour::Show, true, &turned_off);
    assert_eq!(at, Place::Off, "off whatever its behaviour");
    merge_item([&mut bar, &mut hidden, &mut off], &order, busy, at);
    assert_eq!(
        (ids(&bar), ids(&hidden), ids(&off)),
        (vec!["phone"], none, vec!["volume"])
    );
}

/// Customize's System icons opens the list as Customize's child. Its OK writes `icons_off`
/// (keeping a name this build does not know) and takes the Volume item off the bar, the reload
/// of the written file keeps it there, and a state file read later still notes the item.
#[test]
fn the_system_lists_ok_turns_an_item_off_through_the_write_and_the_reload() {
    use crate::dialog::Outcome;
    use reprisekit::trayart::{SystemIcon, Volume};
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let dir = (h.state.config_path.parent().unwrap()).join("tray-system-list-ok");
    std::fs::create_dir_all(&dir).unwrap();
    h.state.config_path = dir.join("config.toml");
    std::fs::write(
        &h.state.config_path,
        "[taskbar]\nicons_off = [\"futurething\"]\n",
    )
    .unwrap();
    let (tx, wake, _heard) = super::headless(&mut h.state);
    let mut volume = item("volume", false);
    volume.art = Some(TrayArt::Volume(Volume::High));
    hand(&mut h, &tx, &wake, super::TrayEvent::Added(volume));
    let tray = |h: &crate::harness::Harness| {
        let t = h.state.tray.as_ref().unwrap();
        (t.items.len(), t.off.len())
    };
    assert_eq!(tray(&h), (1, 0), "Volume starts on the bar");

    super::customize::customize(&mut h.state);
    let customize = h.state.dialogs.views.last().expect("Customize").id;
    h.state.apply_dialog(Outcome::TraySystemIcons);
    let list = h.state.dialogs.views.last_mut().expect("the list");
    assert_eq!(
        list.parent,
        Some(customize),
        "the list is Customize's child"
    );
    let t = list.dialog.tray_mut().expect("the system icons' list");
    let row = (t.entries.iter_mut()).find(|e| e.key == "volume").unwrap();
    row.behaviour = Behaviour::Hide;
    let picked = t.choices();
    h.state.apply_dialog(Outcome::TrayChoices(picked));
    let top = h.state.dialogs.views.last().map(|v| v.id);
    assert_eq!(top, Some(customize), "OK closes only the list");
    assert_eq!(h.state.config.taskbar.icons_off, [SystemIcon::Volume]);
    assert_eq!(tray(&h), (0, 1), "Volume leaves the bar");

    crate::configwrite::flush();
    let text = std::fs::read_to_string(&h.state.config_path).unwrap();
    assert!(
        text.contains("icons_off = [\"volume\", \"futurething\"]"),
        "{text}"
    );
    crate::configwatch::reload(&mut h.state, crate::config::Config::default());
    assert_eq!(
        tray(&h),
        (1, 0),
        "a file without the key brings Volume back"
    );
    let written = crate::config::Config::parse(&text).unwrap();
    crate::configwatch::reload(&mut h.state, written);
    assert_eq!(tray(&h), (0, 1), "the written file turns it off again");

    super::take_saved(&mut h.state, &crate::state::Persisted::default());
    let order = h.state.tray.as_ref().unwrap().order.keys();
    assert_eq!(
        order,
        ["volume"],
        "an item turned off keeps its place in the order"
    );
}

#[test]
fn ok_keeps_only_choices_away_from_auto_and_names_them() {
    let mut choices = BTreeMap::new();
    choices.insert(
        "gone".to_string(),
        Remembered {
            behaviour: Behaviour::Hide,
            name: "Old Applet".into(),
            icon: Some("old".into()),
            icon_trusted: true,
            app_id: None,
            art: None,
        },
    );
    let mut net = item(":1.4/StatusNotifierItem", false);
    net.key = "nm-applet".into();
    net.tooltip = "Network\nConnected".into();
    net.icon_name = Some("/app/share/icons/network.png".into());
    net.saved_icon = Some("network-wired".into());
    net.app_id = Some("nm-applet".into());
    net.art = Some(TrayArt::Net {
        icon: NetIcon::Wired,
        vpn: false,
        limited: false,
    });
    let picked = vec![
        ("nm-applet".to_string(), Behaviour::Show),
        ("gone".to_string(), Behaviour::Mute),
        ("other".to_string(), Behaviour::Auto),
    ];
    remember(&mut choices, &picked, &[&net]);
    assert_eq!(
        choices["nm-applet"],
        Remembered {
            behaviour: Behaviour::Show,
            name: "Network".into(),
            icon: Some("network-wired".into()),
            icon_trusted: true,
            app_id: Some("nm-applet".into()),
            art: Some("net-wired".into()),
        }
    );
    assert_eq!(choices["gone"].behaviour, Behaviour::Mute);
    assert_eq!(
        choices["gone"].name, "Old Applet",
        "a past item keeps its name"
    );
    remember(&mut choices, &[("gone".into(), Behaviour::Auto)], &[]);
    assert!(!choices.contains_key("gone"), "back to Auto: forgotten");
    assert!(!choices.contains_key("other"));
}

#[test]
fn one_decode_of_an_items_names_reads_at_most_its_byte_budget() {
    use std::io::Write;
    let dir = crate::harness::scratch().join("tray-budget");
    let at = dir.join("hicolor/16x16");
    // A PNG signature and then nothing a decoder takes, as big as an icon file may be.
    for context in ["a", "b"] {
        std::fs::create_dir_all(at.join(context)).unwrap();
        let mut f = std::fs::File::create(at.join(context).join("x.png")).unwrap();
        f.write_all(b"\x89PNG\r\n\x1a\n").unwrap();
        f.set_len(crate::icontheme::MAX_ICON_BYTES).unwrap();
    }
    std::fs::create_dir_all(at.join("c")).unwrap();
    std::fs::write(
        at.join("c/x.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8"/></svg>"#,
    )
    .unwrap();
    assert_eq!(
        2 * crate::icontheme::MAX_ICON_BYTES,
        super::icons::FETCH_BYTES
    );
    let icons = std::sync::Mutex::new(IconCache::new(crate::icontheme::IconTheme::load(
        "none",
        &[],
    )));
    let decoded = || {
        let names = [Some("x"), None, None];
        let [named, ..] =
            super::decode_item_icons(&icons, &super::IconFiles::Host, names, Some(&dir), &[16]);
        named.len()
    };
    assert_eq!(decoded(), 0, "the third file is past the budget");
    std::fs::remove_file(at.join("a/x.png")).unwrap();
    assert_eq!(decoded(), 1, "the second is within it");
}

#[test]
fn a_host_items_svg_embedding_a_raster_draws_and_a_sandboxed_ones_is_refused() {
    // A 1x1 #ff0000 PNG.
    const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMBAQAY3Y2wAAAAAElFTkSuQmCC";
    let dir = crate::harness::scratch().join("tray-embedded");
    std::fs::create_dir_all(&dir).unwrap();
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="8" height="16" fill="#00f"/><image x="8" width="8" height="16" href="data:image/png;base64,{DOT}"/></svg>"##
    );
    std::fs::write(dir.join("tray.svg"), svg).unwrap();
    let icons = std::sync::Mutex::new(IconCache::new(crate::icontheme::IconTheme::load(
        "none",
        &[],
    )));
    let rect_and_picture = |files: &super::IconFiles, name: &str| {
        let [named, ..] =
            super::decode_item_icons(&icons, files, [Some(name), None, None], None, &[16]);
        super::closest(&named, 16).map(|c| (c.get(4, 8), c.get(12, 8)))
    };
    let host = dir.join("tray.svg");
    assert_eq!(
        rect_and_picture(&super::IconFiles::Host, host.to_str().unwrap()),
        Some((0xFF00_00FF, 0xFFFF_0000)),
        "a host item's SVG draws its rect and its picture"
    );
    let root = std::os::fd::OwnedFd::from(std::fs::File::open(&dir).unwrap());
    let confined = super::IconFiles::Confined(reprisefs::confined::Confined::Root(root));
    assert_eq!(
        rect_and_picture(&confined, "/tray.svg"),
        None,
        "a sandbox's is refused"
    );
}

#[test]
fn a_loaded_path_icon_is_kept_only_where_its_row_vouches_for_it() {
    let row = |icon: &str, icon_trusted| Remembered {
        behaviour: Behaviour::Hide,
        name: String::new(),
        icon: Some(icon.into()),
        icon_trusted,
        app_id: None,
        art: None,
    };
    let loaded = super::customize::trusted_icons(std::collections::BTreeMap::from([
        ("a".to_string(), row("/home/u/Pictures/x.png", false)),
        ("b".to_string(), row("network-wired", false)),
        ("c".to_string(), row("/usr/share/pixmaps/c.png", true)),
    ]));
    let icons: Vec<Option<&str>> = loaded.values().map(|r| r.icon.as_deref()).collect();
    assert_eq!(
        icons,
        [
            None,
            Some("network-wired"),
            Some("/usr/share/pixmaps/c.png")
        ]
    );
    assert!(loaded.values().all(|r| r.icon_trusted));
}

#[test]
fn the_chevron_shows_only_with_overflow_on_and_an_item_hidden() {
    let parse = |text: &str| crate::config::Config::parse(text).unwrap();
    let off = parse("[taskbar]\ntray_overflow = false\n");
    let glass = parse("[appearance]\ninterface = \"glass\"\n");
    assert!(!shows_chevron(&off, 2), "overflow off");
    assert!(!shows_chevron(&glass, 0), "nothing hidden");
    assert!(shows_chevron(&glass, 1));
}

#[test]
fn tray_overflow_follows_its_taskbar_key_in_every_look() {
    let parse = |text: &str| crate::config::Config::parse(text).unwrap();
    let glass_off =
        parse("[appearance]\ninterface = \"glass\"\n[taskbar]\ntray_overflow = false\n");
    assert!(
        !shows_chevron(&glass_off, 2),
        "off under Glass: no ^, the tray as it is without overflow"
    );
    let classic_on = parse("[taskbar]\ntray_overflow = true\n");
    assert!(
        shows_chevron(&classic_on, 1),
        "on under Classic: the ^ shows"
    );
}

#[test]
fn an_item_changing_status_moves_between_the_bar_and_the_hidden_list() {
    let (mut bar, mut hidden, mut order) = (Vec::new(), Vec::new(), Order::default());
    merge_in(&mut bar, &mut hidden, &mut order, item("a", true));
    merge_in(&mut bar, &mut hidden, &mut order, item("b", false));
    merge_in(&mut bar, &mut hidden, &mut order, item("c", false));
    assert_eq!((ids(&bar), ids(&hidden)), (vec!["b", "c"], vec!["a"]));
    merge_in(&mut bar, &mut hidden, &mut order, item("b", true));
    assert_eq!((ids(&bar), ids(&hidden)), (vec!["c"], vec!["a", "b"]));
    merge_in(&mut bar, &mut hidden, &mut order, item("a", false));
    assert_eq!(
        (ids(&bar), ids(&hidden)),
        (vec!["a", "c"], vec!["b"]),
        "a takes its own cell, first"
    );
    let mut c = item("c", false);
    c.title = "new".into();
    merge_in(&mut bar, &mut hidden, &mut order, c);
    assert_eq!(ids(&bar), vec!["a", "c"]);
    assert_eq!(bar[1].title, "new");
}

#[test]
fn items_registering_in_another_order_take_the_cells_of_the_last_session() {
    let mut order = Order::default();
    let (mut bar, mut hidden) = (Vec::new(), Vec::new());
    for key in ["network", "sound", "mail"] {
        merge_in(&mut bar, &mut hidden, &mut order, item(key, false));
    }
    assert_eq!(ids(&bar), ["network", "sound", "mail"]);
    let mut next = Order::new(order.keys().to_vec());
    let (mut bar, mut hidden) = (Vec::new(), Vec::new());
    for key in ["mail", "sound", "network"] {
        merge_in(&mut bar, &mut hidden, &mut next, item(key, false));
    }
    assert_eq!(ids(&bar), ["network", "sound", "mail"]);
    assert_eq!(next, order, "no key is added twice");
    merge_in(&mut bar, &mut hidden, &mut next, item("chat", false));
    assert_eq!(
        ids(&bar),
        ["network", "sound", "mail", "chat"],
        "a new key goes last"
    );
}

#[test]
fn a_full_order_drops_its_oldest_unregistered_key() {
    let keys: Vec<String> = (0..64).map(|i| format!("k{i}")).collect();
    let mut order = Order::new(keys);
    assert!(order.move_key("k63", Some("k0"), None));
    assert!(order.note("new", false, |k| k == "k0"));
    assert_eq!(order.keys().len(), 64);
    assert_eq!(
        order.keys()[0],
        "k63",
        "k63 is the newest: it stays, leftmost"
    );
    assert_eq!(order.keys()[1], "k0", "k0 is registered: it stays");
    assert!(!order.keys().contains(&"k1".to_string()), "k1 went");
    assert_eq!(order.seen()[..2], ["k0", "k2"]);
    assert!(
        !order.note("new", false, |_| false),
        "a known key changes nothing"
    );
}

fn keys(order: &Order) -> Vec<&str> {
    order.keys().iter().map(String::as_str).collect()
}

#[test]
fn a_moved_key_lands_before_the_key_after_its_gap_else_after_the_key_before() {
    let abcd = || Order::new(["a", "b", "c", "d"].map(String::from).to_vec());
    let mut order = abcd();
    assert!(order.move_key("d", Some("b"), Some("a")));
    assert_eq!(keys(&order), ["a", "d", "b", "c"], "dropped before b");
    let mut order = abcd();
    assert!(order.move_key("a", None, Some("d")));
    assert_eq!(keys(&order), ["b", "c", "d", "a"], "dropped after the last");
    let mut order = abcd();
    assert!(order.move_key("c", Some("a"), None));
    assert_eq!(keys(&order), ["c", "a", "b", "d"], "dropped first");
    let mut order = abcd();
    assert!(
        !order.move_key("b", Some("c"), Some("a")),
        "dropped in place"
    );
    assert_eq!(order, abcd());
}

#[test]
fn a_new_reprise_item_goes_last_and_another_new_item_before_the_reprise_items() {
    let mut order = Order::default();
    for (key, ours) in [
        ("reprise-sound", true),
        ("nm-applet", false),
        ("reprise-network", true),
        ("chat", false),
    ] {
        assert!(order.note(key, ours, |_| true));
    }
    assert_eq!(
        keys(&order),
        ["nm-applet", "chat", "reprise-sound", "reprise-network"]
    );
    order.note("reprise-power", false, |_| true);
    assert_eq!(
        keys(&order)[2],
        "reprise-power",
        "a Reprise id its program does not serve goes with the others"
    );
}

#[test]
fn a_moved_item_that_comes_back_takes_its_moved_place() {
    let mut order = Order::default();
    let (mut bar, mut hidden) = (Vec::new(), Vec::new());
    for key in ["a", "b", "c"] {
        merge_in(&mut bar, &mut hidden, &mut order, item(key, false));
    }
    order.move_key("c", Some("a"), None);
    order.sort(&mut bar);
    assert_eq!(ids(&bar), ["c", "a", "b"]);
    bar.retain(|i| i.id != "c");
    merge_in(&mut bar, &mut hidden, &mut order, item("d", false));
    merge_in(&mut bar, &mut hidden, &mut order, item("c", false));
    assert_eq!(ids(&bar), ["c", "a", "b", "d"], "c is first again");
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| k.to_string()).collect()
}

#[test]
fn an_order_saved_before_the_row_moves_reprise_items_right_once() {
    let first_seen = ["reprise-sound", "nm-applet", "reprise-network", "chat"];
    let p = crate::state::Persisted {
        tray_order: strings(&first_seen),
        ..Default::default()
    };
    let (order, normalised) = Order::saved(&p);
    assert!(normalised, "the file is written back with its row");
    assert_eq!(
        keys(&order),
        ["nm-applet", "chat", "reprise-sound", "reprise-network"]
    );
    assert_eq!(order.seen(), first_seen, "the first-seen order stays");
    let p = crate::state::Persisted::default();
    assert!(
        !Order::saved(&p).1,
        "a file with no order has nothing to move"
    );
}

#[test]
fn a_saved_row_loads_as_it_was_with_a_reprise_item_on_the_left() {
    let row = ["reprise-sound", "nm-applet", "reprise-network"];
    let p = crate::state::Persisted {
        tray_order: strings(&["nm-applet", "reprise-sound", "reprise-network"]),
        tray_row: Some(strings(&row)),
        ..Default::default()
    };
    let (order, normalised) = Order::saved(&p);
    assert!(!normalised);
    assert_eq!(keys(&order), row);
    let mut bar = vec![
        item("reprise-network", false),
        item("nm-applet", false),
        item("reprise-sound", false),
    ];
    order.sort(&mut bar);
    assert_eq!(ids(&bar), row);
}

#[test]
fn a_new_third_party_item_lands_before_the_trailing_reprise_run() {
    let row = [
        "reprise-sound",
        "nm-applet",
        "reprise-network",
        "reprise-power",
    ];
    let mut order = Order::new(strings(&row));
    assert!(order.note("chat", false, |_| true));
    assert_eq!(
        keys(&order),
        [
            "reprise-sound",
            "nm-applet",
            "chat",
            "reprise-network",
            "reprise-power"
        ]
    );
    let mut order = Order::new(strings(&["reprise-sound", "nm-applet"]));
    order.note("chat", false, |_| true);
    assert_eq!(
        keys(&order),
        ["reprise-sound", "nm-applet", "chat"],
        "a row ending in another item takes it last"
    );
}

#[test]
fn a_status_flip_keeps_the_hidden_order_and_the_icons() {
    let mut bar = Vec::new();
    let mut order = Order::new(["a", "b", "c"].map(String::from).to_vec());
    let mut hidden = vec![item("a", true), item("b", true), item("c", true)];
    for _ in 0..2 {
        let mut calling = item("a", true);
        calling.needs_attention = true;
        let flip = merge_in(&mut bar, &mut hidden, &mut order, calling);
        assert_eq!(flip, Change::Status, "the icons drawn stay cached");
        assert_eq!(ids(&bar), ["a"]);
        let back = merge_in(&mut bar, &mut hidden, &mut order, item("a", true));
        assert_eq!(back, Change::Status);
        assert_eq!(ids(&hidden), ["a", "b", "c"], "a goes back first");
    }
}

#[test]
fn a_new_art_id_alone_redraws_the_icon() {
    use reprisekit::trayart::Source;
    let battery = |percent| {
        let mut it = item("power", false);
        it.art = Some(TrayArt::Power(Source::Battery {
            percent,
            charging: false,
            low: false,
            critical: false,
        }));
        it
    };
    let (mut bar, mut hidden, mut order) = (Vec::new(), Vec::new(), Order::default());
    merge_in(&mut bar, &mut hidden, &mut order, battery(25));
    let next = merge_in(&mut bar, &mut hidden, &mut order, battery(26));
    assert_eq!(next, Change::Icon, "the same fallback, another art id");
}

#[test]
fn only_a_change_to_what_the_cell_draws_redraws_the_tray() {
    let (mut bar, mut hidden) = (Vec::new(), Vec::new());
    assert!(merge(&mut bar, &mut hidden, item("a", false)), "a new item");
    let mut a = item("a", false);
    a.tooltip = "Battery 80%".into();
    a.title = "Power".into();
    a.menu_path = Some("/Menu".into());
    a.pid = Some(42);
    assert!(
        !merge(&mut bar, &mut hidden, a.clone()),
        "tooltip, title, menu and pid are not drawn"
    );
    assert_eq!(bar[0].tooltip, "Battery 80%", "the model still takes them");
    let red = IconSource {
        width: 1,
        height: 1,
        pixels: vec![0xFFFF_0000],
    };
    a.pixmaps = Arc::from([red.clone()]);
    assert!(merge(&mut bar, &mut hidden, a.clone()), "a new pixmap");
    a.pixmaps = Arc::from([red]);
    assert!(
        !merge(&mut bar, &mut hidden, a.clone()),
        "the same pixels in a new Arc"
    );
    a.icon_name = Some("battery-low".into());
    assert!(merge(&mut bar, &mut hidden, a.clone()), "an icon name");
    a.icon_theme_path = Some("/opt/icons".into());
    assert!(merge(&mut bar, &mut hidden, a.clone()), "a theme path");
    a.named = Arc::from([IconSource {
        width: 1,
        height: 1,
        pixels: vec![0xFF00_FF00],
    }]);
    assert!(merge(&mut bar, &mut hidden, a.clone()), "a decoded name");
    a.passive = true;
    assert!(merge(&mut bar, &mut hidden, a), "Passive: off the bar");
}

#[test]
fn pixmap_to_source_reads_big_endian_argb_and_premultiplies() {
    let bytes = [
        0xFF, 0xFF, 0x00, 0x00, // A R G B
        0x80, 0xFF, 0xFF, 0xFF,
    ];
    let src = pixmap_to_source(2, 1, &bytes).unwrap();
    assert_eq!((src.width, src.height), (2, 1));
    assert_eq!(src.pixels[0], 0xFFFF_0000);
    assert_eq!(src.pixels[1], reprisekit::icon::premultiply(0x80FF_FFFF));
}

#[test]
fn pixmap_to_source_rejects_short_or_empty_buffers() {
    assert!(pixmap_to_source(2, 1, &[0; 4]).is_none());
    assert!(pixmap_to_source(0, 0, &[]).is_none());
    assert!(pixmap_to_source(-1, 1, &[0; 4]).is_none());
}

#[test]
fn pixmap_to_source_rejects_oversized_claims_regardless_of_buffer_len() {
    // A hostile peer claiming 60000x60000 must be rejected before the
    // `w * h * 4` byte length is even computed, whether the buffer it
    // sent is short (a few bytes) or actually that large.
    assert!(pixmap_to_source(60_000, 60_000, &[0; 16]).is_none());
    let huge = vec![0u8; 60_000 * 4];
    assert!(pixmap_to_source(60_000, 1, &huge).is_none());
}

#[test]
fn item_pixmaps_keeps_an_entry_per_drawn_size_of_at_most_1024_px_shrunk_to_it() {
    let pixels = vec![0u8; 1025 * 1025 * 4];
    let entry = |side: i32| (side, side, &pixels[..(side * side * 4) as usize]);
    let mut raw: Vec<_> = (0..30).map(|_| entry(1024)).collect();
    raw.extend([16, 20, 22, 32, 48, 64, 256, 300].map(entry));
    let kept = item_pixmaps(&raw, &[16, 25, 32, 50]);
    let widths: Vec<u32> = kept.iter().map(|p| p.width).collect();
    assert_eq!(
        widths,
        [16, 32, 50],
        "the smallest entry at least each drawn size, the 64 px one shrunk to 50"
    );
    let kept = item_pixmaps(&raw, &[16, 2000]);
    let widths: Vec<u32> = kept.iter().map(|p| p.width).collect();
    assert_eq!(widths, [16, 1024], "the widest entry past them all");

    let big: Vec<_> = (0..30).map(|_| entry(256)).collect();
    let kept = item_pixmaps(&big, &[16, 32]);
    let widths: Vec<u32> = kept.iter().map(|p| p.width).collect();
    assert_eq!(widths, [32], "one 256 px entry out of 30, shrunk to 32");
    assert!(
        item_pixmaps(&[entry(1025)], &[16]).is_empty(),
        "1025 px is dropped"
    );
}

#[test]
fn an_items_only_pixmap_of_512_px_is_kept_shrunk_to_the_widest_drawn_size() {
    let pixels: Vec<u8> = [0xFF, 0x00, 0x00, 0xFF].repeat(512 * 512);
    let kept = item_pixmaps(&[(512, 512, &pixels[..])], &[16, 20, 32]);
    let sides: Vec<(u32, u32)> = kept.iter().map(|p| (p.width, p.height)).collect();
    assert_eq!(sides, [(32, 32)]);
    assert!(
        kept[0].pixels.iter().all(|&p| p == 0xFF00_00FF),
        "opaque blue"
    );
}

fn node(id: i32, label: &str) -> MenuNode {
    MenuNode {
        id,
        label: label.into(),
        separator: false,
        enabled: true,
        visible: true,
        checked: None,
        radio: false,
        has_children: false,
        default: false,
    }
}

#[test]
fn a_name_row_sharing_a_marked_rows_letter_takes_no_key() {
    let nodes = vec![
        node(1, "Office"),
        node(2, "Home"),
        node(3, "_Open Network Connections"),
        node(4, "Hotel"),
    ];
    let (items, _) = menu_items(&nodes);
    let keys: Vec<Option<char>> = items.iter().map(MenuItem::access_key).collect();
    assert_eq!(keys, vec![None, Some('h'), Some('o'), Some('h')]);
}

#[test]
fn menu_items_maps_nodes_and_skips_invisible() {
    let nodes = vec![
        node(1, "_Connect"),
        MenuNode {
            separator: true,
            ..node(2, "")
        },
        MenuNode {
            visible: false,
            ..node(3, "hidden")
        },
        MenuNode {
            enabled: false,
            checked: Some(true),
            has_children: true,
            ..node(4, "More")
        },
        MenuNode {
            default: true,
            ..node(5, "Open")
        },
        MenuNode {
            checked: Some(true),
            radio: true,
            ..node(6, "Balanced")
        },
    ];
    let (items, ids) = menu_items(&nodes);
    assert_eq!(items.len(), 5);
    assert_eq!(ids, vec![Some(1), None, Some(4), Some(5), Some(6)]);
    assert_eq!(
        items[0],
        MenuItem::entry("Connect").mnemonic(Some(0)),
        "the label's _ marks its access key"
    );
    assert_eq!(items[1], MenuItem::Separator);
    assert_eq!(
        items[2],
        MenuItem::entry("More")
            .enabled(false)
            .checked(true)
            .submenu(true)
    );
    assert_eq!(
        items[3],
        MenuItem::entry("Open").bold(true),
        "the default row is bold"
    );
    assert_eq!(
        items[4],
        MenuItem::entry("Balanced").checked(true).radio(true),
        "a radio row is bulleted"
    );
}

#[test]
fn a_tray_menu_draws_no_separator_twice_or_at_an_end() {
    let line = |id| MenuNode {
        separator: true,
        ..node(id, "")
    };
    let hidden = |id| MenuNode {
        visible: false,
        ..node(id, "Plugin")
    };
    let nodes = [
        hidden(1),
        line(2),
        node(3, "Open"),
        line(4),
        hidden(5),
        line(6),
        line(7),
        node(8, "Quit"),
        line(9),
        hidden(10),
        line(11),
    ];
    let (items, ids) = menu_items(&nodes);
    assert_eq!(ids, [Some(3), None, Some(8)]);
    assert_eq!(items.len(), 3);
    assert_eq!(items[1], MenuItem::Separator);
    assert_eq!(menu_items(&[line(1), hidden(2), line(3)]).1, []);
}

#[test]
fn twenty_touchpad_frames_of_one_and_a_half_px_scroll_an_item_twice() {
    use reprisekit::taskbar::TaskbarHit;
    use smithay::backend::input::{Axis, AxisSource, InputTime};
    use smithay::input::pointer::AxisFrame;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (tx, wake, heard) = headless(&mut h.state);
    hand(&mut h, &tx, &wake, TrayEvent::Added(item("volume", false)));
    let tree = h.state.bars[0].tree;
    let y = 754.0;
    let bar = h.state.bar(tree).expect("bar");
    let x = (0..1024)
        .map(f64::from)
        .find(|&x| matches!(h.state.bar_hit(bar, x, y), TaskbarHit::Tray(_)))
        .expect("the item on the bar");
    h.pointer_to(x + 2.0, y);
    while heard.try_recv().is_ok() {}
    for _ in 0..20 {
        let frame = AxisFrame::new(InputTime::now())
            .source(AxisSource::Finger)
            .value(Axis::Vertical, -1.5);
        h.state.handle_axis(frame);
    }
    let scrolls: Vec<i32> = std::iter::from_fn(|| heard.try_recv().ok())
        .filter_map(|c| match c {
            TrayCommand::Scroll { delta, .. } => Some(delta),
            _ => None,
        })
        .collect();
    assert_eq!(scrolls, [1, 1], "30 px of upward travel is two steps up");
}

#[test]
fn a_tray_item_without_tooltip_or_title_is_named_by_its_key() {
    let item = super::TrayItem {
        key: "nm-applet".into(),
        title: " ".into(),
        ..Default::default()
    };
    assert_eq!(item.name(), "nm-applet");
    let titled = super::TrayItem {
        title: "Network".into(),
        ..item.clone()
    };
    assert_eq!(titled.name(), "Network");
}

#[test]
fn task_manager_s_log_off_ends_the_session_as_start_does_and_says_when_it_did_not() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.env.session_id = Some("7".into());
    let own = reprisebus::netagent::served_session(&reprisebus::logind::own_cgroup(), "7");
    let (reply, answer) = async_channel::bounded(1);
    let disconnect = |session: &str| TrayEvent::Disconnect {
        session: session.into(),
        reply: reply.clone(),
    };
    let log_off = |session: &str| TrayEvent::LogOff {
        session: session.into(),
        reply: reply.clone(),
    };
    super::handle_event(&mut h.state, disconnect(&own));
    assert!(!h.state.console_locked(), "no login screen to go to");
    assert_eq!(answer.try_recv(), Ok(false), "Task Manager is told");
    super::handle_event(&mut h.state, log_off("another"));
    assert!(
        h.state.ending.is_none(),
        "another Reprise desktop of the user owns the name"
    );
    assert_eq!(answer.try_recv(), Ok(false));
    super::handle_event(&mut h.state, log_off(&own));
    let e = h.state.ending.as_ref().expect("the log off under way");
    assert_eq!(e.goal, reprisekit::controls::endsession::Goal::LogOff);
    assert_eq!(answer.try_recv(), Ok(true));

    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.env.session_id = Some("7".into());
    h.state.lock.helpers.finger = |_| None;
    crate::lockview::lock(&mut h.state);
    super::handle_event(&mut h.state, log_off(&own));
    assert!(h.state.ending.is_none(), "not from behind the lock");
    assert_eq!(answer.try_recv(), Ok(false));
}

#[test]
fn the_system_lists_ok_names_the_icons_turned_off_in_their_order() {
    use reprisekit::trayart::SystemIcon;
    let picked = [
        ("power".to_string(), Behaviour::Hide),
        ("clock".to_string(), Behaviour::Show),
        ("volume".to_string(), Behaviour::Hide),
        ("network".to_string(), Behaviour::Show),
    ];
    assert_eq!(
        super::customize::picked_off(&picked),
        [SystemIcon::Volume, SystemIcon::Power]
    );
}

/// Hands `ev` to the loop as the bus thread does, and dispatches it.
fn hand(
    h: &mut crate::harness::Harness,
    tx: &std::sync::mpsc::Sender<TrayEvent>,
    wake: &std::os::fd::OwnedFd,
    ev: TrayEvent,
) {
    use std::os::fd::AsRawFd;
    tx.send(ev).unwrap();
    // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
    let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    assert_eq!(wrote, 8);
    h.dispatch();
}

#[test]
fn the_screen_entries_zoom_record_and_open_the_picker_and_refuse_another_session() {
    let mut h = crate::harness::Harness::new();
    let a = h.output("TEST-1", 1024, 768);
    let b = h.output("TEST-2", 1024, 768);
    h.pointer_to(500.0, 400.0);
    h.state.env.session_id = Some("7".into());
    let own = reprisebus::netagent::served_session(&reprisebus::logind::own_cgroup(), "7");
    let (reply, answer) = async_channel::bounded(1);
    let on_screen = |act, session: &str| TrayEvent::OnScreen {
        act,
        session: session.into(),
        reply: reply.clone(),
    };
    let (tx, wake, _heard) = super::headless(&mut h.state);
    let ask = |h: &mut crate::harness::Harness, act, session: &str| {
        hand(h, &tx, &wake, on_screen(act, session));
        answer.try_recv()
    };
    let another = "another";
    assert_eq!(ask(&mut h, ScreenAct::Magnify, another), Ok(false));
    assert!(
        !h.state.magnifier.any_zoomed(),
        "a pick in another Reprise desktop of the user zooms nothing here"
    );
    assert_eq!(ask(&mut h, ScreenAct::Screenshot, another), Ok(false));
    assert!(h.state.panels.region.is_none(), "nor opens the picker here");
    assert_eq!(ask(&mut h, ScreenAct::Record, another), Ok(false));
    assert!(h.state.recording.is_none(), "nor records here");
    assert_eq!(ask(&mut h, ScreenAct::Magnify, &own), Ok(true));
    assert!(h.state.magnifier.zooms(&a), "the first pick zooms in");
    h.pointer_to(1500.0, 400.0);
    assert_eq!(ask(&mut h, ScreenAct::Magnify, &own), Ok(true));
    assert!(
        !h.state.magnifier.zooms(&b),
        "a pick on the other screen zooms nothing"
    );
    assert!(
        !h.state.magnifier.any_zoomed(),
        "and turns the first screen's zoom off"
    );
    assert_eq!(ask(&mut h, ScreenAct::Screenshot, &own), Ok(true));
    let region = h.state.panels.region.as_ref().expect("the picker opens");
    assert!(!region.model.records(), "for a screenshot, not a recording");
    assert!(
        !region.armed(std::time::Instant::now()),
        "a press counts only once the picker has been up a moment"
    );
    h.state.close_region();
    crate::lockview::lock(&mut h.state);
    assert_eq!(ask(&mut h, ScreenAct::Magnify, &own), Ok(false));
    assert!(
        !h.state.magnifier.any_zoomed(),
        "the lock screen stays at 1x"
    );
    assert_eq!(ask(&mut h, ScreenAct::Screenshot, &own), Ok(false));
    assert!(
        h.state.panels.region.is_none(),
        "no picker over the lock screen"
    );
    assert_eq!(
        ask(&mut h, ScreenAct::Record, &own),
        Ok(false),
        "a recording does not start behind the lock, and the caller is told"
    );
    assert!(h.state.recording.is_none());
}

/// A click with `button` on an item that answers late, and whether its menu opens then. The user
/// typed a letter into the window that holds the keyboard while the button was down, and
/// `meanwhile` comes before each answer.
fn opens_late(button: u32, mut meanwhile: impl FnMut(&mut crate::harness::Harness, usize)) -> bool {
    let mut h = crate::harness::Harness::new();
    let output = h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let window = h.map_toplevel(&mut c, "test.app", 300, 200);
    assert_eq!(h.state.focused, Some(window.id));
    let (_tx, _wake, heard) = headless(&mut h.state);
    let mut chat = item("chat", false);
    chat.menu_path = Some("/Menu".into());
    handle_event(&mut h.state, TrayEvent::Added(chat));
    let asks_menu = || {
        std::iter::from_fn(|| heard.try_recv().ok())
            .any(|c| matches!(c, TrayCommand::GetLayout { parent: 0, .. }))
    };

    h.state.input_to_reprise();
    type_a(&mut h);
    let icon = Rect::new(900, 740, 16, 16);
    click_item(
        &mut h.state,
        output,
        "chat".into(),
        icon,
        (908, 740),
        button,
    );
    if button == BTN_LEFT {
        assert!(!asks_menu(), "the item activates first");
        meanwhile(&mut h, 0);
        handle_event(&mut h.state, TrayEvent::NoActivate("chat".into()));
        if !asks_menu() {
            return false;
        }
    } else {
        assert!(asks_menu());
    }
    meanwhile(&mut h, 1);
    let row = MenuNode {
        id: 1,
        label: "Quit".into(),
        separator: false,
        enabled: true,
        visible: true,
        checked: None,
        radio: false,
        has_children: false,
        default: false,
    };
    let layout = TrayEvent::MenuLayout {
        id: "chat".into(),
        parent: 0,
        items: vec![row],
    };
    handle_event(&mut h.state, layout);
    let tray = h.state.tray.as_ref().expect("the tray");
    assert!(tray.pending_menu.is_none(), "the request is over");
    !h.state.menus.is_empty()
}

fn type_a(h: &mut crate::harness::Harness) {
    const KEY_A: u32 = 30;
    h.key(KEY_A, true);
    h.key(KEY_A, false);
}

#[test]
fn a_late_tray_menu_stays_shut_once_the_user_typed_or_pressed_on() {
    let at = |step: usize, act: fn(&mut crate::harness::Harness)| {
        move |h: &mut crate::harness::Harness, now: usize| {
            if now == step {
                act(h);
            }
        }
    };
    for button in [BTN_LEFT, BTN_RIGHT] {
        assert!(opens_late(button, |_, _| {}), "{button:#x}: left alone");
        assert!(!opens_late(button, at(1, type_a)), "{button:#x}: typed on");
        let press = |h: &mut crate::harness::Harness| h.state.pressed_into(None);
        assert!(!opens_late(button, at(1, press)), "{button:#x}: pressed");
    }
    assert!(
        !opens_late(BTN_LEFT, at(0, type_a)),
        "typed before the item said it has no Activate"
    );
}
