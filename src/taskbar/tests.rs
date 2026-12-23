use super::*;

/// A row whose slot `i` holds `pins[i]` and `runs[i]`; a shorter list leaves the rest None.
fn row_of(pins: &[Option<usize>], runs: &[Option<String>]) -> Vec<Slot> {
    (0..pins.len().max(runs.len()))
        .map(|i| Slot {
            pin: pins.get(i).copied().flatten(),
            run: runs.get(i).cloned().flatten(),
            ..Slot::default()
        })
        .collect()
}

/// A row whose slot `i` holds `buttons[i]`, `pins[i]` and `dialogs[i]`; a shorter list leaves the
/// rest empty.
fn keyed(buttons: &[Vec<u32>], pins: &[Option<usize>], dialogs: &[Option<u64>]) -> Vec<Slot<u32>> {
    (0..buttons.len().max(pins.len()).max(dialogs.len()))
        .map(|i| Slot {
            windows: buttons.get(i).cloned().unwrap_or_default(),
            pin: pins.get(i).copied().flatten(),
            run: None,
            dialog: dialogs.get(i).copied().flatten(),
        })
        .collect()
}

#[test]
fn date_text_names_the_weekday_and_the_month_where_its_pattern_does() {
    let s = date_text();
    let today = reprisefs::locale::localtime(clock_now());
    let name = |part| reprisefs::locale::strftime(&today, part);
    assert!(s.contains(&name(c"%A")), "{s} holds the weekday");
    if reprisefs::locale::long_date_format().contains("%B") {
        assert!(s.contains(&name(c"%B")), "{s} holds the month");
    }
}
use reprisekit::taskbar::TASK_GAP;

#[test]
fn spot_redraw_waits_for_the_tick() {
    assert_eq!(
        spot_due(Some(10), Some(10), false, false),
        SpotStep::Nothing,
        "same x"
    );
    assert_eq!(
        spot_due(Some(10), Some(11), false, false),
        SpotStep::Arm,
        "first move arms"
    );
    assert_eq!(
        spot_due(Some(10), Some(12), false, true),
        SpotStep::Wait,
        "armed: the tick draws it"
    );
    assert_eq!(
        spot_due(None, Some(12), false, false),
        SpotStep::Nothing,
        "a new hot button redraws anyway"
    );
    assert_eq!(
        spot_due(Some(10), Some(10), true, false),
        SpotStep::Arm,
        "a still pointer over a fading spot arms"
    );
    assert_eq!(
        spot_due(Some(10), Some(10), true, true),
        SpotStep::Wait,
        "armed: the tick draws the next step"
    );
}

#[test]
fn entering_a_task_button_fades_its_spot_in_from_dark() {
    let t0 = std::time::Instant::now();
    let ms = std::time::Duration::from_millis(100);
    let entered = spot_fade(Tween::default(), None, Some(1), t0, 100);
    assert_eq!(entered.value(t0), 0.0, "entering starts dark");
    assert_eq!(entered.value(t0 + ms), 1.0, "and is whole after the fade");
    let mid = t0 + ms / 2;
    let kept = spot_fade(entered, Some(1), Some(1), mid, 100);
    assert_eq!(kept, entered, "moving inside the button keeps its fade");
    let next = spot_fade(entered, Some(1), Some(2), mid, 100);
    assert_eq!(next.value(mid), 0.0, "the next button starts dark");
    assert!(!next.settled(mid + ms / 2), "and fades over its own 100 ms");
    let left = spot_fade(next, Some(2), None, mid, 100);
    assert!(left.settled(mid), "leaving the row settles the fade");
    let still = spot_fade(left, None, Some(3), mid, 0);
    assert_eq!(
        still.value(mid),
        1.0,
        "with no fade time the spot is whole at once"
    );
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_taskbar_menu() {
    use crate::raster::Canvas;
    use crate::startmenu::{MenuLayout, MenuStyle, draw_menu};
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, Theme};
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let (items, _) = taskbar_menu(true, false, None, None);
    let style =
        MenuStyle::context_for(&theme, &items).fit(&text, &items, theme.fonts.size_px, i32::MAX);
    let layout = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let mut c = Canvas::new(layout.width as u32, layout.height as u32);
    draw_menu(&mut c, &theme, &text, &layout, &items, None, "", false);
    crate::raster::write_preview(&c, "taskbarmenu-preview.png");
}

/// Writes target/windowlist-preview.png for a visual check.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_window_list() {
    use crate::raster::Canvas;
    use crate::startmenu::{MenuLayout, MenuStyle, draw_menu};
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, Theme};
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let titles = ["~/projects - foot", "~/notes - foot", "htop - foot"].map(String::from);
    let (items, _) = window_list(&titles, 4, false);
    let style = MenuStyle::submenu(&theme).fit(&text, &items, theme.fonts.size_px, i32::MAX);
    let layout = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let mut c = Canvas::new(layout.width as u32, layout.height as u32);
    draw_menu(&mut c, &theme, &text, &layout, &items, None, "", false);
    crate::raster::write_preview(&c, "windowlist-preview.png");
}

#[test]
fn the_pager_menu_starts_with_rename_desktop() {
    let (items, commands) = taskbar_menu(true, true, Some(2), None);
    assert_eq!(items.len(), 13);
    assert_eq!(commands[0], Some(TaskbarCommand::RenameDesktop(2)));
    assert!(matches!(&items[0], MenuItem::Entry { label, .. } if label == "Rename Desktop..."));
    assert!(matches!(items[1], MenuItem::Separator));
    assert_eq!(commands[2], Some(TaskbarCommand::Toolbars));
}

#[test]
fn the_undo_row_follows_the_tile_rows_and_names_the_last_arrange() {
    use crate::arrange::Undo;
    let (items, commands) = taskbar_menu(true, true, None, Some(Undo::Tile));
    assert_eq!(items.len(), 12);
    assert_eq!(commands[4], Some(TaskbarCommand::TileVertical));
    assert_eq!(commands[5], Some(TaskbarCommand::UndoArrange));
    assert!(matches!(&items[5], MenuItem::Entry { label, .. } if label == "Undo Tile"));
    assert_eq!(commands[6], Some(TaskbarCommand::ShowDesktop));
    let (items, _) = taskbar_menu(true, true, None, Some(Undo::Cascade));
    assert!(matches!(&items[5], MenuItem::Entry { label, .. } if label == "Undo Cascade"));
}

#[test]
fn taskbar_menu_lists_its_rows() {
    let (items, commands) = taskbar_menu(true, true, None, None);
    assert_eq!(items.len(), 11);
    assert_eq!(commands[0], Some(TaskbarCommand::Toolbars));
    assert!(matches!(items[0], MenuItem::Entry { submenu: true, .. }));
    assert!(matches!(items[1], MenuItem::Separator));
    assert_eq!(commands[2], Some(TaskbarCommand::Cascade));
    assert_eq!(commands[5], Some(TaskbarCommand::ShowDesktop));
    assert!(matches!(items[6], MenuItem::Separator));
    assert_eq!(commands[7], Some(TaskbarCommand::TaskManager));
    assert!(matches!(items[8], MenuItem::Separator));
    assert_eq!(commands[9], Some(TaskbarCommand::LockTaskbar));
    assert!(matches!(items[9], MenuItem::Entry { checked: true, .. }));
    assert_eq!(commands[10], Some(TaskbarCommand::Properties));
    for it in &items[2..6] {
        assert!(matches!(it, MenuItem::Entry { enabled: true, .. }));
    }
    let (items, _) = taskbar_menu(false, false, None, None);
    assert!(matches!(items[9], MenuItem::Entry { checked: false, .. }));
    for it in &items[2..5] {
        assert!(matches!(it, MenuItem::Entry { enabled: false, .. }));
    }
    assert!(matches!(items[5], MenuItem::Entry { enabled: true, .. }));
    let (rows, cmds) = toolbars_menu(true, false);
    assert_eq!(cmds, vec![Some(TaskbarCommand::QuickLaunch)]);
    assert!(matches!(rows[0], MenuItem::Entry { checked: true, .. }));
    assert!(matches!(
        toolbars_menu(false, false).0[0],
        MenuItem::Entry {
            checked: false,
            enabled: true,
            ..
        }
    ));
    assert!(
        matches!(
            toolbars_menu(true, true).0[0],
            MenuItem::Entry { enabled: false, .. }
        ),
        "greyed with the programs pinned to the task row"
    );
}

#[test]
fn clock_format() {
    // Locale-dependent: a colon between two runs of digits and no stray padding.
    let s = clock_text();
    assert_eq!(s, s.trim());
    let (h, rest) = s.split_once(':').expect("HH:MM");
    assert!(h.chars().all(|c| c.is_ascii_digit()) && !h.is_empty());
    assert!(rest.as_bytes()[..2].iter().all(u8::is_ascii_digit));
}

fn lay_buttons(
    layout: &mut TaskbarLayout,
    m: &reprisekit::theme::Metrics,
    shape: &TaskbarShape,
    apps: &[String],
    mode: TaskbarButtons,
) -> Vec<Vec<usize>> {
    lay_slots(
        layout,
        m,
        shape,
        apps,
        &ends(apps.len()),
        &[],
        0,
        &[],
        mode,
        |_| false,
    )
    .0
    .into_iter()
    .map(|s| s.windows)
    .collect()
}

