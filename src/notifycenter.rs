use std::rc::Rc;

use reprisekit::controls::grouplist;
use reprisekit::controls::menu::{MenuItem, place_popup};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::notifyhistory::{self, Entry, Event, History, Hit, Key};
use reprisekit::tr;
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;

use crate::compositor::{SceneOwner, State};
use crate::glass::{self, Backdrop};
use crate::input::{BTN_LEFT, BTN_RIGHT};
use crate::menuview::{MenuFrom, MenuKind};
use crate::output::upload_scaled;
use crate::raster::{Rect, Target};
use crate::startmenu::{MenuLayout, MenuStyle};
use crate::tray::notify::DEFAULT_ACTION;

pub struct CenterView {
    model: History,
    /// Layout coordinates.
    at: (i32, i32),
    /// What it last drew for, at the scale it opened at.
    target: Target,
    tree: TreeId,
    glass_tree: TreeId,
    glass: Backdrop,
    buffer: BufferId,
    output: Output,
}

pub fn is_open(state: &State) -> bool {
    state.notify.center.is_some()
}

pub fn open_on(state: &State) -> Option<Output> {
    state.notify.center.as_ref().map(|v| v.output.clone())
}

pub fn toggle(state: &mut State, output: &Output, cell: Rect) {
    if is_open(state) {
        close(state);
        return;
    }
    open(state, output, cell);
}

fn open(state: &mut State, output: &Output, cell: Rect) {
    if state.desktop_locked() {
        return;
    }
    let usable = state.usable_area(Some(output));
    let cm = state.config.theme.controls();
    let mut model = History::new();
    model.cues = reprisekit::cues::Cues::opened(state.key_input.last_key_input);
    model.fit((usable.width, usable.height), &cm);
    let size = size(&model, &cm);
    let at = crate::barplace::bar_popup(&state.bar_placement(output), cell, size, usable);
    let target = state.target_at(Some(output));
    let scene = &mut state.scene;
    let tree = scene.tree_create(state.layers.menu);
    crate::glass::leave_out(scene, tree);
    crate::output::keep_on(scene, tree, output);
    scene.set_data(tree, Some(SceneOwner::NotifyCenter));
    // Before the buffer, so it lies beneath it.
    let glass_tree = scene.tree_create(tree);
    let buffer = scene.buffer_create(tree);
    scene.set_position(tree, at.0, at.1);
    state.notify.center = Some(CenterView {
        model,
        at,
        target,
        tree,
        glass_tree,
        glass: Backdrop::new(&state.glass),
        buffer,
        output: output.clone(),
    });
    state.notify.log.unseen = 0;
    crate::notifyview::hide_balloons(state);
    state.redraw_taskbars();
    refresh(state);
}

pub fn reveal(state: &mut State, app: &str) {
    open_at_bell(state);
    if let Some(v) = state.notify.center.as_mut() {
        v.model.reveal(app);
    }
    redraw(state);
}

/// The notifications key: the history opens over the bell with the newest notification that can
/// be answered selected, so Enter runs it and the Menu key lists its actions; open, it closes.
pub fn toggle_answering(state: &mut State) {
    if is_open(state) {
        close(state);
        return;
    }
    open_at_bell(state);
    let newest = state.notify.log.newest_to_answer();
    if let (Some(v), Some(id)) = (state.notify.center.as_mut(), newest) {
        v.model.reveal_note(id);
    }
    redraw(state);
}

/// Opens the history over the bell of the output under the pointer's bar ([`State::bar_for`]),
/// as the launcher picks its output, or that bar's corner without one.
fn open_at_bell(state: &mut State) {
    if is_open(state) {
        return;
    }
    let pos = state.pointer_location();
    let Some(output) = state.output_at(pos.x, pos.y) else {
        return;
    };
    let output = (state.bar_for(&output)).map_or(output, |b| b.output.clone());
    let cell = crate::tray::bell_cell(state, &output).unwrap_or_else(|| {
        let shown = state.bar_placement(&output).shown;
        let w = notifyhistory::width(&state.config.theme.controls());
        Rect::new(shown.right() - w, shown.y, 1, shown.height)
    });
    open(state, &output, cell);
}

fn size(model: &History, cm: &ControlMetrics) -> (i32, i32) {
    let lay = notifyhistory::layout(model, cm);
    (lay.width, lay.height)
}

pub fn close(state: &mut State) {
    let Some(v) = state.notify.center.take() else {
        return;
    };
    state.destroy_redrawn(v.tree);
    crate::autohideview::poke(state);
    crate::access::touch(state);
}

/// The px a row's icon is drawn at on each output, and the sizes up to 48 px, so an older row
/// stays sharp once another scale comes.
pub fn icon_sizes(state: &State) -> Vec<i32> {
    let px = grouplist::icon_px(state.config.theme.controls().text);
    (state.scene.outputs().iter())
        .map(|o| px * state.draw_scale_at(Some(o)))
        .chain([16, 32, 48])
        .collect()
}

