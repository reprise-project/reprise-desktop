//! The Display page: the outputs the compositor lists (`repriseapp::heads`), where each is placed,
//! the one the page shows, and what is picked for it against what it runs and the file says.

use std::path::PathBuf;

use repriseapp::heads::{AdaptiveSync, Head, HeadConfig, HeadMode, HeadSet, Transform};
use repriseconf::config::VrrPolicy;
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::arrange::{self, Arrange, Tile};
use reprisekit::controls::combo::{COMBO_H, Combo};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::raster::Rect;
use reprisekit::text::{Align, escape_mnemonic};
use reprisekit::trackbar::{self, TrackBar};

use crate::outputwrite::SavedVrr;
use crate::pages::Area;
use crate::registry::Page;

use crate::model::Label;
use repriseconf::projection::{self, Home, Projection, Screen};
use reprisekit::tr;

/// How many rows the Scale combo has: 100% to 400% in quarter steps, the scales `[[outputs]] scale`
/// takes.
pub const SCALE_ROWS: usize = 13;

/// The smallest desktop, in logical pixels, a scale leaves without a warning: the size Reprise's
/// windows and dialogs are laid out to fit.
const MIN_DESKTOP: (i32, i32) = (800, 600);

/// How many rows the Color profile combo's list shows before it scrolls.
const PROFILE_ROWS: usize = 12;

/// A mirrored transform in force shows as a fifth row, so the combo tells the truth; picking any
/// row leaves it.
const ORIENTATIONS: [(Label, Transform); 4] = [
    (|| tr!("displaypage-landscape"), Transform::Normal),
    (|| tr!("displaypage-portrait"), Transform::Rotate90),
    (
        || tr!("displaypage-landscape-flipped"),
        Transform::Rotate180,
    ),
    (|| tr!("displaypage-portrait-flipped"), Transform::Rotate270),
];

/// The Variable refresh rate combo's rows.
pub const VRR_ROWS: [(Label, VrrPolicy); 3] = [
    (|| tr!("displaypage-off"), VrrPolicy::Off),
    (|| tr!("displaypage-on"), VrrPolicy::On),
    (
        || tr!("displaypage-full-screen-windows-only"),
        VrrPolicy::Fullscreen,
    ),
];

/// What the page has picked for its output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pick {
    pub mode: Option<HeadMode>,
    pub transform: Transform,
    pub scale: f64,
    pub vrr: VrrPolicy,
}

/// An output's VRR policy from what it runs and what the file says: the compositor reports only
/// whether VRR runs now, so "fullscreen" comes from the file.
fn vrr_of(runs: AdaptiveSync, saved: VrrPolicy) -> VrrPolicy {
    match (runs, saved) {
        (AdaptiveSync::Unsupported, _) => VrrPolicy::Off,
        (_, VrrPolicy::Fullscreen) => VrrPolicy::Fullscreen,
        (AdaptiveSync::On, _) => VrrPolicy::On,
        (AdaptiveSync::Off, _) => VrrPolicy::Off,
    }
}

/// What OK or Apply asks of the outputs.
#[derive(Clone, Debug, PartialEq)]
pub struct Changes {
    /// Each output whose VRR pick moved, with its new policy.
    pub vrr: Vec<(String, VrrPolicy)>,
    /// One configuration: each output's mode, transform and scale that moved and, when the
    /// arrangement moved, every output's place.
    pub set: HeadSet,
    /// What the outputs in `set` run now, which a No or a timeout puts back.
    pub back: HeadSet,
    /// The output picked as the primary one, when that moved.
    pub primary: Option<String>,
    /// Each output whose colour profile pick moved, with the new one (None: no profile).
    pub profiles: Vec<(String, Option<PathBuf>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Display {
    /// Every head the compositor lists, off ones too, in its order: the displays the "Multiple
    /// displays" combo numbers.
    connected: Vec<Head>,
    heads: Vec<Head>,
    monitor: usize,
    /// One per head: what the page has picked for it, kept while another output is shown.
    picks: Vec<Pick>,
    places: Vec<(i32, i32)>,
    primary_saved: Option<String>,
    /// `primary_saved` before the pick being written, which a failed write puts back.
    primary_before: Option<String>,
    primary: Option<String>,
    /// The "Multiple displays" row picked, while it differs from what the displays show.
    projection: Option<Projection>,
    /// Each connected display's home by name, which Extend puts it back to (`projection::homes`).
    pub homes: Vec<(String, Home)>,
    /// Whether the compositor has saved layouts in `displays.toml`, which Forget drops.
    pub layouts_saved: bool,
    /// Whether iio-sensor-proxy reports an accelerometer; None until read.
    pub sensor: Option<bool>,
    /// The display profiles found, the Color profile combo's rows after None.
    profiles: Vec<reprisefs::icc::Listed>,
    /// `[[outputs]] icc_profile` as the file has it, by output.
    profiles_saved: Vec<(String, PathBuf)>,
    /// The saved profiles whose file the listing found gone.
    profiles_gone: Vec<PathBuf>,
    /// Profile picks not yet written, by output.
    profile_picks: Vec<(String, Option<PathBuf>)>,
    /// `adaptive_sync` as the file has it.
    vrr_saved: SavedVrr,
}

/// A mode's size as the layout sees it under `transform` and `scale`: turned a quarter swaps the
/// sides, and the scale divides them.
pub fn logical_size(mode: Option<HeadMode>, transform: Transform, scale: f64) -> (i32, i32) {
    let Some(m) = mode else {
        return (0, 0);
    };
    let (w, h) = match transform {
        Transform::Rotate90
        | Transform::Rotate270
        | Transform::Flipped90
        | Transform::Flipped270 => (m.height, m.width),
        _ => (m.width, m.height),
    };
    let s = if scale > 0.0 { scale } else { 1.0 };
    (
        (f64::from(w) / s).round() as i32,
        (f64::from(h) / s).round() as i32,
    )
}

impl Display {
    pub fn with_heads(heads: Vec<Head>) -> Display {
        let mut d = Display::default();
        d.set_heads(heads);
        d
    }

    /// The compositor's new list. A picked arrangement stays while the outputs keep their places and
    /// sizes; an output's unapplied picks stay while it runs what it ran.
    pub fn set_heads(&mut self, heads: Vec<Head>) {
        let was = self.head().cloned();
        let old_layout = self.layout_of_heads();
        let places = std::mem::take(&mut self.places);
        let old: Vec<(Head, Pick)> = std::mem::take(&mut self.heads)
            .into_iter()
            .zip(std::mem::take(&mut self.picks))
            .collect();
        self.connected = heads.clone();
        self.heads = heads.into_iter().filter(|h| h.enabled).collect();
        let now = self.showing();
        self.projection = self.projection.filter(|p| Some(*p) != now);
        self.places = if self.layout_of_heads() == old_layout && places.len() == self.heads.len() {
            places
        } else {
            self.heads.iter().map(|h| h.position).collect()
        };
        self.monitor = was
            .as_ref()
            .and_then(|w| self.heads.iter().position(|h| h.name == w.name))
            .unwrap_or(0);
        self.picks = (self.heads.iter())
            .map(|h| {
                old.iter()
                    .find(|(o, _)| o.name == h.name && self.running(o) == self.running(h))
                    .map_or_else(|| self.running(h), |(_, p)| *p)
            })
            .collect();
    }

    fn layout_of_heads(&self) -> Vec<Tile> {
        self.heads
            .iter()
            .map(|h| Tile {
                number: self.number(&h.name),
                name: h.name.clone(),
                pos: h.position,
                size: logical_size(h.current_mode(), h.transform, h.scale),
            })
            .collect()
    }

    /// The primary the session runs (`outputwrite::session_primary`); a pick not yet applied
    /// stays.
    pub fn set_primary_saved(&mut self, name: Option<String>) {
        if self.primary == self.primary_saved {
            self.primary = name.clone();
        }
        self.primary_saved = name;
    }

    /// Whether a primary was taken from the session.
    pub fn holds_primary(&self) -> bool {
        self.primary_saved.is_some()
    }

    /// The picked primary was written.
    pub fn primary_saved(&mut self) {
        self.primary_before = std::mem::replace(&mut self.primary_saved, self.primary.clone());
    }

    /// The picked primary failed to write: the page goes back to the one saved before it, unless
    /// another was picked since.
    pub fn primary_unsaved(&mut self) {
        let failed = std::mem::replace(&mut self.primary_saved, self.primary_before.take());
        if self.primary == failed {
            self.primary = self.primary_saved.clone();
        }
    }

    /// The listing: the profiles `found`, and the saved ones whose file is `gone`.
    pub fn set_profiles(&mut self, found: Vec<reprisefs::icc::Listed>, gone: Vec<PathBuf>) {
        self.profiles = found;
        self.profiles_gone = gone;
    }

    /// Every saved profile's file, for the listing to look for.
    pub fn saved_profile_files(&self) -> Vec<PathBuf> {
        self.profiles_saved.iter().map(|(_, p)| p.clone()).collect()
    }

    /// The `[[outputs]] icc_profile` entries the file has.
    pub fn set_profiles_saved(&mut self, saved: Vec<(String, PathBuf)>) {
        self.profiles_saved = saved;
    }

    fn profile_saved(&self, name: &str) -> Option<&PathBuf> {
        (self.profiles_saved.iter())
            .find(|(n, _)| n == name)
            .map(|(_, p)| p)
    }

    /// Output `name`'s saved profile when the list lacks it: the combo's row past the list.
    fn profile_unlisted(&self, name: &str) -> Option<&PathBuf> {
        self.profile_saved(name)
            .filter(|p| !self.profiles.iter().any(|l| l.path == **p))
    }

    /// Output `name`'s profile as picked, else as the file has it.
    pub fn profile_of(&self, name: &str) -> Option<&PathBuf> {
        match self.profile_picks.iter().find(|(n, _)| n == name) {
            Some((_, p)) => p.as_ref(),
            None => self.profile_saved(name),
        }
    }

    /// The picked profiles were written.
    pub fn profiles_written(&mut self) {
        for (name, p) in std::mem::take(&mut self.profile_picks) {
            self.profiles_saved.retain(|(n, _)| *n != name);
            if let Some(p) = p {
                self.profiles_saved.push((name, p));
            }
        }
    }

    /// The Color profile combo's rows (None, then each profile found, then the shown output's
    /// saved one when it is not among them, by file name) and the picked one's row.
    pub fn profile_rows(&self) -> (Vec<String>, usize) {
        let mut rows = vec![tr!("displaypage-none")];
        rows.extend(self.profiles.iter().map(|l| l.name.clone()));
        let Some(name) = self.head().map(|h| h.name.as_str()) else {
            return (rows, 0);
        };
        let own = self.profile_unlisted(name);
        if let Some(p) = own {
            let file = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
            rows.push(match self.profiles_gone.contains(p) {
                true => tr!("displaypage-profile-missing", file = file.as_ref()),
                false => file.into_owned(),
            });
        }
        let at = match self.profile_of(name) {
            None => 0,
            Some(p) => match self.profiles.iter().position(|l| l.path == *p) {
                Some(i) => i + 1,
                None if own == Some(p) => rows.len() - 1,
                None => 0,
            },
        };
        (rows, at)
    }

    /// Combo row `row` for the shown output: 0 is no profile, the row past the list its saved one.
    pub fn pick_profile(&mut self, row: usize) {
        let Some(name) = self.head().map(|h| h.name.clone()) else {
            return;
        };
        let p = match row {
            0 => None,
            r => match self.profiles.get(r - 1) {
                Some(l) => Some(l.path.clone()),
                None => match self.profile_unlisted(&name) {
                    Some(p) if r == self.profiles.len() + 1 => Some(p.clone()),
                    _ => return,
                },
            },
        };
        self.profile_picks.retain(|(n, _)| *n != name);
        if self.profile_saved(&name) != p.as_ref() {
            self.profile_picks.push((name, p));
        }
    }

    /// The index of the primary output among those listed: the one picked, else the first, as the
    /// compositor falls back. None while the picked one is off: the output standing in for it is
    /// not the lasting primary, which a pick can make it.
    pub fn primary_index(&self) -> Option<usize> {
        let Some(p) = self.primary.as_deref() else {
            return Some(0);
        };
        (self.heads.iter().position(|h| h.name == p))
            .or_else(|| (!self.connected.iter().any(|h| h.name == p)).then_some(0))
    }

    /// Make the shown output the primary one.
    pub fn make_primary(&mut self) {
        if let Some(h) = self.head() {
            self.primary = Some(h.name.clone());
        }
    }

    /// The tiles of the arrangement well: each output at its picked place, the shown one at the
    /// size its picks give it.
    pub fn tiles(&self) -> Vec<Tile> {
        self.heads
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let size = match self.picks.get(i) {
                    Some(p) => logical_size(p.mode, p.transform, p.scale),
                    None => logical_size(h.current_mode(), h.transform, h.scale),
                };
                Tile {
                    number: self.number(&h.name),
                    name: h.name.clone(),
                    pos: self.places.get(i).copied().unwrap_or(h.position),
                    size,
                }
            })
            .collect()
    }

