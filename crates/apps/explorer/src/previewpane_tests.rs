use super::*;
use crate::commands::{Command, LayoutPart};
use crate::place::Place;
use crate::tests::{glass, test_explorer, wake_until, window_at};
use reprisekit::controls::commandbar::Hit;
use reprisekit::interface::Interface;
use std::sync::Arc;

/// A folder holding a text file, a binary file and a subfolder, its window with the pane shown.
fn shown(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("notes.txt"), "first line\nsecond line\n").expect("write");
    std::fs::write(dir.path().join("other.txt"), "other file\n").expect("write");
    std::fs::write(dir.path().join("blob.bin"), [0u8, 1, 2, 0, 0xFF]).expect("write");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.run(Command::ToggleLayout(LayoutPart::PreviewPane), ctx);
    (dir, ex)
}

fn pick(ex: &mut Explorer, names: &[&str], ctx: &mut Ctx) {
    ex.sv.selection.set.clear();
    for n in names {
        let i = (ex.items.iter()).position(|it| it.name == *n).expect("listed");
        ex.sv.selection.set.insert(i);
    }
    ex.refresh_chrome(ctx);
}

fn note(ex: &Explorer) -> Option<String> {
    match ex.pane.as_ref()?.qv.body() {
        Body::Note(t) => Some(t.clone()),
        _ => None,
    }
}

fn text(ex: &Explorer) -> Option<String> {
    match ex.pane.as_ref()?.qv.body() {
        Body::Text(e) => Some(e.text()),
        _ => None,
    }
}

#[test]
fn the_pane_names_nothing_picked_a_folder_and_several_items() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("Select a file to preview."));
    pick(&mut ex, &["sub"], &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("No preview available."));
    pick(&mut ex, &["notes.txt", "other.txt"], &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("No preview available."));
    assert!(!ex.pane.as_ref().unwrap().reads.busy(), "nothing to read");
}

#[test]
fn a_text_file_lands_off_the_loop_and_a_binary_one_has_no_preview() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some(""), "blank while the read is out");
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(text(&ex).as_deref(), Some("first line\nsecond line\n"));
    pick(&mut ex, &["blob.bin"], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| note(ex).is_some_and(|t| !t.is_empty()));
    assert_eq!(note(&ex).as_deref(), Some("No preview available."));
}

#[test]
fn a_drag_over_the_panes_text_offers_it_as_the_primary_selection() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    let frame = (ex.shell_layout(&ctx).and_then(|sl| sl.preview)).expect("pane");
    let (_, body) = split(frame);
    let p = ex.pane.as_ref().expect("pane");
    let inner = (p.qv.text_layout(&p.mono, &p.metrics, body)).expect("text").inner;
    let y = inner.y + 1 + p.metrics.line_h / 2;
    let (from, to) = (inner.x + 1, inner.right() - 2);
    let mods = Default::default();
    let (button, time) = (repriseapp::BTN_LEFT, 0);
    repriseapp::keys::take_clipboard_for_tests();
    let x = from;
    ex.pointer(repriseapp::PointerInput::Press { x, y, button, time, mods }, &mut ctx);
    ex.pointer(repriseapp::PointerInput::Motion { x: to, y }, &mut ctx);
    let x = to;
    ex.pointer(repriseapp::PointerInput::Release { x, y, button, mods }, &mut ctx);
    assert_eq!(
        repriseapp::keys::take_clipboard_for_tests().copy_primary.as_deref(),
        Some("first line"),
        "the first row, picked across"
    );
}

#[test]
fn a_selection_change_while_a_read_is_out_waits_for_it_and_reads_only_the_latest() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    let (pane, gate) = gated(&ctx);
    let closed = gate.write().expect("lock");
    ex.pane = Some(pane);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    for name in ["blob.bin", "notes.txt", "blob.bin", "other.txt"] {
        pick(&mut ex, &[name], &mut ctx);
    }
    let started = |ex: &Explorer| ex.pane.as_ref().map_or(0, |p| p.reads.started);
    assert_eq!(started(&ex), 1, "one read out while it blocks");
    assert_eq!(note(&ex).as_deref(), Some(""), "blank for the file wanted");
    drop(closed);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(text(&ex).as_deref(), Some("other file\n"), "the latest, not the first");
    assert_eq!(started(&ex), 2, "the first, then only the latest");
}

#[test]
fn a_file_gone_from_the_listing_clears_the_preview() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    let i = ex.sv.selection.single().expect("one picked");
    ex.items.truncate(i);
    ex.refresh_chrome(&mut ctx);
    assert_eq!(note(&ex).as_deref(), Some("No preview available."));
}

