use super::*;
use repriseapp::heads::{TrialAsk, TrialEnd};
use reprisekit::tr;

fn question_up(tag: &str, press: displayhost::Press) -> (SettingsApp, Ctx) {
    let mut app = app(tag);
    let mut ctx = test_ctx();
    raise_question(&mut app, &mut ctx, press);
    (app, ctx)
}

fn raise_question(app: &mut SettingsApp, ctx: &mut Ctx, press: displayhost::Press) {
    app.event(MAIN, Event::Heads(vec![displaypage::test_head("DP-1")]), ctx);
    app.display.model.pick_resolution(1);
    app.start_display(press, &mut ctx.heads);
    let asked = ctx.heads.take();
    assert_eq!(asked.len(), 1, "the mode is asked for");
    let r = app.event(MAIN, Event::HeadsApplied { serial: asked[0].0, ok: true }, ctx);
    assert!(r.tick, "the countdown runs on the main window's ticks");
    assert!(
        app.children(ctx).iter().any(|c| c.id == displayhost::MONITOR_WIN),
        "Display Settings is up"
    );
}

#[test]
fn a_reader_moves_the_focus_in_every_dialog() {
    let (mut a, ctx) = question_up("reader-dialogs", displayhost::Press::Apply);
    let mut press = |p: Page, id| {
        a.sheet_event(propsheet::Event::Page(p.index(), form::Event::Pressed(id)));
    };
    press(Page::Background, "background");
    press(Page::WindowRules, rulespage::ADD);
    press(Page::Keyboard, pages::KB_ADD);
    press(Page::Shortcuts, pages::SC_ADD);
    press(Page::StartMenu, menupage::ADD);
    press(Page::ScreenSaverLock, saverpage::SETTINGS);
    press(Page::FontsAndIcons, pages::FONT_BROWSE);
    press(Page::Privacy, pages::PASSWORD_PROMPTS);
    press(Page::Backup, pages::BACKUP_IMPORT);
    a.rename = Some(renamedlg::NameBox::new("Tools"));
    a.offer_startup(Vec::new());
    let up: Vec<WinId> = a.dialogs_up().collect();
    assert_eq!(up.len(), 12, "{up:?}");
    for win in up {
        let button = if win == displayhost::MONITOR_WIN { "Yes" } else { "Cancel" };
        assert!(repriseapp::reader_focus_for_tests(&mut a, win, button, &ctx), "{win:?}");
    }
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
    app.display.layouts = scratch("display-reread-state").join("displays.toml");
    assert!(!app.display.model.layouts_saved);
    let config = "[[outputs]]\nname = \"DP-1\"\nicc_profile = \"/p/a.icc\"\n";
    std::fs::write(&app.path, config).unwrap();
    app.config_changed();
    std::fs::write(&app.display.layouts, "").unwrap();
    app.reread_display_files();
    assert!(app.display.model.layouts_saved);
    assert_eq!(app.display.model.profile_of("DP-1"), Some(&std::path::PathBuf::from("/p/a.icc")));
}

#[test]
fn apply_greys_once_a_profile_and_a_touchscreen_pick_are_written() {
    let mut app = app("profile-apply");
    let mut ctx = test_ctx();
    app.event(MAIN, Event::Heads(vec![displaypage::test_head("DP-1")]), &mut ctx);
    let srgb = reprisefs::icc::Listed { path: "/p/srgb.icc".into(), name: "sRGB".into() };
    app.display.model.set_profiles(vec![srgb], Vec::new());
    app.display.model.pick_profile(1);
    app.display.model.touchscreens = vec!["ILITEK".into()];
    app.display.model.pick_touch(1);
    app.sync_apply();
    let lit = |app: &SettingsApp| app.sheet.pages[0].enabled(propsheet::APPLY).unwrap();
    assert!(lit(&app));
    assert!(app.apply());
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert!(!lit(&app));
    let config = std::fs::read_to_string(&app.path).unwrap();
    assert_eq!(outputwrite::touchscreens_in(&config)[0].output.as_deref(), Some("DP-1"));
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
    assert!(!r.quit);
    assert!(!app.path.exists());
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
    assert!(!app.path.exists());
}

