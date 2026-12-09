//! Each folder window answers on the session bus for the place it shows, so a start naming that
//! place raises the window instead of opening another ([`reprisebus::instance::claim_shown`]).
//! A folder's name is keyed by its real path: a symlink to it and a trailing slash name the
//! same window. Compressed folders and unmounted devices answer for nothing.

use crate::place::Place;
use reprisebus::instance::{Handoff, Requests, Shown, claim_shown};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// How long a start waits for the window showing its place to take the start.
const HANDOFF_WAIT: Duration = Duration::from_secs(2);
/// How long a folder's real path may take to read, as its mount may be dead, before the path as
/// given stands in.
const RESOLVE_WAIT: Duration = Duration::from_millis(300);

/// The bus name a window showing `place` answers for.
pub(crate) fn name(place: &Place) -> Option<String> {
    name_with(place, resolve)
}

fn name_with(place: &Place, resolve: impl FnOnce(PathBuf) -> PathBuf) -> Option<String> {
    let key = match place {
        Place::Computer => b"computer".to_vec(),
        Place::RecycleBin => b"bin".to_vec(),
        Place::Network(uri) => [&b"net:"[..], uri.as_bytes()].concat(),
        Place::Archive(..) | Place::Device { .. } => return None,
        Place::Folder(_) | Place::Desktop | Place::Documents | Place::Home => {
            let dir = resolve(place.path()?);
            [&b"dir:"[..], dir.as_os_str().as_bytes()].concat()
        }
    };
    Some(format!("org.reprise.Explorer.Shown.P{:016x}", fnv1a(&key)))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Whether a resolve's thread is still out, blocked on a dead mount past [`RESOLVE_WAIT`].
static RESOLVING: AtomicBool = AtomicBool::new(false);

/// `p` with its symlinks resolved, read on a thread of its own; `p` tidied of `.` and trailing
/// slashes when that fails or takes over [`RESOLVE_WAIT`], or while an earlier read is still out,
/// so a dead mount holds at most one thread.
fn resolve(p: PathBuf) -> PathBuf {
    let tidy: PathBuf = p.components().collect();
    if RESOLVING.swap(true, Ordering::AcqRel) {
        return tidy;
    }
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new()
        .name("shown-path".into())
        .spawn(move || {
            let real = std::fs::canonicalize(&p);
            RESOLVING.store(false, Ordering::Release);
            drop(tx.send(real));
        });
    if spawned.is_err() {
        RESOLVING.store(false, Ordering::Release);
        return tidy;
    }
    (rx.recv_timeout(RESOLVE_WAIT).ok())
        .and_then(Result::ok)
        .unwrap_or(tidy)
}

/// The process's folder window on the bus: one per process.
struct Window {
    link: Mutex<Link>,
    /// The places the window moves to, None once it has gone, for the `shown` thread: a move
    /// resolves a path and waits on the bus.
    names: Sender<Option<Place>>,
}

/// What the loop and the `shown` thread hand each other, whichever comes first.
#[derive(Default)]
struct Link {
    /// The claim's requests, once the `shown` thread has them.
    requests: Option<Requests>,
    waker: Option<repriseapp::Waker>,
    gone: bool,
    /// The place last sent to the `shown` thread.
    shows: Option<Place>,
}

impl Link {
    fn wake(&self) {
        if let (Some(requests), Some(waker)) = (&self.requests, &self.waker) {
            let waker = waker.clone();
            requests.wake_with(move || waker.wake());
        }
    }
}

static WINDOW: OnceLock<Window> = OnceLock::new();

/// Answers for `place` on the bus for this process's window. With `raise`, a window that shows
/// `place` already takes the start: false then, and the process ends. Without, the claim runs on
/// the `shown` thread, so the window maps without waiting on the bus.
pub(crate) fn claim(place: &Place, raise: bool) -> bool {
    let claimed = match raise {
        true => match claim_shown(name(place).as_deref(), true, HANDOFF_WAIT) {
            Shown::Handed => return false,
            shown => Some(shown),
        },
        false => None,
    };
    let (names, moves) = channel::<Option<Place>>();
    let window = WINDOW.get_or_init(|| Window {
        link: Mutex::default(),
        names,
    });
    lock(&window.link).shows = Some(place.clone());
    let place = place.clone();
    let spawned = std::thread::Builder::new()
        .name("shown".into())
        .spawn(move || {
            let shown = claimed
                .unwrap_or_else(|| claim_shown(name(&place).as_deref(), false, HANDOFF_WAIT));
            let Shown::First(requests, mut showing) = shown else {
                return;
            };
            {
                let mut link = lock(&window.link);
                if link.gone {
                    requests.gone();
                }
                link.requests = Some(requests);
                link.wake();
            }
            let mut shows = Some(place);
            while let Ok(next) = moves.recv() {
                let next = moves.try_iter().last().unwrap_or(next);
                if same_name(&next, &shows) {
                    continue;
                }
                // Let go first, so no start for the old place reaches a window that left it.
                showing.show(None);
                shows = next;
                let Some(place) = &shows else {
                    return;
                };
                showing.show(name(place).as_deref());
            }
        });
    if let Err(e) = spawned {
        log::warn!("no thread to follow the window's place on the bus: {e}");
    }
    true
}

/// Whether a move from `b` to `a` keeps the window's name: the same place, or two of one folder
/// (Home and the folder it is).
fn same_name(a: &Option<Place>, b: &Option<Place>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b || a.path().is_some_and(|p| Some(p) == b.path()),
        _ => a == b,
    }
}

