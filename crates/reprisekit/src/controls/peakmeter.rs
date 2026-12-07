//! A vertical peak meter: how loud a channel plays, lit from the foot. The host samples the level
//! and hands it over; the meter takes no input.

use std::time::{Duration, Instant};

use crate::access::{self, Tree, accesskit};
use crate::look::Paint;
use crate::look::widgets::{draw_peak_light, draw_peak_meter};
use crate::raster::{Canvas, Rect};
use accesskit::{NodeId, Role};

/// The width a host gives the meter: a 5 px light inside the field's frame.
pub const WIDTH: i32 = 9;

/// What the meter shows: its level, held peak and whether it is greyed.
pub type PeakMeter = crate::perfart::Peak;

/// How fast a shown level falls, in meter heights a second.
const RELEASE: f64 = 0.8;
/// How long a peak holds before it falls as the level does.
const HOLD: Duration = Duration::from_millis(1000);
/// A hold this close over the level draws no mark.
const HOLD_GAP: f64 = 0.02;

/// A meter's motion between the levels a host reads: a louder level shows at once, a quieter
/// one is reached at [`RELEASE`], and the loudest peak holds for [`HOLD`] before it falls too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ballistics {
    shown: f64,
    hold: f64,
    /// When the hold last rose.
    held: Option<Instant>,
    /// The last [`Ballistics::feed`]'s level and time.
    target: f64,
    at: Option<Instant>,
    /// The level a screen reader last read, in [`ACCESS_STEP`]s ([`Ballistics::reread`]).
    read: f64,
}

impl Ballistics {
    /// Moves the meter on to `now` with the host reading `level` (0 to 1); true when what it
    /// draws changed.
    pub fn feed(&mut self, level: f64, now: Instant) -> bool {
        let was = self.meter(true);
        let level = level.clamp(0.0, 1.0);
        let fall = self.at.map_or(f64::INFINITY, |at| {
            RELEASE * now.saturating_duration_since(at).as_secs_f64()
        });
        self.shown = level.max(self.shown - fall);
        if self.shown >= self.hold {
            self.hold = self.shown;
            self.held = Some(now);
        } else if (self.held).is_none_or(|t| now.saturating_duration_since(t) >= HOLD) {
            self.hold = self.shown.max(self.hold - fall);
        }
        self.target = level;
        self.at = Some(now);
        self.meter(true) != was
    }

    /// Whether the meter rests silent with no hold: nothing moves until a level comes.
    pub fn silent(&self) -> bool {
        self.shown == 0.0 && self.hold == 0.0 && self.target == 0.0
    }

    /// Whether the level a screen reader reads moved a step since the last call.
    pub fn reread(&mut self) -> bool {
        let read = access_value(self.shown);
        std::mem::replace(&mut self.read, read) != read
    }

    /// Whether the meter shows its last level with no hold left to fall: it moves again only on
    /// a new level.
    pub fn resting(&self) -> bool {
        self.shown == self.target && self.hold <= self.shown
    }

    /// The meter as drawn, greyed unless `enabled`.
    pub fn meter(&self, enabled: bool) -> PeakMeter {
        PeakMeter {
            level: self.shown,
            hold: (self.hold > self.shown + HOLD_GAP).then_some(self.hold),
            enabled,
        }
    }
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
    draw_peak_meter(c, p, lay.bounds, m);
}

