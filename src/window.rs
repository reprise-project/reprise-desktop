//! A managed toplevel window: scene nodes, frame, geometry, state.

mod draw;
mod geometry;
mod lifecycle;
mod owners;
mod place;
mod placer;
#[cfg(test)]
mod placer_tests;
pub(crate) mod popups;
mod states;
#[cfg(test)]
pub(crate) mod tests;
pub mod way;

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use reprisebus::tagmark;
use reprisekit::anim::HoverFade;
use reprisekit::classic::frame::{CaptionButton, Chrome, Edges, FrameGeometry, FrameHit};
use reprisekit::frame::band_edges;
use reprisekit::icon::IconSource;
use reprisekit::style::Style;
use reprisescene::{BufferId, RectId, SurfaceId, TreeId};
use smithay::{
    backend::renderer::element::solid::SolidColorBuffer,
    desktop::utils::bbox_from_surface_tree,
    reexports::wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Rectangle, Serial},
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, ToplevelSurface, XdgToplevelSurfaceData},
    },
    xwayland::{X11Surface, xwm::WmWindowType},
};

use crate::compositor::{DeskScene, State};
use crate::glass::Backdrop;
use crate::raster::{Canvas, Rect};
use crate::theme::Metrics;
use crate::windowrules::Want;
use crate::xwayland::Managed;

use draw::ShadowKey;
pub use draw::{FrameBatch, ShadowCache};
pub use geometry::SizeLimits;
pub(crate) use geometry::client_limits;
use geometry::{FAR, client_rect};
pub(crate) use owners::sizeless_owner;
pub use place::{
    CSD_HEADER, Carried, ResizeAnchor, anchored_position, area_client, below_top_bar, beside,
    cascade_from, cascade_position, centre_on, first_configure_size, fit_size, landing,
    rect_below_top_bar, top_right_cascade,
};
pub use reprisekit::raster::keep_inside;
pub use way::Laid;

pub const PROMPT_TAG: &str = "prompt";
pub const HELP_DIALOG_TAG: &str = "help-dialog";
pub const FIXED_DIALOG_TAG: &str = "fixed-dialog";
pub const FILE_DIALOG_TAG: &str = "file-dialog";
pub const DEVICE_PROMPT_TAG: &str = "device-prompt";
/// A floating tool window, such as a toolbar for a canvas: it opens beside its owner ([`beside`]).
pub const TOOL_WINDOW_TAG: &str = "tool-window";
/// A tool window whose owner shows a ribbon in the looks that draw one: it opens clear of that too.
pub const RIBBON_TOOL_TAG: &str = "ribbon-tool-window";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogTag {
    #[default]
    None,
    Prompt,
    Help,
    Fixed,
}

impl DialogTag {
    pub fn from_tag(tag: &str) -> DialogTag {
        match tag {
            PROMPT_TAG => DialogTag::Prompt,
            HELP_DIALOG_TAG => DialogTag::Help,
            FIXED_DIALOG_TAG => DialogTag::Fixed,
            _ => DialogTag::None,
        }
    }
}

