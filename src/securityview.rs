//! The security page on the scene: `reprisekit::security`'s page on the output under the pointer
//! and its backdrop over every other output, each cover a tree in `layers.menu` tagged
//! `SceneOwner::Security`, opened by the `security` bind (Ctrl+Alt+Delete by default). It takes
//! every key press and the pointer while up and locks nothing by itself; Escape, Cancel, a pick,
//! the lock, losing a covered output and a reload that moves the bar close it. A look, scale,
//! font or layout change draws it again.

use reprisekit::controls::endsession::Goal;
use reprisekit::interfaces::security::{draw_security, security_layout};
use reprisekit::security::{self, Event, Item, Key, Part, Security, SecurityLayout};
use reprisescene::BufferId;
use smithay::output::Output;

use crate::compositor::{SceneOwner, State};
use crate::config::Action;
use crate::input::BTN_LEFT;
use crate::keys;
use crate::lockpower::LockPower;
use crate::lockview::Origin;
use crate::logonview::Cover;
use crate::menuview::{MenuFrom, MenuKind};
use crate::output::upload_scaled;
use crate::raster::Rect;
use crate::startmenu::{MenuItem, MenuStyle};

/// The program Change a password opens, on your account's Password tab.
const ACCOUNTS: &str = "reprise-accounts";
const PASSWORD_COMMAND: &str = "reprise-accounts --remote-password";

/// `State::security`: the open page.
#[derive(Default)]
pub struct SecurityView {
    shown: Option<Shown>,
}

struct Shown {
    model: Security,
    /// The output the page shows on; the others show its backdrop.
    output: Output,
    /// Layout coordinates.
    layout: SecurityLayout,
    /// The backdrop colour, under Glass the wallpaper over it, and on the page's output the page.
    covers: Vec<Cover>,
}

impl SecurityView {
    pub fn is_open(&self) -> bool {
        self.shown.is_some()
    }
}

/// The items this page cannot do: Switch User without a login screen to switch to, Change a
/// password without the accounts program or `passwd`.
fn greyed(state: &State) -> Vec<Item> {
    let find = reprisefs::autostart::find_program;
    let mut greyed = Vec::new();
    if !crate::console::disconnect_offered(state) && !crate::loginlink::desk_offers(state) {
        greyed.push(Item::SwitchUser);
    }
    if find(ACCOUNTS).is_none() || find("passwd").is_none() {
        greyed.push(Item::Password);
    }
    greyed
}

/// The `security` bind: open the page, closing every other popup; a second press leaves it be.
pub fn open(state: &mut State) {
    if state.security.shown.is_some() || state.desktop_locked() {
        return;
    }
    state.cancel_interaction();
    for p in crate::popups::Popup::ALL {
        p.close(state);
    }
    let p = state.pointer_location();
    let Some(output) = (state.output_at(p.x, p.y)).or_else(|| state.console_primary()) else {
        return;
    };
    let mut model = Security::new(state.config.interface, greyed(state));
    model.disconnect = crate::console::disconnect_offered(state);
    model.underlined = state.key_input.last_key_input;
    let mut covers = Vec::new();
    for o in crate::logonview::shown_outputs(state) {
        let b = state.layout_box(Some(&o));
        let scene = &mut state.scene;
        let tree = scene.tree_create(state.layers.menu);
        scene.set_data(tree, Some(SceneOwner::Security));
        crate::glass::leave_out(scene, tree);
        crate::output::keep_on(scene, tree, &o);
        scene.set_position(tree, b.x, b.y);
        let rect = scene.rect_create(tree, (b.width, b.height), [0.0; 4]);
        covers.push(Cover {
            output: o,
            tree,
            rect,
            wall: None,
            screen: None,
        });
    }
    state.security.shown = Some(Shown {
        model,
        output,
        layout: SecurityLayout::default(),
        covers,
    });
    redraw(state);
}

pub fn hide(state: &mut State) {
    let Some(s) = state.security.shown.take() else {
        return;
    };
    for c in s.covers {
        state.destroy_redrawn(c.tree);
    }
    crate::access::touch(state);
}

/// The output the page shows on while it is up, or a covered output the scene lost, so
/// `Popup::close_off_scene` closes the page with any of them.
pub fn open_on(state: &State) -> Option<Output> {
    let s = state.security.shown.as_ref()?;
    let outputs = state.scene.outputs();
    let gone = (s.covers.iter()).find(|c| !outputs.contains(&c.output));
    Some(gone.map_or(&s.output, |c| &c.output).clone())
}

