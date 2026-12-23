//! Font lookup (fontdb) and hinted glyph rasterization (FreeType). With `antialias` off glyphs load
//! as `FT_LOAD_TARGET_MONO` (bytecode hinter, monochrome); on, hinted 8-bit coverage is blended and
//! `full_hinting` fits stems across as well as down.

use crate::emoji::EmojiFont;
use crate::fontcache::Unread;
pub use crate::fontcache::{
    UnclaimedFonts, landed as fonts_landed, wake_on_landing as wake_on_font_landing,
};
pub use crate::fontfallback::{FaceFile, FaceQuery, system_face, with_family_file};
use crate::fontfallback::{
    FallbackCache, FallbackDraw, NoAnswer, cjk, fallback_draw, fallback_strike,
    fontconfig_face_for, no_fallback,
};
use crate::raster::{Canvas, Lcd, Rect, Target};
use crate::theme::{Color, FontConfig};
use freetype::Library;
use freetype::face::LoadFlag;
use rustc_hash::FxHashMap;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

/// A FreeType face and the file's bytes it was opened from ([`font_bytes`]), which its runs shape
/// with: freetype-rs gives no access to a face's bytes.
#[derive(Clone)]
pub(crate) struct Face {
    ft: freetype::Face<crate::fontcache::FontBytes>,
    pub(crate) bytes: crate::fontcache::FontBytes,
}

impl std::ops::Deref for Face {
    type Target = freetype::Face<crate::fontcache::FontBytes>;

    fn deref(&self) -> &Self::Target {
        &self.ft
    }
}

impl std::ops::DerefMut for Face {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.ft
    }
}

/// Fewest characters (grapheme clusters) of a cut label [`TextRenderer::ellipsize_showing`] keeps.
pub const LEAST_SHOWN: usize = 2;

/// Accented capitals, whose marks reach above a font's ascent; a field a name is typed into
/// keeps room for them ([`TextRenderer::tall_ink_above`]).
pub const TALL_CAPITALS: &str = "ÁÅŐ";

/// Longest extension, its dot included, [`TextRenderer::ellipsize_name`] keeps whole.
const NAME_EXT_MAX: usize = 8;

/// Whether `c` is a format character (Unicode's Cf) or a line or paragraph separator.
pub fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061c}'
            | '\u{06dd}'
            | '\u{070f}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// `text` with every character a reader could miss written as a `\u{...}` escape: anything but
/// a letter, mark, number, punctuation, symbol or single space, the marks and letters that draw
/// nothing (variation selectors, fillers, blank patterns), a mark after two in a row (a stack
/// that could draw over the next line) and a space at the end. Nothing is dropped, so the result
/// reads back to `text` exactly.
pub fn shown_exact(text: &str) -> String {
    use unicode_properties::{GeneralCategoryGroup as G, UnicodeGeneralCategory};
    let blank = |c: char| {
        invisible(c)
            || matches!(
                c,
                '\u{034f}'
                    | '\u{115f}'..='\u{1160}'
                    | '\u{17b4}'..='\u{17b5}'
                    | '\u{180b}'..='\u{180f}'
                    | '\u{2800}'
                    | '\u{3164}'
                    | '\u{fe00}'..='\u{fe0f}'
                    | '\u{ffa0}'
                    | '\u{e0100}'..='\u{e01ef}'
            )
    };
    const MARKS_MAX: usize = 2;
    let mut out = String::with_capacity(text.len());
    let (mut after_space, mut marks) = (false, 0);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let group = c.general_category_group();
        marks = match group {
            G::Mark => marks + 1,
            _ => 0,
        };
        let plain = match c {
            ' ' => !after_space && chars.peek().is_some(),
            '\\' => false,
            c => {
                !blank(c)
                    && match group {
                        G::Mark => marks <= MARKS_MAX,
                        G::Letter | G::Number | G::Punctuation | G::Symbol => true,
                        _ => false,
                    }
            }
        };
        match plain {
            true => out.push(c),
            false => out.extend(c.escape_unicode()),
        }
        after_space = c == ' ';
    }
    out
}

/// The start of `text` holding at most `n` characters (grapheme clusters), so no cut splits a
/// flag, an emoji sequence or a letter from its accent.
pub fn first_graphemes(text: &str, n: usize) -> &str {
    let end = text
        .grapheme_indices(true)
        .nth(n)
        .map_or(text.len(), |(i, _)| i);
    &text[..end]
}

mod bidi;
#[cfg(test)]
mod bidi_tests;
#[cfg(test)]
mod blink_tests;
pub(crate) mod contrast;
#[cfg(test)]
mod contrast_tests;
pub(crate) mod cut;
#[cfg(test)]
mod emoji_tests;
pub mod fontfile;
mod fonts;
mod lcd;
#[cfg(test)]
pub(crate) mod lcd_tests;
mod mnemonic;
mod outline;
mod shape;
#[cfg(test)]
mod tests;
mod wrap;

pub use crate::fontfallback::Lang;
pub(crate) use bidi::{has_rtl, rtl_paragraph};
pub use contrast::{Contrast, current_contrast, set_contrast};
pub use cut::Cut;
pub(crate) use fonts::font_bytes;
pub(crate) use fonts::hide_tahoma;
pub(crate) use fonts::stray_note;
pub(crate) use fonts::system_fonts;
pub(crate) use fonts::test_fonts;
pub use fonts::{families, family_with_most, monospace_families};
use fonts::{full_hinting, load_faces, load_shell_dlg};
pub use mnemonic::{access_key, escape_mnemonic, split_mnemonic};
pub use outline::{EmbedFace, OutlineGlyph, OutlineRun, Segment};

#[cfg(test)]
thread_local! {
    static SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count `n` bytes laid out or scanned on this thread, for tests that bound a draw's work.
#[cfg(test)]
pub(crate) fn scanned(n: usize) {
    SCANNED.with(|c| c.set(c.get() + n));
}

/// The bytes counted by [`scanned`] on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_scanned() -> usize {
    SCANNED.with(|c| c.replace(0))
}
pub(crate) use shape::joins;
pub use wrap::{wrap, wrap_bold, wrap_capped, wrap_chars};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    pub fn pen(self, rect: Rect, width: i32) -> i32 {
        match self {
            Align::Left => rect.x,
            Align::Center => rect.x + (rect.width - width) / 2,
            Align::Right => rect.right() - width,
        }
    }
}

struct Glyph {
    bitmap: Vec<u8>,
    width: usize,
    height: usize,
    left: i32,
    top: i32,
    advance: i32,
    smooth: bool,
    /// A colour glyph's premultiplied pixels, `bitmap` their alpha.
    colour: Option<Box<[u32]>>,
    /// The outline a smoothed glyph was rendered from, for its subpixel plane.
    source: Option<lcd::Source>,
}

impl Glyph {
    /// This glyph's ink pixels, laid from device pixel (`x`, `y`), that fall outside `keep`: above
    /// or below it, and beside it within its rows. Faint antialiased fringes don't count.
    fn ink_cut(&self, x: i32, y: i32, keep: Rect) -> (u32, u32) {
        let mut cut = (0, 0);
        for (row, line) in self
            .bitmap
            .chunks(self.width.max(1))
            .take(self.height)
            .enumerate()
        {
            let py = y + row as i32;
            for (col, &cov) in line.iter().enumerate() {
                let px = x + col as i32;
                if cov < 0x60 {
                    continue;
                } else if py < keep.y || py >= keep.bottom() {
                    cut.0 += 1;
                } else if px < keep.x || px >= keep.right() {
                    cut.1 += 1;
                }
            }
        }
        cut
    }

    /// The rows below the bitmap's top this glyph inks, as [`Glyph::ink_span`] does columns.
    fn ink_rows(&self) -> Option<(i32, i32)> {
        self.rows(0x60)
    }

    /// The rows below the bitmap's top a blit of this glyph visibly sets, as
    /// [`Glyph::drawn_span`] does columns.
    fn drawn_rows(&self) -> Option<(i32, i32)> {
        self.rows(if self.smooth { 0x20 } else { 0x60 })
    }

    fn rows(&self, min: u8) -> Option<(i32, i32)> {
        let inked = |y: &usize| {
            self.bitmap
                .chunks(self.width.max(1))
                .nth(*y)
                .is_some_and(|row| row.iter().any(|&cov| cov >= min))
        };
        let t = (0..self.height).find(inked)?;
        let b = (t..self.height).rev().find(inked)?;
        Some((t as i32, b as i32 + 1))
    }

    /// The columns right of the pen this glyph inks, faint antialiased fringes left out as in
    /// [`Glyph::ink_cut`]; `None` for a blank glyph.
    fn ink_span(&self) -> Option<(i32, i32)> {
        self.span(0x60)
    }

    /// The columns right of the pen a blit of this glyph visibly sets: a smooth glyph's fringes
    /// from 1/8 coverage too.
    fn drawn_span(&self) -> Option<(i32, i32)> {
        self.span(if self.smooth { 0x20 } else { 0x60 })
    }

    fn span(&self, min: u8) -> Option<(i32, i32)> {
        let rows = || self.bitmap.chunks(self.width.max(1)).take(self.height);
        let inked = |x: usize| rows().any(|row| row.get(x).is_some_and(|&cov| cov >= min));
        let l = (0..self.width).find(|&x| inked(x))?;
        let r = (l..self.width).rev().find(|&x| inked(x))?;
        Some((self.left + l as i32, self.left + r as i32 + 1))
    }

    /// Whether this glyph's bitmap, drawn at scale `s` from device pen x `dx`, lies within
    /// `line`'s columns.
    fn boxed_in(&self, dx: i32, s: i32, line: Rect) -> bool {
        self.left >= s * line.x - dx && self.left + self.width as i32 <= s * line.right() - dx
    }

    /// How far to move this glyph, drawn at scale `s` from device pen x `dx`, so its ink stays
    /// within `line`'s columns, when `one`, its ink at scale 1 from logical pen x `pen`, does: as
    /// far as it can without leaving the other side.
    fn nudge_into(&self, one: Option<(i32, i32)>, pen: i32, dx: i32, s: i32, line: Rect) -> i32 {
        let (lo, hi) = (s * line.x - dx, s * line.right() - dx);
        let (Some((l, r)), Some((l1, r1))) = (self.ink_span(), one) else {
            return 0;
        };
        if pen + l1 < line.x || pen + r1 > line.right() {
            return 0;
        }
        if r > hi {
            -(r - hi).min((l - lo).max(0))
        } else if l < lo {
            (lo - l).min((hi - r).max(0))
        } else {
            0
        }
    }

    const EMPTY: Glyph = Glyph {
        bitmap: Vec::new(),
        width: 0,
        height: 0,
        left: 0,
        top: 0,
        advance: 0,
        smooth: false,
        colour: None,
        source: None,
    };

    fn scaled(self, k: usize) -> Glyph {
        let (width, height) = (self.width * k, self.height * k);
        let mut bitmap = Vec::with_capacity(width * height);
        for y in 0..height {
            let row = &self.bitmap[y / k * self.width..][..self.width];
            bitmap.extend((0..width).map(|x| row[x / k]));
        }
        let k = k as i32;
        Glyph {
            bitmap,
            width,
            height,
            left: self.left * k,
            top: self.top * k,
            advance: self.advance * k,
            smooth: self.smooth,
            colour: None,
            source: None,
        }
    }

    /// This glyph slanted for a family without a slanted face: each row moved right by its
    /// height over the baseline over [`SHEAR_RISE`], rows under it left.
    fn sheared(self) -> Glyph {
        if self.width == 0 || self.bitmap.len() != self.width * self.height || self.colour.is_some()
        {
            return self;
        }
        let (bitmap, width, lo) = lcd::shear(&self.bitmap, self.width, self.height, self.top, 1);
        Glyph {
            bitmap,
            width,
            left: self.left + lo,
            ..self
        }
    }
}

pub(crate) fn fixed_sizes<B>(f: &freetype::Face<B>) -> &[freetype::ffi::FT_Bitmap_Size] {
    let raw = f.raw();
    if raw.available_sizes.is_null() {
        return &[];
    }
    // SAFETY: FreeType keeps `num_fixed_sizes` entries at `available_sizes`
    // for the face's lifetime, which the borrow of `f` covers.
    unsafe { std::slice::from_raw_parts(raw.available_sizes, raw.num_fixed_sizes.max(0) as usize) }
}

/// A bitmap face's strikes as whole-pixel ppems.
fn strike_ppems(f: &Face) -> impl Iterator<Item = u32> + '_ {
    fixed_sizes(f).iter().map(|s| ((s.y_ppem + 32) >> 6) as u32)
}

#[derive(Clone)]
struct LoadedFace {
    face: Face,
    /// The file it was opened from, for [`TextRenderer::outlines`].
    file: FaceFile,
    family: String,
    /// Slanted: an italic or an oblique face.
    italic: bool,
    /// Set under `REPRISE_TEST_FONTS` for a face a family lookup found outside the test fonts (a
    /// face opened by path has none); [`crate::pins::stray`] reports it when the face draws.
    stray: Option<Box<str>>,
}

/// A sheared glyph's rows move right a pixel for each this many over the baseline.
const SHEAR_RISE: i32 = 4;

/// The glyph cache is bounded because clients pick the drawn text (titles); past this many entries
/// it is dropped and refilled.
const GLYPH_CAP: usize = 4096;

/// [`GLYPH_CAP`] for subpixel planes, each three times a grey glyph's bytes.
const LCD_CAP: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogFont {
    #[default]
    Ui,
    /// The second dialog font, `[fonts] shell_dlg`; the UI font stands in while it is unset.
    ShellDlg,
}

/// The last grapheme cluster boundary of `text` at or before byte `end`, so a cut keeps a
/// cluster whole even when its chars are drawn as separate glyphs.
fn cluster_floor(text: &str, end: usize) -> usize {
    (text.grapheme_indices(true))
        .map(|(i, g)| i + g.len())
        .take_while(|&e| e <= end)
        .last()
        .unwrap_or(0)
}

/// The byte length of the start `a` and `b` share, whole chars.
fn shared_start(a: &str, b: &str) -> usize {
    (a.char_indices().zip(b.chars()))
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((i, _), _)| i)
}

/// What one glyph draws: a char, a CJK char of a string guessed to be in a [`Lang`], an emoji
/// sequence the emoji face draws whole, as that glyph, or a glyph a run shaped to in the face in
/// its slot ([`shape::Shapers`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Piece {
    Char(char),
    Hinted(char, Lang),
    Emoji(u32),
    Shaped { face: u8, gid: u32 },
}

