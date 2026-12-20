//! The faces UI text falls back to for a char its own face lacks (e.g.
//! CJK), found through fontconfig and kept per block of code points.

use reprisexdg::worker::{Answer, WAIT, Worker};
use std::collections::HashMap;
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

/// Code points per block: a face found for one char of a block is tried
/// first for the rest of it, so a line of Han asks fontconfig once.
const BLOCK_BITS: u32 = 7;

/// Past this many chars remembered as drawn by no face, the record is
/// dropped: clients pick the text (window titles), so it stays bounded.
const MISSING_CAP: usize = 4096;

/// After fontconfig names no face for this many chars of a block it never named one for, it is
/// not asked about the block again for [`MISS_EXPIRY`].
const BLOCK_MISSES: u8 = 2;

/// How long a char or block fontconfig had nothing for goes unasked: a font installed meanwhile
/// is found on the next ask after it.
const MISS_EXPIRY: Duration = Duration::from_secs(600);

/// What fontconfig has answered for a block's chars: how many it named no face for, when they
/// reached [`BLOCK_MISSES`], and whether it named one for any (then every char of the block is
/// asked about).
#[derive(Default)]
struct BlockProbes {
    misses: u8,
    given_up: Option<Instant>,
    hit: bool,
}

/// The language a string's CJK chars are guessed to be in, which picks the shapes of its Han
/// from the faces fontconfig orders for that language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Ja,
    Ko,
}

impl Lang {
    /// The string's first kana sets Japanese, its first Hangul Korean. Han alone says nothing:
    /// `None` leaves the order to the user's locale. The middle dot and prolonged sound mark
    /// (U+30FB, U+30FC) set nothing, as Chinese text uses them too.
    pub(crate) fn guess(text: &str) -> Option<Lang> {
        text.chars().find_map(|ch| match ch as u32 {
            0x3040..=0x30FA | 0x30FD..=0x30FF | 0x31F0..=0x31FF => Some(Lang::Ja),
            0xFF66..=0xFF9F | 0x1B000..=0x1B16F => Some(Lang::Ja),
            0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Some(Lang::Ko),
            0xFFA0..=0xFFDC => Some(Lang::Ko),
            _ => None,
        })
    }

    fn tag(self) -> &'static CStr {
        match self {
            Lang::Ja => c"ja",
            Lang::Ko => c"ko",
        }
    }
}

/// Whether `ch` is a CJK char, whose shapes a [`Lang`] picks: Han, kana, Hangul, CJK punctuation
/// and fullwidth forms.
pub(crate) fn cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF
            | 0x2E80..=0x9FFF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7FF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x1B000..=0x1B16F
            | 0x20000..=0x3FFFF
    )
}

/// Whether `ch` is a control or unassigned code point, which no fallback face is looked up for.
pub(crate) fn no_fallback(ch: char) -> bool {
    matches!(
        ch.general_category(),
        GeneralCategory::Control | GeneralCategory::Unassigned
    )
}

/// The faces found so far, as `F`, each with the `K` it was opened from,
/// and which of them each block has used. A block's faces are tried in
/// the order they were found; fontconfig is asked only for a char none of
/// them has, and neither a char no face has nor a block it named nothing for
/// [`BLOCK_MISSES`] times and never named a face for is asked about again until `expiry` passes.
pub(crate) struct FallbackCache<K, F> {
    faces: Vec<(K, F)>,
    blocks: HashMap<(u32, bool, Option<Lang>), Vec<usize>>,
    missing: HashMap<(char, bool, Option<Lang>), Instant>,
    block_probes: HashMap<(u32, bool, Option<Lang>), BlockProbes>,
    expiry: Duration,
}

impl<K: PartialEq, F> Default for FallbackCache<K, F> {
    fn default() -> Self {
        FallbackCache {
            faces: Vec::new(),
            blocks: HashMap::new(),
            missing: HashMap::new(),
            block_probes: HashMap::new(),
            expiry: MISS_EXPIRY,
        }
    }
}

