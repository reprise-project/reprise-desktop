use std::{
    collections::HashMap,
    ffi::OsStr,
    sync::{Arc, Mutex},
    time::Duration,
};

use reprisebus::sensorproxy::Orientation;
use smithay::{
    backend::{
        allocator::Modifier,
        drm::{DrmDevice, DrmNode, VrrSupport},
        session::Session,
    },
    output::{Mode as WlMode, Output, PhysicalProperties},
    reexports::{
        drm::control::{Device, ModeTypeFlags, connector, crtc, property},
        wayland_server::backend::GlobalId,
    },
    utils::Transform,
};
use smithay_drm_extras::{display_info, drm_scanner::DrmScanEvent};

use crate::{
    compositor::State,
    output::ModeInfo,
    outputlayouts::{ConnectorChanges, entry_of},
};

use super::gamma::{Gamma, find_gamma, flush_gamma, read_lut};
use super::render::send_job;
use super::reset::{Props, props};
use super::session::reset_outputs;
use super::steps::{PendingMode, gated, on_quiet, watch};
use super::{
    Backend, COLOR_FORMATS, Compositor, Head, Hw, Kms, OutputScreen, Parked, Scanout, Screen,
    Surface, Work, commit, inherit, lock, schedule, screen_of, surface_of,
};

pub struct HeadState {
    pub output: Output,
    pub enabled: bool,
    pub modes: Vec<ModeInfo>,
    pub current: Option<usize>,
    pub vrr_capable: bool,
    pub vrr_on: bool,
}

/// The kernel's hotplug and connector property events carry `HOTPLUG=1`; the synthetic change a VT
/// switch triggers, so udev reapplies device access, does not.
pub(super) fn asks_scan(hotplug: Option<&OsStr>) -> bool {
    hotplug.is_some_and(|v| v == "1")
}

/// Connectors missing from `probed` are probed now.
pub(super) fn scan_connectors(
    state: &mut State,
    node: DrmNode,
    probed: &HashMap<connector::Handle, connector::Info>,
) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    gated(b, "connector scan");
    let Some(d) = b.devices.get_mut(node) else {
        return;
    };
    let dev = Probed { drm: &d.drm, infos: probed };
    let events = match d.scanner.scan_connectors(&dev) {
        Ok(events) => events,
        Err(e) => {
            log::warn!("connector scan: {e}");
            return;
        }
    };
    let mut names = HashMap::new();
    let told: Told = (d.scanner.connectors().values())
        .filter(|c| c.state() == connector::State::Connected)
        .map(|c| (c.handle(), Monitor::read(&d.drm, c, &mut names)))
        .collect();
    let events: Vec<_> = (events.into_iter())
        .map(|event| match event {
            DrmScanEvent::Connected { connector, crtc } => (Scan::Connected, (connector, crtc)),
            DrmScanEvent::Changed { connector, crtc } => (Scan::Changed, (connector, crtc)),
            DrmScanEvent::Disconnected { connector, crtc } => {
                (Scan::Disconnected, (connector, crtc))
            }
        })
        .collect();
    b.scanning = true;
    let replaced = replaced(state, node, &events, &told);
    let mut changes = ConnectorChanges::default();
    for (scan, (connector, crtc)) in replug(events, replaced, |(c, _)| c.handle()) {
        match crtc {
            Some(crtc) => {
                let head = Head { node, crtc };
                apply_scan(state, scan, connector, head, &told, &mut changes);
            }
            None if scan == Scan::Connected => {
                log::warn!("{}: no free CRTC", connector_name(&connector));
            }
            None => {}
        }
    }
    for (connector, head) in unheld(state, node) {
        apply_scan(state, Scan::Connected, connector, head, &told, &mut changes);
    }
    state.connectors_changed(changes);
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    b.scanning = false;
    let heads: Vec<Head> = b.surfaces.keys().copied().collect();
    for head in heads {
        flush_gamma(state, head);
    }
    watch(state);
}

/// The connected monitors as read at the start of a scan: an unplug in the scan sends a commit out,
/// and a read then would wait on it.
type Told = HashMap<connector::Handle, Monitor>;

