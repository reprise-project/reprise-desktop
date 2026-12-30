//! ext-foreign-toplevel-list, for portal backends and bars, and wlr-foreign-toplevel-management,
//! with state and output, for docks and task switchers. Adapted from niri's
//! `src/protocols/foreign_toplevel.rs` (GPL-3.0-or-later).

use std::collections::{BTreeSet, HashMap, HashSet};

use smithay::{
    output::Output,
    reexports::{
        wayland_protocols_wlr::foreign_toplevel::v1::server::{
            zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
            zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource,
            backend::{ClientId, ObjectId},
            protocol::wl_output::WlOutput,
        },
    },
    wayland::{
        foreign_toplevel_list::{
            ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
        },
        image_capture_source::ToplevelCaptureSourceState,
        {Dispatch2, GlobalDispatch2},
    },
};

use crate::{
    compositor::State, inputproto::proto::reprise_sandboxed_v1::RepriseSandboxedV1,
    window::WindowId,
};

pub struct Toplevels {
    list: ForeignToplevelListState,
    handles: HashMap<WindowId, ForeignToplevelHandle>,
    pub capture: ToplevelCaptureSourceState,
    wlr: Wlr,
    /// The Flatpak app id of each listed window whose client runs in a sandbox.
    sandboxed: HashMap<WindowId, String>,
    /// Listed windows not yet looked up for `sandboxed`.
    unresolved: HashSet<WindowId>,
    /// Portal objects told each change of `sandboxed_apps`.
    pub sandbox_watchers: Vec<RepriseSandboxedV1>,
    /// A window's title, app id, state, focus, place, desktop or owner, an output, a work area or
    /// the config may have changed: the turn's end refreshes the toplevel handles, what X11
    /// programs read and the bars' opaque state. Set by every scene redraw ask, and by each change
    /// that may ask none.
    pub dirty: bool,
    #[cfg(test)]
    refreshes: u32,
    /// Turn ends that found `dirty` set.
    #[cfg(test)]
    pub dirty_turns: u32,
}

impl Toplevels {
    pub fn new(dh: &DisplayHandle) -> Toplevels {
        Toplevels {
            list: ForeignToplevelListState::new_with_filter::<State>(
                dh,
                crate::sandbox::filter("ext_foreign_toplevel_list_v1"),
            ),
            handles: HashMap::new(),
            capture: ToplevelCaptureSourceState::new_with_filter::<State, _>(
                dh,
                crate::sandbox::filter("ext_foreign_toplevel_image_capture_source_manager_v1"),
            ),
            wlr: Wlr::new(dh),
            sandboxed: HashMap::new(),
            unresolved: HashSet::new(),
            sandbox_watchers: Vec::new(),
            dirty: true,
            #[cfg(test)]
            refreshes: 0,
            #[cfg(test)]
            dirty_turns: 0,
        }
    }

    /// None for a window not listed.
    pub fn identifier(&self, w: WindowId) -> Option<String> {
        self.handles.get(&w).map(|h| h.identifier())
    }

    pub fn window_of(&self, handle: &ForeignToplevelHandle) -> Option<WindowId> {
        self.handles.iter().find(|(_, h)| h.matches(handle)).map(|(w, _)| *w)
    }

    /// Of clients with a listed window.
    pub fn sandboxed_apps(&self) -> BTreeSet<String> {
        self.sandboxed.values().cloned().collect()
    }

    pub fn send_sandboxed(&self, watcher: &RepriseSandboxedV1) {
        for app in self.sandboxed_apps() {
            watcher.app(app);
        }
        watcher.done();
    }

    fn sandboxed_changed(&self, before: &BTreeSet<String>) {
        if *before != self.sandboxed_apps() {
            for w in &self.sandbox_watchers {
                self.send_sandboxed(w);
            }
        }
    }
}

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.toplevels.list
    }
}