/// Paint every cover again: the backdrop, Glass's wallpaper unless a High Contrast scheme is
/// worn, and the page in the interface in force.
pub(crate) fn redraw(state: &mut State) {
    let color = (crate::logonview::backdrop(state))
        .unwrap_or_else(|| state.config.theme.colors.background.as_f32());
    let interface = state.config.interface;
    let glass = crate::logonview::over_wallpaper(state);
    let Some(s) = state.security.shown.as_mut() else {
        return;
    };
    s.model.interface = interface;
    let mut covers = std::mem::take(&mut s.covers);
    let page_on = s.output.clone();
    for c in &mut covers {
        let b = state.layout_box(Some(&c.output));
        state.scene.set_position(c.tree, b.x, b.y);
        state.scene.rect_set_size(c.rect, (b.width, b.height));
        state.scene.rect_set_color(c.rect, color);
        match (glass, c.wall) {
            (true, None) => {
                let wall = state.scene.buffer_create(c.tree);
                state.scene.buffer_set_opaque(wall);
                if let Some(screen) = c.screen {
                    state.scene.place_below(wall, screen);
                }
                c.wall = Some(wall);
            }
            (false, Some(wall)) => {
                state.scene.destroy(wall);
                c.wall = None;
            }
            _ => {}
        }
        if let Some(wall) = c.wall {
            crate::lockview::fill_wall(state, &c.output, wall);
        }
        if c.output == page_on {
            let screen = *c
                .screen
                .get_or_insert_with(|| state.scene.buffer_create(c.tree));
            draw_page(state, &c.output, screen);
        }
    }
    let trees: Vec<_> = covers.iter().map(|c| c.tree.into()).collect();
    if let Some(s) = state.security.shown.as_mut() {
        s.covers = covers;
    }
    state.redraw_nodes(Vec::new(), &trees);
    crate::access::touch(state);
}

/// A job's wallpaper picture for `output` landed: show it behind the page too.
pub fn repaint_wall(state: &mut State, output: &Output) {
    let Some(s) = state.security.shown.as_ref() else {
        return;
    };
    let found = (s.covers.iter()).find(|c| c.output == *output);
    if let Some((tree, wall)) = found.and_then(|c| Some((c.tree, c.wall?))) {
        crate::lockview::fill_wall(state, output, wall);
        state.redraw_nodes(Vec::new(), &[tree.into()]);
    }
}

fn draw_page(state: &mut State, output: &Output, screen: BufferId) {
    let b = state.layout_box(Some(output));
    let target = state.target_at(Some(output));
    let scale = target.scale();
    let theme = state.config.theme.scaled(scale);
    let text = state.text.for_target(target);
    let Some(s) = state.security.shown.as_mut() else {
        return;
    };
    s.layout = security_layout(&s.model, &theme, text, b);
    let (w, h) = ((b.width * scale) as u32, (b.height * scale) as u32);
    let mut canvas = reprisekit::raster::Canvas::new(w, h);
    draw_security(&mut canvas, &s.model, &s.layout, &theme, text, scale);
    upload_scaled(&mut state.scene, screen, &canvas, scale);
}

/// The part at layout point (`lx`, `ly`), when the page is up there.
pub fn hit(state: &State, lx: f64, ly: f64) -> Option<Part> {
    let s = state.security.shown.as_ref()?;
    security::hit(&s.layout, lx.floor() as i32, ly.floor() as i32)
}

pub fn hover(state: &mut State, part: Option<Part>) {
    let e = state.security.shown.as_mut().map(|s| s.model.hover(part));
    act(state, e);
}

pub fn press(state: &mut State, part: Option<Part>, button: u32) {
    if button != BTN_LEFT {
        return;
    }
    let e = state.security.shown.as_mut().map(|s| s.model.click(part));
    act(state, e);
}

