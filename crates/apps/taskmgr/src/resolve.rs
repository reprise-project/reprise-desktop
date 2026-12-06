//! Host names for the Networking page's Remote Host column, by reverse DNS. One thread looks up
//! the addresses asked, through a bounded queue, off the event loop and the sampler, and wakes
//! the loop once a burst of answers is in. An answer, a failed lookup too, is kept for a while;
//! loopback, link-local, multicast and broadcast addresses are never looked up, and nothing
//! asked is looked up once the column stops showing.

use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::time::{Duration, Instant};

/// How long a found name is kept before it is looked up again.
const FOUND_TTL: Duration = Duration::from_secs(600);
/// How long an address with no name waits before it is looked up again.
const FAILED_TTL: Duration = Duration::from_secs(120);
/// Addresses waiting for the thread; one asked past it is asked again at the next reading.
const QUEUE: usize = 64;
/// The most answers kept; past it the stale ones go, then those going stale first.
const KEEP: usize = 1024;
/// Within a long burst of answers, the loop is woken at most this often.
const WAKE_EVERY: Duration = Duration::from_millis(500);

type Answer = (IpAddr, Option<String>);

pub struct Hosts {
    /// Each address's name (None where it has none) and when it goes stale.
    known: HashMap<IpAddr, (Option<String>, Instant)>,
    /// Addresses sent to the thread and not answered yet.
    asked: HashSet<IpAddr>,
    queue: Option<SyncSender<(u64, IpAddr)>>,
    /// Bumped by [`Hosts::stop`]; the thread skips addresses asked before it.
    round: Arc<AtomicU64>,
    answers: (Sender<Answer>, Receiver<Answer>),
    lookup: fn(IpAddr) -> Option<String>,
    /// Runs once a burst of answers is posted.
    pub wake: Option<repriseapp::Waker>,
}

impl Hosts {
    pub fn new(lookup: fn(IpAddr) -> Option<String>) -> Hosts {
        Hosts {
            known: HashMap::new(),
            asked: HashSet::new(),
            queue: None,
            round: Arc::new(AtomicU64::new(0)),
            answers: channel(),
            lookup,
            wake: None,
        }
    }

    /// The name `ip` was last found by, asking the thread for it when it is new or stale.
    pub fn name(&mut self, ip: IpAddr, now: Instant) -> Option<&str> {
        let ip = ip.to_canonical();
        if !looked_up(ip) {
            return None;
        }
        let stale = self.known.get(&ip).is_none_or(|&(_, until)| now >= until);
        if stale && !self.asked.contains(&ip) {
            self.ask(ip);
        }
        self.known.get(&ip)?.0.as_deref()
    }

    /// Drops the addresses asked and not looked up yet, as the column stops showing.
    pub fn stop(&mut self) {
        if !self.asked.is_empty() {
            self.round.fetch_add(1, Ordering::Relaxed);
            self.asked.clear();
        }
    }

    fn ask(&mut self, ip: IpAddr) {
        let queue = self.queue.get_or_insert_with(|| {
            let (tx, rx) = sync_channel(QUEUE);
            let out = self.answers.0.clone();
            let (lookup, round) = (self.lookup, self.round.clone());
            let wake = self.wake.clone();
            std::thread::spawn(move || resolver(&rx, &out, lookup, &round, wake));
            tx
        });
        match queue.try_send((self.round.load(Ordering::Relaxed), ip)) {
            Ok(()) => {
                self.asked.insert(ip);
            }
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => self.queue = None,
        }
    }

    /// Keeps `name` for `ip` as if the thread had just answered.
    #[cfg(test)]
    pub fn know(&mut self, ip: IpAddr, name: &str, now: Instant) {
        self.known.insert(ip, (Some(name.into()), now + FOUND_TTL));
    }