    /// The well moved: take its places and its picked tile.
    pub fn set_arrangement(&mut self, a: &Arrange) {
        if a.tiles.len() == self.heads.len() {
            self.places = a.tiles.iter().map(|t| t.pos).collect();
        }
        self.pick_monitor(a.selected);
    }

    /// A pick parted or overlapped the arrangement `before` it: the others close up around the
    /// shown output on their old sides ([`arrange::resize`]). Outputs that already overlapped
    /// (mirrored by hand) are left as they are.
    fn resettle(&mut self, before: &[Tile]) {
        let mut tiles = self.tiles();
        if arrange::whole(before) && !arrange::whole(&tiles) {
            arrange::resize(before, &mut tiles, self.monitor);
            self.places = tiles.iter().map(|t| t.pos).collect();
        }
    }

    fn moved(&self) -> bool {
        self.heads
            .iter()
            .zip(&self.places)
            .any(|(h, p)| h.position != *p)
    }

    /// The outputs in the layout, as they run.
    pub fn heads(&self) -> &[Head] {
        &self.heads
    }

    #[cfg(test)]
    pub fn names(&self) -> Vec<String> {
        self.heads.iter().map(|h| h.name.clone()).collect()
    }

    /// Every connected display's name, off ones too: Identify numbers them by their place here.
    pub fn connected_names(&self) -> Vec<String> {
        self.connected.iter().map(|h| h.name.clone()).collect()
    }

    /// Output `name`'s number: its place among the connected displays, as the "Multiple displays"
    /// rows and the display switcher count, so it stays while another display is off.
    pub fn number(&self, name: &str) -> u32 {
        (self.connected.iter())
            .position(|h| h.name == name)
            .map_or(0, |i| i as u32 + 1)
    }

    /// Output `name`'s label: its [`Display::number`] and its name among the connected displays.
    pub fn label(&self, name: &str) -> String {
        let at = self.connected.iter().position(|h| h.name == name);
        let names = head_names(&self.connected);
        let shown = at.and_then(|i| names.get(i)).map_or(name, String::as_str);
        head_label(self.number(name) as usize, shown)
    }

    pub fn monitor(&self) -> usize {
        self.monitor
    }

    pub fn head(&self) -> Option<&Head> {
        self.heads.get(self.monitor)
    }

    pub fn head_named(&self, name: &str) -> Option<&Head> {
        self.heads.iter().find(|h| h.name == name)
    }

    pub fn pick(&self) -> Option<Pick> {
        self.picks.get(self.monitor).copied()
    }

    fn pick_mut(&mut self) -> Option<&mut Pick> {
        self.picks.get_mut(self.monitor)
    }

    /// Whether the picks differ from what the outputs run and the file says.
    pub fn dirty(&self) -> bool {
        self.heads
            .iter()
            .zip(&self.picks)
            .any(|(h, p)| *p != self.running(h))
            || self.moved()
            || self.primary != self.primary_saved
            || self.projection.is_some()
            || !self.profile_picks.is_empty()
    }

    /// Whether the output runs a mode outside its list. No mode change is offered then: a No or a
    /// timeout could not put that mode back.
    pub fn mode_locked(&self) -> bool {
        self.head().is_some_and(|h| h.current_mode().is_none())
    }

    /// The picks back to what the outputs run and the file says.
    pub fn reset(&mut self) {
        self.projection = None;
        self.picks = self.heads.iter().map(|h| self.running(h)).collect();
        self.places = self.heads.iter().map(|h| h.position).collect();
        self.primary = self.primary_saved.clone();
        self.profile_picks.clear();
    }

    /// What `h` runs, as the page shows it.
    pub fn running(&self, h: &Head) -> Pick {
        Pick {
            mode: h.current_mode(),
            transform: h.transform,
            scale: h.scale,
            vrr: vrr_of(h.adaptive_sync, self.vrr_saved.of(&h.name)),
        }
    }

    pub fn set_vrr_saved(&mut self, saved: SavedVrr) {
        self.vrr_saved = saved;
    }

    /// Output `name`'s `adaptive_sync` was written as `p`.
    pub fn vrr_written(&mut self, name: &str, p: VrrPolicy) {
        self.vrr_saved.set(name, p);
    }

    /// Output `name`'s VRR pick back to what it runs.
    pub fn reset_vrr(&mut self, name: &str) {
        let Some(i) = self.heads.iter().position(|h| h.name == name) else {
            return;
        };
        let vrr = self.running(&self.heads[i]).vrr;
        if let Some(p) = self.picks.get_mut(i) {
            p.vrr = vrr;
        }
    }

    /// What Apply asks for: every output's picks that differ from what it runs. A mode is never
    /// asked of an output that runs one outside its list ([`Display::mode_locked`]).
    pub fn changes(&self) -> Option<Changes> {
        let mut vrr = Vec::new();
        let mut set: HeadSet = Vec::new();
        for (h, p) in self.heads.iter().zip(&self.picks) {
            let now = self.running(h);
            if h.adaptive_sync != AdaptiveSync::Unsupported && p.vrr != now.vrr {
                vrr.push((h.name.clone(), p.vrr));
            }
            let cfg = HeadConfig {
                mode: p.mode.filter(|m| now.mode.is_some_and(|n| !n.same(m))),
                transform: (p.transform != now.transform).then_some(p.transform),
                scale: (p.scale != now.scale).then_some(p.scale),
                ..HeadConfig::default()
            };
            if cfg != HeadConfig::default() {
                set.push((h.name.clone(), cfg));
            }
        }
        // A moved arrangement places every output, so the file and the layout agree on all of them.
        if self.moved() {
            for (o, at) in self.heads.iter().zip(&self.places) {
                match set.iter_mut().find(|(n, _)| *n == o.name) {
                    Some((_, c)) => c.position = Some(*at),
                    None => set.push((
                        o.name.clone(),
                        HeadConfig {
                            position: Some(*at),
                            ..HeadConfig::default()
                        },
                    )),
                }
            }
        }
        if let Some(planned) = self.projection_set() {
            set = planned;
        }
        let back = set
            .iter()
            .filter_map(|(n, _)| {
                let o = self.connected.iter().find(|h| h.name == *n)?;
                Some((n.clone(), o.state()))
            })
            .collect();
        let primary = self
            .primary
            .clone()
            .filter(|_| self.primary != self.primary_saved);
        let profiles = (self.profile_picks.iter())
            .filter(|(n, _)| self.head_named(n).is_some())
            .cloned()
            .collect::<Vec<_>>();
        let any = !vrr.is_empty() || !set.is_empty() || primary.is_some() || !profiles.is_empty();
        any.then_some(Changes {
            vrr,
            set,
            back,
            primary,
            profiles,
        })
    }

