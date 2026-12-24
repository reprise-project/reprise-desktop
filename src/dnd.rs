//! Drag and drop between programs. Smithay runs grab callbacks with the pointer locked, so work that needs the pointer or
//! keyboard runs from an idle. A popup grab opened mid-drag would end the drag, so `XdgShellHandler::grab` hands it to the
//! drag ([`Dnd::hold_popup_grab`]).

use crate::mutex::lock;
use std::{
    any::Any,
    os::fd::OwnedFd,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use smithay::{
    backend::input::{ButtonState, InputTime, TouchSlot},
    desktop::PopupGrab,
    input::{
        Seat,
        dnd::{DnDGrab, DndAction, DndGrabHandler, DndTarget, GrabType, Source, SourceMetadata},
        pointer::{ButtonEvent, CursorImageStatus, Focus, GrabStartData, MotionEvent},
        touch::{GrabStartData as TouchStartData, MotionEvent as TouchMotion},
    },
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{
            Resource,
            protocol::{
                wl_data_device_manager::DndAction as WlDndAction, wl_data_source::WlDataSource,
                wl_surface::WlSurface,
            },
        },
    },
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER, Serial},
    wayland::{
        compositor::{
            HookId, SurfaceAttributes, add_post_commit_hook, remove_post_commit_hook, with_states,
        },
        selection::data_device::{
            DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler, default_action_chooser,
        },
    },
};

use reprisefs::dropdata::{self, Mark};
use reprisefs::ops::DropOp;

use crate::xwayland::{
    Asked,
    census::{Census, Owner::Xdnd},
};
use reprisekit::taskbar::TaskbarHit;
use reprisescene::{Input, SurfaceId, TreeId};

use crate::{
    compositor::State,
    input::{BTN_LEFT, Hit},
    keys,
    window::WindowId,
    xdnd::PointerFocus,
};

const NONE: DndAction = DndAction::None;
const COPY: DndAction = DndAction::Copy;
const MOVE: DndAction = DndAction::Move;
const ASK: DndAction = DndAction::Ask;

/// How often the cursor is brought up to date while the pointer rests, so a
/// target's reply to the last motion shows.
const CURSOR_TICK: Duration = Duration::from_millis(50);

const SPRING_MS: u32 = reprisekit::controls::tooltip::SHOW_MS;

/// The action the compositor asks for, and whether it stands for a
/// shortcut. Wayland has no link action, so a shortcut asks (ASK) and the
/// cursor still says link. The right button always asks. With no modifier
/// the target's own preference stands (NONE): whether a plain drop moves
/// or copies depends on where the data lives, which only the programs
/// know.
pub fn compositor_action(left: bool, ctrl: bool, shift: bool, alt: bool) -> (DndAction, bool) {
    if !left {
        return (ASK, false);
    }
    match reprisefs::ops::modifier_op(ctrl, shift, alt) {
        Some(DropOp::Copy) => (COPY, false),
        Some(DropOp::Move) => (MOVE, false),
        Some(DropOp::Shortcut) => (ASK, true),
        None => (NONE, false),
    }
}

/// The action a target gets out of `available`, the actions both sides
/// allow, when it prefers `preferred`: the one the compositor asks for
/// (`asked`) when it is there, else the target's preference.
pub fn choose_action(
    asked: DndAction,
    available: WlDndAction,
    preferred: WlDndAction,
) -> WlDndAction {
    let asked = WlDndAction::from(asked);
    if !asked.is_empty() && available.contains(asked) {
        asked
    } else {
        default_action_chooser(available, preferred)
    }
}

pub fn cursor_for(accepted: bool, action: DndAction, shortcut: bool) -> &'static [&'static str] {
    const NO_DROP: &[&str] = &["dnd-no-drop", "no-drop", "not-allowed", "default"];
    if !accepted {
        return NO_DROP;
    }
    match action {
        COPY => &["dnd-copy", "copy", "default"],
        MOVE => &["dnd-move", "default"],
        ASK if shortcut => &["dnd-link", "alias", "link", "default"],
        ASK => &["dnd-ask", "dnd-move", "default"],
        _ => NO_DROP,
    }
}

/// Whether a client's drag offering `offered` gains (`Some(true)`) or
/// loses (`Some(false)`) the mark that its URI list names the files
/// themselves ([`reprisefs::dropdata::HOST_FILES`]): a drag offering the
/// portal key from outside a sandbox gains it, and a sandboxed program
/// loses one it offered itself.
pub fn host_mark(offered: &[String], sandboxed: bool) -> Option<bool> {
    use reprisefs::dropdata::{FILE_TRANSFER, HOST_FILES};
    let has = |mime| offered.iter().any(|m| m == mime);
    match (sandboxed, has(HOST_FILES)) {
        (true, true) => Some(false),
        (false, false) if has(FILE_TRANSFER) => Some(true),
        _ => None,
    }
}

/// The types a drag offering `offered` reaches targets with: [`host_mark`]'s, and `mark`'s
/// ([`reprisefs::dropdata::Mark`]), which only the drags of sandboxed programs carry.
fn marked(mut offered: Vec<String>, mark: &Mark) -> Vec<String> {
    use reprisefs::dropdata::HOST_FILES;
    match host_mark(&offered, mark.sandboxed()) {
        Some(true) => offered.push(HOST_FILES.to_string()),
        Some(false) => offered.retain(|m| m != HOST_FILES),
        None => {}
    }
    reprisefs::dropdata::mark_sandboxed(&mut offered, mark);
    offered
}

/// Whether an X11 drag counts as a sandboxed program's, by the focused X11 window's Flatpak app
/// (`Some(Ok(None))` for a host window): its owner is unknown without one, so it counts as
/// sandboxed then.
pub(crate) fn x11_drag_sandboxed(focused_app: Option<Result<Option<String>, ()>>) -> bool {
    !matches!(focused_app, Some(Ok(None)))
}

/// The program whose taskbar button takes a drop: Printers prints the files on its default
/// printer. The drag goes to its folder window, the one without a parent, at
/// [`dropdata::TASK_BUTTON_POINT`].
const BUTTON_DROP_APP: &str = "reprise.printers";

/// A task button's window as a drag over the button sees it.
struct ButtonWindow {
    app: String,
    parent: bool,
    /// Its client runs outside a sandbox, so its app id is its own.
    host: bool,
}

impl ButtonWindow {
    fn of(w: &crate::window::Window) -> ButtonWindow {
        ButtonWindow {
            app: w.app_id(),
            parent: w.parent_handle().is_some(),
            host: w.xdg().is_some()
                && w.wl_client()
                    .is_some_and(|c| !crate::sandbox::client_sandboxed(&c)),
        }
    }
}

/// Which of a task button's windows a drag over the button goes to. None where Reprise has a
/// target of its own there or the drag is programs (`own_target`: a program pinned onto the row).
fn button_drop_window(
    own_target: bool,
    windows: impl IntoIterator<Item = ButtonWindow>,
) -> Option<usize> {
    if own_target {
        return None;
    }
    (windows.into_iter()).position(|w| w.host && w.app == BUTTON_DROP_APP && !w.parent)
}

/// The origin that puts a drag at `pos` at [`dropdata::TASK_BUTTON_POINT`] on its surface.
fn button_drop_origin(pos: Point<f64, Logical>) -> Point<f64, Logical> {
    let (x, y) = dropdata::TASK_BUTTON_POINT;
    pos - Point::from((f64::from(x), f64::from(y)))
}

fn rested(since: u32, now: u32) -> bool {
    now.wrapping_sub(since) >= SPRING_MS
}

fn may_start(busy: bool, from_holder: bool, shut: bool) -> bool {
    !busy && from_holder && !shut
}

/// The modifiers spent on Reprise's own keys during a drag once the held
/// ones change to `held`: each stays spent until it is released, and
/// while the switcher is open every held one is the switcher's.
fn spent_after(spent: u32, held: u32, switcher_open: bool) -> u32 {
    if switcher_open { held } else { spent & held }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DragMods {
    held: u32,
    spent: u32,
}

impl DragMods {
    fn picking(self) -> u32 {
        self.held & !self.spent
    }

    fn held(&mut self, held: u32, switcher_open: bool) -> bool {
        let before = self.picking();
        self.held = held;
        self.spent = spent_after(self.spent, held, switcher_open);
        self.picking() != before
    }

    fn spend(&mut self, mods: u32) -> bool {
        let before = self.picking();
        self.spent |= mods & self.held;
        self.picking() != before
    }
}

#[derive(Debug, Default)]
struct Learnt {
    accepted: Option<String>,
    action: DndAction,
    /// Reprise is the target under the pointer: a drop over no client is
    /// its own, so the source is not cancelled.
    reprise: bool,
    /// The drag carries a window (`toplevelsdrag`): a drop over no target lands the window, so
    /// the source hears the drop performed rather than cancelled.
    carries: bool,
    /// The actions an X11 source lists in `XdndActionList`. Smithay's
    /// XDND source tells only Copy and the action the source asks for,
    /// which is a copy unless the user holds Shift.
    listed: Vec<DndAction>,
    x11_mark: X11Mark,
}

/// An X11 drag's sandbox mark (docs/security.md, "X11").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum X11Mark {
    /// Marked until a census proves every X client a host process.
    #[default]
    Marked,
    /// Unmarked: its files are read only after a census proves it again.
    Cleared,
    /// Marked for good, by the focus rule.
    Held,
    /// Marked for good, and its files never read: a census taken as they were read refused them.
    Refused,
}

#[derive(Clone)]
pub enum Origin {
    Client(WlDataSource),
    /// A drag without a source, inside the client of this surface.
    Local(WlSurface),
    Own(Arc<dyn Source>),
    /// An X11 program's drag, from the X11 window manager (`xdnd`), marked as `Learnt::x11_mark`
    /// says; `census` rules on a read of its files.
    X11 {
        source: Arc<dyn Source>,
        census: Option<Census<Asked>>,
    },
}

#[derive(Clone)]
pub struct DragSource {
    origin: Origin,
    learnt: Arc<Mutex<Learnt>>,
}

impl std::fmt::Debug for DragSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let origin = match &self.origin {
            Origin::Client(s) => format!("Client({:?})", s.id()),
            Origin::Local(s) => format!("Local({:?})", s.id()),
            Origin::Own(_) => "Own".into(),
            Origin::X11 { .. } => "X11".into(),
        };
        f.debug_struct("DragSource")
            .field("origin", &origin)
            .field("learnt", &self.learnt)
            .finish()
    }
}

impl DragSource {
    pub fn new(origin: Origin) -> DragSource {
        DragSource {
            origin,
            learnt: Arc::default(),
        }
    }

    /// An X11 program's drag of `source`, marked `mark` as it starts.
    pub fn x11(
        source: Arc<dyn Source>,
        mark: X11Mark,
        census: Option<Census<Asked>>,
    ) -> DragSource {
        let drag = DragSource::new(Origin::X11 { source, census });
        drag.learnt().x11_mark = mark;
        drag
    }

    /// A census proved an X11 drag's program and every X client host processes.
    pub(crate) fn x11_clear(&self) {
        let mut l = self.learnt();
        if l.x11_mark == X11Mark::Marked {
            l.x11_mark = X11Mark::Cleared;
        }
    }

    pub(crate) fn x11_refuse(&self) {
        self.learnt().x11_mark = X11Mark::Refused;
    }

    /// Send an X11 drag's `mime_type` once a census let it go.
    pub(crate) fn x11_send(&self, mime_type: &str, fd: OwnedFd) {
        if let Origin::X11 { source, .. } = &self.origin {
            source.send(mime_type, fd);
        }
    }

