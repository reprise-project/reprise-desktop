//! What a `Notify` call carries beyond its summary: action pairs, honoured hints, body markup
//! reduced to plain text and the `image-data` icon. Pure, so the D-Bus handler only glues these
//! together.

use crate::raster::Canvas;
use repriseaudio::sounds::Sound;
use reprisebus::notify::ART_HINT;
use reprisefs::apps::AppId;
use reprisefs::names::{invisible, shown_line};
use reprisekit::icon::IconSource;
use reprisekit::trayart::TrayArt;
use serde::de::{self, Deserialize, Deserializer, IgnoredAny, SeqAccess, Visitor};
use std::collections::HashMap;
use std::path::Path;
use zbus::{Signature, Type};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// Action pairs kept per notification and the label length shown; keys are sent back as given, so a
/// longer one is dropped rather than cut.
pub const MAX_ACTIONS: usize = 16;
pub const ACTION_LABEL_CHARS: usize = 63;
const ACTION_KEY_BYTES: usize = 255;

/// The longest `sound-name` and `sound-file` kept; a longer one is dropped, as no theme sound or
/// path that long can play.
const SOUND_NAME_BYTES: usize = 255;
const SOUND_FILE_BYTES: usize = 4096;

pub const DEFAULT_ACTION: &str = "default";

pub const INLINE_REPLY: &str = "inline-reply";

/// What a balloon plays when its sender names no sound.
pub const DEFAULT_SOUND: &str = repriseaudio::sounds::Event::Notification.names()[0];

pub fn actions(raw: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for [key, label] in raw.as_chunks::<2>().0 {
        if key.is_empty() || key.len() > ACTION_KEY_BYTES || out.iter().any(|(k, _)| k == key) {
            continue;
        }
        out.push((key.clone(), shown_line(label, ACTION_LABEL_CHARS)));
        if out.len() == MAX_ACTIONS {
            break;
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub enum Hint<'a> {
    Str(String),
    Bool(bool),
    Int(i64),
    Image(ImageData<'a>),
    Other,
}

#[derive(Debug, PartialEq)]
pub struct ImageData<'a> {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub alpha: bool,
    pub bits: i32,
    pub channels: i32,
    pub data: &'a [u8],
}

impl Type for Hint<'_> {
    const SIGNATURE: &'static Signature = &Signature::Variant;
}

impl<'de> Deserialize<'de> for Hint<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(HintVisitor)
    }
}

struct HintVisitor;

impl<'de> Visitor<'de> for HintVisitor {
    type Value = Hint<'de>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a notification hint variant")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Hint<'de>, A::Error> {
        let sig: Signature = seq
            .next_element()?
            .ok_or_else(|| de::Error::invalid_length(0, &self))?;
        let missing = || de::Error::invalid_length(1, &HintVisitor);
        Ok(match sig {
            Signature::Str => Hint::Str(seq.next_element()?.ok_or_else(missing)?),
            Signature::Bool => Hint::Bool(seq.next_element()?.ok_or_else(missing)?),
            Signature::U8 => Hint::Int(seq.next_element::<u8>()?.ok_or_else(missing)?.into()),
            Signature::I32 => Hint::Int(seq.next_element::<i32>()?.ok_or_else(missing)?.into()),
            Signature::U32 => Hint::Int(seq.next_element::<u32>()?.ok_or_else(missing)?.into()),
            s if s == *<(i32, i32, i32, bool, i32, i32, &[u8])>::SIGNATURE => {
                let (width, height, stride, alpha, bits, channels, data): (
                    i32,
                    i32,
                    i32,
                    bool,
                    i32,
                    i32,
                    &'de [u8],
                ) = seq.next_element()?.ok_or_else(missing)?;
                Hint::Image(ImageData {
                    width,
                    height,
                    stride,
                    alpha,
                    bits,
                    channels,
                    data,
                })
            }
            _ => {
                seq.next_element::<IgnoredAny>()?;
                Hint::Other
            }
        })
    }
}

/// Hints kept of a `Notify` call, and strings of its action list; the rest are skipped unread.
pub const MAX_HINTS: usize = 64;
const MAX_ACTION_STRINGS: usize = 4 * MAX_ACTIONS;

/// A `Notify` call's hints: the first [`MAX_HINTS`] whose key is at most 255 bytes.
pub struct HintMap<'a>(pub HashMap<String, Hint<'a>>);

impl Type for HintMap<'_> {
    const SIGNATURE: &'static Signature = <HashMap<&str, Hint<'_>>>::SIGNATURE;
}

