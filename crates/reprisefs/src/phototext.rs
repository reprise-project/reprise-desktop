//! The words of a picture file for a copy coded again: the title, creator, rights, caption,
//! keywords, rating, label and place of its XMP and IPTC, a PNG's own texts and a JPEG's comment.
//!
//! All can hold previews of the whole picture, so no byte goes along: the properties of [`XMP`],
//! the datasets of [`IPTC`] and the texts of [`PNG`] are read out as text and written anew. The file is
//! untrusted, so a packet is read up to [`PACKET_MAX`] and [`NODES_MAX`], without a DTD.

use crate::heif;
use crate::orient;
use crate::pngturn;
use crate::stillfile::Still;
use crate::tifftext;
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;

const PACKET_MAX: usize = 256 << 10;
/// The parser's time and memory grow with their square when each declares a namespace.
const NODES_MAX: u32 = 8192;
const PHOTOSHOP_MAX: usize = 1 << 20;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const BASIC: &str = "http://ns.adobe.com/xap/1.0/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const TIFF: &str = "http://ns.adobe.com/tiff/1.0/";
const EXIF: &str = "http://ns.adobe.com/exif/1.0/";
const CORE: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";

/// The namespaces of [`XMP`], each with the prefix a packet written here gives it.
const NAMESPACES: [(&str, &str); 9] = [
    (DC, "dc"),
    (BASIC, "xmp"),
    ("http://ns.adobe.com/xap/1.0/rights/", "xmpRights"),
    (PHOTOSHOP, "photoshop"),
    (CORE, "Iptc4xmpCore"),
    ("http://iptc.org/std/Iptc4xmpExt/2008-02-29/", "Iptc4xmpExt"),
    (EXIF, "exif"),
    ("http://ns.adobe.com/lightroom/1.0/", "lr"),
    ("http://www.digikam.org/ns/1.0/", "digiKam"),
];

/// How a property holds its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Text,
    /// One text per language.
    Alt,
    Bag,
    Seq,
}

use Shape::{Alt, Bag, Seq, Text};

/// The XMP properties a copy carries, by prefix ([`NAMESPACES`]) and name.
const XMP: [(&str, &str, Shape); 42] = [
    ("dc", "title", Alt),
    ("dc", "description", Alt),
    ("dc", "rights", Alt),
    ("dc", "creator", Seq),
    ("dc", "contributor", Bag),
    ("dc", "publisher", Bag),
    ("dc", "subject", Bag),
    ("xmp", "Rating", Text),
    ("xmp", "Label", Text),
    ("xmp", "CreateDate", Text),
    ("xmpRights", "Marked", Text),
    ("xmpRights", "Owner", Bag),
    ("xmpRights", "UsageTerms", Alt),
    ("xmpRights", "WebStatement", Text),
    ("photoshop", "AuthorsPosition", Text),
    ("photoshop", "CaptionWriter", Text),
    ("photoshop", "Category", Text),
    ("photoshop", "City", Text),
    ("photoshop", "Country", Text),
    ("photoshop", "Credit", Text),
    ("photoshop", "DateCreated", Text),
    ("photoshop", "Headline", Text),
    ("photoshop", "Instructions", Text),
    ("photoshop", "Source", Text),
    ("photoshop", "State", Text),
    ("photoshop", "SupplementalCategories", Bag),
    ("photoshop", "TransmissionReference", Text),
    ("photoshop", "Urgency", Text),
    ("Iptc4xmpCore", "AltTextAccessibility", Alt),
    ("Iptc4xmpCore", "CountryCode", Text),
    ("Iptc4xmpCore", "ExtDescrAccessibility", Alt),
    ("Iptc4xmpCore", "IntellectualGenre", Text),
    ("Iptc4xmpCore", "Location", Text),
    ("Iptc4xmpCore", "Scene", Bag),
    ("Iptc4xmpCore", "SubjectCode", Bag),
    ("Iptc4xmpExt", "Event", Alt),
    ("Iptc4xmpExt", "PersonInImage", Bag),
    ("exif", "DateTimeOriginal", Text),
    ("lr", "hierarchicalSubject", Bag),
    ("digiKam", "ColorLabel", Text),
    ("digiKam", "PickLabel", Text),
    ("digiKam", "TagsList", Seq),
];