struct Monitor {
    /// None without an EDID that parses.
    edid: Option<PhysicalProperties>,
    /// False for a headset, which the kernel marks `non-desktop`.
    desktop: bool,
    /// Stands a panel upright that is mounted turned.
    turn: Transform,
}

impl Monitor {
    fn read(
        drm: &DrmDevice,
        c: &connector::Info,
        names: &mut HashMap<property::Handle, String>,
    ) -> Monitor {
        let props = props(drm.device_fd(), c.handle(), names).unwrap_or_else(|e| {
            log::warn!("{}: {e}", connector_name(c));
            Props::new()
        });
        let mounted = props.get("panel orientation").and_then(|&(prop, value)| {
            let info = drm.get_property(prop).ok()?;
            let kind = info.value_type();
            let side = kind.convert_value(value).as_enum()?.name().to_string_lossy();
            Some(upright(&side))
        });
        let desktop = props.get("non-desktop").is_none_or(|(_, value)| *value == 0);
        if !desktop {
            log::debug!("{}: a headset, left out of the desktop", connector_name(c));
        }
        Monitor { edid: edid_properties(drm, c), desktop, turn: mounted.unwrap_or_default() }
    }
}

fn replaced(
    state: &State,
    node: DrmNode,
    events: &[(Scan, (connector::Info, Option<crtc::Handle>))],
    told: &Told,
) -> Vec<(connector::Info, Option<crtc::Handle>)> {
    let Some(b) = state.backend.as_ref() else {
        return Vec::new();
    };
    let Some(d) = b.devices.get(node) else {
        return Vec::new();
    };
    let plugged = |c: connector::Handle| {
        (events.iter()).any(|(scan, (i, _))| *scan != Scan::Changed && i.handle() == c)
    };
    let held = (b.surfaces.iter().map(|(h, s)| (h, &s.output, &s.connector)))
        .chain(b.parked.iter().map(|(h, p)| (h, &p.output, &p.connector)))
        .filter(|(h, _, _)| h.node == node);
    let mut replaced = Vec::new();
    for (head, output, held) in held {
        let Some(now) = d.scanner.connectors().get(&held.handle()) else {
            continue;
        };
        let connected = now.state() == connector::State::Connected;
        let edid = told.get(&now.handle()).and_then(|m| m.edid.as_ref());
        if replaced_monitor(&output.physical_properties(), connected, plugged(now.handle()), edid) {
            log::info!("{}: another monitor took its place", output.name());
            replaced.push((now.clone(), Some(head.crtc)));
        }
    }
    replaced
}

/// Whether a held output's connector shows another monitor than `held` (any with an EDID, for an
/// output made without one) with no plug or unplug of its own in the scan.
pub(super) fn replaced_monitor(
    held: &PhysicalProperties,
    connected: bool,
    plugged: bool,
    edid: Option<&PhysicalProperties>,
) -> bool {
    fn id(p: &PhysicalProperties) -> (&str, &str, &str) {
        (&p.make, &p.model, &p.serial_number)
    }
    connected && !plugged && edid.is_some_and(|now| id(now) != id(held))
}

