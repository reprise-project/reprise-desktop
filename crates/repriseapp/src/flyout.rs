//! Keeps a flyout's click point in place through output scale and mode changes.

use reprisekit::raster::Rect;

/// A flyout's click point in its output's coordinates, with the output's logical size when it
/// opened; global while the client knows no output under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyoutPoint {
    at: (i32, i32),
    output: Option<(i32, i32)>,
}

impl FlyoutPoint {
    pub fn on_output(at: (i32, i32), output: (i32, i32)) -> Self {
        let output = Some(output);
        FlyoutPoint { at, output }
    }

    /// `at` is global, `outputs` are (x, y, w, h).
    pub(crate) fn place(outputs: &[(i32, i32, i32, i32)], at: (i32, i32)) -> (Option<usize>, Self) {
        let i =
            (outputs.iter()).position(|&(x, y, w, h)| Rect::new(x, y, w, h).contains(at.0, at.1));
        let point = match i {
            Some(i) => {
                let (x, y, w, h) = outputs[i];
                Self::on_output((at.0 - x, at.1 - y), (w, h))
            }
            None => FlyoutPoint { at, output: None },
        };
        (i, point)
    }

    /// A point placed on no output moves into this one's coordinates. False when it already had
    /// one.
    pub(crate) fn entered(&mut self, origin: (i32, i32), size: (i32, i32)) -> bool {
        if self.output.is_some() {
            return false;
        }
        let at = (
            self.at.0.saturating_sub(origin.0),
            self.at.1.saturating_sub(origin.1),
        );
        *self = Self::on_output(at, size);
        true
    }

    /// Each coordinate stays as far from the nearer edge as when the flyout opened, where the
    /// taskbar and its tray stay.
    pub fn anchor(&self, now: (i32, i32)) -> (i32, i32) {
        let Some(was) = self.output else {
            return self.at;
        };
        let kept = |a: i32, was: i32, now: i32| {
            let a = if a < was / 2 { a } else { now - (was - a) };
            a.clamp(0, (now - 1).max(0))
        };
        (kept(self.at.0, was.0, now.0), kept(self.at.1, was.1, now.1))
    }
}
