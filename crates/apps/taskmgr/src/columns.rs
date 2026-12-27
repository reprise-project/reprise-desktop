//! What the lists whose columns a person picks share ([`Cols`], [`Shown`]), and the Processes
//! page's columns: one is a row in its [`Cols::SPECS`], an arm in [`text`] and one in [`order`].

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;

use repriseapp::Ctx;
use reprisekit::controls::listview::{self, ListView, Rows};
use reprisekit::tr;

use crate::kb_text;
use crate::sample::{Io, ProcRow};
use crate::state::Sort;

/// In the order they show by default. The first always shows, first.
pub trait Cols: Copy + Eq + Hash + 'static {
    const SPECS: &'static [Spec<Self>];

    /// What a column shows whole at its least width; empty where a cell can have any length.
    fn widest(self) -> Vec<String>;
}

/// systemd sets the kernel's `pid_max` to 4194304.
pub fn widest_pid() -> Vec<String> {
    vec!["4194304".into()]
}

/// Under 10 GB/s.
pub fn widest_rate() -> Vec<String> {
    vec![rate_text(9_999_999 * 1024)]
}

/// Under 100 GB.
pub fn widest_amount() -> Vec<String> {
    vec![kb_text(99_999_999)]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Drawn as a figure, but a first click on its title sorts it ascending, as a text.
    Id,
    Figure,
    /// Bare whole percents.
    Percent,
}

type Words = fn() -> String;

pub struct Spec<C> {
    pub col: C,
    /// In the state file.
    pub key: &'static str,
    /// 100% px.
    pub width: i32,
    pub kind: Kind,
    pub title: Words,
    /// Its check box in Select Columns.
    pub label: Words,
    pub shown: bool,
}

impl<C: Copy> Spec<C> {
    pub const fn new(col: C, key: &'static str, width: i32, kind: Kind, title: Words) -> Self {
        Spec { col, key, width, kind, title, label: title, shown: false }
    }

    pub const fn label(self, label: Words) -> Self {
        Spec { label, ..self }
    }

    pub const fn shown(self) -> Self {
        Spec { shown: true, ..self }
    }
}

/// `col`'s row in its table.
pub fn at<C: Cols>(col: C) -> usize {
    C::SPECS.iter().position(|s| s.col == col).expect("every column has a row")
}

pub fn spec<C: Cols>(col: C) -> &'static Spec<C> {
    &C::SPECS[at(col)]
}

/// `col`'s least width, in 100% px.
pub fn least<C: Cols>(col: C, ctx: &Ctx) -> i32 {
    let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
    let widest = col.widest();
    let widths = widest.iter().map(|text| listview::cell_width(text, &ctx.text, px, u));
    widths.fold(spec(col).width, i32::max)
}

pub fn by_key<C: Cols>(key: &str) -> Option<C> {
    C::SPECS.iter().find(|s| s.key == key).map(|s| s.col)
}

/// The sort after a click on `col`'s title.
pub fn turned<C: PartialEq>((old, asc): (C, bool), col: C, ascending: bool) -> (C, bool) {
    let ascending = if old == col { !asc } else { ascending };
    (col, ascending)
}

pub struct Shown<C> {
    pub order: Vec<C>,
    pub sort: (C, bool),
    /// Those the user set, in 100% px, a hidden column's too.
    pub widths: HashMap<C, i32>,
}

impl<C: Cols> Shown<C> {
    pub fn new() -> Shown<C> {
        let order = C::SPECS.iter().filter(|s| s.shown).map(|s| s.col).collect();
        Shown { order, sort: (C::SPECS[0].col, true), widths: HashMap::new() }
    }

    /// Each once, the first column first whether picked or not. The sort falls back to it when
    /// its own goes.
    pub fn set(&mut self, picked: impl IntoIterator<Item = C>) {
        let first = C::SPECS[0].col;
        let mut seen = HashSet::new();
        self.order = std::iter::once(first).chain(picked).filter(|c| seen.insert(*c)).collect();
        if !self.order.contains(&self.sort.0) {
            self.sort = (first, true);
        }
    }

