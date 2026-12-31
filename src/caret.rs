//! The compositor's own edit fields: which one has the keyboard, and its caret, which any edit or
//! click restarts shown. While Reprise takes the keys, the client surface with the seat's keyboard
//! is withheld from it, so its field unlights too.

use std::collections::HashSet;
use std::time::Duration;

use reprisekit::controls::{form::FocusedEdit, launcher};
use reprisekit::textedit::{FieldPress, TextEdit};
use smithay::input::keyboard::Keycode;
use smithay::reexports::calloop::{RegistrationToken, timer::TimeoutAction};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER};
use smithay::wayland::selection::data_device::set_data_device_focus;
use smithay::wayland::selection::primary_selection::set_primary_focus;

use crate::compositor::State;
use crate::input::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Interaction};
use crate::keyroute::{KeyRoute, Modes};
use crate::popups::Popup;

pub const BLINK: Duration = Duration::from_millis(530);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    Launcher,
    StartPanel,
    Dialog,
    Rename,
    StartRename,
    ClipView,
    EmojiView,
    NotifyReply,
}

pub struct Caret {
    timer: Option<RegistrationToken>,
    pub on: bool,
    blink: reprisekit::anim::CaretBlink,
    /// A popup that takes every key held the keys at the last `follow_client_keyboard`.
    closing: bool,
    /// [`State::shell_holds_keys`] at the last `keyboard_moved`.
    pub shell_keys: bool,
    /// The X11 window a withhold took the keyboard from, and the keys it heard go down before.
    x11_left: Option<(WlSurface, HashSet<Keycode>)>,
}

impl Default for Caret {
    fn default() -> Self {
        Caret {
            timer: None,
            on: true,
            blink: Default::default(),
            closing: false,
            shell_keys: false,
            x11_left: None,
        }
    }
}

impl State {
    /// The field that keys, the clipboard and the caret go to, in priority order.
    pub fn editor(&self) -> Option<Editor> {
        if self.start_renaming().is_some() {
            return Some(Editor::StartRename);
        }
        if self.launcher.is_some() {
            return Some(Editor::Launcher);
        }
        if self.start_panel.is_some() {
            return Some(Editor::StartPanel);
        }
        if self.panels.clipview.is_some() {
            return Some(Editor::ClipView);
        }
        if self.panels.emojiview.is_some() {
            return Some(Editor::EmojiView);
        }
        if crate::notifyview::reply_focused(self) {
            return Some(Editor::NotifyReply);
        }
        if self.dialog_has_keyboard()
            && self.dialogs.views.last().is_some_and(|v| v.dialog.focused_edit().is_some())
        {
            return Some(Editor::Dialog);
        }
        self.desktop.as_ref().is_some_and(|d| d.rename.is_some()).then_some(Editor::Rename)
    }

