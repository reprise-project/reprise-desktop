//! The sharing indicator's menu: a row per app the screen is shared with or that controls this
//! computer, which stops its capture sessions (ending its portal session and stream), its
//! wlr-screencopy recordings and its input, and one that disconnects the remote desktop server's
//! clients. One whose capture or control just ended keeps its row while the dot lingers, and Stop
//! then keeps the portal from letting an app go on. The menu closes when a sharer it lists is gone
//! for good, but not as one joins, or starts and ends captures, which could keep it from being
//! clicked. While only repeated screenshots light the dot, it holds the tooltip's line and nothing
//! to pick, and closes with the dot.

use reprisekit::text::escape_mnemonic;
use reprisekit::tr;
use smithay::output::Output;

use crate::capture::{Share, Sharer};
use crate::compositor::State;
use crate::menuview::{MenuFrom, MenuKind};
use crate::raster::Rect;
use crate::startmenu::{MenuItem, MenuStyle};

/// The rows for `shares`, apps named by `name` from their app id in name order, Remote Desktop
/// last; the shares in row order. `unnamed` names the programs without an app id, where known.
fn menu(
    shares: Vec<Share>,
    name: impl Fn(&str) -> String,
    unnamed: Option<String>,
) -> (Vec<Share>, Vec<MenuItem>) {
    let mut named: Vec<(Option<String>, Share)> = (shares.into_iter())
        .map(|s| match &s.sharer {
            Sharer::App(id) if id.is_empty() && (s.screen || s.window) => {
                (Some(unnamed.clone().unwrap_or_else(|| name(id))), s)
            }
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
                Some(n) if !s.screen && !s.window => match &s.sharer {
                    Sharer::App(id) if id.is_empty() => tr!("sharing-menu-stop-control-unnamed"),
                    _ => tr!("sharing-menu-stop-control", app = escape_mnemonic(n)),
                },
                Some(n) => {
                    let what = escape_mnemonic(&crate::privacy::what_label(s.screen, s.window));
                    match &s.sharer {
                        Sharer::App(id) if id.is_empty() && unnamed.is_none() => {
                            tr!("sharing-menu-stop-unnamed", what = what)
                        }
                        _ => tr!("sharing-menu-stop", what = what, app = escape_mnemonic(n)),
                    }
                }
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
    let shares = crate::privacy::shares(state);
    let (shares, items) = if shares.is_empty() {
        let Some(line) = crate::privacy::stills_line(state) else {
            return;
        };
        (Vec::new(), vec![MenuItem::entry(line).enabled(false)])
    } else {
        let unnamed = crate::privacy::unnamed_app(state, &shares);
        menu(shares, |id| crate::privacy::app_name(state, id), unnamed)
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

/// Stops sharing with `sharer` and its control of this computer; nothing once its sessions ended
/// and its row's linger ran out.
pub fn pick(state: &mut State, sharer: Sharer) {
    match sharer {
        Sharer::App(ref id) => {
            let live = crate::capture::stop_sharer(state, &sharer);
            let controls = state.privacy.controls(id);
            let ended = crate::privacy::forget_ended(state, &sharer);
            if !live && !controls && !ended {
                return;
            }
            state.app_share_stopped(id);
            log::info!("sharing with {sharer:?} stopped from the tray");
            if controls {
                cut_control(state, id.clone());
            }
            crate::privacy::share_stopped(state);
            crate::captureborder::refresh(state);
            state.sync_grey_text();
        }
        Sharer::RemoteDesktop => {
            let live = (crate::capture::sharers(state).iter()).any(|s| s.sharer == sharer);
            if !crate::privacy::forget_ended(state, &sharer) && !live {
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
            crate::privacy::share_stopped(state);
        }
    }
}

/// Cuts app `id`'s input, on the next idle turn: the pick may be a key press of its own, which the
/// cut lets go of.
fn cut_control(state: &State, id: String) {
    state.handle.insert_idle(move |state| {
        state.eis_disconnect_app(&id);
        state.keys_destroy_app(&id);
        crate::privacy::forget_ended(state, &Sharer::App(id));
        crate::privacy::share_stopped(state);
        state.redraw_taskbars();
    });
}

/// What is shared or who controls this computer changed: an open menu closes when a sharer it lists
/// has gone, or when it lists none, over screenshots, and one came.
pub fn captures_changed(state: &mut State) {
    let Some(MenuKind::Sharing(shown)) = state.menus.first().map(|m| &m.kind) else {
        return;
    };
    let now = crate::privacy::shares(state);
    let listed = |s: &Share| now.iter().any(|x| x.sharer == s.sharer);
    if !shown.iter().all(listed) || shown.is_empty() && !now.is_empty() {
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
            control: false,
            direct: false,
        }
    }

    /// A share of a client the portal did not name.
    fn direct(screen: bool, window: bool) -> Share {
        Share {
            direct: true,
            ..share(app(""), screen, window)
        }
    }

    fn control(id: &str) -> Share {
        Share {
            control: true,
            ..share(app(id), false, false)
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
            control("q&a"),
            control(""),
            Share {
                control: true,
                ..share(app("obs"), true, false)
            },
        ];
        let name = |id: &str| match id {
            "firefox" => "Firefox".into(),
            "q&a" => "Q&A".into(),
            "obs" => "OBS".into(),
            "a.zed" => "Zed".into(),
            "" => "An application".into(),
            _ => "R&D".into(),
        };
        let (order, items) = menu(shares, name, None);
        let rows: Vec<(String, Option<char>)> = (items.iter())
            .map(|it| match it {
                MenuItem::Entry { label, .. } => (label.clone(), it.access_key()),
                _ => panic!("a row per share"),
            })
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "Stop an application controlling this computer".into(),
                    Some('s')
                ),
                ("Stop sharing your screen with Firefox".into(), Some('s')),
                ("Stop sharing your screen with OBS".into(), Some('s')),
                ("Stop Q&A controlling this computer".into(), Some('s')),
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
                app(""),
                app("firefox"),
                app("obs"),
                app("q&a"),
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
        let name = |id: &str| match id {
            "zed" => "Zed".into(),
            id => id.into(),
        };
        let (order, _) = menu(shares, name, None);
        let sharers: Vec<Sharer> = order.into_iter().map(|s| s.sharer).collect();
        assert_eq!(
            sharers,
            [app("alpha"), app("zed"), app("zoom"), Sharer::RemoteDesktop]
        );
    }

    #[test]
    fn a_program_without_an_app_id_goes_by_the_name_on_its_cast() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut named = h.connect_app_capture(SIZE, "obs");
        let _obs = sharing(&mut h, &mut named);
        let mut unnamed = h.connect_app_capture(SIZE, "");
        let _s = sharing(&mut h, &mut unnamed);
        let labels = |h: &mut Harness, names: &[&str]| -> Vec<String> {
            h.state.close_menu();
            h.state.privacy.set_cast_apps(names);
            click(h, BTN_RIGHT);
            (h.state.menus[0].items.iter())
                .filter_map(|it| match it {
                    MenuItem::Entry { label, .. } => Some(label.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            labels(&mut h, &["Brave", "obs"]),
            [
                "Stop sharing your screen with Brave",
                "Stop sharing your screen with obs"
            ]
        );
        let unknown = [
            "Stop sharing your screen with an application",
            "Stop sharing your screen with obs",
        ];
        assert_eq!(labels(&mut h, &["obs"]), unknown);
        assert_eq!(
            labels(&mut h, &["An application", "Brave", "obs"]),
            unknown,
            "one of two has no name"
        );
        let mut recorder = h.connect_capture(SIZE);
        let _r = sharing(&mut h, &mut recorder);
        assert_eq!(
            labels(&mut h, &["Brave", "obs"]),
            unknown,
            "its Stop ends the capture without the portal too"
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
    fn the_open_menu_stays_as_another_share_starts_and_closes_once_a_listed_one_is_gone() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let s = sharing(&mut h, &mut firefox);
        click(&mut h, BTN_LEFT);
        let row = vec![share(app("firefox"), true, false)];
        assert_eq!(open_shares(&h), Some(row.clone()));
        let mut obs = h.connect_app_capture(SIZE, "obs");
        let _t = sharing(&mut h, &mut obs);
        assert_eq!(open_shares(&h), Some(row), "open as obs started");
        h.state.close_menu();
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h).map(|s| s.len()), Some(2));
        firefox.ext_end(&mut h, s);
        h.until("firefox's row goes with its Stop", |s| s.menus.is_empty());
    }

    /// A cast that takes one frame, as the portal's for an app, and ends.
    fn one_frame_cast(h: &mut Harness, app_id: &str) {
        let mut c = h.connect_app_capture(SIZE, app_id);
        let mut s = c.ext_session(h);
        c.ext_frame(h, &mut s);
        c.ext_end(h, s);
    }

    #[test]
    fn an_apps_ended_cast_keeps_its_stop_until_the_dot_goes() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let s = firefox.ext_session(&mut h);
        click(&mut h, BTN_LEFT);
        let row = vec![share(app("firefox"), true, false)];
        assert_eq!(open_shares(&h), Some(row.clone()));
        firefox.ext_end(&mut h, s);
        assert_eq!(open_shares(&h), Some(row.clone()), "open over its end");
        one_frame_cast(&mut h, "firefox");
        assert_eq!(open_shares(&h), Some(row), "and over the next");
        h.until("the dot goes", |s| !s.privacy.sharing_shown());
        h.until("the menu closes", |s| s.menus.is_empty());
        click(&mut h, BTN_LEFT);
        assert_eq!(open_shares(&h), None, "nothing to stop");
    }

    #[test]
    fn a_share_that_ends_as_its_program_disconnects_or_its_screen_goes_keeps_its_stop() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let _s = firefox.ext_session(&mut h);
        drop(firefox);
        h.run_for(20);
        assert_eq!(
            crate::privacy::shares(&h.state),
            [share(app("firefox"), true, false)]
        );
        crate::privacy::forget_ended(&mut h.state, &app("firefox"));
        let second = h.output("TEST-2", SIZE.0, SIZE.1);
        let mut unnamed = h.connect_capture(SIZE);
        let s = sharing(&mut h, &mut unnamed);
        for o in [h.state.scene.outputs()[0].clone(), second] {
            h.state.captures.output_gone(&o);
        }
        unnamed.ext_end(&mut h, s);
        assert_eq!(crate::privacy::shares(&h.state), [direct(true, false)]);
        h.until("its row goes", |s| crate::privacy::shares(s).is_empty());
    }

    /// Clients that capture with no portal, one connection after another, each a share that ends.
    #[test]
    fn a_program_that_joins_and_leaves_over_and_over_leaves_the_menu_open_for_its_stop() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let live = sharing(&mut h, &mut firefox);
        click(&mut h, BTN_LEFT);
        let row = vec![share(app("firefox"), true, false)];
        let flap = |h: &mut Harness, ext: bool| {
            let mut c = h.connect_capture(SIZE);
            if ext {
                let s = sharing(h, &mut c);
                c.ext_end(h, s);
            } else {
                for _ in 0..2 {
                    c.wlr_shot(h);
                    h.run_for(40);
                }
            }
        };
        for ext in [true, false, true] {
            flap(&mut h, ext);
            assert_eq!(open_shares(&h), Some(row.clone()), "ext {ext}");
        }
        h.state.close_menu();
        click(&mut h, BTN_LEFT);
        let both = vec![direct(true, false), share(app("firefox"), true, false)];
        assert_eq!(open_shares(&h), Some(both.clone()));
        flap(&mut h, true);
        assert_eq!(open_shares(&h), Some(both));
        h.state.menu_activate(0, 1);
        firefox.roundtrip(&mut h);
        assert!(firefox.stopped(&live));
    }

    #[test]
    fn the_menu_stays_as_an_app_restarts_one_of_its_two_casts_and_stop_ends_both() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut portal = h.connect_portal_capture(SIZE);
        portal.hear_app_stops(&mut h);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "notes", 30, 20);
        let mut screen = h.connect_app_capture(SIZE, "firefox");
        let live = screen.ext_session(&mut h);
        let mut window = h.connect_app_capture(SIZE, "firefox");
        click(&mut h, BTN_LEFT);
        assert_eq!(
            open_shares(&h),
            Some(vec![share(app("firefox"), true, false)])
        );
        let both = [share(app("firefox"), true, true)];
        for _ in 0..3 {
            let s = window.window_session(&mut h);
            assert_eq!(crate::privacy::shares(&h.state), both);
            assert!(open_shares(&h).is_some(), "open as the window's starts");
            window.ext_end(&mut h, s);
            assert_eq!(crate::privacy::shares(&h.state), both);
            assert!(open_shares(&h).is_some(), "and as it ends");
        }
        let s = window.window_session(&mut h);
        h.state.menu_activate(0, 0);
        screen.roundtrip(&mut h);
        window.roundtrip(&mut h);
        assert!(screen.stopped(&live) && window.stopped(&s));
        assert!(crate::privacy::shares(&h.state).is_empty());
        portal.roundtrip(&mut h);
        assert_eq!(portal.app_stops(), ["firefox"]);
    }

    #[test]
    fn a_stop_is_told_to_the_portal_for_a_live_cast_and_one_that_just_ended() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut portal = h.connect_portal_capture(SIZE);
        portal.hear_app_stops(&mut h);
        let mut firefox = h.connect_app_capture(SIZE, "firefox");
        let s = firefox.ext_session(&mut h);
        pick(&mut h.state, app("firefox"));
        firefox.roundtrip(&mut h);
        assert!(firefox.stopped(&s));
        firefox.ext_end(&mut h, s);
        pick(&mut h.state, app("firefox"));
        one_frame_cast(&mut h, "");
        one_frame_cast(&mut h, "obs");
        click(&mut h, BTN_LEFT);
        let both = vec![share(app(""), true, false), share(app("obs"), true, false)];
        assert_eq!(open_shares(&h), Some(both));
        pick(&mut h.state, app(""));
        assert!(h.state.privacy.sharing_shown(), "obs can still be stopped");
        pick(&mut h.state, app("obs"));
        assert!(!h.state.privacy.sharing_shown(), "the dot goes at once");
        portal.roundtrip(&mut h);
        assert_eq!(portal.app_stops(), ["firefox", "", "obs"]);
    }

    #[test]
    fn an_app_that_controls_without_a_share_has_a_row_whose_stop_cuts_its_input_alone() {
        use crate::eis::Kind;
        use crate::inputproto::DEVICE_KEYBOARD;
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut portal = h.connect_portal_capture(SIZE);
        portal.hear_app_stops(&mut h);
        let ours = h.ei_keyboard_as(Kind::Sender, false, DEVICE_KEYBOARD, "org.example.A");
        let keys = h.state.keys_create(Some("org.example.A".into()));
        let theirs = h.ei_keyboard_as(Kind::Sender, false, DEVICE_KEYBOARD, "org.example.B");
        let server = h.ei_keyboard_as(Kind::Sender, true, DEVICE_KEYBOARD, "org.example.A");
        click(&mut h, BTN_LEFT);
        assert_eq!(
            open_shares(&h),
            Some(vec![control("org.example.A"), control("org.example.B")])
        );
        h.state.menu_activate(0, 0);
        portal.roundtrip(&mut h);
        assert_eq!(portal.app_stops(), ["org.example.A"]);
        let eis = &h.state.inputproto.eis;
        assert!(eis.get(ours.id).is_none() && !h.state.inputproto.keys.exists(keys));
        assert!(eis.get(theirs.id).is_some() && eis.get(server.id).is_some());
        assert_eq!(crate::privacy::shares(&h.state), [control("org.example.B")]);
        pick(&mut h.state, app("org.example.B"));
        portal.roundtrip(&mut h);
        assert!(!h.state.privacy.dot_shown(), "the dot goes at once");
        pick(&mut h.state, app("org.example.B"));
        portal.roundtrip(&mut h);
        assert_eq!(portal.app_stops(), ["org.example.A", "org.example.B"]);
    }

    #[test]
    fn the_menu_stays_as_an_app_lets_go_of_its_input_and_takes_it_again() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut portal = h.connect_portal_capture(SIZE);
        portal.hear_app_stops(&mut h);
        let mut keys = h.state.keys_create(Some("a".into()));
        click(&mut h, BTN_LEFT);
        for _ in 0..3 {
            h.state.keys_destroy(keys);
            assert_eq!(open_shares(&h), Some(vec![control("a")]));
            assert!(h.state.privacy.dot_shown());
            keys = h.state.keys_create(Some("a".into()));
        }
        h.state.keys_destroy(keys);
        h.state.menu_activate(0, 0);
        assert!(!h.state.privacy.dot_shown());
        portal.roundtrip(&mut h);
        assert_eq!(portal.app_stops(), ["a"], "it may go on a moment later");
    }

    #[test]
    fn an_app_that_picks_its_own_stop_with_a_key_leaves_no_key_down() {
        use crate::eis::Kind;
        use crate::inputproto::DEVICE_KEYBOARD;
        const ENTER: u32 = 28;
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let _peer = h.ei_keyboard_as(Kind::Sender, false, DEVICE_KEYBOARD, "a");
        let keys = h.state.keys_create(Some("a".into()));
        click(&mut h, BTN_LEFT);
        h.state.keys_key(keys, 108, true);
        h.state.keys_key(keys, 108, false);
        h.state.keys_key(keys, ENTER, true);
        h.run_for(20);
        assert_eq!(open_shares(&h), None, "the row was picked");
        assert!(!h.state.inputproto.keys.exists(keys));
        let keyboard = h.state.seat.get_keyboard().unwrap();
        assert!(keyboard.pressed_keys().is_empty());
        assert!(!h.state.privacy.dot_shown());
    }

    #[test]
    fn a_stop_with_no_portal_connected_is_told_to_the_next_one_once() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        for id in ["obs", "firefox", "obs"] {
            one_frame_cast(&mut h, id);
            pick(&mut h.state, app(id));
        }
        let mut portal = h.connect_portal_capture(SIZE);
        portal.hear_app_stops(&mut h);
        assert_eq!(portal.app_stops(), ["firefox", "obs"]);
        let mut next = h.connect_portal_capture(SIZE);
        next.hear_app_stops(&mut h);
        assert!(next.app_stops().is_empty());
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
        assert_eq!(open_shares(&h), Some(vec![direct(true, false)]));
        let label = match &h.state.menus[0].items[0] {
            MenuItem::Entry { label, .. } => label.clone(),
            _ => panic!("a row"),
        };
        assert_eq!(label, "Stop sharing your screen with an application");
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
    fn disconnect_on_a_row_that_lingers_asks_the_server_too_and_takes_the_row() {
        let mut h = Harness::new();
        h.output("TEST-1", SIZE.0, SIZE.1);
        let mut rdp = h.connect_remote_capture(SIZE);
        let s = sharing(&mut h, &mut rdp);
        rdp.ext_end(&mut h, s);
        assert!(crate::capture::sharers(&h.state).is_empty());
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
        assert!(crate::privacy::shares(&h.state).is_empty());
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
