//! The Sounds and Audio Devices sheet model. Nothing here talks to PipeWire: the host feeds it [`Snapshot`]s
//! and the meters' levels, and applies the [`Change`]s it hands back. Every change waits for Apply.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::controls::peakmeter::PeakMeter;
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::DialogFont;
use reprisekit::tr;
use reprisekit::trackbar::{self, TrackBar};

use repriseconf::config::OnConnect;

use crate::appicons::AppIcon;
use crate::pipewire::meters::Target;
use crate::pipewire::{App, Device, Direction, Scale, Snapshot};

pub const CLIENT: (i32, i32) = (361, 634);

fn tabs() -> [String; 2] {
    [tr!("tab-audio"), tr!("tab-apps")]
}
pub const AUDIO: usize = 0;
pub const APPS: usize = 1;

/// A volume trackbar's positions up to 100 %, one per 5 %.
const PER_FULL: usize = 20;
const ICON_CELL: i32 = 41;
const ICON_PX: i32 = 32;
/// The tall rows a device list shows whole.
const LIST_ROWS: usize = 4;
/// A device group's list height, and its button and volume rows' tops below the group's top.
const LIST_H: i32 = LIST_ROWS as i32 * listbox::TALL_ROW_H + 4;
const BUTTONS_DY: i32 = 18 + LIST_H + 6;
const TRACK_DY: i32 = BUTTONS_DY + 32;

struct Row {
    sink: bool,
    group: &'static str,
    list: &'static str,
    set_default: &'static str,
    toggle: &'static str,
    mixer: &'static str,
    mixer_label: fn() -> String,
    volume_label: &'static str,
    track: &'static str,
    percent: &'static str,
    mute: &'static str,
    empty: fn() -> String,
}

const SINK: Row = Row {
    sink: true,
    group: "sink_group",
    list: "sink_list",
    set_default: "sink_set_default",
    toggle: "sink_toggle",
    mixer: "sink_mixer",
    mixer_label: || tr!("mixer-playback"),
    volume_label: "sink_volume_label",
    track: "sink_track",
    percent: "sink_percent",
    mute: "sink_mute",
    empty: || tr!("no-playback-devices"),
};

const SOURCE: Row = Row {
    sink: false,
    group: "source_group",
    list: "source_list",
    set_default: "source_set_default",
    toggle: "source_toggle",
    mixer: "source_mixer",
    mixer_label: || tr!("mixer-recording"),
    volume_label: "source_volume_label",
    track: "source_track",
    percent: "source_percent",
    mute: "source_mute",
    empty: || tr!("no-recording-devices"),
};

const SINK_Y: i32 = 47;
const SOURCE_Y: i32 = SINK_Y + GROUP_H + 12;
const GROUP_H: i32 = TRACK_DY + 38;

/// `[sounds] on_connect`'s combo under the two groups, its rows in [`OnConnect::ALL`]'s order.
const CONNECT_LABEL: &str = "connect_label";
const CONNECT: &str = "connect";
const CONNECT_Y: i32 = SOURCE_Y + GROUP_H + 24;
fn connect_rows() -> [String; 3] {
    [
        tr!("connect-playback"),
        tr!("connect-both"),
        tr!("connect-keep"),
    ]
}

/// The Applications page's controls: one group box as tall as the Audio
/// page's two, the program list filling it down to the volume row.
const APP_GROUP: &str = "app_group";
const APP_ICON: &str = "app_icon";
const APP_LIST: &str = "app_list";
const APP_VOLUME_LABEL: &str = "app_volume_label";
const APP_TRACK: &str = "app_track";
const APP_PERCENT: &str = "app_percent";
const APP_MUTE: &str = "app_mute";
const APP_OUTPUT_LABEL: &str = "app_output_label";
const APP_OUTPUT: &str = "app_output";
/// Rows the output combo's open list shows before it scrolls.
const APP_OUTPUT_ROWS: usize = 8;
fn app_empty() -> String {
    tr!("apps-empty")
}
/// The program list's rows: as many as fit above the output row, 17 px clear of it.
const APP_ROWS: usize = ((APP_OUTPUT_Y - 17 - (SINK_Y + 18) - 4) / listbox::ROW_H) as usize;
/// The output combo's first row: the program follows the default output.
fn app_default() -> String {
    tr!("apps-default")
}
/// The output row of a program whose streams play apart ([`App::settled`]).
fn app_apart() -> String {
    tr!("apps-apart")
}
/// The volume row's top: the same 12 px above the group's bottom edge
/// as on the Audio page.
const APP_TRACK_Y: i32 = SOURCE_Y + TRACK_DY;
/// The output row sits over the volume row.
const APP_OUTPUT_Y: i32 = APP_TRACK_Y - 37;

/// The theme names of the playback and recording groups' icons.
pub const SPEAKER_ICON: &str = "audio-speakers";
pub const MIC_ICON: &str = "audio-input-microphone";

/// The theme's speaker and microphone at `px`, the device rows' icon edge. A missing one becomes
/// Reprise's own picture.
#[derive(Default)]
pub struct Icons {
    pub speaker: Option<Canvas>,
    pub mic: Option<Canvas>,
    pub px: i32,
}

impl Icons {
    /// The playback and recording rows' icons, Reprise's own standing in for a missing one.
    fn rows(self) -> [Canvas; 2] {
        let px = if self.px > 0 { self.px } else { ICON_PX };
        [(self.speaker, SPEAKER_ICON), (self.mic, MIC_ICON)]
            .map(|(icon, name)| icon.unwrap_or_else(|| own_icon(name, px)))
    }
}

/// What the user has picked, before Apply. Device indices are into the
/// matching list of [`Sheet::applied`].
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub sink: Option<usize>,
    pub source: Option<usize>,
    pub sink_volume: f64,
    pub sink_mute: bool,
    pub source_volume: f64,
    pub source_mute: bool,
    /// Cards to switch on (`true`) or off, by id; only the ones that
    /// differ from `applied`.
    pub cards: BTreeMap<u32, bool>,
    /// Programs' volumes and mutes, by [`App::key`]: the ones touched
    /// since the last Apply. One that has stopped playing is dropped.
    pub app_volume: BTreeMap<String, f64>,
    pub app_mute: BTreeMap<String, bool>,
    /// Programs' outputs by `node.name`, `None` for the default; only ones picked since the last Apply.
    pub app_output: BTreeMap<String, Option<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Profile(u32, u32),
    /// Make the node with this `node.name` the default of the direction.
    Default(Direction, String),
    Volume(u32, f64),
    Mute(u32, bool),
    /// Move a stream to the output with this serial, or back to the default.
    Target(u32, Option<u64>),
    /// Save `[sounds] on_connect`.
    OnConnect(OnConnect),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    Redraw,
    Apply(Vec<Change>),
    Close,
    ApplyAndClose(Vec<Change>),
    /// A Volume... button: open Volume Control, on its Recording view
    /// for the recording row's.
    VolumeControl {
        record: bool,
    },
}

/// One row of a device list: a device of the snapshot, by index, or a
/// card that is off (and so has no devices), by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Device(usize),
    Card(u32),
}

/// A row as a snapshot can move it: a device by `node.name` (with its
/// card, where its row goes when the card is switched off), or an off
/// card by id. Indices shift when devices come and go; these do not.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Held {
    Device(String, Option<u32>),
    Card(u32),
}

pub struct Sheet {
    pub sheet: PropSheet,
    /// The last snapshot the sheet was built or refreshed from: what
    /// `pending` is compared against to decide whether Apply lights.
    pub applied: Snapshot,
    pub pending: Pending,
    shown: [Vec<Held>; 2],
    /// Per direction, the default a Disable moved the pick off, by
    /// `node.name`: an Enable of the same card puts it back.
    displaced: [Option<String>; 2],
    /// The playback and recording rows' icon, and the edge it was looked up at.
    icons: [Canvas; 2],
    icon_px: i32,
    /// Each metered device's level; `None` draws no meters (no recorder to read them).
    levels: Option<HashMap<Target, f64>>,
    app_icons: BTreeMap<String, AppIcon>,
    /// The list's rows: each one's `App::key` and `App::program`.
    shown_apps: Vec<(String, String)>,
    /// `[sounds] on_connect` as the config file has it, and as picked.
    connect: OnConnect,
    connect_pick: OnConnect,
    /// `[sounds] allow_boost`: the playback and program sliders run on to 150 %.
    boost: bool,
}

impl Sheet {
    pub fn new(snap: &Snapshot, icons: Icons, connect: OnConnect, boost: bool) -> Sheet {
        let mut items = row_items(&SINK, SINK_Y, &tr!("group-playback"));
        items.extend(row_items(&SOURCE, SOURCE_Y, &tr!("group-recording")));
        items.push(Item::label_at(
            CONNECT_LABEL,
            21,
            CONNECT_Y - 16,
            220,
            &tr!("connect-label"),
        ));
        items.push(Item::combo(
            CONNECT,
            21,
            CONNECT_Y,
            220,
            &connect_rows().each_ref().map(String::as_str),
            3,
        ));
        let pages = vec![
            Form::new(items).set_in(DialogFont::ShellDlg),
            Form::new(app_items()),
        ];
        let mut sheet = Sheet {
            sheet: PropSheet::new(&tabs().each_ref().map(String::as_str), pages, CLIENT),
            applied: snap.clone(),
            pending: Pending::from_snapshot(snap),
            shown: [Vec::new(), Vec::new()],
            displaced: [None, None],
            icon_px: icons.px,
            icons: icons.rows(),
            levels: None,
            app_icons: BTreeMap::new(),
            shown_apps: Vec::new(),
            connect,
            connect_pick: connect,
            boost: false,
        };
        sheet.set_boost(boost);
        sheet
    }

    /// `[sounds] allow_boost` as saved now: the playback and program trackbars are rebuilt on
    /// its scale. Turned off, pending volumes past 100 % come down to it, and a row that then
    /// matches its applied position drops its change.
    pub fn set_boost(&mut self, boost: bool) {
        self.boost = boost;
        let play = self.scale(true);
        if !boost {
            let v = self.pending.sink_volume.min(1.0);
            let picked = self.pending.sink.and_then(|i| self.applied.sinks.get(i));
            self.pending.sink_volume = match picked {
                Some(d) if play.pos(d.volume) == play.pos(v) => d.volume,
                _ => v,
            };
            let apps = &self.applied.apps;
            self.pending.app_volume.retain(|key, v| {
                *v = v.min(1.0);
                let app = apps.iter().find(|a| a.key == *key);
                app.is_none_or(|a| play.pos(a.volume) != play.pos(*v))
            });
        }
        for (page, id) in [(AUDIO, SINK.track), (APPS, APP_TRACK)] {
            let bar = volume_bar(play);
            if let Some(Control::TrackBar(t)) =
                self.sheet.pages[page].item_mut(id).map(|i| &mut i.control)
            {
                *t = TrackBar {
                    enabled: t.enabled,
                    ..bar
                };
            }
        }
        self.write();
    }

    /// The trackbar positions of the playback side (the playback row and the programs) or the
    /// recording row's; only playback runs past 100 %.
    fn scale(&self, sink: bool) -> Scale {
        Scale::new(PER_FULL, self.boost && sink)
    }

    /// `[sounds] on_connect` as saved now; a pick not yet applied stays.
    pub fn saved_connect(&mut self, connect: OnConnect) {
        if self.connect_pick == self.connect {
            self.connect_pick = connect;
        }
        self.connect = connect;
        self.write();
    }

    /// Take a snapshot from outside: the lists always follow, and so does
    /// every value the user has not changed since the last Apply.
    pub fn refresh(&mut self, snap: &Snapshot) {
        if self.dirty() {
            let rows = [true, false].map(|sink| self.refreshed_row(sink, snap));
            self.applied = snap.clone();
            for (sink, (pick, volume, mute)) in [true, false].into_iter().zip(rows) {
                self.set_pick(sink, pick);
                if sink {
                    (self.pending.sink_volume, self.pending.sink_mute) = (volume, mute);
                } else {
                    (self.pending.source_volume, self.pending.source_mute) = (volume, mute);
                }
            }
            let applied = &self.applied;
            self.pending
                .cards
                .retain(|id, on| applied.cards.iter().any(|c| c.id == *id && c.off == *on));
            for sink in [true, false] {
                self.restore_displaced(sink);
                self.leave_off_devices(sink);
            }
            let applied = &self.applied;
            let playing = |key: &String| applied.apps.iter().any(|a| a.key == *key);
            self.pending.app_volume.retain(|k, _| playing(k));
            self.pending.app_mute.retain(|k, _| playing(k));
            self.pending.app_output.retain(|k, _| playing(k));
        } else {
            self.applied = snap.clone();
            self.pending = Pending::from_snapshot(snap);
            self.displaced = [None, None];
        }
        self.write();
    }

