//! What Document Viewer and its renderer say to each other over the renderer's stdin and stdout.
//!
//! The viewer starts the renderer ([`crate::render`]), writes [`PROTOCOL`], the file's length
//! (a little-endian u64), the document's password and the file, and reads an [`Opened`] reply or
//! why the file did not open. Then each [`Ask`] gets a picture of exactly the size asked, each
//! text ask a page's [`Glyph`]s, and each copy ask the pages copied for a print job, or why the
//! page was not drawn, read or copied. Every reply is read under the caps here, and a reply past
//! one is a [`Bad`] reply: the viewer kills the renderer rather than trust the rest of its stdout.

use std::io::{self, Read, Write};
use std::sync::Arc;

use crate::turn::Turn;
use repriseapp::print::pdf::{Copied, Form};
use zeroize::Zeroizing;

/// The first byte the viewer writes; a renderer of another build refuses it.
pub const PROTOCOL: u8 = 6;

/// The most pages a document may have.
pub const MAX_PAGES: u32 = 100_000;
/// The most outline entries read.
pub const MAX_OUTLINE: u32 = 20_000;
/// The deepest an outline entry nests; deeper entries are left out.
pub const MAX_DEPTH: u8 = 16;
/// The longest outline title, in bytes of UTF-8.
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
/// The longest text one glyph stands for, in bytes of UTF-8.
pub const MAX_GLYPH_TEXT: usize = 32;
/// The most bytes of objects the pages of one copy ask take.
pub const MAX_COPY: u64 = 512 << 20;
/// The longest password sent, in bytes of UTF-8; a PDF's counts its first 127 at most.
pub const MAX_PASSWORD: usize = 1024;
/// The fewest bytes an object takes: `1 0 obj\n` and `\nendobj\n`.
const MIN_OBJECT: usize = 16;

const REPLY_OPENED: u8 = 0;
const REPLY_ENCRYPTED: u8 = 1;
const REPLY_UNREADABLE: u8 = 2;
const REPLY_PICTURE: u8 = 3;
const REPLY_FAILED: u8 = 4;
const REPLY_GLYPHS: u8 = 5;
const REPLY_COPIED: u8 = 6;
const REPLY_UNSUPPORTED: u8 = 7;

const ASK_RENDER: u8 = b'R';
const ASK_LEN: usize = 26;
const ASK_TEXT: u8 = b'T';
const ASK_COPY: u8 = b'C';

/// A document the renderer opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opened {
    /// Each page's size in points, turned as it shows.
    pub pages: Vec<(f32, f32)>,
    pub outline: Vec<Entry>,
}

/// One row of the outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// 0 for a top-level entry.
    pub depth: u8,
    pub title: String,
    /// The page it goes to, from 0; none for an entry that goes nowhere this viewer follows.
    pub page: Option<u32>,
}

/// A document's password, empty for none: shared by what opens the document again, never
/// printed, and wiped once the last of them lets it go.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Password(Arc<Zeroizing<String>>);

impl Password {
    pub fn new(typed: Zeroizing<String>) -> Password {
        Password(Arc::new(typed))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

/// Why a file did not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotOpened {
    /// The file needs a password, or another one than was sent.
    Encrypted,
    /// The file is encrypted in a way the renderer does not read, whatever the password.
    Unsupported,
    /// Not a PDF the renderer reads; the reason is for the log.
    Unreadable(String),
}

/// One glyph of a page's text: what it stands for (empty when its font does not say), its box,
/// left, top, right and bottom in points on the page as it shows, and whether its font writes
/// down the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glyph {
    pub text: String,
    pub rect: [f32; 4],
    pub vertical: bool,
}

/// What the viewer asks of an open document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Draw(Ask),
    /// The glyphs of a page.
    Text(u32),
    /// Pages `from..to` copied into a print job, their objects numbered from `first`.
    Copy {
        from: u32,
        to: u32,
        first: u32,
    },
}

