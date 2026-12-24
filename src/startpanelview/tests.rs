use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use reprisefs::apps::{AppEntry, one_per_name};
use reprisefs::places::UserDirs;
use reprisekit::startpanel::{Key, Mode, ProgramRow, TreeRow, layout};
use reprisekit::taskbar::{Edge, StartMenuDock};
use reprisekit::textedit::EditKey;
use smithay::utils::{Point, Rectangle};

use crate::barplace::BarPlacement;
use crate::dialogview::DialogKey;
use crate::keys;
use crate::raster::Canvas;
use crate::search::Found;

use super::draw::{Drawn, RasterKey, Rasters, panel_origin, panel_pane, panel_room, takes_pointer};
use super::input::{key_of, see_more_argv, spot_app};
use super::lists::{
    app_icon, frequent_rows, jump_file, jump_task, refill_tree, replace_tree, tree_rows,
};
use super::menus::shutdown_options_at;
use super::picture::{UserPictures, decode_picture, picture_at, picture_paths, read_pictures};
use super::search::{ResultKind, panel_matches, result_groups};
use super::*;

#[test]
fn a_blink_back_to_the_canvas_before_compares_only_the_box_they_differ_in() {
    let (on, off) = (Rc::new(Canvas::new(8, 4)), Rc::new(Canvas::new(8, 4)));
    let caret = Rectangle::new((3, 1).into(), (1, 2).into());
    let drawn = Drawn {
        canvas: off.clone(),
        mode: Mode::Home,
        picture: None,
        before: Some((on.clone(), caret)),
    };
    assert_eq!(drawn.differs_within(&on), Some(caret));
    assert_eq!(drawn.differs_within(&Rc::new(Canvas::new(8, 4))), None);
    assert_eq!(drawn.differs_within(&off), None);
}

fn press(sym: u32, mods: u32) -> DialogKey {
    DialogKey {
        syms: vec![sym],
        mods,
        edit: Some(EditKey::Insert("x".into())),
    }
}

fn app(name: &str, category: &str) -> AppEntry {
    AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: name.into(),
        terminal: false,
        id: format!("{name}.desktop").parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: vec![category.into()],
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    }
}

#[test]
fn a_tree_refill_gives_only_app_rows_their_icons() {
    let mut rows = vec![
        TreeRow::Folder {
            name: "Games".into(),
            open: true,
            icon: None,
        },
        TreeRow::App {
            name: "Chess".into(),
            icon: None,
            depth: 1,
        },
    ];
    refill_tree(&mut rows, &[None, Some(3)], |i| {
        Some(Canvas::new(i as _, 1))
    });
    let widths: Vec<Option<usize>> = (rows.iter())
        .map(|r| match r {
            TreeRow::Folder { icon, .. } | TreeRow::App { icon, .. } => {
                icon.as_ref().map(|c| c.width as usize)
            }
        })
        .collect();
    assert_eq!(widths, [None, Some(3)]);
}

#[test]
fn a_program_icon_file_is_never_read_on_the_loop() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let file = "/srv/icons/chess.png";
    let mut chess = app("Chess", "Game");
    chess.icon = Some(file.into());
    let mut icons = IconCache::new(IconTheme::load("none", &[]));
    assert_eq!(app_icon(&mut icons, &chess, 16), None);
    assert_eq!(icons.take_wanted(), [(file.to_string(), 16)]);
}

#[test]
fn a_caret_blink_reuses_the_canvas_drawn_for_that_phase_until_the_panel_changes() {
    let key = |caret: bool, model: &StartPanel| RasterKey {
        model: model.clone(),
        pressed: None,
        caret,
        preedit: None,
        target: reprisekit::raster::Target::plain(1),
    };
    let model = StartPanel::new();
    let (on, off) = (Rc::new(Canvas::new(2, 2)), Rc::new(Canvas::new(2, 2)));
    let mut r = Rasters::default();
    r.keep(key(true, &model), on.clone(), None);
    r.keep(key(false, &model), off.clone(), None);
    let found = |r: &Rasters, k: &RasterKey| r.find(k).map(|(c, _)| c);
    assert!(found(&r, &key(true, &model)).is_some_and(|c| Rc::ptr_eq(&c, &on)));
    assert!(found(&r, &key(false, &model)).is_some_and(|c| Rc::ptr_eq(&c, &off)));
    let mut typed = model.clone();
    typed.paste("a");
    assert!(
        found(&r, &key(true, &typed)).is_none(),
        "a changed panel draws again"
    );
    let pressed = RasterKey {
        pressed: Some(Spot::Search),
        ..key(true, &model)
    };
    assert!(found(&r, &pressed).is_none(), "a press draws again");
    r.keep(key(true, &typed), on.clone(), None);
    assert!(
        found(&r, &key(true, &model)).is_none(),
        "two canvases are kept"
    );
    assert!(found(&r, &key(false, &model)).is_some());
}

#[test]
fn the_frequent_list_tops_up_with_the_starters_not_shown() {
    assert_eq!(
        frequent_rows(vec![7], &[1, 7, 2, 3], &[2], 10),
        (vec![7, 1, 3], 1)
    );
    let full: Vec<usize> = (10..20).collect();
    assert_eq!(
        frequent_rows(full.clone(), &[1], &[], 10),
        (full, 10),
        "ten rows are full"
    );
    assert_eq!(
        frequent_rows(vec![7], &[1, 3], &[], 2),
        (vec![7, 1], 1),
        "the count caps the starters"
    );
    assert_eq!(frequent_rows(Vec::new(), &[1, 3], &[], 0), (Vec::new(), 0));
}

#[test]
fn a_starter_row_offers_no_remove_from_this_list() {
    let programs = [5, 7, 1, 3];
    let at = |s| {
        spot_app(
            s,
            &programs,
            (1, 1),
            &[None, Some(9)],
            (&[4], &[ResultKind::Programs]),
        )
    };
    assert_eq!(at(Spot::Program(0)), Some((5, false)), "pinned");
    assert_eq!(at(Spot::Program(1)), Some((7, true)), "launched");
    assert_eq!(at(Spot::Program(2)), Some((1, false)), "starter");
    assert_eq!(at(Spot::Program(3)), Some((3, false)), "starter");
}

#[test]
fn only_programs_tree_apps_and_program_results_get_a_program_menu() {
    let kinds = [ResultKind::Calc, ResultKind::Programs, ResultKind::Found(0)];
    let at = |s| spot_app(s, &[5], (0, 1), &[None, Some(9)], (&[4], &kinds));
    assert_eq!(at(Spot::Tree(1)), Some((9, false)));
    assert_eq!(at(Spot::Tree(0)), None, "a folder");
    assert_eq!(at(Spot::Result(1, 0)), Some((4, false)));
    assert_eq!(at(Spot::Result(0, 0)), None, "the answer");
    assert_eq!(at(Spot::Result(2, 0)), None, "a file result");
    assert_eq!(at(Spot::Place(0)), None);
    assert_eq!(at(Spot::Program(1)), None, "past the rows");
    let files = [ResultKind::Found(0)];
    let no_programs = spot_app(Spot::Result(0, 0), &[], (0, 0), &[], (&[], &files));
    assert_eq!(no_programs, None, "group 0 is found files");
}

#[test]
fn search_groups_the_answer_programs_settings_then_each_found_section_with_counts() {
    let dirs = UserDirs::default();
    let documents = dirs.dir("DOCUMENTS", "Documents").expect("a home folder");
    let notes = [
        Found::Path(documents.join("notes.txt")),
        Found::Path(documents.join("Letters/notes.txt")),
        Found::Path("/srv/notes.txt".into()),
    ];
    let minutes = [Found::Path("/home/u/minutes.pdf".into())];
    let sum = [Found::Result(reprisebus::searchprovider::Meta {
        id: "1".into(),
        name: "14".into(),
        description: "2 + 3 * 4".into(),
        gicon: None,
        clipboard_text: None,
    })];
    let found = [("Files", &[][..]), ("Contents", &minutes[..])];
    let (groups, kinds) = result_groups(
        Some("= 14"),
        &["Notepad".into()],
        &[
            ("Advanced".into(), "low disk space".into()),
            ("Mouse".into(), String::new()),
        ],
        false,
        [
            ("Files", &notes[..]),
            ("Contents", &minutes[..]),
            ("Calculator", &sum[..]),
        ]
        .into_iter(),
        &dirs,
    );
    let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Calculator",
            "Programs (1)",
            "Settings (2)",
            "Files (3)",
            "Contents (1)",
            "Calculator (1)"
        ]
    );
    assert_eq!(
        kinds,
        [
            ResultKind::Calc,
            ResultKind::Programs,
            ResultKind::Settings,
            ResultKind::Found(0),
            ResultKind::Found(1),
            ResultKind::Found(2)
        ]
    );
    assert_eq!(groups[0].rows[0].name, "= 14");
    assert_eq!(
        groups[5].rows[0].name, "14",
        "a program's result by its name"
    );
    assert_eq!(
        groups[5].rows[0].detail, "2 + 3 * 4",
        "with its description"
    );
    let files: Vec<(&str, &str)> = (groups[3].rows.iter())
        .map(|r| (r.name.as_str(), r.detail.as_str()))
        .collect();
    assert_eq!(
        files,
        [
            ("notes.txt", "Documents"),
            (
                "notes.txt",
                &documents.join("Letters").display().to_string()
            ),
            ("notes.txt", "/srv")
        ],
        "same-named files say their folders"
    );
    assert_eq!(groups[4].rows[0].name, "minutes.pdf");
    let settings: Vec<(&str, &str)> = (groups[2].rows.iter())
        .map(|r| (r.name.as_str(), r.detail.as_str()))
        .collect();
    assert_eq!(
        settings,
        [("Advanced", "low disk space"), ("Mouse", "")],
        "a setting says the keyword it was found by"
    );
    let (groups, kinds) = result_groups(None, &[], &[], false, found.into_iter(), &dirs);
    assert_eq!(
        (groups.len(), kinds),
        (1, vec![ResultKind::Found(1)]),
        "an empty section shows no group and keeps the next one's number"
    );
    let (groups, kinds) = result_groups(
        None,
        &[],
        &[("Mouse".into(), String::new())],
        false,
        std::iter::empty(),
        &dirs,
    );
    assert_eq!((groups.len(), kinds), (1, vec![ResultKind::Settings]));
    assert!(
        result_groups(None, &[], &[], false, std::iter::empty(), &dirs)
            .0
            .is_empty()
    );
}

#[test]
fn a_group_shows_at_most_eight_rows_and_counts_them() {
    let names: Vec<String> = (0..12).map(|i| format!("App {i}")).collect();
    let (groups, _) = result_groups(
        None,
        &names,
        &[],
        false,
        std::iter::empty(),
        &UserDirs::default(),
    );
    assert_eq!(groups[0].title, "Programs (8)");
    assert_eq!(groups[0].rows.len(), 8);
}

#[test]
fn the_tree_lists_folders_with_their_apps_under_them() {
    let apps = [
        app("Paint", "Graphics"),
        app("Calculator", "Utility"),
        app("Gimp", "Graphics"),
    ];
    let (rows, map) = tree_rows(&reprisefs::apps::group(&apps));
    let names: Vec<&str> = rows
        .iter()
        .map(|r| match r {
            TreeRow::Folder { name, .. } | TreeRow::App { name, .. } => name.as_str(),
        })
        .collect();
    assert_eq!(
        names,
        ["Accessories", "Calculator", "Graphics", "Paint", "Gimp"]
    );
    assert_eq!(map, [None, Some(1), None, Some(0), Some(2)]);
    assert!(
        rows.iter()
            .all(|r| !matches!(r, TreeRow::Folder { open: true, .. }))
    );
}

#[test]
fn two_entries_of_one_name_both_list_in_the_tree_with_their_ids_and_in_search() {
    let mut apps = vec![
        app("Paint", "Graphics"),
        app("Notepad", "Utility"),
        app("Paint", "Utility"),
        app("Notes", "Utility"),
    ];
    apps[0].id = "z-paint.desktop".parse().unwrap();
    apps[2].id = "a-paint.desktop".parse().unwrap();
    apps[3].shown = false;
    let kept = one_per_name(&apps);
    assert_eq!(kept, [false, true, true, false]);
    let (rows, map) = tree_rows(&reprisefs::apps::group(&apps));
    let names: Vec<&str> = (rows.iter())
        .map(|r| match r {
            TreeRow::Folder { name, .. } | TreeRow::App { name, .. } => name.as_str(),
        })
        .collect();
    assert_eq!(
        names,
        [
            "Accessories",
            "Notepad",
            "Paint (a-paint)",
            "Graphics",
            "Paint (z-paint)"
        ]
    );
    assert_eq!(map, [None, Some(1), Some(2), None, Some(0)]);
    let mut found = panel_matches("pa", &apps, &HashMap::new(), 8);
    found.sort_unstable();
    assert_eq!(found, [0, 2]);
}

#[test]
fn the_program_search_lists_names_with_a_word_starting_with_the_text() {
    let apps = [
        app("Network Connections", "Utility"),
        app("Notepad", "Utility"),
        app("Print Editor", "Utility"),
        app("Sticky Notes", "Utility"),
    ];
    assert_eq!(panel_matches("no", &apps, &HashMap::new(), 8), [1, 3]);
    assert_eq!(
        panel_matches("no", &apps, &HashMap::new(), 1),
        [1],
        "capped"
    );
}

#[test]
fn the_program_search_finds_a_translated_name_by_its_plain_name_too() {
    let mut apps = [app("Rechner", "Utility"), app("Notepad", "Utility")];
    apps[0].plain_name = Some("Calculator".into());
    assert_eq!(panel_matches("calc", &apps, &HashMap::new(), 8), [0]);
    assert_eq!(panel_matches("rech", &apps, &HashMap::new(), 8), [0]);
}

fn entry_file(keywords: &[&str]) -> reprisefs::apps::EntryFile {
    reprisefs::apps::EntryFile {
        path: "/x.desktop".into(),
        subtitle: None,
        comment: String::new(),
        keywords: keywords.iter().map(|k| k.to_string()).collect(),
        generic_names: Vec::new(),
        linked: false,
        covers: false,
    }
}

#[test]
fn the_program_search_finds_a_keyword_or_the_desktop_file_id_after_the_names() {
    let mut apps = [
        app("Calculator", "Utility"),
        app("Calculator", "Utility"),
        app("Notepad", "Utility"),
        app("Arithmetic Drill", "Utility"),
    ];
    apps[0].id = "org.gnome.Calculator.desktop".parse().unwrap();
    apps[1].id = "reprise-calc.desktop".parse().unwrap();
    let files = HashMap::from([
        (apps[0].id.clone(), entry_file(&["math", "arithmetic"])),
        (apps[1].id.clone(), entry_file(&[])),
    ]);
    assert_eq!(panel_matches("arith", &apps, &files, 8), [3, 0]);
    assert_eq!(panel_matches("gnome", &apps, &files, 8), [0]);
    assert_eq!(panel_matches("calc", &apps, &files, 8), [1, 0]);
    assert_eq!(panel_matches("math", &apps, &files, 8), [0]);
    apps[0].shown = false;
    assert!(panel_matches("gnome", &apps, &files, 8).is_empty());
}

