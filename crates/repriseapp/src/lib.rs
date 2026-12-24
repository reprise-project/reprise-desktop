//! Wayland client host for reprisekit programs: an [`App`] draws into a [`Canvas`] and takes
//! [`Event`]s; `run` gives each window an xdg toplevel and a `wl_shm` buffer.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("repriseapp");

pub mod about;
mod access;
mod app;
pub mod asks;
mod caption;
mod changed;
mod clipboard;
pub mod cmdbar;
pub mod colordlg;
mod ctx;
pub mod ctxmenu;
pub mod decode;
mod deliver;
pub mod detailslist;
pub mod dnd;
mod drag;
mod draw;
mod editmenu;
mod event;
pub mod fielddrop;
mod filebox;
pub mod filedlg;
mod flyout;
mod focusreport;
pub mod fontdlg;
pub mod formscroll;
mod framecheck;
mod grip;
mod hands;
mod hangup;
pub mod headermenu;
pub mod heads;
mod heap;
pub mod iconjobs;
mod input;
pub mod jobbox;
pub mod keyboard;
pub mod keys;
mod layer;
pub mod listicons;
pub mod listjob;
mod look;
mod menupopup;
pub mod menutools;
mod motion;
pub mod navrow;
pub mod oneshot;
mod ontop;
mod opaque;
pub mod opendrop;
pub mod openwith;
mod outputmgmt;
mod outputtrial;
mod pastewait;
pub mod pathjob;
pub mod picture;
mod pool;
mod primary;
pub mod print;
pub mod recent;
mod reopen;
mod reply;
pub mod resizeform;
mod runloop;
pub mod saveas;
pub mod scan;
mod shmpool;
mod sizing;
pub mod sound;
pub mod stamp;
mod tabgroup;
mod textinput;
pub mod thumbs;
pub mod tip;
mod toolwin;
pub mod unlock;
mod windows;
mod wire;

use drag::{Asked, Incoming, Outgoing};
use look::Look;
use reprisekit::cues::Cues;
use reprisekit::raster::Canvas;
use reprisekit::textedit::TextSpot;
use smithay_client_toolkit::reexports::protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1, ext_background_effect_surface_v1,
};
use smithay_client_toolkit::reexports::protocols::wp::{
    fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
    idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1, zwp_idle_inhibitor_v1},
    keyboard_shortcuts_inhibit::zv1::client::{
        zwp_keyboard_shortcuts_inhibit_manager_v1, zwp_keyboard_shortcuts_inhibitor_v1,
    },
    text_input::zv3::client::zwp_text_input_manager_v3,
    viewporter::client::{wp_viewport, wp_viewporter},
};
use smithay_client_toolkit::reexports::protocols::xdg::{
    dialog::v1::client::{xdg_dialog_v1, xdg_wm_dialog_v1},
    foreign::{
        zv1::client::zxdg_importer_v1,
        zv2::client::{zxdg_exported_v2, zxdg_exporter_v2, zxdg_importer_v2},
    },
    system_bell::v1::client::xdg_system_bell_v1,
    toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1,
    toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1,
};
use smithay_client_toolkit::{
    activation::ActivationState,
    compositor::CompositorState,
    data_device_manager::{
        DataDeviceManagerState, data_device::DataDevice, data_offer::SelectionOffer,
        data_source::CopyPasteSource,
    },
    output::OutputState,
    reexports::calloop::{LoopHandle, RegistrationToken, channel::Sender},
    registry::RegistryState,
    seat::{SeatState, keyboard::Modifiers},
    shell::{
        WaylandSurface,
        wlr_layer::{LayerShell, LayerSurface},
        xdg::{XdgShell, window::Window},
    },
    shm::{
        Shm,
        slot::{Buffer, SlotPool},
    },
};
use std::sync::Arc;
use tabgroup::reprise_tabs_v1;
use wayland_client::{
    QueueHandle,
    protocol::{wl_keyboard, wl_pointer, wl_seat, wl_surface},
};
use windows::Foreign;

