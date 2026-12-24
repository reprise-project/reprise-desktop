use super::*;
use crate::procfs::MemInfo;
use crate::scopes::Scope;
use crate::selectcols::PickCol;
use repriseapp::{Extended, MAIN, Mods};
use reprisebus::services::{Failed, Manager, Reread};
use reprisekit::interface::Interface;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;

pub(crate) fn themed_ctx(theme: Theme) -> Ctx {
    let text = std::rc::Rc::new(TextRenderer::load(&theme.fonts));
    Ctx::new(
        theme,
        text,
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size(pages::CLIENT)
}

pub(crate) fn ctx() -> Ctx {
    themed_ctx(Theme::default())
}

const UID: u32 = 1000;

fn entry(id: &str, name: &str, wm_class: Option<&str>) -> AppEntry {
    let class = wm_class.map_or(String::new(), |c| format!("StartupWMClass={c}\n"));
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec={id}\nIcon=text-editor\n{class}"
    );
    reprisefs::apps::parse_desktop(&text, &format!("{id}.desktop").parse().unwrap())
        .expect("an entry")
}

pub(crate) fn proc(pid: i32, name: &str, uid: u32, cpu: f64, mem_kb: u64) -> ProcRow {
    ProcRow {
        pid,
        start: 100 + pid as u64,
        name: name.into(),
        uid,
        user: if uid == UID {
            "u".into()
        } else {
            "root".into()
        },
        cpu,
        mem_kb,
        threads: 2,
        cmdline: format!("/usr/bin/{name} --flag"),
        role: None,
        hint: None,
        disk: None,
        io: None,
        gpu: None,
        ppid: 1,
        swap_kb: None,
        gpu_mem: None,
        net: None,
        exe: None,
        reprise: false,
    }
}

/// A window with a task button, its id the pid and no title.
pub(crate) fn window(app_id: &str, pid: u32) -> AppWindow {
    AppWindow {
        id: pid.into(),
        app_id: app_id.into(),
        pid,
        title: String::new(),
        button: true,
        owner: 0,
        icon: String::new(),
    }
}

pub(crate) fn snapshot() -> Snapshot {
    Snapshot {
        procs: vec![
            proc(1, "systemd", 0, 0.0, 12_000),
            proc(40, "notepad", UID, 3.0, 40_960),
            proc(41, "ark", UID, 12.0, 80_000),
            proc(42, "helper", UID, 0.0, 2_048),
        ],
        cpu: Some(0.25),
        cores: vec![0.5, 0.0],
        mem: MemInfo {
            total: 8 << 20,
            available: 6 << 20,
            cached: 1 << 20,
            committed: 3 << 20,
            swap_total: 2 << 20,
            swap_free: 2 << 20,
        },
        scopes: vec![
            Scope {
                unit: "app-reprise-org.kde.ark-1ax2x3.scope".into(),
                app: AppId::from_static("org.kde.ark"),
                pids: vec![41, 42],
            },
            Scope {
                unit: "app-reprise-reprise\\x2dnotepad-2ax1x0.scope".into(),
                app: AppId::from_static("reprise-notepad"),
                pids: vec![40],
            },
            Scope {
                unit: "app-reprise-mystery-3ax1x0.scope".into(),
                app: AppId::from_static("mystery"),
                pids: vec![50],
            },
        ],
        windows: None,
        listed: Some(Instant::now()),
        sandboxed: HashSet::new(),
        devices: Default::default(),
        details: Default::default(),
        net: None,
        helper_lost: false,
    }
}

pub(crate) fn mgr() -> TaskMgr {
    let entries = vec![
        entry("org.kde.ark", "Ark", None),
        entry("reprise-notepad", "Notepad", Some("reprise.notepad")),
    ];
    let mut t = TaskMgr::new(None, entries, UID);
    t.mapped_windows = |got| got(MAPPED.with_borrow(Clone::clone));
    t.net.hosts = crate::resolve::Hosts::new(|_| None);
    t
}

thread_local! {
    /// The windows a test's compositor has mapped when End Task's close goes out; None, as
    /// [`snapshot`] lists no windows, until a test sets them.
    static MAPPED: std::cell::RefCell<Option<Vec<u64>>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn loaded(ctx: &mut Ctx) -> TaskMgr {
    let mut t = mgr();
    t.take(snapshot(), ctx);
    t.event(MAIN, Event::Resized, ctx);
    t
}

pub(crate) fn key(sym: u32) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods: Mods::default(),
        edit: None,
    })
}

fn alt_key(c: char) -> KeyInput {
    KeyInput {
        sym: c as u32,
        utf8: Some(c.to_string()),
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
        edit: Some(reprisekit::textedit::EditKey::Insert(c.to_string())),
    }
}

pub(crate) fn click(t: &mut TaskMgr, ctx: &mut Ctx, (x, y): (i32, i32)) {
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        }),
        ctx,
    );
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            mods: Mods::default(),
        }),
        ctx,
    );
}

fn click_release(t: &mut TaskMgr, ctx: &mut Ctx, (x, y): (i32, i32)) {
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            mods: Mods::default(),
        }),
        ctx,
    );
}

pub(crate) fn centre(r: reprisekit::raster::Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

/// The middle of row `i`'s height, 20 px into the body, past any group heading above it.
fn row_point(t: &TaskMgr, ctx: &Ctx, i: usize) -> (i32, i32) {
    let r = pages::layout(t, ctx).list.unwrap();
    let hit = |x: i32, y: i32| match t.page() {
        Page::Applications => t.apps.view.hit(&t.apps.layout(r, ctx), x, y),
        Page::Services => t.svc.list.view.hit(&t.svc.list.layout(r, ctx), x, y),
        Page::Networking => t.net.list.view.hit(&t.net.list.layout(r, ctx), x, y),
        _ => t.procs.view.hit(&t.procs.layout(r, ctx), x, y),
    };
    let l = t.procs.layout(r, ctx);
    let x = l.body.x + 20;
    let ys: Vec<i32> = (l.body.y..l.body.bottom())
        .filter(|&y| hit(x, y) == listview::Hit::Row(i))
        .collect();
    (x, ys[ys.len() / 2])
}

/// The Applications rows' names, as shown.
fn app_names(t: &TaskMgr) -> Vec<&str> {
    t.lines.iter().map(|l| l.name.as_str()).collect()
}

/// Clicks the Applications row named `name`.
fn select_app(t: &mut TaskMgr, ctx: &mut Ctx, name: &str) {
    let i = app_names(t)
        .iter()
        .position(|n| *n == name)
        .expect("a row of that name");
    click_row(t, ctx, i);
}

/// The program named `name` on Applications.
fn program<'a>(t: &'a TaskMgr, name: &str) -> &'a apptree::Program {
    (t.forest.programs.iter())
        .find(|p| p.name == name)
        .expect("a program of that name")
}

pub(crate) fn click_row(t: &mut TaskMgr, ctx: &mut Ctx, i: usize) {
    let at = row_point(t, ctx, i);
    click(t, ctx, at);
}

pub(crate) fn open(t: &mut TaskMgr, ctx: &mut Ctx, page: Page) {
    let i = Page::ALL.iter().position(|p| *p == page).unwrap();
    let tabs = pages::layout(t, ctx).tabs;
    click(t, ctx, centre(tabs[i]));
    assert_eq!(t.page(), page);
}

#[test]
fn each_app_scope_is_one_program_named_by_its_desktop_entry() {
    let mut ctx = ctx();
    let t = loaded(&mut ctx);
    assert_eq!(
        app_names(&t),
        ["Ark", "mystery", "Notepad"],
        "by name; an entry-less scope shows its id"
    );
    assert_eq!(
        t.apps.view.rows[0].0.cells,
        ["Ark", "", "12", "82,048 K", "", "-", "", ""],
        "a program sums its processes"
    );
}

#[test]
fn a_window_belongs_to_the_program_its_entry_or_id_names() {
    let entries = vec![entry("reprise-notepad", "Notepad", Some("reprise.notepad"))];
    assert!(
        window_of(
            &AppId::from_static("reprise-notepad"),
            &entries,
            "reprise.notepad"
        ),
        "by StartupWMClass"
    );
    assert!(
        window_of(&AppId::from_static("org.kde.Ark"), &entries, "org.kde.ark"),
        "by id, any case"
    );
    assert!(!window_of(
        &AppId::from_static("reprise-notepad"),
        &entries,
        "firefox"
    ));
}

#[test]
fn the_status_bar_panels_hold_their_widest_text_at_100_and_200_percent_and_in_a_wider_font() {
    use reprisekit::controls::statusbar;
    let widest = [
        vec![
            tr!("status-processes", shown = "own", count = "9999"),
            tr!("status-processes", shown = "all", count = "9999"),
        ],
        vec![tr!("status-cpu", percent = "100")],
        vec![tr!("status-memory", percent = "100")],
    ];
    for size in [100, 200] {
        for family in [None, Some("Noto Sans")] {
            let mut theme = Theme::default().with_text_size(size);
            if let Some(f) = family {
                theme.fonts.family = vec![f.into()];
            }
            let mut ctx = themed_ctx(theme);
            ctx.size = ctx.theme.text.size(pages::CLIENT);
            let t = mgr();
            let lay = pages::layout(&t, &ctx);
            let bar = pages::status_bar(&t, &ctx);
            let rects = statusbar::layout(&bar, lay.status, ctx.theme.text);
            let px = ctx.theme.fonts.size_px;
            for ((texts, panel), r) in widest.iter().zip(&bar.panels).zip(&rects) {
                for text in texts {
                    let w = ctx.text.measure(text, false, px);
                    assert!(
                        w + 2 * panel.pad <= r.width,
                        "{text:?} is {w} px, inside the {} px panel at {size}% in {family:?}",
                        r.width
                    );
                }
            }
        }
    }
}

#[test]
fn only_your_own_processes_show_until_all_users_is_ticked() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let count = |t: &TaskMgr, ctx: &Ctx| pages::status_bar(t, ctx).panels[0].text.clone();
    assert_eq!(t.proc_rows.len(), 3);
    assert_eq!(
        count(&t, &ctx),
        "Your processes: 3",
        "the status counts the rows shown"
    );
    let check = t.form.rect(pages::ALL_USERS).unwrap();
    click(&mut t, &mut ctx, (check.x + 5, check.y + 5));
    assert!(t.all_users);
    assert_eq!(t.proc_rows.len(), 4);
    assert_eq!(count(&t, &ctx), "All processes: 4");
    let sys = t.proc_rows.iter().position(|p| p.uid == 0).unwrap();
    click_row(&mut t, &mut ctx, sys);
    pages::follow_form(&mut t, &ctx);
    assert!(
        !enabled(&t, pages::END_PROCESS),
        "another user's process cannot be ended"
    );
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(t.asks.is_empty());
}

fn enabled(t: &TaskMgr, id: &str) -> bool {
    match &t.form.item(id).unwrap().control {
        form::Control::Button { enabled, .. } => *enabled,
        c => panic!("{id} is a button, not {c:?}"),
    }
}

#[test]
fn processes_sort_by_cpu_first_and_a_column_title_sorts_by_it() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let names = |t: &TaskMgr| {
        t.proc_rows
            .iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&t), ["ark", "notepad", "helper"]);
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.procs.layout(r, &ctx);
    let header_y = l.body.y - 5;
    click(&mut t, &mut ctx, (r.x + 20, header_y));
    assert_eq!(
        names(&t),
        ["ark", "helper", "notepad"],
        "Image Name ascending"
    );
    assert_eq!(t.procs.view.sort, Some((0, true)));
    click(&mut t, &mut ctx, (r.x + 20, header_y));
    assert_eq!(names(&t), ["notepad", "helper", "ark"], "and descending");
    assert_eq!(
        t.procs.view.rows[0].cells,
        ["notepad", "40", "u", "03", "40,960 K"]
    );
}

#[test]
fn a_selection_follows_its_process_across_samples() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 1);
    assert_eq!(t.selected_proc().unwrap().pid, 40);
    let mut s = snapshot();
    s.procs[1].cpu = 50.0;
    t.take(s, &mut ctx);
    assert_eq!(t.proc_rows[0].pid, 40, "it rose to the top");
    assert_eq!(t.selected_proc().unwrap().pid, 40, "and stayed selected");
}

#[test]
fn end_process_asks_first_and_offers_end_now_once_it_outlives_the_wait() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let Some((_, Ask::EndProcess { procs, .. })) = t.asks.up() else {
        panic!("Delete asks before ending");
    };
    assert_eq!(procs[..], [held(42, 142)]);
    assert_eq!(t.children().len(), 1, "the warning opens as a window");
    t.asks.close();
    t.wait_for(Target::Processes(vec![held(42, 142)]), "helper".into());
    t.take(snapshot(), &mut ctx);
    assert!(t.asks.is_empty(), "it has a few seconds to end");
    t.ending[0].since -= END_WAIT;
    t.take(snapshot(), &mut ctx);
    assert!(matches!(
        t.asks.up(),
        Some((_, Ask::EndNow(Target::Processes(ps)))) if ps[..] == [held(42, 142)]
    ));
    t.asks.close();
    let target = Target::Processes(vec![held(42, 142)]);
    t.answered(Ask::EndNow(target), Some(1), &ctx);
    assert!(t.ending.is_empty(), "Cancel stops waiting");
    let mut s = snapshot();
    s.procs[3].start = 999;
    t.wait_for(Target::Processes(vec![held(42, 142)]), "helper".into());
    t.take(s, &mut ctx);
    assert!(
        t.ending.is_empty(),
        "a reused pid is another process: the first one ended"
    );
}

#[test]
fn end_process_asks_nothing_for_a_process_gone_since_the_sample() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.open_process = |_, _| Err(std::io::Error::from_raw_os_error(libc::ESRCH));
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(
        t.asks.is_empty(),
        "no box for a pid that names another process now"
    );
}

#[test]
fn an_ended_program_is_no_longer_waited_on() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.ending[0].since -= END_WAIT;
    let mut s = snapshot();
    s.scopes.remove(0);
    t.take(s, &mut ctx);
    assert!(t.ending.is_empty());
    assert!(t.asks.is_empty());
}

#[test]
fn a_question_about_a_process_that_exits_is_withdrawn_and_the_next_comes_up() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.wait_for(Target::Scope(unit.clone()), "Ark".into());
    t.ending[0].since -= END_WAIT;
    t.take(snapshot(), &mut ctx);
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndProcess { procs, .. })) if procs[0].pid == 42),
        "End Now waits behind the End Process question"
    );
    let first = t.asks.win();
    let mut s = snapshot();
    s.procs.remove(3);
    t.take(s, &mut ctx);
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndNow(Target::Scope(u)))) if *u == unit),
        "the question about pid 42 went with it, and End Now is up"
    );
    assert_eq!(t.asks.len(), 1);
    assert_ne!(t.asks.win(), first, "in a window of its own");
}

#[test]
fn the_buttons_follow_the_selection() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert!(!enabled(&t, pages::END_TASK));
    click_row(&mut t, &mut ctx, 0);
    pages::follow_form(&mut t, &ctx);
    let live = |t: &TaskMgr| {
        [pages::END_PROCESS, pages::END_TASK, pages::SWITCH_TO].map(|id| enabled(t, id))
    };
    assert_eq!(live(&t), [false, true, false], "Ark shows no window");
    t.take(notepads(), &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(live(&t), [false, true, true]);
    t.event(MAIN, key(keysym::RIGHT), &mut ctx);
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(live(&t), [true, false, false], "a process of Ark's");
}

#[test]
fn tab_steps_from_the_list_through_the_page_controls_to_the_tab_strip() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(
        focused(&mut t, &ctx).1.as_deref(),
        Some("Show processes from all users")
    );
    t.event(MAIN, typed(' '), &mut ctx);
    assert!(t.all_users, "Space ticks the focused box");
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(t.form.focus(), t.form.index_of(pages::END_PROCESS));
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert!(t.tabs.focused, "the tab strip after the last button");
    assert_eq!(t.form.focus(), None);
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert!(!t.tabs.focused);
    assert!(t.procs.view.focus_ring, "the list's row rings");
    let at = t.procs.selected();
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_ne!(t.procs.selected(), at, "the list has the keyboard back");
    t.event(MAIN, shift_tab(), &mut ctx);
    assert!(t.tabs.focused);
    assert!(!t.procs.view.focus_ring);
    t.event(MAIN, shift_tab(), &mut ctx);
    assert_eq!(t.form.focus(), t.form.index_of(pages::END_PROCESS));
    let (x, y) = row_point(&t, &ctx, 0);
    click(&mut t, &mut ctx, (x, y));
    assert_eq!(
        t.form.focus(),
        None,
        "a click on the list takes the keyboard"
    );
    assert_eq!(t.keys, crate::focus::Stop::List);
}

#[test]
fn a_list_given_the_keyboard_lands_on_its_first_row_and_rings_it_once_keys_show() {
    let mut ctx = ctx();
    repriseapp::fake_focus_cues(false);
    let mut t = loaded(&mut ctx);
    let v = &t.apps.view;
    assert_eq!(
        v.selection.focus,
        Some(0),
        "the open page's list is on its first row"
    );
    assert!(v.selection.is_empty(), "with nothing picked");
    assert!(!v.focus_ring, "opened with the pointer, no ring");

    repriseapp::fake_focus_cues(true);
    let ctrl_tab = Event::Key(KeyInput {
        sym: keysym::TAB,
        utf8: None,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
        edit: None,
    });
    t.event(MAIN, ctrl_tab, &mut ctx);
    repriseapp::fake_focus_cues(false);
    assert_eq!(t.page(), Page::Processes);
    let v = &t.procs.view;
    assert_eq!(v.selection.focus, Some(0));
    assert!(v.selection.is_empty());
    assert!(v.focus_ring, "the turned page's list rings its first row");
    assert!(!t.apps.view.focus_ring);
}

#[test]
fn a_clicked_check_box_takes_the_keyboard_from_the_list() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    let at = centre(t.form.item(pages::ALL_USERS).unwrap().rect);
    click(&mut t, &mut ctx, at);
    assert!(t.all_users, "the click ticks the box");
    assert_eq!(t.keys, crate::focus::Stop::Form);
    assert!(!t.procs.view.focus_ring);
    t.event(MAIN, typed(' '), &mut ctx);
    assert!(!t.all_users, "Space unticks it");
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(t.form.focus(), t.form.index_of(pages::END_PROCESS));
}

#[test]
fn tab_after_a_clicked_button_goes_on_from_that_button() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    let at = centre(t.form.item(pages::END_PROCESS).unwrap().rect);
    click(&mut t, &mut ctx, at);
    assert!(t.asks.up().is_some(), "End Process asks");
    t.asks.close();
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert!(t.tabs.focused, "the tab strip follows the last button");
}

#[test]
fn enter_on_a_clicked_or_access_keyed_check_box_opens_no_log() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 0);
    let at = centre(t.form.item(pages::SYSTEM).unwrap().rect);
    click(&mut t, &mut ctx, at);
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert!(LOGS.take().is_empty(), "Enter after a click");
    click_row(&mut t, &mut ctx, 1);
    assert_eq!(t.keys, crate::focus::Stop::List);
    assert!(LOGS.take().is_empty());
    let system = t.svc.system;
    t.event(MAIN, alt('y'), &mut ctx);
    assert_ne!(t.svc.system, system, "Alt+Y flips the box");
    assert_eq!(t.form.focus(), t.form.index_of(pages::SYSTEM));
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert!(LOGS.take().is_empty(), "Enter after the access key");
}

#[test]
fn delete_and_the_menu_key_leave_the_page_alone_while_the_tab_strip_has_the_keyboard() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    t.event(MAIN, shift_tab(), &mut ctx);
    assert!(t.tabs.focused);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(t.asks.up().is_none(), "Delete asks nothing");
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    assert!(t.popup.is_none(), "the Menu key opens no menu");
    t.event(MAIN, key(keysym::END), &mut ctx);
    assert_eq!(t.page(), Page::Users, "End turns to the last page");
    t.event(MAIN, key(keysym::UP), &mut ctx);
    assert_eq!(t.page(), Page::Services, "Up turns back a page");
    t.event(MAIN, key(keysym::UP), &mut ctx);
    assert_eq!(t.page(), Page::Networking);
    t.event(MAIN, key(keysym::UP), &mut ctx);
    assert_eq!(t.page(), Page::Performance);
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    assert!(t.popup.is_none(), "nor the graph's");
    t.event(MAIN, key(keysym::HOME), &mut ctx);
    assert_eq!(t.page(), Page::Applications, "Home turns to the first");
}

#[test]
fn a_focused_button_that_greys_hands_the_keyboard_on() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 2);
    for _ in 0..8 {
        if t.form.focus() == t.form.index_of(pages::START) {
            break;
        }
        t.event(MAIN, key(keysym::TAB), &mut ctx);
    }
    assert_eq!(t.form.focus(), t.form.index_of(pages::START));
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert_eq!(
        JOBS.take(),
        [job(Manager::User, "sync.service", Verb::Start)]
    );
    pages::follow_form(&mut t, &ctx);
    assert!(!enabled(&t, pages::START));
    assert_ne!(t.form.focus(), t.form.index_of(pages::START));
    assert!(
        t.form
            .focus()
            .is_some_and(|i| t.form.can_focus(t.form.items[i].id)),
        "the focus moves to a live control"
    );
    assert_eq!(t.keys, crate::focus::Stop::Form);
}

#[derive(Debug, PartialEq)]
pub(crate) enum Sent {
    Every(Option<Duration>),
    Now,
    Disk(bool),
    Gpu(bool),
    Programs(bool),
    Watch(Vec<crate::sample::Watch>),
    Helper(bool),
}

pub(crate) fn sent(rx: &std::sync::mpsc::Receiver<worker::Cmd>) -> Vec<Sent> {
    rx.try_iter()
        .filter_map(|c| {
            Some(match c {
                worker::Cmd::Every(d) => Sent::Every(d),
                worker::Cmd::Now => Sent::Now,
                worker::Cmd::Disk(on) => Sent::Disk(on),
                worker::Cmd::Gpu(on) => Sent::Gpu(on),
                worker::Cmd::Programs(on) => Sent::Programs(on),
                worker::Cmd::Watch(keys) => Sent::Watch(keys),
                worker::Cmd::Helper(h) => Sent::Helper(h.is_some()),
                worker::Cmd::Net(_) => return None,
            })
        })
        .collect()
}

#[test]
fn sampling_stops_while_the_window_is_suspended_and_follows_the_update_speed() {
    let mut ctx = ctx();
    let mut t = mgr();
    let (tx, cmds) = std::sync::mpsc::channel();
    let (_out, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle { tx, rx });
    t.event(MAIN, Event::Suspended(true), &mut ctx);
    assert_eq!(sent(&cmds), [Sent::Every(None)]);
    t.act(Act::Speed(Speed::High));
    assert_eq!(sent(&cmds), [Sent::Every(None)], "still suspended");
    t.event(MAIN, Event::Suspended(false), &mut ctx);
    assert_eq!(sent(&cmds), [Sent::Every(Some(Duration::from_millis(500)))]);
    assert_eq!(t.menu_act(2, &[1, 3]), Some(Act::Speed(Speed::Paused)));
    t.act(Act::Speed(Speed::Paused));
    t.event(MAIN, key(keysym::F5), &mut ctx);
    assert_eq!(
        sent(&cmds),
        [Sent::Every(None), Sent::Now],
        "F5 samples while paused"
    );
}

#[test]
fn the_view_menu_marks_the_speed_and_graph_picked() {
    let mut t = mgr();
    let marked = |t: &TaskMgr, path: &[usize]| -> Vec<bool> {
        let tree = t.bar.menus[2].at(path).unwrap();
        tree.items()
            .iter()
            .map(|i| {
                matches!(
                    i,
                    MenuItem::Entry {
                        checked: true,
                        radio: true,
                        ..
                    }
                )
            })
            .collect()
    };
    assert_eq!(
        marked(&t, &[1]),
        [false, true, false, false],
        "Normal at start"
    );
    t.act(Act::Speed(Speed::Low));
    t.act(Act::PerCore(true));
    assert_eq!(marked(&t, &[1]), [false, false, true, false]);
    assert_eq!(marked(&t, &[3]), [false, true]);
}

/// The right edge of each Processes column.
fn edges(t: &TaskMgr, l: &listview::Layout) -> Vec<i32> {
    let mut x = l.header.x;
    (t.procs.view.columns.iter())
        .map(|c| {
            x += l.col_w(c);
            x
        })
        .collect()
}

