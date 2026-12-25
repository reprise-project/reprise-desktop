//! The compositor's view of its session on the session bus, under one [`name`] per logind session:
//! whether someone sees the desktop (the seat's outputs or a remote client) and whether that view's
//! lock is up. logind can't tell: a remote desktop session in the background is inactive, and lock
//! mode sets `LockedHint` while the remote side works unlocked.

use crate::{Changed, On, Reading, Signal, bounded};
use futures_util::StreamExt;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub const PATH: &str = "/reprise/View";
pub const INTERFACE: &str = "reprise.View";
/// The bus name namespace every session's [`name`] is in.
pub const NAMESPACE: &str = "reprise.view";

/// What the compositor publishes: properties `Viewed` and `Locked`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub viewed: bool,
    pub locked: bool,
}

impl View {
    pub fn seen_unlocked(&self) -> bool {
        self.viewed && !self.locked
    }
}

/// The session bus name of the compositor serving logind session `session`. None for an id with a
/// byte other than a letter or digit, which logind never gives.
pub fn name(session: &str) -> Option<String> {
    crate::polkit::session_id(session).then(|| format!("{NAMESPACE}.session{session}"))
}

/// The unique name holding view name `name`, when that connection is process `pid`'s, the
/// compositor's. Calls to the view name itself would reach whoever holds it.
pub async fn owner(conn: &zbus::Connection, name: &str, pid: u32) -> Result<String, String> {
    let owner =
        (crate::name_owner(conn, name).await).ok_or_else(|| format!("{name} has no owner"))?;
    match crate::peer::is_process(conn, &owner, pid).await {
        Ok(true) => Ok(owner),
        Ok(false) => Err(format!("{name}'s owner {owner} is not the compositor")),
        Err(e) => Err(format!("the process behind {name}'s owner {owner}: {e}")),
    }
}

/// How long a keyring prompt's slot waits for the prompter's window, at most: the bus may have to
/// start the prompter first.
pub const KEYRING_GRANT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a call waits for the compositor, which answers from its main loop. Past it, an arm's
/// prompt shows without the keyboard.
const CALL_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Asks the compositor at unique name `name` ([`owner`]) to let the keyring's next prompt window
/// take the keyboard; returns the grant's serial. Only reprise-netagent may ask.
pub async fn arm_keyring_prompt(conn: &zbus::Connection, name: &str) -> zbus::Result<u64> {
    let call = conn.call_method(Some(name), PATH, Some(INTERFACE), "ArmKeyringPrompt", &());
    crate::within(CALL_WAIT, call).await?.body().deserialize()
}

/// Ends grant `serial` at the compositor's unique name `name`, once that prompt is over.
pub async fn disarm_keyring_prompt(
    conn: &zbus::Connection,
    name: &str,
    serial: u64,
) -> zbus::Result<()> {
    keyring_grant(conn, name, "DisarmKeyringPrompt", serial).await
}

/// Asks the compositor at unique name `name` to close grant `serial`'s prompt window after the
/// prompt was dismissed: the prompter leaves a dismissed prompt's window up.
pub async fn close_keyring_prompt(
    conn: &zbus::Connection,
    name: &str,
    serial: u64,
) -> zbus::Result<()> {
    keyring_grant(conn, name, "CloseKeyringPrompt", serial).await
}

async fn keyring_grant(
    conn: &zbus::Connection,
    name: &str,
    method: &str,
    serial: u64,
) -> zbus::Result<()> {
    let body = (serial,);
    let call = conn.call_method(Some(name), PATH, Some(INTERFACE), method, &body);
    crate::within(CALL_WAIT, call).await.map(drop)
}

pub async fn read(conn: &zbus::Connection, owner: &str) -> Result<View, String> {
    let proxy = crate::uncached(conn, owner, PATH, INTERFACE).await.map_err(|e| e.to_string())?;
    let props = bounded::properties(&proxy).await.map_err(|e| e.to_string())?;
    let flag = |key: &str| {
        (props.get(key).and_then(bounded::Value::bool)).ok_or_else(|| format!("no {key}"))
    };
    Ok(View { viewed: flag("Viewed")?, locked: flag("Locked")? })
}

/// Reports session `session`'s view at first and at each change; Err says why it can't be told: no
/// answer, or nobody or another process than `compositor` holds the name. Returns why it ended.
///
/// A signal alone can only lock: what it says else is read from the compositor first.
pub async fn follow<F: Future<Output = ()>>(
    conn: &zbus::Connection,
    session: &str,
    compositor: u32,
    mut report: impl FnMut(Result<View, String>) -> F,
) -> String {
    let Some(name) = name(session) else {
        return format!("the compositor runs in no logind session ({session:?})");
    };
    let changed = On::changed(PATH, INTERFACE);
    let signals = match crate::required_signals(conn, &name, &[changed]).await {
        Ok(signals) => signals,
        Err(e) => return format!("cannot follow {name}: {e}"),
    };
    let heard_lock = AtomicBool::new(false);
    let mut signals = signals.inspect(|s| {
        heard_lock.fetch_or(says_locked(s), Relaxed);
    });
    let mut last = None;
    let mut tell = async |now: &mut Result<View, String>| {
        if let (true, Ok(view)) = (heard_lock.swap(false, Relaxed), &mut *now) {
            view.locked = true;
        }
        if last.as_ref() != Some(now) {
            last = Some(now.clone());
            report(now.clone()).await;
        }
    };
    let mut reading = Reading::default();
    loop {
        let read = async { read(conn, &owner(conn, &name, compositor).await?).await };
        let read = crate::or_late(crate::METHOD_TIMEOUT, read);
        let Some((now, again)) = crate::while_reading(&mut signals, read, |_| true).await else {
            break;
        };
        let mut now = now.unwrap_or_else(|| Err(format!("{name}'s owner does not answer")));
        tell(&mut now).await;
        if !again {
            if !reading.due(&mut signals, now.is_err()).await {
                break;
            }
            tell(&mut now).await;
        }
    }
    "the session bus connection ended".into()
}

