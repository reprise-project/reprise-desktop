//! The compositor's one `State`: the Wayland display and its protocol
//! globals, the seat, the windows and the backend. Every protocol handler
//! is a trait impl on `State` (`handlers`), and every event source on the
//! loop gets `&mut State`, so nothing holds a pointer into it.

use std::{
    cell::RefCell,
    ffi::OsString,
    os::{fd::AsFd, unix::net::UnixStream},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use smithay::{
    backend::renderer::gles::GlesRenderer,
    desktop::PopupManager,
    input::{Seat, SeatState, keyboard::XkbConfig, pointer::CursorImageStatus},
    reexports::{
        calloop::{
            Interest, LoopHandle, LoopSignal, Mode, PostAction,
            generic::Generic,
            ping::{Ping, make_ping},
        },
        wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration_manager::Mode as KdeDefaultMode,
        wayland_server::{
            Display, DisplayHandle, ListeningSocket,
            backend::{ClientData, ClientId, DisconnectReason},
        },
    },
    utils::{Clock, Logical, Monotonic, Point, Rectangle},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        image_capture_source::{ImageCaptureSourceState, OutputCaptureSourceState},
        image_copy_capture::ImageCopyCaptureState,
        output::OutputManagerState,
        presentation::PresentationState,
        selection::{data_device::DataDeviceState, ext_data_control, wlr_data_control},
        shell::kde::decoration::KdeDecorationState,
        shell::xdg::{XdgShellState, decoration::XdgDecorationState, dialog::XdgDialogState},
        shm::ShmState,
        xdg_toplevel_tag::XdgToplevelTagManager,
        xwayland_keyboard_grab::XWaylandKeyboardGrabState,
    },
};

use reprisekit::{
    frame::FrameHit,
    icontheme::{IconCache, IconTheme},
    pointer::DoubleClick,
    text::TextRenderer,
};
use reprisescene::TreeId;

use crate::{
    backend::Backend,
    capture::Captures,
    config::Config,
    cursor::Cursors,
    desktopview::DesktopView,
    glass::GlassCtx,
    input::Interaction,
    menuview::{Menu, MenuPending},
    quicklaunch::QuickItem,
    spawn::SessionEnv,
    taskbarview::Bar,
    wallpaperview::Wallpaper,
    window::{Window, WindowId},
};

pub type DeskScene = reprisescene::Scene<GlesRenderer, SceneOwner>;

/// What a tree in the scene belongs to: the tag a hit test walks up to
/// (`Scene::find_data`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneOwner {
    Window(WindowId),
    /// A taskbar, named by its own tree (`Bar::tree`); its orb tree in
    /// `layers.start_orb` carries the same tag.
    Taskbar(TreeId),
    Menu(usize),
    Desktop,
    /// A desktop widget (`deskwidgets`).
    DeskWidget(reprisekit::controls::deskwidget::Kind),
    Layer,
    Dialog(usize),
    Launcher,
    StartPanel,
    Osd,
    Switcher,
    Overview,
    /// The tray's hidden icons flyout; hits resolve to its cells.
    TrayFlyout,
    /// The task button's preview panel; hits resolve to its cells.
    TaskPreview,
    /// The snap layout picker (`snappickerview`); hits resolve to its
    /// zones.
    SnapPicker,
    /// The display switcher (`projectorview`); hits resolve to its tiles.
    Projector,
    /// A cover of the security page (`securityview`); hits resolve to its parts.
    Security,
    Notification,
    NotifyCenter,
    ClipView,
    EmojiView,
    Calendar,
    /// The displays cell's panel (`displaysview`); hits resolve to its parts.
    Displays,
    /// A debug overlay panel (`debugview`); it takes no pointer input.
    Debug,
    /// The keyboard shortcut sheet (`keysheetview`); it takes no pointer input.
    KeySheet,
    /// A mini view (`miniview`) by its id; hits resolve to its parts.
    MiniView(u64),
}

/// The scene's layer trees, bottom to top: the background (wallpaper),
/// layer-shell's bottom layer, the windows, the windows kept on top, X11
/// menus and tooltips, the mini views, the consent prompts, layer-shell's top layer, the taskbar, a fullscreen window, the desktop
/// switch animation, the menu tree, Start's orb over its menu, the
/// layer-shell overlay tree, and finally the lock screen, above everything
/// else. The overlay tree is left out of the glass backdrop: what lies on
/// top of every glass (drag images, a client's dim) must not blur into it.
pub struct Layers {
    pub background: TreeId,
    pub bottom: TreeId,
    pub windows: TreeId,
    /// Windows kept above the others: those set Always on Top and the
    /// windows they own. `State::restack` moves trees between this and
    /// `windows`.
    pub on_top: TreeId,
    /// X11 override-redirect windows (menus, tooltips, drop-down lists), over
    /// every window so a modal dialog lifted into `on_top` never covers its own.
    pub popups: TreeId,
    /// Mini views (`miniview`), above every window.
    pub minis: TreeId,
    /// Consent prompts (`Window::consent`), above every on-top window and mini view, and while a
    /// prompt waits ([`crate::promptqueue`]) the password boxes and choosers too.
    pub prompts: TreeId,
    pub top: TreeId,
    pub taskbar: TreeId,
    /// The fullscreen windows that keep their screen, over its taskbar, with what they own;
    /// `State::restack` moves trees in and out of it.
    pub fullscreen: TreeId,
    pub switching: TreeId,
    /// Notification balloons: over the taskbar and a full-screen window, under the menus the user
    /// opens.
    pub balloons: TreeId,
    /// Compositor overlays that must sit above the taskbar: the Start menu
    /// stack and the Alt+Tab switcher.
    pub menu: TreeId,
    pub start_orb: TreeId,
    pub overlay: TreeId,
    /// The lock screen, above everything including layer-shell overlays.
    pub lock: TreeId,
    pub saver: TreeId,
}

impl Layers {
    pub(crate) fn new(scene: &mut DeskScene) -> Layers {
        let root = scene.root();
        let mut t = || scene.tree_create(root);
        let layers = Layers {
            background: t(),
            bottom: t(),
            windows: t(),
            on_top: t(),
            popups: t(),
            minis: t(),
            prompts: t(),
            top: t(),
            taskbar: t(),
            fullscreen: t(),
            switching: t(),
            balloons: t(),
            menu: t(),
            start_orb: t(),
            overlay: t(),
            lock: t(),
            saver: t(),
        };
        crate::glass::leave_out(scene, layers.overlay);
        layers
    }
}

pub struct State {
    pub config: Config,
    /// Where `config` was read from, and read again from on a change
    /// (`configwatch`).
    pub config_path: PathBuf,
    pub dh: DisplayHandle,
    pub handle: LoopHandle<'static, State>,
    /// Clients `drop_client` disconnected, and the ping that has their objects freed.
    dropped_clients: Vec<ClientId>,
    drop_kick: Ping,
    /// Live clients by process or sandboxed app, for the cap the listening sockets keep.
    pub census: crate::accept::Census,
    pub(crate) sync_sources: crate::surfaceproto::SyncSources,
    /// Idles `insert_idle_woken` queued that have not run, and the ping `turn_end` wakes the next
    /// poll with while any is owed.
    idles_owed: u32,
    idle_wake: Ping,
    /// Stops the event loop: a `spawn::TERM_SIGNALS` signal.
    /// The session's end (the `exit` bind, Log Off) stops it too.
    pub signal: LoopSignal,
    pub clock: Clock<Monotonic>,
    pub env: SessionEnv,
    /// The GTK theme and Qt palette written for `[toolkits] ... =
    /// "reprise"` this session.
    pub toolkits: crate::toolkits::Generated,

    pub compositor_state: CompositorState,
    pub shm_state: ShmState,
    pub xdg_shell_state: XdgShellState,
    /// KDE server-decoration, defaulting to server-side (`handlers`).
    pub kde_decoration_state: KdeDecorationState,
    pub data_device_state: DataDeviceState,
    /// Clipboard managers and wl-clipboard read and set the selection
    /// through these without a focused surface.
    pub ext_data_control_state: ext_data_control::DataControlState,
    pub wlr_data_control_state: wlr_data_control::DataControlState,
    /// The primary selection and the compositor's own clipboard
    /// (`clipboard`).
    pub clip: crate::clipboard::Clip,
    /// The drag the seat carries, and what outlives it (`dnd`).
    pub dnd: crate::dnd::Dnd,
    /// The desktop's icon drags and the drops' file work (`dragview`).
    pub drags: crate::dragview::Drags,
    pub filejobs: crate::filejobs::FileJobs,
    /// The windows client drags carry (`toplevelsdrag`).
    pub toplevel_drags: crate::toplevelsdrag::ToplevelDrags,
    pub seat_state: SeatState<State>,
    pub seat: Seat<State>,
    pub output_capture_source_state: OutputCaptureSourceState,
    pub image_copy_capture_state: ImageCopyCaptureState,
    /// Viewporter, fractional scale, explicit sync and the other
    /// per-surface protocols (`surfaceproto`).
    pub surface_protos: crate::surfaceproto::SurfaceProtos,
    pub foreign: crate::xdgforeign::Foreign,
    pub toplevels: crate::toplevels::Toplevels,
    pub activation: smithay::wayland::xdg_activation::XdgActivationState,
    pub raises: crate::activation::Raises,
    pub keyboard_turn: crate::activation::KeyboardTurn,
    pub turns: crate::activation::Turns,
    pub last_press: crate::activation::LastPress,
    pub outputs_mgmt: crate::outputmgmt::OutputMgmt,
    pub output_places: crate::output::Places,
    pub saved_layouts: crate::outputlayouts::SavedLayouts,
    /// Globals no handler reads back, kept for as long as the display.
    #[allow(dead_code)]
    pub globals: Globals,

