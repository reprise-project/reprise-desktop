//! The login screen on the greeter's scene. Under `Host::Greeter` every key and press that no
//! open dialog or menu takes comes here, ahead of the binds (`keyroute`).

use reprisekit::interface::Interface;
use reprisekit::logon::{self, Logon, LogonAction, LogonUser, UserNote};
use repriselogin::greeter::{GreeterReply, Greeting, Note, Notice, PowerAction, UserEntry};
use smithay::backend::input::InputTime;
use smithay::input::keyboard::KeysymHandle;
use smithay::input::pointer::AxisFrame;
use smithay::utils::{Logical, Point};

use crate::compose::Compose;
use crate::compositor::State;
use crate::greeterconv::{Conversation, Step};
use crate::input::BTN_LEFT;
use crate::logonview::{self, Host, LogonView, Typed};
use crate::menuview::MenuKind;
use crate::startmenu::MenuItem;

#[derive(Default)]
pub struct GreeterView {
    /// The link to reprise-login closed; the greeter exits 1.
    pub lost: bool,
    pub login: Option<Greeter>,
    /// The screen reader Super+Alt+S started (`screenreader`).
    pub reader: Option<std::process::Child>,
    #[cfg(test)]
    pub heard: Vec<Heard>,
}

/// What reached the login screen, in order.
#[cfg(test)]
#[derive(Debug, PartialEq)]
pub enum Heard {
    Reply(GreeterReply),
    Key(Vec<u32>),
    Button(u32),
}

pub struct Greeter {
    pub view: LogonView,
    pub conv: Conversation,
    /// The session started; the loop stops after this turn.
    pub started: bool,
    /// The newest greeting's listed users, which the screen takes once no check holds it.
    users: Vec<UserEntry>,
    /// The interface and scheme the screen wears ([`crate::greeter::worn`]).
    worn: Worn,
}

type Worn = (Interface, Option<String>);

fn worn(g: &Greeting) -> Worn {
    let (interface, scheme) = crate::greeter::worn(g);
    (interface, scheme.map(str::to_owned))
}

/// The greeter's covers lie in `layers.background`, under any dialog.
const HOST: Host = Host {
    view: |s| Some((&mut s.greeter.login.as_mut()?.view, &s.text)),
    act,
    caps_lock: logonview::seat_caps_lock,
    moves: logonview::moves,
};

fn user_note(note: Note) -> UserNote {
    match note {
        Note::LoggedOn => UserNote::LoggedOn,
        Note::Remote => UserNote::Remote,
        Note::Locked => UserNote::Locked,
    }
}

/// The picture at `path`, at most [`USER_PICTURE`](crate::logonview::USER_PICTURE) a side: the
/// screen copies and compares its model on every key.
fn user_picture(path: &std::path::Path) -> Option<reprisekit::raster::Canvas> {
    use crate::startpanelview::picture::{decode_picture, picture_at, read_picture};
    let bytes = read_picture(path)?;
    let px = crate::logonview::USER_PICTURE as u32;
    decode_picture(&bytes, |b| {
        use image::ImageDecoder;
        let (w, h) = image::codecs::png::PngDecoder::new(std::io::Cursor::new(b))
            .map_err(|e| format!("bad png header: {e}"))?
            .dimensions();
        match w > px || h > px {
            true => picture_at(b, px, px),
            false => reprisekit::icontheme::png_to_canvas(b, 4096),
        }
    })
    .map_err(|e| log::debug!("user picture {}: {e}", path.display()))
    .ok()
}

/// The screen's tiles for a greeting's `users`, each picture read and decoded.
fn logon_users(users: &[UserEntry]) -> Vec<LogonUser> {
    users
        .iter()
        .map(|u| LogonUser {
            name: u.name.clone(),
            real_name: u.real_name.clone(),
            picture: (u.picture.as_deref()).and_then(user_picture),
            note: u.note.map(user_note),
            stock: reprisekit::art::userpic::stock_of(&u.name),
        })
        .collect()
}