fn keys(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

/// when_full groups an app's windows once every row of the bar is full.
#[test]
fn a_bar_of_rows_groups_only_once_every_row_is_full() {
    use reprisekit::taskbar::{Bands, BarSpan, ClockText, Edge};
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let mut apps = keys(&["a", "a"]);
    apps.extend((0..14).map(|k| format!("app{k}")));
    let counts = TaskbarCounts {
        tasks: apps.len(),
        ..TaskbarCounts::default()
    };
    let bar = |rows: i32| {
        let span = BarSpan {
            edge: Edge::Bottom,
            length: 800,
            thickness: rows * m.taskbar_height,
        };
        let clock = ClockText::default();
        TaskbarLayout::compute_on(&m, &shape, span, true, counts, clock, Bands::default())
    };
    let plan = lay_buttons(&mut bar(1), &m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(
        plan.len(),
        15,
        "one row of sixteen is full: the a windows share"
    );
    let plan = lay_buttons(&mut bar(2), &m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(plan.len(), 16, "two rows hold eight each");
}

/// Up a side, when_full groups an app's windows once the column holds no more full buttons, not at
/// `GROUP_BELOW`; along the bottom the same windows stay apart.
#[test]
fn a_side_bar_groups_when_its_column_is_full() {
    use reprisekit::taskbar::{Bands, BarSpan, ClockText, Edge};
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let apps = keys(&["a", "a", "b", "c", "d", "e", "f", "g", "h", "i"]);
    let counts = TaskbarCounts {
        tasks: apps.len(),
        ..TaskbarCounts::default()
    };
    let column = |length: i32| {
        let span = BarSpan {
            edge: Edge::Left,
            length,
            thickness: 60,
        };
        TaskbarLayout::compute_on(
            &m,
            &shape,
            span,
            true,
            counts,
            ClockText::default(),
            Bands::default(),
        )
    };
    let mut side = column(200);
    let plan = lay_buttons(&mut side, &m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(plan.len(), 9, "the two a windows share a button");
    // 27..370 down a 400 px column: 31 px a button, under GROUP_BELOW, yet room for ten full buttons.
    let mut tall = column(400);
    let plan = lay_buttons(&mut tall, &m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(
        plan.len(),
        10,
        "ten full buttons fit: each window keeps its own"
    );
    let mut row = TaskbarLayout::compute(&m, &shape, 1920, true, counts, 30);
    let plan = lay_buttons(&mut row, &m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(plan.len(), 10, "a 1920 px row has room for each");
}

/// Glass's 60 px column is icons only, buttons 2 px apart: an app's windows share a button once full
/// buttons no longer fit, so none waits behind the » cell.
#[test]
fn an_icon_only_glass_column_groups_by_its_icon_buttons_gap() {
    use reprisekit::interface::Interface;
    use reprisekit::taskbar::{Bands, BarSpan, ClockText, Edge};
    let glass = reprisekit::interfaces::theme_for(Interface::Glass);
    let (m, shape) = (&glass.metrics, glass.taskbar_shape());
    let column = |tasks: usize| {
        let span = BarSpan {
            edge: Edge::Left,
            length: 800,
            thickness: 60,
        };
        let counts = TaskbarCounts {
            tasks,
            ..TaskbarCounts::default()
        };
        TaskbarLayout::compute_on(
            m,
            &shape,
            span,
            true,
            counts,
            ClockText::default(),
            Bands::default(),
        )
    };
    let l = column(1);
    assert!(l.icons_only, "Glass's 60 px column: icons only");
    let room = l.tasks_limit() - l.tasks_x();
    let (button, pitch) = l.icon_step(&shape);
    assert_eq!(pitch - button, 2, "the icon buttons' gap");
    let n = room / button;
    assert!(n * pitch - 2 > room, "{n} buttons in {room} px");
    let mut apps = keys(&["a", "a"]);
    apps.extend((2..n).map(|i| i.to_string()));
    let mut l = column(apps.len());
    let plan = lay_buttons(&mut l, m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(
        plan.len(),
        apps.len() - 1,
        "the two a windows share a button"
    );
    assert_eq!(l.tasks.len(), plan.len(), "every button shows");
    assert_eq!(l.more, None);
}

#[test]
fn the_clock_lines_are_the_time_the_weekday_and_the_date() {
    let [time, weekday, date] = bar_clock_lines();
    assert_eq!(time, clock_text());
    assert!(
        !weekday.is_empty() && !weekday.chars().any(|c| c.is_ascii_digit()),
        "the weekday is a name, not {weekday:?}"
    );
    assert!(
        date.chars().any(|c| c.is_ascii_digit()) && !date.contains('\n'),
        "the date is one line of digits and separators, not {date:?}"
    );
}

#[test]
fn plan_buttons_groups_only_when_the_bar_is_full() {
    let apps = keys(&["a", "b", "a", "c"]);
    let when_full = TaskbarButtons::WhenFull;
    let wide = plan_buttons(&apps, 1000, GROUP_BELOW, TASK_GAP, when_full);
    assert_eq!(wide, vec![vec![0], vec![1], vec![2], vec![3]]);
    // Tight: the two-window app "a" collapses at its first slot, the singles stay put.
    let tight = plan_buttons(&apps, 120, GROUP_BELOW, TASK_GAP, when_full);
    assert_eq!(tight, vec![vec![0, 2], vec![1], vec![3]]);
}

#[test]
fn plan_buttons_handles_empty_and_all_grouped() {
    let when_full = TaskbarButtons::WhenFull;
    assert!(plan_buttons(&[], 100, GROUP_BELOW, TASK_GAP, when_full).is_empty());
    let same: Vec<String> = vec!["x".into(); 5];
    let tight = plan_buttons(&same, 100, GROUP_BELOW, TASK_GAP, when_full);
    assert_eq!(tight, vec![vec![0, 1, 2, 3, 4]]);
}

#[test]
fn combine_groups_every_app_with_two_or_more_windows_however_roomy() {
    let apps = keys(&["a", "b", "a", "c", "b", "a"]);
    let want = vec![vec![0, 2, 5], vec![1, 4], vec![3]];
    for avail in [120, 1000, 10_000] {
        assert_eq!(
            plan_buttons(&apps, avail, GROUP_BELOW, TASK_GAP, TaskbarButtons::Combine),
            want,
            "one button per app in first-window order at {avail} px"
        );
    }
    assert!(plan_buttons(&[], 1000, GROUP_BELOW, TASK_GAP, TaskbarButtons::Combine).is_empty());
}

#[test]
fn never_gives_every_window_its_own_button_however_tight() {
    let apps = keys(&["a", "b", "a", "a"]);
    for avail in [0, 120, 1000] {
        assert_eq!(
            plan_buttons(&apps, avail, GROUP_BELOW, TASK_GAP, TaskbarButtons::Never),
            vec![vec![0], vec![1], vec![2], vec![3]],
            "one button per window at {avail} px"
        );
    }
}

#[test]
fn each_buttons_mode_lays_its_own_row() {
    use crate::config::Config;
    let apps = keys(&["a", "b", "a", "c"]);
    let row = |text: &str| {
        let cfg = Config::parse(text).unwrap();
        let (m, shape) = (&cfg.theme.metrics, cfg.theme.taskbar_shape());
        let counts = TaskbarCounts {
            tasks: apps.len(),
            ..TaskbarCounts::default()
        };
        let mut l = TaskbarLayout::compute(m, &shape, 800, true, counts, 30);
        let plan = lay_buttons(&mut l, m, &shape, &apps, cfg.taskbar.buttons);
        (plan, l.tasks, l.stacks)
    };
    let (plan, tasks, stacks) = row("");
    assert_eq!(plan.len(), 4, "when_full has room for every window");
    assert_eq!(tasks[1], Rect::new(222, 4, 160, 22));
    assert_eq!(stacks, vec![1; 4]);
    let (plan, tasks, stacks) = row("[taskbar]\nbuttons = \"combine\"\n");
    assert_eq!(plan, vec![vec![0, 2], vec![1], vec![3]]);
    assert_eq!(
        tasks,
        vec![
            Rect::new(59, 4, 25, 22),
            Rect::new(87, 4, 22, 22),
            Rect::new(112, 4, 22, 22),
        ],
        "square icon buttons, the one for two windows longer by the edge behind it"
    );
    assert_eq!(stacks, vec![2, 1, 1]);
    let (plan, tasks, _) = row("[taskbar]\nbuttons = \"never\"\n");
    assert_eq!(plan.len(), 4);
    assert_eq!(tasks[1].width, 160);
}

#[test]
fn never_stops_shrinking_where_when_full_would_group() {
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let apps: Vec<String> = vec!["x".into(); 12];
    let counts = TaskbarCounts {
        tasks: apps.len(),
        ..TaskbarCounts::default()
    };
    let mut l = TaskbarLayout::compute(&m, &shape, 600, true, counts, 30);
    let plan = lay_buttons(&mut l, &m, &shape, &apps, TaskbarButtons::Never);
    assert_eq!(plan.len(), 12, "a button per window");
    assert!(l.tasks.iter().all(|r| r.width >= GROUP_BELOW));
    assert!(l.tasks.len() < 12, "the rest wait behind the »");
    let mut l = TaskbarLayout::compute(&m, &shape, 600, true, counts, 30);
    let plan = lay_buttons(&mut l, &m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(
        plan,
        vec![(0..12).collect::<Vec<_>>()],
        "one grouped button"
    );
    assert_eq!(l.stacks, vec![12]);
}

/// A top bar lays its task row after mirroring, so the buttons keep the screen-edge gap against the top.
#[test]
fn a_top_bar_lays_its_task_row_against_the_screen_edge() {
    use reprisekit::taskbar::Edge;
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let apps = keys(&["a", "b", "a", "c"]);
    let counts = TaskbarCounts {
        tasks: apps.len(),
        ..TaskbarCounts::default()
    };
    let mut l = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30).on_edge(Edge::Top);
    let plan = lay_buttons(&mut l, &m, &shape, &apps, TaskbarButtons::WhenFull);
    assert_eq!(plan.len(), 4);
    assert_eq!(l.tasks[1], Rect::new(222, 2, 160, 22));
    assert_eq!(l.edge, Edge::Top);
}

fn pin(file: &str, class: Option<&str>) -> QuickItem {
    let class = class.map_or(String::new(), |c| format!("StartupWMClass={c}\n"));
    let text = format!("[Desktop Entry]\nType=Application\nName={file}\nExec=x\n{class}");
    QuickItem {
        file: file.into(),
        entry: crate::quicklaunch::parse(&text, &file.parse().unwrap(), "foot", false).unwrap(),
        app: reprisefs::apps::parse_desktop(&text, &file.parse().unwrap()),
    }
}

#[test]
fn a_window_finds_its_pin_by_desktop_id_then_class_then_file_name() {
    let pins = [
        pin("foot.desktop", None),
        pin("footclient.desktop", None),
        pin("code.desktop", None),
        pin("vscode.desktop", Some("Code")),
        pin("org.gnome.Nautilus.desktop", None),
    ];
    assert_eq!(
        pin_for(
            &pins,
            "org.gnome.Nautilus",
            Some("org.gnome.Nautilus.desktop")
        ),
        Some(4)
    );
    assert_eq!(pin_for(&pins, "FOOT", None), Some(0), "by file name");
    assert_eq!(
        pin_for(&pins, "foot", Some("footclient.desktop")),
        Some(1),
        "the desktop id wins over a file name"
    );
    assert_eq!(
        pin_for(&pins, "code", None),
        Some(3),
        "the class wins over a file name"
    );
    assert_eq!(pin_for(&pins, "alacritty", None), None);
    assert_eq!(pin_for(&pins, "", Some("foot.desktop")), None);
}

#[test]
fn a_pinned_action_takes_the_windows_of_the_program_it_starts() {
    let app = |s: &str| reprisefs::apps::AppId::new(s);
    let runs = [None, app("reprise-terminal"), app("foot")];
    assert_eq!(
        action_pin_for(&runs, "reprise.terminal", Some("reprise-terminal.desktop")),
        Some(1),
        "by the desktop file"
    );
    assert_eq!(
        action_pin_for(&runs, "FOOT", None),
        Some(2),
        "by the app id"
    );
    assert_eq!(
        action_pin_for(&runs, "reprise.notepad", Some("reprise-notepad.desktop")),
        None
    );
    assert_eq!(action_pin_for(&runs, "", None), None);
}

#[test]
fn pinned_actions_resolve_their_programs_again_only_for_new_commands_or_a_cleared_index() {
    let resolved = std::cell::Cell::new(0);
    let resolve = |c: &str| {
        resolved.set(resolved.get() + 1);
        reprisefs::apps::AppId::new(c)
    };
    let mut cache = PinApps::default();
    let pins = [None, Some("foot")];
    let foot = vec![None, reprisefs::apps::AppId::new("foot")];
    assert_eq!(cache.of(pins.into_iter(), resolve), foot);
    assert_eq!(cache.of(pins.into_iter(), resolve), foot);
    assert_eq!(resolved.replace(0), 1, "a second draw resolves nothing");
    let kitty = [None, Some("kitty")];
    assert_eq!(
        cache.of(kitty.into_iter(), resolve),
        [None, reprisefs::apps::AppId::new("kitty")]
    );
    assert_eq!(resolved.replace(0), 1, "a new terminal resolves");
    cache.clear();
    cache.of(kitty.into_iter(), resolve);
    assert_eq!(resolved.get(), 1, "a new app index resolves");
}

fn ends(n: usize) -> Vec<Place> {
    (0..n).map(|i| Place::end(i as u64)).collect()
}
fn order(slots: &[Slot]) -> Vec<String> {
    slots
        .iter()
        .map(|s| match (s.pin, s.dialog) {
            (Some(k), _) => format!("p{k}"),
            (_, Some(d)) => format!("d{d}"),
            _ => format!("w{}", s.windows[0]),
        })
        .collect()
}

#[test]
fn an_anchored_button_sits_after_that_many_pins() {
    let places = [Place { anchor: 0, seq: 5 }, Place { anchor: 1, seq: 6 }];
    let slots = merge_row(vec![vec![0], vec![1]], 2, &[None, None], &places, &[]);
    assert_eq!(order(&slots), ["w0", "p0", "w1", "p1"]);
}

#[test]
fn a_new_window_lands_after_a_moved_one() {
    let places = [Place { anchor: 0, seq: 9 }, Place::end(3), Place::end(10)];
    let slots = merge_row(vec![vec![0], vec![1], vec![2]], 1, &[None; 3], &places, &[]);
    assert_eq!(order(&slots), ["w0", "p0", "w1", "w2"]);
}

#[test]
fn an_anchor_past_the_pins_sits_at_the_end() {
    let places = [Place { anchor: 5, seq: 1 }, Place::end(2)];
    let slots = merge_row(vec![vec![0], vec![1]], 1, &[None, None], &places, &[]);
    assert_eq!(order(&slots), ["p0", "w0", "w1"]);
}

#[test]
fn a_group_sits_at_its_earliest_window() {
    let places = [Place::end(4), Place::end(5), Place { anchor: 0, seq: 1 }];
    let slots = merge_row(vec![vec![0, 2], vec![1]], 1, &[None; 3], &places, &[]);
    assert_eq!(order(&slots), ["w0", "p0", "w1"]);
}

#[test]
fn a_dialog_takes_its_own_place() {
    let places = [Place::end(1), Place::end(3)];
    let dialogs = [DialogTask {
        id: 7,
        place: Place::end(2),
    }];
    let slots = merge_row(vec![vec![0], vec![1]], 0, &[None, None], &places, &dialogs);
    assert_eq!(order(&slots), ["w0", "d7", "w1"]);
}

#[test]
fn pinned_slots_lead_in_pin_order_and_unmatched_apps_follow() {
    let pin_of = [None, Some(0), None, Some(0), Some(0)];
    let slot = |windows: &[usize], pin: Option<usize>| Slot {
        windows: windows.to_vec(),
        pin,
        ..Slot::default()
    };
    let combined = merge_row(
        vec![vec![0], vec![1, 3, 4], vec![2]],
        2,
        &pin_of,
        &ends(5),
        &[],
    );
    assert_eq!(
        combined,
        [
            slot(&[1, 3, 4], Some(0)),
            slot(&[], Some(1)),
            slot(&[0], None),
            slot(&[2], None),
        ]
    );
    let plan = (0..5).map(|i| vec![i]).collect();
    assert_eq!(
        merge_row(plan, 2, &pin_of, &ends(5), &[]),
        [
            slot(&[1], Some(0)),
            slot(&[3], Some(0)),
            slot(&[4], Some(0)),
            slot(&[], Some(1)),
            slot(&[0], None),
            slot(&[2], None),
        ]
    );
    assert_eq!(
        merge_row(vec![vec![0]], 2, &[Some(0)], &ends(1), &[]),
        [slot(&[0], Some(0)), slot(&[], Some(1))]
    );
    assert_eq!(
        merge_row(Vec::new(), 2, &[], &[], &[]),
        [slot(&[], Some(0)), slot(&[], Some(1))]
    );
    assert_eq!(
        merge_row(
            vec![vec![1], vec![0]],
            0,
            &[],
            &[Place::end(1), Place::end(0)],
            &[]
        ),
        [slot(&[1], None), slot(&[0], None)]
    );
}

#[test]
fn lay_slots_puts_idle_pins_in_icon_slots() {
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let apps = keys(&["foot", "kitty", "foot"]);
    let pin_of = [Some(1), None, Some(1)];
    let counts = TaskbarCounts {
        tasks: 4,
        ..TaskbarCounts::default()
    };
    let mut l = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
    let slots = lay_slots(
        &mut l,
        &m,
        &shape,
        &apps,
        &ends(3),
        &pin_of,
        2,
        &[],
        TaskbarButtons::WhenFull,
        |_| false,
    )
    .0;
    let windows: Vec<Vec<usize>> = slots.iter().map(|s| s.windows.clone()).collect();
    assert_eq!(windows, [vec![], vec![0], vec![2], vec![1]]);
    assert_eq!(l.stacks, [0, 1, 1, 1]);
    assert_eq!(l.tasks[0], Rect::new(59, 4, 22, 22), "the idle pin");
    assert_eq!(l.tasks[1], Rect::new(84, 4, 160, 22));
    let mut l = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
    lay_slots(
        &mut l,
        &m,
        &shape,
        &apps,
        &ends(3),
        &pin_of,
        2,
        &[],
        TaskbarButtons::Combine,
        |_| false,
    );
    assert_eq!(l.stacks, [0, 2, 1]);
    let widths: Vec<i32> = l.tasks.iter().map(|r| r.width).collect();
    assert_eq!(widths, [22, 25, 22]);
}

#[test]
fn a_full_row_or_column_swaps_the_active_windows_button_into_the_last_place_shown() {
    use reprisekit::taskbar::{Bands, BarSpan, ClockText, Edge};
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let names: Vec<String> = (0..10).map(|i| format!("app{i}")).collect();
    let apps = keys(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let counts = TaskbarCounts {
        tasks: 10,
        ..TaskbarCounts::default()
    };
    let bars = [
        TaskbarLayout::compute(&m, &shape, 300, true, counts, 30),
        TaskbarLayout::compute_on(
            &m,
            &shape,
            BarSpan {
                edge: Edge::Left,
                length: 260,
                thickness: 60,
            },
            true,
            counts,
            ClockText::default(),
            Bands::default(),
        ),
    ];
    for bar in bars {
        let edge = bar.edge;
        let lay = |active: usize| {
            let mut l = bar.clone();
            let (slots, shown) = lay_slots(
                &mut l,
                &m,
                &shape,
                &apps,
                &ends(10),
                &[],
                0,
                &[],
                TaskbarButtons::Combine,
                |s: &Slot| s.windows == [active],
            );
            let order: Vec<usize> = slots.iter().map(|s| s.windows[0]).collect();
            (l.tasks.len(), l.more.is_some(), order, shown)
        };
        let (n, more, order, shown) = lay(9);
        assert!(more && n < 10, "{edge:?}: ten icons overrun the bar");
        let mut expected: Vec<usize> = (0..10).collect();
        expected.swap(n - 1, 9);
        assert_eq!(
            order, expected,
            "{edge:?}: the active window's button swaps places with the last one shown"
        );
        assert_eq!(shown.order(&order), (0..10).collect::<Vec<_>>());
        let (_, _, order, shown) = lay(0);
        assert_eq!(
            order,
            (0..10).collect::<Vec<_>>(),
            "{edge:?}: a shown one stays"
        );
        assert_eq!(shown, Shown::default());
    }
}

/// Pins p0..p5, each with a window, the active one on p5 shown in place 2 of 3: a drag on the
/// row reorders the pins as the same drag on the row as stored would.
#[test]
fn a_drag_on_an_overflowing_row_keeps_the_stored_pin_order() {
    let stored = row_of(&[Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)], &[]);
    let shown = Shown::swap(2, 5);
    let row = shown.order(&stored);
    assert_eq!(
        reorder_shown(&row, shown, 1, 0),
        reorder_row(&stored, 1, 0),
        "p1 before p0"
    );
    assert_eq!(
        reorder_shown(&row, shown, 1, 0).unwrap().0,
        [1, 0, 2, 3, 4, 5],
        "p5 keeps its place after p4"
    );
    assert_eq!(
        reorder_shown(&row, shown, 0, 3).unwrap().0,
        [1, 2, 0, 3, 4, 5],
        "dropped between the swapped-in p5 and p3, p0 goes before p3"
    );
    assert_eq!(
        reorder_shown(&row, shown, 2, 0).unwrap().0,
        [5, 0, 1, 2, 3, 4],
        "the active p5 itself moves from its stored place"
    );
    assert_eq!(
        reorder_shown(&row, shown, 0, 2).unwrap().0,
        [1, 0, 2, 3, 4, 5],
        "dropped between p1 and the swapped-in p5, p0 stays in view"
    );
    assert_eq!(reorder_shown(&row, shown, 2, 2), None, "in place");
    assert_eq!(reorder_shown(&row, shown, 2, 3), None, "in place");
    assert_eq!(insert_shown(&row, shown, 1, 1), insert_pins(&stored, 1, 1));
    assert_eq!(
        insert_shown(&row, shown, 2, 1),
        insert_pins(&stored, 2, 1),
        "a launcher dropped before the swapped-in p5 goes in at that place"
    );
}

/// Pins A, B (two windows), C and D, the active window on D shown in place 2 of 3, which splits
/// B's buttons: the gap between B's first button and D stands after B.
#[test]
fn the_gap_after_a_pinned_app_the_overflow_split_stands_after_its_buttons() {
    let stored = row_of(&[Some(0), Some(1), Some(1), Some(2), Some(3)], &[]);
    let shown = Shown::swap(2, 4);
    let row = shown.order(&stored);
    assert_eq!(
        reorder_shown(&row, shown, 0, 2).unwrap().0,
        [1, 0, 2, 3],
        "A dropped between B and D goes after B"
    );
    assert_eq!(
        insert_shown(&row, shown, 2, 1),
        insert_pins(&stored, 2, 1),
        "a launcher dropped there goes in after B too"
    );
    assert_eq!(
        insert_shown(&row, shown, 1, 1),
        insert_pins(&stored, 1, 1),
        "before B, as stored"
    );
}

#[test]
fn a_dragged_button_drops_among_the_row_units() {
    let tasks = [
        Rect::new(0, 0, 60, 40),
        Rect::new(62, 0, 60, 40),
        Rect::new(124, 0, 60, 40),
        Rect::new(186, 0, 60, 40),
    ];
    let pins = [Some(0), Some(0), Some(1), None];
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &[]), 3, (10, 0)),
        0
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &[]), 3, (60, 0)),
        0,
        "pin 0 spans 0..122"
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &[]), 3, (61, 0)),
        1
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &[]), 3, (150, 0)),
        1
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &[]), 3, (160, 0)),
        2
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &[]), 3, (400, 0)),
        2,
        "the unpinned button stays last"
    );
    let mut order = vec!["foot", "files"];
    assert!(move_button(
        &mut order,
        0,
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &[]), 3, (160, 0))
    ));
    assert_eq!(order, ["files", "foot"]);
}

