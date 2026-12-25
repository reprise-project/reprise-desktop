use super::*;

fn side_bar_titled(
    theme: &Theme,
    s: &Style,
    edge: Edge,
    t: i32,
    stacks: &[u8],
    hot: Option<usize>,
    title: &str,
) -> (Canvas, TaskbarLayout) {
    side_bar_with(theme, s, edge, t, 0, stacks, title, |st| st.task_hot = hot)
}

#[allow(clippy::too_many_arguments)]
fn side_bar_with(
    theme: &Theme,
    s: &Style,
    edge: Edge,
    t: i32,
    pager: usize,
    stacks: &[u8],
    title: &str,
    tweak: impl FnOnce(&mut TaskbarState),
) -> (Canvas, TaskbarLayout) {
    use crate::taskbar::{Bands, BarSpan, ClockText, TaskRow};
    let shape = s.taskbar;
    let counts = TaskbarCounts {
        pager,
        tasks: stacks.len(),
        tray: 1,
        show_desktop: true,
        ..TaskbarCounts::default()
    };
    let span = BarSpan { edge, length: 600, thickness: t };
    let mut l = TaskbarLayout::compute_on(
        &theme.metrics,
        &shape,
        span,
        true,
        counts,
        ClockText::default(),
        Bands::default(),
    );
    l.lay_tasks(&theme.metrics, &shape, stacks, TaskRow::Shared);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let mut st = state_with_tasks(&vec![title; stacks.len()]);
    st.start_icon = Some(clear_start_logo());
    let icon = solid_icon(crate::theme::Color::rgb(160, 1, 3), shape.task_icon);
    for t in &mut st.tasks {
        t.icon = Some(icon.clone().into());
    }
    st.pager = vec![crate::taskbar::PagerButton::default(); pager];
    tweak(&mut st);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_taskbar(&mut c, s, theme, &text, &start, &l, &st);
    (c, l)
}

#[test]
fn a_glass_column_draws_its_buttons_icon_only_below_70_px() {
    let glass = theme_for(Interface::Glass);
    let mut small = theme_for(Interface::Glass);
    crate::interfaces::small_bar(&mut small, &Default::default());
    let title = "Untitled - Notepad";
    for (theme, t) in [(&glass, 60), (&small, 44)] {
        let s = theme.look.style().unwrap();
        for edge in [Edge::Left, Edge::Right] {
            let (c, l) = side_bar_titled(theme, s, edge, t, &[1, 1], None, title);
            let (bare, _) = side_bar_titled(theme, s, edge, t, &[1, 1], None, "");
            assert!(l.icons_only, "{edge:?} at {t} px: icons only");
            assert_eq!(
                same_columns(&c, &bare, 0..l.width),
                Ok(()),
                "{edge:?} at {t} px: the buttons as if untitled, no title on them"
            );
        }
    }
    let s = glass.look.style().unwrap();
    let (c, l) = side_bar_titled(&glass, s, Edge::Left, 70, &[1, 1], None, title);
    let (bare, _) = side_bar_titled(&glass, s, Edge::Left, 70, &[1, 1], None, "");
    assert!(!l.icons_only, "70 px: labelled");
    assert_ne!(same_columns(&c, &bare, 0..l.width), Ok(()), "70 px: the title on the buttons");
    let counts = TaskbarCounts { tasks: 2, ..TaskbarCounts::default() };
    let mut l = TaskbarLayout::compute(&glass.metrics, &s.taskbar, 800, true, counts, 60);
    l.lay_tasks(&glass.metrics, &s.taskbar, &[1, 1], crate::taskbar::TaskRow::Icons);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let draw = |title: &str| {
        let mut c = Canvas::new(800, l.height as u32);
        let st = state_with_tasks(&[title, title]);
        draw_taskbar(&mut c, s, &glass, &text, &start, &l, &st);
        c
    };
    assert_eq!(
        same_columns(&draw(title), &draw(""), 0..800),
        Ok(()),
        "a combined row: no title on its buttons"
    );
}

#[test]
fn an_unlocked_side_bar_marks_each_grip_with_a_line_across_the_column() {
    use crate::taskbar::{Bands, BarSpan, ClockText};
    for interface in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(interface);
        let s = theme.look.style().unwrap();
        let bar = s.part(Part::Taskbar).unwrap();
        let f = bar.frame(State::Normal);
        let row = |y: i32| bar.atlas.get(f.x, f.y + y);
        let inks = match interface {
            Interface::Glass => vec![row(0), row(1)],
            _ => vec![row(GRIP_ROW)],
        };
        let text = TextRenderer::load(&FontConfig::default());
        let start = TextRenderer::load(&s.start_text.font());
        for edge in [Edge::Left, Edge::Right] {
            let span =
                BarSpan { edge, length: 600, thickness: s.taskbar.side_default(&theme.metrics) };
            let counts = TaskbarCounts { tasks: 1, ..TaskbarCounts::default() };
            let l = TaskbarLayout::compute_on(
                &theme.metrics,
                &s.taskbar,
                span,
                false,
                counts,
                ClockText::default(),
                Bands::default(),
            );
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            draw_taskbar(&mut c, s, &theme, &text, &start, &l, &state_with_tasks(&[""]));
            for g in &l.grips {
                assert!(g.width > g.height, "{interface:?} {edge:?}: the grip lies across");
                for (k, &ink) in (0..).zip(&inks) {
                    let line: Vec<u32> = (g.x..g.right()).map(|x| c.get(x, g.y + k)).collect();
                    assert_eq!(
                        line,
                        vec![ink; g.width as usize],
                        "{interface:?} {edge:?}: the grip's row {k} in {ink:08x}"
                    );
                }
                let n = inks.len() as i32;
                assert!(
                    !inks.contains(&c.get(g.x + g.width / 2, g.y + n)),
                    "{interface:?} {edge:?}: {n} rows, hairlines"
                );
            }
        }
    }
}
