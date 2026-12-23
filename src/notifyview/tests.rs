use super::clock::{Due, INPUT_RUNS, due_step};
use super::layout::{droplet_ends, lay_out, lay_out_open, sheet_glass};
use super::motion::{
    Band, aim_stack, band, follow_slot, keeps_stepping, open_target, restack, still,
};
use super::paint::{balloon_icon, frame_outputs, paint, relative, sheet_icons, slot_needs_icon};
use super::pointer::{hold_at, icon_tip, point_at, press_target, rest_point};
use super::reply::take_draft;
use super::stack::{
    Arrivals, Burst, chip_count, fill, fill_over_modal, fold_from, fold_in, forget_openings,
    join_burst, overflow, retint, shed, take_queued, yielder,
};
use super::warm::{WarmSend, land_warm, paint_warm_jobs};
use super::*;
use crate::config::EffectsConfig;
use crate::text::TextRenderer;
use crate::theme::Theme;
use crate::tray::NoticeIcon;
use reprisekit::anim::{Ease, Tween};
use reprisekit::controls::notifysheet::{
    SheetIcons, SheetLayout, WarmJob, WarmLayers, build_warm, place_stack,
};
use reprisekit::glass::notify::HALO_CORNER;
use reprisekit::glass::notify::WELL_CORNER;
use reprisekit::icon::IconSource;
use reprisekit::interface::Interface;
use reprisekit::interfaces::theme_for;
use reprisekit::style::{NotifyLook, SheetShape};
use reprisekit::textedit::TextEdit;
use smithay::utils::Rectangle;

fn text() -> TextRenderer {
    TextRenderer::load(&reprisekit::theme::FontConfig::default())
}

#[test]
fn glass_lays_out_a_sheet_and_classic_a_balloon() {
    let item = Item::Note(note(1, "Mail"));
    let lay = |t: &Theme| {
        lay_out(
            t,
            &text(),
            &item,
            false,
            Edge::Bottom,
            SheetShape::Lozenge,
            false,
            "now",
        )
    };
    assert!(matches!(lay(&theme_for(Interface::Glass)), Drawn::Sheet(_)));
    assert!(matches!(lay(&Theme::default()), Drawn::Balloon(_)));
}

#[test]
fn a_lozenge_pane_is_its_footprint_at_the_tree_origin() {
    let t = theme_for(Interface::Glass).scaled(2);
    let item = Item::Note(note(1, "Mail"));
    let Drawn::Sheet(lay) = lay_out(
        &t,
        &text(),
        &item,
        false,
        Edge::Bottom,
        SheetShape::Lozenge,
        false,
        "now",
    ) else {
        panic!()
    };
    let pane = sheet_glass(&lay, t.look.style().unwrap().notify.as_ref().unwrap(), 2);
    assert_eq!(pane.shapes.len(), 1);
    assert_eq!(
        pane.shapes[0].rect,
        Rect::new(0, 0, 360, lay.footprint.height / 2)
    );
    assert_eq!(pane.shapes[0].corner.len(), 25);
}

fn halo_sheet_layout(scale: i32) -> (SheetLayout, NotifyLook) {
    let t = theme_for(Interface::Glass).scaled(scale);
    let item = Item::Note(note(1, "Mail"));
    let Drawn::Sheet(lay) = lay_out(
        &t,
        &text(),
        &item,
        false,
        Edge::Bottom,
        SheetShape::Halo,
        false,
        "now",
    ) else {
        panic!()
    };
    (lay, t.look.style().unwrap().notify.unwrap())
}

#[test]
fn the_halo_pane_covers_the_breakout_without_overlap() {
    let (lay, look) = halo_sheet_layout(1);
    let pane = sheet_glass(&lay, &look, 1);
    assert_eq!(pane.shapes.len(), 2);
    assert_eq!(pane.shapes[0].rect, Rect::new(9, 0, 50, 25));
    assert!(pane.shapes.iter().all(|s| s.rect.x >= 0 && s.rect.y >= 0));
    assert!(!pane.shapes[0].rect.intersects(pane.shapes[1].rect));
    assert_eq!(pane.shapes[1].rect.bottom(), lay.footprint.height);
}

#[test]
fn the_halo_pane_is_the_well_top_and_the_sheet_in_logical_px() {
    let (lay, look) = halo_sheet_layout(2);
    let pane = sheet_glass(&lay, &look, 2);
    let [well, sheet] = &pane.shapes[..] else {
        panic!("{pane:?}")
    };
    assert_eq!(
        (well.rect, well.corner.len(), well.square_bottom),
        (Rect::new(9, 0, 50, 25), WELL_CORNER.len(), true)
    );
    assert_eq!(
        (sheet.rect, sheet.corner.len(), sheet.square_bottom),
        (
            Rect::new(0, 25, 360, lay.sheet.height / 2),
            HALO_CORNER.len(),
            false
        )
    );
}

#[test]
fn a_coloured_app_icon_tints_its_sheet_and_a_grey_one_does_not() {
    fn sent(icon: &[IconSource]) -> NoticeIcon<'_> {
        NoticeIcon {
            sent: icon,
            art: None,
        }
    }
    let icon = |px: u32| {
        [IconSource {
            width: 48,
            height: 48,
            pixels: vec![px; 48 * 48],
        }]
    };
    let glass = theme_for(Interface::Glass);
    assert_eq!(
        sheet_tint(&glass, sent(&icon(0xFFD0_3030)), 2),
        Some(Some(Color::rgb(0xD0, 0x30, 0x30)))
    );
    assert_eq!(sheet_tint(&glass, sent(&icon(0xFF80_8080)), 1), Some(None));
    assert_eq!(sheet_tint(&glass, sent(&[]), 1), Some(None));
    assert_eq!(
        sheet_tint(&Theme::default(), sent(&icon(0xFFD0_3030)), 1),
        None
    );
}

fn red_icon() -> Vec<IconSource> {
    vec![IconSource {
        width: 48,
        height: 48,
        pixels: vec![0xFFD0_3030; 48 * 48],
    }]
}

#[test]
fn a_burst_takes_its_tint_from_its_first_app_icon() {
    let glass = theme_for(Interface::Glass);
    let mut scene = crate::compositor::DeskScene::new();
    let mut b = balloon(&mut scene, 1);
    b.item = Item::Burst(Burst::new("Mail", "Mail"));
    join_burst(&mut b, &note(2, "Mail"), &glass);
    assert_eq!(b.tint, Some(None));
    let mut red = note(3, "Mail");
    red.app_icon = red_icon();
    join_burst(&mut b, &red, &glass);
    assert_eq!(b.tint, Some(Some(Color::rgb(0xD0, 0x30, 0x30))));
    let mut blue = note(4, "Mail");
    blue.app_icon = vec![IconSource {
        width: 48,
        height: 48,
        pixels: vec![0xFF30_60D0; 48 * 48],
    }];
    join_burst(&mut b, &blue, &glass);
    assert_eq!(
        b.tint,
        Some(Some(Color::rgb(0xD0, 0x30, 0x30))),
        "the first icon's"
    );
}

#[test]
fn a_balloon_shown_before_a_switch_to_glass_takes_its_tint() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut b = balloon(&mut scene, 1);
    let mut n = note(1, "Mail");
    n.app_icon = red_icon();
    b.item = Item::Note(n);
    let mut stack = [b];
    retint(&mut stack, &Theme::default());
    assert_eq!(stack[0].tint, None);
    retint(&mut stack, &theme_for(Interface::Glass));
    assert_eq!(stack[0].tint, Some(Some(Color::rgb(0xD0, 0x30, 0x30))));
    retint(&mut stack, &Theme::default());
    assert_eq!(stack[0].tint, None, "back to Classic");
}

#[test]
fn a_tinted_balloon_keeps_its_tint_through_a_reposition_under_glass() {
    let glass = theme_for(Interface::Glass);
    let mut scene = crate::compositor::DeskScene::new();
    let mut b = balloon(&mut scene, 1);
    let mut n = note(1, "Mail");
    n.app_icon = red_icon();
    b.item = Item::Note(n);
    b.tint = Some(Some(Color::rgb(0x30, 0x60, 0xD0)));
    let mut stack = [b];
    retint(&mut stack, &glass);
    assert_eq!(
        stack[0].tint,
        Some(Some(Color::rgb(0x30, 0x60, 0xD0))),
        "the icon is not read again"
    );
    stack[0].tint = Some(None);
    retint(&mut stack, &glass);
    assert_eq!(stack[0].tint, Some(None), "a grey icon is not read again");
}

#[test]
fn relative_time_reads_now_then_minutes_then_hours() {
    let s = |n| relative(Duration::from_secs(n));
    assert_eq!(
        [s(0), s(59), s(61), s(3601)],
        ["now", "now", "1 min ago", "1 h ago"]
    );
}

fn note(id: u32, app: &str) -> Notification {
    let mut n = Notification::new(id, format!("n{id}"), "x".into());
    n.app = app.into();
    n.key = app.into();
    n
}

#[test]
fn a_program_takes_its_resident_news_out_of_the_history_after_the_user_closed_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let from = |id: u32, resident: bool| {
        let mut n = note(id, "Drives");
        n.sender = ":1.7".into();
        n.resident = resident;
        n
    };
    for (id, resident) in [(1, true), (2, false), (3, true)] {
        show(&mut h.state, from(id, resident));
        close(&mut h.state, id, REASON_DISMISSED);
        take_back(&mut h.state, id, ":1.8");
        assert!(
            h.state.notify.log.get(id).is_some(),
            "another program's word is nothing"
        );
        if id != 3 {
            take_back(&mut h.state, id, ":1.7");
        }
    }
    let left: Vec<u32> = (h.state.notify.log.entries.iter())
        .map(|e| e.n.id)
        .collect();
    assert_eq!(left, [3, 2], "the first went, the ordinary one stays");
}

#[test]
fn a_balloon_with_buttons_counts_down_only_while_the_user_gives_input_after_it_showed() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.notify.last_input = Some(Instant::now() - Duration::from_millis(10));
    let mut n = note(1, "Printers");
    n.actions = vec![("button0".into(), "Open".into())];
    show(&mut h.state, n);
    let b = &h.state.notify.stack[0];
    assert_eq!(
        b.clock.due(),
        None,
        "input before it showed leaves it waiting"
    );
    assert_eq!(
        b.clock.left(Instant::now()),
        Some(Duration::from_millis(DEFAULT_MS as u64))
    );
    input(&mut h.state);
    assert!(
        h.state.notify.stack[0].clock.due().is_some(),
        "input runs it"
    );
    let idle = Instant::now() - INPUT_RUNS - Duration::from_millis(1);
    h.state.notify.last_input = Some(idle);
    h.state.notify.stack[0].shown_at = idle;
    assert!(clock::hold_clocks(&mut h.state));
    assert_eq!(
        h.state.notify.stack[0].clock.due(),
        None,
        "{INPUT_RUNS:?} with no input stops it again"
    );
}

#[test]
fn a_balloon_with_buttons_and_a_time_of_its_own_counts_down_while_the_user_is_idle() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut n = note(1, "Phone");
    n.actions = vec![("answer".into(), "Answer".into())];
    n.expire_timeout = 30000;
    show(&mut h.state, n);
    assert!(h.state.notify.stack[0].clock.due().is_some());
}

#[test]
fn a_balloon_without_buttons_counts_down_while_the_user_is_idle() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut n = note(1, "Mail");
    n.actions = vec![(DEFAULT_ACTION.into(), String::new())];
    show(&mut h.state, n);
    assert!(h.state.notify.stack[0].clock.due().is_some());
}

#[test]
fn a_focused_full_screen_window_holds_balloons_unless_auto_dnd_is_off() {
    for (config, shown) in [("", false), ("[notifications]\nauto_dnd = false\n", true)] {
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(config).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "video", 300, 200);
        h.state.set_fullscreen(t.id, true);
        h.roundtrip(&mut c);
        assert_eq!(h.state.focused, Some(t.id));
        show(&mut h.state, note(1, "Mail"));
        assert_eq!(balloon_up(&h.state), shown, "{config:?}");
        assert_eq!(h.state.notify.log.held.is_empty(), shown, "{config:?}");
        if !shown {
            let off = crate::config::Config::parse("[notifications]\nauto_dnd = false\n");
            crate::configwatch::reload(&mut h.state, off.unwrap());
            assert!(
                balloon_up(&h.state),
                "turning auto_dnd off shows the held balloon"
            );
            assert!(h.state.notify.log.held.is_empty());
        }
    }
}

/// Balloon `id` with the hints a tray program's goes out with, as the bus carries them.
fn from_tray(id: u32, program: &'static str, urgent: bool) -> Notification {
    use zbus::wire::{LE, serialized::Context, to_bytes};
    let sent = reprisebus::notify::tray_hints(program, None, false, urgent);
    let bytes = to_bytes(Context::new(LE, 0), &sent).unwrap();
    let (heard, _) = bytes.deserialize().unwrap();
    let hints = crate::tray::notify::hints(heard);
    let mut n = note(id, program);
    (n.urgency, n.transient) = (hints.urgency, hints.transient);
    n
}

#[test]
fn a_full_screen_window_on_another_screen_holds_balloons_until_it_goes() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let second = h.output("TEST-2", 1024, 768);
    let mut c = h.connect();
    let full = h.map_toplevel(&mut c, "video", 300, 200);
    h.state.set_fullscreen(full.id, true);
    let work = h.map_toplevel(&mut c, "editor", 300, 200);
    h.state.move_to_output(work.id, &second);
    h.state.focus_window(work.id);
    h.roundtrip(&mut c);
    show(&mut h.state, from_tray(1, "reprise-printers", false));
    assert!(!balloon_up(&h.state), "held while the editor is focused");
    assert_eq!(h.state.notify.log.entries.len(), 1, "listed at once");
    show(&mut h.state, from_tray(2, "reprise-power", true));
    assert!(
        matches!(&h.state.notify.stack[..], [b] if b.item.is(2)),
        "an urgent one shows"
    );
    drop_balloon(&mut h.state, 2);
    h.state.set_minimized(full.id, true);
    h.roundtrip(&mut c);
    assert_eq!(h.state.focused, Some(work.id));
    assert!(
        matches!(&h.state.notify.stack[..], [b] if b.item.is(1)),
        "the held one shows once the window is minimized"
    );
}

#[test]
fn shown_and_queued_notes_are_held_when_fullscreen_starts() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "video", 300, 200);
    h.roundtrip(&mut c);
    show(&mut h.state, note(1, "Mail"));
    show(&mut h.state, note(2, "Chat"));
    assert_eq!(cap(&h.state), 1, "Classic shows one balloon at a time");
    assert!(h.state.notify.queue.front().is_some_and(|q| q.is(2)));
    h.state.set_fullscreen(t.id, true);
    h.roundtrip(&mut c);
    suppress_changed(&mut h.state);
    assert!(!balloon_up(&h.state), "the shown balloon comes down");
    assert!(h.state.notify.queue.is_empty(), "the chip counts nothing");
    show(&mut h.state, note(3, "News"));
    let held: Vec<u32> = h.state.notify.log.held.iter().map(|n| n.id).collect();
    assert_eq!(
        held,
        [1, 2, 3],
        "the shown note leads, the queued one ahead of a newer one"
    );
    h.state.set_fullscreen(t.id, false);
    h.roundtrip(&mut c);
    suppress_changed(&mut h.state);
    assert!(
        h.state.notify.stack.first().is_some_and(|b| b.item.is(1)),
        "it shows again once the window leaves full screen"
    );
}

#[test]
fn shortcut_and_accessibility_notices_show_over_a_full_screen_window_and_time_out() {
    for kind in [Own::Shortcuts, Own::Accessibility] {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "viewer", 300, 200);
        h.state.set_fullscreen(t.id, true);
        h.roundtrip(&mut c);
        suppress_changed(&mut h.state);
        notice(&mut h.state, kind, "Shortcuts", "x");
        let own = last_own(&h.state);
        assert!(
            h.state.notify.stack.first().is_some_and(|b| b.item.is(own)),
            "{kind:?} shows over the full-screen window"
        );
        let left = h.state.notify.stack[0].clock.left(Instant::now());
        assert!(
            left.is_some_and(|l| l <= Duration::from_millis(MAX_MS as u64)),
            "{kind:?} times out after at most {MAX_MS} ms, got {left:?}"
        );
        show(&mut h.state, note(1, "Mail"));
        let held: Vec<u32> = h.state.notify.log.held.iter().map(|n| n.id).collect();
        assert_eq!(held, [1], "an ordinary balloon is still held");
        h.state.set_fullscreen(t.id, false);
        h.roundtrip(&mut c);
        suppress_changed(&mut h.state);
        h.state.set_fullscreen(t.id, true);
        h.roundtrip(&mut c);
        suppress_changed(&mut h.state);
        assert!(
            h.state.notify.stack.iter().any(|b| b.item.is(own)),
            "{kind:?} on screen stays up when full screen starts"
        );
        assert!(
            !h.state.notify.stack.iter().any(|b| b.item.is(1)),
            "the ordinary balloon comes down again"
        );
    }
}

