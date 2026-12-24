//! Saved monitor arrangements in `$XDG_STATE_HOME/reprise/displays.toml`, one per set of
//! connected monitors (`monitor_ids`): which are on, their modes, places, scales, rotations and
//! the primary. The compositor saves the connected set's layout each time `[[outputs]]` takes
//! effect or the display switcher or output management changes the monitors, and puts it back
//! over `[[outputs]]` when that set connects again. A set saved copying or with a monitor off also
//! keeps its last side-by-side arrangement, which Extend goes back to. The file carries the `[[outputs]]` fingerprint
//! it was saved under: a different one (an edit while Reprise was not running) hides every
//! layout, and the next save drops them.

use std::path::PathBuf;

use reprisekit::tr;
use serde::{Deserialize, Serialize};

use crate::config::{OutputConfig, OutputMode, Transform, VrrPolicy};

pub fn path() -> PathBuf {
    reprisexdg::state_home()
        .unwrap_or_default()
        .join("reprise")
        .join("displays.toml")
}

/// Whether `connector` drives a laptop's or tablet's own panel.
pub fn is_built_in(connector: &str) -> bool {
    ["eDP-", "LVDS-", "DSI-"]
        .iter()
        .any(|p| connector.starts_with(p))
}

/// Dots per inch from which a monitor starts at scale 2.
const DENSE_DPI: f64 = 190.0;
/// The smallest desktop scale 2 may leave, in logical pixels: long side, short side.
const ROOMY: (i32, i32) = (1280, 720);
/// Sizes in mm that are an EDID's aspect ratio, not a measure.
const ASPECT_SIZES: [(i32, i32); 6] = [
    (16, 9),
    (16, 10),
    (160, 90),
    (160, 100),
    (1600, 900),
    (1600, 1000),
];

/// The scale a monitor `mm` large starts `mode` at while neither a saved layout nor
/// [`OutputConfig::set_scale`] gives one: 2 on a dense one
/// whose desktop stays roomy, else 1. A `mm` of 0, as on a virtual output, gives 1.
pub fn default_scale(mode: (i32, i32), mm: (i32, i32)) -> f32 {
    if mm.0 <= 0 || mm.1 <= 0 || ASPECT_SIZES.contains(&mm) {
        return 1.0;
    }
    let diagonal = |(w, h): (i32, i32)| f64::from(w).hypot(f64::from(h));
    let dpi = diagonal(mode) / diagonal(mm) * 25.4;
    let (long, short) = (mode.0.max(mode.1) / 2, mode.0.min(mode.1) / 2);
    match dpi >= DENSE_DPI && long >= ROOMY.0 && short >= ROOMY.1 {
        true => 2.0,
        false => 1.0,
    }
}

/// One connected monitor as its EDID and connector name it.
#[derive(Clone, Copy, Debug)]
pub struct Monitor<'a> {
    pub connector: &'a str,
    pub make: &'a str,
    pub model: &'a str,
    pub serial: &'a str,
}

/// Smithay fills a field the EDID lacks with "Unknown".
fn known(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty() && s != "Unknown"
}

/// Each monitor's name, in `monitors`' order, as every list of screens shows it: its own name
/// ([`own_name`]); a name two monitors share gets each one's connector.
pub fn names(monitors: &[Monitor]) -> Vec<String> {
    let base: Vec<String> = monitors.iter().map(own_name).collect();
    base.iter()
        .zip(monitors)
        .map(|(n, m)| match base.iter().filter(|b| *b == n).count() > 1 {
            true => tr!(
                "display-name-connector",
                name = n.as_str(),
                connector = m.connector
            ),
            false => n.clone(),
        })
        .collect()
}

/// "Built-in display" for a laptop's own panel, else the model, the make or the connector.
fn own_name(m: &Monitor) -> String {
    if is_built_in(m.connector) {
        tr!("display-built-in")
    } else if known(m.model) {
        m.model.trim().to_string()
    } else if known(m.make) {
        m.make.trim().to_string()
    } else {
        m.connector.to_string()
    }
}

/// The bytes at the end of `name`, `m`'s entry in [`names`], that tell it from other monitors:
/// what follows its own name, or the whole name when that is the connector.
pub fn telling_end(m: &Monitor, name: &str) -> usize {
    let own = own_name(m);
    match name.strip_prefix(own.as_str()) {
        Some("") if own == m.connector => name.len(),
        Some(rest) => rest.len(),
        None => 0,
    }
}

