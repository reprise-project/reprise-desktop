use std::time::Duration;

use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use smithay::output::Output;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;

use smithay::utils::Rectangle;

use crate::theme::Metrics;
use reprisekit::classic::frame::{Chrome, FrameGeometry};

use crate::compositor::State;
use crate::window::{Kind, Window, WindowId, area_client, first_configure_size, x11_geometry};
use crate::windowrules::{Remembered, Want, WindowRule, WindowState, has_open_here, put_open_here};
use crate::winmenu::OpenHereState;

pub struct Wm {
    pub kept: crate::keptframes::KeptFrames,
    pub snap: crate::snapview::Snapping,
    pub shake: crate::shakeview::Shaking,
    pub file_dialog: crate::filedlggeom::Kept,
    /// Armed while `kept` has changes not yet queued for its file.
    save: Option<RegistrationToken>,
    /// A forget asked for while `kept` was unread, done once it lands ([`State::take_kept`]).
    forget_owed: bool,
}

/// How long changes to the kept frames gather before they are written.
const SAVE_DELAY: Duration = Duration::from_secs(3);

impl Wm {
    pub fn new(kept: crate::keptframes::KeptFrames, file_dialog: crate::filedlggeom::Kept) -> Wm {
        Wm {
            kept,
            snap: Default::default(),
            shake: Default::default(),
            file_dialog,
            save: None,
            forget_owed: false,
        }
    }
}

/// What placing a window reads of it: from a live window, or from an X11 window before it maps.
pub(crate) struct Subject {
    pub app: String,
    /// What its frame is kept under: [`Window::kept_key`].
    pub key: String,
    pub title: String,
    /// See [`Window::placeable`].
    pub placeable: bool,
    pub fixed: bool,
    /// Its chrome out of full screen: what its frame adds to a kept client size.
    pub chrome: Chrome,
    /// The client's, not the frame's; known before placing only for an X11 window.
    pub size: Option<(i32, i32)>,
    /// An X11 window that drops its frame and gives its own position, as a splash screen does:
    /// [`crate::xwayland::own_place`].
    pub own_place: bool,
    /// The size an X11 window's program gave as the user's: [`State::x11_user_size`].
    pub user_size: Option<(i32, i32)>,
    /// See [`Window::client_shadow`]: a placement names the frame it shows.
    pub shadow: crate::raster::Insets,
}

/// To the client's width and height, when not maximized.
pub(crate) fn frame_added(m: &Metrics, chrome: Chrome) -> (i32, i32) {
    FrameGeometry::layout(m, 0, 0, false, chrome).total
}

impl Window {
    /// Whether the window rules and the app's remembered frame place it. Dialogs keep their own
    /// placement (file dialogs their app's, `filedlggeom`).
    pub fn placeable(&self) -> bool {
        !self.places_itself() && !self.app().is_empty()
    }

    /// A dialog or an X11 menu or tooltip: rules never place it.
    fn places_itself(&self) -> bool {
        self.override_redirect || self.is_owned() || self.is_modal() || self.file_dialog
    }

    /// The last app id seen once the client is gone: a disconnecting client can
    /// take its surface's state with it before the window is torn down.
    pub fn app(&self) -> String {
        let live = self.app_id();
        if live.is_empty() {
            self.app_seen.clone()
        } else {
            live
        }
    }

    /// What the window's remembered frame is kept under: its app id, or `app#tag` for a window
    /// with a [`place_tag`](Window::place_tag), so each such window of the app keeps its own.
    pub fn kept_key(&self) -> String {
        match &self.place_tag {
            Some(t) => format!("{}#{t}", self.app()),
            None => self.app(),
        }
    }

