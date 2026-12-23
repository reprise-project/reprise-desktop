use super::gamma::{GammaStep, Lut, gamma_step, lut_from_blob};
use super::links::{LINK_TRIES, LinkStep, link_mode, link_step};
use super::outputs::{Scan, ScanAction, asks_scan, replaced_monitor, replug, scan_action};
use super::render::{
    Due, INACTIVE_CALLBACK, callback_interval, due_now, frame_flags, glass_hold, glass_under,
    offers_planes, sends_feedback, waits_for_frame,
};
use super::schedule::{Asked, Pending, pointer_ask_renders};
use super::steps::{MODE_TRIES, PendingMode, Step, next_step};
use super::{Ask, CrtcNow, StartPlan, name_gpu, pick_gpu, start_plan};
use crate::config::OutputMode;
use crate::output::ModeInfo;
use smithay::output::{PhysicalProperties, Subpixel};
use smithay::utils::{Point, Rectangle};
use std::time::Duration;

fn asked(asks: &[Ask]) -> Asked {
    let mut a = Asked::default();
    for ask in asks {
        a.add(*ask);
    }
    a
}

#[test]
fn a_held_output_answers_frames_on_the_timer() {
    assert!(waits_for_frame(true, false, false, true));
    assert!(
        !waits_for_frame(true, false, true, true),
        "a held output shows no frame for its clients to wait on"
    );
    assert!(!waits_for_frame(true, true, false, true));
    assert!(!waits_for_frame(true, false, false, false));
    assert!(!waits_for_frame(false, false, false, true));
}

#[test]
fn a_commit_on_a_head_of_an_inactive_session_gets_its_frame_callback_within_a_second() {
    use crate::framepace::{Done, Pace, interval};
    let commit = asked(&[Ask::Content]);
    assert_eq!(
        due_now(false, false, false, true),
        Due::Away,
        "the render the commit asks for arms the callback timer"
    );
    let now = std::time::Instant::now();
    let mut pace = Pace {
        last_done: Some(now - Duration::from_millis(10)),
        ..Pace::default()
    };
    let wait = match pace.done(false, now, callback_interval(60_000, false)) {
        Done::Now => Duration::ZERO,
        Done::After(wait) => wait,
    };
    assert_eq!(wait, INACTIVE_CALLBACK - Duration::from_millis(10));
    assert!(
        !waits_for_frame(commit.redraw, false, false, false),
        "the timer sends the callback without a frame"
    );
    assert_eq!(callback_interval(60_000, true), interval(60_000));
}

#[test]
fn a_head_renders_only_when_ready_on_its_session() {
    assert_eq!(due_now(false, false, true, true), Due::Now);
    assert_eq!(due_now(false, false, true, false), Due::Wait);
    assert_eq!(due_now(false, true, true, true), Due::Wait);
    assert_eq!(
        due_now(false, true, false, true),
        Due::Wait,
        "an output off holds its clients' callbacks even away"
    );
    assert_eq!(due_now(true, false, false, true), Due::Wait);
    assert_eq!(due_now(false, false, false, false), Due::Away);
}

#[test]
fn a_pointer_ask_renders_only_the_output_the_pointer_is_on_or_left() {
    let left = Some(Rectangle::new((0, 0).into(), (1920, 1080).into()));
    let right = Some(Rectangle::new((1920, 0).into(), (1920, 1080).into()));
    let on_left = Point::from((960.0, 540.0));
    let right_edge = Point::from((1920.0, 0.0));
    assert!(pointer_ask_renders(left, on_left, false, false));
    assert!(
        !pointer_ask_renders(right, on_left, false, false),
        "the output away from the pointer has nothing to draw"
    );
    assert!(
        pointer_ask_renders(right, on_left, true, false),
        "the output the pointer left draws it away"
    );
    assert!(pointer_ask_renders(right, on_left, false, true));
    assert!(pointer_ask_renders(right, right_edge, false, false));
    assert!(!pointer_ask_renders(None, on_left, false, false));
}

#[test]
fn only_pointer_asks_make_a_pointer_only_frame() {
    assert!(asked(&[Ask::Pointer]).pointer_only);
    assert!(asked(&[Ask::Pointer, Ask::Pointer]).pointer_only);
    assert!(!asked(&[Ask::Pointer, Ask::Content]).pointer_only);
    assert!(!asked(&[Ask::Content, Ask::Pointer]).pointer_only);
    assert!(!asked(&[Ask::Scene]).pointer_only);
    let a = asked(&[Ask::Scene, Ask::Pointer]);
    assert!(a.redraw && a.scene && !a.pointer_only);
}

