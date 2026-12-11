//! Details...: a modeless sheet per process with a tab per [`Tab`], filled from each sample's
//! [`read::Reading`] and the process's row. Once the process exits, as a zombie, the sheet
//! updates only its State, Run time and CPU; once it is gone, it says so in its title and State
//! row. Either way it keeps the last values.

mod host;
mod lists;
pub mod read;

use std::time::Instant;

use repriseapp::WinId;
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::raster::Rect;
use reprisekit::text::escape_mnemonic;
use reprisekit::tr;

use crate::procfs::IoBytes;
use crate::sample::{Key, ProcRow};
use read::{Got, Reading, Sandbox};

pub const CLIENT: (i32, i32) = (361, 452);

const LABEL_X: i32 = 21;
const VALUE_X: i32 = 112;
const RIGHT: i32 = 339;
const TOP: i32 = 44;
const PITCH: i32 = 19;
const FIELD_H: i32 = 21;
const CMDLINE_H: i32 = 70;

const GROUP_X: i32 = 15;
const GROUP_W: i32 = 331;
const GROUP_PITCH: i32 = 18;
const GROUP_LABEL_X: i32 = 27;
const GROUP_VALUE_X: i32 = 150;
const GROUP_VALUE_W: i32 = 184;

pub const PARENT: &str = "parent";
const EXE: &str = "exe";
const CWD: &str = "cwd";
const CMDLINE: &str = "cmdline";

/// The sheet's tabs, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    General,
    Performance,
    Threads,
    Files,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::General, Tab::Performance, Tab::Threads, Tab::Files];

    fn label(self) -> String {
        match self {
            Tab::General => tr!("details-tab-general"),
            Tab::Performance => tr!("details-tab-performance"),
            Tab::Threads => tr!("details-tab-threads"),
            Tab::Files => tr!("details-tab-files"),
        }
    }

    fn page(self) -> Form {
        match self {
            Tab::General => general_page(),
            Tab::Performance => performance_page(),
            // The page's list is drawn over it ([`lists`]).
            Tab::Threads | Tab::Files => Form::new(Vec::new()),
        }
    }
}

/// What a sheet's event asks of its host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Close,
    /// The parent link: open the parent's sheet.
    OpenParent(Key),
}

pub struct Sheet {
    pub win: WinId,
    pub key: Key,
    pub name: String,
    pub sheet: PropSheet,
    pub ended: bool,
    /// A reading showed its memory: one without is of a process that has exited.
    had_memory: bool,
    /// A reading came in, so one of an exited process keeps the values shown.
    had_reading: bool,
    /// The last reading showed the process exited.
    exited: bool,
    /// The parent as last read, which its link opens.
    parent: Option<Key>,
    /// The storage bytes at the last reading and when, for the rates.
    io: Option<(Instant, IoBytes)>,
    lists: lists::Lists,
}

impl Sheet {
    /// The sheet for `row`, its values blank until the first reading.
    pub fn new(win: WinId, row: &ProcRow) -> Sheet {
        let labels: Vec<String> = Tab::ALL.iter().map(|t| t.label()).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let pages = Tab::ALL.iter().map(|t| t.page()).collect();
        let mut s = Sheet {
            win,
            key: (row.pid, row.start),
            name: String::new(),
            sheet: propsheet::close_only(&labels, pages, CLIENT),
            ended: false,
            had_memory: false,
            had_reading: false,
            exited: false,
            parent: None,
            io: None,
            lists: lists::Lists::new(),
        };
        for page in &mut s.sheet.pages {
            page.focus_id(propsheet::OK);
        }
        s.show_row(row, None);
        s
    }

    pub fn title(&self) -> String {
        tr!(
            "details-title",
            name = self.name.clone(),
            pid = self.key.0,
            ended = if self.ended { "yes" } else { "no" }
        )
    }

    fn page(&mut self, tab: Tab) -> &mut Form {
        let i = Tab::ALL.iter().position(|t| *t == tab).unwrap_or(0);
        &mut self.sheet.pages[i]
    }

