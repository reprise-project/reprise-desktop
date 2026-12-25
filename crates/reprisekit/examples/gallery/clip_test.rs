use super::{collect_pages, interfaces, write_pages, write_text_size};
use reprisekit::pins::{self, Cut};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Checked against `tests/pins/text_clip_200.txt`: a line that newly clips fails, and so does a
/// listed one that no longer does. `REPRISE_BLESS` rewrites the list.
#[test]
fn every_page_at_200_percent_text_cuts_no_line_beyond_the_listed_ones() {
    pins::fonts();
    let cut: Rc<RefCell<Vec<(String, Cut)>>> = Rc::default();
    let into = cut.clone();
    collect_pages(Some(Box::new(move |_, page| {
        let mut found = into.borrow_mut();
        found.extend(pins::take_clipped().into_iter().map(|c| (page.to_string(), c)));
    })));
    pins::clipped_ink(|| {
        interfaces::set_text_size(200);
        write_pages(true, &[None]);
        interfaces::set_text_size(100);
        write_text_size(200);
    });
    collect_pages(None);
    let mut drawn: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for (page, c) in cut.take() {
        let page = page.trim_start_matches("reprisekit-gallery-");
        let key = format!("{page} {:?}", c.text);
        let r = c.rect;
        let at = format!(
            "{} px in {}x{} at ({}, {}): {} px cut above or below, {} beside",
            c.px, r.width, r.height, r.x, r.y, c.rows, c.cols
        );
        drawn.entry(key).or_insert((0, at)).0 += 1;
    }
    let path = reprisekit::crate_dir!().join("tests/pins/text_clip_200.txt");
    let found: Vec<_> =
        drawn.into_iter().map(|(key, (n, at))| (format!("{key} x{n}"), at)).collect();
    pins::check_list(&path, &found, "lines whose rect cuts their ink at 200% text");
}
