//! Whether the session this server shows is on its seat: logind's `Active` of it, followed
//! through `PropertiesChanged`.

use crate::lock::served_session;
use crate::wayland;
use futures_util::StreamExt;
use reprisebus::{On, PROPERTIES};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use zbus::{Connection, OwnedObjectPath, OwnedVariant};

const LOGIN1: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";
/// How long [`Seat::read`] waits for logind's first answer.
const FIRST_READ: Duration = Duration::from_secs(2);
/// How long a seat follower that lost logind waits before it starts again.
const RETRY: Duration = Duration::from_secs(2);

/// Where the session is, as last read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Unread,
    Seat,
    Away,
    /// logind gives no answer, as while it restarts.
    Unknown,
}

/// Whether the session this server shows is the active one on its seat.
#[derive(Clone)]
pub struct Seat(watch::Receiver<At>);

impl Seat {
    /// Follows the session on the current `LocalSet`, on a hand-over server once its display is
    /// found.
    pub fn follow() -> Seat {
        let (at, seat) = watch::channel(At::Unread);
        tokio::task::spawn_local(async move { follow_served(&at).await });
        Seat(seat)
    }

    /// True while the session is not on its seat, or while that is not read or cannot be.
    pub fn away(&self) -> bool {
        *self.0.borrow() != At::Seat
    }

    /// Until logind says that another session took the seat; a seat not read ends no wait.
    pub async fn lost(&self) {
        if self.0.clone().wait_for(|at| *at == At::Away).await.is_err() {
            std::future::pending().await
        }
    }

    /// Waits up to [`FIRST_READ`] for the first read or its failure.
    pub async fn read(&self) {
        let mut at = self.0.clone();
        let first = at.wait_for(|at| *at != At::Unread);
        if tokio::time::timeout(FIRST_READ, first).await.is_err() {
            log::warn!("whether the session is on its seat is not read yet; taking it as away");
        }
    }

    #[cfg(test)]
    pub fn reading(at: At) -> (watch::Sender<At>, Seat) {
        let (tx, rx) = watch::channel(at);
        (tx, Seat(rx))
    }
}

async fn follow_served(at: &watch::Sender<At>) {
    let until = Instant::now() + wayland::SESSION_READY_WAIT;
    while wayland::display_pending() && Instant::now() < until {
        tokio::time::sleep(wayland::FOUND_POLL).await;
    }
    let follow = async || {
        let compositors = wayland::compositor_session().map_err(zbus::Error::Failure)?;
        follow(&Connection::system().await?, compositors.as_deref(), at).await
    };
    retrying(at, follow).await;
}

/// Runs `follow` again [`RETRY`] after each end.
async fn retrying(at: &watch::Sender<At>, mut follow: impl AsyncFnMut() -> zbus::Result<()>) {
    let mut last = String::new();
    loop {
        let why = match follow().await {
            Ok(()) => "logind's signals ended".to_string(),
            Err(e) => e.to_string(),
        };
        if why != last {
            log::warn!(
                "cannot tell whether the session is on its seat: {why}; trying again every {} s",
                RETRY.as_secs()
            );
        }
        last = why;
        set(at, At::Unknown);
        tokio::time::sleep(RETRY).await;
    }
}

async fn follow(
    conn: &Connection,
    compositors: Option<&str>,
    at: &watch::Sender<At>,
) -> zbus::Result<()> {
    let session = served_session(conn, compositors).await?;
    let on = On::changed(session.as_str(), SESSION);
    let mut signals = reprisebus::required_signals(conn, LOGIN1, &[on]).await?;
    loop {
        tell(at, active(conn, &session).await);
        if signals.next().await.is_none() {
            return Ok(());
        }
    }
}

fn tell(seat: &watch::Sender<At>, active: zbus::Result<bool>) {
    let at = match active {
        Ok(true) => At::Seat,
        Ok(false) => At::Away,
        Err(e) => {
            log::warn!("cannot tell whether the session is on its seat: {e}");
            At::Unknown
        }
    };
    set(seat, at);
}

fn set(seat: &watch::Sender<At>, at: At) {
    if seat.send_replace(at) != at {
        match at {
            At::Seat => log::info!("the session is on its seat"),
            At::Away => log::info!("the session is away from its seat; clients get lock mode"),
            At::Unread | At::Unknown => {}
        }
    }
}

async fn active(conn: &Connection, session: &OwnedObjectPath) -> zbus::Result<bool> {
    let active: OwnedVariant = conn
        .call_method(Some(LOGIN1), session, Some(PROPERTIES), "Get", &(SESSION, "Active"))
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

    #[test]
    fn a_failed_seat_read_counts_as_away_until_the_next_and_loses_no_seat() {
        use futures_util::FutureExt;
        let (at, seat) = Seat::reading(At::Unread);
        for (active, off_seat, lost) in [
            (Ok(true), false, false),
            (failed(), true, false),
            (Ok(true), false, false),
            (Ok(false), true, true),
        ] {
            tell(&at, active);
            assert_eq!(seat.away(), off_seat);
            assert_eq!(seat.lost().now_or_never().is_some(), lost);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_or_missing_first_read_counts_as_away_and_ends_the_wait() {
        let started = tokio::time::Instant::now();
        let (at, failed_first) = Seat::reading(At::Unread);
        tell(&at, failed());
        failed_first.read().await;
        assert!(failed_first.away(), "a failed first read");
        let (gone, never_read) = Seat::reading(At::Unread);
        drop(gone);
        never_read.read().await;
        assert!(never_read.away(), "a follower that is gone");
        assert_eq!(started.elapsed(), Duration::ZERO);
        let (_at, unread) = Seat::reading(At::Unread);
        unread.read().await;
        assert!(unread.away(), "no answer");
        assert_eq!(started.elapsed(), FIRST_READ);
    }

    #[tokio::test]
    async fn the_seat_is_the_compositors_session_not_the_one_logind_elected() {
        use crate::lock::fakelogind;
        let bus = reprisebus::testbus::bus();
        let _logind = fakelogind::serve(bus.1.as_str());
        for (compositors, off_seat) in [(Some(fakelogind::SERVED), false), (None, true)] {
            let conn = reprisebus::testbus::connect(&bus.1).await;
            let (at, seat) = Seat::reading(At::Unread);
            tokio::select! {
                ended = follow(&conn, compositors, &at) => panic!("{ended:?}"),
                () = seat.read() => {}
            }
            assert_eq!(seat.away(), off_seat, "the compositor's session: {compositors:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_seat_follower_that_ends_starts_again() {
        let (at, seat) = Seat::reading(At::Unread);
        let mut runs = 0;
        let follow = async || {
            runs += 1;
            if runs == 1 {
                return Err(zbus::Error::Failure("no system bus".into()));
            }
            tell(&at, Ok(true));
            std::future::pending().await
        };
        let _ = tokio::time::timeout(RETRY * 2, retrying(&at, follow)).await;
        assert!(!seat.away(), "the second run reads the session as on its seat");
    }
}
