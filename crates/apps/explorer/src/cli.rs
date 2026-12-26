//! The command line, and the program's start.

use crate::place::Place;
use crate::{Lazy, appimage, filemanager, preview, shown, tabs};
use repriseapp::thumbs;
use reprisefs::netshare::Address;
use reprisefs::ops::DropOp;
use std::path::{Path, PathBuf};

/// What the command line asks for, read without touching the file system: the place, the
/// folder still to be checked to exist, and the entry to select once it is listed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Start {
    pub(crate) place: Place,
    pub(crate) dir: Option<PathBuf>,
    pub(crate) select: Vec<PathBuf>,
    /// A server address to connect to once the window is up.
    pub(crate) connect: Option<String>,
    /// The box that is the only window; the process ends with it.
    pub(crate) alone: Option<Alone>,
    /// `--search [--for TEXT]`: the keyboard starts in the Search field; with TEXT the field
    /// holds it and the folder is searched for it.
    pub(crate) search: Option<String>,
    /// `--tabs=`: the window's tabs at session restore, `place` the shown one's.
    pub(crate) tabs: Option<tabs::Restored>,
}

impl Start {
    pub(crate) fn at(place: Place) -> Start {
        Start {
            place,
            dir: None,
            select: Vec::new(),
            connect: None,
            alone: None,
            search: None,
            tabs: None,
        }
    }
}

/// A start that shows one box, or runs one file job, without a folder window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Alone {
    /// `--properties PATH...`: the sheet of one path, or the combined sheet of several.
    Properties(Vec<PathBuf>),
    /// `--open-with PATH`: the Open With chooser.
    OpenWith(PathBuf),
    /// `--new-shortcut DIR`: New > Shortcut's wizard, writing into folder DIR.
    NewShortcut(PathBuf),
    /// `--bin-properties`: Recycle Bin Properties.
    BinProperties,
    /// `--put copy|move|link TARGET -- SOURCES...`: the SOURCES pasted into folder TARGET.
    Put { op: DropOp, target: PathBuf, sources: Vec<PathBuf> },
    /// `--add-to-zip ZIP -- SOURCES...`: copies of the SOURCES dropped onto the zip ZIP.
    AddToZip { zip: PathBuf, sources: Vec<PathBuf> },
    /// `--delete [--erase] PATHS...`: Delete on the PATHS, Shift+Delete with `--erase`.
    Delete { paths: Vec<PathBuf>, erase: bool },
    /// `--empty-bin`: Empty Recycle Bin.
    EmptyBin,
    /// `--rotate cw|ccw PICTURES...`: Rotate Clockwise or Counterclockwise on the PICTURES.
    Rotate { paths: Vec<PathBuf>, cw: bool },
    /// `--play FILES...` and `--enqueue FILES...`: Play and Add to Playlist (`enqueue`) on the
    /// FILES, all songs or all videos.
    Play { paths: Vec<PathBuf>, enqueue: bool },
    /// `--zip PATHS...`: Send To > Compressed (zipped) Folder on the PATHS.
    Zip(Vec<PathBuf>),
    /// `--print FILES...`: Print on the FILES, which are not folders.
    Print(Vec<PathBuf>),
    /// `--extract all|here|to ARCHIVES...`: Extract All..., Extract Here or Extract to on the
    /// ARCHIVES.
    Extract(reprisefs::extract::ExtractAt, Vec<PathBuf>),
    /// `--undo ENTRY` and `--redo ENTRY`: Undo or Redo (`redo`) on the session's history, of that
    /// entry while it is the top one.
    Undo { entry: reprisefs::undo::EntryId, redo: bool },
    /// `--zip-password add|remove|change ZIP`: Add a Password..., Remove Password... or Change
    /// Password... on the zip ZIP.
    ZipPassword(reprisekit::controls::copyprogress::Rekey, PathBuf),
    /// [`reprisefs::appimage::RUN_FLAG`].
    RunAppImage(PathBuf),
    /// [`reprisefs::appimage::ADD_FLAG`].
    AddAppImage(PathBuf),
}

