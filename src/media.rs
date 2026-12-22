//! Media key backends: volume and mute through `wpctl`, backlights through logind's `SetBrightness`, external monitors over DDC/CI through `ddcutil`, transport through MPRIS, the wireless radio through NetworkManager, airplane mode through `reprisebus::airplane`. One worker thread runs the jobs and reports over a calloop channel so the event loop never blocks; display jobs run on a lane thread per backlight or DDC monitor, so a monitor that stops answering holds up only itself, and the two radio keys on one radio lane.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use reprisekit::tr;
use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken, channel,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use zbus::{Connection, Proxy};

use crate::compositor::State;
use crate::config::Action;

const STEP_PCT: i32 = 5;

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Steps of the default sink's volume, kept at or under the top (1.0, or 1.5 with
    /// `[sounds] allow_boost`).
    VolumeStep(i32, f64),
    Mute,
    /// Toggle the default input's mute; while it is a sink's monitor, its
    /// [`repriseaudio::monitor_id`], whose mute `wpctl` cannot reach.
    MicMute(Option<u32>),
    Kbd(i32),
    /// Call `method` on the player whose unique bus name is `bus`; `name` is what the OSD calls it.
    Player {
        method: &'static str,
        bus: String,
        name: String,
    },
    Wifi,
    Airplane,
    Display(DisplayJob),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    /// The default output's level; `device` names it.
    Volume {
        level: f64,
        muted: bool,
        device: Option<String>,
    },
    /// The default input's mute; `device` names it.
    Mic {
        muted: bool,
        device: Option<String>,
    },
    Kbd {
        level: f64,
    },
    Player {
        name: String,
        verb: &'static str,
    },
    Wifi(reprisebus::airplane::WifiTurn),
    ScreenReader(crate::screenreader::Switched),
    Touchpad {
        on: bool,
    },
    Airplane(reprisebus::airplane::Mode),
    RotationLock {
        locked: bool,
    },
    /// The keyboard layout switched to, by its name.
    Layout(String),
    Display(DisplayReport),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Value {
    Brightness,
}

impl Value {
    pub const ALL: [Value; 1] = [Value::Brightness];

    pub fn title(self) -> String {
        match self {
            Value::Brightness => tr!("media-brightness"),
        }
    }
}

/// A display value in percent, and the lowest percent a step may reach (1 for a backlight, 0 over DDC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub level: u8,
    pub floor: u8,
}

/// A job on one display, named by connector; `seq` comes back in its report so replies apply in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayJob {
    Read {
        display: String,
        value: Value,
        seq: u64,
    },
    Set {
        display: String,
        value: Value,
        level: u8,
        seq: u64,
    },
}

impl DisplayJob {
    pub fn display(&self) -> &str {
        match self {
            DisplayJob::Read { display, .. } | DisplayJob::Set { display, .. } => display,
        }
    }

    pub fn seq(&self) -> u64 {
        match self {
            DisplayJob::Read { seq, .. } | DisplayJob::Set { seq, .. } => *seq,
        }
    }

    fn value(&self) -> Value {
        match self {
            DisplayJob::Read { value, .. } | DisplayJob::Set { value, .. } => *value,
        }
    }
}

/// `Failed` carries the level read back after a failed write, if the display still answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Read(Option<Reading>),
    Wrote,
    Failed(Option<Reading>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayReport {
    pub display: String,
    pub value: Value,
    pub seq: u64,
    pub outcome: Outcome,
}

/// Keep only the latest read and the latest set of each display and value, in queue order: a write lands on the last level asked for.
pub fn fold_display(jobs: Vec<DisplayJob>) -> Vec<DisplayJob> {
    let key = |j: &DisplayJob| {
        (
            j.display().to_owned(),
            j.value(),
            matches!(j, DisplayJob::Set { .. }),
        )
    };
    let keys: Vec<_> = jobs.iter().map(key).collect();
    jobs.into_iter()
        .enumerate()
        .filter(|(i, _)| !keys[i + 1..].contains(&keys[*i]))
        .map(|(_, j)| j)
        .collect()
}

/// The report for a display that did not answer in time: no reading, and a set that failed.
fn not_answering(job: &DisplayJob) -> DisplayReport {
    let (outcome, value) = match job {
        DisplayJob::Read { value, .. } => (Outcome::Read(None), *value),
        DisplayJob::Set { value, .. } => (Outcome::Failed(None), *value),
    };
    DisplayReport {
        display: job.display().to_owned(),
        value,
        seq: job.seq(),
        outcome,
    }
}

/// Fold a burst of jobs into the fewest with the same end state: consecutive volume and keyboard backlight steps add up, anything else keeps its order. A burst that cancels out folds to a zero step, not nothing, so the OSD shows the level it ends on.
pub fn coalesce(jobs: Vec<Job>) -> Vec<Job> {
    let mut out: Vec<Job> = Vec::new();
    for j in jobs {
        match (out.last_mut(), j) {
            (Some(Job::VolumeStep(a, top)), Job::VolumeStep(b, t)) => {
                *a += b;
                *top = t;
            }
            (Some(Job::Kbd(a)), Job::Kbd(b)) => *a += b,
            (_, j) => out.push(j),
        }
    }
    out
}

pub fn parse_wpctl_volume(out: &str) -> Option<(f64, bool)> {
    let rest = out.trim().strip_prefix("Volume:")?.trim();
    let mut parts = rest.split_whitespace();
    let level: f64 = parts.next()?.parse().ok()?;
    let muted = parts.any(|p| p == "[MUTED]");
    Some((level.clamp(0.0, repriseaudio::BOOST_TOP), muted))
}

/// `cur` stepped by STEP_PCT of `max` (at least 1 unit), clamped to `floor..=max`; a down press never raises a level already under `floor`.
pub fn next_level(cur: u32, max: u32, steps: i32, floor: u32) -> u32 {
    let unit = (max as i64 * STEP_PCT as i64 / 100).max(1);
    let low = if steps < 0 { floor.min(cur) } else { floor } as i64;
    (cur as i64 + unit * steps as i64).clamp(low, max as i64) as u32
}

/// `raw` of `max` in whole percent, rounded.
pub fn to_percent(raw: u32, max: u32) -> u8 {
    if max == 0 {
        return 0;
    }
    ((raw.min(max) as u64 * 100 + max as u64 / 2) / max as u64) as u8
}

/// `pct` of `max` in device units, rounded, kept within `floor..=max`.
pub fn from_percent(pct: u8, max: u32, floor: u32) -> u32 {
    let v = ((pct.min(100) as u64 * max as u64 + 50) / 100) as u32;
    v.max(floor).min(max)
}

/// `cur` percent stepped by STEP_PCT a step, by `next_level`'s rule.
pub fn step_percent(cur: u8, steps: i32, floor: u8) -> u8 {
    next_level(cur as u32, 100, steps, floor as u32) as u8
}

/// The panel backlight's floor, so brightness-down never blacks it out: 1% of `max`, at least one unit, never above `max`.
pub fn backlight_floor(max: u32) -> u32 {
    (max / 100).max(1).min(max)
}

/// A backlight's rank from its `type`: `raw` beats `platform` beats ACPI's `firmware` stub. A device with no `type` file (every keyboard backlight under `leds`) ranks last.
fn device_rank(class_dir: &std::path::Path, name: &str) -> u8 {
    match std::fs::read_to_string(class_dir.join(name).join("type"))
        .ok()
        .as_deref()
        .map(str::trim)
    {
        Some("raw") => 0,
        Some("platform") => 1,
        Some("firmware") => 2,
        _ => 3,
    }
}

fn pick_device(class_dir: &std::path::Path, pick: impl Fn(&str) -> bool) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(class_dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| pick(n))
        .collect();
    names.sort_by_cached_key(|n| (device_rank(class_dir, n), n.clone()));
    names.into_iter().next()
}

