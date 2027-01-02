use std::cell::RefCell;

use reprisekit::classic::frame::{Chrome, FrameGeometry};
use reprisekit::controls::ribbon;
use reprisescene::Input;
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    wayland::shell::xdg::ToplevelSurface,
    xwayland::X11Surface,
};

use crate::compositor::{SceneOwner, State};
use crate::glass::Backdrop;
use crate::input::Interaction;
use crate::mapfocus::{Departure, OnMap};
use crate::raster::Rect;
use crate::session::RestoredFocus;
use crate::windowrules::{Position, Want, WindowState};
use crate::xwayland::Managed;

use super::{
    CSD_HEADER, DialogTag, Kind, LastFrame, SheetNodes, Window, WindowId, anchored_position,
    beside, cascade_from, cascade_position, centre_on, fit_size, keep_inside, top_right_cascade,
};

impl State {
    pub fn new_window(&mut self, toplevel: ToplevelSurface) -> WindowId {
        let wl = toplevel.wl_surface().clone();
        self.add_window(Kind::Xdg(toplevel), wl)
    }

    pub fn add_window(&mut self, kind: Kind, wl: WlSurface) -> WindowId {
        let id = WindowId::next();
        let scene = &mut self.scene;
        let tree = scene.tree_create(self.layers.windows);
        scene.set_enabled(tree, false);
        scene.set_data(tree, Some(SceneOwner::Window(id)));
        // Shadow pieces first so they are the lowest children (pointer-transparent), then the
        // backdrop, then the frame strips and the peek's sheet; all before `content`.
        let chrome = scene.tree_create(tree);
        crate::glass::leave_out(scene, chrome);
        let shadow = std::array::from_fn(|_| {
            let sb = scene.buffer_create(chrome);
            scene.set_input(sb, Input::Passthrough);
            scene.set_enabled(sb, false);
            sb
        });
        let backdrop = scene.tree_create(chrome);
        let frame_tree = scene.tree_create(chrome);
        let frame = std::array::from_fn(|_| scene.buffer_create(frame_tree));
        let sheets = std::array::from_fn(|_| {
            let tree = scene.tree_create(chrome);
            scene.set_enabled(tree, false);
            SheetNodes {
                tree,
                edges: std::array::from_fn(|_| scene.buffer_create(tree)),
                middle: scene.buffer_create(tree),
                drawn: false,
            }
        });
        let grip = scene.rect_create(tree, (1, 1), [0.0; 4]);
        scene.set_opacity(grip, 0.0);
        scene.set_enabled(grip, false);
        let content = scene.tree_create(tree);
        let surface = scene.surface_create(content, wl.clone());
        let dim = scene.rect_create(content, (1, 1), [0.0; 4]);
        scene.set_input(dim, Input::Passthrough);
        scene.set_in_pictures(dim, false);
        scene.set_enabled(dim, false);
        let sandbox_app = match &kind {
            Kind::Xdg(_) => crate::sandbox::client_sandbox_app(&wl),
            Kind::X11(_) => None,
        };
        self.windows.push(Window {
            id,
            seq: crate::taskbar::next_seq(),
            anchor: usize::MAX,
            kind,
            wl,
            override_redirect: false,
            frameless: false,
            icon: None,
            icon_name: None,
            icon_sizes: RefCell::default(),
            tree,
            chrome,
            shadow,
            shadow_key: None,
            backdrop,
            glass: Backdrop::new(),
            frame_tree,
            frame,
            sheets,
            blur: Vec::new(),
            blur_ops: Default::default(),
            client_glass: Vec::new(),
            grip,
            content,
            surface,
            dim,
            dim_shade: Default::default(),
            not_responding: false,
            popups: Vec::new(),
            x: 0,
            y: 0,
            move_pending: false,
            client_w: 1,
            client_h: 1,
            geom: FrameGeometry::layout(&self.config.theme.metrics, 1, 1, false, Chrome::WINDOW),
            mapped: false,
            map_seq: 0,
            mapped_at: None,
            maximized: false,
            minimized: false,
            minimized_at: None,
            shaded: false,
            fullscreen: false,
            saved: None,
            saved_fullscreen: None,
            fullscreen_from: None,
            own_size: false,
            asked_size: None,
            sized: false,
            beside: false,
            took_own: false,
            sized_at: None,
            way: None,
            restore_ways: Default::default(),
            last_ask: None,
            ask_open: false,
            x11_kept: None,
            x11_unkept: None,
            x11_modes: Vec::new(),
            fit_on_hints: false,
            alone_at: None,
            places_itself: false,
            reframed: false,
            asked_maximized: false,
            asked_minimized: false,
            carried: None,
            snapped: None,
            arranged: None,
            zone: None,
            home: None,
            last_frame: None,
            resize_anchor: None,
            size_serial: None,
            pressed: None,
            hot: None,
            glow: Default::default(),
            csd: false,
            dialog_tag: DialogTag::None,
            file_dialog: false,
            device_prompt: false,
            tool: false,
            under_ribbon: false,
            place_tag: None,
            modal: false,
            owned: false,
            had_owner: false,
            on_top: false,
            reopen: None,
            bare_caption: false,
            consent: false,
            prompt: false,
            password: false,
            unasked: false,
            withdrawn: false,
            asks: false,
            opened_locked: false,
            waits: false,
            held: None,
            asked_by: None,
            over_dialog: None,
            frame_target: reprisekit::raster::Target::plain(1),
            wm_caps: None,
            placement: None,
            icon_pending: false,
            app_seen: String::new(),
            picture_in_picture: false,
            titles: Default::default(),
            attention: None,
            urgent: false,
            activate_on_map: None,
            launch: None,
            close_asked: None,
            may_ask_inside: false,
            answered_close: false,
            behind: false,
            keyboard_seq: None,
            layout: None,
            desktop: self.desktops.current,
            sticky: false,
            keep_awake: false,
            tab_hidden: false,
            tab_group: None,
            tab_pulled_out: false,
            tab_leader: None,
            x11_pid: None,
            x11_pidfd: None,
            sandbox_app,
            x11_startup: None,
            x11_unplaced: false,
            client_shadow: Default::default(),
            bare_restore: false,
            restored_as: None,
            restored_rank: None,
            started_as: None,
        });
        id
    }

    /// The user closes `w`.
    pub fn close(&mut self, w: WindowId) {
        crate::sessionend::closed_by_hand(self, w);
        self.ask_close(w, true);
    }

    /// Closes `ws` for a user who asked from outside them, so the box a program answers with
    /// comes up ([`State::note_close_asked`]). End Task notes its own closes.
    pub(crate) fn close_from_outside(&mut self, ws: &[WindowId]) {
        for &w in ws {
            self.note_close_asked(w);
            self.close(w);
        }
    }

