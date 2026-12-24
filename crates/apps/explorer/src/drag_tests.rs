//! `drag`'s tests: arming and starting a drag through synthetic pointer
//! events, the window as a target, the drops on a temporary folder, the drop
//! menu and the drag image. Kept out of `drag.rs` to keep it under 800 lines.

use super::*;
use crate::BTN_RIGHT;
use crate::tests::test_ctx;
use repriseapp::Mods as SeatMods;
use repriseapp::PointerInput;
use reprisekit::controls::addressbar;

/// A folder with a file and two subfolders, shown in Icons.
fn explorer(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "hello").expect("write");
    std::fs::create_dir(dir.path().join("Box")).expect("mkdir");
    std::fs::create_dir(dir.path().join("Crate")).expect("mkdir");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.sv.mode = Mode::Icons;
    ex.draw_list_icons(ctx);
    (dir, ex)
}

fn index_of(ex: &Explorer, name: &str) -> usize {
    ex.items
        .iter()
        .position(|it| it.name == name)
        .unwrap_or_else(|| panic!("{name} is not in the listing"))
}

fn cell(ex: &Explorer, ctx: &Ctx, i: usize) -> Rect {
    let lay = ex.layout(ctx);
    ex.view_layout(lay.view, ctx).cells[i]
}

fn centre(ex: &Explorer, ctx: &Ctx, i: usize) -> (i32, i32) {
    let c = cell(ex, ctx, i);
    (c.x + c.width / 2, c.y + c.height / 2)
}

fn background(ex: &Explorer, ctx: &Ctx) -> (i32, i32) {
    let v = ex.layout(ctx).view;
    (v.x + v.width - 30, v.y + v.height - 30)
}

fn press(ex: &mut Explorer, ctx: &mut Ctx, at: (i32, i32), button: u32) {
    press_with(ex, ctx, at, button, SeatMods::default());
}

fn press_with(ex: &mut Explorer, ctx: &mut Ctx, at: (i32, i32), button: u32, mods: SeatMods) {
    ex.pointer(
        PointerInput::Press {
            x: at.0,
            y: at.1,
            button,
            time: 5000,
            mods,
        },
        ctx,
    );
}

fn ctrl() -> SeatMods {
    SeatMods {
        ctrl: true,
        shift: false,
        alt: false,
    }
}

fn selected(ex: &Explorer) -> Vec<String> {
    ex.sv
        .selection
        .set
        .iter()
        .filter_map(|&i| ex.items.get(i).map(|it| it.name.clone()))
        .collect()
}

fn select(ex: &mut Explorer, names: &[&str]) {
    for (n, name) in names.iter().enumerate() {
        let i = index_of(ex, name);
        ex.sv.selection.click(
            i,
            Mods {
                ctrl: n > 0,
                shift: false,
            },
        );
    }
}

fn motion(ex: &mut Explorer, ctx: &mut Ctx, at: (i32, i32)) -> Reply {
    ex.pointer(PointerInput::Motion { x: at.0, y: at.1 }, ctx)
}

fn release(ex: &mut Explorer, ctx: &mut Ctx, at: (i32, i32), button: u32, mods: SeatMods) {
    ex.pointer(
        PointerInput::Release {
            x: at.0,
            y: at.1,
            button,
            mods,
        },
        ctx,
    );
}

fn start(ex: &mut Explorer, ctx: &mut Ctx, from: &str, button: u32) -> Reply {
    let at = centre(ex, ctx, index_of(ex, from));
    press(ex, ctx, at, button);
    motion(ex, ctx, (at.0 + THRESHOLD + 1, at.1))
}

const FILES: Offered = Offered {
    files: true,
    link: false,
    text: true,
};

/// A drop of `paths` at `at` from a source allowing every action, then the put run to its end.
fn drop_at(
    ex: &mut Explorer,
    ctx: &mut Ctx,
    at: (i32, i32),
    paths: Vec<PathBuf>,
    action: DragAction,
) -> Reply {
    ex.drag_landed(at.0, at.1, DropId(0), ctx);
    let reply = ex.drag_drop(
        at,
        Dropped::Files(paths),
        action,
        Actions::ALL,
        DropId(0),
        ctx,
    );
    reply.and(ex.finish_puts(ctx))
}

/// Our own drag of `from` dropped on `onto` with `action`, as the compositor delivers it.
fn drag_onto(ex: &mut Explorer, ctx: &mut Ctx, from: &str, onto: &str, action: DragAction) {
    start(ex, ctx, from, BTN_LEFT);
    let end = centre(ex, ctx, index_of(ex, onto));
    ex.drag_enter(end.0, end.1, FILES, true, ctx);
    let paths = ex.drag.as_ref().expect("dragging").paths.clone();
    drop_at(ex, ctx, end, paths, action);
    ex.drag_ended();
}

/// The press arms; past the threshold the drag goes to the compositor with
/// the selection's paths and an image held where the press landed.
#[test]
fn the_threshold_hands_the_drag_to_the_compositor() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let file = index_of(&ex, "a.txt");
    let at = centre(&ex, &ctx, file);

    press(&mut ex, &mut ctx, at, BTN_LEFT);
    let d = ex.drag.as_ref().expect("the press armed a drag");
    assert!(!d.started);
    assert_eq!(d.items, [file]);

    let r = motion(&mut ex, &mut ctx, (at.0 + THRESHOLD - 1, at.1));
    assert!(r.start_drag.is_none());

    let r = motion(&mut ex, &mut ctx, (at.0 + THRESHOLD + 1, at.1));
    let out = r.start_drag.expect("the drag started");
    assert_eq!(out.paths, [ex.items[file].path.clone()]);
    assert_eq!((out.image.width, out.image.height), (75, 75));
    let c = cell(&ex, &ctx, file);
    assert_eq!(out.grab, (at.0 - c.x, at.1 - c.y));
    assert!(ex.drag.as_ref().expect("still ours").started);

    let r = motion(&mut ex, &mut ctx, (at.0 + 40, at.1));
    assert!(r.start_drag.is_none());
    ex.drag_ended();
    assert!(ex.drag.is_none());
}

/// The compositor taking the pointer as the drag starts doesn't end it; before the threshold it disarms.
#[test]
fn only_an_unstarted_drag_ends_when_the_pointer_leaves() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    start(&mut ex, &mut ctx, "a.txt", BTN_LEFT);
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert!(ex.drag.as_ref().is_some_and(|d| d.started));

    let (_dir, mut ex) = explorer(&mut ctx);
    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert!(ex.drag.is_none());
}

#[test]
fn a_covered_window_ends_an_armed_drag_with_no_drop() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    ex.cancel_pointer();
    let r = motion(&mut ex, &mut ctx, (at.0 + 40, at.1));
    assert!(r.start_drag.is_none(), "no drag starts");
    assert!(ex.drag.is_none());
}

/// Over the window, only a folder not being dragged lights up; a file is no
/// target, and the background takes the drag for the folder shown.
#[test]
fn a_drag_over_the_window_lights_only_a_folder_it_can_enter() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let (file, box_, crate_) = (
        index_of(&ex, "a.txt"),
        index_of(&ex, "Box"),
        index_of(&ex, "Crate"),
    );
    start(&mut ex, &mut ctx, "Box", BTN_LEFT);
    let own = centre(&ex, &ctx, box_);
    let r = ex.drag_enter(own.0, own.1, FILES, true, &ctx);
    assert_eq!(r.drag_accept, Some(None), "a drag is not its own target");
    assert_eq!(ex.sv.drop_target, None);

    let at = centre(&ex, &ctx, file);
    let r = ex.drag_over(at.0, at.1, &ctx);
    assert!(
        r.drag_accept.flatten().is_some(),
        "a file's row takes it for the folder shown"
    );
    assert_eq!(ex.sv.drop_target, None, "and lights nothing");

    let at = centre(&ex, &ctx, crate_);
    let r = ex.drag_over(at.0, at.1, &ctx);
    let a = r.drag_accept.flatten().expect("the other folder takes it");
    assert_eq!(a.kind, DropKind::Web);
    assert_eq!(a.preferred, Some(DragAction::Move), "a move inside a drive");
    assert_eq!(ex.sv.drop_target, Some(crate_));

    let at = background(&ex, &ctx);
    let r = ex.drag_over(at.0, at.1, &ctx);
    assert!(
        r.drag_accept.flatten().is_some(),
        "the folder shown takes it"
    );
    assert_eq!(ex.sv.drop_target, None, "and lights nothing");

    ex.drag_leave();
    assert!(ex.incoming.is_none() && ex.sv.drop_target.is_none());
}

/// Another program's drag is a copy until its files are known, then by where they live; plain text is refused.
#[test]
fn another_programs_drag_is_answered_once_its_files_arrive() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let at = background(&ex, &ctx);
    let r = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let a = r.drag_accept.flatten().expect("taken");
    assert_eq!(a.preferred, Some(DragAction::Copy));
    assert!(
        a.actions.copy && a.actions.ask && !a.actions.move_,
        "no move before the files are known: it may be links only"
    );

    let other = tempfile::tempdir_in(dir.path()).expect("a temp dir");
    let r = ex.drag_files(vec![other.path().join("x.txt")], &ctx);
    let a = r.drag_accept.flatten().expect("taken");
    assert_eq!(a.preferred, Some(DragAction::Move));
    assert!(!a.in_place);

    ex.drag_leave();
    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let r = ex.drag_files(vec![dir.path().join("a.txt")], &ctx);
    let a = r.drag_accept.flatten().expect("taken");
    assert!(a.in_place, "a file of the folder shown");

    // A folder dragged in from elsewhere cannot go into itself: the window shows `dir`.
    let r = ex.drag_files(vec![dir.path().to_path_buf()], &ctx);
    assert!(r.drag_accept.flatten().is_some(), "the first list stands");
    ex.drag_leave();
    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let r = ex.drag_files(vec![dir.path().to_path_buf()], &ctx);
    assert_eq!(r.drag_accept, Some(None));

    let text = Offered {
        files: false,
        link: false,
        text: true,
    };
    let r = ex.drag_enter(at.0, at.1, text, false, &ctx);
    assert_eq!(r.drag_accept, Some(None), "text is refused");
}

#[test]
fn what_a_drag_drops_as() {
    let link = Offered {
        files: true,
        link: true,
        text: true,
    };
    assert_eq!(drop_kind(link), Some(DropKind::Web));
    assert_eq!(drop_kind(FILES), Some(DropKind::Web));
    let text = Offered {
        text: true,
        ..Offered::default()
    };
    assert_eq!(drop_kind(text), None);
    // A browser's link is only a copy, as is a URI list whose files came back empty.
    let copy = Actions {
        copy: true,
        move_: false,
        ask: false,
    };
    let x = [PathBuf::from("/tmp/x")];
    let near = Facts {
        on_device: true,
        ..Facts::default()
    };
    assert_eq!(accept_for(link, None, near).actions, copy);
    let a = accept_for(link, Some(&x), near);
    assert_eq!(a.actions, copy);
    assert_eq!(a.preferred, Some(DragAction::Copy));
    assert_eq!(accept_for(FILES, Some(&[]), near).actions, copy);
    assert_eq!(accept_for(FILES, Some(&x), near).actions, Actions::ALL);
}

#[test]
fn a_plain_drop_moves_only_when_every_file_is_on_the_drive() {
    let home = tempfile::tempdir().expect("a temp dir");
    let here = home.path().join("x");
    std::fs::write(&here, "x").expect("write");
    let dir = home.path();
    assert!(all_on_device(std::slice::from_ref(&here), dir));
    let near = Facts {
        on_device: true,
        ..Facts::default()
    };
    let a = accept_for(FILES, Some(std::slice::from_ref(&here)), near);
    assert_eq!(a.preferred, Some(DragAction::Move));
    let mixed = [here.clone(), PathBuf::from("/proc/version")];
    assert!(!all_on_device(&mixed, dir));
    assert_eq!(
        accept_for(FILES, Some(&mixed), Facts::default()).preferred,
        Some(DragAction::Copy)
    );
    assert!(!all_on_device(&[], dir));
}

#[test]
fn a_move_onto_a_folder_moves_the_file() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);

    drag_onto(&mut ex, &mut ctx, "a.txt", "Box", DragAction::Move);

    assert!(dir.path().join("Box/a.txt").is_file(), "it moved in");
    assert!(!dir.path().join("a.txt").exists(), "and left the folder");
    assert!(ex.drag.is_none() && ex.sv.drop_target.is_none());
    assert!(ex.dialog().is_none(), "nothing went wrong");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Move));
    assert!(!ex.items.iter().any(|it| it.name == "a.txt"));
}

#[test]
fn a_copy_onto_a_folder_leaves_the_original() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);

    drag_onto(&mut ex, &mut ctx, "a.txt", "Box", DragAction::Copy);

    assert!(dir.path().join("Box/a.txt").is_file());
    assert!(dir.path().join("a.txt").is_file(), "the original stays");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
}

/// Dropped on its own folder, a move does nothing and a copy lands beside the original.
#[test]
fn only_a_move_into_the_folder_it_came_from_does_nothing() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let bg = background(&ex, &ctx);
    let paths = vec![dir.path().join("a.txt")];
    drop_at(&mut ex, &mut ctx, bg, paths.clone(), DragAction::Move);
    assert!(ex.undo.is_none(), "the move did something");
    assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 3);

    drop_at(&mut ex, &mut ctx, bg, paths.clone(), DragAction::Copy);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
    assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 4);

    // Move Here from the menu does nothing too, and tells the source it copied.
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    ex.drag_drop(
        bg,
        Dropped::Files(paths),
        DragAction::Ask,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    let r = ex.run(Command::Drop(DropOp::Move), &mut ctx);
    assert_eq!(r.answer_drop, Some(Some(DragAction::Copy)));
    ex.finish_puts(&mut ctx);
    assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 4);
}

/// Files from elsewhere dropped on the background land in the folder shown, selected, as a paste leaves them.
#[test]
fn a_drop_on_the_background_lands_in_the_folder_shown() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let src = other.path().join("far.txt");
    std::fs::write(&src, "x").expect("write");

    let bg = background(&ex, &ctx);
    drop_at(&mut ex, &mut ctx, bg, vec![src.clone()], DragAction::Copy);

    assert!(dir.path().join("far.txt").is_file());
    assert!(src.is_file());
    assert_eq!(selected(&ex), ["far.txt"]);
    assert!(
        ex.dropped_at.is_none(),
        "a drop that asked nothing leaves no box to come up"
    );
}

#[test]
fn a_drop_on_a_file_row_lands_in_the_folder_shown() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let src = other.path().join("far.txt");
    std::fs::write(&src, "x").expect("write");

    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
    drop_at(&mut ex, &mut ctx, at, vec![src.clone()], DragAction::Move);

    assert!(dir.path().join("far.txt").is_file());
    assert!(!src.exists());
}

/// A folder holding launcher `editor.desktop` (its program takes a file), `clock.desktop` (takes
/// none) and `paint.desktop` (not allowed to launch yet), shown as icons; and the editor program.
fn launchers(ctx: &mut Ctx) -> (tempfile::TempDir, tempfile::TempDir, PathBuf, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let bin = tempfile::tempdir().expect("a temp dir");
    let editor = crate::tests::program_in(bin.path(), "editor");
    for (name, exec) in [
        ("editor", format!("{} %f", editor.display())),
        ("clock", "clock".into()),
    ] {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
        reprisefs::apps::write_launcher(&dir.path().join(format!("{name}.desktop")), &text)
            .expect("write");
    }
    let paint = "[Desktop Entry]\nType=Application\nName=Paint\nExec=paint %f\n";
    std::fs::write(dir.path().join("paint.desktop"), paint).expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.sv.mode = Mode::Icons;
    ex.draw_list_icons(ctx);
    (dir, bin, editor, ex)
}

