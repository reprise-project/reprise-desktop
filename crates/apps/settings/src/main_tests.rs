use super::*;
use crate::permissions::{Held, Kind, by_id, by_token, permission_answers};
use repriseapp::{BTN_LEFT, BTN_RIGHT, Extended, KeyInput, Mods, PointerInput};
use repriseconf::pages::Hit;
use reprisekit::classic::widgets::BarHit;
use reprisekit::controls::{form, listview, pagelist, propsheet};
use reprisekit::frame::{Chrome, FrameGeometry};
use reprisekit::interface::Interface;
use reprisekit::textedit::keysym;
use reprisekit::theme::FontConfig;
use std::sync::atomic::Ordering;

#[path = "main_tests/arguments.rs"]
mod arguments;
#[path = "main_tests/background.rs"]
mod background;
#[path = "main_tests/config_file.rs"]
mod config_file;
#[path = "main_tests/dead_home.rs"]
mod dead_home;
#[path = "main_tests/display.rs"]
mod display;
#[path = "main_tests/keyboard.rs"]
mod keyboard;
#[path = "main_tests/navrow.rs"]
mod navrow;
#[path = "main_tests/page_controls.rs"]
mod page_controls;
#[path = "main_tests/privacy.rs"]
mod privacy;
#[path = "main_tests/programs.rs"]
mod programs;
#[path = "main_tests/proxy_page.rs"]
mod proxy_page;
#[path = "main_tests/search.rs"]
mod search;
#[path = "main_tests/shortcuts.rs"]
mod shortcuts;
#[path = "main_tests/sizes.rs"]
mod sizes;
#[path = "main_tests/text_fit.rs"]
mod text_fit;

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "reprise-settings-main-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("temp dir");
    p
}

fn app(tag: &str) -> SettingsApp {
    SettingsApp::open(tmp(tag).join("config.toml"), "us".into())
}

/// Takes the writes on home the loop left out until all have landed.
pub(super) fn writes_landed(a: &mut SettingsApp) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while a.writes.pending() {
        assert!(std::time::Instant::now() < until, "the writes never landed");
        a.take_writes();
        std::thread::yield_now();
    }
}

/// Two Startup entries and no keyboard layout registry, whatever the machine has installed.
fn sample_startup(app: &mut SettingsApp) {
    app.xkb.clear();
    app.layouts_changed(None);
    let entry = |id: &str, name: &str, exec: &str| reprisefs::autostart::Entry {
        id: id.into(),
        name: name.into(),
        exec: exec.into(),
        exec_line: exec.into(),
        hidden: false,
        only_show_in: Vec::new(),
        not_show_in: Vec::new(),
        try_exec: None,
        path: None,
        terminal: false,
        under_systemd: false,
        user: true,
        stand_in: false,
    };
    app.entries = vec![
        entry("notes.desktop", "Notes", "reprise-notes"),
        entry("sync.desktop", "File Sync", "/usr/bin/sync-daemon"),
    ];
    app.applied_checks = vec![true; 2];
    app.show_startup(&[]);
}

pub(super) fn test_ctx() -> Ctx {
    Ctx::new(
        Theme::default(),
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size((10, 10))
}

const MAIN: WinId = repriseapp::MAIN;

/// `fail(reason)` as the host carries it out: the error box maps modal over the windows no modal
/// child gated, which close their popups and let go of the pointer. Every window here sits over
/// the main one, so the newest modal child gates all the others.
fn fail_under_box(a: &mut SettingsApp, ctx: &Ctx, reason: &str) {
    let kids = a.children();
    let free: Vec<WinId> = match kids.iter().rev().find(|c| c.modal) {
        Some(m) => vec![m.id],
        None => std::iter::once(MAIN)
            .chain(kids.iter().map(|c| c.id))
            .collect(),
    };
    a.fail(reason);
    assert!(
        a.children().iter().any(|c| a.error.owns(c.id) && c.modal),
        "the error box is modal"
    );
    for win in free {
        repriseapp::cover(a, win, ctx);
    }
}

/// Closes the error box from its frame.
fn close_box(a: &mut SettingsApp, ctx: &mut Ctx) {
    let win = a.error.win().expect("the error box");
    a.event(win, Event::CloseRequest, ctx);
    assert!(!a.error.is_shown(), "the error box closed");
}

fn page_request(name: &str) -> instance::Request {
    instance::Request {
        action: Some((PAGE_ACTION.into(), vec![name.into()])),
        handoff: Default::default(),
    }
}

/// A left press at `time` on side list row `row`, found by walking down the list's body, in a
/// window that shows the whole sheet.
fn press_side_row(a: &mut SettingsApp, ctx: &mut Ctx, row: usize, time: u32) {
    ctx.size = (1920, 1080);
    let (list, rect, _) = a.side_list().expect("a page with a side list");
    let lay = listview::layout(list, rect, &ctx.forms().controls());
    let x = lay.body.x + 8;
    let y = (lay.body.y..lay.body.bottom())
        .find(|&y| list.hit(&lay, x, y) == listview::Hit::Row(row))
        .expect("the row is on screen");
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time,
        mods: Mods::default(),
    };
    a.event(MAIN, Event::Pointer(press), ctx);
}

