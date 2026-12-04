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
    ClipView,
    EmojiView,
    NotifyReply,
}

pub struct Caret {
    timer: Option<RegistrationToken>,
    pub on: bool,
}

impl Default for Caret {
    fn default() -> Self {
        Caret {
            timer: None,
            on: true,
        }
    }
}

impl State {
    /// The field with the keyboard, in priority order: launcher, Start menu
    /// search, clipboard history, emoji picker, notification reply, top
    /// dialog, rename. Keys, the clipboard and the caret go to it.
    pub fn editor(&self) -> Option<Editor> {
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
    /// from, and queues `follow_client_keyboard`; called wherever what takes the keys may change.
    pub(crate) fn follow_field_keyboard(&mut self) {
        // Once the event calling this is done: it may open a switcher or a menu only after this.
        self.handle.insert_idle(|s| s.follow_client_keyboard());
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

    /// Withholds the seat's keyboard from its client surface while a letter would not reach it
    /// (`field_letter_route`), and gives it back after.
    pub(crate) fn follow_client_keyboard(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let mut modes = self.field_letter_modes();
        // `captured` follows the source of the input being handled; remote keys reach the client.
        modes.captured = false;
        // A locker hears keys through the seat; the login screen has no client to withhold from.
        let withhold = !matches!(
            crate::keyroute::letter_route(&modes),
            KeyRoute::Client | KeyRoute::Lock | KeyRoute::Greeter
        );
        if withhold == keyboard.is_withheld() {
            return;
        }
        self.flush_motion();
        let serial = SERIAL_COUNTER.next_serial();
        if withhold {
            // Smithay deactivates the input method on the leave, as on any.
            if keyboard.current_focus().is_some() {
                self.ime.vk.im_deactivated();
            }
            keyboard.withhold(self, serial);
        } else {
            // The enter reaches `focus_changed`, as any enter does.
            keyboard.restore(self, serial);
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
            Editor::StartPanel => self.redraw_start_panel(),
            Editor::ClipView => self.redraw_clipview(),
            Editor::EmojiView => self.redraw_emoji(),
            Editor::NotifyReply => crate::notifyview::blink(self),
        }
        TimeoutAction::ToDuration(BLINK)
    }
}

#[cfg(test)]
mod tests;
