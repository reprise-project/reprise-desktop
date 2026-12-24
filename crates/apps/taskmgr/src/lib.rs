//! Task Manager: the running programs by app scope, every process with its CPU and memory, the
//! CPU and memory history, sampled by [`worker`] while the window shows, the TCP and UDP
//! sockets ([`sockets`]), the systemd services ([`services`]) and the users' sessions
//! ([`users`]).

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("taskmgr");

mod apptree;
mod columns;
mod details;
mod devices;
mod elevated;
mod netpage;
mod pages;
mod percents;
mod perf;
mod procfs;
mod resolve;
mod roles;
mod sample;
mod scopes;
mod selectcols;
mod servicelog;
mod services;
mod sockets;
mod state;
mod svcpage;
mod userpage;
mod users;
mod worker;

use std::collections::{HashMap, HashSet};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use repriseapp::about::{AboutBox, HELP_ABOUT};
use repriseapp::asks::{Answer, Asks};
use repriseapp::ctxmenu::{self, Popup};
use repriseapp::detailslist::{List, Press};
use repriseapp::headermenu::HeaderAct;
use repriseapp::keys::AltArm;
use repriseapp::oneshot::{self, MsgBox, NoticeBox};
use repriseapp::tip::Rest;
use repriseapp::{
    App, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Child, Ctx, Event, KeyInput, PointerInput, Reply, WinId,
};
use reprisebus::instance::{self, Claim};
use reprisebus::services::Verb;
use reprisebus::tray::{AppWindow, Hung, WindowAct};
use reprisefs::apps::{AppEntry, AppId};
use reprisekit::access::Tree;
use reprisekit::controls::accel::Accel;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview::{self, Branch, Column, Group, TreeRows, TreeStep};
use reprisekit::controls::menu::{MenuItem, MenuTree};
use reprisekit::controls::menubar::{Action, Bar, Key};
use reprisekit::controls::msgbox::Fields;
use reprisekit::controls::perfgraph::History;
use reprisekit::controls::tabstrip::TabStrip;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use reprisekit::tr;

use apptree::{Col as TreeCol, NodeKey, Program};

use columns::Column as ProcColumn;
use percents::Percents;
use sample::{ProcRow, Snapshot};
use scopes::Scope;
use selectcols::PickCol;
use state::{Sort, State};
use svcpage::SvcCol;

/// Ctrl+F and Ctrl+E: the keys that put the keyboard in the Services page's filter field.
const FIND_KEYS: [Accel; 2] = [Accel::ctrl(0x66), Accel::ctrl(0x65)];

/// `$body` on the open page's list as `$l`, whichever rows it holds; None on Performance.
macro_rules! on_list {
    ($t:expr, |$l:ident| $body:expr) => {
        match $t.page() {
            Page::Applications => Some({
                let $l = &mut $t.apps;
                $body
            }),
            Page::Processes => Some({
                let $l = &mut $t.procs;
                $body
            }),
            Page::Services => Some({
                let $l = &mut $t.svc.list;
                $body
            }),
            Page::Users => Some({
                let $l = &mut $t.users.list;
                $body
            }),
            Page::Networking => Some({
                let $l = &mut $t.net.list;
                $body
            }),
            Page::Performance => None,
        }
    };
}

mod focus;
mod headers;

const BUS_NAME: &str = "org.reprise.TaskManager";
/// How long a later start waits, once this copy has admitted it, for this copy to take its
/// request before it opens its own window: the running copy may be stuck reading a hung process.
const HANDOFF_WAIT: Duration = Duration::from_secs(2);
const ASK: WinId = WinId::named("ask");
const PICK: WinId = WinId::named("pick");
const LOG: WinId = WinId::named("log");

/// How many samples a history graph spans.
const HISTORY: usize = 100;
/// How long a program or process has to end after End Task or End Process before End Now is
/// offered. A program that answers End Task with a box of its own waits for the user instead, and
/// is offered End Now only once it stops answering pings.
pub(crate) const END_WAIT: Duration = Duration::from_secs(5);
/// How long a program's box may be gone, with every window it showed still up, before that reads
/// as Cancel: a Save opens its file chooser a moment after the box closes.
pub(crate) const SETTLE: Duration = Duration::from_secs(2);
/// How soon to sample again when End Now is due but the window list is older than the wait.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
/// How long past [`END_WAIT`] End Now waits for a window list asked after it.
const LIST_LATE: Duration = Duration::from_secs(3);
/// How long the pointer rests on a process before its command line shows.
const TIP_DELAY: Duration = Duration::from_millis(600);

const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    High,
    #[default]
    Normal,
    Low,
    Paused,
}

impl Speed {
    const ALL: [Speed; 4] = [Speed::High, Speed::Normal, Speed::Low, Speed::Paused];

    fn interval(self) -> Option<Duration> {
        match self {
            Speed::High => Some(Duration::from_millis(500)),
            Speed::Normal => Some(Duration::from_secs(1)),
            Speed::Low => Some(Duration::from_secs(4)),
            Speed::Paused => None,
        }
    }

