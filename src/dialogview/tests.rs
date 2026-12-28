use super::browse::Browsing;
use super::{
    blur_cues_without_keyboard, client_part, glass_pane, panel_key, raise_order, reader_focus,
    refit_origin, to_local,
};
use crate::dialog::{Dialog, DialogHit, DialogLayout, FormDialog, Kind, Placement, Style};
use crate::dialogview::DialogKey;
use crate::harness::keys::*;
use crate::harness::{Harness, LEFT};
use crate::raster::Rect;
use reprisekit::controls::form::{Control, Form, Item, Key};
use reprisekit::cues::Cues;
use reprisekit::interface::Interface;
use reprisekit::interfaces::theme_for;
use reprisekit::powerpanel::Leave;
use reprisekit::raster::{Lcd, Order, Subpixel};

#[test]
fn only_the_dialog_with_the_keyboard_keeps_its_underlines() {
    let mut stack = [Cues::ALL; 3];
    assert!(blur_cues_without_keyboard(stack.iter_mut(), Some(2)));
    assert_eq!(stack.map(|c| c.keys), [false, false, true]);
    assert!(stack[0].focus, "the rectangles stay");
    assert!(!blur_cues_without_keyboard(stack.iter_mut(), Some(2)), "nothing left to hide");
    assert!(blur_cues_without_keyboard(stack.iter_mut(), None));
    assert_eq!(stack.map(|c| c.keys), [false; 3]);
}

#[test]
fn a_readers_focus_brings_out_the_focus_rectangles_but_not_the_underlines() {
    use reprisekit::theme::Theme;
    let theme = Theme::default();
    let text = reprisekit::text::TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let mut run = Dialog::run(&[]);
    run.fit(&theme, &text, 1);
    let l = DialogLayout::compute(&theme, &run);
    let b = run.form().unwrap().form.rect("btn1").expect("Cancel");
    let at = (b.x + b.width / 2, b.y + b.height / 2);
    let mut cues = Cues::NONE;
    assert!(reader_focus(&mut run, &mut cues, &l, at, &text, px));
    let form = &run.form().unwrap().form;
    assert_eq!(form.focus().map(|i| form.items[i].id), Some("btn1"));
    assert_eq!(cues, Cues { focus: true, keys: false });
    let mut cues = Cues::NONE;
    assert!(
        reader_focus(&mut run, &mut cues, &l, at, &text, px),
        "a focus already there still brings out its rectangle"
    );
    assert!(cues.focus);
    assert!(
        !reader_focus(&mut run, &mut cues, &l, at, &text, px),
        "nothing changes the second time"
    );
}

#[test]
fn a_glass_dialogs_backdrop_covers_its_frame_only() {
    let glass = theme_for(Interface::Glass);
    let run = DialogLayout::compute(&glass, &Dialog::run(&[]));
    let f = run.frame.unwrap();
    let pane = glass_pane(&glass, true, &run).expect("glass under the frame");
    assert_eq!(pane.shapes.len(), 1);
    assert_eq!(pane.shapes[0].rect, Rect::new(0, 0, f.total.0, f.total.1));
    assert_eq!(pane.shapes[0].corner, reprisekit::glass::CORNER, "the rounded corners");
    assert_eq!(pane.holes, vec![f.client], "the client stays clear");
    assert_eq!(f.total, run.size);
    assert!(glass_pane(&glass, false, &run).is_none(), "opaque glass");
    let classic = crate::theme::Theme::default();
    let cl = DialogLayout::compute(&classic, &Dialog::run(&[]));
    assert!(glass_pane(&classic, true, &cl).is_none(), "Classic");
    let welcome =
        DialogLayout::compute(&classic, &Dialog::log_off(Leave::SwitchUser { live: false }));
    assert!(glass_pane(&classic, true, &welcome).is_none(), "Welcome");
    let welcome =
        DialogLayout::compute(&glass, &Dialog::log_off(Leave::SwitchUser { live: false }));
    assert!(glass_pane(&glass, true, &welcome).is_some(), "a Welcome panel under glass is framed");
}

#[test]
fn a_dialogs_backdrop_content_is_its_client_area() {
    use crate::raster::Canvas;
    let glass = theme_for(Interface::Glass);
    let run = DialogLayout::compute(&glass, &Dialog::run(&[]));
    let client = run.frame.as_ref().unwrap().client;
    let (w, h) = (run.size.0 as u32 * 2, run.size.1 as u32 * 2);
    let mut canvas = Canvas::new(w, h);
    for (i, p) in canvas.pixels.iter_mut().enumerate() {
        *p = 0xff00_0000 | i as u32;
    }
    let (part, at) = client_part(&canvas, &run, 2).expect("a framed dialog");
    assert_eq!(at, client);
    assert_eq!((part.width, part.height), (client.width as u32 * 2, client.height as u32 * 2));
    let (x, y) = (client.x as u32 * 2, client.y as u32 * 2);
    assert_eq!(part.pixels[0], 0xff00_0000 | (y * w + x), "the client's top-left");
    let classic = crate::theme::Theme::default();
    let welcome =
        DialogLayout::compute(&classic, &Dialog::log_off(Leave::SwitchUser { live: false }));
    assert!(client_part(&canvas, &welcome, 2).is_none(), "Welcome");
}

#[test]
fn a_dialog_left_outside_a_shrunken_output_moves_back_inside() {
    let d = Dialog::run(&[]);
    let area = Rect::new(0, 0, 1280, 692);
    assert_eq!(refit_origin(&d, (900, 469), (404, 611), area), Some((876, 81)));
    assert_eq!(refit_origin(&d, (200, 10), (404, 611), area), Some((200, 10)));
    assert_eq!(refit_origin(&d, (900, 469), (404, 611), Rect::default()), None);
    let welcome = Dialog::log_off(Leave::SwitchUser { live: false });
    assert_eq!(refit_origin(&welcome, (900, 469), (404, 611), area), None);
}

#[test]
fn a_point_left_of_the_layout_origin_maps_to_the_pixel_under_it() {
    // A dialog at x -300 on an output left of the primary: layout -299.5 is inside its first column, -300.5 outside.
    assert_eq!(to_local(-299.5, 10.5, (-300, 10)), (0, 0));
    assert_eq!(to_local(-300.5, 9.5, (-300, 10)), (-1, -1));
    assert_eq!(to_local(12.7, 3.2, (10, 0)), (2, 3));
}

#[test]
fn a_raised_box_brings_its_family_up_in_order() {
    // Run (0), its Browse (1), then a sheet opened on its own (2).
    let run: &[_] = &[(0, None), (1, Some(0)), (2, None)];
    let top_family: &[_] = &[(0, None), (1, None), (2, Some(1)), (3, Some(2))];
    let orphan: &[_] = &[(0, None), (5, Some(9)), (2, None)];
    for (raised, links, i, order) in [
        ("a child", run, 1, vec![2, 0, 1]),
        ("a parent", run, 0, vec![2, 0, 1]),
        ("the parent on top already", top_family, 1, vec![0, 1, 2, 3]),
        ("the top child", top_family, 3, vec![0, 1, 2, 3]),
        ("a child whose parent closed", orphan, 1, vec![0, 2, 1]),
    ] {
        assert_eq!(raise_order(links, i), order, "{raised}");
    }
}

