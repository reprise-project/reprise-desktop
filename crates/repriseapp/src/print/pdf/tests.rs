use super::*;
use flate2::read::ZlibDecoder;
use reprisekit::raster::Rect;
use reprisekit::text::EmbedFace;
use reprisekit::theme::Color;
use std::io::Read;
use std::rc::Rc;

fn page(c: &Canvas) -> Page {
    Page {
        size: (595.28, 841.89),
        content: Content::Picture {
            image: Image::from_canvas(c),
            at: [56.69, 70.87, 481.89, 700.15],
        },
    }
}

fn inflate(img: &Image) -> Vec<u8> {
    let mut got = Vec::new();
    ZlibDecoder::new(&img.deflated[..])
        .read_to_end(&mut got)
        .unwrap();
    got
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[test]
fn every_object_sits_where_the_cross_reference_table_says() {
    let c = Canvas::new(4, 3);
    let pdf = write(&[page(&c), text_page(vec![noto_run("ab")]), page(&c)]);
    let tail = String::from_utf8_lossy(&pdf[pdf.len() - 64..]).into_owned();
    let xref: usize = tail
        .rsplit("startxref\n")
        .next()
        .and_then(|t| t.lines().next())
        .and_then(|n| n.parse().ok())
        .expect("startxref names the table");
    let table = std::str::from_utf8(&pdf[xref..]).expect("the table is text");
    assert!(
        table.starts_with("xref\n0 16\n"),
        "the catalog, the page tree, 3 objects a page and 4 more for the font: {table}"
    );
    for (n, line) in table.lines().skip(3).take(15).enumerate() {
        let at: usize = line[..10].parse().unwrap();
        assert!(
            pdf[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()),
            "object {} at {at}",
            n + 1
        );
    }
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Count 3"));
    assert!(text.contains("/MediaBox [0 0 595.28 841.89]"));
}

#[test]
fn a_picture_lands_at_its_place_from_the_page_top() {
    let pdf = write(&[page(&Canvas::new(2, 2))]);
    let text = String::from_utf8_lossy(&pdf);
    assert!(
        text.contains("q 481.89 0 0 700.15 56.69 70.87 cm /Im0 Do Q"),
        "y is 841.89 - 70.87 - 700.15 from the bottom"
    );
}

#[test]
fn grey_ink_is_one_byte_a_pixel_over_white_and_colour_three() {
    let mut c = Canvas::new(2, 1);
    c.fill_rect(Rect::new(0, 0, 1, 1), Color::rgb(0, 0, 0));
    let img = Image::from_canvas(&c);
    assert!(img.gray);
    assert_eq!(inflate(&img), vec![0, 255], "the clear pixel is paper");
    c.fill_rect(Rect::new(1, 0, 1, 1), Color::rgb(200, 0, 0));
    let img = Image::from_canvas(&c);
    assert!(!img.gray);
    assert_eq!(inflate(&img), vec![0, 0, 0, 200, 0, 0]);
}

#[test]
fn the_picture_stream_inflates_back_to_its_samples() {
    let mut c = Canvas::new(3, 2);
    c.fill_rect(Rect::new(1, 0, 1, 2), Color::rgb(0, 0, 0));
    let pdf = write(&[page(&c)]);
    let dict = find(&pdf, b"/Subtype /Image").unwrap();
    let start = dict + find(&pdf[dict..], b"stream\n").unwrap() + 7;
    let end = start + find(&pdf[start..], b"\nendstream").unwrap();
    let mut got = Vec::new();
    ZlibDecoder::new(&pdf[start..end])
        .read_to_end(&mut got)
        .unwrap();
    assert_eq!(got, vec![255, 0, 255, 255, 0, 255]);
}

/// `text` in face 0 of `file` at 10 pt from x 50, y 100, as the print path lays it out.
fn run_in(file: &std::path::Path, text: &str) -> TextRun {
    let face = reprisekit::text::TextRenderer::from_file(file, 0).unwrap();
    let rect = Rect::new(0, 0, 10_000, 60);
    let run = (face.outlines(rect, text, false, reprisekit::text::Align::Left, 42)).unwrap();
    TextRun {
        clip: [0.0, 0.0, 595.0, 842.0],
        baseline: 100.0,
        size: 10.0,
        slant: 0.0,
        glyphs: (run.glyphs.into_iter())
            .map(|g| Glyph {
                x: 50.0 + f64::from(g.pen) * 10.0 / 42.0,
                gid: g.gid as u16,
                text: text[g.bytes].into(),
                face: g.face,
            })
            .collect(),
    }
}

fn noto() -> std::path::PathBuf {
    reprisekit::pins::fonts().join("NotoSans-Regular.ttf")
}

fn noto_run(text: &str) -> TextRun {
    run_in(&noto(), text)
}

fn embed_face(file: &std::path::Path) -> EmbedFace {
    EmbedFace::new(Rc::new(std::fs::read(file).unwrap()), 0).unwrap()
}

fn text_page(runs: Vec<TextRun>) -> Page {
    Page {
        size: (595.0, 842.0),
        content: Content::Text(runs),
    }
}

#[test]
fn a_text_page_reads_back_through_its_to_unicode_map() {
    let pdf = write(&[text_page(vec![
        noto_run("Héllo ő wörld"),
        noto_run("a\u{2013}b"),
    ])]);
    let doc = read::Pdf::parse(&pdf);
    let page = doc.pages()[0];
    assert_eq!(doc.runs(page), vec!["Héllo ő wörld", "a\u{2013}b"]);
    let fonts = doc.fonts(page);
    assert_eq!(fonts.len(), 1, "one face, one font");
    let type0 = doc.dict(fonts["F0"]);
    assert!(type0.contains("/Subtype /Type0") && type0.contains("/Encoding /Identity-H"));
    assert!(type0.contains("+NotoSans-Regular"), "{type0}");
    assert!(!doc.content(page).contains("Do"), "no picture");
}

#[test]
fn the_embedded_subset_is_a_font_with_the_used_glyphs_only() {
    let pdf = write(&[text_page(vec![noto_run("abcabc")])]);
    let doc = read::Pdf::parse(&pdf);
    let type0 = doc.dict(doc.fonts(doc.pages()[0])["F0"]);
    let cid = read::Pdf::reference(type0, "/DescendantFonts").unwrap();
    let desc = read::Pdf::reference(doc.dict(cid), "/FontDescriptor").unwrap();
    let file = read::Pdf::reference(doc.dict(desc), "/FontFile2").unwrap();
    let subset = doc.data(file);
    let whole = std::fs::read(reprisekit::pins::fonts().join("NotoSans-Regular.ttf")).unwrap();
    assert!(
        subset.len() * 20 < whole.len(),
        "{} of {} bytes",
        subset.len(),
        whole.len()
    );
    let face = EmbedFace::new(Rc::new(subset.to_vec()), 0).expect("the subset opens");
    let source = embed_face(&noto());
    let a = noto_run("a").glyphs[0].gid;
    assert_eq!(
        face.advance(1),
        source.advance(a.into()),
        "glyph 1 is the a"
    );
    assert_eq!(face.advance(4), None, "a notdef and three glyphs");
    assert!(doc.dict(cid).contains("/W [0 ["), "{}", doc.dict(cid));
}

#[test]
fn a_glyph_off_its_natural_advance_moves_by_a_tj_adjustment() {
    let mut natural = noto_run("ab");
    let face = embed_face(&noto());
    let a = face.advance(natural.glyphs[0].gid.into()).unwrap() as f64;
    natural.glyphs[1].x = natural.glyphs[0].x + a * 10.0 / f64::from(face.units_per_em());
    let pdf = write(&[text_page(vec![natural.clone()])]);
    let content = read::Pdf::parse(&pdf).content(3);
    assert!(content.contains("[<0001><0002>] TJ"), "{content}");
    let mut moved = natural;
    moved.glyphs[1].x += 1.0;
    let pdf = write(&[text_page(vec![moved])]);
    let content = read::Pdf::parse(&pdf).content(3);
    assert!(
        content.contains("[<0001> -100<0002>] TJ"),
        "1 pt at 10 pt is 100 thousandths: {content}"
    );
}

#[test]
fn a_face_on_two_pages_embeds_once_and_each_page_names_it() {
    let pdf = write(&[
        text_page(vec![noto_run("one")]),
        text_page(vec![noto_run("two")]),
    ]);
    let doc = read::Pdf::parse(&pdf);
    let fonts: Vec<_> = doc.pages().iter().map(|&p| doc.fonts(p)["F0"]).collect();
    assert_eq!(fonts[0], fonts[1]);
    assert_eq!(
        String::from_utf8_lossy(&pdf).matches("/FontFile2").count(),
        1
    );
    assert_eq!(doc.runs(doc.pages()[1]), vec!["two"]);
}

#[test]
fn a_cff_font_embeds_its_cid_keyed_cff_table() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/print/testdata/NotoSansCFF-test.otf");
    let pdf = write(&[text_page(vec![run_in(&file, "Café ő")])]);
    let doc = read::Pdf::parse(&pdf);
    let page = doc.pages()[0];
    assert_eq!(doc.runs(page), vec!["Café ő"]);
    let type0 = doc.dict(doc.fonts(page)["F0"]);
    let cid = read::Pdf::reference(type0, "/DescendantFonts").unwrap();
    assert!(
        doc.dict(cid).contains("/Subtype /CIDFontType0 "),
        "{}",
        doc.dict(cid)
    );
    assert!(!doc.dict(cid).contains("CIDToGIDMap"));
    let desc = read::Pdf::reference(doc.dict(cid), "/FontDescriptor").unwrap();
    let file3 = read::Pdf::reference(doc.dict(desc), "/FontFile3").unwrap();
    assert!(
        doc.dict(file3).contains("/Subtype /CIDFontType0C"),
        "{}",
        doc.dict(file3)
    );
    let cff = doc.data(file3);
    assert_eq!(cff[0], 1, "a bare CFF table, version 1");
    let face = EmbedFace::new(Rc::new(cff.to_vec()), 0).expect("the CFF opens");
    let source = embed_face(&file);
    let c = run_in(&file, "C").glyphs[0].gid;
    assert_eq!(
        face.advance(1),
        source.advance(c.into()),
        "glyph 1 is the C"
    );
}

