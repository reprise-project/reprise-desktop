//! The Applications page's tree. A program is an app scope, or the windows of one app id whose
//! clients run in no scope; it holds the scope's processes, or those clients and their children.
//! An app scope showing no window is a background program, listed after the programs. Reprise's
//! own follow: the background programs whose top processes run Reprise's binaries, then the
//! user's processes in no program that run one. The user's other processes come last. Within
//! each, a process sits under its parent when the parent is in the same set.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use reprisebus::tray::{AppWindow, Hung};
use reprisefs::apps::{AppEntry, AppId};
use reprisekit::tr;

use crate::columns::rate_text;
use crate::sample::ProcRow;
use crate::scopes::Scope;
use crate::sockets::ProcNet;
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
    /// A background program whose top processes run Reprise's binaries ([`ProcRow::reprise`]).
    pub reprise: bool,
    /// An app scope of Reprise's own helpers ([`reprisefs::autostart::HELPERS`]): End Task only closes
    /// its windows.
    pub helper: bool,
    pub procs: Vec<Proc>,
}

impl Program {
    /// Whether Switch To is offered: it shows a window to raise.
    pub fn may_switch_to(&self) -> bool {
        !self.windows.is_empty()
    }

    /// Whether End Task is offered: it shows a window, or it is an app scope and no helper.
    pub fn may_end_task(&self) -> bool {
        !self.windows.is_empty() || (self.unit.is_some() && !self.helper)
    }
}