impl<'de> Deserialize<'de> for HintMap<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = HintMap<'de>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("notification hints")
            }

            fn visit_map<A: de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<HintMap<'de>, A::Error> {
                let mut out = HashMap::new();
                while let Some(key) = map.next_key::<&str>()? {
                    if out.len() < MAX_HINTS && key.len() <= 255 {
                        out.insert(key.to_owned(), map.next_value::<Hint<'de>>()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(HintMap(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// A `Notify` call's action list: its first strings, enough for [`MAX_ACTIONS`] pairs twice over.
pub struct ActionList(pub Vec<String>);

impl Type for ActionList {
    const SIGNATURE: &'static Signature = <Vec<&str>>::SIGNATURE;
}

impl<'de> Deserialize<'de> for ActionList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ActionList;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("notification actions")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ActionList, A::Error> {
                let mut out = Vec::new();
                while let Some(s) = seq.next_element::<&str>()? {
                    if out.len() < MAX_ACTION_STRINGS {
                        out.push(s.to_owned());
                    }
                }
                Ok(ActionList(out))
            }
        }
        d.deserialize_seq(V)
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Hints<'a> {
    pub urgency: Urgency,
    pub transient: bool,
    pub resident: bool,
    pub image: Option<ImageData<'a>>,
    pub image_path: Option<String>,
    pub desktop_entry: Option<String>,
    pub reply_placeholder: Option<String>,
    pub reply_send: Option<String>,
    /// `sound-file` (an absolute path), else `sound-name`.
    pub sound: Option<Sound>,
    pub suppress_sound: bool,
    /// `action-icons`: each button action's key names an icon shown in place of its label.
    pub action_icons: bool,
    /// [`ART_HINT`]: the tray picture a Reprise program's balloon is about.
    pub art: Option<TrayArt>,
}

impl Hints<'_> {
    /// What the balloon plays: the hinted sound, else [`DEFAULT_SOUND`]; None under `suppress-sound`.
    pub fn balloon_sound(&self) -> Option<Sound> {
        (!self.suppress_sound)
            .then(|| (self.sound.clone()).unwrap_or_else(|| Sound::Name(DEFAULT_SOUND.into())))
    }
}

pub fn hints(mut raw: HashMap<String, Hint<'_>>) -> Hints<'_> {
    let mut take = |names: &[&str]| names.iter().find_map(|n| raw.remove(*n));
    let urgency = match take(&["urgency"]) {
        Some(Hint::Int(0)) => Urgency::Low,
        Some(Hint::Int(2)) => Urgency::Critical,
        _ => Urgency::Normal,
    };
    let flag = |h: Option<Hint>| matches!(h, Some(Hint::Bool(true)) | Some(Hint::Int(1)));
    let text = |h: Option<Hint>| match h {
        Some(Hint::Str(s)) if !s.is_empty() => Some(s),
        _ => None,
    };
    let transient = flag(take(&["transient"]));
    let resident = flag(take(&["resident"]));
    let image = match take(&["image-data", "image_data", "icon_data"]) {
        Some(Hint::Image(i)) => Some(i),
        _ => None,
    };
    let image_path = text(take(&["image-path", "image_path"]));
    let desktop_entry = text(take(&["desktop-entry"]));
    let reply_placeholder = text(take(&["x-kde-reply-placeholder-text"]));
    let reply_send = text(take(&["x-kde-reply-submit-button-text"]));
    let file = text(take(&["sound-file"]))
        .filter(|p| p.starts_with('/') && p.len() <= SOUND_FILE_BYTES)
        .map(|p| Sound::File(p.into()));
    let name = text(take(&["sound-name"]))
        .filter(|n| n.len() <= SOUND_NAME_BYTES)
        .map(Sound::Name);
    let suppress_sound = flag(take(&["suppress-sound"]));
    let action_icons = flag(take(&["action-icons"]));
    let art = text(take(&[ART_HINT])).and_then(|id| TrayArt::from_item(&id));
    Hints {
        urgency,
        transient,
        resident,
        image,
        image_path,
        desktop_entry,
        reply_placeholder,
        reply_send,
        sound: file.or(name),
        suppress_sound,
        action_icons,
        art,
    }
}

/// The keys of `actions` looked up as icons under `action-icons`: every button action but
/// `inline-reply`, and only theme icon names, never a path.
pub fn icon_keys(actions: &[(String, String)]) -> impl Iterator<Item = &str> {
    actions
        .iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| ![DEFAULT_ACTION, INLINE_REPLY].contains(k) && !k.contains('/'))
}

/// Notification pictures show at most 96 px a side and are scaled down to it. `image-data`'s
/// bytes are already in memory; its side is capped so each resample stays cheap.
const MAX_IMAGE_SIDE: i32 = 1024;
/// A picture file's side; its decoder's memory is bounded by [`MAX_PICTURE_ALLOC`].
const MAX_PICTURE_SIDE: u32 = 4096;
/// Bytes a picture file's decoder may allocate: 8-bit RGBA at [`MAX_PICTURE_SIDE`] square.
const MAX_PICTURE_ALLOC: u64 = MAX_PICTURE_SIDE as u64 * MAX_PICTURE_SIDE as u64 * 4;

/// The box a picture's `whole` is shrunk into: enough for a balloon's picture area at scale 2.
const WHOLE_W: u32 = 640;
const WHOLE_H: u32 = 320;
/// A picture no larger than this a side is an app's icon sent as a picture (a 48 px PNG from
/// /usr/share/pixmaps, say), so it gets no `whole` and stays the header icon.
const ICON_SIDE: u32 = 64;

