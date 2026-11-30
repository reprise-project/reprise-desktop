//! The outline (bookmarks) read from the document catalog: `/Outlines`, each entry's `/First`
//! child and `/Next` sibling, its `/Title`, and the page its `/Dest` or `/GoTo` action names,
//! directly, by number or through the named destinations (`/Dests` or the `/Names` tree).
//! Only the page is kept, not the place on it. Loops, depth and counts are capped, since the
//! file is untrusted.

use std::collections::{HashMap, HashSet};

use hayro::hayro_interpret::hayro_syntax::Pdf;
use hayro::hayro_interpret::hayro_syntax::object::dict::keys::{
    A, D, DEST, DESTS, FIRST, KIDS, NAMES, NEXT, OUTLINES, TITLE,
};
use hayro::hayro_interpret::hayro_syntax::object::{
    Array, Dict, MaybeRef, Object, ObjectIdentifier, String as PdfString,
};

use crate::proto::{Entry, MAX_DEPTH, MAX_OUTLINE, MAX_TITLE};

/// The most named destinations read.
const MAX_NAMES: usize = 200_000;

/// The document's outline, empty when it has none.
pub fn outline(pdf: &Pdf) -> Vec<Entry> {
    let xref = pdf.xref();
    let Some(root) = xref.get::<Dict>(xref.root_id()) else {
        return Vec::new();
    };
    let Some(first) = root
        .get::<Dict>(OUTLINES)
        .and_then(|o| o.get::<Dict>(FIRST))
    else {
        return Vec::new();
    };
    let pages: HashMap<ObjectIdentifier, u32> = (pdf.pages().iter().enumerate())
        .filter_map(|(i, p)| Some((p.raw().obj_id()?, i as u32)))
        .collect();
    let mut walk = Walk {
        root,
        pages,
        count: pdf.pages().len() as u32,
        names: None,
        seen: HashSet::new(),
        out: Vec::new(),
    };
    walk.siblings(first, 0);
    walk.out
}

struct Walk<'a> {
    root: Dict<'a>,
    pages: HashMap<ObjectIdentifier, u32>,
    count: u32,
    /// The named destinations, read on the first name an entry goes to.
    names: Option<HashMap<Vec<u8>, Object<'a>>>,
    seen: HashSet<ObjectIdentifier>,
    out: Vec<Entry>,
}

impl<'a> Walk<'a> {
    fn siblings(&mut self, first: Dict<'a>, depth: u8) {
        let mut next = Some(first);
        while let Some(item) = next {
            if self.out.len() >= MAX_OUTLINE as usize {
                return;
            }
            if let Some(id) = item.obj_id()
                && !self.seen.insert(id)
            {
                return;
            }
            let title = item.get::<PdfString>(TITLE).map(|t| text(t.as_bytes()));
            let page = self.page_of_entry(&item);
            self.out.push(Entry {
                depth,
                title: cut(title.unwrap_or_default()),
                page,
            });
            if depth < MAX_DEPTH
                && let Some(child) = item.get::<Dict>(FIRST)
            {
                self.siblings(child, depth + 1);
            }
            next = item.get::<Dict>(NEXT);
        }
    }

    fn page_of_entry(&mut self, item: &Dict<'a>) -> Option<u32> {
        if let Some(dest) = item.get::<Object>(DEST) {
            return self.page_of(dest, 0);
        }
        let action = item.get::<Dict>(A)?;
        let goto = action
            .get::<hayro::hayro_interpret::hayro_syntax::object::Name>(b"S")
            .is_some_and(|s| s.as_ref() == b"GoTo");
        match goto {
            true => self.page_of(action.get::<Object>(D)?, 0),
            false => None,
        }
    }

    /// The page destination `dest` goes to; `hops` counts the names and dicts followed.
    fn page_of(&mut self, dest: Object<'a>, hops: u8) -> Option<u32> {
        if hops > 4 {
            return None;
        }
        match dest {
            Object::Array(a) => self.page_of_array(&a),
            Object::Dict(d) => self.page_of(d.get::<Object>(D)?, hops + 1),
            Object::Name(n) => {
                let named = self.named(n.as_ref())?;
                self.page_of(named, hops + 1)
            }
            Object::String(s) => {
                let named = self.named(s.as_bytes())?;
                self.page_of(named, hops + 1)
            }
            _ => None,
        }
    }

    /// `[page /XYZ ...]`: the page by reference, or by number from 0.
    fn page_of_array(&self, a: &Array<'a>) -> Option<u32> {
        match a.raw_iter().next()? {
            MaybeRef::Ref(r) => self
                .pages
                .get(&ObjectIdentifier {
                    obj_number: r.obj_number,
                    gen_number: r.gen_number,
                })
                .copied(),
            MaybeRef::NotRef(Object::Number(n)) => {
                let n = n.as_i64();
                (0..i64::from(self.count)).contains(&n).then_some(n as u32)
            }
            MaybeRef::NotRef(_) => None,
        }
    }