/// The rest of the command line as paths: None unless there is one and every one is absolute.
fn absolute_paths(args: impl Iterator<Item = std::ffi::OsString>) -> Option<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = args.map(PathBuf::from).collect();
    (!paths.is_empty() && paths.iter().all(|p| p.is_absolute())).then_some(paths)
}

/// `--`, or [`KEYED_SOURCES`](reprisefs::dropdata::KEYED_SOURCES), and the absolute SOURCES.
fn source_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Vec<PathBuf>> {
    use reprisefs::dropdata::{KEYED_SOURCES, keep_keyed};
    let mark = args.next()?;
    let sources = absolute_paths(args)?;
    match mark.to_str()? {
        "--" => {}
        KEYED_SOURCES => keep_keyed(&sources),
        _ => return None,
    }
    Some(sources)
}

/// `--put`'s arguments: the op, the absolute TARGET and [`source_args`].
fn put_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Alone> {
    let op = DropOp::named(args.next()?.to_str()?)?;
    let target = PathBuf::from(args.next()?);
    let sources = source_args(args)?;
    target.is_absolute().then_some(Alone::Put { op, target, sources })
}

/// `--add-to-zip`'s arguments: the absolute ZIP and [`source_args`].
fn add_to_zip_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<Alone> {
    let zip = PathBuf::from(args.next()?);
    let sources = source_args(args)?;
    zip.is_absolute().then_some(Alone::AddToZip { zip, sources })
}

