//! The Blue Start menu's Log Off and Turn Off Computer: the Welcome panels, drawn Blue under
//! every interface. Shift turns the panel's Stand By into Hibernate.

use crate::compositor::State;
use crate::dialog::{Dialog, Style};

impl State {
    pub fn blue_log_off(&mut self) {
        let d = Dialog::log_off(crate::console::leave_offered(self));
        self.open_dialog(d.always_blue());
    }

    pub fn blue_turn_off(&mut self) {
        let d = self.turn_off_dialog().always_blue();
        self.open_dialog(d);
    }

    /// For a Welcome panel that changed sides: Disconnect stands in for Stand By and Switch User on
    /// the remote client's.
    pub(super) fn offer_for_side(&mut self, index: usize) {
        let Style::Welcome(w) = &self.dialogs.views[index].dialog.style else {
            return;
        };
        let (turn_off, always_blue) = (w.updates, w.always_blue);
        let d = match turn_off {
            true => self.turn_off_dialog(),
            false => Dialog::log_off(crate::console::leave_offered(self)),
        };
        self.dialogs.views[index].dialog = if always_blue { d.always_blue() } else { d };
    }

    pub(crate) fn dialog_shift(&mut self, on: bool) {
        let outcome = match self.dialogs.views.last_mut() {
            Some(v) => v.dialog.welcome_shift(on),
            None => return,
        };
        self.apply_dialog(outcome);
    }
}
