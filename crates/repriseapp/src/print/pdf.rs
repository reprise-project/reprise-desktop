//! A print job's PDF. A text page is its glyphs set in the font files they are drawn from,
//! embedded subset to the glyphs used (a variable font's as Type 3 glyphs drawn from its
//! outlines), with a ToUnicode map so the text copies and searches. Any other page is one picture
//! placed on it: a JPEG file as it is, else its pixels deflated.

use flate2::Compression;
use flate2::write::ZlibEncoder;
use font::{Font, Kind, TYPE3_GLYPHS};
use reprisekit::raster::Canvas;
use reprisekit::text::FaceFile;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write;

mod font;
mod jpeg;
pub use jpeg::Jpeg;

/// A picture's 8-bit samples, deflated: a byte per pixel when every pixel is grey, else three.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub gray: bool,
    pub deflated: Vec<u8>,
}

impl Image {
    /// `c` laid over white paper, deflated a row at a time so no raw copy of it is made.
    pub fn from_canvas(c: &Canvas) -> Image {
        let (w, h) = c.device_size();
        let rgb = |p: u32| {
            let a = p >> 24;
            let paper = 255 - a;
            [(p >> 16) & 255, (p >> 8) & 255, p & 255].map(|v| (v + paper).min(255) as u8)
        };
        let gray = c.pixels.iter().all(|&p| {
            let [r, g, b] = rgb(p);
            r == g && g == b
        });
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        let mut row = Vec::with_capacity(w as usize * 3);
        for line in c.pixels.chunks(w.max(1) as usize) {
            row.clear();
            match gray {
                true => row.extend(line.iter().map(|&p| rgb(p)[0])),
                false => row.extend(line.iter().flat_map(|&p| rgb(p))),
            }
            z.write_all(&row).expect("writing to a Vec cannot fail");
        }
        Image {
            width: w,
            height: h,
            gray,
            deflated: z.finish().expect("writing to a Vec cannot fail"),
        }
    }
}

/// A page `size` points (1/72 inch) wide and tall.
pub struct Page {
    pub size: (f64, f64),
    pub content: Content,
}

pub enum Content {
    /// `image` drawn into `at`: x and y from the page's top left, width and height, in points.
    Picture {
        image: Image,
        at: [f64; 4],
    },
    /// `jpeg` facing as its file says, then turned `turns` quarter turns clockwise, drawn into
    /// `at` (as [`Content::Picture`]'s).
    Jpeg {
        jpeg: Jpeg,
        at: [f64; 4],
        turns: u8,
    },
    Text(Vec<TextRun>),
    /// A page [`Writer::copy`] copied, turned `turns` quarter turns clockwise and drawn into
    /// `at` (as [`Content::Picture`]'s).
    Form {
        form: Form,
        at: [f64; 4],
        turns: u8,
    },
}

/// Pages of another PDF copied as form objects, numbered from the id [`Writer::copy`] gives:
/// `bytes` holds the objects back to back, object `first + k` at `offsets[k]`. `forms` holds,
/// for each page asked, its form, or none when the page did not copy.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copied {
    pub bytes: Vec<u8>,
    pub offsets: Vec<usize>,
    pub forms: Vec<Option<Form>>,
}

impl Copied {
    /// Whether the objects are numbered from `first` in the order they sit, each at its offset,
    /// and every form is one of them with a size to draw.
    fn holds(&self, first: usize) -> bool {
        let objects = first..first + self.offsets.len();
        let ascending = self.offsets.windows(2).all(|w| w[0] < w[1]);
        let headed = self.offsets.iter().enumerate().all(|(k, &at)| {
            let head = format!("{} 0 obj", first + k);
            self.bytes
                .get(at..)
                .is_some_and(|b| b.starts_with(head.as_bytes()))
        });
        let forms = self.forms.iter().flatten().all(|f| {
            objects.contains(&f.id)
                && [f.size.0, f.size.1]
                    .iter()
                    .all(|v| v.is_finite() && *v > 0.0)
        });
        ascending && headed && forms && self.bytes.last().is_none_or(|&b| b == b'\n')
    }
}

/// A copied page: its form object, drawing over `size` points from its origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Form {
    pub id: usize,
    pub size: (f64, f64),
}

