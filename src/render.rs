//! What an output shows, as Smithay render elements front to back: the pointer, then the scene from
//! its top. The same list renders to the screen (`backend`) and into capture buffers (`capture`).

use reprisebus::mutex::lock;
use std::sync::Mutex;

use reprisekit::icon::{DRM_FORMAT_ARGB8888, convert};
use smithay::{
    backend::renderer::{
        Color32F,
        element::{
            Element as _, Kind, RenderElement as _, UnderlyingStorage,
            memory::MemoryRenderBufferRenderElement,
            render_elements,
            surface::WaylandSurfaceRenderElement,
            texture::TextureRenderElement,
            utils::{RelocateRenderElement, RescaleRenderElement},
        },
        gles::{GlesRenderer, GlesTexture},
    },
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    output::Output,
    utils::{Logical, Physical, Point, Scale, Transform},
    wayland::compositor::with_states,
};

use crate::{compositor::DeskScene, cursor::Cursors};

render_elements! {
    pub OutputElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Grown=RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
    Resized=RescaleRenderElement<MemoryRenderBufferRenderElement<GlesRenderer>>,
    Scene=RelocateRenderElement<reprisescene::SceneElement<GlesRenderer>>,
    Dimmed=RelocateRenderElement<crate::dimfold::Dimmed>,
    Tint=crate::nightlight::tint::TintElement,
    Zoom=TextureRenderElement<GlesTexture>,
    Filtered=reprisefx::ColorElement,
    Border=smithay::backend::renderer::element::solid::SolidColorRenderElement,
}

pub struct Parts<'a> {
    pub scene: &'a DeskScene,
    pub cursor: &'a CursorImageStatus,
    pub cursors: &'a mut Cursors,
    pub pointer: Point<f64, Logical>,
    /// The screen's surfaces are offered to its overlay planes (`View::scanout`).
    pub scanout: bool,
    /// Empty but for the screen's own frames.
    pub marks: &'a [reprisescene::Mark],
}

pub fn clear_color(colors: &reprisekit::theme::ColorScheme) -> Color32F {
    let c = colors.background;
    Color32F::new(f32::from(c.r) / 255.0, f32::from(c.g) / 255.0, f32::from(c.b) / 255.0, 1.0)
}

/// Front to back. `origin` (physical pixels from the output's top-left) lands at 0,0: zero for the
/// whole output, a region's corner for a region capture.
pub fn output_elements(
    renderer: &mut GlesRenderer,
    scene: Parts<'_>,
    output: &Output,
    origin: Point<i32, Physical>,
    with_cursor: bool,
) -> Vec<OutputElement> {
    let mut out: Vec<OutputElement> = (crate::nightlight::tint::element(output, origin)
        .map(OutputElement::Tint))
    .into_iter()
    .collect();
    out.extend(untinted_elements(renderer, scene, output, origin, with_cursor));
    out
}

/// Without the night light pass, for a copy that draws its own.
pub fn untinted_elements(
    renderer: &mut GlesRenderer,
    mut scene: Parts<'_>,
    output: &Output,
    origin: Point<i32, Physical>,
    with_cursor: bool,
) -> Vec<OutputElement> {
    let geo = reprisescene::output_rect(output);
    let scale = Scale::from(output.current_scale().fractional_scale());
    let at = |p: Point<f64, Logical>| (p - geo.loc.to_f64()).to_physical(scale) - origin.to_f64();
    let mut out = Vec::new();

    if with_cursor && geo.to_f64().contains(scene.pointer) {
        let pointer = at(scene.pointer);
        cursor_elements(renderer, &mut scene, scale, pointer, &mut out);
    }

    let shift = Point::default() - origin;
    let view = reprisescene::View { scanout: scene.scanout, ..reprisescene::View::of(output) };
    let elements = scene.scene.marked_elements(renderer, &view, scene.marks);
    out.extend(crate::dimfold::placed(renderer, elements, &view, shift));
    out
}

pub fn cursor_image(
    renderer: &mut GlesRenderer,
    mut parts: Parts<'_>,
    scale: Scale<f64>,
) -> (Vec<OutputElement>, Point<i32, Physical>) {
    let mut out = Vec::new();
    let hotspot = cursor_elements(renderer, &mut parts, scale, Point::default(), &mut out);
    let mut placed = Vec::new();
    cursor_elements(renderer, &mut parts, scale, hotspot.to_f64(), &mut placed);
    (placed, hotspot)
}

pub fn pointer_elements(
    renderer: &mut GlesRenderer,
    mut parts: Parts<'_>,
    output: &Output,
    at: Point<f64, Logical>,
) -> Vec<OutputElement> {
    let scale = Scale::from(output.current_scale().fractional_scale());
    let mut out = Vec::new();
    cursor_elements(renderer, &mut parts, scale, at.to_physical(scale), &mut out);
    out
}

