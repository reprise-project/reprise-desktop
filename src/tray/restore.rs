//! A primary click on a tray icon whose program shows nothing of its own: after [`GRACE`],
//! Reprise brings up that program's most recently minimized window as its task button would. A
//! program that asked to activate a window, mapped or unmapped one or restored a window itself in
//! that time is left alone. So is the click once the focus moved, the user pressed or typed
//! elsewhere, or another program's prompt holds the keyboard. Only windows of the process that
//! serves the item (for a sandboxed item, windows sandboxed as its app) count.

use std::time::Duration;

use reprisefs::apps::DesktopId;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::activation::Mark;
use crate::compositor::State;
use crate::window::WindowId;

use super::TrayItem;

/// A toolkit that handles `Activate` itself asks for activation within a frame or two; a busy one
/// may take a few hundred ms. Much longer and the window comes up late enough to feel slow.
pub const GRACE: Duration = Duration::from_millis(400);

/// The program behind a clicked item: its process, or its app when the item is sandboxed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub pid: Option<i32>,
    pub app: Option<DesktopId>,
}

impl Owner {
    /// Whether a window of process `pid`, sandboxed as desktop id `app`, is this program's.
    pub fn claims(&self, pid: Option<i32>, app: Option<&DesktopId>) -> bool {
        match self.pid {
            Some(p) => pid == Some(p),
            None => self.app.is_some() && app == self.app.as_ref(),
        }
    }
}

/// One mapped window of the program. `listed`: it has a task button on the current desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub id: WindowId,
    pub minimized: bool,
    pub minimized_seq: u64,
    pub listed: bool,
}

/// The program's mapped windows, ordered by id, and the focused window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub windows: Vec<Shown>,
    pub focused: Option<WindowId>,
}

/// The window to bring up once the grace is over: `before` was seen at the click, `after` now,
/// and `asked` says whether the program asked to activate one of its windows in between.
pub fn to_restore(before: &Seen, after: &Seen, asked: bool) -> Option<WindowId> {
    if asked || before != after {
        return None;
    }
    (after.windows.iter())
        .filter(|s| s.minimized && s.listed)
        .max_by_key(|s| s.minimized_seq)
        .map(|s| s.id)
}

/// A click waiting out its grace.
pub struct Pending {
    owner: Owner,
    before: Seen,
    /// The user's input as of the click: any press since, a key to Reprise or a key that turns
    /// to another program moves it.
    input: Mark,
    asked: bool,
    timer: RegistrationToken,
}

/// The program behind `item`: its process, or its app when it is sandboxed; `None` without either.
pub(super) fn owner(state: &State, item: &TrayItem) -> Option<Owner> {
    let app = (item.app_id.as_deref())
        .filter(|_| item.sandboxed)
        .and_then(|a| state.desktop_id_of(a));
    let owner = Owner {
        pid: item.pid.filter(|_| !item.sandboxed),
        app,
    };
    (owner.pid.is_some() || owner.app.is_some()).then_some(owner)
}

/// The user clicked the icon of `owner`'s item (its `Activate`): look again after [`GRACE`].
pub(super) fn clicked(state: &mut State, owner: Owner) {
    let before = seen(state, &owner);
    let timer = state
        .handle
        .insert_source(Timer::from_duration(GRACE), |_, _, state| {
            due(state);
            TimeoutAction::Drop
        });
    let timer = match timer {
        Ok(t) => t,
        Err(e) => {
            log::warn!("tray: no restore timer: {}", e.error);
            return;
        }
    };
    let Some(tray) = state.tray.as_mut() else {
        state.handle.remove(timer);
        return;
    };
    let input = state.turns.mark();
    let old = tray.restore.replace(Pending {
        owner,
        before,
        input,
        asked: false,
        timer,
    });
    if let Some(old) = old {
        state.handle.remove(old.timer);
    }
}

