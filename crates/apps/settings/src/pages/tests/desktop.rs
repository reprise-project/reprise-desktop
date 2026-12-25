use super::super::desktop::{SNAP_PREVIEW, show_snap_preview, snap_preview};
use super::*;

#[test]
fn the_blue_and_glass_styles_show_their_menus_options_in_the_trees_place() {
    let s = under("glass");
    let page = &s.pages[Page::StartMenu.index()];
    assert!(page.item(crate::menupage::TREE).is_none() && page.item("startmenu_banner").is_none());
    assert_eq!(
        keys_on(&s, Page::StartMenu),
        [
            ".startmenu_style",
            ".startmenu_places",
            ".startmenu_power",
            ".startmenu_programs",
            "taskbar.pinned"
        ]
    );
}

#[test]
fn the_start_menu_page_swaps_with_the_style_and_keeps_quick_launch() {
    use crate::menupage::{PLACES, POWER, TREE};
    let mut s = built();
    let p = Page::StartMenu;
    let quick = vec![crate::quickpage::Launcher {
        file: "a.desktop".into(),
        name: "Alpha".into(),
        icon: None,
    }];
    crate::quickpage::fill(&mut s.pages[p.index()], &quick, Some(0));
    let mut want = Settings::default();
    pick(&mut s, &mut want, p, "startmenu_style", 0);
    assert_eq!(want.startmenu_style, "glass");
    assert!(s.pages[p.index()].item(TREE).is_none());
    assert!(enabled_on(&s, p, POWER), "Glass has a power button");
    assert!(enabled_on(&s, p, crate::quickpage::REMOVE), "the pick stays");
    tick(&mut s, &mut want, p, PLACES[1].0, false);
    assert!(!want.startmenu_places.contains(&"pictures".to_string()));
    pick(&mut s, &mut want, p, POWER, 2);
    assert_eq!(want.startmenu_power, "lock");
    pick(&mut s, &mut want, p, "startmenu_style", 1);
    assert!(!enabled_on(&s, p, POWER), "Blue has no power button");
    pick(&mut s, &mut want, p, "startmenu_style", 2);
    assert!(s.pages[p.index()].item(TREE).is_some());
    assert!(crate::menupage::selected(&s.pages[p.index()]).is_none());
    assert!(enabled_on(&s, p, crate::quickpage::REMOVE));
}

#[test]
fn the_key_notes_follow_rebinding() {
    let mut binds = Settings::default().shortcuts;
    for b in binds.iter_mut().filter(|b| b.action == "launcher") {
        b.keys = "Ctrl+Alt+space".into();
    }
    let mut s = built();
    show_keys(&mut s, &binds);
    assert_eq!(
        lines(&s, Page::Search, SEARCH_NOTE),
        ["Ctrl+Alt+Space opens a search box, which finds installed programs as you type their \
             names. The Start menu's search box follows these too."]
    );
    assert_eq!(lines(&s, Page::Switcher, FLIP_NOTE), ["Super+Tab shows them; Glass only."]);
    assert_eq!(
        lines(&s, Page::Switcher, OVERVIEW_NOTE),
        ["Super+W shows this desktop's windows side by side."]
    );
    assert_eq!(
        lines(&s, Page::Privacy, "clipboard_history"),
        ["Keep a &clipboard history (Super+V opens it)"]
    );
    show_keys(&mut s, &[]);
    assert_eq!(lines(&s, Page::Privacy, "clipboard_history"), ["Keep a &clipboard history"]);
    assert_eq!(
        lines(&s, Page::Search, SEARCH_NOTE),
        ["The search box finds installed programs as you type their names. The Start menu's \
             search box follows these too."]
    );
    assert_eq!(lines(&s, Page::Switcher, FLIP_NOTE), ["No key shows them; Glass only."]);
    assert_eq!(
        lines(&s, Page::Switcher, OVERVIEW_NOTE),
        ["Every window of this desktop side by side."]
    );
}

