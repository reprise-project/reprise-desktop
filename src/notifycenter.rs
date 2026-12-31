use std::rc::Rc;

use crate::dialogview::panel_key;
use reprisekit::controls::grouplist;
use reprisekit::controls::menu::{MenuItem, place_popup};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::notifyhistory::{self, Entry, Event, History, Hit};
use reprisekit::keys::Key;
use reprisekit::textedit::EditKey;
use reprisekit::tr;
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;

use crate::compositor::{SceneOwner, State};
use crate::glass::{self, Backdrop};
use crate::input::{BTN_LEFT, BTN_RIGHT};
use crate::menuview::{MenuFrom, MenuKind, Skin};
use crate::output::upload_scaled;
use crate::raster::{Rect, Target};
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
        glass: Backdrop::new(),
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

/// Over the bell of the bar for the pointer's output ([`State::bar_for`]), or in the corner of a
/// screen without one ([`State::popup_output`]).
fn open_at_bell(state: &mut State) {
    if is_open(state) {
        return;
    }
    let Some(output) = state.pointer_output() else {
        return;
    };
    let bar = state.bar_for(&output).map(|b| b.tree);
    let output = bar.and_then(|b| state.popup_output(b)).unwrap_or(output);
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
                    .map(|(k, l)| (k.clone(), crate::notifyview::action_label(k, l).into_owned()))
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
    let rows = |m: &History| Vec::from_iter((0..m.list.rows.len()).map(|i| m.note_at(i)));
    let was = rows(&v.model);
    v.model.set_entries(entries);
    if rows(&v.model) != was {
        state.notify.moved = Some(std::time::Instant::now());
    }
    v.model.dnd = dnd;
    v.model.dnd_until = until;
    redraw(state);
}

/// More than a row shows.
const BODY_CHARS: usize = 256;

/// The summary and the body on one line, or with no summary the body's first line and the rest of
/// it.
fn row_text(summary: &str, body: &str) -> (String, String) {
    let (message, rest) = match summary {
        "" => body.split_once('\n').unwrap_or((body, "")),
        s => (s, body),
    };
    let rest: String = rest.chars().take(BODY_CHARS).collect();
    (message.to_string(), rest.split_whitespace().collect::<Vec<_>>().join(" "))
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
    let scene = &mut state.scene;
    upload_scaled(scene, v.buffer, &canvas, v.target.scale());
    glass::place_flyout(scene, v.buffer, &state.config.theme, size);
    v.glass.set(scene, &state.glass, v.glass_tree, pane);
    state.redraw_nodes(was, &[tree.into()]);
    crate::access::touch(state);
}

pub(crate) fn tree(state: &State) -> Option<TreeId> {
    state.notify.center.as_ref().map(|v| v.tree)
}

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

/// For a screen reader: selects without the click that would fold a header.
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
    let was = Vec::from_iter(v.model.button_rows());
    if v.model.hover(over) {
        if !v.model.button_rows().eq(was) {
            state.notify.moved = Some(std::time::Instant::now());
        }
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
    Some((f64::from(v.at.0 + r.x + 4), f64::from(v.at.1 + r.y + r.height / 2)))
}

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

/// What a right press opens the menu of, a row by its number and its notification or program.
enum Context {
    Dnd,
    Note(usize, u32),
    Program(usize, String),
}

fn context(m: &History, h: Hit) -> Option<Context> {
    let i = match h {
        Hit::Dnd => return Some(Context::Dnd),
        Hit::List(grouplist::Hit::Row(i)) | Hit::Action(i, _) => i,
        _ => return None,
    };
    let note = m.note_at(i).map(|id| Context::Note(i, id));
    note.or_else(|| Some(Context::Program(i, m.group_at(i)?.to_string())))
}

/// Whether a right press at a layout point opens a menu.
pub fn has_menu(state: &State, x: f64, y: f64) -> bool {
    let Some(v) = state.notify.center.as_ref() else {
        return false;
    };
    match context(&v.model, hit(v, x, y, &state.config.theme.controls())) {
        Some(Context::Note(_, id)) => !row_actions(state, id).is_empty(),
        other => other.is_some(),
    }
}

