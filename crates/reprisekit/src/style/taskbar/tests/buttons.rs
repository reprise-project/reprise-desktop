use super::*;

#[test]
fn a_tasks_progress_draws_inside_its_button() {
    use crate::taskbar::{TaskProgress, TaskRow};
    for iface in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(iface);
        let s = theme.look.style().unwrap();
        let counts = TaskbarCounts { tasks: 2, ..TaskbarCounts::default() };
        let mut layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40);
        layout.lay_tasks(&theme.metrics, &s.taskbar, &[0, 1], TaskRow::Shared);
        let h = layout.height as u32;
        let text = TextRenderer::load(&FontConfig::default());
        let start = TextRenderer::load(&s.start_text.font());
        let draw = |st: &TaskbarState| {
            let mut c = Canvas::new(800, h);
            draw_taskbar(&mut c, s, &theme, &text, &start, &layout, st);
            c
        };
        let mut st = state_with_tasks(&["One", "Two"]);
        let plain = draw(&st);
        st.task_progress = vec![None, Some(TaskProgress { fraction: 0.5, paused: false })];
        let shown = draw(&st);
        let changed: Vec<(i32, i32)> = (0..h as i32)
            .flat_map(|y| (0..800).map(move |x| (x, y)))
            .filter(|&(x, y)| plain.get(x, y) != shown.get(x, y))
            .collect();
        let b = layout.tasks[1];
        assert!(!changed.is_empty(), "{iface:?} draws the progress");
        assert!(
            changed.iter().all(|&(x, y)| b.contains(x, y)),
            "{iface:?} keeps it inside the second button"
        );
        if iface == Interface::Glass {
            assert!(
                changed.iter().all(|&(x, _)| x < b.x + b.width * 3 / 4),
                "Glass fills only the done half"
            );
        }
    }
}

#[test]
fn blue_and_glass_progress_painters_draw_nan_as_an_empty_bar() {
    use crate::taskbar::{TaskProgress, TaskRow};
    for iface in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(iface);
        let s = theme.look.style().unwrap();
        let counts = TaskbarCounts { tasks: 1, ..TaskbarCounts::default() };
        let mut layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 400, true, counts, 40);
        layout.lay_tasks(&theme.metrics, &s.taskbar, &[1], TaskRow::Shared);
        let h = layout.height as u32;
        let text = TextRenderer::load(&FontConfig::default());
        let start = TextRenderer::load(&s.start_text.font());
        let draw = |fraction: f64| {
            let mut st = state_with_tasks(&["One"]);
            st.task_progress = vec![Some(TaskProgress { fraction, paused: false })];
            let mut c = Canvas::new(400, h);
            draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &st);
            c
        };
        let same = |a: &Canvas, b: &Canvas| {
            (0..h as i32)
                .flat_map(|y| (0..400).map(move |x| (x, y)))
                .all(|(x, y)| a.get(x, y) == b.get(x, y))
        };
        let empty = draw(0.0);
        assert!(!same(&draw(0.5), &empty), "{iface:?} draws the progress");
        assert!(same(&draw(f64::NAN), &empty), "{iface:?} draws a NaN progress as an empty bar");
    }
}

#[test]
fn a_tasks_badge_draws_in_its_buttons_corner() {
    use crate::taskbar::{BADGE_INSET, TaskRow};
    for iface in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(iface);
        let s = theme.look.style().unwrap();
        let counts = TaskbarCounts { tasks: 2, ..TaskbarCounts::default() };
        let mut layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40);
        layout.lay_tasks(&theme.metrics, &s.taskbar, &[0, 1], TaskRow::Shared);
        let h = layout.height as u32;
        let text = TextRenderer::load(&FontConfig::default());
        let start = TextRenderer::load(&s.start_text.font());
        let draw = |st: &TaskbarState| {
            let mut c = Canvas::new(800, h);
            draw_taskbar(&mut c, s, &theme, &text, &start, &layout, st);
            c
        };
        let mut st = state_with_tasks(&["One", "Two"]);
        let plain = draw(&st);
        st.task_badge = vec![None, Some(8)];
        let shown = draw(&st);
        let b = layout.tasks[1];
        let changed: Vec<(i32, i32)> = (0..h as i32)
            .flat_map(|y| (0..800).map(move |x| (x, y)))
            .filter(|&(x, y)| plain.get(x, y) != shown.get(x, y))
            .collect();
        assert!(!changed.is_empty(), "{iface:?} draws the badge");
        assert!(
            changed.iter().all(|&(x, y)| x >= b.x + b.width / 2
                && x < b.right() - BADGE_INSET
                && y >= b.y + BADGE_INSET),
            "{iface:?} keeps it in the second button's top-right corner"
        );
        let (bx, by) = (b.right() - BADGE_INSET - 11, b.y + BADGE_INSET);
        assert_eq!(
            shown.get(bx + 5, by + 5) | 0xFF00_0000,
            0xFFFF_FFFF,
            "{iface:?}: the 8's middle bar is white"
        );
    }
}

#[test]
fn a_pinned_app_without_windows_draws_no_button_until_hot() {
    use crate::taskbar::TaskRow;
    let theme = theme_for(Interface::Blue);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tasks: 2, ..TaskbarCounts::default() };
    let mut layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40);
    layout.lay_tasks(&theme.metrics, &s.taskbar, &[0, 1], TaskRow::Shared);
    let h = layout.height as u32;
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let draw = |st: &TaskbarState| {
        let mut c = Canvas::new(800, h);
        draw_taskbar(&mut c, s, &theme, &text, &start, &layout, st);
        c
    };
    let part_px = |state, r: Rect, x, y| {
        let mut w = Canvas::new(800, h);
        s.draw(&mut w, Rect::new(0, 0, 800, h as i32), Part::Taskbar, State::Normal, 1);
        s.draw(&mut w, r, Part::TaskButton, state, 1);
        w.get(x, y)
    };
    let p = layout.tasks[0];
    let mut st = state_with_tasks(&["", "Two"]);
    let (x, y) = (p.x + 1, p.y + 2);
    let mut bar = Canvas::new(800, h);
    s.draw(&mut bar, Rect::new(0, 0, 800, h as i32), Part::Taskbar, State::Normal, 1);
    assert_eq!(draw(&st).get(x, y), bar.get(x, y), "the bar shows through");
    st.task_hot = Some(0);
    let hot = part_px(State::Hot, p, x, y);
    assert_ne!(hot, bar.get(x, y), "a Hot button shows");
    assert_eq!(draw(&st).get(x, y), hot);
    st.task_hot = None;
    st.task_pressed = Some(0);
    let held = part_px(State::Pressed, p, x, y);
    assert_ne!(held, hot, "a Pressed button differs from the Hot one");
    assert_eq!(draw(&st).get(x, y), held, "a Pressed button shows held");
}