    fn from_requested<S: Source>(source: S) -> Option<DragSource> {
        let any: Box<dyn Any> = Box::new(source);
        let origin = match any.downcast::<WlDataSource>() {
            Ok(s) => Origin::Client(*s),
            Err(any) => match any.downcast::<WlSurface>() {
                Ok(s) => Origin::Local(*s),
                Err(_) => return None,
            },
        };
        Some(DragSource::new(origin))
    }

    fn learnt(&self) -> MutexGuard<'_, Learnt> {
        lock(&self.learnt)
    }

    fn same_client_as(&self, surface: &WlSurface) -> bool {
        match &self.origin {
            Origin::Client(s) => s.id().same_client_as(&surface.id()),
            Origin::Local(s) => s.id().same_client_as(&surface.id()),
            Origin::Own(_) => true,
            Origin::X11 { .. } => false,
        }
    }

    /// The target under the pointer changed: nothing is accepted until
    /// the new one says so, and a client's source hears that no type is.
    pub(crate) fn forget_target(&self) {
        let had = self.learnt().accepted.take();
        if had.is_some()
            && let Origin::Client(s) = &self.origin
        {
            s.target(None);
        }
    }

    fn set_reprise_target(&self, on: bool) {
        self.learnt().reprise = on;
    }

    pub(crate) fn set_carries(&self, on: bool) {
        self.learnt().carries = on;
    }

    /// A drop over no target ended a drag that carries a window: the window stays where it was
    /// dropped, so the source hears the drop performed and finished.
    fn land_carried(&self) {
        let l = self.learnt();
        if l.carries && !l.reprise {
            drop(l);
            self.drop_performed();
            self.finished();
        }
    }

    /// A drag that carries a window was cancelled: its source hears it now.
    fn cancel_carried(&self) {
        if std::mem::take(&mut self.learnt().carries) {
            self.cancel();
        }
    }

    pub(crate) fn reprise_target(&self) -> bool {
        self.learnt().reprise
    }

    /// The client's own source, for a drag a program started with one.
    pub(crate) fn data_source(&self) -> Option<&WlDataSource> {
        match &self.origin {
            Origin::Client(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn is_x11(&self) -> bool {
        matches!(self.origin, Origin::X11 { .. })
    }

    /// Whether a sandboxed program started the drag, so its URI list names paths inside the sandbox.
    pub(crate) fn sandboxed(&self) -> bool {
        match &self.origin {
            Origin::Client(s) => crate::sandbox::resource_sandboxed(s),
            Origin::X11 { .. } => self.learnt().x11_mark != X11Mark::Cleared,
            Origin::Local(_) | Origin::Own(_) => false,
        }
    }

    /// Its [`Self::sandboxed`] as a mark. An X11 program's drag names no app, as its owner is not
    /// known for sure.
    pub(crate) fn mark(&self) -> Mark {
        match &self.origin {
            Origin::Client(s) => crate::sandbox::resource_mark(s),
            _ if self.sandboxed() => Mark::Sandboxed(None),
            _ => Mark::Host,
        }
    }

    /// Whether `other` is a handle on the same drag.
    pub(crate) fn same_drag(&self, other: &DragSource) -> bool {
        Arc::ptr_eq(&self.learnt, &other.learnt)
    }

    /// Cancel the source, even one whose drop Reprise took: the drop it
    /// reads (`dnddrop`) came to nothing.
    pub(crate) fn refuse(&self) {
        self.set_reprise_target(false);
        self.cancel();
    }
}

impl IsAlive for DragSource {
    fn alive(&self) -> bool {
        match &self.origin {
            Origin::Client(s) => s.alive(),
            Origin::Local(s) => s.alive(),
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.alive(),
        }
    }
}

impl Source for DragSource {
    fn is_client_local(&self, target: &dyn Any) -> bool {
        match &self.origin {
            Origin::Client(s) => s.is_client_local(target),
            Origin::Local(s) => s.is_client_local(target),
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.is_client_local(target),
        }
    }

    fn metadata(&self) -> Option<SourceMetadata> {
        match &self.origin {
            Origin::Client(s) => s.metadata().map(|mut m| {
                m.mime_types = marked(m.mime_types, &crate::sandbox::resource_mark(s));
                m
            }),
            Origin::Local(s) => s.metadata(),
            Origin::Own(s) => s.metadata(),
            Origin::X11 { source, .. } => source.metadata().map(|mut m| {
                for a in &self.learnt().listed {
                    if !m.dnd_actions.contains(a) {
                        m.dnd_actions.push(*a);
                    }
                }
                m.mime_types = marked(m.mime_types, &self.mark());
                m
            }),
        }
    }

    /// Smithay never tells a client's source what the target accepted;
    /// `wl_data_source.target` does.
    fn accepted(&self, mime_type: Option<String>) {
        self.learnt().accepted.clone_from(&mime_type);
        match &self.origin {
            Origin::Client(s) => s.target(mime_type),
            Origin::Local(s) => s.accepted(mime_type),
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.accepted(mime_type),
        }
    }

    fn choose_action(&self, action: DndAction) {
        self.learnt().action = action;
        match &self.origin {
            Origin::Client(s) => s.choose_action(action),
            Origin::Local(s) => s.choose_action(action),
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.choose_action(action),
        }
    }

    /// An unmarked X11 drag's files wait for a census, which may refuse them (`xwayland`); a
    /// refused drag's are never read.
    fn send(&self, mime_type: &str, fd: OwnedFd) {
        match &self.origin {
            Origin::Client(s) => Source::send(s, mime_type, fd),
            Origin::Local(_) => {}
            Origin::X11 { source, census } if dropdata::is_file_type(mime_type) => {
                let mark = self.learnt().x11_mark;
                match (mark, census) {
                    (X11Mark::Marked | X11Mark::Held, _) => source.send(mime_type, fd),
                    (X11Mark::Cleared, Some(census)) => {
                        let (drag, mime) = (self.clone(), mime_type.to_string());
                        census.ask(Xdnd, Asked::DragRead { drag, mime, fd });
                    }
                    (X11Mark::Cleared, None) | (X11Mark::Refused, _) => {
                        log::info!("X11 drag: a read of {mime_type} is refused");
                    }
                }
            }
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.send(mime_type, fd),
        }
    }

    fn drop_performed(&self) {
        match &self.origin {
            Origin::Client(s) => s.drop_performed(),
            Origin::Local(s) => s.drop_performed(),
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.drop_performed(),
        }
    }

    /// Kept from the source while Reprise is the target or the drag carries a window: Smithay
    /// cancels a drop over no client, and Reprise reads that drop itself.
    fn cancel(&self) {
        if self.learnt().reprise || self.learnt().carries {
            return;
        }
        match &self.origin {
            Origin::Client(s) => s.cancel(),
            Origin::Local(s) => s.cancel(),
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.cancel(),
        }
    }

    fn finished(&self) {
        match &self.origin {
            Origin::Client(s) => s.finished(),
            Origin::Local(s) => s.finished(),
            Origin::Own(s) | Origin::X11 { source: s, .. } => s.finished(),
        }
    }
}

#[derive(Default)]
pub struct Dnd {
    drag: Option<Drag>,
    /// The finger whose motion the seat's touch is handling, and its point, while an X11
    /// program's drag it holds waits for its first target.
    x11_finger: Option<(TouchSlot, Point<f64, Logical>)>,
    /// The finger of an X11 program's drag the pointer's left button is held for
    /// (`x11_drag_pointer`).
    x11_press: Option<TouchSlot>,
    /// A popup's grab asked for during the drag, or the menu's a drag out
    /// of it took, set again once it ends.
    held_popup: crate::popupgrab::Held<PopupGrab<State>>,
    pub(crate) drops: crate::dnddrop::Drops,
}

impl Dnd {
    pub fn running(&self) -> bool {
        self.drag.is_some()
    }

    pub fn hold_popup_grab(&mut self, grab: PopupGrab<State>, serial: Serial) {
        self.held_popup.hold(grab, serial);
    }

    pub fn holds_popup(&self) -> bool {
        self.held_popup.is_open()
    }

    pub fn dismiss_held_popup(&mut self) -> bool {
        self.held_popup.dismiss()
    }
}

struct Drag {
    source: DragSource,
    /// The window the press that began the drag was in, and that press.
    pressed_in: Option<(WindowId, Serial)>,
    /// The button that holds the drag; a touch drag's is the left.
    button: u32,
    touch: Option<(TouchSlot, Point<f64, Logical>)>,
    /// The finger's or pointer's latest point, set before the seat's pointer moves there.
    at: Point<f64, Logical>,
    icon: Option<Icon>,
    focus: Option<WlSurface>,
    action: DndAction,
    shortcut: bool,
    mods: DragMods,
    /// The modifiers held at the start, so a change is told to the
    /// focused client at the end.
    mods_at_start: u32,
    rest: Option<Rest>,
    over: Option<&'static [&'static str]>,
    timer: Option<RegistrationToken>,
}

struct Icon {
    surface: WlSurface,
    node: SurfaceId,
    /// Where the icon's origin sits from the pointer, moved by each
    /// commit's buffer offset.
    offset: Point<i32, Logical>,
    hook: HookId,
}

/// Where a drag rests to bring a window forward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    /// Task button `.1` of bar `.0`.
    Button(TreeId, usize),
    /// A window's thumbnail on the task preview panel.
    Thumb(WindowId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rest {
    spot: Spot,
    since: u32,
    /// The window came up already; it does not again until the pointer
    /// leaves the spot.
    sprung: bool,
}

impl DataDeviceHandler for State {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.data_device_state
    }

    fn action_choice(&mut self, available: WlDndAction, preferred: WlDndAction) -> WlDndAction {
        let asked = self.dnd.drag.as_ref().map_or(NONE, |d| d.action);
        choose_action(asked, available, preferred)
    }
}

impl WaylandDndGrabHandler for State {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        type_: GrabType,
    ) {
        let Some(source) = DragSource::from_requested(source) else {
            log::debug!("refusing a drag from an unknown source");
            return;
        };
        let busy = self.dnd.running() || self.interaction != crate::input::Interaction::Idle;
        let shut = self.desktop_locked() || self.inputproto.gated();
        let ok = |focus: Option<&WlSurface>| {
            may_start(busy, focus.is_some_and(|f| source.same_client_as(f)), shut)
        };
        match type_ {
            GrabType::Pointer => match seat
                .get_pointer()
                .and_then(|p| crate::popupgrab::press_start(&p))
            {
                Some(start) if ok(start.focus.as_ref().and_then(|(f, _)| f.surface())) => {
                    return self.start_drag(source, icon, start, serial);
                }
                _ => {}
            },
            GrabType::Touch => match seat.get_touch().and_then(|t| t.grab_start_data()) {
                Some(start) if ok(start.focus.as_ref().and_then(|(f, _)| f.surface())) => {
                    return self.start_touch_drag(source, icon, start, serial);
                }
                _ => {}
            },
        }
        log::debug!("refusing a client drag");
        source.cancel();
    }
}

impl DndGrabHandler for State {
    fn dropped(
        &mut self,
        _target: Option<DndTarget<'_, Self>>,
        validated: bool,
        _seat: Seat<Self>,
        _location: Point<f64, Logical>,
    ) {
        if let Some(d) = self.dnd.drag.as_ref()
            && !validated
        {
            d.source.land_carried();
        }
        // Smithay validates a drop on a target that never answered; only one that accepted a type
        // took it.
        let target = (self.dnd.drag.as_ref())
            .filter(|d| validated && !d.source.learnt().reprise)
            .filter(|d| d.source.learnt().accepted.is_some())
            .and_then(|d| Some((d.focus.as_ref()?.client()?, d.pressed_in)));
        if let Some((c, from)) = target {
            self.note_drop_handover(&c, from);
        }
        // A drop over Reprise's own target (the source says `reprise`) is
        // read from an idle (`dnddrop`, `dndsource`).
        self.drag_ended(true);
    }

