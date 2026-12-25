use super::*;

#[test]
fn the_small_glass_orbs_disc_is_start_above_the_bar_and_its_glow_is_not() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
    let m = Metrics { taskbar_height: 30, ..theme.metrics.clone() };
    let shape = crate::glass::small_bar_style(&Default::default()).taskbar;
    let l = TaskbarLayout::compute(&m, &shape, 1920, true, counts(0, 2, 0), 30);
    let across = |y: i32| (0..54).filter(|&x| l.hit(x, y) == TaskbarHit::Start).count();
    assert_eq!(
        [-6, -5, -1].map(across),
        [0, 8, 24],
        "px of Start over the disc, its top, its foot"
    );
    for (x, y, what) in [(10, -1, "beside the disc"), (26, -8, "the glow"), (100, -1, "a button")] {
        assert_eq!(l.hit(x, y), TaskbarHit::Nothing, "{what}");
    }
    let shape = theme.taskbar_shape();
    let full = TaskbarLayout::compute(&theme.metrics, &shape, 1920, true, counts(0, 2, 0), 30);
    assert_eq!(full.hit(26, -1), TaskbarHit::Nothing, "the glow over the 40 px bar");
}

#[test]
fn a_small_glass_orbs_access_bounds_take_in_its_disc_past_the_bar() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
    let m = Metrics { taskbar_height: 30, ..theme.metrics.clone() };
    let shape = crate::glass::small_bar_style(&Default::default()).taskbar;
    let bounds = |l: &TaskbarLayout| {
        let mut t = Tree::window("Taskbar", (l.width, l.height));
        access(l, &TaskbarNames::default(), &mut t, access::ROOT);
        let b = t.get(t.find(Role::Button, "Start").unwrap()).unwrap().bounds().unwrap();
        (b.x0, b.y0, b.x1, b.y1)
    };
    let l = TaskbarLayout::compute(&m, &shape, 1920, true, counts(0, 2, 0), 30);
    assert_eq!(bounds(&l), (0.0, -5.0, 54.0, 30.0), "Start reaches from (0, -5) to (54, 30)");
    assert_eq!(bounds(&l.on_edge(Edge::Top)), (0.0, 0.0, 54.0, 35.0), "and under a Top bar");
    let full = TaskbarLayout::compute(
        &theme.metrics,
        &theme.taskbar_shape(),
        1920,
        true,
        counts(0, 2, 0),
        30,
    );
    assert_eq!(
        bounds(&full),
        (0.0, 0.0, 54.0, 40.0),
        "on the 40 px bar Start is its button, (0, 0) to (54, 40)"
    );
}

#[test]
fn icon_buttons_past_the_row_wait_behind_the_more_cell() {
    let mut l = TaskbarLayout::compute(
        &Metrics::default(),
        &TaskbarShape::CLASSIC,
        200,
        true,
        counts(0, 10, 0),
        30,
    );
    l.lay_tasks(&Metrics::default(), &TaskbarShape::CLASSIC, &[1; 10], TaskRow::Icons);
    assert_eq!(l.tasks_limit(), 146);
    assert_eq!(l.more, Some(Rect::new(132, 4, 14, 22)));
    assert_eq!(l.tasks.len(), 2);
    assert_eq!(l.stacks.len(), 2, "a stack for every laid-out button");
}

#[test]
fn an_at_least_row_stops_shrinking_and_leaves_the_rest_out() {
    let m = Metrics::default();
    let mut l = classic_row(20);
    let avail = l.tasks_limit() - l.tasks_x();
    assert!(l.tasks[0].width < 62, "20 shared buttons are narrower");
    l.lay_tasks(&m, &TaskbarShape::CLASSIC, &[1; 20], TaskRow::AtLeast(62));
    let narrowest = l.tasks.iter().map(|r| r.width).min().unwrap();
    assert!(
        narrowest >= 62 && l.tasks.iter().all(|r| r.width - narrowest <= 1),
        "at least 62 px, the room up to the » spread over them"
    );
    assert_eq!(l.tasks.len() as i32, (avail + TASK_GAP) / (62 + TASK_GAP));
    assert!(l.tasks.last().unwrap().right() <= l.tasks_limit());
    let mut roomy = classic_row(2);
    roomy.lay_tasks(&m, &TaskbarShape::CLASSIC, &[1, 1], TaskRow::AtLeast(62));
    assert_eq!(roomy.tasks, classic_row(2).tasks);
}

