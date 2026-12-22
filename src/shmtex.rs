//! Linear storage for the textures of `wl_shm` surfaces.
//!
//! On Intel (iris) a GL-allocated texture is tiled and compressed, so every row copy goes
//! through a fresh staging buffer and a GPU blit. Once a surface commits a second buffer of
//! the same size into the same texture, that texture is re-backed with a linear dma-buf
//! (an EGLImage from a GBM buffer) and the renderer's row copies land straight in it. A
//! resizing window gets a new texture on every commit and is left alone until it settles.
//! On Intel's own driver a buffer's rows are padded clear of a 1 KiB pitch (`padded_width`).
//!
//! Only `Argb8888` and `Xrgb8888` buffers are re-backed: both are stored as `Argb8888`,
//! and an opaque buffer's alpha is ignored when drawn. A buffer `zerocopy` copies on the GPU is
//! left alone.
//!
//! Once a surface's buffer is in its texture the buffer goes back to the client, before the frame
//! callbacks do, so a client drawing at their pace needs one buffer and not two. A buffer no frame
//! has uploaded by then (its commit changed nothing, or came as a frame was being shown) is uploaded
//! for it ([`ShmTextures::upload_shown`]). Frames, captures and previews read the texture. Two readers go to the buffer itself, and what they read stays
//! with the compositor until the next commit: the cursor plane ([`release_uploaded`]) and
//! `zerocopy`.

use smithay::backend::allocator::{
    Allocator, Buffer, Fourcc, Modifier,
    dmabuf::{AsDmabuf, Dmabuf, DmabufFlags},
    gbm::{GbmAllocator, GbmBuffer, GbmBufferFlags, GbmConvertError, GbmDevice},
};
use smithay::backend::drm::DrmDeviceFd;
use smithay::backend::egl::{display::EGLDisplayHandle, ffi::egl};

type EGLImage = egl::types::EGLImage;
use crate::constraint::root_of;
use smithay::backend::renderer::{
    BufferType, ContextId, Renderer, buffer_type,
    gles::{GlesRenderer, GlesTexture, ffi},
    utils::{CommitCounter, import_surface, with_renderer_surface_state},
};
use smithay::reexports::wayland_server::{
    Resource, Weak, backend::ObjectId, protocol::wl_buffer::WlBuffer, protocol::wl_shm,
    protocol::wl_surface::WlSurface,
};
use smithay::wayland::{
    compositor::{get_role, with_states},
    seat::CURSOR_IMAGE_ROLE,
};
use std::collections::HashMap;
use std::io;
use std::os::fd::AsFd;
use std::sync::Arc;

pub struct ShmTextures {
    allocator: GbmAllocator<DrmDeviceFd>,
    display: Arc<EGLDisplayHandle>,
    committed: HashMap<ObjectId, Weak<WlSurface>>,
    seen: HashMap<ObjectId, Entry>,
    zero: Option<crate::zerocopy::ZeroCopy>,
    pad_rows: bool,
}

struct Entry {
    surface: Weak<WlSurface>,
    seen: Seen,
}

/// Drop the entries of destroyed surfaces.
fn prune(seen: &mut HashMap<ObjectId, Entry>) {
    seen.retain(|_, e| e.surface.upgrade().is_ok());
}

enum Seen {
    /// The texture, and the commit it was seen at.
    Plain(u32, CommitCounter),
    Linear(Linear),
    Skip(u32),
}

enum Look {
    Gone,
    NotYet,
    Texture {
        texture: GlesTexture,
        buffer: WlBuffer,
        commit: CommitCounter,
        refilled: bool,
    },
}

struct Linear {
    texture: GlesTexture,
    image: EGLImage,
    display: Arc<EGLDisplayHandle>,
    commit: CommitCounter,
}

impl Drop for Linear {
    fn drop(&mut self) {
        // SAFETY: the image was created on this display and is not used
        // again.
        unsafe { egl::DestroyImageKHR(**self.display, self.image) };
    }
}