    pub fn apply_rule(&mut self, want: &Want, desktops: usize) {
        if let Some(d) = want.desktop {
            match rule_desktop(d, desktops) {
                Some(d) => self.desktop = d,
                None => log::warn!(
                    "window rule for {:?}: desktop {} is past the last of {desktops}",
                    self.app(),
                    d + 1
                ),
            }
        }
        if let Some(v) = want.sticky {
            self.sticky = v;
        }
        if let Some(v) = want.always_on_top {
            self.on_top = v;
        }
    }
}

fn rule_desktop(desktop: usize, desktops: usize) -> Option<usize> {
    (desktop < desktops).then_some(desktop)
}

impl State {
    pub fn newest_of_app(&self, app_id: &str, except: Option<WindowId>) -> Option<WindowId> {
        self.windows
            .iter()
            .rev()
            .filter(|w| w.mapped && Some(w.id) != except && w.placeable())
            .find(|w| w.app() == app_id)
            .map(|w| w.id)
    }

    /// The newest mapped window under [`Window::kept_key`] `key`.
    fn newest_kept(&self, key: &str, except: Option<WindowId>) -> Option<WindowId> {
        self.windows
            .iter()
            .rev()
            .filter(|w| w.mapped && Some(w.id) != except && w.placeable())
            .find(|w| w.kept_key() == key)
            .map(|w| w.id)
    }

    pub(crate) fn plan_window(&self, w: WindowId) -> Option<Want> {
        self.plan_window_as(w, None)
    }

    /// `restored` is the caller's answer from [`crate::session::restored_app`].
    pub(crate) fn plan_window_as(&self, w: WindowId, restored: Option<&str>) -> Option<Want> {
        let win = self.win(w)?;
        let subject = Subject {
            app: win.app(),
            key: win.kept_key(),
            title: win.title(),
            placeable: win.placeable(),
            fixed: !win.is_resizable(),
            chrome: win.normal_chrome(),
            size: win
                .x11()
                .map(|x| (x.geometry().size.w, x.geometry().size.h)),
            own_place: win.x11().is_some_and(crate::xwayland::own_place),
            user_size: win.x11().and_then(|x| self.x11_user_size(x)),
            shadow: win.client_shadow,
        };
        self.plan_for(&subject, Some(w), restored)
    }

    /// What the rules, the app's remembered frame and a restoring session give `s`; `w` is its
    /// window once it has one. `restored` as in [`State::plan_window_as`].
    pub(crate) fn plan_for(
        &self,
        s: &Subject,
        w: Option<WindowId>,
        restored: Option<&str>,
    ) -> Option<Want> {
        if !s.placeable {
            return None;
        }
        let (app_id, title, fixed) = (&s.app, &s.title, s.fixed);
        let now = std::time::Instant::now();
        let first = self.newest_kept(&s.key, w).is_none();
        let mut base = Want::default();
        let framed = self.config.remember_windows
            && !crate::keptframes::is_placeholder(app_id, title, s.size)
            && !s.own_place;
        if framed
            && !fixed
            && let Some(m) = self.wm.kept.get(&self.output_set(), &s.key)
        {
            let m = &Remembered {
                picked: m.picked || s.user_size.is_some_and(|a| m.asked != Some(a)),
                ..m.with_frame(frame_added(&self.config.theme.metrics, s.chrome))
            };
            base = match self.kept_on_screen(m) {
                Some(m) => m.want(first, self.config.accessibility.text_size),
                None => Want {
                    position: None,
                    output: None,
                    ..m.want(first, self.config.accessibility.text_size)
                },
            };
            // Started from a screen, it opens on that one at its kept place, inside the work area.
            if base.output.is_some()
                && let Some(o) = w.and_then(|w| self.launched_output(w))
            {
                base.output = Some(o.name());
            }
        }
        let reopen = w
            .and_then(|w| self.win(w))
            .and_then(|x| x.reopen.as_deref());
        let app = restored.unwrap_or_else(|| crate::session::restored_app(self, w, app_id, now));
        let mark = self.session.mark(title);
        let shown = self.restore_shown(w, reopen, app, mark, now);
        let restored = (self.session.restoring).place(app, &shown, first, now);
        if !fixed
            && framed
            && let Some(p) = restored
            && let Some(f) = p.frame
        {
            base = self.regroup_want(f);
            // A window matched by order alone keeps its client's own maximize.
            if !p.sure && !f.maximized {
                base.state = None;
            }
        }
        if !fixed && let Some(f) = self.session.regrouping.frame(app, mark, now) {
            base = self.regroup_want(f);
        }
        if let Some(p) = restored
            && p.desktop < self.desktops.count
        {
            base.desktop = Some(p.desktop);
        }
        if let Some((d, monitor)) = (self.session.resnapping).place(app, mark, now) {
            if d < self.desktops.count {
                base.desktop = Some(d);
            }
            if let Some(out) = self.output_of_monitor(monitor) {
                base.output = Some(out.name());
            }
        }
        if let Some(d) = self.session.regrouping.desktop(app, mark, now)
            && d < self.desktops.count
        {
            base.desktop = Some(d);
        }
        let mut want = crate::windowrules::want(&self.config.window_rules, app_id, title, base);
        if fixed {
            want.size = None;
        }
        (want != Want::default()).then(|| want.around_shadow(s.shadow))
    }

