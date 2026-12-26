use super::*;
use crate::taskbar::{Edge, PagerButton, TaskEntry, TaskbarCounts, TaskbarShape};
use crate::theme::{FontConfig, Metrics};

fn counts(quick: usize, tasks: usize, tray: usize) -> TaskbarCounts {
    TaskbarCounts {
        quick,
        pager: 0,
        tasks,
        tray,
        show_desktop: false,
        chevron: false,
        ..TaskbarCounts::default()
    }
}

#[test]
fn a_pinned_app_without_windows_is_a_bare_icon() {
    use crate::taskbar::TaskRow;
    let theme = Theme::default();
    let cs = &theme.colors;
    let text = TextRenderer::load(&FontConfig::default());
    let mut l = TaskbarLayout::compute(
        &theme.metrics,
        &TaskbarShape::CLASSIC,
        800,
        true,
        counts(0, 2, 0),
        30,
    );
    l.lay_tasks(&theme.metrics, &TaskbarShape::CLASSIC, &[0, 1], TaskRow::Shared);
    let entry = |title: &str| TaskEntry {
        title: title.into(),
        active: false,
        attention: crate::taskbar::Attention::None,
        icon: None,
        glow: None,
        keep: 0,
    };
    let mut state = TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: None,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: vec![entry(""), entry("Two")],
        tray_icons: vec![],
        meter: None,
        clock: "00:00".into(),
    };
    let draw = |state: &TaskbarState| {
        let mut c = Canvas::new(800, 30);
        draw_taskbar(&mut c, &theme, &text, &l, state);
        c
    };
    let c = draw(&state);
    let p = l.tasks[0];
    assert_eq!(p, Rect::new(59, 4, 22, 22));
    for (x, y) in [(p.x, p.y + 10), (p.right() - 1, p.y + 10), (p.x + 10, p.y)] {
        assert_eq!(c.get(x, y), cs.button_face.argb(), "face at {x},{y}");
    }
    assert_eq!(c.get(62, 8), cs.button_dk_shadow.argb());
    assert_eq!(c.get(l.tasks[1].x, 14), cs.button_hilight.argb());
    state.task_hot = Some(0);
    let c = draw(&state);
    assert_eq!(c.get(p.x, p.y + 10), cs.button_hilight.argb());
    assert_eq!(c.get(p.right() - 1, p.y + 10), cs.button_shadow.argb());
}

#[test]
fn pager_pushes_the_current_desktop_and_marks_attention() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let text = TextRenderer::load(&FontConfig::default());
    let counts = TaskbarCounts {
        quick: 0,
        pager: 3,
        tasks: 0,
        tray: 0,
        show_desktop: false,
        chevron: false,
        ..TaskbarCounts::default()
    };
    let l = TaskbarLayout::compute(&theme.metrics, &TaskbarShape::CLASSIC, 800, true, counts, 30);
    let state = TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: None,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![
            PagerButton { current: true, attention: false, occupied: false },
            PagerButton { current: false, attention: true, occupied: false },
            PagerButton::default(),
        ],
        pager_hot: Some(2),
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: vec![],
        tray_icons: vec![],
        meter: None,
        clock: "00:00".into(),
    };
    let mut c = Canvas::new(800, 30);
    draw_taskbar(&mut c, &theme, &text, &l, &state);
    let has = |r: Rect, color: crate::theme::Color| {
        (r.x..r.right()).any(|x| (r.y..r.bottom()).any(|y| c.get(x, y) == color.argb()))
    };
    let p0 = l.pager[0];
    assert_eq!(c.get(p0.x, p0.y + 10), cs.button_shadow.argb());
    assert_eq!(c.get(p0.right() - 1, p0.y + 10), cs.button_hilight.argb());
    for x in [p0.x + 2, p0.x + 3] {
        let y = p0.y + 2;
        let want = if (x + y) % 2 == 0 { cs.button_hilight } else { cs.button_face };
        assert_eq!(c.get(x, y), want.argb(), "dither at {x},{y}");
    }
    assert!(has(p0.inset(2), cs.button_text));
    let p1 = l.pager[1];
    assert_eq!(c.get(p1.x + 1, p1.y + 1), cs.hilight.argb());
    assert_eq!(c.get(p1.x, p1.y + 10), cs.button_face.argb());
    assert!(has(p1.inset(2), cs.hilight_text));
    let p2 = l.pager[2];
    assert_eq!(c.get(p2.x, p2.y + 10), cs.button_hilight.argb());
    assert_eq!(c.get(p2.right() - 1, p2.y + 10), cs.button_shadow.argb());
    assert_eq!(c.get(p2.x + 1, p2.y + 1), cs.button_face.argb());
    assert!(has(p2.inset(2), cs.button_text));
}

