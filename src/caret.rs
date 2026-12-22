//! The compositor's own edit fields: which one has the keyboard, and its
//! caret. One timer toggles the caret every 530 ms; any edit or click
//! restarts it with the caret shown. A client's surface holding the seat's
//! keyboard is withheld from it while Reprise takes the keys, so its field
//! unlights too.

use std::time::Duration;

use smithay::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::SERIAL_COUNTER;

use crate::compositor::State;
use crate::keyroute::{KeyRoute, Modes};

pub const BLINK: Duration = Duration::from_millis(530);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    Launcher,
    StartPanel,
    Dialog,
    Rename,
    /// A Start menu row's rename box (`menuview::startedit`).
    StartRename,
    ClipView,
    EmojiView,
    NotifyReply,
}

pub struct Caret {
    timer: Option<RegistrationToken>,
    pub on: bool,
    /// A popup that takes every key held the keys at the last `follow_client_keyboard`.
    closing: bool,
    /// [`State::shell_holds_keys`] at the last `follow_frame_keys`.
    shell_keys: bool,
}

impl Default for Caret {
    fn default() -> Self {
        Caret {
            timer: None,
            on: true,
            closing: false,
            shell_keys: false,
        }
    }
}

impl State {
    /// The field with the keyboard, in priority order: a Start menu row's rename box, launcher,
    /// Start menu search, clipboard history, emoji picker, notification reply, top dialog,
    /// rename. Keys, the clipboard and the caret go to it.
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
            && self
                .dialogs
                .views
                .last()
                .is_some_and(|v| v.dialog.focused_edit().is_some())
        {
            return Some(Editor::Dialog);
        }
        self.desktop
            .as_ref()
            .is_some_and(|d| d.rename.is_some())
            .then_some(Editor::Rename)
    }

    /// Where a plain letter would go, as an edit field reads it to light: its own edit menu and
    /// a drag act on its selection, so they leave the letter where it was.
    pub(crate) fn field_letter_route(&self) -> KeyRoute {
        crate::keyroute::letter_route(&self.field_letter_modes())
    }

    fn field_letter_modes(&self) -> Modes {
        let mut modes = self.key_modes();
        modes.menus_open &= !self.edit_menu_open();
        modes.dragging = false;
        modes
    }

    /// Redraws the rename box, desktop marks, top dialog or balloon reply that typing moved to or
    /// from, drops the unoffered pick of a field that lost the keys ([`State::follow_pick_field`])
    /// and queues `follow_client_keyboard`; called wherever what takes the keys may change.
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

    /// Whether the seat's keyboard should be withheld from its client surface now.
    pub(crate) fn withholds_client(&self) -> bool {
        withholds(&self.client_letter_modes())
    }

    /// `follow_client_keyboard` once an event is done; a give-back waits for a queued reader
    /// sync, so the closed popup's tree loses the focus before the window takes it back.
    pub(crate) fn follow_after_event(&mut self) {
        if self.withholds_client() || !crate::access::sync_queued(self) {
            self.follow_client_keyboard();
        }
    }

    /// The client surface hearing the seat's keys: its keyboard focus, unless withheld.
    pub(crate) fn client_hearing_keys(&self) -> Option<WlSurface> {
        let keyboard = self.seat.get_keyboard()?;
        keyboard.current_focus().filter(|_| !keyboard.is_withheld())
    }

    /// Withholds the seat's keyboard from its client surface while a letter would not reach it
    /// (`field_letter_route`), and gives it back after; see `closes_client_popups`.
    pub(crate) fn follow_client_keyboard(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let modes = self.client_letter_modes();
        let withhold = withholds(&modes);
        let closes = withhold && (closes_client_popups(&modes) || self.consent_form_has_keyboard());
        let was_closing = std::mem::replace(&mut self.caret.closing, closes);
        if closes && !was_closing && keyboard.current_focus().is_some() {
            self.handle.insert_idle(crate::xwayland::menus::dismiss);
        }
        if withhold != keyboard.is_withheld() {
            self.flush_motion();
            let serial = SERIAL_COUNTER.next_serial();
            if withhold {
                // Smithay deactivates the input method on the leave, as on any.
                if keyboard.current_focus().is_some() {
                    self.ime.vk.im_deactivated();
                }
                keyboard.withhold(self, serial);
                // The restore's enter reaches `focus_changed`; focus moves meanwhile do not.
                self.keyboard_turn.forget_window();
            } else {
                // The enter reaches `focus_changed`, as any enter does.
                keyboard.restore(self, serial);
            }
        }
        // After the withhold, so the keyboard going back to the popup's parent only records it.
        if closes && crate::popupgrab::open(self) {
            crate::popupgrab::dismiss(self);
            self.refocus_window_over_keyless_layer();
        }
        self.follow_frame_keys();
    }

    /// Whether a shell surface holds the keys the focused window would hear: the seat's keyboard
    /// is withheld for anything but the window's own window menu or its keyboard move or size, or
    /// a layer surface or one of its popups has it.
    pub(crate) fn shell_holds_keys(&self) -> bool {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return false;
        };
        let own = self.focused.is_some_and(|w| {
            self.menu_root() == Some(crate::menuview::MenuRoot::Window(w))
                || (self.interaction.is_keyboard() && self.interaction.acts_on(w))
        });
        (keyboard.is_withheld() && !own)
            || (keyboard.current_focus()).is_some_and(|f| crate::layer::is_layer_or_popup(self, &f))
    }

    /// Redraws the focused window's frame when [`State::shell_holds_keys`] changed since the last
    /// call; called after every keyboard move ([`State::draws_active`]).
    pub(crate) fn follow_frame_keys(&mut self) {
        let held = self.shell_holds_keys();
        if std::mem::replace(&mut self.caret.shell_keys, held) != held
            && let Some(w) = self.focused
        {
            self.redraw_changed(|s| s.redraw_frame(w));
        }
    }

    /// A layer surface that takes no keys (a bar whose menu just closed) gets none back: the
    /// active window does, as Escape closes the popup that took the keys.
    fn refocus_window_over_keyless_layer(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if !(keyboard.current_focus()).is_some_and(|f| crate::layer::takes_no_keys(self, &f)) {
            return;
        }
        let window = self
            .focused
            .and_then(|w| self.win(w))
            .map(|w| w.wl_surface().clone());
        if let Some(window) = window {
            keyboard.set_focus(self, Some(window), SERIAL_COUNTER.next_serial());
        }
    }

    pub fn restart_caret(&mut self) {
        self.caret.on = true;
        if let Some(t) = self.caret.timer.take() {
            self.handle.remove(t);
        }
        let token = self
            .handle
            .insert_source(Timer::from_duration(BLINK), |_, _, state| state.blink());
        match token {
            Ok(t) => self.caret.timer = Some(t),
            Err(e) => log::warn!("caret timer: {}", e.error),
        }
        self.follow_field_keyboard();
    }

    pub fn stop_caret(&mut self) {
        self.caret.on = true;
        if let Some(t) = self.caret.timer.take() {
            self.handle.remove(t);
        }
        self.follow_field_keyboard();
    }

    fn blink(&mut self) -> TimeoutAction {
        let Some(editor) = self.editor() else {
            self.caret.on = true;
            self.caret.timer = None;
            return TimeoutAction::Drop;
        };
        self.caret.on = !self.caret.on;
        match editor {
            Editor::Launcher => self.redraw_launcher(),
            Editor::Dialog => self.blink_dialog(),
            Editor::Rename => self.relayout_desktop(),
            Editor::StartRename => self.redraw_start_rename(),
            Editor::StartPanel => self.redraw_start_panel(),
            Editor::ClipView => self.redraw_clipview(),
            Editor::EmojiView => self.redraw_emoji(),
            Editor::NotifyReply => crate::notifyview::blink(self),
        }
        TimeoutAction::ToDuration(BLINK)
    }
}

/// Whether `modes` withhold the client's keyboard: a letter would not reach it.
fn withholds(modes: &Modes) -> bool {
    // A locker hears keys through the seat; the login screen has no client to withhold from.
    !matches!(
        crate::keyroute::letter_route(modes),
        KeyRoute::Client | KeyRoute::Lock | KeyRoute::Greeter
    )
}

/// The popups that take every key close a client's open popups, as a press outside them would.
fn closes_client_popups(m: &Modes) -> bool {
    !m.locked
        && !m.greeter
        && (m.menus_open
            || m.start_panel_open
            || m.launcher_open
            || m.overview_open
            || m.calendar_open
            || m.notify_reply_focused)
}

#[cfg(test)]
mod tests;
