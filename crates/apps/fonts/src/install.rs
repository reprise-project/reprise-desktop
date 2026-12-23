//! Where a face stands with the installed fonts; Install, a copy into the user's fonts folder
//! (`$XDG_DATA_HOME/fonts`, which fontconfig reads); and Remove, which moves the user's own files
//! of a face to the Recycle Bin. Both run `fc-cache` over the folder they changed.

use reprisekit::controls::fontview::Install;
use reprisekit::text::fontfile::{self, FaceNames};
use std::path::{Path, PathBuf};

/// `$XDG_DATA_HOME/fonts`, else `~/.local/share/fonts`.
pub fn user_dir() -> Option<PathBuf> {
    Some(reprisexdg::data_home()?.join("fonts"))
}

/// One of the person's font folders.
pub struct Folder {
    /// Where it lies, no link left in the path.
    real: PathBuf,
    /// Whether it is a link itself, or lies in a linked folder of the home folder: its files are
    /// another folder's.
    linked: bool,
}

impl Folder {
    /// `dir`, which `home` may hold; None when it is not there. A link to the home folder as a
    /// whole does not count.
    fn at(dir: &Path, home: Option<&Path>) -> Option<Folder> {
        let real = std::fs::canonicalize(dir).ok()?;
        let unlinked = home
            .and_then(|h| {
                Some(
                    std::fs::canonicalize(h)
                        .ok()?
                        .join(dir.strip_prefix(h).ok()?),
                )
            })
            .unwrap_or_else(|| dir.to_path_buf());
        let linked = real != unlinked;
        Some(Folder { real, linked })
    }
}

/// The person's font folders that are there: [`user_dir`] and the old `~/.fonts`.
pub fn user_folders() -> Vec<Folder> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let legacy = home.as_ref().map(|h| h.join(".fonts"));
    (user_dir().into_iter().chain(legacy))
        .filter_map(|d| Folder::at(&d, home.as_deref()))
        .collect()
}

/// The files `face` is installed as, by its PostScript name (its family and style), a link by the
/// file it leads to, with `added`, one this window installed, which the fonts loaded at its start
/// miss. One removed since is left out.
pub fn files(face: &FaceNames, added: Option<&PathBuf>) -> Vec<PathBuf> {
    let mut files = fontfile::installed(&face.postscript);
    files.extend(added.cloned());
    files.retain(|p| p.symlink_metadata().is_ok());
    files.sort();
    files.dedup();
    files
}

/// What Remove takes for `files`: each one that lies in one of `folders` itself, and the link
/// there to one that lies elsewhere. A file reached through a linked folder is another folder's
/// and is left out.
pub fn mine(files: &[PathBuf], folders: &[Folder]) -> Vec<PathBuf> {
    let own = |f: &PathBuf| {
        let at = std::fs::canonicalize(f.parent()?)
            .ok()?
            .join(f.file_name()?);
        let target = std::fs::canonicalize(f).ok();
        let mut own = folders.iter().filter(|d| !d.linked).map(|d| &d.real);
        match own.clone().any(|d| at.starts_with(d)) {
            true => Some(at),
            false => own.find_map(|d| link(d, &|t| target.as_deref() == Some(t))),
        }
    };
    let mut mine: Vec<PathBuf> = files.iter().filter_map(own).collect();
    mine.sort();
    mine.dedup();
    mine
}

/// The first link in `dir` or a real folder under it whose target `leads` says yes to.
fn link(dir: &Path, leads: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let kind = e.file_type().ok()?;
        if kind.is_dir() {
            return link(&e.path(), leads);
        }
        let target = (kind.is_symlink()).then(|| std::fs::canonicalize(e.path()).ok())??;
        leads(&target).then(|| e.path())
    })
}

/// Whether `file` is in one of `folders` through a linked folder.
fn through_a_link(file: &Path, folders: &[Folder]) -> bool {
    let file = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let over = |target: &Path| target.is_dir() && file.starts_with(target);
    (folders.iter())
        .any(|d| (d.linked && file.starts_with(&d.real)) || link(&d.real, &over).is_some())
}