/// Glyphs on one baseline at one size, their ink cut at `clip` (x and y from the page's top
/// left, width and height). Lengths are points, y from the page's top.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub clip: [f64; 4],
    pub baseline: f64,
    /// The em.
    pub size: f64,
    /// How far right a point moves per unit above the baseline.
    pub slant: f64,
    pub glyphs: Vec<Glyph>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    /// Its pen x.
    pub x: f64,
    pub face: FaceFile,
    pub gid: u16,
    /// What it reads as.
    pub text: String,
}

/// The document written to `out` as its pages come: the catalog first, then a page, its content
/// and its picture per [`Writer::page`], and at [`Writer::finish`] the fonts, the page tree and
/// the cross-reference table that finds them. Only each object's offset is kept, not its bytes.
pub struct Writer<W: Write = Vec<u8>> {
    out: W,
    /// Bytes written to `out`.
    at: usize,
    /// The first write that failed; nothing is written after it.
    failed: Option<std::io::Error>,
    /// Each object's offset, by number from 1; 0 while reserved.
    offsets: Vec<usize>,
    pages: Vec<usize>,
    fonts: Vec<Font>,
    /// Faces that cannot be embedded.
    refused: Vec<FaceFile>,
    /// The form objects [`Writer::copy`] wrote.
    forms: BTreeSet<usize>,
}

const CATALOG: usize = 1;
const PAGE_TREE: usize = 2;
/// The cross-reference table holds each offset in ten digits.
const LAST_OFFSET: usize = 9_999_999_999;

impl Default for Writer {
    fn default() -> Writer {
        Writer::new()
    }
}

impl Writer {
    pub fn new() -> Writer {
        Writer::to(Vec::new())
    }
}

impl<W: Write> Writer<W> {
    pub fn to(out: W) -> Writer<W> {
        let mut w = Writer {
            out,
            at: 0,
            failed: None,
            offsets: Vec::new(),
            pages: Vec::new(),
            fonts: Vec::new(),
            refused: Vec::new(),
            forms: BTreeSet::new(),
        };
        w.put(b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n");
        let (catalog, tree) = (w.reserve(), w.reserve());
        debug_assert_eq!((catalog, tree), (CATALOG, PAGE_TREE));
        w.object(CATALOG, b"<< /Type /Catalog /Pages 2 0 R >>");
        w
    }

    /// Whether a write has failed, after which pages add nothing.
    pub fn failed(&self) -> bool {
        self.failed.is_some()
    }

    fn put(&mut self, bytes: &[u8]) {
        if self.failed.is_some() {
            return;
        }
        if self.at + bytes.len() > LAST_OFFSET {
            self.failed = Some(std::io::ErrorKind::FileTooLarge.into());
            return;
        }
        match self.out.write_all(bytes) {
            Ok(()) => self.at += bytes.len(),
            Err(e) => self.failed = Some(e),
        }
    }

    fn reserve(&mut self) -> usize {
        self.offsets.push(0);
        self.offsets.len()
    }

    fn object(&mut self, id: usize, body: &[u8]) {
        self.object_parts(id, &[body]);
    }

    fn object_parts(&mut self, id: usize, body: &[&[u8]]) {
        self.offsets[id - 1] = self.at;
        self.put(format!("{id} 0 obj\n").as_bytes());
        for part in body {
            self.put(part);
        }
        self.put(b"\nendobj\n");
    }

    /// The objects `make` copies, numbered from the id it is given, written whole; their forms,
    /// one for each page `make` was asked for, or none when it copied nothing or its objects do
    /// not sit where it says.
    pub fn copy(&mut self, make: impl FnOnce(usize) -> Option<Copied>) -> Vec<Option<Form>> {
        let first = self.offsets.len() + 1;
        let Some(copied) = make(first) else {
            return Vec::new();
        };
        if !copied.holds(first) {
            log::warn!("print: the copied pages' objects are not where they say");
            return Vec::new();
        }
        let at = self.at;
        self.offsets.extend(copied.offsets.iter().map(|o| at + o));
        self.put(&copied.bytes);
        self.forms
            .extend(copied.forms.iter().flatten().map(|f| f.id));
        copied.forms
    }

    /// `p` added as the next page; `false`, adding nothing, for a text page whose glyphs a font
    /// cannot embed or a form this writer did not copy, which the caller then sends as a
    /// picture.
    pub fn page(&mut self, p: &Page) -> bool {
        match &p.content {
            Content::Text(runs) if !self.admit(runs) => return false,
            Content::Form { form, .. } if !self.forms.contains(&form.id) => return false,
            _ => {}
        }
        let (id, contents) = (self.reserve(), self.reserve());
        self.pages.push(id);
        let (w, h) = p.size;
        let (resources, draw) = match &p.content {
            Content::Picture { image, at } => {
                let [x, y, iw, ih] = *at;
                let draw = format!(
                    "q {} 0 0 {} {} {} cm /Im0 Do Q",
                    num(iw),
                    num(ih),
                    num(x),
                    num(h - y - ih)
                );
                let shape = (image.width, image.height, image.gray);
                let im = self.image(shape, "/FlateDecode", &image.deflated);
                (
                    format!("/XObject << /Im0 {im} 0 R >>"),
                    stream("", draw.as_bytes()),
                )
            }
            Content::Jpeg { jpeg, at, turns } => {
                let [x, y, aw, ah] = *at;
                let at = [x, h - y - ah, aw, ah];
                let m = faced(jpeg.mirror, at, jpeg.turns + turns).map(|v| decimals(v, 5));
                let draw = format!("q {} cm /Im0 Do Q", m.join(" "));
                let shape = (jpeg.width, jpeg.height, jpeg.gray);
                let im = self.image(shape, "/DCTDecode", &jpeg.data);
                (
                    format!("/XObject << /Im0 {im} 0 R >>"),
                    stream("", draw.as_bytes()),
                )
            }
            Content::Text(runs) => {
                let (draw, used) = self.text(runs, h);
                let fonts: String = (used.iter())
                    .map(|&(f, part)| format!("/{} {} 0 R ", name(f, part), self.font_id(f, part)))
                    .collect();
                let draw = stream("/Filter /FlateDecode ", &deflate(draw.as_bytes()));
                (format!("/Font << {fonts}>>"), draw)
            }
            Content::Form { form, at, turns } => {
                let [x, y, aw, ah] = *at;
                // A scale rounded to two places would move a page's far edge by points.
                let m = placed(form.size, [x, h - y - ah, aw, ah], *turns).map(|v| decimals(v, 5));
                let draw = format!(
                    "q {} {} {} {} re W n {} cm /Fm0 Do Q",
                    num(x),
                    num(h - y - ah),
                    num(aw),
                    num(ah),
                    m.join(" ")
                );
                let resources = format!("/XObject << /Fm0 {} 0 R >>", form.id);
                (resources, stream("", draw.as_bytes()))
            }
        };
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {contents} 0 R \
             /Resources << {resources} >> >>",
            num(w),
            num(h),
        );
        self.object(id, page.as_bytes());
        self.object(contents, &draw);
        true
    }

