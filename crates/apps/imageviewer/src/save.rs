//! File > Save As, Resize's Save As, Rotate and Flip written to a JPEG's orientation, and a
//! PNG's turn written over its file on leaving it when nothing is lost (docs/programs.md has what
//! each type gets). Each write runs on a worker while the windows
//! take no input, and acts on the picture as it was when it was asked for. A file that changed
//! since it opened is read again: Save As writes it as it is now, and a turn writes nothing and
//! shows it as it is now.

use super::*;
use crate::orient::{self, Orient};
use crate::resize::Resize;
use image::RgbaImage;
use repriseapp::Waker;
use repriseapp::asks::Answer;
use repriseapp::decode::{Budget, Decoders};
use repriseapp::filedlg::{Driven, taken};
use repriseapp::saveas::{self, Worker};
use reprisefs::imagesize::JXL_CONTAINER;
use reprisefs::stillfile::{self, Pixels, PngLevel, Still};
use reprisekit::controls::dlgtemplate::{self, Template};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisekit::controls::msgbox;
use reprisekit::kit_tr;
use std::sync::Arc;

pub(crate) const SAVE_AS: WinId = WinId::named("saveas");
pub(crate) const QUESTION: WinId = WinId::named("question");

/// What encodes a picture: [`stillfile::encode`], or a stand-in under test.
pub(crate) type Encoder = fn(Pixels<'_>, u32, u32, &Still) -> Result<Vec<u8>, String>;

pub(crate) fn encode(px: Pixels<'_>, w: u32, h: u32, how: &Still) -> Result<Vec<u8>, String> {
    stillfile::encode(px, w, h, how).map_err(|e| e.to_string())
}

/// Tells the bytes a picture was decoded from apart from the file's bytes later.
pub(crate) fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::Hasher as _;
    let mut h = std::hash::DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

/// What turning or flipping the picture does to its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rewrite {
    /// A JPEG's Exif orientation changes.
    Exif,
    /// The file stays as it is and only the view turns.
    ScreenOnly(Why),
}

/// Why a turn shows on screen only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Not a JPEG: no other type turns without coding its picture again.
    Type,
    /// A JPEG whose Exif cannot take the turn.
    Exif(orient::Stuck),
    ReadOnly,
    /// A copy out of a compressed folder.
    Copy,
}

impl Why {
    /// The `turned-on-screen` selector that words it.
    fn key(self) -> &'static str {
        match self {
            Why::Type => "type",
            Why::Exif(orient::Stuck::Unreadable) => "exif",
            Why::Exif(orient::Stuck::Full) => "exif-full",
            Why::Exif(orient::Stuck::Conflict) => "exif-conflict",
            Why::ReadOnly => "read-only",
            Why::Copy => "copy",
        }
    }
}

impl Rewrite {
    pub fn of(bytes: &[u8]) -> Rewrite {
        if !orient::is_jpeg(bytes) {
            return Rewrite::ScreenOnly(Why::Type);
        }
        match orient::jpeg_turn(bytes) {
            Ok(()) => Rewrite::Exif,
            Err(stuck) => Rewrite::ScreenOnly(Why::Exif(stuck)),
        }
    }
}

/// Whether a picture turned on screen only is saved over its own file on leaving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// An 8-bit PNG holding nothing but its pixels, [`CARRIED`] chunks and an eXIf: Yes writes it
    /// over its file.
    Whole,
    /// A PNG that coding again would lose these from: Yes opens Save As.
    Loses(Losses),
    /// Not a PNG, a PNG whose chunks cannot be read or with bytes past its end, a read-only file,
    /// or one a write over failed for: Yes opens Save As.
    Never,
}

/// What a PNG written again as 8-bit RGBA with only its [`CARRIED`] chunks and its Exif drops
/// from a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Losses {
    pub deep: bool,
    pub profile: bool,
    /// An eXIf chunk the copy cannot carry as the screen shows it: the first comes after IDAT
    /// ([`exif_shown`]), or cannot be read ([`ExifFate::Lost`]).
    pub exif: bool,
    pub details: bool,
    pub animated: bool,
}

/// What a copy of a file does with its Exif.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExifFate {
    /// The file holds none.
    #[default]
    None,
    /// A JPEG, PNG or JPEG XL copy keeps it.
    Kept,
    /// It cannot be read (a compressed JPEG XL box, a wrong CRC, an IFD0 that does not parse), so
    /// every copy loses it.
    Lost,
}

impl ExifFate {
    pub fn of(file: &[u8]) -> ExifFate {
        match exif_in(file) {
            None => ExifFate::None,
            Some(Ok(tiff)) if orient::upright_exif(tiff, (1, 1)).is_some() => ExifFate::Kept,
            Some(_) => ExifFate::Lost,
        }
    }
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The chunks a turn copies into the new file as they are, but for pHYs's axes. Each says the
/// same of the turned pixels and may stand right after IHDR.
const CARRIED: [[u8; 4]; 4] = [*b"sRGB", *b"gAMA", *b"cHRM", *b"pHYs"];

/// One chunk of a PNG: its type, its data, and its bytes from length to CRC.
struct Chunk<'a> {
    kind: [u8; 4],
    data: &'a [u8],
    whole: &'a [u8],
}

impl Chunk<'_> {
    fn carried(&self) -> bool {
        CARRIED.contains(&self.kind)
    }

    /// Whether its CRC is right. Decoders skip an ancillary chunk whose CRC is wrong.
    fn sound(&self) -> bool {
        let (body, crc) = self.whole[4..].split_at(self.whole.len() - 8);
        crc32(body).to_be_bytes() == crc
    }
}

/// The chunks of a PNG after its signature, up to IEND or the first that runs past the end.
struct Chunks<'a> {
    rest: &'a [u8],
    /// Set at IEND, with `rest` then the bytes after it.
    ended: bool,
    broken: bool,
}

