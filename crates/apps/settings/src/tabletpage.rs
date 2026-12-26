//! The Tablet page: the pads the compositor has, with a combo per button, key and direction of the
//! one picked.
//!
//! The bindings are `[[tablet_pads]]` entries in `config.toml`. A pad edits the first entry whose
//! `name` glob matches it, as the compositor picks it, or a new entry naming it. Only the entry's
//! own keys are edited, in place: its `[[tablet_pads.modes]]` and comments stay.

use std::collections::BTreeMap;

use reprisebus::tray::Pad;
use repriseconf::startmenu::{in_blocks, push, tables};
use repriseconf::{Key, key};
use reprisekit::controls::form::{Form, Item};
use reprisekit::raster::Rect;
use toml_edit::{DocumentMut, InlineTable, Item as TomlItem, Table, TableLike, Value};

use crate::model::Label;
use crate::pages::{Area, GX, X};
use reprisekit::tr;

/// An empty string or `None` is a key the file leaves out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PadEntry {
    pub name: String,
    pub buttons: BTreeMap<u32, String>,
    /// By pad key name ("controlpanel").
    pub keys: BTreeMap<String, String>,
    /// By key of [`TURNS`].
    pub turns: BTreeMap<&'static str, String>,
    /// Degrees.
    pub ring_step: Option<f64>,
    /// Of the strip's length, above 0 to 1.
    pub strip_step: Option<f64>,
}

/// `read` keeps only finite steps, so equality is reflexive.
impl Eq for PadEntry {}

pub const PAD_KEYS: [(&str, Label); 3] = [
    ("buttonconfig", || tr!("tabletpage-config-key")),
    ("controlpanel", || tr!("tabletpage-panel-key")),
    ("onscreen_keyboard", || tr!("tabletpage-keyboard-key")),
];

