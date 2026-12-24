//! The Color dialog's custom colours, kept in `$XDG_STATE_HOME/reprise/paint.toml` as
//! `custom_colors = ["#rrggbb", ...]`.

use crate::Paint;
use repriseapp::Reply;
use reprisekit::controls::colordlg::{self, CUSTOM};
use reprisekit::theme::Color;
use reprisexdg::worker::{WAIT, Worker};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use toml_edit::{Array, DocumentMut, value};

/// Before the start goes on without the custom colours and the recovery offers. Tests wait as long
/// as it takes.
pub(crate) const START_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    WAIT
};

pub(crate) type Custom = [Color; CUSTOM];

const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

pub fn path() -> PathBuf {
    reprisexdg::state_home()
        .unwrap_or_default()
        .join("reprise")
        .join("paint.toml")
}

/// White where the file keeps none or one does not read.
pub fn custom_colors(path: &Path) -> [Color; CUSTOM] {
    let mut out = [WHITE; CUSTOM];
    let doc = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| t.parse::<DocumentMut>().ok());
    let kept = doc
        .as_ref()
        .and_then(|d| d.get("custom_colors")?.as_array().cloned());
    for (slot, v) in out.iter_mut().zip(kept.iter().flatten()) {
        if let Some(c) = v.as_str().and_then(Color::parse) {
            *slot = c;
        }
    }
    out
}

/// Leaves the file's other keys as they are.
pub fn save_custom_colors(path: &Path, colors: &[Color; CUSTOM]) {
    let mut doc = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| t.parse::<DocumentMut>().ok())
        .unwrap_or_default();
    let mut a = Array::new();
    for &c in colors {
        a.push(colordlg::hex(c));
    }
    doc["custom_colors"] = value(a);
    if let Err(e) = repriseconf::write_atomic(path, &doc.to_string()) {
        log::warn!("paint state: could not write {}: {e}", path.display());
    }
}

impl Paint {
    /// Reads and writes the files Paint keeps under home, waking the loop after each job.
    pub(crate) fn home(&mut self) -> &Worker {
        let wake = self.home_wake.clone();
        self.home.get_or_insert_with(|| {
            Worker::waking("paint-home", move || {
                if let Some(w) = wake.get() {
                    w.wake();
                }
            })
        })
    }

    /// Past [`START_WAIT`] the colours stay white until the read lands ([`Paint::take_custom`]).
    pub(crate) fn load_custom(&mut self, path: PathBuf) {
        let read = path.clone();
        let late = self.custom_late.clone();
        let land = move |c| *late.lock().unwrap_or_else(PoisonError::into_inner) = Some(c);
        match (self.home()).ask_or_leave(
            "custom-colors",
            START_WAIT,
            move || custom_colors(&read),
            land,
        ) {
            Some(c) => self.custom = c,
            None => log::warn!(
                "{} does not answer; its colours come when it does",
                path.display()
            ),
        }
        self.state_path = Some(path);
    }

    /// Takes the late read, unless the Color dialog set others since. An open dialog keeps its own
    /// copy of the whites, so the colours wait for it to close.
    pub(crate) fn take_custom(&mut self) {
        if self.edit_colors.is_some() {
            return;
        }
        let landed = self
            .custom_late
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(c) = landed
            && !self.custom_set
        {
            self.custom = c;
        }
    }

    /// Waits [`WAIT`] for the write.
    pub(crate) fn save_custom(&mut self) {
        self.custom_set = true;
        let (Some(path), colors) = (self.state_path.clone(), self.custom) else {
            return;
        };
        self.home()
            .run(WAIT, move || save_custom_colors(&path, &colors));
    }

