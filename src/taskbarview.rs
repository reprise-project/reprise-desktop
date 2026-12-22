use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::Arc,
    time::Duration,
};

use reprisekit::{
    anim::{HoverFade, Tween},
    icontheme::IconCache,
    style::TaskGlow,
};
use reprisescene::{BufferId, NodeId, TreeId};
use smithay::{
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
};

use crate::{
    barplace::BarPlacement,
    compositor::{DeskScene, SceneOwner, State},
    glass::Backdrop,
    raster::{Canvas, Rect},
    taskbar::{
        Bands, PagerButton, Place, TaskKey, TaskbarCounts, TaskbarHit, TaskbarLayout, TaskbarShape,
        TaskbarState,
    },
    taskslide,
    theme::{Color, Metrics},
    window::WindowId,
};

mod access;
mod draw;
mod pointer;

const DRAG_PX: f64 = 4.0;

const SPOT_TICK: Duration = Duration::from_millis(16);

pub struct BarShared {
    pub locked: bool,
    pub bands: Bands,
    pub quick_shown: bool,
    quick_moved: bool,
    quick_ghost: Option<BufferId>,
    /// The task rows' places when the held task button began a row drag.
    row_before: RowPlaces,
    pub(crate) outline: Option<(TreeId, Rect)>,
    /// A size drag's live `[taskbar]` (`side_width`, `rows`).
    pub(crate) size_drag: Option<(i32, i32)>,
    spot_timer: Option<smithay::reexports::calloop::RegistrationToken>,
    pub(crate) reveal_idle: Vec<(TreeId, smithay::reexports::calloop::RegistrationToken)>,
    pub(crate) tray_pointer: Option<TreeId>,
    pub keys: Option<crate::barkeys::BarKeys>,
    /// Open `hold_taskbars` scopes, and whether a `redraw_taskbars` inside one is owed.
    held: u32,
    owed: bool,
    /// The tray's own cells as last drawn, by cell and px: a redraw drawing one the same keeps it,
    /// so the bar sees no change.
    pub(crate) builtin_icons: Vec<(
        crate::tray::builtin::Builtin,
        i32,
        Arc<reprisekit::icon::TrayIcon>,
    )>,
    pub(crate) pin_apps: crate::taskbar::PinApps,
}

impl BarShared {
    pub fn from_persisted(p: &crate::state::Persisted) -> BarShared {
        let mut shared = BarShared {
            locked: true,
            bands: Bands::default(),
            quick_shown: true,
            quick_moved: false,
            quick_ghost: None,
            row_before: RowPlaces::default(),
            outline: None,
            size_drag: None,
            spot_timer: None,
            reveal_idle: Vec::new(),
            tray_pointer: None,
            keys: None,
            held: 0,
            owed: false,
            builtin_icons: Vec::new(),
            pin_apps: Default::default(),
        };
        shared.take_saved(p);
        shared
    }

    /// The bar's keys of the state file: locked, the bands and whether Quick Launch shows.
    pub fn take_saved(&mut self, p: &crate::state::Persisted) {
        self.locked = p.taskbar_locked.unwrap_or(true);
        self.bands = p.bands;
        self.quick_shown = p.quicklaunch_shown.unwrap_or(true);
    }
}

pub struct TaskWindows {
    windows: Vec<WindowId>,
    apps: Vec<String>,
    places: Vec<Place>,
    dialogs: Vec<TaskDialog>,
    pager: Vec<PagerButton>,
}

struct TaskDialog {
    id: u64,
    place: Place,
    title: String,
    icon: Option<String>,
    active: bool,
}

/// Under `[taskbar] per_monitor_buttons`, the screens showing a bar with their boxes, while there
/// are two or more; [`crate::taskbar::screen_of`] picks each button's.
type Screens = Vec<(Output, Rect)>;

impl TaskWindows {
    /// The task buttons the bar on `output` shows: all of them, or with `screens` those on its own.
    pub fn gather(state: &State, screens: Option<&Screens>, output: &Output) -> TaskWindows {
        let here = |r: Rect| screens.is_none_or(|s| task_screen(s, r) == Some(output));
        let windows: Vec<WindowId> = (state.task_windows().into_iter())
            .filter(|&w| state.win(w).is_some_and(|x| here(x.frame_rect())))
            .collect();
        let apps = windows
            .iter()
            .filter_map(|&w| state.win(w))
            .map(|w| w.app_id())
            .collect();
        let places = windows
            .iter()
            .filter_map(|&w| state.win(w))
            .map(|w| Place {
                anchor: w.anchor,
                seq: w.seq,
            })
            .collect();
        let top = state.active_dialog_id();
        let dialogs = state
            .dialogs
            .views
            .iter()
            .filter(|v| v.dialog.on_taskbar() && here(v.rect()))
            .map(|v| TaskDialog {
                id: v.id,
                place: Place {
                    anchor: v.anchor,
                    seq: v.seq,
                },
                title: v.dialog.title.clone(),
                icon: v.dialog.icon.clone(),
                active: top == Some(v.id),
            })
            .collect();
        TaskWindows {
            windows,
            apps,
            places,
            dialogs,
            pager: state.pager_buttons(),
        }
    }
}

