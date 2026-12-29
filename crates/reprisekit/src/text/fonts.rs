use super::Face;
use super::{LoadedFace, TextRenderer};
use crate::fontcache::{FontBytes, Stamp, Unread, package_owned};
use crate::theme::FontConfig;
use fontdb::{Database, Family, Query, Weight};
use freetype::Library;
use freetype::face::LoadFlag;
use freetype::ffi::{FT_ENCODING_MS_SYMBOL, FT_Select_Charmap};
use reprisexdg::mutex::lock;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

fn find_face(
    db: &Database,
    families: &[String],
    generic: bool,
    weight: Weight,
    style: fontdb::Style,
) -> Option<(fontdb::ID, PathBuf, u32, String, fontdb::Style)> {
    let mut fams: Vec<Family> = families.iter().map(|f| Family::Name(f.as_str())).collect();
    if generic {
        fams.push(Family::SansSerif);
    }
    let id = db.query(&Query { families: &fams, weight, style, ..Query::default() })?;
    let (source, index) = db.face_source(id)?;
    let path = match source {
        fontdb::Source::File(path) => path,
        fontdb::Source::SharedFile(path, _) => path,
        fontdb::Source::Binary(_) => return None,
    };
    let info = db.face(id)?;
    let family = info.families.first().map(|(name, _)| name.clone()).unwrap_or_default();
    Some((id, path, index, family, info.style))
}

/// The face closest to `weight` and `style`; one that does not open is passed over.
fn load_face(
    lib: &Library,
    db: &Database,
    families: &[String],
    generic: bool,
    weight: Weight,
    style: fontdb::Style,
) -> Option<LoadedFace> {
    let mut left: Option<Database> = None;
    loop {
        let (id, path, index, family, matched_style) =
            find_face(left.as_ref().unwrap_or(db), families, generic, weight, style)?;
        let Ok(mut face) = open_face(lib, &path, index) else {
            left.get_or_insert_with(|| db.clone()).remove_face(id);
            continue;
        };
        let (index, italic) = match set_named_instance(lib, &mut face, index, weight, style) {
            Some((at, italic)) => (at, italic),
            None => (index, false),
        };
        let italic = italic || matched_style != fontdb::Style::Normal;
        log::info!(
            "font {families:?} weight {weight:?} style {style:?}: {family} ({} face {index})",
            path.display()
        );
        return Some(LoadedFace {
            face,
            stray: stray_note(&path, &family, || format!("{families:?}")),
            file: (path, index),
            family,
            italic,
            thin: None,
        });
    }
}

/// Sets variable `face`, opened at `index`, to its named instance nearest `weight` and `style`.
/// Returns the index that opens the file there (`index | n << 16`, n from 1 as FreeType and
/// fontconfig number them) and whether it is italic. `None`, the face left as it was, for a static
/// face, one already at an instance, or when the nearest is the default.
fn set_named_instance(
    lib: &Library,
    face: &mut Face,
    index: u32,
    weight: Weight,
    style: fontdb::Style,
) -> Option<(u32, bool)> {
    use freetype::ffi;
    if index >> 16 != 0 || face.raw().face_flags & ffi::FT_FACE_FLAG_MULTIPLE_MASTERS == 0 {
        return None;
    }
    let raw = face.raw_mut() as *mut ffi::FT_FaceRec;
    let mut var: *mut ffi::FT_MM_Var = std::ptr::null_mut();
    // SAFETY: `raw` is the live face `face` lends mutably for the call; FreeType may fill in the
    // face's variation data and writes `var`.
    if unsafe { ffi::FT_Get_MM_Var(raw, &mut var) } != 0 || var.is_null() {
        return None;
    }
    // SAFETY: FreeType filled `var` with `num_axis` axes and `num_namedstyles` named styles of
    // `num_axis` coordinates each, valid until `FT_Done_MM_Var` below.
    let picked = unsafe {
        let v = &*var;
        let axes: Vec<Axis> = (0..v.num_axis as usize)
            .map(|i| {
                let a = &*v.axis.add(i);
                Axis { tag: a.tag as u32, default: a.def as f64 / 65536.0 }
            })
            .collect();
        let instances: Vec<Vec<f64>> = (0..v.num_namedstyles as usize)
            .map(|i| {
                let coords = (*v.namedstyle.add(i)).coords;
                (0..axes.len()).map(|a| *coords.add(a) as f64 / 65536.0).collect()
            })
            .collect();
        nearest_instance(&axes, &instances, weight, style)
    };
    // SAFETY: `var` came from `FT_Get_MM_Var` on a face of `lib` and is freed once.
    unsafe { ffi::FT_Done_MM_Var(lib.raw(), var) };
    let (n, italic) = picked?;
    let n = n as u32 + 1;
    // SAFETY: as above; `n` is one of the face's named instances, counted from 1.
    if unsafe { ffi::FT_Set_Named_Instance(raw, n) } != 0 {
        return None;
    }
    Some((index | n << 16, italic))
}

