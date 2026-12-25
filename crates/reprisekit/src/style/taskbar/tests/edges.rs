use super::*;

#[test]
fn a_top_glass_bar_turns_the_labelled_rows_veil_over_with_the_bar() {
    let theme = theme_for(Interface::Glass);
    let s = theme.look.style().unwrap();
    let st = state_with_tasks(&["One", "Two", "Three"]);
    let (bottom, _) = draw_glass(s, 40, &st);
    let counts = TaskbarCounts { tasks: 3, ..TaskbarCounts::default() };
    let l = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 1920, true, counts, 60)
        .on_edge(Edge::Top);
    assert!(!l.icons_only && l.tasks_limit() > 1000, "a labelled row, its veil past x 1000");
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let mut top = Canvas::new(1920, 40);
    draw_taskbar(&mut top, s, &theme, &text, &start, &l, &st);
    for y in 0..40 {
        assert_eq!(
            top.get(1000, y),
            bottom.get(1000, 39 - y),
            "row {y} is the Bottom bar's row {}",
            39 - y
        );
    }
}

#[test]
fn a_held_caret_cell_draws_the_pressed_button_in_glass_and_onyx_at_scale_1_and_2() {
    let onyx = crate::glass::Settings {
        style: crate::glass::Style::Onyx,
        ..crate::glass::Settings::default()
    };
    let looks = [("glass", crate::glass::Settings::default()), ("onyx", onyx)];
    let cells = [
        ("rest", PopupCell::default()),
        ("hot", PopupCell { hot: true, ..PopupCell::default() }),
        ("open", PopupCell { open: true, ..PopupCell::default() }),
        ("held", PopupCell { hot: true, held: true, ..PopupCell::default() }),
    ];
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, g) in looks {
        let base = crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        let s = base.look.style().unwrap();
        let counts = TaskbarCounts { tray: 1, chevron: true, ..TaskbarCounts::default() };
        let l = TaskbarLayout::compute(&base.metrics, &s.taskbar, 800, true, counts, 40);
        assert!(!l.tray_arrow, "{name}: a square ^ cell");
        for d in [1, 2] {
            let (theme, l) = (base.scaled(d), l.scaled(d));
            let s = theme.look.style().unwrap();
            let text = TextRenderer::load(&theme.fonts);
            let start = TextRenderer::load(&s.start_text.font());
            let r = l.chevron.unwrap();
            let mut hashes = Vec::new();
            for (state, cell) in cells {
                let mut st = state_with_tasks(&[]);
                st.chevron = cell;
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                draw_taskbar(&mut c, s, &theme, &text, &start, &l, &st);
                let hash = crate::pins::fnv(&c.copy_rect(r));
                hashes.push(hash);
                got.push((format!("{name} {state} s{d}"), hash));
            }
            assert!(
                hashes[3] != hashes[0] && hashes[3] != hashes[1],
                "{name} s{d}: held differs from rest and hot"
            );
        }
    }
    crate::pins::check("glass/taskbar_caret_held", &got);
}

#[test]
fn a_top_bar_points_its_caret_down_in_glass() {
    let theme = theme_for(Interface::Glass);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tray: 1, chevron: true, ..TaskbarCounts::default() };
    let draw = |edge: Edge| {
        let l =
            TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40).on_edge(edge);
        let text = TextRenderer::load(&FontConfig::default());
        let start = TextRenderer::load(&s.start_text.font());
        let mut c = Canvas::new(800, l.height as u32);
        draw_taskbar(&mut c, s, &theme, &text, &start, &l, &state_with_tasks(&[]));
        (c, l.chevron.unwrap())
    };
    let ((top, t), (bottom, b)) = (draw(Edge::Top), draw(Edge::Bottom));
    assert_eq!(t, b, "the cell is centred down the bar and keeps its rect");
    for y in 0..16 {
        assert_eq!(
            pixels(&top, Rect::new(t.x, t.y + y, 16, 1)),
            pixels(&bottom, Rect::new(b.x, b.y + 15 - y, 16, 1)),
            "the cell's row {y} is the Bottom cell's row {}",
            15 - y
        );
    }
}