#[test]
fn keyboard_opened_start_menu_rings_the_start_label() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let l = TaskbarLayout::compute(
        &Metrics::default(),
        &TaskbarShape::CLASSIC,
        800,
        true,
        counts(0, 0, 0),
        30,
    );
    let state = TaskbarState {
        start_pressed: true,
        start_focus: true,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: None,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: vec![],
        tray_icons: vec![],
        meter: None,
        clock: "00:00".into(),
    };
    let mut c = Canvas::new(800, 30);
    draw_taskbar(&mut c, &theme, &text, &l, &state);
    let cs = &theme.colors;
    let st = l.start;
    let (x0, y0) = (st.x + 20, st.y + 5);
    assert_eq!(c.get(x0, y0), cs.button_text.argb());
    assert_ne!(c.get(x0 + 1, y0), cs.button_text.argb());
    assert_eq!(c.get(x0 + 2, y0), cs.button_text.argb());
    assert_eq!(c.get(x0, y0 + 2), cs.button_text.argb());
    assert_eq!(c.get(x0, st.y + 5 + 15), cs.button_text.argb());
    let plain =
        TaskbarState { start_focus: false, focus: None, start_icon: None, orb_glow: 100, ..state };
    let mut c = Canvas::new(800, 30);
    draw_taskbar(&mut c, &theme, &text, &l, &plain);
    assert_ne!(c.get(x0, y0), cs.button_text.argb());
}

#[test]
fn pressed_quick_launch_button_is_sunken_and_a_drag_marks_its_slot() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let text = TextRenderer::load(&FontConfig::default());
    let l = TaskbarLayout::compute(
        &theme.metrics,
        &TaskbarShape::CLASSIC,
        800,
        false,
        counts(2, 0, 0),
        30,
    );
    let state = TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![None, None],
        quick_hot: None,
        quick_pressed: Some(0),
        quick_drop: Some(2),
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: vec![],
        tray_icons: vec![],
        meter: None,
        clock: "00:00".into(),
    };
    let mut c = Canvas::new(800, 30);
    draw_taskbar(&mut c, &theme, &text, &l, &state);
    let q0 = l.quick[0];
    assert_eq!(c.get(q0.x, q0.y + 10), cs.button_shadow.argb());
    assert_eq!(c.get(q0.right() - 1, q0.y + 10), cs.button_hilight.argb());
    assert_eq!(c.get(q0.x + 3, q0.y + 3), cs.button_face.argb());
    assert_eq!(c.get(q0.x + 4, q0.y + 4), cs.button_dk_shadow.argb());
    let end = l.quick[1].right();
    let ink = cs.button_dk_shadow.argb();
    assert_eq!(c.get(end - 1, 10), cs.button_face.argb());
    assert_eq!(c.get(end, 10), ink);
    assert_eq!(c.get(end + 1, 10), ink);
    assert_eq!(c.get(end + 2, 10), cs.button_face.argb());
    assert_eq!(c.get(end, 3), cs.button_face.argb());
    assert_eq!(c.get(end - 2, 4), ink);
    assert_eq!(c.get(end + 3, 4), ink);
    assert_eq!(c.get(end - 2, 5), cs.button_face.argb());
    assert_eq!(c.get(end - 1, 5), ink);
    assert_eq!(c.get(end - 1, 24), ink);
    assert_eq!(c.get(end + 3, 25), ink);
    assert_eq!(c.get(end, 26), cs.button_face.argb());
    let g = l.grips[0];
    assert_eq!(c.get(g.x, g.y + 5), cs.button_hilight.argb());
    assert_eq!(c.get(g.x + 1, g.y + 5), cs.button_face.argb());
    assert_eq!(c.get(g.x + 2, g.y + 5), cs.button_shadow.argb());
}