    pub(crate) fn focused_edit(&self, editor: Editor) -> Option<FocusedEdit<'_>> {
        let edit = match editor {
            Editor::Dialog => return self.dialogs.views.last()?.dialog.focused_edit(),
            Editor::Rename => &self.desktop.as_ref()?.rename.as_ref()?.1,
            Editor::StartRename => &self.menus.iter().find_map(|m| m.rename.as_ref())?.1,
            Editor::Launcher => self.launcher.as_ref()?.model.edit(),
            Editor::StartPanel => self.start_panel.as_ref()?.model.edit(),
            Editor::ClipView => self.panels.clipview.as_ref()?.model.edit(),
            Editor::EmojiView => self.panels.emojiview.as_ref()?.model.edit(),
            Editor::NotifyReply => crate::notifyview::reply_edit(self)?,
        };
        Some(FocusedEdit::Line(edit))
    }

    /// Where a plain letter would go, as an edit field reads it to light: its own edit menu and
    /// a drag act on its selection, so they leave the letter where it was.
    pub(crate) fn field_letter_route(&self) -> KeyRoute {
        crate::keyroute::letter_route(&self.field_letter_modes())
    }

    fn field_letter_modes(&self) -> Modes {
        let mut modes = self.key_modes();
        if self.edit_menu_open() {
            modes.popups.retain(|p| *p != Popup::Menu);
        }
        modes.dragging = false;
        modes
    }

    /// Call wherever what takes the keys may change: redraws the fields typing moved between and
    /// queues `follow_client_keyboard`.
    pub(crate) fn follow_field_keyboard(&mut self) {
        // Once the event is done: it may open a switcher or a menu only after this.
        self.handle.insert_idle(|s| s.follow_after_event());
        self.follow_pick_field();
        let desktop_marks = self.desktop.as_ref().is_some_and(|d| d.keyed.is_some());
        if !self.is_renaming()
            && !desktop_marks
            && self.dialogs.views.is_empty()
            && !crate::notifyview::reply_focused(self)
        {
            return;
        }
        self.handle.insert_idle(|s| {
            let rename = s.desktop.as_ref().filter(|_| s.is_renaming());
            let keyed = s.desktop.as_ref().and_then(|d| d.keyed);
            if rename.is_some_and(|d| d.rename_keyed != s.rename_has_keyboard())
                || keyed.is_some_and(|k| k != s.desktop_has_keyboard())
            {
                s.relayout_desktop();
            }
            if (s.dialogs.views.last()).is_some_and(|v| v.keyed != s.dialog_takes_typing()) {
                s.redraw_top_dialog();
            }
            crate::notifyview::follow_keyboard(s);
        });
    }

    fn client_letter_modes(&self) -> Modes {
        let mut modes = self.field_letter_modes();
        // `captured` follows the source of the input being handled; remote keys reach the client.
        modes.captured = false;
        modes
    }

    pub(crate) fn withholds_client(&self) -> bool {
        withholds(&self.client_letter_modes())
    }

    /// A give-back waits for a queued reader sync, so the closed popup's tree loses the focus
    /// before the window takes it back.
    pub(crate) fn follow_after_event(&mut self) {
        if self.withholds_client() || !crate::access::sync_queued(self) {
            self.follow_client_keyboard();
        }
    }

    /// The seat's keyboard focus, unless withheld.
    pub(crate) fn client_hearing_keys(&self) -> Option<WlSurface> {
        let keyboard = self.keyboard();
        keyboard.current_focus().filter(|_| !keyboard.is_withheld())
    }

    /// Withholds the seat's keyboard from its client surface while a letter would not reach it, and
    /// gives it back after.
    pub(crate) fn follow_client_keyboard(&mut self) {
        let keyboard = self.keyboard();
        let modes = self.client_letter_modes();
        let withhold = withholds(&modes);
        let closes = withhold && (closes_client_popups(&modes) || self.consent_form_has_keyboard());
        let was_closing = std::mem::replace(&mut self.caret.closing, closes);
        if closes && !was_closing && keyboard.current_focus().is_some() {
            self.handle.insert_idle(crate::xwayland::menus::dismiss);
        }
        let picker = self.panels.clipview.is_some() || self.panels.emojiview.is_some();
        if withhold && !picker {
            self.panels.over = None;
        }
        if withhold != keyboard.is_withheld() {
            self.flush_motion();
            let serial = SERIAL_COUNTER.next_serial();
            if withhold {
                if picker {
                    self.panels.over = self.picker_took_keyboard();
                }
                // Before the leave, after which no field is on.
                let field = self.client_field().map(|(surface, _)| (surface, String::new()));
                let waits = self.ime.owed.take().filter(|(_, text)| !text.is_empty());
                self.ime.owed = field.or(waits);
                // Smithay deactivates the input method on the leave, as on any.
                if keyboard.current_focus().is_some() {
                    self.ime.vk.im_deactivated();
                }
                let mut down = keyboard.pressed_keys();
                down.retain(|k| !self.key_input.held.is_taken(k.raw()));
                let x11 = keyboard.current_focus().filter(|s| !down.is_empty() && self.is_x11(s));
                self.caret.x11_left = x11.map(|s| (s, down));
                keyboard.withhold(self, serial);
            } else {
                self.vk_restore();
                // The enter reaches `focus_changed`, as any enter does.
                keyboard.restore(self, serial);
                if let Some(w) = self.panels.over.take() {
                    self.picker_gave_back(w);
                }
            }
        }
        // Xwayland drops the release of a key let go of since, so an X11 program takes it as held
        // until the X focus comes again. Not before the key is up: Alt+F is still that until then.
        let up = |(_, down): &mut (_, HashSet<_>)| down.is_disjoint(&keyboard.pressed_keys());
        if !withhold
            && let Some((left, _)) = self.caret.x11_left.take_if(up)
            && keyboard.current_focus() == Some(left)
        {
            self.xwayland.renew_focus();
        }
        // After the withhold, so the keyboard going back to the popup's parent only records it.
        if closes && crate::popupgrab::open(self) {
            crate::popupgrab::dismiss(self);
        }
        self.keyboard_moved();
    }

    /// Whether a shell surface holds the keys the focused window would hear. The window's own menu
    /// and its keyboard move or size do not count.
    fn shell_holds_keys(&self) -> bool {
        let keyboard = self.keyboard();
        let own = self.focused.is_some_and(|w| {
            self.menu_root() == Some(crate::menuview::MenuRoot::Window(w))
                || (self.interaction.is_keyboard() && self.interaction.acts_on(w))
        });
        (keyboard.is_withheld() && !own)
            || (keyboard.current_focus()).is_some_and(|f| crate::layer::is_layer_or_popup(self, &f))
    }

    /// Call after every keyboard move: a client that hears no keys hears of no copies and takes no
    /// shortcuts, and the focused window's frame follows what [`State::draws_active`] reads.
    pub(crate) fn keyboard_moved(&mut self) {
        // Smithay tells `focus_changed` of enters only.
        if self.client_hearing_keys().is_none() {
            set_data_device_focus(&self.dh, &self.seat, None);
            set_primary_focus(&self.dh, &self.seat, None);
            self.refresh_inhibitors(None);
        }
        let held = self.shell_holds_keys();
        if std::mem::replace(&mut self.caret.shell_keys, held) != held
            && let Some(w) = self.focused
        {
            self.redraw_changed(|s| s.redraw_frame(w));
        }
    }

    pub fn restart_caret(&mut self) {
        self.caret.on = true;
        self.caret.blink.stir();
        if let Some(t) = self.caret.timer.take() {
            self.handle.remove(t);
        }
        self.caret.timer = Some(crate::timers::every(&self.handle, BLINK, State::blink));
        self.follow_field_keyboard();
    }

    pub fn stop_caret(&mut self) {
        self.caret.on = true;
        if let Some(t) = self.caret.timer.take() {
            self.handle.remove(t);
        }
        self.follow_field_keyboard();
    }

    /// `act` gets the search field of panel `editor` and the byte at layout `x`.
    fn in_search_field(
        &mut self,
        editor: Editor,
        x: f64,
        act: impl FnOnce(&mut TextEdit, &mut FieldPress, usize),
    ) {
        let launcher_scale = self.launcher_scale();
        let State { launcher, start_panel, start_panel_text, panels, config, text, .. } = self;
        let (theme, text) = (|s| config.theme.scaled(s), |s| text.for_output(s));
        let device = |left: i32, s: i32| ((x - f64::from(left)) * f64::from(s)).floor() as i32;
        let mut event = launcher::Event::None;
        match editor {
            Editor::Launcher => {
                if let Some(v) = launcher {
                    let s = launcher_scale;
                    event = v.model.in_field(&theme(s), text(s), device(v.at.0, s), act);
                }
            }
            Editor::StartPanel => {
                if let Some(v) = start_panel {
                    let (x, s) = (v.local(x, 0.0).0 * v.scale, v.scale);
                    v.model.in_field(start_panel_text.for_output(s), s, x, act);
                }
            }
            Editor::ClipView => {
                if let Some(v) = &mut panels.clipview {
                    let s = v.target.scale();
                    v.model.in_field(&theme(s), text(s), device(v.origin.0, s), act);
                }
            }
            Editor::EmojiView => {
                if let Some(v) = &mut panels.emojiview {
                    let s = v.target.scale();
                    v.model.in_field(&theme(s), text(s), device(v.origin.0, s), act);
                }
            }
            Editor::Dialog | Editor::Rename | Editor::StartRename | Editor::NotifyReply => {}
        }
        self.restart_caret();
        match editor {
            Editor::Launcher => self.apply_launcher(event),
            _ => self.redraw_editor(editor),
        }
    }

    /// The caret goes to the press at layout `pos` first.
    pub(crate) fn search_field_press(
        &mut self,
        editor: Editor,
        button: u32,
        pos: Point<f64, Logical>,
        time: u32,
    ) {
        let at = (pos.x as i32, pos.y as i32);
        match button {
            BTN_LEFT => {
                let shift = self.keyboard().modifier_state().shift;
                let click = self.config.theme.metrics.click(at.0, at.1, time);
                self.in_search_field(editor, pos.x, |e, p, i| p.press(e, i, click, shift));
                self.interaction = Interaction::FieldDrag { editor };
            }
            BTN_RIGHT => {
                self.in_search_field(editor, pos.x, |e, _, i| _ = e.press_for_menu(i));
                self.open_edit_menu(Some(at));
            }
            BTN_MIDDLE => {
                self.in_search_field(editor, pos.x, |e, _, i| _ = e.press_middle(i));
                if let Some(target) = self.focused_paste_target() {
                    self.clip_paste_primary(target);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn search_field_sweep(&mut self, editor: Editor, x: f64) {
        self.in_search_field(editor, x, |e, p, i| _ = p.motion(e, i));
    }

    fn blink(&mut self) -> TimeoutAction {
        let Some(editor) = self.editor() else {
            self.caret.on = true;
            self.caret.timer = None;
            return TimeoutAction::Drop;
        };
        self.caret.on = self.caret.blink.turn(self.caret.on);
        match editor {
            Editor::Dialog => self.blink_dialog(),
            _ => self.redraw_editor(editor),
        }
        if self.caret.blink.rests() {
            self.caret.timer = None;
            return TimeoutAction::Drop;
        }
        TimeoutAction::ToDuration(BLINK)
    }
}

/// Whether a letter would not reach the client.
fn withholds(modes: &Modes) -> bool {
    // A locker hears keys through the seat; the login screen has no client to withhold from.
    !matches!(
        crate::keyroute::letter_route(modes),
        KeyRoute::Client | KeyRoute::Lock | KeyRoute::Greeter
    )
}

/// Popups that take every key close a client's popups, as a press outside them would.
fn closes_client_popups(m: &Modes) -> bool {
    !m.locked
        && !m.greeter
        && (m.up(Popup::Menu)
            || m.up(Popup::StartPanel)
            || m.up(Popup::Launcher)
            || m.up(Popup::Overview)
            || m.up(Popup::Calendar)
            || m.notify_reply_focused)
}

#[cfg(test)]
mod tests;
