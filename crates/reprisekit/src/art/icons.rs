//! Reprise's small icons, kept as PNG files under `icons/` and compiled in.
//! Each file decodes once, on first use, and stays for the process; a [`Strip`] can be forgotten.
//!
//! An [`Icon`]'s pixels are opaque or clear. A few files are masks whose inks
//! the draw code swaps at paint time (see [`Icon::paint_inked`]), so one file
//! serves every state of its icon. A [`Strip`] holds one soft-edged picture
//! at several sizes.

use std::sync::{Mutex, OnceLock};

use crate::mutex::lock;
use crate::raster::{Canvas, Rect};
use crate::theme::Color;

pub struct Icon {
    name: &'static str,
    png: &'static [u8],
    decoded: OnceLock<Decoded>,
}

struct Decoded {
    w: u32,
    h: u32,
    px: Box<[Option<Color>]>,
}

impl Icon {
    const fn new(name: &'static str, png: &'static [u8]) -> Icon {
        Icon {
            name,
            png,
            decoded: OnceLock::new(),
        }
    }

    pub fn size(&'static self) -> (u32, u32) {
        let d = self.decoded();
        (d.w, d.h)
    }

    /// Paint the icon with its top-left at (`x`, `y`) of `c`, each pixel a
    /// `s` x `s` cell (nearest neighbour), clear pixels leaving `c` alone.
    pub fn paint(&'static self, c: &mut Canvas, x: i32, y: i32, s: i32) {
        self.paint_inked(c, x, y, s, Some);
    }

    /// [`Icon::paint`] with each pixel's colour passed through `ink`
    /// first; `None` leaves that cell alone. Mask icons hold one ink per
    /// region, which `ink` turns into the state's colour.
    pub fn paint_inked(
        &'static self,
        c: &mut Canvas,
        x: i32,
        y: i32,
        s: i32,
        ink: impl Fn(Color) -> Option<Color>,
    ) {
        let s = s.max(1);
        let d = self.decoded();
        for (i, px) in d.px.iter().enumerate() {
            if let Some(color) = px.and_then(&ink) {
                let (col, row) = ((i as u32 % d.w) as i32, (i as u32 / d.w) as i32);
                c.fill_rect(Rect::new(x + col * s, y + row * s, s, s), color);
            }
        }
    }

    pub fn canvas(&'static self) -> Canvas {
        self.canvas_at(1)
    }

    /// The icon on a canvas at `scale`, each pixel a `scale` x `scale` cell.
    pub fn canvas_at(&'static self, scale: i32) -> Canvas {
        let (w, h) = self.size();
        let mut c = Canvas::with_scale(w, h, scale);
        let s = c.scale();
        c.in_device_px(|c| self.paint(c, 0, 0, s));
        c
    }

    fn decoded(&'static self) -> &'static Decoded {
        self.decoded.get_or_init(|| self.decode())
    }

    /// The bytes are compiled in, so a file that does not decode or has a
    /// half-clear pixel is a build mistake and panics with the file's name.
    /// Any PNG colour type and bit depth reads.
    fn decode(&self) -> Decoded {
        let (w, h, rgba) = read_png("icon", self.name, self.png);
        let px = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, a]| match a {
                0 => None,
                255 => Some(Color::rgb(r, g, b)),
                _ => panic!("icon {}: alpha {a}: pixels are opaque or clear", self.name),
            })
            .collect();
        Decoded { w, h, px }
    }
}

/// A compiled-in PNG's width, height and straight RGBA bytes; panics naming `kind` and `name`.
fn read_png(kind: &str, name: &str, png: &[u8]) -> (u32, u32, Vec<u8>) {
    let fail = |why: String| -> ! { panic!("{kind} {name}: {why}") };
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .unwrap_or_else(|e| fail(format!("bad png header: {e}")));
    let size = reader
        .output_buffer_size()
        .unwrap_or_else(|| fail("png output buffer overflows".into()));
    let mut buf = vec![0u8; size];
    let info = reader
        .next_frame(&mut buf)
        .unwrap_or_else(|e| fail(format!("png data: {e}")));
    let rgba = crate::icontheme::png_rgba(&buf[..info.buffer_size()], info.color_type)
        .unwrap_or_else(|| fail(format!("{:?}: no RGBA reading", info.color_type)));
    (info.width, info.height, rgba.into_owned())
}

