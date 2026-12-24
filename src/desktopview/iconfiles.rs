//! The picture files the desktop's icons wear, read on threads of their own: one on a drive that
//! answers late costs only its own picture, which draws once it lands.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reprisekit::icontheme::{IconCache, decode_file};
use reprisekit::raster::Canvas;
use smithay::reexports::calloop::channel::Sender;

use crate::{compositor::State, desktop::DesktopEntry, fsjobs::OnLoop, mutex::lock};

use super::DesktopView;

/// Each with its size in device pixels, None for a file that is no picture.
pub(super) type FileArt = Vec<(String, i32, Option<Canvas>)>;

/// That one scan starts.
const READERS: usize = 8;

/// Without a file read for this long, another thread takes up the files left.
const READER_STUCK: Duration = Duration::from_millis(100);

type Decode = fn(&Path, i32) -> Option<Canvas>;

pub(super) struct IconReads {
    /// A scan's, for its files.
    wait: Duration,
    decode: Decode,
    files: Mutex<Files>,
    landed: Condvar,
}

#[derive(Default)]
struct Files {
    /// The last scan's sizes.
    pxs: Vec<i32>,
    left: VecDeque<String>,
    /// One on a mount that does not answer stays, and no second read of it starts.
    reading: BTreeSet<String>,
    /// What a scan still waits for; empty once it went on.
    wanted: BTreeSet<String>,
    /// Read, for the scan or the loop to take.
    art: FileArt,
}

impl Default for IconReads {
    fn default() -> Self {
        IconReads::new(reprisefs::listing::LINK_WAIT, |file, px| {
            decode_file(file, px, 1)
        })
    }
}

impl IconReads {
    pub(super) fn new(wait: Duration, decode: Decode) -> IconReads {
        IconReads {
            wait,
            decode,
            files: Mutex::default(),
            landed: Condvar::new(),
        }
    }

    /// The icon files `entries` wear (a folder's or a launcher's `Icon=/...`), each decoded at
    /// `pxs`. One without an answer yet is left out and goes to the loop through `late`.
    pub(super) fn read(
        self: &Arc<Self>,
        entries: &[DesktopEntry],
        pxs: &[i32],
        late: Option<&Sender<OnLoop>>,
    ) -> FileArt {
        let worn: BTreeSet<String> = (entries.iter())
            .filter(|e| e.icon.starts_with('/'))
            .map(|e| e.icon.clone())
            .collect();
        let mut files = lock(&self.files);
        files.pxs = pxs.to_vec();
        files.wanted = worn.difference(&files.reading).cloned().collect();
        files.left = files.wanted.iter().cloned().collect();
        let until = Instant::now() + self.wait;
        let (mut readers, mut stuck) = (0, true);
        while !files.wanted.is_empty() {
            let left = until.saturating_duration_since(Instant::now());
            let unread = files.wanted.len();
            if left.is_zero() {
                log::warn!(
                    "desktop: {unread} icon files did not answer in {:?}",
                    self.wait
                );
                break;
            }
            if stuck && readers < READERS && !files.left.is_empty() {
                let (reads, late) = (Arc::clone(self), late.cloned());
                let reader = std::thread::Builder::new().name("desktop icons".into());
                match reader.spawn(move || reads.read_left(late.as_ref())) {
                    Ok(_) => readers += 1,
                    Err(e) => log::warn!("desktop: no thread for icon files: {e}"),
                }
            }
            let quiet = (self.landed)
                .wait_timeout_while(files, READER_STUCK.min(left), |f| f.wanted.len() == unread)
                .unwrap_or_else(PoisonError::into_inner);
            (files, stuck) = (quiet.0, quiet.1.timed_out());
        }
        files.wanted.clear();
        std::mem::take(&mut files.art)
    }

    fn read_left(self: &Arc<Self>, late: Option<&Sender<OnLoop>>) {
        loop {
            let (file, pxs) = {
                let mut files = lock(&self.files);
                let Some(file) = files.left.pop_front() else {
                    return;
                };
                files.reading.insert(file.clone());
                (file, files.pxs.clone())
            };
            let decode = |&px: &i32| {
                let art = crate::icon::guarded(&file, px, || (self.decode)(Path::new(&file), px));
                (file.clone(), px, art)
            };
            let art: FileArt = pxs.iter().map(decode).collect();
            let mut files = lock(&self.files);
            files.reading.remove(&file);
            // A scan since then asks for other sizes and left the file to this reader.
            if files.pxs != pxs {
                files.left.push_front(file);
                continue;
            }
            let told = !files.art.is_empty();
            files.art.extend(art);
            if files.wanted.remove(&file) {
                self.landed.notify_one();
            } else if let Some(late) = late.filter(|_| !told) {
                let reads = Arc::clone(self);
                let _ = late.send(Box::new(move |state| state.desktop_files_landed(&reads)));
            }
        }
    }
}

/// The cells that show an older picture of one of `art`'s files draw again.
pub(super) fn put(view: &mut DesktopView, icons: &mut IconCache, art: FileArt) {
    let changed: BTreeSet<&str> = (art.iter())
        .filter(|(file, px, new)| {
            (icons.file_put(file, *px)).is_some_and(|old| old.as_deref() != new.as_ref())
        })
        .map(|(file, ..)| file.as_str())
        .collect();
    for cell in &mut view.drawn {
        if (cell.as_ref()).is_some_and(|key| changed.contains(key.icon.as_ref())) {
            *cell = None;
        }
    }
    icons.put_files(art);
}

impl State {
    fn desktop_files_landed(&mut self, reads: &IconReads) {
        let art = std::mem::take(&mut lock(&reads.files).art);
        let State {
            desktop: Some(view),
            icons,
            ..
        } = self
        else {
            return;
        };
        if !art.is_empty() {
            put(view, icons, art);
            self.relayout_desktop();
        }
    }
}