#[test]
fn a_pointer_only_frame_shows_captures_only_the_pointer_while_scene_and_water_keep() {
    use super::render::capture_drew;
    use crate::{capture::Drew, waterview::Stepped};
    let still = Stepped::default();
    let moved = Stepped {
        moved: true,
        ..Stepped::default()
    };
    let fell = Stepped {
        fell: true,
        ..Stepped::default()
    };
    assert_eq!(capture_drew(true, true, &still), Drew::Pointer);
    assert_eq!(capture_drew(false, true, &still), Drew::Scene, "other asks");
    assert_eq!(
        capture_drew(true, false, &still),
        Drew::Scene,
        "a scene edit"
    );
    assert_eq!(capture_drew(true, true, &moved), Drew::Scene, "water moved");
    assert_eq!(
        capture_drew(true, true, &fell),
        Drew::Scene,
        "a water pane fell"
    );
}

#[test]
fn a_cursor_move_the_commit_thread_never_takes_ends_lost() {
    use super::render::cursor_moved;
    use crate::capture::{Drew, Ended};
    use smithay::backend::drm::compositor::CursorMove;
    for drew in [Drew::Pointer, Drew::Scene] {
        assert_eq!(cursor_moved(CursorMove::Unavailable, drew, |_| true), None);
        assert_eq!(
            cursor_moved(CursorMove::Unchanged, drew, |_| true),
            Some(Some(Ended::Empty(drew))),
            "an unmoved cursor is an empty frame"
        );
        let mut flipped = None;
        let queued = cursor_moved(CursorMove::Prepared, drew, |d| {
            flipped = Some(d);
            true
        });
        assert_eq!(queued, Some(None), "a queued move ends on its flip");
        assert_eq!(
            flipped,
            Some(drew),
            "the flip carries what captures are owed"
        );
        assert_eq!(
            cursor_moved(CursorMove::Prepared, drew, |_| false),
            Some(Some(Ended::Lost(drew))),
            "a move the thread never took is lost"
        );
    }
}

#[test]
fn a_pointer_frame_shows_owed_captures_the_scene() {
    use super::render::pointer_drew;
    use crate::capture::Drew;
    assert_eq!(pointer_drew(true), Drew::Scene, "captures owed the scene");
    assert_eq!(pointer_drew(false), Drew::Pointer, "nothing owed");
}

fn pending(asks: &[Ask], capture: bool) -> Pending {
    let mut p = Pending::default();
    for ask in asks {
        p.asked.add(*ask);
    }
    if capture {
        p.capture();
    }
    p
}

#[test]
fn a_capture_alone_asks_a_pointer_frame_that_shows_captures_the_scene() {
    use super::render::pointer_drew;
    use crate::capture::Drew;
    let p = pending(&[], true);
    assert!(p.captures_owed, "captures are owed the scene");
    assert!(p.asked.redraw, "one frame is asked");
    assert!(
        p.asked.pointer_only,
        "the frame draws nothing new for the screen"
    );
    assert_eq!(p.asked.backdrop, crate::glass::Under::Nothing);
    assert_eq!(pointer_drew(p.captures_owed), Drew::Scene);
}

#[test]
fn a_capture_merged_with_a_content_ask_draws_one_whole_frame_that_fills_it() {
    use super::render::capture_drew;
    use crate::{capture::Drew, waterview::Stepped};
    let content_first = pending(&[Ask::Content], true);
    let mut capture_first = pending(&[], true);
    capture_first.asked.add(Ask::Content);
    assert_eq!(
        content_first, capture_first,
        "the order of the asks does not matter"
    );
    let p = content_first;
    assert!(p.captures_owed && p.asked.redraw);
    assert!(
        !p.asked.pointer_only,
        "the content ask draws the whole frame"
    );
    assert_eq!(
        capture_drew(p.asked.pointer_only, true, &Stepped::default()),
        Drew::Scene,
        "the whole frame fills the capture"
    );
}

#[test]
fn a_capture_merged_with_a_catch_up_blurs_the_owed_glass_in_that_frame() {
    use crate::reblur::{Reblur, when};
    let cap = Some(Duration::from_millis(33));
    let since_blur = Some(Duration::from_millis(10));
    let catch_up_first = pending(&[Ask::CatchUp], true);
    let mut capture_first = pending(&[], true);
    capture_first.asked.add(Ask::CatchUp);
    for p in [catch_up_first, capture_first] {
        assert!(p.captures_owed && p.asked.redraw && !p.asked.pointer_only);
        assert!(p.asked.catch_up, "the frame stays a catch-up");
        let content_only = !p.asked.scene && !p.asked.catch_up;
        assert_eq!(when(content_only, since_blur, cap), Reblur::Now);
    }
}

#[test]
fn an_output_nothing_asked_of_draws_nothing() {
    let p = pending(&[], false);
    assert!(!p.asked.redraw && !p.captures_owed);
}

