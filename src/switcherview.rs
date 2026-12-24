//! The Alt+Tab switcher panel on the scene; `reprisekit::controls::switcher` orders, lays out and draws it.
//! Minimized windows and open dialogs are entries after the shown ones; a closing dialog leaves the open panel (`switcher_forget`).
//! The selected window, when its program's player plays or is paused, wears a badge saying which.
//! A step glides the selection box from where it is drawn and cross-fades the title (`[effects] switcher_glide`).

use reprisekit::anim::{Ease, Tween};
use reprisekit::controls::switcher::{self, SwitcherLayout, ThumbCell};
use reprisekit::interfaces;
use reprisekit::taskpreview::fit;
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use reprisescene::{BufferId, Input, TreeId};
use smithay::{backend::input::InputTime, output::Output, utils::Rectangle};
use std::{rc::Rc, time::Instant};

use crate::{
    animclock::Anim,
    compositor::{SceneOwner, State},
    config::SwitcherStyle,
    glass::{self, Backdrop, Pane, PaneShape},
    input::BTN_LEFT,
    keys,
    livepreview::{Framing, ThumbId},
    output::upload_scaled,
    peek::PeekTarget,
    raster::{Canvas, Rect},
    taskbar::TaskbarHit,
    window::{Window, WindowId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Window(WindowId),
    Dialog(u64),
    Desktop,
}

/// What peeking at `e` keeps on screen; None for a dialog, which has no
/// window to show alone.
fn peek_target(e: &Entry) -> Option<PeekTarget> {
    match *e {
        Entry::Window(w) => Some(PeekTarget::Window(w)),
        Entry::Desktop => Some(PeekTarget::Desktop),
        Entry::Dialog(_) => None,
    }
}

/// How long the panel takes to fade in as it opens, and out as it closes, from whole.
const FADE_IN_MS: u32 = 100;
const FADE_OUT_MS: u32 = 150;

/// A closed panel's picture fading out: gone for input, its thumbnails dropped once it ends.
pub struct Fading {
    tree: TreeId,
    thumbs: Vec<ThumbId>,
    fade: Tween,
}

#[derive(Default)]
pub struct SwitcherView {
    pub panel: Option<Switcher>,
    pub fading: Option<Fading>,
    pub stack: Option<crate::flipview::Stack>,
    pub leaving: Option<crate::flipview::Stack>,
    /// Buttons whose press a switcher took: their releases reach no
    /// client either, even after it has closed.
    taken: Vec<u32>,
    /// The 3D switcher's cards are up or flying: every frame draws
    /// inactive and no window shows its shadow (`State::cards_changed`).
    pub cards: bool,
}

impl SwitcherView {
    pub fn is_open(&self) -> bool {
        self.panel.is_some() || self.stack.is_some()
    }

    /// The output the Alt+Tab panel or the 3D switcher is on.
    pub fn open_on(&self) -> Option<Output> {
        match (&self.panel, &self.stack) {
            (Some(p), _) => p.output.clone(),
            (None, Some(s)) => Some(s.output.clone()),
            (None, None) => None,
        }
    }
}

pub struct Switcher {
    pub entries: Vec<Entry>,
    pub selected: usize,
    pub mods: u32,
    pub area: Rect,
    /// The output it opened on ([`State::input_output`]).
    output: Option<Output>,
    pub layout: SwitcherLayout,
    pub tree: TreeId,
    glass_tree: TreeId,
    buffer: BufferId,
    badges: Option<BufferId>,
    pub preview: bool,
    pub thumbnails: bool,
    /// The entry under the pointer, which the title names over the
    /// selected one's; None while the pointer is off every cell, and
    /// cleared when the keys move the selection or the list or the shown
    /// page changes, until the pointer next moves.
    pub hot: Option<usize>,
    /// The blurred backdrop under a glass panel; it shows nothing for
    /// Classic's icon panel, a look without glass or one drawn opaque.
    backdrop: Backdrop,
    /// The desktop entry's wallpaper picture, in its cell or the well, and the rect (device
    /// pixels, panel-relative) it was fetched for; the wallpaper keeps it across opens
    /// (`State::wallpaper_thumbnail`).
    desktop_still: Option<(Rect, std::rc::Rc<Canvas>)>,
    thumb: Option<ThumbId>,
    thumbs: Vec<Option<ThumbId>>,
    peeking: bool,
    fade: Tween,
    /// The selection box gliding to the selected cell and the title cross-fading, keyed by the
    /// entry the outgoing title names (`[effects] switcher_glide`).
    glide: Option<switcher::Glide<Option<Entry>>>,
    /// A pictured window changed size: the panel redraws once at the next frame.
    resized: bool,
}

impl Switcher {
    /// Whether the panel draws a picture of `e` fitted to its size: a thumbnail on the shown
    /// page, or the well's picture of the selected entry.
    fn pictures(&self, e: Entry) -> bool {
        let page = self.layout.first..self.layout.first + self.layout.cells.len();
        let cell = self.thumbnails && self.entries.get(page).is_some_and(|s| s.contains(&e));
        let well = (self.thumbnails || self.layout.grid.is_some())
            && self.layout.preview.is_some()
            && self.entries.get(self.selected) == Some(&e);
        cell || well
    }

    /// The layout for `selected` among the current entries; thumbnails go
    /// on `grid`, the look's sized by `[switcher] size`, and icons on `icons` when the look has an
    /// icon grid, else on the icon panel, its title field grown by `text`. `[switcher] preview`
    /// adds the well to either icon layout.
    fn compute_layout(
        &self,
        grid: switcher::Grid,
        icons: Option<switcher::Grid>,
        text: TextUnits,
    ) -> SwitcherLayout {
        let (n, at, area) = (self.entries.len(), self.selected, self.area);
        match (self.thumbnails, icons) {
            (true, _) => SwitcherLayout::thumbnails(n, at, area, grid),
            (false, Some(icons)) if self.preview => {
                SwitcherLayout::thumbnails_with_well(n, at, area, icons)
            }
            (false, Some(icons)) => SwitcherLayout::thumbnails(n, at, area, icons),
            (false, None) => SwitcherLayout::compute(n, at, area, self.preview, text),
        }
    }

    /// Mid-glide at `now`: the selection box's rect in device pixels at `scale`, and the entry the
    /// outgoing title names with how far the new title has faded in. None once it settles.
    fn glide_at(&self, scale: i32, now: Instant) -> Option<(Rect, Option<Entry>, f32)> {
        let g = self.glide.filter(|g| !g.settled(now))?;
        let k = self.selected.checked_sub(self.layout.first)?;
        let to = *self.layout.cells.get(k)?;
        Some((g.rect(to, scale, now), g.was(), g.title_level(now)))
    }
}

/// Where `x`'s picture sits in `well`: its framed size fitted, as the live picture draws it.
fn fit_framed(x: &Window, well: Rect) -> Rect {
    let (w, h) = Framing::Framed.size(x);
    fit(w, h, well, 1)
}

/// `ms` for a fade over `part` of the way, so a fade cut short goes on at the same pace.
fn scaled(ms: u32, part: f64) -> u32 {
    (f64::from(ms) * part.clamp(0.0, 1.0)).round() as u32
}

fn input_rect(r: Rect) -> Input {
    Input::Rect(Rectangle::new(
        (r.x, r.y).into(),
        (r.width, r.height).into(),
    ))
}

impl State {
    /// The windows Alt+Tab and `Action::Cycle` pick from, minimized ones
    /// included, in focus order (least recently focused first). Dialogs
    /// are represented by their owner, a tab group by its shown tab.
    pub fn switchable_windows(&self) -> Vec<WindowId> {
        self.switchable_windows_on(self.desktops.current)
    }

    /// `switchable_windows` as desktop `n` would have them.
    pub fn switchable_windows_on(&self, n: usize) -> Vec<WindowId> {
        self.focus_order
            .iter()
            .copied()
            .filter(|&w| {
                self.win(w).is_some_and(|x| {
                    x.mapped && !x.override_redirect && !x.is_owned() && !x.tab_hidden
                }) && self.desktop_of(w).is_none_or(|d| d == n)
            })
            .collect()
    }

    pub fn switch_entries(&self) -> Vec<Entry> {
        let mut windows = self.switchable_windows();
        windows.reverse();
        windows.sort_by_key(|&w| self.win(w).is_some_and(|x| x.minimized));
        let windows: Vec<Entry> = windows.into_iter().map(Entry::Window).collect();
        let dialogs: Vec<Entry> = self
            .dialogs
            .views
            .iter()
            .rev()
            .filter(|v| !matches!(v.dialog.style, crate::dialog::Style::Welcome(_)))
            .map(|v| Entry::Dialog(v.id))
            .collect();
        let desktop = self.config.switcher.desktop.then_some(Entry::Desktop);
        switcher::order(&windows, &dialogs, self.dialogs.active, desktop)
    }

    /// Whether a window or a dialog has the keyboard, which makes it entry 0
    /// of `switch_entries`. False when the desktop has it.
    pub fn keyboard_held(&self) -> bool {
        self.focused.is_some() || self.dialog_has_keyboard()
    }

    /// The entry Alt+Tab's panel opens on, from `switch_entries`' length
    /// (`switcher::start`); None when there is nothing to switch to, which
    /// the desktop entry alone is.
    pub fn switcher_start(&self, len: usize) -> Option<usize> {
        switcher::start(len, self.keyboard_held(), self.config.switcher.desktop)
    }

    /// Compose on a job each output's desktop entry picture at the size its panel will want, so
    /// the first Alt+Tab after a wallpaper lands finds it kept.
    pub fn warm_switcher_still(&mut self) {
        let c = &self.config.switcher;
        let thumbnails = c.style == SwitcherStyle::Thumbnails;
        if !c.desktop || !(thumbnails || c.preview) {
            return;
        }
        let (grid, icons, text) = self.switcher_grids();
        let mut outs: Vec<Option<Output>> = self.own_outputs().into_iter().map(Some).collect();
        let input = self.input_output();
        if !outs.contains(&input) {
            outs.push(input);
        }
        for out in outs {
            let area = self.usable_area(out.as_ref());
            let well = match (thumbnails, icons) {
                (true, _) => SwitcherLayout::thumbnails(1, 0, area, grid)
                    .wells
                    .first()
                    .copied(),
                (false, Some(icons)) => {
                    SwitcherLayout::thumbnails_with_well(1, 0, area, icons).preview
                }
                (false, None) => SwitcherLayout::compute(1, 0, area, true, text).preview,
            };
            let Some(well) = well else {
                continue;
            };
            let ob = self.layout_box(out.as_ref());
            let pic = fit(ob.width, ob.height, well, 1).scaled(self.draw_scale_at(out.as_ref()));
            if !pic.is_empty() {
                self.warm_wallpaper_thumbnail(out.as_ref(), pic.width, pic.height);
            }
        }
    }

    pub fn open_switcher(&mut self, mods: u32) {
        let entries = self.switch_entries();
        if let Some(selected) = self.switcher_start(entries.len()) {
            self.open_switcher_on(mods, entries, selected);
        }
    }

    /// The windows of the focused window's app in `switch_entries` order, the focused one first;
    /// empty when no window has the keyboard or its app id is empty.
    pub fn app_switch_entries(&self) -> Vec<Entry> {
        let Some(app) = (self.focused.and_then(|w| self.win(w)))
            .map(|w| w.app_id())
            .filter(|a| !a.is_empty())
        else {
            return Vec::new();
        };
        let same = |w| self.win(w).is_some_and(|x| x.app_id() == app);
        (self.switch_entries().into_iter())
            .filter(|e| matches!(*e, Entry::Window(w) if same(w)))
            .collect()
    }

    /// The `cycle-app` bind: the panel over `app_switch_entries` on the next window, the last with
    /// `backwards`; a switch straight there for a bind with no modifier to hold. Nothing with one
    /// window.
    pub fn cycle_app(&mut self, mods: u32, backwards: bool) {
        let entries = self.app_switch_entries();
        if entries.len() < 2 {
            return;
        }
        let selected = if backwards { entries.len() - 1 } else { 1 };
        if mods == 0 {
            self.switch_to(Some(entries[selected]));
        } else {
            self.open_switcher_on(mods, entries, selected);
        }
    }

    fn open_switcher_on(&mut self, mods: u32, entries: Vec<Entry>, selected: usize) {
        // The panel takes over: a drag or held button under way ends
        // without its release.
        self.cancel_interaction();
        let out = self.input_output();
        if let Some(o) = &out {
            crate::autohideview::keys(self, o, false);
        }
        let area = self.usable_area(out.as_ref());
        let preview = self.config.switcher.preview;
        let thumbnails = self.config.switcher.style == SwitcherStyle::Thumbnails;
        let now = Instant::now();
        // A panel reopened while the last one fades out goes on from how much of it showed.
        let fading = self.switcher.fading.take();
        let shown = fading.as_ref().map_or(0.0, |f| f.fade.value(now));
        let fade = match self.config.effects.switcher_fade {
            true => Tween::new(shown, 1.0, now, scaled(FADE_IN_MS, 1.0 - shown), Ease::Out),
            false => Tween::at(1.0),
        };
        let tree = self.scene.tree_create(self.layers.menu);
        self.scene.set_opacity(tree, fade.value(now) as f32);
        self.scene.set_data(tree, Some(SceneOwner::Switcher));
        crate::glass::leave_out(&mut self.scene, tree);
        if let Some(o) = &out {
            crate::output::keep_on(&mut self.scene, tree, o);
        }
        let glass_tree = self.scene.tree_create(tree);
        let buffer = self.scene.buffer_create(tree);
        let badges = thumbnails.then(|| self.scene.buffer_create(tree));
        let mut sw = Switcher {
            entries,
            selected,
            mods,
            area,
            output: out,
            layout: SwitcherLayout::compute(0, 0, area, false, TextUnits::ONE),
            tree,
            glass_tree,
            buffer,
            badges,
            preview,
            thumbnails,
            hot: None,
            backdrop: Backdrop::new(&self.glass),
            desktop_still: None,
            thumb: None,
            thumbs: Vec::new(),
            peeking: false,
            fade,
            glide: None,
            resized: false,
        };
        let theme = &self.config.theme;
        sw.layout = sw.compute_layout(
            interfaces::switcher_grid(theme).sized(self.config.switcher.size),
            interfaces::switcher_icon_grid(theme),
            theme.text,
        );
        self.switcher.panel = Some(sw);
        self.redraw_switcher();
        // After the new panel took its thumbnails, so a minimized window keeps one throughout.
        if let Some(f) = fading {
            self.drop_fading(f);
        }
        if !fade.settled(now) {
            self.animate(Anim::SwitcherFade);
        }
        // Peek is one state shared with the taskbar's preview panel and
        // Show desktop strip. Release their hold first, so their later
        // leave cannot end ours and the selection arms a fresh delay.
        crate::taskpreview::hide(self);
        crate::snappickerview::hide(self);
        self.taskbar_hover(None, TaskbarHit::Nothing);
        self.switcher_peek();
        // The keys stay with the switcher, so an open X11 menu closes here.
        crate::xwayland::menus::dismiss(self);
        // A resting pointer over the panel shows its hover box now, and
        // one elsewhere loses the window's pointer focus. Peek follows the
        // selection only, so this starts none.
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
    }

    pub fn switcher_step(&mut self, backwards: bool) {
        if self.switcher.stack.is_some() {
            self.flip_step(backwards);
            return;
        }
        let Some(sw) = self.switcher.panel.as_ref() else {
            return;
        };
        let i = switcher::step(sw.selected, sw.entries.len(), backwards);
        self.switcher_move(i);
    }

    /// A reader's focus on entry `i`: the selection moves there as Tab would, and nothing switches.
    pub fn switcher_select(&mut self, i: usize) {
        if self.switcher.stack.is_some() {
            self.flip_select(i);
            return;
        }
        if self
            .switcher
            .panel
            .as_ref()
            .is_some_and(|p| i < p.entries.len())
        {
            self.switcher_move(i);
        }
    }

    /// Selects entry `i` of the panel, clearing the hover. With `[effects] switcher_glide` the box
    /// glides there from where it is drawn and the title cross-fades; a step onto another page
    /// moves it at once.
    fn switcher_move(&mut self, i: usize) {
        self.switcher_move_at(i, Instant::now());
    }

    /// [`State::switcher_move`] with a glide starting at `now`.
    fn switcher_move_at(&mut self, i: usize, now: Instant) {
        let glides = self.config.effects.switcher_glide;
        let (grid, icons, text) = self.switcher_grids();
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        let was = sw.entries.get(sw.hot.unwrap_or(sw.selected)).copied();
        let left = (sw.selected.checked_sub(sw.layout.first)).and_then(|k| sw.layout.cells.get(k));
        let (left, first, moved) = (left.copied(), sw.layout.first, sw.selected != i);
        sw.selected = i;
        sw.hot = None;
        let last = sw.glide.take();
        sw.glide = match left {
            Some(left)
                if glides && moved && sw.compute_layout(grid, icons, text).first == first =>
            {
                Some(switcher::Glide::start(last, left, was, now))
            }
            _ if moved => None,
            _ => last,
        };
        if sw.glide.is_some() {
            self.animate(Anim::SwitcherGlide);
        }
        self.redraw_switcher();
        self.switcher_peek();
    }

    pub fn switcher_hit(&self, lx: f64, ly: f64) -> Option<usize> {
        if self.switcher.stack.is_some() {
            return self.flip_hit(lx, ly);
        }
        let sw = self.switcher.panel.as_ref()?;
        let r = sw.layout.rect;
        switcher::hit(&sw.layout, lx as i32 - r.x, ly as i32 - r.y)
    }

    pub fn switcher_hover(&mut self, cell: Option<usize>) {
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        if sw.hot != cell {
            sw.hot = cell;
            self.redraw_switcher();
        }
    }

    pub fn switcher_click(&mut self, cell: Option<usize>, button: u32) {
        let Some(i) = cell.filter(|_| button == BTN_LEFT) else {
            return;
        };
        if self.switcher.stack.is_some() {
            self.flip_pick(i);
            return;
        }
        match self.switcher.panel.as_mut() {
            Some(p) if i < p.entries.len() => p.selected = i,
            _ => return,
        }
        self.switcher_commit();
    }

    /// A button pressed while a switcher is up, which owns the pointer: a
    /// press on it acts, a press anywhere else cancels it, and neither
    /// reaches a client. Closed on the same client with the bind's keys
    /// still down, their releases reach it no more than when releasing
    /// them commits, so it never reads its Alt as a lone tap.
    pub fn switcher_press(&mut self, button: u32) {
        if !self.switcher.taken.contains(&button) {
            self.switcher.taken.push(button);
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let focused = keyboard.current_focus();
        let pos = self.pointer_location();
        match self.scene_hit(pos) {
            crate::input::Hit::Switcher { cell } => self.switcher_click(cell, button),
            _ => {
                self.switcher_escape();
                self.repoint(pos, InputTime::now());
            }
        }
        if !self.switcher.is_open() && keyboard.current_focus() == focused {
            for k in keyboard.pressed_keys() {
                self.key_input.held.hold_back(k.raw());
            }
        }
    }

    pub fn switcher_release(&mut self, button: u32) -> bool {
        let taken = &mut self.switcher.taken;
        let had = taken.contains(&button);
        taken.retain(|&b| b != button);
        had
    }

    pub fn switcher_modifiers(&mut self) {
        let sw = &self.switcher;
        let Some(mods) = (sw.panel.as_ref().map(|p| p.mods)).or(sw.stack.as_ref().map(|s| s.mods))
        else {
            return;
        };
        let held = self
            .seat
            .get_keyboard()
            .map_or(0, |k| keys::mask(&k.modifier_state()));
        if held & mods == 0 {
            self.switcher_commit();
        }
    }

    /// The look's thumbnail grid sized by `[switcher] size`, its icon grid if any, and the text size.
    fn switcher_grids(&self) -> (switcher::Grid, Option<switcher::Grid>, TextUnits) {
        let theme = &self.config.theme;
        let grid = interfaces::switcher_grid(theme).sized(self.config.switcher.size);
        (grid, interfaces::switcher_icon_grid(theme), theme.text)
    }

    fn relayout_switcher(&mut self) {
        let (grid, icons, text) = self.switcher_grids();
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        let first = sw.layout.first;
        sw.layout = sw.compute_layout(grid, icons, text);
        if sw.layout.first != first {
            sw.hot = None;
        }
        let input = sw.layout.input_area();
        for b in std::iter::once(sw.buffer).chain(sw.badges) {
            self.scene.set_input(b, input_rect(input));
        }
        let r = sw.layout.rect;
        self.scene.set_position(sw.tree, r.x, r.y);
    }

    pub fn switcher_commit(&mut self) {
        self.settle_switcher_glide();
        if let Some(mut sw) = self.switcher.panel.take() {
            let entry = sw.entries.get(sw.selected).copied();
            // The pictures go after the switch, so a minimized window picked is never suspended
            // in between.
            let pictures: Vec<ThumbId> = (sw.thumb.take().into_iter())
                .chain(std::mem::take(&mut sw.thumbs).into_iter().flatten())
                .collect();
            // Ending the peek and the focus change both redraw the old focus's frame.
            self.batch_frames(|s| {
                s.after_peek(|s| {
                    s.destroy_switcher_tree(sw);
                    s.switch_to(entry);
                });
                s.drop_switcher_pictures(pictures);
            });
        } else if let Some(st) = self.switcher.stack.take() {
            // Released before it showed: nothing switches.
            if !st.revealed() {
                self.destroy_flip(st);
            } else {
                self.switch_to(st.entries.get(st.selected).copied());
                let picked = st.selected;
                self.flip_leave(st, Some(picked));
            }
        } else {
            return;
        }
        // The window under a resting pointer takes it back, as it lost
        // it when the switcher opened.
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
        self.follow_field_keyboard();
    }

    fn switch_to(&mut self, entry: Option<Entry>) {
        // The pick takes the keyboard from a balloon's reply field, as a press off the balloon does.
        if entry.is_some() {
            crate::notifyview::blur(self);
        }
        match entry {
            Some(Entry::Window(w)) => self.pick_window(w),
            Some(Entry::Dialog(id)) => self.focus_dialog(id),
            // Only ever minimizes: picking the desktop never restores.
            // The panel is gone already, so the minimizes find no
            // switcher to forget from.
            Some(Entry::Desktop) => self.show_desktop_now(),
            None => {}
        }
    }

    /// Close the switcher without changing focus, at once: the 3D one and
    /// one flying back too. No-op if neither is up. The callers then
    /// `repoint`, `switcher_forget` on the next idle pass.
    pub fn switcher_cancel(&mut self) {
        self.settle_switcher_glide();
        if let Some(sw) = self.switcher.panel.take() {
            self.destroy_switcher_tree(sw);
        }
        if let Some(st) = self.switcher.stack.take() {
            self.destroy_flip(st);
        }
        if let Some(st) = self.switcher.leaving.take() {
            self.destroy_flip(st);
        }
        self.follow_field_keyboard();
    }

    pub fn switcher_escape(&mut self) {
        if let Some(st) = self.switcher.stack.take() {
            if st.revealed() {
                self.flip_leave(st, None);
            } else {
                self.destroy_flip(st);
            }
            return;
        }
        self.switcher_cancel();
    }

    /// Takes the panel down: at once, or with `[effects] switcher_fade` its picture fades out,
    /// passing the pointer through from the start.
    fn destroy_switcher_tree(&mut self, sw: Switcher) {
        if sw.peeking {
            crate::peek::leave(self);
        }
        let now = Instant::now();
        let shown = sw.fade.value(now);
        if let Some(f) = self.switcher.fading.take() {
            self.drop_fading(f);
        }
        if self.config.effects.switcher_fade && shown > 0.0 {
            self.scene.set_input(sw.tree, Input::Passthrough);
            self.switcher.fading = Some(Fading {
                tree: sw.tree,
                thumbs: Vec::new(),
                fade: Tween::new(shown, 0.0, now, scaled(FADE_OUT_MS, shown), Ease::Out),
            });
            self.animate(Anim::SwitcherFade);
        } else {
            self.destroy_redrawn(sw.tree);
        }
        let pictures = (sw.thumb.into_iter())
            .chain(sw.thumbs.into_iter().flatten())
            .collect();
        self.drop_switcher_pictures(pictures);
        crate::access::touch(self);
        crate::autohideview::poke(self);
    }

    /// Drops `pictures` now, or with the panel's picture once its fade out ends.
    fn drop_switcher_pictures(&mut self, pictures: Vec<ThumbId>) {
        match self.switcher.fading.as_mut() {
            Some(f) => f.thumbs.extend(pictures),
            None => {
                for id in pictures {
                    self.thumb_drop(id);
                }
            }
        }
    }

    fn drop_fading(&mut self, f: Fading) {
        self.destroy_redrawn(f.tree);
        for id in f.thumbs {
            self.thumb_drop(id);
        }
    }

    /// One frame of the panel fading in and of a closed one fading out; whether either still
    /// fades.
    pub(crate) fn switcher_fade_step(&mut self, now: Instant) -> bool {
        let mut fades = false;
        if let Some(sw) = &self.switcher.panel {
            let (tree, v) = (sw.tree, sw.fade.value(now));
            fades |= !sw.fade.settled(now);
            let was = self.scene.outputs_of(tree);
            self.scene.set_opacity(tree, v as f32);
            self.redraw_nodes(was, &[tree.into()]);
        }
        if let Some(f) = &self.switcher.fading {
            if f.fade.settled(now) {
                let f = self.switcher.fading.take().expect("a fading panel");
                self.drop_fading(f);
            } else {
                fades = true;
                let (tree, v) = (f.tree, f.fade.value(now));
                let was = self.scene.outputs_of(tree);
                self.scene.set_opacity(tree, v as f32);
                self.redraw_nodes(was, &[tree.into()]);
            }
        }
        fades
    }

    /// Ends a glide under way and, when the panel fades out, draws the selection settled first.
    fn settle_switcher_glide(&mut self) {
        let fades = self.config.effects.switcher_fade;
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        if sw.glide.take().is_some() && fades {
            self.redraw_switcher();
        }
    }

    /// One frame of the selection gliding; whether it still glides. The frame it settles on draws
    /// the selection as a panel without the glide does.
    pub(crate) fn switcher_glide_step(&mut self, now: Instant) -> bool {
        let Some(sw) = self.switcher.panel.as_mut() else {
            return false;
        };
        let Some(g) = sw.glide else {
            return false;
        };
        let glides = !g.settled(now);
        if !glides {
            sw.glide = None;
        }
        self.redraw_switcher_at(now);
        glides
    }

    /// Peek at the selected entry while `[switcher] peek` is on: its window
    /// alone, every window off for the desktop, and no peek for a dialog.
    /// Hover never calls this: peek follows the selection only.
    fn switcher_peek(&mut self) {
        if !self.config.switcher.peek {
            return;
        }
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        match sw.entries.get(sw.selected).and_then(peek_target) {
            Some(t) => {
                sw.peeking = true;
                crate::peek::arm(self, t);
            }
            None if sw.peeking => {
                sw.peeking = false;
                crate::peek::leave(self);
            }
            None => {}
        }
    }

    /// Drop `entry` from the open switcher's list (called as a window
    /// unmaps or leaves the desktop, and as a dialog closes), cancelling the panel
    /// outright once fewer than two entries remain. A group's shown tab hands its place, and the
    /// selection on it, to the tab that shows next (`switcher_heir`). A changed list drops
    /// the hovered entry, whose index may now name another. A cancel hands
    /// the pointer back on the next idle pass: the callers are
    /// mid-teardown, with the leaving window still in the scene.
    pub fn switcher_forget(&mut self, entry: Entry) {
        if let Some(heir) = self.switcher_heir(entry) {
            self.switcher_replace(entry, heir);
            return;
        }
        if self.flip_forget(entry) {
            let left = self.switcher.stack.as_ref().map_or(0, |s| s.entries.len());
            if left < 2 {
                self.switcher_cancel();
                self.handle.insert_idle(|state| {
                    let p = state.pointer_location();
                    state.repoint(p, InputTime::now());
                });
            } else {
                self.flip_moved();
            }
            return;
        }
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        let Some(k) = sw.entries.iter().position(|&e| e == entry) else {
            return;
        };
        sw.entries.remove(k);
        if k < sw.selected {
            sw.selected -= 1;
        }
        sw.hot = None;
        // The cells move under a glide: the box snaps to the selected one.
        sw.glide = None;
        if sw.entries.len() < 2 {
            self.switcher_cancel();
            self.handle.insert_idle(|state| {
                let p = state.pointer_location();
                state.repoint(p, InputTime::now());
            });
        } else {
            sw.selected = sw.selected.min(sw.entries.len() - 1);
            self.redraw_switcher();
            self.switcher_peek();
        }
    }

    /// The tab that shows once `entry`, a group's shown tab, leaves, when it stays on this desktop.
    /// Runs before the group lets `entry` go, so the heir is still hidden.
    fn switcher_heir(&self, entry: Entry) -> Option<Entry> {
        let Entry::Window(w) = entry else {
            return None;
        };
        let heir = self.tabs.groups.heir(w)?;
        (self.win(heir).is_some_and(|x| x.mapped) && self.on_current_desktop(heir))
            .then_some(Entry::Window(heir))
    }

    /// Put `heir` in `gone`'s place in the open panel or stack.
    fn switcher_replace(&mut self, gone: Entry, heir: Entry) {
        if self.flip_replace(gone, heir) {
            self.flip_moved();
            return;
        }
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        let Some(k) = sw.entries.iter().position(|&e| e == gone) else {
            return;
        };
        sw.entries[k] = heir;
        sw.hot = None;
        sw.glide = None;
        self.redraw_switcher();
        self.switcher_peek();
    }

    pub fn redraw_switcher(&mut self) {
        self.redraw_switcher_at(Instant::now());
    }

    /// Redraws the panel with a glide under way posed at `now`.
    fn redraw_switcher_at(&mut self, now: Instant) {
        let waits = self.icons.waits();
        let tree = self.switcher.panel.as_ref().map(|sw| sw.tree);
        let was = tree.map_or_else(Vec::new, |t| self.scene.outputs_of(t));
        match self.switcher.panel.as_ref() {
            // A look's icon grid draws as its thumbnail panel, without
            // pictures.
            Some(sw) if sw.thumbnails || sw.layout.grid.is_some() => {
                self.redraw_switcher_thumbnails(now)
            }
            Some(_) => self.redraw_switcher_icons(now),
            None => {}
        }
        let nodes: Vec<_> = tree.into_iter().map(Into::into).collect();
        self.redraw_nodes(was, &nodes);
        crate::access::touch(self);
        self.note_icon_waits(waits, crate::icon::IconWaiter::Switcher);
    }

    fn redraw_switcher_icons(&mut self, now: Instant) {
        self.relayout_switcher();
        let Some(sw) = self.switcher.panel.as_ref() else {
            return;
        };
        let r = sw.layout.rect;
        let out = self.output_at(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        let target = self.target_at(out.as_ref());
        let scale = target.scale();
        let theme = self.config.theme.scaled(scale);
        let px = switcher::ICON_PX * scale;
        let first = sw.layout.first;
        let shown = sw.entries[first..first + sw.layout.cells.len()].to_vec();
        let selected = sw.entries.get(sw.selected).copied();
        let named = sw.entries.get(sw.hot.unwrap_or(sw.selected)).copied();
        let well_rect = sw.layout.preview;
        let title = named.map_or_else(String::new, |e| self.panel_title(sw, e));
        let icons: Vec<Option<Canvas>> = shown.iter().map(|&e| self.switcher_icon(e, px)).collect();
        let well_window = match selected {
            Some(Entry::Window(w)) if self.has_picture(w) => Some(w),
            _ => None,
        };
        self.place_switcher_thumb(well_window, scale);
        let has_thumb = self
            .switcher
            .panel
            .as_ref()
            .is_some_and(|sw| sw.thumb.is_some());
        let (well_icon, well_still) = match (well_rect.filter(|_| !has_thumb), selected) {
            (Some(r), Some(Entry::Desktop)) => (
                None,
                (self.desktop_still(out.as_ref(), r, scale)).map(|(_, still)| still),
            ),
            (Some(_), Some(e)) => (self.switcher_icon(e, px), None),
            _ => (None, None),
        };
        let Some(sw) = self.switcher.panel.as_ref() else {
            return;
        };
        let buffer = sw.buffer;
        let glide = sw.glide_at(scale, now);
        let mut layout = sw.layout.scaled(scale);
        layout.gliding = glide.map(|(r, ..)| r);
        let (w, h) = (layout.rect.width.max(1), layout.rect.height.max(1));
        let text = self.text.for_target(target);
        let draw = |canvas: &mut Canvas, title: &str| {
            switcher::draw(
                canvas,
                &theme,
                text,
                &layout,
                title,
                &icons,
                sw.selected,
                sw.hot,
                well_still.as_deref().or(well_icon.as_ref()),
            );
        };
        let mut canvas = Canvas::new(w as u32, h as u32);
        match self.outgoing_title(glide, &title) {
            Some((was, level)) => {
                draw(&mut canvas, "");
                let mut old = canvas.clone();
                switcher::draw_title(&mut canvas, &theme, text, &layout, &title);
                switcher::draw_title(&mut old, &theme, text, &layout, &was);
                let f = layout.field;
                canvas.mix(&old, Rect::new(0, f.y, w, f.height), 1.0 - level);
            }
            None => draw(&mut canvas, &title),
        }
        let cell = (sw.selected.checked_sub(layout.first)).and_then(|k| layout.cells.get(k));
        if let (Some(&cell), Some(playing)) = (cell, self.switcher_media(selected)) {
            switcher::draw_media(&mut canvas, &theme, cell, playing);
        }
        upload_scaled(&mut self.scene, buffer, &canvas, scale);
    }

    /// `w`'s client changed size: a panel drawing its picture redraws at the next frame
    /// ([`State::switcher_frame`]), so the picture's shadow and badge take the new shape.
    pub(crate) fn switcher_window_resized(&mut self, w: WindowId) {
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        if sw.resized || !sw.pictures(Entry::Window(w)) {
            return;
        }
        sw.resized = true;
        let on = self.scene.outputs_of(sw.tree);
        crate::backend::schedule_on(self, &on, crate::backend::Ask::Content);
    }

    /// Redraws the panel once for the size changes since the last frame: from `backend::advance`.
    pub(crate) fn switcher_frame(&mut self) {
        let owed = (self.switcher.panel.as_mut()).is_some_and(|sw| std::mem::take(&mut sw.resized));
        if owed {
            self.redraw_switcher();
        }
    }

    fn redraw_switcher_thumbnails(&mut self, now: Instant) {
        self.relayout_switcher();
        let wanted = glass::wanted(&self.config);
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        let r = sw.layout.rect;
        let pane = sw.layout.grid.filter(|_| wanted).map(|grid| Pane {
            shapes: vec![PaneShape {
                rect: Rect::new(0, 0, r.width, r.height),
                corner: grid.corner,
                square_bottom: false,
                square_top: false,
                square_left: false,
                square_right: false,
            }],
            holes: Vec::new(),
        });
        let glass_tree = sw.glass_tree;
        sw.backdrop
            .set(&mut self.scene, &self.glass, glass_tree, pane);
        let Some(sw) = self.switcher.panel.as_ref() else {
            return;
        };
        let out = self.output_at(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        let target = self.target_at(out.as_ref());
        let scale = target.scale();
        let theme = self.config.theme.scaled(scale);
        let px = switcher::ICON_PX * scale;
        let first = sw.layout.first;
        let shown = sw.entries[first..first + sw.layout.cells.len()].to_vec();
        let named = sw.entries.get(sw.hot.unwrap_or(sw.selected)).copied();
        let pictured = sw.thumbnails;
        let desktop = (shown.iter())
            .position(|&e| pictured && e == Entry::Desktop)
            .map(|k| (k, sw.layout.wells[k]));
        let has_well = sw.layout.preview.is_some();
        let well_entry = sw.entries.get(sw.selected).copied().filter(|_| has_well);
        let title = named.map_or_else(String::new, |e| self.panel_title(sw, e));
        let icons: Vec<Option<Canvas>> = shown.iter().map(|&e| self.switcher_icon(e, px)).collect();
        let windows: Vec<Option<WindowId>> = shown
            .iter()
            .map(|&e| match e {
                Entry::Window(w) if pictured && self.has_picture(w) => Some(w),
                _ => None,
            })
            .collect();
        let well_window = match well_entry {
            Some(Entry::Window(w)) if self.has_picture(w) => Some(w),
            _ => None,
        };
        self.place_switcher_thumbs(&windows, scale);
        self.place_switcher_thumb(well_window, scale);
        let well_shown = (self.switcher.panel.as_ref()).is_some_and(|sw| sw.thumb.is_some());
        let well_rect = (self.switcher.panel.as_ref()).and_then(|sw| sw.layout.preview);
        let well_still = match (well_entry, well_rect) {
            (Some(Entry::Desktop), Some(r)) => self.desktop_still(out.as_ref(), r, scale),
            _ => None,
        };
        let well_icon = match (well_shown, well_entry) {
            (false, Some(e)) if well_still.is_none() => self.switcher_icon(e, px),
            _ => None,
        };
        let desktop = desktop.and_then(|(k, well)| {
            let (pic, still) = self.desktop_still(out.as_ref(), well, scale)?;
            Some((k, pic, still))
        });
        let Some(sw) = self.switcher.panel.as_ref() else {
            return;
        };
        let layout = sw.layout.scaled(scale);
        // Pictures are fitted to the logical well and scaled, as
        // `livepreview` draws them, so the badges land on their corners.
        // A picture that could not be made gets the icon in its well.
        let cells: Vec<ThumbCell> = (0..layout.cells.len())
            .map(|k| {
                let window = windows[k].and_then(|w| self.win(w));
                let (picture, still) = match (sw.thumbs.get(k), window, &desktop) {
                    (Some(Some(_)), Some(x), _) => {
                        let pic = fit_framed(x, sw.layout.wells[k]);
                        (Some(pic.scaled(scale)), None)
                    }
                    (_, _, Some((d, pic, still))) if *d == k => (Some(*pic), Some(&**still)),
                    _ => (None, None),
                };
                ThumbCell {
                    icon: icons[k].as_ref(),
                    picture,
                    still,
                }
            })
            .collect();
        let well = sw.layout.preview.map(|r| {
            let window = well_window.filter(|_| well_shown).and_then(|w| self.win(w));
            match &well_still {
                Some((pic, still)) => ThumbCell {
                    icon: None,
                    picture: Some(*pic),
                    still: Some(&**still),
                },
                None => ThumbCell {
                    icon: well_icon.as_ref(),
                    picture: window.map(|x| fit_framed(x, r).scaled(scale)),
                    still: None,
                },
            }
        });
        // The canvas reaches past the panel by the look's shadow; the
        // buffers sit where it starts, relative to the panel.
        let area = layout.canvas();
        let at = sw.layout.canvas();
        let (w, h) = (area.width.max(1) as u32, area.height.max(1) as u32);
        let glide = sw.glide_at(scale, now);
        let mut layout = layout;
        layout.gliding = glide.map(|(r, ..)| r);
        let text = self.text.for_target(target);
        let draw = |canvas: &mut Canvas, title: &str| {
            interfaces::draw_switcher(
                canvas,
                &theme,
                text,
                &layout,
                title,
                &cells,
                well.as_ref(),
                sw.selected,
                sw.hot,
            );
        };
        let mut canvas = Canvas::new(w, h);
        match self.outgoing_title(glide, &title) {
            Some((was, level)) => {
                draw(&mut canvas, "");
                let mut old = canvas.clone();
                interfaces::draw_switcher_title(&mut canvas, &theme, text, &layout, &title);
                interfaces::draw_switcher_title(&mut old, &theme, text, &layout, &was);
                let band = Rect::new(0, layout.field.y - area.y, area.width, layout.field.height);
                canvas.mix(&old, band, 1.0 - level);
            }
            None => draw(&mut canvas, &title),
        }
        let mut over = Canvas::new(w, h);
        interfaces::draw_switcher_badges(&mut over, &theme, &layout, &cells);
        let (buffer, badges) = (sw.buffer, sw.badges);
        let k = sw.selected.checked_sub(layout.first);
        let on = k.and_then(|k| cells.get(k)?.picture.or(layout.wells.get(k).copied()));
        // The canvas starts at the look's shadow, up and left of the panel the rects are in.
        let on = on.map(|r| Rect::new(r.x - area.x, r.y - area.y, r.width, r.height));
        let selected = sw.entries.get(sw.selected).copied();
        if let (Some(on), Some(playing)) = (on, self.switcher_media(selected)) {
            let c = if badges.is_some() {
                &mut over
            } else {
                &mut canvas
            };
            switcher::draw_media(c, &theme, on, playing);
        }
        self.scene.set_position(buffer, at.x, at.y);
        upload_scaled(&mut self.scene, buffer, &canvas, scale);
        if let Some(badges) = badges {
            self.scene.set_position(badges, at.x, at.y);
            upload_scaled(&mut self.scene, badges, &over, scale);
            self.scene.raise_to_top(badges);
        }
    }

    /// The title a glide fades out and how far the new `title` has faded in, while they differ.
    fn outgoing_title(
        &self,
        glide: Option<(Rect, Option<Entry>, f32)>,
        title: &str,
    ) -> Option<(String, f32)> {
        let (_, was, level) = glide.filter(|&(.., level)| level < 1.0)?;
        let sw = self.switcher.panel.as_ref()?;
        let was = was.map_or_else(String::new, |e| self.panel_title(sw, e));
        (was != title).then_some((was, level))
    }

    fn place_switcher_thumb(&mut self, window: Option<WindowId>, scale: i32) {
        let Some(sw) = self.switcher.panel.as_ref() else {
            return;
        };
        let (tree, well, old) = (sw.tree, sw.layout.preview, sw.thumb);
        let keep = match (old, window, well) {
            (Some(id), Some(w), Some(well)) => {
                self.thumb_shows(id, w, well, scale, Framing::Framed)
            }
            _ => false,
        };
        if keep {
            return;
        }
        let thumb = match (window, well) {
            (Some(w), Some(well)) => self.thumb_create(w, tree, well, scale, Framing::Framed),
            _ => None,
        };
        // After the new picture, so a minimized window is never suspended in between.
        if let Some(id) = old {
            self.thumb_drop(id);
        }
        if let Some(sw) = self.switcher.panel.as_mut() {
            sw.thumb = thumb;
        }
    }

    fn place_switcher_thumbs(&mut self, windows: &[Option<WindowId>], scale: i32) {
        let Some(sw) = self.switcher.panel.as_mut() else {
            return;
        };
        let (tree, old) = (sw.tree, std::mem::take(&mut sw.thumbs));
        let cells: Vec<_> = (windows.iter().zip(&sw.layout.wells))
            .map(|(&w, &well)| w.map(|w| (w, well)))
            .collect();
        let thumbs = self.place_thumbs(old, tree, &cells, scale, Framing::Framed);
        if let Some(sw) = self.switcher.panel.as_mut() {
            sw.thumbs = thumbs;
        }
    }

    /// What `sw` says for entry `e`: its title, after its place among the windows while the panel
    /// does not show the whole list at once.
    fn panel_title(&self, sw: &Switcher, e: Entry) -> String {
        let title = self.entry_title(e);
        let windows = || sw.entries.iter().filter(|&&x| x != Entry::Desktop);
        let count = windows().count();
        match windows().position(|&x| x == e) {
            Some(i) if sw.entries.len() > sw.layout.cells.len() => {
                tr!(
                    "bar-switcher-paged-title",
                    n = i + 1,
                    count = count,
                    title = title
                )
            }
            _ => title,
        }
    }

    pub(crate) fn entry_title(&self, e: Entry) -> String {
        match e {
            Entry::Window(w) => self.win(w).map(|x| x.shown_title()).unwrap_or_default(),
            Entry::Desktop => tr!("bar-switcher-desktop"),
            Entry::Dialog(id) => self
                .dialogs
                .views
                .iter()
                .find(|v| v.id == id)
                .map(|v| v.dialog.title.clone())
                .unwrap_or_default(),
        }
    }

    pub fn switcher_access(&self) -> Option<reprisekit::access::Tree> {
        use reprisekit::access::{ROOT, accesskit::Role};
        if self.switcher.stack.is_some() {
            return self.flip_access();
        }
        let sw = self.switcher.panel.as_ref()?;
        let titles: Vec<String> = sw.entries.iter().map(|&e| self.entry_title(e)).collect();
        let mut tree = crate::access::root(Role::Window, &tr!("bar-switcher-name"), sw.layout.rect);
        let focus = switcher::access(&titles, sw.selected, &sw.layout, &mut tree, ROOT);
        let media = self.switcher_media(sw.entries.get(sw.selected).copied());
        if let (Some(playing), Some(n)) = (media, tree.get_mut(focus)) {
            n.set_description(if playing {
                tr!("bar-media-playing")
            } else {
                tr!("bar-media-paused")
            });
        }
        tree.set_focus(focus);
        Some(tree)
    }

    /// Whether entry `e`'s player is playing (true) or paused (false); None for an entry without
    /// a player or with one stopped.
    fn switcher_media(&self, e: Option<Entry>) -> Option<bool> {
        let Some(Entry::Window(w)) = e else {
            return None;
        };
        match crate::previewmedia::status_of(self, w)? {
            reprisebus::mpris::Status::Playing => Some(true),
            reprisebus::mpris::Status::Paused => Some(false),
            reprisebus::mpris::Status::Stopped => None,
        }
    }

    /// A wallpaper picture or still landed: an open panel fetches its desktop entry's picture
    /// again, which may have been the desktop colour while it was missing.
    pub(crate) fn switcher_wallpaper_landed(&mut self) {
        let fetched =
            (self.switcher.panel.as_mut()).is_some_and(|sw| sw.desktop_still.take().is_some());
        if fetched {
            self.redraw_switcher();
        }
    }

    /// The desktop entry's picture in `well` (logical): `out`'s wallpaper fitted as a window's
    /// picture is, its rect and canvas at `scale`, kept on the panel while the rect stays. None
    /// when nothing fits.
    fn desktop_still(
        &mut self,
        out: Option<&Output>,
        well: Rect,
        scale: i32,
    ) -> Option<(Rect, Rc<Canvas>)> {
        let ob = self.layout_box(out);
        let pic = fit(ob.width, ob.height, well, 1).scaled(scale);
        if pic.is_empty() {
            return None;
        }
        let sw = self.switcher.panel.as_ref()?;
        if let Some(kept) = sw.desktop_still.clone().filter(|(at, _)| *at == pic) {
            return Some(kept);
        }
        let still = self.wallpaper_thumbnail(out, pic.width, pic.height);
        let sw = self.switcher.panel.as_mut()?;
        sw.desktop_still = Some((pic, still.clone()));
        Some((pic, still))
    }

    fn switcher_icon(&mut self, e: Entry, px: i32) -> Option<Canvas> {
        match e {
            Entry::Window(w) => self.window_icon(w, px),
            Entry::Dialog(id) => self
                .dialogs
                .views
                .iter()
                .find(|v| v.id == id)
                .and_then(|v| v.dialog.icon.clone())
                .and_then(|name| crate::icon::unread(&mut self.icons, &name, px))
                .map(std::sync::Arc::unwrap_or_clone),
            Entry::Desktop => crate::icon::unread(
                &mut self.icons,
                reprisekit::icontheme::SHOW_DESKTOP_ICON,
                px,
            )
            .map(std::sync::Arc::unwrap_or_clone),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::{Harness, TestClient};

    type Step = fn(&mut crate::compositor::State);

    #[test]
    fn the_switcher_asks_for_frames_only_on_its_output() {
        for look in ["classic", "glass"] {
            // The fade asks frames of its own: `the_switcher_fades_in_and_out_on_its_output_and_takes_no_press_while_it_fades_out`.
            let text = format!(
                "[appearance]\ninterface = \"{look}\"\n[switcher]\npeek = false\n[effects]\nswitcher_fade = false\n"
            );
            let mut h = Harness::with_config(crate::config::Config::parse(&text).unwrap());
            h.output("TEST-1", 1024, 768);
            h.output("TEST-2", 1024, 768);
            let mut c = h.connect();
            for app in ["one", "two", "three"] {
                h.map_toplevel(&mut c, app, 300, 200);
            }
            h.pointer_to(500.0, 400.0);
            let steps: [(&str, Step); 4] = [
                ("open", |s| s.open_switcher(crate::keys::MOD_ALT)),
                ("step", |s| s.switcher_step(false)),
                ("hover", |s| s.switcher_hover(Some(0))),
                ("cancel", |s| s.switcher_cancel()),
            ];
            for (what, step) in steps {
                crate::backend::take_asks();
                step(&mut h.state);
                let asked = crate::backend::take_asks();
                assert!(!asked.is_empty(), "{look} {what}: a frame is asked");
                assert!(
                    asked.iter().all(|(o, _)| o == "TEST-1"),
                    "{look} {what}: only TEST-1, the switcher's output: {asked:?}"
                );
            }
        }
    }

    #[test]
    fn a_press_off_the_switcher_asks_for_frames_only_on_its_output() {
        // The new windows' task buttons would fade in on both bars.
        let text = "[switcher]\npeek = false\n[effects]\ntask_button_slide = false\n";
        let mut h = Harness::with_config(crate::config::Config::parse(text).unwrap());
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        for app in ["one", "two", "three"] {
            h.map_toplevel(&mut c, app, 300, 200);
        }
        h.pointer_to(20.0, 20.0);
        h.state.open_switcher(crate::keys::MOD_ALT);
        assert!(h.state.switcher.is_open());
        crate::backend::take_asks();
        h.button(crate::harness::LEFT, true);
        assert!(!h.state.switcher.is_open(), "the press closes it");
        assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"]);
    }

    fn three_windows(text: &str) -> (Harness, TestClient) {
        let mut h = Harness::with_config(crate::config::Config::parse(text).unwrap());
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        for app in ["one", "two", "three"] {
            h.map_toplevel(&mut c, app, 300, 200);
        }
        h.pointer_to(500.0, 400.0);
        (h, c)
    }

    fn opacity(h: &Harness, tree: reprisescene::TreeId) -> f32 {
        h.state.scene.opacity(tree).expect("the panel's tree")
    }

    #[test]
    fn the_switcher_fades_in_and_out_on_its_output_and_takes_no_press_while_it_fades_out() {
        use crate::animclock::{Anim, assert_steps_until};
        use std::time::{Duration, Instant};
        for look in ["classic", "glass"] {
            let text = format!("[appearance]\ninterface = \"{look}\"\n[switcher]\npeek = false\n");
            let (mut h, _c) = three_windows(&text);
            h.state.open_switcher(crate::keys::MOD_ALT);
            let from = Instant::now();
            let tree = h.state.switcher.panel.as_ref().unwrap().tree;
            assert_eq!(opacity(&h, tree), 0.0, "{look}: it opens clear");
            let end = from + Duration::from_secs(1);
            assert_steps_until(&mut h.state, Anim::SwitcherFade, &["TEST-1"], from, end);
            assert_eq!(opacity(&h, tree), 1.0, "{look}: whole once faded in");
            let panel = h.state.switcher.panel.as_mut().unwrap();
            // The steps ran ahead of the clock: the fade is over by now.
            panel.fade = super::Tween::at(1.0);
            let r = panel.layout.rect;
            let centre = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
            h.state.switcher_cancel();
            let from = Instant::now();
            assert!(!h.state.switcher.is_open(), "{look}: closed at once");
            assert!(
                !matches!(
                    h.state.scene_hit(centre.into()),
                    crate::input::Hit::Switcher { .. }
                ),
                "{look}: the fading picture takes no press"
            );
            assert!(opacity(&h, tree) > 0.9, "{look}: the fade out starts whole");
            let end = from + Duration::from_secs(1);
            assert_steps_until(&mut h.state, Anim::SwitcherFade, &["TEST-1"], from, end);
            assert!(h.state.switcher.fading.is_none());
            assert!(
                h.state.scene.opacity(tree).is_none(),
                "{look}: its picture goes"
            );
        }
    }

    #[test]
    fn a_switcher_reopened_while_the_last_fades_out_goes_on_from_its_opacity() {
        let (mut h, _c) = three_windows("[switcher]\npeek = false\n");
        h.state.open_switcher(crate::keys::MOD_ALT);
        let panel = h.state.switcher.panel.as_mut().unwrap();
        panel.fade = super::Tween::at(1.0);
        let old = panel.tree;
        h.state.switcher_cancel();
        h.state.open_switcher(crate::keys::MOD_ALT);
        let tree = h.state.switcher.panel.as_ref().unwrap().tree;
        assert!(h.state.switcher.fading.is_none(), "the old picture goes");
        assert!(h.state.scene.opacity(old).is_none());
        assert!(
            opacity(&h, tree) > 0.9,
            "the new panel starts as whole as the old one was"
        );
    }

    #[test]
    fn without_the_fade_or_under_reduce_motion_the_switcher_shows_and_goes_at_once() {
        for fx in ["switcher_fade = false", "reduce_motion = true"] {
            let text = format!("[effects]\n{fx}\n[switcher]\npeek = false\n");
            let (mut h, _c) = three_windows(&text);
            h.state.open_switcher(crate::keys::MOD_ALT);
            let tree = h.state.switcher.panel.as_ref().unwrap().tree;
            assert_eq!(opacity(&h, tree), 1.0, "{fx}: whole at once");
            assert!(
                !h.state
                    .anim_clock
                    .running(crate::animclock::Anim::SwitcherFade)
            );
            h.state.switcher_cancel();
            assert!(h.state.switcher.fading.is_none(), "{fx}: gone at once");
            assert!(h.state.scene.opacity(tree).is_none());
        }
    }

    /// Windows titled Alpha, Bravo and Charlie under `look` with the panel's fade off and the
    /// glide `glide`, the panel open.
    fn glide_panel(look: &str, glide: bool) -> (Harness, TestClient) {
        let text = format!(
            "[appearance]\ninterface = \"{look}\"\n[switcher]\npeek = false\n\
             [effects]\nswitcher_fade = false\nswitcher_glide = {glide}\n"
        );
        let mut h = Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        for (app, title) in [("one", "Alpha"), ("two", "Bravo"), ("three", "Charlie")] {
            h.map_titled(&mut c, app, title, (300, 200));
        }
        h.pointer_to(500.0, 400.0);
        h.state.open_switcher(crate::keys::MOD_ALT);
        (h, c)
    }

    fn panel_canvas(h: &Harness) -> Vec<u32> {
        let p = h.state.switcher.panel.as_ref().expect("the panel");
        h.state.scene.buffer_canvas(p.buffer).expect("its canvas")
    }

    #[test]
    fn a_panel_that_shows_not_all_windows_says_which_of_how_many_is_chosen() {
        let named = |h: &Harness, i: usize| {
            let sw = h.state.switcher.panel.as_ref().expect("the panel");
            h.state.panel_title(sw, sw.entries[i])
        };
        for look in ["classic", "glass"] {
            let (mut h, mut c) = glide_panel(look, false);
            assert_eq!(named(&h, 1), "Bravo", "all three are in view");
            h.state.switcher_cancel();
            for i in 0..60 {
                h.map_titled(&mut c, "more", &format!("More {i}"), (300, 200));
            }
            h.state.open_switcher(crate::keys::MOD_ALT);
            assert_eq!(named(&h, 1), "2 of 63: More 58", "{look}");
            assert_eq!(named(&h, 62), "63 of 63: Alpha", "{look}");
            if look == "glass" {
                assert_eq!(named(&h, 63), "Desktop", "listed, but no window");
            }
        }
    }

    #[test]
    fn the_desktop_entrys_preview_well_shows_the_desktop() {
        for (look, scale) in [("classic", 1), ("classic", 2), ("glass", 1), ("glass", 2)] {
            let text = format!(
                "[appearance]\ninterface = \"{look}\"\n\
                 [switcher]\npeek = false\npreview = true\ndesktop = true\n\
                 [effects]\nswitcher_fade = false\nswitcher_glide = false\n"
            );
            let mut h = Harness::with_config(crate::config::Config::parse(&text).unwrap());
            let out = h.output("TEST-1", 1024, 768);
            out.change_current_state(
                None,
                None,
                Some(smithay::output::Scale::Integer(scale)),
                None,
            );
            let mut c = h.connect();
            h.map_toplevel(&mut c, "one", 300, 200);
            h.pointer_to(500.0, 400.0);
            h.state.open_switcher(crate::keys::MOD_ALT);
            let last = h
                .state
                .switcher
                .panel
                .as_ref()
                .expect("the panel")
                .entries
                .len()
                - 1;
            h.state.switcher_select(last);
            let sw = h.state.switcher.panel.as_ref().expect("the panel");
            assert_eq!(sw.entries[last], super::Entry::Desktop);
            let (pic, still) =
                (sw.desktop_still.clone()).unwrap_or_else(|| panic!("{look} x{scale}: the still"));
            let area = sw.layout.scaled(scale).canvas();
            let (x, y) = (
                pic.x - area.x + pic.width / 2,
                pic.y - area.y + pic.height / 2,
            );
            assert_eq!(
                panel_canvas(&h)[(y * area.width + x) as usize],
                still.get(pic.width / 2, pic.height / 2),
                "{look} x{scale}: the well holds the desktop's picture"
            );
            h.state.wallpaper_thumbnail(None, 7, 7);
            h.state.redraw_switcher();
            let sw = h.state.switcher.panel.as_ref().expect("the panel");
            let kept = sw.desktop_still.as_ref().map(|(_, c)| c);
            assert!(
                kept.is_some_and(|c| std::rc::Rc::ptr_eq(c, &still)),
                "{look} x{scale}: a redraw keeps the panel's still, whatever the wallpaper cached since"
            );
        }
    }

    /// The entry a Tab selects next.
    fn next(h: &Harness) -> usize {
        let sw = h.state.switcher.panel.as_ref().expect("the panel");
        super::switcher::step(sw.selected, sw.entries.len(), false)
    }

    fn half_glide(from: std::time::Instant) -> std::time::Instant {
        from + std::time::Duration::from_millis(u64::from(super::switcher::GLIDE_MS / 2))
    }

    #[test]
    fn a_step_glides_the_selection_on_its_output_and_lands_on_the_frame_drawn_without_it() {
        use crate::animclock::{Anim, assert_steps_until};
        use std::time::{Duration, Instant};
        for look in ["classic", "blue", "glass"] {
            let (mut h, _c) = glide_panel(look, true);
            let before = panel_canvas(&h);
            let from = Instant::now();
            h.state.switcher_move_at(next(&h), from);
            assert!(
                h.state.switcher_glide_step(half_glide(from)),
                "{look}: glides on past midway"
            );
            let midway = panel_canvas(&h);
            assert!(midway != before, "{look}: the box has left");
            let end = from + Duration::from_secs(1);
            assert_steps_until(&mut h.state, Anim::SwitcherGlide, &["TEST-1"], from, end);
            let landed = panel_canvas(&h);
            assert!(midway != landed, "{look}: midway is between");
            let (mut off, _c) = glide_panel(look, false);
            off.state.switcher_step(false);
            assert!(
                !off.state.anim_clock.running(Anim::SwitcherGlide),
                "{look}: without the glide the selection moves at once"
            );
            assert!(off.state.switcher.panel.as_ref().unwrap().glide.is_none());
            assert!(
                landed == panel_canvas(&off),
                "{look}: lands as drawn without it"
            );
        }
    }

    #[test]
    fn the_title_cross_fades_inside_its_band_and_nowhere_else() {
        use std::time::Instant;
        for look in ["classic", "glass"] {
            let (mut h, _c) = glide_panel(look, true);
            let sw = h.state.switcher.panel.as_ref().unwrap();
            let left = sw.layout.cells[sw.selected - sw.layout.first];
            let from = Instant::now();
            h.state.switcher_move_at(next(&h), from);
            h.state.switcher_glide_step(half_glide(from));
            let fading = panel_canvas(&h);
            // The same pose with the new title already in: the box alone glides.
            let sw = h.state.switcher.panel.as_mut().unwrap();
            let named = sw.entries.get(sw.selected).copied();
            sw.glide = Some(super::switcher::Glide::start(None, left, named, from));
            h.state.switcher_glide_step(half_glide(from));
            let titled = panel_canvas(&h);
            let sw = h.state.switcher.panel.as_ref().unwrap();
            let (area, f) = (sw.layout.canvas(), sw.layout.field);
            let band = (f.y - area.y) as usize..(f.bottom() - area.y) as usize;
            let width = area.width as usize;
            let mut mixed = 0;
            for (k, (a, b)) in fading.iter().zip(&titled).enumerate() {
                if band.contains(&(k / width)) {
                    mixed += usize::from(a != b);
                } else {
                    assert_eq!(a, b, "{look}: pixel {k} outside the title band");
                }
            }
            assert!(
                mixed > 20,
                "{look}: the band holds both titles, {mixed} px differ"
            );
        }
    }

    #[test]
    fn closing_the_panel_mid_glide_stops_the_glide() {
        use crate::animclock::Anim;
        use std::time::{Duration, Instant};
        let closes: [(&str, Step); 3] = [
            ("cancel", |s| s.switcher_cancel()),
            ("escape", |s| s.switcher_escape()),
            ("commit", |s| s.switcher_commit()),
        ];
        for (what, close) in closes {
            let (mut h, _c) = glide_panel("glass", true);
            let from = Instant::now();
            h.state.switcher_move_at(next(&h), from);
            assert!(h.state.anim_clock.running(Anim::SwitcherGlide));
            close(&mut h.state);
            assert!(!h.state.switcher.is_open(), "{what}: closed");
            crate::animclock::step(&mut h.state, from + Duration::from_secs(1));
            assert!(
                !h.state.anim_clock.running(Anim::SwitcherGlide),
                "{what}: the glide ends with the panel"
            );
        }
    }

    #[test]
    fn a_window_closing_mid_glide_snaps_the_box_to_the_selected_cell() {
        use crate::animclock::Anim;
        use std::time::{Duration, Instant};
        let (mut h, _c) = glide_panel("classic", true);
        let from = Instant::now();
        h.state.switcher_move_at(next(&h), from);
        let sw = h.state.switcher.panel.as_ref().unwrap();
        let gone = *sw
            .entries
            .iter()
            .find(|&&e| e != sw.entries[sw.selected])
            .unwrap();
        h.state.switcher_forget(gone);
        let sw = h.state.switcher.panel.as_ref().unwrap();
        assert!(sw.glide.is_none(), "no glide toward a cell that moved");
        let snapped = panel_canvas(&h);
        crate::animclock::step(&mut h.state, from + Duration::from_secs(1));
        assert!(!h.state.anim_clock.running(Anim::SwitcherGlide));
        assert!(snapped == panel_canvas(&h), "drawn settled at once");
    }

    #[test]
    fn the_chosen_window_stays_chosen_when_another_closes() {
        for (gone, chosen) in [(0, 1), (1, 2), (2, 1)] {
            let (mut h, _c) = three_windows("[switcher]\npeek = false\n");
            h.state.open_switcher(crate::keys::MOD_ALT);
            let sw = h.state.switcher.panel.as_mut().unwrap();
            sw.selected = 1;
            let entries = sw.entries.clone();
            assert_eq!(entries.len(), 3);
            h.state.switcher_forget(entries[gone]);
            let sw = h.state.switcher.panel.as_ref().unwrap();
            assert_eq!(
                sw.entries[sw.selected], entries[chosen],
                "entry {gone} closed"
            );
        }
    }

    #[test]
    fn a_step_mid_glide_leaves_from_where_the_box_is_drawn() {
        use std::time::{Duration, Instant};
        let (mut h, _c) = glide_panel("glass", true);
        let sw = h.state.switcher.panel.as_ref().unwrap();
        let (first, start, left) = (sw.layout.first, sw.selected, sw.layout.cells[sw.selected]);
        h.state.switcher_step(false);
        // The first glide holds still on the cell it left until an hour from now, however slow
        // the host is.
        let later = Instant::now() + Duration::from_secs(3600);
        let sw = h.state.switcher.panel.as_mut().unwrap();
        sw.glide = Some(super::switcher::Glide::start(None, left, None, later));
        let now = Instant::now();
        h.state.switcher_step(false);
        let sw = h.state.switcher.panel.as_ref().unwrap();
        assert_ne!(sw.selected, start);
        assert_eq!(sw.layout.first, first, "on the same page");
        let to = sw.layout.cells[sw.selected - first];
        let glide = sw.glide.expect("it glides");
        assert_eq!(
            glide.rect(to, 1, now),
            left,
            "the second step glides on from where the box was drawn"
        );
    }

    #[test]
    fn under_reduce_motion_the_selection_moves_at_once() {
        let text = "[switcher]\npeek = false\n[effects]\nreduce_motion = true\n";
        let (mut h, _c) = three_windows(text);
        h.state.open_switcher(crate::keys::MOD_ALT);
        h.state.switcher_step(false);
        assert!(h.state.switcher.panel.as_ref().unwrap().glide.is_none());
        assert!(
            !h.state
                .anim_clock
                .running(crate::animclock::Anim::SwitcherGlide)
        );
    }

    #[test]
    fn a_window_resizing_under_the_thumbnail_panel_redraws_its_cell_at_the_new_shape() {
        let text = "[appearance]\ninterface = \"glass\"\n[switcher]\npeek = false\n\
                    style = \"thumbnails\"\n[effects]\nswitcher_fade = false\n";
        let mut h = Harness::with_config(crate::config::Config::parse(text).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let one = h.map_toplevel(&mut c, "one", 400, 300);
        h.map_toplevel(&mut c, "two", 400, 300);
        h.state.open_switcher(crate::keys::MOD_ALT);
        let opened = panel_canvas(&h);
        h.resize_self(&mut c, one, 800, 260);
        assert_eq!(panel_canvas(&h), opened, "the panel waits for the frame");
        let out = h.state.scene.outputs()[0].clone();
        crate::backend::advance(&mut h.state, &out);
        let resized = panel_canvas(&h);
        assert_ne!(resized, opened, "the cell's shadow and badge move");
        h.state.redraw_switcher();
        assert_eq!(
            panel_canvas(&h),
            resized,
            "the panel after the resize is the one a fresh draw makes"
        );
    }

    /// A switcher open over "top" with minimized "low" selected, its picture up; the client
    /// side, "low", and how many suspended states low heard so far.
    fn switcher_over_minimized() -> (Harness, TestClient, crate::harness::Toplevel, usize) {
        let text = "[switcher]\npeek = false\n";
        let mut h = Harness::with_config(crate::config::Config::parse(text).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let low = h.map_toplevel(&mut c, "low", 300, 200);
        h.map_toplevel(&mut c, "top", 300, 200);
        h.state.set_minimized(low.id, true);
        h.roundtrip(&mut c);
        assert_eq!(c.side.shells[low.shell].suspended.last(), Some(&true));
        h.state.open_switcher(crate::keys::MOD_ALT);
        h.roundtrip(&mut c);
        let heard = &c.side.shells[low.shell].suspended;
        assert_eq!(heard.last(), Some(&false), "its picture wakes it");
        let heard = heard.len();
        (h, c, low, heard)
    }

    #[test]
    fn picking_a_minimized_window_in_the_switcher_never_suspends_it() {
        let (mut h, mut c, low, heard) = switcher_over_minimized();
        h.state.switcher_commit();
        h.roundtrip(&mut c);
        assert!(!h.state.win(low.id).unwrap().minimized, "it came up");
        assert!(!c.side.shells[low.shell].suspended[heard..].contains(&true));
    }

    #[test]
    fn the_switchers_picture_drawn_at_a_new_scale_keeps_a_minimized_window_awake() {
        let (mut h, mut c, low, heard) = switcher_over_minimized();
        let out = h.state.scene.outputs()[0].clone();
        out.change_current_state(None, None, Some(smithay::output::Scale::Integer(2)), None);
        h.state.redraw_switcher();
        h.roundtrip(&mut c);
        assert!(!c.side.shells[low.shell].suspended[heard..].contains(&true));
    }

    #[test]
    fn alt_tab_from_the_overview_never_suspends_a_minimized_window() {
        for end in ["pick", "cancel"] {
            let text = "[switcher]\npeek = false\n";
            let mut h = Harness::with_config(crate::config::Config::parse(text).unwrap());
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let low = h.map_toplevel(&mut c, "low", 300, 200);
            h.map_toplevel(&mut c, "top", 300, 200);
            h.state.set_minimized(low.id, true);
            h.state.open_overview();
            h.roundtrip(&mut c);
            let heard = &c.side.shells[low.shell].suspended;
            assert_eq!(heard.last(), Some(&false), "its cell wakes it");
            let heard = heard.len();
            h.state
                .run_action(&crate::config::Action::Cycle, crate::keys::MOD_ALT);
            h.roundtrip(&mut c);
            assert!(h.state.overview.view.is_none(), "the switcher takes over");
            assert!(h.state.live_previews.shows(low.id), "the switcher shows it");
            assert_eq!(
                c.side.shells[low.shell].suspended[heard..],
                [false; 0],
                "the cell's picture hands over to the switcher's with no configure"
            );
            let faded = || std::time::Instant::now() + std::time::Duration::from_secs(1);
            if end == "pick" {
                h.state.switcher_commit();
                crate::animclock::step(&mut h.state, faded());
                h.roundtrip(&mut c);
                assert!(!h.state.win(low.id).unwrap().minimized, "it came up");
                assert!(
                    !c.side.shells[low.shell].suspended[heard..].contains(&true),
                    "never suspended between the overview and the pick"
                );
                h.state.set_minimized(low.id, true);
                h.roundtrip(&mut c);
                assert_eq!(
                    c.side.shells[low.shell].suspended.last(),
                    Some(&true),
                    "minimized again, nothing shows it"
                );
            } else {
                h.state.switcher_cancel();
                crate::animclock::step(&mut h.state, faded());
                h.roundtrip(&mut c);
                assert_eq!(
                    c.side.shells[low.shell].suspended[heard..],
                    [true],
                    "one Suspended once nothing shows it"
                );
            }
        }
    }

    const ALT: u32 = 56;
    const SHIFT: u32 = 42;
    const GRAVE: u32 = 41;

    /// Alt held, the key above Tab tapped `taps` times (with Shift held when `shift`), Alt let go.
    fn alt_grave(h: &mut Harness, taps: usize, shift: bool) {
        h.key(ALT, true);
        if shift {
            h.key(SHIFT, true);
        }
        for _ in 0..taps {
            h.key(GRAVE, true);
            h.key(GRAVE, false);
        }
        if shift {
            h.key(SHIFT, false);
        }
        h.key(ALT, false);
    }

    /// Three "note" windows and a "term" one, mapped as note 1, term, note 2, note 3: note 3 has
    /// the keyboard.
    fn notes(layout: &str) -> (Harness, TestClient, [crate::window::WindowId; 3]) {
        let text = format!("[keyboard]\nlayout = \"{layout}\"\n");
        let mut h = Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let n1 = h.map_toplevel(&mut c, "note", 300, 200).id;
        h.map_toplevel(&mut c, "term", 300, 200);
        let n2 = h.map_toplevel(&mut c, "note", 300, 200).id;
        let n3 = h.map_toplevel(&mut c, "note", 300, 200).id;
        h.dispatch();
        assert_eq!(h.state.focused, Some(n3));
        (h, c, [n1, n2, n3])
    }

    #[test]
    fn alt_grave_cycles_the_focused_apps_windows_most_recent_first() {
        let (mut h, _c, [n1, n2, n3]) = notes("us");
        h.key(ALT, true);
        h.key(GRAVE, true);
        let panel = h.state.switcher.panel.as_ref().expect("the panel opens");
        assert_eq!(
            panel.entries,
            [n3, n2, n1].map(super::Entry::Window),
            "the note windows alone, most recently focused first"
        );
        assert_eq!(panel.selected, 1);
        h.key(GRAVE, false);
        h.key(ALT, false);
        assert!(h.state.switcher.panel.is_none());
        assert_eq!(h.state.focused, Some(n2));

        alt_grave(&mut h, 1, false);
        assert_eq!(h.state.focused, Some(n3), "back to the one before");
        alt_grave(&mut h, 2, false);
        assert_eq!(h.state.focused, Some(n1), "two taps reach the third");
    }

    #[test]
    fn shift_alt_grave_cycles_backwards() {
        let (mut h, _c, [n1, _, n3]) = notes("us");
        alt_grave(&mut h, 1, true);
        assert_eq!(h.state.focused, Some(n1), "Shift opens on the least recent");
        h.key(ALT, true);
        h.key(GRAVE, true);
        h.key(SHIFT, true);
        h.key(GRAVE, true);
        let panel = h
            .state
            .switcher
            .panel
            .as_ref()
            .expect("the panel stays open");
        assert_eq!(panel.selected, 0, "Shift steps back to the first");
        h.key(GRAVE, false);
        h.key(SHIFT, false);
        h.key(ALT, false);
        assert_eq!(h.state.focused, Some(n1));
        alt_grave(&mut h, 1, false);
        assert_eq!(
            h.state.focused,
            Some(n3),
            "forward again: the one focused before"
        );
    }

    #[test]
    fn alt_grave_is_the_key_above_tab_on_a_layout_without_grave_there() {
        let (mut h, _c, [_, n2, _]) = notes("hu");
        alt_grave(&mut h, 1, false);
        assert_eq!(h.state.focused, Some(n2));
    }

    #[test]
    fn alt_grave_with_one_window_of_the_app_does_nothing() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let term = h.map_toplevel(&mut c, "term", 300, 200).id;
        let note = h.map_toplevel(&mut c, "note", 300, 200).id;
        h.dispatch();
        h.key(ALT, true);
        h.key(GRAVE, true);
        assert!(h.state.switcher.panel.is_none(), "no panel for one window");
        h.key(GRAVE, false);
        h.key(ALT, false);
        assert_eq!(h.state.focused, Some(note));
        h.state.focus_window(term);
        alt_grave(&mut h, 1, false);
        assert_eq!(h.state.focused, Some(term));
    }

    #[test]
    fn the_selected_window_whose_player_plays_or_pauses_says_which() {
        const PID: i32 = 5_000_201;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(PID);
        let player = h.map_toplevel(&mut c, "player", 300, 200);
        let mut o = h.connect();
        let other = h.map_toplevel(&mut o, "other", 300, 200);
        h.state.focus_window(other.id);
        let said = |h: &mut Harness, status: &str| {
            let mut p = reprisebus::mpris::Players::default();
            let about = reprisebus::mpris::About {
                pid: Some(PID as u32),
                ..Default::default()
            };
            let props = crate::previewmedia::tests::status(status, true);
            p.add("org.mpris.MediaPlayer2.mpv", &props, about);
            h.state.preview_players.players = p;
            h.state.redraw_switcher();
            let tree = h.state.switcher_access().expect("the switcher's tree");
            let sw = h.state.switcher.panel.as_ref().expect("open");
            assert_eq!(sw.entries[sw.selected], super::Entry::Window(player.id));
            let n = tree.get(tree.focus()).expect("the selected entry");
            n.description().map(str::to_string)
        };
        h.state.open_switcher(crate::keys::MOD_ALT);
        assert_eq!(said(&mut h, "Playing").as_deref(), Some("Playing"));
        assert_eq!(said(&mut h, "Paused").as_deref(), Some("Paused"));
        assert_eq!(
            said(&mut h, "Stopped"),
            None,
            "a stopped player says nothing"
        );
    }

    #[test]
    fn a_picture_fits_the_framed_window_and_a_client_decorated_one_its_client() {
        let mut h = Harness::with_config(crate::config::Config::default());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let one = h.map_toplevel(&mut c, "one", 400, 300);
        let well = crate::raster::Rect::new(0, 0, 122, 69);
        let fit = reprisekit::taskpreview::fit;
        let x = h.state.win(one.id).unwrap();
        let (fw, fh) = x.geom.total;
        assert!(fw > 400 && fh > 300, "a frame round the client: {fw}x{fh}");
        let framed = super::fit_framed(x, well);
        assert_eq!(framed, fit(fw, fh, well, 1), "the framed size");
        h.state.set_csd(one.id, true);
        let x = h.state.win(one.id).unwrap();
        let client = super::fit_framed(x, well);
        assert_eq!(client, fit(400, 300, well, 1), "the client size");
        assert_ne!(framed, client);
    }

    /// Three windows in one tab group, then another window, on a 1024x768 output under `text`.
    fn three_tabs_and_another(
        text: &str,
    ) -> (
        Harness,
        TestClient,
        Vec<crate::harness::Toplevel>,
        crate::harness::Toplevel,
    ) {
        let mut h = Harness::with_config(crate::config::Config::parse(text).unwrap());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let tabs: Vec<crate::harness::Toplevel> = (0..3)
            .map(|i| h.map_toplevel(&mut c, &format!("tab{i}"), 300, 200))
            .collect();
        for t in &tabs[1..] {
            h.state.join_tabs(t.id, tabs[0].id, usize::MAX, false);
        }
        let other = h.map_toplevel(&mut c, "other", 300, 200);
        h.roundtrip(&mut c);
        (h, c, tabs, other)
    }

    #[test]
    fn a_tab_group_is_one_entry_its_shown_tab_and_its_hidden_tabs_sleep() {
        for style in ["icons", "thumbnails"] {
            let text = format!(
                "[switcher]\nstyle = \"{style}\"\npreview = true\npeek = false\n\
                 [effects]\nswitcher_fade = false\n"
            );
            let (mut h, mut c, tabs, other) = three_tabs_and_another(&text);
            let shown = h.state.tabs.groups.shown_of(tabs[0].id);
            let windows = [super::Entry::Window(other.id), super::Entry::Window(shown)];
            assert_eq!(
                h.state.switch_entries(),
                windows,
                "{style}: one entry per group"
            );
            h.state.open_switcher(crate::keys::MOD_ALT);
            h.roundtrip(&mut c);
            for backwards in [false, true, true] {
                h.state.switcher_step(backwards);
                h.roundtrip(&mut c);
                for t in tabs.iter().filter(|t| t.id != shown) {
                    assert!(!h.state.live_previews.shows(t.id), "{style}: no picture");
                    assert!(c.heard_suspended(*t), "{style}: a hidden tab sleeps");
                }
            }
            h.state.switcher_cancel();
        }
    }

    #[test]
    fn a_tab_shown_last_takes_its_groups_place_and_the_pick_focuses_it() {
        let text = "[switcher]\npeek = false\n[effects]\nswitcher_fade = false\n";
        let (mut h, mut c, tabs, other) = three_tabs_and_another(text);
        let shown = h.state.tabs.groups.shown_of(tabs[0].id);
        h.state.focus_window(shown);
        h.state.step_tab(false);
        let next = h.state.tabs.groups.shown_of(tabs[0].id);
        assert_ne!(next, shown);
        h.state.focus_window(other.id);
        h.roundtrip(&mut c);
        let entries = [super::Entry::Window(other.id), super::Entry::Window(next)];
        assert_eq!(h.state.switch_entries(), entries);
        h.state.open_switcher(crate::keys::MOD_ALT);
        h.state.switcher_commit();
        h.roundtrip(&mut c);
        assert_eq!(
            h.state.focused,
            Some(next),
            "the shown tab has the keyboard"
        );
        assert_eq!(
            h.state.tabs.groups.shown_of(tabs[0].id),
            next,
            "it still shows"
        );
    }

    #[test]
    fn a_shown_tab_closing_under_the_switcher_hands_its_entry_to_the_next_tab() {
        let text = "[appearance]\ninterface = \"glass\"\n[switcher]\npeek = false\n\
                    [effects]\nswitcher_fade = false\n";
        for flip in [false, true] {
            let (mut h, mut c, tabs, other) = three_tabs_and_another(text);
            let shown = h.state.tabs.groups.shown_of(tabs[0].id);
            if flip {
                h.state.open_flip(crate::keys::MOD_LOGO);
            } else {
                h.state.open_switcher(crate::keys::MOD_ALT);
            }
            let open = |h: &Harness| match flip {
                true => (h.state.switcher.stack.as_ref()).map(|s| (s.entries.clone(), s.selected)),
                false => (h.state.switcher.panel.as_ref()).map(|p| (p.entries.clone(), p.selected)),
            };
            let (entries, _) = open(&h).expect("open");
            let group = super::Entry::Window(shown);
            let selected = entries.iter().position(|&e| e == group).expect("the group");
            h.state.switcher_select(selected);
            let gone = tabs.iter().find(|t| t.id == shown).unwrap();
            c.destroy(*gone);
            h.roundtrip(&mut c);
            let heir = h.state.tabs.groups.shown_of(tabs[0].id);
            assert_ne!(heir, shown);
            let (entries, now) = open(&h).expect("still open");
            let windows: Vec<_> = (entries.iter())
                .filter(|e| matches!(e, super::Entry::Window(_)))
                .copied()
                .collect();
            assert_eq!(
                windows,
                [super::Entry::Window(other.id), super::Entry::Window(heir)],
                "flip {flip}: the group keeps one entry, the tab shown now"
            );
            assert_eq!(
                now, selected,
                "flip {flip}: the selection stays on the group"
            );
        }
    }
}
