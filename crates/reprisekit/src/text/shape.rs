//! A run of Arabic letters (and the other right-to-left scripts of bidi class AL), with the marks
//! and joiners inside it, shapes through harfrust in the face that draws it, so its letters take
//! their joined forms and lam-alef its ligature. A shaped glyph keeps FreeType's advance; mark
//! offsets (GPOS) are not applied, so a mark draws where it would unshaped.

use super::Face;
use super::bidi::{self, Key};
use crate::fontfallback::FaceFile;
use rustc_hash::FxHashMap;
use std::rc::Rc;
use unicode_bidi::{BidiClass, bidi_class};

/// Whether a shaped run starts at `c`: a letter of a right-to-left script that may join.
pub(crate) fn starts_run(c: char) -> bool {
    c >= '\u{0600}' && bidi_class(c) == BidiClass::AL
}

/// Whether `text` holds a shaped run, whose letters draw in other forms when it is cut.
pub(crate) fn joins(text: &str) -> bool {
    text.chars().any(starts_run)
}

/// Whether a shaped run goes on through `c`: a letter, a mark on one, or a joiner.
pub(crate) fn continues_run(c: char) -> bool {
    starts_run(c) || joiner(c) || (c >= '\u{0300}' && bidi_class(c) == BidiClass::NSM)
}

/// ZWNJ and ZWJ, which steer joining and draw nothing.
pub(crate) fn joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// The length of the run `text` starts with, which [`starts_run`] its first character: up to a
/// character that does not go on with it, or a letter of another script, which shapes apart.
/// Tatweel and the Arabic letter mark belong to no one script, so they go on with any.
pub(crate) fn run_len(text: &str) -> usize {
    let script = |c: char| {
        let s = harfrust::unicode::script(c as u32);
        (s != harfrust::Script::COMMON && s != harfrust::Script::INHERITED).then_some(s)
    };
    let mut first = None;
    (text.char_indices())
        .find(|&(_, c)| {
            !continues_run(c)
                || (starts_run(c) && script(c).is_some_and(|s| *first.get_or_insert(s) != s))
        })
        .map_or(text.len(), |(i, _)| i)
}

/// A default-ignorable character a run may hold, which shaping drops: a joiner, the Arabic
/// letter mark, the grapheme joiner, or a variation selector. A face needs no glyph for it.
pub(crate) fn dropped(c: char) -> bool {
    joiner(c)
        || matches!(
            c,
            '\u{061c}'
                | '\u{034f}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180d}'
                | '\u{180f}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{e0100}'..='\u{e01ef}'
        )
}

/// Byte `at` of `run` moved past the dropped characters there. Shaping merges a dropped
/// character's cluster into the glyph before it in drawn order, which in a right-to-left run is
/// the letter after it; that letter's cluster moves back to its own first byte.
fn past_dropped(run: &str, at: u32) -> u32 {
    let mut k = at as usize;
    while let Some(c) = run
        .get(k..)
        .and_then(|r| r.chars().next())
        .filter(|&c| dropped(c))
    {
        k += c.len_utf8();
    }
    k as u32
}

/// A face runs shape in: the FreeType face that draws its glyphs, and the same font for harfrust.
struct Shaping {
    file: FaceFile,
    face: Face,
    font: harfrust::Font,
    /// One of the renderer's own faces, drawn as its text is; else a fallback face, smoothed.
    ui: bool,
}

/// The faces a renderer shaped in, by slot ([`super::Piece::Shaped`]), and the runs shaped so far.
#[derive(Default)]
pub(crate) struct Shapers {
    slots: Vec<Shaping>,
    by_file: FxHashMap<(FaceFile, bool), Option<u8>>,
    runs: FxHashMap<Key, Glyphs>,
    bytes: usize,
    /// The last runs too long for `runs`, newest first: a line lays each out several times in a
    /// row, alternating between them when it holds two.
    long: [Option<(Key, Glyphs)>; 2],
}

/// A run's glyphs in logical order: each glyph's cluster (the byte offset in the run of the first
/// character it draws) and its id.
pub(crate) type Glyphs = Rc<[(u32, u32)]>;

/// Bytes of shaped text kept before the cache starts over; a longer run is never kept.
const KEPT_BYTES: usize = 64 * 1024;
const LONGEST_KEPT: usize = 4096;

