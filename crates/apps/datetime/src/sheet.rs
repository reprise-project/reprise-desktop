//! Date and Time Properties: the pure model.
//!
//! One `PropSheet` with two tabs. Date & Time holds the month combo, the
//! year spinner, the month grid, the analog clock, the time field and the
//! network time check box; Time Zone holds the automatic zone check box,
//! the zone combo and a panel naming the zone with the time there. Nothing
//! here reads the clock or a bus: the host feeds it the time every second,
//! the zones' offsets from UTC once its worker has them, the time in the
//! zone the combo shows and what timedated reports, and carries out the
//! [`Change`] it hands back.
//!
//! The date and the time follow the clock until the user edits either;
//! from then on they hold what was set until an Apply or OK carries it
//! out. While network time is on (checked, applied or not) the date and
//! time controls are greyed, since the time server owns the clock; while
//! the automatic zone is checked the zone combo is, since the location
//! owns the zone.

use std::collections::HashMap;

use reprisekit::art::clockface::Face;
use reprisekit::controls::calendar::{self, Calendar, DateNames};
use reprisekit::controls::combo::{Combo, ListItem};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::timefield::TimeField;
use reprisekit::controls::updown::UpDown;
use reprisekit::raster::Rect;
use reprisekit::text::Align;
use reprisekit::tr;

/// The sheet's client size: 404x341 outside, less the frame.
pub const CLIENT: (i32, i32) = (398, 317);

pub fn tabs() -> [String; 2] {
    [tr!("tab-date"), tr!("tab-zone")]
}
pub const TAB_DATE: usize = 0;
pub const TAB_ZONE: usize = 1;

const YEARS: (i32, i32) = (1970, 2099);

/// The zone panel, its frame included.
const PANEL: Rect = Rect::new(19, 100, 360, 150);

/// The system clock's settings as timedated reports them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct System {
    /// The zone's name ("Europe/Budapest").
    pub zone: String,
    /// Network time synchronization is on.
    pub ntp: bool,
    /// A time server client is installed, so `ntp` can be turned on.
    pub can_ntp: bool,
    /// `[time_zone] automatic`: the compositor sets the zone from the location.
    pub auto_zone: bool,
    /// Why the zone cannot follow the location; None when it can.
    pub auto_blocked: Option<Blocked>,
}

/// What keeps the zone from following the location.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// geoclue is not installed.
    NoGeoclue,
    /// `[privacy] location` is off.
    LocationOff,
    /// polkit wants a password to set the zone, which no one types in the background.
    NotAllowed,
}

impl Blocked {
    /// The first of the reasons that holds.
    pub fn first(geoclue: bool, location: bool, allowed: bool) -> Option<Blocked> {
        if !geoclue {
            Some(Blocked::NoGeoclue)
        } else if !location {
            Some(Blocked::LocationOff)
        } else if !allowed {
            Some(Blocked::NotAllowed)
        } else {
            None
        }
    }