#[test]
fn a_dialog_lays_its_text_out_at_its_outputs_scale() {
    let mut h = Harness::new();
    let one = h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1024, 768);
    h.rescale(&two, 2.0);
    h.pointer_to(500.0, 400.0);
    let d = Dialog::confirm_hide(crate::desktop::Place::Documents, "Documents");
    let lines = |d: &Dialog| {
        let form = d.form().unwrap().open_page();
        form.lines("text").unwrap().to_vec()
    };
    let at = |h: &Harness, s| {
        let mut d = d.clone();
        d.fit(&h.state.config.theme, &h.state.text, s);
        lines(&d)
    };
    assert_ne!(at(&h, 1), at(&h, 2), "the text sets wider at 2");
    let shown = |h: &Harness| lines(&h.state.dialogs.views[0].dialog);
    h.state.open_dialog(d.clone());
    assert_eq!(shown(&h), at(&h, 1), "opened on TEST-1 at 1");
    h.rescale(&one, 2.0);
    assert_eq!(shown(&h), at(&h, 2), "TEST-1 turned to 2");
    h.rescale(&one, 1.0);
    assert_eq!(shown(&h), at(&h, 1), "TEST-1 back at 1");
    let x = h.state.layout_box(Some(&two)).x + 20;
    h.state.move_dialog(0, x, 40);
    assert_eq!(h.state.dialogs.views[0].output, two);
    assert_eq!(shown(&h), at(&h, 2), "moved onto TEST-2 at 2");
}

#[test]
fn a_dialog_dragged_from_an_rgb_output_to_a_bgr_one_redraws_in_bgr() {
    let mut h = Harness::new();
    h.state.config.subpixel = Subpixel::Auto;
    let one = h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1024, 768);
    crate::output::set_panel_order(&one, Order::Rgb);
    crate::output::set_panel_order(&two, Order::Bgr);
    h.pointer_to(500.0, 400.0);
    h.state.open_dialog(Dialog::run(&[]));
    let drawn = |h: &Harness| {
        let v = &h.state.dialogs.views[0];
        v.drawn_for.map(|t| t.lcd())
    };
    assert_eq!(drawn(&h), Some(Some(Lcd::Rgb)), "opened on TEST-1");
    let x = h.state.layout_box(Some(&two)).x + 20;
    h.state.move_dialog(0, x, 40);
    assert_eq!(h.state.dialogs.views[0].output, two);
    assert_eq!(drawn(&h), Some(Some(Lcd::Bgr)), "moved onto TEST-2");
}

#[test]
fn a_dialog_draws_again_when_its_output_turns_and_grey_at_scale_2() {
    use smithay::output::Scale;
    use smithay::utils::Transform;
    // Reduce motion holds the default button's glow still, so two draws differ only by the order.
    let mut h = Harness::with_toml(
        "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n\
                [fonts]\nantialias = true\nsubpixel = \"auto\"\n",
    );
    let one = h.output("TEST-1", 1024, 768);
    crate::output::set_panel_order(&one, Order::Rgb);
    h.pointer_to(500.0, 400.0);
    h.state.open_dialog(Dialog::run(&[]));
    let drawn = |h: &mut Harness, s| {
        h.state.config.subpixel = s;
        h.state.redraw_dialog(0);
        let v = &h.state.dialogs.views[0];
        let pixels = h.state.scene.buffer_canvas(v.buffer).expect("the dialog's raster");
        (pixels, v.drawn_for.expect("drawn").lcd())
    };
    drawn(&mut h, Subpixel::Off);
    let (fringed, lcd) = drawn(&mut h, Subpixel::Auto);
    assert_eq!(lcd, Some(Lcd::Rgb));
    assert_ne!(fringed, drawn(&mut h, Subpixel::Off).0, "the text draws per subpixel");
    h.state.config.subpixel = Subpixel::Auto;
    one.change_current_state(None, Some(Transform::_180), None, None);
    h.state.update_layout();
    let v = &h.state.dialogs.views[0];
    let turned = v.drawn_for.map(|t| t.lcd());
    assert_eq!(turned, Some(Some(Lcd::Bgr)), "turned upside down");
    one.change_current_state(None, Some(Transform::Normal), Some(Scale::Integer(2)), None);
    h.state.update_layout();
    let (doubled, lcd) = drawn(&mut h, Subpixel::Auto);
    assert_eq!(lcd, None);
    assert_eq!(doubled, drawn(&mut h, Subpixel::Off).0);
}

#[test]
fn a_dialog_and_the_taskbar_draw_grey_while_their_output_is_magnified_or_streamed() {
    use crate::magnifier::ZoomStep;

    use reprisekit::raster::Target;
    // The test set's Tahoma draws the bar grey; DejaVu Sans draws it per subpixel.
    let mut h = Harness::with_toml(
        "[fonts]\nfamily = [\"DejaVu Sans\"]\nantialias = true\nsubpixel = \"auto\"\n",
    );
    let one = h.output("TEST-1", 1024, 768);
    crate::output::set_panel_order(&one, Order::Rgb);
    h.pointer_to(500.0, 400.0);
    h.state.open_dialog(Dialog::run(&[]));
    let unseen = Some(Target::plain(7));
    let lcd = |h: &Harness| h.state.dialogs.views[0].drawn_for.map(|t| t.lcd());
    // The taskbar's kept picture, and the same bar drawn whole for `target`.
    let bar = |h: &mut Harness, target: Target| {
        h.state.redraw_taskbars();
        let d = h.state.bars[0].drawn.as_ref().expect("the bar is drawn");
        let shown = h.state.bars[0].picture(&h.state.scene);
        (d.target, shown.expect("its picture").pixels == h.bar_whole(target).pixels)
    };
    let rgb = h.state.target_at(Some(&one));
    let grey = Target::plain(1);
    assert_eq!(rgb.lcd(), Some(Lcd::Rgb));
    assert_eq!(lcd(&h), Some(Some(Lcd::Rgb)));
    assert_eq!(bar(&mut h, rgb), (rgb, true));
    assert!(!bar(&mut h, grey).1, "the bar's text is fringed");

    h.state.zoom(ZoomStep::Toggle);
    assert_eq!(h.state.target_at(Some(&one)), grey);
    assert_eq!(lcd(&h), Some(None));
    assert_eq!(bar(&mut h, grey), (grey, true), "the bar draws whole in grey");
    h.state.dialogs.views[0].drawn_for = unseen;
    h.state.zoom(ZoomStep::In);
    assert_eq!(h.state.dialogs.views[0].drawn_for, unseen, "a deeper zoom draws nothing again");
    h.state.toggle_magnifier();
    assert_eq!(lcd(&h), Some(Some(Lcd::Rgb)), "back after");
    assert_eq!(bar(&mut h, rgb), (rgb, true));

    let mut rdp = h.connect_remote_capture((1024, 768));
    let s = rdp.ext_session(&mut h);
    assert_eq!(h.state.target_at(Some(&one)), grey);
    assert_eq!(lcd(&h), Some(None));
    assert_eq!(bar(&mut h, grey), (grey, true));
    rdp.ext_end(&mut h, s);
    assert_eq!(h.state.target_at(Some(&one)), rgb);
    assert_eq!(lcd(&h), Some(Some(Lcd::Rgb)), "back after");
    assert_eq!(bar(&mut h, rgb), (rgb, true));
}