#[test]
fn the_show_desktop_strip_is_a_thin_raised_button_after_the_clock() {
    let theme = Theme::default();
    let cs = &theme.colors;
    let text = TextRenderer::load(&FontConfig::default());
    let c = |show_desktop| TaskbarCounts { tasks: 1, show_desktop, ..TaskbarCounts::default() };
    let draw = |show_desktop| {
        let l = TaskbarLayout::compute(
            &theme.metrics,
            &TaskbarShape::CLASSIC,
            1920,
            true,
            c(show_desktop),
            text.measure("00:00", false, theme.fonts.size_px),
        );
        let state = TaskbarState {
            start_pressed: false,
            start_focus: false,
            focus: None,
            start_hot: false,
            start_icon: None,
            orb_glow: 100,
            quick_icons: vec![],
            quick_hot: None,
            quick_pressed: None,
            quick_drop: None,
            tray_drag: None,
            quick_more: Default::default(),
            pager: vec![],
            pager_hot: None,
            pager_drop: None,
            pager_mark: Default::default(),
            task_hot: None,
            task_pressed: None,
            task_hot_x: None,
            task_spot_fade: None,
            task_shift: Vec::new(),
            task_fade: Vec::new(),
            task_ghosts: Vec::new(),
            task_float: None,
            task_progress: Vec::new(),
            task_badge: Vec::new(),
            show_desktop_hot: false,
            more: Default::default(),
            chevron: Default::default(),
            tasks: vec![TaskEntry {
                title: "One".into(),
                active: false,
                attention: crate::taskbar::Attention::None,
                icon: None,
                glow: None,
                keep: 0,
            }],
            tray_icons: vec![],
            meter: None,
            clock: "00:00".into(),
        };
        let mut canvas = Canvas::new(1920, 28);
        draw_taskbar(&mut canvas, &theme, &text, &l, &state);
        (canvas, l)
    };
    let (c, l) = draw(true);
    let r = l.show_desktop.unwrap();
    assert_eq!(r, Rect::new(1896, 4, 22, 22));
    assert_eq!(c.get(r.x, r.y + 10), cs.button_hilight.argb());
    assert_eq!(c.get(r.x + 10, r.y), cs.button_hilight.argb());
    assert_eq!(c.get(r.right() - 1, r.y + 10), cs.button_shadow.argb());
    assert_eq!(c.get(r.x + 10, r.bottom() - 1), cs.button_shadow.argb());
    assert_eq!(c.get(r.x + 10, r.y + 10), cs.button_face.argb());
    assert_eq!(c.get(1918, 10), cs.button_face.argb());
    assert_eq!(l.notification.right(), r.x - 2);
    let (off, _) = draw(false);
    assert_eq!(off.get(r.x, r.y + 10), cs.button_face.argb(), "no strip, no frame");
}

fn classic_row(
    titles: &[&str],
    edit: impl FnOnce(&mut TaskbarState, &mut TaskbarLayout),
) -> (Canvas, TaskbarLayout) {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let mut l = TaskbarLayout::compute(
        &theme.metrics,
        &TaskbarShape::CLASSIC,
        1920,
        true,
        counts(0, titles.len(), 0),
        text.measure("00:00", false, theme.fonts.size_px),
    );
    let mut state = TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: None,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: titles
            .iter()
            .map(|t| TaskEntry {
                title: (*t).into(),
                active: false,
                attention: crate::taskbar::Attention::None,
                icon: None,
                glow: None,
                keep: 0,
            })
            .collect(),
        tray_icons: vec![],
        meter: None,
        clock: "00:00".into(),
    };
    edit(&mut state, &mut l);
    let mut c = Canvas::new(1920, 28);
    draw_taskbar(&mut c, &theme, &text, &l, &state);
    (c, l)
}

fn pixels(c: &Canvas, r: Rect) -> Vec<u32> {
    (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).map(move |x| c.get(x, y))).collect()
}