/// `reprise-explorer [--search [--for TEXT]] [PLACE]`, `--select PATH...`, `--properties PATH...`,
/// `--open-with PATH`, `--new-shortcut DIR`, `--bin-properties` or one of [`Alone`]'s file jobs. PLACE is a
/// folder's path, a place name or URI ([`Place::read_address`]), or a server address, which opens
/// Computer and connects to it; a missing or unknown one is Home. `--search` puts the keyboard in
/// the Search field and titles the window Search in PLACE; `--for TEXT` searches PLACE for TEXT. `--select` opens the folder the first absolute PATH sits in with it and the
/// others there selected, the first scrolled into view (Find Target's window). `--properties`
/// shows the Properties sheet of the absolute PATHs alone, combined for two or more;
/// `--open-with` shows the Open With chooser for PATH alone, `--new-shortcut` New > Shortcut's
/// wizard writing into the absolute DIR, and `--bin-properties` Recycle Bin Properties. A file job runs with its questions, progress and error boxes, and the process
/// ends with it.
pub(crate) fn parse_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> Start {
    let mut args = args.into_iter();
    let first = args.next();
    if let Some(tabs) = first.as_ref().and_then(|a| tabs::Restored::parse(a.to_str()?)) {
        let place = tabs.list[tabs.open].0.clone();
        return Start { dir: place.path(), tabs: Some(tabs), ..Start::at(place) };
    }
    if first.as_deref() == Some("--archive".as_ref()) {
        let file = args.next().map(PathBuf::from).filter(|p| p.is_absolute());
        return Start::at(file.map_or(Place::Home, |f| Place::Archive(f, PathBuf::new())));
    }
    if first.as_deref() == Some("--search".as_ref()) {
        let mut rest: std::collections::VecDeque<_> = args.collect();
        let mut text = String::new();
        if rest.front().is_some_and(|a| a == "--for") {
            rest.pop_front();
            let t = rest.pop_front().unwrap_or_default();
            text = t.to_string_lossy().into_owned();
        }
        return Start { search: Some(text), ..parse_args(rest) };
    }
    if let Some(addr) = first.as_ref().and_then(|a| a.to_str()).and_then(Address::parse) {
        return Start { connect: Some(addr.uri()), ..Start::at(Place::Computer) };
    }
    let alone = match first.as_ref().and_then(|a| a.to_str()) {
        Some("--properties") => {
            let paths: Vec<PathBuf> = args.by_ref().map(PathBuf::from).collect();
            (paths.iter().all(|p| p.is_absolute()) && !paths.is_empty())
                .then_some(Alone::Properties(paths))
        }
        Some("--open-with") => {
            args.next().map(PathBuf::from).filter(|p| p.is_absolute()).map(Alone::OpenWith)
        }
        Some("--new-shortcut") => {
            args.next().map(PathBuf::from).filter(|p| p.is_absolute()).map(Alone::NewShortcut)
        }
        Some("--bin-properties") => Some(Alone::BinProperties),
        Some("--put") => put_args(args.by_ref()),
        Some("--add-to-zip") => add_to_zip_args(args.by_ref()),
        Some("--delete") => {
            let mut rest = args.by_ref().peekable();
            let erase = rest.next_if(|a| a == "--erase").is_some();
            absolute_paths(rest).map(|paths| Alone::Delete { paths, erase })
        }
        Some("--empty-bin") => Some(Alone::EmptyBin),
        Some("--rotate") => (args.next())
            .and_then(|a| match a.to_str()? {
                "cw" => Some(true),
                "ccw" => Some(false),
                _ => None,
            })
            .zip(absolute_paths(args.by_ref()))
            .map(|(cw, paths)| Alone::Rotate { paths, cw }),
        Some(flag @ ("--play" | "--enqueue")) => {
            let enqueue = flag == "--enqueue";
            absolute_paths(args.by_ref()).map(|paths| Alone::Play { paths, enqueue })
        }
        Some("--zip") => absolute_paths(args.by_ref()).map(Alone::Zip),
        Some("--print") => absolute_paths(args.by_ref()).map(Alone::Print),
        Some("--extract") => (args.next())
            .and_then(|a| reprisefs::extract::ExtractAt::named(a.to_str()?))
            .zip(absolute_paths(args.by_ref()))
            .map(|(at, paths)| Alone::Extract(at, paths)),
        Some(flag @ ("--undo" | "--redo")) => (args.next())
            .and_then(|a| a.to_str()?.parse().ok())
            .map(|entry| Alone::Undo { entry, redo: flag == "--redo" }),
        Some("--zip-password") => (args.next())
            .and_then(|a| reprisekit::controls::copyprogress::Rekey::named(a.to_str()?))
            .zip(absolute_paths(args.by_ref()).filter(|p| p.len() == 1))
            .map(|(rekey, mut zip)| Alone::ZipPassword(rekey, zip.remove(0))),
        Some(flag @ (reprisefs::appimage::RUN_FLAG | reprisefs::appimage::ADD_FLAG)) => {
            (absolute_paths(args.by_ref()).filter(|p| p.len() == 1)).map(|mut file| {
                match flag == reprisefs::appimage::RUN_FLAG {
                    true => Alone::RunAppImage(file.remove(0)),
                    false => Alone::AddAppImage(file.remove(0)),
                }
            })
        }
        _ => None,
    };
    if let Some(alone) = alone {
        let place = match &alone {
            Alone::Properties(paths) => paths[0].parent().map_or(Place::Home, Place::from_path),
            Alone::OpenWith(path) | Alone::RunAppImage(path) | Alone::AddAppImage(path) => {
                path.parent().map_or(Place::Home, Place::from_path)
            }
            Alone::NewShortcut(dir) => Place::from_path(dir),
            Alone::BinProperties | Alone::EmptyBin => Place::RecycleBin,
            Alone::Undo { .. } => Place::Home,
            Alone::Put { target, .. } => Place::from_path(target),
            Alone::AddToZip { zip, .. } | Alone::ZipPassword(_, zip) => {
                zip.parent().map_or(Place::Home, Place::from_path)
            }
            Alone::Delete { paths, .. }
            | Alone::Rotate { paths, .. }
            | Alone::Play { paths, .. }
            | Alone::Zip(paths)
            | Alone::Print(paths)
            | Alone::Extract(_, paths) => paths[0].parent().map_or(Place::Home, Place::from_path),
        };
        return Start { alone: Some(alone), ..Start::at(place) };
    }
    let (place, dir, select) = if first.as_deref() == Some("--select".as_ref()) {
        let paths: Vec<PathBuf> = args.map(PathBuf::from).collect();
        let first = paths.first().filter(|p| p.is_absolute());
        match first.and_then(|p| p.parent()).map(Path::to_path_buf) {
            Some(dir) => {
                let select =
                    paths.iter().filter(|p| p.parent() == Some(dir.as_path())).cloned().collect();
                (Place::from_path(&dir), Some(dir), select)
            }
            None => (Place::Home, None, Vec::new()),
        }
    } else {
        let read = first.and_then(|arg| match arg.to_str() {
            Some(s) => Place::read_address(s, None, &[]),
            None => {
                let p = PathBuf::from(arg);
                p.is_absolute().then(|| (Place::from_path(&p), Some(p)))
            }
        });
        let (place, dir) = read.unwrap_or((Place::Home, None));
        (place, dir, Vec::new())
    };
    Start { dir, select, ..Start::at(place) }
}