    /// Asks `w` to close and pings its client; with `end_program`, one not answering gets End
    /// Program ([`State::ping_on_close`]).
    pub fn ask_close(&mut self, w: WindowId, end_program: bool) {
        match self.win(w).map(|x| &x.kind) {
            Some(Kind::Xdg(t)) => t.send_close(),
            Some(Kind::X11(x)) => crate::xwayland::tell("close", x.close()),
            None => return,
        }
        if let Some(win) = self.win_mut(w) {
            win.may_ask_inside = true;
        }
        crate::startfail::close_asked(w);
        self.ping_on_close(w, end_program);
    }

    pub fn handle_commit(&mut self, w: WindowId) {
        self.apply_icon(w);
        self.thumbs_commit(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let caps_changed = match win.kind {
            Kind::Xdg(_) => match win.send_capabilities() {
                Some(changed) => changed,
                None if win.mapped => {
                    // A null buffer unmaps; the next commit is initial again.
                    win.wm_caps = None;
                    self.unmap_window(w);
                    return;
                }
                None => {
                    self.configure_initial(w);
                    if let Some(t) = self.win(w).and_then(Window::xdg) {
                        t.send_configure();
                    }
                    return;
                }
            },
            Kind::X11(_) => false,
        };
        self.commit_buffer(w, caps_changed);
    }

    fn commit_buffer(&mut self, w: WindowId, caps_changed: bool) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let (surface, origin, client) =
            (win.wl_surface().clone(), win.geometry_origin(), win.client_size());
        let blur = crate::clientglass::region(&surface, &mut win.blur_ops, origin, client);
        let reglassed = blur != win.blur;
        win.blur = blur;
        let has_buffer = with_renderer_surface_state(win.wl_surface(), |s| s.buffer().is_some())
            .unwrap_or(false);
        match (win.mapped, has_buffer) {
            (false, true) => {
                if !win.csd && win.draws_own_frame() {
                    self.set_csd(w, true);
                }
                // Xwayland also paints an owner of no size that left its form the task button.
                if self.button_form(w).is_none() {
                    self.map_window(w);
                }
                return;
            }
            (true, false) => {
                self.unmap_window(w);
                return;
            }
            (false, false) => return,
            (true, true) => {}
        }
        if caps_changed {
            self.send_configure(w);
        }
        let Some(win) = self.win(w) else {
            return;
        };
        let resized = win.client_size() != (win.client_w, win.client_h)
            || (win.surface_origin() != self.scene_surface_origin(w));
        let was = win.unshaded_frame();
        let (client, sized_at) = ((win.client_w, win.client_h), win.sized_at);
        // A placing pass's ask answered at the size the client had: placed for that size.
        let refused = !resized && win.ask_open && !win.size_pending();
        if let Some(win) = self.win_mut(w)
            && !win.size_pending()
        {
            win.ask_open = false;
        }
        if refused {
            self.place_one(w, was, client, sized_at);
        }
        if reglassed && !resized {
            self.relayout(w);
        }
        if resized {
            self.relayout(w);
            self.place_one(w, was, client, sized_at);
            if let Some(win) = self.win(w)
                && let Some(a) = win.resize_anchor
            {
                let (x, y) = anchored_position(&a, win.geom.total, (win.x, win.y));
                if (x, y) != (win.x, win.y) {
                    self.move_to(w, x, y);
                }
            }
            let sizing = self.interaction.is_resize_of(w) || self.wm.snap.follows_drag(w);
            self.follow_tabs(w, !sizing);
            self.sized_itself(w);
            self.follow_task_screen(w);
            self.refresh_kept_screens();
        }
        // The commit for the last requested size usually lands after release, so the anchor
        // outlives the drag until then.
        if !self.interaction.is_resize_of(w) && !self.wm.snap.follows_drag(w) {
            self.settle_anchor(w, resized);
        }
        self.refit_scale(w);
    }