pub use access::{Reader, ReaderForm};
pub use app::{
    App, Caption, Child, Extended, Flyout, MAIN, Start, WinId, cover, reader_cancel_pointer,
    reader_forms, reader_popup, window_id,
};
pub use clipboard::{
    CutId, CutMoved, clipboard_files_offered_here, clipboard_has_files, clipboard_has_image,
    clipboard_has_text, fake_clipboard_files, fake_clipboard_files_offered_here,
    fake_clipboard_image, fake_clipboard_text,
};
pub use ctx::{Ctx, ERROR_ICON, INFO_ICON, Poster, QUESTION_ICON, WARNING_ICON, Waker};
pub use deliver::{TICK_MS, fake_focus_cues, focus_cues};
pub use dnd::{Accept, Actions, DragAction, DragOut, DropKind, Dropped, Offered, Staged, Uri};
pub use event::{
    BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, DropId, Event, FinePoint, KeyInput, Mods, PointerInput,
};
pub use fielddrop::{DropForm, FileDrop};
pub use flyout::FlyoutPoint;
#[doc(hidden)]
pub use framecheck::{Frame, FrameCheck, check_blink_for_tests};
pub use hangup::{compositor_pid, rescue_wait};
pub use heap::resident;

/// How long a hidden close waits for writes still out before the program quits without them.
pub const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
pub use input::caps_lock;
pub use look::{
    caption_fit, dark_theme, dialog_max_h, dialog_max_w, light_theme, session_dark,
    set_dialog_room, set_session_dark, start_forms, start_px, start_text, start_text_size,
    start_theme,
};
#[doc(hidden)]
pub use pastewait::{Held, PASTE_HOLD, PasteId, PasteWait};
pub use reply::{Reply, spawn_handed, spawn_in, spawn_opening, start_by_reprise, start_handed};
pub use reprisefs::dropdata::{GNOME_FILES, URI_LIST};
pub use reprisefs::fileclip::FileClip;
pub use reprisekit;
pub use runloop::{RunError, applet_main, run};
pub use sizing::MIN_SIZE;
pub use windows::tab_groups;

/// A toplevel draws as active while the compositor has it activated and the keyboard has not
/// left it since: Reprise's switcher or a menu took the keys.
#[derive(Clone, Copy, Debug)]
struct Activation {
    activated: bool,
    keys_away: bool,
}

impl Activation {
    /// A new toplevel counts as active until a configure after its first buffer says otherwise:
    /// focus is decided after that buffer.
    const NEW: Self = Self {
        activated: true,
        keys_away: false,
    };

    fn configured(&mut self, activated: bool) {
        if activated != self.activated {
            *self = Self {
                activated,
                keys_away: false,
            };
        }
    }

    /// The keyboard left; true when that turns it inactive.
    fn left(&mut self) -> bool {
        let shown = self.shows();
        self.keys_away |= self.activated;
        shown
    }

    /// The keyboard came back; true when that turns it active again.
    fn entered(&mut self) -> bool {
        std::mem::take(&mut self.keys_away)
    }

    fn shows(&self) -> bool {
        self.activated && !self.keys_away
    }
}

