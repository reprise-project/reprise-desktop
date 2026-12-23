//! The Start panel's pinned programs and recent launches (desktop file ids),
//! persisted in `state.toml`. The default web browser is pinned first until the user unpins it.

use reprisefs::apps::{AppEntry, DesktopId};
use std::collections::HashMap;

pub const HISTORY: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launches {
    pub pins: Vec<DesktopId>,
    pub recent: Vec<DesktopId>,
    /// The default web browser, which the host sets before it lists the pins.
    pub browser: Option<DesktopId>,
    /// The user unpinned the default browser: it shows only as one of `pins`.
    pub browser_unpinned: bool,
}

impl Launches {
    /// The lists `state.toml` holds; a name no desktop file can have is dropped.
    pub fn from_saved(pins: &[String], recent: &[String], browser_unpinned: bool) -> Launches {
        let ids = |v: &[String]| {
            v.iter()
                .filter_map(|s| DesktopId::from_file_name(s))
                .collect()
        };
        Launches {
            pins: ids(pins),
            recent: ids(recent),
            browser: None,
            browser_unpinned,
        }
    }

    /// The pins in their order: the default browser first, unless unpinned or among `pins`.
    fn shown_pins(&self) -> impl Iterator<Item = &DesktopId> {
        let browser =
            (self.browser.as_ref()).filter(|b| !self.browser_unpinned && !self.pins.contains(b));
        browser.into_iter().chain(&self.pins)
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
        self.shown_pins()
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
        if self.browser.as_ref() == Some(id) {
            self.browser_unpinned = true;
        }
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
        self.shown_pins().any(|p| p == id)
    }
}

/// The programs sharing a name in [`Launches::frequent`]: their launches and newest launch's age
/// together, and the row's index into `apps` with its own.
struct Named {
    launches: (usize, usize),
    row: (usize, (usize, usize)),
}

/// The Start panel's first-run rows: Reprise's own programs, then the terminal `terminal` (the
/// config's command) starts, or the first terminal emulator when no shown entry runs it. An entry
/// runs it when the command's non-option words, after a leading `env` and its settings, appear in
/// order in the entry's `Exec=` (field codes dropped, programs compared by file name); failing
/// that, when the entry's program is the command's.
pub fn starters(apps: &[AppEntry], terminal: &str) -> Vec<usize> {
    let mut out: Vec<usize> = [
        "reprise-explorer.desktop",
        "reprise-notepad.desktop",
        "reprise-settings.desktop",
    ]
    .iter()
    .filter_map(|id| apps.iter().position(|a| a.id == *id && a.shown))
    .collect();
    let mut configured = command_words(terminal);
    configured.retain(|w| !w.starts_with('-'));
    let terminals =
        || (0..apps.len()).filter(|&i| apps[i].shown && apps[i].in_category("TerminalEmulator"));
    let runs = |exec: &str| {
        let mut words = command_words(exec).into_iter();
        !configured.is_empty() && configured.iter().all(|c| words.any(|w| w == *c))
    };
    let same_program = |exec: &str| {
        configured
            .first()
            .is_some_and(|p| command_words(exec).first() == Some(p))
    };
    if let Some(t) = terminals()
        .find(|&i| runs(&apps[i].exec_line))
        .or_else(|| terminals().find(|&i| same_program(&apps[i].exec_line)))
        .or_else(|| terminals().next())
    {
        out.push(t);
    }
    out
}

/// `exec`'s arguments past a leading `env` with its options and `NAME=VALUE` settings, the
/// program by its file name.
fn command_words(exec: &str) -> Vec<String> {
    let name = |w: &str| w.rsplit('/').next().unwrap_or_default().to_owned();
    let mut argv = reprisefs::apps::exec_argv(exec);
    if argv.first().is_some_and(|w| name(w) == "env") {
        let mut i = 1;
        while let Some(w) = argv.get(i).map(String::as_str) {
            match w {
                "-u" | "-C" | "--unset" | "--chdir" => i += 2,
                "--" => {
                    i += 1;
                    break;
                }
                _ if w.starts_with('-') || w.contains('=') => i += 1,
                _ => break,
            }
        }
        argv.drain(..i.min(argv.len()));
    }
    if let Some(program) = argv.first_mut() {
        *program = name(program);
    }
    argv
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
            origin: None,
            added_from: None,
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
    fn the_default_browser_is_pinned_first_until_unpinned() {
        let apps = [app("a.desktop"), app("firefox.desktop")];
        let firefox: DesktopId = "firefox.desktop".parse().unwrap();
        let mut l = Launches::default();
        l.pin(&"a.desktop".parse().unwrap());
        l.record(&firefox);
        l.browser = Some(firefox.clone());
        assert_eq!(l.pinned(&apps), [1, 0], "the browser above the pins");
        assert!(l.is_pinned(&firefox));
        assert_eq!(l.frequent(&apps, 10), [] as [usize; 0], "not also frequent");
        l.unpin(&firefox);
        assert_eq!(l.pinned(&apps), [0]);
        assert!(l.browser_unpinned, "remembered");
        l.pin(&firefox);
        assert_eq!(l.pinned(&apps), [0, 1], "pinned again, it goes last");
        l.browser_unpinned = false;
        assert_eq!(l.pinned(&apps), [0, 1], "a pin of its own shows once");
    }

    #[test]
    fn a_saved_name_no_desktop_file_can_have_is_dropped() {
        let saved = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let l = Launches::from_saved(
            &saved(&["a.desktop", "a"]),
            &saved(&[".x.desktop", "b.desktop"]),
            false,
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
        let flatpak = |id: &str| {
            format!("/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=x {id} @@u %U @@")
        };
        let apps = [
            terminal("Alacritty.desktop", "alacritty"),
            terminal("reprise-terminal.desktop", "reprise-terminal"),
            terminal("foot.desktop", "/usr/bin/foot --server=no"),
            terminal(
                "com.raggesilver.BlackBox.desktop",
                &flatpak("com.raggesilver.BlackBox"),
            ),
            terminal(
                "org.wezfurlong.wezterm.desktop",
                &flatpak("org.wezfurlong.wezterm"),
            ),
            terminal("kitty.desktop", "kitty"),
        ];
        assert_eq!(starters(&apps, "reprise-terminal"), [1]);
        assert_eq!(starters(&apps, "foot"), [2]);
        assert_eq!(starters(&apps, "flatpak run org.wezfurlong.wezterm"), [4]);
        assert_eq!(starters(&apps, "foot -e"), [2], "its options aside");
        assert_eq!(
            starters(&apps, "env FOO=1 /usr/bin/kitty --single-instance"),
            [5]
        );
        assert_eq!(starters(&apps, "env -u FOO -i kitty"), [5]);
        assert_eq!(
            starters(&apps, "foot --app-id x"),
            [2],
            "an option's value aside"
        );
        assert_eq!(starters(&apps, "xterm"), [0]);
    }
}