#[test]
fn a_short_query_or_an_id_prefix_finds_no_program_by_its_id() {
    let mut apps = [
        app("Calculator", "Utility"),
        app("Calculator", "Utility"),
        app("Jotter", "Utility"),
        app("Tracker", "Utility"),
        app("Interpreter", "Utility"),
    ];
    apps[0].id = "org.gnome.Calculator.desktop".parse().unwrap();
    apps[1].id = "reprise-calc.desktop".parse().unwrap();
    apps[2].id = "com.example.Notes.desktop".parse().unwrap();
    apps[3].id = "io.github.someone.Tasks.desktop".parse().unwrap();
    apps[4].id = "python3.12.desktop".parse().unwrap();
    let files = HashMap::new();
    let queries = [
        "o", "or", "org", "co", "com", "re", "rep", "reprise", "io", "git", "github",
    ];
    for query in queries.into_iter().chain(["someone"]) {
        assert!(
            panel_matches(query, &apps, &files, 8).is_empty(),
            "{query:?} finds nothing"
        );
    }
    assert_eq!(panel_matches("no", &apps, &files, 8), Vec::<usize>::new());
    assert_eq!(panel_matches("notes", &apps, &files, 8), [2]);
    assert_eq!(panel_matches("example", &apps, &files, 8), [2]);
    assert_eq!(panel_matches("tasks", &apps, &files, 8), [3]);
    assert_eq!(panel_matches("python", &apps, &files, 8), [4]);
}

#[test]
fn a_rebuilt_tree_drops_the_scroll_and_the_lit_row() {
    let apps: Vec<AppEntry> = (0..30)
        .map(|k| app(&format!("App {k}"), "Utility"))
        .collect();
    let (rows, _) = tree_rows(&reprisefs::apps::group(&apps));
    let mut p = StartPanel::new();
    replace_tree(&mut p, rows.clone());
    p.set_mode(Mode::Programs);
    p.toggle_folder(0);
    p.scroll_tree(5);
    p.key(Key::Up);
    p.key(Key::Up);
    assert!(matches!(p.lit(), Some(Spot::Tree(_))), "{:?}", p.lit());
    assert!(p.tree_top > 0);
    replace_tree(&mut p, rows);
    assert_eq!((p.tree_top, p.lit()), (0, None));
    assert_eq!(p.mode(), Mode::Programs);
}

fn bar_on(screen: Rect, edge: Edge) -> (BarPlacement, Rect) {
    let p = crate::barplace::place(screen, edge, 40);
    (p, crate::barplace::usable(screen, &p))
}

#[test]
fn panel_origin_follows_the_dock() {
    let screen = Rect::new(0, 0, 1920, 1080);
    let (bottom, area) = bar_on(screen, Edge::Bottom);
    let h = layout::layout(&StartPanel::new()).panel.height;
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &bottom,
            (0, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        ),
        (0, 1040 - h)
    );
    let mut p = StartPanel::new();
    let row = ProgramRow {
        detail: None,
        name: "Notepad".into(),
        icon: None,
        jump: false,
        new_pin: false,
    };
    p.pinned = vec![row.clone()];
    p.frequent = vec![row];
    let tall = layout::layout(&p).panel.height;
    assert_eq!(tall, h + 4);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &bottom,
            (0, 0),
            area,
            (layout::W, tall),
            layout::OVERHANG
        )
        .1,
        1040 - h - 4
    );
    assert_eq!(
        panel_origin(
            StartMenuDock::Into(4),
            &bottom,
            (0, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .1,
        1044 - h
    );
    let (top, area) = bar_on(screen, Edge::Top);
    for height in [h, tall] {
        let y = panel_origin(
            StartMenuDock::OnTop,
            &top,
            (0, 0),
            area,
            (layout::W, height),
            layout::OVERHANG,
        )
        .1;
        assert_eq!(y, 40, "a {height} px panel hangs from the bar");
        assert_eq!(y - layout::OVERHANG, 14, "the picture is on the screen");
    }
    assert_eq!(
        panel_origin(
            StartMenuDock::Into(4),
            &top,
            (0, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .1,
        36,
        "a dock into the bar reaches up into it"
    );
    let thin = crate::barplace::place(screen, Edge::Top, 20);
    let thin_area = crate::barplace::usable(screen, &thin);
    let y = panel_origin(
        StartMenuDock::OnTop,
        &thin,
        (0, 0),
        thin_area,
        (layout::W, h),
        layout::OVERHANG,
    )
    .1;
    assert_eq!((y, y - layout::OVERHANG), (26, 0));
}

/// On a 768-line screen a panel as tall as its room stands whole by every bar, its picture
/// on the screen.
#[test]
fn a_panel_of_its_room_stands_whole_with_its_picture_on_the_screen() {
    let screen = Rect::new(0, 0, 1024, 768);
    for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
        let (p, area) = bar_on(screen, edge);
        let start = (p.shown.x, p.shown.y);
        for dock in [StartMenuDock::OnTop, StartMenuDock::Into(4)] {
            let h = panel_room(dock, &p, area, layout::OVERHANG);
            let (_, y) = panel_origin(dock, &p, start, area, (layout::W, h), layout::OVERHANG);
            assert!(
                y - layout::OVERHANG >= 0,
                "{edge:?} {dock:?}: picture at {y}"
            );
            assert!(y + h <= screen.bottom(), "{edge:?} {dock:?}");
        }
    }
    let (bottom, area) = bar_on(screen, Edge::Bottom);
    assert_eq!(
        panel_room(StartMenuDock::OnTop, &bottom, area, layout::OVERHANG),
        728 - layout::OVERHANG
    );
    let (top, area) = bar_on(screen, Edge::Top);
    assert_eq!(
        panel_room(StartMenuDock::OnTop, &top, area, layout::OVERHANG),
        768 - 40
    );
}

#[test]
fn a_hidden_bars_panel_stands_on_its_reveal_line() {
    let screen = Rect::new(0, 0, 1920, 1080);
    let h = layout::layout(&StartPanel::new()).panel.height;
    let at = |edge, dock| {
        let p = crate::barplace::place_hiding(screen, edge, 40, Some(1.0));
        let area = crate::barplace::usable(screen, &p);
        panel_origin(dock, &p, (0, 0), area, (layout::W, h), layout::OVERHANG).1
    };
    for dock in [StartMenuDock::Into(4), StartMenuDock::OnTop] {
        assert_eq!(
            at(Edge::Bottom, dock) + h,
            1078,
            "{dock:?}: over a bottom bar the panel's foot is the line's top"
        );
        let y = at(Edge::Top, dock);
        assert_eq!(
            (y, y - layout::OVERHANG),
            (26, 0),
            "{dock:?}: under a top bar the panel hangs off the line, its picture's top the output's"
        );
    }
    let shown = crate::barplace::place_hiding(screen, Edge::Bottom, 40, Some(0.0));
    let area = crate::barplace::usable(screen, &shown);
    assert_eq!(
        panel_origin(
            StartMenuDock::Into(4),
            &shown,
            (0, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .1,
        1044 - h
    );
}

#[test]
fn the_panel_stays_inside_the_usable_area() {
    let screen = Rect::new(1920, 0, 1280, 1024);
    let h = layout::layout(&StartPanel::new()).panel.height;
    for edge in [Edge::Bottom, Edge::Top] {
        let (p, area) = bar_on(screen, edge);
        assert_eq!(
            panel_origin(
                StartMenuDock::OnTop,
                &p,
                (3150, 0),
                area,
                (layout::JUMP_W, h),
                layout::OVERHANG
            )
            .0,
            1920 + 1280 - layout::JUMP_W,
            "{edge:?}"
        );
        let (x, y) = panel_origin(
            StartMenuDock::OnTop,
            &p,
            (1900, 0),
            area,
            (layout::W, h),
            layout::OVERHANG,
        );
        assert_eq!(x, 1920, "{edge:?}");
        assert!(
            y >= area.y && y + h <= area.bottom(),
            "{edge:?}: {y} in {area:?}"
        );
    }
}

#[test]
fn a_jump_rows_tip_is_its_files_path_and_the_rows_past_the_files_are_tasks() {
    let jumps = vec![
        (Vec::new(), 0),
        (
            vec![
                PathBuf::from("/home/u/Docs/notes.txt"),
                PathBuf::from("/srv/share/plan.odt"),
            ],
            1,
        ),
    ];
    let tip = |mode, k| jump_file(&jumps, mode, k);
    let notes = Path::new("/home/u/Docs/notes.txt");
    assert_eq!(tip(Mode::Jump(1), 0), Some(notes));
    assert_eq!(
        tip(Mode::Jump(1), 1),
        Some(Path::new("/srv/share/plan.odt"))
    );
    assert_eq!(tip(Mode::Jump(1), 2), None, "past the rows");
    assert_eq!(tip(Mode::Jump(0), 0), None);
    assert_eq!(tip(Mode::Programs, 0), None, "no jump list shown");
    assert_eq!(
        jump_task(&jumps, Mode::Jump(1), 2),
        Some(0),
        "the rows past the files"
    );
    assert_eq!(jump_task(&jumps, Mode::Jump(1), 1), None);
    assert_eq!(jump_task(&jumps, Mode::Jump(0), 0), Some(0));
    assert_eq!(jump_task(&jumps, Mode::Search, 3), None);
}

#[test]
fn a_short_area_keeps_the_panels_bottom_inside() {
    let h = layout::layout(&StartPanel::new()).panel.height;
    let at = |screen: Rect, edge| {
        let (p, area) = bar_on(screen, edge);
        panel_origin(
            StartMenuDock::OnTop,
            &p,
            (0, 0),
            area,
            (layout::W, h),
            layout::OVERHANG,
        )
        .1
    };
    // 493 tall over a 40 px bottom bar: the panel ends on the area's bottom
    // and the picture rises 9 px past its top.
    let y = at(Rect::new(0, 0, 1920, 533), Edge::Bottom);
    assert_eq!(y + h, 493, "the panel's bottom is the area's");
    assert_eq!(y - layout::OVERHANG, -9, "the picture rises past the top");
    // 470 tall under a 40 px top bar: the panel rises 6 px over the bar.
    let y = at(Rect::new(0, 0, 1920, 510), Edge::Top);
    assert_eq!((y, y + h), (34, 510));
    assert_eq!(at(Rect::new(0, 0, 1920, 340), Edge::Bottom), 0);
    assert_eq!(at(Rect::new(0, 0, 1920, 340), Edge::Top), 0);
    let screen = Rect::new(0, 0, 1920, 1080);
    let (bottom, _) = bar_on(screen, Edge::Bottom);
    let above = Rect::new(0, 0, 1920, 1000);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &bottom,
            (0, 0),
            above,
            (layout::W, h),
            layout::OVERHANG
        )
        .1,
        1000 - h
    );
    let (top, _) = bar_on(screen, Edge::Top);
    let below = Rect::new(0, 80, 1920, 1000);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &top,
            (0, 0),
            below,
            (layout::W, h),
            layout::OVERHANG
        )
        .1,
        80
    );
}

#[test]
fn the_shutdown_options_open_on_the_screen_side_of_the_bar() {
    let usable = Rect::new(0, 40, 1920, 1040);
    let arrow = Rect::new(339, 474, 22, 22);
    let size = (120, 130);
    assert_eq!(
        shutdown_options_at(Edge::Bottom, arrow, size, usable),
        (361, 496 - 130),
        "over a bottom bar: level with the arrow's foot"
    );
    assert_eq!(
        shutdown_options_at(Edge::Top, arrow, size, usable),
        (361, 474),
        "under a top bar: level with the arrow's top"
    );
    let low = Rect::new(339, 1000, 22, 22);
    assert_eq!(
        shutdown_options_at(Edge::Top, low, size, usable),
        (361, 1022 - 130)
    );
    for edge in [Edge::Left, Edge::Right] {
        assert_eq!(
            shutdown_options_at(edge, arrow, size, usable),
            (361, 474),
            "{edge:?}: Start tops a side bar, so they drop as under a top bar"
        );
    }
}

#[test]
fn the_walking_keys_win_over_the_fields_edit_key() {
    assert_eq!(key_of(&press(keys::KEY_Return, 0)), Some(Key::Enter));
    assert_eq!(key_of(&press(keys::KEY_Escape, 0)), Some(Key::Escape));
    assert_eq!(key_of(&press(keys::KEY_KP_Up, 0)), Some(Key::Up));
    assert_eq!(key_of(&press(keys::KEY_Left, 0)), Some(Key::Left));
    assert_eq!(
        key_of(&press(keys::KEY_Right, keys::MOD_MOD2)),
        Some(Key::Right),
        "Num Lock makes no chord"
    );
    assert_eq!(key_of(&press(keys::KEY_Tab, 0)), Some(Key::Tab));
    assert_eq!(key_of(&press(keys::KEY_Menu, 0)), Some(Key::Menu));
    assert_eq!(
        key_of(&press(keys::KEY_F10, keys::MOD_SHIFT)),
        Some(Key::Menu)
    );
    assert_eq!(
        key_of(&press(keys::KEY_x, 0)),
        Some(Key::Char(EditKey::Insert("x".into())))
    );
}

#[test]
fn a_chorded_caret_key_edits_the_field_and_shift_tab_does_nothing() {
    let shift_left = DialogKey {
        syms: vec![keys::KEY_Left],
        mods: keys::MOD_SHIFT,
        edit: Some(EditKey::Left {
            select: true,
            word: false,
        }),
    };
    assert_eq!(
        key_of(&shift_left),
        Some(Key::Char(EditKey::Left {
            select: true,
            word: false
        }))
    );
    assert_eq!(
        key_of(&press(keys::KEY_ISO_Left_Tab, keys::MOD_SHIFT)),
        None
    );
    let shift = DialogKey {
        syms: vec![keys::KEY_Shift_L],
        mods: keys::MOD_SHIFT,
        edit: None,
    };
    assert_eq!(key_of(&shift), None, "a modifier alone does nothing");
}

#[test]
fn the_user_picture_is_looked_for_in_face_then_accounts_service() {
    assert_eq!(
        picture_paths(Some(Path::new("/home/jan")), "jan"),
        [
            PathBuf::from("/home/jan/.face"),
            PathBuf::from("/var/lib/AccountsService/icons/jan")
        ]
    );
    assert_eq!(
        picture_paths(None, "../x"),
        Vec::<PathBuf>::new(),
        "a user name is never a path"
    );
}