struct Axis {
    tag: u32,
    default: f64,
}

const WGHT: u32 = u32::from_be_bytes(*b"wght");
const ITAL: u32 = u32::from_be_bytes(*b"ital");
const SLNT: u32 = u32::from_be_bytes(*b"slnt");

/// The instance whose slant agrees with `style`, then whose other axes sit at their defaults, then
/// whose weight is nearest, the lighter on a tie; with whether it is italic. `None` when that one
/// sits at every axis's default.
fn nearest_instance(
    axes: &[Axis],
    instances: &[Vec<f64>],
    weight: Weight,
    style: fontdb::Style,
) -> Option<(usize, bool)> {
    let at = |coords: &[f64], tag: u32| {
        let i = axes.iter().position(|a| a.tag == tag)?;
        coords.get(i).copied()
    };
    let italic = |coords: &[f64]| {
        at(coords, ITAL).is_some_and(|v| v >= 0.5) || at(coords, SLNT).is_some_and(|v| v != 0.0)
    };
    let off_default = |coords: &[f64]| {
        axes.iter()
            .zip(coords)
            .filter(|(a, v)| ![WGHT, ITAL, SLNT].contains(&a.tag) && **v != a.default)
            .count()
    };
    let want_italic = style != fontdb::Style::Normal;
    let (n, coords) = instances.iter().enumerate().min_by(|(_, a), (_, b)| {
        let key = |c: &[f64]| {
            let w = at(c, WGHT).unwrap_or(f64::from(Weight::NORMAL.0));
            let slant = italic(c) != want_italic;
            (slant, off_default(c), (w - f64::from(weight.0)).abs(), w)
        };
        let (ka, kb) = (key(a), key(b));
        (ka.0, ka.1).cmp(&(kb.0, kb.1)).then(ka.2.total_cmp(&kb.2)).then(ka.3.total_cmp(&kb.3))
    })?;
    let default = axes.iter().zip(coords).all(|(a, v)| *v == a.default);
    (!default).then(|| (n, italic(coords)))
}

/// Opened from its [`font_bytes`]; logged when it does not open.
pub(super) fn open_face(lib: &Library, path: &Path, index: u32) -> Result<Face, Unread> {
    let bytes = font_bytes(path)?;
    match lib.new_memory_face2(bytes.clone(), index as isize) {
        Ok(mut ft) => {
            // FreeType picks no map for an old symbol font, whose signs are at U+F020 to U+F0FF.
            if ft.raw().charmap.is_null() {
                // SAFETY: `ft` is open; without a symbol map it stays as it is.
                unsafe { FT_Select_Charmap(ft.raw_mut(), FT_ENCODING_MS_SYMBOL) };
            }
            Ok(Face { ft, bytes })
        }
        Err(e) => {
            log::warn!("FreeType could not open {}: {e}", path.display());
            Err(Unread::Failed)
        }
    }
}

