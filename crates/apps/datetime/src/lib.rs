//! Date and Time Properties: the sheet behind a double click on the
//! taskbar clock. It reads and sets the clock, the time zone and network
//! time through systemd-timedated; polkit asks for a password when
//! needed. The sheet's date and time tick with the clock until edited.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("datetime");

mod sheet;
mod timedate;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use repriseapp::keys::sheet_input;
use repriseapp::oneshot::{self, NoticeBox};
use repriseapp::{App, Child, Ctx, Event, Reply, WinId};
use reprisekit::access::Tree;
use reprisekit::controls::propsheet;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;

use sheet::{Local, Outcome, Sheet, System};

/// What an Apply left: the settings, or why it stopped with the settings read back after it,
/// which may be half changed (None when they could not be read).
type Applied = Result<System, (timedate::Failure, Option<System>)>;

/// An Apply under way on the worker thread.
struct Applying {
    result: Receiver<Applied>,
    then: Then,
}

/// What the sheet does once the Apply under way lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    /// Stays up: Apply started it.
    Stay,
    /// OK: closes when the Apply succeeds, stays with the error when it fails.
    Close,
    /// Cancel or the close box: closes unless there is a failure to tell.
    Leave,
}

#[derive(Default)]
struct DateTimeApp {
    sheet: Option<Sheet>,
    system: System,
    zones: Vec<String>,
    applying: Option<Applying>,
    /// timedated's zone each time it changes.
    zones_moved: Option<Receiver<String>>,
    /// The zone combo's offsets from UTC, worked out on a worker thread from when the sheet is built.
    offsets: Option<Receiver<HashMap<String, i32>>>,
    waker: Option<repriseapp::Waker>,
    error: NoticeBox,
    /// The error box's icon, fetched in an event at each new icon scale: it is raised without a
    /// `Ctx`.
    error_icon: Option<Canvas>,
    icons_scale: i32,
    /// The renderer and forms theme the box is sized with: `children` has no
    /// `Ctx`, so they are kept from `start` and the last event.
    dialog_text: Option<Rc<TextRenderer>>,
    forms: Theme,
    /// The client size last asked for the main window.
    asked: (i32, i32),
    quit: bool,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn now() -> Local {
    reprisefs::locale::refresh_zone();
    let tm = reprisefs::locale::localtime(now_secs());
    Local {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        h: tm.tm_hour as u32,
        m: tm.tm_min as u32,
        s: tm.tm_sec.min(59) as u32,
    }
}

/// The line naming `locale` the way Region and Language does, with `example`, a date written in it.
fn regional_format(locale: &str, example: &str) -> String {
    let c = locale == "POSIX" || locale.split('.').next() == Some("C");
    let name = match c {
        true => tr!("locale-c"),
        false => reprisefs::region::name(locale),
    };
    tr!("regional-format", locale = name, example = example)
}

/// [`regional_format`] for `locale` with `day` as its example.
fn regional_line(locale: &str, (year, month, day): sheet::Day) -> String {
    let noon = reprisefs::locale::mktime(year, month as i32, day as i32, 12, 0, 0);
    let tm = reprisefs::locale::localtime(noon);
    regional_format(locale, &reprisefs::locale::short_date(&tm))
}

/// The lines the host writes into the sheet: the time in the zone shown, and the regional
/// format line once the date shown moved to another day.
fn write_lines(s: &mut Sheet) {
    s.set_zone_time(&zone_time(&s.pending_zone(), jiff::Timestamp::now()));
    if let Some(day) = s.regional_due() {
        s.set_regional(day, &regional_line(&reprisefs::locale::time_locale(), day));
    }
}

/// The zone panel's line for `zone` at `now`: the time there and its offset from UTC; empty when
/// the zone does not load.
fn zone_time(zone: &str, now: jiff::Timestamp) -> String {
    let Ok(tz) = jiff::tz::TimeZone::get(zone) else {
        return String::new();
    };
    let there = tz.to_datetime(now);
    let mut tm = reprisefs::locale::localtime(now.as_second());
    tm.tm_hour = i32::from(there.hour());
    tm.tm_min = i32::from(there.minute());
    tr!(
        "zone-time",
        time = reprisefs::locale::short_time(&tm),
        offset = utc_offset(tz.to_offset(now).seconds())
    )
}

/// `secs` east of UTC as "+05:30".
fn utc_offset(secs: i32) -> String {
    let sign = if secs < 0 { '-' } else { '+' };
    let min = secs.unsigned_abs() / 60;
    format!("{sign}{:02}:{:02}", min / 60, min % 60)
}

/// The offsets of `zones` at `at` ([`sheet::zone_offsets`]), worked out on a worker thread,
/// which wakes the program when they are there.
fn work_out_offsets(
    zones: &[String],
    at: jiff::Timestamp,
    waker: repriseapp::Waker,
) -> Receiver<HashMap<String, i32>> {
    let zones = zones.to_vec();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(sheet::zone_offsets(&zones, at));
        waker.wake();
    });
    rx
}