impl<'a> Chunks<'a> {
    /// `None` when `bytes` is not a PNG.
    fn of(bytes: &'a [u8]) -> Option<Chunks<'a>> {
        Some(Chunks {
            rest: bytes.strip_prefix(PNG_SIGNATURE)?,
            ended: false,
            broken: false,
        })
    }

    /// Whether the walk reached IEND with nothing after it.
    fn whole(&self) -> bool {
        self.ended && self.rest.is_empty()
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Chunk<'a>;

    fn next(&mut self) -> Option<Chunk<'a>> {
        if self.ended || self.broken {
            return None;
        }
        let parsed = (|| {
            let len = u32::from_be_bytes(*self.rest.first_chunk::<4>()?) as usize;
            let (whole, tail) = self.rest.split_at_checked(len.checked_add(12)?)?;
            let chunk = Chunk {
                kind: whole[4..8].try_into().expect("4 bytes"),
                data: &whole[8..8 + len],
                whole,
            };
            Some((chunk, tail))
        })();
        let Some((chunk, tail)) = parsed else {
            self.broken = true;
            return None;
        };
        self.rest = tail;
        self.ended = chunk.kind == *b"IEND";
        Some(chunk)
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in bytes {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
    }
    !c
}

/// `kind`'s chunk holding `data`, from length to CRC.
pub(crate) fn chunk(kind: [u8; 4], data: &[u8]) -> Option<Vec<u8>> {
    let len = u32::try_from(data.len()).ok()?;
    let mut b = [&len.to_be_bytes()[..], &kind, data].concat();
    b.extend(crc32(&b[4..]).to_be_bytes());
    Some(b)
}

/// The Exif TIFF `file` holds: a JPEG's first Exif segment, a PNG's first eXIf chunk or a JPEG
/// XL's uncompressed Exif box. Err for an eXIf with a wrong CRC, a compressed Exif box or one
/// whose TIFF offset runs past it.
fn exif_in(file: &[u8]) -> Option<Result<&[u8], ()>> {
    if orient::is_jpeg(file) {
        return orient::jpeg_exif(file).map(Ok);
    }
    if let Some(mut chunks) = Chunks::of(file) {
        let c = chunks.find(|c| c.kind == *b"eXIf")?;
        return Some(c.data).map(|d| if c.sound() { Ok(d) } else { Err(()) });
    }
    let mut rest = file.strip_prefix(JXL_CONTAINER)?;
    while let Some(head) = rest.first_chunk::<8>() {
        let (at, len) = match u32::from_be_bytes(head[..4].try_into().expect("4 bytes")) {
            0 => (8, rest.len()),
            1 => (
                16,
                usize::try_from(u64::from_be_bytes(*rest.get(8..16)?.first_chunk()?)).ok()?,
            ),
            len => (8, len as usize),
        };
        let body = rest.get(at..len)?;
        if head[4..] == *b"Exif" {
            let skip = body.first_chunk().map(|b| u32::from_be_bytes(*b) as usize);
            return Some(skip.and_then(|s| body.get(s.checked_add(4)?..)).ok_or(()));
        }
        if head[4..] == *b"brob" && body.starts_with(b"Exif") {
            return Some(Err(()));
        }
        rest = &rest[len..];
    }
    None
}

fn exif_of(file: &[u8]) -> Option<&[u8]> {
    exif_in(file)?.ok()
}

/// Whether PNG `file`'s first eXIf comes before its first IDAT: decoders read the facing the
/// screen shows only from there.
fn exif_shown(file: &[u8]) -> bool {
    (Chunks::of(file).into_iter().flatten())
        .map(|c| c.kind)
        .find(|k| k == b"eXIf" || k == b"IDAT")
        == Some(*b"eXIf")
}

/// `bytes`, coded `how`, holding Exif `tiff`: in a JPEG's APP1 segment, a PNG's eXIf chunk after
/// IHDR, or an Exif box ahead of a JPEG XL codestream put in a container. None for a BMP, which
/// has no place for it, or a JPEG whose segment would pass 64 KiB.
fn with_exif(bytes: &[u8], how: &Still, tiff: &[u8]) -> Option<Vec<u8>> {
    match how {
        Still::Jpg(_) => orient::with_segment(bytes, &orient::exif_app1(tiff)?),
        Still::Png(_) => with_chunks(bytes, &[chunk(*b"eXIf", tiff)?]),
        Still::Jxl(_) if bytes.starts_with(&[0xff, 0x0a]) => {
            let exif = u32::try_from(12 + tiff.len()).ok()?;
            let codestream = u32::try_from(8 + bytes.len()).unwrap_or(0);
            Some(
                [
                    JXL_CONTAINER,
                    b"\0\0\0\x14ftypjxl \0\0\0\0jxl ",
                    &exif.to_be_bytes(),
                    b"Exif\0\0\0\0",
                    tiff,
                    &codestream.to_be_bytes(),
                    b"jxlc",
                    bytes,
                ]
                .concat(),
            )
        }
        Still::Jxl(_) | Still::Bmp => None,
    }
}

/// The [`CARRIED`] chunks of `file`, as a turned copy holds them: pHYs's axes swapped when
/// `crosswise`.
fn carried(file: &[u8], crosswise: bool) -> Vec<Vec<u8>> {
    (Chunks::of(file).into_iter().flatten())
        .filter(Chunk::carried)
        .map(|c| match c.data {
            [x @ .., unit] if crosswise && c.kind == *b"pHYs" && x.len() == 8 => {
                let mut b = c.whole[..8].to_vec();
                b.extend_from_slice(&x[4..]);
                b.extend_from_slice(&x[..4]);
                b.push(*unit);
                let crc = crc32(&b[4..]);
                b.extend(crc.to_be_bytes());
                b
            }
            _ => c.whole.to_vec(),
        })
        .collect()
}

/// `png` with `chunks` put right after its IHDR; `None` when it does not start with one.
fn with_chunks(png: &[u8], chunks: &[Vec<u8>]) -> Option<Vec<u8>> {
    const IHDR_END: usize = PNG_SIGNATURE.len() + 25;
    if png.get(8..16)? != b"\0\0\0\x0dIHDR" || png.len() < IHDR_END {
        return None;
    }
    Some([&png[..IHDR_END], &chunks.concat(), &png[IHDR_END..]].concat())
}

impl Over {
    /// Reads the chunks of the file's `bytes`. Only the pixels' chunks, [`CARRIED`] ones and the
    /// first eXIf ([`Losses::exif`]) are kept by coding the picture again; every other chunk is
    /// lost, as is a carried one out of its place (sRGB, gAMA or cHRM after PLTE, any after
    /// IDAT), seen twice or with a wrong CRC, which decoders ignore and the copy would move or
    /// make whole. An unreadable or unknown critical chunk, or bytes after the end, mean the file
    /// is never written over.
    pub fn of(bytes: &[u8]) -> Over {
        let Some(mut all) = Chunks::of(bytes) else {
            return Over::Never;
        };
        let mut lost = Losses::default();
        let (mut plte, mut idat, mut seen) = (false, false, [false; CARRIED.len()]);
        for (i, c) in all.by_ref().enumerate() {
            if (i == 0) != (c.kind == *b"IHDR") {
                return Over::Never;
            }
            if let Some(k) = CARRIED.iter().position(|k| *k == c.kind) {
                let early = !idat && (c.kind == *b"pHYs" || !plte);
                lost.details |= !early || !c.sound() || std::mem::replace(&mut seen[k], true);
                continue;
            }
            match &c.kind {
                b"IHDR" if c.data.len() == 13 => lost.deep = c.data[8] == 16,
                b"PLTE" => plte = true,
                b"IDAT" => idat = true,
                b"tRNS" | b"IEND" | b"eXIf" => {}
                b"acTL" | b"fcTL" | b"fdAT" => lost.animated = true,
                b"iCCP" | b"cICP" | b"mDCV" | b"cLLI" => lost.profile = true,
                k if k[0].is_ascii_lowercase() => lost.details = true,
                _ => return Over::Never,
            }
        }
        if !all.whole() {
            return Over::Never;
        }
        lost.exif = match ExifFate::of(bytes) {
            ExifFate::None => false,
            ExifFate::Kept => !exif_shown(bytes),
            ExifFate::Lost => true,
        };
        match lost == Losses::default() {
            true => Over::Whole,
            false => Over::Loses(lost),
        }
    }
}

/// The picture a write acts on, taken when it was asked for.
#[derive(Clone)]
pub(crate) struct Shown {
    path: PathBuf,
    frame: Arc<Canvas>,
    fingerprint: u64,
    animated: bool,
    exif: ExifFate,
    /// The view's turns.
    by: Orient,
    /// The size and filter Save As writes it at, after Image > Resize.
    resize: Option<Resize>,
}

impl Shown {
    /// The frame's size as it faces on screen.
    pub(crate) fn faced_size(&self) -> (u32, u32) {
        faced_size(&self.frame, self.by)
    }

    pub(crate) fn resized(self, r: Resize) -> Shown {
        Shown {
            resize: Some(r),
            ..self
        }
    }
}

/// Where the viewer goes from a picture turned on screen only, once asked whether to save it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Leave {
    Step(Step),
    Show(PathBuf),
    Quit,
}

/// A question's payload: Save As replacing a file written as a type, or leaving an unsaved
/// turn, which Yes writes over its file or opens Save As for.
pub(crate) enum Question {
    Replace(PathBuf, Still),
    Leave(Leave, Over),
    /// Set as Desktop Background's choice of screens for the picture, named by
    /// [`answered_screens`] when the answer comes.
    Background(PathBuf),
}

/// The screens a Set as Desktop Background answer gives the picture, read when it comes; This
/// Screen with the window on no screen gives every connected screen the picture.
pub(crate) fn answered_screens(this_screen: bool, ctx: &Ctx) -> Screens {
    match &ctx.screen {
        Some(screen) if this_screen => Screens::One(screen.clone()),
        _ => Screens::All(ctx.screens.clone()),
    }
}

/// Save As's dialog and the picture it was opened on.
pub(crate) struct SaveAs {
    pub(crate) dlg: FileDlg,
    from: Shown,
    /// Where the viewer goes once the picture is saved: set by Yes on leaving a turn, or by a
    /// close pressed meanwhile.
    then: Option<Leave>,
}

pub(crate) struct Saving {
    job: Worker<Saved>,
    path: PathBuf,
    /// The main window's close box was pressed meanwhile: the viewer quits once the write ends.
    pub(crate) close: bool,
    /// Where the viewer goes once a turn written over its file on leaving it lands.
    then: Option<Leave>,
}

pub(crate) enum Saved {
    As,
    /// The picture's file turned: the picture as it now shows, and the file's size and
    /// fingerprint.
    Turned {
        canvas: Canvas,
        bytes: u64,
        fingerprint: u64,
    },
    /// The file changed after it opened, so the turn wrote nothing.
    Changed,
}

fn faced_size(c: &Canvas, by: Orient) -> (u32, u32) {
    by.size((c.width, c.height))
}

fn faced(c: &Canvas, by: Orient) -> Canvas {
    let (w, h) = by.size((c.width, c.height));
    Canvas::from_pixels(w, h, by.apply(&c.pixels, (c.width, c.height)))
}

/// `c` as straight RGBA.
fn rgba(c: &Canvas) -> RgbaImage {
    let mut px = c.to_argb_be();
    px.as_chunks_mut::<4>()
        .0
        .iter_mut()
        .for_each(|p| p.rotate_left(1));
    RgbaImage::from_raw(c.width, c.height, px).expect("4 bytes a pixel")
}

/// `img` encoded `how`: as RGBA, or RGB when every pixel is opaque.
fn encode_rgba(img: &RgbaImage, how: &Still, encode: Encoder) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    if img.pixels().any(|p| p[3] != 0xff) {
        return encode(Pixels::Rgba(img.as_raw()), w, h, how);
    }
    let rgb: Vec<u8> = (img.as_raw().as_chunks::<4>().0.iter())
        .flat_map(|&[r, g, b, _]| [r, g, b])
        .collect();
    encode(Pixels::Rgb(&rgb), w, h, how)
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    reprisefs::ops::read_regular(path, Budget::viewer().file).map_err(|e| e.to_string())
}