#[test]
fn a_reorder_slides_the_buttons_whose_x_changed_from_their_old_x() {
    let k = TaskKey::<u8>::Window;
    let old = [(k(1), 0), (k(2), 62), (TaskKey::Pin(0), 124), (k(3), 186)];
    let new = [(k(2), 0), (k(1), 62), (TaskKey::Pin(0), 124), (k(4), 186)];
    assert_eq!(
        moved_buttons(&old, &new),
        [(k(2), 62, 0), (k(1), 0, 62)],
        "the pin stays put; a button new to the row or gone from it slides nowhere"
    );
}

fn win(ws: &[u8]) -> Slot<u8> {
    Slot {
        windows: ws.to_vec(),
        ..Slot::default()
    }
}

fn pin_slot(k: usize, ws: &[u8]) -> Slot<u8> {
    Slot {
        pin: Some(k),
        ..win(ws)
    }
}

/// Rects along one row, `w` wide each from x 0, or of the given widths.
fn along(widths: &[i32]) -> Vec<Rect> {
    let mut x = 0;
    (widths.iter())
        .map(|&w| {
            let r = Rect::new(x, 0, w, 30);
            x += w + 2;
            r
        })
        .collect()
}

#[test]
fn closing_a_middle_button_fades_it_and_slides_the_rest_into_its_place() {
    let k = TaskKey::<u8>::Window;
    let old = [win(&[1]), win(&[2]), win(&[3])];
    let new = [win(&[1]), win(&[3])];
    let c = row_change((&old, &along(&[160; 3])), (&new, &along(&[160; 2]))).unwrap();
    assert_eq!(c.removed, [1]);
    assert!(c.added.is_empty());
    assert_eq!(c.slides, [(k(1), k(1), 0, 0), (k(3), k(3), 324, 162)]);
}

