//! A file over the open limit, shown read-only a page at a time from the one fd held open.
//!
//! Page `k` (past the first) starts after the first line break ending in the `page` bytes from
//! `k * page`, else at a character boundary there, so a page holds at most `2 * page` bytes and
//! no line runs across two pages unless it is longer than a page. Only the page shown is held,
//! with the start, line breaks before and line's characters before each page counted so far:
//! every read is bounded however large the file. Every read past the first page (a page turn, a
//! count, Go To, Find, a copy) runs on a walk on a thread of its own ([`walk`]), so a disk that
//! stops answering never holds the window.

mod view;
pub(crate) mod walk;

pub(crate) use view::{At, Opened, Walking, page_recovered};

use crate::document::{Encoding, Format, LineEnd, bom_of, decode_lossy, sniff};
use std::fs::File;
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

/// Bytes per page.
pub(crate) const PAGE_BYTES: u64 = 1 << 20;
/// What the search for a page's first line break reads at a time.
const PROBE: usize = 64 << 10;

/// What a change to the file is told by: its identity, size and modification time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: (i64, i64),
}

impl Seen {
    fn of(m: &std::fs::Metadata) -> Seen {
        Seen {
            dev: m.dev(),
            ino: m.ino(),
            len: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
        }
    }
}

/// How the file differs from the one opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Text was added past its end: every page shown still matches it.
    Grown,
    /// It was rewritten, shrank, or another file took its name.
    Other,
}

/// One page's text, its trailing line break left out when another page follows.
pub(crate) struct Page {
    pub(crate) text: String,
    /// Whether it ends inside a line that goes on on the next page.
    pub(crate) cut: bool,
}

pub(crate) struct Paged {
    file: File,
    /// The name the file was opened by, which a replace or removal is told against.
    path: PathBuf,
    opened: Seen,
    page_bytes: u64,
    encoding: Encoding,
    /// LF (a CRLF break ends in one) or CR: whichever the first page breaks its lines with.
    line_end: LineEnd,
    /// Where the text starts, past a BOM.
    start: u64,
    count: usize,
    /// Where each page counted so far starts, how many line breaks come before it, and how many
    /// characters of the line it starts inside come before it. Page 0's are always there.
    starts: Vec<u64>,
    breaks_before: Vec<u64>,
    cols_before: Vec<u64>,
    /// The last page start found past the counted ones, so a jump probes it once.
    probed: Option<(usize, u64)>,
    /// The page shown.
    pub(crate) page: usize,
    /// The change note was raised; it is raised once.
    noted: bool,
    /// A change a walk saw, for the window to note.
    change: Option<Change>,
}

impl Paged {
    /// Opens `path` read as `read_as`, or detecting the encoding from its BOM, else from whether
    /// its first page is UTF-8. A FIFO or device fails without blocking.
    pub(crate) fn open(
        path: &Path,
        read_as: Option<Encoding>,
        page_bytes: u64,
    ) -> io::Result<Paged> {
        Paged::from_file(
            reprisefs::ops::open_regular(path)?,
            path,
            read_as,
            page_bytes,
        )
    }

    /// [`Paged::open`] of `file`, opened by the name `path`.
    pub(crate) fn from_file(
        file: File,
        path: &Path,
        read_as: Option<Encoding>,
        page_bytes: u64,
    ) -> io::Result<Paged> {
        let opened = Seen::of(&file.metadata()?);
        let mut head = vec![0; page_bytes.min(opened.len) as usize];
        let got = read_full_at(&file, &mut head, 0)?;
        head.truncate(got);
        let encoding = match read_as.or(sniff(&head)) {
            Some(e) => e,
            None => match std::str::from_utf8(&head) {
                Ok(_) => Encoding::Utf8,
                // A character cut by the end of the page is still UTF-8.
                Err(e) if e.error_len().is_none() => Encoding::Utf8,
                Err(_) => Encoding::Cp1252,
            },
        };
        let bom = bom_of(encoding);
        let start = match !bom.is_empty() && head.starts_with(bom) {
            true => bom.len() as u64,
            false => 0,
        };
        let line_end = match LineEnd::of(&decode_lossy(&head, encoding)) {
            LineEnd::Cr => LineEnd::Cr,
            LineEnd::Lf | LineEnd::Crlf => LineEnd::Lf,
        };
        let mut paged = Paged {
            file,
            path: path.to_path_buf(),
            opened,
            page_bytes: page_bytes.max(4),
            encoding,
            line_end,
            start,
            count: 1,
            starts: vec![start],
            breaks_before: vec![0],
            cols_before: vec![0],
            probed: None,
            page: 0,
            noted: false,
            change: None,
        };
        paged.count = paged.page_count()?;
        Ok(paged)
    }