impl State {
    /// An unmapped window, an X11 menu or a tooltip is not listed.
    pub fn sync_toplevel(&mut self, w: WindowId) {
        let Some(win) = self.win(w).filter(|w| w.mapped && !w.override_redirect) else {
            return;
        };
        let (title, app_id) = (win.title(), win.app_id());
        let t = &mut self.toplevels;
        t.dirty = true;
        match t.handles.get(&w) {
            Some(h) => {
                if h.title() != title || h.app_id() != app_id {
                    h.send_title(&title);
                    h.send_app_id(&app_id);
                    h.send_done();
                }
            }
            None => {
                let h = t.list.new_toplevel::<State>(title, app_id);
                t.handles.insert(w, h);
                t.unresolved.insert(w);
            }
        }
        self.resolve_sandboxed(w);
    }

    /// Only while a portal watches the list, as a lookup reads under `/proc/PID/root`.
    fn resolve_sandboxed(&mut self, w: WindowId) {
        if !self.toplevels.sandbox_watchers.is_empty() {
            self.look_up_sandboxed(w);
        }
    }

    fn look_up_sandboxed(&mut self, w: WindowId) {
        if !self.toplevels.unresolved.remove(&w) {
            return;
        }
        let app = self.win(w).map(|w| crate::sandbox::window_app(w, &self.xwayland.proc));
        let Some(Ok(Some(app))) = app else {
            return;
        };
        let t = &mut self.toplevels;
        let before = t.sandboxed_apps();
        t.sandboxed.insert(w, app);
        t.sandboxed_changed(&before);
    }

    /// First looks up the windows mapped while none watched.
    pub fn watch_sandboxed(&mut self, watcher: RepriseSandboxedV1) {
        let pending: Vec<WindowId> = self.toplevels.unresolved.iter().copied().collect();
        for w in pending {
            self.look_up_sandboxed(w);
        }
        self.toplevels.send_sandboxed(&watcher);
        self.toplevels.sandbox_watchers.push(watcher);
    }

    pub fn withdraw_toplevel(&mut self, w: WindowId) {
        crate::capture::window_gone(self, w);
        if let Some(h) = self.toplevels.handles.remove(&w) {
            self.toplevels.list.remove_toplevel(&h);
        }
        let t = &mut self.toplevels;
        t.unresolved.remove(&w);
        let before = t.sandboxed_apps();
        if t.sandboxed.remove(&w).is_some() {
            t.sandboxed_changed(&before);
        }
    }
}

struct Wlr {
    dh: DisplayHandle,
    managers: Vec<ZwlrForeignToplevelManagerV1>,
    windows: HashMap<WindowId, WlrWindow>,
}

/// What clients last heard about a window, and its handle in each manager.
struct WlrWindow {
    shown: Shown,
    handles: Vec<WlrHandle>,
}

struct WlrHandle {
    handle: ZwlrForeignToplevelHandleV1,
    manager: ObjectId,
    entered: Vec<WlOutput>,
    /// Its owner's handle in the same manager, as last sent.
    parent: Option<ZwlrForeignToplevelHandleV1>,
}

#[derive(Clone, PartialEq)]
struct Shown {
    title: String,
    app_id: String,
    states: Vec<u32>,
    output: Option<Output>,
}

impl Shown {
    fn states_bytes(&self) -> Vec<u8> {
        self.states.iter().flat_map(|s| s.to_ne_bytes()).collect()
    }
}

const WLR_VERSION: u32 = 3;

/// The manager global's filter: hidden from sandboxed clients.
pub struct WlrGlobal;

impl Wlr {
    fn new(dh: &DisplayHandle) -> Wlr {
        dh.create_global::<State, ZwlrForeignToplevelManagerV1, _>(WLR_VERSION, WlrGlobal);
        Wlr { dh: dh.clone(), managers: Vec::new(), windows: HashMap::new() }
    }

    /// Once every window has its handles, as an owner may be listed after its dialog.
    fn tell_parents(&mut self, owners: &[(WindowId, Option<WindowId>)]) {
        for &(w, owner) in owners {
            let of_owner: Vec<_> = (owner.and_then(|o| self.windows.get(&o)).into_iter())
                .flat_map(|o| &o.handles)
                .map(|h| (h.manager.clone(), h.handle.clone()))
                .collect();
            for h in self.windows.get_mut(&w).into_iter().flat_map(|d| &mut d.handles) {
                let parent = of_owner.iter().find(|(m, _)| *m == h.manager).map(|(_, p)| p);
                if h.parent.as_ref() != parent
                    && h.handle.version() >= zwlr_foreign_toplevel_handle_v1::EVT_PARENT_SINCE
                {
                    h.handle.parent(parent);
                    h.handle.done();
                    h.parent = parent.cloned();
                }
            }
        }
    }
}