/// The sizes a [`Strip`] holds, left to right.
pub const STRIP_PX: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 96, 128];

/// A picture with soft edges drawn at each of [`STRIP_PX`], side by side in one PNG, each cell
/// top-aligned in a strip as tall as the largest. Pixels may be partly clear.
pub struct Strip {
    name: &'static str,
    png: &'static [u8],
    /// A cell per size, each filled by the first [`Strip::at`] that draws from it.
    decoded: Mutex<[Option<Canvas>; STRIP_PX.len()]>,
}

impl Strip {
    pub const fn new(name: &'static str, png: &'static [u8]) -> Strip {
        Strip {
            name,
            png,
            decoded: Mutex::new([const { None }; STRIP_PX.len()]),
        }
    }

    /// The picture `px` square: its own drawing at that size, else the next larger one shrunk
    /// to fit; past the largest, that one enlarged nearest-neighbour.
    pub fn at(&'static self, px: i32) -> Canvas {
        let px = px.max(1) as u32;
        let i = (STRIP_PX.iter())
            .position(|&side| side >= px)
            .unwrap_or(STRIP_PX.len() - 1);
        lock(&self.decoded)[i]
            .get_or_insert_with(|| self.decode(i))
            .resample_box(px, px)
    }

    /// Drops the decoded pictures; the next [`Strip::at`] decodes them again.
    pub fn forget(&self) {
        *lock(&self.decoded) = [const { None }; STRIP_PX.len()];
    }

    #[cfg(test)]
    pub(crate) fn decoded_sizes(&self) -> Vec<u32> {
        let cells = lock(&self.decoded);
        cells.iter().flatten().map(|c| c.width).collect()
    }

    /// The cell of [`STRIP_PX`]'s size `i`. Panics with the file's name on a file that is not a
    /// strip: the bytes are compiled in.
    fn decode(&self, i: usize) -> Canvas {
        let (w, h, rgba) = read_png("strip", self.name, self.png);
        let tall = STRIP_PX[STRIP_PX.len() - 1];
        if w != STRIP_PX.iter().sum::<u32>() || h != tall {
            panic!(
                "strip {}: {w}x{h} is not a strip of {STRIP_PX:?}",
                self.name
            );
        }
        let px = |x: u32, y: u32| {
            let i = 4 * (y * w + x) as usize;
            let [r, g, b, a] = [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]];
            crate::icon::premultiply(u32::from_be_bytes([a, r, g, b]))
        };
        let (left, side) = (STRIP_PX[..i].iter().sum::<u32>(), STRIP_PX[i]);
        let pixels = (0..side * side)
            .map(|i| px(left + i % side, i / side))
            .collect();
        Canvas::from_pixels(side, side, pixels)
    }
}

impl PartialEq for Strip {
    fn eq(&self, other: &Strip) -> bool {
        std::ptr::eq(self, other)
    }
}

impl std::fmt::Debug for Strip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

impl PartialEq for Icon {
    fn eq(&self, other: &Icon) -> bool {
        std::ptr::eq(self, other)
    }
}

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