    /// Everything on screen, in layout coordinates, and the outputs that
    /// show it.
    pub scene: DeskScene,
    pub layers: Layers,
    pub windows: Vec<Window>,
    /// The outputs as the last placing pass left them, against which the next one reads where
    /// windows were (`State::place_all`).
    pub laid: Vec<crate::window::Laid>,
    /// The `[accessibility] text_size` of the last placing pass.
    pub laid_text: u32,
    /// A placing pass runs: moves leave their configures for its end (`State::refit_maximized`).
    pub placing: bool,
    pub focused: Option<WindowId>,
    /// The user gave the keyboard to the desktop by a press on it, and no press elsewhere, window
    /// or panel took it since ([`State::desktop_holds`]).
    pub desktop_pressed: bool,
    pub frame_batch: crate::window::FrameBatch,
    pub focus_order: Vec<WindowId>,
    /// What each desktop's last Show Desktop press minimized, for its next press.
    pub shown_desktops: crate::menuview::ShownDesktops,
    /// The last Cascade or Tile, for the taskbar menu's Undo row.
    pub arranged: Option<crate::menuview::Arranged>,
    /// The last window that left with the keyboard, for its program's next window.
    pub focus_handover: Option<crate::mapfocus::Handover>,
    /// The program a drag was last dropped on, for the box the drop brings up.
    pub drop_handover: Option<crate::mapfocus::Handover>,
    /// Windows that hid or went within the flicker time, for the window made again in their place.
    pub departures: Vec<crate::mapfocus::Departure>,
    /// The programs Task Manager asked to close a window of, for the box each answers with.
    pub close_answers: Vec<crate::mapfocus::Handover>,
    /// The window a close answer gave the keyboard: lifted over on-top windows while it has it.
    pub close_answered: Option<WindowId>,
    pub keyring_grant: crate::mapfocus::KeyringGrant,
    /// The client whose password box last heard the person, and when
    /// ([`State::note_password_input`]).
    pub password_typed: Option<(
        smithay::reexports::wayland_server::backend::ClientId,
        std::time::Instant,
    )>,
    /// The window whose caption button is lit (`State::frame_hover`).
    pub hot_frame: Option<WindowId>,
    /// Windows whose caption buttons are still fading (`hoverfade`).
    pub fading_frames: Vec<WindowId>,
    /// The Glass shadow's pieces, shared by every window's shadow nodes.
    pub shadows: crate::window::ShadowCache,
    pub text: TextRenderer,
    pub caption_text: Rc<TextRenderer>,
    /// The move, size or caption button press the pointer is in.
    pub interaction: Interaction,
    /// Left presses on a frame's caption or icon, paired into double clicks.
    pub caption_clicks: DoubleClick<(WindowId, FrameHit)>,
    /// The pointer at the last button press.
    pub press_at: (f64, f64),
    /// The window the last button press landed on and its origin then.
    pub press_on: Option<(WindowId, (i32, i32))>,
    pub buttons_down: u32,
    /// The buttons the seat was told went down and not yet up.
    pub seat_buttons: Vec<u32>,
    /// The buttons whose press committed a keyboard move or size; their releases stay away.
    pub commit_buttons: Vec<u32>,
    pub popups: PopupManager,
    /// What the pointer shows: a client's surface, a named cursor or nothing.
    pub cursor: CursorImageStatus,
    pub cursors: Cursors,
    /// The libinput pointers, pointer constraints, relative motion,
    /// gestures and cursor shapes (`pointers`, `constraint`).
    pub pointers: crate::pointers::Pointers,
    /// Capture sessions and the frames waiting for their output's next
    /// frame or their window's next commit.
    pub captures: Captures,
    pub desktops: crate::desktops::Desktops,
    /// The part of a wheel notch or touchpad travel over the pager or the desktop not yet a desktop step.
    pub desktop_wheel: reprisekit::pointer::WheelCarry,
    pub mouse_binds: crate::mousebind::MouseBinds,
    pub workspaces: crate::workspaces::Workspaces,
    /// reprise_tabs_v1, advertised while `[windows] tabs` is on.
    pub tabs_global: Option<smithay::reexports::wayland_server::backend::GlobalId>,
    /// Each bound `reprise_on_top_v1`, told when a window of its client changes on top.
    pub on_top_managers: Vec<crate::ontopproto::proto::reprise_on_top_v1::RepriseOnTopV1>,
    /// Each bound `reprise_tool_window_v1` and the tool frames it heard.
    pub tool_windows: crate::toolwinproto::ToolWindows,
    /// What the record dot and the microphone and camera indicators show
    /// (`privacy`).
    pub privacy: crate::privacy::Privacy,
    /// The red border around what is captured (`captureborder`).
    pub capture_border: crate::captureborder::CaptureBorder,
    /// The screen recording running now (`screenrecord`).
    pub recording: Option<crate::screenrecord::Recording>,
    /// The geoclue agent: its prompts and the location pin (`location`).
    pub location: crate::location::Location,
    /// `[time_zone] automatic`'s thread (`autozone`).
    pub auto_zone: crate::autozone::AutoZone,
    /// `[display] auto_rotate`'s thread and the orientation it last reported (`autorotate`).
    pub auto_rotate: crate::autorotate::AutoRotate,
    pub netspeed: crate::netspeed::NetSpeed,
    /// Programs' progress for their task buttons (`launcherentry`).
    pub launcher_entries: crate::launcherentry::Entries,
    /// The media players the task preview's buttons play (`previewmedia`).
    pub preview_players: crate::previewmedia::PreviewPlayers,
    /// The DRM session, GPU and connectors; None only while starting.
    pub backend: Option<Backend>,
    /// `adaptive_sync` set by output management, by output name, until the config names it again.
    pub vrr_policy: std::collections::HashMap<String, crate::config::VrrPolicy>,
    /// A VRR change waits for the display to go quiet (`sync_vrr`).
    pub vrr_stale: bool,
    /// A test's connectors, standing in for `backend` (`backend::fake`).
    #[cfg(test)]
    pub test_heads: Vec<smithay::output::Output>,
    #[cfg(test)]
    pub test_modes: crate::backend::fake::Modes,
    #[cfg(test)]
    pub test_vrr: crate::backend::fake::Vrr,
    /// Test outputs with a power state, on or off (`backend::fake::power_of`).
    #[cfg(test)]
    pub test_power: Vec<(smithay::output::Output, bool)>,
    /// Mode changes `backend::retry_mode` queued on `test_heads`.
    #[cfg(test)]
    pub test_mode_retries: Vec<(smithay::output::Output, usize)>,
    /// What `backend::enable` answers for a mode index on `test_heads`; `Driven` for one not
    /// listed.
    #[cfg(test)]
    pub test_enable: Vec<(usize, crate::backend::Enable)>,
    /// `test_heads` whose commit thread still runs after `backend::disable`.
    #[cfg(test)]
    pub test_retiring: Vec<smithay::output::Output>,
    /// `test_heads` with a queued enable.
    #[cfg(test)]
    pub test_reenable: Vec<smithay::output::Output>,
    /// The connected sets whose saved layout `monitors_changed` ran, in order.
    #[cfg(test)]
    pub test_layouts: Vec<Vec<(String, String)>>,
    /// Stands in for a connector scan or output enable due (`backend::outputs_pending`).
    #[cfg(test)]
    pub test_outputs_pending: bool,
    /// What `console::end_clients` asked the remote desktop server for.
    #[cfg(test)]
    pub ended_clients: Vec<crate::console::ClientsEnd>,
    /// The event sounds `event_sound` played.
    #[cfg(test)]
    pub event_sounds: Vec<repriseaudio::sounds::Event>,
    /// `[wallpaper] image` and its per-output buffers; None for the
    /// background colour alone.
    pub wallpaper: Option<Wallpaper>,
    /// `[wallpaper] slideshow` while it runs.
    pub slideshow: Option<crate::wallpaperview::Slideshow>,
    pub wallpaper_jobs: std::sync::Arc<crate::wallpaperview::Jobs>,
    /// The copying of the configured pictures ([`crate::wallpaper::kept_dir`]).
    pub wallpaper_copies: std::sync::Arc<crate::wallpaperview::Jobs>,
    pub bars: Vec<Bar>,
    /// What the bars share: the lock, the bands, the Quick Launch drag.
    pub bar_shared: crate::taskbarview::BarShared,
    /// The clock's timer, firing at each minute boundary while a bar is
    /// shown.
    pub clock_timer: Option<smithay::reexports::calloop::RegistrationToken>,
    /// Bars whose Start glow is still fading (`hoverfade`).
    pub fading_bars: Vec<TreeId>,
    pub icons: IconCache,
    /// Reloads `icons` when a directory of its theme changes (`iconwatch`).
    pub icon_watch: crate::iconwatch::IconWatch,
    pub app_index: Vec<reprisefs::apps::AppEntry>,
    /// Each indexed program's file and the lines its rows show, by id, read with `app_index`.
    pub app_files:
        std::collections::HashMap<reprisefs::apps::DesktopId, reprisefs::apps::EntryFile>,
    pub mime_lists: crate::mimelists::MimeLists,
    /// What each program's menu offers for Uninstall, by id, read with `app_index`.
    pub app_uninstall:
        std::collections::HashMap<reprisefs::apps::DesktopId, crate::startmenu::Uninstall>,
    /// Every program's search provider file, rescanned with `app_index`.
    pub search_providers: Vec<reprisefs::searchproviders::Provider>,
    pub launches: crate::launches::Launches,
    pub jump_pins: crate::jumppins::JumpPins,
    /// The task button jump list opened last ([`State::open_jump_list`]).
    pub jump_list_at: Option<crate::menuview::JumpListAt>,
    /// Keeps `app_index` current as programs come and go (`appindex`).
    pub apps_watch: crate::appindex::AppIndexWatch,
    /// Reloads `config.toml` when it changes (`configwatch`).
    pub config_watch: crate::dirwatch::JobWatch,
    /// The notice about `config.toml` up last; None after a read with nothing to say.
    pub config_notice: Option<crate::config::Notice>,
    /// The table `config` was built from: a key that fails on reload keeps its value here.
    pub config_file: toml::Table,
    /// Reads the Quick Launch folder again when it changes (`quickwatch`).
    pub quick_watch: crate::dirwatch::JobWatch,
    /// Reads the session proxy file again when Settings writes it (`proxywatch`).
    pub proxy_watch: crate::dirwatch::JobWatch,
    pub start_text: TextRenderer,
    pub start_panel_text: TextRenderer,
    /// `reprisekit::text::fonts_landed` when the fonts were last loaded (`configwatch::fonts_landed`).
    pub fonts_landed: u64,
    pub unclaimed_fonts: reprisekit::text::UnclaimedFonts,
    pub quicklaunch: Vec<QuickItem>,
    /// Whether the Quick Launch folder was read: its order is saved only then (`startread`).
    pub quick_read: bool,
    /// A read of the trust key for the Quick Launch bar is out (`startread::quick_unkeyed`).
    pub quick_key_asked: bool,
    /// Counts the reads asked for by `startread::reread_quick`.
    pub quick_reads: u64,
    /// The state file as read at start; None while that read waits on home (`startread`).
    pub persisted: Option<crate::state::Persisted>,
    /// The reads [`State::persisted`] and [`State::quick_read`] wait on, until
    /// `startread::read_late` takes them.
    pub start_owed: Option<crate::startread::Owed>,
    pub menus: Vec<Menu>,
    /// A Start menu row held by the left button (`Interaction::StartRowDrag`).
    pub start_drag: Option<crate::menuview::StartDrag>,
    /// The Start menu's rows changed while a rename box was open: the menu opens again on them
    /// once the box closes.
    pub start_rows_stale: bool,
    /// The row a rename or move just saved leaves lit when the Start menu opens again on it.
    pub start_lit: Option<crate::menuview::StartLit>,
    /// Icons decoding off the loop, landed, and the surfaces waiting on them.
    pub icon_jobs: crate::icon::IconJobs,
    /// What the hover timer will do when it fires, and the timer, while
    /// something is pending.
    pub menu_pending: Option<MenuPending>,
    pub menu_timer: Option<smithay::reexports::calloop::RegistrationToken>,
    /// The scroll arrow the pointer rests on (menu depth and arrow), and the timer scrolling on.
    pub menu_scrolling: Option<(usize, reprisekit::controls::menu::ScrollArrow)>,
    pub menu_scroll_timer: Option<smithay::reexports::calloop::RegistrationToken>,
    /// The open stack was driven from the keyboard: access keys show.
    pub menu_keys: bool,
    /// Where the desktop's menu was opened, for what New and Paste make.
    pub desktop_menu_at: Option<(i32, i32)>,
    /// The desktop icons on the first output; None without a home
    /// directory or before `desktopview::setup`.
    pub desktop: Option<DesktopView>,
    /// What every piece of glass draws with this frame (`glass`).
    pub glass: Rc<GlassCtx>,
    /// Desktop water's fields and pictures (`waterview`).
    pub water: Rc<crate::waterview::WaterCtx>,
    /// Refreshes the glass a held frame left stale once `[glass]
    /// blur_rate`'s cap is up (`reblur`), while armed, and the outputs
    /// that held since.
    pub reblur: Option<(
        smithay::reexports::calloop::RegistrationToken,
        Vec<smithay::output::Output>,
    )>,
    /// Asks for the frame that catches up glass a held frame left behind its own window's
    /// program (`reblur`), while armed, and the outputs that owe since.
    pub owed_reblur: Option<(
        smithay::reexports::calloop::RegistrationToken,
        Vec<smithay::output::Output>,
    )>,
    /// The snap outline and grid, and each app's remembered frame
    /// (`placement`).
    pub wm: crate::placement::Wm,
    /// The tab groups and the pointer on their captions (`tabview`).
    pub tabs: crate::tabview::TabView,
    /// The compositor's dialogs (`dialogview`), their edit fields' caret,
    /// the file work they start off the loop, and the windows' pings
    /// (`hang`).
    pub dialogs: crate::dialogview::Dialogs,
    pub caret: crate::caret::Caret,
    pub fsjobs: crate::fsjobs::FsJobs,
    pub shots: crate::screenshot::Shots,
    /// Output changes waiting for their scales' art (`output::ScaleWarm`).
    pub scale_warm: Option<crate::output::ScaleWarm>,
    /// The recent files and document folders the menus list (`recentdocs`).
    pub recent: crate::recentdocs::RecentDocs,
    pub hang: crate::hang::Hang,
    /// The key route's own state: the Super tap, chords, keys kept from
    /// the client (`keyboard`).
    pub key_input: crate::keyboard::KeyInput,
    pub devices: crate::devices::Devices,
    pub ime: crate::textinput::Ime,
    pub switcher: crate::switcherview::SwitcherView,
    /// The next step of `State::free_textures`.
    pub freeing: Option<smithay::reexports::calloop::RegistrationToken>,
    pub overview: crate::overviewview::Overviews,
    /// `reprise_input_v1`: the EIS clients, the input captures and the
    /// global shortcut objects (`inputproto`).
    pub inputproto: crate::inputproto::InputProto,
    pub window_anims: crate::windowanim::WindowAnims,
    pub magnifier: crate::magnifier::Magnifier,
    /// The outputs whose text draws grey while magnified or streamed (`sync_grey_text`).
    pub grey_text: Vec<smithay::output::Output>,
    /// Each output that copies another, with the one it copies (`mirror`).
    pub copies: Vec<(smithay::output::Output, smithay::output::Output)>,
    pub copy_frames: crate::mirror::CopyFrames,
    pub switch_anim: crate::switchanim::SwitchAnim,
    /// The StatusNotifierItem tray, or None when it could not be started
    /// (`tray::setup`).
    pub tray: Option<crate::tray::Tray>,
    pub xwayland: crate::xwayland::Xwayland,
    pub idle: crate::idle::IdleState,
    pub wake: crate::wake::Wake,
    pub saver: crate::saverview::SaverState,
    pub power: crate::power::PowerState,
    pub awaylock: crate::awaylock::AwayLock,
    pub virtual_outputs: crate::virtualout::VirtualOutputs,
    pub standby: crate::standby::Standby,
    pub console: crate::console::Console,
    pub night: crate::nightlight::NightLight,
    pub dark_mode: crate::darkmode::DarkMode,
    /// wlr-layer-shell: panels, docks, launchers, backgrounds (`layer`).
    pub layers_shell: crate::layer::LayerShell,
    /// The lock screen and ext-session-lock (`lockview`, `sessionlock`).
    pub lock: crate::lockview::LockScreen,
    pub(crate) host: Host,
    pub greeter: crate::greeterview::GreeterView,
    /// The write half of reprise-login's link, under `Host::Greeter`.
    pub greeter_link: Option<crate::greeterlink::GreeterLinkTx>,
    /// The link to reprise-login, set when the session runs under it (`loginlink`).
    pub login_link: Option<crate::loginlink::LoginLink>,
    pub launcher: Option<crate::launcherview::LauncherView>,
    pub start_panel: Option<crate::startpanelview::StartPanelView>,
    /// The Start panel's frame, kept between opens so an open skips drawing it again.
    pub start_backing: reprisekit::glass::startpanel::Backing,
    /// The Start panel's glass between opens, so its private backdrop resumes within `KEEP_IDLE`.
    pub start_backdrop: Option<crate::glass::Backdrop>,
    pub start_pictures: crate::startpanelview::UserPictures,
    pub panels: crate::panels::Panels,
    pub osd: crate::osdview::OsdView,
    pub prompt_notice: crate::promptnotice::PromptNotice,
    pub key_sheet: crate::keysheetview::KeySheetView,
    pub displays: crate::displays::Displays,
    pub debug: crate::debugview::DebugView,
    pub identify: crate::identifyview::IdentifyView,
    pub bell_flash: crate::bellflash::BellFlash,
    pub locate_rings: crate::locatepointer::Rings,
    /// A screen reader switch is under way; the action waits for it.
    pub screen_reader_busy: bool,
    pub live_previews: crate::livepreview::LivePreviews,
    pub task_preview: crate::taskpreview::TaskPreviewView,
    pub mini_views: crate::miniview::MiniViews,
    pub snap_picker: crate::snappickerview::SnapPickerView,
    pub projector: crate::projectorview::ProjectorView,
    pub security: crate::securityview::SecurityView,
    pub snap_bar: crate::snapbarview::SnapBarView,
    /// Each bar's auto-hide (`autohideview`).
    pub bar_hide: crate::autohideview::BarHide,
    /// Shell animations stepped on the frame clock (`animclock`).
    pub anim_clock: crate::animclock::AnimClock,
    /// Closed popups fading out, and the tray flyout fading in (`popupfade`).
    pub popup_fades: crate::popupfade::PopupFades,
    pub attention_flash: crate::attention::Flash,
    pub peek: crate::peek::Peek,
    pub titles: crate::retitle::Flush,
    /// The Compose table the login and lock screens, Reprise's own fields and the focused
    /// client's text input read, each with a state of its own; None when the locale has no
    /// Compose file.
    pub compose: Option<smithay::input::keyboard::xkb::compose::Table>,
    pub notify: crate::notifyview::NotifyView,
    pub tooltip: crate::tooltip::TooltipView,
    pub access: crate::access::Access,
    /// The apps the last session ended with, restored at login
    /// (`session`).
    pub session: crate::session::Session,
    /// Log Off, Turn Off or Restart waiting for the programs to close
    /// (`sessionend`).
    pub ending: Option<crate::sessionend::Ending>,
    /// What a cancelled session end asked and the programs still have to answer (`sessionend`).
    pub unanswered: crate::sessionend::Unanswered,
    /// The helpers autostart started (`autostart`).
    pub helpers: crate::autostart::Helpers,
    /// The power action running off the loop (`sessionend`); no other starts until it answers.
    pub powering: crate::sessionend::Powering,
    /// What logind offers to restart into (`restartinto`).
    pub boot_targets: Vec<crate::restartinto::BootTarget>,
    /// logind said it cannot hibernate; false until it answers (`restartinto`).
    pub no_hibernation: bool,
    /// PackageKit's offline update (`offlineupdate`).
    pub offline: crate::offlineupdate::Offline,
    pub session_fade: crate::sessionfade::SessionFade,
    pub calendar: crate::calendarview::CalendarState,
    pub widgets: crate::deskwidgets::DeskWidgets,
    pub displays_view: crate::displaysview::DisplaysViewState,
}

