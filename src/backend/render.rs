use std::{sync::Arc, time::Duration};

use smithay::{
    backend::{
        drm::{
            DrmEventMetadata, DrmEventTime,
            compositor::{CursorMove, FrameFlags, PrimaryPlaneElement},
        },
        renderer::{
            element::{Element, Id},
            gles::GlesRenderer,
            utils::DamageSnapshot,
        },
        session::Session,
    },
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
    utils::{Monotonic, Rectangle},
    wayland::presentation::Refresh,
};

use crate::{
    capture::{Drew, Ended},
    compositor::State,
    framepace::Done,
    glass::{Hold, Under},
    reblur::Reblur,
    render::{OutputElement, Parts},
    waterview::Stepped,
};

use reprisescene::SurfacePass;

use super::drivercache;
use super::feedback;
use super::gamma::{Gamma, flush_gamma};
use super::inherit::First;
use super::links::retrain_link;
use super::outputs::power_off;
use super::schedule::{Ask, queue_render, request};
use super::session::first_frame;
use super::steps::{on_quiet, watch};
use super::{
    Flip, Head, InFlight, Out, Screen, Surface, Work, commit, lock, schedule, schedule_step,
    screen_of, surface_mut,
};

/// The flags a frame renders with. A full-output client buffer may take the primary plane in any
/// format the plane scans (a 10-bit video over the 8-bit swapchain); Smithay's test commit rejects
/// what the plane cannot show. While a YUV buffer is shown it may not, so it never changes colour
/// encoding between plane and frame (`reprisescene::plane_format`).
pub(super) fn frame_flags(yuv_shown: bool) -> FrameFlags {
    match yuv_shown {
        true => FrameFlags::DEFAULT,
        false => FrameFlags::DEFAULT | FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY,
    }
}

/// Whether any of `elements` shows a client buffer in a format [`reprisescene::plane_format`]
/// keeps off planes.
fn shows_yuv(renderer: &mut GlesRenderer, elements: &[OutputElement]) -> bool {
    use smithay::backend::{
        allocator::Buffer,
        renderer::element::{RenderElement, UnderlyingStorage},
    };
    elements
        .iter()
        .any(|e| match e.underlying_storage(renderer) {
            Some(UnderlyingStorage::Wayland(b)) => smithay::wayland::dmabuf::get_dmabuf(b)
                .is_ok_and(|d| !reprisescene::plane_format(d.format().code)),
            _ => false,
        })
}

/// Whether the screen offers its surfaces to overlay planes: with `[display] overlay_planes`, and
/// not while a window is dragged or resized, which would move and retest the plane every frame.
pub(super) fn offers_planes(overlay_planes: bool, dragging: bool) -> bool {
    overlay_planes && !dragging
}

/// Whether a frame sends its surfaces dma-buf feedback: not while a drag withholds the overlay
/// planes, which would send every window the default feedback and the scanout one after it.
pub(super) fn sends_feedback(overlay_planes: bool, dragging: bool) -> bool {
    offers_planes(overlay_planes, dragging) == overlay_planes
}

fn flip_time(
    state: &State,
    meta: Option<&DrmEventMetadata>,
) -> (Duration, u64, wp_presentation_feedback::Kind) {
    use wp_presentation_feedback::Kind;
    let seq = meta.map_or(0, |m| u64::from(m.sequence));
    match meta.map(|m| m.time) {
        Some(DrmEventTime::Monotonic(t)) if !t.is_zero() => {
            (t, seq, Kind::Vsync | Kind::HwClock | Kind::HwCompletion)
        }
        _ => (state.clock.now().into(), seq, Kind::Vsync),
    }
}

pub(super) fn vblank(state: &mut State, head: Head, meta: Option<&DrmEventMetadata>) {
    let flip = flip_time(state, meta);
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    if let Some(flip) = s.track.vblank(flip) {
        flipped(state, head, flip);
    }
}

/// The frame queued on `head` reached the screen at `flip`.
pub(super) fn flipped(state: &mut State, head: Head, (time, seq, kind): Flip) {
    let counting = state.config.debug.overlay;
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    let submitted = lock(&s.compositor).frame_submitted();
    if let Err(e) = submitted {
        log::warn!("{}: frame submit: {e}", s.output.name());
    }
    if let Some(mut feedback) = s.presenting.take() {
        let refresh = s.output.current_mode().map_or(60_000, |m| m.refresh.max(1));
        let refresh = Duration::from_micros(1_000_000_000 / refresh as u64);
        feedback.presented::<_, Monotonic>(time, Refresh::fixed(refresh), seq, kind);
    }
    s.last_flip = Some(std::time::Instant::now());
    if counting {
        s.stats.flipped(time, s.needs_redraw);
    }
    let (output, redraw) = (s.output.clone(), s.needs_redraw);
    retrain_link(state, head);
    flush_gamma(state, head);
    crate::power::presented(state, &output);
    crate::sessionlock::presented(state, &output);
    crate::wake::presented(state, &output);
    crate::sessionfade::presented(state, &output);
    first_frame(state, head, First::Shown);
    if redraw {
        render(state, head);
    } else {
        state.glass.output_stopped(&output);
    }
    watch(state);
}

