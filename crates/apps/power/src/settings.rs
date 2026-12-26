use repriseconf::{get, key as k, lens, parse};
use toml_edit::DocumentMut;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Seconds; 0 disables.
    pub screen_off_after: i64,
    pub suspend_after: i64,
    pub battery_screen_off_after: i64,
    pub battery_suspend_after: i64,
    /// Percent; 0 is an alarm that is off.
    pub battery_low: i64,
    pub battery_critical: i64,
    pub critical_action: String,
    /// Hold the power saver profile from the low alarm's level until the battery charges or climbs above it.
    pub low_battery_saver: bool,
    pub lid_close: String,
    pub power_button: String,
    pub sleep_button: String,
    pub always_show_icon: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let c = repriseconf::config::Config::default();
        let on_battery = c.idle_for(true);
        Settings {
            screen_off_after: c.idle.screen_off_after.into(),
            suspend_after: c.idle.suspend_after.into(),
            battery_screen_off_after: on_battery.screen_off_after.into(),
            battery_suspend_after: on_battery.suspend_after.into(),
            battery_low: c.power.battery_low.into(),
            battery_critical: c.power.battery_critical.into(),
            critical_action: c.power.critical_action.name().into(),
            low_battery_saver: c.power.low_battery_saver,
            lid_close: c.power.lid_close.name().into(),
            power_button: c.power.power_button.name().into(),
            sleep_button: c.power.sleep_button.name().into(),
            always_show_icon: c.power.always_show_icon,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commands {
    pub standby: String,
    pub hibernate: String,
    pub poweroff: String,
}

impl Default for Commands {
    fn default() -> Self {
        Commands {
            standby: "systemctl suspend".into(),
            hibernate: "systemctl hibernate".into(),
            poweroff: "systemctl poweroff".into(),
        }
    }
}

impl Commands {
    /// The sleep `action` has no command, or one that asks logind, which says "no" or "na". Another
    /// program's command can always sleep. `can` is None when logind did not answer.
    pub fn cannot(&self, action: &str, can: impl FnOnce(&str) -> Option<String>) -> bool {
        let command = self.for_action(action).unwrap_or_default();
        let mut words = command.split_whitespace();
        let Some(program) = words.next() else {
            return true;
        };
        if !matches!(program.rsplit('/').next(), Some("systemctl" | "loginctl")) {
            return false;
        }
        let method = match words.find(|w| !w.starts_with('-')) {
            Some("suspend") => "CanSuspend",
            Some("hibernate") => "CanHibernate",
            Some("hybrid-sleep") => "CanHybridSleep",
            Some("suspend-then-hibernate") => "CanSuspendThenHibernate",
            _ => return false,
        };
        matches!(can(method).as_deref(), Some("no" | "na"))
    }

    /// A sleep that it [`Commands::cannot`] do becomes a shutdown, or the battery runs flat.
    pub fn critical_action<'a>(
        &self,
        action: &'a str,
        can: impl FnOnce(&str) -> Option<String>,
    ) -> &'a str {
        match matches!(action, "standby" | "hibernate") && self.cannot(action, can) {
            true => "turnoff",
            false => action,
        }
    }

    pub fn for_action(&self, action: &str) -> Option<String> {
        match action {
            "standby" => Some(self.standby.clone()),
            "hibernate" => Some(self.hibernate.clone()),
            "turnoff" => Some(self.poweroff.clone()),
            _ => None,
        }
    }

    /// What is left to run for a critical battery: the command, only when `ask` finds no compositor
    /// to do it, which closes the programs first and tries again what a hold refused.
    pub fn critical(
        &self,
        action: &str,
        ask: impl FnOnce(&str) -> zbus::Result<()>,
    ) -> Option<String> {
        let command = self.for_action(action)?;
        let e = ask(action).err()?;
        log::warn!("compositor did not take the critical battery's {action}: {e}");
        Some(command)
    }
}

/// `Err` when `text` is not TOML, a file half written among them: what the person chose is not
/// known then, and the defaults may hibernate the computer.
pub fn read(text: &str) -> Result<(Settings, Commands), String> {
    let doc = parse(text)?;
    Ok((settings(&doc), commands(&doc)))
}

