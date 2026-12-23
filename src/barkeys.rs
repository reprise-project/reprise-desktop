//! The taskbar with the keyboard: Super+T (`focus-taskbar`) puts it on Start and each further press
//! on the next task button (Shift: the one before), Super+B (`focus-tray`) on the notification
//! area. Escape hands the keyboard back; anything else taking it ends this.

use reprisekit::taskbar::TaskbarHit;
use reprisekit::taskbarfocus::{self, BarKey};
use reprisescene::TreeId;

use crate::compositor::State;
use crate::config::StartMenuStyle;
use crate::keys::{MOD_ALT, MOD_SHIFT};
use crate::window::WindowId;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Back {
    Window(WindowId),
    Dialog(u64),
    Nobody,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarKeys {
    pub bar: TreeId,
    pub at: TaskbarHit,
    back: Back,
}

impl State {
    pub fn focus_taskbar(&mut self, tray: bool) {
        let Some((tree, items)) = self.keys_bar() else {
            return;
        };
        let at = if tray {
            taskbarfocus::tray_entry(&items)
        } else {
            Some(TaskbarHit::Start)
        };
        let Some(at) = at else {
            return;
        };
        self.focus_bar_item(tree, at);
    }

    /// Super+T, Shift held or not: `taskbarfocus::hop` on the bar with the keyboard, else on
    /// [`State::keys_output`]'s.
    pub fn hop_taskbar(&mut self, back: bool) {
        if let Some(k) = self.bar_shared.keys
            && let Some(items) = self.bar(k.bar).map(|b| taskbarfocus::items(&b.layout))
        {
            let at = taskbarfocus::hop(&items, taskbarfocus::fit(&items, k.at), back);
            self.set_bar_focus(k.bar, at);
            return;
        }
        if let Some((tree, items)) = self.keys_bar() {
            self.focus_bar_item(tree, taskbarfocus::hop(&items, None, back));
        }
    }

    fn keys_bar(&self) -> Option<(TreeId, Vec<TaskbarHit>)> {
        let output = self.keys_output()?;
        (self.bar_for(&output)).map(|b| (b.tree, taskbarfocus::items(&b.layout)))
    }

    pub fn focus_bar_item(&mut self, tree: TreeId, at: TaskbarHit) {
        if self.desktop_locked() || crate::layer::holds_keyboard(self) || self.dialog_is_modal() {
            return;
        }
        let Some(bar) = self.bar(tree).filter(|b| !self.covered_for_keys(b)) else {
            return;
        };
        let output = bar.output.clone();
        let back = match self.bar_shared.keys {
            Some(k) => k.back,
            None if self.dialog_has_keyboard() => {
                self.active_dialog_id().map_or(Back::Nobody, Back::Dialog)
            }
            None => self.focused.map_or(Back::Nobody, Back::Window),
        };
        let was = self.bar_shared.keys.map(|k| k.bar);
        crate::autohideview::keys(self, &output, true);
        // Set before the focus drops, so its restack keeps `back`'s fullscreen window lifted.
        self.bar_shared.keys = Some(BarKeys {
            bar: tree,
            at,
            back,
        });
        self.deactivate_dialogs();
        self.drop_window_focus();
        if let Some(t) = was.filter(|&t| t != tree) {
            self.redraw_taskbar(t);
        }
        self.redraw_taskbar(tree);
        crate::taskpreview::focus(self, tree, at);
    }

    /// Whether a fullscreen window that has not the keyboard covers `bar`: work elsewhere would
    /// lose the keyboard to a bar nobody sees.
    fn covered_for_keys(&self, bar: &crate::taskbarview::Bar) -> bool {
        let r = self.bar_placement(&bar.output).shown;
        let typed_in = (self.bind_window().and_then(|w| self.win(w)))
            .is_some_and(|w| w.fullscreen && !w.frame_rect().intersect(&r).is_empty());
        self.under_fullscreen(bar) && !typed_in
    }

    /// The window a window bind (maximize, snap) acts on: the focused one, or while the taskbar has
    /// the keyboard the one it took it from. Fullscreen, it always keeps its screen.
    pub fn bind_window(&self) -> Option<WindowId> {
        bind_window(self.focused, self.bar_shared.keys.map(|k| k.back))
            .filter(|&w| self.win(w).is_some_and(|x| x.mapped && !x.minimized))
    }

    pub fn bar_focus(&self, bar: &crate::taskbarview::Bar) -> Option<TaskbarHit> {
        let k = self.bar_shared.keys.filter(|k| k.bar == bar.tree)?;
        taskbarfocus::fit(&taskbarfocus::items(&bar.layout), k.at)
    }

    /// A press for the bar with the keyboard: its first keysym and the modifiers held. A key the
    /// bar has no use for is swallowed. Alt with an arrow moves a focused tray icon along its row;
    /// on another cell it walks the focus as a bare arrow does.
    pub fn bar_key(&mut self, sym: u32, mods: u32) {
        let (shift, alt) = (mods & MOD_SHIFT != 0, mods & MOD_ALT != 0);
        let Some(keys) = self.bar_shared.keys else {
            return;
        };
        let Some(items) = self.bar(keys.bar).map(|b| taskbarfocus::items(&b.layout)) else {
            self.leave_bar_keys();
            return;
        };
        let Some(at) = taskbarfocus::fit(&items, keys.at) else {
            return;
        };
        let key = taskbarfocus::key(sym, shift);
        if key == Some(BarKey::NextGroup)
            && matches!(at, TaskbarHit::Task(_))
            && crate::taskpreview::tab_in(self)
        {
            return;
        }
        if crate::taskpreview::key(self, sym) {
            return;
        }
        if let (Some(k @ (BarKey::Prev | BarKey::Next)), TaskbarHit::Tray(cell), true) =
            (key, at, alt)
            && let Some(to) = crate::tray::drag::step(
                self,
                keys.bar,
                cell,
                if k == BarKey::Prev { -1 } else { 1 },
            )
        {
            self.set_bar_focus(keys.bar, TaskbarHit::Tray(to));
            return;
        }
        match key {
            None => {}
            Some(BarKey::Leave) => self.leave_bar_keys(),
            Some(BarKey::Activate) => self.bar_item_act(keys.bar, at, BTN_LEFT),
            Some(BarKey::Menu) => self.bar_item_act(keys.bar, at, BTN_RIGHT),
            Some(k) => self.set_bar_focus(keys.bar, taskbarfocus::step(&items, at, k)),
        }
    }

    fn set_bar_focus(&mut self, tree: TreeId, at: TaskbarHit) {
        if let Some(k) = self.bar_shared.keys.as_mut().filter(|k| k.bar == tree) {
            k.at = at;
        }
        self.redraw_taskbar(tree);
        crate::taskpreview::focus(self, tree, at);
    }

    pub fn leave_bar_keys(&mut self) {
        let Some(k) = self.bar_shared.keys.take() else {
            return;
        };
        self.redraw_taskbar(k.bar);
        crate::trayreveal::keys_gone(self, k.bar);
        crate::taskpreview::keys_gone(self);
        self.hand_back(k);
    }

    /// Gives the keyboard back to what the bar's keys `k` took it from (the top window when that
    /// went). Also runs when the last layer flyout opened from the bar's keys leaves.
    pub(crate) fn hand_back(&mut self, k: BarKeys) {
        match k.back {
            Back::Window(w) if self.win(w).is_some_and(|x| x.mapped && !x.minimized) => {
                self.focus_family(w)
            }
            Back::Dialog(id) if self.dialogs.views.iter().any(|v| v.id == id) => {
                self.focus_dialog(id)
            }
            Back::Nobody => {}
            _ => self.focus_top(),
        }
    }

    /// Put `w`, mapping, on top while the bar keeps the keyboard: its task button asks for
    /// attention (a sticky note's does not), and it comes next after the window the bar took the keyboard from.
    pub fn map_under_bar_keys(&mut self, w: WindowId) {
        let Some(tree) = self.win(w).map(|x| x.tree) else {
            return;
        };
        self.redraw_changed(|s| {
            s.scene.raise_to_top(tree);
            s.raise_children(w);
        });
        if !self.win(w).is_some_and(crate::window::Window::is_note) {
            self.ask_attention(w);
        }
        let next = self.bar_shared.keys.and_then(|k| match k.back {
            Back::Window(b) => Some(b),
            _ => None,
        });
        self.queue_focus(w, next);
        self.redraw_taskbars();
    }

    /// Whether `w` is the window the taskbar with the keyboard hands it back to.
    pub(crate) fn bar_returns_to(&self, w: WindowId) -> bool {
        self.bar_shared
            .keys
            .is_some_and(|k| k.back == Back::Window(w))
    }

    /// The window the bar hands the keyboard back to left, `over` the Reprise dialog it stood
    /// over (`Window::over_dialog`): that dialog takes its place, else Escape focuses the top window.
    pub(crate) fn bar_back_left(&mut self, over: Option<u64>) {
        if let Some(id) = over.filter(|&id| self.dialog_index(id).is_some())
            && let Some(k) = self.bar_shared.keys.as_mut()
        {
            k.back = Back::Dialog(id);
        }
    }

    /// Close picked from a task button's menu while the bar has the keyboard: the bar hands it to
    /// a shown window of `closing` (the one it took it from when that is one), so a question asked
    /// before closing gets the keys; with none shown, to what it took it from.
    pub fn leave_bar_keys_for(&mut self, closing: &[WindowId]) {
        let Some(k) = self.bar_shared.keys else {
            return;
        };
        let shown = |w: WindowId| self.win(w).is_some_and(|x| x.mapped && !x.minimized);
        let to = match k.back {
            Back::Window(b) if closing.contains(&b) && shown(b) => Some(b),
            _ => closing.iter().copied().find(|&w| shown(w)),
        };
        if let (Some(w), Some(k)) = (to, self.bar_shared.keys.as_mut()) {
            k.back = Back::Window(w);
        }
        self.leave_bar_keys();
    }

    pub fn end_bar_keys(&mut self) {
        if let Some(k) = self.bar_shared.keys.take() {
            self.redraw_taskbar(k.bar);
            crate::trayreveal::keys_gone(self, k.bar);
            crate::taskpreview::keys_gone(self);
        }
    }

    /// Enter (`BTN_LEFT`) or the Menu key (`BTN_RIGHT`) on item `at` of bar
    /// `tree`: the click on the item's middle. Enter on Start opens the
    /// Start menu as the Start key does; on the button of the window the bar
    /// took the keyboard from it hands the keyboard to that window's newest box
    /// ([`State::newest_box`]), else back to the window. A
    /// menu it opens takes the arrows with its access keys shown, and Escape
    /// there comes back to the bar. A kept touchpad swipe springs back first, as on a
    /// reader's click.
    fn bar_item_act(&mut self, tree: TreeId, at: TaskbarHit, button: u32) {
        self.drop_kept_swipe();
        crate::autohideview::land(self, tree);
        let Some(b) = self.bar(tree) else { return };
        let back = self.bar_shared.keys.map_or(Back::Nobody, |k| k.back);
        if button == BTN_LEFT
            && let TaskbarHit::Task(i) = at
            && b.slots.get(i).and_then(|s| s.dialog).is_none()
            && let Some(w) = b.slots.get(i).and_then(|s| returns_to(back, &s.windows))
            && self.win(w).is_some_and(|x| !x.minimized)
        {
            let to = self.newest_box(w).unwrap_or(w);
            self.bar_shared.keys = None;
            self.redraw_taskbar(tree);
            crate::trayreveal::keys_gone(self, tree);
            crate::taskpreview::keys_gone(self);
            self.focus_window(to);
            return;
        }
        if button == BTN_LEFT
            && let TaskbarHit::Task(i) = at
            && let Some(wins) = self.pinned_group(tree, i)
        {
            let active = self.active_task_window();
            let start = crate::taskbar::group_click_pick(&wins, &self.focus_order, active);
            if !(self.config.previews.taskbar
                && crate::taskpreview::open_keys(self, tree, i, start))
            {
                self.open_window_list(tree, i);
                if !self.menus.is_empty() {
                    self.enter_menu_keys();
                }
            }
            return;
        }
        let shown = self.bar_drawn(&b.output).shown;
        let Some(r) = taskbarfocus::focus_ring(&b.layout, at, 1) else {
            return;
        };
        let menus_were = self.menus.len();
        if button == BTN_LEFT && at == TaskbarHit::Start {
            self.toggle_start(tree);
            self.start_panel_keys();
        } else if enter_toggles_run(crate::trayreveal::slides(self, tree), at, button) {
            crate::trayreveal::toggle(self, tree);
        } else {
            let mid = (
                f64::from(shown.x + r.x + r.width / 2),
                f64::from(shown.y + r.y + r.height / 2),
            );
            crate::access::click(self, mid, button);
            if button == BTN_LEFT && at == TaskbarHit::Chevron {
                crate::trayflyout::take_keys(self);
            }
        }
        let start_panel = button == BTN_LEFT
            && at == TaskbarHit::Start
            && self.config.startmenu_style != StartMenuStyle::Classic;
        if menus_were == 0 && !self.menus.is_empty() && !start_panel {
            self.enter_menu_keys();
            if button == BTN_RIGHT {
                self.light_default_row(0);
            }
        }
    }
}

impl State {
    /// The live windows of task button `i` on bar `tree` when it is a group a click cycles
    /// through (`[taskbar] pinned`), so Enter lists them instead.
    fn pinned_group(&self, tree: TreeId, i: usize) -> Option<Vec<WindowId>> {
        let slot = self.bar(tree)?.slots.get(i)?;
        if !self.config.taskbar.pinned || slot.dialog.is_some() {
            return None;
        }
        let live = self.task_windows();
        let wins: Vec<WindowId> = (slot.windows.iter())
            .copied()
            .filter(|w| live.contains(w))
            .collect();
        (wins.len() > 1).then_some(wins)
    }
}

/// The window Enter on a button holding `windows` hands the keyboard back
/// to: the one the bar took it from, which is drawn inactive meanwhile.
fn returns_to(back: Back, windows: &[WindowId]) -> Option<WindowId> {
    match (back, windows) {
        (Back::Window(b), &[w]) if b == w => Some(w),
        _ => None,
    }
}

fn bind_window(focused: Option<WindowId>, back: Option<Back>) -> Option<WindowId> {
    match (focused, back) {
        (Some(w), _) | (None, Some(Back::Window(w))) => Some(w),
        _ => None,
    }
}

/// Whether Enter (`BTN_LEFT`) on item `at` opens or shuts the tray run in
/// place (`trayreveal::toggle`) rather than clicking the item's middle:
/// on an arrow whose icons slide out (`slides`). A click would land
/// on nothing while an auto-hidden bar still slides in.
fn enter_toggles_run(slides: bool, at: TaskbarHit, button: u32) -> bool {
    slides && at == TaskbarHit::Chevron && button == BTN_LEFT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_on_the_tray_arrow_toggles_its_run_without_a_click() {
        assert!(enter_toggles_run(true, TaskbarHit::Chevron, BTN_LEFT));
        assert!(
            !enter_toggles_run(false, TaskbarHit::Chevron, BTN_LEFT),
            "the ^ flyout's cell clicks"
        );
        assert!(
            !enter_toggles_run(true, TaskbarHit::Chevron, BTN_RIGHT),
            "the Menu key clicks"
        );
        assert!(!enter_toggles_run(true, TaskbarHit::Clock, BTN_LEFT));
    }

    #[test]
    fn window_binds_act_on_the_window_the_bar_took_the_keyboard_from() {
        let (w, other) = (WindowId::next(), WindowId::next());
        assert_eq!(bind_window(Some(w), None), Some(w));
        assert_eq!(bind_window(None, Some(Back::Window(w))), Some(w));
        assert_eq!(bind_window(Some(other), Some(Back::Window(w))), Some(other));
        assert_eq!(bind_window(None, Some(Back::Dialog(1))), None);
        assert_eq!(bind_window(None, Some(Back::Nobody)), None);
        assert_eq!(bind_window(None, None), None);
    }

    #[test]
    fn enter_on_the_window_the_bar_took_the_keyboard_from_returns_it() {
        let (w, other) = (WindowId::next(), WindowId::next());
        assert_eq!(returns_to(Back::Window(w), &[w]), Some(w));
        assert_eq!(returns_to(Back::Window(w), &[other]), None);
        assert_eq!(
            returns_to(Back::Window(w), &[w, other]),
            None,
            "a group opens its list"
        );
        assert_eq!(returns_to(Back::Dialog(1), &[w]), None);
        assert_eq!(returns_to(Back::Nobody, &[w]), None);
    }

    #[test]
    fn super_and_a_digit_starts_a_pin_and_brings_up_or_minimizes_its_window() {
        use crate::config::{Action, QuickLaunchEntry};
        const KEY_LEFTMETA: u32 = 125;
        const KEY_1: u32 = 2;
        const KEY_2: u32 = 3;
        let mut config = crate::config::Config::default();
        config.taskbar.pinned = true;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let pin = |file: &str, action| crate::quicklaunch::QuickItem {
            file: file.into(),
            entry: QuickLaunchEntry {
                label: file.into(),
                icon: None,
                action,
            },
            app: None,
        };
        h.state.quicklaunch = vec![
            pin("launcher.desktop", Action::Launcher),
            pin("test.app.desktop", Action::Spawn("true".into())),
        ];
        let mut c = h.connect();
        let app = h.map_toplevel(&mut c, "test.app", 300, 200);
        let other = h.map_toplevel(&mut c, "test.other", 300, 200);
        h.dispatch();
        assert_eq!(h.state.focused, Some(other.id));
        let chord = |h: &mut crate::harness::Harness, code| {
            h.key(KEY_LEFTMETA, true);
            h.key(code, true);
            h.key(code, false);
            h.key(KEY_LEFTMETA, false);
            h.dispatch();
        };
        chord(&mut h, KEY_2);
        assert_eq!(h.state.focused, Some(app.id), "the pinned app's window");
        chord(&mut h, KEY_2);
        assert!(
            h.state.win(app.id).is_some_and(|w| w.minimized),
            "pressed again, it goes down"
        );
        chord(&mut h, KEY_2);
        assert!(h.state.win(app.id).is_some_and(|w| !w.minimized));
        assert_eq!(h.state.focused, Some(app.id), "and comes back up");
        assert!(h.state.launcher.is_none());
        chord(&mut h, KEY_1);
        assert!(
            h.state.launcher.is_some(),
            "the pin without a window starts"
        );
    }

    #[test]
    fn enter_on_a_grouped_button_with_pinned_off_opens_its_window_list() {
        const KEY_ENTER: u32 = 28;
        let mut config = crate::config::Config::default();
        config.taskbar.pinned = false;
        config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.app", 300, 200);
        let b = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.dispatch();
        let tree = h.state.bars[0].tree;
        let i = (h.state.bars[0].slots.iter())
            .position(|s| s.windows.len() == 2)
            .expect("one button holds both windows");
        h.state.focus_bar_item(tree, TaskbarHit::Task(i));
        let focused = h.state.focused;
        h.key(KEY_ENTER, true);
        h.key(KEY_ENTER, false);
        assert_eq!(
            h.state.menu_root(),
            Some(crate::menuview::MenuRoot::WindowList(i))
        );
        assert_eq!(h.state.focused, focused, "no window is brought up yet");
        assert!(
            [a, b]
                .iter()
                .all(|t| h.state.win(t.id).is_some_and(|w| !w.minimized))
        );
    }

    const KEY_LEFTMETA: u32 = 125;
    const KEY_LEFTSHIFT: u32 = 42;
    const KEY_T: u32 = 20;

    /// A harness with three windows of one client and `binds` added.
    fn three_windows(binds: &[&str]) -> (crate::harness::Harness, crate::harness::TestClient) {
        let mut config = crate::config::Config::default();
        for keys in binds {
            let (mods, keysym) = crate::config::parse_keybind(keys).expect("a chord");
            config.keybinds.insert(
                0,
                crate::config::Keybind {
                    mods,
                    trigger: crate::config::Trigger::Key(keysym),
                    action: crate::config::Action::FocusTaskbar,
                },
            );
        }
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        for app in ["test.a", "test.b", "test.c"] {
            h.map_toplevel(&mut c, app, 300, 200);
        }
        h.roundtrip(&mut c);
        h.pointer_to(500.0, 400.0);
        (h, c)
    }

    #[test]
    fn the_bars_focus_ring_stays_on_its_button_when_one_before_it_closes() {
        let mut h = crate::harness::Harness::with_config(crate::config::Config::default());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let [a, _, w] =
            ["test.a", "test.b", "test.c"].map(|app| h.map_toplevel(&mut c, app, 300, 200));
        h.roundtrip(&mut c);
        let at = |h: &crate::harness::Harness| {
            (h.state.bars[0].slots.iter()).position(|s| s.windows.contains(&w.id))
        };
        let i = at(&h).expect("its button");
        let tree = h.state.bars[0].tree;
        h.state.focus_bar_item(tree, TaskbarHit::Task(i));
        c.destroy(a);
        h.roundtrip(&mut c);
        let moved = at(&h).expect("its button");
        assert_eq!(moved, i - 1, "the button moved up a slot");
        assert_eq!(
            h.state.bar_shared.keys.map(|k| k.at),
            Some(TaskbarHit::Task(moved)),
            "the ring moved with it"
        );
    }

    /// Super+T, with Shift when asked: where the bar's keyboard is then.
    fn press(h: &mut crate::harness::Harness, shift: bool) -> Option<TaskbarHit> {
        h.key(KEY_LEFTMETA, true);
        if shift {
            h.key(KEY_LEFTSHIFT, true);
        }
        h.key(KEY_T, true);
        h.key(KEY_T, false);
        if shift {
            h.key(KEY_LEFTSHIFT, false);
        }
        h.key(KEY_LEFTMETA, false);
        h.dispatch();
        h.state.bar_shared.keys.map(|k| k.at)
    }

    #[test]
    fn repeated_super_t_walks_the_task_buttons_with_their_previews_and_shift_walks_back() {
        let (mut h, _c) = three_windows(&[]);
        assert_eq!(press(&mut h, false), Some(TaskbarHit::Start));
        assert_eq!(press(&mut h, false), Some(TaskbarHit::Task(0)));
        assert_eq!(press(&mut h, false), Some(TaskbarHit::Task(1)));
        let bar = h.state.bars[0].tree;
        assert_eq!(
            crate::taskpreview::armed_for(&h.state),
            Some((bar, 1)),
            "the preview follows"
        );
        assert_eq!(press(&mut h, true), Some(TaskbarHit::Task(0)));
        assert_eq!(
            press(&mut h, true),
            Some(TaskbarHit::Task(2)),
            "wraps to the last"
        );
        assert_eq!(h.state.focused, None, "the bar keeps the keyboard");
    }

    #[test]
    fn enter_on_the_chevron_hands_the_keyboard_to_the_hidden_icons_flyout() {
        use crate::tray::{ClickKind, TrayCommand, TrayEvent, TrayItem};
        use std::os::fd::AsRawFd;
        const KEY_B: u32 = 48;
        const KEY_ENTER: u32 = 28;
        const KEY_ESC: u32 = 1;
        const KEY_UP: u32 = 103;
        const KEY_DOWN: u32 = 108;
        let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.pointer_to(500.0, 400.0);
        let (tx, wake, heard) = crate::tray::headless(&mut h.state);
        let item = TrayItem {
            id: "a".into(),
            key: "a".into(),
            service: "a".into(),
            path: "/StatusNotifierItem".into(),
            title: "a".into(),
            passive: true,
            ..Default::default()
        };
        tx.send(TrayEvent::Added(item)).expect("send");
        // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
        let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
        assert_eq!(wrote, 8);
        h.dispatch();
        let tap = |h: &mut crate::harness::Harness, code| {
            h.key(code, true);
            h.key(code, false);
            h.dispatch();
        };
        let focus_tray = |h: &mut crate::harness::Harness| {
            h.key(KEY_LEFTMETA, true);
            tap(h, KEY_B);
            h.key(KEY_LEFTMETA, false);
            h.dispatch();
        };
        focus_tray(&mut h);
        let at = |h: &crate::harness::Harness| h.state.bar_shared.keys.map(|k| k.at);
        assert_eq!(at(&h), Some(TaskbarHit::Chevron));
        tap(&mut h, KEY_ENTER);
        assert!(crate::trayflyout::has_keys(&h.state), "the flyout opened");
        tap(&mut h, KEY_ESC);
        assert!(crate::trayflyout::open_on(&h.state).is_none());
        assert_eq!(at(&h), Some(TaskbarHit::Chevron), "back on the ^");
        tap(&mut h, KEY_ENTER);
        tap(&mut h, KEY_DOWN);
        tap(&mut h, KEY_UP);
        assert_eq!(
            at(&h),
            Some(TaskbarHit::Chevron),
            "the arrows stay in the flyout"
        );
        tap(&mut h, KEY_ENTER);
        assert!(crate::trayflyout::open_on(&h.state).is_none());
        let clicks: Vec<_> = std::iter::from_fn(|| heard.try_recv().ok())
            .filter_map(|c| match c {
                TrayCommand::Click {
                    id, kind, by_key, ..
                } => Some((id, kind, by_key)),
                _ => None,
            })
            .collect();
        assert_eq!(
            clicks,
            [("a".to_string(), ClickKind::Activate, true)],
            "the item hears an Activate made by key"
        );
    }

    #[test]
    fn focus_taskbar_bound_with_shift_steps_forward() {
        let (mut h, _c) = three_windows(&["Super+Shift+t"]);
        assert_eq!(press(&mut h, true), Some(TaskbarHit::Start));
        assert_eq!(press(&mut h, true), Some(TaskbarHit::Task(0)));
    }

    #[test]
    fn close_from_a_task_buttons_menu_hands_the_keyboard_to_the_closing_window_or_its_question() {
        use crate::menuview::MenuKind;
        use crate::winmenu::WindowMenuRow;
        let mut h = crate::harness::Harness::with_config(crate::config::Config::default());
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let [a, _, top] =
            ["test.a", "test.b", "test.c"].map(|app| h.map_toplevel(&mut c, app, 300, 200));
        h.roundtrip(&mut c);
        let question = h.map_dialog(&mut c, "test.a", Some(a), "", (200, 100));
        for (last, has) in [
            (a, "the closing window"),
            (question, "the question it has up"),
        ] {
            h.state.focus_window(last.id);
            h.state.focus_window(top.id);
            let tree = h.state.bars[0].tree;
            let i = (h.state.bars[0].slots.iter())
                .position(|s| s.windows.contains(&a.id))
                .expect("its button");
            h.state.focus_bar_item(tree, TaskbarHit::Task(i));
            shift_f10(&mut h);
            let close = match &h.state.menus[0].kind {
                MenuKind::Window { window, rows } => {
                    assert_eq!(*window, a.id);
                    rows.iter().position(|r| *r == Some(WindowMenuRow::Close))
                }
                _ => None,
            };
            h.state
                .menu_activate(0, close.expect("the window menu's Close"));
            assert!(h.state.bar_shared.keys.is_none(), "the bar lets go");
            assert_eq!(h.state.focused, Some(last.id), "{has} has the keys");
        }
    }

    #[test]
    fn close_group_from_a_window_list_hands_the_keyboard_to_a_closing_window() {
        use crate::menuview::MenuKind;
        use crate::taskbar::WindowListRow;
        const KEY_ENTER: u32 = 28;
        let mut config = crate::config::Config::default();
        config.taskbar.pinned = false;
        config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.app", 300, 200);
        let b = h.map_toplevel(&mut c, "test.app", 300, 200);
        let top = h.map_toplevel(&mut c, "test.other", 300, 200);
        h.dispatch();
        assert_eq!(h.state.focused, Some(top.id));
        let tree = h.state.bars[0].tree;
        let i = (h.state.bars[0].slots.iter())
            .position(|s| s.windows.len() == 2)
            .expect("one button holds both windows");
        h.state.focus_bar_item(tree, TaskbarHit::Task(i));
        h.key(KEY_ENTER, true);
        h.key(KEY_ENTER, false);
        let close = match &h.state.menus[0].kind {
            MenuKind::WindowList { rows, .. } => {
                rows.iter().position(|r| *r == Some(WindowListRow::Close))
            }
            _ => None,
        };
        h.state
            .menu_activate(0, close.expect("the window list's Close Group"));
        assert!(h.state.bar_shared.keys.is_none(), "the bar lets go");
        assert!(
            [a.id, b.id].map(Some).contains(&h.state.focused),
            "a closing window has the keys, not {:?}",
            h.state.focused
        );
    }

    #[test]
    fn close_from_a_jump_list_hands_the_keyboard_to_the_closing_window() {
        use crate::menuview::MenuKind;
        use crate::taskbar::JumpRow;
        const KEY_COMPOSE: u32 = 127;
        let mut config = crate::config::Config::default();
        config.taskbar.pinned = true;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let [a, _, top] =
            ["test.a", "test.b", "test.c"].map(|app| h.map_toplevel(&mut c, app, 300, 200));
        h.roundtrip(&mut c);
        assert_eq!(h.state.focused, Some(top.id));
        let tree = h.state.bars[0].tree;
        let i = (h.state.bars[0].slots.iter())
            .position(|s| s.windows.contains(&a.id))
            .expect("its button");
        h.state.focus_bar_item(tree, TaskbarHit::Task(i));
        h.key(KEY_COMPOSE, true);
        h.key(KEY_COMPOSE, false);
        h.dispatch();
        let close = match &h.state.menus[0].kind {
            MenuKind::JumpList { rows, .. } => rows.iter().position(|r| *r == Some(JumpRow::Close)),
            _ => None,
        };
        h.state
            .menu_activate(0, close.expect("the jump list's Close"));
        assert!(h.state.bar_shared.keys.is_none(), "the bar lets go");
        assert_eq!(
            h.state.focused,
            Some(a.id),
            "the closing window has the keys"
        );
    }

    /// Shift+F10 on the item the bar's keyboard is on.
    fn shift_f10(h: &mut crate::harness::Harness) {
        const KEY_F10: u32 = 68;
        h.key(KEY_LEFTSHIFT, true);
        h.key(KEY_F10, true);
        h.key(KEY_F10, false);
        h.key(KEY_LEFTSHIFT, false);
        h.dispatch();
    }

    #[test]
    fn shift_f10_on_the_bar_opens_its_menu_with_the_default_or_first_row_lit() {
        use crate::tray::{Cell, MenuNode, TrayCommand, TrayEvent, TrayItem};
        use reprisekit::controls::menu::MenuItem;
        use std::os::fd::AsRawFd;
        let (mut h, _c) = three_windows(&[]);
        let tree = h.state.bars[0].tree;
        let first = |h: &crate::harness::Harness| {
            crate::startmenu::step_selection(
                &h.state.menus[0].items,
                None,
                1,
                crate::startmenu::KeyStops::of(&h.state.config.theme),
            )
        };
        for at in [TaskbarHit::Start, TaskbarHit::Task(0)] {
            h.state.focus_bar_item(tree, at);
            shift_f10(&mut h);
            assert!(!h.state.menus.is_empty(), "{at:?}: a menu");
            assert!(first(&h).is_some());
            assert_eq!(h.state.menus[0].hovered, first(&h), "{at:?}: its first row");
            h.state.close_menu();
        }
        let (tx, wake, heard) = crate::tray::headless(&mut h.state);
        let item = TrayItem {
            id: "net".into(),
            key: "net".into(),
            service: "net".into(),
            path: "/StatusNotifierItem".into(),
            title: "net".into(),
            menu_path: Some("/Menu".into()),
            ..Default::default()
        };
        let poke = |h: &mut crate::harness::Harness| {
            // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
            let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
            assert_eq!(wrote, 8);
            h.dispatch();
        };
        tx.send(TrayEvent::Added(item)).expect("send");
        poke(&mut h);
        let cells = h.state.bars[0].layout.tray.len();
        let cell = (0..cells)
            .find(|&i| matches!(crate::tray::cell_at(&h.state, tree, i), Some(Cell::Item(_))))
            .expect("the item's cell");
        h.state.focus_bar_item(tree, TaskbarHit::Tray(cell));
        shift_f10(&mut h);
        let asked = std::iter::from_fn(|| heard.try_recv().ok())
            .any(|c| matches!(c, TrayCommand::GetLayout { parent: 0, .. }));
        assert!(asked, "the item's menu is asked for");
        let node = |id, label: &str, default| MenuNode {
            id,
            label: label.into(),
            separator: false,
            enabled: true,
            visible: true,
            checked: None,
            radio: false,
            has_children: false,
            default,
        };
        let items = vec![node(1, "Disable", false), node(2, "Status", true)];
        tx.send(TrayEvent::MenuLayout {
            id: "net".into(),
            parent: 0,
            items,
        })
        .expect("send");
        poke(&mut h);
        let lit = (h.state.menus.first()).and_then(|m| m.hovered.map(|i| m.items[i].clone()));
        assert!(
            matches!(lit, Some(MenuItem::Entry { ref label, .. }) if label == "Status"),
            "the tray menu's bold default: {lit:?}"
        );
    }

    #[test]
    fn enter_on_an_item_with_a_menu_and_nothing_to_activate_asks_for_its_menu() {
        use crate::tray::{Cell, ClickKind, TrayCommand, TrayEvent, TrayItem};
        use std::os::fd::AsRawFd;
        const KEY_ENTER: u32 = 28;
        let asks = |is_menu: bool| {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let tree = h.state.bars[0].tree;
            let (tx, wake, heard) = crate::tray::headless(&mut h.state);
            let tell = |h: &mut crate::harness::Harness, ev| {
                tx.send(ev).expect("send");
                // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
                let wrote =
                    unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
                assert_eq!(wrote, 8);
                h.dispatch();
            };
            let item = TrayItem {
                id: "send".into(),
                key: "send".into(),
                service: "send".into(),
                path: "/StatusNotifierItem".into(),
                title: "send".into(),
                menu_path: Some("/Menu".into()),
                is_menu,
                ..Default::default()
            };
            tell(&mut h, TrayEvent::Added(item));
            let cells = h.state.bars[0].layout.tray.len();
            let cell = (0..cells)
                .find(|&i| matches!(crate::tray::cell_at(&h.state, tree, i), Some(Cell::Item(_))))
                .expect("the item's cell");
            let heard = || -> Vec<TrayCommand> {
                std::iter::from_fn(|| heard.try_recv().ok())
                    .filter(|c| {
                        matches!(c, TrayCommand::Click { .. } | TrayCommand::GetLayout { .. })
                    })
                    .collect()
            };
            h.state.focus_bar_item(tree, TaskbarHit::Tray(cell));
            h.key(KEY_ENTER, true);
            h.key(KEY_ENTER, false);
            h.dispatch();
            if !is_menu {
                assert!(matches!(
                    heard()[..],
                    [TrayCommand::Click {
                        kind: ClickKind::Activate,
                        ..
                    }]
                ));
                tell(&mut h, TrayEvent::NoActivate("other".into()));
                assert!(heard().is_empty(), "another item's answer opens nothing");
                tell(&mut h, TrayEvent::NoActivate("send".into()));
            }
            assert!(matches!(
                heard()[..],
                [TrayCommand::GetLayout { parent: 0, .. }]
            ));
            tell(&mut h, TrayEvent::NoActivate("send".into()));
            assert!(heard().is_empty(), "one click opens one menu");
        };
        asks(true);
        asks(false);
    }

    #[test]
    fn super_and_super_b_go_to_the_focused_windows_screen_and_new_windows_follow_the_keys() {
        const KEY_B: u32 = 48;
        const KEY_R: u32 = 19;
        let mut h = crate::harness::Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        let two = h.output("TEST-2", 1024, 768);
        let (a, b) = (
            h.state.layout_box(Some(&one)),
            h.state.layout_box(Some(&two)),
        );
        h.pointer_to(f64::from(a.x + 500), 400.0);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.roundtrip(&mut c);
        assert_eq!(h.state.fit_output(t.id), Some(one.clone()));
        h.pointer_to(f64::from(b.x + 500), 400.0);
        let tap = |h: &mut crate::harness::Harness, code: Option<u32>| {
            h.key(KEY_LEFTMETA, true);
            if let Some(code) = code {
                h.key(code, true);
                h.key(code, false);
            }
            h.key(KEY_LEFTMETA, false);
            h.dispatch();
        };
        tap(&mut h, None);
        assert_eq!(
            h.state.menus.first().map(|m| m.output.clone()),
            Some(one.clone()),
            "Start opens on the window's screen"
        );
        h.state.close_menu();
        h.state.focus_window(t.id);
        tap(&mut h, Some(KEY_R));
        assert_eq!(
            h.state.dialogs.views.last().map(|v| v.output.clone()),
            Some(one.clone()),
            "the Run box too"
        );
        assert_eq!(
            h.state.placement_output(None),
            Some(one.clone()),
            "a window the Run box starts"
        );
        h.state.close_dialog_at(0);
        h.state.focus_window(t.id);
        tap(&mut h, Some(KEY_B));
        let bar = h.state.bar_shared.keys.map(|k| k.bar);
        let want = h
            .state
            .bars
            .iter()
            .find(|x| x.output == one)
            .map(|x| x.tree);
        assert_eq!(bar, want, "Super+B: the window's screen's tray");
        h.click(f64::from(b.x + 400), 300.0);
        assert_eq!(
            h.state.placement_output(None),
            Some(two),
            "after a click, the pointer's screen"
        );
    }

    #[test]
    fn the_run_box_on_an_unplugged_screen_moves_to_a_live_one_after_a_key() {
        const KEY_R: u32 = 19;
        let mut h = crate::harness::Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        let two = h.output("TEST-2", 1024, 768);
        let b = h.state.layout_box(Some(&two));
        h.pointer_to(f64::from(b.x + 500), 400.0);
        h.key(KEY_LEFTMETA, true);
        h.key(KEY_R, true);
        h.key(KEY_R, false);
        h.key(KEY_LEFTMETA, false);
        h.dispatch();
        assert_eq!(
            h.state.dialogs.views.last().map(|v| v.output.clone()),
            Some(two.clone()),
            "the Run box opens on the pointer's screen"
        );
        assert!(h.state.dialog_has_keyboard());
        h.state.scene.remove_output(&two);
        h.state.output_removed(&two);
        h.dispatch();
        assert_eq!(
            h.state.dialogs.views.last().map(|v| v.output.clone()),
            Some(one),
            "the Run box moves to the screen left"
        );
    }

    #[test]
    fn a_program_started_by_key_from_a_clicked_start_menu_opens_on_the_menus_screen() {
        const KEY_ESC: u32 = 1;
        const KEY_A: u32 = 30;
        const PID: i32 = i32::MAX - 2258;
        let mut h = crate::harness::Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        let two = h.output("TEST-2", 1024, 768);
        let (a, b) = (
            h.state.layout_box(Some(&one)),
            h.state.layout_box(Some(&two)),
        );
        h.pointer_to(f64::from(a.x + 500), 400.0);
        let mut c = h.connect();
        let window = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.roundtrip(&mut c);
        assert_eq!(h.state.focused, Some(window.id));
        h.pointer_to(f64::from(b.x + 500), 400.0);
        let bar = (h.state.bars.iter())
            .find(|x| x.output == two)
            .map(|x| x.tree)
            .expect("TEST-2's bar");
        h.state.toggle_start(bar);
        assert_eq!(
            h.state.menus.first().map(|m| m.output.clone()),
            Some(two.clone())
        );
        h.key(KEY_ESC, true);
        h.key(KEY_ESC, false);
        h.dispatch();
        assert!(h.state.menus.is_empty(), "the key closed the menu");
        crate::spawn::record_as(PID);
        let launch = h.state.new_launch();
        assert_eq!(
            launch.output,
            Some(two.name()),
            "a start from the menu's key"
        );
        assert!(crate::spawn::spawn("true", &h.state.env, Some(&launch)));
        h.key(KEY_A, true);
        h.key(KEY_A, false);
        h.dispatch();
        assert_eq!(
            h.state.input_output(),
            Some(one),
            "typing went on in the window on TEST-1"
        );
        let mut started = h.connect_as(PID);
        let t = h.map_toplevel(&mut started, "test.started", 300, 200);
        h.roundtrip(&mut started);
        assert_eq!(
            h.state.fit_output(t.id),
            Some(two),
            "the started window opens on TEST-2"
        );
    }

    #[test]
    fn super_opens_start_on_the_screen_whose_taskbar_has_the_keys() {
        let mut h = crate::harness::Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        let two = h.output("TEST-2", 1024, 768);
        let a = h.state.layout_box(Some(&one));
        h.pointer_to(f64::from(a.x + 500), 400.0);
        let bar = (h.state.bars.iter())
            .find(|b| b.output == two)
            .map(|b| b.tree)
            .expect("TEST-2's bar");
        h.state.focus_bar_item(bar, TaskbarHit::Start);
        assert_eq!(h.state.bar_shared.keys.map(|k| k.bar), Some(bar));
        assert_eq!(h.state.keys_output(), Some(two.clone()));
        h.key(KEY_LEFTMETA, true);
        h.key(KEY_LEFTMETA, false);
        h.dispatch();
        assert_eq!(
            h.state.menus.first().map(|m| m.output.clone()),
            Some(two),
            "Start opens on TEST-2"
        );
    }
}
