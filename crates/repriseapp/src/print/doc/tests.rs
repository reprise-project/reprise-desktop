use super::*;
use reprisekit::controls::pagesetup::{MM, PAPERS, Scaling};
use std::cell::Cell;

thread_local! {
    /// Raw pages alive now, and the most alive at once.
    pub(super) static LIVE: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

fn a4(margin: i32) -> PageSetup {
    PageSetup {
        margins: [margin; 4],
        ..PageSetup::on(&PAPERS[4])
    }
}

fn mono(pt: u32) -> TextFont {
    TextFont {
        family: String::new(),
        bold: false,
        italic: false,
        pt,
    }
}

/// A raster page's picture and its place.
fn picture(p: &pdf::Page) -> (&pdf::Image, [f64; 4]) {
    match &p.content {
        pdf::Content::Picture { image, at } => (image, *at),
        _ => panic!("a picture page"),
    }
}

fn text(p: &pdf::Page) -> &[pdf::TextRun] {
    match &p.content {
        pdf::Content::Text(runs) => runs,
        _ => panic!("a text page"),
    }
}

/// `line` with each tab out to the next 8th column, as a row prints.
fn expand(line: &str) -> String {
    line.chars().fold(String::new(), |mut out, c| {
        match c {
            '\t' => out.extend(std::iter::repeat_n(' ', 8 - out.chars().count() % 8)),
            c => out.push(c),
        }
        out
    })
}

#[test]
fn a_long_text_prints_as_glyphs_and_draws_no_page() {
    reprisekit::pins::fonts();
    let s = PageSetup {
        margins: [92 * MM, 93 * MM, 136 * MM, 136 * MM],
        ..PageSetup::on(&PAPERS[4])
    };
    assert!(s.fits(), "a 25 mm square body");
    let lines: Vec<String> = (0..200).map(|i| format!("line {i}")).collect();
    let laid = Laid::new(
        Doc::Text {
            font: mono(10),
            lines,
        },
        s,
        "notes.txt",
    );
    assert!(laid.pages() > 20, "{} pages", laid.pages());
    LIVE.with(|l| l.set((0, 0)));
    let mut w = pdf::Writer::new();
    let mut n = 0;
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            n += 1;
            assert!(!text(&p).is_empty());
            w.page(&p)
        },
    );
    assert_eq!(n, laid.pages());
    assert_eq!(LIVE.with(Cell::get), (0, 0), "no page drawn");
    assert!(w.finish().unwrap().starts_with(b"%PDF-1.5"));
}

#[test]
fn a_printed_text_reads_back_page_by_page_as_its_rows_header_and_footer() {
    reprisekit::pins::fonts();
    let lines: Vec<String> = (0..150)
        .map(|i| format!("{i}\tline \u{e9} \u{151} of the notes"))
        .collect();
    let s = PageSetup {
        header: "&f".into(),
        footer: "Page &p".into(),
        ..a4(20 * MM)
    };
    let laid = Laid::new(
        Doc::Text {
            font: mono(12),
            lines: lines.clone(),
        },
        s,
        "notes.txt",
    );
    assert!(laid.pages() >= 3, "{} pages", laid.pages());
    let mut pages = Vec::new();
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            pages.push(p);
            true
        },
    );
    let pdf = pdf::write(&pages);
    let doc = pdf::read::Pdf::parse(&pdf);
    assert_eq!(doc.pages().len(), laid.rows.len());
    for (i, (&page, rows)) in doc.pages().iter().zip(&laid.rows).enumerate() {
        let mut want: Vec<String> = (rows.iter())
            .map(|r| expand(&lines[r.line][r.start..r.end]))
            .collect();
        want.push("notes.txt".into());
        want.push(format!("Page {}", i + 1));
        assert_eq!(doc.runs(page), want, "page {}", i + 1);
    }
    assert!(String::from_utf8_lossy(&pdf).contains("/FontFile2"));
}