/// A launcher whose command takes files lights under a drag, takes it as a copy and opens the
/// files in its program; one that takes none, or is not allowed to launch yet, refuses them.
#[test]
fn files_dropped_on_a_launcher_open_in_its_program() {
    let mut ctx = test_ctx();
    let (dir, _bin, editor, mut ex) = launchers(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let src = other.path().join("far.txt");
    std::fs::write(&src, "x").expect("write");
    let launcher = index_of(&ex, "editor.desktop");
    let at = centre(&ex, &ctx, launcher);

    let r = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let accept = r.drag_accept.flatten().expect("the launcher takes files");
    assert_eq!(
        accept.actions,
        Actions {
            copy: true,
            move_: false,
            ask: false
        }
    );
    assert_eq!(ex.sv.drop_target, Some(launcher), "the launcher is lit");
    let reply = drop_at(&mut ex, &mut ctx, at, vec![src.clone()], DragAction::Copy);
    let argv: Vec<std::ffi::OsString> = vec![editor.into(), src.clone().into()];
    assert_eq!(reply.spawn, [argv]);
    assert!(!dir.path().join("far.txt").exists(), "nothing is copied");
    assert!(src.exists());

    for name in ["clock.desktop", "paint.desktop"] {
        let at = centre(&ex, &ctx, index_of(&ex, name));
        let r = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
        assert_eq!(r.drag_accept, Some(None), "{name} refuses");
        assert_eq!(ex.sv.drop_target, None, "{name} is not lit");
        let reply = drop_at(&mut ex, &mut ctx, at, vec![src.clone()], DragAction::Copy);
        assert!(reply.spawn.is_empty(), "{name}: {:?}", reply.spawn);
        assert!(
            !dir.path().join("far.txt").exists(),
            "nothing lands by {name}"
        );
    }
}

/// A launcher dragged from another program onto itself opens nothing, and a list of web
/// addresses is refused once read.
#[test]
fn a_launcher_takes_neither_itself_nor_web_addresses() {
    let mut ctx = test_ctx();
    let (dir, _bin, _editor, mut ex) = launchers(&mut ctx);
    let at = centre(&ex, &ctx, index_of(&ex, "editor.desktop"));

    let own = dir.path().join("editor.desktop");
    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let reply = drop_at(&mut ex, &mut ctx, at, vec![own], DragAction::Copy);
    assert!(reply.spawn.is_empty(), "{:?}", reply.spawn);

    let r = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    assert!(
        r.drag_accept.flatten().is_some(),
        "taken before the list is read"
    );
    let r = ex.drag_files(Vec::new(), &ctx);
    assert_eq!(r.drag_accept, Some(None));
    assert_eq!(ex.sv.drop_target, None);
}

#[test]
fn a_file_dropped_on_an_appimages_start_menu_entry_asks_to_open_in_it() {
    use std::os::unix::fs::PermissionsExt;
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    let image = dir.path().join("cad.AppImage");
    std::fs::write(&image, b"\x7fELF").expect("write");
    std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let entry = reprisefs::appimage::entry_path(&image).expect("a data home");
    let name = entry.file_name().unwrap().to_str().unwrap();
    let exec = image.display();
    let text = format!("[Desktop Entry]\nType=Application\nName=CAD\nExec=xdg-open {exec}\n");
    reprisefs::apps::write_launcher(&dir.path().join(name), &text).expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.mode = Mode::Icons;
    ex.draw_list_icons(&mut ctx);

    let other = tempfile::tempdir().expect("a temp dir");
    let src = other.path().join("clip.scad");
    std::fs::write(&src, "x").expect("write");
    let at = centre(&ex, &ctx, index_of(&ex, name));
    let reply = drop_at(&mut ex, &mut ctx, at, vec![src.clone()], DragAction::Copy);
    assert!(reply.spawn.is_empty(), "{reply:?}");
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the AppImage's question is up");
    };
    assert_eq!(c.paths, [image, src]);
}

#[test]
fn a_launcher_dropped_on_itself_through_a_link_opens_only_the_other_files() {
    let mut ctx = test_ctx();
    let (dir, _bin, editor, mut ex) = launchers(&mut ctx);
    let at = centre(&ex, &ctx, index_of(&ex, "editor.desktop"));
    let other = tempfile::tempdir().expect("a temp dir");
    let via = other.path().join("via");
    std::os::unix::fs::symlink(dir.path(), &via).expect("symlink");
    let src = other.path().join("far.txt");
    std::fs::write(&src, "x").expect("write");
    let own = via.join("editor.desktop");

    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let r = ex.drag_files(vec![own.clone()], &ctx);
    assert_eq!(r.drag_accept, Some(None), "itself alone is refused");
    ex.drag_leave();

    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let r = ex.drag_files(vec![own.clone(), src.clone()], &ctx);
    assert!(r.drag_accept.flatten().is_some(), "taken with another file");
    let reply = drop_at(
        &mut ex,
        &mut ctx,
        at,
        vec![own, src.clone()],
        DragAction::Copy,
    );
    let argv: Vec<std::ffi::OsString> = vec![editor.into(), src.into()];
    assert_eq!(reply.spawn, [argv]);
}

/// A drop goes through Paste's path: a taken name asks with the replace prompt first.
#[test]
fn a_drop_onto_a_name_already_taken_asks_to_replace() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    std::fs::write(dir.path().join("Box/a.txt"), "older").expect("write");

    drag_onto(&mut ex, &mut ctx, "a.txt", "Box", DragAction::Copy);

    assert!(matches!(
        ex.dialog(),
        Some(crate::dialogs::Dialog::Replace(_))
    ));
    let kept = std::fs::read_to_string(dir.path().join("Box/a.txt")).expect("read");
    assert_eq!(kept, "older", "nothing written yet");
}

/// The replace prompt a drop raises asks for the keyboard, which is on the drag's source window.
#[test]
fn the_replace_prompt_of_a_drop_asks_to_come_up() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let src = other.path().join("a.txt");
    std::fs::write(&src, "newer").expect("write");

    let bg = background(&ex, &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    let dropped = ex.drag_drop(
        bg,
        Dropped::Files(vec![src]),
        DragAction::Copy,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    let finished = ex.finish_puts(&mut ctx);
    assert!(matches!(
        ex.dialog(),
        Some(crate::dialogs::Dialog::Replace(_))
    ));
    let win = ex.dialog_win();
    assert!(
        [dropped.raise, finished.raise].contains(&Some(win)),
        "the prompt asks to come up"
    );
    assert!(ex.dropped_at.is_none(), "the drop's ask is spent");
    let kept = std::fs::read_to_string(dir.path().join("a.txt")).expect("read");
    assert_eq!(kept, "hello", "nothing written yet");
}

#[test]
fn dropping_a_folder_into_its_own_subtree_is_refused_with_an_ok_box() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let box_ = dir.path().join("Box");
    let inner = box_.join("Inner");
    std::fs::create_dir(&inner).expect("mkdir");

    ex.drop_into(std::slice::from_ref(&box_), &inner, DropOp::Move, &mut ctx);

    ex.finish_puts(&mut ctx);

    assert!(ex.put.is_none(), "no job started");
    let Some(crate::dialogs::Dialog::Message { title, text, .. }) = ex.dialog() else {
        panic!("a message box with OK alone");
    };
    assert_eq!(title, "Error Moving File or Folder");
    assert_eq!(
        text,
        "Cannot move 'Box': The destination folder is a subfolder of the source folder."
    );
    assert!(box_.is_dir() && !inner.join("Box").exists());
}

/// Escape disarms a drag not yet started, and the following release is no click.
#[test]
fn escape_disarms_a_drag_before_it_starts() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["a.txt", "Crate"]);
    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);

    ex.key(
        repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::ESCAPE,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        },
        &mut ctx,
    );
    assert!(ex.drag.is_none());
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    assert_eq!(selected(&ex).len(), 2, "the held-back click is dropped");
}

/// Our own right drag asks with the plain drop's op as default; the picked row settles the drop at the source.
#[test]
fn our_right_drag_asks_with_the_plain_op_first() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let r = start(&mut ex, &mut ctx, "a.txt", BTN_RIGHT);
    assert!(r.start_drag.is_some() && ex.popup.is_none());
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    ex.drag_enter(onto.0, onto.1, FILES, true, &ctx);
    let paths = vec![dir.path().join("a.txt")];
    drop_at(&mut ex, &mut ctx, onto, paths.clone(), DragAction::Ask);

    assert!(ex.popup.is_some(), "the drop menu is up");
    assert_eq!(
        ex.pending_drop,
        Some(PendingDrop {
            paths,
            links: Vec::new(),
            dir: dir.path().join("Box"),
            source: Actions::ALL,
        })
    );
    assert!(dir.path().join("a.txt").is_file(), "nothing yet");

    let r = ex.run(Command::Drop(DropOp::Copy), &mut ctx);
    assert_eq!(r.answer_drop, Some(Some(DragAction::Copy)));
    ex.finish_puts(&mut ctx);
    assert!(dir.path().join("Box/a.txt").is_file());
    assert!(dir.path().join("a.txt").is_file(), "Copy Here copies");
    assert!(ex.pending_drop.is_none());
}

/// Nothing takes the place of a file a drag moved out, by either button or into another window; a
/// file deleted after a drag that copied it hands its place on.
#[test]
fn nothing_is_selected_once_a_drag_took_the_selection_away() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    for name in ["b.txt", "c.txt", "d.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    ex.refresh(&mut ctx);

    drag_onto(&mut ex, &mut ctx, "a.txt", "Box", DragAction::Move);
    assert!(!dir.path().join("a.txt").exists());
    assert_eq!(selected(&ex), [""; 0], "a left drag");

    start(&mut ex, &mut ctx, "b.txt", BTN_RIGHT);
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    ex.drag_enter(onto.0, onto.1, FILES, true, &ctx);
    let paths = vec![dir.path().join("b.txt")];
    drop_at(&mut ex, &mut ctx, onto, paths, DragAction::Ask);
    let enter = repriseapp::KeyInput {
        sym: reprisekit::textedit::keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    };
    ex.event(crate::MAIN, repriseapp::Event::Key(enter), &mut ctx);
    ex.drag_ended();
    ex.finish_puts(&mut ctx);
    assert!(!dir.path().join("b.txt").exists());
    assert_eq!(selected(&ex), [""; 0], "a right drag's Move Here");

    // The first press's place again would be a double-click.
    let r = start(&mut ex, &mut ctx, "d.txt", BTN_LEFT);
    assert!(r.start_drag.is_some());
    ex.drag_ended();
    std::fs::rename(dir.path().join("d.txt"), dir.path().join("Box/d.txt")).expect("mv");
    ex.refresh(&mut ctx);
    assert_eq!(selected(&ex), [""; 0], "a drag to another window");

    std::fs::write(dir.path().join("e.txt"), "x").expect("write");
    ex.refresh(&mut ctx);
    let r = start(&mut ex, &mut ctx, "c.txt", BTN_LEFT);
    assert!(r.start_drag.is_some());
    ex.drag_ended();
    let at = centre(&ex, &ctx, index_of(&ex, "c.txt"));
    let left = repriseapp::Event::Pointer(repriseapp::PointerInput::Press {
        x: at.0,
        y: at.1,
        button: BTN_LEFT,
        time: 0,
        mods: repriseapp::Mods::default(),
    });
    ex.event(crate::MAIN, left, &mut ctx);
    ex.delete_now(&[dir.path().join("c.txt")], &[true], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(selected(&ex), ["e.txt"], "a delete hands its place on");
}

/// Another program's Ask looks the same from the right button and a shortcut
/// drag, leading with the plain op; Create Shortcuts Here answers as a copy.
#[test]
fn another_programs_ask_leads_with_the_plain_op() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    let paths = vec![dir.path().join("a.txt")];
    drop_at(&mut ex, &mut ctx, onto, paths, DragAction::Ask);
    assert!(ex.popup.is_some());
    let r = ex.run(Command::Drop(DropOp::Shortcut), &mut ctx);
    assert_eq!(r.answer_drop, Some(Some(DragAction::Copy)));
    ex.finish_puts(&mut ctx);
    let made: Vec<_> = std::fs::read_dir(dir.path().join("Box"))
        .expect("list")
        .filter_map(|e| e.ok())
        .collect();
    assert_eq!(made.len(), 1, "one shortcut");
    assert!(dir.path().join("a.txt").is_file());

    assert_eq!(ask_default(false, true), DropOp::Move);
    assert_eq!(ask_default(false, false), DropOp::Copy);
    assert_eq!(ask_default(true, true), DropOp::Shortcut);
}

/// Enter with no row highlighted runs the bold row: Move Here for a same-device drop.
#[test]
fn enter_on_the_drop_menu_runs_the_bold_row() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    start(&mut ex, &mut ctx, "a.txt", BTN_RIGHT);
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    ex.drag_enter(onto.0, onto.1, FILES, true, &ctx);
    let paths = vec![dir.path().join("a.txt")];
    drop_at(&mut ex, &mut ctx, onto, paths, DragAction::Ask);
    assert!(ex.popup.is_some(), "the drop menu is up");

    let r = ex.key(
        repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        },
        &mut ctx,
    );
    assert_eq!(r.answer_drop, Some(Some(DragAction::Move)));
    assert!(ex.popup.is_none());
    ex.finish_puts(&mut ctx);
    assert!(dir.path().join("Box/a.txt").is_file());
    assert!(!dir.path().join("a.txt").exists(), "Move Here moves");
}

/// The drop menu brings the window forward to take the keyboard, stays up as the pointer leaves
/// the window for the menu, and closes, cancelling at the source, once the keyboard goes elsewhere.
#[test]
fn the_drop_menu_takes_the_keyboard_and_outlives_the_pointer_leaving() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    let paths = vec![dir.path().join("a.txt")];
    let r = drop_at(&mut ex, &mut ctx, onto, paths, DragAction::Ask);
    assert_eq!(r.raise, Some(crate::MAIN));
    ex.event(crate::MAIN, repriseapp::Event::Focus(true), &mut ctx);
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert!(ex.popup.is_some(), "the menu stays up");
    assert!(ex.settle_drop(Reply::none()).answer_drop.is_none());

    let r = ex.event(crate::MAIN, repriseapp::Event::Focus(false), &mut ctx);
    assert!(ex.popup.is_none());
    assert_eq!(r.answer_drop, Some(None));
}

/// With the raise refused and no grab, the menu never gets the keyboard: the pointer staying off
/// the window and the menu past the grace closes it and cancels the drop at the source.
#[test]
fn a_drop_menu_without_the_keyboard_closes_when_the_pointer_stays_off() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    let paths = vec![dir.path().join("a.txt")];
    ex.event(crate::MAIN, repriseapp::Event::Focus(false), &mut ctx);
    drop_at(&mut ex, &mut ctx, onto, paths, DragAction::Ask);
    let asked = ex.drop_asked.expect("the menu asked for the keyboard");
    let r = ex.pointer(PointerInput::Leave, &mut ctx);
    assert!(r.tick, "the leave waits for the raise");
    assert_eq!(ex.drop_left_tick(asked), (false, true));
    assert!(ex.popup.is_some(), "up inside the grace");

    ex.pointer(
        PointerInput::Motion {
            x: onto.0,
            y: onto.1,
        },
        &mut ctx,
    );
    let past = asked + crate::drag::DROP_MENU_GRACE;
    assert_eq!(ex.drop_left_tick(past), (false, false));
    assert!(ex.popup.is_some(), "the pointer came back onto the menu");

    ex.pointer(PointerInput::Leave, &mut ctx);
    assert_eq!(ex.drop_left_tick(past), (true, false));
    assert!(ex.popup.is_none());
    assert_eq!(ex.settle_drop(Reply::none()).answer_drop, Some(None));
}

/// The pointer reaching the menu before the raise lands leaves the window first: the menu
/// stays up and takes the keyboard when it comes.
#[test]
fn a_drop_menu_outlives_the_pointer_leaving_before_the_raise_lands() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    let paths = vec![dir.path().join("a.txt")];
    ex.event(crate::MAIN, repriseapp::Event::Focus(false), &mut ctx);
    drop_at(&mut ex, &mut ctx, onto, paths, DragAction::Ask);
    let asked = ex.drop_asked.expect("the menu asked for the keyboard");
    ex.pointer(PointerInput::Leave, &mut ctx);
    assert!(ex.popup.is_some(), "the leave alone closes nothing");
    ex.event(crate::MAIN, repriseapp::Event::Focus(true), &mut ctx);
    let past = asked + crate::drag::DROP_MENU_GRACE;
    assert_eq!(ex.drop_left_tick(past), (false, false));
    assert!(ex.popup.is_some(), "the raise landed");
    assert!(ex.settle_drop(Reply::none()).answer_drop.is_none());
}

