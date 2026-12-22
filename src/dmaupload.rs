//! Big pictures copied into linear dma-bufs on the thread that drew them, which the renderer
//! imports as they stand: the loop neither copies the pixels nor uploads a texture.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use reprisescene::{BufferId, Prepared};
use smithay::backend::{
    allocator::{
        Allocator, Buffer, Fourcc, Modifier,
        dmabuf::Dmabuf,
        gbm::{GbmAllocator, GbmBuffer, GbmBufferFlags, GbmDevice},
    },
    renderer::{
        ImportDma, Renderer, Texture,
        element::{Id, Kind, texture::TextureRenderElement},
        gles::{GlesRenderer, GlesTexture},
    },
};
use smithay::reexports::{
    calloop::{
        LoopHandle,
        ping::{Ping, make_ping},
        timer::{TimeoutAction, Timer},
    },
    gbm::{AsRaw, BufferObject},
};
use smithay::utils::{Point, Rectangle, Size, Transform};

use crate::shmtex::{LinearFailed, linear_picture};
use crate::{
    compositor::{DeskScene, State},
    offscreen::Target,
    output::upload_scaled,
    raster::Canvas,
};

/// How long the GBM device stays open past its last picture: over the shortest slideshow interval,
/// a minute.
const IDLE: Duration = Duration::from_secs(120);

/// Fills dma-bufs off the loop on a GBM device of its own, opened on the render node for a picture
/// and closed once none was filled for [`IDLE`] ([`Uploads::close_when_idle`]). The first failure to
/// map, export or import, or to make even a small buffer, stops further tries (a driver may refuse
/// linear buffers); a picture that alone cannot be made (a size the driver refuses, padded rows that
/// cannot be narrowed, an export at the fd limit) fails for that picture alone.
#[derive(Clone)]
pub struct Uploads {
    node: PathBuf,
    /// Rows padded clear of 1 KiB pitches (`shmtex::padded_width`).
    pad_rows: bool,
    device: Arc<Mutex<Option<Device>>>,
    refused: Arc<AtomicBool>,
    /// Pinged when the device opens.
    opened: Option<Ping>,
}

struct Device {
    alloc: GbmAllocator<File>,
    used: Instant,
}

/// The side of the buffer made when one of a picture's size is refused, to tell a size the driver
/// refuses from linear buffers it refuses at all.
const PROBE: u32 = 64;

/// Why a fill failed.
#[derive(Debug)]
enum Failed {
    /// The driver makes linear buffers, but not this picture's: a refused size, a failed narrow or
    /// an export at the fd limit.
    Size(String),
    /// Anything else: no device, no linear buffer at all, the map, the stride or the export.
    Fill(String),
}

/// What [`Uploads::expire`] found.
enum Expired {
    At(Instant),
    Now(Option<Device>),
}

impl Uploads {
    /// Uploads on render node `node`, for the GL renderer named `renderer`.
    pub fn new(node: PathBuf, renderer: &str) -> Uploads {
        Uploads {
            node,
            pad_rows: crate::shmtex::pads_rows(renderer),
            device: Arc::default(),
            refused: Arc::default(),
            opened: None,
        }
    }

    /// Has `handle`'s loop close the device once it is idle; clones made from now on tell it when
    /// they open one.
    pub fn close_when_idle(&mut self, handle: &LoopHandle<'static, State>) -> io::Result<()> {
        let (ping, opened) = make_ping()?;
        let uploads = self.clone();
        let timers = handle.clone();
        let added = handle.insert_source(opened, move |_, _, _| {
            let uploads = uploads.clone();
            let timer = Timer::from_duration(IDLE);
            let armed = timers.insert_source(timer, move |_, _, state| {
                match uploads.expire(Instant::now()) {
                    Expired::At(next) => TimeoutAction::ToInstant(next),
                    Expired::Now(device) => {
                        // Off the loop: tearing the driver's context down and the trim take milliseconds.
                        state.spawn_job(move || {
                            drop(device);
                            crate::malloc::trim();
                            Box::new(|_| {})
                        });
                        TimeoutAction::Drop
                    }
                }
            });
            if let Err(e) = armed {
                log::warn!("uploads: the GBM device stays open: {}", e.error);
            }
        });
        added.map_err(|e| io::Error::other(e.error))?;
        self.opened = Some(ping);
        Ok(())
    }