    /// Takes the answers the thread posted; true when any came. Past [`KEEP`] the names going
    /// stale first are dropped, never one just answered, which would be asked again at once.
    pub fn take(&mut self, now: Instant) -> bool {
        let mut fresh = HashSet::new();
        for (ip, name) in self.answers.1.try_iter() {
            self.asked.remove(&ip);
            fresh.insert(ip);
            let ttl = if name.is_some() {
                FOUND_TTL
            } else {
                FAILED_TTL
            };
            self.known.insert(ip, (name, now + ttl));
        }
        if self.known.len() > KEEP {
            self.known.retain(|_, &mut (_, until)| now < until);
            let mut untils: Vec<Instant> = (self.known.iter())
                .filter(|(ip, _)| !fresh.contains(*ip))
                .map(|(_, &(_, u))| u)
                .collect();
            let over = self.known.len().saturating_sub(KEEP).min(untils.len());
            if over > 0 {
                let (_, &mut cut, _) = untils.select_nth_unstable(over - 1);
                (self.known).retain(|ip, &mut (_, until)| until > cut || fresh.contains(ip));
            }
        }
        !fresh.is_empty()
    }
}

/// The lookup thread: answers each address asked in the current round, waking the loop when
/// the queue runs dry, and every [`WAKE_EVERY`] through a long burst.
fn resolver(
    rx: &Receiver<(u64, IpAddr)>,
    out: &Sender<Answer>,
    lookup: fn(IpAddr) -> Option<String>,
    round: &AtomicU64,
    wake: Option<repriseapp::Waker>,
) {
    let mut posted = false;
    let mut woke = Instant::now();
    let mut next = rx.recv().ok();
    while let Some((r, ip)) = next {
        if r == round.load(Ordering::Relaxed) {
            if out.send((ip, lookup(ip))).is_err() {
                return;
            }
            posted = true;
        }
        next = rx.try_recv().ok();
        if posted && (next.is_none() || woke.elapsed() >= WAKE_EVERY) {
            if let Some(w) = &wake {
                w.wake();
            }
            (posted, woke) = (false, Instant::now());
        }
        if next.is_none() {
            next = rx.recv().ok();
        }
    }
}

/// Whether `ip` is worth a lookup: not loopback, link-local, multicast, broadcast or
/// unspecified.
fn looked_up(ip: IpAddr) -> bool {
    let local = match ip {
        IpAddr::V4(a) => a.is_link_local() || a.is_broadcast(),
        IpAddr::V6(a) => a.is_unicast_link_local(),
    };
    !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || local)
}

