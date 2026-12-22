//! The taskbar's menus, button grouping and clock text. Model, layout, hit test and access live in
//! `reprisekit::taskbar`; paint is `reprisekit::look::draw_taskbar`.

pub use reprisekit::taskbar::{
    Band, Bands, PagerButton, PopupCell, TaskEntry, TaskRow, TaskRows, TaskbarCounts, TaskbarHit,
    TaskbarLayout, TaskbarNames, TaskbarShape, TaskbarState, access, quick_icon_origin,
};

use crate::config::TaskbarButtons;
use crate::quicklaunch::QuickItem;
use crate::startmenu::MenuItem;
use crate::text::split_mnemonic;
use reprisekit::anim::{Ease, Tween};
use reprisekit::raster::Rect;
use reprisekit::tr;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarCommand {
    Toolbars,
    QuickLaunch,
    Cascade,
    TileHorizontal,
    TileVertical,
    /// Put back the windows the last Cascade or Tile placed.
    UndoArrange,
    ShowDesktop,
    TaskManager,
    LockTaskbar,
    Properties,
    /// Name the pager's desktop n.
    RenameDesktop(usize),
    /// The Start button's menu: the user's applications folder, and Settings' Start Menu page.
    OpenPrograms,
    ExplorePrograms,
    StartProperties,
}

/// The taskbar's right-click menu rows and, parallel to them, what each does (None at a separator).
/// Over the pager's desktop `pager` it starts with Rename Desktop; `undo` adds the row that puts
/// back the last Cascade or Tile.
pub fn taskbar_menu(
    locked: bool,
    has_windows: bool,
    pager: Option<usize>,
    undo: Option<crate::arrange::Undo>,
) -> (Vec<MenuItem>, Vec<Option<TaskbarCommand>>) {
    use TaskbarCommand::*;
    let rename = pager.map(|n| {
        (
            tr!("bar-menu-rename-desktop"),
            None,
            true,
            false,
            RenameDesktop(n),
        )
    });
    let undo = undo.map(|u| {
        let arrange = match u {
            crate::arrange::Undo::Cascade => "cascade",
            crate::arrange::Undo::Tile => "tile",
        };
        (
            tr!("bar-menu-undo", arrange = arrange),
            None,
            true,
            false,
            UndoArrange,
        )
    });
    let rows = [
        rename,
        None,
        Some((tr!("bar-menu-toolbars"), None, true, true, Toolbars)),
        None,
        Some((tr!("bar-menu-cascade"), None, has_windows, false, Cascade)),
        Some((
            tr!("bar-menu-tile-horizontally"),
            None,
            has_windows,
            false,
            TileHorizontal,
        )),
        Some((
            tr!("bar-menu-tile-vertically"),
            None,
            has_windows,
            false,
            TileVertical,
        )),
        Some((tr!("bar-menu-show-desktop"), None, true, false, ShowDesktop)),
        None,
        Some((tr!("bar-menu-task-manager"), None, true, false, TaskManager)),
        None,
        Some((
            tr!("bar-menu-lock-taskbar"),
            Some(locked),
            true,
            false,
            LockTaskbar,
        )),
        Some((tr!("bar-menu-properties"), None, true, false, Properties)),
    ];
    let mut rows = rows.to_vec();
    if let Some(u) = undo {
        let i = (rows.iter()).position(|r| matches!(r, Some((.., ShowDesktop))));
        rows.insert(i.unwrap_or(rows.len()), Some(u));
    }
    let rows = &rows[if pager.is_some() { 0 } else { 2 }..];
    let items = rows
        .iter()
        .map(|r| match r {
            Some((label, check, enabled, submenu, _)) => {
                menu_row(label, *check, *enabled, *submenu)
            }
            None => MenuItem::Separator,
        })
        .collect();
    let commands = rows
        .iter()
        .map(|r| r.as_ref().map(|(.., cmd)| *cmd))
        .collect();
    (items, commands)
}

/// The Start button's right-click menu rows and, parallel to them, what each does.
pub fn start_button_menu() -> (Vec<MenuItem>, Vec<Option<TaskbarCommand>>) {
    use TaskbarCommand::*;
    let row = |label: &str, bold: bool| menu_row(label, None, true, false).bold(bold);
    (
        vec![
            row(&tr!("bar-start-open"), true),
            row(&tr!("bar-start-explore"), false),
            MenuItem::Separator,
            row(&tr!("bar-start-properties"), false),
        ],
        vec![
            Some(OpenPrograms),
            Some(ExplorePrograms),
            None,
            Some(StartProperties),
        ],
    )
}

/// The Toolbars submenu: Quick Launch, greyed while `pinned` puts its programs on the task row.
pub fn toolbars_menu(
    quick_shown: bool,
    pinned: bool,
) -> (Vec<MenuItem>, Vec<Option<TaskbarCommand>>) {
    (
        vec![menu_row(
            &tr!("bar-menu-quick-launch"),
            Some(quick_shown),
            !pinned,
            false,
        )],
        vec![Some(TaskbarCommand::QuickLaunch)],
    )
}