fn task_screen(screens: &Screens, r: Rect) -> Option<&Output> {
    let boxes: Vec<Rect> = screens.iter().map(|(_, b)| *b).collect();
    crate::taskbar::screen_of(&boxes, r).map(|i| &screens[i].0)
}

struct StartMix {
    dark: (Canvas, Option<Canvas>),
    lit: (Canvas, Option<Canvas>),
    held: bool,
    target: reprisekit::raster::Target,
    changed: Rect,
    /// What `lit` was drawn from; `dark` differs only in `start_hot`.
    state: TaskbarState,
    layout: TaskbarLayout,
}

/// What the picture in a bar's buffer was drawn from, and its orb's own picture.
pub(crate) struct DrawnBar {
    pub(crate) state: TaskbarState,
    pub(crate) layout: TaskbarLayout,
    pub(crate) target: reprisekit::raster::Target,
    pub(crate) orb: Option<Canvas>,
}

pub struct Bar {
    pub output: Output,
    pub tree: TreeId,
    glass_tree: TreeId,
    glass: Backdrop,
    buffer: BufferId,
    /// `place_bar` cuts its source box by this: a Start fade frame keeps its
    /// cached pictures' scale, and a slide frame may precede the redraw.
    buffer_scale: i32,
    start_above: BufferId,
    orb_tree: TreeId,
    pub(crate) orb_up: Option<bool>,
    pub layout: TaskbarLayout,
    /// The task row's slots as shown; `shown` maps them back to their stored order.
    pub slots: Vec<crate::taskbar::Slot<WindowId>>,
    pub shown: crate::taskbar::Shown,
    pub start_pressed: bool,
    quick_hot: Option<usize>,
    pub quick_pressed: Option<usize>,
    pager_hot: Option<usize>,
    /// The pager number a held task button would drop its windows on.
    pager_drop: Option<usize>,
    start_hot: bool,
    pub start_glow: HoverFade,
    start_mix: Option<StartMix>,
    /// The bar as last drawn, so a redraw on the same layout draws again only the cells that
    /// changed.
    pub(crate) drawn: Option<DrawnBar>,
    /// Drawn over opaque glass: its output shows a maximized window ([`crate::opaquebar`]).
    pub(crate) opaque: bool,
    /// By key, so a button closing under the pointer lights no neighbour that
    /// slides into its place.
    pub(crate) task_hot: Option<TaskKey<WindowId>>,
    task_held: Option<usize>,
    /// Logical px from the button's left edge.
    task_hot_x: Option<i32>,
    /// The hot button's spot strength, rising from 0 as the pointer enters it.
    spot_fade: Tween,
    /// The last draw drew the spot part-faded, so the tick draws it again.
    spot_fading: bool,
    task_hot_x_drawn: Option<i32>,
    show_desktop_hot: bool,
    /// The » cell under the pointer: the task row's (More) or Quick Launch's (QuickMore).
    more_hot: Option<TaskbarHit>,
    pub(crate) chevron_hot: bool,
    pub chevron_held: bool,
    pub task_slides: Vec<(taskslide::Key, reprisekit::anim::Slide)>,
    pub task_float: Option<(taskslide::Key, reprisekit::anim::Slide)>,
    pub task_float_drawn: Option<i32>,
    /// Buttons new to the row fading in, by key.
    pub task_fades: Vec<(taskslide::Key, reprisekit::anim::Tween)>,
    pub task_ghosts: Vec<taskslide::Ghost>,
    pub task_row_source: taskslide::RowSource,
    quick_drop: Option<usize>,
    /// A tray icon dragged along this bar's row (`tray::drag`).
    pub tray_drag: Option<reprisekit::taskbar::TrayDrag>,
    /// A release now would hide the dragged tray icon (`tray::drag::hides`): the ^ cell or arrow
    /// draws held.
    pub tray_drop_hides: bool,
    pub tray_open: bool,
    pub tray_reveal: reprisekit::anim::Slide,
    pub tray_reveal_drawn: i32,
    #[cfg(test)]
    pub draws: usize,
    /// Per redraw over a kept bar picture, the part it drew again; None for none.
    #[cfg(test)]
    pub drawn_parts: Vec<Option<Rect>>,
}