impl<K: PartialEq, F> FallbackCache<K, F> {
    /// [`FallbackCache::pick_keyed`]'s face alone, with a `find` that always answers.
    #[cfg(test)]
    pub fn pick(
        &mut self,
        ch: char,
        bold: bool,
        has: impl Fn(&F, char) -> bool,
        find: impl FnOnce(char, bool) -> Option<K>,
        open: impl FnOnce(&K) -> Option<F>,
    ) -> Option<&F> {
        let find = |ch, bold| Ok(find(ch, bold));
        let open = |key: &K| Ok(open(key));
        self.pick_keyed(ch, bold, None, has, find, open)
            .map(|(_, f)| f)
    }

    /// The face that draws `ch` (in the bold face when `bold`, for language `lang`) and the key
    /// it was opened from: one its block already used when `has` says it
    /// has `ch`, else what `find` names for it, opened by `open` unless an
    /// earlier find opened the same. `None` when no face has it, or `find`
    /// or `open` had [`NoAnswer`], which is not remembered: the next pick asks again. Each `lang`
    /// keeps its own blocks and misses, so a `ja` run never takes the face an unhinted run found.
    pub fn pick_keyed(
        &mut self,
        ch: char,
        bold: bool,
        lang: Option<Lang>,
        has: impl Fn(&F, char) -> bool,
        find: impl FnOnce(char, bool) -> Result<Option<K>, NoAnswer>,
        open: impl FnOnce(&K) -> Result<Option<F>, NoAnswer>,
    ) -> Option<(&K, &F)> {
        let expiry = self.expiry;
        if self
            .missing
            .get(&(ch, bold, lang))
            .is_some_and(|at| at.elapsed() < expiry)
        {
            return None;
        }
        let block = (ch as u32 >> BLOCK_BITS, bold, lang);
        let known = self
            .blocks
            .get(&block)
            .and_then(|used| used.iter().copied().find(|&i| has(&self.faces[i].1, ch)));
        let found = known.map(|i| Ok(Some(i))).unwrap_or_else(|| {
            let probes = self.block_probes.entry(block).or_default();
            if !probes.hit && probes.given_up.is_some_and(|at| at.elapsed() < expiry) {
                return Ok(None);
            }
            let Some(key) = find(ch, bold)? else {
                probes.misses = probes.misses.saturating_add(1);
                if !probes.hit && probes.misses >= BLOCK_MISSES {
                    probes.given_up = Some(Instant::now());
                }
                return Ok(None);
            };
            probes.hit = true;
            let i = match self.faces.iter().position(|(k, _)| *k == key) {
                Some(i) => i,
                None => {
                    let Some(face) = open(&key)? else {
                        return Ok(None);
                    };
                    self.faces.push((key, face));
                    self.faces.len() - 1
                }
            };
            let used = self.blocks.entry(block).or_default();
            if !used.contains(&i) {
                used.push(i);
            }
            Ok(Some(i))
        });
        match found {
            Ok(Some(i)) => Some((&self.faces[i].0, &self.faces[i].1)),
            Err(NoAnswer) => None,
            Ok(None) => {
                if self.missing.len() >= MISSING_CAP {
                    self.missing.clear();
                }
                self.missing.insert((ch, bold, lang), Instant::now());
                None
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many times [`fontconfig_face_for`] ran on this thread.
    pub(crate) static FONTCONFIG_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// fontconfig did not answer in time, so nothing is known about the char.
#[derive(Debug, PartialEq)]
pub(crate) struct NoAnswer;

/// The worker fontconfig is asked on, so a hung ask never stalls a host's loop.
static ASKS: LazyLock<Worker> = LazyLock::new(|| Worker::new("fontconfig"));

/// A face of a font file: the file and the face's index in it.
pub type FaceFile = (PathBuf, u32);

/// The file of the face fontconfig ranks first for sans-serif text that
/// has `ch` (bold when `bold`) in `lang`, else as the user's fontconfig rules and locale
/// order them. Outline faces, or with `bitmap` bitmap faces (fixed
/// strikes: a bitmap CJK font for mono text); never a colour face (an
/// emoji font). `None` when no such face has it, or fontconfig cannot
/// start. fontconfig reads the user's config and cache under home, so it
/// is asked on a worker for [`WAIT`]: past it, or while an ask it gave up
/// on hangs, [`NoAnswer`].
pub(crate) fn fontconfig_face_for(
    ch: char,
    bold: bool,
    bitmap: bool,
    lang: Option<Lang>,
) -> Result<Option<FaceFile>, NoAnswer> {
    #[cfg(test)]
    FONTCONFIG_ASKS.set(FONTCONFIG_ASKS.get() + 1);
    let q = fallback_query(ch, bold, lang);
    ASKS.ask(WAIT, move || sorted_face(&q, bitmap))
        .ok_or_else(|| {
            log::debug!("fontconfig does not answer; no fallback face for {ch:?} yet");
            NoAnswer
        })
}

/// What [`fontconfig_face_for`] asks fontconfig for.
fn fallback_query(ch: char, bold: bool, lang: Option<Lang>) -> FaceQuery<'static> {
    FaceQuery {
        family: c"sans-serif",
        lang: lang.map(Lang::tag),
        ch,
        bold,
        italic: None,
    }
}

/// What [`system_face`] looks for: a face of fontconfig family `family` (a generic name such
/// as `serif` or a family) for language `lang` (`ja`, `zh-cn`) that has `ch`, bold, and upright
/// or italic when `italic` says.
pub struct FaceQuery<'a> {
    pub family: &'a CStr,
    pub lang: Option<&'a CStr>,
    pub ch: char,
    pub bold: bool,
    pub italic: Option<bool>,
}

/// Queues on the fontconfig worker a match of regular upright `family`, as Pango asks for a
/// family in a font name, then runs `then` there with the matched file (`None` when no face
/// matches or fontconfig cannot start).
pub fn with_family_file<T: Send + 'static>(
    family: &str,
    then: impl FnOnce(Option<PathBuf>) -> T + Send + 'static,
) -> Answer<T> {
    let family = std::ffi::CString::new(family).ok();
    ASKS.send(move || {
        let file = family.and_then(|family| {
            let q = FaceQuery {
                family: &family,
                lang: None,
                ch: 'a',
                bold: false,
                italic: Some(false),
            };
            sorted_face(&q, false).map(|(path, _)| path)
        });
        then(file)
    })
}

/// The file and face index of the outline face fontconfig ranks first for `q`, as the user's
/// fontconfig rules and locale order them; never a colour face. `None` when no face has `q.ch`
/// or fontconfig cannot start.
pub fn system_face(q: &FaceQuery) -> Option<(PathBuf, u32)> {
    sorted_face(q, false)
}

fn sorted_face(q: &FaceQuery, bitmap: bool) -> Option<FaceFile> {
    use fontconfig_sys::constants::{
        FC_CHARSET, FC_FAMILY, FC_LANG, FC_SLANT, FC_SLANT_ITALIC, FC_SLANT_ROMAN, FC_WEIGHT,
        FC_WEIGHT_BOLD, FC_WEIGHT_REGULAR,
    };
    use fontconfig_sys::*;
    use std::ptr::null_mut;
    let (ch, bold) = (q.ch, q.bold);
    // SAFETY: every object made here is destroyed before the return; the
    // strings and charsets read from the sorted set's patterns are only
    // read while the set lives.
    unsafe {
        if FcInit() == 0 {
            return None;
        }
        // Rereads the configuration and font folders when they changed since the last rescan
        // interval, so a font installed this session is found.
        FcInitBringUptoDate();
        let pat = FcPatternCreate();
        if pat.is_null() {
            return None;
        }
        FcPatternAddString(pat, FC_FAMILY.as_ptr(), q.family.as_ptr().cast());
        if let Some(italic) = q.italic {
            let slant = if italic {
                FC_SLANT_ITALIC
            } else {
                FC_SLANT_ROMAN
            };
            FcPatternAddInteger(pat, FC_SLANT.as_ptr(), slant);
        }
        if let Some(lang) = q.lang {
            let langs = FcLangSetCreate();
            if !langs.is_null() {
                FcLangSetAdd(langs, lang.as_ptr().cast());
                FcPatternAddLangSet(pat, FC_LANG.as_ptr(), langs);
                FcLangSetDestroy(langs);
            }
        }
        let weight = if bold {
            FC_WEIGHT_BOLD
        } else {
            FC_WEIGHT_REGULAR
        };
        FcPatternAddInteger(pat, FC_WEIGHT.as_ptr(), weight);
        let want = FcCharSetCreate();
        if want.is_null() {
            FcPatternDestroy(pat);
            return None;
        }
        FcCharSetAddChar(want, ch as FcChar32);
        FcPatternAddCharSet(pat, FC_CHARSET.as_ptr(), want);
        FcConfigSubstitute(null_mut(), pat, FcMatchPattern);
        FcDefaultSubstitute(pat);
        let mut result = 0;
        let set = FcFontSort(null_mut(), pat, 1, null_mut(), &mut result);
        let mut out = None;
        if !set.is_null() {
            let (fonts, n) = ((*set).fonts, (*set).nfont);
            // An empty set may hold a null `fonts`.
            if n > 0 && !fonts.is_null() {
                out = first_with(std::slice::from_raw_parts(fonts, n as usize), ch, bitmap);
            }
            FcFontSetDestroy(set);
        }
        FcCharSetDestroy(want);
        FcPatternDestroy(pat);
        out
    }
}

/// The file of the first of `fonts` (fontconfig's sorted patterns) that has `ch` and is an
/// outline face, or a bitmap face with `bitmap`, and not a colour face.
///
/// # Safety
/// Every pattern in `fonts` is live for the call.
unsafe fn first_with(
    fonts: &[*mut fontconfig_sys::FcPattern],
    ch: char,
    bitmap: bool,
) -> Option<FaceFile> {
    use fontconfig_sys::constants::{FC_CHARSET, FC_COLOR, FC_FILE, FC_INDEX, FC_SCALABLE};
    use fontconfig_sys::*;
    use std::ptr::null_mut;
    for &font in fonts {
        // SAFETY: `font` is live (the caller's contract); the charset and file string it hands
        // out are owned by it and read before the return.
        unsafe {
            let mut cs = null_mut();
            let has = FcPatternGetCharSet(font, FC_CHARSET.as_ptr(), 0, &mut cs) == 0
                && FcCharSetHasChar(cs, ch as FcChar32) != 0;
            let flag = |name: &CStr| {
                let mut b = 0;
                FcPatternGetBool(font, name.as_ptr(), 0, &mut b) == 0 && b != 0
            };
            if !has || flag(FC_SCALABLE) == bitmap || flag(FC_COLOR) {
                continue;
            }
            let mut file = null_mut();
            if FcPatternGetString(font, FC_FILE.as_ptr(), 0, &mut file) != 0 {
                continue;
            }
            let mut index = 0;
            FcPatternGetInteger(font, FC_INDEX.as_ptr(), 0, &mut index);
            let path = CStr::from_ptr(file.cast()).to_string_lossy().into_owned();
            return Some((PathBuf::from(path), index.max(0) as u32));
        }
    }
    None
}

/// The strike (ppem) of a bitmap fallback face that stands in for UI text
/// at `size_px`: the one nearest it within 2 px, the larger on a tie
/// (bitmap CJK faces start at 12 px, beside 11 px Latin). `None` when
/// none is that close; the char is then drawn from an outline face.
pub(crate) fn fallback_strike(strikes: impl IntoIterator<Item = u32>, size_px: u32) -> Option<u32> {
    strikes
        .into_iter()
        .filter(|&p| p > 0 && p.abs_diff(size_px) <= 2)
        .min_by_key(|&p| (p.abs_diff(size_px), std::cmp::Reverse(p)))
}

/// How a char the UI face lacks draws at `size_px` on a canvas at `scale`, given the bitmap
/// fallback face's [`fallback_strike`] for `size_px`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FallbackDraw {
    /// The bitmap strike at this ppem, in mono.
    Strike(u32),
    /// An outline face at this device ppem, smoothed.
    Outline(u32),
}

