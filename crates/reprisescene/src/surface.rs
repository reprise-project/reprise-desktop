//! After an output renders: output enter/leave, primary output, preferred scale, frame callbacks,
//! presentation and dma-buf feedback for client surfaces, via Smithay's surface-tree helpers.

use std::time::Duration;

use smithay::{
    backend::renderer::{
        Renderer,
        element::{RenderElementState, RenderElementStates, utils::select_dmabuf_feedback},
    },
    desktop::utils::{
        OutputPresentationFeedback, output_update, send_dmabuf_feedback_surface_tree,
        send_frames_surface_tree, surface_presentation_feedback_flags_from_states,
        take_presentation_feedback_surface_tree, update_surface_primary_scanout_output,
        with_surfaces_surface_tree,
    },
    output::{Output, Scale},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Rectangle},
    wayland::{
        compositor::send_surface_state, dmabuf::DmabufFeedback,
        fractional_scale::with_fractional_scale,
    },
};

use crate::{
    Scene,
    grid::tree_box,
    node::{Content, NodeId, SurfaceNode},
    query::output_rect,
};

pub(crate) fn leave_all(s: &SurfaceNode) {
    for o in s.entered.iter().filter_map(|w| w.upgrade()) {
        leave(&o, &s.surface);
    }
}

fn leave(output: &Output, surface: &WlSurface) {
    output_update(output, None, surface);
    // The tree of a destroyed surface no longer holds the surface itself.
    output.leave(surface);
}

pub(crate) fn leave_output<R: Renderer, D>(scene: &mut Scene<R, D>, output: &Output) {
    for (id, surface) in scene.surface_nodes() {
        leave(output, &surface);
        if let Some(Content::Surface(s)) = scene.node_untracked(id).map(|n| &mut n.content) {
            s.entered.retain(|w| w != output);
        }
    }
}

/// Smithay's primary-scanout compare, keeping the scene's own choice (largest overlap, ties to the
/// first-added output) once an element was presented on it.
fn prefer(
    primary: Option<&Output>,
) -> impl for<'a> Fn(
    &'a Output,
    &'a RenderElementState,
    &'a Output,
    &'a RenderElementState,
) -> &'a Output
+ '_ {
    move |current, _, next, _| if primary == Some(next) { next } else { current }
}

/// The client surfaces one frame of an output serves ([`Scene::surface_pass`]).
pub struct SurfacePass {
    output: Output,
    surfaces: Vec<PassSurface>,
}

struct PassSurface {
    id: NodeId,
    surface: WlSurface,
    /// The part of the output it covers, from its own top-left.
    overlap: Option<Rectangle<i32, Logical>>,
    /// It meets the output and is neither hidden nor covered there: the frame draws it.
    drawn: bool,
    primary: Option<Output>,
    /// The scale it is asked to draw at: the highest among the outputs it lies on.
    scale: Option<Scale>,
}

impl SurfacePass {
    /// The surfaces the frame draws, which take its frame callbacks and presentation feedback.
    fn shown(&self) -> impl Iterator<Item = &PassSurface> {
        self.surfaces.iter().filter(|p| p.drawn)
    }

    /// Whether the frame draws the tree under `root`.
    pub fn draws(&self, root: &WlSurface) -> bool {
        self.shown().any(|p| p.surface == *root)
    }
}

impl<R: Renderer, D> Scene<R, D> {
    pub(crate) fn surface_nodes(&self) -> Vec<(NodeId, WlSurface)> {
        self.live()
            .filter_map(|(id, n)| match &n.content {
                Content::Surface(s) => Some((id, s.surface.clone())),
                _ => None,
            })
            .collect()
    }

    /// The outputs a commit of `surface` can change: those drawing its nodes now
    /// ([`Scene::outputs_of`]) and those that showed it in their last frame, less any it is now
    /// hidden on or covered on (lying wholly under opaque leaves). `None` when no node shows it.
    pub fn outputs_showing(&self, surface: &WlSurface) -> Option<Vec<Output>> {
        self.outputs_damaged(surface, None).map(|(out, _)| out)
    }

    /// [`Scene::outputs_showing`] for a commit that changed only the pixels under `damage`, from
    /// the surface's origin: an output that draws the surface only where glass reads it from under
    /// opaque leaves, and away from `damage`, is left out. The flag: an output was left out so.
    pub fn outputs_damaged(
        &self,
        surface: &WlSurface,
        damage: Option<&[Rectangle<i32, Logical>]>,
    ) -> Option<(Vec<Output>, bool)> {
        let mut found = false;
        let mut missed = false;
        let mut out: Vec<Output> = Vec::new();
        let covered = self.covered_after(Some(surface));
        for (id, n) in self.live() {
            let Content::Surface(s) = &n.content else {
                continue;
            };
            if s.surface != *surface {
                continue;
            }
            found = true;
            let at = self.coords(id).map(|(at, _)| at);
            let entered =
                (s.entered.iter().filter_map(|w| w.upgrade())).filter(|o| !self.hidden_on(id, o));
            for o in self.outputs_of(id).into_iter().chain(entered) {
                if out.contains(&o) {
                    continue;
                }
                match (covered.read_at(id, &o), damage.zip(at)) {
                    (None, _) => out.push(o),
                    (Some([]), _) => {}
                    (Some(read), Some((damage, at))) => {
                        let hit = |d: &Rectangle<i32, Logical>| {
                            let d = Rectangle::new(d.loc + at, d.size);
                            read.iter().any(|r| r.overlaps(d))
                        };
                        match damage.iter().any(hit) {
                            true => out.push(o),
                            false => missed = true,
                        }
                    }
                    (Some(_), None) => out.push(o),
                }
            }
        }
        found.then_some((out, missed))
    }