#[test]
fn do_not_disturb_turned_on_by_hand_holds_the_shortcuts_notice() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    notice(&mut h.state, Own::Shortcuts, "Shortcuts", "x");
    assert!(balloon_up(&h.state));
    set_dnd(&mut h.state, true);
    assert!(!balloon_up(&h.state), "the shown notice comes down");
    notice(&mut h.state, Own::Shortcuts, "Shortcuts", "y");
    assert!(!balloon_up(&h.state), "a new one does not show");
}

#[test]
fn a_share_holds_the_shown_balloons_with_their_time_left_and_a_critical_one_stays() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut crit = note(1, "Power");
    crit.urgency = Urgency::Critical;
    show(&mut h.state, crit);
    let mut mail = note(2, "Mail");
    mail.expire_timeout = 10_000;
    show(&mut h.state, mail);
    assert_eq!(h.state.notify.stack.len(), 2);
    h.state.notify.stack[0].clock =
        Clock::start(Some(4000), Instant::now() - Duration::from_millis(1000));
    crate::captureborder::set_shared(&mut h.state, true);
    suppress_changed(&mut h.state);
    let shown: Vec<u32> = (h.state.notify.stack.iter())
        .filter_map(|b| b.item.note().map(|n| n.id))
        .collect();
    assert_eq!(shown, [1], "the critical balloon stays");
    let held = &h.state.notify.log.held;
    assert_eq!(held.len(), 1, "the other is held");
    assert!(
        (2000..=3000).contains(&held[0].expire_timeout),
        "it keeps about 3000 ms, got {}",
        held[0].expire_timeout
    );
    crate::captureborder::set_shared(&mut h.state, false);
    suppress_changed(&mut h.state);
    assert!(
        h.state.notify.stack.first().is_some_and(|b| b.item.is(2)),
        "it shows again once the share ends"
    );
}

#[test]
fn a_balloon_arriving_over_a_focused_modal_dialog_waits_until_it_loses_the_focus() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let paint = h.map_toplevel(&mut c, "paint", 400, 300);
    let other = h.map_toplevel(&mut c, "notepad", 300, 200);
    let save = h.map_modal(&mut c, "paint", paint, (300, 200));
    assert_eq!(h.state.focused, Some(save.id));
    show(&mut h.state, note(1, "Updates"));
    assert!(!balloon_up(&h.state), "no balloon over the dialog");
    assert_eq!(h.state.notify.log.held.len(), 1, "it waits");
    let mut urgent = note(2, "Power");
    urgent.urgency = crate::tray::notify::Urgency::Critical;
    show(&mut h.state, urgent);
    assert!(balloon_up(&h.state), "a critical one shows at once");
    h.state.focus_window(other.id);
    assert!(
        h.state.notify.log.held.is_empty(),
        "the waiting one shows once the dialog loses the focus"
    );
}

#[test]
fn over_a_focused_modal_dialog_queued_balloons_wait_and_a_shown_one_updates_in_place() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let paint = h.map_toplevel(&mut c, "paint", 400, 300);
    let other = h.map_toplevel(&mut c, "notepad", 300, 200);
    let full = cap(&h.state) as u32;
    for id in 1..=full + 1 {
        show(&mut h.state, note(id, &format!("App{id}")));
    }
    assert_eq!(h.state.notify.queue.len(), 1, "one waits for a slot");
    let save = h.map_modal(&mut c, "paint", paint, (300, 200));
    assert_eq!(h.state.focused, Some(save.id));
    let mut update = note(1, "App1");
    update.summary = "updated".into();
    show(&mut h.state, update);
    let summary_of_1 = (h.state.notify.stack.iter()).find_map(|b| {
        b.item
            .note()
            .filter(|n| n.id == 1)
            .map(|n| n.summary.clone())
    });
    assert_eq!(summary_of_1.as_deref(), Some("updated"), "updated in place");
    assert!(h.state.notify.log.held.is_empty());
    close(&mut h.state, 1, REASON_EXPIRED);
    assert_eq!(
        h.state.notify.queue.len(),
        1,
        "the queued one stays queued over the dialog"
    );
    h.state.focus_window(other.id);
    assert!(
        h.state.notify.queue.is_empty(),
        "it comes up once the dialog loses the focus"
    );
}

#[test]
fn the_queue_drops_its_oldest_past_the_cap() {
    let mut q = VecDeque::new();
    let mut dropped = Vec::new();
    for id in 1..=(MAX_QUEUED as u32 + 2) {
        dropped.extend(enqueue(&mut q, Item::Note(note(id, ""))));
    }
    assert_eq!(dropped, vec![1, 2]);
    assert_eq!(q.len(), MAX_QUEUED);
    assert!(q.front().is_some_and(|i| i.is(3)));
}

fn critical(id: u32, app: &str) -> Item {
    let mut n = note(id, app);
    n.urgency = Urgency::Critical;
    Item::Note(n)
}

#[test]
fn a_full_queue_drops_normal_notes_before_a_critical_one() {
    let mut q = VecDeque::new();
    let mut crit = note(1, "Power");
    crit.urgency = Urgency::Critical;
    let mut dropped = enqueue(&mut q, Item::Note(crit));
    for id in 2..=(MAX_QUEUED as u32 + 2) {
        dropped.extend(enqueue(&mut q, Item::Note(note(id, ""))));
    }
    assert_eq!(dropped, vec![2, 3]);
    assert!(q.front().is_some_and(|i| i.is(1)));
}

#[test]
fn a_critical_note_shows_before_the_normal_ones_queued_ahead_of_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    show(&mut h.state, note(1, "Mail"));
    show(&mut h.state, note(2, "Chat"));
    let mut crit = note(3, "Power");
    crit.urgency = Urgency::Critical;
    show(&mut h.state, crit);
    assert!(h.state.notify.stack[0].item.is(1), "a shown balloon stays");
    close(&mut h.state, 1, REASON_DISMISSED);
    assert!(
        h.state.notify.stack[0].item.is(3),
        "the critical one comes next"
    );
    close(&mut h.state, 3, REASON_DISMISSED);
    assert!(h.state.notify.stack[0].item.is(2));
}

#[test]
fn a_burst_that_pushes_a_transient_note_out_of_the_queue_closes_it() {
    use crate::tray::TrayCommand;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    for id in 1..=cap(&h.state) as u32 {
        show(&mut h.state, note(id, &format!("Shown{id}")));
    }
    let mut transient = note(100, "Once");
    transient.transient = true;
    show(&mut h.state, transient);
    for id in 101..100 + MAX_QUEUED as u32 {
        show(&mut h.state, note(id, &format!("Queued{id}")));
    }
    assert_eq!(h.state.notify.queue.len(), MAX_QUEUED);
    assert!(h.state.notify.queue.front().is_some_and(|q| q.is(100)));
    for _ in 0..BURST_AFTER {
        h.state.notify.recent.arrived("Mail", Instant::now());
    }
    show(&mut h.state, note(200, "Mail"));
    assert!(
        h.state
            .notify
            .queue
            .back()
            .is_some_and(|q| q.burst_of("Mail")),
        "the fourth from Mail queues a burst"
    );
    let closed: Vec<(u32, u32)> = std::iter::from_fn(|| heard.try_recv().ok())
        .filter_map(|cmd| match cmd {
            TrayCommand::NotificationClosed { id, reason } => Some((id, reason)),
            _ => None,
        })
        .collect();
    assert_eq!(closed, [(100, REASON_UNDEFINED)]);
}

#[test]
fn a_balloon_stays_as_long_as_its_sender_asks_up_to_30_seconds() {
    let mut n = Notification::new(1, "New drive".into(), String::new());
    n.expire_timeout = 30_000;
    assert_eq!(timeout_ms(&n), Some(30_000));
    n.expire_timeout = 600_000;
    assert_eq!(timeout_ms(&n), Some(30_000));
}

#[test]
fn a_critical_balloon_stays_unless_its_sender_sets_a_timeout() {
    let mut n = Notification::new(1, "Hi".into(), String::new());
    assert_eq!(timeout_ms(&n), Some(DEFAULT_MS));
    n.expire_timeout = 0;
    assert_eq!(timeout_ms(&n), Some(MAX_MS));
    n.expire_timeout = 100;
    assert_eq!(timeout_ms(&n), Some(MIN_MS));
    n.urgency = Urgency::Critical;
    assert_eq!(timeout_ms(&n), Some(MIN_MS));
    n.expire_timeout = 30_000;
    assert_eq!(timeout_ms(&n), Some(30_000), "past MAX_MS when asked");
    for never in [-1, 0] {
        n.expire_timeout = never;
        assert_eq!(timeout_ms(&n), None, "{never}");
    }
}

#[test]
fn a_note_behind_a_timed_critical_balloon_in_classic_waits_only_for_its_timeout() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut grant = note(1, "Reprise");
    grant.urgency = Urgency::Critical;
    grant.expire_timeout = 30_000;
    show(&mut h.state, grant);
    show(&mut h.state, note(2, "Mail"));
    let v = &h.state.notify;
    assert!(v.stack.len() == 1 && v.stack[0].item.is(1));
    assert!(v.queue.len() == 1 && v.queue[0].is(2), "Mail waits");
    let due = v.stack[0]
        .clock
        .due()
        .expect("the critical balloon times out");
    assert!(due <= Instant::now() + Duration::from_secs(30));
}

#[test]
fn a_critical_balloon_steps_aside_only_from_a_full_stack_of_untimed_critical_ones_after_20_s() {
    let now = Instant::now();
    let ago = |s| Some(now - Duration::from_secs(s));
    let (crit, old) = (critical(1, "Power"), critical(2, "Disk"));
    let mut timed = note(3, "Grant");
    timed.urgency = Urgency::Critical;
    timed.expire_timeout = 30_000;
    let (timed, mail) = (Item::Note(timed), Item::Note(note(4, "Mail")));
    assert_eq!(yielder(&[(&crit, ago(21))], 1, now), Some(0));
    assert_eq!(yielder(&[(&crit, ago(19))], 1, now), None, "not yet 20 s");
    assert_eq!(yielder(&[(&crit, None)], 1, now), None, "a reply is open");
    assert_eq!(yielder(&[(&timed, ago(21))], 1, now), None, "it times out");
    assert_eq!(yielder(&[(&crit, ago(21))], 3, now), None, "a slot is free");
    let glass = [(&crit, ago(25)), (&mail, ago(1)), (&old, ago(60))];
    assert_eq!(
        yielder(&glass, 3, now),
        None,
        "the normal one frees its slot"
    );
    let glass = [(&crit, ago(25)), (&old, ago(60)), (&crit, ago(2))];
    assert_eq!(yielder(&glass, 3, now), Some(1), "the one shown longest");
}

#[test]
fn a_critical_balloon_up_20_s_steps_aside_for_the_queue_and_comes_back_after_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut crit = note(1, "Power");
    crit.urgency = Urgency::Critical;
    show(&mut h.state, crit);
    show(&mut h.state, note(2, "Mail"));
    assert!(
        h.state.notify.stack[0].item.is(1),
        "it holds the screen at first"
    );
    let held = Duration::from_millis(CRITICAL_YIELD_MS as u64);
    let due = h.state.notify.stack[0].clock.due();
    assert!(due.is_some_and(|d| d <= Instant::now() + held), "{due:?}");
    let past = Instant::now() - held - Duration::from_secs(1);
    h.state.notify.stack[0].up_since = past;
    h.state.notify.stack[0].clock = Clock::start(Some(1), past);
    clock::due(&mut h.state);
    let v = &h.state.notify;
    assert!(v.stack.len() == 1 && v.stack[0].item.is(2), "Mail shows");
    assert_eq!(v.parked.iter().map(|n| n.id).collect::<Vec<_>>(), [1]);
    assert!(v.log.get(1).is_some_and(|e| e.open), "it stays open");
    let mut update = note(1, "Power");
    (update.urgency, update.summary) = (Urgency::Critical, "Battery at 2%".into());
    show(&mut h.state, update);
    let v = &h.state.notify;
    assert!(v.stack.len() == 1 && v.stack[0].item.is(2), "Mail stays up");
    assert_eq!(
        v.parked[0].summary, "Battery at 2%",
        "the parked note takes the update"
    );
    h.state.notify.stack[0].clock = Clock::start(Some(1), past);
    clock::due(&mut h.state);
    let v = &h.state.notify;
    assert!(v.stack.len() == 1 && v.stack[0].item.is(1), "it comes back");
    assert!(v.parked.is_empty() && v.queue.is_empty());
    h.state.notify.stack[0].up_since = past;
    show(&mut h.state, note(3, "Chat"));
    assert!(
        h.state.notify.stack[0].item.is(3),
        "a later one shows at once"
    );
    assert!(drop_balloon(&mut h.state, 1), "a parked one is its own");
    assert!(h.state.notify.parked.is_empty());
}

/// A critical balloon on screen since `past`.
fn critical_up_20_s(h: &mut crate::harness::Harness, past: Instant) {
    h.output("TEST-1", 1024, 768);
    let mut crit = note(1, "Power");
    crit.urgency = Urgency::Critical;
    show(&mut h.state, crit);
    h.state.notify.stack[0].up_since = past;
}

#[test]
fn a_critical_balloon_under_the_pointer_keeps_its_slot() {
    let mut h = crate::harness::Harness::new();
    critical_up_20_s(&mut h, Instant::now() - Duration::from_secs(21));
    h.state.notify.pointer_on = true;
    show(&mut h.state, note(2, "Mail"));
    let v = &h.state.notify;
    assert!(v.stack.len() == 1 && v.stack[0].item.is(1), "it stays");
    assert!(v.queue.len() == 1 && v.parked.is_empty(), "Mail waits");
}

#[test]
fn a_critical_balloon_replaced_often_keeps_its_time_up_and_its_clock() {
    let mut h = crate::harness::Harness::new();
    let past = Instant::now() - Duration::from_secs(21);
    critical_up_20_s(&mut h, past);
    let clock = Clock::start(Some(5000), Instant::now());
    h.state.notify.stack[0].clock = clock;
    let mut update = note(1, "Power");
    update.urgency = Urgency::Critical;
    show(&mut h.state, update);
    let b = &h.state.notify.stack[0];
    assert_eq!((b.up_since, b.clock), (past, clock));
    show(&mut h.state, note(2, "Mail"));
    assert!(h.state.notify.stack[0].item.is(2), "it still steps aside");
}

/// An open reply row collapses once idle, but not while the pointer rests in the balloon; a
/// collapsed balloon expires on its own timeout.
#[test]
fn an_idle_reply_row_collapses_unless_the_pointer_is_in_the_balloon() {
    assert_eq!(due_step(true, false), Due::Collapse);
    assert_eq!(due_step(true, true), Due::Wait);
    assert_eq!(due_step(false, true), Due::Expire);
    assert_eq!(due_step(false, false), Due::Expire);
    assert_eq!(REPLY_IDLE, Duration::from_secs(120));
}

#[test]
fn reply_brings_back_its_notifications_draft_focused() {
    let typed = |t: &str| ReplyField {
        edit: TextEdit::new(t, false),
        focused: false,
    };
    let mut drafts = vec![(1, typed("see you")), (2, typed("ok"))];
    let back = take_draft(&mut drafts, 1);
    assert_eq!((back.edit.text(), back.focused), ("see you", true));
    assert_eq!(drafts.len(), 1);
    let fresh = take_draft(&mut drafts, 3);
    assert!(fresh.edit.text().is_empty() && fresh.focused);
}

