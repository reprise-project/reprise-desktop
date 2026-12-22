//! `libreprise_encode_jxl.so`: JPEG XL encoding through libjxl, behind one C entry
//! ([`reprise_encode_jxl_v3`]) that reprise-encode looks up after loading it.

mod allocbudget;

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ptr::null;

use jpegxl_rs::memory::MemoryManager;
use jpegxl_rs::parallel::ParallelRunner as _;
use jpegxl_sys::common::memory_manager::{JpegxlAllocFunc, JpegxlFreeFunc};
use jpegxl_sys::common::types::{JxlBool, JxlDataType, JxlEndianness, JxlPixelFormat};
use jpegxl_sys::encoder::encode::{
    self as enc, JxlEncoderFrameSettingId as FrameSetting, JxlEncoderStatus as Status,
};

use allocbudget::Budget;

/// `[screenshot] jxl_lossless`, `jxl_quality` and `jxl_effort`.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub lossless: bool,
    pub quality: u8,
    pub effort: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failed {
    /// libjxl asked for more than the budget.
    Memory,
    Codec(String),
}

/// The return values of [`reprise_encode_jxl_v3`], which are reprise-encode's reply bytes.
pub const FILE: u8 = 0;
pub const MEMORY: u8 = 1;
pub const CODEC: u8 = 2;
pub const UNTAGGED: u8 = 4;

/// Encodes `w` by `h` pixels at `px`, 8-bit RGB (`channels` 3) or RGB and straight alpha
/// (`channels` 4), in the RGB ICC profile of `profile_len` bytes at `profile` (sRGB when 0), with
/// at most `budget` bytes of libjxl memory on `threads` workers. Returns [`FILE`] after passing the
/// file to `sink`, [`UNTAGGED`] after passing one without the profile, which libjxl refused,
/// [`MEMORY`] past the budget, or [`CODEC`] after passing libjxl's error text to `sink`. `sink` is
/// called at most once, with `ctx`.
///
/// # Safety
/// `px` points to `w * h * channels` readable bytes and `profile` to `profile_len`; `sink` is safe
/// to call with `ctx` and a live slice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn reprise_encode_jxl_v3(
    px: *const u8,
    channels: u32,
    w: u32,
    h: u32,
    lossless: bool,
    quality: u8,
    effort: u8,
    profile: *const u8,
    profile_len: usize,
    budget: u64,
    threads: u32,
    sink: unsafe extern "C" fn(ctx: *mut c_void, bytes: *const u8, len: usize),
    ctx: *mut c_void,
) -> u8 {
    let encoded = if channels == 3 || channels == 4 {
        let Some(len) = (w as usize * h as usize).checked_mul(channels as usize) else {
            return MEMORY;
        };
        // SAFETY: the caller's.
        let px = unsafe { std::slice::from_raw_parts(px, len) };
        let profile = match profile_len {
            0 => &[][..],
            // SAFETY: the caller's.
            n => unsafe { std::slice::from_raw_parts(profile, n) },
        };
        let s = Settings {
            lossless,
            quality,
            effort,
        };
        let budget = usize::try_from(budget).unwrap_or(usize::MAX);
        let pic = Picture {
            px,
            channels,
            w,
            h,
            profile,
        };
        std::panic::catch_unwind(|| match encode(pic, s, budget, threads as usize) {
            // libjxl may fail on the profile as it is set or as the pixels are converted from it.
            Err(Failed::Codec(_)) if profile_len > 0 => {
                let plain = Picture {
                    profile: &[],
                    ..pic
                };
                encode(plain, s, budget, threads as usize).map(|file| (UNTAGGED, file))
            }
            coded => coded.map(|file| (FILE, file)),
        })
        .unwrap_or_else(|_| Err(Failed::Codec("the JPEG XL encoder panicked".into())))
    } else {
        Err(Failed::Codec(format!("no pixels of {channels} channels")))
    };
    let (code, bytes) = match &encoded {
        Ok((code, file)) => (*code, file.as_slice()),
        Err(Failed::Memory) => return MEMORY,
        Err(Failed::Codec(why)) => (CODEC, why.as_bytes()),
    };
    // SAFETY: the caller's; bytes is live for the call.
    unsafe { sink(ctx, bytes.as_ptr(), bytes.len()) };
    code
}