pub(super) fn render(state: &mut State, head: Head) {
    state.settle_moves();
    let output = match due(state, head) {
        Some((Due::Now, output)) => output,
        Some((Due::Away, _)) => return callbacks_after_a_frame(state, head, false),
        _ => return,
    };
    if held_back(state, head) {
        return;
    }
    release_timed(state, head, &output);
    let started = std::time::Instant::now();
    if let Some(source) = state.fitted_source(&output) {
        return render_copy(state, head, &output, &source, started);
    }
    let mut asked_at = None;
    let mut pointer_only = false;
    if let Some(s) = surface_mut(state, head) {
        s.needs_redraw = false;
        asked_at = s.asked_at.take();
        pointer_only = std::mem::take(&mut s.pointer_only);
        if pointer_only && let Some(ended) = pointer_frame(state, head, &output, started) {
            // A queued cursor frame finishes on its `Done` (`committed`), at once when main
            // committed it.
            if let Some(ended) = ended {
                finish(state, head, &output, ended, None, started);
            }
            watch(state);
            return;
        }
    }
    advance(state, &output);
    let prompts = crate::wake::changes(state, &output);
    let border = crate::captureborder::elements(state, &output);
    let (fade, fade_next) = crate::sessionfade::element(state, &output);
    let (pointer, own) =
        crate::console::pointer::drawn_on(state, &output, state.pointer_location());
    let focus = state.magnifier_focus(&output);
    let dragged = crate::glass::dragged_tree(state);
    let State {
        backend,
        scene,
        cursor,
        saver,
        cursors,
        config,
        glass,
        water,
        interaction,
        magnifier,
        ..
    } = state;
    let cursor = crate::saverview::cursor(saver, own_cursor(own, cursor));
    let Some(b) = backend.as_mut() else {
        return;
    };
    let Some(s) = b.surfaces.get_mut(&head) else {
        return;
    };
    s.pointer_shown =
        reprisescene::output_rect(&output).is_some_and(|g| g.to_f64().contains(pointer));
    let scene_kept = s.scene_seen == scene.changes() && !s.captures_owed;
    s.scene_seen = scene.changes();
    let now = std::time::Instant::now();
    let at = asked_at.unwrap_or(now);
    let cap = crate::reblur::cap(
        config.glass.blur_rate,
        crate::framepace::interval(output.current_mode().map_or(0, |m| m.refresh)),
    );
    let catch_up = std::mem::take(&mut s.catch_up);
    let reblur = crate::reblur::when(
        !std::mem::take(&mut s.scene_changed) && !catch_up,
        s.last_blur.map(|t| at.saturating_duration_since(t)),
        cap,
    );
    let hold = match reblur {
        Reblur::Now => {
            // A catch-up keeps the cap's phase: the program's next commit blurs on time.
            if !catch_up {
                s.last_blur = Some(at);
            }
            None
        }
        Reblur::Wait(wait) => Some(wait.saturating_sub(now - at)),
    };
    let stepped = water.step(&mut b.renderer, &output);
    let drew = capture_drew(pointer_only, scene_kept, &stepped);
    let under = glass_under(std::mem::take(&mut s.backdrop_changed), stepped.moved);
    let glass_hold = glass_hold(hold, under);
    let quality = crate::glass::quality(interaction, &config.glass);
    glass.begin(&output, config.glass, quality, glass_hold);
    let clear = crate::render::clear_color(&config.theme.colors);
    let filter = crate::magnifier::filter_matrix(&config.accessibility);
    let wanted = crate::glass::wanted(config);
    let late = wanted
        && glass.trails_on(
            &output,
            crate::glass::drag_shows_on(scene, dragged, &output),
        )
        && glass.show_last(scene, &output);
    if !late {
        glass.update_screen_backdrop(&mut b.renderer, scene, &output, clear, wanted, under);
    }
    magnifier.still = config.effects.reduce_motion;
    let was_zoomed = magnifier.zooms(&output);
    let mut build = |renderer: &mut GlesRenderer| {
        crate::magnifier::output_elements(
            magnifier,
            renderer,
            Parts {
                scene,
                cursor,
                cursors,
                pointer,
                scanout: offers_planes(config.overlay_planes, dragged.is_some()),
            },
            &output,
            clear,
            filter,
            focus,
        )
    };
    let mut elements = build(&mut b.renderer);
    let scale = smithay::utils::Scale::from(output.current_scale().fractional_scale());
    if glass.settle(&output, &elements, scale) {
        drop(elements);
        glass.update_backdrop(&mut b.renderer, scene, &output, clear, wanted);
        elements = build(&mut b.renderer);
    }
    let zoom_dropped = was_zoomed && !magnifier.zooms(&output);
    if !border.is_empty() {
        let below_pointer = elements
            .iter()
            .position(|e| e.kind() != smithay::backend::renderer::element::Kind::Cursor)
            .unwrap_or(elements.len());
        elements.splice(
            below_pointer..below_pointer,
            border.into_iter().map(OutputElement::Border),
        );
    }
    if let Some(fade) = fade {
        elements.insert(0, OutputElement::Border(fade));
    }
    b.shm_textures.update(&mut b.renderer);
    let mut empty = false;
    let shared = Arc::clone(&s.compositor);
    let mut compositor = lock(&shared);
    let flags = frame_flags(shows_yuv(&mut b.renderer, &elements));
    let rendered = compositor.render_frame(&mut b.renderer, &elements, clear, flags);
    let modeset = compositor.surface().commit_pending();
    let failed = rendered.is_err();
    let mut feedback = None;
    let drawn = match rendered {
        Ok(r) => {
            if let PrimaryPlaneElement::Swapchain(e) = &r.primary_element {
                crate::gpufence::issued(&b.renderer, &e.sync);
            }
            let pass = scene.surface_pass(&output);
            scene.update_surfaces(&pass, &r.states);
            let overlays = config.overlay_planes;
            if sends_feedback(overlays, dragged.is_some()) {
                let implicit = s.implicit_modifiers;
                let scanout = feedback::current(&mut s.plane_feedback, overlays, || {
                    let surface = compositor.surface();
                    let name = output.name();
                    feedback::for_surface(
                        &b.renderer,
                        b.render_node,
                        surface,
                        overlays,
                        implicit,
                        &name,
                    )
                });
                let scanned = match &r.primary_element {
                    PrimaryPlaneElement::Element(e) => Some(e.id()),
                    PrimaryPlaneElement::Swapchain(_) => None,
                };
                let area = (output.current_mode()).map(|m| {
                    Rectangle::from_size(output.current_transform().transform_size(m.size))
                });
                let primary = area
                    .map(|a| feedback::on_primary(&elements, scanned, scale, a))
                    .unwrap_or_default();
                let default = &b.default_feedback;
                scene.send_dmabuf_feedback(&pass, &r.states, default, |s| {
                    let primary = primary.contains(&Id::from(s));
                    scanout.pick(primary).unwrap_or(default)
                });
            }
            if r.is_empty {
                empty = true;
                false
            } else {
                if config.debug.overlay
                    && let PrimaryPlaneElement::Swapchain(e) = &r.primary_element
                {
                    count_damage(s, &e.damage, &output);
                }
                feedback = Some(scene.take_presentation_feedback(&pass, &r.states));
                true
            }
        }
        Err(e) => {
            log::warn!("{}: render: {e:?}", output.name());
            false
        }
    };
    drop(compositor);
    drop(elements);
    let held = hold.filter(|_| glass.any_stale());
    if held.is_some() {
        s.held += 1;
    }
    let owed = cap.filter(|_| hold.is_some() && held.is_none() && glass.owes(&output));
    let water_moves = water.next_step(&output).is_some();
    let held = crate::reblur::catch_up(held, water_moves);
    let owed = crate::reblur::catch_up(owed, water_moves);
    let flight = InFlight {
        started,
        held,
        feedback,
        pointer: false,
        drew,
        prompts: Some(prompts),
    };
    let flipping = drawn && send_flip(s, modeset, flight);
    // The late glass update runs after the flip is sent, so its blur stays off this frame's path.
    let late_changed = late && glass.update_late(&mut b.renderer, scene, &output, clear);
    if !flipping {
        let ended = match empty {
            true => Ended::Empty(drew),
            false => Ended::Lost(drew),
        };
        finish(state, head, &output, ended, held, started);
    }
    if flipping && modeset {
        crate::sessionfade::modeset(state, &output);
    }
    if let Some(wait) = owed {
        state.arm_catch_up(&output, wait);
    }
    if zoom_dropped {
        state.sync_focus_reports();
        state.sync_grey_text();
    }
    if late_changed {
        request(state, &output, Ask::Glass);
    }
    if stepped.dropped {
        state.free_textures();
    }
    if state.magnifier.panning(&output)
        || stepped.fell
        || fade_next == crate::sessionfade::Next::Frame
    {
        schedule(state, &output);
    }
    if let Some(at) = state.water.next_step(&output) {
        schedule_step(state, &output, at);
    }
    let asked = (state.backend.as_ref())
        .and_then(|b| b.surfaces.get(&head))
        .is_none_or(|s| s.needs_redraw);
    if !flipping && !asked {
        state.glass.output_stopped(&output);
    }
    if failed {
        first_frame(state, head, First::Lost);
    }
    drivercache::drew(state);
    watch(state);
}

