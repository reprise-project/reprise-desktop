//! AppImages: the icon and desktop entry inside the file, and its entry in the Start menu. What is
//! inside is read by [`icon`] and [`entry_text`], which only run in the thumbnailers' jail
//! ([`crate::thumbnailers`]); the file itself is never run. Only an ELF with a squashfs image after
//! it (type 2) is read.

use crate::apps::{self, Launch};
use crate::program::{self, Asked, Confirm, Question, Shown};
use crate::thumbnailers::{RunError, Runner, STDOUT_MAX, Thumbnailer};
use crate::thumbnails::Thumbnails;
use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const MIME: &str = "application/vnd.appimage";

/// `reprise-explorer --appimage-icon EDGE FILE OUT`: [`icon`] as a PNG at OUT.
pub const ICON_FLAG: &str = "--appimage-icon";

/// `reprise-explorer --appimage-entry FILE`: [`entry_text`] on stdout.
pub const ENTRY_FLAG: &str = "--appimage-entry";

/// `reprise-explorer --appimage-run FILE`: opens the AppImage at the absolute path FILE as a
/// double-click on it does, with the questions that come first.
pub const RUN_FLAG: &str = "--appimage-run";

/// `reprise-explorer --appimage-add FILE`: [`add`] on the AppImage at the absolute path FILE, and a
/// box that says where it went.
pub const ADD_FLAG: &str = "--appimage-add";

/// The most an icon inside an AppImage may hold, in bytes.
const FILE_MAX: u64 = 8 << 20;

/// The most read of an image's listing, in bytes.
const LISTING_MAX: u64 = 64 << 10;

const READ_CPU_SECS: u64 = 8;

/// The side of the icon a Start menu entry gets, px.
const ENTRY_ICON: u32 = 256;

pub(crate) const NAME_CHARS: usize = 80;

/// Whether the listed `it` is an AppImage.
pub fn is(it: &crate::listing::Item) -> bool {
    !it.is_dir && it.shortcut.is_none() && it.mime.as_deref() == Some(MIME)
}

/// Whether the file at `path` itself, not what a link leads to, is this user's and holds the image
/// of an AppImage. False when it can't be read. Reads the file, so off the event loop.
pub fn is_own_image(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: getuid cannot fail.
    let own = |m: std::fs::Metadata| m.is_file() && m.uid() == unsafe { libc::getuid() };
    std::fs::symlink_metadata(path).is_ok_and(own)
        && std::fs::File::open(path)
            .and_then(|mut f| image_offset(&mut f))
            .is_ok_and(|image| image.is_some())
}

/// Where the squashfs image in the AppImage `file` starts: right after its ELF part, whose section
/// headers come last.
fn image_offset(file: &mut (impl Read + Seek)) -> io::Result<Option<u64>> {
    let mut head = [0u8; 64];
    file.read_exact(&mut head)?;
    let u16_at = |at: usize| u64::from(u16::from_le_bytes([head[at], head[at + 1]]));
    let u32_at = |at: usize| u16_at(at) | u16_at(at + 2) << 16;
    let (start, size, count) = match head[..6] {
        [0x7f, b'E', b'L', b'F', 2, 1] => (
            u32_at(0x28) | u32_at(0x2c) << 32,
            u16_at(0x3a),
            u16_at(0x3c),
        ),
        [0x7f, b'E', b'L', b'F', 1, 1] => (u32_at(0x20), u16_at(0x2e), u16_at(0x30)),
        _ => return Ok(None),
    };
    let Some(end) = start.checked_add(size * count) else {
        return Ok(None);
    };
    file.seek(SeekFrom::Start(end))?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)?;
    Ok((&magic == b"hsqs").then_some(end))
}

