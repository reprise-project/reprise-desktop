//! What the viewer and its renderer say over the renderer's stdin and stdout. The viewer writes
//! the password and the file, whose length is among the arguments, and reads an [`Opened`] reply or
//! why the file did not open; then each ask gets one reply. Asks and replies are frames of JSON
//! ([`frame`]); a picture's pixels, the glyphs' boxes and the copied objects follow theirs as bytes.
//! A reply past the caps here is a [`Bad`] one: the viewer kills the renderer rather than trust what
//! follows.

use std::io::{self, Read, Write};
use std::sync::Arc;

use crate::turn::Turn;
use repriseapp::print::pdf::{Copied, Form};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const MAX_PAGES: u32 = 100_000;
pub const MAX_OUTLINE: u32 = 20_000;
/// The deepest an outline entry nests; deeper entries are left out.
pub const MAX_DEPTH: u8 = 16;
/// In bytes of UTF-8.
pub const MAX_TITLE: usize = 512;
/// The longest reason text.
pub const MAX_TEXT: usize = 1024;
/// The widest and tallest a page may be drawn, whole, in px: hayro sizes its pixmaps in u16.
pub const MAX_SIDE: u32 = 65_535;
/// The most pixels one picture may hold (256 MiB of pixels).
pub const MAX_AREA: u64 = 64 << 20;
/// The largest page side the renderer reports, in points (200 inches).
pub const MAX_POINTS: f32 = 14_400.0;
/// The most glyphs a page's text holds; the rest of a page past it is left out.
pub const MAX_GLYPHS: usize = 200_000;
/// In bytes of UTF-8.
pub const MAX_GLYPH_TEXT: usize = 32;
/// The most bytes of objects the pages of one copy ask take: the renderer's heap holds four times
/// that, and writing them takes up to three.
pub const MAX_COPY: u64 = 256 << 20;
/// In bytes of UTF-8; a PDF's counts its first 127 at most.
pub const MAX_PASSWORD: usize = 1024;
/// In bytes, for an ask or a reply without the pixels or objects behind it: over what a page of
/// [`MAX_GLYPHS`] or [`MAX_OUTLINE`] full titles takes.
const MAX_FRAME: u32 = 32 << 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    /// Each page's size in points, turned as it shows.
    pub pages: Vec<(f32, f32)>,
    pub outline: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// 0 for a top-level entry.
    pub depth: u8,
    pub title: String,
    /// From 0; none for an entry that goes nowhere this viewer follows.
    pub page: Option<u32>,
}

/// Empty for none. Shared by what opens the document again, never printed, wiped with the last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Password(Arc<Zeroizing<String>>);

impl Password {
    pub fn new(typed: Zeroizing<String>) -> Password {
        Password(Arc::new(typed))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotOpened {
    /// The file needs a password, or another one than was sent.
    Encrypted,
    /// The file is encrypted in a way the renderer does not read, whatever the password.
    Unsupported,
    /// Not a PDF the renderer reads; the reason is for the log.
    Unreadable(String),
}

/// `text` is empty when its font does not say; `rect` is left, top, right and bottom in points on
/// the page as it shows; `vertical`: its font writes down the page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Glyph {
    pub text: String,
    /// Behind the frame: as JSON the numbers would double the time a search takes.
    #[serde(skip)]
    pub rect: [f32; 4],
    // Left out when false, for the same reason.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vertical: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Draw(Ask),
    Text(u32),
    /// Pages `from..to` copied into a print job, their objects numbered from `first`.
    Copy {
        from: u32,
        to: u32,
        first: u32,
    },
}

impl Request {
    /// None at the end of the input.
    pub fn read(r: &mut impl Read) -> io::Result<Option<Request>> {
        match receive(r) {
            Ok(request) => Ok(Some(request)),
            Err(Bad::Io(e)) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(io::Error::other(e.to_string())),
        }
    }
}

/// What the renderer answers with.
#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Opened(Opened),
    NotOpened(NotOpened),
    /// The pixels follow as ARGB words.
    Picture {
        w: u32,
        h: u32,
    },
    /// Each one's `rect` follows as four words.
    Glyphs(Vec<Glyph>),
    /// `len` bytes of objects follow.
    Copied {
        len: u64,
        offsets: Vec<usize>,
        forms: Vec<Option<Form>>,
    },
    Failed(String),
}

