//! The taskbar with the keyboard: Super+T (`focus-taskbar`) puts it on Start, Super+B (`focus-tray`)
//! on the notification area. Escape hands the keyboard back; anything else taking it ends this.

use reprisekit::taskbar::TaskbarHit;
use reprisekit::taskbarfocus::{self, BarKey};
use reprisescene::TreeId;

use crate::compositor::State;
use crate::config::StartMenuStyle;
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
        let p = self.pointer_location();
        let Some(output) = self.output_at(p.x, p.y) else {
            return;
        };
        let Some((tree, items)) = (self.bars.iter())
            .find(|b| b.output == output)
            .map(|b| (b.tree, taskbarfocus::items(&b.layout)))
        else {
            return;
        };
        let at = if tray {
            taskbarfocus::tray_entry(&items)
        } else {
            TaskbarHit::Start
        };
        self.focus_bar_item(tree, at);
    }

    pub fn focus_bar_item(&mut self, tree: TreeId, at: TaskbarHit) {
        if self.desktop_locked() || crate::layer::holds_keyboard(self) || self.dialog_is_modal() {
            return;
        }
        let Some(output) = self.bar(tree).map(|b| b.output.clone()) else {
            return;
        };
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

    /// The window a window bind (maximize, snap) acts on and a fullscreen window covering the
    /// taskbar is: the focused one, or while the taskbar has the keyboard the one it took it from.
    pub fn bind_window(&self) -> Option<WindowId> {
        bind_window(self.focused, self.bar_shared.keys.map(|k| k.back))
            .filter(|&w| self.win(w).is_some_and(|x| x.mapped && !x.minimized))
    }

    pub fn bar_focus(&self, bar: &crate::taskbarview::Bar) -> Option<TaskbarHit> {
        let k = self.bar_shared.keys.filter(|k| k.bar == bar.tree)?;
        taskbarfocus::fit(&taskbarfocus::items(&bar.layout), k.at)
    }

    /// A press for the bar with the keyboard: its first keysym, Shift
    /// held or not. A key the bar has no use for is swallowed.
    pub fn bar_key(&mut self, sym: u32, shift: bool) {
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
        match k.back {
            Back::Window(w) if self.win(w).is_some_and(|x| x.mapped && !x.minimized) => {
                self.focus_window(w)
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
        let back = self.bar_shared.keys.map(|k| k.back);
        let order = &mut self.focus_order;
        order.retain(|p| *p != w);
        let at = match back {
            Some(Back::Window(b)) => order.iter().position(|p| *p == b),
            _ => None,
        };
        order.insert(at.unwrap_or(order.len()), w);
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
    /// took the keyboard from it hands the keyboard back to that window. A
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
            self.bar_shared.keys = None;
            self.redraw_taskbar(tree);
            crate::trayreveal::keys_gone(self, tree);
            crate::taskpreview::keys_gone(self);
            self.focus_window(w);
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
        } else if enter_toggles_run(crate::trayreveal::arrow_look(self), at, button) {
            crate::trayreveal::toggle(self, tree);
        } else {
            let mid = (
                f64::from(shown.x + r.x + r.width / 2),
                f64::from(shown.y + r.y + r.height / 2),
            );
            crate::access::click(self, mid, button);
        }
        let start_panel = button == BTN_LEFT
            && at == TaskbarHit::Start
            && self.config.startmenu_style != StartMenuStyle::Classic;
        if menus_were == 0 && !self.menus.is_empty() && !start_panel {
            self.enter_menu_keys();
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
/// on the arrow of a look that has one (`arrow_look`). A click would land
/// on nothing while an auto-hidden bar still slides in.
fn enter_toggles_run(arrow_look: bool, at: TaskbarHit, button: u32) -> bool {
    arrow_look && at == TaskbarHit::Chevron && button == BTN_LEFT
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
}
