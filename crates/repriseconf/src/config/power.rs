use super::read::{section, within};
use serde::de::Error;
use serde::{Deserialize, Deserializer};

reprisexdg::names! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum PowerAction {
        Nothing = "nothing",
        ScreenOff = "screen_off",
        Lock = "lock",
        Standby = "standby",
        Hibernate = "hibernate",
        TurnOff = "turnoff",
        Ask = "ask",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PowerConfig {
    pub standby: String,
    pub poweroff: String,
    pub reboot: String,
    pub hibernate: String,
    pub lid_close: PowerAction,
    pub power_button: PowerAction,
    pub sleep_button: PowerAction,
    /// Percent. reprise-power raises the battery alarms; the compositor only carries these.
    #[serde(deserialize_with = "within::<0, 100, _, _>")]
    pub battery_low: u32,
    #[serde(deserialize_with = "within::<0, 100, _, _>")]
    pub battery_critical: u32,
    #[serde(deserialize_with = "critical_action")]
    pub critical_action: PowerAction,
    /// reprise-power holds the power saver profile while the battery is at or under `battery_low`.
    pub low_battery_saver: bool,
    pub always_show_icon: bool,
    pub lock_on_sleep: bool,
    /// Command for an ext-session-lock-v1 locker; empty keeps the built-in dialog (`sessionlock`).
    pub locker: String,
}

impl Default for PowerConfig {
    fn default() -> Self {
        PowerConfig {
            standby: "systemctl suspend".into(),
            poweroff: "systemctl poweroff".into(),
            reboot: "systemctl reboot".into(),
            hibernate: "systemctl hibernate".into(),
            lid_close: PowerAction::Standby,
            power_button: PowerAction::Ask,
            sleep_button: PowerAction::Standby,
            battery_low: 10,
            battery_critical: 3,
            critical_action: PowerAction::Hibernate,
            low_battery_saver: true,
            always_show_icon: false,
            lock_on_sleep: true,
            locker: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LockConfig {
    /// A Bluetooth address (upper case) or a BlueZ device object path; empty is off.
    #[serde(deserialize_with = "away_device")]
    pub away_device: String,
    /// Seconds the device stays disconnected before the lock.
    pub away_after_s: u32,
    #[serde(deserialize_with = "lock_media")]
    pub media: LockMedia,
}

impl Default for LockConfig {
    fn default() -> Self {
        LockConfig { away_device: String::new(), away_after_s: 30, media: LockMedia::default() }
    }
}

reprisexdg::names! {
    /// `[lock] media`: the lock's now-playing strip with the track's title and artist, its buttons
    /// alone, or no strip.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum LockMedia {
        #[default]
        Title = "title",
        Controls = "controls",
        Off = "off",
    }
}

/// Trimmed, an address in upper case. Anything but an address like `AA:BB:CC:DD:EE:FF`, an object
/// path or nothing is an error.
fn away_device<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let text = String::deserialize(d)?;
    let v = text.trim();
    if v.is_empty() || (v.starts_with('/') && object_path_ok(v)) {
        return Ok(v.to_string());
    }
    let parts: Vec<&str> = v.split(':').collect();
    let hex = |p: &&str| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit());
    if parts.len() == 6 && parts.iter().all(hex) {
        return Ok(v.to_ascii_uppercase());
    }
    Err(D::Error::custom(format_args!(
        "{v:?} is neither a Bluetooth address like \"AA:BB:CC:DD:EE:FF\" nor a BlueZ object path"
    )))
}

/// An unknown value reads as off, the least shown, rather than failing back to title.
fn lock_media<'de, D: Deserializer<'de>>(d: D) -> Result<LockMedia, D::Error> {
    let v = toml::Value::deserialize(d)?;
    Ok(v.as_str().and_then(LockMedia::named).unwrap_or_else(|| {
        log::warn!("config: lock.media {v} is not title, controls or off; reading off");
        LockMedia::Off
    }))
}

/// Not one that needs a person or keeps the battery draining.
fn critical_action<'de, D: Deserializer<'de>>(d: D) -> Result<PowerAction, D::Error> {
    match PowerAction::deserialize(d)? {
        a @ (PowerAction::Ask | PowerAction::ScreenOff | PowerAction::Lock) => {
            Err(D::Error::custom(format_args!(
                "cannot be {:?}: nothing, standby, hibernate or turnoff",
                a.name()
            )))
        }
        a => Ok(a),
    }
}

/// D-Bus object path syntax: `/`-separated non-empty `[A-Za-z0-9_]` elements.
fn object_path_ok(v: &str) -> bool {
    v == "/"
        || v[1..]
            .split('/')
            .all(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// Idle timeouts in seconds; zero disables the step. All pause while a client holds an idle inhibitor.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(from = "FileIdle")]
pub struct IdleConfig {
    pub lock_after: u32,
    pub screen_off_after: u32,
    pub blank_after: u32,
    pub suspend_after: u32,
    /// Seconds to dim before `lock_after`; any input brings it back. Zero locks
    /// without a dim; meaningless with `lock_after` 0.
    pub lock_fade: u32,
    /// These in place of the above while on battery.
    pub battery: IdleOverrides,
}

impl Default for IdleConfig {
    fn default() -> Self {
        IdleConfig {
            lock_after: 600,
            screen_off_after: 900,
            blank_after: 0,
            suspend_after: 0,
            lock_fade: 0,
            battery: IdleOverrides {
                screen_off_after: Some(300),
                suspend_after: Some(1200),
                ..IdleOverrides::default()
            },
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FileIdle {
    lock_after: Option<u32>,
    screen_off_after: Option<u32>,
    blank_after: Option<u32>,
    suspend_after: Option<u32>,
    lock_fade: Option<u32>,
    #[serde(deserialize_with = "section")]
    battery: IdleOverrides,
}

impl From<FileIdle> for IdleConfig {
    /// A time that `[idle]` sets holds on battery too, before the battery's own default.
    fn from(file: FileIdle) -> Self {
        let default = IdleConfig::default();
        let (own, battery) = (default.battery, file.battery);
        IdleConfig {
            lock_after: file.lock_after.unwrap_or(default.lock_after),
            screen_off_after: file.screen_off_after.unwrap_or(default.screen_off_after),
            blank_after: file.blank_after.unwrap_or(default.blank_after),
            suspend_after: file.suspend_after.unwrap_or(default.suspend_after),
            lock_fade: file.lock_fade.unwrap_or(default.lock_fade),
            battery: IdleOverrides {
                screen_off_after: battery
                    .screen_off_after
                    .or(file.screen_off_after)
                    .or(own.screen_off_after),
                suspend_after: battery.suspend_after.or(file.suspend_after).or(own.suspend_after),
                ..battery
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IdleOverrides {
    pub lock_after: Option<u32>,
    pub screen_off_after: Option<u32>,
    pub blank_after: Option<u32>,
    pub suspend_after: Option<u32>,
}