/// [`Install::User`] when Remove has one of `files` to take ([`mine`]), [`Install::Linked`] when
/// one is in the person's folders through a linked folder, [`Install::System`] when all are
/// elsewhere, else [`Install::No`].
pub fn placed(files: &[PathBuf], folders: &[Folder]) -> Install {
    if files.is_empty() {
        Install::No
    } else if !mine(files, folders).is_empty() {
        Install::User
    } else if files.iter().any(|f| through_a_link(f, folders)) {
        Install::Linked
    } else {
        Install::System
    }
}

/// The names of the faces in `files` other than `face`, each once.
pub fn others(files: &[PathBuf], face: &FaceNames) -> Vec<String> {
    let mut titles: Vec<String> = (files.iter())
        .flat_map(|f| fontfile::faces(f).unwrap_or_default())
        .filter(|f| f.postscript != face.postscript)
        .map(|f| f.title())
        .collect();
    titles.sort();
    titles.dedup();
    titles
}

/// The path `file` is copied to in `dir` and its bytes: its own name, or "name (2).ext" and on
/// while a different file holds the name. A file with the same bytes is reused.
pub fn target(file: &Path, dir: &Path) -> std::io::Result<(PathBuf, Vec<u8>)> {
    let name = file
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| "font".into());
    let stem = name
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = name
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let bytes = std::fs::read(file)?;
    for n in 1.. {
        let at = match n {
            1 => dir.join(&name),
            n => dir.join(format!("{stem} ({n}){ext}")),
        };
        match std::fs::read(&at) {
            Ok(there) if there == bytes => return Ok((at, bytes)),
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((at, bytes)),
            Err(_) => continue,
        }
    }
    unreachable!()
}

/// Copy `file` into `dir` (made if missing), then have fontconfig cache `dir`.
pub fn install(file: &Path, dir: &Path) -> Result<PathBuf, String> {
    let at = copy_in(file, dir).map_err(|e| e.to_string())?;
    fc_cache(dir);
    Ok(at)
}