impl Bar {
    /// Drops the kept picture and a Start glow's pictures, so the next draw starts afresh.
    pub(crate) fn drop_picture(&mut self) {
        self.drawn = None;
        self.start_mix = None;
    }

    /// The parts held down and the parts lit under the pointer, for [`crate::inputdump`].
    pub(crate) fn input_parts(&self) -> String {
        format!(
            "held start={} quick={:?} task={:?} chevron={} tray_drag={}; \
             hot start={} quick={:?} task={:?} pager={:?} show_desktop={} more={:?} chevron={}",
            self.start_pressed,
            self.quick_pressed,
            self.task_held,
            self.chevron_held,
            self.tray_drag.is_some(),
            self.start_hot,
            self.quick_hot,
            self.task_hot,
            self.pager_hot,
            self.show_desktop_hot,
            self.more_hot,
            self.chevron_hot,
        )
    }

    /// The layout and state the bar's picture was drawn from, and its scale; while Start's glow
    /// fades, the picture's Start cell is between its lit and unlit ones.
    pub(crate) fn last_drawn(&self) -> Option<(&TaskbarLayout, &TaskbarState, i32)> {
        if let Some(d) = &self.drawn {
            return Some((&d.layout, &d.state, d.target.scale()));
        }
        (self.start_mix.as_ref()).map(|m| (&m.layout, &m.state, m.target.scale()))
    }

    /// A copy of the picture the bar's buffer shows, in device pixels.
    pub(crate) fn picture(&self, scene: &DeskScene) -> Option<Canvas> {
        let (layout, ..) = self.last_drawn()?;
        let pixels = scene.buffer_canvas(self.buffer)?;
        let (w, h) = (layout.width as u32, layout.height as u32);
        (pixels.len() == (w * h) as usize).then(|| Canvas::from_pixels(w, h, pixels))
    }
}

fn empty_layout() -> TaskbarLayout {
    TaskbarLayout::compute(
        &Metrics::default(),
        &TaskbarShape::CLASSIC,
        1,
        true,
        TaskbarCounts::default(),
        0,
    )
}

fn stands_over_menu(l: &TaskbarLayout, held: bool, covered: bool) -> bool {
    !covered && l.start_orb(held) != l.start_above
}

fn to_next_minute() -> Duration {
    let tm = reprisefs::locale::localtime(crate::taskbar::clock_now());
    Duration::from_millis(((60 - tm.tm_sec.clamp(0, 60)) * 1000 + 100) as u64)
}

/// The Quick Launch buttons, seeding the folder on a first login; an order file the folder lacks
/// is written from the seed or the state file's older `legacy` order, read only then (None when
/// the state file was not read or holds none, which writes nothing). Err when the folder or its
/// order file is there and does not read.
pub fn load_quicklaunch(
    config: &crate::config::Config,
    legacy: impl FnOnce() -> Option<Vec<String>>,
) -> std::io::Result<crate::quicklaunch::Scan> {
    use std::io::ErrorKind::NotFound;
    let Some(dir) = reprisefs::quicklaunch::dir() else {
        return Ok(Default::default());
    };
    let seeded = match std::fs::metadata(&dir) {
        Err(e) if e.kind() == NotFound => crate::quicklaunch::seed(&dir, &config.quicklaunch),
        found => found.map(|_| None)?,
    };
    let stored = crate::quicklaunch::try_read_order(&dir)?;
    let order = seeded.or(stored.clone()).or_else(legacy);
    let mut scan = match crate::quicklaunch::try_scan(&dir, &config.terminal) {
        Err(e) if e.kind() == NotFound => Default::default(),
        scanned => scanned?,
    };
    let unknown = order.is_none();
    let order = order.unwrap_or_default();
    reprisefs::quicklaunch::apply_order(&mut scan.items, &order, |q| &q.file);
    if stored.is_none()
        && !unknown
        && let Err(e) = reprisefs::quicklaunch::write_order(&dir, &order)
    {
        log::warn!("quicklaunch: could not write the order: {e}");
    }
    Ok(scan)
}

pub(crate) fn app_icon(
    icons: &mut IconCache,
    index: &[reprisefs::apps::AppEntry],
    app_id: &str,
    px: i32,
) -> Option<Arc<Canvas>> {
    app_icon_waiting(icons, index, app_id, px).0
}

