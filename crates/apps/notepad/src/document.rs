//! Notepad file I/O: reading, encodings and line ends.

use reprisekit::tr;
use std::path::{Path, PathBuf};

/// What a save checks its file against ([`Stamp::holds`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stamp {
    pub(crate) file: Seen,
    /// A hash of the bytes the document was read from or written as.
    bytes: Option<u64>,
}

/// A file as a `stat` tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    mtime: i64,
    mtime_nsec: i64,
    len: u64,
    ino: u64,
}

impl Stamp {
    /// The file `path` names, through a symlink, whose own times stay put when its target is
    /// rewritten. `None` when there is no file.
    pub(crate) fn of(path: &Path) -> Option<Stamp> {
        Some(Seen::of(&std::fs::metadata(path).ok()?).into())
    }

    /// [`Stamp::of`] a file just read from, or written as, `bytes`.
    pub(crate) fn holding(path: &Path, bytes: &[u8]) -> Option<Stamp> {
        let bytes = Some(hash(bytes));
        Stamp::of(path).map(|s| Stamp { bytes, ..s })
    }

    /// Whether the file at `path`, there as `now`, is still the one stamped. A share numbers its files
    /// anew on a new connection and may round their times otherwise, so a file of the same size is
    /// read again, and only other bytes count as a change.
    pub(crate) fn holds(&self, path: &Path, now: Seen) -> bool {
        self.file == now
            || self.file.len == now.len
                && self.bytes.is_some_and(|b| {
                    reprisefs::ops::read_regular(path, now.len).is_ok_and(|now| hash(&now) == b)
                })
    }
}

/// The file as it was seen, whatever it holds.
impl From<Seen> for Stamp {
    fn from(file: Seen) -> Stamp {
        Stamp { file, bytes: None }
    }
}

impl Seen {
    fn of(m: &std::fs::Metadata) -> Seen {
        use std::os::unix::fs::MetadataExt;
        Seen {
            mtime: m.mtime(),
            mtime_nsec: m.mtime_nsec(),
            len: m.len(),
            ino: m.ino(),
        }
    }

    /// The file at `path` now, None when it was removed. A server that does not answer, which on some
    /// shares looks like a removed file, is an error.
    pub(crate) fn now(path: &Path) -> std::io::Result<Option<Seen>> {
        if let Ok(m) = std::fs::metadata(path) {
            return Ok(Some(Seen::of(&m)));
        }
        if let Some(silent) = reprisefs::netshare::silent(path) {
            return Err(silent);
        }
        // The share answers, perhaps only again.
        match std::fs::metadata(path) {
            Ok(m) => Ok(Some(Seen::of(&m))),
            Err(e) => match e.kind() {
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Ok(None),
                _ => Err(e),
            },
        }
    }
}

fn hash(bytes: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf16Le,
    Utf16Be,
    Cp1252,
    Cp1250,
    Iso8859_2,
}