/// Owned or fixed-dialog windows get the close box beside the icon; prompt and help dialogs get a
/// dialog caption without icon (help adds the ? box). A fixed-size window has no maximize box. The
/// border resizes only if size hints allow.
pub fn chrome_for(owned: bool, resizable: bool, decorated: bool, tag: DialogTag) -> Chrome {
    let base = match tag {
        DialogTag::Help => Chrome::HELP_DIALOG,
        DialogTag::Prompt => Chrome::PROMPT,
        DialogTag::Fixed => Chrome::DIALOG,
        DialogTag::None if owned => Chrome::DIALOG,
        DialogTag::None if !resizable => Chrome::WINDOWED_DIALOG,
        DialogTag::None => Chrome::WINDOW,
    };
    Chrome { resizable, decorated, ..base }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastFrame {
    /// The frame it restores to: the frame itself unless maximized or fullscreen.
    pub normal: Rect,
    pub maximized: bool,
    pub fullscreen: bool,
    pub focused: bool,
    /// The user's turns at the unmap.
    pub turns: crate::activation::Mark,
    /// The window the keyboard fell to as it left focused; None for none.
    pub heir: Option<WindowId>,
    pub at: std::time::Instant,
}

impl LastFrame {
    /// A map this soon after the unmap is the same window flickering: it keeps its frame without
    /// being planned again, and its focus while the user has not turned since.
    const FLICKER: std::time::Duration = std::time::Duration::from_millis(500);

    pub fn flicker(&self) -> bool {
        self.at.elapsed() < LastFrame::FLICKER
    }

    /// Whether the window, flickering back, takes the keyboard back: it had it, `focused` is still
    /// its heir, and the user only typed into the heir's client `heir_client` since.
    pub fn keeps_focus(
        &self,
        focused: Option<WindowId>,
        turns: &crate::activation::Turns,
        heir_client: Option<&smithay::reexports::wayland_server::backend::ClientId>,
    ) -> bool {
        self.focused && focused == self.heir && turns.only_keys_into(self.turns, heir_client)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(u64);

impl WindowId {
    pub(crate) fn next() -> WindowId {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        WindowId(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// The number a bus peer knows the window by.
    pub fn raw(self) -> u64 {
        self.0
    }
}

pub enum Kind {
    Xdg(ToplevelSurface),
    /// An X11 window shown through Xwayland; made once Xwayland ties a `wl_surface` to it.
    X11(Box<X11Surface>),
}

/// One kind of the peek's sheet: edges in four strips, the plain middle stretched in between.
pub(crate) struct SheetNodes {
    pub(crate) tree: TreeId,
    pub(crate) edges: [BufferId; 4],
    pub(crate) middle: BufferId,
    /// `draw_sheet` drew it, until `unsheet` turns it off.
    pub(crate) drawn: bool,
}

impl SheetNodes {
    pub(crate) fn of(sheet: reprisekit::look::Sheet) -> usize {
        match sheet {
            reprisekit::look::Sheet::Glass => 0,
            reprisekit::look::Sheet::Outline => 1,
        }
    }
}

/// The frame's glass under one of a client's `blur` rects, and the solid it lies over in a
/// picture of the client (`livepreview`), where no backdrop shows through it.
pub struct ClientGlass {
    pub buffer: BufferId,
    pub backing: SolidColorBuffer,
    /// What `buffer`'s canvas was last drawn for.
    drawn: Option<ClientGlassKey>,
    /// How often it was drawn.
    #[cfg(test)]
    draws: u32,
}

/// All that a [`ClientGlass`] canvas shows.
struct ClientGlassKey {
    style: Weak<Style>,
    scale: i32,
    rect: Rect,
    client: (i32, i32),
    active: bool,
    maximized: bool,
}

impl PartialEq for ClientGlassKey {
    fn eq(&self, o: &ClientGlassKey) -> bool {
        self.style.ptr_eq(&o.style)
            && (self.scale, self.rect, self.client) == (o.scale, o.rect, o.client)
            && (self.active, self.maximized) == (o.active, o.maximized)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handle {
    Wl(WlSurface),
    X11(u32),
}

/// A snap's zone as it was asked: a zone outside any snap group follows its output's work area
/// from here, so repeated changes neither drift nor read a size the client has not drawn yet.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapZone {
    pub output: String,
    pub rect: Rect,
    /// `output`'s work area when the zone was asked.
    pub area: Rect,
    /// The zone it was last put at.
    pub put: Rect,
    /// The frame origin `put` gave it, kept inside the work area: the zone holds the window only
    /// while it is there, as any carry or restore that moves it elsewhere leaves the zone behind.
    pub at: (i32, i32),
}

pub struct Window {
    pub id: WindowId,
    /// Order among task buttons with the same anchor: creation order until a drag renumbers it.
    pub seq: u64,
    /// Pinned slots before its task button; `usize::MAX` until a drag moves it.
    pub anchor: usize,
    pub kind: Kind,
    wl: WlSurface,
    /// X11 menu or tooltip (override-redirect): frameless, off the taskbar.
    pub override_redirect: bool,
    /// The client's own icon at its native size; `None` draws the theme's.
    pub icon: Option<IconSource>,
    /// The theme icon name the client set through xdg-toplevel-icon, drawn before `icon`.
    pub icon_name: Option<String>,
    /// `icon` resampled per size; emptied when the icon changes.
    icon_sizes: RefCell<Vec<(i32, Arc<Canvas>)>>,
    pub tree: TreeId,
    /// Shadow, backdrop and frame, below `content`; left out of what glass blurs
    /// (`glass::leave_out`).
    pub chrome: TreeId,
    /// The shadow's eight pieces; shown only under Glass around a restored frame.
    pub shadow: [BufferId; 8],
    shadow_key: Option<ShadowKey>,
    pub backdrop: TreeId,
    glass: Backdrop,
    /// Holds `frame`, so a peek fades the strips as one (`State::pose_peek`).
    pub(crate) frame_tree: TreeId,
    /// The frame as four strips, so a huge client surface never costs a matching raster.
    pub frame: [BufferId; 4],
    /// The peek's glass sheet and outline over the frame strips, so a change of target
    /// cross-fades them ([`SheetNodes::of`]).
    pub(crate) sheets: [SheetNodes; 2],
    /// The client's blur region (`clientglass::region`), client coordinates.
    pub blur: Vec<Rect>,
    blur_ops: crate::clientglass::BlurOps,
    /// The frame's glass under each `blur` rect while Glass draws it.
    client_glass: Vec<ClientGlass>,
    /// Under the client: undrawn, it takes the pointer round a snapped window without our frame.
    pub(crate) grip: RectId,
    /// Client surface tree at the client area's top-left, offset by its window geometry; popups
    /// above.
    pub content: TreeId,
    pub surface: SurfaceId,
    /// Over the surface, under the popups: `dim`'s shade.
    pub dim: RectId,
    pub dim_shade: crate::dim::Shade,
    /// Its client does not answer pings (`State::is_hung`), shown on its title and as a veil.
    pub not_responding: bool,
    popups: Vec<(WlSurface, SurfaceId)>,
    pub x: i32,
    pub y: i32,
    /// `drag_to` moved the tree and `settle_move` has not caught up yet.
    pub move_pending: bool,
    pub client_w: i32,
    pub client_h: i32,
    pub geom: FrameGeometry,
    pub mapped: bool,
    /// Rises with each map, so of two windows the one mapped later has the higher.
    pub map_seq: u64,
    /// Or came up as the next one that may ask during a session end.
    pub mapped_at: Option<std::time::Instant>,
    pub maximized: bool,
    pub minimized: bool,
    /// The last time it was minimized.
    pub minimized_at: Option<std::time::Instant>,
    /// Rolled up to its caption: the frame keeps its width, the client keeps its size and is
    /// neither drawn nor given input (`State::set_shaded`).
    pub shaded: bool,
    /// The client asked for fullscreen: no chrome; its tree sits in `layers.fullscreen` while
    /// it keeps its screen. `maximized` keeps its value underneath.
    pub fullscreen: bool,
    pub saved: Option<Rect>,
    pub saved_fullscreen: Option<Rect>,
    /// The output a maximized window filled before going fullscreen on another one.
    pub fullscreen_from: Option<smithay::output::Output>,
    /// Opened maximized or fullscreen with no normal size known: leaving that state lets the
    /// client pick its size.
    pub own_size: bool,
    /// The size its X11 program gave as the user's: [`State::x11_user_size`], kept as
    /// [`Remembered::asked`].
    ///
    /// [`State::x11_user_size`]: crate::compositor::State::x11_user_size
    /// [`Remembered::asked`]: crate::windowrules::Remembered::asked
    pub asked_size: Option<(i32, i32)>,
    /// Reprise asked it for its client size (a kept frame, a rule, the user's resize or snap) and
    /// it has not taken one of its own since. A program's own size is left out of its kept frame.
    pub sized: bool,
    /// It opened while another window of its process stood at a size that it was given: its own is
    /// left to the program, and is not the app's to remember until someone sizes it.
    pub beside: bool,
    /// It drew another size than the one last asked of it, which a hidden window acks undrawn.
    pub took_own: bool,
    /// Its last normal client size and the `[accessibility] text_size` it took that size at: a
    /// text size change alone resizes no window, so the kept size is stamped with this one. A
    /// layout change's cut is no size of its own ([`way::Way::cut`]).
    pub sized_at: Option<((i32, i32), u32)>,
    /// The frame from before the snap, which maximized and fullscreen leave as it is.
    pub snapped: Option<Rect>,
    /// Where the last Cascade or Tile put it, and the frame kept for its program as if it had
    /// closed just before ([`State::kept_entry`]), until the user sizes it.
    ///
    /// [`State::kept_entry`]: crate::compositor::State::kept_entry
    pub arranged: Option<((i32, i32), Option<crate::windowrules::Remembered>)>,
    /// The zone its last snap asked for ([`SnapZone`]).
    pub zone: Option<SnapZone>,
    /// The place the user gave its frame while a layout change keeps it from there ([`way`]).
    pub way: Option<way::Way>,
    /// The same for `saved`, `saved_fullscreen` and `snapped`, in that order.
    pub restore_ways: [Option<way::Way>; way::RESTORES],
    /// The client size a layout pass last asked for and the work area it asked for it in.
    pub last_ask: Option<((i32, i32), Rect)>,
    /// That ask waits for the client's answer.
    pub ask_open: bool,
    /// The size an X11 scale change configured to keep its size in X pixels: the program's own to
    /// answer, so no pending size. The next size Reprise asks on its own, `State::cut_kept`, or
    /// the end of a move or size it committed in clears it.
    pub x11_kept: Option<(i32, i32)>,
    /// Its frame and client size before that scale change: its next placement reads its commit
    /// against them and takes them, as `State::cut_kept`, `State::ask_size` and a gesture's end do.
    pub x11_unkept: Option<(Rect, (i32, i32))>,
    /// The outputs whose mode an X11 window's program changed, x, y, width and height each in
    /// layout pixels. Full screen on one, it is configured to that size and Xwayland enlarges it.
    pub x11_modes: Vec<[i32; 4]>,
    /// An X11 window mapped before its program set its size hints: `State::fit_hinted` fits it to
    /// them unless snapped. `State::ask_size` or the end of a move or size clears it.
    pub fit_on_hints: bool,
    /// Where it opened before the window that it names as its parent: that one takes it over itself
    /// as it maps, unless it moved.
    pub alone_at: Option<(i32, i32)>,
    /// An X11 window that no rule, window memory or session restore placed as it mapped, and no
    /// person since.
    pub places_itself: bool,
    /// Its program took off its frame or put it back, and has not asked for a place or size since.
    pub reframed: bool,
    /// Its client asked to open maximized before it mapped; the pending state also holds a plan's.
    pub asked_maximized: bool,
    /// Its Wayland client asked to open minimized; an X11 one's request is in its surface.
    pub asked_minimized: bool,
    /// Where its last carry to another output took it from ([`place::Carried`]).
    pub carried: Option<place::Carried>,
    /// Where it was on the computer's own screens while lock mode keeps it on a remote one.
    pub home: Option<crate::console::homes::Home>,
    /// Where it was as it last unmapped; the next map goes back there.
    pub last_frame: Option<LastFrame>,
    pub resize_anchor: Option<ResizeAnchor>,
    pub size_serial: Option<Serial>,
    pub pressed: Option<CaptionButton>,
    pub hot: Option<CaptionButton>,
    pub glow: [HoverFade; 3],
    /// The client draws its own decorations (CSD, or Motif hints drop the frame); no frame is
    /// drawn.
    pub csd: bool,
    /// Frame hidden by the `toggleframe` bind; the client fills the old outer rect.
    pub frameless: bool,
    pub dialog_tag: DialogTag,
    /// Tagged `file-dialog`: opens at and keeps its app's file dialog geometry (`filedlggeom`).
    pub file_dialog: bool,
    /// Tagged `device-prompt`: a prompt a device asked for (`mapfocus::is_prompt_window`).
    pub device_prompt: bool,
    /// Tagged `tool-window` or `ribbon-tool-window`.
    pub tool: bool,
    /// Tagged `ribbon-tool-window`.
    pub under_ribbon: bool,
    /// A tag no caption reads (a sticky note's own name): the window keeps a frame of its own
    /// under it rather than its app's ([`Window::kept_key`]).
    pub place_tag: Option<String>,
    pub modal: bool,
    /// Whether a mapped window Reprise manages is up its parent chain ([`State::owner`]), or it
    /// stands over a dialog (`over_dialog`).
    pub owned: bool,
    /// Stays set: a dialog that closes after its owner leaves its program no place.
    pub had_owner: bool,
    pub on_top: bool,
    /// The argument its program starts again with at session restore (`windowproto`).
    pub reopen: Option<String>,
    /// Its caption leaves out the window icon and the title (`windowproto`).
    pub bare_caption: bool,
    /// A consent prompt ([`crate::mapfocus::is_consent`]), set at map: stacked in
    /// `layers.prompts`, and input from an app's RemoteDesktop session never reaches it.
    pub consent: bool,
    /// May hold a prompt that arms as the keyboard enters it ([`crate::mapfocus::arms_on_enter`]),
    /// set at map and as its tag or parent changes: after a wake it waits for the picture and
    /// hears the keyboard again (`wake`).
    pub prompt: bool,
    /// Its tag says that a password is being typed into it ([`tagmark::PASSWORD`]).
    pub password: bool,
    /// Its program takes it down by itself ([`tagmark::WITHDRAWN`]).
    pub withdrawn: bool,
    /// Its tag says that its program put it up by itself ([`tagmark::UNASKED`]).
    pub unasked: bool,
    /// A prompt, by [`crate::mapfocus::is_prompt_window`] or as a `password` box of a program known
    /// for them: one at a time has the keyboard ([`crate::promptqueue`]). Set with `prompt`.
    pub asks: bool,
    /// It mapped as [`crate::mapfocus::OnMap::Locked`], until the unlock
    /// ([`State::take_opened_locked`]).
    pub opened_locked: bool,
    /// Mapped while another prompt had the keyboard, which has not come to its family since.
    pub waits: bool,
    /// The prompt it left the keyboard with, until it has the keyboard; that one may be gone
    /// ([`State::place_under_prompt`]).
    pub held: Option<WindowId>,
    /// The program the window's tag says it is for.
    pub asked_by: Option<reprisebus::asker::Asker>,
    /// The dialog this window stands over: a Browse... file dialog child's
    /// (`dialogview::browse`), stacked over the dialogs and owned by that dialog.
    pub over_dialog: Option<u64>,
    /// What the frame was last drawn for: its output's scale and subpixel order.
    pub frame_target: reprisekit::raster::Target,
    /// Capabilities last sent; `None` before the first send.
    pub wm_caps: Option<(bool, bool)>,
    pub placement: Option<Want>,
    pub icon_pending: bool,
    pub app_seen: String,
    /// By its title: it takes and leaves no kept frame of its browser.
    pub picture_in_picture: bool,
    pub titles: crate::retitle::WindowTitles,
    /// When it began asking for attention (`attention`); None while it does not.
    pub attention: Option<std::time::Instant>,
    /// Whether an X11 window's client marks it urgent, as last seen.
    pub urgent: bool,
    /// A trusted activation asked before it mapped ([`crate::activation::honoured_at_map`]).
    pub activate_on_map: Option<crate::activation::Ask>,
    /// The launch that let this window take focus at map, returned if it withdraws still focused.
    pub launch: Option<crate::mapfocus::Launch>,
    /// The close last asked from outside it while mapped ([`State::note_close_asked`]).
    pub close_asked: Option<crate::mapfocus::Handover>,
    /// Asked to close while mapped, and no box of its own came up over it since.
    pub may_ask_inside: bool,
    /// It mapped as the box answering a close asked from outside an owner
    /// ([`State::answers_close`]) within [`crate::mapfocus::CLOSE_ANSWER`].
    pub answered_close: bool,
    /// It opened behind the window in use, not one of its own start through Wine, and was not
    /// picked since ([`State::next_in_line`]).
    pub behind: bool,
    /// When it last took the keyboard since it last mapped, in [`crate::taskbar::next_seq`]'s
    /// order; the keyboard falls back to a sticky note only once it has.
    pub keyboard_seq: Option<u64>,
    /// The xkb group last active while it had the keyboard (`[keyboard] layout_per_window`).
    pub layout: Option<u32>,
    /// Set to the current desktop at each map; a dialog goes with its owner.
    pub desktop: usize,
    pub sticky: bool,
    /// A window rule's: nothing idles while it shows full screen ([`crate::idle`]).
    pub keep_awake: bool,
    /// In a tab group showing another window: hidden like a minimized window.
    pub tab_hidden: bool,
    /// The `tab_group` its window rules gave it at map.
    pub tab_group: Option<String>,
    /// Pulled out of its tab group by hand: new windows of its `tab_group`
    /// pass it over until it is in a group again.
    pub tab_pulled_out: bool,
    /// The window of the same client whose tab group it joins at map (reprise-tabs-v1).
    pub tab_leader: Option<WindowId>,
    /// An X11 window's client process by the host pid Xwayland reports (X-Resource), looked up
    /// as the window is tied to its surface; None when the query failed. Never `_NET_WM_PID`.
    pub x11_pid: Option<i32>,
    /// The process `x11_pid` named as the window was tied to its surface.
    pub x11_pidfd: Option<std::os::fd::OwnedFd>,
    /// The Flatpak or snap app its client runs in, an X11 window's as it was tied to its surface;
    /// None on an override-redirect window.
    pub sandbox_app: Option<reprisefs::apps::AppId>,
    /// The startup id an X11 window's program was started with, once it told it
    /// ([`crate::mapfocus::Launch::token`]).
    pub x11_startup: Option<String>,
    /// Its X11 process was found in a sandbox or could not be placed ([`State::x11_from_host`]).
    pub x11_unplaced: bool,
    /// The shadow an X11 client draws inside its window around the frame it shows
    /// (`_GTK_FRAME_EXTENTS`), as it last drew one: maximized or full screen, it draws none.
    pub client_shadow: crate::raster::Insets,
    /// Restored from maximized or full screen to a frame while it had no `client_shadow`: the
    /// first shadow grows the X window around that frame, unless a move, size or snap came first.
    pub bare_restore: bool,
    /// The saved app a restore counted it as at its map when another than its own
    /// ([`crate::session::restored_app`]): its tab and snap slots and restarts go by that id.
    pub restored_as: Option<String>,
    /// Its task button's rank in the row at the last session's save, while a restore brought it
    /// back ([`crate::session::rerank`]); a drag of its button clears it.
    pub restored_rank: Option<usize>,
    /// The entry that names it while its class has none ([`State::name_by_start`]).
    pub started_as: Option<String>,
}

impl Window {
    /// [`Window::x11_pid`] while the process it named at the tie runs.
    pub fn x11_live_pid(&self) -> Option<i32> {
        self.x11_pid
            .filter(|_| (self.x11_pidfd.as_ref()).is_some_and(|fd| !crate::hang::exited(fd)))
    }

    pub fn hidden(&self) -> bool {
        self.minimized || self.tab_hidden
    }

    pub fn frame_rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.geom.total.0, self.geom.total.1)
    }

    /// The app id a restore matches it to its saved window, tab or snap slot by.
    pub fn session_app(&self) -> String {
        self.restored_as.clone().unwrap_or_else(|| self.app())
    }

    /// Frame `r` of this window as it shows, without its [`Window::client_shadow`].
    pub fn shown_frame(&self, r: Rect) -> Rect {
        let s = self.client_shadow;
        Rect::new(
            r.x + s.left,
            r.y + s.top,
            (r.width - s.left - s.right).max(1),
            (r.height - s.top - s.bottom).max(1),
        )
    }

    /// Its frame as it shows now: maximized or full screen, an X11 client draws no shadow in it.
    pub fn visible_frame(&self) -> Rect {
        let r = self.frame_rect();
        if self.maximized || self.fullscreen { r } else { self.shown_frame(r) }
    }

    /// `r` with this window's [`Window::client_shadow`] around it: the room its frame needs to
    /// show inside `r`.
    pub fn with_shadow(&self, r: Rect) -> Rect {
        r.outset(self.client_shadow)
    }

    /// The smallest frame it can show.
    pub fn least_shown(&self) -> (i32, i32) {
        let (min, total, client) = (self.size_limits().min, self.geom.total, self.geom.client);
        let (w, h) = (min.0 + total.0 - client.width, min.1 + total.1 - client.height);
        let r = self.shown_frame(Rect::new(0, 0, w, h));
        (r.width, r.height)
    }

    /// The text size its normal size was taken at ([`Window::sized_at`]), else `now`.
    pub fn sized_text_size(&self, now: u32) -> u32 {
        self.sized_at.map_or(now, |(_, t)| t)
    }

    /// The frame it restores to; a snapped window's is its zone.
    pub fn normal_frame(&self) -> Rect {
        match (self.fullscreen, self.maximized) {
            (true, false) => self.saved_fullscreen,
            (_, true) => self.saved,
            _ => None,
        }
        .unwrap_or_else(|| self.unshaded_frame())
    }

    /// The frame it has in no state and no zone.
    pub fn own_frame(&self) -> Rect {
        self.snapped.unwrap_or_else(|| self.normal_frame())
    }

    /// The frame as it is when rolled down: [`Window::frame_rect`] with the client's height back.
    pub fn unshaded_frame(&self) -> Rect {
        let mut r = self.frame_rect();
        if self.shaded {
            r.height += self.client_h;
        }
        r
    }

    /// The client size of an xdg window's unanswered ask, else its own: a client drawing nothing
    /// under a lock answers only once it draws again. An X11 ask has no serial to tell it pending.
    pub fn asked_client(&self) -> (i32, i32) {
        let own = (self.client_w, self.client_h);
        match self.kind {
            Kind::Xdg(_) => self.pending_size().unwrap_or(own),
            Kind::X11(_) => own,
        }
    }

    /// [`Window::unshaded_frame`] at [`Window::asked_client`]'s size, held at an edge drag's
    /// anchor.
    pub fn asked_frame(&self) -> Rect {
        let mut r = self.unshaded_frame();
        let (w, h) = self.asked_client();
        r.width += w - self.client_w;
        r.height += h - self.client_h;
        if self.size_pending()
            && let Some(a) = &self.resize_anchor
        {
            (r.x, r.y) = anchored_position(a, (r.width, r.height), (r.x, r.y));
        }
        r
    }

    pub fn hit_at(&self, lx: f64, ly: f64, m: &Metrics) -> FrameHit {
        let (x, y) = (lx as i32 - self.x, ly as i32 - self.y);
        match self.geom.hit(x, y, m) {
            // On the grip of a snapped window ([`State::place_grip`]).
            hit @ (FrameHit::Outside | FrameHit::Client) if !self.has_frame() => {
                let (r, f) = (grip_width(m), self.shown_frame(self.frame_rect()));
                let (x, y) = (lx as i32 - f.x + r, ly as i32 - f.y + r);
                match band_edges((f.width + 2 * r, f.height + 2 * r), x, y, r, r) {
                    Edges::NONE => hit,
                    e => FrameHit::Resize(e),
                }
            }
            FrameHit::Resize(_) if self.shaded => FrameHit::Title,
            // A bare caption draws no icon: its place moves and maximizes like the rest.
            FrameHit::Icon if self.bare_caption => FrameHit::Title,
            hit => hit,
        }
    }

    pub fn wl_surface(&self) -> &WlSurface {
        &self.wl
    }

    pub fn xdg(&self) -> Option<&ToplevelSurface> {
        match &self.kind {
            Kind::Xdg(t) => Some(t),
            Kind::X11(_) => None,
        }
    }

    /// As its next configure says.
    pub(crate) fn suspended(&self) -> bool {
        use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
        (self.xdg()).is_some_and(|t| t.with_pending_state(|p| p.states.contains(State::Suspended)))
    }

    /// The serial of the last configure the client acked; None for X11.
    pub fn acked_serial(&self) -> Option<Serial> {
        (self.xdg()).and_then(|t| t.with_cached_state(|s| s.last_acked.as_ref().map(|c| c.serial)))
    }

    /// Whether a size the compositor asked for still waits for the client's answer: an xdg ack,
    /// or for X11, which acks nothing, a commit at the size its window was last configured to.
    pub fn size_pending(&self) -> bool {
        match &self.kind {
            Kind::Xdg(_) => place::size_unacked(self.size_serial, self.acked_serial()),
            Kind::X11(_) => self.x11_configured().is_some(),
        }
    }

    /// The client size a pending ask holds ([`Window::size_pending`]); None when there is none
    /// or the xdg client picks its own.
    pub fn pending_size(&self) -> Option<(i32, i32)> {
        match &self.kind {
            Kind::Xdg(t) if self.size_pending() => {
                t.with_pending_state(|s| s.size).map(|s| (s.w, s.h))
            }
            Kind::Xdg(_) => None,
            Kind::X11(_) => self.x11_configured(),
        }
    }

    /// Whether its client still has the X size a scale change kept ([`Window::x11_kept`]).
    pub fn at_x11_kept(&self) -> bool {
        self.x11_kept == Some((self.client_w, self.client_h))
    }

    /// The size an X11 window was last configured to, while its committed size differs and it is
    /// no [`Window::x11_kept`] size.
    fn x11_configured(&self) -> Option<(i32, i32)> {
        let s = self.x11()?.last_configure().size;
        Some((s.w, s.h))
            .filter(|&c| {
                s.w > 0
                    && s.h > 0
                    && c != (self.client_w, self.client_h)
                    && Some(c) != self.x11_kept
            })
            .filter(|&(w, h)| !self.fullscreen || !self.x11_modes.iter().any(|m| m[2..] == [w, h]))
    }

    pub fn x11(&self) -> Option<&X11Surface> {
        match &self.kind {
            Kind::X11(x) => Some(x.as_ref()),
            Kind::Xdg(_) => None,
        }
    }

    /// The pid an X11 window's client claims (`_NET_WM_PID`): inside its sandbox, or on another
    /// host when forwarded. Only [`Window::x11_pid`] names its process here.
    pub fn claimed_pid(&self) -> Option<i32> {
        i32::try_from(self.x11()?.pid()?).ok()
    }

    /// None for an X11 window; its surfaces belong to Xwayland.
    pub fn wl_client(&self) -> Option<Client> {
        self.xdg().and_then(|t| t.wl_surface().client())
    }

    pub fn title(&self) -> String {
        capped(match &self.kind {
            Kind::Xdg(_) => with_states(self.wl_surface(), |s| {
                s.data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|d| d.lock().ok()?.title.clone())
            })
            .unwrap_or_default(),
            Kind::X11(x) => x.title(),
        })
    }

    /// For its caption, which stays empty without a title; all else shows [`State::window_name`].
    pub fn caption_title(&self) -> String {
        self.mark_hung(self.title())
    }

    /// `name` marked "(Not Responding)" while the window's client does not answer.
    pub fn mark_hung(&self, name: String) -> String {
        match self.not_responding {
            true => reprisekit::tr!("win-not-responding", title = name),
            false => name,
        }
    }

    /// A sticky note: it takes the keyboard by the user's act only ([`crate::mapfocus::NOTE_APP_ID`]).
    pub fn is_note(&self) -> bool {
        self.app_id() == crate::mapfocus::NOTE_APP_ID
    }

    pub fn app_id(&self) -> String {
        match &self.kind {
            Kind::Xdg(_) => {
                let asked = with_states(self.wl_surface(), |s| {
                    s.data_map
                        .get::<XdgToplevelSurfaceData>()
                        .and_then(|d| d.lock().ok()?.app_id.clone())
                });
                capped(asked.unwrap_or_default())
            }
            Kind::X11(x) => x11_app(x),
        }
    }

    /// The app id its names, icon, entry and task button go by. Only for the eye: a permission
    /// question goes by [`Window::stated_app`].
    pub fn entry_app(&self, index: &[reprisefs::apps::AppEntry]) -> String {
        let app = self.stated_app(index);
        match &self.started_as {
            Some(entry) if reprisefs::apps::entry_named(index, &app).is_none() => entry.clone(),
            _ => app,
        }
    }

    /// Its app id. A sandboxed program may state any, so its own counts only for an entry its
    /// sandbox brought.
    pub fn stated_app(&self, index: &[reprisefs::apps::AppEntry]) -> String {
        use reprisefs::apps::{AppId, entry_for_app_id};
        let own = self.app_id();
        let Some(app) = &self.sandbox_app else {
            return own;
        };
        let entry = AppId::new(&own).and_then(|id| entry_for_app_id(index, &id, |_| true));
        match entry.is_some_and(|e| crate::sandbox::brought(app, &e.id)) {
            true => own,
            false => app.to_string(),
        }
    }

    pub fn own_icon(&self, px: i32) -> Option<Arc<Canvas>> {
        let src = self.icon.as_ref()?;
        let mut sizes = self.icon_sizes.borrow_mut();
        if let Some((_, c)) = sizes.iter().find(|(p, _)| *p == px) {
            return Some(c.clone());
        }
        let c = Arc::new(src.to_canvas(px));
        sizes.push((px, c.clone()));
        Some(c)
    }

    pub fn set_icon(&mut self, icon: Option<IconSource>) -> bool {
        if self.icon == icon {
            return false;
        }
        self.icon = icon;
        self.icon_sizes.borrow_mut().clear();
        true
    }

    /// Client size from the xdg geometry (surface size before one is set).
    pub fn client_size(&self) -> (i32, i32) {
        let g = self.geometry();
        (g.size.w, g.size.h)
    }

    fn geometry(&self) -> Rectangle<i32, Logical> {
        let set = with_states(self.wl_surface(), |s| {
            s.cached_state.get::<SurfaceCachedState>().current().geometry
        });
        let g = set
            .filter(|g| g.size.w > 0 && g.size.h > 0)
            .unwrap_or_else(|| bbox_from_surface_tree(self.wl_surface(), (0, 0)));
        client_rect(g)
    }

    /// On its `tiled` sides a surface takes the pointer only inside the frame it shows, subsurfaces
    /// included, so a shadow margin there leaves a neighbour's border alone.
    pub(crate) fn surface_input(&self, tiled: Edges, x11_drag: bool) -> reprisescene::Input {
        // The picture of an X11 program's drag lies under the pointer, over the target. GTK 4 gives
        // it no type, so an untyped window counts while such a drag runs.
        if let Some(x) = self.x11().filter(|_| self.override_redirect)
            && x.window_type().map_or(x11_drag, |kind| kind == WmWindowType::Dnd)
        {
            return reprisescene::Input::Passthrough;
        }
        if tiled == Edges::NONE {
            return reprisescene::Input::All;
        }
        let set = match self.x11() {
            Some(_) => {
                let r = self.shown_frame(Rect::new(0, 0, self.client_w, self.client_h));
                Some(Rectangle::new((r.x, r.y).into(), (r.width, r.height).into()))
            }
            None => with_states(self.wl_surface(), |s| {
                s.cached_state.get::<SurfaceCachedState>().current().geometry
            }),
        };
        let Some(g) = set.filter(|g| g.size.w > 0 && g.size.h > 0).map(client_rect) else {
            return reprisescene::Input::All;
        };
        let cut = |side: Edges, at: i32, open: i32| if tiled.contains(side) { at } else { open };
        let (x0, x1) =
            (cut(Edges::LEFT, g.loc.x, -FAR), cut(Edges::RIGHT, g.loc.x + g.size.w, FAR));
        let (y0, y1) =
            (cut(Edges::TOP, g.loc.y, -FAR), cut(Edges::BOTTOM, g.loc.y + g.size.h, FAR));
        reprisescene::Input::Rect(Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into()))
    }

    /// An xdg toplevel that made no decoration object and either draws a shadow inside its buffer
    /// or asked to map maximized draws its own frame (libadwaita, GTK4 with a header bar).
    /// Maximized, such a client draws no shadow, so its geometry tells nothing.
    pub fn draws_own_frame(&self) -> bool {
        use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
        let maximized = (self.xdg())
            .is_some_and(|t| t.with_pending_state(|s| s.states.contains(State::Maximized)));
        self.would_draw_own_frame(maximized)
    }

    /// [`Window::draws_own_frame`] as it will be at map when the window maps `maximized`.
    fn would_draw_own_frame(&self, maximized: bool) -> bool {
        self.xdg().is_some()
            && !crate::handlers::negotiated(self.wl_surface())
            && (self.geometry_origin() != (0, 0) || maximized)
    }

    /// [`Window::chrome`] as the window maps `maximized`: without the frame when it will be
    /// found drawing its own.
    pub fn opening_chrome(&self, maximized: bool) -> Chrome {
        let own = !self.csd && self.would_draw_own_frame(maximized);
        Chrome { decorated: self.chrome().decorated && !own, ..self.chrome() }
    }

    fn geometry_origin(&self) -> (i32, i32) {
        let g = self.geometry();
        (g.loc.x, g.loc.y)
    }

    pub fn client_origin(&self) -> (i32, i32) {
        (self.x + self.geom.client.x, self.y + self.geom.client.y)
    }

    /// Layout coordinates of the client surface's (0, 0); client surface-local points are relative
    /// to it.
    pub fn surface_origin(&self) -> (i32, i32) {
        let (cx, cy) = self.client_origin();
        let (gx, gy) = self.geometry_origin();
        (cx - gx, cy - gy)
    }

    pub fn size_limits(&self) -> SizeLimits {
        if let Kind::X11(x) = &self.kind {
            // Smithay keeps only the flagged WM_NORMAL_HINTS fields; an unset max is unbounded.
            let min = x.min_size().unwrap_or_default();
            let max = x.max_size().unwrap_or_default();
            return client_limits((min.w, min.h, max.w, max.h));
        }
        let (min, max) = with_states(self.wl_surface(), |s| {
            let mut c = s.cached_state.get::<SurfaceCachedState>();
            let c = c.current();
            (c.min_size, c.max_size)
        });
        client_limits((min.w, min.h, max.w, max.h))
    }

    /// [`Window::size_limits`] for an ask sent with xdg bounds `most`: limits the client declared
    /// under larger bounds go no further than `most` ([`SizeLimits::within`]). An X11 window hears
    /// no bounds and keeps its own.
    pub fn limits_within(&self, most: (i32, i32)) -> SizeLimits {
        self.size_limits().within(most, self.xdg().is_some())
    }

    pub fn handle(&self) -> Handle {
        match &self.kind {
            Kind::Xdg(t) => Handle::Wl(t.wl_surface().clone()),
            Kind::X11(x) => Handle::X11(x.window_id()),
        }
    }

    pub fn parent_handle(&self) -> Option<Handle> {
        match &self.kind {
            Kind::Xdg(t) => (t.parent().map(Handle::Wl))
                .or_else(|| crate::xdgforeign::x11_parent(t.wl_surface()).map(Handle::X11)),
            Kind::X11(x) => x11_parent(x),
        }
    }

    pub fn is_owned(&self) -> bool {
        self.owned
    }

    /// An X11 window of one pixel, X's least, as the one that owns the forms of a Delphi program
    /// under Wine: the first form has its task button until it is minimized.
    pub fn no_size(&self) -> bool {
        (self.x11()).is_some_and(|x| !self.override_redirect && x.geometry().size == (1, 1).into())
    }

    pub fn is_modal(&self) -> bool {
        match &self.kind {
            Kind::Xdg(_) => self.modal,
            Kind::X11(x) => x.is_modal(),
        }
    }

    pub fn skips_taskbar(&self) -> bool {
        match &self.kind {
            Kind::Xdg(_) => matches!(self.dialog_tag, DialogTag::Prompt | DialogTag::Help),
            Kind::X11(x) => {
                self.override_redirect || x.is_skip_taskbar() || self.x11_kind() != Managed::Normal
            }
        }
    }

    pub fn snappable(&self) -> bool {
        self.mapped && !self.fullscreen && !self.tab_hidden && self.can_maximize()
    }

    /// By Super+Down, when neither maximized nor snapped.
    pub fn down_minimizes(&self) -> bool {
        self.mapped && !self.fullscreen && !self.tab_hidden && self.can_minimize()
    }

    /// Whether the title bar offers Minimize, which the window menu and Super+Down follow. An
    /// override-redirect window has no title bar and no task button to come back from.
    pub fn can_minimize(&self) -> bool {
        !self.override_redirect && self.chrome().buttons.has(CaptionButton::Minimize)
    }

    /// Whether the title bar offers Maximize: a resizable window with Minimize.
    pub fn can_maximize(&self) -> bool {
        !self.override_redirect && self.chrome().buttons.has(CaptionButton::Maximize)
    }

    pub fn is_resizable(&self) -> bool {
        self.size_limits().resizable() && !self.no_size()
    }

    pub fn client_glass(&self) -> &[ClientGlass] {
        &self.client_glass
    }

    /// The glass blurring what lies behind the frame, or a sheet.
    #[cfg(test)]
    pub fn frame_glass(&self) -> Option<&crate::glass::Pane> {
        self.glass.pane()
    }

    /// A glass sheet's plain interior.
    #[cfg(test)]
    pub fn sheet_middle(&self) -> BufferId {
        self.sheets[SheetNodes::of(reprisekit::look::Sheet::Glass)].middle
    }

    /// The sheets drawn for a peek, glass first.
    pub fn sheeted(&self) -> impl Iterator<Item = reprisekit::look::Sheet> + '_ {
        use reprisekit::look::Sheet;
        [Sheet::Glass, Sheet::Outline].into_iter().filter(|&s| self.sheets[SheetNodes::of(s)].drawn)
    }

    pub fn has_frame(&self) -> bool {
        self.framed_normally() && !self.fullscreen
    }

    /// Whether the compositor draws the window's frame when it is not full screen.
    fn framed_normally(&self) -> bool {
        !self.csd && !self.override_redirect && !self.frameless
    }

    /// Whether its X11 client takes no typing (WM_HINTS).
    pub fn refuses_input(&self) -> bool {
        use smithay::xwayland::xwm::WmInputModel;
        (self.x11()).is_some_and(|x| x.input_model() == WmInputModel::None)
    }

    /// `Normal` for a Wayland window.
    pub fn x11_kind(&self) -> Managed {
        self.x11().map_or(Managed::Normal, crate::xwayland::managed_kind)
    }

    /// It opens without the keyboard whatever started it, and gets it from the person alone.
    pub fn opens_keyless(&self) -> bool {
        matches!(self.x11_kind(), Managed::Passive | Managed::Dock | Managed::Desktop)
    }

    pub fn wants_focus(&self) -> bool {
        match &self.kind {
            Kind::X11(x) if self.override_redirect => {
                crate::xwayland::override_redirect_wants_focus(x.window_type(), x.input_model())
            }
            _ => true,
        }
    }

    pub fn chrome(&self) -> Chrome {
        chrome_for(self.is_owned(), self.is_resizable(), self.has_frame(), self.dialog_tag)
    }

    /// [`Window::chrome`] as it is out of full screen, around [`Window::normal_frame`].
    pub fn normal_chrome(&self) -> Chrome {
        Chrome { decorated: self.framed_normally(), ..self.chrome() }
    }
}

/// The windows on every desktop, hidden ones too, from the lowest to the highest.
pub(crate) fn stacked<'a>(
    scene: &'a DeskScene,
    windows: &'a [Window],
) -> impl DoubleEndedIterator<Item = &'a Window> {
    (scene.children(scene.root()).iter())
        .filter_map(|&layer| scene.as_tree(layer))
        .flat_map(|layer| scene.children(layer))
        .filter_map(|&tree| windows.iter().find(|w| w.tree.node() == tree))
}

