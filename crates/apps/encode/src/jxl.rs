//! JPEG XL encoding through libjxl's own API, as jpegxl-rs's encoder takes no ICC profile.

use std::mem::MaybeUninit;
use std::ptr::null;

use jpegxl_rs::memory::MemoryManager;
use jpegxl_rs::parallel::ParallelRunner as _;
use jpegxl_sys::common::memory_manager::{JpegxlAllocFunc, JpegxlFreeFunc};
use jpegxl_sys::common::types::{JxlBool, JxlDataType, JxlEndianness, JxlPixelFormat};
use jpegxl_sys::encoder::encode::{
    self as enc, JxlEncoderFrameSettingId as FrameSetting, JxlEncoderStatus as Status,
};

use reprise_encode_protocol::{Jxl, Reply};

use crate::allocbudget::{self, Budget};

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

/// `pic` as a JPEG XL, with libjxl holding at most `budget` bytes, or the reply why not.
pub fn encode(pic: Picture, s: Jxl, budget: usize, threads: usize) -> Result<Vec<u8>, Reply> {
    let capped = Capped(Budget::new(budget));
    encode_through(pic, s, threads, &capped, || capped.0.refused()).map_err(|e| {
        match capped.0.refused() {
            true => Reply::Memory,
            false => e,
        }
    })
}

struct Encoder(*mut enc::JxlEncoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: the encoder is live and nothing uses it after this.
        unsafe { enc::JxlEncoderDestroy(self.0) };
    }
}

impl Encoder {
    /// Err naming the call `what` when its status is not success.
    fn ok(&self, status: Status, what: &str) -> Result<(), Reply> {
        if status == Status::Success {
            return Ok(());
        }
        // SAFETY: the encoder is live.
        let why = unsafe { enc::JxlEncoderGetError(self.0) };
        Err(Reply::Codec(format!("libjxl refused {what}: {why:?}")))
    }
}

/// The encode with libjxl allocating through `memory`, which says whether it `refused` a request.
fn encode_through(
    pic: Picture,
    s: Jxl,
    threads: usize,
    memory: &dyn MemoryManager,
    refused: impl Fn() -> bool,
) -> Result<Vec<u8>, Reply> {
    let none = || Reply::Codec("libjxl made no encoder".into());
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
        e.ok(enc::JxlEncoderSetBasicInfo(e.0, &info), "the picture's size")?;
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
mod tests {
    use std::ffi::c_void;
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
        Picture { px, channels: 3, w, h, profile: &[] }
    }

    const LOSSLESS: Jxl = Jxl { lossless: true, quality: 90, effort: 7 };

    fn lossy(quality: u8) -> Jxl {
        Jxl { lossless: false, quality, effort: 1 }
    }

    #[test]
    fn a_lossless_jxl_keeps_every_pixel() {
        let rgb = test_rgb(64, 48);
        let bytes = encode(three(&rgb, 64, 48), LOSSLESS, 256 << 20, 2).unwrap();
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat { num_channels: 3, ..Default::default() })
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
        let pic = Picture { px: &rgba, channels: 4, w: 64, h: 48, profile: &[] };
        let bytes = encode(pic, LOSSLESS, 256 << 20, 2).unwrap();
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat { num_channels: 4, ..Default::default() })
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
        let tagged = Picture { profile: &icc, ..three(&rgb, 64, 48) };
        let bytes = encode(tagged, LOSSLESS, 256 << 20, 2).unwrap();
        let dec = jpegxl_rs::decoder_builder()
            .pixel_format(jpegxl_rs::decode::PixelFormat { num_channels: 3, ..Default::default() })
            .icc_profile(true)
            .build()
            .unwrap();
        let (meta, px) = dec.decode_with::<u8>(&bytes).unwrap();
        assert_eq!(px, rgb);
        assert_eq!(meta.icc_profile, Some(icc.clone()));
        assert!(encode(tagged, lossy(90), 256 << 20, 2).is_ok());
        let broken = Picture { profile: &icc[..200], ..tagged };
        let refused = encode(broken, LOSSLESS, 256 << 20, 2);
        assert!(matches!(refused, Err(Reply::Codec(_))), "cut short");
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
        assert_eq!(encode(three(&rgb, 256, 256), lossy(90), 1 << 20, 2), Err(Reply::Memory));
    }

    /// Refuses allocation number `nth` (from 0) and hands every other to malloc.
    struct FailAt {
        nth: usize,
        seen: AtomicUsize,
    }

    impl FailAt {
        fn new(nth: usize) -> FailAt {
            FailAt { nth, seen: AtomicUsize::new(0) }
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
    fn sweep_shots(efforts: &[u8]) -> impl Iterator<Item = Jxl> {
        efforts
            .iter()
            .flat_map(|&effort| [false, true].map(|lossless| Jxl { lossless, quality: 90, effort }))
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
                    Err(Reply::Memory) => refused += 1,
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
