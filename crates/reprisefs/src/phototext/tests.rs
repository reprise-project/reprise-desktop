use super::*;
use crate::stillfile::{Jxl, Pixels, PngLevel, encode};

const JPG: Still = Still::Jpg(90);
const PNG: Still = Still::Png(PngLevel::Fast);
const JXL: Still = Still::Jxl(Jxl { lossless: false, quality: 90, effort: 7 });

/// A fresh picture coded `how`; a JPEG XL is a codestream's first bytes.
fn blank(how: &Still) -> Vec<u8> {
    match how {
        Still::Jxl(_) => vec![0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12],
        _ => encode(Pixels::Rgb(&[0; 12]), 2, 2, how).unwrap(),
    }
}

/// An RDF packet of `inner` with the namespaces the tests use.
fn rdf(inner: &str) -> String {
    let ns: String =
        NAMESPACES.iter().map(|(uri, prefix)| format!(" xmlns:{prefix}='{uri}'")).collect();
    format!(
        "<?xpacket begin='' id='W5M0'?><x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF \
         xmlns:rdf='{RDF}' xmlns:tiff='http://ns.adobe.com/tiff/1.0/' \
         xmlns:xmpGImg='http://ns.adobe.com/xap/1.0/g/img/' \
         xmlns:mine='http://example.org/mine/'{ns}>{inner}</rdf:RDF></x:xmpmeta>\
         <?xpacket end='w'?>\n\n\0"
    )
}

const WORDS: &str = "<rdf:Description rdf:about='' xmp:Rating='5' tiff:Orientation='6' \
     tiff:ImageWidth='4000'><dc:title><rdf:Alt><rdf:li xml:lang='x-default'>Kapu &amp; \
     &lt;gate&gt;</rdf:li><rdf:li xml:lang='hu-HU'>Kapu</rdf:li></rdf:Alt></dc:title>\
     <dc:subject><rdf:Bag><rdf:li>gate</rdf:li><rdf:li>street</rdf:li></rdf:Bag></dc:subject>\
     <xmp:Thumbnails><rdf:Alt><rdf:li rdf:parseType='Resource'><xmpGImg:image>PREVIEW\
     </xmpGImg:image></rdf:li></rdf:Alt></xmp:Thumbnails></rdf:Description>\
     <rdf:Description><dc:creator>Kovács</dc:creator><photoshop:City>Győr</photoshop:City>\
     <xmpRights:WebStatement rdf:resource='https://example.org/'/></rdf:Description>";

fn dataset(record: u8, number: u8, value: &[u8]) -> Vec<u8> {
    let len = (value.len() as u16).to_be_bytes();
    [&[0x1c, record, number][..], &len, value].concat()
}

/// A Photoshop segment of a thumbnail resource and the IPTC `iim`.
fn photoshop(iim: &[u8]) -> Vec<u8> {
    let resource = |id: u16, name: &[u8], data: &[u8]| {
        let len = (data.len() as u32).to_be_bytes();
        let pad = |n: usize| &[0][..n % 2];
        let id = id.to_be_bytes();
        [b"8BIM", &id[..], name, &len, data, pad(data.len())].concat()
    };
    let body = [resource(1036, b"\x03abc", b"PREVIEW"), resource(1028, b"\0\0", iim)];
    orient::segment(0xed, PHOTOSHOP_ID, &body.concat()).unwrap()
}

fn jpeg(segments: &[Vec<u8>]) -> Vec<u8> {
    segments.iter().rev().fold(blank(&JPG), |jpeg, seg| orient::with_segment(&jpeg, seg).unwrap())
}

fn png(chunks: &[Vec<u8>]) -> Vec<u8> {
    pngturn::with_chunks(&blank(&PNG), chunks).unwrap()
}

fn xmp_segment(packet: &str) -> Vec<u8> {
    orient::segment(0xe1, orient::XMP, packet.as_bytes()).unwrap()
}

fn text<'a>(of: &'a PhotoText, prefix: &str, name: &str) -> Vec<&'a str> {
    let known = known(prefix, name).unwrap();
    (of.xmp.iter().filter(|p| p.known == known))
        .flat_map(|p| p.items.iter().map(|(_, text)| text.as_str()))
        .collect()
}

fn holds(file: &[u8], what: &[u8]) -> bool {
    file.windows(what.len()).any(|w| w == what)
}

