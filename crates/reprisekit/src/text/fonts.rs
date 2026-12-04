use super::{LoadedFace, TextRenderer};
use crate::fontcache::Stamp;
use crate::mutex::lock;
use crate::theme::FontConfig;
use fontdb::{Database, Family, Query, Weight};
use freetype::{Face, Library};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

fn find_face(
    db: &Database,
    families: &[String],
    generic: bool,
    weight: Weight,
    style: fontdb::Style,
) -> Option<(PathBuf, u32, String, fontdb::Style)> {
    let mut fams: Vec<Family> = families.iter().map(|f| Family::Name(f.as_str())).collect();
    if generic {
        fams.push(Family::SansSerif);
    }
    let id = db.query(&Query {
        families: &fams,
        weight,
        style,
        ..Query::default()
    })?;
    let (source, index) = db.face_source(id)?;
    let path = match source {
        fontdb::Source::File(path) => path,
        fontdb::Source::SharedFile(path, _) => path,
        fontdb::Source::Binary(_) => return None,
    };
    let info = db.face(id)?;
    let family = info
        .families
        .first()
        .map(|(name, _)| name.clone())
        .unwrap_or_default();
    Some((path, index, family, info.style))
}

fn load_face(
    lib: &Library,
    db: &Database,
    families: &[String],
    generic: bool,
    weight: Weight,
    style: fontdb::Style,
) -> Option<LoadedFace> {
    let (path, index, family, matched_style) = find_face(db, families, generic, weight, style)?;
    match lib.new_face(&path, index as isize) {
        Ok(face) => {
            log::info!(
                "font {families:?} weight {weight:?} style {style:?}: {family} ({})",
                path.display()
            );
            Some(LoadedFace {
                face,
                stray: stray_note(&path, &family, || format!("{families:?}")),
                file: (path, index),
                family,
                italic: matched_style != fontdb::Style::Normal,
            })
        }
        Err(e) => {
            log::warn!("FreeType could not open {}: {e}", path.display());
            None
        }
    }
}

/// The (regular, bold) faces of `families`; the regular face again as bold when there is none.
pub(super) fn load_faces(
    lib: &Library,
    db: &Database,
    families: &[String],
    generic: bool,
    style: fontdb::Style,
) -> (Option<LoadedFace>, Option<LoadedFace>) {
    let regular = load_face(lib, db, families, generic, Weight::NORMAL, style);
    let bold = load_face(lib, db, families, generic, Weight::BOLD, style)
        .or_else(|| load_face(lib, db, families, generic, Weight::NORMAL, style));
    (regular, bold)
}

/// Switch `lib`'s TrueType hinter to full mode (stems fit across as well as down in antialiased
/// text); per-renderer library.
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

/// The system font database, shared by every renderer and cached on disk ([`crate::fontcache`]);
/// read again when it lacks the preferred family and a font directory changed since.
pub(crate) fn system_fonts(families: &[String]) -> Arc<Database> {
    if WITHOUT_TAHOMA.get() {
        return without_tahoma(families);
    }
    installed_fonts(families)
}

/// [`system_fonts`] with every face, whatever [`hide_tahoma`] hid from this thread.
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

/// Loads this thread's fonts from here on as on a machine with no Tahoma and only DejaVu's
/// regular widths (Debian's and Ubuntu's fonts-dejavu-core): the default family's text falls
/// back to DejaVu Sans Book, its widest face. For [`crate::pins::without_tahoma`].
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

/// The family names of the fonts installed, sorted, each once; a family whose name starts with a
/// dot is the system's own and left out.
pub fn families() -> Vec<String> {
    let mut out: Vec<String> = system_fonts(&[])
        .faces()
        .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
        .filter(|n| !n.starts_with('.'))
        .collect();
    out.sort_by_cached_key(|n| (n.to_lowercase(), n.clone()));
    out.dedup();
    out
}

/// The directory `REPRISE_TEST_FONTS` names (filled by `scripts/test-fonts.sh`), whose faces
/// replace the system's faces of the same family so pixel tests render alike on every machine.
pub(super) fn test_fonts_dir() -> Option<PathBuf> {
    std::env::var_os("REPRISE_TEST_FONTS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn load_test_fonts(db: &mut Database, dir: &std::path::Path) {
    let mut test = Database::new();
    test.load_fonts_dir(dir);
    let families: Vec<String> = test
        .faces()
        .flat_map(|f| f.families.iter().map(|(name, _)| name.clone()))
        .collect();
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
    families.first().is_some_and(|want| {
        !db.faces()
            .any(|f| f.families.iter().any(|(name, _)| name == want))
    })
}

/// The `REPRISE_TEST_FONTS` directory when the default UI face is its Tahoma, which the pixel
/// pins are drawn with ([`crate::pins::fonts`]); else `Err` with the directory set, if any. Cached.
pub(crate) fn test_fonts() -> Result<PathBuf, Option<PathBuf>> {
    static FOUND: OnceLock<Result<PathBuf, Option<PathBuf>>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let dir = test_fonts_dir().ok_or(None)?;
            let families = FontConfig::default().family;
            let db = installed_fonts(&families);
            let tahoma = families.first().is_some_and(|f| f == "Tahoma")
                && find_face(&db, &families, false, Weight::NORMAL, fontdb::Style::Normal)
                    .is_some_and(|(path, _, family, _)| family == "Tahoma" && in_dir(&path, &dir));
            if tahoma { Ok(dir) } else { Err(Some(dir)) }
        })
        .clone()
}

fn in_dir(path: &Path, dir: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    path.starts_with(dir) || canon(path).starts_with(canon(dir))
}

/// Under `REPRISE_TEST_FONTS`, a note naming `family` at `path` and what asked for it when the
/// face is outside the test set: that directory and DejaVu, CI's one system font.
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

/// The second dialog font `spec` names, a family (exact match) or an absolute font file path;
/// `None` with a warning if not found.
pub(super) fn load_shell_dlg(spec: &str, cfg: &FontConfig) -> Option<TextRenderer> {
    let lib = Library::init().ok()?;
    if cfg.full_hinting {
        full_hinting(&lib);
    }
    let (regular, bold) = if spec.starts_with('/') {
        match lib.new_face(spec, 0) {
            Ok(face) => {
                log::info!("second dialog font: {spec}");
                select_any_charmap(&face);
                let loaded = |face: Face| LoadedFace {
                    family: face.family_name().unwrap_or_default(),
                    file: (spec.into(), 0),
                    italic: false,
                    stray: None,
                    face,
                };
                (Some(loaded(face.clone())), Some(loaded(face)))
            }
            Err(e) => {
                log::warn!("second dialog font {spec}: {e}; dialogs keep the UI font");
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

/// Select `face`'s first charmap when FreeType picked none, as for a `.fon` bitmap font indexed by
/// code page; ASCII agrees, anything else may fall to notdef.
fn select_any_charmap(face: &Face) {
    if face.raw().charmap.is_null()
        && face.num_charmaps() > 0
        && let Err(e) = face.set_charmap(&face.get_charmap(0))
    {
        log::warn!("second dialog font: no character map selected ({e})");
    }
}
