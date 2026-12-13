//! The mime-apps lists and type tree a file's programs are looked up in. They lie under home,
//! which may be a network mount that stopped answering, so they are read on a worker: the loop
//! waits [`WAIT`] for a read and past it goes on with the last one, starting no other until it
//! answers. The next lookup takes a read that answered late. A read that meets a broken mount
//! ([`Defaults::try_read`]) leaves the last one standing too.

use std::sync::Arc;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use reprisefs::apps::AppEntry;
use reprisefs::props::Defaults;
use reprisexdg::worker::{Answer, Worker};

use crate::compositor::State;

/// The loop's wait for a read, as long as a program's file dialog waits for a listing. Tests wait
/// as long as it takes.
const WAIT: Duration = if cfg!(test) {
    Duration::from_secs(60)
} else {
    Duration::from_millis(300)
};

pub struct MimeLists {
    worker: Worker,
    last: Arc<Defaults>,
    landed: bool,
    /// A read the loop stopped waiting for.
    late: Option<Answer<Option<Defaults>>>,
    /// [`WAIT`], for a test to shorten.
    #[cfg(test)]
    pub(crate) wait: Duration,
}

impl Default for MimeLists {
    fn default() -> MimeLists {
        MimeLists {
            worker: Worker::new("mime-apps"),
            last: Arc::default(),
            landed: false,
            late: None,
            #[cfg(test)]
            wait: WAIT,
        }
    }
}

impl MimeLists {
    /// The lists as read now, or past the wait the last read; empty before any.
    pub fn get(&mut self) -> Arc<Defaults> {
        self.get_from(Defaults::try_read)
    }

    /// Whether a read of the lists has landed; until one has, [`MimeLists::get`] gives empty ones.
    pub fn landed(&self) -> bool {
        self.landed
    }

    /// [`MimeLists::get`] with `read` reading the lists.
    fn get_from(&mut self, read: fn() -> Option<Defaults>) -> Arc<Defaults> {
        if self.late.is_none() {
            #[cfg(not(test))]
            let wait = WAIT;
            #[cfg(test)]
            let wait = self.wait;
            let answer = self.worker.send(read);
            if let Some(d) = answer.wait(wait) {
                self.keep(d);
                return self.last.clone();
            }
            if self.worker.stuck() {
                log::warn!("mime-apps lists: home is not responding");
            }
            self.late = Some(answer);
        }
        self.take_late();
        self.last.clone()
    }

    /// Takes the late read's answer once it came. A read that ended without one (its thread did
    /// not start, or it panicked) is dropped, so the next lookup reads again.
    fn take_late(&mut self) {
        let Some(late) = &self.late else {
            return;
        };
        match late.try_take() {
            Ok(d) => self.keep(d),
            Err(TryRecvError::Disconnected) => {
                log::warn!("mime-apps lists: a read ended without an answer")
            }
            Err(TryRecvError::Empty) => return,
        }
        self.late = None;
    }

    /// Takes a read's answer; a read that met a broken mount leaves the last one standing.
    fn keep(&mut self, read: Option<Defaults>) {
        match read {
            Some(d) => (self.last, self.landed) = (Arc::new(d), true),
            None => {
                log::warn!("mime-apps lists: a list is on a broken mount; the last read stands")
            }
        }
    }
}

