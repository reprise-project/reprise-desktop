//! GPU copies of `wl_shm` buffers.
//!
//! A buffer whose pool is a memfd sealed against shrinking is wrapped as a dma-buf with
//! `/dev/udmabuf` and imported as a texture once. Each commit draws its damage from that texture
//! into a texture of the surface's own, so the CPU copies nothing. Each surface keeps the wrapped
//! textures of its last few buffers, so a client cycling through two or three imports each once.
//!
//! Frames draw the surface's own texture, never the wrapped one: on iris, sampling client pages
//! while rendering into a scanout buffer takes about two and a half times as long as sampling
//! them into a texture, and a window is drawn far more often than its client commits.
//!
//! The GPU reads a buffer until the copies from it finish, so a replaced buffer is released only
//! once a GPU fence taken at the replacing commit signals. A buffer attached again before that
//! fence signals stays held until it is replaced once more.
//!
//! Every other buffer is uploaded by the CPU (`shmtex`): a pool that is not a sealed memfd or
//! lives in huge pages, a format other than Argb8888 or Xrgb8888, a layout outside the pool or
//! its file, a last page running past the file's end, the client's or the total pinned-memory
//! budget spent, a failed wrap or import. Each reason is logged once, and a buffer refused for
//! any reason but the budget is not tried again. Only Intel's integrated GPUs take this path, on
//! a kernel with the udmabuf fixes (`reprisefs::gpucopy`): they read system memory as fast as
//! their own, where a discrete GPU would read it over the bus.

use crate::compositor::State;
use smithay::backend::allocator::{
    Fourcc, Modifier,
    dmabuf::{Dmabuf, DmabufFlags},
};
use smithay::backend::egl::fence::EGLFence;
use smithay::backend::renderer::{
    Bind, Frame, ImportDma, Offscreen, Renderer, Texture,
    gles::{GlesError, GlesRenderer, GlesTexture},
    utils::{Buffer, CommitCounter, with_renderer_surface_state},
};
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use smithay::reexports::wayland_server::{
    Resource, Weak,
    backend::{ClientId, ObjectId},
    protocol::wl_buffer::WlBuffer,
    protocol::wl_shm,
    protocol::wl_surface::WlSurface,
};
use smithay::utils::{Buffer as BufferCoords, Rectangle, Transform};
use smithay::wayland::compositor::{TraversalAction, with_surface_tree_downward};
use smithay::wayland::shm::{BufferData, with_buffer_fd};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;

/// Textures a surface keeps for buffers it may attach again.
const MAX_KEPT: usize = 4;
/// Bytes of client memory all wrapped buffers may pin together.
const BUDGET: u64 = 1 << 30;
/// Bytes of memory one client's wrapped buffers may pin.
const CLIENT_BUDGET: u64 = 256 << 20;

/// Why a buffer is copied instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// Not a `wl_shm` buffer, or its client is gone.
    NotShm,
    /// The pool is not a memfd sealed against shrinking, or is sealed against writes.
    NotSealed,
    /// The pool's file lives in huge pages.
    Hugetlb,
    Format,
    /// The pixels do not lie inside both the pool and its file.
    Layout,
    /// The pixels' last page runs past the end of the file, which udmabuf refuses.
    FileEnd,
    Budget,
    Wrap,
    Import,
}

/// A buffer's pixels as udmabuf wraps them: whole pages of the pool's file, and the buffer's
/// place in them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// File offset of the first page.
    pub start: u64,
    /// Bytes from `start`, whole pages.
    pub len: u64,
    /// The first pixel's offset from `start`.
    pub offset: u32,
    pub stride: u32,
    pub size: (i32, i32),
    pub fourcc: Fourcc,
}

/// Where `data`'s pixels sit for udmabuf, or why they can't be wrapped. `seals` is the pool
/// file's `F_GET_SEALS` (`None` when it has none: not a memfd), `file` its size and `pool` the
/// size the client gave the pool.
pub fn plan(
    seals: Option<i32>,
    file: u64,
    pool: usize,
    data: BufferData,
    page: u64,
) -> Result<Span, Refusal> {
    let seals = seals.ok_or(Refusal::NotSealed)?;
    if seals & libc::F_SEAL_SHRINK == 0
        || seals & (libc::F_SEAL_WRITE | libc::F_SEAL_FUTURE_WRITE) != 0
    {
        return Err(Refusal::NotSealed);
    }
    let fourcc = match data.format {
        wl_shm::Format::Argb8888 => Fourcc::Argb8888,
        wl_shm::Format::Xrgb8888 => Fourcc::Xrgb8888,
        _ => return Err(Refusal::Format),
    };
    let [w, h, stride, offset] = [data.width, data.height, data.stride, data.offset].map(i64::from);
    if w <= 0 || h <= 0 || offset < 0 || stride < w * 4 {
        return Err(Refusal::Layout);
    }
    // Each term is below 2^31, so none of this overflows an i64.
    let end = (offset + stride * (h - 1) + w * 4) as u64;
    if end > file.min(pool as u64) {
        return Err(Refusal::Layout);
    }
    let start = offset as u64 / page * page;
    let stop = end.div_ceil(page) * page;
    if stop > file {
        return Err(Refusal::FileEnd);
    }
    Ok(Span {
        start,
        len: stop - start,
        offset: (offset as u64 - start) as u32,
        stride: stride as u32,
        size: (data.width, data.height),
        fourcc,
    })
}

/// A buffer's texture, kept while its surface may show the buffer again.
struct Kept<T> {
    buffer: Weak<WlBuffer>,
    texture: T,
}

struct Shown<T, C> {
    surface: Weak<WlSurface>,
    /// The buffer the surface shows through one of `kept`, once per attach not yet released:
    /// their release waits for the GPU.
    held: Vec<Buffer>,
    /// Most recently shown first.
    kept: Vec<Kept<T>>,
    /// The surface's own copy of its buffer, while it shows one through `kept`.
    copy: Option<C>,
}