#[test]
fn desktop_names_go_in_apart_by_commas_and_come_back_entry_for_entry() {
    let p = Page::VirtualDesktops;
    let mut s = with(&Settings {
        desktop_names: vec!["Work".into(), "".into(), "Chat".into()],
        ..Settings::default()
    });
    assert_eq!(s.pages[p.index()].edit_text(DESKTOP_NAMES), "Work, , Chat");
    if let Some(Control::Edit { edit, .. }) =
        s.pages[p.index()].item_mut(DESKTOP_NAMES).map(|i| &mut i.control)
    {
        *edit = reprisekit::textedit::TextEdit::new(" Mail ,,Music, , ".to_string(), false);
    }
    let mut got = Settings::default();
    read_one(&s, DESKTOP_NAMES, &mut got);
    assert_eq!(got.desktop_names, ["Mail", "", "Music"]);
}

#[test]
fn the_desktop_names_rows_pin_their_pixels_in_every_look() {
    let row = Rect::new(46, 236, 332, 42);
    let mut pins = Vec::new();
    for names in [vec!["Work".to_string(), "Chat".into()], Vec::new()] {
        let mut f = virtual_desktops(Area::MIN);
        if let Some(Control::Edit { edit, .. }) = f.item_mut(DESKTOP_NAMES).map(|i| &mut i.control)
        {
            *edit = reprisekit::textedit::TextEdit::new(names.join(", "), false);
        }
        let h = row_pins(&f, row);
        pins.push(h);
    }
    let mut f = virtual_desktops(Area::MIN);
    for id in ["desktop_names_label", DESKTOP_NAMES, "desktop_names_note"] {
        f.set_enabled(id, false);
    }
    pins.push(row_pins(&f, row));
    check_rows("desktop_names_rows", &["named", "empty", "greyed"], &pins);
}

#[test]
fn the_wheel_on_desktop_row_pins_its_pixels_in_every_look() {
    let mut f = virtual_desktops(Area::MIN);
    let row = Rect::new(50, 212, 328, 17);
    let off = row_pins(&f, row);
    if let Some(Control::Check { checked, .. }) =
        f.item_mut("wheel_on_desktop").map(|i| &mut i.control)
    {
        *checked = true;
    }
    let on = row_pins(&f, row);
    f.set_enabled("wheel_on_desktop", false);
    let greyed = row_pins(&f, row);
    check_rows("wheel_on_desktop_row", &["off", "ticked", "greyed"], &[off, on, greyed]);
}

#[test]
fn use_virtual_desktops_takes_the_count_the_box_shows() {
    let one = Settings { desktops: 1, ..Settings::default() };
    let mut s = with(&one);
    let p = Page::VirtualDesktops;
    assert_eq!(s.pages[p.index()].checked("use_desktops"), Some(false));
    match &s.pages[p.index()].item("desktops").unwrap().control {
        Control::UpDown(u) => assert_eq!((u.value(), u.min, u.max), (4, 2, 16)),
        _ => panic!("an up-down"),
    }

    let mut got = one.clone();
    tick(&mut s, &mut got, p, "use_desktops", true);
    assert_eq!(got.desktops, 4, "ticked: the count the up-down shows");
    tick(&mut s, &mut got, p, "use_desktops", false);
    assert_eq!(got.desktops, 1, "unticked: one desktop");
}

#[test]
fn named_combos_show_labels_and_carry_values() {
    let want = Settings {
        switcher_style: "thumbnails".into(),
        desktop_animation: "slide-vertical".into(),
        ..Settings::default()
    };
    let s = with(&want);
    let shown = |page: Page, id: &str| match &s.pages[page.index()].item(id).unwrap().control {
        Control::Combo(c) => c.items[c.selected].text.clone(),
        _ => panic!("{id} is a combo"),
    };
    assert_eq!(shown(Page::Switcher, "switcher_style"), "Thumbnails");
    assert_eq!(shown(Page::VirtualDesktops, "desktop_animation"), "Slide vertically");
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);

    let odd = Settings { desktop_animation: "spin".into(), ..Settings::default() };
    let s = with(&odd);
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got.desktop_animation, "spin", "an unknown value survives");
}