/// Namespaces, by how they start, that tell how the file was made or developed and not what the
/// picture is of: dropped without counting as [`PhotoText::partly_lost`].
const TECHNICAL: [&str; 12] = [
    RDF,
    EXIF,
    TIFF,
    "http://cipa.jp/exif/",
    "http://ns.adobe.com/camera-raw-",
    "http://ns.adobe.com/xap/1.0/mm/",
    "http://ns.adobe.com/xap/1.0/sType/",
    "http://ns.adobe.com/xap/1.0/t/",
    "http://ns.adobe.com/hdr-gain-map/",
    "http://ns.google.com/photos/1.0/",
    "http://ns.apple.com/",
    "http://www.w3.org/XML/1998/namespace",
];

/// How a property of [`TWINS`] goes with the one of [`XMP`] beside it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Twin {
    /// It means the same: a copy carries it as that one where the file has none.
    Same,
    /// It is lost unless that one has all its texts.
    Often,
    /// It is lost unless that one is there: it says the same on another scale.
    Scale,
}

/// Properties no copy carries though they are words, by the end of their namespace and their name,
/// each with the one of [`XMP`] that says the same.
const TWINS: [(&str, &str, (&str, &str), Twin); 7] = [
    (TIFF, "ImageDescription", ("dc", "description"), Twin::Same),
    (TIFF, "Artist", ("dc", "creator"), Twin::Same),
    (TIFF, "Copyright", ("dc", "rights"), Twin::Same),
    (EXIF, "UserComment", ("dc", "description"), Twin::Often),
    ("/photo/1.0/", "LastKeywordXMP", ("dc", "subject"), Twin::Often),
    ("/photo/1.0/", "LastKeywordIPTC", ("dc", "subject"), Twin::Often),
    ("/photo/1.0/", "Rating", ("xmp", "Rating"), Twin::Scale),
];

/// [`TECHNICAL`]'s like among the namespaces with text to carry.
const TECHNICAL_NAMES: [(&str, &str); 14] = [
    (DC, "format"),
    (BASIC, "BaseURL"),
    (BASIC, "CreatorTool"),
    (BASIC, "Identifier"),
    (BASIC, "MetadataDate"),
    (BASIC, "ModifyDate"),
    (BASIC, "Thumbnails"),
    (PHOTOSHOP, "ColorMode"),
    (PHOTOSHOP, "DocumentAncestors"),
    (PHOTOSHOP, "History"),
    (PHOTOSHOP, "ICCProfile"),
    (PHOTOSHOP, "LegacyIPTCDigest"),
    (PHOTOSHOP, "SidecarForExtension"),
    (PHOTOSHOP, "TextLayers"),
];

/// The datasets of IPTC's record 2 a JPEG copy carries, each with the XMP property that says the
/// same in a PNG or JPEG XL, which hold no IPTC.
const IPTC: [(u8, Option<(&str, &str)>); 25] = [
    (5, Some(("dc", "title"))),
    (10, Some(("photoshop", "Urgency"))),
    (12, None),
    (15, Some(("photoshop", "Category"))),
    (20, Some(("photoshop", "SupplementalCategories"))),
    (25, Some(("dc", "subject"))),
    (40, Some(("photoshop", "Instructions"))),
    (55, Some(("photoshop", "DateCreated"))),
    (60, None),
    (80, Some(("dc", "creator"))),
    (85, Some(("photoshop", "AuthorsPosition"))),
    (90, Some(("photoshop", "City"))),
    (92, Some(("Iptc4xmpCore", "Location"))),
    (95, Some(("photoshop", "State"))),
    (100, Some(("Iptc4xmpCore", "CountryCode"))),
    (101, Some(("photoshop", "Country"))),
    (103, Some(("photoshop", "TransmissionReference"))),
    (105, Some(("photoshop", "Headline"))),
    (110, Some(("photoshop", "Credit"))),
    (115, Some(("photoshop", "Source"))),
    (116, Some(("dc", "rights"))),
    (118, None),
    (120, Some(("dc", "description"))),
    (121, None),
    (122, Some(("photoshop", "CaptionWriter"))),
];