#[test]
fn the_switcher_unlights_the_reply_field_until_it_closes_and_a_picked_window_takes_the_keyboard() {
    const ESC: u32 = 1;
    const TAB: u32 = 15;
    const A: u32 = 30;
    const B: u32 = 48;
    const SHIFT: u32 = 42;
    const ALT: u32 = 56;
    const HOME: u32 = 102;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.a", 300, 200);
    h.map_toplevel(&mut c, "test.b", 300, 200);
    h.dispatch();
    let mut n = note(1, "Chat");
    n.actions = vec![(INLINE_REPLY.into(), "Reply".into())];
    n.reply = Some(Box::new(crate::tray::Reply {
        placeholder: String::new(),
        send: crate::tray::reply_send(),
    }));
    show(&mut h.state, n);
    invoke(&mut h.state, 1, INLINE_REPLY);
    let keyed = |s: &State| s.notify.reply_keyed;
    h.until("drawn with the keyboard", keyed);
    for (code, pressed) in [(A, true), (A, false), (SHIFT, true), (HOME, true)] {
        h.key(code, pressed);
    }
    h.key(HOME, false);
    h.key(SHIFT, false);
    let selected = |s: &State| reply_edit(s).map(|e| e.selected_text().to_string());
    assert_eq!(selected(&h.state).as_deref(), Some("a"));

    h.key(ALT, true);
    h.key(TAB, true);
    h.key(TAB, false);
    assert!(h.state.switcher.is_open());
    h.until("drawn unlit under the switcher", |s| !keyed(s));
    assert!(reply_focused(&h.state), "the field keeps the keyboard");
    h.key(ESC, true);
    h.key(ESC, false);
    h.key(ALT, false);
    assert!(!h.state.switcher.is_open());
    h.until("lit again once the switcher closes unpicked", keyed);
    assert_eq!(
        selected(&h.state).as_deref(),
        Some("a"),
        "the selection waits"
    );

    h.key(ALT, true);
    h.key(TAB, true);
    h.key(TAB, false);
    h.key(ALT, false);
    assert!(h.state.focused.is_some(), "the release picks a window");
    assert!(
        !reply_focused(&h.state),
        "the picked window takes the keyboard"
    );
    h.until("drawn unlit under the window", |s| !keyed(s));
    h.key(B, true);
    h.key(B, false);
    let v = &h.state.notify;
    let typed = (replying(v).and_then(|i| v.stack[i].reply.as_ref())).map(|r| r.edit.text());
    assert_eq!(
        typed,
        Some("a"),
        "the reply row stays open, its text untouched"
    );
}

#[test]
fn super_tab_opens_the_3d_switcher_over_the_reply_field_and_its_pick_takes_the_keyboard() {
    const ESC: u32 = 1;
    const TAB: u32 = 15;
    const A: u32 = 30;
    const B: u32 = 48;
    const SUPER: u32 = 125;
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.a", 300, 200);
    h.map_toplevel(&mut c, "test.b", 300, 200);
    h.dispatch();
    let mut n = note(1, "Chat");
    n.actions = vec![(INLINE_REPLY.into(), "Reply".into())];
    n.reply = Some(Box::new(crate::tray::Reply {
        placeholder: String::new(),
        send: crate::tray::reply_send(),
    }));
    show(&mut h.state, n);
    invoke(&mut h.state, 1, INLINE_REPLY);
    let keyed = |s: &State| s.notify.reply_keyed;
    h.until("drawn with the keyboard", keyed);
    h.key(A, true);
    h.key(A, false);
    let typed = |s: &State| reply_edit(s).map(|e| e.text().to_string());

    h.key(SUPER, true);
    h.key(TAB, true);
    h.key(TAB, false);
    assert!(
        h.state.switcher.stack.is_some(),
        "Super+Tab opens the stack"
    );
    assert_eq!(
        typed(&h.state).as_deref(),
        Some("a"),
        "the Tab is not typed"
    );
    h.until("drawn unlit under the stack", |s| !keyed(s));
    h.key(ESC, true);
    h.key(ESC, false);
    h.key(SUPER, false);
    assert!(h.state.switcher.stack.is_none());
    assert!(
        reply_focused(&h.state),
        "Escape leaves the row open and focused"
    );
    h.until("lit again once the stack closes unpicked", keyed);

    h.key(SUPER, true);
    h.key(TAB, true);
    h.key(TAB, false);
    let shown = |s: &State| s.switcher.stack.as_ref().is_some_and(|st| st.revealed());
    h.until("the stack shows", shown);
    h.key(SUPER, false);
    assert!(h.state.focused.is_some(), "the release picks a window");
    assert!(
        !reply_focused(&h.state),
        "the picked window takes the keyboard"
    );
    h.until("drawn unlit under the window", |s| !keyed(s));
    h.key(B, true);
    h.key(B, false);
    let v = &h.state.notify;
    let text = (replying(v).and_then(|i| v.stack[i].reply.as_ref())).map(|r| r.edit.text());
    assert_eq!(
        text,
        Some("a"),
        "the reply row stays open, its text untouched"
    );
}

#[test]
fn a_window_mapping_with_the_focus_takes_the_keyboard_from_the_reply_field() {
    const A: u32 = 30;
    const B: u32 = 48;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    h.map_toplevel(&mut c, "test.a", 300, 200);
    h.dispatch();
    let mut n = note(1, "Chat");
    n.actions = vec![(INLINE_REPLY.into(), "Reply".into())];
    n.reply = Some(Box::new(crate::tray::Reply {
        placeholder: String::new(),
        send: crate::tray::reply_send(),
    }));
    show(&mut h.state, n);
    invoke(&mut h.state, 1, INLINE_REPLY);
    let keyed = |s: &State| s.notify.reply_keyed;
    h.until("drawn with the keyboard", keyed);
    h.key(A, true);
    h.key(A, false);

    let dialog = h.map_toplevel(&mut c, "test.a", 200, 100);
    h.dispatch();
    assert_eq!(
        h.state.focused,
        Some(dialog.id),
        "the focused program's window takes the focus"
    );
    assert!(!reply_focused(&h.state), "and the keyboard");
    h.until("drawn unlit under the window", |s| !keyed(s));
    h.key(B, true);
    h.key(B, false);
    let v = &h.state.notify;
    let text = (replying(v).and_then(|i| v.stack[i].reply.as_ref())).map(|r| r.edit.text());
    assert_eq!(
        text,
        Some("a"),
        "the reply row stays open, its text untouched"
    );
}

fn reply_note(id: u32, app: &str) -> Notification {
    let mut n = note(id, app);
    n.actions = vec![(INLINE_REPLY.into(), "Reply".into())];
    n.reply = Some(Box::new(crate::tray::Reply {
        placeholder: String::new(),
        send: crate::tray::reply_send(),
    }));
    n
}

/// Layout point inside balloon `i`'s button `k`, where the pointer finds it now.
fn button_spot(v: &NotifyView, i: usize, k: usize) -> (f64, f64) {
    let b = &v.stack[i];
    let d = b.drawn.as_ref().expect("painted");
    let (r, (ox, oy)) = (d.parts().buttons[k], d.origin());
    let (x, y) = b.hit_at(Instant::now());
    let mid =
        |at: i32, p: i32, o: i32, len: i32| f64::from(at + (p - o + len / 2) / b.target.scale());
    (mid(x, r.x, ox, r.width), mid(y, r.y, oy, r.height))
}

/// What the sender of notification `id` has been told since the last call.
fn signals_to(heard: &async_channel::Receiver<crate::tray::TrayCommand>, id: u32) -> Vec<String> {
    use crate::tray::TrayCommand;
    std::iter::from_fn(|| heard.try_recv().ok())
        .filter_map(|cmd| match cmd {
            TrayCommand::Replied { id: i, text } if i == id => Some(format!("replied {text}")),
            TrayCommand::NotificationClosed { id: i, reason } if i == id => {
                Some(format!("closed {reason}"))
            }
            TrayCommand::ActionInvoked { id: i, key, .. } if i == id => Some(key),
            _ => None,
        })
        .collect()
}

#[test]
fn a_reply_queued_behind_a_balloon_opens_its_field_and_sends_once_shown() {
    const A: u32 = 30;
    const ENTER: u32 = 28;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    show(&mut h.state, note(1, "Shot"));
    show(&mut h.state, reply_note(2, "Chat"));
    assert!(h.state.notify.queue.front().is_some_and(|q| q.is(2)));
    close(&mut h.state, 1, REASON_DISMISSED);
    h.until("the reply note shows", |s| {
        s.notify
            .stack
            .first()
            .is_some_and(|b| b.item.is(2) && b.drawn.is_some())
    });
    let (x, y) = button_spot(&h.state.notify, 0, 0);
    h.click(x, y);
    assert!(reply_focused(&h.state), "Reply opens the focused field");
    assert_eq!(signals_to(&heard, 2), Vec::<String>::new());
    for code in [A, ENTER] {
        h.key(code, true);
        h.key(code, false);
    }
    assert!(h.state.notify.stack.is_empty() && !reply_focused(&h.state));
    assert_eq!(signals_to(&heard, 2), ["replied a", "closed 2"]);
}

#[test]
fn a_reply_note_its_sender_closes_while_queued_never_shows() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    show(&mut h.state, note(1, "Shot"));
    show(&mut h.state, reply_note(2, "Chat"));
    close(&mut h.state, 2, REASON_CLOSED);
    assert!(h.state.notify.queue.is_empty());
    close(&mut h.state, 1, REASON_DISMISSED);
    assert!(h.state.notify.stack.is_empty());
    assert_eq!(signals_to(&heard, 2), ["closed 3"]);
}

#[test]
fn a_classic_balloon_under_the_pointer_keeps_its_time_left_until_the_pointer_leaves() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    show(&mut h.state, note(1, "Mail"));
    h.until("the balloon is drawn", |s| {
        s.notify.stack.first().is_some_and(|b| b.drawn.is_some())
    });
    assert_eq!(
        timeout_ms(h.state.notify.stack[0].item.note().unwrap()),
        Some(DEFAULT_MS)
    );
    let b = &h.state.notify.stack[0];
    let (r, (x, y)) = (
        b.drawn.as_ref().unwrap().parts().body,
        b.hit_at(Instant::now()),
    );
    let at = |o: i32, p: i32, len: i32| f64::from(o + (p + len / 2) / b.target.scale());
    let (cx, cy) = (at(x, r.x, r.width), at(y, r.y, r.height));
    h.pointer_to(cx, cy);
    h.run_for(DEFAULT_MS as u64 + 1000);
    assert!(balloon_up(&h.state), "held past its 7 s under the pointer");
    h.pointer_to(10.0, 10.0);
    h.run_for(1000);
    assert!(balloon_up(&h.state), "the time it had left still runs");
    h.run_for(DEFAULT_MS as u64);
    assert!(!balloon_up(&h.state), "gone once its time left ran out");
}

#[test]
fn buttons_skip_the_default_action_and_menu_rows_name_every_action() {
    let mut n = Notification::new(1, "Hi".into(), String::new());
    n.actions = vec![
        ("default".into(), String::new()),
        ("open".into(), "Open".into()),
        ("x".into(), String::new()),
        (INLINE_REPLY.into(), String::new()),
    ];
    assert_eq!(button_labels(&n), ["Open", "x", "Reply"]);
    let rows = action_items(&n.actions);
    assert_eq!(rows[0], MenuItem::entry("Open"));
    assert_eq!(rows[2], MenuItem::entry("x"));
    assert_eq!(rows[3], MenuItem::entry("Reply"));
    let amp = action_items(&[("k".into(), "Save & Quit".into())]);
    assert_eq!(amp[0], MenuItem::entry("Save & Quit"));
    assert_eq!(amp[0].access_key(), Some('s'));
}

#[test]
fn the_fourth_from_one_program_in_the_window_bursts() {
    let t0 = Instant::now();
    let at = |s| t0 + Duration::from_secs(s);
    let mut r = Arrivals::default();
    assert!(!r.arrived("Mail", at(0)));
    assert!(!r.arrived("Chat", at(1)));
    assert!(!r.arrived("Mail", at(2)));
    assert!(!r.arrived("Mail", at(3)));
    assert!(r.arrived("Mail", at(4)), "the fourth");
    assert!(!r.arrived("Chat", at(5)));
    let mut r = Arrivals::default();
    for s in [0, 4, 8] {
        r.arrived("Mail", at(s));
    }
    assert!(!r.arrived("Mail", at(11)), "the first fell out");
    let mut r = Arrivals::default();
    for s in 0..100 {
        r.arrived("Mail", at(s / 20));
    }
    for s in [12, 13, 14] {
        r.arrived("Mail", at(s));
    }
    assert!(
        r.arrived("Mail", at(15)),
        "a flood keeps the last four, still in the window"
    );
}

#[test]
fn programs_with_no_arrival_in_the_window_are_forgotten() {
    let t0 = Instant::now();
    let mut r = Arrivals::default();
    for i in 0..1000 {
        r.arrived(&format!("app{i}"), t0);
    }
    r.arrived("Mail", t0 + BURST_WINDOW + Duration::from_secs(1));
    for i in 0..1000 {
        r.arrived(&format!("late{i}"), t0 + BURST_WINDOW * 2);
    }
    assert_eq!(r.programs(), 1001, "Mail and the late thousand");
}

#[test]
fn a_burst_takes_its_programs_queued_balloons() {
    let mut q: VecDeque<Item> = [
        note(1, "Chat"),
        note(2, "Mail"),
        note(3, "Chat"),
        note(4, "Mail"),
    ]
    .into_iter()
    .map(Item::Note)
    .collect();
    let (taken, at) = take_queued(&mut q, "Mail");
    assert_eq!(taken.iter().map(|n| n.id).collect::<Vec<_>>(), [2, 4]);
    assert_eq!(at, Some(1));
    assert!(q.iter().all(|i| i.note().is_some_and(|n| n.app == "Chat")));
    assert_eq!(take_queued(&mut q, "Mail"), (Vec::new(), None));
}

#[test]
fn a_burst_leaves_critical_notes_out() {
    let mut crit = note(2, "Reprise");
    crit.urgency = Urgency::Critical;
    let (a, c) = (Item::Note(note(1, "Reprise")), Item::Note(crit.clone()));
    assert_eq!(fold_from(&[(&c, false), (&a, false)], "Reprise"), vec![1]);
    let mut q: VecDeque<Item> = [Item::Note(crit), Item::Note(note(3, "Reprise"))].into();
    let (taken, _) = take_queued(&mut q, "Reprise");
    assert_eq!(taken.iter().map(|n| n.id).collect::<Vec<_>>(), [3]);
    assert!(q.len() == 1 && q[0].is(2), "the critical one stays queued");
}

#[test]
fn a_burst_counts_and_lists_its_newest() {
    let mut b = Burst::new("Mail", "Mail");
    for id in 1..=5 {
        b.add(&note(id, "Mail"));
    }
    assert_eq!(b.title(), "5 new from Mail");
    assert_eq!(b.lines, ["n5", "n4", "n3"]);
    let mut empty = note(6, "Mail");
    empty.summary.clear();
    empty.body = "first line\nsecond".into();
    b.add(&empty);
    assert_eq!(b.lines[0], "first line");
}

#[test]
fn a_burst_keeps_the_first_app_icon_and_has_no_picture() {
    let src = |w: u32| IconSource {
        width: w,
        height: w,
        pixels: vec![0; (w * w) as usize],
    };
    let mut first = note(1, "Mail");
    first.image = vec![src(32)];
    let mut second = note(2, "Mail");
    second.app_icon = vec![src(16)];
    let mut b = Burst::new("Mail", "Mail");
    b.add(&first);
    assert!(!Item::Burst(b.clone()).has_app_icon());
    b.add(&second);
    let item = Item::Burst(b);
    assert_eq!(item.app_icon().sent[0].width, 16);
    assert_eq!(
        item.icon().sent[0].width,
        32,
        "Classic draws the first picture"
    );
    assert!(item.image().is_empty());
}

#[test]
fn a_burst_keeps_its_first_notices_art() {
    use reprisekit::trayart::TrayArt;
    let mut first = note(1, "Phone");
    first.art = Some(TrayArt::Phone);
    let mut second = note(2, "Phone");
    second.art = Some(TrayArt::Eject);
    let mut b = Burst::new("Phone", "Phone");
    b.add(&first);
    b.add(&second);
    let item = Item::Burst(b);
    assert_eq!(item.icon().art, Some(TrayArt::Phone), "the burst's picture");
    assert_eq!(item.app_icon().art, Some(TrayArt::Phone), "its badge");
}