/// Starts the login screen from reprise-login's `greeting`.
pub fn setup(state: &mut State, g: Greeting) {
    let worn = worn(&g);
    let model = screen(&g, worn.0);
    state.greeter.login = Some(Greeter {
        view: LogonView::new(model, state.compose.as_ref().map(Compose::over)),
        conv: Conversation::default(),
        started: false,
        users: if g.show_users { g.users } else { Vec::new() },
        worn,
    });
    refit(state);
    came_forward(state);
}

/// The login screen `g` asks for, in `interface`. Glass opens on every tile while another listed
/// account than the console's last one is logged on, so its session is one click away; the
/// ended-early notice keeps the last user's tile, the only screen that shows it.
fn screen(g: &Greeting, interface: Interface) -> Logon {
    let users = logon_users(&g.users);
    let mut model = Logon::new(interface, users, g.show_users, g.last_user.as_deref());
    model.over_picture = crate::greeter::background(g).is_some();
    model.ease_of_access = true;
    let last = g.recent_user.as_ref().or(g.last_user.as_ref());
    let another_in = (g.users.iter()).any(|u| u.note.is_some() && Some(&u.name) != last);
    if interface == Interface::Glass
        && g.show_users
        && another_in
        && g.notice != Some(Notice::SessionEndedEarly)
    {
        model.pick_user(g.last_user.as_deref());
    }
    if g.notice == Some(Notice::SessionEndedEarly) {
        model.info(logon::text::session_ended_early());
    }
    if g.notice == Some(Notice::SwitchUser) {
        model.pick_user(g.recent_user.as_deref());
    }
    model
}

/// One reply from reprise-login, in the order it sent them; none counts once the link is lost.
pub fn reply(state: &mut State, reply: GreeterReply) {
    #[cfg(test)]
    state.greeter.heard.push(Heard::Reply(reply.clone()));
    if state.greeter.lost {
        return;
    }
    let Some(g) = state.greeter.login.as_mut() else {
        return;
    };
    if let GreeterReply::Greeting(fresh) = &reply {
        if g.worn != worn(fresh) && rewear(state, fresh) {
            return;
        }
        let Some(g) = state.greeter.login.as_mut() else {
            return;
        };
        if let Some(action) = catch_up(g, fresh) {
            act(state, action);
        }
        return update(state);
    }
    for step in g.conv.on_reply(reply) {
        apply(state, step);
    }
    let login = state.greeter.login.as_mut().filter(|g| !g.started);
    if let Some(action) = login.and_then(follow_users) {
        act(state, action);
    }
    update(state);
}

/// The screen takes the newest greeting's list when its tiles differ from it. A check in flight
/// may decline it, and the next reply offers it again.
fn follow_users(g: &mut Greeter) -> Option<LogonAction> {
    let shown = (g.view.model.users.iter()).map(|u| (&u.name, &u.real_name));
    if shown.eq(g.users.iter().map(|u| (&u.name, &u.real_name))) {
        return None;
    }
    let names: Vec<&str> = g.users.iter().map(|u| u.name.as_str()).collect();
    if !g.view.model.takes_users(&names) {
        return None;
    }
    g.view.model.set_users(logon_users(&g.users))
}