    /// A second view of the same file through its own fd, with the counts made so far, for a
    /// walk on another thread.
    pub(crate) fn try_clone(&self) -> io::Result<Paged> {
        Ok(Paged {
            file: self.file.try_clone()?,
            path: self.path.clone(),
            starts: self.starts.clone(),
            breaks_before: self.breaks_before.clone(),
            cols_before: self.cols_before.clone(),
            ..*self
        })
    }

    /// Takes the counts `other`, a clone of this view, made past this one's. Whether `other` is
    /// a view of the same file read the same way; nothing is taken from another.
    pub(crate) fn absorb(&mut self, other: Paged) -> bool {
        let view = |p: &Paged| (p.opened, p.encoding, p.page_bytes, p.start);
        if view(&other) != view(self) {
            return false;
        }
        if other.starts.len() > self.starts.len() {
            self.starts = other.starts;
            self.breaks_before = other.breaks_before;
            self.cols_before = other.cols_before;
        }
        if other.probed.is_some() {
            self.probed = other.probed;
        }
        self.noted |= other.noted;
        self.change = self.change.or(other.change);
        true
    }

    fn page_count(&mut self) -> io::Result<usize> {
        let text = self.opened.len.saturating_sub(self.start);
        if text == 0 {
            return Ok(1);
        }
        let last = usize::try_from((text - 1) / self.page_bytes).unwrap_or(usize::MAX);
        if last > 0 && self.boundary(last)? >= self.opened.len {
            return Ok(last);
        }
        Ok(last + 1)
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// The file's size when it was opened.
    pub(crate) fn len(&self) -> u64 {
        self.opened.len
    }

    /// The format the file is read in, which Save As shows.
    pub(crate) fn format(&self) -> Format {
        Format {
            encoding: self.encoding,
            bom: self.start > 0,
            line_end: self.line_end,
        }
    }

    pub(crate) fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub(crate) fn page_bytes(&self) -> u64 {
        self.page_bytes
    }

    fn unit(&self) -> u64 {
        match self.encoding {
            Encoding::Utf16Le | Encoding::Utf16Be => 2,
            Encoding::Utf8 | Encoding::Cp1252 => 1,
        }
    }

    /// `c`, `\n` or `\r`, as one unit of the encoding.
    fn ascii(&self, c: u8) -> &'static [u8] {
        const LF: [&[u8]; 3] = [b"\n", b"\n\0", b"\0\n"];
        const CR: [&[u8]; 3] = [b"\r", b"\r\0", b"\0\r"];
        let set = if c == b'\r' { CR } else { LF };
        match self.encoding {
            Encoding::Utf8 | Encoding::Cp1252 => set[0],
            Encoding::Utf16Le => set[1],
            Encoding::Utf16Be => set[2],
        }
    }

