//! Painting Droplet opening layers off the loop ahead of use.

use reprisekit::controls::notifysheet::{
    SheetIcons, SheetOpening, WarmJob, WarmLayers, build_warm,
};
use reprisekit::look::widgets::BUTTON_ICON;
use reprisekit::style::SheetShape;
use reprisekit::taskbar::Edge;
use std::time::Instant;

use crate::compositor::State;
use crate::text::TextRenderer;

use super::layout::{Drawn, droplet_ends};
use super::paint::{relative, sheet_icons};
use super::{Balloon, droplets};

/// For each Droplet at rest, its next move's layers: under the lit rim while collapsed, the plain
/// one while open.
pub(super) fn warm_openings(state: &mut State) {
    if !droplets(state) || state.notify.warm_queued {
        return;
    }
    state.notify.warm_queued = true;
    state.handle.insert_idle(|state| {
        state.notify.warm_queued = false;
        let now = Instant::now();
        let Some(edge) = state.notify.edge else {
            return;
        };
        let shape = state.config.glass.notification;
        let waits = state.icons.waits();
        for i in 0..state.notify.stack.len() {
            let mut opening = std::mem::take(&mut state.notify.stack[i].opening);
            let job = warm_job(state, i, &mut opening, edge, shape, now);
            state.notify.stack[i].opening = opening;
            if let Some(job) = job {
                send(state, i, job);
            }
        }
        state.note_icon_waits(waits, crate::icon::IconWaiter::Notify);
    });
}

fn warm_job(
    state: &mut State,
    i: usize,
    opening: &mut SheetOpening,
    edge: Edge,
    shape: SheetShape,
    now: Instant,
) -> Option<WarmJob> {
    let b = &state.notify.stack[i];
    // A reply field's caret blinks, which would rebuild the layers on every blink.
    if !b.motion.settled(now) || b.reply.is_some() || !matches!(b.drawn, Some(Drawn::Sheet(_))) {
        return None;
    }
    let theme = state.config.theme.scaled(b.target.scale());
    let when = relative(b.shown_at.elapsed());
    let text = state.text.for_target(b.target);
    let [shut, open] = droplet_ends(&theme, text, &b.item, false, edge, shape, &when)?;
    let lit = b.open_drawn < 1.0;
    let (app, picture) = sheet_icons(&mut state.icons, b, &open, state.config.interface);
    let actions = b.item.button_icon_canvases(BUTTON_ICON * theme.scale.max(1));
    let icons = SheetIcons { app: app.as_ref(), picture: picture.as_ref(), actions: &actions };
    opening.warm_job(&b.glass, &theme, &shut, &open, icons, b.tint.flatten(), lit)
}

/// Paints `job` for the balloon at `i`.
fn send(state: &mut State, i: usize, job: WarmJob) {
    let b = &mut state.notify.stack[i];
    b.warm_gen += 1;
    let (serial, generation, target) = (b.serial, b.warm_gen, b.target);
    let sent = state.spawn_job(move || {
        let text = TextRenderer::load(job.fonts());
        let built = build_warm(job, text.for_target(target));
        Box::new(move |state: &mut State| {
            land_warm(&mut state.notify.stack, serial, generation, built);
        })
    });
    if !sent {
        state.notify.stack[i].opening.forget_job();
    }
}

/// Nothing when the balloon left or sent a later job since.
pub(super) fn land_warm(stack: &mut [Balloon], serial: u64, generation: u64, built: WarmLayers) {
    if let Some(b) = stack.iter_mut().find(|b| b.serial == serial && b.warm_gen == generation) {
        b.opening.install(&mut b.glass, built);
    }
}