    fn label(self) -> String {
        match self {
            Speed::High => tr!("speed-high"),
            Speed::Normal => tr!("speed-normal"),
            Speed::Low => tr!("speed-low"),
            Speed::Paused => tr!("speed-paused"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Page {
    #[default]
    Applications,
    Processes,
    Performance,
    Networking,
    Services,
    Users,
}

impl Page {
    const ALL: [Page; 6] = [
        Page::Applications,
        Page::Processes,
        Page::Performance,
        Page::Networking,
        Page::Services,
        Page::Users,
    ];
}

/// What End Task or End Process is waiting on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Scope(String),
    /// A window whose client runs in no app scope, by the compositor's id for it, and that
    /// client's pid and start time as first sampled with the window up.
    Client {
        window: u64,
        pid: i32,
        start: u64,
    },
    /// End Process's process, or End Process Tree's with every one under it, the root first.
    Processes(Vec<Held>),
}

/// A process End Process asked about, with the pidfd opened then, so no later signal reaches a
/// pid reused since. Two are equal when pid and start time are.
#[derive(Clone, Debug)]
pub struct Held {
    pub pid: i32,
    pub start: u64,
    fd: Rc<OwnedFd>,
}

impl PartialEq for Held {
    fn eq(&self, o: &Held) -> bool {
        (self.pid, self.start) == (o.pid, o.start)
    }
}

impl Eq for Held {}

/// An [`Ending::mark`] and the windows mapped before its close went out.
type Mark = (u64, Before);

/// A program's scope unit and name.
type UnheardOf = (String, String);

/// The windows mapped before an ending's close went out.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Before {
    /// As the compositor read them, in order with the close.
    Read(Vec<u64>),
    /// The compositor could not say: those of the last sample before the close.
    Sampled(Vec<u64>),
}

impl Before {
    fn ids(&self) -> &[u64] {
        match self {
            Before::Read(ids) | Before::Sampled(ids) => ids,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Ending {
    target: Target,
    name: String,
    since: Instant,
    /// End Now was offered already.
    asked: bool,
    /// Names the answer to [`TaskMgr::mapped_windows`] on [`TaskMgr::marks`]; the endings of one
    /// End Task share it.
    mark: u64,
    /// None until [`TaskMgr::mapped_windows`] answers; a window of the program's not among them
    /// is its box in answer.
    before: Option<Before>,
    /// When it began: its boxes are read only from a window list asked since.
    began: Instant,
    /// The program's other windows while its box is up.
    shown: Vec<u64>,
    /// It answered with a box, which the user has yet to answer.
    answered: bool,
    /// When the first list showing its box gone, the other windows up, was asked.
    settling: Option<Instant>,
    /// When the sample it asked for, for a newer window list, is due.
    look_again: Option<Instant>,
}

impl Ending {
    /// A sample `after` from `now`, unless one it asked for is still to come.
    fn look_again(&mut self, now: Instant, after: Duration) -> Option<Duration> {
        let due = self.look_again.is_none_or(|at| now >= at);
        due.then(|| {
            self.look_again = Some(now + after);
            after
        })
    }
}

#[derive(Clone, Debug)]
enum Ask {
    /// End Process, or End Process Tree with the processes under the one named.
    EndProcess {
        name: String,
        procs: Vec<Held>,
    },
    EndNow(Target),
    /// End Now on the scope of a program that shows no window: up until its last process ends.
    EndUnheard(String),
    StopService(services::Job),
    LogOff(users::Job),
}

impl Ask {
    /// What the box asks to end, which takes it down once it has ended.
    fn target(&self) -> Option<Target> {
        match self {
            Ask::EndProcess { procs, .. } => Some(Target::Processes(procs.clone())),
            Ask::EndNow(t) => Some(t.clone()),
            Ask::EndUnheard(unit) => Some(Target::Scope(unit.clone())),
            Ask::StopService(_) | Ask::LogOff(_) => None,
        }
    }
}

/// Whether `t` is still running in the snapshot with these `scopes` and process `starts`.
fn alive(starts: &HashMap<i32, u64>, scopes: &[Scope], t: &Target) -> bool {
    match t {
        Target::Scope(unit) => scopes.iter().any(|s| &s.unit == unit),
        Target::Client { pid, start, .. } => starts.get(pid) == Some(start),
        Target::Processes(ps) => ps.iter().any(|p| starts.get(&p.pid) == Some(&p.start)),
    }
}

/// The windows in `snap` that `t`'s program shows, then those they own from other clients, as a
/// file chooser a portal opens for it.
fn windows_of<'a>(
    snap: &'a Snapshot,
    entries: &[AppEntry],
    t: &Target,
) -> (Vec<&'a AppWindow>, Vec<&'a AppWindow>) {
    let windows = snap.windows.as_deref().unwrap_or(&[]);
    let pid = |w: &AppWindow| i32::try_from(w.pid).unwrap_or(0);
    let mine = |w: &&AppWindow| match t {
        Target::Scope(unit) => (snap.scopes.iter())
            .find(|s| &s.unit == unit)
            .is_some_and(|sc| is_program_window(sc, &snap.scopes, entries, w, &snap.sandboxed)),
        Target::Client { pid: p, .. } => pid(w) == *p,
        Target::Processes(ps) => ps.iter().any(|p| p.pid == pid(w)),
    };
    let own: Vec<&AppWindow> = windows.iter().filter(mine).collect();
    let owned = (windows.iter())
        .filter(|w| w.owner != 0 && !own.iter().any(|o| o.id == w.id))
        .filter(|w| own.iter().any(|o| o.id == w.owner));
    let owned = owned.collect();
    (own, owned)
}

/// Whether End Task or End Process still waits on `t`: it runs and, where `snap` knows the
/// windows, a program still shows one (since End Task spares a tray program that closed them),
/// or the one window is still up.
fn waits_on(starts: &HashMap<i32, u64>, snap: &Snapshot, entries: &[AppEntry], t: &Target) -> bool {
    let shows = |unit: &String| {
        let (Some(windows), Some(sc)) = (
            snap.windows.as_deref(),
            snap.scopes.iter().find(|s| &s.unit == unit),
        ) else {
            return true;
        };
        has_window(sc, &snap.scopes, entries, windows, &snap.sandboxed)
    };
    let up = |id: u64| (snap.windows.as_deref()).is_none_or(|ws| ws.iter().any(|w| w.id == id));
    alive(starts, &snap.scopes, t)
        && match t {
            Target::Scope(unit) => shows(unit),
            Target::Client { window: id, .. } => up(*id),
            Target::Processes(..) => true,
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    NewTask,
    Quit,
    Refresh,
    Speed(Speed),
    PerCore(bool),
    SelectColumns,
    OnTop(bool),
    /// The Applications menu's rows, on the selected row.
    SwitchTo,
    Minimize,
    Maximize,
    EndTask,
    GoToProcess,
    /// The process menu's rows, on the selected process.
    OpenLocation,
    EndProcess,
    EndProcessTree,
    Details,
    Properties,
    /// The service menu's rows, on the selected service.
    Service(Verb),
    OpenLog,
    /// The header menu's rows, on the open page's list.
    Header(HeaderAct<PickCol>),
    /// File > Show details for all processes, turned on or off.
    AllDetails(bool),
    About,
}

/// The details helper behind File > Show details for all processes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AllDetails {
    Off,
    /// Its password prompt is up.
    Starting,
    On,
}

/// What an action reaches, for [`TaskMgr::asks_admin`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    Service(reprisebus::services::Manager),
    /// A logind session of user `uid`.
    Session {
        uid: u32,
    },
}

type Started = Result<elevated::Helper, elevated::Failure>;

/// Signals other users' processes, each a pid and start time, through the helper
/// ([`elevated::end_all`]), and tells of each, under the call's number, whether it was signalled.
type EndElevated = fn(u64, Vec<(i32, u64)>, i32, Sender<elevated::Signalled>, repriseapp::Waker);

/// One End Process's processes the helper was asked to end, until it has told of each: those it
/// signalled are waited on together, with the user's own the End signalled itself.
struct EndingElevated {
    call: u64,
    name: String,
    /// The user's own processes, already waited on.
    own: Vec<Held>,
    /// Each process given the helper, and once told, whether it was signalled.
    others: Vec<(Held, Option<bool>)>,
}

/// The pointer resting on a process row, by pid; `shown` once its command line is up. `pointer`
/// is where the pointer is now, so a re-sort or scroll that puts another process under it
/// closes the tip ([`pages::draw`]).
struct Tip {
    rest: Rest<i32>,
    shown: bool,
    pointer: (i32, i32),
}

pub struct TaskMgr {
    sampler: Option<sample::Sampler>,
    worker: Option<worker::Handle>,
    speed: Speed,
    suspended: bool,
    snap: Snapshot,
    tabs: TabStrip,
    /// The stop the keyboard rests on ([`focus`]).
    keys: focus::Stop,
    apps: List<Percents<TreeRows>>,
    forest: apptree::Forest,
    /// The Applications rows as shown.
    lines: Vec<apptree::Line>,
    /// The Applications branches open.
    open: std::collections::HashSet<NodeKey>,
    app_sort: (TreeCol, bool),
    /// The Applications columns shown, in order.
    app_cols: Vec<TreeCol>,
    /// The processes that showed a hint after their name ([`apptree::lines`]).
    hinted: HashSet<NodeKey>,
    /// The windows not answering pings, as the compositor reports them.
    hung: Vec<Hung>,
    hung_rx: Option<Receiver<Vec<Hung>>>,
    /// Later starts asking for the window: each raises it.
    requests: Option<instance::Requests>,
    procs: List<Percents<Vec<listview::Row>>>,
    proc_rows: Vec<ProcRow>,
    /// Process start times by pid, from the last snapshot.
    starts: HashMap<i32, u64>,
    /// The Processes columns shown, in order, and the widths a divider drag gave them.
    columns: Vec<ProcColumn>,
    widths: HashMap<ProcColumn, i32>,
    /// The Processes widths the last fit left, so a width that differs came from a divider drag.
    fitted: Vec<i32>,
    /// Image Name is to fill what the others leave.
    refit: bool,
    sort: (ProcColumn, bool),
    all_users: bool,
    uid: u32,
    cpu: History,
    cores: Vec<History>,
    mem: History,
    swap: History,
    per_core: bool,
    /// Options > Always On Top.
    on_top: bool,
    perf: perf::Perf,
    /// The CPU history graph's menu, or a process's.
    popup: Option<Popup<Act>>,
    bar: Bar,
    form: Form,
    /// The page, Performance pane (and its disk's partition count) and size `form` was built
    /// for.
    form_for: Option<(Page, (i32, i32))>,
    /// The Performance layout the form was built on.
    form_perf: Option<perf::Layout>,
    asks: Asks<Ask>,
    /// Select Columns, while open, and the page it is for.
    pick: Option<selectcols::Pick>,
    pick_for: Page,
    /// While Esc is down after its press reached the main window: whether nothing took it, so its
    /// release closes the window ([`TaskMgr::key_up`]).
    esc_down: Option<bool>,
    /// The Esc being handled is its key's first press, no repeat.
    esc_first: bool,
    /// A pointer button is down on the main window.
    pressed: bool,
    ending: Vec<Ending>,
    /// End Task on a program that answers ([`worker::end_task`]): its scope, whose
    /// windows to close, and whether it may be signalled when it shows none.
    end_task: fn(String, bool, worker::Unheard),
    /// The programs showing no window that End Task got no word on.
    unheard: (Sender<UnheardOf>, Receiver<UnheardOf>),
    /// Switch To, Minimize, Maximize, and End Task on one window ([`worker::on_window`]).
    on_window: fn(AppWindow, WindowAct),
    /// Reads the mapped windows in order with the window acts ([`worker::mapped_windows`]).
    mapped_windows: fn(worker::GotWindows),
    /// What [`TaskMgr::mapped_windows`] read for each [`Ending::mark`].
    marks: (Sender<Mark>, Receiver<Mark>),
    next_mark: u64,
    /// New Task...: the Run box ([`worker::new_task`]).
    new_task: fn(),
    /// A pidfd for a process End Process or End Now asks about ([`worker::open_process`]).
    open_process: fn(i32, u64) -> std::io::Result<OwnedFd>,
    /// Whether a process runs as a service ([`worker::in_service`]).
    in_service: fn(i32) -> bool,
    /// Each listed window's client pid and start time, as first sampled with the window up;
    /// None when no live process had that pid then.
    clients: HashMap<u64, Option<(i32, u64)>>,
    /// The program file a process runs ([`worker::exe_of`]).
    exe_of: fn(i32) -> Option<PathBuf>,
    entries: Arc<Vec<AppEntry>>,
    /// The Applications rows' icons by name and logical px ([`listview::icon_px`]).
    icons: HashMap<(String, i32), Option<Rc<Canvas>>>,
    tip: Option<Tip>,
    alt_arm: AltArm,
    /// The dialog look and text of the last event, for the message box's window.
    forms: Option<reprisekit::theme::Theme>,
    text: Option<Rc<reprisekit::text::TextRenderer>>,
    /// Where the state is kept, and what it last held.
    state: Option<(PathBuf, State)>,
    svc: svcpage::Svc,
    users: userpage::UsersPage,
    net: netpage::NetPage,
    errors: NoticeBox,
    about: AboutBox,
    app_icon: Option<Canvas>,
    /// End Now's icon, fetched in an event at each new icon scale: the box is raised without a
    /// `Ctx`.
    warn_icon: Option<Canvas>,
    /// The icon scale `app_icon` and `warn_icon` were fetched at.
    icons_scale: i32,
    /// The details sheets open, and how many windows have been numbered for them.
    details: Vec<details::Sheet>,
    windows_opened: usize,
    /// Whether the user is an administrator to polkit ([`reprisebus::polkit::is_admin`]), who is offered
    /// the details helper and End Process on other users' processes.
    admin: bool,
    all_details: AllDetails,
    /// Starts the details helper off the event loop and sends what came of it.
    start_details: fn(Sender<Started>, repriseapp::Waker),
    started: (Sender<Started>, Receiver<Started>),
    end_elevated: EndElevated,
    signalled: (Sender<elevated::Signalled>, Receiver<elevated::Signalled>),
    /// The End Processes the helper is still ending.
    ending_elevated: Vec<EndingElevated>,
    /// The number of the next call to `end_elevated`.
    next_call: u64,
    waker: repriseapp::Waker,
}

/// A column width from the state file, held to what a list can lay out and sum.
fn kept_width(w: i32) -> i32 {
    w.clamp(listview::MIN_COL_W, 10_000)
}

impl TaskMgr {
    pub fn new(sampler: Option<sample::Sampler>, entries: Vec<AppEntry>, uid: u32) -> TaskMgr {
        let mut t = TaskMgr {
            sampler,
            worker: None,
            speed: Speed::Normal,
            suspended: false,
            snap: Snapshot::default(),
            tabs: TabStrip::new(
                &[
                    &tr!("tab-applications"),
                    &tr!("tab-processes"),
                    &tr!("tab-performance"),
                    &tr!("tab-networking"),
                    &tr!("tab-services"),
                    &tr!("tab-users"),
                ],
                0,
            ),
            keys: focus::Stop::List,
            apps: List::new(Vec::new()),
            forest: apptree::Forest::default(),
            lines: Vec::new(),
            open: Default::default(),
            app_sort: (TreeCol::Name, true),
            app_cols: TreeCol::defaults(),
            hinted: HashSet::new(),
            hung: Vec::new(),
            hung_rx: None,
            requests: None,
            end_task: worker::end_task,
            unheard: channel(),
            on_window: worker::on_window,
            mapped_windows: worker::mapped_windows,
            marks: channel(),
            next_mark: 0,
            new_task: worker::new_task,
            open_process: worker::open_process,
            in_service: worker::in_service,
            clients: HashMap::new(),
            exe_of: worker::exe_of,
            procs: List::new(Vec::new()),
            proc_rows: Vec::new(),
            starts: HashMap::new(),
            columns: columns::defaults(),
            widths: HashMap::new(),
            fitted: Vec::new(),
            refit: false,
            sort: (ProcColumn::Cpu, false),
            all_users: false,
            uid,
            cpu: History::new(HISTORY),
            cores: Vec::new(),
            mem: History::new(HISTORY),
            swap: History::new(HISTORY),
            per_core: false,
            on_top: false,
            perf: perf::Perf::new(),
            popup: None,
            bar: Bar::new(Vec::<(&str, _)>::new()),
            form: Form::new(Vec::new()),
            form_for: None,
            form_perf: None,
            asks: Asks::new(ASK),
            pick: None,
            pick_for: Page::Processes,
            esc_down: None,
            esc_first: false,
            pressed: false,
            ending: Vec::new(),
            entries: Arc::new(entries),
            icons: HashMap::new(),
            tip: None,
            alt_arm: AltArm::default(),
            forms: None,
            text: None,
            state: None,
            svc: svcpage::Svc::new(),
            users: userpage::UsersPage::new(uid),
            net: netpage::NetPage::new(),
            errors: NoticeBox::default(),
            about: AboutBox::default(),
            app_icon: None,
            warn_icon: None,
            icons_scale: 0,
            details: Vec::new(),
            windows_opened: 0,
            admin: false,
            all_details: AllDetails::Off,
            start_details: |tx, wake| {
                std::thread::spawn(move || {
                    let _ = tx.send(elevated::Helper::start(elevated::Run::Inspect));
                    wake.wake();
                });
            },
            started: channel(),
            end_elevated: elevated::end_all,
            signalled: channel(),
            ending_elevated: Vec::new(),
            next_call: 0,
            waker: repriseapp::Waker::noop(),
        };
        t.show_columns();
        t.show_app_columns();
        t.apps.view.frame = true;
        t.procs.view.frame = true;
        t.apps.view.sorts = true;
        t.procs.view.sorts = true;
        t.procs.view.reorder = true;
        t.apps.view.reorder = true;
        t.apps.view.full_row = true;
        t.procs.view.full_row = true;
        // A process row's command line tip stands in for its cut cells'.
        t.procs.view.cell_tips = false;
        t.set_menus();
        t
    }

    fn page(&self) -> Page {
        Page::ALL[self.tabs.open.min(Page::ALL.len() - 1)]
    }

    fn set_menus(&mut self) {
        if self.bar.open.is_some() {
            return;
        }
        let mut file = MenuTree::new();
        file.push(MenuItem::item(&tr!("menu-new-task")));
        if self.admin {
            let on = self.all_details != AllDetails::Off;
            file.push(MenuItem::item(&tr!("menu-all-details")).checked(on));
        }
        file.push(MenuItem::Separator);
        file.push(MenuItem::item(&tr!("menu-exit")));
        let mut options = MenuTree::new();
        options.push(MenuItem::item(&tr!("menu-always-on-top")).checked(self.on_top));
        let mut speed = MenuTree::new();
        for s in Speed::ALL {
            speed.push(
                MenuItem::item(&s.label())
                    .radio(true)
                    .checked(self.speed == s),
            );
        }
        let mut history = MenuTree::new();
        for (item, _) in self.history_items() {
            history.push(item);
        }
        let mut view = MenuTree::new();
        view.push(MenuItem::item(&tr!("menu-refresh")).shortcut(Some("F5".into())));
        view.push_sub(MenuItem::item(&tr!("menu-update-speed")), speed);
        view.push(MenuItem::Separator);
        view.push_sub(MenuItem::item(&tr!("menu-cpu-history")), history);
        view.push(
            MenuItem::item(&tr!("menu-select-columns"))
                .enabled(self.shown_cols(self.page()).is_some()),
        );
        let help = repriseapp::about::help_menu(&tr!("menu-about"));
        let keep = (self.bar.active, self.bar.underline, self.bar.hot);
        self.bar = Bar::with_trees(vec![
            (tr!("menu-file"), file),
            (tr!("menu-options"), options),
            (tr!("menu-view"), view),
            (help.0, MenuTree::flat(help.1)),
        ]);
        (self.bar.active, self.bar.underline, self.bar.hot) = keep;
    }

    /// View > CPU History's items, also the CPU history graph's menu.
    fn history_items(&self) -> [(MenuItem, Act); 2] {
        [
            (
                MenuItem::item(&tr!("history-one-graph"))
                    .radio(true)
                    .checked(!self.per_core),
                Act::PerCore(false),
            ),
            (
                MenuItem::item(&tr!("history-per-cpu"))
                    .radio(true)
                    .checked(self.per_core),
                Act::PerCore(true),
            ),
        ]
    }

    /// Opens the CPU history graph's menu at `(x, y)`.
    fn open_history_menu(&mut self, x: i32, y: i32, ctx: &Ctx, by_keyboard: bool) -> Reply {
        let rows = (self.history_items().into_iter())
            .map(|(item, act)| (item, Some(act)))
            .collect();
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    /// The program file process `p` runs: from `/proc`, else as the details helper read it.
    fn file_of(&self, p: &ProcRow) -> Option<PathBuf> {
        (self.exe_of)(p.pid).or_else(|| p.exe.clone())
    }

    /// The selected process's menu; the file rows grey when its program file cannot be read
    /// (another user's process without the details helper, or one whose file is gone).
    fn proc_menu(&self) -> Option<Vec<(MenuItem, Option<Act>)>> {
        let p = self.selected_proc()?;
        let file = self.file_of(p).is_some();
        let own = p.uid == self.uid;
        let row = |label: String, live: bool, act: Act| {
            (MenuItem::item(&label).enabled(live), live.then_some(act))
        };
        let mut rows = vec![
            row(tr!("menu-open-location"), file, Act::OpenLocation),
            (MenuItem::Separator, None),
            row(tr!("menu-end-process"), self.may_end(p), Act::EndProcess),
        ];
        if self.page() == Page::Applications {
            rows.push(row(tr!("menu-end-process-tree"), own, Act::EndProcessTree));
        }
        rows.push((MenuItem::Separator, None));
        rows.push(row(tr!("menu-details"), true, Act::Details));
        rows.push(row(tr!("menu-properties"), file, Act::Properties));
        Some(rows)
    }

    /// The selected Applications row's menu: a process's, or for a program, Switch To, Minimize
    /// and Maximize grey when it shows no window, End Task for a helper. Go To Process and Details
    /// grey when its process is not listed.
    fn app_menu(&self) -> Option<Vec<(MenuItem, Option<Act>)>> {
        let Some(r) = self.selected_app() else {
            return self.proc_menu();
        };
        let window = !r.windows.is_empty();
        let row = |label: String, live: bool, act: Act| {
            (MenuItem::item(&label).enabled(live), live.then_some(act))
        };
        let (switch, act) = row(tr!("switch-to"), r.may_switch_to(), Act::SwitchTo);
        Some(vec![
            (switch.bold(true), act),
            row(tr!("menu-minimize"), window, Act::Minimize),
            row(tr!("menu-maximize"), window, Act::Maximize),
            (MenuItem::Separator, None),
            row(tr!("end-task"), r.may_end_task(), Act::EndTask),
            row(
                tr!("menu-go-to-process"),
                self.process_of(r).is_some(),
                Act::GoToProcess,
            ),
            row(
                tr!("menu-details"),
                self.process_of(r).is_some(),
                Act::Details,
            ),
        ])
    }

    /// The listed process behind program `r`: its first window's client, else the first of its
    /// app scope's.
    fn process_of(&self, r: &Program) -> Option<i32> {
        let listed = |pid: &i32| self.proc_rows.iter().any(|p| p.pid == *pid);
        let client = (r.windows.first()).and_then(|w| i32::try_from(w.pid).ok());
        let scope = (r.unit.as_ref())
            .and_then(|u| self.snap.scopes.iter().find(|s| s.unit == *u))
            .and_then(|s| s.pids.iter().copied().find(listed));
        client.filter(|p| *p != 0 && listed(p)).or(scope)
    }

    fn open_app_menu(&mut self, x: i32, y: i32, ctx: &Ctx, by_keyboard: bool) -> Reply {
        let Some(rows) = self.app_menu() else {
            return Reply::none();
        };
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    /// Go To Process: the Processes page, with the selected row's process selected and shown.
    fn go_to_process(&mut self, ctx: &Ctx) -> Reply {
        let pid = match self.page() {
            Page::Networking => self.conn_process().map(|p| p.pid),
            _ => self.selected_app().and_then(|r| self.process_of(r)),
        };
        let Some(pid) = pid else {
            return Reply::none();
        };
        self.tabs.open = Page::ALL
            .iter()
            .position(|p| *p == Page::Processes)
            .unwrap_or(1);
        self.page_shown();
        let at = self.proc_rows.iter().position(|p| p.pid == pid);
        if let Some(r) = pages::layout(self, ctx).list {
            self.procs.select(at, r, ctx);
            if let Some(i) = at {
                self.procs.reveal(i, r, ctx);
            }
        }
        Reply::redraw_all()
    }

    fn open_proc_menu(&mut self, x: i32, y: i32, ctx: &Ctx, by_keyboard: bool) -> Reply {
        let Some(rows) = self.proc_menu() else {
            return Reply::none();
        };
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
        Reply::redraw()
    }

    /// The selected process's program file, to open its folder or its Properties.
    fn proc_file(&self, argv: fn(&std::path::Path) -> Vec<std::ffi::OsString>) -> Reply {
        match self.selected_proc().and_then(|p| self.file_of(p)) {
            Some(exe) => Reply {
                spawn: vec![argv(&exe)],
                ..Reply::none()
            },
            None => Reply::none(),
        }
    }

    /// The handoff of the last later start that asked for the window, to raise it with.
    fn raise_asked(&mut self) -> Option<(WinId, instance::Handoff)> {
        let requests = self.requests.as_ref()?;
        std::iter::from_fn(|| requests.next())
            .last()
            .map(|r| (repriseapp::MAIN, r.handoff))
    }

    fn popup_event(&mut self, ev: &Event, ctx: &mut Ctx) -> Option<Reply> {
        let popup = self.popup.as_mut()?;
        let step = match ev {
            Event::Pointer(PointerInput::Press { x, y, .. }) => popup.press(*x, *y, ctx),
            Event::Pointer(PointerInput::Motion { x, y }) => {
                return Some(redraw(popup.motion(*x, *y, ctx)));
            }
            Event::Key(k) => popup.key(k, ctx),
            Event::Focus(false) => ctxmenu::Step::Closed,
            _ => return None,
        };
        Some(match step {
            ctxmenu::Step::Chosen(act) => {
                self.popup = None;
                match act {
                    Some(Act::EndProcess) => self.ask_end_process(ctx),
                    Some(Act::EndProcessTree) => self.ask_end_tree(ctx),
                    Some(Act::SwitchTo) => self.on_app_window(WindowAct::Activate),
                    Some(Act::Minimize) => self.on_app_window(WindowAct::Minimize),
                    Some(Act::Maximize) => self.on_app_window(WindowAct::Maximize),
                    Some(Act::EndTask) => Reply {
                        redraw: true,
                        ..self.end_task()
                    },
                    Some(Act::GoToProcess) => self.go_to_process(ctx),
                    Some(Act::Service(verb)) => self.service_verb(verb, ctx),
                    Some(Act::OpenLog) => self.open_log(ctx),
                    Some(Act::Header(h)) => self.header_act(h, ctx),
                    Some(a) => Reply {
                        redraw: true,
                        ..self.act(a)
                    },
                    None => Reply::redraw(),
                }
            }
            ctxmenu::Step::Closed => {
                self.popup = None;
                Reply::redraw()
            }
            ctxmenu::Step::Redraw => Reply::redraw(),
            ctxmenu::Step::None => Reply::none(),
        })
    }

    fn menu_act(&self, title: usize, path: &[usize]) -> Option<Act> {
        Some(match (title, path) {
            (0, [0]) => Act::NewTask,
            (0, [1]) if self.admin => Act::AllDetails(self.all_details == AllDetails::Off),
            (0, [i]) if *i == 2 + usize::from(self.admin) => Act::Quit,
            (1, [0]) => Act::OnTop(!self.on_top),
            (2, [0]) => Act::Refresh,
            (2, [1, i]) => Act::Speed(*Speed::ALL.get(*i)?),
            (2, [3, i]) => Act::PerCore(*i == 1),
            (2, [4]) => Act::SelectColumns,
            (3, [HELP_ABOUT]) => Act::About,
            _ => return None,
        })
    }

    fn act(&mut self, a: Act) -> Reply {
        match a {
            Act::NewTask => {
                (self.new_task)();
                return Reply::none();
            }
            Act::Quit => return quit(),
            Act::Refresh => {
                self.send(worker::Cmd::Now);
                self.services_shown();
                self.users_shown();
            }
            Act::Speed(s) => {
                self.speed = s;
                self.follow_visibility();
            }
            Act::PerCore(on) => self.per_core = on,
            Act::OnTop(on) => self.on_top = on,
            Act::AllDetails(true) => {
                self.all_details = AllDetails::Starting;
                (self.start_details)(self.started.0.clone(), self.waker.clone());
            }
            Act::AllDetails(false) => {
                self.all_details = AllDetails::Off;
                self.send(worker::Cmd::Helper(None));
            }
            Act::SelectColumns => return self.open_pick(),
            Act::OpenLocation => return self.proc_file(reprisefs::apps::open_location_argv),
            Act::Properties => return self.proc_file(reprisefs::apps::properties_argv),
            Act::Details => return self.open_details(),
            Act::About => {
                (self.about).open(tr!("title-about"), &tr!("title"), self.app_icon.clone());
                return Reply::redraw();
            }
            Act::EndProcess
            | Act::EndProcessTree
            | Act::Service(_)
            | Act::OpenLog
            | Act::SwitchTo
            | Act::Minimize
            | Act::Maximize
            | Act::EndTask
            | Act::GoToProcess
            | Act::Header(_) => return Reply::none(),
        }
        self.set_menus();
        self.persist();
        Reply::redraw()
    }

    /// Takes the state kept at `path`: the Options and View menus' picks, the open tab, the
    /// columns, their widths, each list's sort and the check boxes.
    pub fn restore(&mut self, path: PathBuf) {
        let s: State = repriseconf::statefile::load(&path);
        self.on_top = s.on_top;
        self.speed = s.speed;
        self.per_core = s.per_core;
        self.tabs.open = Page::ALL.iter().position(|&p| p == s.page).unwrap_or(0);
        if let Some(keys) = &s.columns {
            self.columns = columns::shown(keys.iter().filter_map(|k| columns::by_key(k)));
        }
        if let Some(sort) = Sort::find(&s.proc_sort, columns::by_key) {
            self.sort = sort;
        }
        if let Some(keys) = &s.app_columns {
            self.app_cols = TreeCol::shown(keys.iter().filter_map(|k| TreeCol::by_key(k)));
        }
        if let Some(sort) = Sort::find(&s.app_sort, TreeCol::by_key) {
            self.app_sort = sort;
        }
        self.show_app_columns();
        if let Some(keys) = &s.svc_columns {
            let picked = keys.iter().filter_map(|k| SvcCol::by_key(k));
            self.svc.cols = selectcols::first_then(SvcCol::Name, picked);
        }
        if let Some(sort) = Sort::find(&s.svc_sort, SvcCol::by_key) {
            self.svc.sort = sort;
        }
        self.svc.widths = (s.svc_widths.iter())
            .filter_map(|(k, &w)| Some((SvcCol::by_key(k)?, kept_width(w))))
            .collect();
        self.svc.system = s.system_services;
        self.show_svc_columns();
        if let Some(keys) = &s.net_columns {
            let picked = keys.iter().filter_map(|k| netpage::Col::by_key(k));
            self.net.cols = selectcols::first_then(netpage::Col::Process, picked);
        }
        if let Some(sort) = Sort::find(&s.net_sort, netpage::Col::by_key) {
            self.net.sort = sort;
        }
        self.net.show_columns();
        let user_col = |k: &str| userpage::COL_KEYS.iter().position(|&u| u == k);
        if let Some(sort) = Sort::find(&s.user_sort, user_col) {
            self.users.sort = sort;
            self.users.list.view.sort = Some(sort);
        }
        self.net.options = s.net_options;
        self.widths = (s.widths.iter())
            .filter_map(|(k, &w)| Some((columns::by_key(k)?, kept_width(w))))
            .filter(|&(c, _)| c != ProcColumn::Name)
            .collect();
        self.show_columns();
        self.set_menus();
        self.state = Some((path, self.kept()));
    }

    fn kept(&self) -> State {
        let key = |c: &ProcColumn| columns::spec(*c).key.to_string();
        let sort = |column: &str, ascending: bool| Some(Sort::new(column, ascending));
        State {
            on_top: self.on_top,
            speed: self.speed,
            per_core: self.per_core,
            page: self.page(),
            columns: (self.columns != columns::defaults())
                .then(|| self.columns.iter().map(key).collect()),
            widths: self.widths.iter().map(|(c, &w)| (key(c), w)).collect(),
            app_columns: (self.app_cols != TreeCol::defaults())
                .then(|| self.app_cols.iter().map(|c| c.key().to_string()).collect()),
            svc_columns: (self.svc.cols != SvcCol::ALL)
                .then(|| self.svc.cols.iter().map(|c| c.key().to_string()).collect()),
            svc_widths: (self.svc.widths.iter())
                .map(|(c, &w)| (c.key().to_string(), w))
                .collect(),
            system_services: self.svc.system,
            net_columns: (self.net.cols != netpage::Col::defaults())
                .then(|| self.net.cols.iter().map(|c| c.key().to_string()).collect()),
            net_options: self.net.options,
            app_sort: sort(self.app_sort.0.key(), self.app_sort.1),
            proc_sort: sort(columns::spec(self.sort.0).key, self.sort.1),
            net_sort: sort(self.net.sort.0.key(), self.net.sort.1),
            svc_sort: sort(self.svc.sort.0.key(), self.svc.sort.1),
            user_sort: sort(userpage::COL_KEYS[self.users.sort.0], self.users.sort.1),
        }
    }

    /// Writes what changed since the state was last kept over the file, so two Task Managers
    /// keep each other's changes.
    fn persist(&mut self) {
        let now = self.kept();
        if let Some((path, saved)) = &mut self.state
            && *saved != now
            && repriseconf::statefile::save_changes(path, saved, &now)
        {
            *saved = now;
        }
    }

    /// The Processes list's columns from [`Self::columns`]; the sort falls back to Image Name when
    /// its column goes.
    fn show_columns(&mut self) {
        if !self.columns.contains(&self.sort.0) {
            self.sort = (ProcColumn::Name, true);
        }
        self.procs.view.columns = (self.columns.iter())
            .map(|&c| {
                let s = columns::spec(c);
                Column {
                    right: s.right,
                    ..Column::new(
                        &(s.title)(),
                        self.widths.get(&c).copied().unwrap_or(s.width),
                    )
                }
            })
            .collect();
        self.procs.view.rows.cols = (self.columns.iter().enumerate())
            .filter(|&(_, &c)| matches!(c, ProcColumn::Cpu | ProcColumn::Gpu))
            .map(|(i, _)| i)
            .collect();
        let at = self.columns.iter().position(|&c| c == self.sort.0);
        self.procs.view.sort = at.map(|i| (i, self.sort.1));
        self.fitted.clear();
        self.want_readings();
        self.refresh_procs();
        self.refit = true;
    }

    /// The Applications list's columns from [`Self::app_cols`], its rows' cells with them; the
    /// sort falls back to Name when its column goes.
    fn show_app_columns(&mut self) {
        if !self.app_cols.contains(&self.app_sort.0) {
            self.app_sort = (TreeCol::Name, true);
        }
        let v = &mut self.apps.view;
        v.columns = (self.app_cols.iter())
            .map(|&c| Column {
                right: !matches!(c, TreeCol::Name | TreeCol::CommandLine),
                ..Column::new(&tree_title(c), tree_width(c))
            })
            .collect();
        v.rows.cols = (self.app_cols.iter().enumerate())
            .filter(|&(_, &c)| matches!(c, TreeCol::Cpu | TreeCol::Gpu))
            .map(|(i, _)| i)
            .collect();
        let at = self.app_cols.iter().position(|&c| c == self.app_sort.0);
        v.sort = at.map(|i| (i, self.app_sort.1));
        v.arrow_room = None;
        for ((row, _), l) in v.rows.rows.0.iter_mut().zip(&self.lines) {
            row.cells = self.app_cols.iter().map(|&c| l.cell(c)).collect();
        }
        self.want_readings();
        self.refit = true;
    }

    /// Keeps the widths the user gave the Processes and Services columns, all but the one that
    /// fills the rest (Image Name, [`svcpage::Svc::filler`]), and refits so that one takes up
    /// what they gave or took.
    fn note_widths(&mut self) {
        let cols = self.columns.iter().zip(&self.procs.view.columns);
        let mut dragged = self.svc.note_widths();
        for (i, (c, col)) in cols.enumerate().skip(1) {
            let own = (self.widths.get(c).copied()).unwrap_or(columns::spec(*c).width);
            if self.fitted.get(i).copied().unwrap_or(own) == col.width {
                continue;
            }
            dragged = true;
            self.widths.insert(*c, col.width);
        }
        self.refit |= dragged;
        self.persist();
    }

    /// Every list lets go, as a page switched from mid-press leaves its list holding the thumb, and
    /// the Processes and Services widths are kept. True when a part lit under `styled` let go.
    fn let_go_lists(&mut self, styled: bool) -> bool {
        let lit = self.apps.let_go()
            | self.procs.let_go()
            | self.svc.list.let_go()
            | self.users.list.let_go()
            | self.net.list.let_go()
            | self.perf.sensors.let_go();
        let tiles = self.perf.list.release();
        self.note_widths();
        (lit && styled) || tiles
    }

    /// Fits each list's reading column to the list area. Past [`pages::CLIENT`] the lists fit the
    /// list area the first size gives, Services' Name and Description widening only as far as
    /// their widest cells, so every list keeps a name beside its figures.
    fn fit_lists(&mut self, ctx: &Ctx) {
        let lay = pages::layout_with(self, ctx, Some(&pages::RowLabels::shown()));
        let (svc_list, net_list) = (lay.svc().list, lay.net().list);
        let spare = (ctx.size.0 - ctx.theme.text.size(pages::CLIENT).0).max(0);
        let near = |r: Rect| Rect::new(r.x, r.y, (r.width - spare).max(1), r.height);
        let r = lay.list_area;
        let cm = ctx.theme.controls();
        self.apps.view.fill_beside_bar(0, near(lay.apps_list), &cm);
        if let Some(name) = self.apps.view.columns.first_mut() {
            name.width = name.width.max(NAME_MIN);
        }
        self.svc.fit(near(svc_list), svc_list, ctx);
        self.users.list.fill(userpage::FULL_NAME, near(r), ctx);
        let fill = &mut self.users.list.view.columns[userpage::FULL_NAME];
        fill.width = fill.width.max(userpage::FULL_NAME_W);
        self.net.list.view.fill_beside_bar(0, near(net_list), &cm);
        let process = &mut self.net.list.view.columns[0];
        process.width = process.width.max(netpage::Col::Process.width());
        // A Processes column keeps the width a drag gave it, else its own width but at least its
        // title (with the arrow while sorted). Image Name then fills beside the bar, the list
        // nearly always scrolls; past the floors the list scrolls sideways.
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let pid = pid_width(ctx);
        let sorted = self.procs.view.sort.map(|(i, _)| i);
        let cols = self.columns.iter().zip(&mut self.procs.view.columns);
        for (i, (c, col)) in cols.enumerate() {
            let title = if sorted == Some(i) {
                listview::sorted_title_width(col, &ctx.text, &p, px, ctx.theme.text)
            } else {
                listview::title_width(&col.title, &ctx.text, &p, px, ctx.theme.text)
            };
            col.width = match self.widths.get(c) {
                Some(&dragged) if i > 0 => dragged,
                _ if *c == ProcColumn::Pid => pid.max(title),
                _ => columns::spec(*c).width.max(title),
            };
        }
        let floor = self.procs.view.columns.first().map_or(0, |c| c.width);
        (self.procs.view).fill_beside_bar(0, near(r), &cm);
        if let Some(name) = self.procs.view.columns.first_mut() {
            name.width = name.width.max(floor);
        }
        self.fitted = self.procs.view.columns.iter().map(|c| c.width).collect();
        self.apps.follow(lay.apps_list, ctx);
        self.procs.follow(r, ctx);
        self.svc.list.follow(svc_list, ctx);
        self.users.list.follow(r, ctx);
        self.net.list.follow(net_list, ctx);
        self.refit = false;
    }

    fn pick_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(p) = &mut self.pick else {
            return Reply::none();
        };
        if ev == Event::CloseRequest {
            self.pick = None;
            return Reply::redraw_all();
        }
        match repriseapp::keys::form_input(&mut p.form, &ev, ctx) {
            Some(form::Event::Cancel | form::Event::Pressed(selectcols::CANCEL)) => {
                self.pick = None;
                Reply::redraw_all()
            }
            Some(form::Event::Default | form::Event::Pressed(selectcols::OK)) => {
                let picked = p.picked();
                self.pick = None;
                self.set_cols(self.pick_for, picked, ctx);
                Reply::redraw_all()
            }
            Some(form::Event::Pressed(id @ (selectcols::UP | selectcols::DOWN))) => {
                p.move_picked(id == selectcols::UP);
                Reply::redraw()
            }
            Some(form::Event::Changed(selectcols::LIST)) => {
                p.follow();
                Reply::redraw()
            }
            Some(form::Event::None) | None => Reply::none(),
            Some(_) => Reply::redraw(),
        }
    }

    /// The page just opened: its form, menus and what the sampler reads.
    fn page_shown(&mut self) {
        if self.keys != focus::Stop::Strip {
            self.focus(focus::Stop::List);
        }
        self.form_for = None;
        self.set_menus();
        self.want_readings();
        self.services_shown();
        self.users_shown();
        if self.page() == Page::Networking {
            self.refresh_net();
        }
        self.follow_hosts();
        self.persist();
    }

    /// Reads what the open page shows: the Applications columns, or the Processes columns
    /// picked.
    fn want_readings(&self) {
        let apps = self.page() == Page::Applications;
        let disk = self.columns.iter().any(|c| c.reads_disk());
        self.send(worker::Cmd::Disk(apps || disk));
        let drm = self.columns.iter().any(|c| c.reads_drm());
        let sheets = self.details.iter().any(|s| !s.ended);
        self.send(worker::Cmd::Gpu(apps || drm || sheets));
        self.send(worker::Cmd::Programs(apps));
        self.send(worker::Cmd::Net(self.wants_net()));
    }

    /// The open page or a picked column shows sockets.
    fn wants_net(&self) -> bool {
        let apps = self.page() == Page::Applications;
        self.page() == Page::Networking
            || self.columns.iter().any(|c| c.reads_net())
            || (apps && self.app_cols.iter().any(|c| c.reads_net()))
    }

    fn send(&self, cmd: worker::Cmd) {
        if let Some(w) = &self.worker {
            let _ = w.tx.send(cmd);
        }
    }

    /// Samples at the chosen speed while the window shows, and not at all while it is suspended.
    fn follow_visibility(&self) {
        let every = if self.suspended {
            None
        } else {
            self.speed.interval()
        };
        self.send(worker::Cmd::Every(every));
    }

    fn icon(&mut self, name: &str, ctx: &mut Ctx) -> Option<Rc<Canvas>> {
        let px = listview::icon_px(ctx.theme.text);
        self.icons
            .entry((name.to_string(), px))
            .or_insert_with(|| ctx.icons.get(name, px).map(Rc::new))
            .clone()
    }

    /// What came of starting the details helper: a helper started after the item was turned
    /// off is let go at once, off the event loop.
    fn details_started(&mut self, started: Started, ctx: &mut Ctx) {
        match (self.all_details, started) {
            (AllDetails::Starting, Ok(h)) => {
                self.send(worker::Cmd::Helper(Some(h)));
                self.all_details = AllDetails::On;
            }
            (AllDetails::Starting, Err(e)) => {
                self.all_details = AllDetails::Off;
                match e {
                    elevated::Failure::Dismissed => {}
                    elevated::Failure::NotAllowed => {
                        let icon = Some(ctx.box_icon(repriseapp::ERROR_ICON));
                        let text = reprisekit::kit_tr!("polkit-not-allowed");
                        self.errors.show(&tr!("title"), text, icon);
                    }
                    elevated::Failure::NoPkexec(why)
                    | elevated::Failure::NoGreeting(why)
                    | elevated::Failure::Other(why) => {
                        log::warn!("no details helper: {why}");
                    }
                }
            }
            (_, Ok(h)) => {
                std::thread::spawn(move || drop(h));
            }
            (_, Err(_)) => {}
        }
        self.set_menus();
    }

    /// Takes in a new snapshot: the rows, the histories and what End Task waits on.
    fn take(&mut self, s: Snapshot, ctx: &mut Ctx) {
        if s.helper_lost && self.all_details == AllDetails::On {
            self.all_details = AllDetails::Off;
            self.set_menus();
        }
        self.perf.take(&s);
        if let Some(cpu) = s.cpu {
            self.cpu.push(cpu);
            if self.cores.len() != s.cores.len() {
                self.cores = vec![History::new(HISTORY); s.cores.len()];
            }
            for (h, v) in self.cores.iter_mut().zip(&s.cores) {
                h.push(*v);
            }
        }
        let frac = |used: u64, total: u64| {
            if total == 0 {
                0.0
            } else {
                used as f64 / total as f64
            }
        };
        self.mem.push(frac(s.mem.used(), s.mem.total));
        self.swap.push(frac(s.mem.swap_used(), s.mem.swap_total));
        self.starts = s.procs.iter().map(|p| (p.pid, p.start)).collect();
        if let Some(windows) = &s.windows {
            self.clients
                .retain(|id, _| windows.iter().any(|w| w.id == *id));
            for w in windows {
                let pid = i32::try_from(w.pid).unwrap_or(0);
                let start = self.starts.get(&pid).filter(|_| pid > 0);
                (self.clients.entry(w.id)).or_insert(start.map(|&s| (pid, s)));
            }
        }
        self.snap = s;
        self.feed_details(Instant::now());
        self.refresh_apps(ctx);
        self.refresh_procs();
        if self.page() == Page::Networking {
            self.refresh_net();
        }
        self.check_ending();
    }

    fn set_hung(&mut self, hung: Vec<Hung>, ctx: &mut Ctx) {
        if hung != self.hung {
            self.hung = hung;
            self.refresh_apps(ctx);
            self.check_ending();
        }
    }

    /// The Applications tree from the last snapshot ([`apptree::build`]), its rows as
    /// [`TaskMgr::open`] and the sort show them, and the column titles with their totals.
    fn refresh_apps(&mut self, ctx: &mut Ctx) {
        let keep = self.selected_line().map(|l| l.key.clone());
        let entries = self.entries.clone();
        self.forest = apptree::build(&apptree::Session {
            procs: &self.snap.procs,
            uid: self.uid,
            scopes: &self.snap.scopes,
            windows: self.snap.windows.as_deref(),
            sandboxed: &self.snap.sandboxed,
            entries: &entries,
            hung: &self.hung,
        });
        self.relines(keep, ctx);
    }

    /// The Applications rows again after the tree, a branch or the sort changed; `keep` stays
    /// selected while it shows.
    fn relines(&mut self, keep: Option<NodeKey>, ctx: &mut Ctx) {
        let commands = self.app_cols.contains(&TreeCol::CommandLine);
        let (lines, at) = apptree::lines(
            &self.forest,
            &self.snap.procs,
            &self.open,
            self.app_sort,
            commands,
            &mut self.hinted,
        );
        self.lines = lines;
        let rows: Vec<(listview::Row, Branch)> = (0..self.lines.len())
            .map(|i| {
                let icon = self.lines[i].icon.clone();
                let l = &self.lines[i];
                let branch = Branch {
                    depth: l.depth,
                    open: l.open,
                };
                let cells = self.app_cols.iter().map(|&c| l.cell(c)).collect();
                let row = listview::Row {
                    icon: icon.and_then(|n| self.icon(&n, ctx)),
                    cells,
                };
                (row, branch)
            })
            .collect();
        let v = &mut self.apps.view;
        v.rows.rows = TreeRows(rows);
        v.groups = [
            (at.background > 0).then(|| Group {
                title: tr!("section-applications"),
                first: 0,
            }),
            (at.background < at.reprise).then(|| Group {
                title: tr!("section-background"),
                first: at.background,
            }),
            (at.reprise < at.others).then(|| Group {
                title: tr!("section-reprise"),
                first: at.reprise,
            }),
            (at.others < self.lines.len()).then(|| Group {
                title: tr!("section-processes"),
                first: at.others,
            }),
        ]
        .into_iter()
        .flatten()
        .collect();
        let at = keep.and_then(|k| self.lines.iter().position(|l| l.key == k));
        v.selection.set_only(at);
        v.top = v.top.min(self.lines.len().saturating_sub(1));
        self.title_apps(ctx);
    }

    /// The Applications column titles, each with the machine's total for it as its figure where
    /// one is known, and each column widened to its header.
    fn title_apps(&mut self, ctx: &Ctx) {
        let s = &self.snap;
        let pct = |used: u64, total: u64| (total > 0).then(|| used as f64 / total as f64);
        let (vram_used, vram_total) = (s.devices.gpus.iter())
            .filter_map(|g| g.vram)
            .fold((0, 0), |(u, t), (a, b)| (u + a, t + b));
        let busiest = |v: &mut dyn Iterator<Item = f64>| v.reduce(f64::max);
        let total = |c: TreeCol| match c {
            TreeCol::Name
            | TreeCol::Pid
            | TreeCol::CommandLine
            | TreeCol::Connections
            | TreeCol::TcpIn
            | TreeCol::TcpOut => None,
            TreeCol::Cpu => s.cpu,
            TreeCol::Memory => pct(s.mem.used(), s.mem.total),
            TreeCol::Swap => pct(s.mem.swap_used(), s.mem.swap_total),
            TreeCol::Disk => busiest(
                &mut s
                    .devices
                    .disks
                    .iter()
                    .filter_map(|d| d.rates.map(|r| r.active)),
            ),
            TreeCol::Gpu => busiest(&mut s.devices.gpus.iter().filter_map(|g| g.busy)),
            TreeCol::GpuMemory => pct(vram_used, vram_total),
        };
        for (col, &c) in self.apps.view.columns.iter_mut().zip(&self.app_cols) {
            col.title = tree_title(c);
            col.figure = total(c).map(|f| {
                tr!(
                    "column-total",
                    percent = ((f * 100.0).round() as u64).to_string()
                )
            });
        }
        let before: Vec<i32> = self.apps.view.columns.iter().map(|c| c.width).collect();
        let (p, px) = (ctx.theme.paint(), ctx.theme.fonts.size_px);
        let pid = self.app_cols.iter().position(|&c| c == TreeCol::Pid);
        if let Some(col) = pid.and_then(|i| self.apps.view.columns.get_mut(i)) {
            col.width = col.width.max(pid_width(ctx));
        }
        (self.apps.view).fit_titles(&ctx.text, &p, px, ctx.theme.text);
        self.refit |= self.apps.view.columns.iter().map(|c| c.width).ne(before);
    }

    /// Sorts the Applications rows by column `col`, the same column again the other way.
    fn sort_apps(&mut self, col: usize, ctx: &mut Ctx) {
        let Some(&c) = self.app_cols.get(col) else {
            return;
        };
        let ascending = match self.app_sort {
            (old, asc) if old == c => !asc,
            _ => c.ascending(),
        };
        self.app_sort = (c, ascending);
        self.apps.view.sort = Some((col, ascending));
        let keep = self.selected_line().map(|l| l.key.clone());
        self.relines(keep, ctx);
        self.persist();
    }

    /// Opens or closes the branch on Applications row `row`; a row under it that was selected
    /// hands the selection to it.
    fn toggle(&mut self, row: usize, ctx: &mut Ctx) {
        let Some(l) = self.lines.get(row) else {
            return;
        };
        let key = l.key.clone();
        let depth = l.depth;
        let inside = (self.apps.selected())
            .filter(|&s| s > row)
            .is_some_and(|s| self.lines[row + 1..=s].iter().all(|l| l.depth > depth));
        if !self.open.remove(&key) {
            self.open.insert(key.clone());
        }
        let keep = match inside {
            true => Some(key),
            false => self.selected_line().map(|l| l.key.clone()),
        };
        self.relines(keep, ctx);
    }

    /// Left or Right on the selected Applications row.
    fn tree_key(&mut self, right: bool, r: Rect, ctx: &mut Ctx) -> Reply {
        let Some(row) = self.apps.selected() else {
            return Reply::none();
        };
        match self.apps.view.tree_step(row, right) {
            Some(TreeStep::Toggle(i)) => self.toggle(i, ctx),
            Some(TreeStep::Select(i)) => {
                self.apps.select(Some(i), r, ctx);
                self.apps.view.focus_ring = true;
            }
            None => return Reply::none(),
        }
        Reply::redraw()
    }

    /// The summary over the Applications list: how many programs and processes run.
    pub(crate) fn summary(&self) -> String {
        tr!(
            "apps-summary",
            programs = apptree::programs(&self.forest),
            processes = apptree::count(&self.forest)
        )
    }

    fn refresh_procs(&mut self) {
        let keep = self.selected_proc().map(|p| p.pid);
        let mut rows: Vec<ProcRow> = (self.snap.procs.iter())
            .filter(|p| self.all_users || p.uid == self.uid)
            .cloned()
            .collect();
        columns::sort(&mut rows, self.sort.0, self.sort.1);
        self.procs.view.rows.rows = (rows.iter())
            .map(|p| listview::Row {
                icon: None,
                cells: self.columns.iter().map(|&c| columns::text(c, p)).collect(),
            })
            .collect();
        self.proc_rows = rows;
        let at = keep.and_then(|pid| self.proc_rows.iter().position(|p| p.pid == pid));
        self.procs.view.selection.set_only(at);
        let n = self.proc_rows.len();
        self.procs.view.top = self.procs.view.top.min(n.saturating_sub(1));
    }

    /// The selected process: on Applications, a process row's, else the Processes list's.
    fn selected_proc(&self) -> Option<&ProcRow> {
        if self.page() != Page::Applications {
            return self.procs.selected().and_then(|i| self.proc_rows.get(i));
        }
        match self.selected_line()?.key {
            NodeKey::Process(pid, start) => {
                (self.snap.procs.iter()).find(|p| p.pid == pid && p.start == start)
            }
            NodeKey::Program(_) => None,
        }
    }

    fn selected_line(&self) -> Option<&apptree::Line> {
        self.apps.selected().and_then(|i| self.lines.get(i))
    }

    /// The program on the selected Applications row, when that row is a program's.
    fn selected_app(&self) -> Option<&Program> {
        let l = self.selected_line()?;
        let NodeKey::Program(_) = l.key else {
            return None;
        };
        self.forest.programs.get(l.program?)
    }

    /// Drops what is done ([`waits_on`]) and offers End Now as docs/programs.md's End Task says:
    /// a box is a window of the program's, or one they own, not up before the close went out.
    fn check_ending(&mut self) {
        for (mark, before) in self.marks.1.try_iter() {
            for e in self.ending.iter_mut().filter(|e| e.mark == mark) {
                e.before = Some(before.clone());
            }
        }
        let (starts, snap, entries) = (&self.starts, &self.snap, &self.entries);
        let waits = |t: &Target| waits_on(starts, snap, entries, t);
        let runs = |unit: &String| snap.scopes.iter().any(|s| &s.unit == unit);
        self.ending.retain(|e| waits(&e.target));
        self.asks.withdraw(|a| match a {
            Ask::EndUnheard(unit) => !runs(unit),
            a => a.target().is_some_and(|t| !waits(&t)),
        });
        for (unit, name) in self.unheard.1.try_iter() {
            let target = Some(Target::Scope(unit.clone()));
            let waited = self
                .ending
                .iter()
                .any(|e| Some(&e.target) == target.as_ref());
            let up = self.asks.iter().any(|(_, a)| a.target() == target);
            if runs(&unit) && !waited && !up {
                let b = end_now_box(&name, true, self.warn_icon.clone());
                self.asks.ask(b, Ask::EndUnheard(unit));
            }
        }
        let now = Instant::now();
        let mut cancelled = Vec::new();
        // The longest wait an ending asked a sample after.
        let mut look = None;
        let listed = snap.listed;
        let asked_since = |t: Instant| listed.is_some_and(|l| l >= t);
        for e in self.ending.iter_mut().filter(|e| !e.asked) {
            let (own, owned) = windows_of(snap, entries, &e.target);
            let hung = (own.iter())
                .any(|w| (self.hung.iter()).any(|(a, p)| *a == w.app_id && *p == w.pid));
            let list = listed.filter(|&l| snap.windows.is_some() && l >= e.began);
            if let (Some(l), Some(before)) = (list, &e.before) {
                let shows = [own, owned].concat();
                let boxes: Vec<u64> = (shows.iter())
                    .filter(|w| !before.ids().contains(&w.id))
                    .map(|w| w.id)
                    .collect();
                if !boxes.is_empty() {
                    e.shown = (shows.iter())
                        .map(|w| w.id)
                        .filter(|id| !boxes.contains(id))
                        .collect();
                    e.settling = None;
                } else if e.answered {
                    if (e.shown.iter()).all(|id| shows.iter().any(|w| w.id == *id)) {
                        match e.settling {
                            Some(at) if l >= at + SETTLE => cancelled.push(e.target.clone()),
                            Some(_) => look = look.max(e.look_again(now, LOOK_AGAIN)),
                            None => {
                                e.settling = Some(l);
                                look = look.max(e.look_again(now, SETTLE));
                            }
                        }
                        continue;
                    }
                    e.answered = false;
                    e.settling = None;
                    e.since = now;
                    e.look_again = None;
                    look = look.max(e.look_again(now, END_WAIT));
                }
                e.answered |= !boxes.is_empty();
            }
            let due = now.duration_since(e.since) >= END_WAIT;
            // With no list asked after the wait (none, or late past LIST_LATE), "no box" is
            // decided only where the compositor could not list the windows before the close.
            let fresh = snap.windows.is_some() && asked_since(e.since + END_WAIT);
            let late =
                snap.windows.is_none() || now.duration_since(e.since) >= END_WAIT + LIST_LATE;
            let unanswered = !e.answered
                && match &e.before {
                    None => false,
                    Some(_) if fresh => true,
                    Some(b) => late && matches!(b, Before::Sampled(_)),
                };
            if (due && hung) || (due && unanswered) {
                e.asked = true;
                self.asks.ask(
                    end_now_box(&e.name, true, self.warn_icon.clone()),
                    Ask::EndNow(e.target.clone()),
                );
            } else if due && !e.answered {
                look = look.max(e.look_again(now, LOOK_AGAIN));
            }
        }
        if let (Some(after), Some(w)) = (look, &self.worker) {
            worker::sample_after(w.tx.clone(), after);
        }
        self.ending.retain(|e| !cancelled.contains(&e.target));
    }

    /// End Task on the selected program, unless a helper: one in an app scope ends as
    /// [`worker::end_task`] does; windows in none, or a program listed for a window outside its
    /// scope (a sandbox's), are asked to close one by one ([`TaskMgr::end_lone`]), which never
    /// signals the scope. One not answering offers End Now at once.
    fn end_task(&mut self) -> Reply {
        let Some(prog) = self.selected_app().filter(|p| p.may_end_task()).cloned() else {
            return Reply::none();
        };
        let at = self.selected_line().and_then(|l| l.program);
        let task = at.map_or_else(
            || prog.name.clone(),
            |i| apptree::program_name(&self.forest, i),
        );
        let Some(unit) = prog.unit else {
            return self.end_lone(prog.windows, task, prog.hung);
        };
        let sc = self.snap.scopes.iter().find(|s| s.unit == unit);
        // A window of no known client stays with the scope: End Now has no process of its own.
        let inside = |w: &AppWindow| {
            w.pid == 0
                || sc.is_some_and(|sc| i32::try_from(w.pid).is_ok_and(|p| sc.pids.contains(&p)))
        };
        if sc.is_some() && !prog.windows.iter().all(inside) {
            return self.end_lone(prog.windows, task, prog.hung);
        }
        if prog.hung {
            let target = Target::Scope(unit);
            self.offer_end_now(target, &task);
            return Reply::redraw_all();
        }
        if sc.is_none() {
            return Reply::none();
        }
        self.wait_for(Target::Scope(unit.clone()), task.clone());
        let unheard = self.unheard(unit.clone(), task, prog.windows.is_empty());
        (self.end_task)(unit, !prog.helper, unheard);
        Reply::redraw()
    }

    /// Has End Now offered for program `task` in scope `unit` when no word comes on its windows
    /// and it is `windowless`; the wait for one showing a window offers it itself.
    fn unheard(&self, unit: String, task: String, windowless: bool) -> worker::Unheard {
        let tx = self.unheard.0.clone();
        let sampler = self.worker.as_ref().map(|w| w.tx.clone());
        Box::new(move || {
            if !windowless {
                return;
            }
            let _ = tx.send((unit, task));
            if let Some(s) = sampler {
                let _ = s.send(worker::Cmd::Now);
            }
        })
    }

    /// End Now for `target`, unless it is up already.
    fn offer_end_now(&mut self, target: Target, task: &str) {
        self.ending.retain(|e| e.target != target);
        if !(self.asks.iter()).any(|(_, a)| matches!(a, Ask::EndNow(t) if *t == target)) {
            let b = end_now_box(task, false, self.warn_icon.clone());
            self.asks.ask(b, Ask::EndNow(target));
        }
    }

    /// End Task on `windows`, whose clients run in no app scope: asks each to close, and offers
    /// End Now (at once, for each client, when the program is not answering) only for clients
    /// [`TaskMgr::client_of`] names. The compositor's End Program stays the way to end any other.
    fn end_lone(&mut self, windows: Vec<AppWindow>, task: String, hung: bool) -> Reply {
        if hung {
            let process = |t: &Target| match t {
                Target::Client { pid, start, .. } => Some((*pid, *start)),
                _ => None,
            };
            let mut clients: Vec<Target> = Vec::new();
            for t in windows.iter().filter_map(|w| self.client_of(w)) {
                if !clients.iter().any(|c| process(c) == process(&t)) {
                    clients.push(t);
                }
            }
            if !clients.is_empty() {
                for t in clients {
                    self.offer_end_now(t, &task);
                }
                return Reply::redraw_all();
            }
        }
        let mark = self.read_mapped();
        for w in windows {
            let act = match self.client_of(&w) {
                Some(target) => {
                    self.wait_marked(target, task.clone(), mark);
                    WindowAct::EndTask
                }
                None => WindowAct::Close,
            };
            (self.on_window)(w, act);
        }
        Reply::redraw()
    }

    /// What End Now may end for window `w`, whose client runs in no app scope: its client as
    /// first sampled with the window up, when that is still the same process, one of the user's,
    /// and no service's ([`worker::in_service`]).
    fn client_of(&self, w: &AppWindow) -> Option<Target> {
        let &(pid, start) = self.clients.get(&w.id)?.as_ref()?;
        let p = (self.snap.procs.iter()).find(|p| p.pid == pid && p.start == start)?;
        (i32::try_from(w.pid) == Ok(pid) && p.uid == self.uid && !(self.in_service)(pid)).then_some(
            Target::Client {
                window: w.id,
                pid,
                start,
            },
        )
    }

    /// Waits on `target` with the windows [`TaskMgr::read_mapped`] reads now. Its callers send the
    /// close or signal after it, so that read predates it.
    fn wait_for(&mut self, target: Target, name: String) {
        let mark = self.read_mapped();
        self.wait_marked(target, name, mark);
    }

    /// Reads the mapped windows in order with the window acts sent after it, for the endings
    /// [`TaskMgr::wait_marked`] gives the mark it returns.
    fn read_mapped(&mut self) -> u64 {
        let mark = self.next_mark;
        self.next_mark += 1;
        let tx = self.marks.0.clone();
        let sampled: Vec<u64> = (self.snap.windows.iter().flatten()).map(|w| w.id).collect();
        (self.mapped_windows)(Box::new(move |ids| {
            let before = ids.map_or(Before::Sampled(sampled), Before::Read);
            let _ = tx.send((mark, before));
        }));
        mark
    }

    /// Waits on `target`, judging its boxes against the windows read for `mark`, and samples
    /// again once [`END_WAIT`] is up, so End Now is offered with Update Speed paused or the window
    /// minimized too.
    fn wait_marked(&mut self, target: Target, name: String, mark: u64) {
        if let Some(w) = &self.worker {
            worker::sample_after(w.tx.clone(), END_WAIT);
        }
        // Asked again while its box is up, it is still answering the first time; once the box
        // went, it is asked afresh.
        self.ending
            .retain(|e| e.target != target || e.settling.is_none());
        let e = match self.ending.iter().position(|e| e.target == target) {
            Some(i) => self.ending.remove(i),
            None => Ending {
                target,
                name,
                since: Instant::now(),
                asked: false,
                mark,
                before: None,
                began: Instant::now(),
                shown: Vec::new(),
                answered: false,
                settling: None,
                look_again: None,
            },
        };
        self.ending.push(Ending {
            since: Instant::now(),
            asked: false,
            ..e
        });
    }

    /// A double click or Enter on Applications row `row`: Switch To on a program showing a
    /// window, else the row's branch opens or closes.
    fn activate(&mut self, row: usize, ctx: &mut Ctx) -> Reply {
        if self.selected_app().is_some_and(Program::may_switch_to) {
            return self.switch_to();
        }
        if self.lines.get(row).is_some_and(|l| l.open.is_some()) {
            self.toggle(row, ctx);
            return Reply::redraw();
        }
        Reply::none()
    }

    fn switch_to(&mut self) -> Reply {
        self.on_app_window(WindowAct::Activate)
    }

    /// Does `act` to the selected program's first window. A program has none without the
    /// compositor's window list, and then the act does nothing.
    fn on_app_window(&mut self, act: WindowAct) -> Reply {
        if let Some(w) = self.selected_app().and_then(|r| r.windows.first().cloned()) {
            (self.on_window)(w, act);
        }
        Reply::none()
    }

    /// Whether End Process may end `p`: the user's own, or for an administrator any but PID 1
    /// and the kernel's threads, through the helper.
    fn may_end(&self, p: &ProcRow) -> bool {
        let kernel = p.pid == 2 || p.ppid == 2;
        p.uid == self.uid || (self.admin && p.pid != 1 && !kernel)
    }

    /// Whether an action on `reach` asks for an administrator's password, which its button, menu
    /// row and question show with the shield. An action polkit refuses outright is greyed instead
    /// ([`TaskMgr::service_may`], [`TaskMgr::session_allowed`]).
    pub(crate) fn asks_admin(&self, reach: Reach) -> bool {
        !self.admin
            && match reach {
                Reach::Service(m) => m == reprisebus::services::Manager::System,
                Reach::Session { uid } => uid != self.users.uid,
            }
    }

    fn ask_end_process(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.selected_proc().cloned() else {
            return Reply::none();
        };
        if !self.may_end(&p) {
            return Reply::none();
        }
        let held = match (self.open_process)(p.pid, p.start) {
            Ok(fd) => Held {
                pid: p.pid,
                start: p.start,
                fd: Rc::new(fd),
            },
            Err(e) => {
                log::info!("end process {}: {e}", p.pid);
                return Reply::none();
            }
        };
        let b = end_process_box(
            tr!(
                "end-process-text",
                name = p.name.as_str(),
                pid = p.pid.to_string()
            ),
            ctx,
        );
        self.asks.ask(
            b,
            Ask::EndProcess {
                name: p.name,
                procs: vec![held],
            },
        );
        Reply::redraw()
    }

    /// End Process Tree on the selected Applications process: asks first, as End Process does,
    /// naming the process and how many under it it holds a pidfd for.
    fn ask_end_tree(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.selected_proc().cloned() else {
            return Reply::none();
        };
        let key = NodeKey::Process(p.pid, p.start);
        let Some(node) = apptree::find(&self.forest, &self.snap.procs, &key) else {
            return Reply::none();
        };
        let mut all = Vec::new();
        apptree::subtree(node, &mut all);
        let procs: Vec<&ProcRow> = (all.iter())
            .map(|&i| &self.snap.procs[i])
            .filter(|q| q.uid == self.uid)
            .collect();
        if procs.first().is_none_or(|q| q.pid != p.pid) {
            return Reply::none();
        }
        let mut held = Vec::new();
        for q in procs {
            match (self.open_process)(q.pid, q.start) {
                Ok(fd) => held.push(Held {
                    pid: q.pid,
                    start: q.start,
                    fd: Rc::new(fd),
                }),
                Err(e) if q.pid == p.pid => {
                    log::info!("end process tree {}: {e}", p.pid);
                    return Reply::none();
                }
                Err(e) => log::info!("end process tree {}: {}: {e}", p.pid, q.pid),
            }
        }
        let b = end_process_box(
            tr!(
                "end-tree-text",
                name = p.name.as_str(),
                pid = p.pid.to_string(),
                under = held.len() - 1
            ),
            ctx,
        );
        self.asks.ask(
            b,
            Ask::EndProcess {
                name: p.name,
                procs: held,
            },
        );
        Reply::redraw()
    }

    fn answered(&mut self, ask: Ask, button: Option<usize>, ctx: &Ctx) {
        // Answered either way, End Now ends the wait, and with it the pidfds it holds.
        if let Ask::EndNow(t) = &ask {
            self.ending.retain(|e| &e.target != t);
        }
        if button != Some(0) {
            return;
        }
        match ask {
            Ask::EndProcess { name, procs } => {
                // Signal 0 only checks; SIGTERM goes after the window read, so a box it raises
                // is never among the windows up before.
                let mut fds: Vec<(i32, OwnedFd)> = Vec::new();
                let (mut own, mut others) = (Vec::new(), Vec::new());
                for h in procs {
                    match worker::signal(&h.fd, 0).and_then(|()| h.fd.try_clone()) {
                        Ok(fd) => {
                            fds.push((h.pid, fd));
                            own.push(h);
                        }
                        Err(e) if self.denied(&e) => others.push(h),
                        Err(e) => log::info!("end process {}: {e}", h.pid),
                    }
                }
                if !own.is_empty() {
                    self.wait_for(Target::Processes(own.clone()), name.clone());
                    worker::signal_in_order(fds, SIGTERM);
                }
                if !others.is_empty() {
                    let keys = others.iter().map(|h| (h.pid, h.start)).collect();
                    let call = self.signal_elevated(keys, SIGTERM);
                    self.ending_elevated.push(EndingElevated {
                        call,
                        name,
                        own,
                        others: others.into_iter().map(|h| (h, None)).collect(),
                    });
                }
            }
            Ask::EndNow(Target::Client { window, pid, start }) => {
                match (self.open_process)(pid, start).and_then(|fd| worker::signal(&fd, SIGKILL)) {
                    Ok(()) => {}
                    Err(e) => log::info!("end window {window} now: pid {pid}: {e}"),
                }
            }
            Ask::EndNow(Target::Scope(unit)) | Ask::EndUnheard(unit) => {
                worker::kill_scope(unit, SIGKILL);
            }
            Ask::EndNow(Target::Processes(procs)) => {
                let mut others = Vec::new();
                for h in &procs {
                    match worker::signal(&h.fd, SIGKILL) {
                        Err(e) if self.denied(&e) => others.push((h.pid, h.start)),
                        Err(e) if e.raw_os_error() != Some(libc::ESRCH) => {
                            log::warn!("end process {} now: {e}", h.pid);
                        }
                        _ => {}
                    }
                }
                if !others.is_empty() {
                    self.signal_elevated(others, SIGKILL);
                }
            }
            Ask::StopService(job) => self.run_service_job(job, ctx),
            Ask::LogOff(job) => self.run_user_job(job, ctx),
        }
    }

    /// Has the helper send `sig` to `procs`; the call's number, which its reports carry.
    fn signal_elevated(&mut self, procs: Vec<(i32, u64)>, sig: i32) -> u64 {
        let call = self.next_call;
        self.next_call += 1;
        let told = self.signalled.0.clone();
        (self.end_elevated)(call, procs, sig, told, self.waker.clone());
        call
    }

    /// Takes in what the helper did with the processes End Process gave it. Once it has told of
    /// every process of one End, those it signalled are waited on with that End's own processes,
    /// so the End offers one End Now if they outlive the wait; one whose prompt was dismissed or
    /// that it could not end is let go without a word.
    fn take_signalled(&mut self) {
        let told: Vec<elevated::Signalled> = self.signalled.1.try_iter().collect();
        for (call, key, signalled) in told {
            let Some(end) = self.ending_elevated.iter_mut().find(|e| e.call == call) else {
                continue;
            };
            if let Some((_, s)) =
                (end.others.iter_mut()).find(|(h, s)| s.is_none() && (h.pid, h.start) == key)
            {
                *s = Some(signalled);
            }
        }
        let (done, left) = std::mem::take(&mut self.ending_elevated)
            .into_iter()
            .partition(|e| e.others.iter().all(|(_, s)| s.is_some()));
        self.ending_elevated = left;
        for end in done {
            self.wait_elevated(end);
        }
    }

    /// Waits on what `end` signalled: in its own processes' wait while that has offered nothing
    /// yet, its time starting over, else in a wait of their own.
    fn wait_elevated(&mut self, end: EndingElevated) {
        let hit: Vec<Held> = (end.others.into_iter())
            .filter(|(_, s)| *s == Some(true))
            .map(|(h, _)| h)
            .collect();
        if hit.is_empty() {
            return;
        }
        let own = (!end.own.is_empty()).then_some(Target::Processes(end.own));
        let waiting =
            own.and_then(|own| (self.ending.iter_mut()).find(|e| !e.asked && e.target == own));
        match waiting {
            Some(e) => {
                if let Target::Processes(procs) = &mut e.target {
                    procs.extend(hit);
                }
                e.since = Instant::now();
            }
            None => self.wait_for(Target::Processes(hit), end.name),
        }
    }

    /// Whether `e` refused a signal to another user's process, which an administrator sends
    /// through the helper instead.
    fn denied(&self, e: &std::io::Error) -> bool {
        self.admin && e.raw_os_error() == Some(libc::EPERM)
    }

    fn ask_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        let theme = self.forms.clone().unwrap_or_else(|| ctx.forms());
        match self.asks.event(win, &ev, &ctx.text, &theme) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(ask, button) => {
                self.answered(ask, button, ctx);
                Reply::redraw_all()
            }
        }
    }

    fn sort_by(&mut self, col: usize) {
        let Some(&c) = self.columns.get(col) else {
            return;
        };
        let ascending = match self.sort {
            (old, asc) if old == c => !asc,
            _ => columns::spec(c).ascending,
        };
        self.sort = (c, ascending);
        let was = self.procs.view.sort.map(|(i, _)| i);
        // A column's floor is its sorted title's width while it has the arrow.
        self.refit |= was != Some(col);
        self.procs.view.sort = Some((col, ascending));
        self.refresh_procs();
        self.persist();
    }

    fn form_event(&mut self, ev: form::Event, ctx: &mut Ctx) -> Reply {
        match ev {
            form::Event::Pressed(pages::END_TASK) => self.end_task(),
            form::Event::Pressed(pages::SWITCH_TO) => self.switch_to(),
            form::Event::Pressed(pages::NEW_TASK) => self.act(Act::NewTask),
            form::Event::Pressed(pages::END_PROCESS) => self.ask_end_process(ctx),
            form::Event::Changed(pages::ALL_USERS) => {
                self.all_users = self.form.checked(pages::ALL_USERS).unwrap_or(false);
                self.refresh_procs();
                Reply::redraw()
            }
            form::Event::Pressed(pages::START) => self.service_verb(Verb::Start, ctx),
            form::Event::Pressed(pages::STOP) => self.service_verb(Verb::Stop, ctx),
            form::Event::Pressed(pages::RESTART) => self.service_verb(Verb::Restart, ctx),
            form::Event::Changed(pages::FILTER | pages::FAILED) => {
                let text = self.form.edit_text(pages::FILTER).to_string();
                let failed = self.form.checked(pages::FAILED).unwrap_or(false);
                self.filter_services(&text, failed);
                Reply::redraw()
            }
            form::Event::Pressed(pages::LOG_OFF) => self.session_verb(users::Verb::LogOff, ctx),
            form::Event::Pressed(pages::DISCONNECT) => {
                self.session_verb(users::Verb::Disconnect, ctx)
            }
            form::Event::Changed(pages::HIDE_LISTENING | pages::HIDE_LOOPBACK | pages::GROUP) => {
                let on = |id| self.form.checked(id).unwrap_or(false);
                self.set_net_options(netpage::Options {
                    hide_listening: on(pages::HIDE_LISTENING),
                    hide_loopback: on(pages::HIDE_LOOPBACK),
                    group: on(pages::GROUP),
                });
                Reply::redraw()
            }
            form::Event::Changed(pages::SYSTEM) => {
                let on = self.form.checked(pages::SYSTEM).unwrap_or(false);
                self.set_system_services(on);
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn press(&mut self, at: Click, button: u32, shift: bool, ctx: &mut Ctx) -> Reply {
        let (x, y) = (at.x, at.y);
        self.alt_arm.interrupt();
        self.tip = None;
        let lay = pages::layout(self, ctx);
        let px = ctx.theme.fonts.size_px;
        if button == BTN_LEFT {
            match self.bar.press(x, y, &lay.bar, &ctx.text, &ctx.theme, px) {
                Action::Chosen { title, path, .. } => {
                    return match self.menu_act(title, &path) {
                        Some(a) => self.act(a),
                        None => Reply::redraw(),
                    };
                }
                Action::Redraw => return Reply::redraw(),
                Action::Passed => {
                    return Reply {
                        redraw: true,
                        ..self.press(at, button, shift, ctx)
                    };
                }
                Action::Ignored => {}
            }
            if let Some(i) = reprisekit::controls::tabstrip::hit(&lay.tabs, x, y) {
                self.tabs.open = i;
                self.page_shown();
                return Reply::redraw();
            }
        }
        if let Some(pl) = &lay.perf
            && let Some(r) = self.perf_press(at, button, pl, ctx)
        {
            return r;
        }
        if let Some(r) = lay.list
            && r.contains(x, y)
        {
            let page = self.page();
            self.focus(focus::Stop::List);
            if page == Page::Applications && button == BTN_LEFT {
                let l = self.apps.layout(r, ctx);
                if let Some(row) = self.apps.view.expander_at(&l, x, y) {
                    self.apps.select(Some(row), r, ctx);
                    self.toggle(row, ctx);
                    return Reply::redraw();
                }
            }
            if button == BTN_RIGHT
                && let Some(reply) = self.open_header_menu(x, y, r, ctx)
            {
                return reply;
            }
            let press = on_list!(self, |l| l.press(at, button, r, ctx)).unwrap_or(Press::None);
            return match press {
                Press::Activate(i) if page == Page::Applications => self.activate(i, ctx),
                Press::Row(_) if page == Page::Applications && button == BTN_RIGHT => {
                    self.open_app_menu(x, y, ctx, false)
                }
                Press::Row(_) if page == Page::Processes && button == BTN_RIGHT => {
                    self.open_proc_menu(x, y, ctx, false)
                }
                Press::Row(_) if page == Page::Services && button == BTN_RIGHT => {
                    self.open_service_menu(x, y, ctx, false)
                }
                Press::Row(_) if page == Page::Networking && button == BTN_RIGHT => {
                    self.open_net_menu(x, y, ctx, false)
                }
                Press::Activate(_) if page == Page::Services => self.open_log(ctx),
                Press::None => Reply::none(),
                _ => Reply::redraw(),
            };
        }
        if button == BTN_LEFT {
            let hit = self.form.hit(x, y, &ctx.text, px);
            let ev = self.form.press(hit, at, shift);
            self.form_took_focus();
            return self.form_event(ev, ctx);
        }
        if button == BTN_MIDDLE && self.form.middle_press(self.form.hit(x, y, &ctx.text, px)) {
            self.form_took_focus();
            repriseapp::keys::note_paste_primary();
            return Reply::redraw();
        }
        Reply::none()
    }

    fn motion(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
        let lay = pages::layout(self, ctx);
        let px = ctx.theme.fonts.size_px;
        if self.bar.open.is_some() {
            self.bar.motion(x, y, &lay.bar, &ctx.text, &ctx.theme, px);
            return Reply::redraw();
        }
        let title = self.bar.hover(x, y, &lay.bar) && ctx.styled();
        let hot = reprisekit::controls::tabstrip::hit(&lay.tabs, x, y);
        let tab = self.tabs.hover(hot) && ctx.styled();
        let mut tick = false;
        let list = lay
            .list
            .is_some_and(|r| on_list!(self, |l| l.motion(x, y, r, ctx)) == Some(true));
        let perf = match &lay.perf {
            Some(pl) => self.perf_motion(x, y, pl, ctx),
            None => false,
        };
        let tip_was = self.tip.as_ref().is_some_and(|t| t.shown);
        if let (Some(r), Page::Processes) = (lay.list, self.page()) {
            let l = self.procs.layout(r, ctx);
            let over = match self.procs.view.hit(&l, x, y) {
                listview::Hit::Row(i) => self.proc_rows.get(i).map(|p| p.pid),
                _ => None,
            };
            let rest = self.tip.as_ref().map(|t| t.rest);
            let rest = Rest::moved(rest, over, (x, y), tip_was, Instant::now());
            self.tip = rest.map(|rest| Tip {
                rest,
                shown: tip_was && self.tip.as_ref().is_some_and(|t| t.rest == rest),
                pointer: (x, y),
            });
            tick = self.tip.as_ref().is_some_and(|t| !t.shown);
        } else {
            self.tip = None;
        }
        let hit = self.form.hit(x, y, &ctx.text, px);
        let form = !matches!(self.form.motion(x, y, hit), form::Event::None);
        let redraw = title || tab || list || form || tip_was || perf;
        Reply {
            redraw,
            tick,
            ..Reply::none()
        }
    }

    fn key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Reply {
        if k.sym == keysym::ESCAPE
            && (self.procs.view.cancel_move()
                | self.apps.view.cancel_move()
                | self.svc.list.view.cancel_move()
                | self.procs.cancel_resize()
                | self.apps.cancel_resize()
                | self.svc.list.cancel_resize()
                | self.users.list.cancel_resize()
                | self.perf.sensors.cancel_resize())
        {
            return Reply::redraw();
        }
        if k.sym == keysym::ALT_L || k.sym == keysym::ALT_R {
            self.alt_arm.press_alt(k.mods);
            return Reply::none();
        }
        self.alt_arm.interrupt();
        self.tip = None;
        if k.mods.alt
            && matches!(k.sym, keysym::RETURN | keysym::KP_ENTER)
            && matches!(self.page(), Page::Applications | Page::Processes)
        {
            return self.open_details();
        }
        let bar_key = Key::from_input(k.sym, k.utf8.as_deref(), k.mods.shift, k.mods.alt);
        if let Some(bk) = bar_key {
            let lay = pages::layout(self, ctx);
            let px = ctx.theme.fonts.size_px;
            match self.bar.key(bk, &lay.bar, &ctx.text, &ctx.theme, px) {
                Action::Chosen { title, path, .. } => {
                    return match self.menu_act(title, &path) {
                        Some(a) => self.act(a),
                        None => Reply::redraw(),
                    };
                }
                Action::Redraw => return Reply::redraw(),
                Action::Ignored | Action::Passed => {}
            }
        }
        if k.mods.ctrl && matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB) {
            let n = Page::ALL.len();
            let back = k.mods.shift || k.sym == keysym::ISO_LEFT_TAB;
            self.tabs.open = (self.tabs.open + if back { n - 1 } else { 1 }) % n;
            self.page_shown();
            return Reply::redraw();
        }
        if k.mods.alt
            && let Some(key) = repriseapp::keys::dialog_key(k)
        {
            let ev = self.form.key(key);
            self.form_took_focus();
            return self.form_event(ev, ctx);
        }
        if !k.mods.ctrl && matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB) {
            return self.tab(k.mods.shift || k.sym == keysym::ISO_LEFT_TAB, ctx);
        }
        if self.page() == Page::Services
            && FIND_KEYS.iter().any(|a| a.matches(k.mods.into(), k.sym))
        {
            pages::follow_form(self, ctx);
            if self.form.focus_id_by_key(pages::FILTER) {
                self.focus(focus::Stop::Form);
            }
            return Reply::redraw();
        }
        if self.filter_focused() {
            return self.filter_key(k, ctx);
        }
        let lay = pages::layout(self, ctx);
        let holder = self.holder(&lay);
        if holder == focus::Stop::Strip
            && let Some(r) = self.strip_key(k)
        {
            return r;
        }
        if holder == focus::Stop::Form
            && let Some(ev) =
                repriseapp::keys::form_input(&mut self.form, &Event::Key(k.clone()), ctx)
            && !matches!(ev, form::Event::None | form::Event::Cancel)
        {
            return self.form_event(ev, ctx);
        }
        if let Some(pl) = &lay.perf
            && let Some(r) = self.perf_key(k, pl, holder, ctx)
        {
            return r;
        }
        if holder != focus::Stop::List {
            return match k.sym {
                keysym::F5 => self.act(Act::Refresh),
                keysym::ESCAPE => self.esc_free(k),
                _ => Reply::none(),
            };
        }
        if let Some(r) = lay.list
            && self.page() == Page::Applications
            && matches!(
                k.sym,
                keysym::LEFT | keysym::KP_LEFT | keysym::RIGHT | keysym::KP_RIGHT
            )
        {
            return self.tree_key(matches!(k.sym, keysym::RIGHT | keysym::KP_RIGHT), r, ctx);
        }
        if let Some(r) = lay.list
            && let Some(Some(moved)) = on_list!(self, |l| l.key(k, r, ctx))
        {
            return redraw(moved);
        }
        let menu_key = k.sym == keysym::MENU || (k.sym == keysym::F10 && k.mods.shift);
        if menu_key && self.page() != Page::Performance {
            let Some(r) = lay.list else {
                return Reply::none();
            };
            let Some((x, y)) = on_list!(self, |l| l.menu_anchor(&l.layout(r, ctx))) else {
                return Reply::none();
            };
            return match self.page() {
                Page::Applications => self.open_app_menu(x, y, ctx, true),
                Page::Services => self.open_service_menu(x, y, ctx, true),
                Page::Users => Reply::none(),
                Page::Networking => self.open_net_menu(x, y, ctx, true),
                _ => self.open_proc_menu(x, y, ctx, true),
            };
        }
        self.page_key(k, ctx)
    }

    /// A key no part of the page took: F5, Esc ([`Self::esc_free`]), and Delete and Enter on the
    /// selected row.
    fn page_key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Reply {
        match (k.sym, self.page()) {
            (keysym::F5, _) => self.act(Act::Refresh),
            (keysym::ESCAPE, _) => self.esc_free(k),
            (_, Page::Applications) if k.is_delete() => match self.selected_app() {
                Some(_) => self.end_task(),
                None => self.ask_end_process(ctx),
            },
            (_, Page::Processes) if k.is_delete() => self.ask_end_process(ctx),
            (keysym::RETURN | keysym::KP_ENTER, Page::Applications) => match self.apps.selected() {
                Some(i) => self.activate(i, ctx),
                None => Reply::none(),
            },
            (keysym::RETURN | keysym::KP_ENTER, Page::Services) => self.open_log(ctx),
            _ => Reply::none(),
        }
    }

    /// Whether the Services page's filter field holds the keyboard; the page's list does
    /// otherwise.
    pub(crate) fn filter_focused(&self) -> bool {
        self.page() == Page::Services
            && self.form.focus().is_some()
            && self.form.focus() == self.form.index_of(pages::FILTER)
    }

    /// A key in the filter field: Down, Enter and Esc go back to the list, Down onto a picked row.
    fn filter_key(&mut self, k: &KeyInput, ctx: &mut Ctx) -> Reply {
        if matches!(
            k.sym,
            keysym::DOWN | keysym::RETURN | keysym::KP_ENTER | keysym::ESCAPE
        ) {
            self.focus(focus::Stop::List);
            if k.sym == keysym::DOWN
                && let Some(r) = pages::layout(self, ctx).list
            {
                let l = &mut self.svc.list;
                l.hold_keys(true);
                if l.selected().is_none() {
                    l.select(l.view.selection.focus, r, ctx);
                }
            }
            return Reply::redraw();
        }
        match repriseapp::keys::form_input(&mut self.form, &Event::Key(k.clone()), ctx) {
            Some(ev) => self.form_event(ev, ctx),
            None => Reply::none(),
        }
    }

    /// An Esc nothing took: a plain one with no pointer button down closes the window on its
    /// release, so a held Esc whose press closed a menu, or one pressed in a box that then
    /// closed, never does.
    fn esc_free(&mut self, k: &KeyInput) -> Reply {
        let plain = !(k.mods.ctrl || k.mods.shift || k.mods.alt);
        if plain && !self.pressed && self.esc_first {
            self.esc_down = Some(true);
        }
        Reply::none()
    }

    fn key_up(&mut self, k: &KeyInput, ctx: &Ctx) -> Reply {
        if k.sym == keysym::ESCAPE && self.esc_down.take() == Some(true) {
            return quit();
        }
        if keysym::is_shift(k.sym) {
            repriseapp::keys::note_pick(self.form.settle_pick());
        }
        if k.sym != keysym::ALT_L && k.sym != keysym::ALT_R {
            self.alt_arm.interrupt();
            return Reply::none();
        }
        if !self.alt_arm.release_alt() {
            return Reply::none();
        }
        let lay = pages::layout(self, ctx);
        let px = ctx.theme.fonts.size_px;
        self.bar
            .key(Key::Activate, &lay.bar, &ctx.text, &ctx.theme, px);
        Reply::redraw()
    }

    fn tick(&mut self) -> Reply {
        let Some(t) = &mut self.tip else {
            return Reply::none();
        };
        if t.shown {
            return Reply::none();
        }
        if t.rest.due(Instant::now(), TIP_DELAY) {
            t.shown = true;
            return Reply::redraw();
        }
        Reply {
            tick: true,
            ..Reply::none()
        }
    }

    fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        pages::follow_form(self, ctx);
        match &ev {
            // A held Esc repeats: only its first press may close the window.
            Event::Key(k) if k.sym == keysym::ESCAPE => {
                self.esc_first = self.esc_down.is_none();
                self.esc_down.get_or_insert(false);
            }
            Event::Focus(_) => self.esc_down = None,
            Event::Pointer(PointerInput::Press { .. }) => self.pressed = true,
            Event::Pointer(PointerInput::Release { .. }) => self.pressed = false,
            _ => {}
        }
        if let Some(r) = self.popup_event(&ev, ctx) {
            return r;
        }
        match ev {
            Event::Wake => {
                let started: Vec<Started> = self.started.1.try_iter().collect();
                for s in started {
                    self.details_started(s, ctx);
                }
                self.take_signalled();
                let got: Vec<Snapshot> = match &self.worker {
                    Some(w) => w.rx.try_iter().collect(),
                    None => Vec::new(),
                };
                let sampled = !got.is_empty();
                for s in got {
                    self.take(s, ctx);
                }
                self.service_msgs(ctx);
                self.user_msgs(ctx);
                self.host_msgs();
                if sampled && self.page() == Page::Services {
                    self.read_services(false);
                }
                let hung = self.hung_rx.as_ref().and_then(|rx| rx.try_iter().last());
                if let Some(h) = hung {
                    self.set_hung(h, ctx);
                }
                pages::follow_form(self, ctx);
                Reply {
                    activate: self.raise_asked(),
                    ..Reply::redraw_all()
                }
            }
            Event::Suspended(on) => {
                self.suspended = on;
                self.follow_visibility();
                Reply::none()
            }
            Event::CloseRequest => quit(),
            Event::Resized => {
                self.fit_lists(ctx);
                let inner = pages::layout(self, ctx).inner;
                let none = perf::Content::none(ctx);
                let lay = perf::layout(inner, perf::Pane::Sensors, &none, 0, ctx.theme.text);
                if let Some(r) = lay.sensors {
                    self.perf.sensors.fit_last(r, ctx);
                }
                Reply::redraw()
            }
            Event::OnTop(on) => self.act(Act::OnTop(on)),
            Event::Tick => self.tick(),
            Event::Blink if self.filter_focused() => {
                self.form.blink(ctx.caret_on);
                Reply::redraw()
            }
            Event::Blink if self.form.tip_tick() => Reply::redraw(),
            ev @ (Event::Pasted(_) | Event::PastedPrimary(_)) if self.filter_focused() => {
                match repriseapp::keys::form_input(&mut self.form, &ev, ctx) {
                    Some(ev) => self.form_event(ev, ctx),
                    None => Reply::none(),
                }
            }
            Event::Key(k) => self.key(&k, ctx),
            Event::KeyUp(k) => self.key_up(&k, ctx),
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button,
                time,
                mods,
            }) => {
                let at = ctx.theme.metrics.click(x, y, time);
                self.press(at, button, mods.shift, ctx)
            }
            Event::Pointer(PointerInput::Motion { x, y }) => self.motion(x, y, ctx),
            Event::Pointer(PointerInput::Release { .. }) => {
                let apps = self.apps.release(ctx);
                let held = [
                    self.procs.release(ctx),
                    self.perf.sensors.release(ctx),
                    self.svc.list.release(ctx),
                    self.users.list.release(ctx),
                    self.net.list.release(ctx),
                ];
                if let Some(c) = apps.column {
                    self.sort_apps(c, ctx);
                }
                if let Some(c) = held[0].column {
                    self.sort_by(c);
                }
                let moved = [
                    (Page::Applications, apps.moved),
                    (Page::Processes, held[0].moved),
                    (Page::Services, held[2].moved),
                    (Page::Networking, held[4].moved),
                ];
                for (page, (from, to)) in moved.into_iter().filter_map(|(p, m)| Some((p, m?))) {
                    self.move_list_column(page, from, to, ctx);
                }
                if let Some(c) = held[2].column {
                    self.sort_services(c);
                }
                if let Some(c) = held[3].column {
                    self.sort_users(c);
                }
                if let Some(c) = held[4].column {
                    self.sort_net(c);
                }
                let list = self.let_go_lists(ctx.styled())
                    | apps.redraw
                    | held.iter().any(|h| h.redraw)
                    | self.perf.figs.release();
                let ev = self.form.release();
                repriseapp::keys::note_pick(self.form.settle_pick());
                let r = self.form_event(ev, ctx);
                Reply {
                    redraw: r.redraw || list,
                    ..r
                }
            }
            Event::Pointer(PointerInput::Leave) => {
                let tip = self.tip.take().is_some_and(|t| t.shown);
                let list = on_list!(self, |l| l.leave(ctx)) == Some(true);
                let list = list | self.perf_leave(ctx);
                let title = self.bar.leave() && ctx.styled();
                let tab = self.tabs.hover(None) && ctx.styled();
                let form = !matches!(self.form.leave(), form::Event::None);
                redraw(list || title || tab || form || tip)
            }
            Event::Pointer(PointerInput::Scroll { rows, x, y }) => {
                let lay = pages::layout(self, ctx);
                if let Some(pl) = &lay.perf {
                    return redraw(self.perf_wheel(rows, x, y, pl, ctx));
                }
                match lay.list {
                    Some(r) if r.contains(x, y) => {
                        redraw(on_list!(self, |l| l.wheel(rows, r, ctx)) == Some(true))
                    }
                    _ => Reply::none(),
                }
            }
            Event::Pointer(PointerInput::ScrollAcross { x, y, cols }) => {
                let lay = pages::layout(self, ctx);
                match lay.list {
                    Some(r) if r.contains(x, y) => {
                        redraw(on_list!(self, |l| l.wheel_across(cols, r, ctx)) == Some(true))
                    }
                    _ => Reply::none(),
                }
            }
            Event::Focus(false) => {
                let lit = self.bar.is_active();
                self.bar.close();
                redraw(lit)
            }
            _ => Reply::none(),
        }
    }
}