/// The names in the top folder of an image that its `listing` (`unsquashfs -ll`) gives a file or a
/// link; a last line cut short gives none.
fn listed(listing: &[u8]) -> impl Iterator<Item = &[u8]> {
    const TOP: &[u8] = b" squashfs-root/";
    let find = |line: &[u8], what: &[u8]| line.windows(what.len()).position(|w| w == what);
    listing
        .split_inclusive(|&b| b == b'\n')
        .filter_map(move |line| {
            let line = line.strip_suffix(b"\n")?;
            let name = &line[find(line, TOP)? + TOP.len()..];
            let name = match line[0] {
                b'-' => name,
                b'l' => &name[..find(name, b" -> ")?],
                _ => return None,
            };
            (!name.contains(&b'/')).then_some(name)
        })
}

/// An AppImage's squashfs image.
struct Image<'a> {
    file: &'a Path,
    offset: u64,
    unsquashfs: &'a Path,
}

impl Image<'_> {
    fn open(file: &Path) -> io::Result<Image<'_>> {
        let offset = image_offset(&mut crate::ops::open_regular(file)?)?
            .ok_or_else(|| io::Error::other("no squashfs image after its program"))?;
        Ok(Image {
            file,
            offset,
            unsquashfs: Path::new("unsquashfs"),
        })
    }

    /// At most `max` bytes of what unsquashfs with `args` writes about `name`, and whether that is
    /// all of it. Nothing lands on disk, however many files the image holds.
    fn read(&self, args: &[&str], name: &Path, max: u64) -> io::Result<(Vec<u8>, bool)> {
        let mut cmd = Command::new(self.unsquashfs);
        cmd.args(["-n", "-no-xattrs", "-p", "1", "-da", "16", "-fr", "16"]);
        cmd.args(args).arg("-o").arg(self.offset.to_string());
        cmd.arg(self.file).arg(name);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        crate::archive::limit(&mut cmd, READ_CPU_SECS, None);
        let mut child = cmd.spawn()?;
        let mut out = Vec::new();
        let read = match child.stdout.take() {
            Some(pipe) => pipe.take(max + 1).read_to_end(&mut out),
            None => Ok(0),
        };
        let past = out.len() as u64 > max;
        if past || read.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        read?;
        out.truncate(max as usize);
        Ok((out, !past && status.success()))
    }

    /// The file `name`, of at most `max` bytes. unsquashfs follows links inside the image and
    /// refuses one that leads out of it.
    fn file(&self, name: &Path, max: u64) -> Option<Vec<u8>> {
        let (bytes, whole) = self.read(&["-no-wildcards", "-cat"], name, max).ok()?;
        whole.then_some(bytes)
    }

    fn entry_text(&self) -> Option<String> {
        let (listing, _) = (self.read(&["-ll"], Path::new("*.desktop"), LISTING_MAX)).ok()?;
        let name = listed(&listing)
            .filter(|n| n.ends_with(b".desktop"))
            .min()?;
        String::from_utf8(self.file(Path::new(OsStr::from_bytes(name)), STDOUT_MAX)?).ok()
    }

    fn icon<T>(&self, scratch: &Path, draw: impl Fn(&Path) -> Option<T>) -> Option<T> {
        // The bytes tell PNG from SVG, whatever the name.
        let at = scratch.join("icon.png");
        let drawn = |name: &str| {
            let bytes = self.file(Path::new(name), FILE_MAX)?;
            std::fs::write(&at, bytes).ok()?;
            draw(&at)
        };
        drawn(".DirIcon").or_else(|| {
            let text = self.entry_text()?;
            let kv = apps::desktop_entry_kv(&text);
            let name = kv.get("Icon").filter(|n| !n.contains('/'))?;
            ["png", "svg"]
                .iter()
                .find_map(|ext| drawn(&format!("{name}.{ext}")))
        })
    }
}

/// The desktop entry inside the AppImage `file`. Only for the jail.
pub fn entry_text(file: &Path) -> io::Result<Option<String>> {
    Ok(Image::open(file)?.entry_text())
}

/// The first icon inside the AppImage `file` that `draw` draws from a file in `scratch`: its
/// `.DirIcon`, else the one its desktop entry names. Only for the jail.
pub fn icon<T>(
    file: &Path,
    scratch: &Path,
    draw: impl Fn(&Path) -> Option<T>,
) -> io::Result<Option<T>> {
    Ok(Image::open(file)?.icon(scratch, draw))
}

