//! Making, syncing and sizing the main window, child windows and the flyout.

use crate::hands::LIFE;
use crate::reply::{by_reprise, spawn_handing, spawn_reported};
use crate::runloop::NoEvents;
use crate::sizing::{Fit, bounded, opening_size, sane_side, sane_size};
use crate::wire;
use crate::{
    Caption, Child, Event, Flyout, FlyoutPoint, Host, MAIN, MIN_SIZE, Scaling, Shell, Slot, WinId,
    access,
};
use reprisebus::instance::Handoff;
use reprisefs::apps::AppId;
use reprisekit::cues::Cues;
use reprisekit::raster::Canvas;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::csd_frame::WindowState;
use smithay_client_toolkit::reexports::protocols::wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibitor_v1;
use smithay_client_toolkit::reexports::protocols::xdg::{
    dialog::v1::client::{xdg_dialog_v1, xdg_wm_dialog_v1},
    foreign::{
        zv1::client::zxdg_imported_v1,
        zv2::client::{zxdg_exported_v2, zxdg_imported_v2},
    },
    shell::client::xdg_toplevel,
    toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1,
    toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1,
};
use smithay_client_toolkit::{
    activation::{ActivationHandler, RequestData},
    dispatch2::Dispatch2,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        xdg::window::{DecorationMode, Window, WindowConfigure, WindowDecorations, WindowHandler},
    },
};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Instant;
use wayland_client::{Connection, QueueHandle, protocol::wl_output};

/// Whether [`Host::start`] and [`Host::hand`] ask for a token: also for a start through Reprise
/// ([`by_reprise`]), which falls back to it when Reprise does not take the start.
pub(crate) fn asks_token(activation: bool, seat: bool, exit: bool) -> bool {
    activation && seat && !exit
}

/// What an xdg-activation token is asked for; `new_token` carries it out.
pub(crate) enum TokenFor {
    /// Present it for this window ([`Host::raise`]).
    Raise(WinId),
    Start(Starting),
    /// Give it to the program as the `Event::Handoff` [`Host::hand`] queued under this id.
    Hand(u64),
}

/// A start [`Host::start`] waits on a token for.
pub(crate) struct Starting {
    win: WinId,
    argv: Vec<OsString>,
    dir: Option<PathBuf>,
    app: Option<AppId>,
    /// Asked for after a key.
    by_key: bool,
}

impl Host {
    /// Ask for a token on the last input for the keyboard's window, else for window `id` (a drop
    /// target the compositor trusts for a moment), which `new_token` presents for window `id`.
    pub(crate) fn raise(&self, id: WinId) {
        self.request_token(id, TokenFor::Raise(id));
    }

    /// Runs `argv` in `app`'s scope with a token asked for as [`Host::raise`] does, through
    /// Reprise first ([`crate::reply::by_reprise`]); a start there or in `dir` that fails tells `win`.
    pub(crate) fn start(
        &self,
        win: WinId,
        argv: Vec<OsString>,
        dir: Option<PathBuf>,
        app: Option<AppId>,
    ) {
        let start = Starting {
            win,
            argv,
            dir,
            app,
            by_key: self.key_last,
        };
        if asks_token(self.activation.is_some(), self.seat.is_some(), self.exit) {
            self.request_token(win, TokenFor::Start(start));
        } else {
            self.spawn_from(start, None);
        }
    }

    fn spawn_from(&self, start: Starting, token: Option<String>) {
        let Starting {
            win,
            argv,
            dir,
            app,
            by_key,
        } = start;
        let handoff = Handoff { token, by_key };
        // A quitting program's exit would end the thread before the child starts.
        if self.exit || dir.is_none() && !by_reprise() {
            let argv = reprisefs::scope::in_scope(&argv, app.as_ref());
            return spawn_handing(&argv, dir.as_deref(), &handoff);
        }
        let own = AppId::new(&self.app.app_id());
        let done = self.portal_done.clone();
        spawn_reported(argv, dir, [app, own], handoff, move |title, text| {
            let _ = done.send(Box::new(move |host: &mut Host| {
                let live: Vec<_> = host.slots.iter().map(|s| (s.id, s.parent)).collect();
                match failure_window(win, host.focus_last, &live) {
                    Some(win) => host.deliver(win, Event::StartFailed { title, text }),
                    None => log::warn!("no window left to show {title}: {text}"),
                }
            }));
        });
    }

    /// Ask for a token as [`Host::start`] does for window `win`, for the program to hand on: it
    /// arrives as `Event::Handoff`, after those asked before it ([`crate::hands`]). Tokenless
    /// where `start` spawns tokenless.
    pub(crate) fn hand(&mut self, win: WinId) {
        let now = Instant::now();
        if !asks_token(self.activation.is_some(), self.seat.is_some(), self.exit) {
            return self.hands.tokenless(self.key_last, now);
        }
        let id = self.hands.ask(self.key_last, now);
        self.request_token(win, TokenFor::Hand(id));
        let _ = self.loop_handle.insert_source(
            Timer::from_duration(LIFE),
            |deadline, _, host: &mut Host| {
                host.hands.expire(deadline);
                host.give_hands();
                TimeoutAction::Drop
            },
        );
    }

    /// Gives the program each handoff no longer pending, oldest first, up to one still pending.
    pub(crate) fn give_hands(&mut self) {
        while let Some(handoff) = self.hands.pop() {
            self.deliver(MAIN, Event::Handoff(handoff));
        }
    }

