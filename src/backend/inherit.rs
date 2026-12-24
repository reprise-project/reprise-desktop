//! Starting on the screens the last owner left lit (a login screen, the console): an output whose
//! CRTC already sends the wanted mode shows its first frame by a page flip, so its monitor never
//! loses the signal.

use std::collections::HashMap;

use smithay::{
    backend::drm::DrmDevice,
    reexports::drm::control::{Device as _, Mode, ModeFlags, connector, crtc},
};

use super::commit::Phase;
use super::outputs::Enable;
use super::reset::{Props, props};

/// The CRTCs another owner left lit that no output has taken yet. The next device reset ends it.
pub(super) type Inherited = HashMap<crtc::Handle, Lit>;

/// What a lit CRTC drives.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lit {
    connector: connector::Handle,
    mode: Mode,
}

/// A lit CRTC as the device opens. `C` is a connector.
#[derive(Clone, Debug)]
struct Found<C> {
    /// With each one's link-status BAD or not.
    connectors: Vec<(C, bool)>,
    /// The primary planes that show on it, and the one its `DrmSurface` will take.
    primaries: Vec<u32>,
    takes: Option<u32>,
}

/// The connector of each lit CRTC, or `None` when the device needs a reset: two connectors on one
/// CRTC, or a plane the first frame may not reach, would conflict with commits of single outputs,
/// and a BAD link needs a full modeset.
fn keep<C: Copy>(lit: &[Found<C>], overlay_lit: bool) -> Option<Vec<C>> {
    if lit.is_empty() || overlay_lit {
        return None;
    }
    lit.iter()
        .map(|f| match f.connectors[..] {
            [(c, false)] if f.primaries.iter().all(|&p| f.takes == Some(p)) => Some(c),
            _ => None,
        })
        .collect()
}

/// `None` when `drm` must be reset before use.
pub(super) fn read(drm: &DrmDevice) -> Option<Inherited> {
    if !drm.is_atomic() {
        return None;
    }
    match lit(drm) {
        Ok(kept) => kept,
        Err(e) => {
            log::warn!("reading the screens left lit: {e}");
            None
        }
    }
}

fn lit(drm: &DrmDevice) -> Result<Option<Inherited>, String> {
    const OVERLAY: u64 = 0;
    const PRIMARY: u64 = 1;
    const LINK_BAD: u64 = 1;
    let fd = drm.device_fd();
    let mut names = HashMap::new();
    let value = |p: &Props, name: &str| p.get(name).map_or(0, |(_, v)| *v);
    let res = fd
        .resource_handles()
        .map_err(|e| format!("resources: {e}"))?;
    let mut connectors = Vec::new();
    for &c in res.connectors() {
        let p = props(fd, c, &mut names)?;
        let bad = value(&p, "link-status") == LINK_BAD;
        connectors.push((value(&p, "CRTC_ID"), (c, bad)));
    }
    let mut overlay_lit = false;
    let mut primaries = Vec::new();
    for pl in fd.plane_handles().map_err(|e| format!("planes: {e}"))? {
        let p = props(fd, pl, &mut names)?;
        let (kind, at) = (value(&p, "type"), value(&p, "CRTC_ID"));
        overlay_lit |= kind == OVERLAY && at != 0;
        if kind == PRIMARY {
            let info = fd.get_plane(pl).map_err(|e| format!("{pl:?}: {e}"))?;
            primaries.push((u32::from(pl), at, res.filter_crtcs(info.possible_crtcs())));
        }
    }
    let mut crtcs = Vec::new();
    let mut found = Vec::new();
    for &c in res.crtcs() {
        let info = fd.get_crtc(c).map_err(|e| format!("{c:?}: {e}"))?;
        let Some(mode) = info.mode() else {
            continue;
        };
        let id: u32 = c.into();
        let on = |(at, conn): &(u64, _)| (*at == u64::from(id)).then_some(*conn);
        crtcs.push((c, mode));
        found.push(Found {
            connectors: connectors.iter().filter_map(on).collect(),
            primaries: (primaries.iter())
                .filter(|(_, at, _)| *at == u64::from(id))
                .map(|(pl, ..)| *pl)
                .collect(),
            // The first that fits, as `DrmDevice::create_surface` picks.
            takes: (primaries.iter())
                .find(|(_, _, fits)| fits.contains(&c))
                .map(|(pl, ..)| *pl),
        });
    }
    Ok(keep(&found, overlay_lit).map(|kept| {
        crtcs
            .into_iter()
            .zip(kept)
            .map(|((crtc, mode), connector)| (crtc, Lit { connector, mode }))
            .collect()
    }))
}

