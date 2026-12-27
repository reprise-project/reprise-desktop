//! Connecting to a server: a mount on a thread of its own whose password requests and questions are
//! posted as [`Step`]s. A password kept in the Secret Service is tried before asking. The mount
//! itself is the caller's [`Start`], so only the program that connects links GIO.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reprisebus::secrets::Secrets;
use reprisekit::controls::netconnect::Remember;
use zeroize::Zeroizing;

use super::{Address, Problem, REQUEST};

/// Posts the requests and then [`Event::Done`]; fails with the system's words when it cannot start.
pub type Start =
    fn(uri: &str, post: Box<dyn Fn(Event) + Send>) -> Result<Arc<dyn Operation>, String>;

pub trait Operation: Send + Sync {
    /// Answers the open request; ignored when none is open.
    fn reply(&self, r: Reply);
    /// Turns down an open request and stops the mount: [`Event::Done`] still comes.
    fn cancel(&self);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub message: String,
    pub user: String,
    pub needs_user: bool,
    /// The server lets a guest in.
    pub guest: bool,
    /// False for a one-time code and the password of a proxy.
    pub keeps: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Password(Ask),
    Question {
        message: String,
        choices: Vec<String>,
    },
    /// The server stopped waiting for the open request's answer.
    Aborted,
    Done(Result<(), Failure>),
}

pub enum Reply {
    Login(Credentials),
    Guest,
    /// The index into the question's choices.
    Choice(usize),
    Abort,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// It was mounted before, which counts as mounted.
    Mounted,
    Cancelled,
    Known(Problem),
    /// The daemon's own words, in the session's language, where its code says nothing.
    Unsaid(String),
}

/// gvfs logs in anonymously first when asked to.
const GUEST_SCHEMES: &[&str] = &["smb", "ftp", "ftps", "dav", "davs"];
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    /// The server's own words.
    pub message: String,
    pub user: String,
    /// The user name may be changed; false when the address names the user.
    pub asks_user: bool,
    /// The box asks for a domain (SMB), offering this one.
    pub domain: Option<String>,
    /// The last answer was turned down.
    pub retry: bool,
    pub remember: Remember,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub message: String,
    pub choices: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failed {
    Cancelled,
    Error(Problem),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Login(Login),
    Question(Question),
    /// Mounted, with the address's FUSE folder; `None` for an SMB server, which has none.
    Done(Result<Option<PathBuf>, Failed>),
}

#[derive(Clone)]
pub struct Credentials {
    pub user: String,
    pub domain: String,
    pub password: Zeroizing<String>,
    pub remember: bool,
}

pub enum Answer {
    Login(Credentials),
    /// The index into [`Question::choices`].
    Choice(usize),
    Cancel,
}

/// A connection under way. Dropping it cancels it.
pub struct Connecting {
    to_talk: Sender<In>,
    slot: Arc<Mutex<Slot>>,
    /// Closed on cancel, which ends the keyring's unlock prompt for the stored password.
    stop: async_channel::Sender<()>,
}

/// The mount under way, and whether Cancel came. [`Talk::mount`] checks and starts under the
/// same lock `cancel` takes, so a Cancel while the keyring is asked starts nothing after it.
#[derive(Default)]
struct Slot {
    mounting: Option<Arc<dyn Operation>>,
    cancelled: bool,
}

enum In {
    Answer(Answer),
    Mount(Event),
}

impl Connecting {
    pub fn answer(&self, a: Answer) {
        let _ = self.to_talk.send(In::Answer(a));
    }

    pub fn cancel(&self) {
        let mut slot = reprisebus::mutex::lock(&self.slot);
        slot.cancelled = true;
        if let Some(m) = &slot.mounting {
            m.cancel();
        }
        drop(slot);
        self.stop.close();
        self.answer(Answer::Cancel);
    }
}

