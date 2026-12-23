use super::{
    blur_cues_without_keyboard, client_part, glass_pane, raise_order, reader_focus, refit_origin,
    to_local,
};
use crate::dialog::Dialog;
use crate::harness::Harness;
use crate::raster::Rect;
use reprisekit::controls::form::Key;
use reprisekit::powerpanel::Leave;

#[test]
fn an_icon_file_not_decoded_yet_is_left_for_a_job_and_shows_nothing() {
    use super::cached;
    use crate::raster::Canvas;
    use reprisekit::icontheme::{IconCache, IconTheme};
    let mut cache = IconCache::new(IconTheme::load("test", &[]));
    let mut undecoded = Vec::new();
    let file = "/srv/icons/app.png";
    assert_eq!(cached(&mut cache, file, 32, &mut undecoded), None);
    assert_eq!(undecoded, [(file.to_string(), 32)]);
    cache.put_file(file, 32, Some(Canvas::new(32, 32)));
    undecoded.clear();
    let shown = cached(&mut cache, file, 32, &mut undecoded);
    assert_eq!(shown.map(|c| c.width), Some(32));
    assert_eq!(cached(&mut cache, file, 16, &mut undecoded), None);
    assert_eq!(
        undecoded,
        [(file.to_string(), 16)],
        "another size is its own decode"
    );
    cache.put_file(file, 16, None);
    undecoded.clear();
    assert_eq!(cached(&mut cache, file, 16, &mut undecoded), None);
    assert!(
        undecoded.is_empty(),
        "a file that failed to decode is not tried again"
    );
}

#[test]
fn an_icon_file_stuck_decoding_holds_one_job_and_the_others_decode_once_it_is_stuck() {
    use super::{Decode, next_decode};
    use crate::fsjobs::{Reads, STUCK};
    let t0 = std::time::Instant::now();
    let dead = ("/media/stick/app.png".to_string(), 32);
    let queued = ("/srv/icons/queued.png".to_string(), 32);
    let good = ("/srv/icons/new.png".to_string(), 32);
    let mut decodes = Reads::default();
    let both = vec![queued.clone(), dead.clone()];
    let Decode::Start(held, files) = next_decode(&mut decodes, both.clone(), t0) else {
        panic!("the first decode starts");
    };
    assert_eq!(files, [dead.clone(), queued.clone()]);
    assert_eq!(
        next_decode(&mut decodes, both.clone(), t0 + STUCK / 4),
        Decode::Wait,
        "files a young job has yet to decode are left to it"
    );
    assert_eq!(
        next_decode(&mut decodes, vec![good.clone()], t0 + STUCK / 4),
        Decode::Retry(STUCK * 3 / 4),
        "a new file waits while the held decode is young"
    );
    assert_eq!(
        next_decode(&mut decodes, vec![dead.clone()], t0 + STUCK * 5),
        Decode::Wait,
        "the file a stuck job is blocked on is not decoded again"
    );
    let all = vec![dead.clone(), queued.clone(), good.clone()];
    let Decode::Start(read, files) = next_decode(&mut decodes, all, t0 + STUCK) else {
        panic!("the other files decode once the held job is stuck");
    };
    assert_eq!(
        files,
        [good, queued],
        "the dead file stays with the held job"
    );
    assert!(decodes.land(read));
    assert!(!decodes.land(held));
}

#[test]
fn only_the_dialog_with_the_keyboard_keeps_its_underlines() {
    use reprisekit::cues::Cues;
    let mut stack = [Cues::ALL; 3];
    assert!(blur_cues_without_keyboard(stack.iter_mut(), Some(2)));
    assert_eq!(stack.map(|c| c.keys), [false, false, true]);
    assert!(stack[0].focus, "the rectangles stay");
    assert!(
        !blur_cues_without_keyboard(stack.iter_mut(), Some(2)),
        "nothing left to hide"
    );
    assert!(blur_cues_without_keyboard(stack.iter_mut(), None));
    assert_eq!(stack.map(|c| c.keys), [false; 3]);
}

#[test]
fn a_readers_focus_brings_out_the_focus_rectangles_but_not_the_underlines() {
    use crate::dialog::DialogLayout;
    use reprisekit::cues::Cues;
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
    assert_eq!(
        cues,
        Cues {
            focus: true,
            keys: false
        }
    );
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
    use crate::dialog::DialogLayout;
    use reprisekit::interface::Interface;
    use reprisekit::interfaces::theme_for;
    let glass = theme_for(Interface::Glass);
    let run = DialogLayout::compute(&glass, &Dialog::run(&[]));
    let f = run.frame.unwrap();
    let pane = glass_pane(&glass, true, &run).expect("glass under the frame");
    assert_eq!(pane.shapes.len(), 1);
    assert_eq!(pane.shapes[0].rect, Rect::new(0, 0, f.total.0, f.total.1));
    assert_eq!(
        pane.shapes[0].corner,
        reprisekit::glass::CORNER,
        "the rounded corners"
    );
    assert_eq!(pane.holes, vec![f.client], "the client stays clear");
    assert_eq!(f.total, run.size, "the frame is the whole dialog");
    assert!(glass_pane(&glass, false, &run).is_none(), "opaque glass");
    let classic = crate::theme::Theme::default();
    let cl = DialogLayout::compute(&classic, &Dialog::run(&[]));
    assert!(glass_pane(&classic, true, &cl).is_none(), "Classic");
    let welcome = DialogLayout::compute(
        &classic,
        &Dialog::log_off(Leave::SwitchUser { live: false }),
    );
    assert!(glass_pane(&classic, true, &welcome).is_none(), "Welcome");
    let welcome =
        DialogLayout::compute(&glass, &Dialog::log_off(Leave::SwitchUser { live: false }));
    assert!(
        glass_pane(&glass, true, &welcome).is_some(),
        "a Welcome panel under glass is framed"
    );
}

