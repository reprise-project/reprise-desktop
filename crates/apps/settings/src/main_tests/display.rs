use super::*;
use repriseapp::heads::{TrialAsk, TrialEnd};
use reprisekit::tr;

/// DP-1 listed with a smaller resolution picked, Apply or OK pressed
/// and taken, so the question is up.
fn question_up(tag: &str, press: displayhost::Press) -> (SettingsApp, Ctx) {
    let mut app = app(tag);
    let mut ctx = test_ctx();
    raise_question(&mut app, &mut ctx, press);
    (app, ctx)
}

fn raise_question(app: &mut SettingsApp, ctx: &mut Ctx, press: displayhost::Press) {
    app.event(
        MAIN,
        Event::Heads(vec![displaypage::test_head("DP-1")]),
        ctx,
    );
    app.display.model.pick_resolution(1);
    app.start_display(press, &mut ctx.heads);
    let asked = ctx.heads.take();
    assert_eq!(asked.len(), 1, "the mode is asked for");
    let r = app.event(
        MAIN,
        Event::HeadsApplied {
            serial: asked[0].0,
            ok: true,
        },
        ctx,
    );
    assert!(r.tick, "the countdown runs on the main window's ticks");
    assert!(
        app.children()
            .iter()
            .any(|c| c.id == displayhost::MONITOR_WIN),
        "Monitor Settings is up"
    );
}

#[test]
fn an_error_stays_over_the_window_it_was_raised_over() {
    let mut app = app("error-parent");
    let mut ctx = test_ctx();
    app.fail("The first problem.");
    let first = app.error.win().expect("the error is up");
    raise_question(&mut app, &mut ctx, displayhost::Press::Apply);
    assert_eq!(
        app.parent(first),
        Some(MAIN),
        "the question mapping later leaves the error over the sheet"
    );
    app.fail("The second problem.");
    app.error.close();
    let second = app.error.win().expect("the second error is up");
    assert_eq!(
        app.parent(second),
        Some(displayhost::MONITOR_WIN),
        "an error raised under the question covers it"
    );
}

#[test]
fn rereading_the_display_files_takes_their_layouts_and_profiles() {
    let mut app = app("display-reread");
    app.display.layouts = tmp("display-reread-state").join("displays.toml");
    assert!(!app.display.model.layouts_saved);
    let config = "[[outputs]]\nname = \"DP-1\"\nicc_profile = \"/p/a.icc\"\n";
    std::fs::write(&app.path, config).unwrap();
    app.config_changed();
    std::fs::write(&app.display.layouts, "").unwrap();
    app.reread_display_files();
    assert!(app.display.model.layouts_saved);
    assert_eq!(
        app.display.model.profile_of("DP-1"),
        Some(&std::path::PathBuf::from("/p/a.icc"))
    );
}

#[test]
fn apply_greys_once_a_profile_pick_is_written() {
    let mut app = app("profile-apply");
    let mut ctx = test_ctx();
    app.event(
        MAIN,
        Event::Heads(vec![displaypage::test_head("DP-1")]),
        &mut ctx,
    );
    let srgb = reprisefs::icc::Listed {
        path: "/p/srgb.icc".into(),
        name: "sRGB".into(),
    };
    app.display.model.set_profiles(vec![srgb], Vec::new());
    app.display.model.pick_profile(1);
    app.sync_apply();
    let lit = |app: &SettingsApp| match &app.sheet.pages[0].item(propsheet::APPLY).unwrap().control
    {
        form::Control::Button { enabled, .. } => *enabled,
        c => panic!("Apply is a button, not {c:?}"),
    };
    assert!(lit(&app));
    assert!(app.apply());
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert!(!lit(&app), "the pick is written");
}

