//! Per-surface dma-buf feedback. Each output keeps a scanout feedback per plane kind: a tranche
//! of the formats its primary plane, or its overlay planes, scan, marked for its display device,
//! ahead of the render device's tranche. After a frame, a surface the display put on a plane, or
//! tried to and could not for its format or the test commit, gets the feedback of the plane kind
//! that can take it; every other surface gets the default one. Smithay sends a surface its
//! feedback only when the selection differs from the last one sent, so a surface is sent again
//! only when it moves between the kinds, and not even then where both offer the same formats.
//!
//! Smithay offers the primary plane only the bottom-most element, when it covers the output and
//! is opaque or the clear colour is black. A surface covering the output, or the one the primary
//! scans already, stands in for that and gets the primary's formats; any other the overlays'.
//! The overlays' feedback exists only with `[display] overlay_planes`: without it no window is
//! offered to an overlay. An output whose swapchain fell back to implicit modifiers offers no
//! tranche: the planes' explicit modifiers left it without a working primary plane.

use smithay::{
    backend::{
        allocator::{Format, Fourcc, format::FormatSet},
        drm::{DrmNode, DrmSurface},
        renderer::{
            ImportDma,
            element::{Element, Id},
            gles::GlesRenderer,
        },
    },
    reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags,
    utils::{Physical, Rectangle, Scale},
    wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder},
};

/// An output's scanout feedbacks and the `[display] overlay_planes` they were built for. They
/// live in the output's `Surface`, so they go with the output; its planes belong to the CRTC,
/// which a mode change keeps.
pub(super) struct PlaneFeedback {
    overlay_planes: bool,
    feedback: Scanout,
}

/// A scanout feedback per plane kind; None where there is nothing to offer or the build failed,
/// and the surface gets the default. Value-equal kinds share one feedback.
#[derive(Default)]
pub(super) struct Scanout {
    primary: Option<DmabufFeedback>,
    overlay: Option<DmabufFeedback>,
}

impl Scanout {
    pub(super) fn new(primary: Option<DmabufFeedback>, overlay: Option<DmabufFeedback>) -> Self {
        let overlay = match overlay {
            Some(o) if primary.as_ref() == Some(&o) => primary.clone(),
            o => o,
        };
        Scanout { primary, overlay }
    }

    /// The feedback for a surface the primary plane can take, or for one only an overlay can.
    pub(super) fn pick(&self, primary: bool) -> Option<&DmabufFeedback> {
        match primary {
            true => self.primary.as_ref(),
            false => self.overlay.as_ref(),
        }
    }
}

/// The scanout feedbacks in `slot`, built again by `build` when there are none or they were
/// built for the other `overlay_planes`. A failed build is tried again only on the next switch.
/// A rebuilt feedback equal to the old one keeps the old one, which Smithay compares by pointer.
pub(super) fn current(
    slot: &mut Option<PlaneFeedback>,
    overlay_planes: bool,
    build: impl FnOnce() -> Scanout,
) -> &Scanout {
    if slot
        .as_ref()
        .is_none_or(|p| p.overlay_planes != overlay_planes)
    {
        let old = slot.take().map(|p| p.feedback).unwrap_or_default();
        let new = build();
        let keep = |new: Option<DmabufFeedback>, old: Option<DmabufFeedback>| match (new, old) {
            (Some(new), Some(old)) if new == old => Some(old),
            (new, _) => new,
        };
        let feedback = Scanout::new(
            keep(new.primary, old.primary),
            keep(new.overlay, old.overlay),
        );
        *slot = Some(PlaneFeedback {
            overlay_planes,
            feedback,
        });
    }
    &slot.as_ref().expect("filled above").feedback
}