/// Cancel, or the menu closing without a row, cancels the drop at the source.
#[test]
fn a_drop_menu_closed_without_a_row_cancels_the_drop() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let onto = centre(&ex, &ctx, index_of(&ex, "Box"));
    let paths = vec![dir.path().join("a.txt")];

    drop_at(&mut ex, &mut ctx, onto, paths.clone(), DragAction::Ask);
    let r = ex.run(Command::DropCancel, &mut ctx);
    assert_eq!(r.answer_drop, Some(None));

    drop_at(&mut ex, &mut ctx, onto, paths, DragAction::Ask);
    let r = ex.settle_drop(Reply::none());
    assert!(r.answer_drop.is_none(), "the menu is still up");
    ex.popup = None;
    let r = ex.settle_drop(Reply::none());
    assert_eq!(r.answer_drop, Some(None));
    assert!(ex.pending_drop.is_none());
    assert!(!dir.path().join("Box/a.txt").exists());
}

/// A row answers with an action the source allows; a shortcut falls back to a move for a move-only source.
#[test]
fn a_menu_row_answers_with_what_the_source_allows() {
    let copy_only = Actions {
        copy: true,
        move_: false,
        ask: false,
    };
    let move_only = Actions {
        copy: false,
        move_: true,
        ask: false,
    };
    assert_eq!(answer_for(DropOp::Copy, copy_only), Some(DragAction::Copy));
    assert_eq!(answer_for(DropOp::Move, copy_only), None);
    assert_eq!(
        answer_for(DropOp::Shortcut, move_only),
        Some(DragAction::Move)
    );
    assert_eq!(answer_for(DropOp::Shortcut, Actions::default()), None);
}

/// Rows in order, the default bold and a row the source cannot settle greyed.
#[test]
fn the_drop_menus_rows() {
    let labels = |default, source| {
        crate::menus::drop_menu(default, source)
            .items()
            .iter()
            .map(|i| match i {
                reprisekit::controls::menu::MenuItem::Entry {
                    label,
                    bold,
                    enabled,
                    ..
                } => (label.clone(), *bold, *enabled),
                reprisekit::controls::menu::MenuItem::Separator
                | reprisekit::controls::menu::MenuItem::Heading(_) => {
                    ("-".to_string(), false, true)
                }
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(DropOp::Move, Actions::ALL),
        [
            ("Copy Here".to_string(), false, true),
            ("Move Here".to_string(), true, true),
            ("Create Shortcuts Here".to_string(), false, true),
            ("-".to_string(), false, true),
            ("Cancel".to_string(), false, true),
        ]
    );
    let copy_only = Actions {
        copy: true,
        move_: false,
        ask: true,
    };
    let rows = labels(DropOp::Shortcut, copy_only);
    assert!(rows[2].1, "Create Shortcuts Here is the default");
    assert!(!rows[1].2, "Move Here is greyed");

    let m = crate::menus::drop_menu(DropOp::Move, Actions::ALL);
    assert_eq!(m.command(&[0]), Command::Drop(DropOp::Copy));
    assert_eq!(m.command(&[1]), Command::Drop(DropOp::Move));
    assert_eq!(m.command(&[2]), Command::Drop(DropOp::Shortcut));
    assert_eq!(m.command(&[4]), Command::DropCancel);
}

/// A browser's link dropped on a folder becomes a link file named after its
/// title, numbered past an existing one; the files of a mixed drop land too.
#[test]
fn a_dropped_link_becomes_a_link_file() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let far = other.path().join("far.txt");
    std::fs::write(&far, "x").expect("write");
    let link = Uri::Url {
        url: "https://example.org/page".into(),
        title: Some("Example Page".into()),
    };
    let bg = background(&ex, &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    let r = ex.drag_drop(
        bg,
        Dropped::Uris(vec![link.clone()]),
        DragAction::Copy,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    assert!(r.redraw, "the drop highlight goes at once");
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    ex.drag_drop(
        bg,
        Dropped::Uris(vec![link, Uri::File(far)]),
        DragAction::Copy,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    let text = std::fs::read_to_string(dir.path().join("Example Page.desktop")).expect("read");
    assert!(text.contains("Type=Link\n") && text.contains("URL=https://example.org/page\n"));
    assert!(dir.path().join("Example Page (2).desktop").is_file());
    assert!(dir.path().join("far.txt").is_file(), "the file came too");
    assert!(ex.items.iter().any(|it| it.name == "Example Page.desktop"));
}

/// A local file a browser's link names is copied, never moved; the drop menu greys Move Here for it.
#[test]
fn a_browsers_link_to_a_file_is_only_copied() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir_in(dir.path()).expect("a temp dir");
    let far = other.path().join("far.txt");
    std::fs::write(&far, "x").expect("write");
    let link = Offered {
        files: true,
        link: true,
        text: true,
    };
    let bg = background(&ex, &ctx);
    ex.drag_enter(bg.0, bg.1, link, false, &ctx);
    ex.drag_files(vec![far.clone()], &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    ex.drag_drop(
        bg,
        Dropped::Uris(vec![Uri::File(far.clone())]),
        DragAction::Move,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(dir.path().join("far.txt").is_file(), "it came");
    assert!(far.is_file(), "and stayed where it was");

    ex.drag_enter(bg.0, bg.1, link, false, &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    ex.drag_drop(
        bg,
        Dropped::Uris(vec![Uri::File(far.clone())]),
        DragAction::Ask,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    let p = ex.pending_drop.as_ref().expect("the drop menu asks");
    assert!(p.source.copy && !p.source.move_);
}

/// A drag dropped elsewhere and still awaiting its finish lends its files to no other drag.
#[test]
fn another_drag_does_not_take_our_dropped_drags_files() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    start(&mut ex, &mut ctx, "Box", BTN_LEFT);
    let at = background(&ex, &ctx);
    let r = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    assert!(ex.incoming.as_ref().is_some_and(|i| i.paths.is_none()));
    let a = r.drag_accept.flatten().expect("taken");
    assert!(!a.actions.move_, "its files are not known yet");
}

/// The picture beside a dropped link arrives under its own name, next to a file that has it; a
/// link that is no web address makes no file, and a box says so.
#[test]
fn a_browsers_picture_becomes_a_file_and_a_drop_of_nothing_says_so() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    std::fs::write(dir.path().join("cat.png"), "mine").expect("write");
    let bg = background(&ex, &ctx);
    let mut drop = |ex: &mut Explorer, items: Vec<Uri>| {
        ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
        let data = Dropped::Uris(items);
        let (copy, source) = (DragAction::Copy, Actions::ALL);
        ex.drag_drop(bg, data, copy, source, DropId(0), &mut ctx);
        ex.finish_puts(&mut ctx);
    };
    let picture = Uri::Picture {
        name: "cat.png".into(),
        bytes: b"theirs"[..].into(),
    };
    drop(&mut ex, vec![picture]);
    let read = |name: &str| std::fs::read(dir.path().join(name)).expect(name);
    assert_eq!(read("cat.png"), b"mine");
    assert_eq!(read("cat (2).png"), b"theirs");
    assert!(ex.dialog().is_none());

    let count = || std::fs::read_dir(dir.path()).expect("list").count();
    let before = count();
    drop(&mut ex, Vec::new());
    assert!(ex.dialog().is_some(), "a box says the drop brought nothing");
    assert_eq!(count(), before);
}

#[test]
fn undo_after_a_dropped_picture_and_link_takes_them_and_not_the_move_before() {
    let _guard = reprisebus::mutex::lock(&crate::tests::TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = crate::fileops::tests::DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let moved = dir.path().join("Box/a.txt");
    std::fs::rename(dir.path().join("a.txt"), &moved).expect("move");
    ex.undos.push(Undoable::Rename {
        from: dir.path().join("a.txt"),
        to: moved.clone(),
        id: file_id(&moved),
    });
    let bg = background(&ex, &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    let data = Dropped::Uris(vec![
        Uri::Picture {
            name: "cat.png".into(),
            bytes: b"theirs"[..].into(),
        },
        Uri::Url {
            url: "https://a.org/".into(),
            title: None,
        },
    ]);
    let (copy, source) = (DragAction::Copy, Actions::ALL);
    ex.drag_drop(bg, data, copy, source, DropId(0), &mut ctx);
    ex.finish_puts(&mut ctx);
    let made = [dir.path().join("a.org.desktop"), dir.path().join("cat.png")];
    assert!(made.iter().all(|p| p.is_file()));
    let mut chosen = ex.selected_paths();
    chosen.sort();
    assert_eq!(chosen, made);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::New));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(made.iter().all(|p| !p.exists()), "one undo takes both");
    assert!(moved.is_file(), "the move stays");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));
}

#[test]
fn a_failed_drag_out_of_another_windows_compressed_folder_raises_no_second_box() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let bg = background(&ex, &ctx);
    let copies = crate::tests::scratch().join("cache/reprise/archives/1/a.txt");
    for (named, boxed) in [(copies, false), (PathBuf::from("/tmp/a.txt"), true)] {
        for landed_empty in [true, false] {
            ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
            ex.drag_files(vec![named.clone()], &ctx);
            ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
            if landed_empty {
                let (copy, source) = (DragAction::Copy, Actions::ALL);
                let data = Dropped::Uris(Vec::new());
                ex.drag_drop(bg, data, copy, source, DropId(0), &mut ctx);
            } else {
                ex.drag_gone(Some(DropId(0)), &mut ctx);
            }
            assert_eq!(ex.dialog().is_some(), boxed, "{}", named.display());
            ex.dialogs = Default::default();
        }
    }
}

#[test]
fn a_move_only_source_writes_no_link() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let bg = background(&ex, &ctx);
    let move_only = Actions {
        copy: false,
        move_: true,
        ask: true,
    };
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    let r = ex.drag_drop(
        bg,
        Dropped::Uris(vec![Uri::Url {
            url: "https://example.org/".into(),
            title: None,
        }]),
        DragAction::Ask,
        move_only,
        DropId(0),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(r.answer_drop, Some(None));
    assert_eq!(std::fs::read_dir(dir.path()).expect("list").count(), 3);
}

#[test]
fn a_dropped_web_link_is_a_trusted_link() {
    let dir = tempfile::tempdir().expect("a temp dir");
    if let Err(e) = reprisefs::apps::write_launcher(&dir.path().join("probe"), "x") {
        eprintln!(
            "SKIPPED: {} takes no user xattrs ({e})",
            dir.path().display()
        );
        return;
    }
    let links = [Uri::Url {
        url: "https://example.org/page".into(),
        title: Some("Example Page".into()),
    }];
    let file = dir.path().join("Example Page.desktop");
    let (made, result) = write_links(&links, dir.path());
    assert_eq!(result, Ok(()));
    assert_eq!(made, [(file.clone(), file_id(&file))]);
    let meta = std::fs::metadata(&file).expect("written");
    match reprisefs::apps::shortcut_at(&file, &meta) {
        Some(reprisefs::apps::Shortcut::Link(l)) => assert_eq!(l.url, "https://example.org/page"),
        other => panic!("a link shortcut, got {other:?}"),
    }
}

#[test]
fn write_links_keeps_going_past_a_failure() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let links = [
        Uri::Url {
            url: "https://a.org/".into(),
            title: Some("..hidden".into()),
        },
        Uri::Url {
            url: "https://b.org/".into(),
            title: None,
        },
    ];
    let (made, result) = write_links(&links, dir.path());
    assert_eq!((made.len(), result), (2, Ok(())));
    assert!(dir.path().join("hidden.desktop").is_file());
    assert!(dir.path().join("b.org.desktop").is_file());
    let gone = dir.path().join("gone");
    let picture = Uri::Picture {
        name: "cat.png".into(),
        bytes: b"x"[..].into(),
    };
    let (made, result) = write_links(&[picture], &gone);
    assert!(made.is_empty());
    let err = result.expect_err("no folder");
    assert!(err.starts_with("Cannot copy 'cat.png': "), "{err}");
    let err = write_links(&links, &gone).1.expect_err("no folder");
    assert!(err.starts_with("Cannot create hidden.desktop"), "{err}");
}

/// The image stacks every dragged icon where it sits in the view, held where the press landed.
#[test]
fn the_drag_image_stacks_every_dragged_icon() {
    for mode in [Mode::Icons, Mode::Tiles] {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        ex.sv.mode = mode;
        // The test theme has no 48 px icons; a tile draws only the icon it wears.
        for e in &mut ex.sv.entries {
            e.icon48 = Some(std::rc::Rc::new(Canvas::from_pixels(
                48,
                48,
                vec![!0; 48 * 48],
            )));
        }
        select(&mut ex, &["a.txt", "Box", "Crate"]);
        let cells: Vec<Rect> = ["a.txt", "Box", "Crate"]
            .iter()
            .map(|n| cell(&ex, &ctx, index_of(&ex, n)))
            .collect();
        let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
        press(&mut ex, &mut ctx, at, BTN_LEFT);
        let (img, grab) = ex.drag_image(&mut ctx, 1).expect("an image");

        // An icon is drawn in a square cell; a tile in its own, its 48 px icon at (5, 4).
        let (square, (ix, iy, n)) = match mode {
            Mode::Icons => (true, (21, 2, 32)),
            _ => (false, (5, 4, 48)),
        };
        // Icons cut at the square round the pointer; tiles keep those whole in the square round
        // the pressed tile's centre.
        let bounds = match square {
            true => cells
                .iter()
                .map(|c| Rect::new(c.x, c.y, iconview::CELL, iconview::CELL))
                .reduce(|a, b| a.union(&b))
                .expect("cells")
                .intersect(&Rect::new(at.0 - 128, at.1 - 128, 256, 256)),
            false => {
                let p = cells[0];
                let (cx, cy) = (p.x + p.width / 2, p.y + p.height / 2);
                let window = Rect::new(cx - 128, cy - 128, 256, 256);
                (cells.iter().copied())
                    .filter(|c| window.intersect(c) == *c)
                    .reduce(|a, b| a.union(&b))
                    .expect("the pressed tile")
            }
        };
        assert_eq!(
            (img.width as i32, img.height as i32),
            (bounds.width, bounds.height),
            "{mode:?}"
        );
        assert_eq!(grab, (at.0 - bounds.x, at.1 - bounds.y), "{mode:?}");
        // Each cell's icon is in the image, faded: a pixel inside its icon square is drawn, at most half opaque.
        let icon_in = |c: &&Rect| {
            let sq = Rect::new(c.x + ix, c.y + iy, n, n);
            sq.intersect(&bounds) == sq
        };
        let whole: Vec<&Rect> = cells.iter().filter(icon_in).collect();
        assert!(whole.len() >= 2, "{mode:?}: at least two icons whole");
        for c in whole {
            let (x0, y0) = (c.x - bounds.x, c.y - bounds.y);
            let alphas: Vec<u32> = (0..n)
                .flat_map(|y| (0..n).map(move |x| (x, y)))
                .map(|(x, y)| img.get(x0 + ix + x, y0 + iy + y) >> 24)
                .collect();
            assert!(alphas.iter().any(|&a| a > 0), "{mode:?}: an icon at {c:?}");
            assert!(alphas.iter().all(|&a| a <= 128), "{mode:?}: faded");
        }
    }
}

/// Drawn again at another scale the image is that scale's and the pointer holds the same point
/// of it. Its theme icons wear the listing's resampled until they decode at that scale off the
/// loop; the image is asked for again then.
#[test]
fn the_drag_image_draws_again_at_another_scale() {
    const SMALL: u32 = 0xffc0_2020;
    const BIG: u32 = 0xff20_40c0;
    let themes = tempfile::tempdir().expect("a temp dir");
    let theme = themes.path().join("flat");
    let mut index = "[Icon Theme]\nName=Flat\nDirectories=32x32/places,64x64/places\n".to_string();
    for (px, argb) in [(32u32, SMALL), (64, BIG)] {
        let dir = format!("{px}x{px}/places");
        index += &format!("\n[{dir}]\nSize={px}\nType=Fixed\n");
        std::fs::create_dir_all(theme.join(&dir)).expect("mkdir");
        let mut c = Canvas::new(px, px);
        c.pixels.fill(argb);
        let png = reprisekit::raster::to_png(&c);
        std::fs::write(theme.join(&dir).join("folder.png"), png).expect("png");
    }
    std::fs::write(theme.join("index.theme"), index).expect("index");
    let mut ctx = test_ctx();
    ctx.icons = reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
        "flat",
        &[themes.path().to_path_buf()],
    ));
    let (_dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["Box"]);
    let c = cell(&ex, &ctx, index_of(&ex, "Box"));
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    let started = motion(&mut ex, &mut ctx, (at.0 + THRESHOLD + 1, at.1));
    assert!(started.start_drag.is_some(), "the drag started");
    let (one, grab) = ex.drag_image(&mut ctx, 1).expect("an image");
    let (two, grab2) = ex.drag_image(&mut ctx, 2).expect("an image at scale 2");

    assert_eq!(grab2, grab);
    assert_eq!(two.scale(), 2);
    assert_eq!((two.width, two.height), (one.width, one.height));
    // The folder icon's middle, in the image's logical px.
    let (x, y) = (
        c.x - (at.0 - grab.0) + 21 + 16,
        c.y - (at.1 - grab.1) + 2 + 16,
    );
    let rgb = |img: &Canvas, s: i32| {
        let dw = img.device_size().0 as i32;
        let [_, r, _, b] = img.pixels[(y * s * dw + x * s) as usize].to_be_bytes();
        (r, b)
    };
    let (r, b) = rgb(&one, 1);
    assert!(r > b, "scale 1 wears the 32 px folder");
    let (r, b) = rgb(&two, 2);
    assert!(
        r > b,
        "until it lands scale 2 wears the 32 px folder resampled"
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !ex.wake(&mut ctx).redraw_drag {
        assert!(
            std::time::Instant::now() < deadline,
            "the decode asks for the image again"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (two, _) = ex.drag_image(&mut ctx, 2).expect("an image at scale 2");
    let (r, b) = rgb(&two, 2);
    assert!(b > r, "scale 2 wears the 64 px folder");
    assert_eq!(ctx.icons.scale(), 1, "the window's cache keeps its scale");
}

/// A folder's own icon file is decoded at an output's scale once the drag reaches it: the
/// first image there is the listing's resampled, the next, asked for when the decode lands, is
/// the file drawn again at that scale.
#[test]
fn a_dragged_icon_file_is_decoded_again_at_another_scale() {
    let pics = tempfile::tempdir().expect("a temp dir");
    let pic = pics.path().join("checks.png");
    let mut checks = Canvas::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            checks.pixels[(y * 64 + x) as usize] = match (x + y) % 2 {
                0 => 0xff00_0000,
                _ => 0xffff_ffff,
            };
        }
    }
    std::fs::write(&pic, reprisekit::raster::to_png(&checks)).expect("png");
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    let folder = dir.path().join("Pic");
    std::fs::create_dir(&folder).expect("mkdir");
    let entry = format!("[Desktop Entry]\nIcon={}\n", pic.display());
    std::fs::write(folder.join(".directory"), entry).expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.mode = Mode::Icons;
    let i = index_of(&ex, "Pic");
    let c = cell(&ex, &ctx, i);
    let at = centre(&ex, &ctx, i);
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    let started = motion(&mut ex, &mut ctx, (at.0 + THRESHOLD + 1, at.1));
    let grab = started.start_drag.expect("the drag started").grab;
    // A device pixel of the folder icon and its right neighbour.
    let (x, y) = (
        c.x - (at.0 - grab.0) + 21 + 16,
        c.y - (at.1 - grab.1) + 2 + 16,
    );
    let pair = |img: &Canvas| {
        let s = img.scale();
        let dw = img.device_size().0 as i32;
        let p = (y * s * dw + x * s) as usize;
        (img.pixels[p], img.pixels[p + 1])
    };

    let (one, _) = ex.drag_image(&mut ctx, 1).expect("an image");
    let (a, b) = pair(&one);
    assert_eq!(
        a, b,
        "scale 1 wears the checks decoded to 32 px, an even grey"
    );
    let (stretched, _) = ex.drag_image(&mut ctx, 2).expect("an image at scale 2");
    let (a, b) = pair(&stretched);
    assert_eq!(
        a, b,
        "until the decode lands scale 2 wears the 32 px grey resampled"
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !ex.wake(&mut ctx).redraw_drag {
        assert!(
            std::time::Instant::now() < deadline,
            "the decode asks for the image again"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (two, _) = ex.drag_image(&mut ctx, 2).expect("an image at scale 2");
    let (a, b) = pair(&two);
    let red = |p: u32| (p >> 16 & 0xff) as i32;
    assert!(
        (red(a) - red(b)).abs() >= 0x40,
        "scale 2 wears the checks decoded at 64 px, dark beside light: {a:08x} {b:08x}"
    );
    assert!(!ex.wake(&mut ctx).redraw_drag, "nothing more to decode");
}

/// A Thumbnails drag carries each thumbnail's own picture in its frame, the frame centred in the cell.
#[test]
fn a_thumbnails_drag_image_carries_the_picture() {
    const PICTURE: u32 = 0xFF20_8040;
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    ex.sv.mode = Mode::Thumbnails;
    let i = index_of(&ex, "a.txt");
    ex.sv.entries[i].thumb = Some(Canvas::from_pixels(60, 40, vec![PICTURE; 60 * 40]).into());
    select(&mut ex, &["a.txt"]);
    let c = cell(&ex, &ctx, i);
    let at = centre(&ex, &ctx, i);
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    let (img, grab) = ex.drag_image(&mut ctx, 1).expect("an image");
    assert_eq!((img.width as i32, img.height as i32), (c.width, c.height));
    assert_eq!(grab, (at.0 - c.x, at.1 - c.y));
    let mut faded = Canvas::from_pixels(1, 1, vec![PICTURE]);
    faded.fade(1, 2);
    // The 96 px frame sits 17 px in and 3 px down; the picture is centred in it.
    assert_eq!(
        img.get(17 + 48, 3 + 48),
        faded.pixels[0],
        "the picture, faded"
    );
    assert_ne!(img.get(17 + 2, 3 + 2) >> 24, 0, "the frame's white");
}

/// At a larger text size an icon mode's image is made of the dragged whole grown icon cells inside the grown square.
#[test]
fn the_drag_image_grows_with_the_text_size() {
    const EXPECTED_CELL: [(u32, (i32, i32)); 2] = [(150, (116, 112)), (200, (150, 144))];
    let modes = [Mode::Icons, Mode::Tiles, Mode::Thumbnails];
    for (pct, (w, h)) in EXPECTED_CELL {
        for mode in modes {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::theme::Theme::default().with_text_size(pct);
            // Room for the grown Folders bar and the view's cells beside it.
            ctx.size = (1600, 900);
            let (_dir, mut ex) = explorer(&mut ctx);
            ex.sv.mode = mode;
            select(&mut ex, &["a.txt", "Box", "Crate"]);
            let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
            press(&mut ex, &mut ctx, at, BTN_LEFT);
            let (img, grab) = ex.drag_image(&mut ctx, 1).expect("an image");
            let side = 256 * pct as i32 / 100;
            let window = Rect::new(at.0 - side / 2, at.1 - side / 2, side, side);
            let bounds = ["a.txt", "Box", "Crate"]
                .iter()
                .map(|n| cell(&ex, &ctx, index_of(&ex, n)))
                .map(|c| match mode {
                    Mode::Icons => Rect::new(c.x, c.y, w, h),
                    _ => c,
                })
                .filter(|c| window.intersect(c) == *c)
                .reduce(|a, b| a.union(&b))
                .expect("a whole cell");
            assert_eq!(
                (img.width as i32, img.height as i32),
                (bounds.width, bounds.height),
                "{mode:?} at {pct}%"
            );
            assert_eq!(
                grab,
                (at.0 - bounds.x, at.1 - bounds.y),
                "{mode:?} at {pct}%"
            );
        }
    }
}

/// A List or Details drag of several rows carries every dragged row where it sits, at 100% and grown,
/// held where the press landed: two of three rows dragged make an image three rows tall.
#[test]
fn a_rows_drag_image_carries_every_dragged_row() {
    for pct in [100, 150] {
        for mode in [Mode::List, Mode::Details] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::theme::Theme::default().with_text_size(pct);
            let (_dir, mut ex) = explorer(&mut ctx);
            ex.sv.mode = mode;
            let rows: Vec<Rect> = ["Box", "Crate", "a.txt"]
                .iter()
                .map(|n| cell(&ex, &ctx, index_of(&ex, n)))
                .collect();
            assert!(
                rows[0].y < rows[1].y && rows[1].y < rows[2].y,
                "{mode:?}: one row each"
            );
            select(&mut ex, &["Box", "a.txt"]);
            let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
            press(&mut ex, &mut ctx, at, BTN_LEFT);
            let (img, grab) = ex.drag_image(&mut ctx, 1).expect("an image");
            let top = rows[0].y;
            assert_eq!(
                img.height as i32,
                rows[2].bottom() - top,
                "{mode:?} at {pct}%"
            );
            assert_eq!(grab.1, at.1 - top, "{mode:?} at {pct}%");
            // The test theme has no icons: a row is drawn when its name's ink is.
            let inked = |r: &Rect| {
                (r.y - top..r.bottom() - top)
                    .any(|y| (0..img.width as i32).any(|x| img.get(x, y) >> 24 > 0))
            };
            assert!(inked(&rows[0]), "{mode:?} at {pct}%: Box drawn");
            assert!(!inked(&rows[1]), "{mode:?} at {pct}%: Crate left out");
            assert!(inked(&rows[2]), "{mode:?} at {pct}%: a.txt drawn");
        }
    }
}

/// The press's selection change is held back over an already selected entry, so dragging one of several carries all.
#[test]
fn a_press_on_a_selected_entry_drags_the_whole_selection() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["a.txt", "Crate"]);

    let r = start(&mut ex, &mut ctx, "a.txt", BTN_LEFT);
    let out = r.start_drag.expect("started");
    assert_eq!(
        out.paths.len(),
        2,
        "the press did not collapse the selection"
    );
    assert_eq!(selected(&ex).len(), 2);
}

