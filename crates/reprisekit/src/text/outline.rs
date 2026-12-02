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
    /// The bytes of the run's text it draws.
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
        let placed = self.pens(text, bold, size_px, 1, pen);
        let ends = placed.iter().skip(1).map(|p| p.at).chain([text.len()]);
        let glyphs = placed
            .iter()
            .zip(ends)
            .map(|(p, end)| {
                let (face, gid) = self.outline_of(p.piece, bold, size_px)?;
                Some(OutlineGlyph {
                    bytes: p.at..end,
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
        let Piece::Char(ch) = piece else {
            return None;
        };
        let smooth = self.with_piece(piece, bold, size_px, 1, |g| {
            g.colour.is_none().then_some(g.smooth)
        })??;
        let px = self.face_px(size_px);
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
            None => match self.fallback_entry(ch, bold, false) {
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
fn from_strike(face: &Face, gid: u32, px: u32) -> bool {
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
