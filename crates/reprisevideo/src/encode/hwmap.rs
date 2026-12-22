//! Stream frames as encoder input: dma-bufs mapped onto the encoder's GPU or drawn into CUDA
//! frames, as NV12 in the [`colour`] YUV; the software encoder's frames go through swscale.

use super::EncodeError;
use super::colour::{self, FULL_RANGE};
use super::dmabuf::DmabufRead;
use super::probe;
use super::split::CudaViews;
use crate::stream::{
    ABGR8888, ARGB8888, DRM_FORMAT_MOD_LINEAR, Frame, FrameBuffer, Plane, XBGR8888, XRGB8888,
};
use ffmpeg::ffi;
use ffmpeg::format::Pixel;
use ffmpeg::frame;
use ffmpeg::software::scaling::Flags;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// An owned reference to an FFmpeg buffer: a device or frames context.
pub struct Ref(NonNull<ffi::AVBufferRef>);

impl Ref {
    /// Takes over `ptr`, an owned reference or null.
    fn new(ptr: *mut ffi::AVBufferRef) -> Option<Ref> {
        NonNull::new(ptr).map(Ref)
    }

    pub fn as_ptr(&self) -> *mut ffi::AVBufferRef {
        self.0.as_ptr()
    }

    /// A new reference for FFmpeg to own.
    pub fn new_ref(&self) -> *mut ffi::AVBufferRef {
        // SAFETY: `self` holds a live reference.
        unsafe { ffi::av_buffer_ref(self.as_ptr()) }
    }

    /// A second reference to the same buffer.
    pub fn try_clone(&self) -> Result<Ref, EncodeError> {
        Ref::new(self.new_ref())
            .ok_or_else(|| EncodeError("no memory for a buffer reference".into()))
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        let mut ptr = self.as_ptr();
        // SAFETY: this value's own reference, released once.
        unsafe { ffi::av_buffer_unref(&mut ptr) };
    }
}

pub(super) fn check(ret: libc::c_int, what: &str) -> Result<libc::c_int, EncodeError> {
    match ret {
        0.. => Ok(ret),
        _ => Err(EncodeError(format!("{what}: {}", ffmpeg::Error::from(ret)))),
    }
}

/// The GPU API a dma-buf reaches the encoder through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gpu {
    Vaapi,
    Vulkan,
    /// Drawn by OpenGL ES (split.rs's views) and copied into CUDA frames on the GPU.
    Cuda,
}

impl Gpu {
    fn pixel(self) -> ffi::AVPixelFormat {
        match self {
            Gpu::Vaapi => ffi::AVPixelFormat::VAAPI,
            Gpu::Vulkan => ffi::AVPixelFormat::VULKAN,
            Gpu::Cuda => ffi::AVPixelFormat::CUDA,
        }
    }

    /// The filter and options turning mapped RGB of `source` into BT.709 NV12 of `target`; naming
    /// the primaries and transfer on both sides keeps drivers from converting them or using BT.601.
    /// A `source` read from an `origin` other than its top-left is read up to its bottom right:
    /// libplacebo is told the part, VA-API reads it from each frame's crop. `swap_red_blue` has
    /// libplacebo swap the channels back where it reads them swapped ([`needs_swap`]).
    pub(super) fn to_nv12(
        self,
        origin: (u32, u32),
        source: (u32, u32),
        target: (u32, u32),
        swap_red_blue: bool,
    ) -> Result<(&'static str, CString), EncodeError> {
        let (name, mut options) = match self {
            Gpu::Vaapi => (
                "scale_vaapi",
                format!(
                    "format=nv12:out_color_matrix=bt709:out_range={}:out_color_primaries=bt709:\
                     out_color_transfer=iec61966-2-1",
                    if FULL_RANGE { "full" } else { "tv" }
                ),
            ),
            Gpu::Vulkan => (
                "libplacebo",
                format!(
                    "format=nv12:colorspace=bt709:range={}:dithering=none",
                    if FULL_RANGE { "pc" } else { "tv" }
                ),
            ),
            Gpu::Cuda => return Err(EncodeError("CUDA frames are drawn, not filtered".into())),
        };
        if target != source {
            options += &format!(":w={}:h={}", target.0, target.1);
        }
        if self == Gpu::Vulkan && origin != (0, 0) {
            let (x, y) = origin;
            let (w, h) = (source.0 - x, source.1 - y);
            options += &format!(":crop_x={x}:crop_y={y}:crop_w={w}:crop_h={h}");
        }
        if self == Gpu::Vulkan && swap_red_blue {
            let hex: String = SWAP_RED_BLUE.bytes().map(|b| format!("{b:02x}")).collect();
            options += &format!(":custom_shader_bin={hex}");
        }
        Ok((name, CString::new(options).expect("no NUL in the options")))
    }
}

/// Whether `gpu` may read frames of `sw` pixels with red and blue swapped: FFmpeg keeps
/// BGR-ordered Vulkan frames in R8G8B8A8 images, which libplacebo's import of a Vulkan frame
/// reads in the pixel format's R, G, B order. VA-API, CUDA and RGB-ordered frames read right.
pub(super) fn may_swap(gpu: Gpu, sw: ffi::AVPixelFormat) -> bool {
    gpu == Gpu::Vulkan && matches!(sw, ffi::AVPixelFormat::BGR0 | ffi::AVPixelFormat::BGRA)
}

/// Whether frames of DRM `fourcc` (of `sw` pixels) on `devices` need [`SWAP_RED_BLUE`], decided
/// per render node and format ([`Answers`]): a [`probe::test_frame`] goes through the stream's
/// own DRM map and conversion without the shader, then with it, and the first that reads the
/// pattern in place wins. Fails closed: the converter fails and the encoder is not offered
/// rather than coding wrong colours.
fn needs_swap(devices: &Devices, fourcc: u32, sw: ffi::AVPixelFormat) -> Result<bool, EncodeError> {
    if !may_swap(devices.gpu, sw) {
        return Ok(false);
    }
    ANSWERS.get((devices.node.clone(), fourcc), Instant::now, || {
        reads_right_with(devices, fourcc, sw)
    })
}

/// The red and blue checks' answers, per render node and DRM format.
static ANSWERS: LazyLock<Answers<(PathBuf, u32)>> = LazyLock::new(|| Answers::new(CHECK_WAIT));

/// When the soonest red and blue check on `node` that could not run is tried again, or one still
/// running is past its wait; None when none is pending.
pub(super) fn retry_due(node: &Path) -> Option<Instant> {
    ANSWERS.due(|(n, _)| n == node)
}

/// How long a check that could not run waits before each retry; when the try after the last
/// wait cannot run either, its error is kept.
pub const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(10)];

/// How long after a key's check started its other callers wait for it; then they fail, so a
/// hung check sends their streams to another encoder.
const CHECK_WAIT: Duration = Duration::from_secs(5);

/// Why a red and blue check gave no answer.
#[derive(Debug)]
enum Failure {
    /// The pattern arrived in place but read wrong with and without the swap, or arrived in
    /// LINEAR at other levels; kept.
    Wrong(EncodeError),
    /// The check could not run (an allocation, a busy device, an import refused, a picture that
    /// did not arrive, a panic); a converter after [`RETRY_AFTER`] tries again.
    Unchecked(EncodeError),
}

impl From<EncodeError> for Failure {
    fn from(e: EncodeError) -> Failure {
        Failure::Unchecked(e)
    }
}

/// Check answers kept per key. One check of a key runs at a time, with no lock held across it;
/// its other callers wait for it up to `wait` after it started.
struct Answers<K> {
    keys: Mutex<HashMap<K, Arc<Key>>>,
    wait: Duration,
}