/// `message` as JSON behind its length, 4 bytes little-endian.
pub fn frame(message: &impl Serialize) -> Vec<u8> {
    let mut b = vec![0; 4];
    serde_json::to_writer(&mut b, message).expect("plain values");
    let len = (b.len() - 4) as u32;
    b[..4].copy_from_slice(&len.to_le_bytes());
    b
}

pub fn send(out: &mut impl Write, reply: &Reply) -> io::Result<()> {
    out.write_all(&frame(reply))?;
    out.flush()
}

fn receive<T: DeserializeOwned>(r: &mut impl Read) -> Result<T, Bad> {
    let mut len = [0; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len);
    if len > MAX_FRAME {
        return Err(Bad::Cap("a message"));
    }
    let mut body = vec![0; len as usize];
    r.read_exact(&mut body)?;
    // serde_json's own words quote the renderer's, and end up in the log.
    serde_json::from_slice(&body).map_err(|_| Bad::Io(io::ErrorKind::InvalidData.into()))
}

/// `rect` is x, y, width and height in px on the page turned by `turn`, `scale` px per point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub page: u32,
    pub scale: f32,
    pub rect: [u32; 4],
    pub turn: Turn,
}

impl Ask {
    pub fn area(&self) -> u64 {
        u64::from(self.rect[2]) * u64::from(self.rect[3])
    }

    /// Whether the renderer draws it, for a page of upright `size` points.
    pub fn fits(&self, size: (f32, f32)) -> bool {
        let [x, y, w, h] = self.rect;
        let (pw, ph) = page_px(self.turn.size(size), self.scale);
        self.scale.is_finite()
            && self.scale > 0.0
            && w > 0
            && h > 0
            && w <= MAX_SIDE
            && h <= MAX_SIDE
            && self.area() <= MAX_AREA
            && u64::from(x) + u64::from(w) <= u64::from(pw)
            && u64::from(y) + u64::from(h) <= u64::from(ph)
    }
}

/// `size` is in points; whole px, at least 1.
pub fn page_px(size: (f32, f32), scale: f32) -> (u32, u32) {
    let px = |v: f32| ((v * scale).round() as u32).max(1);
    (px(size.0), px(size.1))
}

#[derive(Debug)]
pub enum Bad {
    Io(io::Error),
    /// A reply to another ask than this one.
    Other,
    /// A count, size or length past its cap, or a page size not a size.
    Cap(&'static str),
}

impl From<io::Error> for Bad {
    fn from(e: io::Error) -> Bad {
        Bad::Io(e)
    }
}

impl std::fmt::Display for Bad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Bad::Io(e) => write!(f, "{e}"),
            Bad::Other => f.write_str("a reply to something else"),
            Bad::Cap(what) => write!(f, "{what} past its cap"),
        }
    }
}

/// The bytes ahead of the file.
pub fn hello(password: &Password) -> Zeroizing<Vec<u8>> {
    let password = cut(password.as_str(), MAX_PASSWORD);
    // Sized whole, so no growth leaves an unwiped copy.
    let mut b = Zeroizing::new(Vec::with_capacity(2 + password.len()));
    b.extend((password.len() as u16).to_le_bytes());
    b.extend(password.as_bytes());
    b
}

