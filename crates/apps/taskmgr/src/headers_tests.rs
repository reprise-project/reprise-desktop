use super::*;
use crate::columns::spec;
use crate::tests::{ctx, key, loaded, open, services_mgr};
use crate::{columns, pages, userpage};
use repriseapp::{App, BTN_LEFT, BTN_RIGHT, Event, MAIN, Mods, PointerInput};
use reprisekit::controls::listview;
use reprisekit::controls::menu::MenuItem;
use reprisekit::textedit::keysym;

const LISTS: [Page; 4] = [Page::Applications, Page::Processes, Page::Services, Page::Networking];

fn titles(t: &TaskMgr) -> Vec<String> {
    let cols = match t.page() {
        Page::Applications => &t.apps.view.columns,
        Page::Services => &t.svc.list.view.columns,
        Page::Networking => &t.net.list.view.columns,
        _ => &t.procs.view.columns,
    };
    cols.iter().map(|c| c.title.clone()).collect()
}

fn list_layout(t: &mut TaskMgr, ctx: &Ctx) -> listview::Layout {
    pages::follow_form(t, ctx);
    let r = pages::layout(t, ctx).list.unwrap();
    match t.page() {
        Page::Applications => t.apps.layout(r, ctx),
        Page::Services => t.svc.list.layout(r, ctx),
        Page::Networking => t.net.list.layout(r, ctx),
        _ => t.procs.layout(r, ctx),
    }
}

/// The right edge of each column, and the header's middle row.
fn edges(t: &mut TaskMgr, ctx: &Ctx) -> (Vec<i32>, i32) {
    let l = list_layout(t, ctx);
    let cols = match t.page() {
        Page::Applications => &t.apps.view.columns,
        Page::Services => &t.svc.list.view.columns,
        Page::Networking => &t.net.list.view.columns,
        _ => &t.procs.view.columns,
    };
    let mut x = l.header.x;
    let edges = (cols.iter())
        .map(|c| {
            x += l.col_w(c);
            x
        })
        .collect();
    (edges, l.header.y + l.header.height / 2)
}

fn pointer(t: &mut TaskMgr, ctx: &mut Ctx, p: PointerInput) {
    t.event(MAIN, Event::Pointer(p), ctx);
}

fn press(t: &mut TaskMgr, ctx: &mut Ctx, (x, y): (i32, i32), button: u32) {
    let mods = Mods::default();
    let time = 0;
    pointer(t, ctx, PointerInput::Press { x, y, button, time, mods });
}

/// Drags title `from` to column `edge`'s right edge, dropping it there when `drop`.
fn drag_title(t: &mut TaskMgr, ctx: &mut Ctx, from: usize, edge: usize, drop: bool) {
    let (edges, y) = edges(t, ctx);
    press(t, ctx, (edges[from] - 10, y), BTN_LEFT);
    for x in [edges[from] - 20, edges[edge]] {
        pointer(t, ctx, PointerInput::Motion { x, y });
    }
    if drop {
        let (x, mods) = (edges[edge], Mods::default());
        let button = BTN_LEFT;
        pointer(t, ctx, PointerInput::Release { x, y, button, mods });
    }
}