/// A client asked to activate window `w`: if it is the clicked program's, that program answered.
pub(crate) fn asked(state: &mut State, w: WindowId) {
    let Some(owner) = (state.tray.as_ref())
        .and_then(|t| t.restore.as_ref())
        .map(|p| p.owner.clone())
    else {
        return;
    };
    let Some(win) = state.win(w) else {
        return;
    };
    if claims(state, &owner, win)
        && let Some(p) = state.tray.as_mut().and_then(|t| t.restore.as_mut())
    {
        p.asked = true;
    }
}

/// Drops a waiting click and its timer.
pub(super) fn cancel(state: &mut State) {
    if let Some(p) = state.tray.as_mut().and_then(|t| t.restore.take()) {
        state.handle.remove(p.timer);
    }
}

fn due(state: &mut State) {
    let Some(p) = state.tray.as_mut().and_then(|t| t.restore.take()) else {
        return;
    };
    if state.desktop_locked() || state.turns.mark() != p.input {
        return;
    }
    let after = seen(state, &p.owner);
    let restore = to_restore(&p.before, &after, p.asked);
    if let Some(w) = restore.filter(|&w| state.keyboard_prompt(w).is_none()) {
        log::info!(
            "tray click: pid {:?} showed no window; restoring {w:?}",
            p.owner.pid
        );
        state.bring_up(w);
    }
}

fn claims(state: &State, owner: &Owner, win: &crate::window::Window) -> bool {
    let app =
        || (state.desktop_id_of(&win.app_id())).filter(|id| crate::sandbox::sandboxed_as(win, id));
    match owner.pid {
        Some(_) => owner.claims(state.client_pid(win.id), None),
        None => owner.claims(None, app().as_ref()),
    }
}