    pub fn show<R: Rows>(&self, v: &mut ListView<R>) {
        let column = |&c: &C| {
            let s = spec(c);
            let own = self.widths.get(&c).copied();
            let (right, percent) = (s.kind != Kind::Text, s.kind == Kind::Percent);
            let col = listview::Column::new(&(s.title)(), s.width);
            listview::Column { width: own.unwrap_or(s.width), own, right, percent, ..col }
        };
        v.columns = self.order.iter().map(column).collect();
        v.sort = (self.order.iter().position(|&c| c == self.sort.0)).map(|i| (i, self.sort.1));
    }

    /// Keeps the widths the user gave the columns, but not the one at `filler`, which fills the
    /// rest. True when one is new.
    pub fn note<R: Rows>(&mut self, filler: usize, v: &mut ListView<R>) -> bool {
        v.columns[filler].own = None;
        let own = self.order.iter().zip(&v.columns).filter_map(|(&c, col)| Some((c, col.own?)));
        own.fold(false, |new, (c, w)| new | (self.widths.insert(c, w) != Some(w)))
    }

    /// Never takes a width back: a title with a figure keeps its widest.
    pub fn fit_least<R: Rows>(&self, v: &mut ListView<R>, ctx: &Ctx) {
        for (&c, col) in self.order.iter().zip(&mut v.columns) {
            col.least = col.least.max(least(c, ctx));
        }
    }

    /// After a click on the title at `i`.
    pub fn sort_by<R: Rows>(&mut self, i: usize, v: &mut ListView<R>) {
        let col = self.order[i];
        self.sort = turned(self.sort, col, matches!(spec(col).kind, Kind::Text | Kind::Id));
        v.sort = Some((i, self.sort.1));
    }

    /// `order` and `widths` by the keys, None for the default order.
    pub fn restore(
        &mut self,
        order: &Option<Vec<String>>,
        sort: &Option<Sort>,
        widths: &BTreeMap<String, i32>,
    ) {
        self.sort = Sort::find(sort, by_key).unwrap_or(self.sort);
        let kept = order.as_ref().map(|o| o.iter().filter_map(|k| by_key(k)).collect());
        self.set(kept.unwrap_or_else(|| self.order.clone()));
        self.widths =
            widths.iter().filter_map(|(k, &w)| Some((by_key(k)?, kept_width(w)))).collect();
    }

    /// What [`Shown::restore`] takes.
    pub fn kept(&self) -> (Option<Vec<String>>, Option<Sort>, BTreeMap<String, i32>) {
        let keys = |s: &Shown<C>| s.order.iter().map(|&c| spec(c).key.to_string()).collect();
        let order: Vec<String> = keys(self);
        let sort = Sort::new(spec(self.sort.0).key, self.sort.1);
        let widths = self.widths.iter().map(|(&c, &w)| (spec(c).key.to_string(), w)).collect();
        ((order != keys(&Shown::new())).then_some(order), Some(sort), widths)
    }
}

/// A column width from the state file, held to what a list can lay out and sum.
pub fn kept_width(w: i32) -> i32 {
    w.clamp(listview::MIN_COL_W, 10_000)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Name,
    Pid,
    User,
    Cpu,
    Memory,
    Threads,
    Disk,
    DiskRead,
    DiskWrite,
    DiskReadTotal,
    DiskWriteTotal,
    Gpu,
    GpuMemory,
    Connections,
    TcpIn,
    TcpOut,
    CommandLine,
}

impl Column {
    pub fn reads_drm(self) -> bool {
        matches!(self, Column::Gpu | Column::GpuMemory)
    }

    pub fn reads_net(self) -> bool {
        matches!(self, Column::Connections | Column::TcpIn | Column::TcpOut)
    }