/// What a file that does not parse still says, without the lines the parser stops at. A critical
/// action that got lost with them is `nothing`: no computer turns off on a guess.
pub fn read_in_part(text: &str) -> (Settings, Commands) {
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut doc = DocumentMut::new();
    for _ in 0..20 {
        let left = lines.concat();
        let at = match left.parse::<DocumentMut>() {
            Ok(d) => {
                doc = d;
                break;
            }
            Err(e) => e.span().map_or(0, |s| s.start).min(left.len()),
        };
        let mut ends = lines.iter().scan(0, |end, l| {
            *end += l.len();
            Some(*end)
        });
        let broken = ends.position(|end| at < end);
        lines.remove(broken.unwrap_or(lines.len() - 1));
    }
    let mut s = settings(&doc);
    let named = |l: &str| !l.trim_start().starts_with('#') && l.contains("critical_action");
    if get(&doc, &k("power", "critical_action")).is_none() && text.lines().any(named) {
        s.critical_action = "nothing".into();
    }
    (s, commands(&doc))
}

fn commands(doc: &DocumentMut) -> Commands {
    let mut c = Commands::default();
    let read = |name, into: &mut String| {
        if let Some(v) = get(doc, &k("power", name)).and_then(|i| i.as_str()) {
            *into = v.to_string();
        }
    };
    read("standby", &mut c.standby);
    read("hibernate", &mut c.hibernate);
    read("poweroff", &mut c.poweroff);
    c
}

type Field = repriseconf::fields::Field<Settings>;

/// The single place a key name appears, so `settings` and `save` agree.
fn fields() -> Vec<Field> {
    vec![
        Field::Int(k("idle", "screen_off_after"), lens!(screen_off_after)),
        Field::Int(k("idle", "suspend_after"), lens!(suspend_after)),
        Field::Int(k("idle.battery", "screen_off_after"), lens!(battery_screen_off_after)),
        Field::Int(k("idle.battery", "suspend_after"), lens!(battery_suspend_after)),
        Field::Int(k("power", "battery_low"), lens!(battery_low)),
        Field::Int(k("power", "battery_critical"), lens!(battery_critical)),
        Field::Text(k("power", "critical_action"), lens!(critical_action)),
        Field::Flag(k("power", "low_battery_saver"), lens!(low_battery_saver)),
        Field::Text(k("power", "lid_close"), lens!(lid_close)),
        Field::Text(k("power", "power_button"), lens!(power_button)),
        Field::Text(k("power", "sleep_button"), lens!(sleep_button)),
        Field::Flag(k("power", "always_show_icon"), lens!(always_show_icon)),
    ]
}

/// What the battery takes from `[idle]` where `[idle.battery]` leaves the key out, as
/// `IdleConfig` reads them.
fn shared() -> [Field; 2] {
    [
        Field::Int(k("idle", "screen_off_after"), lens!(battery_screen_off_after)),
        Field::Int(k("idle", "suspend_after"), lens!(battery_suspend_after)),
    ]
}

fn settings(doc: &DocumentMut) -> Settings {
    let mut s = Settings::default();
    repriseconf::fields::load(doc, &shared(), &mut s);
    repriseconf::fields::load(doc, &fields(), &mut s);
    s
}