/// The linear format a buffer in `format` is re-backed with, if at all.
fn linear_format(format: wl_shm::Format) -> Option<Fourcc> {
    matches!(format, wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888)
        .then_some(Fourcc::Argb8888)
}

impl ShmTextures {
    pub fn new(
        gbm: GbmDevice<DrmDeviceFd>,
        renderer: &mut GlesRenderer,
        zero: Option<crate::zerocopy::ZeroCopy>,
        renderer_name: &str,
    ) -> Self {
        ShmTextures {
            allocator: GbmAllocator::new(gbm, GbmBufferFlags::RENDERING),
            display: renderer.egl_context().display().get_display_handle(),
            pad_rows: pads_rows(renderer_name),
            committed: HashMap::new(),
            seen: HashMap::new(),
            zero,
        }
    }

    /// Turns GPU copies on with `zero`, or off with `None`. Turning them off releases the buffers
    /// they hold once the GPU is done with them and unpins the wrapped pages; each surface's copy
    /// stays drawn until its next commit uploads again.
    pub fn set_zero(
        &mut self,
        renderer: &mut GlesRenderer,
        zero: Option<crate::zerocopy::ZeroCopy>,
    ) {
        if let Some(mut old) = self.zero.take() {
            old.clear(renderer);
            // The GPU may still copy from the buffers these surfaces show.
            self.committed.clear();
        }
        self.zero = zero;
    }

    pub fn copies_on_gpu(&self) -> bool {
        self.zero.is_some()
    }

    /// `id`'s surface was destroyed.
    pub fn surface_gone(&mut self, renderer: &mut GlesRenderer, id: &ObjectId) {
        self.committed.remove(id);
        self.seen.remove(id);
        if let Some(zero) = &mut self.zero {
            zero.surface_gone(renderer, id);
        }
    }

    pub fn committed(&mut self, renderer: &mut GlesRenderer, surface: &WlSurface) {
        if let Some(zero) = &mut self.zero {
            zero.committed(renderer, surface);
        }
        self.committed
            .entry(surface.id())
            .or_insert_with(|| surface.downgrade());
    }

    /// Look at the textures of the surfaces that committed and were
    /// imported since, after a frame's elements are built and before it
    /// renders. Surfaces not imported yet stay for the next frame.
    pub fn update(&mut self, renderer: &mut GlesRenderer) {
        prune(&mut self.seen);
        if let Some(zero) = &mut self.zero {
            zero.prune(renderer);
        }
        if self.committed.is_empty() {
            return;
        }
        let ctx = renderer.context_id();
        let committed = std::mem::take(&mut self.committed);
        for (id, weak) in committed {
            let Ok(surface) = weak.upgrade() else {
                self.seen.remove(&id);
                continue;
            };
            if !self.settle(renderer, &ctx, &surface) {
                self.committed.insert(id, weak);
            }
        }
    }

    /// Before an output's frame callbacks: upload the buffers committed since its last frame that
    /// the output `shows` (asked with the root of each surface's tree) and give them back. Without
    /// it the client draws its next frame into a second buffer. What no output shows stays as it
    /// is, since no frame would upload it.
    pub fn upload_shown(
        &mut self,
        renderer: &mut GlesRenderer,
        shows: impl Fn(&WlSurface) -> bool,
    ) {
        if self.zero.is_some() {
            return;
        }
        let ready: Vec<WlSurface> = (self.committed.values())
            .filter_map(|weak| weak.upgrade().ok())
            .filter(|s| shows_shm(s) && shows(&root_of(s)))
            .collect();
        if ready.is_empty() {
            return;
        }
        let ctx = renderer.context_id();
        for surface in ready {
            // Smithay logs a buffer that fails to import; it waits for the next frame.
            let imported = with_states(&surface, |states| import_surface(renderer, states));
            if imported.is_ok() && self.settle(renderer, &ctx, &surface) {
                self.committed.remove(&surface.id());
            }
        }
    }