/// Whether a window of scope `sc`'s program is among `windows` ([`is_program_window`]).
pub fn has_window(
    sc: &scopes::Scope,
    scopes: &[scopes::Scope],
    entries: &[AppEntry],
    windows: &[AppWindow],
    sandboxed: &HashSet<u32>,
) -> bool {
    (windows.iter()).any(|w| is_program_window(sc, scopes, entries, w, sandboxed))
}

/// Whether window `w` is scope `sc`'s program's ([`is_client_of`]).
pub fn is_program_window(
    sc: &scopes::Scope,
    scopes: &[scopes::Scope],
    entries: &[AppEntry],
    w: &AppWindow,
    sandboxed: &HashSet<u32>,
) -> bool {
    is_client_of(sc, scopes, entries, &w.app_id, w.pid, sandboxed)
}

/// Whether a window with `app_id` from client `pid` is scope `sc`'s program's: its client runs in
/// the scope, or in no scope and sandboxed (no pid, or in `sandboxed`; a sandbox leaves its scope)
/// under the program's app id.
pub fn is_client_of(
    sc: &scopes::Scope,
    scopes: &[scopes::Scope],
    entries: &[AppEntry],
    app_id: &str,
    pid: u32,
    sandboxed: &HashSet<u32>,
) -> bool {
    let p = i32::try_from(pid).unwrap_or(0);
    sc.pids.contains(&p)
        || ((p == 0 || sandboxed.contains(&pid))
            && !scopes.iter().any(|s| s.pids.contains(&p))
            && window_of(&sc.app, entries, app_id))
}