    /// A picture object of `width` x `height` 8-bit samples, grey or RGB, coded as `filter`
    /// says in `data`.
    fn image(
        &mut self,
        (width, height, gray): (u32, u32, bool),
        filter: &str,
        data: &[u8],
    ) -> usize {
        let id = self.reserve();
        let space = if gray { "DeviceGray" } else { "DeviceRGB" };
        let dict = format!(
            "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /{space} \
             /BitsPerComponent 8 /Filter {filter} "
        );
        let head = stream_head(&dict, data.len());
        self.object_parts(id, &[&head, data, STREAM_END]);
        id
    }

    /// Whether every glyph of `runs` embeds: each font they use opens and embeds them with the
    /// glyphs it holds so far (a subset of its file holding them all, or each drawn from its
    /// outline). When all do, those glyphs join their fonts.
    fn admit(&mut self, runs: &[TextRun]) -> bool {
        let mut wanted: Vec<(usize, Vec<u16>)> = Vec::new();
        for g in runs.iter().flat_map(|r| &r.glyphs) {
            let Some(f) = self.font(&g.face) else {
                return false;
            };
            match wanted.iter_mut().find(|(i, _)| *i == f) {
                Some((_, gids)) => gids.push(g.gid),
                None => wanted.push((f, vec![g.gid])),
            }
        }
        let mut subsets = Vec::with_capacity(wanted.len());
        for (f, gids) in wanted {
            let Ok(grown) = self.fonts[f].with(&gids) else {
                log::warn!(
                    "print: cannot embed glyphs of {}",
                    self.fonts[f].face.0.display()
                );
                return false;
            };
            subsets.push((f, grown));
        }
        for (f, grown) in subsets {
            self.fonts[f].take(grown);
        }
        true
    }