/// Each surface's kept textures, copy and held buffers, and the buffers refused for good, apart
/// from how textures are made and copied and buffers released.
pub struct Cache<T, C> {
    surfaces: HashMap<ObjectId, Shown<T, C>>,
    refused: HashMap<ObjectId, Weak<WlBuffer>>,
}

impl<T: Clone, C> Cache<T, C> {
    pub fn new() -> Self {
        Cache {
            surfaces: HashMap::new(),
            refused: HashMap::new(),
        }
    }

    /// After `surface` committed with `current` as its buffer, `filled` when the renderer
    /// already has a texture for it. Held buffers the commit replaced go to `release`. Returns
    /// the texture to show `current` through: a kept one, or one `import` makes. Without one,
    /// the surface's copy goes.
    pub fn commit(
        &mut self,
        surface: &WlSurface,
        current: Option<&Buffer>,
        filled: bool,
        import: impl FnOnce(&WlBuffer) -> Result<T, Refusal>,
        release: &mut impl FnMut(Buffer),
    ) -> Option<T> {
        let shown = self.surfaces.entry(surface.id()).or_insert_with(|| Shown {
            surface: surface.downgrade(),
            held: Vec::new(),
            kept: Vec::new(),
            copy: None,
        });
        shown.kept.retain(|k| k.buffer.upgrade().is_ok());
        let same = |held: &Buffer| current.is_some_and(|c| **c == **held);
        if !shown.held.first().is_some_and(same) {
            shown.held.drain(..).for_each(&mut *release);
        }
        if filled {
            return None;
        }
        let refused = &mut self.refused;
        let kept = current.and_then(|current| {
            if let Some(i) = shown.kept.iter().position(|k| k.buffer == **current) {
                return Some(shown.kept.remove(i));
            }
            if refused.contains_key(&current.id()) {
                return None;
            }
            match import(current) {
                Ok(texture) => Some(Kept {
                    buffer: current.downgrade(),
                    texture,
                }),
                Err(Refusal::Budget) => None,
                Err(_) => {
                    refused.insert(current.id(), current.downgrade());
                    None
                }
            }
        });
        let (Some(current), Some(kept)) = (current, kept) else {
            shown.copy = None;
            return None;
        };
        let texture = kept.texture.clone();
        shown.kept.insert(0, kept);
        shown.kept.truncate(MAX_KEPT);
        if shown.held.is_empty() {
            shown.held.push(current.clone());
        }
        Some(texture)
    }

    /// Whether `id`'s current buffer is shown through a kept texture.
    pub fn shows(&self, id: &ObjectId) -> bool {
        self.surfaces.get(id).is_some_and(|s| !s.held.is_empty())
    }

    /// Holds `buffers`, earlier attaches of the buffer `id` shows, until that buffer is replaced.
    pub fn hold(&mut self, id: &ObjectId, buffers: Vec<Buffer>) {
        if let Some(s) = self.surfaces.get_mut(id) {
            s.held.extend(buffers);
        }
    }

    /// `id`'s buffer could not be copied after all: the CPU uploads it, and its held buffers go
    /// to `release`.
    pub fn unhold(&mut self, id: &ObjectId, release: &mut impl FnMut(Buffer)) {
        if let Some(s) = self.surfaces.get_mut(id) {
            s.held.drain(..).for_each(release);
            s.copy = None;
        }
    }

    pub fn take_copy(&mut self, id: &ObjectId) -> Option<C> {
        self.surfaces.get_mut(id)?.copy.take()
    }

    pub fn set_copy(&mut self, id: &ObjectId, copy: C) {
        if let Some(s) = self.surfaces.get_mut(id) {
            s.copy = Some(copy);
        }
    }

    /// `id`'s surface was destroyed: its textures go, its held buffers to `release`.
    pub fn gone(&mut self, id: &ObjectId, release: &mut impl FnMut(Buffer)) {
        if let Some(s) = self.surfaces.remove(id) {
            s.held.into_iter().for_each(release);
        }
    }

    /// Lets go of every surface, as with GPU copies turned off: held buffers go to `release`.
    pub fn clear(&mut self, release: &mut impl FnMut(Buffer)) {
        for (_, s) in self.surfaces.drain() {
            s.held.into_iter().for_each(&mut *release);
        }
        self.refused.clear();
    }

    /// Drops what destroyed objects left: the surfaces gone without a `gone`, as with a client
    /// that hung up, and the textures and refusals of destroyed buffers.
    pub fn prune(&mut self, release: &mut impl FnMut(Buffer)) {
        self.refused.retain(|_, b| b.upgrade().is_ok());
        self.surfaces.retain(|_, s| {
            if s.surface.upgrade().is_err() {
                s.held.drain(..).for_each(&mut *release);
                return false;
            }
            s.kept.retain(|k| k.buffer.upgrade().is_ok());
            true
        });
    }
}

/// Replaced buffers waiting for their release fence, by `wl_buffer`, so an attach of the same
/// buffer before the fence signals can take them back.
#[derive(Default)]
struct Pending {
    waiting: HashMap<ObjectId, Vec<Rc<RefCell<Option<Buffer>>>>>,
}

impl Pending {
    /// Parks `buffer` in the returned slot; emptying the slot releases it.
    fn park(&mut self, buffer: Buffer) -> Rc<RefCell<Option<Buffer>>> {
        let id = buffer.id();
        let slot = Rc::new(RefCell::new(Some(buffer)));
        self.waiting.entry(id).or_default().push(slot.clone());
        slot
    }

    /// Takes back every parked attach of `buffer`.
    fn reclaim(&mut self, buffer: &WlBuffer) -> Vec<Buffer> {
        let slots = self.waiting.remove(&buffer.id()).unwrap_or_default();
        slots.iter().filter_map(|s| s.borrow_mut().take()).collect()
    }

    fn prune(&mut self) {
        self.waiting.retain(|_, slots| {
            slots.retain(|s| s.borrow().is_some());
            !slots.is_empty()
        });
    }
}

/// Bytes of client memory wrapped buffers pin, in total and per client.
struct Pins<K> {
    total: u64,
    by: HashMap<K, u64>,
}