    fn named(&mut self, name: &[u8]) -> Option<Object<'a>> {
        if self.names.is_none() {
            self.names = Some(named_dests(&self.root));
        }
        self.names.as_ref()?.get(name).cloned()
    }
}

/// The catalog's named destinations: the old `/Dests` dict and the `/Names` `/Dests` tree.
fn named_dests<'a>(root: &Dict<'a>) -> HashMap<Vec<u8>, Object<'a>> {
    let mut out = HashMap::new();
    if let Some(dests) = root.get::<Dict>(DESTS) {
        for k in dests.keys() {
            if out.len() >= MAX_NAMES {
                break;
            }
            if let Some(v) = dests.get::<Object>(k.as_ref()) {
                out.insert(k.as_ref().to_vec(), v);
            }
        }
    }
    if let Some(tree) = root.get::<Dict>(NAMES).and_then(|n| n.get::<Dict>(DESTS)) {
        let mut seen = HashSet::new();
        name_tree(&tree, 0, &mut seen, &mut out);
    }
    out
}

fn name_tree<'a>(
    node: &Dict<'a>,
    depth: u8,
    seen: &mut HashSet<ObjectIdentifier>,
    out: &mut HashMap<Vec<u8>, Object<'a>>,
) {
    if depth > 32 || node.obj_id().is_some_and(|id| !seen.insert(id)) {
        return;
    }
    if let Some(names) = node.get::<Array>(NAMES) {
        let mut items = names.iter::<Object>();
        while let (Some(k), Some(v)) = (items.next(), items.next()) {
            if out.len() >= MAX_NAMES {
                return;
            }
            if let Object::String(k) = k {
                out.insert(k.as_bytes().to_vec(), v);
            }
        }
    }
    if let Some(kids) = node.get::<Array>(KIDS) {
        for kid in kids.iter::<Dict>() {
            name_tree(&kid, depth + 1, seen, out);
        }
    }
}

/// A PDF text string: UTF-16BE or UTF-8 after their byte order marks, else PDFDocEncoding.
pub fn text(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let units = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c));
        return char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    b.iter().map(|&c| pdf_doc(c)).collect()
}

/// PDFDocEncoding's char for byte `c`: Latin-1 but for the punctuation at 0x80 to 0xA0.
fn pdf_doc(c: u8) -> char {
    const HIGH: [char; 31] = [
        '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}',
        '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}', '\u{2030}', '\u{201E}', '\u{201C}',
        '\u{201D}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}',
        '\u{0141}', '\u{0152}', '\u{0160}', '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}',
        '\u{0153}', '\u{0161}', '\u{017E}',
    ];
    match c {
        0x80..=0x9E => HIGH[usize::from(c - 0x80)],
        0xA0 => '\u{20AC}',
        _ => char::from(c),
    }
}

/// `s` without control chars, at most [`MAX_TITLE`] bytes.
fn cut(s: String) -> String {
    let mut out = String::new();
    for c in s.chars().map(|c| if c.is_control() { ' ' } else { c }) {
        if out.len() + c.len_utf8() > MAX_TITLE {
            break;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    fn read(b: Vec<u8>) -> Vec<Entry> {
        outline(&Pdf::new(b).expect("a PDF"))
    }

    fn entry(depth: u8, title: &str, page: Option<u32>) -> Entry {
        Entry {
            depth,
            title: title.into(),
            page,
        }
    }

    #[test]
    fn the_outline_reads_titles_nesting_and_each_kind_of_destination() {
        let got = read(fixture::with_outline());
        assert_eq!(
            got,
            vec![
                entry(0, "Cover", Some(0)),
                entry(0, "Chapter \u{201C}Two\u{201D}", Some(1)),
                entry(1, "Section by name", Some(2)),
                entry(1, "Section by tree", Some(1)),
                entry(1, "\u{00C9}t\u{00E9}", Some(2)),
                entry(0, "By action", Some(2)),
                entry(0, "Nowhere", None),
            ]
        );
    }

    #[test]
    fn a_looped_outline_ends() {
        let got = read(fixture::looped_outline());
        assert_eq!(
            got,
            vec![entry(0, "One", Some(0)), entry(0, "Two", Some(0))]
        );
    }

    #[test]
    fn a_file_without_an_outline_has_none() {
        assert!(read(fixture::pages(&[(612, 792)])).is_empty());
    }

    #[test]
    fn text_strings_decode_from_each_encoding() {
        assert_eq!(text(b"\xFE\xFF\x00A\x4E\x00"), "A\u{4E00}");
        assert_eq!(text(b"\xEF\xBB\xBFcaf\xC3\xA9"), "caf\u{E9}");
        assert_eq!(
            text(b"\x8Dq\x8E \xE9 \xA0"),
            "\u{201C}q\u{201D} \u{E9} \u{20AC}"
        );
        assert_eq!(cut("a\nb".into()), "a b");
        assert_eq!(cut("\u{E9}".repeat(MAX_TITLE)).len(), MAX_TITLE);
    }
}
