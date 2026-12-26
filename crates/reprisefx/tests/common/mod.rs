#![allow(dead_code)]

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::RenderElement;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{Bind, ExportMem, ImportMem, Offscreen};
use smithay::utils::{Physical, Rectangle, Size, Transform};

pub fn picture(
    r: &mut GlesRenderer,
    w: i32,
    h: i32,
    f: impl Fn(i32, i32) -> [u8; 3],
) -> GlesTexture {
    let mut bytes = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let [cr, cg, cb] = f(x, y);
            bytes.extend_from_slice(&[cr, cg, cb, 255]);
        }
    }
    r.import_memory(&bytes, Fourcc::Abgr8888, (w, h).into(), false).expect("the picture uploads")
}

/// `el` on black on an output turned by `t`, read back upright, row by row.
pub fn shoot(
    r: &mut GlesRenderer,
    el: impl RenderElement<GlesRenderer>,
    w: i32,
    h: i32,
    t: Transform,
) -> Vec<[u8; 3]> {
    let mode = t.transform_size(Size::<i32, Physical>::from((w, h)));
    let mut target: GlesTexture =
        r.create_buffer(Fourcc::Abgr8888, (mode.w, mode.h).into()).unwrap();
    let mut tracker = OutputDamageTracker::new(mode, 1.0, t);
    let mut fb = r.bind(&mut target).unwrap();
    tracker.render_output(r, &mut fb, 0, &[el], [0.0, 0.0, 0.0, 1.0]).unwrap();
    let whole = Rectangle::from_size((mode.w, mode.h).into());
    let m = r.copy_framebuffer(&fb, whole, Fourcc::Abgr8888).unwrap();
    drop(fb);
    let px = r.map_texture(&m).unwrap().as_chunks::<4>().0;
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (mx, my) = match t {
                Transform::Normal => (x, y),
                // Turned a quarter, the target is h x w and upright
                // (x, y) lies at column y, row w - 1 - x.
                Transform::_90 => (y, w - 1 - x),
                _ => unimplemented!("shoot reads Normal and _90"),
            };
            let [r, g, b, _] = px[(my * mode.w + mx) as usize];
            [r, g, b]
        })
        .collect()
}
