use std::{
    collections::HashMap,
    ffi::OsStr,
    sync::{Arc, Mutex},
    time::Duration,
};

use smithay::{
    backend::{
        allocator::Modifier,
        drm::{DrmDevice, DrmNode, VrrSupport},
        session::Session,
    },
    output::{Mode as WlMode, Output, PhysicalProperties},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        drm::control::{ModeTypeFlags, connector, crtc},
        wayland_server::backend::GlobalId,
    },
};
use smithay_drm_extras::{display_info, drm_scanner::DrmScanEvent};

use crate::{compositor::State, output::ModeInfo, outputlayouts::ConnectorChanges};

use super::gamma::{find_gamma, flush_gamma, read_lut};
use super::render::send_job;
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

/// Whether a drm change uevent with this `HOTPLUG` value asks for a connector scan. The
/// kernel's hotplug and connector property events carry `HOTPLUG=1`; the synthetic change a VT
/// switch triggers so udev reapplies device access does not.
pub(super) fn asks_scan(hotplug: Option<&OsStr>) -> bool {
    hotplug.is_some_and(|v| v == "1")
}

/// Scan the connectors with `probed`'s infos for the ones probed already; the rest are probed
/// now.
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
    let dev = Probed {
        drm: &d.drm,
        infos: probed,
    };
    let events = match d.scanner.scan_connectors(&dev) {
        Ok(events) => events,
        Err(e) => {
            log::warn!("connector scan: {e}");
            return;
        }
    };
    let edids: Edids = (d.scanner.connectors().values())
        .filter(|c| c.state() == connector::State::Connected)
        .filter_map(|c| Some((c.handle(), edid_properties(&d.drm, c)?)))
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
    let replaced = replaced(state, node, &events, &edids);
    let mut changes = ConnectorChanges::default();
    for (scan, (connector, crtc)) in replug(events, replaced, |(c, _)| c.handle()) {
        match crtc {
            Some(crtc) => {
                let head = Head { node, crtc };
                apply_scan(state, scan, connector, head, &edids, &mut changes);
            }
            None if scan == Scan::Connected => {
                log::warn!("{}: no free CRTC", connector_name(&connector));
            }
            None => {}
        }
    }
    for (connector, head) in unheld(state, node) {
        apply_scan(
            state,
            Scan::Connected,
            connector,
            head,
            &edids,
            &mut changes,
        );
    }
    state.connectors_changed(changes);
}

/// The monitors on a device's connected connectors as their EDIDs name them, read at the start
/// of a scan: an unplug in the scan sends a commit out, and an EDID read then would wait on it.
type Edids = HashMap<connector::Handle, PhysicalProperties>;

/// The held connectors whose monitor `replaced_monitor` finds replaced, with their new infos.
fn replaced(
    state: &State,
    node: DrmNode,
    events: &[(Scan, (connector::Info, Option<crtc::Handle>))],
    edids: &Edids,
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
        let edid = edids.get(&now.handle());
        if replaced_monitor(
            &output.physical_properties(),
            connected,
            plugged(now.handle()),
            edid,
        ) {
            log::info!("{}: another monitor took its place", output.name());
            replaced.push((now.clone(), Some(head.crtc)));
        }
    }
    replaced
}

/// Whether a held output's monitor was replaced: connected, no plug or unplug of its own in the
/// scan, and an EDID naming another monitor than `held` (any, for an output made without one).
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

/// The scan's `events` with each `replaced` connector read as an unplug and a plug in place of
/// its `Changed`. Unplugs go first, then plugs, so no step sees one monitor on two connectors.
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
    /// The connector's mode list changed while it stayed connected.
    Changed,
    Disconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScanAction {
    /// A new output, parked and put into the layout.
    Connect,
    /// A new output, parked only: the connector lists no modes yet.
    Park,
    /// Take the connector's new mode list on the output already holding the CRTC.
    Refresh,
    Disconnect,
    Ignore,
}