impl State {
    /// What a save of what the state file holds takes: None while the read at start waits on
    /// home, as the save would write the defaults over the file (`startread`).
    pub fn state_read(&self) -> Option<crate::state::Read> {
        crate::state::Read::of(self.persisted.as_ref())
    }

    /// Disconnect `client` and free its objects, its windows with them, at once.
    pub fn drop_client(&mut self, client: ClientId) {
        self.dh
            .backend_handle()
            .kill_client(client.clone(), DisconnectReason::ConnectionClosed);
        self.dropped_clients.push(client);
        self.drop_kick.ping();
    }

    /// The display, its socket and every global, on `handle`'s loop. The
    /// backend comes after (`backend::init`).
    pub fn new(
        config: Config,
        config_path: PathBuf,
        handle: LoopHandle<'static, State>,
        signal: LoopSignal,
        host: Host,
    ) -> Result<State, Box<dyn std::error::Error>> {
        let listening = listen()?;
        let socket = (listening.socket_name().unwrap_or_default())
            .to_string_lossy()
            .into_owned();
        crate::accept::listen(&handle, listening, crate::accept::PER_PEER)?;
        State::on_display(config, config_path, handle, signal, socket, host)
    }

    /// Everything [`State::new`] builds but the listening socket: clients reach the display only
    /// through `dh.insert_client`, and `socket` is the `WAYLAND_DISPLAY` programs are given.
    pub(crate) fn on_display(
        config: Config,
        config_path: PathBuf,
        handle: LoopHandle<'static, State>,
        signal: LoopSignal,
        socket: String,
        host: Host,
    ) -> Result<State, Box<dyn std::error::Error>> {
        let session = host == Host::Session;
        let display: Display<State> = new_display()?;
        let dh = display.handle();
        let display = Rc::new(RefCell::new(display));
        let display_fd = display.borrow().as_fd().try_clone_to_owned()?;
        let d = display.clone();
        handle.insert_source(
            Generic::new(display_fd, Interest::READ, Mode::Level),
            move |_, _, state| {
                d.borrow_mut().dispatch_clients(state)?;
                state.ime_sync_grab();
                state.ime_send_parked();
                state.clip_keep_orphaned();
                Ok(PostAction::Continue)
            },
        )?;
        // A killed client's objects are freed by the next dispatch, which an idle display, with no
        // client sending, would not run until one does.
        let (drop_kick, kick) = make_ping()?;
        handle.insert_source(kick, move |_, _, state: &mut State| {
            for id in std::mem::take(&mut state.dropped_clients) {
                let _ = display
                    .borrow_mut()
                    .backend()
                    .dispatch_single_client(state, id);
            }
            state.ime_sync_grab();
            state.clip_keep_orphaned();
        })?;
        let (idle_wake, woken) = make_ping()?;
        handle.insert_source(woken, |_, _, _| {})?;

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        let kb = &config.keyboard;
        if seat
            .add_keyboard(
                crate::config::xkb_config(kb),
                kb.repeat_delay,
                kb.repeat_rate,
            )
            .is_err()
        {
            log::warn!(
                "keyboard: no keymap for layout {:?} variant {:?}; using the default",
                kb.layout,
                kb.variant
            );
            seat.add_keyboard(XkbConfig::default(), kb.repeat_delay, kb.repeat_rate)?;
        }
        seat.add_pointer();

        let env = SessionEnv {
            renderer: "gles2",
            qt_platform_theme: config.toolkits.qt_platform_theme.clone(),
            refuses_programs: host == Host::Greeter,
            ..SessionEnv::new(
                socket,
                &config.theme.colors,
                config.interface,
                config.blue_variant,
                (
                    config.look_mode(),
                    config.glass.material,
                    config.glass.style,
                    config.glass.opaque_when_maximized,
                ),
                &config.icons.theme,
                config.cursor.effective(),
            )
        };
        let cursors = Cursors::new(config.cursor.effective());
        let mut scene = DeskScene::new();
        let layers = Layers::new(&mut scene);
        let fonts_landed = reprisekit::text::fonts_landed();
        reprisekit::text::set_contrast(config.text_contrast, config.theme.fonts.antialias);
        let text = TextRenderer::load(&config.theme.fonts);
        let caption_text = caption_text(&config.theme);
        let start_text = start_text(&config.theme);
        let start_panel_text = reprisekit::interfaces::start_panel_text(&config.theme);
        let roots = if matches!(host, Host::Session | Host::Greeter) {
            IconTheme::default_roots()
        } else {
            Vec::new()
        };
        let icons = IconCache::new(IconTheme::load(&config.icons.theme, &roots));
        // Home may not answer: past the wait no programs are indexed until the app index watch
        // rescans. Twice a folder linked into an applications folder's own wait, so one slow
        // link leaves out only itself.
        let scanned = session.then(|| {
            let scans = reprisexdg::worker::Worker::new("app index");
            scans.ask(2 * reprisexdg::worker::WAIT, || {
                let mut apps = reprisefs::apps::scan_files(&reprisefs::apps::default_dirs());
                reprisefs::wine::add(&mut apps.0, reprisefs::wine::entry());
                let dirs = reprisefs::searchproviders::default_dirs();
                let providers = reprisefs::searchproviders::scan(&dirs);
                let uninstall = crate::startmenu::uninstall_offers(&apps.1);
                (apps, providers, uninstall)
            })
        });
        let scan_owed = matches!(scanned, Some(None));
        if scan_owed {
            log::warn!("app index: home does not answer; no programs indexed yet");
        }
        let ((app_index, app_files), search_providers, app_uninstall) =
            scanned.flatten().unwrap_or_default();
        log::info!(
            "icon theme {} ({} entries indexed)",
            config.icons.theme,
            app_index.len()
        );
        let paths = crate::startread::Paths::now();
        let start = match session {
            true => crate::startread::at_start(&config),
            false => crate::startread::Start::empty(&paths),
        };
        let crate::startread::Saved {
            persisted: saved,
            kept,
            file_dialog,
            widgets,
        } = start.saved;
        let persisted = start.owed.saved.is_none().then(|| saved.clone());
        let quick_read = start.quicklaunch.is_some();
        let quicklaunch = start.quicklaunch.unwrap_or_default();
        let owed = start.owed;

        let ime = crate::textinput::Ime::new(&dh, &seat);
        let tabs_global = crate::tabsproto::advertise(&dh, config.window_tabs, None);
        crate::ontopproto::advertise(&dh);
        crate::toolwinproto::advertise(&dh);
        crate::reopenproto::advertise(&dh);
        crate::captionproto::advertise(&dh);
        crate::focusproto::advertise(&dh);
        crate::framedproto::advertise(&dh);
        crate::outputtrial::advertise(&dh);
        crate::toplevelsdrag::advertise(&dh);
        let clip = crate::clipboard::Clip::new(&dh);

        Ok(State {
            compositor_state: CompositorState::new_v6::<State>(&dh),
            shm_state: ShmState::new::<State>(&dh, vec![]),
            xdg_shell_state: XdgShellState::new::<State>(&dh),
            kde_decoration_state: KdeDecorationState::new::<State>(&dh, KdeDefaultMode::Server),
            data_device_state: DataDeviceState::new::<State>(&dh),
            ext_data_control_state: ext_data_control::DataControlState::new::<State, _>(
                &dh,
                Some(&clip.primary),
                crate::sandbox::filter("ext_data_control_manager_v1"),
            ),
            wlr_data_control_state: wlr_data_control::DataControlState::new::<State, _>(
                &dh,
                Some(&clip.primary),
                crate::sandbox::filter("zwlr_data_control_manager_v1"),
            ),
            output_capture_source_state: OutputCaptureSourceState::new_with_filter::<State, _>(
                &dh,
                crate::sandbox::filter("ext_output_image_capture_source_manager_v1"),
            ),
            image_copy_capture_state: ImageCopyCaptureState::new_with_filter::<State, _>(
                &dh,
                crate::sandbox::filter("ext_image_copy_capture_manager_v1"),
            ),
            outputs_mgmt: crate::outputmgmt::OutputMgmt::new(&dh),
            output_places: Default::default(),
            saved_layouts: Default::default(),
            clip,
            dnd: Default::default(),
            drags: Default::default(),
            filejobs: Default::default(),
            toplevel_drags: Default::default(),
            globals: Globals {
                xdg_decoration: XdgDecorationState::new::<State>(&dh),
                output_manager: OutputManagerState::new_with_xdg_output::<State>(&dh),
                image_capture_source: ImageCaptureSourceState::new(),
                screencopy: crate::screencopy::ScreencopyManagerState::new::<State>(&dh),
                presentation: PresentationState::new::<State>(&dh, libc::CLOCK_MONOTONIC as u32),
                xdg_dialog: XdgDialogState::new::<State>(&dh),
                xdg_toplevel_tag: XdgToplevelTagManager::new::<State>(&dh),
                xdg_toplevel_icon: crate::icon::manager(&dh),
                virtual_pointer: crate::virtualpointer::VirtualPointerManagerState::new(&dh),
                security_context: crate::sandbox::security_context_state(&dh),
                xwayland_keyboard_grab: XWaylandKeyboardGrabState::new::<State>(&dh),
                system_bell: crate::bell::Bell::new(&dh),
            },
            surface_protos: crate::surfaceproto::SurfaceProtos::new(&dh),
            foreign: crate::xdgforeign::Foreign::new(&dh),
            toplevels: crate::toplevels::Toplevels::new(&dh),
            activation: smithay::wayland::xdg_activation::XdgActivationState::new::<State>(&dh),
            raises: Default::default(),
            keyboard_turn: Default::default(),
            turns: Default::default(),
            last_press: Default::default(),
            seat_state,
            seat,
            scene,
            layers,
            windows: Vec::new(),
            laid: Vec::new(),
            laid_text: 100,
            placing: false,
            focused: None,
            desktop_pressed: false,
            frame_batch: Default::default(),
            focus_order: Vec::new(),
            shown_desktops: Default::default(),
            arranged: None,
            focus_handover: None,
            drop_handover: None,
            departures: Vec::new(),
            close_answers: Vec::new(),
            close_answered: None,
            keyring_grant: Default::default(),
            password_typed: None,
            hot_frame: None,
            fading_frames: Vec::new(),
            shadows: Default::default(),
            text,
            caption_text,
            interaction: Interaction::Idle,
            caption_clicks: DoubleClick::default(),
            press_at: (0.0, 0.0),
            press_on: None,
            buttons_down: 0,
            seat_buttons: Vec::new(),
            commit_buttons: Vec::new(),
            popups: PopupManager::default(),
            cursor: CursorImageStatus::default_named(),
            cursors,
            pointers: crate::pointers::Pointers::new(&dh),
            captures: Captures::default(),
            desktops: crate::desktops::Desktops::new(config.workspaces),
            desktop_wheel: Default::default(),
            mouse_binds: Default::default(),
            tabs_global,
            on_top_managers: Vec::new(),
            tool_windows: Default::default(),
            workspaces: crate::workspaces::Workspaces::new(
                &dh,
                crate::desktops::Desktops::new(config.workspaces),
            ),
            privacy: if session {
                crate::privacy::Privacy::start(&handle)
            } else {
                Default::default()
            },
            capture_border: Default::default(),
            recording: None,
            netspeed: Default::default(),
            location: if session {
                crate::location::Location::start(&handle, config.location)
            } else {
                Default::default()
            },
            auto_zone: if session {
                crate::autozone::AutoZone::start(&handle, crate::autozone::wanted(&config))
            } else {
                Default::default()
            },
            auto_rotate: if session {
                crate::autorotate::AutoRotate::new(&handle)
            } else {
                Default::default()
            },
            launcher_entries: if session {
                crate::launcherentry::Entries::start(&handle)
            } else {
                Default::default()
            },
            preview_players: if session {
                crate::previewmedia::PreviewPlayers::start(&handle)
            } else {
                Default::default()
            },
            backend: None,
            vrr_policy: Default::default(),
            vrr_stale: false,
            #[cfg(test)]
            test_heads: Vec::new(),
            #[cfg(test)]
            test_modes: Default::default(),
            #[cfg(test)]
            test_vrr: Default::default(),
            #[cfg(test)]
            test_power: Vec::new(),
            #[cfg(test)]
            test_mode_retries: Vec::new(),
            #[cfg(test)]
            test_enable: Vec::new(),
            #[cfg(test)]
            test_retiring: Vec::new(),
            #[cfg(test)]
            test_reenable: Vec::new(),
            #[cfg(test)]
            test_layouts: Vec::new(),
            #[cfg(test)]
            test_outputs_pending: false,
            #[cfg(test)]
            ended_clients: Vec::new(),
            #[cfg(test)]
            event_sounds: Vec::new(),
            // A slideshow picks its first picture once the loop runs.
            wallpaper: (config.wallpaper.slideshow.is_none())
                .then(|| {
                    let shared = config
                        .wallpaper
                        .for_desktop(0)
                        .map(std::path::Path::to_path_buf);
                    crate::wallpaperview::Paths::with_own(shared, &config.wallpaper)
                })
                .filter(|p| !p.is_empty())
                .map(Wallpaper::new),
            slideshow: None,
            wallpaper_jobs: Default::default(),
            wallpaper_copies: Default::default(),
            bars: Vec::new(),
            bar_shared: crate::taskbarview::BarShared::from_persisted(&saved),
            clock_timer: None,
            fading_bars: Vec::new(),
            icons,
            app_index,
            mime_lists: Default::default(),
            app_files,
            app_uninstall,
            search_providers,
            launches: crate::launches::Launches::from_saved(
                &saved.start_pins,
                &saved.launches,
                saved.start_browser_unpinned,
            ),
            jump_pins: crate::jumppins::JumpPins::from_saved(&saved.jump_pins),
            jump_list_at: None,
            apps_watch: crate::appindex::AppIndexWatch::new(scan_owed),
            config_watch: Default::default(),
            config_notice: None,
            config_file: toml::Table::new(),
            quick_watch: Default::default(),
            proxy_watch: Default::default(),
            icon_watch: Default::default(),
            start_text,
            start_panel_text,
            fonts_landed,
            unclaimed_fonts: Default::default(),
            quicklaunch,
            quick_read,
            quick_key_asked: false,
            quick_reads: 0,
            menus: Vec::new(),
            start_drag: None,
            start_rows_stale: false,
            start_lit: None,
            icon_jobs: Default::default(),
            menu_pending: None,
            menu_timer: None,
            menu_scrolling: None,
            menu_scroll_timer: None,
            menu_keys: false,
            desktop_menu_at: None,
            desktop: None,
            glass: GlassCtx::new(),
            water: crate::waterview::WaterCtx::new(),
            reblur: None,
            owed_reblur: None,
            wm: crate::placement::Wm::new(kept, file_dialog),
            tabs: Default::default(),
            dialogs: Default::default(),
            caret: Default::default(),
            fsjobs: Default::default(),
            shots: Default::default(),
            scale_warm: None,
            recent: Default::default(),
            hang: Default::default(),
            key_input: crate::keyboard::KeyInput::new(&dh),
            devices: crate::devices::Devices::new(&dh),
            ime,
            switcher: Default::default(),
            freeing: None,
            overview: Default::default(),
            inputproto: crate::inputproto::InputProto::new(&dh),
            window_anims: Default::default(),
            magnifier: Default::default(),
            grey_text: Vec::new(),
            copies: Vec::new(),
            copy_frames: Default::default(),
            switch_anim: Default::default(),
            tray: None,
            xwayland: crate::xwayland::Xwayland::new(&dh),
            idle: crate::idle::IdleState::new(&dh, handle.clone()),
            wake: Default::default(),
            saver: Default::default(),
            power: crate::power::PowerState::default(),
            awaylock: crate::awaylock::AwayLock::default(),
            virtual_outputs: Default::default(),
            standby: Default::default(),
            console: Default::default(),
            night: crate::nightlight::NightLight::new(&dh),
            dark_mode: Default::default(),
            layers_shell: crate::layer::LayerShell::new(&dh),
            lock: crate::lockview::LockScreen::new(&dh),
            host,
            greeter: Default::default(),
            greeter_link: None,
            login_link: None,
            launcher: None,
            start_panel: None,
            start_backing: Default::default(),
            start_backdrop: None,
            start_pictures: Default::default(),
            panels: Default::default(),
            osd: Default::default(),
            prompt_notice: Default::default(),
            key_sheet: Default::default(),
            displays: Default::default(),
            debug: Default::default(),
            identify: Default::default(),
            bell_flash: Default::default(),
            locate_rings: Default::default(),
            screen_reader_busy: false,
            live_previews: Default::default(),
            task_preview: Default::default(),
            mini_views: Default::default(),
            snap_picker: Default::default(),
            projector: Default::default(),
            security: Default::default(),
            snap_bar: Default::default(),
            bar_hide: Default::default(),
            anim_clock: Default::default(),
            popup_fades: Default::default(),
            attention_flash: Default::default(),
            peek: Default::default(),
            titles: Default::default(),
            compose: crate::compose::table_from_locale(),
            notify: Default::default(),
            tooltip: Default::default(),
            access: crate::access::Access::new(&handle),
            session: crate::session::Session::from_persisted(&saved),
            persisted,
            start_owed: Some(owed),
            ending: None,
            unanswered: Default::default(),
            helpers: Default::default(),
            powering: Default::default(),
            boot_targets: Vec::new(),
            no_hibernation: false,
            offline: Default::default(),
            session_fade: crate::sessionfade::SessionFade::new(config.effects.session_fade_ms().0),
            calendar: Default::default(),
            widgets: crate::deskwidgets::DeskWidgets::new(widgets),
            displays_view: Default::default(),
            config,
            config_path,
            dh,
            handle,
            dropped_clients: Vec::new(),
            drop_kick,
            census: Default::default(),
            sync_sources: Default::default(),
            idles_owed: 0,
            idle_wake,
            signal,
            clock: Clock::new(),
            env,
            toolkits: Default::default(),
        })
    }