#[test]
fn a_narrow_grouped_button_cuts_its_title_and_keeps_the_window_count() {
    let title = "Exploring - My Documents and Settings (4)";
    let narrow = |l: &mut TaskbarLayout| l.tasks[0].width = 120;
    let (kept, l) = classic_row(&[title], |state, l| {
        narrow(l);
        state.tasks[0].keep = " (4)".len();
    });
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let label_w = l.tasks[0].width - 28 - theme.metrics.icon_grow;
    let cut = text
        .ellipsize_showing_keeping(title, " (4)".len(), label_w, false, theme.fonts.size_px)
        .expect("room for the title")
        .into_owned();
    assert!(cut.ends_with("... (4)") && cut.len() < title.len(), "{cut}");
    let (whole, _) = classic_row(&[&cut], |_, l| narrow(l));
    assert!(pixels(&kept, l.tasks[0]) == pixels(&whole, l.tasks[0]), "the button draws \"{cut}\"");
}

#[test]
fn a_fading_button_mixes_from_the_bar_under_it() {
    let (whole, l) = classic_row(&["One", "Two"], |_, _| {});
    let (gone, _) = classic_row(&["One", "Two"], |_, l| l.tasks[1].x = 4000);
    let (clear, _) = classic_row(&["One", "Two"], |st, _| st.task_fade = vec![1.0, 0.0]);
    assert!(clear.pixels == gone.pixels, "at 0 Two is not there");
    let (half, _) = classic_row(&["One", "Two"], |st, _| st.task_fade = vec![1.0, 0.5]);
    let slot = l.tasks[1];
    let (a, b, m) = (pixels(&whole, slot), pixels(&gone, slot), pixels(&half, slot));
    let n = (0..a.len()).find(|&n| a[n] != b[n]).expect("Two draws something");
    let between = |shift: u32| {
        let ch = |p: u32| (p >> shift) & 0xFF;
        ch(m[n]) >= ch(a[n]).min(ch(b[n])) && ch(m[n]) <= ch(a[n]).max(ch(b[n]))
    };
    assert!(
        [0, 8, 16].into_iter().all(between) && m[n] != a[n] && m[n] != b[n],
        "at 0.5 a pixel of Two lies between: {:08x} {:08x} {:08x}",
        a[n],
        m[n],
        b[n]
    );
}

#[test]
fn a_ghost_mixes_its_picture_under_the_buttons() {
    let (whole, l) = classic_row(&["One", "Two"], |_, _| {});
    let slot = l.tasks[1];
    let ghost = |level: f32| crate::taskbar::TaskGhost {
        picture: whole.copy_rect(slot).into(),
        at: slot,
        level,
    };
    let (shown, _) = classic_row(&["One", "Two"], |st, l| {
        l.tasks[1].x = 4000;
        st.task_ghosts = vec![ghost(1.0)];
    });
    assert!(shown.pixels == whole.pixels, "at 1 it shows as it was");
    let (gone, _) = classic_row(&["One", "Two"], |_, l| l.tasks[1].x = 4000);
    let (faded, _) = classic_row(&["One", "Two"], |st, l| {
        l.tasks[1].x = 4000;
        st.task_ghosts = vec![ghost(0.0)];
    });
    assert!(faded.pixels == gone.pixels, "at 0 it is gone");
}

#[test]
fn a_sliding_button_draws_off_its_slot() {
    let (c, _) = classic_row(&["One", "Two"], |st, _| st.task_shift = vec![0, 25]);
    let (want, _) = classic_row(&["One", "Two"], |_, l| l.tasks[1].x += 25);
    assert!(c.pixels == want.pixels, "Two draws 25 px right");
}

#[test]
fn a_floated_button_draws_over_its_neighbour_and_leaves_its_slot_bare() {
    let face = Theme::default().colors.button_face.argb();
    let (rest, l) = classic_row(&["One", "Two"], |_, _| {});
    let (t0, t1) = (l.tasks[0], l.tasks[1]);
    let (c, _) = classic_row(&["One", "Two"], |st, _| st.task_float = Some((0, t1.x)));
    assert_eq!(pixels(&c, t1), pixels(&rest, t0), "One, whole, over Two");
    assert!(pixels(&c, t0).iter().all(|&p| p == face), "One's slot is bare face");
}

