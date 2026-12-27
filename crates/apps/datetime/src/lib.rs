//! Date and Time Properties: sets the clock, zone and network time through systemd-timedated.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("datetime");

mod sheet;
mod timedate;

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use repriseapp::keys::sheet_input;
use repriseapp::listjob::{OPEN_WAIT, StopOnDrop, landed, thread};
use repriseapp::oneshot::{self, NoticeBox};
use repriseapp::{App, Child, Ctx, Event, Reply, WinId};
use reprisebus::polkit::Told;
use reprisekit::access::Tree;
use reprisekit::raster::Canvas;
use reprisekit::tr;

use sheet::{Local, Outcome, Sheet, System};

/// The settings read back after an Apply; a failed one may leave them half changed, or unread.
type Applied = Result<System, (Option<Told>, Option<System>)>;

/// timedated's settings and zones; None when it does not answer.
type Settings = Option<(System, Vec<String>)>;

/// For each call of the read back after a failed Apply, which a close of the window waits for.
const REREAD_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Then {
    /// Stays up: Apply started it.
    #[default]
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
    /// The start's read, while the window opened without it.
    reading: Option<Receiver<Settings>>,
    applying: Option<Receiver<Applied>>,
    /// Once the Apply under way lands.
    then: Then,
    /// timedated's zone each time it changes.
    zones_moved: Option<Receiver<String>>,
    /// Each zone's offset from UTC, from a worker thread; None until the Time Zone page opens.
    offsets: Option<Receiver<HashMap<String, i32>>>,
    waker: Option<repriseapp::Waker>,
    /// None while nothing of the window shows.
    ticker: Option<StopOnDrop>,
    error: NoticeBox,
    quit: bool,
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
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

/// Names `locale` as Region and Language does; `example` is a date written in it.
fn regional_format(locale: &str, example: &str) -> String {
    let c = locale == "POSIX" || locale.split('.').next() == Some("C");
    let name = match c {
        true => tr!("locale-c"),
        false => reprisefs::region::name(locale),
    };
    tr!("regional-format", locale = name, example = example)
}

fn regional_line(locale: &str, (year, month, day): sheet::Day) -> String {
    let noon = reprisefs::locale::mktime(year, month as i32, day as i32, 12, 0, 0);
    let tm = reprisefs::locale::localtime(noon);
    regional_format(locale, &reprisefs::locale::short_date(&tm))
}

/// The time in the zone shown, and the regional line once the date moved to another day.
fn write_lines(s: &mut Sheet) {
    s.set_zone_time(&zone_time(&s.pending_zone(), jiff::Timestamp::now()));
    if let Some(day) = s.regional_due() {
        s.set_regional(day, &regional_line(&reprisefs::locale::time_locale(), day));
    }
}

/// The time in `zone` and its offset from UTC; empty when it does not load.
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

fn work_out_offsets(
    zones: &[String],
    at: jiff::Timestamp,
    waker: &repriseapp::Waker,
) -> Receiver<HashMap<String, i32>> {
    let zones = zones.to_vec();
    thread("datetime-zones", Some(waker), move || sheet::zone_offsets(&zones, at))
}

/// Wakes the loop as each second begins, until it is dropped.
fn start_ticker(waker: repriseapp::Waker) -> StopOnDrop {
    let stop = StopOnDrop::default();
    let stopped = stop.flag();
    std::thread::spawn(move || {
        loop {
            let into = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
            std::thread::sleep(Duration::from_nanos(u64::from(1_000_000_000 - into)));
            if stopped.load(Ordering::Acquire) {
                return;
            }
            waker.wake();
        }
    });
    stop
}

impl DateTimeApp {
    fn ensure(&mut self) -> &mut Sheet {
        if self.sheet.is_none() {
            let now = now();
            let regional =
                regional_line(&reprisefs::locale::time_locale(), (now.year, now.month, now.day));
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
            self.sheet = Some(s);
        }
        self.sheet.as_mut().expect("the sheet is built")
    }

    /// Past [`OPEN_WAIT`] the sheet shows the clock and the zone of `/etc/localtime` until the
    /// settings land, or for good without timedated: an Apply then says that it is missing.
    fn read(&mut self, settings: Receiver<Settings>) {
        if let Ok(Some((system, zones))) = settings.recv_timeout(OPEN_WAIT) {
            (self.system, self.zones) = (system, zones);
            return;
        }
        self.reading = Some(settings);
        self.system.zone = std::fs::read_link("/etc/localtime")
            .ok()
            .and_then(|p| {
                let s = p.to_string_lossy().into_owned();
                s.split_once("zoneinfo/").map(|(_, z)| z.to_string())
            })
            .unwrap_or_else(|| "UTC".into());
        self.system.auto_zone = repriseconf::current().auto_time_zone;
    }

    /// Starts `change`, or while an Apply is under way, has an OK or Cancel wait for it.
    fn apply(&mut self, change: sheet::Change, then: Then) -> Reply {
        if self.applying.is_some() {
            if then != Then::Stay {
                self.then = then;
            }
            return Reply::redraw();
        }
        self.then = then;
        self.applying = Some(thread("datetime-apply", self.waker.as_ref(), move || {
            let left = || timedate::read(Some(REREAD_TIMEOUT)).ok().map(|(system, _)| system);
            timedate::apply(&change).map_err(|e| (e, left()))
        }));
        Reply::redraw()
    }

    /// Quits, after the Apply under way lands.
    fn close(&mut self) -> Reply {
        if self.applying.is_none() {
            return Reply::quit();
        }
        self.then = Then::Leave;
        Reply::none()
    }

    fn wake(&mut self) -> Reply {
        if let Some(s) = &mut self.sheet
            && let Some(offsets) = self.offsets.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            s.offsets_landed(offsets);
        }
        if let Some(Some((system, zones))) = landed(&mut self.reading, || None) {
            (self.system, self.zones) = (system, zones);
            if let Some(s) = &mut self.sheet {
                s.read_late(&self.system, &self.zones);
                self.offsets = None;
            }
        }
        if let Some(result) = landed(&mut self.applying, || Err((None, None))) {
            let then = self.then;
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
                    match timedate::message(failure) {
                        Some(text) => {
                            let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
                            self.error.show(&tr!("title"), text, icon)
                        }
                        None if then == Then::Leave => self.quit = true,
                        None => {}
                    }
                }
            }
        }
        if let Some(zone) = self.zones_moved.as_ref().and_then(|rx| rx.try_iter().last())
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
        Reply { redraw: true, quit: self.quit, ..Reply::none() }
    }
}