#[derive(Default)]
struct Key {
    answer: Mutex<Answer>,
    /// Signalled when a check of the key ends.
    checked: Condvar,
}

impl Key {
    fn lock(&self) -> MutexGuard<'_, Answer> {
        self.answer.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct Answer {
    kept: Option<Result<bool, EncodeError>>,
    /// The last check that could not run, and when the next may.
    unchecked: Option<(EncodeError, Instant)>,
    retries: usize,
    /// When the check running now started.
    checking: Option<Instant>,
    /// How many times a caller has waited for a running check.
    #[cfg(test)]
    waits: usize,
}

impl Answer {
    /// Takes in `got`, a check's result at `now`, and answers it.
    fn settle(&mut self, got: Result<bool, Failure>, now: Instant) -> Result<bool, EncodeError> {
        self.checking = None;
        let got = match (got, RETRY_AFTER.get(self.retries)) {
            (Ok(swap), _) => Ok(swap),
            (Err(Failure::Wrong(e)), _) => Err(e),
            (Err(Failure::Unchecked(e)), Some(wait)) => {
                self.retries += 1;
                self.unchecked = Some((e.clone(), now + *wait));
                return Err(e);
            }
            (Err(Failure::Unchecked(e)), None) => Err(e),
        };
        self.kept = Some(got.clone());
        got
    }
}

/// A check of `key` that is running. Dropped without [`Running::settle`], as when the check
/// panics, it counts as a check that could not run and wakes the key's waiters.
struct Running<'a> {
    key: &'a Key,
    now: &'a dyn Fn() -> Instant,
}

impl Running<'_> {
    fn settle(self, got: Result<bool, Failure>) -> Result<bool, EncodeError> {
        let answer = self.key.lock().settle(got, (self.now)());
        self.key.checked.notify_all();
        std::mem::forget(self);
        answer
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let panicked = Failure::Unchecked(EncodeError("the check panicked".into()));
        let _ = self.key.lock().settle(Err(panicked), (self.now)());
        self.key.checked.notify_all();
    }
}

impl<K: Eq + std::hash::Hash> Answers<K> {
    fn new(wait: Duration) -> Self {
        Answers {
            keys: Mutex::default(),
            wait,
        }
    }

    /// The soonest instant a key `of` picks may answer: the retry of a check that could not run,
    /// or the deadline of one still running. None when every such key's answer is kept.
    fn due(&self, of: impl Fn(&K) -> bool) -> Option<Instant> {
        let keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        (keys.iter())
            .filter(|(k, _)| of(k))
            .filter_map(|(_, key)| match &*key.lock() {
                Answer { kept: Some(_), .. } => None,
                Answer {
                    checking: Some(started),
                    ..
                } => Some(*started + self.wait),
                Answer { unchecked, .. } => unchecked.as_ref().map(|(_, due)| *due),
            })
            .min()
    }