    /// Looks at `surface`'s texture and gives its buffer back; false while it has no texture.
    fn settle(
        &mut self,
        renderer: &mut GlesRenderer,
        ctx: &ContextId<GlesTexture>,
        surface: &WlSurface,
    ) -> bool {
        let looked = self.look(renderer, ctx, surface).is_some();
        if looked && self.zero.is_none() {
            release_uploaded(surface, ctx);
        }
        looked
    }

    fn look(
        &mut self,
        renderer: &mut GlesRenderer,
        ctx: &ContextId<GlesTexture>,
        surface: &WlSurface,
    ) -> Option<()> {
        let id = surface.id();
        if self.zero.as_ref().is_some_and(|z| z.shows(&id)) {
            self.seen.remove(&id);
            return Some(());
        }
        let linear_commit = match self.seen.get(&id).map(|e| &e.seen) {
            Some(Seen::Linear(l)) => Some((l.texture.tex_id(), l.commit)),
            _ => None,
        };
        let looked = with_renderer_surface_state(surface, |st| {
            let Some(buffer) = st.buffer() else {
                return Look::Gone;
            };
            let Some(texture) = st.texture::<GlesTexture>(ctx.clone()) else {
                return Look::NotYet;
            };
            let commit = st.current_commit();
            // A new buffer under no damage makes the renderer specify the
            // texture anew, which drops the linear storage.
            let refilled = linear_commit.is_some_and(|(tex, at)| {
                tex == texture.tex_id() && at != commit && st.damage_since(Some(at)).is_empty()
            });
            Look::Texture {
                texture: texture.clone(),
                buffer: (**buffer).clone(),
                commit,
                refilled,
            }
        });
        let (texture, buffer, commit, refilled) = match looked {
            None | Some(Look::Gone) => {
                self.seen.remove(&id);
                return Some(());
            }
            Some(Look::NotYet) => return None,
            Some(Look::Texture {
                texture,
                buffer,
                commit,
                refilled,
            }) => (texture, buffer, commit, refilled),
        };
        let tex = texture.tex_id();
        if !matches!(buffer_type(&buffer), Some(BufferType::Shm)) {
            self.seen.remove(&id);
            return Some(());
        }
        match self.seen.get_mut(&id).map(|e| &mut e.seen) {
            Some(Seen::Linear(l)) if l.texture.tex_id() == tex && !refilled => {
                l.commit = commit;
                return Some(());
            }
            Some(Seen::Skip(t)) if *t == tex => return Some(()),
            // No new buffer: the client may be drawing in the one it got back.
            Some(Seen::Plain(t, at)) if *t == tex && *at == commit => return Some(()),
            // The second commit into one texture, or a refilled one.
            Some(Seen::Plain(t, _)) if *t == tex => {}
            Some(Seen::Linear(_)) if refilled => {}
            _ => {
                self.see(surface, Seen::Plain(tex, commit));
                return Some(());
            }
        }
        let seen = match self.back(renderer, &buffer, texture, commit) {
            Some(l) => Seen::Linear(l),
            None => Seen::Skip(tex),
        };
        self.see(surface, seen);
        Some(())
    }

    fn see(&mut self, surface: &WlSurface, seen: Seen) {
        let surface = surface.downgrade();
        self.seen.insert(surface.id(), Entry { surface, seen });
    }