#[test]
fn a_catch_up_frame_stays_one_only_while_the_other_asks_leave_glass_as_it_was() {
    use crate::glass::{Drawn, Under};
    assert!(asked(&[Ask::CatchUp]).catch_up);
    for other in [Ask::Pointer, Ask::Cursor, Ask::Timed, Ask::Glass] {
        assert!(asked(&[Ask::CatchUp, other]).catch_up, "{other:?} after");
        assert!(asked(&[other, Ask::CatchUp]).catch_up, "{other:?} before");
    }
    let commit = Ask::Commit(Drawn {
        r: Rectangle::new((0, 0).into(), (10, 10).into()),
        window: None,
    });
    for other in [Ask::Scene, Ask::Content, commit] {
        assert!(!asked(&[Ask::CatchUp, other]).catch_up, "{other:?} after");
        assert!(!asked(&[other, Ask::CatchUp]).catch_up, "{other:?} before");
    }
    assert!(!asked(&[Ask::Pointer]).catch_up);
    let mut drawn = Asked {
        backdrop: Under::Anywhere,
        ..Asked::default()
    };
    drawn.add(Ask::CatchUp);
    assert!(drawn.catch_up, "a frame nothing asked yet starts afresh");
    let a = asked(&[Ask::CatchUp]);
    assert!(a.redraw && !a.scene && !a.pointer_only);
    assert_eq!(a.backdrop, crate::glass::Under::Nothing);
}

#[test]
fn only_scene_content_and_commit_asks_may_change_what_lies_under_glass() {
    use crate::glass::{Drawn, Under};
    use reprisescene::NodeId;
    use smithay::utils::Rectangle;
    let mut scene = crate::compositor::DeskScene::new();
    let (a, b): (NodeId, NodeId) = (
        scene.tree_create(scene.root()).into(),
        scene.tree_create(scene.root()).into(),
    );
    let drawn = |x, y, w, h, window| Drawn {
        r: Rectangle::new((x, y).into(), (w, h).into()),
        window: Some(window),
    };
    let under = |asks: &[Ask]| asked(asks).backdrop;
    let first = drawn(10, 10, 40, 30, a);
    assert_eq!(under(&[Ask::Content]), Under::Anywhere);
    assert_eq!(under(&[Ask::Scene]), Under::Anywhere);
    assert_eq!(under(&[Ask::Cursor, Ask::Content]), Under::Anywhere);
    assert_eq!(under(&[Ask::Commit(first), Ask::Content]), Under::Anywhere);
    assert_eq!(
        under(&[Ask::Pointer, Ask::Commit(first)]),
        Under::Within(first)
    );
    assert_eq!(
        under(&[Ask::Commit(first), Ask::Commit(drawn(100, 50, 10, 10, a))]),
        Under::Within(drawn(10, 10, 100, 50, a)),
        "two commits ask for the box around both"
    );
    assert_eq!(
        under(&[Ask::Commit(first), Ask::Commit(drawn(100, 50, 10, 10, b))]),
        Under::Within(Drawn {
            window: None,
            ..drawn(10, 10, 100, 50, a)
        }),
        "commits in two windows lie in neither alone"
    );
    assert_eq!(under(&[Ask::Pointer]), Under::Nothing);
    assert_eq!(under(&[Ask::Timed]), Under::Nothing);
    assert_eq!(
        under(&[Ask::Timed, Ask::Commit(first)]),
        Under::Within(first),
        "a timed commit's frame changes only what the commit draws"
    );
    let cursor = asked(&[Ask::Cursor, Ask::Pointer]);
    assert!(cursor.redraw && !cursor.pointer_only && cursor.backdrop == Under::Nothing);
}

#[test]
fn a_late_glass_change_asks_a_whole_frame_that_keeps_the_blur_caps_phase() {
    use crate::reblur::{Reblur, when};
    let a = asked(&[Ask::Glass]);
    assert!(a.redraw && !a.pointer_only, "a whole frame");
    assert_eq!(
        a.backdrop,
        crate::glass::Under::Nothing,
        "nothing new under glass"
    );
    assert!(!a.scene, "no scene change");
    let cap = Some(Duration::from_millis(33));
    let content_only = !a.scene && !a.catch_up;
    assert_eq!(
        when(content_only, Some(Duration::from_millis(10)), cap),
        Reblur::Wait(Duration::from_millis(23)),
        "inside the cap the frame holds the blur it shows"
    );
}

#[test]
fn a_held_frame_water_stepped_in_changed_what_lies_under_glass_anywhere() {
    use crate::glass::{Hold, Under};
    let wait = Some(std::time::Duration::from_millis(10));
    assert_eq!(
        glass_hold(wait, glass_under(Under::Nothing, true)),
        Hold::Keep(Under::Anywhere)
    );
    assert_eq!(
        glass_hold(wait, glass_under(Under::Nothing, false)),
        Hold::Keep(Under::Nothing)
    );
    assert_eq!(glass_under(Under::Nothing, true), Under::Anywhere);
    assert_eq!(glass_hold(None, Under::Anywhere), Hold::No);
}

#[test]
fn a_frame_resets_the_asks() {
    let mut a = asked(&[Ask::Content]);
    a.redraw = false;
    a.add(Ask::Pointer);
    assert!(a.pointer_only, "a stale pointer_only=false does not stick");
}

const READY: CrtcNow = CrtcNow {
    active: true,
    off: false,
    unlit: false,
    flipping: false,
};

