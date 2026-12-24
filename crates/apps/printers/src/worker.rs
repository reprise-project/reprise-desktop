//! The thread that owns the conversation with cupsd: it reads printers and jobs (`schedule`
//! says when), runs what the windows ask one request at a time, and reads again after.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use repriseapp::print::cups as print;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;

use crate::avahi;
use crate::cups::{self, Change, Client, Device, Job, JobOp, NewPrinter, Options, Ppd, Snapshot};
use crate::http::Server;
use crate::lpwatch;
use crate::notifier::{self, Lease};
use crate::pdfout;

/// While a window is up or a job can move with no notifier, or with another program's heard.
const FAST: Duration = Duration::from_secs(2);
/// As [`FAST`] with the notifier, for events it dropped while another one held cupsd's lock unseen
/// (see `notifier`). Longer than cupsd's 60 s idle exit, so an open window lets it exit.
const SAFETY: Duration = Duration::from_secs(5 * 60);
/// Idle with no notifier: enough for the tray icon to come up for a job a program sent.
const SLOW: Duration = Duration::from_secs(20);
/// Idle with another program's notifier heard. Longer than cupsd's 60 s idle exit, so it exits
/// and the next start forks this program's notifier to contest the lock again.
const CONTEST: Duration = Duration::from_secs(2 * 60);
/// cupsd starts lost in a row after which the idle worker stops starting cupsd to contest the
/// lock. The other notifier's signals still wake it, and a start another program causes still
/// forks this program's notifier.
const CONTESTS: u32 = 3;
/// Idle with the notifier: how often the lease is looked at; cupsd is asked only when it is due.
const LEASE_CHECK: Duration = Duration::from_secs(10 * 60);
/// How long after CUPS-Get-Devices gave no answer a read may ask it again: each try holds the
/// worker up to [`print::LIST_TIMEOUT`].
const ASK_AGAIN: Duration = Duration::from_secs(60);
/// A burst of events reads once.
const SETTLE: Duration = Duration::from_millis(200);
/// How long a drop waits for the one before it on the printer, whose files may sit on a mount that
/// stopped answering.
const DROP_WAIT: Duration = Duration::from_secs(60);
/// How long the backends get to find devices.
const DISCOVERY_SECS: i32 = 6;

#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    /// An lpoptions file changed.
    Changed,
    /// cupsd's socket was made or removed.
    Socket,
    /// cupsd raised an event.
    Signal(notifier::Signal),
    /// The services the system bus can start changed: cups-pk-helper may have come or gone.
    Services,
    /// Whether a window is up, so the queue moves while it is watched.
    Watching(bool),
    Pause(String),
    Resume(String),
    CancelAll(String),
    SetDefault(String),
    /// Check the account may change printers before Delete asks Are you sure.
    AskDelete(String),
    Delete(String),
    Rename {
        old: String,
        new: String,
        device_uri: Option<cups::DeviceUri>,
    },
    Modify {
        printer: String,
        change: Change,
    },
    TestPage(String),
    /// Print the files dropped on `printer`, one job each.
    PrintFiles {
        printer: String,
        paths: Vec<PathBuf>,
    },
    Job {
        id: i32,
        op: JobOp,
    },
    Options(String),
    /// `prompt` lets a search cupsd refuses ask for an administrator's password.
    Devices {
        prompt: bool,
    },
    /// Browse avahi-daemon's network printers while the wizard is up.
    Network(bool),
    Ppds,
    Add {
        /// Comes back in [`Msg::Added`].
        wizard: u64,
        printer: NewPrinter,
        default: bool,
        test_page: bool,
    },
}

#[derive(Debug)]
pub enum Msg {
    Snapshot(Snapshot),
    /// A job left the queue: how it ended, and where a cups-pdf queue left the user's PDF.
    JobEnded(Job, Option<pdfout::Written>),
    /// A request failed: the title and body of its message box, and the printer it was about.
    Failed {
        title: String,
        body: String,
        printer: Option<String>,
    },
    /// A rename ended, posted before its failure if any: `made` when cupsd has queue `new`.
    Renamed {
        old: String,
        new: String,
        made: bool,
    },
    /// A change to `printer` ended, posted before its failure if any: `ok` when cupsd took it.
    Modified {
        printer: String,
        change: Change,
        ok: bool,
    },
    Options(String, cups::Result<Options>),
    /// The account may try deleting this printer: ask Are you sure.
    AskDelete(String),
    Devices(cups::Result<Vec<Device>>),
    /// The network printers avahi-daemon sees; `None` without avahi-daemon.
    Network(Option<Vec<Device>>),
    Ppds(cups::Result<Vec<Ppd>>),
    /// Adding queue `name` ended.
    Added {
        wizard: u64,
        name: String,
        result: cups::Result<()>,
    },
    TestPage(String),
    /// Dropped files that did not print: the title and body of the box that names them and the
    /// files that went. It covers the folder and takes the keyboard from the drag's source.
    DropRefused {
        title: String,
        body: Message,
    },
    /// Which changes ask for an administrator's password, none for an administrator
    /// ([`cups::prompts`]).
    AdminPrompts(cups::Prompts),
}

type Poster = repriseapp::Poster<Msg>;

#[derive(Clone)]
pub struct Handle(Sender<Cmd>);

impl Handle {
    pub fn send(&self, cmd: Cmd) {
        let _ = self.0.send(cmd);
    }

    /// A handle with no thread behind it, and what it is sent.
    #[cfg(test)]
    pub fn channel() -> (Handle, Receiver<Cmd>) {
        let (tx, rx) = channel();
        (Handle(tx), rx)
    }
}

pub fn start(waker: repriseapp::Waker) -> (Receiver<Msg>, Handle) {
    let (cmd_tx, cmd_rx) = channel();
    let (poster, rx) = Poster::channel(waker);
    std::thread::Builder::new()
        .name("cups".into())
        .spawn({
            let cmd_tx = cmd_tx.clone();
            move || run(cmd_rx, cmd_tx, poster)
        })
        .expect("spawn the cups thread");
    (rx, Handle(cmd_tx))
}

/// How often Cancel All ended each printer's documents. Locked while one runs, so that a drop
/// learns whether its next file still prints before it sends it.
#[derive(Clone, Default)]
struct Cancels(Arc<Mutex<HashMap<String, u32>>>);

impl Cancels {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, u32>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn of(&self, printer: &str) -> u32 {
        self.lock().get(printer).copied().unwrap_or(0)
    }
}

struct State {
    client: Client,
    /// For the threads that ask for a read once they are done.
    cmds: Sender<Cmd>,
    poster: Poster,
    last: Option<Snapshot>,
    jobs: Jobs,
    watching: bool,
    /// Whether the system bus carries cupsd's signals to this thread.
    listening: bool,
    lease: Option<Lease>,
    /// Another program's notifier holds cupsd's lock, so this one's events may be dropped:
    /// how many cupsd starts it has won since.
    drowned: Option<u32>,
    /// The system bus connection the avahi-daemon browsers live on; closing it ends them.
    network: Option<zbus::Connection>,
    pdfs: pdfout::Finder,
    /// polkit takes the account for an administrator, so nothing wears the shield.
    admin: bool,
    /// cupsd refuses the account's admin requests, by its last answer.
    refused: bool,
    /// The first read from then on asks cupsd that again; `None` once it answered.
    ask: Option<Instant>,
    /// The last posted.
    prompts: Option<cups::Prompts>,
    /// The last read found no cupsd to connect to.
    unreachable: bool,
    /// The last read got no answer to go by: `last` stays and the next tick reads again.
    missed: bool,
    /// The socket cupsd makes when it starts is watched ([`Cmd::Socket`]).
    socket_watched: bool,
    cancels: Cancels,
    /// The last drop on each printer, disconnected once it is through.
    drops: HashMap<String, Receiver<()>>,
}

fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, poster: Poster) {
    let (lp, bus, cmds) = (tx.clone(), tx.clone(), tx.clone());
    let listening = notifier::listen(
        move |s| {
            let _ = tx.send(Cmd::Signal(s));
        },
        move || {
            let _ = bus.send(Cmd::Services);
        },
    );
    let socket = lp.clone();
    lpwatch::watch(
        lpwatch::LPOPTIONS.as_ref(),
        &cups::lpoptions_folders(),
        move || {
            let _ = lp.send(Cmd::Changed);
        },
    );
    let socket_watched = Server::socket_path().is_some_and(|path| {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        lpwatch::watch(name, &[folder.to_path_buf()], move || {
            let _ = socket.send(Cmd::Socket);
        })
    });
    let mut st = State {
        client: Client::new(),
        cmds,
        poster,
        last: None,
        jobs: Jobs::default(),
        watching: false,
        listening,
        lease: None,
        drowned: None,
        network: None,
        pdfs: pdfout::Finder::default(),
        admin: reprisebus::polkit::is_admin(),
        refused: false,
        ask: Some(Instant::now()),
        prompts: None,
        unreachable: false,
        missed: false,
        socket_watched,
        cancels: Cancels::default(),
        drops: HashMap::new(),
    };
    st.keep_subscribed();
    st.refresh();
    let mut next = Instant::now() + st.interval();
    // An event came in and the next tick reads.
    let mut stale = false;
    loop {
        let wait = next.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Cmd::Changed) => {
                stale = true;
                next = next.min(Instant::now() + SETTLE);
            }
            Ok(Cmd::Socket) => {
                st.client.find_server();
                stale = true;
                next = next.min(Instant::now() + SETTLE);
            }
            Ok(Cmd::Signal(s)) => {
                let reads;
                (reads, next) = st.signal(&s, Instant::now(), next);
                stale |= reads;
            }
            Ok(cmd) => {
                if st.handle(cmd) {
                    st.refresh();
                    stale = false;
                    next = Instant::now() + st.interval();
                } else {
                    next = next.min(Instant::now() + st.interval());
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // A new subscription may have missed events.
                let new = st.keep_subscribed();
                if new || stale || st.polling() {
                    st.refresh();
                } else {
                    st.post_prompts();
                }
                stale = false;
                next = Instant::now() + st.interval();
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn title(cmd: &Cmd) -> String {
    match cmd {
        Cmd::Pause(_) => tr!("fail-pause"),
        Cmd::Resume(_) => tr!("fail-resume"),
        Cmd::CancelAll(_) => tr!("fail-cancel-all"),
        Cmd::SetDefault(_) => tr!("fail-set-default"),
        Cmd::AskDelete(_) | Cmd::Delete(_) => tr!("fail-delete"),
        Cmd::Rename { .. } => tr!("fail-rename"),
        Cmd::Modify { .. } => tr!("fail-modify"),
        Cmd::TestPage(_) => tr!("fail-test-page"),
        Cmd::Job {
            op: JobOp::Cancel | JobOp::Remove,
            ..
        } => tr!("fail-cancel-job"),
        Cmd::Job {
            op: JobOp::Pause, ..
        } => tr!("fail-pause-job"),
        Cmd::Job {
            op: JobOp::Resume, ..
        } => tr!("fail-resume-job"),
        Cmd::Job {
            op: JobOp::Restart, ..
        } => tr!("fail-restart-job"),
        Cmd::Add { .. } => tr!("fail-add"),
        Cmd::Refresh
        | Cmd::Changed
        | Cmd::Socket
        | Cmd::Signal(_)
        | Cmd::Services
        | Cmd::Watching(_)
        | Cmd::PrintFiles { .. }
        | Cmd::Options(_)
        | Cmd::Devices { .. }
        | Cmd::Network(_)
        | Cmd::Ppds => tr!("fail-generic"),
    }
}

/// Whose cupsd notifier the worker hears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    Nothing,
    Ours,
    /// Another program's holds cupsd's lock: its printer and job signals still wake the worker.
    Other,
    /// Another program's has won [`CONTESTS`] cupsd starts in a row.
    OtherKeeps,
    /// No cupsd runs, and the socket it makes when it starts is watched.
    Socket,
}

/// How long until the next tick, and whether that tick reads cupsd, after read `last`. Idle
/// with the notifier the tick only looks at the lease. A cupsd that is down sends no events:
/// its socket wakes the worker, else it is read on the timer until it is back.
fn schedule(watching: bool, heard: Heard, last: &Snapshot) -> (Duration, bool) {
    let heard = match heard {
        Heard::Ours | Heard::Other | Heard::OtherKeeps if !last.running => Heard::Nothing,
        heard => heard,
    };
    // A held document, or one on a stopped printer, waits for someone, and that raises an event.
    let busy = last.jobs.iter().any(|j| {
        matches!(j.state, cups::JobState::Pending | cups::JobState::Printing)
            && (last.printer(&j.printer)).is_none_or(|p| p.state != cups::PrinterState::Stopped)
    });
    match (watching || busy, heard) {
        (true, Heard::Ours) => (SAFETY, true),
        (true, _) => (FAST, true),
        (false, Heard::Ours | Heard::OtherKeeps) => (LEASE_CHECK, false),
        (false, Heard::Socket) => (LEASE_CHECK, true),
        (false, Heard::Other) => (CONTEST, true),
        (false, Heard::Nothing) => (SLOW, true),
    }
}

impl State {
    fn schedule(&self) -> (Duration, bool) {
        let down = Snapshot::default();
        let last = self.last.as_ref().unwrap_or(&down);
        let heard = match (self.listening && self.lease.is_some(), self.drowned) {
            _ if self.unreachable && self.socket_watched => Heard::Socket,
            _ if self.missed => Heard::Nothing,
            (false, _) => Heard::Nothing,
            (true, None) => Heard::Ours,
            (true, Some(lost)) if lost < CONTESTS => Heard::Other,
            (true, Some(_)) => Heard::OtherKeeps,
        };
        schedule(self.watching, heard, last)
    }

    /// Take signal `s`, heard at `now` with the next tick due at `next`: whether that tick reads
    /// cupsd, and when it comes.
    fn signal(&mut self, s: &notifier::Signal, now: Instant, next: Instant) -> (bool, Instant) {
        self.hear(s);
        if s.wakes() {
            (true, next.min(now + SETTLE))
        } else {
            (false, next.min(now + self.interval()))
        }
    }

    fn hear(&mut self, s: &notifier::Signal) {
        if s.member == "ServerStarted" {
            // It may have come up with another cupsd.conf.
            self.ask = Some(Instant::now());
        }
        let was = self.drowned;
        self.drowned = match (s.hears_ours, was) {
            (true, _) => None,
            (false, lost) if s.member == "ServerStarted" => {
                Some(lost.map_or(1, |n| n.saturating_add(1)))
            }
            (false, lost) => Some(lost.unwrap_or(0)),
        };
        if was.is_some() != self.drowned.is_some() {
            if self.drowned.is_some() {
                log::debug!("printer events: another program's notifier holds cupsd's lock");
            } else {
                log::debug!("printer events: this program's notifier is heard again");
            }
        }
    }

    fn interval(&self) -> Duration {
        self.schedule().0
    }

    fn polling(&self) -> bool {
        self.schedule().1
    }

    /// True when a new subscription was made: none while the bus is not there to hear it.
    fn keep_subscribed(&mut self) -> bool {
        if !self.listening {
            return false;
        }
        let now = SystemTime::now();
        match &self.lease {
            Some(l) if !l.due(now) => false,
            Some(l) => match notifier::renew(&self.client, l.id, now) {
                Ok(l) => {
                    self.lease = Some(l);
                    false
                }
                Err(e) => {
                    log::info!("renewing printer events {}: {e:?}", l.id);
                    self.lease = None;
                    self.subscribe(now)
                }
            },
            None => self.subscribe(now),
        }
    }

    fn subscribe(&mut self, now: SystemTime) -> bool {
        match notifier::subscribe(&self.client, now) {
            Ok(l) => {
                log::debug!("printer events: subscription {}", l.id);
                self.lease = Some(l);
                true
            }
            Err(e) => {
                log::info!("no printer events from cupsd, reading it on a timer: {e:?}");
                false
            }
        }
    }

    fn browse(&mut self, on: bool) {
        if let Some(conn) = self.network.take() {
            let _ = reprisebus::wait(conn.close());
        }
        if !on {
            return;
        }
        let builder =
            zbus::connection::Builder::system().method_timeout(reprisebus::METHOD_TIMEOUT);
        let conn = match reprisebus::connect(builder) {
            Ok(c) => c,
            Err(e) => {
                log::info!("no system bus for network printers: {e}");
                self.poster.post(Msg::Network(None));
                return;
            }
        };
        self.network = Some(conn.clone());
        let poster = self.poster.clone();
        std::thread::spawn(move || match avahi::start(&conn) {
            Ok(browsers) => avahi::run(&conn, browsers, |d| poster.post(Msg::Network(Some(d)))),
            // A closed connection is a wizard that went away, not a missing avahi-daemon.
            Err(_) if conn.is_closed() => {}
            Err(e) => {
                log::info!("no network printers from avahi-daemon, asking cupsd: {e}");
                poster.post(Msg::Network(None));
            }
        });
    }

    /// Post which changes ask for an administrator when that changed: cups-pk-helper comes and goes
    /// with its package. cupsd is not asked, which would keep it from its idle exit.
    fn post_prompts(&mut self) {
        let prompts = if self.admin {
            cups::Prompts::default()
        } else {
            cups::prompts(&self.client, self.refused)
        };
        if self.prompts.replace(prompts) != Some(prompts) {
            self.poster.post(Msg::AdminPrompts(prompts));
        }
    }

    /// The snapshot is posted before cupsd is asked about the prompts: that answer may take
    /// seconds.
    fn refresh(&mut self) {
        let client = &self.client;
        let read = cups::snapshot(client).and_then(|s| {
            let finished = cups::finished_after(client, self.jobs.newest.unwrap_or(0))?;
            Ok((s, finished))
        });
        self.unreachable = matches!(read, Err(cups::Error::NotRunning));
        let (snap, finished) = match read {
            Ok(r) => r,
            Err(cups::Error::NotRunning) => Default::default(),
            Err(e) => {
                log::info!("reading printers: {e:?}");
                self.missed = true;
                self.post_prompts();
                return;
            }
        };
        let mut ended = self.jobs.read(self.last.as_ref(), &snap, finished, |id| {
            cups::job(client, id)
        });
        self.missed = snap.running && self.jobs.untold(&snap);
        ended.sort_by_key(|j| (j.completed, j.id));
        for j in ended {
            let pdf_queue = snap
                .printer(&j.printer)
                .map(|p| p.device_uri.clone())
                .filter(|uri| pdfout::config_file(uri).is_some());
            match pdf_queue {
                Some(device_uri)
                    if j.state == cups::JobState::Completed && j.owner == client.user =>
                {
                    let lookup = pdfout::Lookup {
                        device_uri,
                        user: client.user.clone(),
                        created: j.created,
                        completed: j.completed,
                    };
                    let poster = self.poster.clone();
                    self.pdfs.find(lookup, move |written| {
                        poster.post(Msg::JobEnded(j, written))
                    });
                }
                _ => self.poster.post(Msg::JobEnded(j, None)),
            }
        }
        let running = snap.running;
        if self.last.as_ref() != Some(&snap) {
            self.last = Some(snap.clone());
            self.poster.post(Msg::Snapshot(snap));
        }
        let now = Instant::now();
        if !running {
            self.ask = Some(now);
        } else if !self.admin && self.ask.is_some_and(|at| at <= now) {
            match cups::refuses_admin(&self.client) {
                Some(refused) => (self.refused, self.ask) = (refused, None),
                None => self.ask = Some(Instant::now() + ASK_AGAIN),
            }
        }
        self.post_prompts();
    }

    /// True when it may have changed what a read shows.
    fn handle(&mut self, cmd: Cmd) -> bool {
        let c = &self.client;
        let result = match &cmd {
            Cmd::Refresh | Cmd::Changed | Cmd::Socket | Cmd::Signal(_) => return true,
            Cmd::Services => {
                self.post_prompts();
                return false;
            }
            Cmd::Watching(on) => {
                let was = self.watching;
                self.watching = *on;
                return *on && !was;
            }
            Cmd::Pause(p) => cups::pause(c, p),
            Cmd::Resume(p) => cups::resume(c, p),
            Cmd::CancelAll(p) => {
                let mut cancels = self.cancels.lock();
                let r = cups::cancel_all(c, p);
                if r.is_ok() {
                    *cancels.entry(p.clone()).or_default() += 1;
                }
                r
            }
            Cmd::SetDefault(p) => cups::set_default(c, p),
            Cmd::AskDelete(p) => match cups::may_change(c) {
                Err(e @ cups::Error::NeedsHelper) => Err(e),
                _ => {
                    self.poster.post(Msg::AskDelete(p.clone()));
                    return false;
                }
            },
            Cmd::Delete(p) => {
                let was_default =
                    (self.last.as_ref()).is_some_and(|s| s.default.as_ref() == Some(p));
                let r = cups::delete(c, p);
                if r.is_ok()
                    && was_default
                    && let Ok(after) = cups::snapshot(c)
                    && let Some(h) = heir(&after, p)
                {
                    self.hand_default(h);
                }
                r
            }
            Cmd::Rename {
                old,
                new,
                device_uri,
            } => {
                // The old queue is copied and deleted: the last read may be out of date.
                let now = cups::snapshot(c);
                let r = (now.as_ref().map_err(Clone::clone))
                    .and_then(|s| cups::rename(c, old, new, device_uri.as_ref(), s));
                // Another printer may have had the name all along.
                let was_free = now.is_ok_and(|s| cups::name_clash(old, new, &s).is_none());
                let made = r.is_ok()
                    || was_free && cups::snapshot(c).is_ok_and(|s| s.printer(new).is_some());
                self.poster.post(Msg::Renamed {
                    old: old.clone(),
                    new: new.clone(),
                    made,
                });
                if let Err(e) = r {
                    log::warn!("{cmd:?}: {e:?}");
                    let about = if made { new } else { old };
                    if let Some(m) = failed(&cmd, Some(about), &e) {
                        self.poster.post(m);
                    }
                }
                return true;
            }
            Cmd::Modify { printer, change } => {
                let r = cups::modify(c, printer, change.clone());
                self.poster.post(Msg::Modified {
                    printer: printer.clone(),
                    change: change.clone(),
                    ok: r.is_ok(),
                });
                // cups::modify may have settled on another quality or colour, or stopped halfway.
                if !change.defaults.is_empty() {
                    match cups::options(c, printer) {
                        Ok(o) => self.poster.post(Msg::Options(printer.clone(), Ok(o))),
                        Err(e) => log::warn!("reading {printer}'s new defaults: {e:?}"),
                    }
                }
                r
            }
            Cmd::TestPage(p) => cups::test_page(c, p).map(|_| {
                self.poster.post(Msg::TestPage(p.clone()));
            }),
            Cmd::PrintFiles { printer, paths } => {
                let (c, poster, cmds) = (c.clone(), self.poster.clone(), self.cmds.clone());
                let (printer, paths) = (printer.clone(), paths.clone());
                let (through, last) = channel();
                let before = self.drops.insert(printer.clone(), last);
                let cancels = self.cancels.clone();
                let at = cancels.of(&printer);
                // The files may sit on a mount that stops answering.
                std::thread::spawn(move || {
                    if let Some(before) = before {
                        let _ = before.recv_timeout(DROP_WAIT);
                    }
                    let cancelled = || cancels.of(&printer) != at;
                    print_files(&c, &poster, &printer, &paths, cancelled);
                    drop(through);
                    let _ = cmds.send(Cmd::Refresh);
                });
                return false;
            }
            Cmd::Job { id, op } => cups::job_op(c, *id, *op),
            Cmd::Options(p) => {
                let r = cups::options(c, p);
                self.poster.post(Msg::Options(p.clone(), r));
                return false;
            }
            Cmd::Devices { prompt } => {
                let (c, poster, prompt) = (c.clone(), self.poster.clone(), *prompt);
                std::thread::spawn(move || {
                    poster.post(Msg::Devices(cups::devices(&c, DISCOVERY_SECS, prompt)));
                });
                return false;
            }
            Cmd::Network(on) => {
                self.browse(*on);
                return false;
            }
            Cmd::Ppds => {
                let (c, poster) = (c.clone(), self.poster.clone());
                std::thread::spawn(move || poster.post(Msg::Ppds(cups::ppds(&c))));
                return false;
            }
            Cmd::Add {
                wizard,
                printer,
                default,
                test_page,
            } => {
                // cupsd takes an add under a name in use as a change of that queue.
                let r = cups::snapshot(c).and_then(|now| {
                    match cups::name_clash("", &printer.name, &now) {
                        Some(why) => Err(cups::Error::Refused(why)),
                        None => cups::add(c, printer),
                    }
                });
                if r == Ok(cups::Added::Done) {
                    if *default {
                        self.hand_default(&printer.name);
                    }
                    if *test_page {
                        match cups::test_page(c, &printer.name) {
                            Ok(_) => self.poster.post(Msg::TestPage(printer.name.clone())),
                            Err(e) => {
                                let test = Cmd::TestPage(printer.name.clone());
                                if let Some(m) = failed(&test, Some(&printer.name), &e) {
                                    self.poster.post(m);
                                }
                            }
                        }
                    }
                }
                let name = printer.name.clone();
                if let Err(e) = &r {
                    log::warn!("adding a printer: {e:?}");
                }
                self.poster.post(Msg::Added {
                    wizard: *wizard,
                    name: name.clone(),
                    result: r.clone().map(drop),
                });
                if let Ok(cups::Added::Unfinished(why)) = r {
                    let unfinished = tr!(
                        "cups-add-unfinished",
                        name = name.as_str(),
                        dismissed = if why == cups::Error::Dismissed {
                            "yes"
                        } else {
                            "no"
                        },
                        why = why.text()
                    );
                    let skipped = match (*default, *test_page) {
                        (false, false) => None,
                        (true, false) => Some("default"),
                        (false, true) => Some("test"),
                        (true, true) => Some("both"),
                    };
                    let body = match skipped {
                        Some(skipped) => tr!(
                            "cups-add-skipped",
                            unfinished = unfinished,
                            skipped = skipped
                        ),
                        None => unfinished,
                    };
                    self.poster.post(Msg::Failed {
                        title: title(&cmd),
                        body,
                        printer: Some(name),
                    });
                }
                return true;
            }
        };
        if let Err(e) = result {
            log::warn!("{cmd:?}: {e:?}");
            if let Some(m) = failed(&cmd, printer(&cmd, self.last.as_ref()), &e) {
                self.poster.post(m);
            }
        }
        true
    }
}

impl State {
    /// A refusal gets the box Set as Default would show.
    fn hand_default(&self, printer: &str) {
        if let Err(e) = cups::set_default(&self.client, printer) {
            log::warn!("setting {printer} as the default: {e:?}");
            if let Some(m) = handoff_failed(printer, &e) {
                self.poster.post(m);
            }
        }
    }
}

/// `cancelled` is asked before and after each file is sent: Cancel All lists no job sent while it
/// runs.
fn print_files(
    c: &Client,
    poster: &Poster,
    printer: &str,
    paths: &[PathBuf],
    cancelled: impl Fn() -> bool,
) {
    let mut refused = Vec::new();
    let mut sent = Vec::new();
    for path in paths {
        let read = print::document(path);
        if cancelled() {
            break;
        }
        let data = match read {
            Ok(data) => data,
            Err(why) => {
                refused.push((path, print::refusal_text(&why, path)));
                continue;
            }
        };
        match cups::print_document(c, printer, path, &data) {
            Ok(id) if cancelled() => {
                cancel_sent(c, poster, printer, id);
                break;
            }
            Ok(_) => sent.push(path.clone()),
            Err(e) => {
                log::warn!("printing a dropped file on {printer}: {e:?}");
                let why = match e {
                    cups::Error::Denied => tr!("cups-print-denied"),
                    e => e.text(),
                };
                let file = print::file_name(path);
                refused.push((path, tr!("drop-refused", file = file, why = why)));
            }
        }
    }
    let Some((first, _)) = refused.first() else {
        return;
    };
    let title = print::failed_title(first, refused.len());
    let lines: Vec<String> = refused.into_iter().map(|(_, line)| line).collect();
    let body = Message::list(&lines, 0).within(|lines| match sent.is_empty() {
        true => lines.to_string(),
        false => format!("{lines}\n{}", print::sent_text(&sent, printer)),
    });
    poster.post(Msg::DropRefused { title, body });
}

/// Cancels job `id`, unless Cancel All did.
fn cancel_sent(c: &Client, poster: &Poster, printer: &str, id: i32) {
    let cancel = Cmd::Job {
        id,
        op: JobOp::Cancel,
    };
    let Err(e) = cups::job_op(c, id, JobOp::Cancel) else {
        return;
    };
    if cups::job(c, id).is_ok_and(|j| j.is_none_or(|j| j.state.done())) {
        return;
    }
    log::warn!("{cancel:?}: {e:?}");
    if let Some(m) = failed(&cancel, Some(printer), &e) {
        poster.post(m);
    }
}

/// The printer that becomes the default once the default `deleted` is gone: the one printer
/// `after`, a read taken after the delete, lists, if it lists exactly one.
fn heir<'a>(after: &'a Snapshot, deleted: &str) -> Option<&'a str> {
    match after.printers.as_slice() {
        [p] if p.name != deleted => Some(&p.name),
        _ => None,
    }
}