impl Encoding {
    /// The code page of an encoding with one byte a character.
    pub(crate) fn code_page(self) -> Option<&'static crate::codepage::CodePage> {
        match self {
            Encoding::Utf8 | Encoding::Utf16Le | Encoding::Utf16Be => None,
            Encoding::Cp1252 => Some(&crate::codepage::CP1252),
            Encoding::Cp1250 => Some(&crate::codepage::CP1250),
            Encoding::Iso8859_2 => Some(&crate::codepage::ISO_8859_2),
        }
    }

    /// The code page of a text that is not Unicode, by the language of the system.
    pub(crate) fn of_system() -> Encoding {
        let set = |k: &&str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Encoding::of_locale(
            &(["LC_ALL", "LC_CTYPE", "LANG"].iter())
                .find_map(set)
                .unwrap_or_default(),
        )
    }

    /// CP1250 for the languages it is the code page of, else CP1252.
    fn of_locale(locale: &str) -> Encoding {
        const CENTRAL_EUROPEAN: [&str; 10] =
            ["bs", "cs", "hr", "hu", "pl", "ro", "sk", "sl", "sq", "tk"];
        let language = locale.split(['_', '-', '.', '@']).next().unwrap_or("");
        // Serbian is Cyrillic, CP1251, unless its locale says Latin.
        let serbian_latin = language == "sr" && locale.ends_with("@latin");
        match CENTRAL_EUROPEAN.contains(&language) || serbian_latin {
            true => Encoding::Cp1250,
            false => Encoding::Cp1252,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LineEnd {
    #[default]
    Lf,
    Crlf,
    Cr,
}

impl LineEnd {
    /// Any `\r\n` makes a file CRLF, so a mixed file stays CRLF; a lone `\r` makes it CR only
    /// when it has no `\n` at all.
    pub(crate) fn of(text: &str) -> LineEnd {
        if text.contains("\r\n") {
            LineEnd::Crlf
        } else if text.contains('\r') && !text.contains('\n') {
            LineEnd::Cr
        } else {
            LineEnd::Lf
        }
    }

    pub(crate) fn sep(self) -> &'static str {
        match self {
            LineEnd::Lf => "\n",
            LineEnd::Crlf => "\r\n",
            LineEnd::Cr => "\r",
        }
    }

    /// Its name in the `status-line-end` message and in an [`Origin`].
    pub(crate) fn key(self) -> &'static str {
        match self {
            LineEnd::Lf => "lf",
            LineEnd::Crlf => "crlf",
            LineEnd::Cr => "cr",
        }
    }

    fn from_key(key: &str) -> Option<LineEnd> {
        let all = [LineEnd::Lf, LineEnd::Crlf, LineEnd::Cr];
        all.into_iter().find(|e| e.key() == key)
    }

    /// `text` with its breaks as the edit splits them: CR ones become LF.
    pub(crate) fn to_edit(self, text: &str) -> std::borrow::Cow<'_, str> {
        match self {
            LineEnd::Cr => text.replace('\r', "\n").into(),
            LineEnd::Lf | LineEnd::Crlf => text.into(),
        }
    }
}

/// Whether `a` and `b` name one file, through a link or not; false when either is missing.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    id(a).is_some_and(|a| Some(a) == id(b))
}

/// How a document's bytes sit on disk, which a save writes back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Format {
    pub(crate) encoding: Encoding,
    /// A UTF-16 file always has one.
    pub(crate) bom: bool,
    pub(crate) line_end: LineEnd,
}

/// The Save As encoding rows, in the combo's order, each with its `encoding-name` key.
pub(crate) const ENCODINGS: [(&str, Encoding, bool); 7] = [
    ("utf-8", Encoding::Utf8, false),
    ("utf-8-bom", Encoding::Utf8, true),
    ("utf-16-le", Encoding::Utf16Le, true),
    ("utf-16-be", Encoding::Utf16Be, true),
    ("cp1252", Encoding::Cp1252, false),
    ("cp1250", Encoding::Cp1250, false),
    ("iso-8859-2", Encoding::Iso8859_2, false),
];

/// The Open encoding rows under Auto-Detect, in the combo's order, each with its `encoding-name`
/// key.
pub(crate) const READ_AS: [(&str, Encoding); 6] = [
    ("utf-8", Encoding::Utf8),
    ("utf-16-le", Encoding::Utf16Le),
    ("utf-16-be", Encoding::Utf16Be),
    ("cp1252", Encoding::Cp1252),
    ("cp1250", Encoding::Cp1250),
    ("iso-8859-2", Encoding::Iso8859_2),
];

/// The name `encoding-name` gives the encoding `key` names.
pub(crate) fn shown_encoding(key: &str) -> String {
    tr!("encoding-name", encoding = key)
}

impl Format {
    /// This format's row in `ENCODINGS`.
    pub(crate) fn encoding_row(self) -> usize {
        ENCODINGS
            .iter()
            .position(|&(_, e, bom)| e == self.encoding && bom == self.bom)
            .unwrap_or(0)
    }

    /// This format with the encoding of `ENCODINGS[row]`.
    pub(crate) fn with_encoding_row(self, row: usize) -> Format {
        let (_, encoding, bom) = ENCODINGS.get(row).copied().unwrap_or(ENCODINGS[0]);
        Format {
            encoding,
            bom,
            ..self
        }
    }

    /// Whether every character of `lines` has bytes in this format's encoding.
    pub(crate) fn holds(self, lines: &[impl AsRef<str>]) -> bool {
        self.encoding.code_page().is_none_or(|page| {
            (lines.iter()).all(|l| l.as_ref().chars().all(|c| page.byte(c).is_some()))
        })
    }

