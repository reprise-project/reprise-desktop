use super::super::tests::{nested_ctx, nested_tree, row_point, wide_theme};
use super::*;
use crate::text::TextRenderer;
use crate::theme::FontConfig;

fn hover_ms(theme: &Theme) -> Duration {
    Duration::from_millis(theme.metrics.menu_hover_ms as u64)
}

#[test]
fn hovering_a_submenu_row_opens_it_and_leaving_it_closes_it() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let now = Instant::now();
    let later = now + hover_ms(&theme);
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    let (x, y) = row_point(&p, 0, 1);
    assert!(p.motion_at(&t, x, y, &cx, now));
    assert!(p.settle(later));
    assert_eq!(p.depth(), 2, "resting on the row opens its child");
    let (cxp, cyp) = row_point(&p, 1, 2);
    assert!(p.motion_at(&t, cxp, cyp, &cx, later));
    assert_eq!(p.levels()[0].hovered, Some(1));
    assert_eq!(p.levels()[1].hovered, Some(2));
    assert!(!p.motion_at(&t, cxp, cyp, &cx, later));
    assert_eq!(p.depth(), 2);
    assert_eq!(p.click(&t, cxp, cyp, &cx), MenuAction::Chosen(vec![1, 2]));
    let (px0, py0) = row_point(&p, 0, 0);
    assert!(p.motion_at(&t, px0, py0, &cx, later));
    assert!(p.settle(later + hover_ms(&theme)));
    assert_eq!(p.depth(), 1);
    assert_eq!(p.click(&t, 700, 560, &cx), MenuAction::Close);
}

#[test]
fn a_hovered_submenu_opens_only_once_the_hover_delay_has_passed() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let now = Instant::now();
    let delay = hover_ms(&theme);
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    let (x, y) = row_point(&p, 0, 1);
    assert!(p.motion_at(&t, x, y, &cx, now));
    assert_eq!(p.depth(), 1, "the submenu waits");
    assert_eq!(p.due(), Some(now + delay));
    assert!(!p.motion_at(&t, x + 1, y, &cx, now + delay / 2));
    assert_eq!(
        p.due(),
        Some(now + delay),
        "moving along the row keeps the wait"
    );
    assert!(!p.settle(now + delay / 2));
    assert!(p.settle(now + delay));
    assert_eq!(p.depth(), 2);
    assert_eq!(p.due(), None);
}

#[test]
fn crossing_a_row_on_the_way_to_an_open_submenu_keeps_it_open() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let now = Instant::now();
    let delay = hover_ms(&theme);
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    let (x, y) = row_point(&p, 0, 1);
    p.motion_at(&t, x, y, &cx, now);
    p.settle(now + delay);
    let (ax, ay) = row_point(&p, 0, 3);
    p.motion_at(&t, ax, ay, &cx, now + delay);
    assert_eq!(p.depth(), 2, "a row crossed in passing closes nothing yet");
    let (cxp, cyp) = row_point(&p, 1, 0);
    p.motion_at(&t, cxp, cyp, &cx, now + delay + delay / 2);
    assert!(!p.settle(now + delay * 3));
    assert_eq!(p.depth(), 2, "reaching the submenu drops the pending close");
    assert_eq!(
        p.levels()[0].hovered,
        Some(1),
        "the row it hangs off stays lit"
    );
}

#[test]
fn a_zero_hover_delay_opens_the_submenu_at_once() {
    let mut theme = wide_theme();
    theme.metrics.menu_hover_ms = 0;
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let mut p = PopupMenu::open(&t, (100, 50), &cx, false);
    let (x, y) = row_point(&p, 0, 1);
    assert!(p.motion(&t, x, y, &cx));
    assert_eq!(p.depth(), 2);
}

#[test]
fn a_cascade_lights_the_leads_under_the_pointers_menu_only() {
    let leads = [Some(4), None, Some(2), Some(7)];
    assert_eq!(
        cascade_leads(&leads, 3).collect::<Vec<_>>(),
        [(0, 4), (2, 2)],
        "menus 0 and 2 light their leads; menu 1's child hangs off no row"
    );
    assert_eq!(
        cascade_leads(&leads, 0).count(),
        0,
        "the root menu lights only the pointer's row"
    );
}