#[test]
fn on_a_top_bar_the_glass_pager_lights_the_current_desktop_at_its_top() {
    use crate::taskbar::{PagerButton, PagerMark, TaskRow};
    let theme = theme_for(Interface::Glass);
    let s = theme.look.style().unwrap();
    let shape = s.taskbar;
    let counts = TaskbarCounts { pager: 4, ..TaskbarCounts::default() };
    let mut l =
        TaskbarLayout::compute(&theme.metrics, &shape, 800, true, counts, 60).on_edge(Edge::Top);
    l.lay_tasks(&theme.metrics, &shape, &[], TaskRow::Icons);
    let text = TextRenderer::load(&theme.fonts);
    let start = TextRenderer::load(&s.start_text.font());
    let mut st = state_with_tasks(&[]);
    st.pager = (0..4)
        .map(|i| PagerButton { current: i == 1, attention: false, occupied: false })
        .collect();
    st.pager_mark = PagerMark::Light;
    let mut top = Canvas::new(800, 40);
    draw_taskbar(&mut top, s, &theme, &text, &start, &l, &st);
    let (bottom, cells, _) = glass_pager(PagerMark::Light, None, false);
    let r1 = l.pager[1];
    assert_eq!(r1, cells[1], "a full-height cell keeps its rect");
    for y in 0..7 {
        for x in r1.x..r1.right() {
            assert_eq!(
                top.get(x, y),
                bottom.get(x, 39 - y),
                "({x}, {y}) is the Bottom cell's foot row {} turned over",
                39 - y
            );
        }
    }
    assert!(
        lum(top.get(r1.x + 11, 1)) > lum(top.get(l.pager[0].x + 11, 1)) + 20,
        "the row under the current cell's top is lit"
    );
}

fn hidden_line(interface: Interface, edge: Edge) -> (Canvas, Canvas, std::ops::Range<i32>) {
    let theme = theme_for(interface);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tray: 1, ..TaskbarCounts::default() };
    let l = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40).on_edge(edge);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let h = l.height;
    let mut c = Canvas::new(800, h as u32);
    draw_taskbar(&mut c, s, &theme, &text, &start, &l, &state_with_tasks(&[]));
    let full = Rect::new(0, 0, 800, h);
    let mut art = Canvas::new(800, h as u32);
    if edge == Edge::Bottom {
        s.draw(&mut art, full, Part::Taskbar, State::Normal, 1)
    } else {
        art.with_rows_flipped(full, |a| s.draw(a, full, Part::Taskbar, State::Normal, 1))
    }
    let line = l.reveal_line();
    let inner =
        if edge == Edge::Bottom { Rect::new(0, 0, 800, 2) } else { Rect::new(0, h - 2, 800, 2) };
    assert_eq!(line, inner, "{interface:?} {edge:?}: the reveal line's rows");
    (c.copy_rect(line), art.copy_rect(inner), l.start.right() + 2..l.notification.x - 2)
}

#[test]
fn a_hidden_bar_leaves_its_two_inner_rows_on_screen() {
    for interface in [Interface::Blue, Interface::Glass] {
        for edge in [Edge::Bottom, Edge::Top] {
            let what = format!("{interface:?} {edge:?}");
            let (got, want, xs) = hidden_line(interface, edge);
            assert_eq!((got.width, got.height), (800, 2), "{what}");
            assert_eq!(same_columns(&got, &want, xs.clone()), Ok(()), "{what}: the bar's own rows");
            let (first, second) = (got.get(xs.start, 0), got.get(xs.start, 1));
            assert_ne!(first >> 24, 0, "{what}: the line shows");
            assert_ne!(first, second, "{what}: two rows");
        }
    }
}