#[test]
fn an_at_least_row_never_passes_the_widest_button() {
    let m = Metrics { task_button_max_width: 40, ..Metrics::default() };
    let mut l = TaskbarLayout::compute(&m, &TaskbarShape::CLASSIC, 800, true, counts(0, 2, 0), 30);
    l.lay_tasks(&m, &TaskbarShape::CLASSIC, &[1, 1], TaskRow::AtLeast(62));
    assert!(l.tasks.iter().all(|r| r.width == 40), "{:?}", l.tasks);
}

#[test]
fn a_pinned_app_without_windows_takes_an_icon_slot_and_labels_share_the_rest() {
    let m = Metrics::default();
    let mut l = classic_row(3);
    l.lay_tasks(&m, &TaskbarShape::CLASSIC, &[0, 1, 1], TaskRow::Shared);
    assert_eq!(
        l.tasks,
        vec![Rect::new(59, 4, 22, 22), Rect::new(84, 4, 160, 22), Rect::new(247, 4, 160, 22),]
    );
    assert!(l.pinned_idle(0) && !l.pinned_idle(1) && !l.pinned_idle(2));
    let mut l = classic_row(8);
    let avail = l.tasks_limit() - l.tasks_x();
    l.lay_tasks(&m, &TaskbarShape::CLASSIC, &[1, 0, 1, 1, 1, 1, 1, 1], TaskRow::Shared);
    assert_eq!(l.tasks[1].width, 22);
    assert_eq!(l.tasks[0].width, (avail - 25 - TASK_GAP * 6) / 7);
    assert_eq!(l.tasks[2].x, l.tasks[1].x + 25);
}

#[test]
fn glass_labelled_buttons_abut_160_px_wide_after_the_pinned_slots() {
    let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
    let (m, shape) = (&theme.metrics, theme.taskbar_shape());
    let mut l = TaskbarLayout::compute(m, &shape, 1920, true, counts(0, 6, 0), 30);
    l.lay_tasks(m, &shape, &[0, 0, 0, 1, 1, 1], TaskRow::AtLeast(62));
    let xs: Vec<i32> = l.tasks.iter().map(|r| r.x).collect();
    assert_eq!(xs, [59, 121, 183, 245, 405, 565]);
    for r in &l.tasks[3..] {
        assert_eq!((r.width, r.height), (160, 40), "a labelled slot at {}", r.x);
    }
}

#[test]
fn a_labelled_button_keeps_the_icon_gap_before_an_idle_pin() {
    use crate::interface::Interface;
    for (i, icon_gap) in [(Interface::Glass, 2), (Interface::Classic, 3)] {
        let theme = crate::interfaces::theme_for(i);
        let (m, shape) = (&theme.metrics, theme.taskbar_shape());
        for (width, row) in [(1920, TaskRow::AtLeast(62)), (700, TaskRow::Shared)] {
            let mut l = TaskbarLayout::compute(m, &shape, width, true, counts(0, 5, 0), 30);
            l.lay_tasks(m, &shape, &[1, 0, 1, 1, 0], row);
            assert_eq!(l.tasks.len(), 5, "{i:?} at {width}: every slot fits");
            let gaps: Vec<i32> = l.tasks.windows(2).map(|p| p[1].x - p[0].right()).collect();
            let labelled = shape.labelled.gap;
            assert_eq!(
                gaps,
                [icon_gap, icon_gap, labelled, icon_gap],
                "{i:?} at {width}: a pinned icon is {icon_gap} px from its neighbours"
            );
            assert!(l.tasks[4].right() <= l.tasks_limit(), "{i:?} at {width}");
        }
    }
}

