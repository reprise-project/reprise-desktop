//! Linear storage for the textures of `wl_shm` surfaces.
//!
//! On Intel (iris) a GL-allocated texture is tiled and compressed, so every row copy goes
//! through a fresh staging buffer and a GPU blit. Once a surface commits a second buffer of
//! the same size into the same texture, that texture is re-backed with a linear dma-buf
//! (an EGLImage from a GBM buffer) and the renderer's row copies land straight in it. A
//! resizing window gets a new texture on every commit and is left alone until it settles.
//!
//! Only `Argb8888` and `Xrgb8888` buffers are re-backed: both are stored as `Argb8888`,
//! and an opaque buffer's alpha is ignored when drawn. A buffer `zerocopy` copies on the GPU is
//! left alone.

use smithay::backend::allocator::{
    Allocator, Buffer, Fourcc, Modifier,
    dmabuf::{AsDmabuf, Dmabuf, DmabufFlags},
    gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
};
use smithay::backend::drm::DrmDeviceFd;
use smithay::backend::egl::{display::EGLDisplayHandle, ffi::egl};

type EGLImage = egl::types::EGLImage;
use smithay::backend::renderer::{
    BufferType, ContextId, Renderer, buffer_type,
    gles::{GlesRenderer, GlesTexture, ffi},
    utils::{CommitCounter, with_renderer_surface_state},
};
use smithay::reexports::wayland_server::{
    Resource, Weak, backend::ObjectId, protocol::wl_buffer::WlBuffer, protocol::wl_shm,
    protocol::wl_surface::WlSurface,
};
use std::collections::HashMap;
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
    Plain(u32),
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
    ) -> Self {
        ShmTextures {
            allocator: GbmAllocator::new(gbm, GbmBufferFlags::RENDERING),
            display: renderer.egl_context().display().get_display_handle(),
            pad_rows: pads_rows(&crate::readback::renderer_name(renderer).unwrap_or_default()),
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
            match self.look(renderer, &ctx, &surface) {
                Some(()) => {}
                None => {
                    self.committed.insert(id, weak);
                }
            }
        }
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
            // The second commit into one texture, or a refilled one.
            Some(Seen::Plain(t)) if *t == tex => {}
            Some(Seen::Linear(_)) if refilled => {}
            _ => {
                self.see(surface, Seen::Plain(tex));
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
            let width = if pad_rows {
                padded_width(w as u32)
            } else {
                w as u32
            };
            let bo = allocator
                .create_buffer(width, h as u32, fourcc, &[Modifier::Linear])
                .map_err(|e| log::warn!("shm texture: allocation failed: {e}"))
                .ok()?;
            let dmabuf = bo
                .export()
                .map_err(|e| log::warn!("shm texture: export failed: {e}"))
                .ok()
                .and_then(|d| {
                    if width == w as u32 {
                        Some(d)
                    } else {
                        narrowed(&d, w, h)
                    }
                })?;
            let image = renderer
                .egl_context()
                .display()
                .create_image_from_dmabuf(&dmabuf)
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

/// Whether linear buffers are allocated with padded rows (`padded_width`) on the GL renderer named
/// `name`: on Intel's own driver only, since virgl misplaces uploads into an image narrower than its
/// buffer.
pub(crate) fn pads_rows(name: &str) -> bool {
    name.starts_with("Mesa Intel")
}

/// How close (in bytes, either side) an Intel linear texture's row pitch may come to a multiple of
/// 1 KiB before drawing it takes about twice the GPU time; padded rows land this far past one.
const PITCH_GUARD: u32 = 64;

/// Pixels per row a linear buffer for `w`-pixel `Argb8888` rows is allocated with: `w`, or a few
/// more when `w`'s row pitch would fall within `PITCH_GUARD` of a multiple of 1 KiB.
pub(crate) fn padded_width(w: u32) -> u32 {
    let pitch = w * 4;
    if pitch < 1024 - PITCH_GUARD {
        return w;
    }
    let past = (pitch + PITCH_GUARD) % 1024;
    if past < 2 * PITCH_GUARD {
        w + (2 * PITCH_GUARD - past) / 4
    } else {
        w
    }
}

/// `dmabuf`'s single plane as a `w` x `h` image, keeping its (possibly wider) row pitch.
pub(crate) fn narrowed(dmabuf: &Dmabuf, w: i32, h: i32) -> Option<Dmabuf> {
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
            assert_eq!(padded_width(w), padded, "{w} px wide");
            assert_eq!(padded_width(w) * 4 % 1024, PITCH_GUARD, "{w} px wide");
        }
    }

    #[test]
    fn a_row_pitch_clear_of_a_kibibyte_multiple_keeps_its_width() {
        for w in [1, 16, 239, 1000, 2030, 2064, 2176, 3048, 3800] {
            assert_eq!(padded_width(w), w, "{w} px wide");
        }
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
                seen: Seen::Plain(1),
            },
        );
        prune(&mut seen);
        assert_eq!(seen.len(), 1, "a live surface keeps its entry");
        client_side.destroy();
        h.roundtrip(&mut c);
        prune(&mut seen);
        assert!(seen.is_empty(), "a destroyed surface's entry goes");
    }
}