/// Each monitor's id, in `monitors`' order: make, model and serial from the EDID, else the
/// connector name; monitors that would share an id each get their connector appended.
pub fn monitor_ids(monitors: &[Monitor]) -> Vec<String> {
    let base: Vec<String> = monitors
        .iter()
        .map(|m| {
            if [m.make, m.model, m.serial].iter().any(|f| known(f)) {
                let f = |s: &str| {
                    if known(s) {
                        s.trim().to_string()
                    } else {
                        String::new()
                    }
                };
                format!("{}|{}|{}", f(m.make), f(m.model), f(m.serial))
            } else {
                m.connector.to_string()
            }
        })
        .collect();
    base.iter()
        .zip(monitors)
        .map(|(id, m)| {
            if base.iter().filter(|b| *b == id).count() > 1 {
                format!("{id}|{}", m.connector)
            } else {
                id.clone()
            }
        })
        .collect()
}

/// The id a place on a monitor (a desktop icon, a widget) is saved under: an EDID id from
/// [`monitor_ids`] with its connector appended when it has none, so one of two identical monitors
/// is told apart whether or not the other was connected when it was saved.
pub fn saved_id(id: &str, connector: &str) -> String {
    match id.matches('|').count() {
        2 => format!("{id}|{connector}"),
        _ => id.to_string(),
    }
}

/// Which of the connected monitors, `(id, connector)` with ids from [`monitor_ids`] or
/// [`saved_id`], a saved id names: the same id; else the same monitor on the connector the saved
/// id carries; else the only connected monitor that is the same monitor. Two monitors of one
/// model change ids as the other comes and goes, so an exact match alone loses them.
pub fn find_saved(saved: &str, connected: &[(&str, &str)]) -> Option<usize> {
    if let Some(i) = connected.iter().position(|(id, _)| *id == saved) {
        return Some(i);
    }
    let (monitor, on) = match saved.rsplit_once('|') {
        Some((m, c)) if saved.matches('|').count() == 3 => (m, Some(c)),
        _ => (saved, None),
    };
    let same: Vec<usize> = (0..connected.len())
        .filter(|&i| {
            let (id, connector) = connected[i];
            let bare = id.strip_suffix(connector).and_then(|s| s.strip_suffix('|'));
            bare.unwrap_or(id) == monitor
        })
        .collect();
    (same.iter().copied())
        .find(|&i| on == Some(connected[i].1))
        .or_else(|| (same.len() == 1).then(|| same[0]))
}

/// What one monitor of a saved arrangement runs.
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorLayout {
    pub enabled: bool,
    /// On a disabled monitor, the mode it comes back on in; None when none was saved for it.
    pub mode: Option<OutputMode>,
    /// Top-left in the layout, logical pixels.
    pub position: (i32, i32),
    pub scale: f32,
    pub transform: Transform,
    pub primary: bool,
}

/// One set's arrangement: monitor ids with what each runs, sorted by id.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub monitors: Vec<(String, MonitorLayout)>,
    /// While `monitors` is not side by side (`side_by_side`), the set's last arrangement that was;
    /// else empty.
    pub extended: Vec<(String, MonitorLayout)>,
}

impl Layout {
    pub fn new(mut monitors: Vec<(String, MonitorLayout)>) -> Layout {
        monitors.sort_by(|a, b| a.0.cmp(&b.0));
        Layout {
            monitors,
            extended: Vec::new(),
        }
    }

    fn ids(&self) -> Vec<&str> {
        self.monitors.iter().map(|(id, _)| id.as_str()).collect()
    }

    /// Whether two or more monitors are on and not all at one place: neither a copy nor one
    /// monitor shown alone.
    pub fn side_by_side(&self) -> bool {
        let mut on = self.monitors.iter().filter(|(_, m)| m.enabled);
        let Some((_, first)) = on.next() else {
            return false;
        };
        let rest: Vec<_> = on.collect();
        !rest.is_empty() && rest.iter().any(|(_, m)| m.position != first.position)
    }