/// A row, a check row when `check` holds its state.
fn menu_row(label: &str, check: Option<bool>, enabled: bool, submenu: bool) -> MenuItem {
    let (label, mnemonic) = split_mnemonic(label);
    let mut row = MenuItem::entry(label)
        .enabled(enabled)
        .submenu(submenu)
        .mnemonic(mnemonic);
    if let Some(on) = check {
        row.set_checked(on);
    }
    row
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickCommand {
    Open,
    Delete,
}

pub fn quick_menu() -> (Vec<MenuItem>, Vec<Option<QuickCommand>>) {
    let entry = |label: &str, bold: bool| {
        let (label, mnemonic) = split_mnemonic(label);
        MenuItem::entry(label).mnemonic(mnemonic).bold(bold)
    };
    (
        vec![
            entry(&tr!("bar-quick-open"), true),
            MenuItem::Separator,
            entry(&tr!("bar-quick-delete"), false),
        ],
        vec![Some(QuickCommand::Open), None, Some(QuickCommand::Delete)],
    )
}

/// Move Quick Launch button `from` into slot `slot` (a gap index 0..=len, as `TaskbarLayout::drop_slot`
/// counts). Returns whether the order changed.
pub fn move_button<T>(v: &mut Vec<T>, from: usize, slot: usize) -> bool {
    if from >= v.len() || slot > v.len() || slot == from || slot == from + 1 {
        return false;
    }
    let item = v.remove(from);
    let to = if slot > from { slot - 1 } else { slot };
    v.insert(to, item);
    true
}

/// Per-button width (logical px) at 100% text below which the bar counts as full and same-app
/// windows group; [`group_below`] grows it with the text.
pub const GROUP_BELOW: i32 = 62;

/// [`GROUP_BELOW`] at `shape`'s text size, grown as the task buttons are.
pub fn group_below(shape: &TaskbarShape) -> i32 {
    shape.text.len(GROUP_BELOW)
}

/// Group windows into taskbar buttons. `apps[i]` is window `i`'s group key (its app id). `mode`:
/// - `WhenFull`: every window is its own button if each would get at least `single_min` px in `avail`
///   (`gap` px apart); otherwise apps with two or more windows collapse into one button.
/// - `Combine`: every app's windows share one button.
/// - `Never`, `Group`: every window is its own button.
///
/// A group takes its first window's place. Returns the window indices behind each button.
pub fn plan_buttons(
    apps: &[String],
    avail: i32,
    single_min: i32,
    gap: i32,
    mode: TaskbarButtons,
) -> Vec<Vec<usize>> {
    let n = apps.len();
    if n == 0 {
        return Vec::new();
    }
    let alone = || (0..n).map(|i| vec![i]).collect();
    match mode {
        TaskbarButtons::Never | TaskbarButtons::Group => return alone(),
        TaskbarButtons::WhenFull => {
            let per = (avail - gap * (n as i32 - 1)) / n as i32;
            if per >= single_min {
                return alone();
            }
        }
        TaskbarButtons::Combine => {}
    }
    let mut groups: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
    for (i, a) in apps.iter().enumerate() {
        groups.entry(a.as_str()).or_default().push(i);
    }
    let mut emitted: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut buttons = Vec::new();
    for (i, a) in apps.iter().enumerate() {
        let g = &groups[a.as_str()];
        if g.len() >= 2 {
            if emitted.insert(a.as_str()) {
                buttons.push(g.clone());
            }
        } else {
            buttons.push(vec![i]);
        }
    }
    buttons
}

/// A dialog with a task button of its own, as [`lay_slots`] places it: its id and [`Place`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialogTask {
    pub id: u64,
    pub place: Place,
}

/// Where a task button sits in the row: after `anchor` pinned slots (all when past the count), then by
/// `seq` among the same anchor. A new one takes [`Place::end`]; a drag reassigns places. Session only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub anchor: usize,
    pub seq: u64,
}

impl Place {
    pub const fn end(seq: u64) -> Place {
        Place {
            anchor: usize::MAX,
            seq,
        }
    }
}

/// The next sequence number; windows and dialogs take one when made and the task row orders by it.
/// A window also takes one for each map (`Window::map_seq`).
pub fn next_seq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A slot of the task row: the windows behind its button (none for an idle pin or a dialog; window
/// indices while laid out, ids on the bar), its pinned item (index into the Quick Launch list), the
/// app id an unpinned button groups its run by (`group` mode only) and its dialog (by id).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slot<W = usize> {
    pub windows: Vec<W>,
    pub pin: Option<usize>,
    pub run: Option<String>,
    pub dialog: Option<u64>,
}

/// The pinned item among `pins` that a window of `app_id` belongs to. Each rule is tried against every
/// pin before the next, case-insensitively:
/// 1. `desktop_id`, the window's `.desktop` file id, is the pin's file name;
/// 2. the pin's `StartupWMClass` is the app id;
/// 3. the pin's file name without `.desktop` is the app id.
pub fn pin_for(pins: &[QuickItem], app_id: &str, desktop_id: Option<&str>) -> Option<usize> {
    let app_id = reprisefs::apps::AppId::new(app_id)?;
    let by_file = || {
        let id = desktop_id?;
        pins.iter().position(|p| p.file.eq_ignore_ascii_case(id))
    };
    let by_class = || {
        pins.iter().position(|p| {
            p.app
                .as_ref()
                .and_then(|a| a.startup_wm_class.as_deref())
                .is_some_and(|c| app_id.is_like(c))
        })
    };
    let by_stem = || {
        pins.iter().position(|p| {
            reprisefs::apps::DesktopId::from_file_name(&p.file)
                .is_some_and(|f| app_id.is_like(f.stem()))
        })
    };
    by_file().or_else(by_class).or_else(by_stem)
}

/// The pinned action a window of `app_id` (its `.desktop` file `desktop_id`) belongs to when
/// [`pin_for`] finds no pin: the first whose program, `runs[i]` (`spawn::command_app` of
/// [`crate::config::Action::program_command`]), is the window's app id or its desktop file's.
pub fn action_pin_for(
    runs: &[Option<reprisefs::apps::AppId>],
    app_id: &str,
    desktop_id: Option<&str>,
) -> Option<usize> {
    let file = desktop_id.and_then(reprisefs::apps::DesktopId::from_file_name);
    let file = file.map(|f| f.app_id());
    runs.iter().position(|r| {
        r.as_ref().is_some_and(|r| {
            !app_id.is_empty()
                && (r.is_like(app_id) || file.as_ref().is_some_and(|f| r.is_like(f.as_str())))
        })
    })
}

/// The `runs` of [`action_pin_for`], kept while the pins' commands stay the same and until
/// [`PinApps::clear`] (a new app index).
#[derive(Debug, Default)]
pub struct PinApps {
    commands: Option<Vec<Option<String>>>,
    apps: Vec<Option<reprisefs::apps::AppId>>,
}

impl PinApps {
    /// The app each of `commands` starts, by `resolve` when they differ from the last call's.
    pub fn of<'a>(
        &mut self,
        commands: impl Iterator<Item = Option<&'a str>> + Clone,
        resolve: impl Fn(&str) -> Option<reprisefs::apps::AppId>,
    ) -> &[Option<reprisefs::apps::AppId>] {
        let mut now = commands.clone();
        let kept = self.commands.as_ref().is_some_and(|k| {
            k.iter()
                .all(|c| now.next().is_some_and(|n| n == c.as_deref()))
                && now.next().is_none()
        });
        if !kept {
            self.apps = commands.clone().map(|c| c.and_then(&resolve)).collect();
            self.commands = Some(commands.map(|c| c.map(String::from)).collect());
        }
        &self.apps
    }

    pub fn clear(&mut self) {
        self.commands = None;
    }
}

/// Which of `screens` shows the task button of a window framed `r` under per-monitor buttons: the
/// one holding its centre, else the nearest. None without a screen.
pub fn screen_of(screens: &[Rect], r: Rect) -> Option<usize> {
    let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
    let off =
        |at: i32, from: i32, len: i32| i64::from((from - at).max(at - (from + len - 1)).max(0));
    (screens.iter().enumerate())
        .filter(|(_, s)| s.width > 0 && s.height > 0)
        .min_by_key(|(_, s)| off(cx, s.x, s.width).pow(2) + off(cy, s.y, s.height).pow(2))
        .map(|(i, _)| i)
}