impl Request {
    pub fn to_bytes(self) -> Vec<u8> {
        match self {
            Request::Draw(a) => a.to_bytes().to_vec(),
            Request::Text(page) => {
                let mut b = vec![ASK_TEXT];
                b.extend(page.to_le_bytes());
                b
            }
            Request::Copy { from, to, first } => {
                let mut b = vec![ASK_COPY];
                for v in [from, to, first] {
                    b.extend(v.to_le_bytes());
                }
                b
            }
        }
    }

    /// The next request on `r`, None at the end of its input.
    pub fn read(r: &mut impl Read) -> io::Result<Option<Request>> {
        let mut tag = [0];
        match r.read_exact(&mut tag) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            other => other?,
        }
        match tag[0] {
            ASK_RENDER => {
                let mut b = [0; ASK_LEN];
                b[0] = ASK_RENDER;
                r.read_exact(&mut b[1..])?;
                Ok(Ask::read(&mut b.as_slice())?.map(Request::Draw))
            }
            ASK_TEXT => Ok(Some(Request::Text(word(r)?))),
            ASK_COPY => Ok(Some(Request::Copy {
                from: word(r)?,
                to: word(r)?,
                first: word(r)?,
            })),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "not an ask")),
        }
    }
}

/// The part `rect` (x, y, width, height in px) of page `page` turned by `turn`, drawn at
/// `scale` px per point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask {
    pub page: u32,
    pub scale: f32,
    pub rect: [u32; 4],
    pub turn: Turn,
}

impl Ask {
    pub fn to_bytes(self) -> [u8; ASK_LEN] {
        let mut b = [0; ASK_LEN];
        b[0] = ASK_RENDER;
        b[1..5].copy_from_slice(&self.page.to_le_bytes());
        b[5..9].copy_from_slice(&self.scale.to_le_bytes());
        for (i, v) in self.rect.iter().enumerate() {
            b[9 + i * 4..13 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        b[25] = self.turn.quarters();
        b
    }

    /// The next ask on `r`, None at the end of its input.
    pub fn read(r: &mut impl Read) -> io::Result<Option<Ask>> {
        let mut b = [0; ASK_LEN];
        match r.read_exact(&mut b[..1]) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            other => other?,
        }
        if b[0] != ASK_RENDER {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not an ask"));
        }
        r.read_exact(&mut b[1..])?;
        if b[25] > 3 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not a turn"));
        }
        let word = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        Ok(Some(Ask {
            page: word(1),
            scale: f32::from_bits(word(5)),
            rect: [word(9), word(13), word(17), word(21)],
            turn: Turn::new(b[25]),
        }))
    }

    /// The pixels the picture holds.
    pub fn area(&self) -> u64 {
        u64::from(self.rect[2]) * u64::from(self.rect[3])
    }

    /// Whether the renderer draws it: a finite positive scale, a non-empty rect no larger than
    /// [`MAX_SIDE`] a side and [`MAX_AREA`] in all, inside an upright page of `size` points
    /// turned.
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

/// A page of `size` points at `scale` px per point, in whole px (at least 1).
pub fn page_px(size: (f32, f32), scale: f32) -> (u32, u32) {
    let px = |v: f32| ((v * scale).round() as u32).max(1);
    (px(size.0), px(size.1))
}

/// A reply the viewer does not take.
#[derive(Debug)]
pub enum Bad {
    Io(io::Error),
    /// A first byte no reply starts with, or not the one expected here.
    Tag(u8),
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
            Bad::Tag(t) => write!(f, "a reply starting {t}"),
            Bad::Cap(what) => write!(f, "{what} past its cap"),
        }
    }
}

/// The bytes ahead of the file: the protocol, the file's length and the password.
pub fn hello(file_len: u64, password: &Password) -> Zeroizing<Vec<u8>> {
    let password = cut(password.as_str(), MAX_PASSWORD);
    // Sized whole, so no growth leaves an unwiped copy.
    let mut b = Zeroizing::new(Vec::with_capacity(11 + password.len()));
    b.push(PROTOCOL);
    b.extend(file_len.to_le_bytes());
    b.extend((password.len() as u16).to_le_bytes());
    b.extend(password.as_bytes());
    b
}

