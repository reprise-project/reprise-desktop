//! What a window's title, app id or icon change redraws, and how often (`State::flush_titles`). A
//! repeat of the same title costs a string compare.

use std::time::{Duration, Instant};

use smithay::reexports::calloop::RegistrationToken;

use crate::compositor::State;
use crate::window::WindowId;

/// Between two title-driven redraws of one window; the last title always shows, from a timer.
pub const MIN_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub title: bool,
    pub app_id: bool,
    pub icon: bool,
}

impl Changes {
    pub const ICON: Changes = Changes { title: false, app_id: false, icon: true };

    pub fn any(self) -> bool {
        self.title || self.app_id || self.icon
    }

    pub fn merge(&mut self, other: Changes) {
        self.title |= other.title;
        self.app_id |= other.app_id;
        self.icon |= other.icon;
    }
}

/// The strings a window's last change carried, to tell a real change from a repeat `set_title`.
#[derive(Debug, Default)]
pub struct Seen {
    title: String,
    app_id: String,
}

impl Seen {
    /// Keep the window's current strings; returns which differ from the last ones kept.
    pub fn note(&mut self, title: &str, app_id: &str) -> Changes {
        let changes =
            Changes { title: self.title != title, app_id: self.app_id != app_id, icon: false };
        if changes.title {
            title.clone_into(&mut self.title);
        }
        if changes.app_id {
            app_id.clone_into(&mut self.app_id);
        }
        changes
    }
}

/// How long a window last redrawn for a title at `last` still waits at `now`; None draws it now.
pub fn wait(last: Option<Instant>, now: Instant) -> Option<Duration> {
    let since = now.saturating_duration_since(last?);
    MIN_INTERVAL.checked_sub(since).filter(|d| !d.is_zero())
}

/// A window's titles as the chrome last saw them, and the changes not drawn yet.
#[derive(Debug, Default)]
pub struct WindowTitles {
    seen: Seen,
    pending: Changes,
    /// Whether a pending change shows on a task button the bars drew before it came.
    pending_bars: bool,
    drawn_at: Option<Instant>,
}

/// An idle pass, and the timer for windows `wait` held back.
#[derive(Default)]
pub struct Flush {
    idle: bool,
    timer: Option<RegistrationToken>,
}

