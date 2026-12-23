//! The taskbar clock's month popup on the scene graph: one
//! `reprisekit::controls::calendar` popup panel on the menu layer, its
//! edge against the taskbar's on the screen side of it: its right edge on
//! the clock's along the bottom or top, its foot level with the clock's
//! beside a side bar. A left click on the clock opens it; a second click
//! there closes it. Its arrows step the month.
//!
//! While open it owns the keyboard and the reader's focus over a window, a
//! dialog or the taskbar (`keyroute::route`, `access::focus_of`), and withholds
//! the seat's keyboard from a focused window as a menu does
//! (`State::follow_client_keyboard`), giving it back as it closes. The arrow keys
//! move a focused day, PageUp and PageDown step the month, Home or
//! a click on the date line goes back to today, and Escape closes it; it
//! swallows every other press. A bind, a global shortcut or the Super tap
//! closes it and then runs, so opening any other panel or flyout from the
//! keyboard closes it, and a press anywhere off it closes it as it closes
//! every popup. Only a screenshot bind leaves it open, for the picture.
//!
//! With evolution-data-server installed and `[taskbar] calendar_events` on, it
//! lists a day's events under the month, today's until a click on a day or
//! the focused day picks another; read off the loop, a late answer dropped,
//! and read again every [`REFRESH`] while the popup stays open. A click on an
//! event opens the calendar program. Otherwise the days are read-only. Today's
//! long date heads the popup; its Date and Time settings... link, or a
//! double click on the clock, closes it and opens Date and Time Properties.
//! Under a look that frames its flyouts as windows the arrow under the
//! pointer lights, and the border has the blurred backdrop under it. A look
//! with an analog clock beside the month ticks it each second while the popup
//! is open, and redraws the time line under it when the minute turns. On the
//! bar clock's minute an open popup follows a new day: the date line, today's
//! mark, the month when it showed today's, and the list when it listed today's.
//!
//! The lock closes it as it engages; an output going away closes the one
//! it opened.