impl Drop for Connecting {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Posts each prompt and then the outcome. A Cancel after the mount went through unmounts it again.
pub fn connect(addr: Address, start: Start, post: impl FnMut(Step) + Send + 'static) -> Connecting {
    let (tx, rx) = std::sync::mpsc::channel();
    let slot = Arc::new(Mutex::new(Slot::default()));
    let (stop, stopped) = async_channel::bounded(1);
    let (held, to_talk) = (slot.clone(), tx.clone());
    reprisebus::thread::start("gio-mount", move || run(addr, start, post, rx, tx, held, stopped));
    Connecting { to_talk, slot, stop }
}

fn run(
    addr: Address,
    start: Start,
    mut post: impl FnMut(Step),
    rx: Receiver<In>,
    tx: Sender<In>,
    slot: Arc<Mutex<Slot>>,
    stopped: async_channel::Receiver<()>,
) {
    let secrets = Secrets::open();
    let stored = match (in_address(&addr), &secrets) {
        (Some(login), _) => vec![login],
        (None, Some(secrets)) => stored(secrets, &addr, async {
            let _ = stopped.recv().await;
        }),
        (None, None) => Vec::new(),
    };
    let guest =
        stored.is_empty() && addr.user.is_none() && GUEST_SCHEMES.contains(&addr.scheme.as_str());
    let mut talk = Talk {
        addr: &addr,
        stored,
        typed: None,
        request: None,
        asked: HashSet::new(),
        keyring: secrets.is_some(),
        guest,
        cancelled: false,
        made: false,
        undo: false,
    };
    let went_through = talk.mount(start, &mut post, &rx, tx, &slot);
    let mounted = went_through.is_ok();
    let outcome = talk.finish(went_through, &slot);
    let mounted = mounted && outcome != Err(Failed::Cancelled);
    post(Step::Done(outcome));
    if talk.undo
        && let Err(e) = super::unmount_uri(&addr.uri())
    {
        log::warn!("could not unmount {} after Cancel: {e:?}", addr.host);
    }
    // After the share opens: storing may wait on the keyring's unlock prompt, up to `PROMPT_WAIT`.
    // It ignores `stopped`, which dropping the finished `Connecting` closes.
    if mounted
        && let (Some(s), Some(k)) = (&secrets, talk.typed.as_ref().filter(|k| k.login.remember))
        && let Err(e) = remember(s, &addr, k)
    {
        log::warn!("could not remember the password for {}: {e}", addr.host);
    }
}

/// A login that is kept, or can be.
struct Kept {
    login: Credentials,
    /// The words of the request it answers; `None` for any.
    request: Option<String>,
}

struct Talk<'a> {
    addr: &'a Address,
    /// The address's password, else the Secret Service's for the server, each until it is tried.
    stored: Vec<Kept>,
    /// What the person typed last for a request whose answer can be kept.
    typed: Option<Kept>,
    /// The words of the request the person is answering, while its answer can be kept.
    request: Option<String>,
    /// The kinds of password requests so far, a guest login aside: `None` is a login, else the
    /// words of one whose answer is not kept, as for a one-time code.
    asked: HashSet<Option<String>>,
    /// A Secret Service is there.
    keyring: bool,
    /// A guest login is still to be tried, on the first request that allows one.
    guest: bool,
    /// Cancel came: every later request is turned down unseen.
    cancelled: bool,
    /// This connection made the mount, which was not there before.
    made: bool,
    /// The mount it made went through after Cancel, so it is to be unmounted.
    undo: bool,
}

/// The request the person is answering.
#[derive(Clone, Copy, PartialEq)]
enum Asking {
    Nothing,
    Login,
    Question,
}