/// A frame for `output`, which copies `source` at another size (`mirror::elements`): no cursor
/// plane, no glass of its own and no presentation feedback, its bands black.
fn render_copy(
    state: &mut State,
    head: Head,
    output: &Output,
    source: &Output,
    started: std::time::Instant,
) {
    if let Some(s) = surface_mut(state, head) {
        s.needs_redraw = false;
        s.pointer_only = false;
        s.asked_at = None;
    }
    let (pointer, own) = crate::console::pointer::drawn_on(state, source, state.pointer_location());
    let (fade, _) = crate::sessionfade::element(state, output);
    let prompts = crate::wake::changes(state, output);
    let State {
        backend,
        scene,
        cursor,
        saver,
        cursors,
        config,
        glass,
        interaction,
        copy_frames,
        ..
    } = state;
    let cursor = crate::saverview::cursor(saver, own_cursor(own, cursor));
    let Some(b) = backend.as_mut() else {
        return;
    };
    let clear = crate::render::clear_color(&config.theme.colors);
    let wanted = crate::glass::wanted(config);
    glass.begin(
        source,
        config.glass,
        crate::glass::quality(interaction, &config.glass),
        glass_hold(None, Under::Anywhere),
    );
    glass.update_copy_backdrop(&mut b.renderer, scene, source, clear, wanted);
    let parts = Parts {
        scene,
        cursor,
        cursors,
        pointer,
        scanout: false,
    };
    let shown = (source, output);
    let mut elements = crate::mirror::elements(
        &mut b.renderer,
        copy_frames,
        parts,
        shown,
        (0, 0).into(),
        true,
    );
    if let Some(fade) = fade {
        elements.insert(0, OutputElement::Border(fade));
    }
    let Some(s) = b.surfaces.get_mut(&head) else {
        return;
    };
    s.scene_seen = scene.changes();
    let shared = Arc::clone(&s.compositor);
    let mut compositor = lock(&shared);
    let black = smithay::backend::renderer::Color32F::BLACK;
    let flags = frame_flags(shows_yuv(&mut b.renderer, &elements));
    let rendered = compositor.render_frame(&mut b.renderer, &elements, black, flags);
    let modeset = compositor.surface().commit_pending();
    let failed = rendered.is_err();
    let (drawn, empty) = match rendered {
        Ok(r) => (!r.is_empty, r.is_empty),
        Err(e) => {
            log::warn!("{}: render: {e:?}", output.name());
            (false, false)
        }
    };
    drop(compositor);
    drop(elements);
    let flight = InFlight {
        started,
        held: None,
        feedback: None,
        pointer: false,
        drew: Drew::Scene,
        prompts: Some(prompts),
    };
    let flipping = drawn && send_flip(s, modeset, flight);
    if !flipping {
        let ended = match empty {
            true => Ended::Empty(Drew::Scene),
            false => Ended::Lost(Drew::Scene),
        };
        finish(state, head, output, ended, None, started);
    }
    if flipping && modeset {
        crate::sessionfade::modeset(state, output);
    }
    if failed {
        first_frame(state, head, First::Lost);
    }
    drivercache::drew(state);
    watch(state);
}