/// A key press of `sym` with `mods`, typing `text` when it types, as the window reads it.
fn key_input(sym: u32, mods: Mods, text: Option<&str>) -> KeyInput {
    KeyInput {
        sym,
        utf8: text.map(str::to_string),
        mods,
        edit: reprisekit::textedit::key_for(sym, mods.ctrl, mods.shift, text),
    }
}

fn ctrl(ch: u8) -> KeyInput {
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    key_input(u32::from(ch), mods, None)
}

fn typed(a: &mut SettingsApp, ctx: &mut Ctx, text: &str) {
    a.event(
        MAIN,
        Event::Key(key_input(0, Mods::default(), Some(text))),
        ctx,
    );
}

fn press_key(a: &mut SettingsApp, ctx: &Ctx, sym: u32, mods: Mods) {
    a.key(key_input(sym, mods, None), &ctx.forms().controls());
}

fn plain_key(a: &mut SettingsApp, ctx: &Ctx, sym: u32) {
    press_key(a, ctx, sym, Mods::default());
}

fn tab(a: &mut SettingsApp, ctx: &Ctx, back: bool) {
    let mods = Mods {
        shift: back,
        ..Mods::default()
    };
    press_key(a, ctx, keysym::TAB, mods);
}

/// Which of the search field, a side list, the page list and a page control hold the keyboard.
fn holders(a: &SettingsApp) -> [bool; 4] {
    [
        a.sheet.search_focused,
        a.list_focus || a.shortcuts_focus || a.types_focus || a.permissions_focus,
        a.sheet.tabs.focused,
        a.sheet.open().focus().is_some(),
    ]
}
const SIDE_LIST: [bool; 4] = [false, true, false, false];
const PAGE: [bool; 4] = [false, false, false, true];

fn remote_read(a: &mut SettingsApp, remote: remotehost::Remote, failed: Option<String>) {
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(remotehost::Reading { remote, failed }).unwrap();
    a.remote_job = Some(rx);
    assert!(a.remote_done());
}

fn focused_id(a: &SettingsApp) -> Option<&'static str> {
    let page = a.sheet.open();
    page.focus().map(|f| page.items[f].id)
}

/// A left press on `page`'s row of the page list, in a window that shows the whole sheet.
fn press_page_row(a: &mut SettingsApp, ctx: &mut Ctx, page: Page) {
    ctx.size = (1920, 1080);
    a.event(MAIN, Event::Resized, ctx);
    let px = a.sheet.open().units().px(ctx.theme.fonts.size_px);
    let inner = a
        .sheet
        .layout(&ctx.text, px)
        .list
        .expect("a page list")
        .inner;
    let x = inner.x + 20;
    let y = (inner.y..inner.bottom())
        .find(|&y| a.sheet.hit(x, y, &ctx.text, px) == Some(propsheet::Hit::Tab(page.index())))
        .expect("the page's row shows");
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    a.event(MAIN, Event::Pointer(press), ctx);
}

/// Ctrl+F, then `query` typed into the search field.
fn find(a: &mut SettingsApp, ctx: &mut Ctx, query: &str) {
    a.event(MAIN, Event::Key(ctrl(b'f')), ctx);
    assert!(a.sheet.search_focused);
    typed(a, ctx, query);
}

