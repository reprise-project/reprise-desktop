//! Small PDFs the tests write from scratch: pages with a filled box and a line of text in a
//! standard font, a Type3 font, an embedded TrueType font, an outline of each kind of
//! destination, a looped outline, an encrypted file, one with a known password.

/// A PDF of `objects` (object N is `objects[N - 1]`), its catalog object `root`, with `trailer`
/// added to the trailer dict.
pub fn file(objects: &[Vec<u8>], root: usize, trailer: &str) -> Vec<u8> {
    let mut b = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut at = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        at.push(b.len());
        b.extend(format!("{} 0 obj\n", i + 1).bytes());
        b.extend(o);
        b.extend(b"\nendobj\n");
    }
    let xref = b.len();
    b.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for a in at {
        b.extend(format!("{a:010} 00000 n \n").bytes());
    }
    b.extend(
        format!(
            "trailer\n<< /Size {} /Root {root} 0 R {trailer} >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    b
}

fn obj(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn stream(body: &str) -> Vec<u8> {
    format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()).into_bytes()
}

/// Objects 1 to 3 + 2n: the catalog (with `catalog_extra`), the page tree, the font, then each
/// page and its contents. Page i is object 4 + 2i.
fn document(sizes: &[(u32, u32)], catalog_extra: &str) -> Vec<Vec<u8>> {
    let kids: Vec<String> = (0..sizes.len())
        .map(|i| format!("{} 0 R", 4 + 2 * i))
        .collect();
    let mut o = vec![
        obj(&format!(
            "<< /Type /Catalog /Pages 2 0 R {catalog_extra} >>"
        )),
        obj(&format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            sizes.len()
        )),
        obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
    ];
    for (i, (w, h)) in sizes.iter().enumerate() {
        o.push(obj(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        )));
        o.push(stream(&format!(
            "0 0 1 rg 20 20 100 50 re f BT /F1 24 Tf 30 {} Td (Page {}) Tj ET",
            h.saturating_sub(60),
            i + 1
        )));
    }
    o
}

/// Pages of `sizes` points, no outline.
pub fn pages(sizes: &[(u32, u32)]) -> Vec<u8> {
    file(&document(sizes, ""), 1, "")
}

/// Pages of `sizes` points, page `blank` drawing nothing.
pub fn with_blank(sizes: &[(u32, u32)], blank: usize) -> Vec<u8> {
    let mut o = document(sizes, "");
    o[4 + 2 * blank] = stream("");
    file(&o, 1, "")
}

/// Pages of `sizes` points, page `shown` with an annotation whose appearance shows.
pub fn annotated(sizes: &[(u32, u32)], shown: usize) -> Vec<u8> {
    let mut o = document(sizes, "");
    o.push(stream("0 0 10 10 re f"));
    let ap = o.len();
    let page = &mut o[3 + 2 * shown];
    page.truncate(page.len() - 2);
    page.extend(
        format!("/Annots [<< /Subtype /Square /Rect [0 0 10 10] /AP << /N {ap} 0 R >> >>] >>")
            .bytes(),
    );
    file(&o, 1, "")
}

/// Pages of `sizes` points under a catalog with an optional content group that starts off.
pub fn layered(sizes: &[(u32, u32)]) -> Vec<u8> {
    let ocg = 4 + 2 * sizes.len();
    let mut o = document(
        sizes,
        &format!("/OCProperties << /OCGs [{ocg} 0 R] /D << /OFF [{ocg} 0 R] >> >>"),
    );
    o.push(obj("<< /Type /OCG /Name (Hidden) >>"));
    file(&o, 1, "")
}

/// `pdf` cut before its cross-reference table, so a reader rebuilds it and finds the catalog by
/// its type.
pub fn untrailed(pdf: &[u8]) -> Vec<u8> {
    let at = pdf.windows(5).position(|w| w == b"xref\n").unwrap();
    pdf[..at].to_vec()
}

/// One letter page that draws `content`, its font /F1 Helvetica.
pub fn drawing(content: &str) -> Vec<u8> {
    let mut o = document(&[(612, 792)], "");
    o[4] = stream(content);
    file(&o, 1, "")
}

/// One letter page that draws `content`, its font /F3 a Type3 font of `matrix` whose glyphs,
/// `a`, `b`, ... in turn, each take their Widths entry and program from `glyphs`.
pub fn type3(matrix: &str, glyphs: &[(u32, &str)], content: &str) -> Vec<u8> {
    let mut o = document(&[(612, 792)], "");
    o[3] = obj(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F3 6 0 R >> >> /Contents 5 0 R >>",
    );
    o[4] = stream(content);
    let names: Vec<String> = (0..glyphs.len())
        .map(|k| char::from(b'a' + k as u8).to_string())
        .collect();
    let procs: String = (names.iter().enumerate())
        .map(|(k, n)| format!("/{n} {} 0 R ", 7 + k))
        .collect();
    let widths: String = glyphs.iter().map(|(w, _)| format!("{w} ")).collect();
    o.push(obj(&format!(
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 0 0] /FontMatrix [{matrix}] /CharProcs << {procs}>> /Encoding << /Type /Encoding /Differences [97 /{}] >> /FirstChar 97 /LastChar {} /Widths [{widths}] >>",
        names.join(" /"),
        96 + glyphs.len(),
    )));
    o.extend(glyphs.iter().map(|(_, g)| stream(g)));
    file(&o, 1, "")
}