#[test]
fn create_new_task_opens_centred_on_its_window_on_that_windows_output() {
    let mut h = Harness::new();
    let one = h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1024, 768);
    h.pointer_to(500.0, 400.0);
    let x = h.state.layout_box(Some(&two)).x + 100;
    let frame = Rect::new(x, 100, 600, 500);
    h.state.open_dialog(Dialog::new_task(&[], frame));
    let v = &h.state.dialogs.views[0];
    assert_eq!(v.dialog.title, "Create New Task");
    assert_eq!(v.output, two, "the window's output, not the pointer's");
    let (w, ht) = v.layout.size;
    let centred = (x + (600 - w) / 2, 100 + (500 - ht) / 2);
    assert_eq!((v.x, v.y), centred);
    h.state.close_all_dialogs();
    h.state.open_dialog(Dialog::run(&[]));
    assert_eq!(h.state.dialogs.views[0].output, one, "Run opens by the pointer");
}

#[test]
fn a_dialog_asks_for_frames_only_on_the_outputs_it_covers() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h.pointer_to(500.0, 400.0);
    h.state.open_dialog(Dialog::run(&[]));
    let outputs = crate::backend::take_asked_outputs;
    outputs();
    h.state.blink_dialog();
    assert_eq!(outputs(), vec!["TEST-1"], "a caret blink");
    h.state.redraw_dialog(0);
    assert_eq!(outputs(), vec!["TEST-1"], "a redraw");
    h.state.move_dialog(0, 1000, 300);
    assert_eq!(outputs(), vec!["TEST-1", "TEST-2"], "a move onto TEST-2's edge");
    h.state.move_dialog(0, 1300, 300);
    assert_eq!(outputs(), vec!["TEST-1", "TEST-2"], "a move off TEST-1");
    h.state.blink_dialog();
    assert_eq!(outputs(), vec!["TEST-2"], "a caret blink on TEST-2");
}

#[test]
fn a_box_is_raised_again_only_when_that_very_box_is_up() {
    use crate::desktop::Place;
    let hung = |pid| Dialog::end_program("foot", crate::hang::Proc::bare(pid));
    let failed = |why: &str| Dialog::error("Error Deleting File or Folder", why.into());
    let launcher = |path: &str| Dialog::ask_launcher(path.into(), &calc_launcher());
    for (boxes, a, b) in [
        (
            "two hide questions",
            Dialog::confirm_hide(Place::Documents, "Documents"),
            Dialog::confirm_hide(Place::Computer, "Computer"),
        ),
        ("two errors", failed("Access is denied."), failed("The file is in use.")),
        ("two hung instances", hung(4321), hung(4322)),
        ("two unknown launchers", launcher("/srv/a.desktop"), launcher("/srv/b.desktop")),
    ] {
        assert_eq!(a.title, b.title, "{boxes} share a title");
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        for d in [&a, &b, &a] {
            h.state.open_dialog(d.clone());
        }
        let up: Vec<_> = h.state.dialogs.views.iter().map(|v| v.dialog.identity()).collect();
        assert_eq!(up, [b.identity(), a.identity()], "{boxes}: both up, the first raised again");
    }
}

#[test]
fn a_welcome_panels_still_fades_in_on_its_outputs_frames_over_its_time() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.open_dialog(Dialog::turn_off(&h.state.config.power, false));
    let (id, tree) = (h.state.dialogs.views[0].id, h.state.dialogs.views[0].tree);
    let node = h.state.scene.buffer_create(tree);
    let still = crate::raster::Canvas::new(64, 64);
    (h.state.scene).buffer_set_canvas(node, &still.pixels, 64, 64);
    h.state.fade_in_stills(id, vec![node]);
    let start = (h.state.dialogs.views[0].fade.as_ref()).expect("the still fades").1;
    crate::animclock::step(&mut h.state, start + super::FADE / 2);
    assert_eq!(h.state.scene.opacity(node), Some(0.5));
    crate::animclock::assert_steps_until(
        &mut h.state,
        crate::animclock::Anim::DialogFade,
        &["TEST-1"],
        start + super::FADE / 2,
        start + super::FADE,
    );
    assert_eq!(h.state.scene.opacity(node), Some(1.0), "shown whole at its end");
}

#[test]
fn a_welcome_panel_greys_every_output_behind_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 800, 600);
    for open in [
        Dialog::turn_off(&h.state.config.power, false),
        Dialog::log_off(reprisekit::powerpanel::Leave::SwitchUser { live: true }),
    ] {
        h.state.open_dialog(open);
        let v = &h.state.dialogs.views[0];
        let (id, tree, at) = (v.id, v.tree, (v.x, v.y));
        h.state.grey_the_screens_under(id, |s, o, node| {
            let b = s.layout_box(Some(o));
            let pixels = vec![0xff80_8080; (b.width * b.height) as usize];
            s.scene.buffer_set_canvas(node, &pixels, b.width, b.height);
            true
        });
        let stills = (h.state.dialogs.views[0].fade.as_ref()).expect("the stills fade").0.clone();
        let outputs = h.state.scene.outputs().to_vec();
        assert_eq!(stills.len(), outputs.len());
        for (o, node) in outputs.iter().zip(stills) {
            let b = h.state.layout_box(Some(o));
            let p = h.state.scene.position(node).expect("the still is on the scene");
            assert_eq!((p.x + at.0, p.y + at.1), (b.x, b.y), "{}'s still lies on it", o.name());
            assert_eq!(h.state.scene.parent(node), Some(tree), "under the panel");
            assert!(h.state.scene.outputs_of(node).contains(o), "{} shows its still", o.name());
        }
        h.state.close_all_dialogs();
    }
}

#[test]
fn a_welcome_panel_closes_when_any_output_comes_goes_or_rescales() {
    let mut h = crate::harness::Harness::new();
    h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    let two = h.add_output("TEST-2", 800, 600, Some((1024, 0)));
    h.dispatch();
    h.pointer_to(10.0, 10.0);
    let up = |h: &crate::harness::Harness| !h.state.dialogs.views.is_empty();
    let power = h.state.config.power.clone();
    h.state.open_dialog(Dialog::turn_off(&power, false));
    h.state.update_layout();
    assert!(up(&h), "a layout pass that changes no output keeps it");
    h.rescale(&two, 1.5);
    assert!(!up(&h), "the other output rescaled");
    h.state.open_dialog(Dialog::turn_off(&power, false));
    h.add_output("TEST-3", 640, 480, Some((0, 768)));
    h.dispatch();
    assert!(!up(&h));
    h.state.open_dialog(Dialog::log_off(reprisekit::powerpanel::Leave::SwitchUser { live: true }));
    h.state.scene.remove_output(&two);
    h.state.update_layout();
    assert!(!up(&h));
}