/// The ids of the `elements` treated as the primary plane's: the one it scans, `scanned`, and
/// any covering `output` (physical, output-local), the common case of Smithay's primary rule.
pub(super) fn on_primary<E: Element>(
    elements: &[E],
    scanned: Option<&Id>,
    scale: Scale<f64>,
    output: Rectangle<i32, Physical>,
) -> Vec<Id> {
    let covering = (elements.iter())
        .filter(|e| e.geometry(scale).contains_rect(output))
        .map(|e| e.id());
    scanned.into_iter().chain(covering).cloned().collect()
}

/// The formats the primary plane's and the overlays' scanout tranches offer: each kind's
/// that the renderer also imports (the fallback when a test commit fails) and
/// `reprisescene::plane_format` lets onto a plane; the overlays' only with `overlay_planes`,
/// and none with `implicit` modifiers.
pub(super) fn plane_formats<'a>(
    primary: &FormatSet,
    overlays: impl IntoIterator<Item = &'a FormatSet>,
    overlay_planes: bool,
    implicit: bool,
    render: &FormatSet,
) -> (FormatSet, FormatSet) {
    let scannable =
        |f: &&Format| !implicit && render.contains(f) && reprisescene::plane_format(f.code);
    let overlay = (overlays.into_iter().filter(|_| overlay_planes))
        .flat_map(|s| s.iter())
        .filter(scannable);
    (
        primary.iter().filter(scannable).copied().collect(),
        overlay.copied().collect(),
    )
}

/// The formats clients may render in, in the order they are told them.
pub(super) fn render_formats(renderer: &GlesRenderer) -> FormatSet {
    eight_bit_first(&renderer.dmabuf_formats())
}

/// `formats` with the 8-bit RGB ones ahead of the rest, else in their order. Mesa's Vulkan lists a
/// surface's formats in this order and simple programs take the first: the drivers begin with
/// 16-bit float, twice the memory.
pub(super) fn eight_bit_first(formats: &FormatSet) -> FormatSet {
    let eight_bit = |f: &Format| {
        matches!(
            f.code,
            Fourcc::Argb8888 | Fourcc::Xrgb8888 | Fourcc::Abgr8888 | Fourcc::Xbgr8888
        )
    };
    let (first, rest): (Vec<_>, Vec<_>) = formats.iter().copied().partition(eight_bit);
    first.into_iter().chain(rest).collect()
}

/// The scanout feedbacks for the `primary` and `overlay` formats on the display device `kms`,
/// each ahead of `render` on the render device `main`.
pub(super) fn scanout(
    main: libc::dev_t,
    render: &FormatSet,
    kms: libc::dev_t,
    (primary, overlay): &(FormatSet, FormatSet),
) -> std::io::Result<Scanout> {
    Ok(Scanout::new(
        scanout_feedback(main, render, kms, primary)?,
        scanout_feedback(main, render, kms, overlay)?,
    ))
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

/// The scanout feedbacks for `surface`'s planes, rendered on `main`; none, and logged, when the
/// display device or a format table cannot be had.
pub(super) fn for_surface(
    renderer: &GlesRenderer,
    main: DrmNode,
    surface: &DrmSurface,
    overlay_planes: bool,
    implicit: bool,
    name: &str,
) -> Scanout {
    let render = render_formats(renderer);
    let overlays = surface.planes().overlay.iter().map(|p| &p.formats);
    let formats = plane_formats(
        &surface.plane_info().formats,
        overlays,
        overlay_planes,
        implicit,
        &render,
    );
    let built = (surface.device_fd().dev_id())
        .map_err(std::io::Error::from)
        .and_then(|kms| scanout(main.dev_id(), &render, kms, &formats));
    match built {
        Ok(f) => {
            log::info!(
                "{name}: scanout dma-buf feedback offers {} formats on the primary plane, {} on the overlays",
                formats.0.iter().count(),
                formats.1.iter().count()
            );
            f
        }
        Err(e) => {
            log::warn!("{name}: no scanout dma-buf feedback: {e}");
            Scanout::default()
        }
    }
}