    /// What every turn of the event loop ends with, after its sources ran.
    pub fn turn_end(&mut self) {
        self.recheck_after_press();
        self.weigh_x11_grabs();
        crate::console::homes::land_held(self);
        crate::configwatch::fonts_landed(self);
        self.popups.cleanup();
        // A subsurface destroyed before its parent's node gets no leave.
        for output in self.scene.outputs() {
            output.cleanup();
        }
        crate::surfaceproto::drop_gone_sync_sources(self);
        let dirty = self.toplevels.dirty;
        self.refresh_toplevels();
        self.refresh_tool_frames();
        self.refresh_workspaces();
        if dirty {
            #[cfg(test)]
            {
                self.toplevels.dirty_turns += 1;
            }
            self.refresh_x11_desktops();
            self.refresh_x11_frames();
            self.refresh_opaque_bars();
            self.refresh_kept_screens();
            self.settle_prompts();
            crate::notifyview::fullscreen_changed(self);
        }
        #[cfg(test)]
        if !dirty {
            let stale = [
                ("X11 desktops", self.refresh_x11_desktops()),
                ("X11 frames", self.refresh_x11_frames()),
                ("opaque bars", self.refresh_opaque_bars()),
                ("kept screens", {
                    let moving = self.windows.iter().any(|w| w.move_pending);
                    !moving && self.refresh_kept_screens()
                }),
                ("held balloons", crate::notifyview::fullscreen_changed(self)),
            ];
            for (what, stale) in stale {
                assert!(
                    !stale,
                    "{what} changed on a turn that left `Toplevels::dirty` unset"
                );
            }
        }
        crate::idle::inhibitors_settle(self);
        crate::sessionend::tick(self);
        crate::session::settle(self);
        crate::tray::publish_lock(self);
        self.ime_field_sync();
        crate::promptnotice::sync(self);
        self.decode_wanted_icons();
        // A font reload redraws within its turn. A surface it leaves alone reads a face it lacks
        // from home again on its next draw.
        self.unclaimed_fonts.drawn(false);
        self.look_under_pointer();
        if let Err(e) = self.dh.flush_clients() {
            log::warn!("flush: {e}");
        }
        if self.idles_owed > 0 {
            self.idle_wake.ping();
        }
        self.xwayland.turn_end();
    }

