use super::*;
use flate2::read::ZlibDecoder;
use reprisekit::raster::Rect;
use reprisekit::text::EmbedFace;
use reprisekit::theme::Color;
use std::io::Read;
use std::rc::Rc;
use std::sync::Arc;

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
fn a_document_past_ten_digit_offsets_fails_as_too_large() {
    let mut w = Writer::new();
    w.at = LAST_OFFSET - 100;
    assert!(w.page(&page(&Canvas::new(4, 3))));
    assert!(w.failed());
    let err = w.finish().unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::FileTooLarge);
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
    run_at(file, 0, text)
}

/// `text` in face `index` of `file`, as [`run_in`] lays it out.
fn run_at(file: &std::path::Path, index: u32, text: &str) -> TextRun {
    let face = reprisekit::text::TextRenderer::from_file(file, index).unwrap();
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
fn glyphs_a_later_page_adds_follow_the_earlier_ones_in_the_subset() {
    let (one, tw) = (noto_run("one"), noto_run("tw"));
    let doc = read::Pdf::parse(&write(&[
        text_page(vec![one.clone()]),
        text_page(vec![tw.clone()]),
    ]));
    let type0 = doc.dict(doc.fonts(doc.pages()[0])["F0"]);
    let cid = read::Pdf::reference(type0, "/DescendantFonts").unwrap();
    let desc = read::Pdf::reference(doc.dict(cid), "/FontDescriptor").unwrap();
    let file = read::Pdf::reference(doc.dict(desc), "/FontFile2").unwrap();
    let face = EmbedFace::new(Rc::new(doc.data(file).to_vec()), 0).expect("the subset opens");
    let source = embed_face(&noto());
    let want: Vec<_> = (one.glyphs.iter().chain(&tw.glyphs))
        .map(|g| source.advance(g.gid.into()))
        .collect();
    let got: Vec<_> = (1..=5).map(|i| face.advance(i)).collect();
    assert_eq!(got, want, "o, n, e, then t, w");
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
    let (_, names_end) = cff_index(cff, usize::from(cff[2]));
    let (top, _) = cff_index(cff, names_end);
    assert!(
        first_operator(&cff[top]) == [12, 30],
        "its Top DICT opens with ROS, so its CIDs are the glyph numbers the text uses"
    );
    let face = EmbedFace::new(Rc::new(cff.to_vec()), 0).expect("the CFF opens");
    let source = embed_face(&file);
    let c = run_in(&file, "C").glyphs[0].gid;
    assert_eq!(
        face.advance(1),
        source.advance(c.into()),
        "glyph 1 is the C"
    );
}

/// The first operator of a CFF DICT, past its operands: one byte, or two after 12.
fn first_operator(dict: &[u8]) -> &[u8] {
    let mut i = 0;
    loop {
        match dict[i] {
            12 => return &dict[i..i + 2],
            0..=21 => return &dict[i..i + 1],
            28 => i += 3,
            29 => i += 5,
            30 => {
                i += 1;
                while dict[i] & 0x0F != 0x0F && dict[i] >> 4 != 0x0F {
                    i += 1;
                }
                i += 1;
            }
            32..=246 => i += 1,
            _ => i += 2,
        }
    }
}

/// The first entry of the CFF INDEX at `at`, and where the INDEX ends.
fn cff_index(cff: &[u8], at: usize) -> (std::ops::Range<usize>, usize) {
    let count = usize::from(u16::from_be_bytes([cff[at], cff[at + 1]]));
    let size = usize::from(cff[at + 2]);
    let offset =
        |i: usize| (0..size).fold(0, |n, b| n << 8 | usize::from(cff[at + 3 + i * size + b]));
    let data = at + 3 + (count + 1) * size - 1;
    (data + offset(0)..data + offset(1), data + offset(count))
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
    let doc = read::Pdf::parse(&w.finish().unwrap());
    let runs: Vec<_> = doc.pages().iter().map(|&p| doc.runs(p)).collect();
    assert_eq!(runs, vec![vec!["a"], vec!["a"]]);
}

/// Copies of variable fonts holding only the outlines of "Café ő": Cantarell's (CFF2) and
/// Adwaita Sans (glyf with gvar), kept with reprisekit's test fixtures.
fn variable_font(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../reprisekit/tests/fixtures/fonts")
        .join(name)
}

fn cantarell() -> std::path::PathBuf {
    variable_font("Cantarell-VF-test.otf")
}

/// The named instances Bold, as fontconfig numbers the faces.
const CANTARELL_BOLD: u32 = 4 << 16;
const ADWAITA_SANS_BOLD: u32 = 7 << 16;

/// The widths a Type 3 font's /Widths holds.
fn widths(font: &str) -> Vec<f64> {
    let w = &font[font.find("/Widths [").unwrap() + 9..];
    let w = &w[..w.find(']').unwrap()];
    w.split(' ').map(|n| n.parse().unwrap()).collect()
}

/// " Café ő" in the default and Bold instances of `file` prints as Type 3 text, each
/// instance's glyphs drawn from its own outlines. The space comes first, so the first glyph the
/// font loads is empty.
fn prints_both_instances(file: &std::path::Path, bold: u32) {
    let text = " Café ő";
    let pdf = write(&[text_page(vec![
        run_at(file, 0, text),
        run_at(file, bold, text),
    ])]);
    let doc = read::Pdf::parse(&pdf);
    let page = doc.pages()[0];
    assert_eq!(doc.runs(page), vec![text, text]);
    let content = doc.content(page);
    assert!(content.contains("/F0 10 Tf") && content.contains("/F1 10 Tf"));
    let fonts = doc.fonts(page);
    let (regular, bold) = (doc.dict(fonts["F0"]), doc.dict(fonts["F1"]));
    assert!(regular.contains("/Subtype /Type3"), "{regular}");
    assert!(regular.contains("/FontMatrix [0.001 0 0 0.001 0 0]"));
    let proc = |font: &str, glyph: &str| {
        let id = read::Pdf::reference(font, glyph).unwrap();
        String::from_utf8_lossy(doc.data(id)).into_owned()
    };
    assert!(
        proc(regular, "/g0").ends_with(" 0 0 0 0 0 d1\n"),
        "a space draws nothing"
    );
    assert_ne!(
        proc(bold, "/g1"),
        proc(regular, "/g1"),
        "Bold draws its own C"
    );
    assert_ne!(widths(bold), widths(regular), "and its own advances");
    let c = proc(regular, "/g1");
    assert!(c.starts_with(&format!("{} 0 ", widths(regular)[1])), "{c}");
    assert!(
        c.contains(" d1\n") && c.contains(" m\n") && c.ends_with("h f\n"),
        "{c}"
    );
}

#[test]
fn a_cff2_variable_font_s_text_prints_as_type3_glyphs_of_the_instance_drawn() {
    prints_both_instances(&cantarell(), CANTARELL_BOLD);
}

#[test]
fn a_glyf_variable_font_s_text_prints_as_type3_glyphs_of_the_instance_drawn() {
    prints_both_instances(&variable_font("AdwaitaSans-VF-test.ttf"), ADWAITA_SANS_BOLD);
}

#[test]
fn a_variable_font_s_glyphs_past_256_go_to_a_second_type3_font() {
    let mut run = run_at(&cantarell(), 0, "C");
    let one = run.glyphs[0].clone();
    run.glyphs = (0..300)
        .map(|gid| Glyph {
            gid,
            x: one.x + f64::from(gid),
            ..one.clone()
        })
        .collect();
    let pdf = write(&[text_page(vec![run])]);
    let doc = read::Pdf::parse(&pdf);
    let page = doc.pages()[0];
    let fonts = doc.fonts(page);
    let names: std::collections::BTreeSet<_> = fonts.keys().map(String::as_str).collect();
    assert_eq!(names, ["F0", "F0-1"].into());
    let second = doc.dict(fonts["F0-1"]);
    assert!(
        second.contains("/LastChar 43 "),
        "glyphs 256 to 299: {second}"
    );
    let content = doc.content(page);
    assert!(
        content.contains("<FF>") && content.contains("/F0-1 10 Tf"),
        "{content}"
    );
    assert_eq!(doc.runs(page), vec!["C".repeat(300)]);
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
    assert!(
        pdf.starts_with(b"%PDF-1.5\n"),
        "marked content needs PDF 1.5"
    );
}

#[test]
fn a_further_glyph_of_a_letter_adds_no_text_where_it_later_stands_for_a_character() {
    let mut run = noto_run("abb");
    run.glyphs[1].text = String::new();
    let pdf = write(&[text_page(vec![run])]);
    let doc = read::Pdf::parse(&pdf);
    let page = doc.pages()[0];
    let content = doc.content(page);
    assert_eq!(content.matches("/ActualText <FEFF>").count(), 1);
    assert_eq!(doc.runs(page), vec!["ab"]);
}

#[test]
fn a_to_unicode_map_of_more_than_a_hundred_glyphs_reads_back_whole() {
    let text: String = ('!'..='~').chain('\u{c0}'..='\u{17f}').collect();
    assert!(text.chars().count() > 200);
    let pdf = write(&[text_page(vec![noto_run(&text)])]);
    let doc = read::Pdf::parse(&pdf);
    assert_eq!(doc.runs(doc.pages()[0]), vec![text]);
}

/// A form object and a stream it draws from, numbered from `first`, as a copier hands them over.
fn copied(first: usize) -> Copied {
    let form = format!(
        "{first} 0 obj\n<< /Type /XObject /Subtype /Form /BBox [0 0 72 36] \
         /Resources << /XObject << /X {} 0 R >> >> /Length 7 >>\nstream\n/X Do  \nendstream\nendobj\n",
        first + 1
    );
    let image = format!(
        "{} 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n",
        first + 1
    );
    Copied {
        offsets: vec![0, form.len()],
        bytes: [form, image].concat().into_bytes(),
        forms: vec![
            None,
            Some(Form {
                id: first,
                size: (72.0, 36.0),
            }),
        ],
    }
}

fn form_page(form: Form, turns: u8) -> Page {
    Page {
        size: (595.28, 841.89),
        content: Content::Form {
            form,
            at: [100.0, 50.0, 144.0, 72.0],
            turns,
        },
    }
}

#[test]
fn copied_objects_sit_where_the_table_says_and_a_page_draws_its_form() {
    let mut w = Writer::new();
    let mut given = 0;
    let forms = w.copy(|first| {
        given = first;
        Some(copied(first))
    });
    assert_eq!(given, 3, "numbered after the catalog and the page tree");
    let form = Form {
        id: 3,
        size: (72.0, 36.0),
    };
    assert_eq!(forms, [None, Some(form)]);
    assert!(w.page(&form_page(form, 0)));
    let pdf = w.finish().unwrap();
    let text = String::from_utf8_lossy(&pdf).into_owned();
    let xref: usize = text
        .rsplit("startxref\n")
        .next()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let table = std::str::from_utf8(&pdf[xref..]).expect("the table is text");
    for (n, line) in table.lines().skip(3).take(6).enumerate() {
        let at: usize = line[..10].parse().unwrap();
        assert!(
            pdf[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()),
            "object {}",
            n + 1
        );
    }
    let read = read::Pdf::parse(&pdf);
    let page = read.pages()[0];
    assert!(
        read.dict(page).contains("/XObject << /Fm0 3 0 R >>"),
        "{}",
        read.dict(page)
    );
    assert_eq!(
        read.content(page),
        "q 100 719.89 144 72 re W n 2 0 0 2 100 719.89 cm /Fm0 Do Q",
        "clipped to its place, drawn twice its size there"
    );
}

#[test]
fn copied_objects_not_where_they_say_write_nothing_and_their_form_is_refused() {
    let mut w = Writer::new();
    let at = w.at;
    let forms = w.copy(|first| {
        let mut c = copied(first);
        c.offsets[1] -= 1;
        Some(c)
    });
    assert!(forms.is_empty());
    assert_eq!(w.at, at, "nothing written");
    let form = Form {
        id: 3,
        size: (72.0, 36.0),
    };
    assert!(!w.page(&form_page(form, 0)), "a form never copied");
}

#[test]
fn a_turned_form_puts_its_top_left_where_the_turn_takes_it() {
    let at = [10.0, 20.0, 40.0, 80.0];
    let maps =
        |m: [f64; 6], (u, v): (f64, f64)| (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
    let (top_left, bottom_right) = ((0.0, 200.0), (100.0, 0.0));
    let cases = [
        (0, (10.0, 100.0), (50.0, 20.0)),
        (1, (50.0, 100.0), (10.0, 20.0)),
        (2, (50.0, 20.0), (10.0, 100.0)),
        (3, (10.0, 20.0), (50.0, 100.0)),
    ];
    for (turns, tl, br) in cases {
        let m = placed((100.0, 200.0), at, turns);
        assert_eq!(maps(m, top_left), tl, "turns {turns}: top left");
        assert_eq!(maps(m, bottom_right), br, "turns {turns}: bottom right");
    }
}

#[test]
fn a_jpeg_page_holds_the_file_as_it_is() {
    let file = Arc::new(b"\xFF\xD8not decoded here\xFF\xD9".to_vec());
    let jpeg = Jpeg {
        data: file.clone(),
        width: 6,
        height: 2,
        gray: false,
        mirror: false,
        turns: 0,
    };
    let pdf = write(&[Page {
        size: (595.28, 841.89),
        content: Content::Jpeg {
            jpeg,
            at: [56.69, 70.87, 481.89, 160.63],
            turns: 0,
        },
    }]);
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains(
        "/Width 6 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode \
         /Length 20 >>\nstream\n\u{FFFD}\u{FFFD}not decoded here"
    ));
    assert!(find(&pdf, &file).is_some());
    assert!(text.contains("q 481.89 0 0 160.63 56.69 610.39 cm /Im0 Do Q"));
}

/// Where each stored pixel of a 3 x 2 picture lands on the page through [`faced`], against
/// where the picture decoder's Exif facing and then the view's turns put it.
#[test]
fn a_faced_jpeg_draws_each_pixel_where_the_decoder_shows_it() {
    let (w, h) = (3u32, 2u32);
    let stored = image::GrayImage::from_fn(w, h, |x, y| image::Luma([(y * w + x) as u8]));
    for exif in 1..=8u8 {
        let (mirror, turns) = jpeg::facing(exif);
        for view in 0..4u8 {
            let mut shown = image::DynamicImage::ImageLuma8(stored.clone());
            shown.apply_orientation(image::metadata::Orientation::from_exif(exif).unwrap());
            for _ in 0..view {
                shown = shown.rotate90();
            }
            let shown = shown.to_luma8();
            let (sw, sh) = shown.dimensions();
            let at = [10.0, 20.0, f64::from(sw) * 4.0, f64::from(sh) * 4.0];
            let [a, b, c, d, e, f] = faced(mirror, at, turns + view);
            for (ux, uy, p) in shown.enumerate_pixels() {
                let (sx, sy) = (u32::from(p.0[0]) % w, u32::from(p.0[0]) / w);
                let u = (f64::from(sx) + 0.5) / f64::from(w);
                let v = 1.0 - (f64::from(sy) + 0.5) / f64::from(h);
                let got = (u * a + v * c + e, u * b + v * d + f);
                let want = (
                    at[0] + (f64::from(ux) + 0.5) * 4.0,
                    at[1] + at[3] - (f64::from(uy) + 0.5) * 4.0,
                );
                assert!(
                    (got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9,
                    "Orientation {exif}, {view} turns: stored ({sx}, {sy}) at {got:?}, want {want:?}"
                );
            }
        }
    }
}
