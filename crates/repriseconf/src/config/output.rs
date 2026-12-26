pub use repriselogin::machine::Transform;

use crate::displays::Plug;
use crate::hz_string;
use crate::outputs::entry_for;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutputConfig {
    pub name: String,
    /// As [`crate::displays::monitor_ids`] names it; None counts for any monitor on `name`.
    pub monitor: Option<String>,
    /// As the entry has it; [`OutputConfig::set_scale`] is what it means.
    pub scale: Option<f32>,
    pub mode: Option<OutputMode>,
    pub adaptive_sync: Option<VrrPolicy>,
    /// None stands a panel that is mounted turned upright, and turns no other screen.
    pub transform: Option<Transform>,
    pub position: Option<(i32, i32)>,
    pub primary: bool,
    /// An ICC profile whose `vcgt` calibration goes into the output's gamma table.
    pub icc_profile: Option<std::path::PathBuf>,
}

impl OutputConfig {
    /// Whether the entry gives its output a mode, a turn or a place.
    pub fn arranges(&self) -> bool {
        let turned = self.transform.is_some_and(|t| t != Transform::Normal);
        self.mode.is_some() || self.position.is_some() || turned
    }

    /// The scale the entry sets: 1 when it arranges its output without naming one, as its
    /// neighbours' places count on that size. None leaves it to [`crate::displays::default_scale`].
    pub fn set_scale(&self) -> Option<f32> {
        self.scale.or(self.arranges().then_some(1.0))
    }
}

/// The one of `outputs` that counts for the monitor `id` on `connector` ([`entry_for`]).
pub fn output_entry<'a>(
    outputs: &'a [OutputConfig],
    connector: &str,
    id: &str,
) -> Option<&'a OutputConfig> {
    let keys = outputs.iter().map(|o| (o.name.as_str(), o.monitor.as_deref()));
    entry_for(keys, connector, id).map(|i| &outputs[i])
}

/// The connector of the first of `outputs` marked primary. An entry that another one beats for the
/// `connected` monitor, or whose own monitor is not there, is passed over.
pub fn primary_output<'a>(outputs: &'a [OutputConfig], connected: &[Plug]) -> Option<&'a str> {
    let counts = |o: &&OutputConfig| match connected.iter().find(|(_, c)| *c == o.name) {
        Some((id, c)) => output_entry(outputs, c, id).is_some_and(|e| e.monitor == o.monitor),
        None => o.monitor.is_none(),
    };
    outputs.iter().filter(|o| o.primary).find(counts).map(|o| o.name.as_str())
}

/// `adaptive_sync`: `Fullscreen` turns it on while the focused window fills the output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VrrPolicy {
    #[default]
    Off,
    On,
    Fullscreen,
}

impl VrrPolicy {
    /// The policy a key's word names: only `"fullscreen"`, as on and off are `true` and `false`.
    pub fn word(w: &str) -> Option<VrrPolicy> {
        (w == "fullscreen").then_some(VrrPolicy::Fullscreen)
    }

    pub fn of(on: bool) -> VrrPolicy {
        if on { VrrPolicy::On } else { VrrPolicy::Off }
    }
}

/// A mode request from `mode = "1920x1080"` or `"1920x1080@59.94"`, read as the login screen's
/// is: sides 1 to 16384, the refresh (above 0, at most 1000 Hz) in mHz like Smithay's `output::Mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputMode {
    pub width: i32,
    pub height: i32,
    pub refresh_mhz: Option<i32>,
}

impl OutputMode {
    pub fn parse(s: &str) -> Result<OutputMode, String> {
        let m = repriselogin::machine::LoginMode::parse(s).map_err(|e| format!("mode {e}"))?;
        Ok(OutputMode {
            width: m.width as i32,
            height: m.height as i32,
            refresh_mhz: m.refresh_mhz.map(|r| r as i32),
        })
    }

    /// Index of the best of `modes` (in the output's order) of the same size: the closest refresh
    /// when one was asked for, else the preferred one, else the highest refresh.
    pub fn pick(&self, modes: &[OfferedMode]) -> Option<usize> {
        let same_size = modes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.width == self.width && m.height == self.height);
        match self.refresh_mhz {
            Some(want) => same_size.min_by_key(|(_, m)| (m.refresh_mhz - want).abs()),
            None => same_size.max_by_key(|(_, m)| (m.preferred, m.refresh_mhz)),
        }
        .map(|(i, _)| i)
    }
}

impl std::fmt::Display for OutputMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)?;
        match self.refresh_mhz {
            Some(mhz) => write!(f, "@{}", hz_string(mhz)),
            None => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfferedMode {
    pub width: i32,
    pub height: i32,
    pub refresh_mhz: i32,
    pub preferred: bool,
}

/// How far from the origin a head may sit: the layout's arithmetic is i32, and
/// 2^24 leaves room for size and neighbours.
pub const MAX_POSITION: i32 = 1 << 24;

/// An output scale as the compositor runs it: the nearest quarter step,
/// clamped to 1..=4, 1 for anything that is not a number.
pub fn quarter_scale(scale: f32) -> f32 {
    if scale.is_finite() { ((scale * 4.0).round() / 4.0).clamp(1.0, 4.0) } else { 1.0 }
}
