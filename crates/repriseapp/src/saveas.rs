//! Save As for a picture: the types it writes in Files of type's order, the quality row under
//! the dialog's rows, and the encode on a thread of its own.

use crate::{Poster, Waker};
use repriseconf::config::{ScreenshotConfig, ShotFormat};
use reprisefs::stillfile::{PngLevel, Still, StillKind};
use reprisekit::controls::combo::{self, Combo};
use reprisekit::controls::filedlg::{self, FileDlg};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

/// The JPEG quality Save As starts on.
pub const DEFAULT_QUALITY: u8 = 90;

/// The quality row's JPEG qualities, top row first.
const QUALITIES: [u8; 4] = [100, 90, 75, 50];
const QUALITY: &str = "quality";

/// The height the quality row adds to the dialog.
pub const QUALITY_ROW_H: i32 = combo::COMBO_H + 8;

/// Save As's types in Files of type's order, JPEG at `quality`. PNG saves at the default level
/// and JPEG XL at `[screenshot]`'s default JPEG XL settings.
pub fn types(quality: u8) -> [Still; 4] {
    let jxl = ScreenshotConfig {
        format: ShotFormat::Jxl,
        ..Default::default()
    };
    [
        Still::Png(PngLevel::Default),
        Still::Jpg(quality),
        jxl.still(),
        Still::Bmp,
    ]
}

/// The type a file named `path` saves as, JPEG at `quality`; None for a type Save As does not
/// write.
pub fn still_of(path: &Path, quality: u8) -> Option<Still> {
    let at = match StillKind::of_name(path)? {
        StillKind::Png => 0,
        StillKind::Jpg => 1,
        StillKind::Jxl => 2,
        StillKind::Bmp => 3,
    };
    Some(types(quality)[at])
}

/// `path` with the type's extension added when its own names no type Save As writes.
pub fn with_ext(path: PathBuf, how: &Still) -> PathBuf {
    if still_of(&path, DEFAULT_QUALITY).is_some() {
        return path;
    }
    let mut s = path.into_os_string();
    s.push(".");
    s.push(how.extension());
    PathBuf::from(s)
}

pub fn filter(how: &Still) -> String {
    match how {
        Still::Png(_) => tr!("filter-png"),
        Still::Jpg(_) => tr!("filter-jpeg"),
        Still::Jxl(_) => tr!("filter-jxl"),
        Still::Bmp => tr!("filter-bmp"),
    }
}

/// Save As's Files of type rows, in [`types`]' order.
pub fn filters() -> Vec<String> {
    types(DEFAULT_QUALITY).iter().map(filter).collect()
}

/// Adds the quality row, on `quality`, under `dlg`'s rows; it greys unless JPEG is picked.
pub fn add_quality_row(dlg: &mut FileDlg, quality: u8) {
    let names = [
        tr!("quality-best"),
        tr!("quality-high"),
        tr!("quality-good"),
        tr!("quality-small"),
    ];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let at = QUALITIES.iter().position(|&q| q == quality).unwrap_or(1);
    let field = Rect::new(
        filedlg::FIELD_X,
        filedlg::EXTRA_Y,
        filedlg::field_w(filedlg::CLIENT.0),
        combo::COMBO_H,
    );
    let row = Form::new(vec![
        Item::label_at(
            "quality-label",
            filedlg::ROW_LABEL_X,
            filedlg::EXTRA_Y + 3,
            filedlg::FIELD_X - filedlg::ROW_LABEL_X,
            &tr!("quality-label"),
        ),
        Item::new(
            QUALITY,
            field,
            Control::Combo(Combo::new(&names, at, names.len())),
        ),
    ]);
    dlg.set_extra(row, QUALITY_ROW_H);
    let jpeg = types(quality)
        .iter()
        .position(|t| matches!(t, Still::Jpg(_)));
    dlg.set_extra_types(jpeg.into_iter().collect());
}

