//! Power Options Properties: the pure model. The host feeds it [`Settings`], [`Power`] and
//! [`Profiles`] snapshots and applies the [`Settings`] and profile it hands back.

use reprisekit::art::icons;
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::combo;
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::pagelist;
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::interface::Interface;
use reprisekit::interfaces;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::DialogFont;
use reprisekit::tr;
use reprisekit::trackbar::{self, TrackBar};
use reprisekit::trayart::TrayArt;

use crate::profiles::{self, Profiles};
use crate::settings::Settings;
use crate::tray::{clock, held};
use crate::upower::{Power, State};
use reprisebus::charge::ChargeLimit;

/// A 404x448 window less the frame.
pub const CLIENT: (i32, i32) = (398, 424);

pub fn tabs() -> [String; 4] {
    [
        tr!("tab-schemes"),
        tr!("tab-alarms"),
        tr!("tab-meter"),
        tr!("tab-advanced"),
    ]
}

pub const TAB_SCHEMES: usize = 0;
pub const TAB_ALARMS: usize = 1;
pub const TAB_METER: usize = 2;
pub const TAB_ADVANCED: usize = 3;

pub const MINUTES: [u32; 16] = [
    1, 2, 3, 5, 10, 15, 20, 25, 30, 45, 60, 120, 180, 240, 300, 0,
];

const ALARM_STEP: i64 = 5;
const ALARM_STEPS: usize = 21;

/// Percent: where a slider starts whose alarm the file has off.
const LOW_LEVEL: i64 = 10;
const CRITICAL_LEVEL: i64 = 3;

const X: i32 = 20;
const W: i32 = 358;
const GX: i32 = X + 12;
const GW: i32 = W - 24;
const ICON_PX: i32 = 32;

/// The profiles a settings page lists as plans: (profile, radio id, note id).
const PLANS: [(&str, &str, &str); 3] = [
    (profiles::SAVER, "plan_saver", "plan_saver_note"),
    ("balanced", "plan_balanced", "plan_balanced_note"),
    ("performance", "plan_performance", "plan_performance_note"),
];
const PLAN_NOTE_X: i32 = 18;

/// The Power Schemes columns: where "Plugged in" and "On batteries" start.
const COL_AC: i32 = 146;
const COL_BAT: i32 = 262;
const COL_W: i32 = 108;

pub fn minutes_label(minutes: u32) -> String {
    match minutes {
        0 => tr!("minutes-never"),
        1 => tr!("minutes-one"),
        m if m < 60 => tr!("minutes", count = m.to_string()),
        60 => tr!("hours-one"),
        m => tr!("hours", count = (m / 60).to_string()),
    }
}

pub fn minutes_index(seconds: i64) -> usize {
    if seconds <= 0 {
        return MINUTES.len() - 1;
    }
    let m = seconds as f64 / 60.0;
    MINUTES[..MINUTES.len() - 1]
        .iter()
        .enumerate()
        .min_by(|a, b| {
            (f64::from(*a.1) - m)
                .abs()
                .total_cmp(&(f64::from(*b.1) - m).abs())
        })
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// The compositor's whole set, for the lid and both buttons.
pub const ACTIONS: [&str; 7] = [
    "nothing",
    "ask",
    "screen_off",
    "lock",
    "standby",
    "hibernate",
    "turnoff",
];

pub const CRITICAL_ACTIONS: [&str; 4] = ["nothing", "standby", "hibernate", "turnoff"];

/// What logind says it cannot do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sleeps {
    pub no_standby: bool,
    pub no_hibernation: bool,
}

/// [`ACTIONS`], less Hibernate when it is `left_out` and the file does not name it.
fn actions(left_out: bool, pending: &str, applied: &str) -> Vec<&'static str> {
    const HIBERNATE: &str = "hibernate";
    let named = [pending, applied].contains(&HIBERNATE);
    let shown = |a: &&str| *a != HIBERNATE || named || !left_out;
    ACTIONS.into_iter().filter(shown).collect()
}

/// A name this build does not know shows as itself.
fn action_label(name: &str) -> String {
    match name {
        "nothing" => tr!("action-nothing"),
        "ask" => tr!("action-ask"),
        "screen_off" => tr!("action-screen-off"),
        "lock" => tr!("action-lock"),
        "standby" => tr!("action-standby"),
        "hibernate" => tr!("action-hibernate"),
        "turnoff" => tr!("action-turnoff"),
        other => other.to_string(),
    }
}

/// An apply carries the settings to write and the power profile to switch to, if picked.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    Redraw,
    Apply(Settings, Option<String>),
    Close,
    ApplyAndClose(Settings, Option<String>),
    /// The host turns the limit on or off at once.
    Charge {
        device: String,
        on: bool,
    },
    /// The host takes or gives back its idle inhibitor at once.
    KeepAwake(bool),
    /// A crumb's target or the address typed into the nav row.
    Go(String),
    Menu(propsheet::RowMenu, Rect),
}

pub struct Sheet {
    pub sheet: PropSheet,
    /// What the file holds: what `pending` is compared against.
    pub applied: Settings,
    pub pending: Settings,
    /// What the sliders remember while their check is off (`battery_low == 0` in the file).
    low_level: i64,
    critical_level: i64,
    power: Power,
    profiles: Profiles,
    profile: Option<String>,
    /// A charge limit toggle is under way: its check stays grey until [`Sheet::charge_done`].
    charging: bool,
    icon: Option<Canvas>,
    /// Laid out as a settings page with a side pane ([`Sheet::restyle`]).
    pane: bool,
    parts: Parts,
    /// Alarms was asked for on a machine without a battery; it opens once a battery comes,
    /// unless the user turned to another tab first ([`Sheet::follow_tab`]).
    alarms_asked: bool,
    interface: Interface,
    sleeps: Sleeps,
    /// Hibernate is no choice for the lid and the buttons.
    no_hibernate_row: bool,
}

/// The machine's battery and lid switch. Without a battery the sheet leaves out the Alarms tab,
/// the batteries column and the intro lines naming it; without a lid, the lid's action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Parts {
    battery: bool,
    lid: bool,
}

impl Parts {
    /// While UPower does not answer this is `last`, so an outage leaves the pages as they were;
    /// with no `last`, the lid's action shows.
    fn of(power: &Power, last: Option<Parts>) -> Parts {
        match (power.available, last) {
            (false, Some(last)) => last,
            _ => Parts {
                battery: power.battery.is_some(),
                lid: power.lid || !power.available,
            },
        }
    }
}

impl Sheet {
    /// `icon` is the theme's power icon at 32 px; a missing one becomes the mains plug.
    pub fn new(
        settings: &Settings,
        power: &Power,
        profiles: &Profiles,
        icon: Option<Canvas>,
    ) -> Sheet {
        let parts = Parts::of(power, None);
        let mut s = Sheet {
            sheet: sheet_for(false, icon.clone(), power.limit.as_ref(), parts),
            applied: settings.clone(),
            pending: settings.clone(),
            low_level: remembered(settings.battery_low, LOW_LEVEL),
            critical_level: remembered(settings.battery_critical, CRITICAL_LEVEL),
            power: power.clone(),
            profiles: profiles.clone(),
            profile: None,
            charging: false,
            icon,
            pane: false,
            parts,
            alarms_asked: false,
            interface: Interface::Classic,
            sleeps: Sleeps::default(),
            no_hibernate_row: false,
        };
        s.write();
        s
    }

    /// At 100%; wider for the side pane and the page's scrollbar.
    pub fn size(&self) -> (i32, i32) {
        match self.pane {
            true => self.sheet.size,
            false => (CLIENT.0 + self.sheet.bar_room(), CLIENT.1),
        }
    }

    /// Draws the Power Meter's battery as interface `i` draws it in the notification area.
    pub fn follow_interface(&mut self, i: Interface) {
        if self.interface != i {
            self.interface = i;
            self.write_meter();
        }
    }

    /// `pane` lists the pages in a side pane instead of tabs. Keeps the open page, what is pending,
    /// the nav row and the history.
    pub fn restyle(&mut self, pane: bool) {
        if self.pane == pane {
            return;
        }
        self.pane = pane;
        self.rebuild();
    }

    /// Keeps the tab to reopen ([`Sheet::wanted`]), what is pending, the nav row and the history. A
    /// battery or lid that came or went drops the history, whose page numbers moved.
    fn rebuild(&mut self) {
        let open = self.wanted();
        let awake = self.sheet.pages[TAB_SCHEMES].checked(KEEP_AWAKE);
        let (row, history) = (self.sheet.row.clone(), self.sheet.history.clone());
        let parts = Parts::of(&self.power, Some(self.parts));
        let moved = parts != self.parts;
        self.parts = parts;
        self.sheet = sheet_for(
            self.pane,
            self.icon.clone(),
            self.power.limit.as_ref(),
            parts,
        );
        self.open_tab(open);
        (self.sheet.row, self.sheet.history) = (row, history);
        if moved {
            self.sheet.forget_history();
        }
        self.set_awake(awake.unwrap_or(false));
        self.set_charging(self.charging);
        self.write();
        self.filter_pages();
    }

    /// The file changed under us: take it as the new baseline, keeping what the user has not applied.
    pub fn refresh_settings(&mut self, settings: &Settings) {
        let dirty = self.pending != self.applied;
        self.applied = settings.clone();
        if !dirty {
            self.pending = settings.clone();
            self.low_level = remembered(settings.battery_low, self.low_level);
            self.critical_level = remembered(settings.battery_critical, self.critical_level);
        }
        self.write();
    }

    /// The combo follows unless the user picked another and has not applied it.
    pub fn refresh_profiles(&mut self, profiles: &Profiles) {
        self.profiles = profiles.clone();
        if self.profile.as_deref() == Some(profiles.active.as_str())
            || self.profiles.available.is_empty()
        {
            self.profile = None;
        }
        self.write_profiles();
        self.write_saver();
        self.sheet.set_apply_enabled(self.dirty());
    }