    fn cancelled(&mut self, _seat: Seat<Self>, _location: Point<f64, Logical>) {
        if let Some(d) = self.dnd.drag.as_ref() {
            d.source.cancel_carried();
        }
        self.drag_ended(false);
    }
}

impl State {
    pub fn drag_running(&self) -> bool {
        self.dnd.running()
    }

    pub fn x11_drag_running(&self) -> bool {
        self.dnd.drag.as_ref().is_some_and(|d| d.source.is_x11())
    }

    /// Runs in the window manager's grab, under the pointer's or the touch's lock, so the action
    /// is asked for from an idle.
    pub(crate) fn x11_drag_started(&mut self, source: DragSource) -> DragSource {
        log::debug!(
            "an X11 program's drag offers {:?}",
            source.metadata().map(|m| m.mime_types)
        );
        let finger = self.dnd.x11_finger;
        self.begin_drag(source.clone(), None, BTN_LEFT, finger, None);
        self.key_input.chord.spoil();
        crate::tooltip::hide(self);
        self.handle.insert_idle(|state| state.set_drag_action());
        self.xwayland.read_drag_actions();
        source
    }

    pub(crate) fn x11_drag_actions(&mut self, actions: Vec<DndAction>) {
        if let Some(d) = self.dnd.drag.as_ref()
            && d.source.is_x11()
        {
            d.source.learnt().listed = actions;
        }
    }

    pub(crate) fn x11_target_answered(&mut self, accepts: bool) {
        let Some(d) = self.dnd.drag.as_ref() else {
            return;
        };
        if d.source.learnt().accepted.is_some() == accepts {
            return;
        }
        let mime = accepts
            .then(|| d.source.metadata())
            .flatten()
            .and_then(|m| m.mime_types.into_iter().next());
        d.source.accepted(mime);
    }

    fn now_ms(&self) -> u32 {
        self.now().as_millis() as u32
    }