/// The running mode when it is the same signal as `wanted`, so that Smithay finds nothing to set.
pub(super) fn mode_for(
    inherited: Option<&Inherited>,
    crtc: crtc::Handle,
    connector: connector::Handle,
    wanted: Mode,
) -> Mode {
    inherited
        .and_then(|i| i.get(&crtc))
        .filter(|l| {
            let runs = (l.connector, Timings::of(&l.mode));
            same_signal(&runs, &(connector, Timings::of(&wanted)))
        })
        .map_or(wanted, |l| l.mode)
}

/// What became of an output's first frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum First {
    Shown,
    /// It could not be drawn, or the kernel refused it.
    Lost,
    Stalled(Phase),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    Keep,
    /// From here on a lost frame resets nothing.
    End,
    Reset,
}

/// `unclaimed`: a lit CRTC is still without an output; `None` once the device was reset or its
/// start is over. `others`: another output waits for its first frame. A job still in the kernel is
/// waited for, since a reset could only queue behind it.
pub(super) fn after_first(unclaimed: Option<bool>, others: bool, first: First) -> Then {
    let Some(unclaimed) = unclaimed else {
        return Then::Keep;
    };
    match first {
        First::Shown if unclaimed || others => Then::Keep,
        First::Shown => Then::End,
        First::Lost | First::Stalled(Phase::Flipping { .. }) => Then::Reset,
        First::Stalled(_) => Then::Keep,
    }
}

/// Whether a `lit` CRTC has no output `queued` to be enabled on it.
pub(super) fn unclaimed<C>(lit: impl IntoIterator<Item = C>, queued: impl Fn(C) -> bool) -> bool {
    !lit.into_iter().all(queued)
}