/// Starts `dlg` on `path`'s name and type; a type Save As does not write starts on its stem as a
/// PNG.
pub fn start_on(dlg: &mut FileDlg, path: &Path, quality: u8) {
    let types = types(quality);
    let own = still_of(path, quality).and_then(|how| types.iter().position(|t| *t == how));
    let name = match own {
        Some(_) => path.file_name().map(|n| n.to_string_lossy().into_owned()),
        None => path
            .file_stem()
            .map(|s| format!("{}.{}", s.to_string_lossy(), types[0].extension())),
    };
    dlg.set_file_name(&name.unwrap_or_default());
    dlg.set_filter(own.unwrap_or(0));
}

/// The JPEG quality `dlg`'s quality row shows.
pub fn quality(dlg: &FileDlg) -> Option<u8> {
    dlg.extra()
        .and_then(|f| f.combo_selected(QUALITY))
        .and_then(|i| QUALITIES.get(i).copied())
}

/// The file `dlg` picked as `path` and the type it is written as: the name's own type, else
/// Files of type's (PNG without a dialog) with its extension added; a quoted name is taken as
/// typed. JPEG takes the quality row's quality, or `quality` without one.
pub fn picked(dlg: Option<&FileDlg>, path: PathBuf, quality: u8) -> (PathBuf, Still) {
    let quality = dlg.and_then(self::quality).unwrap_or(quality);
    let types = types(quality);
    let how = (dlg.and_then(|d| types.get(d.filter())).copied()).unwrap_or(types[0]);
    let path = match dlg.is_some_and(FileDlg::name_quoted) {
        true => path,
        false => with_ext(path, &how),
    };
    let how = still_of(&path, quality).unwrap_or(how);
    (path, how)
}

/// An encode, and whatever goes with it, on a thread of its own: a JPEG XL takes seconds. Its
/// end wakes the loop, which then takes it with [`Worker::ended`].
pub struct Worker<T>(Receiver<Option<Result<T, String>>>);