/// The places `group` mode orders the windows keyed `apps` by: each takes its app's earliest place, so
/// an app's buttons sit together. A window with no app id keeps its own.
pub fn app_places(apps: &[String], places: &[Place]) -> Vec<Place> {
    let mut first: std::collections::HashMap<&str, Place> = std::collections::HashMap::new();
    for (a, &p) in apps.iter().zip(places) {
        if !a.is_empty() {
            let f = first.entry(a.as_str()).or_insert(p);
            if p.seq < f.seq {
                *f = p;
            }
        }
    }
    apps.iter()
        .zip(places)
        .map(|(a, &p)| first.get(a.as_str()).copied().unwrap_or(p))
        .collect()
}

/// Merge the planned buttons (`plan`, window indices per button) and `dialogs` with `pins` into the
/// task row. A pin's slot holds the buttons with a window that belongs to it (`pin_of[w]`), or one
/// empty slot. Every other button and dialog goes by its place (`places[w]`; a group by its earliest window):
/// after `anchor` pins, then by `seq`.
pub fn merge_row(
    plan: Vec<Vec<usize>>,
    pins: usize,
    pin_of: &[Option<usize>],
    places: &[Place],
    dialogs: &[DialogTask],
) -> Vec<Slot> {
    let pin_of_button = |b: &[usize]| b.iter().find_map(|&w| pin_of.get(w).copied().flatten());
    let place_of = |b: &[usize]| {
        b.iter()
            .filter_map(|&w| places.get(w).copied())
            .min_by_key(|p| p.seq)
            .unwrap_or(Place::end(u64::MAX))
    };
    let mut by_pin: Vec<Vec<Vec<usize>>> = vec![Vec::new(); pins];
    let mut rest: Vec<(Place, Slot)> = Vec::new();
    for b in plan {
        match pin_of_button(&b).filter(|&k| k < pins) {
            Some(k) => by_pin[k].push(b),
            None => rest.push((
                place_of(&b),
                Slot {
                    windows: b,
                    ..Slot::default()
                },
            )),
        }
    }
    rest.extend(dialogs.iter().map(|d| {
        (
            d.place,
            Slot {
                dialog: Some(d.id),
                ..Slot::default()
            },
        )
    }));
    rest.sort_by_key(|(p, _)| (p.anchor.min(pins), p.seq));
    let mut rest = rest.into_iter().peekable();
    let mut slots = Vec::new();
    for (k, buttons) in by_pin.into_iter().enumerate() {
        while let Some((_, s)) = rest.next_if(|(p, _)| p.anchor.min(pins) <= k) {
            slots.push(s);
        }
        if buttons.is_empty() {
            slots.push(Slot {
                pin: Some(k),
                ..Slot::default()
            });
        }
        slots.extend(buttons.into_iter().map(|windows| Slot {
            windows,
            pin: Some(k),
            ..Slot::default()
        }));
    }
    slots.extend(rest.map(|(_, s)| s));
    slots
}

/// Group the windows keyed `apps` into buttons as `mode` asks and lay them into `layout`'s task row
/// with `pins` and a button per `dialogs` id; `layout` was computed in `m` and `shape`. Windows are
/// grouped (`plan_buttons`) in the room the idle pins and dialogs leave, then merged (`merge_row`);
/// `pin_of[w]` is window `w`'s pin and `places[w]` its place. `never` stops shrinking at [`group_below`]
/// and puts the rest behind the » cell (`group` too, ordering by [`app_places`]); `combine` lays icon-only buttons,
/// an idle pin being an icon slot (stack of 0). A dialog's button never groups. When the row ends in a
/// » cell and the slot `active` picks waits behind it, it swaps places with the last button shown
/// ([`Shown`]), so the active window's button stays on the bar. Returns the slots as shown, and the
/// mapping back to their stored order.
#[allow(clippy::too_many_arguments)]
pub fn lay_slots(
    layout: &mut TaskbarLayout,
    m: &reprisekit::theme::Metrics,
    shape: &TaskbarShape,
    apps: &[String],
    places: &[Place],
    pin_of: &[Option<usize>],
    pins: usize,
    dialogs: &[DialogTask],
    mode: TaskbarButtons,
    active: impl Fn(&Slot) -> bool,
) -> (Vec<Slot>, Shown) {
    let running: std::collections::HashSet<usize> = pin_of.iter().flatten().copied().collect();
    let idle = (0..pins).filter(|k| !running.contains(k)).count() as i32;
    let (_, icon_pitch) = layout.icon_step(shape);
    // Each dialog's button takes a least button and its gap off the room, so windows group just when the
    // row would go under the least a button takes: `group_below` wide along the bottom or top, a full
    // button's height up a side (an icon-only column uses the icon buttons' gap).
    let gap = if layout.edge.is_side() {
        layout.column_gap(shape, task_row(mode, shape))
    } else {
        shape.labelled.gap
    };
    let least = layout.least_button(group_below(shape));
    // A bar of rows lays its buttons in every row, as one row that long would.
    let rows = layout.rows();
    let avail = (layout.tasks_limit() - layout.tasks_x()) * rows + gap * (rows - 1)
        - idle * icon_pitch
        - dialogs.len() as i32 * (least + gap);
    let mut plan = plan_buttons(apps, avail, least, gap, mode);
    let grouped;
    let places = if mode == TaskbarButtons::Group {
        plan.sort_by_key(|b| places.get(b[0]).map_or(u64::MAX, |p| p.seq));
        grouped = app_places(apps, places);
        &grouped
    } else {
        places
    };
    let slots = merge_row(plan, pins, pin_of, places, dialogs);
    let stacks = |slots: &[Slot]| -> Vec<u8> {
        (slots.iter())
            .map(|s| match s.dialog {
                Some(_) => 1,
                None => s.windows.len().min(u8::MAX as usize) as u8,
            })
            .collect()
    };
    layout.lay_tasks(m, shape, &stacks(&slots), task_row(mode, shape));
    let shown = layout.tasks.len();
    let Some(a) = slots.iter().position(&active).filter(|&a| a >= shown) else {
        return (slots, Shown::default());
    };
    // The active slot may be wider than the one it swaps with (an idle pin's icon), and push itself
    // behind the » again: then it tries the place before.
    for t in (0..shown).rev() {
        let swap = Shown::swap(t, a);
        let row = swap.order(&slots);
        layout.lay_tasks(m, shape, &stacks(&row), task_row(mode, shape));
        if t < layout.tasks.len() {
            return (row, swap);
        }
    }
    layout.lay_tasks(m, shape, &stacks(&slots), task_row(mode, shape));
    (slots, Shown::default())
}