fn items(ids: &[u32]) -> Vec<Item> {
    ids.iter().map(|&i| Item::Note(note(i, "Mail"))).collect()
}

#[test]
fn glass_shows_three_and_queues_the_fourth() {
    assert_eq!((visible_cap(true), visible_cap(false)), (3, 1));
    let mut q: VecDeque<Item> = items(&[4, 5]).into();
    assert!(fill(3, 3, &mut q).is_empty());
    assert_eq!(q.len(), 2);
}

#[test]
fn a_critical_note_jumps_the_queue_once_per_program_at_a_time() {
    let mut q = VecDeque::new();
    for item in items(&[4, 5]) {
        enqueue(&mut q, item);
    }
    for (id, app) in [(6, "Power"), (7, "Power"), (8, "Alarm")] {
        enqueue(&mut q, critical(id, app));
    }
    let came = fill(0, 5, &mut q);
    let ids: Vec<u32> = came.iter().filter_map(|i| i.note().map(|n| n.id)).collect();
    assert_eq!(
        ids,
        [6, 8, 7, 4, 5],
        "Power's second moves up once its first is out"
    );
    enqueue(&mut q, Item::Note(note(10, "Mail")));
    enqueue(&mut q, critical(9, "Power"));
    assert!(
        q[0].is(9),
        "with none of its own ahead, Power's next jumps again"
    );
}

fn queued_ids(q: &VecDeque<Item>) -> Vec<u32> {
    q.iter().filter_map(|i| i.note().map(|n| n.id)).collect()
}

#[test]
fn one_programs_critical_notes_come_up_in_arrival_order() {
    let mut q = VecDeque::new();
    enqueue(&mut q, Item::Note(note(10, "Mail")));
    for id in 1..=3 {
        enqueue(&mut q, critical(id, "Power"));
    }
    assert!(fill(0, 1, &mut q)[0].is(1));
    enqueue(&mut q, critical(4, "Power"));
    assert_eq!(queued_ids(&q), [2, 10, 3, 4]);
    let came = fill(0, 5, &mut q);
    let ids: Vec<u32> = came.iter().filter_map(|i| i.note().map(|n| n.id)).collect();
    assert_eq!(ids, [2, 3, 4, 10]);
}

#[test]
fn a_full_queue_drops_a_programs_oldest_critical_note_not_its_newest() {
    let mut q = VecDeque::new();
    let mut dropped = enqueue(&mut q, critical(1, "Power"));
    for id in 11..=16 {
        dropped.extend(enqueue(&mut q, Item::Note(note(id, "Mail"))));
    }
    dropped.extend(enqueue(&mut q, critical(2, "Power")));
    dropped.extend(enqueue(&mut q, critical(3, "Power")));
    assert_eq!(dropped, [1]);
    assert_eq!(queued_ids(&q), [2, 11, 12, 13, 14, 15, 16, 3]);
}

#[test]
fn a_program_flooding_critical_notes_loses_its_own_before_any_normal_one() {
    let mut q = VecDeque::new();
    let mut dropped = Vec::new();
    for id in 1..=MAX_QUEUED as u32 {
        dropped.extend(enqueue(&mut q, critical(id, "Power")));
    }
    dropped.extend(enqueue(&mut q, Item::Note(note(20, "Mail"))));
    dropped.extend(enqueue(&mut q, critical(21, "Alarm")));
    assert_eq!(dropped, [1, 2]);
    assert!(q[0].is(21), "another program's critical note still jumps");
    assert!(q.iter().any(|i| i.is(20)), "the normal note stays queued");
}

#[test]
fn over_a_modal_dialog_a_critical_note_comes_before_a_transient_one() {
    let mut transient = note(5, "Shot");
    transient.transient = true;
    let mut crit = note(6, "Power");
    crit.urgency = Urgency::Critical;
    let mut q: VecDeque<Item> = items(&[4]).into();
    q.extend([Item::Note(transient), Item::Note(crit)]);
    let came = fill_over_modal(0, 1, &mut q);
    assert!(came.len() == 1 && came[0].is(6));
    let came = fill_over_modal(0, 1, &mut q);
    assert!(came.len() == 1 && came[0].is(5));
    assert!(
        fill_over_modal(0, 1, &mut q).is_empty(),
        "a normal note waits"
    );
}

#[test]
fn a_leaving_sheet_lets_the_queue_head_in() {
    let mut q: VecDeque<Item> = items(&[4, 5]).into();
    let came = fill(2, 3, &mut q);
    assert!(came.len() == 1 && came[0].is(4));
    assert!(q.len() == 1 && q[0].is(5));
}

#[test]
fn hovering_pauses_every_clock_and_leaving_resumes() {
    let t0 = Instant::now();
    let mut c = Clock::start(Some(7000), t0);
    c.pause(t0 + Duration::from_secs(2));
    assert_eq!(c.due(), None);
    c.resume(t0 + Duration::from_secs(10));
    assert_eq!(c.due(), Some(t0 + Duration::from_secs(15)));
}

#[test]
fn a_critical_clock_never_runs() {
    assert_eq!(Clock::start(None, Instant::now()).due(), None);
}

#[test]
fn the_chip_counts_the_queue() {
    use reprisekit::controls::notifysheet::chip_label;
    assert_eq!(
        (chip_count(5, 3), chip_count(0, 3), chip_count(5, 1)),
        (Some(5), None, None)
    );
    assert_eq!(chip_label(5), "+5 more");
}

#[test]
fn a_replaced_visible_note_keeps_its_slot() {
    let shown = items(&[1, 2, 3]);
    let refs: Vec<&Item> = shown.iter().collect();
    assert_eq!((slot_of(&refs, 2), slot_of(&refs, 9)), (Some(1), None));
}

#[test]
fn a_burst_takes_every_same_app_sheet_but_a_reply() {
    let (a, b, c, d) = (
        Item::Note(note(1, "Mail")),
        Item::Note(note(2, "Chat")),
        Item::Note(note(3, "Mail")),
        Item::Note(note(4, "Mail")),
    );
    assert_eq!(
        fold_from(&[(&a, false), (&b, false), (&c, true), (&d, false)], "Mail"),
        vec![0, 3]
    );
}

fn balloon(scene: &mut crate::compositor::DeskScene, id: u32) -> Balloon {
    let tree = scene.tree_create(scene.root());
    Balloon {
        item: Item::Note(note(id, "Mail")),
        at: (0, 0),
        target: Target::plain(1),
        tree,
        glass_tree: scene.tree_create(tree),
        backdrop: None,
        buffer: scene.buffer_create(tree),
        shown_at: Instant::now() - Duration::from_secs(300),
        up_since: Instant::now(),
        clock: Clock::start(Some(DEFAULT_MS), Instant::now()),
        motion: Motion::settled_at(Instant::now()),
        drawn: None,
        open_drawn: 0.0,
        pane: None,
        held: None,
        hot: None,
        reply: None,
        pointer_in: false,
        serial: u64::from(id),
        tint: None,
        opening: SheetOpening::default(),
        bead: None,
        warm_gen: 0,
        glass: SheetGlass::default(),
        painted: None,
    }
}

/// Layers a worker painted for `b`'s Droplet, the job asking for them, and whether `b` would
/// still send that job.
fn warm_layers(b: &Balloon) -> (Option<WarmLayers>, impl Fn(&mut Balloon) -> bool + use<>) {
    let (job, wants) = warm_job(b);
    (Some(build_warm(job, &text())), wants)
}

/// A warm job for `b`'s Droplet, and whether `b` would still send it.
fn warm_job(b: &Balloon) -> (WarmJob, impl Fn(&mut Balloon) -> bool + use<>) {
    let (theme, text) = (theme_for(Interface::Glass), text());
    let ends = droplet_ends(
        &theme,
        &text,
        &b.item,
        false,
        Edge::Bottom,
        SheetShape::Droplet,
        "now",
    );
    let [shut, open] = ends.unwrap();
    let icons = SheetIcons::default();
    let job = SheetOpening::default()
        .warm_job(
            &SheetGlass::default(),
            &theme,
            &shut,
            &open,
            icons,
            None,
            true,
        )
        .unwrap();
    let wants = move |b: &mut Balloon| {
        b.opening
            .warm_job(
                &b.glass,
                &theme,
                &shut,
                &open,
                SheetIcons::default(),
                None,
                true,
            )
            .is_some()
    };
    (job, wants)
}

#[test]
fn a_warm_result_for_an_earlier_job_is_dropped() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut stack = vec![balloon(&mut scene, 1)];
    stack[0].warm_gen = 2;
    let (built, wants) = warm_layers(&stack[0]);
    assert!(!land_warm(&mut stack, 1, 1, built));
    assert!(wants(&mut stack[0]), "nothing installed");
    let (built, wants) = warm_layers(&stack[0]);
    assert!(land_warm(&mut stack, 1, 2, built));
    assert!(!wants(&mut stack[0]), "the current job's layers are in");
}

#[test]
fn a_fonts_redraw_drops_the_opening_layers_and_the_job_out_for_them() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut stack = vec![balloon(&mut scene, 1)];
    stack[0].warm_gen = 1;
    let (built, wants) = warm_layers(&stack[0]);
    assert!(land_warm(&mut stack, 1, 1, built));
    let (out, _) = warm_layers(&stack[0]);
    forget_openings(&mut stack);
    assert!(wants(&mut stack[0]), "the layers went");
    assert!(
        !land_warm(&mut stack, 1, 1, out),
        "a job sent before is dropped"
    );
}

#[test]
fn a_switch_away_from_droplets_frees_the_layers_and_glass_the_new_look_leaves_undrawn() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut stack = vec![balloon(&mut scene, 1)];
    stack[0].item = droplet_note();
    let (theme, text) = (theme_for(Interface::Glass), text());
    let ends = droplet_ends(
        &theme,
        &text,
        &stack[0].item,
        false,
        Edge::Bottom,
        SheetShape::Droplet,
        "now",
    );
    let [shut, open] = ends.unwrap();
    let warm = |b: &mut Balloon, lit: bool| {
        let built = b.opening.warm(
            &mut b.glass,
            &theme,
            &text,
            &shut,
            &open,
            SheetIcons::default(),
            None,
            None,
            lit,
        );
        (built, b.opening.builds(), b.glass.builds())
    };
    assert_eq!(
        warm(&mut stack[0], true),
        (true, 1, 2),
        "layers and the lit ends"
    );
    assert_eq!(warm(&mut stack[0], false), (true, 2, 4), "the plain ends");
    shed(&mut stack, true, true);
    assert_eq!(
        warm(&mut stack[0], true),
        (false, 2, 4),
        "Droplets keep both"
    );
    shed(&mut stack, true, false);
    assert_eq!(
        warm(&mut stack[0], true),
        (true, 1, 4),
        "the layers went; sheets keep their glass"
    );
    shed(&mut stack, false, false);
    assert_eq!(warm(&mut stack[0], true), (true, 1, 2), "both went");
}

#[test]
fn a_warm_job_that_panics_is_landed_as_none_and_not_sent_again() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut stack = vec![balloon(&mut scene, 1)];
    let (tx, jobs) = std::sync::mpsc::channel();
    for serial in [1, 2] {
        let job = warm_job(&stack[0]).0;
        tx.send(WarmSend {
            serial,
            generation: 1,
            fonts_landed: 0,
            target: Target::plain(1),
            job,
        })
        .unwrap();
    }
    drop(tx);
    let calls = std::cell::Cell::new(0);
    let landed = std::cell::RefCell::new(Vec::new());
    paint_warm_jobs(
        jobs,
        |job, text| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                panic!("a job that panics");
            }
            build_warm(job, text)
        },
        |serial, generation, built| {
            landed.borrow_mut().push((serial, generation, built));
            true
        },
    );
    let mut landed = landed.into_inner();
    let ok: Vec<_> = landed.iter().map(|(s, _, b)| (*s, b.is_some())).collect();
    assert_eq!(
        ok,
        [(1, false), (2, true)],
        "the painter outlives the panic"
    );
    let (_, wants) = warm_job(&stack[0]);
    stack[0].warm_gen = 1;
    assert!(wants(&mut stack[0]), "the job is out");
    let (serial, generation, built) = landed.remove(0);
    assert!(!land_warm(&mut stack, serial, generation, built));
    assert!(
        !wants(&mut stack[0]),
        "its content paints in frame from now on"
    );
    forget_openings(&mut stack);
    assert!(
        !wants(&mut stack[0]),
        "a fonts redraw does not send it again"
    );
}

#[test]
fn a_warm_result_for_a_balloon_gone_is_dropped() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut stack = vec![balloon(&mut scene, 1)];
    let (built, _) = warm_layers(&stack[0]);
    assert!(!land_warm(&mut stack, 9, 0, built));
}

#[test]
fn a_sliding_sheet_takes_the_pointer_where_it_is_drawn() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut b = balloon(&mut scene, 1);
    b.at = (100, 400);
    let t0 = Instant::now();
    b.motion.slide_by(90.0, t0, 250);
    assert_eq!(b.hit_at(t0), (100, 490));
    assert_eq!(b.hit_at(t0 + Duration::from_millis(300)), (100, 400));
}

/// Three Glass sheets stacked up from y 600, newest nearest the tray; returns the slot pitch.
fn sheets_at(scene: &mut crate::compositor::DeskScene) -> (NotifyView, i32) {
    let theme = theme_for(Interface::Glass);
    let mut stack: Vec<Balloon> = [3, 2, 1].map(|id| balloon(scene, id)).into();
    let mut pitch = 0;
    for (i, b) in stack.iter_mut().enumerate() {
        let d = lay_out(
            &theme,
            &text(),
            &b.item,
            false,
            Edge::Bottom,
            SheetShape::Lozenge,
            false,
            "now",
        );
        pitch = d.footprint().1 + 8;
        b.at = (100, 600 - i as i32 * pitch);
        b.drawn = Some(d);
    }
    let v = NotifyView {
        stack,
        ..NotifyView::default()
    };
    (v, pitch)
}

#[test]
fn a_lit_icon_button_tips_its_actions_label_and_a_labelled_one_none() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut b = balloon(&mut scene, 4);
    let Item::Note(n) = &mut b.item else {
        unreachable!()
    };
    n.actions = vec![
        ("default".into(), "Open".into()),
        ("archive".into(), "Archive".into()),
        ("reply".into(), "Reply".into()),
    ];
    n.action_icons.insert("archive".into(), red_icon());
    let mut v = NotifyView {
        stack: vec![b],
        ..NotifyView::default()
    };
    v.stack[0].hot = Some(NotifyHit::Button(0));
    assert_eq!(icon_tip(&v), Some((4, 0, "Archive".to_string())));
    v.stack[0].hot = Some(NotifyHit::Button(1));
    assert_eq!(icon_tip(&v), None, "a button showing its label has no tip");
    v.stack[0].hot = Some(NotifyHit::Close);
    assert_eq!(icon_tip(&v), None);
}

#[test]
fn closing_the_outermost_sheet_under_a_still_pointer_lets_the_stack_go() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let (x, y) = (200.0, f64::from(600 - 2 * pitch + 20));
    let now = Instant::now();
    point_at(&mut v, x, y, true, now);
    assert!(hovered(&v), "held while the pointer is on a sheet");
    v.stack.remove(2);
    assert!(hold_at(&mut v, x, y, now));
    assert!(!hovered(&v), "nothing rests under the pointer");
}

#[test]
fn a_sheet_sliding_into_a_closed_slot_keeps_the_stack_held() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let (x, y) = (200.0, f64::from(600 - pitch + 20));
    let now = Instant::now();
    point_at(&mut v, x, y, true, now);
    v.stack.remove(1);
    v.stack[1].at.1 += pitch;
    v.stack[1].motion.slide_by(-f64::from(pitch), now, 250);
    assert!(!hold_at(&mut v, x, y, now));
    assert!(
        hovered(&v),
        "held while the older sheet slides under the pointer"
    );
}

#[test]
fn a_halo_breakout_holds_the_stack_and_the_corner_beside_it_does_not() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut b = balloon(&mut scene, 1);
    b.at = (100, 600);
    b.drawn = Some(Drawn::Sheet(halo_sheet_layout(1).0));
    let mut v = NotifyView {
        stack: vec![b],
        ..NotifyView::default()
    };
    let now = Instant::now();
    let (well, beside) = ((130.0, 610.0), (400.0, 610.0));
    point_at(&mut v, well.0, well.1, true, now);
    assert!(hovered(&v), "the well above the sheet is the sheet");
    assert!(!hold_at(&mut v, well.0, well.1, now));
    assert!(hold_at(&mut v, beside.0, beside.1, now));
    assert!(!hovered(&v), "the bare corner right of the well lets go");
}

