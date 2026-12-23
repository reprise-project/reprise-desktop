//! Follows two files of `/etc`. Everything that shows the local time redraws as soon as `localtime`
//! changes (timedated's `SetTimezone`, or the link replaced by hand), not at the clock's next
//! minute. The user's full name is read again as soon as `passwd` changes.

use crate::compositor::State;
use inotify::{EventMask, Inotify, WatchMask};
use smithay::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::path::Path;

const DIR: &str = "/etc";
const ZONE_LINK: &str = "localtime";
const ACCOUNTS: &str = "passwd";

/// What a read of the events found changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Changed {
    zone: bool,
    accounts: bool,
}

/// timedated renames a new link over the zone, `ln -sf` removes it and links again, and a `cp`
/// over a plain file writes it in place. The account tools rename a new `passwd` over the old one.
fn watch(dir: &Path) -> std::io::Result<Inotify> {
    let ino = Inotify::init()?;
    let mask = WatchMask::CREATE | WatchMask::MOVED_TO | WatchMask::CLOSE_WRITE | WatchMask::DELETE;
    ino.watches().add(dir, mask)?;
    Ok(ino)
}

/// Reads every queued event for the files it names; a queue that overflowed may have dropped
/// either.
fn drain(ino: &mut Inotify) -> Changed {
    let mut buf = [0u8; 4096];
    let mut hit = Changed::default();
    loop {
        match ino.read_events(&mut buf) {
            Ok(events) => {
                let mut any = false;
                for e in events {
                    any = true;
                    let lost = e.mask.contains(EventMask::Q_OVERFLOW);
                    hit.zone |= lost || e.name.is_some_and(|n| n == ZONE_LINK);
                    hit.accounts |= lost || e.name.is_some_and(|n| n == ACCOUNTS);
                }
                if !any {
                    return hit;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => {
                if e.kind() != ErrorKind::WouldBlock {
                    log::warn!("/etc watch: {e}");
                }
                return hit;
            }
        }
    }
}

pub fn setup(state: &mut State) {
    let mut ino = match watch(Path::new(DIR)) {
        Ok(i) => i,
        Err(e) => return log::warn!("/etc watch: {e}"),
    };
    let fd = match ino.as_fd().try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => return log::warn!("/etc watch: no fd: {e}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = state.handle.insert_source(source, move |_, _, state| {
        let changed = drain(&mut ino);
        if changed.zone {
            zone_changed(state);
        }
        if changed.accounts {
            state.read_user_name();
        }
        Ok(PostAction::Continue)
    });
    if let Err(e) = added {
        log::warn!("/etc watch: {}", e.error);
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

    const NOTHING: Changed = Changed {
        zone: false,
        accounts: false,
    };
    const ZONE: Changed = Changed {
        zone: true,
        ..NOTHING
    };
    const ACCOUNT: Changed = Changed {
        accounts: true,
        ..NOTHING
    };

    #[test]
    fn a_passwd_renamed_over_the_old_one_is_seen_and_its_lock_is_not() {
        let dir = std::env::temp_dir().join(format!("reprise-accountwatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(ACCOUNTS), "").unwrap();
        let mut ino = watch(&dir).unwrap();
        for name in [".pwd.lock", "passwd.lock", "shadow", "passwd+"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(drain(&mut ino), NOTHING, "the tool's other files");
        std::fs::rename(dir.join("passwd+"), dir.join(ACCOUNTS)).unwrap();
        assert_eq!(drain(&mut ino), ACCOUNT);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_link_renamed_over_the_zone_is_seen_and_a_neighbour_is_not() {
        let dir = std::env::temp_dir().join(format!("reprise-etcwatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink("/usr/share/zoneinfo/UTC", dir.join(ZONE_LINK)).unwrap();
        let mut ino = watch(&dir).unwrap();
        assert_eq!(drain(&mut ino), NOTHING, "nothing yet");
        std::fs::write(dir.join("hostname"), "box\n").unwrap();
        assert_eq!(drain(&mut ino), NOTHING, "another file in the folder");
        let tmp = dir.join(".#localtime1234");
        std::os::unix::fs::symlink("/usr/share/zoneinfo/Europe/London", &tmp).unwrap();
        assert_eq!(drain(&mut ino), NOTHING, "the new link before its rename");
        std::fs::rename(&tmp, dir.join(ZONE_LINK)).unwrap();
        assert_eq!(drain(&mut ino), ZONE, "the link renamed over the zone");
        std::fs::remove_file(dir.join(ZONE_LINK)).unwrap();
        std::os::unix::fs::symlink("/usr/share/zoneinfo/Europe/Paris", dir.join(ZONE_LINK))
            .unwrap();
        assert_eq!(drain(&mut ino), ZONE, "the link removed and made again");
        std::fs::remove_file(dir.join(ZONE_LINK)).unwrap();
        std::fs::write(dir.join(ZONE_LINK), "TZif").unwrap();
        assert_eq!(drain(&mut ino), ZONE, "a plain file written in place");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
