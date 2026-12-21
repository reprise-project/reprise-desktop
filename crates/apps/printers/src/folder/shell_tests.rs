use super::*;
use crate::cups::{Job, JobState};
use crate::folder::tests::printer;
use repriseapp::{BTN_LEFT, Mods};
use reprisekit::controls::commandbar::Hit as BarHit;
use reprisekit::controls::navrow::Focus;
use reprisekit::glass::Mode;
use reprisekit::pins::fnv;
use reprisekit::textedit::TextEdit;

fn theme(mode: Mode) -> reprisekit::theme::Theme {
    let g = reprisekit::glass::Settings {
        mode,
        ..Default::default()
    };
    let i = reprisekit::interface::Interface::Glass;
    reprisekit::interfaces::theme_with(i, reprisekit::blue::Variant::Blue, false, &g)
}

fn glass(mode: Mode) -> Ctx {
    let mut ctx = crate::tests::test_ctx(CLIENT);
    ctx.theme = theme(mode);
    ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
    ctx
}

fn blue() -> Ctx {
    let mut ctx = crate::tests::test_ctx(CLIENT);
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    ctx
}

/// Inkjet, the default; Laser, paused with a held document; Label Maker, with no model or
/// location.
fn snapshot() -> Snapshot {
    let mut paused = printer("Laser");
    paused.state = PrinterState::Stopped;
    paused.reasons = vec!["paused".into()];
    let label = Printer {
        location: String::new(),
        make_model: String::new(),
        ..printer("Label Maker")
    };
    Snapshot {
        running: true,
        printers: vec![printer("Inkjet"), paused, label],
        default: Some("Inkjet".into()),
        jobs: vec![Job {
            id: 4,
            printer: "Laser".into(),
            owner: "ann".into(),
            state: JobState::Held,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn folder_for(s: &Snapshot, ctx: &Ctx) -> Folder {
    let mut f = Folder::new();
    f.user = "ann".into();
    f.follow_look(s, ctx);
    f.refresh(s, None);
    f
}

fn folder(ctx: &Ctx) -> Folder {
    folder_for(&snapshot(), ctx)
}

fn labels(f: &Folder) -> Vec<(String, bool)> {
    (f.shell.cmdbar.bar.left.iter())
        .map(|i| (i.label.clone(), i.enabled))
        .collect()
}

fn shown(f: &Folder) -> Vec<String> {
    labels(f).into_iter().map(|(l, _)| l).collect()
}

fn select(f: &mut Folder, i: Option<usize>) {
    f.list.view.selection.set_only(i);
    f.set_pane(&snapshot());
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn press(x: i32, y: i32) -> PointerInput {
    PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    }
}

fn release(x: i32, y: i32) -> PointerInput {
    PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: Mods::default(),
    }
}

fn click(f: &mut Folder, r: Rect, s: &Snapshot, ctx: &Ctx) -> Option<Outcome> {
    let (x, y) = mid(r);
    f.shell_pointer(&press(x, y), s, ctx);
    f.shell_pointer(&release(x, y), s, ctx).0
}

fn key(sym: u32, mods: Mods, utf8: Option<&str>) -> KeyInput {
    KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods,
        edit: reprisekit::textedit::key_for(sym, mods.ctrl, mods.shift, utf8),
    }
}

fn plain(sym: u32) -> KeyInput {
    key(sym, Mods::default(), None)
}

fn ctrl(ch: char) -> KeyInput {
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    key(ch as u32, mods, None)
}

fn typed(ch: char) -> KeyInput {
    let s = ch.to_string();
    key(ch as u32, Mods::default(), Some(&s))
}

fn crumbs(f: &Folder, ctx: &Ctx) -> reprisekit::controls::breadcrumb::Layout {
    let sl = f.shell_layout(ctx).unwrap();
    let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
    f.shell.nav.row.crumbs_layout(&sl.nav, &ctx.text, px, &cm)
}

#[test]
fn glass_stacks_the_nav_row_the_command_bar_the_list_and_the_details_pane() {
    let ctx = glass(Mode::Light);
    let f = folder(&ctx);
    let sl = f.shell_layout(&ctx).expect("Glass takes the shell layout");
    assert_eq!(sl.nav.row.y, 0);
    assert!(
        sl.command.y > sl.nav.row.bottom(),
        "the closing line between"
    );
    assert_eq!(sl.list.y, sl.command.bottom());
    assert_eq!(sl.details.bottom(), CLIENT.1);
    assert_eq!(sl.list.bottom(), sl.details.y);
    let (pane, list) = f.layout(&ctx);
    assert_eq!((pane.width, list), (0, sl.list), "no task pane");
    assert!(Folder::bare_caption(&ctx.theme));
    let names: Vec<&str> = (f.shell.nav.row.crumbs.crumbs.iter())
        .map(|c| c.label.as_str())
        .collect();
    assert_eq!(names, ["Control Panel", "Devices", "Printers"]);
    assert!(
        f.shell_layout(&blue()).is_none(),
        "Blue keeps the task pane"
    );
    assert!(!Folder::bare_caption(&blue().theme));
}

#[test]
fn the_commands_follow_the_selection() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    assert_eq!(shown(&f), ["Organize", "Add a printer"]);
    assert_eq!(f.shell.details.facts.title, "Printers");
    assert_eq!(f.shell.details.facts.subtitle, "3 items");
    select(&mut f, Some(0));
    assert_eq!(
        labels(&f)[1..],
        [
            ("Add a printer".to_string(), true),
            ("See what's printing".to_string(), true),
            ("Pause printing".to_string(), true),
            ("Cancel all documents".to_string(), false),
            ("Share".to_string(), true),
        ]
    );
    let d = &f.shell.details.facts;
    assert_eq!(
        (d.title.as_str(), d.subtitle.as_str()),
        ("Inkjet", "Default printer")
    );
    select(&mut f, Some(1));
    assert_eq!(
        shown(&f)[2..],
        [
            "See what's printing",
            "Set as default printer",
            "Resume printing",
            "Cancel all documents",
            "Share"
        ]
    );
    let d = &f.shell.details.facts;
    assert_eq!((d.title.as_str(), d.subtitle.as_str()), ("Laser", "Paused"));
    let rows: Vec<(&str, &str)> = (d.rows.iter())
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Status:", "Paused"),
            ("Documents:", "1"),
            ("Model:", "Generic IPP Everywhere"),
            ("Location:", "Office")
        ]
    );
    select(&mut f, Some(2));
    let names: Vec<&str> = (f.shell.details.facts.rows.iter())
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(
        names,
        ["Status:", "Documents:"],
        "no empty model or location"
    );
}