fn start_ticker(waker: repriseapp::Waker) {
    std::thread::spawn(move || {
        loop {
            let into = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            std::thread::sleep(Duration::from_nanos(u64::from(1_000_000_000 - into)));
            waker.wake();
        }
    });
}

impl DateTimeApp {
    fn ensure(&mut self) -> &mut Sheet {
        if self.sheet.is_none() {
            let now = now();
            let regional = regional_line(
                &reprisefs::locale::time_locale(),
                (now.year, now.month, now.day),
            );
            let mut s = Sheet::new(
                &self.system,
                &self.zones,
                now,
                reprisefs::locale::first_weekday(),
                reprisefs::locale::date_names(),
                reprisefs::locale::is_12h(),
                &regional,
            );
            s.shield_apply(reprisebus::polkit::is_admin());
            if let Some(waker) = &self.waker {
                let (zones, at) = s.offsets_wanted();
                self.offsets = Some(work_out_offsets(zones, at, waker.clone()));
            }
            self.sheet = Some(s);
        }
        self.sheet.as_mut().expect("the sheet is built")
    }

    /// Starts `change`, or while an Apply is under way, has an OK or Cancel wait for it.
    fn apply(&mut self, change: sheet::Change, then: Then) {
        if let Some(a) = &mut self.applying {
            if then != Then::Stay {
                a.then = then;
            }
            return;
        }
        let (tx, rx) = channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let left = || timedate::read().ok().map(|(system, _)| system);
            let _ = tx.send(timedate::apply(&change).map_err(|e| (e, left())));
            if let Some(w) = waker {
                w.wake();
            }
        });
        self.applying = Some(Applying { result: rx, then });
    }

    /// Cancel or the close box: the program quits, after the Apply under way lands.
    fn close(&mut self) -> Reply {
        match &mut self.applying {
            Some(a) => {
                a.then = Then::Leave;
                Reply::none()
            }
            None => Reply {
                quit: true,
                ..Reply::none()
            },
        }
    }

    fn wake(&mut self) -> Reply {
        if let Some(s) = &mut self.sheet
            && let Some(offsets) = self.offsets.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            s.offsets_landed(offsets);
            self.offsets = None;
        }
        if let Some(a) = &self.applying
            && let Ok(result) = a.result.try_recv()
        {
            let then = a.then;
            self.applying = None;
            match result {
                Ok(system) => {
                    self.system = system;
                    let t = now();
                    if let Some(s) = &mut self.sheet {
                        s.applied(&self.system, t);
                    }
                    if then != Then::Stay {
                        self.quit = true;
                    }
                }
                Err((failure, left)) => {
                    if let Some(system) = left {
                        self.system = system;
                    }
                    if let Some(s) = &mut self.sheet {
                        s.unapplied(&self.system);
                    }
                    match failure.message() {
                        Some(text) => {
                            let icon = self.error_icon.clone();
                            self.error.show(&tr!("title"), text, icon)
                        }
                        None if then == Then::Leave => self.quit = true,
                        None => {}
                    }
                }
            }
        }
        if let Some(zone) = self
            .zones_moved
            .as_ref()
            .and_then(|rx| rx.try_iter().last())
            && zone != self.system.zone
        {
            self.system.zone = zone;
            if let Some(s) = &mut self.sheet {
                s.zone_moved(&self.system.zone);
            }
        }
        if let Some(s) = &mut self.sheet {
            s.tick(now());
            write_lines(s);
        }
        Reply {
            redraw: true,
            quit: self.quit,
            ..Reply::none()
        }
    }
}