#[test]
fn a_dialogs_backdrop_content_is_its_client_area() {
    use crate::dialog::DialogLayout;
    use crate::raster::Canvas;
    use reprisekit::interface::Interface;
    use reprisekit::interfaces::theme_for;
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
    assert_eq!(
        (part.width, part.height),
        (client.width as u32 * 2, client.height as u32 * 2)
    );
    let (x, y) = (client.x as u32 * 2, client.y as u32 * 2);
    assert_eq!(
        part.pixels[0],
        0xff00_0000 | (y * w + x),
        "the client's top-left"
    );
    let classic = crate::theme::Theme::default();
    let welcome = DialogLayout::compute(
        &classic,
        &Dialog::log_off(Leave::SwitchUser { live: false }),
    );
    assert!(client_part(&canvas, &welcome, 2).is_none(), "Welcome");
}

/// A 404x611 sheet at (900, 469) on 1920x1080 whose usable area shrinks to 1280x692 (150% scale, 28 px
/// taskbar) moves up and left just enough to fit; a fitting one stays, a Welcome panel is left alone.
#[test]
fn a_dialog_left_outside_a_shrunken_output_moves_back_inside() {
    let d = Dialog::run(&[]);
    let area = Rect::new(0, 0, 1280, 692);
    assert_eq!(
        refit_origin(&d, (900, 469), (404, 611), area),
        Some((876, 81))
    );
    assert_eq!(
        refit_origin(&d, (200, 10), (404, 611), area),
        Some((200, 10))
    );
    assert_eq!(
        refit_origin(&d, (900, 469), (404, 611), Rect::default()),
        None
    );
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
fn raising_a_child_brings_its_parent_up_under_it() {
    // Run (0), its Browse (1), then a sheet opened on its own (2).
    let links = [(0, None), (1, Some(0)), (2, None)];
    assert_eq!(raise_order(&links, 1), vec![2, 0, 1]);
}

#[test]
fn raising_a_parent_keeps_its_child_on_top() {
    let links = [(0, None), (1, Some(0)), (2, None)];
    assert_eq!(raise_order(&links, 0), vec![2, 0, 1]);
}

#[test]
fn raising_the_top_family_keeps_the_order() {
    let links = [(0, None), (1, None), (2, Some(1)), (3, Some(2))];
    assert_eq!(raise_order(&links, 1), vec![0, 1, 2, 3]);
    assert_eq!(raise_order(&links, 3), vec![0, 1, 2, 3]);
}

#[test]
fn a_child_whose_parent_closed_raises_alone() {
    let links = [(0, None), (5, Some(9)), (2, None)];
    assert_eq!(raise_order(&links, 1), vec![0, 2, 1]);
}

/// A dialog's text is laid out at its output's scale: as it opens, when that output's scale
/// changes, and when it is moved onto an output at another scale.
#[test]
fn a_dialog_lays_its_text_out_at_its_outputs_scale() {
    use reprisekit::controls::form::Control;
    use smithay::output::Scale;
    let mut h = Harness::new();
    let one = h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1024, 768);
    two.change_current_state(None, None, Some(Scale::Integer(2)), None);
    h.state.update_layout();
    h.pointer_to(500.0, 400.0);
    let d = Dialog::confirm_hide(crate::desktop::Place::Documents, "Documents");
    let lines = |d: &Dialog| {
        let form = d.form().unwrap().open_page();
        match &form.item("text").unwrap().control {
            Control::Lines(l) => l.clone(),
            other => panic!("{other:?}"),
        }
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
    one.change_current_state(None, None, Some(Scale::Integer(2)), None);
    h.state.update_layout();
    assert_eq!(shown(&h), at(&h, 2), "TEST-1 turned to 2");
    one.change_current_state(None, None, Some(Scale::Integer(1)), None);
    h.state.update_layout();
    assert_eq!(shown(&h), at(&h, 1), "TEST-1 back at 1");
    let x = h.state.layout_box(Some(&two)).x + 20;
    h.state.move_dialog(0, x, 40);
    assert_eq!(h.state.dialogs.views[0].output, two);
    assert_eq!(shown(&h), at(&h, 2), "moved onto TEST-2 at 2");
}

/// A dialog moved onto an output whose subpixels run the other way draws again in their order.
#[test]
fn a_dialog_dragged_from_an_rgb_output_to_a_bgr_one_redraws_in_bgr() {
    use reprisekit::raster::{Lcd, Order, Subpixel};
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

/// A dialog whose output turns draws again in the order the turn lays across it, and draws per
/// subpixel only at scale 1.
#[test]
fn a_dialog_draws_again_when_its_output_turns_and_grey_at_scale_2() {
    use reprisekit::raster::{Lcd, Order, Subpixel};
    use smithay::output::Scale;
    use smithay::utils::Transform;
    // Reduce motion holds the default button's glow still, so two draws differ only by the order.
    let toml = "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n\
                [fonts]\nantialias = true\nsubpixel = \"auto\"\n";
    let mut h = Harness::with_config(crate::config::Config::parse(toml).expect("the config"));
    let one = h.output("TEST-1", 1024, 768);
    crate::output::set_panel_order(&one, Order::Rgb);
    h.pointer_to(500.0, 400.0);
    h.state.open_dialog(Dialog::run(&[]));
    let drawn = |h: &mut Harness, s| {
        h.state.config.subpixel = s;
        h.state.redraw_dialog(0);
        let v = &h.state.dialogs.views[0];
        let pixels = h
            .state
            .scene
            .buffer_canvas(v.buffer)
            .expect("the dialog's raster");
        (pixels, v.drawn_for.expect("drawn").lcd())
    };
    drawn(&mut h, Subpixel::Off);
    let (fringed, lcd) = drawn(&mut h, Subpixel::Auto);
    assert_eq!(lcd, Some(Lcd::Rgb));
    assert_ne!(
        fringed,
        drawn(&mut h, Subpixel::Off).0,
        "the text draws per subpixel"
    );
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
    assert_eq!(doubled, drawn(&mut h, Subpixel::Off).0, "grey at scale 2");
}

/// A dialog and the taskbar draw grey while their output is magnified or streamed to a remote
/// desktop, and per subpixel again once that stops.
#[test]
fn a_dialog_and_the_taskbar_draw_grey_while_their_output_is_magnified_or_streamed() {
    use crate::magnifier::ZoomStep;
    use crate::raster::Canvas;
    use reprisekit::raster::{Lcd, Order, Target};
    // The test set's Tahoma draws the bar grey; DejaVu Sans draws it per subpixel.
    let toml = "[fonts]\nfamily = [\"DejaVu Sans\"]\nantialias = true\nsubpixel = \"auto\"\n";
    let mut h = Harness::with_config(crate::config::Config::parse(toml).expect("the config"));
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
        let mut whole = Canvas::new(d.layout.width as u32, d.layout.height as u32);
        reprisekit::look::draw_taskbar(
            &mut whole,
            &h.state.config.theme.scaled(target.scale()),
            h.state.text.for_target(target),
            h.state.start_text.for_target(target),
            &d.layout,
            &d.state,
        );
        let shown = h.state.bars[0].picture(&h.state.scene);
        (d.target, shown.expect("its picture").pixels == whole.pixels)
    };
    let rgb = h.state.target_at(Some(&one));
    let grey = Target::plain(1);
    assert_eq!(rgb.lcd(), Some(Lcd::Rgb));
    assert_eq!(lcd(&h), Some(Some(Lcd::Rgb)));
    assert_eq!(bar(&mut h, rgb), (rgb, true));
    assert!(!bar(&mut h, grey).1, "the bar's text is fringed");

    h.state.zoom(ZoomStep::Toggle);
    assert_eq!(h.state.target_at(Some(&one)), grey);
    assert_eq!(lcd(&h), Some(None), "grey once zoomed");
    assert_eq!(
        bar(&mut h, grey),
        (grey, true),
        "the bar draws whole in grey"
    );
    h.state.dialogs.views[0].drawn_for = unseen;
    h.state.zoom(ZoomStep::In);
    assert_eq!(
        h.state.dialogs.views[0].drawn_for, unseen,
        "a deeper zoom draws nothing again"
    );
    h.state.toggle_magnifier();
    assert_eq!(lcd(&h), Some(Some(Lcd::Rgb)), "back after");
    assert_eq!(bar(&mut h, rgb), (rgb, true));

    let mut rdp = h.connect_remote_capture((1024, 768));
    let s = rdp.ext_session(&mut h);
    assert_eq!(h.state.target_at(Some(&one)), grey);
    assert_eq!(lcd(&h), Some(None), "grey once streamed");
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
    assert_eq!((v.x, v.y), centred, "centred on the frame");
    h.state.close_all_dialogs();
    h.state.open_dialog(Dialog::run(&[]));
    assert_eq!(
        h.state.dialogs.views[0].output, one,
        "Run opens by the pointer"
    );
}

#[test]
fn a_dialog_asks_for_frames_only_on_the_outputs_it_covers() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h.pointer_to(500.0, 400.0);
    h.state.open_dialog(Dialog::run(&[]));
    let outputs = || {
        let mut asked: Vec<String> = crate::backend::take_asks()
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        asked.sort();
        asked.dedup();
        asked
    };
    outputs();
    h.state.blink_dialog();
    assert_eq!(outputs(), vec!["TEST-1"], "a caret blink");
    h.state.redraw_dialog(0);
    assert_eq!(outputs(), vec!["TEST-1"], "a redraw");
    h.state.move_dialog(0, 1000, 300);
    assert_eq!(
        outputs(),
        vec!["TEST-1", "TEST-2"],
        "a move onto TEST-2's edge"
    );
    h.state.move_dialog(0, 1300, 300);
    assert_eq!(outputs(), vec!["TEST-1", "TEST-2"], "a move off TEST-1");
    h.state.blink_dialog();
    assert_eq!(outputs(), vec!["TEST-2"], "a caret blink on TEST-2");
}

