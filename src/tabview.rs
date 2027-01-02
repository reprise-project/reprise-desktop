//! Tab groups. A window held over another window's title bar for [`DROP_DELAY`] shows there as a
//! ghost tab and joins that window's group on release; the window menu's "Add to tabs of" and
//! "Remove from tab group" rows do the same without a drag.
//!
//! The group's shown window carries the frame and draws the tabs; the others are hidden as a
//! minimized window is (`Window::tab_hidden`) and keep their task buttons. A window that comes to
//! show takes the frame rect and the maximized, snapped and minimized state of the one it replaces,
//! with the places a layout change keeps for them (`adopt_frame`); the hidden ones follow the shown
//! one's moves and sizes (`follow_tabs`). Fullscreen stays with its own tab: the next one shows in
//! the frame from before it, and a hidden tab's fullscreen or request for it waits until it shows
//! (`ask_fullscreen`). A tab dragged along the caption reorders; dragged off it, it leaves the
//! group and carries on as a move of its own window.
//!
//! A window also joins a group as it maps, for session restore, a
//! `tab_group` window rule or its client's reprise-tabs-v1 join (`tab_on_map`).

use std::time::{Duration, Instant};

use reprisekit::access::Tree;
use reprisekit::access::accesskit::NodeId;
use reprisekit::classic::frame::Edges;
use reprisekit::controls::captiontabs::{self, CaptionTabs, TabEntry, TabHit};
use reprisekit::frame::FrameHit;
use reprisekit::raster::Rect;
use smithay::reexports::calloop::RegistrationToken;

use crate::compositor::{SceneOwner, State};
use crate::focus::Keys;
use crate::input::Interaction;
use crate::session::Claim;
use crate::tabs::Groups;
use crate::window::{Kind, Window, WindowId};

/// How long a dragged window rests over a caption before a release groups it.
pub const DROP_DELAY: Duration = Duration::from_millis(450);

const HELD_OPACITY: f32 = 0.55;

/// A window held over another window's caption during a move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drop {
    pub dragged: WindowId,
    /// The shown window whose caption the pointer is over.
    pub target: WindowId,
    /// Where in `target`'s tabs a release puts `dragged`.
    pub slot: usize,
    pub since: Instant,
    /// The delay is up: the caption shows the ghost tab, and the release joins the group.
    pub armed: bool,
}

#[derive(Default)]
pub struct TabView {
    pub groups: Groups<WindowId>,
    pub drop: Option<Drop>,
    timer: Option<RegistrationToken>,
    pub hot: Option<(WindowId, TabHit)>,
    pub held: Option<(WindowId, TabHit)>,
    /// The tab the move in progress tore off its group, for Escape to put back.
    torn: Option<Torn>,
    /// The hidden tabs that go fullscreen as they show.
    fullscreen_waits: Vec<WindowId>,
}

/// A tab torn off its group by a drag: its window, a member left in the
/// group and the tab's slot there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Torn {
    pub window: WindowId,
    pub beside: WindowId,
    pub slot: usize,
}

impl TabView {
    /// `w` is about to leave its group by a drag: remember where it was.
    fn tear_off(&mut self, w: WindowId) {
        let members = self.groups.members_of(w);
        let slot = members.iter().position(|&m| m == w);
        let beside = members.iter().find(|&&m| m != w);
        self.torn = slot.zip(beside).map(|(slot, &beside)| Torn { window: w, beside, slot });
    }

    pub fn forget_torn(&mut self) {
        self.torn = None;
    }

    /// The tear-off of `w`, if the move in progress is one.
    pub fn take_torn(&mut self, w: WindowId) -> Option<Torn> {
        self.torn.take_if(|t| t.window == w)
    }

    /// A fullscreen request (`on`) or unfullscreen from `w`. A hidden tab
    /// never takes the screen: its request waits until it shows, and its
    /// unfullscreen drops the wait. Returns whether the request applies now.
    pub fn ask_fullscreen(&mut self, w: WindowId, on: bool) -> bool {
        if !self.groups.is_hidden(w) {
            return true;
        }
        self.fullscreen_waits.retain(|&x| x != w);
        if on {
            self.fullscreen_waits.push(w);
        }
        false
    }

    /// `w` leaves its group as it closes; returns the tab shown in its place.
    fn close_tab(&mut self, w: WindowId) -> Option<WindowId> {
        self.fullscreen_waits.retain(|&x| x != w);
        self.groups.leave(w)
    }

    /// Whether fullscreen waited for `w`, now shown.
    fn take_fullscreen(&mut self, w: WindowId) -> bool {
        let i = self.fullscreen_waits.iter().position(|&x| x == w);
        i.map(|i| self.fullscreen_waits.remove(i)).is_some()
    }

    /// Put torn tab `t` back at its slot, showing. Returns the window
    /// that showed in the group before.
    fn put_back(&mut self, t: Torn) -> WindowId {
        let lead = self.groups.shown_of(t.beside);
        self.groups.join(t.window, t.beside);
        self.groups.reorder(t.window, t.slot);
        lead
    }
}

pub struct StripTab {
    pub title: String,
    pub icon: Option<std::sync::Arc<reprisekit::raster::Canvas>>,
}

/// What `w`'s caption draws in place of its title, when anything.
pub struct Strip {
    pub tabs: Vec<StripTab>,
    pub selected: usize,
    pub ghost: Option<usize>,
    pub hot: Option<TabHit>,
    pub held: Option<TabHit>,
}

impl State {
    /// Whether `w` can be in a tab group: a mapped, resizable window with our frame that no other
    /// window owns and that has a task button. None can while `[windows] tabs` is off.
    pub fn tabbable(&self, w: WindowId) -> bool {
        self.config.window_tabs
            && self.win(w).is_some_and(|x| {
                x.mapped && x.has_frame() && !x.is_owned() && x.is_resizable() && !x.skips_taskbar()
            })
    }

    /// The tab windows `w`'s caption shows: its group's, and the ghost of a window held over it at
    /// its slot. None for a window in no group with nothing held over it.
    fn strip_windows(&self, w: WindowId) -> Option<(Vec<WindowId>, usize, Option<usize>)> {
        let group = self.tabs.groups.group_of(w).filter(|g| g.shown() == w);
        let held = self.tabs.drop.filter(|d| d.armed && d.target == w);
        if group.is_none() && held.is_none() {
            return None;
        }
        let (mut members, mut selected) = match group {
            Some(g) => (g.members.clone(), g.shown),
            None => (vec![w], 0),
        };
        let ghost = held.map(|d| {
            let slot = d.slot.min(members.len());
            members.insert(slot, d.dragged);
            if slot <= selected {
                selected += 1;
            }
            slot
        });
        Some((members, selected, ghost))
    }

    /// The tabs `w`'s caption draws, with icons `px` px square.
    pub fn strip_for(&mut self, w: WindowId, px: i32) -> Option<Strip> {
        let (members, selected, ghost) = self.strip_windows(w)?;
        let State { windows, icons, app_index, config, .. } = self;
        // A window without an icon gets the glyph its own caption draws.
        let mut fallback = None;
        let tabs = members
            .iter()
            .filter_map(|&m| windows.iter().find(|x| x.id == m))
            .map(|win| StripTab {
                title: crate::taskbar::task_title(app_index, windows, win),
                icon: crate::icon::window_icon(icons, app_index, win, px).or_else(|| {
                    let glyph = fallback.get_or_insert_with(|| {
                        std::sync::Arc::new(reprisekit::icon::fallback(&config.theme, px))
                    });
                    Some(glyph.clone())
                }),
            })
            .collect();
        let on_w = |h: Option<(WindowId, TabHit)>| h.filter(|h| h.0 == w).map(|h| h.1);
        Some(Strip { tabs, selected, ghost, hot: on_w(self.tabs.hot), held: on_w(self.tabs.held) })
    }

    fn strip_layout(&self, w: WindowId) -> Option<captiontabs::Layout> {
        let (members, _, _) = self.strip_windows(w)?;
        let win = self.win(w)?;
        Some(captiontabs::layout(&self.config.theme, &win.geom, members.len()))
    }

