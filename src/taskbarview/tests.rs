use super::*;
use crate::menuview::MenuRoot;

fn picture(h: &crate::harness::Harness) -> Canvas {
    (h.state.bars[0].picture(&h.state.scene)).expect("the bar's picture")
}

#[test]
fn a_top_bars_held_orb_stands_over_the_menu_below_the_bar() {
    use reprisekit::taskbar::Edge;
    let style = reprisekit::glass::small_bar_style(&Default::default());
    let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
    let m = Metrics { taskbar_height: reprisekit::glass::SMALL_TASKBAR_HEIGHT, ..theme.metrics };
    let l = TaskbarLayout::compute(&m, &style.taskbar, 800, true, TaskbarCounts::default(), 40)
        .on_edge(Edge::Top);
    assert_eq!(
        l.start_orb(false),
        Some(Rect::new(0, 30, 54, 13)),
        "at rest the orb's buffer is the 13 rows below the bar"
    );
    assert!(!stands_over_menu(&l, false, false), "at rest it stays with the bar");
    assert!(stands_over_menu(&l, true, false), "held it stands over the menu");
    assert!(!stands_over_menu(&l, true, true), "under a fullscreen window it stays with the bar");
}

#[test]
fn a_bar_moved_under_a_still_pointer_lights_only_the_cell_under_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.pointer_to(4.0, 764.0);
    assert!(h.state.bars[0].start_hot);
    let mut top = h.state.config.clone();
    top.taskbar.position = reprisekit::taskbar::Edge::Top;
    crate::configwatch::reload(&mut h.state, top);
    h.dispatch();
    assert!(!h.state.bars[0].start_hot);
    h.pointer_to(4.0, 4.0);
    let mut bottom = h.state.config.clone();
    bottom.taskbar.position = reprisekit::taskbar::Edge::Bottom;
    crate::configwatch::reload(&mut h.state, bottom);
    h.dispatch();
    assert!(!h.state.bars[0].start_hot);
    let mut top = h.state.config.clone();
    top.taskbar.position = reprisekit::taskbar::Edge::Top;
    crate::configwatch::reload(&mut h.state, top);
    h.dispatch();
    assert!(h.state.bars[0].start_hot);
}

/// A Glass bar with the pointer just moved onto its one task button.
fn glass_button_entered(effects: &str) -> (crate::harness::Harness, crate::harness::TestClient) {
    let text = format!("[appearance]\ninterface = \"glass\"\n[effects]\n{effects}");
    let (mut h, mut c) = crate::harness::Harness::with_toml(&text).screen_and_client();
    h.map_titled(&mut c, "editor", "one", (300, 200));
    h.run_for(50);
    let bar = &h.state.bars[0];
    let r = *bar.layout.tasks.first().expect("a task button");
    let s = h.state.bar_drawn(&bar.output).shown;
    let (x, y) = (s.x + r.x + r.width / 2, s.y + r.y + r.height / 2);
    h.pointer_to(f64::from(x), f64::from(y));
    assert!(h.state.bars[0].task_hot.is_some(), "the button is hot");
    (h, c)
}

#[test]
fn entering_a_glass_task_button_redraws_its_spot_each_tick_until_whole() {
    let (mut h, _c) = glass_button_entered("");
    assert!(h.state.bars[0].spot_fading, "the first draw shows the spot part-faded");
    let draws = h.state.bars[0].draws;
    h.run_for(u64::from(h.state.config.effects.hover_in_ms) + 200);
    let bar = &h.state.bars[0];
    assert!(!bar.spot_fading);
    assert!(
        bar.draws > draws + 2,
        "the tick redrew the bar as it faded: {} draws",
        bar.draws - draws
    );
    assert!(h.state.bar_shared.spot_timer.is_none(), "the whole spot disarms the tick");
    let draws = h.state.bars[0].draws;
    h.run_for(100);
    assert_eq!(
        h.state.bars[0].draws, draws,
        "a whole spot under a still pointer draws nothing more"
    );
}

#[test]
fn a_touch_drag_over_a_glass_task_button_puts_its_spot_under_the_finger() {
    let (mut h, mut c) =
        crate::harness::Harness::with_toml("[appearance]\ninterface = \"glass\"\n")
            .screen_and_client();
    h.map_titled(&mut c, "test.target", "Target", (300, 200));
    let source = h.map_titled(&mut c, "test.source", "Source", (300, 200));
    h.run_for(50);
    h.add_touchscreen();
    c.bind_touch();
    h.roundtrip(&mut c);
    h.pointer_to(5.0, 5.0);
    let (x, y) = h.centre(source.id);
    h.finger_down(0, x, y);
    h.roundtrip(&mut c);
    c.start_touch_text_drag(source.shell);
    h.roundtrip(&mut c);
    assert!(h.state.drag_finger().is_some());
    let bar = &h.state.bars[0];
    let r = bar.layout.tasks[0];
    let s = h.state.bar_drawn(&bar.output).shown;
    let y = f64::from(s.y + r.y + r.height / 2);
    for along in [12, 40] {
        h.finger_to(0, f64::from(s.x + r.x + along), y);
        assert!(h.state.bars[0].task_hot.is_some(), "the button is hot");
        assert_eq!(h.state.bars[0].task_hot_x, Some(along), "the spot sits under the finger");
    }
}

#[test]
fn a_redraw_from_elsewhere_that_draws_a_fading_spot_arms_the_tick() {
    let (mut h, _c) = glass_button_entered("");
    h.run_for(u64::from(h.state.config.effects.hover_in_ms) + 200);
    assert!(h.state.bar_shared.spot_timer.is_none(), "whole and still");
    let now = std::time::Instant::now();
    h.state.bars[0].spot_fade =
        reprisekit::anim::Tween::new(0.0, 1.0, now, 120, Default::default());
    h.state.redraw_taskbars();
    assert!(h.state.bars[0].spot_fading, "the redraw drew the spot part-faded");
    assert!(h.state.bar_shared.spot_timer.is_some(), "and armed the tick");
}

#[test]
fn hover_in_ms_0_lights_the_spot_at_once() {
    let (h, _c) = glass_button_entered("hover_in_ms = 0\n");
    assert!(!h.state.bars[0].spot_fading);
}

#[test]
fn redrawing_the_taskbars_asks_only_the_outputs_whose_bar_changed() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let tree =
        (h.state.bars.iter()).find(|b| b.output.name() == "TEST-1").expect("TEST-1's bar").tree;
    let redraw = |h: &mut crate::harness::Harness, one: bool| match one {
        true => h.state.redraw_taskbar(tree),
        false => h.state.redraw_taskbars(),
    };
    for one in [false, true] {
        h.state.bar_mut(tree).unwrap().start_pressed = false;
        redraw(&mut h, one);
        crate::backend::take_asks();
        redraw(&mut h, one);
        assert_eq!(crate::backend::take_asks(), vec![], "no bar changed, one {one}");
        h.state.bar_mut(tree).unwrap().start_pressed = true;
        redraw(&mut h, one);
        assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"], "Start pressed, one {one}");
    }
}

#[test]
fn an_untitled_window_goes_by_its_apps_name() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![reprisefs::apps::AppEntry {
        shown: false,
        ..crate::harness::app("gcr-prompter.desktop", "Access Prompt", "gcr-prompter")
    }];
    let (mut c, _) = h.client("gcr-prompter", 300, 200);
    h.map_toplevel(&mut c, "org.example.Tool", 300, 200);
    h.map_titled(&mut c, "editor", "notes.txt", (300, 200));
    h.dispatch();
    let bar = &h.state.bars[0];
    let drawn: Vec<String> = (bar.drawn.as_ref().expect("the bar is drawn").state.tasks.iter())
        .map(|t| t.title.clone())
        .collect();
    assert_eq!(drawn, ["Access Prompt", "Tool", "notes.txt"]);
    let named: Vec<String> =
        (0..3).filter_map(|i| h.state.task_button_name(bar, i).map(|(n, _)| n)).collect();
    assert_eq!(named, drawn, "the buttons' accessible names read the same");
    let entry = crate::switcherview::Entry::Window(h.state.windows[0].id);
    assert_eq!(h.state.entry_title(entry), "Access Prompt", "Alt+Tab names it too");
    assert!(h.state.pager_tip(0).contains("Access Prompt\nTool\nnotes.txt"));
}

fn retitle(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    t: crate::harness::Toplevel,
    title: &str,
) {
    h.until("the titles drawn", |s| s.title_draws_at_once(t.id));
    crate::backend::take_asks();
    c.side.shells[t.shell].toplevel.set_title(title.into());
    c.side.shells[t.shell].surface.commit();
    h.roundtrip(c);
    h.dispatch();
}

mod under_a_lock {
    use super::retitle;
    use crate::backend::{take_asks, take_scene_outputs};
    use crate::harness::{Harness, TestClient, Toplevel};