    /// `insert_idle` for work that must not wait for an unrelated event. calloop runs an idle
    /// queued by another idle or by `turn_end` only after the next poll returns, and the loop
    /// polls with no timeout, so `turn_end` wakes that poll at once while one is owed.
    pub fn insert_idle_woken(&mut self, f: impl FnOnce(&mut State) + 'static) {
        self.idles_owed += 1;
        self.handle.insert_idle(move |state| {
            state.idles_owed -= 1;
            f(state);
        });
    }

    pub fn socket(&self) -> OsString {
        OsString::from(&self.env.wayland_display)
    }

    pub fn now(&self) -> Duration {
        let now: Duration = self.clock.now().into();
        #[cfg(test)]
        let now = now + crate::harness::clock::ahead();
        now
    }

    /// Where the pointer is, or where a click the compositor makes for
    /// the keyboard or a screen reader lands while it runs
    /// (`access::click`).
    pub fn pointer_location(&self) -> Point<f64, Logical> {
        if let Some(p) = self.access.click_at {
            return p;
        }
        self.seat
            .get_pointer()
            .map(|p| p.current_location())
            .unwrap_or_default()
    }

    /// Ask every output for a new frame for a change on the scene.
    pub fn redraw_all(&mut self) {
        crate::backend::schedule_all(self, crate::backend::Ask::Scene);
    }