fn sysfs_device(class: &str, pick: impl Fn(&str) -> bool) -> Option<(String, u32, u32)> {
    let dir = Path::new("/sys/class").join(class);
    let name = pick_device(&dir, pick)?;
    let (cur, max) = sysfs_levels(&dir, &name)?;
    Some((name, cur, max))
}

fn sysfs_levels(class_dir: &Path, name: &str) -> Option<(u32, u32)> {
    let read = |f: &str| -> Option<u32> {
        std::fs::read_to_string(class_dir.join(name).join(f))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    Some((read("brightness")?, read("max_brightness")?))
}

/// A root standing in for `/sys` for the display controls, for testing without a backlight or DDC monitor.
pub const SYSFS_ROOT_VAR: &str = "REPRISE_SYSFS_ROOT";

/// Where display jobs find their devices. Under a test root, backlight writes go to the `brightness` file instead of through logind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sysfs {
    root: PathBuf,
    direct: bool,
}

impl Sysfs {
    pub fn from_var(v: Option<std::ffi::OsString>) -> Sysfs {
        match v {
            Some(root) => Sysfs {
                root: root.into(),
                direct: true,
            },
            None => Sysfs {
                root: "/sys".into(),
                direct: false,
            },
        }
    }

    fn class(&self, c: &str) -> PathBuf {
        self.root.join("class").join(c)
    }

    /// The device behind `display`: its own backlight or DDC bus, else for a laptop panel the best backlight.
    fn device(&self, display: &str) -> Option<Panel> {
        panel_for(&self.class("drm"), display).or_else(|| {
            is_internal(display)
                .then(|| pick_device(&self.class("backlight"), |_| true))
                .flatten()
                .map(Panel::Backlight)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Panel {
    Backlight(String),
    Ddc(u32),
    /// A connector (`card1-DP-1`) whose I2C bus sysfs does not name: its lane asks ddcutil for the bus.
    DdcUnlisted(String),
}

/// The panel behind `output`, from its connector `card*-<output>` under `drm`: a backlight device inside the connector (a laptop), else the connector's I2C bus. DisplayPort carries DDC/CI over its AUX channel (an `i2c-N` child); HDMI and DVI on the bus the `ddc` link names. A driver that hangs its I2C adapters on the card (NVIDIA's) gives a connector neither, so an external connector of such a card is [`Panel::DdcUnlisted`].
fn panel_for(drm: &std::path::Path, output: &str) -> Option<Panel> {
    let conn = std::fs::read_dir(drm)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("card"))
                .and_then(|n| n.split_once('-'))
                .is_some_and(|(card, name)| {
                    name == output && !card.is_empty() && card.bytes().all(|b| b.is_ascii_digit())
                })
        })?;
    let children: Vec<String> = std::fs::read_dir(&conn)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    if let Some(bl) = children
        .iter()
        .find(|n| conn.join(n).join("max_brightness").is_file())
    {
        return Some(Panel::Backlight(bl.clone()));
    }
    let bus = |n: &str| n.strip_prefix("i2c-")?.parse::<u32>().ok();
    let listed = children.iter().find_map(|n| bus(n)).or_else(|| {
        bus(std::fs::read_link(conn.join("ddc"))
            .ok()?
            .file_name()?
            .to_str()?)
    });
    if let Some(listed) = listed {
        return Some(Panel::Ddc(listed));
    }
    // `device` is the connector's card, the card's `device` its PCI device.
    let card_has_buses = std::fs::read_dir(conn.join("device/device"))
        .ok()?
        .flatten()
        .any(|e| e.file_name().to_str().and_then(bus).is_some());
    if !card_has_buses || is_internal(output) {
        return None;
    }
    Some(Panel::DdcUnlisted(conn.file_name()?.to_str()?.to_owned()))
}

/// A laptop's own panel, whose backlight can sit outside its connector (ACPI's `acpi_video0`).
pub(crate) fn is_internal(output: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|p| output.starts_with(p))
}

const VCP_BRIGHTNESS: &str = "10";