/// The High Contrast switch changed what the screen wears: the look follows at once. True when the
/// interface changed with it (Blue's High Contrast is Classic's): the screen then starts afresh
/// from `fresh`, cancelling a login in progress.
fn rewear(state: &mut State, fresh: &Greeting) -> bool {
    let worn = worn(fresh);
    log::info!(
        "greeter: the login screen wears {} {}",
        worn.0.as_str(),
        worn.1.as_deref().unwrap_or("in its default scheme")
    );
    crate::configwatch::reload(state, crate::greeter::config_from(fresh));
    let Some(g) = state.greeter.login.as_mut() else {
        return false;
    };
    let afresh = g.view.model.interface != worn.0;
    let cancel = if afresh {
        g.view.model = screen(fresh, worn.0);
        g.users = if fresh.show_users {
            fresh.users.clone()
        } else {
            Vec::new()
        };
        g.conv.cancel()
    } else {
        g.view.model.over_picture = crate::greeter::background(fresh).is_some();
        None
    };
    g.worn = worn;
    if let Some(req) = cancel {
        crate::greeterlink::send(state, &req);
    }
    refit(state);
    match afresh {
        true => came_forward(state),
        false => redraw(state),
    }
    afresh
}

/// A later Greeting, in place: the list follows accounts added and removed, the tiles' notes and
/// the notice catch up with the sessions, and Switch User's opens on the tiles or an empty name.
fn catch_up(g: &mut Greeter, fresh: &Greeting) -> Option<LogonAction> {
    g.users = if fresh.show_users {
        fresh.users.clone()
    } else {
        Vec::new()
    };
    let cancel = follow_users(g);
    for u in &mut g.view.model.users {
        let note = fresh
            .users
            .iter()
            .find(|f| f.name == u.name)
            .and_then(|f| f.note);
        u.note = note.map(user_note);
    }
    match fresh.notice {
        Some(Notice::SessionEndedEarly) => g.view.model.info(logon::text::session_ended_early()),
        Some(Notice::SwitchUser) => {
            return (g.view.model)
                .pick_user(fresh.recent_user.as_deref())
                .or(cancel);
        }
        _ => {}
    }
    cancel
}

fn apply(state: &mut State, step: Step) {
    if let Step::Send(req) = &step {
        crate::greeterlink::send(state, req);
        return;
    }
    let Some(g) = state.greeter.login.as_mut() else {
        return;
    };
    if step == Step::Started {
        g.started = true;
        state.signal.stop();
        return;
    }
    crate::greeterconv::show(&mut g.view.model, step);
}

/// The greeter started or its seat came back to it: the screen enters.
pub fn came_forward(state: &mut State) {
    let Some(g) = state.greeter.login.as_mut() else {
        return;
    };
    g.view.model.enter();
    redraw(state);
}

/// The link to reprise-login closed or broke: nothing can log in through this greeter.
pub fn lost(state: &mut State) {
    log::error!("greeter: lost the link to the login manager");
    state.greeter.lost = true;
    state.signal.stop();
}

/// A press `h` decoded for the login screen, inside the keyboard's filter.
pub fn decode(state: &mut State, h: &KeysymHandle<'_>) -> Option<Typed> {
    #[cfg(test)]
    state.greeter.heard.push(Heard::Key(
        h.modified_syms().iter().map(|s| s.raw()).collect(),
    ));
    logonview::decode(state, &HOST, h)
}

pub fn key(state: &mut State, typed: Option<Typed>) {
    logonview::key(state, &HOST, typed);
}

pub fn type_text(state: &mut State, text: &str) {
    logonview::type_text(state, &HOST, text);
}

pub fn repeat_backspace(state: &mut State) {
    logonview::repeat_backspace(state, &HOST);
}

/// A press beside any dialog or menu: one closes an open menu, one beside an open dialog does
/// nothing, and otherwise a left press clicks the part under it.
pub fn button(state: &mut State, button: u32, pos: Point<f64, Logical>) {
    #[cfg(test)]
    state.greeter.heard.push(Heard::Button(button));
    if !state.menus.is_empty() {
        state.close_menu();
        return;
    }
    if button != BTN_LEFT || !state.dialogs.views.is_empty() {
        return;
    }
    logonview::click(state, &HOST, pos);
}

pub fn motion(state: &mut State, pos: Point<f64, Logical>, time: InputTime) {
    logonview::motion(state, &HOST, pos, time);
}