#[test]
fn a_header_menu_row_hides_its_column_on_every_list_and_the_pick_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let (mut ctx, mut t) = services_mgr(ctx());
    t.restore(path.clone());
    for page in LISTS {
        open(&mut t, &mut ctx, page);
        let before = titles(&t);
        let (edges, y) = edges(&mut t, &ctx);
        press(&mut t, &mut ctx, (edges[1] - 10, y), BTN_RIGHT);
        assert!(t.popup.is_some(), "{page:?}: a right click on a title opens it");
        // The first row, the list's first column, greys; Down lands on the second.
        for k in [keysym::DOWN, keysym::RETURN] {
            t.event(MAIN, key(k), &mut ctx);
        }
        assert!(t.popup.is_none());
        let mut want = before.clone();
        want.remove(1);
        assert_eq!(titles(&t), want, "{page:?}: the second column hides");
        let shown = t.shown_cols(page).unwrap();
        let rows = selectcols::header_rows(page, &shown);
        assert!(rows[0].shown && rows[0].toggles.is_none());
        assert!(rows[..shown.len()].iter().all(|r| r.shown));
        assert!(rows[shown.len()..].iter().all(|r| !r.shown && r.toggles.is_some()));
    }
    let (mut ctx, mut again) = services_mgr(ctx);
    again.restore(path);
    for page in LISTS {
        open(&mut t, &mut ctx, page);
        open(&mut again, &mut ctx, page);
        assert_eq!(titles(&again), titles(&t), "{page:?}: a restart keeps the pick");
    }
}

#[test]
fn size_column_to_fit_greys_on_the_column_that_fills_the_list() {
    use reprisekit::access::{ROOT, Tree, accesskit::Role};
    let (mut ctx, mut t) = services_mgr(ctx());
    for (page, filler) in LISTS.into_iter().zip([0, 0, 1, 0]) {
        open(&mut t, &mut ctx, page);
        let (edges, y) = edges(&mut t, &ctx);
        for (col, edge) in edges.into_iter().take(3).enumerate() {
            press(&mut t, &mut ctx, (edge - 10, y), BTN_RIGHT);
            let mut tree = Tree::window("Task Manager", ctx.size);
            t.popup.as_ref().expect("the header menu").access(&mut tree, ROOT);
            let row = tree.find(Role::MenuItem, "Size Column to Fit").expect("the row");
            assert_eq!(tree.get(row).unwrap().is_disabled(), col == filler, "{page:?} {col}");
            t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
        }
    }
}

#[test]
fn a_hidden_column_shown_again_from_the_header_menu_goes_last() {
    let (mut ctx, mut t) = services_mgr(ctx());
    t.header_act(HeaderAct::Toggle(at(SvcCol::Description)), &mut ctx);
    t.header_act(HeaderAct::Toggle(at(SvcCol::Description)), &mut ctx);
    assert_eq!(
        t.svc.cols.order,
        [SvcCol::Name, SvcCol::Status, SvcCol::Startup, SvcCol::Group, SvcCol::Description]
    );
    let cells = &t.svc.list.view.rows[0].cells;
    assert_eq!(cells[4], "pipewire.service described", "the cells follow");
}

#[test]
fn more_opens_select_columns_for_the_list_it_was_opened_on() {
    let (mut ctx, mut t) = services_mgr(ctx());
    t.header_act(HeaderAct::More, &mut ctx);
    let (page, pick) = t.pick.as_mut().expect("Select Columns opens");
    assert_eq!(*page, Page::Services);
    let rows = pick.rows();
    assert_eq!(rows.len(), SvcCol::SPECS.len());
    assert_eq!(rows[0], (at(SvcCol::Name), true, None));
}

#[test]
fn a_title_dragged_on_applications_services_or_networking_moves_its_column_and_esc_cancels_a_drag()
{
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let (mut ctx, mut t) = services_mgr(ctx());
    t.restore(path.clone());
    for page in [Page::Applications, Page::Services, Page::Networking] {
        open(&mut t, &mut ctx, page);
        let mut want = titles(&t);
        let moved = want.remove(3);
        want.insert(1, moved);
        drag_title(&mut t, &mut ctx, 3, 0, true);
        assert_eq!(titles(&t), want, "{page:?}: the fourth title goes second");

        drag_title(&mut t, &mut ctx, 2, 0, false);
        t.event(MAIN, key(keysym::ESCAPE), &mut ctx);
        let x = 0;
        let (y, button, mods) = (0, BTN_LEFT, Mods::default());
        pointer(&mut t, &mut ctx, PointerInput::Release { x, y, button, mods });
        assert_eq!(titles(&t), want, "{page:?}: Esc moved nothing");
    }
    let (mut ctx, mut again) = services_mgr(ctx);
    again.restore(path);
    for page in [Page::Applications, Page::Services, Page::Networking] {
        open(&mut t, &mut ctx, page);
        open(&mut again, &mut ctx, page);
        assert_eq!(titles(&again), titles(&t), "{page:?}: a restart keeps the order");
    }
}

