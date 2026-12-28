//! New Task: the box behind New Task... and Edit....

use crate::datepick::Date;
use crate::foldercopy::Job;
use crate::model;
use crate::units::{self, NewTask, Problem, Schedule, WEEKDAYS};
use repriseapp::listjob;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::calendar::days_in_month;
use reprisekit::controls::combo::COMBO_H;
use reprisekit::controls::form::{self, CANCEL, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::timefield::TimeField;
use reprisekit::raster::Rect;
use reprisekit::tr;
use std::path::{Path, PathBuf};

pub const CLIENT: (i32, i32) = (400, 366);

const X: i32 = 12;
const FIELD_X: i32 = 100;
const FIELD_W: i32 = CLIENT.0 - X - FIELD_X;
const FIELD_H: i32 = 21;
const PITCH: i32 = 28;
const CHECK_PITCH: i32 = 19;

pub const NAME: &str = "name";
pub const PROGRAM: &str = "program";
pub const BROWSE: &str = "browse";
pub const ARGS: &str = "args";
pub const COPY: &str = "copy";
pub const KIND: &str = "kind";
pub const DAY: &str = "day";
pub const DATE: &str = "date";
pub const CALENDAR: &str = "calendar";
pub const TIME: &str = "time";
pub const MISSED: &str = "missed";
pub const SETTING: &str = "setting";
pub const HINT: &str = "hint";
pub const CREATE: &str = "create";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Minutes(u32),
    Hourly,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Once,
    AtLogOn,
    AtStartup,
}

const KINDS: [Kind; 12] = [
    Kind::Minutes(5),
    Kind::Minutes(10),
    Kind::Minutes(15),
    Kind::Minutes(30),
    Kind::Hourly,
    Kind::Daily,
    Kind::Weekdays,
    Kind::Weekly,
    Kind::Monthly,
    Kind::Once,
    Kind::AtLogOn,
    Kind::AtStartup,
];

fn kind_row(kind: Kind) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

impl Kind {
    fn label(self) -> String {
        match self {
            Kind::Minutes(n) => tr!("kind-minutes", n = n as i64),
            Kind::Hourly => tr!("kind-hourly"),
            Kind::Daily => tr!("kind-daily"),
            Kind::Weekdays => tr!("kind-weekdays"),
            Kind::Weekly => tr!("kind-weekly"),
            Kind::Monthly => tr!("kind-monthly"),
            Kind::Once => tr!("kind-once"),
            Kind::AtLogOn => tr!("kind-logon"),
            Kind::AtStartup => tr!("kind-startup"),
        }
    }

    fn timed(self) -> bool {
        matches!(self, Kind::Daily | Kind::Weekdays | Kind::Weekly | Kind::Monthly | Kind::Once)
    }
}

/// How long a key waits for the program's folder.
const LOOK_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(2) } else { listjob::WAIT };

/// (year, month, day, hour, minute).
pub type Local = (i32, u32, u32, u32, u32);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Browse,
    /// The boxes open that pick a folder and where its copies go ([`NewTaskBox::copies`]).
    CopyFolder,
    Calendar(Date),
    Create(NewTask),
    Cancel,
}

pub struct NewTaskBox {
    pub form: Form,
    /// A once task must come after this.
    clock: fn() -> Local,
    twelve: bool,
    /// The timer Edit opened on and the task its files held then; None for New Task.
    pub editing: Option<(String, NewTask)>,
    /// The task sent to be written, until its answer comes.
    pub sent: Option<NewTask>,
    /// The Run row the Day combo holds rows for, and the day picked for weekly and monthly.
    shown: Kind,
    weekday: usize,
    month_day: usize,
    /// The other tasks' names: a failed run's notice names its task, so no two share one.
    taken: Vec<String>,
    /// `reprise-schedtasks` ([`units::notifier`]), which an at-startup task needs.
    helper: Option<PathBuf>,
    /// The look into a folder that has not answered, which holds one thread however much is typed.
    look: Option<(PathBuf, listjob::Job<Option<PathBuf>>)>,
}

fn field(id: &'static str, y: i32, w: i32) -> Item {
    Item::edit(id, Rect::new(FIELD_X, y, w, FIELD_H), "", true)
}

fn label(id: &'static str, y: i32, text: &str) -> Item {
    Item::label_at(id, X, y + 4, FIELD_X - X - 4, text)
}

fn weekdays() -> Vec<String> {
    WEEKDAYS.iter().map(|d| model::day_name(d).unwrap_or_else(|| d.to_string())).collect()
}

/// The Day row after 31.
const LAST_DAY: usize = 31;

fn month_days() -> Vec<String> {
    (1..=31).map(|d| d.to_string()).chain([tr!("new-last-day")]).collect()
}

fn next_day((y, mo, d, ..): Local) -> (i32, u32, u32) {
    match (d < days_in_month(y, mo), mo) {
        (true, _) => (y, mo, d + 1),
        (false, 12) => (y + 1, 1, 1),
        (false, _) => (y, mo + 1, 1),
    }
}

