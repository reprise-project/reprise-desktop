//! Ending the session. Log Off, Turn Off and Restart ask the programs before anything closes, so
//! nothing unsaved is lost without a word: they close those that answer only by closing, then
//! Reprise's own, then go on. [`machine`] holds the stages. The poll thread reports who holds the
//! end: logind's block inhibitors, and the holds of the portal, whose Inhibit monitors it moves to
//! query-end, to ending as the programs close, and back to running on every way out. A power action
//! that needs a password runs before the fade, so polkit's prompt shows over the desktop. One given
//! up on has its prompts withdrawn, so a password typed under the fade runs nothing. A Restart Into
//! sets logind's one-shot target just before its reboot and clears it when that fails. A target
//! another program set stays, but for a firmware flag, which would win over the entry a Restart
//! Into picks.

use reprisebus::mutex::lock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reprisebus::polkit::Verdict;
use reprisekit::controls::endsession::{self, Choice, Closed, Goal, Refill, Row};
use reprisekit::controls::form::CONSENT_ARM;
use reprisekit::powerpanel::Updates;
use reprisekit::raster::Rect;
use reprisekit::tr;
use smithay::reexports::calloop::{RegistrationToken, channel};
use smithay::reexports::wayland_server::Client;

use crate::compositor::State;
use crate::fsjobs::OnLoop;
use crate::lockview::Origin;
use crate::power::{Inhibitor, LOGIN1_MANAGER, LOGIN1_NAME, LOGIN1_PATH};
use crate::restartinto::BootTarget;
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
    /// Nobody but a critical battery asked for it, so a charger stops it ([`charger_came`]).
    by_battery: bool,
    cmd: Option<String>,
    /// Where a Restart Into goes.
    into: Option<BootTarget>,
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
    /// The window the box last made room for, and its size then, so a box the user moved stays
    /// there.
    clear_of: Option<(WindowId, (i32, i32))>,
    /// Whether the box had the keyboard at the last tick, with no press or double click under way.
    keyed: bool,
}

/// A window asked to close: a Cancel starts its app again once it is gone.
struct Asked {
    back: Returning,
    process: Option<std::os::fd::OwnedFd>,
    /// The user pressed or typed in its program or closed a window of it since.
    used: bool,
    /// Its [`Window::keyboard_seq`](crate::window::Window::keyboard_seq) then.
    keyboard_seq: Option<u64>,
}