pub fn refresh(state: &mut State) {
    let Some(scale) = state.notify.center.as_ref().map(|v| v.target.scale()) else {
        return;
    };
    let px = grouplist::icon_px(state.config.theme.controls().text) * scale;
    let waits = state.icons.waits();
    let interface = state.config.interface;
    let log = &state.notify.log;
    let entries: Vec<Entry> = log
        .entries
        .iter()
        .map(|e| {
            let (message, body) = row_text(&e.n.summary, &e.n.body);
            Entry {
                id: e.n.id,
                key: e.n.key.clone(),
                app: e.n.app.clone(),
                icon: (e.n.balloon_icon().at(interface, px))
                    .or_else(|| crate::notifyview::stock_icon(&mut state.icons, e.n.urgency, px))
                    .map(Rc::new),
                message,
                time: crate::taskbar::time_text(e.time),
                live: e.can_invoke(DEFAULT_ACTION),
                replied: e.replied,
                body,
                actions: (e.n.button_actions())
                    .filter(|(k, _)| e.can_invoke(k))
                    .map(|(k, l)| {
                        (
                            k.clone(),
                            crate::notifyview::action_label(k, l).into_owned(),
                        )
                    })
                    .collect(),
            }
        })
        .collect();
    state.note_icon_waits(waits, crate::icon::IconWaiter::NotifyCenter);
    let log = &state.notify.log;
    let dnd = log.dnd;
    let until = log.dnd_until.map(crate::taskbar::time_text);
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    v.model.set_entries(entries);
    v.model.dnd = dnd;
    v.model.dnd_until = until;
    redraw(state);
}

/// How many characters of a body a row keeps; the row shows far fewer.
const BODY_CHARS: usize = 256;