    /// The arrangement the set extends back to: this one when side by side, else the one it kept.
    pub fn extended(&self) -> Option<&[(String, MonitorLayout)]> {
        if self.side_by_side() {
            Some(&self.monitors)
        } else {
            (!self.extended.is_empty()).then_some(&self.extended[..])
        }
    }
}

/// The file: the saved arrangements, and the `[[outputs]]` fingerprint they were saved under.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layouts {
    pub outputs_seen: String,
    pub list: Vec<Layout>,
}

#[derive(Serialize, Deserialize, Default)]
struct FileLayouts {
    #[serde(default)]
    outputs_seen: String,
    #[serde(default)]
    layout: Vec<FileLayout>,
}

#[derive(Serialize, Deserialize)]
struct FileLayout {
    monitor: Vec<FileMonitor>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extended: Vec<FileMonitor>,
}

#[derive(Serialize, Deserialize)]
struct FileMonitor {
    id: String,
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    position: [i32; 2],
    scale: f32,
    transform: String,
    #[serde(default)]
    primary: bool,
}

impl FileMonitor {
    fn of((id, m): &(String, MonitorLayout)) -> FileMonitor {
        FileMonitor {
            id: id.clone(),
            enabled: m.enabled,
            mode: m.mode.map(|m| m.to_string()),
            position: [m.position.0, m.position.1],
            scale: m.scale,
            transform: m.transform.name().to_string(),
            primary: m.primary,
        }
    }

    fn parse(self) -> Option<(String, MonitorLayout)> {
        let mode = match self.mode {
            Some(m) => Some(OutputMode::parse(&m).ok()?),
            None => None,
        };
        let layout = MonitorLayout {
            enabled: self.enabled,
            mode,
            position: (self.position[0], self.position[1]),
            scale: crate::config::quarter_scale(self.scale),
            transform: Transform::parse(&self.transform)?,
            primary: self.primary,
        };
        Some((self.id, layout))
    }
}

impl Layouts {
    /// The file's text read; a layout with a monitor that does not parse is left out, and text
    /// that is not TOML reads as empty.
    pub fn parse(text: &str) -> Layouts {
        let file: FileLayouts = toml::from_str(text).unwrap_or_else(|e| {
            log::warn!("displays.toml: {e}; no saved layouts");
            FileLayouts::default()
        });
        let list = file
            .layout
            .into_iter()
            .filter_map(|l| {
                let monitors: Option<Vec<_>> =
                    l.monitor.into_iter().map(FileMonitor::parse).collect();
                let mut layout = monitors.map(Layout::new)?;
                let extended: Option<Vec<_>> =
                    l.extended.into_iter().map(FileMonitor::parse).collect();
                layout.extended = Layout::new(extended.unwrap_or_default()).monitors;
                Some(layout)
            })
            .collect();
        Layouts {
            outputs_seen: file.outputs_seen,
            list,
        }
    }

    pub fn render(&self) -> String {
        let file = FileLayouts {
            outputs_seen: self.outputs_seen.clone(),
            layout: (self.list.iter())
                .map(|l| FileLayout {
                    monitor: l.monitors.iter().map(FileMonitor::of).collect(),
                    extended: l.extended.iter().map(FileMonitor::of).collect(),
                })
                .collect(),
        };
        toml::to_string(&file).unwrap_or_default()
    }

    /// The arrangement saved for exactly the monitors `ids` (any order), when the file was saved
    /// under `outputs_seen` and the arrangement turns at least one monitor on.
    pub fn find(&self, ids: &[String], outputs_seen: &str) -> Option<&Layout> {
        if self.outputs_seen != outputs_seen {
            return None;
        }
        let mut want: Vec<&str> = ids.iter().map(String::as_str).collect();
        want.sort_unstable();
        self.list
            .iter()
            .find(|l| l.ids() == want)
            .filter(|l| l.monitors.iter().any(|(_, m)| m.enabled))
    }

    /// `layout` in place of the one for its set, the file now under `outputs_seen`. When the file
    /// was saved under another fingerprint than `expected`, its other layouts are dropped. A
    /// layout that is not side by side keeps the replaced one's `extended`.
    pub fn put(&mut self, mut layout: Layout, expected: &str, outputs_seen: &str) {
        if self.outputs_seen != expected {
            self.list.clear();
        }
        let old = (self.list.iter()).position(|l| l.ids() == layout.ids());
        let old = old.map(|i| self.list.remove(i));
        layout.extended = match layout.side_by_side() {
            true => Vec::new(),
            false => (old.as_ref().and_then(Layout::extended))
                .map(<[_]>::to_vec)
                .unwrap_or_default(),
        };
        self.list.push(layout);
        self.outputs_seen = outputs_seen.to_string();
    }
}

