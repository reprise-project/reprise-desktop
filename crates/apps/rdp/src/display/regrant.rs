//! Show mode's screens shared again under a live connection. When the outputs there differ from
//! the ones the shown grant opened with (a monitor plugged in or removed), a new portal session
//! opens once they settle; its screens replace the old ones on the same joint, so the client is
//! resized (Whole) or its surfaces are made again (Paired, Scaled), and input moves to the new
//! session. Streams that end while the outputs stay, a new session that opens on the same
//! screens, and two sessions in a row that brought no frame share nothing again; a connection
//! whose streams all ended then ends as before.

use super::screens::{Joint, Seat};
use super::{Live, Session, screen_rects};
use crate::gfx::Gfx;
use crate::listen::{End, Ending};
use crate::outputs::Names;
use crate::portal::{self, Grant, Screen};
use futures_util::future::BoxFuture;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// How long the outputs stay unchanged before the screens are shared again: a removed monitor's
/// casts end, and the standby screen replaces the last one, within it.
const SETTLE: Duration = Duration::from_millis(300);

/// The longest outputs that keep changing hold off a new session after their first change.
const SETTLE_AT_MOST: Duration = Duration::from_secs(3);

/// Sessions swapped in a row that brought no frame before the screens are no longer shared again.
const FRUITLESS: u32 = 2;

const OPEN_WAIT: Duration = Duration::from_secs(5);

pub(super) async fn open() -> Result<Grant, String> {
    portal::open_when_ready(portal::open, OPEN_WAIT).await
}

type Open = Box<dyn FnMut() -> BoxFuture<'static, Result<Grant, String>> + Send>;
type Start = Box<dyn FnMut(Grant) -> Result<(Session, Vec<Live>), String> + Send>;

pub(super) enum Regrant {
    /// A new session, opened with these outputs there.
    Opened(Grant, Names),
    Failed(String),
    /// Every stream ended and no new session opens for them.
    Over,
}

/// When a new session opens if the outputs stop changing.
#[derive(Clone, Copy)]
struct Settle {
    first: Instant,
    at: Instant,
}

impl Settle {
    fn new() -> Settle {
        let now = Instant::now();
        Settle {
            first: now,
            at: now + SETTLE,
        }
    }

    /// The outputs changed again.
    fn pushed(self) -> Settle {
        let at = (Instant::now() + SETTLE).min(self.first + SETTLE_AT_MOST);
        Settle { at, ..self }
    }
}

/// The outputs there as a grant opens, and their changes after.
pub(super) struct Watched {
    changes: watch::Receiver<Option<Names>>,
    /// None until the watch listed them.
    now: Option<Names>,
}

impl Watched {
    /// The watch starts on the first call, so its first list stands for the outputs then.
    pub(super) fn start() -> Watched {
        Watched::from(crate::outputs::changes())
    }

    fn from(mut changes: watch::Receiver<Option<Names>>) -> Watched {
        let now = changes.borrow_and_update().clone();
        Watched { changes, now }
    }
}

/// Shares one connection's screens again when they change.
pub(super) struct Again {
    outputs: watch::Receiver<Option<Names>>,
    /// The outputs there as the shown grant opened; None until the watch listed them.
    shown: Option<Names>,
    open: Open,
    /// Starts a grant's streams, each screen's [`Live`] not on a joint yet.
    start: Start,
    joint: Joint,
    gfx: Option<Gfx>,
    ending: Ending,
    /// The grant input goes to.
    grants: watch::Sender<Arc<Grant>>,
    settle: Option<Settle>,
    opening: Option<(JoinHandle<Result<Grant, String>>, Names)>,
    /// Sessions swapped in a row whose screens have not brought a frame.
    fruitless: u32,
}

impl Again {
    pub(super) fn new(
        outputs: Watched,
        open: Open,
        start: Start,
        joint: Joint,
        gfx: Option<Gfx>,
        ending: Ending,
        grants: watch::Sender<Arc<Grant>>,
    ) -> Again {
        Again {
            outputs: outputs.changes,
            shown: outputs.now,
            open,
            start,
            joint,
            gfx,
            ending,
            grants,
            settle: None,
            opening: None,
            fruitless: 0,
        }
    }

