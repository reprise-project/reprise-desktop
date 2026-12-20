use reprisekit::colorfilter::Matrix;
use reprisescene::{BufferId, View};
use smithay::backend::renderer::element::texture::TextureRenderElement;
use smithay::backend::renderer::element::{Id, Kind};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{Renderer, Texture};
use smithay::output::Output;
use smithay::utils::{Rectangle, Transform};

use crate::compositor::State;
use crate::offscreen::{Target, physical_size};
use crate::raster::{Canvas, Rect};

impl State {
    fn render_area(&mut self, area: Rect, scale: f64) -> Option<Target> {
        if area.is_empty() {
            return None;
        }
        // The glass draws for the screen the area is mostly on.
        let output = self.output_at(
            f64::from(area.x + area.width / 2),
            f64::from(area.y + area.height / 2),
        );
        let quality = crate::glass::quality(&self.interaction, &self.config.glass);
        let whole = output.as_ref().filter(|o| {
            self.layout_box(Some(o)) == area && o.current_scale().fractional_scale() == scale
        });
        let whole = whole.cloned();
        let wanted = crate::glass::wanted(&self.config);
        let State {
            backend,
            scene,
            glass,
            config,
            ..
        } = self;
        let renderer = &mut backend.as_mut()?.renderer;
        (crate::gpufence::ready(renderer))
            .map_err(|e| log::warn!("snapshot: {e}"))
            .ok()?;
        let clear = crate::render::clear_color(&config.theme.colors);
        if let Some(o) = &output {
            glass.begin(o, config.glass, quality, crate::glass::Hold::No);
        }
        if let Some(o) = &whole {
            glass.update_backdrop(renderer, scene, o, clear, wanted);
        }
        let view = View::new(
            Rectangle::new((area.x, area.y).into(), (area.width, area.height).into()),
            scale,
        );
        let elements = scene.render_elements(renderer, &view);
        let size = physical_size((area.width, area.height).into(), scale);
        let rendered = Target::new(renderer, size, scale).and_then(|t| {
            let mut t = t.clear_to(clear);
            t.render(renderer, &elements).map(|_| t)
        });
        rendered.map_err(|e| log::warn!("snapshot: {e}")).ok()
    }

    /// A still of each of `outputs` for Reprise's own screenshots and colour picker: no
    /// notification balloons, and debug panels only with `[debug] overlay_in_captures`.
    pub fn own_stills(&mut self, outputs: &[Output]) -> Vec<Option<Canvas>> {
        let shown = self.config.debug.overlay_in_captures;
        crate::notifyview::without_balloons(self, |s| {
            s.without_debug_panels(shown, |s| {
                outputs.iter().map(|o| s.output_still(o)).collect()
            })
        })
    }

    pub fn output_still(&mut self, output: &Output) -> Option<Canvas> {
        let area = self.layout_box(Some(output));
        let scale = output.current_scale().fractional_scale();
        let mut target = self.render_area(area, scale)?;
        let renderer = &mut self.backend.as_mut()?.renderer;
        target
            .read(renderer)
            .map_err(|e| log::warn!("snapshot: could not read the still back: {e}"))
            .ok()
    }

    /// Show `output` in grey on scene buffer `node`, rendered and greyed on the GPU. Without the
    /// colour program the still shows as drawn, so the screen still freezes.
    pub fn show_grey_still(&mut self, output: &Output, node: BufferId) -> bool {
        let area = self.layout_box(Some(output));
        let scale = output.current_scale().fractional_scale();
        let Some(still) = self.render_area(area, scale) else {
            return false;
        };
        let State {
            backend,
            magnifier,
            scene,
            ..
        } = self;
        let Some(renderer) = backend.as_mut().map(|b| &mut b.renderer) else {
            return false;
        };
        let fx = magnifier.color_fx(renderer);
        let shown = grey_or_as_drawn(renderer, fx.as_ref(), still);
        scene.buffer_set_texture(node, renderer, shown);
        true
    }

    pub fn render_region(
        &mut self,
        at: (i32, i32),
        w: i32,
        h: i32,
        scale: f64,
    ) -> Option<GlesTexture> {
        self.render_area(Rect::new(at.0, at.1, w, h), scale)
            .map(Target::into_texture)
    }
}