///
/// Field order is drop order: the surface (`window`) goes before the
/// `wl_buffer`s it still has attached, and `pool` after both. The layer,
/// viewport and fractional-scale objects are destroyed before any field.
struct Slot {
    id: WinId,
    window: Shell,
    scaling: Scaling,
    /// Drawn into in turn: the compositor keeps the attached one until the next commit.
    buffers: [Option<Buffer>; 2],
    attached: usize,
    /// What each of `buffers` lags `canvas` by; a buffer made anew copies whole.
    stale: [draw::Stale; 2],
    canvas: Canvas,
    /// One pool per slot, sized for one buffer (grown for the second) and
    /// replaced on resize: a shared pool doubles on every busy-buffer miss
    /// during a resize until `wl_shm_pool.resize` overflows.
    pool: Option<SlotPool>,
    title: String,
    size: (i32, i32),
    flyout: Option<FlyoutPoint>,
    maximized: bool,
    asked: (Option<i32>, Option<i32>),
    own: bool,
    /// The size the program last sized the window away from ([`sizing::Fit::left`]).
    left: Option<(i32, i32)>,
    /// The size the user or the compositor gave the window, and the text size it was given at,
    /// while its minimum or another text size holds it at another ([`sizing::Fit::refitted`]).
    given: Option<((i32, i32), u32)>,
    /// The text size it is laid out at ([`sizing::Fit::text`]).
    text: u32,
    /// The largest client size the compositor suggests (xdg-toplevel `configure_bounds`): its
    /// work area less the frame. The window, its own sizes and its minimum stay inside it.
    bounds: Option<(i32, i32)>,
    /// The size the program last asked for a child window ([`Child::size`]).
    wanted: (i32, i32),
    /// The client size a property sheet in the child asked for ([`keys::sheet_input`]), standing
    /// in for its [`Child::size`] until that changes.
    sheet: Option<(i32, i32)>,
    /// The size the program last gave the window: its opening size, a `Reply::size` or a refit.
    picked: (i32, i32),
    /// Which sides are `picked` held inside the bounds ([`sizing::Fit::held`]).
    held: (bool, bool),
    /// The last configure set a state that sizes the window ([`sizing::Fit::stated`]).
    stated: bool,
    /// The min and max size last told the compositor (`declare_limits`).
    declared: Option<windows::Limits>,
    /// Whether the toplevel draws as active; a flyout goes by the keyboard.
    activation: Activation,
    /// The compositor marked the toplevel suspended: nothing of it is shown.
    suspended: bool,
    fullscreen: bool,
    configured: bool,
    /// The whole window has to draw again; `changed` holds the parts that do otherwise.
    dirty: bool,
    changed: changed::SlotChanged,
    /// The outputs the surface is on; its text takes their subpixel order when they agree.
    outputs: Vec<wayland_client::protocol::wl_output::WlOutput>,
    /// The last buffer is not shown yet; `draw` waits for its frame
    /// callback so a lagging compositor cannot queue a pool per configure
    /// (EMFILE).
    frame_pending: bool,
    motion: motion::SlotMotion,
    mapped: bool,
    modal: bool,
    /// A child of one size ([`Child::fixed`]), such as a message box.
    fixed: bool,
    /// The child's xdg-dialog object, made the first time it is modal.
    dialog: Option<xdg_dialog_v1::XdgDialogV1>,
    caption: Caption,
    access: access::SlotAccess,
    /// The window's blur region object and the rects it last set.
    glass: Option<ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1>,
    blur: Vec<reprisekit::raster::Rect>,
    opaque: opaque::Opaque,
    /// The window's [`Extended::layer`], made the first time it shows one.
    layer: Option<layer::Layer>,
    /// The window's size when its layer's show failed: it draws without one until its scale or
    /// size changes, so the program draws the rect into its canvas and its layout settles.
    layer_failed: Option<(i32, i32)>,
    /// The window's keyboard cues; `keys` is drawn as `Theme::access_keys`.
    cues: Cues,
    /// The window the host set as the toplevel's xdg parent: none for the main window, or while
    /// its [`Extended::parent`] has no window.
    parent: Option<WinId>,
    /// The focused field the last frame drew.
    spot: Option<TextSpot>,
    blink: motion::SlotBlink,
    /// Where the runtime drew a form's label tip on the last frame, for the frame it goes away.
    tip: Option<reprisekit::raster::Rect>,
    /// What else the last frame told, for one that draws less than the window.
    sides: motion::Sides,
    /// A form in the window waits to show a label tip, which counts caret blinks.
    tip_waits: bool,
    /// The tip a list view's cut cell offered on the last frame, which counts caret blinks too.
    offered: Option<reprisekit::controls::form::OfferedTip>,
    /// The [`Extended::reopen`] argument last sent for it.
    reopen: Option<String>,
    /// The [`Extended::bare_caption`] last asked for it.
    bare: bool,
    /// The [`Extended::window_icon`] last sent for it.
    icon: Option<&'static str>,
}

impl Slot {
    /// Whether the window takes caret blinks while `focus` holds the keyboard
    /// ([`deliver::takes_blinks`]).
    fn blinks(&self, focus: Option<WinId>) -> bool {
        let offer = self.offered.as_ref().is_some_and(|o| o.waiting());
        let caret = self.spot.is_some() || self.blink.caret().is_some();
        deliver::takes_blinks(self.id, caret, self.tip_waits || offer, focus)
    }