/// A history row's message and the grey text after it: the summary and the body on one line, or
/// with no summary the body's first line and the rest of it.
fn row_text(summary: &str, body: &str) -> (String, String) {
    let (message, rest) = match summary {
        "" => body.split_once('\n').unwrap_or((body, "")),
        s => (s, body),
    };
    let rest: String = rest.chars().take(BODY_CHARS).collect();
    (
        message.to_string(),
        rest.split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

/// Redraws the open centre when its output's text target moved under it, as after a turn.
pub(crate) fn retarget(state: &mut State) {
    if (state.notify.center.as_ref())
        .is_some_and(|v| state.target_keeping(Some(&v.output), v.target) != v.target)
    {
        redraw(state);
    }
}

pub(crate) fn redraw(state: &mut State) {
    let Some(v) = state.notify.center.as_ref() else {
        return;
    };
    let target = state.target_keeping(Some(&v.output), v.target);
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    v.target = target;
    let tree = v.tree;
    let was = state.scene.outputs_of(tree);
    let theme = state.config.theme.scaled(v.target.scale());
    let canvas = notifyhistory::draw(&theme, state.text.for_target(v.target), &v.model);
    let size = size(&v.model, &state.config.theme.controls());
    let pane = glass::flyout_glass(&state.config, size);
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    let scene = &mut state.scene;
    upload_scaled(scene, v.buffer, &canvas, v.target.scale());
    glass::place_flyout(scene, v.buffer, &state.config.theme, size);
    v.glass.set(scene, &state.glass, v.glass_tree, pane);
    state.redraw_nodes(was, &[tree.into()]);
    crate::access::touch(state);
}

/// The open history's tree, the selected row focused.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let v = state.notify.center.as_ref()?;
    let cm = state.config.theme.controls();
    let size = size(&v.model, &cm);
    let rect = Rect::new(v.at.0, v.at.1, size.0, size.1);
    let mut tree = crate::access::root(Role::Window, &tr!("notify-center-name"), rect);
    let focus = notifyhistory::access(&v.model, &cm, &mut tree, ROOT);
    tree.set_focus(focus);
    Some(tree)
}

/// A reader focused the row at layout point (`x`, `y`): select it without the click that would
/// fold a header.
pub fn select_at(state: &mut State, x: f64, y: f64) {
    let cm = state.config.theme.controls();
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    let (Hit::List(grouplist::Hit::Row(i)) | Hit::Action(i, _)) = hit(v, x, y, &cm) else {
        return;
    };
    if v.model.select(i) {
        redraw(state);
    }
}

/// The pointer moved to layout point `at` with no button held, `None` off the history: a
/// notification under it shows whole in its tip.
pub fn hover(state: &mut State, at: Option<(f64, f64)>) {
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    let cm = state.config.theme.controls();
    let over = at.map(|(x, y)| hit(v, x, y, &cm));
    if v.model.hover(over) {
        redraw(state);
    }
}

/// Layout point inside notification `id`'s row, left of anything on it.
#[cfg(test)]
pub(crate) fn row_spot(state: &State, id: u32) -> Option<(f64, f64)> {
    let cm = state.config.theme.controls();
    let v = state.notify.center.as_ref()?;
    let i = (0..v.model.list.rows.len()).find(|&i| v.model.note_at(i) == Some(id))?;
    let r = v.model.row_rect(i, &cm)?;
    Some((
        f64::from(v.at.0 + r.x + 4),
        f64::from(v.at.1 + r.y + r.height / 2),
    ))
}

/// Layout point inside notification `id`'s action button `k` while its row shows it.
#[cfg(test)]
pub(crate) fn action_spot(state: &State, id: u32, k: usize) -> Option<(f64, f64)> {
    let cm = state.config.theme.controls();
    let v = state.notify.center.as_ref()?;
    let (x0, y) = row_spot(state, id)?;
    let i = (0..v.model.list.rows.len()).find(|&i| v.model.note_at(i) == Some(id))?;
    let on = |x: f64| hit(v, x, y, &cm) == Hit::Action(i, k);
    let x = (0..1000).map(|d| x0 + f64::from(d)).find(|&x| on(x))?;
    Some((x + 2.0, y))
}

fn hit(v: &CenterView, x: f64, y: f64, cm: &ControlMetrics) -> Hit {
    let lx = (x - f64::from(v.at.0)).floor() as i32;
    let ly = (y - f64::from(v.at.1)).floor() as i32;
    notifyhistory::hit(&v.model, lx, ly, cm)
}

/// A press at layout point (`x`, `y`); a left press on a notification with a default action runs
/// it and closes the history, as does a release on one of its action buttons. True while the
/// press holds a part that repeats.
pub fn press(state: &mut State, x: f64, y: f64, button: u32) -> bool {
    let cm = state.config.theme.controls();
    let Some(v) = state.notify.center.as_mut() else {
        return false;
    };
    let h = hit(v, x, y, &cm);
    let row = match h {
        Hit::List(grouplist::Hit::Row(i)) => Some(i),
        _ => None,
    };
    if button == BTN_RIGHT {
        if h == Hit::Dnd {
            crate::notifydnd::open_at(state, (x as i32, y as i32));
            return false;
        }
        let row = match h {
            Hit::Action(i, _) => Some(i),
            _ => row,
        };
        if let Some((i, id)) = row.and_then(|i| Some((i, v.model.note_at(i)?))) {
            v.model.press(Hit::List(grouplist::Hit::Row(i)));
            redraw(state);
            open_row_menu(state, id, (x as i32, y as i32));
        } else if let Some((i, key)) = row.and_then(|i| Some((i, v.model.group_at(i)?.to_string())))
        {
            v.model.select(i);
            redraw(state);
            open_program_menu(state, key, (x as i32, y as i32));
        }
        return false;
    }
    if button != BTN_LEFT {
        return false;
    }
    let invoke = row
        .filter(|&i| v.model.is_live(i))
        .and_then(|i| v.model.note_at(i));
    let event = v.model.press(h);
    let holding = v.model.holding();
    if matches!(h, Hit::List(l) if l.bar().is_some()) && holding {
        state.repeat_panel_bar(|state, now| {
            let Some(v) = state.notify.center.as_mut() else {
                return false;
            };
            if v.model.tick(now) {
                redraw(state);
            }
            state
                .notify
                .center
                .as_ref()
                .is_some_and(|v| v.model.holding())
        });
    }
    apply(state, event);
    if let Some(id) = invoke {
        apply(state, Event::Invoke(id));
    }
    holding
}

pub fn drag(state: &mut State, x: f64, y: f64) {
    let cm = state.config.theme.controls();
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    let over = hit(v, x, y, &cm);
    let (lx, ly) = (x.floor() as i32 - v.at.0, y.floor() as i32 - v.at.1);
    if v.model.motion(over) | v.model.drag(lx, ly, &cm) {
        redraw(state);
    }
}

pub fn release(state: &mut State, x: f64, y: f64) {
    let cm = state.config.theme.controls();
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    let over = hit(v, x, y, &cm);
    let event = v.model.release(over);
    apply(state, event);
}

pub fn cancel_press(state: &mut State) {
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    if v.model.cancel_press() {
        redraw(state);
    }
}

/// `steps` notches, positive down.
pub fn scroll(state: &mut State, steps: i64) {
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    if v.model.scroll(3 * steps) {
        redraw(state);
    }
}

pub fn key(state: &mut State, sym: u32, mods: u32) {
    let Some(key) = key_of(sym, mods) else {
        return;
    };
    let Some(v) = state.notify.center.as_mut() else {
        return;
    };
    let event = v.model.key(key);
    apply(state, event);
}

#[expect(non_upper_case_globals)] // xkb keysym names in patterns
fn key_of(sym: u32, mods: u32) -> Option<Key> {
    use crate::keys::*;
    Some(match sym {
        KEY_Up | KEY_KP_Up => Key::Up,
        KEY_Down | KEY_KP_Down => Key::Down,
        KEY_Left | KEY_KP_Left => Key::Left,
        KEY_Right | KEY_KP_Right => Key::Right,
        KEY_Page_Up | KEY_KP_Page_Up => Key::PageUp,
        KEY_Page_Down | KEY_KP_Page_Down => Key::PageDown,
        KEY_Home | KEY_KP_Home => Key::Home,
        KEY_End | KEY_KP_End => Key::End,
        KEY_Return | KEY_KP_Enter => Key::Enter,
        KEY_Delete | KEY_KP_Delete if mods & (MOD_CTRL | MOD_ALT) == 0 => Key::Delete,
        KEY_Menu => Key::Menu,
        KEY_F10 if mods == MOD_SHIFT => Key::Menu,
        KEY_Escape => Key::Escape,
        KEY_Tab => Key::Tab {
            back: mods & MOD_SHIFT != 0,
        },
        KEY_ISO_Left_Tab => Key::Tab { back: true },
        KEY_space => Key::Space,
        _ => return None,
    })
}

fn apply(state: &mut State, event: Event) {
    match event {
        Event::None => {}
        Event::Redraw => redraw(state),
        Event::Dnd => {
            let on = state.notify.center.as_ref().is_some_and(|v| v.model.dnd);
            crate::notifyview::set_dnd(state, on);
        }
        Event::Clear => crate::notifyview::clear_history(state),
        Event::ClearGroup(key) => crate::notifyview::clear_app(state, &key),
        Event::Dismiss(id) => crate::notifyview::forget(state, id),
        Event::Invoke(id) => {
            crate::notifyview::invoke(state, id, DEFAULT_ACTION);
            close(state);
        }
        Event::Action { id, key } => {
            crate::notifyview::invoke(state, id, &key);
            close(state);
        }
        Event::Menu(id) => {
            if let Some(at) = menu_point(state) {
                open_row_menu(state, id, at);
                light_keyed_menu(state);
            }
        }
        Event::GroupMenu(key) => {
            if let Some(at) = menu_point(state) {
                open_program_menu(state, key, at);
                light_keyed_menu(state);
            }
        }
        Event::Close => close(state),
    }
}

/// A menu the Menu key opened takes the keys with its first row lit, so Enter picks it.
fn light_keyed_menu(state: &mut State) {
    if !state.menus.is_empty() {
        state.enter_menu_keys();
        state.light_first_row(0);
    }
}

/// Where the Menu key opens the selected row's menu, layout px.
fn menu_point(state: &State) -> Option<(i32, i32)> {
    let v = state.notify.center.as_ref()?;
    let (x, y) = v.model.menu_point(&state.config.theme.controls())?;
    Some((v.at.0 + x, v.at.1 + y))
}

/// A row of a program's menu in the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramRow {
    Balloons,
    Sounds,
    /// Takes the program's notifications out of the history, as Delete on its heading does.
    Clear,
}