pub fn parse_getvcp(out: &str) -> Option<(u32, u32)> {
    let mut parts = out.split_whitespace();
    if parts.next()? != "VCP" {
        return None;
    }
    parts.next()?;
    if parts.next()? != "C" {
        return None;
    }
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// The worker's bus handles, opened on first use and dropped by the job that fails on them, so a bus restart costs one lost press.
struct Buses {
    system: Option<Connection>,
    session: Option<Connection>,
}

impl Buses {
    async fn system(&mut self) -> Option<&Connection> {
        if self.system.is_none() {
            self.system = Connection::system().await.ok();
        }
        self.system.as_ref()
    }
    async fn session(&mut self) -> Option<&Connection> {
        if self.session.is_none() {
            self.session = Connection::session().await.ok();
        }
        self.session.as_ref()
    }
}

async fn wpctl(args: &[&str]) -> Option<String> {
    command("wpctl", args).await
}

/// Run `program` and take its stdout. Async so the job's timeout can fire while the child runs; `kill_on_drop` kills the child when it loses that race.
async fn command(program: &str, args: &[&str]) -> Option<String> {
    spawned(program, args).await.ok().flatten()
}

/// [`command`], with Err when `program` did not start.
async fn spawned(program: &str, args: &[&str]) -> std::io::Result<Option<String>> {
    let out = async_process::Command::new(program)
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .inspect_err(|e| log::warn!("media: {program} {} did not run: {e}", args.join(" ")))?;
    if !out.status.success() {
        log::warn!("media: {program} {} failed", args.join(" "));
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
}

async fn set_brightness(buses: &mut Buses, subsystem: &str, name: &str, v: u32) -> bool {
    let Some(conn) = buses.system().await else {
        return false;
    };
    let ok = match Proxy::new(
        conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1/session/auto",
        "org.freedesktop.login1.Session",
    )
    .await
    {
        Ok(session) => match session
            .call_method("SetBrightness", &(subsystem, name, v))
            .await
        {
            Ok(_) => true,
            Err(e) => {
                log::warn!("media: SetBrightness({subsystem}, {name}) failed: {e}");
                false
            }
        },
        Err(_) => false,
    };
    if !ok {
        buses.system = None;
    }
    ok
}

/// One device's display jobs: the DDC maximum from the last read (writes need it), the program DDC jobs run with its leading arguments, and the bus ddcutil found for a [`Panel::DdcUnlisted`].
struct Lane {
    ddc_max: Option<u32>,
    ddcutil: Vec<String>,
    detected_bus: Option<u32>,
}

impl Lane {
    fn new() -> Lane {
        Lane {
            ddc_max: None,
            ddcutil: vec!["ddcutil".into()],
            detected_bus: None,
        }
    }
}

fn backlight_read(sysfs: &Sysfs, name: &str) -> Option<Reading> {
    let (cur, max) = sysfs_levels(&sysfs.class("backlight"), name)?;
    Some(Reading {
        level: to_percent(cur, max),
        floor: 1,
    })
}

/// Level 0 writes 0, turning the backlight off; other levels keep [`backlight_floor`].
async fn backlight_write(buses: &mut Buses, sysfs: &Sysfs, name: &str, level: u8) -> bool {
    let Some((_, max)) = sysfs_levels(&sysfs.class("backlight"), name) else {
        return false;
    };
    let floor = if level == 0 { 0 } else { backlight_floor(max) };
    let v = from_percent(level, max, floor);
    if sysfs.direct {
        let path = sysfs.class("backlight").join(name).join("brightness");
        std::fs::write(path, v.to_string()).is_ok()
    } else {
        set_brightness(buses, "backlight", name, v).await
    }
}

/// Runs ddcutil on `lane`; one that is not installed is dropped, so the lane tries it once.
async fn ddcutil(lane: &mut Lane, args: &[&str]) -> Option<String> {
    let (program, lead) = lane.ddcutil.split_first()?;
    let args: Vec<&str> = lead
        .iter()
        .map(String::as_str)
        .chain(args.iter().copied())
        .collect();
    match spawned(program, &args).await {
        Ok(out) => out,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::NotFound {
                lane.ddcutil.clear();
            }
            None
        }
    }
}

/// How long `ddcutil detect` gets: it probes every I2C bus, which takes seconds.
const DETECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The bus `ddcutil detect --brief` pairs with `connector`: the `I2C bus` line of the block whose `DRM connector` line names it.
fn parse_detect(out: &str, connector: &str) -> Option<u32> {
    let mut bus = None;
    for line in out.lines() {
        if !line.starts_with(char::is_whitespace) {
            bus = None;
        }
        let Some((key, v)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "I2C bus" => {
                bus = v
                    .trim()
                    .strip_prefix("/dev/i2c-")
                    .and_then(|n| n.parse().ok())
            }
            "DRM connector" if v.trim() == connector => return bus,
            _ => {}
        }
    }
    None
}

/// Ask ddcutil which bus `connector`'s monitor answers on.
async fn ddc_detect(lane: &mut Lane, connector: &str) -> Option<u32> {
    let out = ddcutil(lane, &["detect", "--brief"]).await?;
    let bus = parse_detect(&out, connector);
    if bus.is_none() {
        log::info!("media: ddcutil detect lists no bus for {connector}");
    }
    bus
}

/// Read over DDC/CI, keeping the monitor's maximum for the next write. DDC calls skip ddcutil's start-up checks and writes skip its read-back: on some monitors those cost seconds, which would outrun JOB_TIMEOUT.
async fn ddc_read(lane: &mut Lane, bus: u32) -> Option<Reading> {
    let bus = bus.to_string();
    let out = ddcutil(
        lane,
        &[
            "--bus",
            &bus,
            "--skip-ddc-checks",
            "getvcp",
            VCP_BRIGHTNESS,
            "--brief",
        ],
    )
    .await;
    let read = out.as_deref().and_then(parse_getvcp);
    lane.ddc_max = read.map(|(_, max)| max);
    let (cur, max) = read?;
    Some(Reading {
        level: to_percent(cur, max),
        floor: 0,
    })
}

async fn ddc_write(lane: &mut Lane, bus: u32, level: u8) -> bool {
    let max = match lane.ddc_max {
        Some(max) => max,
        None => match ddc_read(lane, bus).await.and(lane.ddc_max) {
            Some(max) => max,
            None => return false,
        },
    };
    let (bus, v) = (bus.to_string(), from_percent(level, max, 0).to_string());
    ddcutil(
        lane,
        &[
            "--bus",
            &bus,
            "--skip-ddc-checks",
            "--noverify",
            "setvcp",
            VCP_BRIGHTNESS,
            &v,
        ],
    )
    .await
    .is_some()
}

async fn perform_display(
    buses: &mut Buses,
    sysfs: &Sysfs,
    lane: &mut Lane,
    job: DisplayJob,
) -> DisplayReport {
    let Some(panel) = sysfs.device(job.display()) else {
        return not_answering(&job);
    };
    let panel = match (panel, lane.detected_bus) {
        (Panel::DdcUnlisted(_), Some(bus)) => Panel::Ddc(bus),
        (panel, _) => panel,
    };
    let outcome = match (&panel, &job) {
        (Panel::DdcUnlisted(_), _) => return not_answering(&job),
        (Panel::Backlight(name), DisplayJob::Read { .. }) => {
            Outcome::Read(backlight_read(sysfs, name))
        }
        (Panel::Backlight(name), DisplayJob::Set { level, .. }) => {
            if backlight_write(buses, sysfs, name, *level).await {
                Outcome::Wrote
            } else {
                Outcome::Failed(backlight_read(sysfs, name))
            }
        }
        (Panel::Ddc(bus), DisplayJob::Read { .. }) => Outcome::Read(ddc_read(lane, *bus).await),
        (Panel::Ddc(bus), DisplayJob::Set { level, .. }) => {
            if ddc_write(lane, *bus, *level).await {
                Outcome::Wrote
            } else {
                Outcome::Failed(ddc_read(lane, *bus).await)
            }
        }
    };
    DisplayReport {
        display: job.display().to_owned(),
        value: job.value(),
        seq: job.seq(),
        outcome,
    }
}

const PLAYER_NAME_MAX: usize = 64;

const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// A player's name for the OSD: any session-bus peer sets `Identity`, so it is cut to PLAYER_NAME_MAX chars.
fn player_name(identity: &str) -> String {
    reprisefs::names::shown_line(identity, PLAYER_NAME_MAX)
}

async fn perform(buses: &mut Buses, job: Job) -> Option<Report> {
    match job {
        Job::VolumeStep(n, top) => {
            let arg = format!("{}%{}", (n.abs() * STEP_PCT), if n < 0 { "-" } else { "+" });
            let limit = format!("{top:.2}");
            wpctl(&["set-volume", "@DEFAULT_AUDIO_SINK@", &arg, "-l", &limit]).await?;
            let (level, muted) =
                parse_wpctl_volume(&wpctl(&["get-volume", "@DEFAULT_AUDIO_SINK@"]).await?)?;
            Some(Report::Volume {
                level,
                muted,
                device: None,
            })
        }
        Job::Mute => {
            wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]).await?;
            let (level, muted) =
                parse_wpctl_volume(&wpctl(&["get-volume", "@DEFAULT_AUDIO_SINK@"]).await?)?;
            Some(Report::Volume {
                level,
                muted,
                device: None,
            })
        }
        Job::MicMute(Some(monitor)) => {
            // Jobs run one at a time, so this reads the mute the press before wrote.
            let sink = repriseaudio::monitored_sink(monitor)?;
            let dump = command("pw-dump", &[&sink.to_string()]).await?;
            let muted = !repriseaudio::dumped_monitor_mute(&dump, sink)?;
            let (program, args) = repriseaudio::mute_command(monitor, muted);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            command(program, &args).await?;
            Some(Report::Mic {
                muted,
                device: None,
            })
        }
        Job::MicMute(None) => {
            wpctl(&["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"]).await?;
            let (_, muted) =
                parse_wpctl_volume(&wpctl(&["get-volume", "@DEFAULT_AUDIO_SOURCE@"]).await?)?;
            Some(Report::Mic {
                muted,
                device: None,
            })
        }
        Job::Kbd(n) => {
            let (name, cur, max) = sysfs_device("leds", |n| n.ends_with("::kbd_backlight"))?;
            // No floor: a keyboard backlight is meant to go all the way off.
            let v = next_level(cur, max, n, 0);
            set_brightness(buses, "leds", &name, v)
                .await
                .then_some(())?;
            Some(Report::Kbd {
                level: v as f64 / max.max(1) as f64,
            })
        }
        Job::Player { method, bus, name } => {
            let r = player(buses.session().await?, method, &bus, name).await;
            if r.is_none() {
                buses.session = None;
            }
            r
        }
        // `worker` hands these to their lanes.
        Job::Wifi | Job::Airplane | Job::Display(_) => None,
    }
}