    pub fn dirty(&self) -> bool {
        !self.changes().is_empty()
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        match ev {
            propsheet::Event::None
            | propsheet::Event::Link(_)
            | propsheet::Event::Search
            | propsheet::Event::Row => Outcome::None,
            propsheet::Event::Redraw => Outcome::Redraw,
            propsheet::Event::Page(_, form::Event::Changed(id)) => {
                self.read(id);
                Outcome::Redraw
            }
            propsheet::Event::Page(_, form::Event::Pressed(id)) if id == SINK.mixer => {
                Outcome::VolumeControl { record: false }
            }
            propsheet::Event::Page(_, form::Event::Pressed(id)) if id == SOURCE.mixer => {
                Outcome::VolumeControl { record: true }
            }
            propsheet::Event::Page(_, form::Event::Pressed(id)) => {
                self.press(id);
                Outcome::Redraw
            }
            propsheet::Event::Page(..) => Outcome::Redraw,
            propsheet::Event::Apply => match self.changes() {
                changes if changes.is_empty() => Outcome::Redraw,
                changes => {
                    self.accept();
                    Outcome::Apply(changes)
                }
            },
            propsheet::Event::Ok => match self.changes() {
                changes if changes.is_empty() => Outcome::Close,
                changes => {
                    self.accept();
                    Outcome::ApplyAndClose(changes)
                }
            },
            propsheet::Event::Cancel => {
                self.pending = Pending::from_snapshot(&self.applied);
                self.displaced = [None, None];
                self.connect_pick = self.connect;
                self.write();
                Outcome::Close
            }
        }
    }

    fn list(&self, sink: bool) -> &[Device] {
        if sink {
            &self.applied.sinks
        } else {
            &self.applied.sources
        }
    }

    fn pick(&self, sink: bool) -> Option<usize> {
        if sink {
            self.pending.sink
        } else {
            self.pending.source
        }
    }

    fn set_pick(&mut self, sink: bool, i: Option<usize>) {
        if sink {
            self.pending.sink = i;
        } else {
            self.pending.source = i;
        }
    }

    /// Whether card `id` is on in the applied snapshot. A card the
    /// snapshot does not list counts as on.
    fn card_was_on(&self, id: u32) -> bool {
        self.applied
            .cards
            .iter()
            .find(|c| c.id == id)
            .is_none_or(|c| !c.off)
    }