    /// Kept frame `m` relative to the output its title bar lands on; None when its monitor is
    /// gone or its title bar is on no output.
    fn kept_on_screen(&self, m: &Remembered) -> Option<Remembered> {
        let monitors = self.monitors();
        let boxes: Vec<(crate::raster::Rect, Output)> = (monitors.iter())
            .map(|(o, _)| (self.layout_box(Some(o)), o.clone()))
            .collect();
        let i = monitors.iter().position(|(_, id)| *id == m.output)?;
        let (x, y) = (boxes[i].0.x + m.x, boxes[i].0.y + m.y);
        let metrics = &self.config.theme.metrics;
        let bar =
            crate::raster::Rect::new(x, y, m.width, metrics.caption_height + metrics.frame_width);
        let (on, out) = crate::window::landing(bar, &boxes)?;
        let output = (monitors.into_iter()).find_map(|(o, id)| (o == *out).then_some(id))?;
        Some(Remembered {
            output,
            x: x - on.x,
            y: y - on.y,
            ..m.clone()
        })
    }

    /// What window `w` of `app_id` naming `reopen`, with title mark `mark`, shows a restoring
    /// session at `now`, to match it to a saved window.
    pub(crate) fn restore_shown<'a>(
        &self,
        w: Option<WindowId>,
        reopen: Option<&'a str>,
        app_id: &str,
        mark: crate::session::TitleMark,
        now: std::time::Instant,
    ) -> crate::session::Shown<'a> {
        crate::session::Shown {
            reopen,
            mark,
            tabbed: self.session.regrouping.slotted(app_id, mark, now),
            snapped: self.session.resnapping.place(app_id, mark, now).is_some(),
            maximized: w
                .and_then(|w| self.win(w))
                .is_some_and(|x| x.asked_maximized),
        }
    }

    /// A restored window's or tab group's frame `f` as a placement: on its output, or
    /// fitted to the primary one when that output is gone. A normal frame
    /// says so, so a state the first configure planned is not kept.
    fn regroup_want(&self, f: &Remembered) -> Want {
        let mut want = f.want(true, self.config.accessibility.text_size);
        if self.output_of_monitor(&f.output).is_none() {
            want.output = self.first_output().map(|o| o.name());
        }
        if !f.maximized {
            want.state = Some(WindowState::Normal);
        }
        want
    }

    /// Mapped window `w` to frame `f` of a restored window, as it would open there.
    pub(crate) fn move_to_frame(&mut self, w: WindowId, f: &Remembered) {
        let Some(win) = self.win(w).filter(|x| !x.fullscreen && !x.minimized) else {
            return;
        };
        let want = self.regroup_want(f).around_shadow(win.client_shadow);
        let Some(crate::windowrules::Position::At(x, y)) = want.position else {
            return;
        };
        let out = self.placement_output(Some(&want));
        if win.maximized {
            self.set_maximized(w, false);
        }
        let Some(win) = self.win(w) else {
            return;
        };
        let (b, area) = (
            self.layout_box(out.as_ref()),
            self.usable_area(out.as_ref()),
        );
        let now = win.normal_frame();
        let size = want.size.unwrap_or((now.width, now.height));
        let at = crate::window::keep_inside((b.x + x, b.y + y), size, area);
        let m = &self.config.theme.metrics;
        let (cw, ch) = FrameGeometry::client_size_for_total(m, size.0, size.1, false, win.chrome());
        self.move_for_ask(w, at, size);
        self.request_size(w, cw, ch);
        if f.maximized {
            self.set_maximized(w, true);
        }
    }

    /// The output window `w` opens on: its owner's, else the one `want` names, else that of its
    /// launch ([`State::launched_output`]), else [`State::input_output`].
    pub(crate) fn opening_output(&self, w: WindowId, want: Option<&Want>) -> Option<Output> {
        (self.owner(w).and_then(|p| self.fit_output(p)))
            .or_else(|| self.placement_output_after(want, || self.launched_output(w)))
    }

    /// The live screen window `w` was started from: that of the launch its process came from
    /// ([`crate::mapfocus::launch_output`]), else of a start of its program, which the program may
    /// have handed to its running copy ([`crate::mapfocus::app_start_output`]).
    fn launched_output(&self, w: WindowId) -> Option<Output> {
        let by_process = || {
            let (lineage, session) = crate::mapfocus::lineage(self.client_pid(w)?);
            let startup = self.win(w)?.x11_startup.as_deref();
            crate::mapfocus::launch_output(&lineage, session, startup)
        };
        let by_app = || {
            let app = self.desktop_id_of(&self.win(w)?.app_id())?;
            crate::mapfocus::app_start_output(&app)
        };
        self.live_output_named(&by_process().or_else(by_app)?)
    }

    /// The output of the taskbar with the keyboard, else of the window a window bind acts on
    /// ([`State::bind_window`]), else of the dialog with the keyboard, else the pointer's.
    pub(crate) fn keys_output(&self) -> Option<Output> {
        let live = |o| self.live_output(o);
        let bar = || (self.bar_shared.keys).and_then(|k| self.bar(k.bar).map(|b| b.output.clone()));
        let dialog = || {
            (self.dialogs.views.last())
                .filter(|_| self.dialog_has_keyboard())
                .map(|v| v.output.clone())
        };
        (bar().and_then(live))
            .or_else(|| self.bind_window().and_then(|w| self.fit_output(w)))
            .or_else(|| dialog().and_then(live))
            .or_else(|| self.pointer_output())
    }

    /// The output of the open menu or Start panel, which keys go to ahead of the window.
    pub(crate) fn menu_output(&self) -> Option<Output> {
        (self.menus.first().map(|m| m.output.clone()))
            .or_else(|| crate::startpanelview::open_on(self))
    }

    /// The output what the last input opens shows on: after a key, that of the menu or Start
    /// panel it was typed into, even one it closed, else [`State::keys_output`]; after a click,
    /// the pointer's.
    pub(crate) fn input_output(&self) -> Option<Output> {
        let live = |o| self.live_output(o);
        match self.key_input.last_key_input {
            true => {
                (self.key_input.menu_output.clone().and_then(live)).or_else(|| self.keys_output())
            }
            false => self.pointer_output(),
        }
    }

    /// `o` while it is in the scene with a non-empty box.
    fn live_output(&self, o: Output) -> Option<Output> {
        let laid_out = self.layout_box(Some(&o)).width > 0;
        (laid_out && self.scene.outputs().contains(&o)).then_some(o)
    }

    fn pointer_output(&self) -> Option<Output> {
        let p = self.pointer_location();
        self.output_at(p.x, p.y)
    }

    fn live_output_named(&self, name: &str) -> Option<Output> {
        (self.scene.outputs().iter())
            .find(|o| o.name() == name && self.layout_box(Some(o)).width > 0)
            .cloned()
    }

    /// The output `want` names, by connector or monitor id, else [`State::input_output`]. In
    /// lock mode only a Remote output, else the remote primary.
    pub fn placement_output(&self, want: Option<&Want>) -> Option<Output> {
        self.placement_output_after(want, || None)
    }

    /// Asks `launched` ahead of [`State::input_output`].
    fn placement_output_after(
        &self,
        want: Option<&Want>,
        launched: impl FnOnce() -> Option<Output>,
    ) -> Option<Output> {
        let named = want.and_then(|w| w.output.as_deref()).and_then(|name| {
            self.live_output_named(name)
                .or_else(|| self.output_of_monitor(&name.into()))
        });
        let p = self.pointer_location();
        let found = named.or_else(launched).or_else(|| self.input_output());
        if !crate::console::remote_side(self) {
            return found;
        }
        let pointed = self.output_at(p.x, p.y);
        (found.into_iter().chain(pointed))
            .find(crate::virtualout::is_remote)
            .or_else(|| self.first_output())
    }

    /// Runs before an xdg toplevel's initial configure, and again while unmapped
    /// when its title, app id or decoration changes; for an X11 window when
    /// Xwayland ties its surface, where only the size goes out now.
    pub fn configure_initial(&mut self, w: WindowId) {
        self.note_app_id(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let old = win.placement.take();
        if let Some(old) = old
            && let Some(t) = win.xdg()
        {
            t.with_pending_state(|s| {
                match old.state {
                    Some(WindowState::Fullscreen) => {
                        s.states.unset(xdg_toplevel::State::Fullscreen)
                    }
                    Some(WindowState::Maximized) => s.states.unset(xdg_toplevel::State::Maximized),
                    _ => false,
                };
                s.size = None;
            });
        }
        let want = self.plan_window(w);
        let asked = (self.win(w).and_then(Window::xdg)).and_then(|t| {
            t.with_pending_state(|s| {
                if s.states.contains(xdg_toplevel::State::Fullscreen) {
                    Some(WindowState::Fullscreen)
                } else if s.states.contains(xdg_toplevel::State::Maximized) {
                    Some(WindowState::Maximized)
                } else {
                    None
                }
            })
        });
        let named = (asked == Some(WindowState::Fullscreen))
            .then(|| self.asked_fullscreen_output(w))
            .flatten()
            .filter(|o| self.fullscreen_target(o));
        let out = named.or_else(|| self.opening_output(w, want.as_ref()));
        let planned = with_asked(want.clone(), asked);
        let maximized = planned
            .as_ref()
            .is_some_and(|p| p.state == Some(WindowState::Maximized));
        let area = self.usable_area(out.as_ref());
        // Maximized, the client draws no shadow.
        let area = match self.win(w) {
            Some(x) if !(maximized && x.can_maximize()) => x.with_shadow(area),
            _ => area,
        };
        let chrome = (self.win(w)).map(|x| x.opening_chrome(maximized && x.can_maximize()));
        let metrics = &self.config.theme.metrics;
        let most = chrome.map(|c| area_client(metrics, area, c));
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.placement = want;
        if let (Some(t), Some(most)) = (win.xdg(), most)
            && area.width > 0
        {
            t.with_pending_state(|s| s.bounds = Some(most.into()));
        }
        let Some(want) = planned else {
            if let Some((cw, ch)) = self.file_dialog_size(w)
                && let Some(t) = self.win(w).and_then(Window::xdg)
            {
                t.with_pending_state(|s| s.size = Some((cw.max(1), ch.max(1)).into()));
            }
            self.send_configure(w);
            return;
        };
        let screen = self.layout_box(out.as_ref());
        let (Some(win), Some(chrome)) = (self.win(w), chrome) else {
            return;
        };
        let limits = win.size_limits();
        let maximizable = win.can_maximize();
        let size = first_configure_size(
            &self.config.theme.metrics,
            &want,
            limits,
            screen,
            area,
            chrome,
        );
        match &win.kind {
            Kind::Xdg(t) => t.with_pending_state(|s| {
                match want.state {
                    Some(WindowState::Fullscreen) => {
                        s.states.set(xdg_toplevel::State::Fullscreen);
                    }
                    Some(WindowState::Maximized) if maximizable => {
                        s.states.set(xdg_toplevel::State::Maximized);
                    }
                    // Refused, as `set_maximized` refuses it once mapped: no Maximize button.
                    Some(WindowState::Maximized) => {
                        s.states.unset(xdg_toplevel::State::Maximized);
                    }
                    _ => {}
                }
                if let Some((cw, ch)) = size {
                    s.size = Some((cw.max(1), ch.max(1)).into());
                }
            }),
            Kind::X11(x) => {
                if let Some((cw, ch)) = size {
                    let at = x.last_configure().loc;
                    let (gx, gy, gw, gh) = x11_geometry(at.x, at.y, cw, ch);
                    let rect = Rectangle::new(
                        (i32::from(gx), i32::from(gy)).into(),
                        (i32::from(gw), i32::from(gh)).into(),
                    );
                    if let Err(e) = x.configure(rect) {
                        log::debug!("x11 configure: {e}");
                    }
                }
            }
        }
        if size.is_some()
            && let Some(win) = self.win_mut(w)
        {
            win.sized = true;
        }
        self.send_configure(w);
    }

    pub fn note_app_id(&mut self, w: WindowId) {
        self.toplevels.dirty = true;
        self.session.owe();
        if let Some(win) = self.win_mut(w) {
            let live = win.app_id();
            if !live.is_empty() {
                win.app_seen = live;
            }
        }
    }

    pub fn replan_unmapped(&mut self, w: WindowId) {
        if self
            .win(w)
            .and_then(|x| x.xdg().filter(|_| !x.mapped))
            .is_some_and(|t| t.is_initial_configure_sent())
        {
            self.configure_initial(w);
        }
    }

    /// Oldest first, so each app keeps its newest.
    pub fn remember_open_windows(&mut self) {
        let open: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|w| w.mapped)
            .map(|w| w.id)
            .collect();
        for w in open {
            self.remember_window(w, false);
        }
        self.save_remembered();
    }

    /// `w`'s normal frame as it shows ([`Window::shown_frame`]), relative to the output under it. A
    /// snapped window's frame is its zone. A window a layout change moved or cut is where the user
    /// had it ([`Window::user_normal_frame`]).
    pub fn frame_of(&self, w: WindowId) -> Option<Remembered> {
        let win = self.win(w)?;
        let text_size = win.sized_text_size(self.config.accessibility.text_size);
        if let Some(k) = win.user_way()
            && let Some(home) = &k.home
        {
            let r = win.user_normal_frame();
            let r = win.shown_frame(crate::raster::Rect::new(k.at.0, k.at.1, r.width, r.height));
            return Some(Remembered {
                output: crate::outputset::MonitorId(home.id.clone()),
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
                maximized: win.maximized,
                text_size,
                client: false,
                picked: false,
                asked: None,
            });
        }
        self.frame_here(w)
    }

    /// As [`State::frame_of`], with no layout change to undo.
    fn frame_here(&self, w: WindowId) -> Option<Remembered> {
        self.frame_at(w, self.win(w)?.normal_frame())
    }

    /// `w` as if its normal frame were `normal`.
    fn frame_at(&self, w: WindowId, normal: crate::raster::Rect) -> Option<Remembered> {
        let win = self.win(w)?;
        let normal = win.shown_frame(normal);
        let (cx, cy) = (normal.x + normal.width / 2, normal.y + normal.height / 2);
        let out = self.output_at(cx as f64, cy as f64)?;
        let b = self.layout_box(Some(&out));
        Some(Remembered {
            output: self.monitor_id(&out)?,
            x: normal.x - b.x,
            y: normal.y - b.y,
            width: normal.width,
            height: normal.height,
            maximized: win.maximized,
            text_size: win.sized_text_size(self.config.accessibility.text_size),
            client: false,
            picked: false,
            asked: None,
        })
    }

    /// Greyed in lock mode, where `w` is on a Remote output.
    pub(crate) fn open_here_state(&self, w: WindowId) -> OpenHereState {
        let Some(win) = self.win(w) else {
            return OpenHereState::Absent;
        };
        let app = win.app();
        if win.places_itself() || win.dialog_tag != crate::window::DialogTag::None {
            OpenHereState::Absent
        } else if crate::console::remote_side(self) || app.is_empty() || app.contains(['*', '?']) {
            OpenHereState::Greyed
        } else if has_open_here(&self.config.window_rules, &app) {
            OpenHereState::On
        } else {
            OpenHereState::Off
        }
    }

    /// Always Open Here picked: removes its rule for `w`'s program, or writes one opening the
    /// program's windows where `w` is now. The live rules change at once; the config watch
    /// rereads the same from the file.
    pub(crate) fn toggle_open_here(&mut self, w: WindowId) {
        let state = self.open_here_state(w);
        let Some(app) = self.win(w).map(Window::app) else {
            return;
        };
        let rule = match state {
            OpenHereState::On => None,
            OpenHereState::Off => {
                let Some(at) = self.frame_here(w) else {
                    return;
                };
                let (on_top, sticky) = (
                    self.stays_on_top(w),
                    self.win(self.home(w)).is_some_and(|h| h.sticky),
                );
                Some(WindowRule::open_here(
                    &app,
                    at.output.0.clone(),
                    &at,
                    on_top,
                    sticky,
                ))
            }
            OpenHereState::Absent | OpenHereState::Greyed => return,
        };
        log::info!("window {app:?}: Always Open Here {rule:?}");
        put_open_here(&mut self.config.window_rules, &app, rule.clone());
        crate::configwrite::save_open_here(&self.config_path, app, rule);
    }

    /// `w`'s `frame_of`; for a snapped window its frame from before the snap while that lies on an
    /// output. One that Cascade or Tile sized keeps its size from before that, and its place too
    /// while it stands where they put it. None for a window without a normal frame.
    pub(crate) fn kept_entry(&self, w: WindowId) -> Option<Remembered> {
        let win = self.win(w)?;
        // A window that opened maximized or fullscreen at its own request has no normal frame yet.
        if !win.placeable() || !win.is_resizable() || win.own_size {
            return None;
        }
        let now = || {
            let at = win.snapped.and_then(|before| self.frame_at(w, before));
            at.or_else(|| self.frame_of(w))
        };
        if let Some((put, before)) = &win.arranged {
            let before = before.clone()?;
            let stands = win.snapped.unwrap_or_else(|| win.user_normal_frame());
            let kept = Remembered {
                maximized: before.maximized || win.maximized,
                ..before
            };
            return match now().filter(|_| (stands.x, stands.y) != *put) {
                Some(Remembered { output, x, y, .. }) => Some(Remembered {
                    output,
                    x,
                    y,
                    ..kept
                }),
                None => Some(kept),
            };
        }
        let frame = frame_added(&self.config.theme.metrics, win.normal_chrome());
        let mut entry = now()?.without_frame(frame);
        entry.picked = !win.sized;
        entry.asked = win.asked_size;
        Some(entry)
    }

    /// Nothing in lock mode, where `w` is on a Remote output.
    pub fn remember_window(&mut self, w: WindowId, last_only: bool) {
        if crate::console::remote_side(self) {
            return;
        }
        let Some(win) = self.win(w) else {
            return;
        };
        let app_id = win.kept_key();
        if !self.config.remember_windows
            || last_only && self.newest_kept(&app_id, Some(w)).is_some()
        {
            return;
        }
        let Some(entry) = self.kept_entry(w) else {
            return;
        };
        let set = self.output_set();
        if self.wm.kept.store(&set, &app_id, entry.clone()) {
            log::info!("window {app_id:?}: remembered {entry:?} for {set:?}");
            self.save_remembered_soon();
        }
    }

    fn save_remembered_soon(&mut self) {
        // The whole file is written: not over one not read yet.
        let Some(read) = self.state_read() else {
            return;
        };
        if self.wm.save.is_some() {
            return;
        }
        let timer = Timer::from_duration(SAVE_DELAY);
        let armed = self.handle.insert_source(timer, move |_, _, state| {
            state.wm.save = None;
            state.wm.kept.save(read);
            TimeoutAction::Drop
        });
        match armed {
            Ok(t) => self.wm.save = Some(t),
            Err(_) => self.wm.kept.save(read),
        }
    }

    /// Queues a waiting write now, before the compositor exits.
    pub fn save_remembered(&mut self) {
        if let Some(t) = self.wm.save.take() {
            self.handle.remove(t);
            if let Some(read) = self.state_read() {
                self.wm.kept.save(read);
            }
        }
    }

    /// For every set of screens. While the file is unread, once it lands ([`State::take_kept`]).
    pub fn forget_window_frames(&mut self) {
        if let Some(t) = self.wm.save.take() {
            self.handle.remove(t);
        }
        self.wm.kept.clear();
        match self.state_read() {
            Some(read) => self.wm.kept.save(read),
            None => self.wm.forget_owed = true,
        }
        log::info!("window frames forgotten");
    }

    /// The kept frames read past the start, less a forget asked for before they landed.
    pub fn take_kept(&mut self, kept: crate::keptframes::KeptFrames) {
        self.wm.kept = kept;
        if std::mem::take(&mut self.wm.forget_owed) {
            self.forget_window_frames();
        }
    }

    /// Also the file dialogs' kept place. Drops a pending write of the old ones.
    pub fn reload_remembered(&mut self) {
        if let Some(t) = self.wm.save.take() {
            self.handle.remove(t);
        }
        let path = self.wm.kept.path.clone();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        self.wm.kept = crate::keptframes::KeptFrames::parse(path, &text);
        let path = self.wm.file_dialog.path.clone();
        let text = repriseconf::filedialog::load_from(&path);
        self.wm.file_dialog = crate::filedlggeom::Kept::parse(path, &text);
        log::info!("remembered places reread");
    }
}

/// `want` with the state the client asked for before mapping where the plan sets none. Never the
/// kept placement: a replan unsets the placement's state, which would drop the client's request.
fn with_asked(want: Option<Want>, asked: Option<WindowState>) -> Option<Want> {
    match (want, asked) {
        (Some(want), Some(state)) if want.state.is_none() => Some(Want {
            state: Some(state),
            ..want
        }),
        (None, Some(state)) => Some(Want {
            state: Some(state),
            ..Want::default()
        }),
        (want, _) => want,
    }
}

#[cfg(test)]
mod tests {
    use super::rule_desktop;

    #[test]
    fn a_rule_desktop_past_the_last_is_ignored() {
        assert_eq!(rule_desktop(0, 1), Some(0));
        assert_eq!(rule_desktop(2, 3), Some(2));
        assert_eq!(
            rule_desktop(3, 3),
            None,
            "desktop 4 of 3 keeps the current one"
        );
    }
}