/// `rest` cut into [`Piece`]s, each with its byte offset from `at` and its text, as they draw
/// bold when `bold`.
struct Pieces<'t, 'r> {
    r: &'r TextRenderer,
    /// The language its CJK chars take: `None` until the first one asks [`TextRenderer::lang_for`]
    /// of `rest` as it was made.
    lang: Option<Option<Lang>>,
    whole: &'t str,
    rest: &'t str,
    at: usize,
    bold: bool,
    shaped: Option<Shaped<'t>>,
    /// Bytes of `rest` ahead that draw unshaped: the rest of a run no face shapes whole.
    plain: usize,
}

/// A shaped run [`Pieces`] is handing out: its text from byte `at`, its face's slot, its glyphs
/// and the next one's index.
struct Shaped<'t> {
    run: &'t str,
    at: usize,
    face: u8,
    glyphs: shape::Glyphs,
    next: usize,
}

impl<'t> Shaped<'t> {
    /// The next glyph with its byte offset and text: from its cluster to the next cluster, so the
    /// glyphs cover the run; a further glyph of the same cluster has no text.
    fn next(&mut self) -> Option<(usize, &'t str, Piece)> {
        let k = self.next;
        let &(cluster, gid) = self.glyphs.get(k)?;
        self.next += 1;
        let piece = Piece::Shaped {
            face: self.face,
            gid,
        };
        let start = if k == 0 { 0 } else { cluster as usize };
        if k > 0 && self.glyphs[k - 1].0 == cluster {
            return Some((self.at + start, &self.run[start..start], piece));
        }
        let end = (self.glyphs[k..].iter())
            .map(|g| g.0 as usize)
            .find(|&c| c > start)
            .unwrap_or(self.run.len());
        Some((self.at + start, &self.run[start..end], piece))
    }
}

impl<'t> Iterator for Pieces<'t, '_> {
    type Item = (usize, &'t str, Piece);

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(shaped) = &mut self.shaped {
            match shaped.next() {
                Some(piece) => return Some(piece),
                None => self.shaped = None,
            }
        }
        let mut chars = self.rest.chars();
        let ch = chars.next()?;
        if self.plain == 0 && shape::starts_run(ch) {
            let len = shape::run_len(self.rest);
            let run = &self.rest[..len];
            if let Some((face, glyphs)) = self.r.shaped(run, self.bold) {
                self.shaped = Some(Shaped {
                    run,
                    at: self.at,
                    face,
                    glyphs,
                    next: 0,
                });
                self.rest = &self.rest[len..];
                self.at += len;
                return self.next();
            }
            self.plain = len;
        }
        let sequence = chars
            .next()
            .filter(|&next| crate::emoji::continues(ch, next))
            .and_then(|_| {
                let cluster = self.rest.graphemes(true).next()?;
                let gid = self.r.emoji_font()?.sequence(cluster)?;
                Some((cluster, Piece::Emoji(gid)))
            });
        let (s, piece) = sequence.unwrap_or_else(|| {
            let lang = cjk(ch)
                .then(|| *self.lang.get_or_insert_with(|| self.r.lang_for(self.whole)))
                .flatten();
            let piece = lang.map_or(Piece::Char(ch), |lang| Piece::Hinted(ch, lang));
            (&self.rest[..ch.len_utf8()], piece)
        });
        let at = self.at;
        self.rest = &self.rest[s.len()..];
        self.at += s.len();
        self.plain = self.plain.saturating_sub(s.len());
        Some((at, s, piece))
    }
}

/// Which glyphs a renderer draws: text drawn as one coverage mask (under a glow) takes its
/// uncoloured glyphs in one pass and its colour glyphs in another.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    All,
    Mask,
    Colour,
}

/// (piece, bold, logical size, canvas scale). A `None` piece is the shared notdef entry; the face
/// is settled by the logical size alone.
type GlyphKey = (Option<Piece>, bool, u32, u32);

/// A glyph of a run as [`TextRenderer::pens`] places it.
struct Placed {
    /// Its byte offset in the run.
    at: usize,
    /// Its length in bytes.
    len: usize,
    /// The bytes of the grapheme cluster it draws part of.
    cluster: (usize, usize),
    /// Whether it sits in a right-to-left run.
    rtl: bool,
    piece: Piece,
    /// Its logical pen x.
    pen: i32,
    /// Its device pen x at the run's scale.
    dx: i32,
}

/// A cluster of a right-to-left run as [`TextRenderer::drawn`] gathers it: its first byte, its end
/// and its pieces.
type DrawnCluster<'t> = (usize, usize, Vec<(usize, &'t str, Piece)>);

/// A piece as [`TextRenderer::drawn`] orders it, with its byte offset, text and cluster.
struct Drawn<'t> {
    at: usize,
    text: &'t str,
    cluster: (usize, usize),
    piece: Piece,
    rtl: bool,
}

impl Placed {
    fn holds(&self, byte: usize) -> bool {
        (self.at..self.at + self.len).contains(&byte)
    }
}

/// The caret positions of a line laid out bidirectionally: each grapheme cluster, in byte order,
/// with its first byte, left and right x, and whether it sits in a right-to-left run.
struct Carets(Vec<(usize, i32, i32, bool)>, i32);

impl Carets {
    /// From `text` `placed`, each glyph at `x`, the last ending at `end`. A ligature of several
    /// grapheme clusters splits its width evenly between them, in reading order.
    fn new(text: &str, placed: &[Placed], end: i32, x: impl Fn(&Placed) -> i32) -> Carets {
        let mut drawn: Vec<((usize, usize), i32, i32, bool)> = Vec::new();
        for (i, g) in placed.iter().enumerate() {
            let right = placed.get(i + 1).map_or(end, &x);
            let same = i > 0 && placed[i - 1].cluster == g.cluster;
            match drawn.last_mut() {
                Some(span) if same => span.2 = right,
                _ => drawn.push((g.cluster, x(g), right, g.rtl)),
            }
        }
        let mut spans = Vec::with_capacity(drawn.len());
        for ((a, b), l, r, rtl) in drawn {
            let starts: Vec<usize> = (text[a..b].grapheme_indices(true))
                .map(|(i, _)| a + i)
                .collect();
            let n = starts.len().max(1) as i32;
            let edge = |k: i32| match rtl {
                true => r - k * (r - l) / n,
                false => l + k * (r - l) / n,
            };
            for (k, at) in (0..).zip(starts) {
                let (e0, e1) = (edge(k), edge(k + 1));
                spans.push((at, e0.min(e1), e0.max(e1), rtl));
            }
        }
        spans.sort_by_key(|s| s.0);
        Carets(spans, end)
    }

    /// The x of the caret before byte `at`, as [`TextRenderer::caret_x`] places it.
    fn at(&self, at: usize) -> i32 {
        let k = self.0.partition_point(|s| s.0 < at);
        match k.checked_sub(1).map(|k| self.0[k]) {
            Some((_, l, r, rtl)) => {
                if rtl {
                    l
                } else {
                    r
                }
            }
            None => match self.0.first() {
                Some(&(_, l, r, rtl)) => {
                    if rtl {
                        r
                    } else {
                        l
                    }
                }
                None => self.1,
            },
        }
    }
}

type LineMetrics = (i32, i32, i32);

/// A selection's highlight at a canvas scale, from [`TextRenderer::highlight`].
pub struct Highlight<'a> {
    /// The highlight as given, in logical pixels.
    pub rect: Rect,
    /// Its device pixels, out to the selected glyphs' ink.
    pub dev: Rect,
    s: i32,
    /// The logical pen of the whole line `text`, of which `sel` is selected.
    pen: i32,
    baseline: Option<i32>,
    line: Rect,
    text: &'a str,
    sel: std::ops::Range<usize>,
    bold: bool,
    size_px: u32,
    /// The selected glyphs' ink columns: logical ones at scale 1, then device ones at `s`.
    ink: Option<((i32, i32), (i32, i32))>,
    /// The device rows the selected glyphs ink.
    ink_rows: Option<(i32, i32)>,
    /// The device column past the ink of the glyph before the selection, and the first column of
    /// the ink of the glyph after it.
    beside: (Option<i32>, Option<i32>),
}

/// Of a selection's highlights, the one `bar` stands at an edge of, or the only one.
pub fn highlight_by<'h, 'a>(hls: &'h [Highlight<'a>], bar: Rect) -> Option<&'h Highlight<'a>> {
    if let [only] = hls {
        return Some(only);
    }
    hls.iter()
        .find(|h| bar.x == h.rect.x || bar.x == h.rect.right())
}

impl Highlight<'_> {
    /// Widened to hold a pixel (`s` device pixels) of highlight on each side of the selected ink
    /// that fits `rect` on that side at scale 1, up to the next glyph's ink, and above and below
    /// it, all within `room`, so that ink never meets the pixels past the highlight.
    pub fn clear_of_ink(mut self, room: Rect) -> Self {
        let Some(((l1, r1), (l, r))) = self.ink else {
            return self;
        };
        let (before, after) = self.beside;
        let (mut x0, mut x1) = (self.dev.x, self.dev.right());
        let (mut y0, mut y1) = (self.dev.y, self.dev.bottom());
        let s = self.s;
        if l1 >= self.rect.x {
            x0 = x0.min((l - s).max(s * room.x).max(before.unwrap_or(l - s)));
        }
        if r1 <= self.rect.right() {
            x1 = x1.max((r + s).min(s * room.right()).min(after.unwrap_or(r + s)));
        }
        if let Some((t, b)) = self.ink_rows {
            y0 = y0.min((t - s).max(s * room.y));
            y1 = y1.max((b + s).min(s * room.bottom()));
        }
        self.dev = Rect::new(x0, y0, x1 - x0, y1 - y0);
        self
    }

    /// Widened left to logical x `x`, so rows selected from their start share one left edge.
    pub fn starting_by(mut self, x: i32) -> Self {
        let x0 = self.dev.x.min(self.s * x);
        self.dev = Rect::new(x0, self.dev.y, self.dev.right() - x0, self.dev.height);
        self
    }

    /// Fill the highlight's device pixels within `clip` in `color`.
    pub fn fill(&self, c: &mut Canvas, clip: Rect, color: Color) {
        let r = self.dev.intersect(&clip.scaled(self.s));
        c.in_device_px(|c| c.fill_rect(r, color));
    }
}

/// A caret's bar: [`CaretBar::ground`] reads the canvas before the text is drawn, so the text's ink
/// is what changes by [`CaretBar::draw`]. The bar goes from its pen's column up to its width left,
/// or beside a selection's end, where it covers the fewest ink pixels, then highlight pixels, and
/// leaves that ink as it is.
pub struct CaretBar {
    bar: Rect,
    /// The device x of the bar's pen's column.
    x: i32,
    s: i32,
    want: i32,
    /// The device pixels of every place it may take, as they were before the text.
    area: Rect,
    ground: Vec<u32>,
    /// The selection's highlight in device pixels.
    hl: Rect,
}

impl CaretBar {
    /// The caret `bar` (logical, on its pen's column) within `clip`, at the end of `hl` it sits
    /// on, reading `c` under the places it may take.
    pub fn ground(c: &Canvas, bar: Rect, hl: Option<&Highlight>, clip: Rect) -> CaretBar {
        CaretBar::ground_at(c, bar, bar.x * c.scale(), hl, clip)
    }

    /// [`CaretBar::ground`] for a bar whose pen's column is device x `x`, from
    /// [`TextRenderer::caret_x`].
    pub fn ground_at(
        c: &Canvas,
        bar: Rect,
        x: i32,
        hl: Option<&Highlight>,
        clip: Rect,
    ) -> CaretBar {
        let s = c.scale();
        let b = Rect { x, ..bar.scaled(s) };
        let w = b.width;
        let (want, lo, hi) = match hl {
            Some(h) if bar.x == h.rect.x => (h.dev.x - w, h.dev.x - 2 * w, b.x),
            Some(h) if bar.x >= h.rect.right() => {
                let end = h.dev.right();
                (end, b.x - w, end.max(b.x) + w)
            }
            _ => (b.x, b.x - w, b.x),
        };
        let (lo, hi) = (lo.max(s * clip.x), hi.min(s * clip.right() - w));
        let (dw, dh) = c.device_size();
        let area = Rect::new(lo, b.y, (hi + w - lo).max(0), b.height)
            .intersect(&Rect::new(0, 0, dw as i32, dh as i32));
        let ground = rows(area).map(|(x, y)| pixel(c, x, y)).collect();
        let hl = hl.map_or_else(Rect::default, |h| h.dev);
        CaretBar {
            bar,
            x,
            s,
            want,
            area,
            ground,
            hl,
        }
    }

    /// Whether the text drew device pixel (`x`, `y`) since [`CaretBar::ground`].
    fn inked(&self, c: &Canvas, x: i32, y: i32) -> bool {
        let a = self.area;
        a.contains(x, y) && self.ground[((y - a.y) * a.width + x - a.x) as usize] != pixel(c, x, y)
    }

    /// Its device pixels in `c`.
    fn place(&self, c: &Canvas) -> Rect {
        let b = Rect {
            x: self.x,
            ..self.bar.scaled(self.s)
        };
        let cost = |x: i32| {
            let (mut ink, mut lit) = (0, 0);
            for (x, y) in rows(Rect { x, ..b }) {
                if self.inked(c, x, y) {
                    ink += 1;
                } else if self.hl.contains(x, y) {
                    lit += 1;
                }
            }
            (ink, lit, (x - self.want).abs(), x > self.want)
        };
        let a = self.area;
        let x = (a.x..=a.right() - b.width).min_by_key(|&x| cost(x));
        let (dw, dh) = c.device_size();
        Rect {
            x: x.unwrap_or(b.x),
            ..b
        }
        .intersect(&Rect::new(0, 0, dw as i32, dh as i32))
    }

    /// Draw it on `c`: inverting the paper, on the highlight in the inverse of `lit`, the
    /// selected text's colour, so lit ink beside it keeps its contrast.
    pub fn draw(&self, c: &mut Canvas, lit: Color) {
        let inverse = |v: u32| Color::rgb((!v >> 16) as u8, (!v >> 8) as u8, !v as u8);
        let on_hl = inverse(lit.argb());
        let px: Vec<(i32, i32, Color)> = rows(self.place(c))
            .filter(|&(x, y)| !self.inked(c, x, y))
            .map(|(x, y)| {
                let color = if self.hl.contains(x, y) {
                    on_hl
                } else {
                    inverse(pixel(c, x, y))
                };
                (x, y, color)
            })
            .collect();
        c.in_device_px(|c| {
            for (x, y, color) in px {
                c.fill_rect(Rect::new(x, y, 1, 1), color);
            }
        });
    }