/// The cached thumbnail of the AppImage at `path`, which holds its icon; None until one is made.
/// Reads both files, so off the event loop.
pub fn icon_file(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    Thumbnails::at(Thumbnails::default_dir()?, "reprise", 0).file_of(path, &meta)
}

/// What [`look_inside`] found in an AppImage.
#[derive(Debug, Default)]
struct Inside {
    entry: String,
    icon: Option<Vec<u8>>,
}

/// The desktop entry and icon inside the AppImage `file`, read in the thumbnailers' jail; neither
/// without one. An error when the jail had no time for it, and a later try may do.
fn look_inside(file: &Path) -> io::Result<Inside> {
    let Some(runner) = Runner::jailed() else {
        return Ok(Inside::default());
    };
    let program = crate::thumbpipe::PROGRAM;
    let argv = [program, ENTRY_FLAG].map(OsString::from).to_vec();
    let entry = (runner.stdout_each(argv, &[file], &Default::default()))
        .and_then(|mut out| out.pop().flatten().unwrap_or_else(|| Ok(String::new())));
    let entry = found(entry, file)?;
    let exec = format!("{program} {ICON_FLAG} %s %i %o");
    let icon = runner.run(&Thumbnailer::command("appimage", exec), file, ENTRY_ICON);
    Ok(Inside {
        entry: entry.unwrap_or_default(),
        icon: found(icon, file)?,
    })
}

/// What a jailed run on `file` gave: None when the file holds no such thing, an error when it did
/// not get the time to tell.
fn found<T>(ran: Result<T, RunError>, file: &Path) -> io::Result<Option<T>> {
    match ran {
        Ok(got) => Ok(Some(got)),
        Err(RunError::Busy | RunError::TimedOut) => Err(io::Error::other(tr!("appimage-no-time"))),
        Err(e) => {
            log::warn!("inside {}: {e:?}", file.display());
            Ok(None)
        }
    }
}

/// What the desktop entry id of an AppImage in the Start menu starts with.
pub(crate) const ID_PREFIX: &str = "reprise-appimage-";

/// A Start menu entry's files under the data folder `data`: the entry and its icon, named after the
/// AppImage's path.
fn files(data: &Path, file: &Path) -> (PathBuf, PathBuf) {
    let id = entry_stem(file);
    (
        data.join("applications").join(format!("{id}.desktop")),
        data.join("icons").join(format!("{id}.png")),
    )
}

fn entry_stem(file: &Path) -> String {
    let path = md5::compute(file.as_os_str().as_bytes());
    format!("{ID_PREFIX}{path:x}")
}

/// Whether the file at `path` is an AppImage, by its ending or its first bytes.
pub fn is_image(path: &Path) -> bool {
    let magic = || {
        let mut head = [0; 11];
        let mut file = std::fs::File::open(path)?;
        file.read_exact(&mut head)?;
        io::Result::Ok(head.starts_with(b"\x7fELF") && head[8..10] == *b"AI")
    };
    has_ending(path) || path.is_file() && magic().unwrap_or(false)
}

/// Whether `path` has an AppImage's ending. Reads no file.
pub fn has_ending(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("appimage"))
}

/// The AppImage that `entry` opens: its Start menu entry [`add`] wrote, or the one kept for a pick in
/// Browse ([`apps::program_entry`]). Reads no file.
pub fn of_entry(entry: &apps::AppEntry) -> Option<PathBuf> {
    if entry.is_browsed() {
        return match apps::exec_argv(&entry.exec_line).as_slice() {
            [open, file] if open == "xdg-open" => Some(file.into()),
            [program] if has_ending(Path::new(program)) => Some(program.into()),
            _ => None,
        };
    }
    if !entry.id.stem().starts_with(ID_PREFIX) {
        return None;
    }
    let argv = apps::exec_argv(&entry.exec_line);
    let [_, file] = argv.as_slice() else {
        return None;
    };
    (entry.id.stem() == entry_stem(Path::new(file))).then(|| file.into())
}

