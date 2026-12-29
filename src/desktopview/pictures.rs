//! A picture or a video wears its thumbnail, an AppImage the icon inside it, and a folder whose
//! `.directory` names a picture ([`reprisefs::meta::folder_look`]) wears that, standing in a drawn
//! folder. The compositor never opens such a file: the thumbnail helper ([`reprisefs::thumbpipe`])
//! does, on a job thread that waits [`ANSWER_WITHIN`] for each answer. An entry shows its icon, or
//! the old picture of one saved over in place, until the new one lands.

use std::collections::HashMap;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use reprisefs::{thumbnailers, thumbpipe};
use reprisekit::controls::shellview;
use reprisekit::raster::Canvas;

use crate::{
    compositor::State,
    desktop::{ICON_PX, IconPicture},
};

/// How long the helper may take over one picture before it is killed: its open and read (3 s
/// each), a slot wait, jail probe and jailed run ([`thumbnailers::DEADLINE`] each), a decode.
const ANSWER_WITHIN: Duration = Duration::from_secs(10 + 3 * thumbnailers::DEADLINE.as_secs());

/// How soon a picture without a stamp that gave none (a dead mount) is asked for again by a later
/// read of the desktop. One with a stamp waits for a new one.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// What a picture looked like at an icon size, `None` once the helper gave none.
struct Worn {
    stamp: Option<crate::desktop::PictureStamp>,
    canvas: Option<Arc<Canvas>>,
    at: Instant,
    /// Unique per landing, so a cell redraws when its picture changes.
    serial: u64,
}

/// What the desktop's icons wear, by picture path, [`IconPicture::whole`] and icon size (one per
/// output scale), and the round fetching more.
#[derive(Default)]
pub(crate) struct Pictures {
    worn: HashMap<PathBuf, HashMap<(bool, i32), Worn>>,
    /// The round running: its icon size and its stop flag.
    round: Option<(i32, Arc<AtomicBool>)>,
    serial: u64,
    /// A layout runs at the end of this turn of the loop, for all that land in it.
    layout_due: bool,
}

impl Pictures {
    /// `picture` at `px` device pixels and its landing's serial, once it has landed.
    pub(crate) fn shown(&self, picture: &IconPicture, px: i32) -> Option<(u64, Arc<Canvas>)> {
        let w = self.worn_at(picture, px)?;
        Some((w.serial, w.canvas.clone()?))
    }

    /// Those to ask for at `px`: new at that size or with a new stamp, then those that
    /// [`RETRY_AFTER`] gives another try, oldest first. Forgets what `named` lacks.
    fn wanted<'a>(
        &mut self,
        named: impl IntoIterator<Item = &'a IconPicture>,
        px: i32,
        now: Instant,
    ) -> Vec<IconPicture> {
        let named: HashMap<(&PathBuf, bool), &IconPicture> =
            named.into_iter().map(|p| ((&p.path, p.whole), p)).collect();
        self.worn.retain(|p, looks| {
            looks.retain(|&(whole, _), _| named.contains_key(&(p, whole)));
            !looks.is_empty()
        });
        let mut want: Vec<IconPicture> = (named.into_values())
            .filter(|p| {
                self.worn_at(p, px).is_none_or(|w| {
                    let again = p.stamp.is_none() && now.duration_since(w.at) >= RETRY_AFTER;
                    w.stamp != p.stamp || (w.canvas.is_none() && again)
                })
            })
            .cloned()
            .collect();
        let gave_none = |p: &IconPicture| {
            (self.worn_at(p, px)).filter(|w| w.stamp == p.stamp && w.canvas.is_none()).map(|w| w.at)
        };
        want.sort_by_cached_key(|p| (gave_none(p), p.path.clone()));
        want
    }

    fn land(&mut self, picture: IconPicture, px: i32, canvas: Option<Canvas>, now: Instant) {
        self.serial += 1;
        let worn = Worn {
            stamp: picture.stamp,
            canvas: canvas.map(Arc::new),
            at: now,
            serial: self.serial,
        };
        self.worn.entry(picture.path).or_default().insert((picture.whole, px), worn);
    }

    /// Forgets the pictures worn at a size no output draws at now (`pxs`).
    fn keep_sizes(&mut self, pxs: &[i32]) {
        self.worn.retain(|_, looks| {
            looks.retain(|(_, px), _| pxs.contains(px));
            !looks.is_empty()
        });
    }

    fn worn_at(&self, picture: &IconPicture, px: i32) -> Option<&Worn> {
        self.worn.get(&picture.path)?.get(&(picture.whole, px))
    }
}