fn date_text((y, mo, d): Date) -> String {
    format!("{y:04}-{mo:02}-{d:02}")
}

fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let mut it = s.trim().split('-');
    let (y, mo, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() != 4 || mo.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, mo, d): (i32, u32, u32) = (y.parse().ok()?, mo.parse().ok()?, d.parse().ok()?);
    ((1..=12).contains(&mo) && (1..=days_in_month(y, mo)).contains(&d)).then_some((y, mo, d))
}

impl NewTaskBox {
    /// `twelve` shows the time in 12-hour form.
    pub fn new(clock: fn() -> Local, twelve: bool) -> NewTaskBox {
        let kinds = KINDS.map(Kind::label);
        let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
        let (y, mo, d) = next_day(clock());
        let row = |i: i32| X + i * PITCH;
        let sy = row(4) + 10;
        let my = sy + 4 * PITCH;
        let by = CLIENT.1 - X - BUTTON_H;
        let items = vec![
            label("name_label", row(0), &tr!("new-name")),
            field(NAME, row(0), FIELD_W),
            label("program_label", row(1), &tr!("new-program")),
            field(PROGRAM, row(1), FIELD_W - BUTTON_W - 6),
            Item::push_button(BROWSE, CLIENT.0 - X - BUTTON_W, row(1), &tr!("new-browse")),
            label("args_label", row(2), &tr!("new-args")),
            field(ARGS, row(2), FIELD_W),
            Item::button_at(COPY, FIELD_X, row(3), 140, &tr!("new-copy"), true),
            Item::new("sep", Rect::new(X, sy - 6, CLIENT.0 - 2 * X, 2), Control::Separator),
            label("kind_label", sy, &tr!("new-kind")),
            Item::combo(KIND, FIELD_X, sy, 140, &kinds, KINDS.len()),
            label("day_label", sy + PITCH, &tr!("new-day")),
            Item::combo(DAY, FIELD_X, sy + PITCH, 140, &[], 8),
            label("date_label", sy + 2 * PITCH, &tr!("new-date")),
            field(DATE, sy + 2 * PITCH, 100),
            Item::push_button(CALENDAR, FIELD_X + 106, sy + 2 * PITCH - 1, &tr!("new-calendar"))
                .enabled(false),
            label("time_label", sy + 3 * PITCH, &tr!("new-time")),
            Item::new(
                TIME,
                Rect::new(FIELD_X, sy + 3 * PITCH, 100, FIELD_H),
                Control::Time(TimeField::hm(9, 0, twelve)),
            ),
            Item::check(MISSED, FIELD_X, my, &tr!("run-missed")),
            label("setting_label", my + CHECK_PITCH, &tr!("props-schedule")),
            Item::label_at(SETTING, FIELD_X, my + CHECK_PITCH + 4, FIELD_W, ""),
            Item::label(HINT, Rect::new(X, by - 22, CLIENT.0 - 2 * X, 13), "").live(),
            Item::push_button(CREATE, CLIENT.0 - X - 2 * BUTTON_W - 6, by, &tr!("new-create"))
                .enabled(false)
                .default(),
            Item::push_button(CANCEL, CLIENT.0 - X - BUTTON_W, by, &reprisekit::kit_tr!("cancel")),
        ];
        debug_assert!(my + CHECK_PITCH + 17 < by - 22 && COMBO_H <= PITCH);
        let mut b = NewTaskBox {
            form: Form::new(items).fits(FormScroll::new(&[HINT, CREATE, CANCEL], |_, _| CLIENT)),
            clock,
            twelve,
            editing: None,
            sent: None,
            shown: Kind::AtLogOn,
            weekday: 0,
            month_day: 0,
            taken: Vec::new(),
            helper: units::notifier(),
            look: None,
        };
        b.form.set_combo(KIND, kind_row(Kind::Daily));
        b.form.show_edit_text(DATE, &date_text((y, mo, d)));
        b.form.focus_id(NAME);
        b.sync();
        b
    }

    /// `task` is as the files of `timer` hold it.
    pub fn edit(clock: fn() -> Local, twelve: bool, timer: &str, task: &NewTask) -> NewTaskBox {
        let mut b = NewTaskBox::new(clock, twelve);
        b.editing = Some((timer.to_string(), task.clone()));
        b.form.set_text(CREATE, &reprisekit::kit_tr!("ok"));
        b.filled(task)
    }