impl<K: Hash + Eq> Pins<K> {
    fn new() -> Self {
        Pins {
            total: 0,
            by: HashMap::new(),
        }
    }

    /// Whether `client` may pin `len` more bytes.
    fn fits(&self, client: &K, len: u64) -> bool {
        let own = self.by.get(client).copied().unwrap_or(0);
        self.total + len <= BUDGET && own + len <= CLIENT_BUDGET
    }

    fn add(&mut self, client: K, len: u64) {
        self.total += len;
        *self.by.entry(client).or_default() += len;
    }

    fn sub(&mut self, client: &K, len: u64) {
        self.total -= len;
        if let Some(own) = self.by.get_mut(client) {
            *own -= len;
            if *own == 0 {
                self.by.remove(client);
            }
        }
    }
}

/// A wrapped buffer's dma-buf and texture; dropping it unpins the pages once the renderer's
/// copies of the texture are gone too.
pub struct Imported {
    _dmabuf: Dmabuf,
    texture: GlesTexture,
    fourcc: Fourcc,
    len: u64,
    client: ClientId,
    pins: Rc<RefCell<Pins<ClientId>>>,
}

impl Drop for Imported {
    fn drop(&mut self) {
        self.pins.borrow_mut().sub(&self.client, self.len);
    }
}

/// Wraps client buffers as textures on one renderer.
struct Wrapper {
    device: OwnedFd,
    page: u64,
    pins: Rc<RefCell<Pins<ClientId>>>,
    logged: HashSet<Refusal>,
}

#[repr(C)]
struct UdmabufCreate {
    memfd: u32,
    flags: u32,
    offset: u64,
    size: u64,
}

/// `_IOW('u', 0x42, struct udmabuf_create)`.
const UDMABUF_CREATE: libc::c_ulong = 0x4018_7542;
const UDMABUF_FLAGS_CLOEXEC: u32 = 1;

impl Wrapper {
    fn import(
        &mut self,
        renderer: &mut GlesRenderer,
        buffer: &WlBuffer,
    ) -> Result<Rc<Imported>, Refusal> {
        let client = buffer.client().map(|c| c.id()).ok_or(Refusal::NotShm)?;
        let made = with_buffer_fd(buffer, |fd, pool, data| {
            if hugetlb(fd) {
                return Err(Refusal::Hugetlb);
            }
            let span = plan(seals(fd), file_size(fd), pool, data, self.page)?;
            if !self.pins.borrow().fits(&client, span.len) {
                return Err(Refusal::Budget);
            }
            let dmabuf = wrap(self.device.as_fd(), fd, &span).ok_or(Refusal::Wrap)?;
            Ok((span, dmabuf))
        });
        let made = made
            .map_err(|_| Refusal::NotShm)
            .and_then(|made| made)
            .and_then(|(span, fd)| {
                let mut builder = Dmabuf::builder(
                    span.size,
                    span.fourcc,
                    Modifier::Linear,
                    DmabufFlags::empty(),
                );
                builder.add_plane(fd, span.offset, span.stride);
                let dmabuf = builder.build().ok_or(Refusal::Import)?;
                let texture = renderer
                    .import_dmabuf(&dmabuf, None)
                    .map_err(|_| Refusal::Import)?;
                Ok((span, dmabuf, texture))
            });
        match made {
            Ok((span, dmabuf, texture)) => {
                self.pins.borrow_mut().add(client.clone(), span.len);
                Ok(Rc::new(Imported {
                    _dmabuf: dmabuf,
                    texture,
                    fourcc: span.fourcc,
                    len: span.len,
                    client,
                    pins: self.pins.clone(),
                }))
            }
            Err(refusal) => {
                if refusal != Refusal::NotShm && self.logged.insert(refusal) {
                    log::info!("shm GPU copy: uploading a buffer ({refusal:?}); logged once");
                }
                Err(refusal)
            }
        }
    }
}

/// Whether `fd`'s file lives in huge pages, which udmabuf pins through paths of their own.
fn hugetlb(fd: BorrowedFd<'_>) -> bool {
    // SAFETY: an all-zero `statfs` is valid; fstatfs fills it in.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `st` is a valid, writable `statfs` for the call.
    let ok = unsafe { libc::fstatfs(fd.as_raw_fd(), &mut st) } == 0;
    ok && st.f_type == libc::HUGETLBFS_MAGIC
}

fn seals(fd: BorrowedFd<'_>) -> Option<i32> {
    // SAFETY: F_GET_SEALS takes no argument and only reads the fd's seals.
    let seals = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) };
    (seals >= 0).then_some(seals)
}

fn file_size(fd: BorrowedFd<'_>) -> u64 {
    // SAFETY: an all-zero `stat` is valid; fstat fills it in.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `st` is a valid, writable `stat` for the call.
    let ok = unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } == 0;
    if ok { st.st_size.max(0) as u64 } else { 0 }
}