/// A copy of Noto Sans whose glyph `gid` has its outline's end past the glyph table.
fn with_broken_glyph(gid: u16) -> tempfile::TempDir {
    let mut data = std::fs::read(noto()).unwrap();
    let offset = |tag: &[u8; 4]| {
        let t = font::table(&data, 0, tag).unwrap();
        t.as_ptr() as usize - data.as_ptr() as usize
    };
    let long = font::table(&data, 0, b"head").unwrap()[51] == 1;
    let loca = offset(b"loca");
    let next = usize::from(gid) + 1;
    match long {
        true => data[loca + 4 * next..loca + 4 * next + 4].copy_from_slice(&[0xFF; 4]),
        false => data[loca + 2 * next..loca + 2 * next + 2].copy_from_slice(&[0xFF; 2]),
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("broken.ttf"), data).unwrap();
    dir
}

#[test]
fn a_page_whose_glyph_cannot_subset_is_refused_and_adds_nothing() {
    let b = noto_run("b").glyphs[0].gid;
    let dir = with_broken_glyph(b);
    let file = dir.path().join("broken.ttf");
    let mut ab = noto_run("ab");
    let mut a = noto_run("a");
    for g in ab.glyphs.iter_mut().chain(&mut a.glyphs) {
        g.face = (file.clone(), 0);
    }
    let mut w = Writer::new();
    assert!(w.page(&text_page(vec![a.clone()])), "an a subsets");
    assert!(!w.page(&text_page(vec![ab])), "a b does not");
    assert!(w.page(&text_page(vec![a])));
    let doc = read::Pdf::parse(&w.finish());
    let runs: Vec<_> = doc.pages().iter().map(|&p| doc.runs(p)).collect();
    assert_eq!(runs, vec![vec!["a"], vec!["a"]]);
}