    /// The unit lines break on.
    fn newline(&self) -> &'static [u8] {
        match self.line_end {
            LineEnd::Cr => self.ascii(b'\r'),
            LineEnd::Lf | LineEnd::Crlf => self.ascii(b'\n'),
        }
    }

    fn units<'a>(&self, bytes: &'a [u8]) -> std::slice::ChunksExact<'a, u8> {
        let unit = self.unit() as usize;
        bytes[..bytes.len() - bytes.len() % unit].chunks_exact(unit)
    }

    /// The line breaks in `bytes`, which start on a character.
    fn breaks_in(&self, bytes: &[u8]) -> u64 {
        match self.unit() {
            1 => {
                let nl = self.newline()[0];
                bytes.iter().filter(|&&b| b == nl).count() as u64
            }
            _ => self.units(bytes).filter(|&u| u == self.newline()).count() as u64,
        }
    }

    /// The characters in `bytes`, which start on one: what Col counts.
    fn chars_in(&self, bytes: &[u8]) -> u64 {
        match self.encoding {
            Encoding::Utf8 => bytes.iter().filter(|&&b| b & 0xC0 != 0x80).count() as u64,
            Encoding::Cp1252 => bytes.len() as u64,
            Encoding::Utf16Le | Encoding::Utf16Be => self
                .units(bytes)
                .filter(|u| !(0xDC00..=0xDFFF).contains(&self.unit_value(u)))
                .count() as u64,
        }
    }

    fn unit_value(&self, u: &[u8]) -> u16 {
        match self.encoding {
            Encoding::Utf16Le => u16::from_le_bytes([u[0], u[1]]),
            _ => u16::from_be_bytes([u[0], u[1]]),
        }
    }

    /// Where page `k` starts: from the counts, else probed once and kept.
    fn boundary(&mut self, k: usize) -> io::Result<u64> {
        if let Some(&at) = self.starts.get(k) {
            return Ok(at);
        }
        if let Some((p, at)) = self.probed
            && p == k
        {
            return Ok(at);
        }
        let at = self.probe(k)?;
        self.probed = Some((k, at));
        Ok(at)
    }

    /// Reads at most a page from `k * page` for the first line break.
    fn probe(&self, k: usize) -> io::Result<u64> {
        let unit = self.unit();
        let at = self.start + k as u64 * self.page_bytes;
        let end = (at + self.page_bytes - unit).min(self.opened.len);
        let newline = self.newline();
        let mut buf = vec![0; PROBE];
        let mut from = at - unit;
        while from < end {
            let want = (end - from).min(PROBE as u64) as usize;
            let got = read_full_at(&self.file, &mut buf[..want], from)?;
            if let Some(i) = self.units(&buf[..got]).position(|u| u == newline) {
                return Ok(from + (i as u64 + 1) * unit);
            }
            if got < want {
                break;
            }
            from += got as u64;
        }
        self.char_start(at)
    }

    /// `at`, or past the continuation bytes of a character it falls inside.
    fn char_start(&self, at: u64) -> io::Result<u64> {
        let mut head = [0; 4];
        let got = read_full_at(&self.file, &mut head, at)?;
        let head = &head[..got];
        let skip = match self.encoding {
            Encoding::Utf8 => head
                .iter()
                .take(3)
                .take_while(|&&b| b & 0xC0 == 0x80)
                .count(),
            Encoding::Utf16Le | Encoding::Utf16Be if head.len() >= 2 => {
                match (0xDC00..=0xDFFF).contains(&self.unit_value(head)) {
                    true => 2,
                    false => 0,
                }
            }
            _ => 0,
        };
        Ok(at + skip as u64)
    }

    /// Page `k`'s text, counting it when it is the first page not counted yet.
    pub(crate) fn read(&mut self, k: usize) -> io::Result<Page> {
        let k = k.min(self.count - 1);
        let mut bytes = self.bytes(k)?;
        let last = k + 1 == self.count;
        let newline = self.newline();
        let cut = !last && !bytes.ends_with(newline);
        if !last && !cut {
            bytes.truncate(bytes.len() - newline.len());
            let cr = self.ascii(b'\r');
            if self.line_end == LineEnd::Lf && bytes.ends_with(cr) {
                bytes.truncate(bytes.len() - cr.len());
            }
        }
        let text = decode_lossy(&bytes, self.encoding);
        let text = match self.line_end {
            LineEnd::Cr => text.replace('\r', "\n"),
            LineEnd::Lf | LineEnd::Crlf => text,
        };
        Ok(Page { text, cut })
    }

    /// Page `k`'s bytes, at most `2 * page_bytes` of them; fewer when the file shrank.
    fn bytes(&mut self, k: usize) -> io::Result<Vec<u8>> {
        let last = k + 1 == self.count;
        let from = self.boundary(k)?;
        let to = match last {
            true => self.opened.len,
            false => self.boundary(k + 1)?,
        };
        let mut bytes = vec![0; to.saturating_sub(from) as usize];
        let got = read_full_at(&self.file, &mut bytes, from)?;
        bytes.truncate(got);
        if k + 1 == self.starts.len() && !last {
            let newline = self.newline();
            let tail = match self.units(&bytes).rposition(|u| u == newline) {
                Some(i) => self.chars_in(&bytes[(i + 1) * self.unit() as usize..]),
                None => self.cols_before[k] + self.chars_in(&bytes),
            };
            self.starts.push(to);
            self.breaks_before
                .push(self.breaks_before[k] + self.breaks_in(&bytes));
            self.cols_before.push(tail);
        }
        Ok(bytes)
    }

    /// How many pages are counted: each of them has its start and the lines before it.
    pub(crate) fn counted(&self) -> usize {
        self.starts.len()
    }

    /// Counts the first page not counted yet.
    pub(crate) fn count_next(&mut self) -> io::Result<()> {
        if self.starts.len() < self.count {
            self.bytes(self.starts.len() - 1)?;
        }
        Ok(())
    }

    /// The 0-based line page `k` starts on and the characters of that line before the page;
    /// `None` until page `k` is counted.
    pub(crate) fn first_line(&self, k: usize) -> Option<(u64, u64)> {
        Some((*self.breaks_before.get(k)?, *self.cols_before.get(k)?))
    }

    /// The page that may hold 0-based line `line` once the pages are counted that far; `None`
    /// while that takes another page counted.
    pub(crate) fn counted_page_of(&self, line: u64) -> Option<usize> {
        let k = (self.breaks_before)
            .partition_point(|&b| b <= line)
            .saturating_sub(1);
        (k + 1 >= self.count || k + 1 < self.starts.len()).then_some(k)
    }

    /// The page holding 0-based line `line` and the line's index on it, `Some(None)` past the
    /// last line; `None` while that takes another page counted.
    pub(crate) fn locate(&mut self, line: u64) -> io::Result<Option<Option<(usize, usize)>>> {
        let Some(k) = self.counted_page_of(line) else {
            return Ok(None);
        };
        if k + 1 == self.count {
            let page = self.read(k)?;
            let lines = page.text.bytes().filter(|&b| b == b'\n').count() as u64;
            if line > self.breaks_before[k] + lines {
                return Ok(Some(None));
            }
        }
        // A line longer than a page starts on the first page it is on.
        let mut k = k;
        while k > 0 && self.breaks_before[k] == line && self.cols_before[k] > 0 {
            k -= 1;
        }
        Ok(Some(Some((k, (line - self.breaks_before[k]) as usize))))
    }

    /// How the file changed, shrank, grew, or another file took its name since it opened, the
    /// first time that is seen.
    pub(crate) fn changed(&mut self) -> Option<Change> {
        if self.noted {
            return None;
        }
        let held = self.file.metadata().ok().map(|m| Seen::of(&m));
        let named = std::fs::metadata(&self.path).ok();
        let same_name =
            named.is_some_and(|m| (m.dev(), m.ino()) == (self.opened.dev, self.opened.ino));
        let change = match held {
            Some(h) if h == self.opened && same_name => return None,
            Some(h) if same_name && h.len > self.opened.len => Change::Grown,
            _ => Change::Other,
        };
        self.noted = true;
        Some(change)
    }

    /// Keeps the first change [`Paged::changed`] sees for [`Paged::take_change`].
    pub(crate) fn look_for_change(&mut self) {
        if let Some(change) = self.changed() {
            self.change = Some(change);
        }
    }

    /// The change a walk saw, once.
    pub(crate) fn take_change(&mut self) -> Option<Change> {
        self.change.take()
    }

    /// Whether `path` names the file this view holds.
    pub(crate) fn is(&self, path: &Path) -> bool {
        std::fs::metadata(path)
            .is_ok_and(|m| (m.dev(), m.ino()) == (self.opened.dev, self.opened.ino))
    }

    /// Takes the counts made in `old`, a view of the same bytes.
    pub(crate) fn take_counts(&mut self, old: &Paged) {
        let same = |p: &Paged| (p.opened.len, p.encoding, p.line_end, p.page_bytes, p.start);
        if same(old) == same(self) {
            self.starts.clone_from(&old.starts);
            self.breaks_before.clone_from(&old.breaks_before);
            self.cols_before.clone_from(&old.cols_before);
        }
    }
}

/// Reads into `buf` from `at` until it is full or the file ends, giving the bytes read.
fn read_full_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match file.read_at(&mut buf[got..], at + got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

#[cfg(test)]
mod tests;