/// A dma-buf of `span`'s pages of `memfd`; the kernel pins them until it is gone.
fn wrap(device: BorrowedFd<'_>, memfd: BorrowedFd<'_>, span: &Span) -> Option<OwnedFd> {
    let arg = UdmabufCreate {
        memfd: memfd.as_raw_fd() as u32,
        flags: UDMABUF_FLAGS_CLOEXEC,
        offset: span.start,
        size: span.len,
    };
    // SAFETY: UDMABUF_CREATE reads one `UdmabufCreate`, which outlives the call.
    let fd = unsafe { libc::ioctl(device.as_raw_fd(), UDMABUF_CREATE, &arg) };
    if fd < 0 {
        log::debug!("udmabuf: {}", std::io::Error::last_os_error());
        return None;
    }
    // SAFETY: the ioctl returned a new fd that nothing else owns.
    Some(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// A surface's own texture, holding its buffer as of `commit`.
struct Copied {
    texture: GlesTexture,
    commit: CommitCounter,
}

/// GPU copies for one renderer's `wl_shm` surfaces.
pub struct ZeroCopy {
    wrapper: Wrapper,
    cache: Cache<Rc<Imported>, Copied>,
    pending: Pending,
    copy_failed: bool,
    handle: LoopHandle<'static, State>,
}

impl ZeroCopy {
    /// GPU copies for the GPU at render node `node`, or `None` (logged) when the CPU uploads.
    pub fn new(
        renderer: &mut GlesRenderer,
        node: &Path,
        handle: LoopHandle<'static, State>,
    ) -> Option<Self> {
        use reprisefs::gpucopy::{self, Blocker};
        let (driver, slot) = gpucopy::gpu_of(node);
        let release = gpucopy::kernel_release();
        match gpucopy::check(&driver, &slot, &release, true) {
            Err(Blocker::NotIntel) => {
                log::info!("shm GPU copy off: {driver} at {slot} is no Intel integrated GPU");
                return None;
            }
            Err(Blocker::OldKernel) => {
                let (major, minor) = gpucopy::MIN_KERNEL;
                log::info!("shm GPU copy off: Linux {release} is older than {major}.{minor}");
                return None;
            }
            Err(Blocker::NoDevice) | Ok(()) => {}
        }
        let device = match std::fs::File::options()
            .read(true)
            .write(true)
            .open(gpucopy::DEVICE)
        {
            Ok(f) => OwnedFd::from(f),
            Err(e) => {
                log::info!("shm GPU copy off: /dev/udmabuf: {e}");
                return None;
            }
        };
        if gpu_fence(renderer).is_none() {
            log::info!("shm GPU copy off: the renderer exports no fences");
            return None;
        }
        log::info!("shm GPU copy on");
        // SAFETY: sysconf has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        Some(ZeroCopy {
            wrapper: Wrapper {
                device,
                page: u64::try_from(page).unwrap_or(4096),
                pins: Rc::new(RefCell::new(Pins::new())),
                logged: HashSet::new(),
            },
            cache: Cache::new(),
            pending: Pending::default(),
            copy_failed: false,
            handle,
        })
    }

    /// After `surface` committed: copy each new buffer in its tree from a kept or new wrapped
    /// texture into the surface's own, and release replaced ones once the GPU is done with them.
    pub fn committed(&mut self, renderer: &mut GlesRenderer, surface: &WlSurface) {
        let mut tree = Vec::new();
        with_surface_tree_downward(
            surface,
            (),
            |_, _, _| TraversalAction::DoChildren(()),
            |s, _, _| tree.push(s.clone()),
            |_, _, _| true,
        );
        let ctx = renderer.context_id();
        let mut released = Vec::new();
        for s in tree {
            let Some((current, filled)) = with_renderer_surface_state(&s, |st| {
                let filled = st.texture::<GlesTexture>(ctx.clone()).is_some();
                (st.buffer().cloned(), filled)
            }) else {
                continue;
            };
            let wrapper = &mut self.wrapper;
            let shown = self.cache.commit(
                &s,
                current.as_ref(),
                filled,
                |b| wrapper.import(renderer, b),
                &mut |b| released.push(b),
            );
            let (Some(imported), Some(current)) = (shown, current) else {
                continue;
            };
            let id = s.id();
            self.cache.hold(&id, self.pending.reclaim(&current));
            let own = self.cache.take_copy(&id);
            let since = own.as_ref().map(|c| c.commit);
            let Some((commit, damage)) = with_renderer_surface_state(&s, |st| {
                (st.current_commit(), st.damage_since(since).to_vec())
            }) else {
                continue;
            };
            let own = own.map(|c| c.texture);
            match copy_into(renderer, &imported.texture, imported.fourcc, own, &damage) {
                Ok(texture) => {
                    with_renderer_surface_state(&s, |st| {
                        st.set_texture(ctx.clone(), texture.clone())
                    });
                    self.cache.set_copy(&id, Copied { texture, commit });
                }
                Err(e) => {
                    if !self.copy_failed {
                        self.copy_failed = true;
                        log::warn!("shm GPU copy: failed ({e}); uploading; logged once");
                    }
                    self.cache.unhold(&id, &mut |b| released.push(b));
                }
            }
        }
        for buffer in released {
            self.release(renderer, buffer);
        }
    }

    /// Whether `surface`'s current buffer is copied on the GPU.
    pub fn shows(&self, surface: &ObjectId) -> bool {
        self.cache.shows(surface)
    }

    pub fn surface_gone(&mut self, renderer: &mut GlesRenderer, id: &ObjectId) {
        let mut released = Vec::new();
        self.cache.gone(id, &mut |b| released.push(b));
        for buffer in released {
            self.release(renderer, buffer);
        }
    }

    /// Lets go of every surface, releasing the held buffers once the GPU is done with them.
    pub fn clear(&mut self, renderer: &mut GlesRenderer) {
        let mut released = Vec::new();
        self.cache.clear(&mut |b| released.push(b));
        for buffer in released {
            self.release(renderer, buffer);
        }
    }

    pub fn prune(&mut self, renderer: &mut GlesRenderer) {
        self.pending.prune();
        let mut released = Vec::new();
        self.cache.prune(&mut |b| released.push(b));
        for buffer in released {
            self.release(renderer, buffer);
        }
    }

    /// Drop `buffer`, which sends its release, once the GPU work submitted so far is done.
    fn release(&mut self, renderer: &mut GlesRenderer, buffer: Buffer) {
        let Some(fence) = gpu_fence(renderer) else {
            // SAFETY: the context is current in `with_context`.
            let _ = renderer.with_context(|gl| unsafe { gl.Finish() });
            return;
        };
        let slot = self.pending.park(buffer);
        let parked = slot.clone();
        let source = Generic::new(fence, Interest::READ, Mode::OneShot);
        let added = self.handle.insert_source(source, move |_, _, _| {
            parked.borrow_mut().take();
            Ok(PostAction::Remove)
        });
        if let Err(e) = added {
            slot.borrow_mut().take();
            log::warn!("shm GPU copy: waiting for a release fence: {}", e.error);
        }
    }
}

