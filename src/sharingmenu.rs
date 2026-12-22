//! The sharing indicator's menu: a row per app the screen is shared with, which stops its capture
//! sessions (ending its portal session and stream) and its wlr-screencopy recordings, and one that
//! disconnects the remote desktop server's clients. It closes when what is shared changes under it.
//! While only repeated screenshots light the dot, it holds the tooltip's line and nothing to pick,
//! and closes with the dot.

use reprisekit::text::escape_mnemonic;
use reprisekit::tr;
use smithay::output::Output;

use crate::capture::{Share, Sharer};
use crate::compositor::State;
use crate::menuview::{MenuFrom, MenuKind};
use crate::raster::Rect;
use crate::startmenu::{MenuItem, MenuStyle};

/// The rows for `shares`, apps named by `name` from their app id in name order, Remote Desktop
/// last; the shares in row order.
fn menu(shares: Vec<Share>, name: impl Fn(&str) -> String) -> (Vec<Share>, Vec<MenuItem>) {
    let mut named: Vec<(Option<String>, Share)> = (shares.into_iter())
        .map(|s| match &s.sharer {
            Sharer::App(id) => (Some(name(id)), s),
            Sharer::RemoteDesktop => (None, s),
        })
        .collect();
    named.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) => reprisekit::names::natural_cmp(a, b),
        _ => a.is_none().cmp(&b.is_none()),
    });
    let items = (named.iter())
        .map(|(n, s)| {
            let label = match n {
                Some(n) => tr!(
                    "sharing-menu-stop",
                    what = escape_mnemonic(&crate::privacy::what_label(s.screen, s.window)),
                    app = escape_mnemonic(n)
                ),
                None => tr!("sharing-menu-disconnect"),
            };
            MenuItem::item(&label)
        })
        .collect();
    (named.into_iter().map(|(_, s)| s).collect(), items)
}

/// Opens the menu over the sharing cell at `cell`; nothing while nothing is shared or repeats
/// screenshots.
pub fn open(state: &mut State, output: &Output, cell: Rect) {
    if state.layout_box(Some(output)).width <= 0 {
        return;
    }
    let shares = crate::capture::sharers(state);
    let (shares, items) = if shares.is_empty() {
        let Some(line) = crate::privacy::stills_line(state) else {
            return;
        };
        (Vec::new(), vec![MenuItem::entry(line).enabled(false)])
    } else {
        menu(shares, |id| crate::privacy::app_name(state, id))
    };
    let usable = state.usable_area(Some(output));
    let layout = MenuStyle::context_for(&state.config.theme, &items)
        .at_scale(state.draw_scale_at(Some(output)))
        .layout_in(&state.config.theme, &state.text, &items, usable);
    let (x, y) = crate::barplace::bar_popup(
        &state.bar_placement(output),
        cell,
        (layout.width, layout.height),
        usable,
    );
    state.push_menu(
        0,
        (x, y),
        layout,
        items,
        output.clone(),
        MenuKind::Sharing(shares),
        MenuFrom::Bar,
    );
    state.redraw_menu(0);
}

/// Stops sharing with `sharer`; nothing once its sessions ended.
pub fn pick(state: &mut State, sharer: Sharer) {
    match sharer {
        Sharer::App(_) => {
            if !crate::capture::stop_sharer(state, &sharer) {
                return;
            }
            log::info!("sharing with {sharer:?} stopped from the tray");
            crate::privacy::share_stopped(state);
            crate::captureborder::refresh(state);
            state.sync_grey_text();
        }
        Sharer::RemoteDesktop => {
            if !(crate::capture::sharers(state).iter()).any(|s| s.sharer == Sharer::RemoteDesktop) {
                return;
            }
            log::info!("remote desktop disconnected from the tray");
            // Where Start offers Disconnect, it locks the console as that does; at the seat the
            // person there picked it, and the session stays open.
            if crate::console::disconnect_offered(state) {
                crate::console::disconnect(state);
            } else {
                crate::console::end_clients(state, crate::console::ClientsEnd::Disconnect);
            }
        }
    }
}