#[test]
fn a_hide_question_about_another_icon_opens_over_an_unanswered_one() {
    use crate::desktop::Place;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let docs = Dialog::confirm_hide(Place::Documents, "Documents");
    let pc = Dialog::confirm_hide(Place::Computer, "Computer");
    assert_eq!(docs.title, pc.title, "one title for both questions");
    h.state.open_dialog(docs.clone());
    h.state.open_dialog(pc.clone());
    let shown = |h: &crate::harness::Harness| -> Vec<Dialog> {
        (h.state.dialogs.views.iter())
            .map(|v| v.dialog.clone())
            .collect()
    };
    let texts = |ds: Vec<Dialog>| -> Vec<String> { ds.into_iter().map(|d| d.text).collect() };
    let want = [&docs, &pc].map(|d| d.text.clone());
    assert_eq!(texts(shown(&h)), want, "two questions, newest on top");
    h.state.open_dialog(docs.clone());
    let top = shown(&h).pop().unwrap();
    assert_eq!(
        top.identity(),
        docs.identity(),
        "the same question is raised"
    );
    assert_eq!(shown(&h).len(), 2, "and not opened twice");
}

#[test]
fn a_second_hung_instance_gets_its_own_end_program() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    for pid in [4321, 4322, 4321] {
        h.state
            .open_dialog(Dialog::end_program("foot", crate::hang::Proc::bare(pid)));
    }
    let pids: Vec<_> = (h.state.dialogs.views.iter())
        .filter_map(|v| v.dialog.end_program_pid())
        .collect();
    assert_eq!(
        pids,
        [4322, 4321],
        "one box per pid, the first raised again"
    );
}

