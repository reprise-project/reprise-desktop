//! The protocol handlers: one trait impl on `State` per Smithay module.

use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::utils::on_commit_buffer_handler},
    delegate_dispatch2,
    desktop::{
        PopupGrab, PopupKeyboardGrab, PopupKind, PopupUngrabStrategy, find_popup_root_surface,
    },
    input::{
        Seat, SeatHandler, SeatState,
        pointer::{CursorImageStatus, Focus},
    },
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::{xdg_toplevel, xdg_wm_base},
        },
        wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration::{
            Mode as KdeMode, OrgKdeKwinServerDecoration,
        },
        wayland_server::{
            Client, DisplayHandle, Resource, WEnum,
            backend::DisconnectReason,
            protocol::{
                wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_subcompositor,
                wl_surface::WlSurface,
            },
        },
    },
    utils::{Logical, Point, Serial},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_children, get_parent,
            get_role, is_sync_subsurface, with_states,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        output::OutputHandler,
        selection::{data_device::set_data_device_focus, primary_selection::set_primary_focus},
        shell::kde::decoration::{KdeDecorationHandler, KdeDecorationState},
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XDG_POPUP_ROLE, XdgPopupSurfaceData,
            XdgShellHandler, XdgShellState,
            decoration::XdgDecorationHandler,
            dialog::{ToplevelDialogHint, XdgDialogHandler},
        },
        shm::{ShmHandler, ShmState},
        xdg_toplevel_tag::XdgToplevelTagHandler,
    },
    xwayland::XWaylandClientData,
};

use crate::compositor::{ClientState, State};
use crate::popupgrab::PopupPointer;
use crate::popups::Popup;
use crate::window::WindowId;