    /// `w`'s tab strip for a screen reader under `parent`, in the frame's coordinates; nothing
    /// when its caption draws no tabs.
    pub fn strip_access(&self, w: WindowId, tree: &mut Tree, parent: NodeId) {
        let (Some((members, selected, ghost)), Some(l)) =
            (self.strip_windows(w), self.strip_layout(w))
        else {
            return;
        };
        let titles: Vec<String> = members.iter().map(|&m| self.window_name(m)).collect();
        let tabs = CaptionTabs {
            tabs: (titles.iter()).map(|title| TabEntry { title, icon: None }).collect(),
            selected,
            ghost,
            ..CaptionTabs::default()
        };
        captiontabs::access(&tabs, &l, tree, parent, "tabs");
    }

    /// What on `w`'s tab strip layout point (`x`, `y`) is over, and the window of that tab.
    pub fn tab_at(&self, w: WindowId, x: f64, y: f64) -> Option<(TabHit, WindowId)> {
        self.tabs.groups.group_of(w).filter(|g| g.shown() == w)?;
        let (members, _, ghost) = self.strip_windows(w)?;
        let win = self.win(w)?;
        let l = self.strip_layout(w)?;
        let hit = captiontabs::hit(&l, x as i32 - win.x, y as i32 - win.y)?;
        if ghost == Some(hit.tab) {
            return None;
        }
        Some((hit, *members.get(hit.tab)?))
    }

    /// The slot in `target`'s tabs a window dropped at layout x `x` takes:
    /// the one its ghost tab would stand in under the pointer.
    fn drop_slot(&self, target: WindowId, x: f64) -> usize {
        let Some(win) = self.win(target) else {
            return usize::MAX;
        };
        let n = self.tabs.groups.members_of(target).len() + 1;
        let l = captiontabs::layout(&self.config.theme, &win.geom, n);
        captiontabs::slot_at(&l, x as i32 - win.x)
    }

    /// Light the tab the pointer is on, no other than a held one: `over` is the frame the pointer
    /// is over, or None. Redraws the captions whose lit tab changed.
    pub fn tab_hover(&mut self, over: Option<WindowId>, x: f64, y: f64) {
        let held = self.tabs.held.map(|(_, h)| h.tab);
        let hot = over
            .and_then(|w| self.tab_at(w, x, y).map(|(h, _)| (w, h)))
            .filter(|(_, h)| held.is_none_or(|tab| tab == h.tab));
        if hot == self.tabs.hot {
            return;
        }
        let was = std::mem::replace(&mut self.tabs.hot, hot);
        for w in [was.map(|h| h.0), hot.map(|h| h.0)].into_iter().flatten() {
            self.redraw_caption(w);
        }
    }

    /// Bring the windows in `members` in line with the groups: each one a group hides is hidden,
    /// each one it shows is shown, taking `lead`'s frame and state when it comes to show in
    /// `lead`'s place (it was hidden, or `lead` now is). The focus follows a focused window that
    /// went into hiding to the window shown in its place.
    pub(crate) fn retab(&mut self, members: &[WindowId], lead: Option<WindowId>) {
        self.session.owe();
        self.toplevels.dirty = true;
        self.redraw_changed(|s| s.retab_now(members, lead));
        self.redraw_taskbars();
        // Idle, as a member may be mid-teardown.
        if self.overview.view.is_some() {
            self.handle.insert_idle(|state| state.overview_refresh());
        }
    }

    fn retab_now(&mut self, members: &[WindowId], lead: Option<WindowId>) {
        // The tab that comes to show takes the lead's frame before the lead leaves fullscreen.
        let mut members = members.to_vec();
        members.sort_by_key(|&m| self.tabs.groups.is_hidden(m));
        let mut adopted = None;
        for &m in &members {
            let Some(win) = self.win(m) else {
                continue;
            };
            let was_hidden = win.tab_hidden;
            if self.tabs.groups.is_hidden(m) {
                if !was_hidden {
                    self.hide_tab(m);
                }
                if self.win(m).is_some_and(|x| x.fullscreen) {
                    self.set_fullscreen(m, false);
                    self.tabs.ask_fullscreen(m, true);
                }
            } else {
                let lead = lead.filter(|&l| {
                    l != m
                        && self.win(l).is_some()
                        && (was_hidden || self.tabs.groups.shown_of(l) == m)
                });
                if let Some(l) = lead {
                    if self.tabs.groups.shown_of(l) == m {
                        self.wm.snap.hand_over(l, m);
                    }
                    adopted = self.adopt_frame(m, l);
                }
                if was_hidden {
                    self.show_tab(m);
                }
                if let Some(l) = lead {
                    self.stack_in_place_of(m, l);
                }
            }
            self.redraw_frame(m);
        }
        for &m in &members {
            if !self.tabs.groups.is_hidden(m) && self.tabs.take_fullscreen(m) {
                self.set_fullscreen(m, true);
                // Its client has yet to draw at the size it adopted.
                if let Some(win) = self.win_mut(m).filter(|w| !w.maximized) {
                    win.saved_fullscreen = adopted.or(win.saved_fullscreen);
                }
            }
        }
        if let Some(f) = self.focused
            && self.tabs.groups.is_hidden(self.home(f))
        {
            let shown = self.tabs.groups.shown_of(self.home(f));
            self.focus_family(shown);
        }
    }

    /// Hide `m`, a window its group no longer shows, as a minimize does:
    /// its tree and the windows it owns go, and it is no longer active.
    fn hide_tab(&mut self, m: WindowId) {
        if self.interaction.acts_on(m) {
            self.cancel_interaction();
        }
        let Some(win) = self.win_mut(m) else {
            return;
        };
        win.tab_hidden = true;
        let tree = win.tree;
        if let Some(x) = win.x11() {
            crate::xwayland::tell("hidden", x.set_hidden(true));
        }
        self.wm.snap.leave_group(m);
        // Marked before the deactivation, which sends both in one configure.
        let suspended = self.mark_suspended(m);
        self.set_activated(m, false);
        self.scene.set_enabled(tree, false);
        self.show_children(m, false);
        if suspended {
            self.send_configure(m);
        }
        crate::idle::inhibition_changed(self);
    }

    fn show_tab(&mut self, m: WindowId) {
        let here = self.on_current_desktop(m);
        let Some(win) = self.win_mut(m) else {
            return;
        };
        win.tab_hidden = false;
        let show = win.mapped && !win.minimized && here;
        let tree = win.tree;
        if let Some(x) = win.x11() {
            crate::xwayland::tell("hidden", x.set_hidden(win.minimized));
        }
        self.scene.set_enabled(tree, show);
        self.show_children(m, show);
        if self.mark_suspended(m) {
            self.send_configure(m);
        }
        crate::idle::inhibition_changed(self);
    }

    /// Stack `m` where `lead` stands, when they share a layer; with the keyboard, in front.
    fn stack_in_place_of(&mut self, m: WindowId, lead: WindowId) {
        if self.holds_focus(m) {
            if let Some(tree) = self.win(m).map(|x| x.tree) {
                self.scene.raise_to_top(tree);
            }
            self.raise_children(m);
            return;
        }
        let (Some(a), Some(b)) = (self.win(m).map(|x| x.tree), self.win(lead).map(|x| x.tree))
        else {
            return;
        };
        if self.scene.parent(a) == self.scene.parent(b) {
            self.scene.place_above(a, b);
            self.raise_children(m);
        }
    }