#[test]
fn a_page_with_a_colour_emoji_prints_as_a_picture_and_the_others_as_glyphs() {
    reprisekit::pins::fonts();
    let mut lines = vec!["x".to_string(); 60];
    lines.push("party \u{1F389}".into());
    let laid = Laid::new(
        Doc::Text {
            font: mono(12),
            lines,
        },
        a4(25 * MM),
        "notes.txt",
    );
    assert_eq!(laid.pages(), 2);
    let mut pages = Vec::new();
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            pages.push(p);
            true
        },
    );
    assert_eq!(text(&pages[0]).len(), laid.rows[0].len());
    let (image, at) = picture(&pages[1]);
    assert_eq!((image.width, image.height), (1890, 2917));
    assert!((at[0] - 70.866).abs() < 0.01, "the body starts 25 mm in");
}

#[test]
fn a_text_wraps_between_the_margins_and_a_range_draws_only_its_pages() {
    let s = a4(25 * MM);
    assert_eq!(body_px(&s), (1890, 2917), "160 x 247 mm at 300 dpi");
    let per_page = (2917 / (12 * DPI / 72)) as usize;
    let lines = vec!["x".to_string(); per_page + 1];
    let laid = Laid::new(
        Doc::Text {
            font: mono(12),
            lines,
        },
        s,
        "notes.txt",
    );
    assert_eq!(laid.pages(), 2);
    let mut pages = Vec::new();
    laid.render(
        Range::Pages(2, 2),
        &Copies::new(),
        || true,
        |p| {
            pages.push(p);
            true
        },
    );
    assert_eq!(pages.len(), 1);
    let p = &pages[0];
    assert!((p.size.0 - 595.28).abs() < 0.01 && (p.size.1 - 841.89).abs() < 0.01);
    let runs = text(p);
    assert_eq!(runs.len(), laid.rows[1].len(), "a run a row");
    let run = &runs[0];
    let [x, y, w, h] = run.clip;
    assert!((x - 70.866).abs() < 0.01, "the body starts 25 mm in");
    assert!((w - 453.54).abs() < 0.1, "160 mm wide");
    assert!(
        (y - 70.866).abs() < 0.01,
        "a row's ink is cut at the body's top"
    );
    assert!((h - 700.08).abs() < 0.01, "and at its bottom, 2917 px down");
    assert!(run.glyphs[0].x >= x && run.glyphs[0].text == "x");
}

#[test]
fn a_header_or_footer_prints_the_strip_between_the_side_margins_top_to_bottom() {
    let s = PageSetup {
        footer: "Page &p".into(),
        ..a4(25 * MM)
    };
    assert_eq!(
        frame_px(&s),
        Frame {
            width: 1890,
            height: 3508,
            top: 295,
            bottom: 3508 - 295 - 2917,
        },
        "297 mm tall, the text's 247 mm 25 mm down"
    );
    let laid = Laid::new(
        Doc::Text {
            font: mono(12),
            lines: vec!["x".into()],
        },
        s,
        "notes.txt",
    );
    let mut pages = Vec::new();
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            pages.push(p);
            true
        },
    );
    let [row, footer] = text(&pages[0]) else {
        panic!("a row and the footer");
    };
    let [x, y, _, h] = row.clip;
    assert!((x - 70.866).abs() < 0.01 && y == 0.0 && (h - 841.89).abs() < 0.1);
    let [x, y, w, h] = footer.clip;
    assert!((x + w / 2.0 - 297.64).abs() < 1.0, "centred across");
    assert!(
        y > 841.89 - 70.866 && y + h < 841.89,
        "in the bottom margin"
    );
    let shown: String = footer.glyphs.iter().map(|g| g.text.as_str()).collect();
    assert_eq!(shown, "Page 1");
}

#[test]
fn a_large_picture_is_drawn_at_300_dpi_of_its_place_and_a_small_one_at_its_own_size() {
    let s = a4(25 * MM);
    let drawn = |size| fitted(size, picture_place(&s, size, 0, 96));
    assert_eq!(drawn((8000, 2000)), (1890, 472));
    assert_eq!(drawn((40, 10)), (40, 10));
    let laid = Laid::new(
        Doc::Picture {
            picture: Arc::new(Canvas::new(4000, 1000)),
            turns: 1,
            dpi: 96,
            jpeg: None,
        },
        s,
        "notes.txt",
    );
    let mut got = Vec::new();
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            got.push(p);
            true
        },
    );
    let (image, at) = picture(&got[0]);
    assert_eq!(
        (image.width, image.height),
        (729, 2917),
        "turned on its side, fitted to the height"
    );
    let [x, _, w, h] = at;
    assert!((h - points(247 * MM)).abs() < 0.01);
    assert!(
        (x + w / 2.0 - points(21000) / 2.0).abs() < 0.1,
        "centred across"
    );
}