/// A press the page took (`KeyRoute::Security`): its first keysym lowercased, and the modifiers.
pub fn key(state: &mut State, sym: u32, mods: u32) {
    // Alt alone (Meta_L once Shift is down) or held with a key brings out the underlines.
    if crate::keyroute::alt_press(&[sym], mods) {
        let e = state.security.shown.as_mut().map(|s| s.model.key(Key::Alt));
        act(state, e);
    }
    let back = mods & keys::MOD_SHIFT != 0;
    let key = match sym {
        keys::KEY_Up | keys::KEY_KP_Up | keys::KEY_Left | keys::KEY_KP_Left => Key::Up,
        keys::KEY_Down | keys::KEY_KP_Down | keys::KEY_Right | keys::KEY_KP_Right => Key::Down,
        keys::KEY_Tab => Key::Tab { back },
        keys::KEY_ISO_Left_Tab => Key::Tab { back: true },
        keys::KEY_Return | keys::KEY_KP_Enter | keys::KEY_space => Key::Enter,
        keys::KEY_Escape => Key::Escape,
        _ if mods & !(keys::MOD_ALT | keys::MOD_SHIFT) != 0 => return,
        _ => match char::from_u32(sym).filter(char::is_ascii_alphanumeric) {
            Some(c) => Key::Letter(c),
            None => return,
        },
    };
    let e = state.security.shown.as_mut().map(|s| s.model.key(key));
    act(state, e);
}

fn act(state: &mut State, e: Option<Event>) {
    match e {
        None | Some(Event::None) => {}
        Some(Event::Redraw) => redraw(state),
        Some(Event::Close) => hide(state),
        Some(Event::Pick(item)) => {
            hide(state);
            pick(state, item);
        }
        Some(Event::Power) => {
            redraw(state);
            open_power_menu(state);
        }
    }
}

fn pick(state: &mut State, item: Item) {
    match item {
        Item::Lock => crate::lockview::lock_desktop(state),
        Item::SwitchUser => crate::loginlink::switch_user(state, Origin::Desktop),
        Item::Disconnect => crate::console::disconnect(state),
        Item::LogOff => state.run_action(&Action::LogOff, 0),
        Item::Password => {
            state.run_action(&Action::Spawn(PASSWORD_COMMAND.into()), 0);
        }
        Item::TaskManager => state.run_action(&Action::TaskManager, 0),
    }
}

/// The lock's power choices over the power button: Stand By when `[power] standby` is set,
/// Restart and Turn Off.
fn open_power_menu(state: &mut State) {
    let Some(s) = state.security.shown.as_ref() else {
        return;
    };
    let output = s.output.clone();
    let usable = state.layout_box(Some(&output));
    let anchor = (s.layout.rect(Part::PowerMenu))
        .or(s.layout.rect(Part::Power))
        .unwrap_or(usable);
    let standby = !state.config.power.standby.trim().is_empty();
    let rows: Vec<LockPower> = (standby.then_some(LockPower::StandBy).into_iter())
        .chain([LockPower::Restart, LockPower::TurnOff])
        .collect();
    let items: Vec<MenuItem> = (rows.iter())
        .map(|r| MenuItem::item(&crate::lockpower::label(*r)))
        .collect();
    let layout = MenuStyle::context_for(&state.config.theme, &items)
        .at_scale(state.draw_scale_at(Some(&output)))
        .layout_in(&state.config.theme, &state.text, &items, usable);
    let x = (anchor.right() - layout.width).max(usable.x);
    let y = (anchor.y - layout.height).max(usable.y);
    let kind = MenuKind::SecurityPower(rows);
    state.push_menu(0, (x, y), layout, items, output, kind, MenuFrom::Elsewhere);
    state.redraw_menu(0);
}

/// A row of the page's power menu: the page goes and the computer stands by, restarts or turns
/// off as the Turn Off box would have it.
pub fn power_pick(state: &mut State, p: LockPower) {
    hide(state);
    let cfg = &state.config.power;
    let (goal, cmd) = match p {
        LockPower::StandBy => {
            let cmd = cfg.standby.clone();
            return crate::sessionend::sleep(state, crate::sessionend::Act::StandBy, cmd);
        }
        LockPower::Restart => (Goal::Restart, cfg.reboot.clone()),
        LockPower::TurnOff => (Goal::TurnOff, cfg.poweroff.clone()),
    };
    crate::sessionend::begin(state, goal, Some(cmd), crate::lockview::Origin::Desktop);
}

pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let s = state.security.shown.as_ref()?;
    let r: Rect = s.layout.output;
    let local = |p: Rect| Rect::new(p.x - r.x, p.y - r.y, p.width, p.height);
    let layout = SecurityLayout {
        output: local(r),
        dialog: s.layout.dialog.map(local),
        parts: (s.layout.parts.iter())
            .map(|&(p, at)| (p, local(at)))
            .collect(),
    };
    let mut tree = crate::access::root(Role::Window, &security::text::title(), r);
    if let Some(focus) = security::access(&s.model, &layout, &mut tree, ROOT) {
        tree.set_focus(focus);
    }
    Some(tree)
}

#[cfg(test)]
mod tests;