fn titles(t: &TaskMgr) -> Vec<String> {
    t.procs
        .view
        .columns
        .iter()
        .map(|c| c.title.clone())
        .collect()
}

fn set_proc_columns(t: &mut TaskMgr, ctx: &mut Ctx, cols: Vec<ProcColumn>) {
    t.set_cols(
        Page::Processes,
        cols.into_iter().map(PickCol::Proc).collect(),
        ctx,
    );
}

/// Ticks `keys` in Select Columns and presses OK.
pub(crate) fn pick_columns(t: &mut TaskMgr, ctx: &mut Ctx, keys: &[&str]) {
    let cols: Vec<PickCol> = (keys.iter())
        .map(|k| PickCol::Proc(columns::by_key(k).expect("a column key")))
        .collect();
    tick_columns(t, ctx, &cols);
}

/// Ticks `cols` in Select Columns for the open page and presses OK.
pub(crate) fn tick_columns(t: &mut TaskMgr, ctx: &mut Ctx, cols: &[PickCol]) {
    t.act(t.menu_act(2, &[4]).expect("Select Columns..."));
    let p = t.pick.as_mut().expect("Select Columns opens");
    for &c in cols {
        p.tick(c, true);
    }
    t.event(PICK, key(keysym::RETURN), ctx);
    assert!(t.pick.is_none(), "OK closes it");
    pages::follow_form(t, ctx);
}

#[test]
fn select_columns_opens_on_the_processes_and_applications_pages() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let item = |t: &TaskMgr| t.bar.menus[2].items()[4].clone();
    assert!(matches!(item(&t), MenuItem::Entry { enabled: true, .. }));
    open(&mut t, &mut ctx, Page::Performance);
    assert!(matches!(item(&t), MenuItem::Entry { enabled: false, .. }));
    open(&mut t, &mut ctx, Page::Processes);
    assert!(matches!(item(&t), MenuItem::Entry { enabled: true, .. }));
    t.act(Act::SelectColumns);
    let kids = t.children();
    assert_eq!(kids.len(), 1);
    assert!(kids[0].modal && kids[0].title == "Select Columns: Processes");
    let rows = t.pick.as_mut().unwrap().rows();
    assert_eq!(rows[0], (PickCol::Proc(ProcColumn::Name), true, None));
    assert!(rows.contains(&(PickCol::Proc(ProcColumn::CommandLine), false, None)));
    let mut tree = Tree::window("Select Columns", t.pick.as_ref().unwrap().size());
    Extended::access(&mut t, PICK, &mut tree, &ctx);
    let option = reprisekit::access::accesskit::Role::ListBoxOption;
    let row = |label| tree.get(tree.find(option, label).unwrap()).unwrap();
    assert!(row("Image Name").is_disabled() && row("Image Name").is_selected() == Some(true));
    assert!(!row("User Name").is_disabled());
    t.event(PICK, key(keysym::ESCAPE), &mut ctx);
    assert!(t.pick.is_none(), "Escape cancels");
    assert_eq!(titles(&t).len(), 5);
}

#[test]
fn picked_columns_show_in_table_order_with_command_line_last() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    ctx.size = (800, 460);
    t.event(MAIN, Event::Resized, &mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let mut s = snapshot();
    s.procs[1].cmdline.clear();
    t.take(s, &mut ctx);
    pick_columns(&mut t, &mut ctx, &["command_line", "threads"]);
    assert_eq!(
        titles(&t),
        [
            "Image Name",
            "PID",
            "User Name",
            "CPU",
            "Mem Usage",
            "Threads",
            "Command Line"
        ]
    );
    assert_eq!(
        t.procs.view.rows[0].cells,
        [
            "ark",
            "41",
            "u",
            "12",
            "80,000 K",
            "2",
            "/usr/bin/ark --flag"
        ]
    );
    assert_eq!(t.procs.view.rows[1].cells[6], "[notepad]");
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.procs.layout(r, &ctx);
    assert_eq!(
        t.procs.view.columns[6].width, 200,
        "Command Line keeps its own width"
    );
    assert!(
        t.procs.view.columns[0].width >= columns::spec(ProcColumn::Name).width,
        "Image Name fills what the others leave"
    );
    let edges = edges(&t, &l);
    click(&mut t, &mut ctx, (edges[5] + 20, l.header.y + 4));
    assert_eq!(t.procs.view.sort, Some((6, true)), "it sorts");
    let names: Vec<&str> = t.proc_rows.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["ark", "helper", "notepad"]);
}

#[test]
fn the_disk_column_turns_the_io_reading_on_and_off() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let (tx, cmds) = std::sync::mpsc::channel();
    let (_out, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle { tx, rx });
    open(&mut t, &mut ctx, Page::Processes);
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(false), Sent::Gpu(false), Sent::Programs(false)],
        "Applications read them all; Processes only for its columns"
    );
    pick_columns(&mut t, &mut ctx, &["disk"]);
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(true), Sent::Gpu(false), Sent::Programs(false)]
    );
    let mut s = snapshot();
    s.procs[2].disk = Some(2048);
    t.take(s, &mut ctx);
    assert_eq!(t.procs.view.rows[0].cells[5], "2 KB/s");
    assert_eq!(t.procs.view.rows[1].cells[5], "", "blank where unreadable");
    set_proc_columns(&mut t, &mut ctx, columns::defaults());
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(false), Sent::Gpu(false), Sent::Programs(false)]
    );
    open(&mut t, &mut ctx, Page::Applications);
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(true), Sent::Gpu(true), Sent::Programs(true)]
    );
}

#[test]
fn the_gpu_column_turns_the_gpu_client_reading_on_and_off() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let (tx, cmds) = std::sync::mpsc::channel();
    let (_out, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle { tx, rx });
    open(&mut t, &mut ctx, Page::Processes);
    sent(&cmds);
    pick_columns(&mut t, &mut ctx, &["gpu"]);
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(false), Sent::Gpu(true), Sent::Programs(false)]
    );
    let mut s = snapshot();
    s.procs[2].gpu = Some(0.25);
    t.take(s, &mut ctx);
    assert_eq!(t.procs.view.columns[5].title, "GPU");
    assert_eq!(t.procs.view.rows[0].cells[5], "25");
    assert_eq!(t.procs.view.rows[1].cells[5], "", "blank without a client");
    set_proc_columns(&mut t, &mut ctx, columns::defaults());
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(false), Sent::Gpu(false), Sent::Programs(false)]
    );
}

#[test]
fn the_gpu_memory_column_reads_the_gpu_clients_and_shows_each_process_s_memory() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let (tx, cmds) = std::sync::mpsc::channel();
    let (_out, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle { tx, rx });
    open(&mut t, &mut ctx, Page::Processes);
    sent(&cmds);
    pick_columns(&mut t, &mut ctx, &["gpu_memory"]);
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(false), Sent::Gpu(true), Sent::Programs(false)]
    );
    let mut s = snapshot();
    s.procs[2].gpu_mem = Some(3 << 20);
    t.take(s, &mut ctx);
    assert_eq!(t.procs.view.columns[5].title, "GPU Mem");
    assert!(t.procs.view.columns[5].right);
    assert_eq!(t.procs.view.rows[0].cells[5], "3,072 K");
    assert_eq!(t.procs.view.rows[1].cells[5], "", "blank without a client");
}

#[test]
fn a_split_disk_column_turns_the_io_reading_on_and_shows_each_direction() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let (tx, cmds) = std::sync::mpsc::channel();
    let (_out, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle { tx, rx });
    open(&mut t, &mut ctx, Page::Processes);
    sent(&cmds);
    pick_columns(&mut t, &mut ctx, &["disk_write", "disk_read_total"]);
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(true), Sent::Gpu(false), Sent::Programs(false)]
    );
    let mut s = snapshot();
    s.procs[2].io = Some(sample::Io {
        read_rate: 0,
        write_rate: 3072,
        read: 5 << 20,
        write: 0,
    });
    t.take(s, &mut ctx);
    assert_eq!(titles(&t)[5..], ["Disk Write/s", "Disk Read Total"]);
    assert_eq!(t.procs.view.rows[0].cells[5..], ["3 KB/s", "5,120 K"]);
    assert_eq!(t.procs.view.rows[1].cells[5], "", "blank where unreadable");
    set_proc_columns(&mut t, &mut ctx, columns::defaults());
    assert_eq!(
        sent(&cmds),
        [Sent::Disk(false), Sent::Gpu(false), Sent::Programs(false)]
    );
}

#[test]
fn image_name_takes_the_spare_width_and_a_narrowed_column_gives_it_more() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(dir.path().join("taskmgr.toml"));
    open(&mut t, &mut ctx, Page::Processes);
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.procs.layout(r, &ctx);
    assert!(l.hscroll.is_none());
    let widths = |t: &TaskMgr| {
        t.procs
            .view
            .columns
            .iter()
            .map(|c| c.width)
            .collect::<Vec<_>>()
    };
    let own_width = |c: ProcColumn| match c {
        ProcColumn::Pid => pid_width(&ctx),
        _ => columns::spec(c).width,
    };
    let own: Vec<i32> = t.columns.iter().map(|&c| own_width(c)).collect();
    let before = widths(&t);
    assert_eq!(
        before[1..],
        own[1..],
        "every column but Image Name keeps its own width"
    );
    assert!(before[0] > own[0], "Image Name takes the rest: {before:?}");
    let last = t.columns.len() - 1;
    let edge = edges(&t, &l)[last];
    let y = l.header.y + 4;
    press_at(&mut t, &mut ctx, (edge, y));
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: edge - 10, y }),
        &mut ctx,
    );
    click_release(&mut t, &mut ctx, (edge - 10, y));
    pages::follow_form(&mut t, &ctx);
    let after = widths(&t);
    assert_eq!(after[last], own[last] - 10, "the drag holds");
    assert_eq!(after[0], before[0] + 10, "Image Name takes what it gave up");
    assert_eq!(
        t.widths.get(&t.columns[last]),
        Some(&(own[last] - 10)),
        "and it is kept"
    );
}

#[test]
fn a_column_dragged_to_its_own_width_under_a_wider_title_stays_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(dir.path().join("taskmgr.toml"));
    open(&mut t, &mut ctx, Page::Processes);
    let last = t.columns.len() - 1;
    let own = columns::spec(t.columns[last]).width;
    t.procs.view.columns[last].title = "A title far wider than the column".into();
    t.refit = true;
    pages::follow_form(&mut t, &ctx);
    let wide = t.procs.view.columns[last].width;
    assert!(wide > own, "the title widens it: {wide}");
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.procs.layout(r, &ctx);
    let (edge, y) = (edges(&t, &l)[last], l.header.y + 4);
    let to = edge - (wide - own);
    press_at(&mut t, &mut ctx, (edge, y));
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: to, y }),
        &mut ctx,
    );
    click_release(&mut t, &mut ctx, (to, y));
    pages::follow_form(&mut t, &ctx);
    assert_eq!(
        t.procs.view.columns[last].width, own,
        "no bounce to the title"
    );
}

#[test]
fn a_cpu_figure_reads_with_its_unit_and_draws_as_two_digits() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let described = |t: &mut TaskMgr, ctx: &Ctx, name: &str| {
        let mut tree = Tree::window("Task Manager", ctx.size);
        Extended::access(t, MAIN, &mut tree, ctx);
        let (_, n) = (tree.nodes())
            .find(|(_, n)| {
                n.role() == reprisekit::access::accesskit::Role::ListBoxOption
                    && n.label() == Some(name)
            })
            .unwrap_or_else(|| panic!("a row named {name}"));
        n.description().unwrap_or_default().to_string()
    };
    assert_eq!(t.apps.view.rows[0].0.cells[2], "12");
    let row = described(&mut t, &ctx, "Ark");
    assert!(row.contains("CPU: 12%"), "{row}");
    open(&mut t, &mut ctx, Page::Processes);
    let cpu = t
        .columns
        .iter()
        .position(|&c| c == ProcColumn::Cpu)
        .unwrap();
    assert_eq!(t.procs.view.rows[0].cells[cpu], "12");
    let row = described(&mut t, &ctx, "ark");
    assert!(row.contains("CPU: 12%") && row.contains("PID: 41"), "{row}");
}

#[test]
fn hiding_the_sorted_column_sorts_by_image_name() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    set_proc_columns(&mut t, &mut ctx, vec![ProcColumn::Pid]);
    assert_eq!(titles(&t), ["Image Name", "PID"]);
    assert_eq!(t.procs.view.sort, Some((0, true)));
}

#[test]
fn a_last_column_past_the_lists_width_keeps_its_width_and_the_list_scrolls_across_to_it() {
    reprisekit::pins::fonts();
    let mut ctx = themed_ctx(Theme::default().with_text_size(125));
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let hidden: Vec<&str> = (columns::SPECS.iter())
        .filter(|s| !s.shown && s.col != ProcColumn::CommandLine)
        .map(|s| s.key)
        .collect();
    pick_columns(&mut t, &mut ctx, &hidden);
    let last = *t.columns.last().unwrap();
    let col = t.procs.view.columns.last().unwrap();
    let (p, px, u) = (ctx.theme.paint(), ctx.theme.fonts.size_px, ctx.theme.text);
    let title = listview::title_width(&col.title, &ctx.text, &p, px, u);
    assert!(
        col.width >= columns::spec(last).width && col.width >= title,
        "{:?} is {} wide, its own width {} and title {title}",
        col.title,
        col.width,
        columns::spec(last).width
    );
    let r = pages::layout(&t, &ctx).list_area;
    assert!(
        t.procs.layout(r, &ctx).hscroll.is_some(),
        "the list scrolls across to it"
    );
    t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
    let mut got = Vec::new();
    for d in [1, 2] {
        t.follow_scale(MAIN, d, &mut ctx);
        let (w, h) = ctx.size;
        let mut c = Canvas::with_scale(w as u32, h as u32, d);
        ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
        got.push((format!("Classic every column at 125% text @{d}"), fnv(&c)));
    }
    pins("columns", &got);
}

#[test]
fn a_sorted_last_column_past_the_lists_width_shows_its_title_whole_beside_the_arrow() {
    reprisekit::pins::fonts();
    let mut ctx = themed_ctx(Theme::default().with_text_size(125));
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let hidden: Vec<&str> = (columns::SPECS.iter())
        .filter(|s| !s.shown && s.col != ProcColumn::CommandLine)
        .map(|s| s.key)
        .collect();
    pick_columns(&mut t, &mut ctx, &hidden);
    let last = t.columns.len() - 1;
    t.sort_by(last);
    pages::follow_form(&mut t, &ctx);
    let r = pages::layout(&t, &ctx).list_area;
    let lay = t.procs.layout(r, &ctx);
    let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
    let over = listview::header_overflows(&t.procs.view, &lay, &ctx.text, &p, px);
    assert!(
        !over.iter().any(|&(i, _)| i == last),
        "the sorted last column's title fits beside its arrow: {over:?}"
    );
}

/// A seven-digit PID shows whole on Applications and Processes, and the sorted Memory column's
/// title with its figure fits beside the arrow on Applications.
#[test]
fn a_seven_digit_pid_and_a_sorted_title_show_whole() {
    reprisekit::pins::fonts();
    let mut ctx = themed_ctx(Theme::default());
    let mut s = with_others(snapshot());
    s.procs.push(proc(4_194_303, "worker", UID, 0.0, 1_024));
    let mut t = mgr();
    t.take(s, &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    let col = |t: &TaskMgr, c| t.app_cols.iter().position(|&x| x == c).unwrap();
    let memory = col(&t, TreeCol::Memory);
    t.sort_apps(memory, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    let r = pages::layout(&t, &ctx).apps_list;
    let lay = t.apps.layout(r, &ctx);
    let (p, px, u) = (ctx.theme.paint(), ctx.theme.fonts.size_px, ctx.theme.text);
    let over = listview::header_overflows(&t.apps.view, &lay, &ctx.text, &p, px);
    assert!(over.is_empty(), "every title fits: {over:?}");
    let pid = col(&t, TreeCol::Pid);
    let need = listview::cells_width(&t.apps.view.rows, pid, &ctx.text, px, u);
    let width = t.apps.view.columns[pid].width;
    assert!(
        width >= need,
        "Applications: PID is {width} wide and its cells need {need}"
    );
    open(&mut t, &mut ctx, Page::Processes);
    let pid = t
        .columns
        .iter()
        .position(|&c| c == ProcColumn::Pid)
        .unwrap();
    let need = listview::cells_width(&t.procs.view.rows, pid, &ctx.text, px, u);
    let width = t.procs.view.columns[pid].width;
    assert!(
        width >= need,
        "Processes: PID is {width} wide and its cells need {need}"
    );
}

#[test]
fn columns_widths_and_view_picks_persist_in_the_state_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(path.clone());
    assert!(!path.exists(), "nothing written until something changes");
    open(&mut t, &mut ctx, Page::Processes);
    pick_columns(&mut t, &mut ctx, &["command_line"]);
    t.act(Act::Speed(Speed::Low));
    t.act(Act::PerCore(true));
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.procs.layout(r, &ctx);
    let edge = edges(&t, &l)[1];
    let y = l.header.y + 4;
    let dragged = t.procs.view.columns[1].width + 30;
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Press {
            x: edge,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        }),
        &mut ctx,
    );
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: edge + 30, y }),
        &mut ctx,
    );
    click_release(&mut t, &mut ctx, (edge + 30, y));
    assert_eq!(
        t.procs.view.columns[1].width, dragged,
        "the divider drag widened PID"
    );
    let mut again = loaded(&mut ctx);
    again.restore(path.clone());
    assert_eq!(titles(&again), titles(&t));
    assert_eq!(again.procs.view.columns[1].width, dragged);
    assert_eq!((again.speed, again.per_core), (Speed::Low, true));
    let kept = std::fs::read_to_string(&path).unwrap();
    assert!(
        kept.contains("command_line") && kept.contains(&format!("pid = {dragged}")),
        "{kept}"
    );
}

#[test]
fn a_kept_image_name_width_is_dropped_so_image_name_fills() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    std::fs::write(&path, "[widths]\nname = 900\npid = 78\n").unwrap();
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(path);
    assert_eq!(t.widths.get(&ProcColumn::Name), None);
    assert_eq!(t.widths.get(&ProcColumn::Pid), Some(&78));
}

/// Drags Processes title `from`, on the list as a draw lays it out, to the right edge of column
/// `edge`, holding it at the end when `drop` is false.
fn drag_title(t: &mut TaskMgr, ctx: &mut Ctx, from: usize, edge: usize, drop: bool) {
    pages::follow_form(t, ctx);
    let r = pages::layout(t, ctx).list.unwrap();
    let l = t.procs.layout(r, ctx);
    let edges = edges(t, &l);
    let y = l.header.y + 4;
    press_at(t, ctx, (edges[from] - 10, y));
    for x in [edges[from] - 20, edges[edge]] {
        t.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), ctx);
    }
    if drop {
        click_release(t, ctx, (edges[edge], y));
    }
}

#[test]
fn a_dragged_processes_title_moves_its_column_and_the_order_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(path.clone());
    open(&mut t, &mut ctx, Page::Processes);
    t.sort_by(4);
    let sorted = t.sort;
    drag_title(&mut t, &mut ctx, 4, 1, true);
    assert_eq!(
        titles(&t),
        ["Image Name", "PID", "Mem Usage", "User Name", "CPU"]
    );
    assert_eq!(t.sort, sorted, "the release sorts nothing");
    assert_eq!(
        t.procs.view.sort,
        Some((2, sorted.1)),
        "the sort follows Mem Usage"
    );
    let mem = columns::text(ProcColumn::Memory, &t.proc_rows[0]);
    assert_eq!(t.procs.view.rows[0].cells[2], mem, "cells follow the order");
    t.act(Act::SelectColumns);
    let shown: Vec<PickCol> = (t.pick.as_mut().unwrap().rows().into_iter())
        .take_while(|r| r.1)
        .map(|r| r.0)
        .collect();
    let shown: Vec<ProcColumn> = shown.into_iter().filter_map(PickCol::proc).collect();
    assert_eq!(shown, t.columns, "Select Columns lists the dragged order");
    t.event(PICK, key(keysym::ESCAPE), &mut ctx);
    let mut again = loaded(&mut ctx);
    again.restore(path);
    assert_eq!(titles(&again), titles(&t), "a restart keeps the order");

    drag_title(&mut t, &mut ctx, 3, 0, false);
    assert!(t.procs.view.moving.is_some_and(|m| m.live));
    t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
    assert_eq!(t.procs.view.moving, None, "Esc drops it");
    click_release(&mut t, &mut ctx, (0, 0));
    assert_eq!(titles(&t), titles(&again), "Esc moved nothing");
}

#[test]
fn select_columns_move_up_and_down_set_the_order_ok_applies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(path.clone());
    open(&mut t, &mut ctx, Page::Processes);
    t.act(Act::SelectColumns);
    let p = t.pick.as_mut().unwrap();
    p.select(PickCol::Proc(ProcColumn::Cpu));
    t.event(PICK, Event::Key(alt_key('u')), &mut ctx);
    t.event(PICK, Event::Key(alt_key('u')), &mut ctx);
    let p = t.pick.as_mut().unwrap();
    p.select(PickCol::Proc(ProcColumn::Pid));
    t.event(PICK, Event::Key(alt_key('d')), &mut ctx);
    t.pick.as_mut().unwrap().form.focus_id(selectcols::LIST);
    t.event(PICK, key(keysym::RETURN), &mut ctx);
    assert!(t.pick.is_none());
    assert_eq!(
        titles(&t),
        ["Image Name", "CPU", "User Name", "PID", "Mem Usage"]
    );
    let kept = std::fs::read_to_string(&path).unwrap();
    assert!(
        kept.contains(r#"columns = ["name", "cpu", "user", "pid", "memory"]"#),
        "{kept}"
    );
}

#[test]
fn a_state_file_in_table_order_loads_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    std::fs::write(
        &path,
        "columns = [\"name\", \"pid\", \"threads\", \"command_line\"]\n",
    )
    .unwrap();
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(path);
    assert_eq!(
        t.columns,
        [
            ProcColumn::Name,
            ProcColumn::Pid,
            ProcColumn::Threads,
            ProcColumn::CommandLine
        ]
    );
}

#[test]
fn a_program_whose_window_stopped_answering_reads_not_responding() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.set_hung(vec![("org.kde.ark".into(), 42)], &mut ctx);
    assert_eq!(
        app_names(&t),
        ["Ark (Not Responding)", "mystery", "Notepad"]
    );
    t.set_hung(Vec::new(), &mut ctx);
    assert_eq!(
        app_names(&t),
        ["Ark", "mystery", "Notepad"],
        "an answer clears it"
    );
}

#[test]
fn every_scope_is_a_program_and_a_window_outside_them_is_one_of_its_own() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(
        Snapshot {
            windows: Some(vec![window("org.kde.ark", 41)]),
            ..snapshot()
        },
        &mut ctx,
    );
    assert_eq!(
        app_names(&t),
        ["Ark", "mystery", "Notepad"],
        "a tray or background program is listed too"
    );
    assert_eq!(program(&t, "Ark").windows.len(), 1);
    t.take(
        Snapshot {
            windows: Some(vec![window("reprise.notepad", 8888)]),
            ..snapshot()
        },
        &mut ctx,
    );
    let keys: Vec<(&apptree::ProgramKey, usize)> = (t.forest.programs.iter())
        .map(|p| (&p.key, p.windows.len()))
        .collect();
    assert_eq!(
        keys[3],
        (&apptree::ProgramKey::App("reprise.notepad".into()), 1),
        "a host window outside every scope is a program of its own, not Notepad's scope"
    );
    assert_eq!(keys[2].1, 0);
}

/// A pid past the kernel's largest, so no process on the machine running the tests has it.
const LONE_PID: u32 = 4_194_400;

/// The user's process `LONE_PID` started at `start`, beside the scoped ones, showing `windows`.
fn lone_snapshot(start: u64, windows: Vec<AppWindow>) -> Snapshot {
    let mut s = snapshot();
    s.procs.push(ProcRow {
        start,
        ..proc(LONE_PID as i32, "calc", UID, 0.0, 1_024)
    });
    s.windows = Some(windows);
    s
}

fn calculator() -> AppWindow {
    titled(7, "reprise.calc", LONE_PID, "Calculator")
}

