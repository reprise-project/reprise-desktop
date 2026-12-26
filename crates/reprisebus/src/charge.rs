//! The battery charge limit UPower offers where the kernel driver has `charge_control_*_threshold`.
//! UPower holds the thresholds and asks polkit.

use crate::polkit::{self, PROMPT_TIMEOUT};
use crate::{Props, prop};
use zbus::{Connection, OwnedObjectPath, Proxy};

pub const NAME: &str = "org.freedesktop.UPower";
const PATH: &str = "/org/freedesktop/UPower";
pub const DEVICE: &str = "org.freedesktop.UPower.Device";

/// UPower's `Type`.
const BATTERY: u32 = 2;

/// The `ChargeThresholdSettingsSupported` bit saying the end threshold applies.
const END_SETTING: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChargeLimit {
    /// The object path of each battery with a limit: two in some laptops.
    pub devices: Vec<String>,
    /// On for all of them.
    pub enabled: bool,
    /// Percent where charging stops; `None` when the firmware picks or they differ.
    pub end: Option<u8>,
}

impl ChargeLimit {
    /// `None` unless a system battery reports `ChargeThresholdSupported`.
    pub fn from_props(device: &str, props: &Props) -> Option<ChargeLimit> {
        let flag = |k: &str| prop(props, k).unwrap_or(false);
        let num = |k: &str| prop::<u32>(props, k);
        if num("Type") != Some(BATTERY) || !flag("PowerSupply") || !flag("ChargeThresholdSupported")
        {
            return None;
        }
        let end_applies =
            num("ChargeThresholdSettingsSupported").is_none_or(|s| s & END_SETTING != 0);
        let end = num("ChargeEndThreshold")
            .filter(|e| end_applies && (1..=100).contains(e))
            .map(|e| e as u8);
        Some(ChargeLimit {
            devices: vec![device.to_string()],
            enabled: flag("ChargeThresholdEnabled"),
            end,
        })
    }
}

/// Whether a `PropertiesChanged` naming `keys` may move the limit.
pub fn touches_limit<'a>(mut keys: impl Iterator<Item = &'a str>) -> bool {
    keys.any(|k| k.starts_with("ChargeThreshold") || k.ends_with("Threshold"))
}

/// Of every battery that has one.
pub async fn find(conn: &Connection) -> Option<ChargeLimit> {
    let upower = Proxy::new(conn, NAME, PATH, NAME).await.ok()?;
    let devices: Vec<OwnedObjectPath> = match upower.call("EnumerateDevices", &()).await {
        Ok(d) => d,
        Err(e) => {
            log::info!("charge limit: UPower unavailable ({e})");
            return None;
        }
    };
    let mut all: Option<ChargeLimit> = None;
    for path in devices {
        if let Ok(props) = crate::props(conn, NAME, path.as_str(), DEVICE).await
            && let Some(limit) = ChargeLimit::from_props(path.as_str(), &props)
        {
            match &mut all {
                None => all = Some(limit),
                Some(all) => {
                    all.devices.extend(limit.devices);
                    all.enabled &= limit.enabled;
                    all.end = all.end.filter(|_| all.end == limit.end);
                }
            }
        }
    }
    all
}

/// polkit may ask for a password through the session's agent.
pub async fn enable(conn: &Connection, devices: &[String], on: bool) -> zbus::Result<()> {
    for device in devices {
        let battery = Proxy::new(conn, NAME, device.as_str(), DEVICE).await?;
        polkit::call::<_, ()>(&battery, "EnableChargeThreshold", &(on,), PROMPT_TIMEOUT).await?;
    }
    Ok(())
}

/// [`find`], blocking, each call cut off after 5 s.
pub fn read() -> Option<ChargeLimit> {
    crate::wait(find(&crate::system().ok()?))
}