/// Overflow's display mapping of a task row: which stored slot each place shows. The stored order
/// (pins, anchors, seqs) never follows it, so a drag or a new active window starts from the row as
/// stored. A swap of two places, so its own inverse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown(Option<(usize, usize)>);

impl Shown {
    pub fn swap(a: usize, b: usize) -> Shown {
        Shown((a != b).then_some((a, b)))
    }

    /// The stored slot place `i` shows, or the place stored slot `i` is shown in.
    pub fn slot(self, i: usize) -> usize {
        match self.0 {
            Some((a, b)) if i == a => b,
            Some((a, b)) if i == b => a,
            _ => i,
        }
    }

    /// `row` in the other order: stored to shown, or shown to stored.
    pub fn order<T: Clone>(self, row: &[T]) -> Vec<T> {
        let mut row = row.to_vec();
        if let Some((a, b)) = self.0 {
            row.swap(a, b);
        }
        row
    }
}

/// A dialog's task button: title by `icon`, or the fallback glyph without one (none in an
/// `icons_only` row), pushed in while `active`.
pub fn dialog_entry(
    title: &str,
    active: bool,
    icon: Option<std::sync::Arc<reprisekit::raster::Canvas>>,
) -> TaskEntry {
    TaskEntry {
        title: title.to_string(),
        active,
        attention: reprisekit::taskbar::Attention::None,
        icon,
        glow: None,
        keep: 0,
    }
}

/// The units a drag moves along the task row, as slot index ranges: a pinned app's buttons, an
/// unpinned run with the same [`Slot::run`], or a lone button.
pub fn row_units<W>(slots: &[Slot<W>]) -> Vec<std::ops::Range<usize>> {
    let mut units: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, s) in slots.iter().enumerate() {
        match units.last_mut() {
            Some(u) if s.pin.is_some() && slots[u.start].pin == s.pin => u.end = i + 1,
            Some(u)
                if s.pin.is_none()
                    && slots[u.start].pin.is_none()
                    && s.run.is_some()
                    && slots[u.start].run == s.run =>
            {
                u.end = i + 1
            }
            _ => units.push(i..i + 1),
        }
    }
    units
}

/// The gap among [`row_units`] that button `from`, dragged to `at` (along, across) on the task
/// rows, drops its unit into (counted as `move_button` does); `tasks` in along/across form
/// (`TaskbarLayout::along_rects`), laid in `rows`. A unit passes a neighbour in the pointer's row
/// once the pointer, offset by the grab, crosses the neighbour's centre, and follows every unit
/// of the rows before it. In place is the unit's own index.
pub fn row_drop_slot<W>(
    tasks: &[Rect],
    rows: TaskRows,
    slots: &[Slot<W>],
    from: usize,
    at: (i32, i32),
) -> usize {
    let units = row_units(slots);
    let rects = unit_rects(tasks, rows, &units);
    let (along, across) = at;
    let gap = |rects: &[Rect], along: i32| rows.gap(rects, along, across);
    let (Some(d), Some(grabbed)) = (
        units.iter().position(|u| u.contains(&from)),
        tasks.get(from),
    ) else {
        return gap(&rects, along);
    };
    // A unit wrapped across a row break is measured by its part in the grabbed button's row.
    let row = rows.row_at(grabbed.y);
    let unit = (tasks[units[d].start..units[d].end.min(tasks.len())].iter())
        .filter(|r| rows.row_at(r.y) == row)
        .fold(*grabbed, |a, r| a.union(r));
    let before = gap(&rects[..d], along - (grabbed.x - unit.x));
    if before < d {
        return before;
    }
    match gap(&rects[d + 1..], along + (unit.right() - grabbed.right())) {
        0 => d,
        after => d + 1 + after,
    }
}

/// The span each of `units` takes among `tasks` in the row of its first button, for the units
/// laid out (the rows may leave some out).
fn unit_rects(tasks: &[Rect], rows: TaskRows, units: &[std::ops::Range<usize>]) -> Vec<Rect> {
    let span = |u: &std::ops::Range<usize>| {
        let first = *tasks.get(u.start)?;
        let row = rows.row_at(first.y);
        Some(
            (tasks[u.start..u.end.min(tasks.len())].iter())
                .filter(|r| rows.row_at(r.y) == row)
                .fold(first, |a, r| a.union(r)),
        )
    };
    units.iter().filter_map(span).collect()
}

/// The gap among [`row_units`] that a launcher dropped at `at` (along, across) on the task rows
/// pins into: after every unit of the rows before the pointer's, then before a unit in its row
/// while `at` is short of its centre, after it from there on. `tasks` in along/across form.
pub fn pin_drop_gap<W>(tasks: &[Rect], rows: TaskRows, slots: &[Slot<W>], at: (i32, i32)) -> usize {
    rows.gap(&unit_rects(tasks, rows, &row_units(slots)), at.0, at.1)
}

/// The row once `n` new pins go into `gap` among its [`row_units`]: the Quick Launch index the
/// first takes, and each unpinned unit's buttons with the pins then before it, anchored as
/// [`reorder_row`] anchors them.
pub fn insert_pins<W>(
    slots: &[Slot<W>],
    gap: usize,
    n: usize,
) -> (usize, Vec<(std::ops::Range<usize>, usize)>) {
    let units = row_units(slots);
    let gap = gap.min(units.len());
    let pinned = |u: &&std::ops::Range<usize>| slots[u.start].pin.is_some();
    let at = units[..gap].iter().filter(pinned).count();
    let pin_count = units.iter().filter(pinned).count();
    let mut before = 0;
    let mut anchors = Vec::new();
    for (i, u) in units.into_iter().enumerate() {
        if i == gap {
            before += n;
        }
        match slots[u.start].pin {
            Some(_) => before += 1,
            None => anchors.push((u, before)),
        }
    }
    let total = pin_count + n;
    for (_, a) in anchors.iter_mut().filter(|(_, a)| *a == total) {
        *a = usize::MAX;
    }
    (at, anchors)
}

/// A reordered row: the pins' old indices in new order, and each unpinned unit's buttons with their new anchor.
pub type RowOrder = (Vec<usize>, Vec<(std::ops::Range<usize>, usize)>);