impl App for DateTimeApp {
    fn title(&self) -> String {
        tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.datetime".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        let wide = self.sheet.as_ref().map_or(0, |s| s.sheet.bar_room());
        ctx.form_units().size((sheet::CLIENT.0 + wide, sheet::CLIENT.1))
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        self.error.child(ctx).into_iter().collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.read(thread("datetime-read", Some(&waker), || {
            timedate::read(None).inspect_err(|e| log::error!("timedated does not answer: {e}")).ok()
        }));
        self.ticker = Some(start_ticker(waker.clone()));
        let (tx, rx) = channel();
        timedate::follow_zone(tx, waker.clone());
        self.zones_moved = Some(rx);
        self.waker = Some(waker);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::Wake) {
            return self.wake();
        }
        if let (repriseapp::MAIN, Event::Suspended(on)) = (win, &ev) {
            self.ticker = self.waker.clone().filter(|_| !on).map(start_ticker);
            return if *on { Reply::none() } else { self.wake() };
        }
        if self.error.owns(win) {
            return self.error.event(win, &ev, &ctx.text, &ctx.forms());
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
        if self.offsets.is_none()
            && let Some(waker) = &self.waker
            && let Some(s) = self.sheet.as_ref().filter(|s| s.sheet.tabs.open == sheet::TAB_ZONE)
        {
            let (zones, at) = s.offsets_wanted();
            self.offsets = Some(work_out_offsets(zones, at, waker));
        }
        self.answer(outcome)
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if self.error.owns(win) {
            self.error.draw(c, &ctx.forms(), &ctx.text);
            return;
        }
        let s = self.ensure();
        write_lines(s);
        oneshot::draw_sheet(c, &s.sheet, ctx);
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
        if self.error.owns(win) {
            self.error.access(tree, &ctx.text, &ctx.forms());
        } else {
            repriseapp::access_form_of(self, win, tree, ctx);
        }
    }
}

