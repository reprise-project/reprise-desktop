//! The login screen. Under `Host::Greeter` every key and press no open dialog or menu takes comes
//! here, ahead of the binds (`keyroute`).

use reprisekit::controls::easeofaccess::{self, Fields};
use reprisekit::interface::Interface;
use reprisekit::kit_tr;
use reprisekit::logon::{Logon, LogonAction, LogonUser, Part, UserNote};
use repriselogin::greeter::{GreeterReply, Greeting, Note, Notice, PowerAction, UserEntry};
use smithay::backend::input::InputTime;
use smithay::input::keyboard::KeysymHandle;
use smithay::input::pointer::AxisFrame;
use smithay::utils::{Logical, Point};

use crate::compose::Compose;
use crate::compositor::State;
use crate::config::primary_output;
use crate::dialog::Kind;
use crate::greeterconv::{Conversation, Step};
use crate::input::BTN_LEFT;
use crate::logonview::{self, Host, LogonView, Typed};
use crate::menuview::MenuKind;
use crate::startmenu::MenuItem;

#[derive(Default)]
pub struct GreeterView {
    /// The link to reprise-login; the greeter then exits 1.
    pub lost: bool,
    pub login: Option<Greeter>,
    /// The screen reader this screen started (`screenreader`).
    pub reader: Option<std::process::Child>,
    #[cfg(test)]
    pub heard: Vec<Heard>,
}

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
    /// The loop stops after this turn.
    pub started: bool,
    /// The newest greeting's, which the screen takes once no check holds it.
    users: Vec<UserEntry>,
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