#[test]
fn a_jpeg_s_words_go_into_a_jpeg_png_and_jpeg_xl_and_its_previews_and_facing_into_none() {
    let iim = [
        dataset(2, 0, &[0, 4]),
        dataset(2, 25, b"kapu"),
        dataset(2, 25, b"\xe9vsz\xe1m"),
        dataset(2, 202, b"PREVIEW"),
        dataset(2, 55, b"20190613"),
    ];
    let file = jpeg(&[xmp_segment(&rdf(WORDS)), photoshop(&iim.concat())]);
    assert!(holds(&file, b"PREVIEW"));
    let words = PhotoText::of(&file);
    assert_eq!(text(&words, "xmp", "Rating"), ["5"]);
    assert_eq!(text(&words, "dc", "title"), ["Kapu & <gate>", "Kapu"]);
    assert_eq!(text(&words, "dc", "creator"), ["Kovács"], "no list around it");
    let web = text(&words, "xmpRights", "WebStatement");
    assert_eq!(web, ["https://example.org/"]);
    let keywords = [(25, "kapu"), (25, "évszám"), (55, "20190613")];
    assert_eq!(words.iptc, keywords.map(|(n, t)| (n, t.to_string())));
    for how in [JPG, PNG, JXL] {
        // A PNG and a JPEG XL have the XMP's keywords and not the IPTC's.
        let lost = if how == JPG { Loss::None } else { Loss::Part };
        assert_eq!(words.lost_in(&how), lost, "{how:?}");
        let copy = words.carried(blank(&how), &how);
        assert!(!holds(&copy, b"PREVIEW") && !holds(&copy, b"Orientation"));
        assert!(!holds(&copy, b"4000"), "no size");
        let back = PhotoText::of(&copy);
        if how == JPG {
            assert_eq!(back, words);
            assert!(copy.starts_with(&[0xff, 0xd8, 0xff, 0xe0]), "JFIF first");
            continue;
        }
        assert_eq!(back.xmp[..words.xmp.len()], words.xmp, "{how:?}");
        assert_eq!(text(&back, "dc", "subject"), ["gate", "street"], "the XMP's own");
        assert_eq!(text(&back, "photoshop", "DateCreated"), ["2019-06-13"]);
    }
    assert_eq!(words.lost_in(&Still::Bmp), Loss::All);
    assert_eq!(words.carried(blank(&Still::Bmp), &Still::Bmp), blank(&Still::Bmp));
}

#[test]
fn what_no_copy_carries_is_a_part_lost_and_how_the_file_was_made_is_not() {
    let loss = |inner: &str| PhotoText::of(&jpeg(&[xmp_segment(&rdf(inner))])).lost_in(&JPG);
    let about = |p: &str| format!("<rdf:Description xmp:Rating='3'>{p}</rdf:Description>");
    assert_eq!(loss(&about("<xmp:CreatorTool>GIMP</xmp:CreatorTool>")), Loss::None);
    assert_eq!(loss(&about("<mine:Place>a</mine:Place>")), Loss::Part);
    let odd = "<dc:title><dc:title>a</dc:title></dc:title>";
    assert_eq!(loss(&about(odd)), Loss::Part, "a value that is no text");
    assert_eq!(loss("<rdf:Description mine:Place='a'/>"), Loss::All);
    let more = orient::segment(0xe1, XMP_MORE, b"0123").unwrap();
    let file = jpeg(&[xmp_segment(&rdf(WORDS)), more]);
    assert_eq!(PhotoText::of(&file).lost_in(&JPG), Loss::Part, "it goes on");
    let long = photoshop(&[dataset(2, 5, b"a"), vec![0x1c, 2, 120, 0x80, 4]].concat());
    assert_eq!(PhotoText::of(&jpeg(&[long])).lost_in(&JPG), Loss::Part);
    assert_eq!(PhotoText::of(&blank(&JPG)), PhotoText::default());

    let chunk = |data: &[u8]| {
        let words = PhotoText::of(&png(&[pngturn::chunk(*b"tEXt", data).unwrap()]));
        (words.lost_in(&PNG), words.lost_in(&JPG), words.lost_in(&Still::Bmp))
    };
    let silent = (Loss::None, Loss::None, Loss::None);
    assert_eq!(chunk(b"Software\0GIMP"), silent);
    for time in ["create", "modify", "timestamp"] {
        let dated = format!("date:{time}\x002026-12-23T08:00:00+00:00");
        assert_eq!(chunk(dated.as_bytes()), silent, "{time}");
    }
    assert_eq!(chunk(b"date:shot\x002026"), (Loss::All, Loss::All, Loss::All));
    assert_eq!(chunk(b"Comment\0hi"), (Loss::None, Loss::None, Loss::Comment));
    let long = [b"Comment\0", &[b'x'; 0xffff][..]].concat();
    assert_eq!(chunk(&long), (Loss::None, Loss::Comment, Loss::Comment), "past a segment");
    assert_eq!(chunk(b"Comment\0"), silent);
    assert_eq!(chunk(b"Comment\0 \n"), silent);
    assert_eq!(chunk(b"Title\0The gate"), (Loss::None, Loss::None, Loss::All));
    assert_eq!(chunk(b"Warning\0Loud"), (Loss::None, Loss::All, Loss::All));
}