/// How many levels of subsurfaces, and of popups, one surface tree may nest. Smithay walks both
/// trees by recursion on the main thread's stack.
const MAX_NESTING: usize = 32;

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(x) = client.get_data::<XWaylandClientData>() {
            return &x.compositor_state;
        }
        &client
            .get_data::<ClientState>()
            .expect("every client but Xwayland is inserted with ClientState")
            .compositor_state
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        crate::surfaceproto::on_new_surface(surface);
    }

    fn new_subsurface(&mut self, surface: &WlSurface, _parent: &WlSurface) {
        if subsurface_levels(surface) > MAX_NESTING {
            post_client_error::<wl_subcompositor::WlSubcompositor>(
                &self.dh,
                surface,
                wl_subcompositor::Error::BadParent,
                format!("subsurfaces nest deeper than {MAX_NESTING} levels"),
            );
        }
    }

    fn subsurface_destroyed(&mut self, _surface: &WlSurface, parent: &WlSurface) {
        // It covers nothing from here on, and no commit tells.
        self.scene.surface_gone();
        self.pointers.looked_at = None;
        self.redraw_surface(&crate::constraint::root_of(parent), None);
    }

    fn commit(&mut self, surface: &WlSurface) {
        self.closing_commit(surface);
        // Before the buffer handler takes the new buffer.
        let (pixels, tree_kept, input_kept) = crate::samepixels::check(surface);
        let view = crate::samepixels::view(surface);
        on_commit_buffer_handler::<Self>(surface);
        if let Some(b) = self.backend.as_mut() {
            b.shm_textures.committed(&mut b.renderer, surface);
        }
        let view_kept = view == crate::samepixels::view(surface);
        let mut top = surface.clone();
        while let Some(parent) = get_parent(&top) {
            top = parent;
        }
        let window = self.window_for_surface(&top);
        let mark = window.and_then(|w| self.window_mark(w));
        // A synchronized subsurface's state applies with its parent's, whose own commit handles
        // the window; any other subsurface's commit can change the window's size too.
        let applied = !is_sync_subsurface(surface);
        // The frame and popups ask by the rects they change: they can show where the client
        // surface, and so `redraw_surface`'s ask, is covered.
        let window_kept = self.redraw_changed(|s| {
            if applied && let Some(w) = window {
                s.handle_commit(w);
            }
            let kept =
                mark.is_some_and(|m| m.mapped) && mark == window.and_then(|w| s.window_mark(w));
            s.popups.commit(surface);
            if let Some(PopupKind::Xdg(popup)) = s.popups.find_popup(surface)
                && !popup.is_initial_configure_sent()
                && let Err(e) = popup.send_configure()
            {
                log::warn!("popup configure: {e}");
            }
            if let Some(w) = s.window_for_popup(surface) {
                s.sync_popups(w);
            }
            kept
        });
        // Layer, lock and IME popup surfaces have no window mark, so they always redraw.
        let commit = crate::samepixels::Commit {
            pixels,
            view_kept,
            tree_kept,
            window_kept,
        };
        if let Some(w) = window {
            crate::capture::window_committed(self, w, !commit.shows_nothing_new(), applied);
            // A prompt program can open a queued request in the window the last one had.
            if !commit.shows_nothing_new() && self.prompt_window(w) {
                crate::wake::prompt_window_changed(self, w, crate::wake::Change::Drew);
            }
        }
        crate::layer::commit(self, surface);
        crate::sessionlock::commit(self, surface);
        self.ime_commit(surface);
        if !commit.in_place() || !input_kept {
            self.pointers.looked_at = None;
        }
        let damage = crate::samepixels::damage(&top);
        if commit.shows_nothing_new() {
            crate::backend::answer_frames(self);
        } else {
            self.redraw_surface(&top, commit.in_place().then_some(&damage[..]));
        }
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        self.closing_destroy(surface);
        self.scene.surface_gone();
        self.pointers.looked_at = None;
        if let Some(b) = self.backend.as_mut() {
            b.shm_textures.surface_gone(&mut b.renderer, &surface.id());
        }
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, buffer: &WlBuffer) {
        self.captures.buffer_gone(buffer);
    }
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for State {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self
            .backend
            .as_mut()
            .and_then(|b| b.dmabuf.as_mut())
            .expect("the dmabuf global exists only with the backend")
            .0
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        if self
            .backend
            .as_mut()
            .is_some_and(|b| b.import_dmabuf(&dmabuf))
        {
            let _ = notifier.successful::<State>();
        } else {
            notifier.failed();
        }
    }
}

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = crate::xdnd::PointerFocus;
    type TouchFocus = crate::xdnd::PointerFocus;

    fn seat_state(&mut self) -> &mut SeatState<State> {
        &mut self.seat_state
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        crate::xwayland::hold_cursor_scale(&image);
        self.cursor = image;
        self.redraw_cursor();
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(|s| self.dh.get_client(s.id()).ok());
        let enter = seat.get_keyboard().and_then(|k| k.last_enter());
        let window = focused.and_then(|s| self.window_for_surface(s));
        let turn_window = window.or_else(|| focused.and_then(|s| self.popups_window(s)));
        (self.keyboard_turn).entered(client.as_ref().map(|c| c.id()), turn_window, enter);
        self.text_inputs_entered();
        set_data_device_focus(&self.dh, seat, client.clone());
        set_primary_focus(&self.dh, seat, client);
        self.refresh_inhibitors(focused);
        self.ime_focus_changed(focused);
        // Smithay deactivates the input method on every keyboard enter; a re-arm's leave and enter
        // keep the app's turn.
        if !crate::wake::is_rearming(self) {
            self.ime.vk.im_deactivated();
        }
        self.follow_keyring_keyboard(focused);
        crate::focusproto::keys_moved(self, focused);
        crate::wake::keyboard_moved(self);
        crate::wake::entered(self, window);
        // Checked once the focus change is done, outside the seat's locks.
        self.insert_idle_woken(|state| state.refresh_constraint());
    }
}

impl smithay::wayland::selection::ext_data_control::DataControlHandler for State {
    fn data_control_state(
        &mut self,
    ) -> &mut smithay::wayland::selection::ext_data_control::DataControlState {
        &mut self.ext_data_control_state
    }
}

impl smithay::wayland::selection::wlr_data_control::DataControlHandler for State {
    fn data_control_state(
        &mut self,
    ) -> &mut smithay::wayland::selection::wlr_data_control::DataControlState {
        &mut self.wlr_data_control_state
    }
}

