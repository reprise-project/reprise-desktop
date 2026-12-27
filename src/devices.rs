//! Keyboards' lights, touchscreens and drawing tablets: the state each keeps (`touch`, `tablet`,
//! `tabletpad`) and what one coming or going changes.

use smithay::{
    backend::input::{Device, DeviceCapability},
    input::{
        keyboard::LedState,
        tablet::{TabletDescriptor, TabletSeatTrait},
    },
    reexports::{input, wayland_server::DisplayHandle},
};

use crate::{compositor::State, tablet::TabletState, touch::TouchState};

pub struct Devices {
    pub touch: TouchState,
    pub tablet: TabletState,
    pub pads: crate::tabletpad::Pads,
    keyboards: Vec<input::Device>,
    lights: LedState,
}

impl Devices {
    pub fn new(dh: &DisplayHandle) -> Devices {
        Devices {
            touch: TouchState::default(),
            tablet: TabletState::new(dh),
            pads: crate::tabletpad::Pads::default(),
            keyboards: Vec::new(),
            lights: LedState::default(),
        }
    }

    /// The kernel puts the console's own lights on every keyboard as one with lights comes, before
    /// libinput tells of it.
    pub fn keyboard_added(&mut self, device: &input::Device) {
        if device.has_capability(input::DeviceCapability::Keyboard) {
            self.keyboards.push(device.clone());
            self.light_keyboards();
        }
    }

    fn light_keyboards(&mut self) {
        for k in &mut self.keyboards {
            k.led_update(self.lights.into());
        }
    }

    pub fn keyboard_removed(&mut self, device: &input::Device) {
        self.keyboards.retain(|k| k != device);
    }
}

impl State {
    /// The computer's keyboards light Caps, Num and Scroll Lock as their own keys have them.
    pub fn sync_lights(&mut self) {
        let lights = match self.console.keys.lights() {
            Some(own) => own,
            // Its keymap starts with every lock off, and the person's next key takes it away.
            None if self.ime.vk.foreign() => return,
            None => self.keyboard().led_state(),
        };
        if std::mem::replace(&mut self.devices.lights, lights) != lights {
            self.devices.light_keyboards();
        }
    }

    /// A new input device: a touchscreen gives the seat wl_touch, a tablet
    /// shows up in tablet-v2. A switch needs nothing until it toggles.
    pub fn device_added(&mut self, device: &impl Device) {
        let name = device.name();
        if device.has_capability(DeviceCapability::TabletTool) {
            log::info!("new tablet {name}");
            self.tablet_added(device);
            let dh = self.dh.clone();
            self.seat.tablet_seat().add_wp_tablet(&dh, &TabletDescriptor::from(device));
        }
        if device.has_capability(DeviceCapability::Touch) {
            log::info!("new touchscreen {name}");
            self.touch_added(device);
        }
        if device.has_capability(DeviceCapability::Switch) {
            log::info!("new switch {name}");
        }
    }

    pub fn device_removed(&mut self, device: &impl Device) {
        if device.has_capability(DeviceCapability::TabletTool) {
            self.tablet_removed(device, &TabletDescriptor::from(device));
        }
        if device.has_capability(DeviceCapability::Touch) {
            self.touch_removed(device);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::{Harness, keys::*};

    #[test]
    fn the_lights_show_the_lock_keys_as_the_computers_own_keyboard_has_them() {
        let lit = |h: &Harness| {
            let l = h.state.devices.lights;
            (l.num.unwrap(), l.caps.unwrap())
        };
        let mut h = Harness::with_toml("[keyboard]\nnum_lock = true\n");
        h.dispatch();
        assert_eq!(lit(&h), (true, false), "at log on");
        h.tap_key(KEY_CAPSLOCK);
        assert_eq!(lit(&h), (true, true));
        let mut v = h.connect();
        let vk = v.virtual_keyboard_on("de");
        h.roundtrip(&mut v);
        v.vk_key(vk, KEY_B, true);
        v.vk_key(vk, KEY_B, false);
        h.roundtrip(&mut v);
        assert!(h.state.ime.vk.foreign());
        assert_eq!(lit(&h), (true, true), "under a virtual keyboard's keymap");

        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        h.remote_key(KEY_CAPSLOCK, true);
        h.remote_key(KEY_CAPSLOCK, false);
        assert_eq!(lit(&h), (false, false), "a remote client's Caps Lock");
        h.tap_key(KEY_CAPSLOCK);
        assert_eq!(lit(&h), (false, true));
    }
}
