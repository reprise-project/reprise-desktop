//! A vertical peak meter: how loud a channel plays, lit from the foot. The host samples the level
//! and hands it over; the meter takes no input.

use crate::access::{self, Tree, accesskit};
use crate::look::Paint;
use crate::look::widgets::draw_peak_meter;
use crate::raster::{Canvas, Rect};
use accesskit::{NodeId, Role};

/// The width a host gives the meter: a 5 px light inside the field's frame.
pub const WIDTH: i32 = 9;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeakMeter {
    /// 0 (silent) to 1 (full scale).
    pub level: f64,
    /// False greys the light: the channel is muted or has no device.
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub bounds: Rect,
}

pub fn layout(r: Rect) -> Layout {
    Layout { bounds: r }
}

pub fn hit(lay: &Layout, x: i32, y: i32) -> bool {
    lay.bounds.contains(x, y)
}

pub fn draw(c: &mut Canvas, p: &Paint, m: &PeakMeter, lay: &Layout) {
    draw_peak_meter(c, p, lay.bounds, m.level, m.enabled);
}

/// The light's height in a meter `height` high, inside the field frame [`draw_peak_meter`] draws.
pub fn light(height: i32) -> i32 {
    height - 4
}

/// `level` on the nearest of the heights a light `px` device pixels tall shows, so a host
/// redraws only on a change that moves a pixel. `level` itself while `px` is not known (0).
pub fn step(level: f64, px: i32) -> f64 {
    match px > 0 {
        true => (level.clamp(0.0, 1.0) * f64::from(px)).round() / f64::from(px),
        false => level,
    }
}

/// The steps, in percent, a screen reader reads the level in: a level redrawn 20 times a second
/// changes the node only when it crosses one.
const ACCESS_STEP: f64 = 5.0;

/// A meter named [`level`]'s text, reading the level in percent to [`ACCESS_STEP`]; disabled when
/// greyed. The keyboard never reaches it.
pub fn access(m: &PeakMeter, lay: &Layout, tree: &mut Tree, parent: NodeId) -> NodeId {
    let mut n = access::node(Role::Meter, lay.bounds);
    let percent = m.level.clamp(0.0, 1.0) * 100.0;
    n.set_numeric_value((percent / ACCESS_STEP).round() * ACCESS_STEP);
    n.set_min_numeric_value(0.0);
    n.set_max_numeric_value(100.0);
    if !m.enabled {
        n.set_disabled();
    }
    n.set_label(tr!("peakmeter-level"));
    tree.push(parent, "peak", n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::{theme_for, theme_with};
    use crate::pins::fnv;
    use crate::theme::Theme;

    const H: i32 = 60;

    fn themes() -> [(&'static str, Theme); 4] {
        let dark = crate::glass::Settings {
            mode: crate::glass::Mode::Dark,
            ..Default::default()
        };
        [
            ("classic", Theme::default()),
            ("blue", theme_for(Interface::Blue)),
            ("glass", theme_for(Interface::Glass)),
            (
                "glass dark",
                theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
        ]
    }

    fn drawn(theme: &Theme, m: &PeakMeter) -> Canvas {
        let s = theme.scale.max(1);
        let mut c = Canvas::new((WIDTH * s) as u32, (H * s) as u32);
        c.fill_rect(c.bounds(), crate::theme::Color::rgb(1, 2, 3));
        draw(
            &mut c,
            &theme.paint(),
            m,
            &layout(Rect::new(0, 0, WIDTH, H)),
        );
        c
    }

    #[test]
    fn each_level_is_pinned_in_every_look_at_scale_1_and_2() {
        let mut got = Vec::new();
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                for (level, enabled) in [(0.0, true), (0.4, true), (1.0, true), (0.4, false)] {
                    let m = PeakMeter { level, enabled };
                    let key = format!("{name} {s} {level} {enabled}");
                    got.push((key, fnv(&drawn(&theme, &m))));
                }
            }
        }
        crate::pins::check("controls/peakmeter", &got);
    }

    #[test]
    fn the_light_rises_from_the_foot_and_greys_when_off() {
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let at = |m: PeakMeter, y: i32| drawn(&theme, &m).get(WIDTH / 2 * s, y * s);
                let (silent, half) = (
                    PeakMeter {
                        level: 0.0,
                        enabled: true,
                    },
                    PeakMeter {
                        level: 0.5,
                        enabled: true,
                    },
                );
                let foot = H - 4;
                assert_ne!(
                    at(half, foot),
                    at(silent, foot),
                    "{name} {s}: lit at the foot"
                );
                assert_eq!(
                    at(half, 4),
                    at(silent, 4),
                    "{name} {s}: dark above the level"
                );
                let off = PeakMeter {
                    enabled: false,
                    ..half
                };
                assert_ne!(at(off, foot), at(half, foot), "{name} {s}: greyed when off");
            }
        }
    }

    #[test]
    fn a_level_steps_by_one_pixel_of_the_light() {
        assert_eq!(step(0.51, 100), step(0.514, 100), "under a pixel apart");
        assert_ne!(step(0.51, 100), step(0.52, 100), "a pixel apart");
        assert_eq!(step(0.26, 2), 0.5);
        assert_eq!(step(1.3, 10), 1.0, "clamped");
        assert_eq!(step(0.123, 0), 0.123, "the light's height not known yet");
    }

    #[test]
    fn access_reads_the_level_in_five_percent_steps() {
        let lay = layout(Rect::new(0, 0, WIDTH, H));
        let mut tree = Tree::new(access::node(Role::Window, lay.bounds));
        let m = PeakMeter {
            level: 0.426,
            enabled: true,
        };
        let id = access(&m, &lay, &mut tree, access::ROOT);
        let n = tree.get(id).unwrap();
        assert_eq!(n.role(), Role::Meter);
        assert_eq!(n.numeric_value(), Some(45.0), "in 5 % steps");
        assert_eq!(n.label(), Some("Level"));
        assert!(!n.is_disabled() && !n.supports_action(accesskit::Action::Focus));
        let off = PeakMeter {
            enabled: false,
            ..m
        };
        let id = access(&off, &lay, &mut tree, access::ROOT);
        assert!(tree.get(id).unwrap().is_disabled(), "greyed");
        assert!(!hit(&lay, WIDTH, 0), "right of the meter");
        assert!(hit(&lay, 0, H - 1));
    }
}