/// How far a frame of ours can be gripped, and a snapped window without one.
pub(crate) fn grip_width(m: &Metrics) -> i32 {
    m.resize_border.max(m.frame_width)
}

/// The parent X11 window `x` names in WM_TRANSIENT_FOR, whether or not Reprise manages it.
pub(crate) fn x11_parent(x: &X11Surface) -> Option<Handle> {
    x.is_transient_for().filter(|&p| p != x11rb::NONE && p != x.window_id()).map(Handle::X11)
}

impl State {
    pub fn win(&self, id: WindowId) -> Option<&Window> {
        self.windows.iter().find(|w| w.id == id)
    }

    pub fn win_mut(&mut self, id: WindowId) -> Option<&mut Window> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    /// The host pid of `w`'s client while its process runs: the Wayland socket's peer, or an
    /// X11 window's [`Window::x11_live_pid`].
    pub fn client_pid(&self, w: WindowId) -> Option<i32> {
        let win = self.win(w)?;
        match &win.kind {
            Kind::Xdg(t) => self.surface_pid(t.wl_surface()),
            Kind::X11(_) => win.x11_live_pid(),
        }
    }

    /// [`State::client_pid`], also once the process exited and its number is free.
    pub fn connected_pid(&self, w: WindowId) -> Option<i32> {
        let win = self.win(w)?;
        match &win.kind {
            Kind::Xdg(t) => {
                let client = t.wl_surface().client()?;
                match client.get_data::<crate::compositor::ClientState>() {
                    Some(d) => d.connected_pid(),
                    None => self.pid_of_client(&client.id()),
                }
            }
            Kind::X11(_) => win.x11_pid,
        }
    }

