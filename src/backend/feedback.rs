//! Per-surface dma-buf feedback. Each output keeps a scanout feedback: a tranche of the formats
//! its planes scan, marked for its display device, ahead of the render device's tranche. After a
//! frame, a surface the display put on a plane, or tried to and could not for its format or the
//! test commit, gets that feedback; every other surface gets the default one. Smithay sends a
//! surface its feedback only when the selection differs from the last one sent.
//!
//! The overlay planes' formats join the tranche only with `[display] overlay_planes`: without
//! it no window is offered to an overlay, so only a full-output buffer reaches a plane, the
//! primary one, and an overlay-only format would keep it composited. An output whose swapchain
//! fell back to implicit modifiers offers no tranche: the planes' explicit modifiers left it
//! without a working primary plane.

use smithay::{
    backend::{
        allocator::format::FormatSet,
        drm::{DrmNode, DrmSurface},
        renderer::{ImportDma, gles::GlesRenderer},
    },
    reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags,
    wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder},
};

/// An output's scanout feedback and the `[display] overlay_planes` it was built for. It lives
/// in the output's `Surface`, so it goes with the output; its planes belong to the CRTC, which a
/// mode change keeps.
pub(super) struct PlaneFeedback {
    overlay_planes: bool,
    /// None when there is nothing to offer or the build failed: every surface gets the default.
    feedback: Option<DmabufFeedback>,
}

/// The scanout feedback in `slot`, built again by `build` when there is none or it was built
/// for the other `overlay_planes`. A failed build is tried again only on the next switch. A
/// rebuild equal to the old feedback keeps the old one, which Smithay compares by pointer.
pub(super) fn current(
    slot: &mut Option<PlaneFeedback>,
    overlay_planes: bool,
    build: impl FnOnce() -> Option<DmabufFeedback>,
) -> Option<&DmabufFeedback> {
    if slot
        .as_ref()
        .is_none_or(|p| p.overlay_planes != overlay_planes)
    {
        let old = slot.take().and_then(|p| p.feedback);
        let feedback = match (build(), old) {
            (Some(new), Some(old)) if new == old => Some(old),
            (new, _) => new,
        };
        *slot = Some(PlaneFeedback {
            overlay_planes,
            feedback,
        });
    }
    slot.as_ref().and_then(|p| p.feedback.as_ref())
}

/// The formats a scanout tranche offers: the primary plane's, plus the overlays' with
/// `overlay_planes`, that the renderer also imports (the fallback when a test commit fails) and
/// that `reprisescene::plane_format` lets onto a plane; none with `implicit` modifiers.
pub(super) fn scanout_formats<'a>(
    primary: &FormatSet,
    overlays: impl IntoIterator<Item = &'a FormatSet>,
    overlay_planes: bool,
    implicit: bool,
    render: &FormatSet,
) -> FormatSet {
    if implicit {
        return FormatSet::default();
    }
    let overlays = (overlays.into_iter())
        .filter(|_| overlay_planes)
        .flat_map(|s| s.iter());
    (primary.iter().chain(overlays))
        .filter(|f| render.contains(f) && reprisescene::plane_format(f.code))
        .copied()
        .collect()
}

/// A feedback whose first tranche is `scanout` on the display device `kms`, followed by the
/// default feedback's tranche of `render` on the render device `main`; None for no `scanout`.
pub(super) fn scanout_feedback(
    main: libc::dev_t,
    render: &FormatSet,
    kms: libc::dev_t,
    scanout: &FormatSet,
) -> std::io::Result<Option<DmabufFeedback>> {
    if scanout.iter().next().is_none() {
        return Ok(None);
    }
    DmabufFeedbackBuilder::new(main, render.iter().copied())
        .add_preference_tranche(kms, TrancheFlags::Scanout, scanout.iter().copied(), 4..=6)
        .build()
        .map(Some)
}

/// The scanout feedback for `surface`'s planes, rendered on `main`; None when it offers
/// nothing, and logged when the display device or the format table cannot be had.
pub(super) fn for_surface(
    renderer: &GlesRenderer,
    main: DrmNode,
    surface: &DrmSurface,
    overlay_planes: bool,
    implicit: bool,
    name: &str,
) -> Option<DmabufFeedback> {
    let render = renderer.dmabuf_formats();
    let overlays = surface.planes().overlay.iter().map(|p| &p.formats);
    let scanout = scanout_formats(
        &surface.plane_info().formats,
        overlays,
        overlay_planes,
        implicit,
        &render,
    );
    let built = (surface.device_fd().dev_id())
        .map_err(std::io::Error::from)
        .and_then(|kms| scanout_feedback(main.dev_id(), &render, kms, &scanout));
    match built {
        Ok(None) => None,
        Ok(Some(f)) => {
            log::info!(
                "{name}: scanout dma-buf feedback offers {} formats (overlay planes {overlay_planes})",
                scanout.iter().count()
            );
            Some(f)
        }
        Err(e) => {
            log::warn!("{name}: no scanout dma-buf feedback: {e}");
            None
        }
    }
}