    /// Exports the main window through xdg-foreign once, for a child process to open over; the
    /// handle lands in [`Ctx::main_handle`](crate::Ctx::main_handle).
    pub(crate) fn export_main(&mut self) {
        if self.main_export.is_some() {
            return;
        }
        let main = self.slots.iter().find(|s| s.id == MAIN);
        let (Some(exporter), Some(main)) = (&self.exporter_v2, main) else {
            return;
        };
        let surface = main.window.wl_surface();
        self.main_export = Some(exporter.export_toplevel(surface, &self.qh, MainExport));
    }

    fn request_token(&self, id: WinId, udata: TokenFor) {
        let (Some(activation), Some(seat)) = (&self.activation, &self.seat) else {
            return;
        };
        let slot = |w: WinId| self.slots.iter().find(|s| s.id == w);
        let surface = (self.focus.and_then(slot))
            .or_else(|| slot(id))
            .map(|s| s.window.wl_surface().clone());
        activation.request_token(
            &self.qh,
            RequestData {
                app_id: Some(wire::text(&self.app.app_id()).to_owned()),
                seat_and_serial: Some((seat.clone(), self.last_serial)),
                surface,
                udata,
            },
        );
    }

    /// Sends window `id`'s xdg-toplevel-tag where [`retag`] has one, and before its first commit
    /// (no `was`) its xdg-toplevel-icon.
    fn send_tag(&mut self, window: &Window, id: WinId, caption: Caption, was: Option<Tagged>) {
        let password = self.app.takes_password(id);
        let own = || {
            let tag = match self.tag_of(id, caption) {
                "" if matches!(caption, Caption::Window | Caption::None) => {
                    self.app.place_tag(id).unwrap_or_default()
                }
                tag => tag.to_string(),
            };
            match self.app.asked_by(id) {
                Some(asker) => asker.onto(&tag),
                None => tag,
            }
        };
        if let Some(tag) = retag(was, Tagged { caption, password }, own) {
            send_tag(self.tag_manager.as_ref(), window, &tag);
        }
        if was.is_none()
            && let Some(name) = self.app.window_icon(id)
        {
            send_icon(self.icon_manager.as_ref(), &self.qh, window, Some(name));
        }
    }