/// One box from each constructor in `dialog/build.rs`, named after it.
fn every_dialog(h: &Harness) -> Vec<(&'static str, Dialog)> {
    use reprisefs::program::{Asked, Program, Question, ScriptOpen};
    use reprisekit::controls::endsession;
    use reprisekit::controls::traycustomize::{TrayCustomize, Wording};
    let t = &h.state.config.theme;
    let ending = endsession::Fields {
        goal: endsession::Goal::LogOff,
        rows: Vec::new(),
        icon: None,
        critical: false,
        unchecked: false,
        closed: endsession::Closed::None,
        room: None,
    };
    let tray =
        TrayCustomize::new(Wording::of(t), Vec::new(), Vec::new(), None, t.look.controls_at_100());
    let tool = std::path::PathBuf::from("/srv/tool");
    vec![
        ("end_session", Dialog::end_session(&ending)),
        ("location_prompt", Dialog::location_prompt(&crate::location::tests::maps())),
        ("run", Dialog::run(&["notepad".into()])),
        ("new_task", Dialog::new_task(&["notepad".into()], Rect::new(100, 100, 600, 500))),
        ("rename_desktop", Dialog::rename_desktop(1, None)),
        ("tray_customize", Dialog::tray_customize(tray)),
        ("confirm_hide", Dialog::confirm_hide(crate::desktop::Place::Documents, "Documents")),
        ("confirm_delete_icons", Dialog::confirm_delete_icons(vec!["computer".into()], Vec::new())),
        (
            "confirm_delete_start_row",
            Dialog::confirm_delete_start_row(
                "Help and Support",
                repriseconf::startmenu::RowEdit::Delete { at: vec![(4, "&Help".into())] },
            ),
        ),
        ("key_aid_prompt", Dialog::key_aid_prompt(crate::keyfilter::Aid::StickyKeys, true)),
        ("high_contrast_prompt", Dialog::high_contrast_prompt(true, true)),
        (
            "ease_of_access",
            Dialog::ease_of_access(&reprisekit::controls::easeofaccess::Fields {
                high_contrast: false,
                reader: None,
            }),
        ),
        ("end_program", Dialog::end_program("foot", crate::hang::Proc::bare(4321))),
        (
            "ask_run",
            Dialog::ask_run(
                tool.clone(),
                ScriptOpen::Run,
                Program::Script,
                &Question::new(&tool, Asked::Script),
            ),
        ),
        (
            "ask_open",
            Dialog::ask_open(tool.clone(), None, false, &Question::new(&tool, Asked::Typed)),
        ),
        (
            "ask_open_in",
            Dialog::ask_open_in(
                crate::dialog::InImage {
                    image: tool.clone(),
                    docs: vec!["/home/u/clip.scad".into()],
                    recent: false,
                },
                &Question::new(&tool, Asked::Binary),
            ),
        ),
        (
            "ask_allow",
            Dialog::ask_allow(tool.clone(), ScriptOpen::Run, &Question::new(&tool, Asked::Allow)),
        ),
        (
            "ask_new_ending",
            Dialog::ask_new_ending(tool.clone(), "Sunset.txt".into(), "Sunset.txt".into(), ".png"),
        ),
        ("ask_open_many", {
            let icons = vec![crate::desktop::IconId::File(tool.clone()); 11];
            Dialog::ask_open_many(icons, ScriptOpen::Run, None)
        }),
        ("ask_mount", Dialog::ask_mount(tool.clone())),
        ("ask_small_background", Dialog::ask_small_background(tool.clone())),
        ("ask_remove_from_start", Dialog::ask_remove_from_start(tool.clone())),
        (
            "ask_remove_pin",
            Dialog::ask_remove_pin(
                "Tool",
                &reprisefs::apps::Gone::Program,
                crate::dialog::Pin::Button("tool.desktop".into()),
            ),
        ),
        (
            "ask_remove_uninstalled",
            Dialog::ask_remove_uninstalled(
                "Tool",
                crate::dialog::Pin::Button("tool.desktop".into()),
            ),
        ),
        ("file_gone", Dialog::file_gone(&tool)),
        ("ask_launcher", Dialog::ask_launcher(tool.clone(), &calc_launcher())),
        ("error", Dialog::error("Run", "Not found.".into())),
        ("notice", Dialog::notice("Start Menu", "Added.".into())),
        ("run_not_found", Dialog::run_not_found("nothing")),
        ("run_waits", Dialog::run_waits()),
        ("run_other_computer", Dialog::run_other_computer("file://nas/share", "smb://nas/share")),
        ("run_no_opener", Dialog::run_no_opener("steam://run/1")),
        ("not_utf8_program", Dialog::not_utf8_program("Run", &tool)),
        ("log_off", Dialog::log_off(Leave::SwitchUser { live: false })),
        ("turn_off", Dialog::turn_off(&h.state.config.power, false)),
        ("greeter_turn_off", Dialog::greeter_turn_off()),
    ]
}

pub(crate) fn calc_launcher() -> reprisefs::program::LauncherAsk {
    launcher_ask("[Desktop Entry]\nType=Application\nName=Calc\nExec=true\n")
}

pub(crate) fn launcher_ask(text: &str) -> reprisefs::program::LauncherAsk {
    let id = reprisefs::apps::DesktopId::from_file_name("calc.desktop").unwrap();
    let entry = reprisefs::apps::parse_desktop(text, &id).unwrap();
    let found =
        reprisefs::apps::Unlaunched { entry, digest: [0; 32], changed: false, builtin: false };
    reprisefs::program::LauncherAsk::new(std::path::Path::new("calc.desktop"), &found, "xterm")
}

/// The launcher question with a command that fills some 30 rows at 200 % text.
pub(crate) fn long_launcher() -> Dialog {
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Long\nExec=true {}\n",
        "--with=something ".repeat(30)
    );
    let ask = launcher_ask(&text);
    assert!(ask.allows());
    Dialog::ask_launcher("long.desktop".into(), &ask)
}

#[test]
fn a_launcher_box_taller_than_the_screen_answers_from_a_button_only_once_it_shows() {
    let mut h = Harness::with_toml("[accessibility]\ntext_size = 200\n");
    let out = h.output("TEST-1", 1024, 600);
    h.state.open_dialog(long_launcher());
    crate::harness::clock::advance(reprisekit::controls::form::CONSENT_ARM);
    let v = &h.state.dialogs.views[0];
    let (id, at) = (v.id, (v.x, v.y));
    let area = h.state.usable_area(Some(&out));
    assert_eq!(area.intersect(&v.rect()), v.rect(), "the box lies in the work area");
    let scrolled = |h: &Harness| {
        let i = h.state.dialog_index(id).expect("the box stays up");
        let f = &h.state.dialogs.views[i].dialog.form().unwrap().form;
        (f.fit.as_ref().unwrap().offset().1, f.rect("btn0").unwrap())
    };
    let bar = {
        let f = &v.dialog.form().unwrap().form;
        f.fit.as_ref().unwrap().bar(f).expect("a bar down the box")
    };
    // Over the bar's lower arrow: its track while the box is at its top, its thumb at the end.
    let low = (at.0 + bar.x + bar.width / 2, at.1 + bar.bottom() - bar.width - 6);
    let low = (f64::from(low.0), f64::from(low.1));

    h.key(KEY_LEFTALT, true);
    h.key(KEY_L, true);
    let (shown, _) = scrolled(&h);
    assert!(shown > 0, "Alt+L shows Allow Launching first");
    assert!(h.state.key_input.field_repeat.is_none(), "held, it does no more");
    h.key(KEY_L, false);
    h.tap_key(KEY_L);
    assert_eq!(scrolled(&h).0, shown, "it has only just come into view");
    h.key(KEY_LEFTALT, false);
    h.tap_key(KEY_PAGEUP);
    assert_eq!(scrolled(&h).0, 0);

    h.click(low.0, low.1);
    assert!(scrolled(&h).0 >= shown, "the bar's track");
    h.button(LEFT, true);
    h.pointer_to(low.0, f64::from(at.1));
    assert_eq!(scrolled(&h).0, 0, "its thumb");
    h.button(LEFT, false);
    h.pointer_to(low.0, low.1);
    assert_eq!(scrolled(&h).0, 0, "let go");
    assert!(h.state.dialog_wheel(0, None, 0, 1000.0));
    let (_, allow) = scrolled(&h);
    let (x, y) = (at.0 + allow.x + allow.width / 2, at.1 + allow.y + allow.height / 2);
    h.pointer_to(f64::from(x), f64::from(y));
    h.button(LEFT, true);
    assert!(h.state.dialog_wheel(0, None, 0, -1000.0));
    h.button(LEFT, false);
    assert_eq!(scrolled(&h).0, 0, "let go where it stood before the wheel turned");
    assert!(h.state.dialog_wheel(0, None, 0, 1000.0));
    h.click(f64::from(x), f64::from(y));
    assert_eq!(h.state.dialog_index(id), None, "the click on it answers");
}

