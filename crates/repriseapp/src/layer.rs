//! A window's layer ([`Extended::layer`](crate::Extended::layer)): a subsurface under the window
//! at the output's own pixels. At a fractional scale the window's canvas is drawn at the next
//! whole scale and resampled by the compositor; a picture shown in the layer is not. The layer
//! sits below the window, whose canvas leaves its rect clear, so the window's own tips and bars
//! still draw over it.

use crate::draw::{copy_pixels, ready_buffer};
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
    /// it: nothing is drawn or committed.
    pub(crate) fn show(
        &mut self,
        shm: &Shm,
        at: Rect,
        fraction: f64,
        key: Option<u64>,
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
        let c = &mut self.canvas;
        if (c.width as i32, c.height as i32) == size {
            c.pixels.fill(0);
        } else {
            *c = Canvas::new(size.0 as u32, size.1 as u32);
        }
        draw(c);
        let pool = self.pool.as_mut().expect("ready_buffer made the pool");
        let buffer = self.buffers[k].as_ref().expect("ready_buffer made it");
        copy_pixels(pool.canvas(buffer).expect("a released buffer"), &c.pixels);
        self.subsurface.set_position(at.x, at.y);
        self.viewport.set_destination(at.width, at.height);
        buffer
            .attach_to(&self.surface)
            .map_err(|e| format!("layer attach: {e}"))?;
        self.surface.damage_buffer(0, 0, size.0, size.1);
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

    #[test]
    fn a_layer_on_a_half_device_px_keeps_its_size_at_1_5() {
        for y in 0..4 {
            let r = Rect::new(1, y, 213, 213).scaled_by(1.5);
            assert_eq!((r.width, r.height), (320, 320), "a layer at logical y {y}");
        }
        assert_eq!(
            Rect::new(1, 3, 10, 10).scaled_by(1.5),
            Rect::new(2, 5, 15, 15)
        );
    }
}
