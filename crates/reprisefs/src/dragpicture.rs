//! The picture a drag out of a web page hands over beside its link: the offered type that holds
//! it, whether its bytes are a whole picture, and the file it is kept in. All of it is a
//! stranger's: the bytes, never the type or name offered, say what kind of picture it is, and
//! anything else stays the link it came with.

use crate::dropdata::{self, Dropped, MOZ_URL};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The most bytes of a picture a drop reads.
pub const MAX_BYTES: usize = 128 << 20;

/// Chromium's: the file as the page sent it, named by the type's `name` parameter.
const NAMED: &str = "application/octet-stream;name=\"";

/// Firefox's: the picture it shows, written again in the type asked for, so the lossless one leads.
const WRITTEN: [&str; 3] = ["image/png", "image/jpeg", "image/gif"];

/// Extensions a picture's name is read without: its data gives it one of its own.
const EXTENSIONS: [&str; 12] = [
    "png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "avif", "svg", "bmp", "tif", "tiff",
];

/// The type to read the picture of a drag offering `offered` as, None when it holds none or no
/// web link comes with it.
pub fn mime<S: AsRef<str>>(offered: &[S]) -> Option<&str> {
    let types = offered.iter().map(S::as_ref);
    if !types.clone().any(|m| m == MOZ_URL) {
        return None;
    }
    (types.clone().find(|m| m.starts_with(NAMED)))
        .or_else(|| (WRITTEN.iter()).find_map(|w| types.clone().find(|m| m == w)))
}

/// What a drop of `bytes`, read as `mime` beside the link `items`, brings: the picture under the
/// name the browser or the link's address gives it. None when they are no whole picture, or the
/// link names a local file, which is the drop itself: the browser may have written the picture anew.
pub fn dropped(mime: &str, bytes: Arc<[u8]>, items: &[Dropped]) -> Option<Dropped> {
    if !dropdata::web_only(items) {
        return None;
    }
    let ext = whole(&bytes)?;
    let link = items.iter().find_map(|d| match d {
        Dropped::Url { url, title } => Some((url.as_str(), title.as_deref())),
        _ => None,
    });
    let name = file_name(offered_name(mime), link, ext);
    Some(Dropped::Picture { name, bytes })
}

/// Writes `bytes` into `dir` as a new file `name`, numbered past a taken one: to a temp file
/// beside it first, which is gone again when the write fails.
pub fn save(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let path = dir.join(name);
    let (mut file, tmp) = crate::ops::create_temp_beside(&path, None)?;
    (file.write_all(bytes))
        .and_then(|()| file.sync_all())
        .and_then(|()| crate::ops::rename_numbered(&tmp, &path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// The `name` parameter of [`NAMED`], whose quotes and backslashes are escaped by a backslash.
fn offered_name(mime: &str) -> Option<String> {
    let mut chars = mime.strip_prefix(NAMED)?.chars();
    let mut name = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(name),
            '\\' => name.push(chars.next()?),
            c => name.push(c),
        }
    }
}

fn file_name(offered: Option<String>, link: Option<(&str, Option<&str>)>, ext: &str) -> String {
    let named = offered.or_else(|| link.and_then(|(url, _)| address_name(url)));
    let raw = match (named, link) {
        (Some(name), _) => name,
        (None, Some((url, title))) => dropdata::link_name(url, title),
        (None, None) => String::new(),
    };
    let (stem, given) = split_extension(&raw);
    let ext = match (ext, given) {
        ("jpg", Some(g)) if ["jpeg", "jpe", "jfif"].contains(&&*g.to_ascii_lowercase()) => g,
        (ext, Some(g)) if g.eq_ignore_ascii_case(ext) => g,
        _ => ext,
    };
    let stem = dropdata::clean_name(stem);
    let stem = if stem.is_empty() { "Picture" } else { &stem };
    format!("{stem}.{ext}")
}

/// `name` without its picture extension, and that extension.
fn split_extension(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if EXTENSIONS.contains(&&*ext.to_ascii_lowercase()) => (stem, Some(ext)),
        _ => (name, None),
    }
}