/// A notification's picture: `sources` fitted into squares at each of [`super::NOTIFY_SIZES`]
/// for an icon slot, and `whole` with its own shape for a balloon's picture area.
#[derive(Debug, Default)]
pub struct Picture {
    pub sources: Vec<IconSource>,
    pub whole: Option<IconSource>,
}

impl From<Vec<IconSource>> for Picture {
    fn from(sources: Vec<IconSource>) -> Picture {
        Picture {
            sources,
            whole: None,
        }
    }
}

/// `image-data` decoded as a [`Picture`].
pub fn image_sources(img: &ImageData) -> Picture {
    if img.width > MAX_IMAGE_SIDE || img.height > MAX_IMAGE_SIDE {
        return Picture::default();
    }
    fitted(img)
}

/// [`image_sources`] for pixels of any side.
fn fitted(img: &ImageData) -> Picture {
    let ok = img.width >= 1
        && img.height >= 1
        && img.bits == 8
        && (img.channels == 3 || img.channels == 4)
        && (img.channels == 4) == img.alpha;
    if !ok {
        return Picture::default();
    }
    let (w, h, ch) = (
        img.width as usize,
        img.height as usize,
        img.channels as usize,
    );
    let stride = img.stride.max(0) as usize;
    if stride < w * ch || img.data.len() < stride * (h - 1) + w * ch {
        return Picture::default();
    }
    let pixel = |x: u32, y: u32| {
        let o = y as usize * stride + x as usize * ch;
        let p = &img.data[o..o + ch];
        let a = if ch == 4 { p[3] } else { 0xFF };
        reprisekit::icon::premultiply(u32::from_be_bytes([a, p[0], p[1], p[2]]))
    };
    picture_from(w as u32, h as u32, pixel)
}

/// A picture already drawn, `canvas`, as [`image_sources`] gives one.
pub fn canvas_sources(canvas: &Canvas) -> Picture {
    let (w, h) = (canvas.width, canvas.height);
    if w == 0 || h == 0 {
        return Picture::default();
    }
    picture_from(w, h, |x, y| canvas.pixels[(y * w + x) as usize])
}

/// The `w` x `h` premultiplied picture `pixel` reads as a [`Picture`], its `whole` only past
/// [`ICON_SIDE`] on a side.
fn picture_from(w: u32, h: u32, pixel: impl Fn(u32, u32) -> u32) -> Picture {
    Picture {
        sources: fitted_from(w, h, &pixel),
        whole: (w > ICON_SIDE || h > ICON_SIDE).then(|| whole_from(w, h, &pixel)),
    }
}

/// The picture `pixel` reads shrunk to fit inside [`WHOLE_W`] x [`WHOLE_H`] with its shape kept,
/// never enlarged.
fn whole_from(w: u32, h: u32, pixel: impl Fn(u32, u32) -> u32) -> IconSource {
    let (bw, bh) = (u64::from(WHOLE_W), u64::from(WHOLE_H));
    let (w64, h64) = (u64::from(w), u64::from(h));
    let (fw, fh) = if w <= WHOLE_W && h <= WHOLE_H {
        (w64, h64)
    } else if w64 * bh >= h64 * bw {
        (bw, (h64 * bw / w64).max(1))
    } else {
        ((w64 * bh / h64).max(1), bh)
    };
    Canvas::resample_box_from(w, h, fw as u32, fh as u32, pixel).into()
}

/// The `w` x `h` premultiplied picture `pixel` reads, at each of [`super::NOTIFY_SIZES`].
fn fitted_from(w: u32, h: u32, pixel: impl Fn(u32, u32) -> u32) -> Vec<IconSource> {
    super::NOTIFY_SIZES
        .iter()
        .map(|&px| {
            let side = px as u32;
            let fit = |n: u32| ((n as u64 * side as u64 / w.max(h) as u64) as u32).max(1);
            let (fw, fh) = (fit(w), fit(h));
            let img: Canvas = Canvas::resample_box_from(w, h, fw, fh, &pixel);
            let mut out = Canvas::new(side, side);
            let (ox, oy) = ((side - fw) / 2, (side - fh) / 2);
            for y in 0..fh {
                let to = ((oy + y) * side + ox) as usize;
                let from = (y * fw) as usize;
                out.pixels[to..to + fw as usize]
                    .copy_from_slice(&img.pixels[from..from + fw as usize]);
            }
            IconSource::from(out)
        })
        .collect()
}

/// Bytes read of a picture file.
const MAX_PICTURE_BYTES: u64 = 32 << 20;