/// The keywords of a PNG's texts a copy carries, each with the XMP property that says the same in a
/// JPEG or JPEG XL. Any other can hold the file's Exif, with where it was taken, or a preview.
const PNG: [(&str, Option<(&str, &str)>); 9] = [
    ("Title", Some(("dc", "title"))),
    ("Author", Some(("dc", "creator"))),
    ("Description", Some(("dc", "description"))),
    ("Copyright", Some(("dc", "rights"))),
    (COMMENT, None),
    ("Creation Time", None),
    ("Disclaimer", None),
    ("Source", None),
    ("Warning", None),
];
const COMMENT: &str = "Comment";

/// Datasets of record 2 with no words of their own: its version, the program that wrote it, the
/// date the scan was made and a preview.
const IPTC_TECHNICAL: [u8; 8] = [0, 62, 63, 65, 70, 200, 201, 202];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Property {
    /// Its place in [`XMP`].
    known: usize,
    /// Each text with its language, which only [`Shape::Alt`] has.
    items: Vec<(Option<String>, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PngText {
    /// Of [`PNG`].
    keyword: &'static str,
    lang: Option<String>,
    words: String,
}

/// What a copy of a picture says less than its file in words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Loss {
    #[default]
    None,
    /// The file's comment, the only words it has.
    Comment,
    /// Some of it, and the rest is kept.
    Part,
    All,
}

impl Loss {
    /// The `$text` selector of a message that words it.
    pub fn key(self) -> &'static str {
        match self {
            Loss::None => "none",
            Loss::Comment => "comment",
            Loss::Part => "part",
            Loss::All => "all",
        }
    }
}

/// The words of a picture file ([`PhotoText::of`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhotoText {
    xmp: Vec<Property>,
    /// The number of each IPTC dataset and its text, in the file's order.
    iptc: Vec<(u8, String)>,
    /// A PNG's texts or, under [`COMMENT`], a JPEG's comments, in the file's order.
    png: Vec<PngText>,
    /// The file says something no copy carries: a property neither in [`XMP`] nor technical, a
    /// packet that is unreadable or split over segments, or a PNG's text that is not in [`PNG`].
    partly_lost: bool,
    /// `png` holds a JPEG's comments.
    jpeg_comment: bool,
}

impl PhotoText {
    /// The words of `file`, a JPEG, PNG, JPEG XL, HEIC, AVIF or TIFF.
    pub fn of(file: &[u8]) -> PhotoText {
        let mut out = PhotoText::default();
        if orient::is_jpeg(file) {
            out.read_jpeg(file);
        } else if pngturn::is_png(file) {
            let texts = pngturn::texts(file);
            match texts.xmp {
                Some(Ok(packet)) => out.read_xmp(packet),
                Some(Err(())) => out.partly_lost = true,
                None => {}
            }
            out.read_png(&texts.others);
        } else {
            let boxed = crate::exif::jxl_box(file, *b"xml ", PACKET_MAX);
            let item = || heif::item(file, heif::Item::Xmp, PACKET_MAX);
            let tag = |tag, most| tifftext::value(file, tag, most).filter(|v| *v != Ok(vec![]));
            match boxed.or_else(item).or_else(|| tag(0x2bc, PACKET_MAX)) {
                Some(Ok(packet)) => out.read_xmp(&packet),
                Some(Err(())) => out.partly_lost = true,
                None => {}
            }
            match tag(0x83bb, PHOTOSHOP_MAX) {
                Some(Ok(iim)) => {
                    out.partly_lost |= iim[0] != 0x1c;
                    out.read_iptc(&iim);
                }
                Some(Err(())) => out.partly_lost = true,
                None => {}
            }
            out.partly_lost |= tifftext::skips(file);
        }
        out
    }

    fn is_empty(&self) -> bool {
        self.xmp.is_empty() && self.iptc.is_empty() && self.png.is_empty()
    }