    /// The content stream drawing `runs` on a page `h` points tall, and the fonts it uses.
    fn text(&mut self, runs: &[TextRun], h: f64) -> (String, BTreeSet<(usize, usize)>) {
        let mut used = BTreeSet::new();
        let mut out = String::new();
        for run in runs.iter().filter(|r| !r.glyphs.is_empty()) {
            let [x, y, cw, ch] = run.clip;
            let _ = writeln!(
                out,
                "q {} {} {} {} re W n BT",
                num(x),
                num(h - y - ch),
                num(cw),
                num(ch)
            );
            let (size, base) = (run.size.max(0.01), h - run.baseline);
            let (mut font, mut pen, mut tj) = (None, 0.0, String::new());
            for g in &run.glyphs {
                let f = self.font(&g.face).expect("admitted");
                let code = self.fonts[f].cid(g.gid, &g.text);
                let part = (f, code.part);
                used.insert(part);
                if font != Some(part) {
                    flush(&mut out, &mut tj);
                    let _ = writeln!(
                        out,
                        "/{} {} Tf 1 0 {} 1 {} {} Tm",
                        name(f, code.part),
                        num(size),
                        num(run.slant),
                        num(g.x),
                        num(base)
                    );
                    (font, pen) = (Some(part), g.x);
                } else {
                    let adjust = ((pen - g.x) * 1000.0 / size * 100.0).round() / 100.0;
                    if adjust != 0.0 {
                        let _ = write!(tj, " {}", num(adjust));
                        pen -= adjust * size / 1000.0;
                    }
                }
                match code.read {
                    true => {
                        let _ = write!(tj, "<{}>", code.hex);
                    }
                    // The glyph reads as other text elsewhere, which its ToUnicode entry holds.
                    false => {
                        flush(&mut out, &mut tj);
                        let _ = writeln!(
                            out,
                            "/Span << /ActualText <FEFF{}> >> BDC [<{}>] TJ EMC",
                            utf16_hex(&g.text),
                            code.hex
                        );
                    }
                }
                pen += code.width * size / 1000.0;
            }
            flush(&mut out, &mut tj);
            out.push_str("ET Q\n");
        }
        (out, used)
    }

    /// The font set in `face`, opened at first use; `None` when it cannot be embedded.
    fn font(&mut self, face: &FaceFile) -> Option<usize> {
        if let Some(i) = self.fonts.iter().position(|f| f.face == *face) {
            return Some(i);
        }
        if self.refused.contains(face) {
            return None;
        }
        match Font::open(face) {
            Some(f) => {
                self.fonts.push(f);
                Some(self.fonts.len() - 1)
            }
            None => {
                log::warn!("print: cannot embed {} (face {})", face.0.display(), face.1);
                self.refused.push(face.clone());
                None
            }
        }
    }

    /// Font object `part` of font `f`, numbered at its first page with any part before it that
    /// has no number yet.
    fn font_id(&mut self, f: usize, part: usize) -> usize {
        while self.fonts[f].ids.len() <= part {
            let id = self.reserve();
            self.fonts[f].ids.push(id);
        }
        self.fonts[f].ids[part]
    }

    /// The document ended in `out`; the first write to it that failed, if any did.
    pub fn finish(mut self) -> std::io::Result<W> {
        for f in std::mem::take(&mut self.fonts) {
            match &f.kind {
                Kind::Subset { .. } => {
                    if let Some(&id) = f.ids.first() {
                        let program = f.program();
                        if program.is_none() {
                            log::warn!(
                                "print: cannot subset {}; its text names the font unembedded",
                                f.face.0.display()
                            );
                        }
                        self.embed(id, &f, program.as_deref());
                    }
                }
                Kind::Drawn { .. } => self.embed_drawn(&f),
            }
        }
        let kids: Vec<String> = self.pages.iter().map(|id| format!("{id} 0 R")).collect();
        let tree = format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            self.pages.len()
        );
        self.object(PAGE_TREE, tree.as_bytes());
        let xref = self.at;
        let size = self.offsets.len() + 1;
        let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for o in &self.offsets {
            let _ = writeln!(table, "{o:010} 00000 n ");
        }
        let _ = write!(
            table,
            "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        );
        self.put(table.as_bytes());
        match self.failed.take() {
            Some(e) => Err(e),
            None => self.out.flush().map(|()| self.out),
        }
    }