#[test]
fn the_questions_close_box_puts_the_old_mode_back_and_keeps_the_sheet() {
    let (mut app, mut ctx) = question_up("question-close", displayhost::Press::Apply);
    ctx.heads.take_trial();
    let r = app.event(displayhost::MONITOR_WIN, Event::CloseRequest, &mut ctx);
    assert!(!r.quit);
    assert!(app.display.flow.question.is_none());
    assert!(ctx.heads.take().is_empty(), "the compositor puts it back");
    assert_eq!(ctx.heads.take_trial(), [TrialAsk::Revert]);
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Reverted), &mut ctx);
    assert!(!r.quit, "the sheet stays open after the put-back");
    assert!(!app.path.exists(), "nothing written");
}

#[test]
fn yes_after_the_compositor_put_the_mode_back_writes_nothing() {
    let (mut app, mut ctx) = question_up("question-late-yes", displayhost::Press::Ok);
    let effects = app.display.flow.answer(true, &mut ctx.heads);
    let r = app.display_effects(effects);
    assert!(!r.quit, "OK waits for the trial's end");
    assert_eq!(ctx.heads.take_trial().last(), Some(&TrialAsk::Keep));
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Reverted), &mut ctx);
    assert!(r.quit, "OK closes the sheet as after No");
    assert!(!app.path.exists(), "nothing written");
}

#[test]
fn a_trial_the_compositor_put_back_takes_the_question_down_unanswered() {
    let (mut app, mut ctx) = question_up("question-timeout", displayhost::Press::Apply);
    ctx.heads.take_trial();
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Reverted), &mut ctx);
    assert!(r.redraw_all && !r.quit);
    assert!(
        !(app.children().iter()).any(|c| c.id == displayhost::MONITOR_WIN),
        "Monitor Settings is gone"
    );
    assert!(ctx.heads.take_trial().is_empty(), "nothing left to revert");
    assert!(!app.path.exists(), "nothing written");
    assert!(apply_lit(&app), "the picks can be applied again");
}

#[test]
fn yes_after_ok_writes_the_output_and_quits() {
    let (mut app, mut ctx) = question_up("question-yes", displayhost::Press::Ok);
    let q = app.display.flow.question.as_ref().expect("the question");
    let yes = q.dialog.form.item(monitordlg::YES).expect("a Yes button");
    let r = yes.placed(&ctx.forms().controls());
    let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
    let mods = Mods::default();
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods,
    };
    let release = PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods,
    };
    let win = displayhost::MONITOR_WIN;
    assert!(!app.event(win, Event::Pointer(press), &mut ctx).quit);
    assert!(!app.event(win, Event::Pointer(release), &mut ctx).quit);
    assert_eq!(ctx.heads.take_trial().last(), Some(&TrialAsk::Keep));
    assert!(
        !(app.children().iter()).any(|c| c.id == displayhost::MONITOR_WIN),
        "the question closes at Yes"
    );
    assert!(
        !app.path.exists(),
        "written once the compositor kept the trial"
    );
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), &mut ctx);
    assert!(r.quit);
    let text = std::fs::read_to_string(&app.path).expect("config written");
    assert!(
        text.contains("name = \"DP-1\"") && text.contains("mode = \"1280x720@60\""),
        "DP-1's [[outputs]] entry has the new mode: {text}"
    );
}