    /// Fills the fields of a box just made.
    fn filled(mut self, task: &NewTask) -> NewTaskBox {
        let b = &mut self;
        b.form.show_edit_text(NAME, &task.name);
        b.form.show_edit_text(PROGRAM, &task.program.to_string_lossy());
        b.form.show_edit_text(ARGS, &units::join_args(&task.args));
        let (kind, at) = match task.schedule {
            Schedule::Minutes { every } => (Kind::Minutes(every), None),
            Schedule::Hourly => (Kind::Hourly, None),
            Schedule::Daily { at } => (Kind::Daily, Some(at)),
            Schedule::Weekdays { at } => (Kind::Weekdays, Some(at)),
            Schedule::Weekly { day, at } => {
                b.weekday = day;
                (Kind::Weekly, Some(at))
            }
            Schedule::Monthly { day, at } => {
                b.month_day = day.saturating_sub(1) as usize;
                (Kind::Monthly, Some(at))
            }
            Schedule::MonthEnd { at } => {
                b.month_day = LAST_DAY;
                (Kind::Monthly, Some(at))
            }
            Schedule::Once { date, at } => {
                b.form.show_edit_text(DATE, &date_text(date));
                (Kind::Once, Some(at))
            }
            Schedule::AtLogOn => (Kind::AtLogOn, None),
            Schedule::AtStartup => (Kind::AtStartup, None),
        };
        if let (Some((h, m)), Some(Control::Time(t))) = (at, b.form.control_mut(TIME)) {
            (t.h, t.m) = (h, m);
        }
        b.form.set_combo(KIND, kind_row(kind));
        b.form.set_check(MISSED, task.run_missed);
        b.sync();
        self
    }

    /// In place of the one on `PATH`, which a test's host may lack.
    #[cfg(test)]
    pub fn with_helper(mut self, helper: &Path) -> NewTaskBox {
        self.helper = Some(helper.into());
        self.sync();
        self
    }

    pub fn with_taken(mut self, taken: Vec<String>) -> NewTaskBox {
        self.taken = taken;
        self.sync();
        self
    }

    /// Create is grey while `sent` waits for its answer, and None is a refusal.
    pub fn waits_for(&mut self, sent: Option<NewTask>) {
        self.sent = sent;
        self.sync();
    }

    fn kind(&self) -> Kind {
        let i = self.form.combo_selected(KIND);
        i.and_then(|i| KINDS.get(i)).copied().unwrap_or(Kind::Daily)
    }

    fn at(&self) -> (u32, u32) {
        match self.form.control(TIME) {
            Some(Control::Time(t)) => (t.h, t.m),
            _ => (9, 0),
        }
    }

    fn schedule(&self) -> Result<Schedule, String> {
        let at = self.at();
        let day = self.form.combo_selected(DAY).unwrap_or(0);
        Ok(match self.kind() {
            Kind::Daily => Schedule::Daily { at },
            Kind::Weekdays => Schedule::Weekdays { at },
            Kind::Weekly => Schedule::Weekly { day, at },
            Kind::Monthly if day == LAST_DAY => Schedule::MonthEnd { at },
            Kind::Monthly => Schedule::Monthly { day: day as u32 + 1, at },
            Kind::Once => {
                let date =
                    parse_date(self.form.edit_text(DATE)).ok_or_else(|| tr!("new-bad-date"))?;
                let (y, mo, d, h, mi) = (self.clock)();
                if (date, at) <= ((y, mo, d), (h, mi)) {
                    return Err(tr!("new-past"));
                }
                Schedule::Once { date, at }
            }
            Kind::Hourly => Schedule::Hourly,
            Kind::Minutes(every) => Schedule::Minutes { every },
            Kind::AtLogOn => Schedule::AtLogOn,
            Kind::AtStartup => Schedule::AtStartup,
        })
    }

    pub fn task(&mut self) -> Result<NewTask, String> {
        let name = self.form.edit_text(NAME).trim().to_string();
        if name.is_empty() {
            return Err(tr!("new-no-name"));
        }
        let same = |t: &str| units::same_name(t, &name);
        let own = self.editing.as_ref().is_some_and(|(_, t)| same(&t.name));
        if !own && self.taken.iter().any(|t| same(t)) {
            return Err(tr!("new-name-taken"));
        }
        let program = self.look_up()?;
        let args = units::split_args(self.form.edit_text(ARGS)).map_err(problem)?;
        if let Some(why) = (self.copy_of(&program, &args)).and_then(|job| job.refused()) {
            return Err(why);
        }
        let schedule = self.schedule()?;
        let ticked = self.form.checked(MISSED) == Some(true);
        let task =
            NewTask { name, program, args, schedule, run_missed: ticked && schedule.catches_up() };
        units::check(&task, self.helper.as_deref()).map_err(problem)?;
        Ok(task)
    }

    fn copy_of(&self, program: &Path, args: &[String]) -> Option<Job> {
        (self.helper.as_deref() == Some(program)).then(|| Job::wanted(args)).flatten()
    }