/// A radio job on the radio lane: the Wi-Fi key and the airplane-mode key.
async fn perform_radio(conn: &Connection, job: &Job) -> Option<Report> {
    let r = match job {
        Job::Wifi => reprisebus::airplane::toggle_wifi(conn)
            .await
            .map(Report::Wifi),
        Job::Airplane => reprisebus::airplane::toggle(conn)
            .await
            .map(Report::Airplane),
        _ => return None,
    };
    r.inspect_err(|e| log::warn!("media: {job:?}: {e}")).ok()
}

async fn player(
    conn: &Connection,
    method: &'static str,
    bus: &str,
    name: String,
) -> Option<Report> {
    conn.call_method(Some(bus), MPRIS_PATH, Some(MPRIS_PLAYER), method, &())
        .await
        .ok()?;
    Some(Report::Player { name, verb: method })
}

/// How long a job gets before the worker gives up: a wedged bus call or a `wpctl` that never exits would stall every later press.
const JOB_TIMEOUT: Duration = Duration::from_secs(2);

/// Run `fut` on this thread for at most `timeout`, catching a panic so the thread carries on; None, logged against `job`, when it ran out of time or panicked.
fn guarded<T>(
    job: &dyn std::fmt::Debug,
    timeout: Duration,
    fut: impl Future<Output = T>,
) -> Option<T> {
    let done = caught(
        job,
        futures_lite::future::or(async { Some(fut.await) }, async {
            async_io::Timer::after(timeout).await;
            None
        }),
    )?;
    if done.is_none() {
        log::warn!("media: {job:?} timed out after {timeout:?}");
    }
    done
}

/// Run `fut` on this thread to its end, catching a panic so the thread carries on; None, logged against `job`, when it panicked.
fn caught<T>(job: &dyn std::fmt::Debug, fut: impl Future<Output = T>) -> Option<T> {
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| zbus::block_on(fut)));
    match done {
        Ok(v) => Some(v),
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "non-string panic".into());
            log::warn!("media: {job:?} panicked ({msg}); carrying on");
            None
        }
    }
}

fn no_buses() -> Buses {
    Buses {
        system: None,
        session: None,
    }
}

fn worker(jobs: Receiver<Job>, reports: channel::Sender<Report>, sysfs: Sysfs) {
    let mut buses = no_buses();
    let mut lanes: HashMap<Panel, Sender<DisplayJob>> = HashMap::new();
    let mut radios: Option<Sender<Job>> = None;
    while let Ok(first) = jobs.recv() {
        let mut burst = vec![first];
        burst.extend(jobs.try_iter());
        for job in coalesce(burst) {
            if let Job::Display(j) = job {
                to_lane(&mut lanes, &sysfs, &reports, j);
                continue;
            }
            if let Job::Wifi | Job::Airplane = job {
                to_radio_lane(&mut radios, &reports, job);
                continue;
            }
            match guarded(&job, JOB_TIMEOUT, perform(&mut buses, job.clone())) {
                Some(Some(r)) => {
                    let _ = reports.send(r);
                }
                Some(None) => {}
                // A wedged socket is the usual cause; reconnect next time.
                None => buses = no_buses(),
            }
        }
    }
}

/// How long the radio lane waits on one bus call: libdbus's default reply timeout.
const RADIO_CALL_TIMEOUT: Duration = Duration::from_secs(25);

/// Queue a radio job on the radio lane, starting it on first use.
fn to_radio_lane(lane: &mut Option<Sender<Job>>, reports: &channel::Sender<Report>, job: Job) {
    if lane.is_none() {
        let (tx, rx) = std::sync::mpsc::channel();
        let reports = reports.clone();
        let spawned = std::thread::Builder::new()
            .name("media-radio".into())
            .spawn(move || run_radio_lane(rx, |r| drop(reports.send(r))));
        if spawned.is_err() {
            log::warn!("media: no radio lane thread; {job:?} dropped");
            return;
        }
        *lane = Some(tx);
    }
    if let Some(Err(e)) = lane.as_ref().map(|tx| tx.send(job)) {
        *lane = None;
        log::warn!("media: the radio lane stopped; {:?} dropped", e.0);
    }
}

/// The radio lane's loop. A job runs to its end, never cut short by a timeout: dropping a turn between a radio's soft block and NetworkManager's switch would leave them disagreeing. A call nothing answers fails after RADIO_CALL_TIMEOUT, and a turn another program holds past reprisebus's lock wait fails with its BUSY text; either holds up only later radio keys.
fn run_radio_lane(jobs: Receiver<Job>, report: impl Fn(Report)) {
    let mut system: Option<Connection> = None;
    while let Ok(job) = jobs.recv() {
        let done = caught(&job, async {
            if system.is_none() {
                system = zbus::connection::Builder::system()
                    .method_timeout(RADIO_CALL_TIMEOUT)
                    .build()
                    .await
                    .ok();
            }
            perform_radio(system.as_ref()?, &job).await
        });
        match done {
            Some(Some(r)) => report(r),
            _ => system = None,
        }
    }
}

/// Queue `job` on its device's lane, starting the lane on first use; a display with no device, or a lane that cannot start, reports not answering.
fn to_lane(
    lanes: &mut HashMap<Panel, Sender<DisplayJob>>,
    sysfs: &Sysfs,
    reports: &channel::Sender<Report>,
    job: DisplayJob,
) {
    let Some(panel) = sysfs.device(job.display()) else {
        let _ = reports.send(Report::Display(not_answering(&job)));
        return;
    };
    if !lanes.contains_key(&panel) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (lane_sysfs, lane_reports) = (sysfs.clone(), reports.clone());
        let spawned = std::thread::Builder::new()
            .name("media-lane".into())
            .spawn(move || {
                run_lane(rx, &lane_sysfs, Lane::new(), JOB_TIMEOUT, |r| {
                    let _ = lane_reports.send(Report::Display(r));
                })
            });
        if spawned.is_err() {
            log::warn!("media: no lane thread for {panel:?}");
            let _ = reports.send(Report::Display(not_answering(&job)));
            return;
        }
        lanes.insert(panel.clone(), tx);
    }
    if let Err(e) = lanes[&panel].send(job) {
        lanes.remove(&panel);
        let _ = reports.send(Report::Display(not_answering(&e.0)));
    }
}

