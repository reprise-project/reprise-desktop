//! The Applications page's tree. A program is an app scope, or the windows of one app id whose
//! clients run in no scope; it holds the scope's processes, or those clients and their children.
//! An app scope showing no window is a background program, listed after the programs. The user's
//! other processes come last. Within each, a process sits under its parent when the parent is in
//! the same set.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use reprisebus::tray::{AppWindow, Hung};
use reprisefs::apps::{AppEntry, AppId};
use reprisekit::tr;

use crate::sample::ProcRow;
use crate::scopes::Scope;
use crate::{is_client_of, is_program_window};

/// What names a program across samples.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ProgramKey {
    Scope(String),
    /// Windows in no scope, by their app id.
    App(String),
    /// A window in no scope without an app id.
    Window(u64),
}

/// What names a row across samples.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NodeKey {
    Program(ProgramKey),
    /// A pid and the process's start time.
    Process(i32, u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub key: ProgramKey,
    /// Its app scope; None for windows in none.
    pub unit: Option<String>,
    pub app: Option<AppId>,
    /// From its desktop entry, else its app id or its first client's process name.
    pub name: String,
    pub icon: Option<String>,
    /// Its windows with a task button, in the order they opened.
    pub windows: Vec<AppWindow>,
    /// A window of it stopped answering pings.
    pub hung: bool,
    /// An app scope showing no window, while the compositor lists them.
    pub background: bool,
    /// An app scope of Reprise's own helpers ([`HELPERS`]): End Task only closes its windows.
    pub helper: bool,
    pub procs: Vec<Proc>,
}

impl Program {
    /// Whether End Task is offered: it shows a window, or it is an app scope and no helper.
    pub fn may_end_task(&self) -> bool {
        !self.windows.is_empty() || (self.unit.is_some() && !self.helper)
    }
}

/// The app ids Reprise's own windowless helpers run under: the tray applets and the password and
/// network agents it starts at login. Ending one would take its tray icon or prompts away.
pub const HELPERS: [&str; 10] = [
    "reprise-bluetooth",
    "reprise-drives",
    "reprise-netagent",
    "reprise-network",
    "reprise-phone",
    "reprise-polkit",
    "reprise-power",
    "reprise-printers",
    "reprise-sound",
    "reprise-updates",
];

/// A process in the tree: its index in the snapshot's processes and its children.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub at: usize,
    pub kids: Vec<Proc>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Forest {
    pub programs: Vec<Program>,
    /// The user's processes in no program.
    pub others: Vec<Proc>,
}

/// What a sample says of the session, for [`build`].
pub struct Session<'a> {
    pub procs: &'a [ProcRow],
    pub uid: u32,
    pub scopes: &'a [Scope],
    /// None when the compositor cannot list its windows: then each scope is a program.
    pub windows: Option<&'a [AppWindow]>,
    pub sandboxed: &'a HashSet<u32>,
    pub entries: &'a [AppEntry],
    pub hung: &'a [Hung],
}

pub fn build(s: &Session) -> Forest {
    let at: HashMap<i32, usize> = (s.procs.iter().enumerate())
        .map(|(i, p)| (p.pid, i))
        .collect();
    let scoped: HashSet<i32> = s
        .scopes
        .iter()
        .flat_map(|sc| sc.pids.iter().copied())
        .collect();
    let buttons: Vec<&AppWindow> = (s.windows.unwrap_or(&[]).iter())
        .filter(|w| w.button)
        .collect();
    let hung = |w: &AppWindow| s.hung.iter().any(|(a, p)| *a == w.app_id && *p == w.pid);
    let mut claimed: HashSet<i32> = HashSet::new();
    let mut programs = Vec::new();
    for sc in s.scopes {
        let mine = |w: &&&AppWindow| is_program_window(sc, s.scopes, s.entries, w, s.sandboxed);
        let windows: Vec<AppWindow> = buttons.iter().filter(mine).map(|w| (*w).clone()).collect();
        let hung = match s.windows {
            Some(_) => windows.iter().any(hung),
            None => (s.hung.iter())
                .any(|(a, p)| is_client_of(sc, s.scopes, s.entries, a, *p, s.sandboxed)),
        };
        let e = reprisefs::apps::entry_for_app_id(s.entries, &sc.app, |_| true);
        let mut pids: Vec<i32> = (sc.pids.iter())
            .filter(|p| !claimed.contains(p))
            .copied()
            .collect();
        pids.extend(outside(&windows, &scoped, &claimed, s.procs));
        claimed.extend(&pids);
        let background = s.windows.is_some() && windows.is_empty();
        programs.push(Program {
            procs: forest(&pids, &at, s.procs),
            key: ProgramKey::Scope(sc.unit.clone()),
            unit: Some(sc.unit.clone()),
            app: Some(sc.app.clone()),
            name: e.map_or_else(|| sc.app.to_string(), |e| e.name.clone()),
            icon: e.and_then(|e| e.icon.clone()),
            windows,
            hung,
            background,
            helper: HELPERS.contains(&sc.app.as_str()),
        });
    }
    let in_program = |w: &AppWindow| {
        (s.scopes.iter()).any(|sc| is_program_window(sc, s.scopes, s.entries, w, s.sandboxed))
    };
    let mut lone: Vec<(ProgramKey, Vec<AppWindow>)> = Vec::new();
    for w in buttons.iter().filter(|w| !in_program(w)) {
        let key = match w.app_id.is_empty() {
            true => ProgramKey::Window(w.id),
            false => ProgramKey::App(w.app_id.clone()),
        };
        match lone.iter_mut().find(|(k, _)| *k == key) {
            Some((_, ws)) => ws.push((*w).clone()),
            None => lone.push((key, vec![(*w).clone()])),
        }
    }
    for (key, windows) in lone {
        let pids = outside(&windows, &scoped, &claimed, s.procs);
        claimed.extend(&pids);
        programs.push(Program {
            hung: windows.iter().any(hung),
            procs: forest(&pids, &at, s.procs),
            ..lone_program(key, windows, s.entries, s.procs)
        });
    }
    let others: Vec<i32> = (s.procs.iter())
        .filter(|p| p.uid == s.uid && !claimed.contains(&p.pid))
        .map(|p| p.pid)
        .collect();
    Forest {
        programs,
        others: forest(&others, &at, s.procs),
    }
}