    /// What of the file's words a copy coded `how` lacks.
    pub fn lost_in(&self, how: &Still) -> Loss {
        let mut kept = match how {
            Still::Bmp => PhotoText::default(),
            Still::Jpg(_) => PhotoText {
                xmp: match self.xmp_segment() {
                    Some(_) => self.xmp.clone(),
                    None => vec![],
                },
                iptc: match self.iptc_segment() {
                    Some(_) => self.iptc.clone(),
                    None => vec![],
                },
                ..PhotoText::default()
            },
            Still::Png(_) | Still::Jxl(_) => {
                let said = Said::of(&self.all_xmp());
                PhotoText {
                    xmp: self.xmp.clone(),
                    iptc: (self.iptc.iter())
                        .filter(|(n, text)| said.has(*n, text))
                        .cloned()
                        .collect(),
                    ..PhotoText::default()
                }
            }
        };
        let said = Said::of(&kept.xmp);
        let (png, gone): (Vec<_>, Vec<_>) = (self.png.iter().cloned()).partition(|t| match how {
            Still::Png(_) => true,
            Still::Jpg(_) if jpeg_comment(t).is_some() => true,
            _ => said.has_png(t),
        });
        kept.png = png;
        let comment = gone.iter().any(|t| t.keyword == COMMENT);
        let whole = kept.xmp == self.xmp
            && kept.iptc == self.iptc
            && gone.iter().all(|t| t.keyword == COMMENT)
            && !self.partly_lost;
        match (whole, kept.is_empty()) {
            (true, _) if !comment => Loss::None,
            (true, true) => Loss::Comment,
            (false, true) => Loss::All,
            (_, false) => Loss::Part,
        }
    }

    /// [`PhotoText::lost_in`] for the box after a save under a new name. A JPEG's comment does not
    /// count: most are a program's, and the types that can hold one keep it.
    pub fn lost_beside(&self, how: &Still) -> Loss {
        match self.jpeg_comment {
            true => PhotoText { png: vec![], ..self.clone() }.lost_in(how),
            false => self.lost_in(how),
        }
    }

    /// `bytes`, a picture coded `how` that says nothing about itself yet, with these words: in a
    /// JPEG's XMP, IPTC and comment segments, a PNG's iTXt chunks or a JPEG XL's `xml ` box.
    pub fn carried(&self, bytes: Vec<u8>, how: &Still) -> Vec<u8> {
        let with = match how {
            Still::Jpg(_) => {
                // In one piece: each piece copies the picture, and a file can hold any number.
                let comments = self.png.iter().filter_map(jpeg_comment).flatten().collect();
                let segments = [Some(comments), self.iptc_segment(), self.xmp_segment()];
                return segments
                    .into_iter()
                    .flatten()
                    .fold(bytes, |jpeg, seg| orient::with_segment(&jpeg, &seg).unwrap_or(jpeg));
            }
            Still::Png(_) => {
                let xmp = packet(&self.all_xmp()).and_then(|packet| pngturn::xmp(&packet));
                let texts = (self.png.iter()).filter_map(|t| {
                    pngturn::text(t.keyword, t.lang.as_deref().unwrap_or_default(), &t.words)
                });
                pngturn::with_chunks(&bytes, &texts.chain(xmp).collect::<Vec<_>>())
            }
            Still::Jxl(_) => packet(&self.all_xmp())
                .and_then(|packet| crate::exif::with_jxl_box(&bytes, *b"xml ", packet.as_bytes())),
            Still::Bmp => None,
        };
        with.unwrap_or(bytes)
    }

    fn xmp_segment(&self) -> Option<Vec<u8>> {
        orient::segment(0xe1, orient::XMP, packet(&self.xmp)?.as_bytes())
    }

    /// The IPTC in a Photoshop segment, as UTF-8.
    fn iptc_segment(&self) -> Option<Vec<u8>> {
        if self.iptc.is_empty() {
            return None;
        }
        // Record 1's CodedCharacterSet naming UTF-8, and record 2's version.
        let mut iim = b"\x1c\x01\x5a\0\x03\x1b%G\x1c\x02\0\0\x02\0\x04".to_vec();
        for (number, text) in &self.iptc {
            let len = u16::try_from(text.len()).ok().filter(|&n| n < 0x8000)?;
            iim.extend([0x1c, 2, *number]);
            iim.extend(len.to_be_bytes());
            iim.extend(text.as_bytes());
        }
        let len = u32::try_from(iim.len()).ok()?;
        let pad = &[0][..iim.len() % 2];
        let body = [IPTC_RESOURCE, b"\0\0", &len.to_be_bytes(), &iim, pad].concat();
        orient::segment(0xed, PHOTOSHOP_ID, &body)
    }