/// At most [`USER_PICTURE`](crate::logonview::USER_PICTURE) a side: the screen copies and compares
/// its model on every key.
fn user_picture(path: &std::path::Path) -> Option<reprisekit::raster::Canvas> {
    use crate::startpanelview::picture::{decode_picture, picture_at, read_picture};
    let bytes = read_picture(path)?;
    let px = crate::logonview::USER_PICTURE as u32;
    decode_picture(&bytes, |b| {
        use image::ImageDecoder;
        let (w, h) = reprisefs::pngturn::decoder(b)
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

/// Classic draws no picture, so none is decoded for it.
fn logon_users(users: &[UserEntry], interface: Interface) -> Vec<LogonUser> {
    let stock = crate::lock::stock_pictures();
    users
        .iter()
        .map(|u| LogonUser {
            name: u.name.clone(),
            real_name: u.real_name.clone(),
            picture: (u.picture.as_deref().filter(|_| interface != Interface::Classic))
                .and_then(user_picture),
            note: u.note.map(user_note),
            stock: stock.of(&u.name),
        })
        .collect()
}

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

/// Glass opens on every tile while another account than the console's last one is logged on, so its
/// session is one click away; the ended-early notice keeps the last user's tile, the only screen
/// that shows it.
fn screen(g: &Greeting, interface: Interface) -> Logon {
    let users = logon_users(&g.users, interface);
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
        model.info(kit_tr!("logon-session-ended-early"));
    }
    if g.notice == Some(Notice::SwitchUser) {
        model.pick_user(g.recent_user.as_deref());
    }
    model
}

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

/// A check in flight may decline the list; the next reply offers it again.
fn follow_users(g: &mut Greeter) -> Option<LogonAction> {
    let shown = (g.view.model.users.iter()).map(|u| (&u.name, &u.real_name));
    if shown.eq(g.users.iter().map(|u| (&u.name, &u.real_name))) {
        return None;
    }
    let names: Vec<&str> = g.users.iter().map(|u| u.name.as_str()).collect();
    if !g.view.model.takes_users(&names) {
        return None;
    }
    let users = logon_users(&g.users, g.view.model.interface);
    g.view.model.set_users(users)
}

/// Puts on what the High Contrast switch chose. True when the interface changed with it (Blue's
/// High Contrast is Classic's): the screen then starts afresh, cancelling a login in progress.
fn rewear(state: &mut State, fresh: &Greeting) -> bool {
    let worn = worn(fresh);
    let mut config = crate::greeter::config_from(fresh);
    // No greeting carries the key aids switched on at this screen.
    config.accessibility = state.config.accessibility.clone();
    crate::configwatch::reload(state, config);
    tick_aid(state, easeofaccess::HIGH_CONTRAST, crate::highcontrast::is_on(&state.config));
    let Some(g) = state.greeter.login.as_mut() else {
        return false;
    };
    let afresh = g.view.model.interface != worn.0;
    let cancel = if afresh {
        let last_user = picked(&g.view.model).or_else(|| fresh.last_user.clone());
        g.view.model = screen(&Greeting { last_user, ..fresh.clone() }, worn.0);
        g.users = if fresh.show_users { fresh.users.clone() } else { Vec::new() };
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

fn picked(m: &Logon) -> Option<String> {
    let name = match m.focus {
        Part::Tile(i) => &m.users[i].name,
        _ => m.name.text(),
    };
    (!name.is_empty()).then(|| name.to_string())
}

/// A later Greeting: the list, the tiles' notes and the notice follow it in place, and Switch
/// User's opens on the tiles or an empty name.
fn catch_up(g: &mut Greeter, fresh: &Greeting) -> Option<LogonAction> {
    g.users = if fresh.show_users { fresh.users.clone() } else { Vec::new() };
    let cancel = follow_users(g);
    for u in &mut g.view.model.users {
        let note = fresh.users.iter().find(|f| f.name == u.name).and_then(|f| f.note);
        u.note = note.map(user_note);
    }
    match fresh.notice {
        Some(Notice::SessionEndedEarly) => g.view.model.info(kit_tr!("logon-session-ended-early")),
        Some(Notice::SwitchUser) => {
            return (g.view.model).pick_user(fresh.recent_user.as_deref()).or(cancel);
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
    if let Some(action) = crate::greeterconv::show(&mut g.view.model, step) {
        act(state, action);
    }
}

/// The greeter started or its seat came back to it.
pub fn came_forward(state: &mut State) {
    let Some(g) = state.greeter.login.as_mut() else {
        return;
    };
    g.view.model.enter();
    redraw(state);
}

/// Nothing can log in through this greeter any more.
pub fn lost(state: &mut State) {
    log::error!("greeter: lost the link to the login manager");
    state.greeter.lost = true;
    state.signal.stop();
}

/// Inside the keyboard's filter.
pub fn decode(state: &mut State, h: &KeysymHandle<'_>) -> Vec<Typed> {
    #[cfg(test)]
    state.greeter.heard.push(Heard::Key(h.modified_syms().iter().map(|s| s.raw()).collect()));
    logonview::decode(state, &HOST, h)
}

pub fn key(state: &mut State, typed: Vec<Typed>) {
    logonview::keys(state, &HOST, typed);
}

pub fn type_text(state: &mut State, text: &str) {
    logonview::type_text(state, &HOST, text);
}

pub fn repeat_backspace(state: &mut State) {
    logonview::repeat_backspace(state, &HOST);
}

/// A press beside any dialog or menu.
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
            let fields = Fields {
                high_contrast: crate::highcontrast::is_on(&state.config),
                reader: state.greeter_reader(),
            };
            state.open_dialog(crate::dialog::Dialog::ease_of_access(&fields));
        }
        LogonAction::SwitchUser | LogonAction::Media(_) => {}
    }
}

/// The Ease of Access box's OK.
pub fn set_aids(state: &mut State, high_contrast: bool, reader: bool) {
    if state.greeter.reader.is_some() != reader {
        state.toggle_screen_reader();
    }
    state.set_high_contrast(high_contrast);
}

/// The keys of `aid` work over the open Ease of Access box too, whose check box follows them.
pub fn tick_aid(state: &mut State, aid: &'static str, on: bool) {
    for i in 0..state.dialogs.views.len() {
        let form = state.dialogs.views[i].dialog.form_mut();
        if let Some(f) = form.filter(|f| f.kind == Kind::EaseOfAccess) {
            f.form.set_check(aid, on);
            state.redraw_dialog(i);
        }
    }
}

/// Over the screen's power arrow.
fn open_power_menu(state: &mut State) {
    let items = vec![
        MenuItem::item(&kit_tr!("powerpanel-restart")),
        MenuItem::item(&kit_tr!("logon-power-off")),
    ];
    let kind = MenuKind::GreeterPower(vec![PowerAction::Reboot, PowerAction::PowerOff]);
    logonview::open_power_menu(state, &HOST, items, kind);
}

pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    state.greeter.login.as_ref()?.view.access()
}

/// Covers every output; the screen itself is on the greeting's primary one, else the first in
/// layout order.
pub fn refit(state: &mut State) {
    let outputs = logonview::shown_outputs(state);
    let primary = primary_output(&state.config.outputs, state.connected_monitors());
    let screen_on =
        (outputs.iter()).find(|o| Some(o.name().as_str()) == primary).or(outputs.first());
    let over_picture = (state.greeter.login.as_ref()).is_some_and(|g| g.view.model.over_picture);
    let fit = logonview::Fit {
        layer: state.layers.background,
        screen_on,
        color: (!over_picture).then(|| logonview::backdrop(state)).flatten(),
        wall: false,
        outputs: outputs.clone(),
    };
    logonview::refit(state, &HOST, fit);
}

/// The login screen then takes its interface's own look.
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

pub fn update(state: &mut State) {
    logonview::update(state, &HOST);
}

/// `output` is about to render.
pub fn frame(state: &mut State, output: &smithay::output::Output) {
    logonview::frame(state, &HOST, output);
}

#[cfg(test)]
mod tests;