/// The row after the unit holding button `from` moves to gap `slot`: pins in new order (old indices),
/// and each unpinned unit's first button with the pins now before it. A unit after the last pin anchors
/// at `usize::MAX`, so a pin added later still joins the others before it. None when nothing changes.
pub fn reorder_row<W>(slots: &[Slot<W>], from: usize, slot: usize) -> Option<RowOrder> {
    let mut units = row_units(slots);
    let at = units.iter().position(|u| u.contains(&from))?;
    if !move_button(&mut units, at, slot) {
        return None;
    }
    let (mut order, mut anchors) = (Vec::new(), Vec::new());
    for u in units {
        match slots[u.start].pin {
            Some(k) => order.push(k),
            None => anchors.push((u, order.len())),
        }
    }
    for (_, a) in anchors.iter_mut().filter(|(_, a)| *a == order.len()) {
        *a = usize::MAX;
    }
    Some((order, anchors))
}

/// The gap among the stored row's [`row_units`] that gap `gap` among the units of `slots`, a row
/// shown through `shown`, stands for: before the stored unit holding the stored slot at the shown
/// unit's first place. By place, so the gap before the swapped-in active button stays in view.
/// When the swap split a unit there (a pinned app's buttons, the first shown before the active
/// one), the gap is after that unit instead, next to its shown part.
fn stored_gap<W: Clone>(slots: &[Slot<W>], shown: Shown, gap: usize) -> usize {
    let stored = row_units(&shown.order(slots));
    let Some(s) = row_units(slots).get(gap).map(|u| u.start) else {
        return stored.len();
    };
    let Some(i) = stored.iter().position(|u| u.contains(&s)) else {
        return stored.len();
    };
    match shown.slot(s) > s && stored[i].start < s {
        true => i + 1,
        false => i,
    }
}

/// [`reorder_row`] for button `from` of `slots`, a row shown through `shown`, dropped into gap
/// `slot` among its units: the stored row is reordered, so the overflow's swap stays out of the
/// pins' order and the anchors. Unit ranges index the stored row.
pub fn reorder_shown<W: Clone>(
    slots: &[Slot<W>],
    shown: Shown,
    from: usize,
    slot: usize,
) -> Option<RowOrder> {
    let d = row_units(slots).iter().position(|u| u.contains(&from))?;
    if slot == d || slot == d + 1 {
        return None;
    }
    let gap = stored_gap(slots, shown, slot);
    reorder_row(&shown.order(slots), shown.slot(from), gap)
}

/// [`insert_pins`] for gap `gap` among the units of `slots`, a row shown through `shown`. Unit
/// ranges index the stored row.
pub fn insert_shown<W: Clone>(
    slots: &[Slot<W>],
    shown: Shown,
    gap: usize,
    n: usize,
) -> (usize, Vec<(std::ops::Range<usize>, usize)>) {
    insert_pins(&shown.order(slots), stored_gap(slots, shown, gap), n)
}

/// The buttons a new layout moved: each key in both `old` and `new` (key and x, in row order) whose x
/// changed, with old and new x, in `new`'s order.
pub fn moved_buttons<K: PartialEq + Copy>(
    old: &[(K, i32)],
    new: &[(K, i32)],
) -> Vec<(K, i32, i32)> {
    new.iter()
        .filter_map(|&(k, to)| {
            let &(_, from) = old.iter().find(|(o, _)| *o == k)?;
            (from != to).then_some((k, from, to))
        })
        .collect()
}

/// How a task row laid out again moved its buttons ([`row_change`]).
#[derive(Debug, PartialEq, Eq)]
pub struct RowChange<W> {
    /// Each button that stays on its row: its old key, new key, old x and new x along the bar.
    pub slides: Vec<(TaskKey<W>, TaskKey<W>, i32, i32)>,
    /// Each button that stays but changed rows, by its old key.
    pub wrapped: Vec<TaskKey<W>>,
    /// The new buttons.
    pub added: Vec<TaskKey<W>>,
    /// The old buttons gone, by their old index.
    pub removed: Vec<usize>,
}

/// What laying out the shown `old` slots (at `old_rects`, along/across form) again as `new` (at
/// `new_rects`) did to the row. None when no button came or went and no slot changed its windows (a
/// reorder), or when a button that stays changed its width without turning between an idle pin and
/// a running one or changing its window count (the row shrank or grew to fit). A new button comes from the old one with its key,
/// else one sharing a window, else its pin's while either is idle; an old button is the source of
/// one new button at most, and the rest are gone.
pub fn row_change<W: PartialEq + Copy>(
    (old, old_rects): (&[Slot<W>], &[Rect]),
    (new, new_rects): (&[Slot<W>], &[Rect]),
) -> Option<RowChange<W>> {
    let old_keys: Vec<Option<TaskKey<W>>> = (0..old_rects.len().min(old.len()))
        .map(|i| task_key(old, i))
        .collect();
    let mut taken = vec![false; old_keys.len()];
    let mut pairs = Vec::new();
    let mut added = Vec::new();
    for (j, s) in new.iter().enumerate().take(new_rects.len()) {
        let Some(key) = task_key(new, j) else {
            continue;
        };
        let free = |f: &dyn Fn(usize) -> bool| (0..taken.len()).find(|&i| !taken[i] && f(i));
        let shares = |i: usize| old[i].windows.iter().any(|w| s.windows.contains(w));
        let idle_pin = |i: usize| {
            s.pin.is_some()
                && old[i].pin == s.pin
                && (old[i].windows.is_empty() || s.windows.is_empty())
        };
        match free(&|i| old_keys[i] == Some(key))
            .or_else(|| free(&shares))
            .or_else(|| free(&idle_pin))
        {
            Some(i) => {
                taken[i] = true;
                pairs.push((i, j, key));
            }
            None => added.push(key),
        }
    }
    let removed: Vec<usize> = (0..taken.len()).filter(|&i| !taken[i]).collect();
    let reshaped = pairs.iter().any(|&(i, j, _)| old[i] != new[j]);
    if added.is_empty() && removed.is_empty() && !reshaped {
        return None;
    }
    let idle = |s: &Slot<W>| s.pin.is_some() && s.windows.is_empty();
    let refit = pairs.iter().any(|&(i, j, _)| {
        idle(&old[i]) == idle(&new[j])
            && old[i].windows.len() == new[j].windows.len()
            && old_rects[i].width != new_rects[j].width
    });
    if refit {
        return None;
    }
    let mut slides = Vec::new();
    let mut wrapped = Vec::new();
    for (i, j, key) in pairs {
        let Some(was) = old_keys[i] else { continue };
        let (a, b) = (old_rects[i], new_rects[j]);
        if a.y == b.y {
            slides.push((was, key, a.x, b.x));
        } else {
            wrapped.push(was);
        }
    }
    Some(RowChange {
        slides,
        wrapped,
        added,
        removed,
    })
}