fn wlr_states(maximized: bool, minimized: bool, activated: bool, fullscreen: bool) -> Vec<u32> {
    use zwlr_foreign_toplevel_handle_v1::State as S;
    [
        (maximized, S::Maximized),
        (minimized, S::Minimized),
        (activated, S::Activated),
        (fullscreen, S::Fullscreen),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, s)| s as u32)
    .collect()
}

impl WlrWindow {
    fn add_handle(
        &mut self,
        dh: &DisplayHandle,
        manager: &ZwlrForeignToplevelManagerV1,
        w: WindowId,
    ) {
        let Some(client) = manager.client() else {
            return;
        };
        let Ok(handle) = client.create_resource::<ZwlrForeignToplevelHandleV1, _, State>(
            dh,
            manager.version(),
            w,
        ) else {
            return;
        };
        manager.toplevel(&handle);
        handle.title(self.shown.title.clone());
        handle.app_id(self.shown.app_id.clone());
        handle.state(self.shown.states_bytes());
        let mut entered = Vec::new();
        enter_outputs(&handle, &client, self.shown.output.as_ref(), &mut entered);
        handle.done();
        self.handles.push(WlrHandle { handle, manager: manager.id(), entered, parent: None });
    }

    fn update(&mut self, now: Shown) {
        let old = std::mem::replace(&mut self.shown, now);
        let new = &self.shown;
        for WlrHandle { handle, entered, .. } in &mut self.handles {
            let mut changed = false;
            if old.title != new.title {
                handle.title(new.title.clone());
                changed = true;
            }
            if old.app_id != new.app_id {
                handle.app_id(new.app_id.clone());
                changed = true;
            }
            if old.states != new.states {
                handle.state(new.states_bytes());
                changed = true;
            }
            entered.retain(|o| o.is_alive());
            if old.output != new.output {
                for o in entered.drain(..) {
                    handle.output_leave(&o);
                }
                changed = true;
            }
            // A client may bind the output after the handle was made.
            if let Some(client) = handle.client() {
                changed |= enter_outputs(handle, &client, new.output.as_ref(), entered);
            }
            if changed {
                handle.done();
            }
        }
    }
}

/// For `client`'s `output` bindings not in `entered` yet; whether any was sent.
fn enter_outputs(
    handle: &ZwlrForeignToplevelHandleV1,
    client: &Client,
    output: Option<&Output>,
    entered: &mut Vec<WlOutput>,
) -> bool {
    let Some(output) = output else {
        return false;
    };
    let mut sent = false;
    for o in output.client_outputs(client) {
        if !entered.contains(&o) {
            handle.output_enter(&o);
            entered.push(o);
            sent = true;
        }
    }
    sent
}