    fn card_on(&self, id: u32) -> bool {
        self.pending
            .cards
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.card_was_on(id))
    }

    /// Whether `d`'s card is pending on; a sink's monitor goes with its sink's card, though it has
    /// none of its own to Disable.
    fn device_on(&self, d: &Device) -> bool {
        let card = match crate::pipewire::monitored_sink(d.id) {
            Some(sink) => self
                .applied
                .sinks
                .iter()
                .find(|s| s.id == sink)
                .and_then(|s| s.card),
            None => d.card,
        };
        card.is_none_or(|c| self.card_on(c))
    }

    /// Every row of a list: its devices, then each card that is off and
    /// carries that direction.
    fn entries(&self, sink: bool) -> Vec<Entry> {
        let devices = (0..self.list(sink).len()).map(Entry::Device);
        let cards = self
            .applied
            .cards
            .iter()
            .filter(|c| c.off && if sink { c.sinks } else { c.sources })
            .map(|c| Entry::Card(c.id));
        devices.chain(cards).collect()
    }

    /// A row's name, its state line and whether it greys.
    fn entry_text(&self, e: Entry, sink: bool) -> (String, String, bool) {
        match e {
            Entry::Device(i) => {
                let d = &self.list(sink)[i];
                let name = crate::device_name(d);
                if !self.device_on(d) {
                    (name, tr!("state-disabled"), true)
                } else if self.pick(sink) == Some(i) {
                    (name, tr!("state-default"), false)
                } else {
                    (name, tr!("state-ready"), false)
                }
            }
            Entry::Card(id) => {
                let label = self
                    .applied
                    .cards
                    .iter()
                    .find(|c| c.id == id)
                    .map_or_else(String::new, |c| c.label.clone());
                if self.card_on(id) {
                    (label, String::new(), false)
                } else {
                    (label, tr!("state-disabled"), true)
                }
            }
        }
    }

    /// A device row's meter target: the sink's monitor or the source itself.
    fn target(&self, d: &Device, sink: bool) -> Option<Target> {
        match sink {
            true => Target::monitor(&self.applied, d),
            false => Target::source(&self.applied, d),
        }
    }

    /// The nodes the Audio page's rows meter while it is open: every listed device but a muted
    /// or disabled one, whose meter lies flat.
    pub fn meter_targets(&self) -> Vec<Target> {
        if self.sheet.tabs.open != AUDIO {
            return Vec::new();
        }
        [true, false]
            .into_iter()
            .flat_map(|sink| self.list(sink).iter().map(move |d| (sink, d)))
            .filter(|(_, d)| !d.mute && self.device_on(d))
            .filter_map(|(sink, d)| self.target(d, sink))
            .collect()
    }

    /// Takes the meters' levels by target, `None` for no meters at all. True when a row's meter
    /// moved.
    pub fn set_levels(&mut self, levels: Option<HashMap<Target, f64>>) -> bool {
        if levels == self.levels {
            return false;
        }
        self.levels = levels;
        for ids in [&SINK, &SOURCE] {
            let meters = self.row_meters(ids.sink);
            if let Some(Control::ListBox { list, .. }) = self.sheet.pages[AUDIO]
                .item_mut(ids.list)
                .map(|i| &mut i.control)
            {
                list.meters = meters;
            }
        }
        true
    }

    /// Each row's meter, none for an off card's row; flat and greyed for a muted or disabled
    /// device. Empty without levels or rows.
    fn row_meters(&self, sink: bool) -> Vec<Option<PeakMeter>> {
        let Some(levels) = &self.levels else {
            return Vec::new();
        };
        let entries = self.entries(sink);
        (entries.iter())
            .map(|e| {
                let Entry::Device(i) = *e else {
                    return None;
                };
                let d = &self.list(sink)[i];
                let t = self.target(d, sink)?;
                let enabled = !d.mute && self.device_on(d);
                let level = match enabled {
                    true => levels.get(&t).copied().unwrap_or(0.0),
                    false => 0.0,
                };
                Some(PeakMeter {
                    level,
                    hold: None,
                    enabled,
                })
            })
            .collect()
    }

    /// The entry the list of `ids` has selected, found again in the
    /// current snapshot: a device by name, or once its card is off, that
    /// card's row; a card's row, or once it is on, its first device.
    fn selected(&self, ids: &Row) -> Option<Entry> {
        let k = usize::from(!ids.sink);
        let i = match &self.sheet.pages[AUDIO].item(ids.list)?.control {
            Control::ListBox { list, .. } => list.selected?,
            _ => return None,
        };
        let entries = self.entries(ids.sink);
        let list = self.list(ids.sink);
        let card_row = |c: u32| entries.iter().copied().find(|e| *e == Entry::Card(c));
        match self.shown[k].get(i)? {
            Held::Device(name, card) => list
                .iter()
                .position(|d| d.name == *name)
                .map(Entry::Device)
                .or_else(|| card.and_then(card_row)),
            Held::Card(c) => card_row(*c).or_else(|| {
                list.iter()
                    .position(|d| d.card == Some(*c))
                    .map(Entry::Device)
            }),
        }
    }

    fn held(&self, e: Entry, sink: bool) -> Held {
        match e {
            Entry::Device(i) => {
                let d = &self.list(sink)[i];
                Held::Device(d.name.clone(), d.card)
            }
            Entry::Card(c) => Held::Card(c),
        }
    }

    fn entry_card(&self, e: Entry, sink: bool) -> Option<u32> {
        match e {
            Entry::Device(i) => self.list(sink)[i].card,
            Entry::Card(id) => Some(id),
        }
    }

    fn press(&mut self, id: &'static str) {
        for ids in [&SINK, &SOURCE] {
            let Some(e) = self.selected(ids) else {
                continue;
            };
            if id == ids.set_default {
                if let Entry::Device(i) = e
                    && self.device_on(&self.list(ids.sink)[i])
                {
                    self.set_pick(ids.sink, Some(i));
                    self.follow_selection(ids.sink);
                    self.displaced[usize::from(!ids.sink)] = None;
                }
            } else if id == ids.toggle
                && let Some(card) = self.entry_card(e, ids.sink)
            {
                let on = !self.card_on(card);
                if on == self.card_was_on(card) {
                    self.pending.cards.remove(&card);
                } else {
                    self.pending.cards.insert(card, on);
                }
                // A card carries both directions, so either default may
                // just have gone, or come back.
                for sink in [true, false] {
                    self.restore_displaced(sink);
                    self.leave_off_devices(sink);
                }
            }
        }
        self.write();
    }

    /// When the pending default of a direction is on a card that is now
    /// off, the first device still on takes over, and the one it replaced
    /// is remembered.
    fn leave_off_devices(&mut self, sink: bool) {
        let list = self.list(sink);
        let Some(gone) = self.pick(sink).and_then(|i| list.get(i)) else {
            return;
        };
        if self.device_on(gone) {
            return;
        }
        let gone = gone.name.clone();
        let k = usize::from(!sink);
        self.displaced[k].get_or_insert(gone);
        let list = self.list(sink);
        let next = list.iter().position(|d| self.device_on(d));
        self.set_pick(sink, next);
        self.follow_selection(sink);
    }

    /// A default a Disable moved the pick off is the pick again once its
    /// card is back on.
    fn restore_displaced(&mut self, sink: bool) {
        let k = usize::from(!sink);
        let Some(name) = &self.displaced[k] else {
            return;
        };
        let list = self.list(sink);
        let Some(i) = list.iter().position(|d| d.name == *name) else {
            return;
        };
        if !self.device_on(&list[i]) {
            return;
        }
        self.displaced[k] = None;
        self.set_pick(sink, Some(i));
        self.follow_selection(sink);
    }

    /// Every write the pending state asks for: the profiles first, since
    /// a default can only land on a device that exists, then the playback
    /// row and the recording row.
    fn changes(&self) -> Vec<Change> {
        let mut out = Vec::new();
        for (&id, &on) in &self.pending.cards {
            let Some(c) = self.applied.cards.iter().find(|c| c.id == id) else {
                continue;
            };
            if on == !c.off {
                continue;
            }
            if let Some(index) = if on { c.best } else { c.off_index } {
                out.push(Change::Profile(id, index));
            }
        }
        let p = &self.pending;
        for (sink, sel, volume, mute) in [
            (true, p.sink, p.sink_volume, p.sink_mute),
            (false, p.source, p.source_volume, p.source_mute),
        ] {
            let (list, default) = row_of(&self.applied, sink);
            let sel = sel.filter(|&i| list.get(i).is_some_and(|d| self.device_on(d)));
            let direction = if sink {
                Direction::Output
            } else {
                Direction::Input
            };
            row_changes(
                direction,
                self.scale(sink),
                (list, default, sel),
                volume,
                mute,
                &mut out,
            );
        }
        let scale = self.scale(true);
        for app in &self.applied.apps {
            let (volume, mute) = self.app_values(app);
            for id in app.ids() {
                if scale.pos(volume) != scale.pos(app.volume) {
                    out.push(Change::Volume(id, quantized(scale, volume)));
                }
                if mute != app.mute {
                    out.push(Change::Mute(id, mute));
                }
            }
            let Some(output) = self.pending.app_output.get(&app.key).map(Option::as_deref) else {
                continue;
            };
            let moving: Vec<u32> = (app.streams.iter())
                .filter(|s| s.target.as_deref() != output)
                .map(|s| s.id)
                .collect();
            if moving.is_empty() {
                continue;
            }
            let serial = match output {
                None => None,
                Some(n) => match self.applied.sinks.iter().find(|d| d.name == n) {
                    Some(d) if d.serial.is_some() => d.serial,
                    _ => continue,
                },
            };
            out.extend(moving.into_iter().map(|id| Change::Target(id, serial)));
        }
        if self.connect_pick != self.connect {
            out.push(Change::OnConnect(self.connect_pick));
        }
        out
    }

    fn app_values(&self, app: &App) -> (f64, bool) {
        let p = &self.pending;
        (
            p.app_volume.get(&app.key).copied().unwrap_or(app.volume),
            p.app_mute.get(&app.key).copied().unwrap_or(app.mute),
        )
    }

    /// The output `app` plays to with the pending pick, by `node.name`; `None` follows the default.
    fn app_output<'a>(&'a self, app: &'a App) -> Option<&'a str> {
        match self.pending.app_output.get(&app.key) {
            Some(o) => o.as_deref(),
            None => app.output(),
        }
    }

    /// The size the device lists' icons were looked up at.
    pub fn icon_px(&self) -> i32 {
        self.icon_px
    }

    /// The device rows' speaker and microphone looked up again at `icons.px`.
    pub fn set_icons(&mut self, icons: Icons) {
        self.icon_px = icons.px;
        self.icons = icons.rows();
        self.write();
    }

    pub fn set_app_icons(&mut self, icons: BTreeMap<String, AppIcon>) {
        self.app_icons = icons;
        self.write();
    }

    pub fn open(&mut self, tab: usize) {
        self.sheet.tabs.open = tab;
    }

    fn selected_app(&self) -> Option<&App> {
        let (key, _) = self.selected_shown()?;
        self.applied.apps.iter().find(|a| a.key == *key)
    }

    /// The selected row's key and program as last written, which may be gone from `applied`.
    fn selected_shown(&self) -> Option<&(String, String)> {
        match &self.sheet.pages[APPS].item(APP_LIST)?.control {
            Control::ListBox { list, .. } => self.shown_apps.get(list.selected?),
            _ => None,
        }
    }

    /// This direction's pick, volume and mute once `snap` replaces `applied`, keeping only what the user changed.
    fn refreshed_row(&self, sink: bool, snap: &Snapshot) -> (Option<usize>, f64, bool) {
        let (old_list, old_default) = row_of(&self.applied, sink);
        let (list, default) = row_of(snap, sink);
        let pick = self.pick(sink);
        let old = pick.and_then(|i| old_list.get(i));
        let moved = pick != default_index(old_list, old_default);
        let held = old
            .filter(|_| moved)
            .and_then(|o| list.iter().position(|d| d.name == o.name));
        let pick = held.or_else(|| default_index(list, default));
        let Some(d) = pick.and_then(|i| list.get(i)) else {
            return (pick, 0.0, false);
        };
        let (volume, mute) = if sink {
            (self.pending.sink_volume, self.pending.sink_mute)
        } else {
            (self.pending.source_volume, self.pending.source_mute)
        };
        match old.filter(|o| o.name == d.name) {
            Some(o) => {
                let scale = self.scale(sink);
                let volume = if scale.pos(volume) == scale.pos(o.volume) {
                    d.volume
                } else {
                    volume
                };
                (pick, volume, if mute == o.mute { d.mute } else { mute })
            }
            None => (pick, d.volume, d.mute),
        }
    }

    fn selected_name(&self, sink: bool) -> Option<String> {
        self.pick(sink)
            .and_then(|i| self.list(sink).get(i))
            .map(|d| d.name.clone())
    }

    /// Fold the pending state into `applied` so Apply greys at once. The
    /// `pw-dump` that follows the writes is what really settles it; this
    /// only spares the sheet a lit Apply in between.
    fn accept(&mut self) {
        let p = self.pending.clone();
        let (play, record) = (self.scale(true), self.scale(false));
        for (id, on) in &p.cards {
            if let Some(c) = self.applied.cards.iter_mut().find(|c| c.id == *id) {
                c.off = !on;
            }
        }
        self.pending.cards.clear();
        if let Some(name) = self.selected_name(true) {
            let i = p.sink.expect("selected_name implies a pick");
            let d = &mut self.applied.sinks[i];
            if play.pos(p.sink_volume) != play.pos(d.volume) {
                d.volume = quantized(play, p.sink_volume);
            }
            d.mute = p.sink_mute;
            self.applied.default_sink = Some(name);
        }
        if let Some(name) = self.selected_name(false) {
            let i = p.source.expect("selected_name implies a pick");
            let d = &mut self.applied.sources[i];
            if record.pos(p.source_volume) != record.pos(d.volume) {
                d.volume = quantized(record, p.source_volume);
            }
            d.mute = p.source_mute;
            self.applied.default_source = Some(name);
        }
        for app in &mut self.applied.apps {
            if let Some(v) = p.app_volume.get(&app.key)
                && play.pos(*v) != play.pos(app.volume)
            {
                app.volume = quantized(play, *v);
            }
            if let Some(m) = p.app_mute.get(&app.key) {
                app.mute = *m;
            }
            if let Some(o) = p.app_output.get(&app.key) {
                for s in &mut app.streams {
                    s.target.clone_from(o);
                }
            }
        }
        self.pending.app_volume.clear();
        self.pending.app_mute.clear();
        self.pending.app_output.clear();
        self.displaced = [None, None];
        self.write();
    }

    /// The host could not write what `accept` took: `snap` (what
    /// PipeWire last reported) is the baseline again and the picks stay
    /// pending with Apply live.
    pub fn unapplied(&mut self, snap: &Snapshot) {
        let sink = self.selected_name(true);
        let source = self.selected_name(false);
        // `accept` folded the card switches into `applied`; whatever
        // differs from the snapshot is pending again.
        for c in &self.applied.cards {
            if snap.cards.iter().any(|s| s.id == c.id && s.off != c.off) {
                self.pending.cards.insert(c.id, !c.off);
            }
        }
        let scale = self.scale(true);
        for app in &self.applied.apps {
            let Some(was) = snap.apps.iter().find(|a| a.key == app.key) else {
                continue;
            };
            if scale.pos(was.volume) != scale.pos(app.volume) {
                self.pending.app_volume.insert(app.key.clone(), app.volume);
            }
            if was.mute != app.mute {
                self.pending.app_mute.insert(app.key.clone(), app.mute);
            }
            let moved = (app.streams.iter())
                .any(|s| (was.streams.iter()).any(|w| w.id == s.id && w.target != s.target));
            if moved {
                let o = app.output().map(str::to_string);
                self.pending.app_output.insert(app.key.clone(), o);
            }
        }
        self.applied = snap.clone();
        self.pending.sink = repoint(&snap.sinks, sink.as_deref());
        self.pending.source = repoint(&snap.sources, source.as_deref());
        self.write();
    }

    fn read(&mut self, id: &'static str) {
        let page = &self.sheet.pages[AUDIO];
        let pos = |id| page.track_pos(id);
        let checked = |id| page.checked(id);
        let apps = &self.sheet.pages[APPS];
        let key = self.selected_app().map(|a| a.key.clone());
        let (play, record) = (self.scale(true), self.scale(false));
        match id {
            _ if id == CONNECT => {
                if let Some(&c) = page.combo_selected(id).and_then(|i| OnConnect::ALL.get(i)) {
                    self.connect_pick = c;
                }
            }
            _ if id == APP_TRACK => {
                if let (Some(p), Some(k)) = (apps.track_pos(id), key) {
                    self.pending.app_volume.insert(k, play.volume(p));
                }
            }
            _ if id == APP_MUTE => {
                if let (Some(c), Some(k)) = (apps.checked(id), key) {
                    self.pending.app_mute.insert(k, c);
                }
            }
            _ if id == APP_OUTPUT => {
                if let (Some(i), Some(k)) = (apps.combo_selected(id), key)
                    && i <= self.applied.sinks.len()
                {
                    let o = i.checked_sub(1).and_then(|i| self.applied.sinks.get(i));
                    self.pending.app_output.insert(k, o.map(|d| d.name.clone()));
                }
            }
            _ if id == SINK.track => {
                if let Some(p) = pos(id) {
                    self.pending.sink_volume = play.volume(p);
                }
            }
            _ if id == SOURCE.track => {
                if let Some(p) = pos(id) {
                    self.pending.source_volume = record.volume(p);
                }
            }
            _ if id == SINK.mute => {
                if let Some(c) = checked(id) {
                    self.pending.sink_mute = c;
                }
            }
            _ if id == SOURCE.mute => {
                if let Some(c) = checked(id) {
                    self.pending.source_mute = c;
                }
            }
            _ => {}
        }
        self.write();
    }

    /// After the pending default moves, the trackbar and the check show
    /// the newly picked device's own volume and mute.
    fn follow_selection(&mut self, sink: bool) {
        let d = self.pick(sink).and_then(|i| self.list(sink).get(i));
        let (v, m) = d.map(|d| (d.volume, d.mute)).unwrap_or((0.0, false));
        if sink {
            self.pending.sink_volume = v;
            self.pending.sink_mute = m;
        } else {
            self.pending.source_volume = v;
            self.pending.source_mute = m;
        }
    }

    fn write(&mut self) {
        for ids in [&SINK, &SOURCE] {
            self.write_row(ids);
        }
        let pick = OnConnect::ALL.iter().position(|&c| c == self.connect_pick);
        self.sheet.pages[AUDIO].set_combo(CONNECT, pick.unwrap_or(0));
        self.write_apps();
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty);
    }

    /// Rewrite one group box: the list (keeping its selection on the same
    /// entry), the buttons for that entry, the trackbar, the percentage
    /// and Mute.
    fn write_row(&mut self, ids: &Row) {
        let k = usize::from(!ids.sink);
        let old = self.selected(ids);
        let entries = self.entries(ids.sink);
        let rows: Vec<(String, String, bool)> = entries
            .iter()
            .map(|&e| self.entry_text(e, ids.sink))
            .collect();
        let pick = self.pick(ids.sink);
        let sel = old
            .and_then(|o| entries.iter().position(|e| *e == o))
            .or_else(|| pick.and_then(|i| entries.iter().position(|e| *e == Entry::Device(i))))
            .or_else(|| (!entries.is_empty()).then_some(0));
        let on = pick
            .and_then(|i| self.list(ids.sink).get(i))
            .is_some_and(|d| self.device_on(d));
        let (volume, mute) = if ids.sink {
            (self.pending.sink_volume, self.pending.sink_mute)
        } else {
            (self.pending.source_volume, self.pending.source_mute)
        };
        let chosen = sel.and_then(|i| entries.get(i).copied());
        let can_default = match chosen {
            Some(Entry::Device(i)) => self.device_on(&self.list(ids.sink)[i]) && pick != Some(i),
            _ => false,
        };
        let card = chosen.and_then(|e| self.entry_card(e, ids.sink));
        let (toggle_label, can_toggle) = match card {
            Some(id) => {
                let c = self.applied.cards.iter().find(|c| c.id == id);
                if self.card_on(id) {
                    (tr!("disable"), c.is_some_and(|c| c.off_index.is_some()))
                } else {
                    (tr!("enable"), c.is_some_and(|c| c.best.is_some()))
                }
            }
            None => (tr!("disable"), false),
        };
        let has_device = !self.list(ids.sink).is_empty();
        let icon = Some(Rc::new(self.icons[k].clone()));
        let meters = self.row_meters(ids.sink);
        let scale = self.scale(ids.sink);
        let page = &mut self.sheet.pages[AUDIO];
        if let Some(item) = page.item_mut(ids.list) {
            let (mut items, mut detail, mut greyed) = (Vec::new(), Vec::new(), Vec::new());
            for (name, state, grey) in rows {
                items.push(name);
                detail.push(state);
                greyed.push(grey);
            }
            if items.is_empty() {
                (items, greyed) = (vec![(ids.empty)()], vec![true]);
            }
            let top = match &item.control {
                Control::ListBox { list, .. } if list.items.len() == items.len() => list.top,
                _ => 0,
            };
            let icons = if entries.is_empty() {
                vec![None]
            } else {
                vec![icon; entries.len()]
            };
            let mut list = ListBox {
                greyed,
                detail,
                tall: true,
                meters,
                ..ListBox::new(items, None)
            };
            list.top = top;
            if let Some(i) = sel {
                list.select(i, LIST_ROWS);
            }
            item.control = Control::ListBox { list, icons };
        }
        if let Some(item) = page.item_mut(ids.set_default) {
            item.control = button(&tr!("set-default"), can_default);
        }
        if let Some(item) = page.item_mut(ids.toggle) {
            item.control = button(&toggle_label, can_toggle);
        }
        page.set_enabled(ids.mixer, has_device);
        // Through set_track, so a thumb the device moves to or from under
        // the pointer turns hot or cold.
        page.set_enabled(ids.track, on);
        page.set_track(ids.track, scale.pos(volume));
        page.set_text(ids.percent, &volume_percent(scale, volume));
        page.set_enabled(ids.percent, on);
        page.set_enabled(ids.volume_label, on);
        if let Some(item) = page.item_mut(ids.mute) {
            item.control = Control::Check {
                label: tr!("mute"),
                checked: mute && on,
                enabled: on,
                mixed: None,
            };
        }
        self.shown[k] = entries.iter().map(|&e| self.held(e, ids.sink)).collect();
    }
}