    pub fn refresh_power(&mut self, power: &Power) {
        let moved = self.power.limit != power.limit;
        self.power = power.clone();
        if Parts::of(power, Some(self.parts)) != self.parts {
            self.rebuild();
        } else if moved {
            self.rebuild_meter();
        } else {
            self.write_meter();
        }
    }

    /// `own_command` hibernates some other way than logind's, so the lid and the buttons can.
    pub fn set_sleeps(&mut self, sleeps: Sleeps, own_command: bool) {
        self.sleeps = sleeps;
        self.no_hibernate_row = sleeps.no_hibernation && !own_command;
        self.write();
    }

    pub fn set_awake(&mut self, on: bool) {
        self.sheet.pages[TAB_SCHEMES].set_check(KEEP_AWAKE, on);
    }

    pub fn set_charging(&mut self, on: bool) {
        self.charging = on;
        let meter = self.at(TAB_METER);
        self.sheet.pages[meter].set_enabled(CHARGE_LIMIT, !on);
    }

    /// The page index of `tab` (a `TAB_*` other than Alarms): one less past Alarms without a
    /// battery.
    fn at(&self, tab: usize) -> usize {
        debug_assert!(tab != TAB_ALARMS || self.parts.battery);
        match self.parts.battery || tab < TAB_ALARMS {
            true => tab,
            false => tab - 1,
        }
    }

    fn alarms(&mut self) -> Option<&mut Form> {
        match self.parts.battery {
            true => self.sheet.pages.get_mut(TAB_ALARMS),
            false => None,
        }
    }

    /// The open tab, a `TAB_*`.
    pub fn open(&self) -> usize {
        let i = self.sheet.tabs.open;
        match self.parts.battery || i < TAB_ALARMS {
            true => i,
            false => i + 1,
        }
    }

    /// The host's toggle finished; `limit` is UPower's afterwards.
    pub fn charge_done(&mut self, limit: Option<ChargeLimit>) {
        self.charging = false;
        self.power.limit = limit;
        self.rebuild_meter();
    }

    fn rebuild_meter(&mut self) {
        let meter = self.at(TAB_METER);
        let old = &self.sheet.pages[meter];
        let focus = old.focus().map(|f| old.items[f].id);
        self.sheet
            .set_page(meter, meter_page(self.power.limit.as_ref()));
        if let Some(id) =
            focus.filter(|_| !self.sheet.tabs.focused || self.sheet.tabs.open != meter)
        {
            self.sheet.pages[meter].focus_id(id);
        }
        if self.charging {
            self.sheet.pages[meter].set_enabled(CHARGE_LIMIT, false);
        }
        self.write_meter();
    }

    /// The tab to reopen in a sheet built afresh, a `TAB_*`: Alarms when it was asked for and
    /// had no page, else the open tab.
    pub fn wanted(&self) -> usize {
        match self.alarms_asked {
            true => TAB_ALARMS,
            false => self.open(),
        }
    }

    /// Note the tab the user turned to: one other than the Power Schemes that stood in for a
    /// missing Alarms forgets that Alarms was asked for.
    pub fn follow_tab(&mut self) {
        if self.open() != TAB_SCHEMES {
            self.alarms_asked = false;
        }
    }

    /// `tab` is a `TAB_*`; Alarms on a machine without a battery opens Power Schemes.
    pub fn open_tab(&mut self, tab: usize) {
        let tab = tab.min(TAB_ADVANCED);
        self.alarms_asked = tab == TAB_ALARMS && !self.parts.battery;
        let i = match self.alarms_asked {
            true => TAB_SCHEMES,
            false => self.at(tab),
        };
        self.sheet.set_open(i);
    }

    /// Starts over like a fresh window: focus, history, search and address.
    pub fn show_again(&mut self, tab: usize) {
        self.sheet.blur();
        self.rebuild();
        self.open_tab(tab);
        self.sheet.forget_history();
        self.sheet.set_search("");
        self.filter_pages();
    }

    fn filter_pages(&mut self) {
        let query = self.sheet.row.search.text().trim().to_lowercase();
        let shown: Vec<bool> = (self.sheet.tabs.labels.iter())
            .map(|l| l.to_lowercase().contains(&query))
            .collect();
        let Some(list) = self.sheet.list_mut() else {
            return;
        };
        let filter = pagelist::Filter {
            pages: shown,
            links: vec![true; list.links.len()],
        };
        list.set_filter((!query.is_empty()).then_some(&filter));
    }

    pub fn dirty(&self) -> bool {
        self.pending != self.applied || self.profile.is_some()
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        match ev {
            propsheet::Event::None | propsheet::Event::Link(_) => Outcome::None,
            propsheet::Event::Search => {
                self.filter_pages();
                Outcome::Redraw
            }
            propsheet::Event::Redraw => Outcome::Redraw,
            propsheet::Event::Row => match self.sheet.take_row() {
                Some(propsheet::RowAsk::Go(t)) => Outcome::Go(t),
                Some(propsheet::RowAsk::Menu(m, under)) => Outcome::Menu(m, under),
                Some(propsheet::RowAsk::Turned) | None => Outcome::Redraw,
            },
            propsheet::Event::Page(_, form::Event::Changed(CHARGE_LIMIT)) => self.charge_toggled(),
            propsheet::Event::Page(_, form::Event::Changed(KEEP_AWAKE)) => {
                let on = self.sheet.pages[TAB_SCHEMES].checked(KEEP_AWAKE);
                on.map_or(Outcome::Redraw, Outcome::KeepAwake)
            }
            propsheet::Event::Page(_, form::Event::Changed(id)) => {
                self.read(id);
                Outcome::Redraw
            }
            propsheet::Event::Page(..) => Outcome::Redraw,
            propsheet::Event::Apply => {
                if !self.dirty() {
                    return Outcome::Redraw;
                }
                let profile = self.accept();
                Outcome::Apply(self.applied.clone(), profile)
            }
            propsheet::Event::Ok => {
                if !self.dirty() {
                    return Outcome::Close;
                }
                let profile = self.accept();
                Outcome::ApplyAndClose(self.applied.clone(), profile)
            }
            propsheet::Event::Cancel => {
                self.pending = self.applied.clone();
                self.low_level = remembered(self.applied.battery_low, LOW_LEVEL);
                self.critical_level = remembered(self.applied.battery_critical, CRITICAL_LEVEL);
                self.profile = None;
                self.write();
                Outcome::Close
            }
        }
    }

    fn charge_toggled(&mut self) -> Outcome {
        let meter = self.at(TAB_METER);
        let page = &mut self.sheet.pages[meter];
        let (Some(limit), Some(on)) = (&self.power.limit, page.checked(CHARGE_LIMIT)) else {
            return Outcome::Redraw;
        };
        page.set_enabled(CHARGE_LIMIT, false);
        self.charging = true;
        Outcome::Charge {
            device: limit.device.clone(),
            on,
        }
    }

    /// The picked profile, if any, is taken as on and handed back for the host to switch to.
    fn accept(&mut self) -> Option<String> {
        self.applied = self.pending.clone();
        let profile = self.profile.take();
        if let Some(p) = &profile {
            self.profiles.active = p.clone();
        }
        self.write();
        profile
    }

    /// The host could not write what `accept` took: `applied` is the baseline again and the user's
    /// values stay pending.
    pub fn unapplied(&mut self, applied: &Settings) {
        self.applied = applied.clone();
        self.write();
    }

