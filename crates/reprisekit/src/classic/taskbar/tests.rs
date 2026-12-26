use super::*;
use crate::taskbar::{Edge, PagerButton, TaskEntry, TaskbarCounts, TaskbarShape};
use crate::theme::FontConfig;

fn entry(title: &str, active: bool) -> TaskEntry {
    TaskEntry {
        title: title.into(),
        active,
        attention: crate::taskbar::Attention::None,
        icon: None,
        glow: None,
        keep: 0,
    }
}

fn classic_row(
    titles: &[&str],
    edit: impl FnOnce(&mut TaskbarState, &mut TaskbarLayout),
) -> (Canvas, TaskbarLayout) {
    classic_cells(TaskbarCounts::default(), titles, edit)
}

fn classic_cells(
    counts: TaskbarCounts,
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
        TaskbarCounts { tasks: titles.len(), ..counts },
        text.measure("00:00", false, theme.fonts.size_px),
    );
    let mut state = TaskbarState {
        tasks: titles.iter().map(|t| entry(t, false)).collect(),
        clock: "00:00".into(),
        ..TaskbarState::default()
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
    let state = TaskbarState {
        quick_icons: vec![None],
        pager: vec![
            PagerButton { current: true, ..PagerButton::default() },
            PagerButton::default(),
        ],
        tasks: vec![entry("One", true), entry("Two", false)],
        tray_icons: vec![None],
        clock: "00:00".into(),
        ..TaskbarState::default()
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
    use crate::taskbar::{Bands, BarSpan, ClockText};
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let (time, date) = clock.split_once('\n').unwrap_or((clock, ""));
    let counts = TaskbarCounts {
        quick: 3,
        pager: 2,
        tasks: 2,
        tray: 1,
        show_desktop: true,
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
    let state = TaskbarState {
        quick_icons: vec![None; 3],
        quick_drop: drop,
        pager: vec![
            PagerButton { current: true, ..PagerButton::default() },
            PagerButton::default(),
        ],
        tasks: vec![entry("One", true), entry("Two", false)],
        tray_icons: vec![None],
        clock: clock.into(),
        ..TaskbarState::default()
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
fn a_classic_bar_is_pinned_in_each_state_of_its_cells() {
    let none = TaskbarCounts::default();
    let pinned = |l: &mut TaskbarLayout| {
        let row = crate::taskbar::TaskRow::Shared;
        l.lay_tasks(&Theme::default().metrics, &TaskbarShape::CLASSIC, &[0, 1], row);
    };
    let pager = |current, attention| PagerButton { current, attention, occupied: false };
    let got = [
        ("a pinned app", classic_row(&["", "Two"], |_, l| pinned(l))),
        (
            "a hot pinned app",
            classic_row(&["", "Two"], |st, l| {
                pinned(l);
                st.task_hot = Some(0);
            }),
        ),
        (
            "a current, an asking and a hot desktop",
            classic_cells(TaskbarCounts { pager: 3, ..none }, &[], |st, _| {
                st.pager = vec![pager(true, false), pager(false, true), pager(false, false)];
                st.pager_hot = Some(2);
            }),
        ),
        (
            "a held quick button and a drop after the last",
            classic_cells(TaskbarCounts { quick: 2, ..none }, &[], |st, _| {
                st.quick_pressed = Some(0);
                st.quick_drop = Some(2);
            }),
        ),
        (
            "Start open from the keyboard",
            classic_row(&[], |st, _| (st.start_pressed, st.start_focus) = (true, true)),
        ),
        (
            "Show Desktop without a tray",
            classic_cells(TaskbarCounts { show_desktop: true, ..none }, &["One"], |_, _| {}),
        ),
    ]
    .map(|(name, (c, _))| (name.to_string(), crate::pins::fnv(&c)));
    crate::pins::check("classic/taskbar_states", &got);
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
    let counts = TaskbarCounts { chevron: true, tray: 1, ..TaskbarCounts::default() };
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