/// The largest side of a cursor plane.
const PLANE: f64 = 256.0;

/// `element` from a copy of its image that is as large as it shows: the cursor plane takes no image
/// that it would have to scale. None when it has that size, or no pixels to read.
fn unscaled(
    renderer: &mut GlesRenderer,
    cursors: &mut Cursors,
    element: &OutputElement,
    scale: Scale<f64>,
) -> Option<OutputElement> {
    let (src, shown) = (element.src().size, element.geometry(scale));
    let (w, h) = (f64::from(shown.size.w), f64::from(shown.size.h));
    if (src.w, src.h) == (w, h) || ![w, h].iter().all(|side| (1.0..=PLANE).contains(side)) {
        return None;
    }
    let of = (element.id().clone(), element.current_commit());
    let buffer = cursors.resized(of, (shown.size.w, shown.size.h), || {
        let image = match element.underlying_storage(renderer)? {
            UnderlyingStorage::Wayland(buffer) => crate::icon::from_shm(buffer)?,
            UnderlyingStorage::Memory(m) => {
                let (size, stride) = (m.size(), m.stride() as usize);
                convert(m, size.w as usize, size.h as usize, stride, DRM_FORMAT_ARGB8888)?
            }
            UnderlyingStorage::SolidColor(_) => return None,
        };
        let whole = (f64::from(image.width), f64::from(image.height)) == (src.w, src.h);
        (whole && element.transform() == Transform::Normal).then_some(image)
    })?;
    let (at, alpha) = (shown.loc.to_f64(), Some(element.alpha()));
    let copy = MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        at,
        &buffer,
        alpha,
        None,
        None,
        Kind::Cursor,
    );
    // The element counts the buffer's pixels as logical ones.
    let device = 1.0 / scale.x;
    Some(RescaleRenderElement::from_element(copy.ok()?, shown.loc, device).into())
}

/// `out` holds nothing yet.
fn cursor_elements(
    renderer: &mut GlesRenderer,
    scene: &mut Parts<'_>,
    scale: Scale<f64>,
    pointer: Point<f64, Physical>,
    out: &mut Vec<OutputElement>,
) -> Point<i32, Physical> {
    let status: &CursorImageStatus = scene.cursor;
    let hotspot = match status {
        CursorImageStatus::Hidden => Point::default(),
        CursorImageStatus::Surface(surface) => {
            let hotspot = with_states(surface, |s| {
                s.data_map
                    .get::<Mutex<CursorImageAttributes>>()
                    .map(|a| lock(a).exact_hotspot)
                    .unwrap_or_default()
            });
            let grow = crate::xwayland::cursor_scale(surface);
            let hotspot = (hotspot.upscale(grow)).to_physical(scale).to_i32_round();
            let origin = cursor_origin(pointer, hotspot);
            let elements =
                reprisescene::surface_elements(renderer, surface, origin, scale, 1.0, Kind::Cursor);
            out.extend(elements.into_iter().map(|e| match grow {
                1.0 => OutputElement::Surface(e),
                _ => OutputElement::Grown(RescaleRenderElement::from_element(e, origin, grow)),
            }));
            hotspot
        }
        CursorImageStatus::Named(icon) => {
            // The theme image is drawn at the output's scale rounded up and
            // shrunk to it, so a fractional output gets a sharp pointer.
            let int_scale = scale.x.ceil() as i32;
            let name = scene.cursors.drag.unwrap_or(icon.name());
            let image = scene.cursors.get(name, int_scale);
            let hotspot = image.hotspot.to_f64().to_physical(scale).to_i32_round();
            match MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                cursor_origin(pointer, hotspot).to_f64(),
                &image.buffer,
                None,
                None,
                None,
                Kind::Cursor,
            ) {
                Ok(e) => out.push(OutputElement::Memory(e)),
                Err(e) => log::warn!("cursor upload: {e}"),
            }
            hotspot
        }
    };
    if let [element] = out.as_mut_slice()
        && let Some(copy) = unscaled(renderer, scene.cursors, element, scale)
    {
        *element = copy;
    }
    hotspot
}

/// The hotspot lands on the device pixel under `pointer`, the one the client under it is sent.
fn cursor_origin(
    pointer: Point<f64, Physical>,
    hotspot: Point<i32, Physical>,
) -> Point<i32, Physical> {
    pointer.to_i32_floor() - hotspot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_s_hotspot_lands_on_the_device_pixel_under_the_pointer() {
        let pointer = Point::<f64, Logical>::from((61.0, 40.0)).to_physical(Scale::from(1.5));
        let hotspot = Point::from((6, 6));
        assert_eq!(cursor_origin(pointer, hotspot) + hotspot, Point::from((91, 60)));
    }
}