/// Two outputs side by side; the second dragged under the first and
/// made the primary one. Apply sends the primary to the desktop at once
/// and asks for both places in one request; Yes writes both.
#[test]
fn a_kept_arrangement_writes_every_place_and_the_primary() {
    let mut app = app("arrangement");
    let mut ctx = test_ctx();
    let mut b = displaypage::test_head("HDMI-A-1");
    b.position = (1920, 0);
    app.event(
        MAIN,
        Event::Heads(vec![displaypage::test_head("DP-1"), b]),
        &mut ctx,
    );
    let mut well = reprisekit::controls::arrange::Arrange::new(app.display.model.tiles(), 1);
    well.tiles[1].pos = (0, 1080);
    app.display.model.set_arrangement(&well);
    app.display.model.make_primary();
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert_eq!(app.display.sent_primary.as_deref(), Some("HDMI-A-1"));
    let asked = ctx.heads.take();
    assert_eq!(asked.len(), 1, "one request");
    let places: Vec<_> = asked[0]
        .1
        .iter()
        .map(|(n, c)| (n.as_str(), c.position))
        .collect();
    assert_eq!(
        places,
        vec![("DP-1", Some((0, 0))), ("HDMI-A-1", Some((0, 1080)))]
    );
    app.event(
        MAIN,
        Event::HeadsApplied {
            serial: asked[0].0,
            ok: true,
        },
        &mut ctx,
    );
    app.display.flow.answer(true, &mut ctx.heads);
    app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), &mut ctx);
    let text = std::fs::read_to_string(&app.path).unwrap();
    assert_eq!(
        outputwrite::read_primary(&text),
        None,
        "the primary lives in the saved layout"
    );
    assert!(
        text.contains("position = [0, 0]") && text.contains("position = [0, 1080]"),
        "{text}"
    );
}

/// Whether Apply is lit on the Display page.
fn apply_lit(app: &SettingsApp) -> bool {
    let page = &app.sheet.pages[Page::Display.index()];
    match page.item(propsheet::APPLY).map(|i| &i.control) {
        Some(form::Control::Button { enabled, .. }) => *enabled,
        _ => panic!("Apply is a button"),
    }
}

#[test]
fn ok_waits_for_the_primary_call_and_a_failed_one_keeps_the_sheet_with_a_box() {
    let mut app = app("primary-pending");
    let mut ctx = test_ctx();
    let heads = vec![
        displaypage::test_head("DP-1"),
        displaypage::test_head("HDMI-A-1"),
    ];
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    let mut well = reprisekit::controls::arrange::Arrange::new(app.display.model.tiles(), 1);
    well.tiles[1].pos = (0, 1080);
    app.display.model.set_arrangement(&well);
    app.display.model.make_primary();
    let r = app.start_display(displayhost::Press::Ok, &mut ctx.heads);
    assert!(!r.quit);
    assert_eq!(app.display.sent_primary.as_deref(), Some("HDMI-A-1"));
    let asked = ctx.heads.take();
    let r = app.event(
        MAIN,
        Event::HeadsApplied {
            serial: asked[0].0,
            ok: true,
        },
        &mut ctx,
    );
    assert!(!r.quit);
    app.display.flow.answer(true, &mut ctx.heads);
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), &mut ctx);
    assert!(!r.quit, "OK waits for the primary call");
    assert!(app.display.quit_after_primary);
    assert_eq!(app.primary_done(), None, "still running");
    app.display.model.pick_orientation(1);
    assert!(app.dirty());
    app.sync_apply();
    assert!(!apply_lit(&app), "Apply greyed while it runs");
    assert_ne!(
        app.sheet.key(form::Key::Escape, None),
        reprisekit::controls::propsheet::Event::Cancel,
        "Escape keeps the edit made while it runs"
    );

    let answer = app.display.primary_answer.take().unwrap();
    answer.send(Err("refused".into())).unwrap();
    assert_eq!(app.primary_done(), Some(false), "the sheet stays");
    let text = app.error.shown().map(|b| b.fields.text.clone());
    assert_eq!(text.as_deref(), Some("refused"));
    assert!(app.display.primary_job.is_none());
    assert!(apply_lit(&app), "Apply lights once the call ended");
}

/// The shown display's primary check as (checked, enabled).
fn primary_check(app: &SettingsApp) -> (bool, bool) {
    let page = &app.sheet.pages[Page::Display.index()];
    match page.item(displaypage::PRIMARY).map(|i| &i.control) {
        Some(form::Control::Check {
            checked, enabled, ..
        }) => (*checked, *enabled),
        _ => panic!("the primary control is a check box"),
    }
}

