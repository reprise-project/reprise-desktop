//! What Reprise's own notification-area pictures show, named by meaning so each interface draws
//! its own (`interfaces::tray_art`). A program's tray item sends [`TrayArt::id`] next to its own
//! icon; the compositor parses it back with [`TrayArt::parse`], which takes nothing else.

use crate::art::signalbars;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayArt {
    Net {
        icon: NetIcon,
        vpn: bool,
        limited: bool,
    },
    Volume(Volume),
    Bluetooth {
        on: bool,
    },
    Power(Source),
    Phone,
    Printer {
        error: bool,
    },
    Updates(Updates),
    /// A removable drive can be stopped safely.
    Eject,
    /// The StickyKeys cell; `held` in wlr modifier bits (Shift 1, Ctrl 4, Alt 8, Super 64),
    /// `locked` while one of them stays down past the next key.
    StickyKeys {
        held: u32,
        locked: bool,
    },
    /// MouseKeys; `paused` while Num Lock is off and MouseKeys waits for it.
    MouseKeys {
        pick: MouseButton,
        held: bool,
        paused: bool,
    },
    /// SlowKeys or BounceKeys holds keys back: a key cap with a clock.
    KeyDelay,
    /// The displays cell, `warm` while night light is warming.
    Displays {
        warm: bool,
    },
    Bell {
        unseen: usize,
        dnd: bool,
    },
    /// A screen recording's stop button.
    Recording,
    /// The screen is being captured or shared.
    Sharing,
    Microphone,
    Camera,
    Location,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetIcon {
    Wired,
    WiredUnplugged,
    /// Signal bars, 0 to 4.
    Wireless(u8),
    WirelessOff,
    Connecting,
}

impl NetIcon {
    /// A wireless link at signal `strength` in percent: the list's bars less one.
    pub fn wireless(strength: u8) -> NetIcon {
        NetIcon::Wireless(signalbars::five(strength).saturating_sub(1))
    }
}

/// What powers the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Ac,
    Battery {
        percent: u8,
        charging: bool,
        low: bool,
        critical: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Volume {
    Muted,
    Low,
    Medium,
    High,
    NoDevice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Updates {
    Available,
    Urgent,
    Restart,
    LogOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

const VOLUMES: [(Volume, &str); 5] = [
    (Volume::Muted, "muted"),
    (Volume::Low, "low"),
    (Volume::Medium, "medium"),
    (Volume::High, "high"),
    (Volume::NoDevice, "none"),
];
const UPDATES: [(Updates, &str); 4] = [
    (Updates::Available, "available"),
    (Updates::Urgent, "urgent"),
    (Updates::Restart, "restart"),
    (Updates::LogOff, "log-off"),
];
const BUTTONS: [(MouseButton, &str); 3] = [
    (MouseButton::Left, "left"),
    (MouseButton::Middle, "middle"),
    (MouseButton::Right, "right"),
];

fn word<T: Copy + PartialEq>(table: &[(T, &'static str)], v: T) -> &'static str {
    table.iter().find(|(t, _)| *t == v).map_or("", |(_, w)| w)
}

fn value<T: Copy>(table: &[(T, &str)], w: &str) -> Option<T> {
    table.iter().find(|(_, n)| *n == w).map(|(t, _)| *t)
}

/// The longest id [`TrayArt::parse`] reads; a peer sends it.
const MAX_ID: usize = 64;

impl TrayArt {
    /// A name and its flags, `+` between them: `net-wireless-3+vpn`, `battery-40+charging`.
    pub fn id(&self) -> String {
        let flag = |on: bool, f: &str| if on { format!("+{f}") } else { String::new() };
        match *self {
            TrayArt::Net { icon, vpn, limited } => {
                let name = match icon {
                    NetIcon::Wired => "wired".to_string(),
                    NetIcon::WiredUnplugged => "unplugged".to_string(),
                    NetIcon::Wireless(n) => format!("wireless-{n}"),
                    NetIcon::WirelessOff => "wireless-off".to_string(),
                    NetIcon::Connecting => "connecting".to_string(),
                };
                format!("net-{name}{}{}", flag(vpn, "vpn"), flag(limited, "limited"))
            }
            TrayArt::Volume(v) => format!("volume-{}", word(&VOLUMES, v)),
            TrayArt::Bluetooth { on } => format!("bluetooth-{}", if on { "on" } else { "off" }),
            TrayArt::Power(Source::Ac) => "power-ac".into(),
            TrayArt::Power(Source::Battery {
                percent,
                charging,
                low,
                critical,
            }) => format!(
                "battery-{percent}{}{}{}",
                flag(charging, "charging"),
                flag(low, "low"),
                flag(critical, "critical")
            ),
            TrayArt::Phone => "phone".into(),
            TrayArt::Printer { error } => format!("printer{}", flag(error, "error")),
            TrayArt::Updates(u) => format!("updates-{}", word(&UPDATES, u)),
            TrayArt::Eject => "eject".into(),
            TrayArt::StickyKeys { held, locked } => {
                format!("sticky-keys-{held}{}", flag(locked, "locked"))
            }
            TrayArt::MouseKeys { pick, held, paused } => format!(
                "mouse-keys-{}{}{}",
                word(&BUTTONS, pick),
                flag(held, "held"),
                flag(paused, "paused")
            ),
            TrayArt::KeyDelay => "key-delay".into(),
            TrayArt::Displays { warm } => format!("displays{}", flag(warm, "warm")),
            TrayArt::Bell { unseen, dnd } => format!("bell-{unseen}{}", flag(dnd, "dnd")),
            TrayArt::Recording => "recording".into(),
            TrayArt::Sharing => "sharing".into(),
            TrayArt::Microphone => "microphone".into(),
            TrayArt::Camera => "camera".into(),
            TrayArt::Location => "location".into(),
        }
    }

    /// [`TrayArt::parse`] for an id a tray item sent: only a program's kinds, so no item shows
    /// as one of the compositor's own cells.
    pub fn from_item(id: &str) -> Option<TrayArt> {
        TrayArt::parse(id).filter(|art| match art {
            TrayArt::Net { .. }
            | TrayArt::Volume(_)
            | TrayArt::Bluetooth { .. }
            | TrayArt::Power(_)
            | TrayArt::Phone
            | TrayArt::Printer { .. }
            | TrayArt::Updates(_)
            | TrayArt::Eject => true,
            TrayArt::StickyKeys { .. }
            | TrayArt::MouseKeys { .. }
            | TrayArt::KeyDelay
            | TrayArt::Displays { .. }
            | TrayArt::Bell { .. }
            | TrayArt::Recording
            | TrayArt::Sharing
            | TrayArt::Microphone
            | TrayArt::Camera
            | TrayArt::Location => false,
        })
    }

    /// The art [`TrayArt::id`] wrote, or None for anything else, a flag the name doesn't take
    /// included.
    pub fn parse(id: &str) -> Option<TrayArt> {
        if id.len() > MAX_ID {
            return None;
        }
        let mut parts = id.split('+');
        let name = parts.next()?;
        let flags: Vec<&str> = parts.collect();
        // Each flag once, and only those `allowed`; the answer says which are set.
        let takes = |allowed: &[&str]| {
            let fits = (flags.iter().enumerate())
                .all(|(i, f)| allowed.contains(f) && !flags[..i].contains(f));
            fits.then_some(|f: &str| flags.contains(&f))
        };
        let number = |s: &str| s.parse::<u32>().ok();
        if let Some(rest) = name.strip_prefix("net-") {
            let icon = match rest {
                "wired" => NetIcon::Wired,
                "unplugged" => NetIcon::WiredUnplugged,
                "wireless-off" => NetIcon::WirelessOff,
                "connecting" => NetIcon::Connecting,
                _ => NetIcon::Wireless(
                    u8::try_from(number(rest.strip_prefix("wireless-")?)?)
                        .ok()
                        .filter(|&n| n <= 4)?,
                ),
            };
            let has = takes(&["vpn", "limited"])?;
            return Some(TrayArt::Net {
                icon,
                vpn: has("vpn"),
                limited: has("limited"),
            });
        }
        if let Some(rest) = name.strip_prefix("battery-") {
            let percent = u8::try_from(number(rest)?).ok().filter(|&p| p <= 100)?;
            let has = takes(&["charging", "low", "critical"])?;
            return Some(TrayArt::Power(Source::Battery {
                percent,
                charging: has("charging"),
                low: has("low"),
                critical: has("critical"),
            }));
        }
        if let Some(rest) = name.strip_prefix("mouse-keys-") {
            let pick = value(&BUTTONS, rest)?;
            let has = takes(&["held", "paused"])?;
            return Some(TrayArt::MouseKeys {
                pick,
                held: has("held"),
                paused: has("paused"),
            });
        }
        if let Some(rest) = name.strip_prefix("bell-") {
            let unseen = number(rest)? as usize;
            let has = takes(&["dnd"])?;
            return Some(TrayArt::Bell {
                unseen,
                dnd: has("dnd"),
            });
        }
        if let Some(rest) = name.strip_prefix("sticky-keys-") {
            let held = number(rest)?;
            let has = takes(&["locked"])?;
            return Some(TrayArt::StickyKeys {
                held,
                locked: has("locked"),
            });
        }
        let art = match name {
            "printer" => {
                let has = takes(&["error"])?;
                return Some(TrayArt::Printer {
                    error: has("error"),
                });
            }
            "displays" => {
                let has = takes(&["warm"])?;
                return Some(TrayArt::Displays { warm: has("warm") });
            }
            "bluetooth-on" => TrayArt::Bluetooth { on: true },
            "bluetooth-off" => TrayArt::Bluetooth { on: false },
            "power-ac" => TrayArt::Power(Source::Ac),
            "phone" => TrayArt::Phone,
            "eject" => TrayArt::Eject,
            "key-delay" => TrayArt::KeyDelay,
            "recording" => TrayArt::Recording,
            "sharing" => TrayArt::Sharing,
            "microphone" => TrayArt::Microphone,
            "camera" => TrayArt::Camera,
            "location" => TrayArt::Location,
            _ => {
                if let Some(v) = name.strip_prefix("volume-") {
                    TrayArt::Volume(value(&VOLUMES, v)?)
                } else {
                    TrayArt::Updates(value(&UPDATES, name.strip_prefix("updates-")?)?)
                }
            }
        };
        flags.is_empty().then_some(art)
    }
}

/// A system icon the taskbar can turn off (`[taskbar] icons_off`): the clock, the tray
/// item of a Reprise program, known by its art's kind, or a cell the compositor draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SystemIcon {
    Clock,
    Volume,
    Network,
    Power,
    /// The keyboard layout indicator.
    Layout,
    /// The notification bell.
    Notifications,
}

impl SystemIcon {
    pub const ALL: [SystemIcon; 6] = [
        SystemIcon::Clock,
        SystemIcon::Volume,
        SystemIcon::Network,
        SystemIcon::Power,
        SystemIcon::Layout,
        SystemIcon::Notifications,
    ];

    /// Its name in `icons_off`.
    pub fn name(self) -> &'static str {
        match self {
            SystemIcon::Clock => "clock",
            SystemIcon::Volume => "volume",
            SystemIcon::Network => "network",
            SystemIcon::Power => "power",
            SystemIcon::Layout => "layout",
            SystemIcon::Notifications => "notifications",
        }
    }

    pub fn from_name(name: &str) -> Option<SystemIcon> {
        SystemIcon::ALL.into_iter().find(|i| i.name() == name)
    }

    pub fn label(self) -> String {
        match self {
            SystemIcon::Clock => tr!("systemicon-clock"),
            SystemIcon::Volume => tr!("systemicon-volume"),
            SystemIcon::Network => tr!("systemicon-network"),
            SystemIcon::Power => tr!("systemicon-power"),
            SystemIcon::Layout => tr!("systemicon-layout"),
            SystemIcon::Notifications => tr!("systemicon-notifications"),
        }
    }

    /// The system icon a tray item or cell showing `art` is; None for the clock, the layout
    /// indicator and other items.
    pub fn of_art(art: TrayArt) -> Option<SystemIcon> {
        match art {
            TrayArt::Volume(_) => Some(SystemIcon::Volume),
            TrayArt::Net { .. } => Some(SystemIcon::Network),
            TrayArt::Power(_) => Some(SystemIcon::Power),
            TrayArt::Bell { .. } => Some(SystemIcon::Notifications),
            _ => None,
        }
    }

    /// A picture standing for it where its item is not registered: None for the clock and the
    /// layout indicator, which draw text.
    pub fn art(self) -> Option<TrayArt> {
        match self {
            SystemIcon::Clock | SystemIcon::Layout => None,
            SystemIcon::Notifications => Some(TrayArt::Bell {
                unseen: 0,
                dnd: false,
            }),
            SystemIcon::Volume => Some(TrayArt::Volume(Volume::High)),
            SystemIcon::Network => Some(TrayArt::Net {
                icon: NetIcon::Wired,
                vpn: false,
                limited: false,
            }),
            SystemIcon::Power => Some(TrayArt::Power(Source::Ac)),
        }
    }
}

/// Every kind of art in its states, for tests drawing or reading each.
#[cfg(test)]
pub(crate) fn every() -> Vec<TrayArt> {
    let mut all = Vec::new();
    let nets = [
        NetIcon::Wired,
        NetIcon::WiredUnplugged,
        NetIcon::Wireless(0),
        NetIcon::Wireless(4),
        NetIcon::WirelessOff,
        NetIcon::Connecting,
    ];
    for icon in nets {
        for (vpn, limited) in [(false, false), (true, false), (false, true), (true, true)] {
            all.push(TrayArt::Net { icon, vpn, limited });
        }
    }
    all.extend(VOLUMES.map(|(v, _)| TrayArt::Volume(v)));
    all.extend(UPDATES.map(|(u, _)| TrayArt::Updates(u)));
    for (pick, _) in BUTTONS {
        for (held, paused) in [(false, false), (true, false), (false, true)] {
            all.push(TrayArt::MouseKeys { pick, held, paused });
        }
    }
    for percent in [0, 7, 100] {
        for charging in [false, true] {
            all.push(TrayArt::Power(Source::Battery {
                percent,
                charging,
                low: percent == 7,
                critical: percent == 0,
            }));
        }
    }
    all.extend([
        TrayArt::Power(Source::Ac),
        TrayArt::Bluetooth { on: true },
        TrayArt::Bluetooth { on: false },
        TrayArt::Phone,
        TrayArt::Printer { error: false },
        TrayArt::Printer { error: true },
        TrayArt::Eject,
        TrayArt::StickyKeys {
            held: 0,
            locked: false,
        },
        TrayArt::StickyKeys {
            held: 1 | 4 | 8 | 64,
            locked: false,
        },
        TrayArt::StickyKeys {
            held: 1,
            locked: true,
        },
        TrayArt::KeyDelay,
        TrayArt::Displays { warm: false },
        TrayArt::Displays { warm: true },
        TrayArt::Bell {
            unseen: 0,
            dnd: false,
        },
        TrayArt::Bell {
            unseen: 12,
            dnd: true,
        },
        TrayArt::Recording,
        TrayArt::Sharing,
        TrayArt::Microphone,
        TrayArt::Camera,
        TrayArt::Location,
    ]);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wireless_link_shows_the_list_bars_less_one() {
        for (strength, bars) in [
            (0, 0),
            (20, 0),
            (21, 1),
            (40, 1),
            (41, 2),
            (80, 3),
            (81, 4),
            (100, 4),
        ] {
            assert_eq!(
                NetIcon::wireless(strength),
                NetIcon::Wireless(bars),
                "strength {strength} is {bars} bars"
            );
        }
    }

    #[test]
    fn each_system_icon_reads_back_and_its_art_is_its_own() {
        for i in SystemIcon::ALL {
            assert_eq!(SystemIcon::from_name(i.name()), Some(i));
            let art = i.art().map(SystemIcon::of_art);
            assert!(art.is_none_or(|a| a == Some(i)), "{i:?}");
        }
        assert_eq!(SystemIcon::from_name("volume-high"), None);
        assert_eq!(SystemIcon::of_art(TrayArt::Phone), None);
    }

    #[test]
    fn every_id_parses_back_to_its_art() {
        for art in every() {
            assert_eq!(TrayArt::parse(&art.id()), Some(art), "{}", art.id());
        }
    }

    #[test]
    fn ids_read_as_names_with_flags() {
        let net = TrayArt::Net {
            icon: NetIcon::Wireless(3),
            vpn: true,
            limited: false,
        };
        assert_eq!(net.id(), "net-wireless-3+vpn");
        let battery = TrayArt::Power(Source::Battery {
            percent: 40,
            charging: true,
            low: false,
            critical: false,
        });
        assert_eq!(battery.id(), "battery-40+charging");
    }

    #[test]
    fn an_item_may_not_name_a_compositor_cell() {
        for id in [
            "microphone",
            "camera",
            "sharing",
            "recording",
            "location",
            "bell-1",
            "sticky-keys-1",
            "mouse-keys-left",
            "displays+warm",
        ] {
            assert!(TrayArt::parse(id).is_some(), "{id} parses");
            assert_eq!(TrayArt::from_item(id), None, "{id} from an item");
        }
        let net = TrayArt::from_item("net-wireless-2+vpn");
        assert!(matches!(net, Some(TrayArt::Net { vpn: true, .. })));
    }

    #[test]
    fn anything_else_is_refused() {
        for id in [
            "",
            "net",
            "net-wireless-5",
            "net-wireless-+1",
            "net-wired+vpn+vpn",
            "net-wired+charging",
            "battery-101",
            "phone+error",
            "volume-loud",
            "updates-",
            "mouse-keys-left+dnd",
            "sticky-keys-1+vpn",
            "audio-volume-high",
            &"x".repeat(MAX_ID + 1),
        ] {
            assert_eq!(TrayArt::parse(id), None, "{id:?}");
        }
    }
}