    /// The device, taken out when no picture was filled for [`IDLE`] by `now`, or when to look again.
    fn expire(&self, now: Instant) -> Expired {
        let mut device = match self.device.try_lock() {
            Ok(d) => d,
            Err(TryLockError::WouldBlock) => return Expired::At(now + IDLE),
            Err(TryLockError::Poisoned(d)) => d.into_inner(),
        };
        match device.as_ref().map(|d| d.used + IDLE) {
            Some(at) if at > now => Expired::At(at),
            _ => Expired::Now(device.take()),
        }
    }

    fn open(&self) -> io::Result<Device> {
        let file = File::options().read(true).write(true).open(&self.node)?;
        let device = GbmDevice::new(file)?;
        if let Some(p) = &self.opened {
            p.ping();
        }
        Ok(Device {
            alloc: GbmAllocator::new(device, GbmBufferFlags::RENDERING),
            used: Instant::now(),
        })
    }

    /// `canvas` in a new linear ARGB8888 dma-buf; None when one cannot be made or mapped.
    pub fn fill(&self, canvas: &Canvas) -> Option<Dmabuf> {
        let (w, h) = (canvas.width, canvas.height);
        if w == 0 || h == 0 || canvas.pixels.len() != (w * h) as usize {
            return None;
        }
        if self.refused.load(Ordering::Relaxed) {
            return None;
        }
        let row = |y: usize, line: &mut [u8]| {
            let src = &canvas.pixels[y * w as usize..][..w as usize];
            // ARGB8888 is the canvas's pixels in little-endian byte order.
            for (d, p) in line.as_chunks_mut::<4>().0.iter_mut().zip(src) {
                *d = p.to_le_bytes();
            }
        };
        match self.try_fill(w, h, row) {
            Ok(d) => Some(d),
            Err(Failed::Size(e)) => {
                log::debug!("uploads: copied instead: {e}");
                None
            }
            Err(Failed::Fill(e)) => {
                refuse(&self.refused, e);
                None
            }
        }
    }

    fn try_fill(&self, w: u32, h: u32, fill: impl Fn(usize, &mut [u8])) -> Result<Dmabuf, Failed> {
        let row = w as usize * 4;
        // Held through the map and export: a GBM device is not safe to share between threads.
        let mut device = (self.device.lock()).map_err(|_| Failed::Fill("poisoned".into()))?;
        let Device { alloc, used } = match &mut *device {
            Some(d) => d,
            none => {
                let node = self.node.display();
                none.insert(
                    (self.open())
                        .map_err(|e| Failed::Fill(format!("no GBM device on {node}: {e}")))?,
                )
            }
        };
        *used = Instant::now();
        let fill_rows = |bo: &GbmBuffer| {
            // Through gbm_bo_map, not an mmap of the dma-buf: on virtio-gpu only the driver's
            // unmap carries the pixels over to the host's copy the renderer samples.
            let mut map = WriteMap::new(bo, w, h).map_err(|e| format!("map failed: {e}"))?;
            let stride = map.stride;
            let dst = map.bytes_mut();
            if stride < row || dst.len() < stride * (h as usize - 1) + row {
                return Err(format!("stride {stride} too short for {w}x{h}"));
            }
            for y in 0..h as usize {
                fill(y, &mut dst[y * stride..][..row]);
            }
            Ok(())
        };
        let made = linear_picture(alloc, (w, h), Fourcc::Argb8888, self.pad_rows, fill_rows);
        made.map(|p| p.dmabuf).map_err(|e| match e {
            LinearFailed::Alloc(e) => {
                let why = format!("no {w}x{h} buffer: {e}");
                match alloc.create_buffer(PROBE, PROBE, Fourcc::Argb8888, &[Modifier::Linear]) {
                    Ok(_) => Failed::Size(why),
                    Err(_) => Failed::Fill(why),
                }
            }
            LinearFailed::Fill(e) => Failed::Fill(e),
            LinearFailed::Picture(e) => Failed::Size(e),
        })
    }
}