fn says_locked(signal: &Signal) -> bool {
    let Signal::Message(m) = signal else {
        return false;
    };
    Changed::of(m).and_then(|c| crate::prop(&c.props, "Locked")) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::{Compositor, bus, connect, until};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use zbus::{Variant, block_on};

    #[test]
    fn each_session_has_its_own_name() {
        assert_eq!(name("3").as_deref(), Some("reprise.view.session3"));
        assert_eq!(name(""), None);
        assert_eq!(name("3.x"), None);
    }

    const UNLOCKED: View = View { viewed: true, locked: false };
    const LOCKED: View = View { viewed: true, locked: true };

    type Reports = Arc<Mutex<Vec<Result<View, String>>>>;

    fn following(bus: &str, compositor: u32) -> Reports {
        let (reports, address) = (Reports::default(), bus.to_owned());
        let out = reports.clone();
        std::thread::spawn(move || {
            block_on(async {
                let conn = connect(&address).await;
                let ended = follow(&conn, "7", compositor, |view| {
                    out.lock().unwrap().push(view);
                    std::future::ready(())
                });
                ended.await
            })
        });
        reports
    }

    fn reads(reports: &Reports, what: &str, want: impl Fn(&Result<View, String>) -> bool) {
        until(what, || reports.lock().unwrap().last().is_some_and(&want));
    }

    /// `PropertiesChanged` alone, whatever the compositor's object then answers.
    async fn signal(compositor: &Compositor, locked: bool) {
        let changed = HashMap::from([("Locked", Variant::from(locked))]);
        let body = (INTERFACE, changed, Vec::<&str>::new());
        let conn = &compositor.0;
        (conn.emit_signal(None::<&str>, PATH, crate::PROPERTIES, "PropertiesChanged", &body).await)
            .unwrap();
    }

    #[test]
    fn a_compositors_view_is_followed_and_is_unknown_while_the_name_has_no_owner() {
        let bus = bus();
        let first = block_on(Compositor::on(&bus.1, "7", UNLOCKED));
        let reports = following(&bus.1, std::process::id());
        reads(&reports, "the first read", |v| *v == Ok(UNLOCKED));
        for to in [LOCKED, UNLOCKED, View { viewed: false, locked: false }, UNLOCKED] {
            block_on(first.show(to));
            reads(&reports, "a change", |v| *v == Ok(to));
        }
        block_on(first.0.close()).unwrap();
        reads(&reports, "the compositor left", |v| v.is_err());
        let _later = block_on(Compositor::on(&bus.1, "7", LOCKED));
        reads(&reports, "a later one", |v| *v == Ok(LOCKED));
        let reports = reports.lock().unwrap();
        assert!(reports.windows(2).all(|w| w[0] != w[1]), "only changes are reported: {reports:?}");
    }

    #[test]
    fn a_holder_of_the_name_that_is_not_the_compositor_is_never_believed() {
        let bus = bus();
        let holder = block_on(Compositor::on(&bus.1, "7", UNLOCKED));
        let reports = following(&bus.1, std::process::id() + 1);
        reads(&reports, "the first read", |v| v.is_err());
        block_on(holder.show(LOCKED));
        block_on(holder.show(UNLOCKED));
        drop(holder);
        reads(&reports, "it left", |v| v.as_ref().is_err_and(|why| why.contains("no owner")));
        assert!(reports.lock().unwrap().iter().all(Result::is_err));
    }

    #[test]
    fn a_signal_locks_before_the_compositor_answers_and_never_unlocks_alone() {
        for locked in [true, false] {
            let bus = bus();
            let was = View { viewed: true, locked: !locked };
            let compositor = block_on(Compositor::on(&bus.1, "7", was));
            let reports = following(&bus.1, std::process::id());
            reads(&reports, "the first read", |v| *v == Ok(was));
            block_on(compositor.hang_up());
            block_on(signal(&compositor, locked));
            reads(&reports, "the failed read", |v| v.is_err());
            let told: Vec<_> = reports.lock().unwrap().iter().flatten().copied().collect();
            let want = if locked { vec![was, LOCKED] } else { vec![was] };
            assert_eq!(told, want, "signalled {locked}");
            // Nothing is signalled: the read is tried again.
            block_on(compositor.answer(LOCKED));
            reads(&reports, "it answers again", |v| *v == Ok(LOCKED));
        }
    }
}