    /// Ask for a new frame for a change on the scene confined to `nodes`: on `was`, the outputs
    /// showing them before it (`outputs_of_nodes`), and on those showing them now.
    pub fn redraw_nodes(
        &mut self,
        mut was: Vec<smithay::output::Output>,
        nodes: &[reprisescene::NodeId],
    ) {
        for o in self.outputs_of_nodes(nodes) {
            if !was.contains(&o) {
                was.push(o);
            }
        }
        crate::backend::schedule_on(self, &was, crate::backend::Ask::Scene);
    }

    /// Run `f`, then ask for a new frame on the outputs whose pixels its scene edits changed
    /// (`Scene::watched`) and on those whose glass a move of the blur quality in or out of a drag's
    /// redraws (`glass::requality_outputs`), or on every output if it turned glass on or off. What
    /// changes inside a custom node or a client surface, its owner asks for. Inside another
    /// `redraw_changed`, the outer one asks.
    pub fn redraw_changed<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let quality = |s: &Self| {
            crate::glass::wanted(&s.config)
                .then(|| crate::glass::quality(&s.interaction, &s.config.glass))
        };
        let outer = self.scene.watch();
        let before = quality(self);
        let r = f(self);
        if !outer {
            return r;
        }
        let mut outputs = self.scene.watched();
        let after = quality(self);
        if after.is_some() != before.is_some() {
            self.redraw_all();
            return r;
        }
        if after != before {
            for o in crate::glass::requality_outputs(&self.scene, &self.config.glass) {
                if !outputs.contains(&o) {
                    outputs.push(o);
                }
            }
        }
        if !outputs.is_empty() {
            crate::backend::schedule_on(self, &outputs, crate::backend::Ask::Scene);
        }
        r
    }

    /// Destroy `node` and ask for a new frame on the outputs it covered.
    pub fn destroy_redrawn(&mut self, node: impl Into<reprisescene::NodeId>) {
        let node = node.into();
        let was = self.scene.outputs_of(node);
        self.scene.destroy(node);
        self.redraw_nodes(was, &[]);
    }

    /// The outputs showing part of `nodes` (`Scene::outputs_drawing`), for `redraw_nodes`'s
    /// `was`. A node covered both before and after a change confined to it changes no pixel.
    pub fn outputs_of_nodes(&self, nodes: &[reprisescene::NodeId]) -> Vec<smithay::output::Output> {
        self.scene.outputs_drawing(nodes)
    }

    /// Ask every output for a new frame for what clients drew: nothing on
    /// the scene moved, so glass may keep its blur for `[glass]
    /// blur_rate` (`reblur`).
    pub fn redraw_content(&mut self) {
        crate::backend::schedule_all(self, crate::backend::Ask::Content);
    }

    /// Ask the outputs `commit_outputs` names for a new frame for what `surface` drew, as
    /// `redraw_content` does for every output; every output when nothing places it and it may
    /// show. `damage`: only the tree's pixels changed (`samepixels::Commit::in_place`), under
    /// these rects from its origin (`samepixels::damage`).
    pub fn redraw_surface(
        &mut self,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        damage: Option<&[Rectangle<i32, Logical>]>,
    ) {
        use crate::backend::Ask;
        let ask = match &self.cursor {
            CursorImageStatus::Surface(c) if c == surface => Ask::Cursor,
            _ => match damage.and_then(|_| self.scene.surface_extents(surface)) {
                Some(r) => Ask::Commit(crate::glass::Drawn {
                    r,
                    window: (self.scene.surface_node(surface))
                        .and_then(|n| crate::glass::anchor(&self.scene, n.into())),
                }),
                None => Ask::Content,
            },
        };
        match self.commit_outputs(surface, damage) {
            Some((outputs, missed)) => {
                crate::backend::schedule_on(self, &outputs, ask);
                // An output left out still draws the surface, so it answers its frame callbacks.
                if missed {
                    crate::backend::answer_frames(self);
                }
            }
            None if self.never_shown(surface) => {}
            None => self.redraw_content(),
        }
    }

    /// A surface with no role or of an unmapped window: its commits show nothing, and mapping
    /// redraws.
    fn never_shown(
        &self,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    ) -> bool {
        smithay::wayland::compositor::get_role(surface).is_none()
            || (self.window_for_surface(surface))
                .and_then(|w| self.win(w))
                .is_some_and(|w| !w.mapped)
    }

    /// The outputs a commit to the surface tree under `surface` can change: the cursor's
    /// (`backend::cursor_outputs`) when it is the cursor, none for a cursor surface not in use,
    /// else those showing it where it drew (`Scene::outputs_damaged`), and whether one showing it
    /// was left out. `None` when nothing places it.
    pub fn commit_outputs(
        &self,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        damage: Option<&[Rectangle<i32, Logical>]>,
    ) -> Option<(Vec<smithay::output::Output>, bool)> {
        use smithay::wayland::{compositor::get_role, seat::CURSOR_IMAGE_ROLE};
        if matches!(&self.cursor, CursorImageStatus::Surface(c) if c == surface) {
            return Some((crate::backend::cursor_outputs(self), false));
        }
        if get_role(surface) == Some(CURSOR_IMAGE_ROLE) {
            return Some((Vec::new(), false));
        }
        self.scene.outputs_damaged(surface, damage)
    }

    /// Ask the outputs showing the cursor for a frame with its new image.
    pub fn redraw_cursor(&mut self) {
        let outputs = crate::backend::cursor_outputs(self);
        crate::backend::schedule_on(self, &outputs, crate::backend::Ask::Cursor);
    }

    /// Ask for a new frame for where the pointer went, when nothing else
    /// changed: the frame may only move the cursor plane
    /// (`backend::pointer_frame`). Outputs the pointer neither is on nor left
    /// take no frame (`backend::schedule_pointer`).
    pub fn redraw_pointer(&mut self) {
        let pointer = self.pointer_location();
        crate::backend::schedule_pointer(self, pointer);
    }
}

/// The first free socket from `wayland-0` on, as clients and tools that
/// assume the first display expect.
fn listen() -> Result<ListeningSocket, Box<dyn std::error::Error>> {
    let mut last = None;
    for n in 0..33 {
        match ListeningSocket::bind(format!("wayland-{n}")) {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(last.map_or_else(|| "no Wayland socket".into(), |e| e.into()))
}

/// What a [`State`] reads and starts beside its display.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    /// The user's saved state, programs and Quick Launch folder, and the session's watcher
    /// threads (privacy, location, launcher entries).
    Session,
    /// reprise-login's login screen: the system's icon themes, none of the session's state,
    /// programs or watchers, and every key and press for `greeterview`.
    Greeter,
    /// None of it: a test's state starts empty and talks to no bus.
    #[cfg(test)]
    Bare,
}

/// Protocol states whose handlers never ask for them back.
#[allow(dead_code)]
pub struct Globals {
    pub xdg_decoration: XdgDecorationState,
    pub output_manager: OutputManagerState,
    pub image_capture_source: ImageCaptureSourceState,
    pub screencopy: crate::screencopy::ScreencopyManagerState,
    pub presentation: PresentationState,
    pub xdg_dialog: XdgDialogState,
    pub xdg_toplevel_tag: XdgToplevelTagManager,
    pub xdg_toplevel_icon: smithay::wayland::xdg_toplevel_icon::XdgToplevelIconManager,
    pub virtual_pointer: crate::virtualpointer::VirtualPointerManagerState,
    pub security_context: smithay::wayland::security_context::SecurityContextState,
    /// Offered to Xwayland alone.
    pub xwayland_keyboard_grab: XWaylandKeyboardGrabState,
    pub system_bell: crate::bell::Bell,
}

/// The caption renderer for `theme`'s look: the style's own font, or the
/// body font for Classic, which sets both in it. A style's is the one the kit's
/// popups draw with (`look::caption_text`), so the font loads once.
pub fn caption_text(theme: &crate::theme::Theme) -> Rc<TextRenderer> {
    match theme.look.style() {
        Some(s) => reprisekit::look::caption_text(s),
        None => {
            // Classic sets no dialog, so it loads no second dialog font.
            let fonts = crate::theme::FontConfig {
                shell_dlg: None,
                ..theme.fonts.clone()
            };
            Rc::new(TextRenderer::load(&fonts))
        }
    }
}

/// The font Start's label draws with: the style's own, or the body font
/// for Classic.
pub fn start_text(theme: &crate::theme::Theme) -> TextRenderer {
    match theme.look.style() {
        Some(s) => TextRenderer::load(&s.start_text.font()),
        None => {
            let fonts = crate::theme::FontConfig {
                shell_dlg: None,
                ..theme.fonts.clone()
            };
            TextRenderer::load(&fonts)
        }
    }
}

/// How far a client may fall behind on its events, past the ~280 writes its
/// socket holds, before the backend drops it. The buffer grows only as needed.
const CLIENT_BUFFER_MAX: usize = 4 << 20;

/// The display every client connects to.
fn new_display<D: 'static>() -> std::io::Result<Display<D>> {
    let display = Display::new().map_err(std::io::Error::other)?;
    display
        .handle()
        .set_default_max_buffer_size(CLIENT_BUFFER_MAX);
    Ok(display)
}