impl Talk<'_> {
    fn mount(
        &mut self,
        start: Start,
        post: &mut impl FnMut(Step),
        rx: &Receiver<In>,
        tx: Sender<In>,
        slot: &Arc<Mutex<Slot>>,
    ) -> Result<(), Failed> {
        let mut held = reprisebus::mutex::lock(slot);
        if held.cancelled {
            return Err(Failed::Cancelled);
        }
        let mounting = start(
            &self.addr.uri(),
            Box::new(move |e| {
                let _ = tx.send(In::Mount(e));
            }),
        )
        .map_err(|e| Failed::Error(Problem::Other(e)))?;
        held.mounting = Some(mounting.clone());
        drop(held);
        let done = self.converse(post, rx, |r| mounting.reply(r));
        self.made = done.is_ok();
        let mut held = reprisebus::mutex::lock(slot);
        held.mounting = None;
        // Decided under the lock `cancel` takes: a Cancel after this leaves the outcome alone.
        if held.cancelled || self.cancelled {
            self.undo = self.made;
            return Err(Failed::Cancelled);
        }
        drop(held);
        outcome(done, || reach(self.addr))
    }

    /// A Cancel that came while the mounted folder was looked up unmounts it again, unless it was
    /// mounted before.
    fn finish(
        &mut self,
        went_through: Result<(), Failed>,
        slot: &Mutex<Slot>,
    ) -> Result<Option<PathBuf>, Failed> {
        went_through?;
        let server = self.addr.is_server();
        let folder = (!server).then(|| super::local_path(&self.addr.uri())).flatten();
        if reprisebus::mutex::lock(slot).cancelled {
            self.undo = self.made;
            return Err(Failed::Cancelled);
        }
        match folder {
            None if !server => Err(Failed::Error(Problem::NoFolder)),
            f => Ok(f),
        }
    }

    /// Answers the mount's requests, from the store, as a guest or from the person, until it
    /// is done.
    fn converse(
        &mut self,
        post: &mut impl FnMut(Step),
        rx: &Receiver<In>,
        mut reply: impl FnMut(Reply),
    ) -> Result<(), Failure> {
        let mut asking = Asking::Nothing;
        loop {
            let Ok(input) = rx.recv() else {
                return Err(Failure::Cancelled);
            };
            match input {
                In::Mount(Event::Password(_) | Event::Question { .. }) if self.cancelled => {
                    reply(Reply::Abort);
                }
                In::Mount(Event::Password(ask)) => {
                    asking = Asking::Nothing;
                    match self.credentials(ask, post) {
                        Some(r) => reply(r),
                        None => asking = Asking::Login,
                    }
                }
                In::Mount(Event::Question { message, choices }) => {
                    post(Step::Question(Question { message, choices }));
                    asking = Asking::Question;
                }
                In::Mount(Event::Aborted) => asking = Asking::Nothing,
                In::Mount(Event::Done(r)) => return r,
                In::Answer(Answer::Login(c)) if asking == Asking::Login => {
                    asking = Asking::Nothing;
                    if let request @ Some(_) = self.request.take() {
                        self.typed = Some(Kept { login: c.clone(), request });
                    }
                    reply(Reply::Login(c));
                }
                In::Answer(Answer::Choice(i)) if asking == Asking::Question => {
                    asking = Asking::Nothing;
                    reply(Reply::Choice(i));
                }
                In::Answer(Answer::Cancel) => {
                    asking = Asking::Nothing;
                    self.cancelled = true;
                    reply(Reply::Abort);
                }
                In::Answer(_) => {}
            }
        }
    }

    /// A guest login the first time, else the request's stored password once; None once the person
    /// is asked.
    fn credentials(&mut self, ask: Ask, post: &mut impl FnMut(Step)) -> Option<Reply> {
        if std::mem::take(&mut self.guest) && ask.guest {
            return Some(Reply::Guest);
        }
        // gvfs words a login anew after a wrong password for a user name that was typed.
        let retry = !self.asked.insert((!ask.keeps).then(|| ask.message.clone()));
        let answers = |k: &Kept| ask.keeps && k.request.as_ref().is_none_or(|r| *r == ask.message);
        if let Some(i) = self.stored.iter().position(answers) {
            return Some(Reply::Login(self.stored.remove(i).login));
        }
        self.request = ask.keeps.then(|| ask.message.clone());
        // What the person typed is offered again after a wrong password: gvfs would offer the
        // local account's name each time.
        let typed = self.typed.as_ref().map(|k| &k.login);
        let (domain, user) = self.addr.login().unwrap_or_default();
        let login = Login {
            message: ask.message,
            user: match (ask.needs_user, typed) {
                (true, Some(c)) => c.user.clone(),
                (true, None) => ask.user,
                (false, _) => user,
            },
            asks_user: ask.needs_user,
            domain: (self.addr.scheme == "smb").then(|| typed.map_or(domain, |c| c.domain.clone())),
            retry,
            remember: match (ask.keeps, self.keyring) {
                (false, _) => Remember::Never,
                (true, false) => Remember::NeedsKeyring,
                (true, true) => Remember::Offered,
            },
        };
        post(Step::Login(login));
        None
    }
}

/// A finished mount as Connect to Server tells it. An unsaid failure, which is every one gvfs's
/// SMB backend reports, is told by asking whether the server is `reach`able.
fn outcome(done: Result<(), Failure>, reach: impl FnOnce() -> Reach) -> Result<(), Failed> {
    let problem = match done {
        Ok(()) | Err(Failure::Mounted) => return Ok(()),
        Err(Failure::Cancelled) => return Err(Failed::Cancelled),
        Err(Failure::Known(p)) => p,
        Err(Failure::Unsaid(message)) => match reach() {
            Reach::Unknown => Problem::UnknownHost,
            Reach::Refused => Problem::Refused,
            Reach::Silent => Problem::NoAnswer,
            Reach::Unsure => Problem::Unclear,
            Reach::Open => Problem::Other(message),
        },
    };
    Err(Failed::Error(problem))
}

/// What a server's name and ports say about reaching it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// The name resolves to no address.
    Unknown,
    /// An SMB name the system doesn't resolve in time, which libsmbclient may still have found
    /// by NetBIOS.
    Unsure,
    /// Every address and port that answered turned the connection down.
    Refused,
    /// The resolver, or every address and port, did not answer in time.
    Silent,
    /// A port took the connection, or there is no port to try.
    Open,
}

/// How long the system's resolver gets, which a DNS server that never answers holds for 5 s a try.
const RESOLVE_WAIT: Duration = Duration::from_secs(2);
/// How long the connections, all tried at once, get to be taken.
const CONNECT_WAIT: Duration = Duration::from_secs(3);
/// The most address and port pairs tried.
const MOST_TRIED: usize = 8;

/// On its port, or else its scheme's usual ones, at any address its name resolves to.
fn reach(addr: &Address) -> Reach {
    let ports = match &addr.port {
        Some(p) => std::slice::from_ref(p),
        None => addr.usual_ports(),
    };
    let host = addr.host.trim_start_matches('[').trim_end_matches(']').to_string();
    let netbios = addr.scheme == "smb" && !host.contains(['.', ':']);
    let found = answers_within(RESOLVE_WAIT, move || addresses(&host));
    let ips = match found {
        Some(ips) if !ips.is_empty() => ips,
        _ if netbios => return Reach::Unsure,
        None => return Reach::Silent,
        Some(_) => return Reach::Unknown,
    };
    let targets = ips
        .iter()
        .flat_map(|&ip| ports.iter().map(move |&p| SocketAddr::new(ip, p)))
        .take(MOST_TRIED);
    connects(targets)
}