use crate::compositor::{SceneOwner, State};
use crate::glass::{self, Backdrop};
use crate::output::upload_scaled;
use crate::raster::{Canvas, Rect};
use reprisekit::access::accesskit::Role;
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::calendar::{self, Agenda, Calendar, DayEvent, PopupHit, PopupKey};
use reprisekit::metrics::ControlMetrics;
use reprisekit::pointer::DoubleClick;
use reprisekit::text::TextRenderer;
use reprisekit::tr;
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::utils::{Buffer as BufferCoords, Rectangle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PROPERTIES: &str = "reprise-datetime";
/// The most characters of an event's summary kept.
const SUMMARY_MAX: usize = 256;
/// The program a click on an event opens when no calendar type has a default.
const GNOME_CALENDAR: &str = "org.gnome.Calendar.desktop";
/// How often the open popup reads its day's events again.
const REFRESH: Duration = Duration::from_secs(60);

/// `State::calendar`: the open popup and the last clock click.
#[derive(Default)]
pub struct CalendarState {
    view: Option<CalendarView>,
    /// Left presses on a bar's clock, paired into its double click.
    clicks: DoubleClick<TreeId>,
    /// Whether evolution-data-server is installed, as last read; None before.
    eds: Option<bool>,
    /// Counts the reads of a day's events; an answer to an older one is dropped.
    asked: u64,
    /// The last read whose answer came back: one is still out while it trails `asked`.
    answered: u64,
    /// `asked` as the refresh timer last found it out: a read still out a whole refresh later
    /// is taken as lost (a panicked or hung job) and asked again.
    out_at_refresh: u64,
}

struct CalendarView {
    model: Calendar,
    /// The bar whose clock opened it, to stand against when it grows.
    bar: TreeId,
    /// What a click on an event opens, picked as the popup opens.
    program: Option<reprisefs::apps::AppEntry>,
    /// In `layers.menu`, tagged `SceneOwner::Calendar`: the glass tree,
    /// then the buffer.
    tree: TreeId,
    /// Holds the border's blurred glass, under the buffer.
    glass_tree: TreeId,
    glass: Backdrop,
    buffer: BufferId,
    /// The arrow, day or event row under the pointer, or `Panel`.
    hot: PopupHit,
    /// Top-left in layout coordinates.
    at: (i32, i32),
    /// The output whose clock opened it, for its scale.
    output: Output,
    /// Moves the analog clock on each second; none in a look without one.
    tick: Option<RegistrationToken>,
    /// Reads the day's events again every [`REFRESH`]; none without the list.
    refresh: Option<RegistrationToken>,
    /// What the buffer shows, and the popup without the clock beneath it, at `scale`: a tick
    /// redraws only the clock's square from them.
    drawn: Option<Drawn>,
}

struct Drawn {
    shown: Canvas,
    base: Canvas,
    scale: i32,
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn today() -> (i32, u32, u32) {
    let tm = reprisefs::locale::localtime(since_epoch().as_secs() as i64);
    (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32)
}

/// The local time of day: hour 0..23, minute, second.
fn now() -> (u32, u32, u32) {
    let tm = reprisefs::locale::localtime(since_epoch().as_secs() as i64);
    let field = |v: i32| v.max(0) as u32;
    (
        field(tm.tm_hour),
        field(tm.tm_min),
        field(tm.tm_sec).min(59),
    )
}

/// The date line's wordings over the month: today's long date, then the locale's short one for a
/// popup too narrow for it.
fn date_line() -> Vec<String> {
    let tm = reprisefs::locale::localtime(since_epoch().as_secs() as i64);
    vec![
        reprisefs::locale::long_date(&tm),
        reprisefs::locale::short_date(&tm),
    ]
}

/// The time line under the analog clock: hours and minutes as the bar's clock words them.
fn time_line() -> String {
    crate::taskbar::time_text(since_epoch().as_secs() as i64)
}

/// Until just past the next whole second, so a tick reads the second it was armed for.
fn to_next_second() -> Duration {
    let into = since_epoch().subsec_nanos();
    Duration::from_nanos(u64::from(1_000_000_000 - into) + 5_000_000)
}

pub fn is_open(state: &State) -> bool {
    state.calendar.view.is_some()
}

pub fn open_on(state: &State) -> Option<Output> {
    state.calendar.view.as_ref().map(|v| v.output.clone())
}

/// A left press on bar `bar`'s clock at layout `at`, `time` (ms): the second of a
/// double click opens Date and Time Properties; otherwise the popup
/// opens, or stays closed when it was open before the press (`was_open`,
/// read before the press closed anything).
pub fn clock_press(state: &mut State, bar: TreeId, at: (i32, i32), time: u32, was_open: bool) {
    let click = state.config.theme.metrics.click(at.0, at.1, time);
    if state.calendar.clicks.press(bar, click) {
        close(state);
        state.spawn_activated(PROPERTIES);
        return;
    }
    if was_open {
        close(state);
    } else {
        open(state, bar);
    }
}

/// The rect the calendar, `size` big, opens from off the clock at
/// `clock` (layout coordinates) on bar `p`: right-aligned to the clock
/// along the bottom or top; beside a side bar, where the clock ends the
/// column, its foot level with the clock's.
fn calendar_anchor(
    p: &crate::barplace::BarPlacement,
    clock: crate::raster::Rect,
    (w, h): (i32, i32),
) -> crate::raster::Rect {
    if p.edge.is_side() {
        crate::raster::Rect::new(clock.x, clock.bottom() - h, clock.width, h)
    } else {
        crate::raster::Rect::new(clock.right() - w, clock.y, w, clock.height)
    }
}

/// Where a popup `size` big stands off bar `bar`'s clock, in layout coordinates.
fn place(state: &State, bar: TreeId, size: (i32, i32)) -> Option<(Output, (i32, i32))> {
    let (output, clock) = state.bar(bar).map(|b| (b.output.clone(), b.layout.clock))?;
    let b = state.layout_box(Some(&output));
    let p = state.bar_placement(&output);
    let clock = crate::raster::Rect::new(
        p.shown.x + clock.x,
        p.shown.y + clock.y,
        clock.width,
        clock.height,
    );
    let anchor = calendar_anchor(&p, clock, size);
    let at = crate::barplace::bar_popup(&p, anchor, size, b);
    Some((output, at))
}

/// Whether the popup with its event list fits in what bar `bar`'s output leaves windows. On a
/// shorter one the popup opens without the list, so its settings link stays on screen.
fn agenda_fits(state: &State, bar: TreeId) -> bool {
    let h = calendar::popup_size(&state.config.theme.controls(), true).1;
    (state.bar(bar)).is_some_and(|b| h <= state.usable_area(Some(&b.output)).height)
}

fn open(state: &mut State, bar: TreeId) {
    close(state);
    if state.desktop_locked() {
        return;
    }
    let (y, m, d) = today();
    let mut model = Calendar::new(y, m, None, reprisefs::locale::first_weekday());
    model.names = reprisefs::locale::date_names();
    model.today = Some((y, m, d));
    let ticks = state.config.theme.controls().clock_face > 0;
    model.now = ticks.then(now);
    model.time = ticks.then(time_line);
    model.date = date_line();
    let events = state.config.taskbar.calendar_events && agenda_fits(state, bar);
    let program = match events {
        true => calendar_program(&state.mime_lists.get(), &state.app_index).cloned(),
        false => None,
    };
    let opens = program.is_some();
    model.agenda =
        (events && state.calendar.eds == Some(true)).then(|| Agenda::new((y, m, d), opens));
    let size = calendar::popup_size(&state.config.theme.controls(), model.agenda.is_some());
    let Some((output, (x, top))) = place(state, bar, size) else {
        return;
    };
    let scene = &mut state.scene;
    let tree = scene.tree_create(state.layers.menu);
    crate::glass::leave_out(scene, tree);
    crate::output::keep_on(scene, tree, &output);
    scene.set_data(tree, Some(SceneOwner::Calendar));
    // Before the buffer, so it lies beneath it.
    let glass_tree = scene.tree_create(tree);
    let buffer = scene.buffer_create(tree);
    scene.set_position(tree, x, top);
    state.calendar.view = Some(CalendarView {
        model,
        bar,
        program,
        tree,
        glass_tree,
        glass: Backdrop::new(&state.glass),
        buffer,
        hot: PopupHit::Panel,
        at: (x, top),
        output,
        tick: None,
        refresh: None,
        drawn: None,
    });
    if ticks {
        arm_tick(state);
    }
    redraw(state);
    if events {
        read_day(state, (y, m, d));
        arm_refresh(state);
    }
}

fn arm_refresh(state: &mut State) {
    let token = state
        .handle
        .insert_source(Timer::from_duration(REFRESH), |_, _, state| refresh(state));
    match token {
        Ok(t) => {
            if let Some(v) = state.calendar.view.as_mut() {
                v.refresh = Some(t);
            }
        }
        Err(e) => log::warn!("calendar events: no timer: {}", e.error),
    }
}

/// The refresh timer's turn: the open popup's day is read again unless a read asked since the
/// last turn is still out. A popup without a list, or none, stops it.
fn refresh(state: &mut State) -> TimeoutAction {
    let Some(v) = state.calendar.view.as_mut() else {
        return TimeoutAction::Drop;
    };
    let Some(day) = v.model.agenda.as_ref().map(|a| a.day) else {
        v.refresh = None;
        return TimeoutAction::Drop;
    };
    let c = &mut state.calendar;
    if c.answered == c.asked || c.out_at_refresh == c.asked {
        read_day(state, day);
    } else {
        c.out_at_refresh = c.asked;
    }
    TimeoutAction::ToDuration(REFRESH)
}

/// Checks off the loop whether evolution-data-server is installed, so the first popup opens at its
/// size; starts nothing.
pub fn setup(state: &mut State) {
    if !state.config.taskbar.calendar_events {
        return;
    }
    state.spawn_job(|| {
        let installed =
            reprisebus::session().is_ok_and(|c| reprisebus::wait(reprisebus::eds::installed(&c)));
        Box::new(move |state: &mut State| {
            state.calendar.eds.get_or_insert(installed);
        })
    });
}

/// Reads day `day`'s events off the loop for the open popup.
fn read_day(state: &mut State, day: (i32, u32, u32)) {
    state.calendar.asked += 1;
    let asked = state.calendar.asked;
    state.spawn_job(move || {
        let read = read_events(day);
        Box::new(move |state: &mut State| landed(state, asked, day, read))
    });
}

#[cfg(not(test))]
fn read_events(day: (i32, u32, u32)) -> Result<Option<reprisebus::eds::Day>, String> {
    let conn = reprisebus::session().map_err(|e| e.to_string())?;
    reprisebus::wait(reprisebus::eds::day(&conn, day))
}

/// Tests read no session bus: every day is empty.
#[cfg(test)]
fn read_events(_day: (i32, u32, u32)) -> Result<Option<reprisebus::eds::Day>, String> {
    Ok(Some(reprisebus::eds::Day {
        start: 0,
        end: 0,
        events: Vec::new(),
    }))
}

/// The program a click on an event opens: the default in `lists` for calendar files, else for
/// webcal links, else GNOME Calendar.
fn calendar_program<'a>(
    lists: &reprisefs::props::Defaults,
    apps: &'a [reprisefs::apps::AppEntry],
) -> Option<&'a reprisefs::apps::AppEntry> {
    lists
        .own_default_app("text/calendar", apps)
        .or_else(|| lists.default_app("x-scheme-handler/webcal", apps))
        .map(|i| &apps[i])
        .or_else(|| apps.iter().find(|a| a.id == GNOME_CALENDAR))
}