    /// [`units::find_program`] of the one typed, off the loop: it may lie on a share that does not
    /// answer.
    fn look_up(&mut self) -> Result<PathBuf, String> {
        let typed = self.form.edit_text(PROGRAM).trim().to_string();
        if typed.is_empty() {
            return Err(tr!("new-no-program"));
        }
        let folder = Path::new(&typed).parent().map(Path::to_path_buf).unwrap_or_default();
        self.look.take_if(|(at, job)| *at != folder || job.take().is_some());
        if self.look.is_none() {
            let (name, path) = (typed.clone(), std::env::var_os("PATH"));
            let look = move || units::find_program(&name, path.as_deref());
            let job = listjob::Job::spawn(Some(&repriseapp::waker()), look);
            match job.wait(LOOK_WAIT) {
                Some(found) => {
                    return found.ok_or_else(|| tr!("new-no-such-program", program = typed));
                }
                None => self.look = Some((folder, job)),
            }
        }
        Err(reprisefs::deadline::not_responding(false, false))
    }

    /// On a wake: the folder of the program typed may have answered.
    pub fn woke(&mut self) {
        if self.look.is_some() {
            self.sync();
        }
    }

    fn sync(&mut self) {
        let kind = self.kind();
        if kind != self.shown {
            match self.shown {
                Kind::Weekly => self.weekday = self.form.combo_selected(DAY).unwrap_or(0),
                Kind::Monthly => self.month_day = self.form.combo_selected(DAY).unwrap_or(0),
                _ => {}
            }
            match kind {
                Kind::Weekly => self.form.set_combo_rows(DAY, &weekdays(), self.weekday, 7),
                Kind::Monthly => self.form.set_combo_rows(DAY, &month_days(), self.month_day, 8),
                _ => self.form.set_combo_rows(DAY, &[], 0, 8),
            }
            self.shown = kind;
        }
        let f = &mut self.form;
        f.set_enabled(DAY, matches!(kind, Kind::Weekly | Kind::Monthly));
        f.set_enabled("day_label", matches!(kind, Kind::Weekly | Kind::Monthly));
        f.set_enabled(DATE, kind == Kind::Once);
        f.set_enabled("date_label", kind == Kind::Once);
        f.set_enabled(CALENDAR, kind == Kind::Once);
        f.set_enabled(TIME, kind.timed());
        f.set_enabled("time_label", kind.timed());
        let at_log_on = matches!(kind, Kind::AtLogOn | Kind::AtStartup);
        f.set_enabled(MISSED, !at_log_on);
        if let Some(item) = f.item_mut(MISSED) {
            item.tip = at_log_on.then(|| tr!("missed-at-log-on"));
        }
        let setting = self.schedule().map(|s| words(&s, self.twelve));
        let setting = setting.unwrap_or_default();
        let task = self.task();
        let hint = match &task {
            Err(why) => why.clone(),
            Ok(NewTask { schedule: Schedule::Monthly { day, .. }, .. }) if *day > 28 => {
                tr!("new-short-months", day = *day as i64)
            }
            Ok(t) if self.copy_of(&t.program, &t.args).is_some() => tr!("new-copy-hint"),
            Ok(_) => String::new(),
        };
        let helper = self.helper.is_some();
        let ready = task.is_ok() && self.sent.is_none();
        let f = &mut self.form;
        f.set_enabled(COPY, helper);
        f.set_text(SETTING, &setting);
        f.set_text(HINT, &hint);
        f.set_enabled(CREATE, ready);
    }

    pub fn browsed(&mut self, path: &Path) {
        self.form.show_edit_text(PROGRAM, &path.to_string_lossy());
        self.sync();
    }

    /// Named after the folders unless a name is typed. A new task makes up a run it missed.
    pub fn copies(&mut self, job: &Job) {
        let Some(helper) = self.helper.clone() else {
            return;
        };
        let f = &mut self.form;
        let last = (units::split_args(f.edit_text(ARGS)).ok()).and_then(|args| Job::wanted(&args));
        let name = f.edit_text(NAME).trim();
        let ours = name.is_empty() || last.is_some_and(|last| copy_name(&last) == name);
        f.show_edit_text(PROGRAM, &helper.to_string_lossy());
        f.show_edit_text(ARGS, &units::join_args(&job.args()));
        if ours {
            f.show_edit_text(NAME, &copy_name(job));
        }
        if self.editing.is_none() {
            f.set_check(MISSED, true);
        }
        self.sync();
    }

    pub fn dated(&mut self, date: Date) {
        self.form.show_edit_text(DATE, &date_text(date));
        self.sync();
    }

