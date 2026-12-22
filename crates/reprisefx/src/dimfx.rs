//! A texture and a translucent colour over it in one opaque draw, instead of the texture's and a
//! blended one over it.

use smithay::backend::renderer::Color32F;
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform,
};

use crate::shaders;

#[derive(Clone, Debug)]
pub struct DimFx {
    program: GlesTexProgram,
}

impl DimFx {
    pub fn new(renderer: &mut GlesRenderer) -> Result<DimFx, GlesError> {
        Ok(DimFx {
            program: shaders::compile_dim(renderer)?,
        })
    }

    /// Runs `draw`, whose textures drawn with the default program come out opaque under `over`
    /// (premultiplied).
    pub fn draw_under(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        over: Color32F,
        draw: impl FnOnce(&mut GlesFrame<'_, '_>) -> Result<(), GlesError>,
    ) -> Result<(), GlesError> {
        let over = Uniform::new("over", over.components());
        frame.override_default_tex_program(self.program.clone(), vec![over]);
        let drawn = draw(frame);
        frame.clear_tex_program_override();
        drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::headless;
    use smithay::backend::allocator::Fourcc;
    use smithay::backend::renderer::gles::GlesTexture;
    use smithay::backend::renderer::{Bind, ExportMem, Frame, ImportMem, Offscreen, Renderer};
    use smithay::utils::{Rectangle, Transform};

    const SIZE: (i32, i32) = (256, 1);

    /// `tex` under `over`, in one draw with `fx` or blended in two.
    fn drawn(
        r: &mut GlesRenderer,
        tex: &GlesTexture,
        over: Color32F,
        fx: Option<&DimFx>,
    ) -> Vec<u8> {
        let whole = Rectangle::from_size(SIZE.into());
        let wall = |f: &mut GlesFrame<'_, '_>| {
            let src = Rectangle::from_size((256.0, 1.0).into());
            let d = [whole];
            f.render_texture_from_to(tex, src, whole, &d, &d, Transform::Normal, 1.0, None, &[])
        };
        let mut target: GlesTexture = r.create_buffer(Fourcc::Abgr8888, SIZE.into()).unwrap();
        let mut fb = r.bind(&mut target).unwrap();
        let mut f = r.render(&mut fb, SIZE.into(), Transform::Normal).unwrap();
        match fx {
            Some(fx) => fx.draw_under(&mut f, over, wall).unwrap(),
            None => {
                wall(&mut f).unwrap();
                f.draw_solid(whole, &[whole], over).unwrap();
            }
        }
        let _ = f.finish().unwrap();
        let read = Rectangle::from_size(SIZE.into());
        let m = r.copy_framebuffer(&fb, read, Fourcc::Abgr8888).unwrap();
        r.map_texture(&m).unwrap().to_vec()
    }

    #[test]
    fn every_grey_under_a_colour_is_within_a_level_of_the_colour_blended_over_it() {
        let mut r = match headless::renderer() {
            Ok(r) => r,
            Err(e) => return reprisekit::pins::skipped(&e),
        };
        let fx = DimFx::new(&mut r).unwrap();
        let bytes: Vec<u8> = (0..=255u8)
            .flat_map(|v| [v, 255 - v, v.wrapping_mul(7), 255])
            .collect();
        let tex = r
            .import_memory(&bytes, Fourcc::Abgr8888, SIZE.into(), false)
            .unwrap();
        for k in 0..=100 {
            let a = k as f32 / 100.0;
            for over in [[0.0, 0.0, 0.0, a], [0.5 * a, 0.25 * a, a, a]] {
                let over = Color32F::from(over);
                let one = drawn(&mut r, &tex, over, Some(&fx));
                let two = drawn(&mut r, &tex, over, None);
                for (one, two) in one.into_iter().zip(two) {
                    assert!(one.abs_diff(two) <= 1, "{over:?}: {one}, blended {two}");
                }
            }
        }
    }
}