/// Step what animates on `output` to the frame about to be drawn.
pub(crate) fn advance(state: &mut State, output: &Output) {
    state.window_anims_frame(output);
    state.switch_anim_frame(output);
    state.overview_fade_frame();
    state.flip_frame(output);
    state.switcher_frame();
    state.water_frame(output);
    crate::dim::frame(state);
    crate::bellflash::frame(state);
    crate::locatepointer::frame(state);
    crate::animclock::frame(state);
    crate::autohideview::frame(state, output);
    crate::snapbarview::frame(state, output);
    crate::greeterview::frame(state, output);
    crate::lockview::frame(state, output);
}

/// Apply the commits timed to show by the refresh this frame lands on.
fn release_timed(state: &mut State, head: Head, output: &Output) {
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    let interval = crate::framepace::interval(output.current_mode().map_or(0, |m| m.refresh));
    let now = std::time::Instant::now();
    let wait = crate::framepace::next_refresh(now, s.last_flip, interval) - now;
    let shows_at = state.now() + wait;
    crate::surfaceproto::before_frame(state, output, shows_at);
}

/// The cursor an output draws: the computer's own on a Console output in lock mode.
fn own_cursor(
    own: bool,
    seat: &smithay::input::pointer::CursorImageStatus,
) -> &smithay::input::pointer::CursorImageStatus {
    if own {
        &crate::console::pointer::CURSOR
    } else {
        seat
    }
}

/// A frame asked for by pointer motion alone (`Ask::Pointer`): when the last
/// frame put the pointer on its own plane, move the plane and queue that.
/// None when the frame must be drawn normally, else as `cursor_moved`.
pub(super) fn pointer_frame(
    state: &mut State,
    head: Head,
    output: &Output,
    started: std::time::Instant,
) -> Option<Option<Ended>> {
    let (pointer, own) = crate::console::pointer::drawn_on(state, output, state.pointer_location());
    let State {
        backend,
        scene,
        cursor,
        saver,
        cursors,
        magnifier,
        ..
    } = state;
    let cursor = crate::saverview::cursor(saver, own_cursor(own, cursor));
    let b = backend.as_mut()?;
    let quiet = b.quiet();
    let s = b.surfaces.get_mut(&head)?;
    if magnifier.zooms(output) || s.callback_timer.is_some() || s.scene_seen != scene.changes() {
        return None;
    }
    let drew = pointer_drew(s.captures_owed);
    let geo = reprisescene::output_rect(output)?;
    if !geo.to_f64().contains(pointer) {
        return (!s.pointer_shown).then_some(Some(Ended::Empty(drew)));
    }
    let parts = Parts {
        scene,
        cursor,
        cursors,
        pointer,
        scanout: false,
    };
    let elements =
        crate::render::pointer_elements(&mut b.renderer, parts, output, pointer - geo.loc.to_f64());
    let [element] = elements.as_slice() else {
        return None;
    };
    let mut compositor = lock(&s.compositor);
    let moved = compositor.reposition_cursor(element);
    let modeset = compositor.surface().commit_pending();
    drop(compositor);
    let kind = commit::Kind::Flip { modeset };
    let ready = quiet && s.track.idle();
    let mut here = None;
    let ended = cursor_moved(moved, drew, |drew| {
        let flight = InFlight {
            started,
            held: None,
            feedback: None,
            pointer: true,
            drew,
            prompts: None,
        };
        if !s.thread.main_commits(kind, ready) {
            return send_flip(s, modeset, flight);
        }
        here = Some(flip_here(s, kind, flight));
        true
    });
    if let Some(done) = here {
        committed(state, head, done);
    }
    ended
}

