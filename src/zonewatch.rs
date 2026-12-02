//! Redraws everything that shows the local time as soon as `/etc/localtime` changes (timedated's
//! `SetTimezone`, or the link replaced by hand), not at the clock's next minute.

use crate::compositor::State;
use inotify::{EventMask, Inotify, WatchMask};
use smithay::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::path::Path;

const ZONE_DIR: &str = "/etc";
const ZONE_LINK: &str = "localtime";

/// timedated renames a new link over the zone, `ln -sf` removes it and links again, and a `cp`
/// over a plain file writes it in place.
fn watch(dir: &Path) -> std::io::Result<Inotify> {
    let ino = Inotify::init()?;
    let mask = WatchMask::CREATE | WatchMask::MOVED_TO | WatchMask::CLOSE_WRITE | WatchMask::DELETE;
    ino.watches().add(dir, mask)?;
    Ok(ino)
}

/// Reads every queued event; true when one names the zone link, or the queue overflowed and
/// may have dropped one.
fn drain(ino: &mut Inotify) -> bool {
    let mut buf = [0u8; 4096];
    let mut hit = false;
    loop {
        match ino.read_events(&mut buf) {
            Ok(events) => {
                let mut any = false;
                for e in events {
                    any = true;
                    hit |= e.mask.contains(EventMask::Q_OVERFLOW)
                        || e.name.is_some_and(|n| n == ZONE_LINK);
                }
                if !any {
                    return hit;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => {
                if e.kind() != ErrorKind::WouldBlock {
                    log::warn!("time zone watch: {e}");
                }
                return hit;
            }
        }
    }
}

pub fn setup(state: &mut State) {
    let mut ino = match watch(Path::new(ZONE_DIR)) {
        Ok(i) => i,
        Err(e) => return log::warn!("time zone watch: {e}"),
    };
    let fd = match ino.as_fd().try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => return log::warn!("time zone watch: no fd: {e}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = state.handle.insert_source(source, move |_, _, state| {
        if drain(&mut ino) {
            zone_changed(state);
        }
        Ok(PostAction::Continue)
    });
    if let Err(e) = added {
        log::warn!("time zone watch: {}", e.error);
    }
}

/// Rereads the zone and redraws what shows the local time.
pub fn zone_changed(state: &mut State) {
    reprisefs::locale::refresh_zone();
    state.redraw_taskbars();
    crate::nightlight::update(state);
    crate::darkmode::clock_moved(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_renamed_over_the_zone_is_seen_and_a_neighbour_is_not() {
        let dir = std::env::temp_dir().join(format!("reprise-zonewatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink("/usr/share/zoneinfo/UTC", dir.join(ZONE_LINK)).unwrap();
        let mut ino = watch(&dir).unwrap();
        assert!(!drain(&mut ino), "nothing yet");
        std::fs::write(dir.join("hostname"), "box\n").unwrap();
        assert!(!drain(&mut ino), "another file in the folder");
        let tmp = dir.join(".#localtime1234");
        std::os::unix::fs::symlink("/usr/share/zoneinfo/Europe/London", &tmp).unwrap();
        assert!(!drain(&mut ino), "the new link before its rename");
        std::fs::rename(&tmp, dir.join(ZONE_LINK)).unwrap();
        assert!(drain(&mut ino), "the link renamed over the zone");
        std::fs::remove_file(dir.join(ZONE_LINK)).unwrap();
        std::os::unix::fs::symlink("/usr/share/zoneinfo/Europe/Paris", dir.join(ZONE_LINK))
            .unwrap();
        assert!(drain(&mut ino), "the link removed and made again");
        std::fs::remove_file(dir.join(ZONE_LINK)).unwrap();
        std::fs::write(dir.join(ZONE_LINK), "TZif").unwrap();
        assert!(drain(&mut ino), "a plain file written in place");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
