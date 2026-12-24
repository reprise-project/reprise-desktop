//! What a program prints, cut into pages away from its event loop. Text prints as glyphs; other
//! pages are drawn and deflated one at a time, so a long document holds one raw page at once.

use super::{DPI, pdf};
use crate::decode::{Budget, Decoders};
use reprisekit::controls::imageview;
use reprisekit::controls::multiedit::{Metrics, Row};
use reprisekit::controls::pagesetup::{self, PageSetup, points};
use reprisekit::controls::printdlg::Range;
use reprisekit::controls::printpage::{self, Frame, Run, Stamp, band};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::FontConfig;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// In points.
const MAX_PT: u32 = 1000;

/// The most pages one [`PageCopier`] call is asked for, so each answers within a page's time.
const COPY_BATCH: u32 = 50;

/// An empty `family` is the fixed-pitch face plain text is set in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextFont {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub pt: u32,
}

impl TextFont {
    fn px(&self) -> u32 {
        self.pt.clamp(1, MAX_PT) * DPI as u32 / 72
    }

    /// A renderer cannot cross threads, so each thread loads its own.
    fn load(&self) -> TextRenderer {
        match self.family.is_empty() {
            true => TextRenderer::monospace(self.px()),
            false => TextRenderer::load(&FontConfig {
                family: vec![self.family.clone()],
                size_px: self.px(),
                antialias: true,
                ..FontConfig::default()
            }),
        }
    }

    fn metrics(&self, face: &TextRenderer) -> Metrics {
        Metrics {
            bold: self.bold,
            ..Metrics::for_font(face, self.px())
        }
    }
}

pub enum Doc {
    Text {
        font: TextFont,
        lines: Vec<String>,
    },
    /// A picture turned `turns` quarter turns clockwise, made at `dpi` dots per inch. Hand over
    /// the full size; laying out shrinks it. A job holds the file `jpeg` instead of `picture`
    /// while it still holds the picture.
    Picture {
        picture: Arc<Canvas>,
        turns: u8,
        dpi: u32,
        jpeg: Option<JpegFile>,
    },
    /// A document's pages, `sizes` in points, each on its own sheet. `copy` copies pages into a
    /// job as they are, so their text stays text; `draw` draws the others, and all of Print
    /// Preview's. A page neither gives prints blank. A `protected` one loses its password in a PDF.
    Pages {
        sizes: Vec<(f32, f32)>,
        draw: PageDrawer,
        copy: Option<PageCopier>,
        protected: bool,
    },
    /// Picture files, each read as its sheet prints and turned upright. A sheet is turned to its
    /// picture's shape. A file that does not decode is left out. Print Preview shows none.
    Files(Vec<PathBuf>),
}

/// The file a [`Doc::Picture`] was decoded from, used when it is a [`pdf::Jpeg`] of the picture's
/// size and `same` accepts its bytes.
#[derive(Clone)]
pub struct JpegFile {
    pub path: PathBuf,
    pub same: SameFile,
}

/// Whether a file's bytes still hold the picture shown, called on the print thread.
pub type SameFile = Arc<dyn Fn(&[u8]) -> bool + Send + Sync>;

impl JpegFile {
    fn read(&self, size: (u32, u32)) -> Option<pdf::Jpeg> {
        let bytes = reprisefs::ops::read_regular(&self.path, Budget::viewer().file).ok()?;
        if !(self.same)(&bytes) {
            return None;
        }
        pdf::Jpeg::of(Arc::new(bytes)).filter(|j| j.size() == size)
    }
}

/// Page and `(width, height)` in px. Called on the print thread.
pub type PageDrawer = Arc<dyn Fn(u32, (u32, u32)) -> Option<Canvas> + Send + Sync>;

/// Pages (from 0) of a [`Doc::Pages`] and the first object id to use. Called on the print thread.
pub type PageCopier = Arc<dyn Fn(std::ops::Range<u32>, usize) -> Option<pdf::Copied> + Send + Sync>;

/// By page, from 0.
pub type Copies = BTreeMap<u32, pdf::Form>;

#[derive(Debug, Default, PartialEq)]
pub struct Missed {
    /// Pages (from 0) the drawer could not draw, handed over blank.
    pub blank: Vec<u32>,
    /// Names of the picture files that did not decode.
    pub left_out: Vec<String>,
    /// No page was handed over.
    pub nothing: bool,
}

/// A [`Doc`] cut into pages at a page setup.
pub struct Laid {
    doc: Doc,
    setup: PageSetup,
    /// For a text's header and footer.
    title: String,
    /// A text's rows, page by page; a picture is one page.
    rows: Vec<Vec<Row>>,
    /// Hundredths of a millimetre.
    picture_at: Rect,
    /// Before it was shrunk; its JPEG file must have the same.
    picture_size: (u32, u32),
}

