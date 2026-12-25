//! What Paint keeps between runs, in `$XDG_STATE_HOME/reprise/paint.toml`: the View menu's choices
//! ([`Kept`]) and the Color dialog's custom colours, as `custom_colors = ["#rrggbb", ...]`.

use crate::Paint;
use repriseapp::Reply;
use repriseconf::statefile;
use reprisekit::controls::colordlg::{self, CUSTOM};
use reprisekit::theme::Color;
use reprisexdg::worker::{WAIT, Worker};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, value};

/// Before Paint goes on without the custom colours or the recovery offers. Tests wait as long as it
/// takes.
pub(crate) const HOME_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { WAIT };

pub(crate) type Custom = [Color; CUSTOM];

const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Kept {
    pub(crate) grid: bool,
    pub(crate) status_bar: bool,
}

impl Default for Kept {
    fn default() -> Kept {
        Kept { grid: true, status_bar: true }
    }
}

pub fn path() -> PathBuf {
    reprisexdg::state_home().unwrap_or_default().join("reprise").join("paint.toml")
}

/// White where the file keeps none or one does not read.
pub fn custom_colors(path: &Path) -> [Color; CUSTOM] {
    let mut out = [WHITE; CUSTOM];
    let doc = std::fs::read_to_string(path).ok().and_then(|t| t.parse::<DocumentMut>().ok());
    let kept = doc.as_ref().and_then(|d| d.get("custom_colors")?.as_array().cloned());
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

    /// A file that does not answer keeps what it holds, and this run's choices last for the run.
    fn read_state<T: Send + 'static>(&mut self, read: fn(&Path) -> T) -> Option<T> {
        let read = (self.state_path.clone())
            .and_then(|path| self.home().ask(HOME_WAIT, move || read(&path)));
        if read.is_none()
            && let Some(path) = self.state_path.take()
        {
            log::warn!("{} does not answer; what it holds is left out", path.display());
        }
        read
    }

    /// Before the window opens.
    pub(crate) fn restore(&mut self) {
        self.kept = self.read_state(statefile::load).unwrap_or_default();
    }

    /// Makes `change`, for this run and later ones.
    pub(crate) fn keep(&mut self, change: impl FnOnce(&mut Kept)) {
        let was = self.kept;
        change(&mut self.kept);
        let now = self.kept;
        if let Some(path) = self.state_path.clone() {
            self.home().run(WAIT, move || statefile::save_changes(&path, &was, &now));
        }
    }

    /// Read as the Color dialog first asks; white without a file.
    pub(crate) fn custom(&mut self) -> Custom {
        if let Some(c) = self.custom {
            return c;
        }
        let read = self.read_state(custom_colors);
        *self.custom.insert(read.unwrap_or([WHITE; CUSTOM]))
    }

    /// Waits [`WAIT`] for the write.
    pub(crate) fn save_custom(&mut self, colors: Custom) {
        self.custom = Some(colors);
        if let Some(path) = self.state_path.clone() {
            self.home().run(WAIT, move || save_custom_colors(&path, &colors));
        }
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
            return Reply::quit();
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
        std::fs::write(&path, "other = 1\ncustom_colors = [\"#ff0000\", \"red\", \"#00ff00\"]\n")
            .unwrap();
        let read = custom_colors(&path);
        assert_eq!(&read[..4], &[Color::rgb(0xFF, 0, 0), WHITE, Color::rgb(0, 0xFF, 0), WHITE]);
        save_custom_colors(&path, &colors);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("other = 1"), "other keys are kept: {text}");
    }

    #[test]
    fn the_grid_and_the_status_bar_stay_as_left_beside_the_colours() {
        use crate::menu::{row, title};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paint.toml");
        let black = [Color::rgb(0, 0, 0); CUSTOM];
        save_custom_colors(&path, &black);
        let started = || {
            let mut p = Paint::new(None);
            p.state_path = Some(path.clone());
            p.restore();
            p
        };
        let ctx = crate::tests::test_ctx();
        let mut p = started();
        assert_eq!(p.kept, Kept::default());
        p.command(title::VIEW, row::GRID, &ctx);
        assert_eq!(started().kept, Kept { grid: false, status_bar: true });
        p.command(title::VIEW, row::STATUS_BAR, &ctx);
        assert_eq!(started().kept, Kept { grid: false, status_bar: false });
        assert_eq!(started().custom(), black);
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

    #[test]
    fn a_close_while_a_colour_write_waits_on_home_hides_paint_and_quits_once_it_is_written() {
        use repriseapp::{App, Event, Extended, MAIN};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paint.toml");
        let red = Color::rgb(0xFF, 0, 0);
        let mut ctx = crate::tests::test_ctx();
        let mut p = Paint::new(None);
        p.state_path = Some(path.clone());
        let go = stop_home(&mut p);
        p.save_custom([red; CUSTOM]);
        p.about.open(String::new(), "", None);
        let reply = p.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!reply.quit, "the colours are still out");
        assert!(p.hidden(), "the window is hidden");
        assert!(p.children(&ctx).is_empty(), "the About box is hidden");
        go.send(()).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !p.event(MAIN, Event::Wake, &mut ctx).quit {
            assert!(std::time::Instant::now() < until, "it never quit");
            std::thread::yield_now();
        }
        assert_eq!(custom_colors(&path)[0], red);
    }
}