/// The clients of `windows` that run in no scope and no program yet, with every process under
/// them that runs in no scope either.
fn outside(
    windows: &[AppWindow],
    scoped: &HashSet<i32>,
    claimed: &HashSet<i32>,
    procs: &[ProcRow],
) -> Vec<i32> {
    let free = |pid: i32| pid > 0 && !scoped.contains(&pid) && !claimed.contains(&pid);
    let mut out: Vec<i32> = Vec::new();
    for pid in windows.iter().filter_map(|w| i32::try_from(w.pid).ok()) {
        if free(pid) && !out.contains(&pid) && procs.iter().any(|p| p.pid == pid) {
            out.push(pid);
        }
    }
    let mut i = 0;
    while i < out.len() {
        let parent = out[i];
        for p in procs.iter().filter(|p| p.ppid == parent && free(p.pid)) {
            if !out.contains(&p.pid) {
                out.push(p.pid);
            }
        }
        i += 1;
    }
    out
}

/// A program for windows in no scope, named and drawn from the entry their app id names, else
/// named by the app id, the first client's process name or as untitled.
fn lone_program(
    key: ProgramKey,
    windows: Vec<AppWindow>,
    entries: &[AppEntry],
    procs: &[ProcRow],
) -> Program {
    let w = &windows[0];
    let app = AppId::new(&w.app_id);
    let e = (app.as_ref()).and_then(|a| reprisefs::apps::entry_for_app_id(entries, a, |_| true));
    let process = || {
        let pid = i32::try_from(w.pid).ok().filter(|&p| p > 0)?;
        (procs.iter())
            .find(|p| p.pid == pid)
            .map(|p| p.name.clone())
    };
    let name = match e {
        Some(e) => e.name.clone(),
        None if !w.app_id.is_empty() => w.app_id.clone(),
        None => process().unwrap_or_else(|| tr!("task-untitled")),
    };
    Program {
        key,
        unit: None,
        app,
        name,
        icon: e.and_then(|e| e.icon.clone()),
        windows,
        hung: false,
        background: false,
        helper: false,
        procs: Vec::new(),
    }
}

/// `pids` as a forest: each under its parent when the parent is among them. The service manager
/// adopts nothing, or the user's every service would fold under one row.
fn forest(pids: &[i32], at: &HashMap<i32, usize>, procs: &[ProcRow]) -> Vec<Proc> {
    let set: HashSet<i32> = pids
        .iter()
        .copied()
        .filter(|p| at.contains_key(p))
        .collect();
    let parent = |pid: i32| {
        let ppid = procs[at[&pid]].ppid;
        (set.contains(&ppid) && procs[at[&ppid]].name != "systemd").then_some(ppid)
    };
    let mut kids: HashMap<i32, Vec<i32>> = HashMap::new();
    let mut roots = Vec::new();
    let mut sorted: Vec<i32> = set.iter().copied().collect();
    sorted.sort_unstable();
    for &pid in &sorted {
        match parent(pid) {
            Some(pp) => kids.entry(pp).or_default().push(pid),
            None => roots.push(pid),
        }
    }
    fn grow(pid: i32, at: &HashMap<i32, usize>, kids: &HashMap<i32, Vec<i32>>) -> Proc {
        Proc {
            at: at[&pid],
            kids: (kids.get(&pid).into_iter().flatten())
                .map(|&k| grow(k, at, kids))
                .collect(),
        }
    }
    roots.into_iter().map(|pid| grow(pid, at, &kids)).collect()
}