    /// `lead`'s place, size and states outside fullscreen go to `m`, the minimized state only in a
    /// switch from tab `lead` to `m`. Returns the frame, which follows the client's commit.
    fn adopt_frame(&mut self, m: WindowId, lead: WindowId) -> Option<Rect> {
        let lead_hidden = self.tabs.groups.is_hidden(lead);
        // Lock-mode carries pass hidden tabs by, so a copy would go stale before `m` shows.
        let shown = !self.tabs.groups.is_hidden(m);
        let usable = self.usable_area_for_window(lead);
        let l = self.win(lead)?;
        let rect = frame_outside_fullscreen(
            l.frame_rect(),
            l.fullscreen,
            l.maximized,
            l.saved_fullscreen,
            usable,
        );
        let (maximized, saved, snapped, zone) = (l.maximized, l.saved, l.snapped, l.zone.clone());
        // A fullscreen lead keeps its frame's way with `saved_fullscreen`.
        let way = match l.fullscreen && !l.maximized {
            true => l.restore_ways[1].clone(),
            false => l.way.clone(),
        };
        let way = way.filter(|_| shown);
        let restore_ways =
            [&l.restore_ways[0], &l.restore_ways[2]].map(|k| k.clone().filter(|_| shown));
        let (desktop, sticky) = (l.desktop, l.sticky);
        let (minimized, minimized_at) = (l.minimized, l.minimized_at);
        if lead_hidden && let Some(l) = self.win_mut(lead) {
            l.minimized = false;
        }
        let metrics = self.config.theme.metrics.clone();
        let win = self.win_mut(m)?;
        win.x = rect.x;
        win.y = rect.y;
        win.saved = saved;
        win.snapped = snapped;
        win.zone = zone;
        win.way = way;
        [win.restore_ways[0], win.restore_ways[2]] = restore_ways;
        win.resize_anchor = None;
        if lead_hidden && win.tab_hidden {
            win.minimized = minimized;
            win.minimized_at = minimized_at;
        }
        if win.maximized != maximized {
            win.maximized = maximized;
            match &win.kind {
                Kind::Xdg(t) => t.with_pending_state(|s| {
                    if maximized {
                        s.states.set(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Maximized);
                    } else {
                        s.states.unset(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Maximized);
                    }
                }),
                Kind::X11(x) => crate::xwayland::tell("maximized", x.set_maximized(maximized)),
            }
        }
        let chrome = win.chrome();
        let (cw, ch) = reprisekit::frame::FrameGeometry::client_size_for_total(
            &metrics,
            rect.width,
            rect.height,
            maximized,
            chrome,
        );
        self.put_chain(m, desktop, sticky);
        self.relayout(m);
        // The way handed over above describes this very frame.
        self.request_size_kept(m, cw, ch);
        Some(rect)
    }

    /// Keep the tabs hidden behind `w`, when it is its group's shown window, on its frame: they
    /// move with it, and with `size` they also take its size and state. Sizes wait for the end of a
    /// drag resize, so hidden clients get one configure instead of one per motion.
    pub(crate) fn follow_tabs(&mut self, w: WindowId, size: bool) {
        let hidden = self.tabs.groups.hidden_behind(w);
        if hidden.is_empty() {
            return;
        }
        let Some(rect) = self.win(w).map(|x| x.frame_rect()) else {
            return;
        };
        for m in hidden {
            if size {
                self.adopt_frame(m, w);
                continue;
            }
            let Some(win) = self.win_mut(m) else {
                continue;
            };
            if (win.x, win.y) == (rect.x, rect.y) {
                continue;
            }
            win.x = rect.x;
            win.y = rect.y;
            let tree = win.tree;
            self.scene.set_position(tree, rect.x, rect.y);
            self.place_x11(m);
        }
    }

    pub fn select_tab(&mut self, m: WindowId) {
        if let Some(prev) = self.tabs.groups.select(m) {
            let members = self.tabs.groups.members_of(m);
            self.retab(&members, Some(prev));
        }
    }

    /// The `tab-next` and `tab-prev` binds: the focused window's group
    /// shows its next tab, or the one before.
    pub fn step_tab(&mut self, backwards: bool) {
        let Some(f) = self.focused else {
            return;
        };
        let home = self.home(f);
        if let Some(next) = self.tabs.groups.step(home, backwards) {
            self.select_tab(next);
            self.focus_family(next);
        }
    }

    /// Put `w` into `target`'s group at `slot` (past the end appends) and
    /// show it there: with `whole`, `w`'s own group comes along; otherwise
    /// `w` leaves it alone. Either must be [`State::tabbable`].
    pub fn join_tabs(&mut self, w: WindowId, target: WindowId, slot: usize, whole: bool) {
        if self.join_group(w, target, slot, whole, true) {
            self.bring_up_with(w, Keys::LastHolder);
        }
    }

    /// `join_tabs` without the focus, showing `w` only when `front`, else the tab that showed
    /// stays. Returns whether `w` joined.
    fn join_group(
        &mut self,
        w: WindowId,
        target: WindowId,
        slot: usize,
        whole: bool,
        front: bool,
    ) -> bool {
        if !self.tabbable(w) || !self.tabbable(target) {
            return false;
        }
        let groups = &self.tabs.groups;
        if groups.members_of(target).contains(&w) {
            return false;
        }
        let lead = groups.shown_of(target);
        // A rolled-up frame is no size to share.
        self.set_shaded(w, false);
        self.set_shaded(lead, false);
        if !whole && self.tabs.groups.group_of(w).is_some() {
            self.leave_tabs_quiet(w);
        }
        let desktop = self.desktop_of(w);
        if let Some((d, sticky)) = self.win(lead).map(|l| (l.desktop, l.sticky)) {
            self.put_chain(w, d, sticky);
        }
        if front {
            self.tabs.groups.join_at(w, target, slot);
        } else {
            self.tabs.groups.join_behind(w, target, slot);
        }
        let members = self.tabs.groups.members_of(w);
        self.regrouped(&members);
        self.retab(&members, Some(lead));
        if self.desktop_of(w) != desktop {
            self.desktops_changed();
        }
        true
    }

    fn regrouped(&mut self, members: &[WindowId]) {
        for &m in members {
            if let Some(win) = self.win_mut(m) {
                win.tab_pulled_out = false;
            }
        }
    }

    fn pulled_out(&mut self, w: WindowId) {
        if let Some(win) = self.win_mut(w) {
            win.tab_pulled_out = true;
        }
    }

    /// Put `w` into `target`'s group in front of `before` (at the end when None) and show `show`,
    /// else the tab that showed.
    fn join_claimed(
        &mut self,
        w: WindowId,
        target: WindowId,
        before: Option<WindowId>,
        show: Option<WindowId>,
    ) {
        let lead = self.tabs.groups.shown_of(target);
        let members = self.tabs.groups.members_of(target);
        let slot = before.and_then(|b| members.iter().position(|&m| m == b)).unwrap_or(usize::MAX);
        if self.join_group(w, target, slot, false, false) {
            self.select_tab(show.unwrap_or(lead));
        }
    }

    /// Restored window `w`, in a saved tab group before when `was`, joins the group it is back for
    /// in tab order, or steps off the one it left. Whether it joined.
    pub(crate) fn rejoin_tabs(&mut self, w: WindowId, was: bool) -> bool {
        match self.session.restoring.joining(w) {
            Claim::Join { target, before, show } => {
                let lead = self.tabs.groups.shown_of(target);
                self.leave_tabs_quiet(w);
                self.join_claimed(w, target, before, show.or(Some(lead)));
                true
            }
            Claim::First | Claim::None => {
                if was && self.leave_tabs_quiet(w) {
                    self.step_off_group(w);
                }
                false
            }
        }
    }

    /// A window that just mapped joins the tab group it belongs in: the restored session's group it
    /// is back for, or else the group of the oldest open window its `tab_group` rule names that was
    /// not pulled out of its group by hand (`rule_target`). It goes to the group's desktop. A
    /// restored app still short of its saved windows may start again (`session::settle_restart`).
    pub(crate) fn tab_on_map(&mut self, w: WindowId) {
        let Some(app) = self.win(w).map(|x| x.session_app()) else {
            return;
        };
        crate::session::settle_restart(self, &app);
        match self.session.restoring.joining(w) {
            Claim::First => {}
            Claim::Join { target, before, show } => self.join_claimed(w, target, before, show),
            Claim::None => {
                if let Some(l) = self.win_mut(w).and_then(|x| x.tab_leader.take()) {
                    self.join_next_to(w, l, true);
                } else if let Some(name) = self.win(w).and_then(|x| x.tab_group.clone()) {
                    let open = self.windows.iter().filter(|x| x.id != w && self.tabbable(x.id));
                    let open = open.map(|x| (x.id, x.tab_group.as_deref(), x.tab_pulled_out));
                    if let Some(t) = rule_target(open, &name) {
                        let front = self.joins_in_front(w, t);
                        self.join_group(w, t, usize::MAX, false, front);
                    }
                }
            }
        }
    }

