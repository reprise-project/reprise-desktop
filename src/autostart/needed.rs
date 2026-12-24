//! The helpers that start only once there is something for them: Bluetooth an adapter, Power a
//! battery (or `[power] always_show_icon`), Printers a printer. The login leaves the others in
//! [`Helpers::waiting`], and udev, a change in cupsd's folder or a config reload starts them; from
//! then on they are helpers like any other. cupsd is never asked, since its socket would start it.
//!
//! Welcome and Sticky Notes start only at a login that has something for them ([`with_work`]).

use super::{Helpers, restart};
use crate::compositor::State;
use crate::dirwatch::{DirWatch, Want};
use inotify::WatchMask;
use reprisefs::autostart::Entry;
use reprisexdg::worker::{WAIT, Worker};
use smithay::reexports::{
    calloop::{Interest, Mode, PostAction, generic::Generic},
    udev::{EventType, MonitorBuilder},
};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::fd::BorrowedFd;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    Adapter,
    Battery,
    Printer,
}

impl Need {
    /// None starts at login: any other program, and an entry the user wrote in a helper's place.
    fn of(e: &Entry) -> Option<Need> {
        if e.user && !e.stand_in {
            return None;
        }
        match e.id.as_str() {
            "reprise-bluetooth" => Some(Need::Adapter),
            "reprise-power" => Some(Need::Battery),
            "reprise-printers" => Some(Need::Printer),
            _ => None,
        }
    }

    /// `power_icon`: `[power] always_show_icon`, which wants the icon without a battery too.
    fn met(self, root: &Path, power_icon: bool) -> bool {
        match self {
            Need::Adapter => names(&root.join("sys/class/bluetooth"))
                .iter()
                .any(|n| is_adapter(n)),
            Need::Battery if power_icon => true,
            Need::Battery => {
                let class = root.join("sys/class/power_supply");
                let read = |name: &str, file| std::fs::read_to_string(class.join(name).join(file));
                names(&class).iter().any(|n| {
                    let kind = read(n, "type").unwrap_or_default();
                    is_battery(&kind, read(n, "scope").ok().as_deref())
                })
            }
            Need::Printer => {
                let elsewhere = std::env::var_os("CUPS_SERVER").is_some();
                CUPS.iter().any(|dir| {
                    let cups = root.join(dir);
                    let saved = match std::fs::metadata(cups.join("printers.conf")) {
                        Ok(m) => m.len(),
                        Err(e) if e.kind() == ErrorKind::PermissionDenied => u64::MAX,
                        Err(_) => 0,
                    };
                    has_printer(saved, &names(&cups.join("ppd")), elsewhere)
                })
            }
        }
    }
}

/// Whether `name` in `/sys/class/bluetooth` is an adapter; a connection is `hci0:256`.
fn is_adapter(name: &str) -> bool {
    name.starts_with("hci") && !name.contains(':')
}

/// The battery of a mouse or headset has the scope `Device`.
fn is_battery(kind: &str, scope: Option<&str>) -> bool {
    kind.trim() == "Battery" && scope.is_none_or(|s| s.trim() != "Device")
}

/// cupsd's own folders: a package's, and the Ubuntu snap's.
const CUPS: [&str; 2] = ["etc/cups", "var/snap/cups/common/etc/cups"];

/// The size of a `printers.conf` with no printer is about 130 bytes; one printer adds 300 or more.
/// The size stands in because only root may read the file.
const NO_PRINTERS: u64 = 256;

/// `saved` is the size of `printers.conf`, which cupsd writes up to half a minute late and never
/// with a temporary queue; `ppds` names the `ppd` folder's files, there at once. With `elsewhere`
/// the printers are another computer's, which only asking would tell.
fn has_printer(saved: u64, ppds: &[String], elsewhere: bool) -> bool {
    elsewhere || saved > NO_PRINTERS || ppds.iter().any(|n| n.ends_with(".ppd"))
}

fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// What starts, and what this login has nothing for. An entry whose need cannot be read starts, as
/// does one the user wrote in its place.
pub(super) fn with_work(
    run: Vec<Entry>,
    state: &Path,
    notes: Option<PathBuf>,
) -> (Vec<Entry>, Vec<Entry>) {
    run.into_iter().partition(|e| {
        let work = match e.id.as_str() {
            _ if e.user && !e.stand_in => true,
            "reprise-welcome" => crate::startread::welcome_due(state.to_path_buf()),
            "reprise-notes" => notes.clone().is_none_or(notes_there),
            _ => true,
        };
        if !work {
            log::info!("autostart: {} has nothing to do at this login", e.id);
        }
        work
    })
}

/// Whether `dir` holds a note, or does not say so within [`WAIT`].
fn notes_there(dir: PathBuf) -> bool {
    let any = Worker::new("notes folder").ask(WAIT, move || reprisefs::notes::any(&dir));
    any.is_none_or(|any| any.unwrap_or(true))
}