    /// `f` as Type0 font object `id` with Identity-H: its CID font, descriptor, font `program`
    /// and ToUnicode map. A TrueType subset is a FontFile2; a CFF subset's `CFF ` table,
    /// CID-keyed by the subsetter, is a FontFile3 of subtype CIDFontType0C. With no program the
    /// font goes by its own name, and a TrueType one maps each CID to its glyph in the file.
    fn embed(&mut self, id: usize, f: &Font, program: Option<&[u8]>) {
        let facts = f.facts();
        let name = match program {
            Some(_) => format!("{}+{}", f.tag(), facts.name),
            None => facts.name.clone(),
        };
        let (cid_font, descriptor, cmap) = (self.reserve(), self.reserve(), self.reserve());
        let type0 = format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H \
             /DescendantFonts [{cid_font} 0 R] /ToUnicode {cmap} 0 R >>"
        );
        self.object(id, type0.as_bytes());
        let widths: Vec<String> = f.cids.iter().map(|(_, w)| num(*w)).collect();
        let is_cff = f.is_cff();
        let to_gid = match (is_cff, &f.kind) {
            (true, _) => String::new(),
            (false, Kind::Subset { glyphs }) if program.is_none() => {
                let map: Vec<u8> = glyphs.remapped_gids().flat_map(u16::to_be_bytes).collect();
                let map_id = self.reserve();
                self.object(map_id, &stream("/Filter /FlateDecode ", &deflate(&map)));
                format!(" /CIDToGIDMap {map_id} 0 R")
            }
            (false, _) => " /CIDToGIDMap /Identity".to_string(),
        };
        let cid = format!(
            "<< /Type /Font /Subtype /CIDFontType{} /BaseFont /{name} \
             /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
             /FontDescriptor {descriptor} 0 R /DW 0 /W [0 [{}]]{} >>",
            if is_cff { 0 } else { 2 },
            widths.join(" "),
            to_gid,
        );
        self.object(cid_font, cid.as_bytes());
        let file = program.map_or(String::new(), |program| {
            let (key, dict) = match is_cff {
                true => (
                    "FontFile3",
                    "/Subtype /CIDFontType0C /Filter /FlateDecode ".to_string(),
                ),
                false => (
                    "FontFile2",
                    format!("/Length1 {} /Filter /FlateDecode ", program.len()),
                ),
            };
            let file_id = self.reserve();
            self.object(file_id, &stream(&dict, &deflate(program)));
            format!(" /{key} {file_id} 0 R")
        });
        let em = |v: f64| num(v * 1000.0 / facts.units_per_em);
        let flags = 4 | u32::from(facts.fixed_pitch) | u32::from(facts.italic) << 6;
        let desc = format!(
            "<< /Type /FontDescriptor /FontName /{name} /Flags {flags} /FontBBox [{}] \
             /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV 80{file} >>",
            facts.bbox.map(em).join(" "),
            num(facts.italic_angle),
            em(facts.ascent),
            em(facts.descent),
            em(facts.cap_height),
        );
        self.object(descriptor, desc.as_bytes());
        let cmap_data = to_unicode(&f.cids, 2);
        self.object(
            cmap,
            &stream("/Filter /FlateDecode ", &deflate(cmap_data.as_bytes())),
        );
    }

    /// Drawn font `f` as Type 3 fonts, one per object number it took, each with its glyph
    /// procedures and ToUnicode map. Its glyphs are in thousandths of an em, named by code.
    fn embed_drawn(&mut self, f: &Font) {
        let Kind::Drawn { procs, .. } = &f.kind else {
            return;
        };
        let parts = procs.chunks(TYPE3_GLYPHS).zip(f.cids.chunks(TYPE3_GLYPHS));
        for (&id, (procs, cids)) in f.ids.iter().zip(parts) {
            let mut charprocs = String::new();
            let mut bbox = [0.0f64; 4];
            for (code, (proc, b)) in procs.iter().enumerate() {
                let p = self.reserve();
                self.object(
                    p,
                    &stream("/Filter /FlateDecode ", &deflate(proc.as_bytes())),
                );
                let _ = write!(charprocs, "/g{code} {p} 0 R ");
                bbox = [
                    bbox[0].min(b[0]),
                    bbox[1].min(b[1]),
                    bbox[2].max(b[2]),
                    bbox[3].max(b[3]),
                ];
            }
            let names: String = (0..procs.len()).map(|c| format!("/g{c}")).collect();
            let widths: Vec<String> = cids.iter().map(|(_, w)| num(*w)).collect();
            let cmap = self.reserve();
            let font = format!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [{}] \
                 /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << {charprocs}>> \
                 /Encoding << /Type /Encoding /Differences [0 {names}] >> \
                 /FirstChar 0 /LastChar {} /Widths [{}] /Resources << >> /ToUnicode {cmap} 0 R >>",
                bbox.map(num).join(" "),
                procs.len() - 1,
                widths.join(" "),
            );
            self.object(id, font.as_bytes());
            let cmap_data = to_unicode(cids, 1);
            self.object(
                cmap,
                &stream("/Filter /FlateDecode ", &deflate(cmap_data.as_bytes())),
            );
        }
    }
}