#[test]
fn laying_out_a_large_picture_shrinks_it_and_lets_the_full_one_go() {
    let full = Arc::new(Canvas::new(8000, 2000));
    let laid = Laid::new(
        Doc::Picture {
            picture: full.clone(),
            turns: 0,
            dpi: 96,
            jpeg: None,
        },
        a4(25 * MM),
        "notes.txt",
    );
    assert_eq!(
        Arc::strong_count(&full),
        1,
        "the laid page holds no reference"
    );
    let Doc::Picture { picture, .. } = &laid.doc else {
        panic!("a picture");
    };
    assert_eq!((picture.width, picture.height), (1890, 472));
    let small = Arc::new(Canvas::new(40, 10));
    let laid = Laid::new(
        Doc::Picture {
            picture: small.clone(),
            turns: 1,
            dpi: 96,
            jpeg: None,
        },
        a4(25 * MM),
        "notes.txt",
    );
    let Doc::Picture { picture, .. } = &laid.doc else {
        panic!("a picture");
    };
    assert!(
        Arc::ptr_eq(picture, &small),
        "a small picture is kept as it is"
    );
}

#[test]
fn an_icon_prints_at_its_own_size_unless_page_setup_fits_it() {
    let icon = Arc::new(Canvas::new(48, 48));
    let at = |scaling| {
        let s = PageSetup {
            scaling,
            ..a4(20 * MM)
        };
        let laid = Laid::new(
            Doc::Picture {
                picture: icon.clone(),
                turns: 0,
                dpi: 96,
                jpeg: None,
            },
            s,
            "icon.png",
        );
        let mut got = Vec::new();
        laid.render(
            Range::All,
            &Copies::new(),
            || true,
            |p| {
                got.push(p);
                true
            },
        );
        let (image, at) = picture(&got[0]);
        (at[2], (image.width, image.height))
    };
    let (w, px) = at(Scaling::Actual);
    assert!((w - points(1270)).abs() < 0.01, "12.7 mm wide, not {w} pt");
    assert_eq!(px, (48, 48), "drawn from its own pixels");
    let (w, _) = at(Scaling::Fit);
    assert!(
        (w - points(170 * MM)).abs() < 0.01,
        "fitted between 20 mm margins"
    );
}

#[test]
fn print_preview_inks_every_glyph_print_sets_where_print_sets_it() {
    reprisekit::pins::fonts();
    let lines: Vec<String> = (0..150).map(|i| format!("line {i} of the notes")).collect();
    let s = PageSetup {
        header: "&f".into(),
        footer: "Page &p".into(),
        ..a4(20 * MM)
    };
    let doc = || Doc::Text {
        font: mono(12),
        lines: lines.clone(),
    };
    let laid = Laid::new(doc(), s.clone(), "notes.txt");
    assert!(laid.pages() >= 3, "{} pages", laid.pages());
    let again = Laid::new(doc(), s, "notes.txt");
    assert_eq!(
        again.rows, laid.rows,
        "the same document cuts into the same pages"
    );
    let mut printed = Vec::new();
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            printed.push(p);
            true
        },
    );
    let face = mono(12).load();
    let font_px = mono(12).metrics(&face).font_px;
    let mut previewed = 0;
    for (i, p) in printed.iter().enumerate() {
        let i = i as u32;
        laid.draw(Range::Pages(i + 1, i + 1), |n, c, at| {
            assert_eq!(n, i, "page {i} is the page asked for");
            previewed += 1;
            let px =
                |pt: f64, from: i32| ((pt - points(from)) * f64::from(DPI) / 72.0).round() as i32;
            for run in text(p) {
                let base = px(run.baseline, at.y);
                let shown: String = run.glyphs.iter().map(|g| g.text.as_str()).collect();
                if run.clip[1] == points(at.y) {
                    let first = px(run.glyphs[0].x, at.x);
                    let hook = face.hook_room(&shown, false, font_px, c.width as i32);
                    assert_eq!(first, hook, "page {i}: {shown:?} starts at the body's left");
                }
                for (k, g) in run.glyphs.iter().enumerate() {
                    let x = px(g.x, at.x);
                    let ch = g.text.chars().next().unwrap();
                    let advance = face.advance(ch, false, font_px);
                    if let Some(next) = run.glyphs.get(k + 1) {
                        assert_eq!(px(next.x, at.x) - x, advance, "page {i}: {shown:?} at {k}");
                    }
                    if ch == ' ' {
                        continue;
                    }
                    let inked = (base - 40..base + 12)
                        .any(|y| (x..x + advance).any(|x| !matches!(c.get(x, y), 0 | 0xFFFF_FFFF)));
                    assert!(
                        inked,
                        "page {i}: {ch:?} at {x}, {base} has preview ink in its cell"
                    );
                }
            }
        });
    }
    assert_eq!(previewed, printed.len());
}

