use super::*;

pub(crate) fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let len = (8 + body.len() as u32).to_be_bytes();
    [&len[..], kind, body].concat()
}

/// A HEIC whose items 1 and 2 are `exif` in the file, in two parts, and `xmp` in its `meta` box,
/// with `gap` bytes ahead of the first.
pub(crate) fn heic(exif: &[u8], xmp: &[u8], gap: usize) -> Vec<u8> {
    let infe = |id: u8, kind: &[u8; 4], name: &[u8]| {
        boxed(
            b"infe",
            &[b"\x02\0\0\0\0", &[id][..], b"\0\0", kind, name].concat(),
        )
    };
    let iinf = [
        b"\0\0\0\0\0\x02".to_vec(),
        infe(1, b"Exif", b"\0"),
        infe(2, b"mime", b"\0application/rdf+xml\0"),
    ]
    .concat();
    let ftyp = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
    let half = exif.len() / 2;
    let build = |data_at: u32| {
        let long = |n: usize| (n as u32).to_be_bytes();
        let first = (data_at + gap as u32).to_be_bytes();
        let iloc = [
            // Version 1, 4-byte offsets, lengths and bases, two items.
            &b"\x01\0\0\0\x44\x40\0\x02"[..],
            b"\0\x01\0\0\0\0",
            &first,
            b"\0\x02",
            &long(half),
            &long(exif.len() - half),
            &long(0),
            &long(half),
            b"\0\x02\0\x01\0\0\0\0\0\0\0\x01",
            &long(0),
            &long(xmp.len()),
        ]
        .concat();
        let meta = [
            b"\0\0\0\0".to_vec(),
            boxed(b"iinf", &iinf),
            boxed(b"iloc", &iloc),
            boxed(b"idat", xmp),
        ];
        [ftyp.clone(), boxed(b"meta", &meta.concat())].concat()
    };
    let at = build(0).len() as u32 + 8;
    let data = [&vec![0; gap][..], &exif[half..], &exif[..half]].concat();
    [build(at), boxed(b"mdat", &data)].concat()
}

#[test]
fn an_item_reads_from_its_parts_in_the_file_and_from_the_meta_box() {
    let file = heic(b"0123456789", b"<xmp/>", 40);
    assert_eq!(
        item(&file[..], Item::Exif, 10),
        Some(Ok(b"0123456789".to_vec()))
    );
    assert_eq!(item(&file[..], Item::Xmp, 10), Some(Ok(b"<xmp/>".to_vec())));
    assert_eq!(
        item(&file[..], Item::Exif, 9),
        Some(Err(())),
        "past the most"
    );
    let cut = &file[..file.len() - 1];
    assert_eq!(item(cut, Item::Exif, 10), Some(Err(())), "cut short");
    let none = [boxed(b"ftyp", b"heic\0\0\0\0"), boxed(b"meta", b"\0\0\0\0")].concat();
    assert_eq!(item(&none[..], Item::Exif, 10), None);
}

#[test]
fn a_broken_or_hostile_heif_gives_nothing_and_ends_soon() {
    let file = heic(b"0123456789", b"<xmp/>", 0);
    let start = std::time::Instant::now();
    for at in 0..file.len() {
        for to in [0, 1, 0x7f, 0xff] {
            let mut file = file.clone();
            file[at] = to;
            for kind in [Item::Exif, Item::Xmp] {
                if let Some(Ok(got)) = item(&file[..], kind, 64) {
                    assert!(got.len() <= 64);
                }
            }
        }
    }
    // 65535 parts of no size for each of 65535 items.
    let iloc = [
        &b"\0\0\0\0\0\0\xff\xff"[..],
        &b"\0\x05\0\0\xff\xff".repeat(65_535),
    ]
    .concat();
    let infe = boxed(b"infe", b"\x02\0\0\0\0\x01\0\0Exif\0");
    let iinf = [&b"\0\0\0\0\0\x01"[..], &infe].concat();
    let meta = [
        b"\0\0\0\0".to_vec(),
        boxed(b"iinf", &iinf),
        boxed(b"iloc", &iloc),
    ]
    .concat();
    let file = [boxed(b"ftyp", b"heic\0\0\0\0"), boxed(b"meta", &meta)].concat();
    assert_eq!(item(&file[..], Item::Exif, 64), Some(Err(())));
    assert!(start.elapsed().as_secs() < 10);
}

