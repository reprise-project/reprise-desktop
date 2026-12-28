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
fn a_blue_icon_gets_a_halo_on_blues_task_buttons_and_quick_launch() {
    use crate::icon::testing::{READABLE_ICON_PIXELS, blue_mark, haloed_pixels};
    let theme = theme_for(Interface::Blue);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tasks: 1, quick: 1, ..TaskbarCounts::default() };
    let layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let draw = |icon: Canvas| {
        let icon = Arc::new(icon);
        let mut st = state_with_tasks(&["One"]);
        st.tasks[0].icon = Some(icon.clone());
        st.quick_icons = vec![Some(icon)];
        let mut c = Canvas::new(800, layout.height as u32);
        draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &st);
        c
    };
    let (blank, marked) = (draw(Canvas::new(16, 16)), draw(blue_mark()));
    for r in [layout.tasks[0], layout.quick[0]] {
        let n = haloed_pixels(&blank.copy_rect(r), &marked.copy_rect(r));
        assert!(n >= READABLE_ICON_PIXELS, "{r:?}: {n} halo pixels");
    }
}