impl Laid {
    pub fn new(doc: Doc, setup: PageSetup, title: &str) -> Laid {
        let (mut picture_at, mut picture_size) = (Rect::default(), (0, 0));
        let (doc, rows) = match doc {
            Doc::Text { font, lines } => {
                let face = font.load();
                let (w, h) = body_px(&setup);
                let face = face_of(&face, &font);
                let rows = printpage::text_pages(face, &font.metrics(face), &lines, w, h);
                (Doc::Text { font, lines }, rows)
            }
            Doc::Picture {
                picture,
                turns,
                dpi,
                jpeg,
            } => {
                picture_size = (picture.width, picture.height);
                picture_at = picture_place(&setup, picture_size, turns, dpi);
                let picture = shrunk(picture, turns, picture_at);
                (
                    Doc::Picture {
                        picture,
                        turns,
                        dpi,
                        jpeg,
                    },
                    vec![Vec::new()],
                )
            }
            Doc::Pages {
                sizes,
                draw,
                copy,
                protected,
            } => {
                let rows = vec![Vec::new(); sizes.len()];
                (
                    Doc::Pages {
                        sizes,
                        draw,
                        copy,
                        protected,
                    },
                    rows,
                )
            }
            Doc::Files(files) => {
                let rows = vec![Vec::new(); files.len()];
                (Doc::Files(files), rows)
            }
        };
        Laid {
            doc,
            setup,
            title: title.into(),
            rows,
            picture_at,
            picture_size,
        }
    }

    pub fn pages(&self) -> u32 {
        self.rows.len() as u32
    }

    /// A PDF of it loses the password.
    pub fn protected(&self) -> bool {
        matches!(
            self.doc,
            Doc::Pages {
                protected: true,
                ..
            }
        )
    }

    pub fn setup(&self) -> &PageSetup {
        &self.setup
    }

    /// Empty for any document but a [`Doc::Pages`]. Stops when an ask of [`COPY_BATCH`] pages
    /// copies nothing or `pdf` fails.
    pub fn copy<W: Write>(&self, range: Range, pdf: &mut pdf::Writer<W>) -> Copies {
        let Doc::Pages {
            copy: Some(copy), ..
        } = &self.doc
        else {
            return Copies::new();
        };
        let pages = range.of(self.pages());
        let mut copies = Copies::new();
        for from in pages.clone().step_by(COPY_BATCH as usize) {
            if pdf.failed() {
                break;
            }
            let batch = from..pages.end.min(from.saturating_add(COPY_BATCH));
            let forms = pdf.copy(|first| copy(batch.clone(), first));
            if forms.is_empty() {
                break;
            }
            copies.extend(batch.zip(forms).filter_map(|(i, f)| Some((i, f?))));
        }
        copies
    }

    /// Hands each page of `range` to `out`. A text page with a glyph drawn from a bitmap (a colour
    /// emoji), or a page `out` refuses (returns `false` for) as its fonts do not embed, is handed
    /// over again drawn. No further page is drawn once `go` is false.
    pub fn render(
        &self,
        range: Range,
        copies: &Copies,
        go: impl Fn() -> bool,
        mut out: impl FnMut(pdf::Page) -> bool,
    ) -> Missed {
        if let Doc::Pages { sizes, draw, .. } = &self.doc {
            let mut blank = Vec::new();
            for i in range.of(self.pages()).take_while(|_| go()) {
                if let (Some(&form), Some(&size)) = (copies.get(&i), sizes.get(i as usize)) {
                    let (at, turns) = sheet_place(&self.setup, size);
                    let at = [at.x, at.y, at.width, at.height].map(points);
                    let content = pdf::Content::Form { form, at, turns };
                    if out(pdf::Page {
                        size: paper(&self.setup),
                        content,
                    }) {
                        continue;
                    }
                }
                if let Some((raw, at)) = self.drawn_page(sizes, draw, i, &mut blank) {
                    out(page(&self.setup, &raw.0, at));
                }
            }
            return Missed {
                blank,
                ..Missed::default()
            };
        }
        if let Doc::Files(files) = &self.doc {
            let (mut left_out, mut handed) = (Vec::new(), false);
            for i in range.of(self.pages()).take_while(|_| go()) {
                let Some(path) = files.get(i as usize) else {
                    continue;
                };
                match self.file_page(path) {
                    Some(p) => {
                        out(p);
                        handed = true;
                    }
                    None => left_out.push(file_name(path)),
                }
            }
            return Missed {
                blank: Vec::new(),
                left_out,
                nothing: !handed,
            };
        }
        if let Doc::Picture {
            jpeg: Some(file),
            turns,
            ..
        } = &self.doc
            && let Some(jpeg) = file.read(self.picture_size)
        {
            let at = self.picture_at;
            out(pdf::Page {
                size: paper(&self.setup),
                content: pdf::Content::Jpeg {
                    jpeg,
                    at: [at.x, at.y, at.width, at.height].map(points),
                    turns: *turns,
                },
            });
            return Missed::default();
        }
        let Doc::Text { font, lines } = &self.doc else {
            let blank = self.draw_while(range, &go, |_, c, at| {
                out(page(&self.setup, c, at));
            });
            return Missed {
                blank,
                ..Missed::default()
            };
        };
        let face = font.load();
        let face = face_of(&face, font);
        let m = font.metrics(face);
        let stamp = self.stamp();
        for i in range.of(self.pages()).take_while(|_| go()) {
            let Some((runs, size, at)) = self.text_sheet(face, &m, lines, i, &stamp) else {
                continue;
            };
            let glyphs = outlines(face, &m, &runs, size, at).map(|runs| pdf::Page {
                size: paper(&self.setup),
                content: pdf::Content::Text(runs),
            });
            if glyphs.is_some_and(&mut out) {
                continue;
            }
            let raw = Raw::new(printpage::draw_page(face, &m, &runs, size));
            out(page(&self.setup, &raw.0, at));
        }
        Missed::default()
    }