pub fn wheel(state: &mut State, frame: &AxisFrame) {
    logonview::wheel(state, &HOST, frame);
}

/// Turn Off or Restart, from the Turn Off dialog or Glass's power button and menu.
pub fn power(state: &mut State, action: PowerAction) {
    let Some(g) = state.greeter.login.as_mut() else {
        return;
    };
    for req in g.conv.power(action) {
        crate::greeterlink::send(state, &req);
    }
}

fn act(state: &mut State, action: LogonAction) {
    let Some(g) = state.greeter.login.as_mut() else {
        return;
    };
    match action {
        LogonAction::Submit { user } => {
            if let Some(req) = g.conv.on_submit(&mut g.view.model, user) {
                crate::greeterlink::send(state, &req);
            }
        }
        LogonAction::Cancel => {
            if let Some(req) = g.conv.cancel() {
                crate::greeterlink::send(state, &req);
            }
        }
        LogonAction::Power if g.view.model.interface == Interface::Glass => {
            power(state, PowerAction::PowerOff);
        }
        LogonAction::Power => state.open_dialog(crate::dialog::Dialog::greeter_turn_off()),
        LogonAction::PowerMenu => open_power_menu(state),
        LogonAction::NextLayout => state.next_layout(),
        LogonAction::EaseOfAccess => {
            let on = !crate::highcontrast::is_on(&state.config);
            state.open_dialog(crate::dialog::Dialog::high_contrast_prompt(on, false));
        }
        LogonAction::SwitchUser | LogonAction::Media(_) => {}
    }
}

/// Restart and Shut down, over the screen's power arrow.
fn open_power_menu(state: &mut State) {
    let items = vec![
        MenuItem::item(&logon::text::restart()),
        MenuItem::item(&logon::text::power_off()),
    ];
    let kind = MenuKind::GreeterPower(vec![PowerAction::Reboot, PowerAction::PowerOff]);
    logonview::open_power_menu(state, &HOST, items, kind);
}

/// The login screen as a reader sees it, while it shows.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    state.greeter.login.as_ref()?.view.access()
}

/// Cover every output, clear over a background or Glass's wallpaper, with the screen on the
/// greeting's primary one while shown, else the first in layout order. Runs on layout changes.
pub fn refit(state: &mut State) {
    let outputs = logonview::shown_outputs(state);
    let primary = state.config.primary_output_name();
    let screen_on = (outputs.iter())
        .find(|o| Some(o.name().as_str()) == primary)
        .or(outputs.first());
    let over_picture = (state.greeter.login.as_ref()).is_some_and(|g| g.view.model.over_picture);
    let fit = logonview::Fit {
        layer: state.layers.background,
        screen_on,
        color: (!over_picture)
            .then(|| logonview::backdrop(state))
            .flatten(),
        wall: false,
        outputs: outputs.clone(),
    };
    logonview::refit(state, &HOST, fit);
}

/// The greeting's background did not load: the login screen takes its interface's own look.
pub fn background_failed(state: &mut State) {
    let Some(g) = state.greeter.login.as_mut() else {
        return;
    };
    if !g.view.model.over_picture {
        return;
    }
    log::warn!("greeter: the background did not load; showing the default");
    g.view.model.over_picture = false;
    let fallback = crate::greeter::default_wallpaper(state.config.interface);
    state.config.wallpaper.image = fallback.clone();
    state.set_wallpaper(fallback.as_deref());
    refit(state);
}

pub fn redraw(state: &mut State) {
    logonview::redraw(state, &HOST);
}

/// [`redraw`] after a change to the model alone: see [`logonview::update`].
pub fn update(state: &mut State) {
    logonview::update(state, &HOST);
}

/// `output` is about to render: the login screen there steps what plays on it.
pub fn frame(state: &mut State, output: &smithay::output::Output) {
    logonview::frame(state, &HOST, output);
}

#[cfg(test)]
mod tests;