/// `thumb` as an icon wears it ([`IconPicture::whole`]), in the `ICON_PX` square at `scale`, in
/// device pixels.
pub(crate) fn icon_of(thumb: thumbpipe::Thumb, whole: bool, scale: i32) -> Canvas {
    let dims = thumb.dims.unwrap_or((thumb.width, thumb.height));
    let thumb = Canvas::from_pixels(thumb.width, thumb.height, thumb.pixels);
    let draw = if whole { shellview::tile_thumb } else { shellview::folder_thumb };
    draw(&thumb, dims, ICON_PX as u32, scale).at_scale(1)
}

impl State {
    /// One size a round and one round at a time: a size no output draws at any more stops it, and
    /// the next starts when it ends.
    pub(crate) fn ask_desktop_pictures(&mut self) {
        let pxs = self.desk_icon_sizes();
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        // With no output in the layout the pictures wait for one to return.
        if pxs.is_empty() {
            return;
        }
        view.pictures.keep_sizes(&pxs);
        if let Some((at, stop)) = &view.pictures.round {
            if !pxs.contains(at) {
                stop.store(true, Ordering::Release);
            }
            return;
        }
        let now = Instant::now();
        let asked = pxs.iter().find_map(|&px| {
            let named = view.entries.iter().filter_map(|e| e.picture.as_ref());
            let want = view.pictures.wanted(named, px, now);
            (!want.is_empty()).then_some((px, want))
        });
        // Without the loop's channel no picture could land.
        let (Some((px, want)), Some(to_loop)) = (asked, self.fsjobs.sender()) else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        view.pictures.round = Some((px, stop.clone()));
        let scale = px / ICON_PX;
        // The job opens no file itself, so it never waits behind file jobs stuck on a mount.
        self.spawn_job(move || {
            let paths: Vec<PathBuf> = want.iter().map(|p| p.path.clone()).collect();
            let mut want = want.into_iter();
            fetch(helper_command, &paths, px as u32, &stop, ANSWER_WITHIN, |path, thumb| {
                let Some(picture) = want.find(|p| p.path == path) else {
                    return;
                };
                let canvas = thumb.map(|t| icon_of(t, picture.whole, scale));
                let _ = to_loop.send(Box::new(move |state: &mut State| {
                    state.desktop_picture_landed(picture, px, canvas)
                }));
            });
            Box::new(|state: &mut State| {
                if let Some(view) = state.desktop.as_mut() {
                    view.pictures.round = None;
                }
                state.ask_desktop_pictures();
            })
        });
    }

    fn desktop_picture_landed(&mut self, picture: IconPicture, px: i32, canvas: Option<Canvas>) {
        let Some(view) = self.desktop.as_mut() else {
            return;
        };
        // Thumbnails were turned off or the file went, so the round ends; the next asks for the rest.
        if let Some((_, stop)) = &view.pictures.round
            && !(view.entries.iter().filter_map(|e| e.picture.as_ref()))
                .any(|p| p.path == picture.path)
        {
            stop.store(true, Ordering::Release);
        }
        let shows = canvas.is_some();
        view.pictures.land(picture, px, canvas, Instant::now());
        if shows && !std::mem::replace(&mut view.pictures.layout_due, true) {
            self.handle.insert_idle(|state| {
                if let Some(view) = state.desktop.as_mut() {
                    view.pictures.layout_due = false;
                }
                state.relayout_desktop();
            });
        }
    }
}

