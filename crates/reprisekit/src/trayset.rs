//! An interface's own notification-area pictures: one [`Strip`] per base picture and badge, and
//! how a [`TrayArt`] lays them. A state is a base picture with badges over its bottom-right
//! corner; when a network shows both, the VPN lock moves to [`TraySet::lock_aside`] and the
//! do-not-disturb moon to [`TraySet::moon_up`] above an unseen count. A pixel-art set is never
//! filtered: a size between its strip's draws the largest strip size that fits, centred, and
//! past twice the largest, a whole enlargement of it.

use crate::art::icons::{STRIP_PX, Strip};
use crate::raster::Canvas;
use crate::trayart::{MouseButton, NetIcon, Source, TrayArt, Updates, Volume};

/// Each strip is named for the picture it holds; `tray_set!` loads them from one directory.
pub struct TraySet {
    pub net_wired: Strip,
    /// Signal bars, none to four lit.
    pub net_wireless: [Strip; 5],
    /// The speaker with no to three waves.
    pub volume: [Strip; 4],
    pub bluetooth_on: Strip,
    pub bluetooth_off: Strip,
    /// Empty to full in quarters.
    pub battery: [Strip; 5],
    pub battery_low: Strip,
    pub battery_critical: Strip,
    pub power_ac: Strip,
    pub phone: Strip,
    pub printer: Strip,
    pub update: Strip,
    pub restart: Strip,
    pub log_off: Strip,
    pub usb_stick: Strip,
    pub sticky: Strip,
    /// A held key's cap over [`TraySet::sticky`]: Shift, Ctrl, Alt, Super.
    pub sticky_held: [Strip; 4],
    pub mouse: Strip,
    /// A button over [`TraySet::mouse`], left, middle and right: picked, then held.
    pub mouse_picked: [Strip; 3],
    pub mouse_held: [Strip; 3],
    /// One key cap, under [`TraySet::badge_clock`] while SlowKeys or BounceKeys is on.
    pub key: Strip,
    pub sun: Strip,
    pub sun_warm: Strip,
    pub bell: Strip,
    pub recording: Strip,
    pub screen: Strip,
    pub microphone: Strip,
    pub camera: Strip,
    pub location: Strip,
    pub badge_error: Strip,
    pub badge_check: Strip,
    pub badge_urgent: Strip,
    pub badge_busy: Strip,
    pub badge_mute: Strip,
    pub badge_limited: Strip,
    pub badge_lock: Strip,
    pub badge_bolt: Strip,
    pub badge_moon: Strip,
    pub badge_rec: Strip,
    pub badge_clock: Strip,
    /// One to nine unseen.
    pub badge_count: [Strip; 9],
    pub badge_count_many: Strip,
    /// The VPN lock's offset in the 16-unit grid when the bottom right holds another badge.
    pub lock_aside: (i32, i32),
    /// The do-not-disturb moon's offset up the 16-unit grid above an unseen count.
    pub moon_up: i32,
    /// Every pixel opaque or clear, drawn on the pixel grid.
    pub pixel_art: bool,
}