/// The file `url` names, when it is a picture's: a linked picture comes with its page's address.
fn address_name(url: &str) -> Option<String> {
    let path = url.split_once("://")?.1.split(['?', '#']).next()?;
    let last = path.split_once('/')?.1.rsplit('/').next()?;
    let name = String::from_utf8_lossy(&crate::trash::percent_decode(last)).into_owned();
    split_extension(&name).1.is_some().then_some(name)
}

/// The extension of the picture in `bytes`, None when they are none, or its end is missing: the
/// browser went in the middle.
fn whole(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_ends(bytes).then_some("png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return jpeg_ends(bytes).then_some("jpg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return (bytes.iter().rfind(|&&b| b != 0) == Some(&0x3B)).then_some("gif");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        let size = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
        return (size as usize <= bytes.len() - 8).then_some("webp");
    }
    if bytes.get(4..8) == Some(b"ftyp") && matches!(bytes.get(8..12), Some(b"avif" | b"avis")) {
        return boxes_end(bytes).then_some("avif");
    }
    None
}

fn big_u32(bytes: &[u8], at: usize) -> Option<usize> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(word.try_into().ok()?) as usize)
}

/// Whether PNG `bytes` hold every chunk up to and with the last, `IEND`.
fn png_ends(bytes: &[u8]) -> bool {
    let mut at = 8;
    while let Some(len) = big_u32(bytes, at) {
        let end = at + 12 + len;
        if end > bytes.len() {
            return false;
        }
        if &bytes[at + 4..at + 8] == b"IEND" {
            return true;
        }
        at = end;
    }
    false
}

/// Whether JPEG `bytes` hold their end marker behind the first scan. One before it is a
/// thumbnail's; a scan's own data never spells one.
fn jpeg_ends(bytes: &[u8]) -> bool {
    let mut at = 2;
    loop {
        let Some(&[0xFF, marker, high, low]) = bytes.get(at..at + 4) else {
            return false;
        };
        if marker == 0xFF {
            at += 1;
            continue;
        }
        at += 2 + usize::from(u16::from_be_bytes([high, low]));
        if marker == 0xDA {
            break;
        }
    }
    (bytes.get(at..)).is_some_and(|scan| scan.array_windows().any(|w| *w == [0xFF, 0xD9]))
}