    /// Hands each page of `range`, drawn at [`DPI`], to `out`: its number from 0, its drawing and
    /// where that goes (hundredths of a millimetre). Returns the pages that came out blank. A
    /// [`Doc::Files`] draws none.
    pub fn draw(&self, range: Range, out: impl FnMut(u32, &Canvas, Rect)) -> Vec<u32> {
        self.draw_while(range, &|| true, out)
    }

    /// [`Laid::draw`], drawing no further page once `go` is false.
    fn draw_while(
        &self,
        range: Range,
        go: &dyn Fn() -> bool,
        mut out: impl FnMut(u32, &Canvas, Rect),
    ) -> Vec<u32> {
        let mut blank = Vec::new();
        match &self.doc {
            Doc::Text { font, lines } => {
                let face = font.load();
                let face = face_of(&face, font);
                let m = font.metrics(face);
                let stamp = self.stamp();
                for i in range.of(self.pages()).take_while(|_| go()) {
                    let Some((runs, size, at)) = self.text_sheet(face, &m, lines, i, &stamp) else {
                        continue;
                    };
                    let raw = Raw::new(printpage::draw_page(face, &m, &runs, size));
                    out(i, &raw.0, at);
                }
            }
            Doc::Picture { picture, turns, .. } => {
                let size = imageview::turned((picture.width, picture.height), *turns);
                let at = self.picture_at;
                let drawn = fitted(size, at);
                let raw = Raw::new(imageview::render(picture, *turns, drawn));
                out(0, &raw.0, at);
            }
            Doc::Pages { sizes, draw, .. } => {
                for i in range.of(self.pages()).take_while(|_| go()) {
                    if let Some((raw, at)) = self.drawn_page(sizes, draw, i, &mut blank) {
                        out(i, &raw.0, at);
                    }
                }
            }
            Doc::Files(_) => {}
        }
        blank
    }

    /// The JPEG as it is, else the picture decoded and shrunk to the px it prints at.
    fn file_page(&self, path: &Path) -> Option<pdf::Page> {
        let bytes = Arc::new(reprisefs::ops::read_regular(path, Budget::viewer().file).ok()?);
        if let Some(jpeg) = pdf::Jpeg::of(bytes.clone()) {
            let (sheet, at) = file_sheet(&self.setup, jpeg.size());
            return Some(pdf::Page {
                size: paper(&sheet),
                content: pdf::Content::Jpeg {
                    jpeg,
                    at: [at.x, at.y, at.width, at.height].map(points),
                    turns: 0,
                },
            });
        }
        let (sheet, raw, at) = self.decoded_file(&bytes)?;
        Some(page(&sheet, &raw.0, at))
    }

    /// The picture upright and shrunk, with the sheet turned to its shape.
    fn decoded_file(&self, bytes: &[u8]) -> Option<(PageSetup, Raw, Rect)> {
        let (w, h) = body_px(&self.setup);
        let long = w.max(h).max(1) as u32;
        let budget = Budget::viewer();
        let decoded = Decoders::default_set()
            .decode(bytes, (long, long), budget)
            .ok()?;
        let size = (decoded.canvas.width, decoded.canvas.height);
        let (sheet, at) = file_sheet(&self.setup, size);
        let picture = shrunk(Arc::new(decoded.canvas), 0, at);
        let picture = Arc::try_unwrap(picture).unwrap_or_else(|p| (*p).clone());
        Some((sheet, Raw::new(picture), at))
    }