/// [`enable`], blocking until polkit and UPower answer or [`crate::polkit::PROMPT_TIMEOUT`] passes.
/// The error is what to tell the user; `None` when they dismissed the password prompt.
pub fn set(devices: &[String], on: bool) -> Result<(), Option<crate::polkit::Told>> {
    let set = crate::system().and_then(|conn| crate::wait(enable(&conn, devices, on)));
    set.map_err(|e| {
        log::warn!("charge limit {}: {e}", if on { "on" } else { "off" });
        crate::error::to_tell(e, crate::polkit::dismissed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use zbus::{OwnedVariant, Variant};

    fn props(entries: Vec<(&str, Variant<'static>)>) -> HashMap<String, OwnedVariant> {
        entries.into_iter().map(|(k, v)| (k.to_string(), v.try_to_owned().unwrap())).collect()
    }

    fn battery(extra: Vec<(&'static str, Variant<'static>)>) -> HashMap<String, OwnedVariant> {
        let mut all = vec![
            ("Type", Variant::from(2u32)),
            ("PowerSupply", Variant::from(true)),
            ("ChargeThresholdSupported", Variant::from(true)),
            ("ChargeThresholdEnabled", Variant::from(true)),
            ("ChargeStartThreshold", Variant::from(75u32)),
            ("ChargeEndThreshold", Variant::from(80u32)),
            ("ChargeThresholdSettingsSupported", Variant::from(3u32)),
        ];
        for (k, v) in extra {
            all.retain(|(key, _)| *key != k);
            all.push((k, v));
        }
        props(all)
    }

    const BAT0: &str = "/org/freedesktop/UPower/devices/battery_BAT0";

    #[test]
    fn a_supported_battery_reports_its_end_threshold() {
        assert_eq!(
            ChargeLimit::from_props(BAT0, &battery(vec![])),
            Some(ChargeLimit { devices: vec![BAT0.into()], enabled: true, end: Some(80) })
        );
        let off = battery(vec![("ChargeThresholdEnabled", Variant::from(false))]);
        assert_eq!(ChargeLimit::from_props(BAT0, &off).map(|l| l.enabled), Some(false));
    }

    #[test]
    fn an_unset_or_firmware_picked_end_is_none() {
        let end = |extra| ChargeLimit::from_props(BAT0, &battery(extra)).and_then(|l| l.end);
        assert_eq!(end(vec![("ChargeEndThreshold", Variant::from(u32::MAX))]), None);
        assert_eq!(end(vec![("ChargeEndThreshold", Variant::from(0u32))]), None);
        assert_eq!(
            end(vec![("ChargeThresholdSettingsSupported", Variant::from(4u32))]),
            None,
            "only firmware-controlled charging"
        );
        let mut no_bitmask = battery(vec![]);
        no_bitmask.remove("ChargeThresholdSettingsSupported");
        assert_eq!(
            ChargeLimit::from_props(BAT0, &no_bitmask).and_then(|l| l.end),
            Some(80),
            "UPower before the bitmask"
        );
    }

    #[test]
    fn only_a_system_battery_with_support_has_a_limit() {
        let none = |extra| ChargeLimit::from_props(BAT0, &battery(extra));
        assert_eq!(none(vec![("ChargeThresholdSupported", Variant::from(false))]), None);
        assert_eq!(none(vec![("PowerSupply", Variant::from(false))]), None, "a peripheral");
        assert_eq!(none(vec![("Type", Variant::from(1u32))]), None, "line power");
        assert_eq!(ChargeLimit::from_props(BAT0, &HashMap::new()), None, "UPower before 1.90");
    }

    #[test]
    fn threshold_keys_touch_the_limit() {
        assert!(touches_limit(["ChargeThresholdEnabled"].into_iter()));
        assert!(touches_limit(["Percentage", "ChargeEndThreshold"].into_iter()));
        assert!(!touches_limit(["Percentage", "State", "Energy"].into_iter()));
    }

    use crate::testbus::bus;

    use crate::testbus::connect;

    const BAT1: &str = "/org/freedesktop/UPower/devices/battery_BAT1";
    const LINE: &str = "/org/freedesktop/UPower/devices/line_power_AC";

    struct FakeUPower;

    #[zbus::interface(name = "org.freedesktop.UPower")]
    impl FakeUPower {
        fn enumerate_devices(&self) -> Vec<OwnedObjectPath> {
            [LINE, BAT0, BAT1].into_iter().map(|p| OwnedObjectPath::try_from(p).unwrap()).collect()
        }
    }

    struct FakeDevice {
        battery: bool,
        enabled: Arc<Mutex<bool>>,
        end: u32,
    }

    #[zbus::interface(name = "org.freedesktop.UPower.Device")]
    impl FakeDevice {
        fn enable_charge_threshold(
            &self,
            on: bool,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
        ) {
            *self.enabled.lock().unwrap() = on && crate::testbus::may_ask(&hdr);
        }
        #[zbus(property, name = "Type")]
        fn kind(&self) -> u32 {
            if self.battery { 2 } else { 1 }
        }
        #[zbus(property)]
        fn power_supply(&self) -> bool {
            true
        }
        #[zbus(property)]
        fn charge_threshold_supported(&self) -> bool {
            self.battery
        }
        #[zbus(property)]
        fn charge_threshold_enabled(&self) -> bool {
            *self.enabled.lock().unwrap()
        }
        #[zbus(property)]
        fn charge_end_threshold(&self) -> u32 {
            self.end
        }
    }

    #[test]
    fn the_limit_of_both_batteries_is_found_and_turned_on() {
        let bus = bus();
        zbus::block_on(async move {
            let on = [Arc::new(Mutex::new(true)), Arc::new(Mutex::new(false))];
            let upower = connect(&bus.1).await;
            crate::testbus::serve(&upower, PATH, FakeUPower).await;
            let line = FakeDevice { battery: false, enabled: Arc::default(), end: 0 };
            crate::testbus::serve(&upower, LINE, line).await;
            for (path, enabled, end) in [(BAT0, &on[0], 80), (BAT1, &on[1], 90)] {
                let bat = FakeDevice { battery: true, enabled: enabled.clone(), end };
                crate::testbus::serve(&upower, path, bat).await;
            }
            upower.request_name(NAME).await.unwrap();

            let conn = connect(&bus.1).await;
            let both = vec![BAT0.to_string(), BAT1.to_string()];
            let limit = |enabled| ChargeLimit { devices: both.clone(), enabled, end: None };
            assert_eq!(find(&conn).await, Some(limit(false)), "one of them is off");
            enable(&conn, &both, true).await.unwrap();
            assert_eq!(find(&conn).await, Some(limit(true)));
            enable(&conn, &both, false).await.unwrap();
            assert_eq!(on.map(|on| *on.lock().unwrap()), [false; 2]);
        });
    }

    #[test]
    fn no_upower_means_no_limit() {
        let bus = bus();
        let conn = zbus::block_on(connect(&bus.1));
        assert_eq!(zbus::block_on(find(&conn)), None);
    }
}