#[test]
fn a_sheet_sliding_away_from_a_still_pointer_lets_the_stack_go_once_settled() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let (x, y) = (200.0, f64::from(600 - 2 * pitch + 20));
    let now = Instant::now();
    point_at(&mut v, x, y, true, now);
    v.stack.remove(0);
    for b in &mut v.stack {
        b.at.1 += pitch;
        b.motion.slide_by(-f64::from(pitch), now, 250);
    }
    assert!(!hold_at(&mut v, x, y, now));
    assert!(hovered(&v), "held while a sheet is drawn under the pointer");
    assert!(hold_at(&mut v, x, y, now + Duration::from_millis(300)));
    assert!(
        !hovered(&v),
        "let go once the sheets settle clear of the pointer"
    );
}

#[test]
fn a_sheet_arriving_under_a_still_pointer_holds_the_stack() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let (x, y) = (200.0, f64::from(600 - pitch + 20));
    assert!(hold_at(&mut v, x, y, Instant::now()));
    assert!(hovered(&v), "held with no motion over the stack");
}

#[test]
fn a_press_with_no_motion_before_it_holds_the_stack() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let (x, y) = (200.0, f64::from(600 - pitch + 20));
    let hit = press_target(&mut v, x, y, Instant::now());
    assert!(matches!(hit, Some((1, _, NotifyHit::Body, _))));
    assert!(hovered(&v), "held from the press on");
}

/// Layout point inside sheet `i`'s close spot, at its rest place.
fn close_spot(v: &NotifyView, i: usize) -> (f64, f64) {
    let b = &v.stack[i];
    let d = b.drawn.as_ref().unwrap();
    let (c, (ox, oy)) = (d.parts().close, d.origin());
    (
        f64::from(b.at.0 + c.x - ox + 2),
        f64::from(b.at.1 + c.y - oy + 2),
    )
}

/// The newest sheet closes: the others ease down a slot over 250 ms.
fn close_newest(v: &mut NotifyView, pitch: i32, now: Instant) {
    v.stack.remove(0);
    for b in &mut v.stack {
        b.at.1 += pitch;
        b.motion.slide_by(-f64::from(pitch), now, 250);
    }
}

#[test]
fn a_step_before_a_slide_ends_runs_once_more_to_re_check_the_pointer() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let now = Instant::now();
    close_newest(&mut v, pitch, now);
    let (step, later) = (
        now + Duration::from_millis(249),
        now + Duration::from_millis(251),
    );
    assert!(
        keeps_stepping(&v, still(&v, step), later),
        "settled after the step began"
    );
    assert!(
        !keeps_stepping(&v, still(&v, later), later),
        "the next step ends it"
    );
}

#[test]
fn a_sheet_slid_out_from_under_a_still_pointer_loses_its_lit_close() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let (x, y) = close_spot(&v, 1);
    let now = Instant::now();
    point_at(&mut v, x, y, true, now);
    assert_eq!(v.stack[1].hot, Some(NotifyHit::Close));
    close_newest(&mut v, pitch, now);
    assert_eq!(
        rest_point(&mut v, x, y, true, now),
        None,
        "kept while sliding"
    );
    let settled = now + Duration::from_millis(300);
    assert_eq!(rest_point(&mut v, x, y, true, settled), Some((true, false)));
    assert_eq!(v.stack[0].hot, None, "the sheet slid away is dark");
    assert!(!v.stack[0].pointer_in);
}

#[test]
fn a_sheet_slid_under_a_still_pointer_lights_its_close() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, pitch) = sheets_at(&mut scene);
    let (x, y) = close_spot(&v, 1);
    let now = Instant::now();
    point_at(&mut v, x, y, true, now);
    close_newest(&mut v, pitch, now);
    rest_point(&mut v, x, y, true, now + Duration::from_millis(300));
    assert_eq!(v.stack[1].hot, Some(NotifyHit::Close));
    assert!(v.stack[1].pointer_in && hovered(&v));
}

/// Places and layouts for three Droplets by the taskbar, sheet `open` (if any) open.
fn droplet_slots(open: Option<usize>) -> Vec<((i32, i32), Drawn)> {
    let area = Rect::new(0, 0, 1920, 1040);
    let drawn: Vec<Drawn> = (0..3)
        .map(|i| {
            let t = if open == Some(i) { 1.0 } else { 0.0 };
            Drawn::Sheet(droplet_at(t, SheetShape::Droplet).0)
        })
        .collect();
    let footprints: Vec<(i32, i32)> = drawn.iter().map(Drawn::footprint).collect();
    let (spots, _) = place_stack(area, &footprints, None, Edge::Bottom);
    spots.into_iter().zip(drawn).collect()
}

fn place(v: &mut NotifyView, slots: &[((i32, i32), Drawn)]) {
    for (b, (at, d)) in v.stack.iter_mut().zip(slots) {
        b.at = *at;
        b.drawn = Some(d.clone());
    }
}

fn droplets(scene: &mut crate::compositor::DeskScene) -> NotifyView {
    let mut v = NotifyView {
        stack: [3, 2, 1].map(|id| balloon(scene, id)).into(),
        ..NotifyView::default()
    };
    for b in &mut v.stack {
        b.item = droplet_note();
    }
    place(&mut v, &droplet_slots(None));
    v
}

#[test]
fn a_droplet_slid_away_from_a_still_pointer_closes() {
    let (mut scene, e) = (crate::compositor::DeskScene::new(), glass_effects());
    let mut v = droplets(&mut scene);
    let (x, y) = close_spot(&v, 1);
    let now = Instant::now();
    point_at(&mut v, x, y, true, now);
    aim_stack(&mut v.stack, &e, now);
    assert_eq!(v.stack[1].motion.open.target(), 1.0);
    let pitch = v.stack[0].at.1 - v.stack[1].at.1;
    let open = now + Duration::from_millis(300);
    close_newest(&mut v, pitch, open);
    let settled = open + Duration::from_millis(300);
    rest_point(&mut v, x, y, true, settled);
    assert!(aim_stack(&mut v.stack, &e, settled));
    assert_eq!(v.stack[0].motion.open.target(), 0.0, "slid away, it closes");
    assert_eq!(v.stack[1].motion.open.target(), 1.0, "slid under, it opens");
}

#[test]
fn a_droplet_opening_under_a_still_pointer_stays_open_once_its_neighbours_move() {
    let (mut scene, e) = (crate::compositor::DeskScene::new(), glass_effects());
    let mut v = droplets(&mut scene);
    let (shut, open) = (droplet_slots(None), droplet_slots(Some(1)));
    let (at, d) = &shut[1];
    let ((ox, oy), (w, h)) = (d.origin(), d.size());
    assert_ne!(shut[2].0, open[2].0, "the older sheet is pushed");
    let now = Instant::now();
    let settled = now + Duration::from_millis(300);
    let mut tried = 0;
    for (lx, ly) in (0..w)
        .step_by(3)
        .flat_map(|lx| (0..h).step_by(3).map(move |ly| (lx, ly)))
    {
        if d.hit(lx, ly).is_none() {
            continue;
        }
        tried += 1;
        let (x, y) = (
            f64::from(at.0 + lx - ox) + 0.5,
            f64::from(at.1 + ly - oy) + 0.5,
        );
        place(&mut v, &shut);
        for b in &mut v.stack {
            b.motion = Motion::settled_at(now);
        }
        point_at(&mut v, x, y, true, now);
        aim_stack(&mut v.stack, &e, now);
        assert_eq!(v.stack[1].motion.open.target(), 1.0, "opens at ({x}, {y})");
        place(&mut v, &open);
        assert!(rest_point(&mut v, x, y, true, settled).is_some());
        assert!(
            !aim_stack(&mut v.stack, &e, settled),
            "nothing turns at ({x}, {y})"
        );
        assert!(v.stack[1].pointer_in, "still on it at ({x}, {y})");
    }
    assert!(tried > 100, "{tried} points on the shut sheet");
}

#[test]
fn a_picture_beside_the_slot_leaves_the_slot_to_the_stock_icon() {
    let theme = theme_for(Interface::Glass);
    let mut n = note(1, "Music");
    n.image = vec![IconSource {
        width: 48,
        height: 48,
        pixels: vec![0xFF00_00FF; 48 * 48],
    }];
    let lay = |shape| match lay_out(
        &theme,
        &text(),
        &Item::Note(n.clone()),
        false,
        Edge::Bottom,
        shape,
        false,
        "now",
    ) {
        Drawn::Sheet(l) => l,
        Drawn::Balloon(_) => unreachable!("Glass draws sheets"),
    };
    assert!(!slot_needs_icon(&lay(SheetShape::Lozenge), true));
    assert!(slot_needs_icon(&lay(SheetShape::Droplet), true));
    assert!(slot_needs_icon(&lay(SheetShape::Halo), true));
    assert!(slot_needs_icon(&lay(SheetShape::Lozenge), false));
}

#[test]
fn a_droplet_opening_under_a_still_pointer_keeps_the_stack_held() {
    let mut scene = crate::compositor::DeskScene::new();
    let theme = theme_for(Interface::Glass);
    let mut b = balloon(&mut scene, 1);
    if let Item::Note(n) = &mut b.item {
        n.actions = vec![("later".into(), "Later".into())];
        n.body = "Lunch at noon? The usual place by the river. Bring the photos.".into();
    }
    let lay = |t| {
        lay_out_open(
            &theme,
            &text(),
            &b.item,
            false,
            Edge::Bottom,
            SheetShape::Droplet,
            "now",
            t,
        )
        .0
    };
    let (shut, half) = (lay(0.0), lay(0.5));
    let bottom = 1000;
    b.at = (1550, bottom - shut.footprint().1);
    b.drawn = Some(shut);
    let mut v = NotifyView {
        stack: vec![b],
        ..NotifyView::default()
    };
    let (x, y) = (1700.0, f64::from(bottom - 10));
    let now = Instant::now();
    point_at(&mut v, x, y, true, now);
    v.stack[0].at.1 = bottom - half.footprint().1;
    v.stack[0].drawn = Some(half);
    assert!(!hold_at(&mut v, x, y, now));
    assert!(hovered(&v), "held while the sheet grows away from the bar");
    assert!(matches!(
        press_target(&mut v, x, y, now),
        Some((0, _, NotifyHit::Body, _))
    ));
}

#[test]
fn a_close_press_on_an_opening_droplet_is_taken() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, _) = sheets_at(&mut scene);
    let now = Instant::now();
    let began = now - Duration::from_millis(100);
    v.stack[0].motion.open = Tween::new(0.0, 1.0, began, 250, Ease::OutCubic);
    let (x, y) = close_spot(&v, 0);
    assert!(matches!(
        press_target(&mut v, x, y, now),
        Some((0, _, NotifyHit::Close, _))
    ));
}

#[test]
fn a_close_press_before_an_opening_droplet_shows_its_close_is_ignored() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, _) = sheets_at(&mut scene);
    let now = Instant::now();
    v.stack[0].motion.open = Tween::new(0.0, 1.0, now, 250, Ease::OutCubic);
    let (x, y) = close_spot(&v, 0);
    assert!(press_target(&mut v, x, y, now).is_none());
}

#[test]
fn a_droplet_dismissed_mid_open_is_gone_on_its_close_time() {
    let (t0, e) = (Instant::now(), glass_effects());
    let mut m = Motion::settled_at(t0);
    m.aim_open(1.0, &e, t0);
    let t1 = t0 + Duration::from_millis(10);
    m.leave(&e, t1);
    let gone = t1 + Duration::from_millis(u64::from(e.window_close_ms));
    assert!(e.window_close_ms < e.window_open_ms - 10);
    assert!(m.settled(gone));
}

#[test]
fn a_close_press_on_a_sliding_sheet_is_ignored_and_its_body_still_takes_one() {
    let mut scene = crate::compositor::DeskScene::new();
    let (mut v, _) = sheets_at(&mut scene);
    let now = Instant::now();
    let (x, y) = close_spot(&v, 0);
    assert!(matches!(
        press_target(&mut v, x, y, now),
        Some((0, _, NotifyHit::Close, _))
    ));
    v.stack[0].motion.slide_by(-10.0, now, 250);
    let y = y - 10.0;
    assert!(press_target(&mut v, x, y, now).is_none());
    assert!(matches!(
        press_target(&mut v, 200.0, y + 20.0, now),
        Some((0, _, NotifyHit::Body, _))
    ));
}

fn ids(items: &[Item]) -> Vec<u32> {
    items
        .iter()
        .filter_map(|i| i.note().map(|n| n.id))
        .collect()
}

#[test]
fn the_newest_sheet_stays_nearest_the_tray_across_caps_3_1_3() {
    let mut stack = items(&[3, 2, 1]);
    let mut queue: VecDeque<Item> = items(&[4]).into();
    let mut set_cap = |stack: &mut Vec<Item>, cap| {
        for item in overflow(stack, cap, |_| false) {
            queue.push_front(item);
        }
        for item in fill(stack.len(), cap, &mut queue) {
            stack.insert(0, item);
        }
        ids(&queue.iter().cloned().collect::<Vec<_>>())
    };
    assert_eq!(set_cap(&mut stack, 1), vec![2, 3, 4]);
    assert_eq!(ids(&stack), vec![1]);
    assert_eq!(set_cap(&mut stack, 3), vec![4]);
    assert_eq!(ids(&stack), vec![3, 2, 1]);
}

#[test]
fn a_smaller_cap_keeps_the_replying_sheet() {
    let mut stack = vec![1, 2, 3];
    assert_eq!(overflow(&mut stack, 1, |&n| n == 2), vec![1, 3]);
    assert_eq!(stack, vec![2]);
}

#[test]
fn a_replace_redraws_in_its_slot_and_leaves_the_others() {
    let mut scene = crate::compositor::DeskScene::new();
    let mut stack: Vec<Balloon> = [1, 2, 3].map(|id| balloon(&mut scene, id)).into();
    let trees: Vec<TreeId> = stack.iter().map(|b| b.tree).collect();
    let mut n = note(2, "Mail");
    n.summary = "edited".into();
    renew(&mut stack[1], n, 9, None);
    let ids: Vec<u32> = stack
        .iter()
        .filter_map(|b| b.item.note())
        .map(|n| n.id)
        .collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(
        stack.iter().map(|b| b.tree).collect::<Vec<_>>(),
        trees,
        "same trees, no arrival"
    );
    assert_eq!(stack[1].item.note().unwrap().summary, "edited");
    assert_eq!(stack[1].serial, 9);
    assert!(
        stack[1].shown_at.elapsed() < Duration::from_secs(60),
        "its age starts over"
    );
    assert_eq!((stack[0].serial, stack[2].serial), (1, 3));
}

#[test]
fn a_new_burst_takes_the_oldest_taken_slot() {
    let mut stack = vec!['a', 'b', 'c', 'd', 'e'];
    let gone = fold_in(&mut stack, &[1, 3], Some('B'));
    assert_eq!(stack, ['a', 'c', 'B', 'e']);
    assert_eq!(gone, ['d', 'b']);
    let mut stack = vec!['a', 'b', 'c'];
    fold_in(&mut stack, &[2], Some('B'));
    assert_eq!(stack, ['a', 'b', 'B']);
}

#[test]
fn hiding_balloons_clears_every_visible_sheet() {
    let (mut stack, mut leaving) = (vec![1, 2, 3], vec![9]);
    assert_eq!(take_all(&mut stack, &mut leaving), vec![1, 2, 3, 9]);
    assert!(stack.is_empty() && leaving.is_empty());
}

fn glass_effects() -> EffectsConfig {
    EffectsConfig::default_for(Interface::Glass)
}

#[test]
fn with_window_animations_off_sheets_appear_settled() {
    let t0 = Instant::now();
    let off = EffectsConfig {
        window_animation: false,
        ..glass_effects()
    };
    let m = Motion::arrive(&off, t0);
    assert!(m.settled(t0));
    assert_eq!(m.k.value(t0), 1.0);
}