    /// This format in UTF-8 without a BOM, which holds any text.
    pub(crate) fn utf8(self) -> Format {
        Format {
            encoding: Encoding::Utf8,
            bom: false,
            ..self
        }
    }
}

const BOM_UTF8: &[u8] = b"\xEF\xBB\xBF";
const BOM_UTF16LE: &[u8] = b"\xFF\xFE";
const BOM_UTF16BE: &[u8] = b"\xFE\xFF";

/// A file whose bytes do not decode in the encoding it was read as.
#[derive(Debug)]
pub(crate) struct Undecodable {
    pub(crate) encoding: Encoding,
    /// The text with each bad sequence replaced by U+FFFD.
    pub(crate) lossy: String,
}

impl std::fmt::Display for Undecodable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "not valid {}", encoding_id(self.encoding))
    }
}

impl std::error::Error for Undecodable {}

/// The name of `e` without its byte order, as a sentence names it.
pub(crate) fn encoding_name(e: Encoding) -> String {
    shown_encoding(encoding_id(e))
}

/// `e`'s stable id without its byte order: the `encoding-name` selector, and its name in logs.
fn encoding_id(e: Encoding) -> &'static str {
    match e {
        Encoding::Utf8 => "utf-8",
        Encoding::Utf16Le | Encoding::Utf16Be => "utf-16",
        Encoding::Cp1252 => "cp1252",
        Encoding::Cp1250 => "cp1250",
        Encoding::Iso8859_2 => "iso-8859-2",
    }
}

pub(crate) fn bom_of(e: Encoding) -> &'static [u8] {
    match e {
        Encoding::Utf8 => BOM_UTF8,
        Encoding::Utf16Le => BOM_UTF16LE,
        Encoding::Utf16Be => BOM_UTF16BE,
        Encoding::Cp1252 | Encoding::Cp1250 | Encoding::Iso8859_2 => b"",
    }
}

/// How many leading bytes [`sniff`] weighs for UTF-16 without a BOM.
const SNIFF_BYTES: usize = 4096;

/// The encoding `bytes` start with a BOM of, else UTF-16 LE or BE when most of the first
/// [`SNIFF_BYTES`] hold a 00 in the high byte of each unit and few in the low one, and at most
/// one unit in 20 is a control other than TAB, LF and CR, so 16-bit binary stays out.
pub(crate) fn sniff(bytes: &[u8]) -> Option<Encoding> {
    let bom = [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be]
        .into_iter()
        .find(|&e| bytes.starts_with(bom_of(e)));
    bom.or_else(|| {
        let units = bytes[..bytes.len().min(SNIFF_BYTES)].as_chunks::<2>().0;
        let zeros = |i: usize| units.iter().filter(|u| u[i] == 0).count();
        let (mostly, few) = (
            |z: usize| z * 2 > units.len(),
            |z: usize| z * 10 < units.len(),
        );
        let (guess, unit): (_, fn([u8; 2]) -> u16) = match (zeros(0), zeros(1)) {
            _ if units.len() < 2 => return None,
            (even, odd) if mostly(odd) && few(even) => (Encoding::Utf16Le, u16::from_le_bytes),
            (even, odd) if mostly(even) && few(odd) => (Encoding::Utf16Be, u16::from_be_bytes),
            _ => return None,
        };
        let control = |&u: &[u8; 2]| matches!(unit(u), 0..0x09 | 0x0B | 0x0C | 0x0E..0x20);
        let controls = units.iter().filter(|u| control(u)).count();
        (controls * 20 <= units.len()).then_some(guess)
    })
}