#[test]
fn the_window_keeps_the_view_200_wide_taking_the_preview_panes_width_first() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    ctx.size = (600, 573);
    let sl = ex.shell_layout(&ctx).expect("shell");
    let view = sl.common.view.width - 2 * reprisekit::classic::widgets::FIELD_PAD;
    assert_eq!(view, 200, "the view keeps its least width");
    assert_eq!(sl.preview.map(|r| r.width), Some(600 - 159 - 200));
    ctx.size = (300, 573);
    assert_eq!(ex.shell_layout(&ctx).and_then(|sl| sl.preview), None, "no room for it");
    let min = ex.min_size(repriseapp::MAIN).expect("a least size").0;
    assert!(min >= 159 + 200 + 101, "{min}: room for both panes and the view");
    ex.settings.preview_pane = false;
    assert!(ex.min_size(repriseapp::MAIN).expect("a least size").0 < min);
}

#[test]
fn the_command_bar_toggle_shows_the_pane_right_of_the_view_and_the_setting_keeps_it() {
    let mut ctx = glass(false);
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.refresh_chrome(&mut ctx);
    let sl = ex.shell_layout(&ctx).expect("shell");
    assert_eq!(sl.preview, None, "hidden at first");
    let wide = sl.common.view.width;
    ex.command_bar_press(Hit::PreviewPane, sl.command, false, &mut ctx);
    assert!(ex.settings.preview_pane && ex.settings_dirty);
    assert!(ex.cmdbar.pane_shown, "the toggle is drawn checked");
    let sl = ex.shell_layout(&ctx).expect("shell");
    let pane = sl.preview.expect("the pane shows");
    assert_eq!((pane.right(), pane.width), (792, 261), "260 and the divider");
    assert_eq!(sl.common.view.width, wide - 261);
    ex.command_bar_press(Hit::PreviewPane, sl.command, false, &mut ctx);
    assert!(ex.pane.is_none(), "hidden, its read goes too");
}

#[test]
fn the_divider_drags_clamps_and_keeps_its_width() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    let pane = ex.shell_layout(&ctx).and_then(|sl| sl.preview).expect("pane");
    let y = pane.y + 40;
    let press = |x| repriseapp::PointerInput::Press {
        x,
        y,
        button: repriseapp::BTN_LEFT,
        time: 0,
        mods: Default::default(),
    };
    let release = |x| repriseapp::PointerInput::Release {
        x,
        y,
        button: repriseapp::BTN_LEFT,
        mods: Default::default(),
    };
    ex.settings_dirty = false;
    ex.pointer(press(pane.x + 2), &mut ctx);
    ex.pointer(repriseapp::PointerInput::Motion { x: pane.x - 98, y }, &mut ctx);
    ex.pointer(release(pane.x - 98), &mut ctx);
    assert_eq!(ex.settings.preview_width, 360);
    assert!(ex.settings_dirty, "kept in the state file");
    ex.pointer(press(792 - 361), &mut ctx);
    ex.pointer(repriseapp::PointerInput::Motion { x: 790, y }, &mut ctx);
    ex.pointer(release(790), &mut ctx);
    assert_eq!(ex.settings.preview_width, PANE_MIN_W);
    ex.pointer(press(792 - PANE_MIN_W - 1), &mut ctx);
    ex.pointer(repriseapp::PointerInput::Motion { x: 0, y }, &mut ctx);
    ex.pointer(release(0), &mut ctx);
    assert_eq!(ex.settings.preview_width, 792 - 159 - 1 - 200, "the view keeps 200 px");
}

#[test]
fn the_pane_pins_light_and_dark_at_scale_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for dark in [false, true] {
        let mut ctx = glass(dark);
        let (_dir, mut ex) = shown(&mut ctx);
        let look = if dark { "dark" } else { "light" };
        for state in ["nothing", "text"] {
            if state == "text" {
                pick(&mut ex, &["notes.txt"], &mut ctx);
                wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
            }
            let r = ex.shell_layout(&ctx).and_then(|sl| sl.preview).expect("pane");
            for s in [1, 2] {
                let mut c = Canvas::with_scale(792, 573, s);
                ctx.at_scale(s, |ctx| crate::window::draw(&ex, &mut c, ctx));
                got.push((format!("{look} {state} @{s}"), fnv_in(&c, r)));
            }
        }
    }
    let path = reprisekit::crate_dir!().join("tests/pins/preview_pane.txt");
    reprisekit::pins::check_file(&path, &got);
}

use reprisekit::pins::fnv_in;

#[test]
fn a_blocked_listing_pool_does_not_block_the_pane() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    let _closed = crate::tests::Held::reads(&mut ex);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(text(&ex).as_deref(), Some("first line\nsecond line\n"));
    ex.held = None;
}

/// A pane whose reads block until the returned lock's write guard drops.
fn gated(ctx: &Ctx) -> (Pane, Arc<std::sync::RwLock<()>>) {
    let gate = Arc::new(std::sync::RwLock::new(()));
    let parts = crate::panereader::Parts::unhurried().held_by(&gate);
    (Pane { reads: Reads::with_parts(parts, ctx.wake.clone()), ..Pane::new(ctx) }, gate)
}

#[test]
fn a_file_picked_behind_a_read_out_waits_blank_until_its_own_lands() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    let (pane, gate) = gated(&ctx);
    let closed = gate.write().expect("lock");
    ex.pane = Some(pane);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    pick(&mut ex, &["other.txt"], &mut ctx);
    assert_eq!(note(&ex).as_deref(), Some(""));
    assert_eq!(ex.pane.as_ref().map(|p| p.reads.started), Some(1), "one read out");
    drop(closed);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(text(&ex).as_deref(), Some("other file\n"), "its own read lands");
}

