//! A print job's PDF written to a file without a name under `$XDG_CACHE_HOME/reprise/print` as
//! its pages are drawn, so a long job holds no page in memory once it is written. The file is
//! gone when its handle closes.

use super::doc::{Laid, Missed};
use super::pdf;
use reprisekit::controls::printdlg::Range;
use std::cell::Cell;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// `laid`'s pages in `range` drawn one at a time into a PDF written to `out`, and what printed
/// blank or was left out. The first failed write ends the drawing.
pub fn spool<W: Write>(laid: &Laid, range: Range, out: W) -> io::Result<(W, Missed)> {
    let mut pdf = pdf::Writer::to(out);
    let copies = laid.copy(range, &mut pdf);
    let failed = Cell::new(pdf.failed());
    let missed = laid.render(
        range,
        &copies,
        || !failed.get(),
        |p| {
            let shown = pdf.page(&p);
            failed.set(pdf.failed());
            shown
        },
    );
    Ok((pdf.finish()?, missed))
}

/// [`spool`] into a new file of its own, which reads from where the writing ended.
pub fn to_file(laid: &Laid, range: Range) -> io::Result<(File, Missed)> {
    let dir = reprisexdg::cache_home()
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?
        .join("reprise/print");
    let (out, missed) = spool(laid, range, BufWriter::new(unnamed_in(&dir)?))?;
    Ok((
        out.into_inner().map_err(io::IntoInnerError::into_error)?,
        missed,
    ))
}

/// A new file in `dir` (made if missing, and left only this user's) that no name reaches:
/// unnamed where the file system has `O_TMPFILE`, else made under a fresh name and unlinked at
/// once.
fn unnamed_in(dir: &Path) -> io::Result<File> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let open = |flags, path: &Path| {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(flags == 0)
            .mode(0o600)
            .custom_flags(flags | libc::O_NOFOLLOW)
            .open(path)
    };
    match open(libc::O_TMPFILE, dir) {
        Err(e) if matches!(e.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EISDIR)) => {}
        opened => return opened,
    }
    loop {
        let path = dir.join(format!(".job-{:016x}", fresh_tag()));
        match open(0, &path) {
            Ok(f) => {
                std::fs::remove_file(&path)?;
                return Ok(f);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

fn fresh_tag() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // RandomState keys are OS-random per thread and step on every call.
    std::hash::RandomState::new().build_hasher().finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::print::{Doc, PageDrawer};
    use reprisekit::controls::pagesetup::{PAPERS, PageSetup};
    use reprisekit::raster::Canvas;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// A sink that keeps nothing and counts the bytes it is given.
    struct Counted(Arc<AtomicUsize>);

    impl Write for Counted {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.fetch_add(b.len(), Ordering::Relaxed);
            Ok(b.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Pixels a deflate cannot shrink.
    fn noise(w: u32, h: u32) -> Canvas {
        let mut c = Canvas::new(w, h);
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        for p in &mut c.pixels {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *p = 0xFF00_0000 | (x as u32 & 0xFF_FFFF);
        }
        c
    }

    #[test]
    fn twenty_raster_pages_leave_the_writer_as_each_next_one_is_drawn() {
        const PAGES: usize = 20;
        let written = Arc::new(AtomicUsize::new(0));
        let (seen, at_draw) = (written.clone(), Arc::new(Mutex::new(Vec::new())));
        let log = at_draw.clone();
        let draw: PageDrawer = Arc::new(move |_, (w, h)| {
            log.lock()
                .unwrap()
                .push((seen.load(Ordering::Relaxed), w * h * 3));
            Some(noise(w, h))
        });
        let one_inch = vec![(72.0, 72.0); PAGES];
        let laid = Laid::new(
            Doc::Pages {
                sizes: one_inch,
                draw,
                copy: None,
                protected: false,
            },
            PageSetup::on(&PAPERS[4]),
            "noise.pdf",
        );
        let (_, missed) = spool(&laid, Range::All, Counted(written.clone())).unwrap();
        assert!(missed.blank.is_empty());
        let at_draw = at_draw.lock().unwrap();
        assert_eq!(at_draw.len(), PAGES);
        let mut before = 0;
        for (i, &(bytes, raw)) in at_draw.iter().enumerate() {
            assert!(
                bytes >= before,
                "page {i} drawn with {bytes} bytes written, the {i} pages before it are {before}"
            );
            before += raw as usize;
        }
        assert!(written.load(Ordering::Relaxed) >= before);
    }

    /// A sink that takes `room` bytes and fails every write after.
    struct Full {
        room: usize,
    }

    impl Write for Full {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            match self.room {
                0 => Err(io::ErrorKind::StorageFull.into()),
                room => {
                    let n = b.len().min(room);
                    self.room -= n;
                    Ok(n)
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_write_draws_no_further_page_and_fails_the_job() {
        let draws = Arc::new(AtomicUsize::new(0));
        let counted = draws.clone();
        let draw: PageDrawer = Arc::new(move |_, (w, h)| {
            counted.fetch_add(1, Ordering::Relaxed);
            Some(noise(w, h))
        });
        let laid = Laid::new(
            Doc::Pages {
                sizes: vec![(72.0, 72.0); 20],
                draw,
                copy: None,
                protected: false,
            },
            PageSetup::on(&PAPERS[4]),
            "noise.pdf",
        );
        let Err(err) = spool(&laid, Range::All, Full { room: 1000 }) else {
            panic!("a job its sink refuses fails");
        };
        assert_eq!(err.kind(), io::ErrorKind::StorageFull);
        assert_eq!(draws.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_spool_file_leaves_no_name_in_a_folder_only_its_user_enters() {
        let dir = tempfile::tempdir().unwrap();
        let spool_dir = dir.path().join("reprise/print");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(&spool_dir)
            .unwrap();
        let mut f = unnamed_in(&spool_dir).unwrap();
        f.write_all(b"%PDF-1.5").unwrap();
        let mode = std::fs::metadata(&spool_dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert_eq!(std::fs::read_dir(&spool_dir).unwrap().count(), 0);
    }
}