#[test]
fn applications_lists_a_window_whose_client_runs_in_no_app_scope() {
    let mut ctx = ctx();
    let mut t = mgr();
    let about = AppWindow {
        button: false,
        ..titled(8, "reprise.calc", LONE_PID, "About")
    };
    let nameless = AppWindow {
        app_id: String::new(),
        ..titled(9, "", LONE_PID, "")
    };
    let unknown = AppWindow {
        app_id: String::new(),
        ..titled(10, "", 0, "")
    };
    t.take(
        lone_snapshot(
            1,
            vec![
                titled(1, "org.kde.ark", 41, ""),
                calculator(),
                about,
                nameless,
                unknown,
            ],
        ),
        &mut ctx,
    );
    t.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(
        app_names(&t),
        [
            "Ark",
            "calc",
            "reprise.calc",
            "Untitled window",
            "mystery",
            "Notepad"
        ],
        "by app id, else by its process's name, else as untitled; a box has no row; the scopes \
         showing no window last"
    );
    assert_eq!(
        program(&t, "reprise.calc").procs.len(),
        1,
        "it holds its client"
    );
}

thread_local! {
    static OPENED: std::cell::RefCell<Vec<(i32, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn record_open(pid: i32, start: u64) -> std::io::Result<OwnedFd> {
    OPENED.with_borrow_mut(|o| o.push((pid, start)));
    Err(std::io::Error::from_raw_os_error(libc::ESRCH))
}

/// End Task on `calculator`, which closes its window with `act`, then End Now offered once the
/// wait is up, with the client sampled as started at `first` and then at `then`.
fn end_now_on_calculator(
    t: &mut TaskMgr,
    ctx: &mut Ctx,
    act: WindowAct,
    (first, then): (u64, u64),
) -> Option<Ask> {
    t.on_window = record_act;
    t.open_process = record_open;
    t.take(lone_snapshot(first, vec![calculator()]), ctx);
    t.event(MAIN, Event::Resized, ctx);
    select_app(t, ctx, "reprise.calc");
    t.event(MAIN, key(keysym::DELETE), ctx);
    assert_eq!(
        ACTED.take(),
        [(7, act)],
        "its window is asked to close, with End Program where End Now is not waited for"
    );
    if let Some(e) = t.ending.first_mut() {
        e.since -= END_WAIT;
    }
    t.take(lone_snapshot(then, vec![calculator()]), ctx);
    t.asks.up().map(|(_, a)| a.clone())
}

#[test]
fn end_now_on_a_window_in_no_app_scope_signals_the_client_first_seen_through_a_pidfd() {
    let mut ctx = ctx();
    let mut t = mgr();
    let ask = end_now_on_calculator(&mut t, &mut ctx, WindowAct::EndTask, (900, 900))
        .expect("End Now after the wait");
    t.asks.close();
    t.answered(ask, Some(0), &ctx);
    assert_eq!(
        OPENED.take(),
        [(LONE_PID as i32, 900)],
        "a pidfd for the pid and start time sampled with the window up"
    );
    t.take(lone_snapshot(900, Vec::new()), &mut ctx);
    assert!(
        t.asks.is_empty() && t.ending.is_empty(),
        "done once it closed"
    );
}

#[test]
fn a_window_whose_client_pid_names_another_process_since_is_not_offered_end_now() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(lone_snapshot(900, vec![calculator()]), &mut ctx);
    t.take(lone_snapshot(901, vec![calculator()]), &mut ctx);
    assert!(
        end_now_on_calculator(&mut t, &mut ctx, WindowAct::Close, (901, 901)).is_none(),
        "the pid was first seen as a process started at 900"
    );
}

#[test]
fn a_window_whose_client_was_gone_when_first_seen_is_never_offered_end_now() {
    let mut ctx = ctx();
    let mut t = mgr();
    let mut gone = lone_snapshot(900, vec![calculator()]);
    gone.procs.pop();
    t.take(gone, &mut ctx);
    assert!(
        end_now_on_calculator(&mut t, &mut ctx, WindowAct::Close, (900, 900)).is_none(),
        "a process given the dead client's pid since is not the window's"
    );
}

#[test]
fn a_program_that_answers_end_task_with_a_box_is_offered_end_now_only_once_it_stops_answering() {
    let mut ctx = ctx();
    let save = || AppWindow {
        button: false,
        ..titled(11, "reprise.calc", LONE_PID, "Calculator")
    };
    let answering = |ctx: &mut Ctx| {
        let mut t = mgr();
        t.on_window = record_act;
        t.take(lone_snapshot(900, vec![calculator()]), ctx);
        t.event(MAIN, Event::Resized, ctx);
        select_app(&mut t, ctx, "reprise.calc");
        t.event(MAIN, key(keysym::DELETE), ctx);
        ACTED.take();
        t.take(lone_snapshot(900, vec![calculator(), save()]), ctx);
        t
    };

    let mut t = answering(&mut ctx);
    t.ending[0].since -= END_WAIT;
    t.take(lone_snapshot(900, vec![calculator(), save()]), &mut ctx);
    assert!(t.asks.is_empty(), "no End Now while its box is up");
    t.set_hung(vec![("reprise.calc".into(), LONE_PID)], &mut ctx);
    assert!(
        matches!(
            t.asks.up(),
            Some((_, Ask::EndNow(Target::Client { window: 7, .. })))
        ),
        "End Now once it stops answering"
    );

    let mut t = answering(&mut ctx);
    t.take(lone_snapshot(900, vec![calculator()]), &mut ctx);
    assert_eq!(t.ending.len(), 1, "its box just went");
    t.ending[0].settling = t.ending[0].settling.map(|at| at - SETTLE);
    t.take(lone_snapshot(900, vec![calculator()]), &mut ctx);
    assert!(
        t.ending.is_empty() && t.asks.is_empty(),
        "its box stayed gone with the program left running: Cancel"
    );
}

#[test]
fn end_task_waits_on_a_box_across_a_second_press_and_afresh_once_a_window_closed_with_it() {
    let mut ctx = ctx();
    let ark = |id: u64, button: bool| AppWindow {
        button,
        ..titled(id, "org.kde.ark", 41, "Ark")
    };
    let with = |windows: Vec<AppWindow>| Snapshot {
        windows: Some(windows),
        ..snapshot()
    };
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    let asked = |t: &TaskMgr| t.asks.iter().any(|(_, a)| matches!(a, Ask::EndNow(_)));

    MAPPED.set(Some(vec![1, 2]));
    t.take(with(vec![ark(1, true), ark(2, true)]), &mut ctx);
    t.wait_for(Target::Scope(unit.clone()), "Ark".into());
    t.take(
        with(vec![ark(1, true), ark(2, true), ark(3, false)]),
        &mut ctx,
    );
    t.wait_for(Target::Scope(unit.clone()), "Ark".into());
    t.ending[0].since -= END_WAIT;
    t.take(
        with(vec![ark(1, true), ark(2, true), ark(3, false)]),
        &mut ctx,
    );
    assert!(!asked(&t), "End Task again while its box is up");

    t.take(with(vec![ark(1, true)]), &mut ctx);
    assert_eq!(
        t.ending.len(),
        1,
        "its box went with a window: it is ending"
    );
    t.ending[0].since -= END_WAIT;
    t.take(with(vec![ark(1, true)]), &mut ctx);
    assert!(asked(&t), "End Now once it outlives the wait");
}

fn ark(id: u64, button: bool) -> AppWindow {
    AppWindow {
        button,
        ..titled(id, "org.kde.ark", 41, "Ark")
    }
}

fn showing(windows: Vec<AppWindow>) -> Snapshot {
    Snapshot {
        windows: Some(windows),
        ..snapshot()
    }
}

fn end_now_up(t: &TaskMgr) -> bool {
    t.asks.iter().any(|(_, a)| matches!(a, Ask::EndNow(_)))
}

#[test]
fn end_now_wears_the_warning_icon() {
    let mut t = mgr();
    t.event(MAIN, Event::Focus(true), &mut ctx());
    let warning = reprisekit::art::standin::draw(&["dialog-warning"], 32, 1);
    t.offer_end_now(Target::Scope("app-ark.scope".into()), "Ark");
    assert_eq!(
        t.asks.up().and_then(|(b, _)| b.fields.icon.clone()),
        Some(warning)
    );
}

#[test]
fn a_box_opened_before_end_task_never_counts_as_its_answer() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    MAPPED.set(Some(vec![1, 2]));
    t.wait_for(Target::Scope(unit.clone()), "Ark".into());
    t.take(showing(vec![ark(1, true), ark(2, false)]), &mut ctx);
    t.ending[0].since -= END_WAIT;
    t.take(showing(vec![ark(1, true), ark(2, false)]), &mut ctx);
    assert!(
        end_now_up(&t),
        "box 2 was up before the close, though the last sample missed it"
    );

    let mut t = loaded(&mut ctx);
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    MAPPED.set(Some(vec![1]));
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.take(
        showing(vec![ark(1, true), ark(2, false), ark(3, false)]),
        &mut ctx,
    );
    t.ending[0].since -= END_WAIT;
    t.take(
        showing(vec![ark(1, true), ark(2, false), ark(3, false)]),
        &mut ctx,
    );
    assert!(!end_now_up(&t), "boxes 2 and 3 came after the close");
    t.take(showing(vec![ark(1, true), ark(3, false)]), &mut ctx);
    assert!(
        t.ending[0].answered && t.ending[0].settling.is_none(),
        "box 2 went and box 3 still answers"
    );
}

#[test]
fn a_window_with_a_task_button_opened_after_the_close_answers_too() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    MAPPED.set(Some(vec![1]));
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.take(showing(vec![ark(1, true), ark(3, true)]), &mut ctx);
    t.ending[0].since -= END_WAIT;
    t.take(showing(vec![ark(1, true), ark(3, true)]), &mut ctx);
    assert!(
        t.ending[0].answered && !end_now_up(&t),
        "a save prompt with no owner has a task button, and answers"
    );
}

#[test]
fn a_window_list_asked_before_the_wait_was_up_never_offers_end_now() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    let old = showing(vec![ark(1, true)]);
    MAPPED.set(Some(vec![1]));
    t.wait_for(Target::Scope(unit), "Ark".into());
    let began = t.ending[0].began;
    let wait_up = Duration::from_millis(2);
    t.ending[0].since = began - END_WAIT + wait_up;
    std::thread::sleep(wait_up);
    t.take(old, &mut ctx);
    assert!(
        !end_now_up(&t) && t.ending[0].look_again.is_some(),
        "a list asked before End Task misses its box: a newer one is sampled"
    );
    let asked_at = |at: Instant, windows| Snapshot {
        listed: Some(at),
        ..showing(windows)
    };
    t.take(asked_at(began, vec![ark(1, true)]), &mut ctx);
    assert!(!end_now_up(&t), "nor one asked before the wait was up");
    let late = began + wait_up;
    t.take(asked_at(late, vec![ark(1, true), ark(3, false)]), &mut ctx);
    assert!(
        t.ending[0].answered && !end_now_up(&t),
        "one asked since shows its box"
    );
}

#[test]
fn a_failed_window_list_offers_end_now_only_where_the_compositor_never_lists_windows() {
    let reads: [(fn(worker::GotWindows), bool); 2] =
        [(|got| got(Some(vec![1])), false), (|got| got(None), true)];
    for (read, offered) in reads {
        let mut ctx = ctx();
        let mut t = loaded(&mut ctx);
        t.mapped_windows = read;
        let unit = program(&t, "Ark").unit.clone().unwrap();
        t.take(showing(vec![ark(1, true)]), &mut ctx);
        t.wait_for(Target::Scope(unit), "Ark".into());
        t.ending[0].since -= END_WAIT;
        t.take(snapshot(), &mut ctx);
        assert_eq!(
            end_now_up(&t),
            offered,
            "windows read before the close: {}",
            !offered
        );
    }
}

#[test]
fn a_cancel_reads_against_the_windows_still_up_while_the_box_was() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true), ark(2, true)]), &mut ctx);
    MAPPED.set(Some(vec![1, 2]));
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.take(
        showing(vec![ark(1, true), ark(2, true), ark(3, false)]),
        &mut ctx,
    );
    t.take(showing(vec![ark(2, true), ark(3, false)]), &mut ctx);
    t.take(showing(vec![ark(2, true)]), &mut ctx);
    assert!(
        t.ending[0].settling.is_some(),
        "window 1 closed while the box was up: the box going reads as Cancel"
    );
}

#[test]
fn a_save_through_another_process_s_file_chooser_keeps_the_answer_and_a_cancel_settles() {
    let chooser = AppWindow {
        owner: 1,
        button: false,
        ..titled(4, "reprise.portal", 777, "Save As")
    };
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    MAPPED.set(Some(vec![1]));
    t.wait_for(Target::Scope(unit.clone()), "Ark".into());
    t.take(showing(vec![ark(1, true), ark(3, false)]), &mut ctx);
    assert!(t.ending[0].answered, "its save box is its answer");
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    assert_eq!(
        t.ending.len(),
        1,
        "the box went: Cancel only once it settles"
    );
    t.take(showing(vec![ark(1, true), chooser.clone()]), &mut ctx);
    t.ending[0].since -= END_WAIT;
    t.take(showing(vec![ark(1, true), chooser]), &mut ctx);
    assert!(
        t.ending[0].answered && !end_now_up(&t),
        "a chooser its window owns, from another client, answers too"
    );

    t.take(showing(vec![ark(1, true)]), &mut ctx);
    let settling = t.ending[0].settling.unwrap();
    t.ending[0].settling = Some(settling - SETTLE);
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    assert!(
        t.ending.is_empty() && t.asks.is_empty(),
        "no box for a while with its window up: Cancel"
    );
}

#[test]
fn a_hung_file_chooser_from_another_client_never_offers_end_now_for_the_program_it_answers_for() {
    let chooser = AppWindow {
        owner: 1,
        button: false,
        ..titled(4, "reprise.portal", 777, "Save As")
    };
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    MAPPED.set(Some(vec![1]));
    t.wait_for(Target::Scope(unit.clone()), "Ark".into());
    t.take(showing(vec![ark(1, true), chooser.clone()]), &mut ctx);
    t.set_hung(vec![("reprise.portal".into(), 777)], &mut ctx);
    t.ending[0].since -= END_WAIT;
    t.take(showing(vec![ark(1, true), chooser]), &mut ctx);
    assert!(
        t.ending[0].answered && !end_now_up(&t),
        "the chooser hangs, Ark answers"
    );
    t.set_hung(vec![("org.kde.ark".into(), 41)], &mut ctx);
    assert!(end_now_up(&t), "Ark's own window hangs");
}

thread_local! {
    /// The answer [`late_read`] holds back.
    static LATE_READ: std::cell::RefCell<Option<worker::GotWindows>> =
        const { std::cell::RefCell::new(None) };
}

/// A read of the mapped windows that answers once a test calls what it holds.
fn late_read(got: worker::GotWindows) {
    LATE_READ.set(Some(got));
}

#[test]
fn a_window_up_before_end_task_is_no_box_while_the_windows_before_the_close_come_late() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.mapped_windows = late_read;
    let unit = program(&t, "Ark").unit.clone().unwrap();
    let up = || showing(vec![ark(1, true), ark(2, false)]);
    t.take(up(), &mut ctx);
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.take(up(), &mut ctx);
    assert!(!t.ending[0].answered, "nothing is decided before the read");
    LATE_READ.take().expect("a read")(Some(vec![1, 2]));
    t.ending[0].since -= END_WAIT;
    t.take(up(), &mut ctx);
    assert!(end_now_up(&t), "palette 2 was up before the close");
}

#[test]
fn a_failed_read_of_the_windows_before_the_close_judges_boxes_by_the_last_sample() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.mapped_windows = |got| got(None);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true), ark(2, false)]), &mut ctx);
    t.wait_for(Target::Scope(unit.clone()), "Ark".into());
    t.ending[0].since -= END_WAIT;
    t.take(showing(vec![ark(1, true), ark(2, false)]), &mut ctx);
    assert!(end_now_up(&t), "palette 2 was in the last sample");

    let mut t = loaded(&mut ctx);
    t.mapped_windows = |got| got(None);
    t.take(showing(vec![ark(1, true), ark(2, false)]), &mut ctx);
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.ending[0].since -= END_WAIT;
    t.take(
        showing(vec![ark(1, true), ark(2, false), ark(3, false)]),
        &mut ctx,
    );
    assert!(
        t.ending[0].answered && !end_now_up(&t),
        "box 3 came after it"
    );
}

#[test]
fn a_hung_program_is_offered_end_now_while_the_windows_before_the_close_are_unread() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.mapped_windows = late_read;
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.set_hung(vec![("org.kde.ark".into(), 41)], &mut ctx);
    t.ending[0].since -= END_WAIT;
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    assert!(end_now_up(&t));
    LATE_READ.take();
}

#[test]
fn window_lists_late_past_the_wait_offer_end_now_only_where_the_read_before_the_close_failed() {
    let reads: [(fn(worker::GotWindows), bool); 2] =
        [(|got| got(Some(vec![1])), false), (|got| got(None), true)];
    for (read, offered) in reads {
        let mut ctx = ctx();
        let mut t = loaded(&mut ctx);
        t.mapped_windows = read;
        let unit = program(&t, "Ark").unit.clone().unwrap();
        t.take(showing(vec![ark(1, true)]), &mut ctx);
        t.wait_for(Target::Scope(unit), "Ark".into());
        // A list the compositor answered late, asked before the wait began.
        let old = |t: &TaskMgr| Snapshot {
            listed: Some(t.ending[0].since),
            ..showing(vec![ark(1, true)])
        };
        t.ending[0].since -= END_WAIT;
        t.take(old(&t), &mut ctx);
        assert!(
            !end_now_up(&t),
            "a list asked before End Task decides nothing"
        );
        t.ending[0].since -= LIST_LATE;
        t.take(old(&t), &mut ctx);
        assert_eq!(end_now_up(&t), offered, "read failed: {offered}");
    }
}

#[test]
fn a_wait_begun_afresh_samples_again_once_its_wait_is_up() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.take(showing(vec![ark(1, true), ark(2, true)]), &mut ctx);
    MAPPED.set(Some(vec![1, 2]));
    t.wait_for(Target::Scope(unit), "Ark".into());
    t.take(
        showing(vec![ark(1, true), ark(2, true), ark(3, false)]),
        &mut ctx,
    );
    let later = Instant::now() + Duration::from_secs(3600);
    t.ending[0].look_again = Some(later);
    t.take(showing(vec![ark(1, true)]), &mut ctx);
    let at = t.ending[0].look_again.expect("a sample asked for");
    assert!(
        at <= Instant::now() + END_WAIT,
        "the box went with window 2: sampled once the new wait is up"
    );
}

/// Close on window `w`, as a program with unsaved work answers it: its save box 9 comes up.
fn close_raises_a_box(w: AppWindow, act: WindowAct) {
    record_act(w, act);
    MAPPED.with_borrow_mut(|m| m.get_or_insert_default().push(9));
}

#[test]
fn end_task_on_two_windows_judges_both_against_the_windows_up_before_the_first_close() {
    let calc = |id: u64, button: bool| AppWindow {
        button,
        ..titled(id, "reprise.calc", LONE_PID, "Calculator")
    };
    let mut ctx = ctx();
    let mut t = mgr();
    t.on_window = close_raises_a_box;
    t.take(
        lone_snapshot(900, vec![calc(7, true), calc(8, true)]),
        &mut ctx,
    );
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "reprise.calc");
    MAPPED.set(Some(vec![7, 8]));
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert_eq!(
        ACTED.take(),
        [(7, WindowAct::EndTask), (8, WindowAct::EndTask)]
    );
    let up = vec![calc(7, true), calc(8, true), calc(9, false)];
    t.take(lone_snapshot(900, up.clone()), &mut ctx);
    for e in &mut t.ending {
        e.since -= END_WAIT;
    }
    t.take(lone_snapshot(900, up), &mut ctx);
    assert_eq!(t.ending.len(), 2);
    assert!(
        t.ending.iter().all(|e| e.answered) && !end_now_up(&t),
        "box 9 came after the first close: it answers for both windows"
    );
}

/// Task Manager offers End Now for the windows it may end, so the compositor opens no End Program
/// for them; any other is closed as its X button does, leaving End Program to the compositor.
#[test]
fn a_window_in_no_app_scope_is_offered_end_now_only_for_the_users_own_process_outside_services() {
    let ask = |pid: u32, uid: u32, service: bool| {
        let mut ctx = ctx();
        let mut t = mgr();
        t.in_service = if service { |_| true } else { |_| false };
        let mut s = lone_snapshot(900, vec![titled(7, "reprise.calc", pid, "Calculator")]);
        s.procs.last_mut().unwrap().uid = uid;
        t.on_window = record_act;
        t.take(s.clone(), &mut ctx);
        t.event(MAIN, Event::Resized, &mut ctx);
        select_app(&mut t, &mut ctx, "reprise.calc");
        t.event(MAIN, key(keysym::DELETE), &mut ctx);
        let acts = ACTED.take();
        if let Some(e) = t.ending.first_mut() {
            e.since -= END_WAIT;
        }
        s.listed = Some(Instant::now());
        t.take(s, &mut ctx);
        (t.asks.up().is_some(), acts)
    };
    assert_eq!(
        ask(LONE_PID, UID, false),
        (true, vec![(7, WindowAct::EndTask)]),
        "End Now offered, so its close opens no End Program"
    );
    let closed = || (false, vec![(7, WindowAct::Close)]);
    assert_eq!(
        ask(0, UID, false),
        closed(),
        "no pid: Reprise itself or an unknown client; End Program is left to the desktop"
    );
    assert_eq!(ask(LONE_PID, 0, false), closed(), "another user's process");
    assert_eq!(
        ask(LONE_PID, UID, true),
        closed(),
        "a portal or other service"
    );
}

fn titled(id: u64, app_id: &str, pid: u32, title: &str) -> AppWindow {
    AppWindow {
        id,
        title: title.into(),
        ..window(app_id, pid)
    }
}

/// Two Notepad windows and its Save As box, and an untitled Ark window.
fn notepads() -> Snapshot {
    let save = AppWindow {
        button: false,
        ..titled(3, "reprise.notepad", 40, "Save As")
    };
    Snapshot {
        windows: Some(vec![
            titled(1, "reprise.notepad", 40, "a.txt - Notepad"),
            titled(2, "reprise.notepad", 40, "b.txt - Notepad"),
            save,
            titled(4, "org.kde.ark", 41, ""),
        ]),
        ..snapshot()
    }
}

/// `s` with Ark's helper under its main process, and a shell of the user's with an editor under
/// it in no program.
fn with_others(mut s: Snapshot) -> Snapshot {
    s.procs[3].ppid = 41;
    s.procs.push(proc(60, "bash", UID, 1.0, 5_120));
    s.procs.push(ProcRow {
        ppid: 60,
        ..proc(61, "vim", UID, 0.0, 9_216)
    });
    s
}

/// Ark's branch opened, its first process selected and its own branch opened.
fn open_ark(t: &mut TaskMgr, ctx: &mut Ctx) {
    select_app(t, ctx, "Ark");
    t.event(MAIN, key(keysym::RIGHT), ctx);
    t.event(MAIN, key(keysym::DOWN), ctx);
}

#[test]
fn a_program_holds_its_windows_with_task_buttons_and_stays_selected_across_samples() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(notepads(), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    let ids: Vec<u64> = program(&t, "Notepad")
        .windows
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(ids, [1, 2], "an owned box is not one of them");
    select_app(&mut t, &mut ctx, "Notepad");
    let mut s = notepads();
    s.windows.as_mut().unwrap()[1].title = "c.txt - Notepad".into();
    s.procs[2].cpu = 99.0;
    t.take(s, &mut ctx);
    assert_eq!(t.selected_app().map(|p| p.name.as_str()), Some("Notepad"));
}

thread_local! {
    static ACTED: std::cell::RefCell<Vec<(u64, WindowAct)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn record_act(w: AppWindow, act: WindowAct) {
    ACTED.with_borrow_mut(|c| c.push((w.id, act)));
}

#[test]
fn switch_to_minimize_and_maximize_act_on_the_programs_first_window() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.on_window = record_act;
    t.take(notepads(), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "Notepad");
    for act in [
        WindowAct::Minimize,
        WindowAct::Maximize,
        WindowAct::Activate,
    ] {
        t.on_app_window(act);
        assert_eq!(ACTED.take(), [(1, act)], "{act:?} goes to a.txt's window");
    }
}