#[test]
fn opening_a_window_fades_its_button_in() {
    let old = [win(&[1])];
    let new = [win(&[1]), win(&[2])];
    let c = row_change((&old, &along(&[160])), (&new, &along(&[160; 2]))).unwrap();
    assert_eq!(c.added, [TaskKey::Window(2)]);
    assert!(c.removed.is_empty());
}

#[test]
fn a_group_keeps_its_first_buttons_place_and_the_joined_one_fades() {
    let k = TaskKey::<u8>::Window;
    let old = [win(&[1]), win(&[2]), win(&[3])];
    let new = [win(&[1, 2]), win(&[3])];
    let c = row_change((&old, &along(&[160; 3])), (&new, &along(&[160; 2]))).unwrap();
    assert_eq!(c.removed, [1], "the second window's button goes");
    assert_eq!(c.slides, [(k(1), k(1), 0, 0), (k(3), k(3), 324, 162)]);
    let split = row_change((&new, &along(&[160; 2])), (&old, &along(&[160; 3]))).unwrap();
    assert_eq!(split.added, [k(2)], "a split fades the new button in");
}

#[test]
fn a_pin_taking_its_window_grows_in_place_and_pushes_the_rest() {
    let old = [pin_slot(0, &[]), win(&[5])];
    let new = [pin_slot(0, &[4]), win(&[5])];
    let c = row_change((&old, &along(&[24, 160])), (&new, &along(&[160, 160]))).unwrap();
    assert!(c.added.is_empty() && c.removed.is_empty());
    assert_eq!(
        c.slides,
        [
            (TaskKey::Pin(0), TaskKey::Pin(0), 0, 0),
            (TaskKey::Window(5), TaskKey::Window(5), 26, 162)
        ]
    );
}