    /// TEST-1 with a window titled "one" on its bar.
    fn desktop() -> (Harness, TestClient, Toplevel) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.lock.helpers = crate::lockview::Helpers {
            password: |_, _| std::process::Command::new("false"),
            finger: |_| None,
            ..Default::default()
        };
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "editor", "one", (300, 200));
        h.dispatch();
        (h, c, t)
    }

    /// Waits first until a held-back title redraw has drawn and the wait after it is over.
    fn drawn(h: &Harness) -> &crate::taskbarview::DrawnBar {
        h.state.bars[0].drawn.as_ref().expect("the bar is drawn")
    }

    fn titles(h: &Harness) -> Vec<String> {
        (drawn(h).state.tasks.iter()).map(|t| t.title.clone()).collect()
    }

    fn lock(h: &mut Harness) {
        crate::lockview::lock(&mut h.state);
        h.dispatch();
        take_asks();
    }

    #[test]
    fn a_retitle_under_the_lock_redraws_the_bar_and_asks_no_frame() {
        let (mut h, mut c, t) = desktop();
        retitle(&mut h, &mut c, t, "two");
        assert_eq!(take_scene_outputs(), ["TEST-1"], "unlocked, the bar shows");
        lock(&mut h);
        retitle(&mut h, &mut c, t, "three");
        assert_eq!(titles(&h), ["three"], "the bar redrew");
        assert_eq!(take_asks(), [], "the cover hides the bar and the caption");
    }

    #[test]
    fn a_clock_tick_under_the_lock_asks_no_frame() {
        let (mut h, _c, _t) = desktop();
        let tick = |h: &mut Harness| {
            crate::taskbar::TEST_CLOCK.set(crate::taskbar::TEST_CLOCK.get() + 60);
            let was = drawn(h).state.clock.clone();
            h.state.redraw_taskbars();
            assert_ne!(drawn(h).state.clock, was, "the clock turned");
            take_scene_outputs()
        };
        assert_eq!(tick(&mut h), ["TEST-1"], "unlocked, the clock shows");
        lock(&mut h);
        assert_eq!(tick(&mut h), Vec::<String>::new());
    }

    #[test]
    fn typing_on_the_lock_screen_asks_for_a_frame() {
        let (mut h, _c, _t) = desktop();
        lock(&mut h);
        crate::lockview::type_text(&mut h.state, "a");
        assert_eq!(take_scene_outputs(), ["TEST-1"]);
    }

    #[test]
    fn an_unlock_asks_for_a_frame_and_shows_the_bar_redrawn_under_the_lock() {
        let (mut fresh, mut fc, ft) = desktop();
        retitle(&mut fresh, &mut fc, ft, "three");
        let (mut h, mut c, t) = desktop();
        lock(&mut h);
        retitle(&mut h, &mut c, t, "three");
        crate::lockview::unlock(&mut h.state);
        assert_eq!(take_scene_outputs(), ["TEST-1"]);
        let bar = h.state.bars[0].tree;
        let o = h.state.scene.outputs()[0].clone();
        assert_eq!(h.state.outputs_of_nodes(&[bar.into()]), [o], "nothing covers the bar");
        assert!(
            super::picture(&h).pixels == super::picture(&fresh).pixels,
            "the bar shows the title it took under the lock"
        );
    }
}

mod per_bar {
    use super::retitle;
    use crate::backend::{take_asks, take_scene_outputs};
    use crate::harness::{Harness, TestClient, Toplevel};

    /// Side by side, with a window titled "one" on TEST-1.
    fn two_outputs(config: &str) -> (Harness, TestClient, Toplevel) {
        let config = format!("{config}\n[effects]\nwindow_animation = false\n");
        let mut h = Harness::with_toml(&config);
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "editor", "one", (300, 200));
        h.dispatch();
        (h, c, t)
    }

    fn titles(h: &Harness, output: &str) -> Vec<String> {
        let bar =
            (h.state.bars.iter()).find(|b| b.output.name() == output).expect("the output's bar");
        let drawn = bar.drawn.as_ref().expect("the bar is drawn");
        (drawn.state.tasks.iter()).map(|t| t.title.clone()).collect()
    }

    #[test]
    fn a_button_change_asks_no_frame_of_an_auto_hidden_bar() {
        let (mut h, mut c, t) = two_outputs("[taskbar]\nauto_hide = true");
        h.pointer_to(700.0, 767.0);
        h.until("TEST-2's bar hidden", |s| {
            let out = s.scene.outputs().iter().find(|x| x.name() == "TEST-2");
            out.is_some_and(|o| s.bar_hide.drawn(o) == 1.0)
        });
        // The bar's rows on its output, against its thickness.
        let rows = |h: &Harness, o: &str| {
            let out = (h.state.scene.outputs().iter()).find(|x| x.name() == o).expect("the output");
            let p = h.state.bar_drawn(out);
            (768 - p.screen_side(), p.thickness)
        };
        let (on, thick) = rows(&h, "TEST-1");
        assert_eq!(on, thick, "the pointer at its edge keeps TEST-1's bar out");
        let (on, thick) = rows(&h, "TEST-2");
        assert!(on < thick, "TEST-2's bar hid: {on} of {thick} rows show");
        retitle(&mut h, &mut c, t, "two");
        assert_eq!(titles(&h, "TEST-2"), ["two"], "the hidden bar redrew");
        assert_eq!(take_scene_outputs(), ["TEST-1"]);
        h.state.set_minimized(t.id, true);
        assert_eq!(take_scene_outputs(), ["TEST-1"]);
    }

    #[test]
    fn each_bar_draws_once_per_window_or_desktop_change() {
        let (mut h, mut c, one) = two_outputs("[workspaces]\ncount = 2");
        // Buttons coming and going draw again on the frame clock.
        h.state.config.effects.task_button_slide = false;
        let settled = std::time::Instant::now() + std::time::Duration::from_secs(1);
        crate::animclock::step(&mut h.state, settled);
        let two = h.map_titled(&mut c, "other", "two", (300, 200));
        h.dispatch();
        let draws = |h: &Harness| h.state.bars.iter().map(|b| b.draws).collect::<Vec<_>>();
        let once = |h: &mut Harness, what: &str, f: &mut dyn FnMut(&mut Harness)| {
            let was = draws(h);
            f(h);
            h.dispatch();
            let now = draws(h);
            let per: Vec<usize> = now.iter().zip(&was).map(|(n, w)| n - w).collect();
            assert_eq!(per, [1, 1], "{what}: draws per bar");
        };
        assert_eq!(h.state.focused, Some(two.id));
        once(&mut h, "minimize", &mut |h| h.state.set_minimized(two.id, true));
        assert_eq!(h.state.focused, Some(one.id), "the focus moved on");
        once(&mut h, "restore", &mut |h| h.state.set_minimized(two.id, false));
        once(&mut h, "move to a desktop", &mut |h| h.state.move_to_desktop(&[two.id], 1));
        assert_eq!(h.state.focused, Some(one.id), "the focus moved on");
        once(&mut h, "switch desktop", &mut |h| h.state.switch_desktop(1));
        assert_eq!(h.state.focused, Some(two.id), "the desktop's window took focus");
        once(&mut h, "switch back", &mut |h| h.state.switch_desktop(0));
        let mut three = None;
        once(&mut h, "map", &mut |h| {
            three = Some(h.map_titled(&mut c, "third", "three", (300, 200)));
        });
        let three = three.expect("mapped");
        assert_eq!(h.state.focused, Some(three.id));
        once(&mut h, "close", &mut |h| {
            c.destroy(three);
            h.roundtrip(&mut c);
        });
        assert_eq!(h.state.focused, Some(one.id), "the focus moved on");
    }

    #[test]
    fn per_monitor_buttons_follow_each_window_to_its_screens_bar() {
        let (mut h, mut c, one) = two_outputs("[taskbar]\nper_monitor_buttons = true");
        let two = h.map_titled(&mut c, "other", "two", (300, 200));
        h.dispatch();
        let at = |h: &Harness| (titles(h, "TEST-1"), titles(h, "TEST-2"));
        h.state.move_to(one.id, 100, 100);
        h.state.move_to(two.id, 1124, 100);
        h.dispatch();
        assert_eq!(at(&h), (vec!["one".into()], vec!["two".into()]));
        let w = h.state.win(one.id).unwrap().frame_rect().width;
        h.state.move_to(one.id, 1024 - w / 2 - 1, 100);
        h.dispatch();
        assert_eq!(
            at(&h).0,
            ["one"],
            "a window across the seam stays with the screen holding its centre"
        );
        h.state.drag_to(one.id, 1024 - w / 2 + 1, 100);
        h.state.settle_moves();
        h.dispatch();
        assert_eq!(
            at(&h),
            (vec![], vec!["one".into(), "two".into()]),
            "its centre crossed the seam; the row keeps opening order"
        );
        h.state.set_minimized(one.id, true);
        h.dispatch();
        assert_eq!(at(&h).1, ["one", "two"]);
    }

    fn bar_outputs(h: &Harness) -> Vec<String> {
        (h.state.bars.iter()).map(|b| b.output.name()).collect()
    }

    fn output(h: &Harness, name: &str) -> smithay::output::Output {
        (h.state.scene.outputs().iter()).find(|o| o.name() == name).cloned().expect("the output")
    }

    #[test]
    fn on_one_display_the_primary_bar_lists_every_window() {
        let one_bar = "[taskbar]\nall_displays = false\nper_monitor_buttons = true";
        for (config, bars) in [("", &["TEST-1", "TEST-2"][..]), (one_bar, &["TEST-1"])] {
            let (mut h, mut c, one) = two_outputs(config);
            let two = h.map_titled(&mut c, "other", "two", (300, 200));
            h.dispatch();
            h.state.move_to(one.id, 100, 100);
            h.state.move_to(two.id, 1124, 100);
            h.dispatch();
            assert_eq!(bar_outputs(&h), bars);
            for o in bars {
                assert_eq!(titles(&h, o), ["one", "two"], "{o} with {config:?}");
            }
        }
    }

    #[test]
    fn all_displays_turns_the_other_bars_on_and_off_live() {
        let (mut h, mut c, t) = two_outputs("");
        h.state.move_to(t.id, 1124, 100);
        h.state.set_maximized(t.id, true);
        h.roundtrip(&mut c);
        let height = |h: &Harness| h.state.win(t.id).unwrap().frame_rect().height;
        let with_bar = height(&h);
        assert!(with_bar < 768);
        let reload = |h: &mut Harness, all: bool| {
            let mut cfg = h.state.config.clone();
            cfg.taskbar.all_displays = all;
            crate::configwatch::reload(&mut h.state, cfg);
            h.dispatch();
        };
        reload(&mut h, false);
        h.roundtrip(&mut c);
        assert_eq!(bar_outputs(&h), ["TEST-1"]);
        assert_eq!(height(&h), 768);
        reload(&mut h, true);
        h.roundtrip(&mut c);
        assert_eq!(bar_outputs(&h), ["TEST-1", "TEST-2"]);
        assert_eq!(height(&h), with_bar);
    }

    #[test]
    fn on_one_display_the_bar_follows_the_primary() {
        let (mut h, _c, _t) = two_outputs("[taskbar]\nall_displays = false");
        assert!(h.state.set_primary("TEST-2"));
        h.dispatch();
        assert_eq!(bar_outputs(&h), ["TEST-2"]);
        let one = output(&h, "TEST-1");
        assert_eq!(h.state.usable_area(Some(&one)), h.state.layout_box(Some(&one)));
    }

    /// The bar is on TEST-1 alone, the pointer on TEST-2.
    fn one_hidden_bar() -> (Harness, TestClient, Toplevel, smithay::output::Output) {
        let (mut h, c, t) = two_outputs("[taskbar]\nall_displays = false\nauto_hide = true");
        let one = output(&h, "TEST-1");
        h.pointer_to(1500.0, 300.0);
        h.until("TEST-1's bar hidden", |s| s.bar_hide.drawn(&one) == 1.0);
        (h, c, t, one)
    }

    #[test]
    fn on_one_display_a_window_on_another_wanting_attention_reveals_the_bar() {
        let (mut h, _c, t, one) = one_hidden_bar();
        h.state.move_to(t.id, 1124, 100);
        h.state.ask_attention(t.id);
        h.until("TEST-1's bar shown", |s| s.bar_hide.drawn(&one) == 0.0);
    }

    #[test]
    fn on_one_display_alt_tab_on_another_reveals_the_bar() {
        let (mut h, _c, _t, one) = one_hidden_bar();
        let two = output(&h, "TEST-2");
        crate::autohideview::keys(&mut h.state, &two, false);
        h.until("TEST-1's bar shown", |s| s.bar_hide.drawn(&one) == 0.0);
    }

    #[test]
    fn on_one_display_the_notification_history_opens_on_the_bars_display() {
        let (mut h, _c, _t) = two_outputs("[taskbar]\nall_displays = false");
        h.pointer_to(1500.0, 300.0);
        crate::notifycenter::toggle_answering(&mut h.state);
        let at = crate::notifycenter::open_on(&h.state).map(|o| o.name());
        assert_eq!(at.as_deref(), Some("TEST-1"));
    }

    #[test]
    fn on_one_display_lock_mode_keeps_the_console_bar_and_bars_the_remote_primary() {
        let (mut h, _c, _t) = two_outputs("[taskbar]\nall_displays = false");
        let one = output(&h, "TEST-1");
        let area = h.state.usable_area(Some(&one));
        assert!(area.height < 768);
        let (_portal, _lock) =
            h.begin_lock_mode(&[(0, 0, 1280, 720, 100), (1280, 0, 1280, 720, 100)]);
        h.dispatch();
        assert!(crate::console::remote_side(&h.state));
        let remotes = crate::virtualout::remote_outputs(&h.state);
        assert_eq!(remotes.len(), 2);
        assert_eq!(bar_outputs(&h), ["TEST-1".to_string(), remotes[0].name()]);
        let now = h.state.usable_area(Some(&one));
        let (dx, size) = (h.state.layout_box(Some(&one)).x, (now.width, now.height));
        assert_eq!((now.x - dx, now.y, size), (area.x, area.y, (area.width, area.height)));
        let two = output(&h, "TEST-2");
        let bar = |o: &smithay::output::Output| h.state.bar_for(o).map(|b| b.output.name());
        assert_eq!(bar(&remotes[1]), Some(remotes[0].name()), "the remote side's bar");
        assert_eq!(bar(&two), Some("TEST-1".into()), "the console's bar");
    }

    #[test]
    fn retitling_a_window_on_another_desktop_asks_no_frame() {
        let (mut h, mut c, t) = two_outputs("[workspaces]\ncount = 2");
        h.state.move_to_desktop(&[t.id], 1);
        h.dispatch();
        retitle(&mut h, &mut c, t, "two");
        assert_eq!(take_asks(), []);
    }
}

