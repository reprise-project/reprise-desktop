//! A font a document's text pages are set in: its file read once, the glyphs its pages use
//! numbered as they first come, and how they embed. A static font embeds as a subset of its
//! file (the numbers are the subset's), made once when the document is done; a page that adds
//! glyphs only checks that a subset of the new ones can be made. A variable font or an instance
//! of one embeds as Type 3 fonts of [`TYPE3_GLYPHS`] glyphs each, every glyph drawn from its
//! outline at the instance FreeType draws, as no subset of the file tells its instances apart.

use super::num;
use reprisekit::text::{EmbedFace, FaceFile, Segment};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use subsetter::GlyphRemapper;

/// The glyphs one Type 3 font holds: its codes are one byte.
pub(super) const TYPE3_GLYPHS: usize = 256;

pub(super) struct Font {
    pub face: FaceFile,
    data: Rc<Vec<u8>>,
    embed: EmbedFace,
    /// Its font objects, numbered as pages first use them: one Type0 font, or a Type 3 font per
    /// [`TYPE3_GLYPHS`] glyphs.
    pub ids: Vec<usize>,
    /// Per glyph by its number: the text it reads as (the first it stood for) and its advance in
    /// thousandths of an em.
    pub cids: Vec<(String, f64)>,
    pub kind: Kind,
}

pub(super) enum Kind {
    Subset {
        glyphs: GlyphRemapper,
    },
    Drawn {
        numbers: HashMap<u16, usize>,
        /// Per glyph by its number: its Type 3 glyph procedure and its ink's box, in thousandths
        /// of an em.
        procs: Vec<(String, [f64; 4])>,
    },
}

/// What a page's glyphs add to a font, from [`Font::with`].
pub(super) enum Grown {
    Nothing,
    Subset(GlyphRemapper),
    /// The new glyphs, their advances and procedures.
    Drawn(Vec<(u16, f64, (String, [f64; 4]))>),
}