#[test]
fn a_selected_scanner_fills_the_details_pane_and_the_summary_counts_the_scanners() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let tester = |n: u32| repriseapp::scan::Device {
        name: format!("test:{n}"),
        vendor: "Noname".into(),
        model: "frontend-tester".into(),
        kind: "virtual device".into(),
    };
    f.set_scanners(vec![tester(0), tester(1)], &snapshot());
    select(&mut f, None);
    let d = &f.shell.details.facts;
    assert_eq!(
        (d.title.as_str(), d.subtitle.as_str()),
        ("Printers", "5 items")
    );
    select(&mut f, Some(4));
    let d = &f.shell.details.facts;
    assert_eq!(
        (d.title.as_str(), d.subtitle.as_str()),
        ("frontend-tester (test:1)", "virtual device")
    );
    let rows: Vec<(&str, &str)> = (d.rows.iter())
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();
    assert_eq!(rows, [("Model:", "frontend-tester"), ("Device:", "test:1")]);
}

#[test]
fn a_command_runs_on_its_printer_and_organize_renames_it_in_place() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(1));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    assert_eq!(
        click(&mut f, cl.items[2].main, &s, &ctx),
        Some(Outcome::Open("Laser".into()))
    );
    let (x, y) = mid(cl.items[0].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some(), "Organize opens on the press");
    let step = (f.popup.as_mut().unwrap()).press(x, sl.command.bottom() + 8, &ctx);
    assert_eq!(f.popup_step(step), Outcome::Redraw);
    assert_eq!(
        f.list.view.edit.as_ref().map(|(i, e)| (*i, e.text())),
        Some((1, "Laser"))
    );
    assert_eq!(f.shell.cmdbar.bar.pressed, None, "Organize lets go");
    assert_eq!(f.shell.focus, Part::List);
    let acts: Vec<bool> = organize(None, Default::default())
        .iter()
        .map(|(_, a)| a.is_some())
        .collect();
    assert_eq!(acts, [false; 3], "with nothing selected Organize is greyed");
}