    /// reprise-tabs-v1's join: `w` joins `leader`'s group as it maps, or now when it is mapped.
    pub(crate) fn join_leader(&mut self, w: WindowId, leader: WindowId) {
        match self.win(w).map(|x| x.mapped) {
            Some(true) => self.join_next_to(w, leader, false),
            Some(false) => {
                if let Some(win) = self.win_mut(w) {
                    win.tab_leader = Some(leader);
                }
            }
            None => {}
        }
    }

    /// `w` joins `leader`'s group right after it and takes the focus when a window of its own
    /// connection in the group had it. As `w` maps it shows as [`State::joins_in_front`] says;
    /// once mapped it shows only next to its own connection's tab, and a `w` with the focus
    /// that would go in behind does not join.
    fn join_next_to(&mut self, w: WindowId, leader: WindowId, mapping: bool) {
        let members = self.tabs.groups.members_of(leader);
        let had_focus =
            self.focused.is_some_and(|f| members.contains(&self.home(f)) && self.same_client(f, w));
        let slot = after(&members, leader);
        let front = if mapping {
            self.joins_in_front(w, leader)
        } else {
            let front = self.same_client(self.tabs.groups.shown_of(leader), w);
            if !front && self.holds_focus(w) {
                return;
            }
            front
        };
        if self.join_group(w, leader, slot, false, front) && front && had_focus {
            self.focus_family(w);
        }
    }

    /// Whether `w` joining `target`'s group as it maps shows in front: the group shows a window
    /// of `w`'s own Wayland connection, or `w` holds the focus. Else it goes in behind.
    fn joins_in_front(&self, w: WindowId, target: WindowId) -> bool {
        let shown = self.tabs.groups.shown_of(target);
        self.same_client(shown, w) || self.holds_focus(w)
    }

    fn holds_focus(&self, w: WindowId) -> bool {
        self.focused.is_some_and(|f| self.home(f) == w)
    }

    fn same_client(&self, a: WindowId, b: WindowId) -> bool {
        let client = |w| self.win(w).and_then(Window::wl_client).map(|c| c.id());
        client(a).is_some_and(|c| client(b) == Some(c))
    }

    /// Take `w` out of its group, the group showing another tab in its place when it showed; `w`
    /// keeps the group's frame. Returns whether it was in one.
    fn leave_tabs_quiet(&mut self, w: WindowId) -> bool {
        let Some(g) = self.tabs.groups.group_of(w).cloned() else {
            return false;
        };
        let lead = g.shown();
        if let Some(now) = self.tabs.groups.leave(w) {
            self.wm.snap.hand_over(w, now);
        }
        let mut all = g.members;
        // `w` itself shows again, in the group's frame when it was hidden.
        all.retain(|&m| m != w);
        all.insert(0, w);
        self.retab(&all, Some(lead));
        true
    }

    /// The window menu's "Remove from tab group": `w` leaves its group and stands on its own, a
    /// cascade step down and right of the group's frame unless maximized, and takes the focus.
    pub fn leave_tabs(&mut self, w: WindowId) {
        if !self.leave_tabs_quiet(w) {
            return;
        }
        self.pulled_out(w);
        self.step_off_group(w);
        self.bring_up_with(w, Keys::LastHolder);
    }

    /// `[windows] tabs` turned off: every group comes apart, each window
    /// that was hidden showing a cascade step off its group's frame.
    pub fn ungroup_all(&mut self) {
        self.end_tab_drop();
        while let Some(w) = self.tabs.groups.first_hidden() {
            self.leave_tabs_quiet(w);
            self.step_off_group(w);
        }
    }

    /// Moves `w` a cascade step down and right of its group's frame, unless maximized. A fullscreen
    /// window stays put and its unfullscreen lands there instead.
    fn step_off_group(&mut self, w: WindowId) {
        let Some(win) = self.win(w).filter(|x| !x.maximized) else {
            return;
        };
        let fullscreen = win.fullscreen;
        let m = &self.config.theme.metrics;
        let frame = if fullscreen { m.frame_width } else { win.geom.frame };
        let step = m.caption_height + 2 * frame;
        let r = match win.saved_fullscreen {
            Some(r) if fullscreen => r,
            _ => win.frame_rect(),
        };
        let area = self.usable_area_for_window(w);
        let (x, y) =
            crate::window::keep_inside((r.x + step, r.y + step), (r.width, r.height), area);
        if fullscreen {
            if let Some(win) = self.win_mut(w) {
                win.saved_fullscreen = Some(Rect::new(x, y, r.width, r.height));
            }
        } else {
            self.move_to(w, x, y);
        }
    }

    /// The window menu's "Add to tabs of" choices for `w`: every other window that can take tabs on
    /// the current desktop, outside `w`'s own group, a group's shown window only, in stacking order
    /// from the top.
    pub fn tab_targets(&self, w: WindowId) -> Vec<WindowId> {
        if !self.tabbable(w) {
            return Vec::new();
        }
        let own = self.tabs.groups.members_of(self.home(w));
        self.focus_order
            .iter()
            .rev()
            .copied()
            .filter(|&t| {
                !own.contains(&t)
                    && !self.tabs.groups.is_hidden(t)
                    && self.tabbable(t)
                    && self.on_current_desktop(t)
            })
            .collect()
    }

    /// Everything that remembers `w` lets it go; its group closes up around it, showing the next
    /// tab when `w` showed, which takes the focus `w` had (`was_focused`).
    pub(crate) fn forget_tabs(&mut self, w: WindowId, was_focused: bool) {
        if self.tabs.drop.is_some_and(|d| d.dragged == w || d.target == w) {
            self.end_tab_drop();
        }
        if self.tabs.hot.is_some_and(|h| h.0 == w) {
            self.tabs.hot = None;
        }
        if self.tabs.held.is_some_and(|h| h.0 == w) {
            self.tabs.held = None;
        }
        let Some(g) = self.tabs.groups.group_of(w).cloned() else {
            self.tabs.fullscreen_waits.retain(|&x| x != w);
            return;
        };
        let Some(now) = self.tabs.close_tab(w) else {
            return;
        };
        self.wm.snap.hand_over(w, now);
        if let Some(win) = self.win_mut(w) {
            win.tab_hidden = false;
        }
        let rest: Vec<WindowId> = g.members.into_iter().filter(|&m| m != w).collect();
        self.retab(&rest, Some(w));
        if was_focused && now != w {
            self.queue_family(now);
        }
    }

    /// Whether `w` joins the tabs under it on a release now.
    pub fn tab_drop_armed(&self, w: WindowId) -> bool {
        self.tabs.drop.is_some_and(|d| d.armed && d.dragged == w)
    }

    /// The shown window whose caption lies under layout point (`x`, `y`), leaving out `skip`: the
    /// top window there, when the point is on its title bar and it can take tabs. A window or a box
    /// among the windows over the caption hides it.
    fn caption_under(&self, skip: &[WindowId], x: f64, y: f64) -> Option<WindowId> {
        let m = &self.config.theme.metrics;
        for layer in [
            self.layers.fullscreen,
            self.layers.prompts,
            self.layers.popups,
            self.layers.on_top,
            self.layers.windows,
        ] {
            for &node in self.scene.children(layer).iter().rev() {
                if !self.scene.enabled(node) {
                    continue;
                }
                let id = match self.scene.find_data(node) {
                    Some((at, SceneOwner::Window(id))) if at == node => id,
                    Some((at, SceneOwner::Dialog(i))) if at == node => {
                        let rect = self.dialogs.views.get(*i).map(|v| v.rect());
                        if rect.is_some_and(|r| r.contains(x as i32, y as i32)) {
                            return None;
                        }
                        continue;
                    }
                    _ => continue,
                };
                if skip.contains(id) || skip.contains(&self.home(*id)) {
                    continue;
                }
                let Some(win) = self.win(*id) else {
                    continue;
                };
                if !win.frame_rect().contains(x as i32, y as i32) {
                    continue;
                }
                let on_title = matches!(win.hit_at(x, y, m), FrameHit::Title | FrameHit::Icon);
                return (on_title && self.tabbable(*id)).then_some(*id);
            }
        }
        None
    }

