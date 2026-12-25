//! Output heads as wlr-output-management describes them, and the pure state machine behind the
//! protocol: events come in as [`In`], [`Model`] answers with [`Out`]. `outputmgmt.rs` puts it on
//! the wire.
//!
//! One configuration is in flight at a time, built against the last `done` serial and naming every
//! head: a disabled one stays disabled, an enabled one keeps what the request does not set. One
//! cancelled because the outputs changed under it goes again with the new serial, [`TRIES`] sends
//! at most.
//!
//! A configuration on trial (`reprise_output_trial_v1`) is sent, covered ([`Configure::cover`]),
//! only once its trial is held. A refused trial fails it unsent. One cancelled goes again only
//! while its trial is held, so it cannot land outside its trial.

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeadMode {
    pub width: i32,
    pub height: i32,
    /// In mHz; 0 when the compositor did not say.
    pub refresh_mhz: i32,
    pub preferred: bool,
}

impl HeadMode {
    /// Whether `other` is the same size and refresh, preferred or not.
    pub fn same(&self, other: &HeadMode) -> bool {
        (self.width, self.height, self.refresh_mhz)
            == (other.width, other.height, other.refresh_mhz)
    }
}

pub use repriseconf::config::Transform;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdaptiveSync {
    #[default]
    Unsupported,
    Off,
    On,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    /// The connector, "DP-1", which `[[outputs]] name` matches.
    pub name: String,
    pub description: String,
    /// Empty when the compositor did not say.
    pub make: String,
    pub model: String,
    pub serial: String,
    /// In the compositor's order.
    pub modes: Vec<HeadMode>,
    /// Which of `modes` runs; None on a disabled head or a custom mode.
    pub current: Option<usize>,
    pub enabled: bool,
    pub position: (i32, i32),
    pub transform: Transform,
    pub scale: f64,
    pub adaptive_sync: AdaptiveSync,
}

impl Head {
    /// None when `current` is unset or not in `modes`.
    pub fn current_mode(&self) -> Option<HeadMode> {
        self.current.and_then(|i| self.modes.get(i)).copied()
    }

    /// What it runs as a configuration that puts it back.
    pub fn state(&self) -> HeadConfig {
        HeadConfig {
            enabled: Some(self.enabled),
            mode: self.current_mode(),
            transform: Some(self.transform),
            scale: Some(self.scale),
            adaptive_sync: None,
            position: Some(self.position),
        }
    }
}

/// What to set on a head; a None keeps what it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeadConfig {
    /// Some(false) turns the head off and the rest is ignored.
    pub enabled: Option<bool>,
    pub mode: Option<HeadMode>,
    pub transform: Option<Transform>,
    pub scale: Option<f64>,
    pub adaptive_sync: Option<bool>,
    /// Top-left in the layout.
    pub position: Option<(i32, i32)>,
}

pub type HeadSet = Vec<(String, HeadConfig)>;

/// What a program asked for during one event (`Ctx::configure_head`), each configuration with the
/// number its answer carries.
#[derive(Debug, Default)]
pub struct HeadRequests {
    next: u32,
    asked: Vec<(u32, HeadSet)>,
    trial: Vec<TrialAsk>,
}

/// Through `reprise_output_trial_v1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialAsk {
    /// Configuration `serial` is sent once the trial is held.
    Begin {
        serial: u32,
        seconds: u32,
    },
    Keep,
    Revert,
}

/// For `Event::TrialEnded`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialEnd {
    Kept,
    /// On revert, or when the seconds ran out.
    Reverted,
    /// The outputs could not be put back.
    Failed,
}

impl HeadRequests {
    pub fn configure(&mut self, name: &str, cfg: HeadConfig) -> u32 {
        self.configure_all(vec![(name.to_string(), cfg)])
    }

    /// One configuration for every head in `heads`; returns its number.
    pub fn configure_all(&mut self, heads: HeadSet) -> u32 {
        self.next = self.next.wrapping_add(1);
        self.asked.push((self.next, heads));
        self.next
    }