/// libjxl's allocations counted against a [`Budget`].
#[repr(transparent)]
struct Capped(Budget);

impl MemoryManager for Capped {
    fn alloc(&self) -> JpegxlAllocFunc {
        allocbudget::alloc
    }

    fn free(&self) -> JpegxlFreeFunc {
        allocbudget::free
    }
}

/// `w` by `h` 8-bit pixels of 3 (RGB) or 4 (RGB and straight alpha) channels, row by row.
#[derive(Clone, Copy, Debug)]
pub struct Picture<'a> {
    pub px: &'a [u8],
    pub channels: u32,
    pub w: u32,
    pub h: u32,
    /// The RGB ICC profile the pixels are in, empty for sRGB.
    pub profile: &'a [u8],
}

/// `pic` as a JPEG XL, with libjxl holding at most `budget` bytes.
pub fn encode(pic: Picture, s: Settings, budget: usize, threads: usize) -> Result<Vec<u8>, Failed> {
    let capped = Capped(Budget::new(budget));
    encode_through(pic, s, threads, &capped, || capped.0.refused()).map_err(|e| {
        match capped.0.refused() {
            true => Failed::Memory,
            false => e,
        }
    })
}

/// A libjxl encoder, destroyed with this.
struct Encoder(*mut enc::JxlEncoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: the encoder is live and nothing uses it after this.
        unsafe { enc::JxlEncoderDestroy(self.0) };
    }
}

impl Encoder {
    /// Err naming the call `what` when its status is not success.
    fn ok(&self, status: Status, what: &str) -> Result<(), Failed> {
        if status == Status::Success {
            return Ok(());
        }
        // SAFETY: the encoder is live.
        let why = unsafe { enc::JxlEncoderGetError(self.0) };
        Err(Failed::Codec(format!("libjxl refused {what}: {why:?}")))
    }
}

/// The encode with libjxl allocating through `memory`, which says whether it `refused` a request.
/// libjxl's own API, as jpegxl-rs's encoder takes no ICC profile.
fn encode_through(
    pic: Picture,
    s: Settings,
    threads: usize,
    memory: &dyn MemoryManager,
    refused: impl Fn() -> bool,
) -> Result<Vec<u8>, Failed> {
    let none = || Failed::Codec("libjxl made no encoder".into());
    let runner = jpegxl_rs::ThreadsRunner::new(Some(memory), Some(threads)).ok_or_else(none)?;
    let format = JxlPixelFormat {
        num_channels: pic.channels,
        data_type: JxlDataType::Uint8,
        endianness: JxlEndianness::Native,
        align: 0,
    };
    let has_alpha = pic.channels == 4;
    // SAFETY: every pointer handed over is live for its call. `e` is dropped before the runner and
    // `memory`, which it uses.
    unsafe {
        let e = enc::JxlEncoderCreate(&memory.manager());
        if e.is_null() {
            return Err(none());
        }
        let e = Encoder(e);
        let settings = enc::JxlEncoderFrameSettingsCreate(e.0, null());
        // A refused allocation leaves null settings, which libjxl's setters do not take.
        if settings.is_null() || refused() {
            return Err(none());
        }
        let set = enc::JxlEncoderSetParallelRunner(e.0, runner.runner(), runner.as_opaque_ptr());
        e.ok(set, "the threads")?;
        let mut info = MaybeUninit::uninit();
        enc::JxlEncoderInitBasicInfo(info.as_mut_ptr());
        let mut info = info.assume_init();
        (info.xsize, info.ysize) = (pic.w, pic.h);
        info.bits_per_sample = 8;
        info.num_extra_channels = has_alpha.into();
        info.alpha_bits = if has_alpha { 8 } else { 0 };
        // libjxl refuses a lossless frame unless the original colour profile is kept.
        info.uses_original_profile = s.lossless.into();
        e.ok(
            enc::JxlEncoderSetBasicInfo(e.0, &info),
            "the picture's size",
        )?;
        if !pic.profile.is_empty() {
            let set = enc::JxlEncoderSetICCProfile(e.0, pic.profile.as_ptr(), pic.profile.len());
            e.ok(set, "the color profile")?;
        }
        let effort = i64::from(s.effort.clamp(1, 9));
        let set = enc::JxlEncoderFrameSettingsSetOption(settings, FrameSetting::Effort, effort);
        e.ok(set, "the effort")?;
        let set = match s.lossless {
            true => enc::JxlEncoderSetFrameLossless(settings, JxlBool::True),
            false => {
                // Quality 100 is distance 0, which libjxl's lossy (XYB) path does not take.
                let quality = f32::from(s.quality.clamp(1, 99));
                let distance = enc::JxlEncoderDistanceFromQuality(quality);
                enc::JxlEncoderSetFrameDistance(settings, distance)
            }
        };
        e.ok(set, "the quality")?;
        let px = pic.px;
        let added = enc::JxlEncoderAddImageFrame(settings, &format, px.as_ptr().cast(), px.len());
        e.ok(added, "the picture")?;
        enc::JxlEncoderCloseInput(e.0);
        let mut out = vec![0u8; 512 << 10];
        let mut done = 0;
        loop {
            let mut next = out[done..].as_mut_ptr();
            let mut room = out.len() - done;
            let status = enc::JxlEncoderProcessOutput(e.0, &mut next, &mut room);
            done = out.len() - room;
            if status != Status::NeedMoreOutput {
                e.ok(status, "to encode")?;
                out.truncate(done);
                return Ok(out);
            }
            out.resize(out.len() * 2, 0);
        }
    }
}