#[test]
fn a_document_prints_each_page_on_its_own_sheet_drawn_at_300_dpi_of_its_place() {
    let s = a4(10 * MM);
    assert_eq!(s.scaling, Scaling::Actual);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    let draw: PageDrawer = Arc::new(move |i, size| {
        seen.lock().unwrap().push((i, size));
        (i != 1).then(|| Canvas::new(size.0, size.1))
    });
    let sizes = vec![(144.0, 72.0), (595.0, 842.0), (72.0, 72.0)];
    let laid = Laid::new(
        Doc::Pages {
            sizes,
            draw,
            copy: None,
            protected: false,
        },
        s,
        "a.pdf",
    );
    assert_eq!(laid.pages(), 3);
    let mut got = Vec::new();
    LIVE.with(|l| l.set((0, 0)));
    let blank = laid.render(
        Range::Pages(1, 3),
        &Copies::new(),
        || true,
        |p| {
            got.push(p);
            true
        },
    );
    assert_eq!(blank.blank, [1], "the page not drawn is named");
    assert_eq!(LIVE.with(Cell::get), (0, 1), "one raw page at most");
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked[0], (0, (600, 300)), "2 by 1 inches at 300 dpi");
    assert_eq!(asked[1].0, 1);
    assert!(
        asked[1].1.1 <= 277 * 300 * 10 / 254 + 1,
        "a full page fitted inside the margins"
    );
    let (w, h) = (picture(&got[1]).0.width, picture(&got[1]).0.height);
    assert_eq!((w, h), (1, 1), "a page not drawn prints blank");
    let [_, _, pw, ph] = picture(&got[0]).1;
    assert!(
        (pw - 72.0).abs() < 0.5 && (ph - 144.0).abs() < 0.5,
        "at its own size, turned onto the portrait sheet"
    );
    let image = picture(&got[0]).0;
    assert_eq!((image.width, image.height), (300, 600), "drawn turned");
}

#[test]
fn a_copied_page_prints_as_its_form_where_its_picture_would_go_and_the_rest_are_drawn() {
    let s = a4(10 * MM);
    let drawn = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = drawn.clone();
    let draw: PageDrawer = Arc::new(move |i, size| {
        seen.lock().unwrap().push(i);
        Some(Canvas::new(size.0, size.1))
    });
    let sizes = vec![(144.0, 72.0), (595.0, 842.0), (72.0, 72.0)];
    let laid = Laid::new(
        Doc::Pages {
            sizes,
            draw,
            copy: None,
            protected: false,
        },
        s.clone(),
        "a.pdf",
    );
    let form = |id, size| pdf::Form { id, size };
    let copies = Copies::from([(0, form(9, (144.0, 72.0))), (2, form(10, (72.0, 72.0)))]);
    let mut got = Vec::new();
    laid.render(
        Range::All,
        &copies,
        || true,
        |p| {
            let refused = matches!(p.content, pdf::Content::Form { form, .. } if form.id == 10);
            got.push(p);
            !refused
        },
    );
    assert_eq!(
        *drawn.lock().unwrap(),
        [1, 2],
        "the page not copied and the one refused"
    );
    let pdf::Content::Form { form, at, turns } = &got[0].content else {
        panic!("page 1 as its form")
    };
    let (place, turned) = sheet_place(&s, (144.0, 72.0));
    assert_eq!((form.id, *turns), (9, turned));
    assert_eq!(
        *at,
        [place.x, place.y, place.width, place.height].map(points)
    );
    assert_eq!(got.len(), 4, "the refused form handed over again drawn");
    let (place, _) = sheet_place(&s, (72.0, 72.0));
    assert_eq!(
        picture(&got[3]).1,
        [place.x, place.y, place.width, place.height].map(points)
    );
}

