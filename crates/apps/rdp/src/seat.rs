//! Whether the session this server shows is on its seat: logind's `Active` of it, followed
//! through `PropertiesChanged`.

use crate::lock::served_session;
use crate::wayland;
use futures_util::{Stream, StreamExt};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use zbus::{Connection, OwnedObjectPath, OwnedVariant};

const LOGIN1: &str = "org.freedesktop.login1";
const DBUS: &str = "org.freedesktop.DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// How long [`Seat::read`] waits for logind's first answer.
const FIRST_READ: Duration = Duration::from_secs(2);
/// How long a seat follower that lost logind waits before it starts again.
const RETRY: Duration = Duration::from_secs(2);

/// Whether the session is away from its seat, as last read; None before the first read.
type Away = watch::Sender<Option<bool>>;

/// Whether the session this server shows is the active one on its seat.
#[derive(Clone)]
pub struct Seat(watch::Receiver<Option<bool>>);

impl Seat {
    /// Follows the session from a thread of its own, on a hand-over server once its display is
    /// found.
    pub fn follow() -> Seat {
        on_thread(follow_served)
    }

    /// True while the session is not on its seat, or while that is not read or cannot be.
    pub fn away(&self) -> bool {
        self.0.borrow().unwrap_or(true)
    }

    /// Waits up to [`FIRST_READ`] for the first read or its failure.
    pub async fn read(&self) {
        let mut away = self.0.clone();
        let first = away.wait_for(Option::is_some);
        if tokio::time::timeout(FIRST_READ, first).await.is_err() {
            log::warn!("whether the session is on its seat is not read yet; taking it as away");
        }
    }

    /// A seat that reads as `away` has it, with its sender.
    #[cfg(test)]
    pub fn reading(away: Option<bool>) -> (watch::Sender<Option<bool>>, Seat) {
        let (tx, rx) = watch::channel(away);
        (tx, Seat(rx))
    }
}

fn follow_served(away: &Away) {
    let until = Instant::now() + wayland::SESSION_READY_WAIT;
    while wayland::display_pending() && Instant::now() < until {
        std::thread::sleep(wayland::FOUND_POLL);
    }
    retrying(away, RETRY, |away| {
        let compositors = wayland::compositor_session().map_err(zbus::Error::Failure)?;
        zbus::block_on(async {
            let conn = Connection::system().await?;
            follow(&conn, compositors.as_deref(), away).await
        })
    });
}

/// Runs `follow` again `retry` after each end, counting the session as away until it reads.
fn retrying(away: &Away, retry: Duration, mut follow: impl FnMut(&Away) -> zbus::Result<()>) {
    let mut last = String::new();
    loop {
        let why = match follow(away) {
            Ok(()) => "logind's signals ended".to_string(),
            Err(e) => e.to_string(),
        };
        if why != last {
            log::warn!(
                "cannot tell whether the session is on its seat: {why}; trying again every {} s",
                retry.as_secs()
            );
        }
        last = why;
        set(away, true);
        std::thread::sleep(retry);
    }
}

/// The seat `follow` reads on a thread of its own.
fn on_thread(follow: impl FnOnce(&Away) + Send + 'static) -> Seat {
    let (away, seat) = watch::channel(None);
    let spawned = std::thread::Builder::new()
        .name("reprise-rdp-seat".into())
        .spawn(move || follow(&away));
    if let Err(e) = spawned {
        log::warn!("no seat thread: {e}");
    }
    Seat(seat)
}

async fn follow(conn: &Connection, compositors: Option<&str>, away: &Away) -> zbus::Result<()> {
    let session = served_session(conn, compositors).await?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(LOGIN1)
        .path(session.as_str())
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .build()?;
    let owner_rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(DBUS)
        .path("/org/freedesktop/DBus")
        .interface(DBUS)
        .member("NameOwnerChanged")
        .add_arg(LOGIN1)
        .build()?;
    // Subscribed here so a failed AddMatch ends the follow. A signal only prompts a read from
    // logind, so its sender needs no check.
    let changes = zbus::MessageStream::for_match_rule(rule, conn, None).await?;
    let owners = zbus::MessageStream::for_match_rule(owner_rule, conn, None).await?;
    let session = &session;
    let reads = futures_util::stream::once(std::future::ready(()))
        .chain(futures_util::stream::select(
            changes.map(drop),
            owners.map(drop),
        ))
        .then(move |()| active(conn, session));
    fold(away, reads).await;
    Ok(())
}