#[test]
fn a_welcome_panels_still_fades_in_on_its_outputs_frames_over_its_time() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state
        .open_dialog(Dialog::turn_off(&h.state.config.power, false));
    let (id, tree) = (h.state.dialogs.views[0].id, h.state.dialogs.views[0].tree);
    let node = h.state.scene.buffer_create(tree);
    let still = crate::raster::Canvas::new(64, 64);
    (h.state.scene).buffer_set_canvas(node, &still.pixels, 64, 64);
    h.state.fade_in_stills(id, vec![node]);
    let start = (h.state.dialogs.views[0].fade.as_ref())
        .expect("the still fades")
        .1;
    crate::animclock::step(&mut h.state, start + super::FADE / 2);
    assert_eq!(
        h.state.scene.opacity(node),
        Some(0.5),
        "half way, half shown"
    );
    crate::animclock::assert_steps_until(
        &mut h.state,
        crate::animclock::Anim::DialogFade,
        &["TEST-1"],
        start + super::FADE / 2,
        start + super::FADE,
    );
    assert_eq!(
        h.state.scene.opacity(node),
        Some(1.0),
        "shown whole at its end"
    );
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
        let stills = (h.state.dialogs.views[0].fade.as_ref())
            .expect("the stills fade")
            .0
            .clone();
        let outputs = h.state.scene.outputs().to_vec();
        assert_eq!(stills.len(), outputs.len(), "one still per output");
        for (o, node) in outputs.iter().zip(stills) {
            let b = h.state.layout_box(Some(o));
            let p = h
                .state
                .scene
                .position(node)
                .expect("the still is on the scene");
            assert_eq!(
                (p.x + at.0, p.y + at.1),
                (b.x, b.y),
                "{}'s still lies on it",
                o.name()
            );
            assert_eq!(h.state.scene.parent(node), Some(tree), "under the panel");
            assert!(
                h.state.scene.outputs_of(node).contains(o),
                "{} shows its still",
                o.name()
            );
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
    let scale = smithay::output::Scale::Fractional(1.5);
    two.change_current_state(None, None, Some(scale), None);
    h.state.update_layout();
    assert!(!up(&h), "the other output rescaled");
    h.state.open_dialog(Dialog::turn_off(&power, false));
    h.add_output("TEST-3", 640, 480, Some((0, 768)));
    h.dispatch();
    assert!(!up(&h), "an output came");
    h.state
        .open_dialog(Dialog::log_off(reprisekit::powerpanel::Leave::SwitchUser {
            live: true,
        }));
    h.state.scene.remove_output(&two);
    h.state.update_layout();
    assert!(!up(&h), "an output went");
}