#[test]
fn the_pages_in_range_are_copied_once_numbered_from_the_writers_next_object() {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    let copy: PageCopier = Arc::new(move |pages: std::ops::Range<u32>, first| {
        seen.lock().unwrap().push((pages.clone(), first));
        Some(pdf::Copied {
            bytes: format!("{first} 0 obj\n<< >>\nendobj\n").into_bytes(),
            offsets: vec![0],
            forms: pages
                .map(|i| {
                    (i == 2).then_some(pdf::Form {
                        id: first,
                        size: (72.0, 72.0),
                    })
                })
                .collect(),
        })
    });
    let draw: PageDrawer = Arc::new(|_, _| None);
    let laid = Laid::new(
        Doc::Pages {
            sizes: vec![(72.0, 72.0); 4],
            draw,
            copy: Some(copy),
            protected: false,
        },
        a4(10 * MM),
        "a.pdf",
    );
    let copies = laid.copy(Range::Pages(2, 3), &mut pdf::Writer::new());
    assert_eq!(*asked.lock().unwrap(), [(1..3, 3)]);
    let form = pdf::Form {
        id: 3,
        size: (72.0, 72.0),
    };
    assert_eq!(copies, Copies::from([(2, form)]));
}

/// Each copy ask's first page and first object id.
type Asked = Arc<std::sync::Mutex<Vec<(u32, usize)>>>;

/// A copier of one object per page, numbered from the id it is given, that records each ask's
/// first page and id, and refuses the asks (from 0) in `refused`.
fn copier(refused: &'static [usize]) -> (PageCopier, Asked) {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    let copy: PageCopier = Arc::new(move |pages: std::ops::Range<u32>, first| {
        let mut seen = seen.lock().unwrap();
        seen.push((pages.start, first));
        if refused.contains(&(seen.len() - 1)) {
            return None;
        }
        let mut copied = pdf::Copied::default();
        for k in 0..pages.len() {
            copied.offsets.push(copied.bytes.len());
            (copied.bytes).extend(format!("{} 0 obj\n<< >>\nendobj\n", first + k).bytes());
            copied.forms.push(Some(pdf::Form {
                id: first + k,
                size: (72.0, 72.0),
            }));
        }
        Some(copied)
    });
    (copy, asked)
}

fn copied_doc(pages: usize, copy: PageCopier) -> Laid {
    let draw: PageDrawer = Arc::new(|_, _| None);
    let doc = Doc::Pages {
        sizes: vec![(72.0, 72.0); pages],
        draw,
        copy: Some(copy),
        protected: false,
    };
    Laid::new(doc, a4(10 * MM), "a.pdf")
}

#[test]
fn a_long_job_is_copied_in_batches_and_every_page_keeps_its_form() {
    let (copy, asked) = copier(&[]);
    let copies = copied_doc(120, copy).copy(Range::All, &mut pdf::Writer::new());
    assert_eq!(*asked.lock().unwrap(), [(0, 3), (50, 53), (100, 103)]);
    assert_eq!(copies.len(), 120, "every page copied");
    assert!((copies.iter()).all(|(&i, f)| f.id == 3 + i as usize));
}