    fn read(&mut self, id: &'static str) {
        let page = self.sheet.open();
        let combo = |id| page.combo_selected(id);
        let pos = |id| page.track_pos(id);
        let checked = |id| page.checked(id);
        let seconds = |id| combo(id).map(|i| i64::from(MINUTES[i.min(MINUTES.len() - 1)]) * 60);
        let action = |id, list: &[&str]| action_name(page, id, list);
        let left_out = self.no_hibernate_row;
        if id == "profile" {
            if let Some(i) = combo(id)
                && let Some(name) = self.profiles.available.get(i)
            {
                self.profile = (*name != self.profiles.active).then(|| name.clone());
            }
            self.sheet.set_apply_enabled(self.dirty());
            return;
        }
        if let Some((name, ..)) = PLANS.iter().find(|p| p.1 == id) {
            if checked(id) == Some(true) {
                self.profile = (*name != self.profiles.active).then(|| name.to_string());
            }
            self.sheet.set_apply_enabled(self.dirty());
            return;
        }
        let p = &mut self.pending;
        match id {
            "ac_monitor" => {
                if let Some(v) = seconds(id) {
                    p.screen_off_after = v;
                }
            }
            "ac_standby" => {
                if let Some(v) = seconds(id) {
                    p.suspend_after = v;
                }
            }
            "bat_monitor" => {
                if let Some(v) = seconds(id) {
                    p.battery_screen_off_after = (v != p.screen_off_after).then_some(v);
                }
            }
            "bat_standby" => {
                if let Some(v) = seconds(id) {
                    p.battery_suspend_after = (v != p.suspend_after).then_some(v);
                }
            }
            "low_check" => {
                if let Some(on) = checked(id) {
                    p.battery_low = if on { self.low_level } else { 0 };
                }
            }
            "low_track" => {
                if let Some(i) = pos(id) {
                    self.low_level = (i as i64 * ALARM_STEP).max(1);
                    if p.battery_low > 0 {
                        p.battery_low = self.low_level;
                    }
                }
            }
            LOW_SAVER => {
                if let Some(on) = checked(id) {
                    p.low_battery_saver = on;
                }
            }
            "crit_check" => {
                if let Some(on) = checked(id) {
                    p.battery_critical = if on { self.critical_level } else { 0 };
                }
            }
            "crit_track" => {
                if let Some(i) = pos(id) {
                    self.critical_level = (i as i64 * ALARM_STEP).max(1);
                    if p.battery_critical > 0 {
                        p.battery_critical = self.critical_level;
                    }
                }
            }
            "crit_action" => {
                if let Some(a) = action(id, &CRITICAL_ACTIONS) {
                    p.critical_action = a;
                }
            }
            "show_icon" => {
                if let Some(on) = checked(id) {
                    p.always_show_icon = on;
                }
            }
            "lid" => {
                let list = actions(left_out, &p.lid_close, &self.applied.lid_close);
                if let Some(a) = action(id, &list) {
                    p.lid_close = a;
                }
            }
            "power_btn" => {
                let list = actions(left_out, &p.power_button, &self.applied.power_button);
                if let Some(a) = action(id, &list) {
                    p.power_button = a;
                }
            }
            "sleep_btn" => {
                let list = actions(left_out, &p.sleep_button, &self.applied.sleep_button);
                if let Some(a) = action(id, &list) {
                    p.sleep_button = a;
                }
            }
            _ => {}
        }
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty);
        self.write();
    }

    fn write(&mut self) {
        let p = self.pending.clone();
        let a = self.applied.clone();
        let (low_level, critical_level) = (self.low_level, self.critical_level);
        let (sleeps, left_out) = (self.sleeps, self.no_hibernate_row);
        let dirty = self.dirty();
        {
            let page = &mut self.sheet.pages[TAB_SCHEMES];
            page.set_combo("ac_monitor", minutes_index(p.screen_off_after));
            page.set_combo("ac_standby", minutes_index(p.suspend_after));
            page.set_combo("bat_monitor", minutes_index(p.battery_screen_off()));
            page.set_combo("bat_standby", minutes_index(p.battery_suspend()));
        }
        if let Some(page) = self.alarms() {
            let low_on = p.battery_low > 0;
            let crit_on = p.battery_critical > 0;
            page.set_check("low_check", low_on);
            set_track(page, "low_track", low_level, low_on);
            set_text(page, "low_pct", &level_percent(low_level), low_on);
            page.set_check("crit_check", crit_on);
            set_track(page, "crit_track", critical_level, crit_on);
            set_text(page, "crit_pct", &level_percent(critical_level), crit_on);
            set_text(page, "crit_action_label", &tr!("alarm-action"), crit_on);
            set_action(
                page,
                "crit_action",
                &CRITICAL_ACTIONS,
                &p.critical_action,
                &a.critical_action,
            );
            page.set_enabled("crit_action", crit_on);
            let instead = match p.critical_action.as_str() {
                "standby" if sleeps.no_standby => tr!("critical-no-standby"),
                "hibernate" if sleeps.no_hibernation => tr!("critical-no-hibernate"),
                _ => String::new(),
            };
            set_text(page, CRITICAL_NOTE, &instead, crit_on);
        }
        {
            let advanced = self.at(TAB_ADVANCED);
            let page = &mut self.sheet.pages[advanced];
            page.set_check("show_icon", p.always_show_icon);
            for (id, pending, applied) in [
                ("lid", &p.lid_close, &a.lid_close),
                ("power_btn", &p.power_button, &a.power_button),
                ("sleep_btn", &p.sleep_button, &a.sleep_button),
            ] {
                let list = actions(left_out, pending, applied);
                set_action(page, id, &list, pending, applied);
            }
        }
        self.write_profiles();
        self.write_saver();
        self.write_meter();
        self.sheet.set_apply_enabled(dirty);
    }

    fn write_profiles(&mut self) {
        let page = &mut self.sheet.pages[TAB_SCHEMES];
        let labels: Vec<String> = self
            .profiles
            .available
            .iter()
            .map(|p| profiles::label(p))
            .collect();
        if let Some(Control::Combo(c)) = page.item_mut("profile").map(|i| &mut i.control)
            && !c.items.iter().map(|i| &i.text).eq(labels.iter())
        {
            c.items = labels.iter().map(combo::ListItem::new).collect();
        }
        let shown = self.profile.as_ref().unwrap_or(&self.profiles.active);
        let selected = self.profiles.available.iter().position(|p| p == shown);
        page.set_combo("profile", selected.unwrap_or(0));
        page.set_enabled("profile", !labels.is_empty());
        page.set_enabled("schemes_g", !labels.is_empty());
        let note = match labels.is_empty() {
            true => tr!("schemes-missing-note"),
            false => String::new(),
        };
        page.set_text(PROFILES_NOTE, &note);
        for (name, id, note) in PLANS {
            let offered = self.profiles.available.iter().any(|p| p == name);
            page.set_check(id, shown == name);
            page.set_enabled(id, offered);
            page.set_enabled(note, offered);
        }
    }

    fn write_saver(&mut self) {
        let offered = self.profiles.available.iter().any(|p| p == profiles::SAVER);
        let note = if self.profiles.available.is_empty() {
            tr!("saver-note")
        } else {
            String::new()
        };
        let pending = self.pending.clone();
        let Some(page) = self.alarms() else {
            return;
        };
        page.set_check(LOW_SAVER, pending.low_battery_saver);
        page.set_enabled(LOW_SAVER, offered && pending.battery_low > 0);
        page.set_text("saver_note", &note);
    }

    fn write_meter(&mut self) {
        let power = self.power.clone();
        let meter = self.at(TAB_METER);
        let page = &mut self.sheet.pages[meter];
        let source = if power.on_battery {
            tr!("source-batteries")
        } else {
            tr!("source-ac")
        };
        set_text(page, "source_value", &source, true);
        let (status, charge, remaining) = match &power.battery {
            None => (tr!("status-no-battery"), "-".to_string(), "-".to_string()),
            Some(b) => {
                let status = match b.state {
                    _ if b.held => held(b),
                    State::Charging => tr!("status-charging"),
                    State::Discharging => tr!("status-discharging"),
                    State::Full => tr!("status-full"),
                    State::Unknown => tr!("unknown"),
                };
                let remaining = match b.state {
                    State::Discharging if b.time_to_empty > 0 => clock(b.time_to_empty),
                    State::Charging if b.time_to_full > 0 => {
                        tr!("remaining-to-full", time = clock(b.time_to_full))
                    }
                    State::Full => "-".to_string(),
                    _ => tr!("unknown"),
                };
                (status, format!("{}%", b.percent), remaining)
            }
        };
        set_text(page, "status_value", &status, true);
        set_text(page, "charge_value", &charge, true);
        set_text(page, "remaining_value", &remaining, true);
        if let Some(item) = page.item_mut("battery_icon") {
            let src = crate::icon_for(&power, &self.pending);
            let (i, art) = (self.interface, TrayArt::Power(src));
            let at = |px: i32| interfaces::tray_art(i, art, px);
            item.control = Control::Picture {
                canvas: Some(at(ICON_PX)),
                frame: 0,
                sharp: Some(at(2 * ICON_PX)),
            };
        }
    }
}

/// An alarm level worth showing on the slider: the file's, or the last one when the alarm is off.
fn remembered(level: i64, last: i64) -> i64 {
    if level > 0 { level } else { last }
}

/// A name in `pending` or `applied` that `list` lacks gets a row of its own, so an action only a
/// newer compositor knows survives an Apply of another control.
fn set_action(page: &mut Form, id: &str, list: &[&str], pending: &str, applied: &str) {
    let mut rows: Vec<String> = list.iter().map(|n| action_label(n)).collect();
    let mut names: Vec<&str> = list.to_vec();
    for extra in [applied, pending] {
        if !names.contains(&extra) {
            rows.push(extra.to_string());
            names.push(extra);
        }
    }
    if let Some(Control::Combo(c)) = page.item_mut(id).map(|i| &mut i.control)
        && !c
            .items
            .iter()
            .map(|i| i.text.as_str())
            .eq(rows.iter().map(String::as_str))
    {
        c.items = rows
            .iter()
            .map(|r| combo::ListItem::new(r.as_str()))
            .collect();
    }
    page.set_combo(id, names.iter().position(|n| *n == pending).unwrap_or(0));
}

/// The config name behind action combo `id`'s selected row: `list`'s, or the extra row's own text past its end.
fn action_name(page: &Form, id: &str, list: &[&str]) -> Option<String> {
    let Some(Control::Combo(c)) = page.item(id).map(|i| &i.control) else {
        return None;
    };
    match list.get(c.selected) {
        Some(name) => Some(name.to_string()),
        None => c.items.get(c.selected).map(|i| i.text.clone()),
    }
}

fn set_track(page: &mut Form, id: &str, level: i64, enabled: bool) {
    page.set_track(
        id,
        ((level + ALARM_STEP / 2) / ALARM_STEP).clamp(0, ALARM_STEPS as i64 - 1) as usize,
    );
    page.set_enabled(id, enabled);
}

fn level_percent(level: i64) -> String {
    tr!("alarm-percent", percent = level)
}

fn set_text(page: &mut Form, id: &str, value: &str, on: bool) {
    page.set_text(id, value);
    page.set_enabled(id, on);
}

fn lines(id: &'static str, x: i32, y: i32, text: &[&str]) -> Item {
    Item::lines(
        id,
        Rect::new(x, y, W - (x - X), LINE_H * text.len() as i32),
        text,
    )
}

fn group(id: &'static str, y: i32, h: i32, title: &str) -> Item {
    Item::group(id, Rect::new(X, y, W, h), title)
}

fn combo(id: &'static str, x: i32, y: i32, w: i32, items: &[&str]) -> Item {
    Item::combo(id, x, y, w, items, 8)
}

