//! A window's layer ([`Extended::layer`](crate::Extended::layer)): a subsurface under the window
//! at the output's own pixels. At a fractional scale the window's canvas is drawn at the next
//! whole scale and resampled by the compositor; a picture shown in the layer is not. The layer
//! sits below the window, whose canvas leaves its rect clear, so the window's own tips and bars
//! still draw over it.

use crate::draw::{copy_pixels, ready_buffer};
use crate::motion::redraw_in;
use crate::runloop::NoEvents;
use reprisekit::raster::{Canvas, Rect};
use smithay_client_toolkit::compositor::{CompositorState, Region};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{
    wp_viewport, wp_viewporter,
};
use smithay_client_toolkit::shm::Shm;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::subcompositor::SubcompositorState;
use wayland_client::QueueHandle;
use wayland_client::protocol::{wl_subsurface, wl_surface};

/// Field order is drop order: [`Drop`] destroys the protocol objects, then the buffers go, then
/// their pool.
pub(crate) struct Layer {
    surface: wl_surface::WlSurface,
    subsurface: wl_subsurface::WlSubsurface,
    viewport: wp_viewport::WpViewport,
    buffers: [Option<Buffer>; 2],
    attached: usize,
    pool: Option<SlotPool>,
    /// The buffer size `buffers` and `pool` were made for.
    size: (i32, i32),
    /// What the program draws the layer into, held only while its draws keep changing it.
    canvas: Canvas,
    shown: bool,
    /// What the shown buffer was drawn for; None draws again.
    drawn: Option<Drawn>,
}

/// A layer's rect, scale and [`Extended::layer_key`](crate::Extended::layer_key).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    at: Rect,
    fraction_bits: u64,
    key: u64,
}

/// Whether a layer keeps the buffer it shows for a draw of `now`: it shows one, drawn for the
/// same rect, scale and key, and the program keys its layer.
fn keeps(shown: bool, drawn: Option<Drawn>, now: Option<Drawn>) -> bool {
    shown && now.is_some() && drawn == now
}

/// Whether a draw of `now` goes on from the one of `drawn`: the same rect at the same scale.
fn continues(drawn: Option<Drawn>, now: Option<Drawn>) -> bool {
    let place = |d: Drawn| (d.at, d.fraction_bits);
    drawn.is_some() && drawn.map(place) == now.map(place)
}

/// The device px of a layer at `at` that show in rect `r` of its window.
fn part_of(r: Rect, at: Rect, fraction: f64) -> Rect {
    let px = |v: i32| f64::from(v) * fraction;
    let origin = at.scaled_by(fraction);
    let (x, y) = (px(r.x).floor() as i32, px(r.y).floor() as i32);
    let (right, bottom) = (px(r.right()).ceil() as i32, px(r.bottom()).ceil() as i32);
    Rect::new(x - origin.x, y - origin.y, right - x, bottom - y)
}

/// Has `draw` paint `c` at `size`: `part` alone over what it holds, or all of it when it holds
/// no draw of that size. Returns what was painted.
fn paint(
    c: &mut Canvas,
    size: (i32, i32),
    part: Option<Rect>,
    draw: impl FnOnce(&mut Canvas),
) -> Rect {
    let holds = (c.width as i32, c.height as i32) == size;
    if let Some(part) = part.filter(|_| holds) {
        redraw_in(c, part, draw);
        return part.intersect(&c.bounds());
    }
    if holds {
        c.pixels.fill(0);
    } else {
        *c = Canvas::new(size.0 as u32, size.1 as u32);
    }
    draw(c);
    c.bounds()
}

impl Layer {
    /// A layer under `parent`, taking no input: the pointer goes through it to the window.
    pub(crate) fn new(
        parent: &wl_surface::WlSurface,
        sub: &SubcompositorState,
        compositor: &CompositorState,
        viewporter: &wp_viewporter::WpViewporter,
        qh: &QueueHandle<crate::Host>,
    ) -> Layer {
        let (subsurface, surface) = sub.create_subsurface(parent.clone(), qh);
        subsurface.place_below(parent);
        match Region::new(compositor) {
            Ok(none) => surface.set_input_region(Some(none.wl_region())),
            Err(e) => log::warn!("layer input region: {e}"),
        }
        let viewport = viewporter.get_viewport(&surface, qh, NoEvents);
        Layer {
            surface,
            subsurface,
            viewport,
            buffers: [None, None],
            attached: 0,
            pool: None,
            size: (0, 0),
            canvas: Canvas::new(0, 0),
            shown: false,
            drawn: None,
        }
    }

