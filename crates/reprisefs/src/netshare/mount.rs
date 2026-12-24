//! Connecting to a server: a mount on a thread of its own whose password requests and questions are
//! posted as [`Step`]s. A password kept in the Secret Service is tried before asking. The mount
//! itself is the caller's [`Start`], so only the program that connects links GIO.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reprisebus::secrets::Secrets;
use zeroize::Zeroizing;

use super::{Address, Problem};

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
    /// Ends the mount.
    Abort,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Cancelled,
    AlreadyMounted,
    HostNotFound,
    Refused,
    TimedOut,
    Unreachable,
    Denied,
    /// Nothing mounts the address's scheme: gvfs, or its backend for the scheme, is missing.
    NotSupported,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: Code,
    /// The daemon's own words, in the session's language.
    pub message: String,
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
    /// A Secret Service is there to remember the password.
    pub can_remember: bool,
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
    let spawned = std::thread::Builder::new()
        .name("gio-mount".into())
        .spawn(move || run(addr, start, post, rx, tx, held, stopped));
    if let Err(e) = spawned {
        log::warn!("could not start a gio mount thread: {e}");
    }
    Connecting {
        to_talk,
        slot,
        stop,
    }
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
    let stored = in_address(&addr).or_else(|| {
        let stop = async {
            let _ = stopped.recv().await;
        };
        secrets.as_ref().and_then(|s| stored(s, &addr, stop))
    });
    let guest =
        stored.is_none() && addr.user.is_none() && GUEST_SCHEMES.contains(&addr.scheme.as_str());
    let mut talk = Talk {
        addr: &addr,
        stored,
        typed: None,
        asked: 0,
        can_remember: secrets.is_some(),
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
        && let (Some(s), Some(c)) = (&secrets, talk.typed.as_ref().filter(|c| c.remember))
        && let Err(e) = remember(s, &addr, c)
    {
        log::warn!("could not remember the password for {}: {e}", addr.host);
    }
}

struct Talk<'a> {
    addr: &'a Address,
    /// The address's password, else the Secret Service's for the server, until it is tried.
    stored: Option<Credentials>,
    /// What the person typed last, or a stored login that is to be kept again.
    typed: Option<Credentials>,
    /// Password requests answered so far, a guest login aside.
    asked: usize,
    can_remember: bool,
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
        let folder = (!server)
            .then(|| super::local_path(&self.addr.uri()))
            .flatten();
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
                return Err(Failure {
                    code: Code::Cancelled,
                    message: String::new(),
                });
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
                    self.typed = Some(c.clone());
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

    /// A guest login the first time, else the stored password once; None once the person is asked.
    fn credentials(&mut self, ask: Ask, post: &mut impl FnMut(Step)) -> Option<Reply> {
        if std::mem::take(&mut self.guest) && ask.guest {
            return Some(Reply::Guest);
        }
        if let Some(s) = self.stored.take() {
            self.asked += 1;
            self.typed = s.remember.then(|| s.clone());
            return Some(Reply::Login(s));
        }
        // What the person typed is offered again after a wrong password: gvfs would offer the
        // local account's name each time.
        let typed = self.typed.as_ref();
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
            retry: self.asked > 0,
            can_remember: self.can_remember,
        };
        self.asked += 1;
        post(Step::Login(login));
        None
    }
}