/// Sets `away` from each read of the session's `Active`, a failed read counting as away.
async fn fold(away: &Away, reads: impl Stream<Item = zbus::Result<bool>>) {
    let mut reads = std::pin::pin!(reads);
    while let Some(active) = reads.next().await {
        match active {
            Ok(active) => set(away, !active),
            Err(e) => {
                log::warn!("cannot tell whether the session is on its seat: {e}");
                set(away, true);
            }
        }
    }
}

fn set(seat: &Away, away: bool) {
    let was = seat.send_replace(Some(away));
    if was != Some(away) {
        match away {
            false => log::info!("the session is on its seat"),
            true => log::info!("the session is away from its seat; clients get lock mode"),
        }
    }
}

async fn active(conn: &Connection, session: &OwnedObjectPath) -> zbus::Result<bool> {
    let active: OwnedVariant = conn
        .call_method(
            Some(LOGIN1),
            session,
            Some(PROPERTIES),
            "Get",
            &("org.freedesktop.login1.Session", "Active"),
        )
        .await?
        .body()
        .deserialize()?;
    bool::try_from(active)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed() -> zbus::Result<bool> {
        Err(zbus::Error::Failure("logind went away".into()))
    }

    /// `away` after folding `reads` into a session first read as on its seat.
    fn folded(reads: Vec<zbus::Result<bool>>) -> bool {
        let (away, seat) = Seat::reading(Some(false));
        zbus::block_on(fold(&away, futures_util::stream::iter(reads)));
        seat.away()
    }

    #[test]
    fn a_failed_seat_read_keeps_following() {
        assert!(
            folded(vec![Ok(true), failed(), Ok(false)]),
            "on seat, then away"
        );
        assert!(
            !folded(vec![Ok(false), failed(), Ok(true)]),
            "away, then on seat"
        );
    }

    #[test]
    fn a_failed_seat_read_counts_as_away() {
        assert!(folded(vec![Ok(true), failed()]));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_or_missing_first_read_counts_as_away_and_ends_the_wait() {
        let started = tokio::time::Instant::now();
        let (away, failed_first) = Seat::reading(None);
        fold(&away, futures_util::stream::iter([failed()])).await;
        failed_first.read().await;
        assert!(failed_first.away(), "a failed first read");
        let (gone, never_read) = Seat::reading(None);
        drop(gone);
        never_read.read().await;
        assert!(never_read.away(), "a follower that is gone");
        assert_eq!(started.elapsed(), Duration::ZERO);
        let (_away, unread) = Seat::reading(None);
        unread.read().await;
        assert!(unread.away(), "no answer");
        assert_eq!(started.elapsed(), FIRST_READ);
    }

    #[tokio::test]
    async fn the_seat_is_the_compositors_session_not_the_one_logind_elected() {
        use crate::lock::fakelogind;
        let Some(bus) = reprisebus::testbus::bus() else {
            return;
        };
        let _logind = fakelogind::serve(bus.1.as_str());
        for (compositors, off_seat) in [(Some(fakelogind::SERVED), false), (None, true)] {
            let address = bus.1.clone();
            let seat = on_thread(move |away| {
                zbus::block_on(async {
                    let conn = reprisebus::testbus::connect(&address).await;
                    let _ = follow(&conn, compositors, away).await;
                });
            });
            seat.read().await;
            assert_eq!(
                seat.away(),
                off_seat,
                "the compositor's session: {compositors:?}"
            );
        }
    }

    #[test]
    fn a_seat_follower_that_ends_starts_again() {
        let mut runs = 0;
        let seat = on_thread(move |away| {
            retrying(away, Duration::ZERO, |away| {
                runs += 1;
                if runs == 1 {
                    return Err(zbus::Error::Failure("no system bus".into()));
                }
                zbus::block_on(fold(away, futures_util::stream::iter([Ok(true)])));
                loop {
                    std::thread::park();
                }
            })
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while seat.away() {
            assert!(
                std::time::Instant::now() < deadline,
                "the second run reads the session as on its seat"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