/// A row's figures: a process's own, or the sum of a program's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sums {
    pub cpu: f64,
    pub mem_kb: u64,
    pub swap_kb: Option<u64>,
    pub disk: Option<u64>,
    pub gpu: Option<f64>,
    pub gpu_mem: Option<u64>,
}

impl Sums {
    pub fn of(p: &ProcRow) -> Sums {
        Sums {
            cpu: p.cpu,
            mem_kb: p.mem_kb,
            swap_kb: p.swap_kb,
            disk: p.disk,
            gpu: p.gpu,
            gpu_mem: p.gpu_mem,
        }
    }

    fn add(&mut self, o: &Sums) {
        fn plus<T: std::ops::Add<Output = T> + Copy>(a: Option<T>, b: Option<T>) -> Option<T> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            }
        }
        self.cpu += o.cpu;
        self.mem_kb += o.mem_kb;
        self.swap_kb = plus(self.swap_kb, o.swap_kb);
        self.disk = plus(self.disk, o.disk);
        self.gpu = plus(self.gpu, o.gpu).map(|g| g.min(1.0));
        self.gpu_mem = plus(self.gpu_mem, o.gpu_mem);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Col {
    Name,
    Pid,
    Cpu,
    Memory,
    Swap,
    Disk,
    Gpu,
    GpuMemory,
}

impl Col {
    pub const ALL: [Col; 8] = [
        Col::Name,
        Col::Pid,
        Col::Cpu,
        Col::Memory,
        Col::Swap,
        Col::Disk,
        Col::Gpu,
        Col::GpuMemory,
    ];

    /// A first click on its title sorts it ascending.
    pub fn ascending(self) -> bool {
        matches!(self, Col::Name | Col::Pid)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub key: NodeKey,
    pub depth: usize,
    /// Some(open) for a row with children.
    pub open: Option<bool>,
    pub name: String,
    pub pid: Option<i32>,
    pub icon: Option<String>,
    pub sums: Sums,
    /// The program it is or is in.
    pub program: Option<usize>,
}

impl Line {
    pub fn cell(&self, col: Col) -> String {
        let s = &self.sums;
        let pct = |v: f64| format!("{:02}", v.round() as u64);
        match col {
            Col::Name => self.name.clone(),
            Col::Pid => self.pid.map(|p| p.to_string()).unwrap_or_default(),
            Col::Cpu => pct(s.cpu),
            Col::Memory => crate::kb_text(s.mem_kb),
            Col::Swap => s.swap_kb.map(crate::kb_text).unwrap_or_default(),
            Col::Disk => match s.disk {
                Some(rate) => crate::columns::rate_text(rate),
                None if self.pid.is_none() && self.open.is_none() => String::new(),
                None => tr!("value-unreadable"),
            },
            Col::Gpu => s.gpu.map(|g| pct(g * 100.0)).unwrap_or_default(),
            Col::GpuMemory => s
                .gpu_mem
                .map(|b| crate::kb_text(b / 1024))
                .unwrap_or_default(),
        }
    }
}

/// Where each section of [`lines`] starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sections {
    pub background: usize,
    pub others: usize,
}

/// The rows as shown: the programs, the background programs, then the other processes, each level
/// sorted by `sort` (equal rows by name, then pid, ascending) and a branch's rows under it while it
/// is in `open`.
pub fn lines(
    f: &Forest,
    procs: &[ProcRow],
    open: &HashSet<NodeKey>,
    sort: (Col, bool),
) -> (Vec<Line>, Sections) {
    let mut out = Vec::new();
    let mut progs: Vec<(usize, Line)> = (f.programs.iter().enumerate())
        .map(|(i, p)| {
            let key = NodeKey::Program(p.key.clone());
            let mut sums = Sums::default();
            for r in &p.procs {
                total(r, procs, &mut sums);
            }
            let name = match p.hung {
                true => tr!("program-not-responding", name = p.name.as_str()),
                false => p.name.clone(),
            };
            let line = Line {
                open: (!p.procs.is_empty()).then(|| open.contains(&key)),
                key,
                depth: 0,
                name,
                pid: None,
                icon: p.icon.clone(),
                sums,
                program: Some(i),
            };
            (i, line)
        })
        .collect();
    progs.sort_by(|a, b| {
        let back = |i: usize| f.programs[i].background;
        back(a.0)
            .cmp(&back(b.0))
            .then_with(|| order(&a.1, &b.1, sort))
    });
    let mut background = None;
    for (i, line) in progs {
        if f.programs[i].background && background.is_none() {
            background = Some(out.len());
        }
        let shown = line.open == Some(true);
        let icon = line.icon.clone();
        out.push(line);
        if shown {
            let rows = &f.programs[i].procs;
            push(&mut out, rows, procs, open, sort, 1, Some(i), &icon);
        }
    }
    let others = out.len();
    push(&mut out, &f.others, procs, open, sort, 0, None, &None);
    let background = background.unwrap_or(others);
    (out, Sections { background, others })
}

