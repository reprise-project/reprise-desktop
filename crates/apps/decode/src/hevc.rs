//! A HEIC's first picture through libde265, an optional library loaded as the program starts
//! ([`load`]): nothing links it, and without it a HEIC is [`Refused::NoDecoder`].
//!
//! The container, the colour and the limits are [`crate::avif`]'s. libde265 decodes on the calling
//! thread, since no worker is started. Its heap is C++'s and passes [`crate::heapcap`] by, so only
//! the address space limit holds it. The deadline is checked between its calls.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::avif::{Decoder, Frame, Plane, first_frame_by};
use crate::heif::{Codec, Coded, Nclx};
use crate::{Refused, Rgba};

/// The name libde265's ABI has had since 1.0.
const LIBRARY: &CStr = c"libde265.so.0";

type Context = c_void;
type RawImage = c_void;

/// libde265's functions, as its de265.h declares them.
struct Api {
    new_decoder: unsafe extern "C" fn() -> *mut Context,
    free_decoder: unsafe extern "C" fn(*mut Context) -> c_int,
    reset: unsafe extern "C" fn(*mut Context),
    push_nal: unsafe extern "C" fn(*mut Context, *const c_void, c_int, i64, *mut c_void) -> c_int,
    flush_data: unsafe extern "C" fn(*mut Context) -> c_int,
    decode: unsafe extern "C" fn(*mut Context, *mut c_int) -> c_int,
    next_picture: unsafe extern "C" fn(*mut Context) -> *const RawImage,
    width: unsafe extern "C" fn(*const RawImage, c_int) -> c_int,
    height: unsafe extern "C" fn(*const RawImage, c_int) -> c_int,
    chroma: unsafe extern "C" fn(*const RawImage) -> c_int,
    bits: unsafe extern "C" fn(*const RawImage, c_int) -> c_int,
    plane: unsafe extern "C" fn(*const RawImage, c_int, *mut c_int) -> *const u8,
    full_range: unsafe extern "C" fn(*const RawImage) -> c_int,
    primaries: unsafe extern "C" fn(*const RawImage) -> c_int,
    transfer: unsafe extern "C" fn(*const RawImage) -> c_int,
    matrix: unsafe extern "C" fn(*const RawImage) -> c_int,
}

static API: OnceLock<Api> = OnceLock::new();