    pub fn start_drag(
        &mut self,
        source: DragSource,
        icon: Option<WlSurface>,
        start: GrabStartData<State>,
        serial: Serial,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            source.cancel();
            return;
        };
        let button = start.button;
        // A drag out of a menu: the menu's grab waits for the drag's end,
        // as one asked for during it does.
        if let Some(popup) = crate::popupgrab::holding(&pointer) {
            let serial = popup.serial();
            self.dnd.hold_popup_grab(popup, serial);
        }
        let on = start.focus.as_ref().and_then(|(f, _)| f.surface());
        let pressed_in = self.drag_window(on, serial);
        let grab = DnDGrab::new_pointer(&self.dh, start, source.clone(), self.seat.clone());
        self.begin_drag(source, icon, button, None, pressed_in);
        // The old focus leaves; the motion below enters what is under the
        // pointer.
        pointer.set_grab(self, grab, serial, Focus::Clear);
        // The modifiers held from here pick the drag's action, never a
        // chord.
        self.key_input.chord.spoil();
        crate::tooltip::hide(self);
        self.set_cursor("default");
        self.set_drag_action();
    }

    /// The window whose own surface (or subsurface) `on` the press under `serial` began a drag
    /// in, and that serial; none for a popup's.
    fn drag_window(&self, on: Option<&WlSurface>, serial: Serial) -> Option<(WindowId, Serial)> {
        let w = self.window_for_surface(&crate::constraint::root_of(on?))?;
        Some((w, serial))
    }

    fn start_touch_drag(
        &mut self,
        source: DragSource,
        icon: Option<WlSurface>,
        start: TouchStartData<State>,
        serial: Serial,
    ) {
        let Some(touch) = self.seat.get_touch() else {
            source.cancel();
            return;
        };
        let at = self.client_finger_at(start.slot);
        let finger = (start.slot, at.unwrap_or(start.location));
        let pressed_in =
            self.drag_window(start.focus.as_ref().and_then(|(f, _)| f.surface()), serial);
        let grab = DnDGrab::new_touch(&self.dh, start, source.clone(), self.seat.clone());
        self.begin_drag(source, icon, BTN_LEFT, Some(finger), pressed_in);
        touch.set_grab(self, grab, serial);
        self.key_input.chord.spoil();
        crate::tooltip::hide(self);
        self.set_drag_action();
    }

    fn begin_drag(
        &mut self,
        source: DragSource,
        icon: Option<WlSurface>,
        button: u32,
        touch: Option<(TouchSlot, Point<f64, Logical>)>,
        pressed_in: Option<(WindowId, Serial)>,
    ) {
        let mods = self
            .seat
            .get_keyboard()
            .map_or(0, |k| keys::mask(&k.modifier_state()));
        let icon = icon.map(|surface| {
            let node = self
                .scene
                .surface_create(self.layers.overlay, surface.clone());
            self.scene.set_input(node, Input::Passthrough);
            let hook = add_post_commit_hook::<State, _>(&surface, |state, _, surface| {
                state.drag_icon_committed(surface)
            });
            Icon {
                surface,
                node,
                offset: Point::default(),
                hook,
            }
        });
        let timer = self
            .handle
            .insert_source(Timer::from_duration(CURSOR_TICK), |_, _, state| {
                state.drag_tick()
            })
            .ok();
        log::debug!("drag started: {source:?}");
        let at = touch.map_or_else(|| self.pointer_location(), |(_, at)| at);
        self.dnd.drag = Some(Drag {
            source,
            pressed_in,
            button,
            touch,
            at,
            icon,
            focus: None,
            action: NONE,
            shortcut: false,
            mods: DragMods {
                held: mods,
                spent: 0,
            },
            mods_at_start: mods,
            rest: None,
            over: None,
            timer,
        });
        if let Some(surface) = self
            .dnd
            .drag
            .as_ref()
            .and_then(|d| d.icon.as_ref())
            .map(|i| i.surface.clone())
        {
            self.drag_icon_committed(&surface);
        }
        self.carry_start();
    }

    /// The point the taskbar's hover and preview panel follow: the drag's while one runs, else
    /// the pointer.
    pub(crate) fn drag_point(&self) -> Point<f64, Logical> {
        match self.dnd.drag.as_ref() {
            Some(d) => d.at,
            None => self.pointer_location(),
        }
    }

    pub(crate) fn drag_finger(&self) -> Option<TouchSlot> {
        self.dnd.drag.as_ref().and_then(|d| d.touch).map(|(s, _)| s)
    }

    /// Finger `slot` moved to `pos`: during a touch drag held by it, the
    /// drag's focus, the taskbar's hover and the rest follow it the way
    /// `drag_motion` follows the pointer. Returns true then, and the
    /// finger's motion goes nowhere else.
    pub fn drag_touch_motion(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) -> bool {
        if self.drag_finger() != Some(slot) {
            return false;
        }
        if let Some(d) = self.dnd.drag.as_mut() {
            d.touch = Some((slot, pos));
            d.at = pos;
        }
        let hit = self.scene_hit(pos);
        self.drag_hover(&hit);
        let focus = self.drag_focus(&hit, pos);
        let surface = focus.as_ref().map(|(s, _)| s.clone());
        if let Some(d) = self.dnd.drag.as_mut() {
            if d.focus != surface {
                d.source.forget_target();
            }
            d.focus = surface;
        }
        if let Some(touch) = self.seat.get_touch() {
            touch.motion(
                self,
                focus.map(|(s, origin)| (s.into(), origin)),
                &TouchMotion {
                    slot,
                    location: pos,
                    time,
                },
            );
            touch.frame(self);
        }
        self.place_drag_icon(pos);
        self.carry_to(pos);
        true
    }

    /// The surface finger `slot` landed on and its origin, while the finger holds an X11 program's
    /// drag, taken up by Reprise ([`Self::x11_drag_started`]) or not.
    fn x11_drag_from(&self, slot: TouchSlot) -> Option<(PointerFocus, Point<f64, Logical>)> {
        if self.drag_running() && !self.x11_drag_running() {
            return None;
        }
        (self.seat.get_touch()?)
            .with_grab(|_, g| {
                (g.start_data().slot == slot && !g.is::<crate::touch::FirstFinger>())
                    .then(|| g.start_data().focus.clone())
            })
            .flatten()?
    }

    /// Offers an X11 program's drag that Reprise has not taken up to the surface under the
    /// finger, which starts it here. Returns whether the touch's frame is still due.
    pub(crate) fn client_touch_motion(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) -> bool {
        self.x11_drag_pointer(slot, pos, time);
        if self.drag_touch_motion(slot, pos, time) {
            return false;
        }
        let Some(touch) = self.seat.get_touch() else {
            return false;
        };
        let x11 = self.x11_drag_from(slot).is_some();
        let focus = x11
            .then(|| self.drag_focus(&self.scene_hit(pos), pos))
            .flatten();
        self.dnd.x11_finger = x11.then_some((slot, pos));
        touch.motion(
            self,
            focus.map(|(s, origin)| (s.into(), origin)),
            &TouchMotion {
                slot,
                location: pos,
                time,
            },
        );
        self.dnd.x11_finger = None;
        true
    }

    /// GTK follows its own drag by the pointer alone, also one a finger began: the pointer goes
    /// with the finger, its left button held on the surface the finger landed on.
    pub(crate) fn x11_drag_pointer(
        &mut self,
        slot: TouchSlot,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) {
        let (Some(pointer), Some(from)) = (self.seat.get_pointer(), self.x11_drag_from(slot))
        else {
            return;
        };
        let pressed = self.dnd.x11_press == Some(slot);
        if !pressed && pointer.is_grabbed() {
            return;
        }
        pointer.motion(
            self,
            Some(from),
            &MotionEvent {
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        if !pressed {
            self.dnd.x11_press = Some(slot);
            self.x11_drag_button(ButtonState::Pressed, time);
        }
        pointer.frame(self);
        self.redraw_pointer();
    }

    /// Finger `slot`, last at `at`, went: the button [`Self::x11_drag_pointer`] holds for it comes
    /// up, which ends the X11 program's side of its drag.
    pub(crate) fn x11_drag_release(
        &mut self,
        slot: TouchSlot,
        at: Point<f64, Logical>,
        time: InputTime,
    ) {
        if self.dnd.x11_press.take_if(|s| *s == slot).is_none() {
            return;
        }
        self.x11_drag_button(ButtonState::Released, time);
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.frame(self);
        }
        self.handle.insert_idle(move |state| {
            state.repoint(at, InputTime::now());
            state.redraw_pointer();
        });
    }

    /// An X11 program takes a cancelled finger for a lifted one and drops on the X11 window under
    /// it: pointer and finger first go to the returned point. None where X11 windows cover all.
    pub(crate) fn x11_drag_aside(
        &mut self,
        slot: TouchSlot,
        time: InputTime,
    ) -> Option<Point<f64, Logical>> {
        self.dnd.x11_press.filter(|s| *s == slot)?;
        let location = self.beside_x11_windows()?;
        let serial = SERIAL_COUNTER.next_serial();
        let to = MotionEvent {
            location,
            serial,
            time,
        };
        self.seat.get_pointer()?.motion(self, None, &to);
        Some(location)
    }

    /// The left button is down for the finger of an X11 program's drag, not for a mouse.
    pub(crate) fn finger_holds_left(&self) -> bool {
        self.dnd.x11_press.is_some()
    }

    fn beside_x11_windows(&self) -> Option<Point<f64, Logical>> {
        let x11: Vec<_> = (self.windows.iter())
            .filter(|w| w.mapped && !w.hidden() && w.x11().is_some())
            .map(|w| w.frame_rect())
            .collect();
        (self.scene.outputs().iter())
            .filter_map(reprisescene::output_rect)
            .flat_map(|o| {
                let (l, t) = (o.loc.x, o.loc.y);
                let (r, b) = (l + o.size.w - 1, t + o.size.h - 1);
                [(l, b), (r, b), (l, t), (r, t)]
            })
            .find(|&(x, y)| !x11.iter().any(|f| f.contains(x, y)))
            .map(|(x, y)| (f64::from(x), f64::from(y)).into())
    }

    fn x11_drag_button(&mut self, state: ButtonState, time: InputTime) {
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.button(
                self,
                &ButtonEvent {
                    button: BTN_LEFT,
                    state,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
        }
    }

    /// The pointer moved to `pos` during the drag: the surface under it
    /// gets the drag's focus. Over the compositor's own drawing the focus
    /// clears, and a desktop or taskbar target answers for itself; a
    /// task button lights and starts the spring-load rest, a group's
    /// button opens its preview panel after the same delay as a resting
    /// pointer does, a thumbnail on it starts a rest of its own, and
    /// Printers' button hands the drag to its window ([`BUTTON_DROP_APP`]).
    /// No other hover of the compositor's own reacts.
    pub fn drag_motion(&mut self, pos: Point<f64, Logical>, time: InputTime) {
        if !self.drag_running() || self.drag_finger().is_some() {
            return;
        }
        if let Some(d) = self.dnd.drag.as_mut() {
            d.at = pos;
        }
        let hit = self.scene_hit(pos);
        self.drag_hover(&hit);
        let focus = self.drag_focus(&hit, pos);
        // A new target is heard from afresh: what the old one accepted
        // goes before Reprise answers for its own.
        let surface = focus.as_ref().map(|(s, _)| s.clone());
        if let Some(d) = self.dnd.drag.as_ref()
            && d.focus != surface
        {
            d.source.forget_target();
        }
        // Reprise's target is left before a client is entered, and
        // answers only once the grab has left the client (leaving resets
        // the source's action).
        let over = match focus {
            Some((surface, origin)) => {
                self.reprise_left();
                self.drag_pointer_motion(Some((surface.into(), origin)), pos, time);
                None
            }
            None => {
                // An X11 program's drag drops on a target only: Reprise's
                // drawing is one (`xdnd`).
                let reprise = self
                    .dnd
                    .drag
                    .as_ref()
                    .filter(|d| d.source.is_x11())
                    .map(|_| (PointerFocus::Reprise, pos));
                self.drag_pointer_motion(reprise, pos, time);
                self.reprise_over(&hit, pos)
            }
        };
        let Some(d) = self.dnd.drag.as_mut() else {
            return;
        };
        d.focus = surface;
        d.over = over;
        d.source.set_reprise_target(over.is_some());
        self.place_drag_icon(pos);
        self.place_drag_image(pos);
        self.carry_to(pos);
        self.update_drag_cursor();
    }

    /// The drag, pointer's or finger's, moved over `hit`: the bar answers
    /// ([`State::drag_hover_bar`]) and a rest starts on a new spot, kept while the drag stays on it.
    fn drag_hover(&mut self, hit: &Hit) {
        let spot = self.drag_hover_bar(hit);
        let now = self.now_ms();
        let Some(d) = self.dnd.drag.as_mut() else {
            return;
        };
        d.rest = match (d.rest, spot) {
            (Some(r), Some(spot)) if r.spot == spot => Some(r),
            (_, Some(spot)) => Some(Rest {
                spot,
                since: now,
                sprung: false,
            }),
            (_, None) => None,
        };
    }

    /// The drag over `hit` lights the task button under it and opens a group's preview panel, or
    /// keeps a shown one up or hands it over, as a pointer's hover does; returns the spot it rests
    /// on. Between a shown panel and its button the drag is on its way to the panel: a button it
    /// crosses there neither lights nor takes the panel.
    fn drag_hover_bar(&mut self, hit: &Hit) -> Option<Spot> {
        match *hit {
            Hit::Taskbar { bar, .. } if crate::taskpreview::bridged(self, bar) => {
                self.taskbar_hover(Some(bar), TaskbarHit::Nothing);
                crate::taskpreview::hover(self, bar, TaskbarHit::Nothing);
                None
            }
            Hit::Taskbar { bar, hit } => {
                let task = match hit {
                    TaskbarHit::Task(i) => Some(i),
                    _ => None,
                };
                let group = task.is_some_and(|i| {
                    (self.bar(bar).and_then(|b| b.slots.get(i)))
                        .is_some_and(|s| s.windows.len() > 1)
                });
                let lit = task.map_or(TaskbarHit::Nothing, TaskbarHit::Task);
                self.taskbar_hover(Some(bar), lit);
                if task.is_none() || group || self.task_preview.is_shown() {
                    crate::taskpreview::hover(self, bar, hit);
                } else {
                    crate::taskpreview::leave(self);
                }
                task.map(|i| Spot::Button(bar, i))
            }
            Hit::TaskPreview { cell } => {
                self.taskbar_hover(None, TaskbarHit::Nothing);
                crate::taskpreview::hover_panel(self, cell);
                cell.and_then(|c| crate::taskpreview::cell_window(self, c))
                    .map(Spot::Thumb)
            }
            _ => {
                self.taskbar_hover(None, TaskbarHit::Nothing);
                crate::taskpreview::leave(self);
                None
            }
        }
    }

    /// The surface a drag at `pos` over `hit` goes to, and its origin; none while it is a keyring
    /// prompt that refuses a drop ([`State::keyring_refuses_drop`]).
    fn drag_focus(
        &self,
        hit: &Hit,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let focus = match hit {
            Hit::Surface {
                surface, origin, ..
            } => Some((surface.clone(), *origin)),
            Hit::Taskbar {
                bar,
                hit: TaskbarHit::Task(i),
            } => self.button_drop(*bar, *i, hit, pos),
            _ => None,
        };
        focus.filter(|(s, _)| !self.keyring_refuses_drop(s))
    }

    /// Just before a release drops the drag: a keyring prompt that took the keyboard under the
    /// resting drag, and so refuses its drop now, loses the drag's focus first, and the drop lands
    /// nowhere.
    pub fn drag_refocus_before_drop(&mut self, time: InputTime) {
        let focus = self.dnd.drag.as_ref().and_then(|d| d.focus.clone());
        if !focus.is_some_and(|s| self.keyring_refuses_drop(&s)) {
            return;
        }
        match self.dnd.drag.as_ref().and_then(|d| d.touch) {
            Some((slot, at)) => {
                self.drag_touch_motion(slot, at, time);
            }
            None => self.drag_motion(self.pointer_location(), time),
        }
    }

    /// The surface a drag over task button `button` of bar `bar` goes to, and the origin that
    /// puts `pos` at [`dropdata::TASK_BUTTON_POINT`] on it ([`BUTTON_DROP_APP`]); none for a button
    /// crossed between a shown panel and its group's button, which stays unlit too.
    fn button_drop(
        &self,
        bar: TreeId,
        button: usize,
        hit: &Hit,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if crate::taskpreview::bridged(self, bar) {
            return None;
        }
        let windows = &self.bar(bar)?.slots.get(button)?.windows;
        let windows: Vec<_> = windows.iter().filter_map(|&w| self.win(w)).collect();
        let i = button_drop_window(
            self.own_target_on(hit, pos).is_some() || self.own_drag_is_programs(),
            windows.iter().map(|&w| ButtonWindow::of(w)),
        )?;
        let w = windows[i];
        w.xdg()?;
        Some((w.wl_surface().clone(), button_drop_origin(pos)))
    }

    fn drag_pointer_motion(
        &mut self,
        focus: Option<(PointerFocus, Point<f64, Logical>)>,
        pos: Point<f64, Logical>,
        time: InputTime,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        pointer.motion(
            self,
            focus,
            &MotionEvent {
                location: pos,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    /// Reprise's own answer for a drag over its drawing `hit` at `pos`: the
    /// cursor it shows, or None where nothing of Reprise's takes the drop.
    /// The desktop's own drag answers itself (`dndsource`), another
    /// program's is answered by `dnddrop`, and a drag without a source
    /// stays inside its client.
    fn reprise_over(
        &mut self,
        hit: &Hit,
        pos: Point<f64, Logical>,
    ) -> Option<&'static [&'static str]> {
        let source = self.drag_source()?;
        match source.origin {
            Origin::Own(_) => self.own_over(hit, pos),
            Origin::Client(_) | Origin::X11 { .. } => self.drop_over(&source, hit, pos),
            Origin::Local(_) => None,
        }
    }

    /// Reprise answers again for the drag where it is, once what its answer rests on came in.
    pub(crate) fn reprise_over_again(&mut self) {
        if self.dnd.drag.as_ref().is_none_or(|d| d.focus.is_some()) {
            return;
        }
        let pos = self.drag_point();
        let over = self.reprise_over(&self.scene_hit(pos), pos);
        if let Some(d) = self.dnd.drag.as_mut() {
            d.over = over;
            d.source.set_reprise_target(over.is_some());
        }
        self.update_drag_cursor();
    }

    fn reprise_left(&mut self) {
        self.own_left();
        self.drop_left();
    }

    pub(crate) fn drag_source(&self) -> Option<DragSource> {
        self.dnd.drag.as_ref().map(|d| d.source.clone())
    }

    pub(crate) fn drag_button(&self) -> Option<u32> {
        self.dnd.drag.as_ref().map(|d| d.button)
    }

    pub fn drag_mods(&self) -> u32 {
        self.dnd.drag.as_ref().map_or(0, |d| d.mods.picking())
    }

    pub fn drag_modifiers(&mut self, held: u32) {
        let switcher_open = self.switcher.is_open();
        let Some(d) = self.dnd.drag.as_mut() else {
            return;
        };
        if d.mods.held(held, switcher_open) {
            self.set_drag_action();
        }
    }

    pub fn drag_spend(&mut self, mods: u32) {
        let Some(d) = self.dnd.drag.as_mut() else {
            return;
        };
        if d.mods.spend(mods) {
            self.set_drag_action();
        }
    }

    pub fn cancel_drag(&mut self) {
        // The X11 program would drop at the button's release, so that must not wait for the lift.
        if self.finger_holds_left() {
            self.cancel_client_touch(InputTime::now());
        }
        let Some(d) = self.dnd.drag.as_ref() else {
            return;
        };
        d.source.set_reprise_target(false);
        let x11 = d.source.is_x11();
        if d.touch.is_some() {
            if let Some(touch) = self.seat.get_touch() {
                touch.unset_grab(self);
            }
        } else if let Some(pointer) = self.seat.get_pointer() {
            let serial = SERIAL_COUNTER.next_serial();
            // An X11 program ends its own side of its drag on the button's
            // release: while the button is held, the press's grab keeps
            // the pointer on its window so the release reaches it.
            match pointer
                .grab_start_data()
                .filter(|_| x11 && self.buttons_down > 0)
            {
                Some(start) => {
                    let grab = smithay::input::SeatHandler::click_grab(self, start);
                    pointer.set_grab(self, grab, serial, Focus::Keep);
                }
                None => pointer.unset_grab(self, serial, InputTime::now()),
            }
        }
        // A grab some other code set in between already ended the drag.
        self.drag_ended(false);
    }

    /// Ask for the action the held modifiers and the drag's button pick.
    /// A target settles its action only on an enter or a change of its
    /// own, so a change over a client leaves and enters that client again.
    fn set_drag_action(&mut self) {
        let Some(d) = self.dnd.drag.as_mut() else {
            return;
        };
        let mods = d.mods.picking();
        let (action, shortcut) = compositor_action(
            d.button == BTN_LEFT,
            mods & keys::MOD_CTRL != 0,
            mods & keys::MOD_SHIFT != 0,
            mods & keys::MOD_ALT != 0,
        );
        d.shortcut = shortcut;
        let changed = d.action != action;
        d.action = action;
        let over_client = d.focus.is_some();
        let touch = d.touch;
        let pos = self.pointer_location();
        let time = InputTime::now();
        if let Some((slot, at)) = touch {
            if changed && over_client {
                if let Some(d) = self.dnd.drag.as_mut() {
                    d.focus = None;
                }
                if let Some(touch) = self.seat.get_touch() {
                    let ev = TouchMotion {
                        slot,
                        location: at,
                        time,
                    };
                    touch.motion(self, None, &ev);
                }
            }
            self.drag_touch_motion(slot, at, time);
            return;
        }
        if !over_client {
            self.drag_motion(pos, time);
        } else if changed {
            if let Some(d) = self.dnd.drag.as_mut() {
                d.focus = None;
            }
            self.drag_pointer_motion(None, pos, time);
            self.drag_motion(pos, time);
        } else {
            self.update_drag_cursor();
        }
    }

    fn drag_icon_committed(&mut self, surface: &WlSurface) {
        let Some(icon) = self
            .dnd
            .drag
            .as_mut()
            .and_then(|d| d.icon.as_mut())
            .filter(|i| &i.surface == surface)
        else {
            return;
        };
        let delta = with_states(surface, |s| {
            s.cached_state
                .get::<SurfaceAttributes>()
                .current()
                .buffer_delta
                .take()
        });
        if let Some(delta) = delta {
            icon.offset += delta;
        }
        let pos = self.drag_point();
        self.place_drag_icon(pos);
    }

    fn place_drag_icon(&mut self, pos: Point<f64, Logical>) {
        let Some(icon) = self.dnd.drag.as_ref().and_then(|d| d.icon.as_ref()) else {
            return;
        };
        let at = pos.to_i32_round() + icon.offset;
        let node = icon.node;
        if self.scene.position(node) != Some(at) {
            let outputs = self.scene.move_on_outputs(node, at.x, at.y);
            crate::backend::schedule_on(self, &outputs, crate::backend::Ask::Content);
        }
    }

    fn update_drag_cursor(&mut self) {
        let Some(d) = self.dnd.drag.as_ref().filter(|d| d.touch.is_none()) else {
            return;
        };
        if d.source.is_x11()
            && d.focus
                .as_ref()
                .is_some_and(|f| self.x11_window_of(f).is_some())
        {
            if self.cursors.drag.take().is_some() {
                self.redraw_cursor();
            }
            return;
        }
        let names = match d.over {
            Some(names) => names,
            None => {
                let over = d.focus.is_some();
                let learnt = d.source.learnt();
                let (accepted, action) = match d.source.origin {
                    Origin::Local(_) => (over, MOVE),
                    _ => (over && learnt.accepted.is_some(), learnt.action),
                };
                cursor_for(accepted, action, d.shortcut)
            }
        };
        let name = names
            .iter()
            .copied()
            .find(|n| self.cursors.has(n))
            .unwrap_or("default");
        if self.cursors.drag != Some(name) {
            log::debug!("drag cursor {name}");
            self.cursors.drag = Some(name);
            self.cursor = CursorImageStatus::default_named();
            self.redraw_cursor();
        }
    }

    fn drag_tick(&mut self) -> TimeoutAction {
        let Some(d) = self.dnd.drag.as_ref() else {
            return TimeoutAction::Drop;
        };
        // A client gone mid-drag takes its source along. This timer ends
        // by returning Drop, not through `drag_ended`.
        if !d.source.alive() {
            if let Some(d) = self.dnd.drag.as_mut() {
                d.timer = None;
            }
            self.cancel_drag();
            return TimeoutAction::Drop;
        }
        self.rehover();
        self.update_drag_cursor();
        self.spring();
        self.field_tick();
        TimeoutAction::ToDuration(CURSOR_TICK)
    }

    fn rehover(&mut self) {
        let Some(focus) = self.dnd.drag.as_ref().map(|d| d.focus.clone()) else {
            return;
        };
        let pos = self.drag_point();
        let hit = self.scene_hit(pos);
        let still = match (&hit, focus) {
            (Hit::Surface { surface, .. }, Some(f)) => *surface == f,
            (Hit::Surface { .. }, None) => false,
            (
                Hit::Taskbar {
                    bar,
                    hit: TaskbarHit::Task(i),
                },
                Some(f),
            ) => self
                .button_drop(*bar, *i, &hit, pos)
                .is_some_and(|(s, _)| s == f),
            (_, f) => f.is_none() && self.drag_finger().is_some(),
        };
        if still {
            return;
        }
        match self.drag_finger() {
            Some(slot) => {
                self.drag_touch_motion(slot, pos, InputTime::now());
            }
            None => self.drag_motion(pos, InputTime::now()),
        }
    }

    fn spring(&mut self) {
        let now = self.now_ms();
        let Some(rest) = self.dnd.drag.as_mut().and_then(|d| d.rest.as_mut()) else {
            return;
        };
        if rest.sprung || !rested(rest.since, now) {
            return;
        }
        rest.sprung = true;
        match rest.spot {
            Spot::Thumb(w) => crate::taskpreview::pick(self, w, false),
            Spot::Button(bar, button) => self.spring_button(bar, button),
        }
    }

    /// The drag rested on task button `button` of bar `bar`: its window comes up as a click
    /// brings it, a group's next one without previews.
    fn spring_button(&mut self, bar: TreeId, button: usize) {
        let Some(windows) = self
            .bar(bar)
            .and_then(|b| b.slots.get(button).map(|s| s.windows.clone()))
        else {
            return;
        };
        // A group's panel opens on its own rest (`drag_hover_bar`) and its thumbnail picks.
        if windows.len() > 1 && self.config.previews.taskbar {
            return;
        }
        self.cycle_group(&windows);
    }

    /// The drag ended: `dropped`, or cancelled or replaced by another grab.
    /// This may run under the pointer's lock (from the grab), so the
    /// follow-up that needs the pointer runs from an idle: a popup grab
    /// held back during it resumes, the pointer enters whatever is under
    /// it again, and the desktop's own drop over a target of Reprise's
    /// lands (`dndsource`), and so does another program's (`dnddrop`).
    fn drag_ended(&mut self, dropped: bool) {
        let Some(d) = self.dnd.drag.take() else {
            return;
        };
        log::debug!("drag ended");
        if dropped {
            crate::tooltip::dropped(self);
        }
        let own_drop = dropped && d.source.learnt().reprise;
        self.own_drag_ended(dropped, own_drop);
        self.drop_drag_ended(&d.source, own_drop);
        if let Some(source) = d.source.data_source() {
            self.carry_end(source);
        }
        if let Some(t) = d.timer {
            self.handle.remove(t);
        }
        if let Some(icon) = d.icon {
            remove_post_commit_hook(&icon.surface, &icon.hook);
            self.redraw_changed(|s| s.scene.destroy(icon.node));
        }
        if self.cursors.drag.take().is_some() {
            self.redraw_cursor();
        }
        // The keys pressed during the drag reached no client (the Escape
        // that cancelled it among them); the key route keeps their
        // releases from it too (`KeyInput::taken`).
        let mods_changed = d.mods.held != d.mods_at_start;
        self.handle
            .insert_idle(move |state| state.after_drag(mods_changed));
    }

    fn after_drag(&mut self, mods_changed: bool) {
        if let Some((grab, serial)) = self.dnd.held_popup.give_back() {
            self.set_popup_grab(grab, serial);
        }
        if mods_changed
            && let Some(keyboard) = self.seat.get_keyboard()
            && let Some(focus) = keyboard.current_focus()
        {
            self.flush_motion();
            // The enter below counts afresh against other programs' menus, as after a withhold.
            self.keyboard_turn.forget_window();
            keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
            keyboard.set_focus(self, Some(focus), SERIAL_COUNTER.next_serial());
        }
        let pos = self.pointer_location();
        self.repoint(pos, InputTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_grab_a_drag_holds_never_takes_the_keyboard_under_the_lock() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let w = h.state.win(t.id).expect("the window");
        let (client, x, y) = (w.geom.client, w.x, w.y);
        h.pointer_to(
            f64::from(x + client.x + client.width / 2),
            f64::from(y + client.y + client.height / 2),
        );
        h.button(crate::input::BTN_LEFT, true);
        h.roundtrip(&mut c);
        let pointer = h.state.seat.get_pointer().expect("pointer");
        let start = crate::popupgrab::press_start(&pointer).expect("the press");
        let ours = start
            .focus
            .as_ref()
            .and_then(|(f, _)| f.surface())
            .expect("the press is on the window");
        let source = DragSource::new(Origin::Local(ours.clone()));
        h.state
            .start_drag(source, None, start, SERIAL_COUNTER.next_serial());
        assert!(h.state.dnd.running());
        let _menu = h.map_popup(&mut c, t, 100, 80);
        assert!(h.state.dnd.holds_popup(), "the drag holds the menu's grab");

        crate::lockview::lock(&mut h.state);
        h.dispatch();
        h.roundtrip(&mut c);
        let kb = h.state.seat.get_keyboard().expect("keyboard");
        assert_eq!(kb.current_focus(), None, "the lock holds the keyboard");
        assert!(!kb.is_grabbed(), "no popup grab came back");
        assert_eq!(c.side.keyboard_focus, None);
        assert!(!h.state.dnd.holds_popup());
    }

    #[test]
    fn a_drag_icon_asks_for_frames_only_on_the_outputs_it_crosses() {
        use crate::backend::take_asked_outputs;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let w = h.state.win(t.id).expect("the window");
        let (client, x, y) = (w.geom.client, w.x, w.y);
        let (px, py) = (
            f64::from(x + client.x + client.width / 2),
            f64::from(y + client.y + client.height / 2),
        );
        h.pointer_to(px, py);
        h.button(crate::input::BTN_LEFT, true);
        h.roundtrip(&mut c);
        let pointer = h.state.seat.get_pointer().expect("pointer");
        let start = crate::popupgrab::press_start(&pointer).expect("the press");
        let ours = (start.focus.as_ref())
            .and_then(|(f, _)| f.surface())
            .expect("the press is on the window");
        let icon = h.bare_surface_drawn(&mut c, 32, 32);
        let source = DragSource::new(Origin::Local(ours.clone()));
        (h.state).start_drag(source, Some(icon), start, SERIAL_COUNTER.next_serial());
        h.settle_animations();
        take_asked_outputs();
        h.pointer_to(px + 40.0, py + 20.0);
        assert_eq!(take_asked_outputs(), ["TEST-1"], "a move on TEST-1");
        h.pointer_to(1000.0, py);
        assert_eq!(
            take_asked_outputs(),
            ["TEST-1", "TEST-2"],
            "the icon across the edge shows on both"
        );
        h.pointer_to(px, py);
        take_asked_outputs();
        h.button(crate::input::BTN_LEFT, false);
        h.roundtrip(&mut c);
        assert!(!h.state.dnd.running(), "the drag ended");
        assert_eq!(take_asked_outputs(), ["TEST-1"], "the drop on TEST-1");
    }

    #[test]
    fn modifiers_pick_the_compositor_action() {
        assert_eq!(compositor_action(true, false, false, false), (NONE, false));
        assert_eq!(compositor_action(true, true, false, false), (COPY, false));
        assert_eq!(compositor_action(true, false, true, false), (MOVE, false));
        assert_eq!(compositor_action(true, false, false, true), (ASK, true));
        assert_eq!(compositor_action(true, true, true, false), (ASK, true));
    }

    #[test]
    fn the_right_button_asks_whatever_is_held() {
        assert_eq!(compositor_action(false, false, false, false), (ASK, false));
        assert_eq!(compositor_action(false, true, false, false), (ASK, false));
        assert_eq!(compositor_action(false, false, false, true), (ASK, false));
    }

    #[test]
    fn the_target_takes_the_asked_action_when_both_sides_allow_it() {
        let all = WlDndAction::Copy | WlDndAction::Move | WlDndAction::Ask;
        assert_eq!(
            choose_action(COPY, all, WlDndAction::Move),
            WlDndAction::Copy
        );
        assert_eq!(choose_action(ASK, all, WlDndAction::Copy), WlDndAction::Ask);
    }

    #[test]
    fn with_nothing_asked_or_the_asked_action_missing_the_target_prefers() {
        let copy_move = WlDndAction::Copy | WlDndAction::Move;
        assert_eq!(
            choose_action(NONE, copy_move, WlDndAction::Move),
            WlDndAction::Move
        );
        assert_eq!(
            choose_action(ASK, copy_move, WlDndAction::Move),
            WlDndAction::Move
        );
        assert_eq!(
            choose_action(MOVE, WlDndAction::Copy, WlDndAction::Copy),
            WlDndAction::Copy
        );
        assert_eq!(
            choose_action(COPY, WlDndAction::empty(), WlDndAction::Copy),
            WlDndAction::empty()
        );
    }

    #[test]
    fn cursor_names_the_action_a_release_performs() {
        assert_eq!(cursor_for(false, COPY, false)[0], "dnd-no-drop");
        assert_eq!(cursor_for(true, NONE, false)[0], "dnd-no-drop");
        assert_eq!(cursor_for(true, COPY, false)[0], "dnd-copy");
        assert_eq!(cursor_for(true, MOVE, false)[0], "dnd-move");
        assert_eq!(cursor_for(true, ASK, false)[0], "dnd-ask");
        assert_eq!(cursor_for(true, ASK, true)[0], "dnd-link");
        assert_eq!(cursor_for(true, COPY, true)[0], "dnd-copy");
    }

    #[test]
    fn a_drag_from_outside_a_sandbox_is_marked_as_naming_its_files() {
        use reprisefs::dropdata::{FILE_TRANSFER, HOST_FILES, URI_LIST};
        let m = |ms: &[&str]| ms.iter().map(|m| m.to_string()).collect::<Vec<_>>();
        assert_eq!(host_mark(&m(&[FILE_TRANSFER, URI_LIST]), false), Some(true));
        assert_eq!(host_mark(&m(&[FILE_TRANSFER, HOST_FILES]), false), None);
        assert_eq!(host_mark(&m(&[URI_LIST]), false), None);
        assert_eq!(
            host_mark(&m(&[FILE_TRANSFER, HOST_FILES]), true),
            Some(false)
        );
        assert_eq!(host_mark(&m(&[FILE_TRANSFER, URI_LIST]), true), None);
    }

    #[test]
    fn a_target_sees_the_marked_types() {
        use reprisefs::dropdata::{FILE_TRANSFER, HOST_FILES, SANDBOXED, SANDBOXED_APP, URI_LIST};
        let m = |ms: &[&str]| ms.iter().map(|m| m.to_string()).collect::<Vec<_>>();
        let sandboxed = Mark::Sandboxed(None);
        assert_eq!(
            marked(m(&[FILE_TRANSFER, URI_LIST]), &Mark::Host),
            m(&[FILE_TRANSFER, URI_LIST, HOST_FILES])
        );
        assert_eq!(
            marked(m(&[HOST_FILES, FILE_TRANSFER, HOST_FILES]), &sandboxed),
            m(&[FILE_TRANSFER, SANDBOXED])
        );
        assert_eq!(marked(m(&[URI_LIST]), &Mark::Host), m(&[URI_LIST]));
        assert_eq!(
            marked(m(&[URI_LIST]), &sandboxed),
            m(&[URI_LIST, SANDBOXED]),
            "a sandboxed URI list alone"
        );
        assert_eq!(
            marked(m(&[SANDBOXED, URI_LIST, SANDBOXED]), &Mark::Host),
            m(&[URI_LIST]),
            "a host program's forged mark"
        );
        let forged = format!("{SANDBOXED_APP}org.example.Other");
        let own = format!("{SANDBOXED_APP}org.example.App");
        assert_eq!(
            marked(m(&[&forged, URI_LIST]), &Mark::Host),
            m(&[URI_LIST]),
            "a host program's forged app"
        );
        assert_eq!(
            marked(
                m(&[&forged, URI_LIST]),
                &Mark::Sandboxed(Some("org.example.App".into()))
            ),
            m(&[URI_LIST, SANDBOXED, &own]),
            "a sandboxed program's forged app gives way to its own"
        );
    }

    #[test]
    fn a_flatpak_programs_drag_names_its_app_and_a_host_programs_names_none() {
        use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
        use wayland_client::Proxy;
        let mut h = crate::harness::Harness::new();
        let offered = |c: &mut crate::harness::TestClient, h: &mut crate::harness::Harness| {
            let theirs = c.data_source(&[dropdata::URI_LIST], b"file:///tmp/a\r\n");
            h.roundtrip(c);
            let ours: WlDataSource = (c.server)
                .object_from_protocol_id(&h.state.dh, theirs.id().protocol_id())
                .expect("the server's source");
            let source = DragSource::new(Origin::Client(ours));
            Mark::of(&source.metadata().unwrap().mime_types)
        };
        let mut flatpak = h.connect_in_flatpak("org.example.App");
        assert_eq!(
            offered(&mut flatpak, &mut h),
            Mark::Sandboxed(Some("org.example.App".into()))
        );
        let mut snap = h.connect_in_snap("chat_chat");
        assert_eq!(
            offered(&mut snap, &mut h),
            Mark::Sandboxed(Some("snap.chat".into()))
        );
        let mut unnamed = h.connect_sandboxed();
        assert_eq!(offered(&mut unnamed, &mut h), Mark::Sandboxed(None));
        let mut host = h.connect();
        assert_eq!(offered(&mut host, &mut h), Mark::Host);
    }

    #[test]
    fn a_modifier_held_for_reprises_keys_picks_no_action_until_released() {
        const SHIFT: u32 = keys::MOD_SHIFT;
        const ALT: u32 = keys::MOD_ALT;
        let spent = spent_after(ALT, ALT | SHIFT, true);
        assert_eq!(spent, ALT | SHIFT);
        let spent = spent_after(spent, SHIFT, false);
        assert_eq!(spent, SHIFT);
        let spent = spent_after(spent, 0, false);
        assert_eq!(spent, 0);
        assert_eq!(spent_after(spent, ALT, false), 0);
    }

    #[test]
    fn the_lock_and_a_capture_refuse_a_drag() {
        assert!(may_start(false, true, false));
        assert!(!may_start(false, true, true), "locked or captured");
        assert!(!may_start(true, true, false), "another drag runs");
        assert!(!may_start(false, false, false), "another client's press");
    }

    #[test]
    fn a_modifier_picks_the_action_until_reprises_own_keys_spend_it() {
        let (ctrl, alt) = (keys::MOD_CTRL, keys::MOD_ALT);
        let mut m = DragMods::default();
        assert!(m.held(ctrl, false), "Ctrl pressed mid-drag picks a copy");
        assert_eq!(m.picking(), ctrl);
        assert!(m.held(ctrl | alt, false));
        assert!(m.spend(alt));
        assert_eq!(m.picking(), ctrl, "the Alt of Alt+Tab picks nothing");
        assert!(
            !m.spend(keys::MOD_SHIFT),
            "a modifier not held is not spent"
        );
        assert!(!m.held(ctrl, false));
        assert!(m.held(ctrl | alt, false));
        assert_eq!(m.picking(), ctrl | alt);
    }

    #[test]
    fn a_taskbar_button_springs_after_the_tooltip_delay() {
        assert_eq!(SPRING_MS, 500);
        assert!(!rested(1000, 1499));
        assert!(rested(1000, 1500));
        assert!(rested(u32::MAX - 100, 400));
        assert!(!rested(u32::MAX - 100, 300));
    }

    #[test]
    fn a_drag_over_a_task_button_goes_only_to_the_printers_folder_window() {
        let win = |app: &str, parent, host| ButtonWindow {
            app: app.into(),
            parent,
            host,
        };
        let queue_then_folder = || {
            [
                win("reprise.printers", true, true),
                win("reprise.printers", false, true),
            ]
        };
        assert_eq!(button_drop_window(false, queue_then_folder()), Some(1));
        assert_eq!(
            button_drop_window(true, queue_then_folder()),
            None,
            "a program pinned onto the row stays Reprise's"
        );
        let impostor_first = [
            win("reprise.printers", false, false),
            win("reprise.printers", false, true),
        ];
        assert_eq!(
            button_drop_window(false, impostor_first),
            Some(1),
            "a sandboxed client's app id is not taken at its word"
        );
        let others = [
            win("reprise.explorer", false, true),
            win("reprise.notepad", false, true),
        ];
        assert_eq!(button_drop_window(false, others), None);
    }

    #[test]
    fn a_sandboxed_window_named_like_printers_is_no_host_window() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut sandboxed = h.connect_sandboxed();
        let impostor = h.map_toplevel(&mut sandboxed, BUTTON_DROP_APP, 300, 200);
        let mut host = h.connect();
        let printers = h.map_toplevel(&mut host, BUTTON_DROP_APP, 300, 200);
        let of = |t: &crate::harness::Toplevel| ButtonWindow::of(h.state.win(t.id).unwrap());
        assert!(!of(&impostor).host, "a sandboxed client's window");
        assert_eq!(of(&impostor).app, BUTTON_DROP_APP);
        assert!(of(&printers).host, "a host client's window");
    }

    #[test]
    fn a_drag_over_the_button_lands_at_the_task_button_point_on_the_surface() {
        let pos = Point::from((412.5, 1060.25));
        let local = pos - button_drop_origin(pos);
        let (x, y) = dropdata::TASK_BUTTON_POINT;
        assert_eq!(local, Point::from((f64::from(x), f64::from(y))));
    }

    #[derive(Default)]
    struct Heard(Mutex<Vec<String>>);

    impl IsAlive for Heard {
        fn alive(&self) -> bool {
            true
        }
    }

    impl Source for Heard {
        fn metadata(&self) -> Option<SourceMetadata> {
            Some(SourceMetadata {
                mime_types: vec!["text/uri-list".into()],
                dnd_actions: [COPY].into_iter().collect(),
            })
        }
        fn choose_action(&self, action: DndAction) {
            self.0.lock().unwrap().push(format!("{action:?}"));
        }
        fn send(&self, mime_type: &str, _fd: OwnedFd) {
            self.0.lock().unwrap().push(format!("send {mime_type}"));
        }
        fn drop_performed(&self) {
            self.0.lock().unwrap().push("drop".into());
        }
        fn cancel(&self) {
            self.0.lock().unwrap().push("cancel".into());
        }
        fn finished(&self) {
            self.0.lock().unwrap().push("finished".into());
        }
    }

    #[test]
    fn an_x11_drag_allows_the_actions_its_source_lists() {
        let source = DragSource::x11(Arc::new(Heard::default()), X11Mark::Cleared, None);
        let actions = || source.metadata().unwrap().dnd_actions.to_vec();
        assert_eq!(actions(), [COPY], "only what the source asks for");
        source.learnt().listed = vec![COPY, MOVE];
        assert_eq!(actions(), [COPY, MOVE], "XdndActionList adds the move");
    }

    #[test]
    fn an_x11_file_drag_is_marked_until_a_census_clears_it_and_refused_for_good_once_a_read_is() {
        let heard = Arc::new(Heard::default());
        let source = DragSource::x11(heard.clone(), X11Mark::Marked, None);
        let marked = || dropdata::sandboxed(&source.metadata().unwrap().mime_types);
        assert!(source.sandboxed() && marked());
        source.x11_clear();
        assert!(!source.sandboxed() && !marked());
        source.x11_refuse();
        source.x11_clear();
        assert!(
            source.sandboxed() && marked(),
            "a refused read keeps it marked"
        );
        let (_read, write) = std::io::pipe().unwrap();
        source.send(dropdata::URI_LIST, write.into());
        assert!(
            heard.0.lock().unwrap().is_empty(),
            "no later read reaches the source, through any offer"
        );
    }

    #[test]
    fn an_x11_drag_on_reprises_target_is_a_drop_its_source_hears_through() {
        use crate::xdnd::Offer;
        use smithay::input::dnd::OfferData;
        let heard = Arc::new(Heard::default());
        let source = DragSource::x11(heard.clone(), X11Mark::Cleared, None);
        assert!(source.is_x11());
        let offer = Offer::Reprise(source.clone());
        assert!(!offer.validated(), "nothing of Reprise's takes it yet");
        source.set_reprise_target(true);
        source.choose_action(COPY);
        assert!(offer.validated(), "a folder icon takes it");
        source.cancel();
        source.refuse();
        assert_eq!(*heard.0.lock().unwrap(), ["Copy", "cancel"]);
        assert!(!offer.validated());
    }

    #[test]
    fn every_cursor_list_ends_in_the_default() {
        for accepted in [false, true] {
            for action in [NONE, COPY, MOVE, ASK] {
                for shortcut in [false, true] {
                    let names = cursor_for(accepted, action, shortcut);
                    assert_eq!(names.last(), Some(&"default"));
                }
            }
        }
    }
}

#[cfg(test)]
mod spring_tests {
    use super::*;
    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::taskbar::TaskKey;

    /// A text drag held from `source`'s window, which has the keyboard.
    fn drag_from(h: &mut Harness, c: &mut TestClient, source: &Toplevel) {
        h.state.focus_window(source.id);
        let w = h.state.win(source.id).expect("the window");
        let (g, x, y) = (w.geom.client, w.x, w.y);
        h.pointer_to(
            f64::from(x + g.x + g.width / 2),
            f64::from(y + g.y + g.height / 2),
        );
        h.button(BTN_LEFT, true);
        h.roundtrip(c);
        c.start_text_drag(source.shell);
        h.roundtrip(c);
        assert!(h.state.drag_running(), "the drag started");
    }

    /// The screen point at the centre of the first bar's task button holding `w`.
    fn button_centre(h: &Harness, w: WindowId) -> (f64, f64) {
        let bar = &h.state.bars[0];
        let origin = h.state.bar_drawn(&bar.output).shown;
        let i = (bar.slots.iter().position(|s| s.windows.contains(&w))).expect("its task button");
        let r = bar.layout.tasks[i];
        (
            f64::from(origin.x + r.x + r.width / 2),
            f64::from(origin.y + r.y + r.height / 2),
        )
    }

    fn rest(h: &mut Harness) {
        h.run_for(u64::from(SPRING_MS) + 150);
    }

    /// A text drag held by finger 0 from `source`'s window, which has the keyboard.
    fn touch_drag_from(h: &mut Harness, c: &mut TestClient, source: &Toplevel) {
        h.add_touchscreen();
        c.bind_touch();
        h.roundtrip(c);
        h.state.focus_window(source.id);
        let w = h.state.win(source.id).expect("the window");
        let (g, x, y) = (w.geom.client, w.x, w.y);
        h.finger_down(
            0,
            f64::from(x + g.x + g.width / 2),
            f64::from(y + g.y + g.height / 2),
        );
        h.roundtrip(c);
        c.start_touch_text_drag(source.shell);
        h.roundtrip(c);
        assert!(h.state.drag_finger().is_some(), "the finger's drag started");
    }

    /// `covered` mapped first and `source` over it, both at the same place.
    fn covered(config: &str, covered: &str, source: &str) -> (Harness, TestClient, [Toplevel; 2]) {
        let mut h = Harness::with_config(crate::config::Config::parse(config).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let under = h.map_titled(&mut c, covered, "Under", (300, 200));
        let over = h.map_titled(&mut c, source, "Over", (300, 200));
        h.state.move_to(under.id, 100, 100);
        h.state.move_to(over.id, 100, 100);
        h.dispatch();
        (h, c, [under, over])
    }

    /// As [`covered`], with `source` dragging.
    fn covered_pair(
        config: &str,
        covered_app: &str,
        source: &str,
    ) -> (Harness, TestClient, [Toplevel; 2]) {
        let (mut h, mut c, [under, over]) = covered(config, covered_app, source);
        drag_from(&mut h, &mut c, &over);
        (h, c, [under, over])
    }

    #[test]
    fn a_touch_drag_resting_on_a_task_button_lights_it_and_brings_its_covered_window_forward() {
        let (mut h, mut c, [under, over]) = covered("", "test.under", "test.over");
        touch_drag_from(&mut h, &mut c, &over);
        let (x, y) = button_centre(&h, under.id);
        h.finger_to(0, x, y);
        let hot = h.state.bars[0].task_hot;
        assert_eq!(hot, Some(TaskKey::Window(under.id)), "the button shows hot");
        rest(&mut h);
        assert_eq!(h.state.focused, Some(under.id));
        assert_eq!(h.state.focus_order.last(), Some(&under.id));
        assert!(h.state.drag_running(), "the drag goes on");
        h.finger_up(0);
        h.roundtrip(&mut c);
        h.dispatch();
        assert!(!h.state.drag_running());
        assert_eq!(h.state.bars[0].task_hot, None, "the button is plain again");
    }

    #[test]
    fn each_touch_drag_ends_its_finger_for_the_client_and_drops_its_own_data() {
        use crate::harness::TouchHeard;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.add_touchscreen();
        let mut b = h.connect();
        let target = h.map_toplevel(&mut b, "target.app", 300, 200);
        b.side.takes_drags = true;
        b.data_device();
        h.roundtrip(&mut b);
        let mut a = h.connect();
        let source = h.map_toplevel(&mut a, "source.app", 300, 200);
        a.bind_touch();
        h.roundtrip(&mut a);
        h.state.move_to(source.id, 40, 40);
        h.state.move_to(target.id, 600, 400);
        let centre = |h: &Harness, id| {
            let w = h.state.win(id).expect("the window");
            let g = w.geom.client;
            (
                f64::from(w.x + g.x + g.width / 2),
                f64::from(w.y + g.y + g.height / 2),
            )
        };
        let (sx, sy) = centre(&h, source.id);
        let (tx, ty) = centre(&h, target.id);
        for (n, mime) in ["text/x-first", "text/x-second"].into_iter().enumerate() {
            a.side.touch_heard.clear();
            h.finger_down(0, sx, sy);
            h.finger_to(0, sx + 20.0, sy);
            h.roundtrip(&mut a);
            a.start_touch_drag_offering(source.shell, mime);
            h.roundtrip(&mut a);
            assert!(h.state.drag_finger().is_some(), "drag {n} started");
            h.finger_to(0, tx, ty);
            h.roundtrip(&mut b);
            h.finger_up(0);
            h.roundtrip(&mut b);
            h.roundtrip(&mut a);
            assert!(!h.state.drag_running(), "drag {n} ended");
            assert_eq!(b.side.drops, n as u32 + 1, "drag {n} dropped");
            assert!(
                b.last_offer_mimes().iter().any(|m| m == mime),
                "drag {n} offers {mime}: {:?}",
                b.last_offer_mimes()
            );
            let heard = &a.side.touch_heard;
            let Some(&TouchHeard::Down(id, down_at)) = heard.first() else {
                panic!("drag {n} began with a down: {heard:?}");
            };
            assert!(
                heard.ends_with(&[TouchHeard::Up(id), TouchHeard::Frame]),
                "drag {n}'s touch ends with its up and a frame: {heard:?}"
            );
            assert!(
                !heard.contains(&TouchHeard::Motion(id, down_at)),
                "no motion goes back to the down's point: {heard:?}"
            );
        }
    }

    #[test]
    fn a_cancelled_touch_drag_cancels_the_clients_touch() {
        let (mut h, mut c, [_, over]) = covered("", "test.under", "test.over");
        touch_drag_from(&mut h, &mut c, &over);
        h.finger_cancel(0);
        h.roundtrip(&mut c);
        assert!(!h.state.drag_running(), "the drag ended");
        let heard = &c.side.touch_heard;
        assert_eq!(
            heard.last(),
            Some(&crate::harness::TouchHeard::Cancel),
            "the client's touch is cancelled: {heard:?}"
        );
    }

    #[test]
    fn a_second_finger_on_the_source_moves_and_lifts_for_its_client_during_a_touch_drag() {
        use crate::harness::TouchHeard;
        let (mut h, mut c, [_, over]) = covered("", "test.under", "test.over");
        h.add_touchscreen();
        c.bind_touch();
        h.roundtrip(&mut c);
        h.state.focus_window(over.id);
        let w = h.state.win(over.id).expect("the window");
        let g = w.geom.client;
        let x = f64::from(w.x + g.x + g.width / 2);
        let y = f64::from(w.y + g.y + g.height / 2);
        h.finger_down(0, x, y);
        h.roundtrip(&mut c);
        let drag_serial = c.side.touch_down_serial;
        h.finger_down(1, x + 30.0, y);
        h.roundtrip(&mut c);
        let Some(&TouchHeard::Down(second, _)) = c
            .side
            .touch_heard
            .iter()
            .rfind(|e| matches!(e, TouchHeard::Down(..)))
        else {
            panic!("the second finger went down: {:?}", c.side.touch_heard);
        };
        c.side.touch_down_serial = drag_serial;
        c.start_touch_text_drag(over.shell);
        h.roundtrip(&mut c);
        assert!(h.state.drag_running(), "the first finger's drag started");
        c.side.touch_heard.clear();
        h.finger_to(1, x + 40.0, y);
        h.finger_up(1);
        h.roundtrip(&mut c);
        assert!(h.state.drag_running(), "the drag goes on");
        let heard = &c.side.touch_heard;
        assert!(
            heard
                .iter()
                .any(|e| matches!(e, TouchHeard::Motion(id, _) if *id == second)),
            "the second finger's motion reaches its client: {heard:?}"
        );
        assert!(
            heard.ends_with(&[TouchHeard::Up(second), TouchHeard::Frame]),
            "the second finger's touch ends with its up and a frame: {heard:?}"
        );
        h.finger_up(0);
        h.roundtrip(&mut c);
        assert!(!h.state.drag_running(), "the drag ended");
    }

    /// The messages of the `tracing` warnings raised on this thread while `f` runs.
    fn tracing_warnings(f: impl FnOnce()) -> Vec<String> {
        use std::sync::{Arc, Mutex};
        use tracing::field::{Field, Visit};
        use tracing::span::{Attributes, Id, Record};
        use tracing::subscriber::Interest;
        use tracing::{Event, Level, Metadata, Subscriber};

        struct Warnings(Arc<Mutex<Vec<String>>>);
        struct Message(String);
        impl Visit for Message {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }
        impl Subscriber for Warnings {
            fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
                Interest::sometimes()
            }
            fn enabled(&self, meta: &Metadata<'_>) -> bool {
                meta.is_event() && *meta.level() == Level::WARN
            }
            fn new_span(&self, _: &Attributes<'_>) -> Id {
                Id::from_u64(1)
            }
            fn record(&self, _: &Id, _: &Record<'_>) {}
            fn record_follows_from(&self, _: &Id, _: &Id) {}
            fn event(&self, event: &Event<'_>) {
                let mut m = Message(String::new());
                event.record(&mut m);
                self.0.lock().unwrap().push(m.0);
            }
            fn enter(&self, _: &Id) {}
            fn exit(&self, _: &Id) {}
        }

        let seen = Arc::new(Mutex::new(Vec::new()));
        tracing::subscriber::with_default(Warnings(seen.clone()), f);
        std::mem::take(&mut *seen.lock().unwrap())
    }

    #[test]
    fn a_finger_put_down_during_a_touch_drag_leaves_no_frame_due() {
        let (mut h, mut c, [_, over]) = covered("", "test.under", "test.over");
        touch_drag_from(&mut h, &mut c, &over);
        let w = h.state.win(over.id).expect("the window");
        let g = w.geom.client;
        let x = f64::from(w.x + g.x + g.width / 2) + 30.0;
        let y = f64::from(w.y + g.y + g.height / 2);
        c.side.touch_heard.clear();
        let warnings = tracing_warnings(|| {
            h.finger_down(1, x, y);
            h.finger_to(1, x + 10.0, y);
            h.finger_up(1);
        });
        h.roundtrip(&mut c);
        assert!(
            !warnings
                .iter()
                .any(|w| w.contains("frame called without prior events")),
            "no touch frame is sent with nothing in it: {warnings:?}"
        );
        assert!(
            c.side.touch_heard.is_empty(),
            "no client hears the second finger: {:?}",
            c.side.touch_heard
        );
        assert!(h.state.drag_running(), "the drag goes on");
        h.finger_up(0);
        h.roundtrip(&mut c);
        assert!(!h.state.drag_running(), "the drag ended");
    }

    #[test]
    fn a_touch_drag_resting_on_a_group_opens_its_panel_and_a_thumbnail_brings_its_window_forward() {
        let config = "[taskbar]\nbuttons = \"combine\"\n";
        let (mut h, mut c, [under, over]) = covered(config, "test.app", "test.app");
        touch_drag_from(&mut h, &mut c, &over);
        let (x, y) = button_centre(&h, under.id);
        h.finger_to(0, x, y);
        rest(&mut h);
        h.settle_animations();
        assert!(h.state.task_preview.is_shown(), "the group's panel opened");
        assert_eq!(h.state.focused, Some(over.id));
        let edge = f64::from(h.state.bar_drawn(&h.state.bars[0].output).shown.y);
        let hit = h.state.scene_hit(Point::from((x, edge)));
        assert!(
            matches!(
                hit,
                Hit::Taskbar {
                    hit: TaskbarHit::Nothing,
                    ..
                }
            ),
            "the bar's edge above the button is bare"
        );
        h.finger_to(0, x, edge);
        assert!(
            h.state.task_preview.is_shown(),
            "the panel stays over the bar's edge"
        );
        let (cx, cy) = crate::taskpreview::cell_centre(&h.state, under.id).expect("its thumbnail");
        h.finger_to(0, cx, cy);
        rest(&mut h);
        h.settle_animations();
        assert_eq!(
            h.state.focused,
            Some(under.id),
            "the thumbnail's window came forward"
        );
        assert!(!h.state.task_preview.is_shown(), "the panel went");
        assert!(h.state.drag_running(), "the drag goes on");
    }

    #[test]
    fn a_drag_onto_a_one_window_button_hands_a_shown_panel_over_to_it() {
        let config = "[taskbar]\nbuttons = \"combine\"\n";
        let mut h = Harness::with_config(crate::config::Config::parse(config).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let solo = h.map_titled(&mut c, "test.solo", "Solo", (300, 200));
        let group = ["One", "Two"].map(|t| h.map_titled(&mut c, "test.app", t, (300, 200)));
        h.dispatch();
        drag_from(&mut h, &mut c, &group[1]);
        let (x, y) = button_centre(&h, group[0].id);
        h.pointer_to(x, y);
        rest(&mut h);
        h.settle_animations();
        assert!(h.state.task_preview.is_shown(), "the group's panel opened");
        let (x, y) = button_centre(&h, solo.id);
        h.pointer_to(x, y);
        h.settle_animations();
        let bar = &h.state.bars[0];
        let i = bar.slots.iter().position(|s| s.windows == [solo.id]);
        assert_eq!(
            crate::taskpreview::armed_for(&h.state),
            Some((bar.tree, i.expect("its button"))),
            "the panel moved to the one-window button"
        );
        assert!(h.state.task_preview.is_shown(), "a panel stays up");
        rest(&mut h);
        assert_eq!(h.state.focused, Some(solo.id), "its window came forward");
        assert!(h.state.drag_running());
    }

    #[test]
    fn a_drag_crossing_a_one_window_button_between_a_group_and_its_panel_keeps_the_panel() {
        let config = "[taskbar]\nbuttons = \"combine\"\nrows = 2\n";
        let mut h = Harness::with_config(crate::config::Config::parse(config).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let solos: Vec<Toplevel> = (0..40)
            .map(|k| h.map_titled(&mut c, &format!("test.solo{k}"), "Solo", (300, 200)))
            .collect();
        let group = ["One", "Two"].map(|t| h.map_titled(&mut c, "test.app", t, (300, 200)));
        h.dispatch();
        let crossed = |h: &Harness| {
            let bar = &h.state.bars[0];
            let gi = (bar.slots.iter().position(|s| s.windows.len() == 2)).unwrap();
            let g = bar.layout.tasks[gi];
            let si = (bar.layout.tasks.iter())
                .position(|r| r.y < g.y && r.x < g.right() && g.x < r.right())
                .expect("a button in the row above the group's");
            bar.slots[si].windows[0]
        };
        let printers = crossed(&h);
        let shell = &c.side.shells[solos.iter().find(|t| t.id == printers).unwrap().shell];
        shell.toplevel.set_app_id(BUTTON_DROP_APP.into());
        shell.surface.commit();
        h.roundtrip(&mut c);
        h.dispatch();
        assert_eq!(h.state.win(printers).unwrap().app_id(), BUTTON_DROP_APP);
        assert_eq!(crossed(&h), printers, "the crossed button takes drops");
        drag_from(&mut h, &mut c, &group[1]);
        let (x, y) = button_centre(&h, group[0].id);
        h.pointer_to(x, y);
        rest(&mut h);
        h.settle_animations();
        assert!(h.state.task_preview.is_shown(), "the group's panel opened");
        let bar = &h.state.bars[0];
        let (tree, origin) = (bar.tree, h.state.bar_drawn(&bar.output).shown);
        let gi = (bar.slots.iter().position(|s| s.windows.len() == 2)).expect("the group's button");
        let g = bar.layout.tasks[gi];
        let (si, s) = (bar.layout.tasks.iter().enumerate())
            .find(|(_, r)| r.y < g.y && r.x < g.right() && g.x < r.right())
            .expect("a button in the row above the group's");
        assert_eq!(bar.slots[si].windows.len(), 1, "a one-window button");
        let x = f64::from(origin.x + (s.x.max(g.x) + s.right().min(g.right())) / 2);
        let y = f64::from(origin.y + s.y + s.height / 2);
        let hit = h.state.scene_hit(Point::from((x, y)));
        assert!(
            matches!(hit, Hit::Taskbar { hit: TaskbarHit::Task(k), .. } if k == si),
            "the drag crosses the one-window button"
        );
        h.pointer_to(x, y);
        h.settle_animations();
        assert_eq!(
            crate::taskpreview::armed_for(&h.state),
            Some((tree, gi)),
            "the group's panel stays"
        );
        assert_eq!(
            h.state.bars[0].task_hot, None,
            "the crossed button stays plain"
        );
        assert_eq!(
            h.state.dnd.drag.as_ref().unwrap().focus,
            None,
            "nor does it take the drop"
        );
        rest(&mut h);
        assert_eq!(h.state.focused, Some(group[1].id), "nothing came forward");
        let (cx, cy) =
            crate::taskpreview::cell_centre(&h.state, group[0].id).expect("its thumbnail");
        h.pointer_to(cx, cy);
        rest(&mut h);
        h.settle_animations();
        assert_eq!(
            h.state.focused,
            Some(group[0].id),
            "the thumbnail's window came forward"
        );
        assert!(h.state.drag_running(), "the drag goes on");
    }

    #[test]
    fn a_drag_over_the_desktop_reads_each_windows_tree_once_a_motion() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.state.move_to(t.id, 100, 100);
        h.map_toplevel(&mut c, "other.app", 300, 200);
        drag_from(&mut h, &mut c, &t);
        let motion = |h: &mut Harness, x: f64| {
            let was = reprisescene::tree_walks();
            (h.state).drag_motion((x, 700.0).into(), InputTime::now());
            reprisescene::tree_walks() - was
        };
        motion(&mut h, 900.0);
        let d = h.state.dnd.drag.as_ref().expect("a drag");
        assert_eq!(d.focus, None, "over the desktop");
        assert_eq!(motion(&mut h, 901.0), 2, "two windows");
    }

    #[test]
    fn a_drag_resting_on_a_task_button_lights_it_and_brings_its_covered_window_forward() {
        let (mut h, _c, [under, over]) = covered_pair("", "test.under", "test.over");
        let (x, y) = button_centre(&h, under.id);
        h.pointer_to(x, y);
        let hot = h.state.bars[0].task_hot;
        assert_eq!(hot, Some(TaskKey::Window(under.id)), "the button shows hot");
        h.run_for(u64::from(SPRING_MS) - 200);
        h.pointer_to(x + 3.0, y + 1.0);
        h.run_for(250);
        assert_eq!(h.state.focused, Some(under.id), "a nudge keeps the rest");
        assert_eq!(
            h.state.focus_order.last(),
            Some(&under.id),
            "it came forward"
        );
        assert!(h.state.drag_running(), "the drag goes on");
        assert_ne!(h.state.focused, Some(over.id));
    }

    #[test]
    fn a_drag_resting_on_a_minimized_windows_task_button_restores_it() {
        let (mut h, _c, [under, _]) = covered_pair("", "test.under", "test.over");
        h.state.set_minimized(under.id, true);
        h.dispatch();
        let (x, y) = button_centre(&h, under.id);
        h.pointer_to(x, y);
        rest(&mut h);
        assert!(!h.state.win(under.id).unwrap().minimized, "it came back");
        assert_eq!(h.state.focused, Some(under.id));
        assert!(h.state.drag_running());
    }

    #[test]
    fn a_drag_passing_over_a_task_button_brings_nothing_forward() {
        let (mut h, _c, [under, over]) = covered_pair("", "test.under", "test.over");
        let (x, y) = button_centre(&h, under.id);
        h.pointer_to(x, y);
        h.run_for(u64::from(SPRING_MS) - 200);
        h.pointer_to(600.0, 300.0);
        rest(&mut h);
        assert_eq!(h.state.focused, Some(over.id));
        assert_eq!(h.state.bars[0].task_hot, None, "the button is plain again");
        assert!(h.state.drag_running());
    }

    #[test]
    fn a_drag_resting_on_a_group_opens_its_panel_and_a_thumbnail_brings_its_window_forward() {
        let config = "[taskbar]\nbuttons = \"combine\"\n";
        let (mut h, _c, [under, over]) = covered_pair(config, "test.app", "test.app");
        let (x, y) = button_centre(&h, under.id);
        h.pointer_to(x, y);
        rest(&mut h);
        h.settle_animations();
        assert!(h.state.task_preview.is_shown(), "the group's panel opened");
        assert_eq!(
            h.state.focused,
            Some(over.id),
            "the button alone raises nothing"
        );
        let (cx, cy) = crate::taskpreview::cell_centre(&h.state, under.id).expect("its thumbnail");
        h.pointer_to(cx, cy);
        rest(&mut h);
        h.settle_animations();
        assert_eq!(
            h.state.focused,
            Some(under.id),
            "the thumbnail's window came forward"
        );
        assert!(!h.state.task_preview.is_shown(), "the panel went");
        assert!(h.state.drag_running(), "the drag goes on");
    }

    #[test]
    fn without_previews_a_drag_resting_on_a_group_brings_up_the_window_a_click_would() {
        let config = "[taskbar]\nbuttons = \"combine\"\n[previews]\ntaskbar = false\n";
        let (mut h, _c, [under, _]) = covered_pair(config, "test.app", "test.app");
        let (x, y) = button_centre(&h, under.id);
        h.pointer_to(x, y);
        rest(&mut h);
        assert!(!h.state.task_preview.is_shown());
        assert_eq!(
            h.state.focused,
            Some(under.id),
            "the group's next window came forward"
        );
        assert!(h.state.drag_running());
    }
}
