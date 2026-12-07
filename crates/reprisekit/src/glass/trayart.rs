//! Glass's notification-area pictures: a near-white body with a crisp dark outline, lit from the
//! top. Each is a base picture with badges laid over its corners, all drawn by
//! `scripts/glass-tray/build.py` into the strips under `art/icons/glass/`.

use crate::art::icons::Strip;
use crate::art::neticon::NetIcon;
use crate::art::powericon::Source;
use crate::raster::Canvas;
use crate::trayart::{MouseButton, TrayArt, Updates, Volume};

macro_rules! strips {
    ($($id:ident = $file:literal;)*) => {
        $(static $id: Strip = Strip::new($file, include_bytes!(concat!("../art/icons/glass/", $file)));)*
        #[cfg(test)]
        static ALL: &[&Strip] = &[$(&$id),*];
    };
}

strips! {
    NET_WIRED = "net-wired.png";
    NET_WIRELESS_0 = "net-wireless-0.png";
    NET_WIRELESS_1 = "net-wireless-1.png";
    NET_WIRELESS_2 = "net-wireless-2.png";
    NET_WIRELESS_3 = "net-wireless-3.png";
    NET_WIRELESS_4 = "net-wireless-4.png";
    VOLUME_0 = "volume-0.png";
    VOLUME_1 = "volume-1.png";
    VOLUME_2 = "volume-2.png";
    VOLUME_3 = "volume-3.png";
    BLUETOOTH_ON = "bluetooth-on.png";
    BLUETOOTH_OFF = "bluetooth-off.png";
    BATTERY_0 = "battery-0.png";
    BATTERY_1 = "battery-1.png";
    BATTERY_2 = "battery-2.png";
    BATTERY_3 = "battery-3.png";
    BATTERY_4 = "battery-4.png";
    BATTERY_LOW = "battery-low.png";
    BATTERY_CRITICAL = "battery-critical.png";
    POWER_AC = "power-ac.png";
    PHONE = "phone.png";
    PRINTER = "printer.png";
    UPDATE = "update.png";
    RESTART = "restart.png";
    LOG_OFF = "log-off.png";
    USB_STICK = "usb-stick.png";
    STICKY = "sticky.png";
    STICKY_SHIFT = "sticky-shift.png";
    STICKY_CTRL = "sticky-ctrl.png";
    STICKY_ALT = "sticky-alt.png";
    STICKY_SUPER = "sticky-super.png";
    MOUSE = "mouse.png";
    MOUSE_LEFT_PICKED = "mouse-left-picked.png";
    MOUSE_LEFT_HELD = "mouse-left-held.png";
    MOUSE_MIDDLE_PICKED = "mouse-middle-picked.png";
    MOUSE_MIDDLE_HELD = "mouse-middle-held.png";
    MOUSE_RIGHT_PICKED = "mouse-right-picked.png";
    MOUSE_RIGHT_HELD = "mouse-right-held.png";
    SUN = "sun.png";
    SUN_WARM = "sun-warm.png";
    BELL = "bell.png";
    RECORDING = "recording.png";
    SCREEN = "screen.png";
    MICROPHONE = "microphone.png";
    CAMERA = "camera.png";
    LOCATION = "location.png";
    BADGE_ERROR = "badge-error.png";
    BADGE_CHECK = "badge-check.png";
    BADGE_URGENT = "badge-urgent.png";
    BADGE_BUSY = "badge-busy.png";
    BADGE_MUTE = "badge-mute.png";
    BADGE_LIMITED = "badge-limited.png";
    BADGE_LOCK = "badge-lock.png";
    BADGE_BOLT = "badge-bolt.png";
    BADGE_MOON = "badge-moon.png";
    BADGE_REC = "badge-rec.png";
    BADGE_COUNT_1 = "badge-count-1.png";
    BADGE_COUNT_2 = "badge-count-2.png";
    BADGE_COUNT_3 = "badge-count-3.png";
    BADGE_COUNT_4 = "badge-count-4.png";
    BADGE_COUNT_5 = "badge-count-5.png";
    BADGE_COUNT_6 = "badge-count-6.png";
    BADGE_COUNT_7 = "badge-count-7.png";
    BADGE_COUNT_8 = "badge-count-8.png";
    BADGE_COUNT_9 = "badge-count-9.png";
    BADGE_COUNT_MANY = "badge-count-many.png";
}