/// The other screens left lit on an `inherited` device may be what the output conflicts with: it is
/// tried again after a reset.
pub(super) fn failed_enable(inherited: bool) -> Enable {
    match inherited {
        true => Enable::Queued,
        false => Enable::Refused,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timings {
    clock: u32,
    size: (u16, u16),
    hsync: (u16, u16, u16),
    vsync: (u16, u16, u16),
    hskew: u16,
    vscan: u16,
    flags: ModeFlags,
}

impl Timings {
    fn of(m: &Mode) -> Timings {
        Timings {
            clock: m.clock(),
            size: m.size(),
            hsync: m.hsync(),
            vsync: m.vsync(),
            hskew: m.hskew(),
            vscan: m.vscan(),
            flags: m.flags(),
        }
    }
}

/// The modes may differ in name, type and picture aspect, which an X server leaves out. Below 720
/// lines HDMI has a 4:3 and a 16:9 format of the same timings, so those always count as different.
/// From 720 lines on the twins are 16:9 and 64:27 and count as the same.
fn same_signal<C: PartialEq>(runs: &(C, Timings), wanted: &(C, Timings)) -> bool {
    runs == wanted && runs.1.size.1 >= 720
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(connectors: &[(u32, bool)]) -> Found<u32> {
        Found {
            connectors: connectors.to_vec(),
            primaries: vec![31],
            takes: Some(31),
        }
    }

    #[test]
    fn lit_screens_are_kept_when_each_has_a_crtc_of_its_own() {
        assert_eq!(keep(&[on(&[(7, false)])], false), Some(vec![7]));
        let two = [on(&[(7, false)]), on(&[(9, false)])];
        assert_eq!(keep(&two, false), Some(vec![7, 9]));
    }

    #[test]
    fn a_state_that_single_outputs_cannot_take_over_is_reset() {
        assert_eq!(keep::<u32>(&[], false), None, "nothing is lit");
        let one = on(&[(7, false)]);
        let alone = std::slice::from_ref(&one);
        assert_eq!(keep(alone, true), None, "an overlay plane is lit");
        let cloned = on(&[(8, false), (9, false)]);
        assert_eq!(keep(&[one.clone(), cloned], false), None, "a mirrored CRTC");
        assert_eq!(keep(&[one.clone(), on(&[])], false), None, "no connector");
        assert_eq!(keep(&[one, on(&[(9, true)])], false), None, "a BAD link");
    }

    #[test]
    fn a_primary_plane_the_first_frame_would_not_reach_is_reset() {
        let with = |primaries: &[u32], takes| Found {
            primaries: primaries.to_vec(),
            takes,
            ..on(&[(7, false)])
        };
        assert_eq!(keep(&[with(&[31], Some(31))], false), Some(vec![7]));
        assert_eq!(keep(&[with(&[], Some(31))], false), Some(vec![7]), "blank");
        assert_eq!(keep(&[with(&[32], Some(31))], false), None, "another one");
        assert_eq!(keep(&[with(&[31, 32], Some(31))], false), None, "a second");
        assert_eq!(keep(&[with(&[31], None)], false), None, "none to take");
    }

    #[test]
    fn a_start_on_lit_screens_ends_once_every_output_showed_a_frame() {
        let shown = |unclaimed, others| after_first(unclaimed, others, First::Shown);
        assert_eq!(shown(Some(false), false), Then::End);
        assert_eq!(shown(Some(false), true), Then::Keep, "another one waits");
        assert_eq!(shown(Some(true), false), Then::Keep, "a CRTC is unclaimed");
        assert_eq!(shown(None, false), Then::Keep);
    }

    #[test]
    fn a_first_frame_that_never_shows_resets_the_device_once() {
        let since = std::time::Instant::now();
        let no_vblank = First::Stalled(Phase::Flipping { since });
        for first in [First::Lost, no_vblank] {
            for (unclaimed, others) in [(false, false), (false, true), (true, false)] {
                assert_eq!(after_first(Some(unclaimed), others, first), Then::Reset);
            }
            assert_eq!(after_first(None, false, first), Then::Keep, "after it");
        }
        let kind = super::super::commit::Kind::Flip { modeset: true };
        let in_kernel = First::Stalled(Phase::Busy { kind, since });
        assert_eq!(after_first(Some(false), false, in_kernel), Then::Keep);
    }

    #[test]
    fn a_lit_crtc_is_unclaimed_until_an_output_is_queued_for_it() {
        assert!(!unclaimed([], |_: u32| false), "every one was taken");
        assert!(!unclaimed([5, 6], |c| c == 5 || c == 6));
        assert!(unclaimed([5, 6], |c| c == 5));
    }

    #[test]
    fn an_output_that_cannot_be_made_waits_for_the_reset_only_on_lit_screens() {
        assert_eq!(failed_enable(true), Enable::Queued);
        assert_eq!(failed_enable(false), Enable::Refused);
    }

    fn timings(lines: u16) -> Timings {
        Timings {
            clock: 148_500,
            size: (1920, lines),
            hsync: (2008, 2052, 2200),
            vsync: (lines + 4, lines + 9, lines + 45),
            hskew: 0,
            vscan: 0,
            flags: ModeFlags::PHSYNC | ModeFlags::PVSYNC,
        }
    }

    #[test]
    fn the_same_timings_on_the_same_connector_are_the_same_signal() {
        let want = (7, timings(1080));
        assert!(same_signal(&want, &want));
        assert!(!same_signal(&(9, want.1), &want), "another connector");
        let slower = Timings {
            clock: 148_352,
            ..want.1
        };
        assert!(!same_signal(&(7, slower), &want), "59.94 Hz is not 60 Hz");
        let polarity = Timings {
            flags: ModeFlags::PHSYNC | ModeFlags::NVSYNC,
            ..want.1
        };
        assert!(!same_signal(&(7, polarity), &want));
        let sd = (7, timings(576));
        assert!(!same_signal(&sd, &sd), "576 lines come in two aspects");
    }
}