    /// A new grant, or why none opened, once the outputs changed and then stayed unchanged for
    /// [`SETTLE`] (at most [`SETTLE_AT_MOST`] after the first change), and differ from the shown
    /// grant's. When `ended`, every stream ended: [`Regrant::Over`] if the outputs settle as
    /// they were. Cancel safe: what it waits on is kept in `self`.
    pub(super) async fn granted(&mut self, ended: bool) -> Regrant {
        loop {
            if let Some((opening, outputs)) = &mut self.opening {
                let opened = opening.await;
                let outputs = std::mem::take(outputs);
                self.opening = None;
                return match opened {
                    Ok(Ok(grant)) => Regrant::Opened(grant, outputs),
                    Ok(Err(e)) => Regrant::Failed(e),
                    Err(e) => Regrant::Failed(format!("the portal task: {e}")),
                };
            }
            if ended && self.settle.is_none() {
                self.settle = Some(Settle::new());
            }
            let settled = match self.settle {
                Some(settle) => tokio::select! {
                    () = tokio::time::sleep_until(settle.at) => true,
                    Ok(()) = self.outputs.changed() => false,
                },
                None => {
                    if self.outputs.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                    false
                }
            };
            if !settled {
                if self.shown.is_none() {
                    self.shown = self.outputs.borrow_and_update().clone();
                } else {
                    self.settle = Some(self.settle.map_or_else(Settle::new, Settle::pushed));
                }
                continue;
            }
            self.settle = None;
            let outputs = self.outputs.borrow_and_update().clone();
            let changed = outputs.filter(|now| self.shown.as_ref() != Some(now));
            let Some(outputs) = changed.filter(|_| self.fruitless < FRUITLESS) else {
                if ended {
                    log::info!("every stream ended and the screens are not shared again");
                    return Regrant::Over;
                }
                continue;
            };
            log::info!("the screens changed; sharing them again");
            self.opening = Some((tokio::spawn((self.open)()), outputs));
        }
    }

    /// A screen streams a frame.
    pub(super) fn framed(&mut self) {
        self.fruitless = 0;
    }

    /// `grant`'s session and its screens' Lives on the joint, which lays them out in place of
    /// `old`'s: the client's surfaces go and input moves to `grant`. None, with `grant` closed,
    /// when it shares the screens shown and every stream of `old` still runs (`streaming`).
    pub(super) fn swap(
        &mut self,
        grant: Grant,
        outputs: Names,
        old: Option<&Session>,
        streaming: bool,
    ) -> Result<Option<(Session, Vec<Live>)>, String> {
        if streaming && same_screens(&self.grants.borrow().screens, &grant.screens) {
            log::info!("the same screens are shared; keeping their streams");
            self.shown = Some(outputs);
            return Ok(None);
        }
        super::log_shared(&grant.screens);
        let screens = screen_rects(&grant.screens);
        // Disarmed before the new streams start, so the latch cleared here is only the old one's.
        old.inspect(|old| old.arm(false));
        let gone = self.ending.end() == End::ScreenGone;
        self.ending.screen_back();
        let (session, lives) = (self.start)(grant).inspect_err(|_| {
            old.inspect(|old| old.arm(true));
            if gone {
                self.ending.screen_gone();
            }
        })?;
        if let Some(gfx) = &self.gfx {
            gfx.drop_surfaces();
        }
        self.joint.desk.lock().unwrap().set_screens(screens);
        *self.joint.seat.lock().unwrap() = Seat::default();
        self.grants.send_replace(session.grant.clone());
        let lives = (lives.into_iter().enumerate())
            .map(|(screen, live)| live.on(&self.joint, screen))
            .collect();
        self.shown = Some(outputs);
        self.fruitless += 1;
        Ok(Some((session, lives)))
    }
}

// A dropped JoinHandle detaches its task: the opening ends with the connection instead.
impl Drop for Again {
    fn drop(&mut self) {
        if let Some((opening, _)) = &self.opening {
            opening.abort();
        }
    }
}