/// Commit a cursor-only flip on main (`commit::main_commits`), as the thread would; the caller
/// finishes it with `committed`. A slow one sends the output's cursor flips to its thread.
fn flip_here(s: &mut Surface, kind: commit::Kind, flight: InFlight) -> commit::Done<Out> {
    s.flight = Some(flight);
    let done = commit::commit_here(&mut s.track, &mut lock(&s.compositor), kind);
    let took = done.ended.saturating_duration_since(done.started);
    if s.thread.main_took(took) {
        log::warn!(
            "{}: a cursor flip on main took {} ms (a slow kernel or main preempted); its cursor flips go to the commit thread until the output is enabled again",
            s.output.name(),
            took.as_millis()
        );
    }
    done
}

/// How a pointer-only frame showing captures `drew` goes after its plane `moved`: None when it
/// must be drawn normally, Some(None) once `flip` queued it, else how it ended here.
pub(super) fn cursor_moved(
    moved: CursorMove,
    drew: Drew,
    flip: impl FnOnce(Drew) -> bool,
) -> Option<Option<Ended>> {
    match moved {
        CursorMove::Unavailable => None,
        CursorMove::Unchanged => Some(Some(Ended::Empty(drew))),
        CursorMove::Prepared => Some((!flip(drew)).then_some(Ended::Lost(drew))),
    }
}

/// What a pointer-only frame shows captures: the scene while they are owed it, else the pointer.
pub(super) fn pointer_drew(captures_owed: bool) -> Drew {
    match captures_owed {
        true => Drew::Scene,
        false => Drew::Pointer,
    }
}

/// Hand the frame `compositor` has ready to the output's commit thread; false when the thread
/// is gone. The frame finishes on its `Done` (`committed`).
fn send_flip(s: &mut Surface, modeset: bool, flight: InFlight) -> bool {
    if !send_job(s, commit::Kind::Flip { modeset }, Work::None) {
        return false;
    }
    s.flight = Some(flight);
    true
}

/// Hand `kind` to the output's commit thread; false when the thread is gone.
pub(super) fn send_job(s: &mut Surface, kind: commit::Kind, work: Work) -> bool {
    s.track.sent(kind, std::time::Instant::now());
    if !s.thread.send(commit::Job::Run(kind, work)) {
        log::error!("{}: the commit thread is gone", s.output.name());
        s.track.unsent();
        return false;
    }
    true
}

/// A disabled output's thread dropped its compositor and ended.
pub(super) fn retired(state: &mut State, head: Head) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    if let Some(h) = b.retiring.remove(&head) {
        let _ = h.join();
        log::debug!(
            "{:?}: its commit thread dropped the compositor and ended",
            head.crtc
        );
    }
    on_quiet(state);
    render_waiting(state);
}