#[test]
fn commands_and_organize_rows_that_ask_for_an_administrator_wear_the_shield() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let pkexec = cups::Prompts {
        any: true,
        set_default: false,
        cancel_all: true,
    };
    f.shield(pkexec, &s);
    select(&mut f, Some(1));
    let shielded = |f: &Folder| -> Vec<String> {
        (f.shell.cmdbar.bar.left.iter())
            .filter(|i| i.shield)
            .map(|i| i.label.clone())
            .collect()
    };
    assert_eq!(
        shielded(&f),
        ["Add a printer", "Resume printing", "Cancel all documents"],
        "the account sets its own default"
    );
    let helper = cups::Prompts {
        any: true,
        set_default: true,
        cancel_all: false,
    };
    let cancel_all = "Cancel all documents".to_string();
    f.shield(helper, &s);
    assert!(!shielded(&f).contains(&cancel_all), "the account's own");
    f.user = "bob".into();
    f.shield(helper, &s);
    assert!(shielded(&f).contains(&cancel_all), "ann's document");
    let organize: Vec<(String, bool)> = (organize(Some("Laser"), pkexec).into_iter())
        .filter_map(|(row, _)| match row {
            MenuItem::Entry { label, shield, .. } => Some((label, shield)),
            _ => None,
        })
        .collect();
    let organize: Vec<(&str, bool)> = (organize.iter()).map(|(l, s)| (l.as_str(), *s)).collect();
    assert_eq!(
        organize,
        [("Rename", true), ("Delete", true), ("Properties", false)]
    );
    f.shield(cups::Prompts::default(), &s);
    assert!(!f.shell.cmdbar.bar.left.iter().any(|i| i.shield));
}

#[test]
fn control_panel_opens_settings_and_the_crumbs_refresh_refreshes() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let bl = crumbs(&f, &ctx);
    let settings: Vec<OsString> = vec!["reprise-settings".into()];
    assert_eq!(
        click(&mut f, bl.segments[0].button, &s, &ctx),
        Some(Outcome::Spawn(settings))
    );
    let heading = click(&mut f, bl.segments[1].button, &s, &ctx);
    assert!(
        matches!(&heading, Some(Outcome::Spawn(a)) if a[0] == "reprise-settings"),
        "{heading:?}"
    );
    let me = click(&mut f, bl.segments[2].button, &s, &ctx);
    assert_eq!(me, Some(Outcome::Redraw), "this window stays");
    assert_eq!(click(&mut f, bl.refresh, &s, &ctx), Some(Outcome::Refresh));
    assert_eq!(f.key(&plain(keysym::F5), &s, &ctx), Outcome::Refresh);
    let (x, y) = mid(bl.segments[0].chevron);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some(), "the headings");
    f.popup_step(Step::Closed);
    assert_eq!(f.shell.nav.row.crumbs.open_menu, None);
}

#[test]
fn the_search_keeps_the_printers_named_by_its_text_and_esc_brings_them_back() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(1));
    assert_eq!(f.key(&ctrl('e'), &s, &ctx), Outcome::Redraw);
    assert_eq!(f.shell.nav.focus(), Some(Focus::Search));
    for ch in "LAS".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    assert_eq!(f.names, ["Laser"]);
    assert_eq!(
        f.list.selected(),
        Some(0),
        "the selection keeps its printer"
    );
    assert_eq!(f.shell.details.facts.title, "Laser");
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(f.names.len(), 3);
    assert_eq!(f.list.selected(), Some(1));
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(
        f.shell.focus,
        Part::List,
        "the list takes the keyboard back"
    );
}

#[test]
fn a_search_with_no_hits_says_so_until_it_finds_one() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    f.key(&ctrl('e'), &s, &ctx);
    for ch in "ZZ".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    assert!(f.names.is_empty());
    let note = f.list.view.note.as_deref();
    assert_eq!(note, Some("No items match your search."));
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(f.list.view.note, None);
}

#[test]
fn tab_walks_the_nav_row_the_command_bar_and_the_list() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let tab = plain(keysym::TAB);
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.nav.focus(), Some(Focus::Address));
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.nav.focus(), Some(Focus::Search));
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.focus, Part::Commands);
    assert_eq!(f.shell.cmdbar.bar.focus, Some(BarHit::Item(0)));
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.focus, Part::List);
    assert!(!f.shell.cmdbar.focused());
    let mut back = plain(keysym::ISO_LEFT_TAB);
    back.mods.shift = true;
    f.key(&back, &s, &ctx);
    assert_eq!(f.shell.focus, Part::Commands);
}