pub fn read_hello(r: &mut impl Read) -> io::Result<Password> {
    let mut len = [0; 2];
    r.read_exact(&mut len)?;
    let len = usize::from(u16::from_le_bytes(len));
    if len > MAX_PASSWORD {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the password"));
    }
    let mut bytes = Zeroizing::new(vec![0; len]);
    r.read_exact(&mut bytes)?;
    let typed = std::str::from_utf8(&bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the password"))?;
    Ok(Password::new(Zeroizing::new(typed.to_string())))
}

pub fn read_opened(r: &mut impl Read) -> Result<Result<Opened, NotOpened>, Bad> {
    let mut doc = match receive(r)? {
        Reply::Opened(doc) => doc,
        Reply::NotOpened(NotOpened::Unreadable(why)) => {
            return Ok(Err(NotOpened::Unreadable(reason(&why)?)));
        }
        Reply::NotOpened(why) => return Ok(Err(why)),
        _ => return Err(Bad::Other),
    };
    let pages = doc.pages.len();
    if pages == 0 || pages > MAX_PAGES as usize {
        return Err(Bad::Cap("the page count"));
    }
    if !doc.pages.iter().all(|&(w, h)| is_size((w.into(), h.into()))) {
        return Err(Bad::Cap("a page size"));
    }
    if doc.outline.len() > MAX_OUTLINE as usize {
        return Err(Bad::Cap("the outline"));
    }
    for e in &mut doc.outline {
        let past = e.page.is_some_and(|p| p as usize >= pages);
        if e.depth > MAX_DEPTH || e.title.len() > MAX_TITLE || past {
            return Err(Bad::Cap("an outline entry"));
        }
        e.title = repriseconfine::helper::printable(e.title.as_bytes());
    }
    Ok(Ok(doc))
}

/// Whether a page can be `size` points.
fn is_size(size: (f64, f64)) -> bool {
    [size.0, size.1].iter().all(|v| (1.0..=f64::from(MAX_POINTS)).contains(v))
}

/// Bytes of a picture written or read at once, so no second copy of the whole is held.
const SLICE: usize = 64 << 10;

pub fn write_picture(
    out: &mut impl Write,
    w: u32,
    h: u32,
    argb: impl IntoIterator<Item = u32>,
) -> io::Result<()> {
    let mut b = frame(&Reply::Picture { w, h });
    b.reserve(SLICE);
    for px in argb {
        b.extend(px.to_le_bytes());
        if b.len() >= SLICE {
            out.write_all(&b)?;
            b.clear();
        }
    }
    out.write_all(&b)?;
    out.flush()
}

pub fn write_glyphs(out: &mut impl Write, glyphs: Vec<Glyph>) -> io::Result<()> {
    let rects: Vec<_> = glyphs.iter().map(|g| g.rect.map(f32::to_le_bytes)).collect();
    out.write_all(&frame(&Reply::Glyphs(glyphs)))?;
    out.write_all(rects.as_flattened().as_flattened())?;
    out.flush()
}

/// Boxes are held to the page of `size` points; texts lose control characters and those
/// [`is_format`] names.
pub fn read_glyphs(r: &mut impl Read, size: (f32, f32)) -> Result<Result<Vec<Glyph>, String>, Bad> {
    let mut glyphs = match receive(r)? {
        Reply::Glyphs(glyphs) => glyphs,
        Reply::Failed(why) => return Ok(Err(reason(&why)?)),
        _ => return Err(Bad::Other),
    };
    if glyphs.len() > MAX_GLYPHS {
        return Err(Bad::Cap("the glyph count"));
    }
    let mut rects = vec![[[0; 4]; 4]; glyphs.len()];
    r.read_exact(rects.as_flattened_mut().as_flattened_mut())?;
    let held = |v: f32, side: f32| v.clamp(0.0, side);
    for (g, rect) in glyphs.iter_mut().zip(rects) {
        let rect = rect.map(f32::from_le_bytes);
        if rect.iter().any(|v| !v.is_finite()) {
            return Err(Bad::Cap("a glyph's box"));
        }
        if g.text.len() > MAX_GLYPH_TEXT {
            return Err(Bad::Cap("a glyph's text"));
        }
        g.text.retain(|c| !c.is_control() && !is_format(c));
        let [x0, y0, x1, y1] = rect;
        g.rect = [
            held(x0.min(x1), size.0),
            held(y0.min(y1), size.1),
            held(x0.max(x1), size.0),
            held(y0.max(y1), size.1),
        ];
    }
    Ok(Ok(glyphs))
}

/// The format characters (Unicode Cf) a page's text drops. The joiners stay: they shape the text.
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
    )
}

pub fn write_copied(out: &mut impl Write, copied: Copied) -> io::Result<()> {
    let Copied { bytes, offsets, forms } = copied;
    out.write_all(&frame(&Reply::Copied { len: bytes.len() as u64, offsets, forms }))?;
    out.write_all(&bytes)?;
    out.flush()
}