/// Whether a window reporting app id `window` belongs to the program started as `app`: the same
/// id, or a window whose own entry is `app`'s.
pub fn window_of(app: &AppId, entries: &[AppEntry], window: &str) -> bool {
    app.is_like(window)
        || AppId::new(window)
            .and_then(|w| reprisefs::apps::entry_for_app_id(entries, &w, |_| true))
            .is_some_and(|e| e.id.matches_app_id(app))
}

/// A size in KiB as a task manager writes it: "12,345 K".
pub fn kb_text(kb: u64) -> String {
    tr!("size-kb", kb = kb)
}

/// A count, its digits grouped: "1,204".
pub fn count_text(n: u64) -> String {
    tr!("count", n = n)
}

/// End Process's question, `text` naming what it ends.
fn end_process_box(text: String, ctx: &mut Ctx) -> MsgBox {
    MsgBox::new(
        tr!("warning-title"),
        Fields {
            text,
            icon: Some(ctx.box_icon(repriseapp::WARNING_ICON)),
            buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
            default: 1,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        },
    )
    .sounding(repriseapp::sound::Event::Warning)
}

/// The Applications column `c`'s width at 100%; Name takes what the others leave
/// ([`TaskMgr::fit_lists`]).
/// The widest PID: systemd sets the kernel's `pid_max` to 4194304.
const PID_MAX: &str = "4194304";