/// A file's text and format, read as `read_as`, or with `None` as [`sniff`] guesses, else as
/// UTF-8 when it is valid UTF-8, else in the system's code page ([`Encoding::of_system`]). A UTF-16
/// guess without a BOM that doesn't decode falls back to those two. A BOM of the encoding read is
/// not part of the text. A code page gives every byte a character, so a file read in one always
/// decodes.
pub(crate) fn decode(
    bytes: &[u8],
    read_as: Option<Encoding>,
) -> Result<(String, Format), Undecodable> {
    let sniffed = sniff(bytes);
    let plain = || match std::str::from_utf8(bytes) {
        Ok(_) => Encoding::Utf8,
        Err(_) => Encoding::of_system(),
    };
    let encoding = read_as.or(sniffed).unwrap_or_else(plain);
    let bom = bom_of(encoding);
    let has_bom = !bom.is_empty() && bytes.starts_with(bom);
    let body = &bytes[if has_bom { bom.len() } else { 0 }..];
    let text = match encoding {
        Encoding::Utf8 => std::str::from_utf8(body)
            .map(str::to_string)
            .map_err(|_| String::from_utf8_lossy(body).into_owned()),
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let unit = if encoding == Encoding::Utf16Le {
                u16::from_le_bytes
            } else {
                u16::from_be_bytes
            };
            let units: Vec<u16> = body.as_chunks::<2>().0.iter().map(|&c| unit(c)).collect();
            match String::from_utf16(&units) {
                Ok(t) if body.len().is_multiple_of(2) => Ok(t),
                Ok(t) => Err(t + "\u{fffd}"),
                Err(_) => Err(String::from_utf16_lossy(&units)),
            }
        }
        Encoding::Cp1252 | Encoding::Cp1250 | Encoding::Iso8859_2 => {
            Ok(decode_lossy(body, encoding))
        }
    };
    let guessed = read_as.is_none() && !has_bom && sniffed.is_some();
    if guessed && text.is_err() {
        return decode(bytes, Some(plain()));
    }
    let text = text.map_err(|lossy| Undecodable { encoding, lossy })?;
    let format = Format {
        encoding,
        bom: has_bom || matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be),
        line_end: LineEnd::of(&text),
    };
    Ok((text, format))
}

/// `bytes` in `encoding` with each bad sequence replaced by U+FFFD: the text of a page of a file
/// too large to open, which is never written back.
pub(crate) fn decode_lossy(bytes: &[u8], encoding: Encoding) -> String {
    if let Some(page) = encoding.code_page() {
        return bytes.iter().map(|&b| page.char(b)).collect();
    }
    match encoding {
        Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        _ => {
            let unit = match encoding {
                Encoding::Utf16Le => u16::from_le_bytes,
                _ => u16::from_be_bytes,
            };
            let (units, odd) = bytes.as_chunks::<2>();
            let units: Vec<u16> = units.iter().map(|&c| unit(c)).collect();
            let text = String::from_utf16_lossy(&units);
            match odd.is_empty() {
                true => text,
                false => text + "\u{fffd}",
            }
        }
    }
}

/// `lines` joined by `format`'s line end, in its encoding, after its BOM; `None` when the
/// encoding cannot hold a character of them.
pub(crate) fn encode(lines: &[impl AsRef<str>], format: Format) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if format.bom {
        out.extend_from_slice(bom_of(format.encoding));
    }
    for (i, line) in lines.iter().enumerate() {
        let sep = if i > 0 { format.line_end.sep() } else { "" };
        for part in [sep, line.as_ref()] {
            match format.encoding {
                Encoding::Utf8 => out.extend_from_slice(part.as_bytes()),
                Encoding::Utf16Le => part
                    .encode_utf16()
                    .for_each(|u| out.extend_from_slice(&u.to_le_bytes())),
                Encoding::Utf16Be => part
                    .encode_utf16()
                    .for_each(|u| out.extend_from_slice(&u.to_be_bytes())),
                Encoding::Cp1252 | Encoding::Cp1250 | Encoding::Iso8859_2 => {
                    let page = format.encoding.code_page()?;
                    for c in part.chars() {
                        out.push(page.byte(c)?);
                    }
                }
            }
        }
    }
    Some(out)
}

/// The error of a write `encode` refused.
pub(crate) fn unheld(format: Format) -> std::io::Error {
    let id = encoding_id(format.encoding);
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("{id} cannot hold the text"),
    )
}

/// Largest file Notepad opens to edit, as the whole text lives in one edit buffer; a larger one
/// opens read-only a page at a time ([`crate::paged`]).
pub(crate) const MAX_OPEN_BYTES: u64 = 32 << 20;

/// Largest recovery file Notepad reads back: editing can grow a document past [`MAX_OPEN_BYTES`].
pub(crate) const MAX_RECOVERED_BYTES: u64 = 256 << 20;

/// Only a regular file up to `MAX_OPEN_BYTES` that `decode` reads, which an [`Undecodable`] inside
/// the error says otherwise; a FIFO or device fails without blocking. With the file's stamp once
/// read.
pub(crate) fn read_text_as(
    path: &Path,
    read_as: Option<Encoding>,
) -> std::io::Result<(String, Format, Option<Stamp>)> {
    let bytes = reprisefs::ops::read_regular(path, MAX_OPEN_BYTES)?;
    let (text, format) = decode(&bytes, read_as)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok((text, format, Stamp::holding(path, &bytes)))
}