    /// [`crate::taskbar::task_title`]; empty for a window that is gone.
    pub fn window_name(&self, w: WindowId) -> String {
        let title = |x| crate::taskbar::task_title(&self.app_index, &self.windows, x);
        self.win(w).map(title).unwrap_or_default()
    }

    /// The process a window's prompt rights ([`crate::mapfocus::is_prompt`]) are judged by: its
    /// Wayland client's socket peer, outside any sandbox. An X11 window's pid is a property its
    /// client sets, so an X11 window has none.
    pub fn prompt_pid(&self, w: WindowId) -> Option<i32> {
        let Kind::Xdg(t) = &self.win(w)?.kind else {
            return None;
        };
        let surface = t.wl_surface();
        if crate::sandbox::client_sandboxed(&surface.client()?) {
            return None;
        }
        self.surface_pid(surface)
    }

    /// The process of the Wayland client owning `surface`.
    pub fn surface_pid(&self, surface: &WlSurface) -> Option<i32> {
        self.pid_of_client(&surface.client()?.id())
    }

    /// The process of Wayland client `id` while it runs ([`ClientState::peer_pid`]); the socket's
    /// peer for Xwayland and Reprise's own connections, which carry no `ClientState`.
    ///
    /// [`ClientState::peer_pid`]: crate::compositor::ClientState::peer_pid
    pub fn pid_of_client(
        &self,
        id: &smithay::reexports::wayland_server::backend::ClientId,
    ) -> Option<i32> {
        let handle = self.dh.backend_handle();
        if let Ok(data) = handle.get_client_data(id.clone())
            && let Some(d) = data.downcast_ref::<crate::compositor::ClientState>()
        {
            return d.peer_pid();
        }
        let pid = handle.get_client_credentials(id.clone()).ok()?.pid;
        (pid > 0).then_some(pid)
    }

