use super::{all_pages, pages_at_scale};
use reprisekit::pins;

/// Lists each line that DejaVu Sans cuts or ellipsizes more often than Tahoma, against
/// `tests/pins/text_fit_without_tahoma.txt`.
#[test]
fn every_page_without_tahoma_fits_the_text_it_fits_with_tahoma() {
    let found = pins::unfit_without_tahoma(|| {
        for (name, draw) in all_pages(std::iter::empty()).into_iter().chain(pages_at_scale(2)) {
            draw();
            pins::surface_drawn(name.trim_start_matches("reprisekit-gallery-"));
        }
    });
    let path = reprisekit::crate_dir!().join("tests/pins/text_fit_without_tahoma.txt");
    pins::check_list(&path, &found, "lines DejaVu Sans cuts and Tahoma does not");
}