impl Asked {
    fn of(state: &State, w: WindowId) -> Asked {
        Asked {
            back: Returning::of(state, w),
            process: state.client_pidfd(w),
            used: false,
            keyboard_seq: state.win(w).and_then(|x| x.keyboard_seq),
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
    /// The window that got the keyboard with the Cancel while it still asks, and when.
    back: Option<(WindowId, Instant)>,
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

    fn has_asked(&self, w: WindowId) -> bool {
        self.asked.iter().any(|a| a.back.window == w)
    }
}

pub fn begin(state: &mut State, goal: Goal, cmd: Option<String>, origin: Origin) {
    check(state, goal, cmd, None, Updates::Leave, false, origin);
}

/// Turn Off or Restart with `cmd`, doing as `updates` says with PackageKit's prepared offline
/// update just before the computer goes down (`offlineupdate::around`).
pub fn begin_updates(state: &mut State, goal: Goal, cmd: String, updates: Updates) {
    check(state, goal, Some(cmd), None, updates, false, Origin::Desktop);
}

/// Restart with `cmd` into `boot`; Skip from an unticked Install updates check box takes back an
/// update another program set to install. It installs nothing, as the update must not install into
/// a boot that goes elsewhere.
pub fn begin_into(state: &mut State, cmd: String, boot: BootTarget, updates: Updates) {
    let updates = match updates {
        Updates::Install => Updates::Leave,
        u => u,
    };
    check(state, Goal::Restart, Some(cmd), Some(boot), updates, false, Origin::Desktop);
}

/// A critical battery's `act`: a sleep, or a Turn Off without the session-end prompt.
pub fn begin_critical(state: &mut State, act: Act) {
    let power = state.config.power.clone();
    match act {
        Act::StandBy => sleep_by(state, act, power.standby, SleepBy::CriticalBattery),
        Act::Hibernate => sleep_by(state, act, power.hibernate, SleepBy::CriticalBattery),
        Act::TurnOff | Act::Restart => {
            let cmd = Some(power.poweroff);
            check(state, Goal::TurnOff, cmd, None, Updates::Leave, true, Origin::Console);
        }
    }
}

/// Start the end once logind and polkit allow what it does, so a refusal closes nothing, or join
/// the one under way, which a refusal leaves as it was.
fn check(
    state: &mut State,
    goal: Goal,
    cmd: Option<String>,
    into: Option<BootTarget>,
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
            // A critical battery asks for a password itself, which `ending` would refuse for 3 s.
            withdraw_prompts(state, goal == Goal::LogOff);
        }
    } else if state.powering.busy() {
        log::info!("session end: {goal:?} while a power action is under way; ignored");
        return;
    }
    let joins = state.ending.is_some();
    let verb = (cmd.as_deref().and_then(logind_verb)).filter(|_| !joins);
    let installs = updates == Updates::Install;
    if verb.is_none() && (into.is_none() || joins) && !installs {
        let password = Password::No.with(into.as_ref());
        start(state, goal, cmd, into, updates, critical, origin, password);
        return;
    }
    let spawned = state.try_job(move || {
        let conn = reprisebus::system().inspect_err(|e| log::warn!("bus: {e}"));
        let answer = zbus::block_on(allowed(conn.as_ref().ok(), verb, into, installs));
        Box::new(move |state: &mut State| match answer {
            Ok(_) if joins && state.ending.is_none() => {
                log::info!("session end: {goal:?} came after the end it joined went on");
            }
            Ok((password, into)) => {
                start(state, goal, cmd, into, updates, critical, origin, password)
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

/// logind's answer on `conn` for `verb` and `into`: the target as logind offers it now, and the
/// password asked up front, also for the trigger when it `installs`.
async fn allowed(
    conn: Option<&zbus::Connection>,
    verb: Option<Verb>,
    into: Option<BootTarget>,
    installs: bool,
) -> Result<(Password, Option<BootTarget>), Refused> {
    let Some(conn) = conn else {
        return Ok((Password::No.with(into.as_ref()), into));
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
    let into = match into {
        Some(b) => Some(target_now(conn, b).await?),
        None => None,
    };
    Ok((password.with(into.as_ref()), into))
}

/// `password` with polkit's `verdict` on the install's trigger, which runs after the fade without
/// a prompt unless one is asked for up front.
fn with_trigger(password: Password, verdict: Verdict) -> Result<Password, Refused> {
    match verdict {
        Verdict::Allowed => Ok(password),
        Verdict::Prompts => Ok(password.or(Password::Yes)),
        Verdict::Refused => {
            Err(Refused::Failed(not_set(&reprisekit::kit_tr!("polkit-not-allowed"))))
        }
    }
}

fn not_set(why: &str) -> String {
    tr!("pow-updates-not-set", why = why)
}

/// `boot` as logind on `conn` offers it now: refused when logind no longer sets a target of its
/// kind or no longer lists its entry. A call that fails lets it through; setting it reports.
async fn target_now(conn: &zbus::Connection, mut boot: BootTarget) -> Result<BootTarget, Refused> {
    let proxy = crate::restartinto::manager(conn).await;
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
    into: Option<BootTarget>,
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
            e.into = into;
            e.updates = updates;
            e.password = e.password.or(password);
        }
        e.by_battery &= critical;
        feed(state, Event::Start { critical });
        // The box may lie under the window the user turned to.
        if let Some(i) = prompt_index(state) {
            state.raise_dialog(i);
        }
        return;
    }
    log::info!("session end: {goal:?}{}", if critical { " (critical battery)" } else { "" });
    // The apps a cancelled end is still to bring back are in the list it kept.
    state.session.kept = !state.session.returning.is_empty();
    state.powering.went_on = false;
    if state.locked_for(origin) {
        log::info!("session end: locked, nobody to ask");
        keep_session(state);
        let verb = cmd.as_deref().and_then(logind_verb).filter(|_| !critical);
        let on = move |state: &mut State| {
            go_on(state, goal, cmd, into, updates, critical, password, critical);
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
    state.ending = Some(Ending {
        goal,
        by_battery: critical,
        cmd,
        into,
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
        parting: Parting { own_first: !ask_portal, ..Parting::default() },
    });
    feed(state, Event::Start { critical });
    if ask_portal && !critical {
        unchecked_until_asked(state);
    }
}

/// An end with no box is refused before it tears anything down. The read counts as a power action,
/// so what gives that up gives this up.
fn unless_held(state: &mut State, act: Act, verb: Verb, go: OnLoop) {
    let id = state.powering.begin();
    let spawned = state.try_job(move || {
        let read = zbus::block_on(holds_on(verb, false));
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
            Effect::Finish { override_inhibitors } => {
                finish(state, override_inhibitors, was.critical())
            }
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
        e.reasons =
            (r.holders.iter()).filter(|h| !h.shutdown_only && h.pid.is_some()).cloned().collect();
    }
    let mut holders = r.holders;
    if r.logind_unread {
        let last = e.holders.iter().flatten().filter(|h| h.shutdown_only);
        holders.extend(last.cloned());
    }
    let parting = matches!(e.stage, Stage::Parting { .. });
    if parting && !r.unchecked {
        // Let go of since End Now: the program is asked to close as any other, and holds anew.
        e.overridden.retain(|o| holders.iter().any(|h| same_holder(o, h)));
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
    let Some(e) = state.ending.as_mut() else {
        return;
    };
    let timer = crate::timers::once(&state.handle, after, |state| {
        if let Some(e) = state.ending.as_mut() {
            e.timer = None;
            feed(state, Event::Deadline);
        }
    });
    if let Some(old) = e.timer.replace(timer) {
        state.handle.remove(old);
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
    let unasked =
        (before.iter().copied()).filter(|&w| !e.parting.stays(state.client_pid(w))).collect();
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

/// Count the windows a cancelled end asked that may still have to answer as asked by this one, and
/// bring up a question one has open. Reprise's own wait for their turn ([`Parting::stays`]).
fn take_up_unanswered(state: &mut State) {
    if state.unanswered.asked.is_empty() {
        return;
    }
    let Some(mut e) = state.ending.take() else {
        return;
    };
    let Unanswered { asked, boxes, .. } = std::mem::take(&mut state.unanswered);
    let parting = matches!(e.stage, Stage::Parting { .. });
    let (later, now): (Vec<Asked>, Vec<Asked>) =
        (asked.into_iter()).partition(|a| parting && e.parting.stays(a.back.pid));
    // A box the user opened since the Cancel is no answer.
    let answer =
        |w: &WindowId| boxes.contains(w) || state.win(*w).is_some_and(|x| x.answered_close);
    e.parting.before.retain(|w| !answer(w));
    let before = e.parting.asked.len();
    (e.parting.asked)
        .extend(now.into_iter().map(|a| Asked { used: a.used, ..Asked::of(state, a.back.window) }));
    let questions = questions(state, &e);
    let mut waited = e.parting.asked.split_off(before);
    waited.retain(|a| {
        !crate::session::closed(state, a.back.window) && !may_ask_again(state, &questions, a)
    });
    let asks = |q: &WindowId| {
        (waited.iter()).any(|a| question_of(state, &questions, a.back.pid) == Some(*q))
    };
    let question = questions.iter().rev().copied().find(asks);
    e.unasked.retain(|w| !waited.iter().any(|a| a.back.window == *w));
    e.parting.asked.extend(waited);
    state.unanswered = Unanswered { asked: later, boxes, back: None };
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
        let unasked = open.iter().copied().filter(|&w| !e.parting.has_asked(w)).collect();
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

/// Ask the windows still unasked to close once the holders are known, but no modal box over its
/// own program ([`modal_over_own`]). One that is held, doomed or has a box up waits for its end.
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
            || under_own_box(state, w)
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
        // The user closed it before: a second request would answer what it may ask inside.
        if silent(state, w) {
            continue;
        }
        // A program's question comes up over the other windows with its own.
        state.note_close_asked(w);
        state.ask_close(w, true);
    }
}

/// Ask the open windows asked before once more that may be ([`may_ask_again`]).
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

/// Whether `a` may get a second close request: its program's box is gone again. One that asks
/// inside its window may do so still, and Firefox takes a second request for "Leave page".
fn may_ask_again(state: &State, questions: &[WindowId], a: &Asked) -> bool {
    let w = a.back.window;
    !silent(state, w) && question_of(state, questions, state.client_pid(w)).is_none()
}

/// Whether `w` is a modal dialog over another window of its program. It is not asked to close:
/// a program takes that as its answer (Cancel), and the window under it, asked instead, drops the
/// request while the dialog is up, so the program stays listed with its question on screen.
fn modal_over_own(state: &State, w: WindowId) -> bool {
    let pid = state.client_pid(w);
    state.win(w).is_some_and(|x| x.is_modal())
        && (state.owner(w)).is_some_and(|o| pid.is_none() || state.client_pid(o) == pid)
}

/// Whether a modal box of `w`'s program is up over it, or over any of its windows for a `w` with
/// no owner: the program drops a close request until the box is gone.
fn under_own_box(state: &State, w: WindowId) -> bool {
    let (pid, main) = (state.client_pid(w), state.owner(w).is_none());
    (open_windows(state).map(|b| b.id))
        .filter(|&b| state.client_pid(b) == pid && modal_over_own(state, b))
        .any(|b| main || state.is_owner_of(w, b))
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
    (programs.iter()).filter(|p| listed.iter().any(|h| holds(h, p))).filter_map(|p| p.pid).collect()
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
        Choice::EndNow => feed(state, Event::EndNow),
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
    let rested = state.keys_rest_on().is_some();
    let Some(mut e) = state.ending.take() else {
        return;
    };
    if rested {
        state.focus_top();
    }
    state.powering.went_on = false;
    stop_poll(state, &mut e);
    let questions = questions(state, &e);
    let asking = state.focused.filter(|w| questions.contains(w) || silent(state, *w));
    state.unanswered.back = asking.map(|w| (w, Instant::now()));
    let mut returning = std::mem::take(&mut state.session.returning);
    let mut going = Vec::new();
    let asks = |r: &Returning| question_of(state, &questions, r.pid).is_some();
    let mut asked = std::mem::take(&mut e.parting.asked);
    let stays: Vec<Option<i32>> = (asked.iter())
        .filter(|a| !crate::session::closed(state, a.back.window))
        .filter(|a| a.used || !silent(state, a.back.window))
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

/// A charger came: what waits for a critical battery is dropped, and a Turn Off that only the
/// battery asked for stops while it still closes programs.
pub fn charger_came(state: &mut State) {
    state.powering.critical_waits = None;
    if !state.ending.as_ref().is_some_and(|e| e.by_battery) {
        return;
    }
    log::info!("the charger stops the critical battery's Turn Off");
    cancel(state);
    let (title, body) = (tr!("pow-stays-on"), tr!("pow-stays-on-plugged-in"));
    crate::notifyview::notice(state, crate::notifyview::Own::Session, &title, &body);
}

/// Start the programs an end that did not happen closed again, once their processes are gone.
fn come_back(state: &mut State) {
    let going = std::mem::take(&mut state.powering.going);
    if state.session.returning.is_empty() {
        return;
    }
    // A program started while its last process is still going would hand over to that one.
    let waits = state.try_job(move || {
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

/// Go on with the end; `override_inhibitors` for a critical battery.
fn finish(state: &mut State, override_inhibitors: bool, critical: bool) {
    let Some(e) = take_down(state) else {
        return;
    };
    go_on(state, e.goal, e.cmd, e.into, e.updates, override_inhibitors, e.password, critical);
}

/// End the wait of the end under way, unless it is critical, for the next action. What it closed
/// comes back if the computer stays on after all ([`resume`]).
pub fn take_down(state: &mut State) -> Option<Ending> {
    let mut e = state.ending.take_if(|e| !e.stage.critical())?;
    keep_session(state);
    stop_poll(state, &mut e);
    for a in std::mem::take(&mut e.parting.asked) {
        state.session.returning.push(a.back);
        state.powering.going.extend(a.process);
    }
    if let Some(i) = prompt_index(state) {
        state.close_dialog_at(i);
    }
    Some(e)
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
    into: Option<BootTarget>,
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
    let by = SleepBy::Person;
    let how = Run { override_inhibitors, by, wind_down_for: None, faded: true, updates };
    match cmd {
        Some(cmd) if password.asked(override_inhibitors) && prompts(state) => {
            let program = crate::spawn::line_program(&cmd);
            log::info!("{goal:?} runs {program:?} before the fade, for its password");
            // Nobody may be there to type it, and it needs none once the hold is gone.
            if password == Password::OverInhibitors {
                state.powering.critical_waits = Some(Act::of(goal));
            }
            crate::screenshot::when_saved(
                state,
                SAVE_SHOTS,
                Box::new(move |state| {
                    let how = Run { wind_down_for: Some(goal), faded: false, ..how };
                    attempt(state, Act::of(goal), cmd, into, how);
                }),
            );
        }
        cmd => wind_down(state, goal, Box::new(move |state| act(state, goal, cmd, into, how))),
    }
}

/// Fade the screen out, then run `end`, which at a Log Off waits [`TELL_CLIENTS`] at most until
/// the remote clients were told. The server hears of a Turn Off from logind.
fn wind_down(state: &mut State, goal: Goal, end: OnLoop) {
    let tells =
        goal == Goal::LogOff && (crate::console::remote_side(state) || state.standby.rdp_on());
    let sounding = repriseaudio::sounds::playing();
    fade_out(state, !tells, !sounding, end);
    if sounding {
        hear_out(state);
    }
    if !tells {
        return;
    }
    crate::console::end_clients_then(
        state,
        crate::console::ClientsEnd::LoggedOff,
        Box::new(|state| arrive(state, |w| w.told = true)),
    );
    crate::timers::once(&state.handle, TELL_CLIENTS, |state| arrive(state, |w| w.told = true));
}

/// Wait for screenshot files under way with the desktop up, then fade out; `end` runs once the
/// screen is black, the clients are `told` and the log off sound is `heard`.
fn fade_out(state: &mut State, told: bool, heard: bool, end: OnLoop) {
    state.leaving = Some(Wait { faded: false, told, heard, end });
    crate::screenshot::when_saved(
        state,
        SAVE_SHOTS,
        Box::new(|state| {
            crate::sessionfade::out(state, Box::new(|state| arrive(state, |w| w.faded = true)));
        }),
    );
}

/// A session end waiting for its fade, for the remote clients to hear of it and for the log off
/// sound to end.
pub struct Wait {
    faded: bool,
    told: bool,
    heard: bool,
    end: OnLoop,
}

/// The longest a session end waits for the log off sound once the screen is black.
const LOG_OFF_SOUND: Duration = Duration::from_secs(3);

/// Mark the wait heard once the sound playing now ends.
fn hear_out(state: &mut State) {
    let spawned = state.try_job(|| {
        repriseaudio::sounds::wait_quiet(LOG_OFF_SOUND);
        Box::new(|state: &mut State| arrive(state, |w| w.heard = true))
    });
    if !spawned {
        arrive(state, |w| w.heard = true);
    }
}

/// Mark what arrived, then end once everything has.
fn arrive(state: &mut State, mark: impl FnOnce(&mut Wait)) {
    if let Some(w) = &mut state.leaving {
        mark(w);
    }
    if let Some(w) = state.leaving.take_if(|w| w.faded && w.told && w.heard) {
        (w.end)(state);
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
    // The black of a Turn Off fading out would end the wait for a screenshot file under way.
    crate::sessionfade::drop_out_action(state);
    fade_out(state, true, true, Box::new(stop));
}

fn stop(state: &mut State) {
    state.signal.stop();
}

/// Withdraw, off the loop, the password prompts of a power action just given up on: one left open
/// under the fade would still run the action on a password typed blind. As the session is
/// `ending`, a prompt still on its way goes too; otherwise a retry's prompt must show.
fn withdraw_prompts(state: &mut State, ending: bool) {
    let bus = Arc::clone(&state.offline.bus);
    let spawned = state.try_job(move || {
        bus.withdraw(ending);
        Box::new(|_: &mut State| {})
    });
    if !spawned {
        log::warn!("session end: the power action's password prompts stay");
    }
}

fn act(state: &mut State, goal: Goal, cmd: Option<String>, into: Option<BootTarget>, how: Run) {
    let Some(cmd) = cmd else {
        stop(state);
        return;
    };
    log::info!("{goal:?} runs {:?}", crate::spawn::line_program(&cmd));
    attempt(state, Act::of(goal), cmd, into, how);
}

/// Put the computer to sleep with a `[power]` standby or hibernate `cmd`, closing nothing.
pub fn sleep(state: &mut State, act: Act, cmd: String) {
    sleep_by(state, act, cmd, SleepBy::Person);
}

pub fn sleep_by(state: &mut State, act: Act, cmd: String, by: SleepBy) {
    if cmd.trim().is_empty() {
        return;
    }
    // Past a Turn Off the screen is black, and only that one's end brings the desktop back.
    let p = &state.powering;
    let busy = p.busy() && by != SleepBy::CriticalBattery;
    if busy || p.went_on || p.done.is_some() {
        log::info!("power: {act:?} while a power action is under way; ignored");
        return;
    }
    log::info!("power: {act:?} runs {:?}", crate::spawn::line_program(&cmd));
    let how = Run {
        override_inhibitors: false,
        by,
        wind_down_for: None,
        faded: state.session_fade.darkens(),
        updates: Updates::Leave,
    };
    attempt(state, act, cmd, None, how);
}

/// logind's inhibitors are now `list`: what one of them refused with nobody there runs again once
/// none is left, what a battery still critical asked for before the lid's sleep, then idle's.
pub fn holds_changed(state: &mut State, list: &[Inhibitor]) {
    let free = |verb: Verb, over_own| blocks(list, verb.inhibited_by(), over_own).is_empty();
    let critical = state.powering.critical_waits.take_if(|act| match act {
        Act::StandBy | Act::Hibernate => free(Verb::Suspend, true),
        Act::TurnOff | Act::Restart => free(Verb::PowerOff, false),
    });
    // Asked here alone, not as the hold refuses: a charger may come or go before the hold ends, and
    // UPower says that the battery empties some 50 ms before it says that the charger went.
    if let Some(act) = critical.filter(|_| crate::power::battery_critical(state)) {
        begin_critical(state, act);
    } else if free(Verb::Suspend, true) {
        crate::power::lid_sleep_free(state);
        if free(Verb::Suspend, false) {
            crate::idle::sleep_free(state);
        }
    }
}

/// The computer goes to sleep: no critical action or idle sleep waits any more, and what told that
/// a sleep was refused is taken down.
pub fn going_to_sleep(state: &mut State) {
    // A charger that comes and goes during the sleep is never reported.
    state.powering.critical_waits = None;
    state.idle.sleep_waits = false;
    for (id, lock) in std::mem::take(&mut state.powering.sleep_told) {
        crate::lockview::take_back(state, &lock);
        if let Some(i) = id.and_then(|id| state.dialog_index(id)) {
            state.close_dialog_at(i);
        }
    }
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
    /// The Turn Off or Restart that answered it is done, until [`ANSWER_WITHIN`] shows whether the
    /// computer went down, or that ran [`late`], until its box shows.
    done: Option<u64>,
    /// Custom Stand By and Hibernate commands still running past [`ANSWER_WITHIN`] ([`late`]).
    lingering: Vec<u64>,
    /// A refusal held back while the session ended ([`turned_down`]).
    untold: Option<(Act, Refused)>,
    /// What a hold refused a critical battery, or has it wait for a password: it runs again
    /// without the hold if the battery is critical then ([`holds_changed`]) and did not sleep.
    pub(crate) critical_waits: Option<Act>,
    /// A session end went on past its programs ([`go_on`]) and the desktop has not come back.
    pub(crate) went_on: bool,
    /// The box and the lock's line of each refused sleep since the computer last slept.
    sleep_told: Vec<(Option<u64>, String)>,
    /// The processes of the windows in `session.returning`, still going ([`come_back`]).
    going: Vec<std::os::fd::OwnedFd>,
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
        Ticket { id, newest: Arc::clone(&self.newest) }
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

/// Who puts the computer to sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepBy {
    Person,
    Idle,
    Lid,
    CriticalBattery,
}

impl SleepBy {
    /// Whether the sleep goes over the holds of the person's own programs that logind lets their
    /// owner pass.
    fn over_own(self) -> bool {
        matches!(self, SleepBy::Lid | SleepBy::CriticalBattery)
    }
}

/// How an [`attempt`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    /// A critical battery's.
    override_inhibitors: bool,
    /// Who asked for the sleep; a Turn Off or Restart is [`SleepBy::Person`]'s.
    by: SleepBy,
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

/// Attempt `id` answered that `act` is done: bring the desktop back if the session still runs
/// [`ANSWER_WITHIN`] later, as when a command ends well and turns nothing off.
fn await_down(state: &mut State, id: u64, act: Act, updates: Updates) {
    state.powering.done = Some(id);
    crate::timers::once(&state.handle, ANSWER_WITHIN, move |state| {
        if state.powering.done == Some(id) {
            still_up(state, id, act, updates);
        }
    });
}

/// The command has answered, so the session no longer counts as ending; the last list stands until
/// a window is saved, as the desktop is empty.
fn still_up(state: &mut State, id: u64, act: Act, updates: Updates) {
    refuse_late(state, id, act, updates, |state| {
        crate::crash::not_ending();
        state.session.gave_up = true;
        if state.ending.is_none() {
            state.session.kept = false;
            state.session.owe();
        }
    });
}

/// Refuse attempt `id` as late after `first`, unless a newer one or the session's end came before
/// PackageKit said whether the update that it was to install is set.
fn refuse_late(state: &mut State, id: u64, act: Act, updates: Updates, first: fn(&mut State)) {
    let refused = move |state: &mut State, stays| {
        if state.powering.done.take_if(|n| *n == id).is_none() {
            return;
        }
        first(state);
        let why = match stays {
            true => Refused::Stays(Some(Box::new(Refused::Late))),
            false => Refused::Late,
        };
        refuse(state, act, &why);
    };
    if updates != Updates::Install {
        return refused(state, false);
    }
    let bus = Arc::clone(&state.offline.bus);
    let spawned = state.try_job(move || {
        let stays = bus.status().is_some_and(|s| s.triggered);
        Box::new(move |state: &mut State| refused(state, stays))
    });
    if !spawned {
        refused(state, false);
    }
}

/// Run `cmd` off the loop, on logind when it names a logind action, for a Restart `into` a target
/// after setting it, then [`answered`].
fn attempt(state: &mut State, act: Act, cmd: String, into: Option<BootTarget>, how: Run) {
    #[cfg(test)]
    ATTEMPTED.with_borrow_mut(|a| a.push(how));
    let env = state.env.clone();
    let interactive = prompts(state) && !how.faded;
    let id = state.powering.begin();
    let ticket = state.powering.ticket(id);
    let own_sleep = matches!(act, Act::StandBy | Act::Hibernate) && logind_verb(&cmd).is_none();
    crate::timers::once(&state.handle, ANSWER_WITHIN, move |state| {
        late(state, id, act, how.updates, own_sleep)
    });
    let bus = Arc::clone(&state.offline.bus);
    let spawned = state.try_job(move || {
        let failed = unpanicked(|| {
            let power = || match logind_verb(&cmd) {
                Some(verb) => zbus::block_on(call(verb, how, interactive)),
                None => {
                    // logind lets a command of this user pass the user's own weak holds.
                    let read = own_sleep
                        .then(|| zbus::block_on(holds_on(Verb::Suspend, how.by.over_own())));
                    let held = read.and_then(held_first);
                    held.or_else(|| run(&cmd, &env, STDERR_AFTER_EXIT)).map(Failed::Refused)
                }
            };
            let still = || ticket.still();
            let go = || updating(&*bus, how.updates, interactive, &still, power);
            let Some(boot) = into else {
                return go();
            };
            match zbus::block_on(zbus::Connection::system()) {
                Ok(conn) => restart_into(&conn, &boot, interactive, &ticket, go),
                Err(e) => Some(Failed::Refused(Refused::Failed(e.to_string()))),
            }
        });
        Box::new(move |state: &mut State| answered(state, id, act, how, failed))
    });
    if !spawned {
        state.powering.answer(id);
        refuse(state, act, &Refused::Internal);
    }
}

/// [`crate::offlineupdate::around`] an attempt's `power` with the prepared update as `updates`
/// asks.
fn updating(
    bus: &dyn crate::offlineupdate::Bus,
    updates: Updates,
    interactive: bool,
    still: &dyn Fn() -> bool,
    power: impl FnOnce() -> Option<Failed>,
) -> Option<Failed> {
    use crate::offlineupdate::Held;
    match crate::offlineupdate::around(bus, updates, interactive, still, power) {
        Ok(failed) => failed,
        Err(Held::Dismissed) => Some(Failed::Dismissed),
        Err(Held::NotSet(why)) => Some(Failed::Refused(Refused::Failed(not_set(&why)))),
        Err(Held::StillSet) => Some(Failed::Refused(Refused::Failed(tr!("pow-updates-set")))),
        Err(Held::Stays(failed)) => Some(Failed::Refused(Refused::Stays(match failed {
            Failed::Refused(why) => Some(Box::new(why)),
            _ => None,
        }))),
    }
}

/// `work`'s answer, or a refusal when it panics, so the attempt still answers.
fn unpanicked(work: impl FnOnce() -> Option<Failed>) -> Option<Failed> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| {
        log::error!("session end: a power action panicked");
        Some(Failed::Refused(Refused::Internal))
    })
}

/// Attempt `id` ran past [`ANSWER_WITHIN`]. One that `lingers` may wait on purpose (a locker, the
/// resume): it only stops holding the next action back, and a failure still shows.
fn late(state: &mut State, id: u64, act: Act, updates: Updates, lingers: bool) {
    if state.powering.under_way != Some(id) {
        return;
    }
    if lingers {
        log::info!("power: {act:?} still runs after {ANSWER_WITHIN:?}");
        state.powering.linger(id);
        return;
    }
    state.powering.give_up();
    // Answering one would still run the action.
    withdraw_prompts(state, false);
    state.powering.done = Some(id);
    refuse_late(state, id, act, updates, |_| {});
}

/// A reboot that does not happen clears `boot` again, with a prompt only while the person still
/// waits for the attempt; one that won't clear stays with logind.
fn restart_into(
    conn: &zbus::Connection,
    boot: &BootTarget,
    interactive: bool,
    ticket: &Ticket,
    reboot: impl FnOnce() -> Option<Failed>,
) -> Option<Failed> {
    if let Err(e) = zbus::block_on(crate::restartinto::aim(conn, boot, true, interactive)) {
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
    if let Err(e) = zbus::block_on(crate::restartinto::aim(conn, boot, false, interactive)) {
        log::warn!("clearing the restart target: {e}");
    }
    Some(failed)
}

/// An action under way winds the session down for `wind_down_for`. An attempt given up on answers
/// nothing.
fn answered(state: &mut State, id: u64, act: Act, how: Run, failed: Option<Failed>) {
    if !state.powering.answer(id) {
        log::info!("session end: {act:?} given up on answered {failed:?}");
        return;
    }
    let held = matches!(failed, Some(Failed::Refused(Refused::Held(_))));
    if how.override_inhibitors || how.by == SleepBy::CriticalBattery {
        state.powering.critical_waits = held.then_some(act);
    }
    match failed {
        None => {
            if matches!(act, Act::TurnOff | Act::Restart) {
                await_down(state, id, act, how.updates);
            }
            if let Some(goal) = how.wind_down_for {
                wind_down(state, goal, Box::new(|_| {}));
            }
        }
        Some(Failed::Dismissed) => {
            log::info!("session end: {act:?} password prompt dismissed");
            resume(state, act);
        }
        Some(Failed::Refused(why)) => {
            match how.by {
                SleepBy::Person | SleepBy::CriticalBattery => {}
                SleepBy::Idle => state.idle.sleep_waits = held,
                SleepBy::Lid => crate::power::lid_sleep_refused(state, held),
            }
            refuse(state, act, &why);
        }
    }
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

    /// The `$action` of a message.
    fn name(self) -> &'static str {
        match self {
            Act::TurnOff => "turn-off",
            Act::Restart => "restart",
            Act::StandBy => "stand-by",
            Act::Hibernate => "hibernate",
        }
    }
}

/// How a power action did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failed {
    Dismissed,
    Refused(Refused),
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
    /// stays set.
    Stays(Option<Box<Refused>>),
}

/// The session goes on after a power action that did not happen, with the programs it closed.
fn resume(state: &mut State, act: Act) {
    let ended = matches!(act, Act::TurnOff | Act::Restart);
    if ended {
        crate::crash::not_ending();
        state.session.kept = !state.session.returning.is_empty();
    }
    back(state);
    if ended {
        come_back(state);
    }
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
    let sleeps = matches!(act, Act::StandBy | Act::Hibernate);
    let waits = match state.powering.critical_waits == Some(act) {
        true => format!("\n\n{}", critical_waits(sleeps)),
        false => String::new(),
    };
    let lock = tr!("pow-lock-refused", title = act.title(), reason = reason(act, &unnamed(why)));
    let lock = lock + &waits;
    crate::lockview::refused(state, lock.clone());
    let text = refusal_text(act, why) + &waits;
    let id = state.open_dialog_id(crate::dialog::Dialog::error(&act.title(), text));
    if sleeps {
        state.powering.sleep_told.push((id, lock));
    }
}

fn critical_waits(sleeps: bool) -> String {
    tr!("pow-critical-waits", action = if sleeps { "sleep" } else { "turnoff" })
}

/// `why` for the lock, which anyone at the computer reads: it names no program and quotes no
/// command's error.
fn unnamed(why: &Refused) -> Refused {
    match why {
        Refused::Held(_) => Refused::Held(Vec::new()),
        // The dialog under the lock keeps the error.
        Refused::Failed(_) => Refused::Failed(tr!("pow-lock-failed")),
        Refused::Stays(why) => Refused::Stays(why.as_deref().map(|w| Box::new(unnamed(w)))),
        why => why.clone(),
    }
}

fn refusal_text(act: Act, why: &Refused) -> String {
    format!("{}\n\n{}", tr!("pow-could-not", action = act.name()), reason(act, why))
}

fn reason(act: Act, why: &Refused) -> String {
    match why {
        Refused::NotAllowed => tr!("pow-not-allowed", action = act.name()),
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
        Refused::Late => tr!("pow-late", minutes = (ANSWER_WITHIN.as_secs() / 60).to_string()),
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
    /// A Restart Into target polkit guards asks for the password up front, as the action would.
    fn with(self, into: Option<&BootTarget>) -> Password {
        match into {
            Some(b) if b.password => Password::Yes,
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

/// A refusal names the inhibitors in the way, when there are any, also when the password prompt to
/// go over them was not answered.
async fn with_holders(
    conn: &zbus::Connection,
    verb: Verb,
    over_own: bool,
    why: Refused,
) -> Refused {
    if why == Refused::Unsupported {
        return why;
    }
    let holders = (logind_holders(conn, verb.inhibited_by(), over_own).await)
        .inspect_err(|e| log::warn!("logind: {e}"))
        .unwrap_or_default();
    if holders.is_empty() { why } else { Refused::Held(holders) }
}

/// A call that fails lets the end go ahead: the action itself reports.
async fn can(conn: &zbus::Connection, verb: Verb) -> Result<Password, Refused> {
    let reply = conn
        .call_method(Some(LOGIN1_NAME), LOGIN1_PATH, Some(LOGIN1_MANAGER), verb.can(), &())
        .await
        .and_then(|m| m.body().deserialize::<String>());
    match reply {
        Ok(answer) => {
            log::info!("session end: {} says {answer:?}", verb.can());
            match can_answer(&answer) {
                Ok(password) => Ok(password),
                Err(why) => Err(with_holders(conn, verb, false, why).await),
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
    if override_inhibitors { SKIP_INHIBITORS } else { 0 }
}

async fn call(verb: Verb, how: Run, interactive: bool) -> Option<Failed> {
    match zbus::Connection::system().await {
        Ok(conn) => call_on(&conn, verb, how, interactive).await,
        Err(e) => Some(Failed::Refused(Refused::Failed(e.to_string()))),
    }
}

async fn call_on(
    conn: &zbus::Connection,
    verb: Verb,
    how: Run,
    interactive: bool,
) -> Option<Failed> {
    // logind lets the owner's own block-weak hold through, so only a critical battery's call goes
    // on over a hold Reprise can see, or can't read, and some sleeps over the weak one.
    let over_own = how.by.over_own();
    if !how.override_inhibitors
        && let Some(why) = held_first(logind_holders(conn, verb.inhibited_by(), over_own).await)
    {
        return Some(Failed::Refused(why));
    }
    let call = async {
        let proxy: zbus::Proxy<'_> =
            zbus::Proxy::new(conn, LOGIN1_NAME, LOGIN1_PATH, LOGIN1_MANAGER).await?;
        let auth = match interactive {
            true => zbus::proxy::MethodFlags::ALLOW_INTERACTIVE_AUTH,
            false => zbus::proxy::MethodFlags::empty(),
        };
        let flags = logind_flags(how.override_inhibitors);
        proxy.call_with_flags::<_, _, ()>(verb.method(), auth, &(flags,)).await
    };
    let reply = reprisebus::polkit::asking(POWER_ASK_TIMEOUT, interactive, call);
    let e = reply.await.err()?;
    let dismissed = || interactive && reprisebus::polkit::dismissed();
    let Some(why) = failure(&e, dismissed) else {
        return Some(Failed::Dismissed);
    };
    Some(Failed::Refused(with_holders(conn, verb, over_own, why).await))
}

/// The refusal a call without the override meets before logind is asked, from logind's holds
/// on the action as `read`: any hold, or a list that could not be read.
fn held_first(read: zbus::Result<Vec<Holder>>) -> Option<Refused> {
    match read.inspect_err(|e| log::warn!("logind: {e}")) {
        Ok(held) if held.is_empty() => None,
        held => Some(Refused::Held(held.unwrap_or_default())),
    }
}

/// A failed logind call as a refusal; a dismissed password prompt is none.
fn failure(e: &zbus::Error, dismissed: impl FnOnce() -> bool) -> Option<Refused> {
    let refused = |name: &str| {
        name == "org.freedesktop.DBus.Error.AccessDenied"
            || name == "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired"
    };
    use reprisebus::polkit::Told;
    let told = reprisebus::polkit::told(e, refused, dismissed)?;
    Some(match (told, reprisebus::error::name(e).as_deref()) {
        (Told::NotAllowed, _) => Refused::NotAllowed,
        (_, Some("org.freedesktop.login1.BlockedByInhibitorLock")) => Refused::Held(Vec::new()),
        (_, Some("org.freedesktop.DBus.Error.Timeout")) => {
            Refused::Failed(reprisekit::kit_tr!("polkit-timed-out"))
        }
        (told, _) => Refused::Failed(reprisebus::told_text!(told)),
    })
}

/// Run a custom `[power]` command and wait for it. Only the command is waited for: a child it
/// leaves running (a locker started with `-f`) may hold its stderr open for as long as it runs,
/// so its stderr is read for at most `after_exit` once it exits.
fn run(cmd: &str, env: &crate::spawn::SessionEnv, after_exit: Duration) -> Option<Refused> {
    let Some(mut c) = crate::spawn::command(cmd, env, None) else {
        return Some(Refused::NotAllowed);
    };
    // The refusal is logged, and the whole line may hold a password.
    let program = crate::spawn::line_program(cmd).unwrap_or_else(|| "sh".into());
    crate::spawn::detach(&mut c);
    c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => return Some(Refused::Failed(not_started(&program, &e))),
    };
    let said = Arc::new(Mutex::new(Vec::new()));
    let (closed, on_close) = std::sync::mpsc::channel();
    if let Some(stderr) = child.stderr.take() {
        let said = Arc::clone(&said);
        reprisebus::thread::start("stderr-tail", move || {
            read_tail(stderr, &said);
            let _ = closed.send(());
        });
    }
    let status = child.wait();
    let _ = on_close.recv_timeout(after_exit);
    let said = lock(&said).clone();
    match status {
        Ok(s) if s.success() => None,
        Ok(s) => Some(Refused::Failed(command_failure(&program, &s, &said))),
        Err(e) => Some(Refused::Failed(not_started(&program, &e))),
    }
}

fn not_started(program: &str, e: &std::io::Error) -> String {
    tr!("pow-command-not-started", cmd = program, error = reprisekit::ioerr::start_why(e))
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
        let mut kept = lock(into);
        kept.extend_from_slice(&buf[..n]);
        let over = kept.len().saturating_sub(STDERR_KEPT);
        kept.drain(..over);
    }
}

/// The last line `program` wrote to stderr, else its exit status.
fn command_failure(program: &str, status: &std::process::ExitStatus, stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.lines().map(str::trim).rfind(|l| !l.is_empty()) {
        Some(line) => line.to_string(),
        None => tr!("pow-command-failed", cmd = program, status = status.to_string()),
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

/// [`programs`] over the open windows: windows of one pid are one program, named by its first
/// unowned window's title, else its app id. A window with no pid (an X11 client without
/// `_NET_WM_PID`) joins its owner's program, or is a program of its own.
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
        let name = if w.title.is_empty() { w.app_id.clone() } else { w.title.clone() };
        match out.iter_mut().find(|(at, _, _)| *at == k) {
            // An owned window names the program only until an unowned one comes.
            Some((_, p, named_by_owned)) => {
                if *named_by_owned && !owned {
                    p.name = name;
                    *named_by_owned = false;
                }
            }
            None => out.push((k, Program { pid: w.pid, app_id: w.app_id.clone(), name }, owned)),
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
    let mut rows: Vec<Row> =
        programs.iter().map(|p| Row { name: p.name.clone(), reason: String::new() }).collect();
    for h in holders {
        let window = programs.iter().position(|p| holds(h, p));
        match window {
            Some(i) if rows[i].reason.is_empty() || rows[i].reason == h.why => {
                rows[i].reason = h.why.clone();
            }
            _ => {
                let row = Row {
                    name: if h.shutdown_only { h.who.clone() } else { name_of(&h.who) },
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

pub(crate) fn prompt_index(state: &State) -> Option<usize> {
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

/// The open prompt, where it takes the keyboard that `w`, asked to close, leaves: no question is
/// next for it.
pub(crate) fn box_after(state: &State, w: WindowId) -> Option<usize> {
    let asked = state.ending.as_ref().is_some_and(|e| e.parting.has_asked(w));
    let question = || state.next_window().is_some_and(|q| is_question(state, q));
    prompt_index(state).filter(|_| asked && !question())
}

/// Whether the end is asking without the portal's answer, so the prompt lists every program.
fn unchecked_asking(e: &Ending) -> bool {
    matches!(e.stage, Stage::Asking { unchecked: true, .. })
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

/// The boxes that programs answered with and those that windows wait for ([`under_own_box`]), the
/// focused one last. A box of a program whose turn has not come ([`Parting::stays`]) is none.
fn questions(state: &State, e: &Ending) -> Vec<WindowId> {
    if e.parting.asked.is_empty() && e.unasked.is_empty() {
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

pub(crate) fn is_question(state: &State, w: WindowId) -> bool {
    state.ending.as_ref().is_some_and(|e| questions(state, e).contains(&w))
}

/// Whether a press on `w` may answer the end: a question, or a window asked to close, whose program
/// may ask inside it.
pub(crate) fn may_ask(state: &State, w: WindowId) -> bool {
    is_question(state, w) || state.ending.as_ref().is_some_and(|e| e.parting.has_asked(w))
}

/// Whether a key may be the second press on a Cancel, which would answer the window that got the
/// keyboard with it.
pub(crate) fn refuses_key(state: &State) -> bool {
    (state.unanswered.back)
        .is_some_and(|(w, at)| state.focused == Some(w) && at.elapsed() < CONSENT_ARM)
}

/// Whether `w` may ask inside it ([`silent`]) and never took the keyboard since it was asked to
/// close: keys meant for another program would answer it, so it gets none by itself.
pub(crate) fn left_to_user(state: &State, w: WindowId) -> bool {
    let unkeyed = |a: &Asked| state.win(w).is_some_and(|x| x.keyboard_seq == a.keyboard_seq);
    silent(state, w)
        && (state.ending.iter().flat_map(|e| &e.parting.asked))
            .any(|a| a.back.window == w && unkeyed(a))
}

/// Whether the program of `w`, asked to close, put up no box over it.
fn silent(state: &State, w: WindowId) -> bool {
    state.win(w).is_some_and(|x| x.may_ask_inside)
}

/// What comes in front as `w` goes ([`next_asking`]), and whether it is next for the keyboard,
/// which goes nowhere at one that may ask inside ([`left_to_user`]).
pub(crate) fn next_question(state: &State, w: WindowId) -> Option<(WindowId, bool)> {
    let e = state.ending.as_ref()?;
    let closed = e.parting.has_asked(w);
    if !closed && !questions(state, e).contains(&w) {
        return None;
    }
    // A question that goes may be followed by a Save As, which the keys typed by then are for.
    next_asking(state, e, |q| q != w)
        .map(|(q, question)| (q, closed && (question || left_to_user(state, q))))
}

/// The last used question in sight that `fits` takes, with true, else the last used window asked to
/// close whose program put up no box, as it may ask inside.
fn next_asking(
    state: &State,
    e: &Ending,
    fits: impl Fn(WindowId) -> bool,
) -> Option<(WindowId, bool)> {
    let questions = questions(state, e);
    let line =
        || (state.focus_order.iter().rev().copied()).filter(|&q| fits(q) && state.shown_here(q));
    let inside = |q: &WindowId| e.parting.has_asked(*q) && silent(state, *q);
    (line().find(|q| questions.contains(q)).map(|q| (q, true)))
        .or_else(|| line().find(inside).map(|q| (q, false)))
}

/// Puts the window that may ask inside it over the others, unless a question is in sight.
fn show_asking(state: &mut State) {
    let next = state.ending.as_ref().and_then(|e| next_asking(state, e, |_| true));
    let Some((w, false)) = next.filter(|&(w, _)| !state.lies_in_front(w)) else {
        return;
    };
    if let Some(x) = state.win_mut(w) {
        x.mapped_at = Some(Instant::now());
    }
    state.redraw_changed(|s| s.raise_over_focus(w));
}

/// The box of `questions` the process `pid` put up.
fn question_of(state: &State, questions: &[WindowId], pid: Option<i32>) -> Option<WindowId> {
    pid?;
    let over = |q: WindowId| state.owner(q).and_then(|o| state.client_pid(o));
    (questions.iter().rev()).find(|&&q| over(q) == pid || state.client_pid(q) == pid).copied()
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
        state.activate_listed(w);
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
    if !prompting(state) {
        return;
    }
    // A prompt waiting under a Welcome panel takes its rows once it opens.
    if state.dialogs.held.iter().any(is_prompt) {
        return;
    }
    // No box opens without an output, so the prompt is built once one arrives.
    if state.scene.outputs().is_empty() {
        return;
    }
    // The box moves off what comes in front, so not from under a press or a double click.
    let keyed = box_has_keys(state)
        && state.buttons_down == 0
        && !state.turns.input_within(state.double_click(), Instant::now());
    let was =
        (state.ending.as_mut()).is_some_and(|e| std::mem::replace(&mut e.parting.keyed, keyed));
    if prompt_index(state).is_none() || keyed && !was {
        show_asking(state);
    }
    let Some(e) = state.ending.as_ref() else {
        return;
    };
    let questions = questions(state, e);
    // The box a program has up that this one stands beside; also a Save As the user opened to save
    // what a row lists.
    let beside =
        (state.focused.filter(|&w| state.owner(w).is_some())).or(questions.last().copied());
    let (goal, critical, unchecked) = (e.goal, e.stage.critical(), unchecked_asking(e));
    let programs = listed_programs(state, e);
    let closed = closed(state, e);
    let question = questions.last().copied();
    let room = room_for(state, beside, &programs);
    let clear_of = room.and_then(|(w, _)| Some((w, state.win(w)?.geom.total)));
    let apps = &state.app_index;
    let name_of = |app_id: &str| {
        if app_id.is_empty() {
            return tr!("pow-app-unnamed");
        }
        reprisefs::apps::app_name(apps, app_id)
    };
    let mut rows = rows(&programs, &holding_now(e), name_of);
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
    for (r, p) in rows.iter_mut().zip(&programs) {
        if r.reason.is_empty() && question_of(state, &questions, p.pid).is_some() {
            r.reason = tr!("pow-asking");
        }
    }
    let mut fields =
        endsession::Fields { goal, rows, icon: None, critical, unchecked, closed, room: None };
    if crate::screenrecord::finishing(state) {
        fields.rows.push(Row {
            name: tr!("pow-screen-recording"),
            reason: tr!("pow-screen-recording-reason"),
        });
    }
    let listed: Vec<i32> = programs.iter().filter_map(|p| p.pid).collect();
    let mut gained = false;
    let mut came = None;
    if let Some(e) = state.ending.as_mut() {
        came = room.filter(|_| e.parting.clear_of != clear_of);
        e.parting.clear_of = clear_of;
        gained = listed.iter().any(|p| !e.listed.contains(p));
        e.listed = listed;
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
            let mut clear = came;
            let grows = state.dialogs.views[i].dialog.set_closed(closed);
            if grows {
                // The longer text must not grow over the question the box stands beside.
                clear = room.filter(|&(_, r)| came.is_some() || !state.dialog_covers(i, r));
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
            if clear.is_some_and(|(w, r)| state.clear_dialog_of(i, w, r))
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
            let waits = state.icons.waits();
            let scale = state.draw_scale_at(state.new_dialog_output().as_ref());
            fields.icon = warning_icon(state, scale);
            let waited = state.icons.waits() != waits;
            let mut d = crate::dialog::Dialog::end_session(&fields);
            if let Some((_, r)) = room {
                d.placement = crate::dialog::Placement::ClearOf(r);
            }
            // The keys go on to the question the user is answering.
            if question.is_some() && question == state.focused {
                state.open_dialog_behind(d);
            } else {
                state.open_dialog(d);
            }
            if let Some((i, (w, r))) = prompt_index(state).zip(room) {
                state.clear_dialog_of(i, w, r);
            }
            if waited {
                state.wait_for_icons(crate::icon::IconWaiter::SessionEnd);
            }
        }
    }
}

/// What the box leaves in sight, and whose: `beside`, a box a program put up, else the middle
/// of the front window of a listed program asked to close, which may ask inside its window.
fn room_for(
    state: &State,
    beside: Option<WindowId>,
    programs: &[Program],
) -> Option<(WindowId, Rect)> {
    if let Some(w) = beside {
        return state.win(w).map(|x| (w, x.frame_rect()));
    }
    let listed = |w: WindowId| {
        let pid = state.client_pid(w);
        pid.is_some() && programs.iter().any(|p| p.pid == pid)
    };
    let front = open_windows(state)
        .filter(|w| closing(state) && listed(w.id))
        .find(|w| state.lies_in_front(w.id))?;
    let r = front.frame_rect();
    let (w, h) = (r.width / 2, r.height / 2);
    Some((front.id, Rect::new(r.x + w / 2, r.y + h / 2, w, h)))
}

/// The prompt's picture at draw scale `scale` ([`crate::icon::unread_first`]): the warning sign,
/// else the question mark.
pub(crate) fn warning_icon(state: &mut State, scale: i32) -> Option<crate::raster::Canvas> {
    let names = ["dialog-warning", "dialog-question"];
    let px = crate::dialog::ICON_PX * scale;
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

/// A session bus connection of the poll's own, by whose name the portal knows the end. Its calls
/// and its handshake give up after [`CALL_TIMEOUT`]: zbus times out only the calls.
async fn connect() -> zbus::Result<zbus::Connection> {
    let b = zbus::connection::Builder::session();
    reprisebus::within(CALL_TIMEOUT, b.method_timeout(CALL_TIMEOUT).build()).await
}

async fn poll(
    tx: channel::Sender<Report>,
    end: async_channel::Receiver<ClosingStarted>,
    ask_portal: bool,
) {
    let mut asker = ask_portal.then(|| PortalAsker::new(connect));
    let mut failing = false;
    loop {
        // An end that does not ask the portal heeds no hold made through it.
        let portal = match &mut asker {
            Some(a) => a.holders().await,
            None => Ok(Vec::new()),
        };
        let logind = holds_on(Verb::PowerOff, false).await;
        let level = if failing { log::Level::Debug } else { log::Level::Warn };
        let portal = portal.inspect_err(|e| log::log!(level, "portal: {e}"));
        let logind = logind.inspect_err(|e| log::log!(level, "logind: {e}"));
        let (unchecked, logind_unread) = (portal.is_err(), logind.is_err());
        failing = unchecked || logind_unread;
        let holders = portal.into_iter().chain(logind).flatten().collect();
        if tx.send(Report { holders, unchecked, logind_unread }).is_err() {
            break;
        }
        if !heard_from_end(&end, asker.as_mut()).await {
            break;
        }
    }
    // However the end stopped (Cancel, gone on, dropped), even with a query in flight when it did.
    if let Some(c) = asker.as_ref().and_then(|a| a.conn.as_ref())
        && let Err(e) = portal_holders(c, Told::Over, false).await
    {
        log::warn!("portal: {e}");
    }
}

/// Whether a program tells the portal that it holds off a session end, as one with unsaved work
/// does. Blocks for [`PROMPT_AFTER`](machine::PROMPT_AFTER) at most; no answer by then is a no.
pub fn unsaved_work() -> bool {
    zbus::block_on(held_for_work(machine::PROMPT_AFTER, connect)).unwrap_or_else(|e| {
        log::warn!("lock: no word whether programs have unsaved work: {e}");
        false
    })
}

async fn held_for_work(
    limit: Duration,
    connect: impl AsyncFnMut() -> zbus::Result<zbus::Connection>,
) -> zbus::Result<bool> {
    // Its connection leaves the bus with it, and the portal moves its monitors back to running.
    let mut asker = PortalAsker::new(connect);
    reprisebus::within(limit, async {
        if !asker.holders().await?.is_empty() {
            return Ok(true);
        }
        // As a GTK program's hold can reach the portal just after its query-end answer.
        async_io::Timer::after(POLL).await;
        Ok(!asker.holders().await?.is_empty())
    })
    .await
}

/// logind's holds on `verb`.
async fn holds_on(verb: Verb, over_own: bool) -> zbus::Result<Vec<Holder>> {
    logind_holders(&reprisebus::system()?, verb.inhibited_by(), over_own).await
}

/// Waits up to [`POLL`] for word from the end; false once the end dropped its sender, even with a
/// word left unread. A closing moves `asker` on and returns at once, so the portal hears of it now.
async fn heard_from_end<C>(
    end: &async_channel::Receiver<ClosingStarted>,
    asker: Option<&mut PortalAsker<C>>,
) -> bool {
    match reprisebus::or_late(POLL, end.recv()).await {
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
    /// The end closes the programs.
    closing: bool,
}

impl<C: AsyncFnMut() -> zbus::Result<zbus::Connection>> PortalAsker<C> {
    fn new(connect: C) -> PortalAsker<C> {
        PortalAsker { connect, conn: None, closing: false }
    }

    async fn holders(&mut self) -> zbus::Result<Vec<Holder>> {
        let (conn, start) = match self.conn.take().filter(|c| !c.is_closed()) {
            Some(c) => (c, false),
            None => ((self.connect)().await?, true),
        };
        let told = if self.closing { Told::Closing } else { Told::Asking };
        portal_holders(self.conn.insert(conn), told, start).await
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

/// The logout inhibitors the portal holds. A portal that is gone starts, and with `start` its
/// frontend, whose programs then make their holds again; [`Told::Over`] starts neither.
async fn portal_holders(
    conn: &zbus::Connection,
    told: Told,
    start: bool,
) -> zbus::Result<Vec<Holder>> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    if told != Told::Over {
        let name = zbus::names::WellKnownName::try_from(FRONTEND)?;
        let started = match reprisebus::on_bus(conn, FRONTEND).await {
            Some(true) => Ok(()),
            _ if start => dbus.start_service_by_name(name, 0).await.map(drop),
            _ => Err(zbus::fdo::Error::NameHasNoOwner(FRONTEND.into())),
        };
        // dbus-broker answers a failed start as ServiceUnknown too, so only a frontend that is
        // not installed, which no program holds through, lets the query go on.
        if let Err(e) = started
            && (dbus.list_activatable_names().await)
                .map_or(true, |names| names.iter().any(|n| n.as_str() == FRONTEND))
        {
            return Err(e.into());
        }
    } else if !reprisebus::on_bus(conn, PORTAL).await.unwrap_or(false) {
        return Ok(Vec::new());
    }
    session_end_call(conn, told).await.map(portal_list)
}

/// The portal's `SessionEnd` answer to `told`.
async fn session_end_call(
    conn: &zbus::Connection,
    told: Told,
) -> zbus::Result<Vec<(String, String, u32)>> {
    let portal = zbus::Proxy::new(conn, PORTAL, PORTAL_PATH, SESSION_END).await?;
    match told {
        Told::Closing => portal.call("Closing", &()).await,
        Told::Asking => portal.call("Query", &(true,)).await,
        Told::Over => portal.call("Query", &(false,)).await,
    }
}

/// logind's [`blocks`].
async fn logind_holders(
    conn: &zbus::Connection,
    blocked: &str,
    over_own: bool,
) -> zbus::Result<Vec<Holder>> {
    let to = Some(LOGIN1_NAME);
    let call = conn.call_method(to, LOGIN1_PATH, Some(LOGIN1_MANAGER), "ListInhibitors", &());
    let reply = reprisebus::within(CALL_TIMEOUT, call).await?;
    Ok(blocks(&reply.body().deserialize::<Vec<Inhibitor>>()?, blocked, over_own))
}

/// The block and block-weak inhibitors in `list` that hold `blocked`; `over_own` leaves out the
/// weak ones of this user, which logind enforces on everybody else.
fn blocks(list: &[Inhibitor], blocked: &str, over_own: bool) -> Vec<Holder> {
    let own = rustix::process::getuid().as_raw();
    list.iter()
        .filter(|(what, _, _, mode, uid, _)| {
            (mode == "block" || mode == "block-weak" && !(over_own && *uid == own))
                && what.split(':').any(|w| w == blocked)
        })
        .take(HOLDERS_MAX)
        .map(|(_, who, why, ..)| holder_heard(who, why, true, None))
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

    const PLAIN: Run = Run {
        override_inhibitors: false,
        by: SleepBy::Person,
        wind_down_for: None,
        faded: false,
        updates: Updates::Leave,
    };
    use crate::dialog::DialogHit;
    use crate::harness::keys::*;
    use crate::power;
    use crate::window::tests::{above, stacking};
    use reprisekit::controls::form;
    use std::sync::atomic::AtomicUsize;

    /// A harness with icons from `root` and the session-end prompt open.
    fn prompted(root: &std::path::Path) -> crate::harness::Harness {
        let mut h = crate::icon::two_outputs("classic", root);
        prompt(&mut h);
        h
    }

    fn ending(goal: Goal, stage: Stage) -> Ending {
        Ending {
            goal,
            by_battery: false,
            cmd: None,
            into: None,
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
            stage,
            password: Password::No,
            unasked: Vec::new(),
            parting: Parting::default(),
        }
    }

    /// Opens the session-end prompt.
    fn prompt(h: &mut crate::harness::Harness) {
        h.state.ending = Some(ending(Goal::LogOff, closing(machine::Mode::Prompted)));
        sync_prompt(&mut h.state);
    }

    /// The open prompt's picture.
    fn picture(h: &crate::harness::Harness) -> Option<crate::raster::Canvas> {
        use reprisekit::controls::form::Control;
        let i = prompt_index(&h.state).expect("the prompt");
        let page = h.state.dialogs.views[i].dialog.form()?.open_page();
        match page.control("icon")? {
            Control::Picture { canvas, .. } => canvas.clone(),
            _ => None,
        }
    }

    #[test]
    fn a_restart_into_sets_its_target_first_and_clears_it_when_the_reboot_fails() {
        let f = crate::restartinto::tests::logind("yes", "yes", &[]);
        let mut rebooted = false;
        let failed = restart_into(&f.client, &target_b(), false, &ticket(false), || {
            rebooted = true;
            Some(Failed::Refused(Refused::Unsupported))
        });
        assert!(rebooted);
        assert_eq!(failed, Some(Failed::Refused(Refused::Unsupported)));
        assert_eq!(*f.set.lock().unwrap(), ["entry \"b.conf\"", "entry \"\""]);
        f.set.lock().unwrap().clear();
        assert_eq!(restart_into(&f.client, &target_b(), false, &ticket(false), || None), None);
        assert_eq!(*f.set.lock().unwrap(), ["entry \"b.conf\""], "a reboot under way keeps it");
    }

    #[test]
    fn a_restart_into_an_entry_clears_a_firmware_setup_set_elsewhere_which_would_win_over_it() {
        let f = crate::restartinto::tests::logind("yes", "yes", &[]);
        f.hold("a.conf", true);
        let into = |b: BootTarget| restart_into(&f.client, &b, false, &ticket(false), || None);
        assert_eq!(into(target_b()), None);
        assert_eq!(*f.set.lock().unwrap(), ["firmware false", "entry \"b.conf\""]);
        f.set.lock().unwrap().clear();
        assert_eq!(into(BootTarget::firmware(false)), None);
        assert_eq!(*f.set.lock().unwrap(), ["firmware true"], "an entry stays for later");
        let f = crate::restartinto::tests::logind_asking_to_clear();
        f.hold("", true);
        let failed =
            restart_into(&f.client, &target_b(), false, &ticket(false), || panic!("no reboot"));
        assert_eq!(failed, Some(Failed::Refused(Refused::NotAllowed)));
        assert!(f.set.lock().unwrap().is_empty());
    }

    #[test]
    fn a_target_clears_without_a_prompt_once_its_reboot_was_dismissed_or_given_up_on() {
        for (given_up, why) in
            [(false, Failed::Dismissed), (true, Failed::Refused(Refused::Unsupported))]
        {
            let f = crate::restartinto::tests::logind_asking_to_clear();
            let t = ticket(false);
            let failed = restart_into(&f.client, &target_b(), true, &t, || {
                t.newest.fetch_add(u64::from(given_up), Ordering::SeqCst);
                Some(why.clone())
            });
            assert_eq!(failed, Some(why));
            assert_eq!(*f.set.lock().unwrap(), ["entry \"b.conf\""], "given up on: {given_up}");
        }
    }

    #[test]
    fn a_sleep_while_the_session_quits_asks_for_no_password() {
        let mut h = fading();
        let faded = |h: &mut crate::harness::Harness| {
            ATTEMPTED.with_borrow_mut(Vec::clear);
            sleep(&mut h.state, Act::StandBy, "true".into());
            ATTEMPTED.with_borrow(|a| a[0].faded)
        };
        assert!(!faded(&mut h));
        quit(&mut h.state);
        assert!(faded(&mut h));
        crate::crash::not_ending();
    }

    #[test]
    fn an_end_joining_one_under_way_keeps_its_password_but_not_its_target() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(Ending {
            cmd: Some("true".into()),
            into: Some(target_b()),
            password: Password::Yes,
            ..ending(Goal::Restart, closing(machine::Mode::Waiting))
        });
        begin(&mut h.state, Goal::TurnOff, Some("true".into()), Origin::Desktop);
        let e = h.state.ending.as_ref().expect("the end under way");
        assert_eq!((e.goal, &e.into, e.password), (Goal::TurnOff, &None, Password::Yes));
        assert_eq!(Password::OverInhibitors.or(Password::No), Password::OverInhibitors);
        assert_eq!(Password::No.or(Password::Yes), Password::Yes);
    }

    #[test]
    fn an_end_taking_over_an_install_keeps_only_its_own_choice_and_log_off_installs_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(Ending {
            cmd: Some("true".into()),
            updates: Updates::Install,
            ..ending(Goal::Restart, closing(machine::Mode::Waiting))
        });
        begin_into(&mut h.state, "true".into(), target_b(), Updates::Leave);
        let updates = |h: &crate::harness::Harness| h.state.ending.as_ref().unwrap().updates;
        assert_eq!(updates(&h), Updates::Leave, "a Restart Into installs nothing");
        begin_into(&mut h.state, "true".into(), target_b(), Updates::Install);
        assert_eq!(updates(&h), Updates::Leave, "not even asked to");
        h.state.ending.as_mut().unwrap().updates = Updates::Install;
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        assert_eq!(updates(&h), Updates::Leave);
        let e = h.state.ending.as_mut().unwrap();
        (e.updates, e.stage) = (Updates::Install, closing(machine::Mode::Waiting));
        begin_critical(&mut h.state, Act::TurnOff);
        assert_eq!(updates(&h), Updates::Leave, "nor a critical battery");
    }

    #[test]
    fn a_session_end_whose_check_does_not_start_is_refused() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.fsjobs.refuse_threads = true;
        let open = dialogs(&h);
        begin_into(&mut h.state, "true".into(), target_b(), Updates::Leave);
        assert!(h.state.ending.is_none());
        assert_eq!(dialogs(&h), open + 1, "the refusal's box");
    }

    #[test]
    fn a_failed_reboot_clears_its_target_with_the_password_prompt_the_set_had() {
        let f = crate::restartinto::tests::logind_asking_to_clear();
        let unsupported = || Some(Failed::Refused(Refused::Unsupported));
        assert_eq!(
            restart_into(&f.client, &target_b(), true, &ticket(false), unsupported),
            Some(Failed::Refused(Refused::Unsupported))
        );
        assert_eq!(f.held.lock().unwrap().entry, "");
        let kept = restart_into(&f.client, &target_b(), false, &ticket(false), unsupported);
        assert_eq!(kept, Some(Failed::Refused(Refused::Unsupported)));
        assert_eq!(f.held.lock().unwrap().entry, "b.conf");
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
        assert_eq!((e.into.clone(), e.updates), (Some(target_b()), Updates::Skip));
    }

    #[test]
    fn an_install_polkit_would_prompt_for_asks_before_the_fade_and_one_it_refuses_is_refused_up_front()
     {
        assert_eq!(with_trigger(Password::No, Verdict::Allowed), Ok(Password::No));
        assert_eq!(with_trigger(Password::OverInhibitors, Verdict::Prompts), Ok(Password::Yes));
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
        let lock = Refused::Stays(Some(Box::new(Refused::Failed(tr!("pow-lock-failed")))));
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
        h.state.ending = Some(ending(Goal::LogOff, closing(machine::Mode::Waiting)));
        let open = dialogs(&h);
        begin_updates(&mut h.state, Goal::TurnOff, "true".into(), Updates::Install);
        let e = h.state.ending.as_ref().expect("the end under way");
        assert_eq!((e.goal, e.updates), (Goal::LogOff, Updates::Leave));
        assert_eq!(dialogs(&h), open + 1, "the refusal's box");
        begin_updates(&mut h.state, Goal::TurnOff, "true".into(), Updates::Skip);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!((e.goal, e.updates), (Goal::TurnOff, Updates::Skip), "asks nothing");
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
        let texts: Vec<_> =
            (h.state.dialogs.views.iter().skip(open)).map(|v| v.dialog.text.clone()).collect();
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
        h.state.ending = Some(ending(Goal::LogOff, closing(machine::Mode::Waiting)));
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
                Some(reprisebus::offline::Status { prepared: true, triggered: true })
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
        crate::crash::ending();
        h.state.session.kept = true;
        late(&mut h.state, id, Act::Restart, Updates::Install, false);
        let withdrawn = bus.0.load(Ordering::SeqCst);
        assert_eq!(withdrawn, 1, "its prompts are withdrawn, a retry's prompt is not");
        let d = &h.state.dialogs.views.last().expect("the refusal").dialog;
        assert_eq!(
            d.text,
            "Reprise could not restart the computer.\n\nIt had not happened after 2 minutes.\n\n\
             Updates will install the next time the computer starts."
        );
        assert!(crate::crash::is_ending() && h.state.session.kept, "it may still go through");
        crate::crash::not_ending();
    }

    /// Attempt 1, given up on when `given_up`.
    fn ticket(given_up: bool) -> Ticket {
        Ticket { id: 1, newest: Arc::new(AtomicU64::new(if given_up { 2 } else { 1 })) }
    }

    fn target_b() -> BootTarget {
        BootTarget { entry: Some("b.conf".into()), title: "B".into(), password: false }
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
        begin(&mut h.state, Goal::Restart, Some("true".into()), Origin::Desktop);
        assert!(h.state.ending.is_none());
        sleep(&mut h.state, Act::StandBy, "true".into());
        assert!(h.state.powering.busy(), "Stand By did not run and answer");
        answered(&mut h.state, id, Act::Restart, PLAIN, Some(Failed::Dismissed));
        assert!(!h.state.powering.busy());
        begin(&mut h.state, Goal::Restart, Some("true".into()), Origin::Desktop);
        assert!(h.state.ending.is_some(), "a Restart once it answered");
    }

    #[test]
    fn log_off_gives_up_the_power_action_under_way() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        assert!(h.state.ending.as_ref().is_some_and(|e| e.goal == Goal::LogOff));
        assert!(!h.state.powering.busy());
        let open = dialogs(&h);
        answered(
            &mut h.state,
            id,
            Act::StandBy,
            PLAIN,
            Some(Failed::Refused(Refused::Unsupported)),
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
            Act::TurnOff,
            Run { wind_down_for: Some(Goal::TurnOff), ..PLAIN },
            Some(Failed::Dismissed),
        );
        assert!(h.state.session_fade.darkens());
    }

    #[test]
    fn quitting_during_a_turn_off_fade_runs_no_power_command_on_a_repeat_sigint() {
        let off = |h: &mut crate::harness::Harness| {
            go_on(
                &mut h.state,
                Goal::TurnOff,
                Some("true".into()),
                None,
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
        assert_eq!(ATTEMPTED.with_borrow(Vec::len), 1);

        let mut h = fading();
        ATTEMPTED.with_borrow_mut(Vec::clear);
        off(&mut h);
        quit(&mut h.state);
        crate::sessionfade::cut_out(&mut h.state);
        assert!(h.state.session_fade.darkens(), "the screen stays black");
        assert_eq!(ATTEMPTED.with_borrow(Vec::len), 0);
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
        h.state.session.lists.apps = vec![crate::session::SavedApp {
            app_id: "foot".into(),
            entry: "foot.desktop".into(),
            windows: vec![Default::default()],
        }];
        go_on(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            None,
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
        crate::harness::clock::advance(ANSWER_WITHIN);
        h.until("the desktop", |s| !s.session_fade.darkens());
        assert_eq!(dialogs(&h), 1);
        assert!(!crate::crash::is_ending() && !h.state.session.kept);
        crate::session::save(&mut h.state);
        assert_eq!(h.state.session.lists.apps.len(), 1, "the empty desktop leaves the list");
        assert!(sleeps(&mut h));

        let id = h.state.powering.begin();
        answered(&mut h.state, id, Act::TurnOff, PLAIN, None);
        assert!(h.state.powering.done.is_some());
        quit(&mut h.state);
        assert!(h.state.powering.done.is_none(), "the session ends after all");
        crate::crash::not_ending();
    }

    #[test]
    fn an_empty_power_command_is_refused_with_every_program_open() {
        for critical in [false, true] {
            let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
            h.map_titled(&mut c, "org.example.Writer", "Report", (400, 300));
            h.state.config.power.poweroff = " ".into();
            match critical {
                true => begin_critical(&mut h.state, Act::TurnOff),
                false => begin(&mut h.state, Goal::TurnOff, Some(String::new()), Origin::Desktop),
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
        h.state.config.power.hibernate = "true".into();
        ATTEMPTED.with_borrow_mut(Vec::clear);
        h.state.powering.begin();
        begin_critical(&mut h.state, Act::Hibernate);
        assert_eq!(ATTEMPTED.with_borrow(Vec::len), 1, "a Hibernate");
        let id = h.state.powering.begin();
        begin_critical(&mut h.state, Act::TurnOff);
        assert!(h.state.ending.as_ref().is_some_and(|e| e.stage.critical()));
        let open = dialogs(&h);
        answered(
            &mut h.state,
            id,
            Act::Restart,
            PLAIN,
            Some(Failed::Refused(Refused::Unsupported)),
        );
        assert_eq!(dialogs(&h), open);
        let critical = h.state.powering.begin();
        answered(&mut h.state, id, Act::Restart, PLAIN, None);
        assert!(h.state.powering.busy(), "the old answer leaves the critical attempt {critical}");
    }

    #[test]
    fn a_charger_stops_a_turn_off_that_only_the_critical_battery_asked_for() {
        type Begin = fn(&mut State);
        let battery: Begin = |s| begin_critical(s, Act::TurnOff);
        let person: Begin = |s| begin(s, Goal::TurnOff, Some("false".into()), Origin::Desktop);
        let rows: [(&str, &[Begin], bool); 4] = [
            ("the battery's", &[battery], true),
            ("a person's", &[person], false),
            ("a person's, then the battery's", &[person, battery], false),
            ("the battery's, then a person's", &[battery, person], false),
        ];
        for (row, begun, stops) in rows {
            let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
            crate::fsjobs::setup(&mut h.state);
            h.map_titled(&mut c, "org.example.Writer", "Report", (400, 300));
            h.state.config.power.poweroff = "false".into();
            power::report(&mut h.state, power::Report::OnBattery(true));
            begun.iter().for_each(|b| b(&mut h.state));
            assert!(h.state.ending.is_some(), "{row}");
            power::report(&mut h.state, power::Report::OnBattery(false));
            assert_eq!(h.state.ending.is_none(), stops, "{row}");
            let told = crate::notifyview::last_own_text(&h.state).map(|(title, _)| title);
            assert_eq!(told, stops.then(|| tr!("pow-stays-on")), "{row}");
            assert_eq!(open_windows(&h.state).count(), 1, "{row}");
        }
    }

    #[test]
    fn a_power_action_with_no_answer_in_time_is_refused_and_given_up() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        let open = dialogs(&h);
        crate::crash::ending();
        h.state.session.kept = true;
        late(&mut h.state, id, Act::Restart, Updates::Leave, false);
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
            Act::Restart,
            PLAIN,
            Some(Failed::Refused(Refused::Unsupported)),
        );
        assert_eq!(dialogs(&h), open + 1, "the late answer shows nothing");
        let next = h.state.powering.begin();
        late(&mut h.state, id, Act::Restart, Updates::Leave, false);
        assert!(h.state.powering.busy(), "the old deadline leaves attempt {next}");
        assert_eq!(reason(Act::Restart, &Refused::Late), "It had not happened after 2 minutes.");
    }

    #[test]
    fn a_custom_sleep_command_past_the_deadline_holds_nothing_back_and_still_reports() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let id = h.state.powering.begin();
        let open = dialogs(&h);
        late(&mut h.state, id, Act::StandBy, Updates::Leave, true);
        assert_eq!(dialogs(&h), open, "no box at the deadline");
        assert!(!h.state.powering.busy());
        let next = h.state.powering.begin();
        let failed = Some(Failed::Refused(Refused::Failed("no locker".into())));
        answered(&mut h.state, id, Act::StandBy, PLAIN, failed.clone());
        assert_eq!(dialogs(&h), open + 1, "a failure after it still shows");
        assert!(h.state.powering.busy(), "attempt {next} is under way");
        late(&mut h.state, next, Act::StandBy, Updates::Leave, true);
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        let shown = dialogs(&h);
        answered(&mut h.state, next, Act::StandBy, PLAIN, failed);
        assert_eq!(dialogs(&h), shown, "Log Off gave it up");
    }

    #[test]
    fn a_lingering_sleep_command_failing_after_a_turn_off_began_brings_nothing_back() {
        let mut h = fading();
        let id = h.state.powering.begin();
        late(&mut h.state, id, Act::StandBy, Updates::Leave, true);
        go_on(
            &mut h.state,
            Goal::TurnOff,
            Some("true".into()),
            None,
            Updates::Leave,
            false,
            Password::No,
            false,
        );
        assert!(h.state.session_fade.fading_out());
        let failed = Some(Failed::Refused(Refused::Failed("no locker".into())));
        answered(&mut h.state, id, Act::StandBy, PLAIN, failed);
        assert!(h.state.session_fade.fading_out());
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
        attempt(&mut h.state, Act::Restart, "true".into(), None, PLAIN);
        assert!(!h.state.powering.busy());
        assert!(!crate::crash::is_ending());
        assert_eq!(dialogs(&h), open + 1);
    }

    #[test]
    fn a_panicking_power_action_still_answers() {
        assert_eq!(unpanicked(|| panic!("a bug")), Some(Failed::Refused(Refused::Internal)));
        assert_eq!(unpanicked(|| None), None);
    }

    #[test]
    fn a_restart_into_given_up_on_before_its_reboot_clears_its_target() {
        let f = crate::restartinto::tests::logind("yes", "yes", &[]);
        let failed =
            restart_into(&f.client, &target_b(), false, &ticket(true), || panic!("no reboot"));
        assert_eq!(failed, Some(Failed::Dismissed));
        assert_eq!(*f.set.lock().unwrap(), ["entry \"b.conf\"", "entry \"\""]);
    }

    #[test]
    fn a_guarded_restart_target_asks_for_the_password_up_front() {
        let up_front = |p: Password, guarded| p.with(Some(&BootTarget::firmware(guarded)));
        assert_eq!(up_front(Password::No, true), Password::Yes);
        assert_eq!(up_front(Password::No, false), Password::No);
        assert_eq!(Password::OverInhibitors.with(None), Password::OverInhibitors);
    }

    #[test]
    fn a_refused_restart_target_reboots_nothing() {
        let f = crate::restartinto::tests::logind("no", "no", &[]);
        let target =
            BootTarget { entry: Some("b.conf".into()), title: "B".into(), password: false };
        let failed =
            restart_into(&f.client, &target, false, &ticket(false), || panic!("no reboot"));
        assert_eq!(failed, Some(Failed::Refused(Refused::NotAllowed)));
        assert!(f.set.lock().unwrap().is_empty());
    }

    #[test]
    fn a_restart_target_is_asked_about_again_before_anything_closes() {
        let f = crate::restartinto::tests::logind("challenge", "na", &["a.conf"]);
        let entry = |id: &str| BootTarget {
            entry: Some(id.into()),
            title: id.to_uppercase(),
            password: false,
        };
        let now = zbus::block_on(target_now(&f.client, entry("a.conf")));
        assert_eq!(now.map(|b| b.password), Ok(true), "the password logind asks for now");
        assert_eq!(
            zbus::block_on(target_now(&f.client, entry("b.conf"))),
            Err(Refused::Failed("\"B.CONF\" is no longer a boot entry.".into()))
        );
        let firmware = BootTarget { entry: None, title: "Firmware Setup".into(), password: false };
        assert_eq!(zbus::block_on(target_now(&f.client, firmware)), Err(Refused::Unsupported));
        assert!(f.set.lock().unwrap().is_empty());
    }

    #[test]
    fn the_warning_icon_is_drawn_at_the_scale_of_the_prompts_output() {
        use smithay::output::Scale;
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = crate::icon::two_outputs("classic", &root);
        let one = (h.state.scene.outputs().iter()).find(|o| o.name() == "TEST-1").cloned().unwrap();
        let rescale = |h: &mut crate::harness::Harness, s| {
            one.change_current_state(None, None, Some(s), None);
            h.state.update_layout();
            crate::icon::land(h);
        };
        let width = |h: &crate::harness::Harness| picture(h).map(|c| c.width);
        h.pointer_to(100.0, 100.0);
        rescale(&mut h, Scale::Fractional(1.5));
        h.state.ending = Some(ending(Goal::LogOff, closing(machine::Mode::Prompted)));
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
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = crate::icon::two_outputs("classic", &root);
        let one = (h.state.scene.outputs().iter()).find(|o| o.name() == "TEST-1").cloned().unwrap();
        let rescale = |h: &mut crate::harness::Harness, s| {
            h.rescale(&one, f64::from(s));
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
            assert!(red_at(&h, px), "at {scale} the icon shown before stands in at {px} px");
            crate::icon::land(&mut h);
            assert!(red_at(&h, px), "and the icon at {scale} once it lands");
        }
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
        h.state.ending = Some(ending(Goal::LogOff, closing(machine::Mode::Prompted)));
        sync_prompt(&mut h.state);
        sync_prompt(&mut h.state);
        assert_eq!(prompt_index(&h.state), None, "not over the panel");
        assert!(h.state.dialog_is_modal());
        assert_eq!(h.state.dialogs.held.len(), 1);
        h.state.close_dialog_at(0);
        assert!(prompt_index(&h.state).is_some());
    }

    #[test]
    fn with_no_output_the_prompt_is_built_once_one_arrives() {
        use reprisekit::icontheme::{IconCache, IconTheme};
        let root = crate::icon::svg_theme(&["dialog-warning"], &[]);
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
        h.state.ending = Some(ending(Goal::LogOff, closing(machine::Mode::Prompted)));
        for _ in 0..3 {
            tick(&mut h.state);
        }
        assert!(
            !crate::icon::waits_on(&h, crate::icon::IconWaiter::SessionEnd),
            "no prompt is built while no output can show it"
        );
        h.output("TEST-1", 1024, 768);
        tick(&mut h.state);
        assert!(prompt_index(&h.state).is_some(), "up once an output arrives");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_close_box_on_the_prompt_cancels_the_session_end() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.ending = Some(ending(Goal::LogOff, closing(machine::Mode::Prompted)));
        sync_prompt(&mut h.state);
        crate::consent::tests::arm(&mut h);
        let i = prompt_index(&h.state).expect("the prompt");
        h.click_dialog_close(i);
        assert!(h.state.ending.is_none());
        tick(&mut h.state);
        assert_eq!(prompt_index(&h.state), None);
    }

    #[test]
    fn the_prompt_takes_no_bare_letter_as_end_now_and_alt_n_presses_it() {
        use crate::consent::tests::{arm, tap};
        use crate::inputproto::InputSource::Physical;
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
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
        assert!(matches!(stage(&h), Some(Stage::Closing { .. })), "Alt+N answers End Now");
    }

    #[test]
    fn a_click_on_the_prompts_title_takes_the_keyboard_back_from_a_window() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let w = h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (200, 150));
        asking(&mut h, Goal::Restart);
        hear(&mut h.state, vec![job()]);
        let i = prompt_index(&h.state).expect("the prompt");
        let id = h.state.dialogs.views[i].id;
        assert_eq!(h.state.active_dialog_id(), Some(id));
        h.state.focus_window(w.id);
        assert_eq!(h.state.active_dialog_id(), None, "Notepad took it");
        let i = prompt_index(&h.state).unwrap();
        let v = &h.state.dialogs.views[i];
        let cap = v.layout.caption;
        let (x, y) = (v.x + cap.x + 30, v.y + cap.y + cap.height / 2);
        h.click(f64::from(x), f64::from(y));
        assert_eq!(h.state.active_dialog_id(), Some(id));
        let top = h.state.dialogs.views.last().map(|v| v.id);
        assert_eq!(top, Some(id), "and raises the prompt");
    }

    /// A point on the prompt's End Now.
    fn end_now_at(h: &crate::harness::Harness) -> (f64, f64) {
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
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let w = h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (200, 150));
        asking(&mut h, Goal::Restart);
        hear(&mut h.state, vec![job()]);
        let up = stage(&h);
        h.state.focus_window(w.id);
        let at = end_now_at(&h);
        just_opened(&mut h);
        crate::access::click(&mut h.state, at, LEFT);
        assert!(h.state.active_dialog_id().is_some(), "it gives the box the keyboard");
        assert_eq!(stage(&h), up, "and answers nothing");
        crate::access::click(&mut h.state, at, LEFT);
        h.click(at.0, at.1);
        assert_eq!(stage(&h), up, "a second press inside the arm answers nothing");
        crate::consent::tests::arm(&mut h);
        crate::access::click(&mut h.state, at, LEFT);
        assert!(matches!(stage(&h), Some(Stage::Parting { .. })));
    }

    #[test]
    fn a_warning_icon_that_never_decodes_gives_way_to_the_question_mark() {
        let root = crate::icon::svg_theme(&["dialog-question"], &["dialog-warning"]);
        let mut h = prompted(&root);
        let blank = picture(&h).expect("a stand-in in the picture's place");
        assert!(blank.pixels.iter().all(|&p| p == 0));
        crate::icon::land(&mut h);
        assert!(
            picture(&h).is_some_and(|c| crate::icon::red(&c)),
            "the question mark shows once the warning sign fails"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn win(id: u32, pid: Option<i32>, app: &str, title: &str, owner: Option<u32>) -> Shown<u32> {
        Shown { id, pid, app_id: app.into(), title: title.into(), owner }
    }

    fn holder(who: &str, why: &str, shutdown_only: bool) -> Holder {
        Holder { who: who.into(), why: why.into(), shutdown_only, pid: None }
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
        assert_eq!(names, ["Untitled - Notepad", "foot", "No pid", "No pid either"]);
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
        let got =
            rows(
                &programs,
                &holders,
                |id| {
                    if id.is_empty() { "A program".into() } else { id.into() }
                },
            );
        let pairs: Vec<(&str, &str)> =
            got.iter().map(|r| (r.name.as_str(), r.reason.as_str())).collect();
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
        use crate::screenrecord::{Part, Recording, Target};
        let mut h = crate::harness::Harness::new();
        let output = h.output("TEST-1", 1024, 768);
        h.state.recording = Some(Recording::stopped(Target { output, part: Part::Screen }));
        h.state.ending = Some(Ending {
            holders: Some(Vec::new()),
            ..ending(Goal::LogOff, closing(machine::Mode::Prompted))
        });
        tick(&mut h.state);
        assert!(h.state.ending.is_some(), "held");
        let i = prompt_index(&h.state).expect("the prompt");
        let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        let row = Row {
            name: "Screen recording".into(),
            reason: "Finishing the screen recording".into(),
        };
        assert!(endsession::set_rows(form, &[row]) == Refill::Same, "its one row");
        h.state.recording = None;
        tick(&mut h.state);
        assert!(h.state.ending.is_none(), "it ends once the file is closed");
    }

    #[test]
    fn a_window_whose_process_holds_off_log_off_is_asked_to_close_once_it_lets_go() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.explorer", "Copying...", (300, 200));
        let w = h.state.windows[0].id;
        let copying = Holder {
            who: String::new(),
            why: "Copying files".into(),
            shutdown_only: false,
            pid: h.state.client_pid(w),
        };
        h.state.ending = Some(Ending {
            holders: Some(vec![copying]),
            unasked: vec![w],
            ..ending(Goal::LogOff, closing(machine::Mode::Prompted))
        });
        ask_windows(&mut h.state);
        tick(&mut h.state);
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty(), "the copy's window stays open");
        let i = prompt_index(&h.state).expect("the prompt");
        let form = h.state.dialogs.views[i].dialog.end_session_form().unwrap();
        let row = Row { name: "Copying...".into(), reason: "Copying files".into() };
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
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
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
            holders: Some(vec![copying]),
            unasked,
            ..ending(Goal::LogOff, closing(machine::Mode::Prompted))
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
    fn a_window_under_a_modal_box_of_its_program_is_asked_once_the_box_is_gone() {
        let app = "reprise.notepad";
        for whose in ["modal", "not said to be modal", "another program's"] {
            let (mut h, mut c, notepad) =
                crate::harness::Harness::new().screen_and_window(app, 400, 300);
            let mut portal = h.connect_as(OTHER);
            let second = h.map_titled(&mut c, app, "", (400, 300));
            let find = h.map_dialog(&mut c, app, Some(notepad), "", (200, 100));
            let over = match whose {
                "modal" => h.map_modal(&mut c, app, find, (300, 120)),
                "not said to be modal" => h.map_dialog(&mut c, app, Some(find), "", (300, 120)),
                _ => {
                    let chooser = h.map_modal_of(&mut portal, "reprise.portal", None, (300, 120));
                    h.import_parent(chooser, find);
                    h.map_modal(&mut portal, "reprise.portal", chooser, (200, 60))
                }
            };
            h.state.ending = Some(Ending {
                holders: Some(Vec::new()),
                unasked: vec![notepad.id, second.id, find.id, over.id],
                ..ending(Goal::LogOff, closing(machine::Mode::Waiting))
            });
            let mut ask = |c: &mut crate::harness::TestClient| {
                ask_windows(&mut h.state);
                h.roundtrip(c);
                c.side.closes.clone()
            };
            let under = vec![notepad.shell, second.shell, find.shell];
            let (first, last) = match whose {
                "modal" => (vec![], under),
                "not said to be modal" => {
                    let all = [under, vec![over.shell]].concat();
                    (all.clone(), all)
                }
                _ => (under.clone(), under),
            };
            assert_eq!(ask(&mut c), first, "{whose}");
            let owner = if whose == "another program's" { &mut portal } else { &mut c };
            owner.destroy(over);
            ask(owner);
            assert_eq!(ask(&mut c), last, "{whose}, gone");
            assert_eq!(ask(&mut c), last, "{whose}, once");
        }
    }

    #[test]
    fn a_program_with_a_box_open_before_the_log_off_is_listed_and_asked_once_it_is_gone() {
        for cancelled in [false, true] {
            let (mut h, mut c, [_, letter]) = two_programs();
            let font = h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (300, 100));
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            feed(&mut h.state, Event::Deadline);
            let row = Row { name: "Letter".into(), reason: "It is asking you a question".into() };
            assert!(listed(&mut h, &[row]));
            if cancelled {
                cancel_and_log_off(&mut h, |_| {});
            } else {
                feed(&mut h.state, Event::Start { critical: false });
            }
            assert_eq!(closes(&mut h, &mut c), [0, 0], "cancelled: {cancelled}");
            c[1].destroy(font);
            h.roundtrip(&mut c[1]);
            hear(&mut h.state, Vec::new());
            assert_eq!(closes(&mut h, &mut c), [0, 1], "cancelled: {cancelled}");
            feed(&mut h.state, Event::Start { critical: false });
            assert_eq!(closes(&mut h, &mut c), [0, 1], "once, cancelled: {cancelled}");
        }
    }

    #[test]
    fn a_log_off_ends_the_session_for_the_crash_hook_before_its_fade() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.lock.helpers.finger = |_| None;
        crate::lockview::lock(&mut h.state);
        assert!(!crate::crash::is_ending());
        begin(&mut h.state, Goal::LogOff, None, Origin::Desktop);
        assert!(h.state.session_fade.fading_out());
        assert!(crate::crash::is_ending(), "a panic in the fade ends the process");
    }

    #[test]
    fn a_committed_log_off_with_a_client_tells_it_the_session_logged_off() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        go_on(&mut h.state, Goal::LogOff, None, None, Updates::Leave, false, Password::No, false);
        assert_eq!(h.state.ended_clients, [crate::console::ClientsEnd::LoggedOff]);

        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        go_on(&mut h.state, Goal::LogOff, None, None, Updates::Leave, false, Password::No, false);
        assert!(h.state.ended_clients.is_empty(), "no client to tell");
        assert!(h.state.session_fade.fading_out());
    }

    #[test]
    fn a_log_off_tells_a_view_only_client_of_this_sessions_remote_desktop_server() {
        let told = &[crate::console::ClientsEnd::LoggedOff][..];
        for (what, others, goal, cmd, told) in [
            ("log off", false, Goal::LogOff, None, told),
            ("log off beside the session that has the server", true, Goal::LogOff, None, &[]),
            // The server hears of a Turn Off from logind, once nothing can refuse it any more.
            ("turn off", false, Goal::TurnOff, Some("true".into()), &[]),
        ] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            h.state.env.defers_user_units = others;
            crate::standby::rdp_changed(&mut h.state, true);
            assert_eq!(h.state.standby.rdp_on(), !others, "{what}");
            assert!(!h.state.remote_controlled());
            go_on(&mut h.state, goal, cmd, None, Updates::Leave, false, Password::No, false);
            assert_eq!(h.state.ended_clients, told, "{what}");
        }
    }

    #[test]
    fn a_log_off_beside_another_reprise_session_leaves_the_shared_portal_running() {
        let alone = crate::spawn::SessionEnv::default();
        let log_off = Goal::LogOff;
        assert!(asks_portal(&alone, log_off, || false));
        assert!(
            !asks_portal(&alone, log_off, || true),
            "a session another one started beside leaves it"
        );
        let deferring = crate::spawn::SessionEnv { defers_user_units: true, ..alone };
        assert!(!asks_portal(&deferring, log_off, || true), "a deferring one leaves it");
        for goal in [Goal::TurnOff, Goal::Restart] {
            assert!(asks_portal(&deferring, goal, || true), "{goal:?} ends them all");
        }
    }

    #[test]
    fn the_end_runs_once_after_the_fade_the_answer_and_the_sound() {
        let mut h = crate::harness::Harness::new();
        let faded: fn(&mut Wait) = |w| w.faded = true;
        let told: fn(&mut Wait) = |w| w.told = true;
        let heard: fn(&mut Wait) = |w| w.heard = true;
        for marks in [[faded, told, heard], [told, heard, faded], [heard, faded, told]] {
            let ends = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&ends);
            h.state.leaving = Some(Wait {
                faded: false,
                told: false,
                heard: false,
                end: Box::new(move |_| {
                    counted.fetch_add(1, Ordering::Relaxed);
                }),
            });
            arrive(&mut h.state, marks[0]);
            arrive(&mut h.state, marks[1]);
            assert_eq!(ends.load(Ordering::Relaxed), 0, "two of the three arrived");
            arrive(&mut h.state, marks[2]);
            assert_eq!(ends.load(Ordering::Relaxed), 1, "all three arrived");
            arrive(&mut h.state, told);
            assert_eq!(ends.load(Ordering::Relaxed), 1, "the timer's late answer ends nothing");
        }
    }

    #[test]
    fn the_end_saves_screenshots_with_the_desktop_up_and_fades_after() {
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
        fade_out(&mut h.state, true, true, end);
        h.run_for(300);
        assert!(!h.state.session_fade.fading_out(), "no fade while the file is under way");
        let notice = h.state.notify.log.get(crate::notifyview::last_own(&h.state));
        assert_eq!(notice.map(|e| e.n.summary.as_str()), Some("Saving screenshots..."));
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
    fn the_lock_names_no_program_holding_off_a_turn_off_and_quotes_no_failed_commands_error() {
        for (why, want) in [
            (
                Refused::Held(vec![holder("backup", "Copying the photos", true)]),
                "Turn Off Computer: A program is preventing it.",
            ),
            (
                Refused::Failed("\"my-poweroff\" failed: /home/ann/.secret: denied".into()),
                "Turn Off Computer: An error stopped it.",
            ),
        ] {
            let mut h = locked();
            refuse(&mut h.state, Act::TurnOff, &why);
            let l = h.state.lock.console.as_ref().unwrap();
            assert_eq!(l.message().unwrap_or_default(), want);
        }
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
        Stage::Closing { since: std::time::Instant::now(), mode }
    }

    /// An end of `goal` with no poll, asking and no report heard yet.
    fn asking(h: &mut crate::harness::Harness, goal: Goal) {
        h.state.ending = Some(ending(goal, Stage::Idle));
        feed(&mut h.state, Event::Start { critical: false });
    }

    fn job() -> Holder {
        Holder { who: String::new(), why: "Burning a disc".into(), shutdown_only: false, pid: None }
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
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        h.map_titled(&mut c, "reprise.explorer", "Documents", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty());
        assert!(!h.state.session.kept);
        let row = Row { name: "A program".into(), reason: "Burning a disc".into() };
        assert!(
            listed(&mut h, &[row]),
            "only the holder is listed, not the windows that are not closing"
        );
        answer(&mut h.state, Choice::Cancel);
        h.roundtrip(&mut c);
        assert!(h.state.ending.is_none());
        assert!(c.side.closes.is_empty(), "a cancel leaves every window open");
        assert!(!h.state.session.kept, "and the saved session alone");
    }

    const OWN: i32 = 2_000_000_001;
    const OTHER: i32 = 2_000_000_002;

    /// A Log Off that asked the portal and goes on, with Notepad (`OWN`) a Reprise program and a
    /// text editor (`OTHER`) not, each with a window.
    fn two_programs()
    -> (crate::harness::Harness, [crate::harness::TestClient; 2], [crate::harness::Toplevel; 2])
    {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1920, 1080);
        let mut own = h.connect_as(OWN);
        let note = h.map_titled(&mut own, "reprise.notepad", "notes.txt - Notepad", (400, 300));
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
        let row = |reason: &str| Row { name: "Letter".into(), reason: reason.into() };
        assert!(listed(&mut h, &[row("")]), "Notepad is not waited on");
        c[1].destroy(letter);
        h.roundtrip(&mut c[1]);
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1], "then Notepad");
        assert!(matches!(stage(&h), Some(Stage::Closing { .. })));
        assert!(prompt_index(&h.state).is_none());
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
        assert_eq!(programs(&h.state).len(), 2);
        answer(&mut h.state, Choice::Cancel);
        assert_eq!(closes(&mut h, &mut c), [0, 1]);
        assert_eq!(programs(&h.state).len(), 2);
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
        assert_eq!(closes(&mut h, &mut c), [0, 1]);
        hear(&mut h.state, Vec::new());
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1]);
    }

    /// [`two_programs`] with entries, asked by a Turn Off; the text editor has closed.
    fn one_closed() -> (crate::harness::Harness, [crate::harness::TestClient; 2], WindowId) {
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
        assert_eq!(h.state.session.lists.apps.len(), 2, "both are kept for the login");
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
        ];
        for way in ways {
            let (mut h, _c, bystander) = one_closed();
            match way.clone() {
                None => answer(&mut h.state, Choice::Cancel),
                failed => {
                    finish(&mut h.state, false, false);
                    let id = h.state.powering.begin();
                    answered(&mut h.state, id, Act::TurnOff, PLAIN, failed);
                }
            }
            let started = crate::spawn::recorded();
            assert_eq!(started.len(), 1, "{way:?}: {started:?}");
            assert!(format!("{started:?}").contains("TextEditor"));
            assert!(h.state.session.returning.is_empty() && !h.state.session.kept);
            assert_eq!(h.state.session.lists.apps.len(), 2, "{way:?}: the list stands");
            assert!(!h.state.session.restore_marked, "a crash now still restores the session");
            assert!(h.state.win(bystander).is_some());
        }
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
                    answered(&mut h.state, id, Act::TurnOff, PLAIN, failed);
                }
                false => late(&mut h.state, id, Act::TurnOff, Updates::Leave, false),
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
        assert!(h.state.session.kept, "the list is not taken from the empty desktop");
        let id = h.state.powering.begin();
        let failed = Some(Failed::Dismissed);
        answered(&mut h.state, id, Act::TurnOff, PLAIN, failed);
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
        assert_eq!(sounds.contains(&logout), h.state.event_sounds.contains(&logout));
        assert_eq!(ATTEMPTED.with_borrow(Vec::len), 0);

        let e = h.state.ending.as_mut().unwrap();
        e.cmd = Some("false".into());
        answer(&mut h.state, Choice::EndNow);
        h.until("a command that may go over the hold", |_| !ATTEMPTED.with_borrow(Vec::is_empty));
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
    ) -> (crate::harness::Harness, crate::harness::TestClient, crate::harness::Toplevel) {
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
            let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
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
            assert_eq!(started.len(), usize::from(named), "asks {asks}: {started:?}");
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
            crate::harness::clock::advance(CONSENT_ARM);
            h.tap_key(30);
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
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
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
        let kept: Vec<&str> =
            (h.state.session.lists.apps.iter()).map(|a| a.app_id.as_str()).collect();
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
        assert_eq!(closes(&mut h, &mut c), [1, 0], "Notepad may have a question");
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
        form.lines("outro").unwrap().join(" ")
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
            assert!(!covers(&h, i, save.id));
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
        let row = |name: &str, reason: &str| Row { name: name.into(), reason: reason.into() };
        assert!(listed(&mut h, &[row("Letter", "")]));
        let save = h.map_modal(&mut c[1], "org.gnome.TextEditor", second, (200, 100));
        tick(&mut h.state);
        assert!(listed(&mut h, &[row("Second", "It is asking you a question")]));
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
        h.state.session.lists.apps = vec![crate::session::SavedApp {
            app_id: id.into(),
            entry: format!("{id}.desktop"),
            windows: vec![Default::default()],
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
        let row = Row { name: "Letter".into(), reason: "It is asking you a question".into() };
        assert!(listed(&mut h, &[row]));
        let frame = |h: &crate::harness::Harness| {
            let v = &h.state.dialogs.views[prompt_index(&h.state).unwrap()];
            Rect::new(v.x, v.y, v.layout.size.0, v.layout.size.1)
        };
        let question = h.state.win(save.id).unwrap().frame_rect();
        assert!(!frame(&h).intersects(question), "{:?}", frame(&h));
        assert!(!h.state.dialog_has_keyboard(), "the keys go to the question");

        let i = prompt_index(&h.state).unwrap();
        h.state.move_dialog(i, question.x, question.y);
        tick(&mut h.state);
        assert!(frame(&h).intersects(question), "a box the user moved stays");
        c[1].destroy(save);
        h.roundtrip(&mut c[1]);
        let next = h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (500, 200));
        tick(&mut h.state);
        let question = h.state.win(next.id).unwrap().frame_rect();
        assert!(!frame(&h).intersects(question), "the next question moves it away");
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

    fn covers(h: &crate::harness::Harness, i: usize, w: WindowId) -> bool {
        h.state.dialog_covers(i, h.state.win(w).unwrap().frame_rect())
    }

    /// [`two_programs`] with the box of a third over its window `text` in front, `save`, and under
    /// it in the same place the text editor's, `other`: its window itself when it asks `inside`.
    fn two_questions(
        inside: bool,
    ) -> (crate::harness::Harness, [crate::harness::TestClient; 3], [crate::harness::Toplevel; 4])
    {
        let (mut h, [own, mut other], [note, letter]) = two_programs();
        let mut kate = h.connect_as(OTHER + 1);
        let text = h.map_titled(&mut kate, "org.kde.kate", "Text", (400, 300));
        h.state.focus_window(note.id);
        h.state.focus_window(text.id);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let save = h.map_modal(&mut kate, "org.kde.kate", text, (300, 100));
        let next = match inside {
            true => letter,
            false => h.map_modal(&mut other, "org.gnome.TextEditor", letter, (300, 100)),
        };
        let at = h.state.win(save.id).map(|x| (x.x, x.y)).expect("the box");
        h.state.move_to(next.id, at.0, at.1);
        (h, [own, other, kate], [note, text, save, next])
    }

    #[test]
    fn the_second_press_of_a_double_click_answers_no_other_programs_question() {
        for (what, finger, closes, slow, inside) in [
            ("a click", false, false, false, false),
            ("a click, and the window closed", false, true, false, false),
            ("a slow double click", false, true, true, false),
            ("a slow double click, the next asks inside its window", false, true, true, true),
            ("a tap", true, false, false, false),
            ("a tap, and the window closed", true, true, false, false),
            ("a tap, the next asks inside its window", true, true, false, true),
        ] {
            let (mut h, [_own, mut c, mut kate], [_, text, save, other]) = two_questions(inside);
            h.state.config.theme.metrics.double_click_ms = 900;
            h.add_touchscreen();
            for c in [&mut c, &mut kate] {
                c.bind_touch();
                h.roundtrip(c);
            }
            crate::harness::clock::advance(CONSENT_ARM);
            let (x, y) = h.centre(save.id);
            let press = |h: &mut crate::harness::Harness| match finger {
                true => h.tap(x, y),
                false => h.click(x, y),
            };
            let heard = |h: &mut crate::harness::Harness, c: &mut crate::harness::TestClient| {
                h.roundtrip(c);
                c.side.buttons.len() + c.side.touch_down_serial.min(1) as usize
            };
            press(&mut h);
            assert_ne!(heard(&mut h, &mut kate), 0);
            kate.destroy(save);
            h.roundtrip(&mut kate);
            if closes {
                kate.destroy(text);
                h.roundtrip(&mut kate);
            }
            if slow {
                crate::harness::clock::advance(CONSENT_ARM);
            }
            press(&mut h);
            assert_eq!(heard(&mut h, &mut c), 0, "{what}");
            let keyed = match (closes, inside) {
                (true, true) => None,
                (true, false) => Some(other.id),
                (false, _) => Some(text.id),
            };
            assert_eq!(h.state.focused, keyed, "{what}");
            crate::harness::clock::advance(CONSENT_ARM * 2);
            press(&mut h);
            assert_ne!(heard(&mut h, &mut c), 0, "{what}, a while later");
        }
    }

    #[test]
    fn an_answer_brings_the_next_programs_question_up_before_any_other_window() {
        for listed in [false, true] {
            let (mut h, [mut own, _c, mut kate], [note, text, save, other]) = two_questions(false);
            if listed {
                feed(&mut h.state, Event::Deadline);
            }
            let list = h.map_titled(&mut own, "reprise.notepad", "list.txt - Notepad", (400, 300));
            h.state.focus_window(save.id);
            let replace = h.map_modal(&mut kate, "org.kde.kate", save, (200, 80));
            assert_eq!(h.state.focused, Some(replace.id));
            kate.destroy(replace);
            h.roundtrip(&mut kate);
            assert_eq!(h.state.focused, Some(save.id), "the box it was about");
            let (x, y) = h.close_button(save.id);
            h.click(x, y);
            h.roundtrip(&mut kate);
            assert_eq!(kate.side.closes.last(), Some(&save.shell), "its close box");
            kate.destroy(save);
            h.roundtrip(&mut kate);
            assert_eq!(h.state.focused, Some(text.id), "a Save As may come");
            assert!(crate::window::tests::above(&h, other.id, text.id), "in sight");
            h.tap_key(30);
            let save_as = h.map_modal(&mut kate, "org.kde.kate", text, (300, 100));
            assert_eq!(h.state.focused, Some(save_as.id), "with keys typed ahead of it");
            kate.destroy(save_as);
            h.roundtrip(&mut kate);
            assert_eq!(h.state.focused, Some(text.id));

            h.state.focus_window(list.id);
            h.state.focus_window(text.id);
            kate.destroy(text);
            h.roundtrip(&mut kate);
            assert_eq!(h.state.focused, Some(other.id), "after a program that asked in its window");

            h.state.focus_window(note.id);
            h.state.focus_window(list.id);
            own.destroy(list);
            h.roundtrip(&mut own);
            assert_eq!(h.state.focused, Some(note.id), "a window that nobody asked is no answer");
        }
    }

    #[test]
    fn a_window_that_may_ask_inside_comes_in_front_after_the_questions_without_the_keyboard() {
        let (mut h, [_own, mut other], [note, letter]) = two_programs();
        let [mut kate, mut pad, mut slow] = [1, 2, 3].map(|n| h.connect_as(OTHER + n));
        let pad_text = h.map_titled(&mut pad, "featherpad", "Pad", (400, 300));
        let early = h.map_titled(&mut slow, "test.slow", "Early", (400, 300));
        let late = h.map_titled(&mut slow, "test.slow", "Late", (400, 300));
        let text = h.map_titled(&mut kate, "org.kde.kate", "Text", (400, 300));
        for w in [pad_text, early, letter, late, note, text] {
            h.state.focus_window(w.id);
        }
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        h.state.focus_window(note.id);
        slow.destroy(early);
        h.roundtrip(&mut slow);
        assert!(above(&h, note.id, text.id), "one that closes behind the others brings none up");

        let pad_asks = h.map_modal(&mut pad, "featherpad", pad_text, (300, 100));
        let save = h.map_modal(&mut kate, "org.kde.kate", text, (300, 100));
        h.state.focus_window(save.id);
        kate.destroy(save);
        h.roundtrip(&mut kate);
        assert_eq!(h.state.focused, Some(text.id));
        assert!(above(&h, pad_asks.id, text.id) && above(&h, text.id, late.id), "a question first");
        h.state.focus_window(pad_asks.id);
        pad.destroy(pad_asks);
        h.roundtrip(&mut pad);
        assert_eq!(h.state.focused, Some(pad_text.id));
        assert!(above(&h, pad_text.id, late.id), "none hides the one that keeps the keyboard");
        pad.destroy(pad_text);
        h.roundtrip(&mut pad);
        assert_eq!(h.state.focused, None, "nor does one behind get it");
        assert!(above(&h, late.id, text.id));
        slow.destroy(late);
        h.roundtrip(&mut slow);
        assert_eq!(h.state.focused, None);
        assert!(above(&h, letter.id, text.id), "after one that closed by itself");
        h.state.centre_window(letter.id);
        feed(&mut h.state, Event::Deadline);
        let i = prompt_index(&h.state).unwrap();
        let place = |h: &crate::harness::Harness| {
            let v = &h.state.dialogs.views[i];
            (v.x, v.y, v.layout.size)
        };
        let asks_under = |h: &crate::harness::Harness, w: WindowId| {
            let ((x, y, size), (cx, cy)) = (place(h), h.centre(w));
            Rect::new(x, y, size.0, size.1).contains(cx as i32, cy as i32)
        };
        assert!(!asks_under(&h, letter.id), "the list opens beside what it asks");
        let (x, y, _) = place(&h);
        h.state.move_to(text.id, x, y);
        assert!(asks_under(&h, text.id));
        other.destroy(letter);
        h.roundtrip(&mut other);
        assert!(above(&h, text.id, note.id), "Notepad was not asked yet");
        tick(&mut h.state);
        assert!(!asks_under(&h, text.id), "the open list moves off the next one");
        let cleared = place(&h);
        tick(&mut h.state);
        assert_eq!(place(&h), cleared);
        h.state.move_dialog(i, x, y);
        tick(&mut h.state);
        assert_eq!(place(&h).0, x, "it stays where the user put it");
    }

    #[test]
    fn a_window_that_may_ask_inside_gets_the_keyboard_from_the_user_alone() {
        const TAB: u32 = 15;
        const ENTER: u32 = 28;
        // Kate, used last, is answered and gone. The text editor is next.
        let answered = || {
            let (mut h, [own, mut other], [note, letter]) = two_programs();
            let memo = h.map_titled(&mut other, "org.gnome.TextEditor", "Memo", (400, 300));
            let away = h.map_titled(&mut other, "org.gnome.TextEditor", "Away", (400, 300));
            h.state.set_minimized(away.id, true);
            let mut kate = h.connect_as(OTHER + 1);
            let text = h.map_titled(&mut kate, "org.kde.kate", "Text", (400, 300));
            for w in [note, memo, letter, text] {
                h.state.focus_window(w.id);
            }
            for _ in 0..2 {
                hear(&mut h.state, Vec::new());
            }
            let save = h.map_modal(&mut kate, "org.kde.kate", text, (300, 100));
            assert_eq!(h.state.focused, Some(save.id));
            for w in [save, text] {
                kate.destroy(w);
                h.roundtrip(&mut kate);
            }
            assert!(above(&h, letter.id, note.id));
            (h, [own, other, kate], [note, memo, letter])
        };
        for (picked, leaves) in [(false, "closes"), (true, "hides"), (false, "is minimized")] {
            let (mut h, _clients, [_, _, letter]) = answered();
            if picked {
                h.state.pick_window(letter.id);
            }
            feed(&mut h.state, Event::Deadline);
            assert!(h.state.dialog_has_keyboard());
            let i = prompt_index(&h.state).unwrap();
            h.state.close_dialog_at(i);
            assert_eq!(h.state.focused, picked.then_some(letter.id), "a box came and went");

            let (mut h, [_own, mut other, _kate], [note, memo, letter]) = answered();
            if picked {
                h.state.pick_window(letter.id);
            }
            h.tap_key(ENTER);
            other.destroy(letter);
            h.roundtrip(&mut other);
            assert_eq!(h.state.focused, None, "its other window may ask as well");
            assert!(!h.state.dialog_has_keyboard());
            match leaves {
                "closes" => other.destroy(memo),
                "hides" => h.state.unmap_window(memo.id),
                _ => h.state.set_minimized(memo.id, true),
            }
            h.roundtrip(&mut other);
            assert_eq!(h.state.focused, Some(note.id), "it {leaves}: none is left in sight");
        }

        let (mut h, [_own, mut other, _kate], [note, memo, letter]) = answered();
        let mut slow = h.connect_as(OTHER + 2);
        let late = h.map_titled(&mut slow, "test.slow", "Late", (400, 300));
        h.state.focus_window(note.id);
        crate::harness::clock::advance(CONSENT_ARM);
        feed(&mut h.state, Event::Deadline);
        assert!(above(&h, letter.id, note.id), "the list brings up what it names");
        let middle = h.centre(letter.id).into();
        assert!(h.state.consent_refuses_down(middle), "in sight, and it waits for clicks");
        assert!(h.state.dialog_has_keyboard());
        h.state.focus_window(note.id);
        slow.destroy(late);
        h.roundtrip(&mut slow);
        tick(&mut h.state);
        assert!(above(&h, note.id, letter.id), "not over where the user went, as the list changes");
        let double = h.state.double_click();
        for (held, row) in [(2 * double, false), (Duration::ZERO, true)] {
            h.state.focus_window(note.id);
            let v = &h.state.dialogs.views[prompt_index(&h.state).unwrap()];
            let form = v.dialog.form().unwrap().open_page();
            let list = form.item(endsession::LIST).unwrap().rect;
            let cap = v.layout.caption;
            let (x, y) = match row {
                true => (form.origin.0 + list.x + 20, form.origin.1 + list.y + 8),
                false => (cap.x + 30, cap.y + cap.height / 2),
            };
            h.pointer_to(f64::from(v.x + x), f64::from(v.y + y));
            crate::harness::clock::advance(CONSENT_ARM);
            h.button(crate::harness::LEFT, true);
            crate::harness::clock::advance(held);
            tick(&mut h.state);
            assert!(h.state.dialog_has_keyboard());
            assert!(above(&h, note.id, letter.id), "nothing moves under a press");
            h.button(crate::harness::LEFT, false);
            tick(&mut h.state);
            assert_eq!(above(&h, letter.id, note.id), !row, "a second press may follow on a row");
        }
        crate::harness::clock::advance(double);
        tick(&mut h.state);
        assert!(above(&h, letter.id, note.id), "once the user is back on the list");
        // From the row over End Now back to Cancel.
        (0..2).for_each(|_| h.tap_key(TAB));
        h.state.focus_window(note.id);
        h.state.set_minimized(note.id, true);
        assert!(h.state.dialog_has_keyboard(), "the text editor does not get it by itself");
        h.click(1900.0, 900.0);
        h.state.focus_top();
        assert!(!h.state.dialog_has_keyboard(), "a press on the desktop took it");
        h.state.set_minimized(note.id, false);
        h.state.pick_window(letter.id);
        h.state.set_minimized(memo.id, true);
        other.destroy(letter);
        h.roundtrip(&mut other);
        assert!(h.state.dialog_has_keyboard(), "nor does Notepad");
        h.tap_key(ENTER);
        assert!(prompt_index(&h.state).is_some(), "an Enter for the text editor");
        crate::harness::clock::advance(CONSENT_ARM);
        h.tap_key(ENTER);
        assert!(prompt_index(&h.state).is_none(), "Enter is Cancel");
        assert_eq!(h.state.focused, Some(note.id));

        let (mut h, [_own, mut other, mut kate], [_, _, letter]) = answered();
        let mut slow = h.connect_as(OTHER + 2);
        let late = h.map_titled(&mut slow, "test.slow", "Late", (400, 300));
        assert_eq!(h.state.focused, None);
        assert!(above(&h, letter.id, late.id), "as if the text editor had the keyboard");
        assert!(!h.state.desktop_has_keyboard(), "nor do the icons get it");
        let more = h.map_titled(&mut kate, "org.kde.kate", "More", (400, 300));
        assert_eq!(h.state.focused, Some(more.id), "the program just answered goes on");
        kate.destroy(more);
        h.roundtrip(&mut kate);
        assert_eq!(h.state.focused, None);
        h.state.set_minimized(late.id, true);
        h.state.restore_on_request(late.id);
        assert_eq!(h.state.focused, None, "one that restores itself");
        assert!(above(&h, letter.id, late.id));
        let before = stacking(&h);
        for _ in 0..2 {
            h.state.toggle_show_desktop();
        }
        assert_eq!((h.state.focused, stacking(&h)), (None, before), "Show Desktop twice");
        h.tap_key(ENTER);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let tag = crate::window::FIXED_DIALOG_TAG;
        h.map_dialog(&mut p, crate::mapfocus::CONSENT_APP_ID, None, tag, (300, 150));
        assert_eq!(h.state.focused, None);
        assert_eq!(h.state.keys_rest_on(), Some(letter.id), "a prompt for another program");
        answer(&mut h.state, Choice::Cancel);
        assert_eq!(h.state.focused, Some(letter.id));
        for (wait, heard) in [(Duration::ZERO, false), (CONSENT_ARM, true)] {
            crate::harness::clock::advance(wait);
            h.tap_key(ENTER);
            h.roundtrip(&mut other);
            assert_eq!(!other.side.keys.is_empty(), heard, "Enter {wait:?} after the Cancel");
        }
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
                None,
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
            assert!(!covers(&h, i, next.id));
        }
    }

    #[test]
    fn one_click_on_the_box_answers_it_while_a_question_has_the_keyboard() {
        for button in [form::CANCEL, endsession::END_NOW] {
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
            crate::harness::clock::advance(CONSENT_ARM);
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
        crate::harness::clock::advance(CONSENT_ARM);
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
        assert_eq!(closes(&mut h, &mut c), [0, 1]);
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
            let row = Row { name: "Letter".into(), reason: "It is asking you a question".into() };
            assert!(listed(&mut h, &[row]), "{what}");
            assert!(!h.state.dialog_has_keyboard(), "{what}");
            c[1].destroy(save);
            h.roundtrip(&mut c[1]);
            feed(&mut h.state, Event::Start { critical: false });
            assert_eq!(closes(&mut h, &mut c), [0, 3], "asked anew, {what}");
        }
    }

    #[test]
    fn a_prompt_long_after_its_programs_close_leaves_the_box_the_keyboard() {
        let (mut h, _c, _) = two_programs();
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let chooser = h.map_toplevel(&mut p, "reprise.portal", 300, 150);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        feed(&mut h.state, Event::Deadline);
        assert!(h.state.dialog_has_keyboard());
        crate::harness::clock::advance(crate::mapfocus::CLOSE_ANSWER);
        h.map_modal(&mut p, "reprise.portal", chooser, (300, 100));
        assert!(h.state.dialog_has_keyboard());
    }

    #[test]
    fn a_log_off_after_a_cancel_asks_anew_what_was_answered_meanwhile() {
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
        assert_eq!(closes(&mut h, &mut c), [0, 3], "the letter and its Find box");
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
    fn a_log_off_sends_no_second_close_to_a_program_that_may_ask_inside() {
        type By = fn(&mut crate::harness::Harness, &crate::harness::Toplevel);
        let nothing: By = |_, _| {};
        let types: By = |h, _| h.tap_key(30);
        let clicks: By = |h, t| {
            let (x, y) = h.centre(t.id);
            h.click(x, y);
        };
        let alt_f4: By = |h, _| {
            h.key(KEY_LEFTALT, true);
            h.tap_key(KEY_F4);
            h.key(KEY_LEFTALT, false);
        };
        let x: By = |h, t| {
            let (x, y) = h.close_button(t.id);
            h.click(x, y);
        };
        let icon: By = |h, t| {
            let r = h.state.win(t.id).unwrap().frame_rect();
            let (_, y) = h.close_button(t.id);
            for _ in 0..2 {
                h.click(f64::from(r.x + 10), y);
            }
        };
        let taskbar: By = |h, t| h.state.close_from_outside(&[t.id]);
        for (how, by, asked) in [
            ("nothing", nothing, 1),
            ("types", types, 1),
            ("clicks", clicks, 1),
            ("Alt+F4", alt_f4, 2),
        ] {
            for cancelled in [false, true] {
                let (mut h, mut c, [_, letter]) = two_programs();
                for _ in 0..2 {
                    hear(&mut h.state, Vec::new());
                }
                let by = |h: &mut crate::harness::Harness| {
                    h.state.focus_window(letter.id);
                    crate::harness::clock::advance(CONSENT_ARM);
                    by(h, &letter);
                };
                if cancelled {
                    cancel_and_log_off(&mut h, by);
                } else {
                    by(&mut h);
                    feed(&mut h.state, Event::Start { critical: false });
                }
                assert_eq!(closes(&mut h, &mut c), [0, asked], "{how}, cancelled: {cancelled}");
            }
        }
        for (how, by) in [("Alt+F4", alt_f4), ("X", x), ("icon", icon), ("taskbar", taskbar)] {
            for boxed in [false, true] {
                let (mut h, mut c, [_, letter]) = two_programs();
                h.state.focus_window(letter.id);
                by(&mut h, &letter);
                assert_eq!(closes(&mut h, &mut c), [0, 1], "{how}");
                if boxed {
                    let save = h.map_modal(&mut c[1], "org.gnome.TextEditor", letter, (300, 100));
                    c[1].destroy(save);
                    h.roundtrip(&mut c[1]);
                }
                for _ in 0..2 {
                    hear(&mut h.state, Vec::new());
                }
                let asked = 1 + usize::from(boxed);
                assert_eq!(closes(&mut h, &mut c), [0, asked], "{how} first, a box gone: {boxed}");
                assert!(may_ask(&h.state, letter.id), "{how}");
            }
        }
    }

    #[test]
    fn a_log_off_chosen_again_sends_an_x11_program_no_second_close() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let w = h.map_x11(&x, "xeditor", 400, 300);
        asking(&mut h, Goal::LogOff);
        for _ in 0..2 {
            hear(&mut h.state, Vec::new());
        }
        let asked = |h: &crate::harness::Harness| {
            let asked = h.state.win(w).and_then(|x| x.close_asked.as_ref());
            asked.expect("asked, and still open").at
        };
        let first = asked(&h);
        feed(&mut h.state, Event::Start { critical: false });
        assert_eq!(asked(&h), first);
    }

    /// The holders a poll that asked the portal reported.
    fn hear(state: &mut State, holders: Vec<Holder>) {
        let unchecked = false;
        let logind_unread = false;
        hear_report(state, Report { holders, unchecked, logind_unread });
    }

    fn unchecked(h: &mut crate::harness::Harness) {
        let report = Report { holders: Vec::new(), unchecked: true, logind_unread: false };
        hear_report(&mut h.state, report);
    }

    #[test]
    fn an_unchecked_portal_lists_every_program_at_the_deadline_and_end_now_ends_none() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        for _ in 0..3 {
            unchecked(&mut h);
        }
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty());
        assert!(prompt_index(&h.state).is_none(), "no box before the deadline");
        feed(&mut h.state, Event::Deadline);
        let row =
            Row { name: "notes.txt - Notepad".into(), reason: "May have unsaved work".into() };
        assert!(listed(&mut h, &[row]));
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
        assert_eq!(closes(&mut h, &mut c), [1, 0], "Notepad may have a question");
        c[0].destroy(note);
        h.roundtrip(&mut c[0]);
        tick(&mut h.state);
        assert_eq!(closes(&mut h, &mut c), [1, 1]);
    }

    #[test]
    fn a_report_that_asked_the_portal_replaces_the_unchecked_rows() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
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
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.terminal", "Terminal", (400, 300));
        asking(&mut h, Goal::TurnOff);
        let holders = vec![holder("backup", "Backing up", true)];
        hear_report(&mut h.state, Report { holders, unchecked: true, logind_unread: false });
        let i = prompt_index(&h.state).expect("the hold shows the box at once");
        let form = h.state.dialogs.views[i].dialog.form().unwrap();
        assert!(endsession::unchecked(form.open_page()));
        let own = programs(&h.state)[0].pid.unwrap();
        let e = h.state.ending.as_ref().unwrap();
        e.parting.own.borrow_mut().insert(own, true);
        answer(&mut h.state, Choice::EndNow);
        h.roundtrip(&mut c);
        let e = h.state.ending.as_ref().unwrap();
        assert!(e.overridden.is_empty());
        assert_eq!(c.side.closes.len(), 1, "the terminal is asked to close");
        tick(&mut h.state);
        assert_eq!(
            stage(&h),
            Some(Stage::Parting { prompted: false }),
            "the hold keeps the end waiting"
        );
        feed(&mut h.state, Event::Deadline);
        let rows = [
            Row { name: "Terminal".into(), reason: String::new() },
            Row { name: "backup".into(), reason: "Backing up".into() },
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
        h.map_titled(&mut here, "reprise.notepad", "Untitled - Notepad", (400, 300));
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
        hear(&mut h.state, vec![unsaved, holder("backup", "Backing up", false)]);
        assert_eq!(h.state.ending.as_ref().unwrap().listed, [NO_PID]);
        answer(&mut h.state, Choice::Show(1));
        assert_eq!(h.state.desktops.current, 0, "a row naming no program shows nothing");
        answer(&mut h.state, Choice::Show(0));
        assert_eq!(h.state.desktops.current, 1, "the window's desktop");
        assert_eq!(h.state.focused, Some(away.id));
        assert!(prompt_index(&h.state).is_some());
    }

    #[test]
    fn two_quick_presses_on_two_rows_show_nothing_and_two_on_one_row_show_it() {
        use reprisekit::controls::endsession::LIST;
        use reprisekit::controls::listbox;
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
        hear(&mut h.state, vec![unsaved, holder("backup", "Backing up", false)]);
        let i = prompt_index(&h.state).unwrap();
        let form = &h.state.dialogs.views[i].dialog.form().unwrap().form;
        let item = form.items.iter().position(|x| x.id == LIST).unwrap();
        let row = |r| {
            Some(DialogHit::Control(form::Hit {
                item,
                part: form::Part::List(listbox::Hit::Row(r)),
            }))
        };
        h.state.dialog_press(i, row(1), 1000);
        h.state.dialog_press(i, row(0), 1100);
        assert_eq!(h.state.desktops.current, 0, "a press on another row picks it");
        h.state.dialog_press(i, row(0), 1200);
        assert_eq!(h.state.desktops.current, 1, "a double click on Notepad's row");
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
            listed_of(e, holder_pids(&programs(&h.state), std::slice::from_ref(&unsaved))),
            [NO_PID]
        );
        answer(&mut h.state, Choice::EndNow);
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(e.overridden, [unsaved], "only the portal's hold is let go");
        assert_eq!(holding_now(e), std::slice::from_ref(&backup));
        tick(&mut h.state);
        assert!(matches!(stage(&h), Some(Stage::Closing { .. })), "and keeps the end waiting");
        feed(&mut h.state, Event::Deadline);
        let row = Row { name: "backup".into(), reason: "Backing up".into() };
        let rows: Vec<Row> = (programs(&h.state).iter())
            .map(|p| Row { name: p.name.clone(), reason: String::new() })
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
        let unread = Report { holders: Vec::new(), unchecked: false, logind_unread: true };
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
        assert_eq!(listed_of(e, open.clone()), [NO_PID], "a program not drawn yet");
        let mut b = h.connect_as(NO_PID + 1);
        h.map_titled(&mut b, "reprise.terminal", "Terminal", (400, 300));
        let e = h.state.ending.as_ref().unwrap();
        assert_eq!(listed_of(e, open), [NO_PID, NO_PID + 1], "once the box lists it");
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
        assert!(prompt_index(&h.state).is_some());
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
        assert!(form.consent_press(Instant::now()), "the box still takes a click on Cancel");
        answer(&mut h.state, Choice::EndNow);
        assert!(prompt_index(&h.state).is_some());
        answer(&mut h.state, Choice::Cancel);
        assert!(h.state.ending.is_none());
    }

    #[test]
    fn a_portal_that_drops_while_the_box_is_up_keeps_the_reasons_it_gave_with_a_pid() {
        let why = "The text has unsaved changes";
        // Without a pid another instance of the program may have held.
        for (with_pid, reason) in [(true, why.to_string()), (false, tr!("pow-unchecked"))] {
            let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
            h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
            asking(&mut h, Goal::LogOff);
            let unsaved = Holder {
                who: "reprise.notepad".into(),
                why: why.into(),
                shutdown_only: false,
                pid: programs(&h.state)[0].pid.filter(|_| with_pid),
            };
            hear(&mut h.state, vec![unsaved]);
            unchecked(&mut h);
            let i = prompt_index(&h.state).unwrap();
            let form = h.state.dialogs.views[i].dialog.form().unwrap();
            assert!(endsession::unchecked(form.open_page()));
            let row = Row { name: "notes.txt - Notepad".into(), reason };
            assert!(listed(&mut h, &[row]), "with its pid: {with_pid}");
            let e = h.state.ending.as_ref().unwrap();
            let ended = holder_pids(&programs(&h.state), &holding_now(e));
            assert!(ended.is_empty(), "End Now ends no process: {ended:?}");
        }
    }

    #[test]
    fn an_end_counts_its_windows_unchecked_until_a_poll_asks_the_portal() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        asking(&mut h, Goal::TurnOff);
        unchecked_until_asked(&mut h.state);
        let fresh = Stage::Asking { prompted: false, clear: false, unchecked: false };
        assert_eq!(stage(&h), Some(fresh), "no window, nothing to check");
        cancel(&mut h.state);
        let mut c = h.connect();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::TurnOff);
        unchecked_until_asked(&mut h.state);
        feed(&mut h.state, Event::Deadline);
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty(), "a poll that never reports closes nothing");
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
        feed(&mut h.state, Event::Report { held: false, unchecked: false });
        assert!(rx.is_empty(), "nothing while the end asks");
        feed(&mut h.state, Event::Deadline);
        assert_eq!(stage(&h), Some(Stage::Parting { prompted: false }));
        assert!(rx.is_empty(), "nor while the other programs part");
        tick(&mut h.state);
        assert!(matches!(stage(&h), Some(Stage::Closing { .. })));
        assert!(matches!(rx.try_recv(), Ok(ClosingStarted)), "told once closing");
        feed(&mut h.state, Event::Cancel);
        assert!(rx.is_closed(), "a cancel stops the poll, which calls the end off");
    }

    #[test]
    fn a_closing_word_moves_the_asker_on_unless_the_end_already_stopped() {
        let (tx, rx) = async_channel::bounded(1);
        let mut asker = PortalAsker::new(async || Err(zbus::Error::InvalidReply));
        tx.try_send(ClosingStarted).unwrap();
        assert!(zbus::block_on(heard_from_end(&rx, Some(&mut asker))));
        assert!(asker.closing, "the poll tells the portal from now on");
        let mut asker = PortalAsker::new(async || Err(zbus::Error::InvalidReply));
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

    /// A portal serving `end` on `bus`, owning the frontend's name too, so an ending query goes
    /// ahead.
    async fn fake_portal(
        bus: &reprisebus::testbus::Bus,
        end: impl zbus::object_server::Interface,
    ) -> zbus::Connection {
        reprisebus::testbus::service(&bus.1, PORTAL, |b| {
            b.name(FRONTEND).serve_at(PORTAL_PATH, end)
        })
        .await
    }

    #[test]
    fn a_closing_poll_asks_the_portal_closing() {
        let bus = reprisebus::testbus::bus_with_no_services();
        let calls = Calls::default();
        let held = vec![Holder {
            who: "reprise-notepad".into(),
            why: "Unsaved changes".into(),
            shutdown_only: false,
            pid: Some(7),
        }];
        zbus::block_on(async {
            let _portal = fake_portal(&bus, ClosingEnd(calls.clone())).await;
            let c = reprisebus::testbus::connect(&bus.1).await;
            let mut asker = PortalAsker::new(async || Ok(c.clone()));
            assert_eq!(asker.holders().await.as_ref(), Ok(&held));
            asker.closing = true;
            assert_eq!(asker.holders().await.as_ref(), Ok(&held));
            portal_holders(&c, Told::Over, false).await.unwrap();
        });
        assert_eq!(*calls.lock().unwrap(), ["Query(true)", "Closing", "Query(false)"]);
    }

    #[test]
    fn the_lock_asks_the_portal_twice_for_unsaved_work_and_waits_for_no_silent_program() {
        /// How often it was asked, and whether each query lists a hold; None never answers.
        struct Holds(Arc<AtomicUsize>, Vec<Option<bool>>);
        #[zbus::interface(name = "org.reprise.SessionEnd")]
        impl Holds {
            async fn query(&self, ending: bool) -> Vec<(String, String, u32)> {
                assert!(ending);
                match self.1[self.0.fetch_add(1, Ordering::SeqCst)] {
                    None => std::future::pending().await,
                    Some(true) => notepad_hold(),
                    Some(false) => Vec::new(),
                }
            }
        }
        let long = Duration::from_secs(60);
        for (row, holds, limit, unsaved) in [
            ("a hold", vec![Some(true)], long, Ok(true)),
            ("one on its way", vec![Some(false), Some(true)], long, Ok(true)),
            ("none", vec![Some(false); 2], long, Ok(false)),
            ("no answer", vec![None], Duration::from_millis(200), Err(())),
        ] {
            let bus = reprisebus::testbus::bus_with_no_services();
            let (asked, queries) = (Arc::new(AtomicUsize::new(0)), holds.len());
            let portal = zbus::block_on(fake_portal(&bus, Holds(asked.clone(), holds)));
            let mut asker = String::new();
            let begun = Instant::now();
            let heard = zbus::block_on(held_for_work(limit, async || {
                let c = reprisebus::testbus::connect(&bus.1).await;
                asker = c.unique_name().expect("a bus").to_string();
                Ok(c)
            }));
            let late = begun.elapsed() >= reprisebus::testbus::REPLY;
            assert!(limit == long || !late, "{row}: the call's own timeout ended it");
            assert_eq!(heard.map_err(|_| ()), unsaved, "{row}");
            assert_eq!(asked.load(Ordering::SeqCst), queries, "{row}");
            reprisebus::testbus::until("the asker leaves the bus", || {
                zbus::block_on(reprisebus::on_bus(&portal, &asker)) == Some(false)
            });
        }
    }

    #[test]
    fn a_session_bus_that_does_not_connect_is_tried_again_on_the_next_ask() {
        let empty = reprisebus::testbus::bus_with_no_services();
        let tries = std::cell::Cell::new(0);
        zbus::block_on(async {
            let c = reprisebus::testbus::connect(&empty.1).await;
            let mut asker = PortalAsker::new(async || {
                tries.set(tries.get() + 1);
                (tries.get() > 1).then(|| c.clone()).ok_or(zbus::Error::InvalidReply)
            });
            for _ in 0..3 {
                assert!(asker.holders().await.is_err(), "no bus, then no portal on it");
            }
            assert!(asker.conn.is_some(), "connected on the second ask");
        });
        assert_eq!(tries.get(), 2, "and not again once connected");
    }

    #[test]
    fn a_session_bus_connection_that_closes_is_made_again_and_may_start_the_frontend_again() {
        let services = crate::harness::scratch_dir("frontend-restarts");
        let starts = services.join("starts");
        let service = format!(
            "[D-BUS Service]\nName={FRONTEND}\nExec=/bin/sh -c 'echo >>{}; exit 1'\n",
            starts.display()
        );
        std::fs::write(services.join("portal.service"), service).unwrap();
        let failing = reprisebus::testbus::bus_with_services_in(&services);
        let tries = std::cell::Cell::new(0);
        zbus::block_on(async {
            let mut asker = PortalAsker::new(async || {
                tries.set(tries.get() + 1);
                Ok(reprisebus::testbus::connect(&failing.1).await)
            });
            let _ = (asker.holders().await, asker.holders().await);
            let first = asker.conn.clone().expect("connected on the first ask");
            first.close().await.unwrap();
            let _ = (asker.holders().await, asker.holders().await);
            assert!(asker.conn.as_ref().is_some_and(|c| !c.is_closed()));
        });
        assert_eq!(tries.get(), 2, "connected again once");
        let started = std::fs::read_to_string(&starts).unwrap_or_default();
        assert_eq!(started.lines().count(), 2);
    }

    #[test]
    fn an_ending_query_cannot_ask_a_portal_that_is_gone_or_a_frontend_that_fails_to_start() {
        let empty = reprisebus::testbus::bus_with_no_services();
        let services = crate::harness::scratch_dir("frontend-fails");
        let starts = services.join("starts");
        let service = format!(
            "[D-BUS Service]\nName={FRONTEND}\nExec=/bin/sh -c 'echo >>{}; exit 1'\n",
            starts.display()
        );
        std::fs::write(services.join("portal.service"), service).unwrap();
        let failing = reprisebus::testbus::bus_with_services_in(&services);
        zbus::block_on(async {
            let c = reprisebus::testbus::connect(&empty.1).await;
            let gone = PortalAsker::new(async || Ok(c.clone())).holders().await;
            assert!(gone.is_err(), "no portal");
            let released = portal_holders(&c, Told::Over, false).await;
            assert_eq!(released, Ok(Vec::new()));
            let f = reprisebus::testbus::connect(&failing.1).await;
            let mut asker = PortalAsker::new(async || Ok(f.clone()));
            for _ in 0..3 {
                assert!(asker.holders().await.is_err(), "a frontend that fails to start");
            }
        });
        let tries = std::fs::read_to_string(&starts).unwrap_or_default();
        assert_eq!(tries.lines().count(), 1, "the frontend is started once per end");
    }

    #[test]
    fn a_held_end_closes_the_windows_once_two_reports_in_a_row_hold_nothing() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        h.map_titled(&mut c, "reprise.explorer", "Documents", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        hear(&mut h.state, Vec::new());
        h.roundtrip(&mut c);
        assert!(c.side.closes.is_empty(), "one clear report may miss a hold on its way");
        assert!(prompt_index(&h.state).is_some(), "the box stays meanwhile");
        hear(&mut h.state, Vec::new());
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 2, "every window is asked");
        assert!(prompt_index(&h.state).is_none());
        assert!(!prompting(&h.state));
        assert!(h.state.session.kept, "the session is kept for the next login");
    }

    #[test]
    fn end_now_while_asking_overrides_the_holders_and_asks_every_other_window() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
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
        assert_eq!(c.side.closes.len(), 2, "each other window gets its own question");
        let reworded = Holder { why: "Burning a disc: 40%".into(), ..job() };
        hear(&mut h.state, vec![reworded]);
        let e = h.state.ending.as_ref().unwrap();
        assert!(
            holding_now(e).is_empty(),
            "the overridden holder no longer holds, under a new reason too"
        );
        tick(&mut h.state);
        assert!(h.state.ending.is_some(), "the windows still open keep it waiting");
    }

    #[test]
    fn a_critical_battery_keeps_the_closing_box_up_without_its_cancel() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, Vec::new());
        hear(&mut h.state, Vec::new());
        feed(&mut h.state, Event::Deadline);
        let i = prompt_index(&h.state).expect("the closing box");
        assert!(!endsession::critical(h.state.dialogs.views[i].dialog.form().unwrap().open_page()));
        let critical = Some("true".to_string());
        let console = Origin::Console;
        start(
            &mut h.state,
            Goal::TurnOff,
            critical,
            None,
            Updates::Leave,
            true,
            console,
            Password::No,
        );
        let i = prompt_index(&h.state).expect("the box stays up");
        let form = h.state.dialogs.views[i].dialog.form().unwrap().open_page();
        assert!(endsession::critical(form), "with Cancel greyed and the end said");
        answer(&mut h.state, Choice::Cancel);
        assert!(prompt_index(&h.state).is_some(), "Escape leaves it up");
        crate::consent::tests::arm(&mut h);
        let enter = 28;
        crate::consent::tests::tap(&mut h, crate::inputproto::InputSource::Physical, enter);
        assert!(prompt_index(&h.state).is_some(), "Enter presses nothing");
        assert!(stage(&h).is_some_and(Stage::critical), "and the end goes on");
    }

    #[test]
    fn end_now_while_asking_ends_only_the_programs_the_box_lists() {
        let p = |pid, app: &str| Program { pid: Some(pid), app_id: app.into(), name: app.into() };
        let programs =
            [p(10, "reprise.terminal"), p(20, "org.gnome.TextEditor"), p(30, "reprise.notepad")];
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
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        let critical = Some("true".to_string());
        let console = Origin::Console;
        start(
            &mut h.state,
            Goal::TurnOff,
            critical,
            None,
            Updates::Leave,
            true,
            console,
            Password::No,
        );
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 1, "the window is asked first");
        assert!(stage(&h).is_some_and(Stage::critical), "and forced at the deadline");
        let i = prompt_index(&h.state).expect("the asking's box stays up");
        let form = h.state.dialogs.views[i].dialog.form().unwrap().open_page();
        assert!(endsession::critical(form), "without its Cancel");
    }

    #[test]
    fn an_asking_no_report_reached_closes_the_windows_at_its_deadline() {
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        asking(&mut h, Goal::TurnOff);
        feed(&mut h.state, Event::Deadline);
        h.roundtrip(&mut c);
        assert_eq!(c.side.closes.len(), 1, "each program gets its own question");
        assert!(prompt_index(&h.state).is_none(), "the box waits for the closing's deadline");
    }

    fn inhibitor(what: &str, who: &str, why: &str, mode: &str, uid: u32) -> Inhibitor {
        (what.into(), who.into(), why.into(), mode.into(), uid, 7)
    }

    fn own() -> u32 {
        rustix::process::getuid().as_raw()
    }

    #[test]
    fn only_blocks_of_the_action_are_listed() {
        let list = [
            inhibitor("shutdown:sleep", "packagekit", "Installing", "block", 0),
            inhibitor("shutdown", "NetworkManager", "Saving", "delay", 0),
            inhibitor("shutdown", "backup", "Copying", "block-weak", own()),
            inhibitor("sleep", "portal", "Playing", "block-weak", own()),
            inhibitor("handle-power-key:handle-lid-switch", "reprise", "", "block", own()),
        ];
        assert_eq!(
            blocks(&list, Verb::PowerOff.inhibited_by(), false),
            [holder("packagekit", "Installing", true), holder("backup", "Copying", true)]
        );
        assert_eq!(
            blocks(&list, Verb::Suspend.inhibited_by(), false),
            [holder("packagekit", "Installing", true), holder("portal", "Playing", true)]
        );
    }

    /// logind whose password prompts nobody answers. `others`: someone else is logged in too.
    #[derive(Default)]
    struct Logind {
        holds: Vec<Inhibitor>,
        others: bool,
        slept: Arc<AtomicU64>,
    }

    impl Logind {
        async fn on(self, bus: &reprisebus::testbus::Bus) -> zbus::Connection {
            reprisebus::testbus::service(&bus.1, LOGIN1_NAME, |b| b.serve_at(LOGIN1_PATH, self))
                .await
        }

        fn asks(&self, hdr: &zbus::message::Header<'_>, password: bool) -> zbus::fdo::Result<()> {
            match (password, reprisebus::testbus::may_ask(hdr)) {
                (false, _) => Ok(()),
                (true, true) => Err(zbus::fdo::Error::NoReply("Method call timed out".into())),
                (true, false) => Err(zbus::fdo::Error::InteractiveAuthorizationRequired("".into())),
            }
        }
    }

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Logind {
        fn list_inhibitors(&self) -> Vec<Inhibitor> {
            self.holds.clone()
        }
        fn suspend_with_flags(
            &self,
            _flags: u64,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
        ) -> zbus::fdo::Result<()> {
            self.asks(&hdr, self.others)?;
            self.slept.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn power_off_with_flags(
            &self,
            _flags: u64,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
        ) -> zbus::fdo::Result<()> {
            self.asks(&hdr, !self.holds.is_empty())
        }
    }

    #[test]
    fn a_refused_call_names_the_holds_in_its_way() {
        let critical = Run { override_inhibitors: true, ..PLAIN };
        let lid = Run { by: SleepBy::Lid, ..PLAIN };
        let backup = inhibitor("shutdown", "backup", "Copying", "block", 0);
        let player = inhibitor("sleep", "player", "Playing", "block-weak", own());
        let held = Refused::Held(vec![holder("backup", "Copying", true)]);
        let bus = reprisebus::testbus::bus_with_no_services();
        for (row, verb, how, prompts, hold, why) in [
            ("locked", Verb::PowerOff, critical, false, &backup, &held),
            ("a prompt nobody answers", Verb::PowerOff, critical, true, &backup, &held),
            ("a hold the lid passes", Verb::Suspend, lid, false, &player, &Refused::NotAllowed),
        ] {
            let logind = Logind { holds: vec![hold.clone()], others: true, ..Default::default() };
            let failed = zbus::block_on(async {
                let _logind = logind.on(&bus).await;
                let us = reprisebus::testbus::connect(&bus.1).await;
                call_on(&us, verb, how, prompts).await
            });
            assert_eq!(failed, Some(Failed::Refused(why.clone())), "{row}");
        }
    }

    #[test]
    fn only_the_lids_and_a_critical_batterys_sleep_go_over_the_persons_own_weak_hold() {
        // Run alone: the system bus is the process's.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let bus = reprisebus::testbus::bus_with_no_services();
        // SAFETY: this process runs no other test.
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &bus.1) };
        let ran = crate::harness::scratch().join("ran");
        let own_command = format!("touch {}", ran.display());
        use SleepBy::*;
        for (mode, uid, by, sleeps) in [
            ("block-weak", own(), Lid, true),
            ("block-weak", own(), CriticalBattery, true),
            ("block-weak", own(), Person, false),
            ("block-weak", own(), Idle, false),
            ("block-weak", own() + 1, Lid, false),
            ("block-weak", 0, Lid, false),
            ("block", own(), Lid, false),
            ("block", 0, Lid, false),
            ("block", 0, CriticalBattery, false),
        ] {
            let logind = Logind {
                holds: vec![inhibitor("sleep", "app", "Playing", mode, uid)],
                ..Default::default()
            };
            let slept = logind.slept.clone();
            let _logind = zbus::block_on(logind.on(&bus));
            for cmd in ["systemctl suspend", &own_command] {
                let row = (cmd, mode, uid, by);
                let mut h = crate::harness::Harness::new();
                h.output("TEST-1", 1024, 768);
                sleep_by(&mut h.state, Act::StandBy, cmd.into(), by);
                let told = h.state.dialogs.views.last().map(|v| v.dialog.text.clone());
                let named = told.is_some_and(|t| t.contains("app: Playing"));
                assert_eq!(named, !sleeps, "{row:?}");
            }
            let row = (mode, uid, by);
            assert_eq!(slept.load(Ordering::SeqCst), u64::from(sleeps), "{row:?}");
            assert_eq!(std::fs::remove_file(&ran).is_ok(), sleeps, "{row:?}");
        }
    }

    #[test]
    fn a_lid_whose_sleep_a_hold_refused_locks_and_sleeps_once_the_hold_is_gone() {
        use smithay::backend::input::{Switch, SwitchState};
        let update = inhibitor("sleep", "packagekit", "Installing", "block", 0);
        let player = inhibitor("sleep", "player", "Playing", "block-weak", own());
        let lid = |h: &mut crate::harness::Harness, to| {
            power::switch_toggled(&mut h.state, Some(Switch::Lid), to);
        };
        type Meanwhile = fn(&mut crate::harness::Harness);
        let held = Refused::Held(Vec::new());
        let rows: [(&str, &Refused, Meanwhile, usize); 4] = [
            ("shut", &held, |_| {}, 2),
            ("no hold", &Refused::NotAllowed, |_| {}, 1),
            (
                "opened",
                &held,
                |h| power::switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::Off),
                1,
            ),
            ("a monitor", &held, |h| drop(h.output("DP-1", 1920, 1080)), 1),
        ];
        for (row, why, meanwhile, attempts) in rows {
            let mut h = crate::harness::Harness::new();
            h.output("eDP-1", 1024, 768);
            // Its answer, that no system bus is there, comes after the one below.
            crate::fsjobs::setup(&mut h.state);
            ATTEMPTED.with_borrow_mut(Vec::clear);
            lid(&mut h, SwitchState::On);
            assert!(!h.state.console_locked(), "{row}");
            let id = h.state.powering.under_way.unwrap();
            let how = ATTEMPTED.with_borrow(|a| a[0]);
            answered(&mut h.state, id, Act::StandBy, how, Some(Failed::Refused(why.clone())));
            assert!(h.state.console_locked(), "{row}");
            power::report(
                &mut h.state,
                power::Report::Inhibitors(vec![update.clone(), player.clone()]),
            );
            assert_eq!(ATTEMPTED.with_borrow(Vec::len), 1, "{row}: the update goes on");
            meanwhile(&mut h);
            power::report(&mut h.state, power::Report::Inhibitors(vec![player.clone()]));
            assert_eq!(ATTEMPTED.with_borrow(Vec::len), attempts, "{row}");
        }
    }

    #[test]
    fn an_idle_sleep_a_hold_refused_runs_again_once_the_hold_is_gone_and_nobody_is_back() {
        let holds = |h: &mut crate::harness::Harness, list: &[Inhibitor]| {
            power::report(&mut h.state, power::Report::Inhibitors(list.to_vec()));
        };
        let refuse = |h: &mut crate::harness::Harness, why: &Refused| {
            let id = h.state.powering.under_way.unwrap();
            let how = ATTEMPTED.with_borrow(|a| *a.last().unwrap());
            answered(&mut h.state, id, Act::StandBy, how, Some(Failed::Refused(why.clone())));
        };
        let told = |h: &crate::harness::Harness| {
            (dialogs(h), h.state.lock.console.as_ref().unwrap().message().is_some())
        };
        let attempts = || ATTEMPTED.with_borrow(Vec::len);
        let download = inhibitor("sleep", "download", "Copying", "block-weak", own());
        let held = Refused::Held(vec![holder("download", "Copying", true)]);
        type Meanwhile = fn(&mut State);
        let asleep: Meanwhile = |s| {
            tell(s, Act::Hibernate, &Refused::NotAllowed);
            power::report(s, power::Report::Sleeping);
        };
        let rows: [(&str, &Refused, Meanwhile, bool, usize); 5] = [
            ("away", &held, |_| {}, true, 1),
            ("no hold", &Refused::NotAllowed, |_| {}, false, 1),
            ("back at the computer", &held, crate::idle::notify_activity, false, 1),
            ("the charger", &held, |s| power::report(s, power::Report::OnBattery(false)), false, 1),
            ("a sleep", &held, asleep, false, 0),
        ];
        for (row, why, meanwhile, again, boxes) in rows {
            let mut h = crate::harness::Harness::new();
            h.output("eDP-1", 1024, 768);
            // Its answer, that no system bus is there, comes after the one below.
            crate::fsjobs::setup(&mut h.state);
            power::report(&mut h.state, power::Report::OnBattery(true));
            ATTEMPTED.with_borrow_mut(Vec::clear);
            crate::idle::idle_for(&mut h.state, Duration::from_secs(21 * 60));
            refuse(&mut h, why);
            assert_eq!(told(&h), (1, true), "{row}");
            holds(&mut h, std::slice::from_ref(&download));
            h.run_for(50);
            assert_eq!(attempts(), 1, "{row}: the download goes on");
            meanwhile(&mut h.state);
            assert_eq!(told(&h), (boxes, boxes == 1), "{row}");
            holds(&mut h, &[]);
            if !again {
                h.run_for(50);
                assert_eq!(attempts(), 1, "{row}");
                continue;
            }
            h.until("the second sleep", |_| attempts() == 2);
            refuse(&mut h, why);
            assert_eq!(told(&h), (1, true), "{row}: held again");
            holds(&mut h, &[]);
            h.until("the third sleep", |_| attempts() == 3);
        }
    }

    #[test]
    fn holder_intake_caps_count_and_text() {
        let long = "x".repeat(10_000);
        let portal = portal_list(vec![("org.example.App".into(), long.clone(), 7); 10_000]);
        let block = |who: &str, why: &str| inhibitor("shutdown", who, why, "block", 0);
        let logind = blocks(&vec![block(&long, &long); 10_000], "shutdown", false);
        for list in [&portal, &logind] {
            assert_eq!(list.len(), HOLDERS_MAX);
            assert!(list.iter().all(|h| h.who.chars().count() <= HOLDER_WHO_CHARS
                && h.why.chars().count() <= HOLDER_WHY_CHARS));
        }
        let dirty = "Back\u{202e}up\n\0 photos";
        let portal = portal_list(vec![(dirty.into(), dirty.into(), 7)]);
        let logind = blocks(&[block(dirty, dirty)], "shutdown", false);
        for h in portal.iter().chain(&logind) {
            assert_eq!((h.who.as_str(), h.why.as_str()), ("Backup photos", "Backup photos"));
        }
        let text = reason(Act::TurnOff, &Refused::Held(logind));
        assert_eq!(text.lines().count(), 2, "one line for the holder: {text:?}");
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
                None,
                Updates::Leave,
                false,
                password,
                false,
            );
        };
        off(&mut h, "false", Password::Yes);
        assert!(!h.state.session_fade.fading_out(), "no fade before the answer");
        assert!(!crate::crash::is_ending(), "the session goes on");
        assert_eq!(h.state.dialogs.views.len(), 1, "the refusal's message box");
        off(&mut h, "true", Password::Yes);
        assert!(h.state.session_fade.fading_out());

        let mut h = fading();
        off(&mut h, "false", Password::No);
        assert!(h.state.session_fade.fading_out(), "without a password the fade goes first");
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
            None,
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
        h.state.config.power.poweroff = "false".into();
        begin_critical(&mut h.state, Act::TurnOff);
        h.until("the turn off is attempted", |_| ATTEMPTED.with_borrow(|a| !a.is_empty()));
        let how = ATTEMPTED.with_borrow(|a| a[0]);
        assert!(how.override_inhibitors, "{how:?}");
    }

    #[test]
    fn what_a_hold_refused_a_critical_battery_runs_again_once_the_hold_is_gone() {
        let backup = inhibitor("shutdown:sleep", "backup", "Copying", "block", 0);
        let player = inhibitor("sleep", "player", "Playing", "block-weak", own());
        let turn_off = Run { override_inhibitors: true, ..PLAIN };
        let to_sleep = Run { by: SleepBy::CriticalBattery, ..PLAIN };
        type Step = fn(&mut State);
        let plugged: Step = |s| power::report(s, power::Report::OnBattery(false));
        let pulled: Step = |s| power::report(s, power::Report::OnBattery(true));
        let charged: Step = |s| power::report(s, power::Report::Charge(80.0));
        let sleep: Step = |s| {
            power::report(s, power::Report::Sleeping);
            power::report(s, power::Report::Resumed);
        };
        fn answer(s: &mut State, failed: Failed) {
            let id = s.powering.under_way.unwrap();
            let how = ATTEMPTED.with_borrow(|a| a[0]);
            answered(s, id, Act::TurnOff, how, Some(failed));
        }
        let cancel: Step = |s| answer(s, Failed::Dismissed);
        let unanswered: Step = |s| answer(s, Failed::Refused(Refused::Held(Vec::new())));
        let lower_line: Step = |s| s.config.power.battery_critical = 4;
        let no_line: Step = |s| {
            s.config.power.battery_critical = 0;
            power::report(s, power::Report::Charge(0.0));
        };
        let no_action: Step =
            |s| s.config.power.critical_action = crate::config::PowerAction::Nothing;
        /// Whether it is on battery as the hold refuses, what is refused, whether under a password
        /// prompt, what comes before the hold ends, whether it runs again then.
        type Row<'a> = (&'a str, bool, Act, bool, &'a [Step], bool);
        let (off, nap, deep) = (Act::TurnOff, Act::StandBy, Act::Hibernate);
        let rows: &[Row] = &[
            ("refused", true, off, false, &[], true),
            ("then a charger for a second", true, off, false, &[plugged, pulled], false),
            ("then a sleep", true, off, false, &[sleep], false),
            ("then a lower line", true, off, false, &[lower_line], false),
            ("then no line, at 0 %", true, off, false, &[no_line], false),
            ("then no action", true, off, false, &[no_action], false),
            ("the prompt", true, off, true, &[], true),
            ("the prompt, its Cancel", true, off, true, &[cancel], false),
            ("a second at the prompt", true, off, true, &[plugged, pulled, unanswered], true),
            ("an hour", true, off, true, &[plugged, unanswered, charged, pulled], false),
            ("a charge in a sleep", true, off, true, &[sleep, charged, unanswered], false),
            ("a Stand By", true, nap, false, &[], true),
            ("a Hibernate", true, deep, false, &[], true),
            ("a Hibernate, then the charger", true, deep, false, &[plugged, pulled], false),
            ("just before the plug counts as pulled", false, nap, false, &[pulled], true),
            ("the prompt before that", false, off, true, &[pulled], true),
            ("a charger too weak", false, nap, false, &[], false),
            ("a charger too weak at first", false, nap, false, &[charged, pulled], false),
            ("a second as the programs close", false, off, false, &[pulled], true),
            ("an hour as they close", false, off, false, &[charged, pulled], false),
        ];
        for &(row, on_battery, act, prompted, meanwhile, again) in rows {
            let (critical, again_as) = match act {
                Act::TurnOff => (turn_off, Run { faded: true, ..turn_off }),
                _ => (to_sleep, to_sleep),
            };
            let mut h = locked();
            // The command's own answer comes after what the row does.
            crate::fsjobs::setup(&mut h.state);
            h.state.config.power.poweroff = "false".into();
            h.state.config.power.battery_critical = 5;
            power::report(&mut h.state, power::Report::OnBattery(on_battery));
            power::report(&mut h.state, power::Report::Charge(5.4));
            ATTEMPTED.with_borrow_mut(Vec::clear);
            if prompted {
                crate::lockview::unlock(&mut h.state);
                let (cmd, over) = (Some("false".into()), Password::OverInhibitors);
                go_on(&mut h.state, Goal::TurnOff, cmd, None, Updates::Leave, true, over, true);
                assert!(h.state.powering.busy(), "{row}");
            } else {
                let id = h.state.powering.begin();
                let held = Refused::Held(vec![holder("backup", "Copying", true)]);
                answered(&mut h.state, id, act, critical, Some(Failed::Refused(held)));
                let shown = h.state.dialogs.views.last().unwrap().dialog.text.clone();
                assert!(shown.contains(&critical_waits(act != Act::TurnOff)), "{shown}");
            }
            for step in meanwhile {
                step(&mut h.state);
            }
            ATTEMPTED.with_borrow_mut(Vec::clear);
            let ran = || ATTEMPTED.with_borrow(|a| a.first().copied());
            let begun = |s: &State| s.ending.is_some() || s.leaving.is_some() || ran().is_some();
            power::report(
                &mut h.state,
                power::Report::Inhibitors(vec![backup.clone(), player.clone()]),
            );
            assert!(!begun(&h.state), "{row}: the backup goes on");
            power::report(&mut h.state, power::Report::Inhibitors(vec![player.clone()]));
            assert_eq!(begun(&h.state), again, "{row}");
            if again {
                h.until("the second attempt", |_| ran().is_some());
                assert_eq!(ran(), Some(again_as), "{row}");
            }
        }
        crate::crash::not_ending();
    }

    #[test]
    fn a_dismissed_password_prompt_brings_the_desktop_back_without_a_message() {
        let mut h = fading();
        crate::crash::ending();
        h.state.session.kept = true;
        crate::sessionfade::out(&mut h.state, Box::new(|_| {}));
        assert!(h.state.session_fade.fading_out());
        let id = h.state.powering.begin();
        answered(&mut h.state, id, Act::TurnOff, PLAIN, Some(Failed::Dismissed));
        assert!(!h.state.session_fade.fading_out());
        assert!(!crate::crash::is_ending(), "the session goes on");
        assert!(!h.state.session.kept, "the session saves resume");
        assert!(h.state.dialogs.views.is_empty());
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
        assert_eq!(held_first(Ok(Vec::new())), None);
        assert_eq!(
            held_first(Ok(vec![backup.clone()])),
            Some(Refused::Held(vec![backup])),
            "whatever logind would do with it"
        );
        let unread = held_first(Err(zbus::Error::InvalidReply));
        assert_eq!(unread, Some(Refused::Held(Vec::new())), "unread");
    }

    #[test]
    fn only_an_override_skips_the_inhibitors() {
        assert_eq!(logind_flags(true), 0x10);
        assert_eq!(logind_flags(false), 0);
    }

    #[test]
    fn a_failed_command_reports_its_last_error_line_else_its_status() {
        use std::os::unix::process::ExitStatusExt;
        let st = std::process::ExitStatus::from_raw(1 << 8);
        assert_eq!(
            command_failure("off", &st, b"warning\nCall to PowerOff failed: Access denied\n\n"),
            "Call to PowerOff failed: Access denied"
        );
        assert_eq!(
            run("false hunter2", &crate::spawn::SessionEnv::default(), STDERR_AFTER_EXIT),
            Some(Refused::Failed("\"false\" failed (exit status: 1).".into())),
            "no argument, which may be a password"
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
            "Reprise could not restart the computer.\n\nYou are not allowed to restart the computer."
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
             You are not allowed to put the computer on stand by."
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
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let notepad = h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300));
        h.map_modal(&mut c, "reprise.notepad", notepad, (300, 200));
        let w = h.state.focused.expect("Save As has the keyboard");
        asking(&mut h, Goal::LogOff);
        hear(&mut h.state, vec![job()]);
        let i = prompt_index(&h.state).expect("the box");
        let (id, tree) = (h.state.dialogs.views[i].id, h.state.dialogs.views[i].tree);
        assert!(h.state.dialogs.views[i].dialog.on_taskbar());
        let window_over =
            |h: &crate::harness::Harness| draws_over(h, h.state.win(w).unwrap().tree, tree);
        assert!(!window_over(&h), "the box opens over the focused Save As");
        h.state.focus_window(w);
        assert!(!window_over(&h), "Save As, turned to, leaves it in sight");
        assert!(!h.state.dialog_has_keyboard());
        let i = prompt_index(&h.state).unwrap();
        assert!(!covers(&h, i, w), "beside it");
        h.state.focus_dialog(id);
        assert!(!window_over(&h));
        assert!(h.state.dialog_has_keyboard());
        h.state.focus_window(w);
        start(
            &mut h.state,
            Goal::LogOff,
            None,
            None,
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
        let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
        let taskmgr = h.map_titled(&mut c, "reprise.taskmgr", "Task Manager", (760, 560)).id;
        h.state.set_on_top(taskmgr, true);
        let notepad = h.map_titled(&mut c, "reprise.notepad", "notes.txt - Notepad", (400, 300)).id;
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
        assert!(draws_over(&h, tree, on_top) && draws_over(&h, tree, notes), "and after a restack");
    }
}