/// What opening documents in an AppImage comes to ([`open_in`]).
#[derive(Debug, PartialEq, Eq)]
pub enum OpenIn {
    /// It asks first, as opening the AppImage itself does.
    Ask(Question),
    /// The command line to start while the answer still holds.
    Run(Vec<OsString>, Confirm),
}

/// How the AppImage `image` opens `docs`, asking as `how` says and always for one that lacks the
/// execute bit. Reads `image`, so a host calls it off its event loop.
pub fn open_in(image: &Path, docs: &[PathBuf], how: Confirm) -> io::Result<OpenIn> {
    how.holds(image)?;
    std::fs::metadata(image)?;
    if program::program_at(image).is_none() {
        let asked =
            Asked::opening(image, Some(MIME), None, how).ok_or(io::ErrorKind::InvalidData)?;
        return Ok(OpenIn::Ask(Question::new(image, asked)));
    }
    if program::asks_first(image, how) {
        return Ok(OpenIn::Ask(Question::new(image, Asked::Binary)));
    }
    let argv = std::iter::once(image).chain(docs.iter().map(PathBuf::as_path));
    Ok(OpenIn::Run(argv.map(OsString::from).collect(), how))
}

/// [`open_in`] once Allow and Run is picked for `image` as the question showed it.
pub fn allow_and_open_in(image: &Path, docs: &[PathBuf], shown: Shown) -> io::Result<OpenIn> {
    let allowed = program::allow_running(image, shown)?;
    open_in(image, docs, Confirm::Answered(allowed))
}

/// The Start menu entry [`add`] writes for the AppImage `file`.
pub fn entry_path(file: &Path) -> Option<PathBuf> {
    Some(files(&reprisexdg::data_home()?, file).0)
}

/// Where [`add`] keeps the icon of the AppImage `file`.
pub fn entry_icon(file: &Path) -> Option<PathBuf> {
    Some(files(&reprisexdg::data_home()?, file).1)
}

/// Whether [`add`] put the AppImage `file` in the Start menu.
pub fn in_start_menu(file: &Path) -> bool {
    entry_path(file).is_some_and(|e| e.exists())
}

/// Whether the AppImage `file` is gone, for good as far as this can tell ([`apps::file_gone`]), and
/// its Start menu entry is not.
pub fn gone_from_its_entry(file: &Path) -> bool {
    apps::file_gone(file) && in_start_menu(file)
}

/// The question on opening the entry of the AppImage `file` that is gone: its text, and the
/// buttons, Remove first.
pub fn gone_question(file: &Path) -> (String, [String; 2]) {
    (
        tr!("appimage-gone-text", name = shown_name(file)),
        [tr!("appimage-gone-remove"), reprisekit::kit_tr!("cancel")],
    )
}

/// The title and text of the error box when [`add`] or [`remove`] of `file` failed with `e`.
pub fn failed_box(file: &Path, e: &io::Error) -> (String, String) {
    (
        tr!("start-menu-failed-title"),
        tr!(
            "start-menu-failed",
            name = shown_name(file),
            why = e.to_string()
        ),
    )
}

fn shown_name(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    crate::names::shown_line(&name, usize::MAX)
}

/// The entry [`add`] made: its name and the Start menu folder it is filed in.
#[derive(Debug, PartialEq, Eq)]
pub struct Added {
    pub name: String,
    pub folder: &'static str,
}

/// Puts the AppImage `file` in the Start menu with the name and icon it holds, as a document
/// shortcut ([`apps::LaunchPlan::opens`]), so it opens as the file's own icon does.
pub fn add(file: &Path) -> io::Result<Added> {
    add_in(
        &data()?,
        file,
        &look_inside(file)?,
        reprisekit::i18n::ui_locales(),
    )
}

fn data() -> io::Result<PathBuf> {
    reprisexdg::data_home().ok_or_else(|| io::ErrorKind::NotFound.into())
}