/// Helper failures in a row (a crash, a garbled answer, none in time) that end a round.
const GIVE_UP: u32 = 3;

/// Hands each path's answer to `each` in order: `None` for none, or for a helper that failed or
/// took over `within`, which is killed. Past [`GIVE_UP`] failures in a row, or once `stop` is set,
/// the rest are not asked; a helper that cannot start gives none for all.
fn fetch(
    command: impl Fn() -> Command,
    paths: &[PathBuf],
    edge: u32,
    stop: &AtomicBool,
    within: Duration,
    mut each: impl FnMut(PathBuf, Option<thumbpipe::Thumb>),
) {
    let edge = reprisefs::thumbnails::edge_for(edge);
    let (mut helper, mut failures) = (None, 0);
    for (i, path) in paths.iter().enumerate() {
        if failures >= GIVE_UP || stop.load(Ordering::Acquire) {
            break;
        }
        if helper.is_none() {
            match Helper::start(command()) {
                Ok(h) => helper = Some(h),
                Err(e) => {
                    log::warn!("desktop pictures: cannot start {}: {e}", thumbpipe::PROGRAM);
                    for p in &paths[i..] {
                        each(p.clone(), None);
                    }
                    return;
                }
            }
        }
        let Some(h) = helper.as_mut() else {
            continue;
        };
        match h.ask(path, edge, within) {
            Ok(thumb) => {
                failures = 0;
                each(path.clone(), thumb);
            }
            // A path the pipe cannot carry (a NUL in it) was never sent.
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => each(path.clone(), None),
            Err(e) => {
                log::warn!("desktop pictures: the helper failed on {}: {e}", path.display());
                if let Some(h) = helper.take() {
                    h.stop(true);
                }
                failures += 1;
                each(path.clone(), None);
            }
        }
    }
    if let Some(h) = helper {
        h.stop(false);
    }
}

fn helper_command() -> Command {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new(thumbpipe::PROGRAM);
    c.arg(thumbpipe::FLAG);
    crate::spawn::detach(&mut c);
    // SAFETY: the closure runs between fork and exec and only calls setpriority, a system call
    // that does not allocate.
    unsafe {
        c.pre_exec(|| {
            // Decoding gives way to the compositor; failing to lower it is harmless.
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            Ok(())
        });
    }
    c
}

struct Helper {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<Deadline>,
}

impl Helper {
    fn start(mut c: Command) -> io::Result<Helper> {
        c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            reap(child);
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        let stdout = Deadline { out: stdout, until: Instant::now() };
        Ok(Helper { child, stdin, stdout: BufReader::new(stdout) })
    }

    /// `path`'s thumbnail, failing with `TimedOut` when the answer takes longer than `within`.
    fn ask(
        &mut self,
        path: &Path,
        edge: u32,
        within: Duration,
    ) -> io::Result<Option<thumbpipe::Thumb>> {
        thumbpipe::write_request(&mut self.stdin, path, edge)?;
        self.stdout.get_mut().until = Instant::now() + within;
        thumbpipe::read_reply(&mut self.stdout, edge)
    }

    /// Closes the helper's stdin, which ends it between pictures, `kill` also SIGKILLs it, and a
    /// thread of its own waits for it: one blocked on a dead mount may outlive SIGKILL a while.
    fn stop(self, kill: bool) {
        let Helper { mut child, stdin, .. } = self;
        drop(stdin);
        if kill {
            let _ = child.kill();
        }
        reap(child);
    }
}

fn reap(mut child: Child) {
    reprisebus::thread::start("desktop-pictures-reap", move || child.wait());
}

/// The helper's stdout: a read waiting past `until` fails with `TimedOut`.
struct Deadline {
    out: ChildStdout,
    until: Instant,
}

impl Read for Deadline {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        match reprisebus::ready(&self.out, libc::POLLIN, Some(left))? {
            0 => Err(io::ErrorKind::TimedOut.into()),
            _ => self.out.read(buf),
        }
    }
}

#[cfg(test)]
mod tests;