/// Turns each `replaced` connector's `Changed` into an unplug and a plug. Unplugs go first, so no
/// step sees one monitor on two connectors.
pub(super) fn replug<T: Clone, K: PartialEq>(
    events: Vec<(Scan, T)>,
    replaced: Vec<T>,
    key: impl Fn(&T) -> K,
) -> Vec<(Scan, T)> {
    let is_replaced = |t: &T| replaced.iter().any(|r| key(r) == key(t));
    let mut out: Vec<(Scan, T)> = (events.into_iter())
        .filter(|(scan, t)| *scan != Scan::Changed || !is_replaced(t))
        .collect();
    for r in &replaced {
        out.push((Scan::Disconnected, r.clone()));
        out.push((Scan::Connected, r.clone()));
    }
    out.sort_by_key(|(scan, _)| match scan {
        Scan::Disconnected => 0,
        Scan::Connected => 1,
        Scan::Changed => 2,
    });
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scan {
    Connected,
    /// Still connected, with another mode list.
    Changed,
    Disconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScanAction {
    /// A new output, parked and put into the layout.
    Connect,
    /// A new output, parked only: the connector lists no modes yet.
    Park,
    /// Takes the connector's new mode list.
    Refresh,
    Disconnect,
    Ignore,
}

pub(super) fn scan_action(
    driven: bool,
    parked: bool,
    scan: Scan,
    modes: bool,
    desktop: bool,
) -> ScanAction {
    let new = match modes {
        _ if !desktop => ScanAction::Ignore,
        true => ScanAction::Connect,
        false => ScanAction::Park,
    };
    match scan {
        Scan::Disconnected => ScanAction::Disconnect,
        Scan::Changed if driven || parked => ScanAction::Refresh,
        Scan::Connected | Scan::Changed if !driven && !parked => new,
        Scan::Connected | Scan::Changed => ScanAction::Ignore,
    }
}

fn apply_scan(
    state: &mut State,
    scan: Scan,
    connector: connector::Info,
    head: Head,
    told: &Told,
    changes: &mut ConnectorChanges,
) {
    let Some(b) = state.backend.as_ref() else {
        return;
    };
    let driven = b.surfaces.contains_key(&head);
    let parked = b.parked.contains_key(&head);
    let desktop = told.get(&connector.handle()).is_none_or(|m| m.desktop);
    match scan_action(driven, parked, scan, !connector.modes().is_empty(), desktop) {
        ScanAction::Connect => connector_connected(state, connector, head, true, told, changes),
        ScanAction::Park => connector_connected(state, connector, head, false, told, changes),
        ScanAction::Refresh => connector_changed(state, connector, head, told, changes),
        ScanAction::Disconnect => connector_disconnected(state, head, changes),
        ScanAction::Ignore => {}
    }
}

/// Connected connectors whose CRTC another output has freed since, which brings no new scan event.
fn unheld(state: &State, node: DrmNode) -> Vec<(connector::Info, Head)> {
    let Some(b) = state.backend.as_ref() else {
        return Vec::new();
    };
    let Some(d) = b.devices.get(node) else {
        return Vec::new();
    };
    let held = |c: connector::Handle| {
        let surfaces = b.surfaces.iter().map(|(h, s)| (h, &s.connector));
        (surfaces.chain(b.parked.iter().map(|(h, p)| (h, &p.connector))))
            .any(|(h, i)| h.node == node && i.handle() == c)
    };
    let head = |crtc| Head { node, crtc };
    d.scanner
        .connectors()
        .iter()
        .filter(|(_, info)| info.state() == connector::State::Connected)
        .filter_map(|(&handle, info)| Some((info, head(d.scanner.crtc_for_connector(&handle)?))))
        .filter(|(info, head)| {
            !b.surfaces.contains_key(head) && !b.parked.contains_key(head) && !held(info.handle())
        })
        .map(|(info, head)| (info.clone(), head))
        .collect()
}

/// Answers with the infos of earlier probes instead of a forced probe now.
struct Probed<'a> {
    drm: &'a DrmDevice,
    infos: &'a HashMap<connector::Handle, connector::Info>,
}

impl std::os::fd::AsFd for Probed<'_> {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.drm.as_fd()
    }
}

impl smithay::reexports::drm::Device for Probed<'_> {}

impl smithay::reexports::drm::control::Device for Probed<'_> {
    fn get_connector(
        &self,
        handle: connector::Handle,
        force_probe: bool,
    ) -> std::io::Result<connector::Info> {
        match self.infos.get(&handle) {
            Some(info) => Ok(info.clone()),
            None => self.drm.get_connector(handle, force_probe),
        }
    }
}

/// A connector scan in steps: each forced probe (an EDID read) gets its own turn.
pub(super) struct Probe {
    pub(super) left: Vec<connector::Handle>,
    pub(super) infos: HashMap<connector::Handle, connector::Info>,
}