    fn back(
        &mut self,
        renderer: &mut GlesRenderer,
        buffer: &WlBuffer,
        texture: GlesTexture,
        commit: CommitCounter,
    ) -> Option<Linear> {
        let display = self.display.clone();
        let allocator = &mut self.allocator;
        let pad_rows = self.pad_rows;
        smithay::wayland::shm::with_buffer_contents(buffer, |ptr, len, data| {
            let fourcc = linear_format(data.format)?;
            let (w, h) = (data.width, data.height);
            if w <= 0
                || h <= 0
                || data.stride < w * 4
                || (data.offset + data.stride * h) as usize > len
            {
                return None;
            }
            let picture =
                linear_picture(
                    allocator,
                    (w as u32, h as u32),
                    fourcc,
                    pad_rows,
                    |_| Ok(()),
                )
                .map_err(|e| match e {
                    LinearFailed::Alloc(e) => log::warn!("shm texture: allocation failed: {e}"),
                    LinearFailed::Fill(e) | LinearFailed::Picture(e) => {
                        log::warn!("shm texture: {e}")
                    }
                })
                .ok()?;
            let image = renderer
                .egl_context()
                .display()
                .create_image_from_dmabuf(&picture.dmabuf)
                .map_err(|e| log::warn!("shm texture: import failed: {e}"))
                .ok()?;
            let linear = Linear {
                texture,
                image,
                display,
                commit,
            };
            let tex = linear.texture.tex_id();
            let (stride, offset) = (data.stride / 4, data.offset as usize);
            let backed = renderer
                .with_context(|gl| unsafe {
                    // SAFETY: the context is current; `ptr` maps the
                    // buffer's rows for this call (checked above).
                    gl.GetError();
                    let copied = copy_into(gl, tex, image, w, h);
                    gl.BindTexture(ffi::TEXTURE_2D, tex);
                    gl.EGLImageTargetTexture2DOES(ffi::TEXTURE_2D, image);
                    let backed = gl.GetError() == ffi::NO_ERROR;
                    if copied || !backed {
                        gl.BindTexture(ffi::TEXTURE_2D, 0);
                        return backed;
                    }
                    gl.PixelStorei(ffi::UNPACK_ROW_LENGTH, stride);
                    gl.TexSubImage2D(
                        ffi::TEXTURE_2D,
                        0,
                        0,
                        0,
                        w,
                        h,
                        ffi::BGRA_EXT,
                        ffi::UNSIGNED_BYTE,
                        ptr.add(offset) as *const _,
                    );
                    gl.PixelStorei(ffi::UNPACK_ROW_LENGTH, 0);
                    gl.BindTexture(ffi::TEXTURE_2D, 0);
                    backed
                })
                .ok()?;
            if !backed {
                log::warn!("shm texture: binding the linear image failed");
                return None;
            }
            Some(linear)
        })
        .ok()
        .flatten()
    }
}

fn shows_shm(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |st| {
        (st.buffer()).is_some_and(|b| matches!(buffer_type(b), Some(BufferType::Shm)))
    })
    .unwrap_or(false)
}

/// Gives `surface`'s shm buffer back to its client once the renderer of `ctx` holds its pixels. The
/// cursor plane copies the buffers of a cursor surface's tree again later, so those stay.
fn release_uploaded(surface: &WlSurface, ctx: &ContextId<GlesTexture>) {
    if get_role(&root_of(surface)) == Some(CURSOR_IMAGE_ROLE) {
        return;
    }
    with_renderer_surface_state(surface, |st| {
        if st.texture::<GlesTexture>(ctx.clone()).is_some()
            && let Some(buffer) = st.buffer()
            && matches!(buffer_type(buffer), Some(BufferType::Shm))
        {
            buffer.release_early();
        }
    });
}

/// Whether linear buffers are allocated with padded rows (`padded_width`) on the GL renderer named
/// `name`: on Intel's own driver only, since virgl misplaces uploads into an image narrower than its
/// buffer.
pub(crate) fn pads_rows(name: &str) -> bool {
    name.starts_with("Mesa Intel")
}

/// How close (in bytes, either side) an Intel linear texture's row pitch may come to a multiple of
/// 1 KiB before drawing it takes about twice the GPU time; padded rows land at least this far past one.
const PITCH_GUARD: u32 = 64;

/// Why [`linear_picture`] made no dma-buf.
pub(crate) enum LinearFailed {
    /// The first allocation failed.
    Alloc(io::Error),
    /// The fill or the export failed.
    Fill(String),
    /// This picture alone failed: its export hit the fd limit, or the padded buffer could not be
    /// narrowed to it, as when the dup of its fd fails.
    Picture(String),
}

/// What [`linear_picture`] made.
pub(crate) struct LinearPicture {
    pub dmabuf: Dmabuf,
    /// Outlives the EGL import: with it gone iris imports a buffer it cannot map, and every row
    /// copy into the texture then takes a staging buffer and a GPU blit.
    _bo: GbmBuffer,
}