/// Draws only the meter's light over the one drawn last, opaque, and returns its rect: what a
/// frame that moves the meter alone redraws.
pub fn draw_light(c: &mut Canvas, p: &Paint, m: &PeakMeter, lay: &Layout) -> Rect {
    draw_peak_light(c, p, lay.bounds, m);
    lay.bounds.inset(2)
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

/// `level` in percent, to the nearest [`ACCESS_STEP`].
fn access_value(level: f64) -> f64 {
    (level.clamp(0.0, 1.0) * 100.0 / ACCESS_STEP).round() * ACCESS_STEP
}

/// A meter named [`level`]'s text, reading the level in percent to [`ACCESS_STEP`]; disabled when
/// greyed. The keyboard never reaches it.
pub fn access(m: &PeakMeter, lay: &Layout, tree: &mut Tree, parent: NodeId) -> NodeId {
    let mut n = access::node(Role::Meter, lay.bounds);
    n.set_numeric_value(access_value(m.level));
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
                    let m = PeakMeter {
                        level,
                        hold: None,
                        enabled,
                    };
                    let key = format!("{name} {s} {level} {enabled}");
                    got.push((key, fnv(&drawn(&theme, &m))));
                }
                for (level, hold, enabled) in
                    [(0.3, 0.8, true), (0.0, 0.5, true), (0.3, 0.8, false)]
                {
                    let m = PeakMeter {
                        level,
                        hold: Some(hold),
                        enabled,
                    };
                    let key = format!("{name} {s} {level} held {hold} {enabled}");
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
                        hold: None,
                        enabled: true,
                    },
                    PeakMeter {
                        level: 0.5,
                        hold: None,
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
    fn a_hold_lights_a_row_above_the_level_in_every_look() {
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let low = PeakMeter {
                    level: 0.2,
                    hold: None,
                    enabled: true,
                };
                let held = PeakMeter {
                    hold: Some(0.75),
                    ..low
                };
                let (a, b) = (drawn(&theme, &low), drawn(&theme, &held));
                let rows: Vec<i32> = (0..H * s)
                    .filter(|&y| a.get(WIDTH / 2 * s, y) != b.get(WIDTH / 2 * s, y))
                    .collect();
                // A mark a design px tall at the hold, or Blue's block of two that reaches it.
                let top = 2 * s + (f64::from(light(H) * s) * 0.25).round() as i32;
                let (first, last) = (rows[0], rows[rows.len() - 1]);
                assert_eq!(rows.len() as i32, last - first + 1, "{name} {s}: one run");
                assert!(rows.len() as i32 <= 2 * s, "{name} {s}: {rows:?}");
                assert!(
                    (first - top).abs() <= 2 * s,
                    "{name} {s}: {rows:?} at {top}"
                );
            }
        }
    }

    #[test]
    fn redrawing_the_light_over_another_level_matches_a_whole_draw_in_every_look() {
        for (name, theme) in themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let at = |level, hold| PeakMeter {
                    level,
                    hold,
                    enabled: true,
                };
                let lay = layout(Rect::new(0, 0, WIDTH, H));
                let mut c = drawn(&theme, &at(0.9, None));
                let r = draw_light(&mut c, &theme.paint(), &at(0.3, Some(0.6)), &lay);
                assert_eq!(r, Rect::new(2, 2, WIDTH - 4, H - 4), "{name} {s}");
                let whole = drawn(&theme, &at(0.3, Some(0.6)));
                assert!(c.pixels == whole.pixels, "{name} {s}");
            }
        }
    }

    fn fed(b: &mut Ballistics, at: Instant, ms: u64, level: f64) -> bool {
        b.feed(level, at + Duration::from_millis(ms))
    }

    #[test]
    fn a_louder_level_shows_at_once_and_a_quieter_one_falls_at_the_release() {
        let t = Instant::now();
        let mut b = Ballistics::default();
        assert!(fed(&mut b, t, 0, 0.9));
        assert_eq!(b.meter(true).level, 0.9, "the attack is instant");
        fed(&mut b, t, 250, 0.1);
        assert!((b.meter(true).level - (0.9 - RELEASE * 0.25)).abs() < 1e-9);
        assert!(!b.resting(), "still falling");
        fed(&mut b, t, 2000, 0.1);
        assert_eq!(b.meter(true).level, 0.1, "the fall stops at the level");
    }

    #[test]
    fn a_peak_holds_then_falls_and_the_meter_rests() {
        let t = Instant::now();
        let mut b = Ballistics::default();
        fed(&mut b, t, 0, 0.8);
        fed(&mut b, t, 900, 0.0);
        assert_eq!(b.meter(true).hold, Some(0.8), "held for a second");
        fed(&mut b, t, 1100, 0.0);
        let hold = b.meter(true).hold.unwrap();
        assert!(hold < 0.8 && hold > 0.6, "then falling: {hold}");
        assert!(!b.resting());
        fed(&mut b, t, 3000, 0.0);
        assert_eq!(b.meter(true).hold, None, "fallen onto the level");
        assert!(b.resting());
        assert!(!fed(&mut b, t, 3050, 0.0), "a rested meter draws the same");
    }

    #[test]
    fn a_meter_is_silent_once_level_and_hold_reach_zero_and_rereads_by_the_step() {
        let t = Instant::now();
        let mut b = Ballistics::default();
        assert!(b.silent() && !b.reread(), "a new meter reads 0");
        fed(&mut b, t, 0, 0.42);
        assert!(!b.silent());
        assert!(b.reread(), "0 to 40 %");
        fed(&mut b, t, 10, 0.41);
        assert!(!b.reread(), "still 40 %");
        fed(&mut b, t, 900, 0.0);
        assert!(!b.silent(), "the hold still shows");
        fed(&mut b, t, 3000, 0.0);
        assert!(b.silent());
        assert!(b.reread(), "back to 0");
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
            hold: None,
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
