//! Menus, jump lists, the Start panel, the tray flyout and the OSD panel fading out once closed,
//! and the tray flyout and the OSD panel fading in. A closed popup leaves its owner's state and takes no input at once; only its
//! tree lingers, fading over [`close_ms`], then goes. Opening the same popup again during that
//! fade takes the tree's place at the opacity it had reached ([`reclaim`]). Both fades follow
//! `[effects] menu_animation`, which `reduce_motion` turns to "none".

use std::time::{Duration, Instant};

use reprisescene::{Input, NodeId, TreeId};
use smithay::output::Output;

use crate::{animclock::Anim, compositor::State, config::MenuAnimation, glass::Backdrop};

/// Which popup a fading tree showed: the one [`reclaim`] hands back.
#[derive(Clone, Debug, PartialEq)]
pub enum PopupKey {
    /// A menu at `depth` of the stack, with its rect in layout coordinates.
    Menu {
        depth: usize,
        rect: crate::raster::Rect,
        output: Output,
    },
    StartPanel(Output),
    TrayFlyout(Output),
    Osd(Output),
}

struct Leaving {
    tree: TreeId,
    key: PopupKey,
    from: f32,
    since: Instant,
    /// The glass under the popup and the tree it is in, kept until the tree goes.
    backdrop: Option<(Backdrop, TreeId)>,
}

struct Arriving {
    tree: TreeId,
    output: Output,
    from: f32,
    since: Instant,
}

#[derive(Default)]
pub struct PopupFades {
    leaving: Vec<Leaving>,
    arriving: Vec<Arriving>,
}

pub fn fades(state: &State) -> bool {
    state.config.menu_opening() != MenuAnimation::None
}

pub fn open_ms(state: &State) -> f32 {
    state.config.theme.metrics.menu_fade_ms.max(1) as f32
}

/// When a fade in that is at `at` now would have started.
pub fn opened_at(state: &State, at: f32) -> Instant {
    let now = crate::animclock::now();
    let back = Duration::from_secs_f32(at * open_ms(state) / 1000.0);
    now.checked_sub(back).unwrap_or(now)
}

/// A fade out runs two thirds of the fade in.
fn close_ms(state: &State) -> f32 {
    (state.config.theme.metrics.menu_fade_ms * 2 / 3).max(1) as f32
}

/// How far, 0 to 1, a run of `ms` from `since` has got at `now`.
pub fn progress(since: Instant, now: Instant, ms: f32) -> f32 {
    (now.saturating_duration_since(since).as_secs_f32() * 1000.0 / ms).min(1.0)
}

/// `from` moved by `toward` (+1 in, -1 out) at one whole opacity per `ms` since `since`.
fn level(from: f32, since: Instant, now: Instant, ms: f32, toward: f32) -> f32 {
    (from + toward * progress(since, now, ms)).clamp(0.0, 1.0)
}

/// Takes closed popup `tree` off input and fades it out from its opacity now, then destroys it;
/// destroys it at once when popups do not fade.
pub fn leave(state: &mut State, tree: TreeId, key: PopupKey, backdrop: Option<(Backdrop, TreeId)>) {
    state.popup_fades.arriving.retain(|a| a.tree != tree);
    let from = state.scene.opacity(tree).unwrap_or(1.0);
    let l = Leaving {
        tree,
        key,
        from,
        since: crate::animclock::now(),
        backdrop,
    };
    if !fades(state) || from <= 0.0 {
        finish(state, l);
        return;
    }
    state.scene.set_input(tree, Input::Passthrough);
    state.popup_fades.leaving.push(l);
    state.animate(Anim::PopupFade);
}

/// Popup `tree`, closed while it unrolls from `opened`, fades out from how far it got, so a reopen
/// during the fade starts no fuller than what showed.
pub fn unrolled_so_far(state: &mut State, tree: TreeId, opened: Instant) {
    let t = progress(opened, crate::animclock::now(), open_ms(state));
    let at = state.scene.opacity(tree).unwrap_or(1.0).min(t);
    state.scene.set_opacity(tree, at);
}

/// The opacity popup `key`'s fading tree had reached, which goes now for the popup opening again
/// in its place; None when none fades.
pub fn reclaim(state: &mut State, key: &PopupKey) -> Option<f32> {
    let i = state
        .popup_fades
        .leaving
        .iter()
        .position(|l| l.key == *key)?;
    let l = state.popup_fades.leaving.remove(i);
    let at = state.scene.opacity(l.tree).unwrap_or(0.0);
    finish(state, l);
    Some(at)
}