    /// Its value comes from `/proc/<pid>/io`.
    pub fn reads_disk(self) -> bool {
        matches!(
            self,
            Column::Disk
                | Column::DiskRead
                | Column::DiskWrite
                | Column::DiskReadTotal
                | Column::DiskWriteTotal
        )
    }
}

use Kind::{Figure, Percent, Text};

impl Cols for Column {
    const SPECS: &'static [Spec<Self>] = &[
        Spec::new(Self::Name, "name", 112, Text, || tr!("col-name")).shown(),
        Spec::new(Self::Pid, "pid", 48, Text, || tr!("col-pid")).label(|| tr!("pick-pid")).shown(),
        Spec::new(Self::User, "user", 72, Text, || tr!("col-user")).shown(),
        Spec::new(Self::Cpu, "cpu", 56, Percent, || tr!("col-cpu"))
            .label(|| tr!("pick-cpu"))
            .shown(),
        Spec::new(Self::Memory, "memory", 72, Figure, || tr!("col-memory"))
            .label(|| tr!("pick-memory"))
            .shown(),
        Spec::new(Self::Threads, "threads", 56, Figure, || tr!("details-tab-threads"))
            .label(|| tr!("pick-threads")),
        Spec::new(Self::Disk, "disk", 72, Figure, || tr!("col-disk")).label(|| tr!("pick-disk")),
        Spec::new(Self::DiskRead, "disk_read", 80, Figure, || tr!("col-disk-read"))
            .label(|| tr!("pick-disk-read")),
        Spec::new(Self::DiskWrite, "disk_write", 80, Figure, || tr!("col-disk-write"))
            .label(|| tr!("pick-disk-write")),
        Spec::new(Self::DiskReadTotal, "disk_read_total", 96, Figure, || {
            tr!("col-disk-read-total")
        }),
        Spec::new(Self::DiskWriteTotal, "disk_write_total", 96, Figure, || {
            tr!("col-disk-write-total")
        }),
        Spec::new(Self::Gpu, "gpu", 48, Percent, || tr!("col-gpu")).label(|| tr!("pick-gpu")),
        Spec::new(Self::GpuMemory, "gpu_memory", 72, Figure, || tr!("col-gpu-memory"))
            .label(|| tr!("pick-gpu-memory")),
        Spec::new(Self::Connections, "connections", 72, Figure, || tr!("col-connections")),
        Spec::new(Self::TcpIn, "tcp_in", 72, Figure, || tr!("col-tcp-in"))
            .label(|| tr!("pick-tcp-in")),
        Spec::new(Self::TcpOut, "tcp_out", 72, Figure, || tr!("col-tcp-out"))
            .label(|| tr!("pick-tcp-out")),
        Spec::new(Self::CommandLine, "command_line", 200, Text, || tr!("col-cmdline")),
    ];

    fn widest(self) -> Vec<String> {
        match self {
            Self::Pid => widest_pid(),
            Self::Memory | Self::DiskReadTotal | Self::DiskWriteTotal | Self::GpuMemory => {
                widest_amount()
            }
            Self::Disk | Self::DiskRead | Self::DiskWrite | Self::TcpIn | Self::TcpOut => {
                widest_rate()
            }
            Self::Name
            | Self::User
            | Self::Cpu
            | Self::Threads
            | Self::Gpu
            | Self::Connections
            | Self::CommandLine => Vec::new(),
        }
    }
}

/// The name in brackets for a process with no arguments (a kernel thread, a zombie).
pub fn command_line(p: &ProcRow) -> String {
    if p.cmdline.is_empty() { format!("[{}]", p.name) } else { p.cmdline.clone() }
}

pub fn rate_text(bytes: u64) -> String {
    tr!("rate-kbs", kb = bytes / 1024)
}