impl OutputHandler for State {}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn client_pong(&mut self, client: smithay::wayland::shell::xdg::ShellClient) {
        self.pong(client);
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        surface.with_pending_state(|s| s.decoration_mode = Some(DecorationMode::ServerSide));
        let csd = kde_client_side(surface.wl_surface());
        let w = self.new_window(surface);
        if csd {
            self.set_csd(w, true);
        }
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            self.destroy_window(w);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        if popup_depth(&surface) > MAX_NESTING {
            post_client_error::<xdg_wm_base::XdgWmBase>(
                &self.dh,
                surface.wl_surface(),
                xdg_wm_base::Error::InvalidPopupParent,
                format!("popups nest deeper than {MAX_NESTING} levels"),
            );
            return;
        }
        self.unconstrain_popup(&surface);
        if let Err(e) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            log::warn!("popup: {e}");
        }
    }

    fn popup_destroyed(&mut self, surface: PopupSurface) {
        let gone = surface.wl_surface().clone();
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(surface)) else {
            return;
        };
        crate::popupgrab::popup_gone(self, &gone, &root);
        if let Some(w) = self.window_for_surface(&root) {
            self.redraw_changed(|s| s.sync_popups(w));
        }
        crate::layer::popup_destroyed(self, &root);
    }

    /// A move must answer the press the seat still holds on this surface; any other serial is a
    /// client grabbing the pointer.
    fn move_request(&mut self, surface: ToplevelSurface, _seat: WlSeat, serial: Serial) {
        if let Some(w) = self.held_by(&surface, serial) {
            self.begin_client_move(w);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _seat: WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        if let Some(w) = self.held_by(&surface, serial) {
            self.begin_resize(w, reprisekit::frame::Edges(u32::from(edges)));
        }
    }

    /// A request before the map is applied by `map_window`, which reads the pending state itself.
    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.state_request(&surface, xdg_toplevel::State::Maximized, true);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.state_request(&surface, xdg_toplevel::State::Maximized, false);
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, output: Option<WlOutput>) {
        surface.with_pending_state(|s| s.fullscreen_output = output);
        self.state_request(&surface, xdg_toplevel::State::Fullscreen, true);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        surface.with_pending_state(|s| s.fullscreen_output = None);
        self.state_request(&surface, xdg_toplevel::State::Fullscreen, false);
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface())
            && self.win(w).is_some_and(|w| w.mapped)
        {
            self.set_minimized(w, true);
        }
    }

    fn parent_changed(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            self.on_parent_changed(w);
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| state.positioner = positioner);
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    /// During a drag the menu's grabs wait for the drag's end (`dnd`).
    fn grab(&mut self, surface: PopupSurface, _seat: WlSeat, serial: Serial) {
        // No client takes the keyboard under the desktop's lock.
        if self.desktop_locked() {
            return;
        }
        let kind = PopupKind::Xdg(surface.clone());
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        if crate::layer::under_console_lock(self, &root) {
            return;
        }
        if self.prompt_bars_menu(&root) {
            log::debug!("popup grab refused: a prompt of another program has the keyboard");
            surface.send_popup_done();
            return;
        }
        if !self.popup_grab_heard(&root, serial) {
            log::debug!("popup grab refused: its client holds no input under {serial:?}");
            surface.send_popup_done();
            return;
        }
        let seat = self.seat.clone();
        let grab = match self.popups.grab_popup(root, kind, &seat, serial) {
            Ok(g) => g,
            Err(e) => {
                log::debug!("popup grab refused: {e:?}");
                return;
            }
        };
        if self.dnd.running() {
            self.dnd.hold_popup_grab(grab, serial);
        } else {
            self.set_popup_grab(grab, serial);
        }
    }

    /// The right click on a title bar the program draws. Refused where a popup's grab is: under a
    /// lock, under another program's prompt, and without a press or the keys behind it. Refused too
    /// for a hidden window and under what covers the windows, which a late answer can meet.
    fn show_window_menu(
        &mut self,
        surface: ToplevelSurface,
        _seat: WlSeat,
        serial: Serial,
        location: Point<i32, Logical>,
    ) {
        let root = surface.wl_surface();
        let Some(win) = (self.window_for_surface(root))
            .and_then(|w| self.win(w))
            .filter(|w| w.mapped && !w.hidden())
        else {
            return;
        };
        let w = win.id;
        // `location` counts from the surface, whose shadow lies outside the frame.
        let ((x, y), frame) = (win.surface_origin(), win.frame_rect());
        let at = (
            (x.saturating_add(location.x)).clamp(frame.x, frame.x.max(frame.right() - 1)),
            (y.saturating_add(location.y)).clamp(frame.y, frame.y.max(frame.bottom() - 1)),
        );
        if self.desktop_locked()
            || self.panels.takes_pointer()
            || Popup::open(self).any(Popup::owns_pointer)
            || crate::layer::under_console_lock(self, root)
            || self.prompt_bars_menu(root)
            || !self.client_heard(root, serial)
        {
            log::debug!("window menu refused under {serial:?}");
            return;
        }
        let holder = self.modal_target(w);
        self.focus_window(holder);
        if holder == w {
            self.open_window_menu(w, at, false);
        }
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            self.replan_unmapped(w);
            self.note_title(w);
        }
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            self.note_app_id(w);
            self.replan_unmapped(w);
            self.note_title(w);
        }
    }
}