/// Draws `damage` of `from` into `own`, or all of `from` into a new texture when `own` is missing
/// or differs in size or format. Returns the texture drawn into.
fn copy_into(
    renderer: &mut GlesRenderer,
    from: &GlesTexture,
    fourcc: Fourcc,
    own: Option<GlesTexture>,
    damage: &[Rectangle<i32, BufferCoords>],
) -> Result<GlesTexture, GlesError> {
    let size = from.size();
    let full = [Rectangle::from_size(size)];
    let fits = |t: &GlesTexture| t.size() == size && t.format() == Some(fourcc);
    let (mut to, damage) = match own.filter(fits) {
        Some(t) => (t, damage),
        None => {
            let t: GlesTexture = renderer.create_buffer(fourcc, size)?;
            crate::offscreen::clamp_to_edge(renderer, &t)
                .map_err(|_| GlesError::FramebufferBindingError)?;
            (t, &full[..])
        }
    };
    let phys = (size.w, size.h).into();
    let all = Rectangle::from_size(phys);
    let damage: Vec<_> = damage
        .iter()
        .map(|r| Rectangle::new((r.loc.x, r.loc.y).into(), (r.size.w, r.size.h).into()))
        .collect();
    let mut fb = renderer.bind(&mut to)?;
    let mut frame = renderer.render(&mut fb, phys, Transform::Normal)?;
    // Opaque everywhere: blending off, so the alpha channel is copied as it stands.
    Frame::render_texture_from_to(
        &mut frame,
        from,
        Rectangle::from_size(size.to_f64()),
        all,
        &damage,
        &[all],
        Transform::Normal,
        1.0,
    )?;
    // Only this context's frames read the texture, and they run after the copy; the next frame's
    // flush submits it, the release fence taken when the buffer is replaced at the latest.
    frame.finish_unsynced()?;
    drop(fb);
    Ok(to)
}