fn classic_bar_on(edge: Edge, chevron: bool) -> (Canvas, TaskbarLayout) {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let counts = TaskbarCounts {
        quick: 1,
        pager: 2,
        tasks: 2,
        tray: 1,
        show_desktop: true,
        chevron,
        ..TaskbarCounts::default()
    };
    let l = TaskbarLayout::compute(
        &theme.metrics,
        &TaskbarShape::CLASSIC,
        800,
        true,
        counts,
        text.measure("00:00", false, theme.fonts.size_px),
    )
    .on_edge(edge);
    let entry = |title: &str, active| TaskEntry {
        title: title.into(),
        active,
        attention: crate::taskbar::Attention::None,
        icon: None,
        glow: None,
        keep: 0,
    };
    let state = TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![None],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: None,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![
            PagerButton { current: true, attention: false, occupied: false },
            PagerButton::default(),
        ],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: vec![entry("One", true), entry("Two", false)],
        tray_icons: vec![None],
        meter: None,
        clock: "00:00".into(),
    };
    let mut c = Canvas::new(800, 28);
    draw_taskbar(&mut c, &theme, &text, &l, &state);
    (c, l)
}

#[test]
fn a_top_classic_bar_draws_its_tray_arrow_turned_over() {
    let (top, tl) = classic_bar_on(Edge::Top, true);
    let (bottom, bl) = classic_bar_on(Edge::Bottom, true);
    let (t, b) = (tl.chevron.unwrap(), bl.chevron.unwrap());
    assert_eq!((t.x, t.y, b.y), (b.x, 4, 6), "the cell 4 px from the top, 6 on a Bottom bar");
    for y in 0..18 {
        assert_eq!(
            pixels(&top, Rect::new(t.x, t.y + y, 16, 1)),
            pixels(&bottom, Rect::new(b.x, b.y + 17 - y, 16, 1)),
            "the cell's row {y} is the Bottom cell's row {}",
            17 - y
        );
    }
}

fn classic_side(edge: Edge, t: i32, drop: Option<usize>, clock: &str) -> (Canvas, TaskbarLayout) {
    classic_side_with(edge, t, drop, clock, 2)
}

fn classic_side_with(
    edge: Edge,
    t: i32,
    drop: Option<usize>,
    clock: &str,
    tasks: usize,
) -> (Canvas, TaskbarLayout) {
    use crate::taskbar::{Bands, BarSpan, ClockText};
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let (time, date) = clock.split_once('\n').unwrap_or((clock, ""));
    let counts = TaskbarCounts {
        quick: 3,
        pager: 2,
        tasks,
        tray: 1,
        show_desktop: true,
        chevron: false,
        ..TaskbarCounts::default()
    };
    let span = BarSpan { edge, length: 600, thickness: t };
    let clock_text =
        ClockText { time: text.measure(time, false, px), date: text.measure(date, false, px) };
    let l = TaskbarLayout::compute_on(
        &theme.metrics,
        &TaskbarShape::CLASSIC,
        span,
        true,
        counts,
        clock_text,
        Bands::default(),
    );
    let entry = |title: &str, active| TaskEntry {
        title: title.into(),
        active,
        attention: crate::taskbar::Attention::None,
        icon: None,
        glow: None,
        keep: 0,
    };
    let state = TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![None; 3],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: drop,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![
            PagerButton { current: true, attention: false, occupied: false },
            PagerButton::default(),
        ],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: (0..tasks)
            .map(|i| entry(["One", "Two"].get(i).unwrap_or(&"Three"), i == 0))
            .collect(),
        tray_icons: vec![None],
        meter: None,
        clock: clock.into(),
    };
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_taskbar(&mut c, &theme, &text, &l, &state);
    (c, l)
}