/// Drops `tree`, which its owner destroys for a redrawn one, from the fades in; the opacity it had
/// reached.
pub fn replaced(state: &mut State, tree: TreeId) -> f32 {
    state.popup_fades.arriving.retain(|a| a.tree != tree);
    state.scene.opacity(tree).unwrap_or(1.0)
}

pub fn arrive(state: &mut State, tree: TreeId, output: Output, from: f32) {
    state.scene.set_opacity(tree, from);
    state.popup_fades.arriving.push(Arriving {
        tree,
        output,
        from,
        since: crate::animclock::now(),
    });
    state.animate(Anim::PopupFade);
}

/// Ends every fade on `output`, gone: the trees on it go, those fading in show whole.
pub fn output_gone(state: &mut State, output: &Output) {
    let on = |k: &PopupKey| match k {
        PopupKey::Menu { output: o, .. }
        | PopupKey::StartPanel(o)
        | PopupKey::TrayFlyout(o)
        | PopupKey::Osd(o) => o == output,
    };
    let (gone, kept) = std::mem::take(&mut state.popup_fades.leaving)
        .into_iter()
        .partition(|l| on(&l.key));
    state.popup_fades.leaving = kept;
    for l in gone {
        finish(state, l);
    }
    let fades = &mut state.popup_fades;
    let (shown, kept) = std::mem::take(&mut fades.arriving)
        .into_iter()
        .partition(|a| a.output == *output);
    fades.arriving = kept;
    for a in shown {
        state.scene.set_opacity(a.tree, 1.0);
    }
}

/// Ends every fade out at once: a still of the screen taken next shows none of the closed popups.
pub fn end_leaving(state: &mut State) {
    for l in std::mem::take(&mut state.popup_fades.leaving) {
        finish(state, l);
    }
}

/// Ends every fade at once: a reload may have turned fades off or changed the look.
pub fn end_all(state: &mut State) {
    end_leaving(state);
    for a in std::mem::take(&mut state.popup_fades.arriving) {
        state.scene.set_opacity(a.tree, 1.0);
        crate::backend::schedule(state, &a.output);
    }
}

fn finish(state: &mut State, l: Leaving) {
    if let Some((mut backdrop, glass_tree)) = l.backdrop
        && matches!(l.key, PopupKey::StartPanel(_))
    {
        backdrop.set(&mut state.scene, &state.glass, glass_tree, None);
        state.start_backdrop = Some(backdrop);
    }
    state.destroy_redrawn(l.tree);
}

/// One frame of every popup fading in or out; whether one still fades.
pub fn step(state: &mut State, now: Instant) -> bool {
    let (open, close) = (open_ms(state), close_ms(state));
    let fades = &state.popup_fades;
    let trees: Vec<NodeId> = (fades.leaving.iter().map(|l| l.tree.into()))
        .chain(fades.arriving.iter().map(|a| a.tree.into()))
        .collect();
    if trees.is_empty() {
        return false;
    }
    let mut was = state.outputs_of_nodes(&trees);
    // A popup fading in from nothing yet shows on no output.
    for a in &fades.arriving {
        if !was.contains(&a.output) {
            was.push(a.output.clone());
        }
    }
    let leaving = std::mem::take(&mut state.popup_fades.leaving);
    let arriving = std::mem::take(&mut state.popup_fades.arriving);
    let mut shown = Vec::new();
    for l in leaving {
        let at = level(l.from, l.since, now, close, -1.0);
        if at <= 0.0 {
            finish(state, l);
            continue;
        }
        state.scene.set_opacity(l.tree, at);
        shown.push(l.tree.into());
        state.popup_fades.leaving.push(l);
    }
    for a in arriving {
        let at = level(a.from, a.since, now, open, 1.0);
        state.scene.set_opacity(a.tree, at);
        shown.push(a.tree.into());
        if at < 1.0 {
            state.popup_fades.arriving.push(a);
        }
    }
    state.redraw_nodes(was, &shown);
    let fades = &state.popup_fades;
    !fades.leaving.is_empty() || !fades.arriving.is_empty()
}

#[cfg(test)]
impl PopupFades {
    pub fn leaving(&self) -> Vec<TreeId> {
        self.leaving.iter().map(|l| l.tree).collect()
    }
}
