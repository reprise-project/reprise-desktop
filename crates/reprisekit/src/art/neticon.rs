//! The notification area's network icons, 16x16, 32x32 and 64x64, from the PNGs in [`icons`]: wired,
//! unplugged, wireless with signal bars, and a VPN padlock over any of them.

use crate::art::icons::{self, Icon};
use crate::art::signalbars;
use crate::raster::{Canvas, Rect};
use crate::theme::Color;

pub const SIZE: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetIcon {
    Wired,
    WiredUnplugged,
    Wireless(u8),
    WirelessOff,
    Connecting,
}

const SCREEN: Color = Color::rgb(20, 140, 140);
const GLINT: Color = Color::rgb(170, 230, 220);
const POWER: Color = Color::rgb(40, 200, 80);
const SCREEN_OFF: Color = Color::rgb(160, 160, 160);
const POWER_OFF: Color = Color::rgb(110, 110, 110);
const CROSS: Color = Color::rgb(0xff, 0, 0);
const BAR_ON: Color = Color::rgb(0, 128, 0);

/// Where the badges sit on the 16 px icon; the 32 and 64 px ones scale them.
const LOCK_AT: i32 = 9;
const LOCK_X: i32 = 10;
const LIMITED_AT: i32 = 9;

/// Each bar's column and top row on the 16 px icon, down to `BAR_BOTTOM`.
const BARS: [(i32, i32); 4] = [(9, 10), (11, 8), (13, 6), (15, 4)];
const BAR_BOTTOM: i32 = 11;

pub fn bars(strength: u8) -> u8 {
    signalbars::five(strength).saturating_sub(1)
}

/// The art for the 16 px icon, the 32 px one when `k` is 2, or the 64 px one when it is 4.
struct Art {
    k: i32,
    monitor: &'static Icon,
    plug: &'static Icon,
    lock: &'static Icon,
    limited: &'static Icon,
}

impl Art {
    fn at(px: u32) -> Art {
        match px {
            64.. => Art {
                k: 4,
                monitor: &icons::NET_MONITOR_64,
                plug: &icons::NET_PLUG_64,
                lock: &icons::NET_LOCK_64,
                limited: &icons::NET_LIMITED_64,
            },
            32.. => Art {
                k: 2,
                monitor: &icons::NET_MONITOR_32,
                plug: &icons::NET_PLUG_32,
                lock: &icons::NET_LOCK_32,
                limited: &icons::NET_LIMITED_32,
            },
            _ => Art {
                k: 1,
                monitor: &icons::NET_MONITOR,
                plug: &icons::NET_PLUG,
                lock: &icons::NET_LOCK,
                limited: &icons::NET_LIMITED,
            },
        }
    }
}

fn draw_monitor(c: &mut Canvas, art: &Art, lit: bool) {
    art.monitor.paint_inked(c, 0, 0, 1, |ink| {
        Some(match ink {
            _ if lit => ink,
            SCREEN | GLINT => SCREEN_OFF,
            POWER => POWER_OFF,
            ink => ink,
        })
    });
}

/// The red X over the monitor's screen, `k` px thick: one on the 16 px icon.
fn draw_cross(c: &mut Canvas, k: i32) {
    for i in 0..7 * k {
        for t in 0..k {
            c.put(k + i + t, 5 * k + i, CROSS);
            c.put(8 * k - 1 - i - t, 5 * k + i, CROSS);
        }
    }
}

fn draw_bars(c: &mut Canvas, k: i32, filled: u8) {
    for (i, &(col, top)) in BARS.iter().enumerate() {
        let color = if (i as u8) < filled {
            BAR_ON
        } else {
            SCREEN_OFF
        };
        c.fill_rect(
            Rect::new(col * k, top * k, k, (BAR_BOTTOM + 1 - top) * k),
            color,
        );
    }
}

/// `icon` (with the VPN padlock when `vpn`) `px` square: 16, 32 from the 32 px art, or 64 from the
/// 64 px art.
pub fn draw_at(icon: NetIcon, vpn: bool, px: u32) -> Canvas {
    let art = Art::at(px);
    let k = art.k;
    let mut c = Canvas::new(SIZE * k as u32, SIZE * k as u32);
    match icon {
        NetIcon::Wired | NetIcon::WiredUnplugged | NetIcon::Connecting => {
            art.plug.paint(&mut c, 0, 0, 1);
            draw_monitor(&mut c, &art, icon == NetIcon::Wired);
            if icon == NetIcon::WiredUnplugged {
                draw_cross(&mut c, k);
            }
        }
        NetIcon::Wireless(n) => {
            draw_monitor(&mut c, &art, true);
            draw_bars(&mut c, k, n);
        }
        NetIcon::WirelessOff => {
            draw_monitor(&mut c, &art, false);
            draw_bars(&mut c, k, 0);
            draw_cross(&mut c, k);
        }
    }
    if vpn {
        art.lock.paint(&mut c, LOCK_X * k, LOCK_AT * k, 1);
    }
    c
}