/// What stands a panel upright whose `panel orientation` reads `mounted`: the side that is up, as
/// the sensor of a computer held upright names it.
pub(super) fn upright(mounted: &str) -> Transform {
    crate::autorotate::transform_for(match mounted {
        "Upside Down" => Orientation::BottomUp,
        "Left Side Up" => Orientation::LeftUp,
        "Right Side Up" => Orientation::RightUp,
        _ => Orientation::Normal,
    })
}

fn connector_name(c: &connector::Info) -> String {
    format!("{}-{}", c.interface().as_str(), c.interface_id())
}

pub(super) fn mode_infos(connector: &connector::Info) -> Vec<ModeInfo> {
    connector
        .modes()
        .iter()
        .map(|m| ModeInfo {
            width: i32::from(m.size().0),
            height: i32::from(m.size().1),
            refresh_mhz: WlMode::from(*m).refresh,
            preferred: m.mode_type().contains(ModeTypeFlags::PREFERRED),
        })
        .collect()
}

fn connector_connected(
    state: &mut State,
    connector: connector::Info,
    head: Head,
    into_layout: bool,
    told: &Told,
    changes: &mut ConnectorChanges,
) {
    let name = connector_name(&connector);
    let setting = state.config.subpixel;
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let monitor = told.get(&connector.handle());
    let mut props = (monitor.and_then(|m| m.edid.clone()))
        .unwrap_or_else(|| properties_without_edid(&connector));
    let drm = crate::output::order(props.subpixel);
    props.subpixel = crate::output::subpixel(reprisekit::raster::published(setting, drm, false));
    let output = Output::new(name, props);
    crate::output::set_panel_order(&output, drm);
    if let Some(m) = monitor {
        crate::output::set_panel_turn(&output, m.turn);
    }
    set_preferred(&output, &connector);
    output.user_data().insert_if_missing(|| OutputScreen(Screen::Monitor(head)));
    b.parked.insert(head, Parked { output: output.clone(), connector, vrr_capable: false });
    if into_layout {
        changes.plugged(output);
    } else {
        log::debug!("{}: no modes yet; parked", output.name());
        changes.parked();
    }
}

/// `None` when the monitor has no EDID that parses.
fn edid_properties(drm: &DrmDevice, connector: &connector::Info) -> Option<PhysicalProperties> {
    let info = display_info::for_connector(drm, connector.handle())?;
    let field = |f: Option<String>| f.unwrap_or_else(|| "Unknown".into());
    Some(PhysicalProperties {
        make: field(info.make()),
        model: field(info.model()),
        serial_number: field(info.serial()),
        ..properties_without_edid(connector)
    })
}

fn properties_without_edid(connector: &connector::Info) -> PhysicalProperties {
    let (w_mm, h_mm) = connector.size().unwrap_or((0, 0));
    PhysicalProperties {
        size: (w_mm as i32, h_mm as i32).into(),
        subpixel: connector.subpixel().into(),
        make: "Unknown".into(),
        model: "Unknown".into(),
        serial_number: "Unknown".into(),
    }
}

fn set_preferred(output: &Output, connector: &connector::Info) {
    if let Some(i) = crate::output::pick_mode(&mode_infos(connector), None) {
        output.set_preferred(WlMode::from(connector.modes()[i]));
    }
}

/// Gives the output on `head` the connector's new mode list. A parked one that had no modes is
/// connected afresh, which also takes the EDID its first probe lacked.
fn connector_changed(
    state: &mut State,
    connector: connector::Info,
    head: Head,
    told: &Told,
    changes: &mut ConnectorChanges,
) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    if let Some(s) = b.surfaces.get_mut(&head) {
        let output = s.output.clone();
        log::info!("{}: mode list changed", output.name());
        set_preferred(&output, &connector);
        let modes = mode_infos(&connector);
        s.connector = connector;
        let want = entry_of(&state.config.outputs, &output).and_then(|o| o.mode);
        let switch = output.current_mode().and_then(|m| {
            let current = ModeInfo {
                width: m.size.w,
                height: m.size.h,
                refresh_mhz: m.refresh,
                preferred: false,
            };
            super::links::link_mode(&modes, &current, want.as_ref())
        });
        s.pending_mode = None;
        if let Some(i) = switch {
            log::warn!("{}: its mode is gone from the connector; taking another", output.name());
            if set_mode(state, &output, i) {
                state.update_layout();
            } else {
                retry_mode(state, &output, i);
            }
        }
        crate::outputmgmt::publish(state);
        return;
    }
    if let Some(p) = b.parked.get_mut(&head) {
        if !p.connector.modes().is_empty() {
            set_preferred(&p.output, &connector);
            p.connector = connector;
            crate::outputmgmt::publish(state);
            return;
        }
        b.parked.remove(&head);
    }
    let into_layout = !connector.modes().is_empty();
    connector_connected(state, connector, head, into_layout, told, changes);
}