pub fn text(col: Column, p: &ProcRow) -> String {
    let total: fn(u64) -> String = |bytes| kb_text(bytes / 1024);
    let io = |figure: fn(Io) -> u64, text: fn(u64) -> String| {
        p.io.map(|io| text(figure(io))).unwrap_or_default()
    };
    match col {
        Column::Name => p.name.clone(),
        Column::Pid => p.pid.to_string(),
        Column::User => p.user.clone(),
        Column::Cpu => format!("{:02}", p.cpu.round() as u64),
        Column::Memory => kb_text(p.mem_kb),
        Column::Threads => p.threads.to_string(),
        Column::Disk => io(Io::rate, rate_text),
        Column::DiskRead => io(|io| io.read_rate, rate_text),
        Column::DiskWrite => io(|io| io.write_rate, rate_text),
        Column::DiskReadTotal => io(|io| io.read, total),
        Column::DiskWriteTotal => io(|io| io.write, total),
        Column::Gpu => {
            (p.gpu).map(|g| format!("{:02}", (g * 100.0).round() as u64)).unwrap_or_default()
        }
        Column::GpuMemory => (p.gpu_mem).map(|b| kb_text(b / 1024)).unwrap_or_default(),
        Column::Connections => (p.net).map(|n| tr!("count", n = n.sockets)).unwrap_or_default(),
        Column::TcpIn => (p.net).map(|n| rate_text(n.tcp_in)).unwrap_or_default(),
        Column::TcpOut => (p.net).map(|n| rate_text(n.tcp_out)).unwrap_or_default(),
        Column::CommandLine => command_line(p),
    }
}

fn order(col: Column, a: &ProcRow, b: &ProcRow) -> Ordering {
    let io = |figure: fn(Io) -> u64| a.io.map(figure).cmp(&b.io.map(figure));
    match col {
        Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        Column::Pid => a.pid.cmp(&b.pid),
        Column::User => a.user.cmp(&b.user),
        Column::Cpu => a.cpu.total_cmp(&b.cpu),
        Column::Memory => a.mem_kb.cmp(&b.mem_kb),
        Column::Threads => a.threads.cmp(&b.threads),
        Column::Disk => io(Io::rate),
        Column::DiskRead => io(|io| io.read_rate),
        Column::DiskWrite => io(|io| io.write_rate),
        Column::DiskReadTotal => io(|io| io.read),
        Column::DiskWriteTotal => io(|io| io.write),
        Column::Gpu => (a.gpu.unwrap_or(-1.0)).total_cmp(&b.gpu.unwrap_or(-1.0)),
        Column::GpuMemory => a.gpu_mem.cmp(&b.gpu_mem),
        Column::Connections | Column::TcpIn | Column::TcpOut => {
            let figure = |p: &ProcRow| {
                p.net.map(|n| match col {
                    Column::Connections => u64::from(n.sockets),
                    Column::TcpIn => n.tcp_in,
                    _ => n.tcp_out,
                })
            };
            figure(a).cmp(&figure(b))
        }
        Column::CommandLine => command_line(a).cmp(&command_line(b)),
    }
}