/// A recovery file's text, read up to `max` bytes without following a link, in the encoding it
/// was kept in.
pub(crate) fn read_recovered(path: &Path, max: u64) -> std::io::Result<(String, Format)> {
    let bytes = reprisefs::ops::read_regular_nofollow(path, max)?;
    decode(&bytes, None).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Whether the recovery file at `path` holds no text: it is empty or only a byte-order mark,
/// whose longest is UTF-8's 3 bytes.
pub(crate) fn recovered_nothing(path: &Path) -> bool {
    read_recovered(path, 3).is_ok_and(|(text, _)| text.is_empty())
}

pub(crate) fn open_failed_text(path: &Path, e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let path = path.display().to_string();
    match e.kind() {
        ErrorKind::NotFound => tr!("open-not-found", path = path),
        ErrorKind::FileTooLarge => tr!(
            "open-too-large",
            path = path,
            limit = reprisefs::props::short_size_floor(MAX_OPEN_BYTES)
        ),
        ErrorKind::InvalidInput | ErrorKind::IsADirectory => tr!("open-not-a-file", path = path),
        ErrorKind::PermissionDenied => tr!("open-denied", path = path),
        _ => tr!("open-failed", path = path, error = e.to_string()),
    }
}

/// Where unsaved text is kept: `$XDG_STATE_HOME/reprise/notepad`.
pub(crate) fn recovery_dir() -> Option<PathBuf> {
    reprisefs::recovery::dir("notepad")
}

/// The file unsaved text belongs to: where a save of the text goes once it is recovered, in which
/// format, and what tells whether another program changed the file since the text was read from it.
/// Kept with the recovery file as [`Origin::to_bytes`] writes it.
#[derive(Clone, Debug)]
pub(crate) struct Origin {
    pub(crate) path: PathBuf,
    /// None for a file that was not there yet.
    pub(crate) stamp: Option<Stamp>,
    pub(crate) format: Format,
}

impl Origin {
    /// A line of fields between spaces, then the path to the end: paths may hold line breaks.
    fn to_bytes(&self) -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;
        let encoding = ENCODINGS[self.format.encoding_row()].0;
        let mut line = format!("{encoding} {}", self.format.line_end.key());
        if let Some(Stamp { file, bytes }) = self.stamp {
            let (mtime, nsec) = (file.mtime, file.mtime_nsec);
            line += &format!(" {mtime} {nsec} {} {}", file.len, file.ino);
            if let Some(hash) = bytes {
                line += &format!(" {hash}");
            }
        }
        line.push('\n');
        [line.as_bytes(), self.path.as_os_str().as_bytes()].concat()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Origin> {
        use std::os::unix::ffi::OsStrExt;
        let cut = bytes.iter().position(|&b| b == b'\n')?;
        let mut fields = std::str::from_utf8(&bytes[..cut]).ok()?.split(' ');
        let encoding = fields.next()?;
        let row = ENCODINGS.iter().position(|(key, ..)| *key == encoding)?;
        let line_end = LineEnd::from_key(fields.next()?)?;
        let stamp = match fields.collect::<Vec<_>>()[..] {
            [] => None,
            [mtime, nsec, len, ino, ref hash @ ..] => Some(Stamp {
                file: Seen {
                    mtime: mtime.parse().ok()?,
                    mtime_nsec: nsec.parse().ok()?,
                    len: len.parse().ok()?,
                    ino: ino.parse().ok()?,
                },
                bytes: hash.first().and_then(|h| h.parse().ok()),
            }),
            _ => return None,
        };
        let format = Format {
            line_end,
            ..Format::default()
        };
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[cut + 1..]));
        path.is_absolute().then(|| Origin {
            path,
            stamp,
            format: format.with_encoding_row(row),
        })
    }

    /// The file the text in recovery file `file` belongs to. None for an Untitled text's, and for a
    /// copy out of an archive that is gone, which nothing could be saved to.
    pub(crate) fn of(file: &Path) -> Option<Origin> {
        let origin = Origin::from_bytes(&reprisefs::recovery::origin(file)?)?;
        let gone = reprisefs::archive::is_copy(&origin.path) && !origin.path.exists();
        (!gone).then_some(origin)
    }
}