/// A glyph as a text page sets it, from [`Font::cid`].
pub(super) struct Code {
    /// Which of its font's objects holds it.
    pub part: usize,
    /// Its code in that object, in hex.
    pub hex: String,
    /// Its advance in thousandths of an em.
    pub width: f64,
    /// Whether its ToUnicode entry reads as the text it stands for here.
    pub read: bool,
}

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
    /// `face` read from its file; `None` when it cannot be embedded: unreadable, or no subset of
    /// it can be made.
    pub fn open(face: &FaceFile) -> Option<Font> {
        let data = Rc::new(std::fs::read(&face.0).ok()?);
        let embed = EmbedFace::new(data.clone(), face.1)?;
        let kind = match face.1 >> 16 == 0 && !embed.variable() {
            true => {
                let glyphs = GlyphRemapper::new();
                subset(&data, face.1, &glyphs)?;
                Kind::Subset { glyphs }
            }
            false => Kind::Drawn {
                numbers: HashMap::new(),
                procs: Vec::new(),
            },
        };
        let mut f = Font {
            face: face.clone(),
            data,
            embed,
            ids: Vec::new(),
            cids: Vec::new(),
            kind,
        };
        if let Kind::Subset { .. } = f.kind {
            f.cids.push((String::new(), f.width(0)));
        }
        Some(f)
    }

    /// What `gids` add to its glyphs; `Err` when a subset of the new ones cannot be made or a
    /// glyph has no outline.
    pub fn with(&self, gids: &[u16]) -> Result<Grown, ()> {
        match &self.kind {
            Kind::Subset { glyphs } => {
                let mut new = GlyphRemapper::new();
                for &g in gids.iter().filter(|&&g| glyphs.get(g).is_none()) {
                    new.remap(g);
                }
                if new.num_gids() == 1 {
                    return Ok(Grown::Nothing);
                }
                subset(&self.data, self.face.1, &new).ok_or(())?;
                let mut grown = glyphs.clone();
                for g in new.remapped_gids() {
                    grown.remap(g);
                }
                Ok(Grown::Subset(grown))
            }
            Kind::Drawn { numbers, .. } => {
                let mut new: Vec<(u16, f64, _)> = Vec::new();
                let mut seen = HashSet::new();
                for &g in gids {
                    if numbers.contains_key(&g) || !seen.insert(g) {
                        continue;
                    }
                    let width = self.width(g);
                    new.push((g, width, self.proc(g, width).ok_or(())?));
                }
                Ok(Grown::Drawn(new))
            }
        }
    }

    /// `grown`, from [`Font::with`], made its glyphs.
    pub fn take(&mut self, grown: Grown) {
        match (grown, &mut self.kind) {
            (Grown::Nothing, _) => {}
            (Grown::Subset(new), Kind::Subset { glyphs }) => {
                let added: Vec<u16> = new.remapped_gids().skip(self.cids.len()).collect();
                *glyphs = new;
                for gid in added {
                    let width = self.width(gid);
                    self.cids.push((String::new(), width));
                }
            }
            (Grown::Drawn(new), Kind::Drawn { numbers, procs }) => {
                for (gid, width, proc) in new {
                    numbers.insert(gid, procs.len());
                    procs.push(proc);
                    self.cids.push((String::new(), width));
                }
            }
            _ => unreachable!("a font grows by what it gave"),
        }
    }

    /// Glyph `gid` as a page sets it to read as `text`: the first text a glyph stands for is its
    /// ToUnicode entry. An empty `text`, a further glyph of one letter, never reads by that entry.
    pub fn cid(&mut self, gid: u16, text: &str) -> Code {
        let (part, hex, number) = match &self.kind {
            Kind::Subset { glyphs, .. } => {
                let cid = glyphs.get(gid).expect("a glyph taken in");
                (0, format!("{cid:04X}"), usize::from(cid))
            }
            Kind::Drawn { numbers, .. } => {
                let n = numbers[&gid];
                let code = n % TYPE3_GLYPHS;
                (n / TYPE3_GLYPHS, format!("{code:02X}"), n)
            }
        };
        let (read, width) = &mut self.cids[number];
        if read.is_empty() {
            *read = text.to_string();
        }
        Code {
            part,
            hex,
            width: *width,
            read: !text.is_empty() && *read == text,
        }
    }

    fn width(&self, gid: u16) -> f64 {
        let units = self.embed.advance(gid.into()).unwrap_or(0) as f64;
        units * 1000.0 / f64::from(self.embed.units_per_em())
    }

    /// Glyph `gid` as a Type 3 glyph procedure `width` wide filling its outline, and its ink's
    /// box, in thousandths of an em; `None` when it has no outline.
    fn proc(&self, gid: u16, width: f64) -> Option<(String, [f64; 4])> {
        let k = 1000.0 / f64::from(self.embed.units_per_em());
        let mut path = String::new();
        let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let mut point = |path: &mut String, (x, y): (f64, f64)| {
            let (x, y) = (x * k, y * k);
            bbox = [
                bbox[0].min(x),
                bbox[1].min(y),
                bbox[2].max(x),
                bbox[3].max(y),
            ];
            let _ = write!(path, "{} {} ", num(x), num(y));
        };
        let mut at = (0.0, 0.0);
        for s in self.embed.outline(gid.into())? {
            let op = match s {
                Segment::Move(p) => {
                    if !path.is_empty() {
                        path.push_str("h\n");
                    }
                    point(&mut path, p);
                    at = p;
                    "m"
                }
                Segment::Line(p) => {
                    point(&mut path, p);
                    at = p;
                    "l"
                }
                Segment::Quad(c, p) => {
                    let third = |from: (f64, f64)| {
                        (
                            from.0 + (c.0 - from.0) * 2.0 / 3.0,
                            from.1 + (c.1 - from.1) * 2.0 / 3.0,
                        )
                    };
                    point(&mut path, third(at));
                    point(&mut path, third(p));
                    point(&mut path, p);
                    at = p;
                    "c"
                }
                Segment::Cubic(c1, c2, p) => {
                    point(&mut path, c1);
                    point(&mut path, c2);
                    point(&mut path, p);
                    at = p;
                    "c"
                }
            };
            path.push_str(op);
            path.push('\n');
        }
        let bbox = match path.is_empty() {
            true => [0.0; 4],
            false => {
                path.push_str("h f\n");
                [
                    bbox[0].floor(),
                    bbox[1].floor(),
                    bbox[2].ceil(),
                    bbox[3].ceil(),
                ]
            }
        };
        let head = format!("{} 0 {} d1\n", num(width), bbox.map(num).join(" "));
        Some((head + &path, bbox))
    }

    /// The font program it embeds: the subset of its file holding its glyphs, or that subset's
    /// `CFF ` table for CFF outlines. `None` for a drawn font, or when the subsetter refuses the
    /// whole set though each page's glyphs subset.
    pub fn program(&self) -> Option<Vec<u8>> {
        let Kind::Subset { glyphs } = &self.kind else {
            return None;
        };
        let made = subset(&self.data, self.face.1, glyphs)?;
        match self.is_cff() {
            true => Some(cff(&made)?.to_vec()),
            false => Some(made),
        }
    }

    /// Whether its file has CFF outlines.
    pub fn is_cff(&self) -> bool {
        table(&self.data, self.face.1, b"CFF ").is_some()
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
        if let Kind::Subset { glyphs, .. } = &self.kind {
            glyphs.remapped_gids().for_each(|g| g.hash(&mut h));
        }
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

/// The `CFF ` table of a subset with CFF outlines.
fn cff(subset: &[u8]) -> Option<&[u8]> {
    subset.starts_with(b"OTTO").then_some(())?;
    table(subset, 0, b"CFF ")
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