/// What a scan event with a CRTC does, given whether that CRTC is driven or parked.
pub(super) fn scan_action(driven: bool, parked: bool, scan: Scan, modes: bool) -> ScanAction {
    let new = if modes {
        ScanAction::Connect
    } else {
        ScanAction::Park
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
    edids: &Edids,
    changes: &mut ConnectorChanges,
) {
    let Some(b) = state.backend.as_ref() else {
        return;
    };
    let driven = b.surfaces.contains_key(&head);
    let parked = b.parked.contains_key(&head);
    match scan_action(driven, parked, scan, !connector.modes().is_empty()) {
        ScanAction::Connect => connector_connected(state, connector, head, true, edids, changes),
        ScanAction::Park => connector_connected(state, connector, head, false, edids, changes),
        ScanAction::Refresh => connector_changed(state, connector, head, edids, changes),
        ScanAction::Disconnect => connector_disconnected(state, head, changes),
        ScanAction::Ignore => {}
    }
}

/// Connected connectors with a CRTC that no output holds: one whose CRTC another output freed
/// after it was first seen, which brings no new scan event.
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

/// The device, with connectors' infos from earlier probes in place of a forced probe now.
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

/// A connector scan in steps: each connector's forced probe (an EDID read) on its own turn.
pub(super) struct Probe {
    pub(super) left: Vec<connector::Handle>,
    pub(super) infos: HashMap<connector::Handle, connector::Info>,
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

/// Park a new output for `connector` on `head`, recorded to join the layout when `into_layout`.
fn connector_connected(
    state: &mut State,
    connector: connector::Info,
    head: Head,
    into_layout: bool,
    edids: &Edids,
    changes: &mut ConnectorChanges,
) {
    let name = connector_name(&connector);
    let setting = state.config.subpixel;
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let mut props = (edids.get(&connector.handle()).cloned())
        .unwrap_or_else(|| properties_without_edid(&connector));
    let drm = crate::output::order(props.subpixel);
    props.subpixel = crate::output::subpixel(reprisekit::raster::published(setting, drm, false));
    let output = Output::new(name, props);
    crate::output::set_panel_order(&output, drm);
    set_preferred(&output, &connector);
    output
        .user_data()
        .insert_if_missing(|| OutputScreen(Screen::Monitor(head)));
    b.parked.insert(
        head,
        Parked {
            output: output.clone(),
            connector,
            vrr_capable: false,
        },
    );
    if !b.devices.is_primary(head.node) {
        log::info!(
            "{} on {}: parked; only the GPU that renders drives monitors",
            output.name(),
            head.node
        );
    } else if into_layout {
        changes.plugged(output);
    } else {
        log::debug!("{}: no modes yet; parked", output.name());
        changes.parked();
    }
}

/// The monitor on `connector` as its EDID names it; `None` when it has no EDID that parses.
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

/// Give the output holding `head` the connector's new mode list. A driven output whose mode is
/// gone takes another (`link_mode`); a parked one that had no modes is connected afresh, which
/// also takes the EDID its first probe lacked.
fn connector_changed(
    state: &mut State,
    connector: connector::Info,
    head: Head,
    edids: &Edids,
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
        let want = state.config.mode_for_output_name(&output.name());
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
            log::warn!(
                "{}: its mode is gone from the connector; taking another",
                output.name()
            );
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
    connector_connected(state, connector, head, into_layout, edids, changes);
}

pub(super) fn connector_disconnected(
    state: &mut State,
    head: Head,
    changes: &mut ConnectorChanges,
) {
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
        connector
            .modes()
            .iter()
            .position(|m| WlMode::from(*m) == mode)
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
        .chain(
            (b.parked.iter())
                .filter(|(h, _)| b.devices.is_primary(h.node))
                .map(|(_, p)| HeadState {
                    output: p.output.clone(),
                    enabled: false,
                    modes: mode_infos(&p.connector),
                    current: current(&p.output, &p.connector),
                    vrr_capable: p.vrr_capable,
                    vrr_on: false,
                }),
        )
        .collect();
    heads.sort_by_key(|h| h.output.name());
    heads
}

/// What `enable` did with a parked output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enable {
    Driven,
    /// Its display is busy or its last commit is out: `Step::Reenable` drives it once free.
    Queued,
    Refused,
}

/// Drive the parked `output` at its connector's mode `index`.
pub fn enable(state: &mut State, output: &Output, index: usize) -> Enable {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::enable(state, output, index),
        #[cfg(not(test))]
        None => return Enable::Refused,
        Some(Screen::Virtual) => return Enable::Refused,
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
    if !b.devices.is_primary(head.node) {
        log::warn!("{}: its GPU does not render; it stays off", output.name());
        return Enable::Refused;
    }
    if b.retiring.contains_key(&head) {
        log::warn!(
            "{}: its last commit has not returned; enabling it once it does",
            output.name()
        );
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
                let failed = inherit::failed_enable(inherits);
                if failed == Enable::Queued {
                    b.reenable.insert(head);
                    reset_outputs(state, head.node);
                }
                return failed;
            }
        };
    let vrr_capable = compositor
        .vrr_supported(connector)
        .is_ok_and(|v| v != VrrSupport::NotSupported);
    let vrr_on = compositor.vrr_enabled();
    let compositor = Arc::new(Mutex::new(Scanout::new(compositor)));
    let delay = b
        .delay
        .as_deref()
        .and_then(|v| commit::Delay::parse(v, &name));
    if let Some(d) = delay {
        log::warn!(
            "{name}: {} makes each commit wait {d:?}",
            commit::Delay::VAR
        );
    }
    let Some(d) = b.devices.of(head) else {
        return Enable::Refused;
    };
    let kms = Kms {
        compositor: Arc::clone(&compositor),
        fd: d.drm.device_fd().clone(),
        crtc: head.crtc,
    };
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
            commit_times: Vec::new(),
            main_commit_times: Vec::new(),
            needs_redraw: true,
            scene_changed: true,
            backdrop_changed: crate::glass::Under::Anywhere,
            pointer_only: false,
            catch_up: false,
            pointer_shown: false,
            scene_seen: 0,
            captures_owed: false,
            last_blur: None,
            asked_at: None,
            idle_scheduled: false,
            callback_timer: None,
            render_timer: None,
            frame_timer: None,
            last_flip: None,
            pace: Default::default(),
            frames: 0,
            held: 0,
            cursor_frames: 0,
            counted_from: None,
            stats: Default::default(),
            damage_seen: None,
            hw: Hw {
                unlit: true,
                unseen: true,
                gamma,
                lut,
                ..Hw::default()
            },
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

/// Reset `node` when a screen the last owner left lit belongs to no output here and to none that
/// waits to be enabled: nothing else would turn it off.
pub(super) fn clear_unclaimed(state: &mut State, node: DrmNode) {
    let Some(b) = state.backend.as_ref() else {
        return;
    };
    let lit = (b.devices.get(node)).and_then(|d| d.inherited.as_ref());
    let queued = |crtc| b.reenable.contains(&Head { node, crtc });
    if lit.is_some_and(|lit| inherit::unclaimed(lit.keys().copied(), queued)) {
        log::info!("a screen left lit has no output here: resetting the device");
        reset_outputs(state, node);
    }
}

/// A compositor for `head` at `mode`, retried with implicit modifiers when the explicit ones
/// leave no working primary plane, and whether it was. Its first frame commits the modeset,
/// or is a page flip on a CRTC that runs `mode` already (`inherit`).
fn new_compositor(
    b: &mut Backend,
    head: Head,
    mode: smithay::reexports::drm::control::Mode,
    connector: connector::Handle,
    output: &Output,
) -> Result<(Compositor, bool), String> {
    let d = b.devices.get_mut(head.node).ok_or("its GPU is gone")?;
    let mut new = |implicit: bool| {
        let surface = d
            .drm
            .create_surface(head.crtc, mode, &[connector])
            .map_err(|e| e.to_string())?;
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
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::disable(state, output),
        #[cfg(not(test))]
        None => return false,
        Some(Screen::Virtual) => return false,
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
        ..
    } = s;
    if track.busy() {
        log::info!(
            "{}: disabled with a commit out; its thread finishes it first",
            output.name()
        );
    }
    // The thread then holds the last reference: it drops the compositor (a blocking clear).
    drop(compositor);
    if let Some(h) = thread.exit() {
        b.retiring.insert(head, h);
    }
    b.parked.insert(
        head,
        Parked {
            output: output.clone(),
            connector,
            vrr_capable,
        },
    );
    for t in [render_timer, frame_timer.map(|(t, _, _)| t)]
        .into_iter()
        .flatten()
    {
        state.handle.remove(t);
    }
    state.scene.remove_output(&output);
    state.captures.output_gone(&output);
    retire_global(state, global);
    true
}

/// How long a gone output's global keeps its name, for clients to unbind it. Longer than the portal
/// lets a program go on with a share of the output (`LINGER` in crates/portal/src/shares.rs), which
/// names it by this.
const GLOBAL_HELD: Duration = Duration::from_secs(10);

/// Disable a gone output's `global` now and remove it [`GLOBAL_HELD`] later.
pub(crate) fn retire_global(state: &mut State, global: GlobalId) {
    state.dh.disable_global::<State>(global.clone());
    let dh = state.dh.clone();
    state
        .handle
        .insert_source(Timer::from_duration(GLOBAL_HELD), move |_, _, _| {
            dh.remove_global::<State>(global.clone());
            TimeoutAction::Drop
        })
        .map_err(|e| log::warn!("output global removal: {}", e.error))
        .ok();
}

pub fn set_mode(state: &mut State, output: &Output, index: usize) -> bool {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::set_mode(state, output, index),
        #[cfg(not(test))]
        None => return false,
        Some(Screen::Virtual) => return false,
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

/// Try mode `index` of driven `output` again once the display is idle (`Step::Mode`), after
/// `set_mode` refused it: backed off, given up after `MODE_TRIES`.
pub fn retry_mode(state: &mut State, output: &Output, index: usize) {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::retry_mode(state, output, index),
        #[cfg(not(test))]
        None => return,
        Some(Screen::Virtual) => return,
    };
    let Some(s) = (state.backend.as_mut()).and_then(|b| b.surfaces.get_mut(&head)) else {
        return;
    };
    let Some(&mode) = s.connector.modes().get(index) else {
        return;
    };
    log::info!(
        "{}: mode change tried again once the display is idle",
        output.name()
    );
    s.pending_mode = Some(PendingMode::new(mode));
    on_quiet(state);
}

pub fn set_vrr(state: &mut State, output: &Output, on: bool) -> bool {
    match try_vrr(state, output, on) {
        VrrSet::Done => true,
        VrrSet::Busy => {
            log::warn!(
                "output {}: display busy, adaptive sync unchanged",
                output.name()
            );
            false
        }
        VrrSet::Refused => false,
    }
}

/// What [`try_vrr`] did with a VRR change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrrSet {
    Done,
    /// A commit held the display; the same change may take once it is quiet.
    Busy,
    Refused,
}

pub fn try_vrr(state: &mut State, output: &Output, on: bool) -> VrrSet {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::try_vrr(state, output, on),
        #[cfg(not(test))]
        None => return VrrSet::Refused,
        Some(Screen::Virtual) => return VrrSet::Refused,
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
        log::warn!(
            "output {}: adaptive sync asked for, not supported",
            output.name()
        );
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

/// Whether driven `output` can run VRR, and whether it does; None for one not driven.
pub fn vrr_of(state: &State, output: &Output) -> Option<(bool, bool)> {
    let head = match screen_of(output) {
        Some(Screen::Monitor(head)) => head,
        #[cfg(test)]
        None => return super::fake::vrr_of(state, output),
        #[cfg(not(test))]
        None => return None,
        Some(Screen::Virtual) => return None,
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

/// Mark `head` off and, when the session is ours and no device reset is out, have its thread
/// clear the CRTC.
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
