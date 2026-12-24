//! Ending the session: Log Off, Turn Off and Restart close programs first so nothing unsaved is lost without a word.
//! An end asks the programs before it closes anything, then closes those that answer only by closing or with a
//! question of their own, then Reprise's own, which answered the first question, then goes on. An end that asks no
//! portal, or could not reach it, closes Reprise's own first, as they come back with their files. [`machine`] holds the stages and what each
//! event does there. A Cancel starts again what closed because it was asked ([`cancel`]).
//! The poll thread reports the holders: logind's block inhibitors and the
//! portal's Logout holds, after `SessionEnd.Query(true)` moved its Inhibit monitors to query-end and their answers came
//! (1 s at most). Once the programs close, the poll asks `SessionEnd.Closing()` instead, which moves the monitors on to ending.
//! It moves them back to running on every way out, and the portal does too once the poll's bus name leaves.
//! A program holding off log off while its windows close isn't asked until it lets go:
//! closing its window could stop the work it holds for, as closing a copy's progress dialog cancels the copy.
//! Turn Off and Restart ask logind first (a Restart Into for its target too), and a refusal before or after the programs close shows a message box;
//! one that needs a password runs before the fade, so polkit's prompt shows over the desktop.
//! Stand By and Hibernate close nothing; a refusal shows the same message box.
//! logind holds the one-shot restart target, whoever set it. A Turn Off, Restart or Hibernate other than a Restart Into reads it
//! before anything closes and clears it before the action, before the fade, so polkit's prompt shows; one that won't clear asks whether to go
//! ahead anyway. A Restart Into clears a target of the other kind the same way before it sets its own. A critical battery, and a Hibernate
//! from the lid, idle or a power key, clear it without a prompt and go ahead regardless. Stand By and Log Off leave it to the next power action.
//! Log Off, a critical battery and quitting give up a power action under way and withdraw its password prompts, so a password
//! typed into one hidden under the fade runs nothing; they cannot stop a reboot logind already accepted.
//! A Turn Off or Restart that installs PackageKit's offline update triggers it on the attempt's thread just before the
//! action, and takes it back when the action fails (`offlineupdate`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reprisebus::polkit::Verdict;
use reprisekit::controls::endsession::{self, Choice, Closed, Goal, Refill, Row};
use reprisekit::controls::form::CONSENT_ARM;
use reprisekit::powerpanel::Updates;
use reprisekit::raster::Rect;
use reprisekit::tr;
use smithay::reexports::calloop::{
    RegistrationToken, channel,
    timer::{TimeoutAction, Timer},
};
use smithay::reexports::wayland_server::Client;

use crate::compositor::State;
use crate::fsjobs::OnLoop;
use crate::lockview::Origin;
use crate::restartinto::{Aimed, BootTarget, Kind};
use crate::session::Returning;
use crate::window::WindowId;

mod machine;

use machine::{Effect, Event, Stage};

/// How often the poll reports, so also how long two clear reports in a row take to settle the asking.
const POLL: Duration = Duration::from_millis(500);
const CALL_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a logind power call may take, its password prompts included: logind may ask two in
/// turn (another session open, an inhibitor overridden), giving up on each after 25 s but
/// leaving it open.
const POWER_ASK_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest a session end waits for the remote desktop server to tell its clients.
const TELL_CLIENTS: Duration = Duration::from_secs(1);
/// How long a program End Now overruled has to keep its unsaved work once its windows are gone.
const RESCUE: Duration = Duration::from_secs(2);
/// The longest a cancelled end waits for the processes of closed windows to exit before it starts
/// their apps again; one that stays, as in the tray, takes the start itself.
const GOING: Duration = Duration::from_secs(5);
const GOING_POLL: Duration = Duration::from_millis(50);
/// The longest a session end waits for screenshot files under way to be written.
const SAVE_SHOTS: Duration = Duration::from_secs(15);
/// The most holders a poll keeps from the portal, and from logind: the box lists no more.
const HOLDERS_MAX: usize = 64;
/// A holder's name keeps a whole app id, which is at most 255 characters.
const HOLDER_WHO_CHARS: usize = 255;
const HOLDER_WHY_CHARS: usize = 128;

const PORTAL: &str = "org.freedesktop.impl.portal.desktop.reprise";
const FRONTEND: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SESSION_END: &str = "org.reprise.SessionEnd";
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub who: String,
    pub why: String,
    pub shutdown_only: bool,
    /// The holder's process, when the portal could tell.
    pub pid: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub pid: Option<i32>,
    pub app_id: String,
    pub name: String,
}

pub struct Ending {
    pub goal: Goal,
    cmd: Option<String>,
    aim: Aim,
    updates: Updates,
    holders: Option<Vec<Holder>>,
    /// The portal holds End Now overrode in the asking: they no longer hold the end.
    overridden: Vec<Holder>,
    /// The processes behind the program rows the box last drew: End Now ends no other.
    listed: Vec<i32>,
    /// When the open box last listed a name more than it had, or a process it had not: End Now
    /// waits [`CONSENT_ARM`] after it, Cancel does not. A reworded or reordered row starts nothing.
    rows_added: Option<Instant>,
    /// The portal's holds with a pid in the last report that asked it: while it can't be asked,
    /// they give their processes' rows a reason and hold nothing. One without a pid would match
    /// any instance of its app.
    reasons: Vec<Holder>,
    /// Tells the poll the closing began; dropping it stops the poll.
    poll: Option<async_channel::Sender<ClosingStarted>>,
    timer: Option<RegistrationToken>,
    reports: Option<RegistrationToken>,
    stage: Stage,
    password: Password,
    /// The windows to ask that are not asked to close yet ([`ask_windows`]).
    unasked: Vec<WindowId>,
    drawn_from: Option<DrawnFrom>,
    parting: Parting,
}

/// What asking the other programs before Reprise's own leaves to remember.
#[derive(Default)]
struct Parting {
    asked: Vec<Asked>,
    /// The listed processes End Now overruled while they held the end: those that still hold it
    /// end as the closing begins.
    overruled: Vec<i32>,
    /// How many of them are still writing what they hold ([`end_overruled`]).
    rescuing: usize,
    /// The windows open as the first was asked: a box over one that is not among them is a
    /// program's answer.
    before: Vec<WindowId>,
    /// Reprise's programs did not say what holds them, so they are the first to close.
    own_first: bool,
    /// Whether each process is a Reprise program, read from `/proc` once.
    own: std::cell::RefCell<std::collections::HashMap<i32, bool>>,
    /// The question the box last made room for, and its size then, so a box the user moved stays
    /// there.
    clear_of: Option<(WindowId, (i32, i32))>,
}

/// A window asked to close: a Cancel starts its app again once it is gone.
struct Asked {
    back: Returning,
    process: Option<std::os::fd::OwnedFd>,
    /// The user pressed or typed in its program or closed a window of it since.
    used: bool,
}

impl Asked {
    fn of(state: &State, w: WindowId) -> Asked {
        Asked {
            back: Returning::of(state, w),
            process: state.client_pidfd(w),
            used: false,
        }
    }
}

/// `State::unanswered`: what a cancelled end asked, for the next one, which sends no second close
/// to a program that still has to answer ([`take_up_unanswered`]).
#[derive(Default)]
pub struct Unanswered {
    asked: Vec<Asked>,
    /// The boxes the programs had answered with.
    boxes: Vec<WindowId>,
}

impl Parting {
    /// Whether the program `pid` stays open until the others have closed: one of Reprise's, which
    /// say what holds them before anything closes, or with `own_first` one that is not.
    fn stays(&self, pid: Option<i32>) -> bool {
        let own = pid.is_some_and(|pid| {
            let read = || reprisefs::multicall::program_of(pid).is_some();
            *(self.own.borrow_mut().entry(pid)).or_insert_with(read)
        });
        own != self.own_first
    }
}

pub fn begin(state: &mut State, goal: Goal, cmd: Option<String>, origin: Origin) {
    check(state, goal, cmd, Aim::Clear, Updates::Leave, false, origin);
}

/// Turn Off or Restart with `cmd`, doing as `updates` says with PackageKit's prepared offline
/// update just before the computer goes down (`offlineupdate::around`).
pub fn begin_updates(state: &mut State, goal: Goal, cmd: String, updates: Updates) {
    let cmd = Some(cmd);
    check(
        state,
        goal,
        cmd,
        Aim::Clear,
        updates,
        false,
        Origin::Desktop,
    );
}

/// Restart with `cmd` into `boot`; Skip from an unticked Install updates check box takes back an
/// update another program set to install. It installs nothing, as the update must not install into
/// a boot that goes elsewhere.
pub fn begin_into(state: &mut State, cmd: String, boot: BootTarget, updates: Updates) {
    let (aim, cmd) = (Aim::Into(boot), Some(cmd));
    let updates = match updates {
        Updates::Install => Updates::Leave,
        u => u,
    };
    check(
        state,
        Goal::Restart,
        cmd,
        aim,
        updates,
        false,
        Origin::Desktop,
    );
}

pub fn begin_critical(state: &mut State, cmd: String) {
    let cmd = Some(cmd);
    let updates = Updates::Leave;
    check(
        state,
        Goal::TurnOff,
        cmd,
        Aim::Clear,
        updates,
        true,
        Origin::Console,
    );
}

/// What a power attempt does with logind's restart target before it acts.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Aim {
    /// Set this one, cleared again when the reboot does not happen: a Restart Into.
    Into(BootTarget),
    /// Clear whatever logind holds ([`clear`]).
    Clear,
    /// Leave it: the user goes ahead anyway ([`anyway`]), or a Stand By, which starts no boot.
    Leave,
}

impl Aim {
    /// This end's aim once `new`, which skipped logind's read, joins it: a newer pick sets its
    /// target, a pick is not carried to another action, and going ahead anyway stays.
    fn joined(self, new: Aim) -> Aim {
        match (self, new) {
            (_, Aim::Into(b)) => Aim::Into(b),
            (Aim::Leave, _) | (_, Aim::Leave) => Aim::Leave,
            _ => Aim::Clear,
        }
    }
}

/// Start the end once logind says the action and its restart target are allowed, and polkit an
/// update's install, so a refusal closes nothing, and read the target logind holds, which the
/// action clears first. A custom command has only its exit status to go by. An end joining one
/// under way asks polkit only about the install, and a refusal leaves the end under way as it was.
fn check(
    state: &mut State,
    goal: Goal,
    cmd: Option<String>,
    aim: Aim,
    updates: Updates,
    critical: bool,
    origin: Origin,
) {
    let updates = match goal {
        Goal::LogOff => Updates::Leave,
        Goal::TurnOff | Goal::Restart => updates,
    };
    if goal != Goal::LogOff && cmd.as_deref().is_some_and(|c| c.trim().is_empty()) {
        turned_down(state, goal, state.ending.is_some(), &Refused::Unsupported);
        return;
    }
    if critical || goal == Goal::LogOff {
        if state.powering.give_up_all() {
            log::info!("session end: {goal:?} gives up the power action under way");
            withdraw_prompts(state, true);
        }
    } else if state.powering.busy() {
        log::info!("session end: {goal:?} while a power action is under way; ignored");
        held_box_gone(state);
        return;
    }
    let joins = state.ending.is_some();
    let verb = (cmd.as_deref().and_then(logind_verb)).filter(|_| !joins);
    let reads = goal != Goal::LogOff && !critical && aim == Aim::Clear && !joins;
    let installs = updates == Updates::Install;
    let asks = verb.is_some() || (matches!(aim, Aim::Into(_)) && !joins) || reads || installs;
    if !asks {
        let password = Password::No.with(&aim, false);
        start(state, goal, cmd, aim, updates, critical, origin, password);
        return;
    }
    let spawned = state.spawn_job(move || {
        let answer = zbus::block_on(async {
            allowed(
                connect(true, &mut Outage::default()).await.as_ref(),
                verb,
                aim,
                reads,
                installs,
            )
            .await
        });
        Box::new(move |state: &mut State| match answer {
            Ok(_) if joins && state.ending.is_none() => {
                log::info!("session end: {goal:?} came after the end it joined went on");
            }
            Ok((password, aim)) => {
                start(state, goal, cmd, aim, updates, critical, origin, password)
            }
            Err(why) => turned_down(state, goal, joins, &why),
        })
    });
    if !spawned {
        turned_down(state, goal, joins, &Refused::Internal);
    }
}

/// [`refuse`] a session end [`check`] stopped, or only tell when it `joins` one under way; once
/// that end went on, the box waits for the session to come back ([`back`]).
fn turned_down(state: &mut State, goal: Goal, joins: bool, why: &Refused) {
    match joins {
        true if state.ending.is_none() && state.powering.went_on => {
            log::warn!("session end: {goal:?} refused after the end it joined went on: {why:?}");
            state.powering.untold = Some((Act::of(goal), why.clone()));
        }
        true => {
            log::warn!("session end: {goal:?} refused, the end under way goes on: {why:?}");
            tell(state, Act::of(goal), why);
        }
        false => refuse(state, Act::of(goal), why),
    }
}

/// logind's answer on `conn` for `verb` and `aim`: a Restart Into's target as logind offers it now,
/// and the password asked up front, also for a target set that the action clears first: one of the
/// other kind for a Restart Into, any when it `reads`, and for the trigger when it `installs`.
async fn allowed(
    conn: Option<&zbus::Connection>,
    verb: Option<Verb>,
    aim: Aim,
    reads: bool,
    installs: bool,
) -> Result<(Password, Aim), Refused> {
    let Some(conn) = conn else {
        return Ok((Password::No.with(&aim, false), aim));
    };
    let password = match verb {
        Some(verb) => can(conn, verb).await?,
        None => Password::No,
    };
    let password = match installs {
        true => {
            let trigger = reprisebus::offline::TRIGGER_ACTION;
            with_trigger(password, reprisebus::polkit::verdict(conn, trigger).await)?
        }
        false => password,
    };
    let (aim, set) = match aim {
        Aim::Into(b) => {
            let b = target_now(conn, b).await?;
            let set = held(conn, Some(b.kind())).await;
            (Aim::Into(b), set)
        }
        Aim::Clear if reads => (Aim::Clear, held(conn, None).await),
        aim => (aim, false),
    };
    Ok((password.with(&aim, set), aim))
}

/// `password` with polkit's `verdict` on the install's trigger, which runs after the fade without
/// a prompt unless one is asked for up front.
fn with_trigger(password: Password, verdict: Verdict) -> Result<Password, Refused> {
    match verdict {
        Verdict::Allowed => Ok(password),
        Verdict::Prompts => Ok(password.or(Password::Yes)),
        Verdict::Refused => Err(Refused::Failed(not_set(&reprisekit::kit_tr!(
            "polkit-not-allowed"
        )))),
    }
}

fn not_set(why: &str) -> String {
    tr!("pow-updates-not-set", why = why)
}

/// Whether logind on `conn` is known to hold a target other than one of kind `but`.
async fn held(conn: &zbus::Connection, but: Option<Kind>) -> bool {
    (crate::restartinto::aimed(conn).await.iter())
        .any(|a| matches!(a, Aimed::Set(t) if Some(t.kind()) != but))
}

/// `boot` as logind on `conn` offers it now: refused when logind no longer sets a target of its
/// kind or no longer lists its entry. A call that fails lets it through; setting it reports.
async fn target_now(conn: &zbus::Connection, mut boot: BootTarget) -> Result<BootTarget, Refused> {
    let proxy = match crate::restartinto::manager(conn).await {
        Ok(p) => p,
        Err(e) => {
            log::warn!("session end: restart target: {e}");
            return Ok(boot);
        }
    };
    let method = match boot.entry {
        Some(_) => "CanRebootToBootLoaderEntry",
        None => "CanRebootToFirmwareSetup",
    };
    match proxy.call::<_, _, String>(method, &()).await {
        Ok(answer) => {
            log::info!("session end: {method} says {answer:?}");
            boot.password = can_answer(&answer)? == Password::Yes;
        }
        Err(e) => {
            log::warn!("session end: {method}: {e}");
            return Ok(boot);
        }
    }
    if let Some(id) = &boot.entry {
        match proxy.get_property::<Vec<String>>("BootLoaderEntries").await {
            Ok(ids) if !ids.contains(id) => {
                return Err(Refused::Failed(tr!(
                    "pow-boot-entry-gone",
                    title = boot.title.as_str()
                )));
            }
            Ok(_) => {}
            Err(e) => log::warn!("session end: BootLoaderEntries: {e}"),
        }
    }
    Ok(boot)
}

#[expect(clippy::too_many_arguments)]
fn start(
    state: &mut State,
    goal: Goal,
    cmd: Option<String>,
    aim: Aim,
    updates: Updates,
    critical: bool,
    origin: Origin,
    password: Password,
) {
    if let Some(e) = state.ending.as_mut() {
        if !e.stage.critical() {
            log::info!("session end: now {goal:?}");
            e.goal = goal;
            e.cmd = cmd;
            e.aim = std::mem::replace(&mut e.aim, Aim::Clear).joined(aim);
            e.updates = updates;
            e.password = e.password.or(password);
        }
        feed(state, Event::Start { critical });
        // The box may lie under the window the user turned to.
        if let Some(i) = prompt_index(state) {
            state.raise_dialog(i);
        }
        return;
    }
    log::info!(
        "session end: {goal:?}{}",
        if critical { " (critical battery)" } else { "" }
    );
    // The apps a cancelled end is still to bring back are in the list it kept.
    state.session.kept = !state.session.returning.is_empty();
    state.powering.went_on = false;
    if state.locked_for(origin) {
        log::info!("session end: locked, nobody to ask");
        keep_session(state);
        let verb = cmd.as_deref().and_then(logind_verb).filter(|_| !critical);
        let on = move |state: &mut State| {
            go_on(state, goal, cmd, aim, updates, critical, password, critical);
        };
        match verb {
            Some(verb) => unless_held(state, Act::of(goal), verb, Box::new(on)),
            None => on(state),
        }
        return;
    }
    let (tx, rx) = channel::channel::<Report>();
    let reports = state
        .handle
        .insert_source(rx, |event, _, state| {
            if let channel::Event::Msg(r) = event {
                hear_report(state, r);
            }
        })
        .map_err(|e| log::warn!("session end: no report channel: {}", e.error))
        .ok();
    let ask_portal = asks_portal(&state.env, goal, crate::spawn::another_session_runs_reprise);
    let poll = match reports {
        Some(_) => spawn_poll(tx, ask_portal),
        None => None,
    };
    let no_reports = poll.is_none();
    state.ending = Some(Ending {
        goal,
        cmd,
        aim,
        updates,
        holders: None,
        overridden: Vec::new(),
        listed: Vec::new(),
        rows_added: None,
        reasons: Vec::new(),
        poll,
        timer: None,
        reports,
        stage: Stage::Idle,
        password,
        unasked: Vec::new(),
        drawn_from: None,
        parting: Parting {
            own_first: !ask_portal || no_reports,
            ..Parting::default()
        },
    });
    feed(state, Event::Start { critical });
    if ask_portal && !critical && !no_reports {
        unchecked_until_asked(state);
    }
    if no_reports {
        // Without the thread nothing is known to hold the session.
        if let Some(e) = state.ending.as_mut() {
            e.holders = Some(Vec::new());
        }
        feed(state, Event::NoReports);
    }
}

/// An end with no box is refused before it tears anything down. The read counts as a power action,
/// so what gives that up gives this up.
fn unless_held(state: &mut State, act: Act, verb: Verb, go: OnLoop) {
    let id = state.powering.begin();
    let spawned = state.spawn_job(move || {
        let read = zbus::block_on(async {
            let mut outage = Outage::default();
            let conn = connect(true, &mut outage).await?;
            logind_holders(&conn, verb.inhibited_by(), &mut outage).await
        });
        Box::new(move |state: &mut State| go_unless(state, id, act, held_first(read), go))
    });
    if !spawned {
        go_unless(state, id, act, Some(Refused::Internal), Box::new(|_| {}));
    }
}

/// The answer to the read `id` of [`unless_held`].
fn go_unless(state: &mut State, id: u64, act: Act, refused: Option<Refused>, go: OnLoop) {
    if !state.powering.answer(id) {
        log::info!("session end: {act:?} given up on before it began");
        return;
    }
    match refused {
        Some(why) => refuse(state, act, &why),
        None => go(state),
    }
}

/// Until a poll has asked the portal, the programs with a window count as unchecked, so a poll
/// that hangs shows the box at the deadline instead of closing them.
fn unchecked_until_asked(state: &mut State) {
    if !programs(state).is_empty() {
        let (held, unchecked) = (false, true);
        feed(state, Event::Report { held, unchecked });
    }
}

/// Feed `event` to the end under way and carry out what its stage says ([`machine::step`]).
fn feed(state: &mut State, event: Event) {
    let Some(e) = state.ending.as_mut() else {
        return;
    };
    let was = e.stage;
    let unchecked = unchecked_asking(e);
    let (stage, effects) = machine::step(was, event, std::time::Instant::now());
    if stage != was {
        log::info!("session end: {was:?} to {stage:?} on {event:?}");
    }
    e.stage = stage;
    for effect in effects {
        match effect {
            Effect::Arm(after) => arm(state, after),
            Effect::Prompt => sync_prompt(state),
            Effect::Overrule => overrule(state),
            Effect::Part => {
                if let Some(e) = state.ending.as_mut() {
                    e.parting.own_first |= unchecked;
                }
                start_parting(state);
            }
            Effect::Close => start_closing(state),
            Effect::AskWindows => ask_windows(state),
            Effect::AskAgain => ask_again(state),
            Effect::EndListed => end_listed(state),
            Effect::EndAll => end_all(state),
            Effect::Finish {
                override_inhibitors,
            } => finish(state, override_inhibitors, was.critical()),
            Effect::Stop => cancel(state),
        }
    }
}

/// What one poll heard: the holders, with `unchecked` that the portal could not be asked, so any
/// program with a window may have unsaved work, and with `logind_unread` that logind's inhibitors
/// could not be read.
struct Report {
    holders: Vec<Holder>,
    unchecked: bool,
    logind_unread: bool,
}

/// What the poll reported. An unchecked portal matters only while a program has a window. An
/// unread logind keeps the inhibitors last read, so a read that fails lets no listed hold go.
fn hear_report(state: &mut State, r: Report) {
    let unchecked = r.unchecked && !programs(state).is_empty();
    let Some(e) = state.ending.as_mut() else {
        return;
    };
    if !r.unchecked {
        e.reasons = (r.holders.iter())
            .filter(|h| !h.shutdown_only && h.pid.is_some())
            .cloned()
            .collect();
    }
    let mut holders = r.holders;
    if r.logind_unread {
        let last = e.holders.iter().flatten().filter(|h| h.shutdown_only);
        holders.extend(last.cloned());
    }
    let parting = matches!(e.stage, Stage::Parting { .. });
    if parting && !r.unchecked {
        // Let go of since End Now: the program is asked to close as any other, and holds anew.
        e.overridden
            .retain(|o| holders.iter().any(|h| same_holder(o, h)));
    }
    e.holders = Some(holders);
    // The closing's box lists logind's holds, which no program's window can let go of.
    let held = holds_now(e).any(|h| !parting || !h.shutdown_only);
    feed(state, Event::Report { held, unchecked });
}

/// The holds that keep `e` waiting: those its goal heeds, less those End Now overrode.
fn holds_now(e: &Ending) -> impl Iterator<Item = &Holder> {
    holding(e.holders.as_deref().unwrap_or(&[]), e.goal)
        .filter(|h| !e.overridden.iter().any(|o| same_holder(o, h)))
}

fn holding_now(e: &Ending) -> Vec<Holder> {
    holds_now(e).cloned().collect()
}

/// Whether `a` and `b` are one holder, whatever reason each gives: a holder that rewords its
/// hold takes a new one.
fn same_holder(a: &Holder, b: &Holder) -> bool {
    (a.who.as_str(), a.pid, a.shutdown_only) == (b.who.as_str(), b.pid, b.shutdown_only)
}

/// Arm the end's one deadline `after` from now, in place of the one armed.
fn arm(state: &mut State, after: Duration) {
    let Some(old) = state.ending.as_mut().map(|e| e.timer.take()) else {
        return;
    };
    if let Some(t) = old {
        state.handle.remove(t);
    }
    let timer = state
        .handle
        .insert_source(Timer::from_duration(after), |_, _, state| {
            if let Some(e) = state.ending.as_mut() {
                e.timer = None;
                feed(state, Event::Deadline);
            }
            TimeoutAction::Drop
        })
        .map_err(|e| log::warn!("session end: no timer: {}", e.error))
        .ok();
    armed(state, timer);
}

/// Keep the deadline `timer`; with none, a critical end, which nothing else bounds, forces now.
fn armed(state: &mut State, timer: Option<RegistrationToken>) {
    let Some(e) = state.ending.as_mut() else {
        return;
    };
    let force = timer.is_none() && e.stage.critical();
    e.timer = timer;
    if force {
        feed(state, Event::Deadline);
    }
}

/// The managed windows open now.
fn open_windows(state: &State) -> impl Iterator<Item = &crate::window::Window> {
    (state.windows.iter()).filter(|w| w.mapped && !w.override_redirect)
}

/// Keep the session for the next login, take the prompt down and ask the windows of the programs
/// that close first ([`Parting::stays`]) to close: only a close tells whether one of them has a
/// question.
fn start_parting(state: &mut State) {
    log::info!("session end: asking the programs that did not say what holds them to close");
    keep_session(state);
    if let Some(i) = prompt_index(state) {
        state.close_dialog_at(i);
    }
    let before: Vec<WindowId> = open_windows(state).map(|w| w.id).collect();
    let Some(e) = state.ending.as_ref() else {
        return;
    };
    let unasked = (before.iter().copied())
        .filter(|&w| !e.parting.stays(state.client_pid(w)))
        .collect();
    if let Some(e) = state.ending.as_mut() {
        e.parting.before = before;
        e.unasked = unasked;
        e.listed.clear();
        // Parting before any report (the asking's deadline) waits on no one.
        e.holders.get_or_insert_with(Vec::new);
    }
    take_up_unanswered(state);
    ask_windows(state);
}

/// Count the windows a cancelled end asked to close, and whose programs still have to answer
/// ([`may_ask_again`]), as asked by this one, and bring up the question one of them has open.
/// Reprise's own wait for their turn ([`Parting::stays`]).
fn take_up_unanswered(state: &mut State) {
    if state.unanswered.asked.is_empty() {
        return;
    }
    let Some(mut e) = state.ending.take() else {
        return;
    };
    let Unanswered { asked, boxes } = std::mem::take(&mut state.unanswered);
    let parting = matches!(e.stage, Stage::Parting { .. });
    let (later, now): (Vec<Asked>, Vec<Asked>) =
        (asked.into_iter()).partition(|a| parting && e.parting.stays(a.back.pid));
    // A box the user opened since the Cancel is no answer.
    let answer = |w: &WindowId| {
        boxes.contains(w) || state.win(*w).is_some_and(|x| x.answered_close.is_some())
    };
    e.parting.before.retain(|w| !answer(w));
    let before = e.parting.asked.len();
    (e.parting.asked).extend(now.into_iter().map(|a| Asked {
        used: a.used,
        ..Asked::of(state, a.back.window)
    }));
    let questions = questions(state, &e);
    let mut waited = e.parting.asked.split_off(before);
    waited.retain(|a| {
        !crate::session::closed(state, a.back.window) && !may_ask_again(state, &questions, a)
    });
    let asks = |q: &WindowId| {
        (waited.iter()).any(|a| question_of(state, &questions, a.back.pid) == Some(*q))
    };
    let question = questions.iter().rev().copied().find(asks);
    e.unasked
        .retain(|w| !waited.iter().any(|a| a.back.window == *w));
    e.parting.asked.extend(waited);
    state.unanswered = Unanswered {
        asked: later,
        boxes,
    };
    state.ending = Some(e);
    if let Some(q) = question {
        log::info!("session end: a program still asks since the cancelled end");
        state.activate_listed(q);
    }
}

/// Keep the session for the next login, take down the compositor's own boxes (the prompt
/// included), end the programs End Now overruled and ask every other window open now that was not
/// asked before to close ([`ask_windows`]).
fn start_closing(state: &mut State) {
    log::info!("session end: closing the programs");
    keep_session(state);
    // The windows are asked once the end is under way, so a program
    // already known to hang gets no End Program of its own.
    state.close_all_dialogs();
    let doomed = state.ending.as_ref().map(|e| doomed(state, e));
    for pid in doomed.unwrap_or_default() {
        log::info!("session end: ending holder pid {pid}");
        end_overruled(state, pid);
    }
    let open: Vec<WindowId> = open_windows(state).map(|w| w.id).collect();
    if let Some(e) = state.ending.as_mut() {
        let asked = |w: &WindowId| e.parting.asked.iter().any(|a| a.back.window == *w);
        let unasked = open.iter().copied().filter(|w| !asked(w)).collect();
        if e.parting.before.is_empty() {
            e.parting.before = open;
        }
        if let Some(poll) = &e.poll {
            let _ = poll.try_send(ClosingStarted);
        }
        e.unasked = unasked;
        e.listed.clear();
        // Closing before any report (the asking's deadline, a critical battery) waits on no one.
        e.holders.get_or_insert_with(Vec::new);
    }
    take_up_unanswered(state);
    ask_windows(state);
}

/// Keep the session as it is now for the next login: a Cancel before the windows close leaves
/// the saved session alone.
fn keep_session(state: &mut State) {
    crate::session::end(state);
    state.session.kept = true;
}

/// A window leaves while a signal ending the session waits for the loop: keep the session first,
/// as `quit` will, so the list holds the windows open as the signal came.
pub(crate) fn keep_if_signal_pending(state: &mut State) {
    if !state.session.kept && !crate::crash::is_ending() && crate::spawn::end_signal_pending() {
        keep_session(state);
    }
}

/// The processes End Now overruled that still hold the end: they are not asked to close, and end
/// as the closing begins.
fn doomed(state: &State, e: &Ending) -> Vec<i32> {
    if e.parting.overruled.is_empty() {
        return Vec::new();
    }
    let mut pids = holder_pids(&programs(state), &e.overridden);
    pids.retain(|p| e.parting.overruled.contains(p));
    pids
}

/// Ask the windows still unasked to close once the holders are known, all but those of a program
/// holding off log off ([`holds`]), which wait until it lets go or ends ([`doomed`]), those of one
/// asked before that has its question up, which wait until it is gone, and modal dialogs over
/// their program's windows ([`modal_over_own`]).
fn ask_windows(state: &mut State) {
    let Some(e) = state.ending.as_ref() else {
        return;
    };
    if e.holders.is_none() {
        return;
    }
    let held = holding_now(e);
    let doomed = doomed(state, e);
    let questions = questions(state, e);
    let asking: Vec<Option<i32>> = (e.parting.asked.iter().map(|a| a.back.pid))
        .filter(|&pid| question_of(state, &questions, pid).is_some())
        .collect();
    let Some(e) = state.ending.as_mut() else {
        return;
    };
    let mut unasked = std::mem::take(&mut e.unasked);
    unasked.retain(|&w| !crate::session::closed(state, w));
    let (wait, ask): (Vec<WindowId>, Vec<WindowId>) = unasked.into_iter().partition(|&w| {
        let p = Program {
            pid: state.client_pid(w),
            app_id: state.win(w).map(|x| x.app()).unwrap_or_default(),
            name: String::new(),
        };
        held.iter().any(|h| holds(h, &p))
            || p.pid.is_some_and(|p| doomed.contains(&p))
            || asking.contains(&p.pid)
    });
    if let Some(e) = state.ending.as_mut() {
        e.unasked = wait;
    }
    for w in ask {
        if modal_over_own(state, w) {
            continue;
        }
        let asked = Asked::of(state, w);
        if let Some(e) = state.ending.as_mut() {
            e.parting.asked.push(asked);
        }
        // A program's question comes up over the other windows with its own.
        state.note_close_asked(w);
        state.ask_close(w, true);
    }
}

/// Ask the open windows asked before once more whose program the user may have answered
/// ([`may_ask_again`]).
fn ask_again(state: &mut State) {
    let Some(e) = state.ending.as_ref() else {
        return;
    };
    let questions = questions(state, e);
    let again: Vec<WindowId> = (e.parting.asked.iter())
        .filter(|a| may_ask_again(state, &questions, a))
        .map(|a| a.back.window)
        .filter(|&w| !crate::session::closed(state, w))
        .collect();
    if let Some(e) = state.ending.as_mut() {
        e.parting.asked.retain(|a| !again.contains(&a.back.window));
        e.unasked.extend(again);
    }
    ask_windows(state);
}

/// Whether the user may have answered the program of `a` with Cancel: it put up a box, gone again,
/// or the user worked in it.
fn user_answered(state: &State, a: &Asked) -> bool {
    a.used || (state.win(a.back.window)).is_some_and(|x| x.close_asked.is_none())
}

/// Whether the window `a` may be asked to close once more: the user may have answered its program
/// ([`user_answered`]), which has none of the `questions` up. Any other is still to read the first
/// request or asks inside its own window, and would take a second one for an answer. An X11
/// program without a question is always asked: its input comes from Xwayland's client, so whether
/// the user worked in it is not known.
fn may_ask_again(state: &State, questions: &[WindowId], a: &Asked) -> bool {
    let w = a.back.window;
    (user_answered(state, a) || state.win(w).is_some_and(|x| x.x11().is_some()))
        && question_of(state, questions, state.client_pid(w)).is_none()
}

/// Whether `w` is a modal dialog over another window of its program. It is not asked to close:
/// a program takes that as its answer (Cancel), and the window under it, asked instead, drops the
/// request while the dialog is up, so the program stays listed with its question on screen.
fn modal_over_own(state: &State, w: WindowId) -> bool {
    let pid = state.client_pid(w);
    state.win(w).is_some_and(|x| x.is_modal())
        && (state.owner(w)).is_some_and(|o| pid.is_none() || state.client_pid(o) == pid)
}