    pub fn window_for_surface(&self, root: &WlSurface) -> Option<WindowId> {
        self.windows.iter().find(|w| w.wl_surface() == root).map(|w| w.id)
    }

    pub fn set_tag(&mut self, w: WindowId, tag: &str) {
        if tag == tagmark::WITHDRAWN {
            if let Some(win) = self.win_mut(w) {
                win.withdrawn = true;
            }
            return;
        }
        // The marks stand last, behind the asker.
        let (tag, password) = tagmark::PASSWORD.split(tag);
        let (tag, unasked) = tagmark::UNASKED.split(tag);
        let (tag, asked_by) = reprisebus::asker::Asker::split(tag);
        let file_dialog = tag == FILE_DIALOG_TAG;
        let device_prompt = tag == DEVICE_PROMPT_TAG;
        let under_ribbon = tag == RIBBON_TOOL_TAG;
        let tool = under_ribbon || tag == TOOL_WINDOW_TAG;
        let place = (!file_dialog
            && !device_prompt
            && !tool
            && !tag.is_empty()
            && DialogTag::from_tag(tag) == DialogTag::None)
            .then(|| capped(tag.to_string()));
        // A device prompt is a dialog, so it wears a fixed dialog's caption.
        let tag = match device_prompt {
            true => DialogTag::Fixed,
            false => DialogTag::from_tag(tag),
        };
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let retagged = std::mem::replace(&mut win.device_prompt, device_prompt) != device_prompt
            || win.password != password;
        win.password = password;
        win.unasked = unasked;
        win.tool = tool;
        win.under_ribbon = under_ribbon;
        win.asked_by = asked_by;
        if retagged {
            self.refresh_prompt(w);
        }
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let replan = std::mem::replace(&mut win.file_dialog, file_dialog) != file_dialog;
        if std::mem::replace(&mut win.place_tag, place.clone()) != place || replan {
            self.replan_unmapped(w);
        }
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if std::mem::replace(&mut win.dialog_tag, tag) != tag {
            self.refresh_prompt(w);
            self.ownership_changed(w);
        }
    }