    /// Drops `w`'s resize anchor once no size asked of it is on its way, or for X11 once a commit
    /// changed its size (`resized`): an X client may settle on a size other than the one asked.
    /// A file dialog keeps its size when the drag changed it. The caller checks that no drag still
    /// sizes `w`.
    pub(crate) fn settle_anchor(&mut self, w: WindowId, resized: bool) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let landed = !win.size_pending() || (resized && win.x11().is_some());
        let Some(anchor) = win.resize_anchor.take_if(|_| landed) else {
            return;
        };
        let frame = win.normal_frame();
        if anchor.from != (frame.width, frame.height) {
            self.remember_file_dialog_size(w);
        }
        self.user_placed(w);
    }

    pub fn map_window(&mut self, w: WindowId) {
        if let Some(pid) = self.client_pid(w) {
            crate::startfail::showed(pid, Some(w));
        }
        self.name_by_start(w);
        self.redraw_changed(|s| {
            s.hold_taskbars(|s| {
                // An X11 window can name its parent before Reprise manages it.
                s.refresh_owned();
                if s.win(w).is_some_and(|x| x.override_redirect) {
                    s.map_or_window(w);
                } else {
                    s.map_managed(w);
                }
                s.refresh_owned();
                s.relieve_owner(w);
                s.take_early_dialogs(w);
            })
        });
        crate::taskpreview::window_mapped(self, w);
        self.x11_early_move(w);
    }

    /// The dialogs of `owner` that mapped before it ([`Window::alone_at`]) go over it.
    fn take_early_dialogs(&mut self, owner: WindowId) {
        let Some(frame) = self.win(owner).map(Window::frame_rect) else {
            return;
        };
        let area = self.usable_area(self.fit_output(owner).as_ref());
        let early: Vec<_> = (self.windows.iter())
            .filter(|x| x.alone_at == Some((x.x, x.y)) && self.owner(x.id) == Some(owner))
            .map(|x| (x.id, x.geom.total))
            .collect();
        for (k, total) in early {
            let (x, y) = centre_on(frame, total, area);
            self.move_to(k, x, y);
        }
    }

    fn map_managed(&mut self, w: WindowId) {
        self.note_app_id(w);
        self.watch_exit(w);
        let current = self.desktops.current;
        let asked = (self.win(w)).and_then(Window::x11).and_then(|x| self.x11_user_size(x));
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.mapped = true;
        win.asked_size = asked;
        let asks_minimized = std::mem::take(&mut win.asked_minimized);
        win.map_seq = crate::taskbar::next_seq();
        win.mapped_at = Some(std::time::Instant::now());
        win.desktop = current;
        let last = win.last_frame.take();
        let flicker = last.filter(LastFrame::flicker);
        // A client can gain an owner between first configure and map.
        let placeable = win.placeable();
        let mut want = (win.placement.take()).filter(|_| placeable && flicker.is_none());
        let (app, title, reopen) = (win.app(), win.title(), win.reopen.clone());
        let mark = self.session.mark(&title);
        log::info!("window {app:?}: mapped");
        // Windows of one app planned together can each plan the same saved
        // window or tab group; the one that maps as another's takes its place.
        let mut resized = false;
        let now = std::time::Instant::now();
        let restored = crate::session::restored_app(self, Some(w), &app, now).to_string();
        if let Some(win) = self.win_mut(w) {
            win.restored_as = (restored != app).then(|| restored.clone());
        }
        let shown = self.restore_shown(Some(w), reopen.as_deref(), mark);
        self.keep_user_places();
        if placeable
            && flicker.is_none()
            && (self.session.restoring).place(&restored, &shown, true, now).is_some()
        {
            let fresh = self.plan_window(w, Some(&restored));
            if fresh != want {
                let size = |x: &Option<Want>| x.as_ref().and_then(|x| x.size);
                resized = size(&fresh) != size(&want);
                want = fresh;
            }
        }
        // A plan changed after the configure the first buffer answered, as when a window of the
        // same app took the restored maximized place first, asks for its size again.
        let drawn_maximized = (self.win(w).and_then(Window::xdg)).is_some_and(|t| {
            t.with_committed_state(|s| {
                s.is_some_and(|s| s.states.contains(xdg_toplevel::State::Maximized))
            })
        });
        let planned = want.as_ref().and_then(|x| x.state);
        let redrawn = drawn_maximized && planned == Some(WindowState::Normal);
        resized |= redrawn;
        let took = placeable
            .then(|| (self.session.restoring).took(w, &restored, &shown, now))
            .flatten()
            // A window mapping again keeps the rank its first map took.
            .filter(|_| last.is_none());
        if let Some(b) = took {
            crate::session::took_back(self, w, b);
        }
        let out = self.opening_output(w, want.as_ref());
        let owner = self.owner(w);
        let area = self.usable_area(out.as_ref());
        // A client drawing its own shadow shows its frame inside the work area.
        let area = self.win(w).map_or(area, |x| x.with_shadow(area));
        let resizable = self.win(w).is_some_and(Window::is_resizable);
        let kind = self.win(w).map_or(Managed::Normal, Window::x11_kind);
        let position = want.as_ref().and_then(|x| x.position);
        let rescaled = want.as_ref().and_then(|x| x.rescaled);
        // X11 position read before `relayout` configures it. The origin is where a window lies that
        // was never placed, but for a panel along that edge.
        let x11_at =
            self.win(w).and_then(Window::x11).map(|x| x.last_configure().loc).filter(|at| {
                (at.x, at.y) != (0, 0) || matches!(kind, Managed::Dock | Managed::Desktop)
            });
        self.relayout(w);
        let Some(total) = self.win(w).map(|x| x.geom.total) else {
            return;
        };
        let m = self.config.theme.metrics.clone();
        // An X11 window placing itself on an output, unless a rule places it, opens in that
        // output's work area.
        let own =
            (position.is_none() && last.is_none()).then_some(x11_at).flatten().and_then(|at| {
                let c = self.win(w)?.geom.client;
                self.work_area_under(w, Rect::new(at.x - c.x, at.y - c.y, total.0, total.1))
            });
        let area = own.unwrap_or(area);
        // A first frame past the work area that no rule sized or maximizes is asked to fit the
        // area, and placed at the size it is asked for. An X11 window with no size hints yet is
        // fitted once they come, as its minimum may come with them.
        let sized = want.as_ref().is_some_and(|x| x.size.is_some()) || rescaled.is_some();
        let fits = last.is_none() && !sized && !self.maps_filling(w, want.as_ref());
        let hinted = (self.win(w).and_then(Window::x11)).is_none_or(|x| x.size_hints().is_some());
        let cut = (fits && hinted).then(|| self.first_fit(w, total, area)).flatten();
        if let Some(win) = self.win_mut(w) {
            win.fit_on_hints = fits && !hinted;
        }
        let total = cut.map_or(total, |(_, frame)| frame);
        // The wanted frame size, so a window that maps maximized keeps it to restore to.
        let mut size = None;
        // A remap keeps its size, and goes back where the window was while that is on an output,
        // unless a rule places it.
        let remap = last.filter(|_| !matches!(position, Some(Position::At(..))));
        let back = remap.filter(|l| self.centre_on_an_output(l.normal));
        // Going back, the frame fits the output under its centre, which may have shrunk.
        let back = back.map(|l| {
            let r = l.normal;
            let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
            let under = self.output_at(f64::from(cx), f64::from(cy));
            let area = self.usable_area(under.as_ref());
            let s = fit_size((r.width, r.height), area);
            let at = if s == (r.width, r.height) {
                (r.x, r.y)
            } else {
                keep_inside((r.x, r.y), s, area)
            };
            (at, s)
        });
        if let Some(l) = remap {
            let s = (l.normal.width, l.normal.height);
            size = Some(back.map_or(fit_size(s, area), |(_, s)| s));
        }
        let kept = (self.file_dialog_position(w, total, out.as_ref())).or(back.map(|(at, _)| at));
        let (mut x, mut y) = match (owner, position, kept) {
            (_, _, Some(at)) => at,
            (Some(p), _, None) => {
                let frame = self.win(p).map_or(area, Window::frame_rect);
                match self.win(w).is_some_and(|x| x.tool) {
                    true => {
                        // An owner drawing its own frame skips its header bar instead.
                        let theme = &self.config.theme;
                        let under =
                            self.win(w).is_some_and(|x| x.under_ribbon) && ribbon::shown(theme);
                        let bar = match under {
                            true => ribbon::height(&theme.controls()),
                            false => reprisekit::toolplace::owner_bar(&theme.controls()),
                        };
                        let inner = self.win(p).map_or(area, |o| {
                            let c = o.geom.client;
                            let top = if o.csd { CSD_HEADER } else { bar };
                            Rect::new(o.x + c.x, o.y + c.y + top, c.width, c.height - top)
                        });
                        beside(frame, inner, total, area)
                    }
                    false => centre_on(frame, total, area),
                }
            }
            (None, Some(pos), None) => {
                let s = match (want.as_ref().and_then(|x| x.size), rescaled) {
                    (Some(s), _) => fit_size(s, area),
                    (None, Some(sh)) => fit_size(sh.size(total), area),
                    (None, None) => total,
                };
                // A normal frame is at least as big as the client's minimum made it; a rescaled
                // one opened at the client's own size, and one drawn maximized is asked again.
                let normal = !matches!(
                    want.as_ref().and_then(|x| x.state),
                    Some(WindowState::Maximized | WindowState::Fullscreen)
                );
                let s = if normal && rescaled.is_none() && !redrawn {
                    (s.0.max(total.0), s.1.max(total.1))
                } else {
                    s
                };
                size = Some(s);
                match pos {
                    Position::At(px, py) => {
                        let b = self.layout_box(out.as_ref());
                        keep_inside((b.x + px, b.y + py), s, area)
                    }
                    Position::Cascade => {
                        let app_id = self.win(w).map(Window::app).unwrap_or_default();
                        let at = match self.newest_of_app(&app_id, w).and_then(|p| self.win(p)) {
                            Some(p) => cascade_from((p.x, p.y), s, area, &m),
                            None => cascade_position(0, area, &m),
                        };
                        let b = self.layout_box(out.as_ref());
                        self.opened_clear(w, keep_inside(at, s, area), s, b, area)
                    }
                }
            }
            // A fixed-size ownerless window (polkit prompt, About box) centres on the screen, or
            // cascades from the one that lies there.
            (None, None, None) if !resizable || kind == Managed::Splash => {
                let free = |at: &(i32, i32)| {
                    (self.windows.iter())
                        .all(|x| x.id == w || (x.x, x.y) != *at || !self.shown_here(x.id))
                };
                let centre = centre_on(area, total, area);
                let next = |at: &(i32, i32)| {
                    Some(keep_inside(cascade_from(*at, total, area, &m), total, area))
                };
                std::iter::successors(Some(centre), next)
                    .take(self.windows.len())
                    .find(free)
                    .unwrap_or(centre)
            }
            (None, None, None) if self.win(w).is_some_and(|x| x.place_tag.is_some()) => {
                let app_id = self.win(w).map(Window::app).unwrap_or_default();
                let prev =
                    (self.newest_of_app(&app_id, w)).and_then(|p| self.win(p)).map(|p| (p.x, p.y));
                top_right_cascade(prev, total, area, &m)
            }
            (None, None, None) => {
                let index = self
                    .windows
                    .iter()
                    .filter(|x| x.mapped && !x.override_redirect)
                    .count()
                    .saturating_sub(1);
                let at = keep_inside(cascade_position(index, area, &m), total, area);
                self.opened_clear(w, at, total, self.layout_box(out.as_ref()), area)
            }
        };
        // An X11 client's own place counts, held inside the work area, unless a rule places it. Off
        // every output it counts only at a size of its own and outside lock mode.
        if position.is_none()
            && remap.is_none()
            && let Some(at) = x11_at
            && let Some(win) = self.win(w)
        {
            let frame =
                Rect::new(at.x - win.geom.client.x, at.y - win.geom.client.y, total.0, total.1);
            let frame = self.opens_inside(w, self.caption_clear(frame));
            let free = !sized && !crate::console::remote_side(self);
            if free || self.centre_on_an_output(frame) {
                let cx = frame.x + frame.width / 2;
                let top_off =
                    !self.on_an_output(cx, frame.y) && self.on_an_output(cx, frame.y + total.1 - 1);
                (x, y) = match cut {
                    Some(_) => keep_inside((frame.x, frame.y), total, area),
                    None if top_off => (frame.x, frame.y.max(area.y)),
                    None => (frame.x, frame.y),
                };
            }
        }
        if let Some(at) = self.carried_frame_at(w, self.drag_point()) {
            (x, y) = at;
        }
        let desktops = self.desktops.count;
        let ruled = want.as_ref().is_some_and(|x| x.desktop.is_some());
        if !ruled {
            match self.parent_window(w) {
                Some(_) => self.take_home_desktop(w),
                // X still has the desktop that it was last minimized on.
                None if self.win(w).is_some_and(Window::no_size) => {}
                None => self.x11_premap_desktop(w),
            }
        }
        // Without a button of its own, a dock under a window could not be brought up again.
        let above = (self.win(w).and_then(Window::x11))
            .is_some_and(|x| x.is_above() || kind == Managed::Dock && !x.is_below())
            && self.x11_from_host(w);
        let placed = position.is_some() || kept.is_some() || x11_at.is_some();
        if let Some(win) = self.win_mut(w) {
            win.x = x;
            win.y = y;
            win.on_top |= above;
            win.places_itself = win.x11().is_some()
                && position.is_none()
                && want.as_ref().is_none_or(|x| x.output.is_none());
            let alone = owner.is_none() && !win.tool && !placed;
            win.alone_at = (alone && win.parent_handle().is_some()).then_some((x, y));
            win.tab_group = want.as_ref().and_then(|x| x.tab_group.clone());
            if let Some(want) = &want {
                log::info!("window {:?}: placed at {x},{y} for {want:?}", win.app_id());
                win.apply_rule(want, desktops);
            }
        }
        // A window mapping again takes its dialogs, still open, to its new desktop.
        if self.parent_window(w).is_none()
            && let Some((desktop, sticky)) = self.win(w).map(|x| (x.desktop, x.sticky))
        {
            self.put_chain(w, desktop, sticky);
        }
        self.relayout(w);
        // An X11 client can resize itself before map, and a regrouped window can have planned
        // another size: ask for the planned size again. A rescaled frame other than the client's
        // own size is asked for now.
        let again = resized || self.win(w).is_some_and(|x| x.x11().is_some());
        let ask = match (want.as_ref().and_then(|x| x.size), rescaled) {
            (Some(s), _) if again => Some(fit_size(s, area)),
            (None, Some(sh)) => Some(fit_size(sh.size(total), area)).filter(|&s| s != total),
            _ => None,
        };
        if let Some((fw, fh)) = ask
            && let Some(chrome) = self.win(w).map(Window::chrome)
        {
            let (cw, ch) = FrameGeometry::client_size_for_total(&m, fw, fh, false, chrome);
            self.request_size(w, cw, ch);
        }
        if let Some(((cw, ch), _)) = cut {
            self.request_size(w, cw, ch);
        }
        self.snap_assist_answered(w);
        // A dialog whose owner is on another desktop, minimized or a hidden tab, or a window on a
        // rule's or its X11 program's target desktop, maps hidden and shows with its owner or
        // desktop.
        let here = self.on_current_desktop(w);
        let turns = self.turns.count();
        let prompt = self.keyboard_prompt(w);
        let asked = (self.win(w)).is_some_and(|x| {
            crate::activation::honoured_at_map(x.activate_on_map, turns, prompt, &self.last_press)
        });
        // A trusted activation brings a minimized owner up with it.
        if here && !self.desktop_locked() && asked {
            self.restore_owners(w);
        }
        let close = self.answers_close(w);
        let answers = close.is_some();
        // A later one still brings its window up, but gets no way to the keyboard for it, not even
        // from a window of its own program.
        let in_time = close.is_some_and(|a| !a.lapsed(std::time::Instant::now()));
        if let Some(win) = self.win_mut(w) {
            win.answered_close = in_time;
        }
        // The box answering a close from outside brings up the owners it would map hidden under
        // (on another desktop, there); under the lock their task button asks instead.
        let revealed = answers && self.minimized_along_chain(w);
        if revealed {
            match self.desktop_locked() {
                true => self.ask_attention(w),
                false => self.reveal_owners(w),
            }
        }
        self.close_answered_by(w);
        self.end_task_answered_by(w);
        let shown = here && !self.minimized_along_chain(w);
        if let Some(tree) = self.win(w).map(|x| x.tree) {
            self.scene.set_enabled(tree, shown);
        }
        crate::idle::inhibition_changed(self);
        let consent = self.prompt_pid(w).is_some_and(|pid| {
            crate::mapfocus::is_consent(pid, &self.win(w).map(Window::app_id).unwrap_or_default())
        });
        let over_dialog = self.browse_over(self.client_pid(w));
        if let Some(win) = self.win_mut(w) {
            win.consent = consent;
            win.over_dialog = over_dialog;
        }
        self.refresh_prompt(w);
        self.renew_start(w, turns);
        let waits = self.gives_way(w, in_time);
        if waits {
            self.start_waiting(w);
        }
        let held = !(in_time && crate::sessionend::box_has_keys(self)) && self.held_under_prompt(w);
        crate::wake::show_prompt(self, w);
        self.restack();
        let mut activated = asked;
        let locked = self.lock_keeps_focus();
        let bar_keys = self.bar_shared.keys.is_some();
        self.keyring_on_map(w);
        let inherited = self.come_back(w, last.is_none());
        // A window made again in a departed one's place counts as that window flickering back.
        let returning = flicker.or(inherited);
        let kept = returning.is_some_and(|l| {
            use smithay::reexports::wayland_server::Resource;
            let heir = (l.heir.and_then(|h| self.win(h))).and_then(|x| x.wl_surface().client());
            l.keeps_focus(self.focused, &self.turns, heir.map(|c| c.id()).as_ref())
        });
        // A window of the last session takes the keyboard from one it lay over and opens behind one
        // it lay under, unflagged.
        let restored_focus = took.and_then(|b| crate::session::restored_focus(self, w, b));
        // A program that asks to start minimized does, unless the plan names a state.
        let starts_minimized = !waits
            && last.is_none()
            && want.as_ref().and_then(|x| x.state).is_none()
            && (self.win(w)).is_some_and(|x| {
                x.can_minimize() && (asks_minimized || x.x11().is_some_and(X11Surface::is_hidden))
            });
        let mut quiet = false;
        let mut on_top = false;
        let mut keyless = false;
        let on_map = crate::mapfocus::on_map(locked, shown, bar_keys, &mut activated, |a| {
            if waits || starts_minimized {
                return false;
            }
            keyless = !a && !kept && self.keys_meant_elsewhere(w, self.focused);
            // Wine makes a minimized window again to restore it, and may ask for no keyboard then.
            let called = inherited.is_some() && self.dropped_on(w, std::time::Instant::now());
            let unfocused = self.opens_unfocused(w, a, kept || called).or(keyless.then_some(true));
            on_top = unfocused == Some(true);
            let weighed = match returning {
                _ if unfocused.is_some() => false,
                Some(_) if kept => true,
                // Only the window itself, shown again, keeps a place without the keyboard;
                // one made again in its place is weighed as new.
                Some(l) if !l.focused && flicker.is_some() => a,
                // The program's next question follows the one just answered.
                _ if revealed && !in_time && self.focused.is_some() => {
                    a || self.handed(w, std::time::Instant::now()).0
                }
                // It lost the keyboard to the user's turn: weighed as a new map.
                _ => self.takes_focus_on_map(w, a),
            };
            let takes = match restored_focus {
                Some(RestoredFocus::Front) => true,
                Some(RestoredFocus::Behind) if !a && !self.launched_by_user(w) => {
                    quiet = true;
                    on_top = false;
                    false
                }
                _ => weighed,
            };
            // The Enter that ends a name would press a button of it.
            if takes && self.comes_over_field(w) {
                on_top = true;
                return false;
            }
            takes
        });
        if let Some(win) = self.win_mut(w)
            && !activated
        {
            win.activate_on_map = None;
        }
        match on_map {
            _ if starts_minimized => self.place_behind_focus(w),
            on if waits => {
                match on {
                    OnMap::Locked => {}
                    _ => self.ask_attention(w),
                }
                self.place_waiting(w);
            }
            OnMap::Locked => {
                if let Some(win) = self.win_mut(w) {
                    win.opened_locked = true;
                }
                self.place_behind_focus(w);
                self.raise_children(w);
            }
            OnMap::Elsewhere => {
                // Its desktop's pager button asks for attention instead, unless a rule sent it there.
                if !ruled && !self.win(w).is_some_and(Window::is_note) {
                    self.ask_attention(w);
                }
                self.place_behind_focus(w);
            }
            OnMap::Focus if held => self.place_under_prompt(w),
            OnMap::Focus => {
                // The question of a restored window that it comes over.
                let asks = (self.focused.filter(|_| restored_focus == Some(RestoredFocus::Front)))
                    .filter(|&f| self.owner(f).is_some());
                self.focus_window(w);
                if let Some(f) = asks {
                    self.ask_attention(f);
                }
            }
            OnMap::Behind | OnMap::Attention if on_top => match keyless {
                true => self.open_without_keyboard(w, self.keyed_window()),
                false => self.map_on_top_unfocused(w),
            },
            OnMap::Behind => {
                // A window that flickers back keeps its place unflagged, unless it lost the
                // keyboard to the user's turn meanwhile.
                let flagged = returning.is_none_or(|l| l.focused) && !quiet;
                if flagged && !self.win(w).is_some_and(Window::is_note) {
                    self.ask_attention(w);
                }
                self.place_behind_focus(w);
            }
            OnMap::Attention => self.map_under_bar_keys(w),
        }
        if took.is_some() && !waits {
            self.stack_restored(w);
        }
        // Pre-map state: the client's request (xdg pending / X11 `_NET_WM_STATE`) or the first
        // configure's plan; a rule's state wins. An xdg request is taken out of pending.
        let asked = self.win(w).map(|x| match &x.kind {
            Kind::Xdg(t) => t.with_pending_state(|s| {
                let asked = (
                    s.states.contains(xdg_toplevel::State::Maximized),
                    s.states.contains(xdg_toplevel::State::Fullscreen),
                );
                s.states.unset(xdg_toplevel::State::Maximized);
                s.states.unset(xdg_toplevel::State::Fullscreen);
                asked
            }),
            Kind::X11(x) => (x.is_maximized(), x.is_fullscreen()),
        });
        let (asked_maximized, asked_fullscreen) = asked.unwrap_or_default();
        let fullscreen_on = self.asked_fullscreen_output(w);
        let state = want.as_ref().and_then(|x| x.state);
        // Maximize before fullscreen, which would refuse it, so leaving fullscreen lands maximized.
        let (was_maximized, was_fullscreen) =
            last.map_or((false, false), |l| (l.maximized, l.fullscreen));
        if state.map_or(asked_maximized || was_maximized, |s| s == WindowState::Maximized) {
            // A planned output gets it even when its first buffer, already the maximized size,
            // centres past that output's edge from the normal place.
            if want.as_ref().is_some_and(|x| x.output.is_some())
                && let Some(win) = self.win_mut(w)
            {
                (win.x, win.y) = (area.x, area.y);
            }
            self.set_maximized(w, true);
            if let Some(win) = self.win_mut(w)
                && win.maximized
                && let Some(s) = size
            {
                win.saved = Some(Rect::new(x, y, s.0, s.1));
            }
        }
        if state.map_or(asked_fullscreen || was_fullscreen, |s| s == WindowState::Fullscreen) {
            self.set_fullscreen_on(w, true, fullscreen_on);
            if let Some(win) = self.win_mut(w)
                && !win.maximized
                && let Some(s) = size
            {
                win.saved_fullscreen = Some(Rect::new(x, y, s.0, s.1));
            }
        }
        // The first configure sized the state the client asked for (`placement::with_asked`), so
        // the frame it would restore to is that state's.
        if size.is_none()
            && state.is_none()
            && (asked_maximized || asked_fullscreen)
            && let Some(win) = self.win_mut(w)
            && win.xdg().is_some()
        {
            win.own_size = true;
        }
        if (starts_minimized || state == Some(WindowState::Minimized))
            && let Some(tree) = self.win(w).filter(|x| x.can_minimize()).map(|x| x.tree)
        {
            // Hidden first: a window that never showed has no way to its button to draw.
            self.scene.set_enabled(tree, false);
            self.set_minimized(w, true);
        }
        // A window mapped without focus gets an inactive configure even if the state is unchanged,
        // since the client may have drawn active.
        if let Some(t) = self.win(w).and_then(Window::xdg)
            && t.is_initial_configure_sent()
        {
            t.send_configure();
        }
        if placeable {
            self.tab_on_map(w);
            self.snap_on_map(w);
            self.place_moved();
            self.restored_stands(w);
        }
        self.sync_toplevel(w);
        self.on_top_changed(w);
        self.write_x11_state(w);
        self.x11_stays_behind(w);
        self.window_opening(w);
        crate::peek::window_mapped(self, w);
        self.flip_join();
        self.overview_refresh();
        self.redraw_taskbars();
    }

    fn map_or_window(&mut self, w: WindowId) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.mapped = true;
        if let Some(x) = win.x11() {
            // `geometry()` is the buffer size at (0, 0); use where the client last put it.
            let at = x.last_configure().loc;
            (win.x, win.y) = (at.x, at.y);
        }
        self.relayout(w);
        let Some(tree) = self.win(w).map(|x| x.tree) else {
            return;
        };
        self.scene.set_enabled(tree, true);
        crate::idle::inhibition_changed(self);
        self.restack();
        self.scene.raise_to_top(tree);
        if self.held_under_prompt(w) {
            self.raise_front_prompt();
        } else if self.override_redirect_takes_focus(w) {
            self.focus_window(w);
        }
    }

    /// Whether `w` goes by its program's own doing. One that dies loses its connection, and
    /// Xwayland says so while the process still counts as running.
    fn program_closed(&self, w: WindowId) -> bool {
        let x11 = self.win(w).is_some_and(|win| win.x11().is_some());
        self.connected_pid(w)
            .is_some_and(|pid| !x11 || !crate::hang::dying(pid) && self.client_pid(w).is_some())
    }

    /// The one place that clears a `WindowId` from every holder outside `State::windows`.
    pub fn forget_window(&mut self, w: WindowId) {
        self.session.owe();
        self.toplevels.dirty = true;
        if self.program_closed(w) {
            crate::startfail::closed(w);
        }
        let was_focused = self.focused == Some(w);
        self.cancel_interaction_for(w);
        self.end_task_press_for(w);
        self.focus_order.retain(|p| *p != w);
        let launch = self.win_mut(w).and_then(|x| x.launch.take());
        if self.focused == Some(w) {
            self.note_handover(w);
            self.focused = None;
            self.x11_focus_gone(w);
            if let Some(l) = launch {
                let l = crate::mapfocus::Launch { closed: true, ..l };
                crate::mapfocus::give_back(l, self.turns.count());
            }
        }
        if self.hot_frame == Some(w) {
            self.hot_frame = None;
        }
        self.keyring_grant.forget(w);
        self.shown_desktops.forget(w);
        if let Some(win) = self.win_mut(w) {
            win.hot = None;
            win.glow = Default::default();
        }
        self.fading_frames.retain(|p| *p != w);
        self.forget_task_window(w);
        self.close_window_menu_for(w);
        self.switcher_forget(crate::switcherview::Entry::Window(w));
        self.withdraw_toplevel(w);
        crate::taskpreview::window_gone(self, w);
        crate::miniview::forget_window(self, w);
        crate::snappickerview::forget_window(self, w);
        crate::snapbarview::forget_window(self, w);
        crate::peek::forget_window(self, w);
        self.forget_tabs(w, was_focused);
        // The next tab took its zone.
        self.wm.snap.forget_window(w);
        self.session.restoring.forget(w);
        // The window is mid-teardown, still in the scene: the overview
        // drops it once the loop is idle.
        if self.overview.view.is_some() {
            self.handle.insert_idle(|state| state.overview_refresh());
        }
    }

    pub fn unmap_window(&mut self, w: WindowId) {
        self.redraw_changed(|s| s.hold_taskbars(|s| s.unmap(w)));
    }

    fn unmap(&mut self, w: WindowId) {
        crate::sessionend::keep_if_signal_pending(self);
        self.session.owe();
        // Before anything hides it: its still is taken as it shows.
        self.window_closing(w);
        let was_front = self.is_front_prompt(w);
        let was_focused = self.keyed_window() == Some(w);
        let was_back = self.bar_returns_to(w);
        let frame = self.leaving_frame(w);
        let departing = frame.and_then(|f| self.departure(w, f));
        if let Some(win) = self.win_mut(w) {
            win.last_frame = frame;
            win.close_asked = None;
            win.may_ask_inside = false;
        }
        self.remember_window(w, true);
        let over = self.win(w).and_then(|x| x.over_dialog);
        let parks = was_focused && self.cuts_password(w);
        let next = (!parks).then(|| self.next_after(w, was_focused || was_back)).flatten();
        self.forget_window(w);
        self.reset_state(w);
        self.carry_unmapped(w);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.mapped = false;
        win.waits = false;
        win.held = None;
        win.behind = false;
        win.keyboard_seq = None;
        win.activate_on_map = None;
        let tree = win.tree;
        self.scene.set_enabled(tree, false);
        let owned = !self.owned_by(w).is_empty();
        crate::idle::inhibition_changed(self);
        self.refresh_owned();
        // Windows it hid as a minimized owner show on their own.
        if owned {
            self.desktops_changed();
        }
        if parks {
            self.park_keyboard(w);
        } else if was_front && self.next_prompt(was_focused) {
        } else if was_focused {
            self.focus_after(w, over);
        } else if was_back {
            self.bar_back_left(over);
        }
        self.show_next(next);
        let heir = self.focused;
        if let Some(l) = (self.win_mut(w)).and_then(|x| x.last_frame.as_mut()) {
            l.heir = heir;
        }
        if let Some(d) = departing {
            self.departed(d, heir);
        }
        self.redraw_taskbars();
    }

    /// The client size window `w`, mapping with frame `total` larger than `area` (for xdg, the
    /// configure bounds it may pass over), is asked down to within its limits, and the frame it
    /// is placed at: the ask's, held to the minimum the client declared. None when it fits, is
    /// maximized, full screen or fixed, or its limits keep its size.
    fn first_fit(
        &self,
        w: WindowId,
        total: (i32, i32),
        area: Rect,
    ) -> Option<((i32, i32), (i32, i32))> {
        let win = (self.win(w)).filter(|x| !x.maximized && !x.fullscreen && x.is_resizable())?;
        let fit = fit_size(total, area);
        if fit == total {
            return None;
        }
        let m = &self.config.theme.metrics;
        let chrome = win.chrome();
        let client = FrameGeometry::client_size_for_total(m, fit.0, fit.1, false, chrome);
        let most = super::area_client(m, area, chrome);
        let client = crate::snap::commit_size(client, win.limits_within(most));
        let held = crate::snap::commit_size(client, win.size_limits());
        let frame = (total.0 - win.client_w + held.0, total.1 - win.client_h + held.1);
        (client != (win.client_w, win.client_h)).then_some((client, frame))
    }

    /// The work area, less `w`'s own shadow, of the output under the centre of frame `r`; None
    /// when the centre is on no output.
    pub(crate) fn work_area_under(&self, w: WindowId, r: Rect) -> Option<Rect> {
        if !self.centre_on_an_output(r) {
            return None;
        }
        let under = self.output_at(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        let area = self.usable_area(under.as_ref());
        Some(self.win(w).map_or(area, |x| x.with_shadow(area)))
    }

    /// Ask X11 window `w`, which mapped past its work area before its program set its size
    /// hints, to fit the work area under it now that they came, as [`State::first_fit`] does at
    /// map, and hold it inside the area. A snapped window, or one the user is moving, is left.
    pub(crate) fn fit_hinted(&mut self, w: WindowId) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if !std::mem::take(&mut win.fit_on_hints) || win.snapped.is_some() {
            return;
        }
        let r = win.frame_rect();
        if self.interaction.acts_on(w) {
            return;
        }
        let Some(area) = self.work_area_under(w, r) else {
            return;
        };
        let Some(((cw, ch), frame)) = self.first_fit(w, (r.width, r.height), area) else {
            return;
        };
        let (x, y) = keep_inside((r.x, r.y), frame, area);
        if (x, y) != (r.x, r.y) {
            self.move_to(w, x, y);
        }
        self.request_size(w, cw, ch);
    }

    /// Whether `w` maps maximized or full screen: `want`'s state, else the client's pre-map ask.
    fn maps_filling(&self, w: WindowId, want: Option<&Want>) -> bool {
        if let Some(s) = want.and_then(|x| x.state) {
            return matches!(s, WindowState::Maximized | WindowState::Fullscreen);
        }
        self.win(w).is_some_and(|x| match &x.kind {
            Kind::Xdg(t) => t.with_pending_state(|s| {
                s.states.contains(xdg_toplevel::State::Maximized)
                    || s.states.contains(xdg_toplevel::State::Fullscreen)
            }),
            Kind::X11(x) => x.is_maximized() || x.is_fullscreen(),
        })
    }

    /// How `w` leaves now: its frame, whether it has the keyboard, and the user's turns.
    fn leaving_frame(&self, w: WindowId) -> Option<LastFrame> {
        let win = self.win(w)?;
        Some(LastFrame {
            normal: win.user_normal_frame(),
            maximized: win.maximized,
            fullscreen: win.fullscreen,
            focused: self.focused == Some(w),
            turns: self.turns.mark(),
            heir: None,
            at: std::time::Instant::now(),
        })
    }

    /// `w` leaving as `frame`, for the window its program makes again in its place. A box or prompt
    /// leaves none: it closes once answered, and the next may be for another program.
    fn departure(&self, w: WindowId, frame: LastFrame) -> Option<Departure> {
        let win = (self.win(w).filter(|_| self.owner(w).is_none()))
            .filter(|x| !x.asks && !x.is_modal() && x.dialog_tag == DialogTag::None)?;
        Some(Departure {
            window: w,
            drawer: self.drawer(w)?,
            app_id: win.app_id(),
            title: win.title(),
            frame,
        })
    }

    /// Records `d` once the keyboard has fallen to `fallback`.
    fn departed(&mut self, mut d: Departure, fallback: Option<WindowId>) {
        d.frame.heir = fallback;
        crate::mapfocus::depart(&mut self.departures, d);
    }

    /// The departure `w`, mapping, comes back as: its own, which it drops, or on its first map one
    /// whose window it is made again in place of ([`mapfocus::take_heir`]).
    fn come_back(&mut self, w: WindowId, first: bool) -> Option<LastFrame> {
        self.departures.retain(|d| d.window != w);
        if !first {
            return None;
        }
        let win = self.win(w)?;
        let (drawer, app_id, title) = (self.drawer(w)?, win.app_id(), win.title());
        let d = crate::mapfocus::take_heir(&mut self.departures, drawer, &app_id, &title)?;
        log::info!("window {w:?} is {:?} made again", d.window);
        Some(d.frame)
    }

    /// Focused `w`, leaving, puts next in `focus_order` a window held under it, unless the user
    /// turned elsewhere since, else its shown owner.
    fn owner_next(&mut self, w: WindowId) {
        let chain = self.with_owners(w);
        let next = (self.focus_order.iter().rev())
            .filter(|p| !chain.contains(p))
            .find_map(|&p| self.win(p).filter(|x| !x.waits));
        if let Some(held) = next.filter(|x| x.held == Some(w)).map(|x| x.id) {
            self.queue_focus(held, Some(w));
        } else if let Some(o) = self.owner(w).filter(|&o| self.shown_here(o)) {
            self.queue_chain(&[w, o]);
        }
    }

    /// The window that a session end shows once `w`, `focused` or in front without the keyboard,
    /// left.
    fn next_after(&mut self, w: WindowId, focused: bool) -> Option<WindowId> {
        if focused {
            self.owner_next(w);
        }
        let (next, keys) = crate::sessionend::next_question(self, w)
            .filter(|_| focused || self.lies_in_front(w))?;
        if keys {
            self.queue_focus(next, Some(w));
        }
        let up = keys || crate::sessionend::is_question(self, next);
        let x = self.win_mut(next)?;
        x.behind &= !up;
        x.mapped_at = Some(std::time::Instant::now());
        Some(next)
    }

    /// Brings `next` ([`State::next_after`]) in front: a question over the window that has the
    /// keyboard in its place, a whole window only while none has it, as it would hide that one.
    fn show_next(&mut self, next: Option<WindowId>) {
        if let Some(w) = next.filter(|&w| self.focused != Some(w)) {
            match crate::sessionend::is_question(self, w) {
                true => self.map_on_top_unfocused(w),
                false if self.focused.is_none() => self.raise_over_focus(w),
                false => {}
            }
        }
    }

    /// Whether `w`, leaving, goes under a password being typed. A foreign prompt does not say what
    /// its field holds, so [`Turns::unsent`](crate::activation::Turns::unsent) decides.
    fn cuts_password(&self, w: WindowId) -> bool {
        let half_typed = || {
            let client = self.win(w).and_then(|x| x.wl_client());
            (self.turns.unsent()).is_some_and(|u| client.is_none_or(|c| c.id() == *u))
        };
        self.keyring_grant.closed == Some(w)
            || self.is_foreign_prompt(w) && half_typed()
            || (self.win(w).filter(|x| x.asks && x.password))
                .is_some_and(|x| x.withdrawn || self.connected_pid(w).is_none())
    }

    /// After `w` cut a password off ([`State::cuts_password`]), its rest goes nowhere. A prompt
    /// that waited behind it stays in view without the keyboard, and the location prompt opens so.
    fn park_keyboard(&mut self, w: WindowId) {
        log::info!("the keyboard goes nowhere after the password box {w:?}");
        self.keys_nowhere = true;
        for x in &mut self.windows {
            x.waits = false;
        }
        self.enter_keyboard(None);
        self.restack();
        if !self.desktop_locked() {
            self.raise_held(false);
        }
    }

    /// The focus after `w`, which stood `over` a dialog (`Window::over_dialog`), left it: that
    /// dialog, or what stands over it still, else the session end's box, else the top window.
    fn focus_after(&mut self, w: WindowId, over: Option<u64>) {
        let dialog = over.and_then(|id| self.dialog_index(id));
        match dialog.or_else(|| crate::sessionend::box_after(self, w)) {
            Some(i) => self.raise_dialog(i),
            None => self.focus_top(),
        }
    }

    pub fn destroy_window(&mut self, w: WindowId) {
        self.redraw_changed(|s| s.hold_taskbars(|s| s.destroy(w)));
    }

    fn destroy(&mut self, w: WindowId) {
        crate::sessionend::keep_if_signal_pending(self);
        // A window closing without the keyboard leaves it where it is: under the taskbar's keys,
        // Start, a menu or the desktop.
        let front = self.is_front_prompt(w);
        let focused = self.keyed_window() == Some(w);
        let back = self.bar_returns_to(w);
        let departing = (self.win(w).filter(|x| x.mapped && !x.override_redirect))
            .and_then(|_| self.leaving_frame(w))
            .and_then(|f| self.departure(w, f));
        if self.win(w).is_some_and(|x| x.mapped) {
            self.remember_window(w, true);
            self.window_closing(w);
        }
        self.finish_window_anim(w);
        let over = (self.win(w).filter(|_| focused || back)).and_then(|x| x.over_dialog);
        let parks = focused && self.cuts_password(w);
        let next = (!parks).then(|| self.next_after(w, focused || back)).flatten();
        self.forget_window(w);
        let owned = !self.owned_by(w).is_empty();
        if let Some(i) = self.windows.iter().position(|x| x.id == w) {
            let win = self.windows.remove(i);
            self.scene.destroy(win.tree);
        }
        crate::idle::inhibition_changed(self);
        self.refresh_owned();
        // Windows it hid as a minimized owner show on their own.
        if owned {
            self.desktops_changed();
        }
        self.close_ended_programs();
        if parks {
            self.park_keyboard(w);
        } else if front && self.next_prompt(focused) {
        } else if focused {
            self.focus_after(w, over);
        } else if back {
            self.bar_back_left(over);
        }
        self.show_next(next);
        if let Some(d) = departing {
            self.departed(d, self.focused);
        }
        self.redraw_taskbars();
    }

    pub fn cancel_interaction_for(&mut self, w: WindowId) {
        let involved = self.interaction.acts_on(w);
        if involved && self.win(w).is_some_and(|x| x.mapped) {
            self.settle_resize();
        }
        if let (true, Interaction::Resize { window, keyboard, .. }) = (involved, self.interaction) {
            self.set_resizing(window, false);
            // Settled before the caller snaps, sizes or closes `w`, so the next size starts clean.
            if keyboard.is_some() {
                self.cancel_group_resize();
            } else {
                self.end_group_resize();
            }
        }
        if involved {
            self.interaction = Interaction::Idle;
            self.hide_snap_outline();
        }
        if let Some(win) = self.win_mut(w) {
            win.pressed = None;
            win.resize_anchor = None;
            win.drop_spanned_way();
        }
        crate::input::caption_cancelled(&mut self.caption_clicks, w);
    }
}

impl Window {
    /// Update capabilities; returns whether they changed, or None if the initial configure is still
    /// to be sent.
    pub(super) fn send_capabilities(&mut self) -> Option<bool> {
        let Kind::Xdg(toplevel) = &self.kind else {
            return Some(false);
        };
        let caps = (self.can_minimize(), self.can_maximize());
        // Resending on every commit risks a configure / ack / commit loop.
        let caps_changed = self.wm_caps != Some(caps);
        if caps_changed {
            toplevel.with_pending_state(|s| {
                s.capabilities.unset(xdg_toplevel::WmCapabilities::Minimize);
                s.capabilities.unset(xdg_toplevel::WmCapabilities::Maximize);
                if caps.0 {
                    s.capabilities.set(xdg_toplevel::WmCapabilities::Minimize);
                }
                if caps.1 {
                    s.capabilities.set(xdg_toplevel::WmCapabilities::Maximize);
                }
            });
        }
        self.wm_caps = Some(caps);
        toplevel.is_initial_configure_sent().then_some(caps_changed)
    }
}