/// Read `asked` came back: the popup lists `read`'s events, or drops its list when
/// evolution-data-server is not installed. A failed read leaves the rows blank.
fn landed(
    state: &mut State,
    asked: u64,
    day: (i32, u32, u32),
    read: Result<Option<reprisebus::eds::Day>, String>,
) {
    if asked != state.calendar.asked {
        return;
    }
    state.calendar.answered = asked;
    match &read {
        Ok(found) => state.calendar.eds = Some(found.is_some()),
        Err(e) => log::warn!("calendar events: {e}"),
    }
    let Some(v) = state.calendar.view.as_mut() else {
        return;
    };
    let opens = v.program.is_some();
    match read {
        Ok(None) => v.model.agenda = None,
        Ok(Some(d)) => {
            let a = v
                .model
                .agenda
                .get_or_insert_with(|| Agenda::new(day, opens));
            a.opens = opens;
            let bounds = (d.start, d.end);
            a.set_events(
                (d.events.iter())
                    .map(|o| day_event(o, bounds, crate::taskbar::time_text))
                    .collect(),
            );
        }
        Err(_) => {}
    }
    redraw(state);
}

/// Occurrence `o` as a row of the day `from..to` (seconds): all day when it covers the day, else at
/// its start, or until its end when it began the day before. `time` words a time of day.
fn day_event(
    o: &reprisebus::eds::Occurrence,
    (from, to): (i64, i64),
    time: impl Fn(i64) -> String,
) -> DayEvent {
    let all_day = o.all_day || (o.start <= from && o.end >= to);
    let when = if all_day {
        "All day".to_string()
    } else if o.start >= from {
        time(o.start)
    } else {
        format!("Until {}", time(o.end))
    };
    DayEvent {
        all_day,
        start: o.start.max(from),
        when,
        summary: match reprisefs::names::shown_line(&o.summary, SUMMARY_MAX).trim() {
            "" => "Untitled event".into(),
            s => s.to_string(),
        },
    }
}

fn arm_tick(state: &mut State) {
    let token =
        state
            .handle
            .insert_source(Timer::from_duration(to_next_second()), |_, _, state| {
                let Some(v) = state.calendar.view.as_mut() else {
                    return TimeoutAction::Drop;
                };
                v.model.now = Some(now());
                let time = Some(time_line());
                if v.model.time != time {
                    v.model.time = time;
                    redraw(state);
                } else {
                    tick(state);
                }
                TimeoutAction::ToDuration(to_next_second())
            });
    match token {
        Ok(t) => {
            if let Some(v) = state.calendar.view.as_mut() {
                v.tick = Some(t);
            }
        }
        Err(e) => log::warn!("calendar clock: no timer: {}", e.error),
    }
}

/// On the bar clock's minute: an open popup whose today has passed takes the new one.
pub fn clock_ticked(state: &mut State) {
    let Some(v) = state.calendar.view.as_mut() else {
        return;
    };
    let today = today();
    let Some(listed) = turn_day(&mut v.model, today) else {
        return;
    };
    v.model.date = date_line();
    if listed {
        list(state, today);
    }
    redraw(state);
}

/// `model` takes the new `today`; with no day focused, the month and list showing the old one
/// follow. `None` when today is unchanged, else whether the list should list the new today.
fn turn_day(model: &mut Calendar, today: (i32, u32, u32)) -> Option<bool> {
    let old = model.today.replace(today).filter(|&old| old != today)?;
    if model.day.is_some() {
        return Some(false);
    }
    if (model.year, model.month) == (old.0, old.1) {
        model.show_today();
    }
    Some(model.agenda.as_ref().is_some_and(|a| a.day == old))
}

pub fn close(state: &mut State) {
    let Some(v) = state.calendar.view.take() else {
        return;
    };
    for t in [v.tick, v.refresh].into_iter().flatten() {
        state.handle.remove(t);
    }
    state.destroy_redrawn(v.tree);
    reprisekit::interfaces::forget_clock_faces();
    crate::access::touch(state);
    crate::autohideview::poke(state);
}