#[test]
fn a_refresh_keeps_an_open_menu_on_its_printer_and_closes_it_when_the_printer_goes() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let mut s = snapshot();
    select(&mut f, Some(1));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[0].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    s.printers.remove(0);
    f.refresh(&s, None);
    assert!(f.popup.is_some(), "Laser is still there");
    s.printers.retain(|p| p.name != "Laser");
    f.refresh(&s, None);
    assert!(f.popup.is_none(), "Laser went");
    assert_eq!(f.shell.cmdbar.bar.pressed, None);
}

#[test]
fn glass_to_blue_and_back_closes_menus_and_keeps_the_selection_and_the_list_focus() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(2));
    f.key(&plain(keysym::F4), &s, &ctx);
    assert!(f.shell.nav.row.crumbs.editing());
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[0].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some());
    let blue = blue();
    assert!(f.follow_look(&s, &blue));
    assert!(f.popup.is_none(), "the menu closes");
    assert!(!f.shell.nav.row.crumbs.editing(), "the edit ends");
    assert_eq!(f.selected_name(), Some("Label Maker"));
    assert_eq!(f.shell.focus, Part::List);
    assert!(f.layout(&blue).0.width > 0, "the task pane is back");
    assert!(f.follow_look(&s, &ctx));
    assert_eq!(f.selected_name(), Some("Label Maker"));
    assert_eq!(f.shell.cmdbar.bar.pressed, None);
}

#[test]
fn a_name_with_a_newline_and_a_direction_override_stays_in_its_row_and_pane() {
    let ctx = glass(Mode::Light);
    let mut s = snapshot();
    let odd = "Work\nLaser \u{202E}nip";
    s.printers.push(printer(odd));
    let mut f = folder_for(&s, &ctx);
    f.list.view.selection.set_only(Some(3));
    f.set_pane(&s);
    assert_eq!(f.shell.details.facts.title, odd);
    let crumbs: Vec<&str> = (f.shell.nav.row.crumbs.crumbs.iter())
        .map(|c| c.label.as_str())
        .collect();
    assert!(
        crumbs.iter().all(|c| !c.contains("Work")),
        "crumbs never show it"
    );
    let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
    f.draw(&mut c, &ctx);
    f.shell.nav.row.search.edit = TextEdit::new("work", false);
    f.filter(&s);
    assert_eq!(f.names, [odd], "the search finds it by its name");
    assert_eq!(f.list.selected(), Some(0));
}

#[test]
fn with_cups_down_the_list_says_why_and_only_add_a_printer_shows_greyed() {
    let ctx = glass(Mode::Light);
    let s = Snapshot::default();
    let f = folder_for(&s, &ctx);
    assert_eq!(labels(&f), [("Add a printer".to_string(), false)]);
    let title = "The printing service (CUPS) is not running";
    assert_eq!(f.shell.details.facts.title, title);
    let sl = f.shell_layout(&ctx).unwrap();
    let lines: Vec<String> = (f.down_lines(sl.list, &ctx).into_iter())
        .map(|(r, t, _)| {
            assert!(sl.list.contains(r.x, r.y), "{r:?} in the list");
            String::from(t)
        })
        .collect();
    assert_eq!(lines.first().map(String::as_str), Some(title));
    assert!(
        lines.iter().any(|l| l.starts_with("Install cups")),
        "{lines:?}"
    );
    let mut tree = Tree::window("Printers", CLIENT);
    f.access(&mut tree, &ctx);
    assert!(format!("{tree:?}").contains("Install cups"));
}

fn alt(ch: char) -> KeyInput {
    let mods = Mods {
        alt: true,
        ..Mods::default()
    };
    key(ch as u32, mods, Some(&ch.to_string()))
}

#[test]
fn after_enter_in_the_address_the_arrows_move_the_selection() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(0));
    f.key(&alt('d'), &s, &ctx);
    assert_eq!(f.part(), Part::Nav);
    for ch in "nowhere".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    let enter = f.key(&plain(keysym::RETURN), &s, &ctx);
    assert_eq!(
        enter,
        Outcome::NotFound("nowhere".into()),
        "an unknown name opens nothing"
    );
    assert_eq!(f.part(), Part::List);
    f.key(&plain(keysym::DOWN), &s, &ctx);
    assert_eq!(f.list.selected(), Some(1));
}