/// Keeps `text`, its lines broken by `\n`, in the recovery file `held` claims or in a new one in
/// `dir` for `stem`, with the file it belongs to ([`reprisefs::recovery::keep`]).
pub(crate) fn keep_recovery(
    dir: &Path,
    stem: &str,
    text: &str,
    format: Format,
    origin: Option<&Origin>,
    held: Option<&reprisefs::recovery::Claim>,
) -> std::io::Result<reprisefs::recovery::Claim> {
    let lines: Vec<&str> = text.split('\n').collect();
    let bytes = recovery_bytes(&lines, format)?;
    let origin = origin.map(Origin::to_bytes);
    let pid = std::process::id();
    reprisefs::recovery::keep(dir, pid, stem, "txt", &bytes, origin.as_deref(), held)
}

/// `lines` in `format`, or in UTF-8 for a code page: UTF-8 holds whatever was typed, and nothing
/// in the file would say which code page it is in.
fn recovery_bytes(lines: &[impl AsRef<str>], format: Format) -> std::io::Result<Vec<u8>> {
    let format = match format.encoding.code_page() {
        Some(_) => format.utf8(),
        None => format,
    };
    encode(lines, format).ok_or_else(|| unheld(format))
}

/// Writes `lines` to `recovery-<pid>-<stem>.txt` in `dir`, as an ended Notepad left them.
#[cfg(test)]
pub(crate) fn write_recovery(
    dir: &Path,
    pid: u32,
    stem: &str,
    lines: &[impl AsRef<str>],
    format: Format,
) -> std::io::Result<PathBuf> {
    let bytes = recovery_bytes(lines, format)?;
    reprisefs::recovery::write(dir, pid, stem, "txt", &bytes)
}

