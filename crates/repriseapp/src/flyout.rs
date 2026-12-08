//! Where a flyout's click point lands in the flyout's own canvas, through output scale and mode
//! changes.

use reprisekit::raster::Rect;

/// A flyout's click point in its output's coordinates, with the output's logical size when it
/// opened; global while the client knows no output under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyoutPoint {
    at: (i32, i32),
    output: Option<(i32, i32)>,
}

impl FlyoutPoint {
    /// Point `at` on an output of logical size `output`.
    pub fn on_output(at: (i32, i32), output: (i32, i32)) -> Self {
        let output = Some(output);
        FlyoutPoint { at, output }
    }

    /// Global point `at` on the output of `outputs` (x, y, w, h) that holds it, if any.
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

    /// The flyout entered an output at `origin` of logical size `size`: a point placed on none
    /// moves into its coordinates. False when it already had an output.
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

    /// The point in a canvas of size `now`: each coordinate as far from the nearer edge as when
    /// the flyout opened, where the taskbar and its tray stay, and inside the canvas.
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