/// At layout point (`x`, `y`). True while the press holds a part that repeats.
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
        let at = (x as i32, y as i32);
        match context(&v.model, h) {
            Some(Context::Dnd) => crate::notifydnd::open_at(state, at),
            Some(Context::Note(i, id)) => {
                v.model.press(Hit::List(grouplist::Hit::Row(i)));
                redraw(state);
                open_row_menu(state, id, at);
            }
            Some(Context::Program(i, key)) => {
                v.model.select(i);
                redraw(state);
                open_program_menu(state, key, at);
            }
            None => {}
        }
        return false;
    }
    if button != BTN_LEFT {
        return false;
    }
    if let Hit::Action(i, _) = h
        && let Some(id) = v.model.note_at(i)
        && state.consent_refuses_answer(id)
    {
        return false;
    }
    let Some(v) = state.notify.center.as_mut() else {
        return false;
    };
    let invoke = row.filter(|&i| v.model.is_live(i)).and_then(|i| v.model.note_at(i));
    if row.is_some_and(|i| !v.model.button_rows().any(|r| r == i)) {
        state.notify.moved = Some(std::time::Instant::now());
    }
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
            state.notify.center.as_ref().is_some_and(|v| v.model.holding())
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
    match sym {
        KEY_Delete | KEY_KP_Delete if mods & (MOD_CTRL | MOD_ALT) == 0 => {
            Some(Key::Edit(EditKey::Delete { word: false }))
        }
        _ => panel_key(sym, mods),
    }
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
            if crate::notifyview::invoke(state, id, DEFAULT_ACTION) {
                close(state);
            }
        }
        Event::Action { id, key } => {
            if crate::notifyview::invoke(state, id, &key) {
                close(state);
            }
        }
        Event::Menu(id) => {
            if let Some(at) = menu_point(state) {
                open_row_menu(state, id, at);
                light_keyed_menu(state);
            }
        }
        Event::GroupMenu(key) => {
            redraw(state);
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

/// Layout px.
fn menu_point(state: &State) -> Option<(i32, i32)> {
    let v = state.notify.center.as_ref()?;
    let (x, y) = v.model.menu_point(&state.config.theme.controls())?;
    Some((v.at.0 + x, v.at.1 + y))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramRow {
    Balloons,
    Sounds,
    /// Takes the program's notifications out of the history, as Delete on its heading does.
    Clear,
}

/// The rows in order, None a separator. Clear is last: the Menu key lights the first.
const PROGRAM_ROWS: [Option<ProgramRow>; 4] =
    [Some(ProgramRow::Balloons), Some(ProgramRow::Sounds), None, Some(ProgramRow::Clear)];

/// Each switch is checked while it is off for the program.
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

/// `at` in layout coordinates.
fn open_program_menu(state: &mut State, key: String, at: (i32, i32)) {
    state.close_menu();
    let items = program_items(&state.config.notifications, &key);
    state.push_context_menu(at, items, MenuKind::NotifyProgram(key), MenuFrom::Elsewhere);
}

pub fn program_row(idx: usize) -> Option<ProgramRow> {
    PROGRAM_ROWS.get(idx).copied().flatten()
}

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

/// The key and label of each one that notification `id` still takes.
fn row_actions(state: &State, id: u32) -> Vec<(String, String)> {
    let e = state.notify.log.get(id);
    (e.into_iter())
        .flat_map(|e| e.n.actions.iter().filter(|(k, _)| e.can_invoke(k)).cloned())
        .collect()
}

fn open_row_menu(state: &mut State, id: u32, at: (i32, i32)) {
    open_actions_menu(state, id, row_actions(state, id), at, false);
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
    let keys = actions.into_iter().map(|(k, _)| k).collect();
    let kind = MenuKind::NotifyActions { id, keys };
    let place = |at: (i32, i32), size: (i32, i32), usable| {
        let x = if left_of { at.0 - size.0 } else { at.0 };
        place_popup((x, at.1), size, usable)
    };
    state.push_context_menu_at(0, at, items, kind, MenuFrom::Elsewhere, place, Skin::Theme);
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

    #[test]
    fn a_menu_of_many_actions_fits_a_small_screen() {
        let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n");
        let mut h = crate::harness::Harness::with_config(config.unwrap());
        let o = h.output("TEST-1", 640, 360);
        let actions = (0..16).map(|i| (format!("a{i}"), format!("Action {i}"))).collect();
        open_actions_menu(&mut h.state, 1, actions, (100, 100), false);
        let usable = h.state.usable_area(Some(&o));
        let height = h.state.menus[0].layout.height;
        assert!(height <= usable.height, "{height} in {usable:?}");
    }

    fn header(h: &crate::harness::Harness) -> Rc<crate::raster::Canvas> {
        let v = h.state.notify.center.as_ref().expect("the center");
        v.model.icons()[0].clone().expect("the group's icon")
    }

    #[test]
    fn an_information_icon_that_never_decodes_gives_way_to_help_about() {
        let root = crate::icon::svg_theme(&["help-about"], &["dialog-information"]);
        let mut h = centered(&root);
        assert!(header(&h).pixels.iter().all(|&p| p == 0), "the stand-in is blank");
        crate::icon::land(&mut h);
        assert!(crate::icon::red(&header(&h)), "help-about shows once dialog-information fails");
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
        key(&mut h.state, crate::keys::KEY_Menu, 0);
        let menu = h.state.menus.first().expect("the Menu key opens the group's menu");
        assert!(matches!(&menu.kind, MenuKind::NotifyProgram(k) if k == "org.example.Mail"));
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
        assert!(!crate::notifyview::balloon_up(&h.state));
        assert!(h.state.notify.log.get(2).is_some());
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
        let Some(MenuItem::Entry { label, shortcut, .. }) = menu.items.last() else {
            panic!("Clear is the last row");
        };
        assert_eq!((label.as_str(), shortcut.as_deref()), ("Clear", Some("Del")));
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
        let menu = h.state.menus.first().expect("the Menu key lists its actions");
        assert_eq!(menu.items, [MenuItem::entry("Accept")]);
        h.state.close_menu();
        toggle_answering(&mut h.state);
        assert!(!is_open(&h.state));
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
        assert_eq!(row("Hello", "first\n  line"), ("Hello".into(), "first line".into()));
        assert_eq!(row("", "Subject\nmore\ntext"), ("Subject".into(), "more text".into()));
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
            Some((f64::from(v.at.0 + r.x + 4), f64::from(v.at.1 + r.y + r.height / 2)))
        };
        let v = h.state.notify.center.as_ref().unwrap();
        assert_eq!(v.model.list.detail, ["", "", "Friday at noon"], "the body");

        let (x, y) = row_of(&h, 2).expect("the plain note's row");
        press(&mut h.state, x, y, BTN_LEFT);
        let v = h.state.notify.center.as_ref().unwrap();
        assert_eq!(v.model.list.selected.and_then(|i| v.model.note_at(i)), Some(2));
        assert!(h.state.notify.log.get(2).is_some());

        let (x, y) = row_of(&h, 1).expect("the invite's row");
        press(&mut h.state, x, y, BTN_LEFT);
        let gone = (h.state.notify.log.get(1)).is_none_or(|e| !e.can_invoke(DEFAULT_ACTION));
        assert!(gone, "one click ran View and closed the invite");
        assert!(h.state.notify.center.is_none());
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
        assert!(x > row.x + 16, "right of the row's icon, not at the list's edge");
        assert_eq!(y, row.bottom());
        let menu = h.state.menus.first().expect("the Menu key lists its actions");
        assert_eq!((menu.x, menu.y), (v.at.0 + x, v.at.1 + y));
        h.state.close_menu();

        key(&mut h.state, KEY_ISO_Left_Tab, MOD_SHIFT);
        key(&mut h.state, KEY_space, 0);
        assert!(h.state.notify.log.dnd, "Shift+Tab, Space: Do not disturb is on");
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
    fn delete_dismisses_only_with_neither_ctrl_nor_alt_held() {
        for sym in [KEY_Delete, KEY_KP_Delete] {
            assert_eq!(key_of(sym, 0), Some(Key::Edit(EditKey::Delete { word: false })));
            assert_eq!(key_of(sym, MOD_SHIFT), Some(Key::Edit(EditKey::Delete { word: false })));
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
        assert_ne!(drawn(&h), fringed);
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

    fn backup(id: u32, sender: &str) -> crate::tray::Notification {
        let mut n = mail(id);
        n.app = "Backup".into();
        n.key = "org.example.Backup".into();
        n.sender = sender.into();
        n.actions = vec![("ok".into(), "Open".into()), ("later".into(), "Remind me later".into())];
        n
    }

    #[test]
    fn tab_reaches_a_notifications_buttons_enter_runs_one_and_its_senders_exit_takes_them() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let (_, heard) = crate::tray::headless(&mut h.state);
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
        assert_eq!(focus(&h), notifyhistory::Stop::Action(1), "the older one's Remind me later");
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
        let (_, heard) = crate::tray::headless(&mut h.state);
        crate::notifyview::show(&mut h.state, backup(1, ":1.40"));
        toggle_answering(&mut h.state);
        key(&mut h.state, KEY_F10, MOD_SHIFT);
        let menu = h.state.menus.first().expect("the row's menu");
        assert_eq!(menu.hovered, Some(0), "Open is lit");
        assert!(h.state.menu_keys);
        h.state.menu_key(KEY_Return);
        let said: Vec<String> = std::iter::from_fn(|| heard.try_recv().ok())
            .filter_map(|cmd| match cmd {
                crate::tray::TrayCommand::ActionInvoked { id: 1, key, .. } => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(said, ["ok"]);
        assert!(h.state.menus.is_empty());
        assert!(!is_open(&h.state));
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
        assert_eq!(menu.items, [MenuItem::entry("Open"), MenuItem::entry("Remind me later")]);
        assert!(h.state.notify.log.get(1).is_some_and(|e| e.open));
    }
}