#[test]
fn a_box_is_laid_out_again_from_its_top_for_a_smaller_screen() {
    let mut h = Harness::with_toml("[accessibility]\ntext_size = 200\n");
    let one = h.output("TEST-1", 1920, 1080);
    let two = h.output("TEST-2", 1024, 600);
    h.pointer_to(500.0, 400.0);
    h.state.open_dialog(long_launcher());
    // How far the box is scrolled; None while it needs no scroll.
    let scrolled = |h: &Harness| {
        let v = &h.state.dialogs.views[0];
        let area = h.state.usable_area(Some(&v.output));
        assert_eq!(area.intersect(&v.rect()), v.rect(), "the box lies in the work area");
        v.dialog.form().unwrap().form.fit.as_ref().map(|fit| fit.offset().1)
    };
    assert_eq!(scrolled(&h), None);
    let to = |h: &mut Harness, o| {
        let b = h.state.layout_box(Some(o));
        h.state.move_dialog(0, b.x + 10, b.y + 10);
    };
    to(&mut h, &two);
    assert_eq!(scrolled(&h), Some(0), "dragged to a small screen");
    to(&mut h, &one);
    assert_eq!(scrolled(&h), None, "and back");
    let mode = smithay::output::Mode { size: (640, 480).into(), refresh: 60_000 };
    one.change_current_state(Some(mode), None, None, None);
    h.state.update_layout();
    assert_eq!(scrolled(&h), Some(0), "its own screen got small");
}

#[test]
fn a_held_letter_on_a_message_box_taller_than_the_screen_acts_once() {
    use reprisefs::program::{Asked, Program, Question, ScriptOpen};
    let mut h = Harness::with_toml("[accessibility]\ntext_size = 200\n");
    h.output("TEST-1", 640, 480);
    let path = std::path::PathBuf::from(format!("/home/user/{}.sh", "long name ".repeat(24)));
    let q = Question::new(&path, Asked::Script);
    h.state.open_dialog(Dialog::ask_run(path, ScriptOpen::Run, Program::Script, &q));
    let top = |h: &Harness| {
        let f = &h.state.dialogs.views[0].dialog.form().unwrap().form;
        f.fit.as_ref().expect("the box scrolls").offset().1
    };
    h.key(KEY_R, true);
    assert!(top(&h) > 0, "it shows Run first");
    assert!(h.state.key_input.field_repeat.is_none());
    h.key(KEY_R, false);
}

#[test]
fn the_first_click_on_a_box_counts_while_a_window_has_the_keyboard() {
    let mut h = Harness::new();
    h.output("TEST-1", 1920, 1080);
    let (_c, app) = h.client("app", 100, 100);
    for (name, d) in every_dialog(&h) {
        h.state.open_dialog(d);
        // The location prompt grants something to a program: its first click only raises it.
        if name == "location_prompt" || h.state.dialog_is_modal() {
            h.state.close_all_dialogs();
            continue;
        }
        let form = h.state.dialogs.views[0].dialog.form();
        if form.is_some_and(|f| f.open_page().is_consent()) {
            crate::harness::clock::advance(reprisekit::controls::form::CONSENT_ARM);
            h.state.focus_window(app.id);
            let v = &h.state.dialogs.views[0];
            let close = v.layout.close.expect("a close box");
            let at = (f64::from(v.x + close.x), f64::from(v.y + close.y));
            h.state.pressed_into(None, at.into());
            h.click_dialog_close(0);
            assert!(h.state.dialog_has_keyboard(), "{name}: a double click");
            let ms = h.state.config.theme.metrics.double_click_ms as u64;
            let double = std::time::Duration::from_millis(ms);
            h.state.turns.age_client_input(double);
        }
        h.state.focus_window(app.id);
        assert!(!h.state.dialog_has_keyboard(), "{name}");
        h.click_dialog_close(0);
        assert!(h.state.dialogs.views.is_empty(), "{name}");
    }
}

#[test]
fn every_dialog_holds_one_box_per_constructor() {
    let source = include_str!("../dialog/build.rs");
    let constructor = |f: &&str| {
        let sig = f.split('{').next().unwrap();
        sig.trim_end().ends_with("-> Dialog") && !sig.contains("self")
    };
    let mut built: Vec<&str> = (source.split("pub fn ").skip(1))
        .filter(constructor)
        .map(|f| f.split('(').next().unwrap())
        .collect();
    let h = Harness::new();
    let mut tabled: Vec<&str> = every_dialog(&h).into_iter().map(|(n, _)| n).collect();
    built.sort_unstable();
    tabled.sort_unstable();
    assert_eq!(tabled, built);
}

#[test]
fn closing_any_box_answers_what_escape_answers() {
    let h = Harness::new();
    for (name, d) in every_dialog(&h) {
        assert_eq!(d.dismiss(), d.clone().key(Key::Escape), "{name}");
    }
}

#[test]
fn a_box_cleared_away_leaves_nobody_waiting_on_it() {
    let teardowns = ["a Welcome panel", "the last output unplugged"];
    for teardown in teardowns {
        // One that a program waits on, one that Browse opens from, one that is a panel itself.
        let boxes = every_dialog(&Harness::new()).into_iter();
        let kinds = ["location_prompt", "run", "turn_off"];
        for (name, d) in boxes.filter(|(name, _)| kinds.contains(name)) {
            let mut h = Harness::new();
            let o = h.output("TEST-1", 1024, 768);
            let reply = match d.form().map(|f| &f.kind) {
                Some(Kind::Location(id)) => Some(crate::location::wait_on(&mut h.state, id)),
                _ => None,
            };
            h.state.open_dialog(d);
            let over = h.state.dialogs.views.last().expect("the box").id;
            h.state.browse_started(Browsing { pid: Some(0x7EAD_0100), over, pidfd: None });
            if teardown == teardowns[0] {
                h.state.open_dialog(Dialog::log_off(Leave::SwitchUser { live: false }));
            } else {
                h.unplug(&o);
            }
            assert!(h.state.dialog_index(over).is_none(), "{name} under {teardown}: closed");
            if let Some(reply) = reply {
                assert_eq!(
                    reply.try_recv(),
                    Ok(false),
                    "{name} under {teardown}: its caller is refused"
                );
            }
            assert!(
                h.state.dialogs.browsing.is_empty(),
                "{name} under {teardown}: its Browse child is let go"
            );
        }
    }
}