#[test]
fn under_reduce_motion_sheets_and_droplets_arrive_open_and_leave_at_once() {
    let t0 = Instant::now();
    let c = crate::config::Config::parse(
        "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n",
    )
    .unwrap();
    let e = c.effects;
    assert!(Motion::arrive(&e, t0).settled(t0));
    let mut drip = Motion::drip(&e, t0);
    assert!(drip.settled(t0));
    assert!(drip.aim_open(1.0, &e, t0));
    assert!(drip.settled(t0), "a Droplet opens at once");
    drip.leave(&e, t0);
    assert!(drip.settled(t0));
    assert_eq!(drip.k.value(t0), 0.0, "gone at once");
}

#[test]
fn a_sheet_arrives_over_the_window_open_time_and_leaves_over_the_close_time() {
    let (t0, e) = (Instant::now(), glass_effects());
    let mut m = Motion::arrive(&e, t0);
    assert_eq!(m.k.value(t0), 0.0);
    assert!(
        !m.settled(t0 + Duration::from_millis(249)) && m.settled(t0 + Duration::from_millis(250))
    );
    let t1 = t0 + Duration::from_millis(300);
    m.leave(&e, t1);
    assert!(!m.settled(t1 + Duration::from_millis(199)));
    assert_eq!(m.k.value(t1 + Duration::from_millis(200)), 0.0);
}

#[test]
fn a_slide_retargets_from_its_current_offset() {
    let t0 = Instant::now();
    let mut m = Motion::settled_at(t0);
    m.slide_by(104.0, t0, 250);
    assert_eq!(396.0 + m.offset(t0), 500.0, "starts where it was");
    let mid = t0 + Duration::from_millis(100);
    let seen = 396.0 + m.offset(mid);
    m.slide_by(-104.0, mid, 250);
    assert!((500.0 + m.offset(mid) - seen).abs() < 1e-9, "no jump");
    assert_eq!(m.offset(mid + Duration::from_millis(250)), 0.0);
}

#[test]
fn a_repaint_in_the_same_slot_starts_no_slide_and_no_step() {
    let t0 = Instant::now();
    let mut scene = crate::compositor::DeskScene::new();
    let mut v = NotifyView::default();
    v.stack.push(balloon(&mut scene, 1));
    follow_slot(
        &mut v.stack[0].motion,
        (400, 100),
        (400, 100),
        false,
        t0,
        250,
    );
    assert!(still(&v, t0), "settled, so nothing steps");
    follow_slot(
        &mut v.stack[0].motion,
        (400, 100),
        (296, 100),
        false,
        t0,
        250,
    );
    assert!(!still(&v, t0));
    assert_eq!(v.stack[0].motion.offset(t0), 104.0);
}

#[test]
fn a_sheet_growing_in_place_keeps_its_anchored_edge_still() {
    let t0 = Instant::now();
    let mut up = Motion::settled_at(t0);
    follow_slot(&mut up, (400, 100), (360, 140), false, t0, 250);
    assert!(up.settled(t0), "a stack growing up holds the bottom");
    let mut down = Motion::settled_at(t0);
    follow_slot(&mut down, (40, 100), (40, 140), true, t0, 250);
    assert!(down.settled(t0), "a stack growing down holds the top");
    follow_slot(&mut down, (40, 100), (80, 100), true, t0, 250);
    assert_eq!(down.offset(t0), -40.0);
}

#[test]
fn a_hovered_droplet_opens_and_a_replying_one_stays_open() {
    assert_eq!(
        [
            open_target(true, false),
            open_target(false, true),
            open_target(false, false)
        ],
        [1.0, 1.0, 0.0]
    );
}

#[test]
fn a_droplet_arrives_over_the_drip_time() {
    let (t0, e) = (Instant::now(), glass_effects());
    let m = Motion::drip(&e, t0);
    assert!(
        !m.settled(t0 + Duration::from_millis(599)) && m.settled(t0 + Duration::from_millis(600))
    );
    let off = EffectsConfig {
        window_animation: false,
        ..e
    };
    assert!(Motion::drip(&off, t0).settled(t0));
}

#[test]
fn a_leaving_droplet_poses_like_any_sheet() {
    let (t0, e) = (Instant::now(), glass_effects());
    let mut m = Motion::drip(&e, t0);
    assert!(m.drip);
    m.leave(&e, t0 + Duration::from_millis(100));
    assert!(!m.drip);
}

#[test]
fn a_droplet_opens_over_the_open_time_and_closes_over_the_close_time() {
    let (t0, e) = (Instant::now(), glass_effects());
    let ms = Duration::from_millis;
    let mut m = Motion::settled_at(t0);
    assert!(m.aim_open(1.0, &e, t0));
    assert!(!m.aim_open(1.0, &e, t0 + ms(10)), "already on its way");
    assert!(!m.settled(t0 + ms(249)) && m.settled(t0 + ms(250)));
    assert_eq!(m.open.value(t0 + ms(250)), 1.0);
    let t1 = t0 + ms(300);
    m.aim_open(0.0, &e, t1);
    assert!(!m.settled(t1 + ms(199)));
    assert_eq!(m.open.value(t1 + ms(200)), 0.0);
    let off = EffectsConfig {
        window_animation: false,
        ..e
    };
    let mut m = Motion::settled_at(t0);
    m.aim_open(1.0, &off, t0);
    assert!(m.settled(t0));
}

fn droplet_note() -> Item {
    let mut n = note(1, "Chat");
    n.body = "Lunch at noon?\nThe usual place.\nBring the photos.".into();
    Item::Note(n)
}

fn droplet_at(t: f64, shape: SheetShape) -> (SheetLayout, Option<[SheetLayout; 2]>) {
    let (drawn, ends) = lay_out_open(
        &theme_for(Interface::Glass),
        &text(),
        &droplet_note(),
        false,
        Edge::Bottom,
        shape,
        "now",
        t,
    );
    let Drawn::Sheet(lay) = drawn else {
        panic!("a sheet")
    };
    (lay, ends)
}

#[test]
fn an_opening_droplet_lays_out_between_its_ends() {
    let (shut, ends) = droplet_at(0.0, SheetShape::Droplet);
    assert!(!shut.expanded);
    assert_eq!(shut.sheet.height, 68);
    assert_eq!(ends.as_ref().map(|[c, _]| c), Some(&shut));
    let (open, ends) = droplet_at(1.0, SheetShape::Droplet);
    assert!(open.expanded);
    assert_eq!(ends.as_ref().map(|[_, e]| e), Some(&open));
    let (half, ends) = droplet_at(0.5, SheetShape::Droplet);
    let [c, e] = ends.expect("both ends while it opens");
    assert_eq!((c, &e), (shut, &open));
    assert!(half.sheet.height > 68 && half.sheet.height < e.sheet.height);
    let (lozenge, none) = droplet_at(0.5, SheetShape::Lozenge);
    assert!(none.is_none() && !lozenge.expanded);
}

#[test]
fn a_droplet_opening_by_the_taskbar_keeps_its_bottom_still() {
    let t0 = Instant::now();
    let area = Rect::new(0, 0, 1920, 1040);
    let size = |t| {
        let fp = droplet_at(t, SheetShape::Droplet).0.footprint;
        (fp.width, fp.height)
    };
    let (shut, open) = (size(0.0), size(1.0));
    let slot = |s: (i32, i32)| place_stack(area, &[s], None, Edge::Bottom).0[0];
    let (was, now_at) = (slot(shut), slot(open));
    assert_eq!(was.1 + shut.1, now_at.1 + open.1);
    let mut m = Motion::settled_at(t0);
    follow_slot(&mut m, (was.1, shut.1), (now_at.1, open.1), false, t0, 250);
    assert!(m.settled(t0), "no dip toward the taskbar");
}

#[test]
fn a_droplet_pane_is_its_footprint_with_the_droplet_corner() {
    let t = theme_for(Interface::Glass).scaled(2);
    let Drawn::Sheet(lay) = lay_out(
        &t,
        &text(),
        &droplet_note(),
        false,
        Edge::Bottom,
        SheetShape::Droplet,
        false,
        "now",
    ) else {
        panic!()
    };
    let pane = sheet_glass(&lay, t.look.style().unwrap().notify.as_ref().unwrap(), 2);
    assert_eq!(pane.shapes.len(), 1);
    assert_eq!(pane.shapes[0].rect, Rect::new(0, 0, 360, 68));
    assert_eq!(
        pane.shapes[0].corner,
        &reprisekit::glass::notify::DROPLET_CORNER[..]
    );
}

#[test]
fn critical_and_unnamed_notifications_never_fold() {
    assert!(foldable(&note(1, "Mail")));
    assert!(!foldable(&note(1, "")));
    let mut crit = note(1, "Mail");
    crit.urgency = Urgency::Critical;
    assert!(!foldable(&crit));
    assert!(!foldable(&note(u32::MAX, OWN_APP)));
}

/// Each tree's index among the scene root's children, bottom first.
fn depth(scene: &crate::compositor::DeskScene, b: &Balloon) -> usize {
    let root = scene.root();
    let at = scene
        .children(root)
        .iter()
        .position(|c| *c == b.tree.into());
    at.expect("a sheet's tree under the root")
}

#[test]
fn a_closed_sheet_goes_under_every_sheet_in_the_stack() {
    let mut scene = crate::compositor::DeskScene::new();
    let now = Instant::now();
    let mut stack: Vec<Balloon> = (1..=3).map(|id| balloon(&mut scene, id)).collect();
    let mut gone = stack.remove(1);
    gone.motion.leave(&glass_effects(), now);
    let leaving = vec![gone];
    restack(&mut scene, &stack, &leaving, now);
    let low = depth(&scene, &leaving[0]);
    assert!(stack.iter().all(|b| depth(&scene, b) > low));
    assert_eq!(low, 0, "the leaving tree is the lowest of the three");
}

#[test]
fn a_foreign_overlay_node_between_sheets_keeps_its_index() {
    let mut scene = crate::compositor::DeskScene::new();
    let now = Instant::now();
    let mut gone = balloon(&mut scene, 1);
    let foreign = scene.tree_create(scene.root());
    let stack = vec![balloon(&mut scene, 2)];
    gone.motion.leave(&glass_effects(), now);
    let mut new = balloon(&mut scene, 3);
    new.motion = Motion::arrive(&glass_effects(), now);
    let stack = vec![new, stack.into_iter().next().unwrap()];
    restack(&mut scene, &stack, &[gone], now);
    let root = scene.root();
    let at = scene
        .children(root)
        .iter()
        .position(|c| *c == foreign.into());
    assert_eq!(at, Some(1), "the foreign node stays second from the bottom");
}

#[test]
fn an_arriving_sheet_sits_under_resting_ones_and_over_leaving_ones() {
    let mut scene = crate::compositor::DeskScene::new();
    let now = Instant::now();
    let mut leaving = vec![balloon(&mut scene, 1)];
    leaving[0].motion.leave(&glass_effects(), now);
    let mut stack = vec![balloon(&mut scene, 2), balloon(&mut scene, 3)];
    let mut new = balloon(&mut scene, 4);
    new.motion = Motion::arrive(&glass_effects(), now);
    stack.insert(0, new);
    restack(&mut scene, &stack, &leaving, now);
    let order: Vec<usize> = [&leaving[0], &stack[0], &stack[1], &stack[2]]
        .iter()
        .map(|b| depth(&scene, b))
        .collect();
    assert_eq!(
        order,
        vec![0, 1, 2, 3],
        "leaving, arriving, then the resting two"
    );
    let done = now + Duration::from_secs(10);
    assert_eq!(band(&stack[0].motion, false, done), Band::Resting);
}

/// Clicks a notification of process `pid`, then window `mail` asks to raise with the token the
/// click handed the program, after a click into window `other` when `turned`: whether `mail`
/// took the keyboard. One that did not flashes.
fn raised_by_the_clicks_token(pid: i32, turned: bool) -> bool {
    use crate::tray::{TrayCommand, TrayEvent};
    use std::os::fd::AsRawFd;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (tx, wake, heard) = crate::tray::headless(&mut h.state);
    let mut c = h.connect();
    let mail = h.map_toplevel(&mut c, "mail", 300, 200);
    let other = h.map_toplevel(&mut c, "other", 300, 200);
    assert_eq!(h.state.focused, Some(other.id));

    let mut n = note(7, "Mail");
    n.actions = vec![("default".into(), "Open".into())];
    n.pid = Some(pid);
    tx.send(TrayEvent::Notify(n)).expect("send");
    // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
    let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    assert_eq!(wrote, 8);
    h.dispatch();
    invoke(&mut h.state, 7, "default");

    let token = std::iter::from_fn(|| heard.try_recv().ok())
        .find_map(|cmd| match cmd {
            TrayCommand::ActionInvoked { id: 7, key, token } if key == "default" => token,
            _ => None,
        })
        .expect("ActionInvoked carries a token");
    if turned {
        h.click_into(&mut c, other);
    }
    c.activate(&token, mail);
    h.roundtrip(&mut c);
    let raised = h.state.focused == Some(mail.id);
    let flashing = h.state.win(mail.id).is_some_and(|w| w.attention.is_some());
    assert!(raised || flashing, "a window left behind flashes");
    raised
}

#[test]
fn a_notification_click_hands_its_program_a_token_that_raises_its_window() {
    assert!(raised_by_the_clicks_token(i32::MAX - 637, false));
}

#[test]
fn a_notification_clicks_token_raises_nothing_after_a_click_into_another_window() {
    assert!(!raised_by_the_clicks_token(i32::MAX - 907, true));
}

/// Clicks a notification with `desktop-entry` `hint`, then activates the `app_id` window of entry
/// `desktop_id` twice with its own tokens: whether each activation focused it.
fn raise_without_token(desktop_id: &str, app_id: &str, hint: &str) -> (bool, bool) {
    use crate::tray::TrayEvent;
    use std::os::fd::AsRawFd;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![reprisefs::apps::AppEntry {
        plain_name: None,
        name: "Mail".into(),
        exec_line: String::new(),
        terminal: false,
        id: desktop_id.parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: Vec::new(),
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    }];
    let (tx, wake, _heard) = crate::tray::headless(&mut h.state);
    let mut c = h.connect();
    let mail = h.map_toplevel(&mut c, app_id, 300, 200);
    let other = h.map_toplevel(&mut c, "other", 300, 200);
    let mut n = note(7, &crate::tray::notify::program_key(Some(hint), "Mail"));
    n.actions = vec![("default".into(), "Open".into())];
    tx.send(TrayEvent::Notify(n)).expect("send");
    // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
    let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    assert_eq!(wrote, 8);
    h.dispatch();
    invoke(&mut h.state, 7, "default");

    let (own_token, _) = h.state.activation.create_external_token(None);
    c.activate(own_token, mail);
    h.roundtrip(&mut c);
    let first = h.state.focused == Some(mail.id);
    h.state.focus_window(other.id);
    let (own_token, _) = h.state.activation.create_external_token(None);
    c.activate(own_token, mail);
    h.roundtrip(&mut c);
    (first, h.state.focused == Some(mail.id))
}