    /// The logical rect of every place it may take, for [`Canvas::report_caret`]: a redraw of
    /// that rect alone reads the ink that picks the place, and changes nothing outside it.
    pub fn reach(&self) -> Rect {
        let s = self.s;
        let b = Rect {
            x: self.x,
            ..self.bar.scaled(s)
        };
        let dev = self.area.join(&b);
        let (x0, x1) = (dev.x.div_euclid(s), (dev.right() + s - 1).div_euclid(s));
        Rect::new(x0, self.bar.y, x1 - x0, self.bar.height)
    }
}

/// Which glyphs a [`TextRenderer`] measures: equal for a renderer and the variants sharing its
/// glyph cache, unequal for any renderer loaded since. A held stamp keeps its id from being reused.
#[derive(Clone, Debug)]
pub struct FaceStamp(std::rc::Weak<RefCell<FxHashMap<GlyphKey, Glyph>>>);

impl PartialEq for FaceStamp {
    fn eq(&self, other: &FaceStamp) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl Eq for FaceStamp {}

/// The pixels of `r`, row by row.
fn rows(r: Rect) -> impl Iterator<Item = (i32, i32)> {
    (r.y..r.bottom()).flat_map(move |y| (r.x..r.right()).map(move |x| (x, y)))
}

/// Device pixel (`x`, `y`) of `c`, which lies on it.
fn pixel(c: &Canvas, x: i32, y: i32) -> u32 {
    c.pixels[y as usize * c.device_size().0 as usize + x as usize]
}

/// The font files a [`TextRenderer`] draws with.
#[derive(Default)]
struct Faces {
    regular: Option<LoadedFace>,
    bold: Option<LoadedFace>,
    shell_dlg: Option<Box<TextRenderer>>,
    /// The UI face draws at `n / d` of the px asked for ([`FontConfig::face_scale`]).
    face_scale: Option<[u32; 2]>,
}

impl Faces {
    fn read(cfg: &FontConfig) -> Faces {
        let library = match Library::init() {
            Ok(l) => Some(l),
            Err(e) => {
                log::warn!("FreeType init failed: {e}; text will not be drawn");
                None
            }
        };
        let style = if cfg.italic {
            fontdb::Style::Italic
        } else {
            fontdb::Style::Normal
        };
        let (regular, bold) = match &library {
            Some(lib) => {
                if cfg.full_hinting {
                    full_hinting(lib);
                }
                let db = system_fonts(&cfg.family);
                load_faces(lib, &db, &cfg.family, true, style)
            }
            None => (None, None),
        };
        if regular.is_none() {
            log::warn!("no usable font found; text will not be drawn");
        }
        let face_scale = regular.as_ref().and_then(|f| {
            (cfg.face_scale.iter())
                .find(|(family, _)| *family == f.family)
                .map(|&(_, k)| k)
        });
        let mut faces = Faces {
            regular,
            bold,
            shell_dlg: None,
            face_scale,
        };
        if let Some(second) = (cfg.shell_dlg.as_deref()).and_then(|spec| load_shell_dlg(spec, cfg))
        {
            faces.add_shell_dlg(second);
        }
        faces
    }

    fn add_shell_dlg(&mut self, mut second: TextRenderer) {
        second.line_faces = (self.regular.as_ref())
            .zip(self.bold.as_ref())
            .map(|(r, b)| (r.face.clone(), b.face.clone()));
        second.metrics.borrow_mut().clear();
        second.lead = 1;
        self.shell_dlg = Some(Box::new(second));
    }
}

pub struct TextRenderer {
    /// Read from `config` on first use, as [`TextRenderer::deferred`] says.
    faces: OnceCell<Faces>,
    antialias: bool,
    /// Shared with its [`TextRenderer::inked`], [`TextRenderer::without_colour`] and
    /// [`TextRenderer::colour_only`] variants, which draw the same glyphs.
    cache: Rc<RefCell<FxHashMap<GlyphKey, Glyph>>>,
    /// Subpixel planes of the cached glyphs, `None` for one that draws grey; shared like `cache`.
    lcd: Rc<RefCell<FxHashMap<GlyphKey, Option<lcd::LcdGlyph>>>>,
    /// (ascender, descender, line height) per (bold, size); asked of FreeType once because a size
    /// change invalidates the face's hinting state.
    metrics: RefCell<FxHashMap<(bool, u32), LineMetrics>>,
    /// The (regular, bold) faces line metrics come from when not this renderer's own: the second
    /// dialog font takes the UI font's so both sit on one baseline.
    line_faces: Option<(Face, Face)>,
    lead: i32,
    fallback: RefCell<FallbackCache<FaceFile, Face>>,
    fallback_mono: RefCell<FallbackCache<FaceFile, Face>>,
    fallback_lib: std::cell::OnceCell<Option<Library>>,
    /// The config [`TextRenderer::load`] read, which [`TextRenderer::italic`] loads slanted.
    config: Option<FontConfig>,
    /// Glyphs lean as [`Glyph::sheared`] draws them: the italic of a family without one.
    sheared: bool,
    italic: std::cell::OnceCell<Option<Box<TextRenderer>>>,
    /// Sizes are an output's device px on a scale-1 canvas at another scale
    /// ([`TextRenderer::for_output`]): bitmap fallback strikes are off.
    prescaled: bool,
    for_output: std::cell::OnceCell<Box<TextRenderer>>,
    /// Every glyph from this face, a char it lacks as its notdef: a font file's own sample.
    own_glyphs: bool,
    /// The colour emoji face emoji draw from, once found.
    emoji: OnceCell<Rc<EmojiFont>>,
    /// Colour glyphs draw as their coverage in the text's ink ([`TextRenderer::inked`]).
    ink_emoji: bool,
    pass: Pass,
    /// The inked, without-colour, colour-only, paragraph, language and subpixel variants, made on
    /// first use.
    variants: [OnceCell<Box<TextRenderer>>; 9],
    /// Smoothed text on an opaque scale-1 canvas draws in this subpixel order
    /// ([`TextRenderer::for_target`]).
    subpixel: Option<Lcd>,
    /// Smoothed text draws at this contrast; `None` takes [`current_contrast`].
    contrast: Option<Contrast>,
    /// Lines draw as paragraphs this way, right to left when true; `None` takes each line's first
    /// strong character ([`TextRenderer::paragraph`]).
    para: Option<bool>,
    /// The faces runs shaped in, whose slots [`Piece::Shaped`] names; shared with `cache`.
    shapers: Rc<RefCell<shape::Shapers>>,
    /// Every string's CJK chars take this language ([`TextRenderer::lang_of`]), else their own
    /// string's guess.
    lang: Option<Lang>,
}

fn coverage(bm: &freetype::Bitmap) -> Vec<u8> {
    use freetype::bitmap::PixelMode;
    let (w, h, pitch) = (bm.width() as usize, bm.rows() as usize, bm.pitch());
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let bits = match bm.pixel_mode() {
        Ok(PixelMode::Mono) => 1,
        Ok(PixelMode::Gray2) => 2,
        Ok(PixelMode::Gray4) => 4,
        Ok(PixelMode::Bgra) => 32,
        _ => 8,
    };
    let buf = bm.buffer();
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let row_start = if pitch >= 0 {
            y * pitch as usize
        } else {
            (h - 1 - y) * (-pitch) as usize
        };
        for x in 0..w {
            let at = |i: usize| buf.get(row_start + i).copied().unwrap_or(0);
            out[y * w + x] = if bits == 32 {
                at(4 * x + 3)
            } else {
                let bit = x * bits;
                let max = (1u16 << bits) - 1;
                let v = u16::from(at(bit / 8)) >> (8 - bits - bit % 8) & max;
                (v * 255 / max) as u8
            };
        }
    }
    out
}

/// The families [`TextRenderer::monospace`] tries, in turn.
pub const MONOSPACE: [&str; 3] = ["Lucida Console", "Liberation Mono", "DejaVu Sans Mono"];

impl TextRenderer {
    /// The fixed-pitch face plain text is set in at `px`: Lucida Console drawn hinted monochrome,
    /// else Liberation Mono or DejaVu Sans Mono antialiased, as a fallback mono blotches
    /// monochrome at 13 px.
    pub fn monospace(px: u32) -> TextRenderer {
        let cfg = |antialias| FontConfig {
            family: MONOSPACE.map(String::from).to_vec(),
            size_px: px,
            antialias,
            italic: false,
            full_hinting: false,
            shell_dlg: None,
            face_scale: Vec::new(),
        };
        let mono = TextRenderer::load(&cfg(false));
        if mono.has_face("Lucida Console") {
            mono
        } else {
            TextRenderer::load(&cfg(true))
        }
    }

    pub fn load(cfg: &FontConfig) -> TextRenderer {
        let r = TextRenderer::deferred(cfg);
        r.read_fonts();
        r
    }

    /// [`TextRenderer::load`] that reads the fonts when text is first measured or drawn, for a
    /// program that may never show a window.
    pub fn deferred(cfg: &FontConfig) -> TextRenderer {
        let mut r = TextRenderer::with_faces(None, None, cfg.antialias);
        r.faces = OnceCell::new();
        r.config = Some(cfg.clone());
        r
    }

    /// Reads a [`TextRenderer::deferred`] one's fonts now, ahead of a window about to open.
    pub fn read_fonts(&self) {
        self.faces();
    }

    fn faces(&self) -> &Faces {
        (self.faces).get_or_init(|| self.config.as_ref().map(Faces::read).unwrap_or_default())
    }

    fn faces_mut(&mut self) -> &mut Faces {
        self.faces();
        self.faces.get_mut().expect("faces were just read")
    }

    /// Whether the fonts were read, for tests of a [`TextRenderer::deferred`] one.
    #[doc(hidden)]
    pub fn has_read_fonts(&self) -> bool {
        self.faces.get().is_some()
    }

    fn with_faces(
        regular: Option<LoadedFace>,
        bold: Option<LoadedFace>,
        antialias: bool,
    ) -> TextRenderer {
        TextRenderer {
            faces: OnceCell::from(Faces {
                regular,
                bold,
                ..Faces::default()
            }),
            antialias,
            cache: Rc::default(),
            lcd: Rc::default(),
            metrics: RefCell::default(),
            line_faces: None,
            lead: 0,
            fallback: RefCell::new(FallbackCache::default()),
            fallback_mono: RefCell::new(FallbackCache::default()),
            fallback_lib: std::cell::OnceCell::new(),
            config: None,
            sheared: false,
            italic: std::cell::OnceCell::new(),
            prescaled: false,
            for_output: std::cell::OnceCell::new(),
            own_glyphs: false,
            emoji: OnceCell::new(),
            ink_emoji: false,
            pass: Pass::All,
            variants: Default::default(),
            para: None,
            shapers: Rc::default(),
            lang: None,
            subpixel: None,
            contrast: None,
        }
    }

    /// Face `index` of the font file at `path`, antialiased, drawing only its own glyphs; `None`
    /// when FreeType cannot open it.
    pub fn from_file(path: &std::path::Path, index: u32) -> Option<TextRenderer> {
        let lib = Library::init().ok()?;
        let face = fonts::open_face(&lib, path, index).ok()?;
        let loaded = LoadedFace {
            family: face.family_name().unwrap_or_default(),
            file: (path.to_path_buf(), index),
            italic: false,
            stray: None,
            face,
        };
        let mut t = TextRenderer::with_faces(Some(loaded.clone()), Some(loaded), true);
        t.own_glyphs = true;
        Some(t)
    }

    /// These faces for a host that draws text at an output's device size on a scale-1 canvas
    /// (sizes from `theme.scaled(scale)`): off scale 1 a char the UI face lacks draws from the
    /// outline face, as on a canvas at `scale`. Itself at scale 1.
    pub fn for_output(&self, scale: i32) -> &TextRenderer {
        if scale <= 1 || self.prescaled {
            return self;
        }
        self.for_output
            .get_or_init(|| Box::new(self.prescaled_copy()))
    }

    /// These faces for a host drawing for `target`: [`TextRenderer::for_output`] at its scale, and
    /// on a target with a subpixel order, smoothed text on an opaque scale-1 canvas in that order.
    pub fn for_target(&self, target: Target) -> &TextRenderer {
        match target.lcd() {
            None => self.for_output(target.scale()),
            Some(order) if self.subpixel == Some(order) => self,
            Some(order) => {
                let slot = 7 + usize::from(order == Lcd::Bgr);
                self.variant(slot, |t| t.subpixel = Some(order))
            }
        }
    }

    /// These faces drawing smoothed text at `level` whatever [`set_contrast`] says.
    pub fn with_contrast(&self, level: Contrast) -> TextRenderer {
        self.copy_with(&|t| t.contrast = Some(level))
    }

    /// The contrast smoothed text draws at here.
    pub(crate) fn contrast(&self) -> Contrast {
        self.contrast.unwrap_or_else(current_contrast)
    }

    fn prescaled_copy(&self) -> TextRenderer {
        self.copy_with(&|t| t.prescaled = true)
    }

    /// These faces with empty caches, its second dialog font copied alike, then `set`.
    fn copy_with(&self, set: &impl Fn(&mut TextRenderer)) -> TextRenderer {
        let faces = self.faces();
        let mut t = TextRenderer::with_faces(None, None, self.antialias);
        t.faces = OnceCell::from(Faces {
            regular: faces.regular.clone(),
            bold: faces.bold.clone(),
            shell_dlg: (faces.shell_dlg.as_ref()).map(|s| Box::new(s.copy_with(set))),
            face_scale: faces.face_scale,
        });
        t.line_faces = self.line_faces.clone();
        t.lead = self.lead;
        t.config = self.config.clone();
        t.sheared = self.sheared;
        t.prescaled = self.prescaled;
        t.own_glyphs = self.own_glyphs;
        t.ink_emoji = self.ink_emoji;
        t.pass = self.pass;
        t.para = self.para;
        t.lang = self.lang;
        t.subpixel = self.subpixel;
        t.contrast = self.contrast;
        set(&mut t);
        t
    }

    /// This renderer, sharing its glyph cache, changed by `set`; made once per `slot`.
    fn variant(&self, slot: usize, set: impl Fn(&mut TextRenderer)) -> &TextRenderer {
        self.variants[slot].get_or_init(|| {
            let mut t = self.copy_with(&set);
            t.cache = Rc::clone(&self.cache);
            t.lcd = Rc::clone(&self.lcd);
            t.shapers = Rc::clone(&self.shapers);
            Box::new(t)
        })
    }

    /// These faces with colour glyphs drawn as their coverage in the text's ink: greyed or etched
    /// text, a shadow.
    pub fn inked(&self) -> &TextRenderer {
        match self.ink_emoji {
            true => self,
            false => self.variant(0, |t| t.ink_emoji = true),
        }
    }

    /// These faces drawing only glyphs without colour: text drawn as a coverage mask, whose colour
    /// glyphs [`TextRenderer::colour_only`] then draws over it.
    pub fn without_colour(&self) -> &TextRenderer {
        match self.pass {
            Pass::Mask => self,
            _ => self.variant(1, |t| t.pass = Pass::Mask),
        }
    }

