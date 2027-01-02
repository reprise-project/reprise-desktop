use super::*;

#[test]
fn a_top_glass_bar_turns_the_labelled_rows_veil_over_with_the_bar() {
    let theme = theme_for(Interface::Glass);
    let s = theme.look.style().unwrap();
    let st = state_with_tasks(&["One", "Two", "Three"]);
    let (bottom, _) = draw_glass(s, &st);
    let counts = TaskbarCounts { tasks: 3, ..TaskbarCounts::default() };
    let l = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 1920, true, counts, 60)
        .on_edge(Edge::Top);
    assert!(!l.icons_only && l.tasks_limit() > 1000, "a labelled row, its veil past x 1000");
    let top = drawn(&theme, s, &l, &st);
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
        let base = crate::interfaces::glass(&g);
        let s = base.look.style().unwrap();
        let counts = TaskbarCounts { tray: 1, chevron: true, ..TaskbarCounts::default() };
        let l = TaskbarLayout::compute(&base.metrics, &s.taskbar, 800, true, counts, 40);
        assert!(!l.tray_arrow, "{name}: a square ^ cell");
        for d in [1, 2] {
            let (theme, l) = (base.scaled(d), l.scaled(d));
            let s = theme.look.style().unwrap();
            let r = l.chevron.unwrap();
            let mut hashes = Vec::new();
            for (state, cell) in cells {
                let mut st = state_with_tasks(&[]);
                st.chevron = cell;
                let hash = crate::pins::fnv(&drawn(&theme, s, &l, &st).copy_rect(r));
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
        (drawn(&theme, s, &l, &state_with_tasks(&[])), l.chevron.unwrap())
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