/// One box from each constructor in `dialog/build.rs`, named after it.
fn every_dialog(h: &Harness) -> Vec<(&'static str, Dialog)> {
    use reprisefs::program::{Asked, Program, Question, ScriptOpen};
    use reprisekit::controls::traycustomize::{TrayCustomize, Wording};
    use reprisekit::controls::{endsession, locationprompt};
    let t = &h.state.config.theme;
    let (text, px, u) = (&h.state.text, t.fonts.size_px, t.text);
    let ending = endsession::Fields {
        goal: endsession::Goal::LogOff,
        rows: Vec::new(),
        icon: None,
        critical: false,
        unchecked: false,
        closed: endsession::Closed::None,
        room: None,
    };
    let maps = locationprompt::Fields {
        program: "Maps".into(),
        icon: None,
    };
    let tray = TrayCustomize::new(
        Wording::of(t),
        Vec::new(),
        Vec::new(),
        None,
        t.look.controls_at_100(),
    );
    let tool = std::path::PathBuf::from("/srv/tool");
    let mut undos = reprisefs::undo::UndoStack::default();
    undos.push(reprisefs::undo::Undoable::New(tool.clone(), None));
    let taken = undos.take().unwrap();
    let entry = undos.put_back(taken, 0, None).unwrap();
    vec![
        ("end_session", Dialog::end_session(&ending, text, px, u)),
        (
            "location_prompt",
            Dialog::location_prompt(&maps, MAPS.into(), text, px, u),
        ),
        ("run", Dialog::run(&["notepad".into()])),
        (
            "new_task",
            Dialog::new_task(&["notepad".into()], Rect::new(100, 100, 600, 500)),
        ),
        ("rename_desktop", Dialog::rename_desktop(1, None)),
        ("tray_customize", Dialog::tray_customize(tray)),
        (
            "confirm_hide",
            Dialog::confirm_hide(crate::desktop::Place::Documents, "Documents"),
        ),
        (
            "confirm_delete_icons",
            Dialog::confirm_delete_icons(vec!["computer".into()], Vec::new()),
        ),
        (
            "confirm_delete_start_row",
            Dialog::confirm_delete_start_row(
                "Help and Support",
                repriseconf::startmenu::RowEdit::Delete {
                    at: vec![(4, "&Help".into())],
                },
            ),
        ),
        (
            "key_aid_prompt",
            Dialog::key_aid_prompt(crate::keyfilter::Aid::StickyKeys, true),
        ),
        (
            "high_contrast_prompt",
            Dialog::high_contrast_prompt(true, true),
        ),
        (
            "end_program",
            Dialog::end_program("foot", crate::hang::Proc::bare(4321)),
        ),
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
            Dialog::ask_open(
                tool.clone(),
                None,
                false,
                &Question::new(&tool, Asked::Typed),
            ),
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
            Dialog::ask_allow(
                tool.clone(),
                ScriptOpen::Run,
                &Question::new(&tool, Asked::Allow),
            ),
        ),
        (
            "ask_new_ending",
            Dialog::ask_new_ending(
                tool.clone(),
                "Sunset.txt".into(),
                "Sunset.txt".into(),
                ".png",
            ),
        ),
        ("ask_mount", Dialog::ask_mount(tool.clone())),
        (
            "ask_remove_from_start",
            Dialog::ask_remove_from_start(tool.clone()),
        ),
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
        (
            "ask_launcher",
            Dialog::ask_launcher(tool.clone(), &calc_launcher(), text, px, u),
        ),
        (
            "ask_undo_erase",
            Dialog::ask_undo_erase("Delete it?".into(), entry),
        ),
        ("error", Dialog::error("Run", "Not found.".into())),
        ("notice", Dialog::notice("Start Menu", "Added.".into())),
        (
            "power_anyway",
            Dialog::power_anyway(
                "Restart Computer",
                "Do you want to restart the computer anyway?".into(),
                "&Restart Anyway",
                crate::sessionend::Again {
                    act: crate::sessionend::Act::Restart,
                    cmd: "true".into(),
                    updates: reprisekit::powerpanel::Updates::Leave,
                },
            ),
        ),
        ("run_not_found", Dialog::run_not_found("nothing")),
        (
            "run_other_computer",
            Dialog::run_other_computer("file://nas/share", "smb://nas/share"),
        ),
        ("not_utf8_program", Dialog::not_utf8_program("Run", &tool)),
        (
            "log_off",
            Dialog::log_off(Leave::SwitchUser { live: false }),
        ),
        ("turn_off", Dialog::turn_off(&h.state.config.power, false)),
        ("greeter_turn_off", Dialog::greeter_turn_off()),
    ]
}

const MAPS: &str = "org.example.Maps";