fn handoff_failed(printer: &str, e: &cups::Error) -> Option<Msg> {
    failed(&Cmd::SetDefault(printer.to_owned()), Some(printer), e)
}

/// A dismissed password prompt has no box.
fn failed(cmd: &Cmd, about: Option<&str>, e: &cups::Error) -> Option<Msg> {
    if *e == cups::Error::NeedsHelper {
        cups::log_needs_helper();
    }
    (*e != cups::Error::Dismissed).then(|| Msg::Failed {
        title: title(cmd),
        body: body(cmd, e),
        printer: about.map(str::to_owned),
    })
}

/// What the box says `e` was: cupsd refusing a print or another account's document is not the
/// admin group's refusal of printer changes that [`cups::Error::text`] words.
fn body(cmd: &Cmd, e: &cups::Error) -> String {
    match (cmd, e) {
        (Cmd::TestPage(_), cups::Error::Denied) => tr!("cups-print-denied"),
        (Cmd::Job { .. }, cups::Error::NeedsHelper) => {
            tr!("cups-needs-helper", denied = tr!("cups-job-denied"))
        }
        _ => e.text(),
    }
}

/// `last` names a job's printer.
fn printer<'a>(cmd: &'a Cmd, last: Option<&'a Snapshot>) -> Option<&'a str> {
    match cmd {
        Cmd::Pause(p)
        | Cmd::Resume(p)
        | Cmd::CancelAll(p)
        | Cmd::SetDefault(p)
        | Cmd::AskDelete(p)
        | Cmd::Delete(p)
        | Cmd::TestPage(p)
        | Cmd::Rename { old: p, .. }
        | Cmd::Modify { printer: p, .. } => Some(p),
        Cmd::Job { id, .. } => last?.jobs.iter().find(|j| j.id == *id).map(|j| &*j.printer),
        _ => None,
    }
}