    /// Window `id`'s xdg-toplevel-tag: `device-prompt` for a
    /// [`crate::Extended::device_prompt`], else its caption's, or `file-dialog` for a file dialog
    /// with a plain caption, whose size and place the compositor hands the next one.
    pub(crate) fn tag_of(&mut self, id: WinId, caption: Caption) -> &'static str {
        if self.app.device_prompt(id) {
            return "device-prompt";
        }
        if self.app.tool_window(id) {
            return "tool-window";
        }
        match caption {
            Caption::Window if self.app.drop_file_dialog(id).is_some() => "file-dialog",
            Caption::Window | Caption::None => "",
            Caption::Prompt => "prompt",
            Caption::Help => "help-dialog",
            Caption::Fixed => "fixed-dialog",
        }
    }

    /// Make `window` the child of the foreign `handle`, and modal to it
    /// when the program asks. Runs before the window's first commit, so
    /// it maps already centred on its owner. None when the compositor has
    /// no importer or `handle` is over [`wire::TEXT_MAX`]; the window then stays ownerless.
    fn import_parent(&self, handle: &str, window: &Window) -> Option<Foreign> {
        if handle.len() > wire::TEXT_MAX {
            log::warn!("a {}-byte parent handle is not imported", handle.len());
            return None;
        }
        let surface = window.wl_surface();
        let imported = if let Some(v2) = &self.importer_v2 {
            let i = v2.import_toplevel(handle.to_string(), &self.qh, ForeignParent);
            i.set_parent_of(surface);
            Imported::V2(i)
        } else if let Some(v1) = &self.importer_v1 {
            let i = v1.import(handle.to_string(), &self.qh, ForeignParent);
            i.set_parent_of(surface);
            Imported::V1(i)
        } else {
            log::warn!("no xdg-foreign importer; the window stays ownerless");
            return None;
        };
        let dialog = if self.app.modal() {
            self.wm_dialog.as_ref().map(|d| {
                let x = d.get_xdg_dialog(window.xdg_toplevel(), &self.qh, NoEvents);
                x.set_modal();
                x
            })
        } else {
            None
        };
        Some(Foreign { imported, dialog })
    }

    fn new_slot(
        &self,
        id: WinId,
        window: Shell,
        scaling: Scaling,
        title: String,
        size: (i32, i32),
        caption: Caption,
    ) -> Slot {
        Slot {
            id,
            window,
            scaling,
            buffers: [None, None],
            attached: 0,
            stale: [None, None],
            pool: None,
            canvas: Canvas::new(0, 0),
            title,
            size,
            flyout: None,
            maximized: false,
            asked: (None, None),
            own: false,
            left: None,
            given: None,
            text: self.ctx.text_size,
            bounds: None,
            wanted: size,
            sheet: None,
            picked: size,
            held: (true, true),
            stated: false,
            declared: None,
            activation: crate::Activation::NEW,
            suspended: false,
            fullscreen: false,
            configured: false,
            dirty: true,
            changed: Default::default(),
            outputs: Vec::new(),
            frame_pending: false,
            motion: Default::default(),
            mapped: false,
            modal: false,
            fixed: false,
            dialog: None,
            caption,
            password: false,
            access: access::SlotAccess::new(id, self.a11y_bus.then_some(&self.a11y)),
            glass: None,
            blur: Vec::new(),
            opaque: Default::default(),
            layer: None,
            layer_failed: None,
            cues: Cues::opened(self.key_last),
            parent: None,
            spot: None,
            blink: Default::default(),
            tip: None,
            sides: Default::default(),
            tip_waits: false,
            offered: None,
            reopen: None,
            bare: false,
            icon: self.app.window_icon(id),
        }
    }

    fn make_main(&mut self) {
        let ((w, h), min) = opening_size(&*self.app);
        let surface = self.compositor.create_surface(&self.qh);
        let scaling = self.scaling(&surface);
        let caption = self.app.caption(MAIN);
        let window = self
            .xdg_shell
            .create_window(surface, decorations(caption), &self.qh);
        let title = self.app.title();
        window.set_title(wire::text(&title));
        window.set_app_id(wire::text(&self.app.app_id()));
        window.set_min_size(Some((min.0 as u32, min.1 as u32)));
        if self.app.fixed() {
            window.set_max_size(Some((w as u32, h as u32)));
        }
        if let Some(handle) = self.app.foreign_parent() {
            self.foreign = self.import_parent(&handle, &window);
        }
        self.send_tag(&window, MAIN, caption, None);
        let reopen = self.app.reopen(MAIN);
        if reopen.is_some() {
            send_reopen(self.reopen_manager.as_ref(), &window, reopen.as_deref());
        }
        let bare = self.ask_bare_caption(&window, MAIN);
        window.commit();
        let mut slot = self.new_slot(
            MAIN,
            Shell::Toplevel(window),
            scaling,
            title,
            (w, h),
            caption,
        );
        slot.reopen = reopen;
        slot.bare = bare;
        self.slots.insert(0, slot);
    }

    pub(crate) fn sync_main(&mut self) {
        let have = self.slots.iter().any(|s| s.id == MAIN);
        match main_wanted(self.app.hidden(), have) {
            Some(true) => self.make_main(),
            Some(false) => {
                // A toplevel must not be anyone's parent when destroyed.
                for s in self.slots.iter_mut().filter(|s| s.parent == Some(MAIN)) {
                    if let Some(w) = s.window.toplevel() {
                        w.xdg_toplevel().set_parent(None);
                        w.commit();
                    }
                    s.parent = None;
                }
                if self.focus == Some(MAIN) {
                    self.focus = None;
                }
                self.foreign = None;
                if let Some(export) = self.main_export.take() {
                    export.destroy();
                }
                if let Some(awake) = self.awake.take() {
                    awake.destroy();
                }
                self.ctx.main_handle = None;
                self.drop_menus(|w| w != MAIN);
                self.slots.retain(|s| s.id != MAIN);
            }
            None => {}
        }
    }

    /// Window `id`'s min and max client size as the program asks for them now: a fixed window
    /// pinned at its program's pick, a resizable one held at its minimum. Both stay inside the
    /// bounds.
    pub(crate) fn limits(&self, id: WinId) -> Option<Limits> {
        let s = self.slots.iter().find(|s| s.id == id)?;
        let (min, max) = if id == MAIN {
            if self.app.fixed() {
                (s.picked, Some(s.picked))
            } else {
                (self.app.min_size(MAIN).map_or(MIN_SIZE, sane_size), None)
            }
        } else {
            let c = self.children().into_iter().find(|c| c.id == id)?;
            let size = self.child_size(&c);
            match c.fixed {
                true => (size, Some(size)),
                false => (self.app.min_size(id).map_or(size, sane_size), None),
            }
        };
        Some((bounded(min, s.bounds), max.map(|m| bounded(m, s.bounds))))
    }

    /// The size window `id`'s program picks for it now: a fixed main window's last pick, a
    /// resizable one's opening size, a child's [`Host::child_size`].
    fn natural(&self, id: WinId) -> Option<(i32, i32)> {
        if id == MAIN {
            if self.app.fixed() {
                return self.slots.iter().find(|s| s.id == MAIN).map(|s| s.picked);
            }
            return Some(opening_size(&*self.app).0);
        }
        let c = self.children().into_iter().find(|c| c.id == id)?;
        Some(self.child_size(&c))
    }

    /// Window `id` heard `bounds`: the fixed children lay out again when the least width or height
    /// their bounds leave changed ([`crate::set_dialog_room`]), so a box is cut before it first
    /// shows.
    fn fit_boxes(&mut self, id: WinId, bounds: Option<(i32, i32)>) {
        let least = (self.slots.iter())
            .filter(|s| s.fixed)
            .filter_map(|s| match s.id == id {
                true => bounds.or(s.bounds),
                false => s.bounds,
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)));
        if least.is_some() && crate::look::set_dialog_room(least) {
            self.sync_children();
        }
    }

    /// Child `c`'s client size: what a property sheet in it asked for, else its [`Child::size`].
    fn child_size(&self, c: &Child) -> (i32, i32) {
        let sheet = self
            .slots
            .iter()
            .find(|s| s.id == c.id)
            .and_then(|s| s.sheet);
        sane_size(sheet.unwrap_or(c.size))
    }

    /// Fit window `id` to what its program asks now, after that changed (the text size, a
    /// child's size), by [`Fit::refitted`]. The compositor keeps its top-left; a maximized
    /// window keeps the screen's size. A window that changed size hears `Event::Resized`; true
    /// when it did.
    pub(crate) fn refit(&mut self, id: WinId) -> bool {
        let Some((min, max)) = self.limits(id) else {
            return false;
        };
        self.declare_limits(id);
        let natural = self.natural(id);
        let text = self.ctx.text_size;
        let Some(s) = self.slot_mut(id) else {
            return false;
        };
        if s.maximized {
            return false;
        }
        let fit = s.fit().refitted(min, max, natural, text);
        let resized = fit.size != s.size;
        s.set_fit(fit);
        if !resized {
            return false;
        }
        s.buffers = [None, None];
        s.pool = None;
        s.dirty = true;
        self.send(id, Event::Resized);
        true
    }

    /// Tell the compositor window `id`'s [`Host::limits`].
    fn declare_limits(&mut self, id: WinId) {
        let Some((min, max)) = self.limits(id) else {
            return;
        };
        let Some(s) = self.slot_mut(id) else {
            return;
        };
        s.declared = Some((min, max));
        let Some(w) = s.window.toplevel() else {
            return;
        };
        w.set_min_size(Some((min.0 as u32, min.1 as u32)));
        if let Some(max) = max {
            w.set_max_size(Some((max.0 as u32, max.1 as u32)));
        }
    }

    pub(crate) fn sync_children(&mut self) {
        let before = self.gates();
        let open: Vec<WinId> = self.slots.iter().map(|s| s.id).collect();
        self.sync_child_windows();
        for win in crate::deliver::newly_covered(&before, &self.gates()) {
            self.cover(win);
        }
        let now: Vec<WinId> = self.slots.iter().map(|s| s.id).collect();
        // Past the gate: a newer box elsewhere in the root must not keep this one up.
        for win in crate::deliver::orphaned(&open, &now, |w| self.parent_of(w)) {
            self.deliver(win, Event::CloseRequest);
        }
    }

    fn sync_child_windows(&mut self) {
        // `MAIN` is the host's: a `Child` claiming that id is dropped
        // here, so it can never retitle the main window or make it modal.
        let want: Vec<Child> = self
            .children()
            .into_iter()
            .filter(|c| c.id != MAIN)
            .collect();
        let have: Vec<WinId> = self
            .slots
            .iter()
            .filter(|s| s.id != MAIN && s.window.toplevel().is_some())
            .map(|s| s.id)
            .collect();
        let refs: Vec<&Child> = want.iter().collect();
        let (drop, make) = reconcile(&have, &refs);
        if self.focus.is_some_and(|f| drop.contains(&f)) {
            self.focus = None;
        }
        // A toplevel must not be anyone's parent when destroyed.
        for s in self.slots.iter_mut() {
            if s.parent.is_some_and(|p| drop.contains(&p)) {
                if let Some(w) = s.window.toplevel() {
                    w.xdg_toplevel().set_parent(None);
                    w.commit();
                }
                s.parent = None;
            }
        }
        self.drop_menus(|w| w == MAIN || !drop.contains(&w));
        self.slots.retain(|s| s.id == MAIN || !drop.contains(&s.id));
        (self.ctx.tool_frames).retain(|(w, _)| !drop.contains(w));
        if !self.slots.iter().any(|s| s.fixed) {
            // The next box may open on another screen. While one stays up its size holds.
            crate::look::set_dialog_room(None);
        }
        let app_id = self.app.app_id();
        for i in make {
            let c = &want[i];
            // `reconcile` does not dedupe `want`; one surface per id.
            if self.slots.iter().any(|s| s.id == c.id) {
                continue;
            }
            let wanted = self.parent_of(c.id);
            let parent_slot = wanted.and_then(|p| self.slots.iter().find(|s| s.id == p));
            let (parent_id, parent) = match placement(wanted, parent_slot.map(|s| s.mapped)) {
                // xdg-shell drops a parent that is not mapped yet; `draw` calls back here once
                // it is.
                Placement::Wait => continue,
                Placement::Under(p) => (
                    Some(p),
                    parent_slot
                        .and_then(|s| s.window.toplevel())
                        .map(|w| w.xdg_toplevel().clone()),
                ),
                Placement::Alone => (None, None),
            };
            let size = sane_size(c.size);
            let surface = self.compositor.create_surface(&self.qh);
            let scaling = self.scaling(&surface);
            let caption = self.caption_of(c.id);
            let window = self
                .xdg_shell
                .create_window(surface, decorations(caption), &self.qh);
            window.set_title(wire::text(&c.title));
            window.set_app_id(wire::text(&app_id));
            let min = match c.fixed {
                true => size,
                false => self.app.min_size(c.id).map_or(size, sane_size),
            };
            window.set_min_size(Some((min.0 as u32, min.1 as u32)));
            if c.fixed {
                window.set_max_size(Some((size.0 as u32, size.1 as u32)));
            }
            window.xdg_toplevel().set_parent(parent.as_ref());
            let mut dialog = None;
            send_modal(
                self.wm_dialog.as_ref(),
                &self.qh,
                &mut dialog,
                &window,
                false,
                c.modal,
            );
            if wanted.is_none() {
                self.join_tabs(&window, c.id);
            }
            self.send_tag(&window, c.id, caption, None);
            let reopen = self.app.reopen(c.id);
            if reopen.is_some() {
                send_reopen(self.reopen_manager.as_ref(), &window, reopen.as_deref());
            }
            let bare = self.ask_bare_caption(&window, c.id);
            window.commit();
            let mut slot = self.new_slot(
                c.id,
                Shell::Toplevel(window),
                scaling,
                c.title.clone(),
                size,
                caption,
            );
            slot.modal = c.modal;
            slot.fixed = c.fixed;
            slot.dialog = dialog;
            slot.parent = parent_id;
            slot.reopen = reopen;
            slot.bare = bare;
            slot.password = self.app.takes_password(c.id);
            self.slots.push(slot);
        }
        let mut resized = Vec::new();
        for c in &want {
            self.reparent(c.id);
            let caption = self.caption_of(c.id);
            let password = self.app.takes_password(c.id);
            let tagged = (self.slots.iter().find(|s| s.id == c.id)).and_then(|s| {
                let (caption, password) = (s.caption, s.password);
                Some((s.window.toplevel()?.clone(), Tagged { caption, password }))
            });
            if let Some((w, was)) = tagged {
                self.send_tag(&w, c.id, caption, Some(was));
            }
            if let Some(s) = self.slots.iter_mut().find(|s| s.id == c.id) {
                if let Some(w) = s.window.toplevel() {
                    send_modal(
                        self.wm_dialog.as_ref(),
                        &self.qh,
                        &mut s.dialog,
                        w,
                        s.modal,
                        c.modal,
                    );
                }
                s.modal = c.modal;
                s.fixed = c.fixed;
                if s.wanted != sane_size(c.size) {
                    s.wanted = sane_size(c.size);
                    s.sheet = None;
                    resized.push(c.id);
                }
                if s.title != c.title
                    && let Some(w) = s.window.toplevel()
                {
                    s.title = c.title.clone();
                    w.set_title(wire::text(&c.title));
                }
                if s.caption != caption
                    && let Some(w) = s.window.toplevel()
                {
                    if (s.caption == Caption::None) != (caption == Caption::None) {
                        w.request_decoration_mode(Some(decoration_mode(caption)));
                    }
                    s.caption = caption;
                }
                s.password = password;
            }
        }
        for id in resized {
            self.refit(id);
        }
    }

    /// Move child `id` over the window [`Extended::parent`](crate::Extended::parent) names now, once that one
    /// is mapped.
    fn reparent(&mut self, id: WinId) {
        let want = self.parent_of(id);
        let Some(s) = self.slots.iter().find(|s| s.id == id) else {
            return;
        };
        let parent_slot = want.and_then(|p| self.slots.iter().find(|s| s.id == p));
        let Some(to) = reparent_to(s.parent, want, parent_slot.map(|s| s.mapped)) else {
            return;
        };
        let parent = parent_slot
            .filter(|_| to.is_some())
            .and_then(|s| s.window.toplevel())
            .map(|w| w.xdg_toplevel().clone());
        if let Some(w) = s.window.toplevel() {
            w.xdg_toplevel().set_parent(parent.as_ref());
            w.commit();
        }
        if let Some(s) = self.slot_mut(id) {
            s.parent = to;
        }
    }

    /// Ask for unparented child `id`'s new `window` to join its
    /// [`Extended::tab_with`](crate::Extended::tab_with) window's tab group, before its first commit.
    fn join_tabs(&self, window: &Window, id: WinId) {
        let leader = self
            .app
            .tab_with(id)
            .and_then(|l| self.slots.iter().find(|s| s.id == l))
            .and_then(|s| s.window.toplevel());
        if let (Some(tabs), Some(leader)) = (&self.tab_groups, leader) {
            tabs.join(window.xdg_toplevel(), leader.xdg_toplevel());
        }
    }

    /// Asks for the main window on top or not when [`Extended::on_top`](crate::Extended::on_top)
    /// differs from what the compositor has.
    pub(crate) fn sync_on_top(&mut self) {
        let Some(want) = self.app.on_top().filter(|&w| w != self.on_top) else {
            return;
        };
        let main = self.slots.iter().find(|s| s.id == MAIN);
        if let (Some(m), Some(w)) = (&self.on_top_manager, main.and_then(|s| s.window.toplevel())) {
            m.set(w.xdg_toplevel(), u32::from(want));
            self.on_top = want;
        }
    }

    /// Names each toplevel's [`Extended::reopen`](crate::Extended::reopen) argument where it
    /// differs from the one last sent.
    pub(crate) fn sync_reopen(&mut self) {
        for i in 0..self.slots.len() {
            let want = self.app.reopen(self.slots[i].id);
            let s = &self.slots[i];
            if want != s.reopen
                && let Some(w) = s.window.toplevel()
            {
                send_reopen(self.reopen_manager.as_ref(), w, want.as_deref());
                self.slots[i].reopen = want;
            }
        }
    }

    /// Asks for each toplevel's [`Extended::bare_caption`](crate::Extended::bare_caption) where
    /// it differs from the last ask.
    pub(crate) fn sync_bare_captions(&mut self) {
        for i in 0..self.slots.len() {
            let want = self.app.bare_caption(self.slots[i].id, &self.ctx.theme);
            let s = &self.slots[i];
            if want != s.bare
                && let Some(w) = s.window.toplevel()
            {
                send_bare(self.caption_manager.as_ref(), w, want);
                self.slots[i].bare = want;
            }
        }
    }

    /// A new toplevel's bare caption, asked before its first commit when the program wants one.
    fn ask_bare_caption(&self, window: &Window, id: WinId) -> bool {
        let bare = self.app.bare_caption(id, &self.ctx.theme);
        if bare {
            send_bare(self.caption_manager.as_ref(), window, true);
        }
        bare
    }

    pub(crate) fn sync_inhibitor(&mut self) {
        let want = self
            .app
            .shortcuts_inhibited()
            .filter(|w| self.slots.iter().any(|s| s.id == *w));
        if self.inhibitor.as_ref().map(|(w, _)| *w) == want {
            return;
        }
        if let Some((_, i)) = self.inhibitor.take() {
            i.destroy();
        }
        let (Some(win), Some(manager), Some(seat)) = (want, &self.inhibit_manager, &self.seat)
        else {
            return;
        };
        let Some(s) = self.slots.iter().find(|s| s.id == win) else {
            return;
        };
        let i = manager.inhibit_shortcuts(s.window.wl_surface(), seat, &self.qh, InhibitorOf(win));
        self.inhibitor = Some((win, i));
    }

    pub(crate) fn sync_awake(&mut self) {
        let want = self.app.keeps_awake();
        if want == self.awake.is_some() {
            return;
        }
        if let Some(i) = self.awake.take() {
            i.destroy();
            return;
        }
        let main = self.slots.iter().find(|s| s.id == MAIN);
        if let (Some(manager), Some(main)) = (&self.idle_manager, main) {
            let surface = main.window.wl_surface();
            self.awake = Some(manager.create_inhibitor(surface, &self.qh, NoEvents));
        }
    }

    pub(crate) fn sync_flyout(&mut self) {
        let have = self
            .slots
            .iter()
            .find(|s| s.window.toplevel().is_none())
            .map(|s| s.id);
        let (drop, make) = flyout_wanted(self.app.flyout(), have);
        if let Some(id) = drop {
            if self.focus == Some(id) {
                self.focus = None;
            }
            self.drop_menus(|w| w != id);
            self.slots.retain(|s| s.id != id);
        }
        if let Some(f) = make {
            self.make_flyout(f);
        }
    }

    fn make_flyout(&mut self, f: Flyout) {
        let Some(shell) = &self.layer_shell else {
            log::warn!("the compositor has no layer shell; the flyout cannot open");
            return;
        };
        let outputs: Vec<(wl_output::WlOutput, (i32, i32, i32, i32))> = self
            .output_state
            .outputs()
            .filter_map(|o| {
                let info = self.output_state.info(&o)?;
                let (x, y) = info.logical_position?;
                let (w, h) = info.logical_size?;
                Some((o, (x, y, w, h)))
            })
            .collect();
        let rects: Vec<_> = outputs.iter().map(|(_, r)| *r).collect();
        let (output, point) = FlyoutPoint::place(&rects, f.at);
        let output = output.map(|i| &outputs[i].0);
        let surface = self.compositor.create_surface(&self.qh);
        let scaling = self.scaling(&surface);
        let layer = shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(wire::text(&self.app.app_id())),
            output,
        );
        // The whole output, taskbar included, so a click anywhere else lands here.
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        let mut slot = self.new_slot(
            f.id,
            Shell::Layer(layer),
            scaling,
            f.title,
            (0, 0),
            Caption::Window,
        );
        slot.flyout = Some(point);
        slot.cues = flyout_cues(self.key_last, f.by_key);
        self.slots.push(slot);
    }

    fn configured(
        &mut self,
        id: WinId,
        (w, h): (i32, i32),
        maximized: bool,
        qh: &QueueHandle<Host>,
    ) {
        let Some(s) = self.slot_mut(id) else {
            return;
        };
        s.maximized = maximized;
        let first = !s.configured;
        let changed = (w, h) != s.size || first;
        if changed {
            s.size = (w, h);
            s.buffers = [None, None];
            s.pool = None;
        }
        s.configured = true;
        let toplevel = matches!(s.window, Shell::Toplevel(_));
        if first
            && toplevel
            && let (Some(token), Some(activation)) =
                (wire::token(self.start_token.take()), &self.activation)
            && let Some(s) = self.slots.iter().find(|s| s.id == id)
        {
            activation.activate::<Host>(s.window.wl_surface(), token);
        }
        if changed {
            self.send(id, Event::Resized);
        }
        self.draw(id, qh);
    }

    /// Resize window `win` from `edge` with the held left press.
    pub(crate) fn begin_resize(&mut self, win: WinId, edge: xdg_toplevel::ResizeEdge) {
        let Some(seat) = &self.seat else {
            return;
        };
        if let Some(w) = self
            .slots
            .iter()
            .find(|s| s.id == win)
            .and_then(|s| s.window.toplevel())
        {
            w.resize(seat, self.press_serial, edge);
        }
    }

    /// Move window `win` with the held left press.
    pub(crate) fn begin_move(&mut self, win: WinId) {
        let Some(seat) = &self.seat else {
            return;
        };
        if let Some(w) = self
            .slots
            .iter()
            .find(|s| s.id == win)
            .and_then(|s| s.window.toplevel())
        {
            w.move_(seat, self.press_serial);
        }
    }
}