pub fn tick(state: &mut State) {
    let Some(e) = state.ending.as_ref() else {
        return;
    };
    let done = e.holders.is_some()
        && match e.stage {
            Stage::Parting { .. } => {
                let doomed = doomed(state, e);
                holds_now(e).all(|h| h.shutdown_only)
                    && open_windows(state).all(|w| {
                        let pid = state.client_pid(w.id);
                        e.parting.stays(pid) || pid.is_some_and(|p| doomed.contains(&p))
                    })
            }
            _ => {
                holds_now(e).next().is_none()
                    && e.parting.rescuing == 0
                    && !crate::screenrecord::finishing(state)
                    && programs(state).is_empty()
            }
        };
    feed(state, Event::Tick { done });
}

/// Stop waiting on the portal holds the prompt lists; their processes behind its rows end once
/// every other program was asked ([`start_closing`]), so a Cancel until then finds them open. A
/// holder with no window is only no longer waited on. logind's holds stay.
fn overrule(state: &mut State) {
    let Some(e) = state.ending.as_ref() else {
        return;
    };
    let mut held = holding_now(e);
    held.retain(|h| !h.shutdown_only);
    let pids = listed_of(e, holder_pids(&programs(state), &held));
    if let Some(e) = state.ending.as_mut() {
        e.overridden.extend(held);
        e.parting.overruled.extend(pids);
    }
}

/// End the programs the prompt lists, but for the overruled ones, which end by themselves
/// ([`end_overruled`]).
fn end_listed(state: &mut State) {
    let Some(e) = state.ending.as_ref() else {
        return;
    };
    let doomed = doomed(state, e);
    let mut open: Vec<i32> = programs(state).iter().filter_map(|p| p.pid).collect();
    open.retain(|p| !doomed.contains(p));
    for pid in listed_of(e, open) {
        log::info!("session end: ending pid {pid}");
        end_pid(state, pid);
    }
}

/// End the overruled process `pid` once it had [`RESCUE`] to keep what it holds, which may be
/// newer than what the box listed; the closing waits for that.
fn end_overruled(state: &mut State, pid: i32) {
    let (Some(p), Some(e)) = (state.running_proc(pid), state.ending.as_mut()) else {
        return;
    };
    e.parting.rescuing += 1;
    let gone = |state: &mut State| {
        if let Some(e) = state.ending.as_mut() {
            e.parting.rescuing = e.parting.rescuing.saturating_sub(1);
        }
    };
    if !state.end_process_after(p, RESCUE, gone) {
        gone(state);
    }
}

/// End the running process `pid` behind a window.
fn end_pid(state: &mut State, pid: i32) {
    if let Some(p) = state.running_proc(pid) {
        state.end_process(p);
    }
}

/// The processes of `pids` behind rows `e`'s prompt drew.
fn listed_of(e: &Ending, pids: Vec<i32>) -> Vec<i32> {
    pids.into_iter().filter(|p| e.listed.contains(p)).collect()
}

/// The processes of `programs` the `listed` holders hold off the end in.
fn holder_pids(programs: &[Program], listed: &[Holder]) -> Vec<i32> {
    (programs.iter())
        .filter(|p| listed.iter().any(|h| holds(h, p)))
        .filter_map(|p| p.pid)
        .collect()
}

/// End every program with a window, also one whose connecting process exited while a child
/// holds its connection.
fn end_all(state: &mut State) {
    let mut procs = Vec::new();
    for w in (state.windows.iter()).filter(|w| w.mapped && !w.override_redirect) {
        if let Some(p) = state.proc_of(w.id)
            && !procs.contains(&p)
        {
            procs.push(p);
        }
    }
    for p in procs {
        log::info!("session end: ending pid {}", p.pid);
        state.end_process(p);
    }
}

/// The user started the desktop entry `id`: a Cancel does not start its closed program once more.
pub(crate) fn started_by_hand(state: &mut State, id: &reprisefs::apps::DesktopId) {
    let asked = state.ending.as_ref().map_or(&[][..], |e| &e.parting.asked);
    let back: Vec<WindowId> = (asked.iter().map(|a| &a.back))
        .chain(&state.session.returning)
        .filter(|r| crate::session::stands_in(state, id, r))
        .map(|r| r.window)
        .collect();
    if let Some(e) = state.ending.as_mut() {
        e.parting.asked.retain(|a| !back.contains(&a.back.window));
    }
    crate::session::taken_over(state, |r| back.contains(&r.window));
}

/// The user closes window `w`: they may have answered its program's question so.
pub(crate) fn closed_by_hand(state: &mut State, w: WindowId) {
    if nothing_asked(state) {
        return;
    }
    let pid = state.client_pid(w);
    worked_in(state, |r| r.window == w || pid.is_some() && r.pid == pid);
}

/// The user's press or key goes to `client`.
pub(crate) fn used(state: &mut State, client: Option<&Client>) {
    if nothing_asked(state) {
        return;
    }
    let pid = (client.and_then(|c| c.get_data::<crate::compositor::ClientState>()))
        .and_then(|d| d.peer_pid());
    worked_in(state, |r| pid.is_some() && r.pid == pid);
}

/// Whether no end under way or cancelled has asked a window to close.
fn nothing_asked(state: &State) -> bool {
    state.ending.is_none()
        && state.session.returning.is_empty()
        && state.unanswered.asked.is_empty()
}

/// The user worked in the program of the windows `of` picks: they may have answered it as it was
/// asked to close, and how one a cancelled end asked goes on is theirs from here on.
fn worked_in(state: &mut State, of: impl Fn(&Returning) -> bool) {
    let now = state.ending.as_mut().map(|e| &mut e.parting.asked);
    (state.unanswered.asked.iter_mut())
        .chain(now.into_iter().flatten())
        .filter(|a| of(&a.back))
        .for_each(|a| a.used = true);
    // Once an end went on, no key keeps a program that is closing open.
    if state.ending.is_none() && !state.powering.went_on {
        crate::session::taken_over(state, of);
    }
}

pub fn answer(state: &mut State, choice: Choice) {
    // A critical end's box has no Cancel; Escape or its close box leave it up.
    let critical = (state.ending.as_ref()).is_some_and(|e| e.stage.critical());
    if critical && choice == Choice::Cancel {
        return;
    }
    if let Choice::Show(row) = choice {
        show_row(state, row);
        return;
    }
    let fresh = |e: &Ending| (e.rows_added).is_some_and(|t| t.elapsed() < CONSENT_ARM);
    if choice == Choice::EndNow && state.ending.as_ref().is_some_and(fresh) {
        log::info!("session end: End Now right after a new row, ignored");
        return;
    }
    if choice == Choice::EndNow
        && let Some((act, why)) = state.ending.as_ref().and_then(known_refusal)
    {
        log::info!("session end: End Now over a hold it can't end: {why:?}");
        tell(state, act, &why);
        return;
    }
    if let Some(i) = prompt_index(state) {
        state.close_dialog_at(i);
    }
    match choice {
        Choice::EndNow => {
            log::info!("session end: End Now");
            feed(state, Event::EndNow);
        }
        Choice::Cancel => feed(state, Event::Cancel),
        Choice::Show(_) => {}
    }
}

/// End Now is refused before it ends a program for nothing. None for a custom command, which may
/// not go through logind.
fn known_refusal(e: &Ending) -> Option<(Act, Refused)> {
    if !matches!(e.stage, Stage::Closing { .. }) || e.stage.critical() {
        return None;
    }
    e.cmd.as_deref().and_then(logind_verb)?;
    let held: Vec<Holder> = holds_now(e).filter(|h| h.shutdown_only).cloned().collect();
    (!held.is_empty()).then(|| (Act::of(e.goal), Refused::Held(held)))
}

/// A cancelled end: nothing further is asked, the poll stops, the apps whose windows closed
/// because they were asked start again as at the next login, and the session saves resume. A
/// window still closing now counts too, but a program with a question up goes on or not as the
/// user answers that: it comes back only for the closed windows that named what they showed.
/// Nothing waits for one that was answered and is still open.
fn cancel(state: &mut State) {
    let Some(mut e) = state.ending.take() else {
        return;
    };
    log::info!("session end: cancelled");
    state.powering.went_on = false;
    stop_poll(state, &mut e);
    let questions = questions(state, &e);
    let mut returning = std::mem::take(&mut state.session.returning);
    let mut going = Vec::new();
    let asks = |r: &Returning| question_of(state, &questions, r.pid).is_some();
    let mut asked = std::mem::take(&mut e.parting.asked);
    let stays: Vec<Option<i32>> = (asked.iter())
        .filter(|a| !crate::session::closed(state, a.back.window) && user_answered(state, a))
        .map(|a| a.back.pid)
        .collect();
    for a in &mut asked {
        let goes = !asks(&a.back) && !stays.contains(&a.back.pid);
        going.extend(a.process.take().filter(|_| goes));
        returning.push(a.back.clone());
    }
    (returning.iter_mut().filter(|r| asks(r))).for_each(|r| r.take_over(state));
    state.unanswered.asked.extend(asked);
    state.unanswered.boxes.extend(questions);
    if returning.iter().all(|r| r.theirs) {
        returning.clear();
    }
    state.session.kept = !returning.is_empty();
    state.session.returning = returning;
    state.powering.going.extend(going);
    come_back(state);
}

/// Start the programs an end that did not happen closed again, once their processes are gone.
fn come_back(state: &mut State) {
    let going = std::mem::take(&mut state.powering.going);
    if state.session.returning.is_empty() {
        return;
    }
    // A program started while its last process is still going would hand over to that one.
    let waits = state.spawn_job(move || {
        let until = Instant::now() + GOING;
        while Instant::now() < until && !going.iter().all(crate::hang::exited) {
            std::thread::sleep(GOING_POLL);
        }
        Box::new(crate::session::bring_back)
    });
    if !waits {
        crate::session::bring_back(state);
    }
}

/// Go on with the end; `override_inhibitors` for a critical battery. What it closed comes back if
/// the computer stays on after all ([`resume`]).
fn finish(state: &mut State, override_inhibitors: bool, critical: bool) {
    let Some(mut e) = state.ending.take() else {
        return;
    };
    keep_session(state);
    stop_poll(state, &mut e);
    for a in std::mem::take(&mut e.parting.asked) {
        state.session.returning.push(a.back);
        state.powering.going.extend(a.process);
    }
    if let Some(i) = prompt_index(state) {
        state.close_dialog_at(i);
    }
    go_on(
        state,
        e.goal,
        e.cmd,
        e.aim,
        e.updates,
        override_inhibitors,
        e.password,
        critical,
    );
}

/// Wait for screenshot files under way, [`SAVE_SHOTS`] at most, fade the screen out, then end: stop
/// the compositor for Log Off, else run `cmd`. A `cmd` that asks for a password runs before the
/// fade, its prompt over the desktop, and the session winds down once the action is under way.
/// A lingering Stand By or Hibernate gives up, so its late failure brings nothing back.
#[expect(clippy::too_many_arguments)]
fn go_on(
    state: &mut State,
    goal: Goal,
    cmd: Option<String>,
    aim: Aim,
    updates: Updates,
    override_inhibitors: bool,
    password: Password,
    critical: bool,
) {
    crate::crash::ending();
    if critical || goal == Goal::LogOff {
        nothing_returns(state);
    }
    state.powering.went_on = true;
    state.powering.give_up_lingering();
    state.event_sound(repriseaudio::sounds::Event::Logout);
    let how = Run {
        override_inhibitors,
        unattended: critical,
        wind_down_for: None,
        faded: true,
        updates,
    };
    match cmd {
        Some(cmd) if password.asked(override_inhibitors) && prompts(state) => {
            log::info!("session end: {goal:?} runs {cmd:?} before the fade, for its password");
            crate::screenshot::when_saved(
                state,
                SAVE_SHOTS,
                Box::new(move |state| {
                    let how = Run {
                        wind_down_for: Some(goal),
                        faded: false,
                        ..how
                    };
                    attempt(state, Act::of(goal), cmd, aim, how);
                }),
            );
        }
        cmd => wind_down(
            state,
            goal,
            Box::new(move |state| act(state, goal, cmd, aim, how)),
        ),
    }
}

/// Fade the screen out, then run `end`. Remote clients hear the session logged off; `end` waits
/// for the server's answer, [`TELL_CLIENTS`] at most.
fn wind_down(state: &mut State, goal: Goal, end: OnLoop) {
    let powers_off = goal != Goal::LogOff;
    // A deferring session's Turn Off also ends the other session's clients.
    let server_ours = state.standby.rdp_on() || (powers_off && state.env.defers_user_units);
    let tells = crate::console::remote_side(state) || server_ours;
    let sounding = repriseaudio::sounds::playing();
    let wait = fade_out(state, !tells, !sounding, SAVE_SHOTS, end);
    if sounding {
        hear_out(state, &wait);
    }
    if !tells {
        return;
    }
    let told = Arc::clone(&wait);
    let why = match powers_off {
        true => crate::console::ClientsEnd::PoweredOff,
        false => crate::console::ClientsEnd::LoggedOff,
    };
    crate::console::end_clients_then(
        state,
        why,
        Box::new(move |state| arrive(&told, state, |w| w.told = true)),
    );
    let late = Arc::clone(&wait);
    let armed =
        (state.handle).insert_source(Timer::from_duration(TELL_CLIENTS), move |_, _, state| {
            arrive(&late, state, |w| w.told = true);
            TimeoutAction::Drop
        });
    if let Err(e) = armed {
        log::warn!("session end: no timer for the clients: {}", e.error);
        arrive(&wait, state, |w| w.told = true);
    }
}

/// Wait for screenshot files under way (`saves` at most) with the desktop up, then fade out; `end`
/// runs once the screen is black, the clients are `told` and the log off sound is `heard`.
fn fade_out(
    state: &mut State,
    told: bool,
    heard: bool,
    saves: Duration,
    end: OnLoop,
) -> Arc<Mutex<Wait>> {
    let wait = Arc::new(Mutex::new(Wait {
        faded: false,
        told,
        heard,
        end: Some(end),
    }));
    let faded = Arc::clone(&wait);
    crate::screenshot::when_saved(
        state,
        saves,
        Box::new(move |state| {
            crate::sessionfade::out(
                state,
                Box::new(move |state| arrive(&faded, state, |w| w.faded = true)),
            );
        }),
    );
    wait
}

/// A session end waiting for its fade, for the remote clients to hear of it and for the log off
/// sound to end.
struct Wait {
    faded: bool,
    told: bool,
    heard: bool,
    end: Option<OnLoop>,
}

/// The longest a session end waits for the log off sound once the screen is black.
const LOG_OFF_SOUND: Duration = Duration::from_secs(3);

/// Mark `wait` heard once the sound playing now ends.
fn hear_out(state: &mut State, wait: &Arc<Mutex<Wait>>) {
    let heard = Arc::clone(wait);
    let spawned = state.spawn_job(move || {
        repriseaudio::sounds::wait_quiet(LOG_OFF_SOUND);
        Box::new(move |state| arrive(&heard, state, |w| w.heard = true))
    });
    if !spawned {
        arrive(wait, state, |w| w.heard = true);
    }
}

/// Mark what arrived, then end once everything has.
fn arrive(wait: &Mutex<Wait>, state: &mut State, mark: impl FnOnce(&mut Wait)) {
    let end = {
        let mut w = wait.lock().unwrap_or_else(|e| e.into_inner());
        mark(&mut w);
        if w.faded && w.told && w.heard {
            w.end.take()
        } else {
            None
        }
    };
    if let Some(end) = end {
        end(state);
    }
}

/// End the session now, whatever is open (a SIGTERM, a GPU gone): keep the windows open now for the
/// next login, then, once screenshot files under way are written, fade out and stop the loop. The
/// power action under way is given up, so neither its answer nor its deadline brings the desktop
/// back.
pub fn quit(state: &mut State) {
    crate::crash::ending();
    // The signal that ends the session reaches its programs too, and their windows close.
    keep_session(state);
    // Its windows closing now would complete an end that still waits for them.
    if let Some(mut e) = state.ending.take_if(|e| !e.stage.critical()) {
        log::info!("session end: quitting gives up {:?}", e.goal);
        stop_poll(state, &mut e);
    }
    nothing_returns(state);
    if state.powering.give_up_all() {
        log::info!("session end: quitting gives up the power action under way");
        withdraw_prompts(state, true);
    }
    // A Turn Off fading out would still run its command at the black or on a repeat SIGINT.
    crate::sessionfade::drop_out_action(state);
    fade_out(
        state,
        true,
        true,
        SAVE_SHOTS,
        Box::new(|state| crate::offlineupdate::take_back_left(state, stop)),
    );
}

fn stop(state: &mut State) {
    state.signal.stop();
}

/// Withdraw, off the loop, the password prompts of a power action just given up on: one left open
/// under the fade would still run the action on a password typed blind. As the session is
/// `ending`, a prompt still on its way goes too; otherwise a retry's prompt must show.
fn withdraw_prompts(state: &mut State, ending: bool) {
    let bus = Arc::clone(&state.offline.bus);
    let spawned = state.spawn_job(move || {
        bus.withdraw(ending);
        Box::new(|_: &mut State| {})
    });
    if !spawned {
        log::warn!("session end: the power action's password prompts stay");
    }
}

fn act(state: &mut State, goal: Goal, cmd: Option<String>, aim: Aim, how: Run) {
    let Some(cmd) = cmd else {
        crate::offlineupdate::take_back_left(state, stop);
        return;
    };
    log::info!("session end: {goal:?} runs {cmd:?}");
    attempt(state, Act::of(goal), cmd, aim, how);
}

/// Put the computer to sleep with a `[power]` standby or hibernate `cmd` picked from a menu or a
/// dialog, closing nothing.
pub fn sleep(state: &mut State, act: Act, cmd: String) {
    let (aim, how) = sleep_run(state, act, false);
    sleep_with(state, act, cmd, aim, how);
}

/// [`sleep`] from the lid, idle or a power key, where nobody may see a box or a password prompt.
pub fn sleep_unattended(state: &mut State, act: Act, cmd: String) {
    let (aim, how) = sleep_run(state, act, true);
    sleep_with(state, act, cmd, aim, how);
}

/// Stand By leaves logind's restart target, as it starts no boot; Hibernate clears it.
fn sleep_run(state: &State, act: Act, unattended: bool) -> (Aim, Run) {
    let aim = match act {
        Act::StandBy => Aim::Leave,
        _ => Aim::Clear,
    };
    let how = Run {
        override_inhibitors: false,
        unattended,
        wind_down_for: None,
        faded: state.session_fade.darkens(),
        updates: Updates::Leave,
    };
    (aim, how)
}

fn sleep_with(state: &mut State, act: Act, cmd: String, aim: Aim, how: Run) {
    if cmd.trim().is_empty() {
        return;
    }
    // Past a Turn Off the screen is black, and only that one's end brings the desktop back.
    let p = &state.powering;
    if p.busy() || p.went_on || p.done.is_some() {
        log::info!("power: {act:?} while a power action is under way; ignored");
        return;
    }
    log::info!("power: {act:?} runs {cmd:?}");
    attempt(state, act, cmd, aim, how);
}

/// A power action, to go ahead with anyway after a restart target held it back ([`anyway`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Again {
    pub(crate) act: Act,
    pub(crate) cmd: String,
    pub(crate) updates: Updates,
}

/// The held-back box's go ahead: the action runs again as asked, leaving logind's restart target.
/// A Turn Off or Restart closes the programs again, as the desktop may have new ones by now.
pub fn anyway(state: &mut State, again: Again) {
    log::info!("session end: {:?} anyway", again.act);
    let goal = match again.act {
        Act::TurnOff => Goal::TurnOff,
        Act::Restart => Goal::Restart,
        Act::StandBy | Act::Hibernate => {
            let (_, how) = sleep_run(state, again.act, false);
            return sleep_with(state, again.act, again.cmd, Aim::Leave, how);
        }
    };
    check(
        state,
        goal,
        Some(again.cmd),
        Aim::Leave,
        again.updates,
        false,
        Origin::Desktop,
    );
}

/// The power actions run off the loop ([`attempt`]), one at a time. Each is numbered; one given up
/// on (it ran past [`ANSWER_WITHIN`], or a newer attempt, a critical battery or Log Off took over)
/// answers nothing.
#[derive(Default)]
pub struct Powering {
    /// The newest number handed out; a thread reads it to learn its attempt was given up on.
    newest: Arc<AtomicU64>,
    /// The attempt waiting for its answer.
    under_way: Option<u64>,
    /// The Turn Off or Restart that answered it is done, until [`DOWN_WITHIN`] shows whether the
    /// computer went down.
    done: Option<u64>,
    /// Custom Stand By and Hibernate commands still running past [`ANSWER_WITHIN`] ([`late`]).
    lingering: Vec<u64>,
    /// A refusal held back while the session ended ([`turned_down`], [`tell_when_back`]).
    untold: Option<(Act, Refused)>,
    /// A session end went on past its programs ([`go_on`]) and the desktop has not come back.
    pub(crate) went_on: bool,
    /// The processes of the windows in `session.returning`, still going ([`come_back`]).
    going: Vec<std::os::fd::OwnedFd>,
    /// The attempt [`late`] gave up on without knowing whether its trigger stands, as a Trigger or
    /// Cancel held the lock: its answer tells the user when the trigger stays.
    late_unsure: Option<u64>,
}

impl Powering {
    pub fn busy(&self) -> bool {
        self.under_way.is_some()
    }

    /// Number a new attempt, giving up on the one under way.
    fn begin(&mut self) -> u64 {
        self.done = None;
        self.give_up();
        let id = self.newest.fetch_add(1, Ordering::SeqCst) + 1;
        self.under_way = Some(id);
        id
    }

    /// Whether attempt `id` may still answer, which it no longer may.
    fn answer(&mut self, id: u64) -> bool {
        if let Some(i) = self.lingering.iter().position(|&n| n == id) {
            self.lingering.remove(i);
            return true;
        }
        self.under_way.take_if(|n| *n == id).is_some()
    }

    /// Give up on the attempt under way, if any.
    fn give_up(&mut self) -> bool {
        if self.under_way.take().is_none() {
            return false;
        }
        self.newest.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// [`Powering::give_up`], giving up the lingering commands too.
    fn give_up_all(&mut self) -> bool {
        self.done = None;
        let lingered = !self.lingering.is_empty();
        self.give_up_lingering();
        self.give_up() || lingered
    }

    fn give_up_lingering(&mut self) {
        self.lingering.clear();
    }

    /// Attempt `id`, under way, no longer holds the next one back but still answers.
    fn linger(&mut self, id: u64) {
        if self.under_way.take_if(|n| *n == id).is_some() {
            self.lingering.push(id);
        }
    }

    fn ticket(&self, id: u64) -> Ticket {
        Ticket {
            id,
            newest: Arc::clone(&self.newest),
        }
    }
}

/// An attempt as its thread sees it.
struct Ticket {
    id: u64,
    newest: Arc<AtomicU64>,
}

impl Ticket {
    /// Whether the attempt is still the newest.
    fn still(&self) -> bool {
        self.newest.load(Ordering::SeqCst) == self.id
    }
}

/// How an [`attempt`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    override_inhibitors: bool,
    /// Nobody answers (a critical battery, a Hibernate from the lid): a restart target clears
    /// without a prompt and holds nothing back.
    unattended: bool,
    /// The session winds down for this goal once the action is under way.
    wind_down_for: Option<Goal>,
    /// The screen is faded out, where a password prompt would not show.
    faded: bool,
    updates: Updates,
}

#[cfg(test)]
thread_local! {
    /// How each power attempt on this thread ran.
    static ATTEMPTED: std::cell::RefCell<Vec<Run>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// How long a power action may take to answer before Reprise gives up on it ([`late`]): logind
/// stops waiting for a password after 25 s a call, and a Restart Into makes up to three.
const ANSWER_WITHIN: Duration = Duration::from_secs(120);

/// How long the session waits, its programs closed and the screen black, for a Turn Off or Restart
/// that answered it is done.
const DOWN_WITHIN: Duration = match cfg!(test) {
    true => Duration::from_millis(100),
    false => ANSWER_WITHIN,
};

/// Attempt `id` answered that `act` is done: bring the desktop back if the session still runs
/// after [`DOWN_WITHIN`], as when a command ends well and turns nothing off.
fn await_down(state: &mut State, id: u64, act: Act, updates: Updates) {
    state.powering.done = Some(id);
    let timer = Timer::from_duration(DOWN_WITHIN);
    let armed = state.handle.insert_source(timer, move |_, _, state| {
        if state.powering.done == Some(id) {
            still_up(state, id, act, updates);
        }
        TimeoutAction::Drop
    });
    if let Err(e) = armed {
        log::warn!(
            "session end: no timer for a {act:?} that is done: {}",
            e.error
        );
    }
}

/// An install's trigger is no longer in `offline.made` once its action answered, so PackageKit is
/// asked whether it stands.
fn still_up(state: &mut State, id: u64, act: Act, updates: Updates) {
    if updates != Updates::Install {
        return not_down(state, id, act, false);
    }
    let bus = Arc::clone(&state.offline.bus);
    let spawned = state.spawn_job(move || {
        let stays = bus.status().is_some_and(|s| s.triggered);
        Box::new(move |state: &mut State| not_down(state, id, act, stays))
    });
    if !spawned {
        not_down(state, id, act, false);
    }
}

/// The command has answered, so the session no longer counts as ending; the last list stands until
/// a window is saved, as the desktop is empty.
fn not_down(state: &mut State, id: u64, act: Act, update_stays: bool) {
    if state.powering.done.take_if(|n| *n == id).is_none() {
        return;
    }
    crate::crash::not_ending();
    state.session.gave_up = true;
    if state.ending.is_none() {
        state.session.kept = false;
        state.session.owe();
    }
    let why = match update_stays {
        true => Refused::Stays(Some(Box::new(Refused::Late))),
        false => Refused::Late,
    };
    refuse(state, act, &why);
}

/// Run `cmd` off the loop, on logind when it names a logind action, after doing `aim` with
/// logind's restart target, then [`answered`].
fn attempt(state: &mut State, act: Act, cmd: String, aim: Aim, how: Run) {
    #[cfg(test)]
    ATTEMPTED.with_borrow_mut(|a| a.push(how));
    let env = state.env.clone();
    let interactive = prompts(state) && !how.faded;
    let id = state.powering.begin();
    let ticket = state.powering.ticket(id);
    let lingers = matches!(act, Act::StandBy | Act::Hibernate) && logind_verb(&cmd).is_none();
    let deadline =
        (state.handle).insert_source(Timer::from_duration(ANSWER_WITHIN), move |_, _, state| {
            late(state, id, act, lingers);
            TimeoutAction::Drop
        });
    if let Err(e) = deadline {
        log::warn!("session end: no deadline for {act:?}: {}", e.error);
    }
    let again = Again {
        act,
        cmd: cmd.clone(),
        updates: how.updates,
    };
    let (bus, made) = (Arc::clone(&state.offline.bus), state.offline.made.clone());
    let spawned = state.spawn_job(move || {
        let failed = unpanicked(|| {
            // A prompt before it (a restart target's clear) may have been answered after the
            // attempt was given up on.
            let power = || match logind_verb(&cmd) {
                _ if !ticket.still() => Some(Failed::Dismissed),
                Some(verb) => zbus::block_on(call(verb, how.override_inhibitors, interactive)),
                None => run(&cmd, &env, STDERR_AFTER_EXIT).map(Failed::Refused),
            };
            let still = || ticket.still();
            let go = || updating(&*bus, &made, id, how.updates, interactive, &still, power);
            match aim {
                Aim::Into(boot) => {
                    elsewhere(&*bus, &made, id, how.updates, &boot).or_else(
                        || match zbus::block_on(zbus::Connection::system()) {
                            Ok(conn) => restart_into(&conn, &boot, interactive, &ticket, go),
                            Err(e) => Some(Failed::Refused(Refused::Failed(e.to_string()))),
                        },
                    )
                }
                Aim::Clear => match clear_set(interactive && !how.unattended, how.unattended) {
                    Some(title) => Some(Failed::Aimed(title)),
                    None => go(),
                },
                Aim::Leave if how.updates == Updates::Install => match still_set() {
                    Some(title) => Some(Failed::Aimed(title)),
                    None => go(),
                },
                Aim::Leave => go(),
            }
        });
        Box::new(move |state: &mut State| answered(state, id, again, failed, how.wind_down_for))
    });
    if !spawned {
        state.powering.answer(id);
        refuse(state, act, &Refused::Internal);
    }
}

/// Before a Restart Into aims at `boot`, take back a trigger an earlier attempt left: an update
/// must not install into a boot that goes elsewhere, so one that stays holds the restart back. One
/// kept for a shutdown under way stops the restart, as that shutdown installs it.
fn elsewhere(
    bus: &dyn crate::offlineupdate::Bus,
    made: &crate::offlineupdate::Made,
    id: u64,
    updates: Updates,
    boot: &BootTarget,
) -> Option<Failed> {
    use crate::offlineupdate::Left;
    if updates != Updates::Leave {
        return None;
    }
    match made.take_back(bus, Some(id)) {
        Left::Nothing => None,
        Left::Stays => Some(Failed::Updates(Some(Pick {
            title: boot.title.clone(),
            cleared: true,
        }))),
        Left::Down => Some(Failed::Down),
    }
}

/// [`crate::offlineupdate::around`] attempt `id`'s `power` with the prepared update as `updates`
/// asks.
fn updating(
    bus: &dyn crate::offlineupdate::Bus,
    made: &crate::offlineupdate::Made,
    id: u64,
    updates: Updates,
    interactive: bool,
    still: &dyn Fn() -> bool,
    power: impl FnOnce() -> Option<Failed>,
) -> Option<Failed> {
    use crate::offlineupdate::Held;
    match crate::offlineupdate::around(bus, made, id, updates, interactive, still, power) {
        Ok(failed) => failed,
        Err(Held::Dismissed) => Some(Failed::Dismissed),
        Err(Held::NotSet(why)) => Some(Failed::Refused(Refused::Failed(not_set(&why)))),
        Err(Held::StillSet) => Some(Failed::Updates(None)),
        Err(Held::GivenUpStays) => Some(Failed::Refused(Refused::Stays(None))),
        Err(Held::Stays(failed)) => Some(Failed::Refused(Refused::Stays(match failed {
            Failed::Refused(why) => Some(Box::new(why)),
            _ => None,
        }))),
    }
}

/// The title of a restart target logind on the system bus holds, which an update must not
/// install into.
fn still_set() -> Option<String> {
    let conn = zbus::block_on(zbus::Connection::system()).ok()?;
    let aimed = zbus::block_on(crate::restartinto::aimed(&conn));
    aimed.into_iter().find_map(|a| match a {
        Aimed::Set(t) => Some(t.title),
        Aimed::Unknown(_) => None,
    })
}

/// `work`'s answer, or a refusal when it panics, so the attempt still answers.
fn unpanicked(work: impl FnOnce() -> Option<Failed>) -> Option<Failed> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| {
        log::error!("session end: a power action panicked");
        Some(Failed::Refused(Refused::Internal))
    })
}

/// Attempt `id` ran past [`ANSWER_WITHIN`]: unless it answered, give up on it and refuse, saying
/// so when the update's trigger it made stands, which then stays as another program's would
/// ([`crate::offlineupdate::Made::hand_over`]); its answer says so when that was not yet known
/// ([`answered`]). Its password prompts are withdrawn, as answering one would still run the
/// action. One that `lingers`, a custom Stand By or Hibernate command, may wait on purpose (a
/// locker, the resume): it only stops holding the next action back, and a failure still shows.
fn late(state: &mut State, id: u64, act: Act, lingers: bool) {
    if state.powering.under_way != Some(id) {
        return;
    }
    if lingers {
        log::info!("power: {act:?} still runs after {ANSWER_WITHIN:?}");
        state.powering.linger(id);
        return;
    }
    state.powering.give_up();
    withdraw_prompts(state, false);
    let why = match state.offline.made.hand_over(id) {
        Some(true) => Refused::Stays(Some(Box::new(Refused::Late))),
        Some(false) => Refused::Late,
        None => {
            state.powering.late_unsure = Some(id);
            Refused::Late
        }
    };
    refuse(state, act, &why);
}

/// [`clear`] on the system bus. logind out of reach clears nothing and holds nothing back.
fn clear_set(interactive: bool, regardless: bool) -> Option<String> {
    match zbus::block_on(zbus::Connection::system()) {
        Ok(conn) => zbus::block_on(clear(&conn, None, interactive, regardless)),
        Err(e) => {
            log::warn!("session end: restart target: {e}");
            None
        }
    }
}

/// Clear the restart targets logind on `conn` holds but one of kind `but`, with a password prompt
/// when `interactive`; the title of the first set that would not clear, unless the action goes
/// ahead `regardless`. A kind logind could not read is cleared too, and holds nothing back.
async fn clear(
    conn: &zbus::Connection,
    but: Option<Kind>,
    interactive: bool,
    regardless: bool,
) -> Option<String> {
    for a in crate::restartinto::aimed(conn).await {
        let kind = a.kind();
        if Some(kind) == but {
            continue;
        }
        match crate::restartinto::unaim(conn, kind, interactive).await {
            Ok(()) => log::info!("session end: cleared the restart target {a:?}"),
            Err(e) => {
                log::warn!("session end: clearing the restart target {a:?}: {e}");
                if let Aimed::Set(t) = a
                    && !regardless
                {
                    return Some(t.title);
                }
            }
        }
    }
    None
}

/// Clear a target of the other kind logind on `conn` holds (a firmware flag wins over an entry, and
/// an entry left after Firmware Setup would boot once), set `boot`, then `reboot` unless the attempt
/// was given up on. A reboot that does not happen clears it again, prompting as the set did unless
/// given up on by then or its own prompt was dismissed; one that won't clear stays with logind,
/// where the next power action finds it.
fn restart_into(
    conn: &zbus::Connection,
    boot: &BootTarget,
    interactive: bool,
    ticket: &Ticket,
    reboot: impl FnOnce() -> Option<Failed>,
) -> Option<Failed> {
    if let Some(title) = zbus::block_on(clear(conn, Some(boot.kind()), interactive, false)) {
        return Some(Failed::Aimed(title));
    }
    if let Err(e) = zbus::block_on(crate::restartinto::aim(conn, boot, interactive)) {
        log::warn!("session end: restart into {:?}: {e}", boot.entry);
        let dismissed = || interactive && reprisebus::polkit::dismissed();
        return Some(failure(&e, dismissed).map_or(Failed::Dismissed, Failed::Refused));
    }
    let failed = match ticket.still() {
        true => reboot()?,
        false => {
            log::info!("session end: restart into {:?} given up on", boot.entry);
            Failed::Dismissed
        }
    };
    let interactive = interactive && ticket.still() && failed != Failed::Dismissed;
    let cleared = match zbus::block_on(crate::restartinto::unaim(conn, boot.kind(), interactive)) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("session end: clearing the restart target: {e}");
            false
        }
    };
    Some(match failed {
        Failed::Updates(None) => Failed::Updates(Some(Pick {
            title: boot.title.clone(),
            cleared,
        })),
        failed => failed,
    })
}

