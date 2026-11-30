//! The system faces that stand in for a font a document names but does not carry. The viewer
//! asks fontconfig for one face per [`SLOTS`] entry and hands the files to the renderer on its
//! command line; the renderer maps them before it confines itself, and its font resolver picks
//! a slot from what the document says of the font: a CID font of a Japanese, Chinese or Korean
//! collection gets that script's face, any other the Latin face of its kind. The 14 standard
//! fonts stay hayro's own.

use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use hayro::hayro_interpret::font::{FallbackFontQuery, FontData, FontQuery};
use hayro::hayro_interpret::hayro_cmap::CidFamily;

/// A face fontconfig is asked for.
struct Slot {
    family: &'static CStr,
    lang: Option<&'static CStr>,
    ch: char,
    bold: bool,
    italic: bool,
}

const fn latin(family: &'static CStr, bold: bool, italic: bool) -> Slot {
    Slot {
        family,
        lang: None,
        ch: 'A',
        bold,
        italic,
    }
}

const fn cjk(family: &'static CStr, lang: &'static CStr, ch: char) -> Slot {
    Slot {
        family,
        lang: Some(lang),
        ch,
        bold: false,
        italic: false,
    }
}

/// Sans, serif and fixed-pitch, each regular, bold, italic and bold italic ([`latin_slot`]),
/// then the Japanese, simplified Chinese, traditional Chinese and Korean faces, sans and serif
/// ([`cjk_slot`]).
const SLOTS: [Slot; 20] = [
    latin(c"sans-serif", false, false),
    latin(c"sans-serif", true, false),
    latin(c"sans-serif", false, true),
    latin(c"sans-serif", true, true),
    latin(c"serif", false, false),
    latin(c"serif", true, false),
    latin(c"serif", false, true),
    latin(c"serif", true, true),
    latin(c"monospace", false, false),
    latin(c"monospace", true, false),
    latin(c"monospace", false, true),
    latin(c"monospace", true, true),
    cjk(c"sans-serif", c"ja", '\u{4E00}'),
    cjk(c"serif", c"ja", '\u{4E00}'),
    cjk(c"sans-serif", c"zh-cn", '\u{4E00}'),
    cjk(c"serif", c"zh-cn", '\u{4E00}'),
    cjk(c"sans-serif", c"zh-tw", '\u{4E00}'),
    cjk(c"serif", c"zh-tw", '\u{4E00}'),
    cjk(c"sans-serif", c"ko", '\u{AC00}'),
    cjk(c"serif", c"ko", '\u{AC00}'),
];

/// The largest font file mapped.
const MAX_FILE: u64 = 64 << 20;

/// A slot's face: its file and the face's index in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub slot: usize,
    pub index: u32,
    pub path: PathBuf,
}

/// The faces fontconfig names for the slots, asked once per process.
pub fn system() -> &'static [Face] {
    static FACES: OnceLock<Vec<Face>> = OnceLock::new();
    FACES.get_or_init(|| {
        let faces: Vec<Face> = (SLOTS.iter().enumerate())
            .filter_map(|(slot, s)| {
                let q = reprisekit::text::FaceQuery {
                    family: s.family,
                    lang: s.lang,
                    ch: s.ch,
                    bold: s.bold,
                    italic: Some(s.italic),
                };
                let (path, index) = reprisekit::text::system_face(&q)?;
                Some(Face { slot, index, path })
            })
            .collect();
        log::debug!("fallback faces: {faces:?}");
        faces
    })
}

/// `faces` as the renderer's arguments: `--font SLOT INDEX PATH` each.
pub fn to_args(faces: &[Face]) -> Vec<std::ffi::OsString> {
    let mut args = Vec::new();
    for f in faces {
        args.push("--font".into());
        args.push(f.slot.to_string().into());
        args.push(f.index.to_string().into());
        args.push(f.path.clone().into_os_string());
    }
    args
}

/// The slot of a Latin face: sans, serif or fixed-pitch, then bold and italic.
fn latin_slot(q: &FallbackFontQuery) -> usize {
    let kind = match (q.is_fixed_pitch, q.is_serif) {
        (true, _) => 2,
        (false, true) => 1,
        (false, false) => 0,
    };
    kind * 4 + usize::from(q.is_bold) + 2 * usize::from(q.is_italic)
}

/// The slot of a CID font's collection, none for one no script face stands in for.
fn cjk_slot(q: &FallbackFontQuery) -> Option<usize> {
    let script = match q.character_collection.as_ref()?.family {
        CidFamily::AdobeJapan1 => 0,
        CidFamily::AdobeGB1 => 1,
        CidFamily::AdobeCNS1 => 2,
        CidFamily::AdobeKorea1 => 3,
        _ => return None,
    };
    Some(12 + script * 2 + usize::from(q.is_serif))
}

/// The slot a fallback query takes.
fn slot_of(q: &FallbackFontQuery) -> usize {
    cjk_slot(q).unwrap_or_else(|| latin_slot(q))
}

/// The renderer's faces, each slot's file mapped.
#[derive(Default)]
pub struct Mapped {
    slots: Vec<Option<(FontData, u32)>>,
}