#[test]
fn a_named_instance_of_a_variable_font_is_refused() {
    let mut run = noto_run("a");
    run.glyphs[0].face.1 = 1 << 16;
    let mut w = Writer::new();
    assert!(!w.page(&text_page(vec![run])));
    assert!(w.page(&text_page(vec![noto_run("a")])));
}

#[test]
fn a_glyph_standing_for_other_text_than_its_first_reads_through_actual_text() {
    let mut run = noto_run("aa");
    run.glyphs[1].text = "\u{e1}".into();
    let pdf = write(&[text_page(vec![run])]);
    let doc = read::Pdf::parse(&pdf);
    let page = doc.pages()[0];
    assert!(
        doc.content(page)
            .contains("/Span << /ActualText <FEFF00E1> >> BDC [<0001>] TJ EMC")
    );
    assert_eq!(doc.runs(page), vec!["a\u{e1}"]);
}

#[test]
fn a_to_unicode_map_of_more_than_a_hundred_glyphs_reads_back_whole() {
    let text: String = ('!'..='~').chain('\u{c0}'..='\u{17f}').collect();
    assert!(text.chars().count() > 200);
    let pdf = write(&[text_page(vec![noto_run(&text)])]);
    let doc = read::Pdf::parse(&pdf);
    assert_eq!(doc.runs(doc.pages()[0]), vec![text]);
}