/// A write-only gbm_bo_map of a buffer object's top-left `w`x`h`, unmapped on drop. gbm's own
/// `map_mut` maps read-write, which lets a driver read the buffer back before the fill.
struct WriteMap<'a> {
    bo: *mut gbm_sys::gbm_bo,
    data: *mut c_void,
    ptr: *mut u8,
    stride: usize,
    len: usize,
    _bo: PhantomData<&'a BufferObject<()>>,
}

impl<'a> WriteMap<'a> {
    fn new(bo: &'a BufferObject<()>, w: u32, h: u32) -> io::Result<WriteMap<'a>> {
        let bo = bo.as_raw() as *mut _;
        let (mut stride, mut data) = (0, ptr::null_mut());
        // SAFETY: `bo` is live for 'a and at least `w`x`h`; stride and data are out-params.
        let ptr = unsafe {
            gbm_sys::gbm_bo_map(
                bo,
                0,
                0,
                w,
                h,
                gbm_sys::gbm_bo_transfer_flags::GBM_BO_TRANSFER_WRITE,
                &mut stride,
                &mut data,
            )
        };
        if ptr.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(WriteMap {
            bo,
            data,
            ptr: ptr.cast(),
            stride: stride as usize,
            len: stride as usize * h as usize,
            _bo: PhantomData,
        })
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: gbm_bo_map returned `len` bytes at `ptr`, mapped until the drop.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for WriteMap<'_> {
    fn drop(&mut self) {
        // SAFETY: the pair of the gbm_bo_map in `new`.
        unsafe { gbm_sys::gbm_bo_unmap(self.bo, self.data) }
    }
}

fn refuse(refused: &AtomicBool, why: impl std::fmt::Display) {
    if !refused.swap(true, Ordering::Relaxed) {
        log::warn!("uploads: none from now on: {why}");
    }
}

/// The renderer's import of a filled dma-buf; a refusal stops the `Uploads` that filled it.
fn imported<T, E: std::fmt::Display>(import: Result<T, E>, refused: &AtomicBool) -> Option<T> {
    import
        .map_err(|e| refuse(refused, format_args!("import failed: {e}")))
        .ok()
}

/// A canvas made ready for a scene buffer off the loop: in a dma-buf when `Uploads` could fill
/// one (with the `Uploads`' refused flag), else copied into pixel memory. Clones share the
/// buffer.
#[derive(Clone)]
pub enum Staged {
    Dmabuf(Dmabuf, Arc<AtomicBool>),
    Memory(Prepared),
}

impl Staged {
    pub fn new(uploads: Option<&Uploads>, canvas: &Canvas) -> Staged {
        match uploads.and_then(|u| Some((u.fill(canvas)?, u.refused.clone()))) {
            Some((d, refused)) => Staged::Dmabuf(d, refused),
            None => Staged::Memory(Prepared::new(
                &canvas.pixels,
                canvas.width as i32,
                canvas.height as i32,
            )),
        }
    }

    pub fn size(&self) -> (i32, i32) {
        match self {
            Staged::Dmabuf(d, _) => {
                let s = d.size();
                (s.w, s.h)
            }
            Staged::Memory(p) => p.size(),
        }
    }

    /// Show it in `sb` at `scale`, as `upload_scaled` shows `canvas`, which it was made from
    /// and which shows instead when the renderer refuses the dma-buf. A dma-buf larger than `px`,
    /// the device pixels it covers on screen, shows as a copy of that size. Returns the texture
    /// that shows, for others to sample; None for pixel memory.
    pub fn show(
        self,
        scene: &mut DeskScene,
        renderer: Option<&mut GlesRenderer>,
        sb: BufferId,
        canvas: &Canvas,
        scale: i32,
        px: (u32, u32),
    ) -> Option<GlesTexture> {
        let scale = scale.max(1);
        let (w, h) = self.size();
        let texture = match self {
            Staged::Dmabuf(d, refused) => {
                let Some(r) = renderer else {
                    upload_scaled(scene, sb, canvas, scale);
                    return None;
                };
                let Some(t) = imported(r.import_dmabuf(&d, None), &refused) else {
                    upload_scaled(scene, sb, canvas, scale);
                    return None;
                };
                let t = shrunk(r, &t, px).unwrap_or(t);
                scene.buffer_set_texture(sb, r, t.clone());
                Some(t)
            }
            Staged::Memory(p) => {
                scene.buffer_set_prepared(sb, p);
                None
            }
        };
        scene.buffer_set_dest_size(sb, Some((w / scale, h / scale).into()));
        texture
    }
}

/// `texture` drawn once at `px`, sampled as a frame showing it there samples it; None when it has
/// that size already or the copy cannot be made.
fn shrunk(r: &mut GlesRenderer, texture: &GlesTexture, px: (u32, u32)) -> Option<GlesTexture> {
    let size = Size::from((px.0 as i32, px.1 as i32));
    let from = texture.size();
    if (from.w, from.h) == (size.w, size.h) {
        return None;
    }
    let element = TextureRenderElement::from_static_texture(
        Id::new(),
        r.context_id(),
        Point::from((0.0, 0.0)),
        texture.clone(),
        1,
        Transform::Normal,
        None,
        // Always explicit: without one, Smithay crops to the dest size.
        Some(Rectangle::from_size((from.w, from.h).into()).to_f64()),
        Some((size.w, size.h).into()),
        None,
        Kind::Unspecified,
    );
    let drawn = Target::new(r, size, 1.0).and_then(|mut t| {
        t.render(r, &[element])?;
        Ok(t.into_texture())
    });
    drawn
        .map_err(|e| log::warn!("uploads: no {}x{} copy: {e}", size.w, size.h))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::backend::{
        egl::EGLDevice,
        renderer::{Bind, ExportMem, Frame, ImportMem, Offscreen},
    };
    use smithay::reexports::calloop::EventLoop;

    #[test]
    fn a_refused_import_stops_further_fills() {
        let uploads = Uploads::new(PathBuf::from("/nonexistent/renderD128"), "");
        assert_eq!(imported(Ok::<_, &str>(7), &uploads.refused), Some(7));
        assert!(
            !uploads.refused.load(Ordering::Relaxed),
            "an import taken keeps uploads on"
        );
        assert_eq!(imported(Err::<u8, _>("refused"), &uploads.refused), None);
        assert!(
            uploads.refused.load(Ordering::Relaxed),
            "a refused import stops uploads"
        );
        assert!(uploads.fill(&Canvas::new(4, 4)).is_none());
        assert!(
            uploads.device.lock().unwrap().is_none(),
            "no GBM device is opened once uploads are stopped"
        );
    }

    #[test]
    fn a_canvas_or_its_bytes_filled_on_another_thread_read_back_through_the_renderer() {
        let Ok(mut renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let node = EGLDevice::device_for_display(renderer.egl_context().display())
            .ok()
            .and_then(|d| d.try_get_render_node().ok().flatten())
            .and_then(|n| n.dev_path());
        let Some(node) = node else {
            eprintln!("skipped: no render node");
            return;
        };
        // An odd width, so a stride other than the one written shows as sheared rows; at 253
        // pixels the padded rows are 272 wide.
        let (w, h) = (253, 5);
        let mut canvas = Canvas::new(w, h);
        for (i, p) in canvas.pixels.iter_mut().enumerate() {
            *p = 0xff00_0000 | ((i as u32 * 0x0001_0305) & 0x00ff_ffff);
        }
        let expected = canvas.pixels.clone();
        let mut dmabufs = Vec::new();
        for gl in ["", "Mesa Intel(R) Graphics"] {
            let uploads = Uploads::new(node.clone(), gl);
            assert_eq!(uploads.pad_rows, !gl.is_empty());
            let canvas = canvas.clone();
            let filled = std::thread::spawn(move || uploads.fill(&canvas));
            let Some(dmabuf) = filled.join().unwrap() else {
                assert!(gl.is_empty(), "padded rows fill where unpadded ones did");
                // A virtual GPU may refuse linear buffers: they then show as copies.
                eprintln!("skipped: no linear dma-buf");
                return;
            };
            if !gl.is_empty() {
                let stride = dmabuf.strides().next().unwrap();
                assert!(stride >= 272 * 4, "rows padded to 272 px, not {stride} B");
            }
            dmabufs.push(dmabuf);
        }
        for dmabuf in dmabufs {
            let texture = renderer.import_dmabuf(&dmabuf, None).unwrap();
            let size = texture.size();
            assert_eq!((size.w, size.h), (w as i32, h as i32));
            // Sampled as a compositor frame samples it: drawn into a target of the renderer's own.
            let mut target: GlesTexture = renderer.create_buffer(Fourcc::Argb8888, size).unwrap();
            let mut fb = renderer.bind(&mut target).unwrap();
            let out = (size.w, size.h).into();
            let mut frame = renderer.render(&mut fb, out, Transform::Normal).unwrap();
            let full = Rectangle::from_size(out);
            (frame.render_texture_at(
                &texture,
                (0, 0).into(),
                1,
                1.0,
                Transform::Normal,
                &[full],
                &[],
                1.0,
            ))
            .unwrap();
            frame.finish().unwrap().wait().unwrap();
            let mapping = renderer
                .copy_framebuffer(&fb, Rectangle::from_size(size), Fourcc::Argb8888)
                .unwrap();
            drop(fb);
            let bytes = renderer.map_texture(&mapping).unwrap();
            let read: Vec<u32> = (bytes.as_chunks::<4>().0.iter())
                .map(|b| u32::from_le_bytes(*b))
                .collect();
            assert_eq!(read, expected);
        }
    }

    #[test]
    fn the_device_closes_once_idle_and_the_next_picture_opens_another() {
        let Ok(renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let node = EGLDevice::device_for_display(renderer.egl_context().display())
            .ok()
            .and_then(|d| d.try_get_render_node().ok().flatten())
            .and_then(|n| n.dev_path());
        let Some(node) = node else {
            eprintln!("skipped: no render node");
            return;
        };
        let mut lp = EventLoop::<u32>::try_new().unwrap();
        let (ping, opened) = make_ping().unwrap();
        lp.handle()
            .insert_source(opened, |_, _, opens| *opens += 1)
            .unwrap();
        let mut opens = 0;
        let mut opens = |lp: &mut EventLoop<u32>| {
            lp.dispatch(Duration::ZERO, &mut opens).unwrap();
            opens
        };
        let mut uploads = Uploads::new(node, "");
        uploads.opened = Some(ping);
        let picture = Canvas::new(8, 8);
        if uploads.fill(&picture).is_none() {
            eprintln!("skipped: no linear dma-buf");
            return;
        }
        assert_eq!(opens(&mut lp), 1, "the loop hears of the open device");
        uploads.fill(&picture).unwrap();
        assert_eq!(opens(&mut lp), 1, "a second picture uses the same one");
        let now = Instant::now();
        let Expired::At(next) = uploads.expire(now) else {
            panic!("a device just used stays");
        };
        assert!(next > now + IDLE / 2 && next <= now + IDLE);
        assert!(matches!(uploads.expire(next), Expired::Now(Some(_))));
        assert!(uploads.device.lock().unwrap().is_none());
        assert!(uploads.fill(&picture).is_some(), "another is opened");
        assert_eq!(opens(&mut lp), 2, "and the loop hears of it");
    }

    #[test]
    fn a_size_the_driver_refuses_is_copied_and_later_pictures_still_fill() {
        let Ok(renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let node = EGLDevice::device_for_display(renderer.egl_context().display())
            .ok()
            .and_then(|d| d.try_get_render_node().ok().flatten())
            .and_then(|n| n.dev_path());
        let Some(node) = node else {
            eprintln!("skipped: no render node");
            return;
        };
        let uploads = Uploads::new(node, "");
        if uploads.fill(&Canvas::new(8, 8)).is_none() {
            eprintln!("skipped: no linear dma-buf");
            return;
        }
        if uploads.fill(&Canvas::new(1 << 17, 1)).is_some() {
            eprintln!("skipped: the driver made a buffer 131072 wide");
            return;
        }
        assert!(
            !uploads.refused.load(Ordering::Relaxed),
            "one refused size leaves uploads on"
        );
        assert!(
            uploads.fill(&Canvas::new(8, 8)).is_some(),
            "the next picture fills"
        );
    }

    #[test]
    fn a_picture_composed_at_the_next_whole_scale_shows_alike_from_a_copy_at_the_screens_size() {
        let Ok(mut r) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        for (scale, px) in [(1.25, (200, 120)), (1.5, (240, 144)), (1.75, (280, 168))] {
            let logical = (160, 96);
            let mut canvas = Canvas::new(320, 192);
            for (i, p) in canvas.pixels.iter_mut().enumerate() {
                let i = i as u32;
                *p = 0xff00_0000 | (i.wrapping_mul(2_654_435_761) >> 8);
            }
            let bytes: Vec<u8> = canvas.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
            let size = Size::from((320, 192));
            let whole = r
                .import_memory(&bytes, Fourcc::Argb8888, size, false)
                .unwrap();
            let copy = shrunk(&mut r, &whole, px).expect("a smaller copy");
            assert_eq!((copy.size().w, copy.size().h), (px.0 as i32, px.1 as i32));
            assert!(shrunk(&mut r, &copy, px).is_none(), "one its size has none");
            let mut shown = |texture: &GlesTexture| {
                let mut scene = DeskScene::new();
                let sb = scene.buffer_create(scene.root());
                scene.buffer_set_texture(sb, &r, texture.clone());
                scene.buffer_set_dest_size(sb, Some(logical.into()));
                let area = Rectangle::from_size(logical.into());
                let view = reprisescene::View::new(area, scale);
                let elements = scene.render_elements(&mut r, &view);
                let mut t = Target::new(&mut r, (px.0 as i32, px.1 as i32).into(), scale).unwrap();
                t.render(&mut r, &elements).unwrap();
                t.read(&mut r).unwrap().pixels
            };
            let (from_whole, from_copy) = (shown(&whole), shown(&copy));
            assert_ne!(from_copy[0], 0);
            assert_eq!(from_whole, from_copy, "at {scale}");
        }
    }

    #[test]
    fn a_shown_dma_buf_hands_back_the_texture_its_buffer_shows() {
        let mut scene = DeskScene::new();
        let sb = scene.buffer_create(scene.root());
        let canvas = Canvas::new(8, 4);
        let memory = Staged::new(None, &canvas);
        assert!(
            memory
                .show(&mut scene, None, sb, &canvas, 1, (8, 4))
                .is_none(),
            "a copy in pixel memory has no texture to hand back"
        );
        let Ok(mut renderer) = reprisefx::headless::renderer() else {
            reprisekit::pins::skipped("no renderer");
            return;
        };
        let node = EGLDevice::device_for_display(renderer.egl_context().display())
            .ok()
            .and_then(|d| d.try_get_render_node().ok().flatten())
            .and_then(|n| n.dev_path());
        let Some(node) = node else {
            eprintln!("skipped: no render node");
            return;
        };
        let staged = Staged::new(Some(&Uploads::new(node, "")), &canvas);
        if !matches!(staged, Staged::Dmabuf(..)) {
            eprintln!("skipped: no linear dma-buf");
            return;
        }
        let texture = staged.show(&mut scene, Some(&mut renderer), sb, &canvas, 1, (8, 4));
        let size = texture.expect("the imported dma-buf's texture").size();
        assert_eq!((size.w, size.h), (8, 4));
    }
}