/// Whether every box of `bytes` ends inside them; one of size 0 runs to the end.
fn boxes_end(bytes: &[u8]) -> bool {
    let mut at = 0;
    while at < bytes.len() {
        let size = match big_u32(bytes, at) {
            Some(0) => return true,
            Some(1) => big_u32(bytes, at + 8)
                .filter(|&high| high == 0)
                .and_then(|_| big_u32(bytes, at + 12)),
            size => size,
        };
        match size {
            Some(size) if size >= 8 && size <= bytes.len() - at => at += size,
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        encoded(image::ImageFormat::Png)
    }

    fn jpeg() -> Vec<u8> {
        encoded(image::ImageFormat::Jpeg)
    }

    fn encoded(format: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        let shown = image::RgbImage::from_fn(40, 30, |x, y| image::Rgb([x as u8 * 6, y as u8, 9]));
        shown.write_to(&mut out, format).expect("encode");
        out.into_inner()
    }

    const GIF: &[u8] = b"GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    const WEBP: &[u8] = b"RIFF\x10\0\0\0WEBPVP8L\x04\0\0\0data";
    const AVIF: &[u8] = b"\0\0\0\x10ftypavif\0\0\0\0\0\0\0\x0cmdatdata";

    fn link(url: &str, title: Option<&str>) -> Dropped {
        Dropped::Url {
            url: url.into(),
            title: title.map(str::to_string),
        }
    }

    /// The name of a picture with `ext` data dropped as `mime` beside `items`.
    fn name(mime: &str, items: &[Dropped], data: &[u8]) -> String {
        match dropped(mime, data.into(), items) {
            Some(Dropped::Picture { name, .. }) => name,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_picture_is_read_only_beside_a_link_and_as_the_file_the_page_sent_first() {
        let named = "application/octet-stream;name=\"cat.webp\"";
        assert_eq!(mime(&[MOZ_URL, "text/html", named]), Some(named));
        assert_eq!(
            mime(&["image/gif", "image/jpeg", "image/png", MOZ_URL]),
            Some("image/png")
        );
        assert_eq!(mime(&[MOZ_URL, "application/octet-stream"]), None);
        assert_eq!(mime(&[MOZ_URL, "text/html"]), None, "a link");
        assert_eq!(mime(&["image/png"]), None, "no browser's drag");
    }

    #[test]
    fn the_data_names_the_kind_and_never_the_type_or_name_offered() {
        let named = |n: &str| format!("application/octet-stream;name=\"{n}\"");
        assert_eq!(name(&named("cat.jpg"), &[], &png()), "cat.png");
        assert_eq!(name(&named("cat.JPEG"), &[], &jpeg()), "cat.JPEG");
        assert_eq!(name(&named("run.desktop"), &[], GIF), "run.desktop.gif");
        for bytes in [
            &b"#!/bin/sh\nrm -r ~\n"[..],
            b"[Desktop Entry]\nExec=x\n",
            b"<svg onload='x()'/>",
            b"\x7fELF",
            b"",
        ] {
            assert_eq!(dropped(&named("cat.png"), bytes.into(), &[]), None);
        }
    }

    #[test]
    fn a_name_loses_what_a_stranger_could_hide_in_it() {
        let named = |n: &str| {
            name(
                &format!("application/octet-stream;name=\"{n}\""),
                &[],
                &png(),
            )
        };
        assert_eq!(named("../../.ssh/key.png"), "sshkey.png");
        assert_eq!(named(".hidden.png"), "hidden.png");
        assert_eq!(named("--help.png"), "help.png");
        assert_eq!(named("a\\\"b\\\\c.png"), "a\"b\\c.png");
        assert_eq!(named("a\nb\u{202E}gnp.png"), "abgnp.png");
        assert_eq!(named(".png"), "Picture.png");
        assert_eq!(named("/"), "Picture.png");
        assert!(named(&"\u{e9}".repeat(400)).len() <= dropdata::LINK_NAME_MAX + 4);
    }

    #[test]
    fn a_picture_without_a_name_takes_its_addresss_else_the_pages() {
        let named = |items: &[Dropped]| name("image/png", items, &png());
        let cat = "https://img.example.org/a/my%20cat.jpg?w=300#x";
        assert_eq!(named(&[link(cat, Some("A cat"))]), "my cat.png");
        let up = "https://example.org/..%2f..%2f.bashrc.png";
        assert_eq!(named(&[link(up, None)]), "bashrc.png");
        let page = link("https://example.org/gallery", Some("The gallery"));
        assert_eq!(named(&[page]), "The gallery.png");
        assert_eq!(
            named(&[link("https://example.org", None)]),
            "example.org.png"
        );
        assert_eq!(named(&[]), "Picture.png");
    }

    #[test]
    fn a_picture_written_in_one_type_alone_is_read_as_it() {
        for written in WRITTEN {
            assert_eq!(mime(&[MOZ_URL, written]), Some(written));
        }
        assert_eq!(
            mime(&["image/gif", MOZ_URL, "image/jpeg"]),
            Some("image/jpeg")
        );
    }

    #[test]
    fn a_link_to_a_local_file_stays_the_file() {
        let file = Dropped::File("/home/u/cat.gif".into());
        assert_eq!(dropped("image/png", png().into(), &[file]), None);
    }

    #[test]
    fn a_picture_cut_short_is_none() {
        let files = [
            (png(), "png"),
            (jpeg(), "jpg"),
            (GIF.to_vec(), "gif"),
            (WEBP.to_vec(), "webp"),
            (AVIF.to_vec(), "avif"),
        ];
        for (file, ext) in files {
            assert_eq!(whole(&file), Some(ext));
            for cut in [1, file.len() / 2] {
                assert_eq!(whole(&file[..file.len() - cut]), None, "{ext} less {cut}");
            }
        }
    }

    #[test]
    fn a_saved_picture_replaces_nothing_and_a_failed_one_leaves_nothing() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("cat.png"), "mine").expect("write");
        let made = save(dir.path(), "cat.png", b"new").expect("save");
        assert_ne!(made, dir.path().join("cat.png"));
        assert_eq!(std::fs::read(&made).expect("read"), b"new");
        assert_eq!(std::fs::read(dir.path().join("cat.png")).unwrap(), b"mine");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        assert!(save(&dir.path().join("gone"), "cat.png", b"new").is_err());
    }
}