    pub fn note(self) -> String {
        match self {
            Blocked::NoGeoclue => tr!(
                "blocked-no-geoclue",
                package = reprisefs::sysinfo::family().pick("geoclue", "geoclue-2.0")
            ),
            Blocked::LocationOff => tr!("blocked-location-off"),
            Blocked::NotAllowed => tr!("blocked-not-allowed"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Local {
    pub year: i32,
    /// 1..=12.
    pub month: u32,
    pub day: u32,
    pub h: u32,
    pub m: u32,
    pub s: u32,
}

/// What an Apply or OK asks the host to carry out; `None` leaves a
/// setting as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub zone: Option<String>,
    pub ntp: Option<bool>,
    /// A date and time in the new zone (or the current one).
    pub time: Option<Local>,
    pub auto_zone: Option<bool>,
}

/// What the host does after an event.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    Redraw,
    Apply(Change),
    ApplyAndClose(Change),
    Close,
}

pub struct Sheet {
    pub sheet: PropSheet,
    applied: System,
    /// The zones the combo lists, in its order.
    zones: Vec<String>,
    /// When the combo's rows give each zone's offset from UTC: noon UTC on the day the sheet
    /// opened.
    offsets_at: jiff::Timestamp,
    /// Each zone's offset from UTC in seconds at `offsets_at`, once [`Sheet::offsets_landed`]
    /// brought them or [`Sheet::zone_moved`] added the zone; a zone without one shows its name alone.
    offsets: HashMap<String, i32>,
    /// The user changed the date or the time since the last Apply.
    edited: bool,
    /// The day the regional format line's example date is.
    regional_day: Day,
    /// The user is no administrator, so polkit asks for an administrator's password.
    standard: bool,
}

/// A date: year, month (1..=12) and day.
pub type Day = (i32, u32, u32);

/// "America/Argentina/Buenos_Aires" as the panel shows it: the city
/// ("Buenos Aires") and the region above it ("America, Argentina").
pub fn place(zone: &str) -> (String, String) {
    let (region, city) = zone.rsplit_once('/').unwrap_or(("", zone));
    (
        city.replace('_', " "),
        region.replace('/', ", ").replace('_', " "),
    )
}

impl Sheet {
    /// `zones` is timedated's list; `now` the local time; `first_weekday` the locale's (0
    /// Sunday), `names` its month and weekday names; `twelve` whether it writes 12-hour time;
    /// `regional` the line naming the locale dates are written in, with `now`'s date.
    pub fn new(
        system: &System,
        zones: &[String],
        now: Local,
        first_weekday: u32,
        names: &'static DateNames,
        twelve: bool,
        regional: &str,
    ) -> Sheet {
        let mut zones = zones.to_vec();
        if !zones.contains(&system.zone) {
            zones.push(system.zone.clone());
            zones.sort();
        }
        let offsets_at = noon(now);
        let pages = vec![
            date_page(now, first_weekday, names, twelve, regional, system),
            zone_page(&zones, system),
        ];
        let mut s = Sheet {
            sheet: PropSheet::new(&tabs().each_ref().map(String::as_str), pages, CLIENT),
            applied: system.clone(),
            zones,
            offsets_at,
            offsets: HashMap::new(),
            edited: false,
            regional_day: (now.year, now.month, now.day),
            standard: false,
        };
        s.tick(now);
        s.write_zone();
        s.write_ntp();
        s.write_auto();
        s
    }

    /// The clock moved on: the date and time follow it unless the user
    /// edited them; today's outline follows it always.
    pub fn tick(&mut self, now: Local) {
        let edited = self.edited;
        let page = &mut self.sheet.pages[TAB_DATE];
        if let Some(Control::Calendar(cal)) = page.item_mut("cal").map(|i| &mut i.control) {
            cal.today = Some((now.year, now.month, now.day));
            if !edited {
                cal.year = now.year;
                cal.month = now.month;
                cal.day = Some(now.day);
            }
        }
        if edited {
            return;
        }
        page.set_combo("month", now.month as usize - 1);
        if let Some(Control::UpDown(u)) = page.item_mut("year").map(|i| &mut i.control) {
            u.set(now.year);
        }
        if let Some(Control::Time(tf)) = page.item_mut("time").map(|i| &mut i.control) {
            tf.set(now.h, now.m, now.s);
        }
        self.write_clock();
    }

    pub fn shown(&self) -> Local {
        let page = &self.sheet.pages[TAB_DATE];
        let mut t = Local::default();
        if let Some(Control::Calendar(cal)) = page.item("cal").map(|i| &i.control) {
            (t.year, t.month, t.day) = (cal.year, cal.month, cal.day.unwrap_or(1));
        }
        if let Some(Control::Time(tf)) = page.item("time").map(|i| &i.control) {
            (t.h, t.m, t.s) = (tf.h, tf.m, tf.s);
        }
        t
    }

    /// The date the sheet shows, when the regional format line's example is another: the host
    /// writes the line for it with [`Sheet::set_regional`].
    pub fn regional_due(&self) -> Option<Day> {
        let t = self.shown();
        let day = (t.year, t.month, t.day);
        (day != self.regional_day).then_some(day)
    }

    /// The regional format line, its example written for `day`.
    pub fn set_regional(&mut self, day: Day, line: &str) {
        self.regional_day = day;
        self.sheet.pages[TAB_DATE].set_text("regional", line);
    }

    /// The zone the combo shows, applied or not.
    pub fn pending_zone(&self) -> String {
        let i = self.sheet.pages[TAB_ZONE]
            .combo_selected("zone")
            .unwrap_or(0);
        self.zones.get(i).cloned().unwrap_or_default()
    }

    fn pending_ntp(&self) -> bool {
        self.sheet.pages[TAB_DATE].checked("ntp").unwrap_or(false)
    }

    fn pending_auto(&self) -> bool {
        self.sheet.pages[TAB_ZONE].checked("auto").unwrap_or(false)
    }

    /// What Apply would carry out now.
    pub fn change(&self) -> Change {
        let zone = self.pending_zone();
        let ntp = self.pending_ntp();
        let auto = self.pending_auto();
        Change {
            zone: (!auto && zone != self.applied.zone).then_some(zone),
            ntp: (ntp != self.applied.ntp).then_some(ntp),
            time: (self.edited && !ntp).then(|| self.shown()),
            auto_zone: (auto != self.applied.auto_zone).then_some(auto),
        }
    }

    pub fn dirty(&self) -> bool {
        self.change() != Change::default()
    }

    /// Apply carries the administrator shield unless the user is an `admin`: timedated asks
    /// polkit.
    pub fn shield_apply(&mut self, admin: bool) {
        self.standard = !admin;
        self.sync_apply();
    }

    /// Apply lit while there is a change, and shielded for a Standard account unless all it
    /// changes is the automatic zone, the user's own setting.
    fn sync_apply(&mut self) {
        let change = self.change();
        let only_own = change.auto_zone.is_some()
            && change
                == Change {
                    auto_zone: change.auto_zone,
                    ..Change::default()
                };
        self.sheet.set_apply_enabled(change != Change::default());
        let shield = self.standard && !only_own;
        for page in &mut self.sheet.pages {
            page.set_shield(propsheet::APPLY, shield);
        }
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
            propsheet::Event::Page(..) => Outcome::Redraw,
            propsheet::Event::Apply if self.dirty() => {
                self.sheet.set_apply_enabled(false);
                Outcome::Apply(self.change())
            }
            propsheet::Event::Apply => Outcome::Redraw,
            propsheet::Event::Ok if self.dirty() => Outcome::ApplyAndClose(self.change()),
            propsheet::Event::Ok | propsheet::Event::Cancel => Outcome::Close,
        }
    }

    /// The host carried the change out and read `system` back: that is
    /// the new baseline, and the date and time follow the clock again.
    pub fn applied(&mut self, system: &System, now: Local) {
        self.applied = system.clone();
        self.edited = false;
        self.write_ntp();
        self.write_auto();
        self.tick(now);
        self.sync_apply();
    }

    /// The change failed: what the host read back is the baseline and
    /// the user's values stay pending with Apply live.
    pub fn unapplied(&mut self, system: &System) {
        self.applied = system.clone();
        self.sync_apply();
    }

    /// The change was not authorized: the controls go back to `system`, what the host read
    /// back, the date and time follow the clock again and Apply greys.
    pub fn refused(&mut self, system: &System, now: Local) {
        self.sheet.pages[TAB_DATE].set_check("ntp", system.ntp);
        self.sheet.pages[TAB_ZONE].set_check("auto", system.auto_zone);
        if let Some(i) = self.zones.iter().position(|z| *z == system.zone) {
            self.sheet.pages[TAB_ZONE].set_combo("zone", i);
        }
        self.write_zone();
        self.applied(system, now);
    }

    /// timedated's zone became `zone` while the sheet is open, as when the compositor follows
    /// the location: it is the new baseline, and the combo shows it unless the user picked
    /// another zone.
    pub fn zone_moved(&mut self, zone: &str) {
        let picked = (!self.pending_auto() && self.pending_zone() != self.applied.zone)
            .then(|| self.pending_zone());
        self.applied.zone = zone.to_string();
        if !self.zones.iter().any(|z| z == zone) {
            self.zones.push(zone.to_string());
            self.zones.sort();
            self.offsets
                .extend(zone_offsets(&[zone.to_string()], self.offsets_at));
            let items = zone_items(&self.zones, &self.offsets);
            if let Some(Control::Combo(c)) = self.sheet.pages[TAB_ZONE]
                .item_mut("zone")
                .map(|i| &mut i.control)
            {
                c.set_items(items, 0, ZONE_DROP);
            }
        }
        let shown = picked.as_deref().unwrap_or(zone);
        if let Some(i) = self.zones.iter().position(|z| z == shown) {
            self.sheet.pages[TAB_ZONE].set_combo("zone", i);
        }
        self.write_zone();
        self.sync_apply();
    }

    /// The zones the combo lists and when their offsets are taken: what the host's worker
    /// looks up for [`Sheet::offsets_landed`].
    pub fn offsets_wanted(&self) -> (&[String], jiff::Timestamp) {
        (&self.zones, self.offsets_at)
    }

    /// The zones' offsets from UTC ([`zone_offsets`]), worked out off the UI thread, landed:
    /// the rows give them, the pick and an open list staying as they are.
    pub fn offsets_landed(&mut self, offsets: HashMap<String, i32>) {
        self.offsets.extend(offsets);
        let rows = zone_rows(&self.zones, &self.offsets);
        if let Some(Control::Combo(c)) = self.sheet.pages[TAB_ZONE]
            .item_mut("zone")
            .map(|i| &mut i.control)
        {
            for (item, row) in c.items.iter_mut().zip(rows) {
                item.text = row;
            }
        }
    }

    /// Take control `id`'s new value.
    fn read(&mut self, id: &'static str) {
        let page = &mut self.sheet.pages[TAB_DATE];
        match id {
            "month" => {
                let m = page.combo_selected("month").unwrap_or(0) as u32 + 1;
                if let Some(Control::Calendar(cal)) = page.item_mut("cal").map(|i| &mut i.control) {
                    cal.set_month(m);
                }
                self.edited = true;
            }
            "year" => {
                let y = match page.item("year").map(|i| &i.control) {
                    Some(Control::UpDown(u)) => u.value(),
                    _ => YEARS.0,
                };
                if let Some(Control::Calendar(cal)) = page.item_mut("cal").map(|i| &mut i.control) {
                    cal.set_year(y);
                }
                self.edited = true;
            }
            "cal" | "time" => {
                self.edited = true;
                self.write_clock();
            }
            "ntp" => self.write_ntp(),
            "zone" => self.write_zone(),
            "auto" => self.write_auto(),
            _ => {}
        }
        self.sync_apply();
    }

    fn write_clock(&mut self) {
        let page = &mut self.sheet.pages[TAB_DATE];
        let face = match page.item("time").map(|i| &i.control) {
            Some(Control::Time(tf)) => Face {
                h: tf.h,
                m: tf.m,
                s: tf.s,
            },
            _ => Face::default(),
        };
        if let Some(item) = page.item_mut("clock") {
            item.control = Control::Clock(face);
        }
    }

    fn write_ntp(&mut self) {
        let can = self.applied.can_ntp || self.applied.ntp;
        let page = &mut self.sheet.pages[TAB_DATE];
        let focused = page.focus().map(|i| page.items[i].id);
        page.set_enabled("ntp", can);
        let manual = !page.checked("ntp").unwrap_or(false);
        const DATE: [&str; 4] = ["month", "year", "cal", "time"];
        for id in DATE {
            page.set_enabled(id, manual);
        }
        if !manual && focused.is_some_and(|id| DATE.contains(&id)) {
            if can {
                page.focus_id("ntp");
            } else {
                page.set_focus(None);
            }
        }
    }

    /// The automatic zone check box takes what is free to change: a blocked one greys unless it
    /// is on, so it can still be turned off. Checked, it greys the zone combo, which goes back to
    /// the applied zone.
    fn write_auto(&mut self) {
        let blocked = self.applied.auto_blocked;
        let page = &mut self.sheet.pages[TAB_ZONE];
        let on_zone = page.focus().is_some_and(|i| page.items[i].id == "zone");
        let auto = page.checked("auto").unwrap_or(false);
        page.set_enabled("auto", blocked.is_none() || self.applied.auto_zone || auto);
        page.set_text(
            "auto_note",
            &blocked.map_or_else(String::new, Blocked::note),
        );
        page.set_enabled("zone", !auto);
        if auto {
            if let Some(i) = self.zones.iter().position(|z| *z == self.applied.zone) {
                page.set_combo("zone", i);
            }
            if on_zone {
                page.focus_id("auto");
            }
            self.write_zone();
        }
    }

    /// The panel's last line: the time in the zone the combo shows, which the host works out.
    pub fn set_zone_time(&mut self, line: &str) {
        self.sheet.pages[TAB_ZONE].set_text("zone_time", line);
    }

    fn write_zone(&mut self) {
        let (city, region) = place(&self.pending_zone());
        let page = &mut self.sheet.pages[TAB_ZONE];
        page.set_text("city", &city);
        page.set_text("region", &region);
    }
}

fn date_page(
    now: Local,
    first_weekday: u32,
    names: &'static DateNames,
    twelve: bool,
    regional: &str,
    system: &System,
) -> Form {
    let month_refs: Vec<&str> = names.months.iter().map(String::as_str).collect();
    let mut items = vec![
        Item::group(
            "date_group",
            Rect::new(16, 39, 183, 191),
            &tr!("group-date"),
        ),
        Item::combo("month", 27, 58, 75, &month_refs, 12).named(tr!("month")),
        Item::new(
            "year",
            Rect::new(112, 58, 79, 21),
            Control::UpDown(UpDown::new(now.year, YEARS.0, YEARS.1).with_buddy()),
        )
        .named(tr!("year")),
        Item::new(
            "cal",
            Rect::new(27, 90, calendar::W, calendar::H),
            Control::Calendar(Calendar {
                names,
                ..Calendar::new(now.year, now.month, Some(now.day), first_weekday)
            }),
        )
        .named(tr!("group-date")),
        Item::group(
            "time_group",
            Rect::new(208, 39, 170, 191),
            &tr!("group-time"),
        ),
        Item::new(
            "clock",
            Rect::new(225, 71, 132, 100),
            Control::Clock(Face::default()),
        ),
        Item::new(
            "time",
            Rect::new(249, 201, 103, 20),
            Control::Time(TimeField::new(now.h, now.m, now.s, twelve)),
        )
        .named(tr!("group-time")),
        Item::check("ntp", 16, 238, &tr!("ntp")).checked(system.ntp),
        Item::label_at("regional", 16, 255, 362, regional),
    ];
    if let Some(Item {
        control: Control::Combo(c),
        ..
    }) = items.get_mut(1)
    {
        c.selected = now.month as usize - 1;
    }
    Form::new(items)
}

/// The zone panel: a well with a 2 px frame, filled with the window colour, that grows with the
/// text.
fn panel_well() -> Item {
    let well = Control::Picture {
        canvas: None,
        frame: 2,
        sharp: None,
    };
    Item::new("panel", PANEL, well).on_window().grows()
}

/// Rows the zone combo's drop list shows at once.
const ZONE_DROP: usize = 16;

/// The zone combo's rows: each zone, its underscores as spaces, with its offset from UTC in
/// `offsets`, or its name alone while it has none.
fn zone_rows(zones: &[String], offsets: &HashMap<String, i32>) -> Vec<String> {
    let row = |zone: &String| {
        let name = zone.replace('_', " ");
        match offsets.get(zone) {
            Some(&secs) => tr!("zone-row", zone = name, offset = crate::utc_offset(secs)),
            None => name,
        }
    };
    zones.iter().map(row).collect()
}

/// [`zone_rows`] as the combo's rows, each also found by typing its city ([`place`]).
fn zone_items(zones: &[String], offsets: &HashMap<String, i32>) -> Vec<ListItem> {
    (zones.iter().zip(zone_rows(zones, offsets)))
        .map(|(zone, row)| ListItem {
            also: Some(place(zone).0),
            ..ListItem::new(row)
        })
        .collect()
}

/// Each of `zones` that loads, with its offset from UTC in seconds at `at`. It reads every
/// zone's tzdata file, so the program runs it off the UI thread.
pub fn zone_offsets(zones: &[String], at: jiff::Timestamp) -> HashMap<String, i32> {
    (zones.iter())
        .filter_map(|z| {
            let tz = jiff::tz::TimeZone::get(z).ok()?;
            Some((z.clone(), tz.to_offset(at).seconds()))
        })
        .collect()
}

/// Noon UTC on `now`'s day; the current time when that is no date.
pub fn noon(now: Local) -> jiff::Timestamp {
    let day = jiff::civil::Date::new(now.year as i16, now.month as i8, now.day as i8);
    day.and_then(|d| jiff::tz::Offset::UTC.to_timestamp(d.at(12, 0, 0, 0)))
        .unwrap_or_else(|_| jiff::Timestamp::now())
}

fn zone_page(zones: &[String], system: &System) -> Form {
    let items = zone_items(zones, &HashMap::new());
    let selected = zones.iter().position(|z| *z == system.zone).unwrap_or(0);
    let mid = PANEL.y + PANEL.height / 2;
    Form::new(vec![
        Item::check("auto", 18, 37, &tr!("auto-zone")).checked(system.auto_zone),
        Item::label_at("auto_note", 18, 54, 344, "").under_check(),
        Item::new(
            "zone",
            Rect::new(18, 73, 362, reprisekit::controls::combo::COMBO_H),
            Control::Combo(Combo::with_items(items, selected, ZONE_DROP)),
        )
        .named(tr!("tab-zone")),
        panel_well(),
        Item::aligned(
            "city",
            Rect::new(PANEL.x, mid - 21, PANEL.width, 13),
            "",
            Align::Center,
        )
        .on_window(),
        Item::aligned(
            "region",
            Rect::new(PANEL.x, mid - 6, PANEL.width, 13),
            "",
            Align::Center,
        )
        .on_window(),
        Item::aligned(
            "zone_time",
            Rect::new(PANEL.x, mid + 9, PANEL.width, 13),
            "",
            Align::Center,
        )
        .on_window(),
        // Every zone's rules carry their daylight saving changes, and the
        // clock always follows them: there is nothing to turn off.
        Item::check("dst", 21, 257, &tr!("dst"))
            .checked(true)
            .enabled(false),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::Canvas;
    use reprisekit::theme::TextUnits;

    fn now() -> Local {
        Local {
            year: 2026,
            month: 9,
            day: 24,
            h: 23,
            m: 41,
            s: 24,
        }
    }

    fn system() -> System {
        System {
            zone: "Europe/Budapest".into(),
            ntp: false,
            can_ntp: true,
            ..System::default()
        }
    }

    fn zones() -> Vec<String> {
        ["America/New_York", "Europe/Budapest", "UTC"]
            .map(String::from)
            .to_vec()
    }

    const REGIONAL: &str = "Regional format: English (United States), 9/24/2026";

    fn sheet() -> Sheet {
        Sheet::new(
            &system(),
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        )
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
    fn the_month_and_the_year_are_named_apart() {
        use reprisekit::access::{ROOT, Tree, accesskit::Role};
        let s = sheet();
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let mut tree = Tree::window("", (400, 300));
        s.sheet.pages[TAB_DATE].access(&mut tree, ROOT, &text, theme.fonts.size_px);
        let name = |role| {
            let (_, n) = tree.nodes().find(|(_, n)| n.role() == role).expect("node");
            tree.name_of(n)
        };
        assert_eq!(name(Role::ComboBox), Some(tr!("month")));
        assert_eq!(name(Role::SpinButton), Some(tr!("year")));
    }

    #[test]
    fn the_month_combo_and_the_calendar_name_months_as_the_locale_does() {
        let names: &'static DateNames = Box::leak(Box::new(DateNames {
            months: std::array::from_fn(|m| format!("m{}", m + 1)),
            ..DateNames::english().clone()
        }));
        let s = Sheet::new(&system(), &zones(), now(), 0, names, true, REGIONAL);
        let page = &s.sheet.pages[TAB_DATE];
        let Some(Control::Combo(combo)) = page.item("month").map(|i| &i.control) else {
            panic!("the month combo");
        };
        assert_eq!(combo.text(), "m9");
        let Some(Control::Calendar(cal)) = page.item("cal").map(|i| &i.control) else {
            panic!("the calendar");
        };
        assert_eq!(cal.title(), "m9 2026");
    }

    #[test]
    fn with_the_time_server_on_the_focus_starts_on_its_check_box() {
        let synced = System {
            ntp: true,
            ..system()
        };
        let s = Sheet::new(
            &synced,
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        let page = &s.sheet.pages[TAB_DATE];
        assert_eq!(page.checked("ntp"), Some(true));
        assert_eq!(
            page.focus(),
            page.index_of("ntp"),
            "not on the greyed month"
        );
    }

    /// Both pages fit their text under every interface and text size.
    #[test]
    fn the_pages_fit_their_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut pages: Vec<(String, Form)> = Vec::new();
            for blocked in [
                Blocked::NoGeoclue,
                Blocked::LocationOff,
                Blocked::NotAllowed,
            ] {
                let system = System {
                    auto_blocked: Some(blocked),
                    ..system()
                };
                let mut s = Sheet::new(
                    &system,
                    &zones(),
                    now(),
                    0,
                    DateNames::english(),
                    true,
                    REGIONAL,
                );
                s.shield_apply(false);
                let s = s.sheet;
                pages.extend(s.tabs.labels.into_iter().zip(s.pages));
            }
            pages
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// Writes target/datetime-preview.png (both tabs side by side) for a
    /// visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_sheet() {
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let blocked = System {
            auto_blocked: Some(Blocked::NotAllowed),
            ..system()
        };
        let mut s = Sheet::new(
            &blocked,
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        s.offsets_landed(zone_offsets(&s.zones, s.offsets_at));
        let (w, h) = CLIENT;
        let mut out = Canvas::new(2 * w as u32, h as u32);
        for tab in [TAB_DATE, TAB_ZONE] {
            s.sheet.tabs.open = tab;
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(
                &mut c,
                &text,
                &theme.paint(),
                &s.sheet,
                false,
                theme.fonts.size_px,
            );
            out.blit_canvas(tab as i32 * w, 0, &c);
        }
        reprisekit::raster::write_preview(&out, "datetime-preview.png");
    }

    /// Classic (its default scheme and High Contrast Black), Blue, and Glass light and dark.
    fn looks() -> [(&'static str, reprisekit::theme::Theme); 5] {
        use reprisekit::glass::{Mode, Settings};
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::{theme_for, theme_with};
        use reprisekit::theme::Theme;
        let glass = |mode| {
            let g = Settings {
                mode,
                ..Settings::default()
            };
            theme_with(Interface::Glass, reprisekit::blue::Variant::Blue, false, &g)
        };
        let contrast = Theme {
            colors: reprisekit::schemes::scheme("High Contrast Black").expect("the scheme"),
            ..Theme::default()
        };
        [
            ("classic", theme_for(Interface::Classic)),
            ("classic-contrast", contrast),
            ("blue", theme_for(Interface::Blue)),
            ("glass", glass(Mode::Light)),
            ("glass-dark", glass(Mode::Dark)),
        ]
    }

    #[test]
    fn the_regional_format_line_sits_under_the_time_server_check_in_every_look() {
        use reprisekit::text::TextRenderer;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for (name, theme) in looks() {
            let text = TextRenderer::load(&theme.fonts);
            let s = sheet();
            let (w, h) = CLIENT;
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(
                &mut c,
                &text,
                &theme.paint(),
                &s.sheet,
                false,
                theme.fonts.size_px,
            );
            let page = &s.sheet.pages[TAB_DATE];
            let (ntp, line) = (page.rect("ntp").unwrap(), page.rect("regional").unwrap());
            assert!(line.y > ntp.bottom(), "{name}: under the check box");
            let lay = s.sheet.layout(&text, theme.fonts.size_px);
            assert!(
                line.bottom() <= lay.page.bottom() - 2,
                "{name}: inside the page's bevel"
            );
            let ink = theme.colors.button_text;
            let inked = (line.x..line.right())
                .flat_map(|x| (line.y..line.bottom()).map(move |y| (x, y)))
                .filter(|&(x, y)| reprisekit::pins::inks(c.get(x, y), ink))
                .count();
            assert!(inked > 20, "{name}: the line is drawn");
            got.push((name.to_string(), fnv(&c)));
        }
        reprisekit::pins::check_file(
            &reprisekit::crate_dir!().join("tests/pins/date_tab.txt"),
            &got,
        );
    }

    /// A window up to 24 px shorter than the sheet at 200% (the work area holding it) shows the
    /// regional format line's descenders inside the page: up to 10 px short as it opens, further
    /// short with the page scrolled to its end.
    #[test]
    fn at_200_percent_a_client_cut_a_little_short_keeps_the_regional_lines_ink_on_the_page() {
        use reprisekit::glass::{Mode, Settings, Style};
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::theme_with;
        use reprisekit::text::TextRenderer;
        reprisekit::pins::fonts();
        let onyx = Settings {
            mode: Mode::Dark,
            style: Style::Onyx,
            ..Settings::default()
        };
        let onyx = theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::Blue,
            true,
            &onyx,
        );
        for (name, base) in looks().into_iter().chain([("onyx", onyx)]) {
            let theme = base.with_form_text(200);
            let text = TextRenderer::load(&theme.fonts);
            let px = theme.fonts.size_px;
            for cut in 0..=24 {
                let mut s = sheet();
                s.sheet.drawn_with(&theme.paint());
                s.sheet.fit_tabs(&text, px);
                s.sheet.fit((s.sheet.size.0, CLIENT.1 - cut));
                let (w, h) = s.sheet.client();
                let mut c = Canvas::new(w as u32, h as u32);
                propsheet::draw(&mut c, &text, &theme.paint(), &s.sheet, false, px);
                if cut > 10 {
                    s.sheet.wheel(None, 100);
                }
                let lay = s.sheet.layout(&text, px);
                let line = s.sheet.pages[TAB_DATE].rect("regional").unwrap();
                let ink =
                    text.ink_box(line, "Regional format: magyar (Magyarország)", false, px, 1);
                let inside = s
                    .sheet
                    .page_clip(&text, px)
                    .map_or(lay.page.bottom() - 2, |c| c.bottom());
                assert!(
                    ink.bottom() <= inside,
                    "{name}, {cut} px short: ink to {} on a page to {inside}",
                    ink.bottom()
                );
            }
        }
    }

    /// The zone tab in every look: the panel is filled with the window colour and the city drawn in the
    /// window text colour on it.
    #[test]
    fn the_zone_panel_takes_the_window_colours_in_every_look() {
        use reprisekit::text::TextRenderer;
        reprisekit::pins::fonts();
        let looks = looks();
        let mut got = Vec::new();
        for (name, theme) in looks {
            let text = TextRenderer::load(&theme.fonts);
            let mut s = sheet();
            s.offsets_landed(zone_offsets(&s.zones, s.offsets_at));
            s.sheet.tabs.open = TAB_ZONE;
            let (w, h) = CLIENT;
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(
                &mut c,
                &text,
                &theme.paint(),
                &s.sheet,
                false,
                theme.fonts.size_px,
            );
            let page = &s.sheet.pages[TAB_ZONE];
            let panel = page.rect("panel").expect("the panel");
            let cs = &theme.colors;
            assert_eq!(
                c.get(panel.x + 3, panel.y + 3),
                cs.window.argb(),
                "{name}: the panel is filled with the window colour"
            );
            let city = page.rect("city").expect("the city");
            let inked = (city.x..city.right())
                .flat_map(|x| (city.y..city.bottom()).map(move |y| (x, y)))
                .filter(|&(x, y)| reprisekit::pins::inks(c.get(x, y), cs.window_text))
                .count();
            assert!(
                inked > 20,
                "{name}: the city is drawn in the window text colour"
            );
            got.push((name.to_string(), fnv(&c)));
        }
        reprisekit::pins::check_file(
            &reprisekit::crate_dir!().join("tests/pins/zone_panel.txt"),
            &got,
        );
    }

    use reprisekit::pins::fnv;

    #[test]
    fn a_zone_names_its_city_and_region() {
        assert_eq!(
            place("America/Argentina/Buenos_Aires"),
            ("Buenos Aires".into(), "America, Argentina".into())
        );
        assert_eq!(place("UTC"), ("UTC".into(), String::new()));
    }

    #[test]
    fn typing_a_city_or_a_zone_id_on_the_zone_combo_picks_its_zone() {
        let zones = [
            "Africa/Tripoli",
            "America/New_York",
            "America/North_Dakota/New_Salem",
            "Europe/Amsterdam",
            "Europe/Budapest",
            "Europe/London",
            "Libya",
            "UTC",
        ]
        .map(String::from);
        let system = System {
            zone: "America/New_York".into(),
            ..system()
        };
        let typed = |keys: &[form::Key]| {
            let mut s = Sheet::new(
                &system,
                &zones,
                now(),
                0,
                DateNames::english(),
                true,
                REGIONAL,
            );
            s.sheet.tabs.open = TAB_ZONE;
            let page = s.sheet.open_mut();
            page.focus_id("zone");
            for k in keys {
                page.key(k.clone());
            }
            s.pending_zone()
        };
        let chars = |t: &str| t.chars().map(form::Key::Char).collect::<Vec<_>>();
        assert_eq!(typed(&chars("London")), "Europe/London");
        assert_eq!(typed(&chars("Europe/Lon")), "Europe/London");
        assert_eq!(typed(&chars("n")), "America/North_Dakota/New_Salem");
        assert_eq!(typed(&chars("new york")), "America/New_York");
        assert_eq!(typed(&chars("America/New_York")), "America/New_York");
        let open_list = [
            vec![form::Key::Drop],
            chars("new york"),
            vec![form::Key::Enter],
        ];
        assert_eq!(typed(&open_list.concat()), "America/New_York");
        assert_eq!(typed(&chars("Lib")), "Libya");
    }

    #[test]
    fn the_date_and_time_follow_the_clock_until_edited() {
        let mut s = sheet();
        let later = Local { s: 25, ..now() };
        s.tick(later);
        assert_eq!(s.shown(), later);
        assert!(!s.dirty());
        // Stepping the time's hour is an edit: the clock stops moving it.
        let page = s.sheet.open_mut();
        page.focus_id("time");
        let ev = page.key(form::Key::Up);
        assert_eq!(ev, form::Event::Changed("time"));
        s.event(propsheet::Event::Page(TAB_DATE, ev));
        assert!(s.dirty());
        s.tick(Local { s: 40, ..now() });
        assert_eq!(s.shown().s, 25, "an edited time holds");
        assert_eq!(
            s.change().time.map(|t| t.h),
            Some(12),
            "11 PM stepped to 12 PM"
        );
        assert_eq!(s.change().zone, None);
    }

    #[test]
    fn the_regional_line_follows_the_clock_past_midnight_and_the_picked_day() {
        let mut s = sheet();
        assert_eq!(s.regional_due(), None, "written for the opening day");
        s.tick(Local {
            day: 25,
            h: 0,
            m: 0,
            s: 4,
            ..now()
        });
        assert_eq!(s.regional_due(), Some((2026, 9, 25)));
        s.set_regional((2026, 9, 25), "Regional format: C, 09/25/26");
        assert_eq!(s.regional_due(), None);
        let page = &mut s.sheet.pages[TAB_DATE];
        if let Some(Control::Calendar(cal)) = page.item_mut("cal").map(|i| &mut i.control) {
            cal.day = Some(3);
        }
        s.event(propsheet::Event::Page(
            TAB_DATE,
            form::Event::Changed("cal"),
        ));
        assert_eq!(s.regional_due(), Some((2026, 9, 3)));
        s.set_regional((2026, 9, 3), "Regional format: C, 09/03/26");
        let page = &s.sheet.pages[TAB_DATE];
        assert!(matches!(
            &page.item("regional").unwrap().control,
            Control::Label { text, .. } if text == "Regional format: C, 09/03/26"
        ));
    }

    #[test]
    fn the_month_and_year_move_the_grid() {
        let mut s = sheet();
        let page = &mut s.sheet.pages[TAB_DATE];
        page.set_combo("month", 1);
        s.event(propsheet::Event::Page(
            TAB_DATE,
            form::Event::Changed("month"),
        ));
        assert_eq!((s.shown().month, s.shown().day), (2, 24));
        let page = &mut s.sheet.pages[TAB_DATE];
        if let Some(Control::UpDown(u)) = page.item_mut("year").map(|i| &mut i.control) {
            u.set(2028);
        }
        s.event(propsheet::Event::Page(
            TAB_DATE,
            form::Event::Changed("year"),
        ));
        assert_eq!(s.shown().year, 2028);
        assert_eq!(
            s.change().time.map(|t| (t.year, t.month, t.day)),
            Some((2028, 2, 24))
        );
    }

    #[test]
    fn network_time_greys_the_date_and_time() {
        let mut s = sheet();
        s.sheet.pages[TAB_DATE].set_check("ntp", true);
        s.event(propsheet::Event::Page(
            TAB_DATE,
            form::Event::Changed("ntp"),
        ));
        let page = &s.sheet.pages[TAB_DATE];
        assert!(matches!(&page.item("cal").unwrap().control, Control::Calendar(c) if !c.enabled));
        assert!(matches!(&page.item("time").unwrap().control, Control::Time(t) if !t.enabled));
        assert!(matches!(&page.item("year").unwrap().control, Control::UpDown(u) if !u.enabled));
        assert_eq!(
            s.change(),
            Change {
                ntp: Some(true),
                ..Change::default()
            }
        );
        // A machine with no time server greys the check box itself.
        let s = Sheet::new(
            &System {
                can_ntp: false,
                ..system()
            },
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        assert!(matches!(
            &s.sheet.pages[TAB_DATE].item("ntp").unwrap().control,
            Control::Check { enabled: false, .. }
        ));
    }

    #[test]
    fn a_new_zone_is_applied_and_becomes_the_baseline() {
        let mut s = sheet();
        s.sheet.pages[TAB_ZONE].set_combo("zone", 2);
        s.event(propsheet::Event::Page(
            TAB_ZONE,
            form::Event::Changed("zone"),
        ));
        assert!(matches!(
            &s.sheet.pages[TAB_ZONE].item("city").unwrap().control,
            Control::Label { text, .. } if text == "UTC"
        ));
        let out = s.event(propsheet::Event::Apply);
        assert_eq!(
            out,
            Outcome::Apply(Change {
                zone: Some("UTC".into()),
                ..Change::default()
            })
        );
        s.applied(
            &System {
                zone: "UTC".into(),
                ..system()
            },
            now(),
        );
        assert!(!s.dirty());
        assert_eq!(s.event(propsheet::Event::Ok), Outcome::Close);
    }

    #[test]
    fn apply_is_shielded_for_a_standard_account_unless_only_the_automatic_zone_changes() {
        let shielded = |s: &Sheet| {
            (s.sheet.pages.iter())
                .map(|p| p.item(propsheet::APPLY).expect("Apply").shield)
                .collect::<Vec<_>>()
        };
        let mut s = sheet();
        assert!(shielded(&s).iter().all(|on| !on), "no shield until asked");
        s.shield_apply(false);
        assert!(
            shielded(&s).iter().all(|on| *on),
            "a Standard account's greyed Apply"
        );
        s.sheet.pages[TAB_ZONE].set_check("auto", true);
        s.event(propsheet::Event::Page(
            TAB_ZONE,
            form::Event::Changed("auto"),
        ));
        assert!(s.dirty());
        assert!(
            shielded(&s).iter().all(|on| !on),
            "the automatic zone alone"
        );
        s.sheet.pages[TAB_DATE].set_check("ntp", true);
        s.event(propsheet::Event::Page(
            TAB_DATE,
            form::Event::Changed("ntp"),
        ));
        assert!(shielded(&s).iter().all(|on| *on), "with network time");
        s.shield_apply(true);
        assert!(
            shielded(&s).iter().all(|on| !on),
            "an administrator's Apply"
        );
    }

    #[test]
    fn a_refused_apply_puts_back_what_timedated_reports() {
        let synced = System {
            ntp: true,
            ..system()
        };
        let mut s = Sheet::new(
            &synced,
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        s.sheet.pages[TAB_ZONE].set_combo("zone", 2);
        s.event(propsheet::Event::Page(
            TAB_ZONE,
            form::Event::Changed("zone"),
        ));
        s.sheet.pages[TAB_DATE].set_check("ntp", false);
        s.event(propsheet::Event::Page(
            TAB_DATE,
            form::Event::Changed("ntp"),
        ));
        let page = &mut s.sheet.pages[TAB_DATE];
        page.focus_id("time");
        let ev = page.key(form::Key::Up);
        s.event(propsheet::Event::Page(TAB_DATE, ev));
        assert!(matches!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(Change {
                ntp: Some(false),
                zone: Some(_),
                time: Some(_),
                auto_zone: None,
            })
        ));

        let later = Local { s: 30, ..now() };
        s.refused(&synced, later);
        let page = &s.sheet.pages[TAB_DATE];
        assert_eq!(page.checked("ntp"), Some(true), "network time is still on");
        assert!(matches!(&page.item("time").unwrap().control, Control::Time(t) if !t.enabled));
        assert_eq!(s.shown(), later, "the time follows the clock again");
        assert_eq!(s.pending_zone(), "Europe/Budapest");
        assert!(matches!(
            &s.sheet.pages[TAB_ZONE].item("city").unwrap().control,
            Control::Label { text, .. } if text == "Budapest"
        ));
        assert!(!s.dirty());
        assert!(matches!(
            &page.item(propsheet::APPLY).unwrap().control,
            Control::Button { enabled: false, .. }
        ));
    }

    /// The zone page at 150% text, laid out for a client `h` tall at 100% as the host fits it.
    fn zone_page_at_150(h: i32) -> (Sheet, propsheet::Layout) {
        use reprisekit::text::TextRenderer;
        let theme = reprisekit::theme::Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let u = TextUnits::new(3, 2);
        let mut s = sheet();
        s.sheet.tabs.open = TAB_ZONE;
        s.sheet.drawn_with(&reprisekit::look::Paint {
            text: u,
            ..theme.paint()
        });
        s.sheet.fit_bar_room(h);
        s.sheet.fit((s.sheet.size.0, h));
        let lay = s.sheet.layout(&text, theme.fonts.size_px);
        (s, lay)
    }

    #[test]
    fn the_zone_panel_grows_with_the_text_and_keeps_its_frame() {
        let (s, _) = zone_page_at_150(CLIENT.1);
        let page = &s.sheet.pages[TAB_ZONE];
        assert_eq!(page.item("panel").unwrap().rect, PANEL, "built at 100%");
        let u = TextUnits::new(3, 2);
        let grown = page.rect("panel").unwrap();
        assert_eq!(
            (grown.width, grown.height),
            (u.len(PANEL.width - 4) + 4, u.len(PANEL.height - 4) + 4)
        );
    }

    #[test]
    fn a_short_client_scrolls_the_zone_page_down_only() {
        let (_, lay) = zone_page_at_150(CLIENT.1 - 80);
        assert!(lay.bar.is_some(), "the page scrolls down");
        assert_eq!(lay.hbar, None, "and not sideways");
    }

    #[test]
    fn the_automatic_zone_greys_the_combo_and_is_applied() {
        let mut s = sheet();
        s.sheet.pages[TAB_ZONE].set_combo("zone", 2);
        s.event(propsheet::Event::Page(
            TAB_ZONE,
            form::Event::Changed("zone"),
        ));
        s.sheet.pages[TAB_ZONE].set_check("auto", true);
        s.event(propsheet::Event::Page(
            TAB_ZONE,
            form::Event::Changed("auto"),
        ));
        let page = &s.sheet.pages[TAB_ZONE];
        assert!(matches!(&page.item("zone").unwrap().control, Control::Combo(c) if !c.enabled));
        assert_eq!(
            s.pending_zone(),
            "Europe/Budapest",
            "back to the applied zone"
        );
        assert_eq!(
            s.event(propsheet::Event::Apply),
            Outcome::Apply(Change {
                auto_zone: Some(true),
                ..Change::default()
            })
        );
        let auto = System {
            auto_zone: true,
            ..system()
        };
        s.applied(&auto, now());
        assert!(!s.dirty());
        s.sheet.pages[TAB_ZONE].set_check("auto", false);
        s.event(propsheet::Event::Page(
            TAB_ZONE,
            form::Event::Changed("auto"),
        ));
        assert!(matches!(
            &s.sheet.pages[TAB_ZONE].item("zone").unwrap().control,
            Control::Combo(c) if c.enabled
        ));
        assert_eq!(s.change().auto_zone, Some(false));
    }

    #[test]
    fn a_blocked_automatic_zone_greys_with_a_note_unless_it_is_on() {
        let note = |s: &Sheet| match &s.sheet.pages[TAB_ZONE].item("auto_note").unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => String::new(),
        };
        let enabled = |s: &Sheet| {
            matches!(
                &s.sheet.pages[TAB_ZONE].item("auto").unwrap().control,
                Control::Check { enabled: true, .. }
            )
        };
        let s = sheet();
        assert!(enabled(&s));
        assert_eq!(note(&s), "");
        let blocked = System {
            auto_blocked: Some(Blocked::NotAllowed),
            ..system()
        };
        let s = Sheet::new(
            &blocked,
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        assert!(!enabled(&s));
        assert_eq!(note(&s), "Ask an administrator to allow time zone changes.");
        let on = System {
            auto_zone: true,
            ..blocked
        };
        let s = Sheet::new(
            &on,
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        assert!(
            enabled(&s),
            "an automatic zone that is on can be turned off"
        );
        assert_eq!(
            Blocked::first(false, false, false),
            Some(Blocked::NoGeoclue)
        );
        assert_eq!(
            Blocked::first(true, false, false),
            Some(Blocked::LocationOff)
        );
        assert_eq!(Blocked::first(true, true, true), None);
    }

    #[test]
    fn a_zone_row_gives_its_offset_from_utc() {
        let noon: jiff::Timestamp = "2026-09-24T12:00:00Z".parse().unwrap();
        let zones = [
            "Asia/Kolkata",
            "America/Argentina/Buenos_Aires",
            "Nowhere/Atlantis",
        ]
        .map(String::from);
        assert_eq!(
            zone_rows(&zones, &zone_offsets(&zones, noon)),
            [
                "Asia/Kolkata (UTC+05:30)",
                "America/Argentina/Buenos Aires (UTC-03:00)",
                "Nowhere/Atlantis"
            ]
        );
    }

    #[test]
    fn the_zone_rows_show_bare_names_until_the_offsets_land_and_keep_an_open_list() {
        let rows = |s: &Sheet| match &s.sheet.pages[TAB_ZONE].item("zone").unwrap().control {
            Control::Combo(c) => (
                c.items.iter().map(|i| i.text.clone()).collect(),
                c.selected,
                c.open,
            ),
            _ => panic!("the zone combo"),
        };
        let mut s = sheet();
        let (bare, picked, _): (Vec<String>, _, _) = rows(&s);
        assert!(
            bare.iter().all(|r| !r.contains(" (UTC")),
            "no offsets before they land: {bare:?}"
        );
        if let Some(Control::Combo(c)) = s.sheet.pages[TAB_ZONE]
            .item_mut("zone")
            .map(|i| &mut i.control)
        {
            c.open = Some(1);
        }
        let at: jiff::Timestamp = "2026-09-24T12:00:00Z".parse().unwrap();
        s.offsets_landed(zone_offsets(&zones(), at));
        let (landed, still, open): (Vec<String>, _, _) = rows(&s);
        assert_eq!(landed.len(), bare.len());
        assert!(
            landed.iter().all(|r| r.contains(" (UTC")),
            "every row gives its offset: {landed:?}"
        );
        assert_eq!(
            (still, open),
            (picked, Some(1)),
            "the pick and the open list stay"
        );
    }

    #[test]
    fn a_zone_timedated_adds_gets_its_offset_and_keeps_it_when_the_rest_land() {
        let row =
            |s: &Sheet, zone: &str| match &s.sheet.pages[TAB_ZONE].item("zone").unwrap().control {
                Control::Combo(c) => {
                    let i = s.zones.iter().position(|z| z == zone).expect("listed");
                    c.items[i].text.clone()
                }
                _ => panic!("the zone combo"),
            };
        let mut s = sheet();
        s.zone_moved("Asia/Tokyo");
        assert_eq!(row(&s, "Asia/Tokyo"), "Asia/Tokyo (UTC+09:00)");
        let at = s.offsets_wanted().1;
        s.offsets_landed(zone_offsets(&zones(), at));
        assert_eq!(
            row(&s, "Asia/Tokyo"),
            "Asia/Tokyo (UTC+09:00)",
            "offsets landing after the move keep the added zone's"
        );
    }

    #[test]
    fn the_offsets_wanted_cover_a_zone_timedated_did_not_list() {
        let s = Sheet::new(
            &System {
                zone: "Etc/GMT+5".into(),
                ..system()
            },
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        let (wanted, at) = s.offsets_wanted();
        assert!(wanted.iter().any(|z| z == "Etc/GMT+5"), "{wanted:?}");
        assert_eq!(at, noon(now()));
    }

    #[test]
    fn a_zone_timedated_did_not_list_is_still_in_the_combo() {
        let s = Sheet::new(
            &System {
                zone: "Etc/GMT+5".into(),
                ..system()
            },
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        assert_eq!(s.pending_zone(), "Etc/GMT+5");
        assert!(!s.dirty());
    }

    #[test]
    fn a_zone_the_compositor_sets_shows_in_the_greyed_combo() {
        let auto = System {
            auto_zone: true,
            ..system()
        };
        let mut s = Sheet::new(
            &auto,
            &zones(),
            now(),
            0,
            DateNames::english(),
            true,
            REGIONAL,
        );
        s.zone_moved("America/New_York");
        assert_eq!(s.pending_zone(), "America/New_York");
        assert_eq!(s.change(), Change::default(), "nothing to apply");
        s.zone_moved("Asia/Tokyo");
        assert_eq!(
            s.pending_zone(),
            "Asia/Tokyo",
            "a zone the list lacked joins it"
        );
        assert_eq!(
            s.zones,
            ["America/New_York", "Asia/Tokyo", "Europe/Budapest", "UTC"]
        );
        assert_eq!(s.sheet.pages[TAB_ZONE].combo_selected("zone"), Some(1));
        let city = |s: &Sheet| match &s.sheet.pages[TAB_ZONE].item("city").unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => String::new(),
        };
        assert_eq!(city(&s), "Tokyo");
        s.sheet.pages[TAB_ZONE].set_check("auto", false);
        s.event(propsheet::Event::Page(
            TAB_ZONE,
            form::Event::Changed("auto"),
        ));
        assert_eq!(
            s.pending_zone(),
            "Asia/Tokyo",
            "turned off, it keeps the moved zone"
        );
        assert_eq!(
            s.change(),
            Change {
                auto_zone: Some(false),
                ..Change::default()
            },
            "the moved zone is the baseline"
        );
    }

    #[test]
    fn a_zone_the_user_picked_stays_when_timedated_moves() {
        let mut s = sheet();
        s.sheet.pages[TAB_ZONE].set_combo("zone", 2);
        s.zone_moved("America/New_York");
        assert_eq!(s.pending_zone(), "UTC");
        assert_eq!(s.change().zone.as_deref(), Some("UTC"));
        let mut s = sheet();
        s.zone_moved("America/New_York");
        assert_eq!(
            s.pending_zone(),
            "America/New_York",
            "an untouched combo follows"
        );
        assert!(!s.dirty());
    }
}
