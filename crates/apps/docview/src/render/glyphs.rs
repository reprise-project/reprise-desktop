//! A page's text as the glyphs it shows: each glyph's text and its box on the page, in the
//! order the page's content draws them. Nothing is drawn; the page is read through a device
//! that keeps only its glyph runs, invisible text included.
//!
//! hayro hands every glyph in a glyph space of 1000 units to the em, its font's matrix already
//! applied. A box spans the glyph's advance and, up the page, the descent and ascent the font
//! program gives, else [`BELOW`] to [`ABOVE`]. A Type3 font's em says nothing of its glyphs'
//! size, so a Type3 run's boxes span the ink its glyphs draw, from the baseline up or down,
//! leaving out a glyph's ink taller than [`STRAY_INK`] advances; a run with no ink left (spaces)
//! takes the band of the last Type3 run that had some. A glyph written down the page fills its
//! cell in the column ([`DOWN_WIDTH`], [`DOWN_BELOW`], [`DOWN_ABOVE`]).

use std::collections::HashMap;

use hayro::hayro_interpret::font::Glyph as Shape;
use hayro::hayro_interpret::font::{GlyphRun, Type3Glyph};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::kurbo::{Affine, Shape as _};
use hayro::hayro_interpret::kurbo::{BezPath, Point, Rect};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, CacheKey, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, interpret_page,
};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, Size};

use crate::proto::{Glyph, MAX_GLYPH_TEXT, MAX_GLYPHS};

/// A glyph's box from the baseline when its font gives none, glyph space units: most fonts'
/// descent and ascent.
const BELOW: f64 = -200.0;
const ABOVE: f64 = 800.0;
/// A glyph's box in a font written down the page, glyph space units: the cell of the default
/// vertical metrics, one em wide about the pen and one em tall below it, so each glyph's box
/// ends where the next one's starts. hayro gives such a glyph no horizontal advance.
const DOWN_BELOW: f64 = -120.0;
const DOWN_ABOVE: f64 = 880.0;
const DOWN_WIDTH: f64 = 1000.0;
/// The advance of a glyph whose font gives none, glyph space units.
const ADVANCE: f64 = 500.0;
/// A Type3 glyph's ink taller than this many of its run's widest advance is no letter's (a
/// background, a far-off path).
const STRAY_INK: f64 = 10.0;

/// `page`'s glyphs, their boxes in points on the page as it shows, at most [`MAX_GLYPHS`].
pub fn glyphs(page: &Page<'_>, settings: &InterpreterSettings) -> Vec<Glyph> {
    let cache = InterpreterCache::new();
    let shown = page.initial_transform(true).to_kurbo();
    let (w, h) = page.render_dimensions();
    let bounds = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
    let mut ctx = Context::new(shown, bounds, &cache, page.xref(), settings.clone());
    let mut out = Collect::default();
    interpret_page(page, &mut ctx, &mut out);
    out.glyphs
}

#[derive(Default)]
struct Collect {
    glyphs: Vec<Glyph>,
    /// Where the last filled run started, so the stroke of filled and stroked text, drawn as a
    /// second run of the same glyphs in the same places, is not taken twice.
    last_fill: Option<usize>,
    /// Each font program's descent and ascent, glyph space units, by its data's key.
    bands: HashMap<u128, Option<(f64, f64)>>,
    /// Each Type3 glyph's ink, glyph space units, by its key. hayro's key holds the clip's box,
    /// which an `sh` in a glyph fills, so the ink depends on it.
    inks: HashMap<u128, Option<Rect>>,
    /// The band of the last Type3 run that drew ink.
    type3: Option<(f64, f64)>,
}