/// A process in the tree: its index in the snapshot's processes and its children.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub at: usize,
    pub kids: Vec<Proc>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Forest {
    pub programs: Vec<Program>,
    /// The user's processes in no program that run Reprise's binaries.
    pub reprise: Vec<Proc>,
    /// The user's other processes in no program.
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
        let procs = forest(&pids, &at, s.procs);
        let reprise =
            background && !procs.is_empty() && procs.iter().all(|r| s.procs[r.at].reprise);
        programs.push(Program {
            procs,
            key: ProgramKey::Scope(sc.unit.clone()),
            unit: Some(sc.unit.clone()),
            app: Some(sc.app.clone()),
            name: e.map_or_else(|| sc.app.to_string(), |e| e.name.clone()),
            icon: e.and_then(|e| e.icon.clone()),
            windows,
            hung,
            background,
            reprise,
            helper: reprisefs::autostart::HELPERS.contains(&sc.app.as_str()),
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
    let (reprise, others): (Vec<&ProcRow>, Vec<&ProcRow>) = (s.procs.iter())
        .filter(|p| p.uid == s.uid && !claimed.contains(&p.pid))
        .partition(|p| p.reprise);
    let pids = |ps: Vec<&ProcRow>| ps.iter().map(|p| p.pid).collect::<Vec<_>>();
    Forest {
        programs,
        reprise: forest(&pids(reprise), &at, s.procs),
        others: forest(&pids(others), &at, s.procs),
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
        reprise: false,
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

/// A row's figures: a process's own, or the sum of a program's. A closed process branch's CPU
/// is its subtree's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sums {
    pub cpu: f64,
    pub mem_kb: u64,
    pub swap_kb: Option<u64>,
    pub disk: Option<u64>,
    pub gpu: Option<f64>,
    pub gpu_mem: Option<u64>,
    pub net: Option<ProcNet>,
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
            net: p.net,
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
        self.net = match (self.net, o.net) {
            (Some(a), Some(b)) => Some(ProcNet {
                sockets: a.sockets + b.sockets,
                tcp_in: a.tcp_in + b.tcp_in,
                tcp_out: a.tcp_out + b.tcp_out,
            }),
            (a, b) => a.or(b),
        };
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
    Connections,
    TcpIn,
    TcpOut,
    CommandLine,
}

impl Col {
    /// In table order, the ones shown by default first.
    pub const ALL: [Col; 12] = [
        Col::Name,
        Col::Pid,
        Col::Cpu,
        Col::Memory,
        Col::Swap,
        Col::Disk,
        Col::Gpu,
        Col::GpuMemory,
        Col::Connections,
        Col::TcpIn,
        Col::TcpOut,
        Col::CommandLine,
    ];

    /// A first click on its title sorts it ascending.
    pub fn ascending(self) -> bool {
        matches!(self, Col::Name | Col::Pid | Col::CommandLine)
    }

    /// Its name in the state file.
    pub fn key(self) -> &'static str {
        match self {
            Col::Name => "name",
            Col::Pid => "pid",
            Col::Cpu => "cpu",
            Col::Memory => "memory",
            Col::Swap => "swap",
            Col::Disk => "disk",
            Col::Gpu => "gpu",
            Col::GpuMemory => "gpu_memory",
            Col::Connections => "connections",
            Col::TcpIn => "tcp_in",
            Col::TcpOut => "tcp_out",
            Col::CommandLine => "command_line",
        }
    }

    pub fn by_key(key: &str) -> Option<Col> {
        Col::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn defaults() -> Vec<Col> {
        Col::ALL
            .into_iter()
            .filter(|&c| c != Col::CommandLine && !c.reads_net())
            .collect()
    }

    /// Its value needs the socket reading.
    pub fn reads_net(self) -> bool {
        matches!(self, Col::Connections | Col::TcpIn | Col::TcpOut)
    }

    /// `picked` in its order, each column once, Name first whether picked or not.
    pub fn shown(picked: impl IntoIterator<Item = Col>) -> Vec<Col> {
        crate::selectcols::first_then(Col::Name, picked)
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
    /// A process's command line; empty for a program.
    pub command: String,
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
                Some(rate) => rate_text(rate),
                None if self.pid.is_none() && self.open.is_none() => String::new(),
                None => tr!("value-unreadable"),
            },
            Col::Gpu => s.gpu.map(|g| pct(g * 100.0)).unwrap_or_default(),
            Col::GpuMemory => s
                .gpu_mem
                .map(|b| crate::kb_text(b / 1024))
                .unwrap_or_default(),
            Col::Connections => (s.net)
                .map(|n| tr!("count", n = n.sockets))
                .unwrap_or_default(),
            Col::TcpIn => s.net.map(|n| rate_text(n.tcp_in)).unwrap_or_default(),
            Col::TcpOut => s.net.map(|n| rate_text(n.tcp_out)).unwrap_or_default(),
            Col::CommandLine => self.command.clone(),
        }
    }
}

/// Where each section of [`lines`] starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sections {
    pub background: usize,
    pub reprise: usize,
    pub others: usize,
}