/// Mapped for a file a package manager owns ([`mapped`]), else read whole on the fonts worker, so
/// glyph reads never wait on home and a file rewritten in place cannot fault.
pub(crate) fn font_bytes(path: &Path) -> Result<FontBytes, Unread> {
    match mapped(path) {
        true => crate::fontcache::map_font(path),
        false => crate::fontcache::read_font(path),
    }
}

/// Whether the font file at `path` is mapped: a package manager owns it, or it is in the
/// `REPRISE_TEST_FONTS` set, which pins draw with and which must not miss a wait under load.
fn mapped(path: &Path) -> bool {
    test_fonts_dir().is_some_and(|dir| in_dir(path, &dir)) || package_owned(path)
}

/// (regular, bold); the regular face again when there is no bold one.
pub(super) fn load_faces(
    lib: &Library,
    db: &Database,
    families: &[String],
    generic: bool,
    style: fontdb::Style,
) -> (Option<LoadedFace>, Option<LoadedFace>) {
    let regular = load_face(lib, db, families, generic, Weight::NORMAL, style);
    let mut bold = load_face(lib, db, families, generic, Weight::BOLD, style)
        .or_else(|| load_face(lib, db, families, generic, Weight::NORMAL, style));
    if let (Some(regular), Some(bold)) = (&regular, &mut bold) {
        bold.thin = thin_by(&regular.face, &bold.face);
    }
    (regular, bold)
}

/// [`LoadedFace::thin`] of `bold`, by the stem of its `l`. Wine's Tahoma Bold is such a face.
fn thin_by(regular: &Face, bold: &Face) -> Option<f32> {
    let l = |face: &Face| {
        face.load_char('l' as usize, LoadFlag::NO_SCALE).ok()?;
        let m = face.glyph().metrics();
        Some((m.width, m.horiAdvance))
    };
    let ((stem, room), (bold_stem, bold_room)) = (l(regular)?, l(bold)?);
    let thin = bold_stem <= stem && bold_room > room;
    thin.then(|| (bold_room - room) as f32 / f32::from(bold.em_size()))
}

/// Stems fit across as well as down in antialiased text. `lib` is per renderer.
pub(super) fn full_hinting(lib: &Library) {
    let version: u32 = 35;
    // SAFETY: `lib.raw()` is a live library for the call; the module and
    // property names are NUL-terminated literals, and "interpreter-version"
    // takes a pointer to an FT_UInt that FreeType only reads.
    let err = unsafe {
        freetype::ffi::FT_Property_Set(
            lib.raw(),
            c"truetype".as_ptr(),
            c"interpreter-version".as_ptr(),
            (&raw const version).cast(),
        )
    };
    if err != 0 {
        log::warn!("FreeType refused full hinting (error {err}); titles stay lightly hinted");
    }
}

/// Shared by every renderer and cached on disk ([`crate::fontcache`]); read again when it lacks the
/// preferred family and a font directory changed since.
pub(crate) fn system_fonts(families: &[String]) -> Arc<Database> {
    if WITHOUT_TAHOMA.get() {
        return without_tahoma(families);
    }
    installed_fonts(families)
}

/// Whatever [`hide_tahoma`] hid from this thread.
fn installed_fonts(families: &[String]) -> Arc<Database> {
    static FONTS: Mutex<Option<(Arc<Database>, Stamp)>> = Mutex::new(None);
    let mut fonts = lock(&FONTS);
    let (mut db, stamp) = match fonts.as_ref() {
        None => crate::fontcache::system_database(),
        Some((db, stamp)) => match stamp.renewed(needs_scan(db, families)) {
            Some(fresh) => fresh,
            None => return db.clone(),
        },
    };
    if let Some(dir) = test_fonts_dir() {
        load_test_fonts(&mut db, &dir);
    }
    fonts.insert((Arc::new(db), stamp)).0.clone()
}

thread_local! {
    static WITHOUT_TAHOMA: Cell<bool> = const { Cell::new(false) };
    static FILTERED: RefCell<Option<Arc<Database>>> = const { RefCell::new(None) };
}