    /// The kept answer for `key`, else `check`'s. A check that could not run is not kept until
    /// its last try; before its retry is due, its error is answered without checking. A caller
    /// that finds the key being checked waits for that check until `wait` after its start.
    fn get(
        &self,
        key: K,
        now: impl Fn() -> Instant,
        check: impl FnOnce() -> Result<bool, Failure>,
    ) -> Result<bool, EncodeError> {
        let key = {
            let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            keys.entry(key).or_default().clone()
        };
        let mut answer = key.lock();
        if let Some(started) = answer.checking {
            let deadline = started + self.wait;
            while answer.checking.is_some() {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(EncodeError(format!(
                        "the colour check of this format has run past {} s",
                        self.wait.as_secs_f32()
                    )));
                }
                #[cfg(test)]
                {
                    answer.waits += 1;
                }
                answer = (key.checked.wait_timeout(answer, left))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
        if let Some(kept) = &answer.kept {
            return kept.clone();
        }
        if let Some((e, due)) = &answer.unchecked
            && now() < *due
        {
            return Err(e.clone());
        }
        answer.checking = Some(Instant::now());
        drop(answer);
        let running = Running {
            key: &key,
            now: &now,
        };
        running.settle(check())
    }
}

/// The first of no swap and a swap under which the probe's test frame of `fourcc` reads right:
/// in LINEAR, else in one of the driver's own modifiers when the LINEAR check cannot run.
fn reads_right_with(
    devices: &Devices,
    fourcc: u32,
    sw: ffi::AVPixelFormat,
) -> Result<bool, Failure> {
    let linear = probe::test_frame(&devices.node, fourcc, &[DRM_FORMAT_MOD_LINEAR]);
    let first = match linear
        .map_err(Failure::from)
        .and_then(|f| reads_right(devices, &f, sw, true))
    {
        Err(Failure::Unchecked(e)) => e,
        done => return done,
    };
    log::debug!("a LINEAR test frame: {first}; trying the driver's modifiers");
    let modifiers = probe::driver_modifiers(&devices.node);
    let own = match modifiers.is_empty() {
        true => Err(EncodeError(format!(
            "{}'s planes list no tiled modifier",
            devices.node.display()
        ))),
        false => probe::test_frame(&devices.node, fourcc, &modifiers),
    };
    match own
        .map_err(Failure::from)
        .and_then(|f| reads_right(devices, &f, sw, false))
    {
        Err(Failure::Unchecked(e)) => Err(Failure::Unchecked(EncodeError(format!(
            "LINEAR: {first}; the driver's modifiers: {e}"
        )))),
        done => done,
    }
}

/// How a converted test frame reads.
#[derive(Debug, PartialEq)]
enum Read {
    /// The pattern in place, with red where it has red.
    Right,
    /// The pattern in place, with red and blue traded or no colour.
    Off,
    /// The pattern's luma at another gain and offset: (x, y, the luma there) where it is off.
    Levels(u32, u32, f64),
    /// Not the pattern: it did not arrive, or arrived in the wrong layout.
    Missing,
}

/// How `nv12`, a converted [`probe::test_frame`], reads. Its luma tells the pattern from the
/// pattern with red and blue traded; then red, at the right edge, must outweigh blue in chroma.
fn read(nv12: &frame::Video) -> Result<Read, EncodeError> {
    if let Some((x, y, got)) = probe::off_pattern(nv12, false)? {
        return Ok(match probe::off_pattern(nv12, true)? {
            None => Read::Off,
            Some(_) if probe::at_other_levels(nv12)? => Read::Levels(x, y, got),
            Some(_) => Read::Missing,
        });
    }
    let (x, y) = (nv12.width() as usize - 8, nv12.height() as usize / 2);
    let at = y / 2 * nv12.stride(1) + x / 2 * 2;
    let Some(&[cb, cr]) = nv12.data(1).get(at..at + 2) else {
        return Err(EncodeError("a chroma plane short of the test frame".into()));
    };
    log::debug!("the pattern's right edge converts to Cb {cb}, Cr {cr}");
    Ok(match i32::from(cr) - i32::from(cb) >= 32 {
        true => Read::Right,
        false => Read::Off,
    })
}

/// The first of no swap and a swap under which `frame`, a [`probe::test_frame`], reads right.
/// A `linear` frame whose luma is the pattern's at another gain and offset fails for good: the
/// picture is in place, so the conversion's levels are wrong.
fn reads_right(
    devices: &Devices,
    frame: &Frame,
    sw: ffi::AVPixelFormat,
    linear: bool,
) -> Result<bool, Failure> {
    let side = frame.size;
    for swap in [false, true] {
        let mapped = frames(&devices.device, devices.gpu.pixel(), sw, side, 0)?;
        let sizes = ((0, 0), side, side);
        let mut graph = graph(&devices.device, &mapped, devices.gpu, sizes, 1, swap)?;
        let input = mapped_frame(frame, (0, 0), side, &mapped, devices.gpu)?;
        let nv12 = download(&filter(&mut graph, &input)?)?;
        match read(&nv12)? {
            Read::Right => return Ok(swap),
            Read::Off => log::debug!("the pattern reads off with the swap {swap}"),
            Read::Levels(x, y, got) if linear => {
                return Err(Failure::Wrong(EncodeError(format!(
                    "the LINEAR test frame converts with its levels off the pattern's: luma \
                     {got:.0} at ({x}, {y}), not {:.0}",
                    probe::pattern_luma_of(x, y, false)
                ))));
            }
            Read::Levels(..) | Read::Missing => {
                return Err(Failure::Unchecked(EncodeError(format!(
                    "the test frame converts to another picture with the swap {swap}"
                ))));
            }
        }
    }
    Err(Failure::Wrong(EncodeError(
        "red reads off with and without swapping red and blue".into(),
    )))
}

/// An mpv user shader for libplacebo that swaps red and blue as it reads the picture, at the
/// cost of one more full-size pass per frame.
pub(super) const SWAP_RED_BLUE: &str = "//!HOOK NATIVE\n//!BIND HOOKED\n//!DESC swap red and blue\n\
                             vec4 hook() { return HOOKED_tex(HOOKED_pos).bgra; }\n";

/// The device one encoder runs on, of the GPU behind its render node.
pub struct Devices {
    pub(super) gpu: Gpu,
    pub(super) device: Ref,
    node: PathBuf,
}

impl Devices {
    /// `gpu` on render node `node`. CUDA is found through Vulkan, which names the node's GPU.
    pub fn open(gpu: Gpu, node: &Path) -> Result<Devices, EncodeError> {
        let vulkan = || {
            derive(
                ffi::AVHWDeviceType::VULKAN,
                &create(ffi::AVHWDeviceType::DRM, node)?,
            )
        };
        let device = match gpu {
            Gpu::Vaapi => create(ffi::AVHWDeviceType::VAAPI, node)?,
            Gpu::Vulkan => vulkan()?,
            Gpu::Cuda => derive(ffi::AVHWDeviceType::CUDA, &vulkan()?)?,
        };
        Ok(Devices {
            gpu,
            device,
            node: node.to_path_buf(),
        })
    }
}

fn create(kind: ffi::AVHWDeviceType, node: &Path) -> Result<Ref, EncodeError> {
    let name = CString::new(node.as_os_str().as_bytes())
        .map_err(|_| EncodeError(format!("{}: not a device path", node.display())))?;
    let mut ptr = ptr::null_mut();
    // SAFETY: `ptr` receives an owned reference; `name` outlives the call.
    let ret =
        unsafe { ffi::av_hwdevice_ctx_create(&mut ptr, kind, name.as_ptr(), ptr::null_mut(), 0) };
    check(
        ret,
        &format!("{}: {} device", node.display(), type_name(kind)),
    )?;
    Ref::new(ptr).ok_or_else(|| EncodeError("no device".into()))
}

fn derive(kind: ffi::AVHWDeviceType, from: &Ref) -> Result<Ref, EncodeError> {
    let mut ptr = ptr::null_mut();
    // SAFETY: `ptr` receives an owned reference; `from` is a live device.
    let ret = unsafe { ffi::av_hwdevice_ctx_create_derived(&mut ptr, kind, from.as_ptr(), 0) };
    check(ret, &format!("{} device", type_name(kind)))?;
    Ref::new(ptr).ok_or_else(|| EncodeError("no device".into()))
}

fn type_name(kind: ffi::AVHWDeviceType) -> String {
    // SAFETY: FFmpeg returns a static name or null.
    let name = unsafe { ffi::av_hwdevice_get_type_name(kind) };
    match name.is_null() {
        true => format!("{kind:?}"),
        // SAFETY: a static NUL-terminated name.
        false => unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned(),
    }
}

/// A frames context of `format` frames holding `sw` pixels, with `pool` frames allocated up
/// front (none for one that only takes mapped frames).
pub(super) fn frames(
    device: &Ref,
    format: ffi::AVPixelFormat,
    sw: ffi::AVPixelFormat,
    (width, height): (u32, u32),
    pool: i32,
) -> Result<Ref, EncodeError> {
    // SAFETY: a fresh frames context on a live device, filled in before its init.
    unsafe {
        let r = Ref::new(ffi::av_hwframe_ctx_alloc(device.as_ptr()))
            .ok_or_else(|| EncodeError("no frames context".into()))?;
        let fc = (*r.as_ptr()).data as *mut ffi::AVHWFramesContext;
        (*fc).format = format;
        (*fc).sw_format = sw;
        (*fc).width = width as i32;
        (*fc).height = height as i32;
        (*fc).initial_pool_size = pool;
        check(ffi::av_hwframe_ctx_init(r.as_ptr()), "frames context")?;
        Ok(r)
    }
}

/// The pixel format of DRM `fourcc` in memory.
pub(super) fn sw_pixel(fourcc: u32) -> Result<ffi::AVPixelFormat, EncodeError> {
    match fourcc {
        XRGB8888 => Ok(ffi::AVPixelFormat::BGR0),
        ARGB8888 => Ok(ffi::AVPixelFormat::BGRA),
        XBGR8888 => Ok(ffi::AVPixelFormat::RGB0),
        ABGR8888 => Ok(ffi::AVPixelFormat::RGBA),
        _ => Err(EncodeError(format!("format {fourcc:#x} is not supported"))),
    }
}

/// The size the encoder codes for a picture of `size`: 4:2:0 needs even sides, so an odd last
/// column or row is left out.
pub fn even((w, h): (u32, u32)) -> (u32, u32) {
    (w & !1, h & !1)
}

/// A frame's descriptor and the dma-bufs it names, freed with the FFmpeg frame that holds it.
struct DrmHold {
    desc: ffi::AVDRMFrameDescriptor,
    _objects: Vec<Arc<OwnedFd>>,
}

unsafe extern "C" fn free_drm(opaque: *mut libc::c_void, _: *mut u8) {
    // SAFETY: `opaque` is the box `drm_frame` leaked for this buffer, freed once.
    drop(unsafe { Box::from_raw(opaque as *mut DrmHold) });
}

/// A DRM_PRIME frame of `size` describing a dma-buf; the frame keeps the buffers open.
pub(super) fn drm_frame(
    objects: &[Arc<OwnedFd>],
    fourcc: u32,
    modifier: u64,
    planes: &[Plane],
    (width, height): (u32, u32),
) -> Result<frame::Video, EncodeError> {
    let max = ffi::AV_DRM_MAX_PLANES.0 as usize;
    if objects.is_empty() || objects.len() > max || planes.is_empty() || planes.len() > max {
        return Err(EncodeError(format!(
            "{} buffers with {} planes do not fit a frame",
            objects.len(),
            planes.len()
        )));
    }
    if planes.iter().any(|p| p.object >= objects.len()) {
        return Err(EncodeError(
            "a plane lies outside the frame's buffers".into(),
        ));
    }
    // SAFETY: all-zero is a valid descriptor (no objects, no layers).
    let mut desc: ffi::AVDRMFrameDescriptor = unsafe { std::mem::zeroed() };
    desc.nb_objects = objects.len() as i32;
    for (slot, fd) in desc.objects.iter_mut().zip(objects) {
        // SAFETY: an lseek on an open dma-buf, which reports its size.
        let size = unsafe { libc::lseek(fd.as_raw_fd(), 0, libc::SEEK_END) };
        slot.fd = fd.as_raw_fd();
        slot.size = size.max(0) as usize;
        slot.format_modifier = modifier;
    }
    desc.nb_layers = 1;
    let layer = &mut desc.layers[0];
    layer.format = fourcc;
    layer.nb_planes = planes.len() as i32;
    for (slot, plane) in layer.planes.iter_mut().zip(planes) {
        slot.object_index = plane.object as i32;
        slot.offset = plane.offset as isize;
        slot.pitch = plane.stride as isize;
    }
    let hold = Box::into_raw(Box::new(DrmHold {
        desc,
        _objects: objects.to_vec(),
    }));
    let mut out = frame::Video::empty();
    // SAFETY: the buffer wraps the boxed descriptor and frees the box when the last frame
    // referencing it goes; the frame takes that one reference.
    unsafe {
        let data = (&raw mut (*hold).desc) as *mut u8;
        let size = std::mem::size_of::<ffi::AVDRMFrameDescriptor>();
        let buf = ffi::av_buffer_create(data, size, Some(free_drm), hold as *mut _, 0);
        if buf.is_null() {
            drop(Box::from_raw(hold));
            return Err(EncodeError("no frame buffer".into()));
        }
        let f = out.as_mut_ptr();
        (*f).format = ffi::AVPixelFormat::DRM_PRIME.0;
        (*f).width = width as i32;
        (*f).height = height as i32;
        (*f).data[0] = data;
        (*f).buf[0] = buf;
    }
    Ok(out)
}

/// Turns stream frames of one size and format into what the encoder takes, scaled to a target
/// size.
pub struct Converter {
    /// The size of the part of each frame read.
    pub size: (u32, u32),
    pub target: (u32, u32),
    pub fourcc: u32,
    /// The top-left of the part of each frame read.
    origin: (u32, u32),
    route: Route,
}

enum Route {
    /// Mapped onto the GPU and converted to NV12 there by a filter.
    Filter {
        gpu: Gpu,
        /// Frames dma-bufs are mapped to; a fresh context per converter, as a failed import
        /// downgrades its context for good.
        mapped: Ref,
        graph: ffmpeg::filter::Graph,
    },
    /// Drawn as the AVC444 main view, which is the picture in 4:2:0, into CUDA frames.
    Cuda(CudaViews),
    Cpu {
        sws: Scaler,
        out: frame::Video,
    },
}

impl Converter {
    /// A converter for frames of DRM `fourcc` read at `size` and coded at `target` (both even)
    /// and `frame_rate`, on `devices` or, without them, the CPU.
    pub fn new(
        devices: Option<&Devices>,
        fourcc: u32,
        size: (u32, u32),
        target: (u32, u32),
        frame_rate: u32,
    ) -> Result<Converter, EncodeError> {
        Converter::part(devices, fourcc, (0, 0), size, target, frame_rate)
    }

