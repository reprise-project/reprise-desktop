//! The Processes page's columns. [`SPECS`] is the table View > Select Columns... picks from: a
//! column is one row there, an arm in [`text`] and one in [`sort`]. The shown ones keep the order
//! the dialog or a dragged title gave them.

use std::cmp::Ordering;

use reprisekit::tr;

use crate::kb_text;
use crate::sample::{Io, ProcRow};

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
    /// Its value needs the per-process GPU reading.
    pub fn reads_drm(self) -> bool {
        matches!(self, Column::Gpu | Column::GpuMemory)
    }

    /// Its value needs the socket reading.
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

pub struct Spec {
    pub col: Column,
    /// Its name in the state file.
    pub key: &'static str,
    pub title: fn() -> String,
    /// Its check box in Select Columns.
    pub label: fn() -> String,
    /// 100% px.
    pub width: i32,
    pub right: bool,
    pub shown: bool,
    /// A first click on its title sorts it ascending.
    pub ascending: bool,
}

/// Every column in the order they show by default and Select Columns lists the hidden ones in.
/// Image Name always shows, first.
pub const SPECS: [Spec; 17] = [
    Spec {
        col: Column::Name,
        key: "name",
        title: || tr!("col-name"),
        label: || tr!("pick-name"),
        width: 112,
        right: false,
        shown: true,
        ascending: true,
    },
    Spec {
        col: Column::Pid,
        key: "pid",
        title: || tr!("col-pid"),
        label: || tr!("pick-pid"),
        width: 48,
        right: false,
        shown: true,
        ascending: true,
    },
    Spec {
        col: Column::User,
        key: "user",
        title: || tr!("col-user"),
        label: || tr!("pick-user"),
        width: 72,
        right: false,
        shown: true,
        ascending: true,
    },
    Spec {
        col: Column::Cpu,
        key: "cpu",
        title: || tr!("col-cpu"),
        label: || tr!("pick-cpu"),
        width: 56,
        right: true,
        shown: true,
        ascending: false,
    },
    Spec {
        col: Column::Memory,
        key: "memory",
        title: || tr!("col-memory"),
        label: || tr!("pick-memory"),
        width: 72,
        right: true,
        shown: true,
        ascending: false,
    },
    Spec {
        col: Column::Threads,
        key: "threads",
        title: || tr!("col-threads"),
        label: || tr!("pick-threads"),
        width: 56,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::Disk,
        key: "disk",
        title: || tr!("col-disk"),
        label: || tr!("pick-disk"),
        width: 72,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::DiskRead,
        key: "disk_read",
        title: || tr!("col-disk-read"),
        label: || tr!("pick-disk-read"),
        width: 80,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::DiskWrite,
        key: "disk_write",
        title: || tr!("col-disk-write"),
        label: || tr!("pick-disk-write"),
        width: 80,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::DiskReadTotal,
        key: "disk_read_total",
        title: || tr!("col-disk-read-total"),
        label: || tr!("pick-disk-read-total"),
        width: 96,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::DiskWriteTotal,
        key: "disk_write_total",
        title: || tr!("col-disk-write-total"),
        label: || tr!("pick-disk-write-total"),
        width: 96,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::Gpu,
        key: "gpu",
        title: || tr!("col-gpu"),
        label: || tr!("pick-gpu"),
        width: 48,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::GpuMemory,
        key: "gpu_memory",
        title: || tr!("col-gpu-memory"),
        label: || tr!("pick-gpu-memory"),
        width: 72,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::Connections,
        key: "connections",
        title: || tr!("col-connections"),
        label: || tr!("pick-connections"),
        width: 72,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::TcpIn,
        key: "tcp_in",
        title: || tr!("col-tcp-in"),
        label: || tr!("pick-tcp-in"),
        width: 72,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::TcpOut,
        key: "tcp_out",
        title: || tr!("col-tcp-out"),
        label: || tr!("pick-tcp-out"),
        width: 72,
        right: true,
        shown: false,
        ascending: false,
    },
    Spec {
        col: Column::CommandLine,
        key: "command_line",
        title: || tr!("col-cmdline"),
        label: || tr!("pick-cmdline"),
        width: 200,
        right: false,
        shown: false,
        ascending: true,
    },
];