/// A native fence fd that signals once the GPU work submitted so far is done.
fn gpu_fence(renderer: &mut GlesRenderer) -> Option<OwnedFd> {
    let display = renderer.egl_context().display().clone();
    renderer
        .with_context(|gl| {
            let fence = EGLFence::create(&display).ok()?;
            // SAFETY: the context is current; the flush makes the fence's fd.
            unsafe { gl.Flush() };
            fence.export().ok()
        })
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: u64 = 4096;
    const SEALED: Option<i32> = Some(libc::F_SEAL_SHRINK | libc::F_SEAL_GROW);

    fn data(offset: i32, w: i32, h: i32, stride: i32, format: wl_shm::Format) -> BufferData {
        BufferData {
            offset,
            width: w,
            height: h,
            stride,
            format,
        }
    }

    fn argb(offset: i32, w: i32, h: i32) -> BufferData {
        data(offset, w, h, w * 4, wl_shm::Format::Argb8888)
    }

    #[test]
    fn a_sealed_memfd_buffer_is_wrapped_in_whole_pages_around_it() {
        let span = plan(SEALED, 1 << 20, 1 << 20, argb(4100, 10, 3), PAGE).unwrap();
        assert_eq!(span.start, 4096, "the page holding the first pixel");
        assert_eq!(span.offset, 4, "the first pixel's offset inside the wrap");
        assert_eq!(span.len, 4096, "4100 + 40 * 3 ends inside the same page");
        assert_eq!(span.stride, 40);
        assert_eq!(span.size, (10, 3));
        assert_eq!(span.fourcc, Fourcc::Argb8888);
        let span = plan(SEALED, 1 << 20, 1 << 20, argb(4000, 100, 2), PAGE).unwrap();
        assert_eq!(
            (span.start, span.len),
            (0, 8192),
            "4000 + 800 crosses into page 1"
        );
    }

    #[test]
    fn an_opaque_buffer_keeps_its_opaque_format() {
        let d = data(0, 8, 8, 32, wl_shm::Format::Xrgb8888);
        assert_eq!(
            plan(SEALED, PAGE, 4096, d, PAGE).unwrap().fourcc,
            Fourcc::Xrgb8888
        );
    }

    #[test]
    fn a_pool_without_a_shrink_seal_is_copied() {
        for seals in [None, Some(0), Some(libc::F_SEAL_GROW)] {
            let got = plan(seals, 1 << 20, 1 << 20, argb(0, 4, 4), PAGE);
            assert_eq!(got, Err(Refusal::NotSealed), "seals {seals:?}");
        }
    }

    #[test]
    fn a_pool_sealed_against_writes_is_copied() {
        for extra in [libc::F_SEAL_WRITE, libc::F_SEAL_FUTURE_WRITE] {
            let seals = Some(libc::F_SEAL_SHRINK | extra);
            let got = plan(seals, 1 << 20, 1 << 20, argb(0, 4, 4), PAGE);
            assert_eq!(got, Err(Refusal::NotSealed), "seal {extra:#x}");
        }
    }

    #[test]
    fn other_formats_are_copied() {
        let d = data(0, 4, 4, 8, wl_shm::Format::Rgb565);
        assert_eq!(plan(SEALED, PAGE, 4096, d, PAGE), Err(Refusal::Format));
    }

    #[test]
    fn a_layout_outside_the_pool_or_its_file_is_copied() {
        let fits = argb(0, 32, 32);
        assert!(
            plan(SEALED, 4096, 4096, fits, PAGE).is_ok(),
            "32 * 32 * 4 fills one page"
        );
        assert_eq!(
            plan(SEALED, 4095, 4096, fits, PAGE),
            Err(Refusal::Layout),
            "file short"
        );
        assert_eq!(
            plan(SEALED, 4096, 4095, fits, PAGE),
            Err(Refusal::Layout),
            "pool short"
        );
        for bad in [
            argb(-4, 4, 4),
            argb(0, 0, 4),
            argb(0, 4, 0),
            data(0, 4, 4, 12, wl_shm::Format::Argb8888),
            argb(i32::MAX - 8, 4, 4),
            data(0, i32::MAX, i32::MAX, i32::MAX, wl_shm::Format::Argb8888),
        ] {
            assert_eq!(
                plan(SEALED, 1 << 40, i32::MAX as usize, bad, PAGE),
                Err(Refusal::Layout),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_last_row_needs_only_its_pixels() {
        // Stride 64, 4 pixels: the last row ends 16 bytes in, not a whole stride.
        let d = data(0, 4, 2, 64, wl_shm::Format::Argb8888);
        assert!(plan(SEALED, 4096, 80, d, PAGE).is_ok());
        assert_eq!(plan(SEALED, 4096, 79, d, PAGE), Err(Refusal::Layout));
    }

    #[test]
    fn a_last_page_past_the_file_end_is_copied() {
        // 100x100 ends at byte 40000, inside page 9 (36864..40960).
        let d = argb(0, 100, 100);
        assert_eq!(plan(SEALED, 40000, 40000, d, PAGE), Err(Refusal::FileEnd));
        let span = plan(SEALED, 40960, 40000, d, PAGE).unwrap();
        assert_eq!(
            span.len, 40960,
            "a file that holds the whole page is wrapped"
        );
    }

    #[test]
    fn the_create_ioctl_number_encodes_its_argument() {
        let size = std::mem::size_of::<UdmabufCreate>() as libc::c_ulong;
        assert_eq!(size, 24);
        assert_eq!(
            UDMABUF_CREATE,
            (1 << 30) | (size << 16) | ((b'u' as libc::c_ulong) << 8) | 0x42
        );
    }

    /// `texture`'s pixels as Argb8888 words, row by row from the top.
    fn read_back(renderer: &mut GlesRenderer, texture: &mut GlesTexture) -> Vec<u32> {
        use smithay::backend::renderer::ExportMem;
        let size = texture.size();
        let fb = renderer.bind(texture).unwrap();
        let mapping = renderer
            .copy_framebuffer(&fb, Rectangle::from_size(size), Fourcc::Argb8888)
            .unwrap();
        drop(fb);
        let bytes = renderer.map_texture(&mapping).unwrap();
        (bytes.as_chunks::<4>().0.iter())
            .map(|b| u32::from_le_bytes(*b))
            .collect()
    }

    fn upload(renderer: &mut GlesRenderer, pixels: &[u32], (w, h): (i32, i32)) -> GlesTexture {
        use smithay::backend::renderer::ImportMem;
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        renderer
            .import_memory(&bytes, Fourcc::Argb8888, (w, h).into(), false)
            .unwrap()
    }

    #[test]
    fn a_commit_copies_its_damage_and_keeps_the_rest_and_the_alpha() {
        let Ok(mut renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        // Each row differs and the damage sits in the top row, so a flip shows.
        let first: Vec<u32> = (0..4 * 3).map(|i| 0x8010_2030 + (i / 4) * 0x10).collect();
        let mut second = first.clone();
        second[1] = 0xff00_ff00;
        second[2 * 4 + 3] = 0x4000_0040;
        let a = upload(&mut renderer, &first, (4, 3));
        let b = upload(&mut renderer, &second, (4, 3));

        let mut own = copy_into(&mut renderer, &a, Fourcc::Argb8888, None, &[]).unwrap();
        assert_eq!(
            read_back(&mut renderer, &mut own),
            first,
            "a new texture holds the whole buffer"
        );

        let damage = [Rectangle::new((1, 0).into(), (1, 1).into())];
        let mut again = copy_into(
            &mut renderer,
            &b,
            Fourcc::Argb8888,
            Some(own.clone()),
            &damage,
        )
        .unwrap();
        assert_eq!(
            again.tex_id(),
            own.tex_id(),
            "the same texture is drawn into"
        );
        let mut want = first.clone();
        want[1] = 0xff00_ff00;
        assert_eq!(
            read_back(&mut renderer, &mut again),
            want,
            "only the damaged pixel changes; the one outside the damage keeps the first buffer"
        );

        let c = upload(&mut renderer, &[0x4000_0040; 2 * 2], (2, 2));
        let mut resized =
            copy_into(&mut renderer, &c, Fourcc::Argb8888, Some(again), &damage).unwrap();
        assert_ne!(
            resized.tex_id(),
            own.tex_id(),
            "another size makes a new texture"
        );
        assert_eq!(
            read_back(&mut renderer, &mut resized),
            vec![0x4000_0040; 4],
            "a new texture is copied whole, half-transparent alpha included"
        );
    }

    /// Server-side buffers of a client-made pool, and the surface they go to.
    struct Scene {
        h: crate::harness::Harness,
        c: crate::harness::TestClient,
        surface: WlSurface,
        client_surface: wayland_client::protocol::wl_surface::WlSurface,
        buffers: Vec<(wayland_client::protocol::wl_buffer::WlBuffer, WlBuffer)>,
    }

    fn scene(buffers: usize) -> Scene {
        use wayland_client::Proxy;
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        let client_surface = h.bare_client_surface(&mut c);
        let surface: WlSurface = c
            .server
            .object_from_protocol_id(&h.state.dh, client_surface.id().protocol_id())
            .expect("the surface on the compositor's side");
        // SAFETY: plain syscall; the name is a valid C string.
        let raw = unsafe { libc::memfd_create(c"reprise-test".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(raw >= 0, "memfd");
        // SAFETY: `raw` is a fresh fd nothing else owns.
        let memfd = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(raw) });
        memfd.set_len(4096).expect("memfd size");
        let shm: wayland_client::protocol::wl_shm::WlShm = c.bind("wl_shm", 1);
        let pool = shm.create_pool(memfd.as_fd(), 4096, &c.qh(), ());
        let made: Vec<_> = (0..buffers as i32)
            .map(|i| {
                pool.create_buffer(
                    i * 256,
                    8,
                    8,
                    32,
                    wayland_client::protocol::wl_shm::Format::Argb8888,
                    &c.qh(),
                    (),
                )
            })
            .collect();
        pool.destroy();
        h.roundtrip(&mut c);
        let buffers = made
            .into_iter()
            .map(|b| {
                let server = c
                    .server
                    .object_from_protocol_id(&h.state.dh, b.id().protocol_id())
                    .expect("the buffer on the compositor's side");
                (b, server)
            })
            .collect();
        Scene {
            h,
            c,
            surface,
            client_surface,
            buffers,
        }
    }

    /// Kept textures and copies whose drops a test can see.
    type TestCache = Cache<Rc<u32>, Rc<u32>>;

    /// A texture whose drop the test can see.
    fn texture(made: &mut Vec<std::rc::Weak<u32>>) -> Rc<u32> {
        let t = Rc::new(made.len() as u32);
        made.push(Rc::downgrade(&t));
        t
    }

    #[test]
    fn a_buffer_shown_again_reuses_its_texture() {
        let s = scene(2);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        let mut released = Vec::new();
        let [a, b] = [0, 1].map(|i| Buffer::with_implicit(s.buffers[i].1.clone()));
        for (buffer, want) in [(&a, 0), (&b, 1), (&a, 0), (&b, 1)] {
            let t = cache
                .commit(
                    &s.surface,
                    Some(buffer),
                    false,
                    |_| Ok(texture(&mut made)),
                    &mut |b| released.push(b),
                )
                .expect("a texture");
            assert_eq!(*t, want, "each buffer keeps the texture made for it");
        }
        assert_eq!(made.len(), 2, "two buffers, two imports");
        assert!(cache.shows(&s.surface.id()));
    }

    #[test]
    fn a_replaced_buffer_is_released_and_a_shown_one_is_not() {
        let s = scene(2);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        let mut released: Vec<Buffer> = Vec::new();
        let [a, b] = [0, 1].map(|i| Buffer::with_implicit(s.buffers[i].1.clone()));
        let mut commit = |buffer: &Buffer, filled: bool, released: &mut Vec<Buffer>| {
            cache.commit(
                &s.surface,
                Some(buffer),
                filled,
                |_| Ok(texture(&mut made)),
                &mut |b| released.push(b),
            )
        };
        commit(&a, false, &mut released);
        commit(&a, true, &mut released);
        assert!(
            released.is_empty(),
            "a commit without a new buffer keeps a held"
        );
        commit(&b, false, &mut released);
        assert_eq!(released.len(), 1, "a is released once b replaces it");
        assert!(*released[0] == s.buffers[0].1);
    }

    #[test]
    fn a_refused_buffer_releases_the_held_one_and_shows_nothing() {
        let s = scene(2);
        let mut cache = TestCache::new();
        let mut released = Vec::new();
        let [a, b] = [0, 1].map(|i| Buffer::with_implicit(s.buffers[i].1.clone()));
        cache.commit(&s.surface, Some(&a), false, |_| Ok(Rc::new(0)), &mut |b| {
            released.push(b)
        });
        let t = cache.commit(
            &s.surface,
            Some(&b),
            false,
            |_| Err(Refusal::Wrap),
            &mut |b| released.push(b),
        );
        assert!(t.is_none());
        assert_eq!(released.len(), 1, "a goes even though b is copied");
        assert!(!cache.shows(&s.surface.id()), "the copy path shows b");
    }

    #[test]
    fn at_most_four_textures_stay_per_surface() {
        let s = scene(6);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        for (_, server) in &s.buffers {
            let buffer = Buffer::with_implicit(server.clone());
            cache.commit(
                &s.surface,
                Some(&buffer),
                false,
                |_| Ok(texture(&mut made)),
                &mut drop,
            );
        }
        let alive = made.iter().filter(|t| t.upgrade().is_some()).count();
        assert_eq!(alive, MAX_KEPT, "the oldest textures are dropped");
        assert!(made[0].upgrade().is_none() && made[5].upgrade().is_some());
    }

    #[test]
    fn a_destroyed_buffer_frees_its_texture_at_the_next_commit() {
        let mut s = scene(2);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        let [a, b] = [0, 1].map(|i| Buffer::with_implicit(s.buffers[i].1.clone()));
        cache.commit(
            &s.surface,
            Some(&a),
            false,
            |_| Ok(texture(&mut made)),
            &mut drop,
        );
        cache.commit(
            &s.surface,
            Some(&b),
            false,
            |_| Ok(texture(&mut made)),
            &mut drop,
        );
        s.buffers[0].0.destroy();
        s.h.roundtrip(&mut s.c);
        cache.commit(
            &s.surface,
            Some(&b),
            false,
            |_| Ok(texture(&mut made)),
            &mut drop,
        );
        assert!(made[0].upgrade().is_none(), "a's texture goes with a");
        assert!(made[1].upgrade().is_some(), "b's stays");
    }

    #[test]
    fn a_destroyed_surface_frees_everything_and_releases_its_buffer() {
        let s = scene(2);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        let mut released = Vec::new();
        let a = Buffer::with_implicit(s.buffers[0].1.clone());
        cache.commit(
            &s.surface,
            Some(&a),
            false,
            |_| Ok(texture(&mut made)),
            &mut drop,
        );
        cache.gone(&s.surface.id(), &mut |b| released.push(b));
        assert_eq!(released.len(), 1, "the held buffer is released");
        assert!(made[0].upgrade().is_none(), "no texture stays");
        assert!(!cache.shows(&s.surface.id()));
    }

    #[test]
    fn a_client_that_hangs_up_leaves_nothing() {
        let Scene {
            mut h,
            c,
            surface,
            client_surface: _client_surface,
            buffers,
        } = scene(2);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        let mut released = Vec::new();
        let a = Buffer::with_implicit(buffers[0].1.clone());
        cache.commit(
            &surface,
            Some(&a),
            false,
            |_| Ok(texture(&mut made)),
            &mut drop,
        );
        drop(a);
        let id = surface.id();
        drop(surface);
        c.hang_up();
        h.run_for(50);
        cache.prune(&mut |b| released.push(b));
        assert_eq!(released.len(), 1, "the held buffer is handed over once");
        assert!(made[0].upgrade().is_none(), "no texture stays");
        assert!(!cache.shows(&id));
    }

    #[test]
    fn turning_copies_off_drops_every_texture_and_releases_the_held_buffer() {
        let s = scene(1);
        let mut cache = TestCache::new();
        let (mut made, mut copies, mut released) = (Vec::new(), Vec::new(), Vec::new());
        let a = Buffer::with_implicit(s.buffers[0].1.clone());
        cache.commit(
            &s.surface,
            Some(&a),
            false,
            |_| Ok(texture(&mut made)),
            &mut drop,
        );
        cache.set_copy(&s.surface.id(), texture(&mut copies));
        cache.clear(&mut |b| released.push(b));
        assert_eq!(released.len(), 1, "the held buffer is released");
        assert!(made[0].upgrade().is_none(), "the wrapped texture goes");
        assert!(copies[0].upgrade().is_none(), "the surface's copy goes");
        assert!(!cache.shows(&s.surface.id()));
    }

    #[test]
    fn a_destroyed_buffer_frees_its_texture_at_prune_without_a_commit() {
        let mut s = scene(1);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        let a = Buffer::with_implicit(s.buffers[0].1.clone());
        cache.commit(
            &s.surface,
            Some(&a),
            false,
            |_| Ok(texture(&mut made)),
            &mut drop,
        );
        cache.commit(&s.surface, None, false, |_| unreachable!(), &mut drop);
        drop(a);
        s.buffers[0].0.destroy();
        s.h.roundtrip(&mut s.c);
        assert!(made[0].upgrade().is_some(), "kept until the buffer goes");
        cache.prune(&mut drop);
        assert!(made[0].upgrade().is_none(), "a's texture goes with a");
    }

    #[test]
    fn a_surface_without_a_kept_texture_drops_its_copy() {
        let s = scene(2);
        let mut cache = TestCache::new();
        let mut made = Vec::new();
        let id = s.surface.id();
        let [a, b] = [0, 1].map(|i| Buffer::with_implicit(s.buffers[i].1.clone()));
        let commit = |cache: &mut TestCache,
                      buffer: Option<&Buffer>,
                      made: &mut Vec<_>|
         -> Option<Rc<u32>> {
            cache.commit(
                &s.surface,
                buffer,
                false,
                |w| match *w == s.buffers[0].1 {
                    true => Ok(texture(made)),
                    false => Err(Refusal::NotSealed),
                },
                &mut drop,
            )
        };
        for fallback in [Some(&b), None] {
            commit(&mut cache, Some(&a), &mut made);
            let mut copies = Vec::new();
            cache.set_copy(&id, texture(&mut copies));
            commit(&mut cache, Some(&a), &mut made);
            assert!(
                cache.take_copy(&id).is_some(),
                "a commit shown through a kept texture keeps the copy"
            );
            cache.set_copy(&id, texture(&mut copies));
            commit(&mut cache, fallback, &mut made);
            assert!(
                copies[1].upgrade().is_none(),
                "the copy goes once {fallback:?} is uploaded or removed"
            );
        }
    }

    #[test]
    fn a_refused_buffer_is_tried_once_unless_over_the_budget() {
        let s = scene(2);
        let mut cache = TestCache::new();
        let [a, b] = [0, 1].map(|i| Buffer::with_implicit(s.buffers[i].1.clone()));
        let mut tries = [0, 0];
        for _ in 0..3 {
            for (i, buffer, refusal) in [(0, &a, Refusal::Wrap), (1, &b, Refusal::Budget)] {
                let shown = cache.commit(
                    &s.surface,
                    Some(buffer),
                    false,
                    |_| {
                        tries[i] += 1;
                        Err(refusal)
                    },
                    &mut drop,
                );
                assert!(shown.is_none());
            }
        }
        assert_eq!(
            tries,
            [1, 3],
            "a wrap failure is final, a full budget is not"
        );
    }

    #[test]
    fn a_buffer_attached_before_its_release_fence_stays_held() {
        let s = scene(2);
        let mut cache = TestCache::new();
        let mut pending = Pending::default();
        let mut released = Vec::new();
        let first = Buffer::with_implicit(s.buffers[0].1.clone());
        let slot = pending.park(first);
        let again = Buffer::with_implicit(s.buffers[0].1.clone());
        cache.commit(
            &s.surface,
            Some(&again),
            false,
            |_| Ok(Rc::new(0)),
            &mut drop,
        );
        cache.hold(&s.surface.id(), pending.reclaim(&again));
        assert!(
            slot.borrow().is_none(),
            "the fence finds nothing to release"
        );
        let b = Buffer::with_implicit(s.buffers[1].1.clone());
        cache.commit(&s.surface, Some(&b), false, |_| Ok(Rc::new(1)), &mut |r| {
            released.push(r)
        });
        assert_eq!(released.len(), 2, "both attaches go when b replaces them");
        pending.prune();
        assert!(pending.waiting.is_empty());
    }

    #[test]
    fn a_client_pins_at_most_its_share_and_all_together_the_budget() {
        let mut pins = Pins::new();
        pins.add(1, CLIENT_BUDGET - 10);
        assert!(pins.fits(&1, 10));
        assert!(!pins.fits(&1, 11), "past the client's share");
        assert!(pins.fits(&2, CLIENT_BUDGET), "another client has its own");
        for client in 2..=4 {
            pins.add(client, CLIENT_BUDGET);
        }
        assert!(pins.fits(&5, 10));
        assert!(!pins.fits(&5, 11), "past the total");
        pins.sub(&1, CLIENT_BUDGET - 10);
        assert!(pins.fits(&5, CLIENT_BUDGET));
        assert!(
            !pins.by.contains_key(&1),
            "an unpinned client leaves no entry"
        );
    }

    #[test]
    fn a_memfd_in_huge_pages_is_told_apart() {
        let memfd = |flags| {
            // SAFETY: plain syscall; the name is a valid C string.
            let raw = unsafe { libc::memfd_create(c"reprise-test".as_ptr(), flags) };
            // SAFETY: a non-negative `raw` is a fresh fd nothing else owns.
            (raw >= 0).then(|| unsafe { OwnedFd::from_raw_fd(raw) })
        };
        let plain = memfd(libc::MFD_CLOEXEC).expect("memfd");
        assert!(!hugetlb(plain.as_fd()));
        // A kernel without hugetlbfs makes none.
        if let Some(huge) = memfd(libc::MFD_CLOEXEC | libc::MFD_HUGETLB) {
            assert!(hugetlb(huge.as_fd()));
        }
    }
}