/// A fingerprint of the `[[outputs]]` entries, to tell whether they changed since a save.
pub fn outputs_fingerprint(outputs: &[OutputConfig]) -> String {
    let mut text = String::new();
    for o in outputs {
        let mode = o.mode.map(|m| m.to_string()).unwrap_or_default();
        // Written as the `Option<bool>` it once was, so a file saved before "fullscreen" matches.
        let vrr = match o.adaptive_sync {
            None => "None",
            Some(VrrPolicy::Off) => "Some(false)",
            Some(VrrPolicy::On) => "Some(true)",
            Some(VrrPolicy::Fullscreen) => "Some(fullscreen)",
        };
        // A missing scale is written as the 1 it once read as, so a file saved then matches. A set
        // 1 differs from it only where a missing one can mean more.
        let scale = match o.scale {
            Some(1.0) if !o.arranges() => "=1".to_string(),
            s => s.unwrap_or(1.0).to_string(),
        };
        text += &format!(
            "{}|{scale}|{mode}|{vrr}|{}|{:?}|{}\n",
            o.name,
            o.transform.name(),
            o.position,
            o.primary
        );
    }
    // FNV-1a: stable across Rust releases, unlike `DefaultHasher`.
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_dense_monitor_with_room_starts_at_200_percent() {
        let cases = [
            ("14 inch 1920x1080", (1920, 1080), (309, 174), 1.0),
            ("27 inch 2560x1440", (2560, 1440), (597, 336), 1.0),
            ("27 inch 3840x2160", (3840, 2160), (597, 336), 1.0),
            ("14 inch 2880x1800", (2880, 1800), (302, 189), 2.0),
            ("14 inch 3840x2400", (3840, 2400), (302, 189), 2.0),
            ("13.3 inch 2560x1600", (2560, 1600), (286, 179), 2.0),
            ("a turned panel", (1800, 2880), (189, 302), 2.0),
            ("7 inch 1920x1080", (1920, 1080), (155, 87), 1.0),
            ("no size", (3840, 2160), (0, 0), 1.0),
            ("half a size", (3840, 2160), (0, 340), 1.0),
            ("an aspect ratio", (3840, 2160), (160, 90), 1.0),
            ("an aspect ratio in cm", (3840, 2160), (16, 9), 1.0),
        ];
        for (what, mode, mm, scale) in cases {
            assert_eq!(default_scale(mode, mm), scale, "{what}");
        }
    }

    #[test]
    fn a_missing_scale_keeps_the_layouts_saved_while_it_read_as_1() {
        let of = |keys: &str| {
            let text = format!("[[outputs]]\nname = \"DP-1\"\n{keys}");
            outputs_fingerprint(&crate::config::Config::parse(&text).unwrap().outputs)
        };
        let mode = "mode = \"2880x1800\"\n";
        assert_eq!(of(mode), of(&format!("{mode}scale = 1\n")));
        assert_ne!(of(""), of("scale = 2\n"));
        assert_ne!(of(""), of("scale = 1\n"), "1 where a dense screen has 2");
    }

    fn mon<'a>(connector: &'a str, make: &'a str, model: &'a str, serial: &'a str) -> Monitor<'a> {
        Monitor {
            connector,
            make,
            model,
            serial,
        }
    }

    #[test]
    fn names_are_the_built_in_panel_then_the_model_then_the_make_then_the_connector() {
        let names = names(&[
            mon("eDP-1", "BOE", "0x095F", ""),
            mon("DP-2", "Dell Inc.", "DELL U2720Q", ""),
            mon("HDMI-A-1", "GSM", "Unknown", ""),
            mon("DP-3", "Unknown", "", ""),
        ]);
        assert_eq!(names, ["Built-in display", "DELL U2720Q", "GSM", "DP-3"]);
    }

    #[test]
    fn the_telling_end_of_a_name_is_its_connector_part() {
        let twin = mon("Virtual-1", "Red Hat, Inc.", "QEMU Monitor", "");
        let bare = mon("DP-3", "Unknown", "", "");
        assert_eq!(
            telling_end(&twin, "QEMU Monitor (Virtual-1)"),
            " (Virtual-1)".len()
        );
        assert_eq!(telling_end(&twin, "QEMU Monitor"), 0);
        assert_eq!(telling_end(&bare, "DP-3"), "DP-3".len());
    }

    #[test]
    fn two_monitors_with_one_name_get_their_connectors() {
        let names = names(&[
            mon("Virtual-1", "Red Hat, Inc.", "QEMU Monitor", ""),
            mon("Virtual-2", "Red Hat, Inc.", "QEMU Monitor", ""),
            mon("eDP-1", "", "", ""),
        ]);
        assert_eq!(
            names,
            [
                "QEMU Monitor (Virtual-1)",
                "QEMU Monitor (Virtual-2)",
                "Built-in display"
            ]
        );
    }

    fn on(x: i32, primary: bool) -> MonitorLayout {
        MonitorLayout {
            enabled: true,
            mode: Some(OutputMode::parse("1920x1080@60").unwrap()),
            position: (x, 0),
            scale: 1.0,
            transform: Transform::Normal,
            primary,
        }
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_monitor_id_is_its_edid_and_the_connector_only_without_one() {
        let got = monitor_ids(&[
            mon("eDP-1", "BOE", "0x0BCA", "Unknown"),
            mon("DP-3", "Dell Inc.", "DELL U2720Q", "ABC123"),
            mon("HDMI-A-1", "Unknown", "Unknown", "Unknown"),
            mon("DP-4", "", "", ""),
        ]);
        assert_eq!(
            got,
            [
                "BOE|0x0BCA|",
                "Dell Inc.|DELL U2720Q|ABC123",
                "HDMI-A-1",
                "DP-4"
            ]
        );
    }

    #[test]
    fn the_same_monitor_on_another_connector_keeps_its_id() {
        let a = monitor_ids(&[mon("DP-3", "Dell Inc.", "U2720Q", "ABC")]);
        let b = monitor_ids(&[mon("DP-7", "Dell Inc.", "U2720Q", "ABC")]);
        assert_eq!(a, b);
    }

    #[test]
    fn two_monitors_of_a_model_without_serials_get_their_connectors() {
        let got = monitor_ids(&[
            mon("DP-1", "Acme", "X1", "Unknown"),
            mon("DP-2", "Acme", "X1", "Unknown"),
            mon("DP-3", "Acme", "X2", "Unknown"),
        ]);
        assert_eq!(got, ["Acme|X1||DP-1", "Acme|X1||DP-2", "Acme|X2|"]);
    }

    #[test]
    fn a_saved_id_finds_its_monitor_as_one_of_two_alike_comes_and_goes() {
        let both = [("Acme|X1||DP-1", "DP-1"), ("Acme|X1||DP-2", "DP-2")];
        let dp2_alone = [("Acme|X1|", "DP-2")];
        assert_eq!(find_saved("Acme|X1||DP-2", &both), Some(1));
        assert_eq!(
            find_saved("Acme|X1||DP-2", &dp2_alone),
            Some(0),
            "unplugging DP-1 keeps DP-2's monitor by its connector"
        );
        assert_eq!(
            find_saved("Acme|X1||DP-1", &dp2_alone),
            Some(0),
            "the one monitor of the model left takes DP-1's"
        );
        assert_eq!(
            find_saved("Acme|X1|", &both),
            None,
            "plugging the second in leaves an id without a connector to neither"
        );
        let plus_other = [
            ("Acme|X1||DP-1", "DP-1"),
            ("Acme|X1||DP-2", "DP-2"),
            ("Acme|X2|", "DP-3"),
        ];
        assert_eq!(find_saved("Acme|X1||DP-2", &plus_other), Some(1));
        assert_eq!(find_saved("Acme|X2|", &plus_other), Some(2));
        assert_eq!(find_saved("Acme|X3|", &plus_other), None);
        assert_eq!(find_saved("HDMI-A-1", &[("DP-1", "DP-1")]), None);
    }

    #[test]
    fn a_saved_id_carries_the_connector_of_an_edid_id() {
        assert_eq!(saved_id("Acme|X1|", "DP-2"), "Acme|X1||DP-2");
        assert_eq!(saved_id("Acme|X1||DP-2", "DP-2"), "Acme|X1||DP-2");
        assert_eq!(saved_id("Dell|U2720Q|ABC", "DP-3"), "Dell|U2720Q|ABC|DP-3");
        assert_eq!(saved_id("HDMI-A-1", "HDMI-A-1"), "HDMI-A-1");
        let alone = [("Acme|X1||DP-2", "DP-2")];
        let both = [("Acme|X1||DP-1", "DP-1"), ("Acme|X1||DP-2", "DP-2")];
        assert_eq!(find_saved("Acme|X1||DP-2", &alone), Some(0));
        assert_eq!(
            find_saved("Acme|X1||DP-2", &both),
            Some(1),
            "saved while DP-1 was out, found again once it is back"
        );
        let moved = [("Dell|U2720Q|ABC|DP-7", "DP-7")];
        assert_eq!(
            find_saved("Dell|U2720Q|ABC|DP-3", &moved),
            Some(0),
            "a monitor moved to another connector keeps its places"
        );
        assert_eq!(
            find_saved("Dell|U2720Q|ABC", &moved),
            Some(0),
            "an id saved without its connector still finds it"
        );
    }

    #[test]
    fn a_layout_is_found_for_exactly_its_set_in_any_order() {
        let mut l = Layouts::default();
        let both = Layout::new(vec![
            ("b".into(), on(0, true)),
            ("a".into(), on(1920, false)),
        ]);
        l.put(both.clone(), "", "f");
        l.put(Layout::new(vec![("a".into(), on(0, true))]), "f", "f");
        assert_eq!(l.find(&ids(&["a", "b"]), "f"), Some(&both));
        assert_eq!(l.find(&ids(&["b", "a"]), "f"), Some(&both));
        assert_eq!(
            l.find(&ids(&["a"]), "f").unwrap().monitors[0].1.position,
            (0, 0)
        );
        assert_eq!(l.find(&ids(&["b"]), "f"), None);
        assert_eq!(l.find(&ids(&["a", "b", "c"]), "f"), None);
    }

    #[test]
    fn layouts_saved_under_other_outputs_entries_are_not_found() {
        let mut l = Layouts::default();
        l.put(Layout::new(vec![("a".into(), on(0, true))]), "", "f1");
        assert!(l.find(&ids(&["a"]), "f1").is_some());
        assert_eq!(l.find(&ids(&["a"]), "f2"), None);
    }

    #[test]
    fn a_layout_with_every_monitor_off_is_not_found() {
        let mut l = Layouts::default();
        let off = MonitorLayout {
            enabled: false,
            mode: None,
            ..on(0, false)
        };
        l.put(Layout::new(vec![("a".into(), off)]), "", "f");
        assert_eq!(l.find(&ids(&["a"]), "f"), None);
    }

    #[test]
    fn saving_replaces_the_sets_layout_and_keeps_the_others() {
        let mut l = Layouts::default();
        l.put(Layout::new(vec![("a".into(), on(0, true))]), "", "f");
        l.put(
            Layout::new(vec![
                ("a".into(), on(0, true)),
                ("b".into(), on(1920, false)),
            ]),
            "f",
            "f",
        );
        l.put(Layout::new(vec![("a".into(), on(500, true))]), "f", "g");
        assert_eq!(l.list.len(), 2);
        assert_eq!(
            l.find(&ids(&["a"]), "g").unwrap().monitors[0].1.position,
            (500, 0)
        );
        assert!(l.find(&ids(&["a", "b"]), "g").is_some());
    }

    #[test]
    fn saving_over_a_file_from_other_outputs_entries_drops_its_layouts() {
        let mut l = Layouts::default();
        l.put(
            Layout::new(vec![
                ("a".into(), on(0, true)),
                ("b".into(), on(1920, false)),
            ]),
            "",
            "old",
        );
        l.put(Layout::new(vec![("a".into(), on(0, true))]), "new", "new");
        assert_eq!(l.list.len(), 1);
        assert_eq!(l.find(&ids(&["a", "b"]), "new"), None);
    }

    #[test]
    fn a_copy_saved_over_a_side_by_side_layout_keeps_it_to_extend_back_to() {
        let mut l = Layouts::default();
        let apart = Layout::new(vec![
            ("a".into(), on(0, true)),
            ("b".into(), on(1920, false)),
        ]);
        l.put(apart.clone(), "", "f");
        let copy = |m: &str| MonitorLayout {
            mode: Some(OutputMode::parse(m).unwrap()),
            ..on(0, false)
        };
        let copied = vec![
            ("a".into(), copy("1280x720")),
            ("b".into(), copy("1280x720")),
        ];
        l.put(Layout::new(copied.clone()), "f", "f");
        let saved = l.find(&ids(&["a", "b"]), "f").unwrap();
        assert_eq!(saved.monitors, copied);
        assert_eq!(saved.extended(), Some(&apart.monitors[..]));
        let alone = MonitorLayout {
            enabled: false,
            mode: None,
            ..on(0, false)
        };
        l.put(
            Layout::new(vec![("a".into(), on(0, true)), ("b".into(), alone)]),
            "f",
            "f",
        );
        let saved = l.find(&ids(&["a", "b"]), "f").unwrap();
        assert_eq!(
            saved.extended(),
            Some(&apart.monitors[..]),
            "kept through Only"
        );
        assert_eq!(Layouts::parse(&l.render()), l);
        l.put(apart.clone(), "f", "f");
        assert!(l.find(&ids(&["a", "b"]), "f").unwrap().extended.is_empty());
    }

    #[test]
    fn the_file_round_trips() {
        let mut l = Layouts::default();
        let rotated = MonitorLayout {
            scale: 1.5,
            transform: Transform::Rotate90,
            position: (-1080, 200),
            ..on(0, false)
        };
        let off = MonitorLayout {
            enabled: false,
            mode: None,
            ..on(0, false)
        };
        l.put(
            Layout::new(vec![
                ("a".into(), on(0, true)),
                ("b".into(), rotated),
                ("c".into(), off),
            ]),
            "",
            "f",
        );
        assert_eq!(Layouts::parse(&l.render()), l);
    }

    #[test]
    fn a_layout_with_a_bad_monitor_is_left_out() {
        let text = r#"
outputs_seen = "f"
[[layout]]
[[layout.monitor]]
id = "a"
enabled = true
mode = "1920x1080"
position = [0, 0]
scale = 1.0
transform = "normal"
[[layout]]
[[layout.monitor]]
id = "b"
enabled = true
mode = "wide"
position = [0, 0]
scale = 1.0
transform = "normal"
"#;
        let l = Layouts::parse(text);
        assert_eq!(l.list.len(), 1);
        assert!(l.find(&ids(&["a"]), "f").is_some());
        assert_eq!(Layouts::parse("not toml ["), Layouts::default());
    }

    #[test]
    fn the_outputs_fingerprint_changes_with_any_key() {
        let base = OutputConfig {
            name: "DP-1".into(),
            scale: Some(1.0),
            mode: None,
            adaptive_sync: None,
            transform: Transform::Normal,
            position: None,
            primary: false,
            icc_profile: None,
        };
        let f = outputs_fingerprint(std::slice::from_ref(&base));
        assert_eq!(f, outputs_fingerprint(std::slice::from_ref(&base.clone())));
        let moved = OutputConfig {
            position: Some((1920, 0)),
            ..base.clone()
        };
        assert_ne!(f, outputs_fingerprint(&[moved]));
        assert_ne!(f, outputs_fingerprint(&[]));
    }

    #[test]
    fn adaptive_sync_on_fingerprints_as_the_bool_it_was_written_as() {
        let vrr = |v| OutputConfig {
            name: "DP-1".into(),
            scale: None,
            mode: None,
            adaptive_sync: v,
            transform: Transform::Normal,
            position: None,
            primary: false,
            icc_profile: None,
        };
        assert_eq!(
            outputs_fingerprint(&[vrr(Some(VrrPolicy::On))]),
            "3ae9c146d83c6377",
            "the hash of DP-1|1||Some(true)|normal|None|false"
        );
        let all = [
            None,
            Some(VrrPolicy::Off),
            Some(VrrPolicy::On),
            Some(VrrPolicy::Fullscreen),
        ]
        .map(|v| outputs_fingerprint(&[vrr(v)]));
        for (i, a) in all.iter().enumerate() {
            assert!(!all[..i].contains(a), "{i} differs from the ones before");
        }
    }
}