/// The xdg-dialog request that takes a child window from modal `was` to `modal`: `Some(true)` is
/// `set_modal`, `Some(false)` `unset_modal`. A new window counts as not modal.
pub(crate) fn modality(was: bool, modal: bool) -> Option<bool> {
    (was != modal).then_some(modal)
}

/// Send child `window` its [`modality`] change, making its xdg-dialog object the first time it
/// turns modal, so the compositor keeps the box over the windows the host gates.
fn send_modal(
    wm: Option<&xdg_wm_dialog_v1::XdgWmDialogV1>,
    qh: &QueueHandle<Host>,
    dialog: &mut Option<xdg_dialog_v1::XdgDialogV1>,
    window: &Window,
    was: bool,
    modal: bool,
) {
    match modality(was, modal) {
        Some(true) => {
            if dialog.is_none() {
                *dialog = wm.map(|wm| wm.get_xdg_dialog(window.xdg_toplevel(), qh, NoEvents));
            }
            if let Some(d) = dialog {
                d.set_modal();
            }
        }
        Some(false) => {
            if let Some(d) = dialog {
                d.unset_modal();
            }
        }
        None => {}
    }
}

impl WindowHandler for Host {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        let Some(id) = self.slot_of(window.wl_surface()) else {
            return;
        };
        self.input(id, Event::CloseRequest);
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let Some(id) = self.slot_of(window.wl_surface()) else {
            return;
        };
        let asked = (
            configure.new_size.0.map(|v| sane_side(v.get().into())),
            configure.new_size.1.map(|v| sane_side(v.get().into())),
        );
        let bounds = configure
            .suggested_bounds
            .filter(|&(w, h)| w > 0 && h > 0)
            .map(|(w, h)| sane_size((w as i32, h as i32)));
        self.fit_boxes(id, bounds);
        let Some(s) = self.slot_mut(id) else {
            return;
        };
        let moved_bounds = bounds.is_some() && bounds != s.bounds;
        let stated = configure
            .state
            .intersects(WindowState::MAXIMIZED | WindowState::FULLSCREEN | WindowState::TILED);
        let fit = s
            .fit()
            .configured(asked, bounds, configure.is_resizing(), stated);
        let size = fit.size;
        s.set_fit(Fit {
            size: s.size,
            ..fit
        });
        if s.mapped {
            s.activation.configured(configure.is_activated());
        }
        let suspended = configure.state.contains(WindowState::SUSPENDED);
        let suspend_changed = std::mem::replace(&mut s.suspended, suspended) != suspended;
        let full = configure.is_fullscreen();
        let full_changed = std::mem::replace(&mut s.fullscreen, full) != full;
        if suspend_changed {
            self.send(id, Event::Suspended(suspended));
        }
        if full_changed && id == MAIN {
            self.send(id, Event::Fullscreen(full));
        }
        if moved_bounds {
            self.declare_limits(id);
        }
        self.configured(id, size, configure.is_maximized(), qh);
    }
}