/// The 100% width a PID column takes to show any PID whole.
fn pid_width(ctx: &Ctx) -> i32 {
    let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
    listview::cell_width(PID_MAX, &ctx.text, px, u)
}

fn tree_width(c: TreeCol) -> i32 {
    match c {
        TreeCol::Name => NAME_MIN,
        TreeCol::Pid => 48,
        TreeCol::Cpu | TreeCol::Gpu => 44,
        TreeCol::Memory | TreeCol::GpuMemory => 72,
        TreeCol::Connections | TreeCol::TcpIn | TreeCol::TcpOut => 72,
        TreeCol::Swap => 56,
        TreeCol::Disk => 60,
        TreeCol::CommandLine => 200,
    }
}

/// The narrowest the Applications Name column fits into, at 100%.
const NAME_MIN: i32 = 120;

fn tree_title(c: TreeCol) -> String {
    match c {
        TreeCol::Name => tr!("col-program-name"),
        TreeCol::Pid => tr!("col-pid"),
        TreeCol::Cpu => tr!("col-cpu"),
        TreeCol::Memory => tr!("col-program-memory"),
        TreeCol::Swap => tr!("col-swap"),
        TreeCol::Disk => tr!("col-disk"),
        TreeCol::Gpu => tr!("col-gpu"),
        TreeCol::GpuMemory => tr!("col-gpu-memory"),
        TreeCol::Connections => tr!("col-connections"),
        TreeCol::TcpIn => tr!("col-tcp-in"),
        TreeCol::TcpOut => tr!("col-tcp-out"),
        TreeCol::CommandLine => tr!("col-cmdline"),
    }
}