#[test]
fn a_png_s_words_go_into_every_kind_of_copy_and_its_exif_as_text_into_none() {
    let place = b"exif:GPSLatitude\x0047/1, 29/1, 5236/100";
    let raw = b"Raw profile type exif\0\nexif\n 12\n4d4d002a4750530a";
    let old = [&b"Description\0"[..], b"Gy\xf6ri kapu"].concat();
    let file = png(&[
        pngturn::text("Title", "hu", "A kapu — Győr").unwrap(),
        pngturn::chunk(*b"tEXt", b"author\0Eva").unwrap(),
        pngturn::chunk(*b"tEXt", &old).unwrap(),
        pngturn::text("Comment", "", "by the gate").unwrap(),
        pngturn::chunk(*b"tEXt", place).unwrap(),
        pngturn::chunk(*b"tEXt", raw).unwrap(),
    ]);
    let words = PhotoText::of(&file);
    for how in [JPG, PNG, JXL] {
        assert_eq!(words.lost_in(&how), Loss::Part, "{how:?}");
        let copy = words.carried(blank(&how), &how);
        assert!(!holds(&copy, b"5236/100") && !holds(&copy, b"4750530a"), "{how:?}");
        let back = PhotoText::of(&copy);
        assert_eq!(text(&back, "dc", "title"), ["A kapu — Győr"], "{how:?}");
        assert_eq!(text(&back, "dc", "creator"), ["Eva"]);
        assert_eq!(text(&back, "dc", "description"), ["Györi kapu"]);
        assert!(!back.partly_lost);
        if how == PNG {
            assert_eq!(back.png, words.png);
        }
        let comment = back.png.iter().any(|t| t.words == "by the gate");
        assert_eq!(comment, how != JXL, "{how:?}");
    }

    let title = |xmp: &str| {
        let packet = rdf(&format!("<rdf:Description dc:title='{xmp}'/>"));
        let own = pngturn::text("Title", "", "The gate").unwrap();
        PhotoText::of(&png(&[own, pngturn::xmp(&packet).unwrap()]))
    };
    assert_eq!(title("The gate").lost_in(&JPG), Loss::None);
    assert_eq!(title("The street").lost_in(&JPG), Loss::Part, "two titles");
    assert_eq!(title("The street").lost_in(&PNG), Loss::None);
    let mut packed = pngturn::chunk(*b"zTXt", b"Title\0\0x\x9c").unwrap();
    assert_eq!(PhotoText::of(&png(std::slice::from_ref(&packed))).lost_in(&PNG), Loss::All);
    packed = pngturn::text("Title", "", &"x".repeat(PACKET_MAX + 1)).unwrap();
    assert_eq!(PhotoText::of(&png(&[packed])).lost_in(&PNG), Loss::All);
}

#[test]
fn a_packet_too_large_for_a_jpeg_segment_is_kept_by_a_png() {
    let long = "x".repeat(66_000);
    let inner = format!("<rdf:Description dc:title='{long}'/>");
    let words = PhotoText::of(&png(&[pngturn::xmp(&rdf(&inner)).unwrap()]));
    assert_eq!(words.lost_in(&PNG), Loss::None);
    assert_eq!(words.lost_in(&JPG), Loss::All);
    assert_eq!(words.carried(blank(&JPG), &JPG), blank(&JPG));
}