impl App for DateTimeApp {
    fn title(&self) -> String {
        tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.datetime".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        sheet::CLIENT
    }

    fn children(&self) -> Vec<Child> {
        (self.dialog_text.as_ref())
            .and_then(|text| self.error.child(text, &self.forms))
            .into_iter()
            .collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.dialog_text = Some(repriseapp::start_text());
        self.asked = sheet::CLIENT;
        match timedate::read() {
            Ok((system, zones)) => {
                self.system = system;
                self.zones = zones;
            }
            Err(e) => {
                // Without timedated the sheet still shows the clock; an
                // Apply reports the missing service.
                log::error!("timedated does not answer: {e}");
                self.system.zone = std::fs::read_link("/etc/localtime")
                    .ok()
                    .and_then(|p| {
                        let s = p.to_string_lossy().into_owned();
                        s.split_once("zoneinfo/").map(|(_, z)| z.to_string())
                    })
                    .unwrap_or_else(|| "UTC".into());
                self.system.auto_zone = repriseconf::current().auto_time_zone;
            }
        }
        start_ticker(waker.clone());
        let (tx, rx) = channel();
        timedate::follow_zone(tx, waker.clone());
        self.zones_moved = Some(rx);
        self.waker = Some(waker);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dialog_text = Some(ctx.text.clone());
        self.forms = ctx.forms();
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.error_icon = Some(ctx.box_icon(repriseapp::ERROR_ICON));
        }
        let mut reply = self.dispatch(win, ev, ctx);
        let wide = self.sheet.as_ref().map_or(0, |s| s.sheet.bar_room());
        let size = self
            .forms
            .text
            .size((sheet::CLIENT.0 + wide, sheet::CLIENT.1));
        reply.ask_size(&mut self.asked, size);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = Some(ctx.text.clone());
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.draw(c, &forms, &ctx.text);
            return;
        }
        let s = self.ensure();
        write_lines(s);
        c.fill_rect(c.bounds(), forms.colors.button_face);
        propsheet::draw(
            c,
            &ctx.text,
            &Paint {
                s: 1,
                ..forms.paint()
            },
            &s.sheet,
            true,
            forms.fonts.size_px,
        );
    }
}

impl repriseapp::Extended for DateTimeApp {
    fn fixed(&self) -> bool {
        true
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let s = self.sheet.as_mut().filter(|_| !self.error.owns(win))?;
        Some(repriseapp::ReaderForm::Sheet(&mut s.sheet))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.access(tree, &ctx.text, &forms);
        } else if let Some(s) = &self.sheet {
            oneshot::access_sheet(&s.sheet, tree, &ctx.text, forms.fonts.size_px);
        }
    }
}

