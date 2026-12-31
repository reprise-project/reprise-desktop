//! Input events from any backend: the keyboard goes to the focused window (Ctrl+Alt+Fn switches VT
//! first; keys go through `keyboard`), the pointer moves over the outputs, a press focuses and
//! raises the window under it, and a press on a frame moves, sizes or works its caption buttons.

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, Device as _, Event, InputBackend, InputEvent,
        InputTime, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent,
    },
    input::pointer::AxisFrame,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle},
};

use reprisekit::classic::frame::{CaptionButton, Edges, FrameHit};

use reprisescene::TreeId;

use crate::{
    compositor::State,
    inputproto::InputSource,
    raster::Rect,
    taskbar::{TaskKey, TaskbarHit},
    window::WindowId,
};

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;

/// What is under the cursor.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// A window's tree whose window is gone, or a sheet a peek drew: the point goes nowhere.
    Nothing,
    /// The desktop: an icon's index, or None for empty desktop (the wallpaper or no node at all).
    Desktop {
        index: Option<usize>,
    },
    /// A desktop widget's panel.
    DeskWidget {
        kind: reprisekit::controls::deskwidget::Kind,
    },
    /// A client surface, its origin in layout coordinates, and the window it belongs to.
    Surface {
        surface: WlSurface,
        origin: Point<f64, Logical>,
        window: Option<WindowId>,
    },
    Frame {
        window: WindowId,
        hit: FrameHit,
    },
    /// A taskbar, named by its tree (`Bar::tree`), and what on it.
    Taskbar {
        bar: TreeId,
        hit: TaskbarHit,
    },
    /// The open menu at `depth` of `State::menus`, and the row under the
    /// pointer (None on a separator or the border).
    Menu {
        depth: usize,
        row: Option<usize>,
    },
    /// Dialog `index` of `State::dialogs` and what the point lands on.
    Dialog {
        index: usize,
        button: Option<crate::dialog::DialogHit>,
    },
    Launcher {
        hit: reprisekit::controls::launcher::Hit,
    },
    /// The Glass Start menu and the spot the point lands on.
    StartPanel {
        spot: Option<reprisekit::startpanel::Spot>,
    },
    Osd,
    /// The Alt+Tab panel and the entry whose cell the point lands on.
    Switcher {
        cell: Option<usize>,
    },
    /// The window overview and the window or desktop cell the point lands on.
    Overview {
        spot: Option<reprisekit::overview::Spot>,
    },
    /// The tray's hidden icons flyout and the icon the point lands on.
    TrayFlyout {
        cell: Option<usize>,
    },
    TaskPreview {
        cell: Option<usize>,
    },
    /// The snap layout picker and the zone the point lands on.
    SnapPicker {
        zone: Option<reprisekit::controls::snappicker::Zone>,
    },
    /// The display switcher and the tile the point lands on.
    Projector {
        tile: Option<usize>,
    },
    /// The security page and the part the point lands on.
    Security {
        part: Option<reprisekit::security::Part>,
    },
    /// A notification balloon; `notifyview::press` finds its part.
    Notification,
    /// The notification history popup; see `notifycenter::press`.
    NotifyCenter,
    ClipView {
        hit: reprisekit::controls::cliphistory::Hit,
    },
    EmojiView {
        hit: reprisekit::controls::emojipicker::Hit,
    },
    Calendar {
        hit: reprisekit::controls::calendar::PopupHit,
    },
    Displays {
        hit: reprisekit::controls::displaypanel::Hit,
    },
    /// Mini view `id` and its part the point lands on.
    MiniView {
        id: u64,
        part: Option<reprisekit::controls::miniview::Part>,
    },
}