#[test]
fn a_redraw_draws_again_only_the_cells_that_changed() {
    for interface in ["classic", "blue", "glass"] {
        let toml = format!(
            "[appearance]\ninterface = \"{interface}\"\n[effects]\ntask_button_slide = false\n"
        );
        let (mut h, mut c) = crate::harness::Harness::with_toml(&toml).screen_and_client();
        let one = h.map_titled(&mut c, "editor", "one", (300, 200));
        h.map_titled(&mut c, "other", "two", (300, 200));
        h.dispatch();
        let redraw = |h: &mut crate::harness::Harness| {
            h.state.bars[0].drawn_parts.clear();
            h.state.redraw_taskbars();
            let b = &h.state.bars[0];
            let d = b.drawn.as_ref().expect("drawn");
            assert!(
                picture(h).pixels == h.bar_whole(d.target).pixels,
                "{interface}: the bar as a full draw gives it"
            );
            (b.drawn_parts.clone(), d.layout.clone())
        };
        let (parts, _) = redraw(&mut h);
        assert_eq!(parts, [None], "{interface}: nothing changed");
        crate::taskbar::TEST_CLOCK.set(crate::taskbar::TEST_CLOCK.get() + 60);
        let (parts, l) = redraw(&mut h);
        let clock = |r: &Rect| r.x <= l.clock.x && r.right() >= l.clock.right();
        match parts[..] {
            [Some(r)] => assert!(clock(&r) && r.x > l.tasks[1].right(), "{interface}: {r:?}"),
            _ => panic!("{interface}: the clock turned: {parts:?}"),
        }
        h.state.notify.log.dnd = true;
        redraw(&mut h);
        h.state.notify.log.unseen = 2;
        let (parts, l) = redraw(&mut h);
        match parts[..] {
            [Some(r)] => {
                assert!(r.x <= l.tray[0].x && r.x > l.tasks[1].right(), "{interface}: {r:?}")
            }
            _ => panic!("{interface}: the bell's count changed: {parts:?}"),
        }
        let (parts, _) = redraw(&mut h);
        assert_eq!(parts, [None], "{interface}: the bell drawn the same");
        h.state.bars[0].task_hot = Some(TaskKey::Window(one.id));
        let (parts, l) = redraw(&mut h);
        match parts[..] {
            [Some(r)] => {
                assert!(r.x <= l.tasks[0].x && r.right() < l.clock.x, "{interface}: {r:?}")
            }
            _ => panic!("{interface}: the first button lit: {parts:?}"),
        }
    }
}

#[test]
fn a_button_added_or_closed_redraws_from_its_left_neighbour_to_the_end_of_the_row() {
    for interface in ["classic", "blue", "glass"] {
        let toml = format!(
            "[appearance]\ninterface = \"{interface}\"\n[workspaces]\ncount = 2\n\
             [effects]\ntask_button_slide = false\n"
        );
        let (mut h, mut c) = crate::harness::Harness::with_toml(&toml).screen_and_client();
        h.map_titled(&mut c, "editor", "one", (300, 200));
        h.map_titled(&mut c, "other", "two", (300, 200));
        let three = h.map_titled(&mut c, "third", "three", (300, 200));
        // Desktop 2 stays held, so the moves below change no pager cell.
        let four = h.map_titled(&mut c, "fourth", "four", (300, 200));
        h.state.move_to_desktop(&[three.id, four.id], 1);
        h.dispatch();
        h.state.redraw_taskbars();
        let focused = h.state.focused;
        let moved = |h: &mut crate::harness::Harness, to: usize| {
            h.state.bars[0].drawn_parts.clear();
            h.state.move_to_desktop(&[three.id], to);
            h.dispatch();
            h.state.redraw_taskbars();
            assert_eq!(h.state.focused, focused, "{interface}: the focus stays");
            let b = &h.state.bars[0];
            let d = b.drawn.as_ref().expect("drawn");
            assert!(
                picture(h).pixels == h.bar_whole(d.target).pixels,
                "{interface}: the bar as a full draw gives it"
            );
            let parts: Vec<Rect> = b.drawn_parts.iter().flatten().copied().collect();
            let drawn =
                parts.iter().fold(None, |u: Option<Rect>, r| Some(u.map_or(*r, |u| u.union(r))));
            (drawn.expect("a part drawn"), d.layout.clone())
        };
        let (added, l) = moved(&mut h, 0);
        let last = l.tasks.len() - 1;
        let (new, before) = (l.tasks[last], l.tasks[last - 1]);
        assert!(
            added.x >= before.x - 4 && added.x > l.tasks[0].x && added.right() >= new.right(),
            "{interface}: a button added last redraws from its neighbour: {added:?} {l:?}"
        );
        assert!(added.right() < l.clock.x, "{interface}: the clock stays: {added:?}");
        let (closed, after) = moved(&mut h, 1);
        assert_eq!(after.tasks.len(), last, "{interface}: the button closed");
        assert!(
            closed.x >= before.x - 4 && closed.right() >= new.right(),
            "{interface}: a button closed last redraws from its neighbour: {closed:?}"
        );
        assert!(closed.right() < l.clock.x, "{interface}: the clock stays: {closed:?}");
    }
}

#[test]
fn a_resume_redraws_the_clock_and_sets_its_minute_timer_again() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.redraw_taskbars();
    let before = h.state.clock_timer.expect("the minute timer");
    crate::backend::take_asks();
    crate::taskbar::TEST_CLOCK.set(crate::taskbar::TEST_CLOCK.get() + 3600);
    crate::power::report(&mut h.state, crate::power::Report::Resumed);
    assert!(!crate::backend::take_asks().is_empty(), "the clock an hour on asks for a frame");
    let after = h.state.clock_timer.expect("a minute timer");
    assert_ne!(after, before, "set again from the wall clock");
}

#[test]
fn a_prompt_or_sheet_of_a_program_with_no_other_task_button_has_one_for_its_family() {
    use crate::window::{HELP_DIALOG_TAG, PROMPT_TAG};
    let (mut h, mut job) = crate::harness::Harness::new().screen_and_client();
    let progress = h.map_dialog(&mut job, "explorer", None, PROMPT_TAG, (300, 120));
    let failed = h.map_modal(&mut job, "explorer", progress, (200, 100));
    assert_eq!(
        h.state.task_windows(),
        [progress.id],
        "one button: the progress window's, none for the box over it"
    );
    let mut sheet_only = h.connect();
    let sheet = h.map_dialog(&mut sheet_only, "explorer", None, HELP_DIALOG_TAG, (300, 400));
    assert!(h.state.task_windows().contains(&sheet.id));

    let (mut editor, doc) = h.client("notepad", 400, 300);
    let save = h.map_dialog(&mut editor, "notepad", None, PROMPT_TAG, (250, 100));
    let help = h.map_dialog(&mut editor, "notepad", None, HELP_DIALOG_TAG, (250, 100));
    let shown = h.state.task_windows();
    assert!(shown.contains(&doc.id));
    assert!(
        !shown.contains(&save.id) && !shown.contains(&help.id),
        "a program showing a window keeps its prompts and sheets off the taskbar"
    );

    let bar = &h.state.bars[0];
    let i = (bar.slots.iter())
        .position(|s| s.windows == [progress.id])
        .expect("the progress window's task button");
    let tree = bar.tree;
    h.state.task_button_click(tree, i, false);
    assert_eq!(
        h.state.focused,
        Some(failed.id),
        "the button brings the family up with its box on top"
    );
}