/// One letter page that draws `content`, its font /F2 TrueType font file `font` embedded:
/// with `vertical`, a CID font of identity codes written down the page.
pub fn truetype(font: &[u8], vertical: bool, content: &str) -> Vec<u8> {
    let mut o = document(&[(612, 792)], "");
    o[3] = obj(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F2 6 0 R >> >> /Contents 5 0 R >>",
    );
    o[4] = stream(content);
    o.push(obj(if vertical {
        "<< /Type /Font /Subtype /Type0 /BaseFont /Embedded /Encoding /Identity-V /DescendantFonts [9 0 R] >>"
    } else {
        "<< /Type /Font /Subtype /TrueType /BaseFont /Embedded /Encoding /WinAnsiEncoding /FontDescriptor 7 0 R >>"
    }));
    o.push(obj(
        "<< /Type /FontDescriptor /FontName /Embedded /Flags 32 /FontBBox [0 0 0 0] /ItalicAngle 0 /Ascent 0 /Descent 0 /CapHeight 0 /StemV 80 /FontFile2 8 0 R >>",
    ));
    let mut file2 = format!("<< /Length {} >>\nstream\n", font.len()).into_bytes();
    file2.extend(font);
    file2.extend(b"\nendstream");
    o.push(file2);
    o.push(obj(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Embedded /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 7 0 R /CIDToGIDMap /Identity >>",
    ));
    file(&o, 1, "")
}

/// Three letter pages and an outline: by reference, by number, by name in `/Dests`, by name in
/// the `/Names` tree, UTF-16 and PDFDocEncoding titles, a `/GoTo` action and a link that goes
/// nowhere in the document.
pub fn with_outline() -> Vec<u8> {
    let letter = (612, 792);
    // Objects 1-9 are the document; the outline starts at 10.
    let mut o = document(
        &[letter; 3],
        "/Outlines 10 0 R /Dests << /sec3 [8 0 R /Fit] >> /Names << /Dests 17 0 R >>",
    );
    let item = |title: &[u8], rest: &str| {
        let mut b = b"<< /Title ".to_vec();
        b.extend(title);
        b.extend(format!(" {rest} >>").bytes());
        b
    };
    o.push(obj("<< /Type /Outlines /First 11 0 R /Last 16 0 R >>"));
    o.push(item(b"(Cover)", "/Dest [4 0 R /Fit] /Next 12 0 R"));
    o.push(item(
        b"(Chapter \x8DTwo\x8E)",
        "/Dest [1 /XYZ null null null] /First 13 0 R /Next 15 0 R",
    ));
    o.push(item(b"(Section by name)", "/Dest /sec3 /Next 14 0 R"));
    o.push(item(b"(Section by tree)", "/Dest (tree2) /Next 18 0 R"));
    o.push(item(
        b"(By action)",
        "/A << /S /GoTo /D [8 0 R /Fit] >> /Next 16 0 R",
    ));
    o.push(item(
        b"(Nowhere)",
        "/A << /S /URI /URI (https://example.org) >>",
    ));
    o.push(obj("<< /Kids [19 0 R] >>"));
    o.push(item(b"<FEFF00C9007400E9>", "/Dest [8 0 R /Fit]"));
    o.push(obj(
        "<< /Names [(tree1) [4 0 R /Fit] (tree2) << /D [6 0 R /Fit] >>] >>",
    ));
    file(&o, 1, "")
}

/// An outline whose second entry's `/Next` is the first again.
pub fn looped_outline() -> Vec<u8> {
    let mut o = document(&[(612, 792)], "/Outlines 6 0 R");
    o.push(obj("<< /First 7 0 R >>"));
    o.push(obj("<< /Title (One) /Dest [4 0 R /Fit] /Next 8 0 R >>"));
    o.push(obj("<< /Title (Two) /Dest [4 0 R /Fit] /Next 7 0 R >>"));
    file(&o, 1, "")
}

/// A one-page file under the standard security handler whose user password is not empty.
pub fn encrypted() -> Vec<u8> {
    let mut o = document(&[(612, 792)], "");
    let pad = "<".to_string() + &"28BF4E5E4E758A41".repeat(4) + ">";
    o.push(obj(&format!(
        "<< /Filter /Standard /V 1 /R 2 /O {pad} /U {pad} /P -4 >>"
    )));
    file(
        &o,
        1,
        "/Encrypt 6 0 R /ID [<00112233445566778899AABBCCDDEEFF> <00112233445566778899AABBCCDDEEFF>]",
    )
}

/// The user password of [`protected`].
pub const PASSWORD: &str = "olive-42";

/// The one page of `pages(&[(612, 792)])` under the standard security handler with
/// [`PASSWORD`]: 40-bit RC4, the page's contents encrypted.
pub fn protected() -> Vec<u8> {
    let contents = concat!(
        "5AB9420BE2ABCA553AB910C4046079E39E370091D859C90B97DC6BC13163DCE2",
        "09C32BA878B1D66C3D5344217DD7EB5E0F4F90FE61A2DE5E1A4673B61F806229",
    );
    let contents: Vec<u8> = (0..contents.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&contents[i..i + 2], 16).expect("hex"))
        .collect();
    let mut o = document(&[(612, 792)], "");
    let mut body = format!("<< /Length {} >>\nstream\n", contents.len()).into_bytes();
    body.extend(contents);
    body.extend(b"\nendstream");
    o[4] = body;
    let owner = "28BF4E5E4E758A41".repeat(4);
    let user = "CECB3A3F12EAAF0C922DE4C649290D81A7973AD34BD27056B99EB32E2F298499";
    o.push(obj(&format!(
        "<< /Filter /Standard /V 1 /R 2 /O <{owner}> /U <{user}> /P -4 >>"
    )));
    file(
        &o,
        1,
        "/Encrypt 6 0 R /ID [<00112233445566778899AABBCCDDEEFF> <00112233445566778899AABBCCDDEEFF>]",
    )
}
