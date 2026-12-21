//! Virtual desktops. Every output shows the same one. A window is on one desktop unless sticky, and a dialog goes with its owner. Windows of other desktops keep their place and state; only their scene trees are disabled.

use smithay::backend::input::InputTime;

use crate::compositor::State;
use crate::window::WindowId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Prev,
    Next,
    /// Desktop `n`, from 0.
    To(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desktops {
    pub count: usize,
    pub current: usize,
}

impl Desktops {
    pub fn new(count: usize) -> Desktops {
        Desktops {
            count: count.max(1),
            current: 0,
        }
    }

    /// More than one desktop: the pager, the window menu's desktop rows and the ext-workspace global exist.
    pub fn enabled(&self) -> bool {
        self.count > 1
    }

    /// `count` desktops (at least one), keeping the current one or the last when it is gone.
    pub fn resized(self, count: usize) -> Desktops {
        let count = count.max(1);
        Desktops {
            count,
            current: self.current.min(count - 1),
        }
    }

    /// The desktop `s` leads to; None past either end, which do not wrap, for a desktop past the
    /// count and for the current one.
    pub fn step(&self, s: Step) -> Option<usize> {
        match s {
            Step::Prev => self.current.checked_sub(1),
            Step::Next => Some(self.current + 1).filter(|&n| n < self.count),
            Step::To(n) => (n < self.count && n != self.current).then_some(n),
        }
    }
}

/// The desktop `steps` wheel steps from the current one, positive (up) towards the first; None when it
/// is the current one. The ends hold, as the keybinds' steps do.
pub fn wheel_target(d: Desktops, steps: i32) -> Option<usize> {
    let last = d.count.saturating_sub(1) as i64;
    let n = (d.current as i64 - i64::from(steps)).clamp(0, last) as usize;
    (n != d.current).then_some(n)
}

/// Which of `count` desktops hold a window asking for attention, other than `current`, whose own taskbar shows it. `windows` gives each window's desktop (None: all) and attention flag.
/// The window titles a pager tip lists at most.
pub const PAGER_TIP_WINDOWS: usize = 10;

pub fn attention(
    count: usize,
    current: usize,
    windows: impl IntoIterator<Item = (Option<usize>, bool)>,
) -> Vec<bool> {
    let mut v = vec![false; count];
    for (d, asks) in windows {
        if let Some(d) = d
            && asks
            && d != current
            && let Some(slot) = v.get_mut(d)
        {
            *slot = true;
        }
    }
    v
}

impl State {
    /// The top of `w`'s owner chain (`w` itself without an owner): the window whose desktop a dialog follows.
    pub fn home(&self, w: WindowId) -> WindowId {
        let mut at = w;
        // A parent cycle ends after one lap of the window list.
        for _ in 0..=self.windows.len() {
            match self.parent_window(at) {
                Some(p) => at = p,
                None => break,
            }
        }
        at
    }

    pub fn desktop_of(&self, w: WindowId) -> Option<usize> {
        let home = self.win(self.home(w))?;
        (!home.sticky).then_some(home.desktop)
    }

    /// Puts `w` and every window below it on the desktop (or every desktop) of its
    /// [`State::home`].
    pub(crate) fn take_home_desktop(&mut self, w: WindowId) {
        if let Some((desktop, sticky)) = (self.win(self.home(w))).map(|h| (h.desktop, h.sticky)) {
            self.put_chain(w, desktop, sticky);
        }
    }

    /// Puts `home` and every window below it on `desktop`, or every desktop. A dialog's own
    /// fields decide once it stops following its chain.
    pub(crate) fn put_chain(&mut self, home: WindowId, desktop: usize, sticky: bool) {
        self.toplevels.dirty = true;
        for w in self.with_chain_below(home) {
            if let Some(win) = self.win_mut(w) {
                (win.desktop, win.sticky) = (desktop, sticky);
            }
        }
    }

    pub fn on_current_desktop(&self, w: WindowId) -> bool {
        self.desktop_of(w)
            .is_none_or(|d| d == self.desktops.current)
    }

    /// Whether `w` or one up its owner chain is minimized, or a tab its group hides: an owned window hides with its owner.
    pub fn minimized_along_chain(&self, w: WindowId) -> bool {
        let mut at = w;
        for _ in 0..=self.windows.len() {
            if self.win(at).is_some_and(|x| x.hidden()) {
                return true;
            }
            match self.parent_window(at) {
                Some(p) => at = p,
                None => return false,
            }
        }
        false
    }

    /// Restores, without focus, each minimized window up `w`'s owner chain, so `w` can show; each
    /// stops asking for attention.
    pub fn restore_owners(&mut self, w: WindowId) {
        let mut at = w;
        for _ in 0..=self.windows.len() {
            let Some(p) = self.parent_window(at) else {
                return;
            };
            if self.win(p).is_some_and(|x| x.minimized) {
                self.restore_unfocused(p);
                if self.clear_attention(p) {
                    self.redraw_taskbars();
                }
            }
            at = p;
        }
    }

    /// Bring every window in line with the current desktop: a snapped window moved off its group's desktop leaves the group and a group on every desktop moves to the one shown, a mapped window's tree is enabled when it is on it and nothing up its owner chain is minimized. A window leaving the screen loses any move, held task button or window menu, and the focused one loses focus (the caller hands it on); one arriving joins an open 3D switcher.
    pub fn desktops_changed(&mut self) {
        self.hold_taskbars(Self::bring_in_line);
    }

    fn bring_in_line(&mut self) {
        self.session.owe();
        self.toplevels.dirty = true;
        self.wm.snap.desktop = self.desktops.current;
        let desktops: Vec<(WindowId, Option<usize>)> = (self.windows.iter())
            .map(|w| (w.id, self.desktop_of(w.id)))
            .collect();
        (self.wm.snap).settle_desktops(|w| desktops.iter().find(|d| d.0 == w)?.1);
        let all: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|w| w.mapped)
            .map(|w| w.id)
            .collect();
        for w in all {
            let here = self.on_current_desktop(w);
            if !here {
                self.cancel_interaction_for(w);
                self.end_task_press_for(w);
                self.close_window_menu_for(w);
                crate::taskpreview::forget_window(self, w);
                crate::snappickerview::forget_window(self, w);
                self.switcher_forget(crate::switcherview::Entry::Window(w));
            }
            let show = here && !self.minimized_along_chain(w);
            if let Some(tree) = self.win(w).map(|x| x.tree) {
                self.scene.set_enabled(tree, show);
            }
        }
        if let Some(f) = self.focused
            && (!self.on_current_desktop(f) || self.minimized_along_chain(f))
        {
            self.drop_window_focus();
        }
        crate::idle::inhibition_changed(self);
        self.flip_join();
        self.overview_refresh();
        self.redraw_taskbars();
        self.redraw_all();
    }

    pub fn show_desktop(&mut self, n: usize) -> bool {
        self.show_desktop_as(n, true)
    }

    /// `show_desktop`, starting the switch animation when `animate` (a swipe's slide is already on screen).
    fn show_desktop_as(&mut self, n: usize, animate: bool) -> bool {
        let d = &mut self.desktops;
        if n >= d.count || n == d.current {
            return false;
        }
        log::info!("desktop {} of {}", n + 1, d.count);
        // The switch animation takes its stills before `current` changes.
        if animate {
            self.switch_leaving();
        }
        self.desktops.current = n;
        self.desktops_changed();
        self.desktop_wallpaper_switched();
        true
    }

    /// Switch to desktop `n`: the top window of its focus order takes focus. Refused under the lock.
    pub fn switch_desktop(&mut self, n: usize) {
        self.switch_desktop_as(n, true);
    }

    /// `switch_desktop`, which only the user's acts reach (a key, the pager, a swipe, a workspace
    /// client, an X11 pager): a turn ([`crate::activation::Turns`]) when the keyboard moves to
    /// another window.
    pub fn switch_desktop_as(&mut self, n: usize, animate: bool) {
        let shown = self.hold_taskbars(|s| {
            let before = s.focused;
            let shown = !s.desktop_locked() && s.show_desktop_as(n, animate);
            if shown {
                s.desktop_pressed = false;
                s.focus_top();
                if s.focused != before {
                    s.input_to_reprise();
                }
            }
            shown
        });
        if !shown {
            return;
        }
        self.repoint(self.pointer_location(), InputTime::now());
    }

    /// Switch to the desktop `step` leads to, taking the focused window's family with it when `carry` is set (a window on all desktops stays put).
    pub fn step_desktop(&mut self, step: Step, carry: bool) {
        let Some(n) = self.desktops.step(step) else {
            return;
        };
        if carry && let Some(f) = self.focused {
            for w in self.with_tab_groups(&[f]) {
                let home = self.home(w);
                if self.win(home).is_some_and(|h| !h.sticky) {
                    self.put_chain(home, n, false);
                }
            }
        }
        self.switch_desktop(n);
    }

    /// Whether the wheel over `hit` steps desktops: the pager always, the empty desktop or its icons with
    /// `[workspaces] wheel_on_desktop`.
    pub fn wheels_desktops(&self, hit: &crate::input::Hit) -> bool {
        use crate::input::Hit;
        use reprisekit::taskbar::TaskbarHit;
        self.desktops.enabled()
            && match hit {
                Hit::Taskbar {
                    hit: TaskbarHit::Pager(_),
                    ..
                } => true,
                Hit::Desktop { .. } => self.config.wheel_on_desktop,
                _ => false,
            }
    }

    /// A wheel event over the pager or the desktop: wheel up switches to the previous desktop, down to the next, a
    /// touchpad every [`reprisekit::pointer::TOUCH_STEP`] of travel.
    pub fn desktop_wheel(&mut self, discrete: i32, continuous: f64) {
        let steps = -self.desktop_wheel.notches(discrete, continuous);
        if let Some(n) = wheel_target(self.desktops, steps) {
            self.switch_desktop(n);
        }
    }

    /// Put `windows` (with owners and dialogs) on desktop `n`, staying on the current one; one on every desktop stays put. The next window here takes focus if it was theirs.
    pub fn move_to_desktop(&mut self, windows: &[WindowId], n: usize) {
        self.move_windows_to_desktop(windows, n, false);
    }

    /// [`Self::move_to_desktop`] for the user's own move (window menu, jump list, window list,
    /// pager drop, overview): each window moved stops asking for attention, since the user has
    /// seen it, so `n`'s pager number does not light up.
    pub fn move_seen_to_desktop(&mut self, windows: &[WindowId], n: usize) {
        self.move_windows_to_desktop(windows, n, true);
    }

    fn move_windows_to_desktop(&mut self, windows: &[WindowId], n: usize, seen: bool) {
        if n >= self.desktops.count {
            return;
        }
        let mut moved = false;
        for w in self.with_tab_groups(windows) {
            let home = self.home(w);
            if self.win(home).is_some_and(|h| !h.sticky && h.desktop != n) {
                if seen {
                    for m in self.with_chain_below(home) {
                        self.clear_attention(m);
                    }
                }
                self.put_chain(home, n, false);
                moved = true;
                self.shown_desktops.forget(home);
            }
        }
        if !moved {
            return;
        }
        self.hold_taskbars(|s| {
            s.desktops_changed();
            if s.focused.is_none() {
                s.focus_top();
            }
        });
        self.repoint(self.pointer_location(), InputTime::now());
    }

    pub fn set_all_desktops(&mut self, w: WindowId, on: bool) {
        let current = self.desktops.current;
        if self.win(self.home(w)).is_none_or(|h| h.sticky == on) {
            return;
        }
        for m in self.with_tab_groups(&[w]) {
            let home = self.home(m);
            self.put_chain(home, current, on);
        }
        self.desktops_changed();
    }

    /// Change to `count` desktops (`[workspaces] count` on reload). Windows on a removed desktop move to the last one left, and so does the current desktop.
    pub fn set_desktop_count(&mut self, count: usize) {
        let d = self.desktops.resized(count);
        if d == self.desktops {
            return;
        }
        log::info!("desktop count {}", d.count);
        for w in &mut self.windows {
            w.desktop = w.desktop.min(d.count - 1);
        }
        self.desktops = d;
        self.shown_desktops.resized(d.count);
        self.workspaces_resized();
        self.desktops_changed();
        self.desktop_wallpaper_switched();
        if self.focused.is_none() {
            self.focus_top();
        }
        self.repoint(self.pointer_location(), InputTime::now());
    }

    /// Desktop `n`'s name, "Desktop n+1" without one.
    pub fn desktop_name(&self, n: usize) -> String {
        crate::config::desktop_name(&self.config.workspace_names, n)
    }

    /// Name desktop `n` (empty for its number) at once and in `config.toml`.
    pub fn rename_desktop(&mut self, n: usize, name: String) {
        let names = &mut self.config.workspace_names;
        if names.get(n).map_or("", |s| s.trim()) == name {
            return;
        }
        if names.len() <= n {
            names.resize(n + 1, String::new());
        }
        names[n] = name;
        self.toplevels.dirty = true;
        while names.last().is_some_and(|s| s.trim().is_empty()) {
            names.pop();
        }
        let saved: toml_edit::Array = names.iter().map(String::as_str).collect();
        let key = repriseconf::key("workspaces", "names");
        crate::configwrite::save_value(&self.config_path, key, toml_edit::Value::Array(saved));
        self.redraw_taskbars();
        self.redraw_changed(|s| s.draw_overview_rows());
    }

    pub fn pager_buttons(&self) -> Vec<reprisekit::taskbar::PagerButton> {
        let d = self.desktops;
        if !d.enabled() {
            return Vec::new();
        }
        let asks = self
            .windows
            .iter()
            .filter(|w| w.mapped && w.attention.is_some())
            .map(|w| (self.desktop_of(w.id), true));
        let mut occupied = vec![false; d.count];
        for w in self.windows.iter().filter(|w| self.has_task_button(w)) {
            if let Some(slot) = self.desktop_of(w.id).and_then(|n| occupied.get_mut(n)) {
                *slot = true;
            }
        }
        attention(d.count, d.current, asks)
            .into_iter()
            .zip(occupied)
            .enumerate()
            .map(
                |(i, (attention, occupied))| reprisekit::taskbar::PagerButton {
                    current: i == d.current,
                    attention,
                    occupied,
                },
            )
            .collect()
    }

    /// The pager tip of desktop `n`: its name, then the title of each window it holds (one with a
    /// task button, not on every desktop), the first [`PAGER_TIP_WINDOWS`] of them.
    pub fn pager_tip(&self, n: usize) -> String {
        let titles: Vec<String> = (self.windows.iter())
            .filter(|w| self.has_task_button(w) && self.desktop_of(w.id) == Some(n))
            .map(|w| crate::winmenu::short_title(w.shown_title()))
            .collect();
        let mut lines = vec![self.desktop_name(n)];
        lines.extend(titles.iter().take(PAGER_TIP_WINDOWS).cloned());
        if titles.len() > PAGER_TIP_WINDOWS {
            let count = titles.len() - PAGER_TIP_WINDOWS;
            lines.push(reprisekit::tr!("bar-tip-pager-more", count = count));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resize_keeps_the_current_desktop_or_takes_the_last() {
        let d = Desktops {
            count: 4,
            current: 2,
        };
        assert_eq!(
            d.resized(6),
            Desktops {
                count: 6,
                current: 2
            }
        );
        assert_eq!(
            d.resized(2),
            Desktops {
                count: 2,
                current: 1
            }
        );
        assert_eq!(
            d.resized(0),
            Desktops {
                count: 1,
                current: 0
            }
        );
        assert!(!d.resized(1).enabled());
    }

    #[test]
    fn a_renamed_desktop_shows_its_name_and_an_emptied_one_its_number() {
        let mut h = crate::harness::Harness::new();
        assert_eq!(h.state.desktop_name(1), "Desktop 2");
        h.state.rename_desktop(1, "Chat".into());
        assert_eq!(h.state.config.workspace_names, ["", "Chat"]);
        assert_eq!(h.state.desktop_name(1), "Chat");
        assert_eq!(h.state.desktop_name(0), "Desktop 1");
        h.state.rename_desktop(0, "Work".into());
        h.state.rename_desktop(1, String::new());
        assert_eq!(
            h.state.config.workspace_names,
            ["Work"],
            "trailing empty names go"
        );
        h.output("A-1", 800, 600);
        let bar = h.state.bars[0].tree;
        let tip =
            crate::tooltip::label_for(&h.state, bar, reprisekit::taskbar::TaskbarHit::Pager(0));
        assert_eq!(tip.as_deref(), Some("Work"));
    }

    #[test]
    fn a_carried_window_takes_its_tabs_to_the_next_desktop() {
        let config = crate::config::Config {
            base: repriseconf::config::Config {
                workspaces: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 500, 300);
        let b = h.map_toplevel(&mut c, "test.b", 500, 300);
        h.state.join_tabs(b.id, a.id, usize::MAX, false);
        h.roundtrip(&mut c);
        h.state.focus_window(a.id);
        h.state.step_desktop(Step::Next, true);
        assert_eq!(h.state.desktops.current, 1, "the view follows");
        for t in [a, b] {
            assert_eq!(
                h.state.win(t.id).expect("window").desktop,
                1,
                "{t:?} is carried"
            );
        }
        let shown = h.state.task_windows();
        assert!(
            shown.len() == 2 && shown.contains(&a.id) && shown.contains(&b.id),
            "desktop 2's taskbar lists both tabs: {shown:?}"
        );
    }

    #[test]
    fn steps_stop_at_the_first_and_the_last_desktop() {
        let mut d = Desktops::new(4);
        assert_eq!(d.step(Step::Prev), None);
        assert_eq!(d.step(Step::Next), Some(1));
        d.current = 3;
        assert_eq!(d.step(Step::Next), None);
        assert_eq!(d.step(Step::Prev), Some(2));
    }

    #[test]
    fn a_numbered_desktop_is_reached_only_when_it_exists_and_is_not_shown() {
        let d = Desktops {
            count: 4,
            current: 1,
        };
        assert_eq!(d.step(Step::To(3)), Some(3));
        assert_eq!(d.step(Step::To(0)), Some(0));
        assert_eq!(d.step(Step::To(1)), None, "already shown");
        assert_eq!(d.step(Step::To(4)), None, "past the count");
    }

    #[test]
    fn one_desktop_turns_the_feature_off() {
        let d = Desktops::new(1);
        assert!(!d.enabled());
        assert_eq!(d.step(Step::Next), None);
        assert_eq!(d.step(Step::Prev), None);
        assert!(Desktops::new(2).enabled());
        assert_eq!(Desktops::new(0).count, 1);
    }

    #[test]
    fn the_wheel_steps_up_to_the_previous_and_down_to_the_next_without_wrapping() {
        let d = Desktops {
            count: 4,
            current: 1,
        };
        let mut carried = reprisekit::pointer::WheelCarry::default();
        let mut step =
            |discrete, continuous| wheel_target(d, -carried.notches(discrete, continuous));
        assert_eq!(step(-120, -15.0), Some(0), "a notch up");
        assert_eq!(step(120, 15.0), Some(2), "a notch down");
        assert_eq!(step(360, 45.0), Some(3), "three notches stop at the last");
        assert_eq!(step(-360, -45.0), Some(0), "and at the first");
        assert_eq!(wheel_target(d, 0), None);
        let last = Desktops {
            count: 4,
            current: 3,
        };
        assert_eq!(wheel_target(last, -1), None, "no wrap past the last");
    }

    #[test]
    fn touchpad_travel_and_hi_res_wheels_add_up_to_one_step_a_notch() {
        let d = Desktops::new(4);
        let mut carried = reprisekit::pointer::WheelCarry::default();
        let mut step =
            |discrete, continuous| wheel_target(d, -carried.notches(discrete, continuous));
        assert_eq!(step(0, 6.0), None);
        assert_eq!(step(0, 6.0), None);
        assert_eq!(step(0, 6.0), Some(1), "18 of travel passes one step");
        let mut carried = reprisekit::pointer::WheelCarry::default();
        let mut hi_res = |discrete| wheel_target(d, -carried.notches(discrete, 5.0));
        assert_eq!(hi_res(60), None);
        assert_eq!(hi_res(60), Some(1), "two half notches make one");
    }

    #[test]
    fn the_wheel_over_the_desktop_switches_only_with_wheel_on_desktop() {
        use smithay::backend::input::{Axis, AxisSource};
        use smithay::input::pointer::AxisFrame;
        for on in [false, true] {
            let mut h = crate::harness::Harness::with_config(crate::config::Config {
                base: repriseconf::config::Config {
                    workspaces: 4,
                    wheel_on_desktop: on,
                    ..Default::default()
                },
                ..Default::default()
            });
            h.output("TEST-1", 1024, 768);
            h.pointer_to(500.0, 300.0);
            assert_eq!(
                h.state.scene_hit(h.state.pointer_location()),
                crate::input::Hit::Desktop { index: None }
            );
            let notch_down = AxisFrame::new(InputTime::now())
                .source(AxisSource::Wheel)
                .value(Axis::Vertical, 15.0)
                .v120(Axis::Vertical, 120);
            h.state.handle_axis(notch_down);
            assert_eq!(
                h.state.desktops.current,
                usize::from(on),
                "wheel_on_desktop {on}"
            );
        }
    }

    #[test]
    fn attention_marks_other_desktops_only() {
        let flags = attention(
            4,
            1,
            [
                (Some(0), false),
                (Some(1), true), // the current desktop: its taskbar shows it
                (Some(2), true),
                (None, true), // on every desktop
                (Some(9), true),
            ],
        );
        assert_eq!(flags, vec![false, false, true, false]);
    }

    /// One output, three desktops, desktop 1 shown, and a Wayland client.
    fn three_desktops() -> (crate::harness::Harness, crate::harness::TestClient) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.set_desktop_count(3);
        let c = h.connect();
        (h, c)
    }

    #[test]
    fn a_window_the_user_moves_to_another_desktop_stops_asking_for_attention_with_its_dialogs() {
        let (mut h, mut c) = three_desktops();
        let asking = h.map_toplevel(&mut c, "test.asking", 300, 200);
        let dialog = h.map_dialog(&mut c, "test.asking", Some(asking), "", (200, 100));
        let active = h.map_toplevel(&mut c, "test.active", 300, 200);
        h.state.focus_window(active.id);
        h.state.ask_attention(asking.id);
        h.state.ask_attention(dialog.id);
        h.state.move_seen_to_desktop(&[asking.id, active.id], 2);
        assert_eq!(h.state.desktop_of(dialog.id), Some(2));
        assert_eq!(h.state.win(asking.id).unwrap().attention, None);
        assert_eq!(h.state.win(dialog.id).unwrap().attention, None);
        assert!(
            !h.state.pager_buttons()[2].attention,
            "desktop 3 is not marked"
        );
        h.state.ask_attention(asking.id);
        assert!(
            h.state.pager_buttons()[2].attention,
            "an ask after the move marks desktop 3"
        );
    }

    #[test]
    fn a_window_moved_for_its_program_keeps_asking_for_attention() {
        let (mut h, mut c) = three_desktops();
        let asking = h.map_toplevel(&mut c, "test.asking", 300, 200);
        let active = h.map_toplevel(&mut c, "test.active", 300, 200);
        h.state.focus_window(active.id);
        h.state.ask_attention(asking.id);
        h.state.move_to_desktop(&[asking.id], 2);
        assert!(h.state.win(asking.id).unwrap().attention.is_some());
        assert!(h.state.pager_buttons()[2].attention, "desktop 3 is marked");
    }

    #[test]
    fn a_dialog_stays_on_its_owner_s_desktop_once_the_owner_closes() {
        let (mut h, mut c) = three_desktops();
        // None: the owner is on every desktop.
        for owner_on in [Some(0), Some(2), None] {
            let owner = h.map_toplevel(&mut c, "test.desk", 300, 200);
            match owner_on {
                Some(n) => h.state.move_to_desktop(&[owner.id], n),
                None => h.state.set_all_desktops(owner.id, true),
            }
            let d = h.map_dialog(&mut c, "test.desk", Some(owner), "", (200, 100));
            assert_eq!(
                h.state.desktop_of(d.id),
                owner_on,
                "{owner_on:?}: with its owner"
            );
            c.destroy(owner);
            h.roundtrip(&mut c);
            assert!(h.state.win(owner.id).is_none());
            assert_eq!(
                h.state.desktop_of(d.id),
                owner_on,
                "{owner_on:?}: still there once its owner is gone"
            );
            c.destroy(d);
            h.roundtrip(&mut c);
        }
    }

    #[test]
    fn a_dialog_whose_owner_moved_after_it_opened_stays_on_the_owner_s_last_desktop() {
        let (mut h, mut c) = three_desktops();
        // None: the owner went onto every desktop.
        for moved_to in [Some(2), None] {
            let owner = h.map_toplevel(&mut c, "test.desk", 300, 200);
            let d = h.map_dialog(&mut c, "test.desk", Some(owner), "", (200, 100));
            match moved_to {
                Some(n) => h.state.move_to_desktop(&[owner.id], n),
                None => h.state.set_all_desktops(owner.id, true),
            }
            c.destroy(owner);
            h.roundtrip(&mut c);
            assert_eq!(h.state.desktop_of(d.id), moved_to, "{moved_to:?}");
            c.destroy(d);
            h.roundtrip(&mut c);
        }
    }

    #[test]
    fn a_dialog_let_go_by_its_program_stays_on_the_desktop_it_opened_on() {
        let (mut h, mut c) = three_desktops();
        let owner = h.map_toplevel(&mut c, "test.desk", 300, 200);
        h.state.move_to_desktop(&[owner.id], 2);
        let d = h.map_dialog(&mut c, "test.desk", Some(owner), "", (200, 100));
        c.side.shells[d.shell].toplevel.set_parent(None);
        h.roundtrip(&mut c);
        assert_eq!(h.state.desktop_of(d.id), Some(2));
    }

    #[test]
    fn a_dialog_let_go_after_its_owner_moved_stays_on_the_owner_s_desktop() {
        let (mut h, mut c) = three_desktops();
        let owner = h.map_toplevel(&mut c, "test.desk", 300, 200);
        let d = h.map_dialog(&mut c, "test.desk", Some(owner), "", (200, 100));
        h.state.move_to_desktop(&[owner.id], 2);
        c.side.shells[d.shell].toplevel.set_parent(None);
        h.roundtrip(&mut c);
        assert!(h.state.win(owner.id).is_some(), "the owner lives on");
        assert_eq!(h.state.desktop_of(d.id), Some(2));
    }

    #[test]
    fn a_chain_of_dialogs_stays_on_the_top_s_desktop_as_its_windows_close() {
        let (mut h, mut c) = three_desktops();
        let top = h.map_toplevel(&mut c, "test.desk", 400, 300);
        let middle = h.map_dialog(&mut c, "test.desk", Some(top), "", (300, 200));
        let last = h.map_dialog(&mut c, "test.desk", Some(middle), "", (200, 100));
        h.state.move_to_desktop(&[top.id], 2);
        c.destroy(middle);
        h.roundtrip(&mut c);
        assert_eq!(h.state.desktop_of(last.id), Some(2), "the middle closed");
        c.destroy(top);
        h.roundtrip(&mut c);
        assert_eq!(h.state.desktop_of(last.id), Some(2), "the top closed too");
    }

    #[test]
    fn a_dialog_given_an_owner_after_it_opened_stays_on_that_owner_s_desktop_once_it_closes() {
        let (mut h, mut c) = three_desktops();
        let first = h.map_toplevel(&mut c, "test.desk", 300, 200);
        // None: the dialog opened without an owner.
        for opened_with in [None, Some(first)] {
            let d = h.map_dialog(&mut c, "test.desk", opened_with, "", (200, 100));
            let owner = h.map_toplevel(&mut c, "test.desk", 300, 200);
            h.state.move_to_desktop(&[owner.id], 2);
            let toplevel = c.side.shells[owner.shell].toplevel.clone();
            c.side.shells[d.shell].toplevel.set_parent(Some(&toplevel));
            h.roundtrip(&mut c);
            assert_eq!(
                h.state.desktop_of(d.id),
                Some(2),
                "{opened_with:?}: with its owner"
            );
            c.destroy(owner);
            h.roundtrip(&mut c);
            assert_eq!(
                h.state.desktop_of(d.id),
                Some(2),
                "{opened_with:?}: owner gone"
            );
            c.destroy(d);
            h.roundtrip(&mut c);
        }
    }

    #[test]
    fn a_dialog_given_an_owner_after_it_opened_then_let_go_stays_on_that_owner_s_desktop() {
        let (mut h, mut c) = three_desktops();
        let d = h.map_dialog(&mut c, "test.desk", None, "", (200, 100));
        let owner = h.map_toplevel(&mut c, "test.desk", 300, 200);
        h.state.move_to_desktop(&[owner.id], 2);
        let toplevel = c.side.shells[owner.shell].toplevel.clone();
        c.side.shells[d.shell].toplevel.set_parent(Some(&toplevel));
        h.roundtrip(&mut c);
        c.side.shells[d.shell].toplevel.set_parent(None);
        h.roundtrip(&mut c);
        h.state.move_to_desktop(&[owner.id], 1);
        assert_eq!(h.state.desktop_of(d.id), Some(2));
    }
}