impl State {
    /// The default program for files of type `mime`, looked up in [`MimeLists::get`].
    pub(crate) fn default_program(&mut self, mime: &str) -> Option<AppEntry> {
        let lists = self.mime_lists.get();
        let i = lists.default_app(mime, &self.app_index)?;
        Some(self.app_index[i].clone())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::harness::{HANG, in_child};

    /// A read on a broken mount keeps the last read; one that panics, at once or past the wait,
    /// is dropped, and the next lookup reads again.
    #[test]
    fn a_read_that_ends_without_an_answer_leaves_the_next_lookup_to_read() {
        fn answers() -> Option<Defaults> {
            Some(Defaults::default())
        }
        fn broken() -> Option<Defaults> {
            None
        }
        fn fails() -> Option<Defaults> {
            panic!("the read failed")
        }
        fn fails_late() -> Option<Defaults> {
            std::thread::sleep(Duration::from_millis(100));
            panic!("the read failed")
        }
        let mut lists = MimeLists::default();
        let first = lists.get_from(answers);
        assert!(
            Arc::ptr_eq(&lists.get_from(broken), &first),
            "a broken read keeps the last"
        );

        lists.get_from(fails);
        assert!(
            lists.late.is_none(),
            "a read that failed at once is dropped"
        );
        let read = lists.get_from(answers);
        assert!(!Arc::ptr_eq(&read, &first), "the next lookup reads again");

        lists.wait = Duration::from_millis(10);
        lists.get_from(fails_late);
        assert!(lists.late.is_some(), "the loop stopped waiting");
        let until = Instant::now() + HANG;
        let late = || lists.late.as_ref().map(Answer::try_take);
        while !matches!(late(), Some(Err(TryRecvError::Disconnected))) {
            assert!(Instant::now() < until, "the read never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
        let kept = lists.get_from(answers);
        assert!(lists.late.is_none(), "a read that failed late is dropped");
        assert!(Arc::ptr_eq(&kept, &read), "the last read stands");
        assert!(
            !Arc::ptr_eq(&lists.get_from(answers), &read),
            "the next lookup reads again"
        );
    }

    /// A late read whose answer has not come is kept, even while its worker is not stuck: the
    /// worker counts a job done before it sends the answer.
    #[test]
    fn a_late_read_is_kept_until_its_answer_comes() {
        let mut lists = MimeLists::default();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        lists.late = Some(lists.worker.send(move || {
            gate.recv().ok();
            Some(Defaults::default())
        }));
        let before = lists.get_from(|| None);
        assert!(!lists.worker.stuck());
        assert!(lists.late.is_some(), "a read with no answer yet is kept");
        go.send(()).unwrap();
        let until = Instant::now() + HANG;
        while lists.late.is_some() {
            assert!(Instant::now() < until, "the answer never came");
            lists.get_from(|| None);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !Arc::ptr_eq(&lists.get_from(|| None), &before),
            "the late answer is taken"
        );
    }

    /// `mimeapps.list` turns into a FIFO, which blocks its reader as a file on a stopped network
    /// mount does: a desktop icon's Open With rows come at once from the last read, and the lists
    /// are read again once the file answers.
    #[test]
    fn a_desktop_icons_open_with_waits_on_no_mime_apps_list() {
        if !in_child("mimelists::tests::a_desktop_icons_open_with_waits_on_no_mime_apps_list") {
            return;
        }
        let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("a test home"));
        let desk = home.join("Desktop");
        std::fs::create_dir_all(&desk).expect("mkdir");
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
        h.state.desktop.as_mut().expect("the desktop").mime =
            std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n"]));
        let program = |name: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=x %f\nMimeType=text/plain;\n"
            );
            let id = format!("{}.desktop", name.to_lowercase());
            reprisefs::apps::parse_desktop(&text, &id.parse().expect("an id")).expect(name)
        };
        h.state.app_index = vec![program("Editor"), program("Writer")];
        h.state.mime_lists.wait = Duration::from_millis(50);
        let default = |h: &mut crate::harness::Harness| {
            let start = Instant::now();
            let app = h.state.default_program("text/plain").expect("a default");
            assert!(start.elapsed() < HANG / 4, "the default lookup waited");
            app.name
        };

        let list = reprisefs::props::user_mimeapps().expect("a config home");
        std::fs::create_dir_all(list.parent().expect("a config home")).expect("mkdir");
        let made = std::process::Command::new("mkfifo").arg(&list).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo");
        let file = desk.join("a.txt");
        for ask in ["first", "second"] {
            let start = Instant::now();
            let rows = h.state.open_with_apps_for(&file);
            assert!(start.elapsed() < HANG / 4, "the {ask} Open With waited");
            let names: Vec<&str> = rows.iter().map(|(_, n)| n.as_str()).collect();
            assert_eq!(
                names,
                ["Editor", "Writer"],
                "the {ask} Open With lists the programs that declare the type"
            );
        }
        assert_eq!(
            default(&mut h),
            "Editor",
            "the first that declares the type"
        );

        // Opening for writing waits for the read the worker has under way.
        std::fs::write(&list, "[Default Applications]\ntext/plain=writer.desktop\n")
            .expect("write");
        let until = Instant::now() + HANG / 2;
        while default(&mut h) != "Writer" {
            assert!(Instant::now() < until, "the late read never landed");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