/// Wake the loop on each later start that names the window's place.
pub(crate) fn wake_with(waker: &repriseapp::Waker) {
    if let Some(w) = WINDOW.get() {
        let mut link = lock(&w.link);
        link.waker = Some(waker.clone());
        link.wake();
    }
}

/// The handoff of the last later start that named the window's place, to raise it with.
pub(crate) fn asked() -> Option<Handoff> {
    let link = lock(&WINDOW.get()?.link);
    let requests = link.requests.as_ref().filter(|_| !link.gone)?;
    std::iter::from_fn(|| requests.next())
        .last()
        .map(|r| r.handoff)
}

/// The window shows `place` now, or is reading it to show it: a start for the place it leaves
/// opens a window of its own from here on.
pub(crate) fn moved(place: &Place) {
    let Some(w) = WINDOW.get() else {
        return;
    };
    let mut link = lock(&w.link);
    if !link.gone && link.shows.as_ref() != Some(place) {
        link.shows = Some(place.clone());
        let _ = w.names.send(Some(place.clone()));
    }
}

/// The window has closed, though the process may run on to finish its work: a start naming its
/// place opens a window of its own. Starts already asked wait out the owner's wait unanswered.
pub(crate) fn gone() {
    let Some(w) = WINDOW.get() else {
        return;
    };
    let mut link = lock(&w.link);
    if std::mem::replace(&mut link.gone, true) {
        return;
    }
    if let Some(requests) = &link.requests {
        requests.gone();
    }
    let _ = w.names.send(None);
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_folder_is_named_by_its_real_path() {
        let real = |p: PathBuf| match p.as_path() == Path::new("/home/u/link") {
            true => PathBuf::from("/srv/data"),
            false => p,
        };
        let named = |p: &str| name_with(&Place::Folder(p.into()), real);
        assert_eq!(named("/home/u/link"), named("/srv/data"));
        assert_ne!(named("/home/u/link"), named("/home/u"));
        let tidy = |p: &str| name_with(&Place::Folder(p.into()), resolve);
        assert_eq!(tidy("/nowhere/at/all/"), tidy("/nowhere/./at/all"));
    }

    #[test]
    fn a_move_between_two_places_of_one_folder_keeps_the_name() {
        let home = Place::Home.path().expect("a home");
        assert!(same_name(&Some(Place::Home), &Some(Place::Folder(home))));
        assert!(!same_name(&Some(Place::Home), &Some(Place::Computer)));
        assert!(!same_name(&None, &Some(Place::Computer)));
        assert!(same_name(&Some(Place::Computer), &Some(Place::Computer)));
    }

    #[test]
    fn special_places_have_names_of_their_own_and_compressed_folders_none() {
        let named = |p: &Place| name_with(p, |p| p);
        let names = [Place::Computer, Place::RecycleBin, Place::network()].map(|p| named(&p));
        assert!(names.iter().all(Option::is_some));
        assert_ne!(names[0], names[1]);
        assert_ne!(names[1], names[2]);
        let zip = Place::Archive("/home/u/a.zip".into(), PathBuf::new());
        assert_eq!(named(&zip), None);
        let name = named(&Place::Folder("/".into())).expect("a folder is named");
        assert!(name.starts_with("org.reprise.Explorer.Shown.P"));
        assert_eq!(name.len(), "org.reprise.Explorer.Shown.P".len() + 16);
    }
}
