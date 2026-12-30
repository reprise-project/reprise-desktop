//! What a snap group's windows share across a restart, and the zone one of them goes back into. It
//! stays unsnapped when the monitor is gone.

use crate::outputset::MonitorId;
use crate::snap::Splits;
use crate::window::WindowId;
use reprisekit::snaplayouts::{ZONE_MAX, ZoneLayout};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSnap {
    /// Of the output it was on.
    pub monitor: MonitorId,
    pub desktop: usize,
    /// Its layout (`ZoneLayout`).
    pub columns: bool,
    #[serde(deserialize_with = "bands")]
    pub bands: Vec<(f64, u32)>,
    /// None: as the layout cuts them.
    pub splits: Option<Splits>,
}

/// As [`ZoneLayout::parse`] gives them: other bands cannot be cut into zones.
fn bands<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(f64, u32)>, D::Error> {
    let bands = Vec::<(f64, u32)>::deserialize(d)?;
    let cut = |&(weight, parts): &(f64, u32)| {
        weight.is_finite() && weight > 0.0 && (1..=ZONE_MAX as u32).contains(&parts)
    };
    if !(1..=ZONE_MAX).contains(&bands.len()) || !bands.iter().all(cut) {
        return Err(D::Error::custom("not the bands of a snap layout"));
    }
    Ok(bands)
}

impl SavedSnap {
    pub fn layout(&self) -> ZoneLayout {
        ZoneLayout { columns: self.columns, bands: self.bands.clone() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resnap {
    pub monitor: MonitorId,
    pub desktop: usize,
    pub layout: ZoneLayout,
    pub splits: Option<Splits>,
    pub zone: usize,
    /// [`crate::session::SavedWindow::before`]
    pub before: Option<crate::windowrules::Remembered>,
    /// The members already back, whose group it joins.
    pub with: Vec<WindowId>,
    /// It came back by order alone, for the log.
    pub guessed: bool,
}