    /// These faces drawing only colour glyphs, where [`TextRenderer::without_colour`] left them.
    pub fn colour_only(&self) -> &TextRenderer {
        match self.pass {
            Pass::Colour => self,
            _ => self.variant(2, |t| t.pass = Pass::Colour),
        }
    }

    /// These faces laying out each line as part of a paragraph that runs right to left when
    /// `rtl`, else left to right: the rows a long line wraps into take the line's direction.
    pub fn paragraph(&self, rtl: bool) -> &TextRenderer {
        match self.para {
            Some(r) if r == rtl => self,
            _ => self.variant(3 + usize::from(rtl), |t| t.para = Some(rtl)),
        }
    }

    /// These faces drawing every string's CJK chars in `text`'s language: a part of `text` (a
    /// wrapped row, a prefix measured for a caret) draws and measures as it does in `text`.
    pub fn lang_of(&self, text: &str) -> &TextRenderer {
        self.pinned(self.lang_for(text))
    }

    /// These faces with every string's CJK chars in `lang`, or this renderer for `None`.
    pub fn pinned(&self, lang: Option<Lang>) -> &TextRenderer {
        match lang {
            None => self,
            l if l == self.lang => self,
            Some(Lang::Ja) => self.variant(5, |t| t.lang = Some(Lang::Ja)),
            Some(Lang::Ko) => self.variant(6, |t| t.lang = Some(Lang::Ko)),
        }
    }

    /// A stub renderer whose 漢, 字 and の are `hinted` px wide in Japanese and `plain` px wide
    /// unhinted, so a measure shows which pieces it took. Every glyph inks one pixel at its pen,
    /// and it and its Japanese variant draw lines at 11 px.
    #[cfg(test)]
    pub(crate) fn cjk_stub(plain: i32, hinted: i32) -> TextRenderer {
        let r = TextRenderer::stub(11, |_| 5);
        for ch in ['漢', '字', 'の'] {
            for (piece, advance) in [
                (Piece::Char(ch), plain),
                (Piece::Hinted(ch, Lang::Ja), hinted),
            ] {
                let g = Glyph {
                    bitmap: vec![255],
                    width: 1,
                    height: 1,
                    top: 1,
                    advance,
                    ..Glyph::EMPTY
                };
                r.cache.borrow_mut().insert((Some(piece), false, 11, 1), g);
            }
        }
        for t in [&r, r.pinned(Some(Lang::Ja))] {
            t.metrics.borrow_mut().insert((false, 11), (9, -2, 13));
        }
        r
    }

    /// The language `text`'s CJK chars draw in: this renderer's own, else [`Lang::guess`].
    pub(crate) fn lang_for(&self, text: &str) -> Option<Lang> {
        self.lang.or_else(|| Lang::guess(text))
    }

    /// The advances of `text` up to each piece's end, from the start, with that end's byte: the
    /// widths [`TextRenderer::measure`] gives those prefixes.
    pub(crate) fn prefix_widths(&self, text: &str, bold: bool, size_px: u32) -> Vec<(usize, i32)> {
        let (mut x, mut end) = (0, 0);
        let ends = self.pieces(text, bold).map(|(at, s, p)| {
            x += self.piece_advance(p, bold, size_px);
            // A further glyph of a cluster has no text and ends where the cluster's first did.
            end = end.max(at + s.len());
            (end, x)
        });
        std::iter::once((0, 0)).chain(ends).collect()
    }

    /// Whether `text` lays out through the bidi algorithm ([`bidi`]), not in its own order.
    pub(crate) fn bidi(&self, text: &str) -> bool {
        self.para == Some(true) || has_rtl(text)
    }

    fn set_prescaled(&mut self) {
        self.prescaled = true;
        if let Some(s) = self.faces_mut().shell_dlg.as_mut() {
            s.set_prescaled();
        }
    }

    /// These families' italic or oblique faces, loaded on first use; a family without one has
    /// its upright glyphs sheared. Itself when it is slanted already or was not loaded from a
    /// config.
    pub fn italic(&self) -> &TextRenderer {
        let Some(cfg) = self.config.as_ref().filter(|c| !c.italic) else {
            return self;
        };
        self.italic
            .get_or_init(|| {
                let cfg = FontConfig {
                    italic: true,
                    ..cfg.clone()
                };
                let mut t = TextRenderer::load(&cfg);
                t.sheared = !t.faces().regular.as_ref().is_some_and(|f| f.italic);
                t.ink_emoji = self.ink_emoji;
                if self.prescaled {
                    t.set_prescaled();
                }
                t.faces().regular.is_some().then(|| Box::new(t))
            })
            .as_deref()
            .unwrap_or(self)
    }

    pub fn with_shell_dlg(mut self, second: TextRenderer) -> TextRenderer {
        self.faces_mut().add_shell_dlg(second);
        self
    }

    /// Blank columns this font's glyphs start with before their ink, beyond the UI font's (0 for
    /// the UI font, 1 for the second dialog font).
    pub fn lead(&self) -> i32 {
        self.lead
    }

    pub fn dialog(&self, font: DialogFont) -> &TextRenderer {
        match (font, &self.faces().shell_dlg) {
            (DialogFont::ShellDlg, Some(second)) => second,
            _ => self,
        }
    }

    pub fn has_shell_dlg(&self) -> bool {
        self.faces().shell_dlg.is_some()
    }

    /// A faceless renderer whose printable ASCII glyphs are `advance(ch)` px wide and ink one pixel
    /// at the pen; layout tests use it as a second dialog font.
    #[doc(hidden)]
    pub fn stub(size_px: u32, advance: impl Fn(char) -> i32) -> TextRenderer {
        let r = TextRenderer::with_faces(None, None, false);
        {
            let mut cache = r.cache.borrow_mut();
            for ch in ' '..='~' {
                for bold in [false, true] {
                    let ink = ch != ' ';
                    let g = Glyph {
                        bitmap: if ink { vec![255] } else { Vec::new() },
                        width: ink as usize,
                        height: ink as usize,
                        left: 0,
                        top: 1,
                        advance: advance(ch),
                        smooth: false,
                        colour: None,
                        source: None,
                    };
                    cache.insert((Some(Piece::Char(ch)), bold, size_px, 1), g);
                }
            }
        }
        r
    }

    #[cfg(test)]
    pub(crate) fn fontless() -> TextRenderer {
        TextRenderer::with_faces(None, None, false)
    }

    /// The characters the regular face maps, in code point order; none without a face.
    pub fn chars(&self) -> Vec<char> {
        let Some(face) = self.face(false) else {
            return Vec::new();
        };
        face.chars()
            .filter_map(|(code, _)| char::from_u32(code as u32))
            .collect()
    }

    pub fn has_face(&self, family: &str) -> bool {
        (self.faces().regular.as_ref()).is_some_and(|f| f.family == family)
    }

    #[cfg(test)]
    pub(crate) fn is_italic(&self) -> bool {
        self.faces().regular.as_ref().is_some_and(|f| f.italic)
    }

    fn loaded(&self, bold: bool) -> Option<&LoadedFace> {
        let faces = self.faces();
        let f = if bold { &faces.bold } else { &faces.regular };
        f.as_ref()
    }

    fn face(&self, bold: bool) -> Option<&Face> {
        self.loaded(bold).map(|l| &l.face)
    }

    /// The face a glyph at logical `size_px` comes from, with the strike (ppem) to scale up for a
    /// bitmap font. A bitmap font is used only at whole multiples of a strike, nearest neighbour;
    /// any other size is set in the UI font. The choice goes by logical size so `measure` and
    /// `draw` agree at every scale.
    fn source(&self, bold: bool, size_px: u32) -> Option<(&Face, Option<u32>)> {
        let face = self.face(bold)?;
        if face.is_scalable() {
            return Some((face, None));
        }
        let strike = strike_ppems(face)
            .filter(|&p| p > 0 && size_px.is_multiple_of(p))
            .max();
        Some(match (strike, &self.line_faces) {
            (Some(p), _) => (face, Some(p)),
            (None, Some((regular, b))) => (if bold { b } else { regular }, None),
            (None, None) => (face, None),
        })
    }

    /// The px the faces load at for text asked for at `size_px`.
    fn face_px(&self, size_px: u32) -> u32 {
        match self.faces().face_scale {
            Some([n, d]) if d > 0 => ((size_px * n + d / 2) / d).max(1),
            _ => size_px,
        }
    }

    fn rasterize(
        &self,
        face: &Face,
        index: u32,
        size_px: u32,
        strike: Option<u32>,
        smooth: bool,
    ) -> Option<Glyph> {
        let (load_px, k) = match strike {
            Some(p) => (p, size_px / p),
            None => (self.face_px(size_px), 1),
        };
        face.set_pixel_sizes(0, load_px).ok()?;
        let target = if smooth {
            LoadFlag::TARGET_NORMAL
        } else {
            LoadFlag::TARGET_MONO
        };
        face.load_glyph(index, LoadFlag::RENDER | target).ok()?;
        let slot = face.glyph();
        let bm = slot.bitmap();
        // An embedded bitmap leaves the slot's outline empty.
        let outline = smooth && strike.is_none() && slot.raw().outline.n_contours > 0;
        let glyph = Glyph {
            bitmap: coverage(&bm),
            width: bm.width() as usize,
            height: bm.rows() as usize,
            left: slot.bitmap_left(),
            top: slot.bitmap_top(),
            advance: (slot.advance().x >> 6) as i32,
            smooth,
            colour: None,
            source: outline.then(|| lcd::Source {
                face: face.clone(),
                index,
                px: load_px,
            }),
        };
        Some(if k > 1 {
            glyph.scaled(k as usize)
        } else {
            glyph
        })
    }

    fn with_glyph<R>(
        &self,
        ch: char,
        bold: bool,
        size_px: u32,
        scale: u32,
        f: impl FnOnce(&Glyph) -> R,
    ) -> Option<R> {
        self.with_piece(Piece::Char(ch), bold, size_px, scale, f)
    }

    /// Run `f` with the glyph for `piece` at `size_px` on a canvas at `scale`, caching it. A char
    /// FreeType rejects caches as [`Glyph::EMPTY`]. `None` only when there is no face. A char
    /// shown as emoji by default draws from the colour emoji face when it has it.
    fn with_piece<R>(
        &self,
        piece: Piece,
        bold: bool,
        size_px: u32,
        scale: u32,
        f: impl FnOnce(&Glyph) -> R,
    ) -> Option<R> {
        let mut key = (Some(piece), bold, size_px, scale);
        if let Some(g) = self.cache.borrow().get(&key) {
            return Some(f(g));
        }
        let (face, strike) = self.source(bold, size_px)?;
        let (ch, lang) = match piece {
            Piece::Char(ch) => (ch, None),
            Piece::Hinted(ch, lang) => (ch, Some(lang)),
            Piece::Emoji(gid) => {
                let glyph = self.colour_glyph(gid, bold, size_px, scale);
                return Some(self.cached(key, glyph.unwrap_or(Glyph::EMPTY), f));
            }
            Piece::Shaped { face, gid } => {
                let glyph = self.shaped_glyph(face, gid, bold, size_px * scale);
                return Some(self.cached(key, glyph.unwrap_or(Glyph::EMPTY), f));
            }
        };
        let emoji = self.emoji_char(ch);
        if let Some(glyph) = emoji.and_then(|gid| self.colour_glyph(gid, bold, size_px, scale)) {
            return Some(self.cached(key, glyph, f));
        }
        let index = face.get_char_index(ch as usize);
        // A char the UI face lacks comes from a fallback face: a bitmap face in mono when
        // `antialias` is off, a strike fits and the text is drawn at scale 1, else an outline
        // face smoothed (an outline CJK face in mono ink at 11 px loses its strokes).
        let fallback = match index {
            Some(_) => None,
            None if self.own_glyphs || no_fallback(ch) => None,
            None => {
                let strike = self.fallback_face(ch, bold, true, lang).and_then(|fb| {
                    let p = fallback_strike(strike_ppems(&fb), size_px)?;
                    Some((fb, p))
                });
                let outline = |px: u32| {
                    let fb = self.fallback_face(ch, bold, false, lang)?;
                    let index = fb.get_char_index(ch as usize)?;
                    self.rasterize(&fb, index, px, None, true)
                };
                match fallback_draw(strike.as_ref().map(|s| s.1), size_px, scale) {
                    FallbackDraw::Strike(p) => strike
                        .and_then(|(fb, _)| {
                            let index = fb.get_char_index(ch as usize)?;
                            self.rasterize(&fb, index, p, Some(p), false)
                        })
                        .or_else(|| outline(size_px)),
                    FallbackDraw::Outline(px) => outline(px),
                }
            }
        };
        if index.is_none() && fallback.is_none() {
            key.0 = None;
            if let Some(g) = self.cache.borrow().get(&key) {
                return Some(f(g));
            }
        }
        if fallback.is_none()
            && let Some(stray) = self.loaded(bold).and_then(|l| l.stray.as_deref())
        {
            crate::pins::stray(stray);
        }
        let glyph = match fallback {
            Some(g) => g,
            None => self
                .rasterize(
                    face,
                    index.unwrap_or(0),
                    size_px * scale,
                    strike,
                    self.antialias,
                )
                .unwrap_or(Glyph::EMPTY),
        };
        let glyph = if self.sheared { glyph.sheared() } else { glyph };
        Some(self.cached(key, glyph, f))
    }

    /// Glyph `gid` of the face in shaping slot `slot` at device `px`: drawn as the UI face draws
    /// its text, or a fallback face's smoothed, as [`TextRenderer::with_piece`] draws a char.
    fn shaped_glyph(&self, slot: u8, gid: u32, bold: bool, px: u32) -> Option<Glyph> {
        let shapers = self.shapers.borrow();
        let (_, face, ui) = shapers.face(slot)?;
        if ui && let Some(stray) = self.loaded(bold).and_then(|l| l.stray.as_deref()) {
            crate::pins::stray(stray);
        }
        let smooth = !ui || self.antialias;
        let glyph = self.rasterize(face, gid, px, None, smooth)?;
        Some(if self.sheared { glyph.sheared() } else { glyph })
    }

