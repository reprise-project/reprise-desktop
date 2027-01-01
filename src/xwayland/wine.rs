//! Wine keeps a window's place counted from the primary monitor and never counts anew. When the
//! monitors change it takes a window that by its count lies outside them out of X for good, with
//! what was typed in it. So its windows hear the place by the new count while the old monitors
//! still stand.

use std::time::Duration;

use smithay::xwayland::X11Surface;

use crate::compositor::State;
use crate::raster::Rect;
use crate::window::Window;

/// Wine takes new monitors some 10 ms after Xwayland tells of them, and nothing says when it has.
const TAKEN: Duration = Duration::from_secs(1);

/// Where to tell Wine that a window at `at` is, so that it is right once Wine counts by `new`: all
/// outputs in X pixels from the primary's corner. It counts by `old` and takes no place outside.
fn told(at: Rect, old: Rect, new: Rect) -> (i32, i32) {
    let (mut x, mut y) = (at.x + new.x, at.y + new.y);
    if !old.intersects(Rect { x, y, ..at }) {
        // They share the primary's corner at least.
        let both = old.intersect(&new);
        x = x.min(both.right() - 1).max(both.x);
        y = y.min(both.bottom() - 1).max(both.y);
    }
    (x - old.x, y - old.y)
}

/// Whether a window at `at` outlives hearing that place while Wine still counts by `old`.
fn outlives(at: Rect, old: Rect, new: Rect) -> bool {
    let by_old = Rect { x: at.x + old.x, y: at.y + old.y, ..at };
    new.intersects(by_old) || !old.intersects(by_old)
}

impl State {
    /// Runs at a turn's end, before Xwayland hears of its outputs and of the primary; whether they
    /// changed.
    pub(super) fn recount_wine(&mut self) -> bool {
        let Some(primary) = self.first_output() else {
            return false;
        };
        let (all, primary) = (self.layout_box(None), self.layout_box(Some(&primary)));
        let new = Rect { x: all.x - primary.x, y: all.y - primary.y, ..all };
        let new = new.scaled(self.x11_scale() as i32);
        let Some(old) = self.xwayland.told_frames.desk.replace(new).filter(|old| *old != new)
        else {
            return false;
        };
        self.tell_wine(|_, at| Some(told(at, old, new)).filter(|to| *to != (at.x, at.y)));
        // One held inside both boxes takes no click till it hears its true place. A minimized one
        // only stores a place, and a program that was busy over the change stored a wrong one.
        crate::timers::once(&self.handle, TAKEN, move |s| {
            if s.xwayland.told_frames.desk == Some(new) {
                s.tell_wine(|w, at| {
                    let minimized = w.x11().is_some_and(X11Surface::is_hidden);
                    (minimized || outlives(at, old, new)).then_some((at.x, at.y))
                });
            }
        });
        true
    }

    /// Tells each Wine window that it is at `place` of where it is, both in X pixels.
    fn tell_wine(&self, place: impl Fn(&Window, Rect) -> Option<(i32, i32)>) {
        for w in self.windows.iter().filter(|w| w.mapped && !w.override_redirect) {
            let Some(x) = w.x11().filter(|_| self.runs_in_wine(w.id)) else {
                continue;
            };
            let at = x.last_configure();
            let at = Rect::new(at.loc.x, at.loc.y, at.size.w, at.size.h);
            if let Some((px, py)) = place(w, at.scaled(self.x11_scale() as i32)) {
                super::tell("place by the new monitors", x.send_location(px as i16, py as i16));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use x11rb::protocol::{
        Event,
        xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask},
    };

    use crate::config::Action::ShowDesktop;
    use crate::harness::{
        Harness,
        x11::{await_x, x_once},
    };
    use crate::window::WindowId;

    #[test]
    fn wine_counts_a_window_right_once_it_has_the_new_monitors() {
        let (left, right) = (Rect::new(0, 0, 3840, 1080), Rect::new(-1920, 0, 3840, 1080));
        let (one, lower) = (Rect::new(0, 0, 1920, 1080), Rect::new(0, -1080, 1920, 2160));
        let wide = Rect::new(-2560, 0, 3840, 1080);
        for (what, at, old, new, tell, again) in [
            ("the right one goes, the primary", (300, 60), right, one, (2220, 60), false),
            ("the lower one goes, the primary", (300, 60), lower, one, (300, 1140), false),
            ("the right one goes", (300, 60), left, one, (300, 60), true),
            ("the right one is the primary now", (2300, 60), left, right, (380, 60), false),
            ("and a window left of it", (300, 60), left, right, (0, 60), true),
            ("a small right one, a window far left of it", (1900, 60), left, wide, (0, 60), false),
            ("the left one is the primary now", (300, 60), right, left, (2220, 60), false),
            ("and a window right of it", (2300, 60), right, left, (3839, 60), true),
        ] {
            let at = Rect::new(at.0, at.1, 600, 300);
            assert_eq!(told(at, old, new), tell, "{what}");
            assert_eq!(outlives(at, old, new), again, "{what}");
            // Wine takes the place, and keeps the window as it changes over.
            let kept = Rect { x: tell.0 + old.x, y: tell.1 + old.y, ..at };
            assert!(old.intersects(kept) && new.intersects(kept), "{what}");
        }
    }

    #[test]
    fn a_wine_window_hears_its_place_by_the_primary_to_come_and_no_other_does() {
        let wine = "app-reprise-wine-1ax2.scope";
        let shown = |_: &mut State, _| {};
        type Hide = fn(&mut State, WindowId);
        let rows: [(&str, &str, Hide, i32, &[i32]); 5] = [
            ("on the new primary", wine, shown, 1300, &[276]),
            ("on it and minimized", wine, |s, w| s.set_minimized(w, true), 1300, &[276, 1300]),
            ("on it under Show Desktop", wine, |s, _| s.run_action(&ShowDesktop, 0), 1300, &[276]),
            ("left of it", wine, shown, 100, &[0, 100]),
            ("not in Wine", "app-reprise-java-1ax2.scope", shown, 100, &[]),
        ];
        for (what, scope, hide, at, heard) in rows {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            h.output("TEST-2", 1024, 768);
            let x = h.connect_x11();
            h.state.xwayland.proc = crate::sandbox::test_proc(scope, None);
            let w = h.map_x11(&x, "app", 400, 300);
            let border = h.state.win(w).expect("mapped").geom.client.x;
            h.state.move_to(w, at - border, 200);
            hide(&mut h.state, w);
            h.dispatch();
            let id = h.x11_id(w);
            x_once(&mut h, &x, |c| {
                let hears =
                    ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
                c.change_window_attributes(id, &hears).unwrap().check().unwrap();
            });
            let next = |h: &mut Harness| {
                x_once(h, &x, |c| {
                    await_x(c, |e| match e {
                        Event::ConfigureNotify(n) if n.window == id => Some(i32::from(n.x)),
                        _ => None,
                    })
                })
            };
            assert!(h.state.set_primary("TEST-2"));
            h.run_for(TAKEN.as_millis() as u64 + 100);
            for want in heard {
                assert_eq!(next(&mut h), *want, "{what}");
            }
            h.state.move_to(w, at + 10 - border, 200);
            assert_eq!(next(&mut h), at + 10, "{what}: nothing else");
        }
    }
}
