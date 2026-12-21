//! Re-reads the session proxy file when Settings writes it, so programs started afterwards get
//! its variables ([`crate::spawn::SessionEnv::set_proxy`]). The start reads it within [`WAIT`]
//! ([`at_start`]); past that, as home may sit on a mount that stopped answering, the session
//! starts without it, autostart reads it again ([`read_owed`]) and the watch's first sync lands
//! it once the folder answers.

use crate::compositor::State;
use crate::dirwatch::{DirWatch, Want};
use crate::spawn::SessionEnv;
use inotify::WatchMask;
use reprisexdg::worker::{WAIT, Worker};
use smithay::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};
use std::ffi::OsString;
use std::os::fd::BorrowedFd;
use std::path::Path;

/// The file's folder, and its parent for a folder made after the start.
fn wants(file: &Path) -> Vec<Want> {
    let mask = WatchMask::CLOSE_WRITE
        | WatchMask::MOVED_TO
        | WatchMask::MOVED_FROM
        | WatchMask::DELETE
        | WatchMask::CREATE;
    let named = |p: &Path| p.file_name().map(OsString::from).into_iter().collect();
    let Some(dir) = file.parent() else {
        return Vec::new();
    };
    let mut out = vec![Want {
        dir: dir.to_path_buf(),
        mask,
        only: named(file),
    }];
    if let Some(parent) = dir.parent() {
        out.push(Want {
            dir: parent.to_path_buf(),
            mask,
            only: named(dir),
        });
    }
    out
}

/// The start's read of the proxy file: None past [`WAIT`].
pub fn at_start() -> Option<Vec<(String, String)>> {
    let read = read_within();
    if read.is_none() {
        log::warn!("session proxy: home does not answer; programs start without it until it does");
    }
    read
}

/// Reads the proxy file again within [`WAIT`] when the start's read went past it, off the loop:
/// autostart's programs take a file that answered after the start went on.
pub fn read_owed(env: &mut SessionEnv) {
    if !env.proxy_owed {
        return;
    }
    if let Some(vars) = read_within() {
        env.set_proxy(vars);
    }
}

fn read_within() -> Option<Vec<(String, String)>> {
    let file = reprisefs::proxy::path();
    Worker::new("session proxy").ask(WAIT, move || reprisefs::proxy::read(&file))
}

pub fn setup(state: &mut State) {
    let watch = match DirWatch::new() {
        Ok(w) => w,
        Err(e) => return log::warn!("proxy watch: inotify unavailable: {e}"),
    };
    // SAFETY: the fd is the watch's inotify fd, open for this call.
    let fd = match unsafe { BorrowedFd::borrow_raw(watch.fd()) }.try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => return log::warn!("proxy watch: no fd: {e}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = state.handle.insert_source(source, move |_, _, state| {
        if state.proxy_watch.drain() {
            sync(state);
        }
        Ok(PostAction::Continue)
    });
    if let Err(e) = added {
        return log::warn!("proxy watch: {}", e.error);
    }
    state.proxy_watch.watch = Some(watch);
    sync(state);
}

/// Watches again on a file job and reads the file there; a file written between the start's
/// read and the first watch is read here too.
fn sync(state: &mut State) {
    let Some(job) = state.proxy_watch.start() else {
        return;
    };
    state.spawn_fs_job(move || {
        let file = reprisefs::proxy::path();
        let want = wants(&file);
        let added = job.adder.run(&want);
        let vars = reprisefs::proxy::read(&file);
        Box::new(move |state: &mut State| {
            if state.proxy_watch.landed(&want, added) {
                sync(state);
            }
            if state.env.set_proxy(vars) {
                log::info!("session proxy changed; programs started from now on get it");
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{Harness, StoppedMount, in_child_with_mounts};

    #[test]
    fn a_start_whose_proxy_folder_does_not_answer_goes_on_and_takes_the_file_later() {
        if !in_child_with_mounts(
            "proxywatch::tests::a_start_whose_proxy_folder_does_not_answer_goes_on_and_takes_the_file_later",
        ) {
            return;
        }
        let file = reprisefs::proxy::path();
        let dir = file.parent().expect("the file's folder").to_path_buf();
        std::fs::create_dir_all(&dir).expect("mkdir");
        let stopped = StoppedMount::over(&dir);
        let config = crate::config::Config::default();
        let mut h = Harness::with_host(config, crate::compositor::Host::Session);
        assert!(
            h.state.env.proxy.is_empty(),
            "the session starts without it"
        );
        crate::fsjobs::setup(&mut h.state);
        setup(&mut h.state);
        h.dispatch();
        drop(stopped);
        h.until("the stopped folder's sync lands", |s| {
            !s.proxy_watch.syncing()
        });
        let fresh = dir.with_extension("new");
        std::fs::create_dir_all(&fresh).expect("mkdir");
        let http = ("http_proxy", "http://a:1".to_string());
        reprisefs::proxy::write(
            &fresh.join(reprisefs::proxy::FILE),
            std::slice::from_ref(&http),
        )
        .expect("write");
        std::fs::rename(&fresh, &dir).expect("the folder answers with the file");
        h.until("the proxy lands", |s| {
            s.env.proxy == [(http.0.to_string(), http.1.clone())]
        });
    }

    #[test]
    fn a_proxy_the_start_went_without_is_read_again_for_autostart() {
        if !crate::harness::in_child(
            "proxywatch::tests::a_proxy_the_start_went_without_is_read_again_for_autostart",
        ) {
            return;
        }
        let mut env = Harness::new().state.env.clone();
        let file = reprisefs::proxy::path();
        std::fs::create_dir_all(file.parent().expect("the file's folder")).expect("mkdir");
        let http = ("http_proxy", "http://a:1".to_string());
        reprisefs::proxy::write(&file, std::slice::from_ref(&http)).expect("write");
        read_owed(&mut env);
        assert!(
            env.proxy.is_empty(),
            "a start that read the file reads it no more"
        );
        env.proxy_owed = true;
        read_owed(&mut env);
        assert_eq!(env.proxy, [(http.0.to_string(), http.1)]);
        assert!(!env.proxy_owed);
    }

    #[test]
    fn a_written_and_a_removed_file_are_seen_and_a_neighbour_is_not() {
        let dir = std::env::temp_dir().join(format!("reprise-proxywatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("environment.d").join(reprisefs::proxy::FILE);
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = DirWatch::new().unwrap();
        w.sync(&wants(&file));
        std::fs::create_dir(file.parent().unwrap()).unwrap();
        assert!(w.drain(), "the folder made");
        w.sync(&wants(&file));
        reprisefs::proxy::write(&file, &[("http_proxy", "http://a:1".into())]).unwrap();
        assert!(w.drain(), "the file written");
        std::fs::write(file.with_file_name("10-other.conf"), "A=1\n").unwrap();
        assert!(!w.drain(), "another file in the folder");
        reprisefs::proxy::write(&file, &[]).unwrap();
        assert!(w.drain(), "the file removed");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
