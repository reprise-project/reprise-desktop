use reprisekit::icontheme::{png_to_canvas, png_to_canvas_resampled};
use reprisekit::raster::{Canvas, to_png};

#[path = "../../reprisefs/tests/alloc/counting.rs"]
mod counting;
use counting::{Counting, peak_of};

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
fn a_4096_px_png_shrunk_to_48_holds_a_few_rows_and_not_the_whole_picture() {
    let png = {
        let mut c = Canvas::new(4096, 4096);
        c.pixels.fill(0xFF33_6699);
        to_png(&c)
    };
    let (whole, a) = peak_of(|| png_to_canvas(&png, 4096).unwrap().resample_box(48, 48));
    let (rows, b) = peak_of(|| png_to_canvas_resampled(&png, 4096, |_, _| (48, 48)).unwrap());
    eprintln!("peak live bytes: whole decode {whole}, row decode {rows}");
    assert!(a.pixels == b.pixels, "both give the same picture");
    assert!(whole > 64 << 20, "a whole decode holds over 64 MiB, got {whole}");
    assert!(rows < 4 << 20, "a row decode holds under 4 MiB, got {rows}");
}