fn write(to: &Path, bytes: &[u8]) -> Result<(), String> {
    reprisefs::ops::write_document(to, bytes).map_err(|e| write_failed(to, &e))
}

/// Why writing `to` failed, worded for the file `to` links to when it is a link, else for `to`
/// in the folder as picked. A link the save refused to follow is worded by its own folder, as the
/// walk reached it.
pub(crate) fn write_failed(to: &Path, e: &std::io::Error) -> String {
    let link = std::fs::symlink_metadata(to).is_ok_and(|m| m.file_type().is_symlink());
    let refused = (e.get_ref()).and_then(|i| i.downcast_ref::<reprisefs::ops::LinkRefused>());
    let target = (link && refused.is_none())
        .then(|| std::fs::canonicalize(to).ok())
        .flatten()
        .unwrap_or_else(|| to.to_path_buf());
    let at = refused.map_or(target.as_path(), |r| r.link.as_path());
    let folder = at.parent().unwrap_or(Path::new("/"));
    let name = reprisefs::bincap::label(to);
    let read_only = reprisefs::ops::is_read_only(&target).then_some(name.as_str());
    reprisekit::ioerr::write_why(e, &folder.display().to_string(), read_only)
}

/// Writes `from`'s picture, turned as shown and resized as asked, to `to` encoded `how`. When the
/// file changed after it opened, its picture as it is now is written. The file's Exif goes along,
/// set to upright, where `how` can hold it.
fn save_copy(from: &Shown, to: &Path, how: &Still, encode: Encoder) -> Result<Saved, String> {
    let file = read(&from.path).ok();
    let fresh = match &file {
        Some(bytes) if fingerprint(bytes) != from.fingerprint => Some(
            Decoders::default_set()
                .decode(bytes, (u32::MAX, u32::MAX), Budget::viewer())
                .map_err(|_| {
                    tr!(
                        "changed-unreadable",
                        name = reprisefs::bincap::label(&from.path)
                    )
                })?
                .canvas,
        ),
        _ => None,
    };
    let picture = fresh.as_ref().unwrap_or(&from.frame);
    let resize = match from.resize {
        Some(r) => Some(r.rescaled(from.faced_size(), faced_size(picture, from.by))?),
        None => None,
    };
    let mut img = rgba(&faced(picture, from.by));
    if let Some(r) = resize {
        img = repriseapp::picture::resize(&img, r.size.0, r.size.1, r.filter);
    }
    let mut bytes = encode_rgba(&img, how, encode)?;
    if let Some(tiff) = (file.as_deref().and_then(exif_of))
        .and_then(|tiff| orient::upright_exif(tiff, img.dimensions()))
        && let Some(tagged) = with_exif(&bytes, how, &tiff)
    {
        bytes = tagged;
    }
    write(to, &bytes)?;
    Ok(Saved::As)
}