#[test]
fn a_classic_bar_is_pinned_at_each_edge_with_its_drop_marks_and_clock_lines() {
    let mut got = vec![("Top".to_string(), crate::pins::fnv(&classic_bar_on(Edge::Top, false).0))];
    for (edge, t, drop, clock) in [
        (Edge::Left, 60, None, "00:00"),
        (Edge::Right, 60, None, "00:00"),
        (Edge::Left, 60, Some(1), "00:00"),
        (Edge::Left, 60, Some(3), "00:00"),
        (Edge::Right, 140, None, "3:45 PM\n10/04/2026"),
    ] {
        let (c, _) = classic_side(edge, t, drop, clock);
        let drop = drop.map_or(String::new(), |d| format!(", a drop before {d}"));
        got.push((format!("{edge:?}, {t} px{drop}"), crate::pins::fnv(&c)));
    }
    crate::pins::check("classic/taskbar_edges", &got);
}

#[test]
fn a_side_classic_bar_under_60_px_draws_no_title_on_its_buttons() {
    let ink = Theme::default().colors.button_text.argb();
    let (c, l) = classic_side(Edge::Left, 50, None, "00:00");
    assert!(l.icons_only, "a 44 px button row: icons only");
    for r in &l.tasks {
        let inked = (r.x + 22..r.right() - 2)
            .any(|x| (r.y + 2..r.bottom() - 2).any(|y| c.get(x, y) == ink));
        assert!(!inked, "{r:?}: no title after the icon");
    }
}

fn classic_popup_cells(
    edge: Edge,
    arrow: bool,
    cells: impl Fn(&mut TaskbarState),
) -> (Canvas, Canvas, TaskbarLayout) {
    use crate::taskbar::{Bands, BarSpan, ClockText};
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let span = BarSpan {
        edge,
        length: if edge.is_side() { 600 } else { 800 },
        thickness: if edge.is_side() { 60 } else { 28 },
    };
    let counts = TaskbarCounts { chevron: true, ..counts(0, 0, 1) };
    let mut shape = TaskbarShape::CLASSIC;
    if !arrow {
        shape.tray_arrow = None;
    }
    let l = TaskbarLayout::compute_on(
        &theme.metrics,
        &shape,
        span,
        true,
        counts,
        ClockText::default(),
        Bands::default(),
    );
    let mut st = TaskbarState { tray_icons: vec![None], ..TaskbarState::default() };
    let draw = |l: &TaskbarLayout, st: &TaskbarState| {
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        draw_taskbar(&mut c, &theme, &text, l, st);
        c
    };
    let mut bare = l.clone();
    bare.chevron = None;
    let under = draw(&bare, &st);
    cells(&mut st);
    (draw(&l, &st), under, l)
}

#[test]
fn a_classic_chevron_cell_without_an_arrow_rises_under_the_pointer_and_sinks_while_its_flyout_is_open()
 {
    use crate::taskbar::PopupCell;
    let cs = Theme::default().colors;
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        for cell in [
            PopupCell { hot: true, open: false, held: false, ..PopupCell::default() },
            PopupCell { hot: false, open: true, held: false, ..PopupCell::default() },
            PopupCell { hot: true, open: true, held: false, ..PopupCell::default() },
        ] {
            let (c, mut want, l) = classic_popup_cells(edge, false, |st| st.chevron = cell);
            let r = l.chevron.unwrap();
            let (frame, o) =
                if cell.open { (EdgeStyle::ThinSunken, 1) } else { (EdgeStyle::ThinRaised, 0) };
            want.edge_t(r, frame, &cs, 1);
            let at = Rect::new(r.x + o, r.y + o, r.width, r.height);
            edge.draw_art(&mut want, at, |w, at| {
                crate::taskbar::draw_chevron(w, at, cs.button_text, 1)
            });
            assert_eq!(pixels(&c, r), pixels(&want, r), "{edge:?} {cell:?}");
        }
    }
}

#[test]
fn a_side_classic_buttons_title_reads_upright_as_on_a_bottom_bar() {
    let (side, l) = classic_side(Edge::Right, 60, None, "00:00");
    assert!(!l.icons_only, "labelled at 60 px");
    let r = l.tasks[1];
    let at = Rect::new(300, 4, r.width, r.height);
    let (bottom, _) = classic_row(&["Two"], |_, l| l.tasks[0] = at);
    assert_eq!(
        pixels(&side, r),
        pixels(&bottom, at),
        "Two's button and title as a bottom bar draws them"
    );
}