fn active_buttons(h: &mut crate::harness::Harness) -> Vec<Vec<WindowId>> {
    h.state.redraw_taskbars();
    let bar = &h.state.bars[0];
    let tasks = &bar.drawn.as_ref().expect("drawn").state.tasks;
    (bar.slots.iter().zip(tasks))
        .enumerate()
        .filter_map(|(i, (s, t))| {
            let named = h.state.task_button_name(bar, i).map(|(_, a)| a);
            assert_eq!(named, Some(t.active), "the name says what the button draws");
            t.active.then(|| s.windows.clone())
        })
        .collect()
}

#[test]
fn a_task_button_draws_active_while_a_box_of_its_window_has_the_keyboard() {
    for (interface, combined) in [("classic", false), ("blue", false), ("glass", true)] {
        let toml = format!("[appearance]\ninterface = \"{interface}\"\n");
        let mut config = crate::config::Config::parse(&toml).unwrap();
        config.remember_windows = false;
        let (mut h, mut c, sibling) =
            crate::harness::Harness::with_config(config).screen_and_window("explorer", 400, 300);
        let folder = h.map_toplevel(&mut c, "explorer", 400, 300);
        let other = h.map_toplevel(&mut c, "notepad", 300, 200);
        let sheet = h.map_dialog(&mut c, "explorer", Some(folder), "", (300, 200));
        let advanced = h.map_modal(&mut c, "explorer", sheet, (120, 60));
        assert_eq!(h.state.focused, Some(advanced.id));
        let button = if combined { vec![sibling.id, folder.id] } else { vec![folder.id] };
        assert_eq!(
            active_buttons(&mut h),
            [button],
            "{interface}: the folder's button while its box has the keyboard"
        );
        h.state.focus_window(other.id);
        assert_eq!(
            active_buttons(&mut h),
            [vec![other.id]],
            "{interface}: the other program's button once it has the keyboard"
        );
    }
}

#[test]
fn a_combined_button_clicked_while_a_box_of_one_window_has_the_keyboard_brings_up_the_next() {
    let mut config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    config.remember_windows = false;
    let (mut h, mut c, one) =
        crate::harness::Harness::with_config(config).screen_and_window("explorer", 400, 300);
    let two = h.map_toplevel(&mut c, "explorer", 400, 300);
    let advanced = h.map_modal(&mut c, "explorer", two, (120, 60));
    assert_eq!(h.state.focused, Some(advanced.id));
    h.state.redraw_taskbars();
    let bar = &h.state.bars[0];
    let i = (bar.slots.iter())
        .position(|s| s.windows == [one.id, two.id])
        .expect("the program's one button");
    let tree = bar.tree;
    h.state.task_button_click(tree, i, false);
    assert_eq!(h.state.focused, Some(one.id), "the window after the box's");
}

#[test]
fn the_pager_underlines_the_desktops_holding_windows_and_its_tip_names_them() {
    let (mut h, mut c) =
        crate::harness::Harness::with_toml("[workspaces]\ncount = 3").screen_and_client();
    let one = h.map_titled(&mut c, "editor", "Notes", (300, 200));
    let two = h.map_titled(&mut c, "calc", "Calculator", (300, 200));
    h.dispatch();
    let drawn = |h: &crate::harness::Harness| -> Vec<bool> {
        let bar = h.state.bars[0].drawn.as_ref().expect("a drawn bar");
        bar.state.pager.iter().map(|p| p.occupied).collect()
    };
    assert_eq!(drawn(&h), [true, false, false]);
    h.state.move_to_desktop(&[two.id], 1);
    h.dispatch();
    assert_eq!(drawn(&h), [true, true, false], "the window's new desktop");
    assert_eq!(h.state.pager_tip(1), "Desktop 2\nCalculator");
    assert_eq!(h.state.pager_tip(2), "Desktop 3", "an empty desktop: its name alone");
    c.destroy(two);
    h.roundtrip(&mut c);
    h.dispatch();
    assert_eq!(drawn(&h), [true, false, false], "closed on another desktop");
    h.state.set_all_desktops(one.id, true);
    h.dispatch();
    assert_eq!(drawn(&h), [false; 3], "a window on every desktop marks none");
}

#[test]
fn a_window_behind_the_more_cell_that_wants_attention_lights_the_cell_and_marks_its_menu_row() {
    use reprisekit::access::accesskit::Role;
    use reprisekit::taskbar::Attention;
    let mut h = crate::harness::Harness::with_toml("[taskbar]\nbuttons = \"never\"\n");
    h.output("TEST-1", 640, 480);
    let mut c = h.connect();
    for i in 0..12 {
        h.map_titled(&mut c, &format!("app{i}"), &format!("w{i}"), (300, 200));
    }
    h.dispatch();
    h.state.redraw_taskbars();
    let more = |h: &crate::harness::Harness| {
        let bar = &h.state.bars[0];
        bar.drawn.as_ref().expect("drawn").state.more.attention
    };
    let more_said = |h: &crate::harness::Harness| {
        let t = h.state.taskbar_access(&h.state.bars[0]);
        let n = t.find(Role::Button, "Show more windows").expect("the » node");
        t.get(n).unwrap().description().map(str::to_owned)
    };
    let marks = |h: &crate::harness::Harness| -> Vec<(bool, Option<String>)> {
        (h.state.menus[0].items.iter())
            .map(|item| match item {
                crate::startmenu::MenuItem::Entry { bold, detail, detail_unseen, .. } => {
                    assert!(detail.is_none() || *detail_unseen, "no greyed detail");
                    (*bold, detail.clone())
                }
                _ => (false, None),
            })
            .collect()
    };
    let bar = &h.state.bars[0];
    let shown = bar.layout.tasks.len();
    assert!(bar.layout.more.is_some(), "twelve buttons overrun 640 px");
    let hidden = bar.slots[shown + 1].windows[0];
    let later = bar.slots[shown + 2].windows[0];
    assert_eq!(more(&h), Attention::None);
    assert_eq!(more_said(&h), None);

    h.state.ask_attention(hidden);
    h.state.redraw_taskbars();
    assert_eq!(more(&h), Attention::FlashOn);
    assert_eq!(more_said(&h).as_deref(), Some("Wants attention"));
    let tree = h.state.bars[0].tree;
    h.state.open_task_overflow(tree);
    let wants = (true, Some("Wants attention".to_owned()));
    let got = marks(&h);
    assert_eq!(got.iter().filter(|m| m.0).count(), 1);
    assert_eq!(got[1], wants, "the second hidden window's row is bold");

    h.state.ask_attention(later);
    h.state.redraw_taskbars();
    assert_eq!(marks(&h)[2], wants, "an ask while the menu is open marks its row");
    h.state.close_menu();

    h.state.focus_window(hidden);
    h.state.focus_window(later);
    h.state.redraw_taskbars();
    assert_eq!(more(&h), Attention::None, "the windows are answered");
    assert_eq!(more_said(&h), None);
}

#[test]
fn a_font_landing_draws_the_whole_bar_again() {
    // The font changes no state, which is what a redraw goes by.
    let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
    h.map_titled(&mut c, "editor", "one", (300, 200));
    h.dispatch();
    h.state.redraw_taskbars();
    let shown = picture(&h);
    let (w, hh) = (shown.width as i32, shown.height as i32);
    let blank = vec![0; shown.pixels.len()];
    let buffer = h.state.bars[0].buffer;
    h.state.scene.buffer_set_canvas(buffer, &blank, w, hh);
    h.state.fonts_landed = h.state.fonts_landed.wrapping_add(1);
    crate::configwatch::fonts_landed(&mut h.state);
    let d = h.state.bars[0].drawn.as_ref().expect("drawn");
    assert!(picture(&h).pixels == h.bar_whole(d.target).pixels, "the bar as a full draw gives it");
}

