use super::{LoadedFace, TextRenderer};
use crate::fontcache::{Stamp, Unread};
use crate::mutex::lock;
use crate::theme::FontConfig;
use fontdb::{Database, Family, Query, Weight};
use freetype::{Face, Library};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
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
    Some((id, path, index, family, info.style))
}

/// The face of `families` closest to `weight` and `style`; a face that does not open is passed
/// over for the next closest.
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
        let (id, path, index, family, matched_style) = find_face(
            left.as_ref().unwrap_or(db),
            families,
            generic,
            weight,
            style,
        )?;
        let Ok(face) = open_face(lib, &path, index) else {
            left.get_or_insert_with(|| db.clone()).remove_face(id);
            continue;
        };
        log::info!(
            "font {families:?} weight {weight:?} style {style:?}: {family} ({})",
            path.display()
        );
        return Some(LoadedFace {
            face,
            stray: stray_note(&path, &family, || format!("{families:?}")),
            file: (path, index),
            family,
            italic: matched_style != fontdb::Style::Normal,
        });
    }
}

/// Face `index` of the font file at `path`, logged when it does not open. A file under home is
/// read whole on the fonts worker and opened from its bytes, so glyph reads never wait on home.
pub(super) fn open_face(lib: &Library, path: &Path, index: u32) -> Result<Face, Unread> {
    let opened = match read_whole(path) {
        false => lib.new_face(path, index as isize),
        true => lib.new_memory_face(home_font(path)?, index as isize),
    };
    opened.map_err(|e| {
        log::warn!("FreeType could not open {}: {e}", path.display());
        Unread::Failed
    })
}

/// Whether the font file at `path` is read whole off the loop: one under home, but for the
/// `REPRISE_TEST_FONTS` set, which pins draw with and which must not miss a wait under load.
pub(crate) fn read_whole(path: &Path) -> bool {
    reprisexdg::under_home(path) && !test_fonts_dir().is_some_and(|dir| in_dir(path, &dir))
}

thread_local! {
    /// The bytes of each font file under home a face on this thread holds, so its faces share one
    /// copy.
    static HOME_FONTS: RefCell<HashMap<PathBuf, Weak<Vec<u8>>>> = RefCell::default();
}

fn home_font(path: &Path) -> Result<Rc<Vec<u8>>, Unread> {
    let held = HOME_FONTS.with_borrow(|fonts| fonts.get(path).and_then(Weak::upgrade));
    if let Some(held) = held {
        return Ok(held);
    }
    let bytes = Rc::new(crate::fontcache::read_home_font(path)?);
    HOME_FONTS.with_borrow_mut(|fonts| {
        fonts.retain(|_, held| held.strong_count() > 0);
        fonts.insert(path.to_path_buf(), Rc::downgrade(&bytes));
    });
    Ok(bytes)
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
                    .is_some_and(|(_, path, _, family, _)| {
                        family == "Tahoma" && in_dir(&path, &dir)
                    });
            if tahoma { Ok(dir) } else { Err(Some(dir)) }
        })
        .clone()
}

/// Whether `path` lies in `dir` as given or resolved. `path` is never resolved, so a font under a
/// home that stopped answering does not hold the caller; fontdb resolves only symlinked files.
fn in_dir(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir) || dir.canonicalize().is_ok_and(|dir| path.starts_with(dir))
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
        match open_face(&lib, Path::new(spec), 0) {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of the test set's Tahoma in the test session's own font folder, under home.
    fn tahoma_under_home(name: &str) -> PathBuf {
        let fonts = reprisexdg::data_home().expect("a data home").join("fonts");
        std::fs::create_dir_all(&fonts).expect("mkdir");
        let path = fonts.join(name);
        std::fs::copy(crate::pins::fonts().join("tahoma.ttf"), &path).expect("copy");
        assert!(reprisexdg::under_home(&path));
        path
    }

    #[test]
    fn a_face_under_home_is_opened_from_its_bytes() {
        let path = tahoma_under_home("tahoma-bytes.ttf");
        let t = super::super::TextRenderer::from_file(&path, 0).expect("the face opens");
        let held = HOME_FONTS.with_borrow(|f| f.get(&path).is_some_and(|b| b.strong_count() > 0));
        assert!(held, "the face holds the file's bytes");
        assert!(t.measure("Ag", false, 11) > 0);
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
        let face = load_face(
            &lib,
            &db,
            &families,
            false,
            Weight::NORMAL,
            fontdb::Style::Normal,
        );
        assert_eq!(face.expect("the next family").family, "Noto Sans");
    }
}