impl DateTimeApp {
    fn answer(&mut self, outcome: Outcome) -> Reply {
        match outcome {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Apply(change) => self.apply(change, Then::Stay),
            Outcome::ApplyAndClose(change) => self.apply(change, Then::Close),
            Outcome::Close => self.close(),
        }
    }
}

pub fn main(_args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    repriseapp::run(Box::new(DateTimeApp::default())).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::controls::propsheet;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;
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
            repriseapp::waker(),
        )
        .with_size(sheet::CLIENT)
    }

    /// The app with an Apply under way, as Apply leaves it, and the sender its result lands on.
    fn applying() -> (DateTimeApp, Sender<Applied>) {
        applying_on(DateTimeApp::default(), |_| {})
    }

    fn applying_on(
        mut app: DateTimeApp,
        pick: impl FnOnce(&mut Sheet),
    ) -> (DateTimeApp, Sender<Applied>) {
        pick(app.ensure());
        let (tx, rx) = channel();
        app.applying = Some(rx);
        (app, tx)
    }

    #[test]
    fn the_regional_format_names_the_locale_in_its_own_language() {
        assert_eq!(
            regional_format("xx_NOPE.UTF-8", "9/24/2026"),
            "Regional format: xx_NOPE.UTF-8, 9/24/2026"
        );
        for c in ["C", "C.UTF-8", "C.utf8", "POSIX"] {
            assert_eq!(regional_format(c, "09/24/26"), "Regional format: C, 09/24/26", "{c}");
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
        assert_eq!(regional_line("C", (2027, 2, 1)), format!("Regional format: C, {written}"));
        assert_ne!(regional_line("C", (2027, 2, 2)), regional_line("C", (2027, 2, 1)));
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
        Outcome::ApplyAndClose(sheet::Change { ntp: Some(true), ..Default::default() })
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
        app.event(MAIN, Event::Focus(true), &mut test_ctx());
        let _ = app.answer(ok());
        tx.send(Err((Some(Told::Text("no timedated".into())), None))).unwrap();
        assert!(!app.wake().quit);
        let icon = reprisekit::art::standin::draw(&["dialog-error"], 32, 1);
        assert_eq!(app.error.shown().map(|b| b.fields.icon.clone()), Some(Some(icon)));
    }

    const ZONES: [&str; 3] = ["Asia/Tokyo", "Europe/Budapest", "Europe/London"];

    fn budapest(ntp: bool) -> System {
        System { zone: "Europe/Budapest".into(), ntp, can_ntp: true, ..System::default() }
    }

    fn on(system: System) -> DateTimeApp {
        DateTimeApp { system, zones: ZONES.map(String::from).to_vec(), ..DateTimeApp::default() }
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
    fn a_window_opened_before_timedated_answers_takes_the_answer_around_what_was_picked() {
        let (tx, rx) = channel();
        let mut app = DateTimeApp::default();
        app.read(rx);
        let ctx = test_ctx();
        app.draw(MAIN, &mut Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32), &ctx);
        let s = app.ensure();
        let page = &mut s.sheet.pages[TAB_DATE];
        assert!(!page.can_focus("ntp"), "greyed until the answer");
        page.focus_id("time");
        let ev = page.key(form::Key::Up);
        s.event(propsheet::Event::Page(TAB_DATE, ev));
        let picked = s.change();
        assert!(picked.time.is_some());
        tx.send(Some((budapest(false), ZONES.map(String::from).to_vec()))).unwrap();
        let _ = app.wake();
        let s = app.ensure();
        assert_eq!(s.change(), picked);
        assert_eq!(
            (s.offsets_wanted().0, s.pending_zone().as_str()),
            (&ZONES.map(String::from)[..], "Europe/Budapest")
        );
        assert!(s.sheet.pages[TAB_DATE].can_focus("ntp"));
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
        tx.send(Err((None, Some(budapest(true))))).unwrap();
        assert!(!app.wake().quit);
        assert!(!app.error.is_shown());
        let s = app.ensure();
        assert_eq!(s.change(), picked);
        assert_eq!(s.event(propsheet::Event::Ok), Outcome::ApplyAndClose(picked));
    }

    #[test]
    fn a_stopped_apply_takes_up_changes_made_elsewhere_to_what_was_not_picked() {
        let stops = [
            None,
            Some(Told::TimedOut),
            Some(Told::NotAllowed),
            Some(Told::Text("no timedated".into())),
        ];
        for stop in stops {
            let (mut app, tx) = applying_on(on(budapest(true)), pick_tokyo);
            tx.send(Err((stop, Some(budapest(false))))).unwrap();
            let _ = app.wake();
            let s = app.ensure();
            assert_eq!(s.sheet.pages[TAB_DATE].checked("ntp"), Some(false));
            assert_eq!(
                s.change(),
                sheet::Change { zone: Some("Asia/Tokyo".into()), ..Default::default() },
                "network time turned off elsewhere is no pick"
            );
        }

        let (mut app, tx) = applying_on(on(budapest(true)), untick_ntp);
        let outside = System { zone: "Europe/London".into(), auto_zone: true, ..budapest(true) };
        tx.send(Err((None, Some(outside)))).unwrap();
        let _ = app.wake();
        let s = app.ensure();
        assert_eq!(s.pending_zone(), "Europe/London");
        assert_eq!(s.sheet.pages[TAB_ZONE].checked("auto"), Some(true));
        assert_eq!(s.change(), sheet::Change { ntp: Some(false), ..Default::default() });
    }

    #[test]
    fn the_offsets_are_asked_for_when_the_time_zone_page_opens() {
        let (mut app, _tx) = applying();
        app.waker = Some(repriseapp::waker());
        let ctrl = repriseapp::Mods::CTRL;
        let mut press = |sym| {
            let key = repriseapp::KeyInput { sym, utf8: None, mods: ctrl, edit: None };
            app.event(MAIN, Event::Key(key), &mut test_ctx());
            (app.ensure().sheet.tabs.open, app.offsets.is_some())
        };
        assert_eq!(press(reprisekit::textedit::keysym::SHIFT_L), (TAB_DATE, false));
        assert_eq!(press(reprisekit::textedit::keysym::TAB), (TAB_ZONE, true));
    }

    #[test]
    fn the_clock_stands_while_nothing_of_the_window_shows_and_is_right_once_it_does() {
        let mut app = DateTimeApp { waker: Some(repriseapp::waker()), ..on(budapest(true)) };
        let mut show = |on: bool| {
            let reply = app.event(MAIN, Event::Suspended(!on), &mut test_ctx());
            (app.ticker.is_some(), reply.redraw)
        };
        assert_eq!(show(true), (true, true));
        assert_eq!(show(false), (false, false));
    }

    #[test]
    fn a_close_while_an_apply_waits_keeps_the_program_until_the_result() {
        let mut ctx = test_ctx();
        let (mut app, tx) = applying();
        assert!(!app.event(MAIN, Event::CloseRequest, &mut ctx).quit);
        assert!(!app.wake().quit, "nothing landed yet");
        tx.send(Err((Some(Told::Text("no timedated".into())), None))).unwrap();
        assert!(!app.wake().quit, "a failure is told");
        assert!(app.error.is_shown());

        let (mut app, tx) = applying();
        let _ = app.answer(Outcome::Close);
        tx.send(Ok(System::default())).unwrap();
        assert!(app.wake().quit);

        let (mut app, tx) = applying();
        let _ = app.answer(Outcome::Close);
        drop(tx);
        assert!(app.wake().quit, "its job ended without a result");
    }
}