    /// [`configure_all`](Self::configure_all), sent once a trial of `seconds` is held: the
    /// compositor puts the outputs back unless [`keep_trial`](Self::keep_trial) comes first. A
    /// refused trial, or none offered, fails the configuration unsent.
    pub fn configure_on_trial(&mut self, heads: HeadSet, seconds: u32) -> u32 {
        let serial = self.configure_all(heads);
        self.trial.push(TrialAsk::Begin { serial, seconds });
        serial
    }

    pub fn keep_trial(&mut self) {
        self.trial.push(TrialAsk::Keep);
    }

    /// The outputs go back as they ran when the trial began.
    pub fn revert_trial(&mut self) {
        self.trial.push(TrialAsk::Revert);
    }

    pub fn take(&mut self) -> Vec<(u32, HeadSet)> {
        std::mem::take(&mut self.asked)
    }

    pub fn take_trial(&mut self) -> Vec<TrialAsk> {
        std::mem::take(&mut self.trial)
    }
}

pub type ObjId = u32;

/// A protocol event, its objects by id.
#[derive(Clone, Debug, PartialEq)]
pub enum In {
    Head(ObjId),
    Name(ObjId, String),
    Description(ObjId, String),
    Make(ObjId, String),
    Model(ObjId, String),
    SerialNumber(ObjId, String),
    /// A head, then its new mode.
    Mode(ObjId, ObjId),
    ModeSize(ObjId, i32, i32),
    ModeRefresh(ObjId, i32),
    ModePreferred(ObjId),
    ModeFinished(ObjId),
    Enabled(ObjId, bool),
    /// A head, then the mode it runs.
    CurrentMode(ObjId, ObjId),
    Position(ObjId, i32, i32),
    Transform(ObjId, u32),
    Scale(ObjId, f64),
    AdaptiveSync(ObjId, bool),
    HeadFinished(ObjId),
    Done(u32),
    /// A configuration's answer, by its [`Configure::id`].
    Succeeded(u32),
    Failed(u32),
    Cancelled(u32),
    /// The answer to [`Out::BeginTrial`].
    TrialStarted,
    /// It was refused: another trial is held, or the compositor offers none.
    TrialRefused,
    /// The trial begun for configuration `serial` ended.
    TrialEnded {
        serial: u32,
        end: TrialEnd,
    },
}

