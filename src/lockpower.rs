//! The lock's power menu: Stand By, plus Restart and Turn Off under reprise-login when neither
//! someone else's work nor an autologin stands in the way ([`alone`]). Both ask once more over
//! unsaved work ([`warn`]).

use std::path::Path;
use std::time::Instant;

use reprisekit::controls::endsession::Goal;
use reprisekit::controls::form::CONSENT_ARM;
use reprisekit::{kit_tr, tr};

use crate::compositor::State;
use crate::console::Side;
use crate::inputproto::InputSource;
use crate::lockview::{self, Origin};
use crate::menuview::{MenuKind, Rows};
use crate::startmenu::MenuItem;

/// Each runs its `[power]` command through `sessionend`, so logind's block inhibitors hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockPower {
    StandBy,
    Restart,
    TurnOff,
}

/// Never while a remote viewer drives the seat, nor without a row to offer.
pub fn offered(state: &State, side: Side) -> bool {
    side == Side::Console
        && !crate::console::remote_side(state)
        && !state.remote_controlled()
        && (standby(state) || state.login_link.is_some())
}

fn standby(state: &State) -> bool {
    !state.config.power.standby.trim().is_empty()
}

fn at_the_computer(state: &State) -> bool {
    state.inputproto.source == InputSource::Physical
}

/// Never outside reprise-login, whose autologin can't be read.
fn alone_check(state: &State) -> fn() -> bool {
    match state.login_link {
        Some(_) => state.lock.helpers.alone,
        None => || false,
    }
}

/// The computer's own power button on a locked screen, when it asks what to do.
pub fn button(state: &mut State) {
    if menu_open(state) {
        return close(state);
    }
    if offered(state, Side::Console) {
        return open(state, Side::Console);
    }
    if lockview::screen_shows(state, Side::Console) {
        lockview::refused(state, kit_tr!("logon-unlock-to-power"));
    }
}

/// Shows once `Helpers::alone` has answered off the loop.
pub fn open(state: &mut State, side: Side) {
    if !offered(state, side) || !at_the_computer(state) || menu_open(state) {
        return;
    }
    let alone = alone_check(state);
    state.spawn_job(move || {
        let alone = alone();
        Box::new(move |state: &mut State| show(state, alone))
    });
}

fn show(state: &mut State, alone: bool) {
    if !offered(state, Side::Console) || !lockview::screen_shows(state, Side::Console) {
        return;
    }
    if menu_open(state) {
        return;
    }
    let rows = rows(standby(state), alone);
    if !alone {
        lockview::refused(state, kit_tr!("logon-unlock-to-power"));
    }
    if rows.is_empty() {
        return;
    }
    let rows = rows.into_iter().map(|r| (MenuItem::item(&label(r)), Some(r))).collect();
    open_menu(state, rows, None);
}

fn open_menu(state: &mut State, rows: Rows<LockPower>, asked: Option<Instant>) {
    let (items, rows) = crate::menuview::split(rows);
    let host = lockview::host(Side::Console);
    crate::logonview::open_power_menu(state, host, items, MenuKind::LockPower { rows, asked });
}

/// Anyone at the computer reads it: it names no program, window or file.
fn warn(state: &mut State, p: LockPower) {
    if !lockview::screen_shows(state, Side::Console) {
        return;
    }
    let text = tr!("pow-lock-unsaved");
    let rows = vec![
        (MenuItem::heading(text.clone()), None),
        (MenuItem::item(&kit_tr!("cancel")), None),
        (MenuItem::item(&label(p)), Some(p)),
    ];
    open_menu(state, rows, Some(Instant::now()));
    if let Some(m) = state.menus.first_mut() {
        m.name = Some(text);
    }
    state.enter_menu_keys();
    state.light_first_row(0);
}

fn rows(standby: bool, alone: bool) -> Vec<LockPower> {
    let ends = [LockPower::Restart, LockPower::TurnOff];
    (standby.then_some(LockPower::StandBy).into_iter())
        .chain(ends.into_iter().filter(|_| alone))
        .collect()
}