#[test]
fn a_key_note_shows_an_ampersand_key_as_typed() {
    let binds = ["flip", "overview", "next-layout", "clipboard-history"]
        .map(|action| Shortcut::new("Super+ampersand", action, ""));
    let mut s = built();
    show_keys(&mut s, &binds);
    assert_eq!(lines(&s, Page::Switcher, FLIP_NOTE), ["Super+&& shows them; Glass only."]);
    assert_eq!(
        lines(&s, Page::Switcher, OVERVIEW_NOTE),
        ["Super+&& shows this desktop's windows side by side."]
    );
    assert_eq!(lines(&s, Page::Keyboard, KB_SWITCH_NOTE), ["Super+&& switches them."]);
    assert_eq!(
        lines(&s, Page::Privacy, "clipboard_history"),
        ["Keep a &clipboard history (Super+&& opens it)"]
    );
}

#[test]
fn the_taskbar_note_gives_the_height_the_text_size_grows_the_bar_to() {
    let note = |interface: &str, text_size: i64, taskbar_height: Option<i64>| {
        let mut s = Settings::for_interface(interface);
        s.interface = interface.into();
        s.text_size = text_size;
        s.taskbar_height = taskbar_height.unwrap_or(s.taskbar_height);
        lines(&with(&s), Page::Taskbar, "taskbar_height_note")
    };
    assert_eq!(note("blue", 100, None), ["At this text size the taskbar is 30 px tall."]);
    assert_eq!(note("blue", 150, None), ["At this text size the taskbar is 37 px tall."]);
    assert_eq!(note("classic", 150, Some(40)), ["At this text size the taskbar is 47 px tall."]);
}

#[test]
fn a_side_taskbars_size_box_holds_its_width() {
    let p = Page::Taskbar;
    let mut got = Settings { taskbar_height: 40, ..Settings::default() };
    let mut s = with(&got);
    let field = |s: &PropSheet, id: &str| match s.pages[p.index()].item(id).map(|i| &i.control) {
        Some(Control::UpDown(u)) => Some((u.value(), u.enabled)),
        _ => None,
    };
    assert_eq!(field(&s, "taskbar_height"), Some((40, true)));
    let size = rect(&s, p, "taskbar_height");
    got.taskbar_position = "left".into();
    follow(&mut s, &got);
    assert_eq!(field(&s, "taskbar_height"), None);
    assert_eq!(field(&s, "taskbar_side_width"), Some((0, true)));
    assert_eq!(rect(&s, p, "taskbar_side_width"), size);
    assert_eq!(
        lines(&s, p, "taskbar_height_note"),
        ["With 0, the interface decides how wide the taskbar is."]
    );
    if let Some(Control::UpDown(u)) =
        s.pages[p.index()].item_mut("taskbar_side_width").map(|i| &mut i.control)
    {
        u.set(120);
    }
    read_one(&s, "taskbar_side_width", &mut got);
    assert_eq!((got.taskbar_side_width, got.taskbar_height), (120, 40));
    let keys = keys_on(&s, p);
    for k in ["metrics.taskbar_height", "taskbar.side_width"] {
        assert!(keys.contains(&k.to_string()), "Restore Defaults takes {k}");
    }
    got.taskbar_position = "top".into();
    follow(&mut s, &got);
    assert_eq!(field(&s, "taskbar_height"), Some((40, true)));
}