/// The same press released without a drag is a plain click collapsing the selection to the entry.
#[test]
fn a_release_without_a_drag_applies_the_click_the_press_held_back() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["a.txt", "Crate"]);
    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));

    press(&mut ex, &mut ctx, at, BTN_LEFT);
    assert_eq!(
        selected(&ex).len(),
        2,
        "still both while the button is down"
    );
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());

    assert_eq!(selected(&ex), ["a.txt"]);
}

/// A Ctrl-press on a selected entry doesn't deselect it under the drag; the toggle waits for a release without drag.
#[test]
fn ctrl_on_a_selected_entry_drags_it_and_only_toggles_on_a_click() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["a.txt", "Crate"]);
    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
    press_with(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());
    let d = ex.drag.as_ref().expect("armed");
    assert_eq!(d.items.len(), 2, "the entry pressed is still in the drag");
    assert!(d.pending_click.is_some(), "the toggle is held back");
    let r = motion(&mut ex, &mut ctx, (at.0 + THRESHOLD + 1, at.1));
    assert_eq!(r.start_drag.expect("started").paths.len(), 2);

    // Ctrl-press and release without travelling does toggle the entry out.
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["a.txt", "Crate"]);
    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
    press_with(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());
    release(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());

    assert_eq!(selected(&ex), ["Crate"]);
    assert!(ex.drag.is_none());
}

/// A Ctrl-press outside the selection adds it at once and drags the larger selection.
#[test]
fn ctrl_on_an_unselected_entry_adds_it_and_drags_both() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["Crate"]);
    let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));

    press_with(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());

    let d = ex.drag.as_ref().expect("armed");
    assert_eq!(d.items.len(), 2);
    assert!(d.pending_click.is_none(), "nothing left to apply");
    assert_eq!(selected(&ex).len(), 2);
}

/// A right press that never travels is a plain right click: the release opens the context menu.
#[test]
fn a_right_press_without_a_drag_still_opens_the_item_menu() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let file = index_of(&ex, "a.txt");
    let at = centre(&ex, &ctx, file);

    press(&mut ex, &mut ctx, at, BTN_RIGHT);
    release(&mut ex, &mut ctx, at, BTN_RIGHT, SeatMods::default());

    assert!(ex.popup.is_some(), "the item menu opened on the release");
    assert!(ex.drag.is_none());
    assert_eq!(
        ex.sv.selection.set.iter().copied().collect::<Vec<_>>(),
        [file]
    );
}

/// A read-only place arms no drag, so its entries' menu opens on the press.
#[test]
fn a_right_click_in_a_read_only_place_opens_the_item_menu() {
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
    ex.sv.mode = Mode::Icons;
    assert!(!ex.items.is_empty(), "Computer lists something");
    let at = centre(&ex, &ctx, 0);

    press(&mut ex, &mut ctx, at, BTN_RIGHT);
    release(&mut ex, &mut ctx, at, BTN_RIGHT, SeatMods::default());

    assert!(ex.popup.is_some(), "the drive's menu opened");
    assert_eq!(ex.sv.selection.set.iter().copied().collect::<Vec<_>>(), [0]);
}

/// A drag left armed by a press whose release never came holds no menu back.
#[test]
fn a_right_click_in_a_read_only_place_opens_the_menu_past_a_stale_drag() {
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
    ex.sv.mode = Mode::Icons;
    ex.drag = Some(Drag {
        button: BTN_LEFT,
        origin: (0, 0),
        started: false,
        items: vec![0],
        paths: vec![PathBuf::from("/stale")],
        pressed: PathBuf::from("/stale"),
        pending_click: None,
        tab: None,
        image: None,
    });
    let at = centre(&ex, &ctx, 0);

    press(&mut ex, &mut ctx, at, BTN_RIGHT);

    assert!(ex.popup.is_some(), "the drive's menu opened on the press");
    assert!(ex.drag.is_none(), "the stale drag is gone");
}

/// Computer's drives take no writes and have nothing to drag.
#[test]
fn a_press_in_a_read_only_place_arms_nothing() {
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
    ex.sv.mode = Mode::Icons;
    assert!(!ex.items.is_empty(), "Computer lists something");

    ex.arm_drag(0, BTN_LEFT, 10, 10);

    assert!(ex.drag.is_none(), "Computer armed a drag");
    // The same call in a folder arms one, so the guard stopped it above, not an empty listing.
    let (_dir, mut ex) = explorer(&mut ctx);
    ex.arm_drag(index_of(&ex, "a.txt"), BTN_LEFT, 10, 10);
    assert!(ex.drag.is_some());
}

/// In a place that arms no drag, a press on an entry of a multi-selection applies its click at
/// once, leaving what a click and release leave in a folder: a plain click collapses the
/// selection to it, Ctrl toggles it out, Shift picks the range from the anchor.
#[test]
fn a_press_that_arms_no_drag_applies_its_click_at_once() {
    let places = [
        Place::Computer,
        Place::network(),
        Place::Device {
            uri: "mtp://phone/".into(),
            name: crate::place::DeviceName("Phone".into()),
        },
    ];
    let plain = SeatMods::default();
    let shift = SeatMods {
        shift: true,
        ..plain
    };
    let click = |place: Option<&Place>, mods: SeatMods, release_too: bool| {
        let mut ctx = test_ctx();
        let (_dir, mut ex) = explorer(&mut ctx);
        if let Some(place) = place {
            ex.place = place.clone();
        }
        select(&mut ex, &["Box", "a.txt", "Crate"]);
        let at = centre(&ex, &ctx, index_of(&ex, "a.txt"));
        press_with(&mut ex, &mut ctx, at, BTN_LEFT, mods);
        let armed = ex.drag.is_some();
        if release_too {
            release(&mut ex, &mut ctx, at, BTN_LEFT, mods);
        }
        let mut got = selected(&ex);
        got.sort();
        (armed, got)
    };
    for mods in [plain, ctrl(), shift] {
        let (_, want) = click(None, mods, true);
        assert_ne!(
            want,
            ["Box", "Crate", "a.txt"],
            "{mods:?} changes the selection in a folder"
        );
        for place in &places {
            assert_eq!(
                click(Some(place), mods, false),
                (false, want.clone()),
                "{place:?} {mods:?} on the press"
            );
            assert_eq!(
                click(Some(place), mods, true).1,
                want,
                "{place:?} {mods:?} after the release"
            );
        }
    }
}