#[test]
fn a_hostile_packet_gives_nothing_and_costs_little() {
    let start = std::time::Instant::now();
    let nested = |open: &str, close: &str, n: usize| {
        let (open, close) = (open.repeat(n), close.repeat(n));
        rdf(&format!("<rdf:Description>{open}{close}</rdf:Description>"))
    };
    let bomb = "<!DOCTYPE a [<!ENTITY a 'aaaaaaaa'><!ENTITY b '&a;&a;&a;'>]>\
         <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'/>";
    let attributes: String = (0..24_000).map(|i| format!(" a{i:x}=''")).collect();
    for packet in [
        bomb.to_string(),
        nested("<a>", "</a>", 30_000),
        nested("<mine:a xmlns:b='c'>", "</mine:a>", 8_000),
        format!("<a{attributes}/>"),
        rdf(&" ".repeat(PACKET_MAX)),
        "<a".to_string(),
    ] {
        let words = PhotoText::of(&png(&[pngturn::xmp(&packet).unwrap()]));
        assert!(words.is_empty() && words.partly_lost, "{}", &packet[..60.min(packet.len())]);
    }
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn a_character_xml_has_no_place_for_leaves_the_packet_readable() {
    let iim = [dataset(1, 90, b"\x1b%G"), dataset(2, 120, "a\u{1}b]]>\r".as_bytes())];
    let words = PhotoText::of(&jpeg(&[photoshop(&iim.concat())]));
    let back = PhotoText::of(&words.carried(blank(&PNG), &PNG));
    assert_eq!(text(&back, "dc", "description"), ["ab]]>\r"]);
}

#[test]
fn iptc_that_is_no_utf8_is_read_as_cp1252_unless_only_its_last_letter_is_cut() {
    for charset in [vec![], dataset(1, 90, b"\x1b%G")] {
        let iim = [
            charset,
            dataset(2, 120, b"Anna\x92s \x80 5"),
            dataset(2, 90, b"Gy\xf6r"),
            dataset(2, 105, "Győr".as_bytes()),
            dataset(2, 80, b"Kov\xc3\xa1cs \xc3"),
            dataset(2, 5, b"Caf\xe9"),
        ];
        let words = PhotoText::of(&jpeg(&[photoshop(&iim.concat())]));
        let want = [(120, "Anna’s € 5"), (90, "Györ"), (105, "Győr"), (80, "Kovács "), (5, "Café")];
        assert_eq!(words.iptc, want.map(|(n, t)| (n, t.to_string())));
        assert_eq!(PhotoText::of(&words.carried(blank(&JPG), &JPG)), words);
    }
}

#[test]
fn a_description_an_artist_and_rights_of_the_tiff_kind_are_carried_or_told() {
    let of = |inner: &str| {
        let about = format!("<rdf:Description xmp:Rating='3'>{inner}</rdf:Description>");
        PhotoText::of(&jpeg(&[xmp_segment(&rdf(&about))]))
    };
    let three = "<tiff:ImageDescription><rdf:Alt><rdf:li xml:lang='x-default'>The gate</rdf:li>\
         </rdf:Alt></tiff:ImageDescription><tiff:Artist>Eva</tiff:Artist>\
         <tiff:Copyright>(c) Eva</tiff:Copyright>";
    let words = of(three);
    assert_eq!(words.lost_in(&JPG), Loss::None);
    let back = PhotoText::of(&words.carried(blank(&JPG), &JPG));
    assert_eq!(text(&back, "dc", "description"), ["The gate"]);
    assert_eq!(text(&back, "dc", "creator"), ["Eva"]);
    assert_eq!(text(&back, "dc", "rights"), ["(c) Eva"]);

    let both = |creator: &str| of(&format!("{three}<dc:creator>{creator}</dc:creator>"));
    assert_eq!(both("Eva").lost_in(&JPG), Loss::None);
    assert_eq!(both("Anna").lost_in(&JPG), Loss::Part);
    assert_eq!(text(&both("Anna"), "dc", "creator"), ["Anna"]);

    let comment = |c: &str| of(&format!("<exif:UserComment>{c}</exif:UserComment>"));
    assert_eq!(comment("by the gate").lost_in(&JPG), Loss::Part);
    assert_eq!(comment(" ").lost_in(&JPG), Loss::None);
    let same = format!("<exif:UserComment>The gate</exif:UserComment>{three}");
    assert_eq!(of(&same).lost_in(&JPG), Loss::None, "the description too");
    let other = format!("{three}<tiff:Artist>Anna</tiff:Artist>");
    assert_eq!(of(&other).lost_in(&JPG), Loss::Part, "two artists");
}

#[test]
fn a_jpeg_s_comments_go_into_a_jpeg_and_a_png_and_no_box_after_a_copy_names_them() {
    let comment = |body: &[u8]| orient::segment(0xfe, b"", body).unwrap();
    let title = xmp_segment(&rdf("<rdf:Description dc:title='The gate'/>"));
    let two = [comment("by the g\u{e1}te\0".as_bytes()), comment(b"CREATOR: gd-jpeg v1.0\n")];
    let words = PhotoText::of(&jpeg(&two));
    for how in [JPG, PNG] {
        let back = PhotoText::of(&words.carried(blank(&how), &how));
        let said: Vec<_> = back.png.iter().map(|t| &*t.words).collect();
        assert_eq!(said, ["by the g\u{e1}te", "CREATOR: gd-jpeg v1.0\n"], "{how:?}");
    }
    let titled = PhotoText::of(&jpeg(&[title, comment(b"by the gate")]));
    let bmp = Still::Bmp;
    for (words, how, over, beside) in [
        (&words, JPG, Loss::None, Loss::None),
        (&words, PNG, Loss::None, Loss::None),
        (&words, JXL, Loss::Comment, Loss::None),
        (&titled, JPG, Loss::None, Loss::None),
        (&titled, JXL, Loss::Part, Loss::None),
        (&titled, bmp, Loss::All, Loss::All),
        (&PhotoText::of(&jpeg(&[comment(b" \0")])), JPG, Loss::None, Loss::None),
        (&PhotoText::of(&jpeg(&[comment(b"by the g\xe1te")])), JPG, Loss::All, Loss::All),
        (&PhotoText::of(&jpeg(&[comment(b"\x01\x02 preview")])), JPG, Loss::All, Loss::All),
    ] {
        assert_eq!((words.lost_in(&how), words.lost_beside(&how)), (over, beside), "{how:?}");
    }

    let full = vec![comment(&[b'x'; 0xfffd]); 5];
    let words = PhotoText::of(&jpeg(&full));
    assert_eq!((words.png.len(), words.lost_in(&JPG)), (4, Loss::Part), "past the limit");
}

#[test]
fn a_png_tells_of_the_iptc_that_its_xmp_does_not_say() {
    let loss = |xmp: &str, iim: &[Vec<u8>]| {
        let file = jpeg(&[xmp_segment(&rdf(xmp)), photoshop(&iim.concat())]);
        let words = PhotoText::of(&file);
        assert_eq!(words.lost_in(&JPG), Loss::None);
        assert_eq!(words.lost_in(&JXL), words.lost_in(&PNG));
        words.lost_in(&PNG)
    };
    let date = [dataset(2, 55, b"20190613"), dataset(2, 60, b"101500+0200")];
    let gate = [dataset(2, 25, b"gate"), dataset(2, 120, b"a\rb")];
    let about = |inner: &str| format!("<rdf:Description xmp:Rating='3' {inner}/>");
    assert_eq!(loss(&about(""), &date[..1]), Loss::None);
    assert_eq!(loss(&about(""), &date), Loss::Part, "the time of day");
    let dated = about("photoshop:DateCreated='2019-06-13T10:15:00+02:00'");
    assert_eq!(loss(&dated, &date), Loss::None);
    let same = about("dc:subject='gate' dc:description='a&#10;b'");
    assert_eq!(loss(&same, &gate), Loss::None);
    assert_eq!(loss(&about("dc:subject='street'"), &gate), Loss::Part);
    assert_eq!(loss(&about(""), &[dataset(2, 118, b"Eva")]), Loss::Part);
}

#[test]
fn a_second_rating_and_keyword_list_is_lost_only_when_the_first_does_not_say_it() {
    let loss_in = |namespace: &str, inner: &str| {
        let about = format!("<rdf:Description xmlns:p='{namespace}' {inner}</rdf:Description>");
        PhotoText::of(&jpeg(&[xmp_segment(&rdf(&about))])).lost_in(&JPG)
    };
    let loss = |inner: &str| loss_in("http://example.org/photo/1.0/", inner);
    let words = |own: &str| {
        format!(
            "p:Rating='99' xmp:Rating='5'><p:LastKeywordXMP><rdf:Bag><rdf:li>gate</rdf:li>\
             <rdf:li>street</rdf:li></rdf:Bag></p:LastKeywordXMP><dc:subject><rdf:Bag>{own}\
             </rdf:Bag></dc:subject>"
        )
    };
    let gate = "<rdf:li>gate</rdf:li>";
    let both = format!("<rdf:li>street</rdf:li>{gate}");
    assert_eq!(loss(&words(&both)), Loss::None);
    assert_eq!(loss(&words(gate)), Loss::Part, "a keyword of its own");
    assert_eq!(loss("p:Rating='99'>"), Loss::All);
    let unslashed = "http://example.org/photo/1.0";
    assert_eq!(loss_in(unslashed, &words(&both)), Loss::None);
    assert_eq!(loss("p:Rating='99' xmp:Rating='5' p:Lens='a'>"), Loss::Part);
}