/// Bitmap strikes draw only at scale 1. Off scale 1 the outline takes the strike's size times
/// the scale, so it fills the logical advance the strike set.
pub(crate) fn fallback_draw(strike: Option<u32>, size_px: u32, scale: u32) -> FallbackDraw {
    match strike {
        Some(p) if scale == 1 => FallbackDraw::Strike(p),
        Some(p) => FallbackDraw::Outline(p * scale),
        None => FallbackDraw::Outline(size_px * scale),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    type Fake = &'static str;

    fn has(f: &Fake, ch: char) -> bool {
        f.contains(ch)
    }

    #[test]
    fn a_block_asks_once_and_its_face_draws_the_rest() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let asked = Cell::new(0);
        let find = |_: char, _: bool| {
            asked.set(asked.get() + 1);
            Some(1)
        };
        assert_eq!(
            c.pick('中', false, has, find, |_| Some("中丁")),
            Some(&"中丁")
        );
        assert_eq!(c.pick('丁', false, has, find, |_| None), Some(&"中丁"));
        assert_eq!(asked.get(), 1, "the second char came from the block's face");
    }

    #[test]
    fn a_char_the_block_s_face_lacks_asks_again_and_shares_an_opened_face() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let opened = Cell::new(0);
        let open = |_: &u32| {
            opened.set(opened.get() + 1);
            Some("中")
        };
        c.pick('中', false, has, |_, _| Some(1), open);
        // `丁` shares `中`'s block but not its face: a second face.
        let got = c.pick('丁', false, has, |_, _| Some(2), |_| Some("丁"));
        assert_eq!(got, Some(&"丁"));
        // A char neither has that fontconfig names the first face for
        // reuses it.
        let got = c.pick('丂', false, |_, _| false, |_, _| Some(1), open);
        assert_eq!(got, Some(&"中"));
        assert_eq!(opened.get(), 1, "face 1 opened once");
    }

    #[test]
    fn a_char_no_face_has_is_not_asked_about_again() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let asked = Cell::new(0);
        let none = |_: char, _: bool| {
            asked.set(asked.get() + 1);
            None
        };
        assert_eq!(c.pick('\u{E000}', false, has, none, |_| None), None);
        assert_eq!(c.pick('\u{E000}', false, has, none, |_| None), None);
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_block_fontconfig_twice_had_nothing_for_is_not_asked_about_again() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let asked = Cell::new(0);
        let none = |_: char, _: bool| {
            asked.set(asked.get() + 1);
            None
        };
        for ch in '\u{E000}'..='\u{E07F}' {
            assert_eq!(c.pick(ch, false, has, none, |_| None), None);
        }
        assert_eq!(asked.get(), 2);
        c.pick('\u{E000}', true, has, none, |_| None);
        c.pick('\u{E080}', false, has, none, |_| None);
        assert_eq!(asked.get(), 4, "bold and the next block ask on their own");
    }

    #[test]
    fn a_char_and_block_fontconfig_had_nothing_for_are_asked_about_after_the_expiry() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let asked = Cell::new(0);
        let none = |_: char, _: bool| {
            asked.set(asked.get() + 1);
            None
        };
        for ch in ['\u{E000}', '\u{E001}', '\u{E002}'] {
            c.pick(ch, false, has, none, |_| None);
        }
        assert_eq!(asked.get(), 2, "the block is given up on before the expiry");
        c.expiry = Duration::ZERO;
        c.pick('\u{E000}', false, has, none, |_| None);
        c.pick('\u{E002}', false, has, none, |_| None);
        assert_eq!(
            asked.get(),
            4,
            "the missed char and the given-up block are asked again"
        );
    }

    #[test]
    fn a_char_fontconfig_did_not_answer_for_is_asked_about_again_and_gives_up_no_block() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let asked = Cell::new(0);
        let late = |_: char, _: bool| {
            asked.set(asked.get() + 1);
            Err(NoAnswer)
        };
        for ch in ['中', '中', '丁', '丂'] {
            assert!(
                c.pick_keyed(ch, false, None, has, late, |_| Ok(None))
                    .is_none()
            );
        }
        assert_eq!(asked.get(), 4, "each pick asks again");
        let got = c.pick('中', false, has, |_, _| Some(1), |_| Some("中丁"));
        assert_eq!(
            got,
            Some(&"中丁"),
            "the answer once it comes draws the char"
        );
    }

    #[test]
    fn a_face_whose_file_has_not_read_yet_is_opened_at_the_next_pick() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let found = |_: char, _: bool| Ok(Some(1));
        let waiting = c.pick_keyed('中', false, None, has, found, |_| Err(NoAnswer));
        assert!(waiting.is_none());
        let got = c.pick_keyed('中', false, None, has, found, |_| Ok(Some("中丁")));
        assert_eq!(got.map(|(_, f)| f), Some(&"中丁"));
    }

    #[test]
    fn a_block_fontconfig_named_a_face_for_is_asked_about_after_any_misses() {
        let mut c = FallbackCache::<u32, Fake>::default();
        let asked = Cell::new(0);
        let none = |_: char, _: bool| {
            asked.set(asked.get() + 1);
            None
        };
        c.pick('\u{1E00}', false, has, |_, _| Some(1), |_| Some("\u{1E00}"));
        for ch in '\u{1E01}'..='\u{1E7F}' {
            c.pick(ch, false, has, none, |_| None);
        }
        assert_eq!(
            asked.get(),
            0x7F,
            "every other char of the block was asked about"
        );
        let got = c.pick('\u{1E7F}', false, has, |_, _| None, |_| None);
        assert_eq!(got, None, "a char no face has is still remembered");
    }

    #[test]
    fn kana_makes_a_string_japanese_and_hangul_korean() {
        assert_eq!(Lang::guess("漢字のファイル.txt"), Some(Lang::Ja));
        assert_eq!(Lang::guess("ｶﾀｶﾅ"), Some(Lang::Ja), "halfwidth katakana");
        assert_eq!(Lang::guess("漢字 한국어"), Some(Lang::Ko));
        assert_eq!(
            Lang::guess("한글 かな"),
            Some(Lang::Ko),
            "the first script wins"
        );
        assert_eq!(Lang::guess("汉字文件.txt"), None, "Han alone says nothing");
        assert_eq!(Lang::guess("readme.txt"), None);
        assert_eq!(
            Lang::guess("列夫・托尔斯泰"),
            None,
            "the middle dot is no kana"
        );
        assert_eq!(Lang::guess("\u{30FC}"), None);
    }

    #[test]
    fn han_kana_hangul_and_fullwidth_forms_are_cjk_and_latin_is_not() {
        for ch in [
            '中',
            'の',
            'ア',
            '한',
            '\u{3001}',
            'Ａ',
            '\u{20000}',
            '\u{F900}',
        ] {
            assert!(cjk(ch), "U+{:04X}", ch as u32);
        }
        for ch in ['a', 'é', 'Ж', '\u{2014}', '\u{1F600}'] {
            assert!(!cjk(ch), "U+{:04X}", ch as u32);
        }
    }

    #[test]
    fn a_hinted_fallback_asks_fontconfig_for_its_language() {
        let tag = |lang| fallback_query('中', false, lang).lang;
        assert_eq!(tag(Some(Lang::Ja)), Some(c"ja"));
        assert_eq!(tag(Some(Lang::Ko)), Some(c"ko"));
        assert_eq!(tag(None), None, "no hint leaves the order to the locale");
        assert_eq!(fallback_query('中', true, None).family, c"sans-serif");
    }

    #[test]
    fn each_language_keeps_its_own_face_for_a_block() {
        let mut c = FallbackCache::<&str, Fake>::default();
        let asked = Cell::new(0);
        let mut pick = |ch, lang: Option<Lang>| {
            let key = match lang {
                Some(Lang::Ja) => "jp",
                Some(Lang::Ko) => "kr",
                None => "sc",
            };
            let find = |_: char, _: bool| {
                asked.set(asked.get() + 1);
                Ok(Some(key))
            };
            let open = |k: &&str| Ok(Some(if *k == "sc" { "中丁 sc" } else { "中丁" }));
            c.pick_keyed(ch, false, lang, has, find, open)
                .map(|(k, _)| *k)
        };
        assert_eq!(pick('中', None), Some("sc"));
        assert_eq!(pick('中', Some(Lang::Ja)), Some("jp"), "not the sc face");
        assert_eq!(pick('中', Some(Lang::Ko)), Some("kr"));
        assert_eq!(asked.get(), 3, "each language asks on its own");
        assert_eq!(pick('丁', Some(Lang::Ja)), Some("jp"));
        assert_eq!(pick('丁', None), Some("sc"));
        assert_eq!(asked.get(), 3, "each block's face draws the rest of it");
    }

    #[test]
    fn controls_and_unassigned_code_points_take_no_fallback() {
        for ch in [
            '\0',
            '\t',
            '\u{7F}',
            '\u{9F}',
            '\u{0378}',
            '\u{40000}',
            '\u{FFFF}',
        ] {
            assert!(no_fallback(ch), "U+{:04X}", ch as u32);
        }
        for ch in ['a', '中', '\u{E000}', '\u{F0001}', '\u{200D}', '\u{1F600}'] {
            assert!(!no_fallback(ch), "U+{:04X}", ch as u32);
        }
    }

    #[test]
    fn bold_and_regular_pick_their_own_faces() {
        let mut c = FallbackCache::<u32, Fake>::default();
        c.pick('中', false, has, |_, _| Some(1), |_| Some("中"));
        let bold = c.pick(
            '中',
            true,
            has,
            |_, b| Some(if b { 2 } else { 1 }),
            |_| Some("中 bold"),
        );
        assert_eq!(bold, Some(&"中 bold"));
    }

    #[test]
    fn a_bitmap_fallback_takes_the_strike_nearest_the_size() {
        let wqy = [12, 13, 15, 16];
        assert_eq!(
            fallback_strike(wqy, 11),
            Some(12),
            "12 px beside 11 px text"
        );
        assert_eq!(fallback_strike(wqy, 13), Some(13));
        assert_eq!(fallback_strike(wqy, 14), Some(15), "the larger on a tie");
        assert_eq!(fallback_strike(wqy, 9), None, "none within 2 px");
        assert_eq!(fallback_strike([], 11), None);
    }

    #[test]
    fn a_bitmap_strike_draws_at_scale_1_and_an_outline_of_its_size_off_it() {
        assert_eq!(fallback_draw(Some(12), 11, 1), FallbackDraw::Strike(12));
        assert_eq!(fallback_draw(Some(12), 11, 2), FallbackDraw::Outline(24));
        assert_eq!(fallback_draw(Some(12), 11, 3), FallbackDraw::Outline(36));
        assert_eq!(fallback_draw(None, 11, 1), FallbackDraw::Outline(11));
        assert_eq!(fallback_draw(None, 11, 2), FallbackDraw::Outline(22));
    }

    #[test]
    fn an_empty_sorted_set_names_no_face() {
        // SAFETY: no patterns to read.
        assert_eq!(unsafe { first_with(&[], '中', false) }, None);
    }

    #[test]
    fn a_system_face_is_named_by_family_weight_slant_and_language() {
        // Only CI's font environment (scripts/pin-env: DejaVu alone) fixes the faces there are.
        if !std::env::var_os("REPRISE_TEST_STRICT").is_some_and(|v| v != "0") {
            return;
        }
        let file = |family: &CStr, lang: Option<&CStr>, ch, bold, italic| {
            let q = FaceQuery {
                family,
                lang,
                ch,
                bold,
                italic,
            };
            system_face(&q).map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
        };
        assert_eq!(
            file(c"serif", None, 'a', true, Some(true)).as_deref(),
            Some("DejaVuSerif-BoldItalic.ttf")
        );
        assert_eq!(
            file(c"monospace", None, 'a', false, Some(false)).as_deref(),
            Some("DejaVuSansMono.ttf")
        );
        assert_eq!(
            file(c"sans-serif", Some(c"ja"), '\u{4E00}', false, None),
            None,
            "no face has Han"
        );
    }

    #[test]
    fn fontconfig_names_a_cjk_face_for_han_when_one_is_installed() {
        // Machines without a CJK font have nothing to name.
        let Ok(Some((path, _))) = fontconfig_face_for('中', false, false, None) else {
            return;
        };
        assert!(path.exists(), "{path:?}");
        assert_eq!(
            fontconfig_face_for('\u{10FFFD}', false, false, None),
            Ok(None),
            "no face has it"
        );
    }

    /// Whether `family` asked for with `antialias` (None: unset) keeps its embedded bitmaps
    /// under the packaged `20-reprise-tahoma.conf` alone.
    fn packaged_rule_keeps_bitmaps(family: &CStr, antialias: Option<bool>) -> bool {
        use fontconfig_sys::constants::{FC_ANTIALIAS, FC_EMBEDDED_BITMAP, FC_FAMILY};
        use fontconfig_sys::*;
        let rule = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/fontconfig/20-reprise-tahoma.conf\0"
        );
        // SAFETY: every object made here is destroyed before the return.
        unsafe {
            let config = FcConfigCreate();
            assert!(
                FcConfigParseAndLoad(config, rule.as_ptr(), 1) != 0,
                "the rule loads"
            );
            let (pat, font) = (FcPatternCreate(), FcPatternCreate());
            FcPatternAddString(pat, FC_FAMILY.as_ptr(), family.as_ptr().cast());
            FcPatternAddString(font, FC_FAMILY.as_ptr(), family.as_ptr().cast());
            if let Some(aa) = antialias {
                FcPatternAddBool(pat, FC_ANTIALIAS.as_ptr(), aa as FcBool);
            }
            let out = FcFontRenderPrepare(config, pat, font);
            let mut keeps = 1;
            FcPatternGetBool(out, FC_EMBEDDED_BITMAP.as_ptr(), 0, &mut keeps);
            for p in [out, font, pat] {
                FcPatternDestroy(p);
            }
            FcConfigDestroy(config);
            keeps != 0
        }
    }

    #[test]
    fn smoothed_tahoma_in_other_programs_draws_from_its_outlines() {
        assert!(!packaged_rule_keeps_bitmaps(c"Tahoma", Some(true)));
        assert!(!packaged_rule_keeps_bitmaps(c"Tahoma", None));
        assert!(packaged_rule_keeps_bitmaps(c"Tahoma", Some(false)));
        assert!(packaged_rule_keeps_bitmaps(c"DejaVu Sans", Some(true)));
    }
}