/// A launcher read for the box that asks before it launches.
pub(crate) fn calc_launcher() -> reprisefs::program::LauncherAsk {
    let id = reprisefs::apps::DesktopId::from_file_name("calc.desktop").unwrap();
    let text = "[Desktop Entry]\nType=Application\nName=Calc\nExec=true\n";
    let entry = reprisefs::apps::parse_desktop(text, &id).unwrap();
    let found = reprisefs::apps::Unlaunched {
        entry,
        digest: [0; 32],
        changed: false,
        builtin: false,
    };
    reprisefs::program::LauncherAsk::new(std::path::Path::new("calc.desktop"), &found, "xterm")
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
    use super::browse::Browsing;
    use crate::dialog::Kind;
    let teardowns = ["a Welcome panel", "the last output unplugged"];
    for teardown in teardowns {
        for (name, d) in every_dialog(&Harness::new()) {
            let mut h = Harness::new();
            let o = h.output("TEST-1", 1024, 768);
            let reply = match d.form().map(|f| &f.kind) {
                Some(Kind::Location(id)) => Some(crate::location::wait_on(&mut h.state, id)),
                _ => None,
            };
            h.state.open_dialog(d);
            let over = h.state.dialogs.views.last().expect("the box").id;
            h.state.browse_started(Browsing {
                pid: Some(0x7EAD_0100),
                over,
                pidfd: None,
            });
            if teardown == teardowns[0] {
                h.state
                    .open_dialog(Dialog::log_off(Leave::SwitchUser { live: false }));
            } else {
                h.state.scene.remove_output(&o);
                h.state.output_removed(&o);
            }
            assert!(
                h.state.dialog_index(over).is_none(),
                "{name} under {teardown}: closed"
            );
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
    const ALT: u32 = 56;
    const F4: u32 = 62;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let alt_f4 = |h: &mut Harness| {
        h.key(ALT, true);
        h.key(F4, true);
        h.key(F4, false);
        h.key(ALT, false);
    };
    h.state
        .open_dialog(Dialog::error("Run", "Not found.".into()));
    alt_f4(&mut h);
    assert!(h.state.dialogs.views.is_empty(), "the error box closes");
    h.state.open_dialog(Dialog::run(&["notepad".into()]));
    alt_f4(&mut h);
    assert!(
        h.state.dialogs.views.is_empty(),
        "Run closes instead of dropping its list"
    );
}

#[test]
fn ctrl_tab_moves_a_dialogs_focus_as_tab_does() {
    use crate::dialogview::DialogKey;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state
        .open_dialog(Dialog::end_program("foot", crate::hang::Proc::bare(4321)));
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
    let tab = |mods| DialogKey {
        syms: vec![crate::keys::KEY_Tab],
        mods,
        edit: None,
    };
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
    assert_eq!(
        h.state.dialogs.held,
        std::slice::from_ref(&error),
        "held once"
    );
    h.state.close_dialog_at(0);
    let shown: Vec<_> = (h.state.dialogs.views.iter())
        .map(|v| v.dialog.identity())
        .collect();
    assert_eq!(shown, [error.identity()], "up once the panel closed");
    assert!(h.state.dialogs.held.is_empty());
}

#[test]
fn two_errors_with_one_title_both_show_and_one_error_twice_shows_once() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let title = "Error Deleting File or Folder";
    let denied = Dialog::error(title, "Access is denied.".into());
    let busy = Dialog::error(title, "The file is in use.".into());
    h.state.open_dialog(denied.clone());
    h.state.open_dialog(busy.clone());
    h.state.open_dialog(busy.clone());
    let texts: Vec<&str> = (h.state.dialogs.views.iter())
        .map(|v| v.dialog.text.as_str())
        .collect();
    assert_eq!(texts, [denied.text.as_str(), busy.text.as_str()]);
}

#[test]
fn a_browse_dialog_opens_over_run_on_runs_output_past_a_place_kept_on_another() {
    use super::browse::Browsing;
    const PID: i32 = 0x7EAD_0200;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let two = h.output("TEST-2", 1280, 1024);
    let area = h.state.usable_area(Some(&two));
    h.pointer_to(f64::from(area.x + 600), f64::from(area.y + 500));
    h.state.open_dialog(Dialog::run(&[]));
    let (run, r) = (h.state.dialogs.views[0].id, h.state.dialogs.views[0].rect());
    assert!(area.contains(r.x, r.y), "Run opens on TEST-2");
    let kept = repriseconf::filedialog::Geometry {
        at: Some((100, 100)),
        size: Some((600, 400)),
    };
    (h.state.wm.file_dialog.geometry).insert(crate::filedlggeom::OWN_APP.into(), kept);
    h.state.browse_started(Browsing {
        pid: Some(PID),
        over: run,
        pidfd: None,
    });
    let mut c = h.connect_as(PID);
    let tag = crate::window::FILE_DIALOG_TAG;
    let t = h.map_dialog(&mut c, crate::filedlggeom::OWN_APP, None, tag, (600, 400));
    let f = h.state.win(t.id).unwrap().frame_rect();
    let want = crate::window::centre_on(r, (f.width, f.height), area);
    assert_eq!((f.x, f.y), want, "centred over Run inside TEST-2");
}

#[test]
fn a_dialog_draws_no_composed_text_in_the_next_field() {
    use crate::dialog::{FormDialog, Kind, Placement, Style};
    use reprisekit::controls::form::{Control, Form, Item};
    use reprisekit::controls::updown::UpDown;
    for next in ["second", "count"] {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut m = h.connect();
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
        h.state.open_dialog(Dialog::new(
            "Fields",
            Style::Form(Box::new(form)),
            Placement::Center,
        ));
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
    use crate::dialog::{FormDialog, Kind, Placement, Style};
    use crate::dialogview::DialogKey;
    use reprisekit::controls::form::{Control, Form, Item};
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let form = Form::new(vec![Item::new(
        "field",
        Rect::new(0, 0, 100, 20),
        Control::Edit {
            edit: crate::textedit::TextEdit::new(String::new(), false),
            first: std::cell::Cell::new(0),
            enabled: true,
        },
    )]);
    let form = FormDialog::from_client((120, 40), form, Kind::EndSession);
    h.state.open_dialog(Dialog::new(
        "Paste",
        Style::Form(Box::new(form)),
        Placement::Center,
    ));
    h.state.clip_copy("own");
    h.state.dialog_key(&DialogKey {
        syms: vec![crate::keys::KEY_v],
        mods: crate::keys::MOD_CTRL,
        edit: Some(crate::textedit::EditKey::Paste),
    });
    let d = &h.state.dialogs.views.last().expect("the box").dialog;
    let Style::Form(f) = &d.style else {
        unreachable!("a form dialog")
    };
    assert_eq!(f.form.edit_text("field"), "own");
}

/// A press on Run's caption, close box or ? box while the typed folder is still being read: the
/// press still drags or holds its box, the listing that lands after leaves the list shut, and the
/// next key opens it.
#[test]
fn a_press_on_runs_caption_or_its_boxes_while_its_folder_reads_keeps_the_late_list_shut() {
    use crate::dialog::DialogHit;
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
            DialogHit::Close => d.caption_box.holding(),
            _ => d.help_box.holding(),
        };
        assert!(held, "a press on {hit:?} drags Run or holds its box");
        let entries = ["Documents", "Downloads"]
            .map(|n| Entry {
                name: n.into(),
                dir: true,
            })
            .to_vec();
        let (pc, e) = d.completion().unwrap();
        pc.set_listing(e, &want, entries);
        assert!(
            !pc.is_open(),
            "a press on {hit:?}: the listing that lands leaves the list shut"
        );
        d.key(Key::Edit(EditKey::Insert("w".into())));
        assert_eq!(
            d.completion().unwrap().0.rows(),
            ["Downloads/"],
            "a press on {hit:?}: the next key opens the list"
        );
    }
}