/// This thread loads fonts from here on as on a machine with no Tahoma and only DejaVu's regular
/// widths: the default family falls back to DejaVu Sans Book, its widest face. For
/// [`crate::pins::without_tahoma`].
pub(crate) fn hide_tahoma() {
    WITHOUT_TAHOMA.set(true);
}

fn without_tahoma(families: &[String]) -> Arc<Database> {
    if let Some(db) = FILTERED.with_borrow(Clone::clone) {
        return db;
    }
    let mut db = (*installed_fonts(families)).clone();
    let hidden: Vec<fontdb::ID> = db
        .faces()
        .filter(|f| {
            f.families.iter().any(|(name, _)| name == "Tahoma")
                || f.stretch != fontdb::Stretch::Normal
        })
        .map(|f| f.id)
        .collect();
    for id in hidden {
        db.remove_face(id);
    }
    let db = Arc::new(db);
    FILTERED.set(Some(db.clone()));
    db
}

/// Installed families, sorted, each once; a name that starts with a dot is the system's own and
/// left out.
pub fn families() -> Vec<String> {
    listed(|_| true)
}

pub fn monospace_families() -> Vec<String> {
    listed(|f| f.monospaced)
}

/// The family other than `but` with the most of `chars` (ties go to the first by name), and how
/// many it has. Opens every font, so it runs on a thread.
pub fn family_with_most(chars: &[char], but: &str) -> Option<(String, usize)> {
    let lib = Library::init().ok()?;
    let db = system_fonts(&[]);
    let mut best: Option<(&str, usize)> = None;
    for f in db.faces().filter(|f| f.style == fontdb::Style::Normal) {
        let (Some((name, _)), fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _)) =
            (f.families.first(), &f.source)
        else {
            continue;
        };
        if name.starts_with('.') || f.families.iter().any(|(n, _)| n == but) {
            continue;
        }
        let Ok(face) = open_face(&lib, path, f.index) else {
            continue;
        };
        let has = |c: &&char| face.get_char_index(**c as usize).is_some();
        let n = chars.iter().filter(has).count();
        if n > 0 && best.is_none_or(|(b, most)| n > most || (n == most && name.as_str() < b)) {
            best = Some((name, n));
        }
    }
    best.map(|(name, n)| (name.to_string(), n))
}

fn listed(keep: impl Fn(&fontdb::FaceInfo) -> bool) -> Vec<String> {
    let mut out: Vec<String> = system_fonts(&[])
        .faces()
        .filter(|f| keep(f))
        .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
        .filter(|n| !n.starts_with('.'))
        .collect();
    out.sort_by_cached_key(|n| crate::names::natural_key(n));
    out.dedup();
    out
}

/// Filled by `scripts/test-fonts.sh`; its faces replace the system's of the same family, so pixel
/// tests render alike on every machine.
pub(super) fn test_fonts_dir() -> Option<PathBuf> {
    std::env::var_os("REPRISE_TEST_FONTS").filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn load_test_fonts(db: &mut Database, dir: &std::path::Path) {
    let mut test = Database::new();
    test.load_fonts_dir(dir);
    let families: Vec<String> =
        test.faces().flat_map(|f| f.families.iter().map(|(name, _)| name.clone())).collect();
    let shadowed: Vec<fontdb::ID> = db
        .faces()
        .filter(|f| f.families.iter().any(|(name, _)| families.contains(name)))
        .map(|f| f.id)
        .collect();
    for id in shadowed {
        db.remove_face(id);
    }
    db.load_fonts_dir(dir);
}

pub(super) fn needs_scan(db: &Database, families: &[String]) -> bool {
    families
        .first()
        .is_some_and(|want| !db.faces().any(|f| f.families.iter().any(|(name, _)| name == want)))
}

/// The `REPRISE_TEST_FONTS` directory when the default UI face is its Tahoma, as the pixel pins
/// need; else `Err` with the directory set, if any. Cached.
pub(crate) fn test_fonts() -> Result<PathBuf, Option<PathBuf>> {
    static FOUND: OnceLock<Result<PathBuf, Option<PathBuf>>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let dir = test_fonts_dir().ok_or(None)?;
            let families = FontConfig::default().family;
            let db = installed_fonts(&families);
            let tahoma = families.first().is_some_and(|f| f == "Tahoma")
                && find_face(&db, &families, false, Weight::NORMAL, fontdb::Style::Normal)
                    .is_some_and(|(_, path, _, family, _)| {
                        family == "Tahoma" && in_dir(&path, &dir)
                    });
            if tahoma { Ok(dir) } else { Err(Some(dir)) }
        })
        .clone()
}