impl Collect {
    /// The band `run`'s glyphs stand in up the page from the baseline, glyph space units: the
    /// font program's descent and ascent, a Type3 run's ink with the baseline (see the module
    /// doc), else [`BELOW`] to [`ABOVE`].
    fn band<'a>(&mut self, run: &GlyphRun<'_, 'a>, paint: &Paint<'a>) -> (f64, f64) {
        let mut inks = Vec::new();
        let mut widest = 0.0f64;
        for g in run.glyphs() {
            match &**g {
                Shape::Outline(o) => {
                    let band = o.font_data().and_then(|d| {
                        *(self.bands.entry(d.cache_key))
                            .or_insert_with(|| font_band((*d.data).as_ref()))
                    });
                    return band.unwrap_or((BELOW, ABOVE));
                }
                Shape::Type3(t) => {
                    widest = widest.max(t.advance_width().map_or(0.0, f64::from));
                    inks.extend(
                        *(self.inks.entry(t.cache_key())).or_insert_with(|| ink_of(t, paint)),
                    );
                }
            }
        }
        let ink = (inks.into_iter())
            .filter(|r| r.height() <= STRAY_INK * widest)
            .reduce(|a, b| a.union(b));
        match ink {
            Some(r) if r.height() > 0.0 => {
                let band = (r.y0.min(0.0), r.y1.max(0.0));
                self.type3 = Some(band);
                band
            }
            _ => self.type3.unwrap_or((BELOW, ABOVE)),
        }
    }

    fn take<'a>(&mut self, run: &GlyphRun<'_, 'a>, props: &DrawProps<'a>) {
        let vertical = matches!(run.writing_mode(), WritingMode::Vertical);
        let (below, above) = match vertical {
            true => (DOWN_BELOW, DOWN_ABOVE),
            false => self.band(run, &props.paint),
        };
        for g in run.glyphs() {
            if self.glyphs.len() >= MAX_GLYPHS {
                return;
            }
            let advance = match &**g {
                Shape::Outline(o) => o.advance_width().map(f64::from),
                Shape::Type3(t) => t.advance_width().map(f64::from),
            };
            let advance = match vertical {
                true => DOWN_WIDTH,
                false => advance.filter(|a| a.is_finite()).unwrap_or(ADVANCE),
            };
            let to_page = props.transform * g.transform();
            let corners = [
                (0.0, below),
                (advance, below),
                (0.0, above),
                (advance, above),
            ]
            .map(|(x, y)| to_page * Point::new(x, y));
            let fold = |pick: fn(f64, f64) -> f64, of: fn(&Point) -> f64| {
                corners.iter().map(of).reduce(pick).unwrap_or(0.0) as f32
            };
            let rect = [
                fold(f64::min, |p| p.x),
                fold(f64::min, |p| p.y),
                fold(f64::max, |p| p.x),
                fold(f64::max, |p| p.y),
            ];
            if rect.iter().any(|v| !v.is_finite()) {
                continue;
            }
            self.glyphs.push(Glyph {
                text: text_of(g.as_unicode()),
                rect,
                vertical,
            });
        }
    }
}

/// The descent and ascent font program `data` gives, glyph space units, or None when it is no
/// font file skrifa reads (a bare CFF, a collection) or its numbers make no line.
fn font_band(data: &[u8]) -> Option<(f64, f64)> {
    let font = skrifa::FontRef::new(data).ok()?;
    let m = font.metrics(Size::unscaled(), LocationRef::default());
    let em = f64::from(m.units_per_em);
    let (below, above) = (
        f64::from(m.descent) * 1000.0 / em,
        f64::from(m.ascent) * 1000.0 / em,
    );
    let height = above - below;
    (below <= 0.0 && above > 0.0 && (300.0..=3000.0).contains(&height)).then_some((below, above))
}

/// The box of the ink Type3 glyph `t` draws, glyph space units, or None when it draws nothing.
fn ink_of<'a>(t: &Type3Glyph<'a>, paint: &Paint<'a>) -> Option<Rect> {
    let mut ink = Ink(None);
    t.interpret(&mut ink, Affine::IDENTITY, Affine::IDENTITY, paint);
    ink.0
        .filter(|r| [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()))
}

/// A device that keeps the box of what is drawn into it.
struct Ink(Option<Rect>);