/// Drops the Orientation list on the open Display page.
fn drop_orientation(app: &mut SettingsApp) {
    let page = &mut app.sheet.pages[Page::Display.index()];
    match page
        .item_mut(displaypage::ORIENTATION)
        .map(|i| &mut i.control)
    {
        Some(form::Control::Combo(c)) => assert!(c.toggle()),
        _ => panic!("orientation is a combo box"),
    }
    assert!(app.sheet.open().popup_open());
}

#[test]
fn an_error_box_closes_the_open_combo_list_under_it() {
    let mut app = app("error-closes-list");
    let mut ctx = test_ctx();
    app.sheet.tabs.open = Page::Display.index();
    app.event(
        MAIN,
        Event::Heads(vec![displaypage::test_head("DP-1")]),
        &mut ctx,
    );
    drop_orientation(&mut app);
    fail_under_box(&mut app, &ctx, "refused");
    assert!(!app.sheet.open().popup_open());
}

#[test]
fn an_error_box_closes_the_combo_list_open_on_the_add_layout_dialog() {
    let mut app = app("error-closes-dialog-list");
    let ctx = test_ctx();
    let mut d = layoutdlg::LayoutDialog::new(&app.xkb);
    match d.form.item_mut(layoutdlg::LAYOUT).map(|i| &mut i.control) {
        Some(form::Control::Combo(c)) => assert!(c.toggle()),
        _ => panic!("the layout is a combo box"),
    }
    assert!(d.form.popup_open());
    app.add_layout = Some(d);
    fail_under_box(&mut app, &ctx, "refused");
    let d = app.add_layout.as_ref().expect("the dialog stays up");
    assert!(!d.form.popup_open());
}

#[test]
fn a_refused_primary_puts_the_check_back_on_the_running_display() {
    let mut app = app("primary-refused");
    let mut ctx = test_ctx();
    let heads = vec![
        displaypage::test_head("DP-1"),
        displaypage::test_head("HDMI-A-1"),
    ];
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    app.display.model.pick_monitor(1);
    app.display.model.make_primary();
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert_eq!(app.display.sent_primary.as_deref(), Some("HDMI-A-1"));
    app.display_changed();
    assert_eq!(
        primary_check(&app),
        (true, false),
        "HDMI-A-1 ticked while it runs"
    );

    let answer = app.display.primary_answer.take().unwrap();
    answer.send(Err("refused".into())).unwrap();
    assert_eq!(app.primary_done(), Some(false));
    assert!(app.error.is_shown(), "the error box is up");
    assert_eq!(
        app.display.model.primary_index(),
        Some(0),
        "DP-1 is the primary again"
    );
    assert_eq!(
        primary_check(&app),
        (false, true),
        "HDMI-A-1 can be made primary again"
    );
    assert!(!app.dirty(), "nothing is left to apply");
}

#[test]
fn a_refused_vrr_on_ok_says_so_and_keeps_the_sheet() {
    let mut app = app("vrr-refused");
    let mut ctx = test_ctx();
    // The test output supports VRR and runs without it.
    app.event(
        MAIN,
        Event::Heads(vec![displaypage::test_head("DP-1")]),
        &mut ctx,
    );
    app.display
        .model
        .set_vrr(repriseconf::config::VrrPolicy::On);
    let r = app.start_display(displayhost::Press::Ok, &mut ctx.heads);
    assert!(!r.quit, "waits for the answer");
    let asked = ctx.heads.take();
    assert_eq!(asked.len(), 1, "only VRR is asked for");
    let r = app.event(
        MAIN,
        Event::HeadsApplied {
            serial: asked[0].0,
            ok: false,
        },
        &mut ctx,
    );
    assert!(!r.quit, "the sheet stays open");
    let text = app.error.shown().map(|b| b.fields.text.clone());
    assert_eq!(
        text.as_deref(),
        Some(tr!("displayflow-this-monitor-did-not-accept-variable").as_str())
    );
    assert!(
        app.children().iter().any(|c| app.error.owns(c.id)),
        "the error box is up"
    );
    assert_eq!(
        app.display.model.pick().unwrap().vrr,
        repriseconf::config::VrrPolicy::Off,
        "the combo goes back to Off"
    );
}

