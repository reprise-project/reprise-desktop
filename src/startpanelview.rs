mod draw;
mod input;
mod lists;
mod menus;
pub(crate) mod picture;
mod search;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::Instant;

use reprisekit::anim::UnrollFrom;
use reprisekit::startpanel::{Shape, Spot, StartPanel};
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;

use crate::compositor::{SceneOwner, State};
use crate::config::{MenuAnimation, MenuEntry, StartMenuStyle};
use crate::glass::Backdrop;
use crate::popupfade::PopupKey;
use crate::raster::Rect;
use crate::search::{FileSearch, Setting};

use draw::{Crossfade, Drawn, Rasters};
use search::ResultKind;

pub use picture::UserPictures;

const PICTURE: i32 = 48;

pub struct StartPanelView {
    pub model: StartPanel,
    bar: TreeId,
    output: Output,
    /// Indices into `app_index` parallel to `model.pinned` then `model.frequent`.
    programs: Vec<usize>,
    /// Leading `model.frequent` rows from launch history; the rest are starters.
    launched: usize,
    /// Parallel to `programs`: each one's jump list files, and how many lead as pinned.
    jumps: Vec<(Vec<PathBuf>, usize)>,
    new_pins: Vec<reprisefs::apps::DesktopId>,
    /// Parallel to `model.tree`; None for a folder.
    tree_apps: Vec<Option<usize>>,
    result_apps: Vec<usize>,
    /// The answer row's text and what Enter copies, from `search::calc_row`.
    answer: Option<(String, String)>,
    result_settings: Vec<Setting>,
    /// The settings group goes above the programs ([`crate::search::settings_first`]).
    settings_first: bool,
    result_kinds: Vec<ResultKind>,
    pub search: FileSearch,
    wheel: reprisekit::pointer::WheelCarry,
    /// `startmenu::places()` without its rules, parallel to `model.places`.
    places: Vec<MenuEntry>,
    pressed: Option<Spot>,
    hover: Option<RegistrationToken>,
    opened: Instant,
    /// Whether the opening, fading or unrolling, still runs.
    opening: bool,
    /// The side the panel unrolls from while it does.
    unroll: Option<UnrollFrom>,
    /// Where the unrolling panel draws from `at` this frame.
    shift: (i32, i32),
    /// The drawn canvas, panel-local: what unrolls.
    extent: Rect,
    /// Layout coordinates.
    at: (i32, i32),
    pub(crate) tree: TreeId,
    glass_tree: TreeId,
    backdrop: Backdrop,
    buffer: BufferId,
    drawn: Option<Drawn>,
    rasters: Rasters,
    crossfades: Vec<Crossfade>,
    /// The draw scale its icons and pictures were looked up at.
    scale: i32,
}

impl StartPanelView {
    /// Every file the programs' jump lists show.
    pub(crate) fn jump_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.jumps.iter().flat_map(|(files, _)| files)
    }

    /// Global `(x, y)` in layout coordinates.
    fn local(&self, x: f64, y: f64) -> (i32, i32) {
        (
            x.floor() as i32 - self.at.0 - self.shift.0,
            y.floor() as i32 - self.at.1 - self.shift.1,
        )
    }
}

/// The Start menu `config` opens: Blue's, Onyx's under Glass in its Onyx style, else Glass's.
pub(crate) fn start_shape(config: &crate::config::Config) -> Shape {
    let onyx = config.interface == reprisekit::interface::Interface::Glass
        && config.glass.style == reprisekit::glass::Style::Onyx;
    match config.startmenu_style {
        StartMenuStyle::Blue => Shape::Blue,
        _ if onyx => Shape::Onyx,
        _ => Shape::Glass,
    }
}

pub fn open_on(state: &State) -> Option<Output> {
    Some(state.start_panel.as_ref()?.output.clone())
}

impl State {
    pub(crate) fn toggle_start_panel(&mut self, bar: TreeId) {
        if self.start_panel.is_some() {
            self.close_start_panel();
        } else {
            self.open_start_panel(bar);
        }
    }

    pub(crate) fn toggle_start_panel_from_keys(&mut self) {
        if self.start_panel.is_some() {
            self.close_start_panel();
            return;
        }
        if !self.menus.is_empty() {
            self.close_menu();
            return;
        }
        let Some(output) = self.keys_output() else {
            return;
        };
        if let Some(bar) = self.bar_for(&output) {
            let bar = bar.tree;
            self.open_start_panel(bar);
            self.start_panel_keys();
        }
    }

    /// The keyboard opened the panel: the Blue menu underlines its rows' letters
    /// ([`StartPanel::keys`]).
    pub(crate) fn start_panel_keys(&mut self) {
        let Some(v) = self.start_panel.as_mut() else {
            return;
        };
        if v.model.shape == Shape::Blue && !v.model.keys {
            v.model.keys = true;
            self.redraw_start_panel();
        }
    }