impl Shapers {
    /// The slot of `face`, opened from `file`, shaping the bytes `face` draws ([`font`]), drawn as
    /// the renderer's own face when `ui`; `None` when harfrust cannot read the font or every slot
    /// is taken.
    pub(crate) fn slot(&mut self, file: &FaceFile, face: &Face, ui: bool) -> Option<u8> {
        let id = (file.clone(), ui);
        if let Some(&slot) = self.by_file.get(&id) {
            return slot;
        }
        let slot = u8::try_from(self.slots.len()).ok().and_then(|slot| {
            let font = font(face, file.1)?;
            self.slots.push(Shaping {
                file: file.clone(),
                face: face.clone(),
                font,
                ui,
            });
            Some(slot)
        });
        self.by_file.insert(id, slot);
        slot
    }

    /// Slot `slot`'s file and face, and whether it is one of the renderer's own.
    pub(crate) fn face(&self, slot: u8) -> Option<(&FaceFile, &Face, bool)> {
        let s = self.slots.get(usize::from(slot))?;
        Some((&s.file, &s.face, s.ui))
    }

    /// Has `run` shape to `glyphs` in slot `slot`, as a font with other substitutions would.
    #[cfg(test)]
    pub(crate) fn remember(&mut self, slot: u8, run: &str, glyphs: Glyphs) {
        self.runs.insert(bidi::key(run, slot), glyphs);
    }

    /// The glyphs `run` shapes to in slot `slot`.
    pub(crate) fn shape(&mut self, slot: u8, run: &str) -> Option<Glyphs> {
        let key = bidi::key(run, slot);
        let long = self.long.iter().flatten().find(|(k, _)| *k == key);
        if let Some(glyphs) = self.runs.get(&key).or(long.map(|(_, g)| g)) {
            return Some(Rc::clone(glyphs));
        }
        let font = &self.slots.get(usize::from(slot))?.font;
        let shaper = harfrust::ShaperFont::new(font);
        let mut buf = harfrust::Buffer::new();
        buf.push_str(run);
        buf.set_direction(harfrust::Direction::RightToLeft);
        buf.guess_segment_properties();
        buf.set_cluster_level(harfrust::ClusterLevel::MonotoneCharacters);
        buf.set_flags(harfrust::BufferFlags::REMOVE_DEFAULT_IGNORABLES);
        harfrust::shape(&shaper, &mut buf, harfrust::ShapeOptions::new()).ok()?;
        // Right-to-left output comes in visual order; reversed it is the text's.
        let mut glyphs: Vec<(u32, u32)> = (buf.glyph_infos().iter().rev())
            .map(|g| (past_dropped(run, g.cluster), g.glyph_id))
            .collect();
        glyphs.sort_by_key(|g| g.0);
        let glyphs: Glyphs = glyphs.into();
        if run.len() <= LONGEST_KEPT {
            if self.bytes + run.len() > KEPT_BYTES {
                self.runs.clear();
                self.bytes = 0;
            }
            self.bytes += run.len();
            self.runs.insert(key, Rc::clone(&glyphs));
        } else {
            self.long.rotate_right(1);
            self.long[0] = Some((key, Rc::clone(&glyphs)));
        }
        Some(glyphs)
    }
}

/// Face `index` of `face`'s file for harfrust, from the bytes `face` was opened from.
fn font(face: &Face, index: u32) -> Option<harfrust::Font> {
    harfrust::Font::new(face.bytes.shared(), face_index(index))
}

/// The face of a font file an index names, without the named instance of a variable font that
/// FreeType keeps in its high bits: glyph ids are the same in every instance.
fn face_index(index: u32) -> u32 {
    index & 0xFFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_fonts_named_instance_shapes_in_its_face() {
        let lib = freetype::Library::init().expect("FreeType");
        let path = crate::pins::fonts().join("tahoma.ttf");
        let tahoma = super::super::fonts::open_face(&lib, &path, 0).expect("Tahoma opens");
        assert_eq!(face_index(3 << 16), 0);
        assert!(
            font(&tahoma, 3 << 16).is_some(),
            "Tahoma at named instance 3 opens"
        );
        assert_eq!(face_index((2 << 16) | 1), 1, "face 1 of a collection");
    }

    #[test]
    fn a_run_ends_where_its_letters_change_script() {
        assert_eq!(
            run_len("بَب\u{200c}ب ب"),
            11,
            "marks and joiners go on with it"
        );
        assert_eq!(run_len("بب\u{0710}\u{0712}"), 4, "Syriac shapes apart");
        assert_eq!(run_len("هـ"), 4, "a tatweel goes on with it");
        assert_eq!(run_len("بـب"), 6, "a tatweel goes on with it");
        assert_eq!(run_len("ب\u{061c}ب"), 6, "the letter mark goes on with it");
        assert_eq!(run_len("ـ\u{0710}"), 4, "a run starting at a tatweel");
    }
}