/// [`app_icon`], with the icon file or theme name it waits on when that is not ready at `px`.
pub(crate) fn app_icon_waiting(
    icons: &mut IconCache,
    index: &[reprisefs::apps::AppEntry],
    app_id: &str,
    px: i32,
) -> (Option<Arc<Canvas>>, Option<String>) {
    let Some(name) = app_icon_name(icons, index, app_id, px) else {
        return (None, None);
    };
    match icons.get_unread(name, px) {
        Some(icon) => (icon, None),
        None => (
            crate::icon::stand_in(icons, name, px),
            Some(name.to_string()),
        ),
    }
}

/// The theme icon name or icon file [`app_icon`] draws for `app_id`.
pub(crate) fn app_icon_name<'a>(
    icons: &mut IconCache,
    index: &'a [reprisefs::apps::AppEntry],
    app_id: &'a str,
    px: i32,
) -> Option<&'a str> {
    if app_id.is_empty() {
        return None;
    }
    // The app id is a client-chosen string used as a theme icon name; one
    // with a path separator would be taken for a file path, so it only
    // ever goes through the `.desktop` match below.
    if !app_id.contains('/') && icons.get_unread(app_id, px) != Some(None) {
        return Some(app_id);
    }
    reprisefs::apps::AppId::new(app_id).and_then(|a| reprisefs::apps::icon_for_app_id(index, &a))
}

/// What orders the task rows of every desktop: the Quick Launch items' files in order, the anchor
/// and seq of every window and dialog (see `anchor_units`), and each window's `restored_rank`.
#[derive(Default)]
struct RowPlaces {
    pins: Vec<String>,
    windows: Vec<(WindowId, usize, u64, Option<usize>)>,
    dialogs: Vec<(u64, usize, u64)>,
}

/// An unpinned unit of the task row to anchor: its windows, its dialog's id and its new anchor.
pub(crate) type Anchored = (Vec<WindowId>, Option<u64>, usize);

/// The windows and dialog behind each of `anchors`' button ranges in `bar`'s stored row as last drawn, with
/// their anchors; a window or dialog may have closed since.
fn anchored(bar: &Bar, anchors: &[(std::ops::Range<usize>, usize)]) -> Vec<Anchored> {
    let stored = bar.shown.order(&bar.slots);
    anchors
        .iter()
        .map(|(u, anchor)| {
            let wins = (u.clone().filter_map(|b| stored.get(b)))
                .flat_map(|s| &s.windows)
                .copied()
                .collect();
            (wins, stored.get(u.start).and_then(|s| s.dialog), *anchor)
        })
        .collect()
}

/// A Quick Launch item's or pin's icon `name` at `px` ([`crate::quicklaunch::icon_names`]), its
/// file never read on the loop.
pub(crate) fn quick_icon(
    icons: &mut IconCache,
    name: Option<&str>,
    px: i32,
) -> Option<Arc<Canvas>> {
    crate::icon::unread_first(icons, crate::quicklaunch::icon_names(name), px)
}

const GLOW_KEEP: usize = 256;

type GlowKey = (usize, u32, u32, u64);

type GlowKept = (HashMap<GlowKey, (Option<Color>, u64)>, u64);

pub(crate) fn glow_colour(glow: TaskGlow, icon: &Canvas) -> Option<Color> {
    thread_local! {
        static KEPT: RefCell<GlowKept> = RefCell::new((HashMap::new(), 0));
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    icon.pixels.hash(&mut h);
    let key = (glow.colour as usize, icon.width, icon.height, h.finish());
    KEPT.with_borrow_mut(|(kept, tick)| {
        *tick += 1;
        if let Some((c, used)) = kept.get_mut(&key) {
            *used = *tick;
            return *c;
        }
        if kept.len() >= GLOW_KEEP {
            let oldest = kept
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| *k);
            if let Some(k) = oldest {
                kept.remove(&k);
            }
        }
        let c = (glow.colour)(icon);
        kept.insert(key, (c, *tick));
        c
    })
}

impl State {
    /// The windows with a task button on the current desktop ([`State::has_task_button`]).
    pub fn task_windows(&self) -> Vec<WindowId> {
        self.windows
            .iter()
            .filter(|w| self.has_task_button(w) && self.on_current_desktop(w.id))
            .map(|w| w.id)
            .collect()
    }