/// `key` after a reorder put the pins in `order` (old indices in new order): a pin is named by its new
/// place, None if absent from `order`; other keys stay.
pub fn pin_renamed<W>(key: TaskKey<W>, order: &[usize]) -> Option<TaskKey<W>> {
    match key {
        TaskKey::Pin(k) => order.iter().position(|&o| o == k).map(TaskKey::Pin),
        other => Some(other),
    }
}

/// A bar's pin-keyed state after a reorder (see [`pin_renamed`]): `hot`, `float` and `slides` keep
/// naming the same pins; a pin gone from `order` drops out.
pub fn pins_renamed<W: Copy, S>(
    hot: &mut Option<TaskKey<W>>,
    float: &mut Option<(TaskKey<W>, S)>,
    slides: &mut Vec<(TaskKey<W>, S)>,
    order: &[usize],
) {
    *hot = hot.and_then(|k| pin_renamed(k, order));
    *float = float
        .take()
        .and_then(|(k, s)| Some((pin_renamed(k, order)?, s)));
    *slides = std::mem::take(slides)
        .into_iter()
        .filter_map(|(k, s)| Some((pin_renamed(k, order)?, s)))
        .collect();
}

/// How far along the bar dragged task button `i` of `tasks` (along/across form) is drawn, with the
/// pointer `pointer` px along it, grabbed `grab` px in: under the pointer, its `unit` inside the row's
/// span. None for a stale `i`.
pub fn float_x(
    tasks: &[Rect],
    unit: std::ops::Range<usize>,
    i: usize,
    pointer: i32,
    grab: i32,
) -> Option<i32> {
    let r = tasks.get(i)?;
    let (head, tail) = (tasks.get(unit.start)?, tasks.get(unit.end - 1)?);
    let (first, last) = (tasks.first()?, tasks.last()?);
    let min = first.x + (r.x - head.x);
    let max = (last.right() - (tail.right() - r.x)).max(min);
    Some((pointer - grab).clamp(min, max))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressTiming {
    OnPress,
    OnRelease,
}

/// A task button acts on the release over it, except that with `pinned` off a `group`'s button
/// opens its window list on the press, as a menu button does.
pub fn press_timing(pinned: bool, group: bool) -> PressTiming {
    if group && !pinned {
        PressTiming::OnPress
    } else {
        PressTiming::OnRelease
    }
}

/// Whether a held task button is a drag along the row: with `pinned` on, already one, or the
/// pointer `moved` past the drag distance. The lock does not stop it.
pub fn press_drags(pinned: bool, dragging: bool, moved: bool) -> bool {
    pinned && (dragging || moved)
}

/// What a pointer move inside the lit task button, or a tick of its spot's fade, does, for a look
/// whose glow follows the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotStep {
    /// The bar shows this x and a whole spot already, or the hot button changed and its redraw
    /// shows it.
    Nothing,
    Arm,
    Wait,
}

/// The step for the pointer's x inside lit button `now`, with the bar last drawn at `drawn`, its
/// spot drawn part-faded or not (`fading`), and the tick `armed` or not. The bar redraws at most
/// once a tick.
pub fn spot_due(drawn: Option<i32>, now: Option<i32>, fading: bool, armed: bool) -> SpotStep {
    let moved = matches!((drawn, now), (Some(d), Some(n)) if d != n);
    match (moved || fading, armed) {
        (false, _) => SpotStep::Nothing,
        (true, true) => SpotStep::Wait,
        (true, false) => SpotStep::Arm,
    }
}

/// The hot task button's spot fade once the hot button goes from `was` to `hot`: a button entered
/// fades its spot in from dark over `ms`, the same button keeps its fade, and none settles it.
pub fn spot_fade<K: PartialEq>(
    fade: Tween,
    was: Option<K>,
    hot: Option<K>,
    now: Instant,
    ms: u32,
) -> Tween {
    match hot {
        None => Tween::default(),
        Some(_) if hot == was => fade,
        Some(_) => Tween::new(0.0, 1.0, now, ms, Ease::Out),
    }
}

/// Which task button a press holds, kept across a new row layout so the release finds the same button:
/// a dialog's id, a pinned slot's pin, else the button's first window. A pinned app with a button per
/// window keys each by its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKey<W> {
    Window(W),
    Pin(usize),
    Dialog(u64),
}

/// The key of task button `i` among `slots`. None for a stale index.
pub fn task_key<W: Copy>(slots: &[Slot<W>], i: usize) -> Option<TaskKey<W>> {
    let s = slots.get(i)?;
    if let Some(id) = s.dialog {
        return Some(TaskKey::Dialog(id));
    }
    match s.pin {
        Some(k) if slots.iter().filter(|o| o.pin == s.pin).count() == 1 => Some(TaskKey::Pin(k)),
        _ => (s.windows.first().map(|&w| TaskKey::Window(w))).or(s.pin.map(TaskKey::Pin)),
    }
}

/// Where button `i` of `old` stands in `new`: the button with its key, else the first sharing a
/// window with it (a group whose first window closed). None once gone.
pub fn follow_task<W: PartialEq + Copy>(
    old: &[Slot<W>],
    i: usize,
    new: &[Slot<W>],
) -> Option<usize> {
    let key = task_key(old, i)?;
    find_task(new, &key).or_else(|| {
        let was = &old[i].windows;
        new.iter()
            .position(|s| s.windows.iter().any(|w| was.contains(w)))
    })
}

/// The task button `key` names in the row as laid out now; None once gone.
pub fn find_task<W: PartialEq>(slots: &[Slot<W>], key: &TaskKey<W>) -> Option<usize> {
    match key {
        TaskKey::Window(w) => slots.iter().position(|s| s.windows.contains(w)),
        TaskKey::Pin(k) => slots.iter().position(|s| s.pin == Some(*k)),
        TaskKey::Dialog(id) => slots.iter().position(|s| s.dialog == Some(*id)),
    }
}

fn task_row(mode: TaskbarButtons, shape: &TaskbarShape) -> TaskRow {
    match mode {
        TaskbarButtons::WhenFull => TaskRow::Shared,
        TaskbarButtons::Never | TaskbarButtons::Group => TaskRow::AtLeast(group_below(shape)),
        TaskbarButtons::Combine => TaskRow::Icons,
    }
}

