//! Screen reader side of the compositor's own surfaces: one AccessKit adapter per taskbar, menu stack, switcher, dialog, launcher, clipboard history, emoji picker, calendar, displays panel, tray flyout, task preview panel, notification history, the balloons, the shortcut sheet, the colour picker's loupe, the desktop's icons, each framed window's caption, the lock screen and reprise-login's login screen, speaking AT-SPI on the session's accessibility bus (the greeter user's at the login screen).
//! `accesskit_unix` runs its D-Bus side on its own thread and calls the handlers (`reprisekit::access::Handler`) there; they post a `Msg` to a calloop channel, so the loop never waits on the bus. Trees are built on the loop, in an idle pass [`touch`] queues, only for adapters a reader holds.
//! Bounds are layout coordinates: a tree's root carries its surface's place as a transform and its controls lay out surface-local. A tree claims the focus only while its surface has the keyboard (see [`focus_of`]). Under the desktop's lock only the lock screen and its power menu publish a tree; there and at the login screen no key is echoed ([`key_note`]).
//! A reader's action on a node runs as the click a user would give it ([`click`], `reprisekit::access::gesture`) through the pointer's press and release paths, a client's flyout over the node closed first; focusing a taskbar item gives the bar the keyboard (`barkeys`), a switcher, overview or launcher row takes the selection, a dialog's button or a Start panel spot takes it unpressed, and a click on a desktop icon opens it as a double click would; ScrollIntoView on a row out of view scrolls its list ([`reveal`]); any other action there scrolls it in, then acts on it.
//! The same idle pass moves the seat's keyboard for the menus, Glass Start menu, launcher and overview, reader or not: they take it from the window while open and give it back on close ([`move_keyboard`]).

use reprisebus::a11y::{KeyEcho, KeyNote};
use reprisekit::access::accesskit::{Affine, Role};
use reprisekit::access::{Act, Gesture, Handler, Published, Request, Reveal, Route, Tree};
use reprisescene::TreeId;
use smithay::input::keyboard::Keycode;
use smithay::reexports::calloop::LoopHandle;
use smithay::reexports::calloop::channel::{self, Event, Sender};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point};
use zeroize::Zeroizing;

use crate::compositor::State;
use crate::input::{Hit, Interaction};
use crate::keyroute::KeyPress;
use crate::popups::Popup;
use crate::raster::Rect;
use crate::window::WindowId;
use smithay::backend::input::InputTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Taskbar(TreeId),
    Menus,
    Switcher,
    Overview,
    Dialog(u64),
    Launcher,
    StartPanel,
    ClipView,
    EmojiView,
    Calendar,
    Displays,
    TrayFlyout,
    SnapPicker,
    Projector,
    TaskPreview,
    MiniView(u64),
    /// Always there (see `notifyview::access`), so a balloon's alert is announced.
    Balloons,
    NotifyCenter,
    /// The Super-hold shortcut sheet; it takes no keys, so never the focus.
    KeySheet,
    /// The colour picker's loupe.
    ColorPick,
    /// The region overlay's tips.
    Region,
    /// The desktop widgets, while any stands.
    Widgets,
    /// The desktop's icons (`State::desktop_access`).
    Desktop,
    /// A framed window's caption: its buttons, window menu and tabs. It never claims the
    /// focus; the client's own tree has it.
    Frame(WindowId),
    /// The desktop's lock screen (`lockview::access`).
    Lock,
    /// reprise-login's login screen (`greeterview::access`).
    Greeter,
}

type Msg = reprisekit::access::Msg<Surface>;

struct Slot {
    surface: Surface,
    adapter: accesskit_unix::Adapter,
    published: Published,
    active: bool,
    focused: bool,
}

impl Slot {
    fn new(surface: Surface, tx: &Sender<Msg>) -> Slot {
        let handler = || {
            let tx = tx.clone();
            Handler::new(surface, move |m| {
                let _ = tx.send(m);
            })
        };
        Slot {
            surface,
            adapter: accesskit_unix::Adapter::new(handler(), handler(), handler()),
            published: Published::default(),
            active: false,
            focused: false,
        }
    }
}

#[derive(Default)]
pub struct Access {
    slots: Vec<Slot>,
    /// None when the channel could not join the loop: nothing is ever
    /// published.
    tx: Option<Sender<Msg>>,
    /// The accessibility bus answered ([`reprisebus::a11y::when_bus_ready`]): no adapter is
    /// made before.
    bus: bool,
    /// The wait for the bus, until the host starts it ([`BusWait::start`]).
    pub bus_wait: Option<BusWait>,
    queued: bool,
    keys: Option<KeyEcho>,
    /// The surface a popup took the seat's keyboard from (see
    /// [`move_keyboard`]); it goes back when the popup lets it go.
    lent: Option<WlSurface>,
    /// Where a click the compositor makes itself ([`click`]) lands, while
    /// it runs: `State::pointer_location` reads this instead of the
    /// pointer.
    pub click_at: Option<Point<f64, Logical>>,
    #[cfg(test)]
    syncs: usize,
}

impl Access {
    pub fn new(handle: &LoopHandle<'static, State>) -> Access {
        let (tx, rx) = channel::channel::<Msg>();
        let joined = handle.insert_source(rx, |ev, _, state| {
            if let Event::Msg(msg) = ev {
                let (surface, on) = match msg {
                    Msg::Activate(s) => (s, true),
                    Msg::Deactivate(s) => (s, false),
                    Msg::Act(s, req) => {
                        act(state, s, req);
                        touch(state);
                        return;
                    }
                };
                // `focused` stays: it mirrors the adapter, which keeps its window focus state
                // while no reader holds it.
                if let Some(slot) = state.access.slots.iter_mut().find(|x| x.surface == surface) {
                    slot.published.reset();
                    slot.active = on;
                }
                touch(state);
            }
        });
        if let Err(e) = joined {
            log::warn!(
                "access: {}; screen readers get no compositor trees",
                e.error
            );
            return Access::default();
        }
        // True once the bus answers; false when it came back after a restart.
        let (ready, ready_rx) = channel::channel::<bool>();
        let joined = handle.insert_source(ready_rx, |ev, _, state| {
            if let Event::Msg(first) = ev {
                state.access.bus = true;
                if !first {
                    state.access.slots.clear();
                }
                touch(state);
            }
        });
        if let Err(e) = joined {
            log::warn!(
                "access: {}; screen readers get no compositor trees",
                e.error
            );
            return Access::default();
        }
        Access {
            tx: Some(tx),
            bus_wait: Some(BusWait(ready)),
            ..Access::default()
        }
    }
}

/// The wait for the accessibility bus that lets the first adapters be made. A session starts it
/// once its begin commands ran: they stop `graphical-session.target`, which takes down a bus the
/// wait had started, and a first adapter that met that bus going away never hears it again.
pub struct BusWait(channel::Sender<bool>);

/// How long [`BusWait::start_by`] waits for the begin commands: a unit that hangs on stop holds
/// them for up to 90 s, a wedged user manager for good.
pub const BUS_WAIT_AT_MOST: std::time::Duration = std::time::Duration::from_secs(5);