/// The rows as shown: the programs, the background programs, Reprise's background programs and
/// processes, then the other processes, each level sorted by `sort` (equal rows by name, then
/// pid, ascending) and a branch's rows under it while it is in `open`. A process's command line
/// is filled in only with `commands`. `hinted` holds the processes that showed a hint, which keep
/// it while they run ([`shown_names`]). A program is named as [`program_name`] says, and a
/// process with a window in the program shows that window's title in place of its role or hint.
pub fn lines(
    f: &Forest,
    procs: &[ProcRow],
    open: &HashSet<NodeKey>,
    sort: (Col, bool),
    commands: bool,
    hinted: &mut HashSet<NodeKey>,
) -> (Vec<Line>, Sections) {
    let live: HashSet<NodeKey> = (procs.iter())
        .map(|p| NodeKey::Process(p.pid, p.start))
        .collect();
    hinted.retain(|k| live.contains(k));
    let mut w = Walk {
        procs,
        programs: &f.programs,
        open,
        sort,
        commands,
        hinted,
        out: Vec::new(),
    };
    let mut progs: Vec<(usize, Line)> = (f.programs.iter().enumerate())
        .map(|(i, p)| {
            let key = NodeKey::Program(p.key.clone());
            let mut sums = Sums::default();
            for r in &p.procs {
                total(r, procs, &mut sums);
            }
            let name = program_name(f, i);
            let name = match p.hung {
                true => tr!("program-not-responding", name = name.as_str()),
                false => name,
            };
            let line = Line {
                open: (!p.procs.is_empty()).then(|| open.contains(&key)),
                key,
                depth: 0,
                name,
                pid: None,
                command: String::new(),
                icon: p.icon.clone(),
                sums,
                program: Some(i),
            };
            (i, line)
        })
        .collect();
    let section = |i: usize| (f.programs[i].background, f.programs[i].reprise);
    progs.sort_by(|a, b| (section(a.0).cmp(&section(b.0))).then_with(|| order(&a.1, &b.1, sort)));
    let (mut background, mut reprise) = (None, None);
    for (i, line) in progs {
        if f.programs[i].background && background.is_none() {
            background = Some(w.out.len());
        }
        if f.programs[i].reprise && reprise.is_none() {
            reprise = Some(w.out.len());
        }
        let shown = line.open == Some(true);
        let icon = line.icon.clone();
        w.out.push(line);
        if shown {
            w.push(&f.programs[i].procs, 1, Some(i), &icon);
        }
    }
    let reprise = reprise.unwrap_or(w.out.len());
    w.push(&f.reprise, 0, None, &None);
    let others = w.out.len();
    w.push(&f.others, 0, None, &None);
    let background = background.unwrap_or(reprise);
    (
        w.out,
        Sections {
            background,
            reprise,
            others,
        },
    )
}

fn total(r: &Proc, procs: &[ProcRow], into: &mut Sums) {
    into.add(&Sums::of(&procs[r.at]));
    for k in &r.kids {
        total(k, procs, into);
    }
}

/// The CPU of `r` and every process under it, which a closed branch shows so a busy child
/// stays visible.
fn subtree_cpu(r: &Proc, procs: &[ProcRow]) -> f64 {
    procs[r.at].cpu + r.kids.iter().map(|k| subtree_cpu(k, procs)).sum::<f64>()
}

/// What [`lines`] carries down the tree.
struct Walk<'a> {
    procs: &'a [ProcRow],
    programs: &'a [Program],
    open: &'a HashSet<NodeKey>,
    sort: (Col, bool),
    commands: bool,
    hinted: &'a mut HashSet<NodeKey>,
    out: Vec<Line>,
}

impl Walk<'_> {
    fn push(&mut self, rows: &[Proc], depth: usize, program: Option<usize>, icon: &Option<String>) {
        let procs = self.procs;
        let windows = program.map_or(&[][..], |i| &self.programs[i].windows);
        let names = shown_names(rows, procs, self.hinted);
        let mut lines: Vec<(&Proc, Line)> = (rows.iter().zip(names))
            .map(|(r, name)| {
                let p = &procs[r.at];
                let key = NodeKey::Process(p.pid, p.start);
                let open = (!r.kids.is_empty()).then(|| self.open.contains(&key));
                let mut sums = Sums::of(p);
                if open == Some(false) {
                    sums.cpu = subtree_cpu(r, procs);
                }
                let window = (windows.iter()).find(|w| i32::try_from(w.pid) == Ok(p.pid));
                let line = Line {
                    open,
                    key,
                    depth,
                    name: titled(&p.name, window).unwrap_or(name),
                    pid: Some(p.pid),
                    command: match self.commands {
                        true => crate::columns::command_line(p),
                        false => String::new(),
                    },
                    icon: icon.clone(),
                    sums,
                    program,
                };
                (r, line)
            })
            .collect();
        lines.sort_by(|a, b| order(&a.1, &b.1, self.sort));
        for (r, line) in lines {
            let shown = line.open == Some(true);
            self.out.push(line);
            if shown {
                self.push(&r.kids, depth + 1, program, icon);
            }
        }
    }
}