#[test]
fn a_text_size_switch_draws_the_preview_and_details_panes_afresh() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    ex.follow_scale(1, &mut ctx);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    let mono = |ex: &Explorer| ex.pane.as_ref().map(|p| p.mono_px());
    assert_eq!(mono(&ex), Some(13));
    ctx.theme = ctx.theme.with_text_size(200);
    ex.follow_scale(1, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(mono(&ex), Some(26), "the text box set at the new size");
    assert_eq!(ex.details.facts.title, "notes.txt");
}

#[test]
fn a_switch_into_glass_shows_the_selection_in_the_preview_pane() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    let glass_theme = ctx.theme.clone();
    ctx.theme = reprisekit::interfaces::theme_for(Interface::Classic);
    ex.follow_scale(1, &mut ctx);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    assert!(ex.pane.is_none(), "Classic has no preview pane");
    ctx.theme = glass_theme;
    ex.follow_scale(1, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(ex.details.facts.title, "notes.txt");
}

#[test]
fn a_look_or_text_size_switch_keeps_the_one_read_out() {
    let mut ctx = glass(false);
    let (_dir, mut ex) = shown(&mut ctx);
    ex.follow_scale(1, &mut ctx);
    let (pane, gate) = gated(&ctx);
    let closed = gate.write().expect("lock");
    ex.pane = Some(pane);
    pick(&mut ex, &["notes.txt"], &mut ctx);
    let glass_theme = ctx.theme.clone();
    ctx.theme = ctx.theme.with_text_size(200);
    ex.follow_scale(1, &mut ctx);
    ctx.theme = reprisekit::interfaces::theme_for(Interface::Classic);
    ex.follow_scale(1, &mut ctx);
    ctx.theme = glass_theme.with_text_size(200);
    ex.follow_scale(1, &mut ctx);
    let p = ex.pane.as_ref().expect("the pane");
    assert_eq!((p.reads.started, p.reads.busy()), (1, true), "one read out");
    assert_eq!(p.mono_px(), 26);
    drop(closed);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(text(&ex).as_deref(), Some("first line\nsecond line\n"));
    assert_eq!(ex.pane.as_ref().map(|p| p.reads.started), Some(1));
}

#[test]
fn a_compressed_folders_text_entry_shows_wrapped() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let src = dir.path().join("src");
    std::fs::create_dir_all(src.join("docs")).expect("mkdir");
    let long = "word ".repeat(200);
    std::fs::write(src.join("docs/long.txt"), &long).expect("write");
    let made = std::process::Command::new("bsdtar")
        .current_dir(&src)
        .args(["-a", "-cf", "../pack.zip", "docs"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let zip = dir.path().join("pack.zip");
    let (mut ctx, mut ex) = window_at(glass(false), Place::Archive(zip, "docs".into()));
    ex.run(Command::ToggleLayout(LayoutPart::PreviewPane), &mut ctx);

    pick(&mut ex, &["long.txt"], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some());
    assert_eq!(text(&ex).as_deref(), Some(long.as_str()));
    let frame = (ex.shell_layout(&ctx).and_then(|sl| sl.preview)).expect("pane");
    let p = ex.pane.as_ref().expect("the pane");
    let lay = (p.qv.text_layout(&p.mono, &p.metrics, split(frame).1)).expect("text");
    assert!(lay.total > 1, "the line wraps into {} rows", lay.total);
    assert_eq!(lay.hscroll, None);

    ex.toggle_preview(&mut ctx);
    let window = |ex: &Explorer| match ex.preview.as_ref().expect("up").qv.body() {
        Body::Text(e) => Some(e.text()),
        _ => None,
    };
    wake_until(&mut ex, &mut ctx, |ex| window(ex).is_some());
    assert_eq!(window(&ex), Some(long), "the preview window reads it too");
}

#[test]
fn a_held_arrow_scrolls_the_panes_text_on_until_the_release() {
    let mut ctx = glass(false);
    let (dir, mut ex) = shown(&mut ctx);
    std::fs::write(dir.path().join("notes.txt"), "line\n".repeat(200)).expect("write");
    pick(&mut ex, &["notes.txt"], &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| text(ex).is_some_and(|t| !t.is_empty()));
    let frame = ex.shell_layout(&ctx).and_then(|sl| sl.preview).expect("the pane");
    let p = ex.pane.as_ref().unwrap();
    let lay = p.qv.text_layout(&p.mono, &p.metrics, split(frame).1).expect("text");
    let sb = lay.vscroll.expect("200 lines overflow the pane");
    let down = (sb.x + 5, sb.bottom() - 3);
    let top = |ex: &Explorer| ex.pane.as_ref().unwrap().qv.view.top;
    crate::tests::hold_arrow(ex, repriseapp::MAIN, down, &mut ctx, top);
}