/// Clicks notification `n` from a program running as `pid`, whose `chat` window waits behind
/// another program's, then activates `chat` with a token it minted itself: whether it focused.
fn raise_on_own_token(pid: i32, entry: Option<&str>, n: Notification) -> bool {
    use crate::tray::TrayEvent;
    use std::os::fd::AsRawFd;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.app_index = (entry.into_iter())
        .map(|id| reprisefs::apps::AppEntry {
            plain_name: None,
            name: "Mail".into(),
            exec_line: String::new(),
            terminal: false,
            id: id.parse().unwrap(),
            icon: None,
            startup_wm_class: None,
            categories: Vec::new(),
            mime_types: Vec::new(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
            origin: None,
            added_from: None,
        })
        .collect();
    let (tx, wake, _heard) = crate::tray::headless(&mut h.state);
    let mut c = h.connect_as(pid);
    let chat = h.map_toplevel(&mut c, "org.example.Mail", 300, 200);
    let mut other = h.connect();
    let busy = h.map_toplevel(&mut other, "busy", 300, 200);
    h.state.focus_window(busy.id);
    h.roundtrip(&mut other);
    let id = n.id;
    tx.send(TrayEvent::Notify(n)).expect("send");
    // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
    let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    assert_eq!(wrote, 8);
    h.dispatch();
    invoke(&mut h.state, id, "default");
    let (own_token, _) = h.state.activation.create_external_token(None);
    c.activate(own_token, chat);
    h.roundtrip(&mut c);
    h.state.focused == Some(chat.id)
}

#[test]
fn a_notification_click_lets_its_sending_process_raise_its_window_on_its_own_token() {
    const PID: i32 = i32::MAX - 414;
    let mut n = note(8, "Chat");
    n.actions = vec![("default".into(), "Open".into())];
    n.pid = Some(PID);
    assert!(raise_on_own_token(PID, None, n));
}

#[test]
fn a_notification_click_grants_its_senders_own_program_and_not_the_one_its_key_names() {
    let mut n = note(9, "org.example.Mail");
    n.actions = vec![("default".into(), "Open".into())];
    n.app_id = Some("org.example.Chat".into());
    assert!(
        !raise_on_own_token(i32::MAX - 415, Some("org.example.Mail.desktop"), n),
        "the key names Mail, the sender runs as Chat"
    );
}

#[test]
fn a_notification_click_lets_its_program_raise_its_window_without_the_token() {
    let raised = raise_without_token(
        "org.example.Mail.desktop",
        "org.example.Mail",
        "org.example.Mail",
    );
    assert_eq!(raised, (true, false), "raised once");
}

#[test]
fn a_notification_from_an_app_id_ending_in_desktop_grants_its_own_file_the_raise() {
    let raised = raise_without_token(
        "org.telegram.desktop.desktop",
        "org.telegram.desktop",
        "org.telegram.desktop",
    );
    assert_eq!(raised, (true, false), "raised once");
}

#[test]
fn a_notification_click_grants_the_raise_to_a_file_named_in_another_case() {
    let raised = raise_without_token(
        "org.example.Mail.desktop",
        "org.example.mail",
        "org.example.mail",
    );
    assert_eq!(raised, (true, false), "raised once");
}

#[test]
fn a_notification_click_lets_its_senders_next_window_take_focus() {
    use crate::tray::TrayEvent;
    use std::os::fd::AsRawFd;
    const SENDER: i32 = i32::MAX - 638;
    const STRANGER: i32 = i32::MAX - 639;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (tx, wake, _heard) = crate::tray::headless(&mut h.state);
    let mut editor = h.connect();
    let typing = h.map_toplevel(&mut editor, "editor", 300, 200);
    let mut stranger = h.connect_as(STRANGER);
    h.map_toplevel(&mut stranger, "stranger", 300, 200);
    assert_eq!(
        h.state.focused,
        Some(typing.id),
        "another program's window maps behind the focused one"
    );

    let mut n = note(8, "Mail");
    n.actions = vec![("default".into(), "Open".into())];
    n.pid = Some(SENDER);
    tx.send(TrayEvent::Notify(n)).expect("send");
    // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
    let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    assert_eq!(wrote, 8);
    h.dispatch();
    invoke(&mut h.state, 8, "default");

    let mut sender = h.connect_as(SENDER);
    let mail = h.map_toplevel(&mut sender, "mail", 300, 200);
    assert_eq!(
        h.state.focused,
        Some(mail.id),
        "the clicked notification's program maps its window in front"
    );
}

#[test]
fn a_notification_clicks_sender_maps_its_next_window_behind_after_a_click_elsewhere() {
    use crate::tray::TrayEvent;
    use std::os::fd::AsRawFd;
    const SENDER: i32 = i32::MAX - 509;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (tx, wake, _heard) = crate::tray::headless(&mut h.state);
    let mut editor = h.connect();
    let typing = h.map_toplevel(&mut editor, "editor", 300, 200);
    let mut n = note(8, "Mail");
    n.actions = vec![("default".into(), "Open".into())];
    n.pid = Some(SENDER);
    tx.send(TrayEvent::Notify(n)).expect("send");
    // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
    let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    assert_eq!(wrote, 8);
    h.dispatch();
    h.state.turns.input_to(None);
    invoke(&mut h.state, 8, "default");
    h.click_into(&mut editor, typing);

    let mut sender = h.connect_as(SENDER);
    let mail = h.map_toplevel(&mut sender, "mail", 300, 200);
    assert_eq!(
        h.state.focused,
        Some(typing.id),
        "the editor keeps the keyboard"
    );
    let flashing = h.state.win(mail.id).is_some_and(|w| w.attention.is_some());
    assert!(flashing, "the mail window's task button flashes");
}

#[test]
fn a_sheet_draws_and_asks_for_frames_only_on_its_output() {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    let a = h.output("TEST-1", 1024, 768);
    let b = h.output("TEST-2", 1024, 768);
    show(&mut h.state, note(1, "Mail"));
    h.run_for(50);
    let v = &h.state.notify;
    assert_eq!(frame_outputs(v), Some(vec![a.clone()]));
    let scene = &h.state.scene;
    let (tree, buffer) = (v.stack[0].tree, v.stack[0].buffer);
    let beside = reprisescene::output_rect(&b).expect("TEST-2's place");
    let (at, _) = scene.coords(buffer).expect("the sheet's place");
    let size = scene.buffer_size(buffer).expect("the sheet's canvas");
    assert!(
        Rectangle::new(at, size).overlaps(beside),
        "the shadow reaches past TEST-1's edge"
    );
    let shown = scene.extents(tree).expect("the sheet shows");
    assert!(!shown.overlaps(beside), "cut at TEST-1's edge: {shown:?}");
    assert_eq!(scene.outputs_of(tree), vec![a]);
    crate::backend::take_asks();
    h.state.redraw_changed(|s| s.scene.set_opacity(tree, 0.5));
    let asked: Vec<String> = (crate::backend::take_asks().into_iter())
        .map(|(o, _)| o)
        .collect();
    assert!(
        !asked.is_empty() && asked.iter().all(|o| o == "TEST-1"),
        "a change to the sheet asks TEST-1 alone: {asked:?}"
    );
}

#[test]
fn a_low_urgency_balloon_and_the_sound_key_off_are_silent() {
    let mut n = note(1, "Mail");
    n.sound = Some(repriseaudio::sounds::Sound::Name("bell".into()));
    let on = crate::config::NotificationsConfig::default();
    let off = crate::config::NotificationsConfig {
        sound: false,
        ..on.clone()
    };
    assert_eq!(balloon_sound(&n, &on), n.sound.as_ref());
    assert_eq!(balloon_sound(&n, &off), None);
    n.urgency = Urgency::Critical;
    assert_eq!(balloon_sound(&n, &on), n.sound.as_ref());
    n.urgency = Urgency::Low;
    assert_eq!(balloon_sound(&n, &on), None);
}

#[test]
fn a_program_with_sounds_off_is_silent_even_when_critical() {
    let mut n = note(1, "Mail");
    n.sound = Some(repriseaudio::sounds::Sound::Name("bell".into()));
    n.urgency = Urgency::Critical;
    let cfg = crate::config::NotificationsConfig {
        no_sounds: vec!["mail".into()],
        ..Default::default()
    };
    assert_eq!(balloon_sound(&n, &cfg), None);
    assert_eq!(
        balloon_sound(&note(2, "Chat"), &cfg),
        None,
        "Chat sent no sound"
    );
    let mut chat = note(3, "Chat");
    chat.sound = n.sound.clone();
    assert_eq!(balloon_sound(&chat, &cfg), chat.sound.as_ref());
}

#[test]
fn a_program_with_balloons_off_goes_to_the_history_and_its_critical_ones_show() {
    let config = "[notifications]\nno_balloons = [\"Mail\"]\n";
    let mut h = crate::harness::Harness::with_config(crate::config::Config::parse(config).unwrap());
    h.output("TEST-1", 1024, 768);
    show(&mut h.state, note(1, "Mail"));
    assert!(!balloon_up(&h.state), "no balloon for Mail");
    assert!(
        h.state.notify.log.get(1).is_some_and(|e| e.open),
        "in the history, open"
    );
    assert!(
        h.state.notify.log.held.is_empty(),
        "not waiting to show later"
    );
    let mut crit = note(2, "Mail");
    crit.urgency = Urgency::Critical;
    show(&mut h.state, crit);
    assert!(balloon_up(&h.state), "a critical one shows");
    show(&mut h.state, note(3, "Chat"));
    assert_eq!(h.state.notify.stack.len() + h.state.notify.queue.len(), 2);
}

#[test]
fn a_burst_counts_only_the_balloons_shown() {
    let config = "[notifications]\nno_balloons = [\"Mail\"]\n";
    let mut h = crate::harness::Harness::with_config(crate::config::Config::parse(config).unwrap());
    h.output("TEST-1", 1024, 768);
    for id in 1..=6 {
        show(&mut h.state, note(id, "Mail"));
    }
    assert!(
        h.state.notify.recent.is_empty(),
        "hidden ones count for no burst"
    );
    assert!(!balloon_up(&h.state));
}

#[test]
fn the_minute_timer_runs_only_while_quiet_hours_are_set() {
    let mut h = crate::harness::Harness::new();
    config_changed(&mut h.state);
    assert!(h.state.notify.minute_timer.is_none());
    h.state.config.notifications.quiet_hours = Some((22 * 60, 7 * 60));
    config_changed(&mut h.state);
    assert!(h.state.notify.minute_timer.is_some());
    h.state.config.notifications.quiet_hours = None;
    config_changed(&mut h.state);
    assert!(h.state.notify.minute_timer.is_none());
}

/// One output with `config`, theme icons from `root`, icon decodes on threads, and a note with
/// no icon of its own shown.
fn shown_with_icons(config: &str, root: &std::path::Path) -> crate::harness::Harness {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let config = crate::config::Config::parse(config).unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    crate::fsjobs::setup(&mut h.state);
    h.output("TEST-1", 1024, 768);
    h.state.icons = IconCache::new(IconTheme::load("test", &[root.to_path_buf()]));
    show(&mut h.state, note(1, "Mail"));
    h
}

const GLASS_STILL: &str = "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n";

#[test]
fn a_balloon_about_a_tray_picture_follows_a_live_interface_switch() {
    let config = crate::config::Config::parse(GLASS_STILL).unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    let mut n = note(1, "Phone");
    n.app_icon = red_icon();
    n.art = Some(reprisekit::trayart::TrayArt::Phone);
    show(&mut h.state, n);
    let glass = shown_icon(&mut h).0.expect("an icon");
    let art = reprisekit::interfaces::tray_art(
        Interface::Glass,
        reprisekit::trayart::TrayArt::Phone,
        glass.width as i32,
    );
    assert_eq!(glass, art, "Glass draws its picture at the slot's size");
    let classic = crate::config::Config::parse("[effects]\nreduce_motion = true\n").unwrap();
    crate::configwatch::reload(&mut h.state, classic);
    let icon = shown_icon(&mut h).0.expect("an icon");
    let art = reprisekit::interfaces::tray_art(
        Interface::Classic,
        reprisekit::trayart::TrayArt::Phone,
        icon.width as i32,
    );
    assert_eq!(icon, art, "and Classic its own");
}

/// The icon the first balloon shows in its slot as drawn, and whether looking it up waited.
fn shown_icon(h: &mut crate::harness::Harness) -> (Option<Canvas>, bool) {
    let waits = h.state.icons.waits();
    let b = &h.state.notify.stack[0];
    let icon = match b.drawn.as_ref().expect("the balloon is drawn") {
        Drawn::Sheet(lay) => sheet_icons(&mut h.state.icons, b, lay, h.state.config.interface).0,
        Drawn::Balloon(lay) => {
            balloon_icon(&mut h.state.icons, b, lay.icon_px, h.state.config.interface)
        }
    };
    (icon, h.state.icons.waits() != waits)
}

#[test]
fn a_cold_information_icon_lands_on_an_open_sheet() {
    let root = crate::icon::svg_theme(&["dialog-information"], &[]);
    let mut h = shown_with_icons(GLASS_STILL, &root);
    assert!(matches!(
        h.state.notify.stack[0].drawn,
        Some(Drawn::Sheet(_))
    ));
    let (blank, waited) = shown_icon(&mut h);
    assert!(waited, "the icon is cold");
    assert!(blank.is_some_and(|c| c.pixels.iter().all(|&p| p == 0)));
    crate::backend::take_asks();
    crate::icon::land(&mut h);
    let asked = crate::backend::take_asks();
    assert!(
        !asked.is_empty() && asked.iter().all(|(o, _)| o == "TEST-1"),
        "the landing draws the sheet again: {asked:?}"
    );
    let (icon, waited) = shown_icon(&mut h);
    assert!(!waited, "the sheet's icon is in");
    assert!(icon.is_some_and(|c| crate::icon::red(&c)));
    std::fs::remove_dir_all(&root).unwrap();
}

/// A harness on `root`'s icons showing a critical note with no icon of its own, its icons landed.
fn critical_with_icons(config: &str, root: &std::path::Path) -> crate::harness::Harness {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let config = crate::config::Config::parse(config).unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    crate::fsjobs::setup(&mut h.state);
    h.output("TEST-1", 1024, 768);
    h.state.icons = IconCache::new(IconTheme::load("test", &[root.to_path_buf()]));
    let mut n = note(1, "Power");
    n.urgency = Urgency::Critical;
    show(&mut h.state, n);
    crate::icon::land(&mut h);
    h
}

#[test]
fn a_critical_note_without_an_icon_shows_the_warning_sign() {
    for config in ["", GLASS_STILL] {
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = critical_with_icons(config, &root);
        let (icon, _) = shown_icon(&mut h);
        assert!(
            icon.is_some_and(|c| crate::icon::red(&c)),
            "{config:?}: dialog-warning shows"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn a_critical_note_draws_reprises_warning_sign_where_the_theme_has_none() {
    for config in ["", GLASS_STILL] {
        let root = crate::icon::svg_theme(&["dialog-information"], &[]);
        let mut h = critical_with_icons(config, &root);
        let icon = shown_icon(&mut h).0.expect("an icon");
        let sign = reprisekit::art::standin::draw(&["dialog-warning"], icon.width as i32, 1);
        assert_eq!(
            icon, sign,
            "{config:?}: the warning art, not the information icon"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn a_toast_whose_information_icon_never_decodes_shows_help_about() {
    for config in ["", GLASS_STILL] {
        let root = crate::icon::svg_theme(&["help-about"], &["dialog-information"]);
        let mut h = shown_with_icons(config, &root);
        crate::icon::land(&mut h);
        let (icon, waited) = shown_icon(&mut h);
        assert!(!waited, "{config:?}: nothing left to wait on");
        assert!(
            icon.is_some_and(|c| crate::icon::red(&c)),
            "{config:?}: help-about shows"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn a_droplets_warm_up_that_alone_asks_a_cold_icon_warms_again_once_it_lands() {
    use reprisekit::icontheme::IconTheme;
    let config = format!("{GLASS_STILL}[glass]\nnotification_style = \"droplet\"\n");
    let root = crate::icon::svg_theme(&["dialog-information"], &[]);
    let mut h = shown_with_icons(&config, &root);
    crate::icon::land(&mut h);
    h.dispatch();
    assert!(!shown_icon(&mut h).1, "the shut droplet has its icon");
    // A theme read again drops its icons and leaves the drawn sheets as they are.
    h.state
        .icons
        .set_theme(IconTheme::load("test", std::slice::from_ref(&root)));
    let waits = h.state.icons.waits();
    paint(&mut h.state);
    assert_eq!(h.state.icons.waits(), waits, "the paint draws nothing new");
    h.dispatch();
    assert_ne!(h.state.icons.waits(), waits, "the warm-up asked the icon");
    let asked = h.state.notify.stack[0].warm_gen;
    crate::icon::land(&mut h);
    h.dispatch();
    assert!(
        h.state.notify.stack[0].warm_gen > asked,
        "the landing warms the opening again"
    );
    let b = &h.state.notify.stack[0];
    let theme = h.state.config.theme.scaled(b.target.scale());
    let ends = droplet_ends(
        &theme,
        h.state.text.for_output(b.target.scale()),
        &b.item,
        false,
        Edge::Bottom,
        SheetShape::Droplet,
        &relative(b.shown_at.elapsed()),
    );
    let [_, open] = ends.expect("droplet ends");
    let waits = h.state.icons.waits();
    let (icon, _) = sheet_icons(&mut h.state.icons, b, &open, Interface::Glass);
    assert_eq!(
        h.state.icons.waits(),
        waits,
        "the open droplet's icon is in"
    );
    assert!(icon.is_some_and(|c| crate::icon::red(&c)));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_toast_open_across_an_icon_theme_change_shows_the_new_themes_icon() {
    use reprisekit::icontheme::IconTheme;
    for config in ["", GLASS_STILL] {
        let red = crate::icon::svg_theme(&["dialog-information"], &[]);
        let blue = crate::icon::svg_theme(&["dialog-information"], &[]);
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#00f"/></svg>"##;
        std::fs::write(blue.join("test/scalable/apps/dialog-information.svg"), svg).unwrap();
        let mut h = shown_with_icons(config, &red);
        crate::icon::land(&mut h);
        assert!(shown_icon(&mut h).0.is_some_and(|c| crate::icon::red(&c)));

        crate::iconwatch::apply(
            &mut h.state,
            IconTheme::load("test", std::slice::from_ref(&blue)),
        );
        assert!(
            crate::icon::waits_on(&h, crate::icon::IconWaiter::Notify),
            "{config:?}: the balloon draws again, with a stand-in for the new theme's icon"
        );
        crate::backend::take_asks();
        crate::icon::land(&mut h);
        let asked = crate::backend::take_asks();
        assert!(
            asked.iter().any(|(o, _)| o == "TEST-1"),
            "{config:?}: the landing draws the balloon again: {asked:?}"
        );
        let (icon, waited) = shown_icon(&mut h);
        assert!(!waited, "{config:?}: the new theme's icon is in");
        let icon = icon.expect("an icon");
        let mid = icon.get(icon.width as i32 / 2, icon.height as i32 / 2);
        assert_eq!(mid, 0xFF00_00FF, "{config:?}: the new theme's blue shows");
        std::fs::remove_dir_all(&red).unwrap();
        std::fs::remove_dir_all(&blue).unwrap();
    }
}

#[test]
fn an_own_notice_runs_the_action_its_button_names() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let run = |argv: &str| OwnAction::Run(vec![argv.into()]);
    let actions = vec![
        (
            "open".to_string(),
            "Open".to_string(),
            run("reprise-notepad"),
        ),
        (
            "folder".to_string(),
            "Show in Folder".to_string(),
            run("reprise-explorer"),
        ),
    ];
    notice_with_actions(&mut h.state, Own::Recording, "Saved", "a.mp4", actions);
    let shown = h.state.notify.stack[0].item.note().unwrap().actions.clone();
    assert_eq!(
        shown,
        [
            ("open".to_string(), "Open".to_string()),
            ("folder".to_string(), "Show in Folder".to_string())
        ]
    );
    let saved = last_own(&h.state);
    notice(&mut h.state, Own::Recording, "Plain", "");
    let plain = last_own(&h.state);
    assert_ne!(saved, plain, "each recording has its own id");
    assert!(
        h.state.notify.log.get(saved).is_some(),
        "the earlier one stays"
    );
    assert!(h.state.notify.log.get(plain).is_some());
    let up: Vec<u32> = (h.state.notify.stack.iter())
        .filter_map(|b| b.item.note().map(|n| n.id))
        .collect();
    assert!(
        !up.contains(&saved),
        "its balloon gave way to the new one: {up:?}"
    );
    crate::spawn::record();
    invoke(&mut h.state, plain, "folder");
    assert!(
        crate::spawn::recorded().is_empty(),
        "the plain notice has none"
    );
    invoke(&mut h.state, saved, "folder");
    assert_eq!(
        crate::spawn::recorded(),
        ["reprise-explorer"],
        "an earlier notice keeps its actions"
    );
}

#[test]
fn a_flood_from_the_bus_paints_the_stack_and_the_bar_once_per_wake() {
    use crate::tray::TrayEvent;
    use std::os::fd::AsRawFd;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (tx, wake, _heard) = crate::tray::headless(&mut h.state);
    h.dispatch();
    let draws = |h: &crate::harness::Harness| h.state.bars[0].draws;
    let (bar_before, paints_before) = (draws(&h), h.state.notify.paints);
    for id in 1..=1000 {
        tx.send(TrayEvent::Notify(note(id, "Mail"))).expect("send");
    }
    // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
    let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    assert_eq!(wrote, 8);
    let newest = |h: &crate::harness::Harness| match &h.state.notify.stack.first()?.item {
        Item::Burst(b) => b.ids.last().copied(),
        Item::Note(n) => Some(n.id),
    };
    let mut wakes = 0;
    while newest(&h) != Some(1000) && wakes < 100 {
        h.dispatch();
        wakes += 1;
    }
    let v = &h.state.notify;
    assert_eq!(v.stack.len(), 1);
    assert!(v.queue.is_empty());
    let Item::Burst(b) = &v.stack[0].item else {
        panic!("the flood folds into one burst");
    };
    assert_eq!(b.title(), "20 new from Mail", "the ones the history keeps");
    assert!(
        v.paints - paints_before <= wakes,
        "{} paints",
        v.paints - paints_before
    );
    assert!(
        draws(&h) - bar_before <= wakes,
        "{} bar draws",
        draws(&h) - bar_before
    );
    assert_eq!(wakes, 16, "64 notifications a wake");
}

#[test]
fn an_arriving_sheet_steps_on_its_outputs_frames_until_it_rests() {
    // The longest arrival, so a slow host still paints the sheet before it would rest.
    let config = crate::config::Config::parse(
        "[appearance]\ninterface = \"glass\"\n[effects]\nwindow_open_ms = 2000\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let from = Instant::now();
    show(&mut h.state, note(1, "Mail"));
    assert!(!still(&h.state.notify, from), "the sheet comes in");
    crate::animclock::assert_steps_until(
        &mut h.state,
        crate::animclock::Anim::Notify,
        &["TEST-1"],
        from,
        from + Duration::from_secs(10),
    );
}

#[test]
fn a_classic_balloon_shows_the_picture_under_its_text_and_the_app_icon_above_it() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut wide = Canvas::new(3360, 1080);
    wide.fill_rect(Rect::new(0, 0, 3360, 1080), Color::rgb(0, 0, 255));
    let picture = crate::tray::notify::canvas_sources(&wide);
    let mut n = note(1, "Shot");
    n.app_icon = red_icon();
    n.image = picture.sources;
    n.picture = picture.whole.map(std::sync::Arc::new);
    show(&mut h.state, n);
    let b = &h.state.notify.stack[0];
    let Some(Drawn::Balloon(lay)) = b.drawn.clone() else {
        panic!("Classic draws a balloon");
    };
    let r = lay.picture.expect("a picture area");
    assert_eq!(r.height, r.width * 1080 / 3360, "its shape kept: {r:?}");
    assert!(
        r.right() <= lay.bubble_w && r.bottom() <= lay.bubble_h,
        "inside: {r:?}"
    );
    let header = balloon_icon(&mut h.state.icons, b, 16, Interface::Classic).expect("an icon");
    let red = crate::tray::closest(&red_icon(), 16).unwrap();
    assert_eq!(header.pixels, red.pixels, "the app icon heads it");
    assert!(
        h.state.notify.log.get(1).unwrap().n.picture.is_none(),
        "the history keeps no picture"
    );

    let mut plain = note(2, "Mail");
    plain.image = red_icon();
    show(&mut h.state, plain);
    close(&mut h.state, 1, REASON_CLOSED);
    let b = &h.state.notify.stack[0];
    let Some(Drawn::Balloon(lay)) = b.drawn.clone() else {
        panic!("Classic draws a balloon");
    };
    assert_eq!(lay.picture, None, "an icon is no picture");
    let header = balloon_icon(&mut h.state.icons, b, 16, Interface::Classic).expect("an icon");
    assert_eq!(header.pixels, red.pixels, "it heads the balloon");
}

#[test]
fn a_menu_opened_over_a_balloon_takes_its_pixels_and_the_pointer() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    show(&mut h.state, note(1, "Mail"));
    let (x, y) = balloon_origins(&h.state)[0];
    let at = (f64::from(x) + 8.0, f64::from(y) + 8.0).into();
    let owner = |s: &State| {
        let hit = s.scene.node_at(s.scene.root(), at)?;
        s.scene.find_data(hit.node).map(|(_, o)| *o)
    };
    assert_eq!(owner(&h.state), Some(SceneOwner::Notification));
    let menu = h.state.scene.tree_create(h.state.layers.menu);
    h.state.scene.set_data(menu, Some(SceneOwner::StartPanel));
    h.state
        .scene
        .rect_create(menu, (1024, 768), [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(owner(&h.state), Some(SceneOwner::StartPanel));
}

#[test]
fn an_own_notice_of_a_replacing_kind_takes_the_last_ones_entry() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    notice(&mut h.state, Own::Config, "Config error", "line 3");
    let first = last_own(&h.state);
    notice(&mut h.state, Own::Screenshot, "Screenshot saved", "a.png");
    notice(&mut h.state, Own::Config, "Config error", "line 9");
    assert_eq!(last_own(&h.state), first, "one id per replacing kind");
    let entry = h.state.notify.log.get(first).expect("the config entry");
    assert_eq!(entry.n.body, "line 9");
    let own = (h.state.notify.log.entries.iter())
        .filter(|e| is_own(e.n.id))
        .count();
    assert_eq!(own, 2, "the config error once and the screenshot");
}

#[test]
fn a_program_named_late_is_renamed_in_the_history_and_its_balloon() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    show(&mut h.state, note(1, "reprise-updates"));
    show(&mut h.state, note(2, "Mail"));
    let names = [("reprise-updates".into(), "Software Updates".into())];
    rename(&mut h.state, &names);
    let apps: Vec<&str> = (h.state.notify.log.entries.iter())
        .map(|e| e.n.app.as_str())
        .collect();
    assert!(apps.contains(&"Software Updates") && apps.contains(&"Mail"));
    assert!(!apps.contains(&"reprise-updates"));
    let shown = h.state.notify.stack.iter().filter_map(|b| b.item.note());
    let shown: Vec<&str> = shown.map(|n| n.app.as_str()).collect();
    assert!(
        shown.contains(&"Software Updates"),
        "the balloon: {shown:?}"
    );
}

#[test]
fn a_balloon_takes_its_outputs_order_after_the_output_turns() {
    use crate::raster::Lcd;
    let (mut h, out) = crate::harness::Harness::subpixel_rgb();
    show(&mut h.state, note(1, "Mail"));
    h.until("the balloon is drawn", |s| {
        s.notify.stack.first().is_some_and(|b| b.drawn.is_some())
    });
    let lcd = |h: &crate::harness::Harness| h.state.notify.stack[0].target.lcd();
    assert_eq!(lcd(&h), Some(Lcd::Rgb), "opened on an RGB output");
    let drawn = |h: &crate::harness::Harness| {
        (h.state.scene.buffer_canvas(h.state.notify.stack[0].buffer)).expect("drawn")
    };
    let rgb = drawn(&h);
    out.change_current_state(None, Some(smithay::utils::Transform::_180), None, None);
    assert_eq!(h.state.target_at(Some(&out)).lcd(), Some(Lcd::Bgr));
    paint(&mut h.state);
    assert_eq!(lcd(&h), Some(Lcd::Bgr));
    assert_ne!(drawn(&h), rgb, "drawn again in BGR");
}

#[test]
fn a_balloon_carried_to_another_output_takes_its_order() {
    use crate::raster::{Lcd, Order};
    let (mut h, rgb) = crate::harness::Harness::subpixel_rgb();
    let bgr = h.output("TEST-2", 1024, 768);
    crate::output::set_panel_order(&bgr, Order::Bgr);
    show(&mut h.state, note(1, "Mail"));
    h.until("the balloon is drawn", |s| {
        s.notify.stack.first().is_some_and(|b| b.drawn.is_some())
    });
    assert_eq!(h.state.first_output(), Some(rgb.clone()));
    assert_eq!(h.state.notify.stack[0].target.lcd(), Some(Lcd::Rgb));
    h.state.scene.remove_output(&rgb);
    h.state.output_removed(&rgb);
    h.dispatch();
    assert_eq!(h.state.first_output(), Some(bgr));
    assert_eq!(h.state.notify.stack[0].target.lcd(), Some(Lcd::Bgr));
}

#[test]
fn a_balloon_draws_grey_while_its_output_is_magnified() {
    use crate::magnifier::ZoomStep;
    let (mut h, _) = crate::harness::Harness::subpixel_rgb();
    show(&mut h.state, note(1, "Mail"));
    h.until("the balloon is drawn", |s| {
        s.notify.stack.first().is_some_and(|b| b.drawn.is_some())
    });
    let drawn = |h: &crate::harness::Harness| {
        (h.state.scene.buffer_canvas(h.state.notify.stack[0].buffer)).expect("drawn")
    };
    let fringed = drawn(&h);
    h.state.zoom(ZoomStep::In);
    assert_eq!(h.state.notify.stack[0].target.lcd(), None);
    assert_ne!(drawn(&h), fringed, "drawn again in grey");
    h.state.toggle_magnifier();
    assert_eq!(drawn(&h), fringed, "per subpixel again");
}

#[test]
fn a_warm_job_paints_for_its_balloons_target() {
    use crate::raster::{Order, Subpixel, Turn};
    use crate::text::Align;
    let mut scene = crate::compositor::DeskScene::new();
    let stack = [balloon(&mut scene, 1)];
    let rgb = Target::screen(Subpixel::Rgb, Order::Rgb, Turn::Normal, 1.0, false);
    let (tx, jobs) = std::sync::mpsc::channel();
    for (serial, target) in [(1, Target::plain(1)), (2, rgb)] {
        let job = warm_job(&stack[0]).0;
        let generation = 1;
        let fonts_landed = 0;
        let send = WarmSend {
            serial,
            generation,
            fonts_landed,
            target,
            job,
        };
        tx.send(send).unwrap();
    }
    drop(tx);
    let lines = std::cell::RefCell::new(Vec::new());
    paint_warm_jobs(
        jobs,
        |job, text| {
            let mut c = Canvas::new(60, 16);
            c.pixels.fill(0xFFFF_FFFF);
            let black = Color::rgb(0, 0, 0);
            text.draw(
                &mut c,
                Rect::new(0, 0, 60, 16),
                "Mail",
                false,
                black,
                Align::Left,
                12,
            );
            lines.borrow_mut().push(c.pixels);
            build_warm(job, text)
        },
        |_, _, built| built.is_some(),
    );
    let lines = lines.into_inner();
    assert_eq!(lines.len(), 2);
    assert_ne!(
        lines[0], lines[1],
        "the second job's text draws per subpixel"
    );
}

#[test]
fn a_timed_out_balloon_leaves_its_notification_open_and_a_button_on_its_row_runs_an_action() {
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1024, 768);
    let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
    let mut n = note(1, "Backup");
    n.sender = ":1.40".into();
    n.actions = vec![
        ("ok".into(), "Open".into()),
        ("later".into(), "Remind me later".into()),
    ];
    show(&mut h.state, n);
    assert!(balloon_up(&h.state));
    h.state.notify.stack[0].clock =
        Clock::start(Some(MIN_MS), Instant::now() - Duration::from_secs(10));
    super::clock::due(&mut h.state);
    assert!(!balloon_up(&h.state), "the balloon timed out");
    assert_eq!(signals_to(&heard, 1), Vec::<String>::new(), "still open");

    crate::notifycenter::toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
    let row = crate::notifycenter::row_spot(&h.state, 1).expect("its row");
    assert_eq!(
        crate::notifycenter::action_spot(&h.state, 1, 0),
        None,
        "no buttons until the pointer rests on the row"
    );
    crate::notifycenter::hover(&mut h.state, Some(row));
    let (x, y) = crate::notifycenter::action_spot(&h.state, 1, 1).expect("Remind me later");
    crate::notifycenter::hover(&mut h.state, Some((x, y)));
    crate::notifycenter::press(&mut h.state, x, y, crate::input::BTN_LEFT);
    assert_eq!(
        signals_to(&heard, 1),
        Vec::<String>::new(),
        "a press runs nothing yet"
    );
    crate::notifycenter::release(&mut h.state, x, y);
    assert_eq!(signals_to(&heard, 1), ["later", "closed 2"]);
    assert!(!crate::notifycenter::is_open(&h.state));
}

#[test]
fn a_screenshot_still_leaves_the_balloons_out_and_puts_them_back() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    notice(&mut h.state, Own::Screenshot, "Screenshot saved", "x");
    let tree = h.state.notify.stack[0].tree;
    let shown = |s: &State| s.scene.coords(tree).is_some_and(|(_, on)| on);
    assert!(shown(&h.state), "the balloon is on screen");
    assert!(
        !without_balloons(&mut h.state, |s| shown(s)),
        "the still has no balloon"
    );
    assert!(
        shown(&h.state),
        "the balloon is back on screen after the still"
    );
}