    /// The XMP with what only the IPTC says put into its words.
    fn all_xmp(&self) -> Cow<'_, [Property]> {
        let mut out = Cow::Borrowed(&self.xmp[..]);
        for (number, _) in IPTC {
            let Some(known) = xmp_of_iptc(number) else {
                continue;
            };
            let items: Vec<_> = (self.iptc.iter())
                .filter(|(n, _)| *n == number)
                .map(|(n, text)| (None, xmp_text(*n, text)))
                .collect();
            if !items.is_empty() && self.xmp.iter().all(|p| p.known != known) {
                out.to_mut().push(Property { known, items });
            }
        }
        out
    }

    fn read_jpeg(&mut self, file: &[u8]) {
        let mut xmp = None;
        let mut photoshop = Vec::new();
        let mut room = PACKET_MAX;
        for (marker, body) in orient::segment_bodies(file) {
            match marker {
                0xe1 => {
                    let packet = body.strip_prefix(orient::XMP);
                    let more = packet.is_none() && body.starts_with(XMP_MORE);
                    self.partly_lost |= more || xmp.is_some() && packet.is_some();
                    xmp = xmp.or(packet);
                }
                0xed => {
                    let more = body.strip_prefix(PHOTOSHOP_ID).unwrap_or_default();
                    match photoshop.len() + more.len() <= PHOTOSHOP_MAX {
                        true => photoshop.extend_from_slice(more),
                        false => self.partly_lost = true,
                    }
                }
                // A comment. One that is no text can hold a preview, and one that is no UTF-8 does
                // not name its code page: a guess would change its letters.
                0xfe if body.iter().any(|&b| b > b' ') => {
                    let words = std::str::from_utf8(body).ok().map(|w| w.replace('\0', ""));
                    let is_text = |w: &str| w.chars().all(|c| !c.is_control() || c.is_whitespace());
                    let Some(words) = words.filter(|w| is_text(w) && w.len() <= room) else {
                        self.partly_lost = true;
                        continue;
                    };
                    room -= words.len();
                    self.jpeg_comment = true;
                    self.png.push(PngText { keyword: COMMENT, lang: None, words });
                }
                _ => {}
            }
        }
        if let Some(packet) = xmp {
            self.read_xmp(packet);
        }
        match photoshop_iptc(&photoshop) {
            Some(iim) => self.read_iptc(iim),
            None => self.partly_lost |= photoshop.windows(6).any(|w| w == IPTC_RESOURCE),
        }
    }

    fn read_xmp(&mut self, packet: &[u8]) {
        if self.xmp_of(packet).is_none() {
            self.partly_lost = true;
        }
    }

    fn xmp_of(&mut self, packet: &[u8]) -> Option<()> {
        let packet = Some(packet).filter(|p| p.len() <= PACKET_MAX)?;
        let packet = std::str::from_utf8(packet).ok()?;
        let options = roxmltree::ParsingOptions { nodes_limit: NODES_MAX, ..Default::default() };
        let doc = roxmltree::Document::parse_with_options(packet.trim_end_matches('\0'), options)
            .map_err(|e| log::debug!("an XMP packet: {e}"))
            .ok()?;
        let root = doc.root_element();
        let rdf =
            std::iter::once(root).chain(root.children()).find(|n| n.has_tag_name((RDF, "RDF")))?;
        let mut twins = Vec::new();
        for about in rdf.children().filter(|n| n.is_element()) {
            for a in about.attributes() {
                let text = vec![(None, a.value().to_string())];
                self.take(a.namespace(), a.name(), Some(text), &mut twins);
            }
            for p in about.children().filter(|n| n.is_element()) {
                let tag = p.tag_name();
                self.take(tag.namespace(), tag.name(), items(p), &mut twins);
            }
        }
        // Those a copy carries first, so the others compare with them too.
        twins.sort_by_key(|(_, how)| *how);
        for (twin, how) in twins {
            let there = self.xmp.iter().any(|p| p.known == twin.known);
            if how == Twin::Same && !there {
                self.xmp.push(twin);
                continue;
            }
            if how == Twin::Scale {
                self.partly_lost |= !there;
                continue;
            }
            let own = Said::of(&self.xmp);
            let said = |(_, text): &(_, String)| own.0.contains(&(twin.known, words(text)));
            self.partly_lost |= !twin.items.iter().all(said);
        }
        Some(())
    }

    /// Keeps the property with `items`, None for a value that is no text, or notes its loss. One of
    /// [`TWINS`] goes to `twins`, as what it stands for may follow. Of one stated twice the first
    /// counts.
    fn take(
        &mut self,
        namespace: Option<&str>,
        name: &str,
        items: Option<Vec<(Option<String>, String)>>,
        twins: &mut Vec<(Property, Twin)>,
    ) {
        let Some(namespace) = namespace else {
            return;
        };
        let blank = |i: &Vec<(_, String)>| i.iter().all(|(_, text)| text.trim().is_empty());
        if items.as_ref().is_some_and(blank) {
            return;
        }
        // Some programs write a namespace without its last slash.
        fn bare(namespace: &str) -> &str {
            namespace.trim_end_matches('/')
        }
        let twin = (TWINS.iter()).find(|t| bare(namespace).ends_with(bare(t.0)) && t.1 == name);
        if let Some((known, how)) = twin.and_then(|t| Some((known(t.2.0, t.2.1)?, t.3))) {
            match items {
                // No file has more than a few; each is compared with all that is kept.
                Some(items) if twins.len() < 16 => twins.push((Property { known, items }, how)),
                _ => self.partly_lost = true,
            }
            return;
        }
        let prefix = NAMESPACES.iter().find(|n| n.0 == namespace);
        let Some(known) = prefix.and_then(|n| known(n.1, name)) else {
            let technical = TECHNICAL.iter().any(|t| namespace.starts_with(t))
                || TECHNICAL_NAMES.contains(&(namespace, name));
            self.partly_lost |= !technical;
            return;
        };
        let one = matches!(XMP[known].2, Text);
        let Some(items) = items.filter(|items| !one || items.len() == 1) else {
            self.partly_lost = true;
            return;
        };
        if self.xmp.iter().all(|p| p.known != known) {
            self.xmp.push(Property { known, items });
        }
    }

    /// Keeps the texts of [`PNG`], and puts what only they say into the XMP's words.
    fn read_png(&mut self, texts: &[pngturn::Text]) {
        let mut room = PACKET_MAX;
        for t in texts {
            let words = t.words.map(|w| read_text(w).replace('\0', ""));
            if words.as_ref().is_some_and(|w| w.trim().is_empty()) {
                continue;
            }
            let known = PNG.iter().find(|p| p.0.as_bytes().eq_ignore_ascii_case(t.keyword));
            let (Some((keyword, _)), Some(words)) = (known, words.filter(|w| w.len() <= room))
            else {
                self.partly_lost = true;
                continue;
            };
            room -= words.len();
            let lang = std::str::from_utf8(t.lang).ok().filter(|l| is_lang(l)).map(Into::into);
            self.png.push(PngText { keyword, lang, words });
        }
        for (keyword, _) in PNG {
            let Some(known) = xmp_of_png(keyword) else {
                continue;
            };
            let items: Vec<_> = (self.png.iter())
                .filter(|t| t.keyword == keyword)
                .map(|t| (t.lang.clone(), t.words.clone()))
                .collect();
            if !items.is_empty() && self.xmp.iter().all(|p| p.known != known) {
                self.xmp.push(Property { known, items });
            }
        }
    }

    /// Reads IPTC datasets `iim`, up to one cut short.
    fn read_iptc(&mut self, iim: &[u8]) {
        let mut rest = iim;
        while let [0x1c, record, number, hi, lo, tail @ ..] = rest {
            let len = usize::from(u16::from_be_bytes([*hi, *lo]));
            // A length past 32767 is the count of the length's own bytes.
            let Some((value, tail)) = tail.split_at_checked(len).filter(|_| len < 0x8000) else {
                self.partly_lost = true;
                return;
            };
            rest = tail;
            match (record, number) {
                (2, n) if IPTC.iter().any(|(known, _)| known == n) => {
                    // The charset record 1 names is not asked: programs state it wrongly.
                    let text = read_text(value);
                    let text = text.trim_end_matches('\0');
                    if !text.is_empty() {
                        self.iptc.push((*n, text.to_string()));
                    }
                }
                (2, n) => self.partly_lost |= !IPTC_TECHNICAL.contains(n),
                _ => {}
            }
        }
    }
}