/// The PLACE [`parse_args`] opens `p` again from: a network server opens the Network list, as
/// connecting at login could ask for a password. None for a folder whose path is not UTF-8.
pub(crate) fn reopen_arg(p: &Place) -> Option<String> {
    match p {
        Place::Computer => Some("Computer".into()),
        Place::RecycleBin => Some("Recycle Bin".into()),
        Place::Network(_) => Some("Network".into()),
        _ => p.path()?.into_os_string().into_string().ok(),
    }
}

/// Starts a window even when one shows its place already: File > New Window.
pub(crate) const NEW_WINDOW: &str = "--new-window";

/// The start `args` ask for, and whether it names a place to show, so a window showing that place
/// already comes forward instead. A bare start, File > New Window, session restore (`--tabs=`), and
/// one that selects items, searches or connects to a server open a window of their own.
pub(crate) fn read_start(args: Vec<std::ffi::OsString>) -> (Start, bool) {
    let new_window = args.first().is_some_and(|a| a == NEW_WINDOW);
    let mut args = args.into_iter().skip(usize::from(new_window)).peekable();
    let named = !new_window && args.peek().is_some_and(|a| names_place(a));
    let start = parse_args(args);
    let raises = named
        && start.select.is_empty()
        && start.search.is_none()
        && start.tabs.is_none()
        && start.connect.is_none();
    (start, raises)
}

/// Whether [`parse_args`] reads `arg` as the place to show.
fn names_place(arg: &std::ffi::OsStr) -> bool {
    match arg.to_str() {
        Some(s) => !s.starts_with("--") && Place::read_address(s, None, &[]).is_some(),
        None => Path::new(arg).is_absolute(),
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    if args.first().is_some_and(|a| a == reprisefs::thumbpipe::FLAG) {
        if let Err(e) = thumbs::serve_stdio() {
            log::warn!("thumbnailer: {e}");
        }
        return;
    }
    if args.first().is_some_and(|a| a == thumbs::DECODE_FLAG) {
        if let Err(e) = thumbs::serve_decode(&args[1..]) {
            log::warn!("JPEG XL or AVIF thumbnail: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| {
        a == reprisefs::appimage::ICON_FLAG || a == reprisefs::appimage::ENTRY_FLAG
    }) {
        if let Err(e) = appimage::serve(&args) {
            log::warn!("AppImage: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| a == preview::FONT_SAMPLE) {
        if let Err(e) = preview::serve_font_sample(&args[1..]) {
            log::warn!("font sample: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| a == filemanager::FLAG) {
        std::process::exit(filemanager::serve());
    }
    let (start, raises) = read_start(args);
    if start.alone.is_none() && !shown::claim(&start.place, raises) {
        return;
    }
    reprisefs::sendto::follow_phones();
    repriseapp::run(Box::new(Lazy { start, inner: None, units: repriseapp::start_forms().text }))
        .unwrap_or_else(|e| e.exit());
    reprisefs::archive::wait_erased(std::time::Duration::from_secs(3));
    // A lone Empty Recycle Bin ends as it empties, before its sound has played.
    repriseaudio::sounds::wait_quiet(std::time::Duration::from_secs(3));
}