#[test]
fn a_retreed_chain_keeps_its_open_submenu_and_lit_rows() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    p.key(&t, MenuKey::Down, &cx);
    p.key(&t, MenuKey::Right, &cx);
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(
        (p.depth(), p.levels()[0].hovered, p.hovered()),
        (2, Some(1), Some(1))
    );

    let mut more = MenuTree::new();
    more.push(MenuItem::item("&Open"));
    more.push(MenuItem::item("Status &Bar"));
    let arrange = ["&Name", "Si&ze", "T&ype", "&Date"].map(MenuItem::item);
    more.push_sub(
        MenuItem::item("Arrange &Icons by"),
        MenuTree::flat(arrange.to_vec()),
    );
    more.push(MenuItem::Separator);
    more.push(MenuItem::item("R&efresh"));
    p.retree(&more, &cx);
    assert_eq!(p.depth(), 2, "the submenu stays open");
    assert_eq!(
        p.levels()[1].path,
        [2],
        "on its row, moved down by the new one"
    );
    assert_eq!(p.levels()[1].items.len(), 4, "with its new row");
    assert_eq!((p.levels()[0].hovered, p.hovered()), (Some(2), Some(1)));

    p.retree(&MenuTree::flat(more.items().to_vec()), &cx);
    assert_eq!(p.depth(), 1, "a row no longer a submenu closes its level");
    assert_eq!(p.hovered(), Some(2));
}

#[test]
fn a_retreed_menu_keeps_its_lit_row_among_rows_of_one_label_and_drops_it_once_greyed() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let rows = |second: bool| {
        MenuTree::flat(vec![
            MenuItem::item("&Open"),
            MenuItem::item("Disk"),
            MenuItem::item("Disk").enabled(second),
            MenuItem::item("R&efresh"),
        ])
    };
    let t = rows(true);
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    p.key(&t, MenuKey::Down, &cx);
    p.key(&t, MenuKey::Down, &cx);
    assert_eq!(p.hovered(), Some(2));

    p.retree(&t, &cx);
    assert_eq!(p.hovered(), Some(2), "the second Disk stays lit");
    p.retree(&rows(false), &cx);
    assert_eq!(p.hovered(), None, "a row greyed since is no longer lit");
}

#[test]
fn a_retreed_submenu_closes_once_its_row_greys() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    p.key(&t, MenuKey::Down, &cx);
    p.key(&t, MenuKey::Right, &cx);
    assert_eq!(p.depth(), 2);

    let mut greyed = t.clone();
    greyed.items[1] = greyed.items[1].clone().enabled(false);
    p.retree(&greyed, &cx);
    assert_eq!(p.depth(), 1);
}

#[test]
fn a_retreed_submenu_follows_its_row_moved_by_a_row_above_it() {
    let theme = wide_theme();
    let text = TextRenderer::load(&FontConfig::default());
    let cx = nested_ctx(&theme, &text);
    let t = nested_tree();
    let mut p = PopupMenu::open(&t, (100, 50), &cx, true);
    p.key(&t, MenuKey::Down, &cx);
    p.key(&t, MenuKey::Right, &cx);
    assert_eq!(p.depth(), 2);

    let mut more = t.clone();
    more.items.insert(0, MenuItem::item("&Open"));
    more.children.insert(0, None);
    p.retree(&more, &cx);
    let mut fresh = PopupMenu::open(&more, (100, 50), &cx, true);
    fresh.key(&more, MenuKey::Down, &cx);
    fresh.key(&more, MenuKey::Down, &cx);
    fresh.key(&more, MenuKey::Right, &cx);
    assert_eq!(p.depth(), 2, "the submenu stays open");
    assert_eq!(
        p.levels()[1].origin,
        fresh.levels()[1].origin,
        "beside its row, as a submenu opened there"
    );
}