/// The popup's key for keysym `sym`: the arrows, PageUp, PageDown, Home and Tab.
fn popup_key(sym: u32) -> Option<PopupKey> {
    use crate::keys;
    Some(match sym {
        keys::KEY_Left | keys::KEY_KP_Left => PopupKey::Left,
        keys::KEY_Right | keys::KEY_KP_Right => PopupKey::Right,
        keys::KEY_Up | keys::KEY_KP_Up => PopupKey::Up,
        keys::KEY_Down | keys::KEY_KP_Down => PopupKey::Down,
        keys::KEY_Page_Up | keys::KEY_KP_Page_Up => PopupKey::PageUp,
        keys::KEY_Page_Down | keys::KEY_KP_Page_Down => PopupKey::PageDown,
        keys::KEY_Home | keys::KEY_KP_Home => PopupKey::Home,
        keys::KEY_Tab => PopupKey::Tab { back: false },
        keys::KEY_ISO_Left_Tab => PopupKey::Tab { back: true },
        _ => return None,
    })
}

/// A press the popup took: Escape closes it, a [`popup_key`] moves its focused day, its month
/// or the keyboard, and the event list follows the focused day; Enter or Space clicks the month
/// button or the link with the keyboard. Any other press does nothing.
pub fn key(state: &mut State, sym: u32) {
    use crate::keys;
    if sym == keys::KEY_Escape {
        return close(state);
    }
    if matches!(sym, keys::KEY_Return | keys::KEY_KP_Enter | keys::KEY_space) {
        let hit = state
            .calendar
            .view
            .as_ref()
            .and_then(|v| v.model.popup_activate());
        if let Some(hit) = hit {
            clicked(state, hit);
        }
        return;
    }
    let (Some(key), Some(v)) = (popup_key(sym), state.calendar.view.as_mut()) else {
        return;
    };
    let month = (v.model.year, v.model.month);
    if !v.model.popup_key(key) {
        return;
    }
    // A day under the pointer sits in another cell of the new month; the next motion relights it.
    if (v.model.year, v.model.month) != month && matches!(v.hot, PopupHit::Day(_)) {
        v.hot = PopupHit::Panel;
    }
    if let Some(d) = v.model.day {
        let day = (v.model.year, v.model.month, d);
        list(state, day);
    }
    redraw(state);
}

/// Lists `day`'s events, when the popup has the list and it lists another day.
fn list(state: &mut State, day: (i32, u32, u32)) {
    let Some(v) = state.calendar.view.as_mut() else {
        return;
    };
    let Some(a) = v.model.agenda.as_mut().filter(|a| a.day != day) else {
        return;
    };
    a.day = day;
    a.events = None;
    read_day(state, day);
}

/// A press on the popup: the arrows step the month, the date line shows today, a day lists its
/// events (nothing without a list), an event opens the calendar program and the link Date and
/// Time Properties, each closing the popup.
pub fn clicked(state: &mut State, hit: PopupHit) {
    let Some(v) = state.calendar.view.as_mut() else {
        return;
    };
    match hit {
        PopupHit::Prev | PopupHit::Next => {
            v.model
                .step_month(if hit == PopupHit::Prev { -1 } else { 1 });
            if matches!(v.hot, PopupHit::Day(_)) {
                v.hot = PopupHit::Panel;
            }
            if let Some(d) = v.model.day {
                let day = (v.model.year, v.model.month, d);
                list(state, day);
            }
        }
        PopupHit::Today => {
            v.model.show_today();
            if let Some(today) = v.model.today {
                list(state, today);
            }
        }
        PopupHit::Day(_) if v.model.agenda.is_none() => return,
        PopupHit::Day(d) => {
            v.model.day = None;
            let day = (v.model.year, v.model.month, d);
            list(state, day);
        }
        PopupHit::Settings => {
            close(state);
            state.spawn_activated(PROPERTIES);
            return;
        }
        PopupHit::Event(_) => {
            let program = v.program.clone();
            close(state);
            if let Some(app) = program {
                state.launch_entry(&app);
            }
            return;
        }
        PopupHit::Panel => return,
    }
    redraw(state);
}

/// Where layout point (`lx`, `ly`) lands on the open popup.
pub fn hit(state: &State, lx: f64, ly: f64) -> PopupHit {
    match state.calendar.view.as_ref() {
        Some(v) => calendar::popup_hit(
            &state.config.theme.controls(),
            &v.model,
            lx.floor() as i32 - v.at.0,
            ly.floor() as i32 - v.at.1,
        ),
        None => PopupHit::Panel,
    }
}

/// The pointer moved over the open popup onto `hit`, or off it (None):
/// it redraws when the lit arrow, event row or day (in a look that lights days) changes.
pub fn hover(state: &mut State, hit: Option<PopupHit>) {
    let days = reprisekit::look::widgets::calendar_lights_days(&state.config.theme.paint());
    let Some(v) = state.calendar.view.as_mut() else {
        return;
    };
    let hot = match hit {
        Some(h @ (PopupHit::Prev | PopupHit::Next | PopupHit::Event(_) | PopupHit::Settings)) => h,
        Some(h @ PopupHit::Day(_)) if days => h,
        _ => PopupHit::Panel,
    };
    if std::mem::replace(&mut v.hot, hot) != hot {
        redraw(state);
    }
}

pub(crate) fn redraw(state: &mut State) {
    let Some(v) = state.calendar.view.as_ref() else {
        return;
    };
    let size = calendar::popup_size(&state.config.theme.controls(), v.model.agenda.is_some());
    // The list comes or goes with the first read: the popup grows or shrinks against the bar.
    if let Some((_, at)) = place(state, v.bar, size)
        && at != v.at
        && let Some(v) = state.calendar.view.as_mut()
    {
        v.at = at;
        state.scene.set_position(v.tree, at.0, at.1);
    }
    let Some(v) = state.calendar.view.as_ref() else {
        return;
    };
    let tree = v.tree;
    let was = state.scene.outputs_of(tree);
    let target = state.target_at(Some(&v.output));
    let scale = target.scale();
    let theme = state.config.theme.scaled(scale);
    let base = calendar::draw_popup_base(&theme, state.text.for_target(target), &v.model, v.hot);
    let mut shown = base.clone();
    if let Some(now) = v.model.now {
        calendar::draw_popup_clock(&theme, &mut shown, &base, now);
    }
    let pane = glass::flyout_glass(&state.config, size);
    let Some(v) = state.calendar.view.as_mut() else {
        return;
    };
    let scene = &mut state.scene;
    upload_scaled(scene, v.buffer, &shown, scale);
    v.drawn = Some(Drawn { shown, base, scale });
    glass::place_flyout(scene, v.buffer, &state.config.theme, size);
    v.glass.set(scene, &state.glass, v.glass_tree, pane);
    state.redraw_nodes(was, &[tree.into()]);
    crate::access::touch(state);
}