pub struct ClientState {
    pub compositor_state: CompositorClientState,
    /// Whether it runs in a sandbox, for the global filters (`sandbox`).
    pub sandbox: crate::sandbox::ClientSandbox,
    peer: crate::clientlog::ClientPeer,
    /// Set by the portal's `reprise_input_v1.remote_capture`: this client's captures serve
    /// Reprise's remote desktop server.
    pub remote_capture: std::sync::atomic::AtomicBool,
    /// Set by the portal's `reprise_input_v1.recorder_capture`: this client's captures serve
    /// Reprise's screen recorder.
    pub recorder_capture: std::sync::atomic::AtomicBool,
    /// Set by the portal's `reprise_input_v1.app_capture`: the app id of the app this client's
    /// captures serve, empty for an app without one.
    pub capture_app: std::sync::OnceLock<String>,
    /// Set when its wlr-screencopy recording was stopped from the sharing menu: its frames fail.
    pub screencopy_stopped: std::sync::atomic::AtomicBool,
    /// Whether it is the installed reprise-portal, read at the first input to it
    /// (`sandbox::is_portal_client`).
    pub portal: std::sync::OnceLock<bool>,
    /// Its place in `State::census`, given back when it disconnects.
    place: std::sync::Mutex<Option<crate::accept::Held>>,
    /// The pid `State::client_pid` reports in place of the socket's, so a test's client can
    /// stand for another process; while the process `sandbox.pidfd` holds runs, if any. Without a
    /// pidfd it counts as running, where a production client without one has no pid.
    #[cfg(test)]
    pub pid: Option<i32>,
}

impl ClientState {
    /// The process at the other end of its socket as it connected, while it runs.
    pub fn peer_pid(&self) -> Option<i32> {
        #[cfg(test)]
        if self.pid.is_some() {
            let gone = (self.sandbox.pidfd.as_ref()).is_some_and(crate::hang::exited);
            return self.pid.filter(|_| !gone);
        }
        self.sandbox.live_pid()
    }

    /// The pid it connected with, also once that process exited and the number is free.
    pub fn connected_pid(&self) -> Option<i32> {
        #[cfg(test)]
        if self.pid.is_some() {
            return self.pid;
        }
        self.sandbox.pid
    }

    /// A client on `stream`, in the sandbox `context` when it came in on a
    /// sandbox's socket.
    pub fn of_stream(stream: &UnixStream, context: Option<crate::sandbox::Sandbox>) -> Self {
        ClientState {
            compositor_state: CompositorClientState::default(),
            sandbox: crate::sandbox::ClientSandbox::of_stream(stream, context),
            peer: crate::clientlog::ClientPeer::of_stream(stream),
            remote_capture: Default::default(),
            recorder_capture: Default::default(),
            capture_app: Default::default(),
            screencopy_stopped: Default::default(),
            portal: Default::default(),
            place: Default::default(),
            #[cfg(test)]
            pid: None,
        }
    }