pub(crate) fn label(p: LockPower) -> String {
    match p {
        LockPower::StandBy => kit_tr!("powerpanel-stand-by"),
        LockPower::Restart => kit_tr!("powerpanel-restart"),
        LockPower::TurnOff => kit_tr!("powerpanel-turn-off"),
    }
}

/// Restart and Turn Off ask `Helpers::alone` again first, then `Helpers::unsaved`, unless [`warn`]
/// `asked` already. An end that waits under the lock waits for unsaved work.
pub fn pick(state: &mut State, p: LockPower, asked: Option<Instant>) {
    if !offered(state, Side::Console) || !at_the_computer(state) {
        return;
    }
    if p == LockPower::StandBy {
        let cmd = state.config.power.standby.clone();
        return crate::sessionend::sleep(state, crate::sessionend::Act::StandBy, cmd);
    }
    // The second press of a double click on the menu's row lands on the question's.
    if asked.is_some_and(|at| at.elapsed() < CONSENT_ARM) {
        return warn(state, p);
    }
    let alone = alone_check(state);
    let unsaved = state.lock.helpers.unsaved;
    let waits = state.ending.is_some();
    state.spawn_job(move || {
        let alone = alone();
        let warns = alone && asked.is_none() && (waits || unsaved());
        Box::new(move |state: &mut State| end(state, p, alone, warns))
    });
}

fn end(state: &mut State, p: LockPower, alone: bool, warns: bool) {
    if !offered(state, Side::Console) || !state.console_locked() {
        return;
    }
    if !alone {
        return lockview::refused(state, kit_tr!("logon-unlock-to-power"));
    }
    if warns {
        return warn(state, p);
    }
    let cfg = &state.config.power;
    let (goal, cmd) = match p {
        LockPower::Restart => (Goal::Restart, cfg.reboot.clone()),
        _ => (Goal::TurnOff, cfg.poweroff.clone()),
    };
    // One that waits at its box, which nobody can answer here, would only be joined.
    crate::sessionend::take_down(state);
    crate::sessionend::begin(state, goal, Some(cmd), Origin::Console);
}

/// No other menu opens while locked.
pub fn menu_open(state: &State) -> bool {
    (state.menus.iter()).any(|m| matches!(m.kind, MenuKind::LockPower { .. }))
}

pub fn close(state: &mut State) {
    if menu_open(state) {
        state.close_menu();
    }
}

/// No other session in logind holds someone's work, and login.toml logs no one in by themselves.
/// Blocks on the system bus; any doubt reads as not alone.
pub fn alone() -> bool {
    if autologin(Path::new(repriselogin::machine::MACHINE_CONFIG)) {
        return false;
    }
    zbus::block_on(only_session()).unwrap_or_else(|e| {
        log::warn!("lock: cannot list logind's sessions ({e}); no Restart or Turn Off");
        false
    })
}

/// True also when the file can't be read.
fn autologin(path: &Path) -> bool {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            (repriselogin::machine::MachineConfig::parse(&text).0).login.autologin_user.is_some()
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            log::warn!("lock: {}: {e}", path.display());
            true
        }
    }
}

async fn only_session() -> zbus::Result<bool> {
    use crate::power::{LOGIN1_MANAGER, LOGIN1_NAME, LOGIN1_PATH, LOGIN1_SESSION};
    let conn = zbus::Connection::system().await?;
    let login1 = zbus::Proxy::new(&conn, LOGIN1_NAME, LOGIN1_PATH, LOGIN1_MANAGER).await?;
    let own = crate::power::session_path(&login1).await?;
    let reply = login1.call_method("ListSessions", &()).await?;
    type Listed = (String, u32, String, String, zbus::OwnedObjectPath);
    for (id, _, user, _, path) in reply.body().deserialize::<Vec<Listed>>()? {
        if path == own {
            continue;
        }
        let session = reprisebus::props(&conn, LOGIN1_NAME, path.as_str(), LOGIN1_SESSION).await?;
        let text = |k| reprisebus::prop::<String>(&session, k).ok_or(zbus::Error::MissingField);
        let class = text("Class")?;
        if repriselogin::holds_work(&class, text("State")? == "closing") {
            log::info!("lock: session {id} of {user} ({class}) keeps Restart and Turn Off off");
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