    /// After a settled motion of a move of `w`: note the caption under the pointer, arming it once
    /// the pointer has rested there for [`DROP_DELAY`]. On the snap bar's area no caption counts:
    /// the bar wins (`snapbarview::holds`), and so does the maximize drop at a top edge
    /// ([`State::pressed_to_top`]). Returns whether a release now would join a group, in which case
    /// the move snaps nowhere.
    pub fn track_tab_drop(&mut self, w: WindowId) -> bool {
        let pos = self.pointer_location();
        let on_bar = (self.output_under(pos.x, pos.y))
            .is_some_and(|o| crate::snapbarview::holds(self, &o, pos.x, pos.y));
        let snaps = on_bar || self.pressed_to_top(w, pos.x, pos.y);
        let target = if self.tabbable(w) && !snaps && !self.win(w).is_some_and(|x| x.maximized) {
            let skip = self.tabs.groups.members_of(w);
            self.caption_under(&skip, pos.x, pos.y)
        } else {
            None
        };
        match (self.tabs.drop, target) {
            (Some(d), Some(t)) if d.target == t && d.dragged == w => {
                let slot = self.drop_slot(t, pos.x);
                if let Some(d) = self.tabs.drop.as_mut() {
                    d.slot = slot;
                }
                if !d.armed && d.since.elapsed() >= DROP_DELAY {
                    self.arm_tab_drop();
                } else if d.armed && d.slot != slot {
                    self.redraw_caption(t);
                }
            }
            (_, Some(t)) => {
                self.end_tab_drop();
                self.tabs.drop = Some(Drop {
                    dragged: w,
                    target: t,
                    slot: self.drop_slot(t, pos.x),
                    since: Instant::now(),
                    armed: false,
                });
                self.tabs.timer = Some(crate::timers::once(&self.handle, DROP_DELAY, |state| {
                    state.tabs.timer = None;
                    let still = state.tabs.drop.filter(|d| !d.armed).is_some_and(|d| {
                            matches!(state.interaction, Interaction::Move { window, .. } if window == d.dragged)
                        });
                    if still {
                        state.track_tab_drop_rest();
                    }
                }));
            }
            (Some(_), None) => self.end_tab_drop(),
            (None, None) => {}
        }
        self.tab_drop_armed(w)
    }

    /// Whether a move of `w` at (`x`, `y`) presses against the top row of the output there, with
    /// no output above it: a drop maximizes, over a maximized window's caption too.
    fn pressed_to_top(&self, w: WindowId, x: f64, y: f64) -> bool {
        if !self.config.window_snapping.enabled || !self.win(w).is_some_and(|x| x.snappable()) {
            return false;
        }
        let Some(out) = self.output_under(x, y) else {
            return false;
        };
        let b = self.layout_box(Some(&out));
        let (px, py) = (x.floor() as i32, y.floor() as i32);
        py == b.y && self.outer_sides_at(&out, px, py).contains(Edges::TOP)
    }

    /// The delay ran out with the pointer at rest: arm the drop if the
    /// pointer is still over the same caption.
    fn track_tab_drop_rest(&mut self) {
        let Some(d) = self.tabs.drop else {
            return;
        };
        if self.track_tab_drop(d.dragged) {
            self.hide_snap_outline();
            if let Interaction::Move { snap, .. } = &mut self.interaction {
                *snap = None;
            }
        }
    }

    fn arm_tab_drop(&mut self) {
        let Some(d) = self.tabs.drop.as_mut() else {
            return;
        };
        d.armed = true;
        let d = *d;
        if let Some(tree) = self.win(d.dragged).map(|x| x.tree) {
            self.redraw_changed(|s| s.scene.set_opacity(tree, HELD_OPACITY));
        }
        self.redraw_caption(d.target);
    }

    /// Ends the drop without joining.
    pub fn end_tab_drop(&mut self) {
        if let Some(t) = self.tabs.timer.take() {
            self.handle.remove(t);
        }
        let Some(d) = self.tabs.drop.take() else {
            return;
        };
        if d.armed {
            if let Some(tree) = self.win(d.dragged).map(|x| x.tree) {
                self.redraw_changed(|s| s.scene.set_opacity(tree, 1.0));
            }
            self.redraw_caption(d.target);
        }
    }

    /// Joins `w` to the tabs under it when the drop is armed. Returns whether it joined.
    pub fn finish_tab_drop(&mut self, w: WindowId) -> bool {
        let d = self.tabs.drop.filter(|d| d.armed && d.dragged == w);
        self.end_tab_drop();
        let Some(d) = d else {
            return false;
        };
        self.join_tabs(d.dragged, d.target, d.slot, true);
        true
    }

    /// A press on tab `hit` of `window`'s caption, with `button`, whose tab is `member`'s. Left
    /// picks the tab and may drag it (or holds its close box), middle closes it, right opens its
    /// window menu at `at`. `double` is a second left click on the caption in time.
    pub fn tab_press(
        &mut self,
        window: WindowId,
        hit: TabHit,
        member: WindowId,
        button: u32,
        at: (i32, i32),
        double: bool,
    ) {
        use crate::input::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
        if button == BTN_LEFT && !hit.close && !double && member != window {
            // `window` goes behind without having the keyboard, or it would no longer give it to
            // its question when picked again ([`State::last_holder`]).
            self.select_tab(member);
            self.focus_family(member);
        } else {
            self.focus_window(window);
        }
        match button {
            BTN_MIDDLE => self.close_from_outside(&[member]),
            BTN_RIGHT => self.open_window_menu(member, at, false),
            BTN_LEFT if hit.close => {
                self.tabs.held = Some((window, hit));
                self.redraw_caption(window);
                self.interaction =
                    Interaction::TabPress { window, member, close: true, press: self.press_at };
            }
            BTN_LEFT if double => {
                let maximized = self.win(window).is_some_and(|w| w.maximized);
                self.set_maximized(window, !maximized);
            }
            BTN_LEFT => {
                self.tabs.held = Some((member, hit));
                self.interaction = Interaction::TabPress {
                    window: member,
                    member,
                    close: false,
                    press: self.press_at,
                };
            }
            _ => {}
        }
    }

    /// The pointer moved to (`x`, `y`) with a tab held: a close box lights while the pointer is on
    /// it; a tab dragged past `DRAG_PX` along the caption moves among the tabs, and dragged off the
    /// caption leaves the group and carries on as a move of its own window.
    pub fn tab_press_moved(&mut self, x: f64, y: f64) {
        let Interaction::TabPress { window, member, close, press } = self.interaction else {
            return;
        };
        self.tab_hover(Some(window), x, y);
        if close {
            return;
        }
        let slop = f64::from(crate::desktop::DRAG_PX);
        if (x - press.0).abs() < slop && (y - press.1).abs() < slop {
            return;
        }
        let Some(win) = self.win(window) else {
            return;
        };
        let cap = win.geom.caption;
        let band =
            Rect::new(win.x, win.y + cap.y - cap.height / 2, win.geom.total.0, 2 * cap.height);
        let in_group = self.tabs.groups.members_of(member).len() > 1;
        if in_group && band.contains(x as i32, y as i32) {
            if let Some(l) = self.strip_layout(window) {
                let slot = captiontabs::slot_at(&l, x as i32 - win.x);
                let before = self.tabs.groups.members_of(member);
                self.tabs.groups.reorder(member, slot);
                if self.tabs.groups.members_of(member) != before {
                    self.session.owe();
                    if let Some(h) = self.tabs.held.as_mut() {
                        h.1.tab = slot;
                    }
                    self.redraw_caption(window);
                }
            }
            return;
        }
        self.tabs.held = None;
        self.interaction = Interaction::Idle;
        if in_group {
            self.tabs.tear_off(member);
            self.leave_tabs_quiet(member);
            self.pulled_out(member);
            if let Some(tree) = self.win(member).map(|x| x.tree) {
                self.scene.raise_to_top(tree);
            }
            self.raise_children(member);
        }
        self.redraw_caption(window);
        let torn = self.tabs.torn.take();
        self.begin_move(member, true);
        self.tabs.torn = torn;
    }