#[test]
fn select_columns_names_its_list_and_greys_on_pages_without_one() {
    let (mut ctx, mut t) = loaded(ctx());
    let want = [
        (Page::Applications, Some("Select Columns: Applications")),
        (Page::Processes, Some("Select Columns: Processes")),
        (Page::Performance, None),
        (Page::Services, Some("Select Columns: Services")),
        (Page::Users, None),
        (Page::Networking, Some("Select Columns: Networking")),
    ];
    for (page, title) in want {
        open(&mut t, &mut ctx, page);
        let item = t.bar.menus[2].items()[4].clone();
        let enabled = matches!(item, MenuItem::Entry { enabled: true, .. });
        assert_eq!(enabled, title.is_some(), "{page:?}");
        t.act(Act::SelectColumns, &mut ctx);
        let kid = t.children(&ctx).into_iter().find(|k| k.id == crate::PICK);
        assert_eq!(kid.map(|k| k.title).as_deref(), title, "{page:?}");
        t.event(crate::PICK, key(keysym::ESCAPE), &mut ctx);
    }
}

#[test]
fn a_column_keeps_its_width_through_a_move_and_a_toggle() {
    let (mut ctx, mut t) = services_mgr(ctx());
    pages::follow_form(&mut t, &ctx);
    let width = |t: &TaskMgr, c: SvcCol| {
        let i = t.svc.cols.order.iter().position(|&k| k == c).unwrap();
        t.svc.list.view.columns[i].width
    };
    t.svc.list.view.resize_column(2, 111);
    t.move_list_column(Page::Services, 4, 1, &mut ctx);
    assert_eq!(
        t.svc.cols.order,
        [SvcCol::Name, SvcCol::Group, SvcCol::Description, SvcCol::Status, SvcCol::Startup]
    );
    assert_eq!(width(&t, SvcCol::Status), 111);
    assert_eq!(width(&t, SvcCol::Group), spec(SvcCol::Group).width);
    t.header_act(HeaderAct::Toggle(at(SvcCol::Description)), &mut ctx);
    assert_eq!(width(&t, SvcCol::Status), 111);
    t.apps.view.resize_column(2, 25);
    t.move_list_column(Page::Applications, 2, 1, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(t.apps.view.columns[1].width, 25, "on Applications too, narrower than its title");
}

#[test]
fn description_fills_again_when_shown_and_a_dragged_last_column_keeps_its_width() {
    let (mut ctx, mut t) = services_mgr(ctx());
    pages::follow_form(&mut t, &ctx);
    let width = |t: &TaskMgr, c: SvcCol| {
        let i = t.svc.cols.order.iter().position(|&k| k == c).unwrap();
        t.svc.list.view.columns[i].width
    };
    assert_eq!(t.svc.cols.order.last(), Some(&SvcCol::Group));
    let last = t.svc.cols.order.len() - 1;
    t.svc.list.view.resize_column(last, 111);
    t.move_list_column(Page::Services, 2, 3, &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(width(&t, SvcCol::Group), 111);
    let toggle = || HeaderAct::Toggle(at(SvcCol::Description));
    t.header_act(toggle(), &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert!(
        width(&t, SvcCol::Name) > spec(SvcCol::Name).width,
        "Name fills while Description is hidden"
    );
    t.header_act(toggle(), &mut ctx);
    pages::follow_form(&mut t, &ctx);
    assert_eq!(t.svc.cols.order.last(), Some(&SvcCol::Description));
    assert_eq!(width(&t, SvcCol::Name), spec(SvcCol::Name).width);
    assert!(width(&t, SvcCol::Description) > spec(SvcCol::Description).width);
    assert_eq!(width(&t, SvcCol::Group), 111, "and so does a toggle");
}

#[test]
fn size_column_to_fit_on_processes_keeps_the_width_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let (mut ctx, mut t) = loaded(ctx());
    t.restore(path.clone());
    open(&mut t, &mut ctx, Page::Processes);
    t.procs.view.resize_column(1, 140);
    t.header_act(HeaderAct::Fit(1), &mut ctx);
    pages::follow_form(&mut t, &ctx);
    let fitted = t.procs.view.columns[1].width;
    assert!(fitted < 140, "PID narrows to its title and cells: {fitted}");
    assert_eq!(t.columns.widths.get(&columns::Column::Pid), Some(&fitted));
    let (mut ctx, mut again) = loaded(ctx);
    again.restore(path);
    open(&mut again, &mut ctx, Page::Processes);
    pages::follow_form(&mut again, &ctx);
    assert_eq!(again.procs.view.columns[1].width, fitted);
}

#[test]
fn services_widths_and_show_system_services_are_kept_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let (mut ctx, mut t) = services_mgr(ctx());
    t.restore(path.clone());
    open(&mut t, &mut ctx, Page::Services);
    pages::follow_form(&mut t, &ctx);
    assert!(!t.svc.system);
    t.set_system_services(true);
    let width = |t: &TaskMgr, c: SvcCol| {
        let i = t.svc.cols.order.iter().position(|&k| k == c).unwrap();
        t.svc.list.view.columns[i].width
    };
    // Name and Status as a divider drag leaves them.
    t.svc.list.view.resize_column(0, 210);
    t.svc.list.view.resize_column(2, 130);
    t.let_go_lists(false);
    pages::follow_form(&mut t, &ctx);
    let (mut ctx, mut again) = services_mgr(ctx);
    again.restore(path.clone());
    open(&mut again, &mut ctx, Page::Services);
    pages::follow_form(&mut again, &ctx);
    assert!(again.svc.system, "the check box");
    assert_eq!(width(&again, SvcCol::Name), 210);
    assert_eq!(width(&again, SvcCol::Status), 130);
    assert_eq!(
        again.svc.cols.widths.len(),
        2,
        "the columns the user left alone keep no width: {:?}",
        again.svc.cols.widths
    );
    let kept = std::fs::read_to_string(&path).unwrap();
    assert!(!kept.contains("description"), "{kept}");
}

#[test]
fn a_dragged_width_on_every_list_comes_back_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let (mut ctx, mut t) = services_mgr(ctx());
    t.restore(path.clone());
    let dragged = [
        (Page::Applications, 1),
        (Page::Processes, 1),
        (Page::Services, 2),
        (Page::Networking, 1),
        (Page::Users, userpage::SESSION),
    ];
    for (page, i) in dragged {
        open(&mut t, &mut ctx, page);
        pages::follow_form(&mut t, &ctx);
        on_list!(t, |l| l.view.resize_column(i, 143));
        t.let_go_lists(false);
    }
    let (mut ctx, mut again) = services_mgr(ctx);
    again.restore(path);
    for (page, i) in dragged {
        open(&mut again, &mut ctx, page);
        pages::follow_form(&mut again, &ctx);
        assert_eq!(on_list!(again, |l| l.view.columns[i].width), Some(143), "{page:?}");
    }
}