/// Load libde265 for the process, before it is confined.
pub fn load() -> Result<(), String> {
    if API.get().is_some() {
        return Ok(());
    }
    // SAFETY: loads a system library, whose initialisers have no preconditions; never unloaded.
    let lib = unsafe { libc::dlopen(LIBRARY.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    let lib = NonNull::new(lib).ok_or_else(last_error)?;
    // SAFETY: each symbol is given the type de265.h declares it with.
    let api = unsafe {
        Api {
            new_decoder: symbol(lib, c"de265_new_decoder")?,
            free_decoder: symbol(lib, c"de265_free_decoder")?,
            reset: symbol(lib, c"de265_reset")?,
            push_nal: symbol(lib, c"de265_push_NAL")?,
            flush_data: symbol(lib, c"de265_flush_data")?,
            decode: symbol(lib, c"de265_decode")?,
            next_picture: symbol(lib, c"de265_get_next_picture")?,
            width: symbol(lib, c"de265_get_image_width")?,
            height: symbol(lib, c"de265_get_image_height")?,
            chroma: symbol(lib, c"de265_get_chroma_format")?,
            bits: symbol(lib, c"de265_get_bits_per_pixel")?,
            plane: symbol(lib, c"de265_get_image_plane")?,
            full_range: symbol(lib, c"de265_get_image_full_range_flag")?,
            primaries: symbol(lib, c"de265_get_image_colour_primaries")?,
            transfer: symbol(lib, c"de265_get_image_transfer_characteristics")?,
            matrix: symbol(lib, c"de265_get_image_matrix_coefficients")?,
        }
    };
    let _ = API.set(api);
    Ok(())
}

/// The function `name` of `lib`.
///
/// # Safety
/// `F` is the function pointer type of `name`.
unsafe fn symbol<F: Copy>(lib: NonNull<c_void>, name: &CStr) -> Result<F, String> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    // SAFETY: `lib` is an open library and `name` a C string.
    let at = unsafe { libc::dlsym(lib.as_ptr(), name.as_ptr()) };
    let at = NonNull::new(at).ok_or_else(last_error)?;
    // SAFETY: by the caller, `at` is a function of type `F`, as large as a pointer.
    Ok(unsafe { std::mem::transmute_copy::<NonNull<c_void>, F>(&at) })
}

fn last_error() -> String {
    // SAFETY: dlerror returns null or a C string that lives until the next dl call.
    let e = unsafe { libc::dlerror() };
    match NonNull::new(e) {
        // SAFETY: as above, copied at once.
        Some(e) => unsafe { CStr::from_ptr(e.as_ptr().cast::<c_char>()) }
            .to_string_lossy()
            .into_owned(),
        None => "libde265 does not load".into(),
    }
}

/// The first picture of HEIC `bytes`, limited as [`crate::avif::first_frame`].
pub fn first_frame(bytes: &[u8], pixel_bytes: u64, time_limit: Duration) -> Result<Rgba, Refused> {
    first_frame_by(Codec::Hevc, Hevc::open, bytes, pixel_bytes, time_limit)
}

struct Hevc {
    api: &'static Api,
    ctx: NonNull<Context>,
    most_pixels: u32,
}

/// de265.h's de265_isOK: warnings start at 1000.
fn checked(e: c_int) -> Result<(), Refused> {
    const OUT_OF_MEMORY: c_int = 7;
    match e {
        0 | 1000.. => Ok(()),
        OUT_OF_MEMORY => Err(Refused::Memory),
        _ => Err(Refused::Broken),
    }
}

impl Hevc {
    fn open(most_pixels: u32) -> Result<Hevc, Refused> {
        let api = API.get().ok_or(Refused::NoDecoder)?;
        // SAFETY: takes nothing; null when it cannot be made.
        let ctx = NonNull::new(unsafe { (api.new_decoder)() }).ok_or(Refused::Memory)?;
        Ok(Hevc {
            api,
            ctx,
            most_pixels,
        })
    }

    fn push(&mut self, nal: &[u8]) -> Result<(), Refused> {
        let len = c_int::try_from(nal.len()).map_err(|_| Refused::Broken)?;
        // SAFETY: `ctx` is open, and libde265 copies the `len` bytes at `nal`.
        checked(unsafe {
            (self.api.push_nal)(
                self.ctx.as_ptr(),
                nal.as_ptr().cast(),
                len,
                0,
                std::ptr::null_mut(),
            )
        })
    }
}

impl Drop for Hevc {
    fn drop(&mut self) {
        // SAFETY: closes the decoder opened in `open`, once.
        unsafe { (self.api.free_decoder)(self.ctx.as_ptr()) };
    }
}

impl Decoder for Hevc {
    type Frame<'d> = Image<'d>;

    fn picture(&mut self, coded: &Coded<'_>, deadline: Instant) -> Result<Image<'_>, Refused> {
        // SAFETY: `ctx` is open; the picture before this one is no longer borrowed.
        unsafe { (self.api.reset)(self.ctx.as_ptr()) };
        let (sets, length_size) =
            parameter_sets(coded.hvcc.ok_or(Refused::Broken)?).ok_or(Refused::Broken)?;
        for nal in sets {
            self.push(nal)?;
        }
        let data = coded.data.concat();
        let mut rest = data.as_slice();
        while !rest.is_empty() {
            self.push(prefixed(&mut rest, length_size).ok_or(Refused::Broken)?)?;
        }
        // SAFETY: `ctx` is open.
        checked(unsafe { (self.api.flush_data)(self.ctx.as_ptr()) })?;
        let mut more = 1;
        while more != 0 {
            if Instant::now() >= deadline {
                return Err(Refused::Time);
            }
            // SAFETY: `ctx` is open and `more` is live for the call to write.
            checked(unsafe { (self.api.decode)(self.ctx.as_ptr(), &mut more) })?;
            // Taken as soon as it is there: `more` stays set until it is.
            // SAFETY: `ctx` is open; the picture is null or lives until the decoder's next call,
            // which the borrow of `self` holds off.
            let raw = unsafe { (self.api.next_picture)(self.ctx.as_ptr()) };
            if let Some(raw) = NonNull::new(raw.cast_mut()) {
                return Image::of(self.api, raw, self.most_pixels);
            }
        }
        Err(Refused::Broken)
    }
}

/// An `hvcC`'s parameter sets, and how many bytes the length before each NAL unit of the picture
/// takes.
fn parameter_sets(hvcc: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    let length_size = usize::from(hvcc.get(21)? & 3) + 1;
    let arrays = *hvcc.get(22)?;
    let mut rest = hvcc.get(23..)?;
    let mut sets = Vec::new();
    for _ in 0..arrays {
        let (head, after) = rest.split_first_chunk::<3>()?;
        rest = after;
        for _ in 0..u16::from_be_bytes([head[1], head[2]]) {
            sets.push(prefixed(&mut rest, 2)?);
        }
    }
    Some((sets, length_size))
}

/// The bytes at the start of `rest` that a big-endian length of `size` bytes counts.
fn prefixed<'a>(rest: &mut &'a [u8], size: usize) -> Option<&'a [u8]> {
    let (len, after) = rest.split_at_checked(size)?;
    let len = len.iter().fold(0, |n, &b| n << 8 | usize::from(b));
    let (nal, after) = after.split_at_checked(len)?;
    *rest = after;
    (!nal.is_empty()).then_some(nal)
}