const PHOTOSHOP_ID: &[u8] = b"Photoshop 3.0\0";
/// The signature and number of the Photoshop resource that holds IPTC.
const IPTC_RESOURCE: &[u8] = b"8BIM\x04\x04";
/// A segment holding a part of the XMP that did not fit the packet, a preview more often than not.
const XMP_MORE: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

fn known(prefix: &str, name: &str) -> Option<usize> {
    XMP.iter().position(|p| p.0 == prefix && p.1 == name)
}

/// The texts of `p`: its own, or those of the list in it. None for a value that is no text.
fn items(p: roxmltree::Node) -> Option<Vec<(Option<String>, String)>> {
    let plain = |n: roxmltree::Node| {
        let text = n.children().all(|c| !c.is_element());
        text.then(|| {
            n.children().filter_map(|c| c.text().filter(|_| c.is_text())).collect::<String>()
        })
    };
    if let Some(at) = p.attribute((RDF, "resource")) {
        return Some(vec![(None, at.to_string())]);
    }
    if let Some(text) = plain(p) {
        return Some(vec![(None, text)]);
    }
    let mut lists = p.children().filter(|n| n.is_element());
    let (list, None) = (lists.next()?, lists.next()) else {
        return None;
    };
    if !["Alt", "Bag", "Seq"].iter().any(|k| list.has_tag_name((RDF, *k))) {
        return None;
    }
    (list.children().filter(|n| n.is_element()))
        .map(|li| {
            let lang = li.attribute(("http://www.w3.org/XML/1998/namespace", "lang"));
            Some((lang.map(str::to_string), plain(li)?))
        })
        .collect()
}