/// End Now for `name`, which `asked` to end first, or found not responding.
fn end_now_box(name: &str, asked: bool, icon: Option<Canvas>) -> MsgBox {
    let text = if asked {
        tr!("end-now-asked", name = name)
    } else {
        tr!("end-now-hung", name = name)
    };
    MsgBox::new(
        tr!("end-now-title", name = name),
        Fields {
            text,
            icon,
            buttons: vec![tr!("end-now"), reprisekit::kit_tr!("cancel")],
            default: 1,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        },
    )
}

/// The logind session the compositor runs in, by its cgroup, else this process's
/// `XDG_SESSION_ID`. Task Manager itself runs in an app scope, outside any session.
pub(crate) fn own_session() -> Option<String> {
    let s = reprisebus::netagent::session(repriseapp::compositor_pid().ok());
    (!s.is_empty()).then_some(s)
}

fn quit() -> Reply {
    Reply {
        quit: true,
        ..Reply::none()
    }
}

fn redraw(changed: bool) -> Reply {
    if changed {
        Reply::redraw()
    } else {
        Reply::none()
    }
}

impl App for TaskMgr {
    fn title(&self) -> String {
        tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.taskmgr".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        repriseapp::start_forms().text.size(pages::CLIENT)
    }

    fn children(&self) -> Vec<Child> {
        let mut kids = Vec::new();
        if let Some(pick) = &self.pick {
            kids.push(Child {
                id: PICK,
                title: selectcols::title(self.pick_for),
                size: (self.forms.as_ref()).map_or(pick.size(), |t| t.text.size(pick.size())),
                fixed: true,
                modal: true,
            });
        }
        if let (Some(theme), Some(text)) = (&self.forms, &self.text) {
            if let Some(l) = &self.svc.log {
                kids.push(Child {
                    id: LOG,
                    title: l.title(),
                    size: theme.text.size(servicelog::CLIENT),
                    fixed: true,
                    modal: false,
                });
            }
            kids.extend(self.details_children(theme));
            kids.extend(self.asks.child(text, theme));
            kids.extend(self.errors.child(text, theme));
            kids.extend(self.about.child(theme));
        }
        kids
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.waker = waker.clone();
        if let Some(r) = &self.requests {
            let w = waker.clone();
            r.wake_with(move || w.wake());
            waker.wake();
        }
        let post = services::Post {
            tx: self.svc.tx.clone(),
            wake: waker.clone(),
        };
        self.svc.reader = Some(services::spawn(post.clone()));
        self.svc.post = Some(post);
        let post = users::Post {
            tx: self.users.tx.clone(),
            wake: waker.clone(),
        };
        self.users.own = own_session();
        self.users.reader = Some(users::spawn(post.clone(), self.users.own.clone()));
        self.users.post = Some(post);
        self.services_shown();
        self.users_shown();
        self.net.hosts.wake = Some(waker.clone());
        if let Some(mut s) = self.sampler.take() {
            let apps = self.page() == Page::Applications;
            s.disk = apps || self.columns.iter().any(|c| c.reads_disk());
            s.programs = apps;
            s.net = self.wants_net();
            if let Some(d) = s.devices.as_mut() {
                d.proc_gpu = apps || self.columns.iter().any(|c| c.reads_drm());
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = waker.clone();
            reprisebus::tray::watch_responding(move |h| {
                if tx.send(h).is_ok() {
                    wake.wake();
                }
            });
            self.hung_rx = Some(rx);
            self.worker = Some(worker::spawn(s, move || waker.wake()));
            self.follow_visibility();
        }
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.forms = Some(ctx.forms());
        self.text = Some(ctx.text.clone());
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.app_icon = ctx.icons.get("utilities-system-monitor", 32);
            self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
        }
        match win {
            w if self.asks.owns(w) => self.ask_event(w, ev, ctx),
            w if self.errors.owns(w) => {
                let theme = self.forms.clone().unwrap_or_else(|| ctx.forms());
                self.errors.event(w, &ev, &ctx.text, &theme)
            }
            w if self.about.owns(w) => self.about.event(&ev, &ctx.text, &ctx.forms()),
            PICK => self.pick_event(ev, ctx),
            LOG => self.log_event(ev, ctx),
            w if self.owns_details(w) => self.details_event(w, ev, ctx),
            _ => {
                let mut reply = self.main_event(ev, ctx);
                reply.redraw |= self.land_list_keys();
                repriseapp::keys::note_tip(self.form.tip_waiting());
                reply
            }
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if self.asks.owns(win) {
            self.asks.draw(c, &ctx.forms(), &ctx.text);
            return;
        }
        if self.errors.owns(win) {
            self.errors.draw(c, &ctx.forms(), &ctx.text);
            return;
        }
        if self.about.owns(win) {
            self.about.draw(c, &ctx.forms(), &ctx.text);
            return;
        }
        if self.draw_details(win, c, ctx) {
            return;
        }
        if win == LOG {
            let forms = ctx.forms();
            c.fill_rect(c.bounds(), forms.colors.button_face);
            if let Some(l) = &self.svc.log {
                let p = reprisekit::look::Paint {
                    s: 1,
                    ..forms.paint()
                };
                form::draw(c, &ctx.text, &p, &l.form, true, forms.fonts.size_px);
            }
            return;
        }
        if win == PICK {
            if let Some(pick) = &self.pick {
                c.fill_rect(c.bounds(), ctx.theme.colors.button_face);
                let p = reprisekit::look::Paint {
                    s: 1,
                    ..ctx.theme.paint()
                };
                form::draw(c, &ctx.text, &p, &pick.form, true, ctx.theme.fonts.size_px);
            }
            return;
        }
        pages::draw(self, c, ctx);
    }
}

impl repriseapp::Extended for TaskMgr {
    fn min_size(&self, _win: WinId) -> Option<(i32, i32)> {
        Some(
            self.forms
                .as_ref()
                .map_or(pages::MIN, |t| t.text.size(pages::MIN)),
        )
    }