    /// Escape undid the move of `w`, a tab torn off its group: it goes back
    /// to its tab, showing, while the member it left is still there.
    pub fn untear(&mut self, w: WindowId) {
        let Some(t) = self.tabs.take_torn(w) else {
            return;
        };
        if !self.tabbable(t.window) || !self.tabbable(t.beside) {
            return;
        }
        let lead = self.tabs.put_back(t);
        let members = self.tabs.groups.members_of(w);
        self.regrouped(&members);
        self.retab(&members, Some(lead));
        self.focus_family(w);
    }

    /// A press on a tab's close box closes its window when the release lands on the box too.
    pub fn tab_press_released(&mut self) {
        let Interaction::TabPress { window, member, close, .. } = self.interaction else {
            return;
        };
        let held = self.tabs.held.take();
        let at = self.pointer_location();
        let on =
            held.is_some() && self.tab_at(window, at.x, at.y).map(|(h, _)| (window, h)) == held;
        self.tab_hover(Some(window), at.x, at.y);
        self.redraw_caption(window);
        if close && on {
            self.close_from_outside(&[member]);
        }
    }

    pub fn tab_press_cancelled(&mut self, window: WindowId) {
        self.tabs.held = None;
        self.redraw_caption(window);
    }

    /// `windows` and every window in their tab groups, each once: what a
    /// desktop move or Show on All Desktops takes along.
    pub fn with_tab_groups(&self, windows: &[WindowId]) -> Vec<WindowId> {
        let mut all = Vec::new();
        for &w in windows {
            for m in self.tabs.groups.members_of(self.home(w)) {
                if !all.contains(&m) {
                    all.push(m);
                }
            }
            if !all.contains(&w) {
                all.push(w);
            }
        }
        all
    }
}

/// A window's frame rect when it is not fullscreen: the one it had before,
/// or the `usable` area when maximized underneath.
fn frame_outside_fullscreen(
    frame: Rect,
    fullscreen: bool,
    maximized: bool,
    saved_fullscreen: Option<Rect>,
    usable: Rect,
) -> Rect {
    match saved_fullscreen {
        _ if !fullscreen => frame,
        Some(r) => r,
        None if maximized => usable,
        None => frame,
    }
}

/// The window a new window of `tab_group` rule `name` joins, from the open
/// `windows` (id, rule name, pulled out by hand) oldest first.
fn rule_target<'a, T>(
    windows: impl IntoIterator<Item = (T, Option<&'a str>, bool)>,
    name: &str,
) -> Option<T> {
    windows
        .into_iter()
        .find(|&(_, n, pulled_out)| n == Some(name) && !pulled_out)
        .map(|(id, ..)| id)
}