pub fn draw(icon: NetIcon, vpn: bool) -> Canvas {
    draw_at(icon, vpn, SIZE)
}

/// Put the limited-connectivity badge over `c`'s bottom right, covering a padlock: no route out
/// matters more than the tunnel.
pub fn badge_limited(c: &mut Canvas) {
    let art = Art::at(c.width);
    art.limited
        .paint(c, LIMITED_AT * art.k, LIMITED_AT * art.k, 1);
}

pub fn draw32(icon: NetIcon, vpn: bool) -> Canvas {
    draw_at(icon, vpn, 2 * SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: Color = Color::rgb(255, 216, 0);
    const WARN_OUTLINE: Color = Color::rgb(128, 96, 0);
    const WARN_FILL: Color = Color::rgb(255, 204, 0);
    const WARN_MARK: Color = Color::rgb(0, 0, 0);

    fn px(c: &Canvas, x: i32, y: i32) -> Option<Color> {
        let v = c.get(x, y);
        (v >> 24 != 0).then(|| Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    #[test]
    fn tray_bars_are_the_list_bars_less_one() {
        for (strength, tray) in [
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
                bars(strength),
                tray,
                "strength {strength} is {tray} tray bars"
            );
        }
    }

    #[test]
    fn wired_has_a_teal_screen_unplugged_has_red_x() {
        let wired = draw(NetIcon::Wired, false);
        let unplugged = draw(NetIcon::WiredUnplugged, false);
        assert_eq!(px(&wired, 2, 5), Some(SCREEN), "wired screen is teal");
        assert_eq!(
            px(&unplugged, 2, 5),
            Some(SCREEN_OFF),
            "unplugged screen is grey"
        );
        assert_eq!(
            px(&unplugged, 1, 5),
            Some(CROSS),
            "the X's top-left diagonal pixel"
        );
        assert_ne!(
            px(&wired, 1, 5),
            Some(CROSS),
            "wired has no cross at that pixel"
        );
    }

    #[test]
    fn wired_runs_a_cable_to_a_plug() {
        let cable = Color::rgb(48, 96, 176);
        let wired = draw(NetIcon::Wired, false);
        let connecting = draw(NetIcon::Connecting, false);
        for c in [&wired, &connecting] {
            assert_eq!(px(c, 13, 7), Some(cable), "the cable's rise");
            assert_eq!(px(c, 9, 8), Some(cable), "the cable at the monitor");
            assert_eq!(px(c, 12, 2), Some(Color::rgb(212, 168, 48)), "the contacts");
        }
        assert_eq!(px(&wired, 6, 10), Some(POWER), "the power light");
        assert_eq!(px(&connecting, 6, 10), Some(POWER_OFF));
        assert_eq!(px(&connecting, 2, 4), Some(SCREEN_OFF), "the glint greys");
        assert_ne!(px(&connecting, 1, 5), Some(CROSS));
        assert_eq!(px(&draw(NetIcon::Wireless(4), false), 13, 7), Some(BAR_ON));
        assert_eq!(px(&draw(NetIcon::Wireless(0), false), 12, 2), None);
    }

    #[test]
    fn wireless_bars_fill_to_strength() {
        let two = draw(NetIcon::Wireless(2), false);
        let one = draw(NetIcon::Wireless(1), false);
        assert_eq!(px(&two, 11, 10), Some(BAR_ON), "second bar lit at 2");
        assert_eq!(px(&one, 11, 10), Some(SCREEN_OFF), "second bar dark at 1");
    }

    #[test]
    fn vpn_padlock_is_only_drawn_when_asked() {
        let with_vpn = draw(NetIcon::Wired, true);
        let without = draw(NetIcon::Wired, false);
        assert_eq!(px(&with_vpn, 12, 12), Some(LOCK));
        assert_eq!(
            px(&without, 12, 12),
            None,
            "no lock and nothing else drawn there either"
        );
    }

    #[test]
    fn the_limited_badge_is_a_triangle_with_a_mark() {
        let mut c = draw(NetIcon::Wired, true);
        badge_limited(&mut c);
        assert_eq!(px(&c, 12, 9), Some(WARN_OUTLINE), "the apex");
        assert_eq!(px(&c, 11, 9), Some(LOCK), "the shackle beside the apex");
        assert_eq!(px(&c, 12, 10), Some(WARN_FILL));
        for y in [11, 12, 14] {
            assert_eq!(px(&c, 12, y), Some(WARN_MARK), "the mark at row {y}");
        }
        assert_eq!(px(&c, 12, 13), Some(WARN_FILL), "the gap above the dot");
        for x in 9..16 {
            assert_eq!(px(&c, x, 15), Some(WARN_OUTLINE), "the base at column {x}");
        }
        assert_eq!(px(&c, 10, 12), Some(WARN_OUTLINE), "the left side");
        assert_eq!(px(&c, 15, 14), Some(WARN_OUTLINE), "the right side");
        assert_eq!(
            px(&c, 15, 10),
            Some(LOCK),
            "the padlock's corner outside the triangle stays"
        );
    }

    #[test]
    fn the_32_px_icon_is_its_own_drawing_with_every_part_in_place() {
        let wired = draw32(NetIcon::Wired, false);
        assert_eq!((wired.width, wired.height), (32, 32));
        assert_eq!(px(&wired, 5, 12), Some(SCREEN), "the screen");
        assert_eq!(px(&wired, 13, 20), Some(POWER), "the power light");
        assert_eq!(
            px(&wired, 26, 4),
            Some(Color::rgb(212, 168, 48)),
            "the contacts"
        );
        assert_eq!(
            px(&wired, 20, 16),
            Some(Color::rgb(48, 96, 176)),
            "the cable"
        );
        let off = draw32(NetIcon::WiredUnplugged, false);
        assert_eq!(px(&off, 8, 12), Some(SCREEN_OFF));
        assert_eq!(
            (px(&off, 2, 10), px(&off, 3, 10)),
            (Some(CROSS), Some(CROSS))
        );
        assert_eq!(
            (px(&off, 14, 10), px(&off, 15, 10)),
            (Some(CROSS), Some(CROSS))
        );
        let two = draw32(NetIcon::Wireless(2), false);
        assert_eq!(px(&two, 22, 20), Some(BAR_ON), "second bar lit");
        assert_eq!(px(&two, 26, 20), Some(SCREEN_OFF), "third bar dark");
        let mut vpn = draw32(NetIcon::Wired, true);
        assert_eq!(px(&vpn, 26, 26), Some(LOCK));
        badge_limited(&mut vpn);
        assert_eq!(px(&vpn, 24, 24), Some(WARN_MARK), "the mark");
        let small = draw(NetIcon::Wired, true);
        let doubled = small.resample_box(32, 32);
        assert_ne!(
            draw32(NetIcon::Wired, true).pixels,
            doubled.pixels,
            "not the 16 px art doubled"
        );
        let mut got = Vec::new();
        for icon in [
            NetIcon::Wired,
            NetIcon::WiredUnplugged,
            NetIcon::Connecting,
            NetIcon::Wireless(4),
            NetIcon::WirelessOff,
        ] {
            for vpn in [false, true] {
                for size in [SIZE, 2 * SIZE, 4 * SIZE] {
                    let mut c = draw_at(icon, vpn, size);
                    got.push((format!("{icon:?} vpn={vpn} {size}"), crate::pins::fnv(&c)));
                    badge_limited(&mut c);
                    got.push((
                        format!("{icon:?} vpn={vpn} {size} limited"),
                        crate::pins::fnv(&c),
                    ));
                }
            }
        }
        crate::pins::check("art/neticon", &got);
    }

    #[test]
    fn the_64_px_icons_are_their_own_drawings_with_every_part_in_place() {
        let wired = draw_at(NetIcon::Wired, false, 64);
        assert_eq!((wired.width, wired.height), (64, 64));
        assert_eq!(px(&wired, 10, 24), Some(SCREEN), "the screen");
        assert_eq!(px(&wired, 9, 17), Some(GLINT), "the glint");
        assert_eq!(px(&wired, 27, 41), Some(POWER), "the power light");
        assert_eq!(px(&wired, 0, 8), None, "a bevelled corner");
        assert_eq!(
            px(&wired, 40, 32),
            Some(Color::rgb(48, 96, 176)),
            "the cable"
        );
        let off = draw_at(NetIcon::WiredUnplugged, false, 64);
        assert_eq!(px(&off, 16, 24), Some(SCREEN_OFF));
        assert_eq!(px(&off, 4, 20), Some(CROSS));
        let two = draw_at(NetIcon::Wireless(2), false, 64);
        assert_eq!(px(&two, 45, 40), Some(BAR_ON), "second bar lit");
        assert_eq!(px(&two, 53, 40), Some(SCREEN_OFF), "third bar dark");
        let mut vpn = draw_at(NetIcon::Wired, true, 64);
        assert_eq!(px(&vpn, 52, 52), Some(LOCK));
        badge_limited(&mut vpn);
        assert_eq!(px(&vpn, 50, 50), Some(WARN_MARK), "the mark");
        assert_ne!(
            vpn.pixels,
            draw32(NetIcon::Wired, true).resample_box(64, 64).pixels,
            "not the 32 px art doubled"
        );
    }
}