#[test]
fn the_switcher_unlights_the_run_field_until_it_closes_and_a_picked_window_keeps_it_unlit() {
    use crate::compositor::State;
    const ESC: u32 = 1;
    const TAB: u32 = 15;
    const A: u32 = 30;
    const SHIFT: u32 = 42;
    const ALT: u32 = 56;
    const HOME: u32 = 102;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.a", 300, 200);
    h.map_toplevel(&mut c, "test.b", 300, 200);
    h.dispatch();
    h.state.open_dialog(Dialog::run(&[]));
    let keyed = |s: &State| s.dialogs.views.last().is_some_and(|v| v.keyed);
    h.until("drawn with the keyboard", keyed);
    for (code, pressed) in [(A, true), (A, false), (SHIFT, true), (HOME, true)] {
        h.key(code, pressed);
    }
    h.key(HOME, false);
    h.key(SHIFT, false);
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
            v.dialog.lit(),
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

    h.key(ALT, true);
    h.key(TAB, true);
    h.key(TAB, false);
    assert!(h.state.switcher.is_open());
    h.until("drawn unlit under the switcher", |s| !keyed(s));
    assert!(!lit(&h.state), "under the switcher the field draws unlit");
    assert!(h.state.dialog_has_keyboard(), "Run keeps the keyboard");
    h.key(ESC, true);
    h.key(ESC, false);
    h.key(ALT, false);
    assert!(!h.state.switcher.is_open());
    h.until("lit again once the switcher closes unpicked", keyed);
    assert!(lit(&h.state), "and lit again once it closes");

    h.key(ALT, true);
    h.key(TAB, true);
    h.key(TAB, false);
    h.key(ALT, false);
    assert!(h.state.focused.is_some(), "the release picks a window");
    h.until("drawn unlit under the window", |s| !keyed(s));
    assert!(!lit(&h.state), "a picked window leaves it unlit");
    assert_eq!(selected(&h.state), "a", "the selection waits");
}

#[test]
fn runs_list_on_the_taskbar_opens_eight_rows_over_its_field_past_the_box_and_takes_clicks() {
    use crate::dialog::DialogHit;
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
    let combo = |d: &Dialog| match &d
        .form()
        .unwrap()
        .form
        .item(reprisekit::controls::dlgtemplate::FIELD_IDS[1])
        .unwrap()
        .control
    {
        reprisekit::controls::form::Control::Combo(c) => c.clone(),
        _ => unreachable!("the field is a combo"),
    };
    let theme = &h.state.config.theme;
    let cm = theme.look.controls_at_100().grown(theme.text);
    let drop = reprisekit::controls::combo::layout(&combo(&v.dialog), field, &cm).drop;
    h.click(
        f64::from(vx + drop.x + drop.width / 2),
        f64::from(vy + drop.y + drop.height / 2),
    );
    let v = &h.state.dialogs.views[0];
    let row = combo(&v.dialog).row_h(&cm);
    let theme = reprisekit::theme::Theme::default();
    let text = reprisekit::text::TextRenderer::load(&theme.fonts);
    let (_, list) = crate::dialog::draw_drop(&theme, &text, &v.dialog).expect("a list");
    let high = 8 * row + 2;
    assert_eq!(
        list,
        Rect::new(field.x, field.y - high, field.width, high),
        "eight rows over the field"
    );
    assert!(list.y < 0, "the list reaches past the box's top");
    let (x, y) = (
        f64::from(vx + list.x + 10),
        f64::from(vy + list.y + 1 + row + row / 2),
    );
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
    assert_eq!(
        (combo(d).open, d.field_edit().unwrap().text()),
        (None, "cmd1")
    );
}