    /// Show at logical rect `at` of the window, from the parent's next commit on, what `draw`
    /// puts on a clear canvas of `at`'s [`Rect::scaled_by`] at `fraction`, so the compositor maps
    /// it pixel for pixel. A `key` the shown buffer was drawn for at the same rect and scale keeps
    /// it: nothing is drawn or committed. A caret's blink in rect `blinked` of the window draws
    /// that part alone over the last draw's pixels.
    pub(crate) fn show(
        &mut self,
        shm: &Shm,
        at: Rect,
        fraction: f64,
        key: Option<u64>,
        blinked: Option<Rect>,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<(), String> {
        let drawn = key.map(|key| Drawn {
            at,
            fraction_bits: fraction.to_bits(),
            key,
        });
        if keeps(self.shown, self.drawn, drawn) {
            self.canvas = Canvas::new(0, 0);
            return Ok(());
        }
        let device = at.scaled_by(fraction);
        let size = (device.width, device.height);
        if self.size != size {
            self.buffers = [None, None];
            self.pool = None;
            self.size = size;
        }
        let (k, _) = ready_buffer(&mut self.pool, &mut self.buffers, self.attached, shm, size)?;
        let part = blinked
            .filter(|_| self.shown && continues(self.drawn, drawn))
            .map(|r| part_of(r, at, fraction));
        let damage = paint(&mut self.canvas, size, part, draw);
        let pool = self.pool.as_mut().expect("ready_buffer made the pool");
        let buffer = self.buffers[k].as_ref().expect("ready_buffer made it");
        let px = pool.canvas(buffer).expect("a released buffer");
        copy_pixels(px, &self.canvas.pixels);
        self.subsurface.set_position(at.x, at.y);
        self.viewport.set_destination(at.width, at.height);
        buffer
            .attach_to(&self.surface)
            .map_err(|e| format!("layer attach: {e}"))?;
        (self.surface).damage_buffer(damage.x, damage.y, damage.width, damage.height);
        self.surface.commit();
        self.attached = k;
        self.shown = true;
        self.drawn = drawn;
        Ok(())
    }

    /// Draw the layer again at its next show, whatever its key: the look changed.
    pub(crate) fn forget(&mut self) {
        self.drawn = None;
    }

    /// Take the layer off the window from the parent's next commit on, and let its buffers and
    /// canvas go: SCTK destroys a `wl_buffer` once the compositor releases it.
    pub(crate) fn hide(&mut self) {
        self.drawn = None;
        if std::mem::take(&mut self.shown) {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
        }
        self.buffers = [None, None];
        self.pool = None;
        self.size = (0, 0);
        self.canvas = Canvas::new(0, 0);
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::theme::Color;

    #[test]
    fn a_blink_paints_its_part_over_the_last_draw_and_a_canvas_let_go_paints_whole() {
        let at = Rect::new(0, 40, 80, 60);
        let size = (100, 75);
        let part = part_of(Rect::new(11, 51, 3, 9), at, 1.25);
        assert_eq!(part, Rect::new(13, 13, 5, 12), "every device px it touches");
        let mut c = Canvas::new(0, 0);
        let fill = |argb: u32| {
            move |c: &mut Canvas| {
                c.fill_rect(
                    c.bounds(),
                    Color::rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8),
                )
            }
        };
        let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
        let all = Rect::new(0, 0, size.0, size.1);
        assert_eq!(paint(&mut c, size, Some(part), fill(red)), all);
        assert_eq!(paint(&mut c, size, Some(part), fill(blue)), part);
        for (x, y, want) in [(13, 13, blue), (17, 24, blue), (12, 13, red), (18, 24, red)] {
            assert_eq!(c.get(x, y), want, "({x}, {y})");
        }
        assert_eq!(paint(&mut c, size, None, fill(blue)), all);
        assert!(c.pixels.iter().all(|&p| p == blue));

        let was = Drawn {
            at,
            fraction_bits: 1.25f64.to_bits(),
            key: 7,
        };
        assert!(continues(Some(was), Some(Drawn { key: 8, ..was })));
        assert!(!continues(None, None), "a layer without a key draws whole");
        let moved = Rect::new(0, 41, 80, 60);
        assert!(!continues(Some(was), Some(Drawn { at: moved, ..was })));
    }

    #[test]
    fn a_layer_keeps_its_buffer_only_while_shown_with_the_same_rect_scale_and_key() {
        let was = Drawn {
            at: Rect::new(0, 40, 800, 600),
            fraction_bits: 1.5f64.to_bits(),
            key: 7,
        };
        let rows = [
            (true, Some(was), Some(was), true),
            (false, Some(was), Some(was), false),
            (true, Some(was), None, false),
            (true, None, Some(was), false),
            (true, None, None, false),
            (true, Some(was), Some(Drawn { key: 8, ..was }), false),
            (
                true,
                Some(was),
                Some(Drawn {
                    at: Rect::new(0, 40, 800, 601),
                    ..was
                }),
                false,
            ),
            (
                true,
                Some(was),
                Some(Drawn {
                    fraction_bits: 1.25f64.to_bits(),
                    ..was
                }),
                false,
            ),
        ];
        for (i, (shown, drawn, now, kept)) in rows.into_iter().enumerate() {
            assert_eq!(keeps(shown, drawn, now), kept, "row {i}");
        }
    }
}