    fn fit(&self) -> sizing::Fit {
        sizing::Fit {
            size: self.size,
            picked: self.picked,
            bounds: self.bounds,
            asked: self.asked,
            own: self.own,
            left: self.left,
            given: self.given,
            held: self.held,
            stated: self.stated,
            text: self.text,
        }
    }

    fn set_fit(&mut self, fit: sizing::Fit) {
        self.size = fit.size;
        self.picked = fit.picked;
        self.bounds = fit.bounds;
        self.asked = fit.asked;
        self.own = fit.own;
        self.left = fit.left;
        self.given = fit.given;
        self.text = fit.text;
        self.held = fit.held;
        self.stated = fit.stated;
    }

    /// Whether something waits for the window's next frame.
    fn owes_frame(&self) -> bool {
        self.dirty || !self.changed.is_empty()
    }

    fn last_drawn(&self) -> motion::Drawn {
        motion::Drawn {
            spot: self.spot.clone(),
            tip: self.tip,
            caret: self.blink.caret(),
            sides: self.sides.clone(),
        }
    }

    /// Takes what the window's next frame has to show; none while it owes no frame or cannot
    /// draw one yet.
    fn take_due(&mut self) -> Option<changed::Due> {
        (self.configured && self.owes_frame()).then(|| self.changed.due(&mut self.dirty))
    }

    /// The look or its fonts changed: the window and its layer draw anew.
    fn relooked(&mut self) {
        self.dirty = true;
        if let Some(layer) = &mut self.layer {
            layer.forget();
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.layer = None;
        if let Some(v) = self.scaling.viewport.take() {
            v.destroy();
        }
        if let Some(f) = self.scaling.fraction.take() {
            f.destroy();
        }
        if let Some(g) = self.glass.take() {
            g.destroy();
        }
        if let Some(d) = self.dialog.take() {
            d.destroy();
        }
    }
}

struct Scaling {
    /// The last `wp_fractional_scale_v1.preferred_scale`, in 120ths.
    fraction_120: Option<u32>,
    /// The outputs' largest scale until a `preferred_buffer_scale` arrives.
    buffer_scale: i32,
    drawn: i32,
    /// With a viewport the buffer is drawn at the draw scale and shown at
    /// the logical size; without one `wl_surface.set_buffer_scale` says it.
    viewport: Option<wp_viewport::WpViewport>,
    fraction: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    /// The host has `wl_subcompositor`, so it can show a [`layer::Layer`].
    layers: bool,
}

impl Scaling {
    /// The scale a [`layer::Layer`] draws at: the compositor's preferred scale while it is not
    /// whole and the host can show one.
    fn layer_scale(&self) -> Option<f64> {
        let n = self.fraction_120.filter(|n| n % 120 != 0)?;
        (self.layers && self.viewport.is_some()).then_some(f64::from(n) / 120.0)
    }
}

enum Shell {
    Toplevel(Window),
    Layer(LayerSurface),
}

impl Shell {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Shell::Toplevel(w) => w.wl_surface(),
            Shell::Layer(l) => l.wl_surface(),
        }
    }

    fn commit(&self) {
        self.wl_surface().commit();
    }

    fn toplevel(&self) -> Option<&Window> {
        match self {
            Shell::Toplevel(w) => Some(w),
            Shell::Layer(_) => None,
        }
    }
}