#[test]
fn ctrl_v_in_the_search_pastes_and_filters() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    f.key(&ctrl('e'), &s, &ctx);
    assert!(f.clipboard(&ctrl('v'), &ctx).paste);
    assert_eq!(f.paste("label\nmore", &s), Outcome::Redraw);
    assert_eq!(f.names, ["Label Maker"]);
}

#[test]
fn alt_o_opens_organize() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(0));
    f.key(&alt('o'), &s, &ctx);
    assert!(f.popup.is_some());
    assert!(
        f.shell.cmdbar.menu_open(),
        "Alt+O holds Organize as a click does"
    );
    f.draw(&mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32), &ctx);
    assert!(
        f.list.view.inactive,
        "the selection greys while Organize's menu is open"
    );
}

#[test]
fn a_held_command_lets_go_when_a_refresh_changes_the_commands() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let mut s = snapshot();
    select(&mut f, Some(1));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[2].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.shell.cmdbar.bar.pressed.is_some());
    s.printers.remove(1);
    f.refresh(&s, None);
    assert_eq!(f.shell.cmdbar.bar.pressed, None);
    let (out, _) = f.shell_pointer(&release(x, y), &s, &ctx);
    assert!(
        matches!(out, None | Some(Outcome::None | Outcome::Redraw)),
        "the release runs nothing: {out:?}"
    );
}

/// The window in each pinned state, light and dark, scale 1 and 2.
fn states() -> Vec<(String, Canvas)> {
    let min_w = |ctx: &Ctx| Folder::min_width(ctx).expect("Glass");
    type Set = fn(&mut Folder, &Snapshot);
    let states: [(&str, bool, Set); 6] = [
        ("selected", false, |f, s| {
            f.list.view.selection.set_only(Some(1));
            f.set_pane(s);
        }),
        ("none", false, |_, _| {}),
        ("command hot", false, |f, s| {
            f.list.view.selection.set_only(Some(0));
            f.set_pane(s);
            f.shell.cmdbar.bar.hot = Some(BarHit::Item(2));
        }),
        ("folded", true, |f, s| {
            f.list.view.selection.set_only(Some(1));
            f.set_pane(s);
        }),
        ("search", false, |f, s| {
            f.shell.nav.set_focus(Some(Focus::Search));
            f.shell.nav.row.search.edit = TextEdit::new("las", false);
            f.filter(s);
        }),
        ("cups down", false, |f, _| {
            f.refresh(&Snapshot::default(), None)
        }),
    ];
    let s = snapshot();
    let mut out = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        for scale in [1, 2] {
            for (name, narrow, set) in states {
                let mut ctx = glass(mode);
                if narrow {
                    ctx.size.0 = min_w(&ctx);
                }
                let mut f = folder(&ctx);
                f.keyboard(true);
                set(&mut f, &s);
                f.fit_columns(&ctx);
                let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, scale);
                f.draw(&mut c, &ctx);
                out.push((format!("{name} {mode:?} {scale}"), c));
            }
        }
    }
    out
}

#[test]
fn the_glass_folder_pins_per_state() {
    reprisekit::pins::fonts();
    let got: Vec<(String, u64)> = states().iter().map(|(k, c)| (k.clone(), fnv(c))).collect();
    let dir = reprisekit::crate_dir!().join("tests/pins");
    reprisekit::pins::check_file(&dir.join("shell.txt"), &got);
}

#[test]
fn at_a_narrow_width_the_commands_fold_into_more() {
    let mut ctx = glass(Mode::Light);
    ctx.size.0 = Folder::min_width(&ctx).unwrap();
    let mut f = folder(&ctx);
    select(&mut f, Some(1));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    assert!(cl.more.is_some(), "» holds the rest");
    assert!(!f.shell.cmdbar.folded(&cl).is_empty());
}