/// `enable_head`, with these set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConfigHead {
    pub mode: Option<ObjId>,
    pub transform: Option<Transform>,
    pub scale: Option<f64>,
    pub adaptive_sync: Option<bool>,
    pub position: Option<(i32, i32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Configure {
    /// [`In::Succeeded`] and the like carry it.
    pub id: u32,
    /// The `done` serial it is built against.
    pub serial: u32,
    /// Applied only while the trial last begun is held.
    pub cover: bool,
    /// Every head, `None` to disable it.
    pub heads: Vec<(ObjId, Option<ConfigHead>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Heads(Vec<Head>),
    Applied {
        serial: u32,
        ok: bool,
    },
    Configure(Configure),
    /// For configuration `serial`; answered by `In::TrialStarted` or `In::TrialRefused`.
    BeginTrial {
        serial: u32,
        seconds: u32,
    },
    TrialEnded(TrialEnd),
}

/// How often a cancelled configuration is sent before it counts as failed.
const TRIES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
enum OnTrial {
    No,
    /// Begin a trial of these seconds first.
    Begin(u32),
    /// Its trial began.
    Covered,
}

#[derive(Clone, Debug, PartialEq)]
struct Apply {
    serial: u32,
    heads: HeadSet,
    tries: u8,
    trial: OnTrial,
}

#[derive(Clone, Debug, Default)]
struct Draft {
    /// [`Model::snapshot`] fills in `modes` and `current`.
    head: Head,
    modes: Vec<ObjId>,
    current: Option<ObjId>,
}

#[derive(Debug, Default)]
pub struct Model {
    heads: Vec<(ObjId, Draft)>,
    modes: Vec<(ObjId, HeadMode)>,
    serial: Option<u32>,
    queue: VecDeque<Apply>,
    flight: Option<(u32, Apply)>,
    /// Waits for the trial [`Out::BeginTrial`] asked for.
    begun: Option<Apply>,
    /// A configuration serial: only this trial's end reaches the program.
    newest_trial: Option<u32>,
    /// The configuration serial of the trial held, from `started` to its end.
    held_trial: Option<u32>,
    next_id: u32,
}

impl Model {
    fn on_head(&mut self, h: ObjId, set: impl FnOnce(&mut Draft)) {
        if let Some((_, d)) = self.heads.iter_mut().find(|(id, _)| *id == h) {
            set(d);
        }
    }

    fn on_mode(&mut self, m: ObjId, set: impl FnOnce(&mut HeadMode)) {
        if let Some((_, md)) = self.modes.iter_mut().find(|(id, _)| *id == m) {
            set(md);
        }
    }

    fn mode_of(&self, m: ObjId) -> Option<HeadMode> {
        self.modes.iter().find(|(id, _)| *id == m).map(|(_, md)| *md)
    }

    pub fn event(&mut self, ev: In) -> Vec<Out> {
        let mut out = Vec::new();
        match ev {
            In::Head(h) => self.heads.push((h, Draft::default())),
            In::Name(h, s) => self.on_head(h, |d| d.head.name = s),
            In::Description(h, s) => self.on_head(h, |d| d.head.description = s),
            In::Make(h, s) => self.on_head(h, |d| d.head.make = s),
            In::Model(h, s) => self.on_head(h, |d| d.head.model = s),
            In::SerialNumber(h, s) => self.on_head(h, |d| d.head.serial = s),
            In::Mode(h, m) => {
                self.modes.push((m, HeadMode::default()));
                self.on_head(h, |d| d.modes.push(m));
            }
            In::ModeSize(m, w, h) => self.on_mode(m, |md| (md.width, md.height) = (w, h)),
            In::ModeRefresh(m, r) => self.on_mode(m, |md| md.refresh_mhz = r),
            In::ModePreferred(m) => self.on_mode(m, |md| md.preferred = true),
            In::ModeFinished(m) => {
                self.modes.retain(|(id, _)| *id != m);
                for (_, d) in &mut self.heads {
                    d.modes.retain(|id| *id != m);
                    if d.current == Some(m) {
                        d.current = None;
                    }
                }
            }
            In::Enabled(h, on) => self.on_head(h, |d| d.head.enabled = on),
            In::CurrentMode(h, m) => self.on_head(h, |d| d.current = Some(m)),
            In::Position(h, x, y) => self.on_head(h, |d| d.head.position = (x, y)),
            In::Transform(h, t) => self.on_head(h, |d| d.head.transform = Transform::from_wl(t)),
            In::Scale(h, s) => self.on_head(h, |d| d.head.scale = s),
            In::AdaptiveSync(h, on) => self.on_head(h, |d| {
                d.head.adaptive_sync = match on {
                    true => AdaptiveSync::On,
                    false => AdaptiveSync::Off,
                };
            }),
            In::HeadFinished(h) => self.heads.retain(|(id, _)| *id != h),
            In::Done(serial) => {
                self.serial = Some(serial);
                self.pump(&mut out);
                out.push(Out::Heads(self.snapshot()));
            }
            In::Succeeded(id) => self.answered(id, true, &mut out),
            In::Failed(id) => self.answered(id, false, &mut out),
            In::Cancelled(id) => self.cancelled(id, &mut out),
            In::TrialStarted => {
                if let Some(job) = self.begun.take() {
                    self.held_trial = Some(job.serial);
                    self.queue.push_front(job);
                    self.pump(&mut out);
                }
            }
            In::TrialRefused => {
                if let Some(Apply { serial, .. }) = self.begun.take() {
                    out.push(Out::Applied { serial, ok: false });
                    self.pump(&mut out);
                }
            }
            In::TrialEnded { serial, end } => {
                self.held_trial.take_if(|s| *s == serial);
                if self.newest_trial == Some(serial) {
                    out.push(Out::TrialEnded(end));
                }
            }
        }
        out
    }

    /// Answered as `serial`.
    pub fn configure(&mut self, serial: u32, name: &str, cfg: HeadConfig) -> Vec<Out> {
        self.configure_all(serial, vec![(name.to_string(), cfg)])
    }

    /// One configuration for every head in `heads`, answered as `serial`.
    pub fn configure_all(&mut self, serial: u32, heads: HeadSet) -> Vec<Out> {
        self.queue_apply(serial, heads, OnTrial::No)
    }

    fn queue_apply(&mut self, serial: u32, heads: HeadSet, trial: OnTrial) -> Vec<Out> {
        self.queue.push_back(Apply { serial, heads, tries: 0, trial });
        let mut out = Vec::new();
        self.pump(&mut out);
        out
    }

    /// Sent only once a trial of `seconds` is held.
    pub fn configure_on_trial(&mut self, serial: u32, heads: HeadSet, seconds: u32) -> Vec<Out> {
        self.newest_trial = Some(serial);
        self.queue_apply(serial, heads, OnTrial::Begin(seconds))
    }

    /// The manager is gone: fails every request, oldest first, ends the trial held as failed (no
    /// end comes for it), and announces no heads. Leaves the model empty.
    pub fn finish(&mut self) -> Vec<Out> {
        let jobs = self.flight.take().map(|(_, j)| j).into_iter();
        let mut out: Vec<Out> = jobs
            .chain(self.begun.take())
            .chain(self.queue.drain(..))
            .map(|j| Out::Applied { serial: j.serial, ok: false })
            .collect();
        if let Some(s) = self.held_trial.take()
            && self.newest_trial == Some(s)
        {
            out.push(Out::TrialEnded(TrialEnd::Failed));
        }
        self.heads.clear();
        self.modes.clear();
        self.serial = None;
        out.push(Out::Heads(Vec::new()));
        out
    }

    fn pump(&mut self, out: &mut Vec<Out>) {
        while self.flight.is_none() && self.begun.is_none() {
            let Some(serial) = self.serial else {
                return;
            };
            let Some(mut job) = self.queue.pop_front() else {
                return;
            };
            if let OnTrial::Begin(seconds) = job.trial {
                job.trial = OnTrial::Covered;
                out.push(Out::BeginTrial { serial: job.serial, seconds });
                self.begun = Some(job);
                return;
            }
            match self.build(&job, serial) {
                Some(c) => {
                    self.flight = Some((c.id, job));
                    out.push(Out::Configure(c));
                }
                None => out.push(Out::Applied { serial: job.serial, ok: false }),
            }
        }
    }

    /// None when a head or mode of `job` is gone.
    fn build(&mut self, job: &Apply, serial: u32) -> Option<Configure> {
        let sets: Vec<(ObjId, Option<ConfigHead>)> = (job.heads.iter())
            .map(|(name, cfg)| {
                let (id, d) = self.heads.iter().find(|(_, d)| d.head.name == *name)?;
                if cfg.enabled == Some(false) {
                    return Some((*id, None));
                }
                let mode = match cfg.mode {
                    None => None,
                    Some(want) => Some(
                        *d.modes
                            .iter()
                            .find(|m| self.mode_of(**m).is_some_and(|x| x.same(&want)))?,
                    ),
                };
                let set = ConfigHead {
                    mode,
                    transform: cfg.transform,
                    scale: cfg.scale,
                    adaptive_sync: cfg.adaptive_sync,
                    position: cfg.position,
                };
                Some((*id, Some(set)))
            })
            .collect::<Option<_>>()?;
        self.next_id = self.next_id.wrapping_add(1);
        let heads = self
            .heads
            .iter()
            .map(|(id, d)| {
                let part = if let Some((_, set)) = sets.iter().find(|(t, _)| t == id) {
                    *set
                } else if d.head.enabled {
                    Some(ConfigHead::default())
                } else {
                    None
                };
                (*id, part)
            })
            .collect();
        Some(Configure { id: self.next_id, serial, cover: job.trial == OnTrial::Covered, heads })
    }

    fn answered(&mut self, id: u32, ok: bool, out: &mut Vec<Out>) {
        if let Some((_, job)) = self.flight.take_if(|(f, _)| *f == id) {
            out.push(Out::Applied { serial: job.serial, ok });
            self.pump(out);
        }
    }

    /// Goes again, unless it was sent [`TRIES`] times or its trial is over.
    fn cancelled(&mut self, id: u32, out: &mut Vec<Out>) {
        let Some((_, mut job)) = self.flight.take_if(|(f, _)| *f == id) else {
            return;
        };
        let over = job.trial == OnTrial::Covered && self.held_trial != Some(job.serial);
        job.tries += 1;
        if job.tries < TRIES && !over {
            self.queue.push_front(job);
        } else {
            out.push(Out::Applied { serial: job.serial, ok: false });
        }
        self.pump(out);
    }

    fn snapshot(&self) -> Vec<Head> {
        self.heads
            .iter()
            .map(|(_, d)| {
                let ids: Vec<ObjId> =
                    d.modes.iter().copied().filter(|m| self.mode_of(*m).is_some()).collect();
                let mut h = d.head.clone();
                h.modes = ids.iter().filter_map(|m| self.mode_of(*m)).collect();
                h.current = d
                    .current
                    .filter(|_| d.head.enabled)
                    .and_then(|c| ids.iter().position(|m| *m == c));
                h
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(width: i32, height: i32, refresh_mhz: i32) -> HeadMode {
        HeadMode { width, height, refresh_mhz, preferred: false }
    }

    fn feed(m: &mut Model, evs: Vec<In>) -> Vec<Out> {
        evs.into_iter().flat_map(|e| m.event(e)).collect()
    }

    /// Head 10, "DP-1", on mode 11 (1920x1080@60) of 11 and 12 (1280x720@60).
    fn dp1() -> Vec<In> {
        vec![
            In::Head(10),
            In::Name(10, "DP-1".into()),
            In::Make(10, "Dell Inc.".into()),
            In::Model(10, "DELL U2412M".into()),
            In::SerialNumber(10, "0G8VT".into()),
            In::Mode(10, 11),
            In::ModeSize(11, 1920, 1080),
            In::ModeRefresh(11, 60_000),
            In::ModePreferred(11),
            In::Mode(10, 12),
            In::ModeSize(12, 1280, 720),
            In::ModeRefresh(12, 60_000),
            In::Enabled(10, true),
            In::CurrentMode(10, 11),
            In::Position(10, 0, 0),
            In::Transform(10, 0),
            In::Scale(10, 1.0),
        ]
    }

    fn two_more() -> Vec<In> {
        vec![
            In::Head(20),
            In::Name(20, "HDMI-A-1".into()),
            In::Enabled(20, true),
            In::Head(30),
            In::Name(30, "DP-2".into()),
            In::Enabled(30, false),
        ]
    }

    #[test]
    fn a_done_announces_the_heads_with_their_modes() {
        let mut m = Model::default();
        assert_eq!(feed(&mut m, dp1()), vec![], "nothing before done");
        let out = m.event(In::Done(5));
        assert_eq!(
            out,
            vec![Out::Heads(vec![Head {
                name: "DP-1".into(),
                description: String::new(),
                make: "Dell Inc.".into(),
                model: "DELL U2412M".into(),
                serial: "0G8VT".into(),
                modes: vec![
                    HeadMode { preferred: true, ..mode(1920, 1080, 60_000) },
                    mode(1280, 720, 60_000),
                ],
                current: Some(0),
                enabled: true,
                position: (0, 0),
                transform: Transform::Normal,
                scale: 1.0,
                adaptive_sync: AdaptiveSync::Unsupported,
            }])],
        );
    }

    #[test]
    fn a_head_that_says_nothing_of_adaptive_sync_cannot_do_it() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        for (said, want) in [
            (None, AdaptiveSync::Unsupported),
            (Some(false), AdaptiveSync::Off),
            (Some(true), AdaptiveSync::On),
        ] {
            feed(&mut m, said.map(|on| In::AdaptiveSync(10, on)).into_iter().collect());
            let out = m.event(In::Done(5));
            let [Out::Heads(h)] = out.as_slice() else { panic!("{out:?}") };
            assert_eq!(h[0].adaptive_sync, want);
        }
    }

    #[test]
    fn a_configuration_names_every_head_and_sets_only_the_target() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        feed(&mut m, two_more());
        m.event(In::Done(7));
        let out = m.configure(
            1,
            "DP-1",
            HeadConfig {
                mode: Some(mode(1280, 720, 60_000)),
                transform: Some(Transform::Rotate90),
                ..HeadConfig::default()
            },
        );
        assert_eq!(
            out,
            vec![Out::Configure(Configure {
                id: 1,
                serial: 7,
                cover: false,
                heads: vec![
                    (
                        10,
                        Some(ConfigHead {
                            mode: Some(12),
                            transform: Some(Transform::Rotate90),
                            ..ConfigHead::default()
                        })
                    ),
                    (20, Some(ConfigHead::default())),
                    (30, None),
                ],
            })]
        );
    }

    #[test]
    fn a_configuration_turns_one_head_off_and_another_on() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        feed(&mut m, two_more());
        m.event(In::Done(7));
        let out = m.configure_all(
            1,
            vec![
                (
                    "DP-1".into(),
                    HeadConfig {
                        enabled: Some(false),
                        position: Some((5, 5)),
                        ..HeadConfig::default()
                    },
                ),
                (
                    "DP-2".into(),
                    HeadConfig {
                        enabled: Some(true),
                        position: Some((0, 0)),
                        ..HeadConfig::default()
                    },
                ),
            ],
        );
        let [Out::Configure(c)] = out.as_slice() else { panic!("{out:?}") };
        let on = ConfigHead { position: Some((0, 0)), ..ConfigHead::default() };
        assert_eq!(c.heads, vec![(10, None), (20, Some(ConfigHead::default())), (30, Some(on))]);
    }

    /// A head it names that is gone fails the whole request.
    #[test]
    fn one_configuration_places_several_heads() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        feed(&mut m, two_more());
        m.event(In::Done(7));
        let at = |x, y| HeadConfig { position: Some((x, y)), ..HeadConfig::default() };
        let out =
            m.configure_all(1, vec![("DP-1".into(), at(0, 0)), ("HDMI-A-1".into(), at(0, 1080))]);
        let [Out::Configure(c)] = out.as_slice() else { panic!("{out:?}") };
        let placed = |p| Some(ConfigHead { position: Some(p), ..ConfigHead::default() });
        assert_eq!(c.heads, vec![(10, placed((0, 0))), (20, placed((0, 1080))), (30, None)]);
        m.event(In::Succeeded(c.id));
        let out = m.configure_all(2, vec![("DP-1".into(), at(0, 0)), ("DP-9".into(), at(1, 1))]);
        assert_eq!(out, vec![Out::Applied { serial: 2, ok: false }]);
    }

    #[test]
    fn one_configuration_is_in_flight_at_a_time() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        let scale = |s| HeadConfig { scale: Some(s), ..HeadConfig::default() };
        assert_eq!(m.configure(1, "DP-1", scale(2.0)), vec![], "waits for the first done");
        let out = m.event(In::Done(7));
        assert!(
            matches!(out.as_slice(), [Out::Configure(c), Out::Heads(_)] if c.serial == 7),
            "{out:?}"
        );
        assert_eq!(m.configure(2, "DP-1", scale(1.0)), vec![], "waits for the first answer");
        let out = m.event(In::Succeeded(1));
        assert_eq!(out[0], Out::Applied { serial: 1, ok: true });
        assert!(matches!(&out[1], Out::Configure(c) if c.id == 2), "{out:?}");
    }

    #[test]
    fn a_finished_manager_fails_what_was_asked_and_empties_the_heads() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        m.configure(1, "DP-1", HeadConfig::default());
        m.configure(2, "DP-1", HeadConfig::default());
        assert_eq!(
            m.finish(),
            vec![
                Out::Applied { serial: 1, ok: false },
                Out::Applied { serial: 2, ok: false },
                Out::Heads(vec![]),
            ],
            "the one in flight, then the queued one, then no heads"
        );
    }

    #[test]
    fn a_cancelled_configuration_goes_again_with_the_new_serial() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        let scale = HeadConfig { scale: Some(2.0), ..HeadConfig::default() };
        m.configure(1, "DP-1", scale);
        m.event(In::Done(8));
        let out = m.event(In::Cancelled(1));
        assert!(
            matches!(out.as_slice(), [Out::Configure(c)] if c.id == 2 && c.serial == 8),
            "{out:?}"
        );
        assert!(matches!(m.event(In::Cancelled(2)).as_slice(), [Out::Configure(c)] if c.id == 3));
        assert_eq!(
            m.event(In::Cancelled(3)),
            vec![Out::Applied { serial: 1, ok: false }],
            "three sends at most"
        );
    }

    #[test]
    fn a_mode_or_head_that_is_not_there_fails_without_a_request() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        let odd = HeadConfig { mode: Some(mode(800, 600, 60_000)), ..HeadConfig::default() };
        assert_eq!(m.configure(1, "DP-1", odd), vec![Out::Applied { serial: 1, ok: false }]);
        assert_eq!(
            m.configure(2, "HDMI-A-9", HeadConfig::default()),
            vec![Out::Applied { serial: 2, ok: false }]
        );
    }

    #[test]
    fn a_finished_head_or_mode_leaves_the_list() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(5));
        m.event(In::ModeFinished(12));
        let out = m.event(In::Done(6));
        let [Out::Heads(h)] = out.as_slice() else { panic!("{out:?}") };
        assert_eq!(h[0].modes.len(), 1);
        m.event(In::HeadFinished(10));
        assert_eq!(m.event(In::Done(7)), vec![Out::Heads(vec![])]);
    }

    fn smaller_dp1() -> HeadSet {
        let cfg = HeadConfig { mode: Some(mode(1280, 720, 60_000)), ..HeadConfig::default() };
        vec![("DP-1".into(), cfg)]
    }

    #[test]
    fn a_configuration_on_trial_is_sent_once_the_trial_is_held() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        assert_eq!(
            m.configure_on_trial(1, smaller_dp1(), 15),
            vec![Out::BeginTrial { serial: 1, seconds: 15 }],
            "the trial first"
        );
        let out = m.event(In::TrialStarted);
        assert!(
            matches!(out.as_slice(), [Out::Configure(c)] if c.serial == 7 && c.heads[0].1.and_then(|h| h.mode) == Some(12)),
            "{out:?}"
        );
    }

    #[test]
    fn a_refused_trial_fails_its_configuration_unsent() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        m.configure_on_trial(1, smaller_dp1(), 15);
        assert_eq!(
            m.event(In::TrialRefused),
            vec![Out::Applied { serial: 1, ok: false }],
            "no configuration goes out"
        );
        assert!(
            matches!(m.configure(2, "DP-1", HeadConfig::default()).as_slice(), [Out::Configure(c)] if c.id == 1),
            "the next request goes on"
        );
    }

    #[test]
    fn a_trial_begins_only_after_the_configuration_before_it() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        let vrr = HeadConfig { adaptive_sync: Some(true), ..HeadConfig::default() };
        assert!(matches!(m.configure(1, "DP-1", vrr).as_slice(), [Out::Configure(_)]));
        assert_eq!(m.configure_on_trial(2, smaller_dp1(), 15), vec![]);
        assert_eq!(
            m.event(In::Succeeded(1)),
            vec![Out::Applied { serial: 1, ok: true }, Out::BeginTrial { serial: 2, seconds: 15 }],
            "the trial notes the outputs with the first change made"
        );
        assert!(
            m.finish().contains(&Out::Applied { serial: 2, ok: false }),
            "a gone manager fails the configuration waiting for its trial"
        );
    }

    #[test]
    fn only_the_newest_trials_end_reaches_the_program() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        m.configure_on_trial(1, smaller_dp1(), 15);
        m.event(In::TrialStarted);
        m.configure_on_trial(2, smaller_dp1(), 15);
        let ended = |serial| In::TrialEnded { serial, end: TrialEnd::Reverted };
        assert_eq!(m.event(ended(1)), vec![], "the program has asked for a newer trial");
        assert_eq!(m.event(ended(2)), vec![Out::TrialEnded(TrialEnd::Reverted)]);
    }

    /// A configure on trial goes out covered: applied only while the trial is held.
    fn covered(out: &[Out]) -> Option<u32> {
        match out {
            [Out::Configure(c)] if c.cover => Some(c.id),
            _ => None,
        }
    }

    #[test]
    fn a_cancelled_trial_configuration_goes_again_covered_only_while_its_trial_is_held() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        assert!(matches!(
            m.configure(9, "DP-1", HeadConfig::default()).as_slice(),
            [Out::Configure(c)] if !c.cover
        ));
        m.event(In::Succeeded(1));
        m.configure_on_trial(1, smaller_dp1(), 15);
        let first = covered(&m.event(In::TrialStarted)).expect("sent covered");
        m.event(In::Done(8));
        let again = covered(&m.event(In::Cancelled(first))).expect("again, covered");
        m.event(In::TrialEnded { serial: 1, end: TrialEnd::Reverted });
        assert_eq!(
            m.event(In::Cancelled(again)),
            vec![Out::Applied { serial: 1, ok: false }],
            "its trial is over: failed, never sent plain"
        );
    }

    /// The program stalls between `started` and its configure: the compositor cancels it.
    #[test]
    fn a_trial_configuration_sent_after_its_trial_ended_fails() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        m.configure_on_trial(1, smaller_dp1(), 15);
        let id = covered(&m.event(In::TrialStarted)).expect("sent covered");
        assert_eq!(
            m.event(In::TrialEnded { serial: 1, end: TrialEnd::Reverted }),
            vec![Out::TrialEnded(TrialEnd::Reverted)]
        );
        assert_eq!(
            m.event(In::Cancelled(id)),
            vec![Out::Applied { serial: 1, ok: false }],
            "a failed apply and nothing sent"
        );
    }

    #[test]
    fn a_finished_manager_ends_the_trial_it_held() {
        let mut m = Model::default();
        feed(&mut m, dp1());
        m.event(In::Done(7));
        m.configure_on_trial(1, smaller_dp1(), 15);
        let id = covered(&m.event(In::TrialStarted)).expect("sent covered");
        m.event(In::Succeeded(id));
        assert_eq!(m.finish(), vec![Out::TrialEnded(TrialEnd::Failed), Out::Heads(vec![])]);
    }

    #[test]
    fn requests_are_numbered_and_taken_once() {
        let mut r = HeadRequests::default();
        let a = r.configure("DP-1", HeadConfig::default());
        let b = r.configure("DP-1", HeadConfig::default());
        assert_ne!(a, b);
        assert_eq!(r.take().iter().map(|q| q.0).collect::<Vec<_>>(), vec![a, b]);
        assert!(r.take().is_empty());
    }

    #[test]
    fn ctx_queues_what_the_program_asks() {
        let mut ctx = crate::Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::Waker::noop(),
        )
        .with_size((10, 10));
        let n = ctx.configure_head("DP-1", HeadConfig::default());
        assert_eq!(ctx.heads.take(), vec![(n, vec![("DP-1".to_string(), HeadConfig::default())])]);
    }
}