/// Moves `files` to the Recycle Bin, then has fontconfig cache their folders. The error is the
/// first that stayed; the rest still go.
pub fn remove(files: &[PathBuf]) -> Result<(), String> {
    let mut first = None;
    let mut trashing = reprisefs::trash::Trashing::begin();
    for f in files {
        match trashing.trash(f, None) {
            Ok(_) => log::info!("moved {} to the Recycle Bin", f.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !f.exists() => {}
            Err(e) => drop(first.get_or_insert(e.to_string())),
        }
    }
    drop(trashing);
    let mut dirs: Vec<&Path> = files.iter().filter_map(|f| f.parent()).collect();
    dirs.sort();
    dirs.dedup();
    dirs.into_iter().for_each(fc_cache);
    first.map_or(Ok(()), Err)
}

/// `file` copied into `dir` at its [`target`], `dir` made if missing. The copy goes through a
/// hidden temp file renamed into place, so fontconfig never indexes half a font.
pub fn copy_in(file: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let (at, bytes) = target(file, dir)?;
    if !at.exists() {
        reprisefs::ops::write_atomic(&at, &bytes)?;
    }
    Ok(at)
}

/// A failed `fc-cache` is logged only: fontconfig notices the folder changed on its next scan.
fn fc_cache(dir: &Path) {
    match std::process::Command::new("fc-cache").arg(dir).status() {
        Ok(s) if s.success() => {}
        Ok(s) => log::warn!("fc-cache {}: {s}", dir.display()),
        Err(e) => log::warn!("fc-cache {}: {e}", dir.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A home folder in `tmp` with `fonts` in it, another project's folder `kept`, and fonts in
    /// both.
    fn home(tmp: &Path) -> PathBuf {
        let home = std::fs::canonicalize(tmp).unwrap().join("home");
        for f in ["fonts/more/own.ttf", "kept/one.ttf", "kept/set/two.ttf"] {
            std::fs::create_dir_all(home.join(f).parent().unwrap()).unwrap();
            std::fs::write(home.join(f), "font").unwrap();
        }
        home
    }

    #[test]
    fn a_face_is_the_users_system_or_not_installed_by_where_it_lies() {
        let tmp = tempfile::tempdir().unwrap();
        let home = home(tmp.path());
        let folders = [Folder::at(&home.join("fonts"), Some(&home)).unwrap()];
        let sys = PathBuf::from("/usr/share/fonts/TTF/Sample.ttf");
        let own = home.join("fonts/more/own.ttf");
        assert_eq!(placed(&[], &folders), Install::No);
        assert_eq!(
            placed(std::slice::from_ref(&sys), &folders),
            Install::System
        );
        assert_eq!(placed(&[sys.clone(), own.clone()], &folders), Install::User);
        assert_eq!(mine(&[sys, own.clone()], &folders), [own]);
    }

    #[test]
    fn remove_takes_a_link_to_a_font_and_nothing_through_a_linked_folder() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = home(tmp.path());
        let (one, two) = (home.join("kept/one.ttf"), home.join("kept/set/two.ttf"));
        symlink(&one, home.join("fonts/more/1.ttf")).unwrap();
        symlink(home.join("kept/set"), home.join("fonts/set")).unwrap();
        symlink(home.join("gone"), home.join("fonts/gone.ttf")).unwrap();
        let folders = [Folder::at(&home.join("fonts"), Some(&home)).unwrap()];
        let both = [one.clone(), two.clone(), home.join("fonts/set/two.ttf")];
        assert_eq!(mine(&both, &folders), [home.join("fonts/more/1.ttf")]);
        assert_eq!(placed(&[one], &folders), Install::User);
        assert_eq!(placed(&[two], &folders), Install::Linked);
        let other = home.join("kept/other.ttf");
        assert_eq!(placed(&[other], &folders), Install::System);
    }

    #[test]
    fn nothing_in_a_fonts_folder_that_is_a_link_is_removed_but_a_linked_home_is_no_matter() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = home(tmp.path());
        symlink(home.join("kept"), home.join(".fonts")).unwrap();
        let linked = [Folder::at(&home.join(".fonts"), Some(&home)).unwrap()];
        for f in ["kept/one.ttf", ".fonts/one.ttf"].map(|f| home.join(f)) {
            assert!(mine(std::slice::from_ref(&f), &linked).is_empty());
        }
        assert_eq!(
            placed(&[home.join("kept/one.ttf")], &linked),
            Install::Linked
        );

        let by = home.with_file_name("link");
        symlink(&home, &by).unwrap();
        let folders = [Folder::at(&by.join("fonts"), Some(&by)).unwrap()];
        let own = home.join("fonts/more/own.ttf");
        assert_eq!(mine(std::slice::from_ref(&own), &folders), [own]);
        assert!(Folder::at(&home.join("none"), Some(&home)).is_none());
    }

    #[test]
    fn install_copies_into_the_folder_and_numbers_a_clash() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("Sample.ttf");
        std::fs::write(&src, b"font one").unwrap();
        let dir = tmp.path().join("share/fonts");
        let at = copy_in(&src, &dir).unwrap();
        assert_eq!(at, dir.join("Sample.ttf"));
        assert_eq!(std::fs::read(&at).unwrap(), b"font one");
        assert_eq!(
            copy_in(&src, &dir).unwrap(),
            at,
            "the same bytes again reuse the file"
        );

        std::fs::write(&src, b"font two").unwrap();
        let second = copy_in(&src, &dir).unwrap();
        assert_eq!(second, dir.join("Sample (2).ttf"));
        assert_eq!(
            std::fs::read(&at).unwrap(),
            b"font one",
            "the first copy stays"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "no temp file is left beside the fonts"
        );
    }
}