/// A strip and its offset in the 16-unit grid the strips are drawn on.
pub(crate) type Layer = (&'static Strip, i32, i32);

/// A badge's offset above the bottom-right corner badge: the moon over a count in Glass and Blue,
/// and Blue's lock.
pub const UP: i32 = -7;

macro_rules! strip {
    ($dir:literal, $file:literal) => {
        crate::art::icons::Strip::new($file, include_bytes!(concat!($dir, $file)))
    };
}
pub(crate) use strip;

/// A [`TraySet`] from the strips in `$dir` (relative to the calling file), written by an
/// interface's `scripts/*-tray/build.py`.
macro_rules! tray_set {
    ($dir:literal, lock_aside: $aside:expr) => {
        crate::trayset::tray_set!($dir, lock_aside: $aside, moon_up: crate::trayset::UP, pixel_art: false)
    };
    ($dir:literal, lock_aside: $aside:expr, moon_up: $up:expr, pixel_art: $pixel:expr) => {
        crate::trayset::TraySet {
            net_wired: crate::trayset::strip!($dir, "net-wired.png"),
            net_wireless: [
                crate::trayset::strip!($dir, "net-wireless-0.png"),
                crate::trayset::strip!($dir, "net-wireless-1.png"),
                crate::trayset::strip!($dir, "net-wireless-2.png"),
                crate::trayset::strip!($dir, "net-wireless-3.png"),
                crate::trayset::strip!($dir, "net-wireless-4.png"),
            ],
            volume: [
                crate::trayset::strip!($dir, "volume-0.png"),
                crate::trayset::strip!($dir, "volume-1.png"),
                crate::trayset::strip!($dir, "volume-2.png"),
                crate::trayset::strip!($dir, "volume-3.png"),
            ],
            bluetooth_on: crate::trayset::strip!($dir, "bluetooth-on.png"),
            bluetooth_off: crate::trayset::strip!($dir, "bluetooth-off.png"),
            battery: [
                crate::trayset::strip!($dir, "battery-0.png"),
                crate::trayset::strip!($dir, "battery-1.png"),
                crate::trayset::strip!($dir, "battery-2.png"),
                crate::trayset::strip!($dir, "battery-3.png"),
                crate::trayset::strip!($dir, "battery-4.png"),
            ],
            battery_low: crate::trayset::strip!($dir, "battery-low.png"),
            battery_critical: crate::trayset::strip!($dir, "battery-critical.png"),
            power_ac: crate::trayset::strip!($dir, "power-ac.png"),
            phone: crate::trayset::strip!($dir, "phone.png"),
            printer: crate::trayset::strip!($dir, "printer.png"),
            update: crate::trayset::strip!($dir, "update.png"),
            restart: crate::trayset::strip!($dir, "restart.png"),
            log_off: crate::trayset::strip!($dir, "log-off.png"),
            usb_stick: crate::trayset::strip!($dir, "usb-stick.png"),
            sticky: crate::trayset::strip!($dir, "sticky.png"),
            sticky_held: [
                crate::trayset::strip!($dir, "sticky-shift.png"),
                crate::trayset::strip!($dir, "sticky-ctrl.png"),
                crate::trayset::strip!($dir, "sticky-alt.png"),
                crate::trayset::strip!($dir, "sticky-super.png"),
            ],
            mouse: crate::trayset::strip!($dir, "mouse.png"),
            mouse_picked: [
                crate::trayset::strip!($dir, "mouse-left-picked.png"),
                crate::trayset::strip!($dir, "mouse-middle-picked.png"),
                crate::trayset::strip!($dir, "mouse-right-picked.png"),
            ],
            mouse_held: [
                crate::trayset::strip!($dir, "mouse-left-held.png"),
                crate::trayset::strip!($dir, "mouse-middle-held.png"),
                crate::trayset::strip!($dir, "mouse-right-held.png"),
            ],
            key: crate::trayset::strip!($dir, "key.png"),
            sun: crate::trayset::strip!($dir, "sun.png"),
            sun_warm: crate::trayset::strip!($dir, "sun-warm.png"),
            bell: crate::trayset::strip!($dir, "bell.png"),
            recording: crate::trayset::strip!($dir, "recording.png"),
            screen: crate::trayset::strip!($dir, "screen.png"),
            microphone: crate::trayset::strip!($dir, "microphone.png"),
            camera: crate::trayset::strip!($dir, "camera.png"),
            location: crate::trayset::strip!($dir, "location.png"),
            badge_error: crate::trayset::strip!($dir, "badge-error.png"),
            badge_check: crate::trayset::strip!($dir, "badge-check.png"),
            badge_urgent: crate::trayset::strip!($dir, "badge-urgent.png"),
            badge_busy: crate::trayset::strip!($dir, "badge-busy.png"),
            badge_mute: crate::trayset::strip!($dir, "badge-mute.png"),
            badge_limited: crate::trayset::strip!($dir, "badge-limited.png"),
            badge_lock: crate::trayset::strip!($dir, "badge-lock.png"),
            badge_bolt: crate::trayset::strip!($dir, "badge-bolt.png"),
            badge_moon: crate::trayset::strip!($dir, "badge-moon.png"),
            badge_rec: crate::trayset::strip!($dir, "badge-rec.png"),
            badge_clock: crate::trayset::strip!($dir, "badge-clock.png"),
            badge_count: [
                crate::trayset::strip!($dir, "badge-count-1.png"),
                crate::trayset::strip!($dir, "badge-count-2.png"),
                crate::trayset::strip!($dir, "badge-count-3.png"),
                crate::trayset::strip!($dir, "badge-count-4.png"),
                crate::trayset::strip!($dir, "badge-count-5.png"),
                crate::trayset::strip!($dir, "badge-count-6.png"),
                crate::trayset::strip!($dir, "badge-count-7.png"),
                crate::trayset::strip!($dir, "badge-count-8.png"),
                crate::trayset::strip!($dir, "badge-count-9.png"),
            ],
            badge_count_many: crate::trayset::strip!($dir, "badge-count-many.png"),
            lock_aside: $aside,
            moon_up: $up,
            pixel_art: $pixel,
        }
    };
}
pub(crate) use tray_set;

impl TraySet {
    /// `art` in a `px` square.
    pub fn draw(&'static self, art: TrayArt, px: i32) -> Canvas {
        let px = px.max(1);
        let (side, k) = if self.pixel_art {
            whole_fit(px)
        } else {
            (px, 1)
        };
        let cell = side * k;
        let o = (px - cell) / 2;
        let mut c = Canvas::new(px as u32, px as u32);
        for (strip, dx, dy) in self.layers(art) {
            let at = |d: i32| o + (d * cell + d.signum() * 8) / 16;
            let mut part = strip.at(side);
            if k > 1 {
                part = part.resample_box(cell as u32, cell as u32);
            }
            c.blit_over(at(dx), at(dy), &part);
        }
        c
    }

    pub(crate) fn layers(&'static self, art: TrayArt) -> Vec<Layer> {
        let on = |s: &'static Strip| (s, 0, 0);
        match art {
            TrayArt::Net { icon, vpn, limited } => {
                let (base, corner) = match icon {
                    NetIcon::Wired => (&self.net_wired, None),
                    NetIcon::WiredUnplugged => (&self.net_wired, Some(&self.badge_error)),
                    NetIcon::Connecting => (&self.net_wired, Some(&self.badge_busy)),
                    NetIcon::Wireless(n) => (&self.net_wireless[usize::from(n.min(4))], None),
                    NetIcon::WirelessOff => (&self.net_wireless[0], Some(&self.badge_error)),
                };
                let corner = corner.or(limited.then_some(&self.badge_limited));
                let mut out = vec![on(base)];
                if vpn {
                    let (dx, dy) = corner.map_or((0, 0), |_| self.lock_aside);
                    out.push((&self.badge_lock, dx, dy));
                }
                out.extend(corner.map(on));
                out
            }
            TrayArt::Volume(v) => match v {
                Volume::Muted => vec![on(&self.volume[0]), on(&self.badge_mute)],
                Volume::Low => vec![on(&self.volume[1])],
                Volume::Medium => vec![on(&self.volume[2])],
                Volume::High => vec![on(&self.volume[3])],
                Volume::NoDevice => vec![on(&self.volume[0]), on(&self.badge_error)],
            },
            TrayArt::Bluetooth { on: true } => vec![on(&self.bluetooth_on)],
            TrayArt::Bluetooth { on: false } => vec![on(&self.bluetooth_off)],
            TrayArt::Power(Source::Ac) => vec![on(&self.power_ac)],
            TrayArt::Power(Source::Battery {
                percent,
                charging,
                low,
                critical,
            }) => {
                let body = if critical {
                    &self.battery_critical
                } else if low {
                    &self.battery_low
                } else {
                    &self.battery[usize::from(percent.min(100).div_ceil(25))]
                };
                let mut out = vec![on(body)];
                if charging {
                    out.push(on(&self.badge_bolt));
                }
                out
            }
            TrayArt::Phone => vec![on(&self.phone)],
            TrayArt::Printer { error } => {
                let mut out = vec![on(&self.printer)];
                if error {
                    out.push(on(&self.badge_error));
                }
                out
            }
            TrayArt::Updates(u) => match u {
                Updates::Available => vec![on(&self.update)],
                Updates::Urgent => vec![on(&self.update), on(&self.badge_urgent)],
                Updates::Restart => vec![on(&self.restart)],
                Updates::LogOff => vec![on(&self.log_off)],
            },
            TrayArt::Eject => vec![on(&self.usb_stick), on(&self.badge_check)],
            TrayArt::StickyKeys { held, locked } => {
                const BITS: [u32; 4] = [1, 1 << 2, 1 << 3, 1 << 6];
                let mut out = vec![on(&self.sticky)];
                out.extend(
                    (BITS.iter().zip(&self.sticky_held))
                        .filter(|(bit, _)| held & **bit != 0)
                        .map(|(_, s)| on(s)),
                );
                if locked {
                    out.push(on(&self.badge_lock));
                }
                out
            }
            TrayArt::MouseKeys { pick, held, paused } => {
                let i = match pick {
                    MouseButton::Left => 0,
                    MouseButton::Middle => 1,
                    MouseButton::Right => 2,
                };
                let button = if held {
                    &self.mouse_held[i]
                } else {
                    &self.mouse_picked[i]
                };
                let mut out = vec![on(&self.mouse), on(button)];
                if paused {
                    out.push(on(&self.badge_mute));
                }
                out
            }
            TrayArt::KeyDelay => vec![on(&self.key), on(&self.badge_clock)],
            TrayArt::Displays { warm: false } => vec![on(&self.sun)],
            TrayArt::Displays { warm: true } => vec![on(&self.sun_warm)],
            TrayArt::Bell { unseen, dnd } => {
                let count = match unseen {
                    0 => None,
                    n if n <= self.badge_count.len() => Some(&self.badge_count[n - 1]),
                    _ => Some(&self.badge_count_many),
                };
                let mut out = vec![on(&self.bell)];
                if dnd {
                    let dy = if count.is_some() { self.moon_up } else { 0 };
                    out.push((&self.badge_moon, 0, dy));
                }
                out.extend(count.map(on));
                out
            }
            TrayArt::Recording => vec![on(&self.recording)],
            TrayArt::Sharing => vec![on(&self.screen), on(&self.badge_rec)],
            TrayArt::Microphone => vec![on(&self.microphone)],
            TrayArt::Camera => vec![on(&self.camera)],
            TrayArt::Location => vec![on(&self.location)],
        }
    }

    /// Drops the strips' decoded pictures; the next draw decodes the ones it needs.
    pub(crate) fn forget(&'static self) {
        for s in self.strips() {
            s.forget();
        }
    }

    /// Every strip in the set.
    fn strips(&'static self) -> Vec<&'static Strip> {
        let mut all = vec![
            &self.net_wired,
            &self.bluetooth_on,
            &self.bluetooth_off,
            &self.battery_low,
            &self.battery_critical,
            &self.power_ac,
            &self.phone,
            &self.printer,
            &self.update,
            &self.restart,
            &self.log_off,
            &self.usb_stick,
            &self.sticky,
            &self.mouse,
            &self.key,
            &self.sun,
            &self.sun_warm,
            &self.bell,
            &self.recording,
            &self.screen,
            &self.microphone,
            &self.camera,
            &self.location,
            &self.badge_error,
            &self.badge_check,
            &self.badge_urgent,
            &self.badge_busy,
            &self.badge_mute,
            &self.badge_limited,
            &self.badge_lock,
            &self.badge_bolt,
            &self.badge_moon,
            &self.badge_rec,
            &self.badge_clock,
            &self.badge_count_many,
        ];
        all.extend(&self.net_wireless);
        all.extend(&self.volume);
        all.extend(&self.battery);
        all.extend(&self.sticky_held);
        all.extend(&self.mouse_picked);
        all.extend(&self.mouse_held);
        all.extend(&self.badge_count);
        all
    }
}

/// The largest strip size that fits in `px` and the whole enlargement of it that still fits; `px`
/// itself below the smallest strip.
fn whole_fit(px: i32) -> (i32, i32) {
    (STRIP_PX.iter().rev().map(|&s| s as i32))
        .find(|&s| s <= px)
        .map_or((px, 1), |s| (s, px / s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sets() -> [(&'static str, &'static TraySet); 3] {
        [
            ("classic", &crate::classic::trayart::SET),
            ("glass", &crate::glass::trayart::SET),
            ("blue", &crate::blue::trayart::SET),
        ]
    }

    fn hard(c: &Canvas) -> bool {
        c.pixels.iter().all(|p| matches!(p >> 24, 0 | 255))
    }

    #[test]
    fn a_forgotten_set_holds_no_decoded_picture_and_draws_the_same_again() {
        static OWN: TraySet = tray_set!("art/icons/glass/", lock_aside: (-6, 0));
        let decoded = || {
            let sizes = OWN.strips().into_iter().map(|s| s.decoded_sizes());
            sizes.filter(|s| !s.is_empty()).collect::<Vec<_>>()
        };
        let bell = TrayArt::Bell {
            unseen: 3,
            dnd: true,
        };
        let first = OWN.draw(bell, 16);
        let drawn = "the bell, the moon and the count, at the size drawn alone";
        assert_eq!(decoded(), [[16], [16], [16]], "{drawn}");
        OWN.forget();
        assert!(decoded().is_empty());
        assert_eq!(OWN.draw(bell, 16), first);
    }

    #[test]
    fn every_strip_holds_each_size() {
        for (name, set) in sets() {
            let strips = set.strips();
            assert_eq!(strips.len(), 68, "{name}");
            for s in strips {
                for px in STRIP_PX {
                    let c = s.at(px as i32);
                    assert_eq!((c.width, c.height), (px, px), "{name} {s:?}");
                    assert!(
                        c.pixels.iter().any(|p| p >> 24 != 0),
                        "{name} {s:?} at {px} is blank"
                    );
                    if set.pixel_art {
                        assert!(hard(&c), "{name} {s:?} at {px}: opaque or clear");
                    }
                }
            }
        }
    }

    #[test]
    fn a_size_between_strips_shrinks_the_next_larger() {
        for (name, set) in sets().into_iter().filter(|(_, s)| !s.pixel_art) {
            let c = set.draw(TrayArt::Phone, 18);
            assert_eq!((c.width, c.height), (18, 18), "{name}");
            assert_eq!(c, set.phone.at(20).resample_box(18, 18), "{name}");
        }
    }

    #[test]
    fn a_pixel_art_size_between_strips_is_a_whole_drawn_size_centred() {
        let classic = &crate::classic::trayart::SET;
        assert!(classic.pixel_art);
        for (px, side, k) in [
            (17, 16, 1),
            (18, 16, 1),
            (22, 20, 1),
            (28, 24, 1),
            (50, 48, 1),
        ] {
            assert_eq!(whole_fit(px), (side, k), "{px}");
        }
        assert_eq!(whole_fit(100), (96, 1));
        assert_eq!(
            whole_fit(300),
            (128, 2),
            "past the strip, a whole enlargement"
        );
        for art in crate::trayart::every() {
            for px in [17, 18, 22, 28, 50] {
                let c = classic.draw(art, px);
                assert_eq!((c.width, c.height), (px as u32, px as u32), "{art:?}");
                assert!(hard(&c), "{art:?} at {px}: opaque or clear");
                let cell = whole_fit(px).0;
                let mut centred = Canvas::new(px as u32, px as u32);
                let o = (px - cell) / 2;
                centred.blit_over(o, o, &classic.draw(art, cell));
                assert_eq!(
                    c, centred,
                    "{art:?} at {px}: the {cell} px picture, centred"
                );
            }
        }
    }

    #[test]
    fn edges_follow_the_set_and_corners_are_clear() {
        for (name, set) in sets() {
            for px in [16, 32] {
                let c = set.draw(TrayArt::Microphone, px);
                let px = px as usize;
                for i in [0, px - 1, px * (px - 1), px * px - 1] {
                    assert_eq!(c.pixels[i] >> 24, 0, "{name} corner {i} at {px}");
                }
                if set.pixel_art {
                    assert!(hard(&c), "{name}: opaque or clear at {px}");
                } else {
                    assert!(!hard(&c), "{name}: anti-aliased curves at {px}");
                }
            }
        }
    }

    #[test]
    fn a_second_badge_moves_out_of_the_bottom_right() {
        for (name, set) in sets() {
            assert_ne!(set.lock_aside, (0, 0), "{name}: the lock leaves the corner");
            let lock = &set.badge_lock;
            let both = set.layers(TrayArt::Net {
                icon: NetIcon::Wired,
                vpn: true,
                limited: true,
            });
            assert!(
                both.contains(&(lock, set.lock_aside.0, set.lock_aside.1)),
                "{name}"
            );
            assert!(both.contains(&(&set.badge_limited, 0, 0)), "{name}");
            let lone = set.layers(TrayArt::Net {
                icon: NetIcon::Wired,
                vpn: true,
                limited: false,
            });
            assert!(lone.contains(&(lock, 0, 0)), "{name}");
            let bell = |unseen, dnd| set.layers(TrayArt::Bell { unseen, dnd });
            let (moon, three) = (&set.badge_moon, &set.badge_count[2]);
            let both = bell(3, true);
            assert!(both.contains(&(moon, 0, set.moon_up)), "{name}");
            assert!(both.contains(&(three, 0, 0)), "{name}");
            assert!(bell(0, true).contains(&(moon, 0, 0)), "{name}: dnd alone");
            assert!(set.moon_up < 0, "{name}: the moon moves up");
        }
    }

    #[test]
    fn states_draw_apart() {
        let pairs = [
            (
                TrayArt::Bluetooth { on: true },
                TrayArt::Bluetooth { on: false },
            ),
            (
                TrayArt::Volume(Volume::Low),
                TrayArt::Volume(Volume::Medium),
            ),
            (
                TrayArt::Volume(Volume::Medium),
                TrayArt::Volume(Volume::High),
            ),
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
                TrayArt::StickyKeys {
                    held: 0,
                    locked: false,
                },
                TrayArt::StickyKeys {
                    held: 1,
                    locked: false,
                },
            ),
            (
                TrayArt::StickyKeys {
                    held: 1,
                    locked: false,
                },
                TrayArt::StickyKeys {
                    held: 1,
                    locked: true,
                },
            ),
            (
                TrayArt::Displays { warm: false },
                TrayArt::Displays { warm: true },
            ),
            (
                TrayArt::MouseKeys {
                    pick: MouseButton::Left,
                    held: false,
                    paused: false,
                },
                TrayArt::MouseKeys {
                    pick: MouseButton::Left,
                    held: true,
                    paused: false,
                },
            ),
            (
                TrayArt::MouseKeys {
                    pick: MouseButton::Left,
                    held: false,
                    paused: false,
                },
                TrayArt::MouseKeys {
                    pick: MouseButton::Left,
                    held: false,
                    paused: true,
                },
            ),
        ];
        for (name, set) in sets() {
            for (a, b) in pairs {
                assert_ne!(set.draw(a, 16), set.draw(b, 16), "{name}: {a:?} and {b:?}");
            }
        }
    }
}