impl LayerShellHandler for Host {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(id) = self.slot_of(layer.wl_surface()) {
            self.send(id, Event::CloseRequest);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(id) = self.slot_of(layer.wl_surface()) else {
            return;
        };
        let (w, h) = configure.new_size;
        let size = (sane_side(w.into()), sane_side(h.into()));
        self.configured(id, size, false, qh);
    }
}

/// A window's min client size and, for a fixed one, its max.
pub(crate) type Limits = ((i32, i32), Option<(i32, i32)>);

impl ActivationHandler for Host {
    type RequestUdata = TokenFor;
    fn new_token(&mut self, token: String, data: &RequestData<TokenFor>) {
        match &data.udata {
            TokenFor::Raise(id) => {
                let surface =
                    (self.slots.iter().find(|s| s.id == *id)).map(|s| s.window.wl_surface());
                if let (Some(surface), Some(activation)) = (surface, &self.activation) {
                    activation.activate::<Host>(surface, token);
                }
            }
            TokenFor::Start(start) => {
                let start = Starting {
                    argv: start.argv.clone(),
                    dir: start.dir.clone(),
                    app: start.app.clone(),
                    ..*start
                };
                self.spawn_from(start, Some(token));
            }
            TokenFor::Hand(id) => {
                self.hands.answer(*id, token);
                self.give_hands();
            }
        }
    }
}

