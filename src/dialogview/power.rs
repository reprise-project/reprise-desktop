//! The Blue Start menu's Log Off and Turn Off Computer: the Welcome panels, drawn Blue under
//! every interface. Shift turns the panel's Stand By into Hibernate.

use crate::compositor::State;
use crate::dialog::Dialog;

impl State {
    pub fn blue_log_off(&mut self) {
        let d = Dialog::log_off(crate::console::leave_offered(self));
        self.open_dialog(d.always_blue());
    }

    pub fn blue_turn_off(&mut self) {
        let d = self.turn_off_dialog().always_blue();
        self.open_dialog(d);
    }

    pub(crate) fn dialog_shift(&mut self, on: bool) {
        let outcome = match self.dialogs.views.last_mut() {
            Some(v) => v.dialog.welcome_shift(on),
            None => return,
        };
        self.apply_dialog(outcome);
    }
}