#[test]
fn alt_f4_closes_the_box_with_the_keyboard() {
    const F4: u32 = 62;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let alt_f4 = |h: &mut Harness| {
        h.key(KEY_LEFTALT, true);
        h.tap_key(F4);
        h.key(KEY_LEFTALT, false);
    };
    h.state.open_dialog(Dialog::error("Run", "Not found.".into()));
    alt_f4(&mut h);
    assert!(h.state.dialogs.views.is_empty());
    h.state.open_dialog(Dialog::run(&["notepad".into()]));
    alt_f4(&mut h);
    assert!(h.state.dialogs.views.is_empty(), "Run closes instead of dropping its list");
}

#[test]
fn ctrl_tab_moves_a_dialogs_focus_as_tab_does() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.open_dialog(Dialog::end_program("foot", crate::hang::Proc::bare(4321)));
    let focused = |h: &crate::harness::Harness| {
        let d = &h.state.dialogs.views.last().expect("the box").dialog;
        d.form().and_then(|f| f.open_page().focus())
    };
    let focused = |h: &crate::harness::Harness| {
        let i = focused(h)?;
        let form = h.state.dialogs.views.last()?.dialog.form()?.open_page();
        Some(form.items[i].id)
    };
    assert_eq!(focused(&h), Some("btn1"), "Cancel has the focus at first");
    let tab = |mods| DialogKey { syms: vec![crate::keys::KEY_Tab], mods, edit: None };
    h.state.dialog_key(&tab(crate::keys::MOD_CTRL));
    assert_eq!(focused(&h), Some("btn0"), "Ctrl+Tab wraps round to End Now");
    h.state.dialog_key(&tab(0));
    assert_eq!(focused(&h), Some("btn1"), "and Tab on to Cancel");
}

#[test]
fn a_box_raised_under_a_welcome_panel_waits_until_the_panel_closes() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let power = h.state.config.power.clone();
    h.state.open_dialog(Dialog::turn_off(&power, false));
    let error = Dialog::error("Run", "Not found.".into());
    h.state.open_dialog(error.clone());
    h.state.open_dialog(error.clone());
    assert_eq!(h.state.dialogs.views.len(), 1, "the panel alone is up");
    assert!(h.state.dialog_is_modal(), "and keeps the keyboard");
    assert_eq!(h.state.dialogs.held, std::slice::from_ref(&error), "held once");
    h.state.close_dialog_at(0);
    let shown: Vec<_> = (h.state.dialogs.views.iter()).map(|v| v.dialog.identity()).collect();
    assert_eq!(shown, [error.identity()]);
    assert!(h.state.dialogs.held.is_empty());
}

#[test]
fn a_browse_dialog_opens_over_run_on_runs_output_past_a_place_kept_on_another() {
    const PID: i32 = 0x7EAD_0200;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1280, 1024);
    let area = h.state.usable_area(Some(&two));
    h.pointer_to(f64::from(area.x + 600), f64::from(area.y + 500));
    h.state.open_dialog(Dialog::run(&[]));
    let (run, r) = (h.state.dialogs.views[0].id, h.state.dialogs.views[0].rect());
    assert!(area.contains(r.x, r.y), "Run opens on TEST-2");
    let kept = repriseconf::filedialog::Geometry { at: Some((100, 100)), size: Some((600, 400)) };
    (h.state.wm.file_dialog.geometry).insert(crate::filedlggeom::OWN_APP.into(), kept);
    h.state.browse_started(Browsing { pid: Some(PID), over: run, pidfd: None });
    let mut c = h.connect_as(PID);
    let tag = crate::window::FILE_DIALOG_TAG;
    let t = h.map_dialog(&mut c, crate::filedlggeom::OWN_APP, None, tag, (600, 400));
    let f = h.state.win(t.id).unwrap().frame_rect();
    let want = crate::window::centre_on(r, (f.width, f.height), area);
    assert_eq!((f.x, f.y), want, "centred over Run inside TEST-2");
}

#[test]
fn a_dialog_draws_no_composed_text_in_the_next_field() {
    use reprisekit::controls::updown::UpDown;
    for next in ["second", "count"] {
        let (mut h, mut m) = Harness::new().screen_and_client();
        m.input_method();
        h.roundtrip(&mut m);
        let row = |y| Rect::new(0, y, 100, 20);
        let mut form = Form::new(vec![
            Item::edit("first", row(0), "", true),
            Item::edit("second", row(30), "", true),
            Item::new("count", row(60), Control::UpDown(UpDown::new(10, 0, 99))),
        ]);
        form.focus_id("first");
        let form = FormDialog::from_client((120, 90), form, Kind::EndSession);
        h.state.open_dialog(Dialog::new("Fields", Style::Form(Box::new(form)), Placement::Center));
        h.roundtrip(&mut m);
        m.im_preedit_string(0, "ni");
        h.roundtrip(&mut m);
        assert!(h.state.ime.field.preedit().is_some(), "{next}: composing");
        let shown = |h: &Harness| {
            let buffer = h.state.dialogs.views[0].buffer;
            let c = h.state.scene.buffer_canvas(buffer);
            c.expect("the dialog's raster").to_vec()
        };
        let form = h.state.dialogs.views[0].dialog.form_mut();
        form.expect("a form").form.focus_id(next);
        h.state.redraw_dialog(0);
        h.state.ime_field_sync();
        assert_eq!(h.state.ime.field.preedit(), None, "{next}");
        let left = shown(&h);
        h.state.redraw_dialog(0);
        assert!(left == shown(&h), "{next}: drawn again without the text");
    }
}

#[test]
fn ctrl_v_in_a_form_field_takes_a_paste_reprise_answers_at_once() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let form = Form::new(vec![Item::edit("field", Rect::new(0, 0, 100, 20), "", true)]);
    let form = FormDialog::from_client((120, 40), form, Kind::EndSession);
    h.state.open_dialog(Dialog::new("Paste", Style::Form(Box::new(form)), Placement::Center));
    h.state.clip_copy("own");
    h.state.dialog_key(&DialogKey {
        syms: vec![crate::keys::KEY_v],
        mods: crate::keys::MOD_CTRL,
        edit: Some(crate::textedit::EditKey::Paste),
    });
    let d = &h.state.dialogs.views.last().expect("the box").dialog;
    let Style::Form(f) = &d.style else { unreachable!("a form dialog") };
    assert_eq!(f.form.edit_text("field"), "own");
}

#[test]
fn a_press_on_runs_caption_or_its_boxes_while_its_folder_reads_keeps_the_late_list_shut() {
    use crate::input::Interaction;
    use crate::textedit::EditKey;
    use reprisekit::controls::pathcomplete::Entry;
    for hit in [DialogHit::Caption, DialogHit::Close, DialogHit::Help] {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.open_dialog(Dialog::run(&[]));
        let d = &mut h.state.dialogs.views[0].dialog;
        for ch in "~/Do".chars() {
            d.key(Key::Edit(EditKey::Insert(ch.to_string())));
        }
        let (pc, _) = d.completion().unwrap();
        let want = pc.take_want().expect("Run lists the typed folder");
        h.state.dialog_press(0, Some(hit), 0);
        let d = &mut h.state.dialogs.views[0].dialog;
        let held = match hit {
            DialogHit::Caption => matches!(h.state.interaction, Interaction::DialogMove { .. }),
            _ => d.pointer.held() == Some(hit),
        };
        assert!(held, "a press on {hit:?} drags Run or holds its box");
        let entries =
            ["Documents", "Downloads"].map(|n| Entry { name: n.into(), dir: true }).to_vec();
        let (pc, e) = d.completion().unwrap();
        pc.set_listing(e, &want, entries);
        assert!(
            !pc.list.is_open(),
            "a press on {hit:?}: the listing that lands leaves the list shut"
        );
        d.key(Key::Edit(EditKey::Insert("w".into())));
        assert_eq!(
            d.completion().unwrap().0.list.rows(),
            ["Downloads/"],
            "a press on {hit:?}: the next key opens the list"
        );
    }
}

