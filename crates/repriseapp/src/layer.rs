//! A window's layer ([`Extended::layer`](crate::Extended::layer)): a subsurface under the window at
//! the output's own pixels, which the compositor does not resample at a fractional scale. The
//! window's canvas leaves its rect clear, so the window's own tips and bars still draw over it.

use crate::draw::{copy_pixels, ready_buffer};
use crate::motion::redraw_in;
use crate::runloop::NoEvents;
use crate::shmpool;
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
    /// Held only while the program's draws keep changing it.
    canvas: Canvas,
    shown: bool,
    /// What the shown buffer was drawn for; None draws again.
    drawn: Option<Drawn>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    at: Rect,
    fraction_bits: u64,
    key: u64,
}

/// The buffer shown was drawn for the same rect, scale and key.
fn keeps(shown: bool, drawn: Option<Drawn>, now: Option<Drawn>) -> bool {
    shown && now.is_some() && drawn == now
}

fn continues(drawn: Option<Drawn>, now: Option<Drawn>) -> bool {
    let place = |d: Drawn| (d.at, d.fraction_bits);
    drawn.is_some() && drawn.map(place) == now.map(place)
}

/// What of a layer at `at` may differ from its last draw when `areas` of the window alone changed,
/// in device px of the layer.
pub(crate) fn parts_in(areas: &[Rect], at: Rect, fraction: f64) -> Vec<Rect> {
    let inside = areas.iter().map(|a| a.intersect(&at)).filter(|a| !a.is_empty());
    inside.map(|a| part_of(a, at, fraction)).collect()
}

/// In device px of the layer. Its place and size are each rounded, so its last px can lie past
/// the scaled edge.
fn part_of(r: Rect, at: Rect, fraction: f64) -> Rect {
    let px = |v: i32| f64::from(v) * fraction;
    let origin = at.scaled_by(fraction);
    let (x, y) = (px(r.x).floor() as i32, px(r.y).floor() as i32);
    let (right, bottom) = (px(r.right()).floor() as i32 + 1, px(r.bottom()).floor() as i32 + 1);
    let part = Rect::new(x - origin.x, y - origin.y, right - x, bottom - y);
    part.intersect(&Rect::new(0, 0, origin.width, origin.height))
}

/// `parts` alone over what `c` holds, or all when it holds no draw of `size`. Returns what was
/// painted.
pub(crate) fn paint(
    c: &mut Canvas,
    size: (i32, i32),
    parts: Option<Vec<Rect>>,
    mut draw: impl FnMut(&mut Canvas),
) -> Vec<Rect> {
    let holds = (c.width as i32, c.height as i32) == size;
    if let Some(parts) = parts.filter(|_| holds) {
        parts.iter().for_each(|&part| redraw_in(c, part, &mut draw));
        return parts;
    }
    if holds {
        c.pixels.fill(0);
    } else {
        *c = Canvas::new(size.0 as u32, size.1 as u32);
    }
    draw(c);
    vec![c.bounds()]
}

impl Layer {
    /// Takes no input: the pointer goes through it to the window.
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