/// The cursor over and while dragging the inner edge of a bar on `edge`.
pub fn size_cursor(edge: reprisekit::taskbar::Edge) -> &'static str {
    if edge.is_side() {
        "ew-resize"
    } else {
        "ns-resize"
    }
}

pub fn grip_cursor(edge: reprisekit::taskbar::Edge) -> &'static str {
    if edge.is_side() {
        "ns-resize"
    } else {
        "ew-resize"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JumpRow {
    Recent(std::path::PathBuf),
    /// Run the app's desktop action `k`, indexing [`jump_tasks`].
    Task(usize),
    /// Bring up window `k`, indexing the `titles` `jump_list` was given.
    Window(usize),
    Launch,
    Pin,
    Unpin,
    /// Opens `winmenu::move_to_menu`, does nothing itself.
    MoveToMenu,
    MoveTo(usize),
    Close,
}

pub const JUMP_RECENT: usize = 10;
pub const JUMP_TASKS: usize = 8;

/// The desktop actions a jump list for `entry` lists as its tasks: the first [`JUMP_TASKS`].
pub fn jump_tasks(entry: &reprisefs::apps::AppEntry) -> &[reprisefs::apps::DesktopAction] {
    &entry.actions[..entry.actions.len().min(JUMP_TASKS)]
}

/// A jump list section: its title and, per row, the label and what the row does.
#[derive(Clone, Debug, PartialEq)]
pub struct JumpSection {
    pub title: String,
    pub rows: Vec<(String, JumpRow)>,
}

/// A program's jump list sections, the Start panel's and a task button's: Pinned with the first
/// `pinned` of its `files` ([`crate::jumppins::jump_files`]), Recent with the rest, then Tasks
/// with its desktop `tasks` ([`jump_tasks`]).
pub fn jump_sections(
    files: &[std::path::PathBuf],
    pinned: usize,
    tasks: &[reprisefs::apps::DesktopAction],
) -> [JumpSection; 3] {
    let file = |p: &std::path::PathBuf| {
        let name = p
            .file_name()
            .map_or_else(|| p.to_string_lossy(), |n| n.to_string_lossy());
        (name.into_owned(), JumpRow::Recent(p.clone()))
    };
    let (pins, recent) = files.split_at(pinned.min(files.len()));
    [
        JumpSection {
            title: tr!("bar-jump-pinned"),
            rows: pins.iter().map(file).collect(),
        },
        JumpSection {
            title: tr!("bar-jump-recent"),
            rows: recent.iter().map(file).collect(),
        },
        JumpSection {
            title: tr!("bar-jump-tasks"),
            rows: (tasks.iter().enumerate())
                .map(|(k, t)| (t.name.clone(), JumpRow::Task(k)))
                .collect(),
        },
    ]
}

/// The icon jump row `row` of program `app` wears: a recent file its type's, a task its own or
/// else the program's, the program's own row the program's.
pub fn jump_icon<'a>(app: Option<&'a reprisefs::apps::AppEntry>, row: &JumpRow) -> Option<&'a str> {
    let own = app.and_then(|a| a.icon.as_deref());
    match row {
        JumpRow::Recent(p) => Some(reprisefs::icons::drawn_icon_for_file(p)),
        JumpRow::Task(k) => app
            .and_then(|a| jump_tasks(a).get(*k)?.icon.as_deref())
            .or(own),
        JumpRow::Launch => own,
        _ => None,
    }
}

/// A task button's jump list: each of `sections` with rows under its heading, then a separator,
/// a group's window `titles` and a separator (a single window gets no row), the app's `name`
/// (new instance), Pin/Unpin this program (greyed when `can_pin` is false: no `.desktop` file), and
/// for a running app Move to desktop (a submenu with more than one of `desktops`) and Close window
/// or Close all windows. Returns the rows and, parallel to them, what each does (None at a heading
/// or separator).
pub fn jump_list(
    sections: &[JumpSection],
    name: &str,
    pinned: bool,
    can_pin: bool,
    titles: &[String],
    desktops: usize,
) -> (Vec<MenuItem>, Vec<Option<JumpRow>>) {
    let mut items = Vec::new();
    let mut rows = Vec::new();
    let listed = sections.iter().filter(|s| !s.rows.is_empty());
    for section in listed.clone() {
        items.push(MenuItem::heading(section.title.clone()));
        rows.push(None);
        for (label, row) in &section.rows {
            items.push(MenuItem::entry(label.clone()));
            rows.push(Some(row.clone()));
        }
    }
    if listed.count() > 0 {
        items.push(MenuItem::Separator);
        rows.push(None);
    }
    if titles.len() > 1 {
        for (k, t) in titles.iter().enumerate() {
            items.push(MenuItem::entry(t.clone()));
            rows.push(Some(JumpRow::Window(k)));
        }
        items.push(MenuItem::Separator);
        rows.push(None);
    }
    items.push(MenuItem::entry(name.to_string()));
    rows.push(Some(JumpRow::Launch));
    if pinned {
        items.push(MenuItem::entry(tr!("bar-jump-unpin")));
        rows.push(Some(JumpRow::Unpin));
    } else {
        items.push(MenuItem::entry(tr!("bar-jump-pin")).enabled(can_pin));
        rows.push(Some(JumpRow::Pin));
    }
    if !titles.is_empty() && desktops > 1 {
        items.push(MenuItem::entry(tr!("bar-move-to-desktop")).submenu(true));
        rows.push(Some(JumpRow::MoveToMenu));
    }
    if !titles.is_empty() {
        let label = if titles.len() == 1 {
            tr!("bar-jump-close-window")
        } else {
            tr!("bar-jump-close-all-windows")
        };
        items.push(MenuItem::entry(label));
        rows.push(Some(JumpRow::Close));
    }
    (items, rows)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowListRow {
    /// Bring up window `k`, indexing the `titles` `window_list` was given.
    Window(usize),
    Minimize,
    /// Opens `winmenu::move_to_menu`, does nothing itself.
    MoveToMenu,
    MoveTo(usize),
    Close,
    /// Opens the program's recent files (`State::recent_menu`), does nothing itself.
    RecentMenu,
}

impl WindowListRow {
    pub fn opens_submenu(self) -> bool {
        matches!(self, Self::MoveToMenu | Self::RecentMenu)
    }
}

/// A grouped task button's window list: the windows' `titles`, then below a separator Recent Files
/// (a submenu, when the program has `recent` files), Minimize Group, Move to Desktop (a submenu with
/// more than one of `desktops`) and Close Group. Returns the rows and, parallel to them, what each
/// does (None at the separator).
pub fn window_list(
    titles: &[String],
    desktops: usize,
    recent: bool,
) -> (Vec<MenuItem>, Vec<Option<WindowListRow>>) {
    let mut items: Vec<MenuItem> = titles.iter().map(|t| MenuItem::entry(t.clone())).collect();
    let mut rows: Vec<_> = (0..titles.len())
        .map(|k| Some(WindowListRow::Window(k)))
        .collect();
    items.push(MenuItem::Separator);
    rows.push(None);
    if recent {
        items.push(MenuItem::item(&crate::winmenu::recent_files()).submenu(true));
        rows.push(Some(WindowListRow::RecentMenu));
    }
    items.push(MenuItem::entry(tr!("bar-group-minimize")));
    rows.push(Some(WindowListRow::Minimize));
    if desktops > 1 {
        let label = tr!("start-win-move-to-desktop");
        items.push(MenuItem::item(&label).submenu(true));
        rows.push(Some(WindowListRow::MoveToMenu));
    }
    items.push(MenuItem::entry(tr!("bar-group-close")));
    rows.push(Some(WindowListRow::Close));
    (items, rows)
}

/// The window a left click on a grouped button brings up with `[taskbar] pinned` on: the group's most
/// recently focused (`recency` runs oldest first, as `Server::focus_order` keeps it), or, if one is
/// `focused`, the next after it in `windows`, so repeated clicks cycle. None for an empty group.
pub fn group_click_pick<T: Copy + PartialEq>(
    windows: &[T],
    recency: &[T],
    focused: Option<T>,
) -> Option<T> {
    if let Some(i) = focused.and_then(|f| windows.iter().position(|&w| w == f)) {
        return Some(windows[(i + 1) % windows.len()]);
    }
    recency
        .iter()
        .rev()
        .copied()
        .find(|w| windows.contains(w))
        .or_else(|| windows.first().copied())
}

/// What a lone window's task button reads: its title, else its app's [`group_name`], marked
/// while the window is hung ([`crate::window::Window::mark_hung`]).
pub fn task_title(index: &[reprisefs::apps::AppEntry], win: &crate::window::Window) -> String {
    let title = win.title();
    win.mark_hung(match title.trim().is_empty() {
        true => group_name(index, &win.entry_app(index)),
        false => title,
    })
}

/// The app a group of `windows`, all of one class, is named after and looked up by: the entry they
/// share ([`crate::window::Window::entry_app`]), else the class, as for two sandboxed games of one
/// engine.
pub fn group_app<'a>(
    index: &[reprisefs::apps::AppEntry],
    mut windows: impl Iterator<Item = &'a crate::window::Window>,
) -> String {
    let Some(first) = windows.next() else {
        return String::new();
    };
    let app = first.entry_app(index);
    match windows.all(|w| w.entry_app(index) == app) {
        true => app,
        false => first.app_id(),
    }
}