    /// Whether `w` has a task button on its desktop: mapped, not owned by another, and not a
    /// message box or help dialog unless minimized or its program shows no other task button,
    /// so a program whose only windows are boxes or sheets can still be brought up. The modal
    /// prompt of a desktop delete job (Confirm File Delete for Delete or a drop on the Recycle
    /// Bin) asks for the desktop and gets none; the job's progress window, a prompt that gates
    /// nothing, keeps its button.
    pub fn has_task_button(&self, w: &crate::window::Window) -> bool {
        use smithay::reexports::wayland_server::Resource;
        let lone_box = w.dialog_tag == crate::window::DialogTag::Prompt && w.is_modal();
        if !w.minimized && lone_box && self.delete_job_window(w.id) {
            return false;
        }
        let listed = |x: &crate::window::Window| {
            x.mapped && !x.is_owned() && (x.minimized || !x.skips_taskbar())
        };
        if listed(w) {
            return true;
        }
        let client = w.wl_surface().client();
        w.mapped
            && !w.is_owned()
            && w.xdg().is_some()
            && !(self.windows.iter())
                .any(|x| x.id != w.id && listed(x) && x.wl_surface().client() == client)
    }

    /// The window whose task button is active: the focused window, or for a focused window with
    /// no button of its own (a box), the nearest one up its owner chain with a button. None while
    /// that window is minimized.
    pub fn active_task_window(&self) -> Option<WindowId> {
        let mut at = self.focused?;
        // A parent cycle ends after one lap of the window list.
        for _ in 0..=self.windows.len() {
            let win = self.win(at)?;
            if self.has_task_button(win) {
                return (!win.minimized).then_some(at);
            }
            at = self.parent_window(at)?;
        }
        None
    }

    /// Where `w`'s task button shows (layout coordinates), on the bar of `w`'s screen, or on any
    /// bar for a screen without one: the » cell when the button waits behind it. None when that
    /// bar is hidden or has no button for it.
    pub fn task_button_rect(&self, w: WindowId) -> Option<Rect> {
        let home = self.window_output(w);
        match (self.bars.iter()).find(|b| Some(&b.output) == home) {
            Some(bar) => self.bar_button_rect(bar, w),
            None => (self.bars.iter()).find_map(|bar| self.bar_button_rect(bar, w)),
        }
    }

    fn bar_button_rect(&self, bar: &Bar, w: WindowId) -> Option<Rect> {
        if self.bar_hide.drawn(&bar.output) > 0.0 || !self.scene.enabled(bar.tree) {
            return None;
        }
        let i = bar.slots.iter().position(|s| s.windows.contains(&w))?;
        // An active button swapped in from behind the » goes back there once it is not active.
        let n = bar.layout.tasks.len();
        let r = match i < n && bar.shown.slot(i) < n {
            true => bar.layout.tasks[i],
            false => bar.layout.more?,
        };
        let at = self.bar_drawn(&bar.output).shown;
        Some(Rect::new(at.x + r.x, at.y + r.y, r.width, r.height))
    }

    fn task_screens(&self) -> Option<Screens> {
        if !self.config.taskbar.per_monitor_buttons {
            return None;
        }
        let screens: Screens = (self.bars.iter())
            .map(|b| (b.output.clone(), self.layout_box(Some(&b.output))))
            .filter(|(_, r)| r.width > 0 && r.height > 0)
            .collect();
        (screens.len() > 1).then_some(screens)
    }

    /// Redraw the bars when `w`'s task button is not on its screen's bar alone (per-monitor
    /// buttons), after a move or resize.
    pub fn follow_task_screen(&mut self, w: WindowId) {
        let listed =
            (self.win(w)).filter(|x| self.has_task_button(x) && self.on_current_desktop(w));
        if let Some(r) = listed.map(|x| x.frame_rect()) {
            self.rehome_task(r, |s| s.windows.contains(&w));
        }
    }

    /// [`State::follow_task_screen`] for dialog `id`.
    pub fn follow_dialog_screen(&mut self, id: u64) {
        let v = (self.dialogs.views.iter()).find(|v| v.id == id && v.dialog.on_taskbar());
        if let Some(r) = v.map(|v| v.rect()) {
            self.rehome_task(r, |s| s.dialog == Some(id));
        }
    }

    fn rehome_task(&mut self, r: Rect, held: impl Fn(&crate::taskbar::Slot<WindowId>) -> bool) {
        let Some(screens) = self.task_screens() else {
            return;
        };
        let home = task_screen(&screens, r);
        let stale =
            (self.bars.iter()).any(|b| (home == Some(&b.output)) != b.slots.iter().any(&held));
        if stale {
            self.redraw_taskbars();
        }
    }