impl State {
    /// The focused window goes last, so a client sees the old one deactivated first.
    pub fn refresh_toplevels(&mut self) {
        let dirty = std::mem::take(&mut self.toplevels.dirty);
        let wlr = &mut self.toplevels.wlr;
        // Nobody hears of a window now; a manager bound later has each announced anew.
        if wlr.managers.is_empty() && wlr.windows.values().all(|d| d.handles.is_empty()) {
            wlr.windows.clear();
            return;
        }
        if !dirty {
            return;
        }
        #[cfg(test)]
        {
            self.toplevels.refreshes += 1;
        }
        let mut now: Vec<(WindowId, Shown)> = self
            .windows
            .iter()
            .filter(|w| w.mapped && !w.override_redirect)
            .map(|w| {
                let r = w.frame_rect();
                let output =
                    self.output_at((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64);
                let shown = Shown {
                    title: w.title(),
                    app_id: w.app_id(),
                    states: wlr_states(
                        w.maximized,
                        w.hidden(),
                        self.focused == Some(w.id),
                        w.fullscreen,
                    ),
                    output,
                };
                (w.id, shown)
            })
            .collect();
        now.sort_by_key(|(w, _)| self.focused == Some(*w));
        let owners: Vec<_> = (now.iter()).map(|&(w, _)| (w, self.owner(w))).collect();
        let wlr = &mut self.toplevels.wlr;
        wlr.windows.retain(|w, data| {
            let keep = now.iter().any(|(n, _)| n == w);
            if !keep {
                for h in &data.handles {
                    h.handle.closed();
                }
            }
            keep
        });
        for (w, shown) in now {
            match wlr.windows.get_mut(&w) {
                Some(data) if data.shown == shown => {}
                Some(data) => data.update(shown),
                None => {
                    let mut data = WlrWindow { shown, handles: Vec::new() };
                    for m in &wlr.managers {
                        data.add_handle(&wlr.dh, m, w);
                    }
                    wlr.windows.insert(w, data);
                }
            }
        }
        wlr.tell_parents(&owners);
    }

    pub(crate) fn wlr_toplevel_request(
        &mut self,
        client: &ClientId,
        w: WindowId,
        request: zwlr_foreign_toplevel_handle_v1::Request,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Request as R;
        if self.win(w).is_none_or(|x| !x.mapped) {
            return;
        }
        match request {
            R::SetMaximized => self.set_maximized(w, true),
            R::UnsetMaximized => self.set_maximized(w, false),
            R::SetMinimized => self.set_minimized(w, true),
            R::UnsetMinimized if self.win(w).is_some_and(|x| !x.hidden()) => {}
            R::SetFullscreen { output } if self.tabs.ask_fullscreen(w, true) => {
                let output = output.as_ref().and_then(Output::from_resource);
                self.set_fullscreen_on(w, true, output);
            }
            R::UnsetFullscreen if self.tabs.ask_fullscreen(w, false) => {
                self.set_fullscreen(w, false);
            }
            R::SetFullscreen { .. } | R::UnsetFullscreen => {}
            R::Activate { .. } | R::UnsetMinimized => {
                match self.turns.just_used(client, std::time::Instant::now()) {
                    true => self.activate_listed(w),
                    false => self.activate_unasked(w),
                }
            }
            R::Close => {
                self.turns.acted_outside();
                self.close_from_outside(&[w]);
            }
            _ => {}
        }
    }

    /// From a taskbar client or Task Manager, which see a hidden tab as minimized.
    pub(crate) fn activate_listed(&mut self, w: WindowId) {
        self.pick_window(w);
        self.redraw_taskbars();
    }
}

impl GlobalDispatch2<ZwlrForeignToplevelManagerV1, State> for WlrGlobal {
    fn bind(
        &self,
        state: &mut State,
        dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrForeignToplevelManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let manager = data_init.init(resource, WlrGlobal);
        state.toplevels.dirty = true;
        let wlr = &mut state.toplevels.wlr;
        for (w, data) in &mut wlr.windows {
            data.add_handle(dh, &manager, *w);
        }
        wlr.managers.push(manager);
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "zwlr_foreign_toplevel_manager_v1")
    }
}

impl Dispatch2<ZwlrForeignToplevelManagerV1, State> for WlrGlobal {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZwlrForeignToplevelManagerV1,
        request: zwlr_foreign_toplevel_manager_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Request::Stop = request {
            resource.finished();
            state.toplevels.wlr.managers.retain(|m| m != resource);
        }
    }

    fn destroyed(
        &self,
        state: &mut State,
        _client: ClientId,
        resource: &ZwlrForeignToplevelManagerV1,
    ) {
        state.toplevels.wlr.managers.retain(|m| m != resource);
    }
}

