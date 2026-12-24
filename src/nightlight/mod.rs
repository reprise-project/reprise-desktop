//! The built-in night light: `[night_light]` warms the screen by night with a gamma ramp on every monitor, on top of
//! the calibration curves of the output's ICC profile (`[[outputs]] icc_profile`). An output whose gamma another
//! client holds is left to it, calibration included; one with no gamma table is tinted by a last pass (`tint`).

mod color;
pub mod schedule;
mod sun;
pub mod tint;

use std::path::{Path, PathBuf};

use reprisekit::tr;
use smithay::{
    output::Output,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
};

use crate::compositor::State;
use crate::config::{NightLightConfig, NightSchedule};
use crate::gammacontrol::{GammaControlHandler, GammaControlState};
use crate::menuview::{MenuFrom, MenuKind};
use crate::raster::Rect;
use crate::startmenu::{MenuItem, MenuStyle};
use schedule::{LocalClock, Plan};

pub use color::NEUTRAL;

const SETTINGS: [&str; 3] = ["reprise-settings", "--page", "night-light"];

/// The entries per channel a client's ramp has on an output with no gamma
/// table: the size wlr-gamma-control clients usually use.
const TINT_RAMP_SIZE: u32 = 256;

struct OutputGamma {
    output: Output,
    applied: Option<u32>,
    /// Apply again even if `applied` matches: the output came back on, or
    /// a client let go.
    dirty: bool,
    /// Said once in the log: tinted by the frame pass, or the CRTC
    /// refused the ramp.
    told_tint: bool,
    told_refused: bool,
    /// The `icc_profile` read for the output and its calibration curves.
    profile: Option<PathBuf>,
    curves: Option<reprisefs::icc::Vcgt>,
    /// The profile file's modification time and size when `curves` were read.
    stamp: Option<Stamp>,
    /// A read of `profile` is on a file job; the ramp waits for it.
    reading: bool,
    /// Stat `profile` again on the next apply and read it when it changed.
    recheck: bool,
}

/// A file's modification time (seconds, nanoseconds) and size.
type Stamp = (i64, i64, u64);

pub struct NightLight {
    cfg: NightLightConfig,
    pub paused_until: Option<i64>,
    pub kelvin: Option<u32>,
    /// When the warming now on is gone (the night's end plus its fade); None while not warming.
    warm_until: Option<i64>,
    next_start: Option<i64>,
    zone: Zone,
    told_no_place: bool,
    outputs: Vec<OutputGamma>,
    pub control: GammaControlState,
    /// The minute tick, armed while [`ticks`] holds.
    timer: Option<RegistrationToken>,
}

impl NightLight {
    pub fn new(dh: &smithay::reexports::wayland_server::DisplayHandle) -> NightLight {
        NightLight {
            cfg: NightLightConfig::default(),
            paused_until: None,
            kelvin: None,
            warm_until: None,
            next_start: None,
            zone: Zone::default(),
            told_no_place: false,
            outputs: Vec::new(),
            timer: None,
            control: GammaControlState::new::<State, _>(
                dh,
                crate::sandbox::filter("zwlr_gamma_control_manager_v1"),
            ),
        }
    }
}

pub struct Local;