#[test]
fn the_user_picture_is_the_first_path_that_decodes_at_each_size() {
    let dir = std::env::temp_dir().join(format!("reprise-face-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut c = Canvas::new(8, 8);
    c.fill_rect(Rect::new(0, 0, 8, 8), crate::theme::Color::rgb(0, 128, 255));
    std::fs::write(dir.join("face.png"), reprisekit::raster::to_png(&c)).unwrap();
    std::fs::write(dir.join("broken"), "not a png").unwrap();
    let paths = [dir.join("gone"), dir.join("broken"), dir.join("face.png")];
    let found = read_pictures(&paths, &[48, 96]);
    let sizes: Vec<_> = (found.iter())
        .map(|(px, c)| (*px, c.as_ref().map(|c| (c.width, c.height))))
        .collect();
    assert_eq!(sizes, [(48, Some((48, 48))), (96, Some((96, 96)))]);
    assert_eq!(read_pictures(&paths[..2], &[48]), [(48, None)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_user_picture_at_a_size_is_the_whole_picture_resampled_to_it() {
    use reprisekit::icontheme::{png_to_canvas, png_to_canvas_resampled};
    let cases = [
        (300, 200, 48, 48),
        (300, 200, 256, 256),
        (37, 300, 48, 48),
        (37, 300, 256, 256),
        (600, 400, 48, 48),
        (600, 400, 96, 96),
        (400, 120, 100, 100),
    ];
    for (w, h, out_w, out_h) in cases {
        let mut c = Canvas::new(w, h);
        c.fill_rect(
            Rect::new(0, 0, w as i32, h as i32),
            crate::theme::Color::rgb(0, 128, 255),
        );
        c.fill_rect(
            Rect::new(0, 0, w as i32 / 3, h as i32 * 2 / 3),
            crate::theme::Color::rgb(250, 20, 0),
        );
        let png = reprisekit::raster::to_png(&c);
        let at = format!("{w}x{h} at {out_w}x{out_h}");
        let got = picture_at(&png, out_w, out_h).unwrap();
        let whole = png_to_canvas(&png, 4096)
            .unwrap()
            .resample_box(out_w, out_h);
        assert_eq!((got.width, got.height), (out_w, out_h), "{at}");
        assert!(got.pixels == whole.pixels, "{at} equals the whole decode");
        let rows = png_to_canvas_resampled(&png, 4096, |_, _| (out_w, out_h)).unwrap();
        assert_eq!(
            (rows.width, rows.height) == (out_w, out_h),
            out_w <= w && out_h <= h,
            "{at} takes the row decode exactly when both sides shrink"
        );
    }
}

/// `side` x `side` grey `v` as an Adam7-interlaced PNG, its passes unfiltered in stored blocks.
fn interlaced_grey_png(side: u32, v: u8) -> Vec<u8> {
    const ADAM7: [(usize, u32, usize, u32); 7] = [
        (8, 0, 8, 0),
        (8, 4, 8, 0),
        (4, 0, 8, 4),
        (4, 2, 4, 0),
        (2, 0, 4, 2),
        (2, 1, 2, 0),
        (1, 0, 2, 1),
    ];
    let mut raw = Vec::new();
    for (step_x, off_x, step_y, off_y) in ADAM7 {
        let cols = (off_x..side).step_by(step_x).count();
        for _ in (off_y..side).step_by(step_y).filter(|_| cols > 0) {
            raw.push(0);
            raw.extend(std::iter::repeat_n(v, cols));
        }
    }
    let mut z = vec![0x78, 0x01];
    let blocks = raw.chunks(0xffff).count();
    for (i, block) in raw.chunks(0xffff).enumerate() {
        let len = block.len() as u16;
        z.push(u8::from(i + 1 == blocks));
        z.extend(len.to_le_bytes());
        z.extend((!len).to_le_bytes());
        z.extend(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend((b << 16 | a).to_be_bytes());
    let crc = |bytes: &[u8]| {
        let mut c = 0xffff_ffffu32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    };
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        let body: Vec<u8> = kind.iter().chain(data).copied().collect();
        png.extend((data.len() as u32).to_be_bytes());
        png.extend(&body);
        png.extend(crc(&body).to_be_bytes());
    };
    let ihdr: Vec<u8> = (side.to_be_bytes().into_iter())
        .chain(side.to_be_bytes())
        .chain([8, 0, 0, 0, 1])
        .collect();
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    png
}

#[test]
fn an_interlaced_user_picture_over_1024_px_a_side_still_decodes() {
    let png = interlaced_grey_png(1500, 90);
    let got = picture_at(&png, 48, 48).unwrap();
    assert_eq!((got.width, got.height), (48, 48));
    assert_eq!(got.get(20, 30), 0xFF5A_5A5A, "the picture's grey");
}

#[test]
fn one_user_picture_read_runs_at_a_time_and_opens_show_the_last_read() {
    let t0 = Instant::now();
    let mut p = UserPictures::default();
    assert_eq!(p.at(48), None, "nothing read yet");
    let (a, sizes) = p.start(vec![96, 48, 96], t0).unwrap();
    assert_eq!(sizes, [48, 96]);
    assert_eq!(p.start(vec![48], t0), None, "a read is under way");
    assert!(p.land(a, vec![(48, Some(Canvas::new(48, 48))), (96, None)]));
    assert_eq!(p.at(48).map(|c| c.map(|c| c.width)), Some(Some(48)));
    assert_eq!(p.at(96), Some(None), "read, no picture");
    let (b, _) = p.start(vec![48], t0).unwrap();
    assert!(p.land(b, vec![(48, None)]));
    assert_eq!(p.at(48), Some(None), "the picture was removed");
    assert_eq!(p.at(96), Some(None));
}

#[test]
fn a_size_not_read_yet_shows_the_largest_picture_read_resampled() {
    let mut big = Canvas::new(96, 96);
    big.pixels.fill(0xFF20_4060);
    let mut p = UserPictures::default();
    assert_eq!(p.shown(48), None, "nothing read: avatar-default");
    let (a, _) = p.start(vec![48, 96], Instant::now()).unwrap();
    assert!(p.land(a, vec![(48, Some(Canvas::new(48, 48))), (96, Some(big))]));
    let shown = p.shown(144).expect("the 96 px picture resampled to 144");
    assert_eq!((shown.width, shown.height), (144, 144));
    assert!(shown.pixels.iter().all(|&px| px == 0xFF20_4060));
    let (b, _) = p.start(vec![48], Instant::now()).unwrap();
    assert!(p.land(b, vec![(48, None)]));
    assert_eq!(
        p.shown(48),
        None,
        "a read that found no picture shows avatar-default"
    );
}

#[test]
fn a_user_picture_read_stuck_on_a_dead_home_lets_a_later_open_read_again() {
    let stuck = crate::fsjobs::STUCK;
    let t0 = Instant::now();
    let mut p = UserPictures::default();
    let (held, _) = p.start(vec![48], t0).unwrap();
    assert_eq!(
        p.start(vec![48], t0 + stuck / 2),
        None,
        "the held read is young"
    );
    let (b, _) = (p.start(vec![48], t0 + stuck))
        .expect("an open after the held read turned stuck reads again");
    assert!(p.land(b, vec![(48, Some(Canvas::new(48, 48)))]));
    assert!(
        !p.land(held, vec![(48, None)]),
        "the held read landing late is stale"
    );
    assert_eq!(p.at(48).map(|c| c.map(|c| c.width)), Some(Some(48)));
}

#[test]
fn the_pointer_takes_the_panel_and_the_picture_only() {
    let l = layout::layout(&StartPanel::new());
    let t = takes_pointer(&l);
    let at = |x: i32, y: i32| Point::from(((x - l.canvas.x) as f64, (y - l.canvas.y) as f64));
    assert!(t(at(0, 0)));
    assert!(t(at(l.panel.width - 1, l.panel.height - 1)));
    let pic = l.picture.expect("Home shows the picture");
    assert!(t(at(pic.x + 1, pic.y + 1)), "the picture over the top edge");
    assert!(!t(at(1, -1)), "above the panel beside the picture");
    assert!(!t(at(pic.right(), -1)), "right of the picture");
}

#[test]
fn the_buffer_is_the_panel_and_the_picture_above_it() {
    let l = layout::layout(&StartPanel::new());
    let pic = l.picture.expect("Home shows the picture");
    assert_eq!(l.canvas, l.panel.union(&pic));
    assert_eq!((l.canvas.x, l.canvas.y), (0, pic.y), "the buffer's offset");
    assert_eq!(l.canvas.bottom(), l.panel.bottom());
}

fn panels() -> Vec<StartPanel> {
    let row = |jump| ProgramRow {
        detail: None,
        name: "Notepad".into(),
        icon: None,
        jump,
        new_pin: false,
    };
    let home = StartPanel::new();
    let mut both = StartPanel::new();
    both.pinned = vec![row(true)];
    both.frequent = vec![row(false)];
    let mut search = both.clone();
    search.set_mode(Mode::Search);
    let mut jump = both.clone();
    jump.set_mode(Mode::Jump(0));
    vec![home, both, search, jump]
}

#[test]
fn the_glass_lies_under_every_pixel_the_panel_draws_and_no_other() {
    use reprisekit::glass::{Material, Settings};
    let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
    let text = reprisekit::interfaces::start_panel_text(&theme);
    for p in panels() {
        let l = layout::layout(&p);
        let mut c = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
        reprisekit::interfaces::draw_start_panel(
            &mut c,
            &theme,
            &Settings::default(),
            &text,
            &p,
            &l,
            None,
            true,
        );
        let pane = panel_pane(&l);
        assert_eq!(
            pane.holes,
            [l.pane],
            "{:?}: the white pane is clear",
            p.mode()
        );
        let shapes = crate::glass::drawn_shapes(&pane, Material::Frosted, 1.0);
        let alpha = |x: i32, y: i32| c.get(x - l.canvas.x, y - l.canvas.y) >> 24;
        let r = l.panel;
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let glass = shapes.iter().any(|(s, _)| s.contains(x, y));
                assert_eq!(
                    glass,
                    alpha(x, y) > 0,
                    "{:?} {}x{}: glass at ({x}, {y})",
                    p.mode(),
                    r.width,
                    r.height
                );
            }
        }
        let h = l.pane;
        let corner = |x: i32, y: i32| {
            (x < h.x + 5 || x >= h.right() - 5) && (y < h.y + 5 || y >= h.bottom() - 5)
        };
        for y in h.y..h.bottom() {
            for x in h.x..h.right() {
                if !corner(x, y) {
                    assert_eq!(alpha(x, y), 255, "{:?}: pane at ({x}, {y})", p.mode());
                }
            }
        }
    }
}

#[test]
fn the_panels_glass_rounds_its_top_corners_above_scale_1_as_its_chrome_does() {
    use reprisekit::glass::Material;
    let l = layout::layout(&StartPanel::new());
    let pane = panel_pane(&l);
    for scale in [1.5, 2.0] {
        assert_eq!(
            crate::glass::drawn_shapes(&pane, Material::Frosted, scale),
            vec![(l.panel, [6.0, 6.0, 0.0, 0.0])],
            "at {scale}"
        );
    }
    assert!(crate::glass::drawn_shapes(&pane, Material::Frosted, 1.0).len() > 1);
}

#[test]
fn beside_a_side_bar_the_panel_hangs_level_with_start_its_picture_on_the_screen() {
    let screen = Rect::new(0, 0, 1920, 1080);
    let h = layout::layout(&StartPanel::new()).panel.height;
    let (left, area) = bar_on(screen, Edge::Left);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &left,
            (3, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        ),
        (40, layout::OVERHANG),
        "on the bar's right edge, the picture's top the output's"
    );
    assert_eq!(
        panel_origin(
            StartMenuDock::Into(4),
            &left,
            (3, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .0,
        36
    );
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &left,
            (3, 1000),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .1,
        1080 - h,
        "kept above the output's foot"
    );
    let (right, area) = bar_on(screen, Edge::Right);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &right,
            (1883, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .0,
        1880 - layout::W,
        "its right edge on the bar's left edge"
    );
    let narrow = Rect::new(1920, 0, 400, 1080);
    let (right, area) = bar_on(narrow, Edge::Right);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &right,
            (2283, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .0,
        1920,
        "a right bar's panel stops at the output's left edge"
    );
    let (left, area) = bar_on(narrow, Edge::Left);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &left,
            (1923, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .0,
        1920,
        "a left bar's panel stops at the output's left edge"
    );
    let wide = Rect::new(0, 0, 440, 1080);
    let (left, area) = bar_on(wide, Edge::Left);
    assert_eq!(
        panel_origin(
            StartMenuDock::OnTop,
            &left,
            (3, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .0,
        440 - layout::W,
        "a left bar's panel stops at the output's right edge"
    );
    let hidden = crate::barplace::place_hiding(screen, Edge::Left, 40, Some(1.0));
    let area = crate::barplace::usable(screen, &hidden);
    assert_eq!(
        panel_origin(
            StartMenuDock::Into(4),
            &hidden,
            (3, 0),
            area,
            (layout::W, h),
            layout::OVERHANG
        )
        .0,
        2,
        "a hidden bar's panel stands on its reveal line"
    );
}

#[test]
fn opening_and_closing_start_redraws_only_its_own_bar() {
    let mut config = crate::config::Config::default();
    config.startmenu_style = crate::config::StartMenuStyle::Glass;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let (own, other) = (h.state.bars[0].tree, h.state.bars[1].tree);
    let draws = |h: &crate::harness::Harness| {
        (
            h.state.bar(own).unwrap().draws,
            h.state.bar(other).unwrap().draws,
        )
    };
    let (own_before, other_before) = draws(&h);
    h.state.toggle_start(own);
    assert!(h.state.start_panel.is_some());
    assert!(h.state.bar(own).unwrap().start_pressed);
    h.state.toggle_start(own);
    assert!(h.state.start_panel.is_none());
    assert!(!h.state.bar(own).unwrap().start_pressed);
    let (own_after, other_after) = draws(&h);
    assert_eq!(
        own_after - own_before,
        2,
        "Start's bar is drawn on open and on close"
    );
    assert_eq!(
        other_after, other_before,
        "the other output's bar is not drawn"
    );
}

#[test]
fn opening_and_closing_start_redraws_only_starts_part_of_the_bar() {
    for interface in ["classic", "glass"] {
        let toml = format!("[appearance]\ninterface = \"{interface}\"\n");
        let mut config = crate::config::Config::parse(&toml).unwrap();
        config.startmenu_style = crate::config::StartMenuStyle::Glass;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        for open in [true, false] {
            h.state.bar_mut(bar).unwrap().drawn_parts.clear();
            h.state.toggle_start(bar);
            assert_eq!(h.state.start_panel.is_some(), open);
            let b = h.state.bar(bar).unwrap();
            let d = b.drawn.as_ref().unwrap();
            let part = b.drawn_parts.last().copied().flatten();
            let start = d.layout.start_orb(true).unwrap_or(d.layout.start);
            assert!(
                part.is_some_and(|r| r.x <= start.x && r.right() < d.layout.width / 4),
                "{interface} open {open}: Start's part, not {part:?}"
            );
            assert_eq!(d.state.start_pressed, open);
            let theme = h.state.config.theme.scaled(d.target.scale());
            let mut want = Canvas::new(d.layout.width as u32, d.layout.height as u32);
            let s = &h.state;
            reprisekit::look::draw_taskbar(
                &mut want,
                &theme,
                s.text.for_output(theme.scale),
                s.start_text.for_output(theme.scale),
                &d.layout,
                &d.state,
            );
            assert!(
                b.picture(&h.state.scene).expect("its picture").pixels == want.pixels,
                "{interface} open {open}: the bar as a full draw gives it"
            );
        }
    }
}

#[test]
fn opening_and_closing_start_asks_only_its_output_for_frames() {
    let mut config = crate::config::Config::default();
    config.startmenu_style = crate::config::StartMenuStyle::Glass;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let own = h.state.bars[0].tree;
    for open in [true, false] {
        crate::backend::take_asks();
        h.state.toggle_start(own);
        assert_eq!(h.state.start_panel.is_some(), open);
        let asked = crate::backend::take_asks();
        assert!(!asked.is_empty(), "open {open}: Start asks for a frame");
        assert!(
            asked.iter().all(|(o, _)| o == "TEST-1"),
            "open {open}: only TEST-1, Start's output: {asked:?}"
        );
    }
}

#[test]
fn the_uninstall_row_opens_the_list_of_programs() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![app("Notepad", "Utility")];
    let pick = crate::search::Picked::Setting(crate::search::Setting::Uninstall);
    crate::spawn::record();
    h.state.run_search_pick(pick, "uninstall");
    assert_eq!(crate::spawn::recorded(), ["reprise-updates"]);
}

#[test]
fn the_blue_menu_hangs_all_programs_off_its_row_and_drops_it_on_another_row() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![app("Notepad", "Utility"), app("Paint", "Graphics")];
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let v = h.state.start_panel.as_ref().expect("the menu opened");
    assert_eq!(v.model.shape, reprisekit::startpanel::Shape::Blue);
    assert!(v.model.places.iter().any(|p| p.label == "Computer"));
    let lay = layout::layout(&v.model);
    assert_eq!(lay.canvas, lay.panel, "no picture stands above the panel");
    h.state.start_panel_click(Spot::AllPrograms);
    assert_eq!(h.state.start_flyout(), Some(Spot::AllPrograms));
    let row = h.state.start_spot_rect(Spot::AllPrograms).unwrap();
    let m = &h.state.menus[0];
    assert_eq!(
        (m.x, m.y + m.layout.height),
        (row.right(), row.bottom()),
        "beside the row, level with its bottom"
    );
    h.state.start_panel_pointer(Some(Spot::AllPrograms));
    assert_eq!(h.state.menus.len(), 1, "back on its row it stays");
    h.state.start_panel_pointer(Some(Spot::Place(0)));
    assert!(h.state.menus.is_empty(), "another row closes it");
    assert!(h.state.start_panel.is_some(), "the menu stays open");
}

#[test]
fn in_blue_a_click_on_a_folder_the_hover_opened_keeps_it_open() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![app("Notepad", "Utility"), app("Paint", "Graphics")];
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let row = h.state.start_spot_rect(Spot::AllPrograms).unwrap();
    let (x, y) = (
        f64::from(row.x + row.width / 2),
        f64::from(row.y + row.height / 2),
    );
    h.pointer_to(x, y);
    h.until("the hover opens All Programs", |s| !s.menus.is_empty());
    // The All Programs row reopens its menu on a press; this half guards that path.
    h.click(x, y);
    assert_eq!(h.state.start_flyout(), Some(Spot::AllPrograms));
    assert_eq!(h.state.menus.len(), 1, "All Programs stays open");

    let m = &h.state.menus[0];
    let r = m.layout.rows[0];
    let (x, y) = (
        f64::from(m.x + r.x + r.width / 2),
        f64::from(m.y + r.y + r.height / 2),
    );
    h.pointer_to(x, y);
    h.until("the hover opens the folder", |s| s.menus.len() == 2);
    h.click(x, y);
    assert_eq!(h.state.menus.len(), 2, "the folder stays open");
    assert_eq!(h.state.menus[1].parent_row, Some(0));
}

#[test]
fn a_reader_hears_the_all_programs_cascade_and_the_classic_start_menu_by_name() {
    use reprisekit::access::{ROOT, accesskit::Role};
    let config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![app("Notepad", "Utility"), app("Paint", "Graphics")];
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    h.state.start_panel_click(Spot::AllPrograms);
    let tree = h.state.menus_access().expect("All Programs is open");
    assert_eq!(tree.get(ROOT).unwrap().label(), Some("All Programs"));
    assert!(tree.find(Role::Menu, "All Programs").is_some());
    assert_eq!(tree.unnamed(), Vec::<String>::new());

    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    assert!(h.state.start_panel.is_none(), "Classic opens a menu stack");
    let tree = h.state.menus_access().expect("the Start menu is open");
    assert_eq!(tree.get(ROOT).unwrap().label(), Some("Start Menu"));

    let xbel = crate::harness::scratch().join("reader-names-none.xbel");
    let h = recent_items_open(&xbel);
    let tree = h.state.menus_access().expect("Recent Items is open");
    assert_eq!(tree.get(ROOT).unwrap().label(), Some("Recent Items"));

    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    h.state.toggle_start(h.state.bars[0].tree);
    h.state.open_shutdown_options();
    let tree = h
        .state
        .menus_access()
        .expect("the Shut down options are open");
    assert_eq!(tree.get(ROOT).unwrap().label(), Some("Shut down options"));
}

#[test]
fn blue_start_shows_the_stock_picture_its_lock_gives_a_user_without_one() {
    use reprisekit::art::userpic::{ALL, draw};
    let config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let px = PICTURE as u32;
    let shown = |h: &crate::harness::Harness| {
        (h.state.start_panel.as_ref()).and_then(|p| p.model.user_picture.clone())
    };
    let stock = crate::lock::stock_pictures().of(&crate::lock::current_user());
    let stock = draw(ALL[stock], px);
    assert!(shown(&h) == Some(stock.clone()), "the user's stock picture");
    h.state.refill_start_icons(1, false);
    assert!(shown(&h) == Some(stock), "a refill of the icons keeps it");
}

#[test]
fn the_blue_menus_menus_and_their_folders_wear_its_look_and_other_menus_keep_the_theme() {
    use crate::menuview::Skin;
    let config = crate::config::Config::parse(
        "startmenu_style = \"blue\"\n[appearance]\ninterface = \"classic\"\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![app("Notepad", "Utility"), app("Paint", "Graphics")];
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    h.state.start_panel_click(Spot::AllPrograms);
    let m = &h.state.menus[0];
    assert_eq!(m.skin, Skin::BlueStart, "All Programs");
    assert_eq!(m.layout.rows[0].x, 6, "its rows start past the strip");
    assert!(
        reprisekit::controls::menu::shadow_reach(&h.state.menu_theme(Skin::BlueStart, 1)) > 0,
        "it casts its own shadow"
    );
    h.state.set_menu_hover(0, Some(0));
    h.state.menu_key(crate::keys::KEY_Right);
    let sub = h.state.menus.get(1).expect("the folder opened");
    assert_eq!(sub.skin, Skin::BlueStart, "a folder opens in the same look");
    assert_eq!(sub.layout.rows[0].x, 6);
    h.state.close_menu();
    h.state.close_start_panel();
    h.state.open_taskbar_menu((10, 760), None);
    assert_eq!(
        h.state.menus[0].skin,
        Skin::Theme,
        "the taskbar's menu keeps the theme"
    );
}

#[test]
fn a_picture_whose_decoder_panics_is_no_picture() {
    let r = decode_picture(b"\x89PNG", |_| panic!("a decoder bug"));
    assert_eq!(r.err().as_deref(), Some("the decoder panicked"));
    let ok = decode_picture(b"", |_| Ok(Canvas::new(1, 1)));
    assert!(ok.is_ok());
}

#[test]
fn the_remote_sides_shutdown_options_list_disconnect_first() {
    use std::os::unix::net::UnixStream;
    let mut config = crate::config::Config::default();
    config.startmenu_style = crate::config::StartMenuStyle::Glass;
    let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode_with(config);
    let (ours, mut theirs) = UnixStream::pair().unwrap();
    crate::loginlink::install(&mut h.state, crate::loginlink::LoginLink::from_stream(ours));
    let remote = crate::virtualout::remote_outputs(&h.state)[0].clone();
    let bar = (h.state.bars.iter().find(|b| b.output == remote))
        .expect("the remote screen has a bar")
        .tree;
    h.from(crate::inputproto::InputSource::Remote, |s| {
        s.toggle_start(bar)
    });
    assert!(h.state.start_panel.is_some());
    h.state.open_shutdown_options();
    let rows = match &h.state.menus.last().expect("the options opened").kind {
        crate::menuview::MenuKind::StartPanel { rows } => rows.clone(),
        _ => panic!("the Shut down options"),
    };
    assert_eq!(rows[0], Some(crate::startmenu::StartRow::Disconnect));
    assert!(rows.contains(&Some(crate::startmenu::StartRow::LogOff)));
    assert!(!rows.contains(&Some(crate::startmenu::StartRow::SwitchUser)));
    h.from(crate::inputproto::InputSource::Remote, |s| {
        s.start_row(crate::startmenu::StartRow::SwitchUser)
    });
    theirs.set_nonblocking(true).unwrap();
    let mut heard = Vec::new();
    let _ = std::io::Read::read_to_end(&mut theirs, &mut heard);
    let hello = repriselogin::frame::encode(&repriselogin::session::SessionRequest::Hello {
        interface: repriselogin::Interface::Classic,
    })
    .unwrap();
    assert_eq!(heard, *hello, "only the link's Hello reached the daemon");
    h.from(crate::inputproto::InputSource::Remote, |s| {
        s.start_row(crate::startmenu::StartRow::Disconnect)
    });
    assert_eq!(
        h.state.ended_clients,
        [crate::console::ClientsEnd::Disconnect]
    );
}

#[test]
fn pinned_programs_of_a_shared_name_show_their_makers_together_and_alone() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut apps = vec![
        app("Image Viewer", "Graphics"),
        app("Image Viewer", "Graphics"),
    ];
    apps[0].id = "reprise-imageviewer.desktop".parse().unwrap();
    apps[1].id = "org.gnome.Loupe.desktop".parse().unwrap();
    h.state.app_index = apps;
    h.state.launches.pin(&h.state.app_index[1].id);
    h.state.launches.pin(&h.state.app_index[0].id);
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let names = |h: &crate::harness::Harness| -> Vec<String> {
        let m = &h.state.start_panel.as_ref().expect("the menu opened").model;
        m.pinned.iter().map(|r| r.name.clone()).collect()
    };
    assert_eq!(
        names(&h),
        ["Image Viewer (GNOME)", "Image Viewer (Reprise)"]
    );
    let own = h.state.app_index[0].id.clone();
    h.state.launches.unpin(&own);
    h.state.list_start_programs();
    assert_eq!(names(&h), ["Image Viewer (GNOME)"], "alone in the list");
}

#[test]
fn a_program_menu_acts_on_its_program_after_a_rescan_moves_it() {
    let mut h = crate::harness::Harness::new();
    h.state.app_index = vec![app("Zoom", "Network")];
    let (_, rows) = h.state.program_menu_of(0, false).expect("a program menu");
    h.state.app_index = vec![app("Audacity", "Audio"), app("Zoom", "Network")];
    h.state.launcher_index_changed();
    h.state.start_panel_index_changed();
    crate::spawn::record();
    h.state.start_row(rows[0].clone().expect("Open"));
    assert_eq!(crate::spawn::recorded(), ["Zoom"], "Open starts Zoom");
    h.state.app_index.remove(1);
    let pin =
        (rows.iter().flatten()).find(|r| matches!(r, crate::startmenu::StartRow::PinStart(_)));
    h.state.start_row(pin.expect("Pin to Start Menu").clone());
    assert!(
        !h.state.launches.is_pinned(&"Zoom.desktop".parse().unwrap()),
        "a program gone since the menu opened is left alone"
    );
    assert!(
        !h.state
            .launches
            .is_pinned(&"Audacity.desktop".parse().unwrap())
    );
}

#[test]
fn the_panels_fade_in_steps_on_its_outputs_frames_over_its_time() {
    let mut config = crate::config::Config::default();
    config.startmenu_style = crate::config::StartMenuStyle::Glass;
    config.effects.menu_animation = crate::config::MenuAnimation::Fade;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h.pointer_to(512.0, 400.0);
    h.state.toggle_start_from_keys();
    let v = h
        .state
        .start_panel
        .as_ref()
        .expect("the Start panel is open");
    let (tree, opened) = (v.tree, v.opened);
    let ms = std::time::Duration::from_millis(h.state.config.theme.metrics.menu_fade_ms as u64);
    crate::animclock::step(&mut h.state, opened + ms / 2);
    let half = h.state.scene.opacity(tree).unwrap();
    assert!((half - 0.5).abs() < 1e-3, "half way, half shown: {half}");
    crate::animclock::assert_steps_until(
        &mut h.state,
        crate::animclock::Anim::StartPanel,
        &["TEST-1"],
        opened + ms / 2,
        opened + ms,
    );
    assert_eq!(
        h.state.scene.opacity(tree),
        Some(1.0),
        "shown whole at its end"
    );
}

/// At 200% text the Blue menu asks for its program icons at the text size it stands at: the full
/// size on a screen tall enough, the stepped-down size its fit picks on a short one.
#[test]
fn the_blue_menus_icons_load_at_the_text_size_it_fits_at() {
    use reprisekit::startpanel::PROGRAM_ICON;
    let file = "/srv/icons/chess.png";
    for (height, full) in [(1200, true), (560, false)] {
        let config = crate::config::Config::parse(
            "[appearance]\ninterface = \"blue\"\n[accessibility]\ntext_size = 200\n",
        )
        .unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1920, height);
        let mut chess = app("Chess", "Game");
        chess.icon = Some(file.into());
        h.state.app_index = vec![chess];
        h.state.launches.pin(&h.state.app_index[0].id);
        h.state.icons.take_wanted();
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        let m = &h.state.start_panel.as_ref().expect("the menu opened").model;
        assert_eq!(m.pinned.len(), 1);
        assert_eq!(
            m.text == h.state.config.theme.text,
            full,
            "{height} px: {:?}",
            m.text
        );
        let px = m.icon_px(PROGRAM_ICON, 1);
        let asked: Vec<i32> = (h.state.icons.take_wanted().into_iter())
            .filter(|(name, _)| name == file)
            .map(|(_, px)| px)
            .collect();
        assert_eq!(asked.last(), Some(&px), "{height} px: asked {asked:?}");
        if full {
            assert_eq!(px, 64);
        } else {
            assert!(px < 64, "{px}");
        }
    }
}

#[test]
fn an_output_scale_change_under_the_open_panel_asks_its_icons_at_the_new_scale() {
    use reprisekit::startpanel::PROGRAM_ICON;
    use smithay::output::Scale;
    let file = "/srv/icons/chess.png";
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    let out = h.output("TEST-1", 3840, 2160);
    let mut chess = app("Chess", "Game");
    chess.icon = Some(file.into());
    h.state.app_index = vec![chess];
    h.state.launches.pin(&h.state.app_index[0].id);
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    h.state.icons.take_wanted();
    out.change_current_state(None, None, Some(Scale::Integer(2)), None);
    h.state.update_layout();
    let m = &h
        .state
        .start_panel
        .as_ref()
        .expect("the panel stays open")
        .model;
    let px = m.icon_px(PROGRAM_ICON, 2);
    let asked: Vec<i32> = (h.state.icons.take_wanted().into_iter())
        .filter(|(name, _)| name == file)
        .map(|(_, px)| px)
        .collect();
    assert!(asked.contains(&px), "asked {asked:?} for {px} px");
}

/// At 200% text on a 540-line screen the Glass menu steps its text down until every place shows
/// and the panel stands in its room.
#[test]
fn the_glass_menu_on_a_short_screen_shows_every_place() {
    let config = crate::config::Config::parse(
        "[appearance]\ninterface = \"glass\"\n[accessibility]\ntext_size = 200\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 960, 540);
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let m = &h.state.start_panel.as_ref().expect("the menu opened").model;
    assert!(m.places.len() >= 6, "{} places", m.places.len());
    assert!(m.text != h.state.config.theme.text, "the text steps down");
    let l = layout::layout(m);
    let (_, room) = m.room.expect("fitted to its room");
    assert!(l.panel.height <= room, "{:?} in {room}", l.panel);
    let shown = (0..m.places.len())
        .filter(|&i| l.rect(Spot::Place(i)).is_some())
        .count();
    assert_eq!(shown, m.places.len(), "every place shows at {:?}", m.text);
}

/// At 200% text on a short screen Recent Items is wider than the room beside its row: it narrows
/// to that room, cutting a long name, and keeps clear of the panel, also once a longer name is
/// listed while it is open. With less room than its least width there it stands left of its
/// row over the program list, and keeps that edge when a longer name is listed.
#[test]
fn recent_items_narrows_to_the_room_beside_its_row() {
    let dir = crate::harness::scratch().join("recent-items-room");
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| {
        let p = dir.join(name);
        std::fs::write(&p, "").unwrap();
        p
    };
    let xbel = dir.join("recently-used.xbel");
    let write = |paths: &[&Path]| {
        let marks: String = (paths.iter().enumerate())
            .map(|(i, p)| {
                format!(
                    "<bookmark href=\"file://{}\" modified=\"2026-01-0{}T00:00:00Z\"></bookmark>\n",
                    p.display(),
                    9 - i
                )
            })
            .collect();
        std::fs::write(&xbel, format!("<xbel>{marks}</xbel>")).unwrap();
    };
    let long = file("Screenshot 2026-11-14 13-29-45 of the whole desktop.png");
    let short = file("wheel.txt");
    let longer = file("Quarterly report for the planning meeting, second draft, with notes.odt");
    for (sw, sh, beside) in [(1100, 540, true), (960, 540, false)] {
        write(&[&short, &long]);
        let config = crate::config::Config::parse(
            "[appearance]\ninterface = \"glass\"\n[accessibility]\ntext_size = 200\n\
             [privacy]\nrecent_files = true\n",
        )
        .unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", sw, sh);
        h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        let v = h.state.start_panel.as_ref().expect("the menu opened");
        let i = (v.model.places.iter())
            .position(|p| p.submenu)
            .expect("a Recent Items row");
        h.state.open_recent_items(i);
        let row = h.state.start_spot_rect(Spot::Place(i)).unwrap();
        let usable = h.state.usable_area(None);
        let at = format!("{sw}x{sh}");
        let least = h.state.config.theme.text.len(crate::menuview::RECENT_LEAST);
        assert_eq!(
            usable.right() - row.right() >= least,
            beside,
            "{at}: {row:?}"
        );
        let menu = |h: &crate::harness::Harness| {
            let m = h.state.menus.first().expect("Recent Items is open");
            let labels: Vec<String> = (m.items.iter())
                .filter_map(|it| match it {
                    crate::startmenu::MenuItem::Entry { label, .. } => Some(label.clone()),
                    _ => None,
                })
                .collect();
            (Rect::new(m.x, m.y, m.layout.width, m.layout.height), labels)
        };
        let (r, labels) = menu(&h);
        assert_eq!(labels.len(), 3, "{at}: {labels:?}");
        if beside {
            assert_eq!(r.x, row.right(), "{at}: beside its row");
            assert_eq!(r.right(), usable.right(), "{at}: narrowed to the room");
            write(&[&longer, &short, &long]);
            h.state.refresh_recent();
            let (r2, labels) = menu(&h);
            assert_eq!(labels.len(), 4, "{at}: relisted {labels:?}");
            assert_eq!(r2.x, row.right(), "{at}: still beside its row");
            assert_eq!(r2.width, r.width, "{at}: no wider than the room");
        } else {
            assert_eq!(r.right(), row.x, "{at}: left of its row, {r:?}");
            assert!(r.x >= usable.x, "{at}: on screen");
            write(&[&longer, &short, &long]);
            h.state.refresh_recent();
            let (r2, labels) = menu(&h);
            assert_eq!(labels.len(), 4, "{at}: relisted {labels:?}");
            assert_eq!(r2.right(), row.x, "{at}: still left of its row");
            assert!(r2.x >= usable.x, "{at}: still on screen");
        }
    }
}

#[test]
fn clear_recent_items_runs_from_enter_not_its_letter_and_empties_the_xbel() {
    let dir = crate::harness::scratch().join("recent-items-clear");
    std::fs::create_dir_all(&dir).unwrap();
    let [a, b] = ["a.txt", "b.txt"].map(|n| dir.join(n));
    let xbel = dir.join("recently-used.xbel");
    let marks: String = ([&a, &b].iter())
        .map(|p| format!("<bookmark href=\"file://{}\"></bookmark>\n", p.display()))
        .collect();
    for f in [&a, &b] {
        std::fs::write(f, "").unwrap();
    }
    std::fs::write(&xbel, format!("<xbel>{marks}</xbel>")).unwrap();
    let config = crate::config::Config::parse(
        "[appearance]\ninterface = \"glass\"\n[privacy]\nrecent_files = true\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
    let labels = |h: &mut crate::harness::Harness| -> Vec<(String, bool)> {
        let bar = h.state.bars[0].tree;
        if h.state.start_panel.is_none() {
            h.state.toggle_start(bar);
        }
        let v = h.state.start_panel.as_ref().expect("the menu opened");
        let i = (v.model.places.iter())
            .position(|p| p.submenu)
            .expect("a Recent Items row");
        h.state.open_recent_items(i);
        let m = h.state.menus.first().expect("Recent Items is open");
        (m.items.iter())
            .filter_map(|it| match it {
                crate::startmenu::MenuItem::Entry { label, enabled, .. } => {
                    Some((label.clone(), *enabled))
                }
                _ => None,
            })
            .collect()
    };
    let listed = labels(&mut h);
    assert_eq!(
        listed,
        [
            ("a.txt".to_string(), true),
            ("b.txt".to_string(), true),
            ("Clear Recent Items".to_string(), true)
        ]
    );
    let last = h.state.menus[0].items.len() - 1;
    h.state
        .menu_key(u32::from(smithay::input::keyboard::Keysym::c));
    assert_eq!(
        h.state.menus[0].hovered,
        Some(last),
        "c lights Clear Recent Items"
    );
    assert!(
        std::fs::read_to_string(&xbel)
            .unwrap()
            .contains("<bookmark "),
        "c alone clears nothing"
    );
    h.state.menu_key(crate::keys::KEY_Return);
    assert!(h.state.menus.is_empty(), "Enter runs it");
    let text = std::fs::read_to_string(&xbel).unwrap();
    assert!(
        !text.contains("<bookmark "),
        "the xbel holds no bookmark: {text}"
    );
    assert_eq!(labels(&mut h), [("(Empty)".to_string(), false)]);
}

/// A Glass harness reading `xbel` with Recent Items open.
fn recent_items_open(xbel: &Path) -> crate::harness::Harness {
    let config = crate::config::Config::parse(
        "[appearance]\ninterface = \"glass\"\n[privacy]\nrecent_files = true\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.to_path_buf());
    h.state.toggle_start(h.state.bars[0].tree);
    let v = h.state.start_panel.as_ref().expect("the menu opened");
    let i = (v.model.places.iter())
        .position(|p| p.submenu)
        .expect("a Recent Items row");
    h.state.open_recent_items(i);
    h
}

#[test]
fn the_glass_start_popups_share_one_look_with_22_px_rows() {
    use crate::menuview::Skin;
    let xbel = crate::harness::scratch().join("start-popups-none.xbel");
    let mut h = recent_items_open(&xbel);
    let mut opened = vec![("Recent Items", h.state.menus[0].skin)];
    let rows = |h: &crate::harness::Harness| -> Vec<i32> {
        let m = h.state.menus.first().expect("a popup is open");
        (m.items.iter().zip(&m.layout.rows))
            .filter(|(it, _)| !matches!(it, crate::startmenu::MenuItem::Separator))
            .map(|(_, r)| r.height)
            .collect()
    };
    assert!(
        rows(&h).iter().all(|&r| r == 22),
        "Recent Items: {:?}",
        rows(&h)
    );
    h.state.close_menu();
    h.state.open_shutdown_options();
    opened.push(("Shut down options", h.state.menus[0].skin));
    assert!(
        rows(&h).iter().all(|&r| r == 22),
        "Shut down options: {:?}",
        rows(&h)
    );
    h.state.close_menu();
    let places = h.state.start_panel.as_ref().unwrap().model.places.len();
    let i = (0..places)
        .find(|&i| {
            h.state.close_menu();
            h.state.open_start_context(Spot::Place(i));
            !h.state.menus.is_empty()
        })
        .expect("a place opens its menu");
    opened.push(("a place's menu", h.state.menus[0].skin));
    assert!(
        rows(&h).iter().all(|&r| r == 22),
        "place {i}: {:?}",
        rows(&h)
    );
    assert_eq!(
        opened,
        [
            ("Recent Items", Skin::StartPopup),
            ("Shut down options", Skin::Options),
            ("a place's menu", Skin::StartPopup),
        ]
    );
    let look = |skin| {
        h.state
            .menu_theme(skin, 1)
            .look
            .style()
            .and_then(|s| s.menu)
    };
    assert_eq!(look(Skin::StartPopup), look(Skin::Options), "one look");
    assert_ne!(
        look(Skin::StartPopup),
        look(Skin::Theme),
        "not the shared menu's"
    );
}

/// The labels and details of menu `depth`'s entries.
fn labels_at(h: &crate::harness::Harness, depth: usize) -> Vec<(String, Option<String>)> {
    (h.state.menus[depth].items.iter())
        .filter_map(|it| match it {
            crate::startmenu::MenuItem::Entry { label, detail, .. } => {
                Some((label.clone(), detail.clone()))
            }
            _ => None,
        })
        .collect()
}

fn xbel_of(files: &[&Path]) -> String {
    let marks: String = (files.iter())
        .map(|p| format!("<bookmark href=\"file://{}\"></bookmark>\n", p.display()))
        .collect();
    format!("<xbel>{marks}</xbel>")
}

#[test]
fn recent_items_name_the_folder_only_of_files_sharing_a_name() {
    let dir = crate::harness::scratch().join("recent-items-twins");
    let (one, two) = (dir.join("one"), dir.join("two"));
    for d in [&one, &two] {
        std::fs::create_dir_all(d).unwrap();
    }
    let [a, b, c] = [
        one.join("notes.txt"),
        two.join("notes.txt"),
        one.join("todo.txt"),
    ];
    for f in [&a, &b, &c] {
        std::fs::write(f, "").unwrap();
    }
    let xbel = dir.join("recently-used.xbel");
    let respelled = xbel_of(&[&a]).replace("notes.txt", "notes%2Etxt");
    let twice = xbel_of(&[&a, &b, &c]).replace("<xbel>", &respelled.replace("</xbel>", ""));
    std::fs::write(&xbel, twice).unwrap();
    let mut h = recent_items_open(&xbel);
    let folder = |d: &Path| Some(d.display().to_string());
    let want = [
        ("notes.txt".to_string(), folder(&one)),
        ("notes.txt".to_string(), folder(&two)),
        ("todo.txt".to_string(), None),
        ("Clear Recent Items".to_string(), None),
    ];
    assert_eq!(
        labels_at(&h, 0),
        want,
        "Recent Items, a file two bookmarks spell differently listed once"
    );
    let (items, ..) = h.state.documents_rows(16, true);
    let got: Vec<_> = (items.iter())
        .filter_map(|it| match it {
            crate::startmenu::MenuItem::Entry { label, detail, .. } => {
                Some((label.clone(), detail.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        got[got.len() - want.len()..],
        want,
        "Documents, past its folders"
    );
    std::fs::write(&xbel, xbel_of(&[&a, &c])).unwrap();
    h.state.refresh_recent();
    assert_eq!(
        labels_at(&h, 0)[0],
        ("notes.txt".to_string(), None),
        "the open list drops the folder once the name is alone"
    );
}

#[test]
fn remove_from_this_list_takes_one_file_off_and_leaves_recent_items_open() {
    use crate::input::BTN_RIGHT;
    let dir = crate::harness::scratch().join("recent-items-remove");
    std::fs::create_dir_all(&dir).unwrap();
    let [a, b] = ["a.txt", "b.txt"].map(|n| dir.join(n));
    for f in [&a, &b] {
        std::fs::write(f, "").unwrap();
    }
    let xbel = dir.join("recently-used.xbel");
    std::fs::write(&xbel, xbel_of(&[&a, &b])).unwrap();
    let mut h = recent_items_open(&xbel);
    let (x, y) = {
        let m = &h.state.menus[0];
        let r = m.layout.rows[0];
        (m.x + r.x + r.width / 2, m.y + r.y + r.height / 2)
    };
    h.pointer_to(f64::from(x), f64::from(y));
    h.button(BTN_RIGHT, true);
    h.button(BTN_RIGHT, false);
    assert_eq!(
        h.state.menus.len(),
        2,
        "the file's menu opens over Recent Items"
    );
    let names: Vec<String> = labels_at(&h, 1).into_iter().map(|(l, _)| l).collect();
    assert_eq!(
        names,
        ["Open", "Open file location", "Remove from this list"]
    );
    h.state.menu_hover(0, Some(0));
    assert_eq!(
        h.state.menu_pending, None,
        "resting on its row keeps the menu"
    );
    let remove = h.state.menus[1].items.len() - 1;
    h.state.menu_activate(1, remove);
    let text = std::fs::read_to_string(&xbel).unwrap();
    assert!(
        !text.contains("a.txt") && text.contains("b.txt"),
        "only a.txt leaves the xbel: {text}"
    );
    assert_eq!(h.state.menus.len(), 1, "Recent Items stays open");
    let names: Vec<String> = labels_at(&h, 0).into_iter().map(|(l, _)| l).collect();
    assert_eq!(
        names,
        ["b.txt", "Clear Recent Items"],
        "relisted without it"
    );

    h.state.set_menu_hover(0, Some(0));
    h.state.menu_key(keys::KEY_Menu);
    assert_eq!(
        h.state.menus.len(),
        2,
        "the Menu key opens the lit file's menu"
    );
    assert_eq!(h.state.menus[1].hovered, Some(0), "Open is lit");
    h.state.menu_key(keys::KEY_Escape);
    assert_eq!(h.state.menus.len(), 1, "Escape goes back to Recent Items");
    assert_eq!(h.state.menus[0].hovered, Some(0));
    let clear = h.state.menus[0].items.len() - 1;
    h.state.set_menu_hover(0, Some(clear));
    h.state.menu_key(keys::KEY_Menu);
    assert_eq!(h.state.menus.len(), 1, "Clear Recent Items has no menu");
    let output = h.state.menus[0].output.clone();
    h.state.scene.remove_output(&output);
    h.state.set_menu_hover(0, Some(0));
    h.state.menu_key(keys::KEY_Menu);
    assert_eq!(
        h.state.menus.len(),
        1,
        "with its output gone before the key lands, no menu opens and nothing panics"
    );
}

/// With the taskbar on the screen's right edge, Recent Items has no room right of its row and
/// stands left of the panel in Glass and Blue at 200% text: whole on a 1920x1080 screen, narrowed
/// to the room on a 1300x700 one, and its right edge stays on the panel's left when a longer
/// name is listed while it is open. The pointer crossing the program rows on its way keeps it
/// open.
#[test]
fn by_a_right_edge_taskbar_recent_items_stands_left_of_the_panel() {
    let dir = crate::harness::scratch().join("recent-items-left");
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| {
        let p = dir.join(name);
        std::fs::write(&p, "").unwrap();
        p
    };
    let xbel = dir.join("recently-used.xbel");
    let write = |paths: &[&Path]| {
        let marks: String = (paths.iter().enumerate())
            .map(|(i, p)| {
                format!(
                    "<bookmark href=\"file://{}\" modified=\"2026-01-0{}T00:00:00Z\"></bookmark>\n",
                    p.display(),
                    9 - i
                )
            })
            .collect();
        std::fs::write(&xbel, format!("<xbel>{marks}</xbel>")).unwrap();
    };
    let long = file("Screenshot 2026-11-14 13-29-45 whole desktop.png");
    let short = file("wheel.txt");
    let longer = file("Quarterly report planning meeting, second draft, with notes.odt");
    for interface in ["glass", "blue"] {
        for (sw, sh, whole) in [(1920, 1080, true), (1300, 700, false)] {
            let at = format!("{interface} {sw}x{sh}");
            write(&[&short, &long]);
            let config = crate::config::Config::parse(&format!(
                "[appearance]\ninterface = \"{interface}\"\n[accessibility]\ntext_size = 200\n\
                 [privacy]\nrecent_files = true\n[taskbar]\nposition = \"right\"\n"
            ))
            .unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", sw, sh);
            h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
            let bar = h.state.bars[0].tree;
            h.state.toggle_start(bar);
            let v = h.state.start_panel.as_ref().expect("the menu opened");
            let i = (v.model.places.iter())
                .position(|p| p.submenu)
                .expect("a Recent Items row");
            h.state.open_recent_items(i);
            let row = h.state.start_spot_rect(Spot::Place(i)).unwrap();
            let panel = h.state.start_panel_rect().unwrap();
            let usable = h.state.usable_area(None);
            let least = h.state.config.theme.text.len(crate::menuview::RECENT_LEAST);
            assert!(
                usable.right() - row.right() < least,
                "{at}: {row:?} by the edge"
            );
            let menu = |h: &crate::harness::Harness| {
                let m = h.state.menus.first().expect("Recent Items is open");
                (
                    Rect::new(m.x, m.y, m.layout.width, m.layout.height),
                    m.items.len(),
                )
            };
            let (r, n) = menu(&h);
            assert_eq!(n, 4, "{at}");
            assert_eq!(r.right(), panel.x, "{at}: {r:?} left of {panel:?}");
            assert_eq!(r.x == usable.x, !whole, "{at}: {r:?} narrowed to the room");
            write(&[&longer, &short, &long]);
            h.state.refresh_recent();
            let (r2, n) = menu(&h);
            assert_eq!(n, 5, "{at}: relisted");
            assert_eq!(r2.right(), panel.x, "{at}: {r2:?} still left of the panel");
            assert!(r2.x >= usable.x, "{at}: {r2:?} on the screen");
            h.state.start_panel_pointer(Some(Spot::Program(0)));
            assert!(
                !h.state.menus.is_empty(),
                "{at}: crossing the programs keeps it"
            );
            h.state
                .start_panel_pointer(Some(Spot::Place(usize::from(i == 0))));
            if interface == "blue" {
                assert!(h.state.menus.is_empty(), "{at}: another place closes it");
            }
        }
    }
}

/// Blue's All Programs at 200% text with a folder per category, by a bottom and a right-edge
/// taskbar on 720x450 and 960x540 screens: it stands at its row's right edge, over the panel's
/// right column and inside the work area's width, without flipping back over its row.
#[test]
fn on_short_screens_blues_all_programs_stands_right_of_its_row() {
    let categories = [
        "Utility",
        "Graphics",
        "Game",
        "System",
        "Network",
        "AudioVideo",
        "Office",
        "Development",
        "Education",
        "Science",
        "Settings",
        "Accessibility",
    ];
    for edge in ["bottom", "right"] {
        for (sw, sh) in [(720, 450), (960, 540)] {
            let at = format!("{edge} {sw}x{sh}");
            let config = crate::config::Config::parse(&format!(
                "[appearance]\ninterface = \"blue\"\n[accessibility]\ntext_size = 200\n\
                 [taskbar]\nposition = \"{edge}\"\n"
            ))
            .unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", sw, sh);
            h.state.app_index = (categories.iter().enumerate())
                .map(|(i, c)| app(&format!("App {i}"), c))
                .collect();
            let bar = h.state.bars[0].tree;
            h.state.toggle_start(bar);
            h.state.start_panel_click(Spot::AllPrograms);
            let row = h.state.start_spot_rect(Spot::AllPrograms).unwrap();
            let usable = h.state.usable_area(None);
            let m = &h.state.menus[0];
            assert_eq!(m.items.len(), categories.len(), "{at}");
            let r = Rect::new(m.x, m.y, m.layout.width, m.layout.height);
            assert_eq!(r.x, row.right(), "{at}: {r:?} beside {row:?}");
            assert!(r.right() <= usable.right(), "{at}: {r:?} in {usable:?}");
        }
    }
}

use crate::startmenu::MenuItem;

/// A Harness at 200% text in `interface` on a `w`x`h` logical screen at `scale`, listing a program
/// per category folder plus thirty in Utility, with recent files on.
fn short_screen(interface: &str, (w, h): (i32, i32), scale: i32) -> crate::harness::Harness {
    use smithay::output::Scale;
    let categories = [
        "Utility",
        "Graphics",
        "Game",
        "System",
        "Network",
        "AudioVideo",
        "Office",
        "Development",
        "Education",
        "Science",
        "Settings",
        "Accessibility",
    ];
    let config = crate::config::Config::parse(&format!(
        "[appearance]\ninterface = \"{interface}\"\n[accessibility]\ntext_size = 200\n\
         [privacy]\nrecent_files = true\n"
    ))
    .unwrap();
    let mut hn = crate::harness::Harness::with_config(config);
    let out = hn.output("TEST-1", w * scale, h * scale);
    out.change_current_state(None, None, Some(Scale::Integer(scale)), None);
    hn.state.update_layout();
    hn.state.app_index = (categories.iter().enumerate())
        .map(|(i, c)| app(&format!("App {i}"), c))
        .chain((0..30).map(|i| app(&format!("Tool {i}"), "Utility")))
        .collect();
    hn
}

/// Menu `depth` lies inside the work area; returns how many columns it took.
fn menu_in_work_area(h: &crate::harness::Harness, depth: usize, at: &str) -> usize {
    let m = &h.state.menus[depth];
    let r = Rect::new(m.x, m.y, m.layout.width, m.layout.height);
    let usable = h.state.usable_area(None);
    assert!(
        r.x >= usable.x
            && r.y >= usable.y
            && r.right() <= usable.right()
            && r.bottom() <= usable.bottom(),
        "{at}: menu {depth} at {r:?} in {usable:?}"
    );
    m.layout.columns
}

/// The keys on menu `depth`, wrapped into columns: Down runs from the first column's last row
/// into the next column, Left crosses back level with it, and Right on a plain row crosses
/// forward again.
fn keys_cross_columns(h: &mut crate::harness::Harness, depth: usize, at: &str) {
    use crate::keys::{KEY_Down, KEY_Left, KEY_Right};
    let per = h.state.menus[depth].layout.rows_per_column;
    h.state.set_menu_hover(depth, Some(per - 1));
    h.state.menu_key(KEY_Down);
    assert_eq!(h.state.menus[depth].hovered, Some(per), "{at}: Down");
    h.state.menu_key(KEY_Left);
    assert_eq!(h.state.menus.len(), depth + 1, "{at}: Left keeps the menu");
    assert_eq!(h.state.menus[depth].hovered, Some(0), "{at}: Left");
    let plain = matches!(
        h.state.menus[depth].items[0],
        MenuItem::Entry { submenu: false, .. }
    );
    if plain {
        h.state.menu_key(KEY_Right);
        assert_eq!(h.state.menus[depth].hovered, Some(per), "{at}: Right");
    }
}

/// At 200% text on short screens, scale 1 and 2, Blue's All Programs with a folder per category
/// stays in the work area, wrapped into columns where it is too tall, and a folder of thirty
/// programs opened from the keys wraps too; the keys cross both menus' columns.
#[test]
fn on_short_screens_blues_all_programs_and_its_folders_wrap_into_columns() {
    use crate::keys::KEY_Right;
    for (sw, sh) in [(720, 450), (960, 540)] {
        for scale in [1, 2] {
            let at = format!("{sw}x{sh} @{scale}");
            let mut h = short_screen("blue", (sw, sh), scale);
            let bar = h.state.bars[0].tree;
            h.state.toggle_start(bar);
            h.state.start_panel_click(Spot::AllPrograms);
            assert_eq!(h.state.menus[0].items.len(), 12, "{at}");
            if menu_in_work_area(&h, 0, &at) > 1 {
                keys_cross_columns(&mut h, 0, &at);
            }
            let utility = (h.state.menus[0].items.iter())
                .position(
                    |it| matches!(it, MenuItem::Entry { label, .. } if label == "Accessories"),
                )
                .expect("Accessories");
            h.state.set_menu_hover(0, Some(utility));
            h.state.menu_key(KEY_Right);
            assert_eq!(h.state.menus.len(), 2, "{at}: Right opens the folder");
            assert!(
                menu_in_work_area(&h, 1, &at) > 1,
                "{at}: thirty programs wrap"
            );
            keys_cross_columns(&mut h, 1, &at);
        }
    }
}

/// At 200% text on short screens, scale 1 and 2, Classic's Programs and a folder of thirty
/// programs stay in the work area in columns, and the keys cross them.
#[test]
fn on_short_screens_classics_programs_cascades_wrap_into_columns() {
    use crate::keys::KEY_Right;
    for (sw, sh) in [(720, 450), (960, 540)] {
        for scale in [1, 2] {
            let at = format!("{sw}x{sh} @{scale}");
            let mut h = short_screen("classic", (sw, sh), scale);
            let bar = h.state.bars[0].tree;
            h.state.toggle_start(bar);
            let programs = (h.state.menus[0].items.iter())
                .position(|it| matches!(it, MenuItem::Entry { label, .. } if label == "Programs"))
                .expect("Programs");
            h.state.set_menu_hover(0, Some(programs));
            h.state.menu_key(KEY_Right);
            assert_eq!(h.state.menus[1].items.len(), 12, "{at}");
            if menu_in_work_area(&h, 1, &at) > 1 {
                keys_cross_columns(&mut h, 1, &at);
            }
            let utility = (h.state.menus[1].items.iter())
                .position(
                    |it| matches!(it, MenuItem::Entry { label, .. } if label == "Accessories"),
                )
                .expect("Accessories");
            h.state.set_menu_hover(1, Some(utility));
            h.state.menu_key(KEY_Right);
            assert_eq!(h.state.menus.len(), 3, "{at}: Right opens the folder");
            assert!(
                menu_in_work_area(&h, 2, &at) > 1,
                "{at}: thirty programs wrap"
            );
            keys_cross_columns(&mut h, 2, &at);
        }
    }
}

/// At 200% text on a 720x450 screen, scale 1 and 2, Classic's Start menu stays one column while
/// it fits under the work area's top; with four more rows it wraps into a second column there.
#[test]
fn on_a_short_screen_classics_start_menu_wraps_once_it_outgrows_the_work_area() {
    let columns = |h: &crate::harness::Harness, at: &str| {
        let m = &h.state.menus[0];
        let usable = h.state.usable_area(None);
        assert!(m.y >= usable.y, "{at}: its top at {} in {usable:?}", m.y);
        assert!(m.x + m.layout.width <= usable.right(), "{at}: its width");
        m.layout.columns
    };
    for scale in [1, 2] {
        let at = format!("@{scale}");
        let mut h = short_screen("classic", (720, 450), scale);
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        assert_eq!(columns(&h, &at), 1, "{at}: the default rows");
        h.state.close_menu();
        let more = h.state.config.startmenu[..4].to_vec();
        h.state.config.startmenu.extend(more);
        h.state.toggle_start(bar);
        assert_eq!(columns(&h, &at), 2, "{at}: four more rows");
    }
}

/// A recently-used list of fifteen files in a scratch folder `name`.
fn fifteen_recent(name: &str) -> std::path::PathBuf {
    let dir = crate::harness::scratch().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let marks: String = (0..15)
        .map(|i| {
            let p = dir.join(format!("n{i}.txt"));
            std::fs::write(&p, "").unwrap();
            format!(
                "<bookmark href=\"file://{}\" modified=\"2026-01-01T00:00:{i:02}Z\"></bookmark>\n",
                p.display()
            )
        })
        .collect();
    let xbel = dir.join("recently-used.xbel");
    std::fs::write(&xbel, format!("<xbel>{marks}</xbel>")).unwrap();
    xbel
}

/// At 200% text on short screens, scale 1 and 2, Glass's Recent Items with fifteen files stays in
/// the work area clear of its row, one column that scrolls: Clear Recent Items would not fit a
/// column's share.
#[test]
fn on_short_screens_glass_recent_items_stays_in_the_work_area() {
    let xbel = fifteen_recent("recent-items-columns");
    for (sw, sh) in [(720, 450), (960, 540)] {
        for scale in [1, 2] {
            let at = format!("{sw}x{sh} @{scale}");
            let mut h = short_screen("glass", (sw, sh), scale);
            h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
            let bar = h.state.bars[0].tree;
            h.state.toggle_start(bar);
            let v = h.state.start_panel.as_ref().expect("the menu opened");
            let i = (v.model.places.iter())
                .position(|p| p.submenu)
                .expect("a Recent Items row");
            h.state.open_recent_items(i);
            assert_eq!(h.state.menus[0].items.len(), 17, "{at}");
            assert_eq!(menu_in_work_area(&h, 0, &at), 1, "{at}: one column");
            assert!(h.state.menus[0].layout.scroll.is_some(), "{at}: it scrolls");
            let row = h.state.start_spot_rect(Spot::Place(i)).unwrap();
            let m = &h.state.menus[0];
            let r = Rect::new(m.x, m.y, m.layout.width, m.layout.height);
            assert!(
                r.right() <= row.x || r.x >= row.right(),
                "{at}: {r:?} clear of its row {row:?}"
            );
        }
    }
}

/// In Glass and Blue, Right on Recent Items opens it on its first row, and Left closes it with
/// the keyboard back on its row. The pointer on another place closes a clicked Recent Items
/// in Blue, which opens it on hover, and leaves it open in Glass. Glass's Shut down options
/// close on Left the same way.
#[test]
fn left_in_a_flyout_closes_it_back_to_its_row() {
    use crate::keys::{KEY_Left, KEY_Right};
    let xbel = fifteen_recent("recent-items-left-key");
    for interface in ["glass", "blue"] {
        let mut h = short_screen(interface, (960, 450), 1);
        h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        let v = h.state.start_panel.as_ref().expect("the menu opened");
        let i = (v.model.places.iter())
            .position(|p| p.submenu)
            .expect("a Recent Items row");
        let lit = |h: &crate::harness::Harness| h.state.start_panel.as_ref().unwrap().model.lit();
        h.state.start_panel_focus(Spot::Place(i));
        h.state.start_panel_key(&press(KEY_Right, 0));
        assert_eq!(h.state.start_flyout(), Some(Spot::Place(i)), "{interface}");
        let m = &h.state.menus[0];
        assert_eq!(m.hovered, Some(0), "{interface}: on its first row");
        h.state.menu_key(KEY_Left);
        assert!(
            h.state.menus.is_empty(),
            "{interface}: Left in column 1 closes it"
        );
        assert!(
            h.state.start_panel.is_some(),
            "{interface}: the panel stays"
        );
        assert_eq!(
            lit(&h),
            Some(Spot::Place(i)),
            "{interface}: back on its row"
        );
        h.state.start_panel_click(Spot::Place(i));
        assert_eq!(
            h.state.start_flyout(),
            Some(Spot::Place(i)),
            "{interface}: clicked"
        );
        h.state
            .start_panel_pointer(Some(Spot::Place(usize::from(i == 0))));
        assert_eq!(
            h.state.menus.is_empty(),
            interface == "blue",
            "{interface}: the pointer on another place closes only a menu its row opens on hover"
        );
        h.state.close_menu();
        if interface == "glass" {
            h.state.start_panel_focus(Spot::ShutdownArrow);
            h.state.start_panel_key(&press(KEY_Right, 0));
            assert_eq!(h.state.start_flyout(), Some(Spot::ShutdownArrow));
            assert_eq!(
                h.state.menus[0].hovered,
                Some(0),
                "options on their first row"
            );
            h.state.menu_key(KEY_Left);
            assert!(h.state.menus.is_empty(), "Left closes the options");
            assert_eq!(lit(&h), Some(Spot::ShutdownArrow), "back on the arrow");
        }
    }
}

const MAIL: &str = "[Desktop Entry]\nType=Application\nName=Mail\nExec=mail %u\nIcon=mail\n\
                    Actions=compose;book;\n\
                    [Desktop Action compose]\nName=Write Message\nExec=mail-compose\n\
                    [Desktop Action book]\nName=Address Book\nExec=mail-book --open\n";

/// A pinned program with desktop actions and no recent files gets a jump list of its Tasks;
/// Right opens it on the first task, Down walks to the next and Enter runs that action.
#[test]
fn a_programs_tasks_list_in_its_start_jump_list_and_enter_runs_one() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    let mail = reprisefs::apps::parse_desktop(MAIL, &"mail.desktop".parse().unwrap()).unwrap();
    h.state.app_index = vec![mail];
    h.state.launches.pin(&h.state.app_index[0].id);
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let m = &h.state.start_panel.as_ref().expect("the menu opened").model;
    assert!(m.pinned[0].jump, "tasks alone give the row a jump list");
    for sym in [keys::KEY_Down, keys::KEY_Right] {
        h.state.start_panel_key(&press(sym, 0));
    }
    let m = &h.state.start_panel.as_ref().unwrap().model;
    assert_eq!(m.mode(), Mode::Jump(0));
    assert_eq!(m.lit(), Some(Spot::Jump(0)));
    let tasks: Vec<(&str, Vec<&str>)> = (m.jump.iter())
        .map(|g| {
            (
                g.title.as_str(),
                g.rows.iter().map(|r| r.name.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        tasks,
        [
            ("Pinned", vec![]),
            ("Recent", vec![]),
            ("Tasks", vec!["Write Message", "Address Book"])
        ]
    );
    crate::spawn::record();
    for sym in [keys::KEY_Down, keys::KEY_Return] {
        h.state.start_panel_key(&press(sym, 0));
    }
    assert_eq!(crate::spawn::recorded(), ["mail-book"]);
    assert!(h.state.start_panel.is_none(), "the menu closed");
}

/// The labels of the open menu's entries.
fn menu_labels(h: &crate::harness::Harness) -> Vec<String> {
    use reprisekit::controls::menu::MenuItem;
    (h.state.menus.first().expect("a menu").items.iter())
        .filter_map(|i| match i {
            MenuItem::Entry { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_right_click_on_a_folder_place_or_computer_opens_its_menu_and_on_run_none() {
    use crate::input::{BTN_LEFT, BTN_RIGHT};
    use crate::startmenu::StartRow;
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let bar = h.state.bars[0].tree;
    let right_click = |h: &mut crate::harness::Harness, label: &str| {
        let v = h.state.start_panel.as_ref().expect("the menu is open");
        let i = (v.model.places.iter())
            .position(|p| p.label.as_str() == label)
            .expect(label);
        let r = h.state.start_spot_rect(Spot::Place(i)).unwrap();
        h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        h.button(BTN_RIGHT, true);
        h.button(BTN_RIGHT, false);
        let rows = match h.state.menus.first().map(|m| &m.kind) {
            Some(crate::menuview::MenuKind::StartPanel { rows }) => rows.clone(),
            _ => Vec::new(),
        };
        (i, rows)
    };
    h.state.toggle_start(bar);
    let (_, rows) = right_click(&mut h, "Computer");
    assert_eq!(menu_labels(&h), ["Open", "Properties"]);
    assert_eq!(rows.last(), Some(&Some(StartRow::ComputerProperties)));
    crate::spawn::record();
    let (x, y) = {
        let m = &h.state.menus[0];
        let r = *m.layout.rows.last().expect("Properties");
        (
            f64::from(m.x + r.x + r.width / 2),
            f64::from(m.y + r.y + r.height / 2),
        )
    };
    h.pointer_to(x, y);
    h.button(BTN_LEFT, true);
    h.button(BTN_LEFT, false);
    assert_eq!(crate::spawn::recorded(), ["reprise-about"]);
    assert!(
        h.state.start_panel.is_none(),
        "Properties closes the Start menu"
    );

    h.state.toggle_start(bar);
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap();
    let user = h.state.start_panel.as_ref().unwrap().model.places[0]
        .label
        .clone();
    let (i, rows) = right_click(&mut h, &user);
    assert_eq!(menu_labels(&h), ["Open", "Explore", "Properties"]);
    let entry = h.state.start_panel.as_ref().unwrap().places[i].clone();
    let open = Some(StartRow::OpenPlace(entry));
    assert_eq!(
        rows,
        [
            open.clone(),
            open,
            None,
            Some(StartRow::FolderProperties(home))
        ]
    );
    h.state.close_menu();
    let (_, rows) = right_click(&mut h, "Run...");
    assert!(
        rows.is_empty() && h.state.menus.is_empty(),
        "Run has no menu"
    );
    assert!(h.state.start_panel.is_some());
}

#[test]
fn a_super_bind_over_the_open_panel_closes_it_and_runs_while_plain_keys_search() {
    const META: u32 = 125;
    const E: u32 = 18;
    const K: u32 = 37;
    const R: u32 = 19;
    let mut config = crate::config::Config::default();
    config.startmenu_style = crate::config::StartMenuStyle::Glass;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.toggle_start_from_keys();
    h.dispatch();
    let tap = |h: &mut crate::harness::Harness, code| {
        h.key(code, true);
        h.key(code, false);
    };
    tap(&mut h, E);
    let v = h.state.start_panel.as_ref().expect("the panel is open");
    assert_eq!(v.model.query(), "e");
    h.key(META, true);
    tap(&mut h, K);
    let v = h
        .state
        .start_panel
        .as_ref()
        .expect("an unbound Super chord leaves it open");
    assert_eq!(v.model.query(), "e", "and types nothing");
    tap(&mut h, R);
    h.key(META, false);
    assert!(h.state.start_panel.is_none(), "Super+R closes the panel");
    assert_eq!(h.state.dialogs.views.len(), 1, "and opens Run");
}

/// The Blue menu opened by the Start key or by Enter on the focused Start button underlines its
/// rows' letters; opened by the pointer it does not, and Glass never does.
#[test]
fn the_blue_menu_opened_from_the_keyboard_underlines_its_letters() {
    use crate::config::StartMenuStyle;
    const ENTER: u32 = 28;
    let keys = |h: &crate::harness::Harness| h.state.start_panel.as_ref().map(|v| v.model.keys);
    for (style, name) in [
        (StartMenuStyle::Blue, "blue"),
        (StartMenuStyle::Glass, "glass"),
    ] {
        let blue = style == StartMenuStyle::Blue;
        let config = format!("startmenu_style = \"{name}\"\n");
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&config).unwrap());
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        assert_eq!(keys(&h), Some(false), "{style:?}: a click");
        h.state.close_start_panel();
        h.state.toggle_start_from_keys();
        assert_eq!(keys(&h), Some(blue), "{style:?}: the Start key");
        h.state.close_start_panel();
        h.state
            .focus_bar_item(bar, reprisekit::taskbar::TaskbarHit::Start);
        h.key(ENTER, true);
        h.key(ENTER, false);
        assert_eq!(keys(&h), Some(blue), "{style:?}: Enter on Start");
    }
}

#[test]
fn the_start_menu_keys_pick_the_places_the_program_count_and_the_power_button() {
    use crate::startmenu::StartRow;
    use reprisekit::startpanel::PowerButton;
    let config = crate::config::Config::parse(
        "startmenu_places = [\"run\"]\nstartmenu_power = \"lock\"\nstartmenu_programs = 2\n\
         [appearance]\ninterface = \"glass\"\n[privacy]\nrecent_files = false\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.app_index = ["A", "B", "C"].map(|n| app(n, "Utility")).to_vec();
    for a in h.state.app_index.clone() {
        h.state.launches.record(&a.id);
    }
    let bar = h.state.bars[0].tree;
    h.state.toggle_start_panel(bar);
    let v = h.state.start_panel.as_ref().expect("the menu is open");
    assert_eq!(v.model.power, PowerButton::Lock);
    assert_eq!(v.model.frequent.len(), 2);
    let places: Vec<&str> = v.model.places.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(places[1..], ["Run...", "Help and Support"]);
    h.state.open_shutdown_options();
    let rows = match &h.state.menus.last().expect("the options opened").kind {
        crate::menuview::MenuKind::StartPanel { rows } => rows.clone(),
        _ => panic!("the Shut down options"),
    };
    let at = |r: StartRow| rows.iter().position(|x| *x == Some(r.clone()));
    assert_eq!(
        at(StartRow::ShutDown).map(|i| i + 1),
        at(StartRow::Restart),
        "Shut down joins the options, before Restart"
    );
}

/// Pin to this list moves a Start jump list file under Pinned, Unpin brings it back, and Remove
/// takes it off the program's recent files.
#[test]
fn a_start_jump_list_file_pins_unpins_and_leaves_the_list_from_its_menu() {
    use crate::input::BTN_RIGHT;
    let dir = crate::harness::scratch().join("start-jump-file-menu");
    std::fs::create_dir_all(&dir).unwrap();
    let notes = dir.join("notes.txt");
    std::fs::write(&notes, "x").unwrap();
    let xbel = dir.join("recently-used.xbel");
    std::fs::write(
        &xbel,
        format!(
            "<xbel>\n  <bookmark href=\"file://{}\" modified=\"2026-01-01T00:00:00Z\">\n    \
             <info><metadata><bookmark:applications>\n      <bookmark:application \
             name=\"Mail\" exec=\"'mail %u'\" modified=\"2026-01-01T00:00:00Z\" count=\"1\"/>\n    \
             </bookmark:applications></metadata></info>\n  </bookmark>\n</xbel>\n",
            notes.display()
        ),
    )
    .unwrap();
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    let mail = reprisefs::apps::parse_desktop(MAIL, &"mail.desktop".parse().unwrap()).unwrap();
    h.state.app_index = vec![mail.clone()];
    h.state.launches.pin(&mail.id);
    h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
    h.state.refresh_recent();
    h.until("the recent files read", |s| {
        !s.recent.current(10).is_empty()
    });
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    for sym in [keys::KEY_Down, keys::KEY_Right] {
        h.state.start_panel_key(&press(sym, 0));
    }
    let groups = |h: &crate::harness::Harness| -> Vec<(String, Vec<String>)> {
        let m = &h.state.start_panel.as_ref().expect("the menu open").model;
        (m.jump.iter())
            .map(|g| {
                (
                    g.title.clone(),
                    g.rows.iter().map(|r| r.name.clone()).collect(),
                )
            })
            .collect()
    };
    let files = |h: &crate::harness::Harness, title: &str| {
        (groups(h).into_iter())
            .find(|(t, _)| t == title)
            .map(|(_, rows)| rows)
            .unwrap_or_default()
    };
    assert_eq!(files(&h, "Recent"), ["notes.txt"]);
    let pick = |h: &mut crate::harness::Harness, label: &str| {
        use reprisekit::controls::menu::MenuItem;
        h.state.start_panel_press(Some(Spot::Jump(0)), BTN_RIGHT);
        let at = (h.state.menus[0].items.iter())
            .position(|i| matches!(i, MenuItem::Entry { label: l, .. } if l == label));
        let at = at.unwrap_or_else(|| panic!("{label} in {:?}", menu_labels(h)));
        h.state.menu_activate(0, at);
    };
    pick(&mut h, "Pin to this list");
    assert_eq!(
        h.state.jump_pins.of("mail.desktop"),
        std::slice::from_ref(&notes)
    );
    assert_eq!(files(&h, "Pinned"), ["notes.txt"]);
    assert!(files(&h, "Recent").is_empty(), "listed once, as pinned");
    pick(&mut h, "Unpin from this list");
    assert!(h.state.jump_pins.of("mail.desktop").is_empty());
    assert_eq!(files(&h, "Recent"), ["notes.txt"]);
    pick(&mut h, "Remove from this list");
    h.until("the file left the recent files", |s| {
        s.recent.for_app(10, &mail).is_empty()
    });
    assert!(
        !std::fs::read_to_string(&xbel)
            .unwrap()
            .contains("notes.txt"),
        "the bookmark Mail alone used is gone"
    );
    assert!(notes.exists(), "the file itself stays");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn onyx_opens_under_glass_in_the_onyx_style_only() {
    use crate::config::{Config, StartMenuStyle};
    use reprisekit::glass::Style;
    use reprisekit::interface::Interface;
    use reprisekit::startpanel::Shape;
    let under = |interface, startmenu_style, style| {
        let mut c = Config::default();
        c.base = repriseconf::config::Config {
            interface,
            startmenu_style,
            glass: reprisekit::glass::Settings {
                style,
                ..c.base.glass
            },
            ..c.base
        };
        start_shape(&c)
    };
    let (glass, menu) = (Interface::Glass, StartMenuStyle::Glass);
    assert_eq!(under(glass, menu, Style::Glass), Shape::Glass);
    assert_eq!(under(glass, menu, Style::Onyx), Shape::Onyx);
    assert_eq!(under(glass, StartMenuStyle::Blue, Style::Onyx), Shape::Blue);
    assert_eq!(
        under(Interface::Classic, menu, Style::Onyx),
        Shape::Glass,
        "the style counts under Glass only"
    );
}

#[test]
fn enter_on_see_more_results_opens_explorer_and_closes_the_panel() {
    const E: u32 = 18;
    const DOWN: u32 = 108;
    const ENTER: u32 = 28;
    let mut config = crate::config::Config::default();
    config.startmenu_style = crate::config::StartMenuStyle::Glass;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.toggle_start_from_keys();
    h.dispatch();
    let tap = |h: &mut crate::harness::Harness, code| {
        h.key(code, true);
        h.key(code, false);
    };
    tap(&mut h, E);
    for _ in 0..40 {
        tap(&mut h, DOWN);
    }
    let v = h.state.start_panel.as_ref().expect("the panel is open");
    assert_eq!(
        v.model.lit(),
        Some(Spot::SeeMore),
        "Down ends on See more results"
    );
    crate::spawn::record();
    tap(&mut h, ENTER);
    assert_eq!(crate::spawn::recorded(), ["reprise-explorer"]);
    assert!(h.state.start_panel.is_none(), "it closes the panel");
}

#[test]
fn see_more_results_hands_explorer_the_query_without_control_characters_and_capped() {
    assert_eq!(
        see_more_argv("a\0b\nc"),
        ["reprise-explorer", "--search", "--for", "abc"]
    );
    let long = "x".repeat(5000);
    assert_eq!(see_more_argv(&long)[3].len(), 1024);
}

#[test]
fn a_settings_page_found_by_its_name_goes_above_programs_found_only_by_a_keyword() {
    let mut config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    config.launcher_files = false;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut gammastep = app("Gammastep Indicator", "Utility");
    gammastep.id = "gammastep-indicator.desktop".parse().unwrap();
    let files = HashMap::from([(gammastep.id.clone(), entry_file(&["display", "resolution"]))]);
    (h.state.app_index, h.state.app_files) = (vec![gammastep], files);
    let first = |h: &mut crate::harness::Harness, query: &str| {
        h.state.toggle_start(h.state.bars[0].tree);
        h.state.start_panel_paste(query);
        let v = h.state.start_panel.as_ref().expect("Start opened");
        let first = (
            v.result_kinds.first().copied(),
            v.result_settings.first().copied(),
        );
        h.state.close_start_panel();
        first
    };
    assert_eq!(
        first(&mut h, "display"),
        (
            Some(ResultKind::Settings),
            Some(Setting::Page(repriseconf::pages::Page::Display))
        ),
        "the Display page leads a program with Display only as a keyword"
    );
    assert_eq!(
        first(&mut h, "resolution").0,
        Some(ResultKind::Programs),
        "a page found by a keyword stays under the programs"
    );
    let mut calibrator = app("Display Calibrator", "Utility");
    calibrator.id = "calibrator.desktop".parse().unwrap();
    h.state.app_index.push(calibrator);
    assert_eq!(
        first(&mut h, "display").0,
        Some(ResultKind::Programs),
        "a program found by its name stays first"
    );
}

#[test]
fn the_lit_result_stays_lit_while_later_answers_move_it() {
    const DOWN: u32 = 108;
    let mut config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    (config.launcher_files, config.launcher_contents) = (false, true);
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.toggle_start(h.state.bars[0].tree);
    h.state.start_panel_paste("zqx");
    let file = |name: &str| Found::Path(std::path::PathBuf::from("/nowhere").join(name));
    let answer = |h: &mut crate::harness::Harness, section, found: Vec<Found>| {
        let v = h.state.start_panel.as_mut().expect("Start is open");
        v.search.set(section, found);
        h.state.start_panel_found();
    };
    let lit = |h: &crate::harness::Harness| {
        let m = &h.state.start_panel.as_ref().expect("Start is open").model;
        match m.lit() {
            Some(Spot::Result(g, i)) => m.results[g].rows[i].name.clone(),
            s => panic!("{s:?} is lit"),
        }
    };
    let contents = || vec![file("a.txt"), file("b.txt"), file("c.txt")];
    answer(&mut h, 1, contents());
    h.key(DOWN, true);
    h.key(DOWN, false);
    assert_eq!(lit(&h), "b.txt");
    answer(&mut h, 0, vec![file("zqx.txt"), file("zqxy.txt")]);
    assert_eq!(lit(&h), "b.txt", "a section filled above it");
    let pointed = Some(Spot::Result(1, 2));
    let hot = |h: &crate::harness::Harness| h.state.start_panel.as_ref().unwrap().model.hot();
    let v = h.state.start_panel.as_mut().expect("Start is open");
    v.model.pointer(pointed);
    h.state.refill_start_icons(1, true);
    assert_eq!(
        hot(&h),
        pointed,
        "icon files change no row under the pointer"
    );
    answer(&mut h, 1, vec![file("c.txt"), file("a.txt"), file("b.txt")]);
    assert_eq!(hot(&h), None, "other rows wait for a motion");
    assert_eq!(lit(&h), "b.txt", "its own section came in another order");
    answer(&mut h, 1, vec![file("c.txt")]);
    assert_eq!(
        lit(&h),
        "zqx.txt",
        "a row that is gone gives way to the first"
    );
}

#[test]
fn a_found_files_row_opens_the_file_menu() {
    let mut config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    config.launcher_files = false;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.toggle_start(h.state.bars[0].tree);
    h.state.start_panel_paste("notes");
    let path = std::path::PathBuf::from("/nowhere/notes.txt");
    let v = h.state.start_panel.as_mut().expect("Start opened");
    v.search.set(0, vec![Found::Path(path.clone())]);
    h.state.start_panel_found();
    let v = h.state.start_panel.as_ref().unwrap();
    let g = (v.result_kinds.iter())
        .position(|k| *k == ResultKind::Found(0))
        .expect("the file is listed");
    h.state.open_start_context(Spot::Result(g, 0));
    let Some(crate::menuview::MenuKind::File {
        path: menu_path,
        commands,
        ..
    }) = h.state.menus.first().map(|m| &m.kind)
    else {
        panic!("a found file's row opens the file menu");
    };
    assert_eq!(menu_path, &path);
    assert!(commands.contains(&Some(crate::desktopview::DesktopCommand::OpenFileLocation)));
}

/// Add to Desktop copies the program's file off the loop: with the user's applications folder on
/// a mount that stopped answering the click returns at once, and once the folder answers the
/// program's launcher lands on the desktop.
#[test]
fn add_to_desktop_never_waits_on_a_stopped_applications_folder() {
    if !crate::harness::in_child_with_mounts(
        "startpanelview::tests::add_to_desktop_never_waits_on_a_stopped_applications_folder",
    ) {
        return;
    }
    let apps = reprisefs::apps::user_applications_dir().expect("a data home");
    std::fs::create_dir_all(&apps).expect("mkdir");
    let text = "[Desktop Entry]\nType=Application\nName=Writer\nExec=x %f\n";
    std::fs::write(apps.join("writer.desktop"), text).expect("write");
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("a test home"));
    let desk = home.join("Desktop");
    std::fs::create_dir_all(&desk).expect("mkdir");
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    crate::fsjobs::setup(&mut h.state);
    crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
    (h.state.app_index, h.state.app_files) =
        reprisefs::apps::scan_files(std::slice::from_ref(&apps));
    let add = || crate::startmenu::StartRow::AddToDesktop("writer.desktop".into());

    let stopped = crate::harness::StoppedMount::over(&apps);
    h.state.start_row(add());
    drop(stopped);

    h.state.start_row(add());
    let landed = || {
        std::fs::read_dir(&desk)
            .expect("the desktop")
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "desktop"))
    };
    let until = std::time::Instant::now() + crate::harness::HANG / 2;
    while !landed() {
        assert!(
            std::time::Instant::now() < until,
            "the launcher never landed"
        );
        h.dispatch();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn add_to_desktop_names_two_programs_of_one_name_as_the_menus_show_them() {
    if !crate::harness::in_child(
        "startpanelview::tests::add_to_desktop_names_two_programs_of_one_name_as_the_menus_show_them",
    ) {
        return;
    }
    let apps = reprisefs::apps::user_applications_dir().expect("a data home");
    std::fs::create_dir_all(&apps).expect("mkdir");
    let text = "[Desktop Entry]\nType=Application\nName=VLC media player\nName[de]=VLC\nExec=vlc\n";
    for id in ["org.videolan.VLC.desktop", "vlc_vlc.desktop"] {
        std::fs::write(apps.join(id), text).expect("write");
    }
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("a test home"));
    let desk = home.join("Desktop");
    std::fs::create_dir_all(&desk).expect("mkdir");
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    crate::fsjobs::setup(&mut h.state);
    crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
    (h.state.app_index, h.state.app_files) =
        reprisefs::apps::scan_files(std::slice::from_ref(&apps));

    let mut shown = Vec::new();
    for id in ["org.videolan.VLC.desktop", "vlc_vlc.desktop"] {
        let entry = (h.state.app_index.iter())
            .find(|a| a.id.as_str() == id)
            .expect("indexed");
        shown.push(reprisefs::apps::shown_name(&h.state.app_index, entry));
        h.state
            .start_row(crate::startmenu::StartRow::AddToDesktop(id.into()));
        let name = format!("\nName={}\n", shown.last().expect("a name"));
        let read = || std::fs::read_to_string(desk.join(id)).unwrap_or_default();
        let until = std::time::Instant::now() + crate::harness::HANG / 2;
        while !read().contains(&name) {
            assert!(
                std::time::Instant::now() < until,
                "{id} lands named{name}but reads:\n{}",
                read()
            );
            h.dispatch();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let text = read();
        let tag = (shown.last().expect("a name"))
            .strip_prefix("VLC media player")
            .expect("the shown name starts with the program's own");
        assert!(
            text.contains(&format!("\nName[de]=VLC{tag}\n")),
            "{id} keeps its German name tagged with{tag}:\n{text}"
        );
    }
    assert_ne!(shown[0], shown[1], "the two launchers read apart");
}

/// A program's rows take its file, subtitle and comment from the app index's scan: with the
/// user's applications folder on a mount that stopped answering, opening the panel, the row's
/// tooltip, the program's menu with its on-desktop check, and its Properties, Open File Location
/// and Uninstall rows all return at once.
#[test]
fn program_rows_never_wait_on_a_stopped_applications_folder() {
    if !crate::harness::in_child_with_mounts(
        "startpanelview::tests::program_rows_never_wait_on_a_stopped_applications_folder",
    ) {
        return;
    }
    let apps = reprisefs::apps::user_applications_dir().expect("a data home");
    std::fs::create_dir_all(&apps).expect("mkdir");
    let text = "[Desktop Entry]\nType=Application\nName=Writer\nGenericName=Word Processor\n\
                Comment=Write letters\nExec=x %f\n";
    std::fs::write(apps.join("writer.desktop"), text).expect("write");
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("a test home"));
    let desk = home.join("Desktop");
    std::fs::create_dir_all(&desk).expect("mkdir");
    let config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.mime_lists.wait = std::time::Duration::from_millis(50);
    crate::desktopview::create(&mut h.state, desk, Default::default(), None);
    (h.state.app_index, h.state.app_files) =
        reprisefs::apps::scan_files(std::slice::from_ref(&apps));
    let id: reprisefs::apps::DesktopId = "writer.desktop".parse().expect("an id");
    h.state.launches.pin(&id);
    let row = || "writer.desktop".to_string();

    let stopped = crate::harness::StoppedMount::over(&apps);
    h.state.toggle_start(h.state.bars[0].tree);
    let v = h.state.start_panel.as_ref().expect("Start opened");
    assert_eq!(
        v.model.pinned[0].detail.as_deref(),
        Some("Word Processor"),
        "the pinned row's second line"
    );
    assert_eq!(
        h.state.start_panel_tip(Spot::Program(0)).as_deref(),
        Some("Write letters")
    );
    assert!(h.state.program_menu_of(0, false).is_some());
    crate::spawn::record();
    h.state
        .start_row(crate::startmenu::StartRow::Properties(row()));
    h.state
        .start_row(crate::startmenu::StartRow::OpenFileLocation(row()));
    h.state
        .start_row(crate::startmenu::StartRow::Uninstall(row()));
    assert_eq!(
        crate::spawn::recorded().len(),
        3,
        "each row found the program's file"
    );
    drop(stopped);
}

/// `user-dirs.dirs` turns into a FIFO, which blocks its reader as a file on a stopped home does:
/// Start, its search, the launcher and Documents write folders by what the last check read of it.
#[test]
fn lists_name_folders_without_waiting_on_a_stopped_home() {
    if !crate::harness::in_child(
        "startpanelview::tests::lists_name_folders_without_waiting_on_a_stopped_home",
    ) {
        return;
    }
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("a test home"));
    let (papers, other) = (home.join("Papers"), home.join("Other"));
    for dir in [&papers, &other] {
        std::fs::create_dir_all(dir).expect("mkdir");
        std::fs::write(dir.join("notes.txt"), "x").expect("write");
    }
    let found = || [&papers, &other].map(|d| Found::Path(d.join("notes.txt")));
    let named = ["Documents".to_string(), other.display().to_string()];
    let user_dirs = reprisefs::places::user_dirs_file();
    std::fs::create_dir_all(user_dirs.parent().expect("a config home")).expect("mkdir");
    std::fs::write(&user_dirs, "XDG_DOCUMENTS_DIR=\"$HOME/Papers\"\n").expect("write");
    let xbel = home.join("recently-used.xbel");
    let files = [papers.join("notes.txt"), other.join("notes.txt")];
    let mail_opened = "<bookmark:application name=\"Mail\" exec=\"'mail %u'\" \
                       modified=\"2026-01-01T00:00:00Z\" count=\"1\"/>";
    let marks = xbel_of(&[&files[0], &files[1]]).replace(
        "></bookmark>",
        &format!(
            " modified=\"2026-01-01T00:00:00Z\"><info><metadata><bookmark:applications>\
             {mail_opened}</bookmark:applications></metadata></info></bookmark>"
        ),
    );
    std::fs::write(&xbel, marks).expect("write");

    let mut config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    config.launcher_files = false;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    h.state.mime_lists.wait = std::time::Duration::from_millis(50);
    let mail = reprisefs::apps::parse_desktop(MAIL, &"mail.desktop".parse().unwrap()).unwrap();
    let added = |id: &str, dir: &Path| {
        let mut a = app("Notes", "Utility");
        a.id = format!("notes-{id}.desktop").parse().expect("an id");
        a.added_from = Some(dir.join("notes.sh"));
        a
    };
    h.state.app_index = vec![mail.clone(), added("one", &papers), added("two", &other)];
    h.state.launches.pin(&mail.id);
    h.state.recent = crate::recentdocs::RecentDocs::reading(xbel);
    crate::fsjobs::setup(&mut h.state);
    h.state.refresh_recent();
    h.until("the check read the folders", |s| {
        s.recent.is_document_dir(&papers) && s.recent.current(10).len() == 2
    });

    std::fs::remove_file(&user_dirs).expect("remove");
    let made = std::process::Command::new("mkfifo")
        .arg(&user_dirs)
        .status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");

    h.state.toggle_start(h.state.bars[0].tree);
    for sym in [keys::KEY_Down, keys::KEY_Right] {
        h.state.start_panel_key(&press(sym, 0));
    }
    assert_eq!(
        h.state.start_panel_tip(Spot::Jump(0)),
        Some(files[0].display().to_string()),
        "a jump row's tip"
    );
    h.state.close_start_panel();

    h.state.toggle_start(h.state.bars[0].tree);
    h.state.start_panel_paste("notes");
    let v = h.state.start_panel.as_mut().expect("Start opened");
    v.search.set(0, found().to_vec());
    h.state.start_panel_found();
    let v = h.state.start_panel.as_ref().expect("Start opened");
    let details = |kind: ResultKind| -> Vec<String> {
        let g = (v.result_kinds.iter()).position(|k| *k == kind);
        let rows = &v.model.results[g.expect("the group")].rows;
        rows.iter().map(|r| r.detail.clone()).collect()
    };
    assert_eq!(details(ResultKind::Found(0)), named, "Start's search");
    let g = (v.result_kinds.iter()).position(|k| *k == ResultKind::Programs);
    let programs = &v.model.results[g.expect("the programs")].rows;
    let programs: Vec<&str> = programs.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        programs,
        [&papers, &other].map(|d| format!("Notes ({})", d.display())),
        "programs of one name"
    );
    h.state.close_start_panel();

    h.state.toggle_launcher();
    let v = h.state.launcher.as_mut().expect("the launcher opened");
    v.search.set(0, found().to_vec());
    h.state.show_launcher_found();
    let v = h.state.launcher.as_ref().expect("the launcher opened");
    let model = format!("{:?}", v.model);
    for folder in &named {
        assert!(
            model.contains(&format!("detail: {folder:?}")),
            "the launcher"
        );
    }
    h.state.toggle_launcher();

    let (items, ..) = h.state.documents_rows(16, true);
    let details: Vec<_> = (items.iter())
        .filter_map(|it| match it {
            MenuItem::Entry { detail, .. } => detail.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(details, named, "Documents");
}

/// Unpin from Taskbar removes the button's file and reads the Quick Launch folder on a file job:
/// with that folder on a mount that stopped answering, the row returns at once.
#[test]
fn unpin_from_taskbar_never_waits_on_a_stopped_quick_launch_folder() {
    if !crate::harness::in_child_with_mounts(
        "startpanelview::tests::unpin_from_taskbar_never_waits_on_a_stopped_quick_launch_folder",
    ) {
        return;
    }
    let apps = reprisefs::apps::user_applications_dir().expect("a data home");
    std::fs::create_dir_all(&apps).expect("mkdir");
    let text = "[Desktop Entry]\nType=Application\nName=Writer\nExec=x %f\n";
    std::fs::write(apps.join("writer.desktop"), text).expect("write");
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    (h.state.app_index, h.state.app_files) =
        reprisefs::apps::scan_files(std::slice::from_ref(&apps));
    let id: reprisefs::apps::DesktopId = "writer.desktop".parse().expect("an id");
    let row = || "writer.desktop".to_string();
    h.state
        .start_row(crate::startmenu::StartRow::PinTaskbar(row()));
    assert!(h.state.quick_file_of(&id).is_some(), "pinned");
    let quick = reprisefs::quicklaunch::dir().expect("a config home");

    crate::fsjobs::setup(&mut h.state);
    let stopped = crate::harness::StoppedMount::over(&quick);
    h.state
        .start_row(crate::startmenu::StartRow::UnpinTaskbar(row()));
    drop(stopped);
}

#[test]
fn a_closed_start_panel_fades_out_keeping_its_glass_then_hands_the_glass_back() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let bar = h.state.bars[0].tree;
    crate::animclock::hold_clock_at(Instant::now() + std::time::Duration::from_secs(60));
    h.state.toggle_start(bar);
    let late = || crate::animclock::now() + std::time::Duration::from_secs(1);
    crate::animclock::step(&mut h.state, late());
    let v = h.state.start_panel.as_ref().expect("Start opened");
    let (tree, at) = (v.tree, v.at);
    let inside = ((at.0 + 20) as f64, (at.1 + 20) as f64);
    assert!(matches!(
        h.state.scene_hit(inside.into()),
        crate::input::Hit::StartPanel { .. }
    ));
    h.state.close_start_panel();
    assert_eq!(h.state.popup_fades.leaving(), [tree]);
    assert!(
        h.state.start_backdrop.is_none(),
        "its glass stays while it fades"
    );
    assert!(
        !matches!(
            h.state.scene_hit(inside.into()),
            crate::input::Hit::StartPanel { .. }
        ),
        "a click on it goes to what is under it"
    );
    crate::animclock::step(
        &mut h.state,
        crate::animclock::now() + std::time::Duration::from_millis(50),
    );
    let half = h.state.scene.opacity(tree).unwrap();
    h.state.toggle_start(bar);
    let v = h.state.start_panel.as_ref().expect("Start opened again");
    assert_eq!(
        h.state.scene.opacity(tree),
        None,
        "the fading panel gave way"
    );
    let now = h.state.scene.opacity(v.tree).unwrap();
    assert!(
        (now - half).abs() < 0.02,
        "it fades back in from {half}, got {now}"
    );
    let tree = v.tree;
    assert!(!h.state.start_backing.is_empty(), "kept while it is open");
    h.state.close_start_panel();
    assert!(h.state.start_backing.is_empty(), "and dropped as it closes");
    crate::animclock::step(&mut h.state, late());
    assert_eq!(h.state.scene.opacity(tree), None, "gone at its end");
    assert!(
        h.state.start_backdrop.is_some(),
        "its glass is kept for the next open"
    );
}