macro_rules! icons {
    ($($(#[$doc:meta])* $id:ident = $file:literal;)*) => {
        $($(#[$doc])* pub static $id: Icon = Icon::new($file, include_bytes!(concat!("icons/", $file)));)*
        #[cfg(test)]
        static ALL: &[&Icon] = &[$(&$id),*];
    };
}

icons! {
    /// Headphones: a headband over two ear cups, cushions toward the head.
    HEADPHONES = "device-headphones.png";
    /// A headset: one cup, a slim pad and a boom to a microphone capsule.
    HEADSET = "device-headset.png";
    /// A speaker cabinet with a tweeter over a woofer.
    SPEAKER = "device-speaker.png";
    /// A game controller: d-pad left, four buttons right, grips below.
    GAMEPAD = "device-gamepad.png";
    /// A keyboard slab with three rows of keys and a space bar.
    KEYBOARD = "device-keyboard.png";
    /// A mouse with split buttons and a cord.
    MOUSE = "device-mouse.png";
    /// A mobile phone: a dark handset, blue screen, 3x4 keypad.
    PHONE = "device-phone.png";
    /// A monitor with blue glass on a neck and base.
    COMPUTER = "device-computer.png";
    /// The mains plug, 32x32.
    AC_32 = "power-ac-32.png";
    /// The mains plug, 64x64.
    AC_64 = "power-ac-64.png";
    /// The Views window with four tiles, 24x24.
    VIEWS_24 = "views-24.png";
    /// The Views window with four tiles, 16x16.
    VIEWS_16 = "views-16.png";
    /// The Bluetooth badge, 16x16.
    BLUETOOTH = "bluetooth.png";
    /// The default printer's check disc, 8x8.
    PRINT_DEFAULT = "printbadge-default.png";
    /// The paused printer's bars disc, 8x8.
    PRINT_PAUSED = "printbadge-paused.png";
    /// The stopped printer's cross disc, 8x8.
    PRINT_ERROR = "printbadge-error.png";
    /// A laptop: an open lid with blue glass over a flat base, 16x16.
    LAPTOP = "display-laptop.png";
    /// A monitor with blue glass on a neck and foot, 16x16.
    MONITOR = "display-monitor.png";
    /// The shortcut arrow box, 11x11.
    SHORTCUT = "shortcut.png";
    /// The red exclamation disc for Confirm Delete, 12x12.
    DELETE_BADGE = "delete-badge.png";
    /// A set of files: two pages, the front one dog-eared, 32x32.
    SET = "set.png";
    /// An open folder holding a dog-eared page, 32x32.
    FOLDER_PAGE = "folder-page.png";
    /// A text document: a dog-eared page of ragged lines, 16x16.
    TEXT_16 = "text-plain-16.png";
    /// The text document at 32x32.
    TEXT_32 = "text-plain-32.png";
    /// The text document at 48x48.
    TEXT_48 = "text-plain-48.png";
    /// The text document at 256x256, for slots past the 48's whole pixels ([`page`]).
    TEXT_256 = "text-plain-256.png";
    /// A PDF document: the dog-eared page with a red label under its lines, 16x16.
    PDF_16 = "application-pdf-16.png";
    /// The PDF document at 32x32, its label lettered PDF.
    PDF_32 = "application-pdf-32.png";
    /// The PDF document at 48x48.
    PDF_48 = "application-pdf-48.png";
    /// The PDF document at 256x256, for slots past the 48's whole pixels ([`pdf_page`]).
    PDF_256 = "application-pdf-256.png";
    /// A desk microphone: a grilled capsule in a yoke on a stem and a round foot, 32x32.
    MICROPHONE = "microphone.png";
    /// A closed folder: the olive back with its tab behind the yellow front, 16x16.
    FOLDER_16 = "folder-16.png";
    /// The closed folder at 24x24.
    FOLDER_24 = "folder-24.png";
    /// The closed folder at 32x32.
    FOLDER_32 = "folder-32.png";
    /// A waste bin: a lid with a handle over a tapered, ribbed body, 16x16.
    TRASH_16 = "trash-16.png";
    /// The waste bin at 32x32.
    TRASH_32 = "trash-32.png";
    /// A red disc with a white cross, 32x32.
    ERROR = "error.png";
    /// An amber triangle with a black exclamation mark, 32x32.
    WARNING = "warning.png";
    /// A desk printer: a page in the feed on top, a printed page out of the front slot and a
    /// green light, 16x16.
    PRINTER_16 = "printer-16.png";
    /// The printer at 32x32.
    PRINTER_32 = "printer-32.png";
    /// A program window with a command prompt over a green go disc, 32x32.
    RUN_32 = "run-32.png";
    /// The Run picture at 64x64.
    RUN_64 = "run-64.png";
    /// Show Desktop: a monitor showing an empty desktop, two icons and a taskbar, 16x16.
    SHOW_DESKTOP_16 = "show-desktop-16.png";
    /// The Show Desktop picture at 24x24.
    SHOW_DESKTOP_24 = "show-desktop-24.png";
    /// The Show Desktop picture at 32x32.
    SHOW_DESKTOP_32 = "show-desktop-32.png";
    /// The Show Desktop picture at 48x48.
    SHOW_DESKTOP_48 = "show-desktop-48.png";
    /// Magnifier: a magnifying glass, its glint at the upper left and its dark handle at the lower
    /// right, over the corner of a lined page, 16x16.
    MAGNIFIER_16 = "magnifier-16.png";
    /// The Magnifier picture at 24x24.
    MAGNIFIER_24 = "magnifier-24.png";
    /// The Magnifier picture at 32x32.
    MAGNIFIER_32 = "magnifier-32.png";
    /// The Magnifier picture at 48x48.
    MAGNIFIER_48 = "magnifier-48.png";
}

/// The text document's drawings, smallest first, for [`sized`].
pub static TEXT: &[&Icon] = &[&TEXT_16, &TEXT_32, &TEXT_48];
/// The PDF document's drawings, smallest first, for [`sized`].
pub static PDF: &[&Icon] = &[&PDF_16, &PDF_32, &PDF_48];
/// The Run picture's drawings, smallest first, for [`sized`].
pub static RUN: &[&Icon] = &[&RUN_32, &RUN_64];
/// The Show Desktop picture's drawings, smallest first, for [`sized`].
pub static SHOW_DESKTOP: &[&Icon] = &[
    &SHOW_DESKTOP_16,
    &SHOW_DESKTOP_24,
    &SHOW_DESKTOP_32,
    &SHOW_DESKTOP_48,
];
/// The Magnifier picture's drawings, smallest first, for [`sized`].
pub static MAGNIFIER: &[&Icon] = &[&MAGNIFIER_16, &MAGNIFIER_24, &MAGNIFIER_32, &MAGNIFIER_48];
/// The mains plug's drawings, smallest first, for [`sized`].
pub static PLUG: &[&Icon] = &[&AC_32, &AC_64];
/// Glass's printer, the strip its notification area draws.
pub static GLASS_PRINTER: Strip = Strip::new(
    "glass/printer.png",
    include_bytes!("icons/glass/printer.png"),
);

/// The drawing of `set` (one picture at several sizes, smallest first) for a slot `dpx` device px
/// square, kept sharp: the drawing and whole multiple (up to [`MAX_CELLS`]) that fill the most of
/// the slot, centred. A slot larger than every drawing and more than 5/4 of that fill takes a
/// resample of the largest drawing instead.
pub fn sized(set: &[&'static Icon], dpx: i32) -> Canvas {
    drawn(set, dpx, false, None)
}

/// The text document for a slot `dpx` device px square: [`sized`] from [`TEXT`], except that a
/// slot where [`sized`] would resample the 48 up (Thumbnails' tile) takes [`TEXT_256`] resampled.
pub fn page(dpx: i32) -> Canvas {
    drawn(TEXT, dpx, false, Some(&TEXT_256))
}

/// The PDF document for a slot `dpx` device px square, as [`page`] draws the text document.
pub fn pdf_page(dpx: i32) -> Canvas {
    drawn(PDF, dpx, false, Some(&PDF_256))
}

/// [`sized`] for a picture whose drawings leave a gap: a fill under 3/4 of the slot takes the
/// next larger drawing resampled down instead.
pub fn filled(set: &[&'static Icon], dpx: i32) -> Canvas {
    drawn(set, dpx, true, None)
}

/// `big`: the drawing resampled for a slot past every drawing in `set` and 5/4 of their fill, else
/// `set`'s largest.
fn drawn(set: &[&'static Icon], dpx: i32, shrink: bool, big: Option<&'static Icon>) -> Canvas {
    let dpx = dpx.max(1);
    let mut c = Canvas::new(dpx as u32, dpx as u32);
    // Smallest first, so a tie goes to the larger drawing at fewer cells.
    let best = (set.iter())
        .map(|&i| (i, i.size().0 as i32))
        .map(|(i, side)| (i, side, (dpx / side).min(MAX_CELLS)))
        .filter(|&(_, _, cells)| cells > 0)
        .max_by_key(|&(_, side, cells)| side * cells);
    let Some((icon, side, cells)) = best else {
        return set[0].canvas().resample_box(c.width, c.height);
    };
    let fill = side * cells;
    let larger = set.iter().find(|i| i.size().0 as i32 > dpx);
    match larger {
        Some(larger) if shrink && fill * 4 < dpx * 3 => {
            larger.canvas().resample_box(c.width, c.height)
        }
        None if dpx * 4 > fill * 5 => {
            (big.unwrap_or(set[set.len() - 1]).canvas()).resample_box(c.width, c.height)
        }
        _ => {
            let at = (dpx - fill) / 2;
            icon.paint(&mut c, at, at, cells);
            c
        }
    }
}

/// The most device px one drawing pixel spans in [`sized`].
const MAX_CELLS: i32 = 4;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::{devicon, printbadge, viewsicon};
    use crate::controls::iconview;

    use crate::pins::fnv;

    fn cases() -> Vec<(String, Canvas)> {
        let mut out: Vec<(String, Canvas)> = Vec::new();
        for d in devicon::ALL {
            out.push((format!("devicon {d:?}"), devicon::draw(d)));
        }
        out.push(("views 24".into(), viewsicon::draw24()));
        out.push(("views 16".into(), viewsicon::draw16()));
        out.push(("views 16 at 2".into(), viewsicon::draw16_at(2)));
        for b in printbadge::ALL {
            out.push((format!("printbadge {b:?}"), printbadge::draw(b)));
        }
        for px in [32, 64] {
            out.push((format!("plug {px}"), sized(PLUG, px)));
        }
        out.push(("display laptop".into(), LAPTOP.canvas()));
        out.push(("display monitor".into(), MONITOR.canvas()));
        out.push(("display laptop at 2".into(), LAPTOP.canvas_at(2)));
        for s in [1, 2] {
            out.push((format!("shortcut {s}"), iconview::shortcut_overlay(s)));
            out.push((format!("set {s}"), SET.canvas_at(s)));
            out.push((format!("folder page {s}"), FOLDER_PAGE.canvas_at(s)));
            out.push((format!("text 16 at {s}"), TEXT_16.canvas_at(s)));
            out.push((format!("text 32 at {s}"), TEXT_32.canvas_at(s)));
            out.push((format!("text 48 at {s}"), TEXT_48.canvas_at(s)));
            out.push((format!("text 256 at {s}"), TEXT_256.canvas_at(s)));
            for (px, icon) in [(16, &PDF_16), (32, &PDF_32), (48, &PDF_48), (256, &PDF_256)] {
                out.push((format!("pdf {px} at {s}"), icon.canvas_at(s)));
            }
            for icon in [
                &MICROPHONE,
                &FOLDER_16,
                &FOLDER_24,
                &FOLDER_32,
                &TRASH_16,
                &TRASH_32,
                &ERROR,
                &WARNING,
                &PRINTER_16,
                &PRINTER_32,
                &RUN_32,
                &RUN_64,
                &SHOW_DESKTOP_16,
                &SHOW_DESKTOP_24,
                &SHOW_DESKTOP_32,
                &SHOW_DESKTOP_48,
                &MAGNIFIER_16,
                &MAGNIFIER_24,
                &MAGNIFIER_32,
                &MAGNIFIER_48,
            ] {
                out.push((format!("{icon:?} at {s}"), icon.canvas_at(s)));
            }
        }
        out
    }

    #[test]
    fn icons_pin_at_scale_1_and_2() {
        let got: Vec<_> = cases()
            .into_iter()
            .map(|(name, c)| (name, fnv(&c)))
            .collect();
        crate::pins::check("art/icons", &got);
    }

    #[test]
    fn the_256_px_page_is_centred_across() {
        let c = TEXT_256.canvas();
        let (w, h) = (c.width as i32, c.height as i32);
        let inked = |x: i32| (0..h).any(|y| c.get(x, y) >> 24 != 0);
        let left = (0..w).find(|&x| inked(x)).expect("the page draws");
        let right = w - 1 - (0..w).rev().find(|&x| inked(x)).unwrap();
        assert_eq!(left, right, "as clear on the left as on the right");
    }

    #[test]
    fn every_icon_decodes_opaque_or_clear() {
        for icon in ALL {
            let (w, h) = icon.size();
            assert!(w > 0 && h > 0, "{} has pixels", icon.name);
            let c = icon.canvas();
            assert!(
                c.pixels.iter().all(|p| p >> 24 == 0 || p >> 24 == 255),
                "{}",
                icon.name
            );
        }
    }

    #[test]
    fn paint_scales_each_pixel_to_a_cell() {
        let one = SHORTCUT.canvas();
        let mut two = Canvas::new(22, 22);
        SHORTCUT.paint(&mut two, 0, 0, 2);
        for y in 0..11 {
            for x in 0..11 {
                for (dx, dy) in [(0, 0), (1, 1)] {
                    assert_eq!(two.get(2 * x + dx, 2 * y + dy), one.get(x, y), "({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn the_plug_is_drawn_for_32_and_for_64_px() {
        let (outline, plug, prong) = (0xFF40_4040, 0xFFA0_A0A0, 0xFF60_6060);
        let small = sized(PLUG, 32);
        assert_eq!(small.get(10, 3), prong);
        assert_eq!(small.get(12, 12), plug);
        assert_eq!(small.get(6, 8), outline);
        let big = sized(PLUG, 64);
        assert_eq!(big.get(21, 8), prong);
        assert_eq!(big.get(24, 24), plug);
        assert_eq!(big.get(12, 20), outline);
        assert_eq!(big.get(20, 2) >> 24, 0, "a rounded prong tip");
        assert_ne!(big.pixels, small.resample_box(64, 64).pixels);
    }

    #[test]
    fn a_picture_slot_between_two_drawings_takes_the_larger_one_shrunk() {
        let span = |c: &Canvas| {
            let cols = (0..c.width as i32)
                .filter(|&x| (0..c.height as i32).any(|y| c.get(x, y) >> 24 > 0));
            cols.clone().max().unwrap() - cols.min().unwrap() + 1
        };
        for (what, set) in [("run", RUN), ("plug", PLUG)] {
            let full = span(&filled(set, 64));
            let shrunk = span(&filled(set, 48));
            assert!(
                shrunk * 64 >= full * 48 - 64,
                "{what} at 48 spans 3/4 of its 64 px drawing's {full} columns, not {shrunk}"
            );
            assert_eq!(
                filled(set, 32).pixels,
                set[0].canvas().pixels,
                "{what} at 32 is drawn as is"
            );
        }
    }

    #[test]
    fn own_icons_are_drawn_afresh_at_every_size() {
        for set in [SHOW_DESKTOP, MAGNIFIER] {
            for (i, big) in set.iter().enumerate() {
                let side = big.size().0 as i32;
                for small in &set[..i] {
                    let cells = side / small.size().0 as i32;
                    if cells * small.size().0 as i32 != side {
                        continue;
                    }
                    let mut grown = Canvas::new(side as u32, side as u32);
                    small.paint(&mut grown, 0, 0, cells);
                    let pixels = big.canvas().pixels;
                    let differ = (pixels.iter().zip(&grown.pixels))
                        .filter(|(a, b)| a != b)
                        .count();
                    assert!(
                        differ * 10 >= pixels.len(),
                        "{big:?} differs from {small:?} grown in at least a tenth of its pixels, \
                         not {differ} of {}",
                        pixels.len()
                    );
                }
            }
        }
    }

    #[test]
    fn the_magnifier_keeps_its_lens_handle_and_clear_corners_at_every_size() {
        let (glass, handle) = (0xFFD6_E8FC, 0xFF22_262E);
        for icon in MAGNIFIER {
            let n = icon.size().0 as i32;
            let c = icon.canvas();
            let at =
                |x: f64, y: f64| c.get((x * n as f64 / 16.0) as i32, (y * n as f64 / 16.0) as i32);
            assert_eq!(at(8.0, 6.5), glass, "{icon:?}: the lens");
            assert_eq!(at(14.0, 14.0), handle, "{icon:?}: the handle");
            assert_eq!(c.get(n - 1, 0) >> 24, 0, "{icon:?}: top right clear");
            assert_eq!(c.get(n - 1, n - 1) >> 24, 0, "{icon:?}: bottom right clear");
        }
        for icon in SHOW_DESKTOP {
            let n = icon.size().0 as i32;
            let c = icon.canvas();
            assert_eq!(c.get(0, 0) >> 24, 0, "{icon:?}: top left clear");
            assert_eq!(c.get(0, n - 1) >> 24, 0, "{icon:?}: bottom left clear");
        }
    }
}