/// The jobs the worker has seen, to tell which ones ended between two reads.
#[derive(Default)]
struct Jobs {
    /// The queue as the last read of a running cupsd had it, with the jobs gone from it whose end
    /// is still to be read; `None` before the first.
    active: Option<BTreeMap<i32, Job>>,
    /// The highest job id such a read has seen, history included.
    newest: Option<i32>,
}

impl Jobs {
    /// `last` is the read before `snap`, `finished` cupsd's finished jobs numbered after `newest`.
    /// Returns the jobs that ended since, those that came and went in between included; nothing
    /// before a first read has set the marks.
    fn read(
        &mut self,
        last: Option<&Snapshot>,
        snap: &Snapshot,
        finished: Vec<Job>,
        read_back: impl Fn(i32) -> cups::Result<Option<Job>>,
    ) -> Vec<Job> {
        if !snap.running {
            return Vec::new();
        }
        let now: BTreeMap<i32, Job> = snap.jobs.iter().map(|j| (j.id, j.clone())).collect();
        let mut out = Vec::new();
        let mut untold = Vec::new();
        if let Some(active) = &self.active {
            for (id, was) in active.iter().filter(|(id, _)| !now.contains_key(id)) {
                // Each question to a cupsd that stopped answering takes up to its time limit.
                if !untold.is_empty() {
                    untold.push((*id, was.clone()));
                    continue;
                }
                match read_back(*id) {
                    Ok(read) => out.push(ended(was, read, last, snap)),
                    Err(cups::Error::NotRunning | cups::Error::NoAnswer(_)) => {
                        untold.push((*id, was.clone()));
                    }
                    Err(e) => log::info!("how job {id} ended: {e:?}"),
                }
            }
            if let Some(newest) = self.newest {
                let unseen = |j: &&Job| {
                    j.id > newest && !active.contains_key(&j.id) && !now.contains_key(&j.id)
                };
                out.extend(finished.iter().filter(unseen).cloned());
            }
            out.retain(|j| j.state.done());
            out.sort_by_key(|j| j.id);
        }
        let ids = now.keys().chain(finished.iter().map(|j| &j.id));
        self.newest = Some(ids.fold(self.newest.unwrap_or(0), |a, &b| a.max(b)));
        self.active = Some(now.into_iter().chain(untold).collect());
        out
    }

    /// Whether the end of a job that left the queue before `snap` is still to be read.
    fn untold(&self, snap: &Snapshot) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.keys().any(|id| !snap.jobs.iter().any(|j| j.id == *id)))
    }
}