/// A drive under Computer is a directory with a mount path, so `is_dir`
/// alone would light it as a drop target; its place is read-only, so neither it nor its background is one.
#[test]
fn a_read_only_place_is_no_drop_target() {
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Computer, &mut ctx);
    ex.sv.mode = Mode::Icons;
    assert!(!ex.items.is_empty(), "Computer lists something");
    assert!(
        ex.items[0].is_dir,
        "and its first entry looks like a folder"
    );
    let at = centre(&ex, &ctx, 0);
    assert_eq!(ex.drag_target(at.0, at.1, &[], &ctx), None);
    let bg = background(&ex, &ctx);
    assert_eq!(ex.drag_target(bg.0, bg.1, &[], &ctx), None);
}

#[test]
fn a_drop_on_the_address_bar_goes_into_its_field() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let r = ex.layout(&ctx).address.expect("the address bar shows");
    let text = Offered {
        files: false,
        link: false,
        text: true,
    };
    let at = (r.x + r.width / 2, r.y + r.height / 2);
    let a = ex.drag_enter(at.0, at.1, text, false, &ctx);
    let a = a.drag_accept.flatten().expect("the field takes text");
    assert_eq!(a.kind, DropKind::Text);
    assert!(ex.address.combo.drop_x.is_some(), "the drop caret shows");
    ex.address.combo.edit = Some(reprisekit::textedit::TextEdit::new("", false));
    ex.drag_landed(at.0, at.1, DropId(0), &ctx);
    assert!(
        ex.address.combo.drop_x.is_none(),
        "the landing ends the drag"
    );
    let bg = background(&ex, &ctx);
    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    ex.drag_gone(None, &mut ctx);
    let r = ex.drag_drop(
        at,
        Dropped::Text("/tmp".into()),
        DragAction::Ask,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    assert_eq!(r.answer_drop, Some(Some(DragAction::Copy)));
    assert_eq!(ex.address.text(), "/tmp");
    assert_eq!(ex.focus, crate::Focus::Address);
    assert!(ex.address.combo.drop_x.is_none());

    let f = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    assert_eq!(
        f.drag_accept.flatten().map(|a| a.kind),
        Some(DropKind::Files),
        "files drop their paths"
    );
    ex.drag_leave();
    assert!(ex.address.combo.drop_x.is_none());
}

/// The middle of tab `i` in the strip.
fn tab_centre(ex: &Explorer, ctx: &Ctx, i: usize) -> (i32, i32) {
    let t = ex.tab_layout(ctx).expect("the strip shows").tabs[i];
    (t.x + t.width / 2, t.y + t.height / 2)
}

#[test]
fn a_drop_on_a_closed_tab_lands_in_its_folder() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.open_in_new_tab(Place::Folder(dir.path().join("Box")), &mut ctx);
    ex.open_in_new_tab(Place::Computer, &mut ctx);
    start(&mut ex, &mut ctx, "a.txt", BTN_LEFT);
    let paths = ex.drag.as_ref().expect("dragging").paths.clone();

    let at = tab_centre(&ex, &ctx, 1);
    let r = ex.drag_enter(at.0, at.1, FILES, true, &ctx);
    let a = r.drag_accept.flatten().expect("the tab's folder takes it");
    assert_eq!(a.preferred, Some(DragAction::Move), "a move inside a drive");
    assert_eq!(ex.tabs.strip.hot, Some(1), "the tab lights");

    let computer = tab_centre(&ex, &ctx, 2);
    let r = ex.drag_over(computer.0, computer.1, &ctx);
    assert_eq!(r.drag_accept, Some(None), "Computer takes no drop");
    assert_eq!(ex.tabs.strip.hot, Some(2), "but its tab lights to open");

    ex.drag_over(at.0, at.1, &ctx);
    drop_at(&mut ex, &mut ctx, at, paths, DragAction::Move);
    ex.drag_ended();
    assert!(
        dir.path().join("Box/a.txt").exists(),
        "the file moved into Box"
    );
    assert!(!dir.path().join("a.txt").exists());
    assert_eq!(ex.tabs.strip.open, 0, "the window stays on its tab");
    assert_eq!(ex.tabs.strip.hot, None);
}

#[test]
fn a_drag_resting_on_a_closed_tab_opens_it() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let boxed = dir.path().join("Box");
    ex.open_in_new_tab(Place::Folder(boxed.clone()), &mut ctx);
    start(&mut ex, &mut ctx, "a.txt", BTN_LEFT);

    let open = tab_centre(&ex, &ctx, 0);
    let r = ex.drag_enter(open.0, open.1, FILES, true, &ctx);
    assert!(
        !r.tick && ex.drop_tab.is_none(),
        "the open tab waits for nothing"
    );

    let at = tab_centre(&ex, &ctx, 1);
    let r = ex.drag_over(at.0, at.1, &ctx);
    assert!(r.tick, "a closed tab waits to open");
    let (_, since) = ex.drop_tab.expect("resting on tab 1");
    let r = ex.drop_tab_tick(since + TAB_OPENS_AFTER / 2, &mut ctx);
    assert!(r.tick, "still waiting");
    assert_eq!(ex.tabs.strip.open, 0);

    let r = ex.drop_tab_tick(since + TAB_OPENS_AFTER, &mut ctx);
    assert_eq!(ex.tabs.strip.open, 1, "the tab opened");
    assert_eq!(ex.place, Place::Folder(boxed.clone()));
    assert!(ex.drop_tab.is_none() && !r.tick);
    assert!(
        r.drag_accept.flatten().is_some(),
        "the drag is answered for the folder it opened"
    );

    let paths = ex.drag.as_ref().expect("still dragging").paths.clone();
    let bg = background(&ex, &ctx);
    drop_at(&mut ex, &mut ctx, bg, paths, DragAction::Move);
    ex.drag_ended();
    assert!(
        boxed.join("a.txt").exists(),
        "the drop landed in the opened tab's folder"
    );
}

#[test]
fn a_drag_moving_off_a_tab_stops_its_wait() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.open_in_new_tab(Place::Folder(dir.path().join("Box")), &mut ctx);
    let at = tab_centre(&ex, &ctx, 1);
    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let (_, since) = ex.drop_tab.expect("resting on tab 1");
    let bg = background(&ex, &ctx);
    ex.drag_over(bg.0, bg.1, &ctx);
    assert!(ex.drop_tab.is_none() && ex.tabs.strip.hot.is_none());
    let r = ex.drop_tab_tick(since + TAB_OPENS_AFTER, &mut ctx);
    assert!(!r.tick);
    assert_eq!(ex.tabs.strip.open, 0, "no tab opened");

    ex.drag_over(at.0, at.1, &ctx);
    ex.drag_leave();
    assert!(ex.drop_tab.is_none() && ex.tabs.strip.hot.is_none());
}

#[test]
fn a_drag_resting_on_a_tab_opens_that_tab_after_another_closes() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let crate_dir = dir.path().join("Crate");
    ex.open_in_new_tab(Place::Folder(dir.path().join("Box")), &mut ctx);
    ex.open_in_new_tab(Place::Folder(crate_dir.clone()), &mut ctx);
    let at = tab_centre(&ex, &ctx, 2);
    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let (_, since) = ex.drop_tab.expect("resting on tab 2");

    ex.close_tab(1, &mut ctx);
    ex.drop_tab_tick(since + TAB_OPENS_AFTER, &mut ctx);
    assert_eq!(ex.tabs.strip.open, 1);
    assert_eq!(
        ex.place,
        Place::Folder(crate_dir),
        "the tab rested on opened"
    );
}

#[test]
fn a_closed_tab_whose_folder_is_gone_takes_no_drop() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.open_in_new_tab(Place::Folder(dir.path().join("Gone")), &mut ctx);
    start(&mut ex, &mut ctx, "a.txt", BTN_LEFT);
    let paths = ex.drag.as_ref().expect("dragging").paths.clone();

    let at = tab_centre(&ex, &ctx, 1);
    let r = ex.drag_enter(at.0, at.1, FILES, true, &ctx);
    assert_eq!(r.drag_accept, Some(None), "the drag is refused");
    let r = drop_at(&mut ex, &mut ctx, at, paths, DragAction::Move);
    ex.drag_ended();
    assert!(r.answer_drop.is_none() || r.answer_drop == Some(None));
    assert!(dir.path().join("a.txt").exists(), "the file stayed");
    assert!(ex.dialog().is_none(), "no failed operation box");
}

#[test]
fn a_closed_tab_whose_folder_goes_before_the_data_comes_takes_no_drop() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.open_in_new_tab(Place::Folder(dir.path().join("Box")), &mut ctx);
    start(&mut ex, &mut ctx, "a.txt", BTN_LEFT);
    let paths = ex.drag.as_ref().expect("dragging").paths.clone();

    let at = tab_centre(&ex, &ctx, 1);
    ex.drag_enter(at.0, at.1, FILES, true, &ctx);
    ex.drag_landed(at.0, at.1, DropId(0), &ctx);
    std::fs::rename(dir.path().join("Box"), dir.path().join("Bin")).expect("rename");
    let data = Dropped::Files(paths);
    ex.drag_drop(
        at,
        data,
        DragAction::Move,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    ex.drag_ended();
    assert!(dir.path().join("a.txt").exists(), "the file stayed");
    assert!(!dir.path().join("Bin/a.txt").exists());
    assert!(ex.dialog().is_none(), "no failed operation box");
}

#[test]
fn a_drag_keeps_its_image_when_another_tab_opens_under_it() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.open_in_new_tab(Place::Folder(dir.path().join("Box")), &mut ctx);
    start(&mut ex, &mut ctx, "a.txt", BTN_LEFT);
    let (image, grab) = ex.drag_image(&mut ctx, 1).expect("an image");

    let at = tab_centre(&ex, &ctx, 1);
    ex.drag_enter(at.0, at.1, FILES, true, &ctx);
    let (_, since) = ex.drop_tab.expect("resting on tab 1");
    ex.drop_tab_tick(since + TAB_OPENS_AFTER, &mut ctx);
    assert_eq!(ex.tabs.strip.open, 1);
    let (again, grab_again) = ex.drag_image(&mut ctx, 1).expect("still an image");
    assert_eq!(grab_again, grab);
    assert_eq!(again.pixels, image.pixels, "the image of the files dragged");
}

/// The red of the reddest pixel: the drag image's text is black, so only the icon carries red.
fn reddest(img: &Canvas) -> u32 {
    (0..img.height as i32)
        .flat_map(|y| (0..img.width as i32).map(move |x| (x, y)))
        .map(|(x, y)| (img.get(x, y) >> 16) & 0xff)
        .max()
        .unwrap_or(0)
}

/// A cut row's icon drags faded as the view draws it: half the strength of an uncut one.
#[test]
fn a_cut_rows_drag_image_fades_its_icon_as_the_view_does() {
    for mode in [Mode::List, Mode::Details, Mode::Icons] {
        let red = |cut: bool| {
            let mut ctx = test_ctx();
            let (_dir, mut ex) = explorer(&mut ctx);
            ex.sv.mode = mode;
            let i = index_of(&ex, "a.txt");
            let px = if mode == Mode::Icons { 32 } else { 16 };
            let mut icon = Canvas::new(px, px);
            icon.fill_rect(
                Rect::new(0, 0, px as i32, px as i32),
                reprisekit::theme::Color::rgb(255, 0, 0),
            );
            let e = &mut ex.sv.entries[i];
            e.icon = Some(std::rc::Rc::new(icon.clone()));
            e.icon32 = Some(std::rc::Rc::new(icon));
            e.cut = cut;
            select(&mut ex, &["a.txt"]);
            let at = centre(&ex, &ctx, i);
            press(&mut ex, &mut ctx, at, BTN_LEFT);
            reddest(&ex.drag_image(&mut ctx, 1).expect("an image").0)
        };
        let (whole, cut) = (red(false), red(true));
        assert!(whole > 0, "{mode:?}: the icon is drawn");
        assert!(
            cut.abs_diff(whole / 2) <= 1,
            "{mode:?}: a cut icon drags at half strength, {cut} of {whole}"
        );
    }
}

/// A Details drag pressed with the Name column scrolled out of view carries the rows' names,
/// drawn at the body's left edge, instead of an empty image.
#[test]
fn a_details_drag_with_the_name_column_scrolled_out_still_carries_its_rows() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    ex.sv.mode = Mode::Details;
    for col in ex.sv.columns.iter_mut().skip(1) {
        col.width = 2000;
    }
    let name_w = ex.sv.columns[0].width;
    ex.sv.left = name_w + 40;
    let i = index_of(&ex, "a.txt");
    select(&mut ex, &["a.txt"]);
    let row = cell(&ex, &ctx, i);
    let body = ex.layout(&ctx).view;
    let at = (body.x + body.width / 2, row.y + row.height / 2);
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    assert!(ex.drag.is_some(), "a press on the row arms a drag");
    let (img, grab) = ex.drag_image(&mut ctx, 1).expect("an image");
    assert!(
        img.width > 0 && img.height > 0,
        "got {}x{}",
        img.width,
        img.height
    );
    assert!(
        (0..img.height as i32).any(|y| (0..img.width as i32).any(|x| img.get(x, y) >> 24 > 0)),
        "the name is drawn"
    );
    assert_eq!(grab.1, at.1 - row.y, "held where the press landed");
}

#[test]
fn a_drag_whose_files_answer_late_offers_copy_until_they_do() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir_in(dir.path()).expect("a temp dir");
    let far = other.path().join("far.txt");
    std::fs::write(&far, "x").expect("write");
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let bg = background(&ex, &ctx);
    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    let r = ex.drag_files(vec![far.clone()], &ctx);
    let preferred = |r: Reply| r.drag_accept.flatten().and_then(|a| a.preferred);
    assert_eq!(preferred(r), Some(DragAction::Copy));

    drop(closed);
    ex.held = None;
    let end = std::time::Instant::now() + crate::LIST_WAIT;
    while preferred(ex.drag_over(bg.0, bg.1, &ctx)) != Some(DragAction::Move) {
        assert!(std::time::Instant::now() < end, "the read landed");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn a_link_drop_past_its_deadline_writes_nothing() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let link = Uri::Url {
        url: "https://example.org/page".into(),
        title: Some("Example Page".into()),
    };
    let bg = background(&ex, &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    ex.drag_drop(
        bg,
        Dropped::Uris(vec![link]),
        DragAction::Copy,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { title, text, .. }) => {
            assert_eq!(title, "Error Creating Shortcut");
            assert_eq!(text, "The location is not responding. Nothing was changed.");
        }
        _ => panic!("the give-up box is up"),
    }

    drop(closed);
    ex.held = None;
    std::thread::sleep(std::time::Duration::from_millis(100));
    ex.wake(&mut ctx);
    assert!(!dir.path().join("Example Page.desktop").exists());
}

#[test]
fn a_link_drop_is_in_the_history_before_the_window_takes_its_answer() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let undos = reprisefs::undo::SharedUndo::default();
    let link = Uri::Url {
        url: "https://example.org/page".into(),
        title: Some("Example Page".into()),
    };
    let (made, result) = write_links_undoably(&[link], dir.path(), &undos);
    assert_eq!(result, Ok(()));
    assert_eq!(made, [dir.path().join("Example Page.desktop")]);
    assert_eq!(undos.label(), Some(reprisefs::undo::Label::New));
}

