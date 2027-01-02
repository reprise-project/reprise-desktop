//! The entry that names a window whose class has none ([`crate::window::Window::entry_app`]): the
//! one that a person started. A terminal, Steam and Wine keep what they start in their own scope,
//! so a start names only the windows of the class that its first window had.

use crate::compositor::State;
use crate::window::{Window, WindowId};
use crate::xwayland::Managed;
use reprisebus::mutex::lock;
use std::sync::Mutex;
use std::time::Instant;

struct Start {
    /// The app scope, which has the entry's id in its name.
    unit: String,
    at: Instant,
    /// The class of its first window.
    class: Option<String>,
}

/// Every start whose scope still runs.
static STARTS: Mutex<Vec<Start>> = Mutex::new(Vec::new());

/// Records a person's start of the entry that app scope `unit` is named after.
pub fn record(unit: String) {
    let slice = reprisebus::appslice::own_slice();
    let mut starts = lock(&STARTS);
    // A scope comes a moment after its start.
    starts
        .retain(|s| s.at.elapsed() < crate::mapfocus::LAUNCH_GRACE || slice.join(&s.unit).exists());
    starts.push(Start { unit, at: Instant::now(), class: None });
}

/// The start in one of `units` whose first window has the class `class`, this one if none came.
pub(crate) fn start_of(units: &[String], class: &str) -> Option<String> {
    let mut starts = lock(&STARTS);
    let start = starts.iter_mut().find(|s| units.contains(&s.unit))?;
    // The box that Proton shows with zenity before each game is named and leaves the class open.
    if start.class.is_none() && class != "zenity" {
        start.class = Some(class.to_string());
    }
    start.class.as_deref().is_none_or(|first| first == class).then(|| start.unit.clone())
}

impl State {
    /// Settles which start names `w`, as it maps.
    pub(crate) fn name_by_start(&mut self, w: WindowId) {
        // A splash screen or a menu is not the first window.
        let window = |x: &&Window| !x.override_redirect && x.x11_kind() == Managed::Normal;
        let Some(win) = self.win(w).filter(window) else {
            return;
        };
        let runs_in =
            self.client_pid(w).and_then(|p| crate::sandbox::app_scope(p, &self.xwayland.proc));
        let units: Vec<String> = self.start_mark(w).into_iter().chain(runs_in).collect();
        let entry = start_of(&units, &win.app_id())
            .and_then(|unit| reprisebus::peer::scope_app(&unit))
            // Wine's loader for a program file and its like.
            .filter(|app| {
                let entry = reprisefs::apps::entry_named(&self.app_index, app);
                entry.is_some_and(|e| e.shown)
            });
        if let Some(win) = self.win_mut(w) {
            win.started_as = entry;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::{Harness, app};
    use reprisefs::apps::AppEntry;

    fn unit(entry: &str) -> String {
        format!("app-reprise-{entry}-startname.scope")
    }

    #[test]
    fn a_start_names_the_windows_of_its_first_ones_class_while_that_has_no_entry() {
        let (mut h, _other) = Harness::new().screen_and_client();
        h.state.app_index = [
            "racer", "synth", "cards", "office", "foot", "steam", "maze", "chess", "setup", "wine",
        ]
        .map(|id| AppEntry { shown: id != "wine", ..app(&format!("{id}.desktop"), id, "x") })
        .into();
        // The class of each window of the start and the app id it goes by.
        let rows: [(&str, &[(&str, &str)]); 10] = [
            ("racer", &[("Racer 0.8", "racer"), ("Racer 0.8", "racer"), ("Editor", "Editor")]),
            ("synth", &[("", "synth"), ("", "synth")]),
            ("cards", &[("Toplevel", "cards"), ("Cards", "Cards"), ("Toplevel", "cards")]),
            ("office", &[("", "office"), ("soffice", "soffice")]),
            ("foot", &[("foot", "foot"), ("XLogo", "XLogo")]),
            (
                "steam",
                &[("zenity", "steam"), ("steam", "steam"), ("steam_app_620", "steam_app_620")],
            ),
            ("maze", &[("zenity", "maze"), ("steam_app_default", "maze"), ("zenity", "zenity")]),
            ("chess", &[("zenity", "chess"), ("steam_app_default", "chess")]),
            ("setup", &[("zenity", "setup")]),
            ("wine", &[("notepad.exe", "notepad.exe")]),
        ];
        for (entry, _) in rows {
            super::record(unit(entry));
        }
        // They all run at once, and each shows its next window once its last one is gone.
        for i in 0..3 {
            for (entry, windows) in rows {
                let Some((class, name)) = windows.get(i) else {
                    continue;
                };
                let mut c = h.connect_from(i32::MAX - 1200 - i as i32, &unit(entry));
                let w = h.map_toplevel(&mut c, class, 300, 200);
                let win = h.state.win(w.id).unwrap();
                assert_eq!(win.entry_app(&h.state.app_index), *name, "{entry}, window {i}");
                let listed = h.state.windows_by_app().into_iter().find(|l| l.id == w.id.raw());
                assert_eq!(listed.unwrap().app_id, *class, "the portal's; {entry}, window {i}");
                c.destroy(w);
                h.roundtrip(&mut c);
            }
        }
    }

    #[test]
    fn an_x11_window_is_named_by_the_scope_of_its_process_past_a_splash_screen() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.app_index = vec![app("tracks.desktop", "Tracks", "x")];
        let x = h.connect_x11();
        h.state.xwayland.proc = crate::sandbox::test_proc(&unit("tracks"), None);
        super::record(unit("tracks"));
        h.map_x11_override_deaf(&x, 50, 50);
        let splash: &[_] = &[("_NET_WM_WINDOW_TYPE", &["_NET_WM_WINDOW_TYPE_SPLASH"][..])];
        h.map_x11_atoms(&x, "", (50, 50), splash);
        let w = h.map_x11(&x, "tim-tracks-Main", 400, 300);
        let name = |h: &Harness| h.state.win(w).unwrap().entry_app(&h.state.app_index);
        assert_eq!(name(&h), "tracks");
        let class = Some("tim-tracks-Main".into());
        let installed = AppEntry { startup_wm_class: class, ..app("other.desktop", "Other", "x") };
        h.state.app_index.push(installed);
        assert_eq!(name(&h), "tim-tracks-Main", "the entry of its class comes first");
    }
}