#[test]
fn a_damaged_kept_width_is_held_to_what_a_list_can_show() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let kept = "[widths]\npid = 2000000000\ncpu = -5\n\
                [svc_widths]\nstatus = 2000000000\nstartup = 2000000000\n\
                [user_widths]\nid = 2000000000\n";
    std::fs::write(&path, kept).unwrap();
    let (mut ctx, mut t) = services_mgr(ctx());
    t.restore(path);
    assert_eq!(t.columns.widths[&columns::Column::Pid], 10_000);
    assert_eq!(t.columns.widths[&columns::Column::Cpu], listview::MIN_COL_W);
    assert_eq!(t.svc.cols.widths[&SvcCol::Status], 10_000);
    assert_eq!(t.users.list.view.columns[2].own, Some(10_000));
    for page in [Page::Processes, Page::Services] {
        open(&mut t, &mut ctx, page);
        pages::follow_form(&mut t, &ctx);
    }
}

#[test]
fn a_kept_services_column_list_drops_unknown_keys_and_puts_name_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    std::fs::write(&path, "svc_columns = [\"status\", \"bogus\"]\n").unwrap();
    let (mut ctx, mut t) = services_mgr(ctx());
    t.restore(path);
    open(&mut t, &mut ctx, Page::Services);
    assert_eq!(t.svc.cols.order, [SvcCol::Name, SvcCol::Status]);
    assert_eq!(titles(&t), ["Name", "Status"]);
    assert_eq!(t.svc.list.view.rows[0].cells, ["pipewire", "Running"]);
}