pub(crate) fn decorations(caption: Caption) -> WindowDecorations {
    match caption {
        Caption::None => WindowDecorations::RequestClient,
        _ => WindowDecorations::RequestServer,
    }
}

pub(crate) fn decoration_mode(caption: Caption) -> DecorationMode {
    match caption {
        Caption::None => DecorationMode::Client,
        _ => DecorationMode::Server,
    }
}

/// Name `window`'s session-restore argument, or none; one over [`wire::TEXT_MAX`] names none,
/// as a cut one would open something else.
fn send_reopen(
    manager: Option<&crate::reopen::reprise_reopen_v1::RepriseReopenV1>,
    window: &Window,
    arg: Option<&str>,
) {
    if let Some(m) = manager {
        let arg = arg.filter(|a| a.len() <= wire::TEXT_MAX);
        m.set(window.xdg_toplevel(), arg.map(String::from));
    }
}

fn send_bare(
    manager: Option<&crate::caption::reprise_caption_v1::RepriseCaptionV1>,
    window: &Window,
    bare: bool,
) {
    use crate::caption::reprise_caption_v1::Style;
    if let Some(m) = manager {
        m.set(
            window.xdg_toplevel(),
            if bare { Style::Bare } else { Style::Full },
        );
    }
}

/// What a child's tag was last made from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tagged {
    pub caption: Caption,
    /// Its [`Extended::takes_password`](crate::Extended::takes_password).
    pub password: bool,
}