/// Delete under Ctrl+Alt, Ctrl and Alt, each with and without Shift.
fn held_deletes() -> impl Iterator<Item = Event> {
    let chords = [(true, true), (true, false), (false, true)];
    chords.into_iter().flat_map(|(ctrl, alt)| {
        [false, true].into_iter().map(move |shift| {
            Event::Key(KeyInput {
                sym: keysym::DELETE,
                utf8: None,
                mods: Mods { ctrl, shift, alt },
                edit: None,
            })
        })
    })
}

#[test]
fn delete_with_ctrl_or_alt_held_ends_no_task_and_asks_nothing() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.on_window = record_act;
    t.take(lone_snapshot(900, vec![calculator()]), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "reprise.calc");
    for k in held_deletes() {
        t.event(MAIN, k, &mut ctx);
    }
    assert!(ACTED.take().is_empty(), "no window is asked to close");
    assert!(t.ending.is_empty());
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert_eq!(
        ACTED.take(),
        [(7, WindowAct::EndTask)],
        "a bare Delete ends it"
    );

    let mut t = loaded(&mut ctx);
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    for k in held_deletes() {
        t.event(MAIN, k, &mut ctx);
    }
    assert!(t.asks.is_empty(), "End Process asks nothing");
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndProcess { .. }))),
        "a bare Delete asks to end the process"
    );
}

#[test]
fn end_task_on_windows_outside_every_scope_asks_each_to_close() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.on_window = record_act;
    let two = vec![
        calculator(),
        titled(8, "reprise.calc", LONE_PID, "Calculator"),
    ];
    t.take(lone_snapshot(900, two), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "reprise.calc");
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert_eq!(
        ACTED.take(),
        [(7, WindowAct::EndTask), (8, WindowAct::EndTask)]
    );
    let client = Target::Client {
        window: 7,
        pid: LONE_PID as i32,
        start: 900,
    };
    assert_eq!(t.ending.first().map(|e| &e.target), Some(&client));
}

#[test]
fn a_window_is_its_program_by_pid_and_a_sandboxed_one_by_app_id() {
    let s = snapshot();
    let entries = [
        entry("org.kde.ark", "Ark", None),
        entry("reprise-notepad", "Notepad", Some("reprise.notepad")),
    ];
    let sandboxed = HashSet::from([9999]);
    let shows = |sc: usize, id: &str, pid: u32| {
        has_window(
            &s.scopes[sc],
            &s.scopes,
            &entries,
            &[window(id, pid)],
            &sandboxed,
        )
    };
    assert!(shows(0, "anything", 41), "its client runs in the scope");
    assert!(
        !shows(0, "org.kde.ark", 40),
        "a client in another scope is that program's"
    );
    assert!(
        shows(1, "reprise.notepad", 9999),
        "a sandboxed client in no scope goes by its app id"
    );
    assert!(shows(1, "reprise.notepad", 0), "so does one with no pid");
    assert!(!shows(0, "reprise.notepad", 9999));
    assert!(
        !shows(1, "reprise.notepad", 8888),
        "a host client in no scope is another program's, whatever its app id"
    );
}

thread_local! {
    static ENDED: std::cell::RefCell<Vec<(String, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn record_end(unit: String, signal: bool, _: worker::Unheard) {
    ENDED.with_borrow_mut(|e| e.push((unit, signal)));
}

#[test]
fn end_task_on_a_program_that_answers_closes_its_windows_and_waits_for_it() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.end_task = record_end;
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    assert_eq!(
        ENDED.take(),
        [(unit.clone(), true)],
        "the program's scope is asked to close its windows"
    );
    assert!(t.asks.is_empty(), "End Now waits");
    assert!(matches!(&t.ending[..], [e] if e.target == Target::Scope(unit.clone())));
}

#[test]
fn end_task_without_word_on_a_program_showing_no_window_offers_end_now_until_it_ends() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.end_task = |_, _, unheard| unheard();
    let shown = || showing(vec![window("reprise.notepad", 40)]);
    t.take(shown(), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "Ark");
    let unit = program(&t, "Ark").unit.clone().unwrap();
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let up = |t: &TaskMgr| matches!(t.asks.up(), Some((_, Ask::EndUnheard(u))) if *u == unit);
    for _ in 0..2 {
        t.take(shown(), &mut ctx);
        assert!(up(&t) && t.asks.iter().count() == 1);
    }
    let mut gone = shown();
    gone.scopes.retain(|s| s.unit != unit);
    t.take(gone, &mut ctx);
    assert!(t.asks.is_empty(), "it ended by itself");

    t.take(shown(), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "Notepad");
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    t.take(shown(), &mut ctx);
    assert!(t.asks.is_empty(), "one showing a window is waited on");
    assert_eq!(t.ending.len(), 1);
}

/// Ark's scope beside a window of its program's whose client runs sandboxed outside it.
fn sandboxed_ark() -> Snapshot {
    let mut s = snapshot();
    s.procs.push(proc(9999, "ark", UID, 0.0, 1_024));
    s.windows = Some(vec![window("org.kde.ark", 9999)]);
    s.sandboxed = HashSet::from([9999]);
    s
}

#[test]
fn end_task_on_a_program_listed_for_a_sandboxed_window_closes_it_and_spares_the_scope() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.end_task = record_end;
    t.on_window = record_act;
    t.take(sandboxed_ark(), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(program(&t, "Ark").windows.len(), 1);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(ENDED.take().is_empty(), "the scope is never signalled");
    assert_eq!(
        ACTED.take(),
        [(9999, WindowAct::EndTask)],
        "the sandboxed window is asked to close"
    );
    let client = Target::Client {
        window: 9999,
        pid: 9999,
        start: 100 + 9999,
    };
    assert!(matches!(&t.ending[..], [e] if e.target == client));
    t.ending[0].since -= END_WAIT;
    t.take(sandboxed_ark(), &mut ctx);
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndNow(t))) if *t == client),
        "End Now ends the sandboxed client, not the scope"
    );
}

#[test]
fn end_now_on_one_of_two_same_named_programs_names_it_by_its_window_title() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.end_task = record_end;
    let mut s = snapshot();
    s.procs.push(proc(43, "notepad", UID, 0.0, 40_960));
    s.scopes.push(Scope {
        unit: "app-reprise-reprise\\x2dnotepad-4ax1x0.scope".into(),
        app: AppId::from_static("reprise-notepad"),
        pids: vec![43],
    });
    s.windows = Some(vec![
        titled(1, "reprise.notepad", 40, "a.txt - Notepad"),
        titled(2, "reprise.notepad", 43, "b.txt - Notepad"),
    ]);
    t.take(s, &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    t.set_hung(vec![("reprise.notepad".into(), 43)], &mut ctx);
    select_app(&mut t, &mut ctx, "b.txt - Notepad (Not Responding)");
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert_eq!(
        t.asks.up().map(|(b, _)| b.title.as_str()),
        Some("End Program - b.txt - Notepad")
    );
}

#[test]
fn end_task_on_a_sandboxed_program_not_responding_offers_end_now_for_its_client() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.end_task = record_end;
    t.take(sandboxed_ark(), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    t.set_hung(vec![("org.kde.ark".into(), 9999)], &mut ctx);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(
        matches!(
            t.asks.up(),
            Some((_, Ask::EndNow(Target::Client { pid: 9999, .. })))
        ),
        "End Now names the hung client"
    );
    assert_eq!(t.asks.len(), 1, "and nothing ends the scope");
}

#[test]
fn end_task_on_a_program_of_two_clients_not_responding_offers_end_now_for_each() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.on_window = record_act;
    let mut s = lone_snapshot(
        900,
        vec![
            calculator(),
            titled(8, "reprise.calc", LONE_PID + 1, "Calculator"),
        ],
    );
    s.procs.push(ProcRow {
        start: 901,
        ..proc(LONE_PID as i32 + 1, "calc", UID, 0.0, 1_024)
    });
    t.take(s, &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "reprise.calc");
    t.set_hung(vec![("reprise.calc".into(), LONE_PID)], &mut ctx);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let mut offered: Vec<(i32, u64)> = (t.asks.iter())
        .filter_map(|(_, a)| match a {
            Ask::EndNow(Target::Client { pid, start, .. }) => Some((*pid, *start)),
            _ => None,
        })
        .collect();
    offered.sort_unstable();
    assert_eq!(
        offered,
        [(LONE_PID as i32, 900), (LONE_PID as i32 + 1, 901)],
        "End Now for each client"
    );
    assert!(ACTED.take().is_empty(), "no window is asked to close");
}

#[test]
fn end_task_on_a_scoped_program_with_a_window_of_no_known_client_offers_end_now_for_the_scope() {
    let mut ctx = ctx();
    let mut t = mgr();
    let nameless = AppWindow {
        id: 2,
        ..window("org.kde.ark", 0)
    };
    let s = Snapshot {
        windows: Some(vec![titled(1, "org.kde.ark", 41, "Ark"), nameless]),
        ..snapshot()
    };
    t.take(s, &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    t.set_hung(vec![("org.kde.ark".into(), 41)], &mut ctx);
    assert_eq!(program(&t, "Ark").windows.len(), 2);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndNow(Target::Scope(u)))) if *u == unit),
        "End Now ends the scope"
    );
}

#[test]
fn end_task_is_done_once_the_program_shows_no_window_though_it_keeps_running() {
    let showing = |windows: Vec<AppWindow>| Snapshot {
        windows: Some(windows),
        ..snapshot()
    };
    let mut ctx = ctx();
    let mut t = mgr();
    t.end_task = record_end;
    t.take(showing(vec![window("org.kde.ark", 41)]), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    ENDED.take();
    t.ending[0].since -= END_WAIT;
    t.take(showing(Vec::new()), &mut ctx);
    assert!(
        t.ending.is_empty(),
        "its window closed, so End Task is done"
    );
    assert!(t.asks.is_empty(), "no End Now for a program left running");

    t.take(showing(vec![window("org.kde.ark", 41)]), &mut ctx);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    t.ending[0].since -= END_WAIT;
    t.take(showing(vec![window("org.kde.ark", 41)]), &mut ctx);
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndNow(Target::Scope(_))))),
        "a window still up after the wait is offered End Now"
    );
    t.take(showing(Vec::new()), &mut ctx);
    assert!(t.asks.is_empty(), "End Now goes once the window does");
}

#[test]
fn end_now_lets_go_of_the_processes_it_ended_at_once() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let fd = Rc::new(OwnedFd::from(std::fs::File::open("/dev/null").unwrap()));
    let held = Held {
        pid: 42,
        start: 0,
        fd: fd.clone(),
    };
    t.wait_for(Target::Processes(vec![held.clone()]), "helper".into());
    t.answered(Ask::EndNow(Target::Processes(vec![held])), Some(0), &ctx);
    assert!(t.ending.is_empty(), "nothing waits on it");
    assert_eq!(
        Rc::strong_count(&fd),
        1,
        "no pidfd is held until a sample shows the processes gone"
    );
}

#[test]
fn end_task_on_a_program_not_responding_offers_end_now_at_once() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.end_task = record_end;
    t.set_hung(vec![("org.kde.ark".into(), 41)], &mut ctx);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let unit = program(&t, "Ark").unit.clone().unwrap();
    assert!(matches!(t.asks.up(), Some((_, Ask::EndNow(Target::Scope(u)))) if *u == unit));
    assert!(
        t.ending.is_empty(),
        "nothing waits on a request it cannot answer"
    );
    assert!(ENDED.take().is_empty(), "no window is asked to close");
}

#[test]
fn always_on_top_is_ticked_kept_and_follows_the_window_menu() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(path.clone());
    let ticked = |t: &TaskMgr| {
        matches!(
            t.bar.menus[1].items()[0],
            MenuItem::Entry { checked: true, .. }
        )
    };
    assert_eq!(t.on_top(), Some(false));
    assert!(!ticked(&t));
    let act = t.menu_act(1, &[0]).expect("Options > Always On Top");
    t.act(act);
    assert!(ticked(&t) && t.on_top() == Some(true));
    let mut again = loaded(&mut ctx);
    again.restore(path.clone());
    assert_eq!(again.on_top(), Some(true), "it survives a restart");
    again.event(MAIN, Event::OnTop(false), &mut ctx);
    assert!(!ticked(&again), "the window menu unticks it");
    let mut third = loaded(&mut ctx);
    third.restore(path);
    assert_eq!(third.on_top(), Some(false), "and that is kept too");
}

#[test]
fn the_histories_take_each_sample() {
    let mut ctx = ctx();
    let t = loaded(&mut ctx);
    assert_eq!(t.cpu.latest(), Some(0.25));
    assert_eq!(t.cores.len(), 2);
    assert_eq!(t.mem.latest(), Some(0.25));
    assert_eq!(t.swap.latest(), Some(0.0));
}

#[test]
fn sizes_are_grouped_by_thousands() {
    assert_eq!(kb_text(40_960), "40,960 K");
    assert_eq!(count_text(1_234_567), "1,234,567");
    assert_eq!(count_text(999), "999");
}

#[test]
fn a_process_list_that_scrolls_has_no_horizontal_bar() {
    let mut ctx = ctx();
    let mut t = mgr();
    let mut snap = snapshot();
    snap.procs = (100..160)
        .map(|pid| proc(pid, "busy", UID, 0.0, 1_024))
        .collect();
    t.event(MAIN, Event::Resized, &mut ctx);
    t.take(snap, &mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let r = pages::layout(&t, &ctx).list_area;
    let lay = t.procs.layout(r, &ctx);
    assert!(
        lay.scrollbar.is_some(),
        "sixty rows that came after the window sized scroll"
    );
    assert!(lay.hscroll.is_none(), "the columns fit beside the bar");
}

#[test]
fn a_services_list_whose_rows_came_after_the_window_sized_has_no_horizontal_bar() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Services);
    t.event(MAIN, Event::Resized, &mut ctx);
    let rows = (0..60)
        .map(|i| {
            service(
                &format!("unit-{i}.service"),
                Manager::User,
                services::Status::Running,
                services::Startup::Manual,
            )
        })
        .collect();
    list_services(&mut t, &mut ctx, rows, true);
    let r = pages::layout(&t, &ctx).svc().list;
    let lay = t.svc.list.layout(r, &ctx);
    assert!(lay.scrollbar.is_some(), "sixty services scroll");
    assert!(lay.hscroll.is_none(), "the columns fit beside the bar");
}

/// Services with one unit whose name runs past Name's own width, and Name's width that shows it
/// whole.
fn long_unit_mgr(ctx: &mut Ctx) -> (TaskMgr, i32) {
    let mut t = loaded(ctx);
    open(&mut t, ctx, Page::Services);
    let mut rows = service_rows();
    rows.push(service(
        "app-org.reprise.RemoteDesktop@autostart.service",
        Manager::User,
        services::Status::Running,
        services::Startup::Automatic,
    ));
    list_services(&mut t, ctx, rows, true);
    pages::follow_form(&mut t, ctx);
    let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.controls().text);
    let whole = listview::cells_width(&t.svc.list.view.rows, 0, &ctx.text, px, u);
    assert!(
        whole > SvcCol::Name.width(),
        "the name runs past 150: {whole}"
    );
    (t, whole)
}

fn svc_widths(t: &TaskMgr) -> Vec<i32> {
    t.svc.list.view.columns.iter().map(|c| c.width).collect()
}

#[test]
fn services_name_shows_a_long_unit_whole_where_the_list_has_room() {
    let mut ctx = ctx();
    ctx.size = (640, 500);
    let (mut t, whole) = long_unit_mgr(&mut ctx);
    let narrow = svc_widths(&t);
    assert_eq!(
        narrow[1],
        SvcCol::Description.width(),
        "Description keeps its own width: {narrow:?}"
    );
    assert!(
        narrow[0] > SvcCol::Name.width() && narrow[0] < whole,
        "Name takes the room past it: {narrow:?}"
    );
    ctx.size = (1900, 1000);
    t.event(MAIN, Event::Resized, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    let wide = svc_widths(&t);
    assert_eq!(wide[0], whole, "Name shows the long unit whole: {wide:?}");
    assert!(
        wide[1] >= SvcCol::Description.width(),
        "Description keeps at least its own width: {wide:?}"
    );
    assert_eq!(wide[2..], narrow[2..], "the rest keep their widths");
    let r = pages::layout(&t, &ctx).svc().list;
    assert!(t.svc.list.layout(r, &ctx).hscroll.is_none());
    ctx.size = (640, 500);
    t.event(MAIN, Event::Resized, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(
        svc_widths(&t),
        narrow,
        "a smaller window takes Name's room back"
    );
}

#[test]
fn services_status_startup_and_group_show_every_value_whole_in_every_interface_and_font_size() {
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    for (i, bigger) in looks.into_iter().flat_map(|i| [(i, 0), (i, 4)]) {
        let mut theme = reprisekit::interfaces::theme_for(i);
        theme.fonts.size_px += bigger;
        let mut ctx = themed_ctx(theme);
        let mut t = loaded(&mut ctx);
        open(&mut t, &mut ctx, Page::Services);
        list_services(&mut t, &mut ctx, service_rows(), true);
        pages::follow_form(&mut t, &ctx);
        let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.controls().text);
        for c in [SvcCol::Status, SvcCol::Startup, SvcCol::Group] {
            let at = t.svc.cols.iter().position(|&k| k == c).unwrap();
            let width = t.svc.list.view.columns[at].width;
            for v in c.values() {
                let need = listview::cell_width(&v, &ctx.text, px, u);
                assert!(
                    width >= need,
                    "{i:?} +{bigger} px {c:?} shows {v:?} whole: {width} >= {need}"
                );
            }
        }
    }
}

/// Titles twice as long stand in for a longer translation.
#[test]
fn services_titles_of_a_longer_language_show_whole_sorted_or_not_in_every_interface() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = loaded(&mut ctx);
        open(&mut t, &mut ctx, Page::Services);
        list_services(&mut t, &mut ctx, service_rows(), true);
        for col in &mut t.svc.list.view.columns {
            col.title = format!("{0} {0}", col.title);
        }
        for k in 0..t.svc.cols.len() {
            t.sort_services(k);
            pages::follow_form(&mut t, &ctx);
            let lay = t.svc.list.layout(pages::layout(&t, &ctx).svc().list, &ctx);
            let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
            let over = listview::header_overflows(&t.svc.list.view, &lay, &ctx.text, &p, px);
            assert!(
                over.is_empty(),
                "{i:?} sorted by {:?}: every title fits: {over:?}",
                t.svc.cols[k]
            );
        }
    }
}

/// A label twice as long stands in for a longer translation.
#[test]
fn the_services_filter_label_holds_its_text_and_the_field_follows_it_in_every_interface() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let english = tr!("svc-filter");
        for label in [english.clone(), format!("{english} {english}")] {
            let (inner, check) = (Rect::new(0, 0, 420, 40), tr!("svc-failed-only"));
            let row = pages::FilterRow::new(inner, &label, &check, &ctx);
            let f = Form::new(row.items(inner, &label, &check, "").into());
            let mut c = Canvas::new(440, 40);
            reprisekit::controls::form::draw(&mut c, &ctx.text, &p, &f, false, px);
            let (shown, _) = reprisekit::text::split_mnemonic(&label);
            let advance = ctx.text.measure(&shown, false, px);
            let at = f.rect(pages::FILTER_LABEL).expect("the filter label");
            let field = f.rect(pages::FILTER).expect("the filter field");
            assert!(
                advance <= at.width,
                "{i:?} {label:?}: {advance} px fit in {at:?}"
            );
            assert!(
                field.x >= at.x + advance + 4,
                "{i:?} {label:?}: field at {field:?}"
            );
            if label == english {
                assert_eq!(
                    (at.width, field.x),
                    (40, 42),
                    "{i:?}: English keeps its row"
                );
            }
        }
    }
}

/// Check box labels two and three times as long stand in for a longer translation.
#[test]
fn the_services_filter_row_stays_inside_the_page_at_the_least_size_in_every_interface() {
    reprisekit::pins::fonts();
    let interfaces = [Interface::Classic, Interface::Blue, Interface::Glass];
    for (i, size) in interfaces.into_iter().flat_map(|i| [(i, 100), (i, 150)]) {
        let theme = reprisekit::interfaces::theme_for(i).with_text_size(size);
        let mut ctx = themed_ctx(theme).with_size(pages::MIN);
        let mut t = loaded(&mut ctx);
        open(&mut t, &mut ctx, Page::Services);
        let lay = pages::layout(&t, &ctx);
        let inner = ctx.theme.text.within_rect(lay.inner);
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let (label, english) = (tr!("svc-filter"), tr!("svc-failed-only"));
        let longer = [
            english.clone(),
            format!("{english} {english}"),
            format!("{english} {english} {english}"),
        ];
        // Three times as long runs past the least size's page at 150% even on its own line.
        let checks = if size == 100 {
            &longer[..]
        } else {
            &longer[..2]
        };
        for (k, check) in checks.iter().enumerate() {
            let row = pages::FilterRow::new(inner, &label, check, &ctx);
            let svc = pages::RowLabels {
                failed: check.clone(),
                ..pages::RowLabels::shown()
            };
            let list = pages::layout_with(&t, &ctx, Some(&svc)).svc().list;
            let f = Form::new(row.items(inner, &label, check, "").into());
            let mut c = Canvas::new(pages::MIN.0 as u32, pages::MIN.1 as u32);
            reprisekit::controls::form::draw(&mut c, &ctx.text, &p, &f, false, px);
            let inked = (0..c.height as i32)
                .flat_map(|y| (0..c.width as i32).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) >> 24 != 0);
            for (x, y) in inked {
                assert!(
                    lay.inner.contains(x, y) && y < list.y,
                    "{i:?} at {size}% {check:?}: ink at ({x}, {y}) inside the page's {:?} \
                     above the list at {list:?}",
                    lay.inner
                );
            }
            let field = f.rect(pages::FILTER).expect("the filter field");
            let boxed = f.rect(pages::FAILED).expect("the failed-only check box");
            let one_line = boxed.y < field.bottom();
            match (k, size) {
                (0, 100) => assert!(
                    one_line && field.width == 200 && row.height == 21,
                    "{i:?}: English keeps its row, the field at {field:?}"
                ),
                (1, 100) => assert!(
                    one_line && (120..200).contains(&field.width),
                    "{i:?}: the field narrows to {field:?} and the check box stays beside it"
                ),
                (2, 100) => assert!(
                    !one_line && boxed.y > field.bottom() && field.width == 200,
                    "{i:?}: the check box at {boxed:?} takes its own line under {field:?}, \
                     which takes its whole 200 px again"
                ),
                _ => {}
            }
        }
        if size != 100 {
            continue;
        }
        let shown = lay.svc().list.y - lay.inner.y;
        assert_eq!(
            shown, 27,
            "{i:?}: in English the list starts under the one-line row"
        );
        let svc = pages::RowLabels {
            failed: longer[2].clone(),
            ..pages::RowLabels::shown()
        };
        let wrapped = pages::layout_with(&t, &ctx, Some(&svc)).svc().list;
        assert_eq!(
            (wrapped.y - lay.svc().list.y, wrapped.bottom()),
            (19, lay.svc().list.bottom()),
            "{i:?}: the list starts a 19 px line lower under the wrapped row and ends where it did"
        );
    }
}