/// A linear dma-buf showing a `w` x `h` picture, which `fill` writes through the buffer object
/// before export. With `pad_rows` its rows are padded clear of 1 KiB pitches ([`padded`]) and the
/// dma-buf is narrowed to `w`.
pub(crate) fn linear_picture<A: AsFd + 'static>(
    alloc: &mut GbmAllocator<A>,
    (w, h): (u32, u32),
    fourcc: Fourcc,
    pad_rows: bool,
    fill: impl FnOnce(&GbmBuffer) -> Result<(), String>,
) -> Result<LinearPicture, LinearFailed> {
    let (bo, width) = padded(
        w,
        pad_rows,
        |width| alloc.create_buffer(width, h, fourcc, &[Modifier::Linear]),
        |bo| bo.stride(),
    )
    .map_err(LinearFailed::Alloc)?;
    fill(&bo).map_err(LinearFailed::Fill)?;
    let dmabuf = bo.export().map_err(|e| {
        // gbm reports no errno of its own; the failed PRIME export ioctl left it set.
        let os = io::Error::last_os_error();
        match e {
            GbmConvertError::InvalidFD(_) if out_of_fds(&os) => {
                LinearFailed::Picture(format!("export failed: {os}"))
            }
            e => LinearFailed::Fill(format!("export failed: {e}")),
        }
    })?;
    let dmabuf = if width == w {
        dmabuf
    } else {
        narrowed(&dmabuf, w as i32, h as i32).ok_or_else(|| {
            LinearFailed::Picture(format!("no {w}x{h} image of a {width}-wide buffer"))
        })?
    };
    Ok(LinearPicture { dmabuf, _bo: bo })
}

/// Whether `e` is the process or system running out of file descriptors.
fn out_of_fds(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::EMFILE | libc::ENFILE))
}

/// The buffer `alloc` makes for `w`-pixel rows, and the width it was made with: `w`, or with
/// `pad_rows` the `padded_width` of the predicted pitch, then of the pitch the driver picked
/// (`pitch`) when that one falls in the band. A failed retry keeps the first buffer.
fn padded<B, E>(
    w: u32,
    pad_rows: bool,
    mut alloc: impl FnMut(u32) -> Result<B, E>,
    pitch: impl Fn(&B) -> u32,
) -> Result<(B, u32), E> {
    if !pad_rows {
        return Ok((alloc(w)?, w));
    }
    let Some(row) = w.checked_mul(4) else {
        return Ok((alloc(w)?, w));
    };
    let width = padded_width(w, row);
    let first = alloc(width)?;
    let wider = padded_width(width, pitch(&first));
    if wider != width
        && let Ok(retry) = alloc(wider)
    {
        return Ok((retry, wider));
    }
    Ok((first, width))
}

/// Pixels per row to allocate a linear `Argb8888` buffer with, when `w` pixels gave rows `pitch`
/// bytes long: `w`, or enough for a pitch `PITCH_GUARD` past a multiple of 1 KiB when `pitch`
/// falls within `PITCH_GUARD` of one.
fn padded_width(w: u32, pitch: u32) -> u32 {
    if pitch < 1024 - PITCH_GUARD {
        return w;
    }
    let (pitch, guard) = (u64::from(pitch), u64::from(PITCH_GUARD));
    let past = (pitch + guard) % 1024;
    if past < 2 * guard {
        u32::try_from((pitch + 2 * guard - past) / 4).unwrap_or(w)
    } else {
        w
    }
}

/// `dmabuf`'s single plane as a `w` x `h` image, keeping its (possibly wider) row pitch.
fn narrowed(dmabuf: &Dmabuf, w: i32, h: i32) -> Option<Dmabuf> {
    let (Some(fd), Some(offset), Some(stride)) = (
        dmabuf.handles().next(),
        dmabuf.offsets().next(),
        dmabuf.strides().next(),
    ) else {
        return None;
    };
    if dmabuf.num_planes() != 1 {
        return None;
    }
    let fd = fd
        .try_clone_to_owned()
        .map_err(|e| log::warn!("linear buffer: dup failed: {e}"))
        .ok()?;
    let format = dmabuf.format();
    let mut builder = Dmabuf::builder((w, h), format.code, format.modifier, DmabufFlags::empty());
    builder.add_plane(fd, offset, stride);
    if let Some(node) = dmabuf.node() {
        builder.set_node(node);
    }
    builder.build()
}