fn connector_disconnected(state: &mut State, head: Head, changes: &mut ConnectorChanges) {
    let Some(b) = state.backend.as_ref() else {
        return;
    };
    let driven = b.surfaces.get(&head).map(|s| s.output.clone());
    if let Some(output) = driven {
        log::info!("output {} gone", output.name());
        state.leave_layout(&output);
    }
    if let Some(b) = state.backend.as_mut()
        && b.parked.remove(&head).is_some()
    {
        changes.unplugged();
    }
}

pub fn heads(state: &State) -> Vec<HeadState> {
    let Some(b) = state.backend.as_ref() else {
        #[cfg(test)]
        return super::fake::heads(state);
        #[cfg(not(test))]
        return Vec::new();
    };
    let current = |output: &Output, connector: &connector::Info| {
        let mode = output.current_mode()?;
        connector.modes().iter().position(|m| WlMode::from(*m) == mode)
    };
    let mut heads: Vec<HeadState> = b
        .surfaces
        .values()
        .map(|s| HeadState {
            output: s.output.clone(),
            enabled: true,
            modes: mode_infos(&s.connector),
            current: current(&s.output, &s.connector),
            vrr_capable: s.vrr_capable,
            vrr_on: s.vrr_on,
        })
        .chain(b.parked.values().map(|p| HeadState {
            output: p.output.clone(),
            enabled: false,
            modes: mode_infos(&p.connector),
            current: current(&p.output, &p.connector),
            vrr_capable: p.vrr_capable,
            vrr_on: false,
        }))
        .collect();
    heads.sort_by_key(|h| h.output.name());
    heads
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enable {
    Driven,
    /// `Step::Reenable` drives it once its display is free.
    Queued,
    Refused,
}

/// `index` is into the connector's modes.
pub fn enable(state: &mut State, output: &Output, index: usize) -> Enable {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::enable(state, output, index),
        _ => return Enable::Refused,
    };
    let Some(b) = state.backend.as_mut() else {
        return Enable::Refused;
    };
    let Some(p) = b.parked.get(&head) else {
        return Enable::Refused;
    };
    let Some(&drm_mode) = p.connector.modes().get(index) else {
        return Enable::Refused;
    };
    if b.retiring.contains_key(&head) {
        log::warn!("{}: its last commit has not returned; enabling it once it does", output.name());
        b.reenable.insert(head);
        return Enable::Queued;
    }
    if !b.quiet() {
        log::warn!("{}: display busy; enabling it once quiet", output.name());
        b.reenable.insert(head);
        return Enable::Queued;
    }
    gated(b, "output enable");
    let connector = p.connector.handle();
    let inherited = (b.devices.get(head.node)).and_then(|d| d.inherited.as_ref());
    let inherits = inherited.is_some();
    let drm_mode = inherit::mode_for(inherited, head.crtc, connector, drm_mode);
    let name = output.name();
    let mode = WlMode::from(drm_mode);
    let old = output.current_mode();
    output.change_current_state(Some(mode), None, None, None);
    let (compositor, implicit_modifiers) =
        match new_compositor(b, head, drm_mode, connector, output) {
            Ok(c) => c,
            Err(e) => {
                log::warn!(
                    "{name}: cannot drive it at {}x{}@{:.3}: {e}",
                    mode.size.w,
                    mode.size.h,
                    f64::from(mode.refresh) / 1000.0
                );
                if let Some(old) = old {
                    output.change_current_state(Some(old), None, None, None);
                }
                if !inherits {
                    return Enable::Refused;
                }
                // The screens left lit on the device may be what the output conflicts with.
                b.reenable.insert(head);
                reset_outputs(state, head.node);
                return Enable::Queued;
            }
        };
    let vrr_capable =
        compositor.vrr_supported(connector).is_ok_and(|v| v != VrrSupport::NotSupported);
    let vrr_on = compositor.vrr_enabled();
    let compositor = Arc::new(Mutex::new(Scanout::new(compositor)));
    let delay = b.delay.as_deref().and_then(|v| commit::Delay::parse(v, &name));
    if let Some(d) = delay {
        log::warn!("{name}: {} makes each commit wait {d:?}", commit::Delay::VAR);
    }
    let Some(d) = b.devices.of(head) else {
        return Enable::Refused;
    };
    let kms =
        Kms { compositor: Arc::clone(&compositor), fd: d.drm.device_fd().clone(), crtc: head.crtc };
    let gamma = find_gamma(&d.drm, head.crtc);
    let lut = gamma.and_then(|g| read_lut(&d.drm, head.crtc, &g, None));
    let thread = match commit::Thread::spawn(&name, head, kms, delay, b.replies.clone()) {
        Ok(t) => t,
        Err(e) => {
            log::warn!("{name}: no commit thread: {e}");
            if let Some(old) = old {
                output.change_current_state(Some(old), None, None, None);
            }
            return Enable::Refused;
        }
    };
    let Some(p) = b.parked.remove(&head) else {
        return Enable::Refused;
    };
    let global = output.create_global::<State>(&state.dh);
    log::info!(
        "output {name} {}x{}@{:.3} scale {} {:?}",
        mode.size.w,
        mode.size.h,
        f64::from(mode.refresh) / 1000.0,
        output.current_scale().fractional_scale(),
        output.current_transform()
    );
    let mut pending = super::schedule::Pending::default();
    pending.asked.add(super::Ask::Scene);
    b.surfaces.insert(
        head,
        Surface {
            output: output.clone(),
            connector: p.connector,
            vrr_capable,
            vrr_on,
            global,
            thread,
            compositor,
            track: commit::Track::default(),
            flight: None,
            presenting: None,
            pointer_shown: false,
            scene_seen: 0,
            pending,
            last_blur: None,
            asked_at: None,
            idle_scheduled: false,
            callback_timer: None,
            render_timer: None,
            frame_timer: None,
            last_flip: None,
            pace: Default::default(),
            frames: 0,
            cursor_frames: 0,
            counted_from: None,
            stats: Default::default(),
            damage_seen: None,
            hw: Hw { unlit: true, unseen: true, gamma, lut, ..Hw::default() },
            pending_mode: None,
            plane_feedback: None,
            implicit_modifiers,
        },
    );
    b.reenable.remove(&head);
    if let Some(d) = b.devices.get_mut(head.node)
        && let Some(lit) = d.inherited.as_mut()
    {
        lit.remove(&head.crtc);
    }
    state.scene.add_output(output);
    schedule(state, output);
    Enable::Driven
}