impl Sheet {
    /// Rewrite the Applications page: the program list (keeping its
    /// selection on the same program), the chosen one's icon, its output,
    /// and its trackbar, percentage and Mute.
    fn write_apps(&mut self) {
        let scale = self.scale(true);
        let old = self.selected_shown().cloned();
        let apps = &self.applied.apps;
        // A program whose stream changed its media name (the next track) keeps the selection.
        let sel = old
            .and_then(|(k, p)| {
                (apps.iter().position(|a| a.key == k))
                    .or_else(|| apps.iter().position(|a| a.program == p))
            })
            .or_else(|| (!apps.is_empty()).then_some(0));
        let rows: Vec<(String, String, Option<Canvas>)> = apps
            .iter()
            .map(|a| {
                let (volume, mute) = self.app_values(a);
                let detail = if mute {
                    tr!("muted")
                } else {
                    volume_percent(scale, volume)
                };
                let icon = self.app_icons.get(&a.key).and_then(|i| i.small.clone());
                (crate::app_name(a), detail, icon)
            })
            .collect();
        let chosen = sel.map(|i| &apps[i]);
        let (volume, mute) = chosen.map_or((0.0, false), |a| self.app_values(a));
        let large = chosen
            .and_then(|a| self.app_icons.get(&a.key))
            .and_then(|i| i.large.clone());
        let on = chosen.is_some();
        let keys = (apps.iter())
            .map(|a| (a.key.clone(), a.program.clone()))
            .collect();
        let mut outputs: Vec<String> = std::iter::once(app_default())
            .chain(self.applied.sinks.iter().map(|d| d.label.clone()))
            .collect();
        let mut output = chosen
            .and_then(|a| self.app_output(a))
            .and_then(|n| self.applied.sinks.iter().position(|d| d.name == n))
            .map_or(0, |i| i + 1);
        // Streams playing apart show a greyed last row, so picking any output is a change.
        let apart =
            chosen.is_some_and(|a| !self.pending.app_output.contains_key(&a.key) && !a.settled());
        if apart {
            output = outputs.len();
            outputs.push(app_apart());
        }

        let page = &mut self.sheet.pages[APPS];
        if let Some(item) = page.item_mut(APP_LIST) {
            let top = match &item.control {
                Control::ListBox { list, .. } if list.items.len() == rows.len() => list.top,
                _ => 0,
            };
            let (mut list, icons) = if rows.is_empty() {
                let mut l = ListBox::new(vec![app_empty()], None);
                l.greyed = vec![true];
                (l, vec![None])
            } else {
                let mut items = Vec::new();
                let mut detail = Vec::new();
                let mut icons = Vec::new();
                for (label, d, icon) in rows {
                    items.push(label);
                    detail.push(d);
                    icons.push(icon.map(Rc::new));
                }
                let mut l = ListBox::new(items, None);
                l.detail = detail;
                (l, icons)
            };
            list.top = top;
            if let Some(i) = sel {
                list.select(i, APP_ROWS);
            }
            item.control = Control::ListBox { list, icons };
        }
        if let Some(item) = page.item_mut(APP_ICON) {
            item.control = Control::Picture {
                canvas: large,
                frame: 0,
                sharp: None,
            };
        }
        let same = match page.item(APP_OUTPUT).map(|i| &i.control) {
            Some(Control::Combo(c)) => c.items.iter().map(|i| &i.text).eq(outputs.iter()),
            _ => false,
        };
        if same {
            page.set_combo(APP_OUTPUT, output);
        } else {
            page.set_combo_rows(APP_OUTPUT, &outputs, output, APP_OUTPUT_ROWS);
        }
        if let Some(Control::Combo(c)) = page.item_mut(APP_OUTPUT).map(|i| &mut i.control)
            && let Some(row) = c.items.get_mut(outputs.len() - 1)
        {
            row.greyed = apart;
        }
        page.set_enabled(APP_OUTPUT, on);
        page.set_enabled(APP_OUTPUT_LABEL, on);
        page.set_enabled(APP_TRACK, on);
        page.set_track(APP_TRACK, scale.pos(volume));
        page.set_text(
            APP_PERCENT,
            &if on {
                volume_percent(scale, volume)
            } else {
                String::new()
            },
        );
        page.set_enabled(APP_PERCENT, on);
        page.set_enabled(APP_VOLUME_LABEL, on);
        if let Some(item) = page.item_mut(APP_MUTE) {
            item.control = Control::Check {
                label: tr!("mute"),
                checked: mute && on,
                enabled: on,
                mixed: None,
            };
        }
        self.shown_apps = keys;
    }
}

fn app_items() -> Vec<Item> {
    let inset = (ICON_CELL - ICON_PX) / 2;
    let y = SINK_Y;
    let list_h = APP_ROWS as i32 * listbox::ROW_H + 4;
    vec![
        Item::new(
            APP_GROUP,
            Rect::new(21, y, 320, SOURCE_Y + GROUP_H - y),
            Control::Group {
                title: tr!("program-volume"),
                enabled: true,
            },
        ),
        Item::new(
            APP_ICON,
            Rect::new(28 + inset, y + 18 + inset, ICON_PX, ICON_PX),
            Control::Picture {
                canvas: None,
                frame: 0,
                sharp: None,
            },
        )
        .grows(),
        Item::new(
            APP_LIST,
            Rect::new(70, y + 18, 261, list_h),
            Control::ListBox {
                list: ListBox::new(Vec::new(), None),
                icons: Vec::new(),
            },
        )
        .named(tr!("programs-list")),
        Item::label_at(
            APP_OUTPUT_LABEL,
            71,
            APP_OUTPUT_Y + 4,
            44,
            &tr!("output-label"),
        ),
        Item::combo(
            APP_OUTPUT,
            120,
            APP_OUTPUT_Y,
            211,
            &[&app_default()],
            APP_OUTPUT_ROWS,
        ),
        Item::label_at(
            APP_VOLUME_LABEL,
            71,
            APP_TRACK_Y + 4,
            44,
            &tr!("volume-label"),
        ),
        Item::new(
            APP_TRACK,
            Rect::new(120, APP_TRACK_Y, 130, trackbar::HEIGHT),
            Control::TrackBar(volume_bar(Scale::new(PER_FULL, false))),
        )
        .valued_by(APP_PERCENT),
        Item::label_at(APP_PERCENT, 256, APP_TRACK_Y + 4, 30, ""),
        Item::new(
            APP_MUTE,
            Rect::new(290, APP_TRACK_Y + 8, 13, 13),
            Control::Check {
                label: tr!("mute"),
                checked: false,
                enabled: true,
                mixed: None,
            },
        ),
    ]
}

fn button(label: &str, enabled: bool) -> Control {
    Control::Button {
        label: label.into(),
        enabled,
        default: false,
    }
}

/// A volume as the label beside its slider shows it, in steps of 5%.
fn volume_percent(scale: Scale, volume: f64) -> String {
    tr!(
        "volume-percent",
        percent = scale.percent(scale.pos(volume)) as i64
    )
}

/// A volume trackbar at position 0 on `scale`, shaded past 100 % when it runs on.
fn volume_bar(scale: Scale) -> TrackBar {
    TrackBar::new(0, scale.count()).boosted(scale.full_at())
}

/// A volume rounded to the trackbar's step, which is all the sheet can
/// express and so all it ever compares.
fn quantized(scale: Scale, volume: f64) -> f64 {
    scale.volume(scale.pos(volume))
}

/// The index of the default device in `list`: the one the metadata names,
/// else the first. An empty list has none.
fn default_index(list: &[Device], default: Option<&str>) -> Option<usize> {
    default
        .and_then(|n| list.iter().position(|d| d.name == n))
        .or_else(|| (!list.is_empty()).then_some(0))
}

/// The playback or recording devices of `snap` and the name of their default.
fn row_of(snap: &Snapshot, sink: bool) -> (&[Device], Option<&str>) {
    if sink {
        (&snap.sinks, snap.default_sink.as_deref())
    } else {
        (&snap.sources, snap.default_source.as_deref())
    }
}

fn repoint(list: &[Device], name: Option<&str>) -> Option<usize> {
    name.and_then(|n| list.iter().position(|d| d.name == n))
        .or_else(|| (!list.is_empty()).then_some(0))
}

/// One row's writes. Picking the device that is already default is not a
/// change, so a sheet whose metadata names nothing still opens clean. A duplex
/// node is in both rows: the playback row's level change wins over the recording row's.
fn row_changes(
    direction: Direction,
    scale: Scale,
    (list, default, sel): (&[Device], Option<&str>, Option<usize>),
    volume: f64,
    mute: bool,
    out: &mut Vec<Change>,
) {
    let Some(d) = sel.and_then(|i| list.get(i)) else {
        return;
    };
    if sel != default_index(list, default) {
        out.push(Change::Default(direction, d.name.clone()));
    }
    let volume_set = out
        .iter()
        .any(|c| matches!(c, Change::Volume(id, _) if *id == d.id));
    if !volume_set && scale.pos(volume) != scale.pos(d.volume) {
        out.push(Change::Volume(d.id, quantized(scale, volume)));
    }
    let mute_set = out
        .iter()
        .any(|c| matches!(c, Change::Mute(id, _) if *id == d.id));
    if !mute_set && mute != d.mute {
        out.push(Change::Mute(d.id, mute));
    }
}

fn row_items(ids: &Row, y: i32, title: &str) -> Vec<Item> {
    vec![
        Item::new(
            ids.group,
            Rect::new(21, y, 320, GROUP_H),
            Control::Group {
                title: title.into(),
                enabled: true,
            },
        ),
        Item::new(
            ids.list,
            Rect::new(31, y + 18, 300, LIST_H),
            Control::ListBox {
                list: ListBox::new(Vec::new(), None),
                icons: Vec::new(),
            },
        )
        .named(match ids.sink {
            true => tr!("playback-devices"),
            false => tr!("recording-devices"),
        }),
        // Two 74 px buttons and the 105 px Volume..., 4 px apart, end
        // under the list's right edge.
        Item::new(
            ids.set_default,
            Rect::new(70, y + BUTTONS_DY, 74, 23),
            button(&tr!("set-default"), false),
        ),
        Item::new(
            ids.toggle,
            Rect::new(148, y + BUTTONS_DY, 74, 23),
            button(&tr!("disable"), false),
        ),
        Item::new(
            ids.mixer,
            Rect::new(226, y + BUTTONS_DY, 105, 23),
            button(&(ids.mixer_label)(), true),
        ),
        // A label's text is drawn from the rect's left edge, centred in its
        // height.
        Item::label_at(
            ids.volume_label,
            71,
            y + TRACK_DY + 4,
            44,
            &tr!("volume-label"),
        ),
        Item::new(
            ids.track,
            Rect::new(120, y + TRACK_DY, 130, trackbar::HEIGHT),
            Control::TrackBar(volume_bar(Scale::new(PER_FULL, false))),
        )
        .valued_by(ids.percent),
        Item::label_at(ids.percent, 256, y + TRACK_DY + 4, 30, ""),
        Item::new(
            ids.mute,
            Rect::new(290, y + TRACK_DY + 8, 13, 13),
            Control::Check {
                label: tr!("mute"),
                checked: false,
                enabled: true,
                mixed: None,
            },
        ),
    ]
}