impl DateTimeApp {
    fn dispatch(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::Wake) {
            return self.wake();
        }
        if self.error.owns(win) {
            let Some(text) = &self.dialog_text else {
                return Reply::none();
            };
            return self.error.event(win, &ev, text, &self.forms);
        }
        if matches!(ev, Event::CloseRequest) {
            return self.close();
        }
        let s = self.ensure();
        write_lines(s);
        let Some(ev) = sheet_input(&mut s.sheet, &ev, ctx) else {
            return Reply::none();
        };
        let outcome = s.event(ev);
        self.answer(outcome)
    }

    fn answer(&mut self, outcome: Outcome) -> Reply {
        match outcome {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Apply(change) => {
                self.apply(change, Then::Stay);
                Reply::redraw()
            }
            Outcome::ApplyAndClose(change) => {
                self.apply(change, Then::Close);
                Reply::redraw()
            }
            Outcome::Close => self.close(),
        }
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(_args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    repriseapp::run(Box::new(DateTimeApp::default())).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Sender;

    use repriseapp::MAIN;
    use reprisekit::controls::form;
    use sheet::{TAB_DATE, TAB_ZONE};

    fn test_ctx() -> Ctx {
        let theme = Theme::default();
        let text = std::rc::Rc::new(TextRenderer::load(&theme.fonts));
        Ctx::new(
            theme,
            text,
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::Waker::noop(),
        )
        .with_size(sheet::CLIENT)
    }

    /// The app with an Apply under way, as Apply leaves it, and the sender its result lands on.
    fn applying() -> (DateTimeApp, Sender<Applied>) {
        applying_on(DateTimeApp::default(), |_| {})
    }

    /// [`applying`] on `app`, its sheet picked over by `pick`.
    fn applying_on(
        mut app: DateTimeApp,
        pick: impl FnOnce(&mut Sheet),
    ) -> (DateTimeApp, Sender<Applied>) {
        pick(app.ensure());
        let (tx, rx) = channel();
        app.applying = Some(Applying {
            result: rx,
            then: Then::Stay,
        });
        (app, tx)
    }

    #[test]
    fn the_regional_format_names_the_locale_in_its_own_language() {
        assert_eq!(
            regional_format("xx_NOPE.UTF-8", "9/24/2026"),
            "Regional format: xx_NOPE.UTF-8, 9/24/2026"
        );
        for c in ["C", "C.UTF-8", "C.utf8", "POSIX"] {
            assert_eq!(
                regional_format(c, "09/24/26"),
                "Regional format: C, 09/24/26",
                "{c}"
            );
        }
        if reprisefs::region::loads("hu_HU.UTF-8") {
            assert_eq!(
                regional_format("hu_HU.UTF-8", "2026. 09. 24."),
                "Regional format: magyar (Magyarország), 2026. 09. 24."
            );
        }
        if reprisefs::region::loads("en_US.UTF-8") {
            assert_eq!(
                regional_format("en_US.UTF-8", "9/24/2026"),
                "Regional format: English (United States), 9/24/2026"
            );
        }
    }

    #[test]
    fn the_regional_line_writes_the_day_it_is_given() {
        let mut feb1 = reprisefs::locale::localtime(0);
        (feb1.tm_year, feb1.tm_mon, feb1.tm_mday) = (127, 1, 1);
        let written = reprisefs::locale::short_date(&feb1);
        assert_eq!(
            regional_line("C", (2027, 2, 1)),
            format!("Regional format: C, {written}")
        );
        assert_ne!(
            regional_line("C", (2027, 2, 2)),
            regional_line("C", (2027, 2, 1))
        );
    }

    #[test]
    fn the_zone_panel_gives_the_time_there_and_its_offset() {
        assert_eq!(utc_offset(0), "+00:00");
        assert_eq!(utc_offset(19_800), "+05:30");
        assert_eq!(utc_offset(-12_600), "-03:30");
        let noon: jiff::Timestamp = "2026-09-24T12:00:00Z".parse().unwrap();
        let line = zone_time("Asia/Kolkata", noon);
        assert!(line.ends_with("(UTC+05:30)"), "{line}");
        assert!(line.contains(":30"), "half past in Kolkata: {line}");
        assert!(zone_time("America/New_York", noon).ends_with("(UTC-04:00)"));
        assert_eq!(zone_time("Nowhere/Atlantis", noon), "");
    }

    fn ok() -> Outcome {
        Outcome::ApplyAndClose(sheet::Change {
            ntp: Some(true),
            ..Default::default()
        })
    }

    #[test]
    fn ok_pressed_while_an_apply_waits_closes_when_it_succeeds() {
        let (mut app, tx) = applying();
        assert!(!app.answer(ok()).quit);
        tx.send(Ok(System::default())).unwrap();
        assert!(app.wake().quit);
    }

    #[test]
    fn ok_pressed_while_an_apply_waits_stays_with_the_error_when_it_fails() {
        let (mut app, tx) = applying();
        let _ = app.answer(ok());
        tx.send(Err((timedate::Failure::Text("no timedated".into()), None)))
            .unwrap();
        assert!(!app.wake().quit);
        assert!(app.error.is_shown());
    }

    const ZONES: [&str; 3] = ["Asia/Tokyo", "Europe/Budapest", "Europe/London"];

    fn budapest(ntp: bool) -> System {
        System {
            zone: "Europe/Budapest".into(),
            ntp,
            can_ntp: true,
            ..System::default()
        }
    }

    fn on(system: System) -> DateTimeApp {
        DateTimeApp {
            system,
            zones: ZONES.map(String::from).to_vec(),
            ..DateTimeApp::default()
        }
    }

    fn changed(s: &mut Sheet, tab: usize, id: &'static str) {
        s.event(propsheet::Event::Page(tab, form::Event::Changed(id)));
    }

    fn pick_tokyo(s: &mut Sheet) {
        s.sheet.pages[TAB_ZONE].set_combo("zone", 0);
        changed(s, TAB_ZONE, "zone");
    }

    fn untick_ntp(s: &mut Sheet) {
        s.sheet.pages[TAB_DATE].set_check("ntp", false);
        changed(s, TAB_DATE, "ntp");
    }

    #[test]
    fn a_dismissed_prompt_keeps_every_pick_to_apply() {
        let (mut app, tx) = applying_on(on(budapest(true)), |s| {
            pick_tokyo(s);
            untick_ntp(s);
            let page = &mut s.sheet.pages[TAB_DATE];
            page.focus_id("time");
            let ev = page.key(form::Key::Up);
            s.event(propsheet::Event::Page(TAB_DATE, ev));
        });
        let picked = app.ensure().change();
        assert_eq!(picked.zone.as_deref(), Some("Asia/Tokyo"));
        assert_eq!(picked.ntp, Some(false));
        assert!(picked.time.is_some());
        let _ = app.answer(Outcome::Apply(picked.clone()));
        tx.send(Err((timedate::Failure::Dismissed, Some(budapest(true)))))
            .unwrap();
        assert!(!app.wake().quit);
        assert!(!app.error.is_shown(), "a dismissal tells nothing");
        let s = app.ensure();
        assert_eq!(s.change(), picked, "the zone, the box and the time stay");
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::ApplyAndClose(picked)
        );
    }

    #[test]
    fn a_stopped_apply_takes_up_changes_made_elsewhere_to_what_was_not_picked() {
        let stops = [
            timedate::Failure::Dismissed,
            timedate::Failure::TimedOut,
            timedate::Failure::Denied("no".into()),
            timedate::Failure::Text("no timedated".into()),
        ];
        for stop in stops {
            let (mut app, tx) = applying_on(on(budapest(true)), pick_tokyo);
            tx.send(Err((stop, Some(budapest(false))))).unwrap();
            let _ = app.wake();
            let s = app.ensure();
            assert_eq!(s.sheet.pages[TAB_DATE].checked("ntp"), Some(false));
            assert_eq!(
                s.change(),
                sheet::Change {
                    zone: Some("Asia/Tokyo".into()),
                    ..Default::default()
                },
                "network time turned off elsewhere is no pick"
            );
        }

        let (mut app, tx) = applying_on(on(budapest(true)), untick_ntp);
        let outside = System {
            zone: "Europe/London".into(),
            auto_zone: true,
            ..budapest(true)
        };
        tx.send(Err((timedate::Failure::Dismissed, Some(outside))))
            .unwrap();
        let _ = app.wake();
        let s = app.ensure();
        assert_eq!(s.pending_zone(), "Europe/London");
        assert_eq!(s.sheet.pages[TAB_ZONE].checked("auto"), Some(true));
        assert_eq!(
            s.change(),
            sheet::Change {
                ntp: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_failed_apply_box_wears_the_error_icon() {
        let (mut app, tx) = applying();
        app.event(MAIN, Event::Focus(true), &mut test_ctx());
        let error = reprisekit::art::standin::draw(&["dialog-error"], 32, 1);
        tx.send(Err((timedate::Failure::Text("no timedated".into()), None)))
            .unwrap();
        let _ = app.wake();
        assert_eq!(
            app.error.shown().and_then(|b| b.fields.icon.clone()),
            Some(error)
        );
    }

    #[test]
    fn a_close_while_an_apply_waits_keeps_the_program_until_the_result() {
        let mut ctx = test_ctx();
        let (mut app, tx) = applying();
        assert!(!app.event(MAIN, Event::CloseRequest, &mut ctx).quit);
        assert!(!app.wake().quit, "nothing landed yet");
        tx.send(Err((timedate::Failure::Text("no timedated".into()), None)))
            .unwrap();
        assert!(!app.wake().quit, "a failure is told");
        assert!(app.error.is_shown());

        let (mut app, tx) = applying();
        let _ = app.answer(Outcome::Close);
        tx.send(Ok(System::default())).unwrap();
        assert!(app.wake().quit);
    }
}