#[test]
fn a_trial_the_compositor_put_back_takes_the_question_down_unanswered() {
    let (mut app, mut ctx) = question_up("question-timeout", displayhost::Press::Apply);
    ctx.heads.take_trial();
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Reverted), &mut ctx);
    assert!(r.redraw_all && !r.quit);
    assert!(!(app.children(&ctx).iter()).any(|c| c.id == displayhost::MONITOR_WIN));
    assert!(ctx.heads.take_trial().is_empty());
    assert!(!app.path.exists());
    assert!(apply_lit(&app));
}

#[test]
fn yes_after_ok_writes_the_output_and_quits() {
    let (mut app, mut ctx) = question_up("question-yes", displayhost::Press::Ok);
    let q = app.display.flow.question.as_ref().expect("the question");
    let yes = q.dialog.form.item(monitordlg::YES).expect("a Yes button");
    let r = yes.placed(&ctx.forms().controls());
    let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
    let mods = Mods::default();
    let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods };
    let release = PointerInput::Release { x, y, button: BTN_LEFT, mods };
    let win = displayhost::MONITOR_WIN;
    assert!(!app.event(win, Event::Pointer(press), &mut ctx).quit);
    assert!(!app.event(win, Event::Pointer(release), &mut ctx).quit);
    assert_eq!(ctx.heads.take_trial().last(), Some(&TrialAsk::Keep));
    assert!(!(app.children(&ctx).iter()).any(|c| c.id == displayhost::MONITOR_WIN));
    assert!(!app.path.exists(), "written once the compositor kept the trial");
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), &mut ctx);
    assert!(r.quit);
    let text = std::fs::read_to_string(&app.path).expect("config written");
    assert!(
        text.contains("name = \"DP-1\"") && text.contains("mode = \"1280x720@60\""),
        "DP-1's [[outputs]] entry has the new mode: {text}"
    );
}

#[test]
fn a_kept_arrangement_writes_every_place_and_the_primary() {
    let mut app = app("arrangement");
    let mut ctx = test_ctx();
    let mut b = displaypage::test_head("HDMI-A-1");
    b.position = (1920, 0);
    app.event(MAIN, Event::Heads(vec![displaypage::test_head("DP-1"), b]), &mut ctx);
    let mut well = reprisekit::controls::arrange::Arrange::new(app.display.model.tiles(), 1);
    well.tiles[1].pos = (0, 1080);
    app.display.model.set_arrangement(&well);
    app.display.model.make_primary();
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert_eq!(app.display.sent_primary.as_deref(), Some("HDMI-A-1"));
    let asked = ctx.heads.take();
    assert_eq!(asked.len(), 1);
    let places: Vec<_> = asked[0].1.iter().map(|(n, c)| (n.as_str(), c.position)).collect();
    assert_eq!(places, vec![("DP-1", Some((0, 0))), ("HDMI-A-1", Some((0, 1080)))]);
    app.event(MAIN, Event::HeadsApplied { serial: asked[0].0, ok: true }, &mut ctx);
    app.display.flow.answer(true, &mut ctx.heads);
    app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), &mut ctx);
    let text = std::fs::read_to_string(&app.path).unwrap();
    assert!(!text.contains("primary"), "the primary lives in the saved layout: {text}");
    assert!(text.contains("position = [0, 0]") && text.contains("position = [0, 1080]"), "{text}");
}

fn apply_lit(app: &SettingsApp) -> bool {
    let page = &app.sheet.pages[Page::Display.index()];
    page.enabled(propsheet::APPLY) == Some(true)
}

#[test]
fn ok_waits_for_the_primary_call_and_a_failed_one_keeps_the_sheet_with_a_box() {
    let mut app = app("primary-pending");
    let mut ctx = test_ctx();
    let heads = vec![displaypage::test_head("DP-1"), displaypage::test_head("HDMI-A-1")];
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    let mut well = reprisekit::controls::arrange::Arrange::new(app.display.model.tiles(), 1);
    well.tiles[1].pos = (0, 1080);
    app.display.model.set_arrangement(&well);
    app.display.model.make_primary();
    let r = app.start_display(displayhost::Press::Ok, &mut ctx.heads);
    assert!(!r.quit);
    assert_eq!(app.display.sent_primary.as_deref(), Some("HDMI-A-1"));
    let asked = ctx.heads.take();
    let r = app.event(MAIN, Event::HeadsApplied { serial: asked[0].0, ok: true }, &mut ctx);
    assert!(!r.quit);
    app.display.flow.answer(true, &mut ctx.heads);
    let r = app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), &mut ctx);
    assert!(!r.quit);
    assert!(app.display.quit_after_primary);
    assert_eq!(app.primary_done(), None, "still running");
    app.display.model.pick_orientation(1);
    assert!(app.dirty());
    app.sync_apply();
    assert!(!apply_lit(&app));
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
    assert!(apply_lit(&app));
}