#[test]
fn a_second_window_of_a_pin_comes_from_the_pins_button() {
    let old = [pin_slot(0, &[4])];
    let new = [pin_slot(0, &[4]), pin_slot(0, &[6])];
    let c = row_change((&old, &along(&[160])), (&new, &along(&[160; 2]))).unwrap();
    assert_eq!(
        c.slides,
        [(TaskKey::Pin(0), TaskKey::Window(4), 0, 0)],
        "renamed by its window once the pin has two"
    );
    assert_eq!(c.added, [TaskKey::Window(6)]);
}

#[test]
fn a_row_that_refits_or_only_reorders_does_not_move() {
    let old = [win(&[1]), win(&[2])];
    let new = [win(&[1]), win(&[2]), win(&[3])];
    assert_eq!(
        row_change((&old, &along(&[160; 2])), (&new, &along(&[100; 3]))),
        None,
        "buttons shrinking to fit snap"
    );
    let swapped = [win(&[2]), win(&[1])];
    assert_eq!(
        row_change((&old, &along(&[160; 2])), (&swapped, &along(&[160; 2]))),
        None,
        "a drag slides its own buttons"
    );
}

#[test]
fn a_group_widening_for_its_stacked_edges_is_no_refit() {
    let old = [win(&[1]), win(&[2])];
    let new = [win(&[1, 3]), win(&[2])];
    let c = row_change((&old, &along(&[22, 22])), (&new, &along(&[25, 22]))).unwrap();
    assert!(c.added.is_empty() && c.removed.is_empty());
    assert_eq!(
        c.slides[1],
        (TaskKey::Window(2), TaskKey::Window(2), 24, 27)
    );
}

#[test]
fn a_button_that_changes_rows_snaps() {
    let old = [win(&[1]), win(&[2]), win(&[3])];
    let new = [win(&[2]), win(&[3])];
    let old_rects = [
        Rect::new(0, 0, 160, 30),
        Rect::new(0, 30, 160, 30),
        Rect::new(162, 30, 160, 30),
    ];
    let new_rects = [Rect::new(0, 0, 160, 30), Rect::new(0, 30, 160, 30)];
    let c = row_change((&old, &old_rects), (&new, &new_rects)).unwrap();
    assert_eq!(c.wrapped, [TaskKey::Window(2)]);
    assert_eq!(c.slides, [(TaskKey::Window(3), TaskKey::Window(3), 162, 0)]);
}

#[test]
fn a_reorder_names_a_pin_by_its_new_place() {
    let order = [2, 0, 1];
    assert_eq!(
        pin_renamed(TaskKey::<u8>::Pin(0), &order),
        Some(TaskKey::Pin(1))
    );
    assert_eq!(
        pin_renamed(TaskKey::<u8>::Pin(2), &order),
        Some(TaskKey::Pin(0))
    );
    assert_eq!(pin_renamed(TaskKey::<u8>::Pin(5), &order), None);
    assert_eq!(
        pin_renamed(TaskKey::Window(7u8), &order),
        Some(TaskKey::Window(7))
    );
    assert_eq!(
        pin_renamed(TaskKey::<u8>::Dialog(3), &order),
        Some(TaskKey::Dialog(3))
    );
}

#[test]
fn a_reorder_keeps_the_lit_floated_and_sliding_pins() {
    let order = [1, 0];
    let mut hot = Some(TaskKey::<u8>::Pin(0));
    let mut float = Some((TaskKey::<u8>::Pin(0), 40));
    let mut slides = vec![(TaskKey::<u8>::Pin(1), 62), (TaskKey::Window(7u8), 9)];
    pins_renamed(&mut hot, &mut float, &mut slides, &order);
    assert_eq!(hot, Some(TaskKey::Pin(1)), "the lit pin is now pin 1");
    assert_eq!(float, Some((TaskKey::Pin(1), 40)), "the float is now pin 1");
    assert_eq!(
        slides,
        [(TaskKey::Pin(0), 62), (TaskKey::Window(7), 9)],
        "the neighbour slides as pin 0, a window keeps its key"
    );

    let mut hot = Some(TaskKey::<u8>::Pin(2));
    let mut float = Some((TaskKey::<u8>::Pin(2), 0));
    let mut slides = vec![(TaskKey::<u8>::Pin(2), 0)];
    pins_renamed(&mut hot, &mut float, &mut slides, &order);
    assert_eq!(
        (hot, float, slides.len()),
        (None, None, 0),
        "a pin gone from the order drops out"
    );
}

#[test]
fn a_dragged_button_floats_where_it_was_grabbed_inside_the_row() {
    let tasks = [
        Rect::new(100, 0, 60, 40),
        Rect::new(162, 0, 60, 40),
        Rect::new(224, 0, 30, 40),
    ];
    assert_eq!(float_x(&tasks, 0..1, 0, 150, 20), Some(130));
    assert_eq!(
        float_x(&tasks, 0..1, 0, 50, 20),
        Some(100),
        "not before the row"
    );
    assert_eq!(
        float_x(&tasks, 0..1, 0, 400, 20),
        Some(194),
        "its right edge stops at the row's end"
    );
    assert_eq!(
        float_x(&tasks, 2..3, 2, 400, 5),
        Some(224),
        "a narrow one too"
    );
    assert_eq!(float_x(&tasks, 3..4, 3, 150, 20), None);
}

#[test]
fn a_pins_buttons_move_as_one_unit() {
    let pins = [Some(0), Some(0), None, Some(1)];
    assert_eq!(row_units(&row_of(&pins, &[])), [0..2, 2..3, 3..4]);
}

#[test]
fn an_unpinned_button_dropped_before_the_pins_anchors_at_0() {
    let pins = [Some(0), Some(1), None];
    let (pin_order, anchors) = reorder_row(&row_of(&pins, &[]), 2, 0).unwrap();
    assert_eq!(pin_order, [0, 1]);
    assert_eq!(anchors, [(2..3, 0)]);
}

#[test]
fn a_pin_dragged_past_an_unpinned_button_reorders_both() {
    let pins = [Some(0), None, Some(1)];
    let (pin_order, anchors) = reorder_row(&row_of(&pins, &[]), 0, 3).unwrap();
    assert_eq!(pin_order, [1, 0], "p1 first, then p0");
    assert_eq!(anchors, [(1..2, 0)], "w now precedes both pins");
}

#[test]
fn a_pin_added_after_a_drag_joins_the_pins() {
    let pins = [Some(0), Some(1), None, None];
    let (pin_order, anchors) = reorder_row(&row_of(&pins, &[]), 2, 1).unwrap();
    assert_eq!(pin_order, [0, 1]);
    assert_eq!(anchors, [(2..3, 1), (3..4, usize::MAX)]);
    let places = [
        Place { anchor: 1, seq: 10 },
        Place {
            anchor: anchors[1].1,
            seq: 11,
        },
    ];
    let slots = merge_row(vec![vec![0], vec![1]], 3, &[None, None], &places, &[]);
    assert_eq!(order(&slots), ["p0", "w0", "p1", "p2", "w1"]);
}

#[test]
fn a_drop_in_place_moves_nothing() {
    let pins = [Some(0), None];
    assert_eq!(reorder_row(&row_of(&pins, &[]), 1, 1), None);
    assert_eq!(reorder_row(&row_of(&pins, &[]), 1, 2), None);
}

#[test]
fn a_task_button_acts_on_release_and_only_an_unpinned_group_on_press() {
    assert_eq!(press_timing(true, false), PressTiming::OnRelease);
    assert_eq!(press_timing(true, true), PressTiming::OnRelease);
    assert_eq!(press_timing(false, false), PressTiming::OnRelease);
    assert_eq!(press_timing(false, true), PressTiming::OnPress);
}