    /// The folder of the program typed, else home. The lookup stats, so run it off the loop.
    pub fn browse_dir(&self) -> impl FnOnce() -> PathBuf + Send + 'static {
        let typed = PathBuf::from(self.form.edit_text(PROGRAM).trim());
        move || {
            typed
                .parent()
                .filter(|d| d.is_absolute() && d.is_dir())
                .map(Path::to_path_buf)
                .unwrap_or_else(home)
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        let out = match ev {
            form::Event::Pressed(CANCEL) | form::Event::Cancel => return Outcome::Cancel,
            form::Event::Pressed(BROWSE) => return Outcome::Browse,
            form::Event::Pressed(COPY) => return Outcome::CopyFolder,
            form::Event::Pressed(CALENDAR) => {
                let typed = parse_date(self.form.edit_text(DATE));
                return Outcome::Calendar(typed.unwrap_or_else(|| next_day((self.clock)())));
            }
            form::Event::Pressed(CREATE) | form::Event::Default => match self.task() {
                Ok(t) if self.sent.is_none() => return Outcome::Create(t),
                _ => Outcome::Redraw,
            },
            // Pointer moves and blinks end here, and `sync` looks the program up on the disk.
            form::Event::None => return Outcome::None,
            form::Event::Redraw => return Outcome::Redraw,
            _ => Outcome::Redraw,
        };
        self.sync();
        out
    }
}

