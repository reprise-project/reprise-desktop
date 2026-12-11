//! Text as outlines a vector document (a printed PDF) draws: each glyph of a run as a glyph of a
//! font file, at the pen and baseline the raster draw gives it, and the facts a document needs
//! to embed that file.

use super::{Align, Piece, SHEAR_RISE, TextRenderer};
use crate::fontfallback::{FaceFile, no_fallback};
use crate::raster::Rect;
use freetype::face::LoadFlag;
use freetype::{Face, Library};
use std::ops::Range;
use std::rc::Rc;

/// One glyph of an [`OutlineRun`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineGlyph {
    /// The bytes of the run's text it draws: empty for the further glyphs a char shapes to.
    pub bytes: Range<usize>,
    /// Its pen x, px.
    pub pen: i32,
    pub face: FaceFile,
    pub gid: u32,
}

/// A run of text as [`TextRenderer::outlines`] lays it out.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineRun {
    pub baseline: i32,
    /// The size its faces are set at, px to the em.
    pub em_px: u32,
    /// How far right a point moves per unit it sits above the baseline: the slant of an italic
    /// drawn from an upright face.
    pub slant: f32,
    pub glyphs: Vec<OutlineGlyph>,
}

impl TextRenderer {
    /// `text` as [`TextRenderer::draw`] places it in `rect`, each glyph as the outline it is drawn
    /// from. `None` when a glyph draws from a bitmap (a colour emoji, a bitmap strike) or there is
    /// no face.
    pub fn outlines(
        &self,
        rect: Rect,
        text: &str,
        bold: bool,
        align: Align,
        size_px: u32,
    ) -> Option<OutlineRun> {
        if !self.face(bold)?.is_scalable() {
            return None;
        }
        let baseline = self.baseline(rect, bold, size_px)?;
        let pen = self.pen(rect, text, bold, align, size_px);
        let glyphs = (self.pens(text, bold, size_px, 1, pen).iter())
            .map(|p| {
                let (face, gid) = self.outline_of(p.piece, bold, size_px)?;
                Some(OutlineGlyph {
                    bytes: p.at..p.at + p.len,
                    pen: p.pen,
                    face,
                    gid,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(OutlineRun {
            baseline,
            em_px: self.face_px(size_px),
            slant: match self.sheared {
                true => 1.0 / SHEAR_RISE as f32,
                false => 0.0,
            },
            glyphs,
        })
    }

    /// The face file and glyph `piece` draws from, as [`TextRenderer::with_piece`] picks it.
    fn outline_of(&self, piece: Piece, bold: bool, size_px: u32) -> Option<(FaceFile, u32)> {
        let smooth = self.with_piece(piece, bold, size_px, 1, |g| {
            g.colour.is_none().then_some(g.smooth)
        })??;
        let px = self.face_px(size_px);
        let (ch, lang) = match piece {
            Piece::Char(ch) => (ch, None),
            Piece::Hinted(ch, lang) => (ch, Some(lang)),
            Piece::Shaped { face, gid } => {
                let shapers = self.shapers.borrow();
                let (file, face, _) = shapers.face(face)?;
                return (!from_strike(face, gid, px)).then(|| (file.clone(), gid));
            }
            Piece::Emoji(_) => return None,
        };
        let face = self.face(bold)?;
        let own = |gid| {
            let file = self.loaded(bold)?.file.clone();
            (!from_strike(face, gid, px)).then_some((file, gid))
        };
        match face.get_char_index(ch as usize) {
            Some(gid) => own(gid),
            None if self.own_glyphs || no_fallback(ch) => own(0),
            // A fallback glyph drawn unsmoothed came from a bitmap strike.
            None if !smooth => None,
            None => match self.fallback_entry(ch, bold, false, lang) {
                Some((file, face)) => {
                    let gid = face.get_char_index(ch as usize)?;
                    (!from_strike(&face, gid, px)).then_some((file, gid))
                }
                None => own(0),
            },
        }
    }
}

/// Whether FreeType draws glyph `gid` of `face` at `px` from a bitmap strike the outline font
/// carries.
fn from_strike(face: &super::Face, gid: u32, px: u32) -> bool {
    face.has_fixed_sizes()
        && super::strike_ppems(face).any(|p| p == px)
        && face.set_pixel_sizes(0, px).is_ok()
        && face.load_glyph(gid, LoadFlag::DEFAULT).is_ok()
        && face.glyph().raw().format == freetype::ffi::FT_GLYPH_FORMAT_BITMAP
}

/// A face read from a font file's bytes to embed it in a document: its name and metrics, in font
/// units.
pub struct EmbedFace {
    face: Face,
}

impl EmbedFace {
    /// Face `index` of the font file `data`.
    pub fn new(data: Rc<Vec<u8>>, index: u32) -> Option<EmbedFace> {
        let lib = Library::init().ok()?;
        let face = lib.new_memory_face(data, index as isize).ok()?;
        Some(EmbedFace { face })
    }

    /// Whether it is a variable font, whose instances one subset of its file cannot tell apart.
    pub fn variable(&self) -> bool {
        self.face.raw().face_flags & freetype::ffi::FT_FACE_FLAG_MULTIPLE_MASTERS != 0
    }

    /// Its PostScript name, else its family name with the spaces taken out.
    pub fn postscript_name(&self) -> String {
        let name = (self.face.postscript_name())
            .or_else(|| self.face.family_name())
            .unwrap_or_default();
        name.chars().filter(|c| c.is_ascii_graphic()).collect()
    }

    pub fn units_per_em(&self) -> u32 {
        self.face.em_size().max(1) as u32
    }

    pub fn ascent(&self) -> i32 {
        self.face.ascender().into()
    }

    pub fn descent(&self) -> i32 {
        self.face.descender().into()
    }

    /// Its glyphs' bounding box: left, bottom, right, top.
    pub fn bbox(&self) -> [i64; 4] {
        let b = self.face.raw().bbox;
        [b.xMin, b.yMin, b.xMax, b.yMax].map(i64::from)
    }

    pub fn fixed_pitch(&self) -> bool {
        self.face.is_fixed_width()
    }

    pub fn italic(&self) -> bool {
        (self.face.style_flags()).contains(freetype::face::StyleFlag::ITALIC)
    }

    /// Glyph `gid`'s advance, unhinted.
    pub fn advance(&self, gid: u32) -> Option<i64> {
        self.face.load_glyph(gid, LoadFlag::NO_SCALE).ok()?;
        Some(self.face.glyph().metrics().horiAdvance)
    }

    /// Glyph `gid`'s outline, unhinted, in font units, at the instance the face was opened at
    /// (a variable font's named instance, else its default): closed contours, each opening with
    /// a [`Segment::Move`]. `None` when it has no outline.
    pub fn outline(&self, gid: u32) -> Option<Vec<Segment>> {
        self.face.load_glyph(gid, LoadFlag::NO_SCALE).ok()?;
        let o = self.face.glyph().outline()?;
        let raw = &self.face.glyph().raw().outline;
        // An empty glyph loaded first leaves the slot's point arrays null, which `points()`,
        // `tags()` and `contours()` would turn into slices.
        if raw.n_points == 0 || raw.n_contours == 0 {
            return Some(Vec::new());
        }
        let (points, tags) = (o.points(), o.tags());
        let mut out = Vec::new();
        let mut first = 0;
        for &last in o.contours() {
            let last = usize::try_from(last).ok()?;
            let contour = (first..=last)
                .map(|i| {
                    let p = points.get(i)?;
                    Some(((p.x as f64, p.y as f64), Tag::of(*tags.get(i)?)))
                })
                .collect::<Option<Vec<_>>>()?;
            contour_segments(&contour, &mut out)?;
            first = last + 1;
        }
        Some(out)
    }
}

/// One step of a glyph outline from [`EmbedFace::outline`], to a point in font units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Move((f64, f64)),
    Line((f64, f64)),
    /// A quadratic curve through its control point.
    Quad((f64, f64), (f64, f64)),
    /// A cubic curve through its two control points.
    Cubic((f64, f64), (f64, f64), (f64, f64)),
}

#[derive(Clone, Copy, PartialEq)]
enum Tag {
    On,
    Quad,
    Cubic,
}

impl Tag {
    fn of(t: std::ffi::c_char) -> Tag {
        match (t & 1, t & 2) {
            (1, _) => Tag::On,
            (_, 2) => Tag::Cubic,
            _ => Tag::Quad,
        }
    }
}

/// `contour`'s points as segments closing back to its start, the way FreeType walks an outline:
/// two quadratic control points in a row have an on-curve point midway between them, and a
/// contour may start on a control point. `None` for a malformed contour.
fn contour_segments(contour: &[((f64, f64), Tag)], out: &mut Vec<Segment>) -> Option<()> {
    let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (&(p0, t0), &(pn, tn)) = (contour.first()?, contour.last()?);
    let (start, rest) = match (t0, tn) {
        (Tag::On, _) => (p0, &contour[1..]),
        (Tag::Quad, Tag::On) => (pn, &contour[..contour.len() - 1]),
        (Tag::Quad, Tag::Quad) => (mid(p0, pn), contour),
        _ => return None,
    };
    out.push(Segment::Move(start));
    let (mut at, mut control) = (start, None);
    let mut i = 0;
    while let Some(&(p, tag)) = rest.get(i) {
        i += 1;
        match tag {
            Tag::On => {
                out.push(match control.take() {
                    Some(c) => Segment::Quad(c, p),
                    None => Segment::Line(p),
                });
                at = p;
            }
            Tag::Quad => {
                if let Some(c) = control {
                    at = mid(c, p);
                    out.push(Segment::Quad(c, at));
                }
                control = Some(p);
            }
            Tag::Cubic => {
                let &(c2, t2) = rest.get(i).filter(|_| control.is_none())?;
                at = match rest.get(i + 1) {
                    Some(&(e, Tag::On)) if t2 == Tag::Cubic => e,
                    None if t2 == Tag::Cubic => start,
                    _ => return None,
                };
                out.push(Segment::Cubic(p, c2, at));
                i += 2;
            }
        }
    }
    match control {
        Some(c) => out.push(Segment::Quad(c, start)),
        None if at != start => out.push(Segment::Line(start)),
        None => {}
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::FontConfig;

    fn renderer(family: &str) -> TextRenderer {
        crate::pins::fonts();
        TextRenderer::load(&FontConfig {
            family: vec![family.into()],
            size_px: 40,
            antialias: true,
            ..FontConfig::default()
        })
    }

    #[test]
    fn a_run_s_glyphs_sit_where_the_raster_draw_puts_their_pens() {
        let t = renderer("Noto Sans");
        let rect = Rect::new(10, 20, 900, 60);
        let run = t
            .outlines(rect, "Aé ő", false, Align::Left, 40)
            .expect("Noto Sans has outlines");
        assert_eq!(run.baseline, t.baseline(rect, false, 40).unwrap());
        assert_eq!(run.slant, 0.0);
        let bytes: Vec<_> = run.glyphs.iter().map(|g| g.bytes.clone()).collect();
        assert_eq!(bytes, vec![0..1, 1..3, 3..4, 4..6]);
        let mut pen = 10 + t.hook_room("Aé ő", false, 40, 900);
        for (g, ch) in run.glyphs.iter().zip("Aé ő".chars()) {
            assert_eq!(g.pen, pen, "{ch}");
            pen += t.advance(ch, false, 40);
            assert!(g.face.0.ends_with("NotoSans-Regular.ttf"), "{:?}", g.face);
        }
        let data = std::fs::read(&run.glyphs[0].face.0).unwrap();
        let face = EmbedFace::new(Rc::new(data), 0).unwrap();
        assert!(!face.variable());
        assert_eq!(face.postscript_name(), "NotoSans-Regular");
        assert!(face.advance(run.glyphs[0].gid).unwrap() > 0);
    }

    #[test]
    fn a_contour_starting_off_its_curve_starts_at_the_point_between_its_ends() {
        let q = |x, y| ((x, y), Tag::Quad);
        let mut out = Vec::new();
        contour_segments(&[q(0.0, 0.0), q(10.0, 0.0), q(10.0, 10.0)], &mut out).unwrap();
        assert_eq!(
            out,
            vec![
                Segment::Move((5.0, 5.0)),
                Segment::Quad((0.0, 0.0), (5.0, 0.0)),
                Segment::Quad((10.0, 0.0), (10.0, 5.0)),
                Segment::Quad((10.0, 10.0), (5.0, 5.0)),
            ]
        );
        out.clear();
        let on = |x, y| ((x, y), Tag::On);
        contour_segments(&[q(0.0, 10.0), on(0.0, 0.0), on(10.0, 0.0)], &mut out).unwrap();
        assert_eq!(
            out,
            vec![
                Segment::Move((10.0, 0.0)),
                Segment::Quad((0.0, 10.0), (0.0, 0.0)),
                Segment::Line((10.0, 0.0)),
            ],
            "a contour whose last point is on its curve starts there"
        );
    }

    #[test]
    fn a_cubic_contour_ending_on_a_curve_closes_with_it() {
        let (on, c) = (|x, y| ((x, y), Tag::On), |x, y| ((x, y), Tag::Cubic));
        let mut out = Vec::new();
        let contour = [on(0.0, 0.0), c(5.0, 0.0), c(10.0, 5.0), on(10.0, 10.0)];
        contour_segments(
            &[&contour[..], &[c(5.0, 10.0), c(0.0, 5.0)]].concat(),
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out,
            vec![
                Segment::Move((0.0, 0.0)),
                Segment::Cubic((5.0, 0.0), (10.0, 5.0), (10.0, 10.0)),
                Segment::Cubic((5.0, 10.0), (0.0, 5.0), (0.0, 0.0)),
            ]
        );
        assert_eq!(
            contour_segments(&contour[..2], &mut out),
            None,
            "a lone cubic control"
        );
    }

    #[test]
    fn rtl_outlines_have_ascending_ranges() {
        let t = renderer("Tahoma");
        let rect = Rect::new(0, 0, 900, 60);
        let bytes = |text| {
            let run = t.outlines(rect, text, false, Align::Left, 40).unwrap();
            (run.glyphs.iter().map(|g| g.bytes.clone())).collect::<Vec<_>>()
        };
        assert_eq!(bytes("אב"), vec![2..4, 0..2], "bet draws left of alef");
        assert_eq!(bytes("a אב"), vec![0..1, 1..2, 4..6, 2..4]);
        let word = "سلام عليكم";
        let mut got = bytes(word);
        assert!(got.iter().all(|b| b.start <= b.end), "{got:?}");
        got.sort_by_key(|b| b.start);
        let text: String = got.iter().map(|b| &word[b.clone()]).collect();
        assert_eq!(text, word, "the glyphs read as the word, each letter once");
    }

    #[test]
    fn an_outline_s_contours_each_open_with_a_move() {
        let t = renderer("Noto Sans");
        let run = (t.outlines(Rect::new(0, 0, 500, 60), "o ", false, Align::Left, 40)).unwrap();
        let data = std::fs::read(&run.glyphs[0].face.0).unwrap();
        let face = EmbedFace::new(Rc::new(data), 0).unwrap();
        let space = face.outline(run.glyphs[1].gid);
        assert_eq!(
            space.map(|o| o.len()),
            Some(0),
            "a space draws nothing, also as the first glyph a face loads"
        );
        let o = face.outline(run.glyphs[0].gid).unwrap();
        let moves = o.iter().filter(|s| matches!(s, Segment::Move(_))).count();
        assert_eq!(moves, 2, "an o has two contours");
        assert!(matches!(o[0], Segment::Move(_)));
    }

    #[test]
    fn right_aligned_text_ends_at_its_rect_s_right() {
        let t = renderer("Noto Sans");
        let rect = Rect::new(0, 0, 500, 60);
        let run = t.outlines(rect, "Page 1", false, Align::Right, 40).unwrap();
        let last = run.glyphs.last().unwrap();
        assert_eq!(last.pen + t.advance('1', false, 40), 500);
    }

    #[test]
    fn a_colour_emoji_has_no_outline() {
        let t = renderer("Noto Sans");
        let rect = Rect::new(0, 0, 500, 60);
        assert_eq!(
            t.outlines(rect, "a \u{1F600}", false, Align::Left, 40),
            None
        );
    }

    #[test]
    fn an_italic_drawn_upright_slants_and_a_real_italic_does_not() {
        let t = renderer("Noto Sans");
        let rect = Rect::new(0, 0, 500, 60);
        let run = t
            .italic()
            .outlines(rect, "a", false, Align::Left, 40)
            .unwrap();
        assert_eq!(run.slant, 0.0, "Noto Sans has an italic face");
        assert!(run.glyphs[0].face.0.ends_with("NotoSans-Italic.ttf"));
        let t = renderer("Tahoma");
        let run = t
            .italic()
            .outlines(rect, "a", false, Align::Left, 40)
            .unwrap();
        assert_eq!(run.slant, 0.25, "Tahoma has none");
    }

    #[test]
    fn a_glyph_drawn_from_a_bitmap_strike_has_no_outline() {
        let t = renderer("Tahoma");
        let face = t.face(false).unwrap();
        let ppem = (super::super::strike_ppems(face).next()).expect("Tahoma carries strikes");
        let rect = Rect::new(0, 0, 500, 60);
        assert_eq!(t.outlines(rect, "a", false, Align::Left, ppem), None);
        assert!(t.outlines(rect, "a", false, Align::Left, 40).is_some());
    }
}
