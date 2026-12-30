//! What Paint keeps between runs, in `$XDG_STATE_HOME/reprise/paint.toml`: the View menu's choices
//! ([`Kept`]) and the Color dialog's custom colours, as `custom_colors = ["#rrggbb", ...]`.

use crate::Paint;
use repriseapp::Reply;
use repriseconf::statefile;
use reprisekit::controls::colordlg::{CUSTOM, EMPTY};
use reprisekit::theme::Color;
use reprisexdg::worker::{WAIT, Worker};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Item, value};

/// Before Paint goes on without the custom colours or the recovery offers. Tests wait as long as it
/// takes.
pub(crate) const HOME_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { WAIT };

pub(crate) type Custom = [Color; CUSTOM];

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
pub fn custom_colors(path: &Path) -> Custom {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    colors_in(&text.parse().unwrap_or_default())
}

fn colors_in(doc: &DocumentMut) -> Custom {
    let mut out = [EMPTY; CUSTOM];
    let kept = doc.get("custom_colors").and_then(Item::as_array);
    for (slot, v) in out.iter_mut().zip(kept.into_iter().flatten()) {
        if let Some(c) = v.as_str().and_then(Color::parse) {
            *slot = c;
        }
    }
    out
}

/// Writes the slots of `colors` that differ from `base`, what this window last read or wrote, so
/// two windows keep each other's colours, and the file's other keys.
pub fn save_custom_colors(path: &Path, base: &Custom, colors: &Custom) {
    let written = statefile::edit_document(path, |doc| {
        let mut kept = colors_in(doc);
        for (slot, (was, now)) in kept.iter_mut().zip(base.iter().zip(colors)) {
            if now != was {
                *slot = *now;
            }
        }
        doc["custom_colors"] = value(kept.iter().map(|c| c.hex()).collect::<Array>());
    });
    if let Err(e) = written {
        log::warn!("paint state: could not write {}: {e}", path.display());
    }
}

impl Paint {
    /// Reads and writes the files Paint keeps under home, waking the loop after each job.
    pub(crate) fn home(&mut self) -> &Worker {
        self.home.get_or_insert_with(|| Worker::waking("paint-home", repriseapp::waker().waking()))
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
        self.kept = self.read_state(statefile::load).and_then(Result::ok).unwrap_or_default();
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

    /// Read at each opening of the Color dialog, as another Paint may have added some. This run's
    /// when no file is read.
    pub(crate) fn custom(&mut self) -> Custom {
        if let Some(read) = self.read_state(custom_colors) {
            self.custom = read;
        }
        self.custom
    }

    /// Waits [`WAIT`] for the write.
    pub(crate) fn save_custom(&mut self, colors: Custom) {
        let was = std::mem::replace(&mut self.custom, colors);
        if let Some(path) = self.state_path.clone() {
            self.home().run(WAIT, move || save_custom_colors(&path, &was, &colors));
        }
    }

    /// Hides the windows and waits while a write is out: a quit amid it could leave the file half
    /// written. One that damaged the file brings them back.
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
        assert_eq!(custom_colors(&path), [EMPTY; CUSTOM], "no file yet");
        let mut colors = [EMPTY; CUSTOM];
        colors[0] = Color::rgb(0x12, 0x34, 0x56);
        colors[15] = Color::rgb(0, 0, 0);
        save_custom_colors(&path, &[EMPTY; CUSTOM], &colors);
        assert_eq!(custom_colors(&path), colors);
        std::fs::write(&path, "other = 1\ncustom_colors = [\"#ff0000\", \"red\", \"#00ff00\"]\n")
            .unwrap();
        let read = custom_colors(&path);
        assert_eq!(&read[..4], &[Color::rgb(0xFF, 0, 0), EMPTY, Color::rgb(0, 0xFF, 0), EMPTY]);
        save_custom_colors(&path, &read, &colors);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("other = 1"), "other keys are kept: {text}");
        let damaged = &text[..text.len() / 2];
        std::fs::write(&path, damaged).unwrap();
        save_custom_colors(&path, &[EMPTY; CUSTOM], &colors);
        assert_eq!(custom_colors(&path), colors);
        assert_eq!(std::fs::read_to_string(path.with_extension("toml.bad")).unwrap(), damaged);
    }

    #[test]
    fn two_windows_keep_the_colours_each_adds_and_the_next_dialog_shows_both() {
        let dir = tempfile::tempdir().unwrap();
        let started = || {
            let mut p = Paint::new(None);
            p.state_path = Some(dir.path().join("paint.toml"));
            p
        };
        let (mut one, mut other) = (started(), started());
        let mut want = one.custom();
        assert_eq!(other.custom(), want);
        for (p, i, c) in
            [(&mut one, 0, Color::rgb(0xFF, 0, 0)), (&mut other, 1, Color::rgb(9, 9, 9))]
        {
            let mut own = [EMPTY; CUSTOM];
            own[i] = c;
            want[i] = c;
            p.save_custom(own);
        }
        assert_eq!((one.custom(), other.custom()), (want, want));
    }

    #[test]
    fn the_grid_and_the_status_bar_stay_as_left_beside_the_colours() {
        use crate::menu::{row, title};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paint.toml");
        let black = [Color::rgb(0, 0, 0); CUSTOM];
        save_custom_colors(&path, &[EMPTY; CUSTOM], &black);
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

    #[test]
    fn a_close_while_a_colour_write_waits_on_home_hides_paint_and_quits_once_it_is_written() {
        use repriseapp::{App, Event, Extended, MAIN};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paint.toml");
        let red = Color::rgb(0xFF, 0, 0);
        let mut ctx = crate::tests::test_ctx();
        let mut p = Paint::new(None);
        p.state_path = Some(path.clone());
        let go = reprisebus::testbus::held(p.home());
        p.save_custom([red; CUSTOM]);
        p.about.open(String::new(), "", None);
        let reply = p.event(MAIN, Event::CloseRequest, &mut ctx);
        assert!(!reply.quit);
        assert!(p.hidden());
        assert!(p.children(&ctx).is_empty(), "the About box is hidden");
        go.send(()).unwrap();
        reprisebus::testbus::until("the end", || p.event(MAIN, Event::Wake, &mut ctx).quit);
        assert_eq!(custom_colors(&path)[0], red);
    }
}