#[test]
fn a_button_that_becomes_a_group_while_held_opens_no_list_on_the_release() {
    let mut config = crate::config::Config::default();
    config.taskbar.pinned = false;
    config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
    config.remember_windows = false;
    let (mut h, mut c) = crate::harness::Harness::with_config(config).screen_and_client();
    let one = h.map_toplevel(&mut c, "test.app", 300, 200).id;
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    let centre = |r: Rect| (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    let at = centre(h.state.task_button_rect(one).expect("its button"));
    h.pointer_to(at.0, at.1);
    h.button(crate::harness::LEFT, true);
    let two = h.map_toplevel(&mut c, "test.app", 300, 200).id;
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    assert!((h.state.bars[0].slots.iter()).any(|s| s.windows == [one, two]));
    let at = centre(h.state.task_button_rect(one).expect("the group's button"));
    h.pointer_to(at.0, at.1);
    h.button(crate::harness::LEFT, false);
    assert!(h.state.menus.is_empty());
}

#[test]
fn a_task_button_released_off_itself_does_nothing_and_released_on_it_clicks() {
    let mut config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    config.remember_windows = false;
    let (mut h, mut c) = crate::harness::Harness::with_config(config).screen_and_client();
    let one = h.map_toplevel(&mut c, "one", 300, 200).id;
    let two = h.map_toplevel(&mut c, "two", 300, 200).id;
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    let centre = |r: Rect| (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    let at = centre(h.state.task_button_rect(two).expect("two's button"));
    let other = centre(h.state.task_button_rect(one).expect("one's button"));
    let drag_off = |h: &mut crate::harness::Harness, to: (f64, f64)| {
        h.pointer_to(at.0, at.1);
        h.button(crate::harness::LEFT, true);
        h.pointer_to(to.0, to.1);
        h.button(crate::harness::LEFT, false);
    };
    assert_eq!(h.state.active_task_window(), Some(two));
    for to in [other, (900.0, 600.0)] {
        drag_off(&mut h, to);
        assert!(!h.state.win(two).unwrap().minimized, "released at {to:?}: still up");
        assert_eq!(h.state.active_task_window(), Some(two), "released at {to:?}");
    }
    h.click(at.0, at.1);
    assert!(h.state.win(two).unwrap().minimized, "a click minimizes the active window");
    drag_off(&mut h, (900.0, 600.0));
    assert!(h.state.win(two).unwrap().minimized);
    h.click(at.0, at.1);
    assert!(!h.state.win(two).unwrap().minimized, "a click restores it");
    assert_eq!(h.state.active_task_window(), Some(two));
}

#[test]
fn a_task_button_drags_only_with_pins_once_moved_and_until_it_is_let_go() {
    for (pinned, path, clicks) in
        [(true, &[1.0][..], true), (true, &[-60.0, 0.0], false), (false, &[-60.0, 0.0], true)]
    {
        let mut h = crate::harness::Harness::new();
        h.state.config.taskbar.pinned = pinned;
        h.output("TEST-1", 1024, 768);
        let (mut c, _) = h.client("two", 300, 200);
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.finish_window_anims();
        h.state.redraw_taskbars();
        let r = h.state.task_button_rect(w).expect("its button");
        let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        h.pointer_to(x, y);
        h.button(crate::harness::LEFT, true);
        for dx in path {
            h.pointer_to(x + dx, y);
        }
        h.button(crate::harness::LEFT, false);
        assert_eq!(h.state.win(w).unwrap().minimized, clicks, "pins {pinned}, {path:?}");
        assert_eq!(h.state.task_button_rect(w), Some(r), "pins {pinned}: back where it began");
    }
}

#[test]
fn the_orb_goes_with_its_bar_as_it_hides() {
    let mut h = crate::harness::Harness::with_toml(
        "[appearance]\ninterface = \"glass\"\n[taskbar]\nauto_hide = true\n",
    );
    let output = h.output("TEST-1", 1024, 768);
    let orb = |h: &crate::harness::Harness| {
        let (scene, b) = (&h.state.scene, &h.state.bars[0]);
        (scene.enabled(b.start_above), scene.opacity(b.start_above))
    };
    assert_eq!(orb(&h), (true, Some(1.0)), "over the shown bar");
    h.pointer_to(512.0, 300.0);
    h.run_for(crate::autohide::HIDE_DELAY.as_millis() as u64 + 400);
    assert_eq!(h.state.bar_hide.drawn(&output), 1.0);
    assert_eq!(orb(&h), (false, Some(0.0)));
}

fn pager_centre(h: &crate::harness::Harness, n: usize) -> (f64, f64) {
    pager_centre_on(h, 0, n)
}

fn pager_centre_on(h: &crate::harness::Harness, bar: usize, n: usize) -> (f64, f64) {
    h.bar_centre(bar, h.state.bars[bar].layout.pager[n])
}

/// Three desktops, windows one and two, their buttons drawn.
fn pager_desk(
    interface: &str,
    pinned: bool,
) -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    crate::harness::Toplevel,
    crate::harness::Toplevel,
) {
    let text = format!("[appearance]\ninterface = \"{interface}\"\n[workspaces]\ncount = 3\n");
    let mut config = crate::config::Config::parse(&text).unwrap();
    config.remember_windows = false;
    config.taskbar.pinned = pinned;
    let (mut h, mut c, one) =
        crate::harness::Harness::with_config(config).screen_and_window("one", 300, 200);
    let two = h.map_toplevel(&mut c, "two", 300, 200);
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    (h, c, one, two)
}

fn hold_over_pager(h: &mut crate::harness::Harness, w: WindowId, n: usize) {
    let r = h.state.task_button_rect(w).expect("its button");
    hold_from(h, (r.x + r.width / 2, r.y + r.height / 2), n);
}

fn hold_from(h: &mut crate::harness::Harness, (x, y): (i32, i32), n: usize) {
    let (x, y) = (f64::from(x), f64::from(y));
    let to = pager_centre(h, n);
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(x - 6.0, y);
    h.pointer_to(to.0, to.1);
}

fn drawn_pager_drop(h: &crate::harness::Harness) -> Option<usize> {
    h.state.bars[0].drawn.as_ref().unwrap().state.pager_drop
}

#[test]
fn a_task_button_dropped_on_a_pager_number_moves_its_window_there_and_stays() {
    for (interface, pinned) in [("classic", false), ("blue", false), ("glass", true)] {
        let (mut h, _c, one, two) = pager_desk(interface, pinned);
        hold_over_pager(&mut h, two.id, 2);
        assert_eq!(
            drawn_pager_drop(&h),
            Some(2),
            "{interface}: the number under the button lights"
        );
        h.button(crate::harness::LEFT, false);
        h.state.finish_window_anims();
        assert_eq!(h.state.win(two.id).unwrap().desktop, 2, "{interface}: moved");
        assert_eq!(h.state.win(one.id).unwrap().desktop, 0, "{interface}: the other stays");
        assert_eq!(h.state.desktops.current, 0, "{interface}: no switch");
        assert!(
            h.state.task_button_rect(two.id).is_none(),
            "{interface}: its button leaves the row"
        );
        assert_eq!(h.state.active_task_window(), Some(one.id), "{interface}");
    }
}

#[test]
fn a_task_button_dragged_over_the_pager_and_back_lights_and_unlights_the_number() {
    let (mut h, _c, one, two) = pager_desk("glass", true);
    let r = h.state.task_button_rect(two.id).expect("two's button");
    let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    hold_over_pager(&mut h, two.id, 1);
    assert_eq!(h.state.bars[0].pager_drop, Some(1));
    h.pointer_to(x, y);
    assert_eq!(h.state.bars[0].pager_drop, None, "back on the row");
    h.button(crate::harness::LEFT, false);
    h.state.finish_window_anims();
    assert_eq!(h.state.win(one.id).unwrap().desktop, 0);
    assert_eq!(h.state.win(two.id).unwrap().desktop, 0, "a release on the row moves nothing");
}

/// Left to right on the first bar.
fn row_order(h: &crate::harness::Harness, ws: &[WindowId]) -> Vec<WindowId> {
    let mut v: Vec<(i32, WindowId)> =
        (ws.iter()).filter_map(|&w| Some((h.state.task_button_rect(w)?.x, w))).collect();
    v.sort_by_key(|&(x, _)| x);
    v.into_iter().map(|(_, w)| w).collect()
}

/// Over every button between; whether the row, as `row` reads it, changed on the way.
fn walk_to_pager<T: PartialEq>(
    h: &mut crate::harness::Harness,
    i: usize,
    n: usize,
    row: impl Fn(&crate::harness::Harness) -> T,
) -> bool {
    let bar = &h.state.bars[0];
    let r = bar.layout.tasks[i];
    let shown = h.state.bar_drawn(&bar.output).shown;
    let x0 = f64::from(shown.x + r.x + r.width / 2);
    let y0 = f64::from(shown.y + r.y + r.height / 2);
    let to = pager_centre(h, n);
    let before = row(h);
    h.pointer_to(x0, y0);
    h.button(crate::harness::LEFT, true);
    let mut crossed = false;
    for k in 1..=40 {
        let t = f64::from(k) / 40.0;
        h.pointer_to(x0 + (to.0 - x0) * t, y0 + (to.1 - y0) * t);
        crossed |= row(h) != before;
    }
    crossed
}

fn farthest_from_pager(h: &crate::harness::Harness, ws: &[WindowId], n: usize) -> WindowId {
    let to = pager_centre(h, n).0;
    *(ws.iter())
        .max_by_key(|&&w| {
            let r = h.state.task_button_rect(w).unwrap();
            (f64::from(r.x + r.width / 2) - to).abs() as i64
        })
        .unwrap()
}

#[test]
fn a_pinned_drag_dropped_on_a_pager_number_leaves_every_desktops_order_as_it_was() {
    let (mut h, mut c, one, two) = pager_desk("glass", true);
    let three = h.map_toplevel(&mut c, "three", 300, 200);
    // The session end's box has a task button among the windows'.
    use crate::dialog::{Dialog, FormDialog, Kind, Placement, Style};
    let form = reprisekit::controls::form::Form::new(Vec::new());
    let form = FormDialog::from_client((120, 40), form, Kind::EndSession);
    h.state.open_dialog(Dialog::new("End", Style::Form(Box::new(form)), Placement::Center));
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    assert!(h.state.bars[0].slots.iter().any(|s| s.dialog.is_some()));
    let boxed = |h: &crate::harness::Harness| {
        let v = &h.state.dialogs.views[0];
        (v.anchor, v.seq)
    };
    let box_place = boxed(&h);
    let ws = [one.id, two.id, three.id];
    let before = row_order(&h, &ws);
    let away = before[1];
    h.state.move_to_desktop(&[away], 1);
    let row: Vec<WindowId> = before.iter().copied().filter(|&w| w != away).collect();
    let far = farthest_from_pager(&h, &row, 2);
    let i = h.state.bars[0].slots.iter().position(|s| s.windows == [far]).unwrap();
    let crossed = walk_to_pager(&mut h, i, 2, |h| row_order(h, &ws));
    assert!(crossed, "the row reorders while the button crosses it");
    assert_eq!(drawn_pager_drop(&h), Some(2));
    h.button(crate::harness::LEFT, false);
    h.state.finish_window_anims();
    assert_eq!(h.state.win(far).unwrap().desktop, 2);
    assert_eq!(boxed(&h), box_place);
    h.state.move_to_desktop(&[far, away], 0);
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    assert_eq!(
        row_order(&h, &ws),
        before,
        "it and the window on another desktop come back to their places at the press"
    );
}

#[test]
fn a_pinned_apps_button_dropped_on_a_pager_number_keeps_the_pins_order() {
    let (mut h, mut c, _one, _two) = pager_desk("glass", true);
    let pin = |name: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={name}\n");
        crate::harness::pinned(&format!("{name}.desktop"), &text)
    };
    let pad = h.map_toplevel(&mut c, "pad", 300, 200);
    h.state.finish_window_anims();
    h.state.quicklaunch = vec![pin("keep"), pin("pad")];
    h.state.redraw_taskbars();
    let pins = |h: &crate::harness::Harness| -> Vec<String> {
        (h.state.quicklaunch.iter()).map(|q| q.file.clone()).collect()
    };
    let i =
        (h.state.bars[0].slots.iter()).position(|s| s.windows == [pad.id]).expect("pad's button");
    // The pins lead the row, and the pager is before it.
    assert!(pager_centre(&h, 2).0 < f64::from(h.state.task_button_rect(pad.id).unwrap().x));
    let crossed = walk_to_pager(&mut h, i, 2, pins);
    assert!(crossed, "pad's pin passes keep's on the way");
    assert_eq!(drawn_pager_drop(&h), Some(2));
    h.button(crate::harness::LEFT, false);
    h.state.finish_window_anims();
    assert_eq!(h.state.win(pad.id).unwrap().desktop, 2);
    assert_eq!(pins(&h), ["keep.desktop", "pad.desktop"]);
}