#[test]
fn glass_small_icons_grey_the_height_box_at_the_small_bars_height() {
    let p = Page::Taskbar;
    let height = |s: &PropSheet| match &s.pages[p.index()].item("taskbar_height").unwrap().control {
        Control::UpDown(u) => (u.value(), u.enabled),
        _ => panic!("an up-down"),
    };
    let mut got = Settings::for_interface("glass");
    got.interface = "glass".into();
    let mut s = with(&got);
    let (label, units) = (rect(&s, p, "taskbar_height_label"), rect(&s, p, "taskbar_height_units"));
    let row = Rect::new(label.x, 44, units.right() - label.x, 20);
    assert_eq!(height(&s), (40, true));
    let lit = sheet_row_pins(&s, p, row);
    tick(&mut s, &mut got, p, "taskbar_small_icons", true);
    assert_eq!(height(&s), (30, false), "the box shows the bar's height and greys");
    check_rows("taskbar_height_box", &["own", "small icons"], &[lit, sheet_row_pins(&s, p, row)]);
    for id in ["taskbar_height_label", "taskbar_height", "taskbar_height_units"] {
        assert!(!enabled_on(&s, p, id), "{id}");
    }
    assert_eq!(
        lines(&s, p, "taskbar_height_note"),
        ["At this text size the taskbar is 30 px tall."]
    );
    assert_eq!(got.taskbar_height, 40, "the stored Height stays the look's own");
    tick(&mut s, &mut got, p, "taskbar_small_icons", false);
    assert_eq!(height(&s), (40, true));
    got.taskbar_height = 50;
    got.taskbar_small_icons = true;
    assert_eq!(height(&with(&got)), (50, true), "a Height of its own wins over small icons");
}

#[test]
fn the_taskbar_height_line_pins_its_pixels_in_every_look() {
    let row = Rect::new(20, 100, 358, 42);
    let pins = [100, 150].map(|text_size| {
        let s = Settings { text_size, ..Settings::default() };
        sheet_row_pins(&with(&s), Page::Taskbar, row)
    });
    check_rows("taskbar_height_line", &["100%", "150%"], &pins);
}

#[test]
fn the_taskbars_customize_button_stays_beside_its_row_on_a_wide_page() {
    let at = |w| super::super::desktop::taskbar(Area { w, ..Area::MIN });
    let button = |form: Form| form.item(TRAY_CUSTOMIZE).unwrap().rect;
    assert_eq!(button(at(1100)), button(at(Area::MIN.w)));
}

#[test]
fn the_display_rows_pin_their_pixels_in_every_look() {
    let rows = Rect::new(20, 199, 358, 35);
    let sheet = |all: bool| with(&Settings { taskbar_all_displays: all, ..Settings::default() });
    let all = sheet_row_pins(&sheet(true), Page::Taskbar, rows);
    let one = sheet_row_pins(&sheet(false), Page::Taskbar, rows);
    check_rows("taskbar_display_rows", &["all", "one"], &[all, one]);
}

#[test]
fn the_hidden_frame_rate_row_pins_its_pixels_in_every_look() {
    let row = Rect::new(20, 404, 358, 34);
    let mut f = window_behavior(Area::MIN);
    let unlimited = row_pins(&f, row);
    if let Some(Control::UpDown(u)) = f.item_mut("hidden_frame_rate").map(|i| &mut i.control) {
        u.set(30);
    }
    let capped = row_pins(&f, row);
    check_rows("hidden_frame_rate_row", &["0", "30"], &[unlimited, capped]);
}

#[test]
fn the_layouts_preview_draws_what_the_field_names_and_nothing_while_it_does_not_parse() {
    let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
    reprisekit::pins::fonts();
    let size = |text: &str, scale: i32| {
        snap_preview(&theme, text, scale).map(|c| (c.width, c.height, c.device_size()))
    };
    assert_eq!(size("", 1), Some((204, 25, (204, 25))), "the picker's own six");
    assert_eq!(size("1|1 2-1:2", 1), Some((68, 25, (68, 25))));
    assert_eq!(size("1|1 2-1:2", 2), Some((68, 25, (136, 50))));
    assert_eq!(size("1|1 2|x", 1), None);
    assert_eq!(size("1 1 1 1 1 1 1", 1), None, "seven layouts");
    use reprisekit::interface::Interface;
    let hash = reprisekit::pins::fnv;
    let pins: Vec<(String, u64)> = [Interface::Classic, Interface::Blue, Interface::Glass]
        .into_iter()
        .flat_map(|i| {
            let theme = reprisekit::interfaces::theme_for(i);
            [1, 2].map(|s| {
                let c = snap_preview(&theme.scaled(s), "1|1:2 1-1 2|1|1", s).unwrap();
                (format!("{i:?} x{s}"), hash(&c))
            })
        })
        .collect();
    pin("snap_layouts_preview", &pins);
}

