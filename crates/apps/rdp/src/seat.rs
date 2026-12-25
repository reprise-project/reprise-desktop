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
    reprisebus::thread::start("reprise-rdp-seat", move || follow(&away));
    Seat(seat)
}

async fn follow(conn: &Connection, compositors: Option<&str>, away: &Away) -> zbus::Result<()> {
    let session = served_session(conn, compositors).await?;
    let on = On::changed(session.as_str(), SESSION);
    let mut signals = reprisebus::required_signals(conn, LOGIN1, &[on]).await?;
    loop {
        tell(away, active(conn, &session).await);
        if signals.next().await.is_none() {
            return Ok(());
        }
    }
}

/// A failed read counts as away.
fn tell(seat: &Away, active: zbus::Result<bool>) {
    let away = active.map_or_else(
        |e| {
            log::warn!("cannot tell whether the session is on its seat: {e}");
            true
        },
        |active| !active,
    );
    set(seat, away);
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
    fn a_failed_seat_read_counts_as_away_until_the_next() {
        let (away, seat) = Seat::reading(None);
        for (active, off_seat) in [(Ok(true), false), (failed(), true), (Ok(true), false)] {
            tell(&away, active);
            assert_eq!(seat.away(), off_seat);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_or_missing_first_read_counts_as_away_and_ends_the_wait() {
        let started = tokio::time::Instant::now();
        let (away, failed_first) = Seat::reading(None);
        tell(&away, failed());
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
        let bus = reprisebus::testbus::bus();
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
            assert_eq!(seat.away(), off_seat, "the compositor's session: {compositors:?}");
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
                tell(away, Ok(true));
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