#[test]
fn escape_puts_a_dragged_button_back_and_reaches_no_program() {
    for (pinned, escape) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut h = crate::harness::Harness::new();
        h.state.config.taskbar.pinned = pinned;
        h.output("TEST-1", 1024, 768);
        let (mut c, _) = h.client("front", 300, 200);
        h.state.quicklaunch = ["a", "b", "c"]
            .map(|name| {
                let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={name}\n");
                crate::harness::pinned(&format!("{name}.desktop"), &text)
            })
            .into();
        h.state.toggle_taskbar_lock();
        h.state.redraw_taskbars();
        h.dispatch();
        let files = |h: &crate::harness::Harness| -> Vec<String> {
            (h.state.quicklaunch.iter()).map(|q| q.file.clone()).collect()
        };
        let bar = &h.state.bars[0];
        let shown = h.state.bar_drawn(&bar.output).shown;
        let cells = if pinned { &bar.layout.tasks } else { &bar.layout.quick };
        let at = |i: usize| {
            let r = cells[i];
            (f64::from(shown.x + r.x + r.width / 2), f64::from(shown.y + r.y + r.height / 2))
        };
        let (from, to) = (at(0), at(2));
        h.pointer_to(from.0, from.1);
        h.button(crate::harness::LEFT, true);
        h.pointer_to(to.0, to.1);
        h.pointer_to(to.0 + 2.0, to.1);
        if escape {
            h.tap_key(crate::harness::keys::KEY_ESC);
        }
        h.button(crate::harness::LEFT, false);
        h.roundtrip(&mut c);
        let stays = files(&h) == ["a.desktop", "b.desktop", "c.desktop"];
        assert_eq!(stays, escape, "pins {pinned}");
        assert_eq!(c.keys_heard(), [], "pins {pinned}, Escape {escape}");
    }
}

#[test]
fn a_terminal_started_from_its_pinned_action_takes_the_pins_button() {
    let (mut h, mut c, _one, _two) = pager_desk("glass", true);
    h.state.config.terminal = "foot".into();
    let text = "[Desktop Entry]\nType=Application\nName=Terminal\nX-Reprise-Action=terminal\n";
    h.state.quicklaunch = vec![crate::harness::pinned("terminal.desktop", text)];
    let term = h.map_toplevel(&mut c, "foot", 300, 200);
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    let slots = &h.state.bars[0].slots;
    let held = (slots.iter()).filter(|s| s.windows.contains(&term.id));
    assert_eq!(held.map(|s| s.pin).collect::<Vec<_>>(), [Some(0)]);
    assert_eq!(slots.iter().filter(|s| s.pin == Some(0)).count(), 1);
}

#[test]
fn a_program_started_from_its_pin_glows_though_the_pin_at_rest_has_no_glow() {
    use reprisekit::icontheme::IconTheme;
    let (mut h, mut c, _one, _two) = pager_desk("glass", true);
    crate::fsjobs::setup(&mut h.state);
    let root = crate::icon::svg_theme(&["reprise-probe"], &[]);
    h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let text = "[Desktop Entry]\nType=Application\nName=Pad\nExec=pad\nIcon=reprise-probe\n";
    let pad = crate::harness::pinned("pad.desktop", text);
    h.state.app_index = pad.app.iter().cloned().collect();
    h.state.quicklaunch = vec![pad];
    h.state.redraw_taskbars();
    let pinned = |s: &State| {
        let bar = &s.bars[0];
        let at = bar.slots.iter().position(|s| s.pin == Some(0))?;
        let t = &bar.drawn.as_ref()?.state.tasks[at];
        Some((reprisekit::icon::dominant_colour(t.icon.as_deref()?)?, t.glow))
    };
    h.until("the pin's icon", |s| pinned(s).is_some());
    let (colour, rest) = pinned(&h.state).expect("its icon has a colour");
    assert_eq!(rest, None);
    h.map_toplevel(&mut c, "pad", 300, 200);
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    assert_eq!(pinned(&h.state), Some((colour, Some(colour))));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_quick_launch_drag_ends_with_the_output_of_its_bar() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1024, 768);
    let text = "[Desktop Entry]\nType=Application\nName=Pad\nExec=pad\n";
    h.state.quicklaunch = vec![crate::harness::pinned("pad.desktop", text)];
    h.state.bar_shared.locked = false;
    h.state.redraw_taskbars();
    let bar = h.state.bars.iter().find(|b| b.output == two).expect("its bar");
    let r = h.state.bar_placement(&two).cell(bar.layout.quick[0]);
    let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(x + 60.0, y - 100.0);
    assert!(h.state.bar_shared.quick_ghost.is_some(), "dragged");
    h.unplug(&two);
    assert!(h.state.bar_shared.quick_ghost.is_none());
    assert!(matches!(h.state.interaction, crate::input::Interaction::Idle));
}

#[test]
fn a_cancelled_press_or_a_closed_window_unlights_the_pager_and_moves_nothing() {
    let (mut h, mut c, _one, two) = pager_desk("blue", false);
    let escape = |h: &mut crate::harness::Harness| h.tap_key(crate::harness::keys::KEY_ESC);
    // Without the repoint that lights the number again as a plain hover.
    let abort = |h: &mut crate::harness::Harness| {
        h.state.abort_interaction();
    };
    for cancel in [escape, abort] {
        hold_over_pager(&mut h, two.id, 1);
        assert_eq!(drawn_pager_drop(&h), Some(1));
        c.side.key_log.clear();
        cancel(&mut h);
        assert_eq!(drawn_pager_drop(&h), None, "cancelled");
        h.button(crate::harness::LEFT, false);
        assert_eq!(h.state.win(two.id).unwrap().desktop, 0, "cancelled");
        h.roundtrip(&mut c);
        assert_eq!(c.keys_heard(), [], "the program in front hears no Escape");
    }
    escape(&mut h);
    h.roundtrip(&mut c);
    let esc = crate::harness::keys::KEY_ESC;
    assert_eq!(c.keys_heard(), [(esc, true), (esc, false)], "without a drag it does");

    hold_over_pager(&mut h, two.id, 1);
    assert_eq!(h.state.bars[0].pager_drop, Some(1));
    c.destroy(two);
    h.roundtrip(&mut c);
    h.dispatch();
    assert_eq!(h.state.bars[0].pager_drop, None);
    assert_eq!(drawn_pager_drop(&h), None);
    h.button(crate::harness::LEFT, false);
}

#[test]
fn a_pinned_launcher_without_windows_lights_no_pager_number() {
    let (mut h, _c, _one, _two) = pager_desk("glass", true);
    let text = "[Desktop Entry]\nType=Application\nName=Pad\nExec=run\n";
    h.state.quicklaunch = vec![crate::harness::pinned("pad.desktop", text)];
    h.state.redraw_taskbars();
    let bar = &h.state.bars[0];
    let i = (bar.slots.iter())
        .position(|s| s.pin.is_some() && s.windows.is_empty())
        .expect("the launcher's button");
    let r = bar.layout.tasks[i];
    let shown = h.state.bar_drawn(&bar.output).shown;
    hold_from(&mut h, (shown.x + r.x + r.width / 2, shown.y + r.y + r.height / 2), 1);
    assert_eq!(h.state.bars[0].pager_drop, None);
    h.button(crate::harness::LEFT, false);
}

#[test]
fn a_task_button_held_over_the_current_desktops_number_lights_nothing_and_stays() {
    let (mut h, _c, _one, two) = pager_desk("classic", false);
    hold_over_pager(&mut h, two.id, 0);
    assert_eq!(drawn_pager_drop(&h), None);
    h.button(crate::harness::LEFT, false);
    assert_eq!(h.state.win(two.id).unwrap().desktop, 0);
    assert!(!h.state.win(two.id).unwrap().minimized, "no click either");
}

#[test]
fn a_press_that_slips_onto_the_pager_by_less_than_the_drag_distance_drops_nothing() {
    let (mut h, _c, _one, two) = pager_desk("blue", false);
    let r = h.state.task_button_rect(two.id).expect("two's button");
    let to = pager_centre(&h, 1);
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    h.button(crate::harness::LEFT, true);
    // As if the button ended next to the number: the press was 2 px along from it.
    let near = h.state.bars[0].layout.along_f(to.0, to.1) + 2.0;
    if let crate::input::Interaction::TaskPress { along0, .. } = &mut h.state.interaction {
        *along0 = near;
    }
    h.pointer_to(to.0, to.1);
    assert_eq!(drawn_pager_drop(&h), None);
    h.button(crate::harness::LEFT, false);
    assert_eq!(h.state.win(two.id).unwrap().desktop, 0);
}

/// Classic with three desktops; Alpha and Beta of one program share a button, Other has its own.
/// Returns the windows and the centre of the group's button.
fn labelled_group() -> (
    crate::harness::Harness,
    crate::harness::TestClient,
    [crate::harness::Toplevel; 3],
    usize,
    (f64, f64),
) {
    let text = "[appearance]\ninterface = \"classic\"\n[workspaces]\ncount = 3\n";
    let mut config = crate::config::Config::parse(text).unwrap();
    config.remember_windows = false;
    config.taskbar.pinned = false;
    config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
    let (mut h, mut c) = crate::harness::Harness::with_config(config).screen_and_client();
    let a = h.map_titled(&mut c, "test.app", "Alpha", (300, 200));
    let b = h.map_titled(&mut c, "test.app", "Beta", (300, 200));
    let o = h.map_titled(&mut c, "test.other", "Other", (300, 200));
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    let bar = &h.state.bars[0];
    let i = (bar.slots.iter())
        .position(|s| s.windows.len() == 2)
        .expect("one button holds both windows");
    let r = bar.layout.tasks[i];
    let shown = h.state.bar_drawn(&bar.output).shown;
    let at = (f64::from(shown.x + r.x + r.width / 2), f64::from(shown.y + r.y + r.height / 2));
    (h, c, [a, b, o], i, at)
}