/// The rows in order, None a separator. Clear is last: the Menu key lights the first.
const PROGRAM_ROWS: [Option<ProgramRow>; 4] = [
    Some(ProgramRow::Balloons),
    Some(ProgramRow::Sounds),
    None,
    Some(ProgramRow::Clear),
];

/// Program `key`'s menu: each switch checked while it is off for the program, and Clear.
fn program_items(cfg: &crate::config::NotificationsConfig, key: &str) -> Vec<MenuItem> {
    PROGRAM_ROWS
        .iter()
        .map(|row| match row {
            Some(ProgramRow::Balloons) => {
                MenuItem::item(&tr!("notify-program-no-balloons")).checked(!cfg.shows_balloons(key))
            }
            Some(ProgramRow::Sounds) => {
                MenuItem::item(&tr!("notify-program-no-sounds")).checked(!cfg.plays_sounds(key))
            }
            Some(ProgramRow::Clear) => {
                MenuItem::item(&tr!("notify-program-clear")).shortcut(Some("Del".into()))
            }
            None => MenuItem::Separator,
        })
        .collect()
}

/// The menu of the group heading `key`, at layout point `at`: a right click on its header or the
/// Menu key there.
fn open_program_menu(state: &mut State, key: String, at: (i32, i32)) {
    state.close_menu();
    let items = program_items(&state.config.notifications, &key);
    let Some(output) = state.output_at(f64::from(at.0), f64::from(at.1)) else {
        return;
    };
    let usable = state.usable_area(Some(&output));
    let layout = MenuStyle::context_for(&state.config.theme, &items)
        .at_scale(state.draw_scale_at(Some(&output)))
        .layout_in(&state.config.theme, &state.text, &items, usable);
    let pos = place_popup(at, (layout.width, layout.height), usable);
    let kind = MenuKind::NotifyProgram(key);
    state.push_menu(0, pos, layout, items, output, kind, MenuFrom::Elsewhere);
    state.redraw_menu(0);
}

/// The program menu's row `idx`.
pub fn program_row(idx: usize) -> Option<ProgramRow> {
    PROGRAM_ROWS.get(idx).copied().flatten()
}

/// Clear program `key`'s notifications, or flip its switch `row` at once and in `config.toml`.
pub fn pick_program(state: &mut State, key: &str, row: ProgramRow) {
    let n = &mut state.config.notifications;
    let (list, name) = match row {
        ProgramRow::Balloons => (&mut n.no_balloons, "no_balloons"),
        ProgramRow::Sounds => (&mut n.no_sounds, "no_sounds"),
        ProgramRow::Clear => return crate::notifyview::clear_app(state, key),
    };
    let off = !repriseconf::config::program_listed(list, key);
    repriseconf::config::set_program_listed(list, key, off);
    let saved: toml_edit::Array = list.iter().map(String::as_str).collect();
    let at = repriseconf::key("notifications", name);
    crate::configwrite::save_value(&state.config_path, at, toml_edit::Value::Array(saved));
}

fn open_row_menu(state: &mut State, id: u32, at: (i32, i32)) {
    let Some(e) = state.notify.log.get(id) else {
        return;
    };
    let actions: Vec<(String, String)> =
        e.n.actions
            .iter()
            .filter(|(k, _)| e.can_invoke(k))
            .cloned()
            .collect();
    open_actions_menu(state, id, actions, at, false);
}