    pub fn holding(self, place: crate::accept::Held) -> Self {
        ClientState {
            place: std::sync::Mutex::new(Some(place)),
            ..self
        }
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, reason: DisconnectReason) {
        crate::clientlog::disconnected(&self.sandbox, &self.peer, &reason);
        if let Ok(mut place) = self.place.lock() {
            place.take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::wayland_server::{
        Client, DataInit, Dispatch, GlobalDispatch, New, backend::ClientData,
        protocol::wl_output::WlOutput,
    };
    use std::io::{Read, Write};
    use std::sync::Arc;

    struct Flood;
    impl GlobalDispatch<WlOutput, ()> for Flood {
        fn bind(
            _: &mut Self,
            _: &DisplayHandle,
            _: &Client,
            _: New<WlOutput>,
            _: &(),
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }
    impl Dispatch<WlOutput, ()> for Flood {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &WlOutput,
            _: <WlOutput as smithay::reexports::wayland_server::Resource>::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }
    struct NoData;
    impl ClientData for NoData {}

    /// Whether a client that binds the registry and then stops reading is
    /// still connected after `events` globals, one flush each, as the loop
    /// flushes once per iteration.
    fn connected_after(mut display: Display<Flood>, events: usize) -> bool {
        let (server, mut client) = UnixStream::pair().unwrap();
        let mut dh = display.handle();
        dh.insert_client(server, Arc::new(NoData)).unwrap();
        let mut request = |opcode: u32, new_id: u32| {
            let words: [u32; 3] = [1, (12 << 16) | opcode, new_id];
            client
                .write_all(&words.map(u32::to_ne_bytes).concat())
                .unwrap();
            display.dispatch_clients(&mut Flood).unwrap();
        };
        request(1, 2);
        for _ in 0..events {
            dh.create_global::<Flood, WlOutput, ()>(4, ());
            let _ = dh.flush_clients();
        }
        // The backend closes a dropped client's socket on the next dispatch
        // that has a request to read.
        request(0, 3);
        client.set_nonblocking(true).unwrap();
        let mut buf = [0; 4096];
        let mut read = 0;
        let closed = loop {
            match client.read(&mut buf) {
                Ok(0) => break true,
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => break true,
                Ok(n) => read += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break false,
                Err(e) => panic!("{e}"),
            }
        };
        assert!(read >= 278 * 32, "the socket took {read} bytes");
        !closed
    }

    #[test]
    fn a_client_that_stops_reading_survives_two_thousand_small_flushes() {
        assert!(
            !connected_after(Display::new().unwrap(), 2000),
            "the backend's own 4 KiB buffer drops it"
        );
        assert!(connected_after(new_display().unwrap(), 2000));
    }

    #[test]
    fn a_styled_caption_renderer_is_the_one_the_kits_popups_draw_with() {
        let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
        let style = theme.look.style().unwrap();
        assert!(Rc::ptr_eq(
            &caption_text(&theme),
            &reprisekit::look::caption_text(style)
        ));
    }

    #[test]
    fn an_idle_queued_from_an_idle_runs_on_the_next_turn_with_nothing_else_ready() {
        let mut h = crate::harness::Harness::new();
        h.run_for(200);
        let ran = Rc::new(std::cell::Cell::new(false));
        let inner = Rc::clone(&ran);
        let waited = h.after_idle(move |state| {
            state.insert_idle_woken(move |_| inner.set(true));
        });
        assert!(ran.get(), "the queued idle ran");
        assert!(
            waited < std::time::Duration::from_secs(1),
            "the poll returned at once, not after its 3 s timeout"
        );
    }

    #[test]
    fn a_commit_that_only_redraws_a_window_asks_with_the_box_it_drew_and_its_window() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "video", 200, 100);
        h.settle_animations();
        let w = h.state.win(t.id).expect("the window");
        let (client, tree) = (w.surface, w.tree);
        let drawn = crate::glass::Drawn {
            r: h.state.scene.extents(client).expect("the client's box"),
            window: Some(tree.into()),
        };
        crate::backend::take_asks();
        h.draw_self(&mut c, t, 0xff40_4040);
        assert_eq!(
            crate::backend::take_asks(),
            vec![(o.name(), crate::backend::Ask::Commit(drawn))]
        );
        h.resize_self(&mut c, t, 220, 100);
        assert!(
            (crate::backend::take_asks().iter())
                .all(|(_, a)| !matches!(a, crate::backend::Ask::Commit(_))),
            "a commit that resizes the window may change anything"
        );
    }

    #[test]
    fn a_commit_from_a_window_its_output_does_not_draw_asks_for_no_frame() {
        use crate::harness::{Harness, TestClient, Toplevel};
        fn asks(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> bool {
            crate::backend::take_asks();
            h.draw_self(c, t, 0xff40_4040);
            !crate::backend::take_asks().is_empty()
        }
        let mut h = Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "printer", 200, 100);
        h.settle_animations();
        let windows = h.state.layers.windows;
        assert!(asks(&mut h, &mut c, t));
        (h.state.scene).set_hidden_in(windows, reprisescene::output_rect(&o));
        assert!(!asks(&mut h, &mut c, t), "under the 3D switcher's stack");
        h.state.scene.set_hidden_in(windows, None);
        assert!(asks(&mut h, &mut c, t));
        h.state.set_minimized(t.id, true);
        assert!(!asks(&mut h, &mut c, t), "minimized");
        h.state.set_minimized(t.id, false);
        h.state.step_desktop(crate::desktops::Step::Next, false);
        assert!(!asks(&mut h, &mut c, t), "on another desktop");
    }

    #[test]
    fn a_commit_under_a_glass_framed_window_asks_a_frame_only_for_pixels_its_frame_reads() {
        let config =
            Config::parse("[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n")
                .unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        let o = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let video = h.map_toplevel(&mut c, "video", 200, 100);
        let cover = h.map_toplevel(&mut c, "cover", 400, 300);
        h.draw_opaque(&mut c, cover, 0xff00_0000);
        h.state.move_to(cover.id, 100, 100);
        let (x, y) = h.state.win(cover.id).unwrap().client_origin();
        let g = h.state.win(video.id).unwrap().geom.client;
        h.state.move_to(video.id, x + 8 - g.x, y + 100 - g.y);
        h.run_for(600);
        let mut asks = |argb, damage| {
            crate::backend::take_asks();
            h.draw_part(&mut c, video, argb, damage);
            crate::backend::take_asked_outputs()
        };
        assert_eq!(
            asks(0xff20_2020, (150, 40, 40, 40)),
            [] as [String; 0],
            "pixels far from the cover's frame show nowhere"
        );
        assert_eq!(
            asks(0xff40_4040, (0, 40, 4, 40)),
            [o.name()],
            "pixels beside the cover's frame show in its glass"
        );
    }

    #[test]
    fn a_commit_from_a_window_under_an_opaque_fullscreen_one_asks_for_no_frame() {
        use crate::harness::{Harness, TestClient, Toplevel};
        fn asks(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> bool {
            crate::backend::take_asks();
            h.draw_self(c, t, 0xff40_4040);
            !crate::backend::take_asks().is_empty()
        }
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "printer", 200, 100);
        let f = h.map_toplevel(&mut c, "player", 300, 200);
        h.state.set_fullscreen(f.id, true);
        h.roundtrip(&mut c);
        assert!(
            asks(&mut h, &mut c, t),
            "the fullscreen window draws transparency"
        );
        h.draw_opaque(&mut c, f, 0xff00_0000);
        assert!(
            !asks(&mut h, &mut c, t),
            "under an opaque fullscreen window"
        );
        h.state.set_fullscreen(f.id, false);
        h.roundtrip(&mut c);
        assert!(asks(&mut h, &mut c, t), "the window left fullscreen");
    }

    #[test]
    fn a_commit_under_a_fullscreen_window_faded_by_its_alpha_modifier_asks_a_frame() {
        use crate::harness::{Harness, TestClient, Toplevel};
        use wayland_protocols::wp::alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1;
        fn asks(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> bool {
            crate::backend::take_asks();
            h.draw_self(c, t, 0xff40_4040);
            !crate::backend::take_asks().is_empty()
        }
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "printer", 200, 100);
        let f = h.map_toplevel(&mut c, "player", 300, 200);
        h.state.set_fullscreen(f.id, true);
        h.roundtrip(&mut c);
        h.draw_opaque(&mut c, f, 0xff00_0000);
        assert!(
            !asks(&mut h, &mut c, t),
            "under an opaque fullscreen window"
        );
        let am: WpAlphaModifierV1 = c.bind("wp_alpha_modifier_v1", 1);
        let fs = c.side.shells[f.shell].surface.clone();
        am.get_surface(&fs, &c.qh(), ())
            .set_multiplier(u32::MAX / 2);
        h.draw_opaque(&mut c, f, 0xff00_0000);
        assert!(
            asks(&mut h, &mut c, t),
            "the fullscreen window draws at half alpha"
        );
    }

    #[test]
    fn a_subsurface_destroyed_without_a_commit_asks_a_frame() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "player", 200, 100);
        let (_, sub) = h.map_subsurface(&mut c, t, (10, 10), (50, 50), 0xff00_ff00);
        crate::backend::take_asked_outputs();
        h.roundtrip(&mut c);
        assert!(crate::backend::take_asked_outputs().is_empty());
        sub.destroy();
        h.roundtrip(&mut c);
        assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"]);
    }

    #[test]
    fn a_commit_that_only_changes_the_alpha_multiplier_asks_a_frame() {
        use crate::harness::Harness;
        use wayland_protocols::wp::alpha_modifier::v1::client::wp_alpha_modifier_v1::WpAlphaModifierV1;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "printer", 200, 100);
        let f = h.map_toplevel(&mut c, "player", 300, 200);
        h.state.set_fullscreen(f.id, true);
        h.roundtrip(&mut c);
        h.draw_opaque(&mut c, f, 0xff00_0000);
        let am: WpAlphaModifierV1 = c.bind("wp_alpha_modifier_v1", 1);
        let fs = c.side.shells[f.shell].surface.clone();
        let ams = am.get_surface(&fs, &c.qh(), ());
        h.roundtrip(&mut c);
        let ts = h.state.win(t.id).unwrap().wl_surface().clone();
        assert_eq!(h.state.scene.outputs_showing(&ts), Some(vec![]), "covered");
        crate::backend::take_asks();
        ams.set_multiplier(u32::MAX / 2);
        fs.commit();
        h.roundtrip(&mut c);
        let asked = crate::backend::take_asks();
        assert_eq!(
            h.state.scene.outputs_showing(&ts).map(|v| v.len()),
            Some(1),
            "the fade applied: the window under it shows now"
        );
        assert!(
            !asked.is_empty(),
            "a commit that only fades the fullscreen window to half alpha asks a frame: {asked:?}"
        );
    }

    #[test]
    fn a_commit_on_a_surface_with_no_role_asks_for_no_frame() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let surface = h.bare_client_surface(&mut c);
        crate::backend::take_asks();
        surface.commit();
        surface.commit();
        h.roundtrip(&mut c);
        assert_eq!(crate::backend::take_asks(), vec![]);
    }

    #[test]
    fn a_surface_hears_the_scale_and_turn_of_the_output_it_shows_on() {
        use smithay::output::Scale;
        use smithay::utils::Transform;
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        out.change_current_state(None, Some(Transform::_90), Some(Scale::Integer(2)), None);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "app", 300, 200);
        h.show_frames();
        h.roundtrip(&mut c);
        assert_eq!(c.side.preferred_scales, [2]);
        let turned = smithay::reexports::wayland_server::protocol::wl_output::Transform::_90;
        assert_eq!(c.side.preferred_transforms, [turned as u32]);
    }

    #[test]
    fn a_window_that_goes_leaves_no_surface_entered_on_its_output() {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        // Its `Debug` form is the only way to read the surfaces an output holds as entered.
        let entered = || format!("{out:?}").matches("wl_surface@").count();
        let mut c = h.connect();
        h.map_toplevel(&mut c, "stays", 300, 200);
        h.show_frames();
        h.dispatch();
        let before = entered();
        for exits in [false, true] {
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "goes", 300, 200);
            h.map_subsurface(&mut c, t, (10, 10), (50, 50), 0xff00_ff00);
            h.show_frames();
            h.dispatch();
            assert_eq!(entered(), before + 2, "the window and its subsurface");
            if exits {
                c.hang_up();
            } else {
                c.destroy(t);
                h.roundtrip(&mut c);
            }
            h.run_for(600);
            assert!(h.state.win(t.id).is_none());
            h.show_frames();
            h.dispatch();
            assert_eq!(entered(), before, "client exits: {exits}");
        }
    }

    #[test]
    fn a_cursor_surface_hears_the_scale_of_the_output_under_the_pointer_upright() {
        use smithay::output::Scale;
        use smithay::utils::Transform;
        let mut h = crate::harness::Harness::new();
        let a = h.output("TEST-1", 1024, 768);
        let b = h.output("TEST-2", 1024, 768);
        b.change_current_state(None, Some(Transform::_90), Some(Scale::Integer(2)), None);
        let mut c = h.connect();
        let cursor = h.bare_surface(&mut c);
        let b_at = reprisescene::output_rect(&b).expect("TEST-2's place").loc;
        h.pointer_to(f64::from(b_at.x + 100), f64::from(b_at.y + 100));
        h.state.cursor = CursorImageStatus::Surface(cursor);
        crate::backend::send_frame_callbacks(&mut h.state, &a);
        crate::backend::send_frame_callbacks(&mut h.state, &b);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.preferred_scales,
            [2],
            "only TEST-2 holds the pointer"
        );
        assert_eq!(c.side.preferred_transforms, [] as [u32; 0]);
    }

    #[test]
    fn a_cursor_commit_asks_only_the_outputs_showing_the_cursor() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let b = h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let cursor = h.bare_surface(&mut c);
        assert_eq!(
            h.state.commit_outputs(&cursor, None),
            None,
            "nothing places it"
        );
        h.state.cursor = CursorImageStatus::Surface(cursor.clone());
        assert_eq!(
            h.state.commit_outputs(&cursor, None),
            Some((vec![], false)),
            "no output has drawn the cursor yet"
        );
        let b_at = reprisescene::output_rect(&b).expect("TEST-2's place").loc;
        h.pointer_to(f64::from(b_at.x + 100), f64::from(b_at.y + 100));
        h.state.zoom(crate::magnifier::ZoomStep::In);
        h.state.cursor = CursorImageStatus::Surface(cursor.clone());
        assert_eq!(
            h.state.commit_outputs(&cursor, None),
            Some((vec![b.clone()], false)),
            "a zoom follows it"
        );
        crate::backend::take_asks();
        h.state.redraw_surface(&cursor, Some(&[]));
        assert_eq!(
            crate::backend::take_asks(),
            vec![(b.name(), crate::backend::Ask::Cursor)],
            "a new cursor image changes nothing under glass"
        );
        h.state.cursor = CursorImageStatus::default_named();
        smithay::wayland::compositor::give_role(&cursor, smithay::wayland::seat::CURSOR_IMAGE_ROLE)
            .expect("the cursor role");
        assert_eq!(
            h.state.commit_outputs(&cursor, None),
            Some((vec![], false)),
            "a cursor surface not in use shows nowhere"
        );
    }

    /// A char no loaded face has asks fontconfig, which reads the user's config: with that on a
    /// mount that stopped answering, the text measures without a fallback face.
    #[test]
    fn a_fallback_char_never_waits_on_a_stopped_fontconfig_folder() {
        if !crate::harness::in_child_with_mounts(
            "compositor::tests::a_fallback_char_never_waits_on_a_stopped_fontconfig_folder",
        ) {
            return;
        }
        let conf = reprisexdg::config_home()
            .expect("a config home")
            .join("fontconfig");
        std::fs::create_dir_all(&conf).expect("mkdir");
        // SAFETY: set before fontconfig starts, in a child running this test alone.
        unsafe { std::env::set_var("FONTCONFIG_FILE", conf.join("fonts.conf")) };
        let stopped = crate::harness::StoppedMount::over(&conf);
        let text = reprisekit::text::TextRenderer::load(&Default::default());
        assert!(
            text.measure("\u{4E2D}", false, 11) > 0,
            "the char takes a box"
        );
        drop(stopped);
    }

    /// The session starts with the user's font folder on a mount that stopped answering: the
    /// font scan leaves that folder out and writes no cache.
    #[test]
    fn a_session_starts_with_its_font_folder_on_a_stopped_mount() {
        if !crate::harness::in_child_with_mounts(
            "compositor::tests::a_session_starts_with_its_font_folder_on_a_stopped_mount",
        ) {
            return;
        }
        let fonts = reprisexdg::data_home().expect("a data home").join("fonts");
        std::fs::create_dir_all(&fonts).expect("mkdir");
        // Read directly, or through the system config's include of the user's.
        let conf = reprisexdg::config_home()
            .expect("a config home")
            .join("fontconfig");
        std::fs::create_dir_all(&conf).expect("mkdir");
        let text = format!("<fontconfig><dir>{}</dir></fontconfig>\n", fonts.display());
        std::fs::write(conf.join("fonts.conf"), text).expect("write");
        let stopped = crate::harness::StoppedMount::over(&fonts);
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        assert!(
            !reprisekit::text::families().is_empty(),
            "the system's fonts"
        );
        let cache = reprisexdg::cache_home().expect("a cache home");
        assert!(
            !cache.join("reprise/fonts").exists(),
            "no font cache is written"
        );
        drop(stopped);
    }
}
