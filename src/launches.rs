//! The Glass Start menu's pinned programs and recent launches (desktop file ids),
//! persisted in `state.toml`.

use reprisefs::apps::{AppEntry, DesktopId};
use std::collections::HashMap;

pub const HISTORY: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launches {
    pub pins: Vec<DesktopId>,
    pub recent: Vec<DesktopId>,
}

impl Launches {
    /// The lists `state.toml` holds; a name no desktop file can have is dropped.
    pub fn from_saved(pins: &[String], recent: &[String]) -> Launches {
        let ids = |v: &[String]| {
            v.iter()
                .filter_map(|s| DesktopId::from_file_name(s))
                .collect()
        };
        Launches {
            pins: ids(pins),
            recent: ids(recent),
        }
    }

    pub fn record(&mut self, id: &DesktopId) {
        self.recent.insert(0, id.clone());
        self.recent.truncate(HISTORY);
    }

    /// Indices into `apps` of the `n` most launched shown programs that are not pinned: most
    /// launches first, ties to the newest. Programs sharing a name are one row, as in the menus:
    /// their launches add up, the row is the one launched most (ties to the newest), and a pin on
    /// any of them keeps the name out.
    pub fn frequent(&self, apps: &[AppEntry], n: usize) -> Vec<usize> {
        let mut launched: HashMap<usize, (usize, usize)> = HashMap::new();
        for (age, id) in self.recent.iter().enumerate() {
            let Some(i) = apps.iter().position(|a| a.id == *id && a.shown) else {
                continue;
            };
            launched.entry(i).or_insert((0, age)).0 += 1;
        }
        let rank = |&(c, age): &(usize, usize)| (std::cmp::Reverse(c), age);
        let mut names: HashMap<&str, Named> = HashMap::new();
        for (i, launches) in launched {
            let g = (names.entry(apps[i].name.as_str())).or_insert(Named {
                launches: (0, launches.1),
                row: (i, launches),
            });
            g.launches = (g.launches.0 + launches.0, g.launches.1.min(launches.1));
            if rank(&launches) < rank(&g.row.1) {
                g.row = (i, launches);
            }
        }
        let pinned = |name: &str| (apps.iter()).any(|a| a.name == name && self.is_pinned(&a.id));
        let mut ranked: Vec<Named> = (names.into_iter())
            .filter(|(name, _)| !pinned(name))
            .map(|(_, g)| g)
            .collect();
        ranked.sort_by_key(|g| rank(&g.launches));
        ranked.into_iter().map(|g| g.row.0).take(n).collect()
    }

    pub fn pinned(&self, apps: &[AppEntry]) -> Vec<usize> {
        self.pins
            .iter()
            .filter_map(|id| apps.iter().position(|a| &a.id == id))
            .collect()
    }

    pub fn pin(&mut self, id: &DesktopId) {
        if !self.is_pinned(id) {
            self.pins.push(id.clone());
        }
    }

    pub fn unpin(&mut self, id: &DesktopId) {
        self.pins.retain(|p| p != id);
    }

    /// Drops the launches of `id` and of every program in `apps` sharing its name, which
    /// [`Launches::frequent`] counts as one.
    pub fn forget(&mut self, apps: &[AppEntry], id: &DesktopId) {
        let name = |id: &DesktopId| apps.iter().find(|a| a.id == *id).map(|a| &a.name);
        let gone = name(id);
        self.recent
            .retain(|r| r != id && (gone.is_none() || name(r) != gone));
    }

    pub fn is_pinned(&self, id: &DesktopId) -> bool {
        self.pins.iter().any(|p| p == id)
    }
}

/// The programs sharing a name in [`Launches::frequent`]: their launches and newest launch's age
/// together, and the row's index into `apps` with its own.
struct Named {
    launches: (usize, usize),
    row: (usize, (usize, usize)),
}