/// A held button is found again by its window or pin after the row is laid out anew.
#[test]
fn a_held_task_button_is_found_again_after_the_row_changes() {
    let buttons = vec![vec![10], vec![20], vec![]];
    let pins = vec![None, None, Some(3)];
    let second = task_key(&keyed(&buttons, &pins, &[]), 1).unwrap();
    let pinned = task_key(&keyed(&buttons, &pins, &[]), 2).unwrap();
    assert_eq!((second, pinned), (TaskKey::Window(20), TaskKey::Pin(3)));
    assert_eq!(
        task_key(&keyed(&buttons, &pins, &[]), 3),
        None,
        "stale index"
    );
    let buttons = vec![vec![20], vec![]];
    let pins = vec![None, Some(3)];
    assert_eq!(find_task(&keyed(&buttons, &pins, &[]), &second), Some(0));
    assert_eq!(find_task(&keyed(&buttons, &pins, &[]), &pinned), Some(1));
    let buttons = vec![vec![20], vec![30, 31]];
    assert_eq!(
        find_task(&keyed(&buttons, &pins, &[]), &pinned),
        Some(1),
        "same slot"
    );
    assert_eq!(
        find_task(&keyed(&buttons, &pins, &[]), &TaskKey::Window(31)),
        Some(1)
    );
    assert_eq!(
        find_task(&keyed(&buttons, &pins, &[]), &TaskKey::Window(10)),
        None,
        "gone"
    );
    // A pinned slot is held by its pin even with windows, so it outlives them.
    assert_eq!(
        task_key(&keyed(&buttons, &pins, &[]), 1),
        Some(TaskKey::Pin(3))
    );
    let buttons = vec![vec![20], vec![]];
    assert_eq!(
        find_task(&keyed(&buttons, &pins, &[]), &pinned),
        Some(1),
        "windows gone"
    );
    let buttons = vec![vec![20], vec![30], vec![31]];
    let pins = vec![None, Some(3), Some(3)];
    assert_eq!(
        task_key(&keyed(&buttons, &pins, &[]), 2),
        Some(TaskKey::Window(31))
    );
}

/// The hot button is keyed like a held one: when its window closes, the neighbour sliding into its
/// place stays dark until the pointer moves.
#[test]
fn a_hot_task_button_that_closes_lights_no_neighbour() {
    let buttons = vec![vec![10], vec![20], vec![30]];
    let pins = vec![None; 3];
    let hot = task_key(&keyed(&buttons, &pins, &[]), 1).unwrap();
    assert_eq!(find_task(&keyed(&buttons, &pins, &[]), &hot), Some(1));
    let buttons = vec![vec![10], vec![30]];
    assert_eq!(find_task(&keyed(&buttons, &pins[..2], &[]), &hot), None);
    let buttons = vec![vec![20], vec![30]];
    assert_eq!(find_task(&keyed(&buttons, &pins[..2], &[]), &hot), Some(0));
}

/// A dialog's button follows the pinned buttons and earlier windows and goes before later ones, as
/// wide as theirs. It never groups, and its room counts when windows decide whether to.
#[test]
fn group_puts_a_new_window_by_its_apps_buttons() {
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let counts = TaskbarCounts {
        tasks: 6,
        ..TaskbarCounts::default()
    };
    let apps = keys(&["notepad", "explorer", "notepad", "", "", "notepad"]);
    let seqs = [0, 2, 1, 3, 4, 5].map(Place::end);
    let row = |mode| {
        let mut l = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
        order(
            &lay_slots(&mut l, &m, &shape, &apps, &seqs, &[], 0, &[], mode, |_| {
                false
            })
            .0,
        )
    };
    assert_eq!(
        row(TaskbarButtons::Group),
        ["w0", "w2", "w5", "w1", "w3", "w4"],
        "the notepads in creation order, then explorer; no app id groups nothing"
    );
    assert_eq!(
        row(TaskbarButtons::Never),
        ["w0", "w2", "w1", "w3", "w4", "w5"],
        "never keeps creation order"
    );
}

#[test]
fn a_dragged_button_or_dropped_launcher_counts_the_units_of_its_own_row_and_the_rows_before() {
    let tasks: Vec<Rect> = [0, 28]
        .into_iter()
        .flat_map(|y| [0, 60, 120].map(|x| Rect::new(x, y, 60, 24)))
        .collect();
    let rows = TaskRows {
        top: 0,
        pitch: 28,
        count: 2,
    };
    let row = row_of(&[None; 6], &[]);
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 0, (100, 5)),
        2,
        "past button 1 in the top row; the second row's buttons under the pointer don't count"
    );
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 0, (10, 30)),
        3,
        "into the second row: after every button of the first"
    );
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 4, (10, 5)),
        0,
        "up into the first row"
    );
    assert_eq!(pin_drop_gap(&tasks, rows, &row, (100, 5)), 2);
    assert_eq!(pin_drop_gap(&tasks, rows, &row, (10, 30)), 3);
}

#[test]
fn a_run_wrapped_across_rows_grabbed_by_its_lower_part_stays_until_its_lead_passes_a_centre() {
    let tasks: Vec<Rect> = [0, 60, 120, 180]
        .map(|x| Rect::new(x, 0, 60, 24))
        .into_iter()
        .chain([0, 60].map(|x| Rect::new(x, 28, 60, 24)))
        .collect();
    let rows = TaskRows {
        top: 0,
        pitch: 28,
        count: 2,
    };
    let run = Some("notepad".to_string());
    let runs = [None, None, run.clone(), run.clone(), run, None];
    let row = row_of(&[None; 6], &runs);
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 4, (10, 30)),
        2,
        "in place"
    );
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 4, (15, 30)),
        2,
        "a few px along its own row part"
    );
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 4, (29, 5)),
        0,
        "up into the first row, the lead short of the first centre"
    );
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 4, (30, 5)),
        1,
        "the lead reaches the first button's centre"
    );
    assert_eq!(
        row_drop_slot(&tasks, rows, &row, 4, (90, 30)),
        4,
        "the lead reaches the lone button's centre in its own row"
    );
}

#[test]
fn a_dragged_unit_passes_a_neighbour_by_its_leading_end() {
    let tasks = [0, 60, 120, 180].map(|x| Rect::new(x, 0, 60, 40));
    let pins = [None; 4];
    let run = Some("notepad".to_string());
    let runs = [run.clone(), run.clone(), run, None];
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &runs), 1, (90, 0)),
        0,
        "in place"
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &runs), 1, (89, 0)),
        0,
        "the lead stays short of the lone button's centre"
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &runs), 1, (150, 0)),
        2,
        "the pointer carried to the run's last button (210) reaches the lone button's centre"
    );
    let tasks = [0, 60, 120, 180].map(|x| Rect::new(x, 0, 60, 40));
    let runs = [None, runs[0].clone(), runs[1].clone(), runs[2].clone()];
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &runs), 3, (150, 0)),
        1,
        "grabbed in its tail, the pointer carried to the run's first button (30) reaches the centre"
    );
    assert_eq!(
        row_drop_slot(&tasks, TaskRows::ONE, &row_of(&pins, &runs), 3, (149, 0)),
        0
    );
}

#[test]
fn a_floated_unit_stays_inside_the_row() {
    let tasks = [0, 60, 120, 180].map(|x| Rect::new(x, 0, 60, 40));
    assert_eq!(
        float_x(&tasks, 1..4, 2, 900, 30),
        Some(120),
        "the run's tail stops at the row's end"
    );
    assert_eq!(
        float_x(&tasks, 1..4, 2, -50, 30),
        Some(60),
        "its head stops at the row's start"
    );
}

#[test]
fn a_dragged_group_run_moves_as_one_unit() {
    let pins = [Some(0), None, None, None];
    let runs = [
        None,
        Some("notepad".into()),
        Some("notepad".into()),
        Some("explorer".into()),
    ];
    assert_eq!(row_units(&row_of(&pins, &runs)), [0..1, 1..3, 3..4]);
    let (_, anchors) = reorder_row(&row_of(&pins, &runs), 2, 3).unwrap();
    assert_eq!(
        anchors,
        [(3..4, usize::MAX), (1..3, usize::MAX)],
        "explorer, then the whole notepad run, after the pin"
    );
}

#[test]
fn a_dialogs_button_goes_in_creation_order() {
    let m = reprisekit::theme::Metrics::default();
    let shape = TaskbarShape::CLASSIC;
    let counts = TaskbarCounts {
        tasks: 4,
        ..TaskbarCounts::default()
    };
    let mode = TaskbarButtons::WhenFull;
    let row = |slots: Vec<Slot>| -> Vec<(Vec<usize>, Option<usize>, Option<u64>)> {
        slots
            .into_iter()
            .map(|s| (s.windows, s.pin, s.dialog))
            .collect()
    };
    let apps = keys(&["foot", "kitty", "xterm"]);
    let seqs = [Place::end(9), Place::end(2), Place::end(6)];
    let pin_of = [Some(0), None, None];
    let dialog = [DialogTask {
        id: 7,
        place: Place::end(4),
    }];
    let mut l = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
    let slots = lay_slots(
        &mut l,
        &m,
        &shape,
        &apps,
        &seqs,
        &pin_of,
        1,
        &dialog,
        mode,
        |_| false,
    )
    .0;
    assert_eq!(
        row(slots),
        [
            (vec![0], Some(0), None),
            (vec![1], None, None),
            (vec![], None, Some(7)),
            (vec![2], None, None),
        ]
    );
    assert_eq!(l.stacks, [1, 1, 1, 1]);
    assert_eq!(l.tasks[2].width, l.tasks[1].width);
    assert!(l.tasks[2].x > l.tasks[1].right());
    let mut l = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
    let last = [DialogTask {
        id: 7,
        place: Place::end(10),
    }];
    let slots = lay_slots(
        &mut l,
        &m,
        &shape,
        &apps,
        &seqs,
        &pin_of,
        1,
        &last,
        mode,
        |_| false,
    )
    .0;
    assert_eq!(slots[3].dialog, Some(7), "made last, it ends the row");

    let gap = shape.labelled.gap;
    let l0 = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
    let n = ((l0.tasks_limit() - l0.tasks_x() + gap) / (GROUP_BELOW + gap)) as usize;
    let same = vec![String::from("foot"); n];
    let seqs: Vec<Place> = (0..n as u64).map(|i| Place::end(i * 2)).collect();
    let mut l = l0.clone();
    let alone = lay_slots(&mut l, &m, &shape, &same, &seqs, &[], 0, &[], mode, |_| {
        false
    })
    .0;
    assert_eq!(alone.len(), n);
    let mut l = l0.clone();
    let between = [DialogTask {
        id: 7,
        place: Place::end(1),
    }];
    let grouped = lay_slots(
        &mut l,
        &m,
        &shape,
        &same,
        &seqs,
        &[],
        0,
        &between,
        mode,
        |_| false,
    )
    .0;
    assert_eq!(grouped.len(), 2);
    assert_eq!(grouped[0].windows, (0..n).collect::<Vec<_>>());
    assert_eq!(grouped[1].dialog, Some(7));
}