fn packet(properties: &[Property]) -> Option<String> {
    if properties.is_empty() {
        return None;
    }
    let mut out = String::from(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"",
    );
    out.push_str(RDF);
    out.push_str("\"><rdf:Description rdf:about=\"\"");
    for (uri, prefix) in NAMESPACES {
        if properties.iter().any(|p| XMP[p.known].0 == prefix) {
            let _ = write!(out, " xmlns:{prefix}=\"{uri}\"");
        }
    }
    out.push('>');
    for p in properties {
        let (prefix, name, shape) = XMP[p.known];
        let _ = write!(out, "<{prefix}:{name}>");
        let list = match shape {
            Text => "",
            Alt => "Alt",
            Bag => "Bag",
            Seq => "Seq",
        };
        if list.is_empty() {
            out.extend(p.items.first().map(|(_, text)| escaped(text)));
        } else {
            let _ = write!(out, "<rdf:{list}>");
            for (lang, text) in &p.items {
                match shape {
                    Alt => {
                        let lang = lang.as_deref().filter(|l| is_lang(l)).unwrap_or("x-default");
                        let _ = write!(out, "<rdf:li xml:lang=\"{lang}\">");
                    }
                    _ => out.push_str("<rdf:li>"),
                }
                out.push_str(&escaped(text));
                out.push_str("</rdf:li>");
            }
            let _ = write!(out, "</rdf:{list}>");
        }
        let _ = write!(out, "</{prefix}:{name}>");
    }
    out.push_str("</rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>");
    Some(out)
}

/// `t` as a JPEG's comment segment. None for another keyword's text and one past 64 KB.
fn jpeg_comment(t: &PngText) -> Option<Vec<u8>> {
    orient::segment(0xfe, b"", t.words.as_bytes()).filter(|_| t.keyword == COMMENT)
}