impl Dispatch2<ZwlrForeignToplevelHandleV1, State> for WindowId {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &ZwlrForeignToplevelHandleV1,
        request: zwlr_foreign_toplevel_handle_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        state.wlr_toplevel_request(&client.id(), *self, request);
    }

    fn destroyed(
        &self,
        state: &mut State,
        _client: ClientId,
        resource: &ZwlrForeignToplevelHandleV1,
    ) {
        if let Some(data) = state.toplevels.wlr.windows.get_mut(self) {
            data.handles.retain(|h| h.handle != *resource);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zwlr_foreign_toplevel_handle_v1::State as S;

    #[test]
    fn states_list_the_set_flags_in_protocol_order() {
        assert_eq!(wlr_states(false, false, false, false), Vec::<u32>::new());
        assert_eq!(
            wlr_states(true, false, true, false),
            vec![S::Maximized as u32, S::Activated as u32]
        );
        assert_eq!(
            wlr_states(false, true, false, true),
            vec![S::Minimized as u32, S::Fullscreen as u32]
        );
    }

    #[test]
    fn idle_turns_with_a_manager_bound_do_no_refresh_work() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let (mut c, t) = h.client("app", 200, 100);
        let _manager = c.watch_toplevels();
        h.roundtrip(&mut c);
        assert!(
            h.state.toplevels.wlr.windows.contains_key(&t.id),
            "the bound manager hears of the window"
        );
        h.state.toplevels.refreshes = 0;
        for _ in 0..10 {
            h.dispatch();
        }
        assert_eq!(h.state.toplevels.refreshes, 0);
        h.state.set_maximized(t.id, true);
        h.dispatch();
        assert_eq!(h.state.toplevels.refreshes, 1);
        assert_eq!(
            h.state.toplevels.wlr.windows[&t.id].shown.states,
            vec![S::Maximized as u32, S::Activated as u32]
        );
    }

    #[test]
    fn an_x11_title_and_class_that_count_their_nul_in_are_listed_without_it() {
        use x11rb::{
            protocol::xproto::{AtomEnum, PropMode},
            wrapper::ConnectionExt as _,
        };
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let x = h.connect_x11();
        let w = h.map_x11(&x, "app", 200, 100);
        let id = h.x11_id(w);
        let names: [(_, &[u8]); 2] =
            [(AtomEnum::WM_CLASS, b"app\0test.app\0\0"), (AtomEnum::WM_NAME, b"Title\0")];
        for (name, text) in names {
            (x.conn().change_property8(PropMode::REPLACE, id, name, AtomEnum::STRING, text))
                .expect("a property");
        }
        x11rb::connection::Connection::flush(x.conn()).expect("X flush");
        let title = |s: &State| s.win(w).map(|w| w.title());
        h.until("the title comes", |s| title(s).is_some_and(|t| t.starts_with("Title")));
        let mut dock = h.connect();
        let _manager = dock.watch_toplevels();
        h.roundtrip(&mut dock);
        dock.listed("test.app");
        assert_eq!(title(&h.state).as_deref(), Some("Title"));
    }

    #[test]
    fn once_the_last_manager_goes_a_change_refreshes_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let (_c, t) = h.client("app", 200, 100);
        let mut dock = h.connect();
        let _manager = dock.watch_toplevels();
        h.roundtrip(&mut dock);
        assert!(h.state.toplevels.wlr.windows.contains_key(&t.id));
        dock.hang_up();
        h.dispatch();
        h.state.set_maximized(t.id, true);
        h.dispatch();
        assert!(h.state.toplevels.wlr.windows.is_empty());
        h.state.toplevels.refreshes = 0;
        h.state.set_maximized(t.id, false);
        h.dispatch();
        assert_eq!(h.state.toplevels.refreshes, 0);
        let mut again = h.connect();
        let _manager = again.watch_toplevels();
        h.roundtrip(&mut again);
        assert!(
            h.state.toplevels.wlr.windows.contains_key(&t.id),
            "a manager bound later hears of the window"
        );
    }

    #[test]
    fn a_dock_hears_which_window_a_dialog_belongs_to() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let (mut c, owner) = h.client("owner", 300, 200);
        let dialog = h.map_dialog(&mut c, "dialog", Some(owner), "", (200, 100));
        let mut dock = h.connect();
        let _managers = [dock.watch_toplevels(), dock.watch_toplevels()];
        h.roundtrip(&mut dock);
        let own = |i: usize| Some((i, "owner".to_string()));
        assert_eq!(dock.listed_parents("dialog"), [own(0), own(1)], "each in its own manager");
        assert_eq!(dock.listed_parents("owner"), [None, None]);
        c.side.shells[dialog.shell].toplevel.set_parent(None);
        h.roundtrip(&mut c);
        h.roundtrip(&mut dock);
        assert_eq!(dock.listed_parents("dialog"), [None, None]);
    }

    #[test]
    fn a_sandboxed_app_is_listed_while_it_has_a_window() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut steam = h.connect_in_flatpak("com.valvesoftware.Steam");
        let mut idle = h.connect_in_flatpak("org.example.Sync");
        let mut host = h.connect();
        let t = h.map_toplevel(&mut steam, "steam", 200, 100);
        h.map_toplevel(&mut host, "foot", 200, 100);
        h.roundtrip(&mut idle);
        assert!(
            h.state.toplevels.sandboxed_apps().is_empty(),
            "nothing is looked up while no portal watches"
        );
        let mut portal = h.connect_portal();
        let _watcher = portal.watch_sandboxed();
        h.roundtrip(&mut portal);
        assert_eq!(
            h.state.toplevels.sandboxed_apps(),
            BTreeSet::from(["com.valvesoftware.Steam".to_string()])
        );
        assert_eq!(
            portal.side.sandboxed,
            vec![Some("com.valvesoftware.Steam".into()), None],
            "the first list holds the windows mapped before the watch"
        );
        steam.destroy(t);
        h.roundtrip(&mut steam);
        assert!(h.state.toplevels.sandboxed_apps().is_empty());
    }

    #[test]
    fn the_portal_hears_a_sandboxed_app_come_and_go_with_its_window() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut portal = h.connect_portal();
        let watcher = portal.watch_sandboxed();
        h.roundtrip(&mut portal);
        assert_eq!(portal.side.sandboxed, vec![None], "an empty set first");
        let mut app = h.connect_in_flatpak("org.example.App");
        let t = h.map_toplevel(&mut app, "app", 200, 100);
        h.roundtrip(&mut portal);
        app.destroy(t);
        h.roundtrip(&mut app);
        h.roundtrip(&mut portal);
        assert_eq!(
            portal.side.sandboxed,
            vec![None, Some("org.example.App".into()), None, None],
            "the app with its window, then an empty set once it is gone"
        );
        watcher.destroy();
        h.roundtrip(&mut portal);
        assert!(h.state.toplevels.sandbox_watchers.is_empty());
    }

    #[test]
    fn an_activate_request_asks_only_the_outputs_it_changes() {
        use crate::backend::take_scene_outputs;
        use zwlr_foreign_toplevel_handle_v1::Request as R;
        let config =
            crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").expect("config");
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let (mut c, a) = h.client("app", 300, 200);
        let b = h.map_toplevel(&mut c, "app", 300, 200);
        h.state.move_to(a.id, 50, 50);
        h.state.move_to(b.id, 500, 50);
        h.state.focus_window(b.id);
        h.run_for(600);
        h.state.finish_window_anims();
        let client = (h.state.win(a.id).and_then(|x| x.wl_surface().client())).expect("client");
        let seat = h.state.seat.client_seats(&client).pop().expect("the client's seat");
        let activate = |h: &mut crate::harness::Harness, w: WindowId| {
            take_scene_outputs();
            let seat = seat.clone();
            h.state.wlr_toplevel_request(&client.id(), w, R::Activate { seat });
            assert_eq!(h.state.focused, Some(w));
            take_scene_outputs()
        };
        assert_eq!(activate(&mut h, a.id), ["TEST-1"], "a and b lie on TEST-1");
        h.state.move_to(b.id, 1200, 50);
        h.run_for(600);
        assert_eq!(
            activate(&mut h, b.id),
            ["TEST-1", "TEST-2"],
            "a goes inactive on TEST-1, b comes up on TEST-2"
        );
    }

    #[test]
    fn a_taskbars_close_asks_the_windows_program_to_close() {
        let mut h = crate::harness::Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "app", 200, 100);
        let mut dock = h.connect();
        let _manager = dock.watch_toplevels();
        h.roundtrip(&mut dock);
        dock.listed("app").close();
        h.roundtrip(&mut dock);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [t.shell]);
    }
}