/// End Program's button beside its window on a 28 px bar: 160x22 at x 222, three past the window's.
/// While active it is pushed in over the dither, 16 px glyph at (5, 4), bold title from x 25 with an
/// ellipsis inside the button; otherwise raised.
#[test]
fn a_dialogs_button_draws_as_a_task_button() {
    use crate::raster::Canvas;
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, Theme};
    let mut theme = Theme::default();
    theme.metrics.taskbar_height = 28;
    let cs = theme.colors.clone();
    let text = TextRenderer::load(&FontConfig::default());
    let m = &theme.metrics;
    let shape = theme.taskbar_shape();
    let counts = TaskbarCounts {
        tasks: 2,
        ..TaskbarCounts::default()
    };
    let mut l = TaskbarLayout::compute(m, &shape, 800, true, counts, 30);
    let apps = keys(&["hang"]);
    let slots = lay_slots(
        &mut l,
        m,
        &shape,
        &apps,
        &[Place::end(0)],
        &[],
        0,
        &[DialogTask {
            id: 7,
            place: Place::end(1),
        }],
        TaskbarButtons::WhenFull,
        |_| false,
    )
    .0;
    assert_eq!(slots[1].dialog, Some(7));
    assert_eq!(l.tasks[0], Rect::new(59, 4, 160, 22));
    let r = l.tasks[1];
    assert_eq!(r, Rect::new(222, 4, 160, 22));
    let window = || TaskEntry {
        title: "Hang".into(),
        active: false,
        attention: reprisekit::taskbar::Attention::None,
        icon: None,
        glow: None,
        keep: 0,
    };
    let draw = |active: bool| {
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
            tasks: vec![
                window(),
                dialog_entry("End Program - signal-desktop", active, None),
            ],
            tray_icons: vec![],
            meter: None,
            clock: "00:00".into(),
        };
        let mut c = Canvas::new(800, 28);
        reprisekit::look::draw_taskbar(&mut c, &theme, &text, &text, &l, &state);
        c
    };
    let px = |c: &Canvas, x: i32, y: i32| c.get(r.x + x, r.y + y);
    let c = draw(true);
    assert_eq!(
        px(&c, 0, 10),
        cs.button_dk_shadow.argb(),
        "pushed: dark left"
    );
    assert_eq!(px(&c, 1, 10), cs.button_shadow.argb());
    assert_eq!(
        px(&c, 10, 0),
        cs.button_dk_shadow.argb(),
        "pushed: dark top"
    );
    assert_eq!(px(&c, 2, 2), cs.button_hilight.argb(), "the dither");
    assert_eq!(px(&c, 3, 2), cs.button_face.argb());
    assert_eq!(
        px(&c, 5, 4),
        cs.button_dk_shadow.argb(),
        "the glyph's corner"
    );
    assert_eq!(px(&c, 20, 19), cs.button_dk_shadow.argb());
    assert_eq!(px(&c, 21, 12), cs.button_face.argb(), "past the glyph");
    let ink: Vec<i32> = (24..r.width)
        .filter(|&x| (5..18).any(|y| px(&c, x, y) == cs.button_text.argb()))
        .collect();
    reprisekit::pins::fonts();
    assert_eq!(ink.first(), Some(&25), "the title from x 25");
    assert!(ink.last().is_some_and(|&x| x < r.width - 3), "cut inside");
    let c = draw(false);
    assert_eq!(px(&c, 0, 10), cs.button_hilight.argb(), "raised");
    assert_eq!(
        px(&c, 4, 3),
        cs.button_dk_shadow.argb(),
        "the glyph at (4, 3)"
    );
}

/// A held dialog button is found again by its dialog, wherever the row moved it.
#[test]
fn a_held_dialog_button_is_found_by_its_dialog() {
    let buttons = vec![vec![10], vec![]];
    let pins = vec![None, None];
    let dialogs = vec![None, Some(4)];
    let key = task_key(&keyed(&buttons, &pins, &dialogs), 1).unwrap();
    assert_eq!(key, TaskKey::Dialog(4));
    assert_eq!(
        task_key(&keyed(&buttons, &pins, &dialogs), 0),
        Some(TaskKey::Window(10))
    );
    let buttons = vec![vec![10], vec![20], vec![]];
    let dialogs = vec![None, None, Some(4)];
    assert_eq!(find_task(&keyed(&buttons, &[], &dialogs), &key), Some(2));
    assert_eq!(
        find_task(&keyed(&buttons, &[], &[None, None]), &key),
        None,
        "closed"
    );
}

#[test]
fn with_pins_any_task_button_drags_once_moved() {
    assert!(press_drags(true, false, true));
    assert!(!press_drags(true, false, false), "not moved yet");
    assert!(press_drags(true, true, false), "a drag stays one");
    assert!(!press_drags(false, false, true), "no drag without pins");
}

#[test]
fn jump_lists_follow_what_the_button_stands_for() {
    use std::path::PathBuf;
    let labels = |items: &[MenuItem]| -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                MenuItem::Entry { label, .. } => label.clone(),
                MenuItem::Heading(t) => format!("[{t}]"),
                MenuItem::Separator => "-".into(),
            })
            .collect()
    };
    let recent = [PathBuf::from("/h/b.txt"), PathBuf::from("/h/a.txt")];
    let titles = |n: usize| (1..=n).map(|k| format!("w{k}")).collect::<Vec<_>>();
    let task = |name: &str| reprisefs::apps::DesktopAction {
        id: name.into(),
        name: name.into(),
        icon: None,
        exec_line: String::new(),
    };
    let tasks = [task("New Window"), task("New Tab")];
    let sections = jump_sections(&recent, 0, &tasks);
    let (items, rows) = jump_list(&sections, "Terminal", true, true, &titles(3), 1);
    assert_eq!(
        labels(&items),
        [
            "[Recent]",
            "b.txt",
            "a.txt",
            "[Tasks]",
            "New Window",
            "New Tab",
            "-",
            "w1",
            "w2",
            "w3",
            "-",
            "Terminal",
            "Unpin this program from taskbar",
            "Close all windows"
        ]
    );
    assert_eq!(
        rows[..7],
        [
            None,
            Some(JumpRow::Recent(recent[0].clone())),
            Some(JumpRow::Recent(recent[1].clone())),
            None,
            Some(JumpRow::Task(0)),
            Some(JumpRow::Task(1)),
            None,
        ]
    );
    assert_eq!(
        rows[7..],
        [
            Some(JumpRow::Window(0)),
            Some(JumpRow::Window(1)),
            Some(JumpRow::Window(2)),
            None,
            Some(JumpRow::Launch),
            Some(JumpRow::Unpin),
            Some(JumpRow::Close)
        ]
    );
    let none = jump_sections(&[], 0, &[]);
    let (items, _) = jump_list(&none[..], "Terminal", true, true, &[], 1);
    assert_eq!(
        labels(&items),
        ["Terminal", "Unpin this program from taskbar"],
        "no sections, no headings"
    );
    let (items, _) = jump_list(
        &jump_sections(&[], 0, &tasks),
        "Terminal",
        true,
        true,
        &[],
        1,
    );
    assert_eq!(
        labels(&items)[..4],
        ["[Tasks]", "New Window", "New Tab", "-"]
    );
    let (items, rows) = jump_list(&none[..], "Terminal", true, true, &[], 4);
    assert_eq!(
        labels(&items),
        ["Terminal", "Unpin this program from taskbar"]
    );
    assert_eq!(rows, [Some(JumpRow::Launch), Some(JumpRow::Unpin)]);
    let (items, rows) = jump_list(
        &jump_sections(&recent, 1, &[]),
        "Terminal",
        true,
        true,
        &[],
        1,
    );
    assert_eq!(
        labels(&items)[..5],
        ["[Pinned]", "b.txt", "[Recent]", "a.txt", "-"],
        "the pinned files head the list under their own heading"
    );
    assert_eq!(rows[1], Some(JumpRow::Recent(recent[0].clone())));
    let (items, rows) = jump_list(&none[..], "Editor", false, true, &titles(1), 1);
    assert_eq!(
        labels(&items),
        ["Editor", "Pin this program to taskbar", "Close window"]
    );
    assert_eq!(rows[1], Some(JumpRow::Pin));
    assert!(matches!(items[1], MenuItem::Entry { enabled: true, .. }));
    let (items, _) = jump_list(&none[..], "Editor", false, false, &titles(1), 1);
    assert!(matches!(items[1], MenuItem::Entry { enabled: false, .. }));
    let (items, rows) = jump_list(&none[..], "Editor", false, true, &titles(2), 4);
    assert_eq!(
        labels(&items)[4..],
        [
            "Pin this program to taskbar",
            "Move to desktop",
            "Close all windows"
        ]
    );
    assert_eq!(rows[5], Some(JumpRow::MoveToMenu));
    assert!(matches!(items[5], MenuItem::Entry { submenu: true, .. }));
}