#[test]
fn a_sandboxed_x11_programs_group_and_jump_list_go_by_its_entry() {
    let (mut h, _c, [a, b, _], i, _) = labelled_group();
    let id = "giraffe_giraffe.desktop".parse().unwrap();
    let text = "[Desktop Entry]\nType=Application\nName=Giraffe\nExec=giraffe\n";
    h.state.app_index = vec![reprisefs::apps::parse_desktop(text, &id).unwrap()];
    let name =
        |h: &crate::harness::Harness| h.state.task_button_name(&h.state.bars[0], i).unwrap().0;
    assert_eq!(name(&h), "app (2)");
    for w in [a.id, b.id] {
        h.state.win_mut(w).unwrap().sandbox_app = reprisefs::apps::AppId::new("giraffe_giraffe");
    }
    assert_eq!(name(&h), "Giraffe (2)");
    let (target, button) = h.state.jump_target_of(a.id).unwrap();
    assert_eq!((target.name.as_str(), button), ("Giraffe", (h.state.bars[0].tree, i)));
    assert_eq!(target.entry.map(|e| e.id), Some(id));
    assert_eq!(target.windows, [a.id, b.id]);

    let hippo = "hippo_hippo.desktop".parse().unwrap();
    let text = "[Desktop Entry]\nType=Application\nName=Hippo\nExec=hippo\n";
    (h.state.app_index).push(reprisefs::apps::parse_desktop(text, &hippo).unwrap());
    h.state.win_mut(b.id).unwrap().sandbox_app = reprisefs::apps::AppId::new("hippo_hippo");
    h.state.redraw_taskbars();
    for (w, name) in [(a.id, "Giraffe"), (b.id, "Hippo")] {
        let (target, _) = h.state.jump_target_of(w).unwrap();
        assert_eq!((target.name.as_str(), target.windows), (name, vec![w]), "one class, two apps");
    }
}

#[test]
fn classics_start_button_holds_its_label_in_a_larger_font() {
    for edge in ["bottom", "left"] {
        let toml = format!("[fonts]\nsize_px = 20\n[taskbar]\nposition = \"{edge}\"\n");
        let mut h = crate::harness::Harness::with_toml(&toml);
        h.output("TEST-1", 1600, 900);
        h.dispatch();
        let label = h.state.text.measure("Start", true, 20);
        let start = h.state.bars[0].layout.start;
        assert!(label > 33 && start.width >= 21 + label, "{edge}: {label} px in {start:?}");
    }
}

#[test]
fn a_middle_click_starts_the_program_of_a_button_without_a_pin_again() {
    for (interface, pinned) in [("glass", true), ("blue", false), ("classic", false)] {
        let (mut h, _c, one, two) = pager_desk(interface, pinned);
        let id = "one.desktop".parse().unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=One\nExec=one --window\n";
        h.state.app_index = vec![reprisefs::apps::parse_desktop(text, &id).unwrap()];
        crate::spawn::record();
        for (w, starts) in [(two, 0), (one, 1)] {
            let r = h.state.task_button_rect(w.id).expect("its button");
            h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
            h.button(crate::input::BTN_MIDDLE, true);
            h.button(crate::input::BTN_MIDDLE, false);
            assert_eq!(crate::spawn::recorded().len(), starts, "{interface}");
        }
    }
}

#[test]
fn a_sandboxed_x11_program_runs_on_its_pins_button() {
    let (mut h, mut c, _one, _two) = pager_desk("glass", true);
    let id: reprisefs::apps::DesktopId = "giraffe_giraffe.desktop".parse().unwrap();
    let text = "[Desktop Entry]\nType=Application\nName=Giraffe\nExec=giraffe\n";
    let app = reprisefs::apps::parse_desktop(text, &id).unwrap();
    h.state.app_index = vec![app];
    h.state.quicklaunch = vec![crate::harness::pinned("giraffe_giraffe.desktop", text)];
    let other = h.map_toplevel(&mut c, "love", 300, 200).id;
    let game = h.map_toplevel(&mut c, "love", 300, 200).id;
    h.state.finish_window_anims();
    let pinned = |h: &mut crate::harness::Harness| -> Vec<Vec<WindowId>> {
        h.state.redraw_taskbars();
        (h.state.bars[0].slots.iter())
            .filter(|s| s.pin == Some(0))
            .map(|s| s.windows.clone())
            .collect()
    };
    let idle: Vec<WindowId> = Vec::new();
    assert_eq!(pinned(&mut h), [idle], "the class alone names no pin");
    h.state.win_mut(game).unwrap().sandbox_app = reprisefs::apps::AppId::new("giraffe_giraffe");
    assert_eq!(pinned(&mut h), [vec![game]], "no idle button beside");
    h.state.win_mut(other).unwrap().sandbox_app = reprisefs::apps::AppId::new("giraffe_giraffe");
    assert_eq!(pinned(&mut h), [vec![other, game]]);
}

#[test]
fn a_sandboxed_window_takes_no_other_programs_name_pin_or_button() {
    let (mut h, _c, _one, _two) = pager_desk("glass", true);
    let app = |id: &str, name: &str| crate::harness::app(id, name, "x");
    let vault = "[Desktop Entry]\nType=Application\nName=Vault\nExec=vault\n";
    h.state.app_index = vec![
        app("vault.desktop", "Vault"),
        app("org.example.Office.desktop", "Office"),
        app("org.example.Office.writer.desktop", "Writer"),
    ];
    h.state.quicklaunch = vec![crate::harness::pinned("vault.desktop", vault)];
    let mut flatpak = h.connect_in_flatpak("org.example.Office");
    let mut host = h.connect();
    let shown = |h: &mut crate::harness::Harness, c: &mut _, app_id: &str| {
        let w = h.map_titled(c, app_id, "", (300, 200)).id;
        h.state.finish_window_anims();
        h.state.redraw_taskbars();
        let bar = &h.state.bars[0];
        let i = bar.slots.iter().position(|s| s.windows.contains(&w)).expect("its button");
        (h.state.task_button_name(bar, i).unwrap().0, bar.slots[i].pin)
    };
    assert_eq!(shown(&mut h, &mut flatpak, "org.example.Office.writer"), ("Writer".into(), None));
    assert_eq!(shown(&mut h, &mut flatpak, "vault"), ("Office".into(), None), "another's app id");
    assert_eq!(shown(&mut h, &mut host, "vault"), ("Vault".into(), Some(0)));
    assert_eq!(shown(&mut h, &mut flatpak, "soffice").0, "Office (2)", "an app id with no entry");
}

#[test]
fn a_bar_sized_by_its_edge_is_drawn_once_per_frame() {
    let mut h = crate::harness::Harness::with_toml("[appearance]\ninterface = \"glass\"\n");
    let o = crate::input::tests::captured_screen(&mut h);
    let bar = &h.state.bars[0];
    let (tree, top) = (bar.tree, h.state.bar_drawn(&bar.output).shown.y);
    h.pointer_to(500.0, f64::from(top));
    h.state.begin_bar_size(tree);
    for by in 1..=20 {
        h.pointer_to(500.0, f64::from(top - 3 * by));
    }
    assert_eq!(h.state.bar_shared.size_drag, None, "held for the frame");
    crate::virtualout::tick_now(&mut h.state, &o);
    assert!(h.state.bar_shared.size_drag.is_some_and(|(_, rows)| rows > 1));
}

#[test]
fn a_labelled_groups_button_dropped_on_a_pager_number_moves_all_its_windows_there() {
    let (mut h, _c, [a, b, o], i, (x, y)) = labelled_group();
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    assert_eq!(h.state.menu_root(), Some(MenuRoot::WindowList(h.state.bars[0].tree, i)));
    h.pointer_to(x - 6.0, y);
    let to = pager_centre(&h, 2);
    h.pointer_to(to.0, to.1);
    assert_eq!(drawn_pager_drop(&h), Some(2));
    assert_eq!(h.state.menu_root(), None, "the list goes once a number lights");
    h.button(crate::harness::LEFT, false);
    h.state.finish_window_anims();
    for w in [a, b] {
        assert_eq!(h.state.win(w.id).unwrap().desktop, 2, "both windows moved");
    }
    assert_eq!(h.state.win(o.id).unwrap().desktop, 0, "the other stays");
    assert_eq!(h.state.desktops.current, 0, "no switch");
}

#[test]
fn a_labelled_groups_list_opens_on_the_press_and_lights_its_rows_under_the_held_pointer() {
    let (mut h, _c, _, i, (x, y)) = labelled_group();
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    let m = &h.state.menus[0];
    let r = m.layout.rows[1];
    let (rx, ry) = (f64::from(m.x + r.x + 8), f64::from(m.y + r.y + r.height / 2));
    h.pointer_to(rx, ry);
    assert_eq!(h.state.menus[0].hovered, Some(1));
    h.button(crate::harness::LEFT, false);
    assert_eq!(h.state.menu_root(), Some(MenuRoot::WindowList(h.state.bars[0].tree, i)));
}