    /// `surface`'s primary output as [`Scene::surface_pass`] picks it; `None` when no output
    /// shows it.
    pub fn surface_primary_output(&self, surface: &WlSurface) -> Option<Output> {
        self.live().find_map(|(id, n)| {
            let Content::Surface(s) = &n.content else {
                return None;
            };
            if s.surface != *surface {
                return None;
            }
            let (pos, _) = self.coords(id).filter(|(_, visible)| *visible)?;
            let extents = tree_box(&s.surface, pos);
            (!extents.is_empty())
                .then(|| self.primary_in(id, extents, &self.covered()))
                .flatten()
        })
    }

    /// The box around everything the nodes showing `surface` show; `None` when none is shown.
    pub fn surface_extents(&self, surface: &WlSurface) -> Option<Rectangle<i32, Logical>> {
        (self.live())
            .filter(|(_, n)| matches!(&n.content, Content::Surface(s) if s.surface == *surface))
            .filter_map(|(id, _)| self.extents(id))
            .reduce(|a, b| a.merge(b))
    }

    /// The client surfaces a frame of `output` serves, worked out once for
    /// [`Scene::update_surfaces`], [`Scene::take_presentation_feedback`] and
    /// [`Scene::send_frames`]. A surface away from the output that never entered it is left out.
    pub fn surface_pass(&self, output: &Output) -> SurfacePass {
        let area = output_rect(output);
        let covered = self.covered();
        let mut surfaces = Vec::new();
        for (id, n) in self.live() {
            let Content::Surface(s) = &n.content else {
                continue;
            };
            let Some((pos, visible)) = self.coords(id) else {
                continue;
            };
            let extents = visible
                .then(|| tree_box(&s.surface, pos))
                .filter(|e| !e.is_empty());
            let overlap = area.zip(extents).and_then(|(a, e)| a.intersection(e));
            if overlap.is_none() && !s.entered.iter().any(|w| w == output) {
                continue;
            }
            surfaces.push(PassSurface {
                id,
                surface: s.surface.clone(),
                drawn: overlap.is_some() && !self.hidden_on(id, output) && !covered.on(id, output),
                overlap: overlap.map(|mut r| {
                    r.loc -= pos;
                    r
                }),
                primary: extents.and_then(|e| self.primary_in(id, e, &covered)),
                scale: extents.and_then(|e| self.scale_in(e)),
            });
        }
        SurfacePass {
            output: output.clone(),
            surfaces,
        }
    }

    pub fn update_surfaces(&mut self, pass: &SurfacePass, states: &RenderElementStates) {
        let output = &pass.output;
        for p in &pass.surfaces {
            output_update(output, p.overlap, &p.surface);
            with_surfaces_surface_tree(&p.surface, |s, data| {
                update_surface_primary_scanout_output(
                    s,
                    output,
                    data,
                    None,
                    states,
                    prefer(p.primary.as_ref()),
                );
                if p.primary.as_ref() == Some(output) {
                    let scale = p.scale.unwrap_or_else(|| output.current_scale());
                    with_fractional_scale(data, |f| {
                        f.set_preferred_scale(scale.fractional_scale())
                    });
                    send_surface_state(s, data, scale.integer_scale(), output.current_transform());
                }
            });
            if let Some(Content::Surface(s)) = self.node_untracked(p.id).map(|n| &mut n.content) {
                s.entered.retain(|w| w.is_alive() && w != output);
                if p.overlap.is_some() {
                    s.entered.push(output.downgrade());
                }
            }
        }
    }

    pub fn send_frames(&self, pass: &SurfacePass, time: Duration, throttle: Option<Duration>) {
        let output = &pass.output;
        for p in pass.shown() {
            send_frames_surface_tree(&p.surface, output, time, throttle, |_, _| p.primary.clone());
        }
    }

    /// Sends each surface whose primary output this is its `scanout` feedback when the frame put
    /// it on a plane or could not for its buffer, else `default`. A surface already told it
    /// hears nothing.
    pub fn send_dmabuf_feedback<'a>(
        &self,
        pass: &SurfacePass,
        states: &RenderElementStates,
        default: &'a DmabufFeedback,
        scanout: impl Fn(&WlSurface) -> &'a DmabufFeedback,
    ) {
        for p in &pass.surfaces {
            send_dmabuf_feedback_surface_tree(
                &p.surface,
                &pass.output,
                |_, _| p.primary.clone(),
                |s, _| select_dmabuf_feedback(s, states, default, scanout(s)),
            );
        }
    }

    pub fn take_presentation_feedback(
        &self,
        pass: &SurfacePass,
        states: &RenderElementStates,
    ) -> OutputPresentationFeedback {
        let mut feedback = OutputPresentationFeedback::new(&pass.output);
        for p in pass.shown() {
            take_presentation_feedback_surface_tree(
                &p.surface,
                &mut feedback,
                |_, _| p.primary.clone(),
                |s, _| surface_presentation_feedback_flags_from_states(s, None, states),
            );
        }
        feedback
    }
}