impl State {
    /// `w`'s title or app id may have changed.
    pub fn note_title(&mut self, w: WindowId) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let (title, app_id) = (win.title(), win.app_id());
        let changes = win.titles.seen.note(&title, &app_id);
        self.toplevels.dirty = true;
        if changes.app_id {
            self.session.owe();
        }
        if changes.title {
            self.session.owe_titles();
            self.restored_retitled(w);
        }
        self.retitled(w, changes);
    }

    /// Redraws and updates `w`'s foreign-toplevel handle on the next idle pass; `flush_titles`
    /// spaces the redraws.
    pub fn retitled(&mut self, w: WindowId, changes: Changes) {
        if !changes.any() {
            return;
        }
        let shows = self.button_shows(w, changes);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.titles.pending.merge(changes);
        win.titles.pending_bars |= shows;
        if !std::mem::replace(&mut self.titles.idle, true) {
            self.handle.insert_idle(|state| {
                state.titles.idle = false;
                state.flush_titles();
            });
        }
    }

    /// The bars redraw once if any window's button showed what changed when it came; a bar drawn
    /// since shows it already. A window redrawn under `MIN_INTERVAL` ago waits for the timer.
    fn flush_titles(&mut self) {
        let now = Instant::now();
        let pending: Vec<WindowId> =
            (self.windows.iter()).filter(|w| w.titles.pending.any()).map(|w| w.id).collect();
        let mut next: Option<Duration> = None;
        let mut bars = false;
        let mut drawn = false;
        for w in pending {
            let Some(win) = self.win_mut(w) else {
                continue;
            };
            if let Some(d) = wait(win.titles.drawn_at, now) {
                next = Some(next.map_or(d, |n| n.min(d)));
                continue;
            }
            let changes = std::mem::take(&mut win.titles.pending);
            bars |= std::mem::take(&mut win.titles.pending_bars);
            win.titles.drawn_at = Some(now);
            let mapped = win.mapped;
            drawn = true;
            if changes.title || changes.app_id {
                self.sync_toplevel(w);
            }
            if changes.any() && mapped {
                self.redraw_caption(w);
                crate::taskpreview::retitled(self, w);
            }
        }
        if bars {
            self.redraw_taskbars();
        } else if drawn {
            // A task button's accessible name is the title, drawn or not.
            crate::access::touch(self);
        }
        if let Some(t) = self.titles.timer.take() {
            self.handle.remove(t);
        }
        if let Some(d) = next {
            self.titles.timer = Some(crate::timers::once(&self.handle, d, |state| {
                state.titles.timer = None;
                state.flush_titles();
            }));
        }
    }

    /// None waits, and none drew under `MIN_INTERVAL` ago.
    #[cfg(test)]
    pub fn title_draws_at_once(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|win| {
            !win.titles.pending.any() && wait(win.titles.drawn_at, Instant::now()).is_none()
        })
    }

    /// Whether a task button of `w` draws any of `c`. A group and a row of icons are named by the
    /// app.
    fn button_shows(&self, w: WindowId, c: Changes) -> bool {
        self.bars.iter().any(|b| {
            let button = b.slots.iter().find(|s| s.windows.contains(&w));
            button.is_some_and(|s| {
                c.icon || c.app_id || (c.title && s.windows.len() == 1 && !b.layout.icons_only)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE: Changes = Changes { title: true, app_id: false, icon: false };
    const APP_ID: Changes = Changes { title: false, app_id: true, icon: false };

    #[test]
    fn a_change_outlasts_the_ones_after_it_in_one_turn() {
        let app_id = Changes { app_id: true, ..Changes::default() };
        let mut c = TITLE;
        for then in [app_id, Changes::ICON, Changes::default()] {
            c.merge(then);
        }
        assert_eq!(c, Changes { title: true, app_id: true, icon: true });
    }

    #[test]
    fn a_new_title_or_app_id_is_a_change() {
        let mut seen = Seen::default();
        let both = Changes { title: true, app_id: true, icon: false };
        for (title, app_id, changes) in [
            ("one", "foot", both),
            ("one", "foot", Changes::default()),
            ("two", "foot", TITLE),
            ("two", "kitty", APP_ID),
            ("one", "foot", both),
        ] {
            assert_eq!(seen.note(title, app_id), changes, "{title}, {app_id}");
        }
        assert!(!Changes::default().any());
    }

    #[test]
    fn redraws_are_spaced_by_the_interval() {
        let t0 = Instant::now();
        assert_eq!(wait(None, t0), None, "a first change draws at once");
        assert_eq!(wait(Some(t0), t0), Some(MIN_INTERVAL));
        let later = t0 + Duration::from_millis(30);
        assert_eq!(wait(Some(t0), later), Some(Duration::from_millis(70)));
        assert_eq!(wait(Some(t0), t0 + MIN_INTERVAL), None);
        assert_eq!(wait(Some(t0), t0 + Duration::from_secs(5)), None);
    }

    #[test]
    fn a_title_set_before_the_window_maps_redraws_no_bar_once_it_maps() {
        // The new button's fade-in frames would count as draws.
        let config = "[effects]\nwindow_animation = false\ntask_button_slide = false\n";
        let config = crate::config::Config::parse(config).unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "editor", "one", (300, 200));
        let draws = |h: &crate::harness::Harness| h.state.bars[0].draws;
        let mapped = draws(&h);
        h.until("the titles drawn", |s| s.title_draws_at_once(t.id));
        assert_eq!(draws(&h), mapped, "the map drew the title");
        c.side.shells[t.shell].toplevel.set_title("two".into());
        h.roundtrip(&mut c);
        h.until("the titles drawn", |s| s.title_draws_at_once(t.id));
        assert_eq!(draws(&h), mapped + 1, "a title the button showed");
        h.state.config.taskbar.buttons = crate::config::TaskbarButtons::Combine;
        let other = h.map_titled(&mut c, "editor", "three", (300, 200));
        h.until("the titles drawn", |s| s.title_draws_at_once(other.id));
        assert_eq!(h.state.bars[0].slots.len(), 1, "one button holds both");
        // As a full bar's groups, which keep their label.
        h.state.bars[0].layout.icons_only = false;
        let grouped = draws(&h);
        c.side.shells[t.shell].toplevel.set_title("four".into());
        h.roundtrip(&mut c);
        h.until("the titles drawn", |s| s.title_draws_at_once(t.id));
        assert_eq!(draws(&h), grouped, "the button shows the program's name");
        for (n, change) in [(1, Changes::ICON), (2, APP_ID)] {
            h.state.retitled(t.id, change);
            h.until("the change drawn", |s| s.title_draws_at_once(t.id));
            assert_eq!(draws(&h), grouped + n, "{change:?}");
        }
    }

    #[test]
    fn a_caption_retitled_asks_for_frames_only_on_its_windows_output() {
        // The open animation would hold the window at opacity 0.
        let config = "[appearance]\ninterface = \"glass\"\n[effects]\nwindow_animation = false\n";
        let config = crate::config::Config::parse(config).unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "foot", 300, 200);
        let tree = h.state.win(t.id).unwrap().tree;
        let on: Vec<String> = h.state.scene.outputs_of(tree).iter().map(|o| o.name()).collect();
        assert_eq!(on, ["TEST-1"]);
        assert!(!h.state.button_shows(t.id, TITLE), "Glass bars draw no title");
        h.run_for(MIN_INTERVAL.as_millis() as u64 + 20);
        h.settle_animations();
        crate::backend::take_asks();
        h.state.retitled(t.id, TITLE);
        h.dispatch();
        assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"]);
    }
}