/// A label twice as long stands in for a longer translation.
#[test]
fn the_system_services_check_box_takes_a_line_above_the_buttons_when_they_would_cut_it() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i)).with_size(pages::MIN);
        let mut t = loaded(&mut ctx);
        open(&mut t, &mut ctx, Page::Services);
        let lay = pages::layout(&t, &ctx);
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let start = t.form.rect(pages::START).expect("the Start button");
        let english = pages::RowLabels::shown().system;
        let longer = format!("{english} {english}");
        for label in [&english, &longer] {
            let svc = pages::RowLabels {
                system: label.clone(),
                ..pages::RowLabels::shown()
            };
            let wide = pages::layout_with(&t, &ctx, Some(&svc));
            let (x, y) = wide.svc().system.check;
            let f = Form::new(vec![form::Item::check(pages::SYSTEM, x, y, label)]);
            let mut c = Canvas::new(pages::MIN.0 as u32, pages::MIN.1 as u32);
            reprisekit::controls::form::draw(&mut c, &ctx.text, &p, &f, false, px);
            let inked: Vec<_> = (0..c.height as i32)
                .flat_map(|y| (0..c.width as i32).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) >> 24 != 0)
                .collect();
            let right = inked
                .iter()
                .map(|&(x, _)| x)
                .max()
                .expect("the check box's ink");
            let (top, bottom) = inked
                .iter()
                .fold((i32::MAX, 0), |(lo, hi), &(_, y)| (lo.min(y), hi.max(y)));
            if *label == english {
                assert_eq!(
                    ((x, y), wide.svc().system.lift, wide.svc().list),
                    ((lay.inner.x, start.y + 5), 0, lay.svc().list),
                    "{i:?}: English keeps its check box beside the buttons"
                );
                assert!(
                    right < start.x,
                    "{i:?}: the label ends at {right}, left of {start:?}"
                );
            } else {
                assert!(
                    wide.svc().system.lift == 19
                        && wide.svc().list.bottom() == lay.svc().list.bottom() - 19
                        && top > wide.svc().list.bottom()
                        && bottom < start.y
                        && right < wide.inner.right(),
                    "{i:?}: the check box takes the line between the list ending at {} and the \
                     buttons at {start:?}, its ink {top}..={bottom} and to x {right}",
                    wide.svc().list.bottom()
                );
            }
        }
    }
}

/// Status texts lengthened a letter at a time stand in for a longer translation, up to the
/// first that no longer fits beside the count and CPU panels' widest widths.
#[test]
fn the_status_panels_hold_their_text_at_the_least_size_in_every_interface() {
    use reprisekit::controls::statusbar;
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i)).with_size(pages::MIN);
        let mut t = loaded(&mut ctx);
        open(&mut t, &mut ctx, Page::Services);
        let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
        let r = Rect::new(0, 0, pages::MIN.0, statusbar::HEIGHT);
        let english = pages::status_bar(&t, &ctx);
        assert!(
            english.panels[0].width >= 110 && english.panels[1].width >= 110,
            "{i:?}: English keeps the count and CPU panels' widest widths: {:?}",
            english.panels
        );
        let narrowed = (0..60).find_map(|n| {
            let longer = |s: &str| format!("{s} {}", "x".repeat(n));
            let shown = ["Your processes: 312", "CPU Usage: 7%", "Memory: 42%"].map(longer);
            let widest = [
                vec![
                    longer("Your processes: 9999"),
                    longer("All processes: 9999"),
                ],
                vec![longer("CPU Usage: 100%")],
                vec![longer("Memory: 100%")],
            ];
            let pad = statusbar::EXPLORER_TEXT_PAD;
            let wide = statusbar::fit_width(&ctx.text, &widest[1][0], px, pad, u);
            let sb = pages::status_panels(shown, widest, &ctx);
            (sb.panels[1].width < wide).then_some(sb)
        });
        let sb = narrowed.expect("a text long enough to narrow the panels");
        let rects = statusbar::layout(&sb, r, u);
        for (k, (panel, rect)) in sb.panels.iter().zip(&rects).enumerate() {
            let grip = if k + 1 == rects.len() {
                statusbar::GRIP_ROOM
            } else {
                0
            };
            let need = u.len(statusbar::fit_width(
                &ctx.text,
                &panel.text,
                px,
                panel.pad,
                u,
            )) + grip;
            assert!(
                need <= rect.width,
                "{i:?}: {:?} needs {need} px of {rect:?}",
                panel.text
            );
        }
    }
}

/// Labels five letters longer stand in for a longer translation.
#[test]
fn the_page_buttons_widen_for_their_labels_along_the_right_at_the_least_size_in_every_interface() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let ctx = themed_ctx(reprisekit::interfaces::theme_for(i)).with_size(pages::MIN);
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let inner = Rect::new(13, 40, 414, 280);
        let english = [
            (pages::END_PROCESS, 90, tr!("apps-end-process")),
            (pages::END_TASK, 75, tr!("end-task")),
            (pages::SWITCH_TO, 75, tr!("switch-to")),
            (pages::NEW_TASK, 75, tr!("new-task")),
        ];
        let longer = english
            .clone()
            .map(|(id, least, label)| (id, least, format!("{label} xxxxx")));
        for buttons in [english.clone(), longer] {
            let f = Form::new(pages::button_row(&ctx, inner, inner.x, 300, 0, &buttons));
            f.drawn_with(&p);
            let over = f.overflows(&ctx.text, px);
            assert!(over.is_empty(), "{i:?}: every label fits: {over:?}");
            let rects: Vec<Rect> = buttons.iter().map(|b| f.rect(b.0).unwrap()).collect();
            assert_eq!(
                rects[3].right(),
                inner.right(),
                "{i:?}: the row ends at the right"
            );
            for pair in rects.windows(2) {
                assert_eq!(pair[1].x - pair[0].right(), 6, "{i:?}: {pair:?} 6 px apart");
            }
            assert!(
                rects[0].x > inner.x,
                "{i:?}: the row stays inside {inner:?}"
            );
            if buttons[0].2 == english[0].2 {
                let widths: Vec<i32> = rects.iter().map(|r| r.width).collect();
                assert_eq!(widths, [90, 75, 75, 75], "{i:?}: English keeps its widths");
            }
        }
    }
}

/// Labels twice as long stand in for a longer translation.
#[test]
fn doubled_page_button_labels_narrow_the_row_to_its_bound_at_the_least_size_in_every_interface() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let ctx = themed_ctx(reprisekit::interfaces::theme_for(i)).with_size(pages::MIN);
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let inner = Rect::new(13, 40, 414, 280);
        let doubled = |s: String| format!("{s} {s}");
        let apps = [
            (pages::END_PROCESS, 90, tr!("apps-end-process")),
            (pages::END_TASK, 75, tr!("end-task")),
            (pages::SWITCH_TO, 75, tr!("switch-to")),
            (pages::NEW_TASK, 75, tr!("new-task")),
        ]
        .map(|(id, least, label)| (id, least, doubled(label)));
        let svc = pages::svc_buttons(&pages::RowLabels::shown())
            .map(|(id, least, label)| (id, least, doubled(label)));
        let all = doubled(tr!("all-users"));
        let rows = [
            (
                inner.x,
                pages::button_row(&ctx, inner, inner.x, 300, 0, &apps),
            ),
            (
                inner.x,
                pages::button_row(&ctx, inner, inner.x, 300, 0, &svc),
            ),
            (
                inner.x + pages::check_w(&ctx, &all),
                pages::processes_row(&ctx, inner, 300, &all, doubled(tr!("end-process"))),
            ),
        ];
        let english = pages::button_row(
            &ctx,
            inner,
            inner.x,
            300,
            0,
            &pages::svc_buttons(&pages::RowLabels::shown()),
        );
        let spans: Vec<(i32, i32)> = english
            .iter()
            .map(|it| (it.rect.x - inner.right(), it.rect.width))
            .collect();
        assert_eq!(
            spans,
            [(-237, 75), (-156, 75), (-75, 75)],
            "{i:?}: English Services buttons keep their places"
        );
        let apps_cut = rows[0].1.iter().any(|it| {
            matches!(&it.control, form::Control::Button { label, .. } if label.ends_with("..."))
        });
        assert!(apps_cut, "{i:?}: doubled Applications labels are cut");
        for (bound, items) in rows {
            let shown: Vec<(&str, String)> = (items.iter())
                .filter_map(|it| match &it.control {
                    form::Control::Button { label, .. } => Some((it.id, label.clone())),
                    _ => None,
                })
                .collect();
            let ids: Vec<&str> = shown.iter().map(|b| b.0).collect();
            let f = Form::new(items);
            f.drawn_with(&p);
            let over = f.overflows(&ctx.text, px);
            assert!(over.is_empty(), "{i:?}: every label fits: {over:?}");
            let rects: Vec<Rect> = ids.iter().map(|id| f.rect(id).unwrap()).collect();
            assert!(
                rects[0].x >= bound && rects[rects.len() - 1].right() == inner.right(),
                "{i:?}: {ids:?} at {rects:?} run from past {bound} to {}",
                inner.right()
            );
            for pair in rects.windows(2) {
                assert_eq!(pair[1].x - pair[0].right(), 6, "{i:?}: {pair:?} 6 px apart");
            }
            for ((id, label), r) in shown.iter().zip(&rects) {
                let need = form::button_need(&ctx.text, label, px, ctx.theme.text);
                assert!(need <= r.width, "{i:?}: {id} shows {label:?} within {r:?}");
            }
        }
    }
}

/// Labels twice as long stand in for a longer translation.
#[test]
fn the_networking_check_boxes_take_lines_above_the_buttons_when_their_labels_do_not_fit() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = loaded(&mut ctx);
        open(&mut t, &mut ctx, Page::Networking);
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let english = pages::RowLabels::shown();
        for size in [pages::CLIENT, pages::MIN] {
            ctx.size = size;
            let lay = pages::layout(&t, &ctx);
            let by = lay.buttons_y;
            let at = lay.net().checks.at.map(|(x, y)| (x - lay.inner.x, y - by));
            assert_eq!(
                (at, lay.net().list),
                ([(0, 5), (130, 5), (260, 5)], lay.list_area),
                "{i:?} at {size:?}: English keeps its row"
            );
        }
        let labels = pages::RowLabels {
            net: english.net.clone().map(|l| format!("{l} {l}")),
            ..pages::RowLabels::shown()
        };
        let lay = pages::layout_with(&t, &ctx, Some(&labels));
        let net = lay.net();
        let ids = [pages::HIDE_LISTENING, pages::HIDE_LOOPBACK, pages::GROUP];
        let checks = (ids.into_iter().zip(net.checks.at.iter().zip(&labels.net)))
            .map(|(id, (&(x, y), label))| form::Item::check(id, x, y, label));
        let inner = lay.inner;
        let page = form::Item::label_at("page", inner.x, inner.y, inner.width, "");
        let f = Form::new(checks.chain([page]).collect());
        f.drawn_with(&p);
        let over = f.overflows(&ctx.text, px);
        assert!(over.is_empty(), "{i:?}: every label fits: {over:?}");
        let ys: std::collections::BTreeSet<i32> = net.checks.at.iter().map(|a| a.1).collect();
        assert!(
            ys.len() > 1,
            "{i:?}: the check boxes wrap at {:?}",
            net.checks.at
        );
        let lines = ys.len() as i32 - 1;
        assert_eq!(
            (net.checks.lift, net.list.bottom()),
            (19 * lines, lay.list_area.bottom() - 19 * lines),
            "{i:?}: the list ends a 19 px line higher for each line above the buttons"
        );
        let top = *ys.first().unwrap();
        assert!(
            top > net.list.bottom(),
            "{i:?}: the top line under the list"
        );
    }
}

/// Tab labels twice as long stand in for a longer translation.
#[test]
fn tabs_that_wrap_to_two_rows_push_the_page_under_their_lower_row_in_every_interface() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i)).with_size(pages::MIN);
        let mut t = loaded(&mut ctx);
        open(&mut t, &mut ctx, Page::Services);
        let one_row = pages::layout(&t, &ctx);
        for label in &mut t.tabs.labels {
            *label = format!("{label} {label}");
        }
        let lay = pages::layout(&t, &ctx);
        let rows: std::collections::BTreeSet<_> = lay.tabs.iter().map(|r| r.bottom()).collect();
        let lowest = *rows.last().expect("tabs");
        assert!(
            rows.len() == 2
                && lay.page.y == lowest
                && lay.page.y == one_row.page.y + 18
                && lay.page.bottom() == one_row.page.bottom(),
            "{i:?}: the page at {:?} starts under the lower of the rows ending at {rows:?}",
            lay.page
        );
        let top = lay.tabs.iter().map(|r| r.y).min().expect("tabs");
        let upper = (0..lay.tabs.len())
            .find(|&k| lay.tabs[k].y == top)
            .expect("a tab on the upper row");
        let at = lay.tabs[upper];
        press_at(
            &mut t,
            &mut ctx,
            (at.x + at.width / 2, at.y + at.height / 2),
        );
        let opened = pages::layout(&t, &ctx);
        assert_eq!(
            (t.tabs.open, opened.page.y),
            (upper, lay.page.y),
            "{i:?}: a press on the upper row opens its tab and the page stays put"
        );
        assert_eq!(
            opened.tabs[upper].bottom(),
            lowest,
            "{i:?}: the open tab's row comes down to meet the page"
        );
    }
}

#[test]
fn services_name_the_user_sized_keeps_its_width_through_rereads_and_resizes() {
    let mut ctx = ctx();
    ctx.size = (1900, 1000);
    let (mut t, whole) = long_unit_mgr(&mut ctx);
    assert_eq!(svc_widths(&t)[0], whole);
    let r = pages::layout(&t, &ctx).svc().list;
    let l = t.svc.list.layout(r, &ctx);
    let (edge, y) = (
        l.header.x + l.col_w(&t.svc.list.view.columns[0]),
        l.header.y + 4,
    );
    press_at(&mut t, &mut ctx, (edge, y));
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: edge - 60, y }),
        &mut ctx,
    );
    click_release(&mut t, &mut ctx, (edge - 60, y));
    pages::follow_form(&mut t, &ctx);
    let dragged = svc_widths(&t)[0];
    assert_eq!(dragged, whole - 60, "the drag holds");
    list_services(&mut t, &mut ctx, service_rows(), true);
    t.event(MAIN, Event::Resized, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(svc_widths(&t)[0], dragged, "a reread and a resize keep it");
}

#[test]
fn a_maximized_window_keeps_short_cells_beside_their_figures_on_every_list() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.take(crate::netpage::tests::with_net(snapshot()), &mut ctx);
    t.users.own = Some("2".into());
    crate::userpage::tests::list_users(&mut t, &mut ctx, true);
    let widths = |t: &TaskMgr, page: Page| -> Vec<i32> {
        let cols = match page {
            Page::Applications => &t.apps.view.columns,
            Page::Processes => &t.procs.view.columns,
            Page::Networking => &t.net.list.view.columns,
            Page::Services => &t.svc.list.view.columns,
            _ => &t.users.list.view.columns,
        };
        cols.iter().map(|c| c.width).collect()
    };
    let pages = [
        Page::Applications,
        Page::Processes,
        Page::Networking,
        Page::Services,
        Page::Users,
    ];
    let mut before = Vec::new();
    for page in pages {
        open(&mut t, &mut ctx, page);
        pages::follow_form(&mut t, &ctx);
        before.push(widths(&t, page));
    }
    ctx.size = (1900, 1000);
    t.event(MAIN, Event::Resized, &mut ctx);
    for (page, was) in pages.into_iter().zip(before) {
        open(&mut t, &mut ctx, page);
        pages::follow_form(&mut t, &ctx);
        let now = widths(&t, page);
        assert_eq!(
            now, was,
            "{page:?} keeps the widths it has at its first size"
        );
        let list = pages::layout(&t, &ctx).list.unwrap();
        let used: i32 = now.iter().map(|&w| ctx.theme.text.len(w)).sum();
        assert!(
            list.width - used >= 1000,
            "{page:?} leaves the room past its last column: {used} of {}",
            list.width
        );
    }
}

/// [`service_rows`] and a unit whose description says "Disk Manager" `times` times.
fn long_description_rows(times: usize) -> Vec<services::Service> {
    let mut rows = service_rows();
    let mut long = service(
        "udisks2.service",
        Manager::System,
        services::Status::Running,
        services::Startup::Automatic,
    );
    long.description = vec!["Disk Manager"; times].join(" and ");
    rows.push(long);
    rows
}

/// Services listing [`long_description_rows`], and Description's width that shows the long one
/// whole.
fn long_description_mgr(ctx: &mut Ctx, times: usize) -> (TaskMgr, i32) {
    let mut t = loaded(ctx);
    open(&mut t, ctx, Page::Services);
    list_services(&mut t, ctx, long_description_rows(times), true);
    pages::follow_form(&mut t, ctx);
    let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.controls().text);
    let whole = listview::cells_width(&t.svc.list.view.rows, 1, &ctx.text, px, u);
    (t, whole)
}

#[test]
fn a_maximized_services_list_widens_description_only_as_far_as_its_widest_cell() {
    let mut ctx = ctx();
    let (mut t, whole) = long_description_mgr(&mut ctx, 8);
    let first = svc_widths(&t);
    assert!(
        first[1] < whole,
        "the first size cuts the long description: {first:?}, {whole}"
    );
    ctx.size = (1900, 1000);
    t.event(MAIN, Event::Resized, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    let wide = svc_widths(&t);
    assert_eq!(wide[1], whole, "Description shows it whole: {wide:?}");
    assert_eq!(
        [&wide[..1], &wide[2..]],
        [&first[..1], &first[2..]],
        "the rest keep their widths"
    );
    let list = pages::layout(&t, &ctx).svc().list;
    let used: i32 = wide.iter().map(|&w| ctx.theme.text.len(w)).sum();
    assert!(
        list.width - used >= 500,
        "the room past Group stays empty: {used} of {}",
        list.width
    );
}

#[test]
fn a_maximized_services_list_gives_a_description_wider_than_the_room_all_of_it() {
    let mut ctx = ctx();
    ctx.size = (1900, 1000);
    let (t, whole) = long_description_mgr(&mut ctx, 64);
    let r = pages::layout(&t, &ctx).svc().list;
    let lay = t.svc.list.layout(r, &ctx);
    let w = svc_widths(&t);
    assert!(w[1] < whole, "the description runs past the room: {w:?}");
    let used: i32 = w.iter().map(|&w| lay.text.len(w)).sum();
    assert_eq!(used, lay.body.width, "the columns fill the list: {w:?}");
    assert!(lay.hscroll.is_none(), "no sideways bar");
}

#[test]
fn per_core_graphs_wrap_past_eight() {
    let r = reprisekit::raster::Rect::new(0, 0, 200, 100);
    assert_eq!(perf::core_rects(r, 2).len(), 2);
    let twelve = perf::core_rects(r, 12);
    assert_eq!(twelve[8].y, twelve[0].y + twelve[0].height + 3);
    assert!(perf::core_rects(r, 0).is_empty());
}

pub(crate) use reprisekit::pins::fnv;

/// [`reprisekit::pins::check_file`] on `tests/pins/<name>.txt`.
#[track_caller]
pub(crate) fn pins(name: &str, got: &[(String, u64)]) {
    let path = reprisekit::crate_dir!()
        .join("tests/pins")
        .join(format!("{name}.txt"));
    reprisekit::pins::check_file(&path, got);
}

#[test]
fn the_lists_of_a_wide_window_are_pinned_in_every_interface_at_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        ctx.size = (1280, 600);
        let mut t = loaded(&mut ctx);
        t.take(crate::netpage::tests::with_net(snapshot()), &mut ctx);
        t.users.own = Some("2".into());
        crate::userpage::tests::list_users(&mut t, &mut ctx, true);
        list_services(&mut t, &mut ctx, long_description_rows(8), true);
        for page in [
            Page::Applications,
            Page::Processes,
            Page::Networking,
            Page::Users,
            Page::Services,
        ] {
            open(&mut t, &mut ctx, page);
            click_row(&mut t, &mut ctx, 0);
            t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
            for d in [1, 2] {
                t.follow_scale(MAIN, d, &mut ctx);
                let (w, h) = ctx.size;
                let mut c = Canvas::with_scale(w as u32, h as u32, d);
                ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
                got.push((format!("{i:?} {page:?} wide @{d}"), fnv(&c)));
            }
        }
    }
    pins("wide", &got);
}

#[test]
fn the_pages_are_pinned_in_every_interface_at_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = loaded(&mut ctx);
        for v in [0.1, 0.6, 0.3, 0.9, 0.4] {
            t.cpu.push(v);
            t.mem.push(v / 2.0);
        }
        for page in Page::ALL {
            open(&mut t, &mut ctx, page);
            if page == Page::Processes {
                click_row(&mut t, &mut ctx, 1);
            }
            if page == Page::Services {
                list_services(&mut t, &mut ctx, service_rows(), true);
                click_row(&mut t, &mut ctx, 0);
            }
            if page == Page::Users {
                t.users.own = Some("2".into());
                crate::userpage::tests::list_users(&mut t, &mut ctx, true);
                click_row(&mut t, &mut ctx, 0);
            }
            if page == Page::Networking {
                t.take(crate::netpage::tests::with_net(snapshot()), &mut ctx);
                click_row(&mut t, &mut ctx, 0);
            }
            t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
            for d in [1, 2] {
                t.follow_scale(MAIN, d, &mut ctx);
                let (w, h) = ctx.size;
                let mut c = Canvas::with_scale(w as u32, h as u32, d);
                ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
                got.push((format!("{i:?} {page:?} @{d}"), fnv(&c)));
            }
        }
        open(&mut t, &mut ctx, Page::Networking);
        t.event(MAIN, alt('l'), &mut ctx);
        t.event(MAIN, alt('g'), &mut ctx);
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Networking grouped @{d}"), fnv(&c)));
        }
        open(&mut t, &mut ctx, Page::Services);
        let mut rows = service_rows();
        rows[1].status = services::Status::Failed;
        list_services(&mut t, &mut ctx, rows, true);
        t.event(MAIN, alt('a'), &mut ctx);
        t.event(MAIN, alt('i'), &mut ctx);
        for ch in "sy".chars() {
            t.event(MAIN, typed(ch), &mut ctx);
        }
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Services filtered @{d}"), fnv(&c)));
        }
        t.event(MAIN, alt('a'), &mut ctx);
        t.event(MAIN, alt('i'), &mut ctx);
        for _ in 0..2 {
            t.event(MAIN, backspace(), &mut ctx);
        }
        t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
        list_services(&mut t, &mut ctx, service_rows(), true);
        open(&mut t, &mut ctx, Page::Applications);
        t.set_hung(vec![("org.kde.ark".into(), 41)], &mut ctx);
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Applications not responding @{d}"), fnv(&c)));
        }
        t.set_hung(Vec::new(), &mut ctx);
        t.take(with_others(notepads()), &mut ctx);
        open_ark(&mut t, &mut ctx);
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Applications open @{d}"), fnv(&c)));
        }
        t.exe_of = ark_file;
        open(&mut t, &mut ctx, Page::Processes);
        click_row(&mut t, &mut ctx, 0);
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            t.event(MAIN, key(keysym::MENU), &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Processes menu @{d}"), fnv(&c)));
            t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
        }
        t.act(Act::SelectColumns);
        let main = ctx.size;
        ctx.size = ctx.forms().text.size(t.pick.as_ref().unwrap().size());
        for d in [1, 2] {
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(PICK, &mut c, ctx));
            got.push((format!("{i:?} Select Columns @{d}"), fnv(&c)));
        }
        ctx.size = main;
        t.pick = None;
        open(&mut t, &mut ctx, Page::Services);
        click_row(&mut t, &mut ctx, 2);
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            t.event(MAIN, key(keysym::MENU), &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Services menu @{d}"), fnv(&c)));
            t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
        }
        t.svc.read_log = |_, _, _| {};
        t.open_log(&ctx);
        let log = t.svc.log.as_mut().unwrap();
        // An entry's time follows the local time zone, which the pin environment leaves alone.
        log.show(Err(services::LogError::Exited(
            1,
            "No journal files were found.".into(),
        )));
        ctx.size = ctx.forms().text.size(servicelog::CLIENT);
        for d in [1, 2] {
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(LOG, &mut c, ctx));
            got.push((format!("{i:?} Service log @{d}"), fnv(&c)));
        }
        ctx.size = main;
        t.take(crate::netpage::tests::with_net(snapshot()), &mut ctx);
        open(&mut t, &mut ctx, Page::Applications);
        let app_net = [
            TreeCol::Name,
            TreeCol::Connections,
            TreeCol::TcpIn,
            TreeCol::TcpOut,
        ];
        t.set_cols(
            Page::Applications,
            app_net.map(PickCol::App).into(),
            &mut ctx,
        );
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Applications socket columns @{d}"), fnv(&c)));
        }
        let now = Instant::now();
        let cdn = "198.51.100.7".parse().unwrap();
        t.net.hosts.know(cdn, "cdn.example.net", now);
        open(&mut t, &mut ctx, Page::Networking);
        use crate::netpage::Col as NetCol;
        let optional = [
            NetCol::Process,
            NetCol::Remote,
            NetCol::RemoteHost,
            NetCol::Rtt,
            NetCol::Retransmits,
            NetCol::SendQueue,
            NetCol::RecvQueue,
        ];
        t.set_cols(
            Page::Networking,
            optional.map(PickCol::Net).into(),
            &mut ctx,
        );
        t.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        for d in [1, 2] {
            t.follow_scale(MAIN, d, &mut ctx);
            let (w, h) = ctx.size;
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            got.push((format!("{i:?} Networking optional columns @{d}"), fnv(&c)));
        }
    }
    pins("pages", &got);
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_pages() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = loaded(&mut ctx);
        t.take(with_others(notepads()), &mut ctx);
        open_ark(&mut t, &mut ctx);
        for k in 0..60 {
            t.cpu.push(0.4 + (f64::from(k) * 0.4).sin() * 0.3);
            t.mem.push(0.3);
            t.swap.push(0.05);
        }
        for page in Page::ALL {
            open(&mut t, &mut ctx, page);
            if page == Page::Services {
                list_services(&mut t, &mut ctx, service_rows(), true);
            }
            if page == Page::Networking {
                t.take(crate::netpage::tests::with_net(snapshot()), &mut ctx);
            }
            if page == Page::Users {
                t.users.own = Some("2".into());
                crate::userpage::tests::list_users(&mut t, &mut ctx, true);
                click_row(&mut t, &mut ctx, 0);
            }
            let (w, h) = ctx.size;
            for d in [1, 2] {
                let mut c = Canvas::with_scale(w as u32, h as u32, d);
                ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
                reprisekit::raster::write_preview(&c, &format!("taskmgr-{i:?}-{page:?}@{d}.png"));
            }
        }
        open(&mut t, &mut ctx, Page::Services);
        t.event(MAIN, alt('i'), &mut ctx);
        for ch in "sy".chars() {
            t.event(MAIN, typed(ch), &mut ctx);
        }
        let (w, h) = ctx.size;
        for d in [1, 2] {
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(MAIN, &mut c, ctx));
            reprisekit::raster::write_preview(&c, &format!("taskmgr-{i:?}-filtered@{d}.png"));
        }
        ctx.size = pages::MIN;
        t.event(MAIN, Event::Resized, &mut ctx);
        let mut c = Canvas::new(pages::MIN.0 as u32, pages::MIN.1 as u32);
        t.draw(MAIN, &mut c, &ctx);
        reprisekit::raster::write_preview(&c, &format!("taskmgr-{i:?}-services-min.png"));
        t.act(Act::SelectColumns);
        ctx.size = ctx.forms().text.size(t.pick.as_ref().unwrap().size());
        let (w, h) = ctx.size;
        for d in [1, 2] {
            let mut c = Canvas::with_scale(w as u32, h as u32, d);
            ctx.at_scale(d, |ctx| t.draw(PICK, &mut c, ctx));
            reprisekit::raster::write_preview(&c, &format!("taskmgr-{i:?}-columns@{d}.png"));
        }
    }
}