#[cfg(test)]
/// Its second dialog font is an 11 px strike that holds only E and N.
pub(crate) fn with_strike() -> TextRenderer {
    let path = crate::crate_dir!().join("tests/fixtures/fonts/strike-11.bdf");
    let shell_dlg = Some(path.to_string_lossy().into_owned());
    TextRenderer::load(&FontConfig { shell_dlg, ..FontConfig::default() })
}

/// `dir` as given or resolved, as fontdb resolves only symlinked files. `path` is never resolved,
/// so a font under a home that stopped answering does not hold the caller.
fn in_dir(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir) || dir.canonicalize().is_ok_and(|dir| path.starts_with(dir))
}

/// Names `family` and what asked for it when `path` is outside the test set: `REPRISE_TEST_FONTS`
/// and DejaVu, CI's one system font.
pub(crate) fn stray_note(
    path: &Path,
    family: &str,
    requested: impl FnOnce() -> String,
) -> Option<Box<str>> {
    let dir = test_fonts_dir()?;
    if family.starts_with("DejaVu") || in_dir(path, &dir) {
        return None;
    }
    Some(format!("{family} ({}) for {}", path.display(), requested()).into())
}

/// `spec` is a family (exact match) or an absolute font file path; `None` with a warning if not
/// found.
pub(super) fn load_shell_dlg(spec: &str, cfg: &FontConfig) -> Option<TextRenderer> {
    let lib = Library::init().ok()?;
    if cfg.full_hinting {
        full_hinting(&lib);
    }
    let (regular, bold) = if spec.starts_with('/') {
        match open_face(&lib, Path::new(spec), 0) {
            Ok(face) => {
                log::info!("second dialog font: {spec}");
                select_any_charmap(&face);
                let loaded = |face: Face| LoadedFace {
                    family: face.family_name().unwrap_or_default(),
                    file: (spec.into(), 0),
                    italic: false,
                    thin: None,
                    stray: None,
                    face,
                };
                (Some(loaded(face.clone())), Some(loaded(face)))
            }
            Err(_) => {
                log::warn!("second dialog font {spec} does not open; dialogs keep the UI font");
                return None;
            }
        }
    } else {
        let families = [spec.to_string()];
        let db = system_fonts(&families);
        load_faces(&lib, &db, &families, false, fontdb::Style::Normal)
    };
    if regular.is_none() {
        log::warn!("second dialog font {spec:?} not found; dialogs keep the UI font");
        return None;
    }
    Some(TextRenderer::with_faces(regular, bold, cfg.antialias))
}