/// The slot right after `leader` in its group's `members`; past the end appends.
fn after<T: PartialEq>(members: &[T], leader: T) -> usize {
    members.iter().position(|m| *m == leader).map_or(usize::MAX, |i| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::take_asked_outputs;

    #[test]
    fn a_joining_window_goes_right_after_its_leader() {
        assert_eq!(after(&[1, 2, 3], 2), 2);
        assert_eq!(after(&[1, 2, 3], 3), 3);
        assert_eq!(after(&[7], 7), 1, "a leader in no group starts one");
    }

    #[test]
    fn a_rule_passes_over_a_window_pulled_out_of_its_group() {
        let open = [
            (1, Some("shells"), true),
            (2, None, false),
            (3, Some("build"), false),
            (4, Some("shells"), false),
        ];
        assert_eq!(rule_target(open, "shells"), Some(4));
        assert_eq!(rule_target(open, "build"), Some(3));
        assert_eq!(rule_target(open, "mail"), None);
        assert_eq!(rule_target([(1, Some("shells"), true)], "shells"), None);
    }

    #[test]
    fn an_armed_tab_drop_asks_for_frames_only_where_its_windows_show() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let target = h.map_toplevel(&mut c, "target", 300, 200).id;
        let dragged = h.map_toplevel(&mut c, "dragged", 300, 200).id;
        h.state.tabs.drop =
            Some(Drop { dragged, target, slot: 1, since: Instant::now(), armed: false });
        take_asked_outputs();
        h.state.arm_tab_drop();
        assert_eq!(take_asked_outputs(), ["TEST-1"], "armed on TEST-1");
        h.state.end_tab_drop();
        assert_eq!(take_asked_outputs(), ["TEST-1"], "let go on TEST-1");
    }

    /// `dragged` held by its title, past [`DROP_DELAY`], at `y` over the caption of `target`,
    /// maximized on a lone output, left of the snap bar's area.
    fn held_over_a_maximized_caption(
        y: f64,
    ) -> (crate::harness::Harness, crate::harness::TestClient, WindowId, WindowId) {
        held_over_a_maximized_caption_by(300, y)
    }

    fn held_over_a_maximized_caption_by(
        width: i32,
        y: f64,
    ) -> (crate::harness::Harness, crate::harness::TestClient, WindowId, WindowId) {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let target = h.map_toplevel(&mut c, "target", 300, 200).id;
        h.state.set_maximized(target, true);
        h.roundtrip(&mut c);
        let dragged = h.map_toplevel(&mut c, "dragged", width, 200).id;
        h.state.move_to(dragged, 400, 300);
        h.roundtrip(&mut c);
        let win = h.state.win(dragged).expect("dragged");
        let cap = win.geom.caption;
        let (x, y0) = (win.x + cap.x + cap.width / 3, win.y + cap.y + cap.height / 2);
        h.pointer_to(f64::from(x), f64::from(y0));
        h.button(crate::harness::LEFT, true);
        let (x, y0) = (f64::from(x), f64::from(y0));
        for k in 1..=4 {
            let t = f64::from(k) / 4.0;
            h.pointer_to(x + (150.0 - x) * t, y0 + (y - y0) * t);
        }
        h.state.settle_moves();
        if let Some(d) = h.state.tabs.drop.as_mut() {
            d.since = Instant::now().checked_sub(DROP_DELAY).expect("an instant past the delay");
        }
        h.state.track_tab_drop(dragged);
        (h, c, target, dragged)
    }

    /// Of a maximized window.
    fn middle_of_the_caption() -> f64 {
        let (h, _, target, _) = held_over_a_maximized_caption(0.0);
        let win = h.state.win(target).expect("target");
        f64::from(win.y + win.geom.caption.y + win.geom.caption.height / 2)
    }

    #[test]
    fn a_drag_held_against_the_top_edge_over_a_maximized_caption_maximizes() {
        let (mut h, mut c, target, dragged) = held_over_a_maximized_caption(0.0);
        assert!(!h.state.tab_drop_armed(dragged), "no tab drop at the top row");
        h.button(crate::harness::LEFT, false);
        h.roundtrip(&mut c);
        assert!(h.state.win(dragged).expect("dragged").maximized);
        assert!(h.state.tabs.groups.group_of(target).is_none());
    }

    #[test]
    fn a_drag_held_on_a_maximized_caption_below_the_top_row_joins_its_tabs() {
        let (mut h, mut c, target, dragged) =
            held_over_a_maximized_caption(middle_of_the_caption());
        assert!(h.state.tab_drop_armed(dragged));
        h.button(crate::harness::LEFT, false);
        h.roundtrip(&mut c);
        let joined = h.state.tabs.groups.members_of(target);
        assert!(joined.contains(&dragged), "joined {target:?}'s tabs: {joined:?}");
    }

    #[test]
    fn a_small_window_dropped_among_tabs_opens_no_snap_layouts_by_itself() {
        let (mut h, mut c, _, _) = held_over_a_maximized_caption_by(180, middle_of_the_caption());
        h.button(crate::harness::LEFT, false);
        // Its own Maximize lies there until its program draws it as large as the group.
        let pos = h.state.pointer_location();
        let maximize = FrameHit::Button(reprisekit::frame::CaptionButton::Maximize);
        let hit = h.state.scene_hit(pos);
        assert!(matches!(hit, crate::input::Hit::Frame { hit, .. } if hit == maximize));
        assert!(!h.state.snap_picker.waits());
        h.pointer_to(pos.x + 1.0, pos.y);
        assert!(h.state.snap_picker.waits());
        h.roundtrip(&mut c);
        assert!(!h.state.snap_picker.waits());
    }

    /// `t` of the program `a` shows and holds the focus in a group with `b1` of the sandboxed
    /// program `b`.
    fn group_with_another_programs_tab() -> (
        crate::harness::Harness,
        [crate::harness::TestClient; 2],
        WindowId,
        crate::harness::Toplevel,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut a = h.connect_as(i32::MAX - 1300);
        let t = h.map_toplevel(&mut a, "term", 300, 200).id;
        let mut b = h.connect_sandboxed_as(i32::MAX - 1301);
        let b1 = h.map_toplevel(&mut b, "app", 300, 200);
        h.state.join_tabs(b1.id, t, usize::MAX, false);
        h.state.select_tab(t);
        h.state.focus_window(t);
        h.roundtrip(&mut b);
        assert_eq!(h.state.focused, Some(t));
        (h, [a, b], t, b1)
    }

    #[test]
    fn a_sandboxed_join_stays_behind_another_programs_tab() {
        let (mut h, [_a, mut b], t, b1) = group_with_another_programs_tab();
        let tabs = b.bind_tabs();
        let b2 = h.map_toplevel(&mut b, "app", 300, 200);
        assert_eq!(h.state.focused, Some(t), "b2 opened behind");
        h.state.move_to_desktop(&[b2.id], 1);
        let shells = &b.side.shells;
        tabs.join(&shells[b2.shell].toplevel, &shells[b1.shell].toplevel);
        h.roundtrip(&mut b);
        assert_eq!(h.state.tabs.groups.members_of(t), vec![t, b1.id, b2.id]);
        assert_eq!(h.state.desktop_of(b2.id), h.state.desktop_of(t));
        assert_eq!(h.state.tabs.groups.shown_of(t), t);
        assert_eq!(h.state.focused, Some(t));
    }

    #[test]
    fn a_focused_window_does_not_join_behind_another_programs_tab() {
        let (mut h, [_a, mut b], t, b1) = group_with_another_programs_tab();
        let tabs = b.bind_tabs();
        let b2 = h.map_toplevel(&mut b, "app", 300, 200);
        h.state.focus_window(b2.id);
        let shells = &b.side.shells;
        tabs.join(&shells[b2.shell].toplevel, &shells[b1.shell].toplevel);
        h.roundtrip(&mut b);
        assert_eq!(h.state.tabs.groups.members_of(t), vec![t, b1.id]);
        assert_eq!(h.state.tabs.groups.shown_of(t), t);
        assert_eq!(h.state.focused, Some(b2.id));
    }

    #[test]
    fn a_join_asked_before_the_map_stays_behind_another_programs_tab() {
        let (mut h, [_a, mut b], t, b1) = group_with_another_programs_tab();
        let tabs = b.bind_tabs();
        let b2 = h.map_toplevel_after(&mut b, "app", 300, 200, |hs, c, b2| {
            let shells = &c.side.shells;
            tabs.join(&shells[b2.shell].toplevel, &shells[b1.shell].toplevel);
            hs.roundtrip(c);
        });
        h.roundtrip(&mut b);
        assert_eq!(h.state.tabs.groups.members_of(t), vec![t, b1.id, b2.id]);
        assert_eq!(h.state.tabs.groups.shown_of(t), t);
        assert_eq!(h.state.focused, Some(t));
    }

    #[test]
    fn a_rolled_up_window_rolls_down_as_it_shares_tabs() {
        for rolled in [0, 1] {
            let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
            let [one, two] = ["one", "two"].map(|id| h.map_toplevel(&mut c, id, 300, 200));
            let height = h.state.win(one.id).unwrap().frame_rect().height;
            h.state.set_shaded([one, two][rolled].id, true);
            assert!(h.state.win([one, two][rolled].id).unwrap().shaded);
            h.state.join_tabs(two.id, one.id, usize::MAX, false);
            h.roundtrip(&mut c);
            for t in [one, two] {
                let win = h.state.win(t.id).unwrap();
                assert!(!win.shaded, "{rolled}");
                assert_eq!(win.frame_rect().height, height, "{rolled}");
            }
        }
    }

    #[test]
    fn a_tab_command_on_a_minimized_window_brings_its_group_up() {
        for minimized in [0, 1] {
            let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
            let [one, two] = ["one", "two"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
            let up = |h: &crate::harness::Harness, w| {
                let win = h.state.win(w).unwrap();
                !win.minimized && h.state.scene.enabled(win.tree) && h.state.focused == Some(w)
            };
            h.state.set_minimized([one, two][minimized], true);
            h.state.join_tabs(two, one, usize::MAX, false);
            assert!(up(&h, two), "joined, {minimized}");
            h.state.step_tab(false);
            assert!(up(&h, one), "stepped, {minimized}");
            h.state.set_minimized(one, true);
            h.state.leave_tabs(one);
            assert!(up(&h, one), "left, {minimized}");
        }
    }

    #[test]
    fn a_join_next_to_its_own_programs_shown_tab_shows_and_takes_the_focus() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let tabs = c.bind_tabs();
        let one = h.map_toplevel(&mut c, "app", 300, 200);
        let two = h.map_toplevel(&mut c, "app", 300, 200);
        h.state.join_tabs(two.id, one.id, usize::MAX, false);
        h.state.select_tab(one.id);
        h.state.focus_window(one.id);
        let three = h.map_toplevel(&mut c, "app", 300, 200);
        h.state.focus_window(one.id);
        h.state.move_to_desktop(&[three.id], 1);
        let shells = &c.side.shells;
        tabs.join(&shells[three.shell].toplevel, &shells[one.shell].toplevel);
        h.roundtrip(&mut c);
        let groups = &h.state.tabs.groups;
        assert_eq!(groups.members_of(one.id), vec![one.id, three.id, two.id]);
        assert_eq!(groups.shown_of(one.id), three.id);
        let tree = h.state.win(three.id).unwrap().tree;
        assert!(h.state.scene.enabled(tree), "it is drawn on the group's desktop");
        assert_eq!(h.state.focused, Some(three.id));
    }

    #[test]
    fn a_tab_behind_another_is_suspended_until_it_shows() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let a = h.map_toplevel(&mut c, "a", 300, 200).id;
        let b = h.map_toplevel(&mut c, "b", 300, 200).id;
        let suspended = |h: &crate::harness::Harness, w| h.state.win(w).unwrap().suspended();
        h.state.join_tabs(b, a, 1, true);
        h.roundtrip(&mut c);
        assert!(suspended(&h, a));
        assert!(!suspended(&h, b));
        h.state.select_tab(a);
        assert!(!suspended(&h, a));
        assert!(suspended(&h, b));
        let x = h.connect_x11();
        let [a, b] = ["a", "b"].map(|class| h.map_x11(&x, class, 300, 200));
        let hidden =
            |h: &crate::harness::Harness| h.state.win(a).unwrap().x11().unwrap().is_hidden();
        h.state.join_tabs(b, a, 1, true);
        h.state.move_to_desktop(&[a], 1);
        assert!(hidden(&h));
        h.hide_x11(&x, b);
        assert!(!hidden(&h), "on a desktop that is not shown");
    }

    #[test]
    fn a_tab_switch_asks_for_frames_only_where_its_group_shows() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "a", 300, 200).id;
        let b = h.map_toplevel(&mut c, "b", 300, 200).id;
        h.state.join_tabs(b, a, 1, true);
        h.roundtrip(&mut c);
        assert_eq!(h.state.tabs.groups.shown_of(a), b);
        take_asked_outputs();
        // Every bar shows the task buttons; held, the asks are the windows' own.
        let asked = h.state.hold_taskbars(|s| {
            s.select_tab(a);
            take_asked_outputs()
        });
        assert_eq!(h.state.tabs.groups.shown_of(a), a);
        assert_eq!(asked, ["TEST-1"]);
    }

    #[test]
    fn a_hidden_tabs_fullscreen_request_waits_until_it_shows() {
        let (a, b, lone) = (WindowId::next(), WindowId::next(), WindowId::next());
        let mut t = TabView::default();
        t.groups.join(b, a);
        t.groups.select(a);
        assert!(t.ask_fullscreen(a, true), "the shown tab goes fullscreen");
        assert!(t.ask_fullscreen(lone, true), "a window in no group too");
        assert!(!t.ask_fullscreen(b, true));
        assert!(!t.take_fullscreen(a));
        assert!(t.take_fullscreen(b));
        assert!(!t.take_fullscreen(b), "taken once");
    }

    #[test]
    fn a_hidden_tabs_unfullscreen_drops_its_wait() {
        let (a, b) = (WindowId::next(), WindowId::next());
        let mut t = TabView::default();
        t.groups.join(b, a);
        t.groups.select(a);
        assert!(!t.ask_fullscreen(b, true));
        assert!(!t.ask_fullscreen(b, false));
        assert!(!t.take_fullscreen(b));
    }

    #[test]
    fn fullscreen_stays_with_its_tab_and_the_next_one_shows_as_it_was() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1280, 720);
        let mut c = h.connect();
        let [a, b] = ["a", "b"].map(|t| h.map_titled(&mut c, "t", t, (400, 300)));
        h.state.move_to(a.id, 200, 100);
        h.state.join_tabs(b.id, a.id, 1, false);
        h.state.select_tab(a.id);
        let full = |h: &crate::harness::Harness, w: WindowId| h.state.win(w).unwrap().fullscreen;
        let at = |h: &crate::harness::Harness, w: WindowId| {
            let r = h.state.win(w).unwrap().frame_rect();
            (r.x, r.y)
        };
        h.state.set_fullscreen(a.id, true);
        h.state.select_tab(b.id);
        assert!(!full(&h, b.id));
        assert_eq!(at(&h, b.id), (200, 100), "in the group's place");
        h.state.move_to(b.id, 300, 150);
        h.state.select_tab(a.id);
        assert!(full(&h, a.id), "a is back as it was");
        h.state.set_fullscreen(a.id, false);
        assert_eq!(at(&h, a.id), (300, 150), "and leaves to the group's place");
        h.state.set_fullscreen(a.id, true);
        c.destroy(a);
        h.roundtrip(&mut c);
        assert!(!full(&h, b.id), "also when a closes");
        assert_eq!(at(&h, b.id), (300, 150));
    }

    #[test]
    fn a_tab_shown_in_a_fullscreen_tabs_place_takes_the_frame_from_before_fullscreen() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let before = Rect::new(200, 150, 800, 500);
        let usable = Rect::new(0, 0, 1920, 1050);
        assert_eq!(frame_outside_fullscreen(screen, true, false, Some(before), usable), before);
        assert_eq!(
            frame_outside_fullscreen(screen, true, true, None, usable),
            usable,
            "maximized underneath: the usable area"
        );
        assert_eq!(frame_outside_fullscreen(before, false, false, None, usable), before);
    }

    #[test]
    fn a_torn_tab_goes_back_to_its_slot_showing() {
        let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
        let mut t = TabView::default();
        t.groups.join(b, a);
        t.groups.join(c, a);
        t.groups.select(b);
        t.tear_off(b);
        t.groups.leave(b);
        assert_eq!(t.groups.members_of(a), vec![a, c]);
        assert_eq!(t.take_torn(c), None, "only the torn window's move");
        let torn = t.take_torn(b).expect("b was torn off");
        assert_eq!(t.take_torn(b), None, "taken once");
        assert_eq!(t.put_back(torn), c, "c showed while b was out");
        assert_eq!(t.groups.members_of(a), vec![a, b, c]);
        assert_eq!(t.groups.shown_of(a), b);
    }

    #[test]
    fn a_torn_tab_of_two_makes_the_group_again() {
        let (a, b) = (WindowId::next(), WindowId::next());
        let mut t = TabView::default();
        t.groups.join(b, a);
        t.groups.select(a);
        t.tear_off(a);
        t.groups.leave(a);
        assert!(t.groups.group_of(b).is_none());
        let torn = t.take_torn(a).expect("a was torn off");
        t.put_back(torn);
        assert_eq!(t.groups.members_of(b), vec![a, b], "a back in the first slot");
        assert_eq!(t.groups.shown_of(b), a);
        t.tear_off(a);
        t.forget_torn();
        assert_eq!(t.take_torn(a), None, "a new move forgets the tear-off");
    }

    /// Two windows sharing tabs, the group's shown one, and a point on the tab `on` finds.
    fn tab_point(
        h: &mut crate::harness::Harness,
        shown: WindowId,
        on: impl Fn(TabHit) -> bool,
    ) -> (f64, f64, WindowId) {
        let r = h.state.win(shown).expect("window").frame_rect();
        let caption = h.state.win(shown).expect("window").geom.caption;
        (r.x..r.right())
            .flat_map(|x| (r.y..r.y + caption.y + caption.height).map(move |y| (x, y)))
            .find_map(|(x, y)| {
                let (x, y) = (f64::from(x), f64::from(y));
                let (hit, m) = h.state.tab_at(shown, x, y)?;
                on(hit).then_some((x, y, m))
            })
            .expect("a tab there")
    }

    #[test]
    fn no_other_tab_lights_while_a_close_box_is_held() {
        let (mut h, mut c, a) =
            crate::harness::Harness::new().screen_and_window("test.a", 500, 300);
        let b = h.map_toplevel(&mut c, "test.b", 500, 300);
        h.state.join_tabs(b.id, a.id, usize::MAX, false);
        h.roundtrip(&mut c);
        let shown = h.state.tabs.groups.shown_of(a.id);
        let (x, y, _) = tab_point(&mut h, shown, |t| t == TabHit { tab: 0, close: true });
        let (x1, y1, _) = tab_point(&mut h, shown, |t| t == TabHit { tab: 1, close: false });
        let lit = |h: &crate::harness::Harness| h.state.tabs.hot.map(|(_, t)| t.tab);
        h.pointer_to(x, y);
        h.button(crate::input::BTN_LEFT, true);
        assert_eq!(lit(&h), Some(0));
        h.pointer_to(x1, y1);
        assert_eq!(lit(&h), None);
        h.button(crate::input::BTN_LEFT, false);
        assert_eq!(lit(&h), Some(1), "let go, the tab under the pointer lights");
    }

    #[test]
    fn a_click_on_a_tabs_close_box_closes_it_without_the_pointer_moving_there() {
        let (mut h, mut c, a) =
            crate::harness::Harness::new().screen_and_window("test.a", 500, 300);
        let b = h.map_toplevel(&mut c, "test.b", 500, 300);
        h.state.join_tabs(b.id, a.id, usize::MAX, false);
        h.roundtrip(&mut c);
        let shown = h.state.tabs.groups.shown_of(a.id);
        let (x, y, member) = tab_point(&mut h, shown, |t| t.close);
        h.pointer_to(512.0, 700.0);
        crate::access::click(&mut h.state, (x, y), crate::input::BTN_LEFT);
        h.roundtrip(&mut c);
        let shell = [a, b].into_iter().find(|t| t.id == member).expect("a tab").shell;
        assert_eq!(c.side.closes, [shell]);
    }
}