impl<T: Send + 'static> Worker<T> {
    /// Runs `work` on a thread named `name`; a panic in it ends it as a failure.
    pub fn spawn(
        name: &str,
        waker: Waker,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> std::io::Result<Worker<T>> {
        let (poster, answer) = Poster::channel(waker);
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let run = std::panic::AssertUnwindSafe(work);
                poster.post(std::panic::catch_unwind(run).ok());
            })?;
        Ok(Worker(answer))
    }

    /// The work's result once it ended; one that panicked fails with a line saying so.
    pub fn ended(&self) -> Option<Result<T, String>> {
        match self.0.try_recv() {
            Ok(Some(done)) => Some(done),
            Ok(None) | Err(TryRecvError::Disconnected) => Some(Err(tr!("encode-stopped"))),
            Err(TryRecvError::Empty) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_pick_the_type() {
        let of = |p: &str| still_of(Path::new(p), 75);
        assert_eq!(of("/home/u/a.JPEG"), Some(Still::Jpg(75)));
        assert_eq!(of("/home/u/a.dib"), Some(Still::Bmp));
        assert!(matches!(of("/home/u/a.jxl"), Some(Still::Jxl(_))));
        assert_eq!(of("/home/u/a.gif"), None);
        assert_eq!(of("/home/u/a"), None);
    }

    #[test]
    fn save_as_adds_the_types_extension_only_when_missing() {
        let p = PathBuf::from("/home/u/Pictures/cat");
        assert_eq!(
            with_ext(p.clone(), &Still::Jpg(90)),
            PathBuf::from("/home/u/Pictures/cat.jpg")
        );
        assert_eq!(
            with_ext(p, &types(90)[2]),
            PathBuf::from("/home/u/Pictures/cat.jxl")
        );
        let png = PathBuf::from("/home/u/Pictures/cat.PNG");
        assert_eq!(with_ext(png.clone(), &Still::Bmp), png);
    }

    #[test]
    fn every_extension_save_as_writes_is_named_by_its_files_of_type_row() {
        for (ext, row) in [("png", 0), ("jpg", 1), ("jpeg", 1), ("jpe", 1), ("jxl", 2)]
            .into_iter()
            .chain([("bmp", 3), ("dib", 3)])
        {
            let label = &filters()[row];
            let pattern = filedlg::type_pattern(label).unwrap();
            assert!(
                filedlg::pattern_keeps(pattern, &format!("a.{ext}")),
                "{label} names .{ext}"
            );
        }
    }

    #[test]
    fn a_picture_named_like_an_address_saves_beside_itself_under_any_type() {
        use crate::filedlg::{Host, Resolved};
        use reprisekit::controls::filedlg::{DlgMode, Event, Fields};
        use reprisekit::controls::form::Key;
        use reprisekit::selection::Mods;
        let t = tempfile::tempdir().unwrap();
        let r = Rect::new(0, 0, filedlg::CLIENT.0, filedlg::CLIENT.1);
        for (opened, down, saved) in [
            (r"\\nas\public\x.gif", 0, r"\\nas\public\x.png"),
            (r"\\nas\public\x.gif", 1, r"\\nas\public\x.jpg"),
            (r"\\nas\public\x.png", 1, r"\\nas\public\x.jpg"),
        ] {
            let mut dlg = FileDlg::new(
                Fields {
                    title: "Save As".into(),
                    accept_label: "Save".into(),
                    mode: DlgMode::Save,
                    multiple: false,
                    filters: filters(),
                },
                vec![],
            );
            start_on(&mut dlg, &t.path().join(opened), 90);
            dlg.key(r, Key::Tab { back: false }, None, Mods::default());
            for _ in 0..down {
                dlg.key(r, Key::Down, None, Mods::default());
            }
            let mut host = Host::default();
            host.folder = Some(host.folders.id(t.path()));
            let Event::Accept(names) = dlg.key(r, Key::Enter, None, Mods::default()) else {
                panic!("Enter saves {saved}");
            };
            let Ok((Resolved::File(path), _)) = host.resolve_accepted(&dlg, &names[0]) else {
                panic!("{saved} is a file name");
            };
            assert_eq!(path, t.path().join(saved));
        }
    }

    #[test]
    fn picking_png_for_a_dib_renames_it_and_writes_a_png() {
        use reprisekit::controls::filedlg::{DlgMode, Fields};
        use reprisekit::controls::form::Key;
        use reprisekit::selection::Mods;
        let mut dlg = FileDlg::new(
            Fields {
                title: "Save As".into(),
                accept_label: "Save".into(),
                mode: DlgMode::Save,
                multiple: false,
                filters: filters(),
            },
            vec![],
        );
        dlg.set_file_name("scan.dib");
        assert_eq!(dlg.filter(), 3, "a .dib name picks Bitmap");
        let r = Rect::new(0, 0, filedlg::CLIENT.0, filedlg::CLIENT.1);
        dlg.key(r, Key::Tab { back: false }, None, Mods::default());
        for _ in 0..3 {
            dlg.key(r, Key::Up, None, Mods::default());
        }
        assert_eq!((dlg.filter(), dlg.file_name()), (0, "scan.png"));
        let (path, how) = picked(Some(&dlg), PathBuf::from("/home/u/scan.png"), 90);
        assert_eq!(
            (path, how),
            (PathBuf::from("/home/u/scan.png"), types(90)[0])
        );
    }

    #[test]
    fn a_panicking_worker_wakes_the_loop_and_ends_as_a_failure() {
        use smithay_client_toolkit::reexports::calloop::{EventLoop, ping::make_ping};
        let (ping, source) = make_ping().unwrap();
        let mut events: EventLoop<bool> = EventLoop::try_new().unwrap();
        let woken = |_: (), _: &mut (), woke: &mut bool| *woke = true;
        events.handle().insert_source(source, woken).unwrap();
        let waker = Waker(std::sync::Arc::new(ping));
        let w = Worker::<()>::spawn("test-encode", waker, || panic!("the codec broke")).unwrap();
        let mut woke = false;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !woke && std::time::Instant::now() < until {
            events
                .dispatch(Some(std::time::Duration::from_secs(1)), &mut woke)
                .unwrap();
        }
        assert!(woke, "the worker's end wakes the loop");
        assert_eq!(
            w.ended(),
            Some(Err(
                "The picture stopped encoding before it was done.".into()
            ))
        );
    }
}