impl State {
    /// The window at the root of popup `s`'s chain.
    pub(crate) fn popups_window(&self, s: &WlSurface) -> Option<WindowId> {
        let root = find_popup_root_surface(&self.popups.find_popup(s)?).ok()?;
        self.window_for_surface(&root)
    }

    /// Give a popup's `grab` (asked for with `serial`) the keyboard and the pointer, unless another
    /// grab holds them, the desktop is locked, the popup is under the console's lock or a prompt
    /// of another program has the keyboard ([`State::prompt_bars_menu`]).
    pub fn set_popup_grab(&mut self, mut grab: PopupGrab<State>, serial: Serial) {
        let (console, prompt) = (grab.current_grab()).map_or((false, false), |s| {
            (
                crate::layer::under_console_lock(self, &s),
                self.prompt_bars_menu(&s),
            )
        });
        if self.desktop_locked() || console || prompt {
            grab.ungrab(PopupUngrabStrategy::All);
            return;
        }
        let seat = self.seat.clone();
        if let Some(keyboard) = seat.get_keyboard() {
            let held_by_other = keyboard.is_grabbed()
                && !(keyboard.has_grab(serial)
                    || keyboard.has_grab(grab.previous_serial().unwrap_or(serial)));
            if held_by_other && !crate::textinput::ime_holds_keyboard(&keyboard) {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            self.flush_motion();
            keyboard.set_focus(self, grab.current_grab(), serial);
            keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
            self.follow_frame_keys();
        }
        if let Some(pointer) = seat.get_pointer() {
            let parent = grab.previous_serial().unwrap_or_else(|| grab.serial());
            if !crate::popupgrab::pointer_joins(&pointer, serial, parent) {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            pointer.set_grab(self, PopupPointer::new(&grab), serial, Focus::Keep);
        }
    }
}

impl State {
    /// Whether `surface`'s client hears the keys (a menu opened from the keyboard, or a submenu)
    /// or heard the last press at or before `serial` (a panel that takes no keyboard).
    fn client_heard(&self, surface: &WlSurface, serial: Serial) -> bool {
        (self.client_hearing_keys()).is_some_and(|s| s.id().same_client_as(&surface.id()))
            || surface.client().is_some_and(|c| {
                (self.last_press).heard_by(&c.id(), serial, std::time::Instant::now())
            })
    }

    /// Whether the client of popup root `root` may grab under `serial`: [`State::client_heard`],
    /// or it just took a drop (its drop menu, whose serial may be stale), once.
    fn popup_grab_heard(&mut self, root: &WlSurface, serial: Serial) -> bool {
        self.client_heard(root, serial)
            || root
                .client()
                .is_some_and(|c| (self.last_press).take_drop(&c.id(), std::time::Instant::now()))
    }

    fn held_by(&mut self, surface: &ToplevelSurface, serial: Serial) -> Option<WindowId> {
        let w = self.window_for_surface(surface.wl_surface())?;
        let pointer = self.seat.get_pointer()?;
        let held = pointer.has_grab(serial)
            && pointer.grab_start_data().is_some_and(|d| {
                d.focus
                    .as_ref()
                    .and_then(|(f, _)| f.surface())
                    .is_some_and(|f| f.id().same_client_as(&surface.wl_surface().id()))
            });
        (held || self.take_for_grab(surface.wl_surface(), serial)).then_some(w)
    }

    fn state_request(&mut self, surface: &ToplevelSurface, state: xdg_toplevel::State, on: bool) {
        let Some(w) = self.window_for_surface(surface.wl_surface()) else {
            return;
        };
        if self.win(w).is_some_and(|w| w.mapped) {
            match state {
                xdg_toplevel::State::Fullscreen => {
                    if self.tabs.ask_fullscreen(w, on) {
                        let output = self.asked_fullscreen_output(w);
                        self.set_fullscreen_on(w, on, output);
                    }
                }
                _ => self.set_maximized(w, on),
            }
        } else {
            if state == xdg_toplevel::State::Maximized
                && let Some(win) = self.win_mut(w)
            {
                win.asked_maximized = on;
            }
            surface.with_pending_state(|s| {
                if on {
                    s.states.set(state);
                } else {
                    s.states.unset(state);
                }
                s.size = None;
            });
            // The first configure's size follows the state asked for (`configure_initial`).
            self.replan_unmapped(w);
            return;
        }
        if surface.is_initial_configure_sent() {
            surface.send_pending_configure();
        }
    }
}

impl XdgToplevelTagHandler for State {
    fn set_tag(&mut self, toplevel: xdg_toplevel::XdgToplevel, tag: String) {
        let w = self
            .windows
            .iter()
            .find(|w| w.xdg().is_some_and(|t| t.xdg_toplevel() == &toplevel))
            .map(|w| w.id);
        if let Some(w) = w {
            State::set_tag(self, w, &tag);
            self.redraw_all();
        }
    }
}

impl XdgDialogHandler for State {
    /// The focused window restacks ([`State::restack`]); a window the hint makes modal over the
    /// focused one takes the focus. Otherwise unsetting modal changes nothing until the next
    /// focus change.
    fn dialog_hint_changed(&mut self, toplevel: ToplevelSurface, hint: ToplevelDialogHint) {
        let modal = hint == ToplevelDialogHint::Modal;
        if let Some(w) = self.window_for_surface(toplevel.wl_surface())
            && let Some(win) = self.win_mut(w)
        {
            win.modal = modal;
            if self.focused == Some(w) {
                self.restack();
            }
        }
        if modal
            && !self.desktop_locked()
            && let Some(f) = self.focused
            && self.modal_target(f) != f
        {
            self.focus_window(f);
        }
    }
}

impl XdgDecorationHandler for State {
    /// A decoration made again after a destroy hands the frame back to Reprise.
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        negotiate(toplevel.wl_surface());
        server_side(&toplevel);
        if let Some(w) = self.window_for_surface(toplevel.wl_surface()) {
            self.set_csd(w, false);
        }
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        let csd = mode == DecorationMode::ClientSide;
        toplevel.with_pending_state(|s| s.decoration_mode = Some(mode));
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
        if let Some(w) = self.window_for_surface(toplevel.wl_surface()) {
            self.set_csd(w, csd);
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        server_side(&toplevel);
        if let Some(w) = self.window_for_surface(toplevel.wl_surface()) {
            self.set_csd(w, false);
        }
    }

    /// The protocol has a client that destroys its decoration object draw its own frame from
    /// that commit on.
    fn decoration_destroyed(&mut self, toplevel: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(toplevel.wl_surface()) {
            self.set_csd(w, true);
        }
    }
}

/// A client asked through KDE server-decoration to draw its own frame; read by `new_toplevel` when
/// the request came before the toplevel.
struct KdeClientSide(std::cell::Cell<bool>);

/// A client made an xdg or KDE decoration object for the surface: it said whose frame it wants.
struct Negotiated;

fn negotiate(surface: &WlSurface) {
    with_states(surface, |s| {
        s.data_map.insert_if_missing(|| Negotiated);
    });
}

/// Whether a client made a decoration object for `surface` (see `Window::draws_own_frame`).
pub(crate) fn negotiated(surface: &WlSurface) -> bool {
    with_states(surface, |s| s.data_map.get::<Negotiated>().is_some())
}

fn kde_client_side(surface: &WlSurface) -> bool {
    with_states(surface, |s| {
        s.data_map.get::<KdeClientSide>().is_some_and(|c| c.0.get())
    })
}

/// GTK3 speaks KDE server-decoration instead of xdg-decoration. The manager advertises server-side
/// as its default, so a GTK3 window comes up without its own title bar.
impl KdeDecorationHandler for State {
    fn kde_decoration_state(&self) -> &KdeDecorationState {
        &self.kde_decoration_state
    }

    fn new_decoration(&mut self, surface: &WlSurface, _: &OrgKdeKwinServerDecoration) {
        negotiate(surface);
    }

    fn request_mode(
        &mut self,
        surface: &WlSurface,
        decoration: &OrgKdeKwinServerDecoration,
        mode: WEnum<KdeMode>,
    ) {
        let WEnum::Value(mode) = mode else {
            return;
        };
        decoration.mode(mode);
        let csd = mode == KdeMode::Client;
        with_states(surface, |s| {
            s.data_map
                .insert_if_missing(|| KdeClientSide(std::cell::Cell::new(false)));
            if let Some(c) = s.data_map.get::<KdeClientSide>() {
                c.0.set(csd);
            }
        });
        if let Some(w) = self.window_for_surface(surface) {
            self.set_csd(w, csd);
        }
    }
}

fn server_side(toplevel: &ToplevelSurface) {
    toplevel.with_pending_state(|s| s.decoration_mode = Some(DecorationMode::ServerSide));
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}

/// Levels of subsurfaces on the deepest path through `surface` in its tree.
fn subsurface_levels(surface: &WlSurface) -> usize {
    let mut above = 0;
    let mut top = surface.clone();
    while let Some(parent) = get_parent(&top) {
        above += 1;
        top = parent;
    }
    let mut below = 0;
    let mut todo = vec![(surface.clone(), 0)];
    while let Some((s, depth)) = todo.pop() {
        below = below.max(depth);
        todo.extend(get_children(&s).into_iter().map(|c| (c, depth + 1)));
    }
    above + below
}

/// Ends the client owning `surface` with protocol error `code` on one of its `I` objects, as a
/// handler is not handed the object the request came on. A client holding none is disconnected.
fn post_client_error<I: Resource + 'static>(
    dh: &DisplayHandle,
    surface: &WlSurface,
    code: impl Into<u32>,
    message: String,
) {
    let Some(client) = surface.client() else {
        return;
    };
    let mut found = None;
    let _ = dh.backend_handle().with_all_objects_for(client.id(), |id| {
        if found.is_none() && id.interface().name == I::interface().name {
            found = Some(id);
        }
    });
    match found.and_then(|id| I::from_id(dh, id).ok()) {
        Some(object) => object.post_error(code, message),
        None => {
            log::warn!("{message}; the client holds no {}", I::interface().name);
            dh.backend_handle()
                .kill_client(client.id(), DisconnectReason::ConnectionClosed);
        }
    }
}

/// How many popups deep `popup` sits, 1 on a toplevel or layer surface. Counting stops one past
/// [`MAX_NESTING`].
fn popup_depth(popup: &PopupSurface) -> usize {
    let mut depth = 1;
    let mut parent = popup.get_parent_surface();
    while depth <= MAX_NESTING
        && let Some(p) = parent.filter(|p| get_role(p) == Some(XDG_POPUP_ROLE))
    {
        depth += 1;
        parent = with_states(&p, |s| {
            s.data_map
                .get::<XdgPopupSurfaceData>()?
                .lock()
                .ok()?
                .parent
                .clone()
        });
    }
    depth
}

delegate_dispatch2!(State);

#[cfg(test)]
mod tests {
    use super::MAX_NESTING;
    use crate::harness::{Harness, TestClient};
    use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface as ServerSurface;
    use wayland_client::Proxy;
    use wayland_client::protocol::wl_subcompositor::{self, WlSubcompositor};
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_protocols::xdg::shell::client::xdg_wm_base;