    /// A converter coding the `size` part (even) of each frame from `origin` on, unscaled. On a
    /// GPU the part is cut out there: VA-API's and Vulkan's filters read it, CUDA's views draw it.
    pub fn cropped(
        devices: Option<&Devices>,
        fourcc: u32,
        origin: (u32, u32),
        size: (u32, u32),
        frame_rate: u32,
    ) -> Result<Converter, EncodeError> {
        Converter::part(devices, fourcc, origin, size, size, frame_rate)
    }

    fn part(
        devices: Option<&Devices>,
        fourcc: u32,
        origin: (u32, u32),
        size: (u32, u32),
        target: (u32, u32),
        frame_rate: u32,
    ) -> Result<Converter, EncodeError> {
        let sw = sw_pixel(fourcc)?;
        // A GPU maps each frame up to the part's bottom right.
        let read = (origin.0 + size.0, origin.1 + size.1);
        let route = match devices {
            Some(d) if d.gpu == Gpu::Cuda => Route::Cuda(CudaViews::new(
                &d.node, &d.device, origin, size, target, target, None,
            )?),
            Some(d) => {
                let mapped = frames(&d.device, d.gpu.pixel(), sw, read, 0)?;
                let sizes = (origin, read, target);
                let swap = needs_swap(d, fourcc, sw)?;
                Route::Filter {
                    gpu: d.gpu,
                    graph: graph(&d.device, &mapped, d.gpu, sizes, frame_rate, swap)?,
                    mapped,
                }
            }
            None => {
                let to = ffi::AVPixelFormat::YUV420P;
                let sws = Scaler::new(sw, size, to, target, super::cpu_threads_for(size))?;
                // SAFETY: a live scaler.
                unsafe { to_bt709(sws.0.as_ptr()) };
                Route::Cpu {
                    sws,
                    out: frame::Video::new(Pixel::YUV420P, target.0, target.1),
                }
            }
        };
        Ok(Converter {
            size,
            target,
            fourcc,
            origin,
            route,
        })
    }

    /// Whether the part of each frame read is cut out on a GPU rather than the CPU.
    pub fn on_gpu(&self) -> bool {
        !matches!(self.route, Route::Cpu { .. })
    }

    /// The frames context the encoder's input comes from; None on the CPU.
    pub fn frames(&mut self) -> Option<*mut ffi::AVBufferRef> {
        match &mut self.route {
            Route::Cuda(views) => Some(views.frames()),
            Route::Filter { graph, .. } => {
                let mut sink = graph.get("out")?;
                // SAFETY: the sink of a configured graph; the context lives with the graph.
                Some(unsafe { ffi::av_buffersink_get_hw_frames_ctx(sink.as_mut_ptr()) })
            }
            Route::Cpu { .. } => None,
        }
    }

    /// The encoder's pixel format.
    pub fn pixel(&self) -> Pixel {
        match &self.route {
            Route::Cuda(_) => Pixel::CUDA,
            Route::Filter { gpu, .. } => Pixel::from(gpu.pixel()),
            Route::Cpu { .. } => Pixel::YUV420P,
        }
    }

    /// `frame` cropped to `self.size` and scaled to `self.target`, as the encoder takes it: NV12
    /// on the GPU or YUV 4:2:0 in memory.
    pub fn convert(&mut self, frame: &Frame) -> Result<frame::Video, EncodeError> {
        match &mut self.route {
            Route::Filter { gpu, mapped, graph } => {
                let input = mapped_frame(frame, self.origin, self.size, mapped, *gpu)?;
                filter(graph, &input)
            }
            Route::Cuda(views) => views.main(frame),
            Route::Cpu { sws, out } => {
                fresh_buffer(out)?;
                let mut scaled = Ok(());
                let (x, y) = self.origin;
                let read = (x + self.size.0, y + self.size.1);
                read_rgb(frame, read, |pixels, stride| {
                    let from = y as usize * stride as usize + x as usize * 4;
                    scaled = sws.scale(&pixels[from..], stride, out);
                })?;
                scaled?;
                let mut copy = frame::Video::empty();
                // SAFETY: `copy` is empty and takes a new reference to `out`'s buffers.
                let shared = unsafe { ffi::av_frame_ref(copy.as_mut_ptr(), out.as_ptr()) };
                check(shared, "frame reference")?;
                copy.set_color_range(colour::RANGE);
                copy.set_color_space(ffmpeg::color::Space::BT709);
                Ok(copy)
            }
        }
    }
}

/// Gives `out` a buffer of its own when a picture handed out still holds its last one; the
/// scaler overwrites all of it, so the old picture is not copied over.
fn fresh_buffer(out: &mut frame::Video) -> Result<(), EncodeError> {
    // SAFETY: `out` is a frame this converter owns; its format and size are put back before the
    // new buffer is allocated.
    unsafe {
        let f = out.as_mut_ptr();
        if ffi::av_frame_is_writable(f) != 0 {
            return Ok(());
        }
        let (format, width, height) = ((*f).format, (*f).width, (*f).height);
        ffi::av_frame_unref(f);
        ((*f).format, (*f).width, (*f).height) = (format, width, height);
        check(ffi::av_frame_get_buffer(f, 0), "frame buffer")?;
    }
    Ok(())
}

/// A bilinear swscale context, slicing each picture across its threads.
pub(super) struct Scaler(NonNull<ffi::SwsContext>);

impl Scaler {
    /// Scales `from` pixels of `size` to `to` pixels of `target` on `threads` threads; one
    /// starts no pool.
    pub(super) fn new(
        from: ffi::AVPixelFormat,
        size: (u32, u32),
        to: ffi::AVPixelFormat,
        target: (u32, u32),
        threads: usize,
    ) -> Result<Scaler, EncodeError> {
        let none = || EncodeError("colour conversion: no scaler".into());
        // SAFETY: fields of a context not yet initialized; drop frees it if the init fails.
        unsafe {
            let sws = Scaler(NonNull::new(ffi::sws_alloc_context()).ok_or_else(none)?);
            let c = sws.0.as_ptr();
            (*c).flags = (Flags::BILINEAR | Flags::ACCURATE_RND).bits() as libc::c_uint;
            (*c).threads = threads as libc::c_int;
            ((*c).src_w, (*c).src_h) = (size.0 as libc::c_int, size.1 as libc::c_int);
            ((*c).dst_w, (*c).dst_h) = (target.0 as libc::c_int, target.1 as libc::c_int);
            ((*c).src_format, (*c).dst_format) = (from.0, to.0);
            check(
                ffi::sws_init_context(c, ptr::null_mut(), ptr::null_mut()),
                "colour conversion",
            )?;
            Ok(sws)
        }
    }

