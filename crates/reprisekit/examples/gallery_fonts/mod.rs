//! The font viewer with one face installable and a collection installed for every user. The sample
//! is the Tahoma `REPRISE_TEST_FONTS` holds; without it the wells stay empty.

use crate::interfaces;
use crate::layout::{dialog, named_rows};
use reprisekit::controls::fontview::{self, Install};
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::text::fontfile::{self, FaceNames};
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

pub fn render(s: i32) -> Canvas {
    let file = std::env::var_os("REPRISE_TEST_FONTS")
        .map(|d| std::path::PathBuf::from(d).join("tahoma.ttf"));
    let sample = file.as_deref().and_then(|f| TextRenderer::from_file(f, 0));
    let mut faces: Vec<FaceNames> = file.as_deref().and_then(fontfile::faces).unwrap_or_default();
    if faces.is_empty() {
        faces.push(FaceNames { family: "Sample".into(), ..Default::default() });
    }
    let mut collection = faces.clone();
    collection.push(FaceNames {
        index: 1,
        style: "Bold".into(),
        full_name: format!("{} Bold", faces[0].family),
        ..faces[0].clone()
    });
    let forms =
        [fontview::form(&faces, 0, &Install::No), fontview::form(&collection, 1, &Install::System)];
    named_rows(s, 90, &looks(), |theme, text| {
        let one = |f| {
            dialog(theme, fontview::CLIENT, |c, p, px| {
                fontview::draw(c, p, text, px, f, sample.as_ref())
            })
        };
        forms.iter().map(one).collect()
    })
}