fn same_screens(a: &[Screen], b: &[Screen]) -> bool {
    let place = |s: &Screen| (s.mapping_id.clone(), s.position, s.size, s.virtual_output);
    a.iter().map(place).eq(b.iter().map(place))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::tests::{Frames, SMALL, Sizes, frame, links};
    use crate::display::{Links, Told, ToldSize};
    use crate::encode::{Switch, Worker};
    use crate::input::SharedMoves;
    use crate::layout::{Desk, Pairing, ScreenRect};
    use crate::listen::End;
    use crate::stream::Offer;
    use ironrdp_server::{DesktopSize, DisplayUpdate};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc::unbounded_channel;
    use tokio::sync::oneshot;

    use super::super::screens::Lives;

    /// A grant of `n` 4x2 screens side by side.
    fn grant(n: usize) -> Grant {
        let mut grant = crate::portal::tests::grant();
        grant.screens = (0..n)
            .map(|i| Screen {
                node: i as u32,
                position: (4 * i as i32, 0),
                size: (4, 2),
                mapping_id: None,
                virtual_output: false,
            })
            .collect();
        grant
    }

    /// The senders of each started screen's frames and sizes, newest grant last.
    type Senders = Arc<Mutex<Vec<Vec<(Frames, Sizes)>>>>;

    /// What a regrant's screens do once started.
    #[derive(Clone, Copy)]
    enum Regranted {
        /// Each streams a first frame.
        Frame,
        NoFrame,
        /// The streams do not start.
        Fail,
    }

    /// One show-mode connection on bitmaps.
    struct Connection {
        lives: Lives,
        senders: Senders,
        outputs: watch::Sender<Option<Names>>,
        grants: watch::Receiver<Arc<Grant>>,
        ending: Ending,
        told: ToldSize,
        links: Links,
        joint: Joint,
    }

    /// Starts a grant's screens on bitmaps, a regrant's as `regranted` says.
    fn start(told: &Told, links: &Links, senders: &Senders, regranted: Regranted) -> Start {
        let (told, links, senders) = (told.clone(), links.clone(), senders.clone());
        Box::new(move |grant: Grant| {
            let regrant = !senders.lock().unwrap().is_empty();
            if regrant && matches!(regranted, Regranted::Fail) {
                return Err("no stream".into());
            }
            let mut started = Vec::new();
            let mut lives = Vec::new();
            for _ in &grant.screens {
                let (frames, frames_rx) = unbounded_channel();
                let (sizes, sizes_rx) = unbounded_channel();
                if regrant && matches!(regranted, Regranted::Frame) {
                    frames.send(frame((4, 2), SMALL)).unwrap();
                }
                lives.push(Live::new(
                    frames_rx,
                    sizes_rx,
                    told.clone(),
                    Worker::spawn(Switch::bitmaps).unwrap(),
                    Offer::detached(),
                    None,
                    SharedMoves::default(),
                    links.clone(),
                ));
                started.push((frames, sizes));
            }
            senders.lock().unwrap().push(started);
            let session = Session {
                grant: Arc::new(grant),
                _streams: Vec::new(),
                silence: None,
                armed: Arc::new(Mutex::new(true)),
            };
            Ok((session, lives))
        })
    }

    /// Outputs named 0 to `n` - 1.
    fn names(n: usize) -> Names {
        (0..n as u32).collect()
    }

    /// `screens` screens on as many outputs; the portal answers with `opens` screens in turn.
    fn connection(screens: usize, opens: Vec<Result<usize, String>>) -> Connection {
        let opens = Arc::new(Mutex::new(opens));
        let open: Open = Box::new(move || {
            let next = opens.lock().unwrap().remove(0);
            Box::pin(async move { next.map(grant) })
        });
        connection_with(screens, open, Regranted::Frame)
    }

    fn connection_with(screens: usize, open: Open, regranted: Regranted) -> Connection {
        let ending = Ending::default();
        let links = links().0;
        let told = Told::new(Arc::new(Mutex::new(DesktopSize {
            width: 4 * screens as u16,
            height: 2,
        })));
        let senders = Senders::default();
        let mut start = start(&told, &links, &senders, regranted);
        let (session, lives) = start(grant(screens)).unwrap();
        let rects: Vec<ScreenRect> = screen_rects(&session.grant.screens);
        let joint = Joint::new(Desk::new(rects, &[], Pairing::ByPlace));
        let (outputs, outputs_rx) = watch::channel(Some(names(screens)));
        let (grants, grants_rx) = watch::channel(session.grant.clone());
        let again = Again::new(
            Watched::from(outputs_rx),
            open,
            start,
            joint.clone(),
            None,
            ending.clone(),
            grants,
        );
        let lives = (lives.into_iter().enumerate())
            .map(|(screen, live)| live.on(&joint, screen))
            .collect();
        Connection {
            lives: Lives::new(lives, None).keeping(session).again(again),
            senders,
            outputs,
            grants: grants_rx,
            ending,
            told: told.size,
            links,
            joint,
        }
    }

    impl Connection {
        fn outputs(&self, names: impl IntoIterator<Item = u32>) {
            self.outputs.send_replace(Some(names.into_iter().collect()));
        }

        /// Every stream of the newest grant ends.
        fn streams_end(&self) {
            self.senders.lock().unwrap().last_mut().unwrap().clear();
        }

        /// The newest grant's screens go, leaving `outputs`.
        fn unplugged(&self, outputs: impl IntoIterator<Item = u32>) {
            self.outputs(outputs);
            self.ending.screen_gone();
            self.streams_end();
        }

        fn started(&self) -> usize {
            self.senders.lock().unwrap().len()
        }

        async fn next(&mut self) -> Option<DisplayUpdate> {
            let next = tokio::time::timeout(Duration::from_secs(5), self.lives.next());
            next.await.expect("an update or the end")
        }

        /// No update for twice [`SETTLE`], in which a regrant may come and go.
        async fn quiet(&mut self) {
            let next = tokio::time::timeout(2 * SETTLE, self.lives.next());
            assert!(next.await.is_err(), "no update");
        }

        fn desktop(&self) -> (u16, u16) {
            self.joint.desk.lock().unwrap().layout().desktop
        }
    }

    fn resized_to(update: Option<DisplayUpdate>) -> (u16, u16) {
        match update {
            Some(DisplayUpdate::Resize(size)) => (size.width, size.height),
            other => panic!("a resize, not {other:?}"),
        }
    }

    // Real time: the bitmaps come from an encoding thread, which a paused clock would not wait for.
    #[tokio::test]
    async fn screens_unplugged_and_plugged_back_are_shared_again_under_the_connection() {
        let mut c = connection(2, vec![Ok(1), Ok(2)]);
        let first = c.grants.borrow_and_update().clone();
        c.unplugged([0]);
        assert_eq!(
            resized_to(c.next().await),
            (4, 2),
            "the client is resized to the screen left"
        );
        assert_eq!(
            c.ending.end(),
            End::Left,
            "a regrant does not end as its screens gone"
        );
        assert_eq!(c.desktop(), (4, 2));
        assert_eq!(
            *c.told.lock().unwrap(),
            DesktopSize {
                width: 4,
                height: 2
            }
        );
        assert_eq!(
            c.links.lives.load(Ordering::Relaxed),
            1,
            "one screen's Live"
        );
        assert!(
            c.grants.has_changed().unwrap(),
            "input moves to the new grant"
        );
        assert!(!Arc::ptr_eq(&c.grants.borrow_and_update(), &first));

        c.outputs([0, 1]);
        assert_eq!(resized_to(c.next().await), (8, 2), "both screens again");
        assert_eq!(c.desktop(), (8, 2));
        assert_eq!(
            *c.told.lock().unwrap(),
            DesktopSize {
                width: 8,
                height: 2
            }
        );
        assert_eq!(c.links.lives.load(Ordering::Relaxed), 2);
        assert!(matches!(c.next().await, Some(DisplayUpdate::Bitmap(_))));
        assert_eq!(c.ending.end(), End::Left);
    }

    #[tokio::test(start_paused = true)]
    async fn screens_that_cannot_be_shared_again_end_the_connection_as_gone() {
        let mut c = connection(1, vec![Err("no portal".into())]);
        c.unplugged([]);
        assert!(c.next().await.is_none());
        assert_eq!(c.ending.end(), End::ScreenGone);
    }

    #[tokio::test(start_paused = true)]
    async fn screens_whose_new_streams_do_not_start_end_the_connection_as_gone() {
        let mut c = connection_with(
            1,
            Box::new(|| Box::pin(async { Ok(grant(2)) })),
            Regranted::Fail,
        );
        c.unplugged([7]);
        assert!(c.next().await.is_none());
        assert_eq!(c.ending.end(), End::ScreenGone);
    }

    #[tokio::test(start_paused = true)]
    async fn streams_that_end_while_the_outputs_stay_end_the_connection() {
        let mut c = connection(1, Vec::new());
        c.streams_end();
        assert!(c.next().await.is_none(), "nothing is shared again");
        assert_eq!(c.ending.end(), End::Left);
    }

    #[tokio::test(start_paused = true)]
    async fn regrants_whose_screens_bring_no_frame_stop_after_two() {
        let open: Open = Box::new(|| Box::pin(async { Ok(grant(1)) }));
        let mut c = connection_with(1, open, Regranted::NoFrame);
        for (regrant, output) in [(1, 10), (2, 11)] {
            c.unplugged([output]);
            c.quiet().await;
            assert_eq!(c.started(), 1 + regrant, "regrant {regrant}");
            assert_eq!(c.ending.end(), End::Left);
        }
        c.unplugged([12]);
        assert!(c.next().await.is_none());
        assert_eq!(c.started(), 3, "no third regrant");
        assert_eq!(c.ending.end(), End::ScreenGone);
    }

    #[tokio::test(start_paused = true)]
    async fn outputs_that_keep_changing_are_shared_again_within_the_longest_settle() {
        let mut c = connection(1, vec![Ok(2)]);
        let flapping = {
            let outputs = c.outputs.clone();
            tokio::spawn(async move {
                for n in 0..100 {
                    tokio::time::sleep(SETTLE / 3).await;
                    outputs.send_replace(Some(names(n % 2 + 2)));
                }
            })
        };
        let unplugged = Instant::now();
        c.unplugged([5]);
        assert_eq!(resized_to(c.next().await), (8, 2));
        assert!(unplugged.elapsed() <= SETTLE_AT_MOST);
        flapping.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_plugged_screen_that_cannot_be_shared_leaves_the_old_ones_streaming() {
        let mut c = connection(1, vec![Err("no portal".into())]);
        c.outputs([0, 1]);
        c.quiet().await;
        assert!(!c.grants.has_changed().unwrap(), "input stays");
        assert_eq!(c.started(), 1);
        assert_eq!(c.ending.end(), End::Left);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_session_on_the_same_screens_leaves_the_old_ones_streaming() {
        let mut c = connection(1, vec![Ok(1)]);
        c.outputs([0, 1]);
        c.quiet().await;
        assert_eq!(c.started(), 1, "no new streams");
        assert!(!c.grants.has_changed().unwrap(), "input stays");
        assert_eq!(c.links.lives.load(Ordering::Relaxed), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_session_on_the_same_screens_replaces_one_whose_stream_ended() {
        let open: Open = Box::new(|| Box::pin(async { Ok(grant(2)) }));
        let mut c = connection_with(2, open, Regranted::NoFrame);
        c.senders.lock().unwrap().last_mut().unwrap().pop();
        c.outputs([0, 1, 5]);
        c.quiet().await;
        assert_eq!(c.started(), 2, "new streams for both screens");
        assert!(c.grants.has_changed().unwrap(), "input moves");
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_ends_while_a_session_opens_takes_the_opening_with_it() {
        let (held, released) = oneshot::channel::<()>();
        let held = Mutex::new(Some(held));
        let open: Open = Box::new(move || {
            let held = held.lock().unwrap().take();
            Box::pin(async move {
                let _held = held;
                std::future::pending().await
            })
        });
        let mut c = connection_with(1, open, Regranted::Frame);
        c.outputs([0, 1]);
        c.quiet().await;
        drop(c);
        let released = tokio::time::timeout(Duration::from_secs(1), released).await;
        assert!(
            released.expect("the opening ends").is_err(),
            "dropped, never answered"
        );
    }

    #[test]
    fn a_session_dropped_for_a_regrant_ends_nothing_as_its_streams_go() {
        let ending = Ending::default();
        let armed = Arc::new(Mutex::new(true));
        let gone = super::super::screens::gone_with_all(ending.clone(), 1, armed.clone());
        let session = Session {
            grant: Arc::new(grant(1)),
            _streams: Vec::new(),
            silence: None,
            armed,
        };
        drop(session);
        gone();
        assert_eq!(ending.end(), End::Left);
    }
}