/// The clock moved on a second: only its square is drawn, compared and uploaded.
fn tick(state: &mut State) {
    let Some(v) = state.calendar.view.as_ref() else {
        return;
    };
    let scale = state.draw_scale_at(Some(&v.output)).max(1);
    if v.drawn.as_ref().is_none_or(|d| d.scale != scale) {
        return redraw(state);
    }
    let theme = state.config.theme.scaled(scale);
    let (Some(v), Some(clock)) = (state.calendar.view.as_mut(), calendar::popup_clock(&theme))
    else {
        return;
    };
    let (Some(d), Some(now)) = (v.drawn.as_mut(), v.model.now) else {
        return;
    };
    calendar::draw_popup_clock(&theme, &mut d.shown, &d.base, now);
    let (w, h) = (d.shown.width as i32, d.shown.height as i32);
    state
        .scene
        .buffer_set_canvas_within(v.buffer, &d.shown.pixels, w, h, buffer_box(clock));
    let output = v.output.clone();
    crate::backend::schedule(state, &output);
}

/// `r` (canvas px) as a scene buffer box.
fn buffer_box(r: Rect) -> Rectangle<i32, BufferCoords> {
    Rectangle::new((r.x, r.y).into(), (r.width, r.height).into())
}

/// The popup's tree for a screen reader: the month buttons and the grid,
/// which reads today's date and has the focus.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    let v = state.calendar.view.as_ref()?;
    let px = state.config.theme.fonts.size_px;
    let cm = state.config.theme.controls();
    Some(popup_tree(&v.model, &cm, v.at, &state.text, px))
}

/// The tree of a popup showing `model` with its top-left at `at`.
fn popup_tree(
    model: &Calendar,
    cm: &ControlMetrics,
    at: (i32, i32),
    text: &TextRenderer,
    px: u32,
) -> Tree {
    let (w, h) = calendar::popup_size(cm, model.agenda.is_some());
    let rect = crate::raster::Rect::new(at.0, at.1, w, h);
    let mut tree = crate::access::root(Role::Window, &tr!("desk-calendar-window"), rect);
    let focus = calendar::popup_access(model, cm, text, px, &mut tree, ROOT);
    tree.set_focus(focus);
    tree
}

