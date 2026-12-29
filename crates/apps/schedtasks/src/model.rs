//! A user timer as the window shows it, and the text of each column.

use crate::units::Schedule;
use reprisefs::locale;
use reprisekit::i18n::Value;
use reprisekit::tr;

/// systemd's `USEC_INFINITY`: no time set.
pub const NEVER: u64 = u64::MAX;

/// `at` is in wall-clock µs; the rest is as in [`Task`].
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Run {
    pub at: u64,
    pub result: String,
    pub exit_code: i32,
    pub exit_status: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Task {
    /// `backup.timer`.
    pub timer: String,
    /// `backup.service`.
    pub service: String,
    /// The started unit's `Description`, which systemd sets to its name when the file has none.
    pub description: String,
    /// The timer's `ActiveState`, "activating" while its start waits for the desktop, and its
    /// `UnitFileState`.
    pub timer_state: String,
    pub file_state: String,
    /// The started unit's `ActiveState`; empty when it is not loaded.
    pub service_state: String,
    /// `TimersCalendar`: each setting's name (`OnCalendar`) and its normalized spec.
    pub calendar: Vec<(String, String)>,
    /// `TimersMonotonic`: each setting's name (`OnBootUSec`) and its span in µs.
    pub monotonic: Vec<(String, u64)>,
    /// Wall-clock µs since the epoch of the next and the last run.
    pub next: Option<u64>,
    pub last: Option<u64>,
    /// The started service's `Result`, `ExecMainCode` (a `CLD_*` code, 0 before a run) and
    /// `ExecMainStatus`.
    pub result: String,
    pub exit_code: i32,
    pub exit_status: i32,
    /// The service's `ExecStart` command lines, one per line.
    pub command: String,
    pub file: String,
    /// New Task wrote the timer and its service, so Delete may remove them ([`crate::units::ours`]).
    pub ours: bool,
    /// `Persistent=`: at its start the timer runs what fell due while it was not started.
    pub run_missed: bool,
    /// Its `ExecStartPre` stamps the run ([`crate::units::stamp_run`]) and its condition skips a
    /// start once stamped.
    pub once_per_boot: bool,
    /// The service's `ConditionResult`: false when its conditions skipped the last start.
    pub condition_met: bool,
}

pub fn is_on(state: &str) -> bool {
    matches!(state, "active" | "activating" | "reloading")
}

impl Task {
    pub fn name(&self) -> &str {
        match self.description.as_str() {
            "" => self.stem(),
            d if d == self.service => self.stem(),
            d => d,
        }
    }

    pub fn stem(&self) -> &str {
        self.timer.strip_suffix(".timer").unwrap_or(&self.timer)
    }

    /// A log-on task that was enabled or edited is not started, as it waits for the next log on.
    pub fn on(&self) -> bool {
        // Also with a delay that the person gave it.
        let waits = |base: &str| matches!(base, "OnStartupUSec" | "OnActiveUSec");
        let at_log_on = || self.ours && self.monotonic.iter().any(|(base, _)| waits(base));
        is_on(&self.timer_state) || self.file_state == "enabled" && at_log_on()
    }

    /// None when New Task did not make it, or its schedule was changed by hand.
    fn made(&self) -> Option<Schedule> {
        match self.settings().as_slice() {
            [s] if self.ours => Schedule::parse(s),
            _ => None,
        }
    }

    pub fn running(&self) -> bool {
        matches!(
            self.service_state.as_str(),
            "active" | "activating" | "deactivating" | "reloading"
        )
    }

    /// Enable and Disable can act: a masked timer starts for nobody.
    pub fn can_toggle(&self) -> bool {
        !self.file_state.starts_with("masked")
    }

    pub fn can_run(&self) -> bool {
        !self.service_state.is_empty() && !self.running()
    }

    /// The timer is set for fixed dates only and all have passed: it never runs by itself again.
    fn over(&self) -> bool {
        self.next.is_none()
            && self.monotonic.is_empty()
            && !self.calendar.is_empty()
            && self.calendar.iter().all(|(_, spec)| !spec.contains('*'))
    }

    /// Why an edit can not have the task make up a missed run, or no longer; None when it can.
    pub fn never_late(&self) -> Option<String> {
        match self.made() {
            Some(_) if self.on() && self.over() && !self.waiting() => Some(tr!("missed-over")),
            Some(s) if s.catches_up() => None,
            Some(_) => Some(tr!("missed-at-log-on")),
            None => Some(tr!("missed-not-ours")),
        }
    }

    /// The timer's start waits for the desktop after a log on; until then there is no next run.
    fn waiting(&self) -> bool {
        self.run_missed && self.timer_state == "activating"
    }

    pub fn status(&self) -> String {
        if self.running() {
            tr!("status-running")
        } else if !self.on() {
            tr!("status-disabled")
        } else if self.waiting() {
            tr!("status-waiting")
        } else if self.failed() && self.result == "signal" {
            tr!("status-stopped")
        } else if self.failed() {
            tr!("status-failed")
        } else if self.over() {
            tr!("status-ended")
        } else {
            tr!("status-ready")
        }
    }

    pub fn schedule(&self, is_12h: bool) -> String {
        let calendar = self.calendar.iter().map(|(_, spec)| calendar(spec, is_12h));
        let monotonic = self.monotonic.iter().map(|(base, us)| match base.as_str() {
            "OnStartupUSec" | "OnActiveUSec" if self.once_per_boot => once_per_startup(*us),
            // Each log on starts such a timer of ours.
            "OnActiveUSec" if self.ours => after("OnStartupUSec", *us),
            base => after(base, *us),
        });
        calendar.chain(monotonic).collect::<Vec<_>>().join("; ")
    }

    /// The settings as the unit file spells them, one per line: `OnCalendar=*-*-* 03:00:00`.
    pub fn settings(&self) -> Vec<String> {
        let calendar = (self.calendar.iter()).map(|(base, spec)| format!("{base}={spec}"));
        let monotonic = self.monotonic.iter().map(|(base, us)| {
            let key = base.strip_suffix("USec").unwrap_or(base);
            format!("{key}Sec={}", seconds(*us))
        });
        calendar.chain(monotonic).collect()
    }

    pub fn next_text(&self, is_12h: bool) -> String {
        if self.next.is_none() && self.waiting() {
            return tr!("when-missed");
        }
        self.next.filter(|_| self.on()).map_or_else(String::new, |us| when(us, is_12h))
    }

    pub fn last_text(&self, is_12h: bool) -> String {
        match self.last {
            Some(us) => when(us, is_12h),
            None if self.ours => tr!("when-never"),
            None => tr!("when-unknown"),
        }
    }

    pub fn run(&self) -> Option<Run> {
        Some(Run {
            at: self.last?,
            result: self.result.clone(),
            exit_code: self.exit_code,
            exit_status: self.exit_status,
        })
    }

    /// The manager forgets a service's start and result once it unloads it, and at log off.
    pub fn keep_run(&mut self, known: &Run) {
        if Some(known.at) > self.last {
            self.last = Some(known.at);
            self.result.clone_from(&known.result);
            self.exit_code = known.exit_code;
            self.exit_status = known.exit_status;
        }
    }

    /// The manager has neither a run of the service in progress nor the end of one.
    pub fn run_forgotten(&self) -> bool {
        !self.running() && self.exit_code == 0 && matches!(self.result.as_str(), "" | "success")
    }

    fn failed(&self) -> bool {
        self.service_state == "failed"
            || self.last.is_some()
                && !matches!(self.result.as_str(), "" | "success" | "exec-condition")
    }

    pub fn result_text(&self) -> String {
        match self.result.as_str() {
            // A service that stays active has its result once its program ended.
            _ if self.running() && self.exit_code == 0 => tr!("result-running"),
            _ if self.ours && self.last.is_none() && self.exit_code == 0 => tr!("result-not-run"),
            _ if self.once_per_boot && !self.condition_met => tr!("result-skipped"),
            // systemd's word before a run as well.
            "success" if self.exit_code == 0 => tr!("result-unknown"),
            "success" => tr!("result-success"),
            "exit-code" if self.exit_code == libc::CLD_EXITED => {
                tr!("result-exit", status = self.exit_status)
            }
            "signal" | "core-dump" => tr!("result-signal"),
            "timeout" => tr!("result-timeout"),
            "oom-kill" => tr!("result-no-memory"),
            "resources" => tr!("result-resources"),
            "start-limit-hit" => tr!("result-too-often"),
            "exit-code" if self.exit_code == 0 => tr!("result-not-started"),
            "" => tr!("result-unknown"),
            other => other.to_string(),
        }
    }
}

/// A wall-clock time in µs as the Date Modified column writes one.
pub fn when(us: u64, is_12h: bool) -> String {
    reprisefs::listing::date_text((us / 1_000_000) as i64, is_12h)
}

/// `us` as a `.timer` file writes a span: `90min` reads `1h 30min`.
fn seconds(us: u64) -> String {
    let s = us / 1_000_000;
    let parts = [(86_400, "d"), (3_600, "h"), (60, "min"), (1, "s")];
    let mut left = s;
    let mut out = Vec::new();
    for (unit, name) in parts {
        if left >= unit {
            out.push(format!("{}{name}", left / unit));
            left %= unit;
        }
    }
    if out.is_empty() { "0".into() } else { out.join(" ") }
}

/// A monotonic setting in words: `base` is its `TimersMonotonic` name, `OnStartupUSec`.
pub fn after(base: &str, us: u64) -> String {
    match base {
        "OnBootUSec" => counted("boot", us),
        "OnStartupUSec" => counted("login", us),
        "OnActiveUSec" => counted("start", us),
        "OnUnitActiveUSec" => counted("every", us),
        "OnUnitInactiveUSec" => counted("finish", us),
        _ => format!("{base}={}", seconds(us)),
    }
}

pub fn once_per_startup(us: u64) -> String {
    counted("once", us)
}

/// `from` is the `$from` of the message `after`, or "every" for that message.
fn counted(from: &str, us: u64) -> String {
    let s = us / 1_000_000;
    let (d, h, m, sec) = (s / 86_400, s % 86_400 / 3_600, s % 3_600 / 60, s % 60);
    let part = |n: u64, told: bool| if told { Value::from(n as i64) } else { "none".into() };
    let (days, hours, minutes) = (part(d, d > 0), part(h, h > 0), part(m, m > 0));
    let seconds = part(sec, sec > 0 || s == 0);
    if from == "every" {
        return tr!("every", days = days, hours = hours, minutes = minutes, seconds = seconds);
    }
    tr!("after", from = from, days = days, hours = hours, minutes = minutes, seconds = seconds)
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

pub fn day_name(abbr: &str) -> Option<String> {
    let wday = DAYS.iter().position(|d| *d == abbr)?;
    // SAFETY: `libc::tm` is plain data; strftime's `%A` reads only `tm_wday`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_wday = wday as i32;
    Some(locale::strftime(&tm, c"%A"))
}

/// The weekdays of a normalized spec's `Mon..Fri` or `Mon,Wed` part in words.
fn days(spec: &str) -> Option<String> {
    let parts: Option<Vec<String>> = spec
        .split(',')
        .map(|part| match part.split_once("..") {
            Some((a, b)) => Some(tr!("days-range", first = day_name(a)?, last = day_name(b)?)),
            None => day_name(part),
        })
        .collect();
    Some(parts?.join(", "))
}

/// `H:M:S` with a set hour and minute and second 0, as the clock writes it.
fn clock(time: &str, is_12h: bool) -> Option<String> {
    let mut it = time.split(':');
    let h: i32 = it.next()?.parse().ok()?;
    let m: i32 = it.next()?.parse().ok()?;
    if it.next()? != "00" || it.next().is_some() || !(0..24).contains(&h) {
        return None;
    }
    // SAFETY: `libc::tm` is plain data; the clock's formats read only the hour and the minute.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_hour, tm.tm_min) = (h, m);
    Some(locale::clock_text(&tm, is_12h))
}

fn long_date(date: &str) -> Option<String> {
    let mut it = date.split('-').map(str::parse::<i32>);
    let (y, mo, d) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    if it.next().is_some() {
        return None;
    }
    let tm = locale::localtime(locale::mktime(y, mo, d, 12, 0, 0));
    let real = (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday) == (y, mo, d);
    real.then(|| locale::long_date(&tm))
}

/// In words where the spec has a common shape, else the spec itself.
pub fn calendar(spec: &str, is_12h: bool) -> String {
    calendar_words(spec, is_12h).unwrap_or_else(|| spec.to_string())
}

fn calendar_words(spec: &str, is_12h: bool) -> Option<String> {
    let parts: Vec<&str> = spec.split_whitespace().collect();
    let (dow, date, time) = match parts.as_slice() {
        [date, time] => (None, *date, *time),
        [dow, date, time] => (Some(*dow), *date, *time),
        _ => return None,
    };
    let at = clock(time, is_12h);
    match (dow, date, at) {
        (None, "*-*-*", Some(time)) => Some(tr!("schedule-daily", time = time)),
        (Some(crate::units::WORK_WEEK), "*-*-*", Some(time)) => {
            Some(tr!("schedule-weekdays", time = time))
        }
        (Some(d), "*-*-*", Some(time)) => Some(tr!("schedule-days", days = days(d)?, time = time)),
        (None, date, Some(time)) if !date.starts_with('*') => {
            Some(tr!("schedule-once", date = long_date(date)?, time = time))
        }
        (None, crate::units::MONTH_END, Some(time)) => Some(tr!("schedule-month-end", time = time)),
        (None, date, Some(time)) => {
            let day = date.strip_prefix("*-*-")?;
            let n: i64 = day.parse().ok()?;
            Some(tr!("schedule-monthly", day = n, time = time))
        }
        (None, "*-*-*", None) => match time.split(':').collect::<Vec<_>>().as_slice() {
            ["*", "*", "00"] => Some(tr!("schedule-minutely")),
            ["*", "00", "00"] => Some(tr!("schedule-hourly")),
            ["*", m, "00"] if m.parse::<u8>().is_ok_and(|m| m < 60) => {
                Some(tr!("schedule-hourly-at", minute = m.to_string()))
            }
            ["*", m, "00"] => {
                let every: i64 = m.strip_prefix("00/")?.parse().ok()?;
                (every > 0 && 60 % every == 0).then(|| tr!("schedule-minutes", n = every))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The latest of the timer's stamp and its service's two: Run Now starts the service without
/// touching the timer, and a service unloaded and loaded again has lost its own times.
pub fn last_run(stamps: [u64; 3]) -> Option<u64> {
    stamps.into_iter().filter(|&t| t != 0 && t != NEVER).max()
}

/// The sooner of the two. `now` is the wall clock and `CLOCK_MONOTONIC`; all in µs.
pub fn next_elapse(realtime: u64, monotonic: u64, now: (u64, u64)) -> Option<u64> {
    let set = |t: u64| t != 0 && t != NEVER;
    let mono = set(monotonic).then(|| (now.0 + monotonic).saturating_sub(now.1));
    let real = set(realtime).then_some(realtime);
    match (real, mono) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1_000_000;

    fn task() -> Task {
        Task {
            timer: "backup.timer".into(),
            service: "backup.service".into(),
            description: "backup.service".into(),
            timer_state: "active".into(),
            file_state: "enabled".into(),
            service_state: "inactive".into(),
            result: "success".into(),
            ..Task::default()
        }
    }

    #[test]
    fn the_name_is_the_services_description_or_the_timers_stem() {
        assert_eq!(task().name(), "backup", "a description systemd made up");
        let described = Task { description: "Copy the photos".into(), ..task() };
        assert_eq!(described.name(), "Copy the photos");
        let bare = Task { description: String::new(), ..task() };
        assert_eq!(bare.name(), "backup");
    }

    /// A space and the locale's word for the half of the day `h` is in; empty where it has none.
    fn half(h: i32) -> String {
        // SAFETY: `libc::tm` is plain data; `%p` reads only the hour.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_hour = h;
        locale::strftime(&tm, c" %p").trim_end().into()
    }

    #[test]
    fn common_calendar_shapes_read_as_words() {
        let (am, pm) = (half(9), half(21));
        let daily = |time: &str| calendar(&format!("*-*-* {time}"), true);
        assert_eq!(calendar("*-*-* 03:00:00", false), "Every day at 03:00");
        assert_eq!(daily("15:30:00"), format!("Every day at 3:30{pm}"));
        assert_eq!(daily("00:00:00"), format!("Every day at 12:00{am}"));
        let day = |d| day_name(d).unwrap();
        assert_eq!(calendar("Mon *-*-* 00:00:00", false), format!("Every {} at 00:00", day("Mon")));
        assert_eq!(calendar("Mon..Fri *-*-* 08:15:00", false), "Weekdays at 08:15");
        assert_eq!(
            calendar("Mon..Thu *-*-* 08:15:00", false),
            format!("Every {} to {} at 08:15", day("Mon"), day("Thu"))
        );
        assert_eq!(
            calendar("Sat,Sun *-*-* 10:00:00", false),
            format!("Every {}, {} at 10:00", day("Sat"), day("Sun"))
        );
        assert_eq!(calendar("*-*-01 00:00:00", false), "Day 1 of every month at 00:00");
        assert_eq!(
            calendar("*-*~01 21:30:00", true),
            format!("Last day of every month at 9:30{pm}")
        );
        assert_eq!(calendar("*-*-* *:00:00", false), "Every hour");
        assert_eq!(calendar("*-*-* *:15:00", false), "Every hour at :15");
        assert_eq!(calendar("*-*-* *:*:00", false), "Every minute");
        assert_eq!(calendar("*-*-* *:00/15:00", false), "Every 15 minutes");
    }

    #[test]
    fn a_date_reads_as_once_on_its_long_date() {
        use reprisefs::locale::{localtime, long_date, mktime};
        let date = long_date(&localtime(mktime(2026, 11, 27, 12, 0, 0)));
        assert_eq!(calendar("2026-11-27 09:00:00", false), format!("Once, {date} at 09:00"));
        assert_eq!(
            calendar("2026-11-27 21:30:00", true),
            format!("Once, {date} at 9:30{}", half(21))
        );
    }

    #[test]
    fn other_calendar_specs_show_as_systemd_writes_them() {
        for spec in [
            "*-*-* 03:00:30",
            "*-01,04,07,10-01 00:00:00",
            "*-*-* *:0/15:00",
            "*-*-* 03:00:00 Europe/Budapest",
            "Mon *-*-01 00:00:00",
            "Xyz *-*-* 00:00:00",
            "2026-02-30 09:00:00",
            "2026-*-27 09:00:00",
        ] {
            assert_eq!(calendar(spec, false), spec);
        }
    }

    #[test]
    fn monotonic_settings_read_as_spans_from_their_base() {
        let t = Task {
            monotonic: vec![
                ("OnBootUSec".into(), 15 * 60 * S),
                ("OnUnitActiveUSec".into(), 86_400 * S + 2 * 3_600 * S),
            ],
            ..task()
        };
        assert_eq!(t.schedule(false), "15 min after startup; Every 1 day 2 h");
        assert_eq!(t.settings(), ["OnBootSec=15min", "OnUnitActiveSec=1d 2h"]);
        assert_eq!(after("OnUnitInactiveUSec", 30 * S), "30 s after each run finishes");
        assert_eq!(after("OnStartupUSec", 2 * 86_400 * S), "2 days after logging on");
        assert_eq!(after("OnActiveUSec", 0), "0 s after the timer starts");
    }

    #[test]
    fn a_once_per_boot_task_says_so_and_a_skipped_run_reads_as_skipped() {
        let t = Task {
            monotonic: vec![("OnStartupUSec".into(), 30 * S)],
            once_per_boot: true,
            condition_met: true,
            last: Some(1),
            exit_code: libc::CLD_EXITED,
            ..task()
        };
        assert_eq!(t.schedule(false), "Once per startup, 30 s after logging on");
        assert_eq!(t.settings(), ["OnStartupSec=30s"]);
        let started = Task { monotonic: vec![("OnActiveUSec".into(), 30 * S)], ..t.clone() };
        assert_eq!(started.schedule(false), t.schedule(false));
        assert_eq!(t.result_text(), "Succeeded", "its conditions were met");
        let skipped = Task { condition_met: false, ..t.clone() };
        assert_eq!(skipped.result_text(), "Skipped, as it already ran since startup");
        let stamp_failed =
            Task { service_state: "failed".into(), result: "exit-code".into(), exit_code: 0, ..t };
        assert_eq!(stamp_failed.status(), "Failed");
        assert_eq!(stamp_failed.result_text(), "Failed before the program started");
    }

    #[test]
    fn calendar_and_monotonic_settings_join_in_one_schedule() {
        let t = Task {
            calendar: vec![("OnCalendar".into(), "*-*-* 03:00:00".into())],
            monotonic: vec![("OnActiveUSec".into(), 3_600 * S)],
            ..task()
        };
        assert_eq!(t.schedule(false), "Every day at 03:00; 1 h after the timer starts");
        assert_eq!(t.settings(), ["OnCalendar=*-*-* 03:00:00", "OnActiveSec=1h"]);
    }

    #[test]
    fn a_task_whose_missed_run_waits_for_the_desktop_says_so() {
        let mut t = Task {
            timer_state: "activating".into(),
            file_state: "enabled".into(),
            service_state: "inactive".into(),
            run_missed: true,
            ours: true,
            ..Task::default()
        };
        let texts = |t: &Task| [t.next_text(false), t.last_text(false), t.status()];
        assert_eq!(texts(&t), ["Shortly if missed", "Never", "Waiting"]);
        t.service_state = "active".into();
        assert_eq!(t.status(), "Running");
        t.service_state = "inactive".into();
        t.timer_state = "active".into();
        assert_eq!(texts(&t), ["", "Never", "Ready"]);
    }

    #[test]
    fn the_next_run_is_the_sooner_clock_turned_into_wall_time() {
        let now = (1_000_000 * S, 500 * S);
        assert_eq!(next_elapse(0, 0, now), None);
        assert_eq!(next_elapse(NEVER, NEVER, now), None);
        assert_eq!(next_elapse(2_000_000 * S, 0, now), Some(2_000_000 * S));
        assert_eq!(
            next_elapse(0, 800 * S, now),
            Some(1_000_300 * S),
            "300 s of monotonic clock ahead"
        );
        assert_eq!(next_elapse(1_000_100 * S, 800 * S, now), Some(1_000_100 * S));
    }

    #[test]
    fn the_last_run_is_the_later_of_the_timers_and_the_services_start() {
        assert_eq!(last_run([0, 0, 0]), None);
        assert_eq!(last_run([NEVER, 0, NEVER]), None);
        assert_eq!(last_run([100 * S, 0, 0]), Some(100 * S), "the timer fired");
        assert_eq!(
            last_run([100 * S, 300 * S, 300 * S]),
            Some(300 * S),
            "Run Now after the timer fired"
        );
        assert_eq!(
            last_run([0, 0, 200 * S]),
            Some(200 * S),
            "a service with no main process start"
        );
        assert_eq!(last_run([500 * S, 300 * S, 300 * S]), Some(500 * S));
    }

    #[test]
    fn the_status_follows_the_service_while_it_runs_then_the_timer() {
        assert_eq!(task().status(), "Ready");
        let off = Task { timer_state: "inactive".into(), ..task() };
        assert_eq!(off.status(), "Disabled");
        assert_eq!(off.next_text(false), "", "a stopped timer has no next run");
        for timer in [task(), off] {
            let running = Task { service_state: "activating".into(), ..timer };
            assert_eq!(running.status(), "Running", "{}", running.timer_state);
            assert!(!running.can_run());
        }
        let failed = Task { service_state: "failed".into(), ..task() };
        assert_eq!(failed.status(), "Failed");
        assert!(failed.can_run());
        let stopped = Task { result: "signal".into(), ..failed.clone() };
        assert_eq!(stopped.status(), "Stopped", "a run a signal ended");
        let dumped = Task { result: "core-dump".into(), ..failed.clone() };
        assert_eq!(dumped.status(), "Failed", "a crash");
        let at_log_on = Task {
            timer_state: "inactive".into(),
            monotonic: vec![("OnStartupUSec".into(), 120 * S)],
            ours: true,
            ..task()
        };
        assert_eq!(at_log_on.status(), "Ready", "with a delay of the person's own");
        let masked = Task { file_state: "masked".into(), ..task() };
        assert!(!masked.can_toggle());
        let unloaded = Task { service_state: String::new(), ..task() };
        assert!(!unloaded.can_run());
    }

    #[test]
    fn a_once_task_reads_ended_once_its_date_passed_whether_or_not_its_run_is_known() {
        let once = Task {
            calendar: vec![("OnCalendar".into(), "2026-11-27 09:00:00".into())],
            next: Some(2_000 * S),
            ..task()
        };
        assert_eq!(once.status(), "Ready");
        let ran = Task { next: None, last: Some(2_000 * S), ..once };
        assert_eq!(ran.status(), "Ended");
        let next_log_on = Task { last: None, ..ran.clone() };
        assert_eq!(next_log_on.status(), "Ended", "the manager forgot the run");
        let failed = Task { service_state: "failed".into(), ..ran.clone() };
        assert_eq!(failed.status(), "Failed");
        let daily = Task { calendar: vec![("OnCalendar".into(), "*-*-* 03:00:00".into())], ..ran };
        assert_eq!(daily.status(), "Ready", "a repeating task is never over");
    }

    #[test]
    fn the_last_result_reads_how_the_run_ended() {
        let no_run = |ours| {
            let t = Task { ours, ..task() };
            [t.last_text(false), t.result_text()]
        };
        assert_eq!(no_run(true), ["Never", "Not run yet"]);
        assert_eq!(no_run(false), ["Unknown", "No result was recorded"]);
        let stamped = Task { last: Some(1_000 * S), ..task() };
        assert_eq!(stamped.result_text(), "No result was recorded", "only the timer kept its time");
        let ran = Task { exit_code: libc::CLD_EXITED, ..stamped };
        assert_eq!(ran.result_text(), "Succeeded");
        let running = Task { service_state: "activating".into(), exit_code: 0, ..ran.clone() };
        assert_eq!(running.result_text(), "Not finished yet");
        let stays_active = Task { service_state: "active".into(), ..ran.clone() };
        assert_eq!(stays_active.result_text(), "Succeeded");
        let exited = Task {
            result: "exit-code".into(),
            exit_code: libc::CLD_EXITED,
            exit_status: 3,
            ..ran.clone()
        };
        assert_eq!(exited.result_text(), "Exited with status 3");
        let killed = Task { result: "signal".into(), exit_code: libc::CLD_KILLED, ..ran.clone() };
        assert_eq!(killed.result_text(), "Ended by a signal");
        for (result, said) in [
            ("oom-kill", "Ran out of memory"),
            ("resources", "Could not be started"),
            ("start-limit-hit", "Started too often"),
            ("watchdog", "watchdog"),
            ("", "No result was recorded"),
        ] {
            let ended = Task { result: result.into(), ..ran.clone() };
            assert_eq!(ended.result_text(), said, "{result}");
        }
    }
}