/// What the system resolves `host` to; empty when it cannot. Can block for longer than anyone waits.
pub(super) fn addresses(host: &str) -> Vec<IpAddr> {
    ((host, 0).to_socket_addrs()).map(|at| at.map(|a| a.ip()).collect()).unwrap_or_default()
}

/// The best of what connecting to each of `targets` at once says, within [`CONNECT_WAIT`].
fn connects(targets: impl Iterator<Item = SocketAddr>) -> Reach {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut tried = 0;
    for at in targets {
        let tx = tx.clone();
        let spawned = std::thread::Builder::new().name("reach".into()).spawn(move || {
            let r = TcpStream::connect_timeout(&at, CONNECT_WAIT);
            _ = tx.send(r.map(drop).map_err(|e| e.kind()));
        });
        tried += usize::from(spawned.is_ok());
    }
    drop(tx);
    if tried == 0 {
        return Reach::Open;
    }
    let deadline = Instant::now() + CONNECT_WAIT;
    let mut refused = false;
    for _ in 0..tried {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(())) => return Reach::Open,
            Ok(Err(ErrorKind::ConnectionRefused)) => refused = true,
            Ok(Err(_)) => {}
            Err(_) => break,
        }
    }
    match refused {
        true => Reach::Refused,
        false => Reach::Silent,
    }
}

/// None when `ask` takes longer than `wait`; its thread runs on until it returns.
fn answers_within<T: Send + 'static>(
    wait: Duration,
    ask: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    let asked =
        std::thread::Builder::new().name("resolve".into()).spawn(move || _ = tx.send(ask()));
    asked.ok().and_then(|_| rx.recv_timeout(wait).ok())
}

/// The password typed into the address, answered like one typed into the box.
fn in_address(addr: &Address) -> Option<Kept> {
    let (domain, user) = addr.login().unwrap_or_default();
    let password = addr.password.as_ref()?.0.clone();
    Some(Kept { login: Credentials { user, domain, password, remember: false }, request: None })
}

/// The newest login of each request. `stop` ends an unlock prompt.
fn stored(secrets: &Secrets, addr: &Address, stop: impl Future<Output = ()> + Send) -> Vec<Kept> {
    let attrs = addr.secret_attributes();
    let query: HashMap<&str, &str> = attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut stop = std::pin::pin!(stop);
    let mut all: Vec<Kept> = Vec::new();
    loop {
        let other = |kept: &HashMap<String, String>| {
            addr.takes_login(kept) && all.iter().all(|k| k.request.as_ref() != kept.get(REQUEST))
        };
        let Some(found) = secrets.lookup(&query, other, stop.as_mut()) else {
            return all;
        };
        let get = |k: &str| found.attributes.get(k).cloned().unwrap_or_default();
        let login = Credentials {
            user: get("user"),
            domain: get("domain"),
            password: found.secret,
            remember: false,
        };
        all.push(Kept { login, request: found.attributes.get(REQUEST).cloned() });
    }
}