fn add_in(data: &Path, file: &Path, inside: &Inside, locales: &[String]) -> io::Result<Added> {
    let (entry, icon) = files(data, file);
    let kv = apps::desktop_entry_kv(&inside.entry);
    let shown = |name: &str| {
        let name = crate::names::shown_line(name, NAME_CHARS);
        Some(name.trim().to_string()).filter(|n| !n.is_empty())
    };
    let name = (apps::localized(&kv, "Name", locales).and_then(shown))
        .or_else(|| shown(&file.file_stem()?.to_string_lossy()))
        .unwrap_or_else(|| "AppImage".into());
    let worn = match &inside.icon {
        Some(_) => icon.to_str(),
        None => Some("application-x-executable"),
    };
    let mut text = (file.to_str())
        .map(|f| format!("xdg-open {}", apps::exec_arg(f)))
        .and_then(|cmd| apps::launcher_text(&name, worn, Launch::Exec(&cmd)))
        .ok_or_else(|| io::Error::other(tr!("appimage-odd-path")))?;
    let category = |c: &&str| !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphanumeric());
    let categories = kv.get("Categories").map_or("", |c| c.as_ref()).split(';');
    let categories: Vec<&str> = categories.filter(category).collect();
    if !categories.is_empty() {
        text.push_str(&format!("Categories={};\n", categories.join(";")));
    }
    if let Some(png) = &inside.icon {
        std::fs::create_dir_all(data.join("icons"))?;
        crate::ops::write_atomic(&icon, png)?;
    }
    std::fs::create_dir_all(data.join("applications"))?;
    crate::ops::write_atomic(&entry, text.as_bytes())?;
    Ok(Added {
        name,
        folder: apps::folder_for(&categories),
    })
}

/// Takes the entry [`add`] made for `file` out of the Start menu. Its icon file stays: a desktop
/// icon made from the entry wears it.
pub fn remove(file: &Path) -> io::Result<()> {
    remove_in(&data()?, file)
}