/// The commit thread, or main itself (`flip_here`), finished `done` on `head`.
pub(super) fn committed(state: &mut State, head: Head, done: commit::Done<Out>) {
    let overlay = state.config.debug.overlay;
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    let waited = s.track.waited(done.ended);
    if s.track.stalled()
        && let Some(w) = waited
    {
        let kind = done.kind;
        log::warn!(
            "{}: {kind:?} returned after {:.1} s",
            s.output.name(),
            w.as_secs_f64()
        );
    }
    if let commit::Phase::Busy { since, .. } = s.track.phase() {
        let t = commit::Times {
            to_thread: done.started.saturating_duration_since(since),
            ioctl: done.ended.saturating_duration_since(done.started),
            to_main: done.ended.elapsed(),
        };
        if overlay {
            s.stats.committed(t.to_thread + t.to_main, t.ioctl);
        }
        if log::log_enabled!(log::Level::Debug) {
            match done.on_main {
                true => s.main_commit_times.push(t),
                false => s.commit_times.push(t),
            }
        }
    }
    let ok = done.result.is_ok();
    let name = s.output.name();
    match (&done.result, done.kind) {
        (Err(e), commit::Kind::Flip { modeset: true }) => log::warn!("{name}: modeset: {e}"),
        (Err(e), commit::Kind::Flip { .. }) => log::warn!("{name}: queue frame: {e}"),
        (Err(e), commit::Kind::Clear) => log::warn!("{name}: power off: {e}"),
        (Err(e), commit::Kind::Gamma) => log::warn!("{name}: set gamma: {e}"),
        (Err(e), commit::Kind::Retrain) => log::warn!("{name}: link retrain: {e}"),
        (Err(e), commit::Kind::Reset) => log::warn!("{name}: device reset: {e}"),
        (Ok(_), commit::Kind::Retrain) => log::info!("{name}: link retrained"),
        (Ok(out), commit::Kind::Gamma) => {
            log::debug!("{name}: gamma set");
            if let Some((lut, blob)) = out.gamma.clone() {
                s.hw.lut = Some(lut);
                if let Some(Gamma::Lut { blob: b, .. }) = s.hw.gamma.as_mut() {
                    *b = blob;
                }
            }
        }
        (Ok(_), _) => {}
    }
    let gamma_failed = !ok && done.kind == commit::Kind::Gamma;
    let after = s.track.done(ok, std::time::Instant::now());
    if let Some(wait) = after.backoff {
        log::warn!(
            "{name}: the next modeset waits {} s (failed or slow)",
            wait.as_secs()
        );
    }
    let flipped_frame = matches!(done.kind, commit::Kind::Flip { .. });
    let mut flight = s.flight.take().filter(|_| flipped_frame);
    let feedback = flight.as_mut().and_then(|f| f.feedback.take());
    if ok && flipped_frame {
        s.hw.unlit = false;
        s.presenting = feedback;
    } else if let Some(mut f) = feedback {
        f.discarded();
    }
    let output = s.output.clone();
    if ok && done.kind == commit::Kind::Clear {
        free_buffers(state, head);
    }
    if after.off {
        power_off(state, head);
    }
    if let Some(f) = flight {
        if ok && let Some(s) = surface_mut(state, head) {
            count_frame(s, overlay, f.started, f.pointer);
        }
        if ok && let Some(changes) = f.prompts {
            crate::wake::queued(state, &output, changes);
        }
        let ended = match ok {
            true => Ended::Shown(f.drew),
            false => Ended::Lost(f.drew),
        };
        finish(state, head, &output, ended, f.held, f.started);
    }
    if gamma_failed {
        crate::nightlight::gamma_failed(state, &output);
    }
    if ok && done.kind == commit::Kind::Retrain {
        crate::sessionfade::modeset(state, &output);
    }
    if !ok && flipped_frame {
        first_frame(state, head, First::Lost);
    }
    match after.vblank {
        Some(flip) => flipped(state, head, flip),
        None => {
            flush_gamma(state, head);
            retrain_link(state, head);
            queue_render(state, head);
        }
    }
    on_quiet(state);
    if done.kind.blocking() || waited.is_some_and(|w| w > commit::STALL) {
        render_waiting(state);
    }
    watch(state);
}

/// Let go of the swapchain of `head`, whose CRTC was just cleared, and of its wallpaper's fluid: the
/// next frame after a power on allocates again and draws whole.
fn free_buffers(state: &mut State, head: Head) {
    let Some(s) = state.backend.as_ref().and_then(|b| b.surfaces.get(&head)) else {
        return;
    };
    lock(&s.compositor).reset_buffers();
    state.water.powered_off(&s.output);
    state.free_textures();
}

/// Render every output that asked for a frame while something held them all.
pub(super) fn render_waiting(state: &mut State) {
    let waiting: Vec<Head> = state
        .backend
        .iter()
        .flat_map(|b| &b.surfaces)
        .filter(|(_, s)| s.needs_redraw)
        .map(|(c, _)| *c)
        .collect();
    for c in waiting {
        queue_render(state, c);
    }
}

/// Where a frame's asks changed what lies under glass (`asked`): water that `stepped` this frame
/// changed it anywhere, whatever asked.
pub(super) fn glass_under(asked: Under, stepped: bool) -> Under {
    match stepped {
        true => Under::Anywhere,
        false => asked,
    }
}

/// What a frame `hold`ing for a wait keeps of the last blur, what lies under glass having changed
/// at `under`.
pub(super) fn glass_hold(hold: Option<Duration>, under: Under) -> Hold {
    match hold {
        None => Hold::No,
        Some(_) => Hold::Keep(under),
    }
}