impl Pending {
    fn from_snapshot(snap: &Snapshot) -> Pending {
        let sink = default_index(&snap.sinks, snap.default_sink.as_deref());
        let source = default_index(&snap.sources, snap.default_source.as_deref());
        let at = |list: &[Device], i: Option<usize>| {
            i.and_then(|i| list.get(i))
                .map(|d| (d.volume, d.mute))
                .unwrap_or((0.0, false))
        };
        let (sink_volume, sink_mute) = at(&snap.sinks, sink);
        let (source_volume, source_mute) = at(&snap.sources, source);
        Pending {
            sink,
            source,
            sink_volume,
            sink_mute,
            source_volume,
            source_mute,
            cards: BTreeMap::new(),
            app_volume: BTreeMap::new(),
            app_mute: BTreeMap::new(),
            app_output: BTreeMap::new(),
        }
    }
}

/// Reprise's own picture for theme icon `name` at the group boxes' size. The form draws a
/// scale 1 picture's pixels as whole cells, as a scale 2 drawing of these would.
fn own_icon(name: &str, px: i32) -> Canvas {
    reprisekit::art::standin::draw(&[name], px, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipewire::Card;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::{FontConfig, Theme};

    fn dev(id: u32, name: &str, label: &str, volume: f64, mute: bool, card: Option<u32>) -> Device {
        Device {
            id,
            name: name.into(),
            serial: Some(id.into()),
            label: label.into(),
            volume,
            mute,
            card,
            channels: Default::default(),
            route: None,
        }
    }

    fn card(id: u32, label: &str, off: bool) -> Card {
        Card {
            id,
            serial: Some(id.into()),
            label: label.into(),
            off,
            sinks: true,
            sources: true,
            off_index: Some(0),
            best: Some(2),
        }
    }

    /// A null sink with no card, the built-in card's speaker (default)
    /// and mic, and a USB card that is switched off.
    fn fixture() -> Snapshot {
        Snapshot {
            sinks: vec![
                dev(51, "auto_null", "Dummy Output", 1.0, false, None),
                dev(52, "speaker", "Speaker", 0.5, false, Some(40)),
            ],
            sources: vec![dev(60, "mic", "Built-in Microphone", 0.8, true, Some(40))],
            default_sink: Some("speaker".into()),
            default_source: Some("mic".into()),
            configured_sink: None,
            configured_source: None,
            cards: vec![
                card(40, "Built-in Audio", false),
                card(41, "USB Headset", true),
            ],
            apps: Vec::new(),
        }
    }

    fn sheet(snap: &Snapshot) -> Sheet {
        Sheet::new(snap, Icons::default(), OnConnect::Playback, false)
    }

    #[test]
    fn every_control_on_every_page_has_a_name() {
        let mut s = sheet(&fixture());
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        assert_eq!(
            s.sheet.unnamed(&text, theme.fonts.size_px),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_row_the_theme_has_no_icon_for_wears_reprises_speaker_or_microphone() {
        let s = sheet(&fixture());
        for (id, name) in [(SINK.list, SPEAKER_ICON), (SOURCE.list, MIC_ICON)] {
            let Some(Control::ListBox { icons, .. }) = s.sheet.open().item(id).map(|i| &i.control)
            else {
                panic!("{id} is a list");
            };
            let own = reprisekit::art::standin::draw(&[name], ICON_PX, 1);
            for icon in icons {
                let icon = icon.as_ref().expect("every row wears an icon");
                assert!(icon.pixels == own.pixels, "{id} wears Reprise's {name}");
            }
        }
    }

    /// Both pages fit their text under every interface and text size.
    #[test]
    fn the_pages_fit_their_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let s = sheet(&fixture()).sheet;
            s.tabs.labels.into_iter().zip(s.pages).collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// A device list's rows as "name (state)", or the name alone where the state line is empty.
    fn rows(l: &ListBox) -> Vec<String> {
        (l.items.iter().enumerate())
            .map(
                |(i, name)| match l.detail.get(i).filter(|d| !d.is_empty()) {
                    Some(d) => format!("{name} ({d})"),
                    None => name.clone(),
                },
            )
            .collect()
    }

    fn list(s: &Sheet, id: &str) -> ListBox {
        match &s.sheet.open().item(id).expect("list exists").control {
            Control::ListBox { list, .. } => list.clone(),
            other => panic!("{id} is {other:?}"),
        }
    }

    fn button_state(s: &Sheet, id: &str) -> (String, bool) {
        match &s.sheet.open().item(id).expect("button exists").control {
            Control::Button { label, enabled, .. } => (label.clone(), *enabled),
            other => panic!("{id} is {other:?}"),
        }
    }

    fn label_text(s: &Sheet, id: &str) -> String {
        match &s.sheet.open().item(id).expect("label exists").control {
            Control::Label { text, .. } => text.clone(),
            other => panic!("{id} is {other:?}"),
        }
    }

    fn track(s: &Sheet, id: &str) -> TrackBar {
        match &s.sheet.open().item(id).expect("trackbar exists").control {
            Control::TrackBar(t) => *t,
            other => panic!("{id} is {other:?}"),
        }
    }

    fn check(s: &Sheet, id: &str) -> (bool, bool) {
        match &s.sheet.open().item(id).expect("check exists").control {
            Control::Check {
                checked, enabled, ..
            } => (*checked, *enabled),
            other => panic!("{id} is {other:?}"),
        }
    }

    fn select(s: &mut Sheet, id: &'static str, row: usize) {
        s.sheet.open_mut().focus_id(id);
        let ev = s.sheet.key(form::Key::Home, None);
        s.event(ev);
        for _ in 0..row {
            let ev = s.sheet.key(form::Key::Down, None);
            s.event(ev);
        }
    }

    fn press_button(s: &mut Sheet, id: &'static str) -> Outcome {
        s.event(propsheet::Event::Page(0, form::Event::Pressed(id)))
    }

    #[test]
    fn each_rows_volume_button_opens_volume_control_on_its_side() {
        let mut s = sheet(&fixture());
        assert_eq!(
            rect_of(&s, SINK.mixer),
            Rect::new(226, SINK_Y + BUTTONS_DY, 105, 23)
        );
        assert_eq!(
            rect_of(&s, SOURCE.mixer),
            Rect::new(226, SOURCE_Y + BUTTONS_DY, 105, 23)
        );
        assert_eq!(
            rect_of(&s, SINK.mixer).right(),
            rect_of(&s, SINK.list).right(),
            "flush with the list"
        );
        assert_eq!(
            press_button(&mut s, SINK.mixer),
            Outcome::VolumeControl { record: false }
        );
        assert_eq!(
            press_button(&mut s, SOURCE.mixer),
            Outcome::VolumeControl { record: true }
        );
        assert!(!s.dirty(), "opening it changes nothing");
    }

    #[test]
    fn the_lists_show_devices_then_disabled_cards() {
        let s = sheet(&fixture());
        let l = list(&s, SINK.list);
        assert_eq!(
            rows(&l),
            vec![
                "Dummy Output (Ready)",
                "Speaker (Default Device)",
                "USB Headset (Disabled)"
            ]
        );
        assert_eq!(l.greyed, vec![false, false, true]);
        assert_eq!(l.selected, Some(1), "the default is selected");
        assert_eq!(
            rows(&list(&s, SOURCE.list)),
            vec![
                "Built-in Microphone (Default Device)",
                "USB Headset (Disabled)"
            ]
        );
        assert_eq!(
            button_state(&s, SINK.set_default),
            ("&Set Default".into(), false),
            "already the default"
        );
        assert_eq!(button_state(&s, SINK.toggle), ("&Disable".into(), true));
        assert!(!s.dirty(), "a sheet opens with nothing to apply");
    }

    #[test]
    fn set_default_pends_until_apply() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 0);
        assert!(button_state(&s, SINK.set_default).1);
        press_button(&mut s, SINK.set_default);
        assert_eq!(
            rows(&list(&s, SINK.list))[0],
            "Dummy Output (Default Device)"
        );
        assert_eq!(track(&s, SINK.track).pos, 20, "Dummy Output's own volume");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Default(Direction::Output, "auto_null".into())])
        );
        assert!(!s.dirty(), "Apply greys again until PipeWire disagrees");
    }

    #[test]
    fn a_duplex_node_in_both_rows_gets_one_level_write() {
        let duplex = dev(70, "interface", "Studio Interface", 0.5, false, None);
        let snap = Snapshot {
            sinks: vec![duplex.clone()],
            sources: vec![duplex],
            default_sink: Some("interface".into()),
            default_source: Some("interface".into()),
            ..Snapshot::default()
        };
        let nudge = |s: &mut Sheet, track: &str, key| {
            s.sheet.open_mut().focus_id(track);
            let ev = s.sheet.key(key, None);
            s.event(ev);
        };
        let applied = |mut s: Sheet| match s.event(propsheet::Event::Apply) {
            Outcome::Apply(changes) => changes,
            other => panic!("not an Apply: {other:?}"),
        };
        let mut playback = sheet(&snap);
        nudge(&mut playback, SINK.track, form::Key::Left);
        let playback = applied(playback);
        assert!(matches!(playback[..], [Change::Volume(70, _)]));

        let mut both = sheet(&snap);
        nudge(&mut both, SINK.track, form::Key::Left);
        nudge(&mut both, SOURCE.track, form::Key::Right);
        assert_eq!(applied(both), playback, "the playback row's level wins");

        let mut recording = sheet(&snap);
        nudge(&mut recording, SOURCE.track, form::Key::Right);
        let recording = applied(recording);
        assert!(matches!(recording[..], [Change::Volume(70, v)] if v > 0.5));
    }

    #[test]
    fn a_monitor_picked_as_the_default_input_gets_its_own_level_write() {
        let speakers = dev(70, "speakers", "Speakers", 0.5, false, None);
        let snap = Snapshot {
            sources: vec![Device::monitor_of(
                &speakers,
                0.5,
                false,
                Default::default(),
            )],
            sinks: vec![speakers],
            default_sink: Some("speakers".into()),
            default_source: Some("speakers".into()),
            ..Snapshot::default()
        };
        let mut s = sheet(&snap);
        let monitor = crate::pipewire::monitor_id(70);
        assert_eq!(
            s.entry_text(Entry::Device(0), false),
            ("Monitor of Speakers".into(), "Default Device".into(), false)
        );
        s.sheet.open_mut().focus_id(SINK.track);
        let ev = s.sheet.key(form::Key::Left, None);
        s.event(ev);
        s.sheet.open_mut().focus_id(SOURCE.track);
        let ev = s.sheet.key(form::Key::Right, None);
        s.event(ev);
        match s.event(propsheet::Event::Apply) {
            Outcome::Apply(changes) => assert!(
                matches!(changes[..], [Change::Volume(70, a), Change::Volume(m, b)]
                    if m == monitor && a < 0.5 && b > 0.5),
                "{changes:?}"
            ),
            other => panic!("not an Apply: {other:?}"),
        }
    }

    #[test]
    fn a_device_without_a_card_cannot_be_disabled() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 0);
        assert_eq!(button_state(&s, SINK.toggle), ("&Disable".into(), false));
    }

    #[test]
    fn disabling_the_card_of_a_sink_whose_monitor_is_the_default_input_moves_the_input() {
        let speaker = dev(52, "speaker", "Speaker", 0.5, false, Some(40));
        let mut snap = fixture();
        snap.sources = vec![
            dev(61, "usb-mic", "USB Microphone", 0.8, false, None),
            Device::monitor_of(&speaker, 0.5, false, Default::default()),
        ];
        snap.default_source = Some("speaker".into());
        let mut s = sheet(&snap);
        select(&mut s, SOURCE.list, 1);
        assert_eq!(button_state(&s, SOURCE.toggle), ("&Disable".into(), false));
        select(&mut s, SINK.list, 1);
        press_button(&mut s, SINK.toggle);
        assert_eq!(
            rows(&list(&s, SOURCE.list))[..2],
            [
                "USB Microphone (Default Device)",
                "Monitor of Speaker (Disabled)"
            ]
        );
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![
                Change::Profile(40, 0),
                Change::Default(Direction::Output, "auto_null".into()),
                Change::Default(Direction::Input, "usb-mic".into())
            ])
        );
    }

    #[test]
    fn disabling_the_default_card_moves_the_default() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 1);
        press_button(&mut s, SINK.toggle);
        let l = list(&s, SINK.list);
        assert_eq!(
            rows(&l)[0],
            "Dummy Output (Default Device)",
            "the next enabled device"
        );
        assert_eq!(rows(&l)[1], "Speaker (Disabled)");
        assert_eq!(button_state(&s, SINK.toggle).0, "&Enable");
        assert_eq!(
            rows(&list(&s, SOURCE.list))[0],
            "Built-in Microphone (Disabled)"
        );
        assert!(!track(&s, SOURCE.track).enabled);
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![
                Change::Profile(40, 0),
                Change::Default(Direction::Output, "auto_null".into())
            ])
        );
    }

    #[test]
    fn enabling_an_off_card_picks_its_best_profile() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 2);
        assert_eq!(button_state(&s, SINK.toggle), ("&Enable".into(), true));
        assert!(
            !button_state(&s, SINK.set_default).1,
            "no device to make default yet"
        );
        press_button(&mut s, SINK.toggle);
        assert_eq!(rows(&list(&s, SINK.list))[2], "USB Headset");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Profile(41, 2)])
        );
    }

    #[test]
    fn a_toggle_pressed_twice_leaves_nothing_pending() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 2);
        press_button(&mut s, SINK.toggle);
        press_button(&mut s, SINK.toggle);
        assert!(!s.dirty());
    }

    #[test]
    fn disabling_and_enabling_the_default_card_puts_the_defaults_back() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 1);
        press_button(&mut s, SINK.toggle);
        press_button(&mut s, SINK.toggle);
        assert!(!s.dirty(), "nothing is left to apply");
        assert_eq!(rows(&list(&s, SINK.list))[1], "Speaker (Default Device)");
        assert_eq!(
            rows(&list(&s, SOURCE.list))[0],
            "Built-in Microphone (Default Device)"
        );
        assert!(track(&s, SOURCE.track).enabled);
    }

    #[test]
    fn after_a_disable_lands_the_selection_follows_the_card() {
        let mut snap = fixture();
        snap.sinks = vec![
            dev(52, "speaker", "Speaker", 0.5, false, Some(40)),
            dev(53, "loop", "Loopback", 0.5, false, Some(45)),
        ];
        snap.cards.push(card(45, "Loopback Card", false));
        let mut s = sheet(&snap);
        select(&mut s, SINK.list, 0);
        press_button(&mut s, SINK.toggle);
        s.event(propsheet::Event::Apply);

        let mut next = snap.clone();
        next.sinks.remove(0);
        next.sources.clear();
        next.cards[0].off = true;
        next.default_sink = Some("loop".into());
        s.refresh(&next);
        let l = list(&s, SINK.list);
        assert_eq!(
            rows(&l),
            vec![
                "Loopback (Default Device)",
                "Built-in Audio (Disabled)",
                "USB Headset (Disabled)"
            ]
        );
        assert_eq!(
            l.selected,
            Some(1),
            "still on the card that was switched off"
        );
        assert_eq!(button_state(&s, SINK.toggle).0, "&Enable");
    }

    #[test]
    fn the_percentage_follows_the_trackbar() {
        let mut s = sheet(&fixture());
        assert_eq!(label_text(&s, SINK.percent), "50%");
        s.sheet.open_mut().focus_id(SINK.track);
        let ev = s.sheet.key(form::Key::Right, None);
        s.event(ev);
        assert_eq!(label_text(&s, SINK.percent), "55%");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Volume(52, 0.55)])
        );
    }

    fn loud() -> Snapshot {
        let mut snap = playing();
        snap.sinks[1].volume = 1.3;
        snap.sources[0].volume = 1.3;
        snap.apps[0].volume = 1.2;
        snap
    }

    #[test]
    fn with_boost_a_speaker_at_130_percent_reads_130_and_steps_down_from_there() {
        let mut s = Sheet::new(&loud(), Icons::default(), OnConnect::Playback, true);
        let t = track(&s, SINK.track);
        assert_eq!((t.pos, t.count, t.full_at), (26, 31, Some(20)));
        assert_eq!(label_text(&s, SINK.percent), "130%");
        let mic = track(&s, SOURCE.track);
        assert_eq!(
            (mic.pos, mic.count, mic.full_at),
            (20, 21, None),
            "recording stops at 100 %"
        );
        assert!(!s.dirty());
        s.sheet.open_mut().focus_id(SINK.track);
        let ev = s.sheet.key(form::Key::Left, None);
        s.event(ev);
        assert_eq!(label_text(&s, SINK.percent), "125%");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Volume(52, 1.25)])
        );
    }

    #[test]
    fn with_boost_a_program_slider_runs_to_150_percent() {
        let mut s = Sheet::new(&loud(), Icons::default(), OnConnect::Playback, true);
        select_app(&mut s, 0);
        let t = track(&s, APP_TRACK);
        assert_eq!((t.pos, t.count, t.full_at), (24, 31, Some(20)));
        assert_eq!(label_text(&s, APP_PERCENT), "120%");
        assert_eq!(list(&s, APP_LIST).detail[0], "120%");
        s.sheet.open_mut().focus_id(APP_TRACK);
        let ev = s.sheet.key(form::Key::End, None);
        s.event(ev);
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Volume(90, 1.5), Change::Volume(91, 1.5)])
        );
    }

    #[test]
    fn turning_boost_on_and_off_rebuilds_the_volume_sliders() {
        let mut s = sheet(&loud());
        let t = track(&s, SINK.track);
        assert_eq!((t.pos, t.count, t.full_at), (20, 21, None));
        assert_eq!(label_text(&s, SINK.percent), "100%");
        assert!(!s.dirty(), "a speaker past 100 % is left alone");
        s.set_boost(true);
        let t = track(&s, SINK.track);
        assert_eq!((t.pos, t.count, t.full_at), (26, 31, Some(20)));
        assert_eq!(label_text(&s, SINK.percent), "130%");
        let app_count = |s: &Sheet| match s.sheet.pages[APPS].item(APP_TRACK).map(|i| &i.control) {
            Some(Control::TrackBar(t)) => t.count,
            other => panic!("{other:?}"),
        };
        assert_eq!(app_count(&s), 31);
        s.set_boost(false);
        assert_eq!(track(&s, SINK.track).count, 21);
        assert_eq!(app_count(&s), 21);
        assert_eq!(label_text(&s, SINK.percent), "100%");
        assert!(!s.dirty());

        s.set_boost(true);
        s.sheet.open_mut().focus_id(SINK.track);
        let ev = s.sheet.key(form::Key::End, None);
        s.event(ev);
        select_app(&mut s, 0);
        s.sheet.open_mut().focus_id(APP_TRACK);
        let ev = s.sheet.key(form::Key::End, None);
        s.event(ev);
        assert_eq!(label_text(&s, APP_PERCENT), "150%");
        assert!(s.dirty());
        s.set_boost(false);
        assert!(
            !s.dirty(),
            "150 % pending comes down to 100 %, which the rows already show"
        );
        s.set_boost(true);
        assert_eq!(
            label_text(&s, APP_PERCENT),
            "120%",
            "the program's own volume"
        );
        s.sheet.tabs.open = AUDIO;
        assert_eq!(
            label_text(&s, SINK.percent),
            "130%",
            "the speaker's own volume"
        );
        assert!(!s.dirty());
    }

    #[test]
    fn an_apply_leaves_an_untouched_volume_past_100_percent_alone() {
        let mut s = sheet(&loud());
        s.sheet.open_mut().focus_id(SINK.mute);
        let ev = s.sheet.key(form::Key::Space, None);
        s.event(ev);
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Mute(52, true)])
        );
        assert_eq!(s.applied.sinks[1].volume, 1.3);
        s.set_boost(true);
        assert!(!s.dirty());
    }

    #[test]
    fn a_failed_apply_leaves_the_picks_pending() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 2);
        press_button(&mut s, SINK.toggle);
        select(&mut s, SINK.list, 0);
        press_button(&mut s, SINK.set_default);
        let want = Outcome::Apply(vec![
            Change::Profile(41, 2),
            Change::Default(Direction::Output, "auto_null".into()),
        ]);
        assert_eq!(s.event(propsheet::Event::Apply), want);
        assert!(!s.dirty());
        s.unapplied(&fixture());
        assert!(s.dirty(), "the picks are pending again");
        assert_eq!(s.pending.sink, Some(0), "and still name Dummy Output");
        assert!(matches!(
            s.sheet.open().item(propsheet::APPLY).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        ));
        assert_eq!(
            s.event(propsheet::Event::Apply),
            want,
            "a second Apply writes the same changes"
        );
    }

    #[test]
    fn ok_applies_and_closes_and_cancel_discards() {
        let mut s = sheet(&fixture());
        s.sheet.open_mut().focus_id(SINK.mute);
        let ev = s.sheet.key(form::Key::Space, None);
        s.event(ev);
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::ApplyAndClose(vec![Change::Mute(52, true)])
        );

        let mut s = sheet(&fixture());
        s.sheet.open_mut().focus_id(SINK.mute);
        let ev = s.sheet.key(form::Key::Space, None);
        s.event(ev);
        select(&mut s, SINK.list, 2);
        press_button(&mut s, SINK.toggle);
        assert_eq!(s.event(propsheet::Event::Cancel), Outcome::Close);
        assert!(!s.dirty(), "Cancel puts the sheet back, cards included");
        assert_eq!(check(&s, SINK.mute), (false, true));

        let mut s = sheet(&fixture());
        assert_eq!(s.event(propsheet::Event::Ok), Outcome::Close);
    }

    #[test]
    fn an_outside_refresh_updates_a_clean_page_and_spares_a_dirty_one() {
        let mut s = sheet(&fixture());
        let mut next = fixture();
        next.sinks[1].volume = 0.25;
        next.sinks[1].mute = true;
        s.refresh(&next);

        assert_eq!(track(&s, SINK.track).pos, 5);
        assert_eq!(label_text(&s, SINK.percent), "25%");
        assert_eq!(check(&s, SINK.mute), (true, true));
        assert!(!s.dirty(), "the page followed PipeWire, so nothing pends");

        let mut s = sheet(&fixture());
        s.sheet.open_mut().focus_id(SINK.track);
        let ev = s.sheet.key(form::Key::Right, None);
        s.event(ev);
        s.refresh(&next);
        assert_eq!(track(&s, SINK.track).pos, 11, "the pending volume stands");
        assert!(s.dirty());
    }

    #[test]
    fn a_refresh_keeps_the_pending_default_on_the_same_device() {
        let mut s = sheet(&fixture());
        select(&mut s, SINK.list, 0);
        press_button(&mut s, SINK.set_default);
        assert_eq!(s.pending.sink, Some(0), "auto_null picked");

        let mut next = fixture();
        next.sinks
            .insert(0, dev(70, "usb", "USB Speaker", 1.0, false, None));
        s.refresh(&next);

        assert_eq!(s.pending.sink, Some(1), "still auto_null");
        assert_eq!(
            rows(&list(&s, SINK.list))[1],
            "Dummy Output (Default Device)"
        );
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Default(Direction::Output, "auto_null".into())])
        );
    }

    #[test]
    fn a_refresh_never_picks_a_device_on_a_card_pending_off() {
        let mut snap = fixture();
        snap.sinks
            .push(dev(53, "headset", "Headset", 0.7, false, Some(42)));
        snap.cards.push(card(42, "Headset Card", false));
        let mut s = sheet(&snap);
        select(&mut s, SINK.list, 2);
        press_button(&mut s, SINK.toggle);
        assert_eq!(s.pending.sink, Some(1), "the speaker stays picked");

        let mut next = snap.clone();
        next.default_sink = Some("headset".into());
        s.refresh(&next);

        assert_eq!(s.pending.sink, Some(0), "the first device still on");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![
                Change::Profile(42, 0),
                Change::Default(Direction::Output, "auto_null".into())
            ])
        );
    }

    fn toggle_mpv_mute(s: &mut Sheet) {
        select_app(s, 1);
        s.sheet.open_mut().focus_id(APP_MUTE);
        let ev = s.sheet.key(form::Key::Space, None);
        s.event(ev);
        assert!(s.dirty());
    }

    #[test]
    fn a_refresh_after_a_program_change_keeps_the_device_rows_fresh() {
        let mut unplugged = playing();
        unplugged.sinks.remove(1);
        unplugged.default_sink = Some("auto_null".into());
        let mut turned_down = playing();
        turned_down.sinks[1].volume = 0.25;
        turned_down.sinks[1].mute = true;
        turned_down.sources[0].volume = 0.4;
        let mut moved = playing();
        moved.default_sink = Some("auto_null".into());
        moved.sinks[0].volume = 0.6;

        for (what, next) in [
            ("default unplugged", unplugged),
            ("levels changed", turned_down),
            ("default moved", moved),
        ] {
            let mut s = sheet(&playing());
            toggle_mpv_mute(&mut s);
            s.refresh(&next);
            assert_eq!(
                s.event(propsheet::Event::Apply),
                Outcome::Apply(vec![Change::Mute(92, false)]),
                "{what}: only the program's mute is written"
            );
        }
    }

    #[test]
    fn a_picked_default_that_leaves_falls_back_to_the_new_default_and_its_levels() {
        let mut s = sheet(&playing());
        select(&mut s, SINK.list, 0);
        press_button(&mut s, SINK.set_default);
        toggle_mpv_mute(&mut s);

        let mut next = playing();
        next.sinks.remove(0);
        next.sinks[0].volume = 0.25;
        s.refresh(&next);

        assert_eq!(s.pending.sink, Some(0), "speaker");
        assert_eq!((s.pending.sink_volume, s.pending.sink_mute), (0.25, false));
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Mute(92, false)])
        );
    }

    fn meters(s: &Sheet, id: &str) -> Vec<Option<PeakMeter>> {
        list(s, id).meters
    }

    #[test]
    fn every_unmuted_enabled_device_is_metered_while_the_audio_page_is_open() {
        let snap = fixture();
        let mut s = sheet(&snap);
        let monitor = |i: usize| Target::monitor(&snap, &snap.sinks[i]).unwrap();
        assert_eq!(
            s.meter_targets(),
            [monitor(0), monitor(1)],
            "the muted microphone is not recorded"
        );
        let mut live = snap.clone();
        live.sources[0].mute = false;
        s.refresh(&live);
        let mic = Target::source(&live, &live.sources[0]).unwrap();
        assert_eq!(s.meter_targets(), [monitor(0), monitor(1), mic]);
        s.open(APPS);
        assert_eq!(
            s.meter_targets(),
            [],
            "the Applications page meters nothing"
        );
        s.open(AUDIO);
        live.sources.clear();
        s.refresh(&live);
        assert_eq!(s.meter_targets(), [monitor(0), monitor(1)], "the mic left");
        select(&mut s, SINK.list, 1);
        press_button(&mut s, SINK.toggle);
        assert_eq!(
            s.meter_targets(),
            [monitor(0)],
            "a device to be disabled is not recorded"
        );
    }

    #[test]
    fn each_device_row_shows_its_level_a_muted_one_lies_flat_and_greyed() {
        let snap = fixture();
        let mut s = sheet(&snap);
        assert_eq!(meters(&s, SINK.list), [], "no meters before levels come");
        let speaker = Target::monitor(&snap, &snap.sinks[1]).unwrap();
        let levels = HashMap::from([(speaker, 0.5)]);
        assert!(s.set_levels(Some(levels.clone())));
        assert!(!s.set_levels(Some(levels)), "the same levels move nothing");
        let on = |level| {
            Some(PeakMeter {
                level,
                hold: None,
                enabled: true,
            })
        };
        assert_eq!(
            meters(&s, SINK.list),
            [on(0.0), on(0.5), None],
            "the off card's row has none"
        );
        let flat = Some(PeakMeter {
            level: 0.0,
            hold: None,
            enabled: false,
        });
        assert_eq!(
            meters(&s, SOURCE.list),
            [flat, None],
            "the muted microphone"
        );
        select(&mut s, SINK.list, 1);
        press_button(&mut s, SINK.toggle);
        assert_eq!(
            meters(&s, SINK.list)[1],
            flat,
            "a device to be disabled lies flat"
        );
        assert!(s.set_levels(None));
        assert_eq!(meters(&s, SINK.list), [], "no recorder, no meters");
    }

    #[test]
    fn an_empty_list_greys_its_row() {
        let s = sheet(&Snapshot::default());

        let l = list(&s, SINK.list);
        assert_eq!(rows(&l), vec!["No Playback Devices"]);
        assert_eq!(l.greyed, vec![true]);
        assert_eq!(l.selected, None);
        assert_eq!(rows(&list(&s, SOURCE.list)), vec!["No Recording Devices"]);
        assert!(!button_state(&s, SINK.set_default).1);
        assert!(!button_state(&s, SINK.toggle).1);
        assert!(
            !button_state(&s, SINK.mixer).1,
            "no playback device to set a volume on"
        );
        assert!(
            !button_state(&s, SOURCE.mixer).1,
            "no recording device to set a volume on"
        );
        assert!(!track(&s, SINK.track).enabled);
        assert_eq!(check(&s, SINK.mute), (false, false));
        assert!(!s.dirty(), "nothing to apply with no devices");
    }

    #[test]
    fn each_rows_volume_button_greys_with_its_own_list_and_comes_back_with_it() {
        let playback_only = Snapshot {
            sources: Vec::new(),
            default_source: None,
            ..fixture()
        };
        let mut s = sheet(&playback_only);
        assert!(button_state(&s, SINK.mixer).1);
        assert!(!button_state(&s, SOURCE.mixer).1);

        s.refresh(&Snapshot::default());
        assert!(!button_state(&s, SINK.mixer).1);
        s.refresh(&fixture());
        assert!(
            button_state(&s, SINK.mixer).1,
            "devices back, Volume... back"
        );
        assert!(button_state(&s, SOURCE.mixer).1);
    }

    #[test]
    fn the_page_geometry() {
        let s = sheet(&fixture());
        let page = s.sheet.open();
        let rect = |id: &str| page.item(id).expect("item exists").rect;

        assert_eq!(rect(SINK.group), Rect::new(21, 47, 320, 242));
        assert_eq!(rect(SOURCE.group), Rect::new(21, 301, 320, 242));
        assert_eq!(rect(SINK.list), Rect::new(31, 65, 300, 148));
        assert_eq!(rect(SINK.set_default), Rect::new(70, 219, 74, 23));
        assert_eq!(rect(SINK.toggle), Rect::new(148, 219, 74, 23));
        assert_eq!(rect(SINK.volume_label), Rect::new(71, 255, 44, 13));
        assert_eq!(rect(SINK.track), Rect::new(120, 251, 130, trackbar::HEIGHT));
        assert_eq!(rect(SINK.percent), Rect::new(256, 255, 30, 13));
        assert_eq!(rect(SINK.mute), Rect::new(290, 259, 13, 13));
        assert_eq!(rect(SOURCE.list), Rect::new(31, 319, 300, 148));
        assert_eq!(s.sheet.tabs.labels, vec!["Audio", "Applications"]);
    }

    #[test]
    fn the_connect_combo_sits_under_the_groups() {
        let s = sheet(&fixture());
        assert_eq!(rect_of(&s, CONNECT_LABEL), Rect::new(21, 551, 220, 13));
        assert_eq!(rect_of(&s, CONNECT), Rect::new(21, 567, 220, 21));
        let rows: Vec<String> = connect_rows().into();
        assert_eq!(combo(&s, CONNECT), (rows, 0, true));
    }

    #[test]
    fn the_connect_pick_saves_on_apply_and_cancel_drops_it() {
        let mut s = sheet(&fixture());
        select(&mut s, CONNECT, 2);
        assert!(s.dirty());
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::OnConnect(OnConnect::Keep)])
        );
        s.saved_connect(OnConnect::Keep);
        assert!(!s.dirty());
        assert_eq!(combo(&s, CONNECT).1, 2);

        select(&mut s, CONNECT, 1);
        assert_eq!(s.event(propsheet::Event::Cancel), Outcome::Close);
        assert_eq!(combo(&s, CONNECT).1, 2, "back on the saved choice");
        assert!(!s.dirty());
    }

    #[test]
    fn an_outside_save_moves_the_combo_unless_a_pick_is_pending() {
        let mut s = sheet(&fixture());
        s.saved_connect(OnConnect::PlaybackAndRecording);
        assert_eq!(combo(&s, CONNECT).1, 1);
        assert!(!s.dirty());
        select(&mut s, CONNECT, 2);
        s.saved_connect(OnConnect::Playback);
        assert_eq!(combo(&s, CONNECT).1, 2, "the pick stays");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::OnConnect(OnConnect::Keep)])
        );
    }

    /// The Audio page under each interface at scale 1 and 2: the device rows with their
    /// meters (the speaker playing, the muted microphone flat), the connect combo under the two
    /// groups.
    #[test]
    fn the_audio_page_pins() {
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::theme_for;
        reprisekit::pins::fonts();
        let snap = fixture();
        let speaker = Target::monitor(&snap, &snap.sinks[1]).unwrap();
        let mut got = Vec::new();
        for (name, theme) in [
            ("classic", theme_for(Interface::Classic)),
            ("blue", theme_for(Interface::Blue)),
            ("glass", theme_for(Interface::Glass)),
        ] {
            let text = TextRenderer::load(&theme.fonts);
            let mut s = sheet(&snap);
            s.set_levels(Some(HashMap::from([(speaker, 0.6)])));
            for scale in [1, 2] {
                let mut c = Canvas::with_scale(CLIENT.0 as u32, CLIENT.1 as u32, scale);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                propsheet::draw(&mut c, &text, &theme.paint(), &s.sheet, true, 11);
                let hash = reprisekit::pins::fnv(&c);
                got.push((format!("{name} {scale}"), hash));
            }
        }
        reprisekit::pins::check_file(
            &reprisekit::crate_dir!().join("tests/pins/audio_page.txt"),
            &got,
        );
    }

    /// The Audio page at 200% in a window 400 tall, under each interface: widened by the
    /// page's scrollbar it scrolls down only, the groups beside the bar.
    #[test]
    fn at_200_percent_the_audio_page_cut_short_scrolls_down_only() {
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::theme_for;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for (name, i) in [
            ("classic", Interface::Classic),
            ("blue", Interface::Blue),
            ("glass", Interface::Glass),
        ] {
            let theme = theme_for(i).with_form_text(200);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let text = TextRenderer::load(&theme.fonts);
            let mut s = sheet(&fixture());
            s.sheet.drawn_with(&theme.paint());
            assert!(s.sheet.fit_bar_room(400), "{name}");
            let shown = (s.sheet.size.0, 400);
            s.sheet.fit(shown);
            let l = s.sheet.layout(&text, px);
            let bar = l.bar.expect("the page scrolls down");
            assert_eq!(l.hbar, None, "{name}: and not sideways");
            for id in [SINK.group, SOURCE.group] {
                let r = s.sheet.open().rect(id).unwrap();
                assert!(r.right() <= bar.x, "{name}: {id} {r:?} beside {bar:?}");
            }
            let (w, h) = u.size(shown);
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(&mut c, &text, &theme.paint(), &s.sheet, true, px);
            let hash = reprisekit::pins::fnv(&c);
            got.push((name.to_string(), hash));
        }
        reprisekit::pins::check_file(
            &reprisekit::crate_dir!().join("tests/pins/audio_page_cut_short.txt"),
            &got,
        );
    }

    fn app(key: &str, label: &str, streams: &[u32], volume: f64, mute: bool) -> App {
        App {
            key: key.into(),
            program: key.into(),
            label: label.into(),
            media: None,
            icon_hints: vec![key.into()],
            pids: Vec::new(),
            binary: Some(key.into()),
            streams: streams
                .iter()
                .map(|&id| crate::pipewire::Stream {
                    id,
                    serial: None,
                    channels: Default::default(),
                    target: None,
                    target_serial: None,
                    named_target: false,
                    media: None,
                    volume,
                    mute,
                    running: false,
                })
                .collect(),
            volume,
            mute,
        }
    }

    fn playing() -> Snapshot {
        let mut snap = fixture();
        snap.apps = vec![
            app("firefox", "Firefox", &[90, 91], 0.8, false),
            app("mpv", "mpv", &[92], 0.5, true),
        ];
        snap
    }

    fn combo(s: &Sheet, id: &str) -> (Vec<String>, usize, bool) {
        match &s.sheet.open().item(id).expect("combo exists").control {
            Control::Combo(c) => (
                c.items.iter().map(|i| i.text.clone()).collect(),
                c.selected,
                c.enabled,
            ),
            other => panic!("{id} is {other:?}"),
        }
    }

    #[test]
    fn a_program_output_moves_every_stream_on_apply_and_default_moves_it_back() {
        let mut s = sheet(&playing());
        select_app(&mut s, 0);
        let rows: Vec<String> = ["Default", "Dummy Output", "Speaker"]
            .map(String::from)
            .into();
        assert_eq!(combo(&s, APP_OUTPUT), (rows.clone(), 0, true));
        select(&mut s, APP_OUTPUT, 2);
        assert!(s.dirty());
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![
                Change::Target(90, Some(52)),
                Change::Target(91, Some(52))
            ])
        );
        assert!(!s.dirty());
        assert_eq!(combo(&s, APP_OUTPUT), (rows, 2, true), "the pick stands");
        select(&mut s, APP_OUTPUT, 0);
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Target(90, None), Change::Target(91, None)])
        );
    }

    #[test]
    fn streams_playing_apart_are_gathered_on_the_picked_output() {
        let mut snap = playing();
        snap.apps[0].streams[0].target = Some("speaker".into());
        let mut s = sheet(&snap);
        select_app(&mut s, 0);
        let (rows, picked, _) = combo(&s, APP_OUTPUT);
        assert_eq!(rows.last().map(String::as_str), Some(app_apart().as_str()));
        assert_eq!(picked, rows.len() - 1);
        select(&mut s, APP_OUTPUT, 2);
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Target(91, Some(52))]),
            "the stream not on Speaker yet"
        );
        assert_eq!(combo(&s, APP_OUTPUT).0.len(), 3, "together now");

        s.unapplied(&snap);
        assert!(s.dirty(), "a failed write leaves the pick pending");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Target(91, Some(52))])
        );
    }

    #[test]
    fn the_output_combo_shows_the_selected_programs_output_and_greys_without_one() {
        let mut snap = playing();
        snap.apps[1].streams[0].target = Some("speaker".into());
        let mut s = sheet(&snap);
        select_app(&mut s, 1);
        assert_eq!(combo(&s, APP_OUTPUT).1, 2);
        select_app(&mut s, 0);
        assert_eq!(combo(&s, APP_OUTPUT).1, 0, "Firefox follows the default");

        let mut s = sheet(&fixture());
        s.open(APPS);
        assert!(!combo(&s, APP_OUTPUT).2);
    }

    fn select_app(s: &mut Sheet, row: usize) {
        s.sheet.tabs.open = APPS;
        select(s, APP_LIST, row);
    }

    #[test]
    fn the_programs_are_listed_with_their_volume() {
        let mut s = sheet(&playing());
        s.open(APPS);
        let l = list(&s, APP_LIST);
        assert_eq!(l.items, vec!["Firefox", "mpv"]);
        assert_eq!(l.detail, vec!["80%", "Muted"]);
        assert_eq!(l.selected, Some(0));
        assert_eq!(track(&s, APP_TRACK).pos, 16);
        assert_eq!(check(&s, APP_MUTE), (false, true));
        assert!(!s.dirty());
    }

    /// `program` playing `media` as its own row.
    fn playing_as(program: &str, label: &str, media: &str, streams: &[u32]) -> App {
        App {
            key: format!("{program}\u{1f}{}", media.to_lowercase()),
            media: Some(media.into()),
            ..app(program, label, streams, 0.5, false)
        }
    }

    #[test]
    fn a_program_playing_two_things_is_listed_by_each_name() {
        let mut snap = playing();
        snap.apps = vec![
            playing_as("firefox", "Firefox", "Evening Mix", &[90]),
            playing_as("firefox", "Firefox", "Morning News", &[91]),
        ];
        let mut s = sheet(&snap);
        s.open(APPS);
        assert_eq!(
            list(&s, APP_LIST).items,
            ["Firefox: Evening Mix", "Firefox: Morning News"]
        );
    }

    #[test]
    fn a_name_cut_in_the_list_shows_whole_in_a_tip() {
        let long = "Evening Mix by The Band, live at the hall on the longest night of summer";
        let mut snap = playing();
        snap.apps
            .push(playing_as("firefox", "Firefox", long, &[93]));
        let mut s = sheet(&snap);
        s.open(APPS);
        let theme = reprisekit::theme::Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let tip = |s: &Sheet| {
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            propsheet::draw(&mut c, &text, &theme.paint(), &s.sheet, true, 11);
            c.take_tip().map(|t| t.text)
        };
        tip(&s);
        let page = s.sheet.open();
        let r = page.item(APP_LIST).expect("the list").rect;
        let (ox, oy) = page.origin;
        let row = |i: i32| (ox + r.x + 30, oy + r.y + 2 + i * 17 + 8);
        let (x, y) = row(0);
        s.sheet.open_mut().motion(x, y, None);
        s.sheet.open_mut().tip_tick();
        assert_eq!(tip(&s), None, "Firefox fits its row");
        let (x, y) = row(2);
        s.sheet.open_mut().motion(x, y, None);
        s.sheet.open_mut().tip_tick();
        assert_eq!(tip(&s), Some(format!("Firefox: {long}")));
    }

    #[test]
    fn the_next_track_keeps_its_programs_row_selected() {
        let mut snap = playing();
        snap.apps.push(playing_as("vlc", "VLC", "Track 1", &[93]));
        let mut s = sheet(&snap);
        select_app(&mut s, 2);
        snap.apps[2] = playing_as("vlc", "VLC", "Track 2", &[93]);
        s.refresh(&snap);
        let l = list(&s, APP_LIST);
        assert_eq!(l.items[2], "VLC: Track 2");
        assert_eq!(l.selected, Some(2), "not back on the first row");
    }

    #[test]
    fn a_program_volume_writes_every_stream_on_apply() {
        let mut s = sheet(&playing());
        select_app(&mut s, 0);
        s.sheet.open_mut().focus_id(APP_TRACK);
        let ev = s.sheet.key(form::Key::Left, None);
        s.event(ev);
        assert_eq!(label_text(&s, APP_PERCENT), "75%");
        assert_eq!(list(&s, APP_LIST).detail[0], "75%");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(vec![Change::Volume(90, 0.75), Change::Volume(91, 0.75)])
        );
        assert!(!s.dirty());
    }

    #[test]
    fn the_controls_follow_the_selected_program() {
        let mut s = sheet(&playing());
        select_app(&mut s, 1);
        assert_eq!(track(&s, APP_TRACK).pos, 10);
        assert_eq!(check(&s, APP_MUTE), (true, true));
        s.sheet.open_mut().focus_id(APP_MUTE);
        let ev = s.sheet.key(form::Key::Space, None);
        s.event(ev);
        assert_eq!(list(&s, APP_LIST).detail[1], "50%", "unmuted");
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::ApplyAndClose(vec![Change::Mute(92, false)])
        );
    }

    #[test]
    fn a_program_that_stops_playing_takes_its_changes_with_it() {
        let mut s = sheet(&playing());
        select_app(&mut s, 1);
        s.sheet.open_mut().focus_id(APP_MUTE);
        let ev = s.sheet.key(form::Key::Space, None);
        s.event(ev);
        assert!(s.dirty());
        let mut next = playing();
        next.apps.remove(1);
        s.refresh(&next);
        assert!(!s.dirty(), "nothing is left to write to");
        assert_eq!(list(&s, APP_LIST).items, vec!["Firefox"]);
    }

    #[test]
    fn the_selection_stays_on_its_program() {
        let mut s = sheet(&playing());
        select_app(&mut s, 1);
        let mut next = playing();
        next.apps
            .insert(0, app("audacious", "Audacious", &[95], 1.0, false));
        s.refresh(&next);
        assert_eq!(list(&s, APP_LIST).selected, Some(2), "still mpv");
    }

    #[test]
    fn a_failed_apply_leaves_a_program_change_pending() {
        let mut s = sheet(&playing());
        select_app(&mut s, 0);
        s.sheet.open_mut().focus_id(APP_MUTE);
        let ev = s.sheet.key(form::Key::Space, None);
        s.event(ev);
        let want = Outcome::Apply(vec![Change::Mute(90, true), Change::Mute(91, true)]);
        assert_eq!(s.event(propsheet::Event::Apply), want);
        s.unapplied(&playing());
        assert!(s.dirty());
        assert_eq!(s.event(propsheet::Event::Apply), want);
    }

    #[test]
    fn with_nothing_playing_the_page_greys() {
        let mut s = sheet(&fixture());
        s.open(APPS);
        let l = list(&s, APP_LIST);
        assert_eq!(l.items, vec![app_empty()]);
        assert_eq!(l.greyed, vec![true]);
        assert!(!track(&s, APP_TRACK).enabled);
        assert_eq!(check(&s, APP_MUTE), (false, false));
        assert_eq!(label_text(&s, APP_PERCENT), "");
    }

    #[test]
    fn the_program_icons_land_in_the_list_and_the_picture() {
        let mut s = sheet(&playing());
        let icon = |px| Some(Canvas::new(px, px));
        let mut icons = BTreeMap::new();
        icons.insert(
            "mpv".to_string(),
            AppIcon {
                small: icon(16),
                large: icon(32),
            },
        );
        s.set_app_icons(icons);
        select_app(&mut s, 1);
        let page = &s.sheet.pages[APPS];
        match &page.item(APP_LIST).unwrap().control {
            Control::ListBox { icons, .. } => {
                assert!(icons[0].is_none() && icons[1].is_some())
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            &page.item(APP_ICON).unwrap().control,
            Control::Picture { canvas: Some(c), .. } if c.width == 32
        ));
    }

    #[test]
    fn the_applications_page_geometry() {
        let s = sheet(&playing());
        let page = &s.sheet.pages[APPS];
        let rect = |id: &str| page.item(id).expect("item exists").rect;
        assert_eq!(rect(APP_GROUP), Rect::new(21, 47, 320, 496));
        assert_eq!(rect(APP_ICON), Rect::new(32, 69, 32, 32));
        assert_eq!(rect(APP_LIST), Rect::new(70, 65, 261, 378));
        assert_eq!(rect(APP_OUTPUT_LABEL), Rect::new(71, 472, 44, 13));
        assert_eq!(rect(APP_OUTPUT), Rect::new(120, 468, 211, 21));
        assert_eq!(rect(APP_TRACK), Rect::new(120, 505, 130, trackbar::HEIGHT));
        assert_eq!(rect(APP_MUTE), Rect::new(290, 513, 13, 13));
        assert_eq!(
            rect(APP_TRACK).y - rect_of(&s, SOURCE.track).y,
            0,
            "the volume rows line up across the tabs"
        );
    }

    #[test]
    fn at_200_percent_the_program_picture_is_as_large_as_the_icon_loaded_for_it() {
        use reprisekit::controls::volumepopup;
        let theme = Theme::default().with_form_text(200);
        let s = sheet(&playing());
        s.sheet.drawn_with(&theme.paint());
        let r = s.sheet.pages[APPS].rect(APP_ICON).expect("item exists");
        let side = volumepopup::icon_px(theme.text);
        assert_eq!((r.width, r.height), (side, side));
    }

    fn rect_of(s: &Sheet, id: &str) -> Rect {
        s.sheet.pages[AUDIO].item(id).expect("item exists").rect
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_the_applications_tab() {
        use reprisekit::icontheme::{IconCache, IconTheme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;
        let mut snap = playing();
        snap.apps
            .push(app("mystery-player", "Mystery Player", &[93], 0.3, false));
        let mut s = sheet(&snap);
        let cache = IconCache::new(IconTheme::load(
            reprisebus::testsession::ICONS,
            &IconTheme::default_roots(),
        ));
        let icons = crate::appicons::Resolver::default().icons(&snap.apps, &cache, (16, 32));
        s.set_app_icons(icons);
        s.open(APPS);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        propsheet::draw(&mut c, &text, &theme.paint(), &s.sheet, true, px);
        reprisekit::raster::write_preview(&c, "reprise-sound-apps.png");
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_the_sheet() {
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;
        let snap = fixture();
        let mut s = sheet(&snap);
        let speaker = Target::monitor(&snap, &snap.sinks[1]).unwrap();
        s.set_levels(Some(HashMap::from([(speaker, 0.6)])));
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        propsheet::draw(&mut c, &text, &theme.paint(), &s.sheet, true, px);
        reprisekit::raster::write_preview(&c, "reprise-sound.png");
    }
}
