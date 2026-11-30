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
    shown: bool,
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
            shown: false,
        }
    }

    /// Show `c` at logical rect `at` of the window, from the parent's next commit on. `c` is
    /// `at`'s [`Rect::scaled_by`] at the output's scale, so the compositor maps it pixel for pixel.
    pub(crate) fn show(&mut self, shm: &Shm, at: Rect, c: &Canvas) -> Result<(), String> {
        let size = (c.width as i32, c.height as i32);
        if self.size != size {
            self.buffers = [None, None];
            self.pool = None;
            self.size = size;
        }
        let k = ready_buffer(&mut self.pool, &mut self.buffers, self.attached, shm, size)?;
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
        Ok(())
    }

    /// Take the layer off the window from the parent's next commit on, and let its buffers go:
    /// SCTK destroys a `wl_buffer` once the compositor releases it.
    pub(crate) fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            self.buffers = [None, None];
            self.pool = None;
            self.size = (0, 0);
        }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }
}