/// For a face FreeType picked no charmap for, as a `.fon` bitmap font indexed by code page; ASCII
/// agrees, anything else may fall to notdef.
fn select_any_charmap(face: &Face) {
    if face.raw().charmap.is_null()
        && face.num_charmaps() > 0
        && let Err(e) = face.set_charmap(&face.get_charmap(0))
    {
        log::warn!("second dialog font: no character map selected ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In the test session's own font folder, under home.
    fn tahoma_under_home(name: &str) -> PathBuf {
        let fonts = reprisexdg::data_home().expect("a data home").join("fonts");
        std::fs::create_dir_all(&fonts).expect("mkdir");
        let path = fonts.join(name);
        std::fs::copy(crate::pins::fonts().join("tahoma.ttf"), &path).expect("copy");
        assert!(reprisexdg::under_home(&path));
        path
    }

    #[test]
    fn the_monospace_families_are_the_installed_fixed_pitch_ones() {
        crate::pins::fonts();
        let all = families();
        let mono = monospace_families();
        assert!(mono.iter().all(|f| all.contains(f)), "{mono:?}");
        for proportional in ["Tahoma", "Noto Sans", "DejaVu Sans"] {
            assert!(!mono.iter().any(|f| f == proportional), "{proportional}");
        }
        if all.iter().any(|f| f == "DejaVu Sans Mono") {
            assert!(mono.iter().any(|f| f == "DejaVu Sans Mono"), "{mono:?}");
        }
    }

    #[test]
    fn a_face_under_home_is_opened_from_its_bytes() {
        let path = tahoma_under_home("tahoma-bytes.ttf");
        let t = super::super::TextRenderer::from_file(&path, 0).expect("the face opens");
        assert!(crate::fontcache::held(&path));
        assert!(t.measure("Ag", false, 11) > 0);
    }

    #[test]
    fn a_font_with_only_a_symbol_map_has_its_bullet() {
        const GLYPH: u16 = 2;
        let mut font = std::fs::read(cantarell()).expect("the fixture");
        // One map, platform 3 encoding 0, of format 6: the glyph of U+F0B7 alone.
        let map: [u16; 12] = [0, 1, 3, 0, 0, 12, 6, 12, 0, 0xF0B7, 1, GLYPH];
        let entry = font.windows(4).position(|w| w == b"cmap").expect("a table entry");
        let at = font.len() as u32;
        font[entry + 8..entry + 12].copy_from_slice(&at.to_be_bytes());
        font[entry + 12..entry + 16].copy_from_slice(&24u32.to_be_bytes());
        font.extend(map.iter().flat_map(|v| v.to_be_bytes()));
        let path = std::env::temp_dir().join(format!("reprise-symbol-{}.otf", std::process::id()));
        std::fs::write(&path, font).expect("write");
        let face = open_face(&Library::init().expect("FreeType"), &path, 0);
        std::fs::remove_file(&path).ok();
        let bullet = face.expect("the font opens").get_char_index(0xF0B7);
        assert_eq!(bullet, Some(GLYPH.into()));
    }

    #[test]
    fn a_font_file_replaced_under_a_live_face_shapes_with_the_bytes_the_face_draws() {
        let fonts = crate::pins::fonts();
        let dir = std::env::temp_dir().join(format!("reprise-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("font.ttf");
        std::fs::copy(fonts.join("tahoma.ttf"), &path).expect("copy");
        let lib = Library::init().expect("FreeType");
        let face = open_face(&lib, &path, 0).expect("Tahoma opens");
        let next = dir.join("next.ttf");
        std::fs::copy(fonts.join("NotoSans-Regular.ttf"), &next).expect("copy");
        std::fs::rename(&next, &path).expect("the upgrade's rename");
        let tahoma = std::fs::read(fonts.join("tahoma.ttf")).expect("Tahoma");
        assert!(*face.bytes == *tahoma, "runs shape with the Tahoma the face draws");
        let noto = std::fs::read(fonts.join("NotoSans-Regular.ttf")).expect("Noto Sans");
        assert!(
            *font_bytes(&path).expect("read") == *noto,
            "a new open takes the new file while a face holds the old one"
        );
        std::fs::remove_dir_all(&dir).expect("rm");
    }

    #[test]
    fn only_a_file_under_a_package_folder_is_mapped() {
        let dir = std::env::temp_dir().join(format!("reprise-mapped-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let file = dir.join("font.ttf");
        std::fs::write(&file, b"font").expect("write");
        assert!(!mapped(&file), "a file that may be rewritten in place is read");
        let mut roots = crate::fontcache::PACKAGE_ROOTS.iter().map(Path::new);
        if let Some(root) = roots.find(|r| r.is_dir()) {
            assert!(mapped(root));
            let link = dir.join("link.ttf");
            std::os::unix::fs::symlink(root, &link).expect("symlink");
            assert!(mapped(&link), "a link into {} is mapped", root.display());
        }
        std::fs::remove_dir_all(&dir).expect("rm");
    }

    #[test]
    fn a_family_whose_face_under_home_does_not_read_gives_way_to_the_next() {
        let path = tahoma_under_home("tahoma-gone.ttf");
        let mut db = Database::new();
        db.load_font_file(&path).expect("the copy loads");
        db.load_font_file(crate::pins::fonts().join("NotoSans-Regular.ttf"))
            .expect("Noto Sans loads");
        std::fs::remove_file(&path).expect("unlink");
        let lib = Library::init().expect("FreeType");
        let families = ["Tahoma".to_string(), "Noto Sans".to_string()];
        let face = load_face(&lib, &db, &families, false, Weight::NORMAL, fontdb::Style::Normal);
        assert_eq!(face.expect("the next family").family, "Noto Sans");
    }

    /// Cut to the outlines of "Café ő"; named instances Thin, Light, Regular (the default), Bold
    /// and Extra Bold.
    fn cantarell() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fonts/Cantarell-VF-test.otf")
    }

    #[test]
    fn a_variable_family_opens_the_named_instance_nearest_the_weight_asked() {
        let mut db = Database::new();
        db.load_font_file(cantarell()).expect("Cantarell loads");
        let lib = Library::init().expect("FreeType");
        let families = ["Cantarell".to_string()];
        let index = |weight| {
            let face = load_face(&lib, &db, &families, false, weight, fontdb::Style::Normal);
            face.expect("Cantarell opens").file.1
        };
        assert_eq!(index(Weight::BOLD), 4 << 16, "Bold");
        assert_eq!(index(Weight::BLACK), 5 << 16, "Extra Bold");
        assert_eq!(index(Weight::LIGHT), 2 << 16, "Light");
        assert_eq!(index(Weight::NORMAL), 0, "Regular is the default instance");
        let (regular, bold) = load_faces(&lib, &db, &families, false, fontdb::Style::Normal);
        let t = super::super::TextRenderer::with_faces(regular, bold, true);
        assert!(
            t.measure("Café", true, 20) > t.measure("Café", false, 20),
            "bold is set wider than regular"
        );
    }

    #[test]
    fn a_condensed_instance_gives_way_to_the_normal_width_at_the_same_weight() {
        let axes = [
            Axis { tag: u32::from_be_bytes(*b"wdth"), default: 100.0 },
            Axis { tag: WGHT, default: 400.0 },
        ];
        let instances =
            [vec![62.5, 400.0], vec![62.5, 700.0], vec![100.0, 400.0], vec![100.0, 700.0]];
        let pick = |w| nearest_instance(&axes, &instances, w, fontdb::Style::Normal);
        assert_eq!(pick(Weight::BOLD), Some((3, false)), "Bold, not Condensed Bold");
        assert_eq!(pick(Weight::NORMAL), None, "Regular, the default");
        assert_eq!(pick(Weight::BLACK), Some((3, false)), "the heaviest normal width");
    }

    #[test]
    fn an_italic_instance_is_picked_only_for_italic_text() {
        let axes = [Axis { tag: WGHT, default: 400.0 }, Axis { tag: ITAL, default: 0.0 }];
        let instances = [vec![400.0, 0.0], vec![700.0, 0.0], vec![400.0, 1.0], vec![700.0, 1.0]];
        let pick = |w, s| nearest_instance(&axes, &instances, w, s);
        assert_eq!(pick(Weight::NORMAL, fontdb::Style::Normal), None, "the default");
        assert_eq!(pick(Weight::BOLD, fontdb::Style::Normal), Some((1, false)));
        assert_eq!(pick(Weight::NORMAL, fontdb::Style::Italic), Some((2, true)));
        assert_eq!(pick(Weight::BOLD, fontdb::Style::Oblique), Some((3, true)));
        assert_eq!(pick(Weight(550), fontdb::Style::Normal), None, "a tie goes to the lighter");
    }
}