#[test]
fn networking_s_optional_columns_and_check_boxes_are_kept_and_an_old_file_loads_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let (mut ctx, mut t) = loaded(ctx());
    t.restore(path.clone());
    t.take(crate::netpage::tests::with_net(crate::tests::snapshot()), &mut ctx);
    open(&mut t, &mut ctx, Page::Networking);
    for c in [NetCol::Rtt, NetCol::RemoteHost] {
        t.header_act(HeaderAct::Toggle(at(c)), &mut ctx);
    }
    assert_eq!(titles(&t)[10..], ["Round Trip", "Remote Host"]);
    assert_eq!(t.net.list.view.rows[0].cells[10], "24.0 ms", "the cells follow");
    t.event(MAIN, crate::tests::alt('l'), &mut ctx);
    t.event(MAIN, crate::tests::alt('g'), &mut ctx);
    let (ctx, mut again) = loaded(ctx);
    again.restore(path.clone());
    assert_eq!(again.net.cols.order, t.net.cols.order);
    assert_eq!(again.net.options, t.net.options);
    assert!(again.net.options.hide_listening && again.net.options.group);
    std::fs::write(&path, "speed = \"low\"\n").unwrap();
    let (_, mut old) = loaded(ctx);
    old.restore(path);
    assert_eq!(old.net.cols.order, Shown::new().order);
    assert_eq!(old.net.options, crate::netpage::Options::default());
}

#[test]
fn the_open_tab_and_each_list_s_sort_come_back_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskmgr.toml");
    let (mut ctx, mut t) = services_mgr(ctx());
    t.restore(path.clone());
    t.sort_apps(1, &mut ctx);
    t.sort_by(4);
    t.sort_by(4);
    t.sort_net(1);
    t.sort_services(1);
    t.sort_services(1);
    t.sort_users(3);
    open(&mut t, &mut ctx, Page::Users);
    let sorts = |t: &TaskMgr| {
        (t.app_cols.sort, t.columns.sort, t.net.cols.sort, t.svc.cols.sort, t.users.sort)
    };
    let (now, fresh) = (sorts(&t), sorts(&loaded(crate::tests::ctx()).1));
    assert!(
        now.0 != fresh.0
            && now.1 != fresh.1
            && now.2 != fresh.2
            && now.3 != fresh.3
            && now.4 != fresh.4,
        "every list sorts otherwise than at a first start: {now:?}"
    );
    let (_, mut again) = loaded(ctx);
    again.restore(path);
    assert_eq!(again.page(), Page::Users);
    assert_eq!(sorts(&again), sorts(&t));
    let views = |t: &TaskMgr| {
        [
            t.apps.view.sort,
            t.procs.view.sort,
            t.net.list.view.sort,
            t.svc.list.view.sort,
            t.users.list.view.sort,
        ]
    };
    assert_eq!(views(&again), views(&t), "the arrows sit where they were");
}