/// The file's length and the password the viewer sent, or the protocol byte of another build.
pub fn read_hello(r: &mut impl Read) -> io::Result<Result<(u64, Password), u8>> {
    let mut b = [0; 9];
    r.read_exact(&mut b)?;
    if b[0] != PROTOCOL {
        return Ok(Err(b[0]));
    }
    let file_len = u64::from_le_bytes(b[1..].try_into().expect("8 bytes"));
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
    let password = Password::new(Zeroizing::new(typed.to_string()));
    Ok(Ok((file_len, password)))
}

pub fn write_opened(out: &mut impl Write, doc: &Opened) -> io::Result<()> {
    let mut b = vec![REPLY_OPENED];
    let pages = &doc.pages[..doc.pages.len().min(MAX_PAGES as usize)];
    b.extend((pages.len() as u32).to_le_bytes());
    for (w, h) in pages {
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
    }
    let outline = &doc.outline[..doc.outline.len().min(MAX_OUTLINE as usize)];
    b.extend((outline.len() as u32).to_le_bytes());
    for e in outline {
        b.push(e.depth.min(MAX_DEPTH));
        b.extend(e.page.unwrap_or(u32::MAX).to_le_bytes());
        let title = cut(&e.title, MAX_TITLE);
        b.extend((title.len() as u16).to_le_bytes());
        b.extend(title.as_bytes());
    }
    out.write_all(&b)?;
    out.flush()
}

pub fn write_not_opened(out: &mut impl Write, why: &NotOpened) -> io::Result<()> {
    match why {
        NotOpened::Encrypted => out.write_all(&[REPLY_ENCRYPTED])?,
        NotOpened::Unsupported => out.write_all(&[REPLY_UNSUPPORTED])?,
        NotOpened::Unreadable(text) => write_text(out, REPLY_UNREADABLE, text)?,
    }
    out.flush()
}

/// The reply to the hello: the document, or why it did not open.
pub fn read_opened(r: &mut impl Read) -> Result<Result<Opened, NotOpened>, Bad> {
    match byte(r)? {
        REPLY_OPENED => {}
        REPLY_ENCRYPTED => return Ok(Err(NotOpened::Encrypted)),
        REPLY_UNSUPPORTED => return Ok(Err(NotOpened::Unsupported)),
        REPLY_UNREADABLE => return Ok(Err(NotOpened::Unreadable(read_text(r)?))),
        t => return Err(Bad::Tag(t)),
    }
    let n = word(r)?;
    if n == 0 || n > MAX_PAGES {
        return Err(Bad::Cap("the page count"));
    }
    let mut pages = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let (w, h) = (f32::from_bits(word(r)?), f32::from_bits(word(r)?));
        let size = |v: f32| v.is_finite() && (1.0..=MAX_POINTS).contains(&v);
        if !size(w) || !size(h) {
            return Err(Bad::Cap("a page size"));
        }
        pages.push((w, h));
    }
    let n = word(r)?;
    if n > MAX_OUTLINE {
        return Err(Bad::Cap("the outline"));
    }
    let mut outline = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let depth = byte(r)?;
        let page = word(r)?;
        let mut len = [0; 2];
        r.read_exact(&mut len)?;
        let len = usize::from(u16::from_le_bytes(len));
        if depth > MAX_DEPTH || len > MAX_TITLE || (page != u32::MAX && page >= pages.len() as u32)
        {
            return Err(Bad::Cap("an outline entry"));
        }
        let mut title = vec![0; len];
        r.read_exact(&mut title)?;
        outline.push(Entry {
            depth,
            title: repriseconfine::helper::printable(&title),
            page: (page != u32::MAX).then_some(page),
        });
    }
    Ok(Ok(Opened { pages, outline }))
}

