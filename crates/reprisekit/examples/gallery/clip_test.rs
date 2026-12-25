use super::{Page, all_pages, interfaces, pages_at_text_size};
use reprisekit::pins;
use std::collections::BTreeMap;

/// Pinned at 200% text beside the pages of `GROWN`: the controls that no other pin draws grown.
const PINNED: [&str; 7] = [
    "reprisekit-gallery",
    "glass-panes",
    "overview",
    "tray-customize",
    "volume-popup",
    "volume-popup-blue",
    "volume-popup-glass",
];

/// Checked against `tests/pins/text_clip_200.txt`: a line that newly clips fails, and so does a
/// listed one that no longer does. `REPRISE_BLESS` rewrites the list.
#[test]
fn every_page_at_200_percent_text_cuts_no_line_beyond_the_listed_ones() {
    pins::fonts();
    let mut cut: BTreeMap<String, (u32, String)> = BTreeMap::new();
    let mut drawn = Vec::new();
    let mut draw_all = |pages: Vec<Page>| {
        for (name, draw) in pages {
            let canvas = draw();
            let page = name.trim_start_matches("reprisekit-gallery-");
            if page.ends_with("-200") || PINNED.contains(&page) {
                drawn.push((page.to_string(), pins::fnv(&canvas)));
            }
            for c in pins::take_clipped() {
                let r = c.rect;
                let at = format!(
                    "{} px in {}x{} at ({}, {}): {} px cut above or below, {} beside",
                    c.px, r.width, r.height, r.x, r.y, c.rows, c.cols
                );
                cut.entry(format!("{page}.png {:?}", c.text)).or_insert((0, at)).0 += 1;
            }
        }
    };
    pins::clipped_ink(|| {
        interfaces::set_text_size(200);
        draw_all(all_pages(std::iter::empty()));
        interfaces::set_text_size(100);
        draw_all(pages_at_text_size(200));
    });
    let pins = reprisekit::crate_dir!().join("tests/pins");
    let found: Vec<_> = cut.into_iter().map(|(key, (n, at))| (format!("{key} x{n}"), at)).collect();
    let what = "lines whose rect cuts their ink at 200% text";
    pins::check_list(&pins.join("text_clip_200.txt"), &found, what);
    pins::check_file(&pins.join("gallery_text_200.txt"), &drawn);
}