    /// One taskbar per output that [`State::has_bar`]; the login screen has none.
    pub fn sync_bars(&mut self) {
        let outputs = if self.host == crate::compositor::Host::Greeter {
            Vec::new()
        } else {
            (self.own_outputs().into_iter())
                .filter(|o| self.has_bar(o))
                .collect()
        };
        let (kept, gone): (Vec<Bar>, Vec<Bar>) = std::mem::take(&mut self.bars)
            .into_iter()
            .partition(|b| outputs.contains(&b.output));
        self.bars = kept;
        // A gone bar's Show desktop peek has nothing to leave onto.
        if gone.iter().any(|b| b.show_desktop_hot) {
            crate::peek::leave(self);
        }
        if (self.bar_shared.keys).is_some_and(|k| gone.iter().any(|b| b.tree == k.bar)) {
            self.leave_bar_keys();
        }
        for bar in gone {
            self.scene.destroy(bar.tree);
            self.scene.destroy(bar.orb_tree);
        }
        for out in outputs {
            if !self.bars.iter().any(|b| b.output == out) {
                let bar = self.new_bar(out);
                self.bars.push(bar);
            }
        }
        if !self.bars.is_empty() {
            self.arm_clock();
        }
        self.redraw_taskbars();
    }

    fn new_bar(&mut self, output: Output) -> Bar {
        let scene = &mut self.scene;
        let tree = scene.tree_create(self.layers.taskbar);
        scene.set_data(tree, Some(SceneOwner::Taskbar(tree)));
        crate::glass::leave_out(scene, tree);
        // Before the buffer, so it lies beneath it.
        let glass_tree = scene.tree_create(tree);
        let buffer = scene.buffer_create(tree);
        let start_above = scene.buffer_create(tree);
        scene.set_enabled(start_above, false);
        let orb_tree = scene.tree_create(self.layers.start_orb);
        scene.set_data(orb_tree, Some(SceneOwner::Taskbar(tree)));
        crate::glass::leave_out(scene, orb_tree);
        scene.set_enabled(orb_tree, false);
        Bar {
            output,
            tree,
            glass_tree,
            glass: Backdrop::new(&self.glass),
            buffer,
            buffer_scale: 1,
            start_above,
            orb_tree,
            orb_up: None,
            layout: empty_layout(),
            slots: Vec::new(),
            shown: Default::default(),
            start_pressed: false,
            quick_hot: None,
            quick_pressed: None,
            pager_hot: None,
            pager_drop: None,
            start_hot: false,
            start_glow: HoverFade::default(),
            start_mix: None,
            drawn: None,
            opaque: false,
            task_hot: None,
            task_held: None,
            task_hot_x: None,
            spot_fade: Tween::default(),
            spot_fading: false,
            task_hot_x_drawn: None,
            show_desktop_hot: false,
            more_hot: None,
            chevron_hot: false,
            chevron_held: false,
            task_slides: Vec::new(),
            task_fades: Vec::new(),
            task_ghosts: Vec::new(),
            task_row_source: Default::default(),
            task_float: None,
            task_float_drawn: None,
            quick_drop: None,
            tray_drag: None,
            tray_drop_hides: false,
            tray_open: false,
            tray_reveal: reprisekit::anim::Slide::at(0),
            tray_reveal_drawn: 0,
            #[cfg(test)]
            draws: 0,
            #[cfg(test)]
            drawn_parts: Vec::new(),
        }
    }

    /// The outputs bar `tree` draws on: those its trees show on, and its own unless its trees lie
    /// there wholly covered (a lock cover, an opaque window).
    pub(crate) fn bar_outputs(&self, tree: TreeId) -> Vec<Output> {
        let Some(b) = self.bar(tree) else {
            return Vec::new();
        };
        let nodes = [b.tree.into(), b.orb_tree.into()];
        let mut out = self.outputs_of_nodes(&nodes);
        let covered = || (nodes.iter()).any(|&n| self.scene.outputs_of(n).contains(&b.output));
        if !out.contains(&b.output) && !covered() {
            out.push(b.output.clone());
        }
        out
    }

    pub fn bar(&self, tree: TreeId) -> Option<&Bar> {
        self.bars.iter().find(|b| b.tree == tree)
    }

    pub fn bar_mut(&mut self, tree: TreeId) -> Option<&mut Bar> {
        self.bars.iter_mut().find(|b| b.tree == tree)
    }

    /// Run `f` on bar `tree` taken out of `bars`, so it may use the rest
    /// of the state freely; `f` must not look bars up.
    pub(crate) fn with_bar<R>(
        &mut self,
        tree: TreeId,
        f: impl FnOnce(&mut State, &mut Bar) -> R,
    ) -> Option<R> {
        let i = self.bars.iter().position(|b| b.tree == tree)?;
        let mut bar = self.bars.remove(i);
        let r = f(self, &mut bar);
        self.bars.insert(i, bar);
        Some(r)
    }