    fn screens(&self) -> Vec<Screen> {
        (self.connected.iter())
            .map(|h| Screen {
                name: h.name.clone(),
                modes: (h.modes.iter())
                    .map(|m| projection::Mode {
                        width: m.width,
                        height: m.height,
                        refresh_mhz: m.refresh_mhz,
                        preferred: m.preferred,
                    })
                    .collect(),
                current: h.current.filter(|_| h.enabled),
                enabled: h.enabled,
                position: h.position,
                scale: h.scale,
                turned: matches!(
                    h.transform,
                    Transform::Rotate90
                        | Transform::Rotate270
                        | Transform::Flipped90
                        | Transform::Flipped270
                ),
                home: (self.homes.iter())
                    .find(|(n, _)| *n == h.name)
                    .map(|(_, home)| *home)
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// What the displays show now; None with fewer than two connected.
    fn showing(&self) -> Option<Projection> {
        (self.connected.len() >= 2).then(|| projection::current(&self.screens()))
    }

    /// The "Multiple displays" combo's rows and the picked one's; None with fewer than two
    /// displays connected. A third display shown alone is a fifth row, so the combo tells the
    /// truth.
    fn projection_choices(&self) -> Option<(Vec<Projection>, usize)> {
        let now = self.showing()?;
        let mut rows = Projection::ALL.to_vec();
        if now.index().is_none() {
            rows.push(now);
        }
        let picked = self.projection.unwrap_or(now);
        Some((
            rows.clone(),
            rows.iter().position(|p| *p == picked).unwrap_or(0),
        ))
    }

    pub fn projection_rows(&self) -> Option<(Vec<String>, usize)> {
        let (rows, sel) = self.projection_choices()?;
        Some((rows.iter().map(|p| p.row()).collect(), sel))
    }

    /// Pick row `row` of the "Multiple displays" combo; picking what the displays show drops the
    /// pick.
    pub fn pick_projection(&mut self, row: usize) {
        let Some(p) = self
            .projection_choices()
            .and_then(|(rows, _)| rows.get(row).copied())
        else {
            return;
        };
        self.projection = (self.showing() != Some(p)).then_some(p);
    }

    /// What Apply asks of every connected display for the picked "Multiple displays" row: on or
    /// off, its mode, place and scale. It replaces the other picks but the primary and VRR.
    fn projection_set(&self) -> Option<HeadSet> {
        let p = self.projection?;
        let plan = projection::plan(&self.screens(), self.primary.as_deref(), p)?;
        Some(
            (self.connected.iter().zip(plan))
                .map(|(h, w)| {
                    let cfg = HeadConfig {
                        enabled: Some(w.enabled),
                        mode: w.mode.and_then(|i| h.modes.get(i).copied()),
                        position: Some(w.position),
                        scale: Some(w.scale),
                        ..HeadConfig::default()
                    };
                    (h.name.clone(), cfg)
                })
                .collect(),
        )
    }

    /// Show output `i` with its own picks; every output's picks, the arrangement and the primary
    /// pick stay until Apply or Cancel.
    pub fn pick_monitor(&mut self, i: usize) {
        if i < self.heads.len() {
            self.monitor = i;
        }
    }

    fn modes(&self) -> Vec<HeadMode> {
        let mut m = self.head().map(|h| h.modes.clone()).unwrap_or_default();
        sort_modes(&mut m);
        m
    }

    /// The distinct sizes, in the trackbar's order.
    pub fn resolutions(&self) -> Vec<(i32, i32)> {
        let mut out: Vec<(i32, i32)> = Vec::new();
        for m in self.modes() {
            if !out.contains(&(m.width, m.height)) {
                out.push((m.width, m.height));
            }
        }
        out
    }

    /// The trackbar tick of the picked size.
    pub fn resolution_index(&self) -> usize {
        let Some(m) = self.pick().and_then(|p| p.mode) else {
            return 0;
        };
        self.resolutions()
            .iter()
            .position(|s| *s == (m.width, m.height))
            .unwrap_or(0)
    }

    /// Tick `r`: the mode of that size whose refresh is nearest the picked one's.
    pub fn pick_resolution(&mut self, r: usize) {
        if self.mode_locked() {
            return;
        }
        let Some(&size) = self.resolutions().get(r) else {
            return;
        };
        let before = self.tiles();
        let want = self
            .pick()
            .and_then(|p| p.mode)
            .map_or(0, |m| m.refresh_mhz);
        let best = self
            .modes()
            .into_iter()
            .filter(|m| (m.width, m.height) == size)
            .min_by_key(|m| (m.refresh_mhz - want).abs());
        if let (Some(p), Some(m)) = (self.pick_mut(), best) {
            p.mode = Some(m);
        }
        self.resettle(&before);
    }

    /// The modes at the picked size, the Refresh combo's rows, and the picked one's row.
    pub fn refresh_rows(&self) -> (Vec<HeadMode>, usize) {
        let Some(cur) = self.pick().and_then(|p| p.mode) else {
            return (Vec::new(), 0);
        };
        let rows: Vec<HeadMode> = self
            .modes()
            .into_iter()
            .filter(|m| (m.width, m.height) == (cur.width, cur.height))
            .collect();
        let sel = rows.iter().position(|m| m.same(&cur)).unwrap_or(0);
        (rows, sel)
    }

    pub fn pick_refresh(&mut self, row: usize) {
        let before = self.tiles();
        if !self.mode_locked()
            && let Some(m) = self.refresh_rows().0.get(row).copied()
            && let Some(p) = self.pick_mut()
        {
            p.mode = Some(m);
        }
        self.resettle(&before);
    }

    /// The Orientation combo's rows and the picked one's.
    pub fn orientation_rows(&self) -> (Vec<(String, Transform)>, usize) {
        let t = self.pick().map_or(Transform::Normal, |p| p.transform);
        let mut rows: Vec<(String, Transform)> =
            ORIENTATIONS.iter().map(|(s, r)| (s(), *r)).collect();
        if !rows.iter().any(|(_, r)| *r == t) {
            rows.push((t.name().to_string(), t));
        }
        let sel = rows.iter().position(|(_, r)| *r == t).unwrap_or(0);
        (rows, sel)
    }

    pub fn pick_orientation(&mut self, row: usize) {
        let before = self.tiles();
        if let Some((_, t)) = self.orientation_rows().0.get(row).cloned()
            && let Some(p) = self.pick_mut()
        {
            p.transform = t;
        }
        self.resettle(&before);
    }

    pub fn pick_scale(&mut self, row: usize) {
        let before = self.tiles();
        if let Some(p) = self.pick_mut() {
            p.scale = row_scale(row);
        }
        self.resettle(&before);
    }

    /// Pick a VRR policy; an output without VRR keeps it off.
    pub fn set_vrr(&mut self, vrr: VrrPolicy) {
        let can = self
            .head()
            .is_some_and(|h| h.adaptive_sync != AdaptiveSync::Unsupported);
        if let Some(p) = self.pick_mut() {
            p.vrr = if can { vrr } else { VrrPolicy::Off };
        }
    }

    /// "1920 by 1080 pixels" under the trackbar.
    pub fn mode_label(&self) -> String {
        match self.pick().and_then(|p| p.mode) {
            Some(m) => tr!(
                "displaypage-mode-pixels",
                width = m.width.to_string(),
                height = m.height.to_string()
            ),
            None => String::new(),
        }
    }
}

/// Modes the way the trackbar walks them: by area, then width, then refresh, each once.
pub fn sort_modes(modes: &mut Vec<HeadMode>) {
    modes.sort_by_key(|m| {
        (
            i64::from(m.width) * i64::from(m.height),
            m.width,
            m.refresh_mhz,
        )
    });
    modes.dedup_by(|a, b| a.same(b));
}

/// The Scale combo's row for an output scale.
pub fn scale_row(scale: f64) -> usize {
    ((scale.clamp(1.0, 4.0) - 1.0) * 4.0).round() as usize
}

/// The output scale the Scale combo's row `i` stands for.
pub fn row_scale(i: usize) -> f64 {
    1.0 + i.min(SCALE_ROWS - 1) as f64 * 0.25
}

/// A Scale row: "200% (960 x 540)", the desktop `pick`'s mode leaves at `scale`; the percentage
/// alone while no mode is picked.
fn scale_label(pick: Pick, scale: f64) -> String {
    let percent = (scale * 100.0).round();
    match logical_size(pick.mode, pick.transform, scale) {
        (0, _) | (_, 0) => tr!("displaypage-scale-percent", percent = percent.to_string()),
        (w, h) => tr!(
            "displaypage-scale-size",
            percent = percent.to_string(),
            w = w.to_string(),
            h = h.to_string()
        ),
    }
}

/// The note a scale leaving a desktop smaller than [`MIN_DESKTOP`] shows under the page's notes.
fn scale_warning(pick: Pick) -> Option<String> {
    let (w, h) = logical_size(pick.mode, pick.transform, pick.scale);
    let small = w > 0 && h > 0 && (w < MIN_DESKTOP.0 || h < MIN_DESKTOP.1);
    small.then(|| {
        let percent = (pick.scale * 100.0).round();
        tr!(
            "displaypage-scale-warning",
            percent = percent.to_string(),
            w = w.to_string(),
            h = h.to_string()
        )
    })
}

/// "1. DELL U2412M": the output's number in the well, then its name ([`head_names`]). Plain
/// text: a Label escapes it ([`escape_mnemonic`]).
pub fn head_label(number: usize, name: &str) -> String {
    tr!(
        "displaypage-head-name",
        number = number.to_string(),
        name = name
    )
}

/// Each of `heads`' names as every list of screens shows it, the window menu's too.
pub fn head_names(heads: &[Head]) -> Vec<String> {
    let monitors: Vec<_> = heads.iter().map(monitor).collect();
    repriseconf::displays::names(&monitors)
}

/// The bytes at the end of `name`, `h`'s entry in [`head_names`], that tell it from other heads.
pub fn head_telling_end(h: &Head, name: &str) -> usize {
    repriseconf::displays::telling_end(&monitor(h), name)
}

fn monitor(h: &Head) -> repriseconf::displays::Monitor<'_> {
    repriseconf::displays::Monitor {
        connector: &h.name,
        make: &h.make,
        model: &h.model,
        serial: &h.serial,
    }
}

/// A Refresh row: "60 Hertz", "59.94 Hertz"; "Default" when the mode has no rate.
pub fn refresh_label(m: &HeadMode) -> String {
    if m.refresh_mhz > 0 {
        tr!("displaypage-hertz", hz = f64::from(m.refresh_mhz) / 1000.0)
    } else {
        tr!("displaypage-default")
    }
}

pub const ARRANGE: &str = "arrangement";
pub const IDENTIFY: &str = "identify";
pub const PRIMARY: &str = "primary";
pub const HEAD: &str = "head";
pub const MODE: &str = "resolution";
pub const REFRESH: &str = "refresh_rate";
pub const ORIENTATION: &str = "orientation";
pub const SCALE: &str = "scale";
pub const VRR: &str = "vrr";
pub const FORGET: &str = "forget_layouts";
pub const PROJECTION: &str = "multiple_displays";
pub const AUTO_ROTATE: &str = "auto_rotate";
pub const SENSOR_NOTE: &str = "sensor_note";
pub const SCALE_NOTE: &str = "scale_note";
pub const PROFILE: &str = "icc_profile";
pub const TEXT_SIZE_NOTE: &str = "text_size_note";

const X: i32 = crate::pages::X;
/// The left column's width and the right column's left edge at [`Area::MIN`]; a wider page
/// gives each column half its extra width, so the resolution slider grows with it.
const LW: i32 = 173;
const RX: i32 = 203;
/// The arrangement well across the top of the page: it takes the page's extra width, past the
/// rows' widest column too, and its extra height.
pub fn well(a: Area) -> Rect {
    Rect::new(X, 44, a.w + a.room, 98 + a.dh)
}
/// How far the mode controls sit below where they would without the well at [`Area::MIN`]: the
/// well, then the Identify row.
const DY: i32 = 100;
/// The lines a note under the text size link wraps to: one in Tahoma, two in a wider face.
const NOTE_LINES: i32 = 2;

/// A drop-list combo of `rows`, `selected` picked, greyed unless `enabled`.
fn combo(
    id: &'static str,
    (x, y, w): (i32, i32, i32),
    rows: &[String],
    selected: usize,
    enabled: bool,
) -> Item {
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let mut c = Combo::new(&refs, selected, refs.len());
    c.enabled = enabled;
    Item::new(id, Rect::new(x, y, w, COMBO_H), Control::Combo(c))
}

/// The page for `d` in `a`, in the client's coordinates: the arrangement well, Identify and the
/// primary check box, the shown output's name, its mode controls, then a note naming Text size and
/// a note under it: a warning of a small desktop, else the missing sensor.
pub fn page(d: &Display, a: Area) -> Form {
    let (Some(head), Some(pick)) = (d.head(), d.pick()) else {
        return Form::new(vec![Item::label_at(
            "no_monitors",
            X,
            44,
            a.w,
            &tr!("displaypage-the-compositor-has-listed-no-monitors"),
        )]);
    };
    let dy = DY + a.dh;
    let half = a.dw() / 2;
    let (lw, rx) = (LW + half, RX + half);
    let rw = a.right() - rx;
    let combo_w = a.combo(rw - a.dw());
    let mut items = Vec::new();
    let well = Arrange::new(d.tiles(), d.monitor());
    items.push(Item::new(
        ARRANGE,
        self::well(a),
        Control::Arrange(Box::new(well)),
    ));
    let primary = d.primary_index() == Some(d.monitor());
    items.push(
        Item::check(
            PRIMARY,
            X,
            153 + a.dh,
            &tr!("displaypage-use-as-the-primary-display"),
        )
        .checked(primary)
        .enabled(!primary),
    );
    items.push(Item::button(
        IDENTIFY,
        Rect::new(a.right() - 75, 148 + a.dh, 75, 23),
        &tr!("displaypage-identify"),
        true,
        false,
    ));
    items.push(Item::label_at(
        HEAD,
        X,
        180 + a.dh,
        a.w,
        &escape_mnemonic(&d.label(&head.name)),
    ));
    items.push(Item::group(
        "res_group",
        Rect::new(X, 100 + dy, lw, 64),
        &tr!("displaypage-screen-resolution"),
    ));
    items.push(Item::label_at(
        "less",
        30,
        111 + dy,
        30,
        &tr!("displaypage-less"),
    ));
    items.push(Item::label_at(
        "more",
        156 + half,
        111 + dy,
        30,
        &tr!("displaypage-more"),
    ));
    let sizes = d.resolutions().len().max(1);
    let mut bar = TrackBar::new(d.resolution_index(), sizes);
    bar.enabled = !d.mode_locked();
    items.push(
        Item::new(
            MODE,
            Rect::new(65, 113 + dy, 71 + half, trackbar::HEIGHT),
            Control::TrackBar(bar),
        )
        .named(tr!("displaypage-screen-resolution-2"))
        .valued_by("mode_label"),
    );
    items.push(Item::aligned(
        "mode_label",
        Rect::new(X, 143 + dy, lw - 1, 13),
        &d.mode_label(),
        Align::Center,
    ));
    let (rates, rate) = d.refresh_rows();
    let rates: Vec<String> = rates.iter().map(refresh_label).collect();
    items.push(Item::label_at(
        "refresh_label",
        rx,
        104 + dy,
        rw,
        &tr!("displaypage-screen-refresh-rate"),
    ));
    let refresh_on = rates.len() > 1 && !d.mode_locked();
    let at = (rx, 120 + dy, combo_w);
    items.push(combo(REFRESH, at, &rates, rate, refresh_on));
    let (turns, turn) = d.orientation_rows();
    let turns: Vec<String> = turns.into_iter().map(|(s, _)| s).collect();
    items.push(Item::label_at(
        "orientation_label",
        X,
        174 + dy,
        lw,
        &tr!("displaypage-orientation"),
    ));
    items.push(combo(ORIENTATION, (X, 189 + dy, lw), &turns, turn, true));
    let scales: Vec<String> = (0..SCALE_ROWS)
        .map(|i| scale_label(pick, row_scale(i)))
        .collect();
    items.push(Item::label_at(
        "scale_label",
        rx,
        174 + dy,
        rw,
        &tr!("displaypage-scale"),
    ));
    items.push(combo(
        SCALE,
        (rx, 189 + dy, combo_w),
        &scales,
        scale_row(pick.scale),
        true,
    ));
    items.push(Item::label_at(
        "vrr_label",
        X,
        226 + dy,
        rx - X,
        &tr!("displaypage-variable-refresh-rate"),
    ));
    let vrr_rows: Vec<String> = VRR_ROWS.iter().map(|(s, _)| s()).collect();
    let vrr_row = (VRR_ROWS.iter().position(|(_, p)| *p == pick.vrr)).unwrap_or(0);
    let vrr_on = head.adaptive_sync != AdaptiveSync::Unsupported;
    items.push(combo(
        VRR,
        (rx, 222 + dy, combo_w),
        &vrr_rows,
        vrr_row,
        vrr_on,
    ));
    items.push(Item::button(
        FORGET,
        Rect::new(a.right() - 135, 252 + dy, 135, 23),
        &tr!("displaypage-forget-saved-layouts"),
        d.layouts_saved,
        false,
    ));
    let built_in = repriseconf::displays::is_built_in(&head.name);
    if built_in {
        items.push(
            Item::check(
                AUTO_ROTATE,
                X,
                257 + dy,
                &tr!("displaypage-rotate-automatically"),
            )
            .enabled(d.sensor == Some(true)),
        );
    }
    let mut row_y = 286 + dy;
    if let Some((rows, sel)) = d.projection_rows() {
        items.push(Item::label_at(
            "multiple_label",
            X,
            row_y + 4,
            rx - X,
            &tr!("displaypage-multiple-displays"),
        ));
        items.push(combo(PROJECTION, (rx, row_y, combo_w), &rows, sel, true));
        row_y += 30;
    }
    items.push(Item::label_at(
        "profile_label",
        X,
        row_y + 4,
        rx - X,
        &tr!("displaypage-color-profile"),
    ));
    let (profiles, profile) = d.profile_rows();
    let refs: Vec<&str> = profiles.iter().map(String::as_str).collect();
    let mut profiles = Combo::new(&refs, profile, refs.len().min(PROFILE_ROWS));
    profiles.elide = true;
    items.push(Item::new(
        PROFILE,
        Rect::new(rx, row_y, combo_w, COMBO_H),
        Control::Combo(profiles),
    ));
    let note_y = row_y + 30;
    items.push(Item::link_at(
        TEXT_SIZE_NOTE,
        X,
        note_y,
        a.w,
        &crate::pages::text_size_note(),
    ));
    let note = scale_warning(pick).map(|w| (SCALE_NOTE, w)).or_else(|| {
        (built_in && d.sensor == Some(false)).then(|| {
            (
                SENSOR_NOTE,
                tr!("displaypage-rotating-needs-iio-sensor-proxy-and"),
            )
        })
    });
    if let Some((id, text)) = note {
        let r = Rect::new(X, note_y + 15, a.w, NOTE_LINES * LINE_H);
        items.push(Item::lines(id, r, &[&text]));
    }
    Form::new(items)
}

/// Read control `id` of the Display page `form` into `d`; false when `id` is not one of the page's.
pub fn read(d: &mut Display, form: &Form, id: &str) -> bool {
    match id {
        ARRANGE => match form.item(ARRANGE).map(|it| &it.control) {
            Some(Control::Arrange(a)) => {
                d.set_arrangement(a);
                Some(())
            }
            _ => None,
        },
        PRIMARY => form
            .checked(PRIMARY)
            .filter(|on| *on)
            .map(|_| d.make_primary()),
        MODE => form.track_pos(MODE).map(|r| d.pick_resolution(r)),
        REFRESH => form.combo_selected(REFRESH).map(|r| d.pick_refresh(r)),
        ORIENTATION => form
            .combo_selected(ORIENTATION)
            .map(|r| d.pick_orientation(r)),
        SCALE => form.combo_selected(SCALE).map(|r| d.pick_scale(r)),
        VRR => (form.combo_selected(VRR))
            .and_then(|r| VRR_ROWS.get(r))
            .map(|(_, p)| d.set_vrr(*p)),
        PROJECTION => form
            .combo_selected(PROJECTION)
            .map(|r| d.pick_projection(r)),
        PROFILE => form.combo_selected(PROFILE).map(|r| d.pick_profile(r)),
        _ => return false,
    };
    true
}

fn rebuild(sheet: &mut PropSheet, i: usize, d: &Display) {
    let old = sheet.pages[i].clone();
    let focus = old.focus().and_then(|f| old.items.get(f)).map(|it| it.id);
    sheet.set_page(i, page(d, Area::of(sheet)));

    let now = &mut sheet.pages[i];
    now.carry_pointer(&old);
    if let Some(id) = focus {
        now.focus_id(id);
    }
}

/// The sheet's Display page rebuilt from `d`, its bound check box from `s`.
pub fn refresh(sheet: &mut PropSheet, d: &Display, s: &crate::model::Settings) {
    rebuild(sheet, Page::Display.index(), d);
    crate::pages::write_form(&mut sheet.pages[Page::Display.index()], s);
}

#[cfg(test)]
pub(crate) fn test_head(name: &str) -> Head {
    let m = |width, height, refresh_mhz, preferred| HeadMode {
        width,
        height,
        refresh_mhz,
        preferred,
    };
    Head {
        name: name.into(),
        description: String::new(),
        make: "Dell Inc.".into(),
        model: "DELL U2412M".into(),
        serial: String::new(),
        // The compositor's order, not the trackbar's.
        modes: vec![
            m(1920, 1080, 60_000, true),
            m(1920, 1080, 75_000, false),
            m(1280, 720, 60_000, false),
            m(1024, 768, 60_000, false),
        ],
        current: Some(0),
        enabled: true,
        position: (0, 0),
        transform: Transform::Normal,
        scale: 1.0,
        adaptive_sync: AdaptiveSync::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::controls::pagelist;

    fn mode(width: i32, height: i32, refresh_mhz: i32) -> HeadMode {
        HeadMode {
            width,
            height,
            refresh_mhz,
            preferred: false,
        }
    }

    #[test]
    fn modes_sort_by_area_then_refresh_and_repeat_once() {
        let mut v = vec![
            mode(1920, 1080, 75_000),
            mode(1024, 768, 60_000),
            mode(1920, 1080, 60_000),
            mode(1280, 720, 60_000),
            mode(1024, 768, 60_000),
        ];
        sort_modes(&mut v);
        assert_eq!(
            v,
            vec![
                mode(1024, 768, 60_000),
                mode(1280, 720, 60_000),
                mode(1920, 1080, 60_000),
                mode(1920, 1080, 75_000),
            ]
        );
    }

    #[test]
    fn the_trackbar_walks_sizes_and_keeps_the_nearest_refresh() {
        let mut h = test_head("DP-1");
        h.current = Some(1);
        let mut d = Display::with_heads(vec![h]);
        assert_eq!(
            d.resolutions(),
            vec![(1024, 768), (1280, 720), (1920, 1080)]
        );
        assert_eq!(d.resolution_index(), 2);
        let (rows, sel) = d.refresh_rows();
        assert_eq!((rows.len(), sel), (2, 1), "60 and 75 Hertz, 75 picked");
        assert_eq!(refresh_label(&rows[1]), "75 Hertz");
        assert_eq!(refresh_label(&mode(1920, 1080, 59_887)), "59.887 Hertz");
        assert_eq!(refresh_label(&mode(1920, 1080, 59_940)), "59.94 Hertz");
        d.pick_resolution(1);
        assert_eq!(d.pick().unwrap().mode, Some(mode(1280, 720, 60_000)));
        assert_eq!(d.refresh_rows().0.len(), 1);
        assert_eq!(d.mode_label(), "1280 by 720 pixels");
        d.pick_resolution(2);
        assert_eq!(
            d.pick().unwrap().mode.map(|m| m.refresh_mhz),
            Some(60_000),
            "back at the size, the refresh nearest 60"
        );
        d.pick_refresh(1);
        assert_eq!(d.pick().unwrap().mode.map(|m| m.refresh_mhz), Some(75_000));
    }

    #[test]
    fn a_mirrored_transform_shows_as_a_fifth_orientation_row() {
        let mut h = test_head("DP-1");
        h.transform = Transform::Flipped90;
        let mut d = Display::with_heads(vec![h]);
        let (rows, sel) = d.orientation_rows();
        assert_eq!(rows.len(), 5);
        assert_eq!(
            (rows[4].0.as_str(), rows[4].1, sel),
            ("flipped-90", Transform::Flipped90, 4)
        );
        d.pick_orientation(1);
        let (rows, sel) = d.orientation_rows();
        assert_eq!((rows.len(), rows[1].0.as_str(), sel), (4, "Portrait", 1));
    }

    #[test]
    fn the_scale_rows_are_quarter_steps_from_100_to_400_percent() {
        assert_eq!(SCALE_ROWS, 13);
        assert_eq!(
            (scale_row(1.0), scale_row(1.25), scale_row(4.0)),
            (0, 1, 12)
        );
        assert_eq!((scale_row(9.0), scale_row(0.5)), (12, 0), "clamped");
        assert_eq!((row_scale(2), row_scale(99)), (1.5, 4.0));
    }

    #[test]
    fn a_saved_fullscreen_shows_whether_or_not_vrr_runs_now() {
        let mut runs = test_head("DP-1");
        let mut none = test_head("HDMI-A-1");
        none.adaptive_sync = AdaptiveSync::Unsupported;
        let mut d = Display::with_heads(vec![runs.clone(), none.clone()]);
        let vrr = |d: &Display, h: &Head| d.running(h).vrr;
        assert_eq!(vrr(&d, &runs), VrrPolicy::Off);
        d.set_vrr_saved(saved_top(VrrPolicy::Fullscreen));
        assert_eq!(vrr(&d, &runs), VrrPolicy::Fullscreen);
        runs.adaptive_sync = AdaptiveSync::On;
        assert_eq!(
            vrr(&d, &runs),
            VrrPolicy::Fullscreen,
            "while a window is fullscreen"
        );
        assert_eq!(vrr(&d, &none), VrrPolicy::Off, "an output without VRR");
        d.vrr_written("DP-1", VrrPolicy::On);
        assert_eq!(
            vrr(&d, &runs),
            VrrPolicy::On,
            "its entry over the top-level key"
        );
    }

    fn saved_top(top: VrrPolicy) -> SavedVrr {
        SavedVrr {
            top,
            outputs: Vec::new(),
        }
    }

    #[test]
    fn changes_name_only_what_differs() {
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        assert_eq!(d.changes(), None);
        assert!(!d.dirty());
        d.pick_resolution(1);
        d.set_vrr(VrrPolicy::On);
        assert!(d.dirty());
        let h = test_head("DP-1");
        assert_eq!(
            d.changes(),
            Some(Changes {
                vrr: vec![("DP-1".into(), VrrPolicy::On)],
                set: vec![(
                    "DP-1".into(),
                    HeadConfig {
                        mode: Some(mode(1280, 720, 60_000)),
                        ..HeadConfig::default()
                    }
                )],
                back: vec![("DP-1".into(), h.state())],
                primary: None,
                profiles: Vec::new(),
            })
        );
        d.reset();
        assert!(!d.dirty());
        let mut none = test_head("DP-1");
        none.adaptive_sync = AdaptiveSync::Unsupported;
        let mut d = Display::with_heads(vec![none]);
        d.set_vrr(VrrPolicy::On);
        assert_eq!(d.changes(), None, "a head without VRR takes no VRR change");
    }

    #[test]
    fn new_heads_keep_a_pending_pick_unless_the_head_changed() {
        let mut d = Display::with_heads(vec![test_head("DP-1"), test_head("HDMI-A-1")]);
        d.pick_monitor(1);
        d.pick_resolution(0);
        d.set_heads(vec![test_head("DP-1"), test_head("HDMI-A-1")]);
        assert_eq!(d.head().unwrap().name, "HDMI-A-1", "the monitor stays");
        assert!(d.dirty(), "the pick stays");
        let mut moved = test_head("HDMI-A-1");
        moved.current = Some(2);
        d.set_heads(vec![test_head("DP-1"), moved]);
        assert!(!d.dirty(), "the head changed under it: the pick follows");
        d.set_heads(vec![test_head("DP-1")]);
        assert_eq!(
            d.head().unwrap().name,
            "DP-1",
            "a gone monitor falls back to the first"
        );
        let mut off = test_head("DP-2");
        off.enabled = false;
        d.set_heads(vec![off, test_head("DP-1")]);
        assert_eq!(
            d.names(),
            vec!["DP-1".to_string()],
            "a disabled head is not listed"
        );
    }

    #[test]
    fn a_mode_outside_the_list_greys_the_mode_controls_and_is_never_asked_for() {
        let mut h = test_head("DP-1");
        h.current = None;
        let mut d = Display::with_heads(vec![h]);
        assert!(d.mode_locked());
        let f = page(&d, Area::MIN);
        assert!(matches!(
            &f.item(MODE).unwrap().control,
            Control::TrackBar(t) if !t.enabled
        ));
        assert!(matches!(
            &f.item(REFRESH).unwrap().control,
            Control::Combo(c) if !c.enabled
        ));
        d.pick_resolution(1);
        d.pick_refresh(0);
        d.pick_scale(4);
        let ch = d.changes().expect("the scale still moves");
        assert_eq!(ch.set[0].1.mode, None, "no mode is asked for");
        assert_eq!(ch.set[0].1.scale, Some(2.0));
        d.set_heads(vec![test_head("DP-1")]);
        assert!(!d.mode_locked());
    }

    #[test]
    fn a_head_is_labelled_by_number_and_the_name_every_screen_list_gives_it() {
        let mut bare = test_head("DP-2");
        (bare.make, bare.model) = ("Unknown".into(), String::new());
        let mut d = Display::with_heads(vec![test_head("DP-1"), bare]);
        assert_eq!(d.label("DP-1"), "1. DELL U2412M");
        assert_eq!(d.label("DP-2"), "2. DP-2");
        d.set_heads(vec![test_head("DP-1"), test_head("DP-2")]);
        assert_eq!(d.label("DP-2"), "2. DELL U2412M (DP-2)");
    }

    #[test]
    fn an_ampersand_in_a_model_gives_the_head_label_no_access_key() {
        let mut h = test_head("DP-1");
        h.model = "View&Go".into();
        let d = Display::with_heads(vec![h]);
        assert_eq!(d.label("DP-1"), "1. View&Go", "plain for a combo row");
        let shown = label(&page(&d, Area::MIN), HEAD).unwrap();
        assert_eq!(shown, "1. View&&Go");
        assert_eq!(reprisekit::text::access_key(&shown), None);
    }

    fn listed(path: &str, name: &str) -> reprisefs::icc::Listed {
        reprisefs::icc::Listed {
            path: PathBuf::from(path),
            name: name.into(),
        }
    }

    #[test]
    fn each_output_picks_its_own_profile_and_apply_asks_for_the_moved_ones() {
        let mut d = pair();
        d.set_profiles(
            vec![listed("/p/a.icc", "Alpha"), listed("/p/b.icc", "Bravo")],
            Vec::new(),
        );
        d.set_profiles_saved(vec![("HDMI-A-1".into(), PathBuf::from("/elsewhere/c.icc"))]);
        assert_eq!(
            d.profile_rows(),
            (vec!["None".into(), "Alpha".into(), "Bravo".into()], 0)
        );
        assert_eq!(d.changes(), None);
        d.pick_monitor(1);
        assert_eq!(
            d.profile_rows(),
            (
                vec![
                    "None".into(),
                    "Alpha".into(),
                    "Bravo".into(),
                    "c.icc".into()
                ],
                3
            ),
            "a saved profile the list lacks shows as its file name"
        );
        d.pick_profile(3);
        assert!(!d.dirty(), "keeping its own profile changes nothing");
        d.pick_profile(1);
        assert_eq!(d.profile_rows().0.len(), 4, "the saved row stays");
        d.pick_profile(3);
        assert!(!d.dirty(), "back to the saved profile");
        d.pick_profile(0);
        d.pick_monitor(0);
        d.pick_profile(2);
        assert!(d.dirty());
        assert_eq!(d.profile_rows().1, 2);
        let ch = d.changes().unwrap();
        assert_eq!(
            ch.profiles,
            [
                ("HDMI-A-1".to_string(), None),
                ("DP-1".to_string(), Some(PathBuf::from("/p/b.icc")))
            ]
        );
        assert!(ch.set.is_empty() && ch.vrr.is_empty());
        d.profiles_written();
        assert!(!d.dirty());
        assert_eq!(d.profile_of("DP-1"), Some(&PathBuf::from("/p/b.icc")));
        assert_eq!(d.profile_of("HDMI-A-1"), None);
        d.pick_profile(1);
        d.reset();
        assert_eq!(d.profile_rows().1, 2, "reset drops the unwritten pick");
    }

    #[test]
    fn a_saved_profile_whose_file_is_gone_reads_missing_and_none_clears_it() {
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        let gone = PathBuf::from("/p/old.icc");
        d.set_profiles_saved(vec![("DP-1".into(), gone.clone())]);
        d.set_profiles(vec![listed("/p/a.icc", "Alpha")], vec![gone]);
        assert_eq!(
            d.profile_rows(),
            (
                vec!["None".into(), "Alpha".into(), "old.icc (missing)".into()],
                2
            )
        );
        d.pick_profile(0);
        assert!(d.dirty());
        assert_eq!(d.changes().unwrap().profiles, [("DP-1".to_string(), None)]);
    }

    #[test]
    fn the_profile_combo_reads_into_the_shown_output() {
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        d.set_profiles(vec![listed("/p/a.icc", "Alpha")], Vec::new());
        let mut f = page(&d, Area::MIN);
        f.set_combo(PROFILE, 1);
        assert!(read(&mut d, &f, PROFILE));
        assert_eq!(d.profile_of("DP-1"), Some(&PathBuf::from("/p/a.icc")));
    }

    fn pair() -> Display {
        let mut b = test_head("HDMI-A-1");
        b.position = (1920, 0);
        Display::with_heads(vec![test_head("DP-1"), b])
    }

    #[test]
    fn a_logical_size_turns_with_the_output_and_divides_by_its_scale() {
        let m = Some(mode(1920, 1080, 60_000));
        assert_eq!(logical_size(m, Transform::Normal, 1.0), (1920, 1080));
        assert_eq!(logical_size(m, Transform::Rotate90, 1.0), (1080, 1920));
        assert_eq!(logical_size(m, Transform::Flipped270, 2.0), (540, 960));
        assert_eq!(logical_size(m, Transform::Normal, 1.5), (1280, 720));
        assert_eq!(logical_size(None, Transform::Normal, 1.0), (0, 0));
    }

    #[test]
    fn a_moved_arrangement_asks_for_every_place() {
        let mut d = pair();
        let tiles = d.tiles();
        assert_eq!(
            tiles
                .iter()
                .map(|t| (t.number, t.pos, t.size))
                .collect::<Vec<_>>(),
            vec![(1, (0, 0), (1920, 1080)), (2, (1920, 0), (1920, 1080))]
        );
        let mut a = Arrange::new(tiles, 0);
        a.tiles[1].pos = (0, 1080);
        a.selected = 1;
        d.set_arrangement(&a);
        assert_eq!(d.monitor(), 1, "the dropped tile is shown");
        assert!(d.dirty());
        let ch = d.changes().expect("the places moved");
        let at: Vec<_> = ch
            .set
            .iter()
            .map(|(n, c)| (n.as_str(), c.position, c.mode))
            .collect();
        assert_eq!(
            at,
            vec![
                ("DP-1", Some((0, 0)), None),
                ("HDMI-A-1", Some((0, 1080)), None)
            ]
        );
        assert_eq!(ch.back[1].1.position, Some((1920, 0)));
        d.reset();
        assert!(!d.dirty(), "Cancel puts the places back");
    }

    #[test]
    fn a_pick_that_shrinks_an_output_closes_the_gap() {
        let mut d = pair();
        d.pick_scale(4);
        let t = d.tiles();
        assert_eq!((t[0].size, t[1].pos), ((960, 540), (960, 0)));
        let ch = d.changes().unwrap();
        assert_eq!(
            ch.set[0].1,
            HeadConfig {
                scale: Some(2.0),
                position: Some((0, 0)),
                ..HeadConfig::default()
            }
        );
        assert_eq!(ch.set[1].1.position, Some((960, 0)));
        d.pick_monitor(1);
        let t = d.tiles();
        assert_eq!(
            (t[0].size, t[1].pos),
            ((960, 540), (960, 0)),
            "showing the second output keeps the first one's picks and the places with them"
        );
        assert_eq!(d.changes(), Some(ch));
        d.reset();
        assert_eq!(d.tiles()[1].pos, (1920, 0), "Cancel puts both back");
        assert!(!d.dirty());
    }

    #[test]
    fn a_pick_that_grows_an_output_back_keeps_it_in_place_and_moves_its_neighbour_right() {
        let mut a = test_head("DP-1");
        a.scale = 2.0;
        let mut b = test_head("HDMI-A-1");
        b.position = (960, 0);
        let mut d = Display::with_heads(vec![a, b]);
        d.pick_scale(scale_row(1.0));
        let t = d.tiles();
        assert_eq!(
            (t[0].pos, t[0].size, t[1].pos),
            ((0, 0), (1920, 1080), (1920, 0))
        );
        let ch = d.changes().unwrap();
        assert_eq!(ch.set[0].1.position, Some((0, 0)));
        assert_eq!(ch.set[1].1.position, Some((1920, 0)));
    }

    #[test]
    fn each_output_keeps_its_picks_while_another_is_shown_and_apply_asks_for_all() {
        let mut d = pair();
        d.pick_orientation(1);
        d.set_vrr(VrrPolicy::On);
        d.pick_monitor(1);
        assert_eq!(
            d.pick(),
            Some(d.running(d.head().unwrap())),
            "the second output shows as it runs"
        );
        d.pick_scale(4);
        d.pick_monitor(0);
        assert_eq!(
            d.pick().unwrap().transform,
            Transform::Rotate90,
            "the first output's pick is back"
        );
        assert_eq!(d.pick().unwrap().vrr, VrrPolicy::On);
        let ch = d.changes().unwrap();
        assert_eq!(ch.vrr, vec![("DP-1".to_string(), VrrPolicy::On)]);
        let looks: Vec<_> = (ch.set.iter())
            .map(|(n, c)| (n.as_str(), c.transform, c.scale))
            .collect();
        assert_eq!(
            looks,
            vec![
                ("DP-1", Some(Transform::Rotate90), None),
                ("HDMI-A-1", None, Some(2.0)),
            ]
        );
        assert_eq!(ch.back.len(), 2, "No puts both back");
        let mut b = test_head("HDMI-A-1");
        b.position = (1920, 0);
        d.set_heads(vec![test_head("DP-1"), b]);
        assert_eq!(
            d.changes().map(|c| c.set.len()),
            Some(2),
            "a relist keeps them"
        );
    }

    #[test]
    fn the_primary_check_picks_the_shown_output() {
        let mut d = pair();
        d.set_primary_saved(None);
        let f = page(&d, Area::MIN);
        assert!(matches!(
            f.item(PRIMARY).unwrap().control,
            Control::Check {
                checked: true,
                enabled: false,
                ..
            }
        ));
        d.pick_monitor(1);
        let mut f = page(&d, Area::MIN);
        assert_eq!(f.checked(PRIMARY), Some(false));
        f.set_check(PRIMARY, true);
        assert!(read(&mut d, &f, PRIMARY));
        assert_eq!(d.primary_index(), Some(1));
        assert_eq!(d.changes().unwrap().primary.as_deref(), Some("HDMI-A-1"));
        assert!(
            d.changes().unwrap().set.is_empty(),
            "nothing for the outputs"
        );
        d.primary_saved();
        assert!(!d.dirty());
        d.set_primary_saved(Some("HDMI-A-9".into()));
        assert_eq!(
            d.primary_index(),
            Some(0),
            "an output not connected: the first"
        );
    }

    #[test]
    fn a_primary_that_is_off_checks_no_output_and_a_pick_makes_one_on_primary() {
        let mut off = test_head("DP-1");
        off.enabled = false;
        let mut b = test_head("HDMI-A-1");
        b.position = (1920, 0);
        let mut c = test_head("DP-3");
        c.position = (3840, 0);
        let mut d = Display::with_heads(vec![off, b, c]);
        d.set_primary_saved(Some("DP-1".into()));
        assert_eq!(d.primary_index(), None);
        for i in 0..2 {
            d.pick_monitor(i);
            assert!(matches!(
                page(&d, Area::MIN).item(PRIMARY).unwrap().control,
                Control::Check {
                    checked: false,
                    enabled: true,
                    ..
                }
            ));
        }
        let mut f = page(&d, Area::MIN);
        f.set_check(PRIMARY, true);
        assert!(read(&mut d, &f, PRIMARY));
        assert_eq!(d.primary_index(), Some(1));
        assert_eq!(d.changes().unwrap().primary.as_deref(), Some("DP-3"));
    }

    #[test]
    fn new_heads_keep_the_arrangement_unless_they_moved() {
        let mut d = pair();
        let mut a = Arrange::new(d.tiles(), 0);
        a.tiles[1].pos = (0, 1080);
        d.set_arrangement(&a);
        let mut b = test_head("HDMI-A-1");
        b.position = (1920, 0);
        d.set_heads(vec![test_head("DP-1"), b.clone()]);
        assert_eq!(d.tiles()[1].pos, (0, 1080));
        b.position = (1920, 200);
        d.set_heads(vec![test_head("DP-1"), b]);
        assert_eq!(d.tiles()[1].pos, (1920, 200));
    }

    use reprisekit::controls::form::{self, Control, Form};
    use reprisekit::controls::metrics::ControlMetrics;
    use reprisekit::controls::propsheet::{self, PropSheet};
    use reprisekit::look::widgets::draw_page;
    use reprisekit::raster::{Canvas, Rect};
    use reprisekit::text::TextRenderer;
    use reprisekit::trackbar::TrackBar;

    fn at(f: &Form, id: &str) -> Rect {
        f.item(id)
            .unwrap_or_else(|| panic!("{id} is on the page"))
            .placed(&ControlMetrics::CLASSIC)
    }

    #[test]
    fn the_resolution_slider_reads_the_size_under_it_as_its_value() {
        use reprisekit::access::{ROOT, Tree, accesskit::Role};
        let d = pair();
        let f = page(&d, Area::MIN);
        let theme = reprisekit::theme::Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let mut tree = Tree::window("", (400, 400));
        f.access(&mut tree, ROOT, &text, theme.fonts.size_px);
        let (_, slider) = (tree.nodes())
            .find(|(_, n)| n.role() == Role::Slider)
            .expect("the resolution slider");
        assert_eq!(slider.value(), Some(d.mode_label().as_str()));
    }

    #[test]
    fn the_page_geometry() {
        let two = page(&pair(), Area::MIN);
        assert_eq!(at(&two, ARRANGE), Rect::new(20, 44, 358, 98));
        assert_eq!(at(&two, PRIMARY), Rect::new(20, 153, 13, 13));
        assert_eq!(at(&two, IDENTIFY), Rect::new(303, 148, 75, 23));
        assert_eq!(at(&two, HEAD), Rect::new(20, 180, 358, 13));
        assert_eq!(at(&two, "res_group"), Rect::new(20, 200, 173, 64));
        assert_eq!(at(&two, MODE), Rect::new(65, 213, 71, 26));
        assert_eq!(at(&two, "mode_label"), Rect::new(20, 243, 172, 13));
        assert_eq!(at(&two, REFRESH), Rect::new(203, 220, 175, 21));
        assert_eq!(at(&two, ORIENTATION), Rect::new(20, 289, 173, 21));
        assert_eq!(at(&two, SCALE), Rect::new(203, 289, 175, 21));
        assert_eq!(at(&two, "vrr_label"), Rect::new(20, 326, 183, 13));
        assert_eq!(at(&two, VRR), Rect::new(203, 322, 175, 21));
        assert_eq!(at(&two, FORGET), Rect::new(243, 352, 135, 23));
        assert_eq!(at(&two, PROJECTION), Rect::new(203, 386, 175, 21));
        assert_eq!(at(&two, "profile_label"), Rect::new(20, 420, 183, 13));
        assert_eq!(at(&two, PROFILE), Rect::new(203, 416, 175, 21));
        for it in &two.items {
            let r = it.placed(&ControlMetrics::CLASSIC);
            assert!(
                r.x >= 20 && r.right() <= 378 && r.y >= 44 && r.bottom() <= 492,
                "{} at {r:?} leaves the content column",
                it.id
            );
        }
        let one = page(&Display::with_heads(vec![test_head("DP-1")]), Area::MIN);
        assert_eq!(at(&one, HEAD), Rect::new(20, 180, 358, 13));
        assert_eq!(
            page(&Display::default(), Area::MIN).items.len(),
            1,
            "the note alone"
        );
    }

    #[test]
    fn a_wider_page_gives_the_resolution_column_half_its_extra_width() {
        let wide = page(
            &pair(),
            Area {
                w: 558,
                ..Area::MIN
            },
        );
        assert_eq!(at(&wide, "res_group"), Rect::new(20, 200, 273, 64));
        assert_eq!(at(&wide, MODE), Rect::new(65, 213, 171, 26));
        assert_eq!(at(&wide, "more"), Rect::new(256, 211, 30, 13));
        assert_eq!(at(&wide, ORIENTATION), Rect::new(20, 289, 273, 21));
        assert_eq!(at(&wide, REFRESH), Rect::new(303, 220, 275, 21));
        assert_eq!(at(&wide, "vrr_label"), Rect::new(20, 326, 283, 13));
    }

    #[test]
    fn past_the_widest_column_the_well_stretches_and_the_rows_keep_their_width() {
        let widest = Area {
            w: Area::W_MAX,
            dh: 200,
            ..Area::MIN
        };
        let wider = Area {
            room: 400,
            ..widest
        };
        let (f, g) = (page(&pair(), widest), page(&pair(), wider));
        assert_eq!(at(&g, ARRANGE), Rect::new(20, 44, 1120, 298));
        for it in f.items.iter().filter(|it| it.id != ARRANGE) {
            assert_eq!(at(&g, it.id), at(&f, it.id), "{}", it.id);
        }
        reprisekit::pins::fonts();
        let theme = reprisekit::theme::Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let r = well(wider);
        let mut c = Canvas::new(r.right() as u32 + 20, r.bottom() as u32 + 20);
        form::draw(
            &mut c,
            &text,
            &theme.paint(),
            &g,
            false,
            theme.fonts.size_px,
        );
        let dir = reprisekit::crate_dir!().join("tests/pins");
        reprisekit::pins::check_file(
            &dir.join("display_wide_well.txt"),
            &[("two screens".into(), reprisekit::pins::fnv_in(&c, r))],
        );
    }

    #[test]
    fn the_pages_access_keys_are_its_own() {
        let f = page(&pair(), Area::MIN);
        let mut keys: Vec<char> = f
            .items
            .iter()
            .filter_map(|it| match &it.control {
                Control::Label { text, .. } => reprisekit::text::access_key(text),
                Control::Check { label, .. } => reprisekit::text::access_key(label),
                Control::Button { label, .. } => reprisekit::text::access_key(label),
                _ => None,
            })
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            vec!['c', 'f', 'i', 'l', 'm', 'o', 'p', 'r', 'v'],
            "Screen resolution's S is its group's"
        );
    }

    #[test]
    fn ctrl_arrows_move_the_picked_tile_on_the_page() {
        let mut d = pair();
        let mut f = page(&d, Area::MIN);
        f.focus_id(PRIMARY);
        assert_eq!(f.shove(arrange::Dir::Right), None, "the well has no focus");
        f.focus_id(ARRANGE);
        assert_eq!(
            f.shove(arrange::Dir::Right),
            Some(form::Event::Changed(ARRANGE))
        );
        assert!(read(&mut d, &f, ARRANGE));
        let at: Vec<_> = d.tiles().iter().map(|t| t.pos).collect();
        assert_eq!(at, vec![(1920, 0), (0, 0)]);
        assert_eq!(
            f.shove(arrange::Dir::Right),
            Some(form::Event::None),
            "at the edge"
        );
    }

    #[test]
    fn the_page_draws_the_arrangement_well() {
        let theme = reprisekit::theme::Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let f = page(&pair(), Area::MIN);
        let mut c = Canvas::new(398, 400);
        form::draw(&mut c, &text, &p, &f, false, theme.fonts.size_px);
        let Control::Arrange(a) = &f.item(ARRANGE).unwrap().control else {
            panic!("the well is an arrangement")
        };
        let lay = reprisekit::controls::arrange::layout(well(Area::MIN), a);
        let r = a.tile_rect(&lay, 0);
        assert_eq!(c.get(r.x, r.y), theme.colors.hilight.argb());
        assert_eq!(
            c.get(well(Area::MIN).x + 3, well(Area::MIN).y + 3),
            theme.colors.button_shadow.argb()
        );
    }

    #[test]
    fn the_page_shows_the_picks() {
        let mut h = test_head("DP-1");
        h.adaptive_sync = AdaptiveSync::Unsupported;
        h.scale = 1.5;
        let f = page(&Display::with_heads(vec![h]), Area::MIN);
        assert_eq!(
            f.item(MODE).unwrap().control,
            Control::TrackBar(TrackBar::new(2, 3))
        );
        assert_eq!(f.combo_selected(SCALE), Some(2));
        assert_eq!(f.combo_selected(ORIENTATION), Some(0));
        assert_eq!(f.combo_selected(REFRESH), Some(0));
        assert_eq!(f.combo_selected(VRR), Some(0));
        assert!(matches!(&f.item(VRR).unwrap().control, Control::Combo(c) if !c.enabled));
    }

    #[test]
    fn the_vrr_combo_shows_and_reads_the_three_policies() {
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        for (row, p) in [
            (2, VrrPolicy::Fullscreen),
            (1, VrrPolicy::On),
            (0, VrrPolicy::Off),
        ] {
            let mut f = page(&d, Area::MIN);
            f.set_combo(VRR, row);
            assert!(read(&mut d, &f, VRR));
            assert_eq!(d.pick().unwrap().vrr, p);
            assert_eq!(page(&d, Area::MIN).combo_selected(VRR), Some(row));
        }
    }

    #[test]
    fn display_links_text_size_under_its_last_row() {
        let d = Display::with_heads(vec![test_head("DP-1")]);
        let f = page(&d, Area::MIN);
        let note = f.item(TEXT_SIZE_NOTE).unwrap();
        assert_eq!(note.rect, Rect::new(20, 416, 358, 13));
        let Control::Link { label, enabled, .. } = &note.control else {
            panic!("a link: {:?}", note.control);
        };
        assert!(enabled);
        assert_eq!(
            label,
            "Text size on the Text and Keys page enlarges all text."
        );
    }

    fn scale_rows(f: &Form) -> Vec<String> {
        match &f.item(SCALE).unwrap().control {
            Control::Combo(c) => c.items.iter().map(|i| i.text.clone()).collect(),
            other => panic!("a combo: {other:?}"),
        }
    }

    fn label(f: &Form, id: &str) -> Option<String> {
        f.item(id).map(|it| match &it.control {
            Control::Label { text, .. } => text.clone(),
            Control::Lines(lines) => lines.concat(),
            other => panic!("{id} is a label: {other:?}"),
        })
    }

    #[test]
    fn each_scale_row_names_the_desktop_it_leaves() {
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        let rows = scale_rows(&page(&d, Area::MIN));
        assert_eq!(rows.len(), SCALE_ROWS);
        assert_eq!(rows[0], "100% (1920 x 1080)");
        assert_eq!(rows[2], "150% (1280 x 720)");
        assert_eq!(rows[4], "200% (960 x 540)");
        assert_eq!(rows[12], "400% (480 x 270)");
        d.pick_orientation(1);
        assert_eq!(
            scale_rows(&page(&d, Area::MIN))[4],
            "200% (540 x 960)",
            "a turned output swaps the sides"
        );
    }

    #[test]
    fn a_scale_leaving_a_desktop_under_800_by_600_warns_under_the_notes() {
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        assert_eq!(label(&page(&d, Area::MIN), SCALE_NOTE), None);
        d.pick_scale(scale_row(1.75));
        assert_eq!(
            label(&page(&d, Area::MIN), SCALE_NOTE),
            None,
            "1097 x 617 is roomy enough"
        );
        d.pick_scale(scale_row(2.0));
        let f = page(&d, Area::MIN);
        assert_eq!(
            label(&f, SCALE_NOTE).as_deref(),
            Some("At 200% the desktop is 960 x 540, too small for many windows.")
        );
        assert_eq!(at(&f, SCALE_NOTE), Rect::new(20, 431, 358, 26));
        d.pick_resolution(0);
        assert!(
            label(&page(&d, Area::MIN), SCALE_NOTE).is_some(),
            "1024 x 768 at 200% is 512 x 384"
        );
    }

    #[test]
    fn the_scale_warning_takes_the_sensor_notes_line() {
        let mut d = Display::with_heads(vec![test_head("eDP-1"), test_head("DP-1")]);
        d.sensor = Some(false);
        d.pick_scale(scale_row(4.0));
        let f = page(&d, Area::MIN);
        assert_eq!(at(&f, SCALE_NOTE), Rect::new(20, 461, 358, 26));
        assert!(f.item(SENSOR_NOTE).is_none());
        d.pick_scale(0);
        assert!(page(&d, Area::MIN).item(SENSOR_NOTE).is_some());
    }

    #[test]
    fn the_page_draws_its_trackbar_greyed_check_boxes_and_profile_combo_in_every_look() {
        use reprisekit::interface::Interface;
        let mut h = test_head("eDP-1");
        h.adaptive_sync = AdaptiveSync::Unsupported;
        let mut d = Display::with_heads(vec![h]);
        d.sensor = Some(false);
        let groups: &[(&str, &[pagelist::Item])] =
            &[("Display and Sound", &[pagelist::Item::Page("Display")])];
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::interfaces::theme_for(i);
            let text = TextRenderer::load(&theme.fonts);
            let (p, px, cm) = (
                theme.paint(),
                theme.fonts.size_px,
                theme.look.controls_at_100(),
            );
            let sheet =
                PropSheet::with_list(groups, vec![page(&d, Area::MIN)], crate::pages::CLIENT);
            let (w, h) = (sheet.size.0 as u32, sheet.size.1 as u32);
            let mut c = Canvas::new(w, h);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(&mut c, &text, &p, &sheet, false, px);
            let lay = sheet.layout(&text, px);
            for id in [MODE, VRR, AUTO_ROTATE, PROFILE] {
                let it = sheet.pages[0].item(id).unwrap();
                let mut want = Canvas::new(w, h);
                want.fill_rect(want.bounds(), theme.colors.button_face);
                draw_page(&mut want, &p, lay.page);
                let mut alone = Form::new(vec![it.clone()]);
                alone.set_focus(None);
                form::draw(&mut want, &text, &p.on_page(lay.page), &alone, false, px);
                let r = it.placed(&cm);
                for y in r.y..r.bottom() {
                    for x in r.x..r.right() {
                        assert_eq!(c.get(x, y), want.get(x, y), "{i:?}: {id} at ({x}, {y})");
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_profile_name_keeps_the_combo_in_the_column() {
        use reprisekit::interface::Interface;
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        let long = "Dell U2720Q #1 2026-11-13 21:04:33 D65 2.2 F-S XYZLUT+MTX";
        d.set_profiles(vec![listed("/p/dell.icc", long)], Vec::new());
        d.pick_profile(1);
        let groups: &[(&str, &[pagelist::Item])] =
            &[("Display and Sound", &[pagelist::Item::Page("Display")])];
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::interfaces::theme_for(i);
            let text = TextRenderer::load(&theme.fonts);
            let (p, px) = (theme.paint(), theme.fonts.size_px);
            let sheet =
                PropSheet::with_list(groups, vec![page(&d, Area::MIN)], crate::pages::CLIENT);
            let mut c = Canvas::new(sheet.size.0 as u32, sheet.size.1 as u32);
            propsheet::draw(&mut c, &text, &p, &sheet, false, px);
            let f = &sheet.pages[0];
            let combo = f.rect(PROFILE).unwrap();
            let column = f.rect(SCALE).unwrap();
            assert_eq!(combo.right(), column.right(), "{i:?}");
        }
    }

    fn enabled(f: &Form, id: &str) -> bool {
        matches!(
            f.item(id).map(|it| &it.control),
            Some(Control::Check { enabled: true, .. })
        )
    }

    #[test]
    fn a_built_in_panel_offers_rotate_automatically_while_an_accelerometer_is_reported() {
        let mut d = Display::with_heads(vec![test_head("eDP-1"), test_head("DP-1")]);
        let f = page(&d, Area::MIN);
        assert_eq!(at(&f, AUTO_ROTATE), Rect::new(20, 357, 13, 13));
        assert!(!enabled(&f, AUTO_ROTATE), "greyed until the sensor is read");
        assert!(f.item(SENSOR_NOTE).is_none());
        d.sensor = Some(true);
        let f = page(&d, Area::MIN);
        assert!(enabled(&f, AUTO_ROTATE));
        assert!(f.item(SENSOR_NOTE).is_none());
        d.sensor = Some(false);
        let f = page(&d, Area::MIN);
        assert!(!enabled(&f, AUTO_ROTATE));
        assert_eq!(at(&f, SENSOR_NOTE), Rect::new(20, 461, 358, 26));
        let keys: Vec<char> = (f.items.iter())
            .filter_map(|it| match &it.control {
                Control::Check { label, .. } => reprisekit::text::access_key(label),
                _ => None,
            })
            .collect();
        assert_eq!(keys.iter().filter(|k| **k == 't').count(), 1);
        d.pick_monitor(1);
        let f = page(&d, Area::MIN);
        assert!(
            f.item(AUTO_ROTATE).is_none(),
            "an external monitor does not turn"
        );
        assert!(f.item(SENSOR_NOTE).is_none());
    }

    #[test]
    fn a_read_moves_the_pick_and_the_rebuild_keeps_the_focus() {
        let mut d = Display::with_heads(vec![test_head("DP-1")]);
        let groups: &[(&str, &[pagelist::Item])] =
            &[("Display and Sound", &[pagelist::Item::Page("Display")])];
        let mut sheet =
            PropSheet::with_list(groups, vec![page(&d, Area::MIN)], crate::pages::CLIENT);
        sheet.pages[0].set_track(MODE, 0);
        sheet.pages[0].focus_id(MODE);
        assert!(read(&mut d, &sheet.pages[0], MODE));
        assert_eq!(d.mode_label(), "1024 by 768 pixels");
        assert!(
            !read(&mut d, &sheet.pages[0], "snap_picker"),
            "not the page's"
        );
        rebuild(&mut sheet, 0, &d);
        let f = &sheet.pages[0];
        assert_eq!(
            f.focus().and_then(|i| f.items.get(i)).map(|it| it.id),
            Some(MODE)
        );
        assert_eq!(f.track_pos(MODE), Some(0));
    }

    #[test]
    fn re_picking_the_shown_monitor_keeps_the_pending_picks() {
        let mut d = Display::with_heads(vec![test_head("DP-1"), test_head("HDMI-A-1")]);
        d.pick_resolution(0);
        d.pick_monitor(0);
        assert!(d.dirty(), "the same monitor keeps its picks");
        d.pick_monitor(1);
        assert_eq!(
            d.pick(),
            Some(d.running(d.head().unwrap())),
            "another monitor shows as it runs"
        );
        assert!(d.dirty(), "the first one's picks wait for Apply or Cancel");
    }

    #[test]
    fn a_scale_between_rows_selects_the_nearer_and_an_untouched_page_has_no_changes() {
        let mut h = test_head("DP-1");
        h.scale = 1.33;
        let d = Display::with_heads(vec![h]);
        assert_eq!(
            scale_row(d.pick().unwrap().scale),
            1,
            "1.33 is the 125% row"
        );
        assert_eq!(d.changes(), None);
        assert!(!d.dirty());
    }

    #[test]
    fn two_displays_offer_the_multiple_displays_row_and_one_does_not() {
        assert_eq!(
            Display::with_heads(vec![test_head("DP-1")]).projection_rows(),
            None
        );
        let d = pair();
        let (rows, sel) = d.projection_rows().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(
            (rows[sel].as_str(), rows[3].as_str()),
            ("Extend these displays", "Show only on 2")
        );
        let f = page(&d, Area::MIN);
        assert!(f.item(PROJECTION).is_some());
        assert!(
            page(&Display::with_heads(vec![test_head("DP-1")]), Area::MIN)
                .item(PROJECTION)
                .is_none()
        );
    }

    #[test]
    fn duplicate_asks_every_display_to_the_primary_place_in_the_common_mode() {
        let mut d = pair();
        d.pick_projection(1);
        assert!(d.dirty());
        let ch = d.changes().unwrap();
        let at: Vec<_> = (ch.set.iter())
            .map(|(n, c)| {
                (
                    n.as_str(),
                    c.enabled,
                    c.position,
                    c.mode.map(|m| m.refresh_mhz),
                )
            })
            .collect();
        assert_eq!(
            at,
            [
                ("DP-1", Some(true), Some((0, 0)), Some(60_000)),
                ("HDMI-A-1", Some(true), Some((0, 0)), Some(60_000)),
            ]
        );
        assert_eq!(ch.back[1].1.position, Some((1920, 0)));
        d.pick_projection(0);
        assert!(!d.dirty(), "picking what shows drops the pick");
    }

    #[test]
    fn only_2_turns_the_first_off_and_extend_brings_an_off_display_back() {
        let mut d = pair();
        d.pick_projection(3);
        let ch = d.changes().unwrap();
        assert_eq!(ch.set[0].1.enabled, Some(false));
        assert_eq!(ch.set[1].1.enabled, Some(true));
        let mut off = test_head("HDMI-A-1");
        off.enabled = false;
        off.current = None;
        let mut d = Display::with_heads(vec![test_head("DP-1"), off]);
        assert_eq!(d.names(), ["DP-1"]);
        let (rows, sel) = d.projection_rows().unwrap();
        assert_eq!(rows[sel], "Show only on 1");
        d.pick_projection(0);
        let ch = d.changes().unwrap();
        assert_eq!(
            (ch.set[1].1.enabled, ch.set[1].1.position),
            (Some(true), Some((1920, 0)))
        );
        assert_eq!(ch.back[1].1.enabled, Some(false), "No turns it off again");
    }

    #[test]
    fn a_display_keeps_its_number_while_another_is_off() {
        let mut off = test_head("DP-1");
        off.enabled = false;
        off.current = None;
        let d = Display::with_heads(vec![off, test_head("HDMI-A-1")]);
        let numbers: Vec<u32> = d.tiles().iter().map(|t| t.number).collect();
        assert_eq!(numbers, [2]);
        let (rows, sel) = d.projection_rows().unwrap();
        assert_eq!(rows[sel], "Show only on 2");
        let f = page(&d, Area::MIN);
        let Some(Control::Label { text, .. }) = f.item(HEAD).map(|it| &it.control) else {
            panic!("the head's label");
        };
        assert_eq!(text, "2. DELL U2412M (HDMI-A-1)");
        assert_eq!(
            d.connected_names(),
            ["DP-1", "HDMI-A-1"],
            "Identify's count"
        );
    }

    #[test]
    fn duplicated_displays_are_one_copy_group_in_the_well() {
        let mut b = test_head("HDMI-A-1");
        b.position = (0, 0);
        let d = Display::with_heads(vec![test_head("DP-1"), b]);
        let well = Arrange::new(d.tiles(), d.monitor());
        assert_eq!(well.copies(), [vec![0, 1]]);
    }

    #[test]
    fn a_third_display_shown_alone_is_a_fifth_row() {
        let off = |n| {
            let mut h = test_head(n);
            h.enabled = false;
            h
        };
        let d = Display::with_heads(vec![off("DP-1"), off("DP-2"), test_head("HDMI-A-1")]);
        let (rows, sel) = d.projection_rows().unwrap();
        assert_eq!((rows.len(), rows[sel].as_str()), (5, "Show only on 3"));
    }
}