/// The objects are held to [`MAX_COPY`], each offset inside them. Whether they sit where they say
/// is for the job's writer to check.
pub fn read_copied(r: &mut impl Read, pages: usize) -> Result<Result<Copied, String>, Bad> {
    let (len, offsets, forms) = match receive(r)? {
        Reply::Copied { len, offsets, forms } => (len, offsets, forms),
        Reply::Failed(why) => return Ok(Err(reason(&why)?)),
        _ => return Err(Bad::Other),
    };
    if len > MAX_COPY {
        return Err(Bad::Cap("the copied bytes"));
    }
    if offsets.iter().any(|&o| o as u64 >= len) {
        return Err(Bad::Cap("an object's offset"));
    }
    if forms.len() != pages {
        return Err(Bad::Cap("the copied pages"));
    }
    if !forms.iter().flatten().all(|f| f.id > 0 && is_size(f.size)) {
        return Err(Bad::Cap("a copied page's size"));
    }
    let mut bytes = vec![0; len as usize];
    r.read_exact(&mut bytes)?;
    Ok(Ok(Copied { bytes, offsets, forms }))
}

pub fn write_failed(out: &mut impl Write, why: &str) -> io::Result<()> {
    send(out, &Reply::Failed(cut(why, MAX_TEXT).into()))
}

/// Exactly as many ARGB words as `ask` asked for, or why the page was not drawn.
pub fn read_picture(r: &mut impl Read, ask: &Ask) -> Result<Result<Vec<u32>, String>, Bad> {
    let (w, h) = match receive(r)? {
        Reply::Picture { w, h } => (w, h),
        Reply::Failed(why) => return Ok(Err(reason(&why)?)),
        _ => return Err(Bad::Other),
    };
    if [w, h] != [ask.rect[2], ask.rect[3]] || ask.area() > MAX_AREA {
        return Err(Bad::Cap("the picture's size"));
    }
    let area = ask.area() as usize;
    let mut px = Vec::with_capacity(area);
    let mut slice = vec![0; SLICE.min(area * 4)];
    while px.len() < area {
        let part = &mut slice[..SLICE.min((area - px.len()) * 4)];
        r.read_exact(part)?;
        px.extend(part.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)));
    }
    Ok(Ok(px))
}

/// `why` from the renderer, for the log.
fn reason(why: &str) -> Result<String, Bad> {
    if why.len() > MAX_TEXT {
        return Err(Bad::Cap("a reason"));
    }
    Ok(repriseconfine::helper::printable(why.as_bytes()))
}