    /// The interface and code of the protocol error `c` caused, once the compositor read it.
    fn error_of(h: &mut Harness, c: &mut TestClient, on: &impl Proxy) -> Option<(String, u32)> {
        c.queue.flush().expect("client flush");
        h.dispatch();
        if let Some(guard) = c.queue.prepare_read() {
            let _ = guard.read();
        }
        let _ = c.queue.dispatch_pending(&mut c.side);
        let error =
            wayland_client::Connection::from_backend(on.backend().upgrade()?).protocol_error()?;
        Some((error.object_interface, error.code))
    }

    /// `n` fresh surfaces from `c`.
    fn surfaces(h: &mut Harness, c: &mut TestClient, n: usize) -> Vec<WlSurface> {
        (0..n).map(|_| h.bare_client_surface(c)).collect()
    }

    /// Make each surface in `chain` a subsurface of the one before it.
    fn nest(c: &TestClient, chain: &[WlSurface]) {
        let sub: WlSubcompositor = c.bind("wl_subcompositor", 1);
        for pair in chain.windows(2) {
            sub.get_subsurface(&pair[1], &pair[0], &c.qh(), ());
        }
    }

    fn bad_parent() -> Option<(String, u32)> {
        Some((
            "wl_subcompositor".to_string(),
            wl_subcompositor::Error::BadParent as u32,
        ))
    }