/// Resets `node` when a screen the last owner left lit gets no output here: nothing else would turn
/// it off.
pub(super) fn clear_unclaimed(state: &mut State, node: DrmNode) {
    let Some(b) = state.backend.as_ref() else {
        return;
    };
    let lit = (b.devices.get(node)).and_then(|d| d.inherited.as_ref());
    let queued = |crtc| b.reenable.contains(&Head { node, crtc });
    if lit.is_some_and(|lit| !lit.keys().copied().all(queued)) {
        log::info!("a screen left lit has no output here: resetting the device");
        reset_outputs(state, node);
    }
}

/// Retried with implicit modifiers when the explicit ones leave no working primary plane; true when
/// it was.
fn new_compositor(
    b: &mut Backend,
    head: Head,
    mode: smithay::reexports::drm::control::Mode,
    connector: connector::Handle,
    output: &Output,
) -> Result<(Compositor, bool), String> {
    let d = b.devices.get_mut(head.node).ok_or("its GPU is gone")?;
    let mut new = |implicit: bool| {
        let surface =
            d.drm.create_surface(head.crtc, mode, &[connector]).map_err(|e| e.to_string())?;
        let formats = b
            .render_formats
            .iter()
            .copied()
            .filter(|f| !implicit || f.modifier == Modifier::Invalid);
        Compositor::new(
            output,
            surface,
            None,
            d.allocator.clone(),
            d.exporter.clone(),
            COLOR_FORMATS,
            formats,
            d.drm.cursor_size(),
            Some(d.gbm.clone()),
        )
        .map_err(|e| e.to_string())
    };
    new(false).map(|c| (c, false)).or_else(|e| {
        log::warn!("{}: {e}; trying implicit modifiers", output.name());
        new(true).map(|c| (c, true))
    })
}