/// What the capture sessions share changed: an open menu listing something else closes.
pub fn captures_changed(state: &mut State) {
    let Some(MenuKind::Sharing(shown)) = state.menus.first().map(|m| &m.kind) else {
        return;
    };
    let now = crate::capture::sharers(state);
    if shown.len() != now.len() || !shown.iter().all(|s| now.contains(s)) {
        state.close_menu();
    }
}

/// The repeated screenshots stopped lighting the dot: an open menu showing them closes.
pub fn stills_ended(state: &mut State) {
    if let Some(MenuKind::Sharing(shown)) = state.menus.first().map(|m| &m.kind)
        && shown.is_empty()
    {
        state.close_menu();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{CaptureClient, ExtSession, Harness};
    use crate::input::{BTN_LEFT, BTN_RIGHT};
    use crate::tray::builtin::{self, Builtin};

    const SIZE: (i32, i32) = (64, 48);

    fn app(id: &str) -> Sharer {
        Sharer::App(id.into())
    }

    fn share(sharer: Sharer, screen: bool, window: bool) -> Share {
        Share {
            sharer,
            screen,
            window,
        }
    }

    /// A capture session of the screen that asked for two frames, which makes it a share.
    fn sharing(h: &mut Harness, c: &mut CaptureClient) -> ExtSession {
        let mut s = c.ext_session(h);
        c.ext_frame(h, &mut s);
        c.ext_frame(h, &mut s);
        s
    }

    fn click(h: &mut Harness, button: u32) {
        let output = h.state.scene.outputs()[0].clone();
        builtin::click(
            &mut h.state,
            &output,
            Builtin::Sharing,
            Rect::new(40, 30, 16, 16),
            button,
        );
    }

    fn open_shares(h: &Harness) -> Option<Vec<Share>> {
        match h.state.menus.first().map(|m| &m.kind) {
            Some(MenuKind::Sharing(s)) => Some(s.clone()),
            _ => None,
        }
    }

    #[test]
    fn rows_name_what_is_shared_and_with_whom_in_name_order_and_take_their_access_keys() {
        let shares = vec![
            share(Sharer::RemoteDesktop, true, false),
            share(app("a.zed"), true, true),
            share(app("r&d"), false, true),
            share(app("firefox"), true, false),
        ];
        let (order, items) = menu(shares, |id| match id {
            "firefox" => "Firefox".into(),
            "a.zed" => "Zed".into(),
            _ => "R&D".into(),
        });
        let rows: Vec<(String, Option<char>)> = (items.iter())
            .map(|it| match it {
                MenuItem::Entry { label, .. } => (label.clone(), it.access_key()),
                _ => panic!("a row per share"),
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("Stop sharing your screen with Firefox".into(), Some('s')),
                ("Stop sharing a window with R&D".into(), Some('s')),
                (
                    "Stop sharing your screen and a window with Zed".into(),
                    Some('s')
                ),
                ("Disconnect Remote Desktop".into(), Some('d')),
            ]
        );
        let sharers: Vec<Sharer> = order.into_iter().map(|s| s.sharer).collect();
        assert_eq!(
            sharers,
            [
                app("firefox"),
                app("r&d"),
                app("a.zed"),
                Sharer::RemoteDesktop
            ],
            "a pick finds the share its row names"
        );
    }

    #[test]
    fn rows_sort_by_name_ignoring_case() {
        let shares = vec![
            share(Sharer::RemoteDesktop, true, false),
            share(app("zoom"), true, false),
            share(app("zed"), true, false),
            share(app("alpha"), true, false),
        ];
        let (order, _) = menu(shares, |id| match id {
            "zed" => "Zed".into(),
            id => id.into(),
        });
        let sharers: Vec<Sharer> = order.into_iter().map(|s| s.sharer).collect();
        assert_eq!(
            sharers,
            [app("alpha"), app("zed"), app("zoom"), Sharer::RemoteDesktop]
        );
    }

    #[test]
    fn stopping_an_unnamed_share_leaves_another_unnamed_clients_one_shot_capture() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut sharer = h.connect_capture(SIZE);
        let s = sharing(&mut h, &mut sharer);
        let mut shot = h.connect_capture(SIZE);
        let mut one = shot.ext_session(&mut h);
        shot.ext_frame(&mut h, &mut one);
        let pointer = shot.cursor_session(&mut h);
        pick(&mut h.state, app(""));
        sharer.roundtrip(&mut h);
        shot.roundtrip(&mut h);
        assert!(sharer.stopped(&s));
        assert!(!shot.stopped(&one), "the screenshot goes on");
        assert!(!shot.stopped(&pointer), "with its pointer session");
    }

    #[test]
    fn a_stop_ends_the_clients_session_that_has_not_shared_yet() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut client = h.connect_capture(SIZE);
        let s = sharing(&mut h, &mut client);
        let mut next = client.ext_session(&mut h);
        client.ext_frame(&mut h, &mut next);
        pick(&mut h.state, app(""));
        client.roundtrip(&mut h);
        assert!(client.stopped(&s));
        assert!(client.stopped(&next), "it would share on its next frame");
    }

    #[test]
    fn a_stop_ends_the_apps_pointer_session_too() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let _s = sharing(&mut h, &mut firefox);
        let pointer = firefox.cursor_session(&mut h);
        let mut obs = h.connect_app_capture(SIZE, "obs");
        let _t = sharing(&mut h, &mut obs);
        let other = obs.cursor_session(&mut h);
        pick(&mut h.state, app("firefox"));
        firefox.roundtrip(&mut h);
        obs.roundtrip(&mut h);
        assert!(firefox.stopped(&pointer));
        assert!(!obs.stopped(&other));
    }

    #[test]
    fn either_button_opens_the_menu_listing_each_sharer_once_and_stop_ends_only_its_sessions() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let s = sharing(&mut h, &mut firefox);
        let s2 = sharing(&mut h, &mut firefox);
        let mut obs = h.connect_app_capture(SIZE, "obs");
        let t = sharing(&mut h, &mut obs);
        let both = vec![
            share(app("firefox"), true, false),
            share(app("obs"), true, false),
        ];
        click(&mut h, BTN_RIGHT);
        assert_eq!(open_shares(&h), Some(both.clone()));
        h.state.close_menu();
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h), Some(both));
        h.state.menu_activate(0, 0);
        firefox.roundtrip(&mut h);
        obs.roundtrip(&mut h);
        assert!(
            firefox.stopped(&s) && firefox.stopped(&s2),
            "both of its sessions stop"
        );
        assert!(!obs.stopped(&t), "another app's goes on");
        assert_eq!(
            crate::capture::sharers(&h.state),
            [share(app("obs"), true, false)]
        );
        assert!(
            h.state.privacy.sharing_shown(),
            "the dot stays while obs shares"
        );
    }

    #[test]
    fn a_200_px_bar_keeps_the_sharing_cell_and_its_menu_stops_the_share_in_every_interface() {
        use crate::tray::{Cell, cell_at};
        for interface in ["classic", "blue", "glass"] {
            let text = format!(
                "[appearance]\ninterface = \"{interface}\"\n[keyboard]\nlayout = \"us,de\"\n\
                 [taskbar]\nnetwork_meter = true\n"
            );
            let config = crate::config::Config::parse(&text).expect("the config");
            let mut h = Harness::with_config(config);
            h.output("TEST-1", 200, 480);
            let mut firefox = h.connect_app_capture((200, 480), "firefox");
            let s = sharing(&mut h, &mut firefox);
            h.dispatch();
            let own = builtin::shown(&h.state);
            let bar = &h.state.bars[0];
            let cell = (0..bar.layout.tray.len())
                .find(|&i| match cell_at(&h.state, bar.tree, i) {
                    Some(Cell::Builtin(k)) => own[k] == Builtin::Sharing,
                    _ => false,
                })
                .unwrap_or_else(|| panic!("{interface}: the Sharing cell"));
            let r = bar.layout.tray[cell];
            let shown = h.state.bar_drawn(&bar.output).shown;
            h.pointer_to(
                f64::from(shown.x + r.x + r.width / 2),
                f64::from(shown.y + r.y + r.height / 2),
            );
            h.button(BTN_LEFT, true);
            h.button(BTN_LEFT, false);
            assert_eq!(
                open_shares(&h),
                Some(vec![share(app("firefox"), true, false)]),
                "{interface}"
            );
            h.state.menu_activate(0, 0);
            firefox.roundtrip(&mut h);
            assert!(firefox.stopped(&s), "{interface}");
        }
    }

    #[test]
    fn stopping_the_last_share_takes_the_dot_and_border_at_once_and_a_second_stop_does_nothing() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        h.state.config.capture_border = true;
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let s = sharing(&mut h, &mut firefox);
        assert!(h.state.privacy.dot_shown());
        assert!(!crate::captureborder::ongoing(&h.state).is_empty());
        pick(&mut h.state, app("firefox"));
        firefox.roundtrip(&mut h);
        assert!(firefox.stopped(&s));
        assert!(
            crate::captureborder::ongoing(&h.state).is_empty(),
            "no border"
        );
        assert!(
            !h.state.privacy.dot_shown(),
            "the dot goes without its linger"
        );
        pick(&mut h.state, app("firefox"));
        firefox.ext_end(&mut h, s);
        pick(&mut h.state, app("firefox"));
        assert!(crate::capture::sharers(&h.state).is_empty());
    }

    #[test]
    fn the_open_menu_closes_when_a_share_starts_or_ends() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let s = sharing(&mut h, &mut firefox);
        click(&mut h, BTN_LEFT);
        assert!(open_shares(&h).is_some());
        let mut obs = h.connect_app_capture(SIZE, "obs");
        let _t = sharing(&mut h, &mut obs);
        assert_eq!(open_shares(&h), None, "closed as obs started");
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h).map(|s| s.len()), Some(2));
        firefox.ext_end(&mut h, s);
        assert_eq!(open_shares(&h), None, "closed as firefox ended");
    }

    #[test]
    fn an_apps_cast_is_shared_from_its_start_and_lights_the_dot_with_a_single_frame() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        h.state.config.capture_border = true;
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let mut s = firefox.ext_session(&mut h);
        assert!(h.state.privacy.sharing_shown(), "before its first frame");
        assert_eq!(crate::captureborder::ongoing(&h.state).len(), 1, "a border");
        click(&mut h, BTN_LEFT);
        assert_eq!(
            open_shares(&h),
            Some(vec![share(app("firefox"), true, false)])
        );
        h.state.close_menu();
        firefox.ext_frame(&mut h, &mut s);
        firefox.ext_end(&mut h, s);
        assert!(h.state.privacy.sharing_shown(), "the dot outlasts it");
        h.until("the dot goes", |s| !s.privacy.sharing_shown());

        let mut unnamed = h.connect_capture(SIZE);
        let mut s = unnamed.ext_session(&mut h);
        unnamed.ext_frame(&mut h, &mut s);
        assert!(!h.state.privacy.sharing_shown(), "a screenshot shows none");
    }

    #[test]
    fn a_screencopy_recording_gets_a_row_whose_stop_ends_it_and_refuses_its_next_frames() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        h.state.config.capture_border = true;
        let mut rec = h.connect_capture(SIZE);
        let record = |h: &mut Harness, rec: &mut CaptureClient| {
            for _ in 0..2 {
                rec.wlr_shot(h);
                h.run_for(40);
            }
        };
        record(&mut h, &mut rec);
        assert!(h.state.privacy.sharing_shown(), "a recording");
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h), Some(vec![share(app(""), true, false)]));
        let label = match &h.state.menus[0].items[0] {
            MenuItem::Entry { label, .. } => label.clone(),
            _ => panic!("a row"),
        };
        assert_eq!(label, "Stop sharing your screen with An application");
        h.state.menu_activate(0, 0);
        rec.roundtrip(&mut h);
        assert!(!h.state.privacy.sharing_shown(), "the dot goes at once");
        assert!(
            crate::captureborder::ongoing(&h.state).is_empty(),
            "no border"
        );
        record(&mut h, &mut rec);
        assert!(
            crate::captureborder::recorded_wlr(&h.state).is_empty(),
            "its later frames are refused"
        );
        assert!(crate::capture::sharers(&h.state).is_empty());
        assert!(!h.state.privacy.sharing_shown());
    }

    #[test]
    fn nothing_opens_while_only_the_recorder_or_a_screenshot_captures() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut rec = h.connect_recorder_capture(SIZE);
        let _r = sharing(&mut h, &mut rec);
        let mut shot = h.connect_capture(SIZE);
        let mut one = shot.ext_session(&mut h);
        shot.ext_frame(&mut h, &mut one);
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h), None);
    }

    /// Two screenshots from one program, which light the dot.
    fn screenshots(h: &mut Harness) {
        for _ in 0..2 {
            h.connect_capture(SIZE).wlr_shot(h);
        }
        assert!(h.state.privacy.dot_shown());
    }

    #[test]
    fn repeated_screenshots_open_the_tooltips_line_with_nothing_to_pick_and_close_with_the_dot() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        screenshots(&mut h);
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h), Some(Vec::new()), "no Stop row");
        assert_eq!(
            h.state.menus[0].items,
            [MenuItem::entry("Your screen was captured").enabled(false)]
        );
        h.run_for(crate::privacy::STILL_HOLD.mul_f32(1.5).as_millis() as u64);
        assert!(!h.state.privacy.dot_shown());
        assert_eq!(open_shares(&h), None, "closed as the dot went");
    }

    #[test]
    fn a_share_starting_closes_the_screenshots_menu_and_the_next_lists_only_its_stop_row() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        screenshots(&mut h);
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h), Some(Vec::new()));
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let _s = sharing(&mut h, &mut firefox);
        assert_eq!(open_shares(&h), None, "closed as firefox started");
        screenshots(&mut h);
        click(&mut h, BTN_LEFT);
        assert_eq!(
            open_shares(&h),
            Some(vec![share(app("firefox"), true, false)])
        );
        assert_eq!(
            h.state.menus[0].items.len(),
            1,
            "no line for the screenshots"
        );
    }

    #[test]
    fn disconnect_asks_the_remote_desktop_server_to_end_its_clients_while_it_shares() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        pick(&mut h.state, Sharer::RemoteDesktop);
        assert!(
            h.state.ended_clients.is_empty(),
            "nothing shared, nothing asked"
        );
        let mut rdp = h.connect_remote_capture(SIZE);
        let s = sharing(&mut h, &mut rdp);
        click(&mut h, BTN_LEFT);
        assert_eq!(
            open_shares(&h),
            Some(vec![share(Sharer::RemoteDesktop, true, false)])
        );
        h.state.menu_activate(0, 0);
        assert_eq!(
            h.state.ended_clients,
            [crate::console::ClientsEnd::Disconnect]
        );
        assert!(!h.state.console_locked(), "picked at the seat");
        rdp.roundtrip(&mut h);
        assert!(!rdp.stopped(&s), "the server ends its own sessions");
    }

    #[test]
    fn disconnect_off_the_seat_locks_the_console_as_start_does() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        h.state.lock.helpers.finger = |_| None;
        let _peer = h.ei_remote_session();
        crate::lockview::seat_away(&mut h.state, true);
        let mut rdp = h.connect_remote_capture(SIZE);
        let _s = sharing(&mut h, &mut rdp);
        assert!(!h.state.console_locked());
        pick(&mut h.state, Sharer::RemoteDesktop);
        assert!(h.state.console_locked());
        assert_eq!(
            h.state.ended_clients,
            [crate::console::ClientsEnd::Disconnect]
        );
    }
}