/// The xdg-toplevel-tag to send a window that is `now` and `was` tagged before: its `own`, marked
/// while it takes a password. An empty one is sent only over another.
pub(crate) fn retag(
    was: Option<Tagged>,
    now: Tagged,
    own: impl FnOnce() -> String,
) -> Option<String> {
    if was == Some(now) {
        return None;
    }
    let tag = match now.password {
        true => reprisebus::passwordbox::onto(&own()),
        false => own(),
    };
    (was.is_some() || !tag.is_empty()).then_some(tag)
}

pub(crate) fn send_tag(
    manager: Option<&xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1>,
    window: &Window,
    tag: &str,
) {
    if let Some(m) = manager {
        m.set_toplevel_tag(window.xdg_toplevel(), wire::text(tag).into());
    }
}

/// Sets `window`'s xdg-toplevel-icon to theme icon `name`; None unsets it, so the app id's
/// icon shows again. The compositor applies it at the window's next commit.
pub(crate) fn send_icon(
    manager: Option<&xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1>,
    qh: &QueueHandle<Host>,
    window: &Window,
    name: Option<&str>,
) {
    let Some(m) = manager else {
        return;
    };
    let icon = name.map(|name| {
        let icon = m.create_icon(qh, NoEvents);
        icon.set_name(wire::text(name).into());
        icon
    });
    m.set_icon(window.xdg_toplevel(), icon.as_ref());
    if let Some(icon) = icon {
        icon.destroy();
    }
}

/// A main window's owner in another program: the imported handle and,
/// when modal, the xdg-dialog object. Held only to stay alive; dropping
/// it destroys both, which undoes the parent and the modality.
pub(crate) struct Foreign {
    imported: Imported,
    dialog: Option<xdg_dialog_v1::XdgDialogV1>,
}