/// The layout changed: a popup whose output went away goes with it.
#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::access::accesskit::Affine;

    #[test]
    fn the_calendar_opens_beside_a_side_bar_level_with_the_clocks_foot() {
        use reprisekit::taskbar::Edge;
        let screen = crate::raster::Rect::new(0, 0, 1920, 1080);
        let size = calendar::popup_size(&ControlMetrics::CLASSIC, false);
        let left = crate::barplace::place(screen, Edge::Left, 60);
        let clock = crate::raster::Rect::new(2, 1030, 54, 40);
        let anchor = calendar_anchor(&left, clock, size);
        assert_eq!(
            crate::barplace::bar_popup(&left, anchor, size, screen),
            (60, 1070 - size.1),
            "right of the bar, its foot level with the clock's"
        );
        let bottom = crate::barplace::place(screen, Edge::Bottom, 30);
        let clock = crate::raster::Rect::new(1840, 1054, 70, 22);
        let anchor = calendar_anchor(&bottom, clock, size);
        assert_eq!(
            anchor.right(),
            1910,
            "right-aligned to the clock, as before"
        );
    }

    #[test]
    fn an_occurrence_reads_at_its_start_all_day_or_until_its_end() {
        let day = (1000, 1000 + 86_400);
        let o = |start: i64, end: i64, all_day: bool| reprisebus::eds::Occurrence {
            summary: "Standup".into(),
            all_day,
            start,
            end,
        };
        let time = |s: i64| format!("t{s}");
        let row = |o| day_event(&o, day, time);
        assert_eq!(row(o(4600, 5500, false)).when, "t4600");
        let carried = row(o(-2000, 3000, false));
        assert_eq!(
            (carried.when.as_str(), carried.start),
            ("Until t3000", 1000)
        );
        let all = row(o(-2000, 90_000, false));
        assert_eq!((all.when.as_str(), all.all_day), ("All day", true));
        assert_eq!(row(o(1000, 87_400, true)).when, "All day");
        let mut blank = o(4600, 4600, false);
        blank.summary = " \u{200b}".into();
        assert_eq!(row(blank).summary, "Untitled event");
        let mut spoof = o(4600, 4600, false);
        spoof.summary = "Pay\u{202e}gpj.exe".into();
        assert_eq!(row(spoof).summary, "Paygpj.exe", "no bidi controls");
    }

    /// A font landing loads the fonts again on the loop, and the open popup is drawn in them in
    /// that turn.
    #[test]
    fn a_font_landing_draws_the_open_popup_again_in_the_fonts_loaded_again() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let drawn = |s: &State| {
            let v = s.calendar.view.as_ref().expect("the popup");
            v.drawn.as_ref().expect("drawn").base.pixels.clone()
        };
        let v = h.state.calendar.view.as_mut().expect("the popup");
        v.drawn.as_mut().expect("drawn").base.pixels.fill(0);
        let loaded = h.state.text.face_stamp();
        h.state.fonts_landed = h.state.fonts_landed.wrapping_sub(1);
        h.until("the popup is drawn again", |s| {
            drawn(s).iter().any(|&p| p != 0)
        });
        assert!(
            h.state.text.face_stamp() != loaded,
            "the fonts were loaded again"
        );
        let v = h.state.calendar.view.as_ref().expect("the popup");
        let scale = v.drawn.as_ref().expect("drawn").scale;
        let theme = h.state.config.theme.scaled(scale);
        let want =
            calendar::draw_popup_base(&theme, h.state.text.for_output(scale), &v.model, v.hot);
        assert!(
            drawn(&h.state) == want.pixels,
            "the popup as a full draw in the fonts loaded again gives it"
        );
    }

    /// The harness has no job threads: each read lands as it is asked.
    #[test]
    fn the_open_popup_reads_its_day_again_and_a_closed_one_reads_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.calendar.eds = Some(true);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        assert_eq!(h.state.calendar.answered, 1, "the first read");
        let rows = |s: &State| {
            let v = s.calendar.view.as_ref()?;
            v.model.agenda.as_ref()?.events.clone()
        };
        assert_eq!(rows(&h.state), Some(Vec::new()));
        assert!(matches!(
            refresh(&mut h.state),
            TimeoutAction::ToDuration(REFRESH)
        ));
        assert_eq!(h.state.calendar.answered, 2, "read again");
        h.state.calendar.asked += 1;
        refresh(&mut h.state);
        assert_eq!(h.state.calendar.asked, 3, "none while a read is out");
        h.state.calendar.answered = 3;
        close(&mut h.state);
        assert!(matches!(refresh(&mut h.state), TimeoutAction::Drop));
        assert_eq!(h.state.calendar.asked, 3, "none while closed");
    }

    #[test]
    fn the_keys_move_the_focused_day_the_list_follows_and_home_goes_back_to_today() {
        use crate::keys::*;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.calendar.eds = Some(true);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let model = |s: &State| s.calendar.view.as_ref().unwrap().model.clone();
        let today = model(&h.state).today.unwrap();
        key(&mut h.state, KEY_Page_Down);
        key(&mut h.state, KEY_Right);
        let m = model(&h.state);
        assert_ne!((m.year, m.month), (today.0, today.1), "a month on");
        assert_eq!(m.day, Some(1), "the 1st of a month without today");
        assert_eq!(
            m.agenda.unwrap().day,
            (m.year, m.month, 1),
            "the list follows"
        );
        key(&mut h.state, KEY_Home);
        let m = model(&h.state);
        assert_eq!((m.year, m.month, m.day), (today.0, today.1, Some(today.2)));
        assert_eq!(m.agenda.unwrap().day, today);
        key(&mut h.state, KEY_Right);
        clicked(&mut h.state, PopupHit::Next);
        let m = model(&h.state);
        let focused = (m.year, m.month, m.day.unwrap());
        assert_ne!((focused.0, focused.1), (today.0, today.1));
        assert_eq!(
            m.agenda.unwrap().day,
            focused,
            "the list follows the arrow button too"
        );
        key(&mut h.state, KEY_Escape);
        assert!(!is_open(&h.state));
    }

    #[test]
    fn a_day_under_the_pointer_draws_lit_and_a_click_on_it_without_a_list_does_nothing() {
        let config = "[appearance]\ninterface = \"glass\"\n[taskbar]\ncalendar_events = false\n";
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(config).unwrap());
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let v = h.state.calendar.view.as_ref().expect("the popup");
        assert!(v.model.agenda.is_none(), "no event list");
        let (at, before) = (v.at, v.model.clone());
        let grid = calendar::popup_layout(&h.state.config.theme.controls(), false).grid;
        let cell = grid.cell(v.model.cell_of(12));
        let (x, y) = (
            at.0 + cell.x + cell.width / 2,
            at.1 + cell.y + cell.height / 2,
        );
        let pixels = |s: &State| {
            s.scene
                .buffer_canvas(s.calendar.view.as_ref().unwrap().buffer)
        };
        let idle = pixels(&h.state);
        let on = hit(&h.state, f64::from(x), f64::from(y));
        assert_eq!(on, PopupHit::Day(12));
        hover(&mut h.state, Some(on));
        assert_eq!(h.state.calendar.view.as_ref().unwrap().hot, on);
        assert_ne!(pixels(&h.state), idle, "the day lights");
        clicked(&mut h.state, on);
        let v = h.state.calendar.view.as_ref().expect("still open");
        assert_eq!((v.model.day, v.model.month), (before.day, before.month));
        hover(&mut h.state, None);
        assert_eq!(pixels(&h.state), idle, "the light goes with the pointer");
    }

    /// Opens the popup in `interface` and moves the pointer over day 12; what `hover` kept.
    fn over_day_12(interface: &str) -> (crate::harness::Harness, PopupHit) {
        let config = format!("[appearance]\ninterface = \"{interface}\"\n");
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&config).unwrap());
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let v = h.state.calendar.view.as_ref().expect("the popup");
        let lay =
            calendar::popup_layout(&h.state.config.theme.controls(), v.model.agenda.is_some());
        let cell = lay.grid.cell(v.model.cell_of(12));
        let x = v.at.0 + cell.x + cell.width / 2;
        let y = v.at.1 + cell.y + cell.height / 2;
        let on = hit(&h.state, f64::from(x), f64::from(y));
        assert_eq!(on, PopupHit::Day(12));
        hover(&mut h.state, Some(on));
        let hot = h.state.calendar.view.as_ref().unwrap().hot;
        (h, hot)
    }

    #[test]
    fn a_month_step_by_key_drops_the_hot_day() {
        let (mut h, hot) = over_day_12("glass");
        assert_eq!(hot, PopupHit::Day(12));
        key(&mut h.state, crate::keys::KEY_Page_Down);
        let v = h.state.calendar.view.as_ref().unwrap();
        assert_eq!(
            v.hot,
            PopupHit::Panel,
            "day 12 moved out from under the pointer"
        );
    }

    #[test]
    fn a_month_button_pressed_from_the_keyboard_drops_the_hot_day() {
        let (mut h, hot) = over_day_12("glass");
        assert_eq!(hot, PopupHit::Day(12));
        clicked(&mut h.state, PopupHit::Next);
        let v = h.state.calendar.view.as_ref().unwrap();
        assert_eq!(v.hot, PopupHit::Panel);
    }

    #[test]
    fn a_look_without_lit_days_keeps_no_hot_day() {
        for interface in ["classic", "blue"] {
            let (_, hot) = over_day_12(interface);
            assert_eq!(hot, PopupHit::Panel, "{interface}");
        }
    }

    #[test]
    fn tab_reaches_the_link_and_the_month_buttons_and_enter_or_space_clicks_them() {
        use crate::keys::*;
        use reprisekit::controls::calendar::PopupStop;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let model = |s: &State| s.calendar.view.as_ref().unwrap().model.clone();
        let shown = |m: &Calendar| (m.year, m.month);
        let start = shown(&model(&h.state));
        key(&mut h.state, KEY_Tab);
        assert_eq!(model(&h.state).stop, PopupStop::Settings);
        key(&mut h.state, KEY_Tab);
        key(&mut h.state, KEY_Return);
        let m = model(&h.state);
        assert_eq!(m.stop, PopupStop::Prev);
        assert_ne!(shown(&m), start, "Enter on Previous month steps back");
        key(&mut h.state, KEY_Right);
        assert_eq!(model(&h.state).day, None, "arrows leave the grid alone");
        key(&mut h.state, KEY_Tab);
        key(&mut h.state, KEY_space);
        assert_eq!(
            shown(&model(&h.state)),
            start,
            "Space on Next month steps on"
        );
        key(&mut h.state, KEY_ISO_Left_Tab);
        key(&mut h.state, KEY_ISO_Left_Tab);
        let m = model(&h.state);
        assert_eq!(m.stop, PopupStop::Settings);
        assert_eq!(
            m.popup_activate(),
            Some(PopupHit::Settings),
            "Enter clicks the link"
        );
    }

    fn tap(h: &mut crate::harness::Harness, code: u32) {
        use crate::inputproto::InputSource;
        use smithay::backend::input::InputTime;
        for down in [true, false] {
            h.from(InputSource::Physical, |s| {
                s.handle_key((code + 8).into(), down, InputTime::now())
            });
        }
    }

    #[test]
    fn a_dialog_that_takes_the_keyboard_closes_the_popup_and_gets_the_keys() {
        const KEY_ESC: u32 = 1;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        crate::consent::tests::open_location_prompt(&mut h);
        assert!(!is_open(&h.state), "the prompt closed the popup");
        crate::consent::tests::arm(&mut h);
        tap(&mut h, KEY_ESC);
        assert!(
            h.state.dialogs.views.is_empty(),
            "Escape reached the prompt"
        );
    }

    #[test]
    fn a_window_that_maps_with_the_keyboard_closes_the_popup_and_gets_the_keys() {
        const KEY_A: u32 = 30;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        assert_eq!(h.state.focused, Some(prompt.id));
        assert!(!is_open(&h.state), "the prompt closed the popup");
        tap(&mut h, KEY_A);
        h.roundtrip(&mut p);
        assert_eq!(p.side.keys, [(KEY_A, true), (KEY_A, false)]);
    }

    #[test]
    fn a_window_that_maps_behind_leaves_the_popup_open_until_it_takes_the_keyboard() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        // Pids no process has, so neither program descends from the other.
        let mut c = h.connect_as(i32::MAX - 711);
        let editor = h.map_toplevel(&mut c, "editor", 300, 150);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let mut other = h.connect_as(i32::MAX - 712);
        let other = h.map_toplevel(&mut other, "other", 300, 150);
        assert_eq!(h.state.focused, Some(editor.id), "it mapped behind");
        assert!(is_open(&h.state));
        // As a trusted activation raises it.
        h.state.focus_window(other.id);
        assert!(!is_open(&h.state), "taking the keyboard closed the popup");
    }

    #[test]
    fn a_read_out_for_a_whole_refresh_is_asked_again() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.calendar.eds = Some(true);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        h.state.calendar.asked += 1;
        refresh(&mut h.state);
        assert_eq!(h.state.calendar.asked, 2, "the read may still land");
        refresh(&mut h.state);
        assert_eq!(h.state.calendar.asked, 3, "the lost read is asked again");
        assert_eq!(h.state.calendar.answered, 3);
    }

    #[test]
    fn the_program_an_event_opens_is_picked_as_the_popup_opens_and_not_by_each_read() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.calendar.eds = Some(true);
        let bar = h.state.bars[0].tree;
        let program = |s: &State| {
            s.calendar
                .view
                .as_ref()?
                .program
                .as_ref()
                .map(|a| a.id.clone())
        };
        open(&mut h.state, bar);
        assert_eq!(program(&h.state), None, "nothing installed");
        h.state.app_index = vec![reprisefs::apps::AppEntry {
            plain_name: None,
            name: "Calendar".into(),
            exec_line: "gnome-calendar".into(),
            terminal: false,
            id: GNOME_CALENDAR.parse().unwrap(),
            icon: None,
            startup_wm_class: None,
            categories: Vec::new(),
            mime_types: Vec::new(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
            origin: None,
            added_from: None,
        }];
        refresh(&mut h.state);
        assert_eq!(h.state.calendar.answered, 2);
        assert_eq!(program(&h.state), None, "a read picks nothing");
        open(&mut h.state, bar);
        assert_eq!(
            program(&h.state).as_ref().map(|p| p.as_str()),
            Some(GNOME_CALENDAR)
        );
        let opens = h
            .state
            .calendar
            .view
            .as_ref()
            .unwrap()
            .model
            .agenda
            .as_ref()
            .unwrap()
            .opens;
        assert!(opens, "its events open the program");
    }

    /// `~/.config` lies on a mount that stopped answering: each open picks the program that
    /// declares calendar files at once, and leaves the file jobs' threads free.
    #[test]
    fn the_popup_opens_at_once_on_a_stopped_config_home_and_holds_no_file_job() {
        if !crate::harness::in_child_with_mounts(
            "calendarview::tests::the_popup_opens_at_once_on_a_stopped_config_home_and_holds_no_file_job",
        ) {
            return;
        }
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Instant;
        let conf = reprisexdg::config_home().expect("a config home");
        std::fs::create_dir_all(&conf).expect("mkdir");
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.calendar.eds = Some(true);
        h.state.mime_lists.wait = Duration::from_millis(50);
        let text = "[Desktop Entry]\nType=Application\nName=Planner\nExec=planner\nMimeType=text/calendar;\n";
        let id = "planner.desktop".parse().expect("an id");
        h.state.app_index = vec![reprisefs::apps::parse_desktop(text, &id).expect("Planner")];
        let bar = h.state.bars[0].tree;
        let stopped = crate::harness::StoppedMount::over(&conf);
        for _ in 0..=crate::fsjobs::MAX_THREADS {
            let start = Instant::now();
            open(&mut h.state, bar);
            assert!(
                start.elapsed() < crate::harness::HANG / 4,
                "the popup waited on the lists"
            );
            let view = h.state.calendar.view.as_ref().expect("the popup");
            let program = view.program.as_ref().map(|a| a.id.to_string());
            assert_eq!(program.as_deref(), Some("planner.desktop"));
        }
        let landed = Arc::new(AtomicBool::new(false));
        let lands = landed.clone();
        h.state.spawn_fs_job(move || {
            lands.store(true, Ordering::Release);
            Box::new(|_| {})
        });
        h.until("a file job lands", |_| landed.load(Ordering::Acquire));
        drop(stopped);
    }

    #[test]
    fn a_screen_too_short_for_the_event_list_opens_the_popup_without_it() {
        let opened = |height: i32| {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, height);
            h.state.calendar.eds = Some(true);
            let bar = h.state.bars[0].tree;
            open(&mut h.state, bar);
            h
        };
        let tall = opened(768);
        assert!(
            tall.state
                .calendar
                .view
                .as_ref()
                .unwrap()
                .model
                .agenda
                .is_some(),
            "768 px tall: the list fits"
        );
        let short = opened(260);
        let v = short.state.calendar.view.as_ref().unwrap();
        assert!(v.model.agenda.is_none(), "260 px tall: no list");
        let cm = short.state.config.theme.controls();
        let foot = v.at.1 + calendar::popup_layout(&cm, false).settings.bottom();
        let usable = short.state.usable_area(Some(&v.output));
        assert!(
            v.at.1 >= usable.y && foot <= usable.bottom(),
            "the settings link ends at {foot}, inside {usable:?}"
        );
    }

    #[test]
    fn a_new_day_moves_today_the_month_showing_the_old_one_and_the_list_of_its_events() {
        let jan31 = (2027, 1, 31);
        let popup = |year, month, day| {
            let mut m = Calendar::new(year, month, day, 1);
            m.today = Some(jan31);
            m.agenda = Some(Agenda::new(jan31, false));
            m
        };
        let mut m = popup(2027, 1, None);
        assert_eq!(turn_day(&mut m, jan31), None, "the same day");
        assert_eq!(turn_day(&mut m, (2027, 2, 1)), Some(true));
        assert_eq!((m.today, m.year, m.month), (Some((2027, 2, 1)), 2027, 2));
        let mut browsed = popup(2027, 3, None);
        assert_eq!(turn_day(&mut browsed, (2027, 2, 1)), Some(true));
        assert_eq!(
            (browsed.year, browsed.month),
            (2027, 3),
            "a month browsed to stays"
        );
        let mut focused = popup(2027, 1, Some(12));
        focused.agenda = Some(Agenda::new((2027, 1, 12), false));
        assert_eq!(
            turn_day(&mut focused, (2027, 2, 1)),
            Some(false),
            "day 12 stays listed"
        );
        assert_eq!(
            (focused.month, focused.day),
            (1, Some(12)),
            "a focused day stays"
        );
        let mut on_today = popup(2027, 1, Some(31));
        assert_eq!(
            turn_day(&mut on_today, (2027, 2, 1)),
            Some(false),
            "the list stays with the focused old today"
        );
        assert_eq!((on_today.month, on_today.day), (1, Some(31)));
    }

    #[test]
    fn the_bar_clocks_minute_gives_an_open_popup_a_new_day() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let bar = h.state.bars[0].tree;
        open(&mut h.state, bar);
        let v = h.state.calendar.view.as_mut().expect("the popup");
        v.model.today = Some((2000, 1, 1));
        v.model.date = vec!["yesterday".into()];
        clock_ticked(&mut h.state);
        let v = h.state.calendar.view.as_ref().expect("the popup");
        assert_eq!(v.model.today, Some(today()));
        assert_eq!(v.model.date, date_line());
    }

    #[test]
    fn the_popup_tree_sits_at_the_popup_and_focuses_today() {
        let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut model = Calendar::new(2026, 10, None, 0);
        model.today = Some((2026, 10, 3));
        let t = popup_tree(&model, &ControlMetrics::CLASSIC, (1100, 560), &text, 11);
        let root = t.get(ROOT).expect("root");
        assert_eq!(root.label(), Some("Calendar"));
        assert_eq!(
            root.transform().map(|a| a.as_coeffs()),
            Some(Affine::translate((1100.0, 560.0)).as_coeffs())
        );
        let run = t.get(t.focus()).unwrap().children()[0];
        assert_eq!(t.get(run).unwrap().value(), Some("October 3, 2026"));
        assert!(
            !t.get(t.focus()).unwrap().is_read_only(),
            "the arrows change the grid: a reader hears it as enabled"
        );
        model.stop = reprisekit::controls::calendar::PopupStop::Next;
        let t = popup_tree(&model, &ControlMetrics::CLASSIC, (1100, 560), &text, 11);
        assert_eq!(t.get(t.focus()).unwrap().label(), Some("Next month"));
    }
}