    /// The process's row in the last sample, and its parent's when listed: name, user, CPU and
    /// GPU.
    pub fn show_row(&mut self, row: &ProcRow, parent: Option<&ProcRow>) {
        self.name = crate::apptree::role_name(row);
        self.parent = parent.map(|p| (p.pid, p.start));
        let name = escape_mnemonic(&self.name);
        let g = self.page(Tab::General);
        g.set_text("name", &name);
        g.set_text("pid", &row.pid.to_string());
        g.set_text("user", &escape_mnemonic(&row.user));
        let link = match parent {
            Some(p) => tr!(
                "details-parent",
                name = crate::apptree::role_name(p),
                pid = p.pid
            ),
            None if row.ppid == 0 => tr!("details-parent-none"),
            None => tr!("details-parent-pid", pid = row.ppid),
        };
        if let Some(Item {
            control: Control::Link { label, enabled, .. },
            ..
        }) = g.item_mut(PARENT)
        {
            *label = link;
            *enabled = parent.is_some();
        }
        let p = self.page(Tab::Performance);
        p.set_text("cpu", &percent(row.cpu));
        p.set_text(
            "gpu",
            &row.gpu.map(|g| percent(g * 100.0)).unwrap_or_default(),
        );
        let gpu_mem = row.gpu_mem.map(|b| crate::kb_text(b / 1024));
        p.set_text("gpu_mem", &gpu_mem.unwrap_or_default());
    }

    /// The process's row in a sample that brought no reading: [`Self::show_row`], or only its CPU
    /// once the last reading showed it exited, as [`Self::update`] keeps an exited process.
    pub fn follow_row(&mut self, row: &ProcRow, parent: Option<&ProcRow>) {
        if self.exited {
            self.page(Tab::Performance)
                .set_text("cpu", &percent(row.cpu));
        } else {
            self.show_row(row, parent);
        }
    }

    /// A sample's reading taken at `now`, with the process's row and its parent's when listed.
    /// A process that has exited updates only its State, Run time and CPU, past a first reading.
    pub fn update(
        &mut self,
        now: Instant,
        r: &Reading,
        row: Option<&ProcRow>,
        parent: Option<&ProcRow>,
    ) {
        let memory = r.status.rss.is_some();
        let exited = matches!(r.state, 'Z' | 'X') || (self.had_memory && !memory);
        self.had_memory |= memory;
        self.exited = exited;
        let first = !std::mem::replace(&mut self.had_reading, true);
        if !exited || first {
            if let Some(row) = row {
                self.show_row(row, parent);
            }
            self.show(now, r);
            return;
        }
        let g = self.page(Tab::General);
        g.set_text("state", &state_text(r.state));
        g.set_text("run_time", &crate::perf::uptime_text(r.run_secs));
        if let Some(row) = row {
            self.page(Tab::Performance)
                .set_text("cpu", &percent(row.cpu));
        }
    }