#[test]
fn a_right_press_on_the_rename_boxs_frame_keeps_it_in_every_mode() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let a = index_of(&ex, "a.txt");
    let px = ctx.theme.fonts.size_px;
    for mode in [Mode::List, Mode::Details, Mode::Tiles, Mode::Icons] {
        ex.sv.set_mode(mode);
        ex.sv.selection.set_only(Some(a));
        ex.run(crate::commands::Command::Rename, &mut ctx);
        let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
        let r = shellview::rename_rect(&ex.sv, &sl, a, &ctx.text, px).expect("the box is up");
        for at in [
            (r.x, r.y + r.height / 2),
            (r.right() - 1, r.y + r.height / 2),
        ] {
            press(&mut ex, &mut ctx, at, BTN_RIGHT);
            assert!(
                ex.sv.edit.is_some(),
                "{mode:?}: a press at {at:?} keeps the box"
            );
        }
        ex.commit_rename(&mut ctx);
    }
}

#[test]
fn a_right_press_in_the_rename_box_keeps_it_and_one_in_the_address_field_focuses_it() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let a = index_of(&ex, "a.txt");
    ex.sv.selection.set_only(Some(a));
    ex.run(crate::commands::Command::Rename, &mut ctx);
    let px = ctx.theme.fonts.size_px;
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let r = shellview::label_rect(&ex.sv, &sl, a, &ctx.text, px);
    press(&mut ex, &mut ctx, (r.x + 2, r.y + r.height / 2), BTN_RIGHT);
    let (_, ed) = ex
        .sv
        .edit
        .clone()
        .expect("the box stays up for its edit menu");
    assert_eq!(
        ed.selection(),
        0.."a".len(),
        "the selection stays for the menu"
    );

    let band = ex.layout(&ctx).address.expect("the address bar shows");
    let al = addressbar::layout(&ex.address, &ctx.text, px, band, &ctx.theme.controls());
    let at = (al.field.x + 4, al.field.y + al.field.height / 2);
    press(&mut ex, &mut ctx, at, BTN_RIGHT);
    assert!(
        ex.sv.edit.is_none(),
        "a press off the box commits the rename"
    );
    press(&mut ex, &mut ctx, at, BTN_RIGHT);
    assert_eq!(ex.focus, crate::Focus::Address);
    let edit = ex.address.combo.edit.as_ref().expect("the field edits");
    assert!(
        !edit.has_selection() && edit.caret() < edit.text().len(),
        "the caret moved to the press"
    );
}

#[test]
fn a_right_press_in_the_rename_box_past_its_selection_moves_the_caret_there() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let a = index_of(&ex, "a.txt");
    ex.sv.selection.set_only(Some(a));
    ex.run(crate::commands::Command::Rename, &mut ctx);
    let px = ctx.theme.fonts.size_px;
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let r = shellview::label_rect(&ex.sv, &sl, a, &ctx.text, px);
    press(
        &mut ex,
        &mut ctx,
        (r.right() - 1, r.y + r.height / 2),
        BTN_RIGHT,
    );
    let (_, ed) = ex
        .sv
        .edit
        .clone()
        .expect("the box stays up for its edit menu");
    assert!(!ed.has_selection(), "the stem's selection is dropped");
    assert_eq!(ed.caret(), "a.txt".len(), "the caret is at the press");
}

/// A left press at `at` with `time`, its release, then whatever the caller does next.
fn left_press_at(ex: &mut Explorer, ctx: &mut Ctx, at: (i32, i32), time: u32, shift: bool) {
    ex.pointer(
        PointerInput::Press {
            x: at.0,
            y: at.1,
            button: BTN_LEFT,
            time,
            mods: SeatMods {
                shift,
                ..SeatMods::default()
            },
        },
        ctx,
    );
}

#[test]
fn a_left_press_in_the_rename_box_places_the_caret_and_a_drag_or_double_click_selects() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("old notes.txt"), "").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    for mode in [Mode::Icons, Mode::List, Mode::Details, Mode::Tiles] {
        ex.sv.mode = mode;
        let i = index_of(&ex, "old notes.txt");
        ex.sv.selection.set_only(Some(i));
        ex.run(crate::commands::Command::Rename, &mut ctx);
        let px = ctx.theme.fonts.size_px;
        let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
        let r = shellview::label_rect(&ex.sv, &sl, i, &ctx.text, px);
        let name_len = "old notes.txt".len();
        let pts: Vec<(i32, i32)> = (0..name_len)
            .map(|byte| {
                (r.y..r.bottom())
                    .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                    .find(|&(x, y)| {
                        shellview::edit_index_at(&ex.sv, &sl, x, y, &ctx.text, px) == Some(byte)
                    })
                    .unwrap_or_else(|| panic!("{mode:?}: no point lands on byte {byte}"))
            })
            .collect();
        let caret = |ex: &Explorer| ex.sv.edit.as_ref().expect("the box stays up").1.clone();

        left_press_at(&mut ex, &mut ctx, pts[2], 1000, false);
        assert_eq!(
            caret(&ex).selection(),
            2..2,
            "{mode:?}: the caret is at the press"
        );
        motion(&mut ex, &mut ctx, pts[7]);
        assert_eq!(caret(&ex).selection(), 2..7, "{mode:?}: the drag selects");
        release(&mut ex, &mut ctx, pts[7], BTN_LEFT, SeatMods::default());
        motion(&mut ex, &mut ctx, pts[9]);
        assert_eq!(
            caret(&ex).selection(),
            2..7,
            "{mode:?}: the release ends the drag"
        );

        left_press_at(&mut ex, &mut ctx, pts[9], 3000, true);
        assert_eq!(caret(&ex).selection(), 2..9, "{mode:?}: Shift extends");
        let at = pts[6];
        left_press_at(&mut ex, &mut ctx, at, 5000, false);
        release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
        left_press_at(&mut ex, &mut ctx, at, 5100, false);
        assert_eq!(
            caret(&ex).selection(),
            4..9,
            "{mode:?}: a double click selects the word, short of the dot"
        );
        release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
        ex.key(
            repriseapp::KeyInput {
                sym: reprisekit::textedit::keysym::ESCAPE,
                utf8: None,
                mods: SeatMods::default(),
                edit: None,
            },
            &mut ctx,
        );
        assert!(ex.sv.edit.is_none(), "{mode:?}: Escape closes the box");
    }
}

#[test]
fn the_address_field_and_the_rename_box_copy_and_paste_text() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let ctrl = |ch: u8| repriseapp::KeyInput {
        sym: u32::from(ch),
        utf8: None,
        mods: SeatMods {
            ctrl: true,
            ..SeatMods::default()
        },
        edit: reprisekit::textedit::key_for(u32::from(ch), true, false, None),
    };
    ex.focus = crate::Focus::Address;
    ex.address.set_place("/srv/data", None);
    ex.key(ctrl(b'a'), &mut ctx);
    let copied = ex.key(ctrl(b'c'), &mut ctx).copy;
    assert_eq!(copied.as_deref(), Some("/srv/data"));
    assert!(
        ex.key(ctrl(b'v'), &mut ctx).paste,
        "Ctrl+V asks for the clipboard"
    );
    ex.paste_text("/srv/other\nmore");
    assert_eq!(
        ex.address.text(),
        "/srv/other",
        "the paste replaces the selection"
    );

    let a = index_of(&ex, "a.txt");
    ex.sv.selection.set_only(Some(a));
    ex.run(crate::commands::Command::Rename, &mut ctx);
    assert_eq!(ex.key(ctrl(b'x'), &mut ctx).copy.as_deref(), Some("a"));
    assert!(ex.key(ctrl(b'v'), &mut ctx).paste);
    ex.paste_text("b/c");
    let (_, ed) = ex.sv.edit.clone().expect("the box is up");
    assert_eq!(ed.text(), "bc.txt", "a name takes no slash");
}

fn ctrl_v() -> repriseapp::KeyInput {
    repriseapp::KeyInput {
        sym: u32::from(b'v'),
        utf8: None,
        mods: ctrl(),
        edit: reprisekit::textedit::key_for(u32::from(b'v'), true, false, None),
    }
}

fn bare(sym: u32) -> repriseapp::KeyInput {
    repriseapp::KeyInput {
        sym,
        utf8: None,
        mods: SeatMods::default(),
        edit: None,
    }
}

fn f2() -> repriseapp::KeyInput {
    bare(reprisekit::textedit::keysym::F2)
}

#[test]
fn a_paste_asked_in_the_address_field_lands_there_after_a_click_and_f2_open_a_rename_box() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    ex.focus = crate::Focus::Address;
    ex.address.set_place("/srv/data", None);
    assert!(ex.key(ctrl_v(), &mut ctx).paste);
    let a = index_of(&ex, "a.txt");
    let at = centre(&ex, &ctx, a);
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    ex.key(f2(), &mut ctx);
    assert!(ex.sv.edit.is_some(), "F2 opened the rename box");

    ex.event(
        repriseapp::MAIN,
        repriseapp::Event::Pasted("XPASTE".into()),
        &mut ctx,
    );
    let (_, ed) = ex.sv.edit.clone().expect("the box is still up");
    assert_eq!(ed.text(), "a.txt");
    assert_eq!(ex.address.text(), "/srv/dataXPASTE");
}

#[test]
fn a_rename_pick_is_the_primary_selection_and_a_middle_click_pastes_into_the_address() {
    use reprisekit::textedit::keysym;
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    ex.sv.selection.set_only(Some(index_of(&ex, "a.txt")));
    ex.key(f2(), &mut ctx);
    let shift = SeatMods {
        shift: true,
        ..SeatMods::default()
    };
    let end = repriseapp::KeyInput {
        sym: keysym::END,
        utf8: None,
        mods: shift,
        edit: reprisekit::textedit::key_for(keysym::END, false, true, None),
    };
    ex.key(end, &mut ctx);
    let up = repriseapp::Event::KeyUp(bare(keysym::SHIFT_L));
    let r = ex.event(repriseapp::MAIN, up, &mut ctx);
    assert_eq!(
        r.copy_primary.as_deref(),
        Some("a.txt"),
        "letting Shift go offers the pick"
    );
    ex.key(bare(keysym::ESCAPE), &mut ctx);
    assert!(ex.sv.edit.is_none());

    let place = ex.address.text().to_string();
    let al = ex.address_layout(&ctx).expect("the Address bar shows");
    let t = al.combo.text;
    press(
        &mut ex,
        &mut ctx,
        (t.x + 1, t.y + t.height / 2),
        crate::tabs::BTN_MIDDLE,
    );
    assert_eq!(ex.focus, crate::Focus::Address);
    assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
    let pasted = repriseapp::Event::PastedPrimary("X".into());
    ex.event(repriseapp::MAIN, pasted, &mut ctx);
    assert_eq!(ex.address.text(), format!("X{place}"));
}

#[test]
fn a_middle_click_in_a_folders_rename_box_pastes_at_the_press_and_opens_no_tab() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let i = index_of(&ex, "Box");
    ex.sv.selection.set_only(Some(i));
    ex.key(f2(), &mut ctx);
    let px = ctx.theme.fonts.size_px;
    let sl = ex.view_layout(ex.layout(&ctx).view, &ctx);
    let r = reprisekit::controls::shellview::rename_rect(&ex.sv, &sl, i, &ctx.text, px)
        .expect("the rename box is up");
    let at = (r.x + 1, r.y + r.height / 2);
    assert!(
        cell(&ex, &ctx, i).contains(at.0, at.1),
        "the box sits over the folder"
    );
    press(&mut ex, &mut ctx, at, crate::tabs::BTN_MIDDLE);
    assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
    assert_eq!(ex.tabs.strip.labels.len(), 1, "no tab opened behind");
    let pasted = repriseapp::Event::PastedPrimary("X".into());
    ex.event(repriseapp::MAIN, pasted, &mut ctx);
    assert_eq!(ex.sv.edit.as_ref().map(|(_, e)| e.text()), Some("XBox"));
}

#[test]
fn a_middle_click_in_the_search_field_pastes_at_the_press_in_the_toolbar_and_the_nav_row() {
    for shell in [false, true] {
        let mut ctx = test_ctx();
        if shell {
            let (i, g) = (reprisekit::interface::Interface::Glass, Default::default());
            ctx.theme = reprisekit::interfaces::theme_with(i, Default::default(), false, &g);
            ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
        }
        let (_dir, mut ex) = explorer(&mut ctx);
        ex.navrow.search.edit.paste("mouse", &[]);
        let f = match ex.shell_layout(&ctx) {
            Some(sl) => sl.navrow().search,
            None => crate::window::search_field(&ex, &ctx).expect("the toolbar's search field"),
        };
        assert_eq!(ex.shell_layout(&ctx).is_some(), shell);
        press(
            &mut ex,
            &mut ctx,
            (f.x + 1, f.y + f.height / 2),
            crate::tabs::BTN_MIDDLE,
        );
        assert_eq!(ex.focus, crate::Focus::Search, "shell {shell}");
        assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
        let pasted = repriseapp::Event::PastedPrimary("x".into());
        ex.event(repriseapp::MAIN, pasted, &mut ctx);
        assert_eq!(ex.navrow.search.text(), "xmouse", "shell {shell}");
    }
}

#[test]
fn a_paste_asked_in_a_rename_box_since_closed_reaches_neither_the_next_box_nor_the_address() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let place = ex.address.text().to_string();
    ex.sv.selection.set_only(Some(index_of(&ex, "a.txt")));
    ex.key(f2(), &mut ctx);
    assert!(ex.key(ctrl_v(), &mut ctx).paste);
    ex.commit_rename(&mut ctx);
    ex.key(f2(), &mut ctx);

    ex.event(
        repriseapp::MAIN,
        repriseapp::Event::Pasted("XPASTE".into()),
        &mut ctx,
    );
    let (_, ed) = ex.sv.edit.clone().expect("the second box is up");
    assert_eq!(ed.text(), "a.txt");
    assert_eq!(ex.address.text(), place);
}

#[test]
fn a_paste_asked_in_the_address_field_is_dropped_once_escape_puts_the_place_back() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let place = ex.address.text().to_string();
    ex.focus = crate::Focus::Address;
    assert!(ex.key(ctrl_v(), &mut ctx).paste);
    ex.key(bare(reprisekit::textedit::keysym::ESCAPE), &mut ctx);
    ex.focus = crate::Focus::Address;

    ex.event(
        repriseapp::MAIN,
        repriseapp::Event::Pasted("XPASTE".into()),
        &mut ctx,
    );
    assert_eq!(ex.address.text(), place);
}

#[test]
fn a_move_onto_the_files_own_folder_before_their_facts_answer_moves_nothing() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let a = dir.path().join("a.txt");
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let bg = background(&ex, &ctx);
    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    ex.drag_files(vec![a.clone()], &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);
    ex.drag_drop(
        bg,
        Dropped::Uris(vec![Uri::File(a.clone())]),
        DragAction::Move,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    drop(closed);
    ex.held = None;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ex.busy() && ex.dialog().is_none() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
        ex.poll_put(&mut ctx);
    }
    assert!(ex.dialog().is_none(), "no box comes up");
    assert!(!ex.busy(), "nothing is put");
    assert!(a.is_file(), "a.txt stays where it was");
}