fn remember(secrets: &Secrets, addr: &Address, kept: &Kept) -> Result<(), String> {
    let c = &kept.login;
    let mut attrs = addr.secret_attributes();
    if addr.scheme == "sftp" {
        attrs.extend(kept.request.clone().map(|r| (REQUEST, r)));
    }
    if !c.user.is_empty() {
        attrs.insert("user", c.user.clone());
    }
    if !c.domain.is_empty() {
        attrs.insert("domain", c.domain.clone());
    }
    let label = match c.user.as_str() {
        "" => format!("{}://{}/", addr.scheme, addr.host),
        user => format!("{}://{user}@{}/", addr.scheme, addr.host),
    };
    let attrs: HashMap<&str, &str> = attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    secrets.store(&label, &attrs, &c.password)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakesecrets;

    #[test]
    fn a_lookup_that_never_answers_gives_no_answer_at_its_deadline() {
        use std::time::{Duration, Instant};
        let (_hold, held) = std::sync::mpsc::channel::<()>();
        let started = Instant::now();
        let stuck = answers_within(Duration::from_millis(50), move || held.recv().is_ok());
        assert_eq!(stuck, None);
        assert!(started.elapsed() < reprisebus::testbus::CEILING / 2);
        assert_eq!(answers_within(Duration::from_secs(60), || true), Some(true));
    }

    #[test]
    fn a_server_reads_as_open_or_refused_by_its_port() {
        let listening = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listening.local_addr().unwrap().port();
        let at = |port: u16| Address::parse(&format!("smb://127.0.0.1:{port}/s")).unwrap();
        assert_eq!(reach(&at(port)), Reach::Open);
        drop(listening);
        assert_eq!(reach(&at(port)), Reach::Refused);
    }

    #[test]
    fn any_address_or_port_that_takes_the_connection_makes_the_server_open() {
        let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (open_at, closed_at) = (open.local_addr().unwrap(), closed.local_addr().unwrap());
        drop(closed);
        assert_eq!(connects([closed_at, open_at].into_iter()), Reach::Open);
        assert_eq!(connects([closed_at].into_iter()), Reach::Refused);
        assert_eq!(connects(std::iter::empty()), Reach::Open, "no port to try");
    }

    #[test]
    fn a_password_in_the_address_answers_the_first_prompt() {
        let addr = Address::parse("smb://WORK;alice:pw@nas/share").unwrap();
        let c = in_address(&addr).unwrap().login;
        let told = (c.domain.as_str(), c.user.as_str(), c.password.as_str());
        assert_eq!(told, ("WORK", "alice", "pw"));
        assert!(!c.remember);
        assert!(in_address(&Address::parse("smb://alice@nas/share").unwrap()).is_none());
    }

    #[test]
    fn a_cancel_while_the_keyring_is_asked_starts_no_mount() {
        let addr = Address::parse("smb://nas/share").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let connecting = Connecting {
            to_talk: tx.clone(),
            slot: Arc::new(Mutex::new(Slot::default())),
            stop: async_channel::bounded(1).0,
        };
        connecting.cancel();
        let mut talk = talk(&addr, None);
        let mut posted = Vec::new();
        let slot = connecting.slot.clone();
        let tried = talk.mount(mounts_at_once, &mut |s| posted.push(s), &rx, tx, &slot);
        assert_eq!(tried, Err(Failed::Cancelled));
        assert!(posted.is_empty());
        assert!(reprisebus::mutex::lock(&slot).mounting.is_none());
    }

    struct Quiet;

    impl Operation for Quiet {
        fn reply(&self, _: Reply) {}
        fn cancel(&self) {}
    }

    fn mounts_at_once(
        _: &str,
        post: Box<dyn Fn(Event) + Send>,
    ) -> Result<Arc<dyn Operation>, String> {
        post(Event::Done(Ok(())));
        Ok(Arc::new(Quiet))
    }

    #[test]
    fn a_mount_that_goes_through_before_its_outcome_is_posted_is_undone_on_cancel() {
        let addr = Address::parse("smb://nas/share").unwrap();
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(In::Answer(Answer::Cancel)).unwrap();
        let mut late = talk(&addr, None);
        let tried = late.mount(mounts_at_once, &mut |_| {}, &rx, tx, &slot);
        assert_eq!(tried, Err(Failed::Cancelled));
        assert!(late.undo, "the mount Cancel came too late for is unmounted");

        let server = Address::parse("smb://nas").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut early = talk(&server, None);
        let tried = early.mount(mounts_at_once, &mut |_| {}, &rx, tx, &slot);
        assert_eq!(tried, Ok(()));
        reprisebus::mutex::lock(&slot).cancelled = true;
        assert_eq!(early.finish(tried, &slot), Err(Failed::Cancelled));
        assert!(early.undo, "a Cancel while the folder is looked up unmounts too");

        let there = |_: &str, post: Box<dyn Fn(Event) + Send>| {
            post(Event::Done(Err(Failure::Mounted)));
            Ok(Arc::new(Quiet) as Arc<dyn Operation>)
        };
        let slot = Arc::new(Mutex::new(Slot::default()));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut again = talk(&server, None);
        let tried = again.mount(there, &mut |_| {}, &rx, tx, &slot);
        assert_eq!(tried, Ok(()));
        reprisebus::mutex::lock(&slot).cancelled = true;
        assert_eq!(again.finish(tried, &slot), Err(Failed::Cancelled));
        assert!(!again.undo, "it was connected before this connection");
    }

    /// A session with a Secret Service of these attributes, passwords and dates, and the service.
    fn keyring(
        bus: &reprisebus::testbus::Bus,
        logins: Vec<(HashMap<String, String>, &str, u64)>,
    ) -> (Secrets, fakesecrets::Fake) {
        let stored = logins.into_iter().map(|(attributes, secret, modified)| {
            let (label, secret) = (String::new(), secret.to_string());
            fakesecrets::Stored { label, attributes, secret, modified }
        });
        let state = fakesecrets::State::with(&stored.collect::<Vec<_>>(), false);
        let fake = fakesecrets::start(&bus.1, state);
        let secrets = zbus::block_on(async {
            Secrets::connect(reprisebus::testbus::connect(&bus.1).await).await
        });
        (secrets.unwrap(), fake)
    }

    fn kept(protocol: &str, server: &str, more: &[(&str, &str)]) -> HashMap<String, String> {
        let schema = ("xdg:schema", "org.gnome.keyring.NetworkPassword");
        let all = [schema, ("protocol", protocol), ("server", server)];
        (all.iter().chain(more)).map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_login_is_found_whatever_the_case_of_the_servers_name_but_for_its_port_alone() {
        let bus = reprisebus::testbus::bus_with_no_services();
        let on_port = |server: &str, port: &str| kept("smb", server, &[("port", port)]);
        let work = &[("domain", "WORK")];
        let logins = vec![
            (kept("smb", "box", &[]), "in small letters", 1),
            (kept("smb", "office", &[]), "saved first", 1),
            (kept("smb", "office", work), "saved last", 2),
            (on_port("nas", "1445"), "gvfs's of port 1445", 1),
            (kept("smb", "nas:1445", &[]), "of port 1445", 1),
            (on_port("pi", "445"), "with its own port", 1),
            (kept("smb", "pi", &[]), "without a port", 1),
        ];
        let (secrets, _fake) = keyring(&bus, logins);
        for (address, password) in [
            ("smb://BOX/photos", Some("in small letters")),
            ("smb://box/photos", Some("in small letters")),
            ("smb://other/photos", None),
            ("smb://office/photos", Some("saved last")),
            ("smb://nas/photos", None),
            ("smb://nas:1445/photos", Some("of port 1445")),
            ("smb://pi:445/photos", Some("without a port")),
        ] {
            let addr = Address::parse(address).unwrap();
            let found = stored(&secrets, &addr, std::future::pending());
            let found: Vec<&str> = found.iter().map(|k| k.login.password.as_str()).collect();
            assert_eq!(found, password.as_slice(), "{address}");
        }
    }

    #[test]
    fn a_login_saved_again_unchanged_goes_before_a_later_one_that_stays() {
        let bus = reprisebus::testbus::bus_with_no_services();
        let of = |user: &str| kept("smb", "nas", &[("user", user)]);
        let logins = vec![(of("ann"), "ann's", 1), (of("bob"), "bob's", 2)];
        let (secrets, fake) = keyring(&bus, logins);
        let addr = Address::parse("smb://nas/photos").unwrap();
        let next = || stored(&secrets, &addr, std::future::pending()).pop().map(|k| k.login.user);
        assert_eq!(next().as_deref(), Some("bob"));
        let ann = Credentials { domain: String::new(), ..creds("ann", "ann's") };
        let ann = Kept { login: ann, request: Some("Password for nas:".into()) };
        assert_eq!(remember(&secrets, &addr, &ann), Ok(()));
        assert_eq!(next().as_deref(), Some("ann"));
        let state = fake.state.lock();
        let left: Vec<&str> = state.items.values().map(|i| i.secret.as_str()).collect();
        assert_eq!(left, ["bob's", "ann's"]);
    }

    #[test]
    fn a_login_for_another_port_is_kept_where_gvfs_does_not_look_and_an_sftp_one_with_its_request()
    {
        let bus = reprisebus::testbus::bus_with_no_services();
        let (secrets, _fake) = keyring(&bus, Vec::new());
        let bob = || Kept { login: creds("bob", "pw"), request: Some("Password:".into()) };
        // What gvfs asks the keyring for before it asks here, for an address without a port.
        let gvfs = |protocol: &str| {
            let query = kept(protocol, "nas", &[]);
            let query = query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            secrets.lookup(&query, |_| true, std::future::pending()).is_some()
        };
        for (address, seen, request) in [
            ("smb://nas:1445/s", false, None),
            ("smb://nas/s", true, None),
            ("sftp://nas:2222/", false, Some("Password:")),
        ] {
            let addr = Address::parse(address).unwrap();
            assert_eq!(remember(&secrets, &addr, &bob()), Ok(()));
            assert_eq!(gvfs(&addr.scheme), seen, "{address}");
            let found = stored(&secrets, &addr, std::future::pending()).pop().unwrap();
            assert_eq!(found.login.password.as_str(), "pw");
            assert_eq!(found.request.as_deref(), request, "{address}");
        }
    }

    fn talk(addr: &Address, stored: Option<Credentials>) -> Talk<'_> {
        Talk {
            addr,
            guest: stored.is_none(),
            stored: stored.map(|login| Kept { login, request: None }).into_iter().collect(),
            typed: None,
            request: None,
            asked: HashSet::new(),
            keyring: true,
            cancelled: false,
            made: false,
            undo: false,
        }
    }

    fn creds(user: &str, password: &str) -> Credentials {
        Credentials {
            user: user.into(),
            domain: "WORKGROUP".into(),
            password: Zeroizing::new(password.into()),
            remember: false,
        }
    }

    fn ask(guest: bool) -> In {
        In::Mount(Event::Password(Ask {
            message: "Password required for share s on nas".into(),
            user: "alice".into(),
            needs_user: true,
            guest,
            keeps: true,
        }))
    }

    /// An SFTP request that shows `message`.
    fn sftp_ask(message: &str, keeps: bool) -> In {
        In::Mount(Event::Password(Ask {
            message: message.into(),
            user: "bob".into(),
            needs_user: false,
            guest: false,
            keeps,
        }))
    }

    fn cancelled() -> In {
        In::Mount(Event::Done(Err(Failure::Cancelled)))
    }

    /// What `converse` answered, by kind and user, and what it posted, for `inputs` queued in
    /// the order the mount and the person sent them.
    fn conversation(
        talk: &mut Talk,
        inputs: Vec<In>,
    ) -> (Result<(), Failure>, Vec<String>, Vec<Step>) {
        let (tx, rx) = std::sync::mpsc::channel();
        for i in inputs {
            tx.send(i).unwrap();
        }
        let (mut replies, mut posted) = (Vec::new(), Vec::new());
        let done = talk.converse(&mut |s| posted.push(s), &rx, |r| {
            replies.push(match r {
                Reply::Login(c) => format!("login {} {}", c.user, c.password.as_str()),
                Reply::Guest => "guest".into(),
                Reply::Choice(i) => format!("choice {i}"),
                Reply::Abort => "abort".into(),
            })
        });
        (done, replies, posted)
    }

    #[test]
    fn a_guest_is_tried_first_then_the_person_asked_until_cancel() {
        let addr = Address::parse("smb://nas/s").unwrap();
        let mut talk = talk(&addr, None);
        let (done, replies, posted) = conversation(
            &mut talk,
            vec![
                ask(true),
                ask(true),
                In::Answer(Answer::Login(creds("bob", "wrong"))),
                ask(true),
                In::Answer(Answer::Cancel),
                cancelled(),
            ],
        );
        assert_eq!(done, Err(Failure::Cancelled));
        assert_eq!(replies, ["guest", "login bob wrong", "abort"]);
        let logins: Vec<(bool, &str, Option<&str>)> = posted
            .iter()
            .map(|s| match s {
                Step::Login(l) => (l.retry, l.user.as_str(), l.domain.as_deref()),
                s => panic!("only logins: {s:?}"),
            })
            .collect();
        assert_eq!(
            logins,
            [(false, "alice", Some("")), (true, "bob", Some("WORKGROUP"))],
            "the guest try is no turned-down answer; the names typed are offered again"
        );
        assert_eq!(talk.typed.as_ref().map(|k| k.login.user.as_str()), Some("bob"));
    }

    #[test]
    fn after_cancel_every_request_is_turned_down_unseen() {
        let addr = Address::parse("smb://nas/s").unwrap();
        let mut talk = talk(&addr, Some(creds("alice", "kept")));
        let (done, replies, posted) = conversation(
            &mut talk,
            vec![
                In::Answer(Answer::Cancel),
                ask(true),
                In::Mount(Event::Question {
                    message: "Log in anyway?".into(),
                    choices: vec!["Yes".into(), "No".into()],
                }),
                cancelled(),
            ],
        );
        assert_eq!(done, Err(Failure::Cancelled));
        assert_eq!(replies, ["abort", "abort", "abort"], "no stored password, no guest");
        assert!(posted.is_empty());
    }

    #[test]
    fn a_stored_password_answers_the_first_request_unseen() {
        let addr = Address::parse("sftp://nas/").unwrap();
        let mut talk = talk(&addr, Some(creds("alice", "kept")));
        let (done, replies, posted) = conversation(
            &mut talk,
            vec![
                ask(false),
                ask(false),
                In::Answer(Answer::Login(creds("alice", "typed"))),
                In::Mount(Event::Done(Ok(()))),
            ],
        );
        assert_eq!(done, Ok(()));
        assert_eq!(replies, ["login alice kept", "login alice typed"]);
        assert!(
            matches!(&posted[..], [Step::Login(l)] if l.retry),
            "the stored password was turned down: {posted:?}"
        );
        assert!(talk.typed.is_some_and(|k| !k.login.remember));
    }

    #[test]
    fn a_kept_login_answers_only_its_own_request_and_a_one_time_code_is_no_login() {
        let (key, password) = ("Enter passphrase for the key:", "Enter password:");
        let code = "Enter verification code:";
        let addr = Address::parse("sftp://bob@nas/").unwrap();
        for (request, asks, sent) in [
            (Some(key), sftp_ask(key, true), true),
            (Some(key), sftp_ask(password, true), false),
            (Some(password), sftp_ask(password, true), true),
            (Some(password), sftp_ask(key, true), false),
            (None, sftp_ask(password, true), true),
            (None, sftp_ask(code, false), false),
        ] {
            let mut talk = talk(&addr, Some(creds("bob", "kept")));
            talk.stored[0].request = request.map(Into::into);
            let (_, replies, posted) = conversation(&mut talk, vec![asks, cancelled()]);
            assert_eq!((replies.len(), posted.len()), (sent.into(), (!sent).into()), "{request:?}");
        }
        let typed = |password| In::Answer(Answer::Login(creds("bob", password)));
        let mut talk = talk(&addr, None);
        let asked = vec![
            sftp_ask(key, true),
            typed("of the key"),
            sftp_ask(password, true),
            typed("of bob"),
            sftp_ask(code, false),
            typed("123456"),
            cancelled(),
        ];
        let (_, _, posted) = conversation(&mut talk, asked);
        let kept = talk.typed.unwrap();
        let kept = (kept.login.password.as_str(), kept.request.as_deref());
        assert_eq!(kept, ("of bob", Some(password)));
        assert!(matches!(&posted[2], Step::Login(l) if l.remember == Remember::Never));
    }

    #[test]
    fn each_request_is_answered_once_with_the_newest_login_kept_for_it() {
        let bus = reprisebus::testbus::bus_with_no_services();
        let (key, password) = ("Enter passphrase for the key:", "Enter password:");
        let of = |domain, request| {
            kept("sftp", "nas", &[("user", "bob"), ("domain", domain), (REQUEST, request)])
        };
        let logins = vec![
            (of("", key), "of the key", 1),
            (of("OLD", password), "older", 2),
            (of("", password), "of bob", 3),
        ];
        let (secrets, _fake) = keyring(&bus, logins);
        let addr = Address::parse("sftp://bob@nas/").unwrap();
        for (first, then, sent) in [
            (key, password, ["login bob of the key", "login bob of bob"]),
            (password, key, ["login bob of bob", "login bob of the key"]),
        ] {
            let mut talk = talk(&addr, None);
            talk.stored = stored(&secrets, &addr, std::future::pending());
            let asked = [first, then, then].map(|message| sftp_ask(message, true));
            let asked = asked.into_iter().chain([cancelled()]).collect();
            let (_, replies, posted) = conversation(&mut talk, asked);
            assert_eq!((&replies[..], posted.len()), (&sent.map(String::from)[..], 1), "{first}");
        }
    }

    #[test]
    fn a_login_or_a_code_asked_for_again_was_turned_down_and_one_after_the_other_was_not() {
        // gvfs's words for sftp://nas before and after a user name was typed.
        let (first, named) = ("Enter user and password for nas:", "Enter password for bob on nas:");
        let (code, proxy) = ("Enter verification code for bob on nas", "Enter proxy password:");
        let addr = Address::parse("sftp://nas/").unwrap();
        for asks in [
            &[(first, true, false), (named, true, true), (code, false, false), (code, false, true)]
                [..],
            &[(named, true, false), (code, false, false), (named, true, true)],
            &[(proxy, false, false), (named, true, false)],
        ] {
            let answer = || In::Answer(Answer::Login(creds("bob", "typed")));
            let asked =
                asks.iter().flat_map(|&(words, keeps, _)| [sftp_ask(words, keeps), answer()]);
            let asked = asked.chain([cancelled()]).collect();
            let (_, _, posted) = conversation(&mut talk(&addr, None), asked);
            let wrong = posted.iter().map(|s| matches!(s, Step::Login(l) if l.retry));
            let says: Vec<bool> = asks.iter().map(|ask| ask.2).collect();
            assert_eq!(wrong.collect::<Vec<_>>(), says, "{asks:?}");
        }
    }

    #[test]
    fn a_question_takes_the_chosen_answer_and_stale_answers_are_dropped() {
        let addr = Address::parse("sftp://nas/").unwrap();
        let mut talk = talk(&addr, None);
        let (done, replies, posted) = conversation(
            &mut talk,
            vec![
                In::Mount(Event::Question {
                    message: "The host key is not known.".into(),
                    choices: vec!["Log In Anyway".into(), "Cancel Login".into()],
                }),
                In::Answer(Answer::Login(creds("x", "y"))),
                In::Answer(Answer::Choice(0)),
                In::Answer(Answer::Choice(1)),
                ask(false),
                In::Mount(Event::Aborted),
                In::Answer(Answer::Login(creds("late", "pw"))),
                cancelled(),
            ],
        );
        assert_eq!(done, Err(Failure::Cancelled));
        assert_eq!(replies, ["choice 0"], "a login answers no question");
        assert!(matches!(
            &posted[..],
            [Step::Question(q), Step::Login(_)] if q.choices.len() == 2
        ));
    }

    #[test]
    fn an_unsaid_mount_failure_is_told_by_asking_for_the_server() {
        let problem = |p| Err(Failed::Error(p));
        let of = |f: Failure| outcome(Err(f), || panic!("the server is asked"));
        assert_eq!(of(Failure::Known(Problem::Denied)), problem(Problem::Denied));
        assert_eq!(of(Failure::Cancelled), Err(Failed::Cancelled));
        assert_eq!(of(Failure::Mounted), Ok(()));
        let told = |reach: Reach| outcome(Err(Failure::Unsaid("Fehler".into())), || reach);
        assert_eq!(told(Reach::Unknown), problem(Problem::UnknownHost));
        assert_eq!(told(Reach::Refused), problem(Problem::Refused));
        assert_eq!(
            told(Reach::Silent),
            problem(Problem::NoAnswer),
            "a resolver or server that does not answer in time: the server could not be reached"
        );
        assert_eq!(told(Reach::Unsure), problem(Problem::Unclear));
        assert_eq!(
            told(Reach::Open),
            problem(Problem::Other("Fehler".into())),
            "a server that takes the connection: the share or the negotiation, in gvfs's words"
        );
    }
}