/// Writes `from`'s JPEG facing `by` more, unless the file changed after it opened.
fn turn_file(from: &Shown, by: Orient) -> Result<Saved, String> {
    let file = read(&from.path)?;
    if fingerprint(&file) != from.fingerprint {
        return Ok(Saved::Changed);
    }
    let bytes = orient::turned_jpeg(&file, by)
        .map_err(|stuck| tr!("turned-on-screen", why = Why::Exif(stuck).key()))?;
    write(&from.path, &bytes)?;
    Ok(Saved::Turned {
        canvas: faced(&from.frame, by),
        bytes: bytes.len() as u64,
        fingerprint: fingerprint(&bytes),
    })
}

/// Writes `from`'s PNG turned as shown over its file, decoded again from the file so no pixel
/// passes through the screen's copy, once its new coding reads back as the same pixels and
/// [`CARRIED`] chunks. The pixels are turned by its Exif's facing too, and the Exif goes along set
/// upright. Writes nothing when the file changed after it opened.
fn turn_png(from: &Shown, encode: Encoder) -> Result<Saved, String> {
    let file = read(&from.path)?;
    if fingerprint(&file) != from.fingerprint {
        return Ok(Saved::Changed);
    }
    let not_whole = || tr!("turn-not-whole");
    if Over::of(&file) != Over::Whole {
        return Err(not_whole());
    }
    let decode = |b: &[u8]| {
        image::load_from_memory_with_format(b, image::ImageFormat::Png).map(|i| i.to_rgba8())
    };
    let img = decode(&file).map_err(|_| tr!("turn-unreadable"))?;
    let exif = exif_of(&file).map(<[u8]>::to_vec);
    let by = (exif.as_deref().filter(|_| exif_shown(&file)))
        .and_then(orient::exif_facing)
        .unwrap_or(Orient::UPRIGHT)
        .then(from.by);
    let mut carry = carried(&file, by.size((0, 1)) == (1, 0));
    drop(file);
    let (w, h) = img.dimensions();
    let px = by.apply(img.as_raw().as_chunks::<4>().0, (w, h));
    drop(img);
    let (w, h) = by.size((w, h));
    if let Some(tiff) = exif {
        let upright = orient::upright_exif(&tiff, (w, h)).ok_or_else(not_whole)?;
        carry.push(chunk(*b"eXIf", &upright).ok_or_else(not_whole)?);
    }
    let turned = RgbaImage::from_raw(w, h, px.into_flattened()).expect("4 bytes a pixel");
    let coded = encode_rgba(&turned, &Still::Png(PngLevel::Default), encode)?;
    let bytes = with_chunks(&coded, &carry).ok_or_else(not_whole)?;
    drop(coded);
    let kept = (Chunks::of(&bytes).into_iter().flatten())
        .filter(|c| c.carried() || c.kind == *b"eXIf")
        .map(|c| c.whole);
    if !kept.eq(carry.iter().map(Vec::as_slice)) || decode(&bytes).ok().as_ref() != Some(&turned) {
        return Err(not_whole());
    }
    drop(turned);
    write(&from.path, &bytes)?;
    Ok(Saved::Turned {
        canvas: faced(&from.frame, from.by),
        bytes: bytes.len() as u64,
        fingerprint: fingerprint(&bytes),
    })
}