pub fn open_actions_menu(
    state: &mut State,
    id: u32,
    actions: Vec<(String, String)>,
    at: (i32, i32),
    left_of: bool,
) {
    if actions.is_empty() {
        return;
    }
    state.close_menu();
    let items = crate::notifyview::action_items(&actions);
    let Some(output) = state.output_at(f64::from(at.0), f64::from(at.1)) else {
        return;
    };
    let usable = state.usable_area(Some(&output));
    let style = MenuStyle::context_for(&state.config.theme, &items)
        .at_scale(state.draw_scale_at(Some(&output)))
        .fit(
            &state.text,
            &items,
            state.config.theme.fonts.size_px,
            usable.width,
        );
    let layout = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let x = if left_of { at.0 - layout.width } else { at.0 };
    let pos = place_popup((x, at.1), (layout.width, layout.height), usable);
    let keys = actions.into_iter().map(|(k, _)| k).collect();
    let kind = MenuKind::NotifyActions { id, keys };
    state.push_menu(0, pos, layout, items, output, kind, MenuFrom::Elsewhere);
    state.redraw_menu(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::*;

    fn mail(id: u32) -> crate::tray::Notification {
        let mut n = crate::tray::Notification::new(id, format!("n{id}"), String::new());
        n.app = "Mail".into();
        n.key = "org.example.Mail".into();
        n
    }

    /// A harness with icons from `root` and the center open on one notification without an icon.
    fn centered(root: &std::path::Path) -> crate::harness::Harness {
        let mut h = crate::icon::two_outputs("classic", root);
        let out = h.state.first_output().expect("an output");
        crate::notifyview::show(&mut h.state, mail(1));
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        h
    }

    /// The open center's first group header icon.
    fn header(h: &crate::harness::Harness) -> Rc<crate::raster::Canvas> {
        let v = h.state.notify.center.as_ref().expect("the center");
        v.model.icons()[0].clone().expect("the group's icon")
    }

    #[test]
    fn a_cold_information_icon_lands_on_the_open_center() {
        let root = crate::icon::svg_theme(&["dialog-information"], &[]);
        let mut h = centered(&root);
        assert!(
            header(&h).pixels.iter().all(|&p| p == 0),
            "the stand-in is blank"
        );
        crate::icon::land(&mut h);
        assert!(crate::icon::red(&header(&h)), "the center took the icon");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_information_icon_that_never_decodes_gives_way_to_help_about() {
        let root = crate::icon::svg_theme(&["help-about"], &["dialog-information"]);
        let mut h = centered(&root);
        crate::icon::land(&mut h);
        assert!(
            crate::icon::red(&header(&h)),
            "help-about shows once dialog-information fails"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_group_with_a_picture_heads_with_its_app_icon() {
        let solid = |w: u32, argb: u32| reprisekit::icon::IconSource {
            width: w,
            height: w,
            pixels: vec![argb; (w * w) as usize],
        };
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        let mut shot = mail(1);
        shot.app_icon = vec![solid(16, 0xFF00_00FF)];
        shot.image = vec![solid(64, 0xFFFF_FFFF)];
        shot.picture = Some(std::sync::Arc::new(solid(64, 0xFFFF_FFFF)));
        crate::notifyview::show(&mut h.state, shot);
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let icon = header(&h);
        let mid = icon.get(icon.width as i32 / 2, icon.height as i32 / 2);
        assert_eq!(mid, 0xFF00_00FF, "the app icon, not the picture");
    }

    #[test]
    fn a_row_kept_at_scale_1_draws_sharp_at_scale_2() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut note = mail(1);
        note.app_icon = crate::tray::NOTIFY_SIZES
            .map(|w| reprisekit::icon::IconSource {
                width: w as u32,
                height: w as u32,
                pixels: vec![0xFF00_0000 | w as u32; (w * w) as usize],
            })
            .into();
        crate::notifyview::show(&mut h.state, note);
        let kept = &h.state.notify.log.get(1).unwrap().n.app_icon;
        let drawn_from = |px| crate::tray::closest(kept, px).unwrap().get(0, 0) & 0xFF;
        assert_eq!([16, 32, 48].map(drawn_from), [16, 32, 48]);
        assert_eq!(kept.len(), 3, "no screen draws the 96 px one");
    }

    #[test]
    fn a_row_about_a_tray_picture_draws_the_interfaces_own() {
        let parse = |text: &str| crate::config::Config::parse(text).unwrap();
        let mut h =
            crate::harness::Harness::with_config(parse("[appearance]\ninterface = \"glass\"\n"));
        let out = h.output("TEST-1", 1024, 768);
        let mut phone = mail(1);
        phone.app_icon = vec![reprisekit::icon::IconSource {
            width: 16,
            height: 16,
            pixels: vec![0xFF00_00FF; 16 * 16],
        }];
        phone.art = Some(reprisekit::trayart::TrayArt::Phone);
        crate::notifyview::show(&mut h.state, phone);
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let icon = header(&h);
        let glass = reprisekit::interfaces::tray_art(
            reprisekit::interface::Interface::Glass,
            reprisekit::trayart::TrayArt::Phone,
            icon.width as i32,
        );
        assert_eq!(*icon, glass, "Glass's picture");
        crate::configwatch::reload(&mut h.state, parse(""));
        if h.state.notify.center.is_none() {
            toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        }
        let icon = header(&h);
        let classic = reprisekit::interfaces::tray_art(
            reprisekit::interface::Interface::Classic,
            reprisekit::trayart::TrayArt::Phone,
            icon.width as i32,
        );
        assert_eq!(*icon, classic, "and Classic its own");
    }

    #[test]
    fn a_groups_menu_flips_its_programs_switches_live() {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        crate::notifyview::show(&mut h.state, mail(1));
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let header = h.state.notify.center.as_ref().map(|v| v.model.group_at(0));
        assert_eq!(header, Some(Some("org.example.Mail")));
        h.state.notify.center.as_mut().unwrap().model.select(0);
        key(&mut h.state, crate::keys::KEY_Menu, 0);
        let menu = h
            .state
            .menus
            .first()
            .expect("the Menu key opens the group's menu");
        assert!(
            matches!(&menu.kind, MenuKind::NotifyProgram(k) if k == "org.example.Mail"),
            "the menu is Mail's"
        );
        let checked = |i: &MenuItem| matches!(i, MenuItem::Entry { checked: true, .. });
        let checks: Vec<bool> = menu.items.iter().map(checked).collect();
        assert_eq!(checks[..2], [false, false], "both on to begin with");
        h.state.menu_activate(0, 0);
        let n = &h.state.config.notifications;
        assert_eq!(n.no_balloons, ["org.example.Mail"]);
        assert!(n.no_sounds.is_empty());
        let items = program_items(n, "org.example.Mail");
        assert_eq!((checked(&items[0]), checked(&items[1])), (true, false));
        close(&mut h.state);
        crate::notifyview::show(&mut h.state, mail(2));
        assert!(
            !crate::notifyview::balloon_up(&h.state),
            "Mail's balloons are off"
        );
        assert!(h.state.notify.log.get(2).is_some(), "it is in the history");
    }

    #[test]
    fn a_groups_menu_ends_in_clear_with_its_key_which_clears_that_program_alone() {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        let mut chat = mail(1);
        chat.key = "org.example.Chat".into();
        crate::notifyview::show(&mut h.state, chat);
        crate::notifyview::show(&mut h.state, mail(2));
        crate::notifyview::show(&mut h.state, mail(3));
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let v = h.state.notify.center.as_mut().expect("the history opens");
        assert_eq!(v.model.group_at(0), Some("org.example.Mail"));
        v.model.select(0);
        key(&mut h.state, KEY_Menu, 0);
        let menu = h.state.menus.first().expect("the group's menu");
        let Some(MenuItem::Entry {
            label, shortcut, ..
        }) = menu.items.last()
        else {
            panic!("Clear is the last row");
        };
        assert_eq!(
            (label.as_str(), shortcut.as_deref()),
            ("Clear", Some("Del"))
        );
        let clear = menu.items.len() - 1;
        h.state.menu_activate(0, clear);
        let left = |h: &crate::harness::Harness, id| h.state.notify.log.get(id).is_some();
        assert!(!left(&h, 2) && !left(&h, 3), "Mail's are gone");
        assert!(left(&h, 1), "Chat's stays");
        assert!(is_open(&h.state), "the history stays open");
        let n = &h.state.config.notifications;
        assert!(n.no_balloons.is_empty() && n.no_sounds.is_empty());
    }

    #[test]
    fn the_notifications_key_opens_the_history_on_the_newest_to_answer_and_closes_it() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut invite = mail(1);
        invite.actions = vec![("accept".into(), "Accept".into())];
        crate::notifyview::show(&mut h.state, invite);
        let mut chat = mail(2);
        chat.key = "org.example.Chat".into();
        crate::notifyview::show(&mut h.state, chat);
        crate::notifyview::show(&mut h.state, mail(3));
        toggle_answering(&mut h.state);
        let v = h.state.notify.center.as_ref().expect("the history opens");
        let picked = v.model.list.selected.and_then(|i| v.model.note_at(i));
        assert_eq!(picked, Some(1), "the invite, under Mail's newer note");
        key(&mut h.state, KEY_Menu, 0);
        let menu = h
            .state
            .menus
            .first()
            .expect("the Menu key lists its actions");
        assert_eq!(menu.items, [MenuItem::entry("Accept")]);
        h.state.close_menu();
        toggle_answering(&mut h.state);
        assert!(!is_open(&h.state), "the key again closes it");
    }

    #[test]
    fn the_notifications_key_opens_the_history_on_the_pointers_output() {
        let mut h = crate::harness::Harness::new();
        let first = h.output("TEST-1", 1024, 768);
        let second = h.output("TEST-2", 1280, 1024);
        crate::notifyview::show(&mut h.state, mail(1));
        h.pointer_to(1500.0, 400.0);
        toggle_answering(&mut h.state);
        assert_eq!(open_on(&h.state), Some(second));
        toggle_answering(&mut h.state);
        h.pointer_to(500.0, 400.0);
        toggle_answering(&mut h.state);
        assert_eq!(open_on(&h.state), Some(first));
    }

    #[test]
    fn a_row_says_the_body_after_the_summary_or_after_its_own_first_line() {
        let row = |s: &str, b: &str| row_text(s, b);
        assert_eq!(row("Hello", ""), ("Hello".into(), String::new()));
        assert_eq!(
            row("Hello", "first\n  line"),
            ("Hello".into(), "first line".into())
        );
        assert_eq!(
            row("", "Subject\nmore\ntext"),
            ("Subject".into(), "more text".into())
        );
        let long = "x".repeat(10_000);
        assert_eq!(row("Hi", &long).1.len(), BODY_CHARS);
    }

    #[test]
    fn a_click_on_a_row_runs_its_default_action_and_closes_the_history_and_one_without_only_selects()
     {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        let mut invite = mail(1);
        invite.body = "Friday at noon".into();
        invite.actions = vec![(DEFAULT_ACTION.into(), "View".into())];
        crate::notifyview::show(&mut h.state, invite);
        crate::notifyview::show(&mut h.state, mail(2));
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let cm = h.state.config.theme.controls();
        let row_of = |h: &crate::harness::Harness, id: u32| {
            let v = h.state.notify.center.as_ref().expect("the history");
            let i = (0..v.model.list.rows.len()).find(|&i| v.model.note_at(i) == Some(id))?;
            let r = v.model.row_rect(i, &cm)?;
            Some((
                f64::from(v.at.0 + r.x + 4),
                f64::from(v.at.1 + r.y + r.height / 2),
            ))
        };
        let v = h.state.notify.center.as_ref().unwrap();
        assert_eq!(v.model.list.detail, ["", "", "Friday at noon"], "the body");

        let (x, y) = row_of(&h, 2).expect("the plain note's row");
        press(&mut h.state, x, y, BTN_LEFT);
        let v = h.state.notify.center.as_ref().unwrap();
        assert_eq!(
            v.model.list.selected.and_then(|i| v.model.note_at(i)),
            Some(2)
        );
        assert!(h.state.notify.log.get(2).is_some(), "only selected");

        let (x, y) = row_of(&h, 1).expect("the invite's row");
        press(&mut h.state, x, y, BTN_LEFT);
        let gone = (h.state.notify.log.get(1)).is_none_or(|e| !e.can_invoke(DEFAULT_ACTION));
        assert!(gone, "one click ran View and closed the invite");
        assert!(
            h.state.notify.center.is_none(),
            "the history closed after it"
        );
    }

    #[test]
    fn tab_reaches_do_not_disturb_and_clear_all_and_the_menu_key_opens_under_the_rows_label() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut invite = mail(1);
        invite.actions = vec![("accept".into(), "Accept".into())];
        crate::notifyview::show(&mut h.state, invite);
        toggle_answering(&mut h.state);
        key(&mut h.state, KEY_Menu, 0);
        let v = h.state.notify.center.as_ref().expect("the history opens");
        let cm = h.state.config.theme.controls();
        let i = v.model.list.selected.expect("the invite is selected");
        let row = v.model.row_rect(i, &cm).expect("its row is in view");
        let (x, y) = v.model.menu_point(&cm).expect("a point under its label");
        assert!(
            x > row.x + 16,
            "right of the row's icon, not at the list's edge"
        );
        assert_eq!(y, row.bottom());
        let menu = h
            .state
            .menus
            .first()
            .expect("the Menu key lists its actions");
        assert_eq!((menu.x, menu.y), (v.at.0 + x, v.at.1 + y));
        h.state.close_menu();

        key(&mut h.state, KEY_ISO_Left_Tab, MOD_SHIFT);
        key(&mut h.state, KEY_space, 0);
        assert!(
            h.state.notify.log.dnd,
            "Shift+Tab, Space: Do not disturb is on"
        );
        key(&mut h.state, KEY_Tab, 0);
        key(&mut h.state, KEY_Tab, 0);
        key(&mut h.state, KEY_Tab, 0);
        key(&mut h.state, KEY_Return, 0);
        assert!(
            h.state.notify.log.get(1).is_none(),
            "Tab past the list and Accept, Enter: Clear All"
        );
        assert!(is_open(&h.state), "the history stays open");
    }

    #[test]
    fn shift_f10_opens_the_row_menu_like_the_menu_key() {
        assert_eq!(key_of(KEY_F10, MOD_SHIFT), Some(Key::Menu));
        assert_eq!(key_of(KEY_Menu, 0), Some(Key::Menu));
        assert_eq!(key_of(KEY_F10, 0), None);
        assert_eq!(key_of(KEY_F10, MOD_SHIFT | MOD_CTRL), None);
    }

    #[test]
    fn delete_dismisses_only_with_neither_ctrl_nor_alt_held() {
        for sym in [KEY_Delete, KEY_KP_Delete] {
            assert_eq!(key_of(sym, 0), Some(Key::Delete));
            assert_eq!(key_of(sym, MOD_SHIFT), Some(Key::Delete));
            assert_eq!(key_of(sym, MOD_CTRL), None);
            assert_eq!(key_of(sym, MOD_ALT), None);
            assert_eq!(key_of(sym, MOD_CTRL | MOD_ALT), None);
        }
    }

    #[test]
    fn the_open_center_draws_grey_while_its_output_is_magnified() {
        use crate::magnifier::ZoomStep;
        let (mut h, out) = crate::harness::Harness::subpixel_rgb();
        crate::notifyview::show(&mut h.state, mail(1));
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let drawn = |h: &crate::harness::Harness| {
            let v = h.state.notify.center.as_ref().expect("the center is open");
            h.state.scene.buffer_canvas(v.buffer).expect("drawn")
        };
        let fringed = drawn(&h);
        h.state.zoom(ZoomStep::In);
        assert_ne!(drawn(&h), fringed, "drawn again in grey");
        h.state.toggle_magnifier();
        assert_eq!(drawn(&h), fringed, "per subpixel again");
    }

    #[test]
    fn the_open_center_takes_its_outputs_order_after_the_output_turns() {
        use crate::raster::Lcd;
        let (mut h, out) = crate::harness::Harness::subpixel_rgb();
        crate::notifyview::show(&mut h.state, mail(1));
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let drawn = |h: &crate::harness::Harness| {
            let v = h.state.notify.center.as_ref().expect("the center is open");
            h.state.scene.buffer_canvas(v.buffer).expect("drawn")
        };
        let rgb = drawn(&h);
        out.change_current_state(None, Some(smithay::utils::Transform::_180), None, None);
        h.state.update_layout();
        let v = h.state.notify.center.as_ref().expect("the center is open");
        assert_eq!(v.target.lcd(), Some(Lcd::Bgr));
        assert_ne!(drawn(&h), rgb, "drawn again in BGR");
    }

    /// A Backup notification from `sender` with Open and Remind me later.
    fn backup(id: u32, sender: &str) -> crate::tray::Notification {
        let mut n = mail(id);
        n.app = "Backup".into();
        n.key = "org.example.Backup".into();
        n.sender = sender.into();
        n.actions = vec![
            ("ok".into(), "Open".into()),
            ("later".into(), "Remind me later".into()),
        ];
        n
    }

    #[test]
    fn tab_reaches_a_notifications_buttons_enter_runs_one_and_its_senders_exit_takes_them() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
        crate::notifyview::show(&mut h.state, backup(1, ":1.40"));
        crate::notifyview::show(&mut h.state, backup(2, ":1.41"));
        toggle_answering(&mut h.state);
        let focus =
            |h: &crate::harness::Harness| h.state.notify.center.as_ref().unwrap().model.focus();
        key(&mut h.state, KEY_Tab, 0);
        assert_eq!(focus(&h), notifyhistory::Stop::Action(0), "Open");
        crate::notifyview::sender_gone(&mut h.state, ":1.41");
        assert_eq!(
            focus(&h),
            notifyhistory::Stop::List,
            "its sender left: no buttons, the list has the keyboard"
        );
        assert_eq!(action_spot(&h.state, 2, 0), None);
        key(&mut h.state, KEY_Down, 0);
        key(&mut h.state, KEY_Tab, 0);
        key(&mut h.state, KEY_Tab, 0);
        assert_eq!(
            focus(&h),
            notifyhistory::Stop::Action(1),
            "the older one's Remind me later"
        );
        key(&mut h.state, KEY_Return, 0);
        let said: Vec<String> = std::iter::from_fn(|| heard.try_recv().ok())
            .filter_map(|cmd| match cmd {
                crate::tray::TrayCommand::ActionInvoked { id: 1, key, .. } => Some(key),
                crate::tray::TrayCommand::NotificationClosed { id: 1, reason } => {
                    Some(format!("closed {reason}"))
                }
                _ => None,
            })
            .collect();
        assert_eq!(said, ["later", "closed 2"]);
        assert!(!is_open(&h.state), "the history closed after it");
    }

    #[test]
    fn the_menu_key_lights_the_first_action_and_enter_runs_it_and_closes_the_history() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (_tx, _wake, heard) = crate::tray::headless(&mut h.state);
        crate::notifyview::show(&mut h.state, backup(1, ":1.40"));
        toggle_answering(&mut h.state);
        key(&mut h.state, KEY_F10, MOD_SHIFT);
        let menu = h.state.menus.first().expect("the row's menu");
        assert_eq!(menu.hovered, Some(0), "Open is lit");
        assert!(h.state.menu_keys, "the menu takes the keys");
        h.state.menu_key(KEY_Return);
        let said: Vec<String> = std::iter::from_fn(|| heard.try_recv().ok())
            .filter_map(|cmd| match cmd {
                crate::tray::TrayCommand::ActionInvoked { id: 1, key, .. } => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(said, ["ok"]);
        assert!(h.state.menus.is_empty());
        assert!(!is_open(&h.state), "the history closed after it");
    }

    #[test]
    fn a_right_click_on_an_action_button_opens_the_rows_menu_and_runs_nothing() {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        crate::notifyview::show(&mut h.state, backup(1, ":1.40"));
        toggle(&mut h.state, &out, Rect::new(1000, 740, 16, 28));
        let (x, y) = row_spot(&h.state, 1).expect("the row");
        hover(&mut h.state, Some((x, y)));
        let (x, y) = action_spot(&h.state, 1, 1).expect("Remind me later shows on the pointed row");
        press(&mut h.state, x, y, BTN_RIGHT);
        let menu = h.state.menus.first().expect("the row's menu");
        assert_eq!(
            menu.items,
            [MenuItem::entry("Open"), MenuItem::entry("Remind me later")]
        );
        assert!(
            h.state.notify.log.get(1).is_some_and(|e| e.open),
            "still open"
        );
    }
}