/// After a frame on `head` that `ended` so, with its glass `held` for a wait: pace the next
/// render, send the frame callbacks and tell the captures.
fn finish(
    state: &mut State,
    head: Head,
    output: &Output,
    ended: Ended,
    held: Option<Duration>,
    started: std::time::Instant,
) {
    let drawn = matches!(ended, Ended::Shown(_));
    let empty = matches!(ended, Ended::Empty(_));
    if let Some(s) = surface_mut(state, head) {
        let interval = crate::framepace::interval(output.current_mode().map_or(0, |m| m.refresh));
        s.pace.not_before = crate::framepace::next_render(drawn, s.needs_redraw, started, interval);
    }
    if let Some(wait) = held {
        state.arm_reblur(output, wait);
    }
    crate::sessionlock::rendered(state, output, drawn, empty);
    crate::wake::rendered(state, output, drawn, empty);
    crate::sessionfade::rendered(state, output, empty);
    crate::power::rendered(state, output, drawn, empty);
    if drawn {
        crate::shaders::rendered(state);
    }
    callbacks_after_a_frame(state, head, drawn);
    let owed = surface_mut(state, head).is_some_and(|s| s.captures_owed);
    let owed = crate::capture::frame_ended(state, output, owed, ended);
    if let Some(s) = surface_mut(state, head) {
        s.captures_owed = owed;
    }
}

/// What captures may find new in a frame: only the pointer when only it asked, they have seen the
/// scene as it is (`scene_kept`) and the water kept still.
pub(super) fn capture_drew(pointer_only: bool, scene_kept: bool, water: &Stepped) -> Drew {
    match pointer_only && scene_kept && !water.moved && !water.fell {
        true => Drew::Pointer,
        false => Drew::Scene,
    }
}

fn held_back(state: &mut State, head: Head) -> bool {
    let Some(s) = state
        .backend
        .as_mut()
        .and_then(|b| b.surfaces.get_mut(&head))
    else {
        return false;
    };
    let retry = s
        .track
        .retry_at()
        .filter(|_| lock(&s.compositor).surface().commit_pending());
    let not_before = s.pace.not_before.max(retry);
    let Some(wait) = crate::framepace::render_wait(not_before, std::time::Instant::now()) else {
        s.pace.not_before = None;
        return false;
    };
    if s.render_timer.is_some() {
        return true;
    }
    let token = state
        .handle
        .insert_source(Timer::from_duration(wait), move |_, _, state| {
            if let Some(s) = surface_mut(state, head) {
                s.render_timer = None;
            }
            render(state, head);
            TimeoutAction::Drop
        });
    match token {
        Ok(t) => {
            s.render_timer = Some(t);
            true
        }
        Err(e) => {
            log::warn!("render timer: {}", e.error);
            false
        }
    }
}

/// How often a head away from its session answers its clients' frame callbacks.
pub(super) const INACTIVE_CALLBACK: Duration = Duration::from_secs(1);

/// Whether a head renders now, later, or not before its session comes back (`Away`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Due {
    Now,
    Wait,
    Away,
}

/// A head `ready` (its frame and every commit done, no device return pending) renders while the
/// session is `active`; an `Away` head answers its clients on the callback timer instead.
pub(super) fn due_now(gone: bool, off: bool, active: bool, ready: bool) -> Due {
    if gone || off {
        Due::Wait
    } else if !active {
        Due::Away
    } else if ready {
        Due::Now
    } else {
        Due::Wait
    }
}

/// The pace of a head's frame callbacks, its refresh being `refresh` mHz.
pub(super) fn callback_interval(refresh: i32, active: bool) -> Duration {
    if active {
        crate::framepace::interval(refresh)
    } else {
        INACTIVE_CALLBACK
    }
}

fn due(state: &State, head: Head) -> Option<(Due, Output)> {
    let b = state.backend.as_ref()?;
    let s = b.surfaces.get(&head)?;
    let device = b.devices.of(head)?;
    let ready = s.track.idle() && b.quiet() && !device.back.pending();
    let due = due_now(device.dead, s.hw.off, b.session.is_active(), ready);
    Some((due, s.output.clone()))
}

fn count_frame(s: &mut Surface, overlay: bool, started: std::time::Instant, cursor_only: bool) {
    if overlay {
        s.stats.rendered(started.elapsed());
    }
    if !log::log_enabled!(log::Level::Debug) {
        return;
    }
    let now = std::time::Instant::now();
    let from = *s.counted_from.get_or_insert(now);
    s.frames += 1;
    s.cursor_frames += u32::from(cursor_only);
    if s.frames == 120 {
        let secs = now.duration_since(from).as_secs_f64().max(1e-3);
        let t = commit::tail(&s.commit_times);
        let m = commit::tail(&s.main_commit_times);
        log::debug!(
            "{}: 120 frames in {secs:.2} s ({:.1}/s), {} held the glass's blur, {} cursor-only; {} commits on the thread, p99 {} us to the thread, {} us in the kernel, {} us back; {} cursor flips on main, p99 {} us in the kernel",
            s.output.name(),
            119.0 / secs,
            s.held,
            s.cursor_frames,
            s.commit_times.len(),
            t.to_thread.as_micros(),
            t.ioctl.as_micros(),
            t.to_main.as_micros(),
            s.main_commit_times.len(),
            m.ioctl.as_micros()
        );
        s.commit_times.clear();
        s.main_commit_times.clear();
        s.frames = 0;
        s.held = 0;
        s.cursor_frames = 0;
        s.counted_from = None;
    }
}