fn seen(state: &State, owner: &Owner) -> Seen {
    let mut windows: Vec<Shown> = (state.windows.iter())
        .filter(|w| w.mapped && !w.override_redirect && claims(state, owner, w))
        .map(|w| Shown {
            id: w.id,
            minimized: w.minimized && !w.tab_hidden,
            minimized_seq: w.minimized_seq,
            listed: state.has_task_button(w) && state.on_current_desktop(w.id),
        })
        .collect();
    windows.sort_by_key(|s| s.id.raw());
    Seen {
        windows,
        focused: state.focused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(minimized: bool, minimized_seq: u64) -> Shown {
        Shown {
            id: WindowId::next(),
            minimized,
            minimized_seq,
            listed: true,
        }
    }

    fn seen(windows: &[Shown]) -> Seen {
        Seen {
            windows: windows.to_vec(),
            focused: None,
        }
    }

    #[test]
    fn a_click_the_program_leaves_unanswered_restores_its_minimized_window() {
        let w = shown(true, 3);
        let s = seen(&[w]);
        assert_eq!(to_restore(&s, &s, false), Some(w.id));
    }

    #[test]
    fn the_most_recently_minimized_window_comes_back() {
        let (old, new, open) = (shown(true, 3), shown(true, 9), shown(false, 12));
        let s = seen(&[old, new, open]);
        assert_eq!(to_restore(&s, &s, false), Some(new.id));
    }

    #[test]
    fn a_program_that_asked_to_activate_a_window_is_left_alone() {
        let s = seen(&[shown(true, 3)]);
        assert_eq!(to_restore(&s, &s, true), None);
    }

    #[test]
    fn a_program_that_restored_mapped_or_hid_a_window_is_left_alone() {
        let w = shown(true, 3);
        let before = seen(&[w]);
        let restored = seen(&[Shown {
            minimized: false,
            ..w
        }]);
        let mapped = seen(&[w, shown(false, 0)]);
        let hidden = seen(&[]);
        for after in [restored, mapped, hidden] {
            assert_eq!(to_restore(&before, &after, false), None, "{after:?}");
        }
    }

    #[test]
    fn focus_moving_in_the_grace_cancels_the_restore() {
        let (w, open) = (shown(true, 3), shown(false, 0));
        let before = seen(&[w, open]);
        for focused in [Some(open.id), Some(WindowId::next())] {
            let after = Seen {
                focused,
                ..before.clone()
            };
            assert_eq!(to_restore(&before, &after, false), None, "{focused:?}");
        }
    }

    #[test]
    fn nothing_comes_back_without_a_minimized_window_with_a_task_button() {
        let open = seen(&[shown(false, 0)]);
        assert_eq!(to_restore(&open, &open, false), None);
        let elsewhere = seen(&[Shown {
            listed: false,
            ..shown(true, 3)
        }]);
        assert_eq!(to_restore(&elsewhere, &elsewhere, false), None);
    }

    #[test]
    fn an_item_claims_only_its_own_process_or_sandboxed_app() {
        let app = DesktopId::from_file_name("test.chat.desktop");
        let other = DesktopId::from_file_name("test.other.desktop");
        let by_pid = Owner {
            pid: Some(10),
            app: None,
        };
        assert!(by_pid.claims(Some(10), None));
        assert!(!by_pid.claims(Some(11), None));
        assert!(!by_pid.claims(None, other.as_ref()));
        let by_app = Owner { pid: None, app };
        assert!(by_app.claims(Some(11), by_app.app.as_ref()));
        assert!(!by_app.claims(Some(11), other.as_ref()));
        assert!(!by_app.claims(Some(11), None));
    }

    mod clicks {
        use std::os::fd::AsRawFd;

        use crate::harness::{Harness, TestClient, Toplevel};
        use crate::tray::{TrayCommand, TrayEvent, TrayItem};

        use super::super::GRACE;

        const PID: i32 = i32::MAX - 2805;

        /// Another program's client and window, which stay while the test runs.
        type Busy = (TestClient, Toplevel);

        /// A program `PID` serving tray item "chat", its window minimized behind another
        /// program's, which holds the keyboard.
        fn minimized_behind() -> (Harness, TestClient, Toplevel, Busy) {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let app = h.connect_as(PID);
            minimized_behind_in(h, app)
        }

        fn minimized_behind_in(
            mut h: Harness,
            mut app: TestClient,
        ) -> (Harness, TestClient, Toplevel, Busy) {
            let chat = h.map_toplevel(&mut app, "test.chat", 300, 200);
            let mut other = h.connect_as(PID - 100);
            let busy = h.map_toplevel(&mut other, "test.busy", 300, 200);
            h.state.set_minimized(chat.id, true);
            h.state.focus_window(busy.id);
            (h, app, chat, (other, busy))
        }

        /// A primary click on tray `item`; the token it sends the item.
        fn click_on(h: &mut Harness, item: TrayItem) -> String {
            let (tx, wake, heard) = crate::tray::headless(&mut h.state);
            tx.send(TrayEvent::Added(item)).expect("send");
            // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
            let n = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
            assert_eq!(n, 8);
            h.dispatch();
            h.state.turns.input_to(None);
            let output = h.state.scene.outputs()[0].clone();
            let icon = crate::raster::Rect::default();
            let left = crate::input::BTN_LEFT;
            crate::tray::click_item(&mut h.state, output, "chat".into(), icon, (0, 0), left);
            std::iter::from_fn(|| heard.try_recv().ok())
                .find_map(|c| match c {
                    TrayCommand::Click { token, .. } => token,
                    _ => None,
                })
                .expect("the click sends a token")
        }

        fn item(pid: i32) -> TrayItem {
            TrayItem {
                id: "chat".into(),
                key: "chat".into(),
                pid: Some(pid),
                ..Default::default()
            }
        }

        /// A primary click on item "chat" served by `pid`.
        fn click(h: &mut Harness, pid: i32) -> String {
            click_on(h, item(pid))
        }

        /// The loop runs past the grace, its timer firing.
        fn wait_out(h: &mut Harness) {
            h.run_for(GRACE.as_millis() as u64 + 50);
        }

        fn minimized(h: &Harness, t: Toplevel) -> bool {
            h.state.win(t.id).expect("the window").minimized
        }

        #[test]
        fn a_click_its_program_leaves_unanswered_brings_its_window_up_focused_after_the_grace() {
            let (mut h, _app, chat, _busy) = minimized_behind();
            click(&mut h, PID);
            h.run_for(GRACE.as_millis() as u64 - 50);
            assert!(minimized(&h, chat), "not before the grace is over");
            h.run_for(100);
            assert!(!minimized(&h, chat));
            assert_eq!(h.state.focused, Some(chat.id));
        }

        #[test]
        fn a_click_never_brings_up_another_programs_window() {
            let (mut h, _app, chat, _busy) = minimized_behind();
            click(&mut h, PID - 1);
            let focused = h.state.focused;
            wait_out(&mut h);
            assert!(minimized(&h, chat));
            assert_eq!(h.state.focused, focused);
        }

        #[test]
        fn a_program_that_activates_its_window_itself_gets_nothing_more() {
            let (mut h, mut app, chat, _busy) = minimized_behind();
            let later = h.map_toplevel(&mut app, "test.chat", 300, 200);
            h.state.set_minimized(later.id, true);
            let token = click(&mut h, PID);
            app.activate(&token, chat);
            h.roundtrip(&mut app);
            assert!(!minimized(&h, chat), "its own activation restores it");
            wait_out(&mut h);
            assert!(minimized(&h, later), "no second window comes up");
            assert_eq!(h.state.focused, Some(chat.id));
        }

        #[test]
        fn an_activation_that_changes_nothing_still_answers_the_click() {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut app = h.connect_as(PID);
            let later = h.map_toplevel(&mut app, "test.chat", 300, 200);
            let main = h.map_toplevel(&mut app, "test.chat", 300, 200);
            h.state.set_minimized(later.id, true);
            h.state.focus_window(main.id);
            let token = click(&mut h, PID);
            assert_eq!(h.state.focused, Some(main.id));
            app.activate(&token, main);
            h.roundtrip(&mut app);
            wait_out(&mut h);
            assert!(minimized(&h, later));
            assert_eq!(h.state.focused, Some(main.id));
        }

        #[test]
        fn user_input_in_the_grace_cancels_the_restore() {
            let (mut h, _app, chat, _busy) = minimized_behind();
            click(&mut h, PID);
            h.state.input_to_reprise();
            wait_out(&mut h);
            assert!(minimized(&h, chat));
        }

        #[test]
        fn a_prompt_holding_the_keyboard_keeps_it() {
            let (mut h, _app, chat, (_other, busy)) = minimized_behind();
            h.state.win_mut(busy.id).expect("busy").prompt = true;
            click(&mut h, PID);
            assert_eq!(
                h.state.focused,
                Some(busy.id),
                "the prompt has the keyboard"
            );
            wait_out(&mut h);
            assert!(minimized(&h, chat));
            assert_eq!(h.state.focused, Some(busy.id));
        }

        #[test]
        fn a_sandboxed_item_brings_up_only_a_window_sandboxed_as_its_app() {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            h.state.app_index = vec![chat_entry()];
            let impostor = h.connect_as(PID);
            let (mut h, _app, impostor, (_other, busy)) = minimized_behind_in(h, impostor);
            let mut own = h.connect_in_flatpak("test.chat");
            let chat = h.map_toplevel(&mut own, "test.chat", 300, 200);
            h.state.set_minimized(chat.id, true);
            h.state.set_minimized(impostor.id, false);
            h.state.set_minimized(impostor.id, true);
            h.state.focus_window(busy.id);
            let item = TrayItem {
                id: "chat".into(),
                key: "chat".into(),
                app_id: Some("test.chat".into()),
                sandboxed: true,
                ..Default::default()
            };
            click_on(&mut h, item);
            wait_out(&mut h);
            assert!(minimized(&h, impostor), "the unsandboxed window stays down");
            assert!(!minimized(&h, chat), "the app's own window comes up");
        }

        fn chat_entry() -> reprisefs::apps::AppEntry {
            reprisefs::apps::AppEntry {
                plain_name: None,
                name: "Chat".into(),
                exec_line: String::new(),
                terminal: false,
                id: "test.chat.desktop".parse().unwrap(),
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
            }
        }
    }
}
