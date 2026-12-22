//! Tooltip glue: the show delay, hide timer and scene node for taskbar, tray, Welcome, Start menu
//! and desktop tips. A tip sits in `layers.overlay` with no owner tag, so the pointer passes through.
//! With `[effects] tooltip_fade` a tip fades in as it shows and out as it goes; one going stays on
//! the scene until it has faded (`leaving`).

use std::time::{Duration, Instant};

use reprisekit::anim::HoverFade;
use reprisekit::classic::frame::{CaptionButton, FrameHit};
use reprisekit::controls::tooltip::{
    INFO_BELOW_POINTER, INFO_BELOW_ROW, SHOW_MS, balloon_size, draw_balloon_tip, draw_info_tip,
    draw_tip, info_size, place, place_balloon, place_below, place_beside, shadow_room, task_tip,
    tip_size,
};
use reprisekit::startpanel::Spot;
use reprisekit::tr;
use reprisescene::{Input, TreeId};
use smithay::output::Output;
use smithay::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};

use crate::compositor::State;
use crate::input::Hit;
use crate::output::upload_scaled;
use crate::raster::Rect;
use crate::taskbar::TaskbarHit;
use crate::window::WindowId;

const HIDE_MS: u64 = 5000;
const FADE_IN_MS: u32 = 120;
const FADE_OUT_MS: u32 = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Taskbar {
        bar: TreeId,
        hit: TaskbarHit,
    },
    Dialog(usize, usize),
    Menu {
        depth: usize,
        row: usize,
    },
    Desktop(usize),
    StartPanel(Spot),
    Caption(WindowId, CaptionButton),
    /// A notification's icon button: its id and the button.
    Notify(u32, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tip {
    Label(String),
    Balloon { title: String, body: String },
    Info(String),
    Icon(Vec<String>),
}

/// A tip on screen and what it was drawn from, so it can be drawn again.
struct Shown {
    target: Target,
    tree: TreeId,
    tip: Tip,
    output: Output,
    fade: HoverFade,
}

/// A tip taken down and fading out.
struct Leaving {
    tree: TreeId,
    output: Output,
    fade: HoverFade,
}

#[derive(Default)]
pub struct TooltipView {
    timer: Option<RegistrationToken>,
    pending: Option<(Target, Tip)>,
    shown: Option<Shown>,
    resting: Option<Target>,
    /// The target a press landed on: it gets no tip again until the
    /// pointer rests on another, so a click whose target moves or changes
    /// its text (the tray arrow) leaves no stale tip behind.
    pressed: Option<Target>,
    /// The pointer where the shown tip opened, so a tip whose text changes redraws in place.
    at: (i32, i32),
    leaving: Vec<Leaving>,
}

impl TooltipView {
    #[cfg(test)]
    pub(crate) fn info_shown(&self) -> Option<&str> {
        match &self.shown.as_ref()?.tip {
            Tip::Info(text) => Some(text),
            _ => None,
        }
    }

    /// Whether a tip shows or waits to.
    #[cfg(test)]
    pub(crate) fn up_or_waiting(&self) -> bool {
        self.pending.is_some() || self.shown.is_some()
    }

    fn note_press(&mut self) {
        self.pressed = self.resting;
    }

    fn holds_back(&mut self, target: Target) -> bool {
        if self.pressed == Some(target) {
            return true;
        }
        self.pressed = None;
        false
    }

    fn any(&self, f: impl Fn(&Target) -> bool) -> bool {
        self.shown.as_ref().is_some_and(|s| f(&s.target))
            || self.pending.as_ref().is_some_and(|(t, _)| f(t))
    }
}

fn arm(state: &mut State, ms: u64) {
    if let Some(t) = state.tooltip.timer.take() {
        state.handle.remove(t);
    }
    if ms == 0 {
        return;
    }
    let timer = Timer::from_duration(Duration::from_millis(ms));
    match state.handle.insert_source(timer, |_, _, state| {
        state.tooltip.timer = None;
        fired(state);
        TimeoutAction::Drop
    }) {
        Ok(t) => state.tooltip.timer = Some(t),
        Err(e) => log::warn!("tooltip timer: {}", e.error),
    }
}

/// The pointer is over `hit` on bar `bar`. A new target with a tip
/// replaces whatever is showing or waiting and starts the show delay; the
/// same target as before changes nothing, so the tip stays up while the
/// pointer wanders within one button.
pub fn hover(state: &mut State, bar: TreeId, hit: TaskbarHit) {
    rest_on(state, Target::Taskbar { bar, hit }, |s| {
        label_for(s, bar, hit).map(Tip::Label)
    });
}

pub fn hover_dialog(state: &mut State, d: usize, i: Option<usize>) {
    let Some(i) = i else {
        hide(state);
        return;
    };
    rest_on(state, Target::Dialog(d, i), |s| {
        s.dialogs
            .views
            .get(d)
            .and_then(|v| v.dialog.tip(i))
            .map(|(title, body)| Tip::Balloon { title, body })
    });
}

pub fn hover_desktop(state: &mut State, index: Option<usize>) {
    let Some(i) = index else {
        if state.tooltip.any(|t| matches!(t, Target::Desktop(_))) {
            hide(state);
        }
        return;
    };
    rest_on(state, Target::Desktop(i), |s| {
        let view = s.desktop.as_ref()?;
        let place = crate::desktop::shell_place(&view.entries.get(i)?.kind)?;
        Some(Tip::Icon(vec![place.tip()]))
    });
}

pub fn hover_caption(state: &mut State, window: WindowId, hit: FrameHit) {
    let FrameHit::Button(button) = hit else {
        if state.tooltip.any(|t| matches!(t, Target::Caption(..))) {
            hide(state);
        }
        return;
    };
    rest_on(state, Target::Caption(window, button), |s| {
        let win = s.win(window)?;
        let snap = (button == CaptionButton::Maximize && win.snappable())
            .then(|| snap_layouts_keys(&s.config.keybinds))
            .flatten();
        Some(Tip::Label(caption_tip(
            button,
            win.maximized,
            snap.as_deref(),
        )))
    });
}

/// The pointer is over a notification's icon button, `(id, button, label)`, or over none.
pub fn hover_notify(state: &mut State, icon: Option<(u32, usize, String)>) {
    let Some((id, button, label)) = icon else {
        if state.tooltip.any(|t| matches!(t, Target::Notify(..))) {
            hide(state);
        }
        return;
    };
    rest_on(state, Target::Notify(id, button), |_| {
        Some(Tip::Label(label))
    });
}

/// The `snap-layouts` bind's first chord, as the key sheet spells it.
fn snap_layouts_keys(binds: &[crate::config::Keybind]) -> Option<String> {
    (binds.iter())
        .find(|b| b.action == crate::config::Action::SnapLayouts)
        .map(crate::keysheetview::bind_text)
}

pub fn hover_menu(state: &mut State, depth: usize, row: Option<usize>) {
    let Some(row) = row else {
        if state
            .tooltip
            .any(|t| matches!(t, Target::Menu { depth: d, .. } if *d == depth))
        {
            hide(state);
        }
        return;
    };
    rest_on(state, Target::Menu { depth, row }, |s| {
        if submenu_open(s, depth, row) {
            return None;
        }
        s.menus.get(depth)?.kind.tip(row).map(Tip::Info)
    });
}

/// A click on greyed row `row` of menu `depth` did nothing: the tip saying why comes up at once.
pub fn explain_greyed(state: &mut State, depth: usize, row: usize) {
    let Some(tip) = state.menus.get(depth).and_then(|m| m.kind.tip(row)) else {
        return;
    };
    hide(state);
    let target = Target::Menu { depth, row };
    state.tooltip.resting = Some(target);
    state.tooltip.pending = Some((target, Tip::Info(tip)));
    fired(state);
}

/// Menu `depth` opened a submenu: the tip of the row it hangs off goes, so it never covers it.
pub fn submenu_opened(state: &mut State, depth: usize) {
    if state.tooltip.any(
        |t| matches!(*t, Target::Menu { depth: d, row } if d == depth && submenu_open(state, d, row)),
    ) {
        hide(state);
    }
}

/// Whether row `row` of menu `depth` has its submenu open: such a row shows no tip.
fn submenu_open(state: &State, depth: usize, row: usize) -> bool {
    (state.menus.get(depth + 1)).is_some_and(|m| m.parent_row == Some(row))
}

pub fn hover_start_panel(state: &mut State, spot: Option<Spot>) {
    let Some(spot) = spot else {
        if state.tooltip.any(|t| matches!(t, Target::StartPanel(_))) {
            hide(state);
        }
        return;
    };
    rest_on(state, Target::StartPanel(spot), |s| {
        s.start_panel_tip(spot).map(Tip::Info)
    });
}

pub fn menus_closed_above(state: &mut State, depth: usize) {
    if state
        .tooltip
        .any(|t| matches!(t, Target::Menu { depth: d, .. } if *d > depth))
    {
        hide(state);
    }
}

pub fn menus_closed(state: &mut State) {
    if state.tooltip.any(|t| matches!(t, Target::Menu { .. })) {
        hide(state);
    }
}

pub fn output_gone(state: &mut State) {
    let bars: Vec<TreeId> = state.bars.iter().map(|b| b.tree).collect();
    let outputs = state.scene.outputs().to_vec();
    let dead = (state.tooltip.shown.as_ref()).is_some_and(|s| !outputs.contains(&s.output));
    let (live, gone) = std::mem::take(&mut state.tooltip.leaving)
        .into_iter()
        .partition(|l| outputs.contains(&l.output));
    state.tooltip.leaving = live;
    for l in gone {
        state.destroy_redrawn(l.tree);
    }
    if dead
        || state
            .tooltip
            .any(|t| matches!(t, Target::Taskbar { bar, .. } if !bars.contains(bar)))
    {
        hide(state);
    }
}

fn rest_on(state: &mut State, target: Target, tip: impl FnOnce(&State) -> Option<Tip>) {
    if state.tooltip.any(|t| *t == target) {
        return;
    }
    hide(state);
    state.tooltip.resting = Some(target);
    if state.tooltip.holds_back(target) {
        return;
    }
    if let Some(tip) = tip(state) {
        state.tooltip.pending = Some((target, tip));
        arm(state, u64::from(SHOW_MS));
    }
    crate::netspeed::sync(state);
}

pub fn press(state: &mut State) {
    state.tooltip.note_press();
    take_down(state);
}

/// A drag dropped: the desktop icon or taskbar button under the pointer gets no tip until the
/// pointer rests on another, so a Recycle Bin dropped on does not tip over the question it raises.
pub fn dropped(state: &mut State) {
    state.tooltip.pressed = match state.scene_hit(state.pointer_location()) {
        Hit::Desktop { index: Some(i) } => Some(Target::Desktop(i)),
        Hit::Taskbar { bar, hit } => Some(Target::Taskbar { bar, hit }),
        _ => None,
    };
    take_down(state);
}

pub fn hide(state: &mut State) {
    state.tooltip.resting = None;
    take_down(state);
}

fn take_down(state: &mut State) {
    if state.tooltip.pending.is_none() && state.tooltip.shown.is_none() {
        return;
    }
    state.tooltip.pending = None;
    if let Some(shown) = state.tooltip.shown.take() {
        fade_out(state, shown);
    }
    arm(state, 0);
    crate::netspeed::sync(state);
}

/// (in, out) of a tip's fade: both 0, at once, while `tooltip_fade` is off.
fn fade_ms(state: &State) -> (u32, u32) {
    if state.config.effects.tooltip_fade {
        (FADE_IN_MS, FADE_OUT_MS)
    } else {
        (0, 0)
    }
}

/// `shown` fades out from where its fade is, or goes at once with the fade off.
fn fade_out(state: &mut State, shown: Shown) {
    let now = crate::animclock::now();
    let (fade_in, fade_out) = fade_ms(state);
    let mut fade = shown.fade;
    fade.set(false, now, fade_in, fade_out);
    if fade.settled(now) {
        state.destroy_redrawn(shown.tree);
        return;
    }
    state.tooltip.leaving.push(Leaving {
        tree: shown.tree,
        output: shown.output,
        fade,
    });
    state.animate(crate::animclock::Anim::TipFade);
}

/// One frame of the shown tip fading in and of each tip fading out; whether one still fades.
pub(crate) fn fade_step(state: &mut State, now: Instant) -> bool {
    let v = &state.tooltip;
    let shown = (v.shown.iter()).map(|s| (s.tree, s.output.clone(), s.fade));
    let leaving = (v.leaving.iter()).map(|l| (l.tree, l.output.clone(), l.fade));
    let fades: Vec<_> = shown.chain(leaving).collect();
    let fading = crate::animclock::pose_fades(state, now, &fades);
    let (faded, still) =
        (std::mem::take(&mut state.tooltip.leaving).into_iter()).partition(|l| l.fade.settled(now));
    state.tooltip.leaving = still;
    for l in faded {
        state.destroy_redrawn(l.tree);
    }
    fading
}

fn fired(state: &mut State) {
    if state.tooltip.shown.is_some() {
        take_down(state);
        return;
    }
    let Some((target, mut tip)) = state.tooltip.pending.take() else {
        return;
    };
    // The speed was first read when the pointer came to rest: read it again for a rate.
    if let Target::Taskbar { bar, hit } = target
        && speed_target(state, target)
    {
        crate::netspeed::sample(state);
        if let Some(label) = label_for(state, bar, hit) {
            tip = Tip::Label(label);
        }
    }
    if !state.menus.is_empty() && !matches!(target, Target::Menu { .. } | Target::StartPanel(_)) {
        crate::netspeed::sync(state);
        return;
    }
    let cursor = state.pointer_location();
    let output = match target {
        Target::Taskbar { bar, .. } => state.bar(bar).map(|b| b.output.clone()),
        Target::Dialog(d, _) => state.dialogs.views.get(d).map(|v| v.output.clone()),
        Target::Menu { depth, .. } => state.menus.get(depth).map(|m| m.output.clone()),
        Target::Desktop(_) => state.output_at(cursor.x, cursor.y),
        Target::StartPanel(_) => state.start_panel_output(),
        Target::Caption(..) | Target::Notify(..) => state.output_at(cursor.x, cursor.y),
    };
    let Some(output) = output else {
        crate::netspeed::sync(state);
        return;
    };
    state.tooltip.at = (cursor.x as i32, cursor.y as i32);
    let mut fade = HoverFade::default();
    let (fade_in, fade_out) = fade_ms(state);
    fade.set(true, crate::animclock::now(), fade_in, fade_out);
    show_tip(state, target, tip, output, state.tooltip.at, fade);
    arm(state, HIDE_MS);
}

/// Whether `target`'s tip carries the network speed: the meter's, and the network icon's.
fn speed_target(state: &State, target: Target) -> bool {
    let Target::Taskbar { bar, hit } = target else {
        return false;
    };
    match hit {
        TaskbarHit::Meter => true,
        TaskbarHit::Tray(i) => {
            tray_item(state, bar, i).is_some_and(|it| it.key == crate::netspeed::NETWORK_ITEM)
        }
        _ => false,
    }
}

/// Whether a tip carrying the network speed is up or waiting to show.
pub fn shows_speed(state: &State) -> bool {
    state.tooltip.any(|&t| speed_target(state, t))
}

/// The speed changed: a tip showing it is drawn again in place, its hide timer left running.
pub fn speed_changed(state: &mut State) {
    let Some(target) = state.tooltip.shown.as_ref().map(|s| s.target) else {
        return;
    };
    let Target::Taskbar { bar, hit } = target else {
        return;
    };
    if !speed_target(state, target) {
        return;
    }
    let Some(label) = label_for(state, bar, hit) else {
        return;
    };
    redraw_shown(state, Some(Tip::Label(label)));
}

/// The fonts changed: a shown tip is drawn again in the new face where it opened, its hide timer
/// left running.
pub fn refont(state: &mut State) {
    redraw_shown(state, None);
}

/// Draws the shown tip again where it opened, as `tip` or else as before.
fn redraw_shown(state: &mut State, tip: Option<Tip>) {
    let Some(shown) = state.tooltip.shown.take() else {
        return;
    };
    state.destroy_redrawn(shown.tree);
    let tip = tip.unwrap_or(shown.tip);
    let at = state.tooltip.at;
    show_tip(state, shown.target, tip, shown.output, at, shown.fade);
}

fn tray_item(state: &State, bar: TreeId, i: usize) -> Option<&crate::tray::TrayItem> {
    let tray = state.tray.as_ref()?;
    match crate::tray::cell_at(state, bar, i)? {
        crate::tray::Cell::Hidden(_) => tray.item_at(&crate::tray::row(state, bar), i),
        crate::tray::Cell::Item(i) => tray.items.get(i),
        crate::tray::Cell::Builtin(_) => None,
    }
}

/// Draws `tip` and puts it on the scene at `fade`'s level, fading in from there while it moves.
fn show_tip(
    state: &mut State,
    target: Target,
    tip: Tip,
    output: Output,
    cursor: (i32, i32),
    fade: HoverFade,
) {
    let now = crate::animclock::now();
    let scale = state.draw_scale_at(Some(&output)).max(1);
    let (canvas, (x, y)) = drawn_tip(state, target, &tip, &output, cursor);
    let scene = &mut state.scene;
    let tree = scene.tree_create(state.layers.overlay);
    crate::glass::leave_out(scene, tree);
    crate::output::keep_on(scene, tree, &output);
    let buffer = scene.buffer_create(tree);
    scene.set_input(buffer, Input::Passthrough);
    scene.set_position(tree, x, y);
    scene.set_opacity(tree, fade.level(now));
    upload_scaled(scene, buffer, &canvas, scale);
    state.tooltip.shown = Some(Shown {
        target,
        tree,
        tip,
        output,
        fade,
    });
    state.redraw_nodes(Vec::new(), &[tree.into()]);
    if !fade.settled(now) {
        state.animate(crate::animclock::Anim::TipFade);
    }
}

/// `tip` drawn at `output`'s scale and where it goes, in layout px. It is sized as it draws
/// there: hinted text at a larger size can run wider than the scale times its width at scale 1.
fn drawn_tip(
    state: &State,
    target: Target,
    tip: &Tip,
    output: &Output,
    cursor: (i32, i32),
) -> (crate::raster::Canvas, (i32, i32)) {
    let drawn_for = state.target_at(Some(output));
    let scale = drawn_for.scale();
    let base = &state.config.theme;
    let theme = base.scaled(scale);
    let text = state.text.for_target(drawn_for);
    let layout = |(w, h): (i32, i32)| ((w + scale - 1) / scale, (h + scale - 1) / scale);
    let screen = state.layout_box(Some(output));
    // A taskbar tip opens on the screen side of the bar: above the
    // pointer over a bottom bar, under it below a top bar, beside a side
    // bar level with the pointer.
    let p = state.bar_placement(output);
    let below = p.edge == reprisekit::taskbar::Edge::Top;
    let beside = matches!(target, Target::Taskbar { .. }) && p.edge.is_side();
    let caption = match target {
        Target::Caption(w, b) => caption_button_rect(state, w, b),
        _ => None,
    };
    let room = shadow_room(base, screen);
    match tip {
        Tip::Label(label) => {
            let size = layout(tip_size(text, &theme, label));
            let at = if let Some(button) = caption {
                place_caption(cursor, size, room, button, state.snap_picker.is_shown())
            } else if beside {
                let right = p.edge == reprisekit::taskbar::Edge::Left;
                place_beside(cursor, p.screen_side(), right, size, room)
            } else {
                place(cursor, size, room, below)
            };
            (draw_tip(&theme, text, label), at)
        }
        Tip::Balloon { title, body } => (
            draw_balloon_tip(&theme, text, title, body),
            place_balloon(
                cursor,
                layout(balloon_size(text, &theme, title, body)),
                screen,
            ),
        ),
        Tip::Info(body) => {
            let row = match target {
                Target::Menu { depth, row } => menu_row_rect(state, depth, row),
                _ => None,
            };
            // A menu row's tip hangs under the row unless the pointer is
            // on it; every other infotip hangs under the pointer.
            let anchor = match row {
                Some(r) if !r.contains(cursor.0, cursor.1) => {
                    (r.x + INFO_BELOW_ROW.0, r.bottom() + INFO_BELOW_ROW.1)
                }
                _ => (cursor.0, cursor.1 + INFO_BELOW_POINTER),
            };
            (
                draw_info_tip(&theme, text, body),
                place_below(anchor, layout(info_size(text, &theme, body)), room),
            )
        }
        Tip::Icon(lines) => {
            use reprisekit::controls::infotip;
            (
                infotip::draw(&theme, text, lines, scale),
                infotip::place(cursor, layout(infotip::size(text, &theme, lines)), room),
            )
        }
    }
}

fn menu_row_rect(state: &State, depth: usize, row: usize) -> Option<Rect> {
    let m = state.menus.get(depth)?;
    let r = *m.layout.rows.get(row)?;
    Some(Rect::new(m.x + r.x, m.y + r.y, r.width, r.height))
}

/// Caption button `b` of window `w` in layout coordinates.
fn caption_button_rect(state: &State, w: WindowId, b: CaptionButton) -> Option<Rect> {
    let win = state.win(w)?;
    let frame = win.frame_rect();
    let r = win.geom.button_rect(b);
    Some(Rect::new(frame.x + r.x, frame.y + r.y, r.width, r.height))
}

/// Where caption `button`'s tip goes: under the pointer, or above it while the snap layout
/// `picker` hangs under the button; with no room above (a maximized window), left of the button.
fn place_caption(
    cursor: (i32, i32),
    size: (i32, i32),
    screen: Rect,
    button: Rect,
    picker: bool,
) -> (i32, i32) {
    if !picker {
        return place(cursor, size, screen, true);
    }
    let above = place(cursor, size, screen, false);
    if above.1 + size.1 < cursor.1 {
        return above;
    }
    place_beside(cursor, button.x, false, size, screen)
}

/// A caption button's tip; the maximize button's names the `snap-layouts`
/// keys on a second line when they are bound.
fn caption_tip(button: CaptionButton, maximized: bool, snap_keys: Option<&str>) -> String {
    let name = button.name(maximized);
    match snap_keys {
        Some(keys) if button == CaptionButton::Maximize => {
            format!("{name}\n{}", tr!("bar-tip-snap-layouts", keys = keys))
        }
        _ => name.to_string(),
    }
}

fn chevron_tip(arrow: bool, open: bool) -> String {
    if arrow && open {
        tr!("bar-tip-hide-inactive-icons")
    } else {
        tr!("bar-tip-show-hidden-icons")
    }
}

pub(crate) fn label_for(state: &State, bar: TreeId, hit: TaskbarHit) -> Option<String> {
    match hit {
        TaskbarHit::Start => Some(tr!("bar-tip-start")),
        TaskbarHit::Quick(i) => state.quicklaunch.get(i).map(|q| q.name(&state.app_index)),
        TaskbarHit::Clock => Some(crate::taskbar::date_text()),
        TaskbarHit::Pager(i) => Some(state.pager_tip(i)),
        // The peek starts as the tip would show, and the tip would cover the clock.
        TaskbarHit::ShowDesktop if crate::peek::peek_enabled(&state.config) => None,
        TaskbarHit::ShowDesktop => Some(tr!("bar-tip-show-desktop")),
        TaskbarHit::Chevron => {
            let open = state.bar(bar).is_some_and(|b| b.tray_open);
            Some(chevron_tip(crate::trayreveal::slides(state, bar), open))
        }
        TaskbarHit::More => Some(tr!("bar-tip-more-windows")),
        TaskbarHit::QuickMore => Some(reprisekit::taskbar::quick_more_name()),
        TaskbarHit::Meter => Some(match crate::netspeed::line(state) {
            Some(line) => format!("{}\n{line}", tr!("bar-tip-network-speed")),
            None => tr!("bar-tip-network-speed"),
        }),
        TaskbarHit::Tray(i) => match crate::tray::cell_at(state, bar, i)? {
            crate::tray::Cell::Builtin(b) => crate::tray::builtin::shown(state)
                .get(b)
                .and_then(|&b| crate::tray::builtin::label(state, b)),
            _ => {
                let item = tray_item(state, bar, i).filter(|it| !it.tooltip.is_empty())?;
                let speed = (item.key == crate::netspeed::NETWORK_ITEM)
                    .then(|| crate::netspeed::line(state))
                    .flatten();
                Some(match speed {
                    Some(line) => format!("{}\n{line}", item.tooltip),
                    None => item.tooltip.clone(),
                })
            }
        },
        TaskbarHit::Task(i) => {
            let b = state.bar(bar)?;
            // The preview panel (`taskpreview`) names the windows instead;
            // a pinned app with none has no panel, so it keeps its tip.
            if state.config.previews.taskbar
                && b.slots.get(i).is_some_and(|s| !s.windows.is_empty())
            {
                return None;
            }
            let rect = *b.layout.tasks.get(i)?;
            let (title, bold) = state.task_button_name(b, i)?;
            let size = state.config.theme.fonts.size_px;
            task_tip(&state.text, size, &title, bold, rect.width)
        }
        TaskbarHit::Grip(_) | TaskbarHit::Resize | TaskbarHit::Nothing => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_tip_follows_its_run() {
        assert_eq!(chevron_tip(true, false), "Show hidden icons");
        assert_eq!(chevron_tip(true, true), "Hide inactive icons");
    }

    #[test]
    fn a_pressed_target_gets_no_tip_until_the_pointer_moves_on() {
        let (arrow, icon) = (Target::Desktop(0), Target::Desktop(1));
        let mut v = TooltipView {
            resting: Some(arrow),
            ..TooltipView::default()
        };
        v.note_press();
        assert!(v.holds_back(arrow), "the pressed target stays quiet");
        assert!(
            v.holds_back(arrow),
            "for as long as the pointer stays on it"
        );
        assert!(!v.holds_back(icon), "another target gets its tip");
        assert!(!v.holds_back(arrow), "and the pressed one again after that");
    }

    #[test]
    fn a_drop_holds_back_only_the_shell_target_under_the_pointer() {
        use smithay::utils::Point;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let at = (40.0, 754.0);
        let Hit::Taskbar { bar, hit } = h.state.scene_hit(Point::from(at)) else {
            panic!("the bar is at {at:?}");
        };
        let button = Target::Taskbar { bar, hit };
        h.pointer_to(at.0, at.1);
        dropped(&mut h.state);
        assert!(h.state.tooltip.holds_back(button), "the target dropped on");
        assert!(
            h.state.tooltip.holds_back(button),
            "while the pointer stays"
        );
        assert!(
            !h.state.tooltip.holds_back(Target::Desktop(0)),
            "not another"
        );
        assert!(!h.state.tooltip.holds_back(button), "nor it after that");

        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let on_window = (0..768)
            .step_by(8)
            .flat_map(|y| {
                (0..1024)
                    .step_by(8)
                    .map(move |x| (f64::from(x), f64::from(y)))
            })
            .find(|&p| matches!(h.state.scene_hit(Point::from(p)), Hit::Surface { .. }))
            .expect("the window");
        h.pointer_to(on_window.0, on_window.1);
        dropped(&mut h.state);
        assert!(
            !h.state.tooltip.holds_back(Target::Desktop(0)),
            "a drop on a window holds back no later tip"
        );
    }

    #[test]
    fn a_shown_tip_is_drawn_again_in_a_new_face_where_it_opened() {
        reprisekit::pins::fonts();
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bar = &h.state.bars[0];
        let (tree, start, output) = (bar.tree, bar.layout.start, bar.output.clone());
        let p = h.state.bar_placement(&output);
        let at = (
            p.shown.x + start.x + start.width / 2,
            p.shown.y + start.y + start.height / 2,
        );
        h.pointer_to(f64::from(at.0), f64::from(at.1));
        h.run_for(u64::from(SHOW_MS) + 200);
        let shown = h
            .state
            .tooltip
            .shown
            .as_ref()
            .expect("the Start button's tip shows");
        let target = Target::Taskbar {
            bar: tree,
            hit: TaskbarHit::Start,
        };
        assert_eq!(shown.target, target);
        let (old, tip) = (shown.tree, shown.tip.clone());
        let before = h.state.scene.extents(old).expect("drawn");
        let mut cfg = h.state.config.clone();
        cfg.theme.fonts.family = vec!["DejaVu Sans".into()];
        crate::configwatch::reload(&mut h.state, cfg);
        let shown = h.state.tooltip.shown.as_ref().expect("the tip stays up");
        let after = h.state.scene.extents(shown.tree).expect("drawn");
        let (wanted, at) = drawn_tip(&h.state, target, &tip, &output, at);
        assert_eq!(after.size.w, wanted.width as i32, "drawn in the new face");
        assert!(
            after.size.w > before.size.w,
            "DejaVu Sans runs wider than Tahoma"
        );
        assert_eq!(
            (after.loc.x, after.loc.y),
            at,
            "placed from where it opened"
        );
        assert!(
            h.state.scene.extents(old).is_none(),
            "the old picture is gone"
        );
    }

    #[test]
    fn the_strip_has_a_tip_only_while_peek_is_off() {
        for (peek, tip) in [(true, false), (false, true)] {
            let text = format!("[appearance]\ninterface = \"glass\"\n[taskbar]\npeek = {peek}\n");
            let mut h =
                crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
            h.output("TEST-1", 1024, 768);
            let bar = h.state.bars[0].tree;
            hover(&mut h.state, bar, TaskbarHit::ShowDesktop);
            crate::peek::show_desktop_hover(&mut h.state, true);
            assert_eq!(
                h.state.tooltip.pending.is_some(),
                tip,
                "peek {peek}: a tip is armed"
            );
            for _ in 0..16 {
                h.run_for(50);
                assert!(
                    tip || h.state.tooltip.shown.is_none(),
                    "peek on: the strip's tip never shows"
                );
            }
            assert_eq!(h.state.peek.active(), peek, "peek {peek}: the peek runs");
            assert_eq!(
                h.state.tooltip.shown.is_some(),
                tip,
                "peek {peek}: the tip shows"
            );
        }
    }

    #[test]
    fn an_open_menu_keeps_the_desktop_icons_tip_down() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.pointer_to(40.0, 40.0);
        h.state.open_desktop_menu((60, 40));
        assert!(!h.state.menus.is_empty());
        rest_on(&mut h.state, Target::Desktop(0), |_| {
            Some(Tip::Icon(vec!["Recycle Bin".into()]))
        });
        h.run_for(u64::from(SHOW_MS) + 200);
        assert!(
            h.state.tooltip.shown.is_none(),
            "only the open menu's rows tip"
        );
    }

    #[test]
    fn keys_through_the_start_menu_raise_no_infotip_and_the_pointer_does() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.toggle_start_from_keys();
        h.dispatch();
        h.state.menu_key(crate::keys::KEY_s);
        let depth = h.state.menus.len() - 1;
        assert_eq!(depth, 1, "S opens Settings");
        let row = h.state.menus[depth].hovered.expect("its first row is lit");
        assert!(h.state.menus[depth].kind.tip(row).is_some());
        let up = |h: &crate::harness::Harness| {
            h.state.tooltip.shown.is_some() || h.state.tooltip.pending.is_some()
        };
        h.run_for(u64::from(SHOW_MS) + 200);
        assert!(!up(&h), "a row the keys light gets no tip");
        h.state.menu_hover(depth, Some(row));
        h.run_for(u64::from(SHOW_MS) + 200);
        assert_eq!(h.state.menus.len(), 3, "Control Panel's own list opened");
        assert!(!up(&h), "a row whose list is open gets no tip");
        h.state.menu_key(crate::keys::KEY_Left);
        let network = row + 2;
        assert!(h.state.menus[depth].kind.tip(network).is_some());
        h.state.menu_hover(depth, Some(network));
        h.run_for(u64::from(SHOW_MS) + 200);
        assert!(
            h.state.tooltip.shown.is_some(),
            "the pointer resting on a row does"
        );
        h.state.menu_key(crate::keys::KEY_Down);
        assert!(!up(&h), "a key moving on takes it down");
    }

    #[test]
    fn the_maximize_tip_names_the_snap_layouts_keys_when_bound() {
        use CaptionButton::{Close, Maximize, Minimize};
        let keys = Some("Super+Z");
        assert_eq!(
            caption_tip(Maximize, false, keys),
            "Maximize\nSnap layouts: Super+Z"
        );
        assert_eq!(
            caption_tip(Maximize, true, Some("Ctrl+Alt+L")),
            "Restore Down\nSnap layouts: Ctrl+Alt+L",
            "a rebound key shows"
        );
        assert_eq!(caption_tip(Maximize, false, None), "Maximize", "unbound");
        assert_eq!(caption_tip(Minimize, false, keys), "Minimize");
        assert_eq!(caption_tip(Close, true, keys), "Close");
    }

    #[test]
    fn a_caption_tip_clears_the_button_under_the_pointer() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let size = (120, 30);
        let max = Rect::new(1860, 4, 21, 21);
        let on = (1870, 14);
        let at = place_caption(on, size, screen, max, true);
        let tip = Rect::new(at.0, at.1, size.0, size.1);
        assert_eq!(
            at,
            (1738, 0),
            "left of the maximize button of a maximized window"
        );
        assert!(!tip.intersects(max), "the button stays clear");
        let low = Rect::new(900, 300, 21, 21);
        assert_eq!(
            place_caption((910, 310), size, screen, low, true),
            (909, 272),
            "above the pointer with room there"
        );
        assert_eq!(
            place_caption(on, size, screen, max, false),
            (1799, 35),
            "under the pointer with no picker"
        );
    }

    #[test]
    fn the_snap_layouts_keys_read_from_the_bind() {
        use crate::config::Config;
        let keys = |toml: &str| snap_layouts_keys(&Config::parse(toml).unwrap().keybinds);
        assert_eq!(keys("").as_deref(), Some("Super+Z"));
        let unbound = "[[keybinds]]\nkeys = \"Super+z\"\naction = \"none\"\n";
        assert_eq!(keys(unbound), None);
        let rebound =
            format!("{unbound}[[keybinds]]\nkeys = \"Ctrl+Alt+l\"\naction = \"snap-layouts\"\n");
        assert_eq!(keys(&rebound).as_deref(), Some("Ctrl+Alt+L"));
    }

    #[test]
    fn a_dialog_opened_under_a_resting_pointer_takes_the_desktop_tip_down() {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        let area = h.state.usable_area(Some(&out));
        let (cx, cy) = (area.x + area.width / 2, area.y + area.height / 2);
        h.pointer_to(f64::from(cx), f64::from(cy));
        rest_on(&mut h.state, Target::Desktop(0), |_| {
            Some(Tip::Icon(vec!["Recycle Bin".into()]))
        });
        h.state.open_dialog(crate::dialog::Dialog::error(
            "Error",
            "Under the pointer.".into(),
        ));
        h.run_for(u64::from(SHOW_MS) + 200);
        assert!(
            h.state.tooltip.shown.is_none() && h.state.tooltip.pending.is_none(),
            "the pointer rests on the dialog, so the icon's tip stays down"
        );
    }

    #[test]
    fn a_speed_tip_reads_the_counters_only_while_it_is_pending_or_up() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        let meter = Target::Taskbar {
            bar,
            hit: TaskbarHit::Meter,
        };
        rest_on(&mut h.state, meter, |s| {
            label_for(s, bar, TaskbarHit::Meter).map(Tip::Label)
        });
        assert!(crate::netspeed::sampling(&h.state), "pending");
        h.run_for(u64::from(SHOW_MS) + 200);
        assert!(h.state.tooltip.shown.is_some());
        assert!(crate::netspeed::sampling(&h.state), "shown");
        hide(&mut h.state);
        assert!(!crate::netspeed::sampling(&h.state), "hidden");
    }

    #[test]
    fn a_tip_at_the_right_edge_at_scale_2_keeps_its_border_on_the_screen() {
        use smithay::output::Scale;
        for text_size in [100, 200] {
            let toml = format!("[accessibility]\ntext_size = {text_size}\n");
            let config = crate::config::Config::parse(&toml).unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            let out = h.output("TEST-1", 1024, 768);
            out.change_current_state(None, None, Some(Scale::Integer(2)), None);
            h.state.update_layout();
            let screen = h.state.layout_box(Some(&out));
            let tip = Tip::Label("Wednesday, September 30, 2026".into());
            let cursor = (screen.right() - 2, screen.y + screen.height / 2);
            let (canvas, (x, _)) = drawn_tip(&h.state, Target::Desktop(0), &tip, &out, cursor);
            let end = 2 * x + canvas.width as i32;
            assert!(
                end <= 2 * (screen.right() - 1),
                "at {text_size}% the tip ends at device x {end}, at most {}",
                2 * (screen.right() - 1)
            );
        }
    }

    /// A harness on one output with the desktop icon's tip shown from `fired`.
    fn tip_up(fade: bool) -> crate::harness::Harness {
        let mut config = crate::config::Config::default();
        config.effects.tooltip_fade = fade;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.pointer_to(500.0, 400.0);
        let tip = Tip::Icon(vec!["Recycle Bin".into()]);
        h.state.tooltip.pending = Some((Target::Desktop(0), tip));
        fired(&mut h.state);
        h
    }

    #[test]
    fn a_tip_fades_in_and_out_and_its_frames_stop_after() {
        use crate::animclock::{Anim, assert_steps_until, fading_in, step};
        let in_ms = Duration::from_millis(u64::from(FADE_IN_MS));
        let out_ms = Duration::from_millis(u64::from(FADE_OUT_MS));
        let mut h = tip_up(true);
        let shown = h.state.tooltip.shown.as_mut().expect("the tip shows");
        let tree = shown.tree;
        let first = h.state.scene.opacity(tree).unwrap();
        assert!(first < 0.5, "it opens unseen, at {first}");
        let start = Instant::now();
        shown.fade = fading_in(start, FADE_IN_MS, FADE_OUT_MS);
        step(&mut h.state, start + in_ms / 4);
        let part = h.state.scene.opacity(tree).unwrap();
        assert!(part > 0.0 && part < 0.5, "a quarter in it shows {part}");
        let (from, end) = (start + in_ms / 2, start + in_ms);
        assert_steps_until(&mut h.state, Anim::TipFade, &["TEST-1"], from, end);
        assert_eq!(h.state.scene.opacity(tree), Some(1.0), "shown whole");

        let mut whole = HoverFade::default();
        whole.set(true, Instant::now(), 0, 0);
        h.state.tooltip.shown.as_mut().unwrap().fade = whole;
        let start = Instant::now();
        hide(&mut h.state);
        let hidden_at = Instant::now();
        assert!(h.state.tooltip.shown.is_none(), "it is down at once");
        assert!(h.state.scene.extents(tree).is_some(), "and still drawn");
        let (from, end) = (start + out_ms / 2, hidden_at + out_ms);
        assert_steps_until(&mut h.state, Anim::TipFade, &["TEST-1"], from, end);
        assert!(h.state.scene.extents(tree).is_none(), "gone once faded");
        assert!(h.state.tooltip.leaving.is_empty());
    }

    #[test]
    fn a_tip_taken_down_while_it_fades_in_fades_out_from_where_it_was() {
        let mut h = tip_up(true);
        let shown = h.state.tooltip.shown.as_mut().unwrap();
        shown.fade = crate::animclock::half_fade(true, FADE_IN_MS, FADE_OUT_MS);
        let tree = shown.tree;
        let pressed = Instant::now() + Duration::from_secs(60);
        crate::animclock::hold_clock_at(pressed);
        press(&mut h.state);
        crate::animclock::step(&mut h.state, pressed);
        assert_eq!(
            h.state.scene.opacity(tree),
            Some(0.5),
            "it starts out from half shown"
        );
        let out_ms = u64::from(FADE_OUT_MS);
        crate::animclock::step(&mut h.state, pressed + Duration::from_millis(out_ms / 8));
        let level = h.state.scene.opacity(tree).unwrap();
        assert!(level < 0.5, "and goes down from there, at {level}");
    }

    #[test]
    fn with_the_fade_off_a_tip_shows_and_goes_at_once() {
        let mut h = tip_up(false);
        let tree = h.state.tooltip.shown.as_ref().unwrap().tree;
        assert_eq!(h.state.scene.opacity(tree), Some(1.0), "shown whole");
        let running = |h: &crate::harness::Harness| {
            h.state.anim_clock.running(crate::animclock::Anim::TipFade)
        };
        assert!(!running(&h), "nothing fades");
        hide(&mut h.state);
        assert!(h.state.scene.extents(tree).is_none(), "gone at once");
        assert!(!running(&h), "nothing fades out");
    }

    #[test]
    fn the_flyouts_tip_stays_put() {
        assert_eq!(chevron_tip(false, false), "Show hidden icons");
        assert_eq!(chevron_tip(false, true), "Show hidden icons");
    }
}