/// The resource name of font object `part` of font `f`.
fn name(f: usize, part: usize) -> String {
    match part {
        0 => format!("F{f}"),
        part => format!("F{f}-{part}"),
    }
}

/// `tj`, a TJ array's insides, ended into `out` and emptied.
fn flush(out: &mut String, tj: &mut String) {
    if !tj.is_empty() {
        let _ = writeln!(out, "[{tj}] TJ");
        tj.clear();
    }
}

fn utf16_hex(text: &str) -> String {
    text.encode_utf16().map(|u| format!("{u:04X}")).collect()
}

/// A ToUnicode CMap mapping each glyph of a font (by its code, `bytes` long) to the text in
/// `cids`.
fn to_unicode(cids: &[(String, f64)], bytes: usize) -> String {
    let mapped: Vec<(usize, &str)> = (cids.iter().enumerate())
        .filter(|(_, (text, _))| !text.is_empty())
        .map(|(cid, (text, _))| (cid, text.as_str()))
        .collect();
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n",
    );
    let (lo, hi) = (format!("{:0w$X}", 0, w = 2 * bytes), "F".repeat(2 * bytes));
    let _ = writeln!(
        out,
        "1 begincodespacerange\n<{lo}> <{hi}>\nendcodespacerange"
    );
    for block in mapped.chunks(100) {
        let _ = writeln!(out, "{} beginbfchar", block.len());
        for (cid, text) in block {
            let _ = writeln!(out, "<{cid:0w$X}> <{}>", utf16_hex(text), w = 2 * bytes);
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(data).expect("writing to a Vec cannot fail");
    z.finish().expect("writing to a Vec cannot fail")
}

/// The matrix that draws a form over `size` points from its origin, turned `turns` quarter
/// turns clockwise, onto `at`: x and y of its bottom left, width and height, in points.
fn placed((fw, fh): (f64, f64), [x, y, w, h]: [f64; 4], turns: u8) -> [f64; 6] {
    match turns % 4 {
        0 => [w / fw, 0.0, 0.0, h / fh, x, y],
        1 => [0.0, -h / fw, w / fh, 0.0, x, y + h],
        2 => [-w / fw, 0.0, 0.0, -h / fh, x + w, y + h],
        _ => [0.0, h / fw, -w / fh, 0.0, x + w, y],
    }
}

/// The matrix that draws a picture, which fills the unit square, onto `at` (as [`placed`]'s)
/// mirrored left to right when `mirror`, then turned `turns` quarter turns clockwise.
fn faced(mirror: bool, at: [f64; 4], turns: u8) -> [f64; 6] {
    let [a, b, c, d, e, f] = placed((1.0, 1.0), at, turns);
    match mirror {
        // x to 1 - x ahead of the turn.
        true => [-a, -b, c, d, a + e, b + f],
        false => [a, b, c, d, e, f],
    }
}

/// The document of `pages` in one go; every page must be taken.
#[cfg(test)]
pub fn write(pages: &[Page]) -> Vec<u8> {
    let mut w = Writer::new();
    for p in pages {
        assert!(w.page(p), "a page refused");
    }
    w.finish().expect("writing to a Vec cannot fail")
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut s = stream_head(dict, data.len());
    s.extend(data);
    s.extend(STREAM_END);
    s
}

fn stream_head(dict: &str, len: usize) -> Vec<u8> {
    format!("<< {dict}/Length {len} >>\nstream\n").into_bytes()
}

const STREAM_END: &[u8] = b"\nendstream";

/// `v` with at most two decimals, as PDF numbers are written.
fn num(v: f64) -> String {
    decimals(v, 2)
}

/// `v` with at most `places` decimals.
fn decimals(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s {
        "-0" => "0".into(),
        s => s.into(),
    }
}

#[cfg(test)]
pub(crate) mod read;
#[cfg(test)]
mod tests;