/// displays.toml holding one layout for `heads`, saved under `config`'s `[[outputs]]`: each
/// head on as `on` has it, `primary` the one marked primary.
fn saved_layout(
    heads: &[repriseapp::heads::Head],
    config: &str,
    on: &[bool],
    primary: usize,
) -> String {
    use repriseconf::displays::{Layout, Layouts, Monitor, MonitorLayout, monitor_ids};
    let monitors: Vec<Monitor> = (heads.iter())
        .map(|h| Monitor {
            connector: &h.name,
            make: &h.make,
            model: &h.model,
            serial: &h.serial,
        })
        .collect();
    let ids = monitor_ids(&monitors);
    let (parsed, _) = repriseconf::config::Config::parse_lenient(config).unwrap();
    let seen = repriseconf::displays::outputs_fingerprint(&parsed.outputs);
    let pair = (ids.into_iter().zip(heads).enumerate())
        .map(|(i, (id, h))| {
            let m = MonitorLayout {
                enabled: on[i],
                mode: None,
                position: h.position,
                scale: 1.0,
                transform: repriseconf::config::Transform::Normal,
                primary: i == primary,
            };
            (id, m)
        })
        .collect();
    let mut layouts = Layouts::parse("");
    layouts.put(Layout::new(pair), &seen, &seen);
    layouts.render()
}

/// After Only 2 the display switcher saved HDMI-A-1 as the pair's primary while config.toml
/// marks DP-1: the page ticks HDMI-A-1, and its Extend puts HDMI-A-1 on the left.
#[test]
fn the_page_takes_the_primary_from_the_saved_layout_over_config() {
    let mut app = app("primary-from-layout");
    let mut ctx = test_ctx();
    let config = "[[outputs]]\nname = \"DP-1\"\nprimary = true\n";
    std::fs::write(&app.path, config).unwrap();
    app.config_changed();
    let mut off = displaypage::test_head("DP-1");
    off.enabled = false;
    off.current = None;
    let heads = vec![off, displaypage::test_head("HDMI-A-1")];
    app.display.layouts = app.path.with_file_name("displays.toml");
    let text = saved_layout(&heads, config, &[false, true], 1);
    std::fs::write(&app.display.layouts, text).unwrap();
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    let d = &mut app.display.model;
    assert_eq!(d.heads()[d.primary_index().unwrap()].name, "HDMI-A-1");
    d.pick_projection(0);
    let places: Vec<_> = (d.changes().unwrap().set.iter())
        .map(|(n, c)| (n.clone(), c.position))
        .collect();
    assert_eq!(
        places,
        [
            ("DP-1".to_string(), Some((1920, 0))),
            ("HDMI-A-1".to_string(), Some((0, 0)))
        ]
    );
}

/// HDMI-A-1 runs as the primary, which the pair's saved layout marks, and HDMI-A-1 moved under
/// DP-1 is kept with Yes. That writes both places to config.toml, which leaves the layout behind
/// until the compositor saves it again. Returns the heads as they were before the move.
fn keep_an_arrangement(app: &mut SettingsApp, ctx: &mut Ctx) -> Vec<repriseapp::heads::Head> {
    app.display.layouts = app.path.with_file_name("displays.toml");
    let mut b = displaypage::test_head("HDMI-A-1");
    b.position = (1920, 0);
    let heads = vec![displaypage::test_head("DP-1"), b];
    let text = saved_layout(&heads, "", &[true, true], 1);
    std::fs::write(&app.display.layouts, text).unwrap();
    app.event(MAIN, Event::Heads(heads.clone()), ctx);
    app.display.model.pick_monitor(1);
    app.display_changed();
    assert_eq!(
        primary_check(app),
        (true, false),
        "HDMI-A-1 runs as the primary"
    );

    let mut well = reprisekit::controls::arrange::Arrange::new(app.display.model.tiles(), 1);
    well.tiles[1].pos = (0, 1080);
    app.display.model.set_arrangement(&well);
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    let asked = ctx.heads.take();
    app.event(
        MAIN,
        Event::HeadsApplied {
            serial: asked[0].0,
            ok: true,
        },
        ctx,
    );
    app.display.flow.answer(true, &mut ctx.heads);
    app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), ctx);
    app.config_changed();
    assert_eq!(
        primary_check(app),
        (true, false),
        "HDMI-A-1 stays ticked after Yes"
    );
    heads
}