/// What starts at login, and the helpers with nothing to do yet.
pub(super) fn split(run: Vec<Entry>, root: &Path, power_icon: bool) -> (Vec<Entry>, Vec<Entry>) {
    run.into_iter()
        .partition(|e| Need::of(e).is_none_or(|n| n.met(root, power_icon)))
}

/// The watches come before the first look, so what appeared since the login read is not missed.
pub(super) fn wait_for(state: &mut State, waiting: Vec<Entry>) {
    if waiting.is_empty() {
        return;
    }
    for e in &waiting {
        log::info!("autostart: {} has nothing to do yet; it waits", e.id);
    }
    state.helpers.waiting = waiting;
    for need in [Need::Adapter, Need::Battery] {
        if waits(&state.helpers, need) {
            watch_devices(state, need);
        }
    }
    if waits(&state.helpers, Need::Printer) {
        watch_printers(state);
    }
    check(state);
}

fn waits(helpers: &Helpers, need: Need) -> bool {
    helpers.waiting.iter().any(|e| Need::of(e) == Some(need))
}

/// Each leaves the list before it starts, so the next event starts none twice.
pub(crate) fn check(state: &mut State) {
    let (ready, waiting) = split(
        std::mem::take(&mut state.helpers.waiting),
        &state.helpers.root,
        state.config.power.always_show_icon,
    );
    state.helpers.waiting = waiting;
    for e in ready {
        log::info!("autostart: {} has something to do now", e.id);
        restart(state, e);
    }
}

/// The source goes once nothing waits for `need`.
fn look(state: &mut State, need: Need) -> PostAction {
    check(state);
    if waits(&state.helpers, need) {
        PostAction::Continue
    } else {
        PostAction::Remove
    }
}

fn watch_devices(state: &mut State, need: Need) {
    let monitor = MonitorBuilder::new()
        .and_then(|m| match need {
            Need::Adapter => m.match_subsystem_devtype("bluetooth", "host"),
            _ => m.match_subsystem("power_supply"),
        })
        .and_then(|m| m.listen());
    let monitor = match monitor {
        Ok(m) => m,
        Err(e) => return log::warn!("autostart: no udev monitor for the helpers: {e}"),
    };
    let added = state.handle.insert_source(
        Generic::new(monitor, Interest::READ, Mode::Level),
        move |_, monitor, state| {
            // The kernel announces a new power supply with "change" alone.
            if !monitor.iter().any(|e| e.event_type() != EventType::Remove) {
                return Ok(PostAction::Continue);
            }
            Ok(look(state, need))
        },
    );
    if let Err(e) = added {
        log::warn!("autostart: no device source: {}", e.error);
    }
}

fn printer_wants(root: &Path) -> Vec<Want> {
    (CUPS.iter().map(|cups| root.join(cups)))
        .flat_map(|cups| {
            [
                want(&cups, &["printers.conf"]),
                want(&cups.join("ppd"), &[]),
            ]
        })
        .collect()
}

/// Watches `dir`, or the nearest folder above it for the next one on the way: CUPS may be installed
/// during the session.
fn want(dir: &Path, only: &[&str]) -> Want {
    let mut dir = dir;
    let mut only: Vec<OsString> = only.iter().map(Into::into).collect();
    while !dir.is_dir()
        && let (Some(up), Some(name)) = (dir.parent(), dir.file_name())
    {
        only = vec![name.into()];
        dir = up;
    }
    Want {
        dir: dir.to_path_buf(),
        mask: WatchMask::CREATE | WatchMask::MOVED_TO | WatchMask::CLOSE_WRITE,
        only,
    }
}

fn watch_printers(state: &mut State) {
    let root = state.helpers.root.clone();
    let mut watch = match DirWatch::new() {
        Ok(w) => w,
        Err(e) => return log::warn!("autostart: no watch for printers: {e}"),
    };
    // Until nothing more is watched: a folder may be made while its parent is added.
    let sync = move |watch: &mut DirWatch| {
        loop {
            let added = watch.plan(&printer_wants(&root)).run();
            if !watch.adopt(added) {
                break;
            }
        }
    };
    sync(&mut watch);
    // SAFETY: `watch` holds the descriptor open for the call.
    let fd = match unsafe { BorrowedFd::borrow_raw(watch.fd()) }.try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => return log::warn!("autostart: no watch for printers: {e}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = state.handle.insert_source(source, move |_, _, state| {
        if !watch.drain() {
            return Ok(PostAction::Continue);
        }
        sync(&mut watch);
        Ok(look(state, Need::Printer))
    });
    if let Err(e) = added {
        log::warn!("autostart: no printer source: {}", e.error);
    }
}

#[cfg(test)]
mod tests;