/// A lane's loop: drain the queue, fold it, run each job under `timeout`; a job that times out or panics reports not answering. A [`Panel::DdcUnlisted`] lane first finds its bus, under DETECT_TIMEOUT, and asks again at the next job while it has none.
fn run_lane(
    jobs: Receiver<DisplayJob>,
    sysfs: &Sysfs,
    mut lane: Lane,
    timeout: Duration,
    report: impl Fn(DisplayReport),
) {
    let mut buses = no_buses();
    while let Ok(first) = jobs.recv() {
        let mut queue = vec![first];
        queue.extend(jobs.try_iter());
        for job in fold_display(queue) {
            if lane.detected_bus.is_none()
                && let Some(Panel::DdcUnlisted(connector)) = sysfs.device(job.display())
            {
                lane.detected_bus =
                    guarded(&job, DETECT_TIMEOUT, ddc_detect(&mut lane, &connector)).flatten();
            }
            let done = guarded(
                &job,
                timeout,
                perform_display(&mut buses, sysfs, &mut lane, job.clone()),
            );
            match done {
                Some(r) => report(r),
                None => {
                    buses = no_buses();
                    report(not_answering(&job));
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct MediaState {
    jobs: Option<Sender<Job>>,
    /// The source holding `/dev/rfkill` open so the kernel leaves the airplane-mode key to
    /// [`Job::Airplane`].
    rfkill_key: Option<RegistrationToken>,
    repeat: Option<RegistrationToken>,
    repeating: Option<(u32, Action)>,
    pub devices: crate::sounddevices::SoundDevices,
}

#[cfg(test)]
impl MediaState {
    /// The jobs from now on, as the worker would get them.
    pub(crate) fn capture(&mut self) -> Receiver<Job> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.jobs = Some(tx);
        rx
    }
}

/// Take the airplane-mode key from the kernel, reading off the events it queues on the file.
fn take_rfkill_key(state: &State) -> Option<RegistrationToken> {
    let device = reprisebus::rfkill::take_key()
        .inspect_err(|e| log::info!("media: the kernel keeps the airplane-mode key ({e})"))
        .ok()?;
    let source = Generic::new(device, Interest::READ, Mode::Level);
    let added =
        state.handle.insert_source(source, |_, device, _| {
            match reprisebus::rfkill::drain(&**device) {
                Ok(()) => Ok(PostAction::Continue),
                Err(e) => {
                    log::warn!(
                        "media: /dev/rfkill: {e}; the kernel takes the airplane-mode key back"
                    );
                    Ok(PostAction::Remove)
                }
            }
        });
    added
        .inspect_err(|e| log::warn!("media: no /dev/rfkill source ({})", e.error))
        .ok()
}

/// Whether holding the key keeps stepping: level actions do, the toggles fire once per press.
pub fn repeats(a: &Action) -> bool {
    matches!(
        a,
        Action::VolumeUp
            | Action::VolumeDown
            | Action::BrightnessUp
            | Action::BrightnessDown
            | Action::KbdBrightnessUp
            | Action::KbdBrightnessDown
    )
}

impl State {
    pub fn media_setup(&mut self) {
        let (jtx, jrx) = std::sync::mpsc::channel::<Job>();
        let (rtx, rrx) = channel::channel::<Report>();
        let added = self
            .handle
            .insert_source(rrx, |event, _, state| match event {
                channel::Event::Msg(Report::Display(d)) => crate::displays::report(state, d),
                channel::Event::Msg(r) => {
                    log::debug!("media: {r:?}");
                    let r = state.key_input.media.devices.named(r);
                    state.show_osd(&r);
                }
                channel::Event::Closed => {}
            });
        if let Err(e) = added {
            log::warn!("media: no report source ({}); media keys are off", e.error);
            return;
        }
        let sysfs = Sysfs::from_var(std::env::var_os(SYSFS_ROOT_VAR));
        if sysfs.root != Path::new("/sys") {
            log::info!("media: display controls use {}", sysfs.root.display());
        }
        let spawned = std::thread::Builder::new()
            .name("media".into())
            .spawn(move || worker(jrx, rtx, sysfs));
        if spawned.is_err() {
            log::warn!("media: no worker thread; media keys are off");
            return;
        }
        self.key_input.media.jobs = Some(jtx);
        self.key_input.media.rfkill_key = take_rfkill_key(self);
        crate::displays::reread(self);
    }

    /// A media key went down: run its action, and if it steps, repeat it at the keyboard's repeat delay and rate until `media_key_up` or another press. Firmware repeats some keys but not others, so the compositor repeats all of them.
    pub fn media_key_down(&mut self, a: &Action, keycode: u32) {
        self.run_media(a);
        self.stop_media_repeat();
        if !repeats(a) {
            return;
        }
        let kb = &self.config.keyboard;
        if kb.repeat_rate <= 0 {
            return;
        }
        let delay = kb.repeat_delay.max(1) as u64;
        self.key_input.media.repeating = Some((keycode, a.clone()));
        self.arm_media_repeat(delay);
    }

    pub fn media_key_up(&mut self, keycode: u32) {
        if (self.key_input.media.repeating.as_ref()).is_some_and(|(k, _)| *k == keycode) {
            self.stop_media_repeat();
        }
    }

    pub fn stop_media_repeat(&mut self) {
        self.key_input.media.repeating = None;
        if let Some(t) = self.key_input.media.repeat.take() {
            self.handle.remove(t);
        }
    }

    fn arm_media_repeat(&mut self, ms: u64) {
        let token = self.handle.insert_source(
            Timer::from_duration(Duration::from_millis(ms)),
            |_, _, state| {
                let Some((_, a)) = state.key_input.media.repeating.clone() else {
                    state.key_input.media.repeat = None;
                    return TimeoutAction::Drop;
                };
                state.run_media(&a);
                let rate = state.config.keyboard.repeat_rate.max(1) as u64;
                TimeoutAction::ToDuration(Duration::from_millis((1000 / rate).max(1)))
            },
        );
        match token {
            Ok(t) => self.key_input.media.repeat = Some(t),
            Err(e) => log::warn!("media: repeat timer: {}", e.error),
        }
    }

    /// The loudest a volume key steps the default sink to.
    fn volume_top(&self) -> f64 {
        repriseaudio::top(self.config.sounds.allow_boost)
    }

    pub fn run_media(&mut self, a: &Action) {
        let job = match a {
            Action::VolumeUp => Job::VolumeStep(1, self.volume_top()),
            Action::VolumeDown => Job::VolumeStep(-1, self.volume_top()),
            Action::Mute => Job::Mute,
            Action::MicMute => Job::MicMute(self.key_input.media.devices.input_monitor()),
            Action::BrightnessUp | Action::BrightnessDown => {
                let steps = if *a == Action::BrightnessUp { 1 } else { -1 };
                crate::displays::step(self, None, Value::Brightness, steps);
                self.show_display_osd(Value::Brightness);
                return;
            }
            Action::KbdBrightnessUp => Job::Kbd(1),
            Action::KbdBrightnessDown => Job::Kbd(-1),
            Action::PlayPause => return self.send_player("PlayPause"),
            Action::Next => return self.send_player("Next"),
            Action::Prev => return self.send_player("Previous"),
            Action::Stop => return self.send_player("Stop"),
            Action::Wifi => Job::Wifi,
            Action::Touchpad(on) => {
                self.set_touchpad(*on);
                return;
            }
            Action::Airplane => Job::Airplane,
            Action::RotationLock => {
                crate::autorotate::toggle_lock(self);
                return;
            }
            _ => return,
        };
        self.send_job(job);
    }

    fn send_player(&self, method: &'static str) {
        if let Some(job) = self.player_job(method) {
            self.send_job(job);
        }
    }

    /// A media key's call: `method` on the player the lock's strip and every single media control
    /// go to ([`Players::target`](reprisebus::mpris::Players::target)), by its unique bus name.
    pub(crate) fn player_job(&self, method: &'static str) -> Option<Job> {
        let (well_known, p) = self.preview_players.players.target()?;
        let identity = if p.identity.is_empty() {
            well_known
        } else {
            &p.identity
        };
        Some(Job::Player {
            method,
            bus: p.owner.clone(),
            name: player_name(identity),
        })
    }

    pub(crate) fn send_job(&self, job: Job) {
        if let Some(tx) = self.key_input.media.jobs.as_ref()
            && let Err(e) = tx.send(job)
        {
            log::warn!("media: the worker is gone; {:?} does nothing", e.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_volume_key_folds_into_one_step() {
        let step = |n| Job::VolumeStep(n, 1.0);
        let jobs = vec![step(1), step(1), step(-1), Job::Mute, step(1)];
        assert_eq!(coalesce(jobs), vec![step(1), Job::Mute, step(1)]);
        // A burst that cancels out still runs, so the OSD shows.
        assert_eq!(coalesce(vec![step(1), step(-1)]), vec![step(0)]);
        assert_eq!(
            coalesce(vec![step(1), Job::VolumeStep(1, 1.5)]),
            vec![Job::VolumeStep(2, 1.5)],
            "the burst takes the latest top"
        );
    }

    #[test]
    fn getvcp_reads_the_current_and_max_brightness() {
        assert_eq!(parse_getvcp("VCP 10 C 30 100\n"), Some((30, 100)));
        assert_eq!(parse_getvcp("VCP 10 ERR\n"), None);
        assert_eq!(parse_getvcp("VCP 14 SNC x05\n"), None);
        assert_eq!(parse_getvcp(""), None);
    }

    #[test]
    fn an_output_resolves_to_its_backlight_or_its_ddc_bus() {
        let d = TempDir::new("drm");
        let mk = |p: &str| std::fs::create_dir_all(d.0.join(p)).unwrap();
        mk("card1-eDP-1/amdgpu_bl1");
        mk("card1-eDP-1/i2c-6");
        std::fs::write(d.0.join("card1-eDP-1/amdgpu_bl1/max_brightness"), "65535\n").unwrap();
        mk("card1-DP-2/i2c-8");
        std::os::unix::fs::symlink("../../../i2c-5", d.0.join("card1-DP-2/ddc")).unwrap();
        mk("card1-HDMI-A-1");
        std::os::unix::fs::symlink("../../../i2c-3", d.0.join("card1-HDMI-A-1/ddc")).unwrap();
        mk("card1");

        assert_eq!(
            panel_for(&d.0, "eDP-1"),
            Some(Panel::Backlight("amdgpu_bl1".into()))
        );
        assert_eq!(panel_for(&d.0, "DP-2"), Some(Panel::Ddc(8)));
        assert_eq!(panel_for(&d.0, "HDMI-A-1"), Some(Panel::Ddc(3)));
        assert_eq!(panel_for(&d.0, "DP-1"), None);
        assert!(is_internal("eDP-1") && !is_internal("DP-2"));
    }

    #[test]
    fn a_connector_with_no_bus_of_its_own_is_unlisted_when_its_card_has_buses() {
        let d = TempDir::new("drm-unlisted");
        let mk = |p: &str| std::fs::create_dir_all(d.0.join(p)).unwrap();
        mk("card1-DP-1/device/device/i2c-4");
        mk("card1-eDP-1/device/device/i2c-4");
        mk("card0-Virtual-1/device/device");

        assert_eq!(
            panel_for(&d.0, "DP-1"),
            Some(Panel::DdcUnlisted("card1-DP-1".into()))
        );
        assert_eq!(panel_for(&d.0, "eDP-1"), None);
        assert_eq!(panel_for(&d.0, "Virtual-1"), None);
    }

    const DETECT: &str = "\
Display 1
   I2C bus:          /dev/i2c-4
   DRM connector:    card1-DP-1
   drm_connector_id: 839
   Monitor:          ABC:Monitor:1234

Invalid display
   I2C bus:          /dev/i2c-6
   DRM connector:    card1-HDMI-A-1
   Monitor:          ABC:Other:5678
";

    #[test]
    fn detect_pairs_a_connector_with_the_bus_of_its_own_block() {
        assert_eq!(parse_detect(DETECT, "card1-DP-1"), Some(4));
        assert_eq!(parse_detect(DETECT, "card1-HDMI-A-1"), Some(6));
        assert_eq!(parse_detect(DETECT, "card1-DP-2"), None);
        assert_eq!(
            parse_detect(
                "Display 1\n   I2C bus: /dev/i2c-4\nDisplay 2\n   DRM connector: card1-DP-1\n",
                "card1-DP-1"
            ),
            None
        );
    }

    #[test]
    fn level_keys_repeat_and_toggles_do_not() {
        assert!(repeats(&Action::VolumeUp));
        assert!(repeats(&Action::BrightnessDown));
        assert!(repeats(&Action::KbdBrightnessUp));
        assert!(!repeats(&Action::Mute));
        assert!(!repeats(&Action::PlayPause));
        assert!(!repeats(&Action::Wifi));
        assert!(!repeats(&Action::Airplane));
        assert!(!repeats(&Action::RotationLock));
        assert!(!repeats(&Action::Lock));
    }

    #[test]
    fn the_airplane_mode_key_toggles_airplane_mode() {
        const RFKILL: u32 = 247;
        let mut h = crate::harness::Harness::with_config(crate::config::Config::default());
        h.output("TEST-1", 1024, 768);
        let jobs = h.state.key_input.media.capture();
        h.key(RFKILL, true);
        h.key(RFKILL, false);
        assert_eq!(jobs.try_iter().collect::<Vec<_>>(), [Job::Airplane]);
    }

    #[test]
    fn the_mic_mute_key_toggles_a_monitor_picked_as_the_default_input() {
        const MICMUTE: u32 = 248;
        let mut h = crate::harness::Harness::with_config(crate::config::Config::default());
        h.output("TEST-1", 1024, 768);
        let sink = repriseaudio::Device {
            id: 5,
            name: "speakers".into(),
            serial: None,
            label: "Speakers".into(),
            volume: 1.0,
            mute: false,
            card: None,
            channels: Default::default(),
            route: None,
        };
        let monitor = repriseaudio::Device::monitor_of(&sink, 0.5, true, Default::default());
        let snap = repriseaudio::Snapshot {
            sources: vec![monitor],
            sinks: vec![sink],
            default_source: Some("speakers".into()),
            ..Default::default()
        };
        (h.state.key_input.media.devices).take(&snap, 1, std::time::Instant::now());
        let jobs = h.state.key_input.media.capture();
        for _ in 0..2 {
            h.key(MICMUTE, true);
            h.key(MICMUTE, false);
        }
        let toggle = Job::MicMute(Some(repriseaudio::monitor_id(5)));
        assert_eq!(
            jobs.try_iter().collect::<Vec<_>>(),
            [toggle.clone(), toggle]
        );
    }

    #[test]
    fn a_player_name_is_cut_to_64_chars() {
        assert_eq!(player_name("mpv"), "mpv");
        assert_eq!(player_name(&"\u{e9}".repeat(100)), "\u{e9}".repeat(64));
        assert_eq!(player_name("m\u{202e}p\u{0}v"), "mpv");
    }

    #[test]
    fn wpctl_volume_lines_parse() {
        assert_eq!(parse_wpctl_volume("Volume: 0.45\n"), Some((0.45, false)));
        assert_eq!(
            parse_wpctl_volume("Volume: 1.00 [MUTED]"),
            Some((1.0, true))
        );
        assert_eq!(parse_wpctl_volume("Volume: 1.20"), Some((1.2, false)));
        assert_eq!(parse_wpctl_volume("Volume: 2.00"), Some((1.5, false)));
        assert_eq!(parse_wpctl_volume("garbage"), None);
    }

    #[test]
    fn backlight_steps_are_a_twentieth_of_max_and_at_least_one() {
        let f = backlight_floor;
        assert_eq!(next_level(100, 1000, 1, f(1000)), 150);
        assert_eq!(next_level(10, 10, 1, f(10)), 10);
        assert_eq!(next_level(5, 10, 1, f(10)), 6);
        // The monitor's floor is 1% of max, at least one unit: down from the floor stays there.
        assert_eq!(next_level(1, 10, -1, f(10)), 1);
        assert_eq!(next_level(1000, 100_000, -1, f(100_000)), 1000);
        assert_eq!(next_level(5000, 100_000, -1, f(100_000)), 1000);
        // A level already under the floor is not raised by a down press.
        assert_eq!(next_level(0, 100_000, -1, f(100_000)), 0);
        assert_eq!(next_level(0, 10, -1, f(10)), 0);
        assert_eq!(next_level(1, 10, -1, 0), 0);
        assert_eq!(next_level(0, 10, -1, 0), 0);
    }

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let mut p = std::env::temp_dir();
            p.push(format!(
                "reprise-media-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
        fn device(&self, name: &str, kind: Option<&str>) {
            let d = self.0.join(name);
            std::fs::create_dir_all(&d).unwrap();
            if let Some(k) = kind {
                std::fs::write(d.join("type"), format!("{k}\n")).unwrap();
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_panels_own_backlight_beats_the_acpi_stub() {
        let d = TempDir::new("rank");
        d.device("acpi_video0", Some("firmware"));
        d.device("intel_backlight", Some("raw"));
        d.device("dell_backlight", Some("platform"));
        assert_eq!(
            pick_device(&d.0, |_| true).as_deref(),
            Some("intel_backlight")
        );

        let d = TempDir::new("rank-platform");
        d.device("acpi_video0", Some("firmware"));
        d.device("dell_backlight", Some("platform"));
        assert_eq!(
            pick_device(&d.0, |_| true).as_deref(),
            Some("dell_backlight")
        );

        let d = TempDir::new("rank-tie");
        d.device("b_backlight", Some("raw"));
        d.device("a_backlight", Some("raw"));
        assert_eq!(pick_device(&d.0, |_| true).as_deref(), Some("a_backlight"));

        let d = TempDir::new("rank-leds");
        d.device("acpi_video0", Some("firmware"));
        d.device("tpacpi::kbd_backlight", None);
        assert_eq!(pick_device(&d.0, |_| true).as_deref(), Some("acpi_video0"));
        assert_eq!(
            pick_device(&d.0, |n| n.ends_with("::kbd_backlight")).as_deref(),
            Some("tpacpi::kbd_backlight")
        );
        assert_eq!(pick_device(&d.0, |n| n == "nothing"), None);
    }

    #[test]
    fn percent_levels_convert_both_ways_and_keep_the_floor() {
        assert_eq!(to_percent(32768, 65535), 50);
        assert_eq!(to_percent(100, 100), 100);
        assert_eq!(to_percent(5, 0), 0);
        assert_eq!(from_percent(50, 65535, 655), 32768);
        assert_eq!(from_percent(0, 65535, backlight_floor(65535)), 655);
        assert_eq!(from_percent(0, 100, 0), 0);
        assert_eq!(from_percent(100, 255, 0), 255);
    }

    #[test]
    fn a_percent_step_is_five_and_holds_the_floor() {
        assert_eq!(step_percent(50, 1, 1), 55);
        assert_eq!(step_percent(98, 1, 1), 100);
        assert_eq!(step_percent(3, -1, 1), 1);
        assert_eq!(step_percent(1, -1, 1), 1);
        assert_eq!(
            step_percent(0, -1, 1),
            0,
            "a level under the floor is not raised"
        );
        assert_eq!(step_percent(2, -1, 0), 0);
        assert_eq!(step_percent(40, -2, 0), 30);
        assert_eq!(step_percent(50, 0, 1), 50);
    }

    fn read(display: &str, seq: u64) -> DisplayJob {
        DisplayJob::Read {
            display: display.into(),
            value: Value::Brightness,
            seq,
        }
    }

    fn set(display: &str, level: u8, seq: u64) -> DisplayJob {
        DisplayJob::Set {
            display: display.into(),
            value: Value::Brightness,
            level,
            seq,
        }
    }

    #[test]
    fn queued_jobs_fold_to_the_latest_of_each_kind() {
        let read = |seq| read("DP-2", seq);
        let set = |level, seq| set("DP-2", level, seq);
        assert_eq!(
            fold_display(vec![read(1), set(40, 2), set(45, 3), read(4), set(50, 5)]),
            vec![read(4), set(50, 5)]
        );
        assert_eq!(fold_display(vec![set(40, 1)]), vec![set(40, 1)]);
    }

    #[test]
    fn displays_sharing_a_lane_fold_apart() {
        assert_eq!(
            fold_display(vec![
                set("eDP-1", 40, 1),
                set("eDP-2", 60, 2),
                set("eDP-1", 45, 3)
            ]),
            vec![set("eDP-2", 60, 2), set("eDP-1", 45, 3)]
        );
    }

    #[test]
    fn a_timed_out_job_reports_the_display_as_not_answering() {
        assert_eq!(
            not_answering(&read("DP-2", 7)),
            DisplayReport {
                display: "DP-2".into(),
                value: Value::Brightness,
                seq: 7,
                outcome: Outcome::Read(None),
            }
        );
        assert_eq!(
            not_answering(&set("DP-2", 40, 8)).outcome,
            Outcome::Failed(None)
        );
    }

    #[test]
    fn the_sysfs_root_comes_from_the_environment() {
        assert_eq!(
            Sysfs::from_var(None),
            Sysfs {
                root: "/sys".into(),
                direct: false
            }
        );
        assert_eq!(
            Sysfs::from_var(Some("/tmp/fake".into())),
            Sysfs {
                root: "/tmp/fake".into(),
                direct: true
            }
        );
    }

    fn write(root: &Path, file: &str, text: &str) {
        let p = root.join(file);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn a_backlight_reads_and_writes_under_a_sysfs_root() {
        let d = TempDir::new("backlight");
        write(
            &d.0,
            "class/drm/card1-eDP-1/amdgpu_bl1/max_brightness",
            "65535",
        );
        write(&d.0, "class/backlight/amdgpu_bl1/brightness", "32768");
        write(&d.0, "class/backlight/amdgpu_bl1/max_brightness", "65535");
        let sysfs = Sysfs::from_var(Some(d.0.clone().into()));
        let mut lane = Lane::new();
        let mut buses = no_buses();
        let mut run =
            |job| zbus::block_on(perform_display(&mut buses, &sysfs, &mut lane, job)).outcome;

        assert_eq!(
            run(read("eDP-1", 1)),
            Outcome::Read(Some(Reading {
                level: 50,
                floor: 1
            }))
        );
        assert_eq!(run(set("eDP-1", 25, 2)), Outcome::Wrote);
        assert_eq!(
            std::fs::read_to_string(d.0.join("class/backlight/amdgpu_bl1/brightness")).unwrap(),
            "16384"
        );
        assert_eq!(run(read("DP-9", 3)), Outcome::Read(None));
        assert_eq!(run(set("eDP-1", 0, 4)), Outcome::Wrote);
        assert_eq!(
            std::fs::read_to_string(d.0.join("class/backlight/amdgpu_bl1/brightness")).unwrap(),
            "0",
            "level 0 is off, under the floor"
        );
    }

    /// A sysfs root with DP-2 on DDC bus 8, and a fake `ddcutil` running `script` in it.
    /// The lane runs it through `sh`: exec'ing a file this process just wrote can fail with ETXTBSY while another test thread forks.
    fn ddc_fixture(tag: &str, script: &str) -> (TempDir, Sysfs, Lane) {
        let d = TempDir::new(tag);
        std::fs::create_dir_all(d.0.join("class/drm/card1-DP-2/i2c-8")).unwrap();
        let bin = d.0.join("ddcutil");
        write(&d.0, "ddcutil", &format!("{script}\n"));
        let sysfs = Sysfs::from_var(Some(d.0.clone().into()));
        let lane = Lane {
            ddcutil: vec!["sh".into(), bin.to_str().unwrap().into()],
            ..Lane::new()
        };
        (d, sysfs, lane)
    }

    #[test]
    fn an_unlisted_connector_takes_its_bus_from_one_detect() {
        let (d, sysfs, lane) = ddc_fixture(
            "ddc-unlisted",
            &format!(
                r#"here="$(dirname "$0")"
case "$*" in
*detect*) echo detect >> "$here/detects"; cat <<'END'
{DETECT}END
;;
*getvcp*) echo "VCP 10 C 450 450" ;;
*setvcp*) echo "$*" > "$here/set" ;;
esac"#
            ),
        );
        std::fs::create_dir_all(d.0.join("class/drm/card1-DP-1/device/device/i2c-4")).unwrap();
        let (jobs, rx) = std::sync::mpsc::channel();
        let (tx, reports) = std::sync::mpsc::channel();
        jobs.send(read("DP-1", 1)).unwrap();
        jobs.send(set("DP-1", 50, 2)).unwrap();
        drop(jobs);
        run_lane(rx, &sysfs, lane, JOB_TIMEOUT, |r| {
            tx.send(r.outcome).unwrap()
        });

        assert_eq!(
            reports.try_iter().collect::<Vec<_>>(),
            vec![
                Outcome::Read(Some(Reading {
                    level: 100,
                    floor: 0
                })),
                Outcome::Wrote
            ]
        );
        assert_eq!(
            std::fs::read_to_string(d.0.join("set")).unwrap().trim(),
            "--bus 4 --skip-ddc-checks --noverify setvcp 10 225"
        );
        assert_eq!(
            std::fs::read_to_string(d.0.join("detects")).unwrap(),
            "detect\n"
        );
    }

    #[test]
    fn a_ddc_monitor_converts_its_own_maximum_to_percent() {
        let (d, sysfs, mut lane) = ddc_fixture(
            "ddc",
            r#"case "$*" in
*getvcp*) echo "VCP 10 C 30 200" ;;
*setvcp*) echo "$*" > "$(dirname "$0")/set" ;;
esac"#,
        );
        let mut buses = no_buses();
        let mut run =
            |job| zbus::block_on(perform_display(&mut buses, &sysfs, &mut lane, job)).outcome;

        assert_eq!(
            run(set("DP-2", 50, 1)),
            Outcome::Wrote,
            "a set with no maximum yet reads it first"
        );
        assert_eq!(
            std::fs::read_to_string(d.0.join("set")).unwrap().trim(),
            "--bus 8 --skip-ddc-checks --noverify setvcp 10 100"
        );
        assert_eq!(
            run(read("DP-2", 2)),
            Outcome::Read(Some(Reading {
                level: 15,
                floor: 0
            }))
        );
    }

    #[test]
    fn a_missing_ddcutil_is_tried_once() {
        let mut lane = Lane {
            ddcutil: vec!["/nonexistent/ddcutil".into()],
            ..Lane::new()
        };
        assert_eq!(zbus::block_on(ddc_read(&mut lane, 8)), None);
        assert!(
            lane.ddcutil.is_empty(),
            "a ddcutil that is not installed is dropped from the lane"
        );
    }

    #[test]
    fn a_monitor_that_hangs_past_the_timeout_reports_a_failed_set() {
        let (_d, sysfs, lane) = ddc_fixture("ddc-hang", "sleep 5");
        let (jobs, rx) = std::sync::mpsc::channel();
        let (tx, reports) = std::sync::mpsc::channel();
        jobs.send(set("DP-2", 40, 9)).unwrap();
        drop(jobs);
        let started = std::time::Instant::now();
        run_lane(rx, &sysfs, lane, Duration::from_millis(200), |r| {
            tx.send(r).unwrap()
        });
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            reports.try_iter().collect::<Vec<_>>(),
            vec![not_answering(&set("DP-2", 40, 9))]
        );
    }
}