/// (checked, enabled).
fn primary_check(app: &SettingsApp) -> (bool, bool) {
    let page = &app.sheet.pages[Page::Display.index()];
    match page.control(displaypage::PRIMARY) {
        Some(form::Control::Check { checked, enabled, .. }) => (*checked, *enabled),
        _ => panic!("the primary control is a check box"),
    }
}

fn drop_orientation(app: &mut SettingsApp) {
    let page = &mut app.sheet.pages[Page::Display.index()];
    let c = page.combo_mut(displaypage::ORIENTATION).unwrap();
    assert!(c.toggle());
    assert!(app.sheet.open().popup_open());
}

#[test]
fn an_error_box_closes_the_open_combo_list_under_it() {
    let mut app = app("error-closes-list");
    let mut ctx = test_ctx();
    app.sheet.tabs.open = Page::Display.index();
    app.event(MAIN, Event::Heads(vec![displaypage::test_head("DP-1")]), &mut ctx);
    drop_orientation(&mut app);
    fail_under_box(&mut app, &ctx, "refused");
    assert!(!app.sheet.open().popup_open());
}

#[test]
fn an_error_box_closes_the_combo_list_open_on_the_add_layout_dialog() {
    let mut app = app("error-closes-dialog-list");
    let ctx = test_ctx();
    let mut d = layoutdlg::LayoutDialog::new(&app.xkb);
    let c = d.form.combo_mut(layoutdlg::LAYOUT).unwrap();
    assert!(c.toggle());
    assert!(d.form.popup_open());
    app.add_layout = Some(d);
    fail_under_box(&mut app, &ctx, "refused");
    let d = app.add_layout.as_ref().expect("the dialog stays up");
    assert!(!d.form.popup_open());
}

#[test]
fn a_refused_primary_stays_picked_and_a_taken_one_leaves_a_later_pick_to_apply() {
    let mut app = app("primary-refused");
    let mut ctx = test_ctx();
    let heads = ["DP-1", "HDMI-A-1", "DP-3"].map(displaypage::test_head).to_vec();
    app.event(MAIN, Event::Heads(heads), &mut ctx);
    app.display.model.pick_monitor(1);
    app.display.model.make_primary();
    let answered = |app: &mut SettingsApp, answer| {
        let tx = app.display.primary_answer.take().expect("the primary is asked for");
        tx.send(answer).unwrap();
        assert_eq!(app.primary_done(), Some(false));
    };
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert_eq!(app.display.sent_primary.as_deref(), Some("HDMI-A-1"));
    assert!(!apply_lit(&app));
    answered(&mut app, Err("refused".into()));
    assert!(app.error.is_shown());
    app.display_changed();
    assert_eq!(primary_check(&app), (true, false), "HDMI-A-1 stays ticked");
    assert!(apply_lit(&app));

    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    app.display.model.pick_monitor(2);
    app.display.model.make_primary();
    answered(&mut app, Ok("HDMI-A-1".into()));
    let left = |app: &SettingsApp| app.display.model.changes().and_then(|c| c.primary);
    assert_eq!(left(&app).as_deref(), Some("DP-3"), "picked meanwhile");
    app.display.model.reset();
    assert_eq!(app.display.model.primary_index(), Some(1), "HDMI-A-1 is the saved one");
}

#[test]
fn a_profile_that_could_not_be_saved_stays_picked() {
    let mut app = app("profile-unsaved");
    let mut ctx = test_ctx();
    app.event(MAIN, Event::Heads(vec![displaypage::test_head("DP-1")]), &mut ctx);
    let profile = reprisefs::icc::Listed { path: "/p/a.icc".into(), name: "Alpha".into() };
    app.display.model.set_profiles(vec![profile], Vec::new());
    app.display.model.pick_profile(1);
    std::fs::write(&app.path, "[[[").unwrap();
    let r = app.start_display(displayhost::Press::Ok, &mut ctx.heads);
    assert!(!r.quit && app.error.is_shown());
    assert!(apply_lit(&app));
    std::fs::write(&app.path, "").unwrap();
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    assert!(!app.dirty() && !apply_lit(&app));
}