    /// The drawing and where it goes (hundredths of a millimetre). A page `draw` cannot draw is
    /// blank and pushed to `blank`.
    fn drawn_page(
        &self,
        sizes: &[(f32, f32)],
        draw: &PageDrawer,
        i: u32,
        blank: &mut Vec<u32>,
    ) -> Option<(Raw, Rect)> {
        let &size = sizes.get(i as usize)?;
        let (at, turns) = sheet_place(&self.setup, size);
        let px = |v: i32| pagesetup::px(v, DPI).max(1) as u32;
        let asked = imageview::turned((px(at.width), px(at.height)), turns);
        let picture = draw(i, asked).map(|c| turned_page(c, turns));
        let raw = Raw::new(picture.unwrap_or_else(|| {
            blank.push(i);
            white()
        }));
        Some((raw, at))
    }

    /// The `&d` and `&t` of a header or footer; empty without one.
    fn stamp(&self) -> (String, String) {
        let s = &self.setup;
        match s.header.is_empty() && s.footer.is_empty() {
            true => Default::default(),
            false => now_stamp(),
        }
    }

    /// The runs, the px of the canvas they are set on and where it goes (hundredths of a
    /// millimetre).
    fn text_sheet(
        &self,
        face: &TextRenderer,
        m: &Metrics,
        lines: &[String],
        i: u32,
        (date, time): &(String, String),
    ) -> Option<(Vec<Run>, (i32, i32), Rect)> {
        let rows = self.rows.get(i as usize)?;
        let s = &self.setup;
        let b = s.body();
        if s.header.is_empty() && s.footer.is_empty() {
            let size = body_px(s);
            return Some((printpage::row_runs(m, lines, rows, 0, size.0), size, b));
        }
        let stamp = Stamp {
            file: &self.title,
            page: i + 1,
            date,
            time,
        };
        let (header, footer) = (band(&s.header, &stamp), band(&s.footer, &stamp));
        let frame = frame_px(s);
        let runs = printpage::framed_runs(face, m, lines, rows, frame, &header, &footer);
        let at = Rect::new(b.x, 0, b.width, s.size().1);
        Some((runs, (frame.width, frame.height), at))
    }
}

/// `None` when a glyph draws from a bitmap.
fn outlines(
    face: &TextRenderer,
    m: &Metrics,
    runs: &[Run],
    size: (i32, i32),
    at: Rect,
) -> Option<Vec<pdf::TextRun>> {
    let pt = |px: i32| f64::from(px) * 72.0 / f64::from(DPI);
    let (x0, y0) = (points(at.x), points(at.y));
    let mut out = Vec::with_capacity(runs.len());
    for r in runs {
        let run = face.outlines(r.rect, &r.text, m.bold, r.align, m.font_px)?;
        let clip = match r.tall {
            true => Rect::new(r.rect.x, 0, r.rect.width, size.1),
            false => r.rect,
        };
        let mut glyphs = Vec::with_capacity(run.glyphs.len());
        for g in run.glyphs {
            glyphs.push(pdf::Glyph {
                x: x0 + pt(g.pen),
                gid: u16::try_from(g.gid).ok()?,
                text: r.text[g.bytes].to_string(),
                face: g.face,
            });
        }
        out.push(pdf::TextRun {
            clip: [
                x0 + pt(clip.x),
                y0 + pt(clip.y),
                pt(clip.width),
                pt(clip.height),
            ],
            baseline: y0 + pt(run.baseline),
            size: f64::from(run.em_px) * 72.0 / f64::from(DPI),
            slant: f64::from(run.slant),
            glyphs,
        });
    }
    Some(out)
}

fn face_of<'a>(face: &'a TextRenderer, font: &TextFont) -> &'a TextRenderer {
    match font.italic {
        true => face.italic(),
        false => face,
    }
}

/// Inside the margins, device px at [`DPI`].
fn body_px(s: &PageSetup) -> (i32, i32) {
    let b = s.body();
    (pagesetup::px(b.width, DPI), pagesetup::px(b.height, DPI))
}

/// From the left to the right margin over the page's whole height, device px at [`DPI`]; rows
/// start below the top margin.
fn frame_px(s: &PageSetup) -> Frame {
    let (width, body_h) = body_px(s);
    let height = pagesetup::px(s.size().1, DPI);
    let top = pagesetup::px(s.body().y, DPI);
    Frame {
        width,
        height,
        top,
        bottom: height - top - body_h,
    }
}