    #[test]
    fn subsurfaces_nest_32_levels_under_a_toplevel_and_no_deeper() {
        for levels in [MAX_NESTING, MAX_NESTING + 1] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "nest", 200, 150);
            let mut chain = vec![c.side.shells[t.shell].surface.clone()];
            chain.extend(surfaces(&mut h, &mut c, levels));
            nest(&c, &chain);
            chain[0].commit();
            let expected = (levels > MAX_NESTING).then(bad_parent).flatten();
            assert_eq!(
                error_of(&mut h, &mut c, &chain[0]),
                expected,
                "{levels} levels"
            );
            let mut other = h.connect();
            h.map_toplevel(&mut other, "other", 100, 100);
        }
    }

    #[test]
    fn a_subsurface_tree_hung_under_another_counts_both_depths() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let upper = surfaces(&mut h, &mut c, 20);
        let lower = surfaces(&mut h, &mut c, 20);
        nest(&c, &upper);
        nest(&c, &lower);
        assert_eq!(
            error_of(&mut h, &mut c, &upper[0]),
            None,
            "two trees of 19 levels"
        );
        nest(&c, &[upper[19].clone(), lower[0].clone()]);
        assert_eq!(
            error_of(&mut h, &mut c, &upper[0]),
            bad_parent(),
            "39 levels in one tree"
        );
    }

    #[test]
    fn popups_nest_32_deep_and_a_deeper_one_ends_the_client() {
        for levels in [MAX_NESTING, MAX_NESTING + 1] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "menus", 300, 200);
            let mut parent = c.side.shells[t.shell].xdg.clone();
            let mut chain = Vec::new();
            for _ in 0..levels {
                let p = c.popup_on(&parent);
                parent = p.xdg.clone();
                chain.push(p);
            }
            let expected = (levels > MAX_NESTING).then(|| {
                (
                    "xdg_wm_base".to_string(),
                    xdg_wm_base::Error::InvalidPopupParent as u32,
                )
            });
            let top = c.side.shells[t.shell].surface.clone();
            assert_eq!(error_of(&mut h, &mut c, &top), expected, "{levels} levels");
            if levels <= MAX_NESTING {
                for (depth, p) in (1..).zip(&chain) {
                    let server: ServerSurface = c
                        .server
                        .object_from_protocol_id(&h.state.dh, p.surface.id().protocol_id())
                        .expect("the popup's surface on the compositor's side");
                    assert!(
                        h.state.popups.find_popup(&server).is_some(),
                        "popup {depth} is tracked"
                    );
                }
            }
            let mut other = h.connect();
            h.map_toplevel(&mut other, "other", 100, 100);
        }
    }
}