fn bar_1920(i: crate::interface::Interface, strip: bool) -> TaskbarLayout {
    let theme = crate::interfaces::theme_for(i);
    let c = TaskbarCounts { tasks: 2, tray: 2, show_desktop: strip, ..TaskbarCounts::default() };
    TaskbarLayout::compute(&theme.metrics, &theme.taskbar_shape(), 1920, true, c, 40)
}

#[test]
fn each_look_ends_its_bar_in_its_own_show_desktop_strip() {
    use crate::interface::Interface;
    for (i, strip, gap) in [
        (Interface::Classic, Rect::new(1896, 4, 22, 22), 2),
        (Interface::Blue, Rect::new(1895, 3, 25, 25), 12),
        (Interface::Glass, Rect::new(1905, 0, 15, 40), 2),
    ] {
        let (off, on) = (bar_1920(i, false), bar_1920(i, true));
        assert_eq!(off.show_desktop, None, "{i:?}: no strip with the key off");
        assert_eq!(off.clock.right(), 1920 - gap, "{i:?}: the clock ends {gap} px in");
        assert_eq!(on.show_desktop, Some(strip), "{i:?}: the strip's rect");
        assert_eq!(on.clock.right(), strip.x - gap, "{i:?}: the clock {gap} px before it");
        let dx = off.clock.x - on.clock.x;
        assert_eq!(dx, 1920 - strip.x, "{i:?}: the clock moves by the strip");
        for (a, b) in off.tray.iter().zip(&on.tray) {
            assert_eq!(a.x - b.x, dx, "{i:?}: the tray moves with the clock");
        }
        assert_eq!(off.tasks_limit() - on.tasks_limit(), dx, "{i:?}: the row");
        assert!(on.notification.right() <= strip.x, "{i:?}: the well stops short");
        assert_eq!(on.width, 1920, "{i:?}: the bar keeps its width");
        assert_eq!(on.scaled(2).show_desktop, Some(strip.scaled(2)));
    }
    let glass = bar_1920(Interface::Glass, true);
    assert_eq!(glass.notification.right(), 1905, "Glass's well runs to the strip");
}

#[test]
fn the_show_desktop_strip_takes_its_own_clicks() {
    use crate::interface::Interface;
    let l = bar_1920(Interface::Glass, true);
    assert_eq!(l.hit(1905, 0), TaskbarHit::ShowDesktop);
    assert_eq!(l.hit(1919, 39), TaskbarHit::ShowDesktop);
    assert_eq!(l.hit(1903, 20), TaskbarHit::Nothing, "the gap after the clock");
    assert_eq!(l.hit(l.clock.x + 2, 20), TaskbarHit::Clock);
    let off = bar_1920(Interface::Glass, false);
    assert_eq!(off.hit(1919, 20), TaskbarHit::Nothing, "no strip, the well");
    let classic = bar_1920(Interface::Classic, true);
    assert_eq!(classic.hit(1900, 10), TaskbarHit::ShowDesktop);
    assert_eq!(classic.hit(1918, 10), TaskbarHit::Nothing, "the 2 px margin");
}

#[test]
fn access_names_the_show_desktop_strip() {
    use crate::interface::Interface;
    let tree_of = |l: &TaskbarLayout| {
        let mut t = Tree::window("Taskbar", (l.width, l.height));
        access(l, &TaskbarNames::default(), &mut t, access::ROOT);
        t
    };
    let l = bar_1920(Interface::Glass, true);
    let t = tree_of(&l);
    let id = t.find(Role::Button, "Show desktop").expect("a Show desktop button");
    assert_eq!(t.get(id).unwrap().bounds().map(|b| b.x0), Some(1905.0), "at the strip");
    let t = tree_of(&bar_1920(Interface::Glass, false));
    assert!(t.find(Role::Button, "Show desktop").is_none(), "none without it");
}