pub fn spec(col: Column) -> &'static Spec {
    SPECS
        .iter()
        .find(|s| s.col == col)
        .expect("every column has a spec")
}

pub fn by_key(key: &str) -> Option<Column> {
    SPECS.iter().find(|s| s.key == key).map(|s| s.col)
}

pub fn defaults() -> Vec<Column> {
    SPECS.iter().filter(|s| s.shown).map(|s| s.col).collect()
}

/// `picked` in its order, each column once, Image Name first whether picked or not.
pub fn shown(picked: impl IntoIterator<Item = Column>) -> Vec<Column> {
    crate::selectcols::first_then(Column::Name, picked)
}

/// What a process with no arguments (a kernel thread, a zombie) shows for its command line: its
/// name in brackets.
pub fn command_line(p: &ProcRow) -> String {
    if p.cmdline.is_empty() {
        format!("[{}]", p.name)
    } else {
        p.cmdline.clone()
    }
}

/// A rate in bytes per second as the Disk column writes it.
pub fn rate_text(bytes: u64) -> String {
    tr!("rate-kbs", kb = bytes / 1024)
}

/// `col`'s figure out of a process's reads and writes, for the four split disk columns.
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
        Column::Gpu => (p.gpu)
            .map(|g| format!("{:02}", (g * 100.0).round() as u64))
            .unwrap_or_default(),
        Column::GpuMemory => (p.gpu_mem).map(|b| kb_text(b / 1024)).unwrap_or_default(),
        Column::Connections => (p.net)
            .map(|n| tr!("count", n = n.sockets))
            .unwrap_or_default(),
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

/// `rows` by `col`, ascending or not; equal rows by pid.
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
        ProcRow {
            pid,
            name: name.into(),
            cpu,
            mem_kb,
            ..Default::default()
        }
    }

    #[test]
    fn rows_sort_by_any_column_and_ties_by_pid() {
        let mut rows = vec![
            row(3, "bash", 2.0, 10),
            row(1, "Xwayland", 2.0, 500),
            row(2, "agent", 9.0, 30),
        ];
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
        assert_eq!(
            pids(&rows),
            [3, 1, 2],
            "an unreadable rate sorts below any rate"
        );
    }

    #[test]
    fn the_gpu_share_is_a_percentage_blank_and_last_where_unreadable() {
        let mut rows = vec![
            row(1, "a", 0.0, 0),
            row(2, "b", 0.0, 0),
            row(3, "c", 0.0, 0),
        ];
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
        let mut rows = vec![
            row(1, "a", 0.0, 0),
            row(2, "b", 0.0, 0),
            row(3, "c", 0.0, 0),
        ];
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
        let mut rows = vec![
            row(1, "a", 0.0, 0),
            row(2, "b", 0.0, 0),
            row(3, "c", 0.0, 0),
        ];
        rows[0].io = Some(Io {
            read_rate: 4096,
            write_rate: 2 << 20,
            read: 3 << 20,
            write: 10 << 20,
        });
        rows[2].io = Some(Io::default());
        let texts: Vec<String> = [
            Column::DiskRead,
            Column::DiskWrite,
            Column::DiskReadTotal,
            Column::DiskWriteTotal,
        ]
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
        assert_eq!(
            shown([Column::CommandLine, Column::Pid]),
            [Column::Name, Column::CommandLine, Column::Pid]
        );
        assert_eq!(
            shown([Column::Cpu, Column::Name, Column::Cpu, Column::Pid]),
            [Column::Name, Column::Cpu, Column::Pid],
            "Image Name moves first and a repeat drops"
        );
        assert_eq!(
            defaults(),
            [
                Column::Name,
                Column::Pid,
                Column::User,
                Column::Cpu,
                Column::Memory
            ]
        );
        assert!(SPECS.iter().all(|s| by_key(s.key) == Some(s.col)));
    }
}