struct Host {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    data_device_manager: Option<DataDeviceManagerState>,
    data_device: Option<DataDevice>,
    copy_source: Option<CopyPasteSource>,
    primary: primary::Primary,
    copy_text: Arc<[u8]>,
    /// The copied files, as each type they are offered as.
    copy_clip: Option<Vec<(&'static str, Vec<u8>)>>,
    /// The clipboard offers the latest cut pastes read ([`Reply::cut_moved`]).
    cut_reads: clipboard::CutReads<SelectionOffer>,
    drag_out: Option<Outgoing>,
    drag_in: Option<Incoming>,
    /// A drag over a window's `Extended::drop_form`.
    field_drag: Option<(WinId, fielddrop::Hover)>,
    /// Drops on a drop form waiting for their data, by where each landed.
    field_landed: std::collections::HashMap<DropId, fielddrop::Landing>,
    edit_menu: editmenu::EditMenu,
    /// The edit menu's popups while it is open.
    menu_popups: Option<menupopup::MenuPopups>,
    /// When the open menu's hovered row opens or closes a submenu, and the timer that wakes for it.
    menu_hover: Option<(std::time::Instant, RegistrationToken)>,
    asked_drop: Option<Asked>,
    /// The id the next drop lands as.
    next_drop: u64,
    /// The file dialog's box ([`filebox`]) and the window of the dialog it is over.
    file_box: Option<(WinId, Child)>,
    ticking: Vec<WinId>,
    /// Where a document portal call's thread sends what to do with its
    /// answer (`reprisebus::filetransfer`).
    portal_done: Sender<OnLoop>,
    /// Sandboxed drop checks running off the loop (`Host::off_loop`).
    drop_checks: usize,
    /// The last pointer press's serial, which a drag must name.
    press_serial: u32,
    /// The pointer buttons pressed on this program's surfaces and not yet released.
    buttons_held: u32,
    /// The last key or pointer press's serial, which a menu's grab names.
    input_serial: u32,
    /// The surface the keyboard is on and the window it counts for: a window's menu popups
    /// count for the window.
    kb_on: Option<(wl_surface::WlSurface, WinId)>,
    /// The keyboard left a surface of a window whose menu is open: `settle_keyboard` decides
    /// after the turn whether it went to the menu or away.
    kb_settle: bool,
    /// The last input was a key, not a pointer press, counting a start from the keyboard: a window
    /// opened now underlines its access keys.
    key_last: bool,
    /// The activation token this process was started with, presented once for the first toplevel
    /// before it maps (the main window, or another while that one stays hidden), so a launch opens in front.
    start_token: Option<String>,
    /// The tokens `Reply::handoffs` asked for, given as `Event::Handoff` ([`Host::hand`]).
    hands: hands::Hands,
    down_syms: input::DownSyms,
    withheld: input::Withheld,
    /// The time the last pointer press carried, real or a reader's
    /// (`access_msg`): a reader's click is stamped a second past the
    /// double-click time after it, so two never make a double click.
    press_time: u32,
    compositor: CompositorState,
    xdg_shell: XdgShell,
    layer_shell: Option<LayerShell>,
    activation: Option<ActivationState>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    subcompositor: Option<smithay_client_toolkit::subcompositor::SubcompositorState>,
    fractional: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    text_input_manager: Option<zwp_text_input_manager_v3::ZwpTextInputManagerV3>,
    text_input: Option<textinput::TextInput>,
    importer_v2: Option<zxdg_importer_v2::ZxdgImporterV2>,
    importer_v1: Option<zxdg_importer_v1::ZxdgImporterV1>,
    exporter_v2: Option<zxdg_exporter_v2::ZxdgExporterV2>,
    /// The main window exported for a child process to open over ([`Ctx::export_main`]);
    /// dropped with its handle when `sync_main` hides the window.
    main_export: Option<zxdg_exported_v2::ZxdgExportedV2>,
    tag_manager: Option<xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1>,
    icon_manager: Option<xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1>,
    system_bell: Option<xdg_system_bell_v1::XdgSystemBellV1>,
    effects: Option<ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1>,
    tab_groups: Option<reprise_tabs_v1::RepriseTabsV1>,
    on_top_manager: Option<ontop::reprise_on_top_v1::RepriseOnTopV1>,
    reopen_manager: Option<reopen::reprise_reopen_v1::RepriseReopenV1>,
    caption_manager: Option<caption::reprise_caption_v1::RepriseCaptionV1>,
    focus_reports: Option<focusreport::proto::reprise_focus_v1::RepriseFocusV1>,
    /// The compositor asks each window for its focused control (`focusreport`).
    focus_follow: bool,
    /// Whether the compositor keeps the main window on top, as last asked or heard.
    on_top: bool,
    outputs: Option<outputmgmt::Outputs>,
    inhibit_manager:
        Option<zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1>,
    /// The seat the keyboard came from, which an inhibitor and a resize
    /// from a size grip name.
    seat: Option<wl_seat::WlSeat>,
    /// The shortcuts inhibitor `Extended::shortcuts_inhibited` asked for, and
    /// the window it is on.
    inhibitor: Option<(
        WinId,
        zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
    )>,
    idle_manager: Option<zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1>,
    /// The main window's idle inhibitor, held while `Extended::keeps_awake` says so and dropped
    /// with the window (`sync_main`).
    awake: Option<zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1>,
    wm_dialog: Option<xdg_wm_dialog_v1::XdgWmDialogV1>,
    /// The main window's foreign parent, alive as long as the window:
    /// set by `make_main`, dropped when `sync_main` hides it.
    foreign: Option<Foreign>,
    output_scale: i32,
    /// `MAIN` is first whenever it exists; a hidden main window has no slot.
    slots: Vec<Slot>,
    focus: Option<WinId>,
    /// The window the keyboard was last on, kept after it leaves.
    focus_last: Option<WinId>,
    /// The serial of the keyboard enter that gave `focus` the keyboard.
    focus_serial: u32,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    xkb: keyboard::Xkb,
    /// The seat has a keyboard `bind_keyboard` has not bound yet.
    keyboard_due: bool,
    pointer: Option<wl_pointer::WlPointer>,
    shape: grip::PointerShape,
    mods: Modifiers,
    pointer_pos: (i32, i32),
    /// The live wl_pointer event's own-surface position, for the [`Extended::pointer_at`] that
    /// precedes its delivery; a menu's, a screen reader's or a replayed event finds it gone.
    fine_pointer: Option<(f64, f64)>,
    /// The scroll carry for columns and rows, dropped when the pointer leaves a surface.
    wheel: [reprisekit::pointer::WheelCarry; 2],
    pointer_in: Option<WinId>,
    loop_handle: LoopHandle<'static, Host>,
    qh: QueueHandle<Host>,
    app: Box<dyn App>,
    ctx: Ctx,
    exit: bool,
    last_serial: u32,
    a11y: Sender<access::Msg>,
    /// The accessibility bus answered: windows get adapters from then on.
    a11y_bus: bool,
    key_echo: Option<reprisebus::a11y::KeyEcho>,
    look: Look,
    /// [`reprisekit::text::fonts_landed`] when the last landing was taken; [`look::LANDED_AT_START`]
    /// until the first.
    fonts_landed: u64,
    unclaimed_fonts: reprisekit::text::UnclaimedFonts,
    /// Ends the thread watching the icon theme's directories when replaced.
    icon_watch: Option<reprisefs::dirchange::Stop>,
    /// A program that starts in the tray warms and watches the icon theme once a window shows.
    icons_deferred: bool,
    icon_jobs: iconjobs::IconJobs,
    /// The caret blink timer is in the loop; it leaves while no window blinks ([`Host::arm_blink`]).
    blink_armed: bool,
    motion: motion::HostMotion,
    shm_trouble: draw::ShmTrouble,
    /// A timer will retry the frames that found no shm buffer.
    shm_retry: bool,
    trims: heap::Trims,
    /// The pastes out and the input waiting on them.
    paste_wait: pastewait::PasteWait,
}

impl Host {
    fn slot_of(&self, surface: &wl_surface::WlSurface) -> Option<WinId> {
        self.slots
            .iter()
            .find(|s| s.window.wl_surface() == surface)
            .map(|s| s.id)
    }

    fn slot_mut(&mut self, id: WinId) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|s| s.id == id)
    }

    fn slot_of_id(&self, win: WinId) -> bool {
        self.slots.iter().any(|s| s.id == win)
    }

    fn mark_dirty(&mut self, id: WinId) {
        if let Some(s) = self.slot_mut(id) {
            s.dirty = true;
        }
    }
}

type OnLoop = Box<dyn FnOnce(&mut Host) + Send>;

#[cfg(test)]
mod tests;