impl LocalClock for Local {
    fn date(&self, t: i64) -> (i32, i32, i32) {
        let tm = reprisefs::locale::localtime(t);
        (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
    }

    fn at(&self, d: (i32, i32, i32), minute: u32) -> i64 {
        let (h, m) = ((minute / 60) as i32, (minute % 60) as i32);
        reprisefs::locale::mktime(d.0, d.1, d.2, h, m, 0)
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn to_next_minute() -> std::time::Duration {
    std::time::Duration::from_secs((60 - now().rem_euclid(60)).max(1) as u64)
}

/// Work out the first temperature. Runs once the backend drives its outputs.
pub fn setup(state: &mut State) {
    update(state);
}

/// Whether the minute tick has work: a schedule to follow, or a ramp an output has yet to take.
fn ticks(nl: &NightLight) -> bool {
    nl.cfg.enabled || nl.outputs.iter().any(|o| o.dirty)
}

/// Re-read the schedule at every minute boundary while [`ticks`] holds.
fn arm(state: &mut State) {
    if state.night.timer.is_some() || !ticks(&state.night) {
        return;
    }
    let timer =
        state
            .handle
            .insert_source(Timer::from_duration(to_next_minute()), |_, _, state| {
                update(state);
                if ticks(&state.night) {
                    TimeoutAction::ToDuration(to_next_minute())
                } else {
                    state.night.timer = None;
                    TimeoutAction::Drop
                }
            });
    match timer {
        Ok(t) => state.night.timer = Some(t),
        Err(e) => log::warn!("night light: no minute timer: {}", e.error),
    }
}

/// The time zone last looked up and its city's place.
#[derive(Default)]
pub struct Zone {
    name: Option<String>,
    place: Option<(f64, f64)>,
}

impl Zone {
    /// Where sunset is worked out for: `location` when set, else the time zone's city.
    fn place(&mut self, location: Option<(f64, f64)>) -> Option<(f64, f64)> {
        if location.is_some() {
            return location;
        }
        let zone = crate::tzcity::system_zone();
        if zone != self.name {
            self.place = zone.as_deref().and_then(crate::tzcity::coordinates);
            match (&zone, self.place) {
                (Some(z), Some((lat, lon))) => {
                    log::info!("sunset and sunrise for {z} ({lat:.2}, {lon:.2})")
                }
                (z, _) => log::info!("no coordinates for time zone {z:?}"),
            }
            self.name = zone;
        }
        self.place
    }
}

/// The plan `cfg` asks for, whether or not night light is on. Sunset without a place falls back to
/// the fixed times; `told` is whether that was said in the log already.
pub fn plan_of(cfg: &NightLightConfig, zone: &mut Zone, told: &mut bool) -> Plan {
    let fixed = Plan::Fixed {
        from: cfg.from,
        to: cfg.to,
    };
    if cfg.schedule == NightSchedule::Fixed {
        return fixed;
    }
    match zone.place(cfg.location) {
        Some((lat, lon)) => Plan::Sun { lat, lon },
        None => {
            if !*told {
                log::warn!(
                    "night light: no place to work out sunset for; set [night_light] latitude \
                     and longitude. Using the from and to times meanwhile."
                );
                *told = true;
            }
            fixed
        }
    }
}

fn plan(nl: &mut NightLight) -> Plan {
    plan_of(&nl.cfg, &mut nl.zone, &mut nl.told_no_place)
}

/// Work out the temperature for now and put it on every output that does
/// not have it yet. Also takes a changed `[night_light]` section in.
pub fn update(state: &mut State) {
    let now = now();
    let cfg = state.config.night_light.clone();
    let nl = &mut state.night;
    let before = nl.kelvin;
    let shown_before = (nl.cfg.enabled, nl.paused_until.is_some(), warming(nl));
    if cfg != nl.cfg {
        if cfg.enabled != nl.cfg.enabled || cfg.schedule != nl.cfg.schedule {
            nl.paused_until = None;
        }
        nl.cfg = cfg;
    }
    if nl.paused_until.is_some_and(|t| t <= now) {
        nl.paused_until = None;
    }
    if nl.cfg.enabled {
        let plan = plan(nl);
        let nights = schedule::nights(plan, now, &Local);
        let level = if nl.paused_until.is_some() {
            0.0
        } else {
            schedule::level(now, &nights)
        };
        let k = schedule::kelvin(level, nl.cfg.temperature);
        nl.kelvin = (k < NEUTRAL).then_some(k);
        nl.warm_until = warming(nl).then(|| schedule::pause_until(now, &nights, &Local));
        nl.next_start = schedule::next_start(now, &nights);
    } else {
        nl.kelvin = None;
        nl.warm_until = None;
        nl.next_start = None;
    }
    if nl.kelvin != before {
        match nl.kelvin {
            Some(k) => log::info!("night light: {k} K"),
            None => log::info!("night light: neutral"),
        }
    }
    let shown = (nl.cfg.enabled, nl.paused_until.is_some(), warming(nl));
    apply_all(state);
    if shown != shown_before {
        crate::displaysview::refresh(state);
        state.redraw_taskbars();
    }
    arm(state);
}

fn apply_all(state: &mut State) {
    let outputs: Vec<Output> = state.scene.outputs().to_vec();
    for o in &outputs {
        apply(state, o);
    }
}

/// [`apply_now`], then the minute tick to try again if the ramp did not go on.
fn apply(state: &mut State, output: &Output) {
    apply_now(state, output);
    arm(state);
}

/// Put the current temperature on `output` unless it has it already or a client holds its gamma.
/// A virtual screen gets none: its remote client warms its own picture.
fn apply_now(state: &mut State, output: &Output) {
    if crate::backend::is_virtual(output) || state.night.control.held(output) {
        return;
    }
    let kelvin = state.night.kelvin;
    let nl = &mut state.night;
    let i = match nl.outputs.iter().position(|o| &o.output == output) {
        Some(i) => i,
        None => {
            nl.outputs.push(OutputGamma {
                output: output.clone(),
                applied: None,
                dirty: true,
                told_tint: false,
                told_refused: false,
                profile: None,
                curves: None,
                stamp: None,
                reading: false,
                recheck: false,
            });
            nl.outputs.len() - 1
        }
    };
    let wanted = (state.config.icc_profile_for_output_name(&output.name())).map(PathBuf::from);
    let o = &mut nl.outputs[i];
    let moved = o.profile != wanted;
    if moved {
        o.profile = wanted.clone();
        (o.curves, o.stamp, o.reading) = (None, None, false);
        o.told_tint = false;
        o.dirty = true;
    }
    if let Some(path) = wanted.filter(|_| moved || std::mem::take(&mut o.recheck)) {
        o.reading = true;
        let known = o.stamp;
        let (name, out) = (output.name(), output.clone());
        let queued = state.spawn_fs_job(move || {
            let read = read_profile(&name, &path, known);
            Box::new(move |state: &mut State| profile_read(state, &out, &path, read))
        });
        if queued {
            return;
        }
        if let Some(o) = state.night.outputs.iter_mut().find(|o| &o.output == output) {
            o.reading = false;
        }
    }
    let o = &mut state.night.outputs[i];
    if o.reading || o.applied == kelvin && !o.dirty {
        return;
    }
    let took = match crate::backend::gamma_size(state, output) {
        Some(size) => {
            let ramp = ramp_for(&state.night, output, size);
            let took = crate::backend::set_gamma(state, output, ramp.as_deref());
            let o = &mut state.night.outputs[i];
            if !took && !o.told_refused {
                o.told_refused = true;
                log::warn!(
                    "night light: {} did not take the gamma ramp; trying again each minute",
                    output.name()
                );
            }
            took
        }
        None => {
            let o = &mut state.night.outputs[i];
            if (kelvin.is_some() || o.curves.is_some()) && !o.told_tint {
                o.told_tint = true;
                if o.curves.is_some() {
                    log::warn!(
                        "{} has no gamma table; its colour profile's calibration is left out",
                        output.name()
                    );
                }
                if kelvin.is_some() {
                    log::info!(
                        "night light: {} has no gamma table; tinting its frames instead",
                        output.name()
                    );
                }
            }
            let gains = kelvin.map(|k| color::whitepoint(k).map(|g| g as f32));
            if tint::set(output, gains) {
                crate::backend::schedule(state, output);
            }
            true
        }
    };
    if took {
        let o = &mut state.night.outputs[i];
        o.applied = kelvin;
        o.dirty = false;
    }
}

/// What goes into `output`'s gamma table of `size` entries: its calibration curves under the warmth
/// now; None for a straight table.
fn ramp_for(nl: &NightLight, output: &Output, size: usize) -> Option<Vec<u16>> {
    let curves = (nl.outputs.iter())
        .find(|o| &o.output == output)
        .and_then(|o| o.curves.as_ref());
    color::ramp(size, nl.kelvin, curves)
}

/// A profile read off the loop: None when its file is as `known` says, else its stamp and curves.
type Read = Option<(Option<Stamp>, Option<reprisefs::icc::Vcgt>)>;

/// Read the profile at `path` for output `name` unless its stamp is still `known`. Blocking.
fn read_profile(name: &str, path: &Path, known: Option<Stamp>) -> Read {
    use std::os::unix::fs::MetadataExt;
    let stamp = (std::fs::metadata(path).ok()).map(|m| (m.mtime(), m.mtime_nsec(), m.size()));
    if stamp.is_some() && stamp == known {
        return None;
    }
    Some((stamp, curves_of(name, path)))
}

/// A read of `output`'s profile at `path` landed: take its curves unless the profile moved since.
fn profile_read(state: &mut State, output: &Output, path: &Path, read: Read) {
    let nl = &mut state.night;
    let Some(o) = (nl.outputs.iter_mut()).find(|o| &o.output == output) else {
        return;
    };
    if o.profile.as_deref() != Some(path) || !o.reading {
        return;
    }
    o.reading = false;
    if let Some((stamp, curves)) = read {
        (o.stamp, o.curves, o.dirty) = (stamp, curves, true);
    }
    apply(state, output);
}

/// Stat every output's profile again on its next apply; a rewritten file is read anew.
pub fn recheck_profiles(state: &mut State) {
    for o in &mut state.night.outputs {
        o.recheck = true;
    }
}

/// The calibration curves of the profile at `path` for output `name`; None, said in the log, when
/// it has none or can't be read.
fn curves_of(name: &str, path: &Path) -> Option<reprisefs::icc::Vcgt> {
    match reprisefs::icc::read(path) {
        Ok(p) if p.vcgt.is_some() => {
            log::info!("{name}: colour profile {}", path.display());
            p.vcgt
        }
        Ok(_) => {
            log::info!(
                "{name}: colour profile {} has no calibration curves",
                path.display()
            );
            None
        }
        Err(e) => {
            log::warn!("{name}: colour profile {}: {e}", path.display());
            None
        }
    }
}

/// The kernel refused a gamma ramp on `output`: a client holding its gamma is told and let
/// go, and night light puts its own ramp back on its next try.
pub fn gamma_failed(state: &mut State, output: &Output) {
    if state.night.control.fail(output) {
        log::info!(
            "night light: {}'s gamma client was refused; ours goes back on",
            output.name()
        );
    }
    if let Some(o) = state.night.outputs.iter_mut().find(|o| &o.output == output) {
        o.dirty = true;
    }
    arm(state);
}

pub fn output_on(state: &mut State, output: &Output) {
    if let Some(o) = state.night.outputs.iter_mut().find(|o| &o.output == output) {
        o.dirty = true;
        o.recheck = true;
    }
    apply(state, output);
}

pub fn outputs_changed(state: &mut State) {
    let live: Vec<Output> = state.scene.outputs().to_vec();
    state.night.outputs.retain(|o| live.contains(&o.output));
    state.night.control.retain_outputs(&live);
    apply_all(state);
}

/// How long a pause from the displays cell's menu lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    Hour,
    /// Until the night now on (or the next one) is over.
    Tomorrow,
}

/// When a `pause` taken at `now` ends, given the schedule's `nights`.
fn pause_end(pause: Pause, now: i64, nights: &[(i64, i64)], clock: &dyn LocalClock) -> i64 {
    match pause {
        Pause::Hour => now + 3600,
        Pause::Tomorrow => schedule::pause_until(now, nights, clock),
    }
}

/// Pause for `pause`'s span from now; nothing while night light is off. A pause outlives a
/// reload that keeps `enabled` and `schedule`, never a restart.
pub fn pause(state: &mut State, pause: Pause) {
    let now = now();
    let nl = &mut state.night;
    if !nl.cfg.enabled {
        log::info!("night light: not enabled; nothing to pause");
        return;
    }
    let plan = plan(nl);
    let until = pause_end(pause, now, &schedule::nights(plan, now, &Local), &Local);
    nl.paused_until = Some(until);
    log::info!(
        "night light: paused until {}",
        crate::taskbar::time_text(until)
    );
    update(state);
}

pub fn resume(state: &mut State) {
    if state.night.paused_until.take().is_some() {
        log::info!("night light: resumed");
        update(state);
    }
}

/// Resume, else pause until tomorrow: the keybind and the displays panel's check box.
pub fn toggle_pause(state: &mut State) {
    if state.night.paused_until.is_some() {
        resume(state);
    } else {
        pause(state, Pause::Tomorrow);
    }
}

/// Pause (`paused` true) or resume; nothing while night light is off or already so.
pub fn set_paused(state: &mut State, paused: bool) {
    let nl = &state.night;
    if nl.cfg.enabled && nl.paused_until.is_some() != paused {
        toggle_pause(state);
    }
}

pub fn enabled(nl: &NightLight) -> bool {
    nl.cfg.enabled
}

/// Enabled, not paused, and the screen warmer than neutral now.
pub fn warming(nl: &NightLight) -> bool {
    nl.cfg.enabled && nl.paused_until.is_none() && nl.kelvin.is_some()
}

pub fn panel_night(nl: &NightLight) -> reprisekit::controls::displaypanel::Night {
    reprisekit::controls::displaypanel::Night {
        enabled: nl.cfg.enabled,
        on: nl.cfg.enabled && nl.paused_until.is_none(),
        state: panel_text(
            nl.cfg.enabled,
            nl.paused_until,
            nl.warm_until,
            nl.next_start,
        ),
    }
}

/// The text beside the panel's check box: off, the pause's end, the warming's end, else the next start.
fn panel_text(
    enabled: bool,
    paused_until: Option<i64>,
    warm_until: Option<i64>,
    next_start: Option<i64>,
) -> String {
    let time = crate::taskbar::time_text;
    if !enabled {
        return tr!("night-light-off");
    }
    match (paused_until, warm_until, next_start) {
        (Some(t), _, _) => tr!("night-light-panel-paused", time = time(t)),
        (None, Some(t), _) => tr!("night-light-panel-until", time = time(t)),
        (None, None, Some(t)) => tr!("night-light-panel-from", time = time(t)),
        (None, None, None) => String::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Pause(Pause),
    Resume,
    Settings,
}

/// The displays cell's menu rows: while paused, Resume and the time it resumes by itself; else the
/// two pauses; Settings... last. Settings... alone while night light is off.
fn menu(enabled: bool, paused_until: Option<i64>) -> (Vec<MenuItem>, Vec<Option<Row>>) {
    if !enabled {
        return (
            vec![MenuItem::item(&tr!("night-light-menu-settings"))],
            vec![Some(Row::Settings)],
        );
    }
    let (mut items, mut rows) = match paused_until {
        Some(t) => (
            vec![
                MenuItem::item(&tr!("night-light-menu-resume")),
                MenuItem::entry(tr!(
                    "night-light-menu-resumes-at",
                    time = crate::taskbar::time_text(t)
                ))
                .enabled(false),
            ],
            vec![Some(Row::Resume), None],
        ),
        None => (
            vec![
                MenuItem::item(&tr!("night-light-menu-disable-hour")),
                MenuItem::item(&tr!("night-light-menu-disable-tomorrow")),
            ],
            vec![
                Some(Row::Pause(Pause::Hour)),
                Some(Row::Pause(Pause::Tomorrow)),
            ],
        ),
    };
    items.extend([
        MenuItem::Separator,
        MenuItem::item(&tr!("night-light-menu-settings")),
    ]);
    rows.extend([None, Some(Row::Settings)]);
    (items, rows)
}

/// The displays cell's menu (`menu`), opened from `cell` (layout coordinates) on `output` on the
/// screen side of the bar.
pub fn open_menu(state: &mut State, output: &Output, cell: Rect) {
    if state.layout_box(Some(output)).width <= 0 {
        return;
    }
    let (items, rows) = menu(state.night.cfg.enabled, state.night.paused_until);
    let usable = state.usable_area(Some(output));
    let layout = MenuStyle::context_for(&state.config.theme, &items)
        .at_scale(state.draw_scale_at(Some(output)))
        .layout_in(&state.config.theme, &state.text, &items, usable);
    let (x, y) = crate::barplace::bar_popup(
        &state.bar_placement(output),
        cell,
        (layout.width, layout.height),
        usable,
    );
    state.push_menu(
        0,
        (x, y),
        layout,
        items,
        output.clone(),
        MenuKind::NightLight(rows),
        MenuFrom::Bar,
    );
    state.redraw_menu(0);
}

pub fn pick(state: &mut State, row: Row) {
    match row {
        Row::Pause(p) => pause(state, p),
        Row::Resume => resume(state),
        Row::Settings => open_settings(state),
    }
}

pub fn open_settings(state: &mut State) {
    state.spawn_argv_activated(&SETTINGS);
}

pub fn tip(nl: &NightLight) -> String {
    tip_text(nl.paused_until, nl.kelvin, nl.next_start)
}

/// The tooltip for a pause ending at `paused_until`, else the schedule's
/// `kelvin` now, else its next start.
fn tip_text(paused_until: Option<i64>, kelvin: Option<u32>, next_start: Option<i64>) -> String {
    if let Some(t) = paused_until {
        return tr!(
            "night-light-tip-paused",
            time = crate::taskbar::time_text(t)
        );
    }
    match (kelvin, next_start) {
        (Some(k), _) => tr!("night-light-tip-kelvin", kelvin = k.to_string()),
        (None, Some(t)) => tr!(
            "night-light-tip-starts",
            time = crate::taskbar::time_text(t)
        ),
        (None, None) => tr!("night-light-tip"),
    }
}

impl GammaControlHandler for State {
    fn gamma_control_state(&mut self) -> &mut GammaControlState {
        &mut self.night.control
    }

    fn gamma_size(&mut self, output: &Output) -> Option<u32> {
        crate::backend::output_power(self, output)?;
        Some(crate::backend::gamma_size(self, output).map_or(TINT_RAMP_SIZE, |s| s as u32))
    }

    fn set_gamma(&mut self, output: &Output, ramp: Option<Vec<u16>>) -> bool {
        let took = if crate::backend::gamma_size(self, output).is_some() {
            crate::backend::set_gamma(self, output, ramp.as_deref())
        } else {
            if tint::set(output, ramp.as_deref().and_then(tint::gains_of)) {
                crate::backend::schedule(self, output);
            }
            true
        };
        if ramp.is_none() {
            log::info!(
                "night light: a client let go of {}'s gamma; ours goes back on",
                output.name()
            );
            if let Some(o) = self.night.outputs.iter_mut().find(|o| &o.output == output) {
                o.applied = None;
                o.dirty = true;
            }
            apply(self, output);
        }
        took
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[MenuItem]) -> Vec<(String, bool)> {
        (items.iter())
            .map(|i| match i {
                MenuItem::Entry { label, enabled, .. } => (label.clone(), *enabled),
                _ => ("-".into(), false),
            })
            .collect()
    }

    #[test]
    fn the_menu_offers_two_pauses_then_resume_and_its_time_while_paused() {
        let (items, rows) = menu(true, None);
        assert_eq!(
            labels(&items),
            [
                ("Disable for 1 hour".into(), true),
                ("Disable until tomorrow".into(), true),
                ("-".into(), false),
                ("Settings...".into(), true),
            ]
        );
        assert_eq!(
            rows,
            [
                Some(Row::Pause(Pause::Hour)),
                Some(Row::Pause(Pause::Tomorrow)),
                None,
                Some(Row::Settings)
            ]
        );
        let (items, rows) = menu(true, Some(0));
        let shown = labels(&items);
        assert_eq!(shown[0], ("Resume Night Light".into(), true));
        assert_eq!(
            shown[1],
            (
                format!("Resumes at {}", crate::taskbar::time_text(0)),
                false
            ),
            "the resume time is a greyed row"
        );
        assert_eq!(rows[..2], [Some(Row::Resume), None]);
        assert_eq!(menu(false, None).1, [Some(Row::Settings)]);
        let bold = |(items, _): (Vec<MenuItem>, _)| {
            (items.iter()).any(|i| matches!(i, MenuItem::Entry { bold: true, .. }))
        };
        assert!(
            ![menu(true, None), menu(true, Some(0)), menu(false, None)]
                .into_iter()
                .any(bold),
            "a click on the cell opens the displays box, which is not a row, so no row is bold"
        );
    }

    #[test]
    fn an_hour_pause_ends_an_hour_on_whatever_the_schedule() {
        let nights = [(1000, 50_000)];
        assert_eq!(pause_end(Pause::Hour, 2000, &nights, &Local), 5600);
        assert_eq!(
            pause_end(Pause::Tomorrow, 2000, &nights, &Local),
            schedule::pause_until(2000, &nights, &Local)
        );
    }

    #[test]
    fn a_pause_resumes_and_outlives_a_reload_that_keeps_the_schedule() {
        let mut h = crate::harness::Harness::new();
        h.state.config.night_light.enabled = true;
        update(&mut h.state);
        pause(&mut h.state, Pause::Hour);
        let until = h.state.night.paused_until.expect("paused");
        assert!((until - now() - 3600).abs() <= 2, "an hour from now");
        h.state.config.night_light.temperature += 100;
        update(&mut h.state);
        assert_eq!(h.state.night.paused_until, Some(until), "a reload keeps it");
        resume(&mut h.state);
        assert_eq!(h.state.night.paused_until, None);
        pause(&mut h.state, Pause::Tomorrow);
        assert!(h.state.night.paused_until.is_some_and(|t| t > now()));
        h.state.config.night_light.enabled = false;
        update(&mut h.state);
        assert_eq!(h.state.night.paused_until, None, "turning it off ends it");
        pause(&mut h.state, Pause::Hour);
        assert_eq!(h.state.night.paused_until, None, "nothing pauses while off");
    }

    /// A v2 display profile whose `vcgt` table runs red 0 to 0.8, green 0 to 1, blue 0 to 0.5.
    #[test]
    fn the_minute_tick_runs_only_while_night_light_is_on() {
        let mut h = crate::harness::Harness::new();
        update(&mut h.state);
        assert!(h.state.night.timer.is_none(), "off: no tick");
        h.state.config.night_light.enabled = true;
        update(&mut h.state);
        assert!(h.state.night.timer.is_some(), "on: a tick");
        h.state.config.night_light.enabled = false;
        update(&mut h.state);
        assert!(
            !ticks(&h.state.night),
            "off again: the next tick is the last"
        );
    }

    fn calibrated() -> Vec<u8> {
        let mut vcgt = b"vcgt\0\0\0\0\0\0\0\0".to_vec();
        for v in [3u16, 2, 2, 0, 52428, 0, 65535, 0, 32767] {
            vcgt.extend_from_slice(&v.to_be_bytes());
        }
        let at = 128 + 4 + 12;
        let mut b = vec![0; 128];
        b[0..4].copy_from_slice(&((at + vcgt.len()) as u32).to_be_bytes());
        b[8] = 2;
        b[12..16].copy_from_slice(b"mntr");
        b[36..40].copy_from_slice(b"acsp");
        b.extend_from_slice(&1u32.to_be_bytes());
        b.extend_from_slice(b"vcgt");
        b.extend_from_slice(&(at as u32).to_be_bytes());
        b.extend_from_slice(&(vcgt.len() as u32).to_be_bytes());
        b.extend(vcgt);
        b
    }

    #[test]
    fn an_outputs_profile_sets_its_table_and_night_light_warms_on_top() {
        let mut h = crate::harness::Harness::new();
        let output = h.output("DP-1", 1920, 1080);
        let path = crate::harness::scratch().join("calibrated.icc");
        std::fs::write(&path, calibrated()).unwrap();
        h.state.config.outputs.push(crate::config::OutputConfig {
            name: output.name(),
            scale: Some(1.0),
            mode: None,
            adaptive_sync: None,
            transform: crate::config::Transform::Normal,
            position: None,
            primary: false,
            icc_profile: Some(path),
        });
        update(&mut h.state);
        h.state.night.kelvin = None;
        assert_eq!(
            ramp_for(&h.state.night, &output, 3),
            Some(vec![0, 26214, 52428, 0, 32767, 65535, 0, 16383, 32767]),
            "the calibration alone"
        );
        h.state.night.kelvin = Some(3400);
        let warm = ramp_for(&h.state.night, &output, 3).unwrap();
        assert_eq!(
            warm,
            color::ramp(
                3,
                Some(3400),
                Some(&reprisefs::icc::parse(&calibrated()).unwrap().vcgt.unwrap())
            )
            .unwrap()
        );
        assert_eq!(warm[2], 52428, "red keeps its calibrated end");
        assert!(
            warm[8] < 20_000,
            "blue is cut well below its calibrated 32767"
        );
        let mut flat = calibrated();
        let end = flat.len() - 2;
        flat[end..].copy_from_slice(&65535u16.to_be_bytes());
        let path = h.state.config.outputs[0].icc_profile.clone().unwrap();
        let was = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::write(&path, &flat).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(was + std::time::Duration::from_secs(1))
            .unwrap();
        recheck_profiles(&mut h.state);
        update(&mut h.state);
        h.state.night.kelvin = None;
        assert_eq!(
            ramp_for(&h.state.night, &output, 3).map(|r| r[8]),
            Some(65535),
            "the profile rewritten in place is read again"
        );

        h.state.config.outputs.clear();
        update(&mut h.state);
        h.state.night.kelvin = None;
        assert_eq!(
            ramp_for(&h.state.night, &output, 3),
            None,
            "unset: a straight table"
        );
    }

    #[test]
    fn night_light_tints_a_monitor_and_no_ramp_reaches_remote_or_standby_screens() {
        use crate::virtualout::{Kind, Spec, create, next_name};
        let mut h = crate::harness::Harness::new();
        let monitor = h.output("TEST-1", 800, 600);
        let spec = Spec {
            size: (1280, 800),
            refresh: 60_000,
            scale: 1.0,
            transform: smithay::utils::Transform::Normal,
            position: (800, 0),
        };
        let mut virtuals = Vec::new();
        for kind in [Kind::Remote, Kind::Standby] {
            let name = next_name(&h.state, kind);
            virtuals.push(create(&mut h.state, &name, spec, kind));
        }
        h.state.update_layout();
        h.dispatch();
        h.state.night.kelvin = Some(3000);
        outputs_changed(&mut h.state);
        assert!(
            tint::element(&monitor, (0, 0).into()).is_some(),
            "the monitor is warmed"
        );
        for o in &virtuals {
            assert!(
                tint::element(o, (0, 0).into()).is_none(),
                "{} keeps the desktop's own colours",
                o.name()
            );
            assert_eq!(
                GammaControlHandler::gamma_size(&mut h.state, o),
                None,
                "{} offers a gamma client no ramp",
                o.name()
            );
        }
    }

    #[test]
    fn the_panel_says_until_when_warming_paused_or_off() {
        assert_eq!(panel_text(false, None, None, None), "Off");
        assert!(panel_text(true, Some(0), None, None).starts_with("Paused until "));
        assert!(panel_text(true, None, Some(0), Some(0)).starts_with("until "));
        assert!(panel_text(true, None, None, Some(0)).starts_with("from "));
        assert_eq!(panel_text(true, None, None, None), "");
    }

    #[test]
    fn the_tip_says_pause_then_temperature_then_start() {
        assert_eq!(tip_text(None, Some(3400), None), "Night light: 3400 K");
        assert_eq!(tip_text(None, None, None), "Night light");
        let paused = tip_text(Some(0), Some(3400), None);
        assert!(
            paused.starts_with("Night light is paused until "),
            "a pause wins over the temperature: {paused}"
        );
        let later = tip_text(None, None, Some(0));
        assert!(later.starts_with("Night light starts at "), "{later}");
    }
}