/// The Start panel's first-run rows: Reprise's own programs, then the terminal `terminal` (the
/// config's command) starts, or the first terminal emulator when no shown entry runs it.
pub fn starters(apps: &[AppEntry], terminal: &str) -> Vec<usize> {
    let mut out: Vec<usize> = [
        "reprise-explorer.desktop",
        "reprise-notepad.desktop",
        "reprise-settings.desktop",
    ]
    .iter()
    .filter_map(|id| apps.iter().position(|a| a.id == *id && a.shown))
    .collect();
    let program = |exec: &str| {
        let (p, _) = reprisefs::apps::exec_program_and_rest(exec);
        p.rsplit('/').next().unwrap_or_default().to_owned()
    };
    let configured = program(terminal);
    let terminals =
        || (0..apps.len()).filter(|&i| apps[i].shown && apps[i].in_category("TerminalEmulator"));
    if let Some(t) = terminals()
        .find(|&i| !configured.is_empty() && program(&apps[i].exec_line) == configured)
        .or_else(|| terminals().next())
    {
        out.push(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> AppEntry {
        AppEntry {
            plain_name: None,
            name: id.parse::<DesktopId>().unwrap().stem().into(),
            exec_line: id.into(),
            terminal: false,
            id: id.parse().unwrap(),
            icon: None,
            startup_wm_class: None,
            categories: Vec::new(),
            mime_types: Vec::new(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
        }
    }

    #[test]
    fn frequent_ranks_by_count_then_recency() {
        let apps = [app("a.desktop"), app("b.desktop"), app("c.desktop")];
        let mut l = Launches::default();
        for id in ["a.desktop", "b.desktop", "b.desktop", "c.desktop"] {
            l.record(&id.parse().unwrap());
        }
        assert_eq!(l.frequent(&apps, 10), [1, 2, 0]);
    }

    #[test]
    fn frequent_skips_pins_and_ids_no_longer_installed() {
        let apps = [app("a.desktop"), app("b.desktop")];
        let mut l = Launches::default();
        for id in ["gone.desktop", "a.desktop", "b.desktop"] {
            l.record(&id.parse().unwrap());
        }
        l.pin(&"a.desktop".parse().unwrap());
        assert_eq!(l.frequent(&apps, 10), [1]);
    }

    #[test]
    fn same_named_programs_are_one_row_the_most_launched_and_a_pin_on_either_hides_it() {
        let named = |id, name: &str| AppEntry {
            name: name.into(),
            ..app(id)
        };
        let apps = [
            named("org.gnome.Calculator.desktop", "Calculator"),
            app("b.desktop"),
            named("reprise-calc.desktop", "Calculator"),
        ];
        let mut l = Launches::default();
        for id in [
            "org.gnome.Calculator.desktop",
            "org.gnome.Calculator.desktop",
            "b.desktop",
            "b.desktop",
            "reprise-calc.desktop",
        ] {
            l.record(&id.parse().unwrap());
        }
        assert_eq!(
            l.frequent(&apps, 10),
            [0, 1],
            "one Calculator row, the one launched twice, with three launches"
        );
        l.record(&"reprise-calc.desktop".parse().unwrap());
        assert_eq!(l.frequent(&apps, 10), [2, 1], "a tie goes to the newest");
        l.pin(&"reprise-calc.desktop".parse().unwrap());
        assert_eq!(
            l.frequent(&apps, 10),
            [1],
            "a pinned Calculator hides the row"
        );
        l.unpin(&"reprise-calc.desktop".parse().unwrap());
        l.pin(&"org.gnome.Calculator.desktop".parse().unwrap());
        assert_eq!(l.frequent(&apps, 10), [1], "whichever of them is pinned");
        l.unpin(&"org.gnome.Calculator.desktop".parse().unwrap());
        l.forget(&apps, &"reprise-calc.desktop".parse().unwrap());
        assert_eq!(
            l.frequent(&apps, 10),
            [1],
            "removed, both Calculators' launches go"
        );
    }

    #[test]
    fn pins_resolve_in_order_and_skip_missing() {
        let apps = [app("a.desktop"), app("b.desktop")];
        let mut l = Launches::default();
        l.pin(&"b.desktop".parse().unwrap());
        l.pin(&"gone.desktop".parse().unwrap());
        l.pin(&"a.desktop".parse().unwrap());
        l.pin(&"b.desktop".parse().unwrap());
        assert_eq!(l.pinned(&apps), [1, 0]);
    }

    #[test]
    fn a_saved_name_no_desktop_file_can_have_is_dropped() {
        let saved = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let l = Launches::from_saved(
            &saved(&["a.desktop", "a"]),
            &saved(&[".x.desktop", "b.desktop"]),
        );
        assert_eq!(l.pins, ["a.desktop"]);
        assert_eq!(l.recent, ["b.desktop"]);
    }

    #[test]
    fn history_keeps_the_newest_hundred_and_forget_drops_every_launch() {
        let mut l = Launches::default();
        for k in 0..120 {
            l.record(&format!("{k}.desktop").parse().unwrap());
        }
        assert_eq!(l.recent.len(), HISTORY);
        assert_eq!(l.recent[0], "119.desktop");
        l.record(&"x.desktop".parse().unwrap());
        l.record(&"x.desktop".parse().unwrap());
        l.forget(&[], &"x.desktop".parse().unwrap());
        assert!(!l.recent.iter().any(|i| i == "x.desktop"));
    }

    #[test]
    fn starters_list_the_installed_own_programs_then_a_terminal() {
        let mut term = app("foot.desktop");
        term.categories = vec!["TerminalEmulator".into()];
        let apps = [
            term,
            app("reprise-settings.desktop"),
            app("reprise-explorer.desktop"),
        ];
        assert_eq!(starters(&apps, "reprise-terminal"), [2, 1, 0]);
    }

    #[test]
    fn the_starter_terminal_is_the_one_the_config_names() {
        let terminal = |id: &str, exec: &str| {
            let mut a = app(id);
            a.categories = vec!["TerminalEmulator".into()];
            a.exec_line = exec.into();
            a
        };
        let apps = [
            terminal("Alacritty.desktop", "alacritty"),
            terminal("reprise-terminal.desktop", "reprise-terminal"),
            terminal("foot.desktop", "/usr/bin/foot --server=no"),
        ];
        assert_eq!(starters(&apps, "reprise-terminal"), [1]);
        assert_eq!(starters(&apps, "foot -e"), [2]);
        assert_eq!(starters(&apps, "kitty"), [0]);
    }
}