#[test]
fn a_refused_batch_ends_the_asks_and_keeps_the_pages_before_it() {
    let (copy, asked) = copier(&[1]);
    let copies = copied_doc(120, copy).copy(Range::All, &mut pdf::Writer::new());
    assert_eq!(
        asked.lock().unwrap().len(),
        2,
        "no ask after the refused one"
    );
    assert!(copies.keys().copied().eq(0..50));
}

#[test]
fn a_page_turns_when_its_shape_differs_from_the_sheet() {
    let portrait = a4(10 * MM);
    let landscape = PageSetup {
        landscape: true,
        ..portrait.clone()
    };
    let body_w = portrait.body().width;
    let (at, turns) = sheet_place(&portrait, (842.0, 595.0));
    assert_eq!(turns, 3, "a landscape page turns counter-clockwise");
    assert!(
        at.width <= body_w && at.width >= body_w - 1,
        "fills the sheet's width"
    );
    assert!(at.height > at.width, "standing up");
    assert_eq!(
        sheet_place(&portrait, (595.0, 842.0)).1,
        0,
        "a portrait page stays"
    );
    assert_eq!(
        sheet_place(&portrait, (72.0, 72.0)).1,
        0,
        "a square page stays"
    );
    let (at, turns) = sheet_place(&landscape, (595.0, 842.0));
    assert_eq!(
        turns, 1,
        "a portrait page on a landscape sheet turns clockwise"
    );
    assert!(at.width > at.height, "lying down");
    assert_eq!(sheet_place(&landscape, (842.0, 595.0)).1, 0);
    let square = PageSetup {
        margins: [10 * MM, 10 * MM, 10 * MM, 97 * MM],
        ..portrait.clone()
    };
    assert_eq!(square.body().width, square.body().height);
    assert_eq!(
        sheet_place(&square, (842.0, 595.0)).1,
        0,
        "a landscape page on a square body stays"
    );
}

#[test]
fn a_turned_page_keeps_its_top_at_the_left() {
    let mut c = Canvas::new(3, 2);
    c.pixels[0] = 7;
    let t = turned_page(c, 3);
    assert_eq!((t.width, t.height), (2, 3));
    assert_eq!(
        t.pixels[(2 * 2) as usize],
        7,
        "the top-left corner turns to the bottom-left"
    );
}

#[test]
fn a_text_page_the_pdf_refuses_is_handed_over_again_drawn() {
    reprisekit::pins::fonts();
    let laid = Laid::new(
        Doc::Text {
            font: mono(12),
            lines: vec!["x".into(); 60],
        },
        a4(25 * MM),
        "notes.txt",
    );
    assert_eq!(laid.pages(), 2);
    let mut taken = Vec::new();
    LIVE.with(|l| l.set((0, 0)));
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            let picture = matches!(p.content, pdf::Content::Picture { .. });
            if picture {
                taken.push(p);
            }
            picture
        },
    );
    assert_eq!(taken.len(), 2, "each page drawn once refused");
    assert_eq!(LIVE.with(Cell::get), (0, 1), "one raw page at most");
    let (image, _) = picture(&taken[0]);
    assert_eq!((image.width, image.height), (1890, 2917));
}

/// A `w` x `h` colour JPEG file.
fn jpeg_file(w: u32, h: u32) -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
        .write_image(
            &vec![90; (w * h * 3) as usize],
            w,
            h,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    bytes
}

fn rendered(laid: &Laid) -> Vec<pdf::Page> {
    let mut pages = Vec::new();
    laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            pages.push(p);
            true
        },
    );
    pages
}

/// `bytes` written to a file in `dir`, as a [`JpegFile`] that holds the picture while `same`.
fn jpeg_at(dir: &tempfile::TempDir, bytes: &[u8], same: bool) -> JpegFile {
    let path = dir.path().join("a.jpg");
    std::fs::write(&path, bytes).unwrap();
    JpegFile {
        path,
        same: Arc::new(move |_| same),
    }
}

