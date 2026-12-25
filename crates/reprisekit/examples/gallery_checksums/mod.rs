//! A file's Checksums page, calculating and done with a matching hash pasted.

use crate::interfaces;
use crate::layout::{form_box, named_rows};
use reprisekit::controls::filesheet::{self, SumsState};
use reprisekit::controls::form;
use reprisekit::raster::Canvas;
use reprisekit::theme::Theme;

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![
        ("Classic".to_string(), interfaces::classic()),
        ("Blue".to_string(), interfaces::blue_theme(reprisekit::blue::Variant::ALL[0])),
    ];
    for mode in [reprisekit::glass::Mode::Light, reprisekit::glass::Mode::Dark] {
        let g = reprisekit::glass::Settings { mode, ..Default::default() };
        let t = interfaces::glass(&g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

fn forms() -> Vec<form::Form> {
    let mut working = filesheet::checksums_page();
    filesheet::show_sums(&mut working, &SumsState::Working(42));
    let mut done = filesheet::checksums_page();
    filesheet::show_sums(
        &mut done,
        &SumsState::Done {
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            md5: "900150983cd24fb0d6963f7d28e17f72".into(),
        },
    );
    filesheet::show_verdict(&mut done, "Matches SHA-256");
    vec![working, done]
}

pub fn render(s: i32) -> Canvas {
    let forms = forms();
    named_rows(s, 90, &looks(), |theme, text| {
        forms.iter().map(|f| form_box(theme, text, (filesheet::SHEET_W, 270), f)).collect()
    })
}