impl Ink {
    fn add(&mut self, r: Rect) {
        self.0 = Some(self.0.map_or(r, |a| a.union(r)));
    }
}

impl<'a> Device<'a> for Ink {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.add(props.transform.transform_rect_bbox(path.bounding_box()));
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let local = Rect::new(
            0.0,
            0.0,
            f64::from(image.width()),
            f64::from(image.height()),
        );
        self.add(props.transform.transform_rect_bbox(local));
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// A glyph's text: what its font maps it to, with control characters left out.
fn text_of(u: Option<BfString>) -> String {
    let mut s: String = match u {
        Some(BfString::Char(c)) => c.to_string(),
        Some(BfString::String(s)) => s,
        None => String::new(),
    };
    s.retain(|c| !c.is_control());
    let mut end = s.len().min(MAX_GLYPH_TEXT);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s
}

impl<'a> Device<'a> for Collect {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        if self.glyphs.len() >= MAX_GLYPHS {
            return;
        }
        let start = self.glyphs.len();
        self.take(run, &props);
        if let (DrawMode::Stroke(_), Some(at)) = (mode, self.last_fill)
            && self.glyphs[at..start] == self.glyphs[start..]
        {
            self.glyphs.truncate(start);
            self.last_fill = None;
            return;
        }
        self.last_fill = (!matches!(mode, DrawMode::Stroke(_))).then_some(start);
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use hayro::hayro_interpret::hayro_syntax::Pdf;

    #[test]
    fn a_line_of_text_gives_a_glyph_per_letter_left_to_right_on_its_line() {
        let pdf = Pdf::new(fixture::pages(&[(612, 792)])).unwrap();
        let g = glyphs(&pdf.pages()[0], &InterpreterSettings::default());
        let text: String = g.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "Page 1");
        // 24 pt Helvetica, its baseline 60 pt below the top of the page.
        let base = 60.0;
        for w in g.windows(2) {
            assert!(w[0].rect[0] < w[1].rect[0], "left to right: {g:?}");
            assert!(
                (w[0].rect[2] - w[1].rect[0]).abs() < 0.01,
                "each glyph's box ends where the next starts"
            );
        }
        assert!(
            (g[0].rect[0] - 30.0).abs() < 0.01,
            "the first starts at the text's x"
        );
        assert!(
            (g[0].rect[1] - (base - 0.8 * 24.0)).abs() < 0.01,
            "the box's top is the ascent"
        );
        assert!(
            (g[0].rect[3] - (base + 0.2 * 24.0)).abs() < 0.01,
            "its bottom the descent"
        );
    }

    #[test]
    fn a_glyph_box_spans_the_ascent_and_descent_its_font_program_gives() {
        let noto = std::fs::read(reprisekit::pins::fonts().join("NotoSans-Regular.ttf")).unwrap();
        let content = "BT /F2 24 Tf 30 732 Td (Ag) Tj ET";
        let pdf = Pdf::new(fixture::truetype(&noto, false, content)).unwrap();
        let g = glyphs(&pdf.pages()[0], &InterpreterSettings::default());
        assert_eq!(g.len(), 2);
        // Noto Sans rises 1.069 em and falls 0.293 em; the baseline is 60 pt down.
        for g in &g {
            assert!((g.rect[1] - (60.0 - 1.069 * 24.0)).abs() < 0.01, "{g:?}");
            assert!((g.rect[3] - (60.0 + 0.293 * 24.0)).abs() < 0.01, "{g:?}");
        }
    }

    #[test]
    fn a_font_written_down_the_page_marks_its_glyphs_vertical_each_below_the_last() {
        let noto = std::fs::read(reprisekit::pins::fonts().join("NotoSans-Regular.ttf")).unwrap();
        let content = "BT /F2 20 Tf 300 700 Td <00240025> Tj ET";
        let pdf = Pdf::new(fixture::truetype(&noto, true, content)).unwrap();
        let g = glyphs(&pdf.pages()[0], &InterpreterSettings::default());
        assert_eq!(g.len(), 2);
        assert!(g.iter().all(|g| g.vertical), "{g:?}");
        assert!(
            g[1].rect[1] >= g[0].rect[3] - 0.01,
            "the second below the first: {g:?}"
        );
        let across = |g: &Glyph| (g.rect[0] + g.rect[2]) / 2.0;
        assert!(
            (across(&g[0]) - 300.0).abs() < 0.01,
            "centred on the pen: {g:?}"
        );
    }