fn right_click(t: &mut TaskMgr, ctx: &mut Ctx, (x, y): (i32, i32)) {
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: repriseapp::BTN_RIGHT,
            time: 0,
            mods: Mods::default(),
        }),
        ctx,
    );
}

fn view_marks(t: &TaskMgr) -> Vec<bool> {
    let view = t.bar.menus[2].at(&[3]).unwrap();
    (view.items().iter())
        .map(|i| matches!(i, MenuItem::Entry { checked: true, .. }))
        .collect()
}

#[test]
fn the_cpu_graph_menu_picks_the_same_view_as_the_view_menu() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Performance);
    let lay = pages::layout(&t, &ctx).perf.unwrap();
    right_click(&mut t, &mut ctx, centre(perf::cpu_graph(&lay).unwrap()));
    assert!(t.popup.is_some());
    assert!(
        t.popup(MAIN, &ctx).is_some(),
        "the menu is hosted on a popup"
    );
    for k in [keysym::DOWN, keysym::DOWN, keysym::RETURN] {
        t.event(MAIN, key(k), &mut ctx);
    }
    assert!(t.popup.is_none());
    assert!(t.per_core, "One Graph Per CPU");
    assert_eq!(view_marks(&t), [false, true], "View > CPU History follows");

    t.event(MAIN, key(keysym::MENU), &mut ctx);
    assert!(
        t.popup.is_some(),
        "the Menu key opens it on the Performance page"
    );
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert!(!t.per_core, "by keyboard its first row is picked");
    assert_eq!(view_marks(&t), [true, false]);

    t.perf.list.select_row(Some(1));
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    assert!(t.popup.is_none(), "no menu while another pane shows");
    let mem = pages::layout(&t, &ctx).perf.unwrap();
    right_click(&mut t, &mut ctx, centre(mem.rows[0].graphs[0].group));
    assert!(t.popup.is_none(), "the memory graph has no menu");
}

#[test]
fn shift_f10_opens_the_graph_menu_and_f10_still_opens_the_menu_bar() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Performance);
    let shift_f10 = Event::Key(KeyInput {
        sym: keysym::F10,
        utf8: None,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
        edit: None,
    });
    t.event(MAIN, shift_f10, &mut ctx);
    assert!(t.popup.is_some());
    assert!(t.bar.active.is_none());
    t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
    assert!(t.popup.is_none());
    t.event(MAIN, key(keysym::F10), &mut ctx);
    assert!(t.bar.active.is_some());
    t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    assert!(
        t.popup.is_none(),
        "on Processes the menu is a selected process's"
    );
}

thread_local! {
    static RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn new_task_opens_the_run_box_from_the_file_menu_and_the_applications_page() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.new_task = || RUNS.set(RUNS.get() + 1);
    let act = t.menu_act(0, &[0]).expect("File > New Task (Run...)");
    t.act(act);
    pages::follow_form(&mut t, &ctx);
    assert!(enabled(&t, pages::NEW_TASK), "with nothing selected too");
    let b = t.form.rect(pages::NEW_TASK).unwrap();
    click(&mut t, &mut ctx, centre(b));
    assert_eq!(RUNS.get(), 2);
    assert_eq!(t.menu_act(0, &[2]), Some(Act::Quit), "Exit stays last");
}

/// Ark (pid 41) runs `/usr/bin/ark`; the other processes' files cannot be read.
fn ark_file(pid: i32) -> Option<PathBuf> {
    (pid == 41).then(|| PathBuf::from("/usr/bin/ark"))
}

/// What the selected process's menu rows do, None for a greyed one.
fn live_rows(t: &TaskMgr) -> Vec<Option<Act>> {
    (t.proc_menu().expect("a menu").into_iter())
        .filter(|(i, _)| !matches!(i, MenuItem::Separator))
        .map(|(_, a)| a)
        .collect()
}

#[test]
fn a_process_menu_opens_its_files_folder_or_its_properties_and_ends_it() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.exe_of = ark_file;
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    assert_eq!(t.proc_rows[0].pid, 41);
    let at = row_point(&t, &ctx, 0);
    right_click(&mut t, &mut ctx, at);
    assert_eq!(
        t.selected_proc().map(|p| p.pid),
        Some(41),
        "the click selects"
    );
    assert!(t.popup.is_some());
    assert_eq!(
        live_rows(&t),
        [
            Some(Act::OpenLocation),
            Some(Act::EndProcess),
            Some(Act::Details),
            Some(Act::Properties)
        ]
    );
    let r = t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert!(
        r.spawn.is_empty(),
        "a pointer-opened menu has no row picked"
    );
    t.popup = None;
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    let r = t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert_eq!(
        r.spawn,
        [reprisefs::apps::open_location_argv("/usr/bin/ark".as_ref())],
        "Open File Location is the first row"
    );
    assert_eq!(
        t.act(Act::Properties).spawn,
        [reprisefs::apps::properties_argv("/usr/bin/ark".as_ref())]
    );
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    for k in [keysym::DOWN, keysym::RETURN] {
        t.event(MAIN, key(k), &mut ctx);
    }
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndProcess { procs, .. })) if procs[0].pid == 41),
        "End Process asks as the button does"
    );
    t.asks.close();
    click_row(&mut t, &mut ctx, 1);
    assert_eq!(
        live_rows(&t),
        [None, Some(Act::EndProcess), Some(Act::Details), None],
        "a process whose file cannot be read has only End Process and Details"
    );
}

/// Task Manager on the Processes page with more rows than fit, the point on its thumb and the
/// scrollbar's rect.
fn overflowing_processes(ctx: &mut Ctx) -> (TaskMgr, (i32, i32), reprisekit::raster::Rect) {
    use reprisekit::classic::widgets::scrollbar_parts;
    let mut t = mgr();
    let mut s = snapshot();
    s.procs
        .extend((100..160).map(|pid| proc(pid, "worker", UID, 0.0, 1_024)));
    t.take(s, ctx);
    t.event(MAIN, Event::Resized, ctx);
    open(&mut t, ctx, Page::Processes);
    let r = pages::layout(&t, ctx).list.unwrap();
    let lay = t.procs.layout(r, ctx);
    let sb = lay.scrollbar.expect("the processes overflow the list");
    let p = scrollbar_parts(
        sb,
        1,
        0,
        lay.rows,
        t.procs.view.slots(),
        false,
        lay.thumb_min,
    );
    let thumb = p.thumb.expect("a thumb");
    (t, (thumb.x + 2, thumb.y + 3), sb)
}

fn press_at(t: &mut TaskMgr, ctx: &mut Ctx, (x, y): (i32, i32)) {
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    t.event(MAIN, Event::Pointer(press), ctx);
}

#[test]
fn a_covered_window_lets_go_of_a_held_thumb_and_divider() {
    let mut ctx = ctx();
    let (mut t, (x, y), sb) = overflowing_processes(&mut ctx);
    press_at(&mut t, &mut ctx, (x, y));
    repriseapp::cover(&mut t, MAIN, &ctx);
    let motion = PointerInput::Motion { x, y: sb.bottom() };
    t.event(MAIN, Event::Pointer(motion), &mut ctx);
    assert_eq!(t.procs.view.top, 0, "the list stays at its top");
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.procs.layout(r, &ctx);
    let (edge, y) = (edges(&t, &l)[1], l.header.y + 4);
    let dragged = t.procs.view.columns[1].width + 30;
    press_at(&mut t, &mut ctx, (edge, y));
    let motion = |x| Event::Pointer(PointerInput::Motion { x, y });
    t.event(MAIN, motion(edge + 30), &mut ctx);
    repriseapp::cover(&mut t, MAIN, &ctx);
    t.event(MAIN, motion(edge + 60), &mut ctx);
    assert_eq!(
        t.procs.view.columns[1].width, dragged,
        "PID stays where the drag left it before the cover"
    );
    assert_eq!(
        t.widths.get(&ProcColumn::Pid),
        Some(&dragged),
        "and it is kept"
    );
}

#[test]
fn a_thumb_held_across_a_page_switch_lets_go_at_the_release() {
    let mut ctx = ctx();
    let (mut t, (x, y), sb) = overflowing_processes(&mut ctx);
    let ctrl_tab = |shift| {
        Event::Key(KeyInput {
            sym: keysym::TAB,
            utf8: None,
            mods: Mods {
                ctrl: true,
                shift,
                alt: false,
            },
            edit: None,
        })
    };
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    t.event(MAIN, Event::Pointer(press), &mut ctx);
    t.event(MAIN, ctrl_tab(false), &mut ctx);
    assert_ne!(t.page(), Page::Processes);
    click_release(&mut t, &mut ctx, (x, y));
    t.event(MAIN, ctrl_tab(true), &mut ctx);
    assert_eq!(t.page(), Page::Processes);
    let motion = PointerInput::Motion { x, y: sb.bottom() };
    t.event(MAIN, Event::Pointer(motion), &mut ctx);
    assert_eq!(
        t.procs.view.top, 0,
        "a motion with no button down drags nothing"
    );
}

#[test]
fn at_150_percent_text_the_application_icons_grow_with_their_column() {
    reprisekit::pins::fonts();
    let mut ctx = themed_ctx(Theme::default().with_text_size(150));
    ctx.size = ctx.theme.text.size(pages::CLIENT);
    let mut t = loaded(&mut ctx);
    let px = listview::icon_px(ctx.theme.text);
    let names: Vec<String> = t.lines.iter().filter_map(|l| l.icon.clone()).collect();
    assert!(!names.is_empty(), "the snapshot has rows with icons");
    let mut ic = Canvas::new(px as u32, px as u32);
    ic.pixels.fill(0xFF12_3456);
    let ic = Rc::new(ic);
    for n in names {
        t.icons.insert((n, px), Some(ic.clone()));
    }
    t.take(snapshot(), &mut ctx);
    let rows = &t.apps.view.rows.rows;
    assert!(
        (rows.iter()).any(|(r, _)| r.icon.as_ref().is_some_and(|i| i.width == px as u32)),
        "the rows take the {px} px icons"
    );
    let slot = listview::Rows::icon_slot(rows, ctx.theme.text);
    assert_eq!(slot, px, "the column holds them");
    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32, h as u32);
    t.draw(MAIN, &mut c, &ctx);
    pins("apps150", &[("Applications at 150%".into(), fnv(&c))]);
}

#[test]
fn at_200_percent_text_the_page_buttons_and_the_performance_heading_land_inside_the_page() {
    let mut ctx = themed_ctx(Theme::default().with_text_size(200));
    ctx.size = ctx.theme.text.size(pages::CLIENT);
    let mut t = mgr();
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    for page in [Page::Applications, Page::Performance] {
        t.tabs.open = page as usize;
        pages::draw(&mut t, &mut c, &ctx);
        let lay = pages::layout(&t, &ctx);
        let ids: &[&str] = match page {
            Page::Applications => &[pages::END_TASK, pages::SWITCH_TO],
            _ => &["heading"],
        };
        for id in ids {
            let r = t
                .form
                .rect(id)
                .unwrap_or_else(|| panic!("{id} is on the form"));
            assert!(
                lay.inner.contains(r.x, r.y)
                    && r.right() <= lay.inner.right()
                    && r.bottom() <= lay.inner.bottom(),
                "{page:?} {id} at {r:?} is inside {:?}",
                lay.inner
            );
        }
    }
}

#[test]
fn the_process_tip_comes_up_under_the_pointer_at_scale_2() {
    use reprisekit::controls::tooltip::INFO_BELOW_POINTER;
    let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(Interface::Glass));
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let at = row_point(&t, &ctx, 1);
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: at.0, y: at.1 }),
        &mut ctx,
    );
    t.tip.as_mut().expect("a tip rests on the row").shown = true;
    t.follow_scale(MAIN, 2, &mut ctx);
    let (w, h) = ctx.size;
    let mut c = Canvas::with_scale(w as u32, h as u32, 2);
    ctx.at_scale(2, |ctx| t.draw(MAIN, &mut c, ctx));
    let bare = c.clone();
    let r = form::draw_tip(&mut c, &ctx.text, &ctx.forms()).expect("the tip is reported");
    assert_eq!(
        (r.x, r.y),
        (at.0 - 1, at.1 + INFO_BELOW_POINTER),
        "the tip's corner sits under the pointer in logical px"
    );
    let drawn = bare.differing_rect(&c);
    assert_eq!(
        (drawn.x, drawn.y),
        (r.x, r.y),
        "the tip's pixels start at its corner"
    );
    assert!(
        drawn.width < r.width + 10 && drawn.height < r.height + 10,
        "the tip is drawn at its logical size plus its shadow, got {drawn:?} for {r:?}"
    );
}

#[test]
fn the_process_tip_closes_when_another_process_sorts_under_the_pointer() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    let at = row_point(&t, &ctx, 0);
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: at.0, y: at.1 }),
        &mut ctx,
    );
    t.tip.as_mut().expect("a tip rests on ark's row").shown = true;
    let tip = |t: &mut TaskMgr, ctx: &mut Ctx| {
        let (w, h) = ctx.size;
        let mut c = Canvas::new(w as u32, h as u32);
        t.draw(MAIN, &mut c, ctx);
        c.take_tip().map(|tip| tip.text)
    };
    t.take(snapshot(), &mut ctx);
    assert_eq!(
        tip(&mut t, &mut ctx).as_deref(),
        Some("/usr/bin/ark --flag"),
        "ark still under the pointer keeps its tip"
    );
    let mut s = snapshot();
    s.procs[1].cpu = 20.0;
    t.take(s, &mut ctx);
    assert_eq!(t.proc_rows[0].name, "notepad", "notepad sorts first");
    assert_eq!(tip(&mut t, &mut ctx), None, "ark's tip closes");
    assert!(t.tip.is_none(), "and does not come back over notepad");
}

#[test]
fn box_texts_keep_their_paragraph_breaks() {
    assert_eq!(
        tr!("end-process-text", name = "foo", pid = "42"),
        "Ending foo (PID 42) can lose the data it holds, and a program that needs it may stop \
         working.\n\nAre you sure you want to end this process?"
    );
    assert_eq!(
        tr!("end-now-asked", name = "foo"),
        "foo is not responding to the request to end.\n\nTo end it now, click End Now. Anything \
         it has not saved is lost."
    );
    assert_eq!(tr!("sensors-heading", count = 1), "1 sensor chip");
    assert_eq!(tr!("sensors-heading", count = 3), "3 sensor chips");
}

fn service(
    name: &str,
    manager: Manager,
    status: services::Status,
    startup: services::Startup,
) -> services::Service {
    services::Service {
        name: name.into(),
        description: format!("{name} described"),
        manager,
        status,
        startup,
    }
}

/// A user service running and enabled, a stopped user service that installs, and a stopped
/// system service.
fn service_rows() -> Vec<services::Service> {
    use services::{Startup, Status};
    vec![
        service(
            "pipewire.service",
            Manager::User,
            Status::Running,
            Startup::Automatic,
        ),
        service(
            "sync.service",
            Manager::User,
            Status::Stopped,
            Startup::Manual,
        ),
        service(
            "sshd.service",
            Manager::System,
            Status::Stopped,
            Startup::Manual,
        ),
    ]
}

/// Posts `rows` as the reader thread does and wakes the window.
fn list_services(t: &mut TaskMgr, ctx: &mut Ctx, rows: Vec<services::Service>, manage: bool) {
    t.svc
        .tx
        .send(services::Msg::Listed {
            rows,
            system: t.svc.system,
            manage_system: manage,
        })
        .unwrap();
    t.event(MAIN, Event::Wake, ctx);
}

thread_local! {
    static JOBS: std::cell::RefCell<Vec<services::Job>> = const { std::cell::RefCell::new(Vec::new()) };
    static LOGS: std::cell::RefCell<Vec<(Manager, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn services_mgr(ctx: &mut Ctx) -> TaskMgr {
    let mut t = loaded(ctx);
    t.svc.run_job = |job, _| JOBS.with_borrow_mut(|j| j.push(job));
    t.svc.read_log = |m, name, _| LOGS.with_borrow_mut(|l| l.push((m, name)));
    open(&mut t, ctx, Page::Services);
    list_services(&mut t, ctx, service_rows(), true);
    t
}

fn job(manager: Manager, name: &str, verb: Verb) -> services::Job {
    services::Job {
        manager,
        name: name.into(),
        verb,
    }
}

fn service_menu_rows(t: &TaskMgr) -> Vec<Option<Act>> {
    (t.service_menu().expect("a menu").into_iter())
        .filter(|(i, _)| !matches!(i, MenuItem::Separator))
        .map(|(_, a)| a)
        .collect()
}

#[test]
fn the_services_page_shows_each_service_by_name_with_its_status_and_startup() {
    let mut ctx = ctx();
    let t = services_mgr(&mut ctx);
    let cells: Vec<Vec<String>> = (t.svc.list.view.rows.iter())
        .map(|r| r.cells.clone())
        .collect();
    assert_eq!(
        cells[0],
        [
            "pipewire",
            "pipewire.service described",
            "Running",
            "Automatic",
            "User"
        ]
    );
    assert_eq!(
        cells.iter().map(|c| c[0].as_str()).collect::<Vec<_>>(),
        ["pipewire", "sshd", "sync"],
        "sorted by name"
    );
    assert_eq!(cells[1][4], "System");
}

#[test]
fn a_column_title_sorts_the_services_and_the_selection_stays() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 2);
    assert_eq!(t.selected_service().unwrap().name, "sync.service");
    t.sort_services(2);
    let names: Vec<&str> = t.svc.rows.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["pipewire.service", "sshd.service", "sync.service"],
        "Running before Stopped, then by name"
    );
    t.sort_services(2);
    let names: Vec<&str> = t.svc.rows.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["sshd.service", "sync.service", "pipewire.service"],
        "a second click turns the column; a tie stays by name"
    );
    assert_eq!(t.selected_service().unwrap().name, "sync.service");
}

#[test]
fn start_and_restart_run_at_once_and_stop_asks_first() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 2);
    assert!(enabled(&t, pages::START));
    assert!(!enabled(&t, pages::STOP));
    t.form_event(form::Event::Pressed(pages::START), &mut ctx);
    assert_eq!(
        JOBS.take(),
        [job(Manager::User, "sync.service", Verb::Start)]
    );
    pages::follow_form(&mut t, &ctx);
    assert!(
        !enabled(&t, pages::START),
        "a service a job is under way on takes no other"
    );
    t.svc
        .tx
        .send(services::Msg::Done(
            job(Manager::User, "sync.service", Verb::Start),
            Ok(()),
        ))
        .unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    assert!(t.svc.busy.is_empty());

    click_row(&mut t, &mut ctx, 0);
    t.form_event(form::Event::Pressed(pages::RESTART), &mut ctx);
    assert_eq!(
        JOBS.take(),
        [job(Manager::User, "pipewire.service", Verb::Restart)]
    );
    t.svc.busy.clear();
    t.form_event(form::Event::Pressed(pages::STOP), &mut ctx);
    assert!(JOBS.take().is_empty(), "Stop waits for the answer");
    let Some((_, Ask::StopService(asked))) = t.asks.up() else {
        panic!("Stop asks first");
    };
    assert_eq!(*asked, job(Manager::User, "pipewire.service", Verb::Stop));
    let asked = asked.clone();
    t.asks.close();
    t.answered(Ask::StopService(asked.clone()), Some(1), &ctx);
    assert!(JOBS.take().is_empty(), "No stops nothing");
    t.answered(Ask::StopService(asked.clone()), Some(0), &ctx);
    assert_eq!(JOBS.take(), [asked]);
}

#[test]
fn stop_wears_the_shield_for_a_standard_account_on_a_system_service_only() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    let mut rows = service_rows();
    for r in &mut rows {
        r.status = services::Status::Running;
    }
    list_services(&mut t, &mut ctx, rows, true);
    for (row, admin, want) in [
        (1, false, [true, false, false]),
        (1, true, [false; 3]),
        (0, false, [false; 3]),
    ] {
        t.admin = admin;
        click_row(&mut t, &mut ctx, row);
        let manager = t.selected_service().unwrap().manager;
        t.form_event(form::Event::Pressed(pages::STOP), &mut ctx);
        let (b, _) = t.asks.up().expect("Stop asks first");
        assert_eq!(b.fields.shield, want, "{manager:?}, admin: {admin}");
        t.asks.close();
    }
}

#[test]
fn a_system_service_s_buttons_and_menu_rows_wear_the_shield_for_a_standard_account() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    for (row, admin, want) in [(1, false, true), (1, true, false), (0, false, false)] {
        t.admin = admin;
        click_row(&mut t, &mut ctx, row);
        pages::follow_form(&mut t, &ctx);
        let manager = t.selected_service().unwrap().manager;
        for id in [pages::START, pages::STOP, pages::RESTART] {
            let shield = t.form.item(id).unwrap().shield;
            assert_eq!(shield, want, "{id}: {manager:?}, admin: {admin}");
        }
        let rows: Vec<bool> = (t.service_menu().expect("a menu").iter())
            .filter_map(|(i, _)| match i {
                MenuItem::Entry { shield, .. } => Some(*shield),
                _ => None,
            })
            .collect();
        assert_eq!(rows[..3], [want; 3], "{manager:?}, admin: {admin}");
        assert!(
            rows[3..].iter().all(|on| !on),
            "Start at Login and Open Log ask no one"
        );
    }
}

