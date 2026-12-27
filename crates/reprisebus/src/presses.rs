//! Which keys a queue may drop on their way to a screen reader. A reader that follows its own
//! modifier by press and release takes it for held when the release goes missing, and a key pressed
//! in one program can come up in another. So a queue drops presses, and a release only with a press
//! that it dropped itself. The registry's queue also keeps back the unseen release of any key but a
//! reader's own, as its press may have gone into a password box.

use std::collections::HashMap;

/// The keys that are down by keycode, and whether a press of them went into the queue.
#[derive(Default)]
pub(crate) struct Presses(HashMap<u32, bool>);

impl Presses {
    /// Whether the key goes into the queue, `room` being whether a press may.
    pub(crate) fn admit(&mut self, keycode: u32, pressed: bool, room: bool) -> bool {
        if !pressed {
            return self.0.remove(&keycode) != Some(false);
        }
        *self.0.entry(keycode).or_default() |= room;
        room
    }

    pub(crate) fn went_in(&self, keycode: u32) -> bool {
        self.0.get(&keycode) == Some(&true)
    }

    /// The presses `lost` still holds are dropped here too, though they went in.
    pub(crate) fn lose(&mut self, lost: Presses) {
        self.0.extend(lost.0);
    }
}