pub fn disable(state: &mut State, output: &Output) -> bool {
    use smithay::reexports::drm::control::Device as _;
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::disable(state, output),
        _ => return false,
    };
    let Some(b) = state.backend.as_mut() else {
        return false;
    };
    let Some(s) = b.surfaces.remove(&head) else {
        return false;
    };
    let Surface {
        output,
        connector,
        vrr_capable,
        global,
        mut thread,
        compositor,
        track,
        render_timer,
        frame_timer,
        hw,
        ..
    } = s;
    if track.busy() {
        log::info!("{}: disabled with a commit out; its thread finishes it first", output.name());
    }
    // The thread then holds the last reference: it drops the compositor (a blocking clear).
    drop(compositor);
    if let Some(h) = thread.exit() {
        b.retiring.insert(head, h);
    }
    // The CRTC keeps its own reference to a table it still shows.
    if let (Some(Gamma::Lut { blob: Some(id), .. }), Some(d)) = (hw.gamma, b.devices.of(head)) {
        let _ = d.drm.destroy_property_blob(id);
    }
    b.parked.insert(head, Parked { output: output.clone(), connector, vrr_capable });
    for t in [render_timer, frame_timer.map(|(t, _)| t)].into_iter().flatten() {
        state.handle.remove(t);
    }
    state.scene.remove_output(&output);
    state.captures.output_gone(&output);
    retire_global(state, global);
    true
}

/// How long a gone output's global keeps its name, for clients to unbind it. Longer than a share of
/// the output goes on (`LINGER` in crates/portal/src/shares.rs), which names it by this.
const GLOBAL_HELD: Duration = Duration::from_secs(10);

pub(crate) fn retire_global(state: &mut State, global: GlobalId) {
    state.dh.disable_global::<State>(global.clone());
    let dh = state.dh.clone();
    crate::timers::once(&state.handle, GLOBAL_HELD, move |_| dh.remove_global::<State>(global));
}

pub fn set_mode(state: &mut State, output: &Output, index: usize) -> bool {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::set_mode(state, output, index),
        _ => return false,
    };
    let Some(b) = state.backend.as_mut() else {
        return false;
    };
    let quiet = b.quiet();
    let Some(s) = b.surfaces.get_mut(&head) else {
        return false;
    };
    let Some(&drm_mode) = s.connector.modes().get(index) else {
        return false;
    };
    let mode = WlMode::from(drm_mode);
    if output.current_mode() == Some(mode) {
        s.pending_mode = None;
        return true;
    }
    if !quiet || s.track.busy() {
        log::warn!("{}: display busy, mode change refused", output.name());
        return false;
    }
    if let Err(e) = lock(&s.compositor).use_mode(drm_mode) {
        log::warn!(
            "{}: mode {}x{}@{:.3} refused: {e}",
            output.name(),
            mode.size.w,
            mode.size.h,
            f64::from(mode.refresh) / 1000.0
        );
        return false;
    }
    s.pending_mode = None;
    output.change_current_state(Some(mode), None, None, None);
    log::info!(
        "output {} now {}x{}@{:.3}",
        output.name(),
        mode.size.w,
        mode.size.h,
        f64::from(mode.refresh) / 1000.0
    );
    crate::capture::constraints_changed(state, output);
    schedule(state, output);
    true
}

