//! What the lists whose columns a person picks share ([`Cols`], [`Shown`]), and the Processes
//! page's columns: one is a row in its [`Cols::SPECS`], an arm in [`text`] and one in [`order`].

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use reprisekit::controls::listview::{self, ListView, Rows};
use reprisekit::tr;

use crate::kb_text;
use crate::sample::{Io, ProcRow};
use crate::state::Sort;

/// In the order they show by default. The first always shows, first.
pub trait Cols: Copy + Eq + Hash + 'static {
    const SPECS: &'static [Spec<Self>];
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
    /// Those the user set, in 100% px.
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
            let width = self.widths.get(&c).copied().unwrap_or(s.width);
            let (right, percent) = (s.kind != Kind::Text, s.kind == Kind::Percent);
            listview::Column { right, percent, ..listview::Column::new(&(s.title)(), width) }
        };
        v.columns = self.order.iter().map(column).collect();
        v.sort = (self.order.iter().position(|&c| c == self.sort.0)).map(|i| (i, self.sort.1));
    }

    /// After a click on the title at `i`.
    pub fn sort_by<R: Rows>(&mut self, i: usize, v: &mut ListView<R>) {
        let col = self.order[i];
        self.sort = turned(self.sort, col, matches!(spec(col).kind, Kind::Text | Kind::Id));
        v.sort = Some((i, self.sort.1));
    }

    /// `order` by the keys, None for the defaults.
    pub fn restore(&mut self, order: &Option<Vec<String>>, sort: &Option<Sort>) {
        self.sort = Sort::find(sort, by_key).unwrap_or(self.sort);
        let kept = order.as_ref().map(|o| o.iter().filter_map(|k| by_key(k)).collect());
        self.set(kept.unwrap_or_else(|| self.order.clone()));
    }

    /// What [`Shown::restore`] takes.
    pub fn kept(&self) -> (Option<Vec<String>>, Option<Sort>) {
        let keys = |s: &Shown<C>| s.order.iter().map(|&c| spec(c).key.to_string()).collect();
        let order: Vec<String> = keys(self);
        let sort = Sort::new(spec(self.sort.0).key, self.sort.1);
        ((order != keys(&Shown::new())).then_some(order), Some(sort))
    }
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
}

/// The name in brackets for a process with no arguments (a kernel thread, a zombie).
pub fn command_line(p: &ProcRow) -> String {
    if p.cmdline.is_empty() { format!("[{}]", p.name) } else { p.cmdline.clone() }
}

pub fn rate_text(bytes: u64) -> String {
    tr!("rate-kbs", kb = bytes / 1024)
}

/// For the four split disk columns.
fn io_figure(col: Column, io: Io) -> u64 {
    match col {
        Column::DiskRead => io.read_rate,
        Column::DiskWrite => io.write_rate,
        Column::DiskReadTotal => io.read,
        Column::DiskWriteTotal => io.write,
        Column::Name
        | Column::Pid
        | Column::User
        | Column::Cpu
        | Column::Memory
        | Column::Threads
        | Column::Disk
        | Column::Gpu
        | Column::GpuMemory
        | Column::Connections
        | Column::TcpIn
        | Column::TcpOut
        | Column::CommandLine => unreachable!("{col:?} is not a split disk column"),
    }
}

pub fn text(col: Column, p: &ProcRow) -> String {
    let io = |text: fn(u64) -> String| p.io.map(|io| text(io_figure(col, io)));
    match col {
        Column::Name => p.name.clone(),
        Column::Pid => p.pid.to_string(),
        Column::User => p.user.clone(),
        Column::Cpu => format!("{:02}", p.cpu.round() as u64),
        Column::Memory => kb_text(p.mem_kb),
        Column::Threads => p.threads.to_string(),
        Column::Disk => p.disk.map(rate_text).unwrap_or_default(),
        Column::DiskRead | Column::DiskWrite => io(rate_text).unwrap_or_default(),
        Column::DiskReadTotal | Column::DiskWriteTotal => {
            io(|b| kb_text(b / 1024)).unwrap_or_default()
        }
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
    match col {
        Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        Column::Pid => a.pid.cmp(&b.pid),
        Column::User => a.user.cmp(&b.user),
        Column::Cpu => a.cpu.total_cmp(&b.cpu),
        Column::Memory => a.mem_kb.cmp(&b.mem_kb),
        Column::Threads => a.threads.cmp(&b.threads),
        Column::Disk => a.disk.cmp(&b.disk),
        Column::DiskRead | Column::DiskWrite | Column::DiskReadTotal | Column::DiskWriteTotal => {
            let figure = |p: &ProcRow| p.io.map(|io| io_figure(col, io));
            figure(a).cmp(&figure(b))
        }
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
        rows[0].disk = Some(4096);
        rows[2].disk = Some(100);
        sort(&mut rows, Column::Disk, false);
        assert_eq!(pids(&rows), [3, 1, 2], "an unreadable rate sorts below any rate");
    }

    #[test]
    fn the_gpu_share_is_a_percentage_blank_and_last_where_unreadable() {
        let mut rows = vec![row(1, "a", 0.0, 0), row(2, "b", 0.0, 0), row(3, "c", 0.0, 0)];
        rows[0].gpu = Some(0.054);
        rows[2].gpu = Some(0.0);
        assert_eq!(text(Column::Gpu, &rows[0]), "05");
        assert_eq!(text(Column::Gpu, &rows[1]), "");
        sort(&mut rows, Column::Gpu, false);
        let pids: Vec<i32> = rows.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [1, 3, 2]);
    }

    #[test]
    fn gpu_memory_is_in_k_blank_and_last_where_unreadable() {
        let mut rows = vec![row(1, "a", 0.0, 0), row(2, "b", 0.0, 0), row(3, "c", 0.0, 0)];
        rows[0].gpu_mem = Some(5 * 1024 * 1024);
        rows[2].gpu_mem = Some(0);
        assert_eq!(text(Column::GpuMemory, &rows[0]), "5,120 K");
        assert_eq!(text(Column::GpuMemory, &rows[1]), "");
        sort(&mut rows, Column::GpuMemory, false);
        let pids: Vec<i32> = rows.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [1, 3, 2]);
    }

    #[test]
    fn the_split_disk_columns_show_rates_and_totals_blank_and_last_where_unreadable() {
        let mut rows = vec![row(1, "a", 0.0, 0), row(2, "b", 0.0, 0), row(3, "c", 0.0, 0)];
        rows[0].io =
            Some(Io { read_rate: 4096, write_rate: 2 << 20, read: 3 << 20, write: 10 << 20 });
        rows[2].io = Some(Io::default());
        let texts: Vec<String> =
            [Column::DiskRead, Column::DiskWrite, Column::DiskReadTotal, Column::DiskWriteTotal]
                .map(|c| text(c, &rows[0]))
                .into();
        assert_eq!(texts, ["4 KB/s", "2,048 KB/s", "3,072 K", "10,240 K"]);
        assert_eq!(text(Column::DiskWriteTotal, &rows[1]), "");
        sort(&mut rows, Column::DiskReadTotal, false);
        let pids: Vec<i32> = rows.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [1, 3, 2]);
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
    fn the_disk_rate_is_blank_where_unreadable() {
        let mut p = row(7, "x", 0.0, 0);
        assert_eq!(text(Column::Disk, &p), "");
        p.disk = Some(5 * 1024 * 1024 + 512);
        assert_eq!(text(Column::Disk, &p), "5,120 KB/s");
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