impl BusWait {
    /// Start the wait when the returned trigger runs or drops, or after `at_most`.
    pub fn start_by(self, at_most: std::time::Duration) -> impl FnOnce() + Send + 'static {
        first_of(at_most, move || self.start())
    }

    pub fn start(self) {
        let ready = self.0;
        reprisebus::a11y::when_bus_ready(move || {
            let _ = ready.send(true);
            reprisebus::a11y::on_bus_restart(move || {
                let _ = ready.send(false);
            });
        });
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keyboard {
    /// The lock screen shows and takes every key, its power menu's too.
    pub lock: bool,
    /// The colour picker takes every key while open.
    pub color_pick: bool,
    /// So does the region overlay.
    pub region: bool,
    /// The lock, an input capture or a keyboard move holds it: none of the trees.
    pub elsewhere: bool,
    pub switcher: bool,
    pub overview: bool,
    pub snap_picker: bool,
    /// The bind opened the snap picker, so it takes the keys (`SnapPickerView::has_keys`).
    pub snap_picker_keys: bool,
    pub projector: bool,
    pub menus: bool,
    pub launcher: bool,
    pub start_panel: bool,
    pub clipview: bool,
    pub emojiview: bool,
    pub notify_reply: bool,
    pub notify_center: bool,
    pub displays: bool,
    /// The task preview panel has the taskbar's arrows (`taskpreview::open_keys`).
    pub task_preview: bool,
    pub taskbar: Option<TreeId>,
    pub dialog: Option<u64>,
    pub calendar: bool,
    /// The login screen takes the keys no dialog or menu takes.
    pub greeter: bool,
    /// No window or layer surface has the keyboard, so the desktop's icons take the keys.
    pub desktop: bool,
}

impl Keyboard {
    /// Mark popup `p` up, in the flag `focus_of` reads for it.
    pub fn popup_up(&mut self, p: Popup) {
        let flag = match p {
            // They take no keys but Escape and never hold the focus; the preview panel with the
            // taskbar's arrows has its own flag (`task_preview`).
            Popup::TrayFlyout | Popup::TaskPreview => return,
            Popup::SnapPicker => &mut self.snap_picker,
            Popup::Projector => &mut self.projector,
            Popup::NotifyCenter => &mut self.notify_center,
            Popup::Calendar => &mut self.calendar,
            Popup::Displays => &mut self.displays,
            Popup::Menu => &mut self.menus,
            Popup::Launcher => &mut self.launcher,
            Popup::StartPanel => &mut self.start_panel,
            Popup::ClipView => &mut self.clipview,
            Popup::EmojiView => &mut self.emojiview,
            Popup::Switcher => &mut self.switcher,
            Popup::Overview => &mut self.overview,
        };
        *flag = true;
    }
}

/// The surface whose tree has the focus, in `keyroute::route`'s order.
pub fn focus_of(k: &Keyboard) -> Option<Surface> {
    if k.lock {
        Some(match k.menus {
            true => Surface::Menus,
            false => Surface::Lock,
        })
    } else if k.color_pick {
        Some(Surface::ColorPick)
    } else if k.region {
        Some(Surface::Region)
    } else if k.elsewhere {
        None
    } else if k.switcher {
        Some(Surface::Switcher)
    } else if k.overview {
        Some(Surface::Overview)
    } else if k.snap_picker && k.snap_picker_keys {
        Some(Surface::SnapPicker)
    } else if k.projector {
        Some(Surface::Projector)
    } else if k.menus {
        Some(Surface::Menus)
    } else if k.start_panel {
        Some(Surface::StartPanel)
    } else if k.calendar {
        Some(Surface::Calendar)
    } else if k.displays {
        Some(Surface::Displays)
    } else if k.launcher {
        Some(Surface::Launcher)
    } else if k.clipview {
        Some(Surface::ClipView)
    } else if k.emojiview {
        Some(Surface::EmojiView)
    } else if k.notify_reply {
        Some(Surface::Balloons)
    } else if k.notify_center {
        Some(Surface::NotifyCenter)
    } else if k.task_preview {
        Some(Surface::TaskPreview)
    } else if let Some(t) = k.taskbar {
        Some(Surface::Taskbar(t))
    } else if let Some(id) = k.dialog {
        Some(Surface::Dialog(id))
    } else if k.greeter {
        Some(Surface::Greeter)
    } else if k.desktop {
        Some(Surface::Desktop)
    } else {
        None
    }
}

fn keyboard(state: &State) -> Keyboard {
    let mut k = Keyboard {
        lock: state.desktop_locked() && crate::lockview::desk_screen_shows(state),
        color_pick: state.panels.colorpick.is_some(),
        region: state.panels.region.is_some(),
        elsewhere: state.desktop_locked()
            || state.inputproto.gated()
            || state.panels.takes_pointer()
            || state.interaction.is_keyboard(),
        snap_picker_keys: state.snap_picker.has_keys(),
        notify_reply: crate::notifyview::reply_focused(state),
        task_preview: crate::taskpreview::has_keys(state),
        taskbar: state.bar_shared.keys.map(|k| k.bar),
        dialog: state.active_dialog_id(),
        greeter: state.greeter.login.is_some(),
        desktop: state.desktop.is_some() && state.desktop_has_keyboard(),
        ..Keyboard::default()
    };
    for p in Popup::open(state) {
        k.popup_up(p);
    }
    k
}

/// The focused control of the compositor's surface that has the
/// keyboard, in layout coordinates: what a zoomed view holds
/// (`magnifier`). Builds that one tree, reader or not.
pub fn focus_rect(state: &State) -> Option<Rect> {
    let surface = focus_of(&keyboard(state))?;
    // With no icon picked the desktop's focus is its list, the whole desktop: nothing to pan to.
    let unpicked =
        |v: &crate::desktopview::DesktopView| v.selection.focus.is_none() && v.rename.is_none();
    if surface == Surface::Desktop && state.desktop.as_ref().is_some_and(unpicked) {
        return None;
    }
    let b = tree(state, surface)?.focus_bounds()?;
    let (x0, y0) = (b.x0.floor() as i32, b.y0.floor() as i32);
    Some(Rect::new(
        x0,
        y0,
        b.x1.ceil() as i32 - x0,
        b.y1.ceil() as i32 - y0,
    ))
}

pub fn root(role: Role, name: &str, rect: Rect) -> Tree {
    let mut n = reprisekit::access::node(role, Rect::new(0, 0, rect.width, rect.height));
    if !name.is_empty() {
        n.set_label(name);
    }
    n.set_transform(Affine::translate((f64::from(rect.x), f64::from(rect.y))));
    Tree::new(n)
}

pub fn touch(state: &mut State) {
    let a = &mut state.access;
    if a.queued {
        return;
    }
    a.queued = true;
    state.insert_idle_woken(|state| {
        state.access.queued = false;
        sync(state);
    });
}

fn surface_of(p: Popup) -> Surface {
    match p {
        Popup::TrayFlyout => Surface::TrayFlyout,
        Popup::TaskPreview => Surface::TaskPreview,
        Popup::SnapPicker => Surface::SnapPicker,
        Popup::Projector => Surface::Projector,
        Popup::NotifyCenter => Surface::NotifyCenter,
        Popup::Calendar => Surface::Calendar,
        Popup::Displays => Surface::Displays,
        Popup::Menu => Surface::Menus,
        Popup::Launcher => Surface::Launcher,
        Popup::StartPanel => Surface::StartPanel,
        Popup::ClipView => Surface::ClipView,
        Popup::EmojiView => Surface::EmojiView,
        Popup::Switcher => Surface::Switcher,
        Popup::Overview => Surface::Overview,
    }
}

/// The surfaces with a tree. Under the desktop's lock only the lock's own: its screen while it
/// shows (a locker client publishes its own) and the power menu it opens, all the seal left open.
fn surfaces(state: &State) -> Vec<Surface> {
    if state.desktop_locked() {
        let shown = [
            crate::lockview::desk_screen_shows(state).then_some(Surface::Lock),
            Popup::Menu.is_open(state).then_some(Surface::Menus),
        ];
        return shown.into_iter().flatten().collect();
    }
    let mut v: Vec<Surface> = state
        .bars
        .iter()
        .filter(|b| state.layout_box(Some(&b.output)).width > 0)
        .map(|b| Surface::Taskbar(b.tree))
        .collect();
    v.extend(Popup::open(state).map(surface_of));
    let open = [
        (crate::keysheetview::is_shown(state), Surface::KeySheet),
        (state.panels.colorpick.is_some(), Surface::ColorPick),
        (state.panels.region.is_some(), Surface::Region),
        (true, Surface::Balloons),
        (state.widgets_shown(), Surface::Widgets),
        (state.desktop_access_shown(), Surface::Desktop),
        (state.greeter.login.is_some(), Surface::Greeter),
    ];
    v.extend(open.into_iter().filter_map(|(on, x)| on.then_some(x)));
    v.extend(state.mini_views.ids().map(Surface::MiniView));
    v.extend((state.dialogs.views.iter()).map(|d| Surface::Dialog(d.id)));
    v.extend(
        (state.windows.iter())
            .filter(|w| w.mapped && w.has_frame() && w.geom.chrome.decorated)
            .filter(|w| state.on_current_desktop(w.id) && !state.minimized_along_chain(w.id))
            .filter(|w| !state.is_sheet(w.id))
            .map(|w| Surface::Frame(w.id)),
    );
    v
}

/// Window `w`'s frame as a reader sees it: its title bar with the window menu, the caption
/// buttons and the tab strip, placed where the frame stands.
fn frame_tree(state: &State, w: WindowId) -> Option<Tree> {
    let win = state.win(w)?;
    let title = win.title();
    let mut t = root(Role::Window, &title, win.frame_rect());
    let strip = (state.tabs.groups.group_of(w).is_some())
        .then_some(|t: &mut Tree, bar| state.strip_access(w, t, bar));
    reprisekit::frame::access(
        &win.geom,
        reprisekit::frame::icon_area(&state.config.theme.metrics),
        &title,
        win.maximized,
        strip,
        &mut t,
        reprisekit::access::ROOT,
    );
    Some(t)
}

/// Republish after a frame changed size or place, or the desktop's widgets or icons redrew, while
/// a reader holds any tree.
pub fn frame_changed(state: &mut State) {
    if state.access.slots.iter().any(|x| x.active) {
        touch(state);
    }
}

fn tree(state: &State, surface: Surface) -> Option<Tree> {
    match surface {
        Surface::Taskbar(t) => state.bar(t).map(|b| state.taskbar_access(b)),
        Surface::Menus => state.menus_access(),
        Surface::Switcher => state.switcher_access(),
        Surface::Overview => state.overview_access(),
        Surface::Dialog(id) => state.dialog_access(id),
        Surface::Launcher => state.launcher_access(),
        Surface::StartPanel => state.start_panel_access(),
        Surface::TrayFlyout => crate::trayflyout::access(state),
        Surface::TaskPreview => crate::taskpreview::access(state),
        Surface::MiniView(id) => crate::miniview::access(state, id),
        Surface::SnapPicker => crate::snappickerview::access(state),
        Surface::Projector => crate::projectorview::access(state),
        Surface::ClipView => state.clipview_access(),
        Surface::EmojiView => state.emoji_access(),
        Surface::Calendar => crate::calendarview::access(state),
        Surface::Displays => crate::displaysview::access(state),
        Surface::NotifyCenter => crate::notifycenter::access(state),
        Surface::KeySheet => crate::keysheetview::access(state),
        Surface::ColorPick => crate::colorpickview::access(state),
        Surface::Region => crate::regionview::access(state),
        Surface::Balloons => Some(crate::notifyview::access(state)),
        Surface::Widgets => state.widgets_access(),
        Surface::Desktop => state.desktop_access(),
        Surface::Frame(w) => frame_tree(state, w),
        Surface::Lock => crate::lockview::access(state),
        Surface::Greeter => crate::greeterview::access(state),
    }
}

/// Whether `s` takes the seat's keyboard from the focused window: the
/// menus, the Glass Start menu, the launcher, the overview and the clock's
/// popup, which take every key while open and give the window back when
/// they close without acting. The clipboard history and the emoji picker type into the
/// window, so it keeps the keyboard; a dialog takes it on its own, the
/// taskbar too (`barkeys`), and the switcher ends on a window.
fn takes_keyboard(s: Surface) -> bool {
    matches!(
        s,
        Surface::Menus
            | Surface::StartPanel
            | Surface::Launcher
            | Surface::Overview
            | Surface::Calendar
    )
}

/// Whether the seat's keyboard leaves the focused window: `focus` takes
/// it ([`takes_keyboard`]), or a balloon's reply field has the keys
/// (`reply`), so an input method serves the field instead of the window.
fn takes_keys(focus: Option<Surface>, reply: bool) -> bool {
    reply || focus.is_some_and(takes_keyboard)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandOff {
    /// A popup that takes every key opened while a client's popup (a
    /// menu, a popover) holds the keyboard under its grab: close the
    /// client's popup, then take the keyboard from its window.
    Dismiss,
    /// A popup that takes every key opened over a window holding the
    /// keyboard: take it.
    Take,
    /// The popup is gone, no tree has the focus and nobody took the
    /// keyboard meanwhile: give it back to the window.
    GiveBack,
    /// The popup is gone but the keyboard went elsewhere (another
    /// window, a dialog, the taskbar, the lock): forget the loan.
    Forget,
    Keep,
}

/// [`HandOff`] for a pass where `popup` is whether a [`takes_keyboard`]
/// surface has the focus, `grabbed` whether a client popup's grab holds
/// the seat, `lent` whether one took the keyboard already, `held` whether
/// a client surface holds the seat's keyboard, `window` whether a window
/// is the active one, and `tree` whether any of the compositor's trees
/// has the focus.
fn hand_off(
    popup: bool,
    grabbed: bool,
    lent: bool,
    held: bool,
    window: bool,
    tree: bool,
) -> HandOff {
    match (popup, lent) {
        (true, _) if grabbed => HandOff::Dismiss,
        (true, false) if held && window => HandOff::Take,
        (false, true) if !held && window && !tree => HandOff::GiveBack,
        (false, true) if held || !window => HandOff::Forget,
        _ => HandOff::Keep,
    }
}

/// Move the seat's keyboard for open popups: a popup that takes every key ([`takes_keyboard`]) takes it from the window before its tree claims the focus and hands it back, as a fresh enter, when it lets go. A client's open popup closes first: its grab would keep the keyboard on it.
fn move_keyboard(state: &mut State, focus: Option<Surface>) {
    let held = state.seat.get_keyboard().and_then(|k| k.current_focus());
    let grabbed = crate::popupgrab::open(state);
    let reply = crate::notifyview::reply_focused(state);
    let step = hand_off(
        takes_keys(focus, reply),
        grabbed,
        state.access.lent.is_some(),
        held.is_some(),
        state.focused.is_some(),
        focus.is_some() || reply,
    );
    match step {
        // The keyboard is back on the popup's parent: take it from there,
        // or take it again when ours already holds the loan.
        HandOff::Dismiss => {
            if !crate::popupgrab::dismiss(state) {
                return;
            }
            if state.access.lent.is_some() {
                state.enter_keyboard(None);
            } else {
                move_keyboard(state, focus);
            }
        }
        HandOff::Take => {
            state.enter_keyboard(None);
            let now = state.seat.get_keyboard().and_then(|k| k.current_focus());
            if now.is_none() {
                state.access.lent = held;
            }
        }
        HandOff::GiveBack => {
            let lent = state.access.lent.take();
            let Some(w) = state.focused else { return };
            let own = state.win(w).map(|x| x.wl_surface().clone());
            // The window's own surface, or one of its client's it held (a
            // popup of it) that is still there.
            let same = |s: &WlSurface| {
                s.is_alive() && own.as_ref().is_some_and(|o| o.client() == s.client())
            };
            match lent.filter(same) {
                Some(s) if !state.desktop_locked() => state.enter_keyboard(Some(s)),
                _ => state.claim_keyboard(w),
            }
        }
        HandOff::Forget => state.access.lent = None,
        HandOff::Keep => {}
    }
}

/// Move the seat's keyboard now rather than at the next sync: the clock's popup gives a window its
/// keyboard back as it closes, before the bind that closed it opens a panel at the window's caret,
/// and Clipboard History and the emoji picker before they type into the window.
pub fn settle_keyboard(state: &mut State) {
    let focus = focus_of(&keyboard(state));
    move_keyboard(state, focus);
}

/// Match the adapters to the open surfaces, send each held tree what changed, then move the keyboard focus: away from the surface losing it before onto the one gaining it, so a reader hears them in order. The seat's keyboard moves around that ([`move_keyboard`]), so the window's adapter hears it lose and regain the focus around a popup.
fn sync(state: &mut State) {
    #[cfg(test)]
    {
        state.access.syncs += 1;
    }
    let focus = focus_of(&keyboard(state));
    let popup = takes_keys(focus, crate::notifyview::reply_focused(state));
    if popup {
        move_keyboard(state, focus);
    }
    if let Some(tx) = state.access.tx.clone().filter(|_| state.access.bus) {
        publish(state, &tx, focus);
    }
    if !popup {
        move_keyboard(state, focus);
    }
}

fn publish(state: &mut State, tx: &Sender<Msg>, focus: Option<Surface>) {
    let live = surfaces(state);
    let mut slots = std::mem::take(&mut state.access.slots);
    slots.retain_mut(|slot| {
        let keep = live.contains(&slot.surface);
        if !keep && slot.focused {
            slot.adapter.update_window_focus_state(false);
        }
        keep
    });
    for &s in &live {
        if !slots.iter().any(|x| x.surface == s) {
            slots.push(Slot::new(s, tx));
        }
    }
    for slot in slots.iter_mut().filter(|x| x.active) {
        let (surface, published) = (slot.surface, &mut slot.published);
        slot.adapter.update_if_active(|| {
            let t = tree(state, surface).unwrap_or_else(|| Tree::window("", (0, 0)));
            published.update(t)
        });
    }
    let shown: Vec<_> = (slots.iter())
        .map(|x| (x.surface, x.active, x.focused))
        .collect();
    for (i, on) in focus_moves(&shown, focus) {
        slots[i].adapter.update_window_focus_state(on);
        slots[i].focused = on;
    }
    state.access.slots = slots;
}

/// What each slot, given as (surface, a reader holds it, it has the window focus), tells its
/// adapter as the focus moves to `focus`: every slot but `focus`'s loses it, a reader on it or not
/// (an idle adapter keeps the state for the reader to come), before `focus`'s slot takes it while
/// a reader holds it.
fn focus_moves(slots: &[(Surface, bool, bool)], focus: Option<Surface>) -> Vec<(usize, bool)> {
    let lose = (slots.iter().enumerate())
        .filter(|(_, (s, _, focused))| *focused && focus != Some(*s))
        .map(|(i, _)| (i, false));
    let take = (slots.iter())
        .position(|(s, active, focused)| *active && !focused && focus == Some(*s))
        .map(|i| (i, true));
    lose.chain(take).collect()
}

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

/// Whether `hit` lands on `surface`: a reader's click goes nowhere else,
/// not to a surface standing over the node it asked about.
fn lands_on(state: &State, surface: Surface, hit: &Hit) -> bool {
    match (surface, hit) {
        (Surface::Taskbar(t), Hit::Taskbar { bar, .. }) => *bar == t,
        (Surface::Dialog(id), Hit::Dialog { index, .. }) => {
            state.dialogs.views.get(*index).is_some_and(|v| v.id == id)
        }
        (Surface::Frame(w), Hit::Frame { window, .. }) => *window == w,
        (Surface::MiniView(m), Hit::MiniView { id, .. }) => *id == m,
        (Surface::Menus, Hit::Menu { .. })
        | (Surface::Switcher, Hit::Switcher { .. })
        | (Surface::Overview, Hit::Overview { .. })
        | (Surface::Launcher, Hit::Launcher { .. })
        | (Surface::StartPanel, Hit::StartPanel { .. })
        | (Surface::ClipView, Hit::ClipView { .. })
        | (Surface::EmojiView, Hit::EmojiView { .. })
        | (Surface::Calendar, Hit::Calendar { .. })
        | (Surface::Displays, Hit::Displays { .. })
        | (Surface::TrayFlyout, Hit::TrayFlyout { .. })
        | (Surface::TaskPreview, Hit::TaskPreview { .. })
        | (Surface::Balloons, Hit::Notification)
        | (Surface::NotifyCenter, Hit::NotifyCenter)
        | (Surface::Widgets, Hit::DeskWidget { .. })
        | (Surface::Desktop, Hit::Desktop { .. }) => true,
        _ => false,
    }
}

/// Carry out a reader's `req` on a node of `surface`'s tree as last
/// published: the click `reprisekit::access::gesture` picks, at the
/// node's middle, if that point still lands on the surface. Focus on a
/// taskbar item gives the bar the keyboard there; on a menu row it
/// lights the row; on a switcher, overview or launcher row it moves the
/// selection there; on a dialog's button or a Start panel spot it moves
/// the keyboard there unpressed. A row out of view is scrolled in first
/// ([`reveal`]); after anything but ScrollIntoView the trees are published
/// again and `req` acts on the row in view.
fn act(state: &mut State, surface: Surface, req: Request) {
    // Any program in the session could send these: the lock takes none. The login screen takes
    // only keys, like the lock it draws.
    if matches!(surface, Surface::Lock | Surface::Greeter) {
        return;
    }
    // A move publishes nothing on its own: aim at where the frame stands now.
    if let Surface::Frame(_) = surface {
        sync(state);
    }
    let route = |state: &State| {
        (state.access.slots.iter())
            .find(|x| x.surface == surface && x.active)
            .map_or(Route::None, |x| x.published.route(req))
    };
    let target = match route(state) {
        Route::Reveal { reveal: r, then } => {
            reveal(state, surface, r);
            if !then {
                return;
            }
            sync(state);
            match route(state) {
                Route::Act(t) => t,
                _ => return,
            }
        }
        Route::Act(t) => t,
        Route::None => return,
    };
    let Some(hit) = uncover(state, surface, req.act, target.at) else {
        return;
    };
    if !lands_on(state, surface, &hit) {
        log::debug!("access: {req:?} on {surface:?} lands on {hit:?}; dropped");
        return;
    }
    if let (Act::Focus, Hit::Taskbar { bar, hit }) = (req.act, &hit)
        && *hit != reprisekit::taskbar::TaskbarHit::Nothing
    {
        state.focus_bar_item(*bar, *hit);
        return;
    }
    if open_icon(state, req.act, &hit) {
        return;
    }
    if (req.act, &hit) == (Act::Focus, &Hit::NotifyCenter) {
        crate::notifycenter::select_at(state, target.at.0, target.at.1);
        return;
    }
    if let (Act::Focus, Hit::StartPanel { spot: Some(s) }) = (req.act, &hit) {
        state.start_panel_focus(*s);
        return;
    }
    if req.act == Act::Focus && select(state, &hit) {
        return;
    }
    match reprisekit::access::gesture(req.act, target) {
        Some(Gesture::Click(at)) => click(state, at, BTN_LEFT),
        Some(Gesture::RightClick(at)) => click(state, at, BTN_RIGHT),
        Some(Gesture::Hover(_)) => {
            if let Hit::Menu { depth, row } = hit {
                state.menu_hover(depth, row);
            }
        }
        Some(Gesture::Focus(at)) => {
            if let Hit::Dialog { index, .. } = hit {
                focus_dialog(state, index, at);
            }
        }
        None => {}
    }
}

/// What a reader's `act` at layout point `at` on `surface` lands on, once what covers it there
/// is out of the way: a frame another window covers comes up, a kept touchpad swipe springs
/// back on a click with the overview it was fading in, and a client's flyout closes on a
/// click, where a user's click would only close it. None when the click is spent closing a
/// flyout over its own tray icon, all a user's click there does.
fn uncover(state: &mut State, surface: Surface, act: Act, at: (f64, f64)) -> Option<Hit> {
    if matches!(act, Act::Click | Act::ContextMenu) {
        state.drop_kept_swipe();
    }
    let mut hit = state.scene_hit(Point::from(at));
    if let Surface::Frame(w) = surface
        && !lands_on(state, surface, &hit)
    {
        state.focus_window(w);
        hit = state.scene_hit(Point::from(at));
    }
    if matches!(act, Act::Click | Act::ContextMenu)
        && let Hit::Surface { surface: s, .. } = &hit
    {
        let owner = state.surface_pid(s);
        if crate::layer::close_flyout(state, s) {
            hit = state.scene_hit(Point::from(at));
            if let Hit::Taskbar {
                bar,
                hit: reprisekit::taskbar::TaskbarHit::Tray(i),
            } = hit
                && owner.is_some()
                && crate::tray::item_pid(state, bar, i) == owner
            {
                return None;
            }
        }
    }
    Some(hit)
}

/// A reader's focus on a switcher, overview or launcher row, whose click switches or launches, or
/// on a desktop icon, whose click may open it: the row or icon takes the selection (the desktop
/// the keyboard) and nothing else happens. False for any other `hit`.
fn select(state: &mut State, hit: &Hit) -> bool {
    match *hit {
        Hit::Desktop { index: Some(i) } => {
            state.focus_desktop();
            state.select_icon(Some(i));
        }
        Hit::Switcher { cell: Some(i) } => state.switcher_select(i),
        Hit::Overview { cell: Some(i) } => state.overview_select(i),
        Hit::Launcher {
            hit: reprisekit::controls::launcher::Hit::Row(p),
        } => state.launcher_highlight(p),
        _ => return false,
    }
    true
}

/// A reader's click on a desktop icon: it is selected and opens, as a double click would. False
/// for any other `act` or `hit`.
fn open_icon(state: &mut State, act: Act, hit: &Hit) -> bool {
    let (Act::Click, &Hit::Desktop { index: Some(i) }) = (act, hit) else {
        return false;
    };
    state.select_icon(Some(i));
    state.open_icon(i);
    true
}

/// Give the keyboard to what lies at layout point `at` on dialog `index`, pressing nothing, with
/// its focus rectangle shown.
fn focus_dialog(state: &mut State, index: usize, at: (f64, f64)) {
    let px = state.config.theme.fonts.size_px;
    let Some(v) = state.dialogs.views.get_mut(index) else {
        return;
    };
    let at = (at.0 as i32 - v.x, at.1 as i32 - v.y);
    if crate::dialogview::reader_focus(&mut v.dialog, &mut v.cues, &v.layout, at, &state.text, px) {
        state.redraw_dialog(index);
    }
}

/// Scroll the list at `r.at` so its row `r.row` shows, for a reader's action on a row out of
/// view: a dialog's list, the clipboard history's or the emoji picker's.
fn reveal(state: &mut State, surface: Surface, r: Reveal) {
    let hit = state.scene_hit(Point::from(r.at));
    if !lands_on(state, surface, &hit) {
        log::debug!("access: reveal on {surface:?} lands on {hit:?}; dropped");
        return;
    }
    match hit {
        Hit::Dialog { index, .. } => {
            let px = state.config.theme.fonts.size_px;
            let Some(v) = state.dialogs.views.get_mut(index) else {
                return;
            };
            let (x, y) = (r.at.0 as i32 - v.x, r.at.1 as i32 - v.y);
            let out = v.dialog.reveal(&v.layout, (x, y), r.row, &state.text, px);
            if out == crate::dialog::Outcome::Redraw {
                state.redraw_dialog(index);
            }
        }
        Hit::ClipView { .. }
            if (state.panels.clipview.as_mut()).is_some_and(|v| v.model.reveal(r.row)) =>
        {
            state.redraw_clipview();
        }
        Hit::EmojiView { .. }
            if (state.panels.emojiview.as_mut()).is_some_and(|v| v.model.reveal(r.row)) =>
        {
            state.redraw_emoji();
        }
        _ => {}
    }
}

/// Click pointer `button` at layout point `at` as a press and release would, without moving the pointer: the press goes through the consent gate (`State::consent_refuses_down`) and `State::press`, the release through the interaction it started, with `State::pointer_location` reading `at` meanwhile. No client hears the click. Nothing happens while locked. What the pointer holds ends first ([`let_go`]); afterwards the pointer shows what it hovers, its client's cursor where that client kept it.
pub fn click(state: &mut State, at: (f64, f64), button: u32) {
    if state.desktop_locked() {
        return;
    }
    let focus = |s: &State| s.seat.get_pointer().and_then(|p| p.current_focus());
    let before = (focus(state), state.cursor.clone());
    let_go(state);
    let real = state.pointer_location();
    let pos = Point::from(at);
    state.access.click_at = Some(pos);
    if state.switcher.is_open() {
        state.switcher_press(button);
        state.switcher_release(button);
    } else if state.overview.view.is_some() {
        state.overview_press(button);
        state.overview_release(button);
    } else if state.consent_refuses_down(pos) {
        // A consent prompt takes a reader's click as it takes the pointer's.
    } else {
        state.press(button, pos, InputTime::now());
        state.start_panel_release();
        if state.interaction != Interaction::Idle {
            state.end_interaction();
        }
    }
    state.access.click_at = None;
    state.repoint(real, InputTime::now());
    // A client sets its cursor on enter: one that kept the pointer would not set it again over
    // the cursor the click's interaction left.
    if before.0.is_some()
        && focus(state) == before.0
        && state.cursor != before.1
        && !state.inputproto.captured()
    {
        state.cursor = before.1;
        state.redraw_cursor();
    }
    state.redraw_all();
}

/// End what the pointer holds before [`click`]: a keyboard move or size commits, as a
/// press would commit it; a drag drops nothing, and a held button lets go as when an overlay
/// takes the pointer (`State::release_all_buttons`).
fn let_go(state: &mut State) {
    if state.interaction.is_keyboard() {
        state.end_interaction();
    }
    state.cancel_drag();
    state.release_all_buttons(InputTime::now());
}

/// Tell a listening screen reader about key `k` (xkb keycode `code`),
/// pressed or released, while one of the compositor's trees has the
/// keyboard. Call before the key updates the keyboard's state, so the
/// text is what the key types.
pub fn echo_key(state: &mut State, code: Keycode, k: &KeyPress, time: u32) {
    if !state.access.slots.iter().any(|x| x.active) {
        return;
    }
    let Some(note) = key_note(state, code, k, time) else {
        return;
    };
    state
        .access
        .keys
        .get_or_insert_with(KeyEcho::spawn)
        .send(note);
}

/// What `echo_key` reports, or None. Never under the desktop's lock or at the login screen: every
/// key typed there goes to its fields. The computer's own keys in lock mode never get here
/// (`console::keys`).
fn key_note(state: &mut State, code: Keycode, k: &KeyPress, time: u32) -> Option<KeyNote> {
    let greeter = state.host == crate::compositor::Host::Greeter;
    if state.desktop_locked() || greeter || focus_of(&keyboard(state)).is_none() {
        return None;
    }
    let kb = state.seat.get_keyboard()?;
    let keysym = k.syms.first().copied().unwrap_or(0);
    let typed = kb.with_xkb_state(state, |ctx| {
        let x = ctx.xkb().lock().unwrap();
        // SAFETY: the state is only read; no reference outlives the lock.
        crate::editkeys::KeyText::of_key(unsafe { x.state() }, code)
    });
    let typed = typed.filter(|t| t.as_str().chars().all(|c| !c.is_control()));
    let text = match &typed {
        Some(t) => t.as_str().to_string(),
        None => smithay::input::keyboard::xkb::keysym_get_name(
            smithay::input::keyboard::Keysym::new(keysym),
        ),
    };
    Some(KeyNote {
        pressed: k.pressed,
        keysym,
        keycode: code.raw(),
        mods: crate::keys::mask(&kb.modifier_state()),
        time,
        text: Zeroizing::new(text),
        is_text: typed.is_some(),
    })
}

/// Run `f` once, on a thread of its own: when the returned trigger runs or drops, or after
/// `at_most`.
fn first_of(
    at_most: std::time::Duration,
    f: impl FnOnce() + Send + 'static,
) -> impl FnOnce() + Send + 'static {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _ = rx.recv_timeout(at_most);
        f();
    });
    move || drop(tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trees_sync_when_the_last_window_closes_and_when_a_layer_takes_the_keys() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let desk = crate::harness::scratch().join("access-desktop-focus");
        let _ = std::fs::remove_dir_all(&desk);
        std::fs::create_dir_all(&desk).unwrap();
        crate::desktopview::create(&mut h.state, desk, Default::default(), None);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "one", 300, 200);
        h.run_for(20);
        let synced = h.state.access.syncs;
        c.destroy(t);
        h.roundtrip(&mut c);
        h.run_for(20);
        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::Desktop));
        assert!(
            h.state.access.syncs > synced,
            "the close moves the focus to the desktop"
        );

        let synced = h.state.access.syncs;
        h.map_flyout(&mut c);
        h.run_for(20);
        assert!(
            h.state.layers_shell.focused.is_some(),
            "the layer has the keys"
        );
        assert_ne!(focus_of(&keyboard(&h.state)), Some(Surface::Desktop));
        assert!(
            h.state.access.syncs > synced,
            "the layer takes the focus from the desktop"
        );

        h.state.access.queued = false;
        h.state.enter_keyboard(None);
        assert!(h.state.access.queued, "a keyboard move alone queues a sync");
    }

    #[test]
    fn the_desktop_lists_its_icons_has_the_focus_without_a_window_and_a_click_opens_one() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let desk = crate::harness::scratch().join("access-desktop");
        let _ = std::fs::remove_dir_all(&desk);
        std::fs::create_dir_all(desk.join("Stuff")).unwrap();
        std::fs::write(desk.join("diary.txt"), "").unwrap();
        crate::desktopview::create(&mut h.state, desk, Default::default(), None);
        h.state.rescan_desktop();
        let at = |s: &State, name: &str| {
            let v = s.desktop.as_ref().unwrap();
            v.entries.iter().position(|e| e.name == name).unwrap()
        };
        let diary = at(&h.state, "diary.txt");
        h.state.select_icon(Some(diary));

        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::Desktop));
        let tree = tree(&h.state, Surface::Desktop).expect("the desktop's tree");
        let pane = tree.get(reprisekit::access::ROOT).unwrap();
        assert_eq!((pane.role(), pane.label()), (Role::Pane, Some("Desktop")));
        let list = tree.find(Role::ListBox, "Desktop").expect("the icon list");
        let names: Vec<_> = (tree.get(list).unwrap().children().iter())
            .map(|&id| tree.get(id).unwrap().label().unwrap_or("").to_string())
            .collect();
        let v = h.state.desktop.as_ref().unwrap();
        let entries = &v.entries;
        let mut by_place: Vec<usize> = (0..entries.len()).collect();
        by_place.sort_by_key(|&i| (v.cells[i].x, v.cells[i].y));
        let labels: Vec<_> = by_place.iter().map(|&i| entries[i].label.clone()).collect();
        assert_eq!(
            names, labels,
            "an option per icon, by its label, down each column"
        );
        let stuff = tree.find(Role::ListBoxOption, "Stuff").unwrap();
        assert_eq!(tree.get(stuff).unwrap().description(), Some("File Folder"));
        let focused = tree.get(tree.focus()).unwrap();
        assert_eq!(focused.label(), Some(entries[diary].label.as_str()));
        assert_eq!(focused.is_selected(), Some(true));
        let cell = h.state.desktop.as_ref().unwrap().cells[diary];
        let b = tree.focus_bounds().unwrap();
        assert_eq!(
            (b.x0, b.y0),
            (f64::from(cell.x), f64::from(cell.y)),
            "where it is drawn"
        );
        let root = tree
            .get(reprisekit::access::ROOT)
            .unwrap()
            .bounds()
            .unwrap();
        assert!(
            root.width() == 1024.0 && root.height() > 0.0,
            "the usable area: {root:?}"
        );

        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        assert_ne!(
            focus_of(&keyboard(&h.state)),
            Some(Surface::Desktop),
            "a window has the keys"
        );

        let stuff = at(&h.state, "Stuff");
        let hit = Hit::Desktop { index: Some(stuff) };
        assert!(!open_icon(&mut h.state, Act::Focus, &hit));
        assert!(open_icon(&mut h.state, Act::Click, &hit));
        assert!(h.state.desktop.as_ref().unwrap().selection.is(stuff));
        assert!(!crate::spawn::recorded().is_empty(), "the click opens it");
    }

    #[test]
    fn a_readers_focus_on_an_icon_selects_it_and_opens_nothing_even_twice_or_with_single_click() {
        for single in [false, true] {
            crate::spawn::record();
            let text = format!("[folders]\nsingle_click = {single}\n");
            let config = crate::config::Config::parse(&text).unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", 1024, 768);
            let desk = crate::harness::scratch().join(format!("access-desktop-focus-{single}"));
            let _ = std::fs::remove_dir_all(&desk);
            std::fs::create_dir_all(desk.join("Stuff")).unwrap();
            crate::desktopview::create(&mut h.state, desk, Default::default(), None);
            h.state.rescan_desktop();
            let mut c = h.connect();
            h.map_toplevel(&mut c, "one", 300, 200);
            let v = h.state.desktop.as_ref().unwrap();
            let stuff = v.entries.iter().position(|e| e.name == "Stuff").unwrap();
            for _ in 0..2 {
                assert!(select(&mut h.state, &Hit::Desktop { index: Some(stuff) }));
            }
            h.run_for(20);
            assert!(h.state.desktop.as_ref().unwrap().selection.is(stuff));
            assert_eq!(
                h.state.focused, None,
                "single_click {single}: the desktop has the keys"
            );
            let spawned = crate::spawn::recorded();
            assert!(
                spawned.is_empty(),
                "single_click {single}: nothing opens: {spawned:?}"
            );
        }
    }

    #[test]
    fn a_readers_focus_on_a_switcher_or_overview_row_selects_it_and_switches_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        for app in ["one", "two", "three"] {
            h.map_toplevel(&mut c, app, 300, 200);
        }
        let front = h.state.focused;
        h.state.open_switcher(crate::keys::MOD_ALT);
        assert!(select(&mut h.state, &Hit::Switcher { cell: Some(2) }));
        let panel = h.state.switcher.panel.as_ref().expect("the panel stays up");
        assert_eq!(panel.selected, 2);
        assert_eq!(h.state.focused, front, "no window switched");
        h.state.switcher_cancel();
        h.state.open_overview();
        assert!(select(&mut h.state, &Hit::Overview { cell: Some(1) }));
        let v = h
            .state
            .overview
            .view
            .as_ref()
            .expect("the overview stays up");
        assert_eq!(v.model.selected, 1);
        assert_eq!(h.state.focused, front, "no window activated");
        assert!(
            !select(&mut h.state, &Hit::Desktop { index: None }),
            "another hit takes the click"
        );
    }

    #[test]
    fn a_readers_click_on_a_taskbar_button_under_a_flyout_closes_the_flyout_and_reaches_the_bar() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let bar = h.state.bars[0].tree;
        let at = (40.0, 754.0);
        assert!(
            matches!(h.state.scene_hit(Point::from(at)), Hit::Taskbar { .. }),
            "the bar is at {at:?}"
        );
        let f = h.map_flyout(&mut c);
        assert!(
            matches!(h.state.scene_hit(Point::from(at)), Hit::Surface { .. }),
            "the flyout covers the bar"
        );
        let focus = uncover(&mut h.state, Surface::Taskbar(bar), Act::Focus, at).expect("a hit");
        assert!(
            matches!(focus, Hit::Surface { .. }),
            "a focus closes nothing"
        );
        let click = uncover(&mut h.state, Surface::Taskbar(bar), Act::Click, at).expect("a hit");
        assert!(
            lands_on(&h.state, Surface::Taskbar(bar), &click),
            "the click lands on the bar"
        );
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.layers_closed,
            [f],
            "the flyout's client hears closed"
        );
    }

    #[test]
    fn a_readers_click_on_a_flyouts_own_tray_icon_only_closes_the_flyout() {
        use crate::tray::{TrayEvent, TrayItem};
        use reprisekit::taskbar::TaskbarHit;
        use std::os::fd::AsRawFd;
        const VOLUME: i32 = i32::MAX - 719;
        const OTHER: i32 = i32::MAX - 720;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (tx, wake, _heard) = crate::tray::headless(&mut h.state);
        let item = TrayItem {
            id: "volume".into(),
            key: "volume".into(),
            service: "volume".into(),
            path: "/StatusNotifierItem".into(),
            title: "Volume".into(),
            tooltip: String::new(),
            icon_name: None,
            icon_theme_path: None,
            pixmaps: std::sync::Arc::from([]),
            named: std::sync::Arc::from([]),
            menu_path: None,
            passive: false,
            pid: Some(VOLUME),
            ..Default::default()
        };
        tx.send(TrayEvent::Added(item)).expect("send");
        // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
        let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
        assert_eq!(wrote, 8);
        h.dispatch();
        let tree = h.state.bars[0].tree;
        let y = 754.0;
        let bar = h.state.bar(tree).expect("bar");
        let x = (0..1024)
            .map(f64::from)
            .find(|&x| matches!(h.state.bar_hit(bar, x, y), TaskbarHit::Tray(_)))
            .expect("the Volume icon on the bar");
        let at = (x + 2.0, y);

        let mut own = h.connect_as(VOLUME);
        let f = h.map_flyout(&mut own);
        let hit = uncover(&mut h.state, Surface::Taskbar(tree), Act::Click, at);
        assert_eq!(hit, None, "the click is spent closing the flyout");
        h.roundtrip(&mut own);
        assert_eq!(own.side.layers_closed, [f], "the flyout closes");

        let mut other = h.connect_as(OTHER);
        h.map_flyout(&mut other);
        let hit = uncover(&mut h.state, Surface::Taskbar(tree), Act::Click, at);
        assert!(
            matches!(
                hit,
                Some(Hit::Taskbar {
                    hit: TaskbarHit::Tray(_),
                    ..
                })
            ),
            "another program's flyout closes and the click reaches the icon"
        );
    }

    /// A point on the Start button of the first bar.
    fn start_button(h: &crate::harness::Harness) -> (f64, f64) {
        use reprisekit::taskbar::TaskbarHit;
        let bar = h.state.bar(h.state.bars[0].tree).expect("bar");
        let y = 754.0;
        let x = (0..1024)
            .map(f64::from)
            .find(|&x| h.state.bar_hit(bar, x, y) == TaskbarHit::Start)
            .expect("the Start button");
        (x + 8.0, y)
    }

    fn start_open(s: &State) -> bool {
        !s.menus.is_empty() || s.start_panel.is_some()
    }

    #[test]
    fn a_readers_click_while_a_button_is_held_lets_it_go_and_clicks() {
        use crate::harness::LEFT;
        for caption in [true, false] {
            let what = if caption {
                "a caption drag"
            } else {
                "a press in the window"
            };
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            let w = h.state.win(t.id).expect("the window");
            let part = if caption {
                w.geom.caption
            } else {
                w.geom.client
            };
            let (px, py) = (
                f64::from(w.x + part.x + part.width / 2),
                f64::from(w.y + part.y + part.height / 2),
            );
            h.pointer_to(px, py);
            h.button(LEFT, true);
            h.pointer_to(px + 40.0, py + 30.0);
            h.state.settle_moves();
            let held = h.state.win(t.id).expect("the window").frame_rect();
            assert_eq!(
                matches!(h.state.interaction, Interaction::Move { .. }),
                caption,
                "{what}: only a caption press moves the window"
            );
            let start = start_button(&h);
            click(&mut h.state, start, BTN_LEFT);
            assert_eq!(
                h.state.interaction,
                Interaction::Idle,
                "{what}: the gesture ends"
            );
            assert_eq!(h.state.buttons_down, 0, "{what}: no button counts as down");
            assert!(start_open(&h.state), "{what}: the click opens Start");
            h.button(LEFT, false);
            h.state.settle_moves();
            h.roundtrip(&mut c);
            let heard: &[(u32, bool)] = if caption {
                &[]
            } else {
                &[(LEFT, true), (LEFT, false)]
            };
            assert_eq!(
                c.side.buttons, heard,
                "{what}: the window hears the release once"
            );
            assert_eq!(
                h.state.win(t.id).expect("the window").frame_rect(),
                held,
                "{what}: the window stays where the gesture left it"
            );
            assert!(
                start_open(&h.state),
                "{what}: the late release leaves Start open"
            );
        }
    }

    /// A point whose hit `want` takes.
    fn find(s: &State, want: impl Fn(&State, &Hit) -> bool) -> (f64, f64) {
        (0..768)
            .step_by(2)
            .flat_map(|y| {
                (0..1024)
                    .step_by(2)
                    .map(move |x| (f64::from(x), f64::from(y)))
            })
            .find(|&p| want(s, &s.scene_hit(p.into())))
            .expect("the target")
    }

    #[test]
    fn a_readers_click_leaves_the_pointer_where_it_was_and_as_it_looked() {
        use reprisekit::classic::frame::{CaptionButton, FrameHit};
        use reprisekit::controls::menu::MenuItem;
        use reprisekit::taskbar::TaskbarHit;
        use smithay::input::pointer::{CursorIcon, CursorImageStatus};
        type Want<'a> = &'a dyn Fn(&State, &Hit) -> bool;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let other = h.map_toplevel(&mut c, "first.app", 300, 200);
        h.state.move_to(other.id, 600, 300);
        let t = h.map_toplevel(&mut c, "second.app", 300, 200);
        h.state.move_to(t.id, 50, 50);
        h.dispatch();
        let w = h.state.win(t.id).expect("the window");
        let client = w.geom.client;
        h.pointer_to(
            f64::from(w.x + client.x + client.width / 2),
            f64::from(w.y + client.y + client.height / 2),
        );
        let focus = h.state.seat.get_pointer().and_then(|p| p.current_focus());
        assert!(focus.is_some(), "the window has the pointer");
        let real = h.state.pointer_location();
        let text = CursorImageStatus::Named(CursorIcon::Text);
        h.state.cursor = text.clone();
        let bar = |b: TaskbarHit| move |_: &State, hit: &Hit| matches!(hit, Hit::Taskbar { hit, .. } if *hit == b);
        let row = |s: &State, hit: &Hit| match hit {
            Hit::Menu {
                depth,
                row: Some(r),
            } => matches!(
                s.menus.get(*depth).and_then(|m| m.items.get(*r)),
                Some(MenuItem::Entry { label, .. }) if label.contains("Programs")
            ),
            _ => false,
        };
        let other = other.id;
        let minimize = move |_: &State, hit: &Hit| {
            *hit == Hit::Frame {
                window: other,
                hit: FrameHit::Button(CaptionButton::Minimize),
            }
        };
        let steps: [(&str, Want); 4] = [
            ("Start", &bar(TaskbarHit::Start)),
            ("a Start menu row", &row),
            ("a task button", &bar(TaskbarHit::Task(0))),
            ("another window's Minimize", &minimize),
        ];
        for (what, want) in steps {
            let at = find(&h.state, want);
            click(&mut h.state, at, BTN_LEFT);
            assert_eq!(
                h.state.pointer_location(),
                real,
                "{what}: the pointer stays put"
            );
            assert_eq!(
                h.state.seat.get_pointer().and_then(|p| p.current_focus()),
                focus,
                "{what}: the window keeps the pointer"
            );
            assert_eq!(h.state.cursor, text, "{what}: the window's cursor stays");
        }
        assert!(
            h.state.win(other).is_some_and(|w| w.minimized),
            "the Minimize click minimizes the other window"
        );
    }

    #[test]
    fn a_readers_click_during_a_keyboard_move_commits_it_and_clicks() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.state.move_to(t.id, 100, 100);
        h.dispatch();
        h.state.begin_key_move(t.id);
        assert!(
            h.state.interaction.is_keyboard(),
            "the move is a keyboard move"
        );
        let p = h.state.pointer_location();
        h.pointer_to(p.x + 80.0, p.y + 60.0);
        h.state.settle_moves();
        let moved = h.state.win(t.id).expect("the window").frame_rect();
        assert_eq!(
            (moved.x, moved.y),
            (180, 160),
            "the window follows the pointer"
        );
        let start = start_button(&h);
        click(&mut h.state, start, BTN_LEFT);
        h.state.settle_moves();
        assert_eq!(h.state.interaction, Interaction::Idle, "the move ends");
        assert_eq!(
            h.state.win(t.id).expect("the window").frame_rect(),
            moved,
            "the window stays where it was moved"
        );
        assert!(start_open(&h.state), "the click opens Start");
    }

    #[test]
    fn a_readers_click_mid_swipe_springs_the_swipe_back_and_clicks() {
        for (what, step) in [
            ("a desktop swipe", (60.0, 0.0)),
            ("an overview swipe", (0.0, -60.0)),
        ] {
            let config = crate::config::Config {
                base: repriseconf::config::Config {
                    workspaces: 4,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", 1024, 768);
            let start = start_button(&h);
            h.swipe_with(3, &[step; 6], |h| {
                assert!(
                    h.state.pointers.swipe.is_some(),
                    "{what}: the swipe is kept"
                );
                if step.1 != 0.0 {
                    assert!(
                        h.state.overview.view.is_some(),
                        "{what}: the overview fades in"
                    );
                }
                let bar = Surface::Taskbar(h.state.bars[0].tree);
                uncover(&mut h.state, bar, Act::Focus, start);
                assert!(
                    h.state.pointers.swipe.is_some(),
                    "{what}: a focus leaves the swipe"
                );
                let hit = uncover(&mut h.state, bar, Act::Click, start).expect("a hit");
                assert!(
                    h.state.pointers.swipe.is_none(),
                    "{what}: the click drops the swipe"
                );
                assert!(h.state.overview.view.is_none(), "{what}: and its overview");
                assert!(
                    lands_on(&h.state, bar, &hit),
                    "{what}: the click lands on the bar"
                );
                click(&mut h.state, start, BTN_LEFT);
                assert!(start_open(&h.state), "{what}: the click opens Start");
            });
            assert_eq!(
                h.state.desktops.current, 0,
                "{what}: the lift switches nothing"
            );
            assert!(
                h.state.overview.view.is_none(),
                "{what}: the lift opens nothing"
            );
            assert!(start_open(&h.state), "{what}: Start stays open");
        }
    }

    #[test]
    fn enter_on_a_bar_item_mid_swipe_springs_the_swipe_back_and_clicks() {
        const KEY_ENTER: u32 = 28;
        let config = crate::config::Config {
            base: repriseconf::config::Config {
                workspaces: 4,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.app", 300, 200);
        let b = h.map_toplevel(&mut c, "test.other", 300, 200);
        h.dispatch();
        assert_eq!(h.state.focused, Some(b.id));
        let tree = h.state.bars[0].tree;
        let i = (h.state.bars[0].slots.iter())
            .position(|s| s.windows == [a.id])
            .expect("a's task button");
        h.swipe_with(3, &[(60.0, 0.0); 6], |h| {
            assert!(h.state.pointers.swipe.is_some(), "the swipe is kept");
            h.state
                .focus_bar_item(tree, reprisekit::taskbar::TaskbarHit::Task(i));
            h.key(KEY_ENTER, true);
            h.key(KEY_ENTER, false);
            assert!(h.state.pointers.swipe.is_none(), "Enter drops the swipe");
            assert_eq!(h.state.focused, Some(a.id), "Enter brings up a");
        });
        assert_eq!(h.state.desktops.current, 0, "the lift switches nothing");
        assert_eq!(h.state.focused, Some(a.id), "a keeps the focus");
    }

    #[test]
    fn keys_typed_into_the_desktops_lock_are_not_echoed_to_accessibility() {
        use crate::config::PowerAction;
        use crate::lockview::Origin;
        let a = crate::keyboard::key_press(vec![u32::from('a')], 0, true);
        let code = Keycode::new(38);
        let open_dialog = |s: &mut State| {
            crate::power::run_action(s, PowerAction::Ask, Origin::Desktop);
            assert!(
                s.active_dialog_id().is_some(),
                "the dialog has the keyboard"
            );
        };
        let mut h = crate::harness::Harness::new();
        h.output("eDP-1", 1920, 1080);
        open_dialog(&mut h.state);
        let note = key_note(&mut h.state, code, &a, 0).expect("unlocked, a key is echoed");
        assert_eq!(note.text.as_str(), "a");
        crate::lockview::lock(&mut h.state);
        assert!(
            key_note(&mut h.state, code, &a, 0).is_none(),
            "a key typed into the lock is not echoed"
        );
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        open_dialog(&mut h.state);
        assert!(
            key_note(&mut h.state, code, &a, 0).is_some(),
            "in lock mode the remote side's keys are echoed"
        );
    }

    #[test]
    fn under_the_lock_only_its_screen_is_published_with_the_masked_password_focused() {
        use reprisekit::access::accesskit::{Live, Node};
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "mail", "Inbox - private", (300, 200));
        let before = surfaces(&h.state);
        assert!(before.contains(&Surface::Balloons), "{before:?}");
        assert!(
            before.iter().any(|s| matches!(s, Surface::Frame(_))),
            "{before:?}"
        );
        h.state.lock.helpers = crate::lockview::Helpers {
            password: |_, _| {
                let mut c = std::process::Command::new("sh");
                c.arg("-c").arg("read p; echo '= 7'");
                c
            },
            finger: |_| None,
            ..Default::default()
        };
        crate::lockview::lock(&mut h.state);
        assert_eq!(
            surfaces(&h.state),
            [Surface::Lock],
            "nothing behind the lock"
        );
        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::Lock));

        let l = h.state.lock.console.as_mut().expect("locked");
        l.set_input("pw");
        let t = tree(&h.state, Surface::Lock).expect("the lock's tree");
        let said = |n: &Node| {
            [n.label(), n.value(), n.description()]
                .into_iter()
                .flatten()
                .any(|s| s.contains("Inbox"))
        };
        assert!(!t.nodes().any(|(_, n)| said(n)), "no window's title");
        let (pw, n) = (t.nodes())
            .find(|(_, n)| n.role() == Role::PasswordInput)
            .expect("the password field");
        assert_eq!(
            n.value(),
            Some("\u{25cf}\u{25cf}"),
            "bullets, never the value"
        );
        assert_eq!(t.focus(), pw, "the password has the focus");

        h.key(28, true);
        h.key(28, false);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while (h.state.lock.console.as_ref()).is_some_and(|l| l.verifying()) {
            assert!(std::time::Instant::now() < end, "the check ends");
            h.run_for(5);
        }
        let t = tree(&h.state, Surface::Lock).expect("still locked");
        let (_, msg) = (t.nodes())
            .find(|(_, n)| n.role() == Role::Label)
            .expect("the message");
        assert_eq!(msg.value(), Some(crate::lock::incorrect().as_str()));
        assert_eq!(msg.live(), Some(Live::Polite), "spoken when it changes");
    }

    #[test]
    fn the_login_screen_is_published_with_the_masked_password_focused_and_echoes_no_key() {
        let g = repriselogin::greeter::Greeting {
            interface: repriselogin::Interface::Classic,
            show_users: false,
            users: Vec::new(),
            last_user: Some("anna".into()),
            keyboard: Default::default(),
            notice: None,
            outputs: Vec::new(),
            background: None,
            animation: false,
        };
        let config = crate::greeter::config_from(&g);
        let mut h = crate::harness::Harness::with_host(config, crate::compositor::Host::Greeter);
        h.output("TEST-1", 1024, 768);
        crate::greeterview::setup(&mut h.state, g);
        assert!(surfaces(&h.state).contains(&Surface::Greeter));
        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::Greeter));
        for code in [25, 17] {
            h.key(code, true);
            h.key(code, false);
        }
        let t = tree(&h.state, Surface::Greeter).expect("the login screen's tree");
        let (pw, n) = (t.nodes())
            .find(|(_, n)| n.role() == Role::PasswordInput)
            .expect("the password field");
        assert_eq!(
            n.value(),
            Some("\u{25cf}\u{25cf}"),
            "bullets, never the value"
        );
        assert_eq!(t.focus(), pw, "the password has the focus");
        let a = crate::keyboard::key_press(vec![u32::from('a')], 0, true);
        assert!(
            key_note(&mut h.state, Keycode::new(38), &a, 0).is_none(),
            "a key typed at the login screen is not echoed"
        );
    }

    #[test]
    fn the_keyboards_holder_has_the_focus_in_route_order() {
        let none = Keyboard::default();
        assert_eq!(focus_of(&none), None, "nothing of ours is open");
        let menu_over_dialog = Keyboard {
            menus: true,
            dialog: Some(3),
            ..Keyboard::default()
        };
        assert_eq!(focus_of(&menu_over_dialog), Some(Surface::Menus));
        let dialog = Keyboard {
            dialog: Some(3),
            ..Keyboard::default()
        };
        assert_eq!(focus_of(&dialog), Some(Surface::Dialog(3)));
        let locked = Keyboard {
            elsewhere: true,
            menus: true,
            ..Keyboard::default()
        };
        assert_eq!(
            focus_of(&locked),
            None,
            "a locker client or a capture has the keys"
        );
        let screen = Keyboard {
            lock: true,
            elsewhere: true,
            dialog: Some(3),
            ..Keyboard::default()
        };
        assert_eq!(focus_of(&screen), Some(Surface::Lock));
        let power_menu = Keyboard {
            menus: true,
            ..screen
        };
        assert_eq!(focus_of(&power_menu), Some(Surface::Menus));
        let picking = Keyboard {
            color_pick: true,
            elsewhere: true,
            dialog: Some(3),
            ..Keyboard::default()
        };
        assert_eq!(
            focus_of(&picking),
            Some(Surface::ColorPick),
            "the loupe takes every key"
        );
    }

    #[test]
    fn each_popup_that_takes_keys_has_the_focus_alone() {
        let none = Keyboard {
            snap_picker_keys: true,
            ..Keyboard::default()
        };
        for p in Popup::ALL {
            let mut k = none.clone();
            k.popup_up(p);
            if matches!(p, Popup::TrayFlyout | Popup::TaskPreview) {
                assert_eq!(k, none, "{p:?} takes no focus");
                continue;
            }
            assert_eq!(focus_of(&k), Some(surface_of(p)), "{p:?} has the focus");
        }
    }

    #[test]
    fn the_taskbar_with_the_keyboard_has_the_focus_under_a_menu_over_a_dialog() {
        let mut scene = crate::compositor::DeskScene::new();
        let t = scene.tree_create(scene.root());
        let bar = Keyboard {
            taskbar: Some(t),
            dialog: Some(3),
            ..Keyboard::default()
        };
        assert_eq!(focus_of(&bar), Some(Surface::Taskbar(t)));
        let menu = Keyboard { menus: true, ..bar };
        assert_eq!(
            focus_of(&menu),
            Some(Surface::Menus),
            "a menu the bar opened has it"
        );
    }

    #[test]
    fn only_popups_that_take_every_key_take_the_keyboard_from_the_window() {
        assert!(takes_keyboard(Surface::Menus));
        assert!(takes_keyboard(Surface::StartPanel));
        assert!(takes_keyboard(Surface::Calendar));
        assert!(
            !takes_keyboard(Surface::EmojiView),
            "the emoji picker types into the window"
        );
        assert!(!takes_keyboard(Surface::ClipView));
        assert!(!takes_keyboard(Surface::Dialog(1)));
    }

    #[test]
    fn a_focused_reply_field_takes_the_keyboard_from_the_window() {
        assert!(takes_keys(None, true), "a reply field over a window");
        assert!(
            takes_keys(Some(Surface::ClipView), true),
            "the reply field has the keys under a panel that does not take them"
        );
        assert!(!takes_keys(None, false), "no reply field, no popup");
        assert!(!takes_keys(Some(Surface::ClipView), false));
        assert!(takes_keys(Some(Surface::Menus), false));
    }

    #[test]
    fn a_popup_takes_the_keyboard_from_the_window_and_gives_it_back() {
        assert_eq!(
            hand_off(true, false, false, true, true, true),
            HandOff::Take,
            "a menu opens over a window holding the keyboard"
        );
        assert_eq!(
            hand_off(true, false, false, false, true, true),
            HandOff::Keep,
            "nothing to take when no surface holds the keyboard"
        );
        assert_eq!(
            hand_off(true, false, false, true, false, true),
            HandOff::Keep,
            "a layer surface holding the keyboard keeps it"
        );
        assert_eq!(
            hand_off(true, false, true, false, true, true),
            HandOff::Keep,
            "a submenu keeps the loan"
        );
        assert_eq!(
            hand_off(false, false, true, false, true, false),
            HandOff::GiveBack,
            "the menu closed without acting"
        );
        assert_eq!(
            hand_off(false, false, true, false, true, true),
            HandOff::Keep,
            "a menu the taskbar opened closes back to the bar, which holds the loan"
        );
        assert_eq!(
            hand_off(false, false, true, true, true, false),
            HandOff::Forget,
            "a window took the keyboard meanwhile"
        );
        assert_eq!(
            hand_off(false, false, true, false, false, false),
            HandOff::Forget,
            "the window closed"
        );
        assert_eq!(
            hand_off(false, false, false, true, true, false),
            HandOff::Keep
        );
    }

    #[test]
    fn a_popup_that_takes_every_key_closes_a_clients_open_menu() {
        assert_eq!(
            hand_off(true, true, false, true, true, true),
            HandOff::Dismiss,
            "Start opens over an app's menu"
        );
        assert_eq!(
            hand_off(true, true, true, false, true, true),
            HandOff::Dismiss,
            "a client popup grabbed while a menu has the keyboard closes too"
        );
        assert_eq!(
            hand_off(true, true, false, true, false, true),
            HandOff::Dismiss,
            "a layer surface's popup closes as well"
        );
        assert_eq!(
            hand_off(false, true, false, true, true, false),
            HandOff::Keep,
            "an app's menu with none of ours open stays"
        );
    }

    #[test]
    fn a_focused_reply_field_has_the_focus_over_the_history() {
        let center = Keyboard {
            notify_center: true,
            ..Keyboard::default()
        };
        assert_eq!(focus_of(&center), Some(Surface::NotifyCenter));
        let reply = Keyboard {
            notify_reply: true,
            ..center
        };
        assert_eq!(focus_of(&reply), Some(Surface::Balloons));
        let emoji = Keyboard {
            emojiview: true,
            ..reply
        };
        assert_eq!(focus_of(&emoji), Some(Surface::EmojiView));
    }

    #[test]
    fn the_open_calendar_has_the_focus_over_a_dialog_and_under_the_start_menu() {
        let cal = Keyboard {
            calendar: true,
            ..Keyboard::default()
        };
        assert_eq!(focus_of(&cal), Some(Surface::Calendar));
        let over_dialog = Keyboard {
            dialog: Some(3),
            ..cal
        };
        assert_eq!(
            focus_of(&over_dialog),
            Some(Surface::Calendar),
            "as the keys go"
        );
        let under_start = Keyboard {
            start_panel: true,
            ..cal
        };
        assert_eq!(focus_of(&under_start), Some(Surface::StartPanel));
    }

    const KEY_ESC: u32 = 1;
    const KEY_V: u32 = 47;
    const KEY_A: u32 = 30;
    const KEY_RIGHT: u32 = 106;
    const KEY_DOWN: u32 = 108;
    const KEY_LEFTMETA: u32 = 125;

    /// One output, a focused "notepad" window at (100, 100) and the clock's popup opened over it.
    fn calendar_over_notepad() -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        crate::harness::Toplevel,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "notepad", 300, 200);
        h.state.move_to(t.id, 100, 100);
        assert_eq!(h.state.focused, Some(t.id));
        let bar = h.state.bars[0].tree;
        crate::calendarview::clock_press(&mut h.state, bar, (0, 0), 0, false);
        h.run_for(20);
        h.roundtrip(&mut c);
        c.side.keys.clear();
        (h, c, t)
    }

    fn tap(h: &mut crate::harness::Harness, code: u32) {
        h.key(code, true);
        h.key(code, false);
        h.run_for(20);
    }

    fn seat_keyboard_held(h: &crate::harness::Harness) -> bool {
        let k = h.state.seat.get_keyboard().unwrap();
        k.current_focus().is_some()
    }

    #[test]
    fn the_open_calendar_takes_the_keyboard_and_the_focus_from_a_focused_window() {
        let (mut h, mut c, _) = calendar_over_notepad();
        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::Calendar));
        assert!(
            !seat_keyboard_held(&h),
            "the window lost the seat's keyboard"
        );
        let day = |h: &crate::harness::Harness| {
            let t = tree(&h.state, Surface::Calendar).expect("the calendar's tree");
            let grid = t.get(t.focus()).unwrap().children()[0];
            t.get(grid).unwrap().value().map(str::to_owned)
        };
        let before = day(&h);
        tap(&mut h, KEY_A);
        tap(&mut h, KEY_RIGHT);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.keys,
            [],
            "the window hears neither the letter nor the arrow"
        );
        assert_ne!(day(&h), before, "Right moved the focused day");
    }

    #[test]
    fn escape_or_a_click_off_the_calendar_gives_the_window_its_keyboard_and_focus_back() {
        for click in [false, true] {
            let (mut h, mut c, t) = calendar_over_notepad();
            if click {
                h.click(250.0, 200.0);
                h.run_for(20);
            } else {
                tap(&mut h, KEY_ESC);
            }
            assert!(!crate::calendarview::is_open(&h.state), "click {click}");
            assert_eq!(h.state.focused, Some(t.id));
            assert_eq!(
                focus_of(&keyboard(&h.state)),
                None,
                "the window's own tree has the focus (click {click})"
            );
            assert!(seat_keyboard_held(&h), "click {click}");
            h.roundtrip(&mut c);
            c.side.keys.clear();
            tap(&mut h, KEY_A);
            h.roundtrip(&mut c);
            assert_eq!(
                c.side.keys,
                [(KEY_A, true), (KEY_A, false)],
                "click {click}"
            );
        }
    }

    #[test]
    fn super_v_over_the_calendar_closes_it_and_the_clipboard_history_takes_the_keys() {
        let (mut h, mut c, _) = calendar_over_notepad();
        h.state.config.clipboard.history = true;
        h.key(KEY_LEFTMETA, true);
        tap(&mut h, KEY_V);
        h.key(KEY_LEFTMETA, false);
        h.run_for(20);
        assert!(
            !crate::calendarview::is_open(&h.state),
            "the bind closed it"
        );
        assert!(h.state.panels.clipview.is_some(), "and opened the history");
        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::ClipView));
        assert!(
            seat_keyboard_held(&h),
            "the window has its keyboard back, so the history finds its caret"
        );
        tap(&mut h, KEY_DOWN);
        h.roundtrip(&mut c);
        assert!(!crate::calendarview::is_open(&h.state));
        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::ClipView));
        assert!(
            !c.side.keys.iter().any(|&(k, _)| k == KEY_DOWN),
            "Down went to the history"
        );
    }

    #[test]
    fn a_super_tap_over_the_calendar_closes_it_and_opens_start() {
        let (mut h, _c, _) = calendar_over_notepad();
        h.key(KEY_LEFTMETA, true);
        h.key(KEY_LEFTMETA, false);
        h.run_for(20);
        assert!(!crate::calendarview::is_open(&h.state));
        assert_eq!(focus_of(&keyboard(&h.state)), Some(Surface::Menus));
    }

    #[test]
    fn the_emoji_picker_opened_over_a_menu_gives_the_window_its_keyboard_back_as_it_closes() {
        const KEY_DOT: u32 = 52;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "notepad", 300, 200);
        h.state.open_window_menu_below(t.id, false);
        h.run_for(20);
        assert!(!seat_keyboard_held(&h), "the menu took the keyboard");
        h.key(KEY_LEFTMETA, true);
        tap(&mut h, KEY_DOT);
        h.key(KEY_LEFTMETA, false);
        h.run_for(20);
        assert!(h.state.menus.is_empty(), "the bind closed the menu");
        assert!(h.state.panels.emojiview.is_some());
        assert!(
            !seat_keyboard_held(&h),
            "the loan holds while the picker is up"
        );
        h.state.close_emoji();
        assert!(
            seat_keyboard_held(&h),
            "given back as it closes, before the picker types"
        );
    }

    #[test]
    fn a_slot_loses_the_focus_with_no_reader_on_it_and_takes_it_only_under_one() {
        let (desk, cal) = (Surface::Desktop, Surface::Calendar);
        // The desktop had the focus; the reader let go and a client took the keys.
        assert_eq!(focus_moves(&[(desk, false, true)], None), [(0, false)]);
        // The reader is back on the desktop and the calendar: nobody is focused twice.
        assert_eq!(
            focus_moves(&[(desk, true, false), (cal, true, false)], None),
            []
        );
        assert_eq!(
            focus_moves(&[(desk, true, true), (cal, true, false)], Some(cal)),
            [(0, false), (1, true)],
            "the old focus goes before the new one comes"
        );
        assert_eq!(
            focus_moves(&[(cal, false, false)], Some(cal)),
            [],
            "an idle adapter takes the focus once a reader holds it"
        );
    }

    #[test]
    fn a_root_is_placed_by_a_transform_and_lays_out_from_zero() {
        let t = root(Role::Window, "Taskbar", Rect::new(100, 740, 1280, 30));
        let n = t.get(reprisekit::access::ROOT).expect("root");
        assert_eq!(n.label(), Some("Taskbar"));
        let b = n.bounds().expect("bounds");
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (0.0, 0.0, 1280.0, 30.0));
        assert_eq!(
            n.transform().map(|a| a.as_coeffs()),
            Some(Affine::translate((100.0, 740.0)).as_coeffs())
        );
    }

    #[test]
    fn a_touch_from_an_idle_syncs_the_tree_on_the_next_turn_with_nothing_else_ready() {
        let mut h = crate::harness::Harness::new();
        h.run_for(200);
        let waited = h.after_idle(touch);
        assert!(!h.state.access.queued, "the queued sync ran");
        assert!(
            waited < std::time::Duration::from_secs(1),
            "the poll returned at once, not after its 3 s timeout"
        );
    }

    #[test]
    fn the_bus_wait_starts_when_the_begin_commands_end() {
        let (tx, rx) = std::sync::mpsc::channel();
        let end = first_of(std::time::Duration::from_secs(3600), move || {
            tx.send(()).unwrap()
        });
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(50))
                .is_err()
        );
        end();
        rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn the_bus_wait_starts_after_its_bound_while_the_begin_commands_hang() {
        let (tx, rx) = std::sync::mpsc::channel();
        let _end = first_of(std::time::Duration::from_millis(20), move || {
            tx.send(()).unwrap()
        });
        rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    }
}