impl Mapped {
    /// Maps each of `faces`' files once, however many slots share it. A file that cannot be
    /// read, or is larger than [`MAX_FILE`], leaves its slots to hayro's own fonts.
    pub fn map(faces: &[Face]) -> Mapped {
        let mut files: Vec<(&Path, FontData)> = Vec::new();
        let mut slots = vec![None; SLOTS.len()];
        for f in faces.iter().filter(|f| f.slot < SLOTS.len()) {
            let data = match files.iter().find(|(p, _)| *p == f.path) {
                Some((_, d)) => d.clone(),
                None => match map_file(&f.path) {
                    Ok(d) => {
                        files.push((&f.path, d.clone()));
                        d
                    }
                    Err(e) => {
                        eprintln!("reprise-docview: {}: {e}", f.path.display());
                        continue;
                    }
                },
            };
            slots[f.slot] = Some((data, f.index));
        }
        Mapped { slots }
    }

    /// The bytes mapped, for the renderer's address space.
    pub fn mapped_bytes(&self) -> u64 {
        let mut seen: Vec<*const u8> = Vec::new();
        let mut total = 0;
        for (d, _) in self.slots.iter().flatten() {
            let bytes = (**d).as_ref();
            if !seen.contains(&bytes.as_ptr()) {
                seen.push(bytes.as_ptr());
                total += bytes.len() as u64;
            }
        }
        total
    }

    /// The face for `q`: hayro's own for a standard font or a slot without a face.
    pub fn resolve(&self, q: &FontQuery) -> (FontData, u32) {
        match q {
            FontQuery::Standard(s) => s.get_font_data(),
            FontQuery::Fallback(f) => (self.slots.get(slot_of(f)).cloned().flatten())
                .unwrap_or_else(|| f.pick_standard_font().get_font_data()),
        }
    }
}

/// A file mapped read-only for the life of the process.
struct Map {
    ptr: *const u8,
    len: usize,
}

// SAFETY: the mapping is read-only and never unmapped, so any thread may read it.
unsafe impl Send for Map {}
// SAFETY: as above.
unsafe impl Sync for Map {}

impl AsRef<[u8]> for Map {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: `ptr` maps `len` readable bytes for the life of the process.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

fn map_file(path: &Path) -> std::io::Result<FontData> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if len == 0 || len > MAX_FILE {
        return Err(std::io::Error::other(format!("{len} bytes")));
    }
    // SAFETY: a fresh private read-only mapping of an open file; the descriptor may close after.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len as usize,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Arc::new(Map {
        ptr: ptr.cast(),
        len: len as usize,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hayro::hayro_interpret::hayro_cmap::CharacterCollection;

    fn query(fixed: bool, serif: bool, bold: bool, italic: bool) -> FallbackFontQuery {
        FallbackFontQuery {
            is_fixed_pitch: fixed,
            is_serif: serif,
            is_bold: bold,
            is_italic: italic,
            ..FallbackFontQuery::default()
        }
    }

    fn cid(family: CidFamily, serif: bool) -> FallbackFontQuery {
        FallbackFontQuery {
            character_collection: Some(CharacterCollection {
                family,
                supplement: 0,
            }),
            ..query(false, serif, true, false)
        }
    }

    #[test]
    fn each_query_takes_the_slot_of_its_kind() {
        let at = |q: &FallbackFontQuery| {
            let s = &SLOTS[slot_of(q)];
            (
                s.family.to_str().unwrap(),
                s.lang.map(|l| l.to_str().unwrap()),
                s.bold,
                s.italic,
            )
        };
        assert_eq!(
            at(&query(false, false, false, false)),
            ("sans-serif", None, false, false)
        );
        assert_eq!(
            at(&query(false, true, true, false)),
            ("serif", None, true, false)
        );
        assert_eq!(
            at(&query(true, true, true, true)),
            ("monospace", None, true, true)
        );
        assert_eq!(
            at(&cid(CidFamily::AdobeJapan1, false)),
            ("sans-serif", Some("ja"), false, false)
        );
        assert_eq!(
            at(&cid(CidFamily::AdobeGB1, true)),
            ("serif", Some("zh-cn"), false, false)
        );
        assert_eq!(at(&cid(CidFamily::AdobeCNS1, false)).1, Some("zh-tw"));
        assert_eq!(at(&cid(CidFamily::AdobeKorea1, false)).1, Some("ko"));
        assert_eq!(
            at(&cid(CidFamily::AdobeIdentity, false)),
            ("sans-serif", None, true, false),
            "an Identity font takes the Latin face"
        );
    }

    #[test]
    fn a_file_shared_by_slots_maps_once_and_a_missing_one_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("face.ttc");
        std::fs::write(&file, b"not a font, but bytes").unwrap();
        let faces = [
            Face {
                slot: 12,
                index: 0,
                path: file.clone(),
            },
            Face {
                slot: 14,
                index: 2,
                path: file.clone(),
            },
            Face {
                slot: 0,
                index: 0,
                path: dir.path().join("gone.ttf"),
            },
        ];
        let m = Mapped::map(&faces);
        assert_eq!(m.mapped_bytes(), 21);
        let (data, index) = m.resolve(&FontQuery::Fallback(cid(CidFamily::AdobeGB1, false)));
        assert_eq!(
            ((*data).as_ref(), index),
            (&b"not a font, but bytes"[..], 2)
        );
        let (data, _) = m.resolve(&FontQuery::Fallback(query(false, false, false, false)));
        assert_ne!(
            (*data).as_ref(),
            &b"not a font, but bytes"[..],
            "hayro's own sans"
        );
    }
}