/// A HEIC of `items` (an id, a kind and what it holds), all in its `meta` box, whose `cdsc`
/// references are `refs`, from and to, and whose main picture is item 1.
fn described_heic(items: &[(u8, &[u8; 4], &[u8])], refs: &[(u8, u8)]) -> Vec<u8> {
    let mut iinf = vec![0, 0, 0, 0, 0, items.len() as u8];
    let mut iloc = vec![1, 0, 0, 0, 0x44, 0, 0, items.len() as u8];
    let mut idat = Vec::new();
    for (id, kind, body) in items {
        let name: &[u8] = match *kind {
            b"mime" => b"\0application/rdf+xml\0",
            _ => b"\0",
        };
        let entry = [&[2, 0, 0, 0, 0, *id, 0, 0], &kind[..], name].concat();
        iinf.extend(boxed(b"infe", &entry));
        iloc.extend([0, *id, 0, 1, 0, 0, 0, 1]);
        iloc.extend((idat.len() as u32).to_be_bytes());
        iloc.extend((body.len() as u32).to_be_bytes());
        idat.extend(*body);
    }
    let refs = refs
        .iter()
        .map(|&(from, to)| boxed(b"cdsc", &[0, from, 0, 1, 0, to]));
    let iref = [vec![0; 4], refs.collect::<Vec<_>>().concat()].concat();
    let meta = [
        vec![0; 4],
        boxed(b"pitm", &[0, 0, 0, 0, 0, 1]),
        boxed(b"iinf", &iinf),
        boxed(b"iloc", &iloc),
        boxed(b"idat", &idat),
        boxed(b"iref", &iref),
    ];
    let ftyp = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
    [ftyp, boxed(b"meta", &meta.concat())].concat()
}

#[test]
fn the_words_of_a_gain_map_listed_first_are_not_the_main_picture_s() {
    let items: [(u8, &[u8; 4], &[u8]); 4] = [
        (4, b"mime", b"<gain/>"),
        (5, b"Exif", b"depth"),
        (6, b"mime", b"<main/>"),
        (7, b"Exif", b"main"),
    ];
    let read = |refs: &[(u8, u8)], kind| item(&described_heic(&items, refs)[..], kind, 99);
    let all = [(4, 2), (5, 3), (6, 1), (7, 1)];
    assert_eq!(read(&all, Item::Xmp), Some(Ok(b"<main/>".to_vec())));
    assert_eq!(read(&all, Item::Exif), Some(Ok(b"main".to_vec())));
    let free = Some(Ok(b"<main/>".to_vec()));
    assert_eq!(read(&[(4, 2)], Item::Xmp), free, "about no picture");
    assert_eq!(read(&[(4, 2), (6, 3)], Item::Xmp), None);

    let mut cut = described_heic(&items, &[(5, 3), (7, 1)]);
    let last = cut.len() - 3;
    cut[last] = 9;
    assert_eq!(item(&cut[..], Item::Exif, 99), Some(Err(())), "a bad list");
    let none = described_heic(&items[..1], &[(4, 1)]);
    let mut cut = none.clone();
    cut[none.len() - 3] = 9;
    assert_eq!(item(&cut[..], Item::Exif, 99), None, "with no Exif at all");
}

#[test]
fn a_meta_box_past_the_most_counts_as_one_that_cannot_be_read() {
    let ftyp = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
    let long = boxed(b"meta", &vec![0; META_MAX as usize + 1]);
    let file = [ftyp.clone(), long].concat();
    assert_eq!(item(&file[..], Item::Xmp, 99), Some(Err(())));
    assert_eq!(item(&ftyp[..], Item::Xmp, 99), None);
}