/// Named by its row and column, since two combos share the row's label.
fn minutes_combo(id: &'static str, x: i32, y: i32) -> Item {
    let labels: Vec<String> = MINUTES.iter().map(|&m| minutes_label(m)).collect();
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let name = match id {
        "ac_monitor" => tr!("monitor-ac-name"),
        "bat_monitor" => tr!("monitor-battery-name"),
        "ac_standby" => tr!("standby-ac-name"),
        _ => tr!("standby-battery-name"),
    };
    combo(id, x, y, COL_W, &refs).named(name)
}

/// `canvas`, or the mains plug without one.
fn picture(id: &'static str, x: i32, y: i32, px: i32, canvas: Option<Canvas>) -> Item {
    let r = Rect::new(x, y, px, px);
    let plug = |px: i32| icons::sized(icons::PLUG, px);
    match canvas {
        Some(c) => Item::picture(id, r, Some(c)),
        None => Item::sharp_picture(id, r, plug(ICON_PX), plug(2 * ICON_PX)),
    }
}

fn sheet_for(
    pane: bool,
    icon: Option<Canvas>,
    limit: Option<&ChargeLimit>,
    parts: Parts,
) -> PropSheet {
    let schemes = match pane {
        true => plans_page(parts.battery),
        false => schemes_page(icon, parts.battery),
    };
    let mut pages = vec![
        schemes.set_in(DialogFont::ShellDlg),
        alarms_page(),
        meter_page(limit),
        advanced_page(parts.lid),
    ];
    let mut labels = tabs().to_vec();
    if !parts.battery {
        pages.remove(TAB_ALARMS);
        labels.remove(TAB_ALARMS);
    }
    if !pane {
        return PropSheet::new(&labels, pages, CLIENT);
    }
    let rows: Vec<_> = labels
        .iter()
        .map(|l| pagelist::Item::Page(l.as_str()))
        .collect();
    let heading = tr!("pane-heading");
    PropSheet::with_list(&[(heading.as_str(), &rows[..])], pages, CLIENT)
}

fn plan_note(profile: &str) -> String {
    match profile {
        profiles::SAVER => tr!("plan-power-saver-note"),
        "balanced" => tr!("plan-balanced-note"),
        _ => tr!("plan-performance-note"),
    }
}

/// The Power Schemes intro; its last two lines name the batteries column.
fn intro(battery: bool) -> Vec<String> {
    let mut lines = vec![tr!("schemes-intro-1")];
    if battery {
        lines.extend([tr!("schemes-intro-2"), tr!("schemes-intro-3")]);
    }
    lines
}

fn timeouts(battery: bool, top: i32) -> Vec<Item> {
    let items = [
        Item::label_at("col_ac", COL_AC, top, COL_W, &tr!("column-ac")),
        Item::label_at("col_bat", COL_BAT, top, COL_W, &tr!("column-battery")),
        Item::label_at("monitor_l", GX, top + 28, 110, &tr!("monitor-label")),
        minutes_combo("ac_monitor", COL_AC, top + 24),
        minutes_combo("bat_monitor", COL_BAT, top + 24),
        Item::label_at("standby_l", GX, top + 60, 110, &tr!("standby-label")),
        minutes_combo("ac_standby", COL_AC, top + 56),
        minutes_combo("bat_standby", COL_BAT, top + 56),
    ];
    (items.into_iter())
        .filter(|it| battery || it.rect.x != COL_BAT)
        .collect()
}