/// A picture libde265 lent, its crop applied.
struct Image<'d> {
    planes: Vec<(&'d [u8], usize)>,
    size: (u32, u32),
    bpc: u32,
    shift: (u32, u32),
    nclx: Nclx,
}

impl<'d> Image<'d> {
    /// `raw` when its planes are as large as its format says: a sample depth of its own for
    /// chroma is not read.
    fn of(api: &Api, raw: NonNull<RawImage>, most_pixels: u32) -> Result<Image<'d>, Refused> {
        let raw = raw.as_ptr().cast_const();
        // SAFETY: `raw` is a live picture, as in the calls below, where `c` is one of its planes.
        let chroma = unsafe { (api.chroma)(raw) };
        let shift = match chroma {
            0 => None,
            1 => Some((1, 1)),
            2 => Some((1, 0)),
            3 => Some((0, 0)),
            _ => return Err(Refused::Broken),
        };
        let side = |c, f: unsafe extern "C" fn(*const RawImage, c_int) -> c_int| {
            // SAFETY: as above.
            u32::try_from(unsafe { f(raw, c) }).map_err(|_| Refused::Broken)
        };
        let size = (side(0, api.width)?, side(0, api.height)?);
        if u64::from(size.0) * u64::from(size.1) > u64::from(most_pixels) {
            return Err(Refused::Size);
        }
        let bpc = side(0, api.bits)?;
        let (sx, sy) = shift.unwrap_or((0, 0));
        let mut planes = Vec::new();
        for c in 0..if shift.is_some() { 3 } else { 1 } {
            let (w, h) = (side(c, api.width)?, side(c, api.height)?);
            let due = match c {
                0 => size,
                _ => ((size.0 + sx) >> sx, (size.1 + sy) >> sy),
            };
            if w < due.0 || h < due.1 || h == 0 || side(c, api.bits)? != bpc {
                return Err(Refused::Broken);
            }
            let mut stride = 0;
            // SAFETY: as above; `stride` is live for the call to write.
            let at = NonNull::new(unsafe { (api.plane)(raw, c, &mut stride) }.cast_mut())
                .ok_or(Refused::Broken)?;
            let stride = usize::try_from(stride).map_err(|_| Refused::Broken)?;
            let row = w as usize * if bpc > 8 { 2 } else { 1 };
            if stride < row {
                return Err(Refused::Broken);
            }
            let len = stride * (h as usize - 1) + row;
            // SAFETY: plane `c` holds `h` rows `stride` bytes apart, each at least `row` bytes,
            // for as long as the picture is lent.
            planes.push((
                unsafe { std::slice::from_raw_parts(at.as_ptr(), len) },
                stride,
            ));
        }
        let code = |f: unsafe extern "C" fn(*const RawImage) -> c_int| {
            // SAFETY: as above.
            u16::try_from(unsafe { f(raw) }).unwrap_or(2)
        };
        if !(8..=16).contains(&bpc) {
            return Err(Refused::Broken);
        }
        Ok(Image {
            planes,
            size,
            bpc,
            shift: (sx, sy),
            nclx: Nclx {
                primaries: code(api.primaries),
                transfer: code(api.transfer),
                matrix: code(api.matrix),
                full_range: code(api.full_range) != 0,
            },
        })
    }
}