    /// After a resume: the minute timer runs on the monotonic clock, which stood still through
    /// the sleep, so the clock redraws now and the timer is set again from the wall clock.
    pub fn clock_resumed(&mut self) {
        let Some(t) = self.clock_timer.take() else {
            return;
        };
        self.handle.remove(t);
        reprisefs::locale::refresh_zone();
        self.redraw_taskbars();
        crate::calendarview::clock_ticked(self);
        self.arm_clock();
    }

    fn arm_clock(&mut self) {
        if self.clock_timer.is_some() {
            return;
        }
        let token =
            self.handle
                .insert_source(Timer::from_duration(to_next_minute()), |_, _, state| {
                    reprisefs::locale::refresh_zone();
                    state.redraw_taskbars();
                    crate::lockview::clock_ticked(state);
                    crate::calendarview::clock_ticked(state);
                    TimeoutAction::ToDuration(to_next_minute())
                });
        match token {
            Ok(t) => self.clock_timer = Some(t),
            Err(e) => log::warn!("clock timer: {}", e.error),
        }
    }

    /// Run `f` with `redraw_taskbars` held: calls inside it only mark the bars owed, and they
    /// redraw once as the outermost scope ends. Code inside reads the bars as last drawn; the
    /// preview panel follows the redrawn bars after (`taskpreview::bars_redrawn`).
    pub fn hold_taskbars<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.bar_shared.held += 1;
        let r = f(self);
        self.bar_shared.held -= 1;
        if self.bar_shared.held == 0 {
            if std::mem::take(&mut self.bar_shared.owed) {
                self.redraw_taskbars();
            }
            crate::taskpreview::bars_redrawn(self);
        }
        r
    }

    pub fn redraw_taskbars(&mut self) {
        if self.bar_shared.held > 0 {
            self.bar_shared.owed = true;
            return;
        }
        if self.bars.is_empty() {
            return;
        }
        let screens = self.task_screens();
        let tasks: Vec<TaskWindows> = (self.bars.iter())
            .map(|b| TaskWindows::gather(self, screens.as_ref(), &b.output))
            .collect();
        let was: Vec<Vec<Output>> = self.bars.iter().map(|b| self.bar_outputs(b.tree)).collect();
        let mut bars = std::mem::take(&mut self.bars);
        let mut asks: Vec<(Vec<Output>, [NodeId; 2])> = Vec::new();
        for ((bar, was), tasks) in bars.iter_mut().zip(was).zip(&tasks) {
            if self.redraw_taskbar_with(bar, tasks) {
                asks.push((was, [bar.tree.into(), bar.orb_tree.into()]));
            }
        }
        self.bars = bars;
        crate::trayflyout::bar_redrawn(self, None);
        self.mark_task_overflow();
        for (was, nodes) in asks {
            self.redraw_nodes(was, &nodes);
        }
        for tree in self.bars.iter().map(|b| b.tree).collect::<Vec<_>>() {
            self.spot_moved(tree);
        }
        crate::access::touch(self);
        crate::autohideview::poke(self);
    }

    pub fn redraw_taskbar(&mut self, tree: TreeId) {
        let was = self.bar_outputs(tree);
        let screens = self.task_screens();
        let output = self.bar(tree).map(|b| b.output.clone());
        let tasks = (output.as_ref()).map(|o| TaskWindows::gather(self, screens.as_ref(), o));
        let changed = tasks
            .and_then(|t| self.with_bar(tree, |s, bar| s.redraw_taskbar_with(bar, &t)))
            .unwrap_or(false);
        crate::trayflyout::bar_redrawn(self, output.as_ref());
        let nodes: Option<[NodeId; 2]> =
            (self.bar(tree).filter(|_| changed)).map(|b| [b.tree.into(), b.orb_tree.into()]);
        if let Some(nodes) = nodes {
            self.redraw_nodes(was, &nodes);
        }
        self.spot_moved(tree);
        crate::access::touch(self);
        crate::autohideview::poke(self);
    }

    pub fn bar_placement(&self, output: &Output) -> BarPlacement {
        let hidden = if self.bar_hide.headed_out(output) {
            1.0
        } else {
            0.0
        };
        self.bar_at(output, hidden)
    }

    pub fn bar_drawn(&self, output: &Output) -> BarPlacement {
        self.bar_at(output, self.bar_hide.drawn(output))
    }

    /// The widest one-line clock in the bar's font, px.
    pub fn side_clock_w(&self) -> i32 {
        let px = self.config.theme.fonts.size_px;
        let widest = crate::taskbar::widest_times().iter();
        widest
            .map(|t| self.text.measure(t, false, px))
            .max()
            .unwrap_or(0)
    }

    /// Whether `output` shows a taskbar: every output does, or with `[taskbar] all_displays` off
    /// the primary of its side alone, the computer's own or the remote one in lock mode.
    pub(crate) fn has_bar(&self, output: &Output) -> bool {
        if self.config.taskbar.all_displays {
            return true;
        }
        let primary = match crate::virtualout::is_remote(output) {
            true => self.remote_primary(),
            false => self.console_primary(),
        };
        primary.as_ref().map(|p| self.copy_source(p).unwrap_or(p)) == Some(output)
    }

    /// The bar on `output`, else with one bar per side the one on `output`'s side, else the first.
    pub(crate) fn bar_for(&self, output: &Output) -> Option<&Bar> {
        if let Some(b) = self.bars.iter().find(|b| b.output == *output) {
            return Some(b);
        }
        if self.config.taskbar.all_displays {
            return None;
        }
        let remote = crate::virtualout::is_remote(output);
        (self.bars.iter())
            .find(|b| crate::virtualout::is_remote(&b.output) == remote)
            .or_else(|| self.bars.first())
    }

    fn bar_at(&self, output: &Output, hidden: f32) -> BarPlacement {
        let b = self.layout_box(Some(output));
        let (theme, tb) = (&self.config.theme, &self.config.taskbar);
        if !self.has_bar(output) {
            return crate::barplace::place(b, tb.position, 0);
        }
        let t = crate::barplace::thickness(
            tb.position,
            &theme.metrics,
            &theme.taskbar_shape(),
            (tb.side_width, tb.rows),
            self.side_clock_w(),
            b,
        );
        // A size drag lays the bars out at the dragged size; windows keep the
        // configured one until the release.
        let hide = tb.auto_hide.then_some(hidden);
        match self.bar_shared.size_drag {
            Some(size) => {
                let live = crate::barplace::thickness(
                    tb.position,
                    &theme.metrics,
                    &theme.taskbar_shape(),
                    size,
                    self.side_clock_w(),
                    b,
                );
                crate::barplace::place_resizing(b, tb.position, t, live, hide)
            }
            None => crate::barplace::place_hiding(b, tb.position, t, hide),
        }
    }

    pub(crate) fn bar_local(&self, bar: &Bar, x: f64, y: f64) -> (i32, i32) {
        let s = self.bar_drawn(&bar.output).shown;
        (x as i32 - s.x, y as i32 - s.y)
    }

    pub(crate) fn bar_along(&self, bar: &Bar, x: f64, y: f64) -> i32 {
        self.bar_point(bar, x, y).0
    }

    /// Global (`x`, `y`) on `bar` in along/across form.
    pub(crate) fn bar_point(&self, bar: &Bar, x: f64, y: f64) -> (i32, i32) {
        let (lx, ly) = self.bar_local(bar, x, y);
        let p = bar.layout.to_along(Rect::new(lx, ly, 1, 1));
        (p.x, p.y)
    }

    pub fn bar_hit(&self, bar: &Bar, x: f64, y: f64) -> TaskbarHit {
        if self.bar_hide.drawn(&bar.output) > 0.0 {
            return TaskbarHit::Nothing;
        }
        let s = self.bar_drawn(&bar.output).shown;
        bar.layout.hit(x as i32 - s.x, y as i32 - s.y)
    }

    pub(crate) fn under_fullscreen(&self, bar: &Bar) -> bool {
        let Some(w) = self.bind_window().and_then(|w| self.win(w)) else {
            return false;
        };
        if !w.fullscreen {
            return false;
        }
        let r = self.bar_placement(&bar.output).shown;
        !w.frame_rect().intersect(&r).is_empty()
    }
}

/// The icon theme's start-here at the orb's size at draw scale `scale`, when `start_icon` asks for
/// it; None for the Reprise mark. One still decoding draws blank until the bar draws again.
pub fn start_icon(
    config: &crate::config::Config,
    icons: &mut IconCache,
    scale: i32,
) -> Option<Arc<Canvas>> {
    start_icon_px(config, scale).and_then(|px| crate::icon::unread(icons, START_ICON, px))
}

pub const START_ICON: &str = "start-here";

/// The device px [`start_icon`] fetches at, when it fetches.
pub fn start_icon_px(config: &crate::config::Config, scale: i32) -> Option<i32> {
    let px = config.theme.taskbar_shape().start_icon * scale;
    config.start_icon.then_some(px)
}

#[cfg(test)]
mod tests;