fn not_ready() -> [(CrtcNow, &'static str); 4] {
    [
        (
            CrtcNow {
                active: false,
                ..READY
            },
            "session away",
        ),
        (CrtcNow { off: true, ..READY }, "output off"),
        (
            CrtcNow {
                flipping: true,
                ..READY
            },
            "flip in flight",
        ),
        (
            CrtcNow {
                unlit: true,
                ..READY
            },
            "no frame since power-on",
        ),
    ]
}

#[test]
fn a_ramp_the_crtc_holds_is_never_committed() {
    let warm = Lut::Ramp(vec![1, 2, 3]);
    for (crtc, _) in not_ready().into_iter().chain([(READY, "ready")]) {
        assert_eq!(
            gamma_step(&Lut::Identity, Some(&Lut::Identity), crtc),
            GammaStep::Skip
        );
        assert_eq!(gamma_step(&warm, Some(&warm), crtc), GammaStep::Skip);
    }
}

#[test]
fn a_new_ramp_commits_on_a_ready_crtc_else_waits() {
    let warm = Lut::Ramp(vec![1, 2, 3]);
    let warmer = Lut::Ramp(vec![1, 2, 2]);
    assert_eq!(
        gamma_step(&warm, Some(&Lut::Identity), READY),
        GammaStep::Commit
    );
    assert_eq!(gamma_step(&warmer, Some(&warm), READY), GammaStep::Commit);
    assert_eq!(
        gamma_step(&Lut::Identity, Some(&warm), READY),
        GammaStep::Commit
    );
    for (crtc, why) in not_ready() {
        assert_eq!(
            gamma_step(&warm, Some(&Lut::Identity), crtc),
            GammaStep::Wait,
            "{why}"
        );
    }
}

#[test]
fn another_masters_lut_is_replaced_before_the_first_frame() {
    let unlit = CrtcNow {
        unlit: true,
        ..READY
    };
    assert_eq!(gamma_step(&Lut::Identity, None, unlit), GammaStep::Commit);
    for (crtc, why) in not_ready().into_iter().take(3) {
        assert_eq!(
            gamma_step(&Lut::Identity, None, crtc),
            GammaStep::Wait,
            "{why}"
        );
    }
}

#[test]
fn a_gamma_lut_reads_back_as_identity_ours_or_unknown() {
    let warm = Lut::Ramp(vec![1, 2, 3]);
    assert_eq!(
        lut_from_blob(0, Some(7), Some(warm.clone())),
        Some(Lut::Identity)
    );
    assert_eq!(
        lut_from_blob(7, Some(7), Some(warm.clone())),
        Some(warm.clone())
    );
    assert_eq!(
        lut_from_blob(9, Some(7), Some(warm)),
        None,
        "another master's blob"
    );
    assert_eq!(lut_from_blob(9, None, None), None);
}

#[test]
fn a_good_link_is_never_retrained() {
    for tries in 0..=LINK_TRIES + 1 {
        assert_eq!(link_step(false, tries), LinkStep::Good);
    }
}

#[test]
fn a_bad_link_is_retrained_three_times_in_a_row_then_left() {
    assert_eq!(LINK_TRIES, 3);
    for tries in 0..LINK_TRIES {
        assert_eq!(link_step(true, tries), LinkStep::Retrain, "try {tries}");
    }
    assert_eq!(link_step(true, LINK_TRIES), LinkStep::GiveUp);
    assert_eq!(link_step(true, LINK_TRIES + 1), LinkStep::GaveUp);
}

#[test]
fn deferred_work_runs_one_step_at_a_time_reset_probes_scan_enables_config() {
    let mut reset = true;
    let mut rescan = true;
    let mut unprobed: Option<usize> = None;
    let mut reenable = 2;
    let mut mode = true;
    let mut config = true;
    let mut steps = Vec::new();
    while let Some(step) = next_step(reset, rescan, unprobed, reenable > 0, mode, config) {
        steps.push(step);
        match step {
            Step::Reset => reset = false,
            Step::Probe if rescan => (rescan, unprobed) = (false, Some(2)),
            Step::Probe => unprobed = unprobed.map(|n| n - 1),
            Step::Scan => unprobed = None,
            Step::Reenable => reenable -= 1,
            Step::Mode => mode = false,
            Step::Config => config = false,
        }
        assert!(steps.len() < 20, "never ends: {steps:?}");
    }
    use Step::*;
    assert_eq!(
        steps,
        [
            Reset, Probe, Probe, Probe, Scan, Reenable, Reenable, Mode, Config
        ],
        "the first probe step lists three connectors and probes one"
    );
    assert_eq!(
        next_step(false, false, Some(0), true, true, true),
        Some(Scan)
    );
}

#[test]
fn uevents_faster_than_a_pass_let_it_scan_then_start_one_more() {
    let mut rescan = true;
    let mut unprobed: Option<usize> = None;
    let mut steps = Vec::new();
    while let Some(step) = next_step(false, rescan, unprobed, false, false, false) {
        // A uevent lands with each of the first pass's probes.
        let flapping = steps.len() < 3;
        steps.push(step);
        match step {
            // As quiet_step: a probe step lists the connectors only when no pass is under way.
            Step::Probe if unprobed.is_none() => (rescan, unprobed) = (false, Some(2)),
            Step::Probe => unprobed = unprobed.map(|n| n - 1),
            Step::Scan => unprobed = None,
            _ => unreachable!(),
        }
        rescan |= flapping;
        assert!(steps.len() < 20, "never ends: {steps:?}");
    }
    use Step::*;
    assert_eq!(
        steps,
        [Probe, Probe, Probe, Scan, Probe, Probe, Probe, Scan]
    );
}

#[test]
fn a_refused_mode_is_due_at_once_then_backs_off_and_gives_up() {
    let t0 = std::time::Instant::now();
    let secs = std::time::Duration::from_secs;
    let mut p = PendingMode::new(7);
    assert!(p.due(t0), "the first try goes once the display is idle");
    assert_eq!(p.waits_until(t0), None);
    let mut now = t0;
    let mut waits = Vec::new();
    while let Some((next, wait)) = p.refused(now) {
        assert!(!next.due(now), "a refusal waits before the next try");
        assert_eq!(next.waits_until(now), Some(now + wait));
        assert!(next.due(now + wait));
        assert_eq!(next.mode, 7);
        waits.push(wait.as_secs());
        (p, now) = (next, now + wait + secs(1));
        assert!(waits.len() < 20, "never gives up");
    }
    assert_eq!(waits, [1, 2, 4, 8, 16], "{MODE_TRIES} tries in all");
}

#[test]
fn a_link_retrains_its_mode_while_listed_else_the_closest_one() {
    let m = |width, height, hz: i32, preferred| ModeInfo {
        width,
        height,
        refresh_mhz: hz * 1000,
        preferred,
    };
    let current = m(3840, 2160, 60, false);
    let lower = [
        m(3840, 2160, 30, false),
        m(3840, 2160, 24, false),
        m(1920, 1080, 60, true),
    ];
    let with_current = [m(1920, 1080, 60, true), current];
    assert_eq!(
        link_mode(&with_current, &current, None),
        None,
        "still listed"
    );
    assert_eq!(
        link_mode(&lower, &current, None),
        Some(0),
        "same size, nearest refresh"
    );
    let want = OutputMode {
        width: 1920,
        height: 1080,
        refresh_mhz: None,
    };
    assert_eq!(
        link_mode(&lower, &current, Some(&want)),
        Some(2),
        "the configured mode"
    );
    let smaller = [m(2560, 1440, 60, false), m(1920, 1080, 60, true)];
    assert_eq!(
        link_mode(&smaller, &current, None),
        Some(1),
        "the preferred mode"
    );
    assert_eq!(
        link_mode(&smaller[..1], &current, None),
        Some(0),
        "else the first"
    );
    assert_eq!(link_mode(&[], &current, None), None, "nothing to switch to");
}

#[test]
fn a_retrain_waits_for_a_ready_crtc() {
    assert!(READY.ready());
    for (crtc, why) in not_ready() {
        assert!(!crtc.ready(), "{why}");
    }
}

#[test]
fn only_a_hotplug_uevent_asks_for_a_connector_scan() {
    assert!(asks_scan(Some("1".as_ref())), "a hotplug scans");
    assert!(
        !asks_scan(None),
        "the synthetic change of a VT switch does not"
    );
    assert!(!asks_scan(Some("0".as_ref())));
}

#[test]
fn a_changed_mode_list_refreshes_the_output_holding_the_crtc() {
    assert_eq!(
        scan_action(true, false, Scan::Changed, true),
        ScanAction::Refresh
    );
    assert_eq!(
        scan_action(false, true, Scan::Changed, true),
        ScanAction::Refresh
    );
    assert_eq!(
        scan_action(true, false, Scan::Changed, false),
        ScanAction::Refresh
    );
}

#[test]
fn a_changed_mode_list_on_an_unheld_crtc_connects_it() {
    assert_eq!(
        scan_action(false, false, Scan::Changed, true),
        ScanAction::Connect
    );
}

#[test]
fn a_connector_without_modes_is_parked_out_of_the_layout() {
    assert_eq!(
        scan_action(false, false, Scan::Connected, false),
        ScanAction::Park
    );
    assert_eq!(
        scan_action(false, false, Scan::Connected, true),
        ScanAction::Connect
    );
}

#[test]
fn a_held_monitor_is_replaced_when_its_connector_stays_connected_with_another_edid() {
    let monitor = |make: &str, serial: &str| PhysicalProperties {
        size: (600, 340).into(),
        subpixel: Subpixel::Unknown,
        make: make.into(),
        model: "M1".into(),
        serial_number: serial.into(),
    };
    let held = monitor("AOC", "1");
    let replaced = |edid: PhysicalProperties| replaced_monitor(&held, true, false, Some(&edid));
    assert!(replaced(monitor("BBC", "1")), "another make");
    assert!(replaced(monitor("AOC", "2")), "another serial");
    assert!(!replaced(monitor("AOC", "1")), "the same monitor stays");
    assert!(
        !replaced_monitor(&held, true, false, None),
        "an EDID that reads none keeps the output"
    );
    let other = monitor("BBC", "1");
    assert!(
        !replaced_monitor(&held, false, false, Some(&other)),
        "a disconnected connector is the scan's unplug"
    );
    assert!(
        !replaced_monitor(&held, true, true, Some(&other)),
        "a connector the scan plugs or unplugs is left to that event"
    );
    let without_edid = monitor("Unknown", "Unknown");
    assert!(
        replaced_monitor(&without_edid, true, false, Some(&held)),
        "an output made without an EDID is replaced once one parses"
    );
}

#[test]
fn a_replug_puts_every_unplug_before_every_plug_in_place_of_its_change() {
    let events = vec![
        (Scan::Changed, "HDMI-A-2"),
        (Scan::Changed, "DP-1"),
        (Scan::Connected, "DP-2"),
        (Scan::Disconnected, "DP-3"),
    ];
    assert_eq!(
        replug(events, vec!["HDMI-A-2", "HDMI-A-1"], |c| *c),
        [
            (Scan::Disconnected, "DP-3"),
            (Scan::Disconnected, "HDMI-A-2"),
            (Scan::Disconnected, "HDMI-A-1"),
            (Scan::Connected, "DP-2"),
            (Scan::Connected, "HDMI-A-2"),
            (Scan::Connected, "HDMI-A-1"),
            (Scan::Changed, "DP-1"),
        ]
    );
}

#[test]
fn a_connect_on_a_held_crtc_is_ignored_and_a_disconnect_always_applies() {
    assert_eq!(
        scan_action(true, false, Scan::Connected, true),
        ScanAction::Ignore
    );
    assert_eq!(
        scan_action(false, true, Scan::Connected, true),
        ScanAction::Ignore
    );
    assert_eq!(
        scan_action(true, false, Scan::Disconnected, true),
        ScanAction::Disconnect
    );
    assert_eq!(
        scan_action(false, false, Scan::Disconnected, true),
        ScanAction::Disconnect
    );
}

#[test]
fn a_drm_fd_that_keeps_failing_ends_the_session_and_leaves_the_loop() {
    use smithay::reexports::calloop::ping::make_ping;
    use std::cell::Cell;
    use std::rc::Rc;

    let mut h = crate::harness::Harness::new();
    let (ping, source) = make_ping().expect("ping");
    let errors = Cell::new(0);
    let calls = Rc::new(Cell::new(0));
    let token = Rc::new(Cell::new(None));
    let (seen, own) = (calls.clone(), token.clone());
    let t = h
        .state
        .handle
        .insert_source(source, move |(), _, state| {
            seen.set(seen.get() + 1);
            let e = smithay::backend::drm::DrmError::DeviceInactive;
            super::drm_error(state, &errors, own.get(), &e);
        })
        .expect("source");
    token.set(Some(t));
    for _ in 0..super::DRM_ERRORS_GONE - 1 {
        ping.ping();
        h.dispatch();
    }
    assert!(
        !h.state.session_fade.fading_out(),
        "errors below the limit end nothing"
    );
    assert!(!crate::crash::is_ending());
    for _ in 0..3 {
        ping.ping();
        h.dispatch();
    }
    assert_eq!(
        calls.get(),
        super::DRM_ERRORS_GONE,
        "the source is removed at the limit"
    );
    assert!(
        h.state.session_fade.fading_out(),
        "the session fades out to end"
    );
    assert!(
        crate::crash::is_ending(),
        "a panic in the fade ends the process"
    );
}

#[test]
fn the_configured_gpu_is_driven_only_when_the_seat_has_it() {
    assert_eq!(pick_gpu(Some(2), Some(1), &[1, 2]), Some(2));
    assert_eq!(
        pick_gpu(Some(3), Some(1), &[1, 2]),
        Some(1),
        "a GPU the seat lacks falls back to the primary"
    );
    assert_eq!(pick_gpu(None, Some(1), &[1, 2]), Some(1));
    assert_eq!(pick_gpu(None, None, &[2, 1]), Some(2));
    assert_eq!(pick_gpu::<u8>(None, None, &[]), None);
}

#[test]
fn an_inactive_start_defers_the_reset_the_scan_and_input() {
    assert_eq!(
        start_plan(true),
        StartPlan {
            reset: true,
            scan_now: true,
            suspend_input: false,
        }
    );
    assert_eq!(
        start_plan(false),
        StartPlan {
            reset: false,
            scan_now: false,
            suspend_input: true,
        },
        "an inactive seat resets, scans and takes input only on its first activation"
    );
}

#[test]
fn a_frame_showing_a_yuv_buffer_keeps_the_primary_plane_to_the_swapchain_format() {
    use smithay::backend::drm::compositor::FrameFlags;
    let any = FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY;
    assert!(
        frame_flags(false).contains(any),
        "RGB only: any format may scan out"
    );
    assert!(
        !frame_flags(true).contains(any),
        "a YUV buffer shown: no other format"
    );
    assert!(frame_flags(true).contains(FrameFlags::ALLOW_SCANOUT));
}

#[test]
fn overlay_planes_are_offered_only_with_the_key_and_no_drag() {
    assert!(offers_planes(true, false));
    assert!(
        !offers_planes(true, true),
        "a drag keeps every surface in the frame"
    );
    assert!(!offers_planes(false, false), "the key off offers nothing");
}

#[test]
fn a_drag_with_overlay_planes_sends_no_dma_buf_feedback() {
    assert!(sends_feedback(true, false));
    assert!(
        !sends_feedback(true, true),
        "a drag keeps each window's feedback"
    );
    assert!(sends_feedback(false, false));
    assert!(
        sends_feedback(false, true),
        "the key off: a drag withholds nothing"
    );
}

mod plane_feedback {
    use super::super::feedback::{
        PlaneFeedback, Scanout, current, eight_bit_first, on_primary, plane_formats, scanout,
        scanout_feedback,
    };
    use smithay::backend::allocator::{Format, Fourcc, Modifier, format::FormatSet};
    use smithay::backend::renderer::element::{Element, Id, Kind, solid::SolidColorRenderElement};
    use smithay::utils::{Physical, Rectangle};
    use smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags;
    use smithay::wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder};

    const TILED: Modifier = Modifier::I915_x_tiled;
    const RENDER_NODE: libc::dev_t = 1;
    const CARD: libc::dev_t = 2;

    fn set(formats: &[(Fourcc, Modifier)]) -> FormatSet {
        (formats.iter())
            .map(|&(code, modifier)| Format { code, modifier })
            .collect()
    }

    fn list(formats: FormatSet) -> Vec<Format> {
        formats.iter().copied().collect()
    }

    fn render() -> FormatSet {
        set(&[
            (Fourcc::Xrgb8888, TILED),
            (Fourcc::Abgr16161616f, TILED),
            (Fourcc::Nv12, TILED),
        ])
    }

    fn xrgb() -> FormatSet {
        set(&[(Fourcc::Xrgb8888, TILED)])
    }

    fn built(scanout: &FormatSet) -> Option<DmabufFeedback> {
        scanout_feedback(RENDER_NODE, &render(), CARD, scanout).unwrap()
    }

    /// The render tranche on the render node, after `first` (device, flags, formats).
    fn expected(first: &[(libc::dev_t, TrancheFlags, FormatSet)]) -> DmabufFeedback {
        let mut b = DmabufFeedbackBuilder::new(RENDER_NODE, render().iter().copied());
        for (device, flags, formats) in first {
            b = b.add_preference_tranche(*device, *flags, formats.iter().copied(), 4..=6);
        }
        b.build().unwrap()
    }

    fn primary_plane() -> FormatSet {
        set(&[(Fourcc::Xrgb8888, TILED), (Fourcc::Argb8888, TILED)])
    }

    fn overlay_plane() -> FormatSet {
        set(&[(Fourcc::Abgr16161616f, TILED), (Fourcc::Nv12, TILED)])
    }

    fn fp16() -> FormatSet {
        set(&[(Fourcc::Abgr16161616f, TILED)])
    }

    fn feedbacks(overlay_planes: bool) -> Scanout {
        let formats = plane_formats(
            &primary_plane(),
            [&overlay_plane()],
            overlay_planes,
            false,
            &render(),
        );
        scanout(RENDER_NODE, &render(), CARD, &formats).unwrap()
    }

    #[test]
    fn each_plane_kind_offers_its_own_planes_formats() {
        let formats = |overlay_planes, implicit| {
            let (primary, overlay) = plane_formats(
                &primary_plane(),
                [&overlay_plane()],
                overlay_planes,
                implicit,
                &render(),
            );
            (list(primary), list(overlay))
        };
        assert_eq!(
            formats(true, false),
            (list(xrgb()), list(fp16())),
            "the formats each kind scans that the renderer imports; NV12 never goes to a plane"
        );
        assert_eq!(
            formats(false, false),
            (list(xrgb()), vec![]),
            "the overlays offer nothing without overlay planes"
        );
        assert_eq!(
            formats(true, true),
            (vec![], vec![]),
            "implicit modifiers: nothing"
        );
    }

    #[test]
    fn a_windowed_surface_gets_the_overlays_formats_and_a_covering_one_the_primarys() {
        let tranche =
            |formats: FormatSet| Some(expected(&[(CARD, TrancheFlags::Scanout, formats)]));
        let on = feedbacks(true);
        assert_eq!(on.pick(true).cloned(), tranche(xrgb()));
        assert_eq!(on.pick(false).cloned(), tranche(fp16()));
        let off = feedbacks(false);
        assert_eq!(off.pick(true).cloned(), tranche(xrgb()));
        assert_eq!(
            off.pick(false),
            None,
            "without overlay planes a window gets the default feedback"
        );
    }

    #[test]
    fn the_primary_plane_takes_a_covering_element_or_the_one_it_scans() {
        let output = Rectangle::<i32, Physical>::from_size((1920, 1080).into());
        let element = |r: Rectangle<i32, Physical>| {
            SolidColorRenderElement::new(Id::new(), r, 0, [0.0, 0.0, 0.0, 1.0], Kind::Unspecified)
        };
        let window = element(Rectangle::new((100, 100).into(), (1280, 720).into()));
        let fullscreen = element(output);
        let larger = element(Rectangle::new((-10, -10).into(), (1940, 1100).into()));
        let elements = [window.clone(), fullscreen.clone(), larger.clone()];
        let ids = |scanned| on_primary(&elements, scanned, 1.0.into(), output);
        assert_eq!(ids(None), [fullscreen.id().clone(), larger.id().clone()]);
        assert!(
            ids(Some(window.id())).contains(window.id()),
            "the element the primary scans keeps the primary's formats"
        );
    }

    #[test]
    fn eight_bit_formats_lead_and_every_format_stays() {
        let linear = Modifier::Linear;
        let driver = set(&[
            (Fourcc::Abgr16161616f, TILED),
            (Fourcc::Xrgb2101010, TILED),
            (Fourcc::Argb8888, linear),
            (Fourcc::Argb8888, TILED),
            (Fourcc::Xbgr8888, TILED),
            (Fourcc::Nv12, linear),
        ]);
        assert_eq!(
            list(eight_bit_first(&driver)),
            list(set(&[
                (Fourcc::Argb8888, linear),
                (Fourcc::Argb8888, TILED),
                (Fourcc::Xbgr8888, TILED),
                (Fourcc::Abgr16161616f, TILED),
                (Fourcc::Xrgb2101010, TILED),
                (Fourcc::Nv12, linear),
            ]))
        );
    }

    #[test]
    fn same_formats_offer_one_feedback_to_both_kinds() {
        let same = plane_formats(&xrgb(), [&xrgb()], true, false, &render());
        let same = scanout(RENDER_NODE, &render(), CARD, &same).unwrap();
        assert_eq!(
            same.pick(true),
            same.pick(false),
            "a surface moving between the kinds is sent nothing"
        );
    }

    #[test]
    fn the_scanout_tranche_comes_first_flagged_scanout_on_the_card() {
        let scanout = (CARD, TrancheFlags::Scanout, xrgb());
        assert_eq!(
            built(&xrgb()),
            Some(expected(std::slice::from_ref(&scanout)))
        );
        assert_ne!(
            scanout_feedback(CARD, &render(), RENDER_NODE, &xrgb()).unwrap(),
            Some(expected(std::slice::from_ref(&scanout))),
            "the devices swapped"
        );
        assert_ne!(
            built(&xrgb()),
            Some(expected(&[(CARD, TrancheFlags::Sampling, xrgb())])),
            "a sampling tranche"
        );
        let render_first = (RENDER_NODE, TrancheFlags::Sampling, render());
        assert_ne!(
            built(&xrgb()),
            Some(expected(&[render_first, scanout])),
            "the render tranche first"
        );
    }

    #[test]
    fn no_scannable_format_builds_no_feedback() {
        assert_eq!(built(&FormatSet::default()), None);
    }

    #[test]
    fn the_scanout_feedback_is_built_once_per_overlay_planes_setting() {
        let mut slot: Option<PlaneFeedback> = None;
        let mut builds = 0;
        let mut ask = |slot: &mut Option<PlaneFeedback>, overlays: bool| {
            current(slot, overlays, || {
                builds += 1;
                feedbacks(overlays)
            })
            .pick(false)
            .is_some()
        };
        assert!(!ask(&mut slot, false));
        assert!(!ask(&mut slot, false));
        assert!(ask(&mut slot, true));
        assert!(ask(&mut slot, true));
        drop(ask);
        assert_eq!(builds, 2, "built on the first frame and on the switch");
    }

    #[test]
    fn a_failed_build_waits_for_the_next_overlay_planes_switch() {
        let mut slot: Option<PlaneFeedback> = None;
        let mut builds = 0;
        for _ in 0..3 {
            let got = current(&mut slot, false, || {
                builds += 1;
                Scanout::default()
            });
            assert!(got.pick(true).is_none());
        }
        assert_eq!(builds, 1, "no rebuild each frame after a failure");
    }
}

#[test]
fn an_imported_buffer_that_names_no_gpu_gets_the_renderers() {
    let (ours, theirs) = (1, 2);
    for linear in [true, false] {
        assert_eq!(name_gpu(None, ours, true, linear, 1), Some(ours));
        assert_eq!(name_gpu(None, ours, false, linear, 1), None, "refused");
        for gpus in [1, 2] {
            let kept = name_gpu(Some(theirs), ours, true, linear, gpus);
            assert_eq!(kept, Some(theirs), "the client's own stays");
        }
    }
}

#[test]
fn beside_a_second_gpu_only_a_tiled_buffer_gets_the_renderers() {
    assert_eq!(name_gpu(None, 1, true, true, 2), None, "linear");
    assert_eq!(name_gpu(None, 1, true, false, 2), Some(1));
}