    /// The picture in `pixels`, rows `stride` bytes apart, scaled into `out`, a writable frame
    /// of the target.
    pub(super) fn scale(
        &mut self,
        pixels: &[u8],
        stride: u32,
        out: &mut frame::Video,
    ) -> Result<(), EncodeError> {
        unsafe extern "C" fn borrowed(_: *mut libc::c_void, _: *mut u8) {}
        let mut src = frame::Video::empty();
        // Only sws_scale_frame slices across threads; the borrowed buffer saves it a copy.
        // SAFETY: `src` describes `pixels`, which outlive it, and its buffer frees nothing.
        unsafe {
            let (s, c) = (src.as_mut_ptr(), self.0.as_ptr());
            ((*s).format, (*s).width, (*s).height) = ((*c).src_format, (*c).src_w, (*c).src_h);
            let format = ffi::AVPixelFormat((*c).src_format);
            let row = ffi::av_image_get_linesize(format, (*c).src_w, 0).max(0) as usize;
            let last = stride as usize * ((*s).height as usize).saturating_sub(1);
            if pixels.len() < last + row {
                return Err(EncodeError("the frame is smaller than its size".into()));
            }
            (*s).data[0] = pixels.as_ptr().cast_mut();
            (*s).linesize[0] = stride as libc::c_int;
            (*s).buf[0] = ffi::av_buffer_create(
                (*s).data[0],
                pixels.len(),
                Some(borrowed),
                ptr::null_mut(),
                ffi::AV_BUFFER_FLAG_READONLY,
            );
            if (*s).buf[0].is_null() {
                return Err(EncodeError("colour conversion: no source buffer".into()));
            }
            check(
                ffi::sws_scale_frame(c, out.as_mut_ptr(), s),
                "colour conversion",
            )?;
        }
        Ok(())
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        let mut c = self.0.as_ptr();
        // SAFETY: the context this owns, freed once.
        unsafe { ffi::sws_free_context(&mut c) };
    }
}

/// Sets scaler `c` to write [`colour`]'s YUV from full-range RGB.
unsafe fn to_bt709(c: *mut ffi::SwsContext) {
    // SAFETY: the caller's live scaler; the coefficient tables are static.
    unsafe {
        let bt709 = ffi::sws_getCoefficients(ffi::SWS_CS_ITU709);
        let full = i32::from(FULL_RANGE);
        ffi::sws_setColorspaceDetails(c, bt709, 1, bt709, full, 0, 1 << 16, 1 << 16);
    }
}

/// Pictures of DRM `fourcc` scaled on the CPU to a target size, in the same format.
pub(super) struct Rescale {
    size: (u32, u32),
    sws: Scaler,
    out: frame::Video,
}

impl Rescale {
    pub(super) fn new(
        fourcc: u32,
        size: (u32, u32),
        target: (u32, u32),
    ) -> Result<Rescale, EncodeError> {
        let pixel = sw_pixel(fourcc)?;
        Ok(Rescale {
            size,
            sws: Scaler::new(pixel, size, pixel, target, super::cpu_threads_for(size))?,
            out: frame::Video::new(Pixel::from(pixel), target.0, target.1),
        })
    }