/// What a ring, strip or dial turns to: its key in the file, and its row.
const TURNS: [(&str, Label); 6] = [
    ("ring_up", || tr!("tabletpage-ring-up")),
    ("ring_down", || tr!("tabletpage-ring-down")),
    ("strip_up", || tr!("tabletpage-strip-up")),
    ("strip_down", || tr!("tabletpage-strip-down")),
    ("dial_up", || tr!("tabletpage-dial-up")),
    ("dial_down", || tr!("tabletpage-dial-down")),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Button(u32),
    /// A name from [`PAD_KEYS`].
    Key(&'static str),
    /// A key from [`TURNS`].
    Turn(&'static str),
}

impl Slot {
    fn label(self) -> String {
        match self {
            Slot::Button(n) => tr!("tabletpage-button", n = n.to_string()),
            Slot::Key(k) | Slot::Turn(k) => (PAD_KEYS.iter().chain(&TURNS).find(|p| p.0 == k))
                .map_or_else(String::new, |p| (p.1)()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Ring,
    Strip,
}

impl Step {
    /// The up-down's id, its unit's id, its range and its unit.
    fn spin(self) -> (&'static str, &'static str, (i32, i32), &'static str) {
        match self {
            Step::Ring => (RING_STEP, RING_UNITS, (1, 360), "°"),
            Step::Strip => (STRIP_STEP, STRIP_UNITS, (1, 100), "%"),
        }
    }

    /// Degrees, or percent of the strip.
    fn units(self, v: f64) -> i32 {
        let (_, _, (min, max), _) = self.spin();
        let v = match self {
            Step::Ring => v,
            Step::Strip => v * 100.0,
        };
        (v.round() as i32).clamp(min, max)
    }

    fn value(self, units: i32) -> f64 {
        match self {
            Step::Ring => f64::from(units),
            Step::Strip => f64::from(units) / 100.0,
        }
    }

    /// The compositor's step when the entry leaves it out.
    const fn default(self) -> f64 {
        match self {
            Step::Ring => 15.0,
            Step::Strip => 0.1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Bind(Slot),
    Step(Step),
}

impl PadEntry {
    pub fn get(&self, slot: Slot) -> &str {
        match slot {
            Slot::Button(n) => self.buttons.get(&n).map_or("", String::as_str),
            Slot::Key(k) => self.keys.get(k).map_or("", String::as_str),
            Slot::Turn(k) => self.turns.get(k).map_or("", String::as_str),
        }
    }

    fn set(&mut self, slot: Slot, value: &str) {
        let v = value.to_string();
        match slot {
            Slot::Button(n) if v.is_empty() => drop(self.buttons.remove(&n)),
            Slot::Button(n) => drop(self.buttons.insert(n, v)),
            Slot::Key(k) if v.is_empty() => drop(self.keys.remove(k)),
            Slot::Key(k) => drop(self.keys.insert(k.to_string(), v)),
            Slot::Turn(k) if v.is_empty() => drop(self.turns.remove(k)),
            Slot::Turn(k) => drop(self.turns.insert(k, v)),
        }
    }

    pub fn step(&self, step: Step) -> Option<f64> {
        match step {
            Step::Ring => self.ring_step,
            Step::Strip => self.strip_step,
        }
    }
}

/// At most [`ROWS`].
pub fn rows_of(pad: &Pad) -> Vec<Row> {
    let mut out: Vec<Row> = (1..=pad.buttons).map(|n| Row::Bind(Slot::Button(n))).collect();
    out.extend(
        (PAD_KEYS.iter())
            .filter(|(k, _)| pad.keys.iter().any(|h| h == k))
            .map(|&(k, _)| Row::Bind(Slot::Key(k))),
    );
    if pad.rings > 0 {
        out.extend([
            Row::Bind(Slot::Turn("ring_up")),
            Row::Bind(Slot::Turn("ring_down")),
            Row::Step(Step::Ring),
        ]);
    }
    if pad.strips > 0 {
        out.extend([
            Row::Bind(Slot::Turn("strip_up")),
            Row::Bind(Slot::Turn("strip_down")),
            Row::Step(Step::Strip),
        ]);
    }
    if pad.dials > 0 {
        out.extend([Row::Bind(Slot::Turn("dial_up")), Row::Bind(Slot::Turn("dial_down"))]);
    }
    out.truncate(ROWS);
    out
}

pub fn entry_for(list: &[PadEntry], name: &str) -> Option<usize> {
    list.iter().position(|e| {
        let glob = if e.name.is_empty() { "*" } else { &e.name };
        reprisekit::glob::whole(glob, name)
    })
}

fn entry_mut<'a>(list: &'a mut Vec<PadEntry>, name: &str) -> &'a mut PadEntry {
    let i = entry_for(list, name).unwrap_or_else(|| {
        list.push(PadEntry { name: name.to_string(), ..PadEntry::default() });
        list.len() - 1
    });
    &mut list[i]
}

/// `value` is "" for none.
pub fn bind(list: &mut Vec<PadEntry>, name: &str, slot: Slot, value: &str) {
    if value.is_empty() && entry_for(list, name).is_none() {
        return;
    }
    entry_mut(list, name).set(slot, value);
}

/// `units` as its up-down shows them.
pub fn set_step(list: &mut Vec<PadEntry>, name: &str, step: Step, units: i32) {
    let e = entry_mut(list, name);
    let v = Some(step.value(units));
    match step {
        Step::Ring => e.ring_step = v,
        Step::Strip => e.strip_step = v,
    }
}

const KEY: Key = key("", "tablet_pads");
const STEPS: [&str; 2] = ["ring_step", "strip_step"];

fn steps(e: &PadEntry) -> [Option<f64>; 2] {
    [e.ring_step, e.strip_step]
}

/// Keeps the comment after the old value.
fn set(t: &mut Table, key: &str, v: impl Into<Value>) {
    let mut v = v.into();
    if let Some(old) = t.get(key).and_then(TomlItem::as_value) {
        *v.decor_mut() = old.decor().clone();
    }
    t[key] = TomlItem::Value(v);
}

/// Removes the key when `map` is empty.
fn write_map<K: ToString>(t: &mut Table, key: &str, map: &BTreeMap<K, String>) {
    if map.is_empty() {
        t.remove(key);
        return;
    }
    let mut b = InlineTable::new();
    for (k, v) in map {
        b.insert(k.to_string(), v.as_str().into());
    }
    set(t, key, b);
}

/// Anything but an array of tables reads as none.
pub fn read(doc: &DocumentMut) -> Vec<PadEntry> {
    let text =
        |t: &dyn TableLike, k: &str| t.get(k).and_then(TomlItem::as_str).unwrap_or("").to_string();
    let map = |t: &dyn TableLike, k: &str| -> Vec<(String, String)> {
        (t.get(k).and_then(TomlItem::as_table_like))
            .map(|b| {
                b.iter()
                    .filter_map(|(k, v)| Some((k.to_string(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default()
    };
    let number = |t: &dyn TableLike, k: &str| {
        let v = t.get(k)?.as_value()?;
        let n = v.as_float().or_else(|| v.as_integer().map(|n| n as f64))?;
        n.is_finite().then_some(n)
    };
    (repriseconf::get(doc, &KEY).and_then(tables).unwrap_or_default().into_iter())
        .map(|t| PadEntry {
            name: text(t, "name"),
            buttons: (map(t, "buttons").into_iter())
                .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
                .collect(),
            keys: map(t, "keys").into_iter().collect(),
            turns: (TURNS.iter())
                .map(|&(k, _)| (k, text(t, k)))
                .filter(|(_, v)| !v.is_empty())
                .collect(),
            ring_step: number(t, "ring_step"),
            strip_step: number(t, "strip_step"),
        })
        .collect()
}

/// Entries that differ from `base` are written in place by their index; new ones go last. Err when
/// the file holds something else than a list of tables there.
pub fn write(doc: &mut DocumentMut, want: &[PadEntry], base: &[PadEntry]) -> Result<(), String> {
    if want == base {
        return Ok(());
    }
    in_blocks(doc, &KEY)?;
    for (i, e) in want.iter().enumerate() {
        if base.get(i) == Some(e) {
            continue;
        }
        if repriseconf::get(doc, &KEY).and_then(tables).is_none_or(|l| i >= l.len()) {
            push(doc, &KEY, Table::new());
        }
        let list = doc[KEY.name].as_array_of_tables_mut();
        let t = list.and_then(|l| l.get_mut(i)).expect("pushed above");
        let old = base.get(i).cloned().unwrap_or_default();
        if e.name != old.name && !e.name.is_empty() {
            set(t, "name", &e.name);
        }
        if e.buttons != old.buttons {
            write_map(t, "buttons", &e.buttons);
        }
        if e.keys != old.keys {
            write_map(t, "keys", &e.keys);
        }
        for (k, _) in TURNS {
            match e.turns.get(k) {
                v if v == old.turns.get(k) => {}
                Some(v) => set(t, k, v.as_str()),
                None => drop(t.remove(k)),
            }
        }
        for ((k, v), was) in STEPS.iter().zip(steps(e)).zip(steps(&old)) {
            if v == was {
                continue;
            }
            match v {
                None => {
                    t.remove(k);
                }
                Some(v) if v.fract() == 0.0 => set(t, k, v as i64),
                Some(v) => set(t, k, v),
            }
        }
    }
    Ok(())
}

/// (value, row): "mode", an action's name, or a chord as `[[keybinds]]` spell it.
pub const CHOICES: &[(&str, Label)] = &[
    ("", || tr!("tabletpage-none")),
    ("ctrl+z", || tr!("tabletpage-undo-ctrl-z", keys = reprisekit::keycap::shown_chord("Ctrl+Z"))),
    ("ctrl+shift+z", || {
        tr!("tabletpage-redo-ctrl-shift-z", keys = reprisekit::keycap::shown_chord("Ctrl+Shift+Z"))
    }),
    ("ctrl+plus", || {
        tr!("tabletpage-zoom-in-ctrl", keys = reprisekit::keycap::shown_chord("Ctrl++"))
    }),
    ("ctrl+minus", || {
        tr!("tabletpage-zoom-out-ctrl", keys = reprisekit::keycap::shown_chord("Ctrl+-"))
    }),
    ("zoom-in", || tr!("tabletpage-magnify")),
    ("zoom-out", || tr!("tabletpage-magnify-less")),
    ("showdesktop", || tr!("tabletpage-show-desktop")),
    ("startmenu", || tr!("tabletpage-start-menu")),
    ("overview", || tr!("tabletpage-overview")),
    ("launcher", || tr!("tabletpage-launcher")),
    ("run", || tr!("tabletpage-run")),
    ("screenshot-region", || tr!("tabletpage-screenshot")),
    ("volume-up", || tr!("tabletpage-volume-up")),
    ("volume-down", || tr!("tabletpage-volume-down")),
    ("mode", || tr!("tabletpage-next-mode")),
];

/// A `value` the choices do not offer joins them. Also returns the row to select.
pub fn rows(value: &str) -> (Vec<String>, usize) {
    let mut rows: Vec<String> = CHOICES.iter().map(|c| (c.1)()).collect();
    let at = match CHOICES.iter().position(|c| c.0 == value) {
        Some(i) => i,
        None => {
            rows.push(value.to_string());
            rows.len() - 1
        }
    };
    (rows, at)
}

pub fn value_at(row: usize, value: &str) -> String {
    match CHOICES.get(row) {
        Some(c) => c.0.to_string(),
        None => value.to_string(),
    }
}

pub const PAD: &str = "tablet_pad";
const PAD_LABEL: &str = "tablet_pad_label";
const NONE: &str = "tablet_none";
const GROUP: &str = "tablet_group";
const NOTE: &str = "tablet_note";
pub const RING_STEP: &str = "tablet_ring_step";
const RING_UNITS: &str = "tablet_ring_units";
pub const STRIP_STEP: &str = "tablet_strip_step";
const STRIP_UNITS: &str = "tablet_strip_units";

pub const ROWS: usize = 2 * COLUMN_ROWS;
const COLUMN_ROWS: usize = 13;
const ROW0: i32 = 106;
const ROW_STEP: i32 = 23;
const DROP_ROWS: usize = 12;

pub const ROW_IDS: [&str; ROWS] = [
    "row0", "row1", "row2", "row3", "row4", "row5", "row6", "row7", "row8", "row9", "row10",
    "row11", "row12", "row13", "row14", "row15", "row16", "row17", "row18", "row19", "row20",
    "row21", "row22", "row23", "row24", "row25",
];
const LABEL_IDS: [&str; ROWS] = [
    "lab0", "lab1", "lab2", "lab3", "lab4", "lab5", "lab6", "lab7", "lab8", "lab9", "lab10",
    "lab11", "lab12", "lab13", "lab14", "lab15", "lab16", "lab17", "lab18", "lab19", "lab20",
    "lab21", "lab22", "lab23", "lab24", "lab25",
];

/// `picked` is the pad shown.
pub fn page(a: Area, pads: &[Pad], picked: usize, entries: &[PadEntry]) -> Form {
    let gw = a.gw();
    let mut items =
        vec![Item::group(GROUP, Rect::new(X, 44, a.w, 380), &tr!("tabletpage-tablet-pad"))];
    let Some(pad) = pads.get(picked) else {
        items.push(Item::label_at(NONE, GX, 66, gw, &tr!("tabletpage-no-tablet-pad-is-connected")));
        return Form::new(items);
    };
    let names: Vec<&str> = pads.iter().map(|p| p.name.as_str()).collect();
    items.push(Item::label_at(PAD_LABEL, GX, 66, 40, &tr!("label-tablet-tablet_pad")));
    let mut c =
        Item::combo(PAD, GX + 44, 62, a.combo(Area::MIN.gw() - 44), &names, names.len().min(8));
    if let reprisekit::controls::form::Control::Combo(combo) = &mut c.control {
        combo.selected = picked;
    }
    items.push(c);
    let entry = entry_for(entries, &pad.name).map(|i| &entries[i]);
    let list = rows_of(pad);
    let two = list.len() > COLUMN_ROWS;
    let col_w = if two { (gw - 12) / 2 } else { gw };
    let combo_w = |w: i32| w.min(crate::pages::COMBO_MAX);
    let label_w = if two { 64 } else { 96 };
    for (i, row) in list.into_iter().enumerate() {
        let (col, line) = (i / COLUMN_ROWS, i % COLUMN_ROWS);
        let x = GX + col as i32 * (col_w + 12);
        let y = ROW0 + line as i32 * ROW_STEP;
        let slot = match row {
            Row::Bind(slot) => slot,
            Row::Step(step) => {
                let (id, units_id, range, units) = step.spin();
                let label = match step {
                    Step::Ring => &tr!("label-tablet-tablet_ring_step"),
                    Step::Strip => &tr!("label-tablet-tablet_strip_step"),
                };
                let v = entry.and_then(|e| e.step(step)).unwrap_or(step.default());
                let mut spin = crate::pages::spin(LABEL_IDS[i], id, x, y, label_w, label, range);
                if let reprisekit::controls::form::Control::UpDown(u) = &mut spin[1].control {
                    u.set(step.units(v));
                }
                items.extend(spin);
                let ux = label_w + 4 + reprisekit::controls::updown::WIDTH + 6;
                items.push(Item::label_at(units_id, x + ux, y, (col_w - ux).min(48), units));
                continue;
            }
        };
        items.push(Item::label_at(LABEL_IDS[i], x, y, label_w, &slot.label()));
        let value = entry.map_or("", |e| e.get(slot));
        let (rows, at) = rows(value);
        let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
        let mut c = Item::combo(
            ROW_IDS[i],
            x + label_w + 4,
            y - 4,
            combo_w(col_w - label_w - 4),
            &refs,
            DROP_ROWS,
        );
        if let reprisekit::controls::form::Control::Combo(combo) = &mut c.control {
            combo.selected = at;
        }
        items.push(c);
    }
    items.push(Item::label_at(NOTE, GX, 86, gw, &tr!("tabletpage-per-mode-bindings-go-in-config")));
    Form::new(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(name: &str, buttons: u32, rings: u32, strips: u32) -> Pad {
        Pad { name: name.into(), buttons, rings, strips, ..Pad::default() }
    }

    #[test]
    fn a_pad_has_a_row_per_button_key_and_direction_and_a_step_per_ring_and_strip() {
        let p = Pad {
            dials: 2,
            keys: vec!["onscreen_keyboard".into(), "controlpanel".into()],
            ..pad("p", 2, 1, 2)
        };
        use Row::{Bind, Step as S};
        assert_eq!(
            rows_of(&p),
            [
                Bind(Slot::Button(1)),
                Bind(Slot::Button(2)),
                Bind(Slot::Key("controlpanel")),
                Bind(Slot::Key("onscreen_keyboard")),
                Bind(Slot::Turn("ring_up")),
                Bind(Slot::Turn("ring_down")),
                S(Step::Ring),
                Bind(Slot::Turn("strip_up")),
                Bind(Slot::Turn("strip_down")),
                S(Step::Strip),
                Bind(Slot::Turn("dial_up")),
                Bind(Slot::Turn("dial_down")),
            ]
        );
        assert_eq!(
            rows_of(&pad("p", 2, 0, 0)),
            [Bind(Slot::Button(1)), Bind(Slot::Button(2))],
            "no ring, strip, dial or key, no row for them"
        );
        assert_eq!(rows_of(&pad("p", 40, 1, 0)).len(), ROWS, "rows past two columns are not shown");
    }

    #[test]
    fn a_pad_edits_the_first_entry_its_name_matches_or_a_new_one() {
        let mut list = vec![PadEntry { name: "Wacom*".into(), ..PadEntry::default() }];
        bind(&mut list, "Wacom Intuos Pad", Slot::Button(1), "zoom-in");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].get(Slot::Button(1)), "zoom-in");
        bind(&mut list, "HUION Pad", Slot::Button(1), "");
        assert_eq!(list.len(), 1, "none on an unmapped pad adds nothing");
        bind(&mut list, "HUION Pad", Slot::Turn("ring_up"), "ctrl+plus");
        assert_eq!(list[1].name, "HUION Pad");
        assert_eq!(list[1].turns["ring_up"], "ctrl+plus");
        bind(&mut list, "Wacom Intuos Pad", Slot::Button(1), "");
        assert!(list[0].buttons.is_empty());
        set_step(&mut list, "Gaomon Pad", Step::Strip, 25);
        assert_eq!((list[2].name.as_str(), list[2].strip_step), ("Gaomon Pad", Some(0.25)));
        assert_eq!(entry_for(&[PadEntry::default()], "any"), Some(0), "no name matches every pad");
    }

    #[test]
    fn a_step_shows_in_whole_units_of_its_up_down() {
        assert_eq!(Step::Ring.units(7.5), 8);
        assert_eq!(Step::Ring.units(400.0), 360);
        assert_eq!(Step::Strip.units(0.1), 10);
        assert_eq!(Step::Strip.units(0.001), 1);
        assert_eq!(Step::Strip.value(25), 0.25);
        assert_eq!(Step::Ring.value(30), 30.0);
    }

    #[test]
    fn a_value_the_choices_lack_is_its_own_row() {
        let (r, at) = rows("ctrl+z");
        assert_eq!((r.len(), r[at].as_str()), (CHOICES.len(), "Undo (Ctrl+Z)"));
        let (r, at) = rows("ctrl+s");
        assert_eq!((r.len(), r[at].as_str()), (CHOICES.len() + 1, "ctrl+s"));
        assert_eq!(value_at(at, "ctrl+s"), "ctrl+s");
        assert_eq!(value_at(0, "ctrl+s"), "");
        assert_eq!(value_at(5, ""), "zoom-in");
    }

    #[test]
    fn entries_write_in_place_and_keep_their_modes() {
        let text = "# pads\n[[tablet_pads]]\nname = \"Wacom*\" # mine\nbuttons = { 1 = \"run\" }\nring_up = \"zoom-in\"\n\n[[tablet_pads.modes]]\nring_up = \"volume-up\"\n";
        let mut doc: DocumentMut = text.parse().unwrap();
        let base = read(&doc);
        assert_eq!(base.len(), 1);
        assert_eq!(base[0].buttons.get(&1).map(String::as_str), Some("run"));
        let mut want = base.clone();
        bind(&mut want, "Wacom Intuos Pad", Slot::Button(2), "ctrl+z");
        bind(&mut want, "Wacom Intuos Pad", Slot::Turn("ring_up"), "");
        bind(&mut want, "HUION Pad", Slot::Turn("strip_down"), "mode");
        write(&mut doc, &want, &base).unwrap();
        let out = doc.to_string();
        assert!(out.contains("name = \"Wacom*\" # mine"), "{out}");
        assert!(out.contains("buttons = { 1 = \"run\", 2 = \"ctrl+z\" }"), "{out}");
        assert!(!out.contains("ring_up = \"zoom-in\""), "{out}");
        assert!(out.contains("[[tablet_pads.modes]]\nring_up = \"volume-up\""), "{out}");
        assert!(
            out.ends_with("[[tablet_pads]]\nname = \"HUION Pad\"\nstrip_down = \"mode\"\n"),
            "{out}"
        );
        assert_eq!(read(&out.parse().unwrap()), want);
    }

    #[test]
    fn keys_dials_and_steps_round_trip_and_only_moved_ones_are_written() {
        let text = "[[tablet_pads]]\nname = \"Reprise*\"\nkeys = { controlpanel = \"run\" } # k\ndial_up = \"plus\" # d\nring_step = 7.5 # r\nstrip_step = 0.125 # s\n";
        let mut doc: DocumentMut = text.parse().unwrap();
        let base = read(&doc);
        assert_eq!(
            base,
            [PadEntry {
                name: "Reprise*".into(),
                keys: [("controlpanel".to_string(), "run".to_string())].into(),
                turns: [("dial_up", "plus".into())].into(),
                ring_step: Some(7.5),
                strip_step: Some(0.125),
                ..PadEntry::default()
            }]
        );
        write(&mut doc, &base.clone(), &base).unwrap();
        assert_eq!(doc.to_string(), text, "nothing moved, nothing written");

        let mut want = base.clone();
        let name = "Reprise Test Pad";
        bind(&mut want, name, Slot::Turn("dial_down"), "minus");
        set_step(&mut want, name, Step::Ring, 30);
        write(&mut doc, &want, &base).unwrap();
        let out = doc.to_string();
        assert_eq!(
            out,
            "[[tablet_pads]]\nname = \"Reprise*\"\nkeys = { controlpanel = \"run\" } # k\ndial_up = \"plus\" # d\nring_step = 30 # r\nstrip_step = 0.125 # s\ndial_down = \"minus\"\n"
        );
        assert_eq!(read(&out.parse().unwrap()), want);

        let base = want.clone();
        bind(&mut want, name, Slot::Key("onscreen_keyboard"), "mode");
        bind(&mut want, name, Slot::Turn("dial_up"), "");
        set_step(&mut want, name, Step::Strip, 20);
        write(&mut doc, &want, &base).unwrap();
        let out = doc.to_string();
        assert!(
            out.contains("keys = { controlpanel = \"run\", onscreen_keyboard = \"mode\" }"),
            "{out}"
        );
        assert!(!out.contains("dial_up"), "{out}");
        assert!(out.contains("strip_step = 0.2 # s"), "{out}");
        assert_eq!(read(&out.parse().unwrap()), want);
    }

    #[test]
    fn nothing_changed_writes_nothing() {
        let mut doc: DocumentMut = "a = 1\n".parse().unwrap();
        write(&mut doc, &[], &[]).unwrap();
        assert_eq!(doc.to_string(), "a = 1\n");
    }

    #[test]
    fn the_page_lays_one_column_out_then_two() {
        let one = page(Area::MIN, &[pad("Pad", 4, 1, 0)], 0, &[]);
        let r = |f: &Form, id: &str| f.item(id).unwrap().rect;
        assert_eq!(
            r(&one, ROW_IDS[0]),
            Rect::new(
                GX + 100,
                ROW0 - 4,
                Area::MIN.gw() - 100,
                reprisekit::controls::combo::COMBO_H
            )
        );
        assert!(one.item(ROW_IDS[6]).is_none());
        let two = page(Area::MIN, &[pad("Pad", 18, 0, 0)], 0, &[]);
        assert_eq!(r(&two, ROW_IDS[13]).x, GX + (Area::MIN.gw() - 12) / 2 + 12 + 68);
        assert_eq!(r(&two, ROW_IDS[13]).y, ROW0 - 4);
        let none = page(Area::MIN, &[], 0, &[]);
        assert!(none.item(NONE).is_some() && none.item(PAD).is_none());
    }

    #[test]
    fn a_step_row_is_an_up_down_with_its_unit_after_it() {
        use reprisekit::controls::form::Control;
        use reprisekit::controls::updown;
        let p = Pad { dials: 1, keys: vec!["controlpanel".into()], ..pad("Pad", 2, 1, 1) };
        let entries = [PadEntry { strip_step: Some(0.25), ..PadEntry::default() }];
        let f = page(Area::MIN, &[p], 0, &entries);
        let r = |id: &str| f.item(id).unwrap().rect;
        let y = |row: i32| ROW0 + row * ROW_STEP;
        assert_eq!(r(ROW_IDS[2]).y, y(2) - 4, "the pad key under the buttons");
        assert_eq!(r(RING_STEP), Rect::new(GX + 100, y(5) - 4, updown::WIDTH, updown::HEIGHT));
        assert_eq!(r(RING_UNITS), Rect::new(GX + 156, y(5), 48, 13));
        assert_eq!(r(STRIP_STEP).y, y(8) - 4);
        assert_eq!(r(ROW_IDS[10]).y, y(10) - 4, "dial down last");
        assert!(f.item(ROW_IDS[5]).is_none(), "a step row has no combo");
        let value = |id: &str| match &f.item(id).unwrap().control {
            Control::UpDown(u) => u.value(),
            _ => panic!("{id} is no up-down"),
        };
        assert_eq!(value(RING_STEP), 15, "the default when the file has none");
        assert_eq!(value(STRIP_STEP), 25);
        let no_ring = page(Area::MIN, &[pad("Pad", 2, 0, 1)], 0, &[]);
        assert!(no_ring.item(RING_STEP).is_none() && no_ring.item(STRIP_STEP).is_some());
    }
}