    /// Shows what `draw` puts on a clear canvas from the parent's next commit on. The `key` of the
    /// last draw keeps its buffer; with `areas`, those parts of the window alone are drawn over it.
    pub(crate) fn show(
        &mut self,
        shm: &Shm,
        at: Rect,
        fraction: f64,
        key: Option<u64>,
        areas: Option<&[Rect]>,
        draw: impl FnMut(&mut Canvas),
    ) -> Result<(), String> {
        let drawn = key.map(|key| Drawn { at, fraction_bits: fraction.to_bits(), key });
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
        let parts = areas
            .filter(|_| self.shown && continues(self.drawn, drawn))
            .map(|areas| parts_in(areas, at, fraction));
        let damage = paint(&mut self.canvas, size, parts, draw);
        let pool = self.pool.as_mut().expect("ready_buffer made the pool");
        let buffer = self.buffers[k].as_ref().expect("ready_buffer made it");
        let px = pool.canvas(buffer).expect("a released buffer");
        copy_pixels(px, &self.canvas.pixels);
        self.subsurface.set_position(at.x, at.y);
        self.viewport.set_destination(at.width, at.height);
        buffer.attach_to(&self.surface).map_err(|e| format!("layer attach: {e}"))?;
        for r in damage {
            self.surface.damage_buffer(r.x, r.y, r.width, r.height);
        }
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

    /// What it shows stays: the next draw is whole.
    pub(crate) fn give_back(&mut self) {
        self.canvas = Canvas::new(0, 0);
        shmpool::give_back(&mut self.pool, &mut self.buffers);
    }

    /// From the parent's next commit on. SCTK destroys a `wl_buffer` once the compositor releases
    /// it.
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
    use reprisekit::theme::packed;

    #[test]
    fn a_blink_paints_its_part_over_the_last_draw_and_a_canvas_let_go_paints_whole() {
        let at = Rect::new(0, 40, 80, 60);
        let size = (100, 75);
        let part = part_of(Rect::new(11, 51, 3, 9), at, 1.25);
        assert_eq!(part, Rect::new(13, 13, 5, 13), "every device px it touches");
        let odd = Rect::new(0, 31, 100, 647);
        assert_eq!(part_of(odd, odd, 1.5), Rect::new(0, 0, 150, 971), "its last row too");
        let (below, field) = (Rect::new(0, 100, 80, 20), Rect::new(-4, 30, 24, 30));
        let corner = Rect::new(70, 90, 20, 20);
        let parts = [Rect::new(0, 0, 26, 26), Rect::new(87, 62, 13, 13)];
        assert_eq!(parts_in(&[below, field, corner], at, 1.25), parts);
        let mut c = Canvas::new(0, 0);
        let fill = |argb: u32| move |c: &mut Canvas| c.fill_rect(c.bounds(), packed(argb));
        let (red, blue) = (0xFFFF_0000, 0xFF00_00FF);
        let all = Rect::new(0, 0, size.0, size.1);
        assert_eq!(paint(&mut c, size, Some(vec![part]), fill(red)), [all]);
        assert_eq!(paint(&mut c, size, Some(vec![part]), fill(blue)), [part]);
        for (x, y, want) in [(13, 13, blue), (17, 24, blue), (12, 13, red), (18, 24, red)] {
            assert_eq!(c.get(x, y), want, "({x}, {y})");
        }
        assert_eq!(paint(&mut c, size, None, fill(blue)), [all]);
        assert!(c.pixels.iter().all(|&p| p == blue));

        let was = Drawn { at, fraction_bits: 1.25f64.to_bits(), key: 7 };
        assert!(continues(Some(was), Some(Drawn { key: 8, ..was })));
        assert!(!continues(None, None), "a layer without a key draws whole");
        let moved = Rect::new(0, 41, 80, 60);
        assert!(!continues(Some(was), Some(Drawn { at: moved, ..was })));
    }

    #[test]
    fn a_layer_keeps_its_buffer_only_while_shown_with_the_same_rect_scale_and_key() {
        let was = Drawn { at: Rect::new(0, 40, 800, 600), fraction_bits: 1.5f64.to_bits(), key: 7 };
        let rows = [
            (true, Some(was), Some(was), true),
            (false, Some(was), Some(was), false),
            (true, Some(was), None, false),
            (true, None, Some(was), false),
            (true, None, None, false),
            (true, Some(was), Some(Drawn { key: 8, ..was }), false),
            (true, Some(was), Some(Drawn { at: Rect::new(0, 40, 800, 601), ..was }), false),
            (true, Some(was), Some(Drawn { fraction_bits: 1.25f64.to_bits(), ..was }), false),
        ];
        for (i, (shown, drawn, now, kept)) in rows.into_iter().enumerate() {
            assert_eq!(keeps(shown, drawn, now), kept, "row {i}");
        }
    }
}