    /// [`read_rgb`] of `frame` at the source size, scaled: `f` gets the target's pixels.
    pub(super) fn read(
        &mut self,
        frame: &Frame,
        f: impl FnOnce(&[u8], u32),
    ) -> Result<(), EncodeError> {
        let Rescale { size, sws, out } = self;
        let mut scaled = Ok(());
        read_rgb(frame, *size, |pixels, stride| {
            scaled = sws.scale(pixels, stride, out);
        })?;
        scaled?;
        f(out.data(0), out.stride(0) as u32);
        Ok(())
    }
}

/// A dma-buf `frame` mapped into a `gpu` frame of `mapped` up to the bottom right of its `size`
/// part from `origin`, cropped to that part and tagged as full-range sRGB.
fn mapped_frame(
    frame: &Frame,
    origin: (u32, u32),
    size: (u32, u32),
    mapped: &Ref,
    gpu: Gpu,
) -> Result<frame::Video, EncodeError> {
    let FrameBuffer::Dmabuf {
        objects,
        fourcc,
        modifier,
        planes,
    } = &frame.buffer
    else {
        return Err(EncodeError("a shared-memory frame cannot be mapped".into()));
    };
    let read = (origin.0 + size.0, origin.1 + size.1);
    if frame.size.0 < read.0 || frame.size.1 < read.1 {
        return Err(EncodeError("the frame changed size".into()));
    }
    let drm = drm_frame(objects, *fourcc, *modifier, planes, read)?;
    let mut input = map(&drm, mapped, gpu)?;
    tag_input(&mut input);
    // SAFETY: plain fields of a frame this function owns.
    unsafe {
        let f = input.as_mut_ptr();
        ((*f).crop_left, (*f).crop_top) = (origin.0 as usize, origin.1 as usize);
    }
    Ok(input)
}

/// Tags `frame` as full-range sRGB, as the conversion graph's source takes it.
fn tag_input(frame: &mut frame::Video) {
    let (space, range) = INPUT_COLOUR;
    // SAFETY: plain fields of a frame the caller owns.
    unsafe {
        let f = frame.as_mut_ptr();
        (*f).colorspace = space;
        (*f).color_range = range;
        (*f).color_primaries = ffi::AVColorPrimaries::BT709;
        (*f).color_trc = ffi::AVColorTransferCharacteristic::IEC61966_2_1;
    }
}

/// Calls `f` with the frame's first plane and its stride, mapping a linear dma-buf for reading.
/// The plane holds at least `size`.
pub(super) fn read_rgb(
    frame: &Frame,
    (w, rows): (u32, u32),
    f: impl FnOnce(&[u8], u32),
) -> Result<(), EncodeError> {
    let short = || EncodeError("the frame is smaller than its size".into());
    match &frame.buffer {
        FrameBuffer::Shm { data, stride, .. } => {
            if *stride < w * 4 || data.len() < *stride as usize * rows as usize {
                return Err(short());
            }
            f(data, *stride);
            Ok(())
        }
        FrameBuffer::Dmabuf {
            objects,
            modifier,
            planes,
            ..
        } => {
            if *modifier != DRM_FORMAT_MOD_LINEAR {
                return Err(EncodeError(format!(
                    "modifier {modifier:#x} cannot be read by the CPU"
                )));
            }
            let Some(&plane) = planes.first() else {
                return Err(short());
            };
            let Some(fd) = objects.get(plane.object) else {
                return Err(short());
            };
            if plane.stride < w * 4 {
                return Err(short());
            }
            let len = plane.offset as usize + plane.stride as usize * rows as usize;
            let map = DmabufRead::new(fd, len)?;
            f(&map.bytes()[plane.offset as usize..], plane.stride);
            Ok(())
        }
    }
}

/// `drm` mapped into a `gpu` frame of `mapped`, without a copy.
pub(super) fn map(drm: &frame::Video, mapped: &Ref, gpu: Gpu) -> Result<frame::Video, EncodeError> {
    let mut out = frame::Video::empty();
    let flags = ffi::AV_HWFRAME_MAP_READ.0 | ffi::AV_HWFRAME_MAP_DIRECT.0;
    // SAFETY: `out` is empty and takes a new reference to `mapped`; `drm` is a DRM_PRIME
    // frame that the mapping keeps a reference to.
    unsafe {
        let o = out.as_mut_ptr();
        (*o).hw_frames_ctx = mapped.new_ref();
        (*o).format = gpu.pixel().0;
        check(
            ffi::av_hwframe_map(o, drm.as_ptr(), flags as i32),
            "dma-buf map",
        )?;
    }
    Ok(out)
}

/// The colour space and range a mapped frame is tagged with: full-range RGB.
const INPUT_COLOUR: (ffi::AVColorSpace, ffi::AVColorRange) =
    (ffi::AVColorSpace::RGB, ffi::AVColorRange::JPEG);

/// A graph from frames of `mapped` of the source size, read from an origin, through the GPU's
/// NV12 conversion to the target size on `device`.
fn graph(
    device: &Ref,
    mapped: &Ref,
    gpu: Gpu,
    (origin, (w, h), target): ((u32, u32), (u32, u32), (u32, u32)),
    frame_rate: u32,
    swap_red_blue: bool,
) -> Result<ffmpeg::filter::Graph, EncodeError> {
    let mut graph = ffmpeg::filter::Graph::new();
    let (convert, options) = gpu.to_nv12(origin, (w, h), target, swap_red_blue)?;
    let find = |name| {
        ffmpeg::filter::find(name).ok_or_else(|| EncodeError(format!("FFmpeg has no {name}")))
    };
    let (buffer, convert, sink) = (find("buffer")?, find(convert)?, find("buffersink")?);
    let (space, range) = INPUT_COLOUR;
    // SAFETY: filters allocated in `graph`, each given what it needs before its init: the
    // source its parameters (it takes its own reference to `mapped`), the conversion the
    // device to run on. Links join the three in order.
    unsafe {
        let g = graph.as_mut_ptr();
        let alloc = |filter: &ffmpeg::Filter, name: &CStr| {
            let ctx = ffi::avfilter_graph_alloc_filter(g, filter.as_ptr(), name.as_ptr());
            match ctx.is_null() {
                true => Err(EncodeError(format!("no {} filter", filter.name()))),
                false => Ok(ctx),
            }
        };
        let source = alloc(&buffer, c"in")?;
        let par = ffi::av_buffersrc_parameters_alloc();
        if par.is_null() {
            return Err(EncodeError("no source parameters".into()));
        }
        (*par).format = gpu.pixel().0;
        (*par).width = w as i32;
        (*par).height = h as i32;
        (*par).time_base = ffi::AVRational {
            num: 1,
            den: frame_rate.max(1) as i32,
        };
        (*par).sample_aspect_ratio = ffi::AVRational { num: 1, den: 1 };
        (*par).color_space = space;
        (*par).color_range = range;
        (*par).hw_frames_ctx = mapped.as_ptr();
        let ret = ffi::av_buffersrc_parameters_set(source, par);
        ffi::av_free(par as *mut _);
        check(ret, "conversion source")?;
        check(
            ffi::avfilter_init_str(source, ptr::null()),
            "conversion source",
        )?;
        let converter = alloc(&convert, c"convert")?;
        (*converter).hw_device_ctx = device.new_ref();
        check(
            ffi::avfilter_init_str(converter, options.as_ptr()),
            convert.name(),
        )?;
        let out = alloc(&sink, c"out")?;
        check(ffi::avfilter_init_str(out, ptr::null()), "conversion sink")?;
        check(
            ffi::avfilter_link(source, 0, converter, 0),
            "conversion link",
        )?;
        check(ffi::avfilter_link(converter, 0, out, 0), "conversion link")?;
    }
    graph
        .validate()
        .map_err(|e| EncodeError(format!("conversion graph: {e}")))?;
    Ok(graph)
}

fn filter(
    graph: &mut ffmpeg::filter::Graph,
    input: &frame::Video,
) -> Result<frame::Video, EncodeError> {
    let err = |e: ffmpeg::Error| EncodeError(format!("colour conversion: {e}"));
    graph
        .get("in")
        .expect("the graph's source")
        .source()
        .add(input)
        .map_err(err)?;
    let mut out = frame::Video::empty();
    graph
        .get("out")
        .expect("the graph's sink")
        .sink()
        .frame(&mut out)
        .map_err(err)?;
    Ok(out)
}

/// `hw` read back into memory, for the probe's check of a conversion.
pub fn download(hw: &frame::Video) -> Result<frame::Video, EncodeError> {
    let mut out = frame::Video::empty();
    // SAFETY: `out` is empty and receives a memory copy of `hw`.
    let copied = unsafe { ffi::av_hwframe_transfer_data(out.as_mut_ptr(), hw.as_ptr(), 0) };
    check(copied, "download")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `data`, rows `stride` bytes apart, through sws_scale on one thread.
    fn one_thread(
        (from, size): (ffi::AVPixelFormat, (u32, u32)),
        (to, target): (ffi::AVPixelFormat, (u32, u32)),
        data: &[u8],
        stride: usize,
    ) -> frame::Video {
        let (from, to) = (Pixel::from(from), Pixel::from(to));
        let flags = Flags::BILINEAR | Flags::ACCURATE_RND;
        let get = ffmpeg::software::scaling::Context::get;
        let mut sws = get(from, size.0, size.1, to, target.0, target.1, flags).unwrap();
        let mut out = frame::Video::new(to, target.0, target.1);
        // SAFETY: a live scaler; `data` holds the source rows and `out` the target's.
        unsafe {
            if to == Pixel::YUV420P {
                to_bt709(sws.as_mut_ptr());
            }
            let o = out.as_mut_ptr();
            ffi::sws_scale(
                sws.as_mut_ptr(),
                [data.as_ptr()].as_ptr(),
                [stride as libc::c_int].as_ptr(),
                0,
                size.1 as i32,
                (*o).data.as_ptr(),
                (*o).linesize.as_ptr(),
            );
        }
        out
    }

    /// Plane `i` of `f` without the padding past `bytes` a row.
    fn rows(f: &frame::Video, i: usize, bytes: usize, rows: usize) -> Vec<u8> {
        (0..rows)
            .flat_map(|r| &f.data(i)[r * f.stride(i)..][..bytes])
            .copied()
            .collect()
    }

    #[test]
    fn a_picture_handed_out_keeps_its_pixels_and_the_next_gets_its_own_buffer() {
        let size = (64, 48);
        let grey = |v: u8| Frame::detached(vec![v; 64 * 48 * 4], size, Vec::new());
        let mut converter = Converter::new(None, XRGB8888, size, size, 30).unwrap();
        let first = converter.convert(&grey(0x20)).unwrap();
        let luma = first.data(0)[0];
        let second = converter.convert(&grey(0xe0)).unwrap();
        assert_ne!(first.data(0).as_ptr(), second.data(0).as_ptr());
        assert_eq!(first.data(0)[0], luma, "the held picture is unchanged");
        assert!(second.data(0)[0] > luma);
    }

    #[test]
    fn sliced_scaling_equals_one_thread() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let (bgra, yuv) = (ffi::AVPixelFormat::BGRA, ffi::AVPixelFormat::YUV420P);
        for (size, to, target) in [
            ((322, 182), yuv, (322, 182)),
            ((1922, 1082), yuv, (1922, 1082)),
            ((322, 182), yuv, (160, 90)),
            ((321, 181), bgra, (200, 117)),
        ] {
            let stride = size.0 as usize * 4 + 16;
            let data: Vec<u8> = (0..stride * size.1 as usize)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 24) as u8
                })
                .collect();
            let want = one_thread((bgra, size), (to, target), &data, stride);
            for threads in [1, 3, 8] {
                let mut sws = Scaler::new(bgra, size, to, target, threads).unwrap();
                if to == yuv {
                    // SAFETY: a live scaler.
                    unsafe { to_bt709(sws.0.as_ptr()) };
                }
                let mut out = frame::Video::new(Pixel::from(to), target.0, target.1);
                sws.scale(&data, stride as u32, &mut out).unwrap();
                let (w, h) = (target.0 as usize, target.1 as usize);
                let planes = match to == yuv {
                    true => vec![(0, w, h), (1, w / 2, h / 2), (2, w / 2, h / 2)],
                    false => vec![(0, w * 4, h)],
                };
                for (i, bytes, n) in planes {
                    assert!(
                        rows(&out, i, bytes, n) == rows(&want, i, bytes, n),
                        "plane {i} of {size:?} to {target:?} on {threads} threads equals one thread's"
                    );
                }
            }
        }
    }

    #[test]
    fn only_vulkan_frames_of_bgr_pixels_may_need_the_swap() {
        use ffi::AVPixelFormat as F;
        for (gpu, sw, may) in [
            (Gpu::Vulkan, F::BGR0, true),
            (Gpu::Vulkan, F::BGRA, true),
            (Gpu::Vulkan, F::RGB0, false),
            (Gpu::Vulkan, F::RGBA, false),
            (Gpu::Vaapi, F::BGR0, false),
            (Gpu::Cuda, F::BGRA, false),
        ] {
            assert_eq!(may_swap(gpu, sw), may, "{gpu:?} with {sw:?}");
        }
    }

    fn unchecked(why: &str) -> Result<bool, Failure> {
        Err(Failure::Unchecked(EncodeError(why.into())))
    }

    #[test]
    fn an_answer_and_a_picture_read_wrong_both_ways_are_kept() {
        let answers = Answers::new(CHECK_WAIT);
        assert!(answers.get(1, Instant::now, || Ok(true)).unwrap());
        let again = answers.get(1, Instant::now, || panic!("checked again"));
        assert!(again.unwrap());
        let wrong = || Err(Failure::Wrong(EncodeError("wrong".into())));
        assert_eq!(answers.get(2, Instant::now, wrong).unwrap_err().0, "wrong");
        let again = answers.get(2, Instant::now, || panic!("checked again"));
        assert_eq!(again.unwrap_err().0, "wrong");
    }

    #[test]
    fn a_check_that_cannot_run_waits_before_each_retry_and_keeps_its_last_error() {
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let at = |secs| clock.set(start + Duration::from_secs(secs));
        let answers = Answers::new(CHECK_WAIT);
        let ask = |check: &dyn Fn() -> Result<bool, Failure>| {
            answers.get((), || clock.get(), check).unwrap_err().0
        };
        let waits = || -> Result<bool, Failure> { panic!("checked before the retry is due") };
        assert_eq!(ask(&|| unchecked("first")), "first");
        at(0);
        assert_eq!(ask(&waits), "first");
        at(1);
        assert_eq!(ask(&|| unchecked("second")), "second");
        at(10);
        assert_eq!(ask(&waits), "second");
        at(11);
        assert_eq!(ask(&|| unchecked("third")), "third");
        at(1000);
        assert_eq!(ask(&waits), "third", "the last try's error is kept");

        let answers = Answers::new(CHECK_WAIT);
        clock.set(start);
        let _ = answers.get((), || clock.get(), || unchecked("busy"));
        at(1);
        let later = answers.get((), || clock.get(), || Ok(false));
        assert_eq!(later.ok(), Some(false), "a retry answers");
    }

    #[test]
    fn a_key_is_answered_while_another_key_is_checked() {
        let answers = &Answers::new(CHECK_WAIT);
        let (started, on_start) = std::sync::mpsc::channel();
        let (answered, on_answer) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let first = s.spawn(move || {
                answers.get(1, Instant::now, || {
                    started.send(()).unwrap();
                    match on_answer.recv_timeout(Duration::from_secs(5)) {
                        Ok(()) => Ok(true),
                        Err(_) => unchecked("key 2 was not answered"),
                    }
                })
            });
            on_start.recv().unwrap();
            assert_eq!(answers.get(2, Instant::now, || Ok(false)).ok(), Some(false));
            let _ = answered.send(());
            let first = first.join().unwrap();
            assert!(first.is_ok(), "key 2 is answered while key 1 is checked");
        });
    }

    #[test]
    fn a_retry_is_due_only_for_a_check_that_could_not_run_and_has_tries_left() {
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let answers = Answers::new(CHECK_WAIT);
        let ask = |key, check: &dyn Fn() -> Result<bool, Failure>| {
            let _ = answers.get(key, || clock.get(), check);
        };
        ask(1, &|| Ok(true));
        ask(2, &|| Err(Failure::Wrong(EncodeError("wrong".into()))));
        assert_eq!(answers.due(|_| true), None, "every answer is kept");
        ask(3, &|| unchecked("busy"));
        let first = start + RETRY_AFTER[0];
        assert_eq!(answers.due(|_| true), Some(first));
        assert_eq!(answers.due(|&k| k != 3), None, "another key's retry");
        clock.set(first);
        ask(3, &|| unchecked("busy"));
        assert_eq!(answers.due(|_| true), Some(first + RETRY_AFTER[1]));
        clock.set(first + RETRY_AFTER[1]);
        ask(3, &|| unchecked("busy"));
        assert_eq!(answers.due(|_| true), None, "the last try's error is kept");
    }

    #[test]
    fn a_hung_check_fails_the_other_callers_of_its_key_at_its_deadline() {
        let answers = &Answers::new(Duration::from_secs(1));
        let (started, on_start) = std::sync::mpsc::channel();
        let (release, on_release) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|s| {
            let hung = s.spawn(move || {
                answers.get(1, Instant::now, || {
                    started.send(()).unwrap();
                    let _ = on_release.recv();
                    Ok(true)
                })
            });
            on_start.recv().unwrap();
            let twice = || -> Result<bool, Failure> { panic!("two checks of one key at once") };
            let waited = answers.get(1, Instant::now, twice).unwrap_err().0;
            assert!(waited.contains("run past"), "{waited}");
            let asked = Instant::now();
            assert!(answers.get(1, Instant::now, twice).is_err());
            let took = asked.elapsed();
            assert!(
                took < Duration::from_millis(500),
                "a caller after the deadline: {took:?}"
            );
            assert_eq!(answers.get(2, Instant::now, || Ok(false)).ok(), Some(false));
            let due = answers
                .due(|&k| k == 1)
                .expect("a running check is pending");
            assert!(due <= asked, "due at the check's deadline");
            release.send(()).unwrap();
            assert_eq!(hung.join().unwrap().ok(), Some(true));
        });
        assert_eq!(answers.due(|_| true), None, "an answer is kept");
        let kept = answers.get(1, Instant::now, || panic!("checked again"));
        assert_eq!(
            kept.ok(),
            Some(true),
            "the answer of the check that ended late is kept"
        );
    }

    #[test]
    fn a_check_that_panics_wakes_its_waiters_and_counts_as_a_try() {
        let answers = &Answers::new(Duration::from_secs(30));
        let (started, on_start) = std::sync::mpsc::channel();
        let (go, on_go) = std::sync::mpsc::channel::<()>();
        std::thread::scope(|s| {
            let panicking = s.spawn(move || {
                answers.get(1, Instant::now, || {
                    started.send(()).unwrap();
                    let _ = on_go.recv();
                    panic!("a check that panics")
                })
            });
            on_start.recv().unwrap();
            let waiter = s.spawn(move || {
                answers.get(1, Instant::now, || {
                    panic!("checked before the retry is due")
                })
            });
            let key = answers.keys.lock().unwrap()[&1].clone();
            let parked = Instant::now() + Duration::from_secs(10);
            while key.lock().waits == 0 {
                assert!(Instant::now() < parked, "the waiter never waited");
                std::thread::yield_now();
            }
            go.send(()).unwrap();
            assert!(panicking.join().is_err());
            assert_eq!(waiter.join().unwrap().unwrap_err().0, "the check panicked");
        });
        let due = Instant::now() + RETRY_AFTER[0];
        assert_eq!(
            answers.get(1, || due, || Ok(true)).ok(),
            Some(true),
            "a retry answers"
        );
    }

    /// The test pattern converted to NV12, with red and blue traded when `traded`, and its
    /// chroma neutral when not `coloured`.
    fn converted_pattern(traded: bool, coloured: bool) -> frame::Video {
        let side = probe::TEST_SIDE as usize;
        let mut nv12 = frame::Video::new(Pixel::NV12, side as u32, side as u32);
        let yuv = |x: usize, y: usize| {
            let (r, g) = ((x as u8), (y as u8));
            match traded {
                false => colour::yuv(r, g, 128),
                true => colour::yuv(128, g, r),
            }
        };
        let stride = nv12.stride(0);
        for y in 0..side {
            for x in 0..side {
                nv12.data_mut(0)[y * stride + x] = yuv(x, y)[0];
            }
        }
        let stride = nv12.stride(1);
        for y in 0..side / 2 {
            for x in 0..side / 2 {
                let [_, cb, cr] = yuv(x * 2, y * 2);
                let at = y * stride + x * 2;
                let chroma = if coloured { [cb, cr] } else { [128, 128] };
                nv12.data_mut(1)[at..at + 2].copy_from_slice(&chroma);
            }
        }
        nv12
    }

    #[test]
    fn a_test_frame_reads_right_only_with_the_pattern_in_place_and_red_where_it_has_red() {
        assert_eq!(read(&converted_pattern(false, true)).unwrap(), Read::Right);
        assert_eq!(read(&converted_pattern(true, true)).unwrap(), Read::Off);
        let grey = converted_pattern(false, false);
        assert_eq!(read(&grey).unwrap(), Read::Off, "no colour");
        let mut blank = converted_pattern(false, true);
        blank.data_mut(0).fill(0);
        assert_eq!(read(&blank).unwrap(), Read::Missing, "no picture");
        let mut shifted = converted_pattern(false, true);
        let stride = shifted.stride(0);
        shifted.data_mut(0).rotate_left(stride / 2);
        assert_eq!(read(&shifted).unwrap(), Read::Missing, "another layout");
        let mut stretched = converted_pattern(false, true);
        for y in stretched.data_mut(0) {
            *y = ((f64::from(*y) - 16.0) * 255.0 / 219.0).clamp(0.0, 255.0) as u8;
        }
        let read_stretched = read(&stretched).unwrap();
        let mut tiled = converted_pattern(false, true);
        let (side, stride) = (probe::TEST_SIDE as usize, tiled.stride(0));
        let linear: Vec<u8> = (0..side)
            .flat_map(|y| tiled.data(0)[y * stride..y * stride + side].to_vec())
            .collect();
        // The LINEAR rows read as Y-tiled: 128-byte by 32-row tiles of 16-byte columns.
        for y in 0..side {
            for x in 0..side {
                let tile = (y / 32) * (side / 128) + x / 128;
                let at = tile * 4096 + (x % 128) / 16 * 512 + (y % 32) * 16 + x % 16;
                tiled.data_mut(0)[y * stride + x] = linear[at];
            }
        }
        assert_eq!(
            read(&tiled).unwrap(),
            Read::Missing,
            "a LINEAR picture read as Y-tiled"
        );
        assert!(
            matches!(read_stretched, Read::Levels(..)),
            "luma at other levels: {read_stretched:?}"
        );
    }

    /// `picture` copied into a new frame of `frames`, tagged as the conversion's input.
    fn upload(picture: &frame::Video, frames: &Ref) -> Result<frame::Video, EncodeError> {
        let mut out = frame::Video::empty();
        // SAFETY: `out` is empty and receives a frame of the live context `frames`, then a copy of
        // `picture`, which matches that context's format and size.
        unsafe {
            let got = ffi::av_hwframe_get_buffer(frames.as_ptr(), out.as_mut_ptr(), 0);
            check(got, "upload frame")?;
            let copied = ffi::av_hwframe_transfer_data(out.as_mut_ptr(), picture.as_ptr(), 0);
            check(copied, "upload")?;
        }
        tag_input(&mut out);
        Ok(out)
    }

    #[test]
    #[ignore = "needs a Vulkan device, lavapipe will do, and FFmpeg's libplacebo filter"]
    fn the_swap_shader_trades_red_for_blue() {
        let mut ptr = ptr::null_mut();
        let kind = ffi::AVHWDeviceType::VULKAN;
        // SAFETY: `ptr` receives an owned reference to the first Vulkan device.
        let ret =
            unsafe { ffi::av_hwdevice_ctx_create(&mut ptr, kind, ptr::null(), ptr::null_mut(), 0) };
        let Some(device) = Ref::new(ptr).filter(|_| ret >= 0) else {
            eprintln!("skipped: no Vulkan device ({})", ffmpeg::Error::from(ret));
            return;
        };
        let (gpu, size) = (Gpu::Vulkan, (64, 32));
        let mut picture = frame::Video::new(Pixel::BGRZ, size.0, size.1);
        let stride = picture.stride(0);
        for row in picture.data_mut(0).chunks_mut(stride) {
            let (pixels, _) = row[..size.0 as usize * 4].as_chunks_mut();
            let (red, blue) = pixels.split_at_mut(size.0 as usize / 2);
            red.fill([0, 0, 255, 255]);
            blue.fill([255, 0, 0, 255]);
        }
        let halves = |swap| {
            let uploads = frames(&device, gpu.pixel(), ffi::AVPixelFormat::BGR0, size, 1).unwrap();
            let sizes = ((0, 0), size, size);
            let mut graph = graph(&device, &uploads, gpu, sizes, 30, swap).unwrap();
            let input = upload(&picture, &uploads).unwrap();
            let nv12 = download(&filter(&mut graph, &input).unwrap()).unwrap();
            let chroma = |x: usize| {
                let at = 8 * nv12.stride(1) + x / 2 * 2;
                (nv12.data(1)[at], nv12.data(1)[at + 1])
            };
            (chroma(16), chroma(48))
        };
        let ((left, right), (swapped_left, swapped_right)) = (halves(false), halves(true));
        assert_ne!(left, right, "red and blue convert to different chroma");
        assert_eq!(
            (swapped_left, swapped_right),
            (right, left),
            "the shader gives each half the other's chroma"
        );
    }
}