/// A picture or icon file a notification names by path, read once: a PNG, JPEG or SVG's sources
/// as the icon loader draws it at each of [`super::NOTIFY_SIZES`] turned upright by its Exif
/// orientation, any other picture's (a WebP
/// cover say) as [`image_sources`] gives; a raster past [`ICON_SIDE`] has its `whole`. Only a regular file is
/// read, so a FIFO or device a sender names can't hold the caller.
pub fn picture_file_sources(path: &Path) -> Picture {
    let Ok(bytes) = reprisefs::ops::read_regular(path, MAX_PICTURE_BYTES) else {
        return Picture::default();
    };
    use reprisekit::icontheme::{MAX_ICON_BYTES, decode_bytes_at, is_icon_file};
    let mut icon: Vec<IconSource> = Vec::new();
    if is_icon_file(path) && bytes.len() as u64 <= MAX_ICON_BYTES {
        let turn = exif_orientation(&bytes);
        let sizes = super::NOTIFY_SIZES.map(|px| px as u32);
        icon = (decode_bytes_at(path, &bytes, &sizes, true).into_iter())
            .flatten()
            .map(|c| IconSource::from(reprisefs::pictures::oriented(c, turn)))
            .collect();
    }
    let Ok(img) = decode_picture(bytes) else {
        return icon.into();
    };
    let rgba = img.into_rgba8();
    let (w, h) = (rgba.width() as i32, rgba.height() as i32);
    let picture = fitted(&ImageData {
        width: w,
        height: h,
        stride: w * 4,
        alpha: true,
        bits: 8,
        channels: 4,
        data: rgba.as_raw(),
    });
    if icon.is_empty() {
        picture
    } else {
        Picture {
            sources: icon,
            whole: picture.whole,
        }
    }
}

/// The Exif orientation a PNG's or JPEG's `bytes` state, upright for anything else.
fn exif_orientation(bytes: &[u8]) -> image::metadata::Orientation {
    use image::{ImageDecoder as _, ImageFormat};
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_PICTURE_ALLOC);
    (image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format())
        .ok()
        .filter(|r| matches!(r.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)))
        .and_then(|mut r| {
            r.limits(limits);
            r.into_decoder().ok()
        })
        .and_then(|mut d| d.orientation().ok())
        .unwrap_or(image::metadata::Orientation::NoTransforms)
}

fn decode_picture(bytes: Vec<u8>) -> image::ImageResult<image::DynamicImage> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    crate::wallpaper::limited(reader, MAX_PICTURE_SIDE, Some(MAX_PICTURE_ALLOC))
}

/// A [`program_key`]'s limit, as long as a desktop id may be.
pub const KEY_CHARS: usize = 255;

/// What names the program sending a notification: the `desktop-entry` hint as sent when it is an
/// app id a desktop file can be named after ([`AppId::desktop_ids`]), else `app_name`.
pub fn program_key(hint: Option<&str>, app_name: &str) -> String {
    let named = |h: &&str| AppId::new(h).is_some_and(|a| !a.desktop_ids().is_empty());
    match hint.filter(named) {
        Some(h) => h.to_string(),
        None => app_name.to_string(),
    }
}

/// The first `max` chars of `markup` as text, its line breaks kept and every other control and
/// format character dropped. The work stops there, however long `markup` is.
pub fn plain_text(markup: &str, max: usize) -> String {
    let mut out = Shown {
        text: String::new(),
        room: max,
    };
    markup_text(markup, &mut out);
    out.text
}

/// Text that keeps at most `room` more chars.
struct Shown {
    text: String,
    room: usize,
}

impl Shown {
    fn push(&mut self, c: char) {
        if self.room > 0 && (c == '\n' || !(c.is_control() || invisible(c))) {
            self.text.push(c);
            self.room -= 1;
        }
    }

    fn push_str(&mut self, s: &str) {
        for c in s.chars() {
            if self.room == 0 {
                return;
            }
            self.push(c);
        }
    }
}

fn markup_text(markup: &str, out: &mut Shown) {
    let mut rest = markup;
    while out.room > 0
        && let Some(i) = rest.find(['<', '&'])
    {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with('<') {
            let Some(end) = rest.find('>') else {
                out.push_str(rest);
                return;
            };
            let tag = rest[1..end].trim();
            let name = tag
                .trim_start_matches('/')
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("");
            if name.eq_ignore_ascii_case("br") {
                out.push('\n');
            } else if name.eq_ignore_ascii_case("img") {
                markup_text(attribute(tag, "alt").unwrap_or_default(), out);
            }
            rest = &rest[end + 1..];
        } else {
            let (ch, used) = entity(rest).unwrap_or(('&', 1));
            out.push(ch);
            rest = &rest[used..];
        }
    }
    out.push_str(rest);
}