pub(crate) fn cut(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> Opened {
        Opened {
            pages: vec![(612.0, 792.0), (842.0, 595.0)],
            outline: vec![
                Entry { depth: 0, title: "Intro".into(), page: Some(0) },
                Entry { depth: 1, title: "Nowhere".into(), page: None },
            ],
        }
    }

    fn opened(doc: Opened) -> Result<Result<Opened, NotOpened>, Bad> {
        read_opened(&mut frame(&Reply::Opened(doc)).as_slice())
    }

    #[test]
    fn an_opened_reply_reads_back_as_written() {
        assert_eq!(opened(doc()).unwrap().unwrap(), doc());
        let mut odd = doc();
        odd.outline[0].title = "a\n\u{202e}b".into();
        assert_eq!(opened(odd).unwrap().unwrap().outline[0].title, "a  b");
    }

    #[test]
    fn a_request_reads_back_as_written() {
        let ask = Ask { page: 7, scale: 1.1, rect: [1, 2, 300, 400], turn: Turn::new(3) };
        let requests =
            [Request::Draw(ask), Request::Text(9), Request::Copy { from: 1, to: 4, first: 3 }];
        let b: Vec<u8> = requests.iter().flat_map(frame).collect();
        let mut r = b.as_slice();
        for request in requests {
            assert_eq!(Request::read(&mut r).unwrap(), Some(request));
        }
        assert_eq!(Request::read(&mut r).unwrap(), None);
        assert!(Request::read(&mut frame(&"X").as_slice()).is_err());
    }

    #[test]
    fn an_ask_fits_only_inside_its_page_and_the_caps() {
        let ask = |scale: f32, rect: [u32; 4]| Ask { page: 0, scale, rect, turn: Turn::UP };
        let letter = (612.0, 792.0);
        assert!(ask(1.0, [0, 0, 612, 792]).fits(letter));
        assert!(!ask(1.0, [1, 0, 612, 792]).fits(letter), "past the right edge");
        assert!(!ask(1.0, [0, 0, 0, 10]).fits(letter), "empty");
        assert!(!ask(f32::NAN, [0, 0, 1, 1]).fits(letter));
        assert!(!ask(-1.0, [0, 0, 1, 1]).fits(letter));
        let big = 120.0;
        assert!(!ask(big, [0, 0, MAX_SIDE + 1, 1]).fits(letter), "wider than a pixmap");
        assert!(!ask(big, [0, 0, 9000, 9000]).fits(letter), "more pixels than the cap");
    }

    #[test]
    fn a_hostile_opened_reply_is_refused() {
        type Change = fn(&mut Opened);
        let hostile: [(&str, Change); 8] = [
            ("no pages", |d| *d = Opened::default()),
            ("too many pages", |d| d.pages = vec![(1.0, 1.0); MAX_PAGES as usize + 1]),
            ("a page of no width", |d| d.pages[1].0 = 0.0),
            ("a huge page", |d| d.pages[0].1 = 1e9),
            ("a long outline", |d| {
                d.outline = vec![d.outline[0].clone(); MAX_OUTLINE as usize + 1];
            }),
            ("a deep entry", |d| d.outline[0].depth = MAX_DEPTH + 1),
            ("an entry past the last page", |d| d.outline[0].page = Some(2)),
            ("a long title", |d| d.outline[0].title = "x".repeat(MAX_TITLE + 1)),
        ];
        for (name, change) in hostile {
            let mut d = doc();
            change(&mut d);
            assert!(matches!(opened(d), Err(Bad::Cap(_))), "{name} is refused");
        }
        let mut nan = doc();
        nan.pages[0].0 = f32::NAN;
        assert!(matches!(opened(nan), Err(Bad::Io(_))));
        let good = frame(&Reply::Opened(doc()));
        assert!(matches!(read_opened(&mut &good[..good.len() - 1]), Err(Bad::Io(_))));
        let other = frame(&Reply::Glyphs(Vec::new()));
        assert!(matches!(read_opened(&mut other.as_slice()), Err(Bad::Other)));
        let long = (MAX_FRAME + 1).to_le_bytes();
        assert!(matches!(read_opened(&mut long.as_slice()), Err(Bad::Cap(_))), "none of it read");
    }

    #[test]
    fn a_picture_reply_must_be_the_size_asked() {
        // More than one slice, the last not full.
        let ask = Ask { page: 0, scale: 1.0, rect: [0, 0, 131, 127], turn: Turn::UP };
        let px: Vec<u32> = (0..131 * 127).collect();
        let mut b = Vec::new();
        write_picture(&mut b, 131, 127, px.iter().copied()).unwrap();
        assert_eq!(read_picture(&mut b.as_slice(), &ask).unwrap().unwrap(), px);
        let mut other = Vec::new();
        write_picture(&mut other, 127, 131, px).unwrap();
        assert!(matches!(read_picture(&mut other.as_slice(), &ask), Err(Bad::Cap(_))));
        let short = &b[..b.len() - 1];
        assert!(matches!(read_picture(&mut &short[..], &ask), Err(Bad::Io(_))));
    }

    /// What a letter page's text reads back as.
    fn glyphs(written: Vec<Glyph>) -> Result<Result<Vec<Glyph>, String>, Bad> {
        let mut b = Vec::new();
        write_glyphs(&mut b, written).unwrap();
        read_glyphs(&mut b.as_slice(), (612.0, 792.0))
    }

    #[test]
    fn glyphs_read_back_held_to_the_page_and_without_control_or_format_characters() {
        let fi = Glyph { text: "fi".into(), rect: [10.0, 20.1, 18.0, 32.0], vertical: true };
        let odd = Glyph {
            text: "a\u{7}\u{202e}\u{200b}\u{200d}".into(),
            rect: [-5.0, 700.0, 700.0, 10.0],
            vertical: false,
        };
        let got = glyphs(vec![fi.clone(), odd]).unwrap().unwrap();
        assert_eq!(got[0], fi);
        assert_eq!(got[1].text, "a\u{200d}", "the joiner stays");
        assert_eq!(got[1].rect, [0.0, 10.0, 612.0, 700.0], "ordered and held to the page");
        let long = Glyph { text: "a".repeat(MAX_GLYPH_TEXT + 1), ..fi };
        assert!(matches!(glyphs(vec![long]), Err(Bad::Cap(_))));
        assert!(matches!(glyphs(vec![Glyph::default(); MAX_GLYPHS + 1]), Err(Bad::Cap(_))));
        let nan = Glyph { rect: [f32::NAN, 0.0, 1.0, 1.0], ..Glyph::default() };
        assert!(matches!(glyphs(vec![nan]), Err(Bad::Cap(_))));
    }

    #[test]
    fn a_page_s_glyphs_take_three_reads() {
        // Each read of the renderer's pipe waits for it first.
        struct Counted<'a>(&'a [u8], u32);
        impl Read for Counted<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.1 += 1;
                self.0.read(buf)
            }
        }
        let mut reply = Vec::new();
        write_glyphs(&mut reply, vec![Glyph::default(); 1000]).unwrap();
        let mut r = Counted(&reply, 0);
        assert_eq!(read_glyphs(&mut r, (612.0, 792.0)).unwrap().unwrap().len(), 1000);
        assert_eq!(r.1, 3);
    }

    #[test]
    fn a_copy_reply_reads_back_as_written_and_a_hostile_one_is_refused() {
        let copied = Copied {
            bytes: b"3 0 obj\n<< >>\nendobj\n4 0 obj\n<< >>\nendobj\n".to_vec(),
            offsets: vec![0, 21],
            forms: vec![None, Some(Form { id: 4, size: (612.0, 792.0) })],
        };
        let read = |copied: &Copied, pages| {
            let mut b = Vec::new();
            write_copied(&mut b, copied.clone()).unwrap();
            read_copied(&mut b.as_slice(), pages)
        };
        assert_eq!(read(&copied, 2).unwrap(), Ok(copied.clone()));
        assert!(matches!(read(&copied, 3), Err(Bad::Cap(_))));
        let past = Copied { offsets: vec![0, copied.bytes.len()], ..copied.clone() };
        assert!(matches!(read(&past, 2), Err(Bad::Cap(_))));
        for form in [Form { id: 0, size: (612.0, 792.0) }, Form { id: 4, size: (612.0, 1e9) }] {
            let bad = Copied { forms: vec![None, Some(form)], ..copied.clone() };
            assert!(matches!(read(&bad, 2), Err(Bad::Cap(_))), "{form:?}");
        }
        let huge = frame(&Reply::Copied { len: MAX_COPY + 1, offsets: vec![], forms: vec![] });
        assert!(matches!(read_copied(&mut huge.as_slice(), 0), Err(Bad::Cap(_))));
    }

    #[test]
    fn a_renderer_s_words_are_capped_and_made_printable() {
        let mut b = Vec::new();
        write_failed(&mut b, "bad\npage").unwrap();
        let ask = Ask { page: 0, scale: 1.0, rect: [0, 0, 1, 1], turn: Turn::UP };
        assert_eq!(read_picture(&mut b.as_slice(), &ask).unwrap(), Err("bad page".to_string()));
        let mut b = Vec::new();
        write_failed(&mut b, &"x".repeat(5000)).unwrap();
        let why = read_picture(&mut b.as_slice(), &ask).unwrap().unwrap_err();
        assert_eq!(why.len(), MAX_TEXT);
        let long = "a".repeat(MAX_TEXT + 1);
        let failed = frame(&Reply::Failed(long.clone()));
        assert!(matches!(read_picture(&mut failed.as_slice(), &ask), Err(Bad::Cap(_))));
        let long = frame(&Reply::NotOpened(NotOpened::Unreadable(long)));
        assert!(matches!(read_opened(&mut long.as_slice()), Err(Bad::Cap(_))));
        let bad = read_opened(&mut frame(&json!({"a\nb": 1})).as_slice()).unwrap_err();
        assert_eq!(bad.to_string(), "invalid data", "its JSON is not quoted");
    }

    #[test]
    fn the_hello_carries_a_password_that_never_prints() {
        for typed in ["", "olive-42", "Zoë's π"] {
            let password = Password::new(Zeroizing::new(typed.to_string()));
            let b = hello(&password);
            assert_eq!(b.len(), b.capacity(), "written without growing");
            let read = read_hello(&mut b.as_slice()).unwrap();
            assert_eq!(read.as_str(), typed);
            assert_eq!(format!("{read:?}"), "Password(Zeroizing { .. })");
        }
        let mut long = hello(&Password::default()).to_vec();
        long[..2].copy_from_slice(&u16::MAX.to_le_bytes());
        long.resize(1 << 17, b'a');
        assert!(read_hello(&mut long.as_slice()).is_err());
    }
}