/// Equal rows sort by pid.
pub fn sort(rows: &mut [ProcRow], col: Column, ascending: bool) {
    rows.sort_by(|a, b| {
        let o = order(col, a, b);
        let o = if ascending { o } else { o.reverse() };
        o.then(a.pid.cmp(&b.pid))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: i32, name: &str, cpu: f64, mem_kb: u64) -> ProcRow {
        ProcRow { pid, name: name.into(), cpu, mem_kb, ..Default::default() }
    }

    #[test]
    fn rows_sort_by_any_column_and_ties_by_pid() {
        let mut rows =
            vec![row(3, "bash", 2.0, 10), row(1, "Xwayland", 2.0, 500), row(2, "agent", 9.0, 30)];
        let pids = |r: &[ProcRow]| r.iter().map(|p| p.pid).collect::<Vec<_>>();
        sort(&mut rows, Column::Name, true);
        assert_eq!(pids(&rows), [2, 3, 1], "names compare case-insensitively");
        sort(&mut rows, Column::Cpu, false);
        assert_eq!(pids(&rows), [2, 1, 3], "equal shares fall back to the pid");
        sort(&mut rows, Column::Memory, true);
        assert_eq!(pids(&rows), [3, 2, 1]);
        sort(&mut rows, Column::Pid, false);
        assert_eq!(pids(&rows), [3, 2, 1]);
        rows[0].io = Some(Io { read_rate: 4096, ..Io::default() });
        rows[2].io = Some(Io { write_rate: 100, ..Io::default() });
        sort(&mut rows, Column::Disk, false);
        assert_eq!(pids(&rows), [3, 1, 2], "an unreadable rate sorts below any rate");
    }

    #[test]
    fn a_disk_or_gpu_figure_is_text_and_blank_and_last_where_unreadable() {
        // The figure of the process, or nought.
        type Set = fn(&mut ProcRow, bool);
        let disk: Set = |p, on| {
            let io =
                Io { read_rate: 4096, write_rate: (2 << 20) + 512, read: 3 << 20, write: 10 << 20 };
            p.io = Some(if on { io } else { Io::default() });
        };
        let gpu: Set = |p, on| p.gpu = Some(if on { 0.054 } else { 0.0 });
        let memory: Set = |p, on| p.gpu_mem = Some(if on { 5 << 20 } else { 0 });
        for (column, set, said) in [
            (Column::Gpu, gpu, "05"),
            (Column::GpuMemory, memory, "5,120 K"),
            (Column::Disk, disk, "2,052 KB/s"),
            (Column::DiskRead, disk, "4 KB/s"),
            (Column::DiskWrite, disk, "2,048 KB/s"),
            (Column::DiskReadTotal, disk, "3,072 K"),
            (Column::DiskWriteTotal, disk, "10,240 K"),
        ] {
            let mut rows = vec![row(1, "a", 0.0, 0), row(2, "b", 0.0, 0), row(3, "c", 0.0, 0)];
            set(&mut rows[0], true);
            set(&mut rows[2], false);
            assert_eq!(text(column, &rows[0]), said, "{column:?}");
            assert_eq!(text(column, &rows[1]), "", "{column:?} where unreadable");
            sort(&mut rows, column, false);
            let pids: Vec<i32> = rows.iter().map(|p| p.pid).collect();
            assert_eq!(pids, [1, 3, 2], "{column:?}");
        }
        assert!(Column::DiskWriteTotal.reads_disk() && !Column::Gpu.reads_disk());
    }

    #[test]
    fn a_process_without_arguments_shows_its_name_in_brackets() {
        let mut p = row(7, "kworker/0:1", 0.0, 0);
        assert_eq!(text(Column::CommandLine, &p), "[kworker/0:1]");
        p.cmdline = "/usr/bin/foot --server".into();
        assert_eq!(text(Column::CommandLine, &p), "/usr/bin/foot --server");
    }

    #[test]
    fn image_name_always_shows_first_and_the_rest_keep_their_order() {
        let order = |picked: &[Column]| {
            let mut s = Shown::new();
            s.set(picked.iter().copied());
            s.order
        };
        assert_eq!(
            order(&[Column::CommandLine, Column::Pid]),
            [Column::Name, Column::CommandLine, Column::Pid]
        );
        assert_eq!(
            order(&[Column::Cpu, Column::Name, Column::Cpu, Column::Pid]),
            [Column::Name, Column::Cpu, Column::Pid],
            "Image Name moves first and a repeat drops"
        );
        assert_eq!(
            Shown::<Column>::new().order,
            [Column::Name, Column::Pid, Column::User, Column::Cpu, Column::Memory]
        );
        assert!(Column::SPECS.iter().all(|s| by_key(s.key) == Some(s.col)));
    }
}