    fn open_start_panel(&mut self, bar: TreeId) {
        self.close_menu();
        self.close_launcher();
        self.key_input.start_word.clear();
        let Some(output) = self.bar(bar).map(|b| b.output.clone()) else {
            return;
        };
        if self.layout_box(Some(&output)).width <= 0 {
            return;
        }
        let scale = self.draw_scale_at(Some(&output)).max(1);
        let px = PICTURE * scale;
        let user = crate::lock::shown_name();
        let mut model = StartPanel::new();
        model.shape = start_shape(&self.config);
        model.user = user.clone();
        model.text = self.config.theme.text;
        model.power = self.config.startmenu_power;
        if model.shape != Shape::Blue {
            crate::offlineupdate::refresh(self);
        }
        self.refresh_recent();
        let place_px = lists::place_px(&model, scale);
        let (rows, places) = self.start_places(model.shape, place_px, &user);
        model.places = rows;
        model.user_picture = self.start_user_picture(px);
        let opening = self.config.menu_opening();
        let reclaimed = crate::popupfade::reclaim(self, &PopupKey::StartPanel(output.clone()))
            .filter(|_| opening != MenuAnimation::None);
        let opened = crate::popupfade::opened_at(self, reclaimed.unwrap_or(0.0));
        let unroll = (opening == MenuAnimation::Slide && reclaimed.is_none())
            .then(|| crate::menuview::unroll_from_bar(self.bar_placement(&output).edge));
        let scene = &mut self.scene;
        let tree = scene.tree_create(self.layers.menu);
        scene.set_data(tree, Some(SceneOwner::StartPanel));
        crate::glass::leave_out(scene, tree);
        crate::output::keep_on(scene, tree, &output);
        let glass_tree = scene.tree_create(tree);
        let buffer = scene.buffer_create(tree);
        if let Some(at) = reclaimed {
            scene.set_opacity(tree, at);
        } else if opening == MenuAnimation::Fade {
            scene.set_opacity(tree, 0.0);
        }
        self.start_panel = Some(StartPanelView {
            model,
            bar,
            output,
            programs: Vec::new(),
            launched: 0,
            jumps: Vec::new(),
            new_pins: Vec::new(),
            tree_apps: Vec::new(),
            result_apps: Vec::new(),
            answer: None,
            result_settings: Vec::new(),
            settings_first: false,
            result_kinds: Vec::new(),
            search: self.new_search(),
            wheel: Default::default(),
            places,
            pressed: None,
            hover: None,
            opened,
            opening: opening != MenuAnimation::None,
            unroll,
            shift: (0, 0),
            extent: Rect::new(0, 0, 0, 0),
            at: (0, 0),
            tree,
            glass_tree,
            backdrop: self
                .start_backdrop
                .take()
                .unwrap_or_else(|| Backdrop::new(&self.glass)),
            buffer,
            drawn: None,
            rasters: Rasters::default(),
            crossfades: Vec::new(),
            scale,
        });
        self.read_user_pictures(vec![px]);
        self.list_start_programs();
        // The Blue menu has no field to blink a caret in.
        if self
            .start_panel
            .as_ref()
            .is_some_and(|v| v.model.shape != Shape::Blue)
        {
            self.restart_caret();
        } else {
            self.stop_caret();
        }
        if let Some(b) = self.bar_mut(bar) {
            b.start_pressed = true;
        }
        if opening != MenuAnimation::None {
            self.animate(crate::animclock::Anim::StartPanel);
        }
        self.redraw_start_panel();
        self.redraw_taskbar(bar);
    }

    pub(crate) fn close_start_panel(&mut self) {
        let Some(mut v) = self.start_panel.take() else {
            return;
        };
        self.start_backing = Default::default();
        if let Some(t) = v.hover.take() {
            self.handle.remove(t);
        }
        crate::tooltip::hover_start_panel(self, None);
        self.close_menu();
        crate::recentwatch::lists_closed(self);
        v.search.stop(&self.handle);
        if self.editor().is_some() {
            self.restart_caret();
        } else {
            self.stop_caret();
        }
        if v.opening && v.unroll.is_some() {
            crate::popupfade::unrolled_so_far(self, v.tree, v.opened);
        }
        let key = PopupKey::StartPanel(v.output.clone());
        crate::popupfade::leave(self, v.tree, key, Some((v.backdrop, v.glass_tree)));
        if let Some(b) = self.bar_mut(v.bar) {
            b.start_pressed = false;
        }
        self.redraw_taskbar(v.bar);
    }

    pub(crate) fn start_panel_bar(&self) -> Option<TreeId> {
        self.start_panel.as_ref().map(|v| v.bar)
    }

    pub(crate) fn start_panel_output(&self) -> Option<Output> {
        self.start_panel.as_ref().map(|v| v.output.clone())
    }

    /// The open panel's draw scale, at least 1.
    fn start_panel_scale(&self) -> Option<i32> {
        let v = self.start_panel.as_ref()?;
        Some(self.draw_scale_at(Some(&v.output)).max(1))
    }
}