#[test]
fn the_switcher_unlights_the_run_field_until_it_closes_and_a_picked_window_keeps_it_unlit() {
    use crate::compositor::State;
    let (mut h, mut c, _) = Harness::new().screen_and_window("test.a", 300, 200);
    h.map_toplevel(&mut c, "test.b", 300, 200);
    h.dispatch();
    h.state.open_dialog(Dialog::run(&[]));
    let keyed = |s: &State| s.dialogs.views.last().is_some_and(|v| v.keyed);
    h.until("drawn with the keyboard", keyed);
    for (code, pressed) in [(KEY_A, true), (KEY_A, false), (KEY_LEFTSHIFT, true), (KEY_HOME, true)]
    {
        h.key(code, pressed);
    }
    h.key(KEY_HOME, false);
    h.key(KEY_LEFTSHIFT, false);
    let selected = |s: &State| {
        let d = &s.dialogs.views.last().unwrap().dialog;
        d.field_edit().unwrap().selected_text().to_string()
    };
    assert_eq!(selected(&h.state), "a");
    // Whether Run's field draws its selection as the last draw left the form.
    let lit = |s: &State| {
        let v = s.dialogs.views.last().unwrap();
        let theme = &s.config.theme;
        let c = crate::dialog::draw_at(
            theme,
            &s.text,
            &v.layout,
            None,
            None,
            &v.dialog,
            v.cues,
            s.dialog_has_keyboard(),
            None,
            None,
        );
        let f = v.dialog.field_rect().unwrap().inset(3);
        let hl = theme.colors.hilight.argb();
        (f.y..f.bottom()).any(|y| (f.x..f.right()).any(|x| c.get(x, y) == hl))
    };
    assert!(lit(&h.state), "the selection shows while Run takes typing");

    h.key(KEY_LEFTALT, true);
    h.tap_key(KEY_TAB);
    assert!(h.state.switcher.is_open());
    h.until("drawn unlit under the switcher", |s| !keyed(s));
    assert!(!lit(&h.state), "under the switcher the field draws unlit");
    assert!(h.state.dialog_has_keyboard());
    h.tap_key(KEY_ESC);
    h.key(KEY_LEFTALT, false);
    assert!(!h.state.switcher.is_open());
    h.until("lit again once the switcher closes unpicked", keyed);
    assert!(lit(&h.state));

    h.key(KEY_LEFTALT, true);
    h.tap_key(KEY_TAB);
    h.key(KEY_LEFTALT, false);
    assert!(h.state.focused.is_some());
    h.until("drawn unlit under the window", |s| !keyed(s));
    assert!(!lit(&h.state));
    assert_eq!(selected(&h.state), "a", "the selection waits");
}

#[test]
fn runs_list_on_the_taskbar_opens_eight_rows_over_its_field_past_the_box_and_takes_clicks() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let history: Vec<String> = (0..12).map(|i| format!("cmd{i}")).collect();
    h.state.open_dialog(Dialog::run(&history));
    let out = h.state.dialogs.views[0].output.clone();
    let area = h.state.usable_area(Some(&out));
    let size = h.state.dialogs.views[0].layout.size;
    h.state.move_dialog(0, area.x, area.bottom() - size.1);
    let v = &h.state.dialogs.views[0];
    let (vx, vy) = (v.x, v.y);
    let field = v.dialog.field_rect().expect("a field");
    let id = reprisekit::controls::dlgtemplate::FIELD_IDS[1];
    let combo = |d: &Dialog| d.form().unwrap().form.combo(id).unwrap().clone();
    let theme = &h.state.config.theme;
    let cm = theme.look.controls_at_100().grown(theme.text);
    let drop = reprisekit::controls::combo::layout(&combo(&v.dialog), field, &cm).drop;
    h.click(f64::from(vx + drop.x + drop.width / 2), f64::from(vy + drop.y + drop.height / 2));
    let v = &h.state.dialogs.views[0];
    let row = combo(&v.dialog).row_h(&cm);
    let theme = reprisekit::theme::Theme::default();
    let text = reprisekit::text::TextRenderer::load(&theme.fonts);
    let (_, list) = crate::dialog::draw_drop(&theme, &text, &v.dialog).expect("a list");
    let high = 8 * row + 2;
    assert_eq!(list, Rect::new(field.x, field.y - high, field.width, high));
    assert!(list.y < 0, "the list reaches past the box's top");
    let (x, y) = (f64::from(vx + list.x + 10), f64::from(vy + list.y + 1 + row + row / 2));
    let hit = h.state.scene_hit((x, y).into());
    assert!(
        matches!(
            hit,
            crate::input::Hit::Dialog {
                index: 0,
                button: Some(DialogHit::Control(reprisekit::controls::form::Hit {
                    part: reprisekit::controls::form::Part::Combo(
                        reprisekit::controls::combo::Hit::Row(1)
                    ),
                    ..
                }))
            }
        ),
        "{hit:?}"
    );
    h.click(x, y);
    let d = &h.state.dialogs.views[0].dialog;
    assert_eq!((combo(d).open, d.field_edit().unwrap().text()), (None, "cmd1"));
}

#[test]
fn runs_list_widened_for_a_long_command_stays_on_the_output_at_its_right_edge() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let long = "explorer /home/user/a/folder/with/a/rather/long/path/in/it/too";
    h.state.open_dialog(Dialog::run(&[long.into(), "notepad".into()]));
    let out = h.state.dialogs.views[0].output.clone();
    let area = h.state.usable_area(Some(&out));
    let size = h.state.dialogs.views[0].layout.size;
    h.state.move_dialog(0, area.right() - size.0, area.y + 100);
    h.state.dialogs.views[0].dialog.key(Key::Drop);
    h.state.redraw_dialog(0);
    let v = &h.state.dialogs.views[0];
    let field = v.dialog.field_rect().expect("a field");
    let theme = reprisekit::theme::Theme::default();
    let text = reprisekit::text::TextRenderer::load(&theme.fonts);
    let (_, list) = crate::dialog::draw_drop(&theme, &text, &v.dialog).expect("a list");
    assert!(list.width > field.width);
    let on_screen = Rect::new(v.x + list.x, v.y + list.y, list.width, list.height);
    assert_eq!(
        on_screen.intersect(&area),
        on_screen,
        "the list stays inside the work area {area:?}"
    );
}