/// A label for a group of `app_id`'s windows: the Name of its desktop entry in `index`, else the
/// id's last dotted segment (`org.gnome.Nautilus` reads `Nautilus`), else `Window`.
pub fn group_name(index: &[reprisefs::apps::AppEntry], app_id: &str) -> String {
    let entry = reprisefs::apps::AppId::new(app_id)
        .and_then(|a| reprisefs::apps::entry_for_app_id(index, &a, |_| true));
    if let Some(e) = entry {
        return e.name.clone();
    }
    let base = app_id.rsplit('.').next().unwrap_or(app_id).trim();
    if base.is_empty() {
        tr!("bar-group-name-fallback")
    } else {
        base.to_string()
    }
}

/// A grouped task button's label for `count` windows of `name`, and how many bytes at its end
/// follow the name: a cut shortens the name and keeps the count ([`TaskEntry::keep`]).
pub fn group_title(name: &str, count: usize) -> (String, usize) {
    let title = tr!("bar-group-title", name = name, count = count.to_string());
    let keep = (title.rfind(name)).map_or(0, |at| title.len() - at - name.len());
    (title, keep)
}

/// Local time as the LC_TIME locale's short time ("3:39 PM" or "15:39"). `main` sets LC_TIME from the environment.
pub fn clock_text() -> String {
    time_text(clock_now())
}

/// Today as the LC_TIME locale's long date ("Thursday, September 10, 2026"): the clock's tip and accessible description.
pub fn date_text() -> String {
    reprisefs::locale::long_date(&reprisefs::locale::localtime(clock_now()))
}

/// The bar's clock lines: [`clock_text`], the LC_TIME weekday ("Sunday") and short date
/// ("09/27/2026").
pub fn bar_clock_lines() -> [String; 3] {
    // One reading for every line, so a redraw at midnight never pairs one day's time with the next day's date.
    let now = clock_now();
    [
        time_text(now),
        local_text(now, c"%A"),
        local_text(now, c"%x"),
    ]
}

#[cfg(test)]
thread_local! {
    /// The instant tests read the clock at: a minute's start, so no minute turns over mid-test
    /// and the clock timer waits a full minute. A test moves it to tick the clock.
    pub static TEST_CLOCK: std::cell::Cell<i64> = const { std::cell::Cell::new(1_789_999_980) };
}

/// Seconds since the epoch that the bar's clock shows; [`TEST_CLOCK`] in tests.
pub fn clock_now() -> i64 {
    #[cfg(test)]
    return TEST_CLOCK.get();
    #[cfg(not(test))]
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn time_text(secs: i64) -> String {
    local_text(secs, time_format())
}

/// `secs` as the LC_TIME locale's short date ("09/27/2026"), as the bar's clock shows it.
pub fn short_date_text(secs: i64) -> String {
    local_text(secs, c"%x")
}

fn time_format() -> &'static std::ffi::CStr {
    if reprisefs::locale::is_12h() {
        c"%l:%M %p"
    } else {
        c"%H:%M"
    }
}

/// The bar's one-line clock at 10:58 and 22:58, the widest times it shows: what a side bar's
/// default width holds.
pub fn widest_times() -> &'static [String; 2] {
    static TIMES: std::sync::OnceLock<[String; 2]> = std::sync::OnceLock::new();
    TIMES.get_or_init(|| {
        [10, 22].map(|hour| {
            let mut tm = reprisefs::locale::localtime(0);
            (tm.tm_hour, tm.tm_min) = (hour, 58);
            reprisefs::locale::strftime(&tm, time_format())
                .trim()
                .to_string()
        })
    })
}

fn local_text(secs: i64, fmt: &std::ffi::CStr) -> String {
    let tm = reprisefs::locale::localtime(secs);
    reprisefs::locale::strftime(&tm, fmt).trim().to_string()
}

#[cfg(test)]
mod tests;