/// A finished mount as Connect to Server tells it. A failure whose code doesn't say why, which
/// is every one gvfs's SMB backend reports, is told by asking whether the server is `reach`able.
fn outcome(done: Result<(), Failure>, reach: impl FnOnce() -> Reach) -> Result<(), Failed> {
    let Err(f) = done else {
        return Ok(());
    };
    let problem = match f.code {
        Code::AlreadyMounted => return Ok(()),
        Code::Cancelled => return Err(Failed::Cancelled),
        Code::HostNotFound => Problem::UnknownHost,
        Code::Refused => Problem::Refused,
        Code::TimedOut | Code::Unreachable => Problem::NoAnswer,
        Code::Denied => Problem::Denied,
        Code::NotSupported => Problem::NoGio,
        Code::Other => match reach() {
            Reach::Unknown => Problem::UnknownHost,
            Reach::Refused => Problem::Refused,
            Reach::Silent => Problem::NoAnswer,
            Reach::Open | Reach::Unsure => Problem::Other(f.message),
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
    let host = addr
        .host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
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
    ((host, 0).to_socket_addrs())
        .map(|at| at.map(|a| a.ip()).collect())
        .unwrap_or_default()
}

/// The best of what connecting to each of `targets` at once says, within [`CONNECT_WAIT`].
fn connects(targets: impl Iterator<Item = SocketAddr>) -> Reach {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut tried = 0;
    for at in targets {
        let tx = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("reach".into())
            .spawn(move || {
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
    let asked = std::thread::Builder::new()
        .name("resolve".into())
        .spawn(move || _ = tx.send(ask()));
    asked.ok().and_then(|_| rx.recv_timeout(wait).ok())
}

/// The password typed into the address, answered like one typed into the box.
fn in_address(addr: &Address) -> Option<Credentials> {
    let (domain, user) = addr.login().unwrap_or_default();
    Some(Credentials {
        user,
        domain,
        password: addr.password.as_ref()?.0.clone(),
        remember: false,
    })
}

/// `stop` ends an unlock prompt.
fn stored(
    secrets: &Secrets,
    addr: &Address,
    stop: impl Future<Output = ()> + Send,
) -> Option<Credentials> {
    let attrs = addr.secret_attributes();
    let query: HashMap<&str, &str> = attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // Earlier logins were kept under the server's name with its capitals.
    let mut capitals = query.clone();
    capitals.insert("server", &addr.host);
    let mut queries = vec![query, capitals];
    queries.dedup();
    let found = secrets.lookup(&queries, |kept| addr.takes_login(kept), stop)?;
    let get = |k: &str| found.attributes.get(k).cloned().unwrap_or_default();
    Some(Credentials {
        user: get("user"),
        domain: get("domain"),
        password: found.secret,
        // One kept with capitals is kept again in small letters, for the address of its shares.
        remember: found.attributes.get("server") != attrs.get("server"),
    })
}

fn remember(secrets: &Secrets, addr: &Address, c: &Credentials) -> Result<(), String> {
    let mut attrs = addr.secret_attributes();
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
    use zbus::{OwnedObjectPath, OwnedVariant};

    #[test]
    fn a_lookup_that_never_answers_gives_no_answer_at_its_deadline() {
        use std::time::{Duration, Instant};
        let (_hold, held) = std::sync::mpsc::channel::<()>();
        let started = Instant::now();
        let stuck = answers_within(Duration::from_millis(50), move || held.recv().is_ok());
        assert_eq!(stuck, None);
        assert!(started.elapsed() < Duration::from_secs(2));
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
        let c = in_address(&addr).unwrap();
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
        assert!(
            reprisebus::mutex::lock(&slot).mounting.is_none(),
            "no mount started"
        );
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
        assert!(
            early.undo,
            "a Cancel while the folder is looked up unmounts too"
        );

        let there = |_: &str, post: Box<dyn Fn(Event) + Send>| {
            post(Event::Done(Err(Failure {
                code: Code::AlreadyMounted,
                message: String::new(),
            })));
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

    #[derive(Clone)]
    struct Login {
        attributes: HashMap<String, String>,
        password: String,
        modified: u64,
    }

    /// A Secret Service with these items, None for a deleted one.
    #[derive(Clone)]
    struct Keyring(Arc<Mutex<Vec<Option<Login>>>>);

    const COLLECTION: &str = "/org/freedesktop/secrets/collection/login";

    fn item(i: usize) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!("/org/freedesktop/secrets/i{i}")).unwrap()
    }

    impl Keyring {
        fn logins(&self) -> Vec<(usize, Login)> {
            let kept = reprisebus::mutex::lock(&self.0);
            let kept = kept.iter().cloned().enumerate();
            kept.filter_map(|(i, l)| Some((i, l?))).collect()
        }
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Service")]
    impl Keyring {
        fn open_session(&self, _a: String, _i: OwnedVariant) -> (OwnedVariant, OwnedObjectPath) {
            (OwnedVariant::from(true), item(0))
        }

        fn search_items(
            &self,
            wanted: HashMap<String, String>,
        ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
            let has = |l: &Login| wanted.iter().all(|(k, v)| l.attributes.get(k) == Some(v));
            let found = self.logins().into_iter().filter(|(_, l)| has(l));
            (found.map(|(i, _)| item(i)).collect(), Vec::new())
        }

        fn read_alias(&self, _name: String) -> OwnedObjectPath {
            OwnedObjectPath::try_from(COLLECTION).unwrap()
        }

        fn get_secrets(
            &self,
            items: Vec<OwnedObjectPath>,
            session: OwnedObjectPath,
        ) -> HashMap<OwnedObjectPath, (OwnedObjectPath, Vec<u8>, Vec<u8>, String)> {
            let secret = |l: Login| {
                let password = l.password.into_bytes();
                (session.clone(), Vec::new(), password, "text/plain".into())
            };
            (self.logins().into_iter())
                .filter(|(i, _)| items.contains(&item(*i)))
                .map(|(i, l)| (item(i), secret(l)))
                .collect()
        }
    }

    struct Collection(Keyring);

    #[zbus::interface(name = "org.freedesktop.Secret.Collection")]
    impl Collection {
        /// Like gnome-keyring, leaves `Modified` of an item that gets the secret it has.
        fn create_item(
            &self,
            mut properties: HashMap<String, OwnedVariant>,
            secret: (OwnedObjectPath, Vec<u8>, Vec<u8>, String),
            replace: bool,
        ) -> (OwnedObjectPath, OwnedObjectPath) {
            let attributes = properties.remove("org.freedesktop.Secret.Item.Attributes");
            let made = Login {
                attributes: attributes.unwrap().try_into().unwrap(),
                password: String::from_utf8(secret.2).unwrap(),
                modified: u64::MAX,
            };
            let mut kept = reprisebus::mutex::lock(&self.0.0);
            let same =
                |l: &Option<Login>| (l.as_ref()).is_some_and(|l| l.attributes == made.attributes);
            let i = match kept.iter().position(same) {
                Some(i) if replace => i,
                _ => {
                    kept.push(None);
                    kept.len() - 1
                }
            };
            if (kept[i].as_ref()).is_none_or(|l| l.password != made.password) {
                kept[i] = Some(made);
            }
            (item(i), OwnedObjectPath::try_from("/").unwrap())
        }
    }

    struct Kept(Keyring, usize);

    impl Kept {
        fn login(&self) -> zbus::fdo::Result<Login> {
            let login = reprisebus::mutex::lock(&self.0.0).get(self.1).cloned();
            (login.flatten()).ok_or_else(|| zbus::fdo::Error::UnknownObject(String::new()))
        }
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Item")]
    impl Kept {
        #[zbus(property)]
        fn attributes(&self) -> zbus::fdo::Result<HashMap<String, String>> {
            Ok(self.login()?.attributes)
        }

        #[zbus(property)]
        fn modified(&self) -> zbus::fdo::Result<u64> {
            Ok(self.login()?.modified)
        }

        fn delete(&self) -> OwnedObjectPath {
            reprisebus::mutex::lock(&self.0.0)[self.1] = None;
            OwnedObjectPath::try_from("/").unwrap()
        }
    }

    /// A session with a [`Keyring`] of these attributes, passwords and dates, and its service.
    fn keyring(
        bus: &reprisebus::testbus::Bus,
        logins: Vec<(HashMap<String, String>, &str, u64)>,
    ) -> (Secrets, Keyring, zbus::Connection) {
        use reprisebus::testbus;
        let logins = logins.into_iter().map(|(attributes, password, modified)| {
            Some(Login {
                attributes,
                password: password.into(),
                modified,
            })
        });
        let keyring = Keyring(Arc::new(Mutex::new(logins.collect())));
        zbus::block_on(async {
            let service = testbus::connect(&bus.1).await;
            // One more, for an item made later.
            for i in 0..=keyring.logins().len() {
                testbus::serve(&service, item(i), Kept(keyring.clone(), i)).await;
            }
            testbus::serve(&service, COLLECTION, Collection(keyring.clone())).await;
            testbus::serve(&service, "/org/freedesktop/secrets", keyring.clone()).await;
            service
                .request_name("org.freedesktop.secrets")
                .await
                .unwrap();
            let secrets = Secrets::connect(testbus::connect(&bus.1).await).await;
            (secrets.unwrap(), keyring, service)
        })
    }

    fn kept(protocol: &str, server: &str, more: &[(&str, &str)]) -> HashMap<String, String> {
        let schema = ("xdg:schema", "org.gnome.keyring.NetworkPassword");
        let all = [schema, ("protocol", protocol), ("server", server)];
        (all.iter().chain(more))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_login_is_found_whatever_the_case_of_the_servers_name_but_for_its_port_alone() {
        let Some(bus) = reprisebus::testbus::bus_with_no_services() else {
            return;
        };
        let on_port = |server: &str, port: &str| kept("sftp", server, &[("port", port)]);
        let work = &[("domain", "WORK")];
        let logins = vec![
            (kept("smb", "DiskStation.local", &[]), "with capitals", 1),
            (kept("smb", "BOX", &[]), "with capitals", 1),
            (kept("smb", "box", &[]), "in small letters", 1),
            (kept("smb", "office", &[]), "saved first", 1),
            (kept("smb", "office", work), "saved last", 2),
            (on_port("nas", "2222"), "of port 2222", 1),
            (on_port("pi", "22"), "with its own port", 1),
            (kept("sftp", "pi", &[]), "without a port", 1),
        ];
        let (secrets, _, _service) = keyring(&bus, logins);
        for (address, password) in [
            ("smb://DiskStation.local/photos", Some("with capitals")),
            ("smb://BOX/photos", Some("in small letters")),
            ("smb://box/photos", Some("in small letters")),
            ("smb://other/photos", None),
            ("smb://office/photos", Some("saved last")),
            ("sftp://nas/", None),
            ("sftp://nas:2222/", Some("of port 2222")),
            ("sftp://pi:22/", Some("without a port")),
        ] {
            let addr = Address::parse(address).unwrap();
            let found = stored(&secrets, &addr, std::future::pending());
            let again = found.as_ref().is_some_and(|c| c.remember);
            assert_eq!(again, password == Some("with capitals"), "{address}");
            let found = found.map(|c| c.password.to_string());
            assert_eq!(found.as_deref(), password, "{address}");
        }
    }

    #[test]
    fn a_login_saved_again_unchanged_goes_before_a_later_one_that_stays() {
        let Some(bus) = reprisebus::testbus::bus_with_no_services() else {
            return;
        };
        let of = |user: &str| kept("smb", "nas", &[("user", user)]);
        let logins = vec![(of("ann"), "ann's", 1), (of("bob"), "bob's", 2)];
        let (secrets, keyring, _service) = keyring(&bus, logins);
        let addr = Address::parse("smb://nas/photos").unwrap();
        let next = || stored(&secrets, &addr, std::future::pending()).map(|c| c.user);
        assert_eq!(next().as_deref(), Some("bob"));
        let ann = Credentials {
            domain: String::new(),
            ..creds("ann", "ann's")
        };
        assert_eq!(remember(&secrets, &addr, &ann), Ok(()));
        assert_eq!(next().as_deref(), Some("ann"));
        let left = keyring.logins().into_iter().map(|(_, l)| l.password);
        assert_eq!(left.collect::<Vec<_>>(), ["bob's", "ann's"]);
    }

    fn talk(addr: &Address, stored: Option<Credentials>) -> Talk<'_> {
        Talk {
            addr,
            guest: stored.is_none(),
            stored,
            typed: None,
            asked: 0,
            can_remember: true,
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
        }))
    }

    fn done(code: Code) -> In {
        In::Mount(Event::Done(Err(Failure {
            code,
            message: String::new(),
        })))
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
                done(Code::Cancelled),
            ],
        );
        assert_eq!(done.unwrap_err().code, Code::Cancelled);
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
        assert_eq!(talk.typed.as_ref().map(|c| c.user.as_str()), Some("bob"));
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
                done(Code::Cancelled),
            ],
        );
        assert_eq!(done.unwrap_err().code, Code::Cancelled);
        assert_eq!(
            replies,
            ["abort", "abort", "abort"],
            "no stored password, no guest"
        );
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
        assert!(talk.typed.is_some_and(|c| !c.remember));

        let kept_again = Credentials {
            remember: true,
            ..creds("alice", "kept")
        };
        let mut talk = self::talk(&addr, Some(kept_again));
        let inputs = vec![ask(false), In::Mount(Event::Done(Ok(())))];
        assert_eq!(conversation(&mut talk, inputs).0, Ok(()));
        assert!(talk.typed.is_some_and(|c| c.remember));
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
                done(Code::Cancelled),
            ],
        );
        assert_eq!(done.unwrap_err().code, Code::Cancelled);
        assert_eq!(replies, ["choice 0"], "a login answers no question");
        assert!(matches!(
            &posted[..],
            [Step::Question(q), Step::Login(_)] if q.choices.len() == 2
        ));
    }

    #[test]
    fn mount_failures_read_as_the_common_problems_by_code() {
        let failed = |code: Code| {
            outcome(
                Err(Failure {
                    code,
                    message: "Fehler".into(),
                }),
                || Reach::Open,
            )
        };
        let problem = |p| Err(Failed::Error(p));
        assert_eq!(failed(Code::HostNotFound), problem(Problem::UnknownHost));
        assert_eq!(failed(Code::Refused), problem(Problem::Refused));
        assert_eq!(failed(Code::TimedOut), problem(Problem::NoAnswer));
        assert_eq!(failed(Code::Unreachable), problem(Problem::NoAnswer));
        assert_eq!(failed(Code::Denied), problem(Problem::Denied));
        assert_eq!(failed(Code::Cancelled), Err(Failed::Cancelled));
        assert_eq!(failed(Code::AlreadyMounted), Ok(()));
        assert_eq!(failed(Code::NotSupported), problem(Problem::NoGio));
        assert_eq!(
            failed(Code::Other),
            problem(Problem::Other("Fehler".into()))
        );
        let told = |reach: Reach| {
            outcome(
                Err(Failure {
                    code: Code::Other,
                    message: "Fehler".into(),
                }),
                || reach,
            )
        };
        assert_eq!(told(Reach::Unknown), problem(Problem::UnknownHost));
        assert_eq!(told(Reach::Refused), problem(Problem::Refused));
        assert_eq!(
            told(Reach::Silent),
            problem(Problem::NoAnswer),
            "a resolver or server that does not answer in time: the server could not be reached"
        );
        assert_eq!(
            told(Reach::Unsure),
            problem(Problem::Other("Fehler".into()))
        );
        assert_eq!(
            told(Reach::Open),
            problem(Problem::Other("Fehler".into())),
            "a server that takes the connection: the share or the negotiation, in gvfs's words"
        );
    }
}