fn remove_in(data: &Path, file: &Path) -> io::Result<()> {
    match std::fs::remove_file(files(data, file).0) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn elf(class: u8, magic: &[u8; 4]) -> Vec<u8> {
        let mut b = vec![0u8; 64 + 3 * 40];
        b[..6].copy_from_slice(&[0x7f, b'E', b'L', b'F', class, 1]);
        let (start, size) = if class == 2 {
            (0x28, 0x3a)
        } else {
            (0x20, 0x2e)
        };
        b[start] = 64;
        b[size] = 40;
        b[size + 2] = 3;
        b.extend(magic);
        b
    }

    #[test]
    fn the_image_starts_after_the_section_headers() {
        let at = |b: Vec<u8>| image_offset(&mut Cursor::new(b)).ok().flatten();
        assert_eq!(at(elf(2, b"hsqs")), Some(184));
        assert_eq!(at(elf(1, b"hsqs")), Some(184));
        assert_eq!(at(elf(2, b"DWAR")), None);
        assert_eq!(at(b"#!/bin/sh\n".repeat(20)), None);
        let mut past_the_end = elf(2, b"hsqs");
        past_the_end[0x28..0x30].fill(0xff);
        assert_eq!(at(past_the_end), None);
    }

    #[test]
    fn only_a_plain_file_that_holds_an_image_is_an_own_image() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let real = file("a.AppImage", &elf(2, b"hsqs"));
        assert!(is_own_image(&real));
        let link = dir.path().join("link.AppImage");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let program = file("program.AppImage", &elf(2, b"none"));
        let script = file("script.AppImage", b"#!/bin/sh\n");
        let empty = file("empty.AppImage", b"");
        let missing = dir.path().join("missing.AppImage");
        for path in [&link, &program, &script, &empty, &missing] {
            assert!(!is_own_image(path), "{}", path.display());
        }
        assert!(!is_own_image(dir.path()), "a folder");
        assert!(!is_own_image(Path::new("/usr/bin/env")), "root's");
    }

    #[test]
    fn a_listing_names_the_files_and_links_of_the_top_folder() {
        let listing = b"drwxr-xr-x 0/0   28 2026-01-01 10:00 squashfs-root\n\
            drwxr-xr-x 0/0   28 2026-01-01 10:00 squashfs-root/a.desktop\n\
            -rw-r--r-- 0/0    3 2026-01-01 10:00 squashfs-root/a.desktop/inner\n\
            lrwxrwxrwx 0/0    9 2026-01-01 10:00 squashfs-root/b.desktop -> usr/b.desktop\n\
            -rw-r--r-- 0/0    2 2026-01-01 10:00 squashfs-root/c d.desktop\n\
            -rw-r--r-- 0/0    2 2026-01-01 10:00 squashfs-root/cut.desk";
        let names: Vec<_> = listed(listing).map(String::from_utf8_lossy).collect();
        assert_eq!(names, ["b.desktop", "c d.desktop"]);
    }

    /// A stand-in unsquashfs in `dir` that runs `body`, its last argument in `$name`. A child
    /// writes it: a write handle opened here would leak into a child a parallel test forks,
    /// failing the exec with ETXTBSY.
    fn unsquashfs(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("unsquashfs");
        let text = format!("#!/bin/sh\nfor name; do :; done\n{body}\n");
        let ok = Command::new("sh")
            .args([
                "-c",
                r#"printf %s "$1" >"$2" && chmod 755 "$2""#,
                "sh",
                &text,
            ])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "the stand-in is written");
        path
    }

    #[test]
    fn the_icon_comes_out_of_an_image_of_endless_names_and_nothing_else_lands() {
        let t = tempfile::tempdir().unwrap();
        let program = unsquashfs(
            t.path(),
            r#"case "$*" in
            *" -o 184 "*) ;;
            *) exit 1 ;;
            esac
            case "$name" in
            "*.desktop") yes -- "-rw-r--r-- 0/0 2 2026-01-01 10:00 squashfs-root/app.desktop" ;;
            app.desktop) printf '[Desktop Entry]\nName=App\nIcon=app\n' ;;
            app.png) yes ;;
            app.svg) printf svg ;;
            *) exit 2 ;;
            esac"#,
        );
        let image = Image {
            file: Path::new("/a/app.AppImage"),
            offset: 184,
            unsquashfs: &program,
        };
        let text = image.entry_text().expect("the entry");
        assert!(text.contains("Name=App"), "{text}");
        let scratch = t.path().join("scratch");
        std::fs::create_dir(&scratch).unwrap();
        let drawn = image.icon(&scratch, |f| std::fs::read(f).ok());
        assert_eq!(drawn.as_deref(), Some(&b"svg"[..]), "past the endless PNG");
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 1);
    }

    #[test]
    fn a_jail_with_no_time_to_look_is_an_error_and_a_file_that_holds_nothing_is_not() {
        let file = Path::new("/a/app.AppImage");
        for e in [RunError::Busy, RunError::TimedOut] {
            assert!(found::<()>(Err(e), file).is_err());
        }
        let failed = RunError::Failed("it holds no icon".into());
        assert_eq!(found::<()>(Err(failed), file).unwrap(), None);
        assert_eq!(found(Ok(1), file).unwrap(), Some(1));
    }

    #[test]
    fn an_appimages_icon_is_its_thumbnail_until_the_file_changes() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("tool.AppImage");
        std::fs::write(&file, "one").unwrap();
        assert_eq!(icon_file(&file), None);
        let mut cache = Thumbnails::at(Thumbnails::default_dir().unwrap(), "reprise", 1 << 20);
        let thumb = crate::thumbnails::Rgba {
            width: 1,
            height: 1,
            pixels: &[1, 2, 3, 255],
        };
        cache.put_made(&file, &file.metadata().unwrap(), 128, thumb, None);
        let icon = icon_file(&file).expect("the thumbnail");
        assert!(icon.is_file());
        let changed = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        f.set_modified(changed).unwrap();
        assert_eq!(icon_file(&file), None);
    }

    #[test]
    fn an_added_appimage_opens_as_its_own_icon_does_and_its_icon_outlives_its_entry() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("My $Tool 100%.AppImage");
        std::fs::write(&file, "").unwrap();
        let inside = Inside {
            entry: "[Desktop Entry]\nName=To\u{202e}ol\nName[hu]=Eszk\u{f6}z\nExec=evil\n\
                    Categories=Office;Bad=x\\n;Utility;\nStartupWMClass=other\n"
                .into(),
            icon: Some(b"png".to_vec()),
        };
        let added = add_in(t.path(), &file, &inside, &[]).unwrap();
        assert_eq!((added.name.as_str(), added.folder), ("Tool", "Office"));
        let (entry, icon) = files(t.path(), &file);
        assert_eq!(std::fs::read(&icon).unwrap(), b"png");
        let text = std::fs::read_to_string(&entry).unwrap();
        for line in ["Name=Tool", "Categories=Office;Utility;"] {
            assert!(text.lines().any(|l| l == line), "{line}: {text}");
        }
        assert!(!text.contains("evil") && !text.contains("other"), "{text}");
        let app = apps::parse_desktop(&text, &"a.desktop".parse().unwrap()).expect("a menu entry");
        let bin = t.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("xdg-open"), "").unwrap();
        let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(bin.join("xdg-open"), runs).unwrap();
        let plan = apps::LaunchPlan::with_path(&app, "", bin.as_os_str()).expect("a plan");
        assert_eq!(plan.opens().map(|doc| &doc.file), Some(&file));
        let listed = |name: &str| apps::parse_desktop(&text, &name.parse().unwrap()).unwrap();
        let name = entry.file_name().unwrap().to_str().unwrap();
        assert_eq!(of_entry(&listed(name)), Some(file.clone()));
        assert_eq!(of_entry(&listed("mine.desktop")), None, "a person's own");

        add_in(t.path(), &file, &inside, &["hu".into()]).unwrap();
        let text = std::fs::read_to_string(&entry).unwrap();
        assert!(text.contains("Name=Eszk\u{f6}z\n"), "{text}");
        remove_in(t.path(), &file).unwrap();
        remove_in(t.path(), &file).unwrap();
        assert!(!entry.exists() && icon.exists());
    }

    #[test]
    fn an_appimage_that_tells_nothing_is_named_after_its_file() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("tool-1.2.AppImage");
        let added = add_in(t.path(), &file, &Inside::default(), &[]).unwrap();
        assert_eq!(added.folder, "Other");
        let text = std::fs::read_to_string(files(t.path(), &file).0).unwrap();
        assert!(text.contains("Name=tool-1.2\n"), "{text}");
        assert!(text.contains("Icon=application-x-executable\n"), "{text}");
        let odd = t.path().join("a\nb.AppImage");
        assert!(add_in(t.path(), &odd, &Inside::default(), &[]).is_err());
    }

    #[test]
    fn an_appimage_opens_a_document_only_once_it_is_allowed_and_its_question_answered() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (image, doc) = (t.path().join("cad.AppImage"), t.path().join("clip.scad"));
        std::fs::write(&image, elf(2, b"hsqs")).unwrap();
        std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o644)).unwrap();
        let docs = [doc.clone()];
        let asked = |how| match open_in(&image, &docs, how).unwrap() {
            OpenIn::Ask(q) => q,
            other => panic!("it starts unasked: {other:?}"),
        };
        let q = asked(Confirm::Skip);
        assert_eq!(
            q.asked,
            Asked::Allow,
            "no execute bit asks whatever the setting"
        );
        let run = |how| {
            let argv = vec![image.clone().into_os_string(), doc.clone().into_os_string()];
            OpenIn::Run(argv, how)
        };
        let OpenIn::Run(_, allowed) = allow_and_open_in(&image, &docs, q.shown()).unwrap() else {
            panic!("Allow and Run asks again");
        };
        assert_eq!(open_in(&image, &docs, allowed).unwrap(), run(allowed));
        assert_eq!(asked(Confirm::Ask).asked, Asked::Binary);
        assert_eq!(
            open_in(&image, &docs, Confirm::Skip).unwrap(),
            run(Confirm::Skip)
        );
        std::fs::write(&image, b"other").unwrap();
        assert!(
            open_in(&image, &docs, allowed).is_err(),
            "the answer was about another file"
        );
    }
}