fn count_damage(
    s: &mut Surface,
    damage: &DamageSnapshot<i32, smithay::utils::Buffer>,
    output: &Output,
) {
    let commit = damage.current_commit();
    if s.damage_seen.replace(commit) == Some(commit) {
        s.stats.damage(0, 0);
        return;
    }
    match damage.raw().next() {
        Some(rects) => {
            let (mut n, mut area) = (0, 0u64);
            for r in rects {
                n += 1;
                area += (r.size.w.max(0) as u64) * (r.size.h.max(0) as u64);
            }
            s.stats.damage(n, area);
        }
        None => {
            let full = output
                .current_mode()
                .map_or(0, |m| (m.size.w.max(0) as u64) * (m.size.h.max(0) as u64));
            s.stats.damage(1, full);
        }
    }
}

pub fn take_stats(state: &mut State, output: &Output) -> Option<crate::debugview::FrameStats> {
    let head = match screen_of(output)? {
        Screen::Monitor(head) => head,
        Screen::Virtual => return None,
    };
    let s = surface_mut(state, head)?;
    Some(s.stats.take())
}

pub(super) fn callbacks_after_a_frame(state: &mut State, head: Head, shown: bool) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let active = b.session.is_active();
    let Some(s) = b.surfaces.get_mut(&head) else {
        return;
    };
    let refresh = s.output.current_mode().map_or(0, |m| m.refresh);
    let interval = callback_interval(refresh, active);
    let wait = match s.pace.done(shown, std::time::Instant::now(), interval) {
        Done::Now if shown => {
            s.callback_timer = None;
            callbacks_done(state, head);
            return;
        }
        Done::Now => Duration::ZERO,
        Done::After(wait) => wait,
    };
    if s.callback_timer.is_some() {
        return;
    }
    let fires = std::time::Instant::now() + wait;
    let token = state
        .handle
        .insert_source(Timer::from_deadline(fires), move |_, _, state| {
            let Some(b) = state.backend.as_mut() else {
                return TimeoutAction::Drop;
            };
            let active = b.session.is_active();
            let held = b.held(head, std::time::Instant::now());
            let Some(s) = b.surfaces.get_mut(&head) else {
                return TimeoutAction::Drop;
            };
            if s.callback_timer != Some(fires) {
                return TimeoutAction::Drop;
            }
            s.callback_timer = None;
            if waits_for_frame(s.needs_redraw || s.idle_scheduled, s.hw.off, held, active) {
                return TimeoutAction::Drop;
            }
            callbacks_done(state, head);
            TimeoutAction::Drop
        });
    match token {
        Ok(_) => s.callback_timer = Some(fires),
        Err(e) => log::warn!("frame callback timer: {}", e.error),
    }
}

/// A commit since asked for a frame: its callback waits for that frame, or the client would
/// draw again before the screen showed its last. An output off, held or away from its session
/// shows no frame, so its callbacks go out on the timer.
pub(super) fn waits_for_frame(asked: bool, off: bool, held: bool, active: bool) -> bool {
    asked && !off && !held && active
}

pub fn answer_frames(state: &mut State) {
    crate::virtualout::answer_frames(state);
    let Some(b) = state.backend.as_ref() else {
        return;
    };
    let idle: Vec<Head> = b
        .surfaces
        .iter()
        .filter(|(_, s)| !s.needs_redraw && !s.idle_scheduled && !s.hw.off)
        .map(|(c, _)| *c)
        .collect();
    for head in idle {
        callbacks_after_a_frame(state, head, false);
    }
}

fn callbacks_done(state: &mut State, head: Head) {
    let Some(s) = surface_mut(state, head) else {
        return;
    };
    s.pace.last_done = Some(std::time::Instant::now());
    let output = s.output.clone();
    let off = s.hw.off;
    let pass = state.scene.surface_pass(&output);
    if !off
        && let Some(b) = state.backend.as_mut()
        && b.session.is_active()
    {
        (b.shm_textures).upload_shown(&mut b.renderer, |s| pass.draws(s));
    }
    send_pass_callbacks(state, &output, &pass);
}

pub(crate) fn send_frame_callbacks(state: &mut State, output: &Output) {
    let pass = state.scene.surface_pass(output);
    send_pass_callbacks(state, output, &pass);
}

fn send_pass_callbacks(state: &mut State, output: &Output, pass: &SurfacePass) {
    let now = state.now();
    (state.scene).send_frames(pass, now, Some(Duration::from_secs(1)));
    crate::surfaceproto::frame_done(state, output);
    if let smithay::input::pointer::CursorImageStatus::Surface(s) = &state.cursor {
        let at = state.pointer_location();
        if state.output_at(at.x, at.y).as_ref() == Some(output) {
            let scale = output.current_scale().integer_scale();
            // The pointer is drawn upright in layout space, so its buffer is best left unturned.
            smithay::wayland::compositor::with_states(s, |d| {
                smithay::wayland::compositor::send_surface_state(
                    s,
                    d,
                    scale,
                    smithay::utils::Transform::Normal,
                )
            });
        }
        smithay::desktop::utils::send_frames_surface_tree(
            s,
            output,
            now,
            Some(Duration::ZERO),
            |_, _| Some(output.clone()),
        );
    }
}
