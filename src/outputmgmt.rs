//! wlr-output-management-v1: publishes the outputs and applies or tests what clients ask for
//! (wlr-randr, kanshi, the Settings Display page).
//!
//! Follows niri's `src/protocols/output_management.rs` (GPL-3.0-or-later), but checks a
//! configuration against the outputs (`resolve`) before anything is applied: a test answers what an
//! apply would do, and a refused configuration changes nothing. An apply runs head by head through
//! `State::apply_head`, once modes settle (`backend::modes_settle`), or fails when it needs a
//! device while the session is off its seat.

use std::collections::HashMap;

use repriseconf::projection::Projection;
use smithay::{
    output::Output,
    reexports::{
        wayland_protocols_wlr::output_management::v1::server::{
            zwlr_output_configuration_head_v1::{self, ZwlrOutputConfigurationHeadV1},
            zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
            zwlr_output_head_v1::{self, AdaptiveSyncState, ZwlrOutputHeadV1},
            zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
            zwlr_output_mode_v1::ZwlrOutputModeV1,
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
        },
    },
    utils::Transform,
    wayland::{Dispatch2, GlobalDispatch2},
};

use crate::{
    compositor::State,
    config::VrrPolicy,
    output::{HeadRequest, ModeInfo},
};

const VERSION: u32 = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct HeadState {
    pub name: String,
    pub description: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub physical_size: (i32, i32),
    pub modes: Vec<ModeInfo>,
    pub current: Option<usize>,
    pub enabled: bool,
    /// Its [`crate::output::placed_rect`]'s: it may be shown further right or down.
    pub position: (i32, i32),
    pub transform: Transform,
    pub scale: f64,
    pub adaptive_sync: bool,
    /// Not published.
    pub vrr_capable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModeAsk {
    Keep,
    Index(usize),
    Custom(i32, i32, i32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeadAsk {
    pub enabled: bool,
    pub mode: ModeAsk,
    pub position: Option<(i32, i32)>,
    pub transform: Transform,
    pub scale: f64,
    pub adaptive_sync: bool,
}

impl HeadState {
    /// What a head object says only as it is announced: with another of these it is another head.
    fn told_once(&self) -> (&[ModeInfo], (i32, i32), [&str; 4]) {
        let names = [&self.make, &self.model, &self.serial, &self.description];
        (&self.modes, self.physical_size, names.map(String::as_str))
    }
}

impl HeadAsk {
    /// Enabling `head` with nothing set yet: what it runs, at its place.
    /// A disabled head asks no position (`State::apply_head` picks it).
    fn from_head(head: &HeadState) -> HeadAsk {
        HeadAsk {
            enabled: true,
            mode: ModeAsk::Keep,
            position: head.enabled.then_some(head.position),
            transform: head.transform,
            scale: head.scale,
            adaptive_sync: head.adaptive_sync,
        }
    }

    fn disabled(head: &HeadState) -> HeadAsk {
        HeadAsk { enabled: false, ..HeadAsk::from_head(head) }
    }
}

pub struct OutputMgmt {
    dh: DisplayHandle,
    serial: u32,
    clients: HashMap<ClientId, ClientData>,
    heads: Vec<HeadState>,
    /// Applies waiting for modes to settle, answered by `release_held`.
    held: Vec<Pending>,
    /// The display switcher's, waiting as `held` does (`State::project`).
    pub pick: Option<Projection>,
    pub trial: crate::outputtrial::Trials,
}

struct ClientData {
    manager: ZwlrOutputManagerV1,
    heads: HashMap<String, (ZwlrOutputHeadV1, Vec<ZwlrOutputModeV1>)>,
    confs: HashMap<ZwlrOutputConfigurationV1, Conf>,
}

enum Conf {
    Ongoing(Vec<(String, HeadAsk)>),
    Used,
    Cancelled,
}

impl OutputMgmt {
    pub fn new(dh: &DisplayHandle) -> OutputMgmt {
        dh.create_global::<State, ZwlrOutputManagerV1, _>(VERSION, ManagerGlobal);
        OutputMgmt {
            dh: dh.clone(),
            serial: 0,
            clients: HashMap::new(),
            heads: Vec::new(),
            held: Vec::new(),
            pick: None,
            trial: crate::outputtrial::Trials::default(),
        }
    }

    #[cfg(test)]
    pub fn head_names(&self) -> Vec<String> {
        self.heads.iter().map(|h| h.name.clone()).collect()
    }

    /// The heads as clients were last told of them.
    pub fn heads(&self) -> &[HeadState] {
        &self.heads
    }

    /// Not yet applied or tested.
    pub fn unused(&self, conf: &ZwlrOutputConfigurationV1) -> bool {
        (self.clients.values()).any(|d| d.confs.get(conf).is_some_and(|c| !matches!(c, Conf::Used)))
    }

    /// Whether an apply, a pick or a trial's put back waits for modes to settle.
    pub fn holds(&self) -> bool {
        !self.held.is_empty() || self.pick.is_some() || self.trial.waits()
    }

    /// Tells every client what changed from `self.heads` to `new`; configurations still being built
    /// are cancelled.
    fn notify(&mut self, new: Vec<HeadState>) {
        if new == self.heads {
            return;
        }
        let OutputMgmt { dh, clients, heads, .. } = self;
        for data in clients.values_mut() {
            let Some(client) = data.manager.client() else {
                continue;
            };
            for h in &new {
                match heads.iter().find(|o| o.name == h.name) {
                    Some(old) if old.told_once() == h.told_once() => send_changes(data, old, h),
                    Some(_) => {
                        finish_head(data, &h.name);
                        send_new_head(dh, &client, data, h);
                    }
                    None => send_new_head(dh, &client, data, h),
                }
            }
            for old in heads.iter() {
                if !new.iter().any(|h| h.name == old.name) {
                    finish_head(data, &old.name);
                }
            }
        }
        self.heads = new;
        self.serial = self.serial.wrapping_add(1);
        for data in self.clients.values_mut() {
            data.manager.done(self.serial);
            for (conf, state) in data.confs.iter_mut() {
                if matches!(state, Conf::Ongoing(_)) {
                    conf.cancelled();
                    *state = Conf::Cancelled;
                }
            }
        }
        for p in self.held.drain(..) {
            p.conf.cancelled();
        }
    }
}

/// Runs on every layout change.
pub fn publish(state: &mut State) {
    let heads = crate::backend::heads(state)
        .into_iter()
        .map(|h| {
            let o = &h.output;
            let props = o.physical_properties();
            HeadState {
                name: o.name(),
                description: o.description(),
                make: props.make,
                model: props.model,
                serial: props.serial_number,
                physical_size: (props.size.w, props.size.h),
                modes: h.modes,
                current: h.current,
                enabled: h.enabled,
                position: crate::output::placed_rect(o).loc.into(),
                transform: o.current_transform(),
                scale: o.current_scale().fractional_scale(),
                adaptive_sync: h.vrr_on,
                vrr_capable: h.vrr_capable,
            }
        })
        .collect();
    state.outputs_mgmt.notify(heads);
    crate::loginlink::outputs_changed(state);
    crate::projectorview::refit(state);
}

pub use repriseconf::config::MAX_POSITION;

/// At least one head stays enabled, and every enabled one lies within `MAX_POSITION`.
fn acceptable(heads: &[(bool, i32, i32)]) -> bool {
    let mut enabled = heads.iter().filter(|(on, _, _)| *on).peekable();
    enabled.peek().is_some()
        && enabled.all(|(_, x, y)| {
            (-MAX_POSITION..=MAX_POSITION).contains(x) && (-MAX_POSITION..=MAX_POSITION).contains(y)
        })
}

/// What `State::apply_head` runs, enabled heads first so the layout is never empty. None when the
/// configuration is not `acceptable`, names a gone head, asks for a mode the head lacks, or
/// adaptive sync on a head that cannot. Scale is rounded to a quarter step in 1..=4 when applied.
pub fn resolve(
    heads: &[HeadState],
    asks: &[(String, HeadAsk)],
) -> Option<Vec<(String, HeadRequest)>> {
    let mut on: Vec<(bool, i32, i32)> = heads
        .iter()
        .filter(|h| h.enabled && !asks.iter().any(|(n, _)| *n == h.name))
        .map(|h| (true, h.position.0, h.position.1))
        .collect();
    on.extend(asks.iter().map(|(_, a)| {
        let (x, y) = a.position.unwrap_or_default();
        (a.enabled, x, y)
    }));
    if !acceptable(&on) {
        return None;
    }
    let mut out = Vec::with_capacity(asks.len());
    for (name, a) in asks {
        let head = heads.iter().find(|h| h.name == *name)?;
        let mode = if !a.enabled {
            None
        } else {
            match a.mode {
                ModeAsk::Keep if head.enabled => head.current,
                ModeAsk::Keep => None,
                ModeAsk::Index(i) => Some(i).filter(|&i| i < head.modes.len()),
                ModeAsk::Custom(w, h, mhz) => Some(custom_mode(&head.modes, w, h, mhz)?),
            }
        };
        if a.enabled && mode.is_none() && !matches!(a.mode, ModeAsk::Keep) {
            return None;
        }
        if a.enabled && a.adaptive_sync && !head.vrr_capable && !head.adaptive_sync {
            return None;
        }
        out.push((
            name.clone(),
            HeadRequest {
                enabled: a.enabled,
                mode,
                position: a.position,
                transform: a.transform,
                scale: a.scale,
                adaptive_sync: (a.adaptive_sync != head.adaptive_sync)
                    .then_some(VrrPolicy::of(a.adaptive_sync)),
            },
        ));
    }
    out.sort_by_key(|(_, r)| !r.enabled);
    Some(out)
}

/// The listed mode a custom `w`x`h` at `mhz` (0: any refresh, the highest) asks for: within
/// 1 mHz, as refresh rates are rounded.
pub fn custom_mode(modes: &[ModeInfo], w: i32, h: i32, mhz: i32) -> Option<usize> {
    (modes.iter().enumerate())
        .filter(|(_, m)| m.width == w && m.height == h)
        .filter(|(_, m)| mhz == 0 || (m.refresh_mhz - mhz).abs() <= 1)
        .max_by_key(|(_, m)| m.refresh_mhz)
        .map(|(i, _)| i)
}

/// One that went through is saved as the connected set's layout (which a trial holds back). One
/// that a head refused leaves the heads as they were.
pub(crate) fn apply(state: &mut State, reqs: Vec<(String, HeadRequest)>) -> bool {
    state.save_side_by_side();
    let before = crate::outputtrial::noted(state);
    let ok = apply_unsaved(state, reqs, None);
    if ok {
        state.handle.insert_idle(|state| state.save_layout());
    } else if !crate::outputtrial::put_back_once(state, &before) {
        log::warn!("output management: the outputs could not be put back");
    }
    ok
}

/// Stops at the first failure (earlier heads stay applied), then lays out once. `panels` is given
/// for a put back, whose places count with the lid open: where the ones go that the lid held out.
pub fn apply_unsaved(
    state: &mut State,
    reqs: Vec<(String, HeadRequest)>,
    panels: Option<&[(Output, (i32, i32))]>,
) -> bool {
    let mut ok = true;
    let on: Vec<String> = (crate::backend::heads(state).iter())
        .filter(|h| h.enabled)
        .map(|h| h.output.name())
        .collect();
    let open = if panels.is_none() { state.begin_asking() } else { Vec::new() };
    state.saved_layouts.loose = reqs.iter().any(|(_, r)| r.enabled && r.position.is_none());
    for (name, req) in reqs {
        let output = crate::backend::heads(state)
            .into_iter()
            .find(|h| h.output.name() == name)
            .map(|h| h.output);
        let Some(output) = output else {
            ok = false;
            break;
        };
        if !state.apply_head(&output, &req) {
            log::warn!("output management: {name} refused its head");
            ok = false;
            break;
        }
        // A monitor turned on before it hands a panel on till now to a closed lid. One the lid held
        // out already is named as it is, not turned off.
        if !req.enabled && on.contains(&name) {
            crate::power::lid_forgets(state, &name);
        }
    }
    state.end_asking(&open);
    for (o, at) in panels.unwrap_or_default() {
        crate::output::set_placement(o, Some((*at).into()));
    }
    state.update_layout();
    ok
}

/// An applied configuration waiting for the art of the draw scales it brings
/// (`State::start_scale_warm`) or for modes to settle (`answer`).
pub struct Pending {
    reqs: Vec<(String, HeadRequest)>,
    conf: ZwlrOutputConfigurationV1,
    /// The heads' serial it was resolved against.
    serial: u32,
    /// `Trials::put_backs` then.
    put_backs: u32,
    /// Applied only while this trial is held.
    trial: Option<crate::outputtrial::proto::reprise_output_trial_v1::RepriseOutputTrialV1>,
}

/// Apply `p` once the art of any new draw scale it brings is painted off the main thread. The
/// answer follows the apply either way: only then is the outcome known.
fn apply_after_warm(state: &mut State, p: Pending) {
    if state.scale_warm.is_none() && crate::backend::quiet(state) {
        let scales =
            (p.reqs.iter()).filter(|(_, r)| r.enabled).map(|(_, r)| r.scale as f32).collect();
        state.start_scale_warm(scales);
    }
    match state.scale_warm.as_mut() {
        Some(w) => w.wait(p),
        None => answer(state, p),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Verdict {
    Cancel,
    Fail,
    Hold,
    Apply,
}

/// `current` and `asked` are heads serials. A session `away` may never come back, so what needs the
/// `device` fails instead of waiting.
fn verdict(current: u32, asked: u32, away: bool, device: bool, settle: bool) -> Verdict {
    match () {
        _ if current != asked => Verdict::Cancel,
        _ if away && device => Verdict::Fail,
        _ if away => Verdict::Apply,
        _ if !settle => Verdict::Hold,
        _ => Verdict::Apply,
    }
}

/// A head turned on or off, another mode, or adaptive sync switched. Scale, transform and position
/// alone stay on main.
fn needs_device(heads: &[HeadState], reqs: &[(String, HeadRequest)]) -> bool {
    reqs.iter().any(|(name, r)| {
        let Some(h) = heads.iter().find(|h| h.name == *name) else {
            return true;
        };
        let mode = r.mode.is_some_and(|m| Some(m) != h.current);
        r.enabled != h.enabled || (r.enabled && (mode || r.adaptive_sync.is_some()))
    })
}

pub fn answer(state: &mut State, p: Pending) {
    let t = &state.outputs_mgmt.trial;
    if p.trial.as_ref().is_some_and(|trial| !t.holds(trial)) {
        log::info!("output management: the configuration's trial has ended, it is cancelled");
        p.conf.cancelled();
        return;
    }
    if p.put_backs != t.put_backs || t.waits() {
        log::info!(
            "output management: a trial's outputs are put back first, the configuration is cancelled"
        );
        p.conf.cancelled();
        return;
    }
    let away = !crate::backend::session_active(state);
    let device = needs_device(&state.outputs_mgmt.heads, &p.reqs);
    let settle = crate::backend::modes_settle(state);
    match verdict(state.outputs_mgmt.serial, p.serial, away, device, settle) {
        Verdict::Cancel => p.conf.cancelled(),
        Verdict::Fail => {
            log::info!("output management: the session is off its seat, the configuration fails");
            p.conf.failed();
        }
        Verdict::Hold => {
            log::info!("output management: display busy or settling, the configuration waits");
            state.outputs_mgmt.held.push(p);
        }
        Verdict::Apply if apply(state, p.reqs) => p.conf.succeeded(),
        Verdict::Apply => p.conf.failed(),
    }
}

/// From `backend::on_quiet` or the session's pause. A trial's put back goes first.
pub fn release_held(state: &mut State) {
    crate::outputtrial::put_back_waiting(state);
    for p in std::mem::take(&mut state.outputs_mgmt.held) {
        match state.scale_warm.as_mut() {
            Some(w) => w.wait(p),
            None => answer(state, p),
        }
    }
    if let Some(p) = state.outputs_mgmt.pick.take() {
        state.project(p);
    }
}

pub struct ManagerGlobal;
pub struct ManagerData;
pub struct HeadData(String);
pub struct ModeData;
pub struct ConfData(u32);
/// None for a head made on a configuration that cannot take it.
pub struct ConfHeadData(Option<(ZwlrOutputConfigurationV1, String)>);

impl GlobalDispatch2<ZwlrOutputManagerV1, State> for ManagerGlobal {
    fn bind(
        &self,
        state: &mut State,
        dh: &DisplayHandle,
        client: &Client,
        manager: New<ZwlrOutputManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let manager = data_init.init(manager, ManagerData);
        let g = &mut state.outputs_mgmt;
        let mut data =
            ClientData { manager: manager.clone(), heads: HashMap::new(), confs: HashMap::new() };
        for h in &g.heads {
            send_new_head(dh, client, &mut data, h);
        }
        g.clients.insert(client.id(), data);
        manager.done(g.serial);
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "zwlr_output_manager_v1")
    }
}

impl Dispatch2<ZwlrOutputManagerV1, State> for ManagerData {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _manager: &ZwlrOutputManagerV1,
        request: zwlr_output_manager_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let g = &mut state.outputs_mgmt;
        match request {
            zwlr_output_manager_v1::Request::CreateConfiguration { id, serial } => {
                let conf = data_init.init(id, ConfData(serial));
                let Some(data) = g.clients.get_mut(&client.id()) else {
                    return;
                };
                let st = if serial == g.serial {
                    Conf::Ongoing(Vec::new())
                } else {
                    conf.cancelled();
                    Conf::Cancelled
                };
                data.confs.insert(conf, st);
            }
            zwlr_output_manager_v1::Request::Stop => {
                if let Some(data) = g.clients.remove(&client.id()) {
                    data.manager.finished();
                }
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, client: ClientId, _manager: &ZwlrOutputManagerV1) {
        state.outputs_mgmt.clients.remove(&client);
    }
}

impl Dispatch2<ZwlrOutputConfigurationV1, State> for ConfData {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        conf: &ZwlrOutputConfigurationV1,
        request: zwlr_output_configuration_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let g = &mut state.outputs_mgmt;
        let current = g.serial;
        let Some(data) = g.clients.get_mut(&client.id()) else {
            if let zwlr_output_configuration_v1::Request::EnableHead { id, .. } = request {
                data_init.init(id, ConfHeadData(None));
            }
            return;
        };
        let used = || {
            conf.post_error(
                zwlr_output_configuration_v1::Error::AlreadyUsed,
                "configuration had already been used",
            )
        };
        let configured = || {
            conf.post_error(
                zwlr_output_configuration_v1::Error::AlreadyConfiguredHead,
                "head has been already configured",
            )
        };
        match request {
            zwlr_output_configuration_v1::Request::EnableHead { id, head } => {
                let found =
                    (head.data::<HeadData>()).and_then(|d| g.heads.iter().find(|h| h.name == d.0));
                match (data.confs.get_mut(conf), found) {
                    (Some(Conf::Ongoing(asks)), Some(h)) => {
                        if asks.iter().any(|(n, _)| *n == h.name) {
                            data_init.init(id, ConfHeadData(None));
                            return configured();
                        }
                        asks.push((h.name.clone(), HeadAsk::from_head(h)));
                        data_init.init(id, ConfHeadData(Some((conf.clone(), h.name.clone()))));
                    }
                    (Some(Conf::Used), _) => {
                        data_init.init(id, ConfHeadData(None));
                        used();
                    }
                    _ => {
                        data_init.init(id, ConfHeadData(None));
                    }
                }
            }
            zwlr_output_configuration_v1::Request::DisableHead { head } => {
                let found =
                    (head.data::<HeadData>()).and_then(|d| g.heads.iter().find(|h| h.name == d.0));
                match (data.confs.get_mut(conf), found) {
                    (Some(Conf::Ongoing(asks)), Some(h)) => {
                        if asks.iter().any(|(n, _)| *n == h.name) {
                            return configured();
                        }
                        asks.push((h.name.clone(), HeadAsk::disabled(h)));
                    }
                    (Some(Conf::Used), _) => used(),
                    _ => {}
                }
            }
            zwlr_output_configuration_v1::Request::Apply
            | zwlr_output_configuration_v1::Request::Test => {
                let test = matches!(request, zwlr_output_configuration_v1::Request::Test);
                let trial = g.trial.take_cover(conf);
                let asks = match data.confs.get_mut(conf) {
                    Some(st @ Conf::Ongoing(_)) => match std::mem::replace(st, Conf::Used) {
                        Conf::Ongoing(asks) => asks,
                        _ => unreachable!("matched above"),
                    },
                    Some(Conf::Used) => return used(),
                    Some(Conf::Cancelled) | None => return,
                };
                if self.0 != current {
                    conf.cancelled();
                    return;
                }
                let Some(reqs) = resolve(&g.heads, &asks) else {
                    // A failed test is an answer.
                    if !test {
                        log::warn!(
                            "output management: configuration refused (every head off, a position past {MAX_POSITION}, an unknown mode or adaptive sync a head cannot do)"
                        );
                    }
                    conf.failed();
                    return;
                };
                if test {
                    conf.succeeded();
                    return;
                }
                let put_backs = g.trial.put_backs;
                apply_after_warm(
                    state,
                    Pending { reqs, conf: conf.clone(), serial: current, put_backs, trial },
                );
            }
            zwlr_output_configuration_v1::Request::Destroy => {
                data.confs.remove(conf);
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, client: ClientId, conf: &ZwlrOutputConfigurationV1) {
        state.outputs_mgmt.trial.take_cover(conf);
        if let Some(data) = state.outputs_mgmt.clients.get_mut(&client) {
            data.confs.remove(conf);
        }
    }
}

impl Dispatch2<ZwlrOutputConfigurationHeadV1, State> for ConfHeadData {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        conf_head: &ZwlrOutputConfigurationHeadV1,
        request: zwlr_output_configuration_head_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let Some((conf, name)) = &self.0 else {
            return;
        };
        let g = &mut state.outputs_mgmt;
        let Some(data) = g.clients.get_mut(&client.id()) else {
            return;
        };
        let modes = data.heads.get(name).map(|(_, m)| m.clone());
        let Some(Conf::Ongoing(asks)) = data.confs.get_mut(conf) else {
            return;
        };
        let Some((_, ask)) = asks.iter_mut().find(|(n, _)| n == name) else {
            return;
        };
        use zwlr_output_configuration_head_v1::{Error, Request};
        match request {
            Request::SetMode { mode } => {
                match modes.and_then(|m| m.iter().position(|x| *x == mode)) {
                    Some(i) => ask.mode = ModeAsk::Index(i),
                    None => conf_head.post_error(Error::InvalidMode, "not a mode of this head"),
                }
            }
            Request::SetCustomMode { width, height, refresh } => {
                if width <= 0 || height <= 0 || refresh < 0 {
                    conf_head.post_error(Error::InvalidCustomMode, "invalid custom mode");
                } else {
                    ask.mode = ModeAsk::Custom(width, height, refresh);
                }
            }
            Request::SetPosition { x, y } => ask.position = Some((x, y)),
            Request::SetTransform { transform } => match transform.into_result() {
                Ok(t) => ask.transform = t.into(),
                Err(_) => conf_head.post_error(Error::InvalidTransform, "unknown transform"),
            },
            Request::SetScale { scale } => {
                if scale.is_finite() && scale > 0.0 {
                    ask.scale = scale;
                } else {
                    conf_head.post_error(Error::InvalidScale, "scale is not positive");
                }
            }
            Request::SetAdaptiveSync { state } => match state {
                WEnum::Value(AdaptiveSyncState::Enabled) => ask.adaptive_sync = true,
                WEnum::Value(AdaptiveSyncState::Disabled) => ask.adaptive_sync = false,
                _ => conf_head
                    .post_error(Error::InvalidAdaptiveSyncState, "unknown adaptive sync state"),
            },
            _ => {}
        }
    }
}

impl Dispatch2<ZwlrOutputHeadV1, State> for HeadData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _head: &ZwlrOutputHeadV1,
        _request: zwlr_output_head_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        // `destroyed` forgets the head.
    }

    fn destroyed(&self, state: &mut State, client: ClientId, head: &ZwlrOutputHeadV1) {
        if let Some(data) = state.outputs_mgmt.clients.get_mut(&client)
            && data.heads.get(&self.0).is_some_and(|(h, _)| h == head)
        {
            data.heads.remove(&self.0);
        }
    }
}

crate::protocol::no_requests!(ModeData, ZwlrOutputModeV1);

fn finish_head(data: &mut ClientData, name: &str) {
    if let Some((head, modes)) = data.heads.remove(name) {
        for m in modes {
            m.finished();
        }
        head.finished();
    }
}

/// `old` and `new` agree in [`HeadState::told_once`]. One that turns on gets its whole state again.
fn send_changes(data: &ClientData, old: &HeadState, new: &HeadState) {
    let Some((head, modes)) = data.heads.get(&new.name) else {
        return;
    };
    if old.enabled != new.enabled {
        head.enabled(i32::from(new.enabled));
    }
    if new.enabled {
        let fresh = !old.enabled;
        if (fresh || old.current != new.current)
            && let Some(m) = new.current.and_then(|i| modes.get(i))
        {
            head.current_mode(m);
        }
        if fresh || old.position != new.position {
            head.position(new.position.0, new.position.1);
        }
        if fresh || old.transform != new.transform {
            head.transform(new.transform.into());
        }
        if fresh || old.scale != new.scale {
            head.scale(new.scale);
        }
    }
    if old.adaptive_sync != new.adaptive_sync || !old.vrr_capable && new.vrr_capable {
        send_adaptive_sync(head, new.adaptive_sync);
    }
}

/// Settings takes a head that never has it for one that cannot do adaptive sync.
fn send_adaptive_sync(head: &ZwlrOutputHeadV1, on: bool) {
    if head.version() >= zwlr_output_head_v1::EVT_ADAPTIVE_SYNC_SINCE {
        head.adaptive_sync(match on {
            true => AdaptiveSyncState::Enabled,
            false => AdaptiveSyncState::Disabled,
        });
    }
}

fn send_new_head(dh: &DisplayHandle, client: &Client, data: &mut ClientData, h: &HeadState) {
    let version = data.manager.version();
    let Ok(head) =
        client.create_resource::<ZwlrOutputHeadV1, _, State>(dh, version, HeadData(h.name.clone()))
    else {
        return;
    };
    data.manager.head(&head);
    head.name(h.name.clone());
    head.description(h.description.clone());
    if h.physical_size.0 > 0 && h.physical_size.1 > 0 {
        head.physical_size(h.physical_size.0, h.physical_size.1);
    }
    let mut modes = Vec::with_capacity(h.modes.len());
    for (i, m) in h.modes.iter().enumerate() {
        let Ok(mode) = client.create_resource::<ZwlrOutputModeV1, _, State>(dh, version, ModeData)
        else {
            continue;
        };
        head.mode(&mode);
        mode.size(m.width, m.height);
        if m.refresh_mhz > 0 {
            mode.refresh(m.refresh_mhz);
        }
        if m.preferred {
            mode.preferred();
        }
        if h.enabled && Some(i) == h.current {
            head.current_mode(&mode);
        }
        modes.push(mode);
    }
    head.enabled(i32::from(h.enabled));
    if h.enabled {
        head.position(h.position.0, h.position.1);
        head.transform(h.transform.into());
        head.scale(h.scale);
    }
    if version >= zwlr_output_head_v1::EVT_MAKE_SINCE {
        head.make(h.make.clone());
        head.model(h.model.clone());
        head.serial_number(h.serial.clone());
    }
    if h.vrr_capable || h.adaptive_sync {
        send_adaptive_sync(&head, h.adaptive_sync);
    }
    data.heads.insert(h.name.clone(), (head, modes));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;

    #[test]
    fn an_apply_waits_for_modes_to_settle_unless_the_heads_moved_on() {
        assert_eq!(verdict(3, 3, false, true, false), Verdict::Hold);
        assert_eq!(verdict(3, 3, false, true, true), Verdict::Apply);
        assert_eq!(verdict(4, 3, false, true, false), Verdict::Cancel);
        assert_eq!(verdict(4, 3, false, true, true), Verdict::Cancel);
    }

    #[test]
    fn off_its_seat_an_apply_fails_only_when_it_needs_the_device() {
        assert_eq!(verdict(3, 3, true, true, false), Verdict::Fail);
        assert_eq!(verdict(3, 3, true, false, false), Verdict::Apply);
        assert_eq!(verdict(4, 3, true, true, false), Verdict::Cancel, "the heads moved on");
    }

    #[test]
    fn only_a_mode_power_or_adaptive_sync_change_needs_the_device() {
        let heads = [head("A", true), head("B", false)];
        let mut r = resolve(&heads, &[ask(&heads[0])]).unwrap()[0].1.clone();
        r.scale = 2.0;
        r.position = Some((100, 0));
        r.transform = Transform::_90;
        assert!(!needs_device(&heads, &[("A".into(), r.clone())]));
        let changed = |f: fn(&mut HeadRequest)| {
            let mut r = r.clone();
            f(&mut r);
            needs_device(&heads, &[("A".into(), r)])
        };
        assert!(changed(|r| r.mode = Some(1)), "another mode");
        assert!(changed(|r| r.adaptive_sync = Some(VrrPolicy::On)), "adaptive sync on");
        assert!(changed(|r| r.enabled = false), "a driven head turned off");
        let parked = resolve(&heads, &[ask(&heads[1])]).unwrap()[0].1.clone();
        assert!(needs_device(&heads, &[("B".into(), parked)]), "a parked head turned on");
    }

    #[test]
    fn a_configuration_keeps_a_head_on_and_in_range() {
        assert!(acceptable(&[(true, 0, 0), (false, 0, 0)]));
        assert!(acceptable(&[(true, -MAX_POSITION, MAX_POSITION)]));
        assert!(!acceptable(&[(false, 0, 0), (false, 0, 0)]), "every head off");
        assert!(!acceptable(&[]), "no heads at all");
        assert!(!acceptable(&[(true, MAX_POSITION + 1, 0)]), "past the extent");
        assert!(!acceptable(&[(true, 0, i32::MIN)]), "the far end of i32");
        assert!(
            acceptable(&[(true, 0, 0), (false, i32::MAX, i32::MAX)]),
            "a disabled head's position is not looked at"
        );
    }

    fn head(name: &str, enabled: bool) -> HeadState {
        let mode =
            |width, height, hz, preferred| ModeInfo { width, height, refresh_mhz: hz, preferred };
        HeadState {
            name: name.into(),
            description: String::new(),
            make: String::new(),
            model: String::new(),
            serial: String::new(),
            physical_size: (0, 0),
            modes: vec![
                mode(1920, 1080, 60_000, true),
                mode(1280, 720, 60_000, false),
                mode(1280, 720, 50_000, false),
            ],
            current: Some(0),
            enabled,
            position: (0, 0),
            transform: Transform::Normal,
            scale: 1.0,
            adaptive_sync: false,
            vrr_capable: false,
        }
    }

    fn ask(h: &HeadState) -> (String, HeadAsk) {
        (h.name.clone(), HeadAsk::from_head(h))
    }

    #[test]
    fn turning_off_the_only_output_is_refused() {
        let heads = [head("Virtual-1", true)];
        assert!(resolve(&heads, &[("Virtual-1".into(), HeadAsk::disabled(&heads[0]))]).is_none());
        // A head left out of the configuration stays on.
        let two = [head("A", true), head("B", true)];
        assert!(resolve(&two, &[("B".into(), HeadAsk::disabled(&two[1]))]).is_some());
    }

    #[test]
    fn a_mode_must_be_one_the_head_has() {
        let heads = [head("A", true)];
        let (n, mut a) = ask(&heads[0]);
        a.mode = ModeAsk::Index(2);
        let r = resolve(&heads, &[(n.clone(), a.clone())]).expect("a listed mode");
        assert_eq!(r[0].1.mode, Some(2));
        a.mode = ModeAsk::Index(3);
        assert!(resolve(&heads, &[(n.clone(), a.clone())]).is_none());
        a.mode = ModeAsk::Custom(1280, 720, 50_000);
        assert_eq!(
            resolve(&heads, &[(n.clone(), a.clone())]).unwrap()[0].1.mode,
            Some(2),
            "a custom mode the head lists"
        );
        a.mode = ModeAsk::Custom(1280, 720, 0);
        assert_eq!(
            resolve(&heads, &[(n.clone(), a.clone())]).unwrap()[0].1.mode,
            Some(1),
            "no refresh takes the highest"
        );
        a.mode = ModeAsk::Custom(1024, 768, 60_000);
        assert!(resolve(&heads, &[(n, a)]).is_none(), "a size it lacks");
    }

    #[test]
    fn nothing_set_keeps_what_runs_and_where() {
        let mut heads = [head("A", true)];
        heads[0].current = Some(1);
        heads[0].position = (100, 0);
        let r = resolve(&heads, &[ask(&heads[0])]).unwrap();
        assert_eq!(r[0].1.mode, Some(1));
        assert_eq!(r[0].1.position, Some((100, 0)));
        // A disabled head coming back takes its configured mode and asks no position.
        let heads = [head("A", true), head("B", false)];
        let r = resolve(&heads, &[ask(&heads[1])]).unwrap();
        assert_eq!((r[0].1.mode, r[0].1.position), (None, None));
    }

    #[test]
    fn a_place_that_a_tool_sets_is_the_one_it_is_told_and_no_other_head_moves() {
        let (right, left) = ((0, 0), (-1920, 0));
        for (what, asked, told, shown) in [
            ("no place", [None, None], [0, -1920], [1920, 0]),
            ("the one below 0 at each start", [None, Some(left)], [0, -1920], [1920, 0]),
            ("both at each start", [Some(right), Some(left)], [0, -1920], [1920, 0]),
            ("to the right", [None, Some((1920, 0))], [0, 1920], [0, 1920]),
            ("swapped", [Some((0, 0)), Some((1920, 0))], [0, 1920], [0, 1920]),
            ("past the one below 0", [Some((-3840, 0)), None], [-3840, -1920], [0, 1920]),
        ] {
            let mut h = Harness::new();
            let outputs = ["DP-1", "DP-2"].map(|name| h.head(name, 1920, 1080));
            publish(&mut h.state);
            let mut apply = |asked: [Option<(i32, i32)>; 2]| {
                let heads = h.state.outputs_mgmt.heads().to_vec();
                let mut asks: Vec<_> = heads.iter().map(ask).collect();
                for ((_, a), at) in asks.iter_mut().zip(asked) {
                    a.position = at.or(a.position);
                }
                assert!(super::apply(&mut h.state, resolve(&heads, &asks).unwrap()));
                h.dispatch();
                let told: Vec<_> =
                    h.state.outputs_mgmt.heads().iter().map(|h| h.position.0).collect();
                (told, outputs.each_ref().map(|o| o.current_location().x))
            };
            assert_eq!(apply([None, Some(left)]), (vec![0, -1920], [1920, 0]));
            assert_eq!(apply(asked), (told.to_vec(), shown), "{what}");
        }
    }

    #[test]
    fn adaptive_sync_only_on_a_head_that_can() {
        let mut heads = [head("A", true)];
        let (n, mut a) = ask(&heads[0]);
        a.adaptive_sync = true;
        assert!(resolve(&heads, &[(n.clone(), a.clone())]).is_none());
        heads[0].vrr_capable = true;
        assert!(resolve(&heads, &[(n, a)]).is_some());
    }

    #[test]
    fn adaptive_sync_as_the_head_reports_it_keeps_the_policy() {
        let mut heads = [head("A", true)];
        heads[0].vrr_capable = true;
        let vrr = |heads: &[HeadState], on| {
            let (n, mut a) = ask(&heads[0]);
            a.adaptive_sync = on;
            resolve(heads, &[(n, a)]).unwrap()[0].1.adaptive_sync
        };
        assert_eq!(vrr(&heads, false), None, "off as reported");
        assert_eq!(vrr(&heads, true), Some(VrrPolicy::On));
        heads[0].adaptive_sync = true;
        assert_eq!(vrr(&heads, true), None, "on as reported");
        assert_eq!(vrr(&heads, false), Some(VrrPolicy::Off));
    }

    #[test]
    fn a_head_says_its_adaptive_sync_only_once_it_can_do_it() {
        let mut h = Harness::new();
        h.head("DP-1", 1920, 1080);
        let heard = |h: &mut Harness| {
            publish(&mut h.state);
            let mut c = h.connect();
            c.manage_outputs();
            h.roundtrip(&mut c);
            c
        };
        let mut early = heard(&mut h);
        assert_eq!(early.adaptive_sync("DP-1"), None);
        h.state.test_vrr.capable = true;
        assert_eq!(heard(&mut h).adaptive_sync("DP-1"), Some(false), "as a new head");
        h.roundtrip(&mut early);
        assert_eq!(early.adaptive_sync("DP-1"), Some(false), "as a change");
    }

    #[test]
    fn another_monitor_with_the_same_modes_is_announced_as_a_new_head() {
        let mut h = Harness::new();
        h.head("DP-1", 1920, 1080);
        publish(&mut h.state);
        let mut c = h.connect();
        c.manage_outputs();
        h.roundtrip(&mut c);
        assert_eq!(c.head_serials(), ["0"]);
        let mut heads = h.state.outputs_mgmt.heads.clone();
        heads[0].serial = "1".into();
        h.state.outputs_mgmt.notify(heads);
        h.roundtrip(&mut c);
        assert_eq!(c.head_serials(), ["1"], "the old head is finished");
    }

    #[test]
    fn a_configuration_that_a_head_refuses_leaves_every_head_as_it_was() {
        use smithay::output::Mode;
        let mut h = Harness::new();
        let heads = ["DP-1", "DP-2", "DP-3"].map(|name| h.head(name, 1920, 1080));
        heads[1].add_mode(Mode { size: (1280, 720).into(), refresh: 60_000 });
        h.state.set_in_layout(&heads[2], false);
        h.dispatch();
        let runs = |h: &Harness| -> Vec<_> {
            let heads = h.state.outputs_mgmt.heads.iter();
            heads.map(|h| (h.enabled, h.current, h.position, h.scale)).collect()
        };
        let was = runs(&h);
        let at = |x, y| crate::harness::head_at((x, y), 1.0);
        let reqs = vec![
            ("DP-3".into(), at(3840, 0)),
            ("DP-1".into(), at(0, 500)),
            ("DP-2".into(), HeadRequest { mode: Some(1), scale: 2.0, ..at(1920, 500) }),
        ];
        assert!(!apply(&mut h.state, reqs), "the harness's device takes no new mode");
        assert_eq!(runs(&h), was);
    }

    #[test]
    fn enabled_heads_go_first_and_unknown_heads_fail() {
        let heads = [head("A", true), head("B", false)];
        let r =
            resolve(&heads, &[("A".into(), HeadAsk::disabled(&heads[0])), ask(&heads[1])]).unwrap();
        assert_eq!(r.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["B", "A"]);
        assert!(resolve(&heads, &[ask(&head("C", true))]).is_none());
    }
}