impl Frame for Image<'_> {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn bpc(&self) -> u32 {
        self.bpc
    }

    fn shift(&self) -> (u32, u32) {
        self.shift
    }

    fn nclx(&self) -> Nclx {
        self.nclx
    }

    fn planes(&self) -> Vec<Plane<'_>> {
        let deep = self.bpc > 8;
        (self.planes.iter())
            .map(|&(b, stride)| Plane { b, stride, deep })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avif_pictures::{Item, bx, grid, irot, ispe, nclx, still};

    /// A 64x48 picture, its left half red and its right half blue: the VPS, SPS and PPS.
    const SETS: [&[u8]; 3] = [
        b"\x40\x01\x0c\x01\xff\xff\x04\x08\x00\x00\x03\x00\x9f\xa8\x00\x00\x03\x00\x00\x1e\xba\x02\x40",
        b"\x42\x01\x01\x04\x08\x00\x00\x03\x00\x9f\xa8\x00\x00\x03\x00\x00\x1e\xa0\x20\x83\x16\x5b\xab\x93\x2b\x9a\x81\x01\x00\x82\x00\x00\x03\x00\x02\x00\x00\x03\x00\x32\x10",
        b"\x44\x01\xc1\x73\xc0\x89",
    ];
    /// Its one slice.
    const SLICE: &[u8] = b"\
        \x28\x01\xaf\x06\x78\x8f\x9e\xf8\xbf\xeb\x14\x16\x83\x6a\x6a\xbd\x3d\x63\x20\x47\
        \x1f\xed\xd5\xff\xcb\xff\x34\xf1\xea\xac\x5f\xd0\x80\xfd\x37\xf5\x7d\x23\xff\xfe\
        \xf2\x4a\xfc\x30\x4e\x40\x91\x42\xef\x07\x55\x9d\xfe\x0c\x0b\x4e\x10\xff\x68\x20\
        \x51\x72\xbe\xf5\x96\x8d\x79\x0e\xe0\x95\x7f\x85\x50\x79\x26\xd4\x48\x52\x53\x2a\
        \xe2\xf2\xb2\xcd\x44\x66\x5b\x83\xc4\xa8\x0d\x8f\xcb\xfd\x48\x4b\x5b\x17\x95\xaa\
        \x50\xd8\x90\x02\xab\x6d\x6c\xdc\xe2\x9a\xd1\x71\xf3\xf0";
    const RED: [u8; 4] = [230, 40, 30, 255];
    const BLUE: [u8; 4] = [20, 60, 200, 255];
    const NO_HURRY: Duration = Duration::from_secs(60);

    /// False, saying so, without libde265.
    fn loaded() -> bool {
        let got = load();
        if let Err(e) = &got {
            eprintln!("{e}; skipped");
        }
        got.is_ok()
    }

    fn tile(id: u32, mut props: Vec<Vec<u8>>) -> Item {
        let mut hvcc = vec![0; 21];
        hvcc.extend([0xff, SETS.len() as u8]);
        for set in SETS {
            hvcc.extend([set[0] >> 1 & 63, 0, 1]);
            hvcc.extend((set.len() as u16).to_be_bytes());
            hvcc.extend(set);
        }
        props.push(bx(b"hvcC", &hvcc));
        let mut data = (SLICE.len() as u32).to_be_bytes().to_vec();
        data.extend(SLICE);
        Item {
            kind: *b"hvc1",
            ..Item::av01(id, data, props)
        }
    }

    fn at(p: &Rgba, x: u32, y: u32) -> [u8; 4] {
        let i = 4 * (y * p.width + x) as usize;
        p.px[i..i + 4].try_into().unwrap()
    }

    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 4)
    }

    #[test]
    fn a_heic_decodes_to_its_colours_and_a_turn_applies() {
        if !loaded() {
            return;
        }
        let file = still(&[tile(1, vec![ispe(64, 48), irot(1)])], 1, &[]);
        let p = first_frame(&file, 1 << 20, NO_HURRY).expect("a picture");
        assert_eq!((p.width, p.height), (48, 64));
        assert!(near(at(&p, 10, 60), RED), "{:?}", at(&p, 10, 60));
        assert!(near(at(&p, 40, 3), BLUE), "{:?}", at(&p, 40, 3));
    }

    #[test]
    fn a_grid_of_tiles_is_put_together_and_cropped() {
        if !loaded() {
            return;
        }
        let mut items: Vec<Item> = (2..=3).map(|id| tile(id, vec![ispe(64, 48)])).collect();
        items.push(Item {
            kind: *b"grid",
            ..Item::av01(
                1,
                grid(1, 2, 100, 40),
                vec![ispe(100, 40), nclx(1, 13, 1, false)],
            )
        });
        let file = still(&items, 1, &[(b"dimg", 1, &[2, 3])]);
        let p = first_frame(&file, 1 << 20, NO_HURRY).expect("a picture");
        assert_eq!((p.width, p.height), (100, 40));
        for (x, want) in [(5, RED), (50, BLUE), (70, RED), (99, BLUE)] {
            assert!(near(at(&p, x, 39), want), "{x}: {:?}", at(&p, x, 39));
        }
    }

    #[test]
    fn a_cut_short_or_foreign_heic_is_refused() {
        if !loaded() {
            return;
        }
        let whole = still(&[tile(1, vec![ispe(64, 48)])], 1, &[]);
        let refused = |file: &[u8], budget| first_frame(file, budget, NO_HURRY).err();
        assert_eq!(refused(&whole, 64 * 48 * 4 - 1), Some(Refused::Size));
        assert_eq!(
            refused(&whole[..whole.len() - 9], 1 << 20),
            Some(Refused::Broken)
        );
        let lies = still(&[tile(1, vec![ispe(32, 48)])], 1, &[]);
        assert_eq!(refused(&lies, 1 << 20), Some(Refused::Broken));
        let bare = Item {
            kind: *b"hvc1",
            ..Item::av01(1, SLICE.to_vec(), vec![ispe(64, 48)])
        };
        assert_eq!(
            refused(&still(&[bare], 1, &[]), 1 << 20),
            Some(Refused::Broken)
        );
    }

    #[test]
    fn parameter_sets_past_the_end_are_refused() {
        let mut hvcc = vec![0; 21];
        hvcc.extend([3, 1, 32, 0, 1, 0, 4, 1, 2, 3]);
        assert!(parameter_sets(&hvcc).is_none());
        hvcc.push(4);
        assert_eq!(parameter_sets(&hvcc), Some((vec![&[1, 2, 3, 4][..]], 4)));
        assert!(parameter_sets(&hvcc[..22]).is_none());
    }
}