/// While the layout is behind the page keeps HDMI-A-1 ticked and DP-1's box free, then it takes
/// the primary the layout saved under the new places marks.
#[test]
fn a_kept_arrangement_keeps_the_running_primary_until_the_layout_is_saved_again() {
    let mut app = app("kept-primary");
    let mut ctx = test_ctx();
    let heads = keep_an_arrangement(&mut app, &mut ctx);
    app.display.model.pick_monitor(0);
    app.display_changed();
    assert_eq!(
        primary_check(&app),
        (false, true),
        "DP-1 can be made primary"
    );

    let config = std::fs::read_to_string(&app.path).unwrap();
    let mut moved = heads;
    moved[1].position = (0, 1080);
    let text = saved_layout(&moved, &config, &[true, true], 0);
    std::fs::write(&app.display.layouts, text).unwrap();
    app.layouts_touched
        .store(true, std::sync::atomic::Ordering::Release);
    app.wake();
    assert_eq!(
        primary_check(&app),
        (true, false),
        "DP-1 is ticked once the layout saved after Yes marks it"
    );
}

/// A primary refused while the layout is behind puts the check back on HDMI-A-1, the one that
/// runs.
#[test]
fn a_refused_primary_after_a_kept_arrangement_goes_back_to_the_running_one() {
    let mut app = app("kept-primary-refused");
    let mut ctx = test_ctx();
    keep_an_arrangement(&mut app, &mut ctx);
    app.display.model.pick_monitor(0);
    app.display.model.make_primary();
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert_eq!(app.display.sent_primary.as_deref(), Some("DP-1"));
    let answer = app.display.primary_answer.take().unwrap();
    answer.send(Err("refused".into())).unwrap();
    assert_eq!(app.primary_done(), Some(false));
    app.display_changed();
    assert_eq!(
        primary_check(&app),
        (false, true),
        "DP-1 can be made primary again"
    );
    let d = &mut app.display.model;
    assert_eq!(d.heads()[d.primary_index().unwrap()].name, "HDMI-A-1");
    assert_eq!(
        d.changes().and_then(|c| c.primary),
        None,
        "no primary is left to apply"
    );
}

/// A primary picked while the call for an earlier pick runs stays picked, and Apply still offers
/// it, when that call is refused.
#[test]
fn a_primary_picked_while_a_refused_one_runs_stays_picked() {
    let mut app = app("primary-picked-while-refused");
    let mut ctx = test_ctx();
    let mut b = displaypage::test_head("HDMI-A-1");
    b.position = (1920, 0);
    let mut c = displaypage::test_head("DP-3");
    c.position = (3840, 0);
    let heads = vec![displaypage::test_head("DP-1"), b, c];
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    app.display.model.pick_monitor(1);
    app.display.model.make_primary();
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert_eq!(app.display.sent_primary.as_deref(), Some("HDMI-A-1"));
    app.display.model.pick_monitor(2);
    app.display.model.make_primary();
    let answer = app.display.primary_answer.take().unwrap();
    answer.send(Err("refused".into())).unwrap();
    assert_eq!(app.primary_done(), Some(false));
    let d = &mut app.display.model;
    assert_eq!(d.heads()[d.primary_index().unwrap()].name, "DP-3");
    assert_eq!(
        d.changes().and_then(|c| c.primary).as_deref(),
        Some("DP-3"),
        "DP-3 is left to apply"
    );
}

