//! A font a document's text pages are set in: its file read once, the glyphs its pages use
//! numbered as they first come (the numbers its subset gives them), and that subset.

use reprisekit::text::{EmbedFace, FaceFile};
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use subsetter::GlyphRemapper;

pub(super) struct Font {
    pub face: FaceFile,
    data: Rc<Vec<u8>>,
    embed: EmbedFace,
    /// Its Type0 font object, once a page uses it.
    pub id: Option<usize>,
    glyphs: GlyphRemapper,
    /// Per glyph in the subset: the text it reads as (the first it stood for) and its advance in
    /// thousandths of an em.
    pub cids: Vec<(String, f64)>,
    /// The subset of `glyphs`.
    pub subset: Vec<u8>,
}

/// The glyphs a font holds with a page's added, and their subset; `None` when the page adds none.
pub(super) type Grown = Option<(GlyphRemapper, Vec<u8>)>;

/// What a font descriptor says of a font, in font units.
pub(super) struct Facts {
    pub name: String,
    pub units_per_em: f64,
    pub ascent: f64,
    pub descent: f64,
    pub cap_height: f64,
    /// Degrees counterclockwise from upright.
    pub italic_angle: f64,
    pub bbox: [f64; 4],
    pub fixed_pitch: bool,
    pub italic: bool,
}

impl Font {
    /// `face` read from its file; `None` when it cannot be embedded: unreadable, a variable font
    /// or an instance of one, or no subset of it can be made.
    pub fn open(face: &FaceFile) -> Option<Font> {
        if face.1 >> 16 != 0 {
            return None;
        }
        let data = Rc::new(std::fs::read(&face.0).ok()?);
        let embed = EmbedFace::new(data.clone(), face.1)?;
        if embed.variable() {
            return None;
        }
        let glyphs = GlyphRemapper::new();
        let subset = subset(&data, face.1, &glyphs)?;
        let mut f = Font {
            face: face.clone(),
            data,
            embed,
            id: None,
            glyphs,
            cids: Vec::new(),
            subset,
        };
        f.cids.push((String::new(), f.width(0)));
        Some(f)
    }

    /// Its glyphs with `gids` added and their subset; `Err` when that subset cannot be made.
    pub fn with(&self, gids: &[u16]) -> Result<Grown, ()> {
        let mut glyphs = self.glyphs.clone();
        let before = glyphs.num_gids();
        for &g in gids {
            glyphs.remap(g);
        }
        if glyphs.num_gids() == before {
            return Ok(None);
        }
        let made = subset(&self.data, self.face.1, &glyphs).ok_or(())?;
        Ok(Some((glyphs, made)))
    }

    /// `grown`, from [`Font::with`], made its glyphs.
    pub fn take(&mut self, grown: Grown) {
        let Some((glyphs, subset)) = grown else {
            return;
        };
        let new: Vec<u16> = glyphs.remapped_gids().skip(self.cids.len()).collect();
        for gid in new {
            self.cids.push((String::new(), self.width(gid)));
        }
        (self.glyphs, self.subset) = (glyphs, subset);
    }

    /// Glyph `gid`'s number in the subset and its advance, and whether its ToUnicode entry reads
    /// as `text`: the first text a glyph stands for is its entry.
    pub fn cid(&mut self, gid: u16, text: &str) -> (u16, f64, bool) {
        let cid = self.glyphs.get(gid).expect("a glyph taken in");
        let (read, width) = &mut self.cids[usize::from(cid)];
        if read.is_empty() {
            *read = text.to_string();
        }
        (cid, *width, read == text)
    }

    fn width(&self, gid: u16) -> f64 {
        let units = self.embed.advance(gid.into()).unwrap_or(0) as f64;
        units * 1000.0 / f64::from(self.embed.units_per_em())
    }

    /// The `CFF ` table of a subset with CFF outlines.
    pub fn cff(&self) -> Option<&[u8]> {
        self.subset.starts_with(b"OTTO").then_some(())?;
        table(&self.subset, 0, b"CFF ")
    }

    pub fn facts(&self) -> Facts {
        let e = &self.embed;
        let name = (e.postscript_name().chars())
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        let int =
            |b: &[u8], at: usize| Some(i16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?));
        let post = table(&self.data, self.face.1, b"post");
        let italic_angle = post
            .and_then(|p| Some(i32::from_be_bytes(p.get(4..8)?.try_into().ok()?)))
            .map_or(0.0, |a| f64::from(a) / 65536.0);
        let os2 = table(&self.data, self.face.1, b"OS/2");
        let cap_height = os2
            .filter(|t| int(t, 0).is_some_and(|version| version >= 2))
            .and_then(|t| int(t, 88))
            .map_or(f64::from(e.ascent()), f64::from);
        Facts {
            name,
            units_per_em: f64::from(e.units_per_em()),
            ascent: f64::from(e.ascent()),
            descent: f64::from(e.descent()),
            cap_height,
            italic_angle,
            bbox: e.bbox().map(|v| v as f64),
            fixed_pitch: e.fixed_pitch(),
            italic: e.italic(),
        }
    }

    /// The six capitals that name its subset, different for different glyph sets.
    pub fn tag(&self) -> String {
        let mut h = std::hash::DefaultHasher::new();
        self.embed.postscript_name().hash(&mut h);
        self.glyphs.remapped_gids().for_each(|g| g.hash(&mut h));
        let mut n = h.finish();
        (0..6)
            .map(|_| {
                let c = (b'A' + (n % 26) as u8) as char;
                n /= 26;
                c
            })
            .collect()
    }
}

/// The subset of face `index` of `data` holding `glyphs`; `None` when the subsetter refuses or
/// panics.
fn subset(data: &[u8], index: u32, glyphs: &GlyphRemapper) -> Option<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(|| subsetter::subset(data, index, glyphs)))
        .ok()?
        .ok()
}

/// Table `tag` of face `index` of the font file `data`, a collection or a single face.
pub(super) fn table<'a>(data: &'a [u8], index: u32, tag: &[u8; 4]) -> Option<&'a [u8]> {
    let at = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
    let short = |at: usize| {
        Some(usize::from(u16::from_be_bytes(
            data.get(at..at + 2)?.try_into().ok()?,
        )))
    };
    let dir = match data.get(..4)? {
        b"ttcf" => at(12 + 4 * index as usize)?,
        _ => 0,
    };
    let count = short(dir + 4)?;
    let record = (0..count)
        .map(|i| dir + 12 + 16 * i)
        .find(|&r| data.get(r..r + 4) == Some(tag))?;
    let (offset, len) = (at(record + 8)?, at(record + 12)?);
    data.get(offset..offset.checked_add(len)?)
}