/// Writes the picture reply: the width and height, then the rows of premultiplied ARGB words,
/// a slice at a time so no copy of the whole picture is held.
pub fn write_picture(
    out: &mut impl Write,
    w: u32,
    h: u32,
    argb: impl IntoIterator<Item = u32>,
) -> io::Result<()> {
    const SLICE: usize = 64 << 10;
    let mut b = Vec::with_capacity(SLICE);
    b.push(REPLY_PICTURE);
    b.extend(w.to_le_bytes());
    b.extend(h.to_le_bytes());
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

/// Writes a page's glyphs, at most [`MAX_GLYPHS`], each text cut to [`MAX_GLYPH_TEXT`].
pub fn write_glyphs(out: &mut impl Write, glyphs: &[Glyph]) -> io::Result<()> {
    let glyphs = &glyphs[..glyphs.len().min(MAX_GLYPHS)];
    let mut b = vec![REPLY_GLYPHS];
    b.extend((glyphs.len() as u32).to_le_bytes());
    for g in glyphs {
        for v in g.rect {
            b.extend(v.to_le_bytes());
        }
        b.push(u8::from(g.vertical));
        let text = cut(&g.text, MAX_GLYPH_TEXT);
        b.push(text.len() as u8);
        b.extend(text.as_bytes());
    }
    out.write_all(&b)?;
    out.flush()
}

/// The reply to a text ask for a page of `size` points: its glyphs, boxes held to the page and
/// texts without control characters or the format characters [`is_format`] names, or why the
/// page was not read.
pub fn read_glyphs(r: &mut impl Read, size: (f32, f32)) -> Result<Result<Vec<Glyph>, String>, Bad> {
    match byte(r)? {
        REPLY_GLYPHS => {}
        REPLY_FAILED => return Ok(Err(read_text(r)?)),
        t => return Err(Bad::Tag(t)),
    }
    let n = word(r)? as usize;
    if n > MAX_GLYPHS {
        return Err(Bad::Cap("the glyph count"));
    }
    let mut glyphs = Vec::with_capacity(n);
    for _ in 0..n {
        let mut rect = [0f32; 4];
        for v in &mut rect {
            *v = f32::from_bits(word(r)?);
        }
        if rect.iter().any(|v| !v.is_finite()) {
            return Err(Bad::Cap("a glyph's box"));
        }
        let [x0, y0, x1, y1] = rect;
        let vertical = byte(r)? != 0;
        let len = usize::from(byte(r)?);
        if len > MAX_GLYPH_TEXT {
            return Err(Bad::Cap("a glyph's text"));
        }
        let mut text = vec![0; len];
        r.read_exact(&mut text)?;
        let mut text = String::from_utf8_lossy(&text).into_owned();
        text.retain(|c| !c.is_control() && !is_format(c));
        let held = |v: f32, side: f32| v.clamp(0.0, side);
        glyphs.push(Glyph {
            text,
            rect: [
                held(x0.min(x1), size.0),
                held(y0.min(y1), size.1),
                held(x0.max(x1), size.0),
                held(y0.max(y1), size.1),
            ],
            vertical,
        });
    }
    Ok(Ok(glyphs))
}

/// The format characters (Unicode Cf) a page's text drops: bidi controls, the zero-width
/// space, U+FEFF, the soft hyphen. The joiners stay: they shape the text.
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

/// Writes the copy reply: the objects' bytes, each object's offset, then each page's form
/// object (0 for a page not copied) and size in points.
pub fn write_copied(out: &mut impl Write, copied: &Copied) -> io::Result<()> {
    out.write_all(&[REPLY_COPIED])?;
    out.write_all(&(copied.bytes.len() as u64).to_le_bytes())?;
    out.write_all(&copied.bytes)?;
    let mut b = Vec::new();
    b.extend((copied.offsets.len() as u32).to_le_bytes());
    for &o in &copied.offsets {
        b.extend((o as u64).to_le_bytes());
    }
    b.extend((copied.forms.len() as u32).to_le_bytes());
    for f in &copied.forms {
        let (id, (w, h)) = f.map_or((0, (0.0, 0.0)), |f| (f.id, f.size));
        b.extend((id as u32).to_le_bytes());
        b.extend((w as f32).to_le_bytes());
        b.extend((h as f32).to_le_bytes());
    }
    out.write_all(&b)?;
    out.flush()
}

/// The reply to a copy ask of `pages` pages: the objects under [`MAX_COPY`] with an offset each
/// inside them, and a form or none for each page, or why nothing was copied. Whether the
/// objects sit where they say is for the job's writer to check.
pub fn read_copied(r: &mut impl Read, pages: usize) -> Result<Result<Copied, String>, Bad> {
    match byte(r)? {
        REPLY_COPIED => {}
        REPLY_FAILED => return Ok(Err(read_text(r)?)),
        t => return Err(Bad::Tag(t)),
    }
    let mut len = [0; 8];
    r.read_exact(&mut len)?;
    let len = u64::from_le_bytes(len);
    if len > MAX_COPY {
        return Err(Bad::Cap("the copied bytes"));
    }
    let mut bytes = vec![0; len as usize];
    r.read_exact(&mut bytes)?;
    let n = word(r)? as usize;
    if n > bytes.len() / MIN_OBJECT {
        return Err(Bad::Cap("the copied objects"));
    }
    let mut offsets = Vec::with_capacity(n);
    for _ in 0..n {
        let mut o = [0; 8];
        r.read_exact(&mut o)?;
        match usize::try_from(u64::from_le_bytes(o)) {
            Ok(o) if o < bytes.len() => offsets.push(o),
            _ => return Err(Bad::Cap("an object's offset")),
        }
    }
    if word(r)? as usize != pages {
        return Err(Bad::Cap("the copied pages"));
    }
    let mut forms = Vec::with_capacity(pages);
    for _ in 0..pages {
        let id = word(r)? as usize;
        let (w, h) = (f32::from_bits(word(r)?), f32::from_bits(word(r)?));
        let size = |v: f32| v.is_finite() && (1.0..=MAX_POINTS).contains(&v);
        forms.push(match id {
            0 => None,
            _ if size(w) && size(h) => Some(Form {
                id,
                size: (f64::from(w), f64::from(h)),
            }),
            _ => return Err(Bad::Cap("a copied page's size")),
        });
    }
    Ok(Ok(Copied {
        bytes,
        offsets,
        forms,
    }))
}

pub fn write_failed(out: &mut impl Write, why: &str) -> io::Result<()> {
    write_text(out, REPLY_FAILED, why)?;
    out.flush()
}

/// The reply to `ask`: its picture's ARGB words, exactly as many as it asked for, or why the
/// page was not drawn.
pub fn read_picture(r: &mut impl Read, ask: &Ask) -> Result<Result<Vec<u32>, String>, Bad> {
    match byte(r)? {
        REPLY_PICTURE => {}
        REPLY_FAILED => return Ok(Err(read_text(r)?)),
        t => return Err(Bad::Tag(t)),
    }
    let (w, h) = (word(r)?, word(r)?);
    if [w, h] != [ask.rect[2], ask.rect[3]] || ask.area() > MAX_AREA {
        return Err(Bad::Cap("the picture's size"));
    }
    let mut bytes = vec![0; ask.area() as usize * 4];
    r.read_exact(&mut bytes)?;
    Ok(Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()))
}