#[test]
fn runs_list_widened_for_a_long_command_stays_on_the_output_at_its_right_edge() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    let long = "explorer /home/user/a/folder/with/a/rather/long/path/in/it/too";
    h.state
        .open_dialog(Dialog::run(&[long.into(), "notepad".into()]));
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
    assert!(list.width > field.width, "the long command widens the list");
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
        "ask_mount",
        "ask_remove_from_start",
        "ask_remove_pin",
        "ask_remove_uninstalled",
        "file_gone",
        "ask_launcher",
        "ask_undo_erase",
        "error",
        "notice",
        "power_anyway",
        "run_not_found",
        "run_other_computer",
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
        let want = if boxes.contains(&name) {
            Role::AlertDialog
        } else {
            Role::Dialog
        };
        assert_eq!(role, want, "{name}");
    }
}

/// A Glass Run box with the keyboard pulses its default button, so its draws keep a timer for
/// the next frame; once the keyboard leaves, it draws still and the timer goes.
#[test]
fn only_a_dialog_with_the_keyboard_keeps_a_timer_for_its_moving_parts() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.open_dialog(Dialog::run(&[]));
    h.state.dialogs.active = true;
    h.state.redraw_dialog(0);
    assert!(
        h.state.dialogs.motion.is_some(),
        "the default button pulses"
    );
    h.state.dialogs.active = false;
    h.state.redraw_dialog(0);
    assert!(
        h.state.dialogs.motion.is_none(),
        "a dialog without the keyboard keeps still"
    );
}

/// A Glass Run box whose pulse came to rest keeps no timer; the pointer moving over it starts
/// the pulse again, and so does the keyboard coming back.
#[test]
fn a_rested_dialog_pulse_keeps_no_timer_until_input_or_focus_stirs_it() {
    use reprisekit::anim::Pulse;
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.open_dialog(Dialog::run(&[]));
    h.state.dialogs.active = true;
    let idle = std::time::Duration::from_secs(60);
    h.state.dialogs.epoch = Some(
        std::time::Instant::now()
            .checked_sub(idle)
            .expect("a minute of uptime"),
    );
    h.state.dialogs.views[0].pulse = Some(Pulse::new(std::time::Duration::ZERO));
    h.state.redraw_dialog(0);
    assert!(
        h.state.dialogs.motion.is_none(),
        "a rested pulse keeps no timer"
    );
    assert!(h.state.dialogs.views[0].rests);

    h.state.dialog_hover(Some((0, None)));
    assert!(
        h.state.dialogs.motion.is_some(),
        "the pointer over it stirs it"
    );
    assert!(!h.state.dialogs.views[0].rests);

    h.state.dialogs.views[0].pulse = Some(Pulse::new(std::time::Duration::ZERO));
    h.state.redraw_dialog(0);
    assert!(h.state.dialogs.motion.is_none(), "rested again");
    h.state.dialogs.active = false;
    h.state.redraw_dialog(0);
    assert_eq!(
        h.state.dialogs.views[0].pulse, None,
        "no pulse without the keyboard"
    );
    h.state.dialogs.active = true;
    h.state.redraw_dialog(0);
    assert!(
        h.state.dialogs.motion.is_some(),
        "the keyboard back starts a new pulse"
    );
}

#[test]
fn under_reduce_motion_a_dialog_with_the_keyboard_keeps_no_timer() {
    let config = crate::config::Config::parse(
        "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n",
    )
    .unwrap();
    let mut h = Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.open_dialog(Dialog::run(&[]));
    h.state.dialogs.active = true;
    h.state.redraw_dialog(0);
    assert!(
        h.state.dialogs.motion.is_none(),
        "the default button keeps still"
    );
}

/// Under the lock or with its output dark, the dialog with the keyboard draws still; unlock and
/// wake draw it again, so it pulses at once.
#[test]
fn a_dialog_with_the_keyboard_keeps_still_locked_on_a_dark_output_or_with_the_seat_away() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = Harness::with_config(config);
    let o = h.output("TEST-1", 1024, 768);
    h.state.test_power.push((o, true));
    h.state.open_dialog(Dialog::run(&[]));
    h.state.dialogs.active = true;
    h.state.redraw_dialog(0);
    assert!(
        h.state.dialogs.motion.is_some(),
        "the default button pulses"
    );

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
}

#[test]
fn meta_l_and_a_key_under_a_held_alt_underline_a_dialog() {
    use crate::dialogview::DialogKey;
    use crate::keys::{KEY_Meta_L, MOD_SHIFT};
    const ALT: u32 = 56;
    const X: u32 = 45;
    let underlined = |h: &Harness| h.state.dialogs.views.last().expect("the box").cues.keys;
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.click(500.0, 300.0);
    h.state
        .open_dialog(Dialog::error("Run", "Not found.".into()));
    assert!(!underlined(&h), "opened after a click");
    h.state.dialog_key(&DialogKey {
        syms: vec![KEY_Meta_L],
        mods: MOD_SHIFT,
        edit: None,
    });
    assert!(
        underlined(&h),
        "Meta_L, the Alt key under Shift, brings them out"
    );
    h.state.close_dialog_at(0);
    h.key(ALT, true);
    h.click(500.0, 300.0);
    h.state
        .open_dialog(Dialog::error("Run", "Not found.".into()));
    assert!(!underlined(&h), "opened after a click with Alt held");
    h.key(X, true);
    h.key(X, false);
    h.dispatch();
    assert!(underlined(&h), "a key under the held Alt brings them out");
    h.key(ALT, false);
}