#[test]
fn a_picture_prints_as_its_jpeg_where_the_shrunk_picture_would_go() {
    let dir = tempfile::tempdir().unwrap();
    let full = Arc::new(Canvas::new(4000, 1000));
    let doc = |jpeg| Doc::Picture {
        picture: full.clone(),
        turns: 1,
        dpi: 96,
        jpeg,
    };
    let drawn = rendered(&Laid::new(doc(None), a4(25 * MM), "a.jpg"));
    let file = jpeg_at(&dir, &jpeg_file(4000, 1000), true);
    let laid = Laid::new(doc(Some(file)), a4(25 * MM), "a.jpg");
    let Doc::Picture { picture: kept, .. } = &laid.doc else {
        panic!("a picture");
    };
    assert!(
        kept.width < 4000,
        "Print Preview still draws the shrunk copy"
    );
    let pages = rendered(&laid);
    assert_eq!(pages.len(), 1);
    match &pages[0].content {
        pdf::Content::Jpeg { at, turns, .. } => {
            assert_eq!(*turns, 1);
            assert_eq!(*at, picture(&drawn[0]).1);
        }
        _ => panic!("a JPEG page"),
    }
}

#[test]
fn a_jpeg_file_of_another_size_or_changed_since_is_not_printed() {
    let dir = tempfile::tempdir().unwrap();
    let doc = |jpeg| Doc::Picture {
        picture: Arc::new(Canvas::new(40, 10)),
        turns: 0,
        dpi: 96,
        jpeg: Some(jpeg),
    };
    for (bytes, same) in [(jpeg_file(10, 40), true), (jpeg_file(40, 10), false)] {
        let laid = Laid::new(doc(jpeg_at(&dir, &bytes, same)), a4(25 * MM), "a.jpg");
        picture(&rendered(&laid)[0]);
    }
}

/// A `w` x `h` PNG of grey.
fn png_file(w: u32, h: u32) -> Vec<u8> {
    use image::ImageEncoder as _;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            &vec![90; (w * h * 3) as usize],
            w,
            h,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    bytes
}

#[test]
fn picture_files_print_one_to_a_sheet_turned_to_their_shape_and_filling_the_margins() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: Vec<u8>| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let files = vec![
        file("wide.jpg", jpeg_file(400, 300)),
        file("fake.jpg", b"not a picture".to_vec()),
        file("tall.png", png_file(30, 40)),
    ];
    let setup = a4(25 * MM);
    let laid = Laid::new(Doc::Files(files), setup.clone(), "pictures");
    assert_eq!(laid.pages(), 3);
    let mut pages = Vec::new();
    let missed = laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |p| {
            pages.push(p);
            true
        },
    );
    assert_eq!(
        missed,
        Missed {
            blank: Vec::new(),
            left_out: vec!["fake.jpg".into()],
            nothing: false,
        },
        "the file that is no picture is left out and named"
    );
    assert_eq!(pages.len(), 2);
    let (w, h) = paper(&setup);
    let body = |landscape| {
        let b = PageSetup {
            landscape,
            ..setup.clone()
        }
        .body();
        [b.x, b.y, b.width, b.height].map(points)
    };
    assert_eq!(pages[0].size, (h, w), "a landscape sheet");
    match &pages[0].content {
        pdf::Content::Jpeg { at, turns, .. } => {
            assert_eq!(*turns, 0);
            let room = body(true);
            assert_eq!(at[3], room[3], "as tall as the margins leave");
            assert!(at[2] < room[2]);
        }
        _ => panic!("the JPEG as its file is"),
    }
    assert_eq!(pages[1].size, (w, h), "a portrait sheet");
    let (image, at) = picture(&pages[1]);
    assert_eq!(
        (image.width, image.height),
        (30, 40),
        "never drawn larger than its file"
    );
    let room = body(false);
    assert_eq!(at[2], room[2], "as wide as the margins leave");
}

#[test]
fn picture_files_none_of_which_read_hand_over_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fake.jpg");
    std::fs::write(&path, b"not a picture").unwrap();
    let laid = Laid::new(Doc::Files(vec![path]), a4(25 * MM), "fake.jpg");
    let missed = laid.render(
        Range::All,
        &Copies::new(),
        || true,
        |_| panic!("no page is handed over"),
    );
    assert!(missed.nothing);
    assert_eq!(missed.left_out, ["fake.jpg"]);
}