fn copy_name(job: &Job) -> String {
    let [folder, place] = [&job.from, &job.into].map(|p| {
        let name = p.file_name().unwrap_or(p.as_os_str());
        name.to_string_lossy().into_owned()
    });
    tr!("new-copy-name", folder = folder, place = place)
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn words(s: &Schedule, twelve: bool) -> String {
    let delay = units::LOGON_DELAY_S * 1_000_000;
    match s.calendar() {
        Some(spec) => model::calendar(&spec, twelve),
        None if *s == Schedule::AtStartup => model::once_per_startup(delay),
        None => model::after("OnStartupUSec", delay),
    }
}

pub fn problem(p: Problem) -> String {
    match p {
        Problem::Control => tr!("new-control"),
        Problem::Program => tr!("new-no-program"),
        Problem::Quote => tr!("new-quote"),
        Problem::Special => tr!("new-special"),
        Problem::Helper => tr!("new-no-helper"),
    }
}

pub fn now() -> Local {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let tm = reprisefs::locale::localtime(t);
    (
        tm.tm_year + 1900,
        tm.tm_mon as u32 + 1,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Local = (2026, 11, 26, 10, 30);

    fn typed(b: &mut NewTaskBox, id: &'static str, text: &str) {
        b.form.show_edit_text(id, text);
        b.sync();
    }

    fn pick(b: &mut NewTaskBox, kind: Kind) {
        b.form.set_combo(KIND, kind_row(kind));
        b.sync();
    }

    #[test]
    fn every_run_and_day_row_draws_whole_at_scale_1_and_2() {
        use reprisekit::interface::Interface;
        use reprisekit::raster::Canvas;
        reprisekit::pins::fonts();
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut cut = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100u32, 150, 200] {
                let forms = reprisekit::interfaces::theme_for(i).with_form_text(pct);
                let p = forms.paint();
                for s in [1, 2] {
                    for kind in KINDS {
                        let mut b = NewTaskBox::new(|| NOW, false);
                        pick(&mut b, kind);
                        let days = match kind {
                            Kind::Weekly => 7,
                            Kind::Monthly => LAST_DAY + 1,
                            _ => 1,
                        };
                        for day in 0..days {
                            if days > 1 {
                                b.form.set_combo(DAY, day);
                            }
                            let open = if days > 1 { DAY } else { KIND };
                            if let Some(c) = b.form.combo_mut(open) {
                                c.open = Some(c.selected);
                            }
                            let (w, h) = (
                                CLIENT.0 * pct as i32 / 100 + 200,
                                CLIENT.1 * pct as i32 / 100 + 200,
                            );
                            let mut c = Canvas::with_scale(w as u32, h as u32, s);
                            let (((), short), cuts) = reprisekit::pins::clipped_ink(|| {
                                reprisekit::pins::shortened_text(|| {
                                    form::draw(
                                        &mut c,
                                        &text,
                                        &p,
                                        &b.form,
                                        true,
                                        forms.fonts.size_px,
                                    )
                                })
                            });
                            cut.extend(cuts.into_iter().map(|c| (i, pct, s, c.text)));
                            cut.extend(short.into_iter().map(|c| (i, pct, s, c.text)));
                        }
                    }
                }
            }
        }
        assert_eq!(cut, Vec::new(), "(look, text size, scale, row cut or shortened)");
    }

    fn label(b: &NewTaskBox, id: &str) -> String {
        b.form.label(id).unwrap().to_string()
    }

    fn enabled(b: &NewTaskBox, id: &str) -> bool {
        b.form.enabled(id).unwrap()
    }

    const HELPER: &str = "/usr/bin/reprise-schedtasks";

    fn filled() -> NewTaskBox {
        let mut b = NewTaskBox::new(|| NOW, false);
        b.helper = Some(HELPER.into());
        typed(&mut b, NAME, "Back up");
        typed(&mut b, PROGRAM, "/bin/sh");
        typed(&mut b, ARGS, r#"-c "echo hi""#);
        b
    }

    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut skips = filled();
            pick(&mut skips, Kind::Monthly);
            skips.form.set_combo(DAY, 28);
            skips.sync();
            let copy = |into: &str| {
                let mut b = filled();
                b.helper = Some("/bin/sh".into());
                b.copies(&Job::new(Path::new("/home/ann/Old/Letters"), Path::new(into)));
                b
            };
            let (copies, inside) = (copy("/run/media/ann/STICK"), copy("/home/ann/Old"));
            assert_ne!(label(&copies, HINT), label(&inside, HINT));
            vec![
                ("new task".to_string(), NewTaskBox::new(|| NOW, true).form),
                ("short months".to_string(), skips.form),
                ("copy".to_string(), copies.form),
                ("copy into itself".to_string(), inside.form),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_name_another_task_has_is_refused_and_edit_keeps_its_own() {
        let taken = || vec!["Back up".to_string(), "Clean".to_string()];
        let mut b = filled().with_taken(taken());
        assert_eq!(label(&b, HINT), "Another task already has this name.");
        assert!(!enabled(&b, CREATE));
        for near in ["back UP", "Back  up", " Back up.. ", "Back up ."] {
            typed(&mut b, NAME, near);
            assert!(!enabled(&b, CREATE), "{near:?} reads the same");
        }
        typed(&mut b, NAME, "Back up 2");
        assert!(enabled(&b, CREATE));
        let task = filled().task().unwrap();
        let mut e = NewTaskBox::edit(|| NOW, false, "reprise-task-back-up.timer", &task)
            .with_taken(taken());
        assert!(enabled(&e, CREATE), "two that share a name already");
        typed(&mut e, NAME, "back up");
        assert!(enabled(&e, CREATE), "its own name in another case");
        typed(&mut e, NAME, "Clean");
        assert!(!enabled(&e, CREATE));
    }

    #[test]
    fn calendar_opens_on_the_date_typed_and_fills_the_field() {
        let mut b = filled();
        assert!(!enabled(&b, CALENDAR));
        pick(&mut b, Kind::Once);
        assert!(enabled(&b, CALENDAR));
        typed(&mut b, DATE, "2027-02-14");
        let open = form::Event::Pressed(CALENDAR);
        assert_eq!(b.event(open), Outcome::Calendar((2027, 2, 14)));
        typed(&mut b, DATE, "2027-02-");
        assert_eq!(b.event(open), Outcome::Calendar((2026, 11, 27)), "tomorrow");
        b.dated((2027, 3, 1));
        assert_eq!(b.form.edit_text(DATE), "2027-03-01");
        assert!(enabled(&b, CREATE));
    }

    #[test]
    fn create_greys_until_the_fields_make_a_task() {
        let mut b = NewTaskBox::new(|| NOW, false);
        let hint = |b: &NewTaskBox| reprisekit::interfaces::read_out(&b.form).concat();
        assert!(!enabled(&b, CREATE));
        assert_eq!(hint(&b), "Type a name for the task.");
        typed(&mut b, NAME, "Back up");
        assert_eq!(hint(&b), "Type the program to run, or Browse for it.");
        typed(&mut b, PROGRAM, "/no/such/program");
        assert_eq!(hint(&b), "Cannot find the program /no/such/program.");
        typed(&mut b, PROGRAM, "sh");
        typed(&mut b, ARGS, "\"open");
        assert_eq!(hint(&b), "An argument opens a quote it never closes, or ends in \\.");
        typed(&mut b, ARGS, "-c true");
        assert_eq!(hint(&b), "");
        assert!(enabled(&b, CREATE));
        let t = b.task().unwrap();
        assert!(t.program.is_absolute(), "a bare name found on PATH");
        assert_eq!(t.args, ["-c", "true"]);
        let tmp = tempfile::tempdir().unwrap();
        let program = tmp.path().join("run");
        std::fs::copy("/bin/sh", &program).unwrap();
        typed(&mut b, PROGRAM, &program.to_string_lossy());
        std::fs::remove_file(&program).unwrap();
        assert_eq!(b.event(form::Event::None), Outcome::None);
        assert_eq!(hint(&b), "", "a pointer move looks nothing up");
    }

    #[test]
    fn a_monthly_day_past_28_says_which_months_it_skips_and_last_day_runs_in_all() {
        let mut b = filled();
        pick(&mut b, Kind::Monthly);
        let mut hint_of = |row: usize| {
            b.form.set_combo(DAY, row);
            b.sync();
            assert!(enabled(&b, CREATE));
            label(&b, HINT)
        };
        assert_eq!(hint_of(27), "", "every month has day 28");
        assert_eq!(hint_of(28), "Months with no day 29 are skipped. Last day runs every month.");
        assert_eq!(hint_of(LAST_DAY), "");
        assert_eq!(b.schedule(), Ok(Schedule::MonthEnd { at: (9, 0) }));
        assert_eq!(label(&b, SETTING), "Last day of every month at 09:00");
        let task = b.task().unwrap();
        let e = NewTaskBox::edit(|| NOW, false, "reprise-task-back-up.timer", &task);
        assert_eq!(e.schedule(), Ok(task.schedule), "Edit opens on Last day");
    }

    #[test]
    fn each_run_row_shows_its_schedule_and_greys_the_rest() {
        let mut b = filled();
        let day = |d| model::day_name(d).unwrap();
        assert_eq!(label(&b, SETTING), "Every day at 09:00", "Daily at first");
        assert!(!enabled(&b, DAY) && !enabled(&b, DATE) && enabled(&b, TIME));
        pick(&mut b, Kind::Weekdays);
        assert!(!enabled(&b, DAY) && !enabled(&b, DATE) && enabled(&b, TIME));
        assert_eq!(label(&b, SETTING), "Weekdays at 09:00");
        pick(&mut b, Kind::Weekly);
        assert!(enabled(&b, DAY));
        b.form.set_combo(DAY, 2);
        b.sync();
        assert_eq!(label(&b, SETTING), format!("Every {} at 09:00", day("Wed")));
        pick(&mut b, Kind::Monthly);
        assert_eq!(label(&b, SETTING), "Day 1 of every month at 09:00");
        b.form.set_combo(DAY, 14);
        b.sync();
        assert_eq!(label(&b, SETTING), "Day 15 of every month at 09:00");
        pick(&mut b, Kind::Weekly);
        assert_eq!(
            label(&b, SETTING),
            format!("Every {} at 09:00", day("Wed")),
            "the weekday picked comes back"
        );
        assert!(enabled(&b, MISSED) && !b.task().unwrap().run_missed);
        b.form.set_check(MISSED, true);
        assert!(b.task().unwrap().run_missed);
        let why = |b: &NewTaskBox| b.form.item(MISSED).unwrap().tip.clone();
        assert_eq!(why(&b), None);
        pick(&mut b, Kind::Once);
        assert!(enabled(&b, DATE) && !enabled(&b, DAY));
        assert!(enabled(&b, MISSED) && b.task().unwrap().run_missed);
        assert_eq!(why(&b), None);
        assert_eq!(b.schedule().unwrap().setting(), "OnCalendar=2026-11-27 09:00:00", "tomorrow");
        pick(&mut b, Kind::Hourly);
        assert!(!enabled(&b, TIME) && !enabled(&b, DAY) && !enabled(&b, DATE));
        assert_eq!(label(&b, SETTING), "Every hour");
        assert!(enabled(&b, MISSED) && b.task().unwrap().run_missed);
        assert_eq!(why(&b), None);
        pick(&mut b, Kind::Minutes(15));
        assert!(!enabled(&b, TIME) && enabled(&b, MISSED));
        assert_eq!(label(&b, SETTING), "Every 15 minutes");
        assert_eq!(b.schedule(), Ok(Schedule::Minutes { every: 15 }));
        pick(&mut b, Kind::AtLogOn);
        assert!(!enabled(&b, TIME) && !enabled(&b, DATE) && !enabled(&b, MISSED));
        let at_log_on = "Tasks that run at log on are not run later.";
        assert_eq!(why(&b).as_deref(), Some(at_log_on));
        assert_eq!(label(&b, SETTING), "30 s after logging on");
        assert_eq!(label(&b, HINT), "", "the setting says when it runs");
        assert_eq!(
            b.event(form::Event::Pressed(CREATE)),
            Outcome::Create(NewTask {
                name: "Back up".into(),
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "echo hi".into()],
                schedule: Schedule::AtLogOn,
                run_missed: false,
            })
        );
        pick(&mut b, Kind::AtStartup);
        assert!(!enabled(&b, TIME) && !enabled(&b, DATE) && !enabled(&b, MISSED));
        assert_eq!(label(&b, SETTING), "Once per startup, 30 s after logging on");
        assert_eq!(label(&b, HINT), "");
        assert_eq!(b.schedule(), Ok(Schedule::AtStartup));
    }

    #[test]
    fn a_once_task_takes_a_real_date_still_to_come() {
        let mut b = filled();
        pick(&mut b, Kind::Once);
        for (date, hint) in [
            ("2026-02-29", "Type the date as 2026-12-31."),
            ("27.11.2026", "Type the date as 2026-12-31."),
            ("2026-11-26", "That time has passed."),
            ("2025-12-01", "That time has passed."),
            ("2028-02-29", ""),
        ] {
            typed(&mut b, DATE, date);
            assert_eq!(label(&b, HINT), hint, "{date}");
        }
        b.clock = || (2026, 11, 26, 8, 0);
        typed(&mut b, DATE, "2026-11-26");
        assert_eq!(label(&b, HINT), "", "an hour away");
        b.clock = || (2026, 11, 26, 9, 30);
        assert_eq!(
            b.event(form::Event::Pressed(CREATE)),
            Outcome::Redraw,
            "Create reads the clock again"
        );
        assert_eq!(label(&b, HINT), "That time has passed.");
        assert_eq!(next_day((2026, 12, 31, 0, 0)), (2027, 1, 1));
        assert_eq!(next_day((2028, 2, 28, 0, 0)), (2028, 2, 29));
    }

    #[test]
    fn a_program_path_systemd_refuses_is_told_before_create() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let mut b = filled();
        for name in ["Bob's backup.sh", "sync [nas].sh"] {
            let path = tmp.path().join(name);
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            b.browsed(&path);
            assert_eq!(
                label(&b, HINT),
                "The program's path cannot hold \\ \" ' * ? or [.",
                "{name}"
            );
            assert!(!enabled(&b, CREATE));
        }
    }

    #[test]
    fn edit_opens_on_the_task_and_gives_it_back_unchanged() {
        let schedules = [
            Schedule::Minutes { every: 10 },
            Schedule::Hourly,
            Schedule::Daily { at: (7, 45) },
            Schedule::Weekdays { at: (7, 45) },
            Schedule::Weekly { day: 4, at: (9, 5) },
            Schedule::Monthly { day: 28, at: (23, 0) },
            Schedule::MonthEnd { at: (23, 0) },
            Schedule::Once { date: (2027, 3, 1), at: (6, 0) },
            Schedule::AtLogOn,
            Schedule::AtStartup,
        ];
        for (schedule, run_missed) in schedules.into_iter().flat_map(|s| [(s, false), (s, true)]) {
            let task = NewTask {
                name: "Back up".into(),
                program: "/bin/sh".into(),
                args: vec!["-c".into(), "echo 'hi there'".into(), String::new()],
                schedule,
                run_missed: run_missed && schedule.catches_up(),
            };
            let mut b = NewTaskBox::edit(|| NOW, false, "reprise-task-back-up.timer", &task);
            b.helper = Some(HELPER.into());
            b.sync();
            assert_eq!(label(&b, HINT), "", "{schedule:?}");
            assert_eq!(
                b.event(form::Event::Pressed(CREATE)),
                Outcome::Create(task),
                "{schedule:?}"
            );
        }
    }

    #[test]
    fn once_per_startup_needs_the_helper_before_create() {
        for helper in [None, Some("/opt/x[1]/reprise-schedtasks")] {
            let mut b = filled();
            b.helper = helper.map(PathBuf::from);
            pick(&mut b, Kind::AtStartup);
            assert_eq!(
                label(&b, HINT),
                "A task run once per startup needs reprise-schedtasks on PATH.",
                "{helper:?}"
            );
            assert!(!enabled(&b, CREATE));
            pick(&mut b, Kind::AtLogOn);
            assert!(enabled(&b, CREATE), "the other rows need no helper");
        }
    }

    #[test]
    fn the_ready_copy_fills_the_task_and_refuses_a_place_in_the_folder_itself() {
        let helper = tempfile::NamedTempFile::new().expect("a file");
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(helper.path(), mode).expect("chmod");
        let mut b = NewTaskBox::new(|| NOW, false);
        b.helper = Some(helper.path().into());
        b.sync();
        assert_eq!(b.event(form::Event::Pressed(COPY)), Outcome::CopyFolder);
        let letters = Path::new("/home/ann/My Letters");
        let job = |into: &str| Job::new(letters, Path::new(into));
        b.copies(&job("/run/media/ann/STICK"));
        let task = b.task().expect("a whole task");
        assert_eq!(task.name, "Copy My Letters to STICK");
        assert_eq!(task.program, helper.path());
        assert_eq!(Job::wanted(&task.args), Some(job("/run/media/ann/STICK")));
        assert!(task.run_missed, "a day the computer was off is made up");
        assert_eq!(label(&b, HINT), "Copies new and changed files, and deletes none there.");
        let name = |b: &NewTaskBox| b.form.edit_text(NAME).to_string();
        for (into, named) in [
            ("/home/ann/My Letters/Old", "Copy My Letters to Old"),
            ("/home/ann", "Copy My Letters to ann"),
        ] {
            b.copies(&job(into));
            assert!(!enabled(&b, CREATE), "{into}");
            assert_eq!(label(&b, HINT), "A folder cannot be copied into itself.");
            assert_eq!(name(&b), named, "it follows the folders");
        }
        b.form.show_edit_text(NAME, "Every night");
        b.copies(&job("/run/media/ann/STICK"));
        assert_eq!(name(&b), "Every night", "a typed one stays");
        b.helper = None;
        b.sync();
        assert!(!enabled(&b, COPY), "nothing to run it with");
    }

    #[test]
    fn browse_fills_the_program() {
        let mut b = filled();
        assert_eq!(b.event(form::Event::Pressed(BROWSE)), Outcome::Browse);
        assert_eq!(b.browse_dir()(), PathBuf::from("/bin"));
        b.browsed(Path::new("/usr/bin/true"));
        assert_eq!(b.form.edit_text(PROGRAM), "/usr/bin/true");
        assert_eq!(b.event(form::Event::Cancel), Outcome::Cancel);
    }
}