#[test]
fn a_group_title_keeps_its_window_count_whole() {
    assert_eq!(group_title("Explorer", 4), ("Explorer (4)".to_string(), 4));
}

#[test]
fn a_window_list_moves_the_group_only_with_several_desktops() {
    use WindowListRow::*;
    let titles = ["a", "b"].map(String::from);
    let (items, rows) = window_list(&titles, 4, false);
    assert_eq!(
        rows,
        [
            Some(Window(0)),
            Some(Window(1)),
            None,
            Some(Minimize),
            Some(MoveToMenu),
            Some(Close)
        ]
    );
    assert!(
        matches!(&items[4], MenuItem::Entry { submenu: true, label, .. } if label == "Move to Desktop")
    );
    let (_, rows) = window_list(&titles, 1, false);
    assert_eq!(rows[3..], [Some(Minimize), Some(Close)]);
}

#[test]
fn a_group_click_brings_up_the_latest_window_then_steps_through() {
    let group = [10, 20, 30];
    let recency = [30, 10, 20, 99];
    assert_eq!(group_click_pick(&group, &recency, Some(99)), Some(20));
    assert_eq!(group_click_pick(&group, &recency, None), Some(20));
    assert_eq!(group_click_pick(&group, &recency, Some(20)), Some(30));
    assert_eq!(group_click_pick(&group, &recency, Some(30)), Some(10));
    assert_eq!(group_click_pick(&group, &[], None), Some(10));
    assert_eq!(group_click_pick::<i32>(&[], &recency, None), None);
}

#[test]
fn group_name_reads_the_desktop_entry_name_else_the_last_dotted_segment() {
    let index = [reprisefs::apps::AppEntry {
        plain_name: None,
        name: "Explorer".into(),
        exec_line: "reprise-explorer".into(),
        terminal: false,
        id: "reprise-explorer.desktop".parse().unwrap(),
        icon: None,
        startup_wm_class: Some("reprise.explorer".into()),
        categories: Vec::new(),
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    }];
    assert_eq!(group_name(&index, "reprise.explorer"), "Explorer");
    assert_eq!(group_name(&index, "org.gnome.Nautilus"), "Nautilus");
    assert_eq!(group_name(&index, "Alacritty"), "Alacritty");
    assert_eq!(group_name(&index, ""), "Window");
}

#[test]
fn move_button_lands_in_the_slot_and_ignores_no_ops() {
    let mut v = vec!['a', 'b', 'c', 'd'];
    assert!(!move_button(&mut v, 1, 1));
    assert!(!move_button(&mut v, 1, 2));
    assert!(move_button(&mut v, 0, 3));
    assert_eq!(v, ['b', 'c', 'a', 'd']);
    assert!(move_button(&mut v, 3, 0));
    assert_eq!(v, ['d', 'b', 'c', 'a']);
    assert!(!move_button(&mut v, 9, 0));
    assert!(!move_button(&mut v, 0, 9));
}

#[test]
fn a_launcher_dropped_on_the_row_pins_at_the_gap_nearest_the_pointer() {
    let tasks = [
        Rect::new(0, 0, 60, 40),
        Rect::new(62, 0, 60, 40),
        Rect::new(124, 0, 60, 40),
        Rect::new(186, 0, 60, 40),
    ];
    let pins = [Some(0), Some(0), Some(1), None];
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (10, 0)),
        0
    );
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (60, 0)),
        0,
        "pin 0 spans 0..122"
    );
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (61, 0)),
        1
    );
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (153, 0)),
        1
    );
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (154, 0)),
        2
    );
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (215, 0)),
        2
    );
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (216, 0)),
        3
    );
    assert_eq!(
        pin_drop_gap(&tasks, TaskRows::ONE, &row_of(&pins, &[]), (400, 0)),
        3,
        "past the row"
    );
    assert_eq!(
        pin_drop_gap(&tasks[..3], TaskRows::ONE, &row_of(&pins, &[]), (400, 0)),
        2,
        "a button the row left out takes no gap"
    );
}

#[test]
fn a_pin_dropped_between_pins_takes_the_quick_launch_slot_between_them() {
    let pins = [Some(0), Some(0), Some(1), None];
    assert_eq!(
        insert_pins(&row_of(&pins, &[]), 0, 1),
        (0, vec![(3..4, usize::MAX)])
    );
    assert_eq!(
        insert_pins(&row_of(&pins, &[]), 1, 1),
        (1, vec![(3..4, usize::MAX)])
    );
    assert_eq!(
        insert_pins(&row_of(&pins, &[]), 2, 2),
        (2, vec![(3..4, usize::MAX)])
    );
}

#[test]
fn a_pin_dropped_on_an_unpinned_button_takes_its_place() {
    let place = |anchor| Place { anchor, seq: 1 };
    let row = |pins: &[Option<usize>], gap| {
        let (at, anchors) = insert_pins(&row_of(pins, &[]), gap, 1);
        let anchor = anchors[0].1;
        let slots = merge_row(vec![vec![0]], 3, &[None], &[place(anchor)], &[]);
        (at, order(&slots))
    };
    assert_eq!(
        row(&[Some(0), Some(1), None], 2),
        (2, vec!["p0".into(), "p1".into(), "p2".into(), "w0".into()]),
        "before the window"
    );
    assert_eq!(
        row(&[Some(0), Some(1), None], 3),
        (2, vec!["p0".into(), "p1".into(), "w0".into(), "p2".into()]),
        "past the window"
    );
    assert_eq!(
        row(&[Some(0), None, Some(1)], 1),
        (1, vec!["p0".into(), "p1".into(), "w0".into(), "p2".into()]),
        "the new pin 1 before the window"
    );
    assert_eq!(
        row(&[Some(0), None, Some(1)], 2),
        (1, vec!["p0".into(), "w0".into(), "p1".into(), "p2".into()]),
        "the new pin 1 after the window"
    );
}

#[test]
fn a_window_goes_on_the_screen_holding_its_centre() {
    let screens = [Rect::new(0, 0, 1280, 800), Rect::new(1280, 0, 1024, 768)];
    assert_eq!(screen_of(&screens, Rect::new(100, 100, 400, 300)), Some(0));
    assert_eq!(screen_of(&screens, Rect::new(1400, 100, 400, 300)), Some(1));
    assert_eq!(
        screen_of(&screens, Rect::new(1000, 100, 500, 300)),
        Some(0),
        "centre x 1250 is left of the seam"
    );
    assert_eq!(
        screen_of(&screens, Rect::new(1100, 100, 400, 300)),
        Some(1),
        "centre x 1300 is right of the seam"
    );
}

#[test]
fn a_window_centred_off_every_screen_goes_on_the_nearest() {
    let screens = [Rect::new(0, 0, 1280, 800), Rect::new(1280, 0, 1024, 768)];
    assert_eq!(screen_of(&screens, Rect::new(1500, 700, 200, 200)), Some(1));
    assert_eq!(screen_of(&screens, Rect::new(-500, 300, 400, 300)), Some(0));
    assert_eq!(
        screen_of(&screens, Rect::new(1300, 750, 200, 100)),
        Some(1),
        "33 px under the shorter screen, 121 px beside the taller"
    );
    assert_eq!(
        screen_of(
            &[Rect::new(0, 0, 0, 0), Rect::new(0, 0, 1024, 768)],
            Rect::new(0, 0, 10, 10)
        ),
        Some(1),
        "a screen out of the layout takes no button"
    );
    assert_eq!(screen_of(&[], Rect::new(0, 0, 10, 10)), None);
}

#[test]
fn a_bottom_bar_groups_below_a_width_grown_with_the_text() {
    for (pct, least) in [(100, 62), (150, 96)] {
        let theme = reprisekit::theme::Theme::default().with_text_size(pct);
        let (m, shape) = (theme.metrics.clone(), theme.taskbar_shape());
        assert_eq!(group_below(&shape), least, "{pct}% text");
        let counts = TaskbarCounts {
            tasks: 1,
            ..TaskbarCounts::default()
        };
        let l0 = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
        let gap = shape.labelled.gap;
        let fit = ((l0.tasks_limit() - l0.tasks_x() + gap) / (least + gap)) as usize;
        for (n, grouped) in [(fit, false), (fit + 1, true)] {
            let apps = keys(&vec!["foot"; n]);
            let mut l = l0.clone();
            let plan = lay_buttons(&mut l, &m, &shape, &apps, TaskbarButtons::WhenFull);
            assert_eq!(plan.len() == 1, grouped, "{pct}% text, {n} windows");
        }
    }
}