/// For `&d` and `&t`, in the user's LC_TIME locale.
fn now_stamp() -> (String, String) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let tm = reprisefs::locale::localtime(now);
    (
        reprisefs::locale::short_date(&tm),
        reprisefs::locale::short_time(&tm),
    )
}

/// The px of a picture in `at` (hundredths of a millimetre) at [`DPI`], never more than its own.
fn fitted(size: (u32, u32), at: Rect) -> (u32, u32) {
    let w = pagesetup::px(at.width, DPI).max(1) as u32;
    let h = pagesetup::px(at.height, DPI).max(1) as u32;
    match w < size.0 {
        true => (w, h),
        false => size,
    }
}

fn picture_place(s: &PageSetup, size: (u32, u32), turns: u8, dpi: u32) -> Rect {
    let shown = imageview::turned(size, turns);
    printpage::place(shown, dpi, s.body(), s.scaling)
}

/// Where a page of `(w, h)` points goes and its quarter turns clockwise. A landscape page on a
/// portrait sheet turns counter-clockwise, its top at the sheet's left edge; a portrait page on a
/// landscape sheet turns clockwise.
fn sheet_place(s: &PageSetup, (w, h): (f32, f32)) -> (Rect, u8) {
    let pt = |v: f32| v.max(1.0).ceil() as u32;
    let size = (pt(w), pt(h));
    let room = s.body();
    let turns = if size.0 > size.1 && room.width < room.height {
        3
    } else if size.0 < size.1 && room.width > room.height {
        1
    } else {
        0
    };
    let shown = imageview::turned(size, turns);
    (printpage::place(shown, 72, room, s.scaling), turns)
}

/// A sheet turned to the picture's shape, and where the picture goes, filling the margins.
fn file_sheet(s: &PageSetup, size: (u32, u32)) -> (PageSetup, Rect) {
    let mut sheet = PageSetup {
        scaling: pagesetup::Scaling::Fit,
        ..s.clone()
    };
    if size.0 != size.1 {
        sheet.landscape = size.0 > size.1;
    }
    let at = printpage::place(size, DPI as u32, sheet.body(), sheet.scaling);
    (sheet, at)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// A white pixel, a page that printed blank.
fn white() -> Canvas {
    let mut c = Canvas::new(1, 1);
    c.pixels[0] = 0xFFFF_FFFF;
    c
}

/// Quarter turns clockwise.
fn turned_page(c: Canvas, turns: u8) -> Canvas {
    if turns.is_multiple_of(4) {
        return c;
    }
    let size = (c.width, c.height);
    let (w, h) = imageview::turned(size, turns);
    let mut out = Canvas::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = imageview::source_of(x, y, size, turns);
            out.pixels[(y * w + x) as usize] = c.pixels[(sy * size.0 + sx) as usize];
        }
    }
    out
}

/// To the size it prints at in `at`; unturned.
fn shrunk(picture: Arc<Canvas>, turns: u8, at: Rect) -> Arc<Canvas> {
    let size = (picture.width, picture.height);
    let shown = imageview::turned(size, turns);
    let drawn = fitted(shown, at);
    if drawn == shown {
        return picture;
    }
    let (w, h) = imageview::turned(drawn, turns);
    let stride = size.0 as usize;
    Arc::new(Canvas::resample_box_from(size.0, size.1, w, h, |x, y| {
        picture.pixels[y as usize * stride + x as usize]
    }))
}

/// In points.
fn paper(s: &PageSetup) -> (f64, f64) {
    let (w, h) = s.size();
    (points(w), points(h))
}

fn page(s: &PageSetup, c: &Canvas, at: Rect) -> pdf::Page {
    pdf::Page {
        size: paper(s),
        content: pdf::Content::Picture {
            image: pdf::Image::from_canvas(c),
            at: [at.x, at.y, at.width, at.height].map(points),
        },
    }
}

/// A page drawn and not yet deflated. Tests count how many are alive at once.
struct Raw(Canvas);

impl Raw {
    fn new(c: Canvas) -> Raw {
        #[cfg(test)]
        tests::LIVE.with(|l| {
            let (live, peak) = l.get();
            l.set((live + 1, peak.max(live + 1)));
        });
        Raw(c)
    }
}

#[cfg(test)]
impl Drop for Raw {
    fn drop(&mut self) {
        tests::LIVE.with(|l| l.set((l.get().0 - 1, l.get().1)));
    }
}

#[cfg(test)]
mod tests;