#[test]
fn a_layout_that_does_not_parse_empties_the_preview_and_the_note_says_which_and_why() {
    let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
    reprisekit::pins::fonts();
    let mut f = window_behavior(Area::MIN);
    let note = |f: &Form| {
        let it = f.item("snap_layouts_note").unwrap();
        match &it.control {
            Control::Lines(l) => (it.rect, l.clone()),
            c => panic!("the note is lines, got {c:?}"),
        }
    };
    let preview = |f: &Form| match &f.item(SNAP_PREVIEW).unwrap().control {
        Control::Picture { canvas, .. } => canvas.is_some(),
        c => panic!("the preview is a picture, got {c:?}"),
    };
    let (hint_rect, hint) = note(&f);
    show_snap_preview(&mut f, &theme, "1|1 2|x", 1);
    assert!(!preview(&f), "nothing drawn while an entry does not parse");
    let (rect, lines) = note(&f);
    assert_eq!(lines, [r#"Layout 2 (2|x): "x" is not a size. A band's size is a number above 0."#]);
    let shown = f.item(SNAP_PREVIEW).unwrap().rect;
    assert_eq!(
        (rect.x, rect.right()),
        (shown.x, hint_rect.right()),
        "the reason runs from the preview's left to the note's right"
    );
    show_snap_preview(&mut f, &theme, "1|1 2|1", 1);
    assert!(preview(&f));
    assert_eq!(note(&f), (hint_rect, hint), "a fixed entry brings the hint back");
}

#[test]
fn the_window_behavior_page_reads_back_tabs_shaking_the_picker_the_bar_the_distance_the_layouts_and_the_hidden_rate()
 {
    let want = Settings {
        window_tabs: false,
        snap_picker: false,
        snap_bar: false,
        snap_layouts: "1|1 2-1:2".into(),
        snap_distance: 15,
        remember_windows: false,
        window_shake: true,
        title_double_click: "shade".into(),
        dim_inactive: 20,
        hidden_frame_rate: 10,
        ..Settings::default()
    };
    let s = with(&want);
    let p = &s.pages[Page::WindowBehavior.index()];
    match &p.item("title_double_click").unwrap().control {
        Control::Combo(c) => assert_eq!(c.items[c.selected].text, "Roll up"),
        _ => panic!("title_double_click is a combo"),
    }
    assert_eq!(p.checked("window_tabs"), Some(false));
    assert_eq!(p.checked("window_shake"), Some(true));
    assert_eq!(p.checked("snap_picker"), Some(false));
    assert_eq!(p.checked("snap_bar"), Some(false));
    let mut got = Settings::default();
    read_all(&s, &mut got);
    assert_eq!(got, want);
}

#[test]
fn the_switcher_preview_greys_with_thumbnails() {
    let enabled = |s: &PropSheet| match &s.pages[Page::Switcher.index()]
        .item("switcher_preview")
        .unwrap()
        .control
    {
        Control::Check { enabled, .. } => *enabled,
        _ => panic!("a check box"),
    };
    let mut want = Settings { switcher_style: "thumbnails".into(), ..Settings::default() };
    let mut s = with(&want);
    assert!(!enabled(&s), "thumbnails grey the preview check box");
    assert_eq!(s.pages[Page::Switcher.index()].checked("switcher_preview"), Some(true));
    want.switcher_style = "icons".into();
    follow(&mut s, &want);
    assert!(enabled(&s), "icons bring the preview check box back");
}

#[test]
fn the_program_results_list_pins_its_pixels_in_every_look() {
    use crate::providerpage::{LIST, Row, fill};
    let row = |name: &str, on, held| Row {
        id: name.to_lowercase(),
        name: name.into(),
        icon: None,
        on,
        held,
    };
    let rows =
        [row("Calculator", true, false), row("Characters", false, false), row("Files", true, true)];
    let mut page = search(Area::MIN);
    let list = page.item(LIST).unwrap().rect;
    let mut pins = Vec::new();
    for shown in [Some(&rows[..]), None, Some(&[][..])] {
        fill(&mut page, shown, Some(0));
        pins.push(row_pins(&page, list));
    }
    check_rows(
        "search_programs_list",
        &["ticked, unticked and held", "Loading...", "no program"],
        &pins,
    );
}

#[test]
fn the_window_rules_page_and_dialog_pin_their_pixels_in_every_look_at_both_scales() {
    use crate::ruledlg::{CLIENT, RuleDialog};
    use crate::rulespage;
    use crate::windowrules::Rule;
    let rules = [
        Rule {
            app_id: "foot".into(),
            size: Some([800, 600]),
            state: Some("maximized".into()),
            ..Rule::default()
        },
        Rule {
            app_id: "reprise.notepad".into(),
            title: Some("*.txt*".into()),
            desktop: Some(2),
            always_on_top: Some(true),
            ..Rule::default()
        },
    ];
    let both = |f: &Form, r: Rect| [row_pins_at(f, r, 1), row_pins_at(f, r, 2)];
    let page_rect = Rect::new(20, 40, 358, 392);
    let mut f = rulespage::page(Area::MIN);
    rulespage::fill(&mut f, &[], None);
    let mut rows = both(&f, page_rect).to_vec();
    rulespage::fill(&mut f, &rules, Some(1));
    rows.extend(both(&f, page_rect));
    let dialog = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    rows.extend(both(&RuleDialog::new(None, Vec::new()).form, dialog));
    let mut d = RuleDialog::new(Some(&rules[1]), vec!["DP-1".into(), "HDMI-A-1".into()]);
    let w = |id: &str, title: &str| (id.to_string(), title.to_string());
    d.offer_windows(vec![w("foot", "~"), w("reprise.notepad", "Untitled - Notepad")]);
    rows.extend(both(&d.form, dialog));
    let x1: Vec<_> = rows.iter().step_by(2).collect();
    for (i, r) in x1.iter().enumerate() {
        assert!(!x1[..i].contains(r), "state {i} draws apart from the ones before");
    }
    check_rows(
        "window_rules",
        &[
            "page empty x1",
            "page empty x2",
            "page listing x1",
            "page listing x2",
            "add dialog x1",
            "add dialog x2",
            "edit dialog x1",
            "edit dialog x2",
        ],
        &rows,
    );
}

#[test]
fn background_tabs_down_the_left_column_then_the_right() {
    use crate::backgroundpage::{BROWSE, EXTENSIONS, MODE, USE_FOR, WALLPAPER};
    let mut s = with(&Settings::default());
    assert_eq!(
        tab_order(&mut s, Page::Background),
        [
            "documents",
            "computer",
            "home",
            "desktop_icons",
            EXTENSIONS,
            MODE,
            WALLPAPER,
            BROWSE,
            "background",
            USE_FOR,
            "widget_clock",
            "widget_calendar",
            "widget_meter",
            WATER,
        ]
    );
}

#[test]
fn background_opens_on_the_background_combo() {
    use crate::backgroundpage::MODE;
    let mut s = with(&Settings::default());
    let bg = Page::Background.index();
    let at = |s: &PropSheet| s.pages[bg].focus().map(|i| s.pages[bg].items[i].id);
    assert_eq!(at(&s), Some(MODE));
    s.set_open(Page::Mouse.index());
    s.set_open(bg);
    assert_eq!(at(&s), Some(MODE));
}