impl Viewer {
    /// The picture shown and the frame on screen, as a write would act on it.
    pub(crate) fn shown(&self) -> Option<Shown> {
        let p = self.picture.as_ref()?;
        Some(Shown {
            path: self.folder.current()?.to_path_buf(),
            frame: p.frames[self.frame.min(p.frames.len() - 1)].0.clone(),
            fingerprint: p.fingerprint,
            animated: p.animated_file,
            exif: p.exif,
            by: Orient::turns(self.view.turns),
            resize: None,
        })
    }

    /// File > Save As, in the shown picture's folder on its name: its own type when Save As
    /// writes it, else a PNG.
    pub(crate) fn saveas_dialog(&mut self) {
        if let Some(from) = self.shown() {
            self.saveas_of(from);
        }
    }

    /// [`Viewer::saveas_dialog`] writing `from`.
    pub(crate) fn saveas_of(&mut self, from: Shown) {
        let path = &from.path;
        let fields = Fields {
            title: tr!("title-save-as"),
            accept_label: tr!("save-button"),
            mode: DlgMode::Save,
            multiple: false,
            filters: saveas::filters(),
        };
        let units = self.forms.text;
        let start = reprisefs::archivecopy::dialog_folder(path);
        let mut dlg =
            (self.host).open_at(start.as_deref(), crate::dialogs::pictures, fields, units);
        saveas::add_quality_row(&mut dlg, self.quality);
        saveas::start_on(&mut dlg, path, self.quality);
        self.saveas = Some(SaveAs {
            dlg,
            from,
            then: None,
        });
    }