    /// The reading taken at `now`.
    pub fn show(&mut self, now: Instant, r: &Reading) {
        let g = self.page(Tab::General);
        g.set_text("started", &r.started.map(started_text).unwrap_or_default());
        g.set_text("run_time", &crate::perf::uptime_text(r.run_secs));
        g.set_text("state", &state_text(r.state));
        g.set_text(
            "priority",
            &tr!(
                "details-priority-value",
                priority = r.priority,
                nice = r.nice
            ),
        );
        set_field(g, EXE, &got_path(&r.exe));
        set_field(g, CWD, &got_path(&r.cwd));
        if let Some(Item {
            control: Control::Memo(m),
            ..
        }) = g.item_mut(CMDLINE)
        {
            let words: Vec<String> = r.argv.iter().map(|a| shell_word(a)).collect();
            m.show_text(&words.join(" \n"));
        }
        g.set_text(
            "unit",
            &escape_mnemonic(r.unit.as_deref().unwrap_or_default()),
        );
        g.set_text("sandbox", &got(&r.sandbox, sandbox_text));
        let rates = match (self.io, &r.io) {
            (Some((then, prev)), Got::Value(io)) => {
                let secs = now.saturating_duration_since(then).as_secs_f64();
                let rate = |a: u64, b: u64| (a.saturating_sub(b) as f64 / secs) as u64;
                (secs > 0.0).then(|| (rate(io.read, prev.read), rate(io.write, prev.write)))
            }
            _ => None,
        };
        let (read_rate, write_rate) = rates.unwrap_or_default();
        self.io = match r.io {
            Got::Value(io) => Some((now, io)),
            _ => None,
        };
        let p = self.page(Tab::Performance);
        p.set_text("user_time", &crate::perf::uptime_text(r.user_secs));
        p.set_text("system_time", &crate::perf::uptime_text(r.system_secs));
        let kb = |v: Option<u64>| v.map(crate::kb_text).unwrap_or_default();
        // Resident comes from smaps_rollup with Private and Shared, so they add up to it; from
        // status where the rollup is refused.
        let resident = match &r.rollup {
            Got::Value(m) => Some(m.rss),
            _ => r.status.rss,
        };
        p.set_text("resident", &kb(resident));
        p.set_text("private", &got(&r.rollup, |m| crate::kb_text(m.private)));
        p.set_text("proportional", &got(&r.rollup, |m| crate::kb_text(m.pss)));
        p.set_text("shared", &got(&r.rollup, |m| crate::kb_text(m.shared)));
        p.set_text("swap", &kb(r.status.swap));
        p.set_text("peak", &kb(r.status.peak));
        p.set_text(
            "faults",
            &tr!("details-faults-value", minor = r.minflt, major = r.majflt),
        );
        let io = |total: fn(&IoBytes) -> u64, rate: u64| {
            got(&r.io, |io| {
                tr!(
                    "details-io-value",
                    total = crate::kb_text(total(io) / 1024),
                    rate = crate::columns::rate_text(rate)
                )
            })
        };
        p.set_text("disk_read", &io(|io| io.read, read_rate));
        p.set_text("disk_write", &io(|io| io.write, write_rate));
        let oom = r.oom_score.map(|s| crate::count_text(u64::from(s)));
        p.set_text("oom", &oom.unwrap_or_default());
        let open = self.list_tab();
        (self.lists).put(&r.threads, &r.files, r.cpu_total, open);
    }