    #[test]
    fn a_type3_glyph_box_spans_its_advance_and_the_ink_from_the_baseline() {
        let boxes = |matrix: &str, width: u32, glyph: &str, size: u32| -> Vec<[f32; 4]> {
            let content = format!("BT /F3 {size} Tf 100 400 Td (aa) Tj ET");
            let pdf = Pdf::new(fixture::type3(matrix, &[(width, glyph)], &content)).unwrap();
            let g = glyphs(&pdf.pages()[0], &InterpreterSettings::default());
            assert_eq!(g.len(), 2);
            g.iter().map(|g| g.rect).collect()
        };
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        // A glyph of 0.05 by 0.07 em, its advance 0.06 em, at 200 pt; the baseline 392 pt down.
        let fine = boxes(
            "0.0001 0 0 0.0001 0 0",
            600,
            "600 0 0 0 500 700 d1 0 0 500 700 re f",
            200,
        );
        assert!(near(fine[0], [100.0, 378.0, 112.0, 392.0]), "{fine:?}");
        assert!(near(fine[1], [112.0, 378.0, 124.0, 392.0]), "{fine:?}");
        // The same glyph drawn down a flipped matrix of 100 units to the em, at 20 pt.
        let flipped = boxes("0.01 0 0 -0.01 0 0", 60, "60 0 d0 0 -70 50 70 re f", 20);
        assert!(
            near(flipped[0], [100.0, 378.0, 112.0, 392.0]),
            "{flipped:?}"
        );
    }

    #[test]
    fn a_type3_run_leaves_out_stray_ink_and_one_without_ink_takes_the_last_band() {
        let ink = "600 0 0 0 500 700 d1 0 0 500 700 re f";
        let stray = format!("{ink} 0 -90000 500 10 re f");
        let content = "BT /F3 200 Tf 100 400 Td (a) Tj (b) Tj (c) Tj (ca) Tj ET";
        let pdf = fixture::type3(
            "0.0001 0 0 0.0001 0 0",
            &[(600, ink), (600, "600 0 d0"), (600, &stray)],
            content,
        );
        let pdf = Pdf::new(pdf).unwrap();
        let g = glyphs(&pdf.pages()[0], &InterpreterSettings::default());
        let text: String = g.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(text, "abcca");
        for (k, g) in g.iter().enumerate() {
            let x = 100.0 + 12.0 * k as f32;
            assert_eq!(
                g.rect.map(|v| (v * 100.0).round() / 100.0),
                [x, 378.0, x + 12.0, 392.0],
                "glyph {k} stands in the band of a's ink"
            );
        }
    }

    #[test]
    fn filled_and_stroked_text_is_read_once_but_a_stroked_run_after_a_fill_is_kept() {
        let text = |content: &str| -> String {
            let pdf = Pdf::new(fixture::drawing(content)).unwrap();
            let g = glyphs(&pdf.pages()[0], &InterpreterSettings::default());
            g.iter().map(|g| g.text.as_str()).collect()
        };
        assert_eq!(text("BT /F1 24 Tf 30 700 Td 2 Tr (abc) Tj ET"), "abc");
        assert_eq!(
            text("BT /F1 24 Tf 30 700 Td (abc) Tj 1 Tr (xyz) Tj ET"),
            "abcxyz",
            "other text of the same length"
        );
        assert_eq!(
            text("BT /F1 24 Tf 30 700 Td (abc) Tj 1 Tr (abc) Tj ET"),
            "abcabc",
            "the same text further on"
        );
    }
}