/// A refusal shows a message box; a dismissed password prompt brings the session back without
/// one; a restart target or an offline update that would not clear asks whether to go ahead
/// `again` ([`hold_back`]). An action under way winds the session down for `wind_down_for`. An attempt given up on answers
/// nothing, but for a [`late`] one whose trigger turned out to stay.
fn answered(
    state: &mut State,
    id: u64,
    again: Again,
    failed: Option<Failed>,
    wind_down_for: Option<Goal>,
) {
    let act = again.act;
    if !state.powering.answer(id) {
        log::info!("session end: {act:?} given up on answered {failed:?}");
        let unsure = state.powering.late_unsure.take_if(|n| *n == id).is_some();
        if let Some(Failed::Refused(why @ Refused::Stays(_))) = failed
            && unsure
        {
            tell_when_back(state, act, why);
        }
        return;
    }
    match failed {
        None => {
            if matches!(act, Act::TurnOff | Act::Restart) {
                await_down(state, id, act, again.updates);
            }
            if let Some(goal) = wind_down_for {
                wind_down(state, goal, Box::new(|_| {}));
            }
        }
        Some(Failed::Dismissed) => {
            log::info!("session end: {act:?} password prompt dismissed");
            resume(state, act);
        }
        Some(Failed::Aimed(title)) => {
            let mut set = aimed_text(&title);
            // An update must not install into a boot that goes elsewhere.
            let updates = match again.updates {
                Updates::Install => {
                    set.push(' ');
                    set.push_str(&tr!("pow-updates-install-later"));
                    Updates::Skip
                }
                u => u,
            };
            hold_back(state, &set, Again { updates, ..again });
        }
        Some(Failed::Updates(into)) => {
            let again = Again {
                updates: Updates::Leave,
                ..again
            };
            hold_back(state, &updates_set(into.as_ref()), again);
        }
        Some(Failed::Refused(why)) => refuse(state, act, &why),
        // No box over the shutdown, and the session an earlier end saved stays saved.
        Some(Failed::Down) => {
            log::info!("session end: {act:?} stops: the computer is going down");
            back_empty(state);
        }
    }
}

/// [`tell`] now, or once the desktop comes back ([`back`]) while a power action or a session end
/// is under way or the screen fades out.
fn tell_when_back(state: &mut State, act: Act, why: Refused) {
    let p = &state.powering;
    match p.busy() || p.went_on || state.ending.is_some() || state.session_fade.darkens() {
        true => state.powering.untold = Some((act, why)),
        false => tell(state, act, &why),
    }
}

/// Asks whether to go ahead with `again`. The programs the end closed come back once the box is
/// gone ([`held_box_gone`]).
fn hold_back(state: &mut State, set: &str, again: Again) {
    log::warn!("session end: {:?} held back: {set:?}", again.act);
    let act = again.act;
    desktop_back(state, act);
    let lock = format!("{}\n\n{set}", tr!("pow-could-not", action = act.on("the")));
    crate::lockview::refused(state, lock);
    let text = format!(
        "{set}\n\n{}",
        tr!("pow-do-you-want", action = act.on("the"))
    );
    let d = crate::dialog::Dialog::power_anyway(&act.title(), text, &act.anyway(), again);
    state.open_dialog(d);
    let boxes = state.dialogs.views.iter().map(|v| &v.dialog);
    // With no output no box opens, and none answers.
    if !boxes.chain(&state.dialogs.held).any(|d| d.asks_anyway()) {
        held_box_gone(state);
    }
}

/// The box of [`hold_back`] went without its go ahead: what the end closed comes back, unless
/// another end took it over.
pub(crate) fn held_box_gone(state: &mut State) {
    if state.ending.is_none() && !state.powering.went_on && !crate::crash::is_ending() {
        come_back(state);
    }
}

/// A trigger another program made that the user unticked would not cancel. Going ahead anyway
/// is a plain Restart, which starts the Restart Into's pick `into` only when it was not cleared.
fn updates_set(into: Option<&Pick>) -> String {
    let set = tr!("pow-updates-set");
    match into {
        Some(Pick {
            title,
            cleared: true,
        }) => tr!("pow-updates-set-cleared", set = set, title = title.as_str()),
        Some(Pick {
            title,
            cleared: false,
        }) => tr!("pow-updates-set-pending", set = set, title = title.as_str()),
        None => set,
    }
}

fn aimed_text(title: &str) -> String {
    tr!("pow-aimed", title = title)
}

/// Whether polkit may ask for a password: not while the session is locked, where its prompt
/// would map under the lock and the screen would stay faded out waiting for it.
fn prompts(state: &State) -> bool {
    !state.console_locked()
}

/// What a refusal's message box names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    TurnOff,
    Restart,
    StandBy,
    Hibernate,
}

impl Act {
    fn of(goal: Goal) -> Act {
        match goal {
            Goal::Restart => Act::Restart,
            Goal::TurnOff | Goal::LogOff => Act::TurnOff,
        }
    }

    fn title(self) -> String {
        match self {
            Act::TurnOff => tr!("pow-act-title-turn-off"),
            Act::Restart => tr!("pow-act-title-restart"),
            Act::StandBy => tr!("pow-act-title-stand-by"),
            Act::Hibernate => tr!("pow-act-title-hibernate"),
        }
    }

    /// The action done to `the` computer ("this", "the").
    fn on(self, the: &str) -> String {
        match self {
            Act::TurnOff => tr!("pow-act-on-turn-off", the = the),
            Act::Restart => tr!("pow-act-on-restart", the = the),
            Act::StandBy => tr!("pow-act-on-stand-by", the = the),
            Act::Hibernate => tr!("pow-act-on-hibernate", the = the),
        }
    }

    fn anyway(self) -> String {
        match self {
            Act::TurnOff => tr!("pow-act-anyway-turn-off"),
            Act::Restart => tr!("pow-act-anyway-restart"),
            Act::StandBy => tr!("pow-act-anyway-stand-by"),
            Act::Hibernate => tr!("pow-act-anyway-hibernate"),
        }
    }
}

/// How a power action did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failed {
    Dismissed,
    Refused(Refused),
    /// The restart target titled here is set and would not clear.
    Aimed(String),
    /// An update set to install would not cancel: one the user unticked, or one an earlier attempt
    /// left before a Restart Into. The Restart Into's target, if any.
    Updates(Option<Pick>),
    /// The computer is going down, and a trigger an earlier attempt left stays for it.
    Down,
}

/// A Restart Into's target after its reboot did not happen, and whether it was cleared again.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pick {
    title: String,
    cleared: bool,
}

/// Why the computer stayed up.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Refused {
    NotAllowed,
    Unsupported,
    Held(Vec<Holder>),
    Failed(String),
    /// No answer came within [`ANSWER_WITHIN`].
    Late,
    /// Reprise itself failed: the attempt panicked, or its thread did not start.
    Internal,
    /// The action failed, for this reason when it was refused, and the update set to install for it
    /// could not be taken back.
    Stays(Option<Box<Refused>>),
}

/// The session goes on after a power action that did not happen, with the programs it closed.
fn resume(state: &mut State, act: Act) {
    desktop_back(state, act);
    if matches!(act, Act::TurnOff | Act::Restart) {
        come_back(state);
    }
}

/// [`resume`] but for the programs: while some are to come back, the kept session stands.
fn desktop_back(state: &mut State, act: Act) {
    if matches!(act, Act::TurnOff | Act::Restart) {
        crate::crash::not_ending();
        state.session.kept = !state.session.returning.is_empty();
    }
    back(state);
}

/// What the end closed stays closed.
fn nothing_returns(state: &mut State) {
    state.session.returning.clear();
    state.powering.going.clear();
}

/// Bring the desktop back, with the refusal of an end that joined one gone on ([`turned_down`]).
fn back(state: &mut State) {
    state.powering.went_on = false;
    crate::sessionfade::restore(state);
    if let Some((act, why)) = state.powering.untold.take() {
        tell(state, act, &why);
    }
}

/// Bring the desktop back without the programs, as the computer may still go down.
fn back_empty(state: &mut State) {
    nothing_returns(state);
    back(state);
}

fn refuse(state: &mut State, act: Act, why: &Refused) {
    log::warn!("session end: {act:?} refused: {why:?}");
    match why {
        // The action may still go through, and the session stays saved as it ended.
        Refused::Late => back_empty(state),
        Refused::Stays(Some(w)) if **w == Refused::Late => back_empty(state),
        _ => resume(state, act),
    }
    tell(state, act, why);
}

/// Show why `act` did not happen, on the lock and in a message box.
fn tell(state: &mut State, act: Act, why: &Refused) {
    crate::lockview::refused(state, refusal_text(act, &unnamed(why)));
    state.open_dialog(crate::dialog::Dialog::error(
        &act.title(),
        refusal_text(act, why),
    ));
}

/// `why` for the lock, which anyone at the computer reads: it names no program and quotes no
/// command's error.
fn unnamed(why: &Refused) -> Refused {
    match why {
        Refused::Held(_) => Refused::Held(Vec::new()),
        Refused::Failed(_) => Refused::Failed(lock_failed()),
        Refused::Stays(why) => Refused::Stays(why.as_deref().map(|w| Box::new(unnamed(w)))),
        why => why.clone(),
    }
}

/// What the lock shows for a failed command or call; the dialog under it keeps the error.
fn lock_failed() -> String {
    tr!("pow-lock-failed")
}

fn refusal_text(act: Act, why: &Refused) -> String {
    format!(
        "{}\n\n{}",
        tr!("pow-could-not", action = act.on("the")),
        reason(act, why)
    )
}

fn reason(act: Act, why: &Refused) -> String {
    match why {
        Refused::NotAllowed => tr!("pow-not-allowed", action = act.on("this")),
        Refused::Unsupported => tr!("pow-unsupported"),
        Refused::Held(holders) if holders.is_empty() => tr!("pow-held-unnamed"),
        Refused::Held(holders) => {
            let mut text = tr!("pow-held");
            for h in holders {
                text.push('\n');
                text.push_str(&h.who);
                if !h.why.is_empty() {
                    text.push_str(": ");
                    text.push_str(&h.why);
                }
            }
            text
        }
        Refused::Failed(m) => m.clone(),
        Refused::Late => tr!(
            "pow-late",
            minutes = (ANSWER_WITHIN.as_secs() / 60).to_string()
        ),
        Refused::Internal => tr!("pow-internal"),
        Refused::Stays(None) => tr!("pow-updates-stay"),
        Refused::Stays(Some(why)) => format!("{}\n\n{}", reason(act, why), tr!("pow-updates-stay")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    PowerOff,
    Reboot,
    Suspend,
    Hibernate,
}

impl Verb {
    fn can(self) -> &'static str {
        match self {
            Verb::PowerOff => "CanPowerOff",
            Verb::Reboot => "CanReboot",
            Verb::Suspend => "CanSuspend",
            Verb::Hibernate => "CanHibernate",
        }
    }

    fn method(self) -> &'static str {
        match self {
            Verb::PowerOff => "PowerOff",
            Verb::Reboot => "Reboot",
            Verb::Suspend => "Suspend",
            Verb::Hibernate => "Hibernate",
        }
    }

    fn method_with_flags(self) -> &'static str {
        match self {
            Verb::PowerOff => "PowerOffWithFlags",
            Verb::Reboot => "RebootWithFlags",
            Verb::Suspend => "SuspendWithFlags",
            Verb::Hibernate => "HibernateWithFlags",
        }
    }

    /// The inhibitor `what` that blocks this action.
    fn inhibited_by(self) -> &'static str {
        match self {
            Verb::PowerOff | Verb::Reboot => "shutdown",
            Verb::Suspend | Verb::Hibernate => "sleep",
        }
    }
}

/// The logind action `cmd` is when it says exactly `systemctl` or `loginctl`
/// with `poweroff`, `reboot`, `suspend` or `hibernate`; logind is then called directly, so polkit
/// sees the compositor and a dismissed prompt can be told apart.
fn logind_verb(cmd: &str) -> Option<Verb> {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let [program, verb] = words[..] else {
        return None;
    };
    let name = program.rsplit('/').next()?;
    if name != "systemctl" && name != "loginctl" {
        return None;
    }
    match verb {
        "poweroff" => Some(Verb::PowerOff),
        "reboot" => Some(Verb::Reboot),
        "suspend" => Some(Verb::Suspend),
        "hibernate" => Some(Verb::Hibernate),
        _ => None,
    }
}

/// A command that is not logind's own may hibernate where logind cannot.
pub fn hibernates_by_logind(cmd: &str) -> bool {
    logind_verb(cmd) == Some(Verb::Hibernate)
}

/// Whether polkit asks for a password before a logind action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Password {
    No,
    Yes,
    /// Only to ignore the inhibitors, as a critical battery does.
    OverInhibitors,
}

impl Password {
    /// A Restart Into target polkit guards asks for the password up front, as the action would,
    /// and so does a target logind holds (`set`), whose clear may.
    fn with(self, aim: &Aim, set: bool) -> Password {
        match aim {
            Aim::Into(b) if b.password => Password::Yes,
            _ if set => Password::Yes,
            _ => self,
        }
    }

    /// The stronger of two ends' requirements, for an end that joins one under way.
    fn or(self, other: Password) -> Password {
        match (self, other) {
            (Password::Yes, _) | (_, Password::Yes) => Password::Yes,
            (Password::OverInhibitors, _) | (_, Password::OverInhibitors) => {
                Password::OverInhibitors
            }
            _ => Password::No,
        }
    }

    fn asked(self, override_inhibitors: bool) -> bool {
        match self {
            Password::No => false,
            Password::Yes => true,
            Password::OverInhibitors => override_inhibitors,
        }
    }
}

/// logind's `Can*` answer: a refusal, else whether a password is asked. `inhibited` goes ahead,
/// its holders listed by the prompt.
fn can_answer(answer: &str) -> Result<Password, Refused> {
    match answer {
        "yes" => Ok(Password::No),
        "challenge" => Ok(Password::Yes),
        "inhibited" => Ok(Password::OverInhibitors),
        "na" => Err(Refused::Unsupported),
        _ => Err(Refused::NotAllowed),
    }
}

/// A refusal names the shutdown inhibitors, when there are any.
async fn with_holders(conn: &zbus::Connection, verb: Verb, why: Refused) -> Refused {
    if !matches!(why, Refused::NotAllowed | Refused::Held(_)) {
        return why;
    }
    let holders = (logind_holders(conn, verb.inhibited_by(), &mut Outage::default()).await)
        .unwrap_or_default();
    if holders.is_empty() {
        why
    } else {
        Refused::Held(holders)
    }
}

/// A call that fails lets the end go ahead: the action itself reports.
async fn can(conn: &zbus::Connection, verb: Verb) -> Result<Password, Refused> {
    let reply = conn
        .call_method(
            Some(LOGIND),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            verb.can(),
            &(),
        )
        .await
        .and_then(|m| m.body().deserialize::<String>());
    match reply {
        Ok(answer) => {
            log::info!("session end: {} says {answer:?}", verb.can());
            match can_answer(&answer) {
                Ok(password) => Ok(password),
                Err(why) => Err(with_holders(conn, verb, why).await),
            }
        }
        Err(e) => {
            log::warn!("session end: {}: {e}", verb.can());
            Ok(Password::No)
        }
    }
}

/// `SD_LOGIND_SKIP_INHIBITORS` from org.freedesktop.login1(5): bypasses
/// block inhibitors, subject to polkit's `*-ignore-inhibit`.
const SKIP_INHIBITORS: u64 = 1 << 4;

fn logind_flags(override_inhibitors: bool) -> u64 {
    if override_inhibitors {
        SKIP_INHIBITORS
    } else {
        0
    }
}

/// A logind without `*WithFlags` (before 248) or without the skip flag
/// (before 257); the plain call lets polkit decide on the inhibitors there.
fn too_old_for_flags(e: &zbus::Error) -> bool {
    matches!(
        reprisebus::error::name(e).as_deref(),
        Some("org.freedesktop.DBus.Error.UnknownMethod" | "org.freedesktop.DBus.Error.InvalidArgs")
    )
}

async fn call(verb: Verb, override_inhibitors: bool, interactive: bool) -> Option<Failed> {
    let conn = match zbus::Connection::system().await {
        Ok(c) => c,
        Err(e) => return Some(Failed::Refused(Refused::Failed(e.to_string()))),
    };
    // logind before 257 lets the owner's own block through and may ask polkit to ignore one, so
    // only a critical battery's call goes on over a hold Reprise can see, or can't read.
    if !override_inhibitors
        && let Some(why) =
            held_first(logind_holders(&conn, verb.inhibited_by(), &mut Outage::default()).await)
    {
        return Some(Failed::Refused(why));
    }
    let call = async {
        let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(&conn)
            .destination(LOGIND)
            .path(LOGIND_PATH)
            .interface(LOGIND_MANAGER)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        let auth = match interactive {
            true => zbus::proxy::MethodFlags::ALLOW_INTERACTIVE_AUTH,
            false => zbus::proxy::MethodFlags::empty(),
        };
        let flags = logind_flags(override_inhibitors);
        match proxy
            .call_with_flags::<_, _, ()>(verb.method_with_flags(), auth, &(flags,))
            .await
        {
            Err(e) if too_old_for_flags(&e) => {
                log::info!("session end: {}: {e}", verb.method_with_flags());
                proxy
                    .call_with_flags::<_, _, ()>(verb.method(), auth, &(interactive,))
                    .await
            }
            r => r,
        }
    };
    let reply = reprisebus::polkit::asking(POWER_ASK_TIMEOUT, interactive, call);
    let e = reply.await.err()?;
    let dismissed = || interactive && reprisebus::polkit::dismissed();
    let Some(why) = failure(&e, dismissed) else {
        return Some(Failed::Dismissed);
    };
    Some(Failed::Refused(with_holders(&conn, verb, why).await))
}

/// The refusal a call without the override meets before logind is asked, from logind's holds
/// on the action as `read`: any hold, or a list that could not be read.
fn held_first(read: Option<Vec<Holder>>) -> Option<Refused> {
    match read {
        Some(held) if held.is_empty() => None,
        held => Some(Refused::Held(held.unwrap_or_default())),
    }
}

/// A failed logind call as a refusal; a dismissed password prompt is none.
fn failure(e: &zbus::Error, dismissed: impl FnOnce() -> bool) -> Option<Refused> {
    let refused = |name: &str| {
        name == "org.freedesktop.DBus.Error.AccessDenied"
            || name == "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
    };
    match reprisebus::polkit::refusal(e, refused, dismissed) {
        Some(reprisebus::polkit::Refusal::Dismissed) => None,
        Some(reprisebus::polkit::Refusal::Denied) => Some(Refused::NotAllowed),
        Some(reprisebus::polkit::Refusal::TimedOut) => {
            Some(Refused::Failed(reprisekit::kit_tr!("polkit-timed-out")))
        }
        Some(reprisebus::polkit::Refusal::GaveUp) => {
            Some(Refused::Failed(reprisekit::kit_tr!("polkit-gave-up")))
        }
        None => Some(match reprisebus::error::name(e).as_deref() {
            Some("org.freedesktop.login1.BlockedByInhibitorLock") => Refused::Held(Vec::new()),
            Some("org.freedesktop.DBus.Error.Timeout") => {
                Refused::Failed(reprisekit::kit_tr!("polkit-timed-out"))
            }
            _ => Refused::Failed(
                reprisebus::error::message(e).map_or_else(|| e.to_string(), String::from),
            ),
        }),
    }
}

/// Run a custom `[power]` command and wait for it. Only the command is waited for: a child it
/// leaves running (a locker started with `-f`) may hold its stderr open for as long as it runs,
/// so its stderr is read for at most `after_exit` once it exits.
fn run(cmd: &str, env: &crate::spawn::SessionEnv, after_exit: Duration) -> Option<Refused> {
    let Some(mut c) = crate::spawn::command(cmd, env, None) else {
        return Some(Refused::NotAllowed);
    };
    crate::spawn::detach(&mut c);
    c.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => return Some(Refused::Failed(not_started(cmd, &e))),
    };
    let said = Arc::new(Mutex::new(Vec::new()));
    let (closed, on_close) = std::sync::mpsc::channel();
    if let Some(stderr) = child.stderr.take() {
        let said = Arc::clone(&said);
        std::thread::spawn(move || {
            read_tail(stderr, &said);
            let _ = closed.send(());
        });
    }
    let status = child.wait();
    let _ = on_close.recv_timeout(after_exit);
    let said = said.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match status {
        Ok(s) if s.success() => None,
        Ok(s) => Some(Refused::Failed(command_failure(cmd, &s, &said))),
        Err(e) => Some(Refused::Failed(not_started(cmd, &e))),
    }
}

fn not_started(cmd: &str, e: &std::io::Error) -> String {
    tr!("pow-command-not-started", cmd = cmd, error = e.to_string())
}

/// How long a command's last stderr lines may trail its exit.
const STDERR_AFTER_EXIT: Duration = Duration::from_millis(200);
/// The most of a command's stderr kept, its end.
const STDERR_KEPT: usize = 8192;

/// Read `from` until it closes, keeping its last [`STDERR_KEPT`] bytes in `into`.
fn read_tail(mut from: impl std::io::Read, into: &Mutex<Vec<u8>>) {
    let mut buf = [0; 4096];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        let mut kept = into.lock().unwrap_or_else(|e| e.into_inner());
        kept.extend_from_slice(&buf[..n]);
        let over = kept.len().saturating_sub(STDERR_KEPT);
        kept.drain(..over);
    }
}

/// The last line `cmd` wrote to stderr, else its exit status.
fn command_failure(cmd: &str, status: &std::process::ExitStatus, stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.lines().map(str::trim).rfind(|l| !l.is_empty()) {
        Some(line) => line.to_string(),
        None => tr!("pow-command-failed", cmd = cmd, status = status.to_string()),
    }
}

/// Drop the end's deadline and reports; the poll, its channels gone, moves the portal's monitors
/// back to running.
fn stop_poll(state: &mut State, e: &mut Ending) {
    for t in [e.timer.take(), e.reports.take()].into_iter().flatten() {
        state.handle.remove(t);
    }
    e.poll = None;
}

/// The programs whose windows are open.
fn programs(state: &State) -> Vec<Program> {
    let open: Vec<Shown<WindowId>> = state
        .windows
        .iter()
        .filter(|w| w.mapped && !w.override_redirect)
        .map(|w| Shown {
            id: w.id,
            pid: state.client_pid(w.id),
            app_id: w.app(),
            title: w.title(),
            owner: state.parent_window(w.id),
        })
        .collect();
    group(open)
}

/// A window as [`group`] sees it.
struct Shown<I> {
    id: I,
    pid: Option<i32>,
    app_id: String,
    title: String,
    owner: Option<I>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key<I> {
    Pid(i32),
    Window(I),
}

/// [`programs`] over the open windows: windows of one pid are one program,
/// named by its first unowned window's title, else its app id. A window with
/// no pid (an X11 client without `_NET_WM_PID`) joins its owner's program, or
/// is a program of its own.
fn group<I: Copy + Eq>(windows: Vec<Shown<I>>) -> Vec<Program> {
    let key = |w: &Shown<I>| {
        let mut at = w;
        for _ in 0..windows.len() {
            if let Some(pid) = at.pid {
                return Key::Pid(pid);
            }
            match at.owner.and_then(|o| windows.iter().find(|x| x.id == o)) {
                Some(owner) => at = owner,
                None => break,
            }
        }
        Key::Window(at.id)
    };
    let mut out: Vec<(Key<I>, Program, bool)> = Vec::new();
    for w in &windows {
        let k = key(w);
        let owned = w.owner.is_some();
        let name = if w.title.is_empty() {
            w.app_id.clone()
        } else {
            w.title.clone()
        };
        match out.iter_mut().find(|(at, _, _)| *at == k) {
            // An owned window names the program only until an unowned
            // one comes.
            Some((_, p, named_by_owned)) => {
                if *named_by_owned && !owned {
                    p.name = name;
                    *named_by_owned = false;
                }
            }
            None => out.push((
                k,
                Program {
                    pid: w.pid,
                    app_id: w.app_id.clone(),
                    name,
                },
                owned,
            )),
        }
    }
    out.into_iter().map(|(_, p, _)| p).collect()
}

fn holding(holders: &[Holder], goal: Goal) -> impl Iterator<Item = &Holder> {
    (holders.iter()).filter(move |h| !h.shutdown_only || goal != Goal::LogOff)
}

/// Whether `h` is program `p` holding off the end: the same process when the portal named it,
/// else the same app id.
fn holds(h: &Holder, p: &Program) -> bool {
    !h.shutdown_only
        && match h.pid {
            Some(pid) => p.pid == Some(pid),
            None => !h.who.is_empty() && p.app_id == h.who,
        }
}

fn rows(programs: &[Program], holders: &[Holder], name_of: impl Fn(&str) -> String) -> Vec<Row> {
    let mut rows: Vec<Row> = programs
        .iter()
        .map(|p| Row {
            name: p.name.clone(),
            reason: String::new(),
        })
        .collect();
    for h in holders {
        let window = programs.iter().position(|p| holds(h, p));
        match window {
            Some(i) if rows[i].reason.is_empty() || rows[i].reason == h.why => {
                rows[i].reason = h.why.clone();
            }
            _ => {
                let row = Row {
                    name: if h.shutdown_only {
                        h.who.clone()
                    } else {
                        name_of(&h.who)
                    },
                    reason: h.why.clone(),
                };
                // A program may hold the session twice for one reason.
                if !rows.contains(&row) {
                    rows.push(row);
                }
            }
        }
    }
    rows
}

fn is_prompt(d: &crate::dialog::Dialog) -> bool {
    matches!(&d.style, crate::dialog::Style::Form(f) if f.kind == crate::dialog::Kind::EndSession)
}

fn prompt_index(state: &State) -> Option<usize> {
    (state.dialogs.views.iter()).position(|v| is_prompt(&v.dialog))
}

/// Whether a session end has asked windows to close, so its prompt lists a window that hangs.
pub(crate) fn closing(state: &State) -> bool {
    (state.ending.as_ref())
        .is_some_and(|e| matches!(e.stage, Stage::Parting { .. } | Stage::Closing { .. }))
}

/// Whether the session end waits on its prompt.
pub(crate) fn prompting(state: &State) -> bool {
    (state.ending.as_ref()).is_some_and(|e| e.stage.prompted())
}

/// Whether the prompt has the keyboard.
pub(crate) fn box_has_keys(state: &State) -> bool {
    state.dialogs.active && (state.dialogs.views.last()).is_some_and(|v| is_prompt(&v.dialog))
}

/// Whether the end is asking without the portal's answer, so the prompt lists every program.
fn unchecked_asking(e: &Ending) -> bool {
    matches!(
        e.stage,
        Stage::Asking {
            unchecked: true,
            ..
        }
    )
}

/// The programs the prompt lists in its first rows, in order. While asking, only those holding
/// the end are listed, or with the portal unchecked every program; while the first programs
/// part, those and the ones holding the end. One that asks is named by the window it asks about.
fn listed_programs(state: &State, e: &Ending) -> Vec<Program> {
    let mut programs = programs(state);
    let parting = matches!(e.stage, Stage::Parting { .. });
    if parting || (matches!(e.stage, Stage::Asking { .. }) && !unchecked_asking(e)) {
        let holders = holding_now(e);
        let doomed = doomed(state, e);
        let parts = |p: &Program| {
            parting && !e.parting.stays(p.pid) && !p.pid.is_some_and(|p| doomed.contains(&p))
        };
        programs.retain(|p| parts(p) || holders.iter().any(|h| holds(h, p)));
    }
    let questions = questions(state, e);
    for p in &mut programs {
        let about = question_of(state, &questions, p.pid)
            .and_then(|q| state.win(state.home(q)))
            .map(|w| w.title());
        if let Some(title) = about.filter(|t| !t.is_empty()) {
            p.name = title;
        }
    }
    programs
}

/// The boxes that came up over the windows asked to close, the focused one last: what a program
/// answered with. A box of a program that is not asked yet ([`Parting::stays`]) is no answer.
fn questions(state: &State, e: &Ending) -> Vec<WindowId> {
    if e.parting.asked.is_empty() {
        return Vec::new();
    }
    let unasked = |w: WindowId| {
        matches!(e.stage, Stage::Parting { .. }) && e.parting.stays(state.client_pid(w))
    };
    let mut boxes: Vec<WindowId> = open_windows(state)
        .filter(|w| state.owner(w.id).is_some_and(|o| !unasked(o)))
        .filter(|w| w.is_modal() || !e.parting.before.contains(&w.id))
        .map(|w| w.id)
        .collect();
    boxes.sort_by_key(|&w| state.focused == Some(w));
    boxes
}

/// The box of `questions` the process `pid` put up.
fn question_of(state: &State, questions: &[WindowId], pid: Option<i32>) -> Option<WindowId> {
    pid?;
    let over = |q: WindowId| state.owner(q).and_then(|o| state.client_pid(o));
    (questions.iter().rev())
        .find(|&&q| over(q) == pid || state.client_pid(q) == pid)
        .copied()
}

/// Bring up the window of the program on the prompt's row `row`, or the question it has up,
/// switching to its desktop; the prompt stays. A row naming no program (a logind inhibitor, the screen recording) does nothing.
fn show_row(state: &mut State, row: usize) {
    let Some(e) = state.ending.as_ref().filter(|e| e.stage.prompted()) else {
        return;
    };
    let Some(p) = listed_programs(state, e).into_iter().nth(row) else {
        return;
    };
    if let Some(q) = question_of(state, &questions(state, e), p.pid) {
        log::info!("session end: showing the question of {}", p.app_id);
        state.activate_listed(q);
        return;
    }
    let mut open = (state.windows.iter()).filter(|w| {
        w.mapped
            && !w.override_redirect
            && state.parent_window(w.id).is_none()
            && state.client_pid(w.id) == p.pid
    });
    let named = |w: &&crate::window::Window| {
        let title = w.title();
        title == p.name || (title.is_empty() && w.app() == p.name)
    };
    let w = match p.pid {
        Some(_) => open.clone().find(named).or_else(|| open.next()),
        None => open.find(named),
    };
    if let Some(w) = w.map(|w| w.id) {
        log::info!("session end: showing the window of {}", p.app_id);
        state.activate_listed(w);
    }
}

/// What the open prompt's rows were drawn from: while none of it changes, they stand. The rows
/// also name apps from `app_index`, so [`apps_indexed`] forgets it.
#[derive(PartialEq)]
struct DrawnFrom {
    goal: Goal,
    critical: bool,
    unchecked: bool,
    recording: bool,
    holders: Vec<Holder>,
    reasons: Vec<Holder>,
    programs: Vec<Program>,
    questions: Vec<WindowId>,
    /// The box a program has up that this one stands beside, and its size.
    beside: Option<(WindowId, (i32, i32))>,
    closed: Closed,
}

/// A new `app_index` landed: the open prompt names its holders again on the next tick.
pub fn apps_indexed(state: &mut State) {
    if let Some(e) = state.ending.as_mut() {
        e.drawn_from = None;
    }
}

/// Whether programs closed because `e` asked them to, and what its Cancel does for them.
fn closed(state: &State, e: &Ending) -> Closed {
    let any = (e.parting.asked.iter()).any(|a| crate::session::closed(state, a.back.window));
    match any {
        false => Closed::None,
        true if crate::session::brings_back(state) => Closed::Return,
        true => Closed::Stay,
    }
}

fn sync_prompt(state: &mut State) {
    let Some(e) = state.ending.as_ref().filter(|e| e.stage.prompted()) else {
        return;
    };
    // A prompt waiting under a Welcome panel takes its rows once it opens.
    if state.dialogs.held.iter().any(is_prompt) {
        return;
    }
    // No box opens without an output, so the prompt is built once one arrives.
    if state.scene.outputs().is_empty() {
        return;
    }
    let questions = questions(state, e);
    // Also a Save As the user opened to save what a row lists.
    let beside = (state.focused.filter(|&w| state.owner(w).is_some()))
        .or(questions.last().copied())
        .and_then(|w| Some((w, state.win(w)?.geom.total)));
    let from = DrawnFrom {
        goal: e.goal,
        critical: e.stage.critical(),
        unchecked: unchecked_asking(e),
        recording: crate::screenrecord::finishing(state),
        holders: holding_now(e),
        reasons: e.reasons.clone(),
        programs: listed_programs(state, e),
        questions,
        beside,
        closed: closed(state, e),
    };
    if e.drawn_from.as_ref() == Some(&from) && prompt_index(state).is_some() {
        return;
    }
    let DrawnFrom {
        goal,
        critical,
        unchecked,
        recording,
        ref holders,
        ref programs,
        ref questions,
        closed,
        ..
    } = from;
    let question = questions.last().copied();
    let room = room_for(state, beside.map(|(w, _)| w), programs);
    let apps = &state.app_index;
    let name_of = |app_id: &str| {
        if app_id.is_empty() {
            return tr!("pow-app-unnamed");
        }
        reprisefs::apps::AppId::new(app_id)
            .and_then(|a| reprisefs::apps::entry_for_app_id(apps, &a, |_| true))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| app_id.to_string())
    };
    let mut rows = rows(programs, holders, name_of);
    if unchecked {
        let guess = tr!("pow-unchecked");
        // The first rows are `programs`, in order.
        for (i, r) in rows.iter_mut().enumerate() {
            let own = (programs.get(i)).and_then(|p| e.reasons.iter().find(|h| holds(h, p)));
            if r.reason.is_empty() {
                r.reason = own.map_or_else(|| guess.clone(), |h| h.why.clone());
            }
        }
    }
    // The first rows are `programs`, in order.
    for (r, p) in rows.iter_mut().zip(programs) {
        if r.reason.is_empty() && question_of(state, questions, p.pid).is_some() {
            r.reason = tr!("pow-asking");
        }
    }
    let mut fields = endsession::Fields {
        goal,
        rows,
        icon: None,
        critical,
        unchecked,
        closed,
        room: None,
    };
    if recording {
        fields.rows.push(Row {
            name: tr!("pow-screen-recording"),
            reason: tr!("pow-screen-recording-reason"),
        });
    }
    let listed: Vec<i32> = programs.iter().filter_map(|p| p.pid).collect();
    let mut gained = false;
    let mut came = None;
    if let Some(e) = state.ending.as_mut() {
        came = beside.filter(|_| e.parting.clear_of != beside);
        e.parting.clear_of = beside;
        gained = listed.iter().any(|p| !e.listed.contains(p));
        e.listed = listed;
        e.drawn_from = Some(from);
    }
    match prompt_index(state) {
        Some(i)
            if state.dialogs.views[i].dialog.title == fields.title()
                && (state.dialogs.views[i].dialog.form()).is_some_and(|f| {
                    let page = f.open_page();
                    endsession::critical(page) == fields.critical
                        && endsession::unchecked(page) == fields.unchecked
                }) =>
        {
            let mut clear = came.map(|(w, _)| w);
            let grows = state.dialogs.views[i].dialog.set_closed(closed);
            if grows {
                // The longer text must not grow over the question the box stands beside.
                clear = (beside.map(|(w, _)| w))
                    .filter(|&w| came.is_some() || !state.dialog_covers(i, w));
                state.refit_dialog(i);
                state.redraw_dialog(i);
            }
            let refill = (state.dialogs.views[i].dialog.end_session_form())
                .map_or(Refill::Same, |f| endsession::set_rows(f, &fields.rows));
            if refill != Refill::Same {
                state.redraw_dialog(i);
            }
            // A new pid under an unchanged name (another Notepad) counts as a new row, and a longer
            // text moves the buttons.
            if (refill == Refill::Added || gained || grows)
                && let Some(e) = state.ending.as_mut()
            {
                e.rows_added = Some(Instant::now());
            }
            // A click meant for what was there must press nothing.
            if clear.is_some_and(|w| state.clear_dialog_of(i, w))
                && let Some(f) = state.dialogs.views[i].dialog.end_session_form()
            {
                f.set_armed();
                f.consent_focused(Instant::now());
            }
        }
        found => {
            if let Some(i) = found {
                state.close_dialog_at(i);
            }
            log::info!("session end: prompting for {} rows", fields.rows.len());
            let waits = state.icons.waits();
            let scale = state.draw_scale_at(state.new_dialog_output().as_ref());
            fields.icon = warning_icon(state, scale);
            let waited = state.icons.waits() != waits;
            let t = &state.config.theme;
            let mut d =
                crate::dialog::Dialog::end_session(&fields, &state.text, t.fonts.size_px, t.text);
            if let Some(r) = room {
                d.placement = crate::dialog::Placement::ClearOf(r);
            }
            // The keys go on to the question the user is answering.
            if question.is_some() && question == state.focused {
                state.open_dialog_behind(d);
            } else {
                state.open_dialog(d);
            }
            if let Some((i, (w, _))) = prompt_index(state).zip(beside) {
                state.clear_dialog_of(i, w);
            }
            if waited {
                state.wait_for_icons(crate::icon::IconWaiter::SessionEnd);
            }
        }
    }
}