    /// The process ended: the State row and the title say so; the rest keeps its last values.
    pub fn end(&mut self) {
        self.ended = true;
        self.page(Tab::General)
            .set_text("state", &tr!("details-state-ended"));
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        match ev {
            propsheet::Event::Ok | propsheet::Event::Cancel => Outcome::Close,
            propsheet::Event::Page(_, form::Event::Pressed(PARENT)) => {
                self.parent.map_or(Outcome::Redraw, Outcome::OpenParent)
            }
            propsheet::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

/// `v`'s text, or Access denied where `/proc` refused it; blank where the process has none.
fn got<T>(v: &Got<T>, text: impl FnOnce(&T) -> String) -> String {
    match v {
        Got::Value(v) => text(v),
        Got::Denied => tr!("details-denied"),
        Got::Absent => String::new(),
    }
}

/// A path through [`read::printable`]: a file's name may hold newlines or bidi marks.
fn got_path(v: &Got<std::path::PathBuf>) -> String {
    got(v, |p: &std::path::PathBuf| {
        read::printable(&p.to_string_lossy())
    })
}

/// A share in percent, rounded: "12%".
fn percent(v: f64) -> String {
    tr!("details-percent", percent = v.round() as u64)
}

/// `secs` since the epoch in the locale's date and time.
fn started_text(secs: u64) -> String {
    let tm = reprisefs::locale::localtime(secs as i64);
    let is_12h = reprisefs::locale::is_12h();
    tr!(
        "details-date-time",
        date = reprisefs::locale::short_date(&tm),
        time = reprisefs::locale::strftime(&tm, reprisefs::locale::clock_format(is_12h, true))
            .trim()
            .to_string()
    )
}

/// A `stat` state letter as words.
fn state_text(state: char) -> String {
    let s = match state {
        'R' => "running",
        'S' => "sleeping",
        'D' => "disk",
        'T' => "stopped",
        't' => "traced",
        'Z' => "zombie",
        'I' | 'P' => "idle",
        'X' => return tr!("details-state-ended"),
        _ => "other",
    };
    tr!("details-state", state = s)
}

fn sandbox_text(s: &Sandbox) -> String {
    let (kind, app) = match s {
        Sandbox::None => ("none", None),
        Sandbox::Flatpak(None) => ("flatpak", None),
        Sandbox::Flatpak(Some(app)) => ("flatpak-app", Some(app)),
        Sandbox::Snap(None) => ("snap", None),
        Sandbox::Snap(Some(app)) => ("snap-app", Some(app)),
        Sandbox::Container => ("container", None),
        Sandbox::Namespace => ("namespace", None),
    };
    let app = app.cloned().unwrap_or_default();
    escape_mnemonic(&tr!("details-sandbox", kind = kind, app = app))
}

/// `arg` as a POSIX shell reads it back: as is when it holds nothing a shell treats specially,
/// else in single quotes, or `$'...'` when it holds a control character.
fn shell_word(arg: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "_@%+=:,./-".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        return arg.to_string();
    }
    if !arg.chars().any(char::is_control) {
        return format!("'{}'", arg.replace('\'', r"'\''"));
    }
    let mut out = String::from("$'");
    for c in arg.chars() {
        match c {
            '\'' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str(r"\n"),
            '\t' => out.push_str(r"\t"),
            c if u32::from(c) < 0x80 && c.is_control() => {
                out.push_str(&format!(r"\x{:02x}", u32::from(c)));
            }
            c if c.is_control() => out.push_str(&format!(r"\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// Puts `text` in read-only field `id`, leaving its caret and selection while it holds it.
fn set_field(page: &mut Form, id: &str, text: &str) {
    if let Some(Item {
        control: Control::Edit { edit, first, .. },
        ..
    }) = page.item_mut(id)
        && edit.text() != text
    {
        *edit = reprisekit::textedit::TextEdit::new(text, false);
        edit.set_read_only(true);
        first.set(0);
    }
}

/// A label (`ids.0`) and its value (`ids.1`) at `y` on the General page.
fn pair(items: &mut Vec<Item>, y: i32, ids: (&'static str, &'static str), label: String) {
    items.push(Item::label_at(ids.0, LABEL_X, y, VALUE_X - LABEL_X, &label));
    items.push(Item::label_at(ids.1, VALUE_X, y, RIGHT - VALUE_X, ""));
}

fn general_page() -> Form {
    let mut items = Vec::new();
    let y = |i: i32| TOP + i * PITCH;
    pair(&mut items, y(0), ("name_l", "name"), tr!("details-name"));
    pair(&mut items, y(1), ("pid_l", "pid"), tr!("details-pid"));
    let w = RIGHT - VALUE_X;
    let parent_l = tr!("details-parent-label");
    items.push(Item::label_at(
        "parent_l",
        LABEL_X,
        y(2),
        VALUE_X - LABEL_X,
        &parent_l,
    ));
    items.push(Item::link_at(PARENT, VALUE_X, y(2), w, ""));
    pair(&mut items, y(3), ("user_l", "user"), tr!("details-user"));
    pair(
        &mut items,
        y(4),
        ("started_l", "started"),
        tr!("details-started"),
    );
    pair(
        &mut items,
        y(5),
        ("run_time_l", "run_time"),
        tr!("details-run-time"),
    );
    pair(
        &mut items,
        y(6),
        ("state_l", "state"),
        tr!("details-state-label"),
    );
    pair(
        &mut items,
        y(7),
        ("priority_l", "priority"),
        tr!("details-priority"),
    );
    let sep1 = y(8) + 4;
    items.push(Item::rule(
        "sep1",
        Rect::new(LABEL_X, sep1, w + VALUE_X - LABEL_X, 2),
    ));
    let fy = |i: i32| sep1 + 10 + i * (FIELD_H + 3);
    for (i, (label_id, id, label)) in [
        ("exe_l", EXE, tr!("details-program-file")),
        ("cwd_l", CWD, tr!("details-working-folder")),
    ]
    .into_iter()
    .enumerate()
    {
        let fy = fy(i as i32);
        items.push(Item::label_at(
            label_id,
            LABEL_X,
            fy + 3,
            VALUE_X - LABEL_X,
            &label,
        ));
        items.push(Item::edit(id, Rect::new(VALUE_X, fy, w, FIELD_H), "", true).read_only());
    }
    let cmd_y = fy(2);
    let cmd_l = tr!("details-command-line");
    items.push(Item::label_at(
        "cmdline_l",
        LABEL_X,
        cmd_y + 3,
        VALUE_X - LABEL_X,
        &cmd_l,
    ));
    // Each argument takes a row of its own, quoted for a shell; the breaks are soft, so a copy
    // joins them with spaces into a command line that runs.
    let mut memo =
        Item::memo(CMDLINE, Rect::new(VALUE_X, cmd_y, w, CMDLINE_H), "", true).read_only();
    if let Control::Memo(m) = &mut memo.control {
        m.edit.set_soft_breaks(true);
    }
    items.push(memo);
    let sep2 = cmd_y + CMDLINE_H + 10;
    items.push(Item::rule(
        "sep2",
        Rect::new(LABEL_X, sep2, w + VALUE_X - LABEL_X, 2),
    ));
    pair(
        &mut items,
        sep2 + 10,
        ("unit_l", "unit"),
        tr!("details-unit"),
    );
    let sandbox = tr!("details-sandbox-label");
    pair(
        &mut items,
        sep2 + 10 + PITCH,
        ("sandbox_l", "sandbox"),
        sandbox,
    );
    Form::new(items)
}

/// A group box `ids.0` titled `title` from `y`, holding a row per `(label id, value id, label)`;
/// the y under it.
fn group(
    items: &mut Vec<Item>,
    id: &'static str,
    y: i32,
    title: String,
    rows: Vec<(&'static str, &'static str, String)>,
) -> i32 {
    let h = rows.len() as i32 * GROUP_PITCH + 22;
    items.push(Item::group(id, Rect::new(GROUP_X, y, GROUP_W, h), &title));
    for (k, (label_id, id, label)) in rows.into_iter().enumerate() {
        let ry = y + 18 + k as i32 * GROUP_PITCH;
        let label_w = GROUP_VALUE_X - GROUP_LABEL_X;
        items.push(Item::label_at(label_id, GROUP_LABEL_X, ry, label_w, &label));
        items.push(Item::value_at(id, GROUP_VALUE_X, ry, GROUP_VALUE_W, ""));
    }
    y + h + 8
}

fn performance_page() -> Form {
    let mut items = Vec::new();
    let cpu = vec![
        ("cpu_l", "cpu", tr!("details-cpu-usage")),
        ("user_time_l", "user_time", tr!("details-user-time")),
        ("system_time_l", "system_time", tr!("details-system-time")),
    ];
    let y = group(&mut items, "cpu_g", 40, tr!("details-group-cpu"), cpu);
    let memory = vec![
        ("resident_l", "resident", tr!("details-resident")),
        ("private_l", "private", tr!("details-private")),
        (
            "proportional_l",
            "proportional",
            tr!("details-proportional"),
        ),
        ("shared_l", "shared", tr!("details-shared")),
        ("swap_l", "swap", tr!("details-swap")),
        ("peak_l", "peak", tr!("details-peak")),
    ];
    let y = group(
        &mut items,
        "memory_g",
        y,
        tr!("details-group-memory"),
        memory,
    );
    let activity = vec![
        ("faults_l", "faults", tr!("details-faults")),
        ("disk_read_l", "disk_read", tr!("details-disk-read")),
        ("disk_write_l", "disk_write", tr!("details-disk-write")),
        ("gpu_l", "gpu", tr!("details-gpu")),
        ("gpu_mem_l", "gpu_mem", tr!("details-gpu-memory")),
        ("oom_l", "oom", tr!("details-oom")),
    ];
    group(
        &mut items,
        "activity_g",
        y,
        tr!("details-group-activity"),
        activity,
    );
    Form::new(items)
}

#[cfg(test)]
mod tests;