#[cfg(test)]
#[path = "../../apps/decode/src/pictures.rs"]
mod pictures;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn test_rgb(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 4) as u8, (y * 5) as u8, (((x ^ y) * 3) & 0xff) as u8]
            })
            .collect()
    }

    fn three(px: &[u8], w: u32, h: u32) -> Picture<'_> {
        Picture {
            px,
            channels: 3,
            w,
            h,
            profile: &[],
        }
    }

    const LOSSLESS: Settings = Settings {
        lossless: true,
        quality: 90,
        effort: 7,
    };

    fn lossy(quality: u8) -> Settings {
        Settings {
            lossless: false,
            quality,
            effort: 1,
        }
    }

    #[test]
    fn a_lossless_jxl_keeps_every_pixel() {
        let rgb = test_rgb(64, 48);
        let bytes = encode(three(&rgb, 64, 48), LOSSLESS, 256 << 20, 2).unwrap();
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat {
                num_channels: 3,
                ..Default::default()
            })
            .build()
            .unwrap();
        let (meta, px) = dec.decode_with::<u8>(&bytes).unwrap();
        assert_eq!((meta.width, meta.height), (64, 48));
        assert_eq!(px, rgb);
    }

    #[test]
    fn a_lossless_jxl_of_rgba_keeps_every_pixel_and_its_alpha() {
        let rgba: Vec<u8> = (test_rgb(64, 48).chunks(3).enumerate())
            .flat_map(|(i, p)| [p[0], p[1], p[2], (i * 7) as u8])
            .collect();
        let pic = Picture {
            px: &rgba,
            channels: 4,
            w: 64,
            h: 48,
            profile: &[],
        };
        let bytes = encode(pic, LOSSLESS, 256 << 20, 2).unwrap();
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat {
                num_channels: 4,
                ..Default::default()
            })
            .build()
            .unwrap();
        let (meta, px) = dec.decode_with::<u8>(&bytes).unwrap();
        assert!(meta.has_alpha_channel);
        assert_eq!(px, rgba);
    }

    #[test]
    fn a_lossless_jxl_holds_its_profile_byte_for_byte_and_its_pixels_unturned() {
        let rgb = test_rgb(64, 48);
        let icc = crate::pictures::tabled_srgb_icc();
        let tagged = Picture {
            profile: &icc,
            ..three(&rgb, 64, 48)
        };
        let bytes = encode(tagged, LOSSLESS, 256 << 20, 2).unwrap();
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat {
                num_channels: 3,
                ..Default::default()
            })
            .icc_profile(true)
            .build()
            .unwrap();
        let (meta, px) = dec.decode_with::<u8>(&bytes).unwrap();
        assert_eq!(px, rgb);
        assert_eq!(meta.icc_profile, Some(icc.clone()));
        assert!(encode(tagged, lossy(90), 256 << 20, 2).is_ok());
        let broken = Picture {
            profile: &icc[..200],
            ..tagged
        };
        let refused = encode(broken, LOSSLESS, 256 << 20, 2);
        assert!(matches!(refused, Err(Failed::Codec(_))), "cut short");
    }

    #[test]
    fn a_lossy_jxl_at_quality_100_saves_at_99() {
        let rgb = test_rgb(64, 48);
        let at = |q| encode(three(&rgb, 64, 48), lossy(q), 256 << 20, 2).unwrap();
        assert_eq!(at(100), at(99));
        assert_ne!(at(99), at(90));
    }

    #[test]
    fn a_jxl_encode_past_its_memory_budget_fails_as_memory() {
        let rgb = test_rgb(256, 256);
        assert!(encode(three(&rgb, 256, 256), lossy(90), 256 << 20, 2).is_ok());
        assert_eq!(
            encode(three(&rgb, 256, 256), lossy(90), 1 << 20, 2),
            Err(Failed::Memory)
        );
    }

    #[test]
    fn the_c_entry_passes_the_file_or_the_error_to_its_sink() {
        unsafe extern "C" fn collect(ctx: *mut c_void, bytes: *const u8, len: usize) {
            // SAFETY: ctx is the Vec below and the entry passes `len` live bytes.
            unsafe {
                (*ctx.cast::<Vec<u8>>()).extend_from_slice(std::slice::from_raw_parts(bytes, len))
            };
        }
        let rgb = test_rgb(64, 48);
        let icc = crate::pictures::tabled_srgb_icc();
        let call = |channels, profile: &[u8], budget| {
            let mut out: Vec<u8> = Vec::new();
            // SAFETY: rgb holds 64 * 48 * 3 bytes, all a call of 3 channels reads, a call of
            // another count reads none, and `out` outlives the call.
            let code = unsafe {
                reprise_encode_jxl_v3(
                    rgb.as_ptr(),
                    channels,
                    64,
                    48,
                    false,
                    90,
                    1,
                    profile.as_ptr(),
                    profile.len(),
                    budget,
                    2,
                    collect,
                    (&raw mut out).cast(),
                )
            };
            (code, out)
        };
        let (code, file) = call(3, &[], 256 << 20);
        assert_eq!(code, FILE);
        assert!(file.starts_with(&[0xff, 0x0a]));
        assert_eq!(call(3, &icc, 256 << 20).0, FILE);
        assert_eq!(
            call(3, &icc[..200], 256 << 20),
            (UNTAGGED, file),
            "coded again without the profile libjxl refused"
        );
        // The header and the white point alone: its table's other tags get names of no meaning.
        let mut curveless = icc.clone();
        for tag in curveless[132..216].as_chunks_mut::<12>().0 {
            if tag[..4] != *b"wtpt" {
                tag[0] = b'x';
            }
        }
        assert_eq!(
            call(3, &curveless, 256 << 20),
            (UNTAGGED, call(3, &[], 256 << 20).1),
            "coded again without the profile that has no curves"
        );
        assert_eq!(call(3, &[], 4096), (MEMORY, Vec::new()));
        assert_eq!(call(3, &icc, 4096), (MEMORY, Vec::new()));
        assert_eq!(
            call(5, &[], 256 << 20),
            (CODEC, b"no pixels of 5 channels".to_vec())
        );
    }

    /// Refuses allocation number `nth` (from 0) and hands every other to malloc.
    struct FailAt {
        nth: usize,
        seen: AtomicUsize,
    }

    impl FailAt {
        fn new(nth: usize) -> FailAt {
            FailAt {
                nth,
                seen: AtomicUsize::new(0),
            }
        }

        fn refused(&self) -> bool {
            self.seen.load(Ordering::Relaxed) > self.nth
        }
    }

    unsafe extern "C-unwind" fn fail_at_alloc(opaque: *mut c_void, size: usize) -> *mut c_void {
        // SAFETY: libjxl passes back the `FailAt` its manager points to.
        let f = unsafe { &*opaque.cast::<FailAt>() };
        if f.seen.fetch_add(1, Ordering::Relaxed) == f.nth {
            return std::ptr::null_mut();
        }
        // SAFETY: plain malloc; libjxl frees it through `fail_at_free`.
        unsafe { libc::malloc(size) }
    }

    unsafe extern "C-unwind" fn fail_at_free(_: *mut c_void, address: *mut c_void) {
        // SAFETY: `address` is null or came from `fail_at_alloc`'s malloc.
        unsafe { libc::free(address) }
    }

    impl MemoryManager for FailAt {
        fn alloc(&self) -> JpegxlAllocFunc {
            fail_at_alloc
        }

        fn free(&self) -> JpegxlFreeFunc {
            fail_at_free
        }
    }

    /// The encodes the refusal sweeps run: lossy and lossless at each of `efforts`, on a picture
    /// two groups wide.
    fn sweep_shots(efforts: &[u8]) -> impl Iterator<Item = Settings> {
        efforts.iter().flat_map(|&effort| {
            [false, true].map(|lossless| Settings {
                lossless,
                quality: 90,
                effort,
            })
        })
    }

    const SWEEP: (u32, u32) = (272, 40);
    /// The sweeps' encoder threads, fixed: the memory an encode needs grows with them.
    const SWEEP_THREADS: usize = 2;

    #[test]
    fn a_jxl_encode_at_effort_3_refused_any_one_allocation_fails_without_aborting() {
        refuse_each_allocation(&[3]);
    }

    #[test]
    #[ignore = "about 40 s on two cores: lossy effort 9 makes 755 allocations, each a fresh encode"]
    fn a_jxl_encode_refused_any_one_allocation_fails_without_aborting() {
        refuse_each_allocation(&[3, 9]);
    }

    fn refuse_each_allocation(efforts: &[u8]) {
        let (w, h) = SWEEP;
        let rgb = test_rgb(w, h);
        for s in sweep_shots(efforts) {
            let all = FailAt::new(usize::MAX);
            encode_through(three(&rgb, w, h), s, SWEEP_THREADS, &all, || all.refused()).unwrap();
            let count = all.seen.load(Ordering::Relaxed);
            for nth in 0..count {
                let one = FailAt::new(nth);
                // libjxl goes on without some allocations; what it then gives must still decode.
                if let Ok(file) =
                    encode_through(three(&rgb, w, h), s, SWEEP_THREADS, &one, || one.refused())
                {
                    let dec = jpegxl_rs::decoder_builder().build().unwrap();
                    let (meta, _) = dec.decode_with::<u8>(&file).unwrap_or_else(|e| {
                        panic!("allocation {nth} of {count} refused: {e}, {s:?}")
                    });
                    assert_eq!((meta.width, meta.height), (w, h));
                }
            }
        }
    }

    #[test]
    fn a_jxl_encode_short_of_its_budget_anywhere_fails_as_memory() {
        let (w, h) = SWEEP;
        let rgb = test_rgb(w, h);
        for s in sweep_shots(&[3, 9]) {
            let mut refused = 0;
            // The sweep stops at the first budget that suffices: larger ones repeat whole encodes.
            for budget in (0..64 << 20).step_by(16 << 10) {
                match encode(three(&rgb, w, h), s, budget, SWEEP_THREADS) {
                    Ok(_) => break,
                    Err(Failed::Memory) => refused += 1,
                    Err(e) => panic!("{e:?} at a budget of {budget}: {s:?}"),
                }
            }
            assert!(refused > 20, "{refused} budgets short: {s:?}");
            for budget in [64 << 20, 1 << 30] {
                assert!(
                    encode(three(&rgb, w, h), s, budget, SWEEP_THREADS).is_ok(),
                    "{budget}: {s:?}"
                );
            }
        }
    }
}