#[test]
fn message_boxes_publish_an_alert_dialog_and_other_dialogs_a_dialog() {
    use reprisekit::access::{ROOT, accesskit::Role};
    let boxes = [
        "end_session",
        "location_prompt",
        "confirm_hide",
        "confirm_delete_icons",
        "confirm_delete_start_row",
        "key_aid_prompt",
        "high_contrast_prompt",
        "end_program",
        "ask_run",
        "ask_open",
        "ask_open_in",
        "ask_allow",
        "ask_new_ending",
        "ask_open_many",
        "ask_mount",
        "ask_small_background",
        "ask_remove_from_start",
        "ask_remove_pin",
        "ask_remove_uninstalled",
        "file_gone",
        "ask_launcher",
        "error",
        "notice",
        "run_not_found",
        "run_waits",
        "run_other_computer",
        "run_no_opener",
        "not_utf8_program",
    ];
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    for (name, d) in every_dialog(&h) {
        h.state.close_all_dialogs();
        h.state.open_dialog(d);
        let id = h.state.dialogs.views.last().expect("the box").id;
        let tree = h.state.dialog_access(id).expect("its tree");
        let role = tree.get(ROOT).expect("the window").role();
        let want = if boxes.contains(&name) { Role::AlertDialog } else { Role::Dialog };
        assert_eq!(role, want, "{name}");
    }
}

#[test]
fn a_rested_dialog_pulse_keeps_no_timer_until_input_or_focus_stirs_it() {
    use reprisekit::anim::Pulse;
    let mut h = Harness::with_toml("[appearance]\ninterface = \"glass\"\n");
    h.output("TEST-1", 1024, 768);
    h.state.open_dialog(Dialog::run(&[]));
    h.state.dialogs.active = true;
    let idle = std::time::Duration::from_secs(60);
    h.state.dialogs.epoch =
        Some(std::time::Instant::now().checked_sub(idle).expect("a minute of uptime"));
    h.state.dialogs.views[0].pulse = Some(Pulse::new(std::time::Duration::ZERO));
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none());
    assert!(h.state.dialogs.views[0].rests);

    h.state.dialog_hover(Some((0, None)));
    assert!(h.state.dialogs.motion.is_some(), "the pointer over it stirs it");
    assert!(!h.state.dialogs.views[0].rests);

    h.state.dialogs.views[0].pulse = Some(Pulse::new(std::time::Duration::ZERO));
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none(), "rested again");
    h.state.dialogs.active = false;
    h.state.redraw_dialog(0);
    assert_eq!(h.state.dialogs.views[0].pulse, None, "no pulse without the keyboard");
    h.state.dialogs.active = true;
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_some(), "the keyboard back starts a new pulse");
}

#[test]
fn a_dialog_with_the_keyboard_keeps_still_locked_on_a_dark_output_or_with_the_seat_away() {
    let mut h = Harness::with_toml("[appearance]\ninterface = \"glass\"\n");
    let o = h.output("TEST-1", 1024, 768);
    h.state.test_power.push((o, true));
    h.state.open_dialog(Dialog::run(&[]));
    h.state.dialogs.active = true;
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_some(), "the default button pulses");

    crate::lockview::lock(&mut h.state);
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none(), "locked: no timer");
    crate::lockview::unlock(&mut h.state);
    assert!(h.state.dialogs.motion.is_some(), "unlocked: pulses again");

    crate::idle::set_outputs_powered(&mut h.state, false);
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none(), "output off: no timer");
    crate::idle::set_outputs_powered(&mut h.state, true);
    assert!(h.state.dialogs.motion.is_some(), "output on: pulses again");

    crate::backend::pause_session(&mut h.state);
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none(), "seat away: no timer");
    crate::backend::activate_session(&mut h.state);
    assert!(h.state.dialogs.motion.is_some(), "seat back: pulses again");
    h.state.dialogs.active = false;
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none(), "without the keyboard: no timer");
    h.state.dialogs.active = true;
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_some(), "the keyboard back: pulses again");
    h.state.config.effects.reduce_motion = true;
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none(), "reduce motion: no timer");
}

#[test]
fn meta_l_and_a_key_under_a_held_alt_underline_a_dialog() {
    use crate::keys::{KEY_Meta_L, MOD_SHIFT};
    let underlined = |h: &Harness| h.state.dialogs.views.last().expect("the box").cues.keys;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.click(500.0, 300.0);
    h.state.open_dialog(Dialog::error("Run", "Not found.".into()));
    assert!(!underlined(&h), "opened after a click");
    h.state.dialog_key(&DialogKey { syms: vec![KEY_Meta_L], mods: MOD_SHIFT, edit: None });
    assert!(underlined(&h), "Meta_L, the Alt key under Shift, brings them out");
    h.state.close_dialog_at(0);
    h.key(KEY_LEFTALT, true);
    h.click(500.0, 300.0);
    h.state.open_dialog(Dialog::error("Run", "Not found.".into()));
    assert!(!underlined(&h), "opened after a click with Alt held");
    h.tap_key(KEY_X);
    h.dispatch();
    assert!(underlined(&h), "a key under the held Alt brings them out");
    h.key(KEY_LEFTALT, false);
}

#[test]
fn a_panel_reads_the_keypad_both_tabs_and_shift_f10_whatever_else_is_held() {
    use crate::keys::*;
    let back = Some(Key::Tab { back: true });
    for (sym, mods, key) in [
        (KEY_KP_Left, 0, Some(Key::Left)),
        (KEY_KP_Down, MOD_ALT, Some(Key::Down)),
        (KEY_KP_End, MOD_CTRL, Some(Key::End)),
        (KEY_KP_Page_Up, 0, Some(Key::PageUp)),
        (KEY_KP_Enter, 0, Some(Key::Enter)),
        (KEY_space, 0, Some(Key::Space)),
        (KEY_Tab, 0, Some(Key::Tab { back: false })),
        (KEY_Tab, MOD_SHIFT, back.clone()),
        (KEY_ISO_Left_Tab, 0, back),
        (KEY_Menu, 0, Some(Key::Menu)),
        (KEY_F10, MOD_SHIFT, Some(Key::Menu)),
        (KEY_F10, MOD_SHIFT | MOD_MOD2 | MOD_CAPS, Some(Key::Menu)),
        (KEY_F10, MOD_SHIFT | MOD_CTRL, None),
        (KEY_F10, 0, None),
        (KEY_F4, 0, None),
        (KEY_a, 0, None),
    ] {
        assert_eq!(panel_key(sym, mods), key, "{sym:#x} with {mods:#x}");
    }
}

#[test]
fn delete_on_a_line_of_runs_open_list_forgets_it_and_edits_the_field_once_the_list_is_closed() {
    let path = crate::harness::scratch_dir("run-forget").join("state.toml");
    crate::state::OWN_PATH.set(Some(path.clone()));
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.persisted = Some(Default::default());
    let lines = ["calc", "mysql -psecret", "top"].map(String::from);
    h.state.dialogs.run_history = lines.to_vec();
    h.state.open_dialog(Dialog::run(&lines));
    let field =
        |h: &Harness| h.state.dialogs.views[0].dialog.field_edit().unwrap().text().to_string();
    h.key(KEY_LEFTALT, true);
    h.tap_key(KEY_DOWN);
    h.key(KEY_LEFTALT, false);
    h.tap_key(KEY_DOWN);
    assert_eq!(field(&h), "mysql -psecret");
    h.tap_key(KEY_DELETE);
    assert_eq!(field(&h), "top", "the next line is lit");
    assert_eq!(h.state.dialogs.run_history, ["calc", "top"]);
    crate::state::flush();
    assert_eq!(crate::state::load_from(&path).run_history, ["calc", "top"]);
    h.tap_key(KEY_ESC);
    h.tap_key(KEY_DELETE);
    assert_eq!(field(&h), "");
    assert_eq!(h.state.dialogs.run_history, ["calc", "top"]);
}