/// Program `i`'s name, or its first window's title, as its task button shows, while another
/// program with a window shares its name.
pub fn program_name(f: &Forest, i: usize) -> String {
    let p = &f.programs[i];
    let windowed = |q: &&Program| !q.windows.is_empty() && q.name == p.name;
    let twin = f.programs.iter().filter(windowed).count() > 1;
    match p.windows.first().filter(|w| twin && !w.title.is_empty()) {
        Some(w) => w.title.clone(),
        None => p.name.clone(),
    }
}

/// `name` with `w`'s title after it; None for no window or a title that is empty or `name`.
fn titled(name: &str, w: Option<&AppWindow>) -> Option<String> {
    let w = w.filter(|w| !w.title.is_empty() && w.title != name)?;
    Some(tr!(
        "with-window-title",
        name = name,
        title = w.title.as_str()
    ))
}

/// `p`'s name with `role` after it: "brave: renderer".
fn with_role(p: &ProcRow, role: &str) -> String {
    tr!("process-role", name = p.name.as_str(), role = role)
}

/// `p`'s name with its role after it where its arguments name one, as the tree shows a child.
pub(crate) fn role_name(p: &ProcRow) -> String {
    match &p.role {
        Some(role) => with_role(p, &role.text()),
        None => p.name.clone(),
    }
}

/// The names sibling `rows` show: each process's name with its role after it, or with its
/// [`reprisefs::cmdline::hint`] where siblings without a role share its name and differ in their
/// hints. A process that showed its hint is added to `hinted` and keeps it while it runs, so a
/// row neither renames nor moves when its twin ends.
fn shown_names(rows: &[Proc], procs: &[ProcRow], hinted: &mut HashSet<NodeKey>) -> Vec<String> {
    let procs = || rows.iter().map(|r| &procs[r.at]);
    // By name, the first hint and whether another differs from it.
    let mut twins: HashMap<&str, (&Option<String>, bool)> = HashMap::new();
    for p in procs().filter(|p| p.role.is_none()) {
        (twins.entry(&p.name))
            .and_modify(|(first, differ)| *differ |= **first != p.hint)
            .or_insert((&p.hint, false));
    }
    procs()
        .map(|p| match (&p.role, &p.hint) {
            (Some(_), _) => role_name(p),
            (None, Some(h)) => {
                let key = NodeKey::Process(p.pid, p.start);
                if twins[p.name.as_str()].1 || hinted.contains(&key) {
                    hinted.insert(key);
                    with_role(p, h)
                } else {
                    p.name.clone()
                }
            }
            (None, None) => p.name.clone(),
        })
        .collect()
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
        Col::Connections => x.net.map(|n| n.sockets).cmp(&y.net.map(|n| n.sockets)),
        Col::TcpIn => x.net.map(|n| n.tcp_in).cmp(&y.net.map(|n| n.tcp_in)),
        Col::TcpOut => x.net.map(|n| n.tcp_out).cmp(&y.net.map(|n| n.tcp_out)),
        Col::CommandLine => a.command.cmp(&b.command),
    };
    let o = if ascending { o } else { o.reverse() };
    o.then(names).then(a.pid.cmp(&b.pid))
}

/// The number of programs, background ones left out.
pub fn programs(f: &Forest) -> usize {
    f.programs.iter().filter(|p| !p.background).count()
}

/// The number of processes under the programs, among Reprise's and among the others.
pub fn count(f: &Forest) -> usize {
    fn n(rows: &[Proc]) -> usize {
        rows.iter().map(|r| 1 + n(&r.kids)).sum()
    }
    f.programs.iter().map(|p| n(&p.procs)).sum::<usize>() + n(&f.reprise) + n(&f.others)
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
            (progs.chain([&f.reprise[..], &f.others[..]]))
                .find_map(|rows| walk(rows, procs, *pid, *start))
        }
    }
}

#[cfg(test)]
mod tests;