#[test]
fn a_folder_on_the_files_disk_moves_while_another_folders_facts_are_out() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir_in(dir.path()).expect("a temp dir");
    let far = other.path().join("far.txt");
    std::fs::write(&far, "x").expect("write");
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    let bg = background(&ex, &ctx);
    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    ex.drag_files(vec![far.clone()], &ctx);
    assert_eq!(ex.facts(std::slice::from_ref(&far), dir.path(), &ctx), None);

    ex.held = None;
    let into_crate = centre(&ex, &ctx, index_of(&ex, "Crate"));
    let r = ex.drag_over(into_crate.0, into_crate.1, &ctx);
    let a = r.drag_accept.flatten().expect("Crate takes it");
    assert_eq!(a.preferred, Some(DragAction::Move), "a move inside a drive");

    ex.held = Some(gate.clone());
    let into_box = centre(&ex, &ctx, index_of(&ex, "Box"));
    let r = ex.drag_over(into_box.0, into_box.1, &ctx);
    let a = r.drag_accept.flatten().expect("Box takes it");
    assert_eq!(a.preferred, Some(DragAction::Copy), "Box's read is out");
    ex.held = None;
    let third = other.path().to_path_buf();
    assert_eq!(
        ex.facts(std::slice::from_ref(&far), &third, &ctx),
        None,
        "no third read starts while two are out"
    );

    drop(closed);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let r = ex.drag_over(into_box.0, into_box.1, &ctx);
        if r.drag_accept.flatten().and_then(|a| a.preferred) == Some(DragAction::Move) {
            break;
        }
        assert!(
            std::time::Instant::now() < end,
            "Box moves once its read lands"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A List or Details drag carries the icon its row shows: 16 px at 100%, 32 px at 200%.
#[test]
fn a_rows_drag_image_wears_the_grown_icon_at_200_percent() {
    const RED: u32 = 0xffff_0000;
    const BLUE: u32 = 0xff00_00ff;
    // The image is faded: a pixel is the icon's when only its channel is lit.
    let only = |argb: u32, shift: u32| {
        let rgb = argb & 0xff_ffff;
        rgb != 0 && rgb & !(0xff << shift) == 0
    };
    for (pct, side, ink, other) in [(100, 16, 16, 0), (200, 32, 0, 16)] {
        for mode in [Mode::List, Mode::Details] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::theme::Theme::default().with_text_size(pct);
            ctx.size = (1600, 900);
            let (_dir, mut ex) = explorer(&mut ctx);
            ex.sv.mode = mode;
            let square = |n: u32, argb: u32| {
                std::rc::Rc::new(Canvas::from_pixels(n, n, vec![argb; (n * n) as usize]))
            };
            for e in &mut ex.sv.entries {
                e.icon = Some(square(16, RED));
                e.icon32 = Some(square(32, BLUE));
            }
            select(&mut ex, &["Box"]);
            let at = centre(&ex, &ctx, index_of(&ex, "Box"));
            press(&mut ex, &mut ctx, at, BTN_LEFT);
            let (img, _) = ex.drag_image(&mut ctx, 1).expect("an image");
            let (w, h) = (img.width as i32, img.height as i32);
            let px: Vec<(i32, i32, u32)> = (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .map(|(x, y)| (x, y, img.get(x, y)))
                .collect();
            let lit: Vec<(i32, i32)> = (px.iter())
                .filter(|p| only(p.2, ink))
                .map(|p| (p.0, p.1))
                .collect();
            let xs = lit.iter().map(|p| p.0);
            let ys = lit.iter().map(|p| p.1);
            let size = (
                xs.clone().max().unwrap_or(-1) - xs.min().unwrap_or(0) + 1,
                ys.clone().max().unwrap_or(-1) - ys.min().unwrap_or(0) + 1,
            );
            assert_eq!(size, (side, side), "{mode:?} at {pct}%: the icon's size");
            assert!(
                !px.iter().any(|p| only(p.2, other)),
                "{mode:?} at {pct}%: only the {side} px icon"
            );
        }
    }
}

/// At 125% to 175% a List or Details drag at scale 2 decodes an icon file at the grown icon
/// column (20, 25 and 28 px), the size its row wears.
#[test]
fn a_rows_dragged_icon_file_is_decoded_at_the_grown_column() {
    const BLUE: u32 = 0xff00_00ff;
    let pics = tempfile::tempdir().expect("a temp dir");
    let pic = pics.path().join("blue.png");
    let mut c = Canvas::new(96, 96);
    c.pixels.fill(BLUE);
    std::fs::write(&pic, reprisekit::raster::to_png(&c)).expect("png");
    for (pct, side) in [(125, 20), (150, 25), (175, 28)] {
        for mode in [Mode::List, Mode::Details] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::theme::Theme::default().with_text_size(pct);
            ctx.size = (1600, 900);
            let dir = tempfile::tempdir().expect("a temp dir");
            let folder = dir.path().join("Pic");
            std::fs::create_dir(&folder).expect("mkdir");
            let entry = format!("[Desktop Entry]\nIcon={}\n", pic.display());
            std::fs::write(folder.join(".directory"), entry).expect("write");
            let mut ex =
                crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
            ex.sv.mode = mode;
            let at = centre(&ex, &ctx, index_of(&ex, "Pic"));
            press(&mut ex, &mut ctx, at, BTN_LEFT);
            motion(&mut ex, &mut ctx, (at.0 + THRESHOLD + 1, at.1));
            ex.drag_image(&mut ctx, 2).expect("an image at scale 2");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !ex.wake(&mut ctx).redraw_drag {
                assert!(
                    std::time::Instant::now() < deadline,
                    "{mode:?} at {pct}%: the decode asks for the image again"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let (img, _) = ex.drag_image(&mut ctx, 2).expect("an image at scale 2");
            let dw = img.device_size().0 as i32;
            // The image is faded: a pixel is the icon's when only its blue channel is lit.
            let lit: Vec<(i32, i32)> = (img.pixels.iter().enumerate())
                .filter(|(_, p)| *p & 0xff_ffff != 0 && *p & 0xff_ff00 == 0)
                .map(|(i, _)| (i as i32 % dw, i as i32 / dw))
                .collect();
            let xs = lit.iter().map(|p| p.0);
            let ys = lit.iter().map(|p| p.1);
            let size = (
                xs.clone().max().unwrap_or(-1) - xs.min().unwrap_or(0) + 1,
                ys.clone().max().unwrap_or(-1) - ys.min().unwrap_or(0) + 1,
            );
            assert_eq!(
                size,
                (2 * side, 2 * side),
                "{mode:?} at {pct}%: the icon's device size"
            );
        }
    }
}

#[test]
fn single_click_opens_on_a_release_without_a_drag() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.folders.single_click = true;
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    assert_eq!(selected(&ex), ["Box"], "the press selects");
    let r = motion(&mut ex, &mut ctx, (at.0 + THRESHOLD + 1, at.1));
    assert!(r.start_drag.is_some());
    ex.drag_ended();
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    assert_eq!(
        ex.place,
        Place::Folder(dir.path().to_path_buf()),
        "a drag opens nothing"
    );

    press_with(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());
    release(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());
    assert_eq!(
        ex.place,
        Place::Folder(dir.path().to_path_buf()),
        "Ctrl only selects"
    );

    press(&mut ex, &mut ctx, at, BTN_LEFT);
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    assert_eq!(ex.place, Place::Folder(dir.path().join("Box")));
}

/// A point in entry `i`'s cell beside its icon.
fn beside(ex: &Explorer, ctx: &Ctx, i: usize) -> (i32, i32) {
    let c = cell(ex, ctx, i);
    (c.x + 4, c.y + 10)
}

#[test]
fn a_press_beside_an_icon_draws_a_selection_box_and_opens_the_folders_menu() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    let at = beside(&ex, &ctx, index_of(&ex, "Crate"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    let r = motion(
        &mut ex,
        &mut ctx,
        (at.0 + THRESHOLD + 1, at.1 + THRESHOLD + 1),
    );
    assert!(r.start_drag.is_none() && ex.drag.is_none());
    assert!(ex.sv.marquee.is_some());
    assert_eq!(selected(&ex), [""; 0], "it touches no icon yet");
    let over = centre(&ex, &ctx, index_of(&ex, "Crate"));
    motion(&mut ex, &mut ctx, over);
    assert_eq!(selected(&ex), ["Crate"]);
    release(&mut ex, &mut ctx, over, BTN_LEFT, SeatMods::default());

    press(&mut ex, &mut ctx, at, BTN_RIGHT);
    assert!(ex.popup.is_some(), "the folder's menu opens on the press");
    assert_eq!(selected(&ex), [""; 0]);
}

#[test]
fn a_drop_beside_a_folders_icon_goes_into_the_folder() {
    let mut ctx = test_ctx();
    let (_dir, ex) = explorer(&mut ctx);
    let folder = index_of(&ex, "Box");
    let (x, y) = beside(&ex, &ctx, folder);
    let paths = [PathBuf::from("/elsewhere/far.txt")];
    assert_eq!(
        ex.drag_target(x, y, &paths, &ctx),
        Some(Target::ViewEntry(folder))
    );
}

/// Lists `name`, a new folder that sorts above the ones shown.
fn land_above(ex: &mut Explorer, ctx: &mut Ctx, dir: &tempfile::TempDir, name: &str) {
    std::fs::create_dir(dir.path().join(name)).expect("mkdir");
    ex.refresh(ctx);
    assert_eq!(index_of(ex, name), 0);
}

#[test]
fn a_second_press_on_another_item_at_the_same_row_opens_nothing() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let here = Place::Folder(dir.path().to_path_buf());
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    land_above(&mut ex, &mut ctx, &dir, "Able");

    press(&mut ex, &mut ctx, at, BTN_LEFT);
    assert_eq!(ex.place, here, "the first press was on Box");
    assert_eq!(selected(&ex), ["Able"]);
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    assert_eq!(ex.place, Place::Folder(dir.path().join("Able")));
}

#[test]
fn a_single_click_opens_the_item_pressed_after_the_rows_move() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.folders.single_click = true;
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    land_above(&mut ex, &mut ctx, &dir, "Able");
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    assert_eq!(ex.place, Place::Folder(dir.path().join("Box")));
}

#[test]
fn a_single_click_on_an_item_gone_by_the_release_opens_nothing() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.folders.single_click = true;
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    std::fs::remove_dir(dir.path().join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    assert_eq!(ex.place, Place::Folder(dir.path().to_path_buf()));
}

#[test]
fn a_held_back_click_picks_the_item_pressed_after_the_rows_move() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["Box", "Crate"]);
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    land_above(&mut ex, &mut ctx, &dir, "Able");
    release(&mut ex, &mut ctx, at, BTN_LEFT, SeatMods::default());
    assert_eq!(selected(&ex), ["Box"]);

    select(&mut ex, &["Box", "Crate"]);
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press_with(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());
    std::fs::remove_dir(dir.path().join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    release(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());
    assert_eq!(selected(&ex), ["Crate"], "Box is gone, and so is its click");
}

#[test]
fn a_right_click_opens_the_menu_of_the_item_pressed_after_the_rows_move() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_RIGHT);
    land_above(&mut ex, &mut ctx, &dir, "Able");
    release(&mut ex, &mut ctx, at, BTN_RIGHT, SeatMods::default());
    assert!(ex.popup.is_some());
    assert_eq!(selected(&ex), ["Box"]);

    ex.popup = None;
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_RIGHT);
    std::fs::remove_dir(dir.path().join("Box")).expect("rmdir");
    ex.refresh(&mut ctx);
    release(&mut ex, &mut ctx, at, BTN_RIGHT, SeatMods::default());
    assert!(ex.popup.is_none(), "Box is gone");
}

#[test]
fn a_ctrl_marquee_keeps_the_items_the_press_found_after_the_rows_move() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    select(&mut ex, &["Box"]);
    let at = background(&ex, &ctx);
    press_with(&mut ex, &mut ctx, at, BTN_LEFT, ctrl());
    motion(&mut ex, &mut ctx, (at.0 - 10, at.1 - 10));
    assert_eq!(selected(&ex), ["Box"]);
    land_above(&mut ex, &mut ctx, &dir, "Able");
    motion(&mut ex, &mut ctx, (at.0 - 12, at.1 - 12));
    assert_eq!(selected(&ex), ["Box"]);
}

#[test]
fn a_drag_shows_the_item_pressed_after_the_rows_move() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let at = centre(&ex, &ctx, index_of(&ex, "Box"));
    press(&mut ex, &mut ctx, at, BTN_LEFT);
    land_above(&mut ex, &mut ctx, &dir, "Able");
    for name in ["Acorn", "Dune"] {
        std::fs::create_dir(dir.path().join(name)).expect("mkdir");
    }
    ex.refresh(&mut ctx);
    let rows = |ex: &Explorer| ex.drag.as_ref().expect("armed").items.clone();
    assert_eq!((rows(&ex), index_of(&ex, "Box")), (vec![2], 2));
    ex.sv.sort = Some((0, false));
    ex.resort();
    assert_eq!((rows(&ex), index_of(&ex, "Box")), (vec![3], 3), "sorted");
    let r = motion(&mut ex, &mut ctx, (at.0 + THRESHOLD + 1, at.1));
    let drag = r.start_drag.expect("started");
    assert_eq!(drag.paths, [dir.path().join("Box")]);
}

#[test]
fn a_folder_opens_in_a_window_of_its_own_under_new_window() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.folders.new_window = true;
    ex.sv.selection.set_only(Some(index_of(&ex, "Box")));
    let r = ex.open_selected(&mut ctx);
    let argv: Vec<std::ffi::OsString> =
        vec!["reprise-explorer".into(), dir.path().join("Box").into()];
    assert_eq!(r.spawn, [argv]);
    assert_eq!(
        ex.place,
        Place::Folder(dir.path().to_path_buf()),
        "this window stays"
    );
}

/// The data of a drop that comes after the window opened another folder goes where the drop
/// landed.
#[test]
fn a_slow_drop_lands_in_the_folder_under_the_drop() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let far = other.path().join("far.txt");
    std::fs::write(&far, "x").expect("write");
    let bg = background(&ex, &ctx);
    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    ex.drag_files(vec![far.clone()], &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(0), &ctx);

    ex.go(Place::Folder(dir.path().join("Box")), &mut ctx);
    assert_eq!(ex.drop_dir(), Some(dir.path().join("Box")));
    ex.drag_drop(
        bg,
        Dropped::Files(vec![far]),
        DragAction::Copy,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(
        dir.path().join("far.txt").is_file(),
        "the copy is in the folder dropped on"
    );
    assert!(
        !dir.path().join("Box/far.txt").exists(),
        "Box, opened since, has none"
    );
}

/// A drop on a folder's icon goes into that folder when the listing moved before its data came.
#[test]
fn a_slow_drop_on_a_folder_follows_it_through_a_relist() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let far = other.path().join("far.txt");
    std::fs::write(&far, "x").expect("write");
    let on_box = centre(&ex, &ctx, index_of(&ex, "Box"));
    ex.drag_enter(on_box.0, on_box.1, FILES, false, &ctx);
    ex.drag_files(vec![far.clone()], &ctx);
    ex.drag_landed(on_box.0, on_box.1, DropId(0), &ctx);

    std::fs::create_dir(dir.path().join("Aardvark")).expect("mkdir");
    ex.refresh(&mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.items.iter().any(|it| it.name == "Aardvark")
    });
    ex.draw_list_icons(&mut ctx);
    assert_eq!(
        centre(&ex, &ctx, index_of(&ex, "Aardvark")),
        on_box,
        "Aardvark sits where Box was"
    );
    ex.drag_drop(
        on_box,
        Dropped::Files(vec![far]),
        DragAction::Copy,
        Actions::ALL,
        DropId(0),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(
        dir.path().join("Box/far.txt").is_file(),
        "the copy is in Box"
    );
    assert!(
        !dir.path().join("Aardvark/far.txt").exists(),
        "none in Aardvark"
    );
}

/// Drops whose data is still on its way each go where they landed, whatever other drags pass
/// over the window or land in the meantime.
#[test]
fn overlapping_slow_drops_each_land_where_they_were_dropped() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let (one, two) = (other.path().join("one.txt"), other.path().join("two.txt"));
    std::fs::write(&one, "1").expect("write");
    std::fs::write(&two, "2").expect("write");
    let on_box = centre(&ex, &ctx, index_of(&ex, "Box"));
    let bg = background(&ex, &ctx);
    ex.drag_enter(on_box.0, on_box.1, FILES, false, &ctx);
    ex.drag_files(vec![one.clone()], &ctx);
    ex.drag_landed(on_box.0, on_box.1, DropId(1), &ctx);

    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    ex.drag_gone(None, &mut ctx);
    ex.drag_gone(Some(DropId(9)), &mut ctx);
    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    ex.drag_files(vec![two.clone()], &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(2), &ctx);

    let band = ex.layout(&ctx).address.expect("the address bar shows");
    let field = (band.x + band.width / 2, band.y + band.height / 2);
    ex.drag_enter(field.0, field.1, FILES, false, &ctx);
    assert!(
        ex.address.combo.drop_x.is_some(),
        "a third drag rests on the address field"
    );
    let typed = ex.address.text().to_string();
    for (file, drop, at) in [(one, DropId(1), on_box), (two, DropId(2), bg)] {
        let data = Dropped::Files(vec![file]);
        ex.drag_drop(at, data, DragAction::Copy, Actions::ALL, drop, &mut ctx);
        ex.finish_puts(&mut ctx);
    }
    assert_eq!(ex.address.text(), typed, "the address field took no paths");
    assert!(
        ex.address.combo.drop_x.is_some() && ex.incoming.is_some(),
        "the third drag still rests on the address field"
    );
    assert!(dir.path().join("Box/one.txt").is_file(), "one is in Box");
    assert!(dir.path().join("two.txt").is_file(), "two is in the folder");
    assert!(!dir.path().join("one.txt").exists(), "one is only in Box");
    assert!(
        !dir.path().join("Box/two.txt").exists(),
        "two is not in Box"
    );
    assert!(ex.landed.is_empty(), "both drops are done");
}