/// The recovery files in `dir`, by name.
#[cfg(test)]
pub(crate) fn recovered_in(dir: &Path) -> Vec<PathBuf> {
    reprisefs::recovery::found(dir, "txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(bytes: &[u8]) -> Result<(String, Format), Undecodable> {
        decode(bytes, None)
    }

    #[test]
    fn decode_reads_each_bom_and_leaves_it_out_of_the_text() {
        let utf8 = Format {
            bom: true,
            ..Format::default()
        };
        assert_eq!(auto(b"\xEF\xBB\xBFhi").unwrap(), ("hi".into(), utf8));
        let le = Format {
            encoding: Encoding::Utf16Le,
            bom: true,
            line_end: LineEnd::Crlf,
        };
        assert_eq!(auto(b"\xFF\xFEh\0\r\0\n\0").unwrap(), ("h\r\n".into(), le));
        let be = Format {
            encoding: Encoding::Utf16Be,
            ..le
        };
        assert_eq!(auto(b"\xFE\xFF\0h\0\r\0\n").unwrap(), ("h\r\n".into(), be));
        assert_eq!(auto(b"a\rb").unwrap().1.line_end, LineEnd::Cr);
    }

    #[test]
    fn decode_refuses_a_lone_surrogate_and_an_odd_byte() {
        let lone = auto(b"\xFF\xFEa\0\x00\xD8").unwrap_err();
        assert_eq!(
            (lone.encoding, lone.lossy.as_str()),
            (Encoding::Utf16Le, "a\u{fffd}")
        );
        let odd = auto(b"\xFE\xFF\0a\0").unwrap_err();
        assert_eq!(odd.lossy, "a\u{fffd}");
        let bad = auto(b"\xEF\xBB\xBFcaf\xe9").unwrap_err();
        assert_eq!(
            (bad.encoding, bad.lossy.as_str()),
            (Encoding::Utf8, "caf\u{fffd}")
        );
    }

    #[test]
    fn without_a_bom_valid_utf8_reads_as_utf8_and_anything_else_as_cp1252() {
        let (text, format) = auto("caf\u{e9}".as_bytes()).unwrap();
        assert_eq!((text.as_str(), format), ("caf\u{e9}", Format::default()));
        let (text, format) = auto(b"caf\xe9 \x80\x93\r\n").unwrap();
        assert_eq!(text, "caf\u{e9} \u{20AC}\u{201C}\r\n");
        let cp1252 = Format {
            encoding: Encoding::Cp1252,
            bom: false,
            line_end: LineEnd::Crlf,
        };
        assert_eq!(format, cp1252);
    }

    #[test]
    fn without_a_bom_text_whose_high_bytes_are_mostly_00_reads_as_utf16() {
        let text = "Gr\u{fc}\u{df}e, caf\u{e9} \u{2013} na\u{ef}ve \u{bd} \u{20ac}\nline two\n";
        let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for (bytes, encoding) in [(le, Encoding::Utf16Le), (be, Encoding::Utf16Be)] {
            let (read, format) = auto(&bytes).unwrap();
            assert_eq!((read.as_str(), format.encoding), (text, encoding));
            assert!(format.bom, "a UTF-16 save writes a BOM");
        }
        let lone = b"a\0b\0c\0\x01\xD8";
        let (read, format) = auto(lone).unwrap();
        assert_eq!(
            (read.chars().count(), format.encoding),
            (lone.len(), Encoding::Cp1252),
            "a guess that doesn't decode falls back"
        );
        assert_eq!(auto(b"a\0").unwrap().1.encoding, Encoding::Utf8);
        let some_nuls = b"ab\0dabcd";
        assert_eq!(auto(some_nuls).unwrap().1.encoding, Encoding::Utf8);
        let table: Vec<u8> = (1..=40u16)
            .chain([0xFF])
            .flat_map(u16::to_le_bytes)
            .collect();
        let (read, format) = auto(&table).unwrap();
        assert_eq!(
            (read.chars().count(), format.encoding),
            (table.len(), Encoding::Cp1252),
            "small 16-bit values are binary, not text"
        );
    }

    #[test]
    fn decode_reads_the_encoding_picked_over_the_one_detected() {
        let (text, format) = decode("caf\u{e9}".as_bytes(), Some(Encoding::Cp1252)).unwrap();
        assert_eq!(
            (text.as_str(), format.encoding),
            ("caf\u{c3}\u{a9}", Encoding::Cp1252)
        );
        let (text, format) = decode(b"h\0i\0", Some(Encoding::Utf16Le)).unwrap();
        assert_eq!(
            (text.as_str(), format.bom),
            ("hi", true),
            "UTF-16 saves a BOM"
        );
        let (text, format) = decode(b"\xEF\xBB\xBFhi", Some(Encoding::Utf8)).unwrap();
        assert_eq!((text.as_str(), format.bom), ("hi", true));
        let bad = decode(b"caf\xe9", Some(Encoding::Utf8)).unwrap_err();
        assert_eq!(bad.lossy, "caf\u{fffd}");
    }

    #[test]
    fn an_origin_reads_back_as_it_was_written_and_a_damaged_one_not_at_all() {
        let file = Seen {
            mtime: -1,
            mtime_nsec: 5,
            len: 7,
            ino: u64::MAX,
        };
        let hashed = Some(u64::MAX);
        let stamps = [None, Some(None), Some(hashed)].map(|s| s.map(|bytes| Stamp { file, bytes }));
        for (row, stamp) in (0..ENCODINGS.len()).flat_map(|r| stamps.map(|s| (r, s))) {
            for line_end in [LineEnd::Lf, LineEnd::Crlf, LineEnd::Cr] {
                let format = Format {
                    line_end,
                    ..Format::default()
                };
                let origin = Origin {
                    path: "/a folder/line\nbreak 1".into(),
                    stamp,
                    format: format.with_encoding_row(row),
                };
                let read = Origin::from_bytes(&origin.to_bytes()).expect("reads back");
                assert_eq!((&read.path, read.format), (&origin.path, origin.format));
                let seen = |o: &Origin| o.stamp.map(|s| (s.file, s.bytes));
                assert_eq!(seen(&read), seen(&origin));
            }
        }
        for bad in [
            "",
            "utf-8 lf",
            "utf-8 lf\nnotes.txt",
            "x lf\n/a",
            "utf-8 lf 1 2\n/a",
        ] {
            assert!(Origin::from_bytes(bad.as_bytes()).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn every_byte_reads_in_a_code_page_and_writes_back_as_itself() {
        let bytes: Vec<u8> = (0..=255).collect();
        for page in [Encoding::Cp1252, Encoding::Cp1250, Encoding::Iso8859_2] {
            let (text, format) = decode(&bytes, Some(page)).unwrap();
            assert_eq!(text.chars().count(), 256);
            let lf = Format {
                line_end: LineEnd::Lf,
                ..format
            };
            assert!(lf.holds(&[&text]), "{page:?}");
            let lines: Vec<&str> = text.split('\n').collect();
            assert_eq!(encode(&lines, lf).as_deref(), Some(bytes.as_slice()));
        }
    }

    #[test]
    fn the_central_european_pages_read_their_letters_and_hold_no_others() {
        let text = "\u{e1}rv\u{ed}zt\u{171}r\u{151} \u{141}\u{f3}d\u{17a} \u{17d}i\u{17e}ka";
        let cp1250 = b"\xe1rv\xedzt\xfbr\xf5 \xa3\xf3d\x9f \x8ei\x9eka";
        let iso = b"\xe1rv\xedzt\xfbr\xf5 \xa3\xf3d\xbc \xaei\xbeka";
        for (page, bytes) in [(Encoding::Cp1250, cp1250), (Encoding::Iso8859_2, iso)] {
            let (read, format) = decode(bytes, Some(page)).unwrap();
            assert_eq!((read.as_str(), format.encoding), (text, page));
            assert_eq!(encode(&[text], format).as_deref(), Some(bytes.as_slice()));
            assert!(!format.holds(&["\u{f5}"]), "{page:?}");
        }
    }

    #[test]
    fn the_systems_language_picks_the_code_page() {
        for locale in [
            "hu_HU.UTF-8",
            "pl",
            "cs_CZ",
            "sr_RS@latin",
            "ro_RO.UTF-8@euro",
        ] {
            assert_eq!(Encoding::of_locale(locale), Encoding::Cp1250, "{locale}");
        }
        for locale in [
            "",
            "C.UTF-8",
            "en_US.UTF-8",
            "de_DE",
            "sr_RS.UTF-8",
            "ru_RU",
        ] {
            assert_eq!(Encoding::of_locale(locale), Encoding::Cp1252, "{locale}");
        }
    }

    #[test]
    fn cp1252_refuses_a_character_it_cannot_hold() {
        let cp1252 = Format::default().with_encoding_row(4);
        assert_eq!(cp1252.encoding, Encoding::Cp1252);
        assert!(cp1252.holds(&["caf\u{e9} \u{20AC}"]));
        assert_eq!(encode(&["\u{20AC}"], cp1252), Some(vec![0x80]));
        for c in ["\u{151}", "\u{80}", "\u{1F600}"] {
            assert!(!cp1252.holds(&["a", c]), "{c:?}");
            assert_eq!(encode(&["a", c], cp1252), None, "{c:?}");
        }
        assert!(Format::default().holds(&["\u{151}"]));
    }

    #[test]
    fn encode_writes_the_bom_and_each_line_end() {
        let lines = ["a", "b"];
        let cr = Format {
            line_end: LineEnd::Cr,
            ..Format::default()
        };
        let bytes = |f: Format| encode(&lines, f).expect("holds");
        assert_eq!(bytes(cr), b"a\rb");
        assert_eq!(bytes(cr.with_encoding_row(1)), b"\xEF\xBB\xBFa\rb");
        assert_eq!(bytes(cr.with_encoding_row(2)), b"\xFF\xFEa\0\r\0b\0");
        let crlf = Format {
            line_end: LineEnd::Crlf,
            ..Format::default()
        };
        assert_eq!(bytes(crlf.with_encoding_row(3)), b"\xFE\xFF\0a\0\r\0\n\0b");
        assert_eq!(bytes(crlf.with_encoding_row(4)), b"a\r\nb");
        for row in 0..ENCODINGS.len() {
            assert_eq!(Format::default().with_encoding_row(row).encoding_row(), row);
        }
    }

    #[test]
    fn a_document_in_a_code_page_is_kept_for_recovery_in_utf8() {
        let tmp = tempfile::tempdir().expect("tempdir");
        for encoding in [Encoding::Cp1252, Encoding::Cp1250, Encoding::Iso8859_2] {
            let format = Format {
                encoding,
                ..Format::default()
            };
            let text = "\u{151}\u{65e5}";
            let kept = keep_recovery(tmp.path(), "a", text, format, None, None).expect("write");
            assert_eq!(std::fs::read(kept.path()).expect("read"), text.as_bytes());
        }
    }
}