/// Rec. 601 luma into every channel.
const GREY: Matrix = Matrix {
    rows: [[0.299, 0.587, 0.114, 0.0]; 3],
    linear: false,
};

/// `still` greyed through `fx`, or as drawn when there is no `fx` or the grey pass fails.
fn grey_or_as_drawn(
    renderer: &mut GlesRenderer,
    fx: Option<&reprisefx::ColorFx>,
    still: Target,
) -> GlesTexture {
    if let Some(fx) = fx {
        match grey(renderer, fx, still.texture()) {
            Ok(t) => return t,
            Err(e) => log::warn!("snapshot: could not grey the still: {e}"),
        }
    }
    still.into_texture()
}

/// `still` drawn through [`GREY`] into a new texture of its size, on the GPU.
fn grey(
    renderer: &mut GlesRenderer,
    fx: &reprisefx::ColorFx,
    still: &GlesTexture,
) -> Result<GlesTexture, String> {
    let size = still.size();
    let element = TextureRenderElement::from_static_texture(
        Id::new(),
        renderer.context_id(),
        (0.0, 0.0),
        still.clone(),
        1,
        Transform::Normal,
        None,
        None,
        None,
        None,
        Kind::Unspecified,
    );
    let element = fx.element(element, still.clone(), &GREY);
    let mut target = Target::new(renderer, (size.w, size.h).into(), 1.0)?;
    target.render(renderer, &[element])?;
    Ok(target.into_texture())
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::backend::renderer::element::solid::SolidColorRenderElement;
    use smithay::backend::renderer::utils::CommitCounter;

    const BLUE: [f32; 4] = [
        0x3a as f32 / 255.0,
        0x6e as f32 / 255.0,
        0xa5 as f32 / 255.0,
        1.0,
    ];

    /// A 2x1 still: a blue pixel, then a red one.
    fn still(r: &mut GlesRenderer) -> Target {
        let solid = |x: i32, colour: [f32; 4]| {
            SolidColorRenderElement::new(
                Id::new(),
                Rectangle::new((x, 0).into(), (1, 1).into()),
                CommitCounter::default(),
                colour,
                Kind::Unspecified,
            )
        };
        let mut still = Target::new(r, (2, 1).into(), 1.0).unwrap();
        (still.render(r, &[solid(0, BLUE), solid(1, [1.0, 0.0, 0.0, 1.0])])).unwrap();
        still
    }

    fn assert_pixels(r: &mut GlesRenderer, texture: GlesTexture, want: [u32; 2]) {
        let mut back = Target::new(r, (2, 1).into(), 1.0).unwrap();
        let element = TextureRenderElement::from_static_texture(
            Id::new(),
            r.context_id(),
            (0.0, 0.0),
            texture,
            1,
            Transform::Normal,
            None,
            None,
            None,
            None,
            Kind::Unspecified,
        );
        back.render(r, &[element]).unwrap();
        let px = back.read(r).unwrap().pixels;
        for (got, want) in px.into_iter().zip(want) {
            let ch = |v: u32, s: u32| ((v >> s) & 0xff) as i32;
            let off = [24, 16, 8, 0].map(|s| (ch(got, s) - ch(want, s)).abs());
            assert!(off.iter().all(|&o| o <= 1), "{got:08x} is {want:08x}");
        }
    }

    #[test]
    fn grey_takes_the_luma_of_each_pixel() {
        let mut r = match reprisefx::headless::renderer() {
            Ok(r) => r,
            Err(e) => return reprisekit::pins::skipped(&e),
        };
        let still = still(&mut r);
        let fx = reprisefx::ColorFx::new(&mut r).unwrap();
        let grey = grey_or_as_drawn(&mut r, Some(&fx), still);
        assert_pixels(&mut r, grey, [0xff64_6464, 0xff4c_4c4c]);
    }

    #[test]
    fn without_the_colour_program_the_still_shows_as_drawn() {
        let mut r = match reprisefx::headless::renderer() {
            Ok(r) => r,
            Err(e) => return reprisekit::pins::skipped(&e),
        };
        let still = still(&mut r);
        let shown = grey_or_as_drawn(&mut r, None, still);
        assert_pixels(&mut r, shown, [0xff3a_6ea5, 0xffff_0000]);
    }
}