    /// Draw `g`'s subpixel plane in `order` with its pen and baseline at device `origin`, when it
    /// has one and every pixel it can reach is opaque; whether it drew.
    #[expect(clippy::too_many_arguments)]
    fn draw_lcd(
        &self,
        canvas: &mut Canvas,
        key: GlyphKey,
        g: &Glyph,
        origin: (i32, i32),
        order: crate::raster::Lcd,
        color: Color,
        clip: Rect,
    ) -> bool {
        let mut planes = self.lcd.borrow_mut();
        if !planes.contains_key(&key) {
            if planes.len() >= LCD_CAP {
                planes.clear();
            }
            let plane = g
                .source
                .as_ref()
                .and_then(|src| lcd::rasterize_lcd(src, self.sheared));
            planes.insert(key, plane);
        }
        let Some(Some(l)) = planes.get(&key) else {
            return false;
        };
        let (x, y) = (origin.0 + l.left, origin.1 - l.top);
        let reach = Rect::new(x, y, l.width as i32, l.height as i32);
        if !canvas.opaque_under(reach.intersect(&clip.scaled(canvas.scale()))) {
            return false;
        }
        let (w, h) = (l.width, l.height);
        let map = contrast::curve(self.contrast(), color).unwrap_or(&lcd::LINEAR);
        canvas.blit_mask_lcd(x, y, w, h, &l.plane, order, color, map, clip);
        true
    }

    fn cached<R>(&self, key: GlyphKey, glyph: Glyph, f: impl FnOnce(&Glyph) -> R) -> R {
        let r = f(&glyph);
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= GLYPH_CAP {
            cache.clear();
            self.lcd.borrow_mut().clear();
        }
        cache.insert(key, glyph);
        r
    }

    /// The colour emoji face, when one is installed; none for a font file's own sample.
    fn emoji_font(&self) -> Option<&EmojiFont> {
        if self.own_glyphs {
            return None;
        }
        if let Some(font) = self.emoji.get() {
            return Some(font);
        }
        let found = EmojiFont::shared().filter(|f| f.has_colour())?;
        Some(self.emoji.get_or_init(|| found))
    }

    /// The emoji face's glyph for `ch` when `ch` shows as emoji by default.
    fn emoji_char(&self, ch: char) -> Option<u32> {
        if !crate::emoji::presents_as_emoji(ch) {
            return None;
        }
        self.emoji_font()?.char_glyph(ch)
    }

    /// The emoji face's glyph `gid` as text at `size_px` on a canvas at `scale`: em-sized, shrunk
    /// to the line's height, and moved down or up into the line when it would ink past it.
    fn colour_glyph(&self, gid: u32, bold: bool, size_px: u32, scale: u32) -> Option<Glyph> {
        let font = self.emoji_font()?;
        let ppem = size_px * scale;
        let (ascent, descent, _) = self.line_metrics(bold, ppem)?;
        let g = font.text_glyph(gid, ppem, (ascent - descent).max(1) as u32)?;
        if let Some(stray) = font.stray() {
            crate::pins::stray(stray);
        }
        let (width, height) = (g.pixels.width as usize, g.pixels.height as usize);
        let pixels = g.pixels.pixels;
        Some(Glyph {
            bitmap: pixels.iter().map(|p| (p >> 24) as u8).collect(),
            width,
            height,
            left: g.left,
            top: g.top.min(ascent).max(descent + height as i32),
            advance: g.advance,
            smooth: true,
            colour: Some(pixels.into()),
            source: None,
        })
    }

