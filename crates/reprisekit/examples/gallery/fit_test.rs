use super::{all_pages, pages_at_scale};
use reprisekit::pins;
use reprisekit::text::TextRenderer;
use reprisekit::theme::FontConfig;
use std::sync::Mutex;

#[test]
fn every_page_pins_and_without_tahoma_fits_the_text_it_fits_with_tahoma() {
    let drawn = Mutex::new(Vec::new());
    let found = pins::unfit_without_tahoma(|| {
        let tahoma = TextRenderer::load(&FontConfig::default()).has_face("Tahoma");
        for (scale, pages) in [(1, all_pages(std::iter::empty())), (2, pages_at_scale(2))] {
            for (name, draw) in pages {
                let page = draw();
                let name = name.trim_start_matches("reprisekit-gallery-");
                pins::surface_drawn(name);
                // Each part on the parts pages has a pin of its own.
                if tahoma && !name.starts_with("parts-") {
                    let key = format!("{}@{scale}", name.trim_end_matches("@2"));
                    drawn.lock().unwrap().push((key, pins::fnv(&page)));
                }
            }
        }
    });
    let pins = reprisekit::crate_dir!().join("tests/pins");
    let what = "lines DejaVu Sans cuts and Tahoma does not";
    pins::check_list(&pins.join("text_fit_without_tahoma.txt"), &found, what);
    pins::check_file(&pins.join("gallery.txt"), &drawn.into_inner().unwrap());
}