/// Themes list by `Name`, else their folder; a cursor theme's index and a folder without one stay
/// out, a theme in an earlier root hides the later copy, and two of one name show their folders.
#[test]
fn icon_themes_list_by_name_only_those_holding_icons() {
    let user = tmp("icon-themes-user");
    let system = tmp("icon-themes-system");
    let index = |root: &Path, id: &str, text: &str| {
        std::fs::create_dir_all(root.join(id)).expect("mkdir");
        std::fs::write(root.join(id).join("index.theme"), text).expect("write");
    };
    let theme = |name: &str| {
        format!("[Icon Theme]\nName={name}\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\n")
    };
    index(&user, "glacier", &theme("Glacier"));
    index(&system, "glacier", &theme("Older Copy"));
    index(&system, "hicolor", &theme("Hicolor"));
    index(&system, "Adwaita", &theme("Adwaita"));
    index(&system, "default", "[Icon Theme]\nInherits=Adwaita\n");
    index(
        &system,
        "nameless",
        "[Icon Theme]\nDirectories=16x16/apps\n",
    );
    index(&system, "glacier-mine", &theme("Glacier"));
    std::fs::create_dir_all(system.join("no-index")).expect("mkdir");
    let rows: Vec<(String, String)> = icon_themes_in(&[user, system])
        .into_iter()
        .map(|t| (t.id, t.name))
        .collect();
    let want = [
        ("Adwaita", "Adwaita"),
        ("glacier", "Glacier (glacier)"),
        ("glacier-mine", "Glacier (glacier-mine)"),
        ("hicolor", "Hicolor"),
        ("nameless", "nameless"),
    ]
    .map(|(id, name)| (id.to_string(), name.to_string()));
    assert_eq!(rows, want);
}

#[test]
fn every_control_on_every_page_has_a_name() {
    let (mut a, mut ctx) = (app("named"), test_ctx());
    sample_startup(&mut a);
    ctx.size = a.sheet.size;
    let mut unnamed = Vec::new();
    for page in Page::all() {
        a.open_page(page, None);
        let mut tree = reprisekit::access::Tree::window("Settings", ctx.size);
        a.describe(MAIN, &mut tree, &ctx);
        let found = tree.unnamed();
        unnamed.extend(found.into_iter().map(|n| format!("{}: {n}", page.label())));
    }
    assert_eq!(unnamed, Vec::<String>::new());
}

#[test]
fn text_and_keys_hangs_each_control_in_its_group_and_names_sliders_by_caption() {
    use reprisekit::access::accesskit::Role;
    let (mut a, mut ctx) = (app("text-keys-groups"), test_ctx());
    ctx.size = a.sheet.size;
    a.open_page(Page::TextKeys, None);
    let mut tree = reprisekit::access::Tree::window("Settings", ctx.size);
    a.describe(MAIN, &mut tree, &ctx);
    let shown = |text: String| reprisekit::text::split_mnemonic(&text).0;
    let children = |group: &str, role: Role| -> Vec<String> {
        let g = tree
            .find(Role::Group, group)
            .unwrap_or_else(|| panic!("{group}"));
        (tree.get(g).unwrap().children().iter())
            .filter_map(|&c| tree.get(c))
            .filter(|n| n.role() == role)
            .filter_map(|n| tree.name_of(n))
            .collect()
    };
    for (group, check, caption) in [
        (
            tr!("pages-input-stickykeys"),
            tr!("pages-input-use-stickykeys"),
            None,
        ),
        (
            tr!("pages-input-slowkeys"),
            tr!("pages-input-use-slowkeys"),
            Some(tr!("pages-input-keys-must-be-held-down-for")),
        ),
        (
            tr!("pages-input-bouncekeys"),
            tr!("pages-input-use-bouncekeys"),
            Some(tr!("pages-input-ignore-a-key-pressed-again-within")),
        ),
    ] {
        let check = shown(check);
        assert!(
            children(&group, Role::CheckBox).contains(&check),
            "{check} in {group}"
        );
        if let Some(caption) = caption {
            assert_eq!(children(&group, Role::Slider), [shown(caption)], "{group}");
        }
    }
}

#[test]
fn the_shortcut_list_hangs_in_its_group_box_under_its_title() {
    use reprisekit::access::accesskit::Role;
    let (mut a, mut ctx) = (app("shortcut-group"), test_ctx());
    ctx.size = a.sheet.size;
    a.open_page(Page::Shortcuts, None);
    let mut tree = reprisekit::access::Tree::window("Settings", ctx.size);
    a.describe(MAIN, &mut tree, &ctx);
    let shortcuts = tr!("pages-input-shortcuts");
    let group = tree
        .find(Role::Group, &shortcuts)
        .expect("the Shortcuts group");
    let g = tree.get(group).unwrap();
    let list = (g.children().iter())
        .find(|&&c| tree.get(c).is_some_and(|n| n.role() == Role::ListBox))
        .expect("the list in the group");
    assert_eq!(tree.get(*list).unwrap().label(), Some(shortcuts.as_str()));
    let (gb, lb) = (
        g.bounds().unwrap(),
        tree.get(*list).unwrap().bounds().unwrap(),
    );
    assert!(gb.y0 <= lb.y0 && lb.y1 <= gb.y1, "{gb:?} holds {lb:?}");
}