/// Blit texture `from` into `image` on the GPU, sparing the main thread a full upload; false
/// when it could not.
///
/// # Safety
/// The context is current and `image` was created on its display.
unsafe fn copy_into(gl: &ffi::Gles2, from: u32, image: EGLImage, w: i32, h: i32) -> bool {
    if !gl.BlitFramebuffer.is_loaded() {
        return false;
    }
    // SAFETY: the caller's contract; every name made here is deleted before returning and the
    // bindings and scissor state it changes are restored.
    unsafe {
        let (mut read, mut draw) = (0, 0);
        gl.GetIntegerv(ffi::READ_FRAMEBUFFER_BINDING, &mut read);
        gl.GetIntegerv(ffi::DRAW_FRAMEBUFFER_BINDING, &mut draw);
        let scissor = gl.IsEnabled(ffi::SCISSOR_TEST) == ffi::TRUE;
        let mut to = 0;
        gl.GenTextures(1, &mut to);
        gl.BindTexture(ffi::TEXTURE_2D, to);
        gl.EGLImageTargetTexture2DOES(ffi::TEXTURE_2D, image);
        let mut fbs = [0; 2];
        gl.GenFramebuffers(2, fbs.as_mut_ptr());
        gl.BindFramebuffer(ffi::READ_FRAMEBUFFER, fbs[0]);
        gl.FramebufferTexture2D(
            ffi::READ_FRAMEBUFFER,
            ffi::COLOR_ATTACHMENT0,
            ffi::TEXTURE_2D,
            from,
            0,
        );
        gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, fbs[1]);
        gl.FramebufferTexture2D(
            ffi::DRAW_FRAMEBUFFER,
            ffi::COLOR_ATTACHMENT0,
            ffi::TEXTURE_2D,
            to,
            0,
        );
        let complete = gl.CheckFramebufferStatus(ffi::READ_FRAMEBUFFER)
            == ffi::FRAMEBUFFER_COMPLETE
            && gl.CheckFramebufferStatus(ffi::DRAW_FRAMEBUFFER) == ffi::FRAMEBUFFER_COMPLETE;
        if complete {
            if scissor {
                gl.Disable(ffi::SCISSOR_TEST);
            }
            gl.BlitFramebuffer(0, 0, w, h, 0, 0, w, h, ffi::COLOR_BUFFER_BIT, ffi::NEAREST);
            if scissor {
                gl.Enable(ffi::SCISSOR_TEST);
            }
        }
        gl.BindFramebuffer(ffi::READ_FRAMEBUFFER, read as u32);
        gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, draw as u32);
        gl.DeleteFramebuffers(2, fbs.as_ptr());
        gl.BindTexture(ffi::TEXTURE_2D, 0);
        gl.DeleteTextures(1, &to);
        complete && gl.GetError() == ffi::NO_ERROR
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::backend::egl::EGLDevice;
    use smithay::utils::DeviceFd;
    use std::os::fd::OwnedFd;

    #[test]
    fn only_running_out_of_fds_counts_as_out_of_fds() {
        assert!(out_of_fds(&io::Error::from_raw_os_error(libc::EMFILE)));
        assert!(out_of_fds(&io::Error::from_raw_os_error(libc::ENFILE)));
        assert!(!out_of_fds(&io::Error::from_raw_os_error(libc::ENOMEM)));
        assert!(!out_of_fds(&io::Error::from_raw_os_error(0)));
        assert!(!out_of_fds(&io::Error::other("export failed")));
    }

    #[test]
    fn a_row_pitch_near_a_kibibyte_multiple_is_padded_past_it() {
        for (w, padded) in [
            (256, 272),
            (1024, 1040),
            (2046, 2064),
            (2048, 2064),
            (2052, 2064),
            (2032, 2064),
            (2034, 2064),
            (3070, 3088),
            (3830, 3856),
            (4096, 4112),
        ] {
            assert_eq!(padded_width(w, w * 4), padded, "{w} px wide");
            assert_eq!(padded * 4 % 1024, PITCH_GUARD, "{w} px wide");
        }
    }

    #[test]
    fn a_row_pitch_clear_of_a_kibibyte_multiple_keeps_its_width() {
        for w in [1, 16, 239, 1000, 2030, 2064, 2176, 3048, 3800] {
            assert_eq!(padded_width(w, w * 4), w, "{w} px wide");
        }
    }

    #[test]
    fn a_driver_aligned_pitch_near_a_kibibyte_multiple_is_padded_past_it() {
        for (w, pitch, padded) in [(200, 1024, 272), (1990, 8192, 2064), (3000, 12288, 3088)] {
            assert_eq!(padded_width(w, pitch), padded, "{w} px wide at {pitch} B");
        }
        assert_eq!(
            padded_width(2000, 8448),
            2000,
            "a pitch clear of the band keeps the width"
        );
    }

    /// `padded` over a driver aligning pitches to 256 bytes that makes buffers only of the widths
    /// in `makes` (all when empty): the pitch of the buffer kept, its width and the widths asked.
    fn padded_on_256_byte_pitches(w: u32, pad_rows: bool, makes: &[u32]) -> (u32, u32, Vec<u32>) {
        let mut asked = Vec::new();
        let alloc = |width: u32| {
            asked.push(width);
            match makes.is_empty() || makes.contains(&width) {
                true => Ok((width * 4).next_multiple_of(256)),
                false => Err(()),
            }
        };
        let (pitch, width) = padded(w, pad_rows, alloc, |&pitch| pitch).unwrap();
        (pitch, width, asked)
    }

    #[test]
    fn a_driver_pitch_in_the_band_is_padded_once_more() {
        assert_eq!(
            padded_on_256_byte_pitches(200, true, &[]),
            (1280, 272, vec![200, 272])
        );
        assert_eq!(
            padded_on_256_byte_pitches(300, true, &[]),
            (1280, 300, vec![300])
        );
        assert_eq!(
            padded_on_256_byte_pitches(200, false, &[]),
            (1024, 200, vec![200])
        );
    }

    #[test]
    fn a_failed_retry_keeps_the_first_buffer() {
        assert_eq!(
            padded_on_256_byte_pitches(200, true, &[200]),
            (1024, 200, vec![200, 272])
        );
    }

    #[test]
    fn a_width_or_pitch_past_u32_rows_does_not_overflow() {
        let wide = u32::MAX / 2;
        let (_, width) = padded(wide, true, Ok::<u32, ()>, |_| 0).unwrap();
        assert_eq!(width, wide, "a row past u32 bytes is not padded");
        assert_eq!(padded_width(wide, u32::MAX), (1 << 30) + 16);
    }

    #[test]
    fn only_intels_own_driver_pads_rows() {
        assert!(pads_rows("Mesa Intel(R) Graphics (ADL-N)"));
        assert!(!pads_rows("virgl (Mesa Intel(R) Graphics (ADL-N))"));
        assert!(!pads_rows("AMD Radeon RX 7900 XTX (radeonsi, navi31, ACO)"));
        assert!(!pads_rows(""));
    }

    #[test]
    fn a_destroyed_surface_leaves_no_entry() {
        use wayland_client::Proxy;
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        let client_side = h.bare_client_surface(&mut c);
        let surface: WlSurface = c
            .server
            .object_from_protocol_id(&h.state.dh, client_side.id().protocol_id())
            .expect("the surface on the compositor's side");
        let mut seen = HashMap::new();
        seen.insert(
            surface.id(),
            Entry {
                surface: surface.downgrade(),
                seen: Seen::Plain(1, CommitCounter::default()),
            },
        );
        prune(&mut seen);
        assert_eq!(seen.len(), 1, "a live surface keeps its entry");
        client_side.destroy();
        h.roundtrip(&mut c);
        prune(&mut seen);
        assert!(seen.is_empty(), "a destroyed surface's entry goes");
    }

    /// `ShmTextures` for `renderer` on its render node; None where it has none.
    fn textures(renderer: &mut GlesRenderer) -> Option<ShmTextures> {
        let device = EGLDevice::device_for_display(renderer.egl_context().display()).ok()?;
        let node = device.try_get_render_node().ok().flatten()?.dev_path()?;
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .open(node)
            .ok()?;
        let gbm = GbmDevice::new(DrmDeviceFd::new(DeviceFd::from(OwnedFd::from(file)))).ok()?;
        Some(ShmTextures::new(gbm, renderer, None, ""))
    }

    #[test]
    fn a_shown_buffer_is_uploaded_and_goes_back_before_the_frame_callbacks() {
        let mut renderer = match reprisefx::headless::renderer() {
            Ok(r) => r,
            Err(e) => return reprisekit::pins::skipped(&e),
        };
        let Some(mut shm) = textures(&mut renderer) else {
            eprintln!("skipped: no render node");
            return;
        };
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        let window = h.bare_surface_drawn(&mut c, 8, 8);
        shm.committed(&mut renderer, &window);
        shm.update(&mut renderer);
        shm.upload_shown(&mut renderer, |_| false);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.buffers_released, 0,
            "no frame drew it, none shows it"
        );
        shm.upload_shown(&mut renderer, |s| *s == window);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buffers_released, 1);
        let ctx = renderer.context_id();
        let uploaded = with_renderer_surface_state(&window, |st| {
            st.texture::<GlesTexture>(ctx.clone()).is_some()
        });
        assert_eq!(uploaded, Some(true), "its pixels are kept");
        assert!(shm.committed.is_empty());
        let plain = |shm: &ShmTextures| matches!(shm.seen[&window.id()].seen, Seen::Plain(..));
        shm.committed(&mut renderer, &window);
        shm.update(&mut renderer);
        assert!(
            plain(&shm),
            "a commit without a buffer copies nothing from the old one"
        );
    }

    #[test]
    fn a_frame_gives_back_the_buffers_it_drew() {
        use smithay::backend::renderer::utils::import_surface_tree;
        let mut renderer = match reprisefx::headless::renderer() {
            Ok(r) => r,
            Err(e) => return reprisekit::pins::skipped(&e),
        };
        let Some(mut shm) = textures(&mut renderer) else {
            eprintln!("skipped: no render node");
            return;
        };
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        let window = h.bare_surface_drawn(&mut c, 8, 8);
        shm.committed(&mut renderer, &window);
        import_surface_tree(&mut renderer, &window).unwrap();
        shm.update(&mut renderer);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buffers_released, 1);
    }

    #[test]
    fn an_uploaded_buffer_goes_back_to_its_client_unless_a_cursor_shows_it() {
        use smithay::backend::renderer::utils::import_surface_tree;
        use smithay::wayland::compositor::give_role;
        let mut renderer = match reprisefx::headless::renderer() {
            Ok(r) => r,
            Err(e) => return reprisekit::pins::skipped(&e),
        };
        let ctx = renderer.context_id();
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        let window = h.bare_surface_drawn(&mut c, 8, 8);
        release_uploaded(&window, &ctx);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buffers_released, 0, "not uploaded yet");
        import_surface_tree(&mut renderer, &window).unwrap();
        release_uploaded(&window, &ctx);
        release_uploaded(&window, &ctx);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buffers_released, 1);
        let shown = with_renderer_surface_state(&window, |st| {
            st.buffer().is_some() && st.texture::<GlesTexture>(ctx.clone()).is_some()
        });
        assert_eq!(shown, Some(true), "the surface still shows its picture");

        let cursor = h.bare_surface_drawn(&mut c, 8, 8);
        give_role(&cursor, CURSOR_IMAGE_ROLE).unwrap();
        import_surface_tree(&mut renderer, &cursor).unwrap();
        release_uploaded(&cursor, &ctx);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buffers_released, 1, "the cursor's stays");
    }
}