    /// Hides the windows and waits while a write is out: a quit amid it could leave the file half
    /// written. One that failed brings them back.
    pub(crate) fn quit(&mut self) -> Reply {
        self.reap();
        if self.save_unread() {
            self.closing = false;
            return Reply::redraw_all();
        }
        if self.late.is_empty() && self.home.as_ref().is_none_or(Worker::idle) {
            return Reply {
                quit: true,
                ..Reply::none()
            };
        }
        if !std::mem::replace(&mut self.closing, true) {
            log::warn!("a drive does not answer; Paint ends once its files are written");
        }
        Reply::redraw_all()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn custom_colours_round_trip_and_a_bad_entry_stays_white() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reprise").join("paint.toml");
        assert_eq!(custom_colors(&path), [WHITE; CUSTOM], "no file yet");
        let mut colors = [WHITE; CUSTOM];
        colors[0] = Color::rgb(0x12, 0x34, 0x56);
        colors[15] = Color::rgb(0, 0, 0);
        save_custom_colors(&path, &colors);
        assert_eq!(custom_colors(&path), colors);
        std::fs::write(
            &path,
            "other = 1\ncustom_colors = [\"#ff0000\", \"red\", \"#00ff00\"]\n",
        )
        .unwrap();
        let read = custom_colors(&path);
        assert_eq!(
            &read[..4],
            &[Color::rgb(0xFF, 0, 0), WHITE, Color::rgb(0, 0xFF, 0), WHITE]
        );
        save_custom_colors(&path, &colors);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("other = 1"), "other keys are kept: {text}");
    }

    /// Holds `p`'s home worker on a job it gave up on; the returned sender lets it go.
    pub(crate) fn stop_home(p: &mut Paint) -> std::sync::mpsc::Sender<()> {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let held = p.home().send(move || {
            let _ = gate.recv();
        });
        assert_eq!(held.wait(std::time::Duration::ZERO), None);
        go
    }

    fn take_until(p: &mut Paint, landed: impl Fn(&Paint) -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !landed(p) {
            assert!(std::time::Instant::now() < until, "the read never landed");
            p.take_custom();
            std::thread::yield_now();
        }
    }

    #[test]
    fn custom_colours_read_past_the_start_wait_are_taken_when_they_land() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paint.toml");
        let red = Color::rgb(0xFF, 0, 0);
        std::fs::write(&path, "custom_colors = [\"#ff0000\"]\n").unwrap();
        let mut p = Paint::new(None);
        let go = stop_home(&mut p);
        let start = std::time::Instant::now();
        p.load_custom(path.clone());
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        assert_eq!(p.custom[0], WHITE, "white until the read lands");
        go.send(()).unwrap();
        take_until(&mut p, |p| p.custom[0] == red);

        let mut set = Paint::new(None);
        let go = stop_home(&mut set);
        set.load_custom(path);
        set.custom[1] = red;
        set.save_custom();
        let saved = set.state_path.clone().unwrap();
        go.send(()).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while custom_colors(&saved)[1] != red {
            assert!(std::time::Instant::now() < until, "the save never landed");
            std::thread::yield_now();
        }
        set.take_custom();
        assert_eq!(set.custom[0], WHITE, "the dialog's colours stay");
    }

    #[test]
    fn a_close_while_a_colour_write_waits_on_home_hides_paint_and_quits_once_it_is_written() {
        use repriseapp::{App, Event, Extended, MAIN};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paint.toml");
        let red = Color::rgb(0xFF, 0, 0);
        let mut ctx = crate::tests::test_ctx();
        let mut p = Paint::new(None);
        p.load_custom(path.clone());
        let go = stop_home(&mut p);
        p.custom[0] = red;
        p.save_custom();
        p.about.open(String::new(), "", None);
        let reply = p.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!reply.quit, "the colours are still out");
        assert!(p.hidden(), "the window is hidden");
        assert!(p.children().is_empty(), "the About box is hidden");
        go.send(()).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !p.event(MAIN, Event::Wake, &mut ctx).quit {
            assert!(std::time::Instant::now() < until, "it never quit");
            std::thread::yield_now();
        }
        assert_eq!(custom_colors(&path)[0], red);
    }
}
