//! The picture a drag out of a web page hands over beside its link. All of it is a stranger's: the
//! bytes, never the type or name offered, say what kind of picture it is, and anything else stays
//! the link it came with.

use crate::dropdata::{self, Dropped, MOZ_URL};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The most bytes of a picture a drop reads.
pub const MAX_BYTES: usize = 128 << 20;

/// Chromium's: the file as the page sent it, named by the type's `name` parameter.
const NAMED: &str = "application/octet-stream;name=\"";

/// Chromium's on X11, which keeps the name on its own window. Read only beside [`DIRECT_SAVE`], as
/// any program may offer it.
const UNNAMED: &str = "application/octet-stream";
const DIRECT_SAVE: &str = "XdndDirectSave0";

/// Firefox's: the picture it shows, written again in the type asked for, so the lossless one leads.
const WRITTEN: [&str; 3] = ["image/png", "image/jpeg", "image/gif"];

/// Extensions a picture's name is read without: its data gives it one of its own.
const EXTENSIONS: [&str; 12] =
    ["png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "avif", "svg", "bmp", "tif", "tiff"];

/// None when there is no picture, or no web link comes with it.
pub fn mime<S: AsRef<str>>(offered: &[S]) -> Option<&str> {
    let types = offered.iter().map(S::as_ref);
    if !types.clone().any(|m| m == MOZ_URL) {
        return None;
    }
    let saves = types.clone().any(|m| m == DIRECT_SAVE);
    (types.clone().find(|m| m.starts_with(NAMED) || saves && *m == UNNAMED))
        .or_else(|| (WRITTEN.iter()).find_map(|w| types.clone().find(|m| m == w)))
}

/// The picture under the name the browser or the link's address gives it. None when the link in
/// `items` names a local file, which is the drop: the browser may have written its picture anew.
pub fn dropped(mime: &str, bytes: Arc<[u8]>, items: &[Dropped]) -> Option<Dropped> {
    if !dropdata::web_only(items) {
        return None;
    }
    let ext = kind(&bytes)?;
    let link = items.iter().find_map(|d| match d {
        Dropped::Url { url, title } => Some((url.as_str(), title.as_deref())),
        _ => None,
    });
    let name = file_name(offered_name(mime), link, ext);
    Some(Dropped::Picture { name, bytes })
}

/// As `name`, numbered past a taken one. A failed write leaves nothing.
pub fn save(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    crate::ops::write_numbered(&dir.join(name), |f| f.write_all(bytes))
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

/// The extension of the picture that the first bytes say `bytes` are.
fn kind(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => "png",
        [0xFF, 0xD8, 0xFF, ..] => "jpg",
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        [_, _, _, _, b'f', b't', b'y', b'p', b'a', b'v', b'i', b'f' | b's', ..] => "avif",
        // Four reserved bytes after the size, which no text holds.
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => "bmp",
        _ => return None,
    })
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
        Dropped::Url { url: url.into(), title: title.map(str::to_string) }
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
        for (offered, read, what) in [
            (&[MOZ_URL, "text/html", named][..], Some(named), "a named file"),
            (
                &["image/gif", "image/jpeg", "image/png", MOZ_URL],
                Some("image/png"),
                "PNG before others",
            ),
            (&["image/gif", MOZ_URL, "image/jpeg"], Some("image/jpeg"), "JPEG before GIF"),
            (&[MOZ_URL, "application/octet-stream"], None, "a file without a name"),
            (
                &[MOZ_URL, "XdndDirectSave0", "application/octet-stream", "text/html"],
                Some("application/octet-stream"),
                "Chromium 159 on X11",
            ),
            (&[MOZ_URL, "text/html"], None, "a link"),
            (&["image/png"], None, "no browser's drag"),
        ] {
            assert_eq!(mime(offered), read, "{what}");
        }
        for written in WRITTEN {
            assert_eq!(mime(&[MOZ_URL, written]), Some(written), "one type alone");
        }
    }

    #[test]
    fn the_data_names_the_kind_and_never_the_type_or_name_offered() {
        let named = |n: &str| format!("application/octet-stream;name=\"{n}\"");
        assert_eq!(name(&named("cat.jpg"), &[], &png()), "cat.png");
        assert_eq!(name(&named("cat.JPEG"), &[], &jpeg()), "cat.JPEG");
        assert_eq!(name(&named("run.desktop"), &[], GIF), "run.desktop.gif");
        assert_eq!(name(&named("cat.png"), &[], WEBP), "cat.webp");
        assert_eq!(name(&named("cat.png"), &[], AVIF), "cat.avif");
        let bmp = encoded(image::ImageFormat::Bmp);
        assert_eq!(name(&named("cat.bmp"), &[], &bmp), "cat.bmp");
        for bytes in [
            &b"#!/bin/sh\nrm -r ~\n"[..],
            b"[Desktop Entry]\nExec=x\n",
            b"<svg onload='x()'/>",
            b"\x7fELF",
            b"BM=1\nrm -r ~\n",
            b"",
        ] {
            assert_eq!(dropped(&named("cat.png"), bytes.into(), &[]), None);
        }
    }

    #[test]
    fn a_name_loses_what_a_stranger_could_hide_in_it() {
        let named = |n: &str| name(&format!("application/octet-stream;name=\"{n}\""), &[], &png());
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
        assert_eq!(named(&[link("https://example.org", None)]), "example.org.png");
        assert_eq!(named(&[]), "Picture.png");
    }

    #[test]
    fn a_link_to_a_local_file_stays_the_file() {
        let file = Dropped::File("/home/u/cat.gif".into());
        assert_eq!(dropped("image/png", png().into(), &[file]), None);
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
