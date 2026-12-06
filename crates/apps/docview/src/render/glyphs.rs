//! A page's text as the glyphs it shows: each glyph's text and its box on the page, in the
//! order the page's content draws them. Nothing is drawn; the page is read through a device
//! that keeps only its glyph runs, invisible text included.

use hayro::hayro_interpret::font::Glyph as Shape;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::kurbo::{BezPath, Point, Rect};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};

use crate::proto::{Glyph, MAX_GLYPH_TEXT, MAX_GLYPHS};

/// A glyph's box from the baseline, glyph space units: most fonts' descent and ascent.
const BELOW: f64 = -200.0;
const ABOVE: f64 = 800.0;
/// The advance of a glyph whose font gives none, glyph space units.
const ADVANCE: f64 = 500.0;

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
}

impl Collect {
    fn take(
        &mut self,
        run: &hayro::hayro_interpret::font::GlyphRun<'_, '_>,
        props: &DrawProps<'_>,
    ) {
        for g in run.glyphs() {
            if self.glyphs.len() >= MAX_GLYPHS {
                return;
            }
            let advance = match &**g {
                Shape::Outline(o) => o.advance_width().map(f64::from),
                Shape::Type3(t) => t.advance_width().map(f64::from),
            };
            let advance = advance.filter(|a| a.is_finite()).unwrap_or(ADVANCE);
            let to_page = props.transform * g.transform();
            let corners = [
                (0.0, BELOW),
                (advance, BELOW),
                (0.0, ABOVE),
                (advance, ABOVE),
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
            });
        }
    }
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
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph_run(
        &mut self,
        run: &hayro::hayro_interpret::font::GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        mode: &DrawMode,
    ) {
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
