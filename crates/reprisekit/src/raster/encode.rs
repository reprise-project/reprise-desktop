use super::Canvas;

/// An opaque RGB PNG under the workspace's `target/`, its path printed: for the preview tests and
/// the gallery.
pub fn write_preview(canvas: &Canvas, name: &str) {
    let manifest = crate::pins::crate_dir(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .ancestors()
        .find(|p| p.join("target").is_dir())
        .unwrap_or(&manifest);
    let path = root.join("target").join(name);
    crate::textlog::page(name);
    std::fs::write(&path, to_png(canvas)).unwrap();
    eprintln!("wrote {}", path.display());
}

/// An opaque RGB PNG at the device size. Fast compression: a screen-sized canvas encodes on the
/// compositor's loop.
pub fn to_png(canvas: &Canvas) -> Vec<u8> {
    png_bytes(canvas, png::ColorType::Rgb, &opaque_rgb(canvas))
}

/// RGBA with straight alpha when any px is not opaque.
pub fn to_png_with_alpha(canvas: &Canvas) -> Vec<u8> {
    if is_opaque(canvas) {
        return to_png(canvas);
    }
    png_bytes(canvas, png::ColorType::Rgba, &straight_rgba(canvas))
}

pub fn is_opaque(canvas: &Canvas) -> bool {
    canvas.pixels.iter().all(|p| p >> 24 == 0xFF)
}

/// Alpha is dropped.
pub fn opaque_rgb(canvas: &Canvas) -> Vec<u8> {
    (canvas.pixels.iter())
        .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
        .collect()
}

/// Red, green, blue and straight alpha bytes.
pub fn straight_rgba(canvas: &Canvas) -> Vec<u8> {
    (canvas.pixels.iter())
        .flat_map(|&p| {
            let a = p >> 24;
            let un = |c: u32| match a {
                0 => 0,
                _ => ((c * 255 + a / 2) / a).min(255) as u8,
            };
            [
                un((p >> 16) & 0xFF),
                un((p >> 8) & 0xFF),
                un(p & 0xFF),
                a as u8,
            ]
        })
        .collect()
}

fn png_bytes(canvas: &Canvas, color: png::ColorType, data: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (w, h) = canvas.device_size();
    let mut enc = png::Encoder::new(&mut bytes, w, h);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    // Writing into a Vec only fails on a size png rejects, which a canvas never has.
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(data).expect("png data");
    w.finish().expect("png end");
    bytes
}