/// At every text size the window's opening width shows the last crumb whole and every command
/// the bar shows keeps its whole label.
#[test]
fn the_crumbs_and_the_commands_fit_at_every_text_size() {
    let over = reprisekit::interfaces::overflows(|i, theme, _| {
        if i != reprisekit::interface::Interface::Glass {
            return Vec::new();
        }
        let mut ctx = crate::tests::test_ctx(theme.text.size(CLIENT));
        ctx.theme = theme.clone();
        ctx.text = reprisekit::text::TextRenderer::load(&theme.fonts).into();
        let text = &*ctx.text.clone();
        let mut f = folder(&ctx);
        select(&mut f, Some(1));
        let sl = f.shell_layout(&ctx).unwrap();
        let px = theme.fonts.size_px;
        let mut over = Vec::new();
        let bl = (f.shell.nav.row).crumbs_layout(&sl.nav, text, px, &theme.controls());
        if bl.folded > 0 {
            over.push(("crumbs".to_string(), "folded", bl.folded as i32));
        }
        let cl = f.cmdbar_layout(sl.command, &ctx);
        for (item, slot) in f.shell.cmdbar.bar.left.iter().zip(&cl.items) {
            let by = text.measure(&item.label, false, px) - slot.main.width;
            if by > 0 {
                over.push((item.label.clone(), "command", by));
            }
        }
        over
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// Writes `target/printers-glass-*.png` for eyeballing; run with `--ignored`.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_glass_folder_preview() {
    for (name, c) in states() {
        let name = name.to_lowercase().replace(' ', "-");
        reprisekit::raster::write_preview(&c, &format!("printers-glass-{name}.png"));
    }
}

#[test]
fn a_typed_address_that_names_nothing_asks_for_the_cannot_find_box() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let l = f.shell.nav.layout(&ctx);
    let mut go = |t: &str| f.nav_out(nav::Out::Go(t.into()), &l, &s, &ctx);
    assert_eq!(go("zzz"), Outcome::NotFound("zzz".into()));
    assert!(matches!(go("Mouse"), Outcome::Spawn(_)), "a page opens");
    assert_eq!(go(""), Outcome::Redraw, "blank text is no address");
}

#[test]
fn a_search_pick_is_offered_on_shift_up_and_a_middle_click_pastes_and_filters() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    f.key(&ctrl('e'), &s, &ctx);
    for ch in "las".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    f.key(&key(keysym::HOME, shift, None), &s, &ctx);
    f.key_up(&plain(keysym::SHIFT_L));
    let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
    assert_eq!(offered.as_deref(), Some("las"));
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(f.shell.nav.focus(), None);
    let search = f.shell_layout(&ctx).unwrap().nav.search;
    let middle = PointerInput::Press {
        x: search.x + 4,
        y: search.y + search.height / 2,
        button: repriseapp::BTN_MIDDLE,
        time: 0,
        mods: Mods::default(),
    };
    assert!(f.shell_pointer(&middle, &s, &ctx).0.is_some());
    assert_eq!(f.shell.nav.focus(), Some(Focus::Search));
    assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
    assert_eq!(f.paste("label", &s), Outcome::Redraw);
    assert_eq!(f.names, ["Label Maker"]);
}

#[test]
fn a_name_edit_ask_nobody_answered_does_not_take_the_next_search_paste() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(0));
    f.begin_rename();
    let mut paste = ctrl('v');
    paste.edit = Some(reprisekit::textedit::EditKey::Paste);
    assert!(
        f.clipboard(&paste, &ctx).paste,
        "the box asks, and nothing answers"
    );
    f.key(&plain(keysym::RETURN), &s, &ctx);
    assert!(!f.editing());
    let search = f.shell_layout(&ctx).unwrap().nav.search;
    let middle = PointerInput::Press {
        x: search.x + 4,
        y: search.y + search.height / 2,
        button: repriseapp::BTN_MIDDLE,
        time: 0,
        mods: Mods::default(),
    };
    assert!(f.shell_pointer(&middle, &s, &ctx).0.is_some());
    assert_eq!(f.paste("label", &s), Outcome::Redraw);
    assert_eq!(f.names, ["Label Maker"], "the search took the answer");
}

#[test]
fn a_task_pane_held_under_blue_lets_go_when_the_look_turns_glass() {
    let (blue, ctx, s) = (blue(), glass(Mode::Light), snapshot());
    let mut f = folder(&blue);
    select(&mut f, Some(0));
    f.key(&plain(keysym::TAB), &s, &blue);
    assert!(f.pane.focus.is_some(), "Tab under Blue takes the task pane");
    assert!(f.follow_look(&s, &ctx));
    assert_eq!(f.pane.focus, None);
    f.key(&plain(keysym::DOWN), &s, &ctx);
    assert_ne!(
        f.list.selected(),
        Some(0),
        "Down under Glass moves the list off its first row"
    );
}