/// How `was`, gone from the queue, ended. One CUPS no longer has was printed and dropped from the
/// history, unless its printer went between `last` and `snap`: then it was cancelled. A class is in
/// neither, so its jobs count as printed.
fn ended(was: &Job, read: Option<Job>, last: Option<&Snapshot>, snap: &Snapshot) -> Job {
    let Some(read) = read else {
        let deleted = last.is_some_and(|l| l.printer(&was.printer).is_some())
            && snap.printer(&was.printer).is_none();
        let state = if deleted {
            cups::JobState::Canceled
        } else {
            cups::JobState::Completed
        };
        return Job {
            state,
            ..was.clone()
        };
    };
    Job {
        printer: if read.printer.is_empty() {
            was.printer.clone()
        } else {
            read.printer
        },
        ..read
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_purged_with_its_printer_ended_cancelled_and_one_purged_alone_printed() {
        use cups::JobState;
        let was = Job {
            id: 7,
            printer: "Office".into(),
            name: "report.pdf".into(),
            state: JobState::Held,
            ..Job::default()
        };
        let with_office = Snapshot {
            running: true,
            printers: vec![cups::Printer {
                name: "Office".into(),
                ..Default::default()
            }],
            ..Snapshot::default()
        };
        let deleted = Snapshot {
            running: true,
            ..Snapshot::default()
        };
        let last = Some(&with_office);
        assert_eq!(ended(&was, None, last, &deleted).state, JobState::Canceled);
        assert_eq!(
            ended(&was, None, last, &with_office).state,
            JobState::Completed
        );

        let read = Job {
            printer: String::new(),
            state: JobState::Canceled,
            ..was.clone()
        };
        let back = ended(&was, Some(read), last, &with_office);
        assert_eq!(
            (back.state, back.printer.as_str()),
            (JobState::Canceled, "Office")
        );
    }

    #[test]
    fn a_job_sent_to_a_class_and_purged_from_the_history_printed() {
        let was = Job {
            id: 8,
            printer: "Floor2".into(),
            state: cups::JobState::Printing,
            ..Job::default()
        };
        let printers = Snapshot {
            running: true,
            printers: vec![cups::Printer {
                name: "Office".into(),
                ..Default::default()
            }],
            ..Snapshot::default()
        };
        assert_eq!(
            ended(&was, None, Some(&printers), &printers).state,
            cups::JobState::Completed
        );
    }

    #[test]
    fn a_job_that_came_and_went_between_two_reads_ends_once_and_history_never_does() {
        use cups::JobState;
        let job = |id: i32, state: JobState| Job {
            id,
            printer: "Office".into(),
            name: format!("doc{id}.pdf"),
            state,
            ..Job::default()
        };
        let queue = |jobs: Vec<Job>| Snapshot {
            running: true,
            printers: vec![cups::Printer {
                name: "Office".into(),
                ..Default::default()
            }],
            jobs,
            ..Snapshot::default()
        };
        let none = |_: i32| Ok(None);
        let ids = |v: Vec<Job>| v.iter().map(|j| (j.id, j.state)).collect::<Vec<_>>();
        let mut jobs = Jobs::default();

        let old = vec![job(3, JobState::Completed), job(4, JobState::Canceled)];
        assert_eq!(
            ids(jobs.read(None, &queue(vec![job(5, JobState::Printing)]), old, none)),
            [],
            "the first read only takes the marks"
        );
        assert_eq!(jobs.newest, Some(5));

        let fast = vec![job(5, JobState::Completed), job(6, JobState::Completed)];
        assert_eq!(
            ids(jobs.read(None, &queue(vec![]), fast, |id| Ok(Some(job(
                id,
                JobState::Completed
            ))))),
            [(5, JobState::Completed), (6, JobState::Completed)],
            "the job that left the queue and the one never seen in it both ended"
        );
        assert_eq!(
            ids(jobs.read(
                None,
                &queue(vec![]),
                vec![job(6, JobState::Completed)],
                none
            )),
            [],
            "a job ends once"
        );
        assert_eq!(
            ids(jobs.read(
                None,
                &queue(vec![job(8, JobState::Pending)]),
                vec![job(7, JobState::Aborted)],
                none
            )),
            [(7, JobState::Aborted)],
            "a failed one ends too, beside a job still queued"
        );

        let asked = |id: i32| -> cups::Result<Option<Job>> { panic!("asked about {id}") };
        assert_eq!(
            ids(jobs.read(None, &Snapshot::default(), vec![], asked)),
            []
        );
        assert_eq!(
            ids(jobs.read(None, &queue(vec![]), vec![], |id| Ok(Some(job(
                id,
                JobState::Aborted
            ))))),
            [(8, JobState::Aborted)],
            "a cupsd that was down in between forgets no job"
        );
    }

    #[test]
    fn a_read_cupsd_does_not_answer_keeps_the_list_and_the_end_of_each_job_for_the_next() {
        use crate::cups::tests::{FakeCupsd, ok};
        use crate::ipp::{JOB, PRINTER, Request, Value};
        use std::sync::atomic::{AtomicU16, Ordering};
        const GET_PRINTERS: u16 = 0x4002;
        const GET_JOBS: u16 = 0x000a;
        const GET_JOB: u16 = 0x0009;
        // The operation cupsd drops, and the state of job 7.
        static DROPPED: AtomicU16 = AtomicU16::new(0);
        static STATE: AtomicU16 = AtomicU16::new(3);
        let job = |state: u16| -> Request {
            ok().add(JOB, "job-id", vec![Value::Int(7)]).add(
                JOB,
                "job-state",
                vec![Value::Enum(state.into())],
            )
        };
        let cupsd = FakeCupsd::start(move |r| {
            let state = STATE.load(Ordering::SeqCst);
            let which = r
                .first(crate::ipp::OPERATION)
                .and_then(|g| g.str("which-jobs"));
            match (r.status, which) {
                (op, _) if op == DROPPED.load(Ordering::SeqCst) => None,
                (GET_PRINTERS, _) => {
                    Some(ok().add(PRINTER, "printer-name", vec![Value::name("Laser")]))
                }
                (GET_JOBS, Some("not-completed")) if state == 3 => Some(job(state)),
                (GET_JOB, _) => Some(job(state)),
                _ => Some(ok()),
            }
        });
        let (mut st, rx) = state(cupsd.client());
        let told = |st: &mut State| -> Vec<String> {
            st.refresh();
            (rx.try_iter())
                .filter_map(|m| match m {
                    Msg::Snapshot(s) => Some(format!(
                        "{} printers, {} jobs",
                        s.printers.len(),
                        s.jobs.len()
                    )),
                    Msg::JobEnded(j, _) => Some(format!("{} {:?}", j.id, j.state)),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(told(&mut st), ["1 printers, 1 jobs"]);

        STATE.store(9, Ordering::SeqCst);
        for op in [GET_PRINTERS, GET_JOBS] {
            DROPPED.store(op, Ordering::SeqCst);
            assert_eq!(told(&mut st), [""; 0], "0x{op:04x} dropped");
            assert!(st.missed && st.polling());
        }
        DROPPED.store(GET_JOB, Ordering::SeqCst);
        assert_eq!(
            told(&mut st),
            ["1 printers, 0 jobs"],
            "not known how 7 ended"
        );
        assert!(st.missed);
        DROPPED.store(0, Ordering::SeqCst);
        assert_eq!(told(&mut st), ["7 Completed"]);
        assert!(!st.missed);
    }

    #[test]
    fn a_rename_copies_the_queue_as_cupsd_has_it_now_and_makes_nothing_when_that_does_not_read() {
        use crate::cups::tests::{FakeCupsd, ok, refused};
        use crate::ipp::{PRINTER, Value};
        const ADD: u16 = 0x4003;
        const GET_PRINTERS: u16 = 0x4002;
        const GET_DEFAULT: u16 = 0x4001;
        for (dropped, listed, adds) in [
            (0, "Laser", true),
            (GET_DEFAULT, "Laser", false),
            // The name was taken since the last read.
            (0, "Office", false),
        ] {
            let cupsd = FakeCupsd::start(move |r| match r.status {
                op if op == dropped => None,
                ADD => Some(refused(0x0400)),
                GET_PRINTERS => Some(
                    ok().add(PRINTER, "printer-name", vec![Value::name(listed)])
                        .add(PRINTER, "printer-location", vec![Value::text("Attic")]),
                ),
                _ => Some(ok()),
            });
            let (mut st, rx) = state(cupsd.client());
            st.last = Some(Snapshot {
                running: true,
                printers: vec![cups::Printer {
                    name: "Laser".into(),
                    location: "Cellar".into(),
                    ..Default::default()
                }],
                ..Snapshot::default()
            });
            st.handle(Cmd::Rename {
                old: "Laser".into(),
                new: "Office".into(),
                device_uri: None,
            });
            let case = format!("{listed}, 0x{dropped:04x} dropped");
            let posted: Vec<Msg> = rx.try_iter().collect();
            assert!(
                matches!(
                    posted.as_slice(),
                    [Msg::Renamed { made: false, .. }, Msg::Failed { printer: Some(p), .. }]
                        if p == "Laser"
                ),
                "{case}: {posted:?}"
            );
            assert_eq!(
                cupsd.requests().contains(&"add Office".into()),
                adds,
                "{case}"
            );
            if adds {
                let add = cupsd.sent(ADD);
                let made = add.first(PRINTER).and_then(|g| g.str("printer-location"));
                assert_eq!(made, Some("Attic"));
            }
        }
    }

    /// A read of a running cupsd, with a job waiting when `busy`.
    fn read(busy: bool) -> Snapshot {
        Snapshot {
            running: true,
            jobs: busy.then(Job::default).into_iter().collect(),
            ..Snapshot::default()
        }
    }

    #[test]
    fn with_the_notifier_cupsd_is_read_on_events_and_a_slow_safety_tick() {
        let (idle, busy) = (read(false), read(true));
        assert_eq!(schedule(false, Heard::Ours, &idle), (LEASE_CHECK, false));
        assert_eq!(schedule(true, Heard::Ours, &idle), (SAFETY, true));
        assert_eq!(schedule(false, Heard::Ours, &busy), (SAFETY, true));
        assert_eq!(schedule(false, Heard::Nothing, &idle), (SLOW, true));
        assert_eq!(schedule(true, Heard::Nothing, &idle), (FAST, true));
        assert_eq!(schedule(false, Heard::Nothing, &busy), (FAST, true));
    }

    #[test]
    fn a_document_nothing_moves_until_someone_acts_leaves_the_worker_idle() {
        use cups::{JobState, PrinterState};
        for (state, printer, moves) in [
            (JobState::Pending, Some(PrinterState::Idle), true),
            (JobState::Printing, Some(PrinterState::Printing), true),
            (JobState::Pending, None, true),
            (JobState::Held, Some(PrinterState::Idle), false),
            (JobState::Pending, Some(PrinterState::Stopped), false),
        ] {
            let snap = Snapshot {
                running: true,
                printers: (printer.into_iter())
                    .map(|state| cups::Printer {
                        name: "Laser".into(),
                        state,
                        ..Default::default()
                    })
                    .collect(),
                jobs: vec![Job {
                    printer: "Laser".into(),
                    state,
                    ..Job::default()
                }],
                ..Snapshot::default()
            };
            for (heard, idle) in [(Heard::Nothing, SLOW), (Heard::Other, CONTEST)] {
                let want = if moves { FAST } else { idle };
                assert_eq!(
                    schedule(false, heard, &snap),
                    (want, true),
                    "{state:?} on {printer:?}"
                );
            }
        }
    }

    #[test]
    fn with_a_notifier_heard_no_tick_reads_cupsd_before_it_may_idle_exit() {
        // cupsd's default IdleExitTimeout under socket activation.
        const CUPSD_IDLE_EXIT: Duration = Duration::from_secs(60);
        for (watching, busy) in [(false, false), (true, false), (false, true), (true, true)] {
            let (wait, reads) = schedule(watching, Heard::Ours, &read(busy));
            assert!(
                !reads || wait > CUPSD_IDLE_EXIT,
                "a read every {wait:?} keeps cupsd from exiting after {CUPSD_IDLE_EXIT:?} idle"
            );
        }
        for heard in [Heard::Other, Heard::OtherKeeps] {
            let (wait, _) = schedule(false, heard, &read(false));
            assert!(
                wait > CUPSD_IDLE_EXIT,
                "idle with another notifier, a read every {wait:?} keeps cupsd from exiting"
            );
        }
    }

    #[test]
    fn a_cupsd_that_went_away_is_read_on_the_timer_until_it_is_back() {
        let down = Snapshot::default();
        for heard in [Heard::Ours, Heard::Other, Heard::OtherKeeps] {
            assert_eq!(schedule(false, heard, &down), (SLOW, true), "idle");
            assert_eq!(schedule(true, heard, &down), (FAST, true), "a window up");
        }
        assert_eq!(
            schedule(false, Heard::Socket, &down),
            (LEASE_CHECK, true),
            "its socket wakes the idle worker"
        );
        assert_eq!(schedule(true, Heard::Socket, &down), (FAST, true));

        let mut client = Client::new();
        client.server = Server::Socket("/nowhere/cups.sock".into());
        let (mut st, _rx) = state(client);
        st.refresh();
        assert_eq!(st.interval(), SLOW, "its socket is not watched");
        st.socket_watched = true;
        assert_eq!(st.interval(), LEASE_CHECK);
        st.unreachable = false;
        assert_eq!(st.interval(), SLOW, "it answers, but sends no events");
    }

    #[test]
    fn while_another_programs_notifier_is_heard_cupsd_is_read_on_the_timer() {
        let heard = |member: &str, hears_ours| notifier::Signal {
            member: member.into(),
            hears_ours,
        };
        let (mut st, _rx) = state(Client::new());
        st.last = Some(read(false));
        st.listening = true;
        st.lease = Some(Lease {
            id: 1,
            granted: None,
            since: SystemTime::UNIX_EPOCH,
        });
        assert_eq!(st.schedule(), (LEASE_CHECK, false));
        let now = Instant::now();
        let lease_check = now + LEASE_CHECK;

        assert_eq!(
            st.signal(&heard("ServerStarted", false), now, lease_check),
            (false, now + CONTEST),
            "the lease check's wait shortens to the first contest"
        );
        assert_eq!(
            st.signal(&heard("JobState", false), now, lease_check),
            (true, now + SETTLE),
            "the other notifier's job signal reads"
        );
        st.last = Some(read(true));
        assert_eq!(st.schedule(), (FAST, true), "a job waits");

        st.signal(&heard("JobProgress", true), now, lease_check);
        assert_eq!(st.schedule(), (SAFETY, true), "ours took the lock");
    }

    #[test]
    fn after_a_few_cupsd_starts_lost_the_idle_worker_stops_starting_it() {
        let lost = notifier::Signal {
            member: "ServerStarted".into(),
            hears_ours: false,
        };
        let (mut st, _rx) = state(Client::new());
        st.last = Some(read(false));
        st.listening = true;
        st.lease = Some(Lease {
            id: 1,
            granted: None,
            since: SystemTime::UNIX_EPOCH,
        });
        for _ in 1..CONTESTS {
            st.hear(&lost);
            assert_eq!(st.schedule(), (CONTEST, true), "idle, still contesting");
        }
        st.hear(&lost);
        assert_eq!(st.schedule(), (LEASE_CHECK, false), "idle, no read");
        st.watching = true;
        assert_eq!(st.schedule(), (FAST, true), "a window up still reads");
        st.watching = false;

        st.hear(&notifier::Signal {
            member: "JobState".into(),
            hears_ours: true,
        });
        st.hear(&lost);
        assert_eq!(st.schedule(), (CONTEST, true), "ours won a start since");
    }

    #[test]
    fn a_refused_or_dismissed_change_posts_modified_before_any_message_box() {
        use crate::cups::tests::{FakeCupsd, refused};
        use crate::pkhelper::fake::Fake;
        let cases = [
            ("refused", 0x0400, Fake::default(), true),
            (
                "dismissed",
                0x0403,
                Fake {
                    installed: true,
                    answer: Some(cups::Error::Dismissed),
                    ..Fake::default()
                },
                false,
            ),
        ];
        for (case, status, helper, boxed) in cases {
            let cupsd = FakeCupsd::start(move |_| refused(status));
            let (mut st, rx) = state(Client {
                helper: std::sync::Arc::new(helper),
                ..cupsd.client()
            });
            let change = Change {
                info: Some("Second floor".into()),
                ..Change::default()
            };
            st.handle(Cmd::Modify {
                printer: "Office".into(),
                change: change.clone(),
            });
            let posted: Vec<Msg> = rx.try_iter().collect();
            let Some(Msg::Modified {
                printer,
                change: sent,
                ok,
            }) = posted.first()
            else {
                panic!("{case}: Modified is posted first, got {posted:?}");
            };
            assert_eq!(
                (printer.as_str(), sent, *ok),
                ("Office", &change, false),
                "{case}"
            );
            assert_eq!(
                posted.len(),
                1 + usize::from(boxed),
                "{case}: a message box follows only a refusal, got {posted:?}"
            );
            if boxed {
                assert!(matches!(posted[1], Msg::Failed { .. }), "{case}");
            }
        }
    }

    fn lab() -> NewPrinter {
        NewPrinter {
            name: "Lab".into(),
            device_uri: "cups-pdf:/".into(),
            driver: cups::Driver::Everywhere,
            info: String::new(),
            location: String::new(),
        }
    }

    #[test]
    fn an_add_under_a_name_taken_since_the_last_read_leaves_that_queue_alone() {
        use crate::cups::tests::{FakeCupsd, ok};
        use crate::ipp::{PRINTER, Value};
        for (listed, adds) in [("LAB", false), ("Attic", true)] {
            let cupsd = FakeCupsd::start(move |_| {
                ok().add(PRINTER, "printer-name", vec![Value::name(listed)])
            });
            let (mut st, rx) = state(cupsd.client());
            st.handle(Cmd::Add {
                wizard: 1,
                printer: lab(),
                default: false,
                test_page: false,
            });
            let posted: Vec<Msg> = rx.try_iter().collect();
            assert!(
                matches!(posted.as_slice(), [Msg::Added { result, .. }] if result.is_ok() == adds),
                "{listed}: {posted:?}"
            );
            assert_eq!(
                cupsd.requests().contains(&"add Lab".into()),
                adds,
                "{listed}"
            );
        }
    }

    #[test]
    fn changed_defaults_are_read_back_and_a_failed_read_leaves_the_sheet_as_it_is() {
        use crate::cups::tests::{FakeCupsd, ok, refused};
        use crate::ipp::Value;
        const GET_PRINTER_ATTRIBUTES: u16 = 0x000b;
        const MODIFY: u16 = 0x4003;
        for (taken, readable) in [(true, true), (true, false), (false, true)] {
            let cupsd = FakeCupsd::start(move |r| match r.status {
                GET_PRINTER_ATTRIBUTES if !readable => refused(0x0500),
                MODIFY if !taken => refused(0x0400),
                _ => ok(),
            });
            let (mut st, rx) = state(cupsd.client());
            st.handle(Cmd::Modify {
                printer: "Office".into(),
                change: Change {
                    defaults: vec![("print-quality-default".into(), Value::Enum(5))],
                    ..Change::default()
                },
            });
            let posted: Vec<Msg> = rx.try_iter().collect();
            match posted.as_slice() {
                [Msg::Modified { ok: true, .. }, Msg::Options(_, Ok(_))] if taken && readable => {}
                [Msg::Modified { ok: true, .. }] if !readable => {}
                [
                    Msg::Modified { ok: false, .. },
                    Msg::Options(_, Ok(_)),
                    Msg::Failed { .. },
                ] if !taken => {}
                other => panic!("taken {taken}, readable {readable}: {other:?}"),
            }
        }
    }

    #[test]
    fn an_add_left_unfinished_closes_the_wizard_and_says_what_may_be_left_and_what_was_skipped() {
        use crate::cups::tests::{FakeCupsd, ok, refused};
        use crate::pkhelper::fake::Fake;
        let left = "Lab was added, but the password prompt was closed before it was set up, so it \
                    may be shared, paused or not accepting documents.";
        let cases = [
            (false, false, String::new()),
            (
                true,
                false,
                " It was not set as the default printer.".into(),
            ),
            (false, true, " Its test page was not printed.".into()),
            (
                true,
                true,
                " It was not set as the default printer, and its test page was not printed.".into(),
            ),
        ];
        for (default, test_page, skipped) in cases {
            let cupsd = FakeCupsd::start(|r| match r.status {
                0x4003 => refused(0x0403),
                _ => ok(),
            });
            let (mut st, rx) = state(Client {
                helper: std::sync::Arc::new(Fake {
                    installed: true,
                    answer: Some(cups::Error::Dismissed),
                    answer_from: 1,
                    ..Fake::default()
                }),
                ..cupsd.client()
            });
            st.handle(Cmd::Add {
                wizard: 3,
                printer: lab(),
                default,
                test_page,
            });
            let posted: Vec<Msg> = rx.try_iter().collect();
            let [
                Msg::Added {
                    wizard: 3,
                    name,
                    result: Ok(()),
                },
                Msg::Failed { body, printer, .. },
            ] = posted.as_slice()
            else {
                panic!("the add then a box, got {posted:?}");
            };
            assert_eq!((name.as_str(), printer.as_deref()), ("Lab", Some("Lab")));
            assert_eq!(
                body,
                &format!("{left}{skipped}"),
                "default {default}, test page {test_page}"
            );
        }
    }

    #[test]
    fn deleting_the_default_passes_it_on_only_to_a_lone_printer_left() {
        let snap = |names: &[&str]| Snapshot {
            printers: (names.iter())
                .map(|n| cups::Printer {
                    name: (*n).into(),
                    ..Default::default()
                })
                .collect(),
            ..Snapshot::default()
        };
        assert_eq!(heir(&snap(&["PDF"]), "CUPS-PDF"), Some("PDF"));
        assert_eq!(
            heir(&snap(&["PDF", "Office"]), "CUPS-PDF"),
            None,
            "two left"
        );
        assert_eq!(heir(&snap(&[]), "CUPS-PDF"), None);
        assert_eq!(
            heir(&snap(&["CUPS-PDF"]), "CUPS-PDF"),
            None,
            "a read where the delete has not landed"
        );
    }

    #[test]
    fn a_refused_default_hand_off_gets_set_as_defaults_box_and_a_dismissed_one_none() {
        assert!(handoff_failed("PDF", &cups::Error::Dismissed).is_none());
        let Some(Msg::Failed { title, printer, .. }) =
            handoff_failed("PDF", &cups::Error::NotAuthorized)
        else {
            panic!("a refused hand-off is told");
        };
        assert_eq!(
            (title.as_str(), printer.as_deref()),
            ("Could not set the default printer", Some("PDF"))
        );
    }

    #[test]
    fn a_dismissed_prompt_has_no_message_box_and_a_refusal_has_one() {
        let delete = Cmd::Delete("Office".into());
        let about = printer(&delete, None);
        assert!(failed(&delete, about, &cups::Error::Dismissed).is_none());
        let Some(Msg::Failed {
            title,
            body,
            printer,
        }) = failed(&delete, about, &cups::Error::NotAuthorized)
        else {
            panic!("a refused password is told");
        };
        assert_eq!(title, "Could not delete the printer");
        assert_eq!(body, cups::Error::NotAuthorized.text());
        assert_eq!(printer.as_deref(), Some("Office"));
    }

    #[test]
    fn a_test_page_cupsd_refuses_is_told_as_a_print_refusal() {
        let test = Cmd::TestPage("Office".into());
        let Some(Msg::Failed { title, body, .. }) =
            failed(&test, Some("Office"), &cups::Error::Denied)
        else {
            panic!("a refused print is told");
        };
        assert_eq!(title, "Could not print a test page");
        assert_eq!(
            body,
            "You are not allowed to print on this printer. An administrator decides who may print on it."
        );
    }

    /// A worker talking to `client`, and what it posts.
    fn state(client: Client) -> (State, Receiver<Msg>) {
        let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
        let st = State {
            client,
            cmds: channel().0,
            poster,
            last: None,
            jobs: Jobs::default(),
            watching: false,
            listening: false,
            lease: None,
            drowned: None,
            network: None,
            pdfs: pdfout::Finder::default(),
            admin: false,
            refused: false,
            ask: Some(Instant::now()),
            prompts: None,
            unreachable: false,
            missed: false,
            socket_watched: false,
            cancels: Cancels::default(),
            drops: HashMap::new(),
        };
        (st, rx)
    }

    #[test]
    fn the_prompts_are_posted_when_they_change_and_cupsd_is_asked_once_a_start() {
        use crate::cups::tests::{FakeCupsd, ok, refused};
        use crate::pkhelper::fake::Fake;
        use std::sync::Arc;
        const GET_DEVICES: u16 = 0x400b;
        let cupsd = FakeCupsd::start(|r| match r.status {
            GET_DEVICES => refused(0x0403),
            _ => ok(),
        });
        let (mut st, rx) = state(cupsd.client());
        let posted = || -> Vec<cups::Prompts> {
            (rx.try_iter())
                .filter_map(|m| match m {
                    Msg::AdminPrompts(p) => Some(p),
                    _ => None,
                })
                .collect()
        };
        let asked = || (cupsd.requests().iter().filter(|r| *r == "0x400b")).count();
        st.refresh();
        assert_eq!(posted(), [cups::Prompts::default()], "no helper");
        st.refresh();
        assert_eq!((posted().len(), asked()), (0, 1), "nothing changed");

        let reads = cupsd.requests().len();
        st.client.helper = Arc::new(Fake::installed());
        assert!(!st.handle(Cmd::Services), "no read");
        let helper = cups::Prompts {
            any: true,
            set_default: true,
            cancel_all: false,
        };
        assert_eq!(posted(), [helper], "the helper came");
        st.client.helper = Arc::new(Fake::default());
        st.post_prompts();
        assert_eq!(posted(), [cups::Prompts::default()], "and went");
        assert_eq!(cupsd.requests().len(), reads, "an idle tick reads no cupsd");

        st.hear(&notifier::Signal {
            member: "ServerStarted".into(),
            hears_ours: true,
        });
        st.post_prompts();
        assert_eq!((posted().len(), asked()), (0, 1));
        st.refresh();
        assert_eq!((posted().len(), asked()), (0, 2), "a new cupsd is asked");

        let (mut admin, rx) = state(cupsd.client());
        admin.admin = true;
        admin.client.helper = Arc::new(Fake::installed());
        admin.refresh();
        assert!(
            (rx.try_iter())
                .any(|m| matches!(m, Msg::AdminPrompts(p) if p == cups::Prompts::default()))
        );
        assert_eq!(asked(), 2, "an administrator's prompts need no answer");
    }

    #[test]
    fn a_stalled_rights_check_holds_neither_the_list_nor_the_next_read() {
        use crate::cups::tests::{FakeCupsd, ok};
        const GET_DEVICES: u16 = 0x400b;
        let (release, held) = channel::<()>();
        let cupsd = FakeCupsd::start(move |r| {
            if r.status != GET_DEVICES {
                return Some(ok());
            }
            held.recv().ok();
            None
        });
        let asked = || (cupsd.requests().iter().filter(|r| *r == "0x400b")).count();
        let (mut st, rx) = state(cupsd.client());
        let read = std::thread::spawn(move || {
            st.refresh();
            st
        });
        let first = rx.recv_timeout(print::LIST_TIMEOUT / 2);
        assert!(
            matches!(&first, Ok(Msg::Snapshot(s)) if s.running),
            "the list comes while cupsd holds its answer, got {first:?}"
        );
        drop(release);
        let mut st = read.join().unwrap();
        assert_eq!(asked(), 1);
        st.refresh();
        assert_eq!(asked(), 1, "the next read does not wait for it again");
        st.ask = st.ask.map(|at| at - ASK_AGAIN);
        st.refresh();
        assert_eq!(asked(), 2, "a read a minute later asks");
    }

    /// The title and body of the one box that dropping `paths` on Laser gives.
    fn dropped(c: &Client, paths: &[PathBuf]) -> (String, Message) {
        let (poster, rx) = Poster::channel(repriseapp::Waker::noop());
        print_files(c, &poster, "Laser", paths, || false);
        let mut posted: Vec<Msg> = rx.try_iter().collect();
        match (posted.pop(), posted.as_slice()) {
            (Some(Msg::DropRefused { title, body }), []) => (title, body),
            other => panic!("one box tells it, got {other:?}"),
        }
    }

    #[test]
    fn a_fifo_among_dropped_files_is_named_in_one_box_and_the_rest_print() {
        use crate::cups::tests::{FakeCupsd, fifo, ok};
        let cupsd = FakeCupsd::start(|_| ok());
        let (dir, pipe) = fifo("drop");
        let file = dir.join("a.pdf");
        std::fs::write(&file, b"%PDF-1.4\n").unwrap();
        let (title, body) = dropped(&cupsd.client(), &[file, pipe]);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(cupsd.requests(), ["print a.pdf on Laser"]);
        assert_eq!(title, "Could not print drop");
        assert_eq!(
            body,
            "drop is not a regular file, and only files print.\na.pdf was sent to Laser."
        );
    }

    #[test]
    fn a_folder_a_device_or_a_missing_file_alone_posts_one_box_and_sends_nothing() {
        use crate::cups::tests::{FakeCupsd, ok};
        let cupsd = FakeCupsd::start(|_| ok());
        let dir = std::env::temp_dir();
        let missing = std::path::Path::new("/nonexistent/Report.txt");
        for path in [&*dir, std::path::Path::new("/dev/zero"), missing] {
            let (title, body) = dropped(&cupsd.client(), &[path.to_owned()]);
            assert_eq!(title, print::failed_title(path, 1), "{path:?}");
            assert!(!body.contains("was sent"), "{path:?}: {body}");
        }
        assert!(cupsd.requests().is_empty(), "cupsd is never asked");
    }

    #[test]
    fn every_dropped_file_cupsd_refuses_is_a_line_of_one_box() {
        use crate::cups::tests::{FakeCupsd, refused};
        let dir = tempfile::tempdir().unwrap();
        let paths = ["a.txt", "b.txt", "c.txt"].map(|n| dir.path().join(n));
        for p in &paths {
            std::fs::write(p, b"text\n").unwrap();
        }
        let not_found = FakeCupsd::start(|_| refused(0x0406));
        let (title, body) = dropped(&not_found.client(), &paths);
        assert_eq!(title, "Could not print 3 files");
        assert_eq!(body, "a.txt: Refused.\nb.txt: Refused.\nc.txt: Refused.");

        let forbidden = FakeCupsd::start(|_| refused(0x0403));
        let (_, body) = dropped(&forbidden.client(), &paths[..1]);
        assert_eq!(body, format!("a.txt: {}", tr!("cups-print-denied")));
    }

    #[test]
    fn a_drop_that_takes_long_holds_up_no_other_command_and_a_read_follows_it() {
        use crate::cups::tests::{FakeCupsd, ok};
        const PRINT_JOB: u16 = 0x0002;
        const LONG: Duration = Duration::from_secs(60);
        let (release, held) = channel::<()>();
        let slow = FakeCupsd::start(move |r| {
            if r.status == PRINT_JOB {
                held.recv().ok();
            }
            ok()
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"text\n").unwrap();
        let (mut st, _rx) = state(slow.client());
        let (cmds, asked) = channel();
        st.cmds = cmds;
        let read = st.handle(Cmd::PrintFiles {
            printer: "Laser".into(),
            paths: vec![path],
        });
        assert!(!read, "nothing to read before the drop is through");
        assert!(asked.try_recv().is_err());
        let quick = FakeCupsd::start(|_| ok());
        st.client = quick.client();
        st.handle(Cmd::Job {
            id: 7,
            op: JobOp::Cancel,
        });
        assert_eq!(quick.requests().len(), 1);
        drop(release);
        assert!(matches!(asked.recv_timeout(LONG), Ok(Cmd::Refresh)));
        assert_eq!(slow.requests(), ["print a.txt on Laser"]);
    }

    #[test]
    fn drops_on_a_printer_print_in_their_order_until_cancel_all_ends_them() {
        use crate::cups::tests::{FakeCupsd, ok, refused};
        use crate::ipp::{JOB, Value};
        const PRINT_JOB: u16 = 0x0002;
        const LONG: Duration = Duration::from_secs(60);
        let dir = tempfile::tempdir().unwrap();
        let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|n| dir.path().join(n));
        for p in [&a, &b, &c] {
            std::fs::write(p, b"text\n").unwrap();
        }
        let all = [
            "print a.txt on Laser",
            "print b.txt on Laser",
            "print c.txt on Laser",
        ];
        let ended = ["print a.txt on Laser", "0x0008"];
        for (cancelled, status, prints) in [
            ("Laser", 0, &ended[..]),
            ("Laser", 0x0400, &all[..]),
            ("Inkjet", 0, &all[..]),
        ] {
            let (release, held) = channel::<()>();
            let (sending, first) = channel();
            let slow = FakeCupsd::start(move |r| {
                if r.status == PRINT_JOB {
                    sending.send(()).ok();
                    held.recv().ok();
                }
                ok().add(JOB, "job-id", vec![Value::Int(5)])
            });
            let (mut st, _rx) = state(slow.client());
            let (cmds, through) = channel();
            st.cmds = cmds;
            for paths in [vec![a.clone(), b.clone()], vec![c.clone()]] {
                st.handle(Cmd::PrintFiles {
                    printer: "Laser".into(),
                    paths,
                });
            }
            first.recv_timeout(LONG).expect("a.txt is on its way");
            let quick = FakeCupsd::start(move |_| match status {
                0 => ok(),
                s => refused(s),
            });
            st.client = quick.client();
            st.handle(Cmd::CancelAll(cancelled.into()));
            drop(release);
            for _ in 0..2 {
                assert!(matches!(through.recv_timeout(LONG), Ok(Cmd::Refresh)));
            }
            assert_eq!(slow.requests(), prints, "{cancelled} 0x{status:04x}");
        }
    }

    #[test]
    fn another_account_s_document_without_the_helper_names_the_document() {
        let cancel = Cmd::Job {
            id: 7,
            op: JobOp::Cancel,
        };
        let Some(Msg::Failed { body, .. }) = failed(&cancel, None, &cups::Error::NeedsHelper)
        else {
            panic!("a refused cancel is told");
        };
        assert!(
            body.starts_with("You are not allowed to change this document."),
            "{body}"
        );
        assert!(
            body.ends_with("Ask an administrator to make the change for you."),
            "{body}"
        );
    }

    #[test]
    fn delete_s_check_without_the_helper_is_refused_as_delete() {
        let ask = Cmd::AskDelete("Office".into());
        let Some(Msg::Failed { title, printer, .. }) =
            failed(&ask, printer(&ask, None), &cups::Error::NeedsHelper)
        else {
            panic!("the refusal is told before the question");
        };
        assert_eq!(title, "Could not delete the printer");
        assert_eq!(printer.as_deref(), Some("Office"));
    }

    #[test]
    fn a_failed_job_request_names_the_job_s_printer() {
        let last = Snapshot {
            jobs: vec![Job {
                id: 7,
                printer: "Laser".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let cancel = |id| Cmd::Job {
            id,
            op: JobOp::Cancel,
        };
        assert_eq!(printer(&cancel(7), Some(&last)), Some("Laser"));
        assert_eq!(printer(&cancel(8), Some(&last)), None, "a job gone");
    }
}