    fn on_top(&self) -> Option<bool> {
        Some(self.on_top)
    }

    fn cancel_pointer(&mut self, win: WinId) {
        if win == repriseapp::MAIN {
            self.let_go_lists(false);
            self.form.cancel_pointer();
            // A box opened on a press keeps the release, and may keep Esc's.
            self.pressed = false;
            self.esc_down = None;
        }
    }

    fn popup(&mut self, win: WinId, _ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != repriseapp::MAIN {
            return None;
        }
        if self.popup.is_some() {
            return Some(Box::new(&mut self.popup));
        }
        (self.bar.open.is_some()).then(|| Box::new(&mut self.bar) as Box<dyn Hosted>)
    }

    fn follow_scale(&mut self, _win: WinId, scale: i32, ctx: &mut Ctx) {
        if self.icons.values().flatten().any(|c| c.scale() != scale) {
            self.icons.clear();
            self.refresh_apps(ctx);
        }
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if self.asks.owns(win) {
            self.asks.access(tree, &ctx.text, &ctx.forms());
            return;
        }
        if self.errors.owns(win) {
            self.errors.access(tree, &ctx.text, &ctx.forms());
            return;
        }
        if self.about.owns(win) {
            self.about.access(tree, &ctx.text, &ctx.forms());
            return;
        }
        if self.access_details(win, tree, ctx) {
            return;
        }
        if win == LOG {
            if let Some(l) = &self.svc.log {
                let px = ctx.forms().fonts.size_px;
                oneshot::access_form(&l.form, tree, &ctx.text, px);
            }
            return;
        }
        if win == PICK {
            if let Some(p) = &self.pick {
                oneshot::access_form(&p.form, tree, &ctx.text, ctx.theme.fonts.size_px);
                p.access(tree);
            }
            return;
        }
        pages::access(self, tree, ctx);
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(_args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let requests = match instance::claim_live(BUS_NAME, None, HANDOFF_WAIT) {
        Claim::First(r) => Some(r),
        Claim::Handed => return,
        Claim::Alone => None,
    };
    let entries = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
    // SAFETY: getuid has no failure case and touches no memory.
    let uid = unsafe { libc::getuid() };
    let mut app = TaskMgr::new(Some(sample::Sampler::system()), entries, uid);
    app.admin = reprisebus::polkit::is_admin();
    app.set_menus();
    app.restore(repriseconf::statefile::path("taskmgr"));
    app.requests = requests;
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