/// `ip`'s name by reverse DNS through the system resolver; None where it has none.
pub fn reverse(ip: IpAddr) -> Option<String> {
    // SAFETY: an all-zero sockaddr_storage is a valid, empty address.
    let mut sa: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let len = match ip {
        IpAddr::V4(a) => {
            // SAFETY: sockaddr_storage is large and aligned enough for any sockaddr.
            let sin = unsafe { &mut *(&raw mut sa).cast::<libc::sockaddr_in>() };
            sin.sin_family = libc::AF_INET as libc::sa_family_t;
            sin.sin_addr.s_addr = u32::from_ne_bytes(a.octets());
            std::mem::size_of::<libc::sockaddr_in>()
        }
        IpAddr::V6(a) => {
            // SAFETY: as above.
            let sin6 = unsafe { &mut *(&raw mut sa).cast::<libc::sockaddr_in6>() };
            sin6.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            sin6.sin6_addr.s6_addr = a.octets();
            std::mem::size_of::<libc::sockaddr_in6>()
        }
    };
    let mut host = [0 as libc::c_char; 1025];
    // SAFETY: sa holds a `len`-byte address; host is writable for its whole length, which
    // getnameinfo NUL-terminates within on success.
    let rc = unsafe {
        libc::getnameinfo(
            (&raw const sa).cast(),
            len as libc::socklen_t,
            host.as_mut_ptr(),
            host.len() as libc::socklen_t,
            std::ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: on success host holds a NUL-terminated string.
    let name = unsafe { CStr::from_ptr(host.as_ptr()) };
    Some(name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(ip: IpAddr) -> Option<String> {
        match ip.to_string().as_str() {
            "198.51.100.7" => Some("cdn.example.net".into()),
            _ => None,
        }
    }

    /// Takes the thread's next answer.
    fn answered(h: &mut Hosts, now: Instant) {
        let got = h.answers.1.recv_timeout(Duration::from_secs(5)).unwrap();
        h.answers.0.send(got).unwrap();
        assert!(h.take(now));
    }

    #[test]
    fn an_address_is_named_once_the_thread_answers_and_asked_again_once_stale() {
        let mut h = Hosts::new(named);
        let t0 = Instant::now();
        let ip: IpAddr = "198.51.100.7".parse().unwrap();
        assert_eq!(h.name(ip, t0), None, "asked, not answered yet");
        assert_eq!(h.name(ip, t0), None);
        answered(&mut h, t0);
        assert_eq!(h.name(ip, t0), Some("cdn.example.net"));
        assert!(h.asked.is_empty(), "a fresh answer asks nothing");
        assert_eq!(
            h.name(ip, t0 + FOUND_TTL),
            Some("cdn.example.net"),
            "a stale name shows while it is looked up again"
        );
        assert!(h.asked.contains(&ip));
    }

    #[test]
    fn a_failed_lookup_is_kept_for_a_shorter_while() {
        let mut h = Hosts::new(named);
        let t0 = Instant::now();
        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        h.name(ip, t0);
        answered(&mut h, t0);
        assert_eq!(h.name(ip, t0 + Duration::from_secs(1)), None);
        assert!(h.asked.is_empty(), "the failure is kept");
        h.name(ip, t0 + FAILED_TTL);
        assert!(h.asked.contains(&ip), "and asked again after a while");
    }

    #[test]
    fn loopback_link_local_and_unspecified_addresses_are_not_looked_up() {
        let mut h = Hosts::new(|_| panic!("no lookup"));
        let now = Instant::now();
        for a in [
            "127.0.0.1",
            "::1",
            "169.254.3.4",
            "fe80::1",
            "0.0.0.0",
            "::ffff:127.0.0.1",
            "224.0.0.251",
            "ff02::fb",
            "255.255.255.255",
        ] {
            assert_eq!(h.name(a.parse().unwrap(), now), None, "{a}");
        }
        assert!(h.queue.is_none(), "no thread started");
    }

    #[test]
    fn addresses_asked_before_the_column_hid_are_not_looked_up() {
        let mut h = Hosts::new(|_| panic!("no lookup after stop"));
        let (tx, rx) = sync_channel(QUEUE);
        h.queue = Some(tx);
        let ip: IpAddr = "198.51.100.7".parse().unwrap();
        h.name(ip, Instant::now());
        h.stop();
        assert!(h.asked.is_empty(), "asked again once the column shows");
        h.queue = None;
        resolver(&rx, &h.answers.0, h.lookup, &h.round, None);
        assert!(!h.take(Instant::now()), "nothing answered");
    }

    #[test]
    fn past_the_cap_the_answers_going_stale_first_are_dropped_but_not_one_just_given() {
        let mut h = Hosts::new(named);
        let t0 = Instant::now();
        for i in 0..KEEP as u32 + 10 {
            let ip = IpAddr::from((0x0a00_0000 + i).to_be_bytes());
            let until = t0 + FAILED_TTL + Duration::from_secs(u64::from(i) + 1);
            h.known.insert(ip, (None, until));
        }
        let failed: IpAddr = "10.255.0.1".parse().unwrap();
        h.answers.0.send((failed, None)).unwrap();
        assert!(h.take(t0));
        assert_eq!(h.known.len(), KEEP);
        assert!(
            h.known.contains_key(&failed),
            "a failed lookup just answered stays, though it goes stale first"
        );
        let first: IpAddr = "10.0.0.0".parse().unwrap();
        assert!(
            !h.known.contains_key(&first),
            "the earliest to go stale went"
        );
    }

    #[test]
    fn a_full_queue_asks_again_later() {
        let mut h = Hosts::new(named);
        let (tx, _rx) = sync_channel(0);
        h.queue = Some(tx);
        let ip: IpAddr = "198.51.100.7".parse().unwrap();
        h.name(ip, Instant::now());
        assert!(
            !h.asked.contains(&ip),
            "the address is left to the next reading"
        );
    }
}