fn entity(s: &str) -> Option<(char, usize)> {
    // A byte search: the first 12 bytes may end inside a character.
    let end = s.bytes().take(12).position(|b| b == b';')?;
    let name = &s[1..end];
    let ch = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            char::from_u32(code)?
        }
    };
    Some((ch, end + 1))
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}="))? + name.len() + 1;
    let rest = &tag[at..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let body = &rest[1..];
    Some(&body[..body.find(quote)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;
    use zbus::wire::{LE, serialized::Context, to_bytes};

    /// A PNG of `w` x `h` with no image data: a decoder that reads past the header fails on it.
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        fn crc(bytes: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in bytes {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xEDB8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        }
        let mut chunk = b"IHDR".to_vec();
        chunk.extend(w.to_be_bytes());
        chunk.extend(h.to_be_bytes());
        chunk.extend([8, 6, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(13u32.to_be_bytes());
        png.extend(&chunk);
        png.extend(crc(&chunk).to_be_bytes());
        png
    }

    #[test]
    fn a_picture_file_past_the_side_cap_is_refused_from_its_header() {
        let got = decode_picture(png_header(4097, 4097));
        assert!(
            matches!(got, Err(image::ImageError::Limits(_))),
            "refused for its size: {got:?}"
        );
    }

    fn plain(markup: &str) -> String {
        plain_text(markup, usize::MAX)
    }

    #[test]
    fn markup_becomes_plain_text() {
        assert_eq!(plain("<b>Bold</b> and <i>it</i>"), "Bold and it");
        assert_eq!(
            plain("See <a href=\"https://x.org/?a=1&amp;b=2\">the site</a>"),
            "See the site"
        );
        assert_eq!(plain("a &lt; b &amp;&amp; c &gt; d"), "a < b && c > d");
        assert_eq!(plain("&quot;q&quot; &apos;&#65;&#x42;"), "\"q\" 'AB");
        assert_eq!(plain("one<br/>two<BR>three"), "one\ntwo\nthree");
        assert_eq!(plain("<img src=\"x.png\" alt=\"a cat\"/>!"), "a cat!");
        assert_eq!(plain("x < y"), "x < y");
        assert_eq!(plain("fish & chips &bogus;"), "fish & chips &bogus;");
        assert_eq!(
            plain("&\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"),
            "&\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"
        );
    }

    #[test]
    fn image_data_past_1024_a_side_is_refused() {
        let img = |w: i32| ImageData {
            width: w,
            height: 1,
            stride: w * 4,
            alpha: true,
            bits: 8,
            channels: 4,
            data: &[0; 4 * 1025],
        };
        assert_eq!(
            image_sources(&img(1024)).sources.len(),
            crate::tray::NOTIFY_SIZES.len()
        );
        assert!(image_sources(&img(1025)).sources.is_empty());
    }

    #[test]
    fn shown_text_drops_bidi_zero_width_and_control_characters() {
        let shown = actions(&["k".into(), "Op\u{202e}en\u{200b}\u{0}".into()]);
        assert_eq!(shown[0].1, "Open");
        assert_eq!(
            plain("a\u{202e}b&#x202E;c\nd\u{7}"),
            "abc\nd",
            "line breaks stay in a body"
        );
    }

    #[test]
    fn actions_pair_up_and_drop_what_cannot_come_back() {
        let raw: Vec<String> = [
            "default", "", "open", "Open", "open", "Again", "", "Blank", "odd",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            actions(&raw),
            vec![
                ("default".to_string(), String::new()),
                ("open".to_string(), "Open".to_string())
            ]
        );
        let many: Vec<String> = (0..100)
            .flat_map(|i| [format!("k{i}"), "L".into()])
            .collect();
        assert_eq!(actions(&many).len(), MAX_ACTIONS);
        let long = vec!["k".repeat(300), "Label".into()];
        assert!(actions(&long).is_empty());
    }

    fn round_trip(map: HashMap<&str, Variant<'_>>) -> Vec<u8> {
        let ctxt = Context::new(LE, 0);
        to_bytes(ctxt, &map).unwrap().to_vec()
    }

    #[test]
    fn a_notify_call_keeps_its_first_hints_and_action_strings() {
        let keys: Vec<String> = (0..MAX_HINTS + 40).map(|i| format!("x-{i}")).collect();
        let map: HashMap<&str, Variant> = keys
            .iter()
            .map(|k| (k.as_str(), Variant::from(true)))
            .collect();
        let bytes = round_trip(map);
        let data = zbus::wire::serialized::Data::new(&bytes[..], Context::new(LE, 0));
        let (kept, _): (HintMap, _) = data.deserialize().unwrap();
        assert_eq!(kept.0.len(), MAX_HINTS);

        let strings: Vec<String> = (0..200).map(|i| i.to_string()).collect();
        let bytes = to_bytes(Context::new(LE, 0), &strings).unwrap().to_vec();
        let data = zbus::wire::serialized::Data::new(&bytes[..], Context::new(LE, 0));
        let (list, _): (ActionList, _) = data.deserialize().unwrap();
        assert_eq!(list.0, strings[..4 * MAX_ACTIONS]);
    }

    fn rgba(w: i32, h: i32) -> ImageData<'static> {
        let data: &'static [u8] = vec![255u8; (w * h * 4) as usize].leak();
        ImageData {
            width: w,
            height: h,
            stride: w * 4,
            alpha: true,
            bits: 8,
            channels: 4,
            data,
        }
    }

    #[test]
    fn image_data_decodes_at_every_notification_size() {
        let srcs = image_sources(&rgba(40, 40)).sources;
        assert_eq!(
            srcs.iter().map(|s| s.width).collect::<Vec<_>>(),
            [16, 32, 48, 96]
        );
    }

    #[test]
    fn a_wide_image_keeps_its_aspect() {
        let s = &image_sources(&rgba(160, 90)).sources[3];
        assert_eq!((s.width, s.height), (96, 96), "square canvas");
        assert_eq!(s.pixels[0] >> 24, 0, "letterbox rows are clear");
        assert_eq!(
            s.pixels[48 * 96 + 48] >> 24,
            0xFF,
            "the picture fills the middle"
        );
    }

    #[test]
    fn a_picture_keeps_its_shape_whole_within_its_bound_and_is_never_enlarged() {
        let side = |img: &ImageData| {
            let w = image_sources(img).whole.expect("a whole picture");
            (w.width, w.height)
        };
        assert_eq!(
            side(&rgba(1024, 330)),
            (640, 206),
            "a wide shot fills the width"
        );
        assert_eq!(side(&rgba(300, 1000)), (96, 320), "a tall one the height");
        assert_eq!(
            side(&rgba(200, 120)),
            (200, 120),
            "a small one stays its size"
        );
        let canvas = Canvas::new(3360, 1080);
        let whole = canvas_sources(&canvas).whole.expect("a whole picture");
        assert_eq!((whole.width, whole.height), (640, 205));
        assert!(canvas_sources(&Canvas::new(0, 4)).whole.is_none());
    }

    #[test]
    fn an_icon_sized_image_has_no_whole_picture() {
        let small = image_sources(&rgba(48, 48));
        assert_eq!(small.sources.len(), crate::tray::NOTIFY_SIZES.len());
        assert!(small.whole.is_none(), "48x48 is an icon");
        assert!(image_sources(&rgba(64, 64)).whole.is_none(), "64x64 too");
        assert!(
            image_sources(&rgba(65, 20)).whole.is_some(),
            "65 wide is a picture"
        );
    }

    #[test]
    fn hints_read_urgency_flags_names_and_image_data() {
        let pixels: Vec<u8> = vec![255, 0, 0, 255, 0, 0, 255, 128];
        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("urgency", Variant::U8(2));
        map.insert("transient", Variant::Bool(true));
        map.insert("resident", Variant::Bool(false));
        map.insert("desktop-entry", Variant::from("org.example.Mail"));
        map.insert("image-path", Variant::from("/tmp/x.png"));
        map.insert(
            "image-data",
            Variant::from((2i32, 1i32, 8i32, true, 8i32, 4i32, pixels.clone())),
        );
        map.insert("action-icons", Variant::Bool(true));
        map.insert("x-other", Variant::from(vec![1u32, 2, 3]));
        let bytes = round_trip(map);
        let data = zbus::wire::serialized::Data::new(&bytes[..], Context::new(LE, 0));
        let (raw, _): (HashMap<String, Hint>, _) = data.deserialize().unwrap();
        assert_eq!(raw.get("x-other"), Some(&Hint::Other));
        let h = hints(raw);
        assert_eq!(h.urgency, Urgency::Critical);
        assert!(h.transient && !h.resident);
        assert!(h.action_icons, "action-icons is read");
        assert_eq!(h.desktop_entry.as_deref(), Some("org.example.Mail"));
        assert_eq!(h.image_path.as_deref(), Some("/tmp/x.png"));
        let img = h.image.expect("image-data");
        assert_eq!((img.width, img.height, img.channels), (2, 1, 4));
        assert_eq!(img.data, &pixels[..]);
        let src = image_sources(&img).sources;
        assert_eq!(
            src.iter().map(|s| s.width).collect::<Vec<_>>(),
            [16, 32, 48, 96]
        );
        assert_eq!(src[0].pixels[4 * 16], 0xFFFF_0000);
        assert_eq!(
            src[0].pixels[4 * 16 + 15],
            reprisekit::icon::premultiply(0x8000_00FF)
        );
    }

    #[test]
    fn icon_keys_skip_the_default_reply_and_path_keys() {
        let pair = |k: &str| (k.to_string(), String::new());
        let actions = [
            pair(DEFAULT_ACTION),
            pair("media-playback-start"),
            pair(INLINE_REPLY),
            pair("/etc/passwd"),
            pair("call-stop"),
        ];
        assert_eq!(
            icon_keys(&actions).collect::<Vec<_>>(),
            ["media-playback-start", "call-stop"]
        );
    }

    #[test]
    fn sound_hints_pick_a_file_over_a_name_and_suppress_silences_both() {
        let read = |map: HashMap<&str, Variant>| {
            let bytes = round_trip(map);
            let data = zbus::wire::serialized::Data::new(&bytes[..], Context::new(LE, 0));
            let (raw, _): (HashMap<String, Hint>, _) = data.deserialize().unwrap();
            let h = hints(raw);
            (h.sound.clone(), h.balloon_sound())
        };
        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("sound-name", Variant::from("bell"));
        map.insert("sound-file", Variant::from("/usr/share/sounds/x.oga"));
        let file = Sound::File("/usr/share/sounds/x.oga".into());
        assert_eq!(read(map), (Some(file.clone()), Some(file)));

        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("sound-name", Variant::from("bell"));
        map.insert("sound-file", Variant::from("relative.oga"));
        let bell = Sound::Name("bell".into());
        assert_eq!(read(map), (Some(bell.clone()), Some(bell)));

        let default = Sound::Name(DEFAULT_SOUND.into());
        assert_eq!(read(HashMap::new()), (None, Some(default)));

        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("sound-name", Variant::from("bell"));
        map.insert("suppress-sound", Variant::Bool(true));
        assert_eq!(read(map).1, None);
    }

    #[test]
    fn hints_drop_a_long_sound_name_or_file() {
        let read = |map: HashMap<&str, Variant>| {
            let bytes = round_trip(map);
            let data = zbus::wire::serialized::Data::new(&bytes[..], Context::new(LE, 0));
            let (raw, _): (HashMap<String, Hint>, _) = data.deserialize().unwrap();
            hints(raw).sound
        };
        let long_name = "b".repeat(300);
        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("sound-name", Variant::from(long_name.as_str()));
        assert_eq!(read(map), None, "a 300 byte sound name is dropped");

        let name = "b".repeat(255);
        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("sound-name", Variant::from(name.as_str()));
        assert_eq!(
            read(map),
            Some(Sound::Name(name)),
            "a 255 byte sound name is kept"
        );

        let long_file = format!("/{}", "f".repeat(4096));
        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("sound-file", Variant::from(long_file.as_str()));
        map.insert("sound-name", Variant::from("bell"));
        assert_eq!(
            read(map),
            Some(Sound::Name("bell".into())),
            "a sound file path over 4096 bytes is dropped"
        );
    }

    #[test]
    fn plain_text_stops_at_its_char_budget() {
        let shown = plain_text(&"\n".repeat(1 << 20), 256);
        assert_eq!(shown, "\n".repeat(256));
        assert!(
            shown.capacity() < 1024,
            "under 1 KiB kept, not {}",
            shown.capacity()
        );
        assert_eq!(plain_text("<b>abc</b>&amp;def", 4), "abc&");
        assert_eq!(plain_text("a<img alt=\"bcd\"/>e", 3), "abc");
    }

    #[test]
    fn older_hint_names_and_integer_flags_still_count() {
        let mut map: HashMap<&str, Variant> = HashMap::new();
        map.insert("urgency", Variant::U8(0));
        map.insert("transient", Variant::I32(1));
        map.insert("image_path", Variant::from("dialog-information"));
        let bytes = round_trip(map);
        let data = zbus::wire::serialized::Data::new(&bytes[..], Context::new(LE, 0));
        let (raw, _): (HashMap<String, Hint>, _) = data.deserialize().unwrap();
        let h = hints(raw);
        assert_eq!(h.urgency, Urgency::Low);
        assert!(h.transient);
        assert_eq!(h.image_path.as_deref(), Some("dialog-information"));
    }

    #[test]
    fn the_art_hint_takes_only_a_programs_tray_picture() {
        let read = |id: &str| {
            let mut map: HashMap<&str, Variant> = HashMap::new();
            map.insert(ART_HINT, Variant::from(id));
            let bytes = round_trip(map);
            let data = zbus::wire::serialized::Data::new(&bytes[..], Context::new(LE, 0));
            let (raw, _): (HashMap<String, Hint>, _) = data.deserialize().unwrap();
            hints(raw).art
        };
        assert_eq!(read("phone"), Some(TrayArt::Phone));
        assert_eq!(read("bell-2"), None, "a compositor cell");
        assert_eq!(read("printer+bogus"), None);
        assert_eq!(read(""), None);
    }

    #[test]
    fn image_data_that_does_not_fit_its_bytes_is_refused() {
        let data = [0u8; 12];
        let img = |w, h, stride, ch| ImageData {
            width: w,
            height: h,
            stride,
            alpha: ch == 4,
            bits: 8,
            channels: ch,
            data: &data,
        };
        assert_eq!(
            image_sources(&img(2, 1, 8, 4)).sources.len(),
            crate::tray::NOTIFY_SIZES.len()
        );
        assert!(
            image_sources(&img(2, 2, 8, 4)).sources.is_empty(),
            "short by a row"
        );
        assert!(
            image_sources(&img(2, 1, 4, 4)).sources.is_empty(),
            "stride under a row"
        );
        assert!(image_sources(&img(0, 1, 8, 4)).sources.is_empty());
        assert!(image_sources(&img(1_000_000, 1, 8, 4)).sources.is_empty());
        assert_eq!(
            image_sources(&img(2, 2, 6, 3)).sources.len(),
            crate::tray::NOTIFY_SIZES.len(),
            "RGB rows of 6"
        );
    }

    /// An 8x4 JPEG, red left and blue right, tagged Exif orientation 6: red on top in every size.
    #[test]
    fn a_picture_files_icon_turns_upright_by_its_exif_orientation() {
        use image::ImageEncoder as _;
        let img = image::RgbImage::from_fn(8, 4, |x, _| {
            image::Rgb(if x < 4 { [255, 0, 0] } else { [0, 0, 255] })
        });
        // A big-endian TIFF header and one IFD0 entry: Orientation (0x0112), SHORT, 1, value 6.
        let exif = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0,
            0,
        ];
        let mut bytes = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        enc.write_image(img.as_raw(), 8, 4, image::ExtendedColorType::Rgb8)
            .unwrap();
        let dir = crate::harness::scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify-picture-turned.jpg");
        std::fs::write(&path, bytes).unwrap();
        let sources = picture_file_sources(&path).sources;
        assert_eq!(sources.len(), crate::tray::NOTIFY_SIZES.len());
        let red = |p: u32| p >> 16 & 0xFF > 0xC0 && p & 0xFF < 0x40;
        let blue = |p: u32| p >> 16 & 0xFF < 0x40 && p & 0xFF > 0xC0;
        for s in sources {
            let (w, h) = (s.width as usize, s.height as usize);
            let (top, bottom) = (s.pixels[h / 8 * w + w / 2], s.pixels[h * 7 / 8 * w + w / 2]);
            assert!(
                red(top) && blue(bottom),
                "{w}x{h}: {top:08x} over {bottom:08x}"
            );
        }
    }

    /// Names the PNG the test reads in a process of its own, whose peak memory is then the read's.
    const BOMB: &str = "REPRISE_TEST_NOTIFY_BOMB";

    #[test]
    fn a_picture_file_whose_profile_inflates_past_the_limit_stays_small_in_memory() {
        if let Some(path) = std::env::var_os(BOMB) {
            let sources = picture_file_sources(Path::new(&path)).sources;
            assert_eq!(sources.len(), crate::tray::NOTIFY_SIZES.len());
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
            let peak = peak.unwrap().trim().trim_end_matches(" kB");
            assert!(peak.parse::<u64>().unwrap() < 224 << 10, "{peak} kB");
            return;
        }
        use image::ImageEncoder as _;
        let mut png = Vec::new();
        let mut enc = image::codecs::png::PngEncoder::new(&mut png);
        enc.set_icc_profile(vec![0; 384 << 20]).unwrap();
        enc.write_image(&[9, 9, 9, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let dir = crate::harness::scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify-bomb.png");
        std::fs::write(&path, png).unwrap();
        let name = std::thread::current().name().unwrap().to_string();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env(BOMB, &path)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    fn a_picture_file_larger_than_it_shows_is_scaled_to_each_size() {
        let dir = crate::harness::scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify-picture-4k.png");
        image::RgbaImage::from_pixel(3840, 2160, image::Rgba([0x20, 0x40, 0x80, 0xFF]))
            .save(&path)
            .unwrap();
        let sources = picture_file_sources(&path).sources;
        assert_eq!(sources.len(), crate::tray::NOTIFY_SIZES.len());
        let large = sources.last().unwrap();
        assert_eq!((large.width, large.height), (96, 96));
        assert_ne!(large.pixels[48 * 96 + 48], 0, "the picture is drawn");
        let whole = picture_file_sources(&path)
            .whole
            .expect("a raster has its whole");
        assert_eq!((whole.width, whole.height), (568, 320));
        let big = image::RgbaImage::new(1, 5000);
        let tall = dir.join("notify-picture-tall.png");
        big.save(&tall).unwrap();
        assert!(
            picture_file_sources(&tall).sources.is_empty(),
            "a side past 4096 is refused"
        );
    }

    #[test]
    fn a_picture_path_naming_a_fifo_is_refused_without_blocking() {
        use std::os::unix::ffi::OsStrExt;
        let dir = crate::harness::scratch();
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("notify-picture-fifo.jpg");
        let _ = std::fs::remove_file(&fifo);
        let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(picture_file_sources(&fifo).sources);
        });
        let sources = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("reading the FIFO blocked");
        assert!(sources.is_empty());
    }

    #[test]
    fn a_program_is_its_desktop_entry_hint_else_its_app_name() {
        let key = |hint, app| program_key(hint, app);
        assert_eq!(
            key(Some("org.mozilla.Thunderbird"), "Thunderbird"),
            "org.mozilla.Thunderbird"
        );
        assert_eq!(
            key(Some("org.telegram.desktop"), "Telegram"),
            "org.telegram.desktop",
            "an app id ending in .desktop stays whole"
        );
        assert_eq!(key(None, "notify-send"), "notify-send");
        assert_eq!(
            key(Some("../x"), "Mail"),
            "Mail",
            "an unusable hint falls back"
        );
    }
}