/// The least width is where a shield's room is tightest.
#[test]
fn shielded_buttons_fit_and_stay_in_place_as_the_selection_moves_in_every_interface() {
    reprisekit::pins::fonts();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for size in [pages::CLIENT, pages::MIN] {
            let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i)).with_size(size);
            let mut t = services_mgr(&mut ctx);
            crate::userpage::tests::list_users(&mut t, &mut ctx, true);
            for (page, ids) in [
                (
                    Page::Services,
                    &[pages::START, pages::STOP, pages::RESTART][..],
                ),
                (Page::Users, &[pages::DISCONNECT, pages::LOG_OFF][..]),
            ] {
                open(&mut t, &mut ctx, page);
                let mut seen = Vec::new();
                for row in 0..3 {
                    click_row(&mut t, &mut ctx, row);
                    pages::follow_form(&mut t, &ctx);
                    t.form.drawn_with(&ctx.theme.paint());
                    let over = t.form.overflows(&ctx.text, ctx.theme.fonts.size_px);
                    assert!(over.is_empty(), "{i:?} {page:?} at {size:?}: {over:?}");
                    let rects: Vec<Rect> = ids.iter().map(|id| t.form.rect(id).unwrap()).collect();
                    seen.push((t.form.item(ids[0]).unwrap().shield, rects));
                }
                assert!(seen.iter().any(|s| s.0) && seen.iter().any(|s| !s.0));
                assert!(seen.iter().all(|s| s.1 == seen[0].1), "{i:?}: {seen:?}");
            }
        }
    }
}

#[test]
fn a_system_service_takes_no_job_polkit_refuses() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 1);
    assert_eq!(t.selected_service().unwrap().manager, Manager::System);
    pages::follow_form(&mut t, &ctx);
    assert!(enabled(&t, pages::START));
    assert_eq!(
        service_menu_rows(&t),
        [
            Some(Act::Service(Verb::Start)),
            None,
            None,
            Some(Act::OpenLog)
        ],
        "no Start at Login for a system service"
    );
    list_services(&mut t, &mut ctx, service_rows(), false);
    pages::follow_form(&mut t, &ctx);
    assert!(!enabled(&t, pages::START));
    t.form_event(form::Event::Pressed(pages::START), &mut ctx);
    assert!(JOBS.take().is_empty());
}

#[test]
fn start_at_login_enables_or_disables_a_user_service() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 0);
    let menu = t.service_menu().unwrap();
    let login = (menu.iter())
        .find(|(i, _)| matches!(i, MenuItem::Entry { label, .. } if label.contains("Login")))
        .unwrap();
    assert!(matches!(login.0, MenuItem::Entry { checked: true, .. }));
    assert_eq!(login.1, Some(Act::Service(Verb::Disable)));
    click_row(&mut t, &mut ctx, 2);
    assert_eq!(
        service_menu_rows(&t),
        [
            Some(Act::Service(Verb::Start)),
            None,
            None,
            Some(Act::Service(Verb::Enable)),
            Some(Act::OpenLog)
        ]
    );
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    for k in [keysym::DOWN, keysym::RETURN] {
        t.event(MAIN, key(k), &mut ctx);
    }
    assert_eq!(
        JOBS.take(),
        [job(Manager::User, "sync.service", Verb::Enable)]
    );
}

#[test]
fn a_failed_job_says_why_and_a_dismissed_prompt_says_nothing() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    let done = |r| services::Msg::Done(job(Manager::System, "sshd.service", Verb::Start), r);
    t.svc.tx.send(done(Err(Failed::Dismissed))).unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    assert!(!t.errors.is_shown(), "a dismissed prompt is no failure");
    let why = reprisebus::polkit::Told::Text("Access denied".into());
    t.svc.tx.send(done(Err(Failed::Told(why)))).unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(
        t.errors.shown().map(|b| b.fields.text.as_str()),
        Some("sshd could not be started.\n\nAccess denied")
    );
}

#[test]
fn turning_off_start_at_login_for_a_service_every_user_starts_says_why() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    let off = job(Manager::User, "pipewire.service", Verb::Disable);
    t.svc
        .tx
        .send(services::Msg::Done(off, Err(Failed::Unchanged)))
        .unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    let text = t.errors.shown().map(|b| b.fields.text.clone()).unwrap();
    assert!(
        text.starts_with("pipewire could not be kept from starting at login.")
            && text.contains("every user"),
        "{text}"
    );
    click_row(&mut t, &mut ctx, 0);
    assert!(
        (t.service_menu().unwrap().iter()).any(|(i, _)| matches!(
            i,
            MenuItem::Entry { label, checked: true, .. } if label.contains("Login")
        )),
        "the row still reads Automatic, so the check stays on"
    );
}

#[test]
fn a_list_read_before_the_box_changed_is_dropped() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.set_system_services(false);
    t.svc
        .tx
        .send(services::Msg::Listed {
            rows: service_rows(),
            system: true,
            manage_system: true,
        })
        .unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    assert!(
        (t.svc.rows.iter()).all(|s| s.manager == Manager::User),
        "the hidden system rows stay hidden"
    );
}

#[test]
fn open_log_shows_the_journal_lines_of_the_one_service() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert_eq!(
        LOGS.take(),
        [(Manager::User, "pipewire.service".to_string())]
    );
    let log = t.svc.log.as_ref().expect("the log window");
    assert_eq!(log.text(), "Reading the journal...");
    assert!(t.children().iter().any(|c| c.id == LOG));
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    let refresh = form::Event::Pressed(servicelog::REFRESH);
    assert!(matches!(
        t.svc.log.as_mut().unwrap().event(refresh),
        servicelog::Outcome::None
    ));
    assert!(LOGS.take().is_empty(), "one read at a time");
    let us = 1_764_219_292_000_000u64;
    let when = reprisefs::listing::date_text((us / 1_000_000) as i64, reprisefs::locale::is_12h());
    let json = [
        format!(r#"{{"__REALTIME_TIMESTAMP":"{us}","MESSAGE":"one"}}"#),
        format!(r#"{{"__REALTIME_TIMESTAMP":"{us}","MESSAGE":"two\n"}}"#),
    ]
    .join("\n");
    let post = |name: &str, read: Result<String, services::LogError>| services::Msg::Log {
        manager: Manager::User,
        name: name.into(),
        read,
    };
    t.svc
        .tx
        .send(post("other.service", Ok("x".into())))
        .unwrap();
    t.svc
        .tx
        .send(post("pipewire.service", Ok(json.clone())))
        .unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(
        t.svc.log.as_ref().unwrap().text(),
        format!("{when} one\n{when} two"),
        "each entry as its time and message"
    );
    t.svc
        .tx
        .send(post("pipewire.service", Ok(String::new())))
        .unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(
        t.svc.log.as_ref().unwrap().text(),
        "The journal holds no lines for this service that you may read."
    );
    t.svc
        .tx
        .send(post(
            "pipewire.service",
            Err(services::LogError::TookTooLong),
        ))
        .unwrap();
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(
        t.svc.log.as_ref().unwrap().text(),
        "The journal could not be read: journalctl took too long and was stopped."
    );
    t.event(LOG, Event::CloseRequest, &mut ctx);
    assert!(t.svc.log.is_none());
}

#[test]
fn hiding_system_services_drops_their_rows_at_once() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.svc.system = true;
    t.set_system_services(false);
    assert!(
        (t.svc.rows.iter()).all(|s| s.manager == Manager::User),
        "only user services stay"
    );
}

#[test]
fn a_manager_change_reads_the_services_again_while_the_page_shows() {
    thread_local! {
        static FOLLOWS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let (reads, asked) = std::sync::mpsc::channel();
    t.svc.reader = Some(reads);
    t.svc.post = Some(services::Post {
        tx: t.svc.tx.clone(),
        wake: repriseapp::Waker::noop(),
    });
    t.svc.follow = |_| FOLLOWS.set(FOLLOWS.get() + 1);
    let reread = |t: &mut TaskMgr, ctx: &mut Ctx, r| {
        t.svc.tx.send(services::Msg::Reread(r)).unwrap();
        t.event(MAIN, Event::Wake, ctx);
    };
    reread(&mut t, &mut ctx, Reread::Files);
    assert_eq!(asked.try_iter().count(), 0, "no read off the page");
    open(&mut t, &mut ctx, Page::Services);
    open(&mut t, &mut ctx, Page::Processes);
    open(&mut t, &mut ctx, Page::Services);
    assert_eq!(FOLLOWS.get(), 1, "followed from the first showing on");
    asked.try_iter().for_each(drop);
    reread(&mut t, &mut ctx, Reread::Loaded);
    let files = |asked: &std::sync::mpsc::Receiver<services::Read>| {
        asked.try_iter().map(|r| r.files).collect::<Vec<_>>()
    };
    assert_eq!(files(&asked), [false], "a unit loaded: the loaded units");
    for r in [Reread::Loaded, Reread::Files, Reread::Loaded] {
        t.svc.tx.send(services::Msg::Reread(r)).unwrap();
    }
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(files(&asked), [true], "a reload: one read with the files");
}

#[test]
fn a_service_shows_its_unescaped_name_and_its_jobs_keep_the_real_one() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    let real = "app-reprise\\x2dbluetooth@1.service";
    let rows = vec![service(
        real,
        Manager::User,
        services::Status::Stopped,
        services::Startup::Manual,
    )];
    list_services(&mut t, &mut ctx, rows, true);
    assert_eq!(t.svc.list.view.rows[0].cells[0], "app-reprise-bluetooth@1");
    click_row(&mut t, &mut ctx, 0);
    t.form_event(form::Event::Pressed(pages::START), &mut ctx);
    assert_eq!(JOBS.take(), [job(Manager::User, real, Verb::Start)]);
    t.event(MAIN, key(keysym::RETURN), &mut ctx);
    assert_eq!(LOGS.take(), [(Manager::User, real.to_string())]);
    assert_eq!(
        t.svc.log.as_ref().unwrap().title(),
        "app-reprise-bluetooth@1 - Log"
    );
}

fn backspace() -> Event {
    Event::Key(KeyInput {
        sym: keysym::BACKSPACE,
        utf8: None,
        mods: Mods::default(),
        edit: Some(reprisekit::textedit::EditKey::Backspace { word: false }),
    })
}

pub(crate) fn shift_tab() -> Event {
    Event::Key(KeyInput {
        sym: keysym::ISO_LEFT_TAB,
        utf8: None,
        mods: Mods {
            shift: true,
            ..Default::default()
        },
        edit: None,
    })
}

/// The access node holding the focus: its role and name.
pub(crate) fn focused(
    t: &mut TaskMgr,
    ctx: &Ctx,
) -> (reprisekit::access::accesskit::Role, Option<String>) {
    let mut tree = Tree::window("Task Manager", ctx.size);
    Extended::access(t, MAIN, &mut tree, ctx);
    let n = tree.get(tree.focus()).expect("a focus");
    (n.role(), n.label().map(str::to_string))
}

pub(crate) fn typed(ch: char) -> Event {
    Event::Key(KeyInput {
        sym: ch as u32,
        utf8: Some(ch.to_string()),
        mods: Mods::default(),
        edit: Some(reprisekit::textedit::EditKey::Insert(ch.to_string())),
    })
}

pub(crate) fn alt(ch: char) -> Event {
    Event::Key(KeyInput {
        sym: ch as u32,
        utf8: Some(ch.to_string()),
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
        edit: Some(reprisekit::textedit::EditKey::Insert(ch.to_string())),
    })
}

fn shown_names(t: &TaskMgr) -> Vec<String> {
    (t.svc.list.view.rows.iter())
        .map(|r| r.cells[0].clone())
        .collect()
}

#[test]
fn a_blink_draws_the_filters_caret_alone() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.event(MAIN, alt('i'), &mut ctx);
    t.event(MAIN, typed('s'), &mut ctx);
    let (whole, blink) = repriseapp::check_blink_for_tests(&mut t, MAIN, &mut ctx);
    assert!(blink * 50 < whole, "{blink} of {whole} px");
}

#[test]
fn the_filter_field_narrows_the_services_and_keys_go_back_to_the_list() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 2);
    assert_eq!(t.selected_service().unwrap().name, "sync.service");
    t.event(MAIN, alt('i'), &mut ctx);
    assert!(t.filter_focused(), "Alt+I is the field's access key");
    for ch in "SY".chars() {
        t.event(MAIN, typed(ch), &mut ctx);
    }
    assert_eq!(
        shown_names(&t),
        ["sync"],
        "sshd's description holds no \"sy\""
    );
    assert_eq!(t.svc.filter, "SY");
    assert_eq!(
        t.selected_service().unwrap().name,
        "sync.service",
        "the selection stays"
    );
    t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
    assert!(!t.filter_focused(), "Esc goes back to the list");
    t.form_event(form::Event::Pressed(pages::START), &mut ctx);
    assert_eq!(
        JOBS.take(),
        [job(Manager::User, "sync.service", Verb::Start)]
    );
    t.event(MAIN, alt('i'), &mut ctx);
    t.event(MAIN, backspace(), &mut ctx);
    t.event(MAIN, backspace(), &mut ctx);
    assert_eq!(shown_names(&t), ["pipewire", "sshd", "sync"]);
    click_row(&mut t, &mut ctx, 0);
    assert!(
        !t.filter_focused(),
        "a click in the list takes the keyboard back"
    );
}

#[test]
fn down_from_the_filter_picks_the_first_result_or_keeps_the_pick() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.event(MAIN, alt('i'), &mut ctx);
    t.event(MAIN, typed('s'), &mut ctx);
    assert!(t.selected_service().is_none());
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert!(!t.filter_focused());
    let first = shown_names(&t).remove(0);
    let picked = |t: &TaskMgr| t.svc.list.selected().map(|i| shown_names(t).remove(i));
    assert_eq!(picked(&t), Some(first.clone()), "the first result");
    pages::follow_form(&mut t, &ctx);
    assert!(
        [pages::START, pages::STOP].iter().any(|id| enabled(&t, id)),
        "its buttons are live"
    );
    t.event(MAIN, alt('i'), &mut ctx);
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(picked(&t), Some(first), "the pick stays");
}

#[test]
fn tab_passes_the_filter_row_before_the_services_list_both_ways() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    click_row(&mut t, &mut ctx, 0);
    let stop = |t: &TaskMgr| match t.form.focus() {
        Some(i) => t.form.items[i].id,
        None if t.tabs.focused => "strip",
        None => "list",
    };
    let mut walk = |ev: fn() -> Event, n: usize| -> Vec<&str> {
        (0..n)
            .map(|_| {
                t.event(MAIN, ev(), &mut ctx);
                stop(&t)
            })
            .collect()
    };
    assert_eq!(
        walk(shift_tab, 3),
        [pages::FAILED, pages::FILTER, "strip"],
        "back from the list"
    );
    assert_eq!(
        walk(|| key(keysym::TAB), 4),
        [pages::FILTER, pages::FAILED, "list", pages::SYSTEM],
        "on from the strip"
    );
    assert_eq!(walk(shift_tab, 1), ["list"], "back from the row under it");
}

fn ctrl_key(sym: u32) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
        edit: None,
    })
}

#[test]
fn ctrl_f_and_ctrl_e_put_the_keyboard_in_the_services_filter_field_with_its_text_picked() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.event(MAIN, alt('i'), &mut ctx);
    t.event(MAIN, typed('s'), &mut ctx);
    for c in ['f', 'e', 'F'] {
        t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
        assert!(!t.filter_focused());
        t.event(MAIN, ctrl_key(c as u32), &mut ctx);
        assert!(t.filter_focused(), "Ctrl+{c} reaches the field");
        t.event(MAIN, typed('y'), &mut ctx);
        assert_eq!(t.svc.filter, "y", "Ctrl+{c} picks the field's text");
    }
}

#[test]
fn the_first_down_on_a_list_turned_to_by_ctrl_tab_picks_its_first_row() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    repriseapp::fake_focus_cues(true);
    while t.page() != Page::Services {
        t.event(MAIN, ctrl_key(keysym::TAB), &mut ctx);
    }
    repriseapp::fake_focus_cues(false);
    list_services(&mut t, &mut ctx, service_rows(), true);
    let sel = |t: &TaskMgr| t.svc.list.view.selection.clone();
    assert_eq!((sel(&t).focus, sel(&t).picked()), (Some(0), None));
    assert!(t.svc.list.view.focus_ring);
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(sel(&t).picked(), Some(0), "the first Down picks row 0");
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    assert_eq!(sel(&t).picked(), Some(1), "the next moves on");
}

#[test]
fn the_services_list_lands_on_its_first_row_only_while_it_holds_the_keyboard() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    let sel = |t: &TaskMgr| t.svc.list.view.selection.clone();
    assert_eq!(sel(&t).focus, Some(0), "the turned page's list is on row 0");
    assert!(sel(&t).is_empty(), "with nothing picked");
    t.event(MAIN, alt('i'), &mut ctx);
    t.event(MAIN, typed('s'), &mut ctx);
    assert!(t.filter_focused());
    assert_eq!(
        sel(&t).focus,
        None,
        "the narrowed list stays off its rows while the field holds the keyboard"
    );
    t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
    assert_eq!(sel(&t).focus, Some(0), "Esc hands the list row 0");
    assert!(sel(&t).is_empty());
}

#[test]
fn a_filter_pick_is_the_primary_selection_and_a_middle_click_pastes_into_the_field() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.event(MAIN, alt('i'), &mut ctx);
    for ch in "sy".chars() {
        t.event(MAIN, typed(ch), &mut ctx);
    }
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let home = KeyInput {
        sym: keysym::HOME,
        utf8: None,
        mods: shift,
        edit: reprisekit::textedit::key_for(keysym::HOME, false, true, None),
    };
    t.event(MAIN, Event::Key(home), &mut ctx);
    repriseapp::keys::take_clipboard_for_tests();
    t.event(MAIN, key_up(keysym::SHIFT_L), &mut ctx);
    let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
    assert_eq!(
        offered.as_deref(),
        Some("sy"),
        "letting Shift go offers the pick"
    );
    click_row(&mut t, &mut ctx, 0);
    assert!(!t.filter_focused());
    let r = t.form.rect(pages::FILTER).expect("the filter field");
    let press = PointerInput::Press {
        x: r.right() - 3,
        y: r.y + r.height / 2,
        button: BTN_MIDDLE,
        time: 0,
        mods: Mods::default(),
    };
    t.event(MAIN, Event::Pointer(press), &mut ctx);
    assert!(
        t.filter_focused(),
        "the middle click takes the keyboard to the field"
    );
    assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
    t.event(MAIN, Event::PastedPrimary("nc".into()), &mut ctx);
    assert_eq!(t.svc.filter, "sync");
    assert_eq!(shown_names(&t), ["sync"]);
}

#[test]
fn show_only_failed_lists_the_failed_services() {
    use services::{Startup, Status};
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    let mut rows = service_rows();
    rows.push(service(
        "broken.service",
        Manager::User,
        Status::Failed,
        Startup::Manual,
    ));
    list_services(&mut t, &mut ctx, rows, true);
    t.event(MAIN, alt('a'), &mut ctx);
    assert_eq!(t.form.checked(pages::FAILED), Some(true));
    assert_eq!(shown_names(&t), ["broken"]);
    list_services(&mut t, &mut ctx, service_rows(), true);
    assert!(shown_names(&t).is_empty(), "a read keeps the filter");
    t.event(MAIN, alt('a'), &mut ctx);
    assert_eq!(shown_names(&t), ["pipewire", "sshd", "sync"]);
}

fn app_live_rows(t: &TaskMgr) -> Vec<Option<Act>> {
    (t.app_menu().expect("a menu").into_iter())
        .filter(|(i, _)| !matches!(i, MenuItem::Separator))
        .map(|(_, a)| a)
        .collect()
}

#[test]
fn an_application_menu_offers_what_its_row_supports() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(
        Snapshot {
            windows: Some(vec![window("org.kde.ark", 42)]),
            ..snapshot()
        },
        &mut ctx,
    );
    t.event(MAIN, Event::Resized, &mut ctx);
    let at = row_point(&t, &ctx, 0);
    right_click(&mut t, &mut ctx, at);
    assert!(t.popup.is_some(), "a right-click opens the menu");
    assert_eq!(
        app_live_rows(&t),
        [
            Some(Act::SwitchTo),
            Some(Act::Minimize),
            Some(Act::Maximize),
            Some(Act::EndTask),
            Some(Act::GoToProcess),
            Some(Act::Details)
        ]
    );
    t.popup = None;
    t.take(snapshot(), &mut ctx);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    assert!(t.popup.is_some(), "the menu key opens it");
    assert_eq!(
        app_live_rows(&t),
        [
            None,
            None,
            None,
            Some(Act::EndTask),
            Some(Act::GoToProcess),
            Some(Act::Details)
        ],
        "a program showing no window has nothing to switch to, minimize or maximize"
    );
}

/// Notepad shows a window; Ark, mystery and the sound applet show none. The compositor and the
/// portal run Reprise's binaries outside any scope, the compositor's Xwayland and a program that
/// calls itself reprise-sound do not.
fn with_background() -> Snapshot {
    let mut s = snapshot();
    s.procs[1].reprise = true;
    let reprise = |pid, ppid, name: &str| ProcRow {
        ppid,
        reprise: true,
        ..proc(pid, name, UID, 0.0, 4_096)
    };
    s.procs.push(reprise(60, 1, "reprise-sound"));
    s.procs.push(reprise(70, 1, "reprise"));
    s.procs.push(reprise(71, 1, "reprise-portal"));
    s.procs.push(ProcRow {
        ppid: 70,
        ..proc(72, "Xwayland", UID, 0.0, 4_096)
    });
    s.procs.push(proc(73, "reprise-sound", UID, 0.0, 4_096));
    s.scopes.push(Scope {
        unit: "app-reprise-reprise\\x2dsound-4ax1x0.scope".into(),
        app: AppId::from_static("reprise-sound"),
        pids: vec![60],
    });
    s.windows = Some(vec![window("reprise.notepad", 40)]);
    s
}

#[test]
fn background_programs_and_reprise_processes_are_listed_apart_and_end_task_greys_for_helpers() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.end_task = record_end;
    t.take(with_background(), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    let groups: Vec<(&str, usize)> = (t.apps.view.groups.iter())
        .map(|g| (g.title.as_str(), g.first))
        .collect();
    assert_eq!(
        groups,
        [
            ("Applications", 0),
            ("Background", 1),
            ("Reprise processes", 3),
            ("Processes", 6)
        ]
    );
    assert_eq!(
        app_names(&t),
        [
            "Notepad",
            "Ark",
            "mystery",
            "reprise-sound",
            "reprise",
            "reprise-portal",
            "reprise-sound",
            "Xwayland"
        ]
    );
    assert_eq!(t.lines[3].pid, None, "the sound applet stays a program");
    assert_eq!(t.lines[6].pid, Some(73), "not Reprise's binary");
    assert_eq!(t.summary(), "1 program and 8 processes running");

    select_app(&mut t, &mut ctx, "reprise-sound");
    pages::follow_form(&mut t, &ctx);
    assert!(
        !enabled(&t, pages::END_TASK),
        "the sound applet is Reprise's own"
    );
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(ENDED.take().is_empty() && t.ending.is_empty());
    assert!(
        !enabled(&t, pages::SWITCH_TO),
        "the sound applet shows no window"
    );
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    assert_eq!(
        app_live_rows(&t)[0],
        None,
        "Switch To greys in the menu too"
    );
    assert_eq!(app_live_rows(&t)[3], None, "End Task greys in the menu too");
    t.popup = None;

    select_app(&mut t, &mut ctx, "Ark");
    pages::follow_form(&mut t, &ctx);
    assert!(
        enabled(&t, pages::END_TASK),
        "another background program may end"
    );
}

#[test]
fn end_task_on_a_helper_showing_a_window_closes_it_and_never_signals_the_helper() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.end_task = record_end;
    let mut s = with_background();
    (s.windows.as_mut().unwrap()).push(window("reprise.sound", 60));
    t.take(s, &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    select_app(&mut t, &mut ctx, "reprise-sound");
    pages::follow_form(&mut t, &ctx);
    assert!(enabled(&t, pages::END_TASK));
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let scope = t.snap.scopes.iter().find(|s| s.pids == [60]).unwrap();
    assert_eq!(
        ENDED.take(),
        [(scope.unit.clone(), false)],
        "its window is asked to close, and the scope is not signalled once none shows"
    );
}