    /// `text` cut into the pieces its glyphs draw.
    fn pieces<'t>(&self, text: &'t str, bold: bool) -> Pieces<'t, '_> {
        self.pieces_in(text, None, bold)
    }

    /// [`TextRenderer::pieces`] of `text` whose CJK chars take `lang` when it is `Some`: the
    /// language of the string `text` is part of.
    fn pieces_in<'t>(
        &self,
        text: &'t str,
        lang: Option<Option<Lang>>,
        bold: bool,
    ) -> Pieces<'t, '_> {
        #[cfg(test)]
        scanned(text.len());
        Pieces {
            r: self,
            lang,
            whole: text,
            rest: text,
            at: 0,
            bold,
            shaped: None,
            plain: 0,
        }
    }

    /// The slot of the face that draws all of `run` bold when `bold`, and the glyphs `run` shapes
    /// to there ([`shape::Shapers::shape`]): the UI face when it is scalable and has every
    /// character, else the fallback face for its first character when that one has them all.
    fn shaped(&self, run: &str, bold: bool) -> Option<(u8, shape::Glyphs)> {
        let covers = |f: &Face| {
            (run.chars()).all(|c| shape::dropped(c) || f.get_char_index(c as usize).is_some())
        };
        let ui = self.loaded(bold)?;
        let slot = if ui.face.is_scalable() && covers(&ui.face) {
            self.shapers.borrow_mut().slot(&ui.file, &ui.face, true)
        } else if self.own_glyphs {
            None
        } else {
            let (file, face) = self.fallback_entry(run.chars().next()?, bold, false, None)?;
            let slot = covers(&face).then(|| self.shapers.borrow_mut().slot(&file, &face, false));
            slot.flatten()
        }?;
        let glyphs = self.shapers.borrow_mut().shape(slot, run)?;
        (!glyphs.is_empty()).then_some((slot, glyphs))
    }

    /// `text`'s pieces in the order they draw bold when `bold`, left to right ([`bidi`]). A
    /// right-to-left run is cut into pieces whole, so its letters shape together, and draws its
    /// grapheme clusters from right to left, a cluster's pieces (a base, then its marks) in the
    /// text's order, but for the further glyphs a char shapes to, which go right to left. A
    /// ligature's clusters go as one.
    fn drawn<'t>(&self, text: &'t str, bold: bool) -> Vec<Drawn<'t>> {
        let whole = |(at, s, piece): (usize, &'t str, Piece)| Drawn {
            at,
            text: s,
            cluster: (at, at + s.len()),
            piece,
            rtl: false,
        };
        if !self.bidi(text) {
            return self.pieces(text, bold).map(whole).collect();
        }
        let clusters = bidi::clusters(text, self.para);
        // Once per line: each cluster's pieces guessing for themselves would rescan it.
        let lang = Some(self.lang_for(text));
        let mut out = Vec::new();
        let mut k = 0;
        while k < clusters.len() {
            let c = &clusters[k];
            let (start, end) = (c.bytes.start, c.bytes.end);
            if !c.rtl {
                out.extend(
                    self.pieces_in(&text[start..end], lang, bold)
                        .map(|(at, s, piece)| Drawn {
                            at: start + at,
                            text: s,
                            cluster: (start, end),
                            piece,
                            rtl: false,
                        }),
                );
                k += 1;
                continue;
            }
            let mut j = k + 1;
            while j < clusters.len()
                && clusters[j].rtl
                && clusters[j].bytes.end == clusters[j - 1].bytes.start
            {
                j += 1;
            }
            let lo = clusters[j - 1].bytes.start;
            // Drawn right to left, so reversed they ascend.
            let ends: Vec<usize> = clusters[k..j].iter().rev().map(|c| c.bytes.end).collect();
            // In the text's order.
            let mut groups: Vec<DrawnCluster<'t>> = Vec::new();
            let mut open = false;
            for (at, s, piece) in self.pieces_in(&text[lo..end], lang, bold) {
                let at = lo + at;
                let piece = match piece {
                    Piece::Char(ch) => Piece::Char(bidi::mirrored(ch)),
                    Piece::Hinted(ch, lang) => Piece::Hinted(bidi::mirrored(ch), lang),
                    p => p,
                };
                match groups.last_mut() {
                    Some(g) if s.is_empty() => {
                        // A further glyph of a cluster draws left of the glyphs before it.
                        let first = g.2.iter().position(|p| p.0 == at).unwrap_or(g.2.len());
                        g.2.insert(first, (at, s, piece));
                    }
                    Some(g) if open => {
                        g.1 = g.1.max(at + s.len());
                        g.2.push((at, s, piece));
                    }
                    _ => groups.push((at, at + s.len(), vec![(at, s, piece)])),
                }
                open = ends
                    .binary_search(&groups.last().map_or(lo, |g| g.1))
                    .is_err();
            }
            for (a, b, pieces) in groups.into_iter().rev() {
                out.extend(pieces.into_iter().map(|(at, s, piece)| Drawn {
                    at,
                    text: s,
                    cluster: (a, b),
                    piece,
                    rtl: true,
                }));
            }
            k = j;
        }
        out
    }

    /// The piece `text` draws leftmost, or rightmost when `last`.
    fn end_piece(&self, text: &str, bold: bool, last: bool) -> Option<Piece> {
        if self.bidi(text) {
            let drawn = self.drawn(text, bold);
            let end = if last { drawn.last() } else { drawn.first() };
            return end.map(|d| d.piece);
        }
        let mut pieces = self.pieces(text, bold);
        let end = if last { pieces.last() } else { pieces.next() };
        end.map(|(_, _, p)| p)
    }

    /// Whether `text` draws a colour glyph, which a coverage mask of it leaves out.
    pub fn has_colour(&self, text: &str, bold: bool, size_px: u32) -> bool {
        text.chars().any(crate::emoji::may_draw_in_colour)
            && self.pieces(text, bold).any(|(_, _, p)| {
                self.with_piece(p, bold, size_px, 1, |g| g.colour.is_some()) == Some(true)
            })
    }

    /// Whether `text` draws as a single colour glyph.
    pub(crate) fn one_colour_glyph(&self, text: &str, bold: bool, size_px: u32) -> bool {
        if !text.chars().any(crate::emoji::may_draw_in_colour) {
            return false;
        }
        let mut pieces = self.pieces(text, bold);
        match (pieces.next(), pieces.next()) {
            (Some((_, _, p)), None) => {
                self.with_piece(p, bold, size_px, 1, |g| g.colour.is_some()) == Some(true)
            }
            _ => false,
        }
    }

    fn piece_advance(&self, piece: Piece, bold: bool, size_px: u32) -> i32 {
        self.with_piece(piece, bold, size_px, 1, |g| g.advance)
            .unwrap_or(0)
    }

    /// The face that draws `ch`, which the UI face lacks: the block's previous face if it has it,
    /// else the one fontconfig names for `lang` (bitmap or outline per `bitmap`). `None` when no
    /// face has it.
    fn fallback_face(
        &self,
        ch: char,
        bold: bool,
        bitmap: bool,
        lang: Option<Lang>,
    ) -> Option<Face> {
        self.fallback_entry(ch, bold, bitmap, lang).map(|(_, f)| f)
    }

    /// [`TextRenderer::fallback_face`] with the file it was opened from.
    fn fallback_entry(
        &self,
        ch: char,
        bold: bool,
        bitmap: bool,
        lang: Option<Lang>,
    ) -> Option<(FaceFile, Face)> {
        if bitmap && (self.antialias || self.prescaled) {
            return None;
        }
        self.face(bold)?;
        let lib = self
            .fallback_lib
            .get_or_init(|| Library::init().ok())
            .as_ref()?;
        let open = |(path, index): &FaceFile| {
            let face = match fonts::open_face(lib, path, *index) {
                Ok(face) => face,
                Err(Unread::Waiting) => return Err(NoAnswer),
                Err(Unread::Failed) => return Ok(None),
            };
            log::info!("fallback font for U+{:04X}: {}", ch as u32, path.display());
            let family = face.family_name().unwrap_or_default();
            if let Some(stray) = fonts::stray_note(path, &family, || {
                let ui = self.loaded(bold).map_or("", |l| &l.family);
                format!("U+{:04X}, which {ui} lacks", ch as u32)
            }) {
                crate::pins::stray(&stray);
            }
            Ok(Some(face))
        };
        let has = |f: &Face, c: char| f.get_char_index(c as usize).is_some();
        let cache = if bitmap {
            &self.fallback_mono
        } else {
            &self.fallback
        };
        let find = |c: char, b: bool| fontconfig_face_for(c, b, bitmap, lang);
        let mut cache = cache.borrow_mut();
        let (file, face) = cache.pick_keyed(ch, bold, lang, has, find, open)?;
        Some((file.clone(), face.clone()))
    }

    fn line_metrics(&self, bold: bool, size_px: u32) -> Option<LineMetrics> {
        if let Some(&m) = self.metrics.borrow().get(&(bold, size_px)) {
            return Some(m);
        }
        let face = match &self.line_faces {
            Some((regular, b)) => Some(if bold { b } else { regular }),
            None => self.face(bold),
        }?;
        face.set_pixel_sizes(0, self.face_px(size_px)).ok()?;
        let m = face.size_metrics()?;
        let m = (
            (m.ascender >> 6) as i32,
            (m.descender >> 6) as i32,
            (m.height >> 6) as i32,
        );
        self.metrics.borrow_mut().insert((bold, size_px), m);
        Some(m)
    }

    /// This renderer again, sharing its glyphs and [`FaceStamp`], for a cache that measures after
    /// its caller's renderer is out of reach.
    pub fn shared_copy(&self) -> TextRenderer {
        let mut t = self.copy_with(&|_: &mut TextRenderer| {});
        t.cache = Rc::clone(&self.cache);
        t.lcd = Rc::clone(&self.lcd);
        t.shapers = Rc::clone(&self.shapers);
        t
    }

    /// What [`TextRenderer::measure`] answers depends on: a width kept under one stamp holds while
    /// the stamp compares equal.
    pub fn face_stamp(&self) -> FaceStamp {
        FaceStamp(Rc::downgrade(&self.cache))
    }

    pub fn measure(&self, text: &str, bold: bool, size_px: u32) -> i32 {
        self.pieces(text, bold)
            .map(|(_, _, p)| self.piece_advance(p, bold, size_px))
            .sum()
    }

    /// How many px `text`'s first glyph inks left of the pen at scale 1 (DejaVu Sans' J hooks
    /// left); 0 when its ink starts at the pen or after. At scale 2 [`TextRenderer::draw_run`]
    /// keeps a glyph's extra overhang inside its line.
    pub fn ink_before(&self, text: &str, bold: bool, size_px: u32) -> i32 {
        let Some(first) = self.end_piece(text, bold, false) else {
            return 0;
        };
        let left = self
            .with_piece(first, bold, size_px, 1, |g| g.ink_span())
            .flatten()
            .map_or(0, |(l, _)| l);
        (-left).max(0)
    }

    /// Where a left-aligned `text` starts its pen past its rect's x in a rect `width` px wide: its
    /// [`TextRenderer::ink_before`], so a first glyph that inks left of the pen keeps that ink,
    /// while the ink still ends inside the rect; else 0.
    pub fn hook_room(&self, text: &str, bold: bool, size_px: u32, width: i32) -> i32 {
        let lead = self.ink_before(text, bold, size_px);
        if lead > 0 && self.ink_width(text, bold, size_px) + lead <= width {
            lead
        } else {
            0
        }
    }

    /// How far right of the pen `text`'s ink reaches: [`TextRenderer::measure`] less the last
    /// glyph's blank columns after its ink (a space's whole advance).
    pub fn ink_width(&self, text: &str, bold: bool, size_px: u32) -> i32 {
        let Some(last) = self.end_piece(text, bold, true) else {
            return 0;
        };
        let advance = self.piece_advance(last, bold, size_px);
        let pen = self.measure(text, bold, size_px) - advance;
        let ink = self
            .with_piece(last, bold, size_px, 1, |g| {
                if g.width == 0 {
                    0
                } else {
                    g.left + g.width as i32
                }
            })
            .unwrap_or(0);
        pen + ink.min(advance)
    }

    /// How many px right of its advance `text`'s last glyph inks at scale 1 (Tahoma's f); 0 when
    /// its ink ends within it.
    pub fn ink_after(&self, text: &str, bold: bool, size_px: u32) -> i32 {
        let Some(last) = self.end_piece(text, bold, true) else {
            return 0;
        };
        let right = self
            .with_piece(last, bold, size_px, 1, |g| g.ink_span())
            .flatten()
            .map_or(0, |(_, r)| r);
        (right - self.piece_advance(last, bold, size_px)).max(0)
    }

    /// The width a left-aligned `text` needs so neither its advances nor its ink are cut:
    /// [`TextRenderer::measure`] grown by [`TextRenderer::ink_before`] and
    /// [`TextRenderer::ink_after`].
    pub fn ink_reach(&self, text: &str, bold: bool, size_px: u32) -> i32 {
        let ink = self.ink_before(text, bold, size_px) + self.ink_after(text, bold, size_px);
        self.measure(text, bold, size_px) + ink
    }

    pub fn advance(&self, ch: char, bold: bool, size_px: u32) -> i32 {
        self.with_glyph(ch, bold, size_px, 1, |g| g.advance)
            .unwrap_or(0)
    }

    pub fn baseline(&self, rect: Rect, bold: bool, size_px: u32) -> Option<i32> {
        let (ascent, descent, _) = self.line_metrics(bold, size_px)?;
        Some(rect.y + (rect.height - (ascent - descent)) / 2 + ascent)
    }

    /// Where a line's descent ends in `rect` at `size_px`, under [`TextRenderer::baseline`].
    pub fn line_bottom(&self, rect: Rect, bold: bool, size_px: u32) -> Option<i32> {
        let (_, descent, _) = self.line_metrics(bold, size_px)?;
        Some(self.baseline(rect, bold, size_px)? - descent)
    }

    /// `rect` grown to a line's ascent and descent at `size_px` where it is shorter, its baseline
    /// kept: a row shorter than the font's line (a 13 px row rounded at 125%, a radio's row at
    /// scale 2) draws its text without cutting the ink.
    pub fn line_box(&self, rect: Rect, bold: bool, size_px: u32) -> Rect {
        let Some((ascent, descent, _)) = self.line_metrics(bold, size_px) else {
            return rect;
        };
        let line = ascent - descent;
        match self.baseline(rect, bold, size_px) {
            Some(baseline) if rect.height < line => {
                Rect::new(rect.x, baseline - ascent, rect.width, line)
            }
            _ => rect,
        }
    }

    /// How many rows under the baseline `text`'s ink reaches at `size_px`.
    pub fn ink_below(&self, text: &str, bold: bool, size_px: u32) -> i32 {
        (self.pieces(text, bold))
            .filter_map(|(_, _, piece)| {
                self.with_piece(piece, bold, size_px, 1, |g| {
                    g.ink_rows().map(|(_, bottom)| bottom - g.top)
                })
                .flatten()
            })
            .max()
            .map_or(0, |b| b.max(0))
    }

    /// [`TextRenderer::line_box`] grown evenly above and below, so its baseline stays, until it
    /// holds every ink row `text` draws on a canvas at `scale`: a glyph that hangs past the
    /// font's descent (Tahoma's `|` at 14 and 22 px) keeps its ink.
    pub fn ink_box(&self, rect: Rect, text: &str, bold: bool, size_px: u32, scale: i32) -> Rect {
        let r = self.line_box(rect, bold, size_px);
        let s = scale.max(1);
        let (above, below) = self.ink_past(r, text, bold, size_px, s);
        let grow = (above.max(below) + s - 1) / s;
        Rect::new(r.x, r.y - grow, r.width, r.height + 2 * grow)
    }

    /// The device rows [`TALL_CAPITALS`] and `text` drawn in `rect` on a canvas at `scale` ink
    /// above `rect`'s top: what a field sized for any name its font draws holds above its line.
    pub fn tall_ink_above(
        &self,
        rect: Rect,
        text: &str,
        bold: bool,
        size_px: u32,
        scale: i32,
    ) -> i32 {
        let font = self.ink_past(rect, TALL_CAPITALS, bold, size_px, scale).0;
        let own = self.lang_of(text);
        font.max(own.ink_past(rect, text, bold, size_px, scale).0)
    }

    /// The device rows `text` drawn in `rect` (on its [`TextRenderer::baseline`]) on a canvas at
    /// `scale` inks above `rect`'s top and below its bottom, each 0 when it stays inside.
    pub fn ink_past(
        &self,
        rect: Rect,
        text: &str,
        bold: bool,
        size_px: u32,
        scale: i32,
    ) -> (i32, i32) {
        let Some(baseline) = self.baseline(rect, bold, size_px) else {
            return (0, 0);
        };
        let s = scale.max(1);
        let (mut above, mut below) = (0, 0);
        for (_, _, piece) in self.pieces(text, bold) {
            let rows = self.with_piece(piece, bold, size_px, s as u32, |g| {
                g.ink_rows()
                    .map(|(t, b)| (baseline * s - g.top + t, baseline * s - g.top + b))
            });
            if let Some(Some((top, bottom))) = rows {
                above = above.max(rect.y * s - top);
                below = below.max(bottom - rect.bottom() * s);
            }
        }
        (above, below)
    }

    pub fn line(&self, rect: Rect, bold: bool, size_px: u32) -> Option<(i32, i32)> {
        let (ascent, _, height) = self.line_metrics(bold, size_px)?;
        Some((self.baseline(rect, bold, size_px)? - ascent, height))
    }

    pub fn span(&self, text: &str, idx: usize, bold: bool, size_px: u32) -> (i32, i32) {
        let (x, w, _) = self.span_and_measure(text, idx, bold, size_px);
        (x, w)
    }

    pub fn span_and_measure(
        &self,
        text: &str,
        idx: usize,
        bold: bool,
        size_px: u32,
    ) -> (i32, i32, i32) {
        if self.bidi(text) {
            let total = self.measure(text, bold, size_px);
            let byte = text.char_indices().nth(idx).map(|(b, _)| b);
            let placed = self.pens(text, bold, size_px, 1, 0);
            let hit = byte.and_then(|b| placed.into_iter().find(|g| g.holds(b)));
            let (x, w) = hit.map_or((total, 0), |g| {
                (g.pen, self.piece_advance(g.piece, bold, size_px))
            });
            return (x, w, total);
        }
        let (mut hit, mut total, mut i) = (None, 0, 0);
        for (_, s, piece) in self.pieces(text, bold) {
            let adv = self.piece_advance(piece, bold, size_px);
            let n = s.chars().count();
            if (i..i + n).contains(&idx) {
                hit = Some((total, adv));
            }
            (total, i) = (total + adv, i + n);
        }
        let (x, w) = hit.unwrap_or((total, 0));
        (x, w, total)
    }

    /// Whether [`TextRenderer::ellipsize`] cuts `text` to `width`: a control showing a cut label
    /// in a tip asks this.
    pub fn cuts(&self, text: &str, width: i32, bold: bool, size_px: u32) -> bool {
        self.measure(text, bold, size_px) > width
    }

    /// `text` cut to end in "..." within `width`; only the dots that fit when even "..." doesn't.
    /// The cut keeps `text`'s language ([`Cut`]).
    pub fn ellipsize<'t>(&self, text: &'t str, width: i32, bold: bool, size_px: u32) -> Cut<'t> {
        let lang = self.lang_for(text);
        let text = self.pinned(lang).ellipsized(text, width, bold, size_px);
        Cut { text, lang }
    }

    fn ellipsized<'t>(
        &self,
        text: &'t str,
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> std::borrow::Cow<'t, str> {
        if !self.cuts(text, width, bold, size_px) {
            return std::borrow::Cow::Borrowed(text);
        }
        crate::pins::shortened(text, width, size_px);
        if crate::textlog::on() {
            crate::textlog::ellipsized(text, self.measure(text, bold, size_px) - width);
        }
        let dots = self.measure("...", bold, size_px);
        if dots > width {
            let dot = self.advance('.', bold, size_px).max(1);
            return ".".repeat((width / dot).clamp(0, 3) as usize).into();
        }
        let (mut used, mut end) = (0, 0);
        for (at, s, piece) in self.pieces(text, bold) {
            let adv = self.piece_advance(piece, bold, size_px);
            if used + adv + dots > width {
                break;
            }
            used += adv;
            end = at + s.len();
        }
        let trimmed = text[..cluster_floor(text, end)].trim_end();
        let trimmed = self.fit(trimmed, width - dots, true, bold, size_px);
        format!("{trimmed}...").into()
    }

    /// `kept`, a cut of a longer text, less graphemes from its end (or start unless `end`) while
    /// it measures over `room`. A cut through a shaped run redraws the letter at the cut in a form
    /// that may be wider than the one measured in the whole text.
    fn fit<'t>(
        &self,
        mut kept: &'t str,
        room: i32,
        end: bool,
        bold: bool,
        size_px: u32,
    ) -> &'t str {
        if !joins(kept) {
            return kept;
        }
        while !kept.is_empty() && self.measure(kept, bold, size_px) > room {
            let mut graphemes = kept.grapheme_indices(true);
            kept = match end {
                true => kept[..graphemes.next_back().map_or(0, |(i, _)| i)].trim_end(),
                false => kept[graphemes.nth(1).map_or(kept.len(), |(i, _)| i)..].trim_start(),
            };
        }
        kept
    }

    /// [`TextRenderer::ellipsize`], or None when fewer than [`LEAST_SHOWN`] characters of `text`
    /// would show before the dots: a label that says nothing gives way to its icon.
    pub fn ellipsize_showing<'t>(
        &self,
        text: &'t str,
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> Option<Cut<'t>> {
        self.ellipsize_showing_keeping(text, 0, width, bold, size_px)
    }

    /// [`TextRenderer::ellipsize_showing`] with the last `keep` bytes of `text` kept whole, as
    /// [`TextRenderer::ellipsize_keeping`] does. When fewer than [`LEAST_SHOWN`] characters of the
    /// start would show before the dots, the tail gives way and `text` is cut from its end.
    pub fn ellipsize_showing_keeping<'t>(
        &self,
        text: &'t str,
        keep: usize,
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> Option<Cut<'t>> {
        let tail = text.get(text.len().saturating_sub(keep)..).unwrap_or("");
        if !tail.is_empty() {
            let cut = self.ellipsize_keeping(text, keep, width, bold, size_px);
            let start = match &cut.text {
                std::borrow::Cow::Borrowed(_) => return Some(cut),
                std::borrow::Cow::Owned(s) => {
                    s.strip_suffix(tail).and_then(|h| h.strip_suffix("..."))
                }
            };
            if start.is_some_and(|h| h.graphemes(true).count() >= LEAST_SHOWN) {
                return Some(cut);
            }
        }
        let cut = self.ellipsize(text, width, bold, size_px);
        if let std::borrow::Cow::Owned(s) = &cut.text {
            let kept = s.strip_suffix("...").unwrap_or_default();
            if kept.graphemes(true).count() < LEAST_SHOWN {
                return None;
            }
        }
        Some(cut)
    }

    /// `text` cut to fit `width` with "..." before its last `keep` bytes, which stay whole; once no
    /// character of the start fits, it is cut from the start instead ("...end").
    pub fn ellipsize_keeping<'t>(
        &self,
        text: &'t str,
        keep: usize,
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> Cut<'t> {
        let lang = self.lang_for(text);
        let text = (self.pinned(lang)).ellipsized_keeping(text, keep, width, bold, size_px);
        Cut { text, lang }
    }

    fn ellipsized_keeping<'t>(
        &self,
        text: &'t str,
        keep: usize,
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> std::borrow::Cow<'t, str> {
        let at = text.len().saturating_sub(keep);
        let dots = self.measure("...", bold, size_px);
        if keep == 0
            || !text.is_char_boundary(at)
            || dots > width
            || self.measure(text, bold, size_px) <= width
        {
            return self.ellipsized(text, width, bold, size_px);
        }
        crate::pins::shortened(text, width, size_px);
        if crate::textlog::on() {
            crate::textlog::ellipsized(text, self.measure(text, bold, size_px) - width);
        }
        let (head, tail) = text.split_at(at);
        let room = width - dots - self.measure(tail, bold, size_px);
        let (mut used, mut end) = (0, 0);
        for (at, s, piece) in self.pieces(head, bold) {
            used += self.piece_advance(piece, bold, size_px);
            if used > room {
                break;
            }
            end = at + s.len();
        }
        let start = head[..cluster_floor(head, end)].trim_end_matches(['.', ' ']);
        let start = self
            .fit(start, room, true, bold, size_px)
            .trim_end_matches(['.', ' ']);
        if !start.is_empty() {
            return format!("{start}...{tail}").into();
        }
        let (mut used, mut from) = (dots, text.len());
        let pieces: Vec<_> = self.pieces(text, bold).collect();
        for &(at, _, piece) in pieces.iter().rev() {
            used += self.piece_advance(piece, bold, size_px);
            if used > width {
                break;
            }
            from = at;
        }
        let from = (text.grapheme_indices(true))
            .map(|(i, _)| i)
            .find(|&i| i >= from)
            .unwrap_or(text.len());
        let end = self.fit(
            text[from..].trim_start(),
            width - dots,
            false,
            bold,
            size_px,
        );
        format!("...{end}").into()
    }

    /// File name `name` cut to fit `width` in its middle: the extension and as much of the end as
    /// half the room holds stay after the "...", so names that differ at their end (a time) stay
    /// told apart.
    pub fn ellipsize_name<'t>(
        &self,
        name: &'t str,
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> Cut<'t> {
        if !self.cuts(name, width, bold, size_px) {
            return self.ellipsize(name, width, bold, size_px);
        }
        let r = self.pinned(self.lang_for(name));
        let half = (width - r.measure("...", bold, size_px)) / 2;
        let (mut used, mut from) = (0, name.len());
        let pieces: Vec<_> = r.pieces(name, bold).collect();
        for &(at, _, piece) in pieces.iter().rev() {
            used += r.piece_advance(piece, bold, size_px);
            if used > half {
                break;
            }
            from = at;
        }
        // A piece may start inside a grapheme (a combining mark after its letter).
        let from = (name.grapheme_indices(true))
            .map(|(i, _)| i)
            .find(|&i| i >= from)
            .unwrap_or(name.len());
        let ext = (name.rfind('.'))
            .filter(|&i| i > 0 && name.len() - i <= NAME_EXT_MAX && !name[i..].contains(' '))
            .unwrap_or(name.len());
        // A tail of the extension alone would follow the dots with its own dot.
        let stem_end = name[..ext]
            .grapheme_indices(true)
            .next_back()
            .map_or(ext, |(i, _)| i);
        let from = from.min(if ext < name.len() { stem_end } else { ext });
        let from = from + (name[from..].len() - name[from..].trim_start().len());
        self.ellipsize_keeping(name, name.len() - from, width, bold, size_px)
    }

    /// Two file names with `mark` between them cut to fit `width`, each in its middle
    /// ([`TextRenderer::ellipsize_name`]): the shorter keeps what it needs of its half, and the
    /// longer takes the rest.
    pub fn ellipsize_names(
        &self,
        (first, mark, second): (&str, &str, &str),
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> Cut<'static> {
        let whole = [first, mark, second].concat();
        let lang = self.lang_for(&whole);
        let r = self.pinned(lang);
        let wide = |s: &str| r.measure(s, bold, size_px);
        if !r.cuts(&whole, width, bold, size_px) {
            return Cut {
                text: whole.into(),
                lang,
            };
        }
        let room = (width - wide(mark)).max(0);
        let first_w = match (wide(first), wide(second)) {
            (a, _) if a <= room / 2 => a,
            (_, b) if b <= room / 2 => room - b,
            _ => room / 2,
        };
        let cut = |s, w| r.ellipsize_name(s, w, bold, size_px).text.into_owned();
        let text = [&cut(first, first_w), mark, &cut(second, room - first_w)].concat();
        Cut {
            text: text.into(),
            lang,
        }
    }

    /// Each of `labels`, a text and its width, cut as [`TextRenderer::ellipsize`] cuts it unless
    /// another of them would cut to the same text. Then the start they share gives way: the cut
    /// keeps what follows it ("speech-d...espeak-ng"), or, when that does not fit, starts there
    /// ("...espeak-ng: pl..."). Side-by-side names stay told apart.
    pub fn ellipsize_apart<'t>(
        &self,
        labels: &[(&'t str, i32)],
        bold: bool,
        size_px: u32,
    ) -> Vec<Cut<'t>> {
        let ends: Vec<Cut<'t>> = (labels.iter())
            .map(|&(text, width)| self.ellipsize(text, width, bold, size_px))
            .collect();
        let apart = |i: usize| {
            let (text, width) = labels[i];
            let cut = matches!(ends[i].text, std::borrow::Cow::Owned(_));
            let shared = (0..labels.len())
                .filter(|&j| cut && labels[j].0 != text && ends[j].text == ends[i].text)
                .map(|j| shared_start(text, labels[j].0))
                .max()?;
            self.ellipsize_from(text, cluster_floor(text, shared), width, bold, size_px)
        };
        (0..labels.len())
            .map(|i| apart(i).unwrap_or_else(|| ends[i].clone()))
            .collect()
    }

    /// `text` cut to fit `width` showing its part from byte `at` on: whole after a start cut with
    /// "...", else cut itself and led by "...". None when nothing follows `at` or no grapheme of
    /// it fits beside the dots.
    fn ellipsize_from<'t>(
        &self,
        text: &'t str,
        at: usize,
        width: i32,
        bold: bool,
        size_px: u32,
    ) -> Option<Cut<'t>> {
        let tail = &text[at..];
        let lang = self.lang_for(text);
        let r = self.pinned(lang);
        let room = width - r.measure("...", bold, size_px);
        if tail.trim().is_empty() || room <= 0 {
            return None;
        }
        let kept = self.ellipsize_showing_keeping(text, tail.len(), width, bold, size_px);
        if let Some(cut) = kept.filter(|c| c.text.ends_with(&format!("...{tail}"))) {
            return Some(cut);
        }
        let rest = r.ellipsized(tail.trim_start(), room, bold, size_px);
        if rest.trim_end_matches('.').is_empty() {
            return None;
        }
        Some(Cut {
            text: format!("...{rest}").into(),
            lang,
        })
    }

    /// Draw `text` aligned `align` in `rect`. Left-aligned, a first glyph that inks left of its pen
    /// at scale 1 (DejaVu Sans' J) starts that much right while the ink still ends in `rect`.
    #[expect(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        canvas: &mut Canvas,
        rect: Rect,
        text: &str,
        bold: bool,
        color: Color,
        align: Align,
        size_px: u32,
    ) {
        self.draw_clipped(canvas, rect, rect, text, bold, color, align, size_px);
    }

    #[expect(clippy::too_many_arguments)]
    pub fn draw_clipped(
        &self,
        canvas: &mut Canvas,
        rect: Rect,
        clip: Rect,
        text: &str,
        bold: bool,
        color: Color,
        align: Align,
        size_px: u32,
    ) {
        let Some(baseline) = self.baseline(rect, bold, size_px) else {
            return;
        };
        let clip = rect.intersect(&clip);
        if clip.is_empty() {
            return;
        }
        let pen = self.pen(rect, text, bold, align, size_px);
        self.draw_line(
            canvas, pen, baseline, clip, rect, text, bold, color, size_px,
        );
    }

    /// [`TextRenderer::draw`] with the ink cut at `clip` above and below instead of at `rect`, so
    /// a glyph taller than its row (an accent over a capital, a descender) keeps its ink.
    #[expect(clippy::too_many_arguments)]
    pub fn draw_tall(
        &self,
        canvas: &mut Canvas,
        rect: Rect,
        clip: Rect,
        text: &str,
        bold: bool,
        color: Color,
        align: Align,
        size_px: u32,
    ) {
        let Some(baseline) = self.baseline(rect, bold, size_px) else {
            return;
        };
        let line = Rect::new(rect.x, clip.y, rect.width, clip.height);
        let clip = line.intersect(&clip);
        if clip.is_empty() {
            return;
        }
        let pen = self.pen(rect, text, bold, align, size_px);
        self.draw_line(
            canvas, pen, baseline, clip, line, text, bold, color, size_px,
        );
    }

    /// The pen x `text` aligned `align` in `rect` starts at; left-aligned, past a first glyph's
    /// ink left of its pen ([`TextRenderer::hook_room`]).
    fn pen(&self, rect: Rect, text: &str, bold: bool, align: Align, size_px: u32) -> i32 {
        match align {
            Align::Left => rect.x + self.hook_room(text, bold, size_px, rect.width),
            Align::Center | Align::Right => align.pen(rect, self.measure(text, bold, size_px)),
        }
    }

    /// Draw `text` from `rect`'s x on its baseline, clipped to `clip` and `line`, with glyphs kept
    /// inside `line` as [`TextRenderer::draw_run`] keeps them inside its clip. A row with room left
    /// of its pen passes that room in `line`, so at scale 2 its first glyph moves only at the
    /// room's edge. Draws that share `line` place every glyph alike.
    #[expect(clippy::too_many_arguments)]
    pub fn draw_in(
        &self,
        canvas: &mut Canvas,
        rect: Rect,
        line: Rect,
        clip: Rect,
        text: &str,
        bold: bool,
        color: Color,
        size_px: u32,
    ) {
        let Some(baseline) = self.baseline(rect, bold, size_px) else {
            return;
        };
        let clip = line.intersect(&clip);
        if !clip.is_empty() {
            self.draw_line(
                canvas, rect.x, baseline, clip, line, text, bold, color, size_px,
            );
        }
    }

    /// Draw `label` with its access key underlined (`&File` underlines F), the underline `s` px
    /// under the baseline and `s` px thick, placed as [`TextRenderer::draw`] places it. Under a
    /// key whose ink reaches that row (the descender of g, j, p, q, y) the underline drops to `s`
    /// px below the ink, or to `r`'s last rows when that clear row would leave `r`, so the
    /// descender doesn't swallow it. Nothing is drawn outside `r`.
    #[expect(clippy::too_many_arguments)]
    pub fn draw_marked(
        &self,
        c: &mut Canvas,
        r: Rect,
        label: &str,
        bold: bool,
        color: Color,
        align: Align,
        px: u32,
        s: i32,
    ) {
        self.draw_marked_tall(c, r, r, label, bold, color, align, px, s);
    }

    /// [`TextRenderer::draw_marked`] with the text's ink cut at `clip` above and below instead of
    /// at `r`, as [`TextRenderer::draw_tall`] cuts it. The underline stays inside `r`.
    #[expect(clippy::too_many_arguments)]
    pub fn draw_marked_tall(
        &self,
        c: &mut Canvas,
        r: Rect,
        clip: Rect,
        label: &str,
        bold: bool,
        color: Color,
        align: Align,
        px: u32,
        s: i32,
    ) {
        let (plain, mnemonic) = split_mnemonic(label);
        let Some(m) = mnemonic else {
            self.draw_tall(c, r, clip, &plain, bold, color, align, px);
            return;
        };
        let Some(baseline) = self.baseline(r, bold, px) else {
            return;
        };
        let (_, w, total) = self.span_and_measure(&plain, m, bold, px);
        let start = self.pen(r, &plain, bold, align, px);
        let line = Rect::new(r.x, clip.y, r.width, clip.height);
        let ink_clip = line.intersect(&clip);
        self.draw_line(c, start, baseline, ink_clip, line, &plain, bold, color, px);
        let cs = c.scale();
        let byte = plain.char_indices().nth(m).map(|(b, _)| b);
        let placed = self.pens(&plain, bold, px, cs, start);
        let marked = byte.and_then(|b| placed.iter().find(|g| g.holds(b)));
        let x = match marked {
            Some(g) if cs > 1 => g.dx + self.nudge(g.piece, bold, px, cs, g.pen, g.dx, line),
            Some(g) => g.dx,
            None => cs * (start + total),
        };
        let under = cs * (baseline + s);
        let ink_end = marked.and_then(|g| {
            self.with_piece(g.piece, bold, px, cs as u32, |gl| {
                gl.drawn_rows().map(|(_, b)| cs * baseline - gl.top + b)
            })?
        });
        let clip = r.scaled(cs);
        let y = match ink_end {
            Some(end) if end > under => (end + cs * s).min(clip.bottom() - cs * s).max(under),
            _ => under,
        };
        let ul = Rect::new(x, y, cs * w, cs * s);
        c.in_device_px(|c| c.fill_rect(ul.intersect(&clip), color));
    }

    /// How far [`TextRenderer::draw_run`] moves `p` drawn at scale `s` from logical pen x `pen`,
    /// device pen x `dx`, in `line`.
    #[expect(clippy::too_many_arguments)]
    fn nudge(
        &self,
        p: Piece,
        bold: bool,
        size_px: u32,
        s: i32,
        pen: i32,
        dx: i32,
        line: Rect,
    ) -> i32 {
        let scaled = s as u32;
        if self.with_piece(p, bold, size_px, scaled, |g| g.boxed_in(dx, s, line)) != Some(false) {
            return 0;
        }
        let one = self
            .with_piece(p, bold, size_px, 1, |g| g.ink_span())
            .flatten();
        self.with_piece(p, bold, size_px, scaled, |g| {
            g.nudge_into(one, pen, dx, s, line)
        })
        .unwrap_or(0)
    }

    /// Each piece of `text` with its logical and device pen at scale `s`, from logical x `pen`. A
    /// word spans `s` times its logical width, its glyphs spaced by their advances at `s`, which
    /// hinting need not make `s` times the logical ones.
    fn pens(&self, text: &str, bold: bool, size_px: u32, s: i32, pen: i32) -> Vec<Placed> {
        let mut x = pen;
        let mut placed: Vec<Placed> = self
            .drawn(text, bold)
            .into_iter()
            .map(|d| {
                let g = Placed {
                    at: d.at,
                    len: d.text.len(),
                    cluster: d.cluster,
                    rtl: d.rtl,
                    piece: d.piece,
                    pen: x,
                    dx: s * x,
                };
                x += self.piece_advance(d.piece, bold, size_px);
                g
            })
            .collect();
        if s <= 1 {
            return placed;
        }
        let device = |p: Piece| {
            let adv = self.with_piece(p, bold, size_px, s as u32, |g| g.advance);
            i64::from(adv.unwrap_or(0))
        };
        let blank = |p: &Placed| matches!(p.piece, Piece::Char(c) | Piece::Hinted(c, _) if c.is_whitespace());
        let mut a = 0;
        while a < placed.len() {
            let b = placed[a..]
                .iter()
                .position(blank)
                .map_or(placed.len(), |n| a + n);
            let (start, end) = (placed[a].pen, placed.get(b).map_or(x, |p| p.pen));
            let span = i64::from(s * (end - start));
            let room: i64 = placed[a..b].iter().map(|p| device(p.piece)).sum();
            let mut d = 0;
            for j in (a + 1..b).filter(|_| room > 0) {
                d += device(placed[j - 1].piece);
                placed[j].dx = s * start + ((2 * d * span + room) / (2 * room)) as i32;
            }
            a = b + 1;
        }
        placed
    }

    /// The device x on a canvas at scale `s` of the caret before byte `at` of `text` drawn from
    /// logical pen x `pen`: where [`TextRenderer::draw_run`] draws the glyph at `at`, or the run's
    /// end. In bidi text it stands past the cluster before it in the text, on its left edge in a
    /// right-to-left run, so a typed character lands beside it; at the start, on the first
    /// cluster's leading edge.
    pub fn caret_x(
        &self,
        text: &str,
        at: usize,
        pen: i32,
        bold: bool,
        size_px: u32,
        s: i32,
    ) -> i32 {
        let placed = self.pens(text, bold, size_px, s, pen);
        let end = s * (pen + self.measure(text, bold, size_px));
        if self.bidi(text) {
            return Carets::new(text, &placed, end, |g| g.dx).at(at);
        }
        placed.iter().find(|g| g.at >= at).map_or(end, |g| g.dx)
    }

    /// The logical x from the pen of the caret before byte `at` of `text`: the advances before it
    /// in left-to-right text, else where [`TextRenderer::caret_x`] puts it at scale 1.
    pub fn pen_at(&self, text: &str, at: usize, bold: bool, size_px: u32) -> i32 {
        if !self.bidi(text) {
            return self.lang_of(text).measure(&text[..at], bold, size_px);
        }
        self.caret_x(text, at, 0, bold, size_px, 1)
    }

    /// [`TextRenderer::pen_at`] for each byte of `at` in bidi text, laid out once.
    pub(crate) fn pens_at(&self, text: &str, at: &[usize], bold: bool, size_px: u32) -> Vec<i32> {
        debug_assert!(
            self.bidi(text),
            "a prefix measure serves text in its own order"
        );
        let placed = self.pens(text, bold, size_px, 1, 0);
        let carets = Carets::new(text, &placed, self.measure(text, bold, size_px), |g| g.pen);
        at.iter().map(|&i| carets.at(i)).collect()
    }

    /// Each cluster of bidi `text` as it draws, in byte order: its first byte and its left and
    /// right logical x from the pen. A ligature's clusters share its width ([`Carets`]).
    pub(crate) fn cluster_spans(
        &self,
        text: &str,
        bold: bool,
        size_px: u32,
    ) -> Vec<(usize, i32, i32)> {
        let placed = self.pens(text, bold, size_px, 1, 0);
        let carets = Carets::new(text, &placed, self.measure(text, bold, size_px), |g| g.pen);
        carets
            .0
            .into_iter()
            .map(|(at, l, r, _)| (at, l, r))
            .collect()
    }

    /// The advances of the pieces of `text`, laid out whole, that start before byte `at`: the
    /// text before `at` as it draws in `text`, a shaped run in its joined forms.
    pub(crate) fn measure_to(&self, text: &str, at: usize, bold: bool, size_px: u32) -> i32 {
        (self.pieces(text, bold))
            .take_while(|(b, ..)| *b < at)
            .map(|(.., p)| self.piece_advance(p, bold, size_px))
            .sum()
    }

    /// The boxes the selection of bytes `sel` of `text` covers, left to right, each a part of
    /// `sel` whole in `text` and on screen with its logical x span from the pen: one box unless
    /// `sel` crosses a change of direction.
    pub fn selection_boxes(
        &self,
        text: &str,
        sel: std::ops::Range<usize>,
        bold: bool,
        size_px: u32,
    ) -> Vec<(std::ops::Range<usize>, i32, i32)> {
        if !self.bidi(text) {
            let r = self.lang_of(text);
            let x = |i: usize| r.measure(&text[..i], bold, size_px);
            return vec![(sel.clone(), x(sel.start), x(sel.end))];
        }
        let placed = self.pens(text, bold, size_px, 1, 0);
        let carets = Carets::new(text, &placed, self.measure(text, bold, size_px), |g| g.pen);
        let ends: Vec<usize> = (carets.0.iter().skip(1).map(|c| c.0))
            .chain([text.len()])
            .collect();
        let mut spans: Vec<_> = (carets.0.iter().zip(ends))
            .map(|(&(at, l, r, _), end)| (at..end, l, r))
            .collect();
        spans.sort_by_key(|s| (s.1, s.2));
        let mut boxes: Vec<(std::ops::Range<usize>, i32, i32)> = Vec::new();
        let mut last = None;
        for (i, (bytes, l, r)) in spans.into_iter().enumerate() {
            if !sel.contains(&bytes.start) {
                continue;
            }
            match boxes.last_mut() {
                Some((range, _, x1))
                    if last == Some(i.wrapping_sub(1))
                        && (range.end == bytes.start || range.start == bytes.end) =>
                {
                    *range = range.start.min(bytes.start)..range.end.max(bytes.end);
                    *x1 = r;
                }
                _ => boxes.push((bytes, l, r)),
            }
            last = Some(i);
        }
        boxes
    }

    /// The highlight `hl` of bytes `sel` of `text`, drawn from pen x `pen` in `line`, at canvas
    /// scale `s`. Its device pixels reach out to the selected glyphs' ink: up and down within
    /// `line`'s rows, as a descender can ink past the font's line, and at scale 2 sideways on a
    /// side where that ink fits `hl` at scale 1, as a glyph can ink a device column past its
    /// advance at `s`.
    #[expect(clippy::too_many_arguments)]
    pub fn highlight<'a>(
        &self,
        hl: Rect,
        text: &'a str,
        sel: std::ops::Range<usize>,
        pen: i32,
        line: Rect,
        bold: bool,
        size_px: u32,
        s: i32,
    ) -> Highlight<'a> {
        let baseline = self.baseline(line, bold, size_px);
        self.highlight_on(hl, text, sel, pen, baseline, line, bold, size_px, s)
    }

    /// [`TextRenderer::highlight`] for text drawn on `baseline` rather than centred in `line`.
    #[expect(clippy::too_many_arguments)]
    pub fn highlight_on<'a>(
        &self,
        hl: Rect,
        text: &'a str,
        sel: std::ops::Range<usize>,
        pen: i32,
        baseline: Option<i32>,
        line: Rect,
        bold: bool,
        size_px: u32,
        s: i32,
    ) -> Highlight<'a> {
        let (a, b) = (sel.start, sel.end);
        let mut h = Highlight {
            rect: hl,
            dev: hl.scaled(s),
            s,
            pen,
            baseline,
            line,
            text,
            sel: sel.clone(),
            bold,
            size_px,
            ink: None,
            ink_rows: None,
            beside: (None, None),
        };
        let join = |a: Option<(i32, i32)>, (l, r): (i32, i32)| {
            Some(a.map_or((l, r), |(al, ar)| (al.min(l), ar.max(r))))
        };
        let placed = self.pens(text, bold, size_px, s, pen);
        let shift = |g: &Placed| {
            if s > 1 {
                self.nudge(g.piece, bold, size_px, s, g.pen, g.dx, line)
            } else {
                0
            }
        };
        let (mut one, mut ink, mut rows) = (None, None, None);
        // A ligature whose letters are selected in part keeps its ink to the highlight's box.
        let part_of = |g: &Placed| {
            let drawn = &text[g.at..g.at + g.len];
            drawn
                .grapheme_indices(true)
                .skip(1)
                .any(|(i, _)| g.at + i == b)
        };
        for g in placed
            .iter()
            .filter(|g| (a..b).contains(&g.at) && !part_of(g))
        {
            let (p, at) = (g.piece, g.pen);
            if let Some((l, r)) = self
                .with_piece(p, bold, size_px, 1, |g| g.ink_span())
                .flatten()
            {
                one = join(one, (at + l, at + r));
            }
            let dx = g.dx + shift(g);
            let drawn = self.with_piece(p, bold, size_px, s as u32, |g| {
                let top = |(t, b): (i32, i32)| (t - g.top, b - g.top);
                (g.drawn_span(), g.drawn_rows().map(top))
            });
            if let Some((span, drawn_rows)) = drawn {
                if let Some((l, r)) = span {
                    ink = join(ink, (dx + l, dx + r));
                }
                if let Some(r) = drawn_rows {
                    rows = join(rows, r);
                }
            }
        }
        let drawn = |g: &Placed| {
            let dx = g.dx + shift(g);
            self.with_piece(g.piece, bold, size_px, s as u32, |g| g.drawn_span())
                .flatten()
                .map(|(l, r)| (dx + l, dx + r))
        };
        let first = placed.iter().position(|g| (a..b).contains(&g.at));
        let last = placed.iter().rposition(|g| (a..b).contains(&g.at));
        let (before, after) = match (first, last) {
            (Some(i), Some(j)) => (i.checked_sub(1).map(|k| &placed[k]), placed.get(j + 1)),
            _ => (
                placed.iter().rev().find(|g| g.at < a),
                placed.iter().find(|g| g.at >= b),
            ),
        };
        h.beside = (
            before.and_then(drawn).map(|(_, r)| r),
            after.and_then(drawn).map(|(l, _)| l),
        );
        if let (Some(base), Some((t, b))) = (h.baseline, rows) {
            h.ink_rows = Some((s * base + t, s * base + b));
            let y0 = h.dev.y.min((s * base + t).max(s * line.y));
            let y1 = h.dev.bottom().max((s * base + b).min(s * line.bottom()));
            h.dev = Rect::new(h.dev.x, y0, h.dev.width, y1 - y0);
        }
        let (Some((l1, r1)), Some((l, r))) = (one, ink) else {
            return h;
        };
        h.ink = Some(((l1, r1), (l, r)));
        if s == 1 {
            return h;
        }
        let (mut x0, mut x1) = (h.dev.x, h.dev.right());
        if l1 >= hl.x {
            x0 = x0.min(l.max(s * line.x));
        }
        if r1 <= hl.right() {
            x1 = x1.max(r.min(s * line.right()));
        }
        h.dev = Rect::new(x0, h.dev.y, x1 - x0, h.dev.height);
        h
    }

    /// Whether `ch` inks the column at its pen at scale 1, so a highlight from that pen widens a
    /// pixel left of it.
    #[cfg(test)]
    pub(crate) fn inks_at_pen(&self, ch: char, px: u32) -> bool {
        self.with_glyph(ch, false, px, 1, |g| g.ink_span())
            .flatten()
            .is_some_and(|(l, _)| l == 0)
    }

    /// Draw `h`'s selected glyphs in `color` where their ink passes `h.rect` into `h.dev`, within
    /// `clip`. Only the selected glyphs draw there, so a neighbour's ink in those device pixels
    /// keeps the text colour and a pixel both ink takes `color`.
    pub fn draw_overhang(&self, c: &mut Canvas, h: &Highlight, clip: Rect, color: Color) {
        let (s, r, d) = (h.s, h.rect, h.dev);
        let Some(baseline) = h.baseline.filter(|_| d != r.scaled(s)) else {
            return;
        };
        // The pixels Highlight::clear_of_ink adds beside the ink hold none to draw.
        let (l, r_ink) = h.ink.map_or((d.x, d.right()), |(_, ink)| ink);
        let (x0, y0) = (d.x.max(l).div_euclid(s), d.y.div_euclid(s));
        let x1 = (d.right().min(r_ink) + s - 1).div_euclid(s);
        let y1 = (d.bottom() + s - 1).div_euclid(s);
        let ring = [
            Rect::new(x0, y0, r.x - x0, y1 - y0),
            Rect::new(r.right(), y0, x1 - r.right(), y1 - y0),
            Rect::new(r.x, y0, r.width, r.y - y0),
            Rect::new(r.x, r.bottom(), r.width, y1 - r.bottom()),
        ];
        for strip in ring.map(|strip| strip.intersect(&clip)) {
            if !strip.is_empty() {
                let (bold, px) = (h.bold, h.size_px);
                let (line, text, sel) = (h.line, h.text, h.sel.clone());
                self.draw_part(c, h.pen, baseline, strip, line, text, sel, bold, color, px);
            }
        }
    }

    /// Draw `text` from pen x `pen` on `baseline`, clipped to `clip`. At canvas scale `s` glyphs
    /// rasterize at `s * size_px` and each word keeps the logical width carets are measured
    /// against, its glyphs placed by [`TextRenderer::pens`]. A glyph there can ink wider than `s`
    /// times itself at `size_px`, so one whose ink fits `clip` at scale 1 but would leave it moves
    /// back inside.
    #[expect(clippy::too_many_arguments)]
    pub fn draw_run(
        &self,
        canvas: &mut Canvas,
        pen: i32,
        baseline: i32,
        clip: Rect,
        text: &str,
        bold: bool,
        color: Color,
        size_px: u32,
    ) {
        self.draw_line(
            canvas, pen, baseline, clip, clip, text, bold, color, size_px,
        );
    }

    /// [`TextRenderer::draw_run`] clipped to `clip`, with glyphs kept inside `line`, the rect the
    /// text was laid in, and ink outside it noted for [`crate::pins::clipped_ink`]. Draws that share
    /// `line` place every glyph alike whatever their clips. Whether it left a colour glyph out.
    #[expect(clippy::too_many_arguments)]
    fn draw_line(
        &self,
        canvas: &mut Canvas,
        pen: i32,
        baseline: i32,
        clip: Rect,
        line: Rect,
        text: &str,
        bold: bool,
        color: Color,
        size_px: u32,
    ) -> bool {
        let all = 0..text.len();
        self.draw_part(
            canvas, pen, baseline, clip, line, text, all, bold, color, size_px,
        )
    }

    /// [`TextRenderer::draw_line`] drawing only the glyphs of `text` starting at bytes `part`,
    /// each where the whole line places it.
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn draw_part(
        &self,
        canvas: &mut Canvas,
        pen: i32,
        baseline: i32,
        clip: Rect,
        line: Rect,
        text: &str,
        part: std::ops::Range<usize>,
        bold: bool,
        color: Color,
        size_px: u32,
    ) -> bool {
        let pass = self.pass;
        if pass == Pass::Colour && !text.chars().any(crate::emoji::may_draw_in_colour) {
            return false;
        }
        let s = canvas.scale();
        let logged = crate::textlog::on() && part.start == 0;
        let watch = (crate::pins::watching_clips() || logged)
            .then(|| line.scaled(s))
            .filter(|_| pass != Pass::Colour);
        let (mut cut, mut left_out) = ((0, 0), false);
        for at in self.pens(text, bold, size_px, s, pen) {
            if !part.contains(&at.at) {
                continue;
            }
            let p = at.piece;
            let nudge = if s > 1 {
                self.nudge(p, bold, size_px, s, at.pen, at.dx, line)
            } else {
                0
            };
            self.with_piece(p, bold, size_px, s as u32, |g| {
                let gx = at.dx + g.left + nudge;
                let gy = baseline * s - g.top;
                if let Some(keep) = watch {
                    let (rows, cols) = g.ink_cut(gx, gy, keep);
                    cut = (cut.0 + rows, cut.1 + cols);
                }
                let (w, h) = (g.width, g.height);
                match (g.colour.as_deref().filter(|_| !self.ink_emoji), pass) {
                    (Some(px), Pass::All | Pass::Colour) => {
                        canvas.blit_pixels_over(gx, gy, w, h, px, clip);
                    }
                    (Some(_), Pass::Mask) => left_out = true,
                    (None, Pass::All | Pass::Mask) => {
                        let key = (Some(p), bold, size_px, s as u32);
                        let lcd = canvas.text_lcd(self.subpixel).filter(|_| g.smooth);
                        if let Some(order) = lcd
                            && self.draw_lcd(
                                canvas,
                                key,
                                g,
                                (gx - g.left, gy + g.top),
                                order,
                                color,
                                clip,
                            )
                        {
                            return;
                        }
                        match contrast::curve(self.contrast(), color).filter(|_| g.smooth) {
                            Some(map) => {
                                canvas.blit_mask_mapped(gx, gy, w, h, &g.bitmap, color, map, clip)
                            }
                            None => {
                                canvas.blit_mask(gx, gy, w, h, &g.bitmap, color, g.smooth, clip)
                            }
                        }
                    }
                    (None, Pass::Colour) => {}
                }
            });
        }
        if logged && pass != Pass::Colour {
            let end = pen + self.measure(text, bold, size_px);
            let over = (end - line.right()).max(0) + (line.x - pen).max(0);
            crate::textlog::drawn(text, over, cut.1);
        }
        if cut != (0, 0) {
            crate::pins::clipped(crate::pins::Cut {
                text: text.into(),
                rect: line,
                px: size_px,
                rows: cut.0,
                cols: cut.1,
            });
        }
        left_out
    }
}