const WIRELESS: [&Strip; 5] = [
    &NET_WIRELESS_0,
    &NET_WIRELESS_1,
    &NET_WIRELESS_2,
    &NET_WIRELESS_3,
    &NET_WIRELESS_4,
];
const BATTERY: [&Strip; 5] = [&BATTERY_0, &BATTERY_1, &BATTERY_2, &BATTERY_3, &BATTERY_4];
const COUNTS: [&Strip; 9] = [
    &BADGE_COUNT_1,
    &BADGE_COUNT_2,
    &BADGE_COUNT_3,
    &BADGE_COUNT_4,
    &BADGE_COUNT_5,
    &BADGE_COUNT_6,
    &BADGE_COUNT_7,
    &BADGE_COUNT_8,
    &BADGE_COUNT_9,
];

/// A layer and its offset in the 16-unit grid the strips are drawn on.
type Layer = (&'static Strip, i32, i32);

/// Where a second badge goes when the bottom right is taken: the bottom left, or the top right.
const LEFT: i32 = -6;
const UP: i32 = -7;

/// `art` in a `px` square.
pub fn draw(art: TrayArt, px: i32) -> Canvas {
    let px = px.max(1);
    let mut c = Canvas::new(px as u32, px as u32);
    for (strip, dx, dy) in layers(art) {
        let at = |d: i32| (d * px + d.signum() * 8) / 16;
        c.blit_over(at(dx), at(dy), &strip.at(px));
    }
    c
}

fn layers(art: TrayArt) -> Vec<Layer> {
    let on = |s: &'static Strip| (s, 0, 0);
    match art {
        TrayArt::Net { icon, vpn, limited } => {
            let (base, corner) = match icon {
                NetIcon::Wired => (&NET_WIRED, None),
                NetIcon::WiredUnplugged => (&NET_WIRED, Some(&BADGE_ERROR)),
                NetIcon::Connecting => (&NET_WIRED, Some(&BADGE_BUSY)),
                NetIcon::Wireless(n) => (WIRELESS[usize::from(n.min(4))], None),
                NetIcon::WirelessOff => (WIRELESS[0], Some(&BADGE_ERROR)),
            };
            let corner = corner.or(limited.then_some(&BADGE_LIMITED));
            let mut out = vec![on(base)];
            if vpn {
                out.push((&BADGE_LOCK, if corner.is_some() { LEFT } else { 0 }, 0));
            }
            out.extend(corner.map(on));
            out
        }
        TrayArt::Volume(v) => match v {
            Volume::Muted => vec![on(&VOLUME_0), on(&BADGE_MUTE)],
            Volume::Low => vec![on(&VOLUME_1)],
            Volume::Medium => vec![on(&VOLUME_2)],
            Volume::High => vec![on(&VOLUME_3)],
            Volume::NoDevice => vec![on(&VOLUME_0), on(&BADGE_ERROR)],
        },
        TrayArt::Bluetooth { on: true } => vec![on(&BLUETOOTH_ON)],
        TrayArt::Bluetooth { on: false } => vec![on(&BLUETOOTH_OFF)],
        TrayArt::Power(Source::Ac) => vec![on(&POWER_AC)],
        TrayArt::Power(Source::Battery {
            percent,
            charging,
            low,
            critical,
        }) => {
            let body = if critical {
                &BATTERY_CRITICAL
            } else if low {
                &BATTERY_LOW
            } else {
                BATTERY[usize::from(percent.min(100).div_ceil(25))]
            };
            let mut out = vec![on(body)];
            if charging {
                out.push(on(&BADGE_BOLT));
            }
            out
        }
        TrayArt::Phone => vec![on(&PHONE)],
        TrayArt::Printer { error } => {
            let mut out = vec![on(&PRINTER)];
            if error {
                out.push(on(&BADGE_ERROR));
            }
            out
        }
        TrayArt::Updates(u) => match u {
            Updates::Available => vec![on(&UPDATE)],
            Updates::Urgent => vec![on(&UPDATE), on(&BADGE_URGENT)],
            Updates::Restart => vec![on(&RESTART)],
            Updates::LogOff => vec![on(&LOG_OFF)],
        },
        TrayArt::Eject => vec![on(&USB_STICK), on(&BADGE_CHECK)],
        TrayArt::StickyKeys { held } => {
            const KEYS: [(u32, &Strip); 4] = [
                (1, &STICKY_SHIFT),
                (1 << 2, &STICKY_CTRL),
                (1 << 3, &STICKY_ALT),
                (1 << 6, &STICKY_SUPER),
            ];
            let mut out = vec![on(&STICKY)];
            out.extend(
                KEYS.iter()
                    .filter(|(bit, _)| held & bit != 0)
                    .map(|&(_, s)| on(s)),
            );
            out
        }
        TrayArt::MouseKeys { pick, held } => {
            let button = match (pick, held) {
                (MouseButton::Left, false) => &MOUSE_LEFT_PICKED,
                (MouseButton::Left, true) => &MOUSE_LEFT_HELD,
                (MouseButton::Middle, false) => &MOUSE_MIDDLE_PICKED,
                (MouseButton::Middle, true) => &MOUSE_MIDDLE_HELD,
                (MouseButton::Right, false) => &MOUSE_RIGHT_PICKED,
                (MouseButton::Right, true) => &MOUSE_RIGHT_HELD,
            };
            vec![on(&MOUSE), on(button)]
        }
        TrayArt::Displays { warm: false } => vec![on(&SUN)],
        TrayArt::Displays { warm: true } => vec![on(&SUN_WARM)],
        TrayArt::Bell { unseen, dnd } => {
            let count = match unseen {
                0 => None,
                n if n <= COUNTS.len() => Some(COUNTS[n - 1]),
                _ => Some(&BADGE_COUNT_MANY),
            };
            let mut out = vec![on(&BELL)];
            if dnd {
                out.push((&BADGE_MOON, 0, if count.is_some() { UP } else { 0 }));
            }
            out.extend(count.map(on));
            out
        }
        TrayArt::Recording => vec![on(&RECORDING)],
        TrayArt::Sharing => vec![on(&SCREEN), on(&BADGE_REC)],
        TrayArt::Microphone => vec![on(&MICROPHONE)],
        TrayArt::Camera => vec![on(&CAMERA)],
        TrayArt::Location => vec![on(&LOCATION)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::icons::STRIP_PX;

    #[test]
    fn every_state_at_scale_1_and_2() {
        let mut got = Vec::new();
        for art in crate::trayart::every() {
            for px in [16, 20, 24, 32] {
                got.push((
                    format!("{} {px}", art.id()),
                    crate::pins::fnv(&draw(art, px)),
                ));
            }
        }
        crate::pins::check("glass/trayart", &got);
    }

    #[test]
    fn every_strip_holds_each_size() {
        for s in ALL {
            for px in STRIP_PX {
                let c = s.at(px as i32);
                assert_eq!((c.width, c.height), (px, px), "{s:?}");
                assert!(
                    c.pixels.iter().any(|p| p >> 24 != 0),
                    "{s:?} at {px} is blank"
                );
            }
        }
    }

    #[test]
    fn a_size_between_strips_shrinks_the_next_larger() {
        let c = draw(TrayArt::Phone, 18);
        assert_eq!((c.width, c.height), (18, 18));
        assert_eq!(c, PHONE.at(20).resample_box(18, 18));
    }

    #[test]
    fn edges_are_soft_and_corners_clear() {
        for px in [16, 32] {
            let c = draw(TrayArt::Microphone, px);
            let px = px as usize;
            for i in [0, px - 1, px * (px - 1), px * px - 1] {
                assert_eq!(c.pixels[i] >> 24, 0, "corner {i} at {px}");
            }
            let partial = c.pixels.iter().filter(|p| !matches!(*p >> 24, 0 | 255));
            assert!(partial.count() > 0, "anti-aliased curves at {px}");
        }
    }

    #[test]
    fn a_second_badge_moves_out_of_the_bottom_right() {
        let both = layers(TrayArt::Net {
            icon: NetIcon::Wired,
            vpn: true,
            limited: true,
        });
        assert!(both.contains(&(&BADGE_LOCK, LEFT, 0)));
        assert!(both.contains(&(&BADGE_LIMITED, 0, 0)));
        let lone = layers(TrayArt::Net {
            icon: NetIcon::Wired,
            vpn: true,
            limited: false,
        });
        assert!(lone.contains(&(&BADGE_LOCK, 0, 0)));
    }

    #[test]
    fn states_draw_apart() {
        let pairs = [
            (
                TrayArt::Bluetooth { on: true },
                TrayArt::Bluetooth { on: false },
            ),
            (TrayArt::Volume(Volume::Low), TrayArt::Volume(Volume::High)),
            (
                TrayArt::Bell {
                    unseen: 3,
                    dnd: false,
                },
                TrayArt::Bell {
                    unseen: 3,
                    dnd: true,
                },
            ),
            (
                TrayArt::StickyKeys { held: 0 },
                TrayArt::StickyKeys { held: 1 },
            ),
            (
                TrayArt::Displays { warm: false },
                TrayArt::Displays { warm: true },
            ),
        ];
        for (a, b) in pairs {
            assert_ne!(draw(a, 16), draw(b, 16), "{a:?} and {b:?}");
        }
    }
}