enum Imported {
    V2(zxdg_imported_v2::ZxdgImportedV2),
    V1(zxdg_imported_v1::ZxdgImportedV1),
}

impl Drop for Foreign {
    fn drop(&mut self) {
        if let Some(d) = self.dialog.take() {
            d.destroy();
        }
        match &self.imported {
            Imported::V2(i) => i.destroy(),
            Imported::V1(i) => i.destroy(),
        }
    }
}

struct ForeignParent;

impl Dispatch2<zxdg_imported_v2::ZxdgImportedV2, Host> for ForeignParent {
    fn event(
        &self,
        _: &mut Host,
        _: &zxdg_imported_v2::ZxdgImportedV2,
        event: zxdg_imported_v2::Event,
        _: &Connection,
        _: &QueueHandle<Host>,
    ) {
        if let zxdg_imported_v2::Event::Destroyed = event {
            log::info!("the foreign parent is gone; the window stays, ownerless");
        }
    }
}

impl Dispatch2<zxdg_imported_v1::ZxdgImportedV1, Host> for ForeignParent {
    fn event(
        &self,
        _: &mut Host,
        _: &zxdg_imported_v1::ZxdgImportedV1,
        event: zxdg_imported_v1::Event,
        _: &Connection,
        _: &QueueHandle<Host>,
    ) {
        if let zxdg_imported_v1::Event::Destroyed = event {
            log::info!("the foreign parent is gone; the window stays, ownerless");
        }
    }
}

struct MainExport;

impl Dispatch2<zxdg_exported_v2::ZxdgExportedV2, Host> for MainExport {
    fn event(
        &self,
        host: &mut Host,
        _: &zxdg_exported_v2::ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &Connection,
        _: &QueueHandle<Host>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            host.ctx.main_handle = Some(handle);
        }
    }
}

struct InhibitorOf(WinId);

impl Dispatch2<zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1, Host>
    for InhibitorOf
{
    fn event(
        &self,
        host: &mut Host,
        _: &zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &Connection,
        _: &QueueHandle<Host>,
    ) {
        if let zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive = event {
            host.send(self.0, Event::ShortcutsInactive);
        }
    }
}

pub(crate) fn reconcile(have: &[WinId], want: &[&Child]) -> (Vec<WinId>, Vec<usize>) {
    let drop = have
        .iter()
        .filter(|id| !want.iter().any(|c| c.id == **id))
        .copied()
        .collect();
    let make = want
        .iter()
        .enumerate()
        .filter(|(_, c)| !have.contains(&c.id))
        .map(|(i, _)| i)
        .collect();
    (drop, make)
}

pub(crate) static TAB_GROUPS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether the compositor puts a window into another's caption tab group
/// ([`Extended::tab_with`](crate::Extended::tab_with)), known once [`run`](crate::run) connected, before
/// [`App::start`](crate::App::start).
pub fn tab_groups() -> bool {
    TAB_GROUPS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Where a child whose program names `parent` opens, given whether that parent's window is
/// mapped (`None`: it has no window).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Placement {
    Wait,
    Under(WinId),
    Alone,
}

pub(crate) fn placement(parent: Option<WinId>, mapped: Option<bool>) -> Placement {
    match (parent, mapped) {
        (Some(_), Some(false)) => Placement::Wait,
        (Some(p), Some(true)) => Placement::Under(p),
        _ => Placement::Alone,
    }
}

/// The xdg parent a child whose xdg parent is `set` moves to, when it moves: under `want` once
/// that one is mapped, unparented while `want` has no window.
pub(crate) fn reparent_to(
    set: Option<WinId>,
    want: Option<WinId>,
    mapped: Option<bool>,
) -> Option<Option<WinId>> {
    let to = match placement(want, mapped) {
        Placement::Wait => return None,
        Placement::Under(p) => Some(p),
        Placement::Alone => None,
    };
    (to != set).then_some(to)
}

/// A flyout shows its keyboard cues when the last input here was a key, or `by_key`: the tray
/// click that opened it came by key.
pub(crate) fn flyout_cues(key_last: bool, by_key: bool) -> Cues {
    Cues::opened(key_last || by_key)
}

pub(crate) fn flyout_wanted(
    want: Option<Flyout>,
    have: Option<WinId>,
) -> (Option<WinId>, Option<Flyout>) {
    match (want, have) {
        (Some(f), Some(id)) if f.id == id => (None, None),
        (want, have) => (have, want),
    }
}

/// The window a failure that window `win` asked about shows over, of the `live` windows as (id,
/// xdg parent): `win` while it lives, else the toplevel of the window the keyboard was last on,
/// else the first toplevel.
pub(crate) fn failure_window(
    win: WinId,
    last_focus: Option<WinId>,
    live: &[(WinId, Option<WinId>)],
) -> Option<WinId> {
    let lives = |w: WinId| live.iter().any(|&(id, _)| id == w);
    if lives(win) {
        return Some(win);
    }
    let parent = |w: WinId| live.iter().find(|&&(id, _)| id == w).and_then(|&(_, p)| p);
    let focused = last_focus
        .filter(|&w| lives(w))
        .map(|w| crate::deliver::root_of(w, parent));
    focused
        .filter(|&w| lives(w))
        .or_else(|| live.iter().find(|(_, p)| p.is_none()).map(|&(id, _)| id))
}

pub(crate) fn main_wanted(hidden: bool, have: bool) -> Option<bool> {
    match (hidden, have) {
        (false, false) => Some(true),
        (true, true) => Some(false),
        _ => None,
    }
}