impl Hit {
    /// The client surface it lies on, with its origin.
    pub(crate) fn client(&self) -> Option<(WlSurface, Point<f64, Logical>)> {
        match self {
            Hit::Surface { surface, origin, .. } => Some((surface.clone(), *origin)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveStart {
    pub rect: Rect,
    pub maximized: bool,
    /// Where a restore from maximized goes (`Window.saved`).
    pub restore: Option<Rect>,
    /// Neither maximized nor fullscreen, and pressed below the top row of its output's usable
    /// area: a drag of it arms on reaching an outer top row (`snap::armed_target`).
    pub free: bool,
}

impl MoveStart {
    /// Where a restore puts back a window this drag dropped into a zone or maximized: its size from
    /// before a snap, else the rect a restore from maximized went to, else the rect the drag found.
    /// Never the rect at the release, which an edge drop can leave mostly off screen.
    pub fn restore_rect(&self, was_snapped: Option<Rect>) -> Rect {
        let maximized = self.restore.filter(|_| self.maximized);
        was_snapped.or(maximized).unwrap_or(self.rect)
    }
}

/// A pointer-driven interaction in progress: dragging a title bar or a resize edge, holding down a
/// caption button, or a press or drag on the taskbar, the desktop or a dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Interaction {
    #[default]
    Idle,
    Move {
        window: WindowId,
        dx: f64,
        dy: f64,
        /// Started from the window menu (no button held): the frame rect to put back on Escape. A
        /// button press or Enter commits instead of a release, and the arrow keys nudge the cursor.
        origin: Option<Rect>,
        /// What `Window.snapped` held when the drag started, so Escape on
        /// a keyboard move can put the snap back along with `origin`.
        was_snapped: Option<Rect>,
        /// The window as the drag found it: Escape on a pointer move puts it back (`cancel_move`).
        start: MoveStart,
        /// Cursor at the press. A snapped, maximized or fullscreen window stays as it is until the
        /// cursor is `desktop::DRAG_PX` away from this point, so a bare click on its title bar (or
        /// the first click of a double-click) changes nothing.
        press: (f64, f64),
        /// The drop the pointer is over (`snap::target_at`), made on release.
        snap: Option<crate::snap::Target>,
        /// The pointer has been outside every edge band or well inside
        /// another drop than `grabbed`, or a free window's drag reached the
        /// top edge's outer row (`snap::armed_target`); no drop until then.
        armed: bool,
        /// The edge band's drop at the press and its output's key
        /// (`State::band_drop`): the same drop on another output is another drop.
        grabbed: Option<(u64, crate::snap::Target)>,
        /// A title-bar press on a window that was neither maximized nor
        /// fullscreen started it: the snap bar may show.
        bar: bool,
        /// A title-bar press started it: a release with no drop keeps the
        /// title bar in the usable area.
        caption: bool,
    },
    Resize {
        window: WindowId,
        edges: Edges,
        start: Rect,
        cx: f64,
        cy: f64,
        /// Started from the window menu: the frame rect Escape puts back,
        /// as `Move::origin`. `edges` stays NONE until the first arrow key
        /// or pointer move picks a side, and `start` follows each new side.
        keyboard: Option<Rect>,
        /// Where the pointer went since the last size was sent (`State::settle_resize`).
        owed: Option<(f64, f64)>,
    },
    PressButton {
        window: WindowId,
        button: CaptionButton,
    },
    /// A caption tab held down (`tabview`): `member`'s tab on `window`'s
    /// caption. The release over its close box closes the tab; a drag past
    /// `desktop::DRAG_PX` from `press` moves it along or off the caption.
    TabPress {
        window: WindowId,
        member: WindowId,
        close: bool,
        press: (f64, f64),
    },
    /// A task button held down, by window or pin so a relayout does not hand the release another
    /// button.
    TaskPress {
        bar: TreeId,
        key: TaskKey<WindowId>,
        /// The pointer's layout position along the bar at the press (`TaskbarLayout::along_f`): a
        /// drag past `DRAG_PX` from it moves the button.
        along0: f64,
        /// How far past the button's start along the bar the press was, so
        /// the dragged button stays where it was grabbed.
        grab: i32,
        dragging: bool,
        /// The press opened the group's window list, so the release does nothing.
        listed: bool,
    },
    /// A Quick Launch button held down: it runs on the release over it,
    /// unless the pointer travelled far enough with the taskbar unlocked
    /// to become a drag, which moves it to another gap of the band.
    QuickPress {
        bar: TreeId,
        index: usize,
        p0: (f64, f64),
        /// Pointer minus the icon's top-left at the press, so the drag
        /// image keeps the icon where it was grabbed.
        grab: (i32, i32),
        dragging: bool,
    },
    /// A tray arrow held down (`trayreveal`): it opens or shuts its run on
    /// the release over it, and draws held while the pointer is on it.
    ArrowPress {
        bar: TreeId,
    },
    /// A tray icon held by the left button (`tray::drag`): the release activates it, unless the
    /// pointer went `desktop::DRAG_PX` from `p0` and so is `dragging` it along the row.
    TrayPress {
        bar: TreeId,
        p0: (f64, f64),
        dragging: bool,
    },
    /// A taskbar band's grip held down: the band follows the pointer, see
    /// `TaskbarLayout::drag_band`.
    Band {
        bar: TreeId,
        band: crate::taskbar::Band,
        dx: i32,
    },
    /// Empty space of an unlocked bar held down: past `desktop::DRAG_PX`
    /// from `p0` it drags the bar toward the edge whose triangle holds the
    /// pointer (`target`), and the release moves every bar there (`bardrag`).
    BarMove {
        bar: TreeId,
        p0: (f64, f64),
        target: Option<reprisekit::taskbar::Edge>,
    },
    /// An unlocked bar's inner edge held down: the bars take the width or rows the pointer gives
    /// them, `grab` px past its depth into the output, and the release keeps them (`bardrag`).
    BarSize {
        bar: TreeId,
        grab: i32,
        /// The pointer moved since the last frame ([`State::settle_resize`]).
        owed: bool,
    },
    /// A button held on desktop icons or a Start menu program (`dragview`): past `desktop::DRAG_PX`
    /// from the press at (`x0`, `y0`) the drag has `started`; a right press that stays put opens
    /// the icon's menu on the release.
    Drag {
        x0: f64,
        y0: f64,
        started: bool,
    },
    /// A Start menu row held by the left button (`State::start_drag`): it moves once the drag
    /// has `started`, past the drag distance from (`x0`, `y0`); a release before that picks it.
    StartRowDrag {
        x0: f64,
        y0: f64,
        started: bool,
    },
    /// A left press on empty desktop: the marquee (`desktopview`).
    Marquee,
    /// A desktop widget held by the left button (`deskwidgets`).
    WidgetDrag(crate::deskwidgets::Held),
    /// A left press on empty desktop with a fluid water style: the pointer stirs the fluid.
    Stir,
    /// The pointer drags a selection in an edit field (a dialog's, the
    /// desktop rename), or a form's thumb.
    FieldDrag {
        editor: crate::caret::Editor,
    },
    /// A dialog held by its caption; `dx`/`dy` are the grab offset from its origin.
    DialogMove {
        index: usize,
        dx: f64,
        dy: f64,
    },
    /// A dialog's push button held down: it draws pushed while the
    /// pointer is on it and acts on the release over it.
    DialogPress,
    /// A notification balloon's action button, or the history's check box
    /// or Clear All, held down: it acts on the release over it. The history's
    /// held scrollbar follows the pointer until the release.
    NotifyPress,
    /// A media button of the task preview held down: it draws pushed while the pointer is on it
    /// and presses the player on the release over it.
    PreviewPress,
    /// A slider on the displays panel held: it follows the pointer until the release.
    DisplaysSlide,
    /// The clipboard history's or the emoji picker's scrollbar thumb or arrow held: the thumb
    /// follows the pointer until the release.
    PanelBar,
    /// Mini view `id` held by its picture, `dx`/`dy` from its top-left: it follows the pointer
    /// once `moved` past `desktop::DRAG_PX` from `press`; a release that never moved is a click.
    MiniMove {
        id: u64,
        dx: f64,
        dy: f64,
        press: (f64, f64),
        moved: bool,
    },
    /// Mini view `id` held by its corner: its frame from `start` follows the pointer's travel
    /// from (`cx`, `cy`).
    MiniResize {
        id: u64,
        start: Rect,
        cx: f64,
        cy: f64,
        /// As [`Interaction::Resize`]'s.
        owed: Option<(f64, f64)>,
    },
}

impl Interaction {
    pub fn is_resize_of(self, w: WindowId) -> bool {
        matches!(self, Interaction::Resize { window, .. } if window == w)
    }

    /// The taskbar whose part is held or dragged.
    pub fn bar(self) -> Option<TreeId> {
        match self {
            Interaction::TaskPress { bar, .. }
            | Interaction::QuickPress { bar, .. }
            | Interaction::ArrowPress { bar }
            | Interaction::TrayPress { bar, .. }
            | Interaction::Band { bar, .. }
            | Interaction::BarMove { bar, .. }
            | Interaction::BarSize { bar, .. } => Some(bar),
            _ => None,
        }
    }

    /// Whether this moves, sizes or holds a caption button of `w`: the gestures a change to the
    /// window's frame (maximize, snap, a new desktop) cuts short.
    pub fn acts_on(self, w: WindowId) -> bool {
        match self {
            Interaction::Move { window, .. }
            | Interaction::PressButton { window, .. }
            | Interaction::Resize { window, .. } => window == w,
            Interaction::TabPress { window, member, .. } => window == w || member == w,
            Interaction::TaskPress { .. }
            | Interaction::QuickPress { .. }
            | Interaction::ArrowPress { .. }
            | Interaction::TrayPress { .. }
            | Interaction::Band { .. }
            | Interaction::BarMove { .. }
            | Interaction::BarSize { .. }
            | Interaction::Drag { .. }
            | Interaction::StartRowDrag { .. }
            | Interaction::Marquee
            | Interaction::WidgetDrag(_)
            | Interaction::Stir
            | Interaction::FieldDrag { .. }
            | Interaction::DialogMove { .. }
            | Interaction::DialogPress
            | Interaction::NotifyPress
            | Interaction::PreviewPress
            | Interaction::DisplaysSlide
            | Interaction::PanelBar
            | Interaction::MiniMove { .. }
            | Interaction::MiniResize { .. }
            | Interaction::Idle => false,
        }
    }

    /// Whether another button's press ends this gesture before it acts (`State::press`). A move or
    /// size from the window menu holds no button: a press commits it instead.
    pub fn ends_on_press(self) -> bool {
        self != Interaction::Idle && !self.is_keyboard()
    }

    /// The window of a move or size that owns the keyboard ([`Interaction::is_keyboard`]).
    pub fn keyboard_window(self) -> Option<WindowId> {
        match self {
            Interaction::Move { window, .. } | Interaction::Resize { window, .. } => {
                self.is_keyboard().then_some(window)
            }
            _ => None,
        }
    }

    /// Whether this move or size was started from the window menu and so
    /// owns the keyboard until it is committed or cancelled.
    pub fn is_keyboard(self) -> bool {
        matches!(
            self,
            Interaction::Move { origin: Some(_), .. }
                | Interaction::Resize { keyboard: Some(_), .. }
        )
    }
}

/// `pos` held inside `area` (the outputs' bounding box), the right and bottom edges excluded.
pub fn clamp_to(pos: Point<f64, Logical>, area: Rectangle<i32, Logical>) -> Point<f64, Logical> {
    let max_x = (f64::from(area.loc.x) + f64::from(area.size.w) - 1.0).max(f64::from(area.loc.x));
    let max_y = (f64::from(area.loc.y) + f64::from(area.size.h) - 1.0).max(f64::from(area.loc.y));
    (pos.x.clamp(f64::from(area.loc.x), max_x), pos.y.clamp(f64::from(area.loc.y), max_y)).into()
}

impl State {
    /// One event of the computer's own devices.
    pub fn process_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        self.with_source(InputSource::Physical, |s| s.process_event(event));
    }

    fn process_event<B: InputBackend>(&mut self, event: InputEvent<B>) {
        if !matches!(
            event,
            InputEvent::PointerMotion { .. } | InputEvent::PointerMotionAbsolute { .. }
        ) {
            self.settle_pointer();
            self.flush_motion();
        }
        if let InputEvent::Keyboard { event } = &event {
            let pressed = event.state() == KeyState::Pressed;
            crate::idle::key_activity(self, event.key_code(), pressed);
        } else if crate::idle::is_activity(&event) {
            crate::idle::notify_activity(self);
        }
        // Buttons spoil it in `handle_button`, which other sources reach too.
        if matches!(
            event,
            InputEvent::TouchDown { .. }
                | InputEvent::TouchUp { .. }
                | InputEvent::TabletToolTip { .. }
                | InputEvent::TabletToolButton { .. }
                | InputEvent::GestureSwipeBegin { .. }
                | InputEvent::GesturePinchBegin { .. }
                | InputEvent::GestureHoldBegin { .. }
        ) {
            self.key_input.ctrl_tap.spoil();
        }
        match event {
            InputEvent::Keyboard { event } => self.key::<B>(event),
            InputEvent::PointerMotion { event } if crate::console::physical(self) => {
                crate::console::pointer::by(self, event.delta());
            }
            InputEvent::PointerMotionAbsolute { event } if crate::console::physical(self) => {
                let area = self.absolute_area();
                let pos = event.position_transformed(area.size) + area.loc.to_f64();
                crate::console::pointer::to(self, pos);
            }
            InputEvent::PointerMotion { event } => {
                self.device_moved_by(event.delta(), event.delta_unaccel(), Event::time(&event));
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let area = self.output_area();
                let pos = event.position_transformed(area.size) + area.loc.to_f64();
                self.device_moved_to(pos, Event::device(&event).id(), Event::time(&event));
            }
            InputEvent::PointerButton { event } => {
                let time = Event::time(&event);
                self.handle_button(event.button_code(), event.state(), time);
                crate::access::touch(self);
            }
            // Before `capture_axis`: in lock mode no input capture hears the computer's wheel either.
            InputEvent::PointerAxis { .. } if crate::console::physical(self) => {}
            InputEvent::PointerAxis { event } => {
                let axes = [Axis::Horizontal, Axis::Vertical];
                self.device_scrolled(
                    Event::device(&event).id(),
                    event.source(),
                    axes.map(|a| event.amount(a)),
                    axes.map(|a| event.amount_v120(a)),
                    Event::time(&event),
                );
            }
            event @ (InputEvent::GestureSwipeBegin { .. }
            | InputEvent::GestureSwipeUpdate { .. }
            | InputEvent::GestureSwipeEnd { .. }
            | InputEvent::GesturePinchBegin { .. }
            | InputEvent::GesturePinchUpdate { .. }
            | InputEvent::GesturePinchEnd { .. }
            | InputEvent::GestureHoldBegin { .. }
            | InputEvent::GestureHoldEnd { .. }) => self.gesture(event),
            InputEvent::DeviceAdded { device } => self.device_added(&device),
            InputEvent::DeviceRemoved { device } => self.device_removed(&device),
            InputEvent::TouchDown { event } => self.touch_down::<B>(&event),
            InputEvent::TouchMotion { event } => self.touch_motion::<B>(&event),
            InputEvent::TouchUp { event } => self.touch_up::<B>(&event),
            InputEvent::TouchCancel { event } => self.touch_cancel::<B>(&event),
            InputEvent::TouchFrame { .. } => self.touch_frame(),
            InputEvent::TabletToolProximity { event } => self.tool_proximity::<B>(&event),
            InputEvent::TabletToolAxis { event } => self.tool_axis::<B>(&event),
            InputEvent::TabletToolTip { event } => self.tool_tip::<B>(&event),
            InputEvent::TabletToolButton { event } => self.tool_button::<B>(&event),
            InputEvent::SwitchToggle { event } => {
                use smithay::backend::input::SwitchToggleEvent;
                crate::power::switch_toggled(self, event.switch(), event.state())
            }
            _ => {}
        }
    }

    pub(crate) fn device_moved_by(
        &mut self,
        delta: Point<f64, Logical>,
        unaccel: Point<f64, Logical>,
        time: InputTime,
    ) {
        let step = self.zoom_motion(delta);
        if self.capture_motion(delta, step) {
            return;
        }
        self.pointer_moved(step, (step, unaccel), time);
    }

    /// As a relative move, so a locked or confined pointer holds for absolute devices (a VM's
    /// tablet) too. `device` tells the trails of two apart.
    pub(crate) fn device_moved_to(
        &mut self,
        pos: Point<f64, Logical>,
        device: String,
        time: InputTime,
    ) {
        if self.capture_absolute(clamp_to(pos, self.output_area())) {
            return;
        }
        let delta = self.zoom_absolute(pos) - self.pointer_location();
        let step = self.pointers.absolute.step(device, pos);
        self.pointer_moved(delta, (step, step), time);
    }

    /// `amount` and `v120` are (horizontal, vertical), before `scroll_speed`.
    pub(crate) fn device_scrolled(
        &mut self,
        device: String,
        source: AxisSource,
        amount: [Option<f64>; 2],
        v120: [Option<f64>; 2],
        time: InputTime,
    ) {
        // Before `capture_axis`, as a waking button is before `capture_button`.
        if crate::wake::swallows_wheel(self, Some(source)) {
            return;
        }
        let speed = crate::pointers::scroll_speed(&self.config, source);
        let mut frame = AxisFrame::new(time).source(source);
        for (i, axis) in [Axis::Horizontal, Axis::Vertical].into_iter().enumerate() {
            let v120 = v120[i].map(|v| v * speed);
            let amount =
                amount[i].map(|a| a * speed).unwrap_or_else(|| v120.unwrap_or(0.0) * 15.0 / 120.0);
            if amount != 0.0 {
                frame = frame.value(axis, amount);
                if let Some(v120) = v120 {
                    let rest = &mut self.pointers.v120[i];
                    frame = frame.v120(axis, crate::pointers::whole_120ths(rest, v120));
                }
            } else if source == AxisSource::Finger {
                frame = frame.stop(axis);
            }
        }
        if self.capture_axis(&frame) {
            return;
        }
        let turn = v120.map(Option::unwrap_or_default);
        if let Some(frame) = self.wheel_binds(Some(device), frame, turn) {
            self.handle_axis(frame);
        }
    }

    /// A frame whose `v120` is unscaled (a remote or emulated wheel): a mouse bind's
    /// (`wheel_binds`), else as [`State::handle_axis`]; nothing's when it woke the screen.
    pub fn handle_wheel(&mut self, frame: AxisFrame) {
        if crate::wake::swallows_wheel(self, frame.source) {
            return;
        }
        let (h, v) = frame.v120.unwrap_or_default();
        if let Some(frame) = self.wheel_binds(None, frame, [f64::from(h), f64::from(v)]) {
            self.handle_axis(frame);
        }
    }

    /// A wheel or scroll frame from the backend or EIS: the greeter's login screen, the shell's
    /// (`shell_axis`) unless locked, else the pointer's client's; lock mode's own scrolls nothing.
    pub fn handle_axis(&mut self, frame: AxisFrame) {
        if crate::console::physical(self) {
            return;
        }
        self.settle_pointer();
        self.look_under_pointer();
        self.key_input.ctrl_tap.spoil();
        if self.host == crate::compositor::Host::Greeter
            && self.dialogs.views.is_empty()
            && self.menus.is_empty()
        {
            crate::greeterview::wheel(self, &frame);
            return;
        }
        if !self.desktop_locked() && self.shell_axis(&frame) {
            return;
        }
        self.desktop_wheel = Default::default();
        self.panels.wheel = Default::default();
        let pointer = self.pointer();
        let turns = self.over_x11(self.pointer_location());
        let latched = if turns { self.press_latched() } else { Vec::new() };
        pointer.axis(self, frame);
        pointer.frame(self);
        self.tell_client_keys(&latched, KeyState::Released);
    }

    /// Whether the shell takes `frame`: a tray icon's, the notification history's
    /// (`tray_axis`), a dialog's, a scrolling menu's, the emoji picker's, the clipboard history's,
    /// the launcher's or the displays panel's when the pointer is over one, the pager's (and the
    /// desktop's with `wheel_on_desktop`).
    fn shell_axis(&mut self, frame: &AxisFrame) -> bool {
        // The wheel rolls the 3D switcher; the Alt+Tab panel and region
        // overlay own the pointer and ignore it.
        if self.switcher.stack.is_some() {
            self.flip_wheel(frame.v120.map_or(0, |v| v.1), frame.axis.1);
            return true;
        }
        if self.switcher.panel.is_some() || self.panels.takes_pointer() {
            return true;
        }
        if self.tray_axis(frame) {
            return true;
        }
        let hit = self.scene_hit(self.pointer_location());
        if matches!(hit, Hit::EmojiView { .. }) {
            let discrete = frame.v120.map_or(0, |v| v.1);
            self.emoji_wheel(discrete, frame.axis.1);
            return true;
        }
        if matches!(hit, Hit::ClipView { .. }) {
            self.clipview_wheel(frame.v120.map_or(0, |v| v.1), frame.axis.1);
            return true;
        }
        if let Hit::Menu { depth, .. } = hit
            && self.menu_wheel(depth, frame.v120.map_or(0, |v| v.1), frame.axis.1)
        {
            return true;
        }
        if matches!(hit, Hit::Launcher { .. }) {
            self.launcher_wheel(frame.v120.map_or(0, |v| v.1), frame.axis.1);
            return true;
        }
        if matches!(hit, Hit::Displays { .. }) {
            let pos = self.pointer_location();
            let discrete = frame.v120.map_or(0, |v| v.1);
            crate::displaysview::wheel(self, pos.x, pos.y, discrete, frame.axis.1);
            return true;
        }
        if let Hit::Dialog { index, button } = &hit
            && self.dialog_wheel(*index, *button, frame.v120.map_or(0, |v| v.1), frame.axis.1)
        {
            return true;
        }
        if matches!(hit, Hit::StartPanel { .. })
            && self.start_panel_wheel(frame.v120.map_or(0, |v| v.1), frame.axis.1)
        {
            return true;
        }
        if self.wheels_desktops(&hit) {
            self.desktop_wheel(frame.v120.map_or(0, |v| v.1), frame.axis.1);
            return true;
        }
        false
    }
}

mod button;
#[cfg(test)]
mod clicktests;
mod move_resize;
mod pointer;
#[cfg(test)]
mod resttests;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use button::caption_cancelled;