#[test]
fn a_window_that_ends_leaves_the_open_list_of_its_button() {
    for jump in [false, true] {
        let (mut h, mut c, [a, b, _], i, (x, y)) = labelled_group();
        let d = h.map_titled(&mut c, "test.app", "Delta", (300, 200));
        let tree = h.state.bars[0].tree;
        match jump {
            true => h.state.open_jump_list(tree, i, (x as i32, y as i32)),
            false => h.state.open_window_list(tree, i),
        }
        let row = |h: &crate::harness::Harness, title: &str| {
            use crate::startmenu::MenuItem;
            let is_it = |i: &MenuItem| matches!(i, MenuItem::Entry { label, .. } if label == title);
            h.state.menus[0].items.iter().position(is_it)
        };
        assert!(row(&h, "Alpha").is_some());
        h.state.menus[0].hovered = row(&h, "Beta");
        c.destroy(a);
        h.roundtrip(&mut c);
        let beta = row(&h, "Beta");
        assert_eq!((row(&h, "Alpha"), h.state.menus[0].hovered), (None, beta), "{jump}");
        h.state.menu_activate(0, beta.unwrap());
        assert_eq!(h.state.focused, Some(b.id), "{jump}");

        h.state.open_window_list(tree, i);
        for w in [b, d] {
            c.destroy(w);
        }
        h.roundtrip(&mut c);
        assert_eq!(h.state.menu_root(), None, "none of its windows is left");
    }
}

#[test]
fn a_button_opens_its_menu_while_that_of_the_same_button_on_another_bar_is_open() {
    let (mut h, _c, _, i, _) = labelled_group();
    h.output("TEST-2", 1024, 768);
    h.state.redraw_taskbars();
    let bars: Vec<_> = (h.state.bars.iter())
        .map(|b| {
            let (r, shown) = (b.layout.tasks[i], h.state.bar_drawn(&b.output).shown);
            let at = (shown.x + r.x + r.width / 2, shown.y + r.y + r.height / 2);
            (b.tree, f64::from(at.0), f64::from(at.1))
        })
        .collect();
    assert_eq!(bars.len(), 2);
    for (pinned, button) in [(false, crate::harness::LEFT), (true, crate::input::BTN_RIGHT)] {
        h.state.config.taskbar.pinned = pinned;
        for &(bar, x, y) in &bars {
            h.pointer_to(x, y);
            h.button(button, true);
            h.button(button, false);
            let want = match pinned {
                false => MenuRoot::WindowList(bar, i),
                true => MenuRoot::JumpList(bar, i),
            };
            assert_eq!(h.state.menu_root(), Some(want));
        }
        h.state.close_menu();
    }
}

#[test]
fn with_pins_a_group_acts_on_the_release() {
    let (mut h, _c, [_, _, other], _, (x, y)) = labelled_group();
    h.state.config.taskbar.pinned = true;
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    assert_eq!(h.state.active_task_window(), Some(other.id), "the press leaves the windows be");
    h.button(crate::harness::LEFT, false);
    assert_ne!(h.state.active_task_window(), Some(other.id));
}

#[test]
fn a_task_button_dropped_on_another_screens_pager_moves_its_window_there() {
    let text = "[appearance]\ninterface = \"blue\"\n[workspaces]\ncount = 3\n";
    let mut config = crate::config::Config::parse(text).unwrap();
    config.remember_windows = false;
    config.taskbar.pinned = false;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let (mut c, one) = h.client("one", 300, 200);
    let two = h.map_toplevel(&mut c, "two", 300, 200);
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    let r = h.state.task_button_rect(two.id).expect("two's button");
    let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    let other = (h.state.bars.iter())
        .position(|b| !h.state.bar_drawn(&b.output).shown.contains(r.x, r.y))
        .expect("a bar on the other screen");
    let to = pager_centre_on(&h, other, 2);
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(to.0, to.1);
    let lit: Vec<_> = h.state.bars.iter().map(|b| b.pager_drop).collect();
    let mut want = vec![None; h.state.bars.len()];
    want[other] = Some(2);
    assert_eq!(lit, want, "only the other screen's number lights");
    h.button(crate::harness::LEFT, false);
    h.state.finish_window_anims();
    assert_eq!(h.state.win(two.id).unwrap().desktop, 2);
    assert_eq!(h.state.win(one.id).unwrap().desktop, 0, "the other stays");
    assert_eq!(h.state.desktops.current, 0, "no switch");
    assert!(h.state.bars.iter().all(|b| b.pager_drop.is_none()));
}

#[test]
fn a_labelled_group_held_across_one_number_to_the_next_lights_only_the_drop_target() {
    let (mut h, _c, _, _, (x, y)) = labelled_group();
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(x - 6.0, y);
    for n in [1, 2] {
        let to = pager_centre(&h, n);
        h.pointer_to(to.0, to.1);
    }
    assert_eq!(drawn_pager_drop(&h), Some(2));
    assert_eq!(h.state.bars[0].pager_hot, None);
    assert!(!h.state.tooltip.up_or_waiting());
    h.button(crate::harness::LEFT, false);
}

#[test]
fn a_labelled_group_that_loses_a_window_while_held_does_nothing_on_release() {
    let (mut h, mut c, [a, b, o], _, (x, y)) = labelled_group();
    assert_eq!(h.state.active_task_window(), Some(o.id));
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    c.destroy(b);
    h.roundtrip(&mut c);
    h.dispatch();
    h.button(crate::harness::LEFT, false);
    assert_eq!(h.state.active_task_window(), Some(o.id), "nothing came up");
    assert!(!h.state.win(a.id).unwrap().minimized);
}

#[test]
fn a_pager_under_a_fullscreen_window_takes_no_drop() {
    let text = "[appearance]\ninterface = \"blue\"\n[workspaces]\ncount = 3\n";
    let mut config = crate::config::Config::parse(text).unwrap();
    config.remember_windows = false;
    config.taskbar.pinned = false;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let (mut c, one) = h.client("one", 300, 200);
    let full = h.map_toplevel(&mut c, "full", 300, 200);
    h.state.set_fullscreen(full.id, true);
    h.roundtrip(&mut c);
    h.state.finish_window_anims();
    h.state.redraw_taskbars();
    let covered = (h.state.bars.iter())
        .position(|b| h.state.window_output(full.id) == Some(&b.output))
        .expect("the fullscreen window's bar");
    let to = pager_centre_on(&h, covered, 2);
    assert!(!matches!(
        h.state.scene_hit(smithay::utils::Point::from(to)),
        crate::input::Hit::Taskbar { .. }
    ));
    let open = 1 - covered;
    let bar = &h.state.bars[open];
    let i = (bar.slots.iter())
        .position(|s| s.windows.contains(&one.id))
        .expect("one's button on the open bar");
    let r = bar.layout.tasks[i];
    let shown = h.state.bar_drawn(&bar.output).shown;
    let (x, y) = (f64::from(shown.x + r.x + r.width / 2), f64::from(shown.y + r.y + r.height / 2));
    h.pointer_to(x, y);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(x - 6.0, y);
    h.pointer_to(to.0, to.1);
    assert!(h.state.bars.iter().all(|b| b.pager_drop.is_none()));
    h.button(crate::harness::LEFT, false);
    h.state.finish_window_anims();
    assert_eq!(h.state.win(one.id).unwrap().desktop, 0);
}

#[test]
fn starts_fade_draws_only_starts_cell_and_shows_the_whole_bars_mix() {
    use crate::animclock;
    use smithay::output::Scale;
    const UNDRAWN: u32 = 0x0102_0304;
    animclock::hold_clock();
    // Start unlit and lit.
    let whole = |h: &mut crate::harness::Harness, hot: bool| {
        let d = h.state.bars[0].drawn.as_mut().expect("drawn");
        let was = std::mem::replace(&mut d.state.start_hot, hot);
        let d = h.state.bars[0].drawn.as_ref().expect("drawn");
        let c = h.bar_whole(d.target);
        h.state.bars[0].drawn.as_mut().expect("drawn").state.start_hot = was;
        c
    };
    let check = |h: &mut crate::harness::Harness, what: &str| {
        let mut want = whole(h, false);
        let level = h.state.bars[0].start_glow.level(animclock::now());
        want.mix(&whole(h, true), want.bounds(), level);
        assert!(picture(h).pixels == want.pixels, "{what} at {level}");
    };
    for look in ["blue", "glass"] {
        for scale in [Scale::Integer(1), Scale::Fractional(1.25), Scale::Integer(2)] {
            let toml =
                format!("[appearance]\ninterface = \"{look}\"\n[effects]\nhover_fade = true\n");
            let mut h = crate::harness::Harness::with_toml(&toml);
            let o = h.output("TEST-1", 1600, 900);
            o.change_current_state(None, None, Some(scale), None);
            h.state.update_layout();
            let mut c = h.connect();
            h.map_titled(&mut c, "editor", "one", (300, 200));
            h.dispatch();
            let screen = h.state.layout_box(Some(&o));
            let start = (4.0, f64::from(screen.height - 4));
            let step = |h: &mut crate::harness::Harness, what: &str| {
                animclock::pass(30);
                animclock::step(&mut h.state, animclock::now());
                check(h, &format!("{look} {scale:?}: {what}"));
            };
            h.pointer_to(start.0, start.1);
            assert!(h.state.bars[0].start_mix.is_some(), "{look}: fades");
            step(&mut h, "in");
            let top = h.map_titled(&mut c, "other", "two", (300, 200));
            step(&mut h, "a window opened mid-fade");
            h.pointer_to(start.0, 100.0);
            step(&mut h, "out");
            h.pointer_to(start.0, start.1);
            step(&mut h, "back in mid-fade");
            c.destroy(top);
            h.roundtrip(&mut c);
            step(&mut h, "a window closed mid-fade");
            for _ in 0..20 {
                step(&mut h, "to the end");
            }
            assert!(h.state.bars[0].start_mix.is_none(), "{look}: settled");

            // The pointer leaves: from the first frame, only Start's cell is written.
            let shown = picture(&h);
            let (w, hh) = (shown.width as i32, shown.height as i32);
            let blank = vec![UNDRAWN; shown.pixels.len()];
            let buffer = h.state.bars[0].buffer;
            h.state.scene.buffer_set_canvas(buffer, &blank, w, hh);
            h.pointer_to(start.0, 100.0);
            let cell = h.state.bars[0].start_mix.as_ref().expect("fades out").at;
            animclock::pass(30);
            animclock::step(&mut h.state, animclock::now());
            assert!(cell.width < w / 4, "{look}: {cell:?} of {w}");
            let now = picture(&h);
            let stray = (0..hh)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .find(|&(x, y)| (now.get(x, y) != UNDRAWN) != cell.contains(x, y));
            assert_eq!(stray, None, "{look} {scale:?}: Start's cell alone");
        }
    }
}