/// A key `want` leaves at `base` stays as the file has it: another writer may have changed it.
/// `Err` when `text` does not parse, rather than replace a file the user is editing.
pub fn save(text: &str, want: &Settings, base: &Settings) -> Result<String, String> {
    repriseconf::change(text, |doc| {
        let (fields, have) = (fields(), settings(doc));
        repriseconf::fields::save(doc, &fields, want, base, &have, &Settings::default())?;
        // An `[idle]` time that came or went changes what a battery key left out means.
        for f in fields.iter().filter(|f| f.key().table == "idle.battery") {
            let meant = if f.same(want, base) { &have } else { want };
            if !f.same(&settings(doc), meant) {
                repriseconf::set(doc, f.key(), f.value(meant))?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
pub(crate) fn load(text: &str) -> Settings {
    read(text).unwrap().0
}

#[cfg(test)]
fn has(text: &str, key: &repriseconf::Key) -> bool {
    text.parse::<DocumentMut>()
        .ok()
        .and_then(|d| get(&d, key).map(toml_edit::Item::is_value))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_critical_battery_runs_the_chosen_command_only_past_the_compositor() {
        let text = "[power]\nstandby = \"nap\"\nhibernate = \"rest\"\npoweroff = \"end\"\n";
        let (_, c) = read(text).unwrap();
        for (action, runs) in [
            ("hibernate", Some("rest")),
            ("standby", Some("nap")),
            ("turnoff", Some("end")),
            ("nothing", None),
        ] {
            for taken in [true, false] {
                let mut asked = None;
                let got = c.critical(action, |a| {
                    asked = Some(a.to_string());
                    taken.then_some(()).ok_or(zbus::Error::Unsupported)
                });
                assert_eq!(got.as_deref(), runs.filter(|_| !taken), "{action}, taken: {taken}");
                assert_eq!(asked.as_deref(), runs.map(|_| action), "{action} asks the compositor");
            }
        }
    }

    #[test]
    fn load_gives_defaults_for_an_empty_file() {
        assert_eq!(load(""), Settings::default());
    }

    #[test]
    fn load_reads_every_key() {
        let s = load(
            "[idle]\nscreen_off_after = 60\nsuspend_after = 120\n\
             [idle.battery]\nscreen_off_after = 30\n\
             [power]\nbattery_low = 20\ncritical_action = \"standby\"\nalways_show_icon = true\n\
             low_battery_saver = false\n",
        );
        assert_eq!(s.screen_off_after, 60);
        assert_eq!(s.suspend_after, 120);
        assert_eq!(s.battery_screen_off_after, 30);
        assert_eq!(s.battery_suspend_after, 120);
        assert_eq!(s.battery_low, 20);
        assert_eq!(s.critical_action, "standby");
        assert!(s.always_show_icon);
        assert!(!s.low_battery_saver);
    }

    #[test]
    fn save_writes_only_what_changed_and_drops_defaults() {
        let text = "# mine\nterminal = \"foot\"\n\n[power]\nbattery_low = 20\n";
        let mut want = load(text);
        want.battery_low = 10;
        want.lid_close = "lock".into();
        want.battery_suspend_after = 600;
        let out = save(text, &want, &load(text)).unwrap();
        assert!(out.starts_with("# mine\nterminal = \"foot\"\n"), "{out}");
        assert!(!has(&out, &k("power", "battery_low")), "{out}");
        assert!(out.contains("lid_close = \"lock\""), "{out}");
        assert!(out.contains("[idle.battery]\nsuspend_after = 600"), "{out}");
        assert_eq!(load(&out), want);
    }

    #[test]
    fn a_picked_time_holds_and_moves_no_other() {
        // Screen off and suspend, plugged in and then on battery.
        let times = |s: &Settings| {
            [
                s.screen_off_after,
                s.suspend_after,
                s.battery_screen_off_after,
                s.battery_suspend_after,
            ]
        };
        const BATTERY_SLEEP: &str = "[idle.battery]\nsuspend_after = 0\n";
        for (text, at, pick, after, file) in [
            ("", 3, 0, [900, 0, 300, 0], BATTERY_SLEEP),
            (BATTERY_SLEEP, 3, 1200, [900, 0, 300, 1200], ""),
            ("", 1, 1800, [900, 1800, 300, 1200], "suspend_after = 1800\n"),
            ("[idle]\nsuspend_after = 1800\n", 3, 1200, [900, 1800, 300, 1200], "= 1200\n"),
            ("[idle]\nsuspend_after = 1800\n", 1, 0, [900, 0, 300, 1800], "= 1800\n"),
            ("[idle]\nscreen_off_after = 0\n", 1, 60, [0, 60, 0, 1200], "= 60\n"),
        ] {
            let base = load(text);
            let mut want = base.clone();
            *[
                &mut want.screen_off_after,
                &mut want.suspend_after,
                &mut want.battery_screen_off_after,
                &mut want.battery_suspend_after,
            ][at] = pick;
            let out = save(text, &want, &base).unwrap();
            assert_eq!(times(&load(&out)), after, "{text} -> {out}");
            assert!(out.contains(file), "{text} -> {out}");
            let c = repriseconf::config::Config::parse(&out).unwrap();
            let (ac, battery) = (c.idle_for(false), c.idle_for(true));
            let read = [ac, battery].map(|i| [i.screen_off_after, i.suspend_after]);
            assert_eq!(read.concat(), after.map(|t| t as u32), "the desktop reads the same: {out}");
        }
    }

    #[test]
    fn commands_come_from_power_with_defaults() {
        let (_, c) = read("[power]\nhibernate = \"zzz\"\n").unwrap();
        assert_eq!(c.hibernate, "zzz");
        assert_eq!(c.standby, "systemctl suspend");
        assert_eq!(c.for_action("hibernate").as_deref(), Some("zzz"));
        assert_eq!(c.for_action("nothing"), None);
    }

    #[test]
    fn a_critical_sleep_that_the_computer_cannot_do_becomes_a_shutdown() {
        let logind = Commands::default();
        for (action, answer, does) in [
            ("hibernate", Some("na"), "turnoff"),
            ("standby", Some("no"), "turnoff"),
            ("hibernate", Some("yes"), "hibernate"),
            ("standby", Some("challenge"), "standby"),
            ("hibernate", None, "hibernate"),
            ("turnoff", Some("na"), "turnoff"),
            ("nothing", Some("na"), "nothing"),
        ] {
            let did = logind.critical_action(action, |_| answer.map(str::to_string));
            assert_eq!(did, does, "{action}, logind says {answer:?}");
        }
        for (command, asks, does) in [
            ("systemctl suspend", Some("CanSuspend"), "turnoff"),
            ("/usr/bin/loginctl hibernate", Some("CanHibernate"), "turnoff"),
            ("systemctl -i hybrid-sleep", Some("CanHybridSleep"), "turnoff"),
            ("systemctl suspend-then-hibernate", Some("CanSuspendThenHibernate"), "turnoff"),
            ("systemctl start my-sleep", None, "own"),
            ("my-sleep hibernate", None, "own"),
            (" ", None, "turnoff"),
        ] {
            for action in ["standby", "hibernate"] {
                let [standby, hibernate] = [command.into(), command.into()];
                let own = Commands { standby, hibernate, ..Commands::default() };
                let mut asked = None;
                let did = own.critical_action(action, |m| {
                    asked = Some(m.to_string());
                    Some("na".to_string())
                });
                assert_eq!(asked.as_deref(), asks, "{command:?}");
                assert_eq!(did, if does == "own" { action } else { does }, "{command:?}");
            }
        }
    }

    #[test]
    fn a_broken_file_still_says_what_its_whole_lines_say() {
        let kept = "[power]\ncritical_action = \"standby\"\nstandby = \"nap\"\n";
        for (text, action) in [
            (format!("[input]\nrepeat_rate = = 3\n{kept}"), "standby"),
            (format!("{kept}[idle\nsuspend_after = 5\n"), "standby"),
            (format!("{kept}battery_low = \"2"), "standby"),
            (format!("{kept}critical_action = \"turnoff\"\n"), "standby"),
            ("[power]\ncritical_action = \"stan\n".into(), "nothing"),
            ("[power\ncritical_action = \"standby\"\n".into(), "nothing"),
            ("= \n".repeat(30) + kept, "nothing"),
            ("[power\n# critical_action = \"nothing\"\n".into(), "hibernate"),
        ] {
            assert!(read(&text).is_err(), "{text}");
            assert_eq!(read_in_part(&text).0.critical_action, action, "{text}");
        }
        let (_, c) = read_in_part(&format!("= \n{kept}"));
        assert_eq!(c.standby, "nap");
    }

    #[test]
    fn save_refuses_a_broken_file() {
        let def = Settings::default();
        assert!(save("[power\n", &def, &def).is_err());
    }

    #[test]
    fn save_leaves_an_unchanged_file_alone() {
        let text = "[power]\nbattery_low = 20   # keep\n";
        assert_eq!(save(text, &load(text), &load(text)).unwrap(), text);
    }

    #[test]
    fn save_leaves_a_key_another_writer_changed_meanwhile() {
        let opened = "[idle]\nscreen_off_after = 900\n[power]\nbattery_low = 10\n";
        let base = load(opened);
        let mut want = base.clone();
        want.lid_close = "hibernate".into();
        let edited = "[idle]\nscreen_off_after = 600\n[power]\nbattery_low = 20\n";
        let out = save(edited, &want, &base).unwrap();
        let got = load(&out);
        assert_eq!(got.screen_off_after, 600, "{out}");
        assert_eq!(got.battery_low, 20, "{out}");
        assert_eq!(got.lid_close, "hibernate", "{out}");
    }
}