#[test]
fn a_refused_vrr_on_ok_says_so_and_keeps_the_sheet() {
    let mut app = app("vrr-refused");
    let mut ctx = test_ctx();
    // The test output supports VRR and runs without it.
    app.event(MAIN, Event::Heads(vec![displaypage::test_head("DP-1")]), &mut ctx);
    app.display.model.set_vrr(repriseconf::config::VrrPolicy::On);
    let r = app.start_display(displayhost::Press::Ok, &mut ctx.heads);
    assert!(!r.quit, "waits for the answer");
    let asked = ctx.heads.take();
    assert_eq!(asked.len(), 1, "only VRR is asked for");
    let r = app.event(MAIN, Event::HeadsApplied { serial: asked[0].0, ok: false }, &mut ctx);
    assert!(!r.quit);
    let text = app.error.shown().map(|b| b.fields.text.clone());
    assert_eq!(
        text.as_deref(),
        Some(tr!("displayflow-this-monitor-did-not-accept-variable").as_str())
    );
    assert!(app.children(&ctx).iter().any(|c| app.error.owns(c.id)));
    assert_eq!(app.display.model.pick().unwrap().vrr, repriseconf::config::VrrPolicy::Off);
}

/// One layout for `heads`, saved under `config`'s `[[outputs]]`, each head on as `on` has it.
fn saved_layout(
    heads: &[repriseapp::heads::Head],
    config: &str,
    on: &[bool],
    primary: usize,
) -> String {
    use repriseconf::displays::{Layout, Layouts, Monitor, MonitorLayout, monitor_ids};
    let monitors: Vec<Monitor> = (heads.iter())
        .map(|h| Monitor { connector: &h.name, make: &h.make, model: &h.model, serial: &h.serial })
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
    let places: Vec<_> =
        (d.changes().unwrap().set.iter()).map(|(n, c)| (n.clone(), c.position)).collect();
    assert_eq!(
        places,
        [("DP-1".to_string(), Some((1920, 0))), ("HDMI-A-1".to_string(), Some((0, 0)))]
    );
}

/// Yes writes both places to config.toml, which leaves the saved layout, where HDMI-A-1 is primary,
/// behind until the compositor saves it again. Returns the heads from before the move.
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
    assert_eq!(primary_check(app), (true, false), "HDMI-A-1 runs as the primary");

    let mut well = reprisekit::controls::arrange::Arrange::new(app.display.model.tiles(), 1);
    well.tiles[1].pos = (0, 1080);
    app.display.model.set_arrangement(&well);
    app.start_display(displayhost::Press::Apply, &mut ctx.heads);
    let asked = ctx.heads.take();
    app.event(MAIN, Event::HeadsApplied { serial: asked[0].0, ok: true }, ctx);
    app.display.flow.answer(true, &mut ctx.heads);
    app.event(MAIN, Event::TrialEnded(TrialEnd::Kept), ctx);
    app.config_changed();
    assert_eq!(primary_check(app), (true, false), "HDMI-A-1 stays ticked after Yes");
    heads
}

#[test]
fn a_kept_arrangement_keeps_the_running_primary_until_the_layout_is_saved_again() {
    let mut app = app("kept-primary");
    let mut ctx = test_ctx();
    let heads = keep_an_arrangement(&mut app, &mut ctx);
    app.display.model.pick_monitor(0);
    app.display_changed();
    assert_eq!(primary_check(&app), (false, true), "DP-1 can be made primary");

    let config = std::fs::read_to_string(&app.path).unwrap();
    let mut moved = heads;
    moved[1].position = (0, 1080);
    let text = saved_layout(&moved, &config, &[true, true], 0);
    std::fs::write(&app.display.layouts, text).unwrap();
    app.layouts_touched.store(true, std::sync::atomic::Ordering::Release);
    app.wake();
    assert_eq!(
        primary_check(&app),
        (true, false),
        "DP-1 is ticked once the layout saved after Yes marks it"
    );
}

#[test]
fn the_page_opens_with_config_primary_while_the_layout_is_behind() {
    // The saved layouts are from before config.toml's last edit.
    let mut app = app("behind-on-open");
    let mut ctx = test_ctx();
    let heads = vec![displaypage::test_head("DP-1"), displaypage::test_head("HDMI-A-1")];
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