/// config.toml marks HDMI-A-1 primary and the saved layouts, read first, are from before its last
/// edit: the page opens with HDMI-A-1 ticked, the primary the compositor takes from config.toml.
#[test]
fn the_page_opens_with_config_primary_while_the_layout_is_behind() {
    let mut app = app("behind-on-open");
    let mut ctx = test_ctx();
    let heads = vec![
        displaypage::test_head("DP-1"),
        displaypage::test_head("HDMI-A-1"),
    ];
    app.display.layouts = app.path.with_file_name("displays.toml");
    let text = saved_layout(&heads, "", &[true, true], 0);
    std::fs::write(&app.display.layouts, text).unwrap();
    app.reread_layouts();
    let config = "[[outputs]]\nname = \"HDMI-A-1\"\nprimary = true\n";
    std::fs::write(&app.path, config).unwrap();
    app.config_changed();
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    app.display.model.pick_monitor(1);
    app.display_changed();
    assert_eq!(primary_check(&app), (true, false), "HDMI-A-1 is ticked");
}

#[test]
fn extend_from_a_copy_runs_each_display_in_its_outputs_mode() {
    let mut app = app("extend-from-copy");
    let mut ctx = test_ctx();
    let config = "[[outputs]]\nname = \"HDMI-A-1\"\nmode = \"1920x1080@75\"\n";
    std::fs::write(&app.path, config).unwrap();
    app.config_changed();
    app.display.layouts = app.path.with_file_name("displays.toml");
    let copying = |name| {
        let mut h = displaypage::test_head(name);
        h.current = Some(2);
        h
    };
    let heads = vec![copying("DP-1"), copying("HDMI-A-1")];
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    let d = &mut app.display.model;
    d.pick_projection(0);
    let set: Vec<_> = (d.changes().unwrap().set.iter())
        .map(|(n, c)| (n.clone(), c.mode.map(|m| m.refresh_mhz), c.position))
        .collect();
    assert_eq!(
        set,
        [
            ("DP-1".to_string(), Some(60_000), Some((0, 0))),
            ("HDMI-A-1".to_string(), Some(75_000), Some((1920, 0)))
        ]
    );
}

/// At the default size in every look, with two displays listed, the scale warning and the
/// sensor note keep inside the page with room for a second line under the text size note.
#[test]
fn the_display_notes_show_whole_at_the_default_size_in_every_look() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut app = app(&format!("display-notes-{}", i.as_str()));
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        app.follow_text(&ctx);
        ctx.size = app.min_window();
        app.event(MAIN, Event::Resized, &mut ctx);
        let heads = vec![
            displaypage::test_head("eDP-1"),
            displaypage::test_head("DP-1"),
        ];
        app.event(MAIN, Event::Heads(heads), &mut ctx);
        app.open_page(Page::Display, None);
        app.display.model.sensor = Some(false);
        app.display_changed();
        let sensor = app.sheet.pages[Page::Display.index()].rect(displaypage::SENSOR_NOTE);
        app.display.model.pick_scale(4);
        app.display_changed();
        let warning = app.sheet.pages[Page::Display.index()].rect(displaypage::SCALE_NOTE);
        let page = app.sheet.layout(&ctx.text, ctx.theme.fonts.size_px).page;
        for (id, r) in [("sensor", sensor), ("warning", warning)] {
            let r = r.unwrap_or_else(|| panic!("{i:?}: the {id} note shows"));
            assert!(
                r.height >= 2 * reprisekit::classic::widgets::LINE_H,
                "{i:?}: the {id} note has room for two lines: {r:?}"
            );
            assert!(
                r.bottom() <= page.bottom() - 2,
                "{i:?}: the {id} note at {r:?} ends inside the page {page:?}"
            );
        }
    }
}