fn total(r: &Proc, procs: &[ProcRow], into: &mut Sums) {
    into.add(&Sums::of(&procs[r.at]));
    for k in &r.kids {
        total(k, procs, into);
    }
}

#[allow(clippy::too_many_arguments)]
fn push(
    out: &mut Vec<Line>,
    rows: &[Proc],
    procs: &[ProcRow],
    open: &HashSet<NodeKey>,
    sort: (Col, bool),
    depth: usize,
    program: Option<usize>,
    icon: &Option<String>,
) {
    let mut lines: Vec<(&Proc, Line)> = (rows.iter())
        .map(|r| {
            let p = &procs[r.at];
            let key = NodeKey::Process(p.pid, p.start);
            let line = Line {
                open: (!r.kids.is_empty()).then(|| open.contains(&key)),
                key,
                depth,
                name: p.name.clone(),
                pid: Some(p.pid),
                icon: icon.clone(),
                sums: Sums::of(p),
                program,
            };
            (r, line)
        })
        .collect();
    lines.sort_by(|a, b| order(&a.1, &b.1, sort));
    for (r, line) in lines {
        let shown = line.open == Some(true);
        out.push(line);
        if shown {
            push(out, &r.kids, procs, open, sort, depth + 1, program, icon);
        }
    }
}

fn order(a: &Line, b: &Line, (col, ascending): (Col, bool)) -> Ordering {
    let (x, y) = (&a.sums, &b.sums);
    let names = a
        .name
        .chars()
        .flat_map(char::to_lowercase)
        .cmp(b.name.chars().flat_map(char::to_lowercase));
    let o = match col {
        Col::Name => names,
        Col::Pid => a.pid.cmp(&b.pid),
        Col::Cpu => x.cpu.total_cmp(&y.cpu),
        Col::Memory => x.mem_kb.cmp(&y.mem_kb),
        Col::Swap => x.swap_kb.cmp(&y.swap_kb),
        Col::Disk => x.disk.cmp(&y.disk),
        Col::Gpu => (x.gpu.unwrap_or(-1.0)).total_cmp(&y.gpu.unwrap_or(-1.0)),
        Col::GpuMemory => x.gpu_mem.cmp(&y.gpu_mem),
    };
    let o = if ascending { o } else { o.reverse() };
    o.then(names).then(a.pid.cmp(&b.pid))
}

/// The number of programs, background ones left out.
pub fn programs(f: &Forest) -> usize {
    f.programs.iter().filter(|p| !p.background).count()
}

/// The number of processes under the programs and among the others.
pub fn count(f: &Forest) -> usize {
    fn n(rows: &[Proc]) -> usize {
        rows.iter().map(|r| 1 + n(&r.kids)).sum()
    }
    f.programs.iter().map(|p| n(&p.procs)).sum::<usize>() + n(&f.others)
}

/// The processes of `rows` and every one under them, as indexes into the snapshot's processes.
pub fn subtree(rows: &[Proc], out: &mut Vec<usize>) {
    for r in rows {
        out.push(r.at);
        subtree(&r.kids, out);
    }
}

/// The node `key` names in `f`, with its children.
pub fn find<'a>(f: &'a Forest, procs: &[ProcRow], key: &NodeKey) -> Option<&'a [Proc]> {
    fn walk<'a>(rows: &'a [Proc], procs: &[ProcRow], pid: i32, start: u64) -> Option<&'a [Proc]> {
        for (i, r) in rows.iter().enumerate() {
            let p = &procs[r.at];
            if p.pid == pid && p.start == start {
                return Some(std::slice::from_ref(&rows[i]));
            }
            if let Some(hit) = walk(&r.kids, procs, pid, start) {
                return Some(hit);
            }
        }
        None
    }
    match key {
        NodeKey::Program(k) => f
            .programs
            .iter()
            .find(|p| p.key == *k)
            .map(|p| &p.procs[..]),
        NodeKey::Process(pid, start) => {
            let progs = f.programs.iter().map(|p| &p.procs[..]);
            (progs.chain(std::iter::once(&f.others[..])))
                .find_map(|rows| walk(rows, procs, *pid, *start))
        }
    }
}

#[cfg(test)]
mod tests;