fn plans_page(battery: bool) -> Form {
    let intro = intro(battery);
    let mut items = vec![
        lines(
            "intro",
            X,
            48,
            &intro.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
        group("schemes_g", 102, 112, &tr!("schemes-group")),
    ];
    for (k, (name, id, note)) in PLANS.into_iter().enumerate() {
        let y = 120 + 30 * k as i32;
        items.push(Item::radio(id, GX, y, &profiles::label(name), "plan"));
        let x = GX + PLAN_NOTE_X;
        items.push(Item::label_at(
            note,
            x,
            y + 15,
            GW - PLAN_NOTE_X,
            &plan_note(name),
        ));
    }
    items.extend([group("settings_g", 226, 102, &tr!("settings-group"))]);
    items.extend(timeouts(battery, 242));
    items.extend([
        Item::check(KEEP_AWAKE, X, 336, &tr!("keep-awake")),
        Item::label_at("schemes_note", X, 360, W, &tr!("schemes-note")),
        Item::label_at(PROFILES_NOTE, X, 360 + LINE_H, W, ""),
    ]);
    Form::new(items)
}

const PROFILES_NOTE: &str = "profiles_note";

fn schemes_page(icon: Option<Canvas>, battery: bool) -> Form {
    let intro = intro(battery);
    let mut items = vec![
        picture("intro_icon", X, 48, ICON_PX, icon),
        lines(
            "intro",
            X + 46,
            50,
            &intro.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
        group("schemes_g", 106, 52, &tr!("schemes-group")),
        combo("profile", GX, 126, GW, &[]).named(tr!("scheme-name")),
        group("settings_g", 170, 130, &tr!("settings-group")),
    ];
    items.extend(timeouts(battery, 190));
    items.push(Item::check(KEEP_AWAKE, X, 314, &tr!("keep-awake")));
    items.push(Item::label_at(
        "schemes_note",
        X,
        340,
        W,
        &tr!("schemes-note"),
    ));
    items.push(Item::label_at(PROFILES_NOTE, X, 358, W, ""));
    Form::new(items)
}

/// Acts at once, like the tray menu's.
pub const KEEP_AWAKE: &str = "keep_awake";

/// Greyed while the low alarm is off or the daemon offers no power saver profile.
pub const LOW_SAVER: &str = "low_saver";

const CRITICAL_NOTE: &str = "crit_note";

fn alarms_page() -> Form {
    let actions: Vec<String> = CRITICAL_ACTIONS.iter().map(|n| action_label(n)).collect();
    let actions: Vec<&str> = actions.iter().map(String::as_str).collect();
    Form::new(vec![
        group("low_g", 48, 108, &tr!("low-group")),
        Item::check("low_check", GX, 68, &tr!("low-check")),
        Item::new(
            "low_track",
            Rect::new(GX, 90, 240, trackbar::HEIGHT),
            Control::TrackBar(TrackBar::new(2, ALARM_STEPS)),
        )
        .named(tr!("low-level"))
        .valued_by("low_pct"),
        Item::label_at("low_pct", GX + 252, 96, 50, ""),
        Item::check(LOW_SAVER, GX, 124, &tr!("low-saver")),
        group("crit_g", 168, 130, &tr!("critical-group")),
        Item::check("crit_check", GX, 188, &tr!("critical-check")),
        Item::new(
            "crit_track",
            Rect::new(GX, 210, 240, trackbar::HEIGHT),
            Control::TrackBar(TrackBar::new(1, ALARM_STEPS)),
        )
        .named(tr!("critical-level"))
        .valued_by("crit_pct"),
        Item::label_at("crit_pct", GX + 252, 216, 50, ""),
        Item::label_at("crit_action_label", GX, 258, 60, "&Action:"),
        combo("crit_action", GX + 60, 254, 160, &actions),
        Item::label_at(CRITICAL_NOTE, GX, 280, GW, ""),
        Item::label_at("saver_note", X, 310, W, ""),
    ])
}

/// On the Power Meter tab, only while UPower offers a limit.
pub const CHARGE_LIMIT: &str = "charge_limit";

pub fn charge_label(limit: &ChargeLimit) -> String {
    match limit.end {
        Some(end) => tr!("charge-limit-stops", end = end.to_string()),
        None => tr!("charge-limit"),
    }
}

fn meter_page(limit: Option<&ChargeLimit>) -> Form {
    let mut items = vec![
        Item::label_at("source_l", X, 50, 150, &tr!("source-label")),
        Item::label_at("source_value", X + 150, 50, 200, ""),
        group("battery_g", 76, 110, &tr!("battery-group")),
        picture("battery_icon", GX, 100, ICON_PX, None),
        Item::label_at("status_l", GX + 50, 100, 80, &tr!("status-label")),
        Item::label_at("status_value", GX + 130, 100, 190, ""),
        Item::label_at("charge_l", GX + 50, 122, 80, &tr!("charge-label")),
        Item::label_at("charge_value", GX + 130, 122, 190, ""),
        Item::label_at("remaining_l", GX + 50, 144, 80, &tr!("remaining-label")),
        Item::label_at("remaining_value", GX + 130, 144, 190, ""),
    ];
    if let Some(l) = limit {
        items.push(Item::check(CHARGE_LIMIT, X, 198, &charge_label(l)).checked(l.enabled));
    }
    Form::new(items)
}

fn advanced_page(lid: bool) -> Form {
    let actions: Vec<String> = ACTIONS.iter().map(|n| action_label(n)).collect();
    let actions: Vec<&str> = actions.iter().map(String::as_str).collect();
    const ROW: i32 = 58;
    let dy = if lid { 0 } else { -ROW };
    let mut items = vec![
        group("options_g", 48, 52, &tr!("options-group")),
        Item::check("show_icon", GX, 70, &tr!("show-icon")),
        group("buttons_g", 112, 196 + dy, &tr!("buttons-group")),
    ];
    if lid {
        items.extend([
            Item::label_at("lid_l", GX, 132, GW, &tr!("lid-label")),
            combo("lid", GX, 150, GW, &actions),
        ]);
    }
    items.extend([
        Item::label_at("power_l", GX, 190 + dy, GW, &tr!("power-button-label")),
        combo("power_btn", GX, 208 + dy, GW, &actions),
        Item::label_at("sleep_l", GX, 248 + dy, GW, &tr!("sleep-button-label")),
        combo("sleep_btn", GX, 266 + dy, GW, &actions),
    ]);
    Form::new(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upower::Battery;

    fn laptop() -> Power {
        Power {
            battery: Some(Battery::default()),
            lid: true,
            available: true,
            ..Power::default()
        }
    }

    fn desktop() -> Power {
        Power {
            available: true,
            ..Power::default()
        }
    }

    fn sheet() -> Sheet {
        Sheet::new(&Settings::default(), &laptop(), &Profiles::default(), None)
    }

    #[test]
    fn every_control_on_every_page_has_a_name() {
        let mut s = sheet();
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        assert_eq!(
            s.sheet.unnamed(&text, theme.fonts.size_px),
            Vec::<String>::new()
        );
    }

    #[test]
    fn under_glass_the_power_meter_wears_the_notification_areas_battery() {
        let mut s = sheet();
        let battery = |s: &Sheet| {
            let page = &s.sheet.pages[s.at(TAB_METER)];
            match &page.item("battery_icon").unwrap().control {
                Control::Picture { canvas, sharp, .. } => (canvas.clone(), sharp.clone()),
                other => panic!("battery_icon is {other:?}"),
            }
        };
        let classic = battery(&s);
        let src = crate::icon_for(&laptop(), &Settings::default());
        let at = |i, px| interfaces::tray_art(i, TrayArt::Power(src), px);
        assert_eq!(
            classic,
            (
                Some(at(Interface::Classic, 32)),
                Some(at(Interface::Classic, 64))
            )
        );
        s.follow_interface(Interface::Glass);
        let art = |px| Some(at(Interface::Glass, px));
        assert_eq!(battery(&s), (art(32), art(64)), "at 32 px and for scale 2");
        s.restyle(true);
        assert_eq!(battery(&s), (art(32), art(64)), "a new layout keeps it");
        s.follow_interface(Interface::Classic);
        assert_eq!(battery(&s), classic);
    }

    #[test]
    fn without_the_themes_power_icon_the_intro_wears_the_mains_plug() {
        let s = sheet();
        let item = s.sheet.pages.iter().find_map(|p| p.item("intro_icon"));
        let Some(Control::Picture {
            canvas: Some(c), ..
        }) = item.map(|i| &i.control)
        else {
            panic!("the intro icon is a picture with a canvas");
        };
        let plug = icons::sized(icons::PLUG, 32);
        assert!(c.pixels == plug.pixels, "the 32 px plug");
    }

    #[test]
    fn the_mains_plug_fills_its_rect_with_its_64_px_art_at_scale_2_and_3() {
        let mut s = sheet();
        let page = (s.sheet.pages.iter_mut())
            .find(|p| p.item("intro_icon").is_some())
            .unwrap();
        let r = page.item("intro_icon").unwrap().rect;
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let p = reprisekit::look::Paint {
            s: 1,
            ..theme.paint()
        };
        let plug = icons::sized(icons::PLUG, 64);
        assert_eq!(
            plug.pixels[2 * 64 + 20] >> 24,
            0,
            "a rounded prong tip the 32 px art lacks"
        );
        for k in [2, 3] {
            let mut c = Canvas::with_scale(r.right() as u32 + 8, r.bottom() as u32 + 8, k);
            reprisekit::controls::form::draw(&mut c, &text, &p, page, false, theme.fonts.size_px);
            let (k, dw) = (k as usize, c.device_size().0 as usize);
            let (x0, y0) = (k * r.x as usize, k * r.y as usize);
            for dy in 0..32 * k {
                for dx in 0..32 * k {
                    let want = plug.pixels[(dy * 2 / k) * 64 + dx * 2 / k];
                    if want >> 24 == 0xff {
                        let got = c.pixels[(y0 + dy) * dw + x0 + dx];
                        assert_eq!(
                            got, want,
                            "scale {k}: device ({dx}, {dy}) of the 32 px rect"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_page_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let s = sheet().sheet;
            let limited = Sheet::new(
                &Settings::default(),
                &with(Some(ChargeLimit {
                    end: Some(100),
                    ..limit(true)
                })),
                &Profiles::default(),
                None,
            )
            .sheet;
            let mut paned = sheet();
            paned.restyle(true);
            let plans = paned.sheet.pages.swap_remove(TAB_SCHEMES);
            s.tabs
                .labels
                .into_iter()
                .zip(s.pages)
                .chain(limited.tabs.labels.into_iter().zip(limited.pages))
                .chain([("Plans".to_string(), plans)])
                .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    fn changed(s: &mut Sheet, id: &'static str) -> Outcome {
        s.event(propsheet::Event::Page(
            s.sheet.tabs.open,
            form::Event::Changed(id),
        ))
    }

    fn apply_on(s: &Sheet) -> bool {
        match &s.sheet.open().item(propsheet::APPLY).unwrap().control {
            Control::Button { enabled, .. } => *enabled,
            _ => panic!(),
        }
    }

    #[test]
    fn the_sheet_is_set_in_the_second_dialog_font() {
        let s = sheet();
        assert_eq!(s.sheet.font, DialogFont::ShellDlg);
        assert!(s.sheet.pages.iter().all(|p| p.font == DialogFont::ShellDlg));
    }

    #[test]
    fn every_action_name_survives_an_unrelated_apply() {
        let buttons = ACTIONS.iter().copied().chain(["hybrid_sleep"]);
        let critical = CRITICAL_ACTIONS.iter().copied().chain(["hybrid_sleep"]);
        for (button, critical) in buttons.zip(critical.cycle()) {
            let text = format!(
                "[power]\nlid_close = \"{button}\"\npower_button = \"{button}\"\n\
                 sleep_button = \"{button}\"\ncritical_action = \"{critical}\"\n"
            );
            let base = crate::settings::load(&text);
            let mut s = Sheet::new(&base, &laptop(), &Profiles::default(), None);
            s.open_tab(TAB_ADVANCED);
            assert!(!s.dirty(), "{button}/{critical}: opens clean");
            assert!(!apply_on(&s), "{button}/{critical}: Apply is greyed");
            s.open_tab(TAB_ALARMS);
            set_track(&mut s.sheet.pages[TAB_ALARMS], "low_track", 25, true);
            changed(&mut s, "low_track");
            let Outcome::Apply(want, None) = s.event(propsheet::Event::Apply) else {
                panic!("{button}/{critical}: Apply writes");
            };
            let saved = crate::settings::load(&crate::settings::save(&text, &want, &base).unwrap());
            assert_eq!(saved.battery_low, 25);
            assert_eq!(saved.lid_close, button);
            assert_eq!(saved.power_button, button);
            assert_eq!(saved.sleep_button, button);
            assert_eq!(saved.critical_action, critical);
        }
    }

    #[test]
    fn an_unknown_action_name_is_an_extra_row() {
        let settings = Settings {
            lid_close: "hybrid_sleep".into(),
            ..Settings::default()
        };
        let mut s = Sheet::new(&settings, &laptop(), &Profiles::default(), None);
        s.open_tab(TAB_ADVANCED);
        let page = &s.sheet.pages[TAB_ADVANCED];
        assert_eq!(page.combo_selected("lid"), Some(ACTIONS.len()));
        s.sheet.pages[TAB_ADVANCED].set_combo("lid", 0);
        changed(&mut s, "lid");
        assert_eq!(s.pending.lid_close, "nothing");
        s.sheet.pages[TAB_ADVANCED].set_combo("lid", ACTIONS.len());
        changed(&mut s, "lid");
        assert_eq!(s.pending.lid_close, "hybrid_sleep");
        assert!(!s.dirty());
    }

    fn profiles(active: &str) -> Profiles {
        Profiles {
            available: vec![
                "power-saver".into(),
                "balanced".into(),
                "performance".into(),
            ],
            active: active.into(),
            ..Profiles::default()
        }
    }

    fn profile_combo(s: &Sheet) -> &combo::Combo {
        match &s.sheet.pages[TAB_SCHEMES].item("profile").unwrap().control {
            Control::Combo(c) => c,
            _ => panic!("the profile row is a combo"),
        }
    }

    fn schemes_group_enabled(s: &Sheet) -> bool {
        match &s.sheet.pages[TAB_SCHEMES]
            .item("schemes_g")
            .unwrap()
            .control
        {
            Control::Group { enabled, .. } => *enabled,
            _ => panic!("the schemes group is a group box"),
        }
    }

    #[test]
    fn the_profile_combo_lists_the_daemons_profiles() {
        let s = Sheet::new(&Settings::default(), &laptop(), &profiles("balanced"), None);
        let c = profile_combo(&s);
        let rows: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(rows, ["Power saver", "Balanced", "Performance"]);
        assert_eq!(c.selected, 1, "the active profile is selected");
        assert!(c.enabled);
        assert!(schemes_group_enabled(&s));
        assert!(!s.dirty(), "opens clean");

        let s = sheet();
        let c = profile_combo(&s);
        assert!(c.items.is_empty(), "no daemon, no rows");
        assert!(!c.enabled, "no daemon, the combo is greyed");
        assert!(!schemes_group_enabled(&s), "and its group's title with it");
    }

    fn profiles_note(s: &Sheet) -> String {
        match &s.sheet.pages[TAB_SCHEMES]
            .item(PROFILES_NOTE)
            .unwrap()
            .control
        {
            Control::Label { text, .. } => text.clone(),
            c => panic!("a label, not {c:?}"),
        }
    }

    #[test]
    fn power_schemes_names_the_daemon_to_install_while_none_offers_profiles() {
        let missing = "Install power-profiles-daemon to choose a power scheme.";
        for pane in [false, true] {
            let mut s = sheet();
            s.restyle(pane);
            assert_eq!(profiles_note(&s), missing, "pane {pane}");
            s.refresh_profiles(&profiles("balanced"));
            assert_eq!(profiles_note(&s), "", "pane {pane}");
        }
    }

    #[test]
    fn a_picked_profile_is_applied_and_an_outside_change_follows() {
        let mut s = Sheet::new(&Settings::default(), &laptop(), &profiles("balanced"), None);
        s.open_tab(TAB_SCHEMES);
        s.refresh_profiles(&profiles("performance"));
        assert_eq!(profile_combo(&s).selected, 2);
        assert!(!s.dirty());
        s.sheet.pages[TAB_SCHEMES].set_combo("profile", 0);
        changed(&mut s, "profile");
        assert!(s.dirty());
        assert!(apply_on(&s));
        s.refresh_profiles(&profiles("balanced"));
        assert_eq!(profile_combo(&s).selected, 0, "the pick stays");
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(Settings::default(), Some("power-saver".into()))
        );
        assert!(!s.dirty());
        assert_eq!(profile_combo(&s).selected, 0);
        s.sheet.pages[TAB_SCHEMES].set_combo("profile", 0);
        changed(&mut s, "profile");
        assert!(!s.dirty());
        s.sheet.pages[TAB_SCHEMES].set_combo("profile", 2);
        changed(&mut s, "profile");
        assert_eq!(s.event(propsheet::Event::Cancel), Outcome::Close);
        assert_eq!(profile_combo(&s).selected, 0);
    }

    #[test]
    fn minutes_round_trip() {
        assert_eq!(minutes_label(1), "After 1 min");
        assert_eq!(minutes_label(20), "After 20 mins");
        assert_eq!(minutes_label(60), "After 1 hour");
        assert_eq!(minutes_label(120), "After 2 hours");
        assert_eq!(minutes_label(0), "Never");
        assert_eq!(MINUTES[minutes_index(900)], 15);
        assert_eq!(MINUTES[minutes_index(0)], 0);
        assert_eq!(MINUTES[minutes_index(70 * 60)], 60, "nearest wins");
    }

    #[test]
    fn every_control_sits_inside_its_page() {
        let s = sheet();
        let page_bottom = CLIENT.1 - 36;
        for (t, page) in s.sheet.pages.iter().enumerate() {
            for item in &page.items {
                if [propsheet::OK, propsheet::CANCEL, propsheet::APPLY].contains(&item.id) {
                    continue;
                }
                let r = item.rect;
                assert!(
                    r.x >= 6 && r.right() <= CLIENT.0 - 6,
                    "{t}/{}: {r:?}",
                    item.id
                );
                assert!(
                    r.y >= 28 && r.bottom() <= page_bottom,
                    "{t}/{}: {r:?}",
                    item.id
                );
            }
        }
        let p = &s.sheet.pages[TAB_SCHEMES];
        assert_eq!(p.item("profile").unwrap().rect, Rect::new(32, 126, 334, 21));
        assert_eq!(
            p.item("ac_monitor").unwrap().rect,
            Rect::new(146, 214, 108, 21)
        );
        assert_eq!(
            p.item("bat_standby").unwrap().rect,
            Rect::new(262, 246, 108, 21)
        );
    }

    #[test]
    fn a_look_switch_keeps_the_open_page_the_pages_visited_and_the_search() {
        let mut s = row_sheet();
        s.sheet.set_open(TAB_ALARMS);
        s.sheet.set_search("lid");
        s.restyle(false);
        s.restyle(true);
        // The host lays the row out again for the look, as Glass's restyle does.
        s.sheet
            .set_row(true, &reprisekit::theme::Theme::default().controls());
        assert_eq!(s.sheet.tabs.open, TAB_ALARMS);
        assert_eq!(s.sheet.row.search.text(), "lid");
        assert_eq!(s.sheet.history_step(-1), propsheet::Event::Row);
        assert_eq!(s.sheet.tabs.open, TAB_SCHEMES);
    }

    #[test]
    fn a_look_switch_filters_the_pages_by_the_kept_search() {
        let mut s = row_sheet();
        let alarms = s.sheet.tabs.labels[TAB_ALARMS].to_lowercase();
        s.sheet.set_search(&alarms);
        s.event(propsheet::Event::Search);
        s.restyle(false);
        s.restyle(true);
        let shown = s
            .sheet
            .list_mut()
            .unwrap()
            .filter()
            .map(|f| f.pages.clone());
        let mut want = vec![false; 4];
        want[TAB_ALARMS] = true;
        assert_eq!(shown, Some(want));
    }

    /// A settings-page sheet with the nav row on, its history started on Plans.
    fn row_sheet() -> Sheet {
        let mut s = sheet();
        s.restyle(true);
        s.sheet
            .set_row(true, &reprisekit::theme::Theme::default().controls());
        s.sheet.forget_history();
        s
    }

    #[test]
    fn a_page_opened_by_the_host_is_one_back_returns_to() {
        let mut s = row_sheet();
        s.open_tab(TAB_METER);
        s.sheet.set_open(TAB_ADVANCED);
        assert_eq!(s.sheet.history_step(-1), propsheet::Event::Row);
        assert_eq!(s.sheet.tabs.open, TAB_METER);
    }

    #[test]
    fn the_search_filters_the_pages() {
        let mut s = row_sheet();
        let alarms = s.sheet.tabs.labels[TAB_ALARMS].to_lowercase();
        s.sheet.set_search(&alarms);
        assert_eq!(s.event(propsheet::Event::Search), Outcome::Redraw);
        let shown = |s: &mut Sheet| {
            s.sheet
                .list_mut()
                .unwrap()
                .filter()
                .map(|f| f.pages.clone())
        };
        let mut want = vec![false; 4];
        want[TAB_ALARMS] = true;
        assert_eq!(shown(&mut s), Some(want));
        s.sheet.set_search("");
        s.event(propsheet::Event::Search);
        assert_eq!(shown(&mut s), None);
    }

    #[test]
    fn enter_on_a_found_page_goes_into_it() {
        let mut s = row_sheet();
        let alarms = s.sheet.tabs.labels[TAB_ALARMS].to_lowercase();
        s.sheet.focus_search();
        s.sheet.set_search(&alarms);
        s.event(propsheet::Event::Search);
        s.sheet.key(form::Key::Down, None);
        assert_eq!(
            (s.sheet.tabs.open, s.sheet.tabs.focused),
            (TAB_ALARMS, true)
        );
        assert_ne!(s.sheet.key(form::Key::Enter, None), propsheet::Event::Ok);
        assert!(!s.sheet.tabs.focused);
        assert!(
            s.sheet.open().focus().is_some(),
            "the page holds the keyboard"
        );
    }

    #[test]
    fn a_window_shown_again_starts_with_no_search() {
        let mut s = row_sheet();
        s.sheet.set_search("met");
        s.event(propsheet::Event::Search);
        s.sheet.set_open(TAB_ALARMS);
        s.show_again(TAB_METER);
        assert_eq!(s.sheet.row.search.text(), "");
        assert!(s.sheet.list_mut().unwrap().filter().is_none());
        assert_eq!(s.sheet.tabs.open, TAB_METER);
        assert_eq!(s.sheet.history_step(-1), propsheet::Event::None);
    }

    #[test]
    fn a_window_shown_again_starts_on_its_first_control() {
        let profiles = Profiles {
            available: vec!["balanced".into(), "performance".into()],
            active: "balanced".into(),
            ..Profiles::default()
        };
        let fresh = || Sheet::new(&Settings::default(), &laptop(), &profiles, None);
        let mut s = fresh();
        let first = s.sheet.open().focus();
        assert_eq!(first.map(|i| s.sheet.open().items[i].id), Some("profile"));
        assert!(s.sheet.focus_control(propsheet::CANCEL));
        s.show_again(TAB_SCHEMES);
        assert_eq!(s.sheet.open().focus(), first);
        assert!(!s.sheet.tabs.focused);

        let mut s = fresh();
        s.restyle(true);
        s.sheet
            .set_row(true, &reprisekit::theme::Theme::default().controls());
        let first = s.sheet.open().focus();
        s.sheet.focus_search();
        s.show_again(TAB_SCHEMES);
        assert_eq!(s.sheet.row_focus(), None, "the search lets go");
        assert_eq!(s.sheet.open().focus(), first);
        s.sheet.row.crumbs.start_edit();
        assert!(s.sheet.editing_address());
        s.show_again(TAB_SCHEMES);
        assert_eq!(s.sheet.row_focus(), None, "the address ends its edit");
        assert_eq!(s.sheet.open().focus(), first);
    }

    #[test]
    fn the_plans_page_sits_inside_its_page_beside_the_pane() {
        let mut s = sheet();
        s.restyle(true);
        let dx = s.sheet.list_advance();
        assert!(dx > 0, "the pane pushes the pages over");
        let page = &s.sheet.pages[TAB_SCHEMES];
        let buttons = [propsheet::OK, propsheet::CANCEL, propsheet::APPLY];
        // The page's frame ends 6 px above the OK button.
        let bottom = page.item(propsheet::OK).expect("the OK button").rect.y - 6;
        for item in page.items.iter().filter(|it| !buttons.contains(&it.id)) {
            let r = item.rect;
            assert!(
                r.x >= 6 + dx && r.right() <= CLIENT.0 - 6 + dx,
                "{}: {r:?}",
                item.id
            );
            assert!(
                r.y >= 28 && r.bottom() <= bottom,
                "{}: {r:?} ends by y {bottom}",
                item.id
            );
        }
        assert!(
            page.item("profile").is_none(),
            "the plans replace the combo"
        );
    }

    #[test]
    fn the_plans_open_with_the_focus_on_the_checked_plan() {
        let mut s = Sheet::new(&Settings::default(), &laptop(), &profiles("balanced"), None);
        s.restyle(true);
        let page = &s.sheet.pages[TAB_SCHEMES];
        assert_eq!(page.focus(), page.index_of("plan_balanced"));
    }

    #[test]
    fn a_settings_page_picks_the_profile_from_its_plans() {
        let mut p = profiles("balanced");
        p.available.retain(|n| n != "performance");
        let mut s = Sheet::new(&Settings::default(), &laptop(), &p, None);
        s.set_awake(true);
        s.restyle(true);
        assert!(s.sheet.list_mut().is_some(), "the tabs are a page list");
        let page = &s.sheet.pages[TAB_SCHEMES];
        assert_eq!(page.checked("plan_balanced"), Some(true));
        assert_eq!(page.checked("plan_saver"), Some(false));
        assert_eq!(page.checked(KEEP_AWAKE), Some(true), "Keep Awake survives");
        let live = |id| match &page.item(id).unwrap().control {
            Control::Radio { enabled, .. } | Control::Label { enabled, .. } => *enabled,
            _ => unreachable!("{id} is a radio or a label"),
        };
        assert!(live("plan_saver") && live("plan_saver_note"));
        assert!(!live("plan_performance"), "not offered, greyed");
        assert!(!live("plan_performance_note"));
        assert!(!s.dirty());

        let page = &mut s.sheet.pages[TAB_SCHEMES];
        page.set_check("plan_balanced", false);
        page.set_check("plan_saver", true);
        changed(&mut s, "plan_saver");
        assert!(s.dirty(), "a picked plan waits for Apply");
        s.open_tab(TAB_ALARMS);
        s.restyle(false);
        assert_eq!(s.sheet.tabs.open, TAB_ALARMS);
        assert_eq!(profile_combo(&s).selected, 0, "the pick shows in the combo");
        assert_eq!(s.sheet.pages[TAB_SCHEMES].checked(KEEP_AWAKE), Some(true));
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(Settings::default(), Some(profiles::SAVER.into()))
        );
    }

    #[test]
    fn the_battery_column_inherits_until_it_differs() {
        let mut s = sheet();
        assert!(!s.dirty());
        s.open_tab(TAB_SCHEMES);
        s.sheet.pages[TAB_SCHEMES].set_combo("ac_monitor", 3);
        changed(&mut s, "ac_monitor");
        assert_eq!(s.pending.screen_off_after, 300);
        assert_eq!(s.pending.battery_screen_off_after, None);
        match &s.sheet.pages[TAB_SCHEMES]
            .item("bat_monitor")
            .unwrap()
            .control
        {
            Control::Combo(c) => assert_eq!(MINUTES[c.selected], 5),
            _ => panic!(),
        }
        s.sheet.pages[TAB_SCHEMES].set_combo("bat_monitor", 0);
        changed(&mut s, "bat_monitor");
        assert_eq!(s.pending.battery_screen_off_after, Some(60));
        s.sheet.pages[TAB_SCHEMES].set_combo("bat_monitor", 3);
        changed(&mut s, "bat_monitor");
        assert_eq!(s.pending.battery_screen_off_after, None);
        assert!(s.dirty());
        match s.event(propsheet::Event::Apply) {
            Outcome::Apply(w, None) => assert_eq!(w.screen_off_after, 300),
            other => panic!("{other:?}"),
        }
        assert!(!s.dirty());
    }

    #[test]
    fn an_alarm_check_off_writes_zero_and_keeps_its_level() {
        let mut s = sheet();
        s.open_tab(TAB_ALARMS);
        s.sheet.pages[TAB_ALARMS].set_check("low_check", false);
        changed(&mut s, "low_check");
        assert_eq!(s.pending.battery_low, 0);
        match &s.sheet.pages[TAB_ALARMS].item("low_track").unwrap().control {
            Control::TrackBar(t) => {
                assert!(!t.enabled);
                assert_eq!(t.pos, 2, "10% stays on the slider");
            }
            _ => panic!(),
        }
        s.sheet.pages[TAB_ALARMS].set_check("low_check", true);
        changed(&mut s, "low_check");
        assert_eq!(s.pending.battery_low, 10);
        set_track(&mut s.sheet.pages[TAB_ALARMS], "low_track", 25, true);
        changed(&mut s, "low_track");
        assert_eq!(s.pending.battery_low, 25);
    }

    /// The power saver check as (checked, enabled) and the note under the alarms.
    fn saver_row(s: &Sheet) -> (bool, bool, String) {
        let p = &s.sheet.pages[TAB_ALARMS];
        let enabled = match &p.item(LOW_SAVER).unwrap().control {
            Control::Check { enabled, .. } => *enabled,
            c => panic!("a check box, not {c:?}"),
        };
        let note = match &p.item("saver_note").unwrap().control {
            Control::Label { text, .. } => text.clone(),
            c => panic!("a label, not {c:?}"),
        };
        (p.checked(LOW_SAVER).unwrap(), enabled, note)
    }

    #[test]
    fn the_saver_check_greys_without_the_daemon_or_the_low_alarm() {
        let mut s = sheet();
        assert_eq!(
            saver_row(&s),
            (
                true,
                false,
                "Install power-profiles-daemon to switch to power saver.".into()
            )
        );
        s.refresh_profiles(&profiles("balanced"));
        assert_eq!(saver_row(&s), (true, true, String::new()));
        s.open_tab(TAB_ALARMS);
        s.sheet.pages[TAB_ALARMS].set_check("low_check", false);
        changed(&mut s, "low_check");
        assert!(!saver_row(&s).1, "no low alarm, no level to switch at");
        s.sheet.pages[TAB_ALARMS].set_check("low_check", true);
        changed(&mut s, "low_check");
        s.sheet.pages[TAB_ALARMS].set_check(LOW_SAVER, false);
        changed(&mut s, LOW_SAVER);
        assert!(!s.pending.low_battery_saver);
        assert!(matches!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(
                Settings {
                    low_battery_saver: false,
                    ..
                },
                None
            )
        ));
    }

    #[test]
    fn advanced_combos_map_to_config_names() {
        let mut s = sheet();
        s.open_tab(TAB_ADVANCED);
        s.sheet.pages[TAB_ADVANCED].set_combo("lid", 1);
        changed(&mut s, "lid");
        assert_eq!(s.pending.lid_close, "ask");
        s.sheet.pages[TAB_ADVANCED].set_combo("sleep_btn", 2);
        changed(&mut s, "sleep_btn");
        assert_eq!(s.pending.sleep_button, "screen_off");
        s.sheet.pages[TAB_ADVANCED].set_combo("power_btn", 6);
        changed(&mut s, "power_btn");
        assert_eq!(s.pending.power_button, "turnoff");
        s.sheet.pages[TAB_ADVANCED].set_check("show_icon", true);
        changed(&mut s, "show_icon");
        assert!(s.pending.always_show_icon);
        match s.event(propsheet::Event::Ok) {
            Outcome::ApplyAndClose(w, None) => assert!(w.always_show_icon),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failed_apply_leaves_the_values_pending() {
        let mut s = sheet();
        s.open_tab(TAB_ADVANCED);
        s.sheet.pages[TAB_ADVANCED].set_check("show_icon", true);
        changed(&mut s, "show_icon");
        let before = s.applied.clone();
        assert!(matches!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(..)
        ));
        assert!(!s.dirty());
        assert!(!apply_on(&s));
        s.unapplied(&before);
        assert!(s.dirty(), "the edit is still pending");
        assert!(apply_on(&s));
        assert!(s.pending.always_show_icon, "and it kept its value");
        assert_eq!(s.applied, before);
    }

    #[test]
    fn a_computer_that_cannot_sleep_says_what_a_critical_battery_does_instead() {
        let no = Sleeps {
            no_standby: true,
            no_hibernation: true,
        };
        let mut s = sheet();
        s.open_tab(TAB_ALARMS);
        for (action, sleeps, says) in [
            (
                "hibernate",
                no,
                "This computer cannot hibernate, so it shuts down instead.",
            ),
            (
                "standby",
                no,
                "This computer cannot stand by, so it shuts down instead.",
            ),
            ("turnoff", no, ""),
            ("nothing", no, ""),
            ("hibernate", Sleeps::default(), ""),
        ] {
            s.set_sleeps(sleeps, false);
            let i = CRITICAL_ACTIONS.iter().position(|a| *a == action).unwrap();
            s.sheet.pages[TAB_ALARMS].set_combo("crit_action", i);
            changed(&mut s, "crit_action");
            assert_eq!(s.pending.critical_action, action, "always a choice");
            match &s.sheet.pages[TAB_ALARMS]
                .item(CRITICAL_NOTE)
                .unwrap()
                .control
            {
                Control::Label { text, .. } => assert_eq!(text, says, "{action}"),
                c => panic!("{c:?}"),
            }
        }
    }

    #[test]
    fn hibernate_is_a_choice_for_the_buttons_where_it_works_or_the_file_names_it() {
        let no = Sleeps {
            no_hibernation: true,
            ..Sleeps::default()
        };
        let mut s = sheet();
        s.open_tab(TAB_ADVANCED);
        let rows = |s: &Sheet| match &s.sheet.pages[TAB_ADVANCED].item("lid").unwrap().control {
            Control::Combo(c) => c.items.iter().map(|i| i.text.clone()).collect::<Vec<_>>(),
            c => panic!("{c:?}"),
        };
        let all = rows(&s);
        s.set_sleeps(no, true);
        assert_eq!(rows(&s), all, "another program's command");
        s.set_sleeps(no, false);
        let less: Vec<_> = (all.iter().filter(|r| *r != "Hibernate"))
            .cloned()
            .collect();
        assert_eq!(rows(&s), less);
        let pick = |s: &mut Sheet, row: &str| {
            let i = rows(s).iter().position(|r| r == row).unwrap();
            s.sheet.pages[TAB_ADVANCED].set_combo("lid", i);
            changed(s, "lid");
        };
        pick(&mut s, "Shut down");
        assert_eq!(s.pending.lid_close, "turnoff");
        s.refresh_settings(&Settings {
            lid_close: "hibernate".into(),
            ..Settings::default()
        });
        s.event(propsheet::Event::Cancel);
        assert_eq!(rows(&s), all);
        assert_eq!(s.sheet.pages[TAB_ADVANCED].combo_selected("lid"), Some(5));
        pick(&mut s, "Lock computer");
        assert_eq!(rows(&s), all, "until it is applied");
        s.event(propsheet::Event::Apply);
        pick(&mut s, "Shut down");
        assert_eq!(s.pending.lid_close, "turnoff");
    }

    #[test]
    fn cancel_puts_the_file_back() {
        let mut s = sheet();
        s.open_tab(TAB_ADVANCED);
        s.sheet.pages[TAB_ADVANCED].set_check("show_icon", true);
        changed(&mut s, "show_icon");
        s.open_tab(TAB_ALARMS);
        let tracks = |s: &Sheet| {
            let page = &s.sheet.pages[TAB_ALARMS];
            ["low_track", "crit_track"].map(|id| page.track_pos(id))
        };
        let before = tracks(&s);
        for id in ["low_track", "crit_track"] {
            s.sheet.pages[TAB_ALARMS].set_track(id, 10);
            changed(&mut s, id);
        }
        assert_eq!(tracks(&s), [Some(10); 2]);
        assert_eq!(s.event(propsheet::Event::Cancel), Outcome::Close);
        assert!(!s.dirty());
        assert!(!s.pending.always_show_icon);
        assert_eq!(tracks(&s), before);
    }

    #[test]
    fn the_meter_reads_the_snapshot() {
        let mut s = sheet();
        s.refresh_power(&Power {
            lid: true,
            available: true,
            on_battery: true,
            battery: Some(Battery {
                state: State::Discharging,
                percent: 45,
                time_to_empty: 7800,
                time_to_full: 0,
                ..Battery::default()
            }),
            limit: None,
        });
        let p = &s.sheet.pages[TAB_METER];
        let text = |id| match &p.item(id).unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => panic!(),
        };
        assert_eq!(text("source_value"), "Batteries");
        assert_eq!(text("status_value"), "Discharging");
        assert_eq!(text("charge_value"), "45%");
        assert_eq!(text("remaining_value"), "2:10");
        assert_eq!(text("status_value"), "Discharging");
    }

    fn limit(enabled: bool) -> ChargeLimit {
        ChargeLimit {
            device: "/org/freedesktop/UPower/devices/battery_BAT0".into(),
            enabled,
            end: Some(80),
        }
    }

    fn with(l: Option<ChargeLimit>) -> Power {
        Power {
            limit: l,
            ..laptop()
        }
    }

    #[test]
    fn the_charge_limit_check_shows_only_with_a_limit_and_follows_upower() {
        let mut s = sheet();
        assert!(s.sheet.pages[TAB_METER].item(CHARGE_LIMIT).is_none());
        s.refresh_power(&with(Some(limit(false))));
        assert_eq!(s.sheet.pages[TAB_METER].checked(CHARGE_LIMIT), Some(false));
        s.refresh_power(&with(Some(limit(true))));
        assert_eq!(s.sheet.pages[TAB_METER].checked(CHARGE_LIMIT), Some(true));
        assert_eq!(
            charge_label(&limit(true)),
            "Limit charging to protect the &battery (stops at 80%)"
        );
        s.refresh_power(&laptop());
        assert!(
            s.sheet.pages[TAB_METER].item(CHARGE_LIMIT).is_none(),
            "the battery went away"
        );
    }

    fn ids(page: &Form) -> Vec<&'static str> {
        page.items.iter().map(|i| i.id).collect()
    }

    #[test]
    fn without_a_battery_or_lid_the_sheet_leaves_out_what_needs_them() {
        let mut s = Sheet::new(&Settings::default(), &desktop(), &Profiles::default(), None);
        assert_eq!(
            s.sheet.tabs.labels,
            ["Power Schemes", "Power Meter", "Advanced"]
        );
        let schemes = ids(&s.sheet.pages[TAB_SCHEMES]);
        for id in ["col_bat", "bat_monitor", "bat_standby"] {
            assert!(!schemes.contains(&id), "{id} is on Power Schemes");
        }
        assert!(schemes.contains(&"ac_monitor"));
        let advanced = s.at(TAB_ADVANCED);
        let page = &s.sheet.pages[advanced];
        assert!(!ids(page).contains(&"lid"));
        assert_eq!(page.item("buttons_g").unwrap().rect.height, 138);
        assert_eq!(page.item("power_btn").unwrap().rect.y, 150);

        s.open_tab(TAB_ALARMS);
        assert_eq!(s.open(), TAB_SCHEMES, "no Alarms tab to open");
        s.open_tab(TAB_ADVANCED);
        assert_eq!((s.sheet.tabs.open, s.open()), (2, TAB_ADVANCED));
        s.sheet.pages[advanced].set_combo("power_btn", 2);
        changed(&mut s, "power_btn");
        assert_eq!(s.pending.power_button, ACTIONS[2]);

        s.refresh_power(&laptop());
        assert_eq!(s.sheet.tabs.labels.len(), 4, "a battery brings Alarms back");
        assert_eq!(s.open(), TAB_ADVANCED, "the open page stays open");
        assert!(ids(&s.sheet.pages[TAB_ADVANCED]).contains(&"lid"));
        assert!(ids(&s.sheet.pages[TAB_SCHEMES]).contains(&"bat_standby"));
        assert_eq!(
            s.sheet.pages[TAB_ADVANCED].combo_selected("power_btn"),
            Some(2),
            "pending edits survive the rebuild"
        );
    }

    #[test]
    fn a_upower_outage_leaves_the_pages_and_the_open_tab_alone() {
        let mut s = sheet();
        s.open_tab(TAB_ALARMS);
        s.refresh_power(&Power::default());
        assert_eq!(
            s.sheet.tabs.labels.len(),
            4,
            "Alarms stays while UPower is away"
        );
        assert_eq!(s.open(), TAB_ALARMS);
        assert!(ids(&s.sheet.pages[TAB_ADVANCED]).contains(&"lid"));
        s.restyle(true);
        assert_eq!(s.open(), TAB_ALARMS, "a restyle keeps the pages too");
        s.refresh_power(&laptop());
        assert_eq!(s.open(), TAB_ALARMS);
    }

    #[test]
    fn without_upower_the_lid_keeps_its_action_and_alarms_opens_once_a_battery_comes() {
        let mut s = Sheet::new(
            &Settings::default(),
            &Power::default(),
            &Profiles::default(),
            None,
        );
        assert_eq!(s.sheet.tabs.labels.len(), 3, "no battery known, no Alarms");
        assert!(ids(&s.sheet.pages[s.at(TAB_ADVANCED)]).contains(&"lid"));
        s.open_tab(TAB_ALARMS);
        assert_eq!(s.open(), TAB_SCHEMES);
        s.refresh_power(&laptop());
        assert_eq!(
            s.open(),
            TAB_ALARMS,
            "the tab asked for opens with the battery"
        );
    }

    #[test]
    fn alarms_asked_for_without_a_battery_is_forgotten_once_the_user_turns_to_another_tab() {
        let mut s = Sheet::new(&Settings::default(), &desktop(), &Profiles::default(), None);
        s.open_tab(TAB_ALARMS);
        assert_eq!(s.wanted(), TAB_ALARMS);
        s.follow_tab();
        assert_eq!(
            s.wanted(),
            TAB_ALARMS,
            "still on the Power Schemes it fell back to"
        );
        for page in [s.at(TAB_METER), s.at(TAB_SCHEMES)] {
            s.sheet.set_open(page);
            s.follow_tab();
        }
        s.refresh_power(&laptop());
        assert_eq!(
            s.open(),
            TAB_SCHEMES,
            "the battery leaves the user's tab open"
        );
    }

    #[test]
    fn checking_the_limit_asks_the_host_and_greys_until_it_answers() {
        let mut s = sheet();
        s.refresh_power(&with(Some(limit(false))));
        s.open_tab(TAB_METER);
        s.sheet.pages[TAB_METER].set_check(CHARGE_LIMIT, true);
        assert!(
            matches!(changed(&mut s, CHARGE_LIMIT), Outcome::Charge { ref device, on: true } if device.ends_with("BAT0"))
        );
        let enabled = |s: &Sheet| {
            matches!(
                s.sheet.pages[TAB_METER]
                    .item(CHARGE_LIMIT)
                    .map(|i| &i.control),
                Some(Control::Check { enabled: true, .. })
            )
        };
        assert!(!enabled(&s));
        s.refresh_power(&with(Some(limit(false))));
        assert!(!enabled(&s), "a snapshot during the toggle keeps it grey");
        s.charge_done(Some(limit(true)));
        assert!(enabled(&s));
        assert_eq!(s.sheet.pages[TAB_METER].checked(CHARGE_LIMIT), Some(true));
        assert!(!apply_on(&s), "the limit acts at once");
    }

    #[test]
    fn keep_awake_acts_at_once_and_leaves_apply_alone() {
        let mut s = sheet();
        s.sheet.pages[TAB_SCHEMES].set_check(KEEP_AWAKE, true);
        assert_eq!(changed(&mut s, KEEP_AWAKE), Outcome::KeepAwake(true));
        assert!(!apply_on(&s));
        assert_eq!(s.event(propsheet::Event::Cancel), Outcome::Close);
        assert_eq!(
            s.sheet.pages[TAB_SCHEMES].checked(KEEP_AWAKE),
            Some(true),
            "Cancel leaves the host's state to the host"
        );
        s.set_awake(false);
        assert_eq!(s.sheet.pages[TAB_SCHEMES].checked(KEEP_AWAKE), Some(false));
    }
}
