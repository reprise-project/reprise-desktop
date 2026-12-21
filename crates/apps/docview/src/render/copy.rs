//! Pages copied into a print job as form objects, with everything they draw from, so the job's
//! PDF keeps their text and drawing as they are. A form holds only the page's own content, so a
//! page with an annotation that shows (an appearance, not hidden) is left for the job to draw.
//! hayro-write drops `/OC` from what it copies, so a document with optional content copies no
//! page: its hidden layers would print.

use std::collections::HashMap;
use std::ops::Range;

use hayro::hayro_interpret::hayro_syntax::Pdf;
use hayro::hayro_interpret::hayro_syntax::object::dict::keys::{ANNOTS, AP, F, OCPROPERTIES};
use hayro::hayro_interpret::hayro_syntax::object::{Array, Dict};
use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro_write::pdf_writer::{self, Chunk, Ref};
use hayro_write::{ChunkSettings, ExtractionQuery};
use repriseapp::print::pdf::{Copied, Form};

use crate::proto::MAX_COPY;

/// An annotation's Hidden and NoView flags.
const UNSHOWN: u32 = 1 << 1 | 1 << 5;

/// Pages `pages` of `pdf`, the first `count` of which the viewer has, copied with their objects
/// numbered from `first` in the order they sit. A page past `count` or with an annotation that
/// shows gets no form, and no page does in a document with optional content.
pub fn copy(pdf: &Pdf, pages: Range<u32>, count: usize, first: u32) -> Result<Copied, String> {
    if pages.len() > count {
        return Err(format!("{} pages asked of {count}", pages.len()));
    }
    if layered(pdf) {
        return Ok(Copied {
            forms: vec![None; pages.len()],
            ..Copied::default()
        });
    }
    let all = pdf.pages();
    let copied: Vec<u32> = (pages.clone())
        .filter(|&i| (i as usize) < count.min(all.len()) && !annotated(&all[i as usize]))
        .collect();
    let queries: Vec<_> = (copied.iter())
        .map(|&i| ExtractionQuery::new_xobject(i as usize))
        .collect();
    let mut next = Ref::new(1);
    let out = hayro_write::extract(
        pdf,
        Box::new(|| next.bump()),
        ChunkSettings::default(),
        &queries,
    )
    .map_err(|e| format!("{e:?}"))?;
    if out.chunk.len() as u64 > MAX_COPY {
        return Err("the copied objects pass the cap".into());
    }
    let first = i32::try_from(first).map_err(|_| "the first id is past i32")?;
    let past = i32::try_from(out.chunk.refs().len())
        .ok()
        .and_then(|n| first.checked_add(n))
        .ok_or("the ids run past i32")?;
    let ids: HashMap<Ref, i32> = (out.chunk.refs().zip(first..)).collect();
    let mut dangling = false;
    let chunk = out.chunk.renumber(|r| match ids.get(&r) {
        Some(&id) => Ref::new(id),
        None => {
            dangling = true;
            Ref::new(first)
        }
    });
    if dangling || !chunk.refs().map(Ref::get).eq(first..past) {
        return Err("the copied objects do not number in order".into());
    }
    let offsets = offsets(&chunk, first as usize).ok_or("no offsets for the copied objects")?;
    let roots: HashMap<u32, _> = copied.into_iter().zip(out.root_refs).collect();
    let forms = pages
        .map(|i| {
            let id = *ids.get(&roots.get(&i)?.ok()?)? as usize;
            let (w, h) = all[i as usize].render_dimensions();
            Some(Form {
                id,
                size: (f64::from(w), f64::from(h)),
            })
        })
        .collect();
    Ok(Copied {
        bytes: chunk.as_bytes().to_vec(),
        offsets,
        forms,
    })
}

/// Whether `pdf`'s catalog has optional content. The catalog is read here because hayro's own
/// flag is set only when the file has a trailer, and a repaired file without one still draws
/// with its layers.
fn layered(pdf: &Pdf) -> bool {
    let xref = pdf.xref();
    xref.has_optional_content_groups()
        || (xref.get::<Dict<'_>>(xref.root_id())).is_some_and(|c| c.contains_key(OCPROPERTIES))
}

/// Whether `page` has an annotation with an appearance that is not hidden.
fn annotated(page: &Page<'_>) -> bool {
    let Some(annots) = page.raw().get::<Array<'_>>(ANNOTS) else {
        return false;
    };
    annots
        .filter_iter::<Dict<'_>>()
        .any(|a| a.contains_key(AP) && a.get::<u32>(F).unwrap_or(0) & UNSHOWN == 0)
}

/// Where each object of `chunk`, numbered from `first`, starts in it, read off the
/// cross-reference table pdf-writer writes for a document of it.
fn offsets(chunk: &Chunk, first: usize) -> Option<Vec<usize>> {
    let n = chunk.refs().len();
    let mut doc = pdf_writer::Pdf::new();
    doc.extend(chunk);
    let doc = doc.finish();
    const START: &[u8] = b"startxref\n";
    let at = doc.windows(START.len()).rposition(|w| w == START)? + START.len();
    let digits = |b: &[u8]| -> Option<usize> { std::str::from_utf8(b).ok()?.trim().parse().ok() };
    let end = doc[at..].iter().position(|&b| b == b'\n')?;
    let table = digits(&doc[at..at + end])?;
    let head = table.checked_sub(chunk.len())?;
    let rows = table + doc.get(table..)?.iter().skip(5).position(|&b| b == b'\n')? + 6;
    (first..first + n)
        .map(|id| {
            let row = doc.get(rows + 20 * id..rows + 20 * id + 10)?;
            digits(row)?.checked_sub(head)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_offset_is_where_its_object_starts() {
        let mut chunk = Chunk::new();
        chunk.indirect(Ref::new(7)).primitive(1);
        chunk.stream(Ref::new(8), b"endobj 9 0 obj");
        chunk.indirect(Ref::new(9)).primitive(Ref::new(7));
        let offsets = offsets(&chunk, 7).unwrap();
        assert_eq!(offsets.len(), 3);
        for (k, &o) in offsets.iter().enumerate() {
            let head = format!("{} 0 obj", 7 + k);
            assert!(
                chunk.as_bytes()[o..].starts_with(head.as_bytes()),
                "object {}",
                7 + k
            );
        }
    }

    #[test]
    fn a_document_with_optional_content_copies_no_page() {
        let sizes = [(200, 100), (100, 300)];
        let plain = Pdf::new(crate::fixture::pages(&sizes)).unwrap();
        let forms = copy(&plain, 0..2, 2, 5).unwrap().forms;
        assert!(forms.iter().all(Option::is_some), "{forms:?}");
        let layered = Pdf::new(crate::fixture::layered(&sizes)).unwrap();
        assert_eq!(
            copy(&layered, 0..2, 2, 5).unwrap(),
            Copied {
                forms: vec![None, None],
                ..Copied::default()
            },
            "no object copied, both pages left to draw"
        );
        let repaired = Pdf::new(crate::fixture::untrailed(&crate::fixture::layered(&sizes)));
        let repaired = repaired.unwrap();
        assert!(!repaired.xref().has_optional_content_groups());
        let forms = copy(&repaired, 0..2, 2, 5).unwrap().forms;
        assert_eq!(forms, vec![None, None], "a repaired file keeps its layers");
    }
}