    pub(crate) fn saveas_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(s) = self.saveas.as_mut() else {
            return Reply::none();
        };
        match (self.host).drive(&mut s.dlg, &ev, &self.dialog_text, &self.forms, ctx) {
            Driven::Reply(r) => *r,
            Driven::Picked(path) => self.saveas_picked(path),
            Driven::Cancelled => {
                self.saveas = None;
                Reply::redraw_all()
            }
        }
    }

    /// The name Save As took: a file there is replaced only once the user agrees, saying what
    /// is lost when it is the picture Save As was opened on.
    pub(crate) fn saveas_picked(&mut self, path: PathBuf) -> Reply {
        let Some(s) = self.saveas.as_ref() else {
            return Reply::none();
        };
        let (path, how) = saveas::picked(Some(&s.dlg), path, self.quality);
        if !taken(&path) {
            return self.save_as(path, how);
        }
        let text = match path == s.from.path {
            true => {
                let alpha = s.from.frame.pixels.iter().any(|p| p >> 24 != 0xff);
                let exif_lost = match s.from.exif {
                    ExifFate::None => false,
                    ExifFate::Kept => how == Still::Bmp,
                    ExifFate::Lost => true,
                };
                let why = match how {
                    _ if s.from.animated => ["animated", "animated-exif"],
                    Still::Jpg(_) => ["jpeg", "jpeg-exif"],
                    Still::Bmp if alpha => ["white", "white-exif"],
                    _ => ["other", "other-exif"],
                }[usize::from(exif_lost)];
                tr!(
                    "replace-shown",
                    name = reprisefs::bincap::label(&path),
                    why = why
                )
            }
            false => tr!("replace", path = path.display().to_string()),
        };
        self.ask_replace(text, path, how);
        Reply::redraw_all()
    }

    fn save_as(&mut self, path: PathBuf, how: Still) -> Reply {
        let Some(s) = &self.saveas else {
            return Reply::redraw_all();
        };
        if let Some(q) = saveas::quality(&s.dlg) {
            self.quality = q;
        }
        let (from, to, encode) = (s.from.clone(), path.clone(), self.encoder);
        self.start_save(path, move || save_copy(&from, &to, &how, encode));
        Reply::redraw_all()
    }

    /// Image > Rotate and Flip: a JPEG's file is written facing `by` more; any other picture
    /// turns on screen and says so, and does not flip.
    pub(crate) fn turn(&mut self, by: Orient) -> Reply {
        match self.rewrite() {
            Some(Rewrite::Exif) => self.write_turn(by),
            Some(Rewrite::ScreenOnly(why)) => {
                let cw = match by {
                    Orient::CW => true,
                    Orient::CCW => false,
                    _ => return Reply::none(),
                };
                self.view.turn(cw);
                let why = match (why, self.over()) {
                    (Why::Type, Over::Whole) => "over",
                    _ => why.key(),
                };
                self.note = Some(tr!("turned-on-screen", why = why));
                Reply::redraw()
            }
            None => Reply::none(),
        }
    }

    /// What a turn does to the shown picture's file; None with no picture shown.
    pub(crate) fn rewrite(&self) -> Option<Rewrite> {
        let p = self.picture.as_ref()?;
        Some(match self.walk {
            Some(_) => Rewrite::ScreenOnly(Why::Copy),
            None => p.rewrite,
        })
    }

    fn write_turn(&mut self, by: Orient) -> Reply {
        let Some(from) = self.shown() else {
            return Reply::none();
        };
        self.start_save(from.path.clone(), move || turn_file(&from, by));
        Reply::redraw_all()
    }

    fn start_save(
        &mut self,
        path: PathBuf,
        work: impl FnOnce() -> Result<Saved, String> + Send + 'static,
    ) {
        let waker = self.waker.clone().unwrap_or_else(Waker::noop);
        match Worker::spawn("imageviewer-save", waker, work) {
            Ok(job) => {
                self.saving = Some(Saving {
                    job,
                    path,
                    close: false,
                    then: None,
                })
            }
            Err(e) => self.save_failed(&path, e.to_string()),
        }
    }

    fn save_failed(&mut self, path: &Path, error: String) {
        log::warn!("save {}: {error}", path.display());
        self.fail(&tr!(
            "save-failed",
            name = reprisefs::bincap::label(path),
            error = error
        ));
    }

    /// On `Event::Wake`: a write that ended lands. Save As's file shows with its folder's
    /// pictures, unless Save As was opened on leaving a turn, which then goes where it was
    /// headed; a turned file's picture shows turned, and a changed one as it is now. A close
    /// box pressed meanwhile quits, unless the write failed with a turn on screen only: then Save
    /// As stays and quits once a later save lands.
    pub(crate) fn save_woke(&mut self) -> Option<Reply> {
        let done = self.saving.as_ref()?.job.ended()?;
        let Saving {
            path,
            mut close,
            then,
            ..
        } = self.saving.take()?;
        match done {
            Ok(Saved::As) => match self.saveas.take().and_then(|s| s.then) {
                Some(Leave::Quit) => close = true,
                Some(to) => {
                    let before = self.folder.current().map(Path::to_path_buf);
                    let stepping = matches!(to, Leave::Step(_));
                    if self.walk.is_none() {
                        self.folder.add(&path);
                        if self.order != crate::folder::BY_NAME {
                            self.list_folder();
                        }
                    }
                    self.go_to(to);
                    if stepping && self.folder.current() == before.as_deref() {
                        self.slide_due = None;
                        self.show(path);
                    }
                }
                None => {
                    self.slide_due = None;
                    self.show(path);
                }
            },
            Ok(Saved::Turned {
                canvas,
                bytes,
                fingerprint,
            }) => {
                self.turned(&path, canvas, bytes, fingerprint);
                match then {
                    Some(Leave::Quit) => close = true,
                    Some(to) => {
                        self.go_to(to);
                    }
                    None => {}
                }
            }
            Ok(Saved::Changed) => {
                self.fail(&tr!("file-changed", name = reprisefs::bincap::label(&path)));
                if self.folder.current() == Some(path.as_path()) {
                    self.load_current();
                }
            }
            Err(e) => {
                if then.is_some()
                    && let Some(p) = &mut self.picture
                {
                    p.over = Over::Never;
                }
                if close && self.turn_unsaved() {
                    close = false;
                    if let Some(s) = &mut self.saveas {
                        s.then = Some(Leave::Quit);
                    }
                }
                self.save_failed(&path, e);
            }
        }
        Some(Reply {
            quit: close,
            ..Reply::redraw_all()
        })
    }

    /// `path` was written turned: its picture shows as it now is, at the zoom it had.
    fn turned(&mut self, path: &Path, canvas: Canvas, bytes: u64, fingerprint: u64) {
        let Some(p) = self.picture.as_mut() else {
            return;
        };
        if self.folder.current() != Some(path) {
            return;
        }
        let size = (canvas.width, canvas.height);
        p.frames = vec![(Arc::new(canvas), 0)];
        p.bytes = bytes;
        p.fingerprint = fingerprint;
        self.generation += 1;
        self.rendered = None;
        self.asked = None;
        let zoom = self.view.zoom;
        self.view.reset(size);
        self.view.zoom = zoom;
        self.note = None;
    }

    /// Whether a dialog or question is up, which holds a slideshow on its picture.
    pub(crate) fn asking(&self) -> bool {
        self.open.is_some()
            || self.saveas.is_some()
            || self.resize.is_some()
            || self.saving.is_some()
            || !self.questions.is_empty()
            || !self.delete.is_empty()
            || self.error.is_shown()
    }

    /// Asks over Save As whether `path` is replaced.
    fn ask_replace(&mut self, text: String, path: PathBuf, how: Still) {
        let fields = msgbox::Fields {
            text,
            icon: self.warn_icon.clone(),
            buttons: vec![dlgtemplate::yes(), dlgtemplate::no()],
            default: 1,
            min_text_h: None,
            min_w: 0,
            max_w: 0,
            shield: [false; 3],
        };
        let b = MsgBox::on_template(tr!("name"), Template::MessageBox, fields);
        self.questions
            .ask_over(SAVE_AS, b, Question::Replace(path, how));
    }

    /// Whether the picture shown is turned on screen only, a turn no file holds.
    pub(crate) fn turn_unsaved(&self) -> bool {
        self.view.turns != 0 && matches!(self.rewrite(), Some(Rewrite::ScreenOnly(_)))
    }

    /// Whether the shown picture's turn on screen may be written over its file.
    fn over(&self) -> Over {
        match (self.rewrite(), &self.picture) {
            (Some(Rewrite::ScreenOnly(Why::Type)), Some(p)) => p.over,
            _ => Over::Never,
        }
    }

    /// Goes `to`, asking first while the picture is turned on screen only. Yes writes the turn
    /// over the file when [`Over::Whole`], else opens Save As, naming what a save over the file
    /// would lose; either goes on once the picture is saved (to the saved copy when the step
    /// goes nowhere). No goes and drops the turn, Cancel stays. With Save As already up, a close
    /// waits for its save and a step does nothing.
    pub(crate) fn leave(&mut self, to: Leave) -> Reply {
        if !self.turn_unsaved() {
            return self.go_to(to);
        }
        if let Some(s) = &mut self.saveas {
            if to == Leave::Quit {
                s.then = Some(to);
            }
            return Reply::none();
        }
        if (self.questions.iter()).any(|(_, q)| matches!(q, Question::Leave(..))) {
            return Reply::none();
        }
        let name = (self.folder.current())
            .map(reprisefs::bincap::label)
            .unwrap_or_default();
        let over = self.over();
        let text = match over {
            Over::Whole => tr!("save-turn-over", name = name),
            Over::Loses(l) => {
                let lines = [
                    (l.deep, "deep"),
                    (l.profile, "profile"),
                    (l.exif, "exif"),
                    (l.details, "details"),
                    (l.animated, "animated"),
                ];
                let lost: Vec<_> = (lines.into_iter())
                    .filter(|(lost, _)| *lost)
                    .map(|(_, what)| tr!("turn-loss", what = what))
                    .collect();
                [
                    tr!("save-turn-loses", name = name),
                    lost.join("\n"),
                    tr!("save-turn-copy"),
                ]
                .join("\n\n")
            }
            Over::Never => tr!("save-turn", name = name),
        };
        let fields = msgbox::Fields {
            text,
            icon: self.warn_icon.clone(),
            buttons: vec![dlgtemplate::yes(), dlgtemplate::no(), kit_tr!("cancel")],
            default: 0,
            min_text_h: None,
            min_w: 0,
            max_w: 0,
            shield: [false; 3],
        };
        let b = MsgBox::on_template(tr!("name"), Template::MessageBox, fields);
        self.questions.ask(b, Question::Leave(to, over));
        Reply::redraw_all()
    }

    fn go_to(&mut self, to: Leave) -> Reply {
        match to {
            Leave::Step(step) => self.step(step),
            Leave::Show(path) => {
                self.slide_due = None;
                self.show(path);
                Reply::redraw_all()
            }
            Leave::Quit => Reply {
                quit: true,
                ..Reply::none()
            },
        }
    }

    pub(crate) fn question_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self
            .questions
            .event(win, &ev, &self.dialog_text, &self.forms)
        {
            Answer::Closed(Question::Replace(path, how), Some(0)) => self.save_as(path, how),
            Answer::Closed(Question::Leave(to, Over::Whole), Some(0)) => {
                let Some(from) = self.shown() else {
                    return Reply::redraw_all();
                };
                let encode = self.encoder;
                self.start_save(from.path.clone(), move || turn_png(&from, encode));
                if let Some(s) = &mut self.saving {
                    s.then = Some(to);
                }
                Reply::redraw_all()
            }
            Answer::Closed(Question::Leave(to, _), Some(0)) => {
                self.saveas_dialog();
                if let Some(s) = &mut self.saveas {
                    s.then = Some(to);
                }
                Reply::redraw_all()
            }
            Answer::Closed(Question::Leave(to, _), Some(1)) => self.go_to(to),
            Answer::Closed(Question::Background(path), Some(b @ (0 | 1))) => self
                .background_on(&path, &answered_screens(b == 1, ctx))
                .and(Reply::redraw_all()),
            Answer::Closed(..) => Reply::redraw_all(),
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder as _;

    #[test]
    fn only_a_jpeg_turns_in_its_file() {
        let jpeg = |exif: Option<&[u8]>| {
            let mut b = Vec::new();
            let mut enc = image::codecs::jpeg::JpegEncoder::new(&mut b);
            if let Some(exif) = exif {
                enc.set_exif_metadata(exif.to_vec()).unwrap();
            }
            enc.write_image(&[0; 12], 2, 2, image::ExtendedColorType::Rgb8)
                .unwrap();
            b
        };
        let tagged = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        assert_eq!(Rewrite::of(&jpeg(Some(tagged))), Rewrite::Exif);
        assert_eq!(Rewrite::of(&jpeg(None)), Rewrite::Exif, "a new segment");
        assert_eq!(
            Rewrite::of(&jpeg(Some(b"MM\0*\0\0\x10\0"))),
            Rewrite::ScreenOnly(Why::Exif(orient::Stuck::Unreadable)),
            "IFD0 past the segment"
        );
        let png = encode(Pixels::Rgb(&[0; 12]), 2, 2, &saveas::types(90)[0]).unwrap();
        assert_eq!(Rewrite::of(&png), Rewrite::ScreenOnly(Why::Type));
        let bmp = encode(Pixels::Rgb(&[0; 12]), 2, 2, &Still::Bmp).unwrap();
        assert_eq!(Rewrite::of(&bmp), Rewrite::ScreenOnly(Why::Type));
    }

    #[test]
    fn exif_goes_into_a_jpeg_png_or_jpeg_xl_copy_and_reads_back_but_not_into_a_bmp() {
        use image::ImageDecoder as _;
        use std::io::Cursor;
        let tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        let px = Pixels::Rgb(&[0; 12]);
        let coded = |how: &Still| with_exif(&encode(px, 2, 2, how).unwrap(), how, tiff).unwrap();
        let jpeg = coded(&Still::Jpg(90));
        let png = coded(&Still::Png(PngLevel::Fast));
        let mut decoder = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&jpeg)).unwrap();
        assert_eq!(decoder.exif_metadata().unwrap().as_deref(), Some(&tiff[..]));
        let mut decoder = image::codecs::png::PngDecoder::new(Cursor::new(&png)).unwrap();
        assert_eq!(decoder.exif_metadata().unwrap().as_deref(), Some(&tiff[..]));
        let codestream = [0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12];
        let jxl = with_exif(&codestream, &saveas::types(90)[2], tiff).unwrap();
        assert!(jxl.starts_with(JXL_CONTAINER));
        assert!(jxl.ends_with(&[&[0, 0, 0, 14][..], b"jxlc", &codestream].concat()));
        for (file, name) in [(&jpeg, "jpeg"), (&png, "png"), (&jxl, "jxl")] {
            assert_eq!(exif_of(file), Some(&tiff[..]), "{name}");
        }
        let bmp = encode(px, 2, 2, &Still::Bmp).unwrap();
        assert_eq!(with_exif(&bmp, &Still::Bmp, tiff), None);
        let wide = [
            JXL_CONTAINER,
            b"\0\0\0\x01xml \0\0\0\0\0\0\0\x11<",
            b"\0\0\0\x10Exif\0\0\0\x02..MM",
        ]
        .concat();
        assert_eq!(exif_of(&wide), Some(&b"MM"[..]), "after a 64-bit box");
        let mut bad = png.clone();
        bad[33 + 8] ^= 1;
        assert_eq!(exif_of(&bad), None, "an eXIf with a wrong CRC");
    }

    #[test]
    fn a_jpeg_xl_copy_with_its_exif_box_still_decodes() {
        let tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0";
        let how = saveas::types(90)[2];
        // Only where reprise-encode is installed: a build tree's test binary has none beside it.
        let Ok(coded) = encode(Pixels::Rgb(&[200; 12]), 2, 2, &how) else {
            return;
        };
        let tagged = with_exif(&coded, &how, tiff).expect("a container");
        let d = (Decoders::default_set())
            .decode(&tagged, (u32::MAX, u32::MAX), Budget::viewer())
            .expect("decodes");
        assert_eq!((d.canvas.width, d.canvas.height), (2, 2));
        assert_eq!(exif_of(&tagged), Some(&tiff[..]));
    }

    #[test]
    fn only_a_png_of_pixel_chunks_alone_is_written_over_whole() {
        let png = encode(Pixels::Rgba(&[9; 16]), 2, 2, &saveas::types(90)[0]).unwrap();
        assert_eq!(Over::of(&png), Over::Whole);
        let bmp = encode(Pixels::Rgb(&[0; 12]), 2, 2, &Still::Bmp).unwrap();
        assert_eq!(Over::of(&bmp), Over::Never, "not a PNG");
        assert_eq!(Over::of(&png[..png.len() - 6]), Over::Never, "cut short");
        let after_ihdr = |kind: &[u8; 4]| {
            let mut b = png[..33].to_vec();
            b.extend([0, 0, 0, 0]);
            b.extend(kind);
            b.extend(crc32(kind).to_be_bytes());
            b.extend(&png[33..]);
            b
        };
        assert_eq!(
            Over::of(&after_ihdr(b"ABCD")),
            Over::Never,
            "an unknown critical chunk"
        );
        let trailer = [&png[..], b"PK\x03\x04"].concat();
        assert_eq!(Over::of(&trailer), Over::Never, "bytes past the end");
        let lost = |kinds: &[&[u8; 4]]| {
            let mut b = png.clone();
            for k in kinds {
                b = [&b[..33], &after_ihdr(k)[33..45], &b[33..]].concat();
            }
            Over::of(&b)
        };
        assert_eq!(
            lost(&[b"sBIT", b"cICP"]),
            Over::Loses(Losses {
                profile: true,
                details: true,
                ..Losses::default()
            })
        );
        assert_eq!(
            lost(&[b"iCCP", b"sRGB"]),
            Over::Loses(Losses {
                profile: true,
                ..Losses::default()
            })
        );
        assert_eq!(lost(&[b"sRGB", b"gAMA", b"cHRM", b"pHYs"]), Over::Whole);
        let tiff = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let exif = chunk(*b"eXIf", tiff).unwrap();
        assert_eq!(
            Over::of(&with_chunks(&png, std::slice::from_ref(&exif)).unwrap()),
            Over::Whole
        );
        let exif_lost = Over::Loses(Losses {
            exif: true,
            ..Losses::default()
        });
        let mut bad_crc = exif.clone();
        *bad_crc.last_mut().unwrap() ^= 1;
        let long = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x04\0\0\0\x01\0\0\0\x06\0\0\0\0";
        let end = png.len() - 12;
        let (kept, unread) = (ExifFate::Kept, ExifFate::Lost);
        for (file, want, fate, why) in [
            (
                with_chunks(&png, &[exif.clone(), exif.clone()]),
                Over::Whole,
                kept,
                "twice",
            ),
            (
                with_chunks(&png, &[chunk(*b"eXIf", long).unwrap()]),
                Over::Whole,
                kept,
                "a LONG Orientation",
            ),
            (
                Some([&png[..end], &exif, &png[end..]].concat()),
                exif_lost,
                kept,
                "after IDAT, where the screen shows no facing from it",
            ),
            (
                with_chunks(&png, &[bad_crc]),
                exif_lost,
                unread,
                "a wrong CRC",
            ),
            (
                with_chunks(&png, &[chunk(*b"eXIf", b"").unwrap()]),
                exif_lost,
                unread,
                "an IFD0 that does not parse",
            ),
        ] {
            let file = file.unwrap();
            assert_eq!(Over::of(&file), want, "{why}");
            assert_eq!(
                ExifFate::of(&file),
                fate,
                "{why}: what Save As does with it"
            );
        }
        let details = Over::Loses(Losses {
            details: true,
            ..Losses::default()
        });
        assert_eq!(lost(&[b"pHYs", b"pHYs"]), details, "twice");
        let phys = |crc: u32| {
            let mut c = [0, 0, 0, 9].to_vec();
            c.extend(b"pHYs\0\0\0\x01\0\0\x10\0\x01");
            c.extend(crc.wrapping_add(crc32(&c[4..])).to_be_bytes());
            [&png[..33], &c, &png[33..]].concat()
        };
        assert_eq!(Over::of(&phys(0)), Over::Whole);
        assert_eq!(Over::of(&phys(1)), details, "a wrong CRC");
        let end = png.len() - 12;
        let after_idat = [&png[..end], &after_ihdr(b"gAMA")[33..45], &png[end..]].concat();
        assert_eq!(Over::of(&after_idat), details, "out of its place");
        assert_eq!(
            Over::of(&[&after_ihdr(b"pHYs")[..45], &after_ihdr(b"ABCD")[33..]].concat()),
            Over::Never,
            "an unknown critical chunk beside a carried one"
        );
        assert_eq!(
            lost(&[b"acTL"]),
            Over::Loses(Losses {
                animated: true,
                ..Losses::default()
            })
        );
    }
}