    /// Decide `w`'s [`Window::prompt`] and [`Window::asks`] from its process, tag and parent.
    pub(crate) fn refresh_prompt(&mut self, w: WindowId) {
        let pid = self.prompt_pid(w);
        let tagged = self.win(w).is_some_and(|x| x.device_prompt);
        let dialog = (self.win(w))
            .is_some_and(|x| x.parent_handle().is_some() || x.dialog_tag != DialogTag::None);
        let password = self.win(w).is_some_and(|x| x.password);
        let asks = pid.is_some_and(|pid| {
            crate::mapfocus::is_prompt_window(pid, tagged)
                || password && crate::mapfocus::asks_passwords(pid)
        });
        let prompt =
            asks || pid.is_some_and(|pid| crate::mapfocus::arms_on_enter(pid, tagged, dialog));
        if let Some(win) = self.win_mut(w) {
            win.prompt = prompt;
            let asked = std::mem::replace(&mut win.asks, asks);
            // Its password is on its way: a password box that needs may open over it.
            if asked && !asks {
                win.waits = false;
                self.keyring_grant.forget(w);
                if self.focused == Some(w) {
                    self.marked_come_after(w);
                }
            }
            self.toplevels.dirty |= asked != asks;
        }
    }
}

/// The most chars of a client's title or app id Reprise reads: text is measured char by char.
const NAME_CAP: usize = 1024;

/// The class, else the instance.
pub(crate) fn x11_app(x: &X11Surface) -> String {
    let class = x.class();
    capped(if class.is_empty() { x.instance() } else { class })
}

fn capped(mut name: String) -> String {
    if let Some((end, _)) = name.char_indices().nth(NAME_CAP) {
        name.truncate(end);
    }
    name
}
