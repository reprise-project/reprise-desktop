//! Installing PackageKit's prepared offline update at the next start.
//!
//! The trigger is made on the power attempt's own thread ([`around`]), just before logind or the
//! `[power]` command acts, so a session end that never gets there leaves nothing set. PackageKit
//! restarts into the desktop once the update is in, whether it was a Turn Off or a Restart. A
//! trigger made there is taken back when the action fails; one whose action was given up on stays,
//! until the user unticks the box of a later Turn Off or Restart.

use std::sync::Arc;
use std::time::{Duration, Instant};

use reprisebus::offline::{After, Status};
use reprisekit::powerpanel::Updates;

use crate::compositor::State;

/// How long an answer stands: reading PackageKit starts packagekitd when it is not running.
const FRESH: Duration = Duration::from_secs(10);

/// A bus call's answer: the error is what to tell the user, None for a dismissed password prompt.
pub type Answer = Result<(), Option<String>>;

/// `interactive` lets polkit ask for a password.
pub trait Bus: Send + Sync {
    /// None when PackageKit does not answer.
    fn status(&self) -> Option<Status>;
    fn trigger(&self, after: After, interactive: bool) -> Answer;
    fn cancel(&self, interactive: bool) -> Answer;
    fn shutting_down(&self) -> bool;
    /// Withdraw the password prompts polkit shows for Reprise, and those on their way when the
    /// session is `ending` ([`reprisebus::polkit::withdraw`]).
    fn withdraw(&self, _ending: bool) {}
}

#[cfg(not(test))]
struct PackageKit;

#[cfg(not(test))]
impl Bus for PackageKit {
    fn status(&self) -> Option<Status> {
        reprisebus::offline::read()
    }
    fn trigger(&self, after: After, interactive: bool) -> Answer {
        reprisebus::offline::trigger_now(after, interactive)
            .map_err(|e| e.map(|told| reprisebus::told_text!(told)))
    }
    fn cancel(&self, interactive: bool) -> Answer {
        reprisebus::offline::cancel_now(interactive)
            .map_err(|e| e.map(|told| reprisebus::told_text!(told)))
    }
    fn shutting_down(&self) -> bool {
        crate::power::shutting_down()
    }
    fn withdraw(&self, ending: bool) {
        match ending {
            true => reprisebus::polkit::withdraw_ending(),
            false => {
                reprisebus::polkit::withdraw();
            }
        }
    }
}

/// Tests see no PackageKit unless they put a fake in.
#[cfg(test)]
struct Absent;

#[cfg(test)]
impl Bus for Absent {
    fn status(&self) -> Option<Status> {
        None
    }
    fn trigger(&self, _: After, _: bool) -> Answer {
        Err(Some("no PackageKit".into()))
    }
    fn cancel(&self, _: bool) -> Answer {
        Err(Some("no PackageKit".into()))
    }
    fn shutting_down(&self) -> bool {
        false
    }
}

pub struct Offline {
    pub known: Status,
    read: Option<Instant>,
    reading: bool,
    pub(crate) bus: Arc<dyn Bus>,
}

impl Default for Offline {
    fn default() -> Offline {
        #[cfg(not(test))]
        let bus: Arc<dyn Bus> = Arc::new(PackageKit);
        #[cfg(test)]
        let bus: Arc<dyn Bus> = Arc::new(Absent);
        Offline::on(bus)
    }
}

impl Offline {
    pub fn on(bus: Arc<dyn Bus>) -> Offline {
        Offline { known: Status::default(), read: None, reading: false, bus }
    }
}

/// Reads off the loop, unless an answer is under [`FRESH`] old or on its way.
pub fn refresh(state: &mut State) {
    let o = &mut state.offline;
    if o.reading || o.read.is_some_and(|t| t.elapsed() < FRESH) {
        return;
    }
    o.reading = true;
    let bus = Arc::clone(&o.bus);
    let spawned = state.spawn_job(move || {
        let status = bus.status();
        Box::new(move |state: &mut State| known(state, status))
    });
    if !spawned {
        state.offline.reading = false;
    }
}

fn known(state: &mut State, status: Option<Status>) {
    let status = status.unwrap_or_default();
    if status != state.offline.known {
        log::info!("{status:?}");
    }
    let o = &mut state.offline;
    (o.known, o.read, o.reading) = (status, Some(Instant::now()), false);
    for i in 0..state.dialogs.views.len() {
        if state.dialogs.views[i].dialog.offer_updates(status.prepared, !status.triggered) {
            state.refit_dialog(i);
            state.redraw_dialog(i);
        }
    }
}

/// Why [`around`] did not get to the power action, or what its failure left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held<F> {
    /// A password prompt was dismissed, or the attempt was given up on.
    Dismissed,
    /// What PackageKit said.
    NotSet(String),
    /// An update another program set to install could not be taken back.
    StillSet,
    /// The power action failed so, and the trigger made for it stays.
    Stays(F),
}

/// Runs `power`, an attempt's logind call or `[power]` command, on its thread, unless the attempt
/// is no longer `still` the newest.
pub fn around<F>(
    bus: &dyn Bus,
    updates: Updates,
    interactive: bool,
    still: &dyn Fn() -> bool,
    power: impl FnOnce() -> Option<F>,
) -> Result<Option<F>, Held<F>> {
    let made = match updates {
        Updates::Leave => false,
        Updates::Skip => {
            // Cancel succeeds with nothing triggered, so a status that did not come cancels too.
            if bus.status().is_none_or(|s| s.triggered) {
                bus.cancel(interactive).map_err(|why| match why {
                    None => Held::Dismissed,
                    Some(_) => Held::StillSet,
                })?;
                log::info!("took back a trigger");
            }
            false
        }
        Updates::Install => set(bus, interactive, still)?,
    };
    // A password prompt above may have been answered after the attempt was given up on.
    if !still() {
        if made {
            take_back(bus);
        }
        return Err(Held::Dismissed);
    }
    match power() {
        // Given up on by then, a newer attempt may count on the trigger.
        Some(failed) if made && !(still() && take_back(bus)) => Err(Held::Stays(failed)),
        done => Ok(done),
    }
}

/// Whether the trigger that stands after it is this attempt's own.
fn set<F>(bus: &dyn Bus, interactive: bool, still: &dyn Fn() -> bool) -> Result<bool, Held<F>> {
    let status = bus.status();
    if !still() {
        return Err(Held::Dismissed);
    }
    match status {
        Some(s) if !s.prepared => {
            log::info!("nothing is prepared any more; the action goes ahead");
            return Ok(false);
        }
        Some(s) if s.triggered => {
            log::info!("already set to install");
            return Ok(false);
        }
        _ => {}
    }
    bus.trigger(After::Reboot, interactive)
        .map_err(|why| why.map_or(Held::Dismissed, Held::NotSet))?;
    log::info!("triggered");
    // Over a status that did not come, the trigger may be another program's.
    Ok(status.is_some())
}

/// Whether the trigger is gone. A shutdown that kills a `[power]` command must not lose its update.
fn take_back(bus: &dyn Bus) -> bool {
    if bus.shutting_down() {
        log::info!("the computer is going down; the trigger stays");
        return false;
    }
    match bus.cancel(false) {
        Ok(()) => {
            log::info!("took the trigger back");
            true
        }
        Err(why) => {
            log::warn!("the trigger stays ({why:?})");
            false
        }
    }
}

#[cfg(test)]
mod tests;