/// What the box leaves in sight as it opens: `beside`, a box a program put up, else the middle
/// of the focused window of a listed program asked to close, which may ask inside its window.
fn room_for(state: &State, beside: Option<WindowId>, programs: &[Program]) -> Option<Rect> {
    if let Some(w) = beside {
        return state.win(w).map(|w| w.frame_rect());
    }
    let w = state.focused.filter(|_| closing(state))?;
    let pid = state.client_pid(w);
    let r = state.win(w)?.frame_rect();
    (pid.is_some() && programs.iter().any(|p| p.pid == pid)).then(|| {
        let (w, h) = (r.width / 2, r.height / 2);
        Rect::new(r.x + w / 2, r.y + h / 2, w, h)
    })
}

/// The prompt's picture at draw scale `scale` ([`crate::icon::unread_first`]): the warning sign,
/// else the question mark.
pub(crate) fn warning_icon(state: &mut State, scale: i32) -> Option<crate::raster::Canvas> {
    let names = ["dialog-warning", "dialog-question"];
    let px = crate::dialog::ICON_PX * scale.max(1);
    crate::icon::unread_first(&mut state.icons, names, px).map(Arc::unwrap_or_clone)
}

/// Icons landed while the prompt's picture was decoding: it looks it up again.
pub(crate) fn icons_landed(state: &mut State) {
    if let Some(i) = prompt_index(state)
        && state.fit_prompt_icon(i)
    {
        state.redraw_dialog(i);
    }
}

/// Whether a session end asks the portal, moving its monitors to query-end: a Log Off does only
/// with no other Reprise session of the user beside it, which shares the portal.
fn asks_portal(
    env: &crate::spawn::SessionEnv,
    goal: Goal,
    another_runs: impl FnOnce() -> bool,
) -> bool {
    goal != Goal::LogOff || (!env.defers_user_units && !another_runs())
}

/// The end's word to its poll that the programs are closing, which the poll passes on to the
/// portal from then on.
struct ClosingStarted;

/// Polls the inhibitors, and the portal's with `ask_portal`, until the end drops the returned
/// sender or the reports.
fn spawn_poll(
    tx: channel::Sender<Report>,
    ask_portal: bool,
) -> Option<async_channel::Sender<ClosingStarted>> {
    let (poll_tx, poll_rx) = async_channel::bounded(1);
    let thread = std::thread::Builder::new()
        .name("session-end".into())
        .spawn(move || zbus::block_on(poll(tx, poll_rx, ask_portal)));
    match thread {
        Ok(_) => Some(poll_tx),
        Err(e) => {
            log::warn!("session end: no holder thread: {e}");
            None
        }
    }
}

/// A run of failures of one read the poll repeats: the first logs a warning, the rest log at
/// debug, until a read succeeds.
#[derive(Debug, Default)]
struct Outage(bool);

impl Outage {
    /// Log `why` at the level its place in the run gives, which it returns.
    fn failed(&mut self, why: std::fmt::Arguments) -> log::Level {
        let level = match std::mem::replace(&mut self.0, true) {
            true => log::Level::Debug,
            false => log::Level::Warn,
        };
        log::log!(level, "session end: {why}");
        level
    }

    fn over(&mut self) {
        self.0 = false;
    }
}

/// A bus connection whose calls, and its handshake, give up after [`CALL_TIMEOUT`]: zbus times
/// out only method calls, and a stalled handshake would hold the poll.
async fn connect(system: bool, outage: &mut Outage) -> Option<zbus::Connection> {
    let b = if system {
        zbus::connection::Builder::system()
    } else {
        zbus::connection::Builder::session()
    };
    let built = async { b.method_timeout(CALL_TIMEOUT).build().await.map(Some) };
    let late = async {
        async_io::Timer::after(CALL_TIMEOUT).await;
        Ok(None)
    };
    let why = match futures_lite::future::or(built, late).await {
        Ok(Some(c)) => {
            outage.over();
            return Some(c);
        }
        Ok(None) => format!("no answer in {CALL_TIMEOUT:?}"),
        Err(e) => e.to_string(),
    };
    outage.failed(format_args!("bus: {why}"));
    None
}

async fn poll(
    tx: channel::Sender<Report>,
    end: async_channel::Receiver<ClosingStarted>,
    ask_portal: bool,
) {
    let mut system = None;
    let (mut system_outage, mut session_outage) = (Outage::default(), Outage::default());
    let mut logind_outage = Outage::default();
    let mut asker = ask_portal
        .then(|| PortalAsker::new(async move || connect(false, &mut session_outage).await));
    loop {
        if system.is_none() {
            system = connect(true, &mut system_outage).await;
        }
        // An end that does not ask the portal heeds no hold made through it.
        let portal = match &mut asker {
            Some(a) => a.holders().await,
            None => Some(Vec::new()),
        };
        let unchecked = portal.is_none();
        let mut holders = portal.unwrap_or_default();
        let logind = match &system {
            Some(c) => logind_holders(c, Verb::PowerOff.inhibited_by(), &mut logind_outage).await,
            None => None,
        };
        let logind_unread = logind.is_none();
        if system.as_ref().is_some_and(zbus::Connection::is_closed) {
            // A connection that dropped is made again on the next poll.
            system = None;
        }
        holders.extend(logind.into_iter().flatten());
        let report = Report {
            holders,
            unchecked,
            logind_unread,
        };
        if tx.send(report).is_err() {
            break;
        }
        if !heard_from_end(&end, asker.as_mut()).await {
            break;
        }
    }
    // However the end stopped (Cancel, gone on, dropped), even with a query in flight when it did.
    if let Some(c) = asker.as_ref().and_then(|a| a.conn.as_ref()) {
        portal_holders(c, &mut Told::Over, false, &mut Outage::default()).await;
    }
}

/// Waits up to [`POLL`] for word from the end; false once the end dropped its sender, even with
/// a word left unread. A closing moves `asker` on and returns at once, so the portal hears of it
/// now.
async fn heard_from_end<C>(
    end: &async_channel::Receiver<ClosingStarted>,
    asker: Option<&mut PortalAsker<C>>,
) -> bool {
    let heard = futures_lite::future::or(async { Some(end.recv().await) }, async {
        async_io::Timer::after(POLL).await;
        None
    })
    .await;
    match heard {
        Some(Ok(ClosingStarted)) if !end.is_closed() => {
            if let Some(a) = asker {
                a.closing = true;
            }
            true
        }
        Some(_) => false,
        None => true,
    }
}

/// Asks the portal on each poll of one session end over the session bus `connect` gives, trying
/// it again on each poll until it does and once that connection closes (a bus restart), and
/// starts a gone frontend on a connection's first ask only: a broken one is not started again
/// every poll, and a restarted bus has lost it.
struct PortalAsker<C> {
    connect: C,
    conn: Option<zbus::Connection>,
    may_start: bool,
    outage: Outage,
    /// The end closes the programs.
    closing: bool,
    /// The portal on this connection has no `Closing`.
    no_closing: bool,
}

impl<C: AsyncFnMut() -> Option<zbus::Connection>> PortalAsker<C> {
    fn new(connect: C) -> PortalAsker<C> {
        PortalAsker {
            connect,
            conn: None,
            may_start: true,
            outage: Outage::default(),
            closing: false,
            no_closing: false,
        }
    }

    /// None while the portal can't be asked, the session bus included.
    async fn holders(&mut self) -> Option<Vec<Holder>> {
        if self.conn.as_ref().is_some_and(zbus::Connection::is_closed) {
            self.conn = None;
            self.may_start = true;
            self.no_closing = false;
        }
        if self.conn.is_none() {
            self.conn = (self.connect)().await;
        }
        let conn = self.conn.as_ref()?;
        let start = std::mem::take(&mut self.may_start);
        let mut told = match self.closing && !self.no_closing {
            true => Told::Closing,
            false => Told::Asking,
        };
        let holders = portal_holders(conn, &mut told, start, &mut self.outage).await;
        self.no_closing |= self.closing && told == Told::Asking;
        holders
    }
}

/// What a poll tells the portal of the session end, which its Inhibit monitors' `session-state`
/// follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// The end is over or called off: running.
    Over,
    /// The end asks the programs: query-end.
    Asking,
    /// The end closes the programs: ending.
    Closing,
}

/// The logout inhibitors the portal holds, or None when it can't be asked. Telling it of an end
/// under way moves its monitors off running, starting the portal if it is gone, and with `start`
/// the frontend too: a frontend that left took the monitors and holds made through it, and its
/// programs make them again once it is back. [`Told::Over`] leaves a portal that is gone so.
async fn portal_holders(
    conn: &zbus::Connection,
    told: &mut Told,
    start: bool,
    outage: &mut Outage,
) -> Option<Vec<Holder>> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await.ok()?;
    if *told != Told::Over {
        let name = zbus::names::WellKnownName::try_from(FRONTEND).ok()?;
        let running = dbus.name_has_owner(name.clone().into()).await.ok()?;
        let started = running
            || (start
                && (dbus.start_service_by_name(name, 0).await)
                    .inspect_err(|e| log::warn!("session end: {FRONTEND}: {e}"))
                    .is_ok());
        // dbus-broker answers a failed start as ServiceUnknown too, so only a frontend that is
        // not installed, which no program holds through, lets the query go on.
        if !started
            && (dbus.list_activatable_names().await)
                .map_or(true, |names| names.iter().any(|n| n.as_str() == FRONTEND))
        {
            return None;
        }
    } else {
        let name = zbus::names::BusName::try_from(PORTAL).ok()?;
        if !dbus.name_has_owner(name).await.unwrap_or(false) {
            return Some(Vec::new());
        }
    }
    let reply = session_end_call(conn, told).await;
    match reply {
        Ok(v) => {
            outage.over();
            Some(portal_list(v))
        }
        Err(e) => {
            outage.failed(format_args!("portal: {e}"));
            None
        }
    }
}

/// The portal's `SessionEnd` answer to `told`. A portal without `Closing` is asked `Query(true)`
/// instead, `told` becomes [`Told::Asking`], and its monitors stay at query-end.
async fn session_end_call(
    conn: &zbus::Connection,
    told: &mut Told,
) -> zbus::Result<Vec<(String, String, u32)>> {
    let query = async |ending: bool| {
        let body = (ending,);
        conn.call_method(Some(PORTAL), PORTAL_PATH, Some(SESSION_END), "Query", &body)
            .await
    };
    let reply = match *told {
        Told::Over => query(false).await,
        Told::Asking => query(true).await,
        Told::Closing => {
            let closing = conn
                .call_method(Some(PORTAL), PORTAL_PATH, Some(SESSION_END), "Closing", &())
                .await;
            match closing {
                Err(zbus::Error::FDO(e)) if matches!(*e, zbus::fdo::Error::UnknownMethod(_)) => {
                    log::debug!("session end: the portal has no Closing; asking Query instead");
                    *told = Told::Asking;
                    query(true).await
                }
                r => r,
            }
        }
    };
    reply.and_then(|m| m.body().deserialize())
}

/// logind's block inhibitors holding `blocked`, or None when they can't be read.
async fn logind_holders(
    conn: &zbus::Connection,
    blocked: &str,
    outage: &mut Outage,
) -> Option<Vec<Holder>> {
    type Inhibitor = (String, String, String, String, u32, u32);
    let reply = conn
        .call_method(
            Some(LOGIND),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "ListInhibitors",
            &(),
        )
        .await
        .and_then(|m| m.body().deserialize::<Vec<Inhibitor>>());
    match reply {
        Ok(v) => {
            outage.over();
            Some(blocks(
                v.into_iter()
                    .map(|(what, who, why, mode, _, _)| (what, who, why, mode)),
                blocked,
            ))
        }
        Err(e) => {
            outage.failed(format_args!("logind: {e}"));
            None
        }
    }
}

/// The block and block-weak inhibitors in `list` (what, who, why, mode) that hold `blocked`.
fn blocks(
    list: impl Iterator<Item = (String, String, String, String)>,
    blocked: &str,
) -> Vec<Holder> {
    list.filter(|(what, _, _, mode)| {
        matches!(mode.as_str(), "block" | "block-weak") && what.split(':').any(|w| w == blocked)
    })
    .take(HOLDERS_MAX)
    .map(|(_, who, why, _)| holder_heard(&who, &why, true, None))
    .collect()
}

/// The portal's logout holds (app id, reason, pid) as holders.
fn portal_list(list: Vec<(String, String, u32)>) -> Vec<Holder> {
    (list.into_iter().take(HOLDERS_MAX))
        .map(|(who, why, pid)| {
            let pid = i32::try_from(pid).ok().filter(|&p| p > 0);
            holder_heard(&who, &why, false, pid)
        })
        .collect()
}