fn write_text(out: &mut impl Write, tag: u8, text: &str) -> io::Result<()> {
    let text = cut(text, MAX_TEXT);
    out.write_all(&[tag])?;
    out.write_all(&(text.len() as u16).to_le_bytes())?;
    out.write_all(text.as_bytes())
}

fn read_text(r: &mut impl Read) -> Result<String, Bad> {
    let mut len = [0; 2];
    r.read_exact(&mut len)?;
    let len = usize::from(u16::from_le_bytes(len));
    if len > MAX_TEXT {
        return Err(Bad::Cap("a reason"));
    }
    let mut text = vec![0; len];
    r.read_exact(&mut text)?;
    Ok(repriseconfine::helper::printable(&text))
}

/// The start of `s`, at most `max` bytes, cut on a char boundary.
fn cut(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn byte(r: &mut impl Read) -> io::Result<u8> {
    let mut b = [0];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn word(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Opened {
        Opened {
            pages: vec![(612.0, 792.0), (842.0, 595.0)],
            outline: vec![
                Entry {
                    depth: 0,
                    title: "Intro".into(),
                    page: Some(0),
                },
                Entry {
                    depth: 1,
                    title: "Nowhere".into(),
                    page: None,
                },
            ],
        }
    }

    fn opened_bytes(doc: &Opened) -> Vec<u8> {
        let mut b = Vec::new();
        write_opened(&mut b, doc).unwrap();
        b
    }

    #[test]
    fn an_opened_reply_reads_back_as_written() {
        let b = opened_bytes(&doc());
        assert_eq!(read_opened(&mut b.as_slice()).unwrap().unwrap(), doc());
    }

    #[test]
    fn an_ask_reads_back_as_written_and_the_end_of_input_is_none() {
        let ask = Ask {
            page: 7,
            scale: 1.5,
            rect: [1, 2, 300, 400],
            turn: Turn::new(3),
        };
        let b = ask.to_bytes();
        assert_eq!(Ask::read(&mut b.as_slice()).unwrap(), Some(ask));
        assert_eq!(Ask::read(&mut [].as_slice()).unwrap(), None);
    }

    #[test]
    fn an_ask_with_a_turn_past_three_quarters_is_refused() {
        let mut b = Ask {
            page: 0,
            scale: 1.0,
            rect: [0, 0, 1, 1],
            turn: Turn::UP,
        }
        .to_bytes();
        b[25] = 4;
        let e = Ask::read(&mut b.as_slice()).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn an_ask_fits_only_inside_its_page_and_the_caps() {
        let ask = |scale: f32, rect: [u32; 4]| Ask {
            page: 0,
            scale,
            rect,
            turn: Turn::UP,
        };
        let letter = (612.0, 792.0);
        assert!(ask(1.0, [0, 0, 612, 792]).fits(letter));
        assert!(
            !ask(1.0, [1, 0, 612, 792]).fits(letter),
            "past the right edge"
        );
        assert!(!ask(1.0, [0, 0, 0, 10]).fits(letter), "empty");
        assert!(!ask(f32::NAN, [0, 0, 1, 1]).fits(letter));
        assert!(!ask(-1.0, [0, 0, 1, 1]).fits(letter));
        let big = 120.0;
        assert!(
            !ask(big, [0, 0, MAX_SIDE + 1, 1]).fits(letter),
            "wider than a pixmap"
        );
        assert!(
            !ask(big, [0, 0, 9000, 9000]).fits(letter),
            "more pixels than the cap"
        );
    }

    #[test]
    fn a_hostile_opened_reply_is_refused() {
        let good = opened_bytes(&doc());
        let mut zero_pages = good.clone();
        zero_pages[1..5].copy_from_slice(&0u32.to_le_bytes());
        let mut many_pages = good.clone();
        many_pages[1..5].copy_from_slice(&(MAX_PAGES + 1).to_le_bytes());
        let mut nan_page = good.clone();
        nan_page[5..9].copy_from_slice(&f32::NAN.to_le_bytes());
        let mut huge_page = good.clone();
        huge_page[5..9].copy_from_slice(&1e9f32.to_le_bytes());
        // The outline count follows the two pages' sizes.
        let outline_at = 5 + 2 * 8;
        let mut long_outline = good.clone();
        long_outline[outline_at..outline_at + 4].copy_from_slice(&(MAX_OUTLINE + 1).to_le_bytes());
        let entry = outline_at + 4;
        let mut deep = good.clone();
        deep[entry] = MAX_DEPTH + 1;
        let mut off_the_end = good.clone();
        off_the_end[entry + 1..entry + 5].copy_from_slice(&2u32.to_le_bytes());
        let mut long_title = good.clone();
        long_title[entry + 5..entry + 7].copy_from_slice(&(MAX_TITLE as u16 + 1).to_le_bytes());
        for (name, b) in [
            ("no pages", zero_pages),
            ("too many pages", many_pages),
            ("a NaN size", nan_page),
            ("a huge page", huge_page),
            ("a long outline", long_outline),
            ("a deep entry", deep),
            ("an entry past the last page", off_the_end),
            ("a long title", long_title),
        ] {
            assert!(
                matches!(read_opened(&mut b.as_slice()), Err(Bad::Cap(_))),
                "{name} is refused"
            );
        }
        let cut_short = &good[..good.len() - 1];
        assert!(matches!(read_opened(&mut &cut_short[..]), Err(Bad::Io(_))));
        assert!(matches!(
            read_opened(&mut [9u8].as_slice()),
            Err(Bad::Tag(9))
        ));
    }

    #[test]
    fn a_picture_reply_must_be_the_size_asked() {
        let ask = Ask {
            page: 0,
            scale: 1.0,
            rect: [0, 0, 2, 1],
            turn: Turn::UP,
        };
        let mut b = Vec::new();
        write_picture(&mut b, 2, 1, [0xFF00_0000, 0xFFFF_FFFF]).unwrap();
        assert_eq!(
            read_picture(&mut b.as_slice(), &ask).unwrap().unwrap(),
            vec![0xFF00_0000, 0xFFFF_FFFF]
        );
        let mut other = Vec::new();
        write_picture(&mut other, 1, 2, [0, 0]).unwrap();
        assert!(matches!(
            read_picture(&mut other.as_slice(), &ask),
            Err(Bad::Cap(_))
        ));
        let short = &b[..b.len() - 1];
        assert!(matches!(
            read_picture(&mut &short[..], &ask),
            Err(Bad::Io(_))
        ));
    }

    #[test]
    fn a_request_reads_back_as_written() {
        let draw = Request::Draw(Ask {
            page: 3,
            scale: 2.0,
            rect: [0, 0, 10, 20],
            turn: Turn::UP,
        });
        let mut b = draw.to_bytes();
        b.extend(Request::Text(9).to_bytes());
        let mut r = b.as_slice();
        assert_eq!(Request::read(&mut r).unwrap(), Some(draw));
        assert_eq!(Request::read(&mut r).unwrap(), Some(Request::Text(9)));
        assert_eq!(Request::read(&mut r).unwrap(), None);
        assert!(Request::read(&mut b"X".as_slice()).is_err());
    }

    #[test]
    fn glyphs_read_back_held_to_the_page_and_without_control_or_format_characters() {
        let glyphs = [
            Glyph {
                text: "fi".into(),
                rect: [10.0, 20.0, 18.0, 32.0],
                vertical: true,
            },
            Glyph {
                text: "a\u{7}\u{202e}\u{200b}\u{200d}".into(),
                rect: [-5.0, 700.0, 700.0, 10.0],
                vertical: false,
            },
        ];
        let mut b = Vec::new();
        write_glyphs(&mut b, &glyphs).unwrap();
        let got = read_glyphs(&mut b.as_slice(), (612.0, 792.0))
            .unwrap()
            .unwrap();
        assert_eq!(got[0], glyphs[0]);
        assert_eq!(got[1].text, "a\u{200d}", "the joiner stays");
        assert_eq!(
            got[1].rect,
            [0.0, 10.0, 612.0, 700.0],
            "ordered and held to the page"
        );
        let mut long = vec![REPLY_GLYPHS];
        long.extend(1u32.to_le_bytes());
        long.extend([0u8; 17]);
        long.push(MAX_GLYPH_TEXT as u8 + 1);
        long.extend(vec![b'a'; MAX_GLYPH_TEXT + 1]);
        assert!(matches!(
            read_glyphs(&mut long.as_slice(), (612.0, 792.0)),
            Err(Bad::Cap(_))
        ));
        let mut many = vec![REPLY_GLYPHS];
        many.extend((MAX_GLYPHS as u32 + 1).to_le_bytes());
        assert!(matches!(
            read_glyphs(&mut many.as_slice(), (612.0, 792.0)),
            Err(Bad::Cap(_))
        ));
        let mut nan = Vec::new();
        let bad = Glyph {
            text: String::new(),
            rect: [f32::NAN, 0.0, 1.0, 1.0],
            vertical: false,
        };
        write_glyphs(&mut nan, &[bad]).unwrap();
        assert!(matches!(
            read_glyphs(&mut nan.as_slice(), (612.0, 792.0)),
            Err(Bad::Cap(_))
        ));
    }

    #[test]
    fn a_copy_reply_reads_back_as_written_and_an_offset_past_its_bytes_is_refused() {
        let copied = Copied {
            bytes: b"3 0 obj\n<< >>\nendobj\n4 0 obj\n<< >>\nendobj\n".to_vec(),
            offsets: vec![0, 21],
            forms: vec![
                None,
                Some(Form {
                    id: 4,
                    size: (612.0, 792.0),
                }),
            ],
        };
        let mut b = Vec::new();
        write_copied(&mut b, &copied).unwrap();
        assert_eq!(
            read_copied(&mut b.as_slice(), 2).unwrap(),
            Ok(copied.clone())
        );
        assert!(matches!(
            read_copied(&mut b.as_slice(), 3),
            Err(Bad::Cap(_))
        ));
        let past = Copied {
            offsets: vec![0, copied.bytes.len()],
            ..copied
        };
        let mut b = Vec::new();
        write_copied(&mut b, &past).unwrap();
        assert!(matches!(
            read_copied(&mut b.as_slice(), 2),
            Err(Bad::Cap(_))
        ));
    }

    #[test]
    fn reasons_are_capped_and_made_printable() {
        let mut b = Vec::new();
        write_failed(&mut b, "bad\npage").unwrap();
        let ask = Ask {
            page: 0,
            scale: 1.0,
            rect: [0, 0, 1, 1],
            turn: Turn::UP,
        };
        assert_eq!(
            read_picture(&mut b.as_slice(), &ask).unwrap(),
            Err("bad page".to_string())
        );
        let mut long = vec![REPLY_FAILED];
        long.extend((MAX_TEXT as u16 + 1).to_le_bytes());
        long.extend(vec![b'a'; MAX_TEXT + 1]);
        assert!(matches!(
            read_picture(&mut long.as_slice(), &ask),
            Err(Bad::Cap(_))
        ));
        let mut b = Vec::new();
        write_not_opened(&mut b, &NotOpened::Unreadable("x".repeat(5000))).unwrap();
        let Ok(Err(NotOpened::Unreadable(why))) = read_opened(&mut b.as_slice()) else {
            panic!("unreadable")
        };
        assert_eq!(why.len(), MAX_TEXT);
    }

    #[test]
    fn the_hello_carries_the_length_and_a_password_that_never_prints() {
        for typed in ["", "olive-42", "Zoë's π"] {
            let password = Password::new(Zeroizing::new(typed.to_string()));
            let b = hello(7, &password);
            assert_eq!(b.len(), b.capacity(), "written without growing");
            let (len, read) = read_hello(&mut b.as_slice()).unwrap().unwrap();
            assert_eq!((len, read.as_str()), (7, typed));
            assert_eq!(format!("{read:?}"), "Password(..)");
        }
        assert_eq!(read_hello(&mut [4u8; 9].as_slice()).unwrap(), Err(4));
        let mut long = hello(7, &Password::default()).to_vec();
        long[9..11].copy_from_slice(&u16::MAX.to_le_bytes());
        long.resize(1 << 17, b'a');
        assert!(read_hello(&mut long.as_slice()).is_err());
    }
}