#[test]
fn go_to_process_selects_the_window_client_on_processes() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(
        Snapshot {
            windows: Some(vec![window("org.kde.ark", 42)]),
            ..snapshot()
        },
        &mut ctx,
    );
    t.event(MAIN, Event::Resized, &mut ctx);
    click_row(&mut t, &mut ctx, 0);
    t.event(MAIN, key(keysym::MENU), &mut ctx);
    for k in [keysym::UP, keysym::UP, keysym::RETURN] {
        t.event(MAIN, key(k), &mut ctx);
    }
    assert_eq!(t.page(), Page::Processes);
    assert_eq!(
        t.selected_proc().map(|p| p.pid),
        Some(42),
        "the window's client, not the scope's first process"
    );
}

/// The point on Applications row `i`'s expander.
fn expander_point(t: &TaskMgr, ctx: &Ctx, i: usize) -> (i32, i32) {
    let r = pages::layout(t, ctx).list.unwrap();
    let l = t.apps.layout(r, ctx);
    let (_, y) = row_point(t, ctx, i);
    let x = (l.body.x..l.body.right())
        .find(|&x| t.apps.view.expander_at(&l, x, y) == Some(i))
        .expect("an expander on the row");
    (x, y)
}

#[test]
fn a_branch_opens_and_closes_by_its_expander_and_the_arrow_keys() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(with_others(snapshot()), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app_names(&t), ["Ark", "mystery", "Notepad", "bash"]);
    let at = expander_point(&t, &ctx, 3);
    click(&mut t, &mut ctx, at);
    assert_eq!(app_names(&t), ["Ark", "mystery", "Notepad", "bash", "vim"]);
    assert_eq!(
        t.apps
            .view
            .groups
            .iter()
            .map(|g| g.first)
            .collect::<Vec<_>>(),
        [0, 3]
    );
    select_app(&mut t, &mut ctx, "Ark");
    let selected = |t: &TaskMgr| t.selected_line().map(|l| l.name.clone());
    for (sym, names, on) in [
        (keysym::RIGHT, &["Ark", "ark", "mystery"][..], "Ark"),
        (keysym::RIGHT, &["Ark", "ark", "mystery"], "ark"),
        (keysym::RIGHT, &["Ark", "ark", "helper"], "ark"),
        (keysym::RIGHT, &["Ark", "ark", "helper"], "helper"),
        (keysym::LEFT, &["Ark", "ark", "helper"], "ark"),
        (keysym::LEFT, &["Ark", "ark", "mystery"], "ark"),
        (keysym::LEFT, &["Ark", "ark", "mystery"], "Ark"),
        (keysym::LEFT, &["Ark", "mystery"], "Ark"),
    ] {
        t.event(MAIN, key(sym), &mut ctx);
        assert_eq!(&app_names(&t)[..names.len()], names);
        assert_eq!(selected(&t).as_deref(), Some(on));
    }
    t.event(MAIN, key(keysym::RIGHT), &mut ctx);
    t.event(MAIN, key(keysym::DOWN), &mut ctx);
    let at = expander_point(&t, &ctx, 0);
    click(&mut t, &mut ctx, at);
    assert_eq!(
        selected(&t).as_deref(),
        Some("Ark"),
        "closing hands the selection up"
    );
}

#[test]
fn a_column_title_sorts_the_programs_and_each_level_under_them() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(with_others(snapshot()), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.apps.layout(r, &ctx);
    let cpu = (l.header.x..l.header.right())
        .find(|&x| t.apps.view.hit(&l, x, l.header.y + 3) == listview::Hit::Header(2))
        .unwrap();
    click(&mut t, &mut ctx, (cpu + 2, l.header.y + 3));
    assert_eq!(t.app_sort, (TreeCol::Cpu, false));
    assert_eq!(app_names(&t), ["Ark", "Notepad", "mystery", "bash"]);
    assert_eq!(t.apps.view.sort, Some((2, false)));
}

#[test]
fn the_headers_carry_the_machines_totals_and_the_summary_counts_programs_and_processes() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.take(with_others(snapshot()), &mut ctx);
    let cols = &t.apps.view.columns;
    let headers: Vec<String> = cols.iter().map(|c| c.header_text().into_owned()).collect();
    let names: Vec<&str> = cols.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
        names,
        [
            "Name", "PID", "CPU", "Memory", "Swap", "Disk", "GPU", "GPU Mem"
        ],
        "a reader names each column alone"
    );
    assert_eq!(
        headers,
        [
            "Name",
            "PID",
            "CPU 25%",
            "Memory 25%",
            "Swap 0%",
            "Disk",
            "GPU",
            "GPU Mem"
        ],
        "a total the machine does not give is left out"
    );
    assert_eq!(t.summary(), "3 programs and 5 processes running");
}

#[test]
fn end_process_tree_asks_once_for_the_process_and_those_under_it() {
    let mut ctx = ctx();
    let mut t = mgr();
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    t.take(with_others(snapshot()), &mut ctx);
    t.event(MAIN, Event::Resized, &mut ctx);
    t.exe_of = |_| None;
    open_ark(&mut t, &mut ctx);
    assert_eq!(
        app_live_rows(&t),
        [
            None,
            Some(Act::EndProcess),
            Some(Act::EndProcessTree),
            Some(Act::Details),
            None
        ],
        "a process row's menu, its file rows grey"
    );
    t.popup = None;
    t.ask_end_tree(&mut ctx);
    let Some((_, Ask::EndProcess { procs, .. })) = t.asks.up() else {
        panic!("End Process Tree asks first");
    };
    let pids: Vec<i32> = procs.iter().map(|h| h.pid).collect();
    assert_eq!(pids, [41, 42], "ark and its helper");
}

/// A process End Process holds, by a pidfd of the test itself, which no test signals.
fn held(pid: i32, start: u64) -> Held {
    let fd = reprisebus::pidfd::open(std::process::id()).unwrap();
    Held {
        pid,
        start,
        fd: Rc::new(fd),
    }
}

/// Spawns `sh -c script` and returns it once its process runs `sleep`, with its start time.
fn sleeper(script: &str) -> (std::process::Child, u64) {
    let mut child = std::process::Command::new("sh")
        .args(["-c", script])
        .spawn()
        .unwrap();
    let pid = child.id();
    for _ in 0..500 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let s = crate::procfs::parse_stat(&stat).unwrap();
        if s.comm == "sleep" {
            return (child, s.start);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    panic!("{script} never ran sleep");
}

#[test]
fn end_process_tree_waits_for_a_child_that_ignores_sigterm_and_end_now_kills_it() {
    use std::os::unix::process::ExitStatusExt;
    let (mut root, root_start) = sleeper("exec sleep 30");
    let (mut stub, stub_start) = sleeper("trap '' TERM; exec sleep 30");
    let (rp, sp) = (root.id() as i32, stub.id() as i32);
    let row = |pid, ppid, start| ProcRow {
        ppid,
        start,
        ..proc(pid, "sleep", UID, 0.0, 512)
    };
    let with = |rows: Vec<ProcRow>| {
        let mut s = snapshot();
        s.procs.extend(rows);
        s
    };
    let mut ctx = ctx();
    let mut t = mgr();
    t.open_process = worker::open_process;
    t.take(
        with(vec![row(rp, 1, root_start), row(sp, rp, stub_start)]),
        &mut ctx,
    );
    t.event(MAIN, Event::Resized, &mut ctx);
    let i = t.lines.iter().position(|l| l.pid == Some(rp)).unwrap();
    click_row(&mut t, &mut ctx, i);
    t.ask_end_tree(&mut ctx);
    let (_, ask) = t.asks.up().expect("End Process Tree asks first");
    let ask = ask.clone();
    t.asks.close();
    t.answered(ask, Some(0), &ctx);
    assert_eq!(root.wait().unwrap().signal(), Some(libc::SIGTERM));
    t.take(with(vec![row(sp, 1, stub_start)]), &mut ctx);
    assert_eq!(t.ending.len(), 1, "a child outlived the root");
    t.ending[0].since -= END_WAIT;
    t.take(with(vec![row(sp, 1, stub_start)]), &mut ctx);
    let Some((_, ask @ Ask::EndNow(Target::Processes(_)))) = t.asks.up() else {
        panic!("End Now is offered while the child runs");
    };
    let ask = ask.clone();
    t.asks.close();
    t.answered(ask, Some(0), &ctx);
    assert_eq!(stub.wait().unwrap().signal(), Some(libc::SIGKILL));
}

#[test]
fn select_columns_on_applications_adds_the_command_line_and_a_restart_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.restore(path.clone());
    assert_eq!(t.page(), Page::Applications);
    t.act(t.menu_act(2, &[4]).expect("Select Columns..."));
    let p = t
        .pick
        .as_mut()
        .expect("Select Columns opens on Applications");
    let rows = p.rows();
    assert_eq!(rows[0], (PickCol::App(TreeCol::Name), true, None));
    assert_eq!(
        rows.last(),
        Some(&(PickCol::App(TreeCol::CommandLine), false, None)),
        "Command Line starts hidden"
    );
    p.tick(PickCol::App(TreeCol::CommandLine), true);
    p.tick(PickCol::App(TreeCol::Swap), false);
    t.event(PICK, key(keysym::RETURN), &mut ctx);
    assert!(t.pick.is_none(), "OK closes it");
    let titles = |t: &TaskMgr| -> Vec<String> {
        (t.apps.view.columns.iter())
            .map(|c| c.title.clone())
            .collect()
    };
    let want = [
        "Name",
        "PID",
        "CPU",
        "Memory",
        "Disk",
        "GPU",
        "GPU Mem",
        "Command Line",
    ];
    assert_eq!(titles(&t), want);
    open_ark(&mut t, &mut ctx);
    let row = &t.apps.view.rows[t.apps.selected().unwrap()].0;
    assert_eq!(row.cells.last().unwrap(), "/usr/bin/ark --flag");
    assert_eq!(t.apps.view.rows[0].0.cells.last().unwrap(), "");
    let kept = std::fs::read_to_string(&path).unwrap();
    assert!(
        kept.contains("command_line") && !kept.contains("swap"),
        "{kept}"
    );
    let mut again = loaded(&mut ctx);
    again.restore(path);
    assert_eq!(titles(&again), want, "a restart keeps them");
}

fn key_up(sym: u32) -> Event {
    let Event::Key(k) = key(sym) else {
        unreachable!()
    };
    Event::KeyUp(k)
}

/// Esc pressed and released on the main window; true when that closed it.
fn esc(t: &mut TaskMgr, ctx: &mut Ctx) -> bool {
    let down = t.event(MAIN, key(keysym::ESCAPE), ctx).quit;
    assert!(!down, "Esc closes on its release");
    t.event(MAIN, key_up(keysym::ESCAPE), ctx).quit
}

#[test]
fn escape_closes_the_window_once_nothing_else_takes_it() {
    let mut ctx = ctx();
    let mut t = services_mgr(&mut ctx);
    t.event(MAIN, alt('i'), &mut ctx);
    assert!(t.filter_focused());
    let k = KeyInput {
        sym: keysym::ESCAPE,
        utf8: None,
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
        edit: None,
    };
    assert!(!t.event(MAIN, Event::Key(k.clone()), &mut ctx).quit);
    assert!(
        !t.event(MAIN, Event::KeyUp(k), &mut ctx).quit,
        "Alt+Esc never closes it"
    );
    t.event(MAIN, alt('i'), &mut ctx);
    assert!(t.filter_focused());
    assert!(!esc(&mut t, &mut ctx), "the filter field takes it");
    assert!(!t.filter_focused(), "and hands the keyboard to the list");
    t.event(MAIN, key(keysym::F10), &mut ctx);
    while t.bar.active.is_some() {
        assert!(!esc(&mut t, &mut ctx), "the menu bar takes it");
    }
    t.open_history_menu(10, 10, &ctx, true);
    assert!(!esc(&mut t, &mut ctx), "a popup menu takes it");
    assert!(t.popup.is_none());
    open(&mut t, &mut ctx, Page::Processes);
    drag_title(&mut t, &mut ctx, 3, 0, false);
    assert!(!esc(&mut t, &mut ctx), "a column drag takes it");
    click_release(&mut t, &mut ctx, (0, 0));
    pages::follow_form(&mut t, &ctx);
    let r = pages::layout(&t, &ctx).list.unwrap();
    let l = t.procs.layout(r, &ctx);
    let (edge, y) = (edges(&t, &l)[2], l.header.y + 4);
    let width = t.procs.view.columns[2].width;
    press_at(&mut t, &mut ctx, (edge, y));
    t.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x: edge + 30, y }),
        &mut ctx,
    );
    assert_ne!(t.procs.view.columns[2].width, width);
    assert!(!esc(&mut t, &mut ctx), "a divider drag takes it");
    assert_eq!(
        t.procs.view.columns[2].width, width,
        "and the column takes its width back"
    );
    click_release(&mut t, &mut ctx, (edge + 30, y));
    t.focus(focus::Stop::List);
    assert!(esc(&mut t, &mut ctx), "on the list it closes the window");
    t.event(MAIN, key(keysym::TAB), &mut ctx);
    assert_eq!(t.keys, focus::Stop::Form);
    assert!(esc(&mut t, &mut ctx), "on a page button too");
}

#[test]
fn a_held_esc_that_closed_a_menu_or_a_box_never_closes_the_window() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.event(MAIN, key(keysym::F10), &mut ctx);
    assert!(t.bar.active.is_some());
    for _ in 0..4 {
        assert!(
            !t.event(MAIN, key(keysym::ESCAPE), &mut ctx).quit,
            "its repeats"
        );
    }
    assert!(t.bar.active.is_none());
    assert!(!t.event(MAIN, key_up(keysym::ESCAPE), &mut ctx).quit);
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    assert!(t.asks.up().is_some());
    t.event(ASK, key(keysym::ESCAPE), &mut ctx);
    assert!(t.asks.is_empty(), "Esc closes the box");
    assert!(
        !t.event(MAIN, key_up(keysym::ESCAPE), &mut ctx).quit,
        "its release on the window closes nothing"
    );
    assert!(esc(&mut t, &mut ctx), "the next Esc does");
}

#[test]
fn esc_closes_the_window_after_a_box_a_menu_opened_mid_press() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.open_process = |_, _| reprisebus::pidfd::open(std::process::id());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 2);
    let at = row_point(&t, &ctx, 2);
    right_click(&mut t, &mut ctx, at);
    assert!(t.popup.is_some());
    for k in [keysym::DOWN, keysym::RETURN] {
        t.event(MAIN, key(k), &mut ctx);
    }
    assert!(
        matches!(t.asks.up(), Some((_, Ask::EndProcess { .. }))),
        "End Process asks"
    );
    // The host hands the box the pointer: the window never sees the right button's release.
    t.cancel_pointer(MAIN);
    t.event(ASK, key(keysym::ESCAPE), &mut ctx);
    t.event(ASK, key_up(keysym::ESCAPE), &mut ctx);
    assert!(t.asks.is_empty(), "Esc closes the box");
    t.focus(focus::Stop::List);
    assert!(
        esc(&mut t, &mut ctx),
        "Esc on the list then closes the window"
    );
}

#[test]
fn show_details_for_all_processes_is_offered_to_an_administrator_only() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    assert_eq!(t.menu_act(0, &[1]), None, "the separator follows New Task");
    assert_eq!(t.menu_act(0, &[2]), Some(Act::Quit));
    t.admin = true;
    t.set_menus();
    assert_eq!(t.menu_act(0, &[1]), Some(Act::AllDetails(true)));
    assert_eq!(t.menu_act(0, &[3]), Some(Act::Quit), "Exit stays last");
}

#[test]
fn show_details_checks_while_the_helper_runs_and_unchecks_when_it_is_refused_or_lost() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    t.admin = true;
    t.start_details = |tx, _| {
        let _ = tx.send(Err(elevated::Failure::Dismissed));
    };
    t.act(Act::AllDetails(true));
    assert_eq!(
        t.all_details,
        AllDetails::Starting,
        "checked while the prompt is up"
    );
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(
        t.all_details,
        AllDetails::Off,
        "a dismissed prompt unchecks it"
    );
    assert!(t.errors.shown().is_none(), "and says nothing");
    t.start_details = |tx, _| {
        let _ = tx.send(Ok(elevated::tests::served(std::path::Path::new("/proc"))));
    };
    t.act(Act::AllDetails(true));
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(t.all_details, AllDetails::On);
    assert_eq!(t.menu_act(0, &[1]), Some(Act::AllDetails(false)));
    t.take(snapshot(), &mut ctx);
    assert_eq!(t.all_details, AllDetails::On);
    let mut s = snapshot();
    s.helper_lost = true;
    t.take(s, &mut ctx);
    assert_eq!(
        t.all_details,
        AllDetails::Off,
        "a helper that ended unchecks it"
    );
    t.start_details = |tx, _| {
        let _ = tx.send(Err(elevated::Failure::NotAllowed));
    };
    t.act(Act::AllDetails(true));
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(t.all_details, AllDetails::Off);
    assert!(t.errors.shown().is_some(), "a refusal is said");
}

/// The processes, each a pid and start time, and the signal sent through the helper.
type Elevated = Vec<(Vec<(i32, u64)>, i32)>;

thread_local! {
    static END_ELEVATED: std::cell::RefCell<Elevated> = const { std::cell::RefCell::new(Vec::new()) };
}

#[test]
fn end_process_on_another_users_process_goes_through_the_helper_for_an_administrator() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let mut s = snapshot();
    s.procs.push(proc(300, "sshd", 0, 0.0, 4_096));
    t.take(s, &mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    t.all_users = true;
    t.take(t.snap.clone(), &mut ctx);
    let row = |t: &TaskMgr, pid| t.proc_rows.iter().position(|p| p.pid == pid).unwrap();
    let i = row(&t, 300);
    click_row(&mut t, &mut ctx, i);
    pages::follow_form(&mut t, &ctx);
    assert!(!enabled(&t, pages::END_PROCESS), "not for a user");
    t.admin = true;
    pages::follow_form(&mut t, &ctx);
    assert!(enabled(&t, pages::END_PROCESS));
    let i = row(&t, 1);
    click_row(&mut t, &mut ctx, i);
    pages::follow_form(&mut t, &ctx);
    assert!(!enabled(&t, pages::END_PROCESS), "never PID 1");
    let i = row(&t, 300);
    click_row(&mut t, &mut ctx, i);
    // Init's pidfd: the test may not signal it, as it may not signal root's sshd.
    t.open_process = |_, _| reprisebus::pidfd::open(1);
    t.end_elevated = |_, procs, sig, _, _| END_ELEVATED.with_borrow_mut(|e| e.push((procs, sig)));
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let Some((_, ask)) = t.asks.up() else {
        panic!("End Process asks first");
    };
    let ask = ask.clone();
    t.asks.close();
    t.answered(ask, Some(0), &ctx);
    assert_eq!(END_ELEVATED.take(), [(vec![(300, 400)], libc::SIGTERM)]);
    assert!(
        t.ending.is_empty(),
        "nothing is waited on until the prompt is answered"
    );
    t.signalled.0.send((0, (300, 400), true)).unwrap();
    t.take_signalled();
    assert_eq!(
        t.ending.len(),
        1,
        "once signalled, End Now is offered if it outlives the wait"
    );
}

#[test]
fn end_process_tree_waits_on_what_the_helper_signalled_as_one() {
    let ctx = ctx();
    let mut t = mgr();
    t.admin = true;
    t.end_elevated = |_, procs, sig, _, _| END_ELEVATED.with_borrow_mut(|e| e.push((procs, sig)));
    // Init's pidfd: the test may not signal it, as it may not signal root's processes.
    let root = |pid, start| Held {
        pid,
        start,
        fd: Rc::new(reprisebus::pidfd::open(1).unwrap()),
    };
    let tree = vec![root(300, 400), root(301, 401)];
    t.answered(
        Ask::EndProcess {
            name: "sshd".into(),
            procs: tree.clone(),
        },
        Some(0),
        &ctx,
    );
    assert_eq!(
        END_ELEVATED.take(),
        [(vec![(300, 400), (301, 401)], libc::SIGTERM)]
    );
    t.signalled.0.send((7, (301, 401), true)).unwrap();
    t.signalled.0.send((0, (300, 400), true)).unwrap();
    t.take_signalled();
    assert!(
        t.ending.is_empty(),
        "another call's report is none of this End's, and the End waits until the helper told \
         of each process"
    );
    t.signalled.0.send((0, (301, 401), true)).unwrap();
    t.take_signalled();
    assert_eq!(
        (t.ending.iter().map(|e| &e.target)).collect::<Vec<_>>(),
        [&Target::Processes(tree)],
        "one wait for the tree, so one End Now"
    );

    t.ending.clear();
    let own = vec![held(41, 141)];
    t.wait_for(Target::Processes(own.clone()), "ark".into());
    t.ending_elevated.push(EndingElevated {
        call: 1,
        name: "ark".into(),
        own: own.clone(),
        others: vec![(root(300, 400), None), (root(301, 401), None)],
    });
    t.signalled.0.send((1, (300, 400), false)).unwrap();
    t.signalled.0.send((1, (301, 401), true)).unwrap();
    t.take_signalled();
    assert_eq!(
        (t.ending.iter().map(|e| &e.target)).collect::<Vec<_>>(),
        [&Target::Processes(vec![held(41, 141), root(301, 401)])],
        "what the helper signalled joins the wait on the user's own processes"
    );
}

#[test]
fn a_dismissed_prompt_for_another_users_process_ends_its_end_process_quietly() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let mut s = snapshot();
    s.procs.push(proc(300, "sshd", 0, 0.0, 4_096));
    t.take(s.clone(), &mut ctx);
    open(&mut t, &mut ctx, Page::Processes);
    t.all_users = true;
    t.admin = true;
    t.take(s.clone(), &mut ctx);
    let i = t.proc_rows.iter().position(|p| p.pid == 300).unwrap();
    click_row(&mut t, &mut ctx, i);
    t.open_process = |_, _| reprisebus::pidfd::open(1);
    t.end_elevated = |_, _, _, _, _| {};
    t.event(MAIN, key(keysym::DELETE), &mut ctx);
    let Some((_, ask)) = t.asks.up() else {
        panic!("End Process asks first");
    };
    let ask = ask.clone();
    t.asks.close();
    t.answered(ask, Some(0), &ctx);
    // The password prompt stays up past the wait.
    for e in &mut t.ending {
        e.since -= END_WAIT;
    }
    t.take(s.clone(), &mut ctx);
    assert!(
        !end_now_up(&t),
        "no End Now while the password prompt is up"
    );
    t.signalled.0.send((0, (300, 400), false)).unwrap();
    t.take_signalled();
    assert!(t.ending.is_empty() && t.ending_elevated.is_empty());
    t.take(s, &mut ctx);
    assert!(!end_now_up(&t), "no End Now for a process left running");
}

#[test]
fn every_control_on_every_page_and_in_select_columns_has_a_name() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    let mut found = Vec::new();
    for page in Page::ALL {
        open(&mut t, &mut ctx, page);
        let mut tree = Tree::window("Task Manager", ctx.size);
        Extended::access(&mut t, MAIN, &mut tree, &ctx);
        assert!(tree.pushed() > 1, "{page:?} pushes its controls");
        found.extend(tree.unnamed().into_iter().map(|n| format!("{page:?}: {n}")));
    }
    open(&mut t, &mut ctx, Page::Processes);
    t.act(Act::SelectColumns);
    let children = t.children();
    assert!(!children.is_empty(), "Select Columns is open");
    for c in children {
        let mut tree = Tree::window("Task Manager", ctx.size);
        Extended::access(&mut t, c.id, &mut tree, &ctx);
        assert!(tree.pushed() > 1, "{:?} pushes its controls", c.id);
        found.extend(
            tree.unnamed()
                .into_iter()
                .map(|n| format!("{:?}: {n}", c.id)),
        );
    }
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn help_about_opens_the_about_box_and_esc_closes_it() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    assert_eq!(t.bar.titles[3].label, "Help");
    t.event(MAIN, Event::Key(alt_key('h')), &mut ctx);
    let mut a = alt_key('a');
    a.mods.alt = false;
    t.event(MAIN, Event::Key(a), &mut ctx);
    let about = repriseapp::about::ABOUT;
    let kids = t.children();
    let child = kids.iter().find(|k| k.id == about);
    assert_eq!(
        child.map(|k| k.title.as_str()),
        Some("About Task Manager"),
        "Help > About opens the About box"
    );
    t.event(about, key(keysym::ESCAPE), &mut ctx);
    assert!(
        t.children().iter().all(|k| k.id != about),
        "Esc closes the About box"
    );
}