fn is_lang(lang: &str) -> bool {
    !lang.is_empty() && lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// `text` as XML text, without the characters XML has no place for, which IPTC may hold.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#xD;"),
            '\t' | '\n' => out.push(c),
            '\0'..='\x1f' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The IPTC datasets in `resources`, the bodies of a JPEG's Photoshop segments end to end.
fn photoshop_iptc(resources: &[u8]) -> Option<&[u8]> {
    let mut rest = resources;
    loop {
        // A signature, the resource's number, and its name with a length byte, padded to be even.
        let head = rest.get(4..7)?;
        let name = (1 + usize::from(head[2])).next_multiple_of(2);
        let at = 6 + name;
        let len = u32::from_be_bytes(*rest.get(at..)?.first_chunk()?) as usize;
        let data = rest.get(at + 4..)?;
        if rest.starts_with(IPTC_RESOURCE) {
            return data.get(..len);
        }
        rest = data.get(len.checked_next_multiple_of(2)?..)?;
    }
}

/// The place in [`XMP`] of the property that says the same as IPTC dataset `number`.
fn xmp_of_iptc(number: u8) -> Option<usize> {
    let (prefix, name) = IPTC.iter().find(|i| i.0 == number)?.1?;
    known(prefix, name)
}

/// The place in [`XMP`] of the property that says the same as a PNG's text of `keyword`.
fn xmp_of_png(keyword: &str) -> Option<usize> {
    let (prefix, name) = PNG.iter().find(|p| p.0 == keyword)?.1?;
    known(prefix, name)
}

/// The text of IPTC dataset `number` as its XMP property writes it.
fn xmp_text(number: u8, text: &str) -> String {
    match number {
        55 => iso_date(text),
        _ => text.to_string(),
    }
}

/// `text` with one space for each run of white space: programs end lines their own way.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Each text of an XMP by its property, to look others up in.
struct Said(HashSet<(usize, String)>);

impl Said {
    fn of(xmp: &[Property]) -> Said {
        let mut out = HashSet::new();
        for p in xmp {
            for (_, text) in &p.items {
                // IPTC has a date's day and time apart.
                if XMP[p.known].1 == "DateCreated"
                    && let Some((day, time)) = text.split_once('T')
                {
                    out.insert((p.known, day.to_string()));
                    out.extend(time.get(..8).map(|t| (p.known, t.to_string())));
                }
                out.insert((p.known, words(text)));
            }
        }
        Said(out)
    }

    fn has_png(&self, t: &PngText) -> bool {
        xmp_of_png(t.keyword).is_some_and(|known| self.0.contains(&(known, words(&t.words))))
    }

    /// Whether it says the `text` of IPTC dataset `number`.
    fn has(&self, number: u8, text: &str) -> bool {
        let (day, text) = match number {
            60 => match text.as_bytes() {
                [a, b, c, d, e, f, ..] if text.is_ascii() => {
                    let [a, b, c, d, e, f] = [a, b, c, d, e, f].map(|&b| char::from(b));
                    (55, format!("{a}{b}:{c}{d}:{e}{f}"))
                }
                _ => return false,
            },
            _ => (number, words(&xmp_text(number, text))),
        };
        xmp_of_iptc(day).is_some_and(|known| self.0.contains(&(known, text)))
    }
}

/// `value` as UTF-8, or in the code page of a text that is none.
fn read_text(value: &[u8]) -> String {
    match std::str::from_utf8(value) {
        Ok(text) => text.to_string(),
        Err(e) => match cut_utf8(value, e) {
            Some(text) => text.to_string(),
            None => value.iter().map(|&b| cp1252(b)).collect(),
        },
    }
}

/// `value` without the letter a program cut in two at its end to keep to a dataset's most bytes;
/// None when nothing ahead of it tells that it is UTF-8.
fn cut_utf8(value: &[u8], e: std::str::Utf8Error) -> Option<&str> {
    let whole = std::str::from_utf8(&value[..e.valid_up_to()]).ok()?;
    (e.error_len().is_none() && !whole.is_ascii()).then_some(whole)
}

/// `b` in the code page a text of no stated charset is most often in.
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => HIGH[usize::from(b - 0x80)],
        _ => char::from(b),
    }
}

/// An IPTC date (`20190613`) as XMP writes it, any other text as it is.
fn iso_date(text: &str) -> String {
    match text.len() == 8 && text.bytes().all(|b| b.is_ascii_digit()) {
        true => format!("{}-{}-{}", &text[..4], &text[4..6], &text[6..]),
        false => text.to_string(),
    }
}

#[cfg(test)]
mod tests;