/// A drop whose data does not come is forgotten, and a late copy of it is refused.
#[test]
fn a_drop_whose_data_failed_is_forgotten() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    let far = other.path().join("far.txt");
    std::fs::write(&far, "x").expect("write");
    let bg = background(&ex, &ctx);
    ex.drag_enter(bg.0, bg.1, FILES, false, &ctx);
    ex.drag_files(vec![far.clone()], &ctx);
    ex.drag_landed(bg.0, bg.1, DropId(3), &ctx);
    ex.drag_gone(Some(DropId(3)), &mut ctx);
    assert!(ex.landed.is_empty());
    assert!(ex.dialog().is_some(), "a box says the drop brought nothing");
    ex.dismiss_up(&mut ctx);

    let data = Dropped::Files(vec![far]);
    ex.drag_drop(
        bg,
        data,
        DragAction::Copy,
        Actions::ALL,
        DropId(3),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(!dir.path().join("far.txt").exists(), "nothing was copied");
}

/// `pack.tar.gz` holding `a.txt`, open as a compressed folder in Icons view, with the point
/// at the middle of its one entry.
fn archive_view(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer, (i32, i32)) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(dir.path().join("src")).expect("mkdir");
    std::fs::write(dir.path().join("src/a.txt"), "inside").expect("write");
    let made = std::process::Command::new("bsdtar")
        .current_dir(dir.path().join("src"))
        .args(["-czf", "../pack.tar.gz", "a.txt"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let tar = dir.path().join("pack.tar.gz");
    let mut ex = crate::tests::test_explorer(Place::Archive(tar, PathBuf::new()), ctx);
    ex.sv.mode = Mode::Icons;
    ex.draw_list_icons(ctx);
    let at = centre(&ex, ctx, index_of(&ex, "a.txt"));
    (dir, ex, at)
}

/// A pipe for a drop's request: what it reads, and the end the drag writes.
fn drop_pipe() -> (std::io::PipeReader, std::os::fd::OwnedFd) {
    let (r, w) = std::io::pipe().expect("a pipe");
    (r, w.into())
}

fn read_all(mut r: std::io::PipeReader) -> String {
    use std::io::Read;
    let mut got = String::new();
    r.read_to_string(&mut got).expect("read");
    got
}

/// Starts a drag of the one entry of [`archive_view`] with a press at `time`: what it offers.
fn drag_out(
    ex: &mut Explorer,
    ctx: &mut Ctx,
    at: (i32, i32),
    time: u32,
) -> Box<repriseapp::DragOut> {
    let (x, y) = at;
    let mods = SeatMods::default();
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time,
        mods,
    };
    ex.pointer(press, ctx);
    let r = motion(ex, ctx, (at.0 + THRESHOLD + 1, at.1));
    r.start_drag.expect("the drag started")
}

#[test]
fn a_drag_out_of_a_compressed_folder_copies_out_as_it_starts_and_lets_go_if_nothing_takes_it() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, at) = archive_view(&mut ctx);
    let out = drag_out(&mut ex, &mut ctx, at, 5000);
    let staged = out.staged.expect("its copies come out after it starts");
    let [copy] = &out.paths[..] else {
        panic!("one copy: {:?}", out.paths);
    };
    assert!(copy.starts_with(crate::tests::scratch().join("cache/reprise/archives")));
    assert_eq!(copy.file_name(), Some("a.txt".as_ref()));
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies[0].out == Some(true));
    assert_eq!(std::fs::read_to_string(copy).expect("copied"), "inside");
    staged.end(false);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies.is_empty());
    // Nothing holds its copies: they go on a thread.
    crate::tests::wake_until(&mut ex, &mut ctx, |_| !copy.parent().unwrap().exists());
    assert!(ex.dialog().is_none());
}

#[test]
fn a_drag_out_of_a_compressed_folder_ended_while_copying_stops_and_sends_nothing() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, at) = archive_view(&mut ctx);
    let out = drag_out(&mut ex, &mut ctx, at, 5000);
    let staged = out.staged.expect("staged");
    let (read, fd) = drop_pipe();
    staged.send(fd, b"x".as_slice().into(), true);
    staged.end(false);
    assert_eq!(read_all(read), "", "the target gets nothing");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies.is_empty());
    crate::tests::wake_until(&mut ex, &mut ctx, |_| {
        !out.paths[0].parent().unwrap().exists()
    });
}

#[test]
fn every_read_of_a_drag_out_of_a_compressed_folder_gets_its_copies_once_out_and_a_drop_hands_them_over()
 {
    let mut ctx = test_ctx();
    let (_dir, mut ex, at) = archive_view(&mut ctx);
    let out = drag_out(&mut ex, &mut ctx, at, 5000);
    let staged = out.staged.expect("staged");
    let uri = out.paths[0].to_string_lossy().into_owned();
    // A target that reads the offer as the drag enters it, and again at the drop.
    let (early, fd) = drop_pipe();
    staged.send(fd, uri.as_bytes().into(), true);
    let (late, fd) = drop_pipe();
    staged.send(fd, uri.as_bytes().into(), true);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.drag_copies.iter().all(|d| d.out.is_some())
    });
    assert_eq!(read_all(early), uri, "the early read waited for the copies");
    assert_eq!(read_all(late), uri);
    assert_eq!(
        std::fs::read_to_string(&out.paths[0]).expect("copied"),
        "inside"
    );
    staged.end(true);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies.is_empty());
    assert!(
        out.paths[0].exists(),
        "the drop's copies stay for its target"
    );
    ex.drag_ended();

    // A second drop leaves the first one's copies to the target that took them.
    let next = drag_out(&mut ex, &mut ctx, at, 60_000);
    let staged = next.staged.expect("staged");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies[0].out.is_some());
    staged.end(true);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies.is_empty());
    assert!(out.paths[0].exists() && next.paths[0].exists());
    assert!(ex.dialog().is_none(), "no box: the copies came out");
    drop(ex);
    assert!(out.paths[0].exists(), "closing the window leaves them too");
}

#[test]
fn a_drag_out_of_a_compressed_folder_past_its_most_sends_nothing_and_says_what_to_use() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, at) = archive_view(&mut ctx);
    ex.drag_most = 5;
    let out = drag_out(&mut ex, &mut ctx, at, 5000);
    let staged = out.staged.expect("staged");
    let (read, fd) = drop_pipe();
    staged.send(fd, b"x".as_slice().into(), true);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(
        matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { text, .. })
            if text == "Cannot copy from pack.tar.gz: the items picked take 6 bytes, more than a \
                drag copies out of a compressed folder (5 bytes). Use Copy To Folder... or \
                Extract All... instead."),
        "{:?}",
        ex.dialog().map(|_| ())
    );
    assert_eq!(read_all(read), "", "the target gets nothing");
    assert!(!out.paths[0].exists(), "nothing came out");
    staged.end(false);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies.is_empty());
}

#[test]
fn a_drop_that_took_a_folder_out_of_a_compressed_folder_says_how_many_links_stayed() {
    for taken in [true, false] {
        let mut ctx = test_ctx();
        let (_dir, mut ex, at) = archive_view(&mut ctx);
        let out = drag_out(&mut ex, &mut ctx, at, 5000);
        let staged = out.staged.expect("staged");
        let tar = ex.drag_copies[0].archive.clone();
        ex.drag_copies[0].links_left = reprisefs::archive::links_left(&tar, 3);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies[0].out.is_some());
        assert!(ex.dialog().is_none(), "no box covers the drag");
        staged.end(taken);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies.is_empty());
        let said = match ex.dialog() {
            Some(crate::dialogs::Dialog::Message { text, .. }) => Some(text.to_string()),
            _ => None,
        };
        let three = "3 links among the items were not copied. Extract All brings out everything \
                     that pack.tar.gz holds.";
        assert_eq!(said, taken.then(|| three.to_string()));
    }
}

#[test]
fn closing_during_a_drag_copy_out_keeps_the_program_until_its_target_took_the_copies() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, at) = archive_view(&mut ctx);
    let out = drag_out(&mut ex, &mut ctx, at, 5000);
    let staged = out.staged.expect("staged");
    let uri = out.paths[0].to_string_lossy().into_owned();
    let (read, fd) = drop_pipe();
    staged.send(fd, uri.as_bytes().into(), true);
    assert!(!ex.close(&mut ctx).quit, "the copy is still coming out");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies[0].out.is_some());
    assert_eq!(read_all(read), uri, "the drop's read got the copies");
    assert!(!ex.wake(&mut ctx).quit, "the drag has not ended");
    staged.end(true);
    assert!(
        ex.wake(&mut ctx).quit,
        "the drag ended, nothing holds the window"
    );
    assert_eq!(
        std::fs::read_to_string(&out.paths[0]).expect("copied"),
        "inside"
    );
}

#[test]
fn a_closed_window_waits_a_bounded_time_for_a_drag_that_never_ends_and_hands_its_copies_over() {
    let mut ctx = test_ctx();
    let (_dir, mut ex, at) = archive_view(&mut ctx);
    let out = drag_out(&mut ex, &mut ctx, at, 5000);
    let staged = out.staged.expect("staged");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.drag_copies[0].out == Some(true));
    assert!(!ex.close(&mut ctx).quit, "the drag has not ended");
    assert!(!ex.wake(&mut ctx).quit, "within the hold");
    ex.drag_copies[0].came_out = Instant::now().checked_sub(DRAG_HOLD);
    assert!(ex.wake(&mut ctx).quit, "past the hold, the window goes");
    assert_eq!(staged.ended(), None);
    drop(ex);
    assert_eq!(
        std::fs::read_to_string(&out.paths[0]).expect("its copies stay for the target"),
        "inside"
    );
}

/// The middle of the Folders tree's row for `place`, scrolled into view, and the row.
fn tree_point(ex: &mut Explorer, ctx: &Ctx, place: &Place) -> ((i32, i32), usize) {
    let path = ex.tree_path_of(place).expect("the place's node");
    let rows = ex.tree.visible();
    let i = rows.iter().position(|r| r.path == path).expect("its row");
    ex.tree.top = i.saturating_sub(1);
    let frame = ex.layout(ctx).tree.expect("the Folders pane");
    let px = ctx.theme.fonts.size_px;
    let tl = treeview::layout(&ex.tree, &ctx.text, px, frame, &ctx.theme.controls());
    let y = tl.body.y + (i - ex.tree.top) as i32 * tl.row_h + tl.row_h / 2;
    let x = (tl.body.x..tl.body.right())
        .find(|&x| ex.tree.hit(&tl, x, y) == treeview::Hit::Row(i))
        .expect("the row's icon");
    ((x + 2, y), i)
}

/// A drag resting on a collapsed Folders node expands it once it has rested as long as a closed
/// tab waits to open; a drag moving on before then expands nothing.
#[test]
fn a_drag_resting_on_a_collapsed_folders_node_expands_it() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    std::fs::create_dir(dir.path().join("Box/inner")).expect("mkdir");
    // The temp dir's name starts with a dot.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let boxed = Place::Folder(dir.path().join("Box"));
    let (at, _) = tree_point(&mut ex, &ctx, &boxed);
    let node = ex.tree_path_of(&boxed).expect("Box's node");
    let expanded = |ex: &Explorer| ex.tree.node(&node).expect("Box's node").expanded;
    assert!(!expanded(&ex), "Box starts collapsed");

    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let (_, since) = ex.drop_node.clone().expect("resting on Box");
    ex.drag_leave();
    ex.drop_node_tick(since + TAB_OPENS_AFTER, &mut ctx);
    assert!(!expanded(&ex), "a drag that left expands nothing");

    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let (_, since) = ex.drop_node.clone().expect("resting on Box");
    ex.tree.node_mut(&node).expect("Box's node").expanded = true;
    ex.drop_node_tick(since + TAB_OPENS_AFTER, &mut ctx);
    assert!(
        expanded(&ex),
        "a node opened while the drag rested stays open"
    );
    ex.tree.node_mut(&node).expect("Box's node").expanded = false;
    ex.drag_leave();

    let r = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    assert!(r.tick, "a collapsed node waits to expand");
    let (_, since) = ex.drop_node.clone().expect("resting on Box");
    let r = ex.drop_node_tick(since + TAB_OPENS_AFTER / 2, &mut ctx);
    assert!(r.tick && !expanded(&ex), "still waiting");
    let r = ex.drop_node_tick(since + TAB_OPENS_AFTER, &mut ctx);
    assert!(expanded(&ex), "Box expanded");
    assert!(r.redraw, "the pane shows Box's folders");
    let (at, _) = tree_point(&mut ex, &ctx, &boxed);
    ex.drag_over(at.0, at.1, &ctx);
    assert!(ex.drop_node.is_none(), "an expanded node waits for nothing");
}

/// The tree's Recycle Bin node lights under a drag of files and takes them as a move; the drop
/// asks Delete's question about them. A browser's link it refuses.
#[test]
fn files_dropped_on_the_trees_recycle_bin_get_deletes_question() {
    use crate::dialogs::Dialog;
    let _guard = reprisebus::mutex::lock(&crate::tests::TRASH_ENV);
    let mut ctx = test_ctx();
    let (dir, mut ex) = explorer(&mut ctx);
    ex.build_tree(&mut ctx);
    let (at, row) = tree_point(&mut ex, &ctx, &Place::RecycleBin);
    let file = dir.path().join("a.txt");

    let link = Offered {
        files: false,
        link: true,
        text: true,
    };
    let r = ex.drag_enter(at.0, at.1, link, false, &ctx);
    assert_eq!(r.drag_accept, Some(None), "a link has no file to delete");
    assert_eq!(ex.tree.drop_hilight, None);
    ex.drag_leave();

    let r = ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let accept = r.drag_accept.flatten().expect("the bin takes files");
    let move_only = Actions {
        copy: false,
        move_: true,
        ask: false,
    };
    assert_eq!(accept.actions, move_only);
    assert_eq!(accept.preferred, Some(DragAction::Move));
    assert_eq!(ex.tree.drop_hilight, Some(row), "the bin's node is lit");

    drop_at(&mut ex, &mut ctx, at, vec![file.clone()], DragAction::Move);
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => assert_eq!(c.paths, vec![file.clone()]),
        other => panic!("no confirm box: {:?}", other.is_some()),
    }
    assert!(file.exists(), "nothing goes before the answer");
}

/// The bin's own items dragged back onto its node in the tree are refused: the node stays dark
/// and the drop asks nothing.
#[test]
fn bin_items_dropped_on_the_trees_recycle_bin_are_refused() {
    let _guard = reprisebus::mutex::lock(&crate::tests::TRASH_ENV);
    let mut ctx = test_ctx();
    let (_dir, mut ex) = explorer(&mut ctx);
    ex.build_tree(&mut ctx);
    let (at, _) = tree_point(&mut ex, &ctx, &Place::RecycleBin);
    let bin = reprisefs::trash::Bins::system().expect("a bin").home;
    let entry = bin.join("files/a.txt");

    ex.drag_enter(at.0, at.1, FILES, false, &ctx);
    let r = ex.drag_files(vec![entry.clone()], &ctx);
    assert_eq!(r.drag_accept, Some(None), "the bin takes none of its own");
    assert_eq!(ex.tree.drop_hilight, None);

    drop_at(&mut ex, &mut ctx, at, vec![entry], DragAction::Move);
    assert!(ex.dialog().is_none(), "no delete question");
}