/// A holder as told over the bus, its text reduced to one clean line the box can show.
fn holder_heard(who: &str, why: &str, shutdown_only: bool, pid: Option<i32>) -> Holder {
    Holder {
        who: reprisefs::names::shown_line(who, HOLDER_WHO_CHARS),
        why: reprisefs::names::shown_line(why, HOLDER_WHY_CHARS),
        shutdown_only,
        pid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_poll_read_warns_once_per_outage() {
        let mut o = Outage::default();
        let mut fail = || o.failed(format_args!("logind: test"));
        assert_eq!(fail(), log::Level::Warn, "the first failure");
        assert_eq!(fail(), log::Level::Debug, "the same outage");
        o.over();
        assert_eq!(
            o.failed(format_args!("logind: test")),
            log::Level::Warn,
            "a new outage"
        );
    }

    /// A harness with icons from `root` and the session-end prompt open.
    fn prompted(root: &std::path::Path) -> crate::harness::Harness {
        let mut h = crate::icon::two_outputs("classic", root);
        prompt(&mut h);
        h
    }

    /// Opens the session-end prompt.
    fn prompt(h: &mut crate::harness::Harness) {
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            // Unknown holders keep the end from finishing while the loop turns.
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        sync_prompt(&mut h.state);
    }

    /// The open prompt's picture.
    fn picture(h: &crate::harness::Harness) -> Option<crate::raster::Canvas> {
        use reprisekit::controls::form::Control;
        let i = prompt_index(&h.state).expect("the prompt");
        let page = h.state.dialogs.views[i].dialog.form()?.open_page();
        match &page.item("icon")?.control {
            Control::Picture { canvas, .. } => canvas.clone(),
            _ => None,
        }
    }

    #[test]
    fn a_restart_into_sets_its_target_first_and_clears_it_when_the_reboot_fails() {
        let Some(f) = crate::restartinto::tests::logind("yes", "yes", &[]) else {
            return;
        };
        let mut rebooted = false;
        let failed = restart_into(&f.client, &target_b(), false, &ticket(false), || {
            rebooted = true;
            Some(Failed::Refused(Refused::Unsupported))
        });
        assert!(rebooted);
        assert_eq!(failed, Some(Failed::Refused(Refused::Unsupported)));
        assert_eq!(*f.set.lock().unwrap(), ["entry \"b.conf\"", "entry \"\""]);
        f.set.lock().unwrap().clear();
        assert_eq!(
            restart_into(&f.client, &target_b(), false, &ticket(false), || None),
            None
        );
        assert_eq!(
            *f.set.lock().unwrap(),
            ["entry \"b.conf\""],
            "a reboot under way keeps it"
        );
    }

    #[test]
    fn a_restart_into_clears_a_leftover_of_the_other_kind_before_it_sets_its_own() {
        let Some(f) = crate::restartinto::tests::logind("yes", "yes", &[]) else {
            return;
        };
        f.hold("a.conf", true);
        let reboot = || None;
        assert_eq!(
            restart_into(&f.client, &target_b(), false, &ticket(false), reboot),
            None
        );
        assert_eq!(
            *f.set.lock().unwrap(),
            ["firmware false", "entry \"b.conf\""],
            "an entry is set over, not cleared"
        );
        f.set.lock().unwrap().clear();
        f.hold("a.conf", false);
        let firmware = BootTarget::firmware(false);
        assert_eq!(
            restart_into(&f.client, &firmware, false, &ticket(false), reboot),
            None
        );
        assert_eq!(*f.set.lock().unwrap(), ["entry \"\"", "firmware true"]);
    }

    #[test]
    fn a_leftover_of_the_other_kind_that_will_not_clear_holds_the_restart_into_back() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        f.hold("", true);
        let failed = restart_into(&f.client, &target_b(), false, &ticket(false), || {
            panic!("no reboot")
        });
        assert_eq!(failed, Some(Failed::Aimed("Firmware Setup".into())));
        assert!(f.set.lock().unwrap().is_empty(), "B is not set");
        let failed = restart_into(&f.client, &target_b(), true, &ticket(false), || None);
        assert_eq!(failed, None, "the password prompt clears it");
        let held = f.held.lock().unwrap();
        assert_eq!((held.entry.as_str(), held.firmware), ("b.conf", false));
    }

    #[test]
    fn a_leftover_of_the_other_kind_moves_a_restart_into_before_the_fade() {
        let Some(f) = crate::restartinto::tests::logind("yes", "yes", &["b.conf"]) else {
            return;
        };
        let ask = || {
            let aim = Aim::Into(target_b());
            zbus::block_on(allowed(Some(&f.client), None, aim, false, false)).map(|(p, _)| p)
        };
        assert_eq!(ask(), Ok(Password::No));
        f.hold("a.conf", false);
        assert_eq!(ask(), Ok(Password::No), "an entry B is set over");
        f.hold("", true);
        assert_eq!(ask(), Ok(Password::Yes));
    }

    #[test]
    fn a_dismissed_reboot_prompt_clears_its_target_without_a_second_prompt() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        let failed = restart_into(&f.client, &target_b(), true, &ticket(false), || {
            Some(Failed::Dismissed)
        });
        assert_eq!(failed, Some(Failed::Dismissed));
        assert_eq!(
            f.held.lock().unwrap().entry,
            "b.conf",
            "left for the next power action's read"
        );
    }

    #[test]
    fn a_target_logind_cannot_read_is_cleared_anyway_and_holds_nothing_back() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        f.hold("b.conf", true);
        f.unreadable();
        assert_eq!(zbus::block_on(clear(&f.client, None, false, false)), None);
        assert!(f.set.lock().unwrap().is_empty(), "refused without a prompt");
        assert_eq!(zbus::block_on(clear(&f.client, None, true, false)), None);
        assert_eq!(*f.set.lock().unwrap(), ["entry \"\"", "firmware false"]);
        assert_eq!(
            zbus::block_on(allowed(Some(&f.client), None, Aim::Clear, true, false)),
            Ok((Password::No, Aim::Clear)),
            "the fade comes first, and the clear asks for no password under it"
        );
    }

    #[test]
    fn stand_by_leaves_the_restart_target_and_an_unattended_hibernate_clears_it_regardless() {
        let h = fading();
        let run = |act, unattended| {
            let (aim, how) = sleep_run(&h.state, act, unattended);
            (aim, how.unattended)
        };
        assert_eq!(run(Act::StandBy, false), (Aim::Leave, false));
        assert_eq!(run(Act::StandBy, true), (Aim::Leave, true));
        assert_eq!(
            run(Act::Hibernate, false),
            (Aim::Clear, false),
            "from a menu, a target that won't clear asks"
        );
        assert_eq!(run(Act::Hibernate, true), (Aim::Clear, true));
    }

    #[test]
    fn a_sleep_during_a_turn_offs_fade_asks_for_no_password() {
        let mut h = fading();
        assert!(!sleep_run(&h.state, Act::StandBy, false).1.faded);
        go_on(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert!(sleep_run(&h.state, Act::StandBy, false).1.faded);
        crate::crash::not_ending();
    }

    #[test]
    fn an_end_joining_one_under_way_keeps_its_password_and_its_aim() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(Ending {
            goal: Goal::Restart,
            cmd: Some("true".into()),
            aim: Aim::Leave,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Waiting),
            password: Password::Yes,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        begin(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            Origin::Desktop,
        );
        let e = h.state.ending.as_ref().expect("the end under way");
        assert_eq!(
            (e.goal, &e.aim, e.password),
            (Goal::TurnOff, &Aim::Leave, Password::Yes)
        );
        assert_eq!(Aim::Clear.joined(Aim::Clear), Aim::Clear);
        assert_eq!(
            Aim::Into(target_b()).joined(Aim::Clear),
            Aim::Clear,
            "a pick is not carried to a plain Turn Off"
        );
        assert_eq!(
            Aim::Clear.joined(Aim::Into(target_b())),
            Aim::Into(target_b())
        );
        assert_eq!(
            Password::OverInhibitors.or(Password::No),
            Password::OverInhibitors
        );
        assert_eq!(Password::No.or(Password::Yes), Password::Yes);
    }

    #[test]
    fn an_end_taking_over_an_install_keeps_only_its_own_choice_and_log_off_installs_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(Ending {
            goal: Goal::Restart,
            cmd: Some("true".into()),
            aim: Aim::Clear,
            updates: Updates::Install,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Waiting),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        begin_into(&mut h.state, "true".into(), target_b(), Updates::Leave);
        let updates = |h: &crate::harness::Harness| h.state.ending.as_ref().unwrap().updates;
        assert_eq!(
            updates(&h),
            Updates::Leave,
            "a Restart Into installs nothing"
        );
        begin_into(&mut h.state, "true".into(), target_b(), Updates::Install);
        assert_eq!(updates(&h), Updates::Leave, "not even asked to");
        h.state.ending.as_mut().unwrap().updates = Updates::Install;
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        assert_eq!(updates(&h), Updates::Leave, "nor does Log Off");
        let e = h.state.ending.as_mut().unwrap();
        (e.updates, e.stage) = (Updates::Install, closing(machine::Mode::Waiting));
        begin_critical(&mut h.state, "true".into());
        assert_eq!(updates(&h), Updates::Leave, "nor a critical battery");
    }

    #[test]
    fn a_session_end_whose_check_does_not_start_is_refused() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.fsjobs.refuse_threads = true;
        let open = dialogs(&h);
        begin(
            &mut h.state,
            Goal::Restart,
            Some("true".into()),
            Origin::Desktop,
        );
        assert!(h.state.ending.is_none());
        assert_eq!(dialogs(&h), open + 1, "the refusal's box");
    }

    #[test]
    fn a_failed_reboot_clears_its_target_with_the_password_prompt_the_set_had() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        let unsupported = || Some(Failed::Refused(Refused::Unsupported));
        assert_eq!(
            restart_into(&f.client, &target_b(), true, &ticket(false), unsupported),
            Some(Failed::Refused(Refused::Unsupported))
        );
        assert_eq!(f.held.lock().unwrap().entry, "");
        let kept = restart_into(&f.client, &target_b(), false, &ticket(false), unsupported);
        assert_eq!(kept, Some(Failed::Refused(Refused::Unsupported)));
        assert_eq!(
            f.held.lock().unwrap().entry,
            "b.conf",
            "left with logind for the next power action"
        );
    }

    #[test]
    fn restart_into_from_a_panel_whose_box_was_unticked_takes_back_an_update_set_elsewhere() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut d = crate::dialog::Dialog::turn_off(&h.state.config.power, false);
        d.offer_restart_into(true);
        d.offer_updates(true, false);
        h.state.open_dialog(d);
        let top = &mut h.state.dialogs.views.last_mut().unwrap().dialog;
        top.key(reprisekit::controls::form::Key::Access('p'));
        assert_eq!(top.updates(), Updates::Skip, "unticked");
        h.state.config.power.reboot = "true".into();
        crate::restartinto::pick(&mut h.state, target_b());
        let e = h.state.ending.as_ref().expect("the restart under way");
        assert_eq!(
            (e.aim.clone(), e.updates),
            (Aim::Into(target_b()), Updates::Skip)
        );
    }

    #[test]
    fn an_install_polkit_would_prompt_for_asks_before_the_fade_and_one_it_refuses_is_refused_up_front()
     {
        assert_eq!(
            with_trigger(Password::No, Verdict::Allowed),
            Ok(Password::No)
        );
        assert_eq!(
            with_trigger(Password::OverInhibitors, Verdict::Prompts),
            Ok(Password::Yes)
        );
        let refused = with_trigger(Password::No, Verdict::Refused);
        assert_eq!(
            refused,
            Err(Refused::Failed(
                "The updates could not be set to install. You are not allowed to make this change."
                    .into()
            ))
        );
    }

    #[test]
    fn a_failed_action_whose_trigger_stays_says_the_updates_install_at_the_next_start() {
        let stays = Refused::Stays(Some(Box::new(Refused::Failed("exit status 1".into()))));
        assert_eq!(
            refusal_text(Act::Restart, &stays),
            "Reprise could not restart the computer.\n\nexit status 1\n\nUpdates will install \
             the next time the computer starts."
        );
        let lock = Refused::Stays(Some(Box::new(Refused::Failed(lock_failed()))));
        assert_eq!(unnamed(&stays), lock, "the lock quotes no error");
        assert_eq!(
            reason(Act::TurnOff, &Refused::Stays(None)),
            "Updates will install the next time the computer starts."
        );
    }

    #[test]
    fn an_install_joining_an_end_under_way_waits_for_polkit_and_a_refusal_leaves_that_end() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.fsjobs.refuse_threads = true;
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Waiting),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        let open = dialogs(&h);
        begin_updates(&mut h.state, Goal::TurnOff, "true".into(), Updates::Install);
        let e = h.state.ending.as_ref().expect("the end under way");
        assert_eq!((e.goal, e.updates), (Goal::LogOff, Updates::Leave));
        assert_eq!(dialogs(&h), open + 1, "the refusal's box");
        begin_updates(&mut h.state, Goal::TurnOff, "true".into(), Updates::Skip);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(
            (e.goal, e.updates),
            (Goal::TurnOff, Updates::Skip),
            "asks nothing"
        );
    }

    #[test]
    fn a_refusal_for_an_end_joining_one_that_went_on_waits_for_the_session_to_come_back() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let open = dialogs(&h);
        h.state.powering.went_on = true;
        turned_down(&mut h.state, Goal::TurnOff, true, &Refused::NotAllowed);
        assert_eq!(dialogs(&h), open, "no box over the fade");
        resume(&mut h.state, Act::Restart);
        let texts: Vec<_> = (h.state.dialogs.views.iter().skip(open))
            .map(|v| v.dialog.text.clone())
            .collect();
        assert_eq!(
            texts,
            [refusal_text(Act::TurnOff, &Refused::NotAllowed)],
            "told once the session is back"
        );
        resume(&mut h.state, Act::Restart);
        assert_eq!(dialogs(&h), open + 1, "told once");
    }

    #[test]
    fn a_refusal_for_an_end_joining_one_that_was_cancelled_shows_at_once() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Waiting),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        let open = dialogs(&h);
        // A late refusal brings the desktop back with the crash flag still set.
        crate::crash::ending();
        cancel(&mut h.state);
        turned_down(&mut h.state, Goal::TurnOff, true, &Refused::NotAllowed);
        crate::crash::not_ending();
        assert_eq!(dialogs(&h), open + 1, "the refusal's box");
        assert!(h.state.powering.untold.is_none());
    }

    #[test]
    fn a_power_action_with_no_answer_in_time_says_when_its_trigger_stands() {
        struct Withdraws(std::sync::atomic::AtomicU8);
        impl crate::offlineupdate::Bus for Withdraws {
            fn status(&self) -> Option<reprisebus::offline::Status> {
                None
            }
            fn trigger(
                &self,
                _: reprisebus::offline::After,
                _: bool,
            ) -> crate::offlineupdate::Answer {
                Err(Some("no".into()))
            }
            fn cancel(&self, _: bool) -> crate::offlineupdate::Answer {
                Err(Some("no".into()))
            }
            fn shutting_down(&self) -> bool {
                false
            }
            fn withdraw(&self, ending: bool) {
                self.0.store(if ending { 2 } else { 1 }, Ordering::SeqCst);
            }
        }
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bus = Arc::new(Withdraws(Default::default()));
        h.state.offline = crate::offlineupdate::Offline::on(bus.clone());
        let id = h.state.powering.begin();
        h.state.offline.made.set(Some(id));
        crate::crash::ending();
        h.state.session.kept = true;
        late(&mut h.state, id, Act::Restart, false);
        let withdrawn = bus.0.load(Ordering::SeqCst);
        assert_eq!(
            withdrawn, 1,
            "its prompts are withdrawn, a retry's prompt is not"
        );
        assert_eq!(h.state.offline.made.by(), None, "nothing takes it back now");
        let d = &h.state.dialogs.views.last().expect("the refusal").dialog;
        assert_eq!(
            d.text,
            "Reprise could not restart the computer.\n\nIt had not happened after 2 minutes.\n\n\
             Updates will install the next time the computer starts."
        );
        assert!(
            crate::crash::is_ending() && h.state.session.kept,
            "it may still go through"
        );
        crate::crash::not_ending();
    }

    #[test]
    fn a_late_power_action_whose_take_back_held_the_lock_says_when_its_trigger_stays() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let stays = || {
            let why = Refused::Failed("signal 15".into());
            Some(Failed::Refused(Refused::Stays(Some(Box::new(why)))))
        };
        let id = h.state.powering.begin();
        h.state.offline.made.set(Some(id));
        let made = h.state.offline.made.clone();
        let held = made.locked();
        late(&mut h.state, id, Act::Restart, false);
        drop(held);
        crate::crash::not_ending();
        let open = dialogs(&h);
        let text = |h: &crate::harness::Harness| {
            let d = &h.state.dialogs.views.last().expect("a box").dialog;
            d.text.clone()
        };
        assert_eq!(
            text(&h),
            "Reprise could not restart the computer.\n\nIt had not happened after 2 minutes."
        );
        answered(&mut h.state, id, again(Act::Restart), stays(), None);
        assert_eq!(dialogs(&h), open + 1, "the trigger that stayed is told");
        assert_eq!(
            text(&h),
            "Reprise could not restart the computer.\n\nsignal 15\n\n\
             Updates will install the next time the computer starts."
        );
        let unsure = |h: &mut crate::harness::Harness| {
            let id = h.state.powering.begin();
            let made = h.state.offline.made.clone();
            let held = made.locked();
            late(&mut h.state, id, Act::Restart, false);
            drop(held);
            id
        };
        // A Log Off asking first leaves the boxes up, and an identical one would not open again.
        h.state.close_all_dialogs();
        let id = unsure(&mut h);
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        cancel(&mut h.state);
        crate::crash::not_ending();
        let open = dialogs(&h);
        answered(&mut h.state, id, again(Act::Restart), stays(), None);
        assert_eq!(
            dialogs(&h),
            open + 1,
            "a Log Off cancelled in between still tells"
        );
        let id = unsure(&mut h);
        quit(&mut h.state);
        h.until("the fade", |s| s.session_fade.darkens());
        crate::crash::not_ending();
        let open = dialogs(&h);
        answered(&mut h.state, id, again(Act::Restart), stays(), None);
        assert_eq!(dialogs(&h), open, "no box over a session that quit");
        assert!(
            h.state.powering.untold.is_some(),
            "told if the desktop comes back"
        );
    }

    #[test]
    fn a_restart_into_whose_untick_will_not_cancel_says_whether_going_ahead_starts_its_pick() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let untick = || Some(Failed::Updates(None));
        if let Some(f) = crate::restartinto::tests::logind("yes", "yes", &[]) {
            let failed = restart_into(&f.client, &target_b(), false, &ticket(false), untick);
            assert_eq!(failed, Some(Failed::Updates(Some(pick_b(true)))));
            assert_eq!(*f.set.lock().unwrap(), ["entry \"b.conf\"", "entry \"\""]);
        }
        if let Some(f) = crate::restartinto::tests::logind_asking_to_clear() {
            let failed = restart_into(&f.client, &target_b(), false, &ticket(false), untick);
            assert_eq!(failed, Some(Failed::Updates(Some(pick_b(false)))));
            assert_eq!(f.held.lock().unwrap().entry, "b.conf", "B stays set");
        }
        let mut shown = |cleared| {
            let id = h.state.powering.begin();
            let failed = Some(Failed::Updates(Some(pick_b(cleared))));
            answered(&mut h.state, id, again(Act::Restart), failed, None);
            let d = &h.state.dialogs.views.last().expect("the box").dialog;
            d.text.clone()
        };
        assert_eq!(
            shown(true),
            "Updates will install the next time the computer starts, and Reprise could not change \
             that. Restarting anyway does not start B.\n\nDo you want to restart the computer \
             anyway?"
        );
        assert_eq!(
            shown(false),
            "Updates will install the next time the computer starts, and Reprise could not change \
             that. The computer is also still set to start B, so restarting anyway starts it.\n\n\
             Do you want to restart the computer anyway?"
        );
    }

    #[test]
    fn a_restart_into_whose_left_trigger_will_not_come_back_asks_before_it_restarts() {
        struct Stuck;
        impl crate::offlineupdate::Bus for Stuck {
            fn status(&self) -> Option<reprisebus::offline::Status> {
                None
            }
            fn trigger(
                &self,
                _: reprisebus::offline::After,
                _: bool,
            ) -> crate::offlineupdate::Answer {
                Err(Some("no".into()))
            }
            fn cancel(&self, _: bool) -> crate::offlineupdate::Answer {
                Err(Some("no".into()))
            }
            fn shutting_down(&self) -> bool {
                false
            }
        }
        let made = crate::offlineupdate::Made::default();
        made.set(Some(1));
        let failed = elsewhere(&Stuck, &made, 2, Updates::Leave, &target_b());
        assert_eq!(
            failed,
            Some(Failed::Updates(Some(pick_b(true)))),
            "B not set"
        );
        assert_eq!(
            elsewhere(&Stuck, &made, 2, Updates::Leave, &target_b()),
            None,
            "none left"
        );
        made.set(Some(1));
        assert_eq!(
            elsewhere(&Stuck, &made, 2, Updates::Skip, &target_b()),
            None,
            "Skip asks for itself"
        );
    }

    #[test]
    fn a_restart_into_while_the_computer_goes_down_with_a_left_trigger_opens_no_box() {
        struct Down;
        impl crate::offlineupdate::Bus for Down {
            fn status(&self) -> Option<reprisebus::offline::Status> {
                None
            }
            fn trigger(
                &self,
                _: reprisebus::offline::After,
                _: bool,
            ) -> crate::offlineupdate::Answer {
                panic!("nothing to trigger");
            }
            fn cancel(&self, _: bool) -> crate::offlineupdate::Answer {
                panic!("a trigger kept for the shutdown is not cancelled");
            }
            fn shutting_down(&self) -> bool {
                true
            }
        }
        let made = crate::offlineupdate::Made::default();
        made.set(Some(1));
        let failed = elsewhere(&Down, &made, 2, Updates::Leave, &target_b());
        assert_eq!(failed, Some(Failed::Down), "stopped before B is set");
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let open = dialogs(&h);
        crate::crash::ending();
        h.state.session.kept = true;
        let id = h.state.powering.begin();
        answered(&mut h.state, id, again(Act::Restart), failed, None);
        assert_eq!(dialogs(&h), open, "no box over the shutdown");
        assert!(
            crate::crash::is_ending() && h.state.session.kept,
            "the session an earlier end saved stays saved"
        );
        crate::crash::not_ending();
    }

    fn pick_b(cleared: bool) -> Pick {
        Pick {
            title: "B".into(),
            cleared,
        }
    }

    /// Attempt 1, given up on when `given_up`.
    fn ticket(given_up: bool) -> Ticket {
        Ticket {
            id: 1,
            newest: Arc::new(AtomicU64::new(if given_up { 2 } else { 1 })),
        }
    }

    fn target_b() -> BootTarget {
        BootTarget {
            entry: Some("b.conf".into()),
            title: "B".into(),
            password: false,
        }
    }

    fn again(act: Act) -> Again {
        Again {
            act,
            cmd: "true".into(),
            updates: Updates::Leave,
        }
    }

    fn dialogs(h: &crate::harness::Harness) -> usize {
        h.state.dialogs.views.len()
    }

    #[test]
    fn no_other_power_action_starts_while_one_is_under_way() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        begin_into(&mut h.state, "true".into(), target_b(), Updates::Leave);
        begin(
            &mut h.state,
            Goal::Restart,
            Some("true".into()),
            Origin::Desktop,
        );
        assert!(h.state.ending.is_none());
        sleep(&mut h.state, Act::StandBy, "true".into());
        anyway(&mut h.state, again(Act::TurnOff));
        assert!(h.state.ending.is_none());
        assert!(h.state.powering.busy(), "Stand By did not run and answer");
        answered(
            &mut h.state,
            id,
            again(Act::Restart),
            Some(Failed::Dismissed),
            None,
        );
        assert!(!h.state.powering.busy());
        begin(
            &mut h.state,
            Goal::Restart,
            Some("true".into()),
            Origin::Desktop,
        );
        assert!(h.state.ending.is_some(), "a Restart once it answered");
    }

    #[test]
    fn log_off_gives_up_the_power_action_under_way() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        assert!(
            h.state
                .ending
                .as_ref()
                .is_some_and(|e| e.goal == Goal::LogOff)
        );
        assert!(!h.state.powering.busy());
        let open = dialogs(&h);
        answered(
            &mut h.state,
            id,
            again(Act::StandBy),
            Some(Failed::Refused(Refused::Unsupported)),
            None,
        );
        assert_eq!(dialogs(&h), open, "the given-up Stand By refuses nothing");
        assert!(h.state.ending.is_some());
    }

    #[test]
    fn quitting_gives_up_the_power_action_under_way_so_its_dismissal_keeps_the_screen_black() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        quit(&mut h.state);
        assert!(!h.state.powering.busy());
        h.until("the fade", |s| s.session_fade.darkens());
        answered(
            &mut h.state,
            id,
            again(Act::TurnOff),
            Some(Failed::Dismissed),
            Some(Goal::TurnOff),
        );
        assert!(h.state.session_fade.darkens(), "the screen stays black");
    }

    #[test]
    fn quitting_during_a_turn_off_fade_runs_no_power_command_on_a_repeat_sigint() {
        let off = |h: &mut crate::harness::Harness| {
            go_on(
                &mut h.state,
                Goal::TurnOff,
                Some("true".into()),
                Aim::Clear,
                Updates::Leave,
                false,
                Password::No,
                false,
            );
            assert!(h.state.session_fade.fading_out());
        };
        let mut h = fading();
        ATTEMPTED.with_borrow_mut(Vec::clear);
        off(&mut h);
        crate::sessionfade::cut_out(&mut h.state);
        assert_eq!(
            ATTEMPTED.with_borrow(Vec::len),
            1,
            "without a quit, a cut fade runs the turn off"
        );

        let mut h = fading();
        ATTEMPTED.with_borrow_mut(Vec::clear);
        off(&mut h);
        quit(&mut h.state);
        crate::sessionfade::cut_out(&mut h.state);
        assert!(h.state.session_fade.darkens(), "the screen stays black");
        assert_eq!(ATTEMPTED.with_borrow(Vec::len), 0, "no power command runs");
    }

    #[test]
    fn quitting_gives_up_a_turn_off_that_waits_for_its_programs_unless_it_is_critical() {
        for critical in [false, true] {
            let mut child = sleeper();
            let (mut h, mut c, letter) = editor_asked(child.id() as i32);
            h.state.config.effects.session_fade = false;
            let e = h.state.ending.as_mut().unwrap();
            (e.goal, e.cmd) = (Goal::TurnOff, Some("true".into()));
            e.stage = closing(match critical {
                true => machine::Mode::Critical { shown: false },
                false => machine::Mode::Waiting,
            });
            ATTEMPTED.with_borrow_mut(Vec::clear);
            quit(&mut h.state);
            c.destroy(letter);
            h.roundtrip(&mut c);
            tick(&mut h.state);
            h.run_for(100);
            let ran = ATTEMPTED.with_borrow(Vec::len);
            assert_eq!(ran, usize::from(critical), "critical: {critical}");
            crate::crash::not_ending();
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    #[test]
    fn a_turn_off_command_that_turns_nothing_off_brings_the_desktop_back_with_a_box() {
        let mut h = fading();
        h.state.session.kept = true;
        h.state.session.apps = vec![crate::session::SavedApp {
            app_id: "foot".into(),
            entry: "foot.desktop".into(),
            desktop: 0,
            windows: Vec::new(),
        }];
        go_on(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        let sleeps = |h: &mut crate::harness::Harness| {
            let ran = ATTEMPTED.with_borrow(Vec::len);
            sleep(&mut h.state, Act::StandBy, "true".into());
            ATTEMPTED.with_borrow(Vec::len) > ran
        };
        assert!(!sleeps(&mut h), "in the fade");
        crate::sessionfade::cut_out(&mut h.state);
        h.until("the answer", |s| s.powering.done.is_some());
        assert!(h.state.session_fade.darkens());
        assert!(!sleeps(&mut h), "on the black screen");
        h.until("the desktop", |s| !s.session_fade.darkens());
        assert_eq!(dialogs(&h), 1);
        assert!(!crate::crash::is_ending() && !h.state.session.kept);
        crate::session::save(&mut h.state);
        assert_eq!(
            h.state.session.apps.len(),
            1,
            "the empty desktop leaves the list"
        );
        assert!(sleeps(&mut h));

        let id = h.state.powering.begin();
        answered(&mut h.state, id, again(Act::TurnOff), None, None);
        assert!(h.state.powering.done.is_some());
        quit(&mut h.state);
        assert!(
            h.state.powering.done.is_none(),
            "the session ends after all"
        );
        crate::crash::not_ending();
    }

    #[test]
    fn an_empty_power_command_is_refused_with_every_program_open() {
        for critical in [false, true] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            h.map_titled(&mut c, "org.example.Writer", "Report", (400, 300));
            match critical {
                true => begin_critical(&mut h.state, " ".into()),
                false => begin(
                    &mut h.state,
                    Goal::TurnOff,
                    Some(String::new()),
                    Origin::Desktop,
                ),
            }
            h.roundtrip(&mut c);
            assert!(h.state.ending.is_none());
            assert!(c.side.closes.is_empty());
            assert_eq!(dialogs(&h), 1, "the refusal's box");
        }
    }

    #[test]
    fn a_critical_battery_gives_up_the_power_action_under_way() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        begin_critical(&mut h.state, "true".into());
        assert!(h.state.ending.as_ref().is_some_and(|e| e.stage.critical()));
        let open = dialogs(&h);
        answered(
            &mut h.state,
            id,
            again(Act::Restart),
            Some(Failed::Refused(Refused::Unsupported)),
            None,
        );
        assert_eq!(dialogs(&h), open);
        let critical = h.state.powering.begin();
        answered(&mut h.state, id, again(Act::Restart), None, None);
        assert!(
            h.state.powering.busy(),
            "the old answer leaves the critical attempt {critical}"
        );
    }

    #[test]
    fn a_power_action_with_no_answer_in_time_is_refused_and_given_up() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        let open = dialogs(&h);
        crate::crash::ending();
        h.state.session.kept = true;
        late(&mut h.state, id, Act::Restart, false);
        assert_eq!(dialogs(&h), open + 1);
        assert!(
            crate::crash::is_ending() && h.state.session.kept,
            "a restart that goes through late restores the saved session"
        );
        crate::crash::not_ending();
        assert!(!h.state.powering.busy());
        answered(
            &mut h.state,
            id,
            again(Act::Restart),
            Some(Failed::Refused(Refused::Unsupported)),
            None,
        );
        assert_eq!(dialogs(&h), open + 1, "the late answer shows nothing");
        let next = h.state.powering.begin();
        late(&mut h.state, id, Act::Restart, false);
        assert!(
            h.state.powering.busy(),
            "the old deadline leaves attempt {next}"
        );
        assert_eq!(
            reason(Act::Restart, &Refused::Late),
            "It had not happened after 2 minutes."
        );
    }

    #[test]
    fn a_custom_sleep_command_past_the_deadline_holds_nothing_back_and_still_reports() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        let open = dialogs(&h);
        late(&mut h.state, id, Act::StandBy, true);
        assert_eq!(dialogs(&h), open, "no box at the deadline");
        assert!(!h.state.powering.busy());
        let next = h.state.powering.begin();
        let failed = Some(Failed::Refused(Refused::Failed("no locker".into())));
        answered(&mut h.state, id, again(Act::StandBy), failed.clone(), None);
        assert_eq!(dialogs(&h), open + 1, "a failure after it still shows");
        assert!(h.state.powering.busy(), "attempt {next} is under way");
        late(&mut h.state, next, Act::StandBy, true);
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        let shown = dialogs(&h);
        answered(&mut h.state, next, again(Act::StandBy), failed, None);
        assert_eq!(dialogs(&h), shown, "Log Off gave it up");
    }

    #[test]
    fn a_lingering_sleep_command_failing_after_a_turn_off_began_brings_nothing_back() {
        let mut h = fading();
        let id = h.state.powering.begin();
        late(&mut h.state, id, Act::StandBy, true);
        go_on(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert!(h.state.session_fade.fading_out());
        let failed = Some(Failed::Refused(Refused::Failed("no locker".into())));
        answered(&mut h.state, id, again(Act::StandBy), failed, None);
        assert!(h.state.session_fade.fading_out(), "the screen stays faded");
        assert_eq!(dialogs(&h), 0, "no box over the shutdown");
        crate::crash::not_ending();
    }

    #[test]
    fn a_power_action_whose_thread_does_not_start_brings_the_session_back() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.fsjobs.refuse_threads = true;
        crate::crash::ending();
        let open = dialogs(&h);
        let how = Run {
            override_inhibitors: false,
            unattended: false,
            wind_down_for: None,
            faded: false,
            updates: Updates::Leave,
        };
        attempt(&mut h.state, Act::Restart, "true".into(), Aim::Clear, how);
        assert!(!h.state.powering.busy());
        assert!(!crate::crash::is_ending());
        assert_eq!(dialogs(&h), open + 1);
    }

    #[test]
    fn a_panicking_power_action_still_answers() {
        assert_eq!(
            unpanicked(|| panic!("a bug")),
            Some(Failed::Refused(Refused::Internal))
        );
        assert_eq!(unpanicked(|| None), None);
    }

    #[test]
    fn a_new_attempt_gives_up_the_one_under_way() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let first = h.state.powering.begin();
        let second = h.state.powering.begin();
        let open = dialogs(&h);
        answered(
            &mut h.state,
            first,
            again(Act::Restart),
            Some(Failed::Refused(Refused::Unsupported)),
            None,
        );
        assert_eq!(dialogs(&h), open, "the first answers nothing");
        assert!(h.state.powering.busy(), "attempt {second} is under way");
    }

    #[test]
    fn a_restart_into_given_up_on_before_its_reboot_clears_its_target() {
        let Some(f) = crate::restartinto::tests::logind("yes", "yes", &[]) else {
            return;
        };
        let failed = restart_into(&f.client, &target_b(), false, &ticket(true), || {
            panic!("no reboot")
        });
        assert_eq!(failed, Some(Failed::Dismissed));
        assert_eq!(*f.set.lock().unwrap(), ["entry \"b.conf\"", "entry \"\""]);
    }

    #[test]
    fn a_target_given_up_on_during_its_reboot_is_cleared_by_the_next_power_action() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        let t = ticket(false);
        let failed = restart_into(&f.client, &target_b(), true, &t, || {
            t.newest.fetch_add(1, Ordering::SeqCst);
            Some(Failed::Dismissed)
        });
        assert_eq!(failed, Some(Failed::Dismissed));
        assert_eq!(
            *f.set.lock().unwrap(),
            ["entry \"b.conf\""],
            "no prompt once given up on"
        );
        assert_eq!(zbus::block_on(clear(&f.client, None, true, false)), None);
        assert_eq!(f.held.lock().unwrap().entry, "", "the next action read it");
    }

    #[test]
    fn a_target_set_from_outside_clears_with_a_password_prompt_before_any_power_action() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        f.hold("b.conf", true);
        assert_eq!(
            zbus::block_on(clear(&f.client, None, false, false)),
            Some("B".into()),
            "without a prompt it stays, and the action is held back"
        );
        assert_eq!(f.held.lock().unwrap().entry, "b.conf");
        assert_eq!(zbus::block_on(clear(&f.client, None, true, false)), None);
        assert_eq!(
            *f.held.lock().unwrap(),
            Default::default(),
            "the entry and the firmware flag"
        );
        assert_eq!(zbus::block_on(clear(&f.client, None, true, false)), None);
        assert_eq!(
            f.set.lock().unwrap().len(),
            2,
            "nothing set, nothing cleared"
        );
    }

    #[test]
    fn a_firmware_flag_that_will_not_clear_is_named() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        f.hold("", true);
        assert_eq!(
            zbus::block_on(clear(&f.client, None, false, false)),
            Some("Firmware Setup".into())
        );
    }

    #[test]
    fn a_critical_battery_clears_without_a_prompt_and_goes_on_regardless() {
        let Some(f) = crate::restartinto::tests::logind_asking_to_clear() else {
            return;
        };
        f.hold("b.conf", true);
        assert_eq!(zbus::block_on(clear(&f.client, None, false, true)), None);
        let Some(f) = crate::restartinto::tests::logind("yes", "yes", &[]) else {
            return;
        };
        f.hold("b.conf", false);
        assert_eq!(zbus::block_on(clear(&f.client, None, false, true)), None);
        assert_eq!(f.held.lock().unwrap().entry, "");
    }

    #[test]
    fn a_set_target_moves_the_power_action_before_the_fade() {
        let Some(f) = crate::restartinto::tests::logind("yes", "yes", &[]) else {
            return;
        };
        let ask = |aim| zbus::block_on(allowed(Some(&f.client), None, aim, true, false));
        assert_eq!(ask(Aim::Clear), Ok((Password::No, Aim::Clear)));
        f.hold("b.conf", false);
        assert_eq!(ask(Aim::Clear), Ok((Password::Yes, Aim::Clear)));
        assert_eq!(
            ask(Aim::Leave),
            Ok((Password::No, Aim::Leave)),
            "going ahead anyway leaves it"
        );
        assert_eq!(f.held.lock().unwrap().entry, "b.conf", "read, not cleared");
    }

    #[test]
    fn a_target_that_will_not_clear_asks_whether_to_go_ahead_anyway() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        for (act, go) in [
            (Act::Restart, "&Restart Anyway"),
            (Act::TurnOff, "&Turn Off Anyway"),
            (Act::Hibernate, "&Hibernate Anyway"),
        ] {
            let id = h.state.powering.begin();
            answered(
                &mut h.state,
                id,
                again(act),
                Some(Failed::Aimed("B".into())),
                None,
            );
            let d = &h.state.dialogs.views.last().expect("the box").dialog;
            assert_eq!(
                d.text,
                format!(
                    "The computer is set to start B the next time it starts, and Reprise could \
                     not change that.\n\nDo you want to {} anyway?",
                    act.on("the")
                )
            );
            let buttons = d.message_buttons();
            let labels: Vec<&str> = buttons.iter().map(|b| b.0.as_str()).collect();
            assert_eq!(labels, [go, "Cancel"]);
            assert_eq!(
                d.answers()[0],
                crate::dialog::Outcome::PowerAnyway(again(act))
            );
            assert!(buttons[1].2, "Cancel is the default");
            h.state.close_dialog_at(dialogs(&h) - 1);
        }
    }

    #[test]
    fn going_ahead_anyway_ends_the_session_again_leaving_the_target() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state
            .apply_dialog(crate::dialog::Outcome::PowerAnyway(again(Act::Restart)));
        let e = h.state.ending.as_ref().expect("the restart under way");
        assert_eq!((e.goal, &e.aim), (Goal::Restart, &Aim::Leave));
    }

    #[test]
    fn a_guarded_or_held_restart_target_asks_for_the_password_up_front() {
        let guarded = Aim::Into(BootTarget::firmware(true));
        assert_eq!(Password::No.with(&guarded, false), Password::Yes);
        assert_eq!(
            Password::OverInhibitors.with(&Aim::Clear, false),
            Password::OverInhibitors
        );
        assert_eq!(Password::No.with(&Aim::Clear, true), Password::Yes);
        let open = Aim::Into(BootTarget::firmware(false));
        assert_eq!(Password::No.with(&open, false), Password::No);
    }

    #[test]
    fn a_refused_restart_target_reboots_nothing() {
        let Some(f) = crate::restartinto::tests::logind("no", "no", &[]) else {
            return;
        };
        let target = BootTarget {
            entry: Some("b.conf".into()),
            title: "B".into(),
            password: false,
        };
        let failed = restart_into(&f.client, &target, false, &ticket(false), || {
            panic!("no reboot")
        });
        assert_eq!(failed, Some(Failed::Refused(Refused::NotAllowed)));
        assert!(f.set.lock().unwrap().is_empty());
    }

    #[test]
    fn a_restart_target_is_asked_about_again_before_anything_closes() {
        let Some(f) = crate::restartinto::tests::logind("challenge", "na", &["a.conf"]) else {
            return;
        };
        let entry = |id: &str| BootTarget {
            entry: Some(id.into()),
            title: id.to_uppercase(),
            password: false,
        };
        let now = zbus::block_on(target_now(&f.client, entry("a.conf")));
        assert_eq!(
            now.map(|b| b.password),
            Ok(true),
            "the password logind asks for now"
        );
        assert_eq!(
            zbus::block_on(target_now(&f.client, entry("b.conf"))),
            Err(Refused::Failed(
                "\"B.CONF\" is no longer a boot entry.".into()
            ))
        );
        let firmware = BootTarget {
            entry: None,
            title: "Firmware Setup".into(),
            password: false,
        };
        assert_eq!(
            zbus::block_on(target_now(&f.client, firmware)),
            Err(Refused::Unsupported)
        );
        assert!(f.set.lock().unwrap().is_empty());
    }

    #[test]
    fn the_warning_icon_is_drawn_at_the_scale_of_the_prompts_output() {
        use smithay::output::Scale;
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = crate::icon::two_outputs("classic", &root);
        let one = (h.state.scene.outputs().iter())
            .find(|o| o.name() == "TEST-1")
            .cloned()
            .unwrap();
        let rescale = |h: &mut crate::harness::Harness, s| {
            one.change_current_state(None, None, Some(s), None);
            h.state.update_layout();
            crate::icon::land(h);
        };
        let width = |h: &crate::harness::Harness| picture(h).map(|c| c.width);
        h.pointer_to(100.0, 100.0);
        rescale(&mut h, Scale::Fractional(1.5));
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        sync_prompt(&mut h.state);
        crate::icon::land(&mut h);
        assert_eq!(width(&h), Some(64), "drawn at 2 for 150%");
        rescale(&mut h, Scale::Integer(1));
        assert_eq!(width(&h), Some(32), "at 100%");
        rescale(&mut h, Scale::Fractional(1.25));
        assert_eq!(width(&h), Some(64), "at 125%");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_refit_to_a_cold_scale_shows_the_warning_icon_at_the_new_size_until_it_lands() {
        use smithay::output::Scale;
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = crate::icon::two_outputs("classic", &root);
        let one = (h.state.scene.outputs().iter())
            .find(|o| o.name() == "TEST-1")
            .cloned()
            .unwrap();
        let rescale = |h: &mut crate::harness::Harness, s| {
            one.change_current_state(None, None, Some(Scale::Integer(s)), None);
            h.state.update_layout();
        };
        let red_at = |h: &crate::harness::Harness, px| {
            picture(h).is_some_and(|c| c.width == px && crate::icon::red(&c))
        };
        h.pointer_to(100.0, 100.0);
        rescale(&mut h, 2);
        prompt(&mut h);
        crate::icon::land(&mut h);
        assert!(red_at(&h, 64), "opened at 2");
        for (scale, px) in [(1, 32), (3, 96)] {
            rescale(&mut h, scale);
            assert!(
                red_at(&h, px),
                "at {scale} the icon shown before stands in at {px} px"
            );
            crate::icon::land(&mut h);
            assert!(red_at(&h, px), "and the icon at {scale} once it lands");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_cold_warning_icon_lands_on_the_open_prompt() {
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = prompted(&root);
        let blank = picture(&h).expect("a stand-in in the picture's place");
        assert!(
            blank.pixels.iter().all(|&p| p == 0),
            "the stand-in is blank"
        );
        crate::icon::land(&mut h);
        assert!(
            picture(&h).is_some_and(|c| crate::icon::red(&c)),
            "the prompt took the icon"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_prompts_task_button_wears_the_log_off_icon() {
        let root = crate::icon::svg_theme(&["dialog-warning", "system-log-out"], &[]);
        let mut h = prompted(&root);
        h.state.redraw_taskbars();
        crate::icon::land(&mut h);
        let i = prompt_index(&h.state).expect("the prompt");
        let title = h.state.dialogs.views[i].dialog.title.clone();
        let icon = (h.state.bars.iter())
            .filter_map(|b| b.drawn.as_ref())
            .flat_map(|d| &d.state.tasks)
            .find(|t| t.title == title)
            .expect("the prompt's task button")
            .icon
            .clone();
        assert!(icon.is_some_and(|c| crate::icon::red(&c)));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_prompt_waits_once_under_a_welcome_panel_and_opens_after_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let leave = reprisekit::powerpanel::Leave::SwitchUser { live: false };
        h.state.open_dialog(crate::dialog::Dialog::log_off(leave));
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        sync_prompt(&mut h.state);
        sync_prompt(&mut h.state);
        assert_eq!(prompt_index(&h.state), None, "not over the panel");
        assert!(h.state.dialog_is_modal());
        assert_eq!(h.state.dialogs.held.len(), 1, "held once");
        h.state.close_dialog_at(0);
        assert!(prompt_index(&h.state).is_some(), "up once the panel closes");
    }

    #[test]
    fn with_no_output_the_prompt_is_built_once_one_arrives() {
        use reprisekit::icontheme::{IconCache, IconTheme};
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        for _ in 0..3 {
            tick(&mut h.state);
        }
        assert!(
            !crate::icon::waits_on(&h, crate::icon::IconWaiter::SessionEnd),
            "no prompt is built while no output can show it"
        );
        h.output("TEST-1", 1024, 768);
        tick(&mut h.state);
        assert!(
            prompt_index(&h.state).is_some(),
            "up once an output arrives"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_close_box_on_the_prompt_cancels_the_session_end() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        sync_prompt(&mut h.state);
        crate::consent::tests::arm(&mut h);
        let i = prompt_index(&h.state).expect("the prompt");
        h.click_dialog_close(i);
        assert!(h.state.ending.is_none(), "the session end is cancelled");
        tick(&mut h.state);
        assert_eq!(prompt_index(&h.state), None, "and the prompt stays closed");
    }

    #[test]
    fn the_prompt_takes_no_bare_letter_as_end_now_and_alt_n_presses_it() {
        use crate::consent::tests::{arm, tap};
        use crate::inputproto::InputSource::Physical;
        const KEY_E: u32 = 18;
        const KEY_N: u32 = 49;
        const KEY_LEFTALT: u32 = 56;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.terminal", "Terminal", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        h.dispatch();
        arm(&mut h);
        let up = stage(&h);
        assert!(matches!(up, Some(Stage::Asking { prompted: true, .. })));
        for key in [KEY_N, KEY_E] {
            tap(&mut h, Physical, key);
            assert_eq!(stage(&h), up, "a bare letter answers nothing");
        }
        let alt = |h: &mut crate::harness::Harness, down| {
            let key = (KEY_LEFTALT + 8).into();
            h.from(Physical, |s| {
                s.handle_key(key, down, smithay::backend::input::InputTime::now())
            });
        };
        let terminal = Holder {
            who: "reprise.terminal".into(),
            why: "A program is still running".into(),
            shutdown_only: false,
            pid: None,
        };
        hear(&mut h.state, vec![job(), terminal]);
        alt(&mut h, true);
        tap(&mut h, Physical, KEY_N);
        alt(&mut h, false);
        assert_eq!(stage(&h), up, "a row added in that turn holds Alt+N back");
        age_end_now(&mut h);
        alt(&mut h, true);
        tap(&mut h, Physical, KEY_N);
        alt(&mut h, false);
        assert!(
            matches!(stage(&h), Some(Stage::Closing { .. })),
            "Alt+N answers End Now"
        );
    }

    #[test]
    fn a_click_on_the_prompts_title_takes_the_keyboard_back_from_a_window() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (200, 150));
        asking(&mut h, Goal::Restart);
        hear(&mut h.state, vec![job()]);
        let i = prompt_index(&h.state).expect("the prompt");
        let id = h.state.dialogs.views[i].id;
        assert_eq!(
            h.state.active_dialog_id(),
            Some(id),
            "the prompt takes the keyboard"
        );
        h.state.focus_window(w.id);
        assert_eq!(h.state.active_dialog_id(), None, "Notepad took it");
        let i = prompt_index(&h.state).unwrap();
        let v = &h.state.dialogs.views[i];
        let cap = v.layout.caption;
        let (x, y) = (v.x + cap.x + 30, v.y + cap.y + cap.height / 2);
        h.click(f64::from(x), f64::from(y));
        assert_eq!(
            h.state.active_dialog_id(),
            Some(id),
            "the click gives it back"
        );
        let top = h.state.dialogs.views.last().map(|v| v.id);
        assert_eq!(top, Some(id), "and raises the prompt");
    }

    /// A point on the prompt's End Now.
    fn end_now_at(h: &crate::harness::Harness) -> (f64, f64) {
        use crate::dialog::DialogHit;
        let i = prompt_index(&h.state).expect("the prompt");
        let v = &h.state.dialogs.views[i];
        let form = v.dialog.form().unwrap().open_page();
        let item = (form.items.iter()).position(|it| it.id == endsession::END_NOW);
        let (w, hh) = v.layout.size;
        (0..hh)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| (f64::from(v.x + x), f64::from(v.y + y)))
            .find(|&at| {
                matches!(
                    h.state.scene_hit(at.into()),
                    crate::input::Hit::Dialog {
                        button: Some(DialogHit::Control(hit)),
                        ..
                    } if Some(hit.item) == item
                )
            })
            .expect("End Now on screen")
    }

    /// Have the prompt count as opened now, however long the test took to get here.
    fn just_opened(h: &mut crate::harness::Harness) {
        let i = prompt_index(&h.state).expect("the prompt");
        let dialog = &mut h.state.dialogs.views[i].dialog;
        dialog.end_session_form().unwrap().set_armed();
    }

    #[test]
    fn a_readers_press_on_end_now_waits_for_the_arm_as_a_click_does() {
        const LEFT: u32 = 0x110;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (200, 150));
        asking(&mut h, Goal::Restart);
        hear(&mut h.state, vec![job()]);
        let up = stage(&h);
        h.state.focus_window(w.id);
        let at = end_now_at(&h);
        just_opened(&mut h);
        crate::access::click(&mut h.state, at, LEFT);
        assert!(
            h.state.active_dialog_id().is_some(),
            "it gives the box the keyboard"
        );
        assert_eq!(stage(&h), up, "and answers nothing");
        crate::access::click(&mut h.state, at, LEFT);
        h.click(at.0, at.1);
        assert_eq!(
            stage(&h),
            up,
            "a second press inside the arm answers nothing"
        );
        crate::consent::tests::arm(&mut h);
        crate::access::click(&mut h.state, at, LEFT);
        assert!(
            matches!(stage(&h), Some(Stage::Parting { .. })),
            "once armed it presses End Now"
        );
    }

    #[test]
    fn a_warning_icon_that_never_decodes_gives_way_to_the_question_mark() {
        let root = crate::icon::svg_theme(&["dialog-question"], &["dialog-warning"]);
        let mut h = prompted(&root);
        crate::icon::land(&mut h);
        assert!(
            picture(&h).is_some_and(|c| crate::icon::red(&c)),
            "the question mark shows once the warning sign fails"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn win(id: u32, pid: Option<i32>, app: &str, title: &str, owner: Option<u32>) -> Shown<u32> {
        Shown {
            id,
            pid,
            app_id: app.into(),
            title: title.into(),
            owner,
        }
    }

    fn holder(who: &str, why: &str, shutdown_only: bool) -> Holder {
        Holder {
            who: who.into(),
            why: why.into(),
            shutdown_only,
            pid: None,
        }
    }

    #[test]
    fn windows_group_into_programs_by_process() {
        let got = group(vec![
            win(1, Some(10), "reprise-notepad", "Notepad", Some(2)),
            win(2, Some(10), "reprise-notepad", "Untitled - Notepad", None),
            win(3, Some(11), "foot", "", None),
            win(4, None, "x", "No pid", None),
            win(5, None, "x", "No pid either", None),
            win(6, Some(10), "reprise-notepad", "notes.txt - Notepad", None),
        ]);
        let names: Vec<&str> = got.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["Untitled - Notepad", "foot", "No pid", "No pid either"]
        );
        assert_eq!(got[0].pid, Some(10));
    }

    #[test]
    fn a_window_without_a_pid_joins_its_owners_program() {
        let got = group(vec![
            win(1, None, "", "Discard the unsaved text?", Some(2)),
            win(2, None, "", "Unsaved note", None),
            win(3, None, "", "Options", Some(1)),
            win(4, None, "", "Unsaved note", None),
        ]);
        let names: Vec<&str> = got.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Unsaved note", "Unsaved note"]);
        assert_eq!(got[0].pid, None);
    }

    #[test]
    fn holders_join_their_programs_rows() {
        let programs = [Program {
            pid: Some(4),
            app_id: "org.gnome.TextEditor".into(),
            name: "Untitled Document 1 - Text Editor".into(),
        }];
        let holders = [
            holder("org.gnome.TextEditor", "Unsaved documents", false),
            holder("org.gnome.TextEditor", "Unsaved documents", false),
            holder("", "Burning a disc", false),
            holder("", "Burning a disc", false),
            holder("packagekit", "Installing updates", true),
        ];
        let got = rows(&programs, &holders, |id| {
            if id.is_empty() {
                "A program".into()
            } else {
                id.into()
            }
        });
        let pairs: Vec<(&str, &str)> = got
            .iter()
            .map(|r| (r.name.as_str(), r.reason.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("Untitled Document 1 - Text Editor", "Unsaved documents"),
                ("A program", "Burning a disc"),
                ("packagekit", "Installing updates"),
            ]
        );
    }

    #[test]
    fn a_finishing_screen_recording_holds_the_end_and_is_listed() {
        use crate::screenrecord::{Recording, Target};
        let mut h = crate::harness::Harness::new();
        let output = h.output("TEST-1", 1024, 768);
        h.state.recording = Some(Recording::stopped(Target { output, area: None }));
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: Some(Vec::new()),
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        tick(&mut h.state);
        assert!(h.state.ending.is_some(), "held");
        let i = prompt_index(&h.state).expect("the prompt");
        let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        let row = Row {
            name: "Screen recording".into(),
            reason: "Finishing the screen recording".into(),
        };
        assert!(
            endsession::set_rows(form, &[row]) == Refill::Same,
            "its one row"
        );
        h.state.recording = None;
        tick(&mut h.state);
        assert!(h.state.ending.is_none(), "it ends once the file is closed");
    }

    #[test]
    fn a_window_whose_process_holds_off_log_off_is_asked_to_close_once_it_lets_go() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.explorer", "Copying...", (300, 200));
        let w = h.state.windows[0].id;
        let copying = Holder {
            who: String::new(),
            why: "Copying files".into(),
            shutdown_only: false,
            pid: h.state.client_pid(w),
        };
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: Some(vec![copying]),
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: vec![w],
            drawn_from: None,
            parting: Parting::default(),
        });
        ask_windows(&mut h.state);
        tick(&mut h.state);
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty(), "the copy's window stays open");
        let i = prompt_index(&h.state).expect("the prompt");
        let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        let row = Row {
            name: "Copying...".into(),
            reason: "Copying files".into(),
        };
        assert!(
            endsession::set_rows(form, &[row]) == Refill::Same,
            "one row for the window and its reason"
        );
        h.state.ending.as_mut().unwrap().holders = Some(Vec::new());
        ask_windows(&mut h.state);
        ask_windows(&mut h.state);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [0], "asked once, after the copy let go");
    }

    #[test]
    fn a_window_of_an_app_holding_off_log_off_by_app_id_waits_until_it_lets_go() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "org.example.Copier", "Copying...", (300, 200));
        let mut other = h.connect();
        h.map_titled(&mut other, "org.example.Viewer", "Viewer", (300, 200));
        let unasked = h.state.windows.iter().map(|w| w.id).collect();
        let copying = Holder {
            who: "org.example.Copier".into(),
            why: "Copying files".into(),
            shutdown_only: false,
            pid: None,
        };
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: Some(vec![copying]),
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked,
            drawn_from: None,
            parting: Parting::default(),
        });
        ask_windows(&mut h.state);
        h.roundtrip(&mut c);
        h.roundtrip(&mut other);
        assert!(c.side.closes.is_empty(), "the copier's window stays open");
        assert_eq!(other.side.closes, [0], "the other app's window is asked");
        h.state.ending.as_mut().unwrap().holders = Some(Vec::new());
        ask_windows(&mut h.state);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes, [0], "asked once the copier let go");
    }

    #[test]
    fn a_modal_box_over_its_programs_window_is_not_asked_to_close() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let notepad = h.map_toplevel(&mut c, "reprise.notepad", 400, 300);
        let save = h.map_modal(&mut c, "reprise.notepad", notepad, (300, 120));
        let find = h.map_dialog(&mut c, "reprise.notepad", Some(notepad), "", (200, 100));
        h.state.ending = Some(Ending {
            goal: Goal::LogOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: Some(Vec::new()),
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Waiting),
            password: Password::No,
            unasked: vec![notepad.id, save.id, find.id],
            drawn_from: None,
            parting: Parting::default(),
        });
        ask_windows(&mut h.state);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.closes,
            [notepad.shell, find.shell],
            "the window under the box and its other window, not the box"
        );
    }

    #[test]
    fn a_log_off_ends_the_session_for_the_crash_hook_before_its_fade() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.lock.helpers.finger = |_| None;
        crate::lockview::lock(&mut h.state);
        assert!(!crate::crash::is_ending());
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        assert!(h.state.session_fade.fading_out(), "the fade runs");
        assert!(
            crate::crash::is_ending(),
            "a panic in the fade ends the process"
        );
    }

    #[test]
    fn a_committed_log_off_with_a_client_tells_it_the_session_logged_off() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        go_on(
            &mut h.state,
            Goal::LogOff,
            None,
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert_eq!(
            h.state.ended_clients,
            [crate::console::ClientsEnd::LoggedOff]
        );

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        go_on(
            &mut h.state,
            Goal::LogOff,
            None,
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert!(h.state.ended_clients.is_empty(), "no client to tell");
        assert!(h.state.session_fade.fading_out(), "the fade runs");
    }

    #[test]
    fn a_log_off_with_the_remote_desktop_server_running_tells_a_view_only_client() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::standby::rdp_changed(&mut h.state, true);
        assert!(!h.state.remote_controlled());
        go_on(
            &mut h.state,
            Goal::LogOff,
            None,
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert_eq!(
            h.state.ended_clients,
            [crate::console::ClientsEnd::LoggedOff]
        );
    }

    #[test]
    fn a_log_off_beside_another_reprise_session_leaves_the_remote_desktop_server_to_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.env.defers_user_units = true;
        crate::standby::rdp_changed(&mut h.state, true);
        assert!(
            !h.state.standby.rdp_on(),
            "the server is the other session's"
        );
        go_on(
            &mut h.state,
            Goal::LogOff,
            None,
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert!(h.state.ended_clients.is_empty(), "its clients stay");
    }

    #[test]
    fn a_log_off_beside_another_reprise_session_leaves_the_shared_portal_running() {
        let alone = crate::spawn::SessionEnv::default();
        let log_off = Goal::LogOff;
        assert!(
            asks_portal(&alone, log_off, || false),
            "the only session asks"
        );
        assert!(
            !asks_portal(&alone, log_off, || true),
            "a session another one started beside leaves it"
        );
        let deferring = crate::spawn::SessionEnv {
            defers_user_units: true,
            ..alone
        };
        assert!(
            !asks_portal(&deferring, log_off, || true),
            "a deferring one leaves it"
        );
        for goal in [Goal::TurnOff, Goal::Restart] {
            assert!(
                asks_portal(&deferring, goal, || true),
                "{goal:?} ends them all"
            );
        }
    }

    #[test]
    fn a_turn_off_beside_another_reprise_session_tells_its_remote_clients() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.env.defers_user_units = true;
        crate::standby::rdp_changed(&mut h.state, true);
        go_on(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            Aim::Clear,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert_eq!(
            h.state.ended_clients,
            [crate::console::ClientsEnd::PoweredOff]
        );
    }

    #[test]
    fn the_end_runs_once_after_the_fade_the_answer_and_the_sound() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut h = crate::harness::Harness::new();
        let faded: fn(&mut Wait) = |w| w.faded = true;
        let told: fn(&mut Wait) = |w| w.told = true;
        let heard: fn(&mut Wait) = |w| w.heard = true;
        for marks in [
            [faded, told, heard],
            [told, heard, faded],
            [heard, faded, told],
        ] {
            let ends = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&ends);
            let wait = Mutex::new(Wait {
                faded: false,
                told: false,
                heard: false,
                end: Some(Box::new(move |_| {
                    counted.fetch_add(1, Ordering::Relaxed);
                })),
            });
            arrive(&wait, &mut h.state, marks[0]);
            arrive(&wait, &mut h.state, marks[1]);
            assert_eq!(ends.load(Ordering::Relaxed), 0, "two of the three arrived");
            arrive(&wait, &mut h.state, marks[2]);
            assert_eq!(ends.load(Ordering::Relaxed), 1, "all three arrived");
            arrive(&wait, &mut h.state, told);
            assert_eq!(
                ends.load(Ordering::Relaxed),
                1,
                "the timer's late answer ends nothing"
            );
        }
    }

    #[test]
    fn the_end_saves_screenshots_with_the_desktop_up_and_fades_after() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.effects.session_fade = true;
        h.state.config.effects.session_fade_out_ms = 400;
        let saving = h.state.shots.saves.hold();
        let ends = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ends);
        let end: OnLoop = Box::new(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        fade_out(&mut h.state, true, true, SAVE_SHOTS, end);
        h.run_for(300);
        assert!(
            !h.state.session_fade.fading_out(),
            "no fade while the file is under way"
        );
        let notice = h
            .state
            .notify
            .log
            .get(crate::notifyview::last_own(&h.state));
        assert_eq!(
            notice.map(|e| e.n.summary.as_str()),
            Some("Saving screenshots...")
        );
        drop(saving);
        h.run_for(200);
        assert!(h.state.session_fade.fading_out(), "the file landed");
        assert_eq!(ends.load(Ordering::Relaxed), 0, "the fade is under way");
        h.run_for(400);
        assert_eq!(ends.load(Ordering::Relaxed), 1, "faded out");
    }

    #[test]
    fn a_refused_turn_off_lets_a_later_panic_restart_the_session() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::crash::ending();
        h.state.session.kept = true;
        refuse(&mut h.state, Act::TurnOff, &Refused::NotAllowed);
        assert!(!crate::crash::is_ending());
        assert!(!h.state.session.kept, "the session saves resume");
    }

    fn locked() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.lock.helpers.finger = |_| None;
        crate::lockview::lock(&mut h.state);
        h
    }

    #[test]
    fn the_lock_names_no_program_holding_off_a_turn_off() {
        let mut h = locked();
        let held = Refused::Held(vec![holder("backup", "Copying the photos", true)]);
        refuse(&mut h.state, Act::TurnOff, &held);
        let l = h.state.lock.console.as_ref().unwrap();
        let shown = l.message().unwrap_or_default();
        assert!(shown.contains("A program is preventing it."), "{shown}");
        assert!(!shown.contains("backup"), "{shown}");
    }

    #[test]
    fn the_lock_quotes_no_failed_commands_error() {
        let mut h = locked();
        let failed = Refused::Failed("\"my-poweroff\" failed: /home/anna/.secret: denied".into());
        refuse(&mut h.state, Act::TurnOff, &failed);
        let l = h.state.lock.console.as_ref().unwrap();
        let shown = l.message().unwrap_or_default();
        assert!(shown.contains(&lock_failed()), "{shown}");
        assert!(!shown.contains("my-poweroff"), "{shown}");
    }

    #[test]
    fn a_locked_session_asks_logind_without_a_password_prompt() {
        let mut h = locked();
        assert!(!prompts(&h.state));
        crate::lockview::unlock(&mut h.state);
        assert!(prompts(&h.state));
    }

    #[test]
    fn shutdown_inhibitors_hold_only_a_shutdown() {
        let h = [holder("a", "", false), holder("b", "", true)];
        assert_eq!(holding(&h, Goal::LogOff).count(), 1);
        assert_eq!(holding(&h, Goal::TurnOff).count(), 2);
        assert_eq!(holding(&h, Goal::Restart).count(), 2);
    }

    fn closing(mode: machine::Mode) -> Stage {
        Stage::Closing {
            since: std::time::Instant::now(),
            mode,
        }
    }

    /// An end of `goal` with no poll, asking and no report heard yet.
    fn asking(h: &mut crate::harness::Harness, goal: Goal) {
        h.state.ending = Some(Ending {
            goal,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: None,
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: Stage::Idle,
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        feed(&mut h.state, Event::Start { critical: false });
    }

    fn job() -> Holder {
        Holder {
            who: String::new(),
            why: "Burning a disc".into(),
            shutdown_only: false,
            pid: None,
        }
    }

    fn stage(h: &crate::harness::Harness) -> Option<Stage> {
        h.state.ending.as_ref().map(|e| e.stage)
    }

    fn listed(h: &mut crate::harness::Harness, rows: &[Row]) -> bool {
        let i = prompt_index(&h.state).expect("the prompt");
        let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        endsession::set_rows(form, rows) == Refill::Same
    }

    #[test]
    fn a_held_end_closes_nothing_and_its_cancel_leaves_every_window_and_the_saved_session() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        h.map_titled(&mut c, "reprise.explorer", "Documents", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty(), "nothing closes while held");
        assert!(
            !h.state.session.kept,
            "the session is kept only once closing"
        );
        let row = Row {
            name: "A program".into(),
            reason: "Burning a disc".into(),
        };
        assert!(
            listed(&mut h, &[row]),
            "only the holder is listed, not the windows that are not closing"
        );
        answer(&mut h.state, Choice::Cancel);
        h.roundtrip(&mut c);
        assert!(h.state.ending.is_none());
        assert!(
            c.side.closes.is_empty(),
            "a cancel leaves every window open"
        );
        assert!(!h.state.session.kept, "and the saved session alone");
    }

    const OWN: i32 = 2_000_000_001;
    const OTHER: i32 = 2_000_000_002;

    /// A Log Off that asked the portal and goes on, with Notepad (`OWN`) a Reprise program and a
    /// text editor (`OTHER`) not, each with a window.
    fn two_programs() -> (
        crate::harness::Harness,
        [crate::harness::TestClient; 2],
        [crate::harness::Toplevel; 2],
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1920, 1080);
        let mut own = h.connect_as(OWN);
        let note = h.map_titled(
            &mut own,
            "reprise.notepad",
            "notes.txt - Notepad",
            (400, 300),
        );
        let mut other = h.connect_as(OTHER);
        let letter = h.map_titled(&mut other, "org.gnome.TextEditor", "Letter", (400, 300));
        asking(&mut h, Goal::LogOff);
        let e = h.state.ending.as_ref().unwrap();
        e.parting.own.borrow_mut().insert(OWN, true);
        (h, [own, other], [note, letter])
    }

    fn closes(
        h: &mut crate::harness::Harness,
        [own, other]: &mut [crate::harness::TestClient; 2],
    ) -> [usize; 2] {
        h.roundtrip(own);
        h.roundtrip(other);
        [own.side.closes.len(), other.side.closes.len()]
    }

    #[test]
    fn the_other_programs_are_asked_first_and_reprises_own_only_once_they_have_closed() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        assert_eq!(closes(&mut h, &mut c), [0, 1], "only the text editor");
        feed(&mut h.state, Event::Deadline);
        let row = |reason: &str| Row {
            name: "Letter".into(),
            reason: reason.into(),
        };
        assert!(listed(&mut h, &[row("")]), "Notepad is not waited on");
        c[1].destroy(letter);
        h.roundtrip(&mut c[1]);
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1], "then Notepad");
        assert!(matches!(stage(&h), Some(Stage::Closing { .. })));
        assert!(prompt_index(&h.state).is_none(), "and the box is down");
    }

    #[test]
    fn a_cancel_after_end_now_still_finds_the_overruled_program_open() {
        let (mut h, mut c, [_, letter]) = two_programs();
        hear(&mut h.state, vec![unsaved(OWN)]);
        age_end_now(&mut h);
        answer(&mut h.state, Choice::EndNow);
        hear(&mut h.state, vec![unsaved(OWN)]);
        assert_eq!(closes(&mut h, &mut c), [0, 1]);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(doomed(&h.state, e), [OWN], "it ends with the closing");
        assert_eq!(programs(&h.state).len(), 2, "and is open until then");
        answer(&mut h.state, Choice::Cancel);
        assert_eq!(closes(&mut h, &mut c), [0, 1]);
        assert_eq!(programs(&h.state).len(), 2, "Cancel leaves both open");
        assert!(!h.state.session.kept, "the session saves go on");

        asking(&mut h, Goal::LogOff);
        let e = h.state.ending.as_ref().unwrap();
        e.parting.own.borrow_mut().insert(OWN, true);
        hear(&mut h.state, vec![unsaved(OWN)]);
        age_end_now(&mut h);
        answer(&mut h.state, Choice::EndNow);
        c[1].destroy(letter);
        h.roundtrip(&mut c[1]);
        tick(&mut h.state);
        h.roundtrip(&mut c[1]);
        assert!(programs(&h.state).is_empty(), "with all agreed it ends");
    }

    #[test]
    fn a_program_that_lets_go_after_end_now_is_asked_to_close_and_may_hold_again() {
        let (mut h, mut c, [_, letter]) = two_programs();
        hear(&mut h.state, vec![unsaved(OWN)]);
        age_end_now(&mut h);
        answer(&mut h.state, Choice::EndNow);
        hear(&mut h.state, Vec::new());
        let e = h.state.ending.as_ref().unwrap();
        assert!(doomed(&h.state, e).is_empty(), "the text was saved");
        hear(&mut h.state, vec![unsaved(OWN)]);
        assert_eq!(
            stage(&h),
            Some(Stage::Parting { prompted: true }),
            "a text typed since holds the end anew"
        );
        closes(&mut h, &mut c);
        c[1].destroy(letter);
        h.roundtrip(&mut c[1]);
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [0, 1], "nothing closes over it");
        hear(&mut h.state, Vec::new());
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1]);
    }

    /// [`two_programs`] with entries, asked by a Turn Off; the text editor has closed.
    fn one_closed() -> (
        crate::harness::Harness,
        [crate::harness::TestClient; 2],
        WindowId,
    ) {
        let (mut h, mut c, [_, letter]) = two_programs();
        h.state.config.effects.session_fade = true;
        h.state.config.effects.session_fade_out_ms = 400;
        h.state.app_index = ["reprise.notepad", "org.gnome.TextEditor"]
            .map(|id| {
                let entry = format!("[Desktop Entry]\nType=Application\nName={id}\nExec={id}\n");
                reprisefs::apps::parse_desktop(&entry, &format!("{id}.desktop").parse().unwrap())
                    .unwrap()
            })
            .into();
        let e = h.state.ending.as_mut().unwrap();
        (e.goal, e.cmd) = (Goal::TurnOff, Some("systemctl poweroff".into()));
        let mut second = h.connect_as(OTHER + 1);
        let bystander = h.map_titled(&mut second, "org.gnome.TextEditor", "Second", (400, 300));
        h.state.session.started = true;
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        assert_eq!(h.state.session.apps.len(), 2, "both are kept for the login");
        c[1].destroy(letter);
        h.roundtrip(&mut c[1]);
        crate::spawn::record();
        (h, c, bystander.id)
    }

    #[test]
    fn an_end_that_does_not_happen_starts_the_programs_that_closed_again_and_no_other() {
        let held = Refused::Held(vec![holder("backup", "Backing up", true)]);
        let ways = [
            None,
            Some(Failed::Dismissed),
            Some(Failed::Refused(held)),
            Some(Failed::Refused(Refused::Failed("no".into()))),
            Some(Failed::Aimed("B".into())),
        ];
        for way in ways {
            let (mut h, _c, bystander) = one_closed();
            let asks = matches!(way, Some(Failed::Aimed(_)));
            match way.clone() {
                None => answer(&mut h.state, Choice::Cancel),
                failed => {
                    finish(&mut h.state, false, false);
                    let id = h.state.powering.begin();
                    answered(&mut h.state, id, again(Act::TurnOff), failed, None);
                }
            }
            if asks {
                assert!(h.state.session.kept, "the kept list waits for the box");
                assert_eq!(crate::spawn::recorded().len(), 0, "while it asks");
                crate::spawn::record();
                h.state.apply_dialog(crate::dialog::Outcome::Close);
            }
            let started = crate::spawn::recorded();
            assert_eq!(started.len(), 1, "{way:?}: {started:?}");
            assert!(format!("{started:?}").contains("TextEditor"));
            assert!(h.state.session.returning.is_empty() && !h.state.session.kept);
            assert_eq!(h.state.session.apps.len(), 2, "{way:?}: the list stands");
            assert!(
                !h.state.session.restore_marked,
                "a crash now still restores the session"
            );
            assert!(h.state.win(bystander).is_some());
        }
    }

    #[test]
    fn going_ahead_after_all_starts_nothing_until_its_own_cancel() {
        let (mut h, _c, _) = one_closed();
        finish(&mut h.state, false, false);
        let id = h.state.powering.begin();
        let failed = Some(Failed::Aimed("B".into()));
        answered(&mut h.state, id, again(Act::TurnOff), failed, None);
        let go = crate::dialog::Outcome::PowerAnyway(again(Act::TurnOff));
        h.state.apply_dialog(go);
        assert!(h.state.ending.is_some() && h.state.session.kept);
        assert_eq!(crate::spawn::recorded().len(), 0);
        crate::spawn::record();
        answer(&mut h.state, Choice::Cancel);
        assert_eq!(crate::spawn::recorded().len(), 1);
    }

    #[test]
    fn a_turn_off_that_may_still_happen_and_a_critical_one_start_nothing_again() {
        for critical in [false, true] {
            let (mut h, _c, _) = one_closed();
            finish(&mut h.state, critical, critical);
            let id = h.state.powering.begin();
            match critical {
                true => {
                    let failed = Some(Failed::Refused(Refused::NotAllowed));
                    answered(&mut h.state, id, again(Act::TurnOff), failed, None);
                }
                false => late(&mut h.state, id, Act::TurnOff, false),
            }
            assert_eq!(crate::spawn::recorded().len(), 0, "critical: {critical}");
            assert!(h.state.session.returning.is_empty());
            crate::crash::not_ending();
        }
    }

    #[test]
    fn a_program_started_while_the_end_goes_on_leaves_the_kept_list_alone() {
        let (mut h, _c, _) = one_closed();
        finish(&mut h.state, false, false);
        let editor = h.state.app_index[1].clone();
        h.state.launch_entry(&editor);
        assert!(
            h.state.session.kept,
            "the list is not taken from the empty desktop"
        );
        let id = h.state.powering.begin();
        let failed = Some(Failed::Dismissed);
        answered(&mut h.state, id, again(Act::TurnOff), failed, None);
        assert_eq!(crate::spawn::recorded().len(), 1, "started by hand, once");
        assert!(!h.state.session.kept);
    }

    #[test]
    fn end_now_over_a_listed_logind_hold_is_refused_with_the_box_and_the_desktop_left_up() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        asking(&mut h, Goal::TurnOff);
        let e = h.state.ending.as_mut().unwrap();
        e.cmd = Some("systemctl poweroff".into());
        e.stage = closing(machine::Mode::Prompted);
        hear(&mut h.state, vec![holder("backup", "Backing up", true)]);
        sync_prompt(&mut h.state);
        age_end_now(&mut h);
        ATTEMPTED.with_borrow_mut(Vec::clear);
        let (sounds, open) = (h.state.event_sounds.clone(), dialogs(&h));
        answer(&mut h.state, Choice::EndNow);
        assert!(prompt_index(&h.state).is_some(), "Cancel stays in reach");
        assert_eq!(dialogs(&h), open + 1);
        let shown = h.state.dialogs.views.last().unwrap().dialog.text.clone();
        assert!(shown.contains("backup: Backing up"), "{shown}");
        assert!(!h.state.powering.went_on && !crate::crash::is_ending());
        assert!(h.state.ended_clients.is_empty());
        let logout = repriseaudio::sounds::Event::Logout;
        assert_eq!(
            sounds.contains(&logout),
            h.state.event_sounds.contains(&logout)
        );
        assert_eq!(ATTEMPTED.with_borrow(Vec::len), 0);

        let e = h.state.ending.as_mut().unwrap();
        e.cmd = Some("false".into());
        answer(&mut h.state, Choice::EndNow);
        h.until("a command that may go over the hold", |_| {
            !ATTEMPTED.with_borrow(Vec::is_empty)
        });
    }

    #[test]
    fn a_held_turn_off_from_the_lock_tears_nothing_down() {
        let mut h = locked();
        let held = Some(Refused::Held(vec![holder("backup", "Backing up", true)]));
        h.state.session.kept = true;
        let id = h.state.powering.begin();
        let never: OnLoop = Box::new(|_| panic!("the turn off goes on"));
        go_unless(&mut h.state, id, Act::TurnOff, held, never);
        assert!(!h.state.powering.went_on && !h.state.powering.busy());
        assert!(!h.state.session.kept, "the session saves go on");
        assert!(h.state.lock.console.as_ref().unwrap().message().is_some());

        let id = h.state.powering.begin();
        quit(&mut h.state);
        let never: OnLoop = Box::new(|_| panic!("the turn off outlives the session"));
        go_unless(&mut h.state, id, Act::TurnOff, None, never);
        crate::crash::not_ending();
    }

    /// A Log Off that asked the text editor `pid`, to be ended by its own window's close.
    fn editor_asked(
        pid: i32,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        crate::harness::Toplevel,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let id = "org.gnome.TextEditor";
        let entry = format!("[Desktop Entry]\nType=Application\nName={id}\nExec={id}\n");
        let file = format!("{id}.desktop").parse().unwrap();
        h.state.app_index = vec![reprisefs::apps::parse_desktop(&entry, &file).unwrap()];
        h.state.session.started = true;
        let mut c = h.connect_held(pid, crate::hang::process_pidfd(pid).unwrap());
        let letter = h.map_titled(&mut c, id, "Letter", (400, 300));
        asking(&mut h, Goal::LogOff);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 1);
        (h, c, letter)
    }

    #[test]
    fn a_program_still_closing_at_a_cancel_starts_again_and_one_that_asks_does_not() {
        for asks in [false, true] {
            let mut child = std::process::Command::new("sleep")
                .arg("60")
                .spawn()
                .unwrap();
            let (mut h, mut c, letter) = editor_asked(child.id() as i32);
            if asks {
                h.map_modal(&mut c, "org.gnome.TextEditor", letter, (200, 100));
            }
            crate::spawn::record();
            answer(&mut h.state, Choice::Cancel);
            assert_eq!(h.state.session.kept, !asks, "the kept list waits for it");
            c.destroy(letter);
            h.roundtrip(&mut c);
            child.kill().unwrap();
            child.wait().unwrap();
            h.until("the second look", |s| !s.session.kept);
            let started = crate::spawn::recorded().len();
            assert_eq!(started, usize::from(!asks), "asks: {asks}");
        }
    }

    fn sleeper() -> std::process::Child {
        let mut c = std::process::Command::new("sleep");
        c.arg("60").spawn().unwrap()
    }

    #[test]
    fn a_program_with_a_window_left_starts_again_only_for_what_a_closed_one_named() {
        for (asks, named) in [(true, false), (true, true), (false, false), (false, true)] {
            let mut child = sleeper();
            let (mut h, mut c, letter) = editor_asked(child.id() as i32);
            let app = "org.gnome.TextEditor";
            let second = h.map_titled(&mut c, app, "Second", (400, 300));
            if named {
                h.state.win_mut(letter.id).unwrap().reopen = Some("/d/letter".into());
            }
            h.state.session.kept = false;
            start_parting(&mut h.state);
            if asks {
                h.map_modal(&mut c, app, second, (200, 100));
            }
            c.destroy(letter);
            h.roundtrip(&mut c);
            crate::spawn::record();
            answer(&mut h.state, Choice::Cancel);
            crate::session::bring_back(&mut h.state);
            let started = crate::spawn::recorded();
            assert_eq!(
                started.len(),
                usize::from(named),
                "asks {asks}: {started:?}"
            );
            assert!(!h.state.session.kept, "the session saves go on");
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    #[test]
    fn a_cancel_waits_for_no_program_with_a_question() {
        let (mut gone, mut asker) = (sleeper(), sleeper());
        let (mut h, mut c, letter) = editor_asked(gone.id() as i32);
        let pid = asker.id() as i32;
        let mut w = h.connect_held(pid, crate::hang::process_pidfd(pid).unwrap());
        let report = h.map_titled(&mut w, "org.example.Writer", "Report", (400, 300));
        h.state.session.kept = false;
        start_parting(&mut h.state);
        h.map_modal(&mut w, "org.example.Writer", report, (200, 100));
        c.destroy(letter);
        h.roundtrip(&mut c);
        gone.kill().unwrap();
        gone.wait().unwrap();
        crate::spawn::record();
        let cancelled = Instant::now();
        answer(&mut h.state, Choice::Cancel);
        h.until("the second look", |s| !s.session.kept);
        assert!(cancelled.elapsed() < GOING);
        assert_eq!(crate::spawn::recorded().len(), 1, "the text editor");
        asker.kill().unwrap();
        asker.wait().unwrap();
    }

    #[test]
    fn a_cancel_waits_for_no_program_whose_question_was_answered_with_staying() {
        let (mut gone, mut stays) = (sleeper(), sleeper());
        let (mut h, mut c, letter) = editor_asked(gone.id() as i32);
        let pid = stays.id() as i32;
        let mut w = h.connect_held(pid, crate::hang::process_pidfd(pid).unwrap());
        let app = "org.example.Writer";
        let report = h.map_titled(&mut w, app, "Report", (400, 300));
        h.map_titled(&mut w, app, "Second report", (400, 300));
        h.state.session.kept = false;
        start_parting(&mut h.state);
        let save = h.map_modal(&mut w, app, report, (200, 100));
        w.destroy(save);
        h.roundtrip(&mut w);
        c.destroy(letter);
        h.roundtrip(&mut c);
        gone.kill().unwrap();
        gone.wait().unwrap();
        crate::spawn::record();
        let cancelled = Instant::now();
        answer(&mut h.state, Choice::Cancel);
        h.until("the second look", |s| !s.session.kept);
        assert!(cancelled.elapsed() < GOING);
        assert_eq!(crate::spawn::recorded().len(), 1, "the text editor");
        stays.kill().unwrap();
        stays.wait().unwrap();
    }

    #[test]
    fn a_program_the_user_goes_on_with_after_a_cancel_does_not_start_again() {
        type By = fn(&mut crate::harness::Harness, &crate::harness::Toplevel);
        let closes: By = |h, t| h.state.close(t.id);
        let clicks: By = |h, t| {
            let r = h.state.win(t.id).unwrap().frame_rect();
            let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
            h.click(f64::from(x), f64::from(y));
        };
        let types: By = |h, t| {
            h.state.focus_window(t.id);
            h.key(30, true);
            h.key(30, false);
        };
        for (how, by) in [("closes", closes), ("clicks", clicks), ("types", types)] {
            let mut child = sleeper();
            let (mut h, mut c, letter) = editor_asked(child.id() as i32);
            crate::spawn::record();
            answer(&mut h.state, Choice::Cancel);
            assert!(h.state.session.kept);
            by(&mut h, &letter);
            assert!(!h.state.session.kept, "{how}: the session saves go on");
            c.destroy(letter);
            h.roundtrip(&mut c);
            crate::session::bring_back(&mut h.state);
            assert!(crate::spawn::recorded().is_empty(), "{how}");
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    #[test]
    fn a_program_started_by_hand_before_or_after_a_cancel_starts_once() {
        for before in [true, false] {
            let mut child = sleeper();
            let (mut h, mut c, letter) = editor_asked(child.id() as i32);
            let mut late = h.connect_as(OTHER);
            h.map_titled(&mut late, "org.example.Late", "Late", (300, 200));
            c.destroy(letter);
            h.roundtrip(&mut c);
            let editor = h.state.app_index[0].clone();
            crate::spawn::record();
            if before {
                h.state.launch_entry(&editor);
            }
            answer(&mut h.state, Choice::Cancel);
            if !before {
                assert!(h.state.session.kept);
                h.state.launch_entry(&editor);
            }
            crate::session::bring_back(&mut h.state);
            assert_eq!(crate::spawn::recorded().len(), 1, "before: {before}");
            assert!(!h.state.session.kept);
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    #[test]
    fn a_signal_right_after_a_cancel_keeps_the_list_of_the_cancelled_end() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let (mut h, mut c, letter) = editor_asked(child.id() as i32);
        let mut other = h.connect_as(OTHER);
        h.map_titled(&mut other, "org.example.Late", "Late", (300, 200));
        c.destroy(letter);
        h.roundtrip(&mut c);
        assert!(h.state.ending.is_some(), "the late window keeps the end");
        answer(&mut h.state, Choice::Cancel);
        crate::crash::ending();
        crate::spawn::record();
        crate::session::bring_back(&mut h.state);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(crate::spawn::recorded().is_empty(), "nothing starts now");
        crate::session::end(&mut h.state);
        let kept: Vec<&str> = (h.state.session.apps.iter())
            .map(|a| a.app_id.as_str())
            .collect();
        assert_eq!(kept, ["org.gnome.TextEditor"]);
        crate::crash::not_ending();
    }

    #[test]
    fn an_end_that_asks_no_portal_closes_reprises_own_programs_first() {
        let (mut h, mut c, [note, _]) = two_programs();
        h.state.ending = None;
        h.state.env.defers_user_units = true;
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        let e = h.state.ending.as_ref().unwrap();
        e.parting.own.borrow_mut().insert(OWN, true);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        assert_eq!(
            closes(&mut h, &mut c),
            [1, 0],
            "Notepad may have a question"
        );
        let save = h.map_modal(&mut c[0], "reprise.notepad", note, (200, 100));
        feed(&mut h.state, Event::Deadline);
        let row = Row {
            name: "notes.txt - Notepad".into(),
            reason: "It is asking you a question".into(),
        };
        assert!(listed(&mut h, &[row]));
        c[0].destroy(save);
        c[0].destroy(note);
        h.roundtrip(&mut c[0]);
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1]);
        h.state.ending = None;
    }

    /// The text under the prompt's list.
    fn outro(h: &crate::harness::Harness) -> String {
        let i = prompt_index(&h.state).expect("the prompt");
        let form = h.state.dialogs.views[i].dialog.form().unwrap().open_page();
        match form.item("outro").map(|i| &i.control) {
            Some(reprisekit::controls::form::Control::Lines(lines)) => lines.join(" "),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_box_says_what_cancel_does_for_the_programs_that_closed() {
        for (restore, says) in [
            (
                true,
                "Programs that have already closed then start again, some of them without their \
                 documents, and some stay closed.",
            ),
            (false, "Programs that have already closed stay closed."),
        ] {
            let (mut h, mut c, [_, letter]) = two_programs();
            h.state.config.session.restore = restore;
            let second = h.map_titled(&mut c[1], "org.gnome.TextEditor", "Second", (400, 300));
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            let save = h.map_modal(&mut c[1], "org.gnome.TextEditor", second, (500, 200));
            feed(&mut h.state, Event::Deadline);
            assert!(outro(&h).ends_with("click Cancel."), "{}", outro(&h));
            let id = |h: &crate::harness::Harness| {
                h.state.dialogs.views[prompt_index(&h.state).unwrap()].id
            };
            let was = id(&h);
            let before = Instant::now();
            c[1].destroy(letter);
            h.roundtrip(&mut c[1]);
            tick(&mut h.state);
            assert!(outro(&h).ends_with(says), "{}", outro(&h));
            assert_eq!(id(&h), was, "the open box takes the text");
            let e = h.state.ending.as_ref().unwrap();
            assert!(
                e.rows_added.is_some_and(|t| t >= before),
                "End Now waits, as the buttons moved"
            );
            assert_eq!(h.state.focused, Some(save.id), "the keys stay there");
            let i = prompt_index(&h.state).unwrap();
            assert!(!h.state.dialog_covers(i, save.id));
        }
    }

    #[test]
    fn a_program_that_asks_is_listed_by_the_window_it_asks_about() {
        let (mut h, mut c, _) = two_programs();
        let second = h.map_titled(&mut c[1], "org.gnome.TextEditor", "Second", (400, 300));
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        feed(&mut h.state, Event::Deadline);
        let row = |name: &str, reason: &str| Row {
            name: name.into(),
            reason: reason.into(),
        };
        assert!(listed(&mut h, &[row("Letter", "")]));
        let save = h.map_modal(&mut c[1], "org.gnome.TextEditor", second, (200, 100));
        tick(&mut h.state);
        assert!(listed(
            &mut h,
            &[row("Second", "It is asking you a question")]
        ));
        answer(&mut h.state, Choice::Show(0));
        assert_eq!(h.state.focused, Some(save.id), "the row leads to it");
    }

    #[test]
    fn on_a_small_screen_the_box_and_a_question_share_it_or_the_questions_buttons_show() {
        for (off_centre, tall) in [(-3, 150), (0, 150), (3, 150), (-3, 300), (3, 300)] {
            let mut h = crate::harness::Harness::new();
            let out = h.output("TEST-1", 800, 600);
            let mut c = h.connect_as(OTHER);
            let letter = h.map_titled(&mut c, "org.gnome.TextEditor", "Letter", (700, 500));
            asking(&mut h, Goal::LogOff);
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            let save = h.map_modal(&mut c, "org.gnome.TextEditor", letter, (500, tall));
            let area = h.state.usable_area(Some(&out));
            let q = h.state.win(save.id).unwrap().frame_rect();
            let y = area.y + (area.height - q.height) / 2 + off_centre;
            (h.state).move_to(save.id, area.x + (area.width - q.width) / 2, y);
            feed(&mut h.state, Event::Deadline);
            let q = h.state.win(save.id).unwrap().frame_rect();
            let v = &h.state.dialogs.views[prompt_index(&h.state).unwrap()];
            let frame = Rect::new(v.x, v.y, v.layout.size.0, v.layout.size.1);
            assert_eq!(frame.intersects(q), tall == 300, "{frame:?}, {q:?}");
            assert!([frame, q].iter().all(|r| r.intersect(&area) == *r));
            let buttons = Rect::new(q.x, q.bottom() - 40, q.width, 40);
            assert!(!frame.intersects(buttons), "{frame:?} over {q:?}");
        }
    }

    #[test]
    fn a_log_off_begun_before_the_programs_are_back_keeps_them_for_its_own_cancel() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = "org.gnome.TextEditor";
        let entry = format!("[Desktop Entry]\nType=Application\nName={id}\nExec={id}\n");
        let entry =
            reprisefs::apps::parse_desktop(&entry, &format!("{id}.desktop").parse().unwrap());
        h.state.app_index = vec![entry.unwrap()];
        h.state.session.apps = vec![crate::session::SavedApp {
            app_id: id.into(),
            entry: format!("{id}.desktop"),
            desktop: 0,
            windows: Vec::new(),
        }];
        h.state.session.returning = vec![Returning {
            window: WindowId::next(),
            app_id: id.into(),
            pid: Some(OTHER),
            reopen: None,
            theirs: false,
        }];
        h.state.session.kept = true;
        asking(&mut h, Goal::LogOff);
        crate::spawn::record();
        crate::session::bring_back(&mut h.state);
        assert!(crate::spawn::recorded().is_empty(), "nothing starts now");
        assert!(h.state.session.kept, "and the kept list stands");
        crate::spawn::record();
        answer(&mut h.state, Choice::Cancel);
        assert_eq!(crate::spawn::recorded().len(), 1);
        assert!(h.state.session.returning.is_empty() && !h.state.session.kept);
    }

    #[test]
    fn a_box_of_reprises_own_is_no_answer_while_the_other_programs_part() {
        let (mut h, mut c, [note, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let find = h.map_modal(&mut c[0], "reprise.notepad", note, (200, 100));
        let e = h.state.ending.as_ref().unwrap();
        assert!(questions(&h.state, e).is_empty(), "{find:?}");
        let save = h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (200, 100));
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(questions(&h.state, e), [save.id]);
    }

    #[test]
    fn the_box_leaves_a_programs_question_in_sight_with_the_keyboard() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let save = h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (500, 200));
        assert_eq!(h.state.focused, Some(save.id));
        feed(&mut h.state, Event::Deadline);
        let row = Row {
            name: "Letter".into(),
            reason: "It is asking you a question".into(),
        };
        assert!(listed(&mut h, &[row]));
        let frame = |h: &crate::harness::Harness| {
            let v = &h.state.dialogs.views[prompt_index(&h.state).unwrap()];
            Rect::new(v.x, v.y, v.layout.size.0, v.layout.size.1)
        };
        let question = h.state.win(save.id).unwrap().frame_rect();
        assert!(!frame(&h).intersects(question), "{:?}", frame(&h));
        assert!(
            !h.state.dialog_has_keyboard(),
            "the keys go to the question"
        );

        let i = prompt_index(&h.state).unwrap();
        h.state.move_dialog(i, question.x, question.y);
        tick(&mut h.state);
        assert!(frame(&h).intersects(question), "a box the user moved stays");
        c[1].destroy(save);
        h.roundtrip(&mut c[1]);
        let next = h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (500, 200));
        tick(&mut h.state);
        let question = h.state.win(next.id).unwrap().frame_rect();
        assert!(
            !frame(&h).intersects(question),
            "the next question moves it away"
        );
        assert_eq!(h.state.focused, Some(next.id));
        assert!(!h.state.dialog_has_keyboard(), "and keeps the keys");
        let over_writer = |h: &crate::harness::Harness| {
            let v = &h.state.dialogs.views[prompt_index(&h.state).unwrap()];
            draws_over(h, v.tree, h.state.win(letter.id).unwrap().tree)
        };
        assert!(over_writer(&h), "in sight over the program's window");
        c[1].destroy(next);
        h.roundtrip(&mut c[1]);
        tick(&mut h.state);
        assert_eq!(h.state.focused, Some(letter.id));
        assert!(over_writer(&h), "and once the question was cancelled");
    }

    #[test]
    fn a_question_after_a_second_log_off_takes_the_keyboard_from_the_box() {
        for shown in [true, false] {
            let (mut h, mut c, [_, letter]) = two_programs();
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            let app = "org.gnome.TextEditor";
            let save = h.map_modal(&mut c[1], app, letter, (300, 100));
            if shown {
                feed(&mut h.state, Event::Deadline);
            }
            c[1].destroy(save);
            h.roundtrip(&mut c[1]);
            start(
                &mut h.state,
                Goal::LogOff,
                None,
                Aim::Clear,
                Updates::Leave,
                false,
                Origin::Desktop,
                Password::No,
            );
            assert!(h.state.dialog_has_keyboard(), "the box waits for it");
            let next = h.map_modal(&mut c[1], app, letter, (300, 100));
            assert_eq!(h.state.focused, Some(next.id), "the box shown: {shown}");
            assert!(!h.state.dialog_has_keyboard());
            tick(&mut h.state);
            assert_eq!(h.state.focused, Some(next.id));
            let i = prompt_index(&h.state).unwrap();
            assert!(!h.state.dialog_covers(i, next.id));
        }
    }

    #[test]
    fn one_click_on_the_box_answers_it_while_a_question_has_the_keyboard() {
        for button in [endsession::CANCEL, endsession::END_NOW] {
            let (mut h, mut c, [_, letter]) = two_programs();
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (500, 200));
            feed(&mut h.state, Event::Deadline);
            assert!(!h.state.dialog_has_keyboard());
            let v = &h.state.dialogs.views[prompt_index(&h.state).unwrap()];
            let form = v.dialog.form().unwrap().open_page();
            let r = form.item(button).unwrap().rect;
            let x = v.x + form.origin.0 + r.x + r.width / 2;
            let y = v.y + form.origin.1 + r.y + r.height / 2;
            std::thread::sleep(CONSENT_ARM);
            h.click(f64::from(x), f64::from(y));
            assert!(prompt_index(&h.state).is_none(), "{button} acts");
        }
    }

    #[test]
    fn a_click_on_the_box_before_the_picture_is_back_answers_nothing() {
        let (mut h, mut c, [_, letter]) = two_programs();
        let o = h.state.scene.outputs()[0].clone();
        h.state.test_power.push((o, true));
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (500, 200));
        feed(&mut h.state, Event::Deadline);
        let at = end_now_at(&h).into();
        std::thread::sleep(CONSENT_ARM);
        crate::idle::screen_off(&mut h.state);
        crate::idle::notify_activity(&mut h.state);
        assert!(crate::wake::awaits_picture(&h.state), "the click woke it");
        assert!(h.state.consent_refuses_down(at));
        assert!(h.state.dialog_has_keyboard(), "it gives the box the keys");
    }

    #[test]
    fn a_box_that_moves_by_itself_holds_back_every_button() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        feed(&mut h.state, Event::Deadline);
        let i = prompt_index(&h.state).unwrap();
        let over = h.state.win(letter.id).unwrap().frame_rect();
        h.state.move_dialog(i, over.x, over.y);
        let before = Instant::now();
        let f = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        f.consent_focused(before - CONSENT_ARM);
        assert!(f.consent_press(before), "the box takes a click");
        h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (300, 200));
        tick(&mut h.state);
        let v = &mut h.state.dialogs.views[i];
        assert_ne!((v.x, v.y), (over.x, over.y), "it made room");
        let f = v.dialog.end_session_form().unwrap();
        assert!(!f.consent_press(before + CONSENT_ARM / 2), "and waits");
        assert!(f.consent_press(Instant::now() + CONSENT_ARM));
    }

    #[test]
    fn a_row_leads_to_its_programs_question_that_does_not_say_it_is_modal() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let app = "org.gnome.TextEditor";
        let save = h.map_toplevel_after(&mut c[1], app, 300, 100, |_, c, t| {
            let shells = &c.side.shells;
            let owner = &shells[letter.shell].toplevel;
            shells[t.shell].toplevel.set_parent(Some(owner));
        });
        feed(&mut h.state, Event::Deadline);
        let id = h.state.dialogs.views[prompt_index(&h.state).unwrap()].id;
        h.state.focus_dialog(id);
        assert!(h.state.dialog_has_keyboard());
        answer(&mut h.state, Choice::Show(0));
        assert_eq!(h.state.focused, Some(save.id), "the question, not Letter");
        assert!(!h.state.dialog_has_keyboard());
    }

    #[test]
    fn a_log_off_chosen_again_asks_a_program_whose_question_was_cancelled() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let save = h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (500, 200));
        let again = |h: &mut crate::harness::Harness| {
            feed(&mut h.state, Event::Start { critical: false });
        };
        again(&mut h);
        assert_eq!(closes(&mut h, &mut c), [0, 1], "it still asks");
        c[1].destroy(save);
        h.roundtrip(&mut c[1]);
        again(&mut h);
        assert_eq!(closes(&mut h, &mut c), [0, 2]);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(e.parting.asked.len(), 1, "one entry for the Cancel");
    }

    /// Cancel in the box, then Log Off again until it asks the programs to close.
    fn cancel_and_log_off(
        h: &mut crate::harness::Harness,
        between: impl FnOnce(&mut crate::harness::Harness),
    ) {
        answer(&mut h.state, Choice::Cancel);
        assert!(h.state.ending.is_none());
        between(h);
        asking(h, Goal::LogOff);
        let e = h.state.ending.as_ref().unwrap();
        e.parting.own.borrow_mut().insert(OWN, true);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        assert!(matches!(stage(h), Some(Stage::Parting { .. })));
    }

    #[test]
    fn a_log_off_after_a_cancel_leaves_an_open_question_alone_and_brings_it_up() {
        let app = "org.gnome.TextEditor";
        for (modal, late) in [(true, false), (false, false), (true, true), (false, true)] {
            let (mut h, mut c, [note, letter]) = two_programs();
            h.map_titled(&mut c[1], app, "Second letter", (400, 300));
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            let ask = |h: &mut crate::harness::Harness, c: &mut crate::harness::TestClient| {
                if modal {
                    h.map_modal(c, app, letter, (300, 100))
                } else {
                    h.map_dialog(c, app, Some(letter), "", (300, 100))
                }
            };
            let mut save = None;
            if !late {
                save = Some(ask(&mut h, &mut c[1]));
                feed(&mut h.state, Event::Deadline);
            }
            cancel_and_log_off(&mut h, |h| {
                let save = *save.get_or_insert_with(|| ask(h, &mut c[1]));
                assert!(h.state.win(save.id).is_some());
                h.state.focus_window(note.id);
            });
            let save = save.unwrap();
            let what = format!("modal {modal}, late {late}");
            assert_eq!(closes(&mut h, &mut c), [0, 2], "no second close, {what}");
            assert_eq!(h.state.focused, Some(save.id), "{what}");
            feed(&mut h.state, Event::Deadline);
            let row = Row {
                name: "Letter".into(),
                reason: "It is asking you a question".into(),
            };
            assert!(listed(&mut h, &[row]), "{what}");
            assert!(!h.state.dialog_has_keyboard(), "{what}");
            c[1].destroy(save);
            h.roundtrip(&mut c[1]);
            feed(&mut h.state, Event::Start { critical: false });
            assert_eq!(closes(&mut h, &mut c), [0, 3], "asked anew, {what}");
        }
    }

    #[test]
    fn a_log_off_after_a_cancel_asks_anew_what_was_answered_meanwhile() {
        type Meanwhile = fn(&mut crate::harness::Harness, &crate::harness::Toplevel);
        let nothing: Meanwhile = |_, _| {};
        let types: Meanwhile = |h, t| {
            h.state.focus_window(t.id);
            h.key(30, true);
            h.key(30, false);
        };
        for (how, by, asked) in [("nothing", nothing, 1), ("types", types, 2)] {
            let (mut h, mut c, [_, letter]) = two_programs();
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            cancel_and_log_off(&mut h, |h| by(h, &letter));
            assert_eq!(closes(&mut h, &mut c), [0, asked], "{how}");
        }
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let app = "org.gnome.TextEditor";
        let save = h.map_modal(&mut c[1], app, letter, (300, 100));
        cancel_and_log_off(&mut h, |h| {
            c[1].destroy(save);
            h.roundtrip(&mut c[1]);
            h.map_dialog(&mut c[1], app, Some(letter), "Find", (200, 100));
        });
        assert_eq!(
            closes(&mut h, &mut c),
            [0, 3],
            "the letter and its Find box"
        );
    }

    #[test]
    fn a_key_while_the_next_log_off_looks_for_unsaved_work_counts_as_an_answer() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        answer(&mut h.state, Choice::Cancel);
        asking(&mut h, Goal::LogOff);
        h.state.focus_window(letter.id);
        h.key(30, true);
        h.key(30, false);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        assert_eq!(closes(&mut h, &mut c)[1], 2);
    }

    #[test]
    fn a_window_opened_beside_a_question_since_the_cancel_is_asked_once_it_is_gone() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let app = "org.gnome.TextEditor";
        let save = h.map_modal(&mut c[1], app, letter, (300, 100));
        let mut opened = None;
        cancel_and_log_off(&mut h, |h| {
            opened = Some(h.map_titled(&mut c[1], app, "New", (400, 300)));
        });
        hear(&mut h.state, Vec::new());
        assert_eq!(closes(&mut h, &mut c), [0, 1]);
        c[1].destroy(save);
        h.roundtrip(&mut c[1]);
        hear(&mut h.state, Vec::new());
        assert_eq!(closes(&mut h, &mut c), [0, 2]);
        assert_eq!(c[1].side.closes[1], opened.unwrap().shell);
    }

    #[test]
    fn a_question_of_reprises_own_outlives_a_cancel_and_the_next_log_off() {
        let (mut h, mut c, [note, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        assert_eq!(closes(&mut h, &mut c), [0, 1]);
        c[1].destroy(letter);
        h.roundtrip(&mut c[1]);
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1]);
        let save = h.map_modal(&mut c[0], "reprise.notepad", note, (300, 100));
        let mut opened = None;
        cancel_and_log_off(&mut h, |h| {
            let app = "org.gnome.TextEditor";
            opened = Some(h.map_titled(&mut c[1], app, "New", (400, 300)));
        });
        assert_eq!(closes(&mut h, &mut c), [1, 2]);
        c[1].destroy(opened.unwrap());
        h.roundtrip(&mut c[1]);
        tick(&mut h.state);
        assert!(matches!(stage(&h), Some(Stage::Closing { .. })));
        assert_eq!(closes(&mut h, &mut c), [1, 2], "it still asks");
        assert_eq!(h.state.focused, Some(save.id));
    }

    #[test]
    fn a_critical_battery_after_a_cancel_leaves_an_open_question_alone() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let app = "org.gnome.TextEditor";
        let save = h.map_dialog(&mut c[1], app, Some(letter), "", (300, 100));
        answer(&mut h.state, Choice::Cancel);
        asking(&mut h, Goal::TurnOff);
        feed(&mut h.state, Event::Start { critical: true });
        assert_eq!(closes(&mut h, &mut c), [1, 1]);
        assert_eq!(h.state.focused, Some(save.id));
    }

    #[test]
    fn a_log_off_chosen_again_asks_a_silent_program_only_once_the_user_worked_in_it() {
        let (mut h, mut c, [_, letter]) = two_programs();
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        feed(&mut h.state, Event::Start { critical: false });
        assert_eq!(closes(&mut h, &mut c), [0, 1], "it may ask in its window");
        h.state.focus_window(letter.id);
        h.key(30, true);
        h.key(30, false);
        feed(&mut h.state, Event::Start { critical: false });
        assert_eq!(closes(&mut h, &mut c), [0, 2], "a Cancel typed there");
        feed(&mut h.state, Event::Start { critical: false });
        assert_eq!(closes(&mut h, &mut c), [0, 2], "it was asked anew");
    }

    #[test]
    fn a_log_off_chosen_again_asks_a_program_whose_window_the_user_closed() {
        let (mut h, mut c, [_, letter]) = two_programs();
        let find = h.map_titled(&mut c[1], "org.gnome.TextEditor", "Find", (200, 100));
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let asked = closes(&mut h, &mut c);
        feed(&mut h.state, Event::Start { critical: false });
        assert_eq!(
            closes(&mut h, &mut c),
            asked,
            "the end's own closes are none"
        );
        h.state.close(find.id);
        let closed = closes(&mut h, &mut c);
        feed(&mut h.state, Event::Start { critical: false });
        let again = closes(&mut h, &mut c);
        assert!(again[1] > closed[1], "{closed:?}, then {again:?}");
        assert!(h.state.win(letter.id).is_some());
    }

    #[test]
    fn a_log_off_chosen_again_always_asks_an_x11_program() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "xeditor", 400, 300);
        asking(&mut h, Goal::LogOff);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let asked = |h: &crate::harness::Harness| {
            let asked = h.state.win(w).and_then(|x| x.close_asked);
            asked.expect("asked, and still open").at
        };
        let first = asked(&h);
        feed(&mut h.state, Event::Start { critical: false });
        assert!(asked(&h) > first);
    }

    /// The holders a poll that asked the portal reported.
    fn hear(state: &mut State, holders: Vec<Holder>) {
        let unchecked = false;
        let logind_unread = false;
        hear_report(
            state,
            Report {
                holders,
                unchecked,
                logind_unread,
            },
        );
    }

    fn unchecked(h: &mut crate::harness::Harness) {
        let report = Report {
            holders: Vec::new(),
            unchecked: true,
            logind_unread: false,
        };
        hear_report(&mut h.state, report);
    }

    #[test]
    fn an_unchecked_portal_lists_every_program_at_the_deadline_and_end_now_ends_none() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        for _ in 0..3 {
            unchecked(&mut h);
        }
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty(), "nothing closes unchecked");
        assert!(
            prompt_index(&h.state).is_none(),
            "no box before the deadline"
        );
        feed(&mut h.state, Event::Deadline);
        let row = Row {
            name: "notes.txt - Notepad".into(),
            reason: "May have unsaved work".into(),
        };
        assert!(listed(&mut h, &[row]), "Notepad is listed unchecked");
        let i = prompt_index(&h.state).unwrap();
        let form = h.state.dialogs.views[i].dialog.form().unwrap();
        assert!(endsession::unchecked(form.open_page()));
        let e = h.state.ending.as_ref().unwrap();
        let ended = holder_pids(&programs(&h.state), &holding_now(e));
        assert!(ended.is_empty(), "End Now ends no process: {ended:?}");
        let own = programs(&h.state)[0].pid.unwrap();
        e.parting.own.borrow_mut().insert(own, true);
        answer(&mut h.state, Choice::EndNow);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 1, "Notepad is asked to close");
        assert_eq!(stage(&h), Some(Stage::Parting { prompted: false }));
    }

    #[test]
    fn an_unchecked_end_now_asks_reprises_own_programs_first() {
        let (mut h, mut c, [note, _]) = two_programs();
        unchecked(&mut h);
        feed(&mut h.state, Event::Deadline);
        age_end_now(&mut h);
        answer(&mut h.state, Choice::EndNow);
        assert_eq!(
            closes(&mut h, &mut c),
            [1, 0],
            "Notepad may have a question"
        );
        c[0].destroy(note);
        h.roundtrip(&mut c[0]);
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1]);
    }

    #[test]
    fn a_report_that_asked_the_portal_replaces_the_unchecked_rows() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        unchecked(&mut h);
        feed(&mut h.state, Event::Deadline);
        let pid = programs(&h.state)[0].pid;
        let unsaved = Holder {
            who: "reprise.notepad".into(),
            why: "The text has unsaved changes".into(),
            shutdown_only: false,
            pid,
        };
        hear(&mut h.state, vec![unsaved]);
        let row = Row {
            name: "notes.txt - Notepad".into(),
            reason: "The text has unsaved changes".into(),
        };
        assert!(listed(&mut h, &[row]), "Notepad's own reason");
        let i = prompt_index(&h.state).unwrap();
        let form = h.state.dialogs.views[i].dialog.form().unwrap();
        assert!(!endsession::unchecked(form.open_page()));
    }

    #[test]
    fn an_unchecked_end_now_overrides_no_logind_hold_and_the_closing_box_lists_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.terminal", "Terminal", (400, 300));
        asking(&mut h, Goal::TurnOff);
        let holders = vec![holder("backup", "Backing up", true)];
        hear_report(
            &mut h.state,
            Report {
                holders,
                unchecked: true,
                logind_unread: false,
            },
        );
        let i = prompt_index(&h.state).expect("the hold shows the box at once");
        let form = h.state.dialogs.views[i].dialog.form().unwrap();
        assert!(endsession::unchecked(form.open_page()));
        let own = programs(&h.state)[0].pid.unwrap();
        let e = h.state.ending.as_ref().unwrap();
        e.parting.own.borrow_mut().insert(own, true);
        answer(&mut h.state, Choice::EndNow);
        h.roundtrip(&mut c);
        let e = h.state.ending.as_ref().unwrap();
        assert!(e.overridden.is_empty(), "End Now overrides no hold");
        assert_eq!(c.side.closes.len(), 1, "the terminal is asked to close");
        tick(&mut h.state);
        assert_eq!(
            stage(&h),
            Some(Stage::Parting { prompted: false }),
            "the hold keeps the end waiting"
        );
        feed(&mut h.state, Event::Deadline);
        let rows = [
            Row {
                name: "Terminal".into(),
                reason: String::new(),
            },
            Row {
                name: "backup".into(),
                reason: "Backing up".into(),
            },
        ];
        assert!(listed(&mut h, &rows), "the holder is listed as holding");
    }

    /// Above any pid_max, so ending it signals no process.
    const NO_PID: i32 = 2_000_000_000;

    #[test]
    fn showing_a_row_brings_up_its_window_on_its_desktop_and_keeps_the_prompt() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.desktops.count = 2;
        let mut here = h.connect_as(NO_PID + 1);
        h.map_titled(
            &mut here,
            "reprise.notepad",
            "Untitled - Notepad",
            (400, 300),
        );
        let mut c = h.connect_as(NO_PID);
        let away = h.map_titled(&mut c, "reprise.notepad", "Untitled - Notepad", (400, 300));
        h.state.move_to_desktop(&[away.id], 1);
        asking(&mut h, Goal::LogOff);
        let unsaved = Holder {
            who: "reprise.notepad".into(),
            why: "The text has unsaved changes".into(),
            shutdown_only: false,
            pid: Some(NO_PID),
        };
        hear(
            &mut h.state,
            vec![unsaved, holder("backup", "Backing up", false)],
        );
        assert_eq!(h.state.ending.as_ref().unwrap().listed, [NO_PID]);
        answer(&mut h.state, Choice::Show(1));
        assert_eq!(
            h.state.desktops.current, 0,
            "a row naming no program shows nothing"
        );
        answer(&mut h.state, Choice::Show(0));
        assert_eq!(h.state.desktops.current, 1, "the window's desktop");
        assert_eq!(h.state.focused, Some(away.id));
        assert!(prompt_index(&h.state).is_some(), "the prompt stays");
    }

    #[test]
    fn two_quick_presses_on_two_rows_show_nothing_and_two_on_one_row_show_it() {
        use crate::dialog::DialogHit;
        use reprisekit::controls::{endsession::LIST, form, listbox};
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.desktops.count = 2;
        let mut c = h.connect_as(NO_PID);
        let away = h.map_titled(&mut c, "reprise.notepad", "Untitled - Notepad", (400, 300));
        h.state.move_to_desktop(&[away.id], 1);
        asking(&mut h, Goal::LogOff);
        let unsaved = Holder {
            who: "reprise.notepad".into(),
            why: "The text has unsaved changes".into(),
            shutdown_only: false,
            pid: Some(NO_PID),
        };
        hear(
            &mut h.state,
            vec![unsaved, holder("backup", "Backing up", false)],
        );
        let i = prompt_index(&h.state).unwrap();
        let form = &h.state.dialogs.views[i].dialog.form().unwrap().form;
        let item = form.items.iter().position(|x| x.id == LIST).unwrap();
        let row = |r| {
            Some(DialogHit::Control(form::Hit {
                item,
                part: form::Part::List(listbox::Hit::Row(r)),
                x: 20,
            }))
        };
        h.state.dialog_press(i, row(1), 1000);
        h.state.dialog_press(i, row(0), 1100);
        assert_eq!(
            h.state.desktops.current, 0,
            "a press on another row picks it"
        );
        h.state.dialog_press(i, row(0), 1200);
        assert_eq!(
            h.state.desktops.current, 1,
            "a double click on Notepad's row"
        );
    }

    #[test]
    fn end_now_ends_the_listed_holder_and_overrides_no_logind_hold() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(NO_PID);
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::Restart);
        let unsaved = Holder {
            who: "reprise.notepad".into(),
            why: "The text has unsaved changes".into(),
            shutdown_only: false,
            pid: Some(NO_PID),
        };
        let backup = holder("backup", "Backing up", true);
        hear(&mut h.state, vec![unsaved.clone(), backup.clone()]);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(e.listed, [NO_PID], "the box lists Notepad");
        assert_eq!(
            listed_of(
                e,
                holder_pids(&programs(&h.state), std::slice::from_ref(&unsaved))
            ),
            [NO_PID],
            "End Now ends it"
        );
        answer(&mut h.state, Choice::EndNow);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(e.overridden, [unsaved], "only the portal's hold is let go");
        assert_eq!(
            holding_now(e),
            std::slice::from_ref(&backup),
            "logind's hold still holds"
        );
        tick(&mut h.state);
        assert!(
            matches!(stage(&h), Some(Stage::Closing { .. })),
            "and keeps the end waiting"
        );
        feed(&mut h.state, Event::Deadline);
        let row = Row {
            name: "backup".into(),
            reason: "Backing up".into(),
        };
        let rows: Vec<Row> = (programs(&h.state).iter())
            .map(|p| Row {
                name: p.name.clone(),
                reason: String::new(),
            })
            .chain([row])
            .collect();
        assert!(listed(&mut h, &rows), "the closing box lists the holder");
    }

    #[test]
    fn a_logind_read_that_fails_lets_no_listed_hold_go() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        asking(&mut h, Goal::TurnOff);
        let backup = holder("backup", "Backing up", true);
        hear(&mut h.state, vec![backup.clone()]);
        let unread = Report {
            holders: Vec::new(),
            unchecked: false,
            logind_unread: true,
        };
        hear_report(&mut h.state, unread);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(holding_now(e), [backup], "the last read still holds");
        hear(&mut h.state, Vec::new());
        let e = h.state.ending.as_ref().unwrap();
        assert!(holding_now(e).is_empty(), "a read that answers lets it go");
    }

    #[test]
    fn end_now_ends_only_programs_the_box_has_drawn() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut a = h.connect_as(NO_PID);
        h.map_titled(&mut a, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        feed(&mut h.state, Event::Deadline);
        feed(&mut h.state, Event::Deadline);
        assert!(prompt_index(&h.state).is_some(), "the closing box");
        let e = h.state.ending.as_ref().unwrap();
        let open = vec![NO_PID, NO_PID + 1];
        assert_eq!(
            listed_of(e, open.clone()),
            [NO_PID],
            "a program not drawn yet"
        );
        let mut b = h.connect_as(NO_PID + 1);
        h.map_titled(&mut b, "reprise.terminal", "Terminal", (400, 300));
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(
            listed_of(e, open),
            [NO_PID, NO_PID + 1],
            "once the box lists it"
        );
        start_closing(&mut h.state);
        let e = h.state.ending.as_ref().unwrap();
        assert!(e.listed.is_empty(), "a closed box lists nothing");
    }

    fn unsaved(pid: i32) -> Holder {
        Holder {
            who: "reprise.notepad".into(),
            why: "The text has unsaved changes".into(),
            shutdown_only: false,
            pid: Some(pid),
        }
    }

    /// Ages End Now's own wait, as if [`CONSENT_ARM`] went by.
    fn age_end_now(h: &mut crate::harness::Harness) {
        let e = h.state.ending.as_mut().unwrap();
        e.rows_added = e.rows_added.map(|t| t - CONSENT_ARM);
    }

    #[test]
    fn end_now_waits_again_when_another_process_takes_a_listed_name() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut a = h.connect_as(NO_PID);
        h.map_titled(&mut a, "reprise.notepad", "Untitled - Notepad", (400, 300));
        let mut b = h.connect_as(NO_PID + 1);
        h.map_titled(&mut b, "reprise.notepad", "Untitled - Notepad", (400, 300));
        asking(&mut h, Goal::Restart);
        hear(&mut h.state, vec![unsaved(NO_PID)]);
        let row = Row {
            name: "Untitled - Notepad".into(),
            reason: "The text has unsaved changes".into(),
        };
        assert!(listed(&mut h, std::slice::from_ref(&row)));
        hear(&mut h.state, vec![unsaved(NO_PID + 1)]);
        assert!(listed(&mut h, &[row]), "the row looks the same");
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(e.listed, [NO_PID + 1], "but stands for the other Notepad");
        answer(&mut h.state, Choice::EndNow);
        assert!(
            prompt_index(&h.state).is_some(),
            "End Now at once does nothing"
        );
        assert!(h.state.ending.as_ref().unwrap().overridden.is_empty());
        age_end_now(&mut h);
        answer(&mut h.state, Choice::EndNow);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(e.overridden, [unsaved(NO_PID + 1)], "End Now later ends it");
    }

    #[test]
    fn a_row_added_in_place_holds_back_end_now_and_leaves_cancel_in_reach() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(NO_PID);
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![unsaved(NO_PID)]);
        let i = prompt_index(&h.state).expect("the box");
        let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        form.consent_focused(Instant::now() - CONSENT_ARM);
        let backup = Holder {
            who: "org.example.Backup".into(),
            why: "Backing up".into(),
            shutdown_only: false,
            pid: None,
        };
        hear(&mut h.state, vec![unsaved(NO_PID), backup]);
        let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        assert!(
            form.consent_press(Instant::now()),
            "the box still takes a click on Cancel"
        );
        answer(&mut h.state, Choice::EndNow);
        assert!(
            prompt_index(&h.state).is_some(),
            "End Now at once does nothing"
        );
        answer(&mut h.state, Choice::Cancel);
        assert!(h.state.ending.is_none(), "Cancel ends nothing and answers");
    }

    #[test]
    fn enter_on_a_critical_batterys_box_presses_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_as(NO_PID);
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, Vec::new());
        hear(&mut h.state, Vec::new());
        feed(&mut h.state, Event::Deadline);
        start(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            Aim::Clear,
            Updates::Leave,
            true,
            Origin::Console,
            Password::No,
        );
        let i = prompt_index(&h.state).expect("the critical box");
        assert!(endsession::critical(
            h.state.dialogs.views[i].dialog.form().unwrap().open_page()
        ));
        crate::consent::tests::arm(&mut h);
        let enter = 28;
        crate::consent::tests::tap(&mut h, crate::inputproto::InputSource::Physical, enter);
        assert!(prompt_index(&h.state).is_some(), "Enter leaves the box up");
        assert!(
            stage(&h).is_some_and(Stage::critical),
            "and the end waits on"
        );
    }

    #[test]
    fn a_portal_that_drops_while_the_box_is_up_keeps_the_reasons_it_gave() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        let pid = programs(&h.state)[0].pid;
        let unsaved = Holder {
            who: "reprise.notepad".into(),
            why: "The text has unsaved changes".into(),
            shutdown_only: false,
            pid,
        };
        hear(&mut h.state, vec![unsaved]);
        unchecked(&mut h);
        let i = prompt_index(&h.state).unwrap();
        let form = h.state.dialogs.views[i].dialog.form().unwrap();
        assert!(endsession::unchecked(form.open_page()));
        let row = Row {
            name: "notes.txt - Notepad".into(),
            reason: "The text has unsaved changes".into(),
        };
        assert!(listed(&mut h, &[row]), "Notepad keeps its own reason");
        let e = h.state.ending.as_ref().unwrap();
        let ended = holder_pids(&programs(&h.state), &holding_now(e));
        assert!(ended.is_empty(), "End Now ends no process: {ended:?}");
    }

    #[test]
    fn a_reason_the_portal_gave_without_a_pid_is_not_kept_once_it_cannot_be_asked() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        let unsaved = Holder {
            who: "reprise.notepad".into(),
            why: "The text has unsaved changes".into(),
            shutdown_only: false,
            pid: None,
        };
        hear(&mut h.state, vec![unsaved]);
        unchecked(&mut h);
        let row = Row {
            name: "notes.txt - Notepad".into(),
            reason: tr!("pow-unchecked"),
        };
        assert!(
            listed(&mut h, &[row]),
            "the row takes the unchecked wording, as another instance of the app may have held"
        );
    }

    #[test]
    fn an_end_counts_its_windows_unchecked_until_a_poll_asks_the_portal() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        asking(&mut h, Goal::TurnOff);
        unchecked_until_asked(&mut h.state);
        let fresh = Stage::Asking {
            prompted: false,
            clear: false,
            unchecked: false,
        };
        assert_eq!(stage(&h), Some(fresh), "no window, nothing to check");
        cancel(&mut h.state);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::TurnOff);
        unchecked_until_asked(&mut h.state);
        feed(&mut h.state, Event::Deadline);
        h.roundtrip(&mut c);
        assert!(
            c.side.closes.is_empty(),
            "a poll that never reports closes nothing"
        );
        let i = prompt_index(&h.state).expect("the box at the deadline");
        let form = h.state.dialogs.views[i].dialog.form().unwrap();
        assert!(endsession::unchecked(form.open_page()));
    }

    #[test]
    fn the_closing_tells_the_poll_and_a_cancel_then_stops_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        asking(&mut h, Goal::LogOff);
        let (tx, rx) = async_channel::bounded(1);
        h.state.ending.as_mut().unwrap().poll = Some(tx);
        feed(
            &mut h.state,
            Event::Report {
                held: false,
                unchecked: false,
            },
        );
        assert!(rx.is_empty(), "nothing while the end asks");
        feed(&mut h.state, Event::Deadline);
        assert_eq!(stage(&h), Some(Stage::Parting { prompted: false }));
        assert!(rx.is_empty(), "nor while the other programs part");
        tick(&mut h.state);
        assert!(matches!(stage(&h), Some(Stage::Closing { .. })));
        assert!(
            matches!(rx.try_recv(), Ok(ClosingStarted)),
            "told once closing"
        );
        feed(&mut h.state, Event::Cancel);
        assert!(
            rx.is_closed(),
            "a cancel stops the poll, which calls the end off"
        );
    }

    #[test]
    fn a_closing_word_moves_the_asker_on_unless_the_end_already_stopped() {
        let (tx, rx) = async_channel::bounded(1);
        let mut asker = PortalAsker::new(async || None);
        tx.try_send(ClosingStarted).unwrap();
        assert!(zbus::block_on(heard_from_end(&rx, Some(&mut asker))));
        assert!(asker.closing, "the poll tells the portal from now on");
        let mut asker = PortalAsker::new(async || None);
        tx.try_send(ClosingStarted).unwrap();
        drop(tx);
        assert!(
            !zbus::block_on(heard_from_end(&rx, Some(&mut asker))),
            "an end that stopped stops the poll"
        );
        assert!(!asker.closing, "its unread word is dropped");
    }

    /// The calls a fake portal's `SessionEnd` was asked.
    type Calls = Arc<Mutex<Vec<String>>>;

    fn notepad_hold() -> Vec<(String, String, u32)> {
        vec![("reprise-notepad".into(), "Unsaved changes".into(), 7)]
    }

    /// A portal's `SessionEnd` with `Closing`.
    struct ClosingEnd(Calls);

    #[zbus::interface(name = "org.reprise.SessionEnd")]
    impl ClosingEnd {
        fn query(&self, ending: bool) -> Vec<(String, String, u32)> {
            self.0.lock().unwrap().push(format!("Query({ending})"));
            notepad_hold()
        }

        fn closing(&self) -> Vec<(String, String, u32)> {
            self.0.lock().unwrap().push("Closing".into());
            notepad_hold()
        }
    }

    /// A portal's `SessionEnd` without `Closing`.
    struct QueryOnlyEnd(Calls);

    #[zbus::interface(name = "org.reprise.SessionEnd")]
    impl QueryOnlyEnd {
        fn query(&self, ending: bool) -> Vec<(String, String, u32)> {
            self.0.lock().unwrap().push(format!("Query({ending})"));
            notepad_hold()
        }
    }

    /// A portal serving `end` on `bus`, owning the frontend's name too, so an ending query goes
    /// ahead.
    async fn fake_portal(
        bus: &reprisebus::testbus::Bus,
        end: impl zbus::object_server::Interface,
    ) -> zbus::Connection {
        zbus::connection::Builder::address(bus.1.as_str())
            .name(PORTAL)
            .name(FRONTEND)
            .serve_at(PORTAL_PATH, end)
            .build()
            .await
            .expect("the fake portal")
    }

    #[test]
    fn a_closing_poll_asks_the_portal_closing_and_one_without_it_query() {
        let (Some(new), Some(old)) = (
            reprisebus::testbus::bus_with_no_services(),
            reprisebus::testbus::bus_with_no_services(),
        ) else {
            return;
        };
        let (closing, query_only) = (Calls::default(), Calls::default());
        let held = vec![Holder {
            who: "reprise-notepad".into(),
            why: "Unsaved changes".into(),
            shutdown_only: false,
            pid: Some(7),
        }];
        zbus::block_on(async {
            let _portal = fake_portal(&new, ClosingEnd(closing.clone())).await;
            let c = reprisebus::testbus::connect(&new.1).await;
            let mut asker = PortalAsker::new(async || Some(c.clone()));
            assert_eq!(asker.holders().await.as_ref(), Some(&held));
            asker.closing = true;
            assert_eq!(asker.holders().await.as_ref(), Some(&held));
            portal_holders(&c, &mut Told::Over, false, &mut Outage::default()).await;

            let _portal = fake_portal(&old, QueryOnlyEnd(query_only.clone())).await;
            let c = reprisebus::testbus::connect(&old.1).await;
            let mut asker = PortalAsker::new(async || Some(c.clone()));
            asker.closing = true;
            assert_eq!(
                asker.holders().await.as_ref(),
                Some(&held),
                "a portal without Closing still lists its holds"
            );
            assert!(asker.no_closing, "and is not asked Closing again");
            asker.holders().await;
        });
        assert_eq!(
            *closing.lock().unwrap(),
            ["Query(true)", "Closing", "Query(false)"]
        );
        assert_eq!(*query_only.lock().unwrap(), ["Query(true)", "Query(true)"]);
    }

    #[test]
    fn a_session_bus_that_does_not_connect_is_tried_again_on_the_next_ask() {
        let Some(empty) = reprisebus::testbus::bus_with_no_services() else {
            return;
        };
        let tries = std::cell::Cell::new(0);
        zbus::block_on(async {
            let c = reprisebus::testbus::connect(&empty.1).await;
            let mut asker = PortalAsker::new(async || {
                tries.set(tries.get() + 1);
                (tries.get() > 1).then(|| c.clone())
            });
            assert_eq!(asker.holders().await, None, "no bus yet");
            asker.holders().await;
            asker.holders().await;
            assert!(asker.conn.is_some(), "connected on the second ask");
        });
        assert_eq!(tries.get(), 2, "and not again once connected");
    }

    #[test]
    fn a_session_bus_connection_that_closes_is_made_again_and_may_start_the_frontend_again() {
        let services = crate::harness::scratch().join("frontend-restarts");
        std::fs::create_dir_all(&services).unwrap();
        let starts = services.join("starts");
        let service = format!(
            "[D-BUS Service]\nName={FRONTEND}\nExec=/bin/sh -c 'echo >>{}; exit 1'\n",
            starts.display()
        );
        std::fs::write(services.join("portal.service"), service).unwrap();
        let Some(failing) = reprisebus::testbus::bus_with_services_in(&services) else {
            return;
        };
        let tries = std::cell::Cell::new(0);
        zbus::block_on(async {
            let mut asker = PortalAsker::new(async || {
                tries.set(tries.get() + 1);
                Some(reprisebus::testbus::connect(&failing.1).await)
            });
            asker.holders().await;
            asker.holders().await;
            let first = asker.conn.clone().expect("connected on the first ask");
            first.close().await.unwrap();
            asker.holders().await;
            asker.holders().await;
            assert!(
                asker.conn.as_ref().is_some_and(|c| !c.is_closed()),
                "an open connection after the next ask"
            );
        });
        assert_eq!(tries.get(), 2, "connected again once");
        let started = std::fs::read_to_string(&starts).unwrap_or_default();
        assert_eq!(
            started.lines().count(),
            2,
            "the frontend is started once on each connection"
        );
    }

    #[test]
    fn an_ending_query_cannot_ask_a_portal_that_is_gone_or_a_frontend_that_fails_to_start() {
        let Some(empty) = reprisebus::testbus::bus_with_no_services() else {
            return;
        };
        let services = crate::harness::scratch().join("frontend-fails");
        std::fs::create_dir_all(&services).unwrap();
        let starts = services.join("starts");
        let service = format!(
            "[D-BUS Service]\nName={FRONTEND}\nExec=/bin/sh -c 'echo >>{}; exit 1'\n",
            starts.display()
        );
        std::fs::write(services.join("portal.service"), service).unwrap();
        let Some(failing) = reprisebus::testbus::bus_with_services_in(&services) else {
            return;
        };
        zbus::block_on(async {
            let c = reprisebus::testbus::connect(&empty.1).await;
            let gone = PortalAsker::new(async || Some(c.clone())).holders().await;
            assert_eq!(gone, None, "no portal");
            let released = portal_holders(&c, &mut Told::Over, false, &mut Outage::default()).await;
            assert_eq!(released, Some(Vec::new()), "a release starts nothing");
            let f = reprisebus::testbus::connect(&failing.1).await;
            let mut asker = PortalAsker::new(async || Some(f.clone()));
            for _ in 0..3 {
                assert_eq!(
                    asker.holders().await,
                    None,
                    "a frontend that fails to start"
                );
            }
        });
        let tries = std::fs::read_to_string(&starts).unwrap_or_default();
        assert_eq!(
            tries.lines().count(),
            1,
            "the frontend is started once per end"
        );
    }

    #[test]
    fn a_held_end_closes_the_windows_once_two_reports_in_a_row_hold_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        h.map_titled(&mut c, "reprise.explorer", "Documents", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        hear(&mut h.state, Vec::new());
        h.roundtrip(&mut c);
        assert!(
            c.side.closes.is_empty(),
            "one clear report may miss a hold on its way"
        );
        assert!(prompt_index(&h.state).is_some(), "the box stays meanwhile");
        hear(&mut h.state, Vec::new());
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 2, "every window is asked");
        assert!(prompt_index(&h.state).is_none(), "the box goes");
        assert!(!prompting(&h.state));
        assert!(
            h.state.session.kept,
            "the session is kept for the next login"
        );
    }

    #[test]
    fn end_now_while_asking_overrides_the_holders_and_asks_every_other_window() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        h.map_titled(&mut c, "org.gnome.TextEditor", "Untitled", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        answer(&mut h.state, Choice::EndNow);
        h.roundtrip(&mut c);
        assert_eq!(
            stage(&h),
            Some(Stage::Parting { prompted: false }),
            "the end goes on to close the rest, it does not end them"
        );
        assert_eq!(
            c.side.closes.len(),
            2,
            "each other window gets its own question"
        );
        let reworded = Holder {
            why: "Burning a disc: 40%".into(),
            ..job()
        };
        hear(&mut h.state, vec![reworded]);
        let e = h.state.ending.as_ref().unwrap();
        assert!(
            holding_now(e).is_empty(),
            "the overridden holder no longer holds, under a new reason too"
        );
        tick(&mut h.state);
        assert!(
            h.state.ending.is_some(),
            "the windows still open keep it waiting"
        );
    }

    #[test]
    fn a_critical_battery_keeps_the_closing_box_up_without_its_cancel() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, Vec::new());
        hear(&mut h.state, Vec::new());
        feed(&mut h.state, Event::Deadline);
        let i = prompt_index(&h.state).expect("the closing box");
        assert!(!endsession::critical(
            h.state.dialogs.views[i].dialog.form().unwrap().open_page()
        ));
        let critical = Some("true".to_string());
        let console = Origin::Console;
        start(
            &mut h.state,
            Goal::TurnOff,
            critical,
            Aim::Clear,
            Updates::Leave,
            true,
            console,
            Password::No,
        );
        let i = prompt_index(&h.state).expect("the box stays up");
        let form = h.state.dialogs.views[i].dialog.form().unwrap().open_page();
        assert!(
            endsession::critical(form),
            "with Cancel greyed and the end said"
        );
        answer(&mut h.state, Choice::Cancel);
        assert!(prompt_index(&h.state).is_some(), "Escape leaves it up");
        assert!(
            stage(&h).is_some_and(Stage::critical),
            "and the end goes on"
        );
    }

    #[test]
    fn a_critical_end_whose_deadline_cannot_be_armed_forces_at_once() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        asking(&mut h, Goal::LogOff);
        let e = h.state.ending.as_mut().unwrap();
        e.stage = closing(machine::Mode::Critical { shown: false });
        armed(&mut h.state, None);
        assert!(h.state.ending.is_none(), "nothing else bounds it");
        asking(&mut h, Goal::LogOff);
        armed(&mut h.state, None);
        assert!(
            h.state.ending.is_some(),
            "an end that is not critical waits"
        );
    }

    #[test]
    fn end_now_while_asking_ends_only_the_programs_the_box_lists() {
        let p = |pid, app: &str| Program {
            pid: Some(pid),
            app_id: app.into(),
            name: app.into(),
        };
        let programs = [
            p(10, "reprise.terminal"),
            p(20, "org.gnome.TextEditor"),
            p(30, "reprise.notepad"),
        ];
        let by_pid = Holder {
            pid: Some(10),
            ..holder("reprise.terminal", "A program is still running", false)
        };
        let by_app = holder("reprise.notepad", "Unsaved", false);
        assert_eq!(holder_pids(&programs, &[by_pid, by_app, job()]), [10, 30]);
        let elsewhere = Holder {
            pid: Some(40),
            ..holder("reprise.terminal", "A program is still running", false)
        };
        assert!(
            holder_pids(&programs, &[elsewhere]).is_empty(),
            "a holder whose own process has no window ends no other process of its app"
        );
    }

    #[test]
    fn a_critical_battery_while_asking_asks_every_window_keeps_the_box_and_ends_nothing_in_that_turn()
     {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        let critical = Some("true".to_string());
        let console = Origin::Console;
        start(
            &mut h.state,
            Goal::TurnOff,
            critical,
            Aim::Clear,
            Updates::Leave,
            true,
            console,
            Password::No,
        );
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 1, "the window is asked first");
        assert!(
            stage(&h).is_some_and(Stage::critical),
            "and forced at the deadline"
        );
        let i = prompt_index(&h.state).expect("the asking's box stays up");
        let form = h.state.dialogs.views[i].dialog.form().unwrap().open_page();
        assert!(endsession::critical(form), "without its Cancel");
    }

    #[test]
    fn an_asking_no_report_reached_closes_the_windows_at_its_deadline() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::TurnOff);
        feed(&mut h.state, Event::Deadline);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 1, "each program gets its own question");
        assert!(
            prompt_index(&h.state).is_none(),
            "the box waits for the closing's deadline"
        );
    }

    #[test]
    fn only_blocks_of_the_action_are_listed() {
        let s = |a: &str, b: &str, c: &str, d: &str| (a.into(), b.into(), c.into(), d.into());
        let list = || {
            vec![
                s("shutdown:sleep", "packagekit", "Installing", "block"),
                s("shutdown", "NetworkManager", "Saving", "delay"),
                s("shutdown", "backup", "Copying", "block-weak"),
                s("sleep", "portal", "Playing", "block"),
                s("handle-power-key:handle-lid-switch", "reprise", "", "block"),
            ]
            .into_iter()
        };
        assert_eq!(
            blocks(list(), Verb::PowerOff.inhibited_by()),
            [
                holder("packagekit", "Installing", true),
                holder("backup", "Copying", true)
            ]
        );
        assert_eq!(
            blocks(list(), Verb::Suspend.inhibited_by()),
            [
                holder("packagekit", "Installing", true),
                holder("portal", "Playing", true)
            ]
        );
    }

    #[test]
    fn holder_intake_caps_count_and_text() {
        let long = "x".repeat(10_000);
        let portal = portal_list(vec![("org.example.App".into(), long.clone(), 7); 10_000]);
        let block = |who: &str, why: &str| {
            (
                "shutdown".to_string(),
                who.to_string(),
                why.to_string(),
                "block".to_string(),
            )
        };
        let logind = blocks((0..10_000).map(|_| block(&long, &long)), "shutdown");
        for list in [&portal, &logind] {
            assert_eq!(list.len(), HOLDERS_MAX);
            assert!(
                list.iter()
                    .all(|h| h.who.chars().count() <= HOLDER_WHO_CHARS
                        && h.why.chars().count() <= HOLDER_WHY_CHARS)
            );
        }
        let dirty = "Back\u{202e}up\n\0 photos";
        let portal = portal_list(vec![(dirty.into(), dirty.into(), 7)]);
        let logind = blocks(std::iter::once(block(dirty, dirty)), "shutdown");
        for h in portal.iter().chain(&logind) {
            assert_eq!(
                (h.who.as_str(), h.why.as_str()),
                ("Backup photos", "Backup photos")
            );
        }
        let text = reason(Act::TurnOff, &Refused::Held(logind));
        assert_eq!(text.lines().count(), 2, "one line for the holder: {text:?}");
    }

    #[test]
    fn a_tick_with_an_unchanged_report_keeps_the_rows() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(Ending {
            goal: Goal::TurnOff,
            cmd: None,
            aim: Aim::Clear,
            updates: Updates::Leave,
            holders: Some(vec![holder("backup", "Copying", true)]),
            overridden: Vec::new(),
            listed: Vec::new(),
            rows_added: None,
            reasons: Vec::new(),
            poll: None,
            timer: None,
            reports: None,
            stage: closing(machine::Mode::Prompted),
            password: Password::No,
            unasked: Vec::new(),
            drawn_from: None,
            parting: Parting::default(),
        });
        let row = |name: &str, reason: &str| Row {
            name: name.into(),
            reason: reason.into(),
        };
        let shows = |h: &mut crate::harness::Harness, r: Row| {
            let i = prompt_index(&h.state).expect("the prompt");
            let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
            endsession::set_rows(form, &[r]) == Refill::Same
        };
        tick(&mut h.state);
        assert!(shows(&mut h, row("backup", "Copying")));
        assert!(!shows(&mut h, row("stand-in", "")));
        tick(&mut h.state);
        assert!(
            shows(&mut h, row("stand-in", "")),
            "the rows were not rebuilt"
        );
        h.state.ending.as_mut().unwrap().holders = Some(vec![holder(
            "org.example.Backup",
            "Copying the photos",
            false,
        )]);
        tick(&mut h.state);
        assert!(
            shows(&mut h, row("org.example.Backup", "Copying the photos")),
            "a new report is shown"
        );
        let text = "[Desktop Entry]\nType=Application\nName=Backup\nExec=backup\n";
        let id = "org.example.Backup.desktop".parse().expect("an id");
        let entry = reprisefs::apps::parse_desktop(text, &id).expect("Backup");
        crate::appindex::indexed(&mut h.state, vec![entry]);
        tick(&mut h.state);
        assert!(
            shows(&mut h, row("Backup", "Copying the photos")),
            "a new app index names the holder"
        );
    }

    #[test]
    fn only_a_bare_systemctl_or_loginctl_command_is_called_on_logind() {
        assert_eq!(logind_verb("systemctl poweroff"), Some(Verb::PowerOff));
        assert_eq!(logind_verb(" loginctl  reboot "), Some(Verb::Reboot));
        assert_eq!(logind_verb("/usr/bin/systemctl reboot"), Some(Verb::Reboot));
        assert_eq!(logind_verb("systemctl poweroff -i"), None);
        assert_eq!(logind_verb("sudo systemctl poweroff"), None);
        assert_eq!(logind_verb("systemctl suspend"), Some(Verb::Suspend));
        assert_eq!(logind_verb("loginctl hibernate"), Some(Verb::Hibernate));
        assert_eq!(logind_verb("systemctl suspend-then-hibernate"), None);
        assert_eq!(logind_verb("my-poweroff"), None);
        assert_eq!(logind_verb(""), None);
    }

    #[test]
    fn only_no_and_na_keep_the_programs_open() {
        assert_eq!(can_answer("yes"), Ok(Password::No));
        assert_eq!(can_answer("challenge"), Ok(Password::Yes));
        assert_eq!(can_answer("no"), Err(Refused::NotAllowed));
        assert_eq!(can_answer("na"), Err(Refused::Unsupported));
        assert_eq!(can_answer("inhibited"), Ok(Password::OverInhibitors));
        assert_eq!(can_answer("maybe"), Err(Refused::NotAllowed));
    }

    #[test]
    fn only_an_override_asks_for_the_password_to_ignore_the_inhibitors() {
        assert!(Password::OverInhibitors.asked(true));
        assert!(!Password::OverInhibitors.asked(false));
        assert!(Password::Yes.asked(false));
        assert!(!Password::No.asked(true));
    }

    fn fading() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.effects.session_fade = true;
        h.state.config.effects.session_fade_out_ms = 400;
        h
    }

    #[test]
    fn a_turn_off_that_asks_for_a_password_fades_only_once_it_is_under_way() {
        let mut h = fading();
        let off = |h: &mut crate::harness::Harness, cmd: &str, password| {
            go_on(
                &mut h.state,
                Goal::TurnOff,
                Some(cmd.into()),
                Aim::Clear,
                Updates::Leave,
                false,
                password,
                false,
            );
        };
        off(&mut h, "false", Password::Yes);
        assert!(
            !h.state.session_fade.fading_out(),
            "no fade before the answer"
        );
        assert!(!crate::crash::is_ending(), "the session goes on");
        assert_eq!(h.state.dialogs.views.len(), 1, "the refusal's message box");
        off(&mut h, "true", Password::Yes);
        assert!(h.state.session_fade.fading_out(), "under way, it fades");

        let mut h = fading();
        off(&mut h, "false", Password::No);
        assert!(
            h.state.session_fade.fading_out(),
            "without a password the fade goes first"
        );
    }

    #[test]
    fn a_locked_turn_off_fades_before_it_asks_logind() {
        let mut h = locked();
        h.state.config.effects.session_fade = true;
        h.state.config.effects.session_fade_out_ms = 400;
        go_on(
            &mut h.state,
            Goal::TurnOff,
            Some("false".into()),
            Aim::Clear,
            Updates::Leave,
            false,
            Password::Yes,
            false,
        );
        assert!(h.state.session_fade.fading_out());
    }

    #[test]
    fn a_locked_critical_battery_turns_off_over_logind_holds() {
        let mut h = locked();
        h.state.config.effects.session_fade = false;
        ATTEMPTED.with_borrow_mut(Vec::clear);
        begin_critical(&mut h.state, "false".into());
        h.until("the turn off is attempted", |_| {
            ATTEMPTED.with_borrow(|a| !a.is_empty())
        });
        let how = ATTEMPTED.with_borrow(|a| a[0]);
        assert!(how.override_inhibitors, "{how:?}");
        assert!(how.unattended, "{how:?}");
    }

    #[test]
    fn a_dismissed_password_prompt_brings_the_desktop_back_without_a_message() {
        let mut h = fading();
        crate::crash::ending();
        h.state.session.kept = true;
        crate::sessionfade::out(&mut h.state, Box::new(|_| {}));
        assert!(h.state.session_fade.fading_out());
        let id = h.state.powering.begin();
        answered(
            &mut h.state,
            id,
            again(Act::TurnOff),
            Some(Failed::Dismissed),
            None,
        );
        assert!(!h.state.session_fade.fading_out(), "the desktop shows");
        assert!(!crate::crash::is_ending(), "the session goes on");
        assert!(!h.state.session.kept, "the session saves resume");
        assert!(h.state.dialogs.views.is_empty(), "no message box");
    }

    #[test]
    fn a_dismissed_prompt_is_no_refusal_and_other_errors_keep_their_text() {
        let denied = reprisebus::error::reply(
            "org.freedesktop.DBus.Error.AccessDenied",
            "Permission denied",
        );
        assert_eq!(failure(&denied, || true), None);
        assert_eq!(failure(&denied, || false), Some(Refused::NotAllowed));
        let other = reprisebus::error::reply("org.freedesktop.login1.OperationInProgress", "Busy");
        let got = failure(&other, || panic!("only a refusal asks about the prompt"));
        assert_eq!(got, Some(Refused::Failed("Busy".into())));
        let late = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert_eq!(
            failure(&late, || false),
            Some(Refused::Failed(reprisekit::kit_tr!("polkit-gave-up")))
        );
        let quit = reprisebus::error::reply(
            "org.freedesktop.DBus.Error.NoReply",
            "Remote peer disconnected",
        );
        assert_eq!(
            failure(&quit, || false),
            Some(Refused::Failed("Remote peer disconnected".into()))
        );
        let timeout =
            reprisebus::error::reply("org.freedesktop.DBus.Error.Timeout", "Connection timed out");
        assert_eq!(
            failure(&timeout, || false),
            Some(Refused::Failed(reprisekit::kit_tr!("polkit-timed-out")))
        );
        let blocked = reprisebus::error::reply(
            "org.freedesktop.login1.BlockedByInhibitorLock",
            "Operation denied due to active block inhibitor",
        );
        assert_eq!(failure(&blocked, || false), Some(Refused::Held(Vec::new())));
    }

    #[test]
    fn a_call_without_the_override_stops_at_any_hold_or_an_unread_list() {
        let backup = holder("backup", "Backing up", true);
        assert_eq!(held_first(Some(Vec::new())), None, "nothing held");
        assert_eq!(
            held_first(Some(vec![backup.clone()])),
            Some(Refused::Held(vec![backup])),
            "whatever logind's version would do with it"
        );
        assert_eq!(held_first(None), Some(Refused::Held(Vec::new())), "unread");
    }

    #[test]
    fn an_override_skips_the_inhibitors_and_an_old_logind_falls_back() {
        assert_eq!(logind_flags(true), 0x10);
        assert_eq!(logind_flags(false), 0);
        let old =
            reprisebus::error::reply("org.freedesktop.DBus.Error.UnknownMethod", "Unknown method");
        assert!(too_old_for_flags(&old));
        let blocked =
            reprisebus::error::reply("org.freedesktop.login1.BlockedByInhibitorLock", "Blocked");
        assert!(!too_old_for_flags(&blocked));
    }

    #[test]
    fn a_failed_command_reports_its_last_error_line_else_its_status() {
        use std::os::unix::process::ExitStatusExt;
        let st = std::process::ExitStatus::from_raw(1 << 8);
        assert_eq!(
            command_failure(
                "off",
                &st,
                b"warning\nCall to PowerOff failed: Access denied\n\n"
            ),
            "Call to PowerOff failed: Access denied"
        );
        assert_eq!(
            command_failure("off", &st, b""),
            "\"off\" failed (exit status: 1)."
        );
    }

    #[test]
    fn a_command_is_done_when_it_exits_while_a_child_it_left_holds_stderr() {
        let env = crate::spawn::SessionEnv::default();
        let started = std::time::Instant::now();
        assert_eq!(run("sleep 20 & exit 0", &env, STDERR_AFTER_EXIT), None);
        let said = "sleep 20 & echo 'no suspend' >&2; exit 1";
        assert_eq!(
            run(said, &env, Duration::from_secs(2)),
            Some(Refused::Failed("no suspend".into()))
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "waited {:?} for the children",
            started.elapsed()
        );
    }

    #[test]
    fn the_message_names_the_action_and_why() {
        assert_eq!(
            refusal_text(Act::Restart, &Refused::NotAllowed),
            "Reprise could not restart the computer.\n\nYou are not allowed to restart this computer."
        );
        let held = Refused::Held(vec![
            holder("packagekit", "Installing updates", true),
            holder("backup", "", true),
        ]);
        assert_eq!(
            refusal_text(Act::TurnOff, &held),
            "Reprise could not turn off the computer.\n\n\
             These programs are preventing it:\npackagekit: Installing updates\nbackup"
        );
        assert!(
            refusal_text(Act::TurnOff, &Refused::Held(Vec::new()))
                .ends_with("\n\nA program is preventing it.")
        );
        assert_eq!(
            refusal_text(Act::StandBy, &Refused::NotAllowed),
            "Reprise could not put the computer on stand by.\n\n\
             You are not allowed to put this computer on stand by."
        );
        assert_eq!(
            refusal_text(
                Act::Hibernate,
                &Refused::Failed("Unit hibernate.target is masked.".into())
            ),
            "Reprise could not hibernate the computer.\n\nUnit hibernate.target is masked."
        );
    }

    #[test]
    fn the_box_stays_in_sight_beside_the_window_the_user_turns_to() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let notepad = h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        h.map_modal(&mut c, "reprise.notepad", notepad, (300, 200));
        let w = h.state.focused.expect("Save As has the keyboard");
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        let i = prompt_index(&h.state).expect("the box");
        let (id, tree) = (h.state.dialogs.views[i].id, h.state.dialogs.views[i].tree);
        assert!(
            h.state.dialogs.views[i].dialog.on_taskbar(),
            "a task button"
        );
        let window_over =
            |h: &crate::harness::Harness| draws_over(h, h.state.win(w).unwrap().tree, tree);
        assert!(!window_over(&h), "the box opens over the focused Save As");
        h.state.focus_window(w);
        assert!(!window_over(&h), "Save As, turned to, leaves it in sight");
        assert!(!h.state.dialog_has_keyboard());
        let i = prompt_index(&h.state).unwrap();
        assert!(!h.state.dialog_covers(i, w), "beside it");
        h.state.focus_dialog(id);
        assert!(!window_over(&h));
        assert!(h.state.dialog_has_keyboard());
        h.state.focus_window(w);
        start(
            &mut h.state,
            Goal::LogOff,
            None,
            Aim::Clear,
            Updates::Leave,
            false,
            Origin::Console,
            Password::No,
        );
        assert!(h.state.dialog_has_keyboard());
    }

    /// Whether node `a` draws over node `b`: later in the scene's paint order.
    fn draws_over(
        h: &crate::harness::Harness,
        a: impl Into<reprisescene::NodeId>,
        b: impl Into<reprisescene::NodeId>,
    ) -> bool {
        fn walk(
            scene: &crate::compositor::DeskScene,
            t: reprisescene::TreeId,
            out: &mut Vec<reprisescene::NodeId>,
        ) {
            for &n in scene.children(t) {
                out.push(n);
                if let Some(t) = scene.as_tree(n) {
                    walk(scene, t, out);
                }
            }
        }
        let mut order = Vec::new();
        walk(&h.state.scene, h.state.scene.root(), &mut order);
        let at = |n: reprisescene::NodeId| order.iter().position(|&k| k == n);
        at(a.into()) > at(b.into())
    }

    #[test]
    fn the_box_stands_over_a_window_kept_on_top() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let taskmgr = h
            .map_titled(&mut c, "reprise.taskmgr", "Task Manager", (760, 560))
            .id;
        h.state.set_on_top(taskmgr, true);
        let notepad = h
            .map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300))
            .id;
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        let i = prompt_index(&h.state).expect("the box");
        let tree = h.state.dialogs.views[i].tree;
        let on_top = h.state.win(taskmgr).unwrap().tree;
        let notes = h.state.win(notepad).unwrap().tree;
        assert!(draws_over(&h, tree, on_top), "the box opens over it");
        h.state.focus_window(notepad);
        assert!(
            draws_over(&h, tree, on_top) && draws_over(&h, tree, notes),
            "also once the user turns to Notepad"
        );
        h.state.set_on_top(taskmgr, false);
        assert!(
            draws_over(&h, tree, on_top) && draws_over(&h, tree, notes),
            "and after a restack"
        );
    }
}