/// `set_mode` refused mode `index`: tries it again once the display is idle (`Step::Mode`).
pub fn retry_mode(state: &mut State, output: &Output, index: usize) {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::retry_mode(state, output, index),
        _ => return,
    };
    let Some(s) = (state.backend.as_mut()).and_then(|b| b.surfaces.get_mut(&head)) else {
        return;
    };
    let Some(&mode) = s.connector.modes().get(index) else {
        return;
    };
    log::info!("{}: mode change tried again once the display is idle", output.name());
    s.pending_mode = Some(PendingMode::new(mode));
    on_quiet(state);
}

pub fn set_vrr(state: &mut State, output: &Output, on: bool) -> bool {
    match try_vrr(state, output, on) {
        VrrSet::Done => true,
        VrrSet::Busy => {
            log::warn!("output {}: display busy, adaptive sync unchanged", output.name());
            false
        }
        VrrSet::Refused => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrrSet {
    Done,
    /// The same change may take once the display is quiet.
    Busy,
    Refused,
}

pub fn try_vrr(state: &mut State, output: &Output, on: bool) -> VrrSet {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::try_vrr(state, output, on),
        _ => return VrrSet::Refused,
    };
    let Some(b) = state.backend.as_mut() else {
        return VrrSet::Refused;
    };
    let quiet = b.quiet();
    let Some(s) = b.surfaces.get_mut(&head) else {
        return VrrSet::Refused;
    };
    if s.vrr_on == on {
        return VrrSet::Done;
    }
    if on && !s.vrr_capable {
        log::warn!("output {}: adaptive sync asked for, not supported", output.name());
        return VrrSet::Refused;
    }
    if !quiet || s.track.busy() {
        return VrrSet::Busy;
    }
    let result = lock(&s.compositor).use_vrr(on);
    match result {
        Ok(()) => {
            s.vrr_on = on;
            VrrSet::Done
        }
        Err(e) => {
            log::warn!("output {}: adaptive sync: {e:?}", output.name());
            VrrSet::Refused
        }
    }
}

/// Whether driven `output` can run VRR, and whether it does.
pub fn vrr_of(state: &State, output: &Output) -> Option<(bool, bool)> {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::vrr_of(state, output),
        _ => return None,
    };
    let s = state.backend.as_ref()?.surfaces.get(&head)?;
    Some((s.vrr_capable, s.vrr_on))
}

pub fn set_output_power(state: &mut State, output: &Output, on: bool) -> bool {
    let Some((b, head)) = surface_of(state, output) else {
        #[cfg(test)]
        return super::fake::set_power(state, output, on);
        #[cfg(not(test))]
        return false;
    };
    let Some(s) = b.surfaces.get_mut(&head) else {
        return false;
    };
    if s.hw.off != on {
        return true;
    }
    if on {
        s.hw.off = false;
        s.track.power_on();
        s.hw.unlit = true;
        s.hw.link_tries = 0;
        log::info!("{}: power on", output.name());
        flush_gamma(state, head);
        schedule(state, output);
        return true;
    }
    if !s.track.power_off() {
        s.hw.off = true;
        log::info!("{}: power off once its commit is done", output.name());
        return true;
    }
    let off = power_off(state, head);
    watch(state);
    off
}

/// Marks `head` off and, when the session is ours, clears its CRTC on its thread.
pub(super) fn power_off(state: &mut State, head: Head) -> bool {
    let Some(b) = state.backend.as_mut() else {
        return false;
    };
    // During the device reset, `device_reset_done` clears an output the reset left lit.
    let resetting = b.devices.of(head).is_some_and(|d| d.reset.track.busy());
    let active = b.session.is_active() && !resetting;
    let Some(s) = b.surfaces.get_mut(&head) else {
        return false;
    };
    if active {
        send_job(s, commit::Kind::Clear, Work::None);
    }
    s.hw.off = true;
    s.callback_timer = None;
    log::info!("{}: power off", s.output.name());
    true
}

pub fn output_power(state: &State, output: &Output) -> Option<bool> {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::power_of(state, output),
        _ => return None,
    };
    let s = state.backend.as_ref()?.surfaces.get(&head)?;
    Some(!s.hw.off)
}
