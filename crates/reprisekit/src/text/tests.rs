use super::fonts::needs_scan;
use super::*;
use std::path::PathBuf;

#[test]
fn split_mnemonic_marks_one_char_and_unescapes_ampersand() {
    assert_eq!(split_mnemonic("&Programs"), ("Programs".into(), Some(0)));
    assert_eq!(split_mnemonic("Sear&ch"), ("Search".into(), Some(4)));
    assert_eq!(
        split_mnemonic("Files && Folders"),
        ("Files & Folders".into(), None)
    );
    assert_eq!(split_mnemonic("&A && &B"), ("A & B".into(), Some(0)));
    assert_eq!(split_mnemonic("Plain"), ("Plain".into(), None));
    assert_eq!(split_mnemonic("Trailing&"), ("Trailing".into(), None));
    assert_eq!(access_key("&Always use"), Some('a'));
    assert_eq!(access_key("Sear&ch"), Some('c'));
    assert_eq!(access_key("Plain"), None);
}

#[test]
fn an_escaped_name_reads_back_whole_with_no_access_key() {
    for name in ["R&D notes.txt", "&", "a&&b", "Plain", ""] {
        let label = escape_mnemonic(name);
        assert_eq!(split_mnemonic(&label), (name.to_string(), None), "{name}");
        assert_eq!(access_key(&label), None, "{name}");
    }
}

#[test]
fn ellipsize_keeps_fitting_text_and_trims_the_rest() {
    let r = TextRenderer::load(&FontConfig::default());
    let full = r.measure("Printers", false, 11);
    assert_eq!(r.ellipsize("Printers", full, false, 11), "Printers");
    let short = r.ellipsize("Printers", full - 20, false, 11);
    assert!(short.text.ends_with("..."), "{short:?}");
    assert!(short.text.len() < "Printers".len());
    assert!(r.pinned(short.lang).measure(&short.text, false, 11) <= full - 20);
    for width in 0..r.measure("Recycle Bin", false, 11) {
        let short = r.ellipsize("Recycle Bin", width, false, 11);
        assert!(
            !short.text.ends_with(" ..."),
            "no space before the dots: {short:?}"
        );
    }
    let dots = r.measure("...", false, 11);
    assert_eq!(r.ellipsize("abc", dots, false, 11), "...");
    assert_eq!(r.ellipsize("abc", dots - 1, false, 11), "..");
    assert_eq!(r.ellipsize("abc", 0, false, 11), "");
}

#[test]
fn ellipsize_never_cuts_inside_a_grapheme_cluster() {
    use unicode_segmentation::UnicodeSegmentation;
    let r = TextRenderer::load(&FontConfig::default());
    for text in ["कि कि कि", "a👩\u{200d}💻 build"] {
        let mut ends: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
        ends.push(text.len());
        for width in 0..r.measure(text, false, 11) {
            let cut = r.ellipsize(text, width, false, 11);
            let kept = cut.text.trim_end_matches('.').len();
            assert!(ends.contains(&kept), "{text:?} at {width}: {cut:?}");
            let tail = r.ellipsize_keeping(text, 4, width, false, 11);
            if let Some(end) = tail.text.strip_prefix("...") {
                let from = text.len() - end.len();
                assert!(ends.contains(&from), "{text:?} at {width}: {tail:?}");
            }
        }
    }
}

#[test]
fn ellipsize_showing_gives_up_below_its_least_characters() {
    let r = TextRenderer::load(&FontConfig::default());
    let w = |s: &str| r.measure(s, false, 11);
    let cut = |width| r.ellipsize_showing("Notepad", width, false, 11);
    assert_eq!(
        cut(w("Notepad")).map(|c| c.text).as_deref(),
        Some("Notepad")
    );
    assert_eq!(cut(w("No...")).map(|c| c.text).as_deref(), Some("No..."));
    assert_eq!(cut(w("No...") - 1), None, "one letter says nothing");
    assert_eq!(cut(w("...")), None, "nor do the dots alone");
    assert_eq!(cut(0), None);
    assert_eq!(
        r.ellipsize_showing("", 0, false, 11)
            .map(|c| c.text)
            .as_deref(),
        Some("")
    );
    let accent = "e\u{301}xplorer";
    assert_eq!(
        r.ellipsize_showing(accent, w("e\u{301}..."), false, 11),
        None,
        "a letter and its accent are one character"
    );
}

#[test]
fn ellipsize_showing_keeping_cuts_the_name_and_keeps_the_count() {
    let r = TextRenderer::load(&FontConfig::default());
    let w = |s: &str| r.measure(s, false, 11);
    let title = "Explorer (4)";
    let cut = |width| {
        (r.ellipsize_showing_keeping(title, " (4)".len(), width, false, 11))
            .map(|c| c.text.into_owned())
    };
    assert_eq!(cut(w(title)).as_deref(), Some(title));
    assert_eq!(cut(w("Expl... (4)")).as_deref(), Some("Expl... (4)"));
    assert_eq!(cut(w("Ex... (4)")).as_deref(), Some("Ex... (4)"));
    let narrow = w("Ex... (4)") - 1;
    assert_eq!(
        cut(narrow),
        (r.ellipsize_showing(title, narrow, false, 11)).map(|c| c.text.into_owned()),
        "with one letter of the name left the count gives way"
    );
    assert_eq!(cut(w("...")), None, "nor do the dots alone");
}

#[test]
fn ellipsize_apart_cuts_out_the_start_two_names_share_only_where_they_would_read_the_same() {
    let r = TextRenderer::load(&FontConfig::default());
    let w = |s: &str| r.measure(s, false, 11);
    let width = w("speech-dispatc...");
    let dummy = "speech-dispatcher-dummy";
    let espeak = "speech-dispatcher-espeak-ng";
    let long = "A program whose name runs long";
    let cuts = r.ellipsize_apart(
        &[
            (dummy, width),
            (espeak, width),
            (long, width),
            ("Firefox", width),
        ],
        false,
        11,
    );
    let start = |c: &Cut| c.text.split_once("...").map(|(s, _)| s.to_string());
    assert!(cuts[0].text.ends_with("...dummy"), "{cuts:?}");
    assert!(cuts[1].text.ends_with("...espeak-ng"), "{cuts:?}");
    for c in &cuts[..2] {
        let start = start(c).unwrap();
        assert!(start.len() >= 2 && dummy.starts_with(&start), "{c:?}");
        assert!(r.measure(&c.text, false, 11) <= width, "{c:?}");
    }
    assert_eq!(
        cuts[2],
        r.ellipsize(long, width, false, 11),
        "no other cuts so"
    );
    assert_eq!(cuts[3], "Firefox");

    let played = |name: &str| format!("{name}: a sound file with a long name.wav");
    let (a, b) = (played(dummy), played(espeak));
    let cuts = r.ellipsize_apart(&[(&a, width), (&b, width)], false, 11);
    assert!(cuts[0].text.starts_with("...dummy"), "{cuts:?}");
    assert!(cuts[1].text.starts_with("...espeak"), "{cuts:?}");
    assert!(cuts.iter().all(|c| r.measure(&c.text, false, 11) <= width));

    let twice = r.ellipsize_apart(&[(dummy, width), (dummy, width)], false, 11);
    assert_eq!(
        twice[0],
        r.ellipsize(dummy, width, false, 11),
        "one name twice reads the same however it is cut"
    );
    let longer = format!("{dummy} two");
    let cuts = r.ellipsize_apart(&[(dummy, width), (&longer, width)], false, 11);
    assert_eq!(
        cuts[0],
        r.ellipsize(dummy, width, false, 11),
        "nothing follows the start"
    );
    assert!(cuts[1].text.ends_with("... two"), "{cuts:?}");
}

#[test]
fn ellipsize_apart_keeps_the_plain_cut_where_no_letter_after_the_shared_start_fits() {
    let r = TextRenderer::load(&FontConfig::default());
    let width = r.measure("s...", false, 11);
    let (dummy, espeak) = ("speech-dispatcher-dummy", "speech-dispatcher-espeak-ng");
    let cuts = r.ellipsize_apart(&[(dummy, width), (espeak, width)], false, 11);
    assert_eq!(cuts[0], "s...", "{cuts:?}");
    assert_eq!(cuts[1], "s...", "{cuts:?}");
}

#[test]
fn ellipsize_name_keeps_the_extension_and_the_end_that_tells_names_apart() {
    let r = TextRenderer::load(&FontConfig::default());
    let w = |s: &str| r.measure(s, false, 11);
    let names = [
        "Screenshot 2026-12-20 03-04-05.png",
        "Screenshot 2026-12-20 03-04-17.png",
    ];
    let width = w("Screenshot 2026...");
    let cuts: Vec<String> = (names.iter())
        .map(|n| r.ellipsize_name(n, width, false, 11).text.into_owned())
        .collect();
    for (name, cut) in names.iter().zip(&cuts) {
        assert!(
            cut.ends_with(".png") && cut.contains("..."),
            "{name}: {cut}"
        );
        assert!(w(cut) <= width, "{cut} fits {width}");
        let (head, tail) = cut.split_once("...").unwrap();
        assert!(
            name.starts_with(head) && name.ends_with(tail),
            "{name}: {cut}"
        );
    }
    assert_ne!(cuts[0], cuts[1], "the seconds stay");
    assert_eq!(r.ellipsize_name(names[0], w(names[0]), false, 11), names[0]);
    let long_ext = "notes.a-very-long-extension";
    let cut = r.ellipsize_name(long_ext, w(long_ext) - 20, false, 11);
    assert!(cut.text.ends_with("extension"), "{cut:?}");
    for width in w("...") + 1..w(names[0]) {
        let cut = r.ellipsize_name(names[0], width, false, 11);
        assert!(w(&cut.text) <= width, "{width}: {cut:?}");
    }
}

#[test]
fn ellipsize_name_keeps_a_combining_mark_with_its_letter() {
    let r = TextRenderer::load(&FontConfig::default());
    let w = |s: &str| r.measure(s, false, 11);
    let name = format!("Cafe\u{301} {}.txt", "e\u{301}".repeat(12));
    for width in w("...") + 1..w(&name) {
        let cut = r.ellipsize_name(&name, width, false, 11);
        let Some((_, tail)) = cut.text.split_once("...") else {
            continue;
        };
        assert!(
            !tail.starts_with('\u{301}'),
            "{width}: the end starts with its letter: {cut:?}"
        );
    }
}

#[test]
fn ellipsize_keeping_cuts_before_the_kept_end_then_from_the_start() {
    let r = TextRenderer::load(&FontConfig::default());
    let w = |s: &str| r.measure(s, false, 11);
    let label = "2. Red Hat, Inc. QEMU Monitor on Virtual-2";
    let keep = " on Virtual-2".len();
    let cut = |width| r.ellipsize_keeping(label, keep, width, false, 11);
    assert_eq!(cut(w(label)), label);
    assert_eq!(
        cut(w("2. Red Hat... on Virtual-2")),
        "2. Red Hat... on Virtual-2"
    );
    assert_eq!(
        cut(w("2... on Virtual-2")),
        "2... on Virtual-2",
        "no dot or space runs into the ellipsis"
    );
    assert_eq!(
        cut(w("...Virtual-2")),
        "...Virtual-2",
        "the start gives way"
    );
    for width in w("...") + 1..w(label) {
        assert!(w(&cut(width).text) <= width, "{width}: {:?}", cut(width));
    }
    assert_eq!(
        r.ellipsize_keeping(label, 0, w(label) - 40, false, 11),
        r.ellipsize(label, w(label) - 40, false, 11)
    );
}
use crate::raster::{Canvas, Rect};
use crate::theme::{Color, FontConfig};

fn renderer() -> TextRenderer {
    TextRenderer::load(&FontConfig::default())
}

#[test]
fn line_metrics_are_memoised_per_size() {
    let r = renderer();
    let rect = Rect::new(0, 0, 100, 20);
    let a = r.baseline(rect, false, 11);
    let b = r.baseline(rect, true, 22);
    assert_eq!(r.metrics.borrow().len(), 2);
    assert_eq!(r.baseline(rect, false, 11), a);
    assert_eq!(r.baseline(rect, true, 22), b);
    assert_eq!(r.metrics.borrow().len(), 2);
}

#[test]
fn without_a_second_dialog_font_every_dialog_takes_the_ui_font() {
    let with = |spec: Option<&str>| {
        TextRenderer::load(&FontConfig {
            shell_dlg: spec.map(String::from),
            ..FontConfig::default()
        })
    };
    for spec in [None, Some("No Such Font Family"), Some("/no/such/dlg.ttf")] {
        let r = with(spec);
        assert!(!r.has_shell_dlg(), "{spec:?}");
        assert!(std::ptr::eq(r.dialog(DialogFont::ShellDlg), &r), "{spec:?}");
    }
}

#[test]
fn the_second_dialog_font_loads_by_family_or_file_on_the_ui_baseline() {
    crate::pins::fonts();
    let db = system_fonts(&[]);
    let Some((family, path)) = db.faces().find_map(|f| {
        let family = &f.families.first()?.0;
        match &f.source {
            fontdb::Source::File(p) if family != "Tahoma" && f.index == 0 => {
                Some((family.clone(), p.to_string_lossy().into_owned()))
            }
            _ => None,
        }
    }) else {
        return;
    };
    for spec in [family.clone(), path] {
        let r = TextRenderer::load(&FontConfig {
            shell_dlg: Some(spec.clone()),
            ..FontConfig::default()
        });
        assert!(r.has_shell_dlg(), "{spec}");
        assert!(r.has_face("Tahoma"), "the UI font stays: {spec}");
        let second = r.dialog(DialogFont::ShellDlg);
        assert!(second.has_face(&family), "{spec}");
        assert!(std::ptr::eq(r.dialog(DialogFont::Ui), &r));
        for h in 11..24 {
            let rect = Rect::new(0, 0, 50, h);
            for bold in [false, true] {
                assert_eq!(
                    second.baseline(rect, bold, 11),
                    r.baseline(rect, bold, 11),
                    "{spec} in a {h} px rect"
                );
            }
        }
    }
}

#[test]
fn a_bitmap_font_file_loads_as_the_second_dialog_font() {
    let path = "/usr/share/wine/fonts/sserife.fon";
    if !std::path::Path::new(path).exists() {
        return;
    }
    let r = TextRenderer::load(&FontConfig {
        shell_dlg: Some(path.into()),
        ..FontConfig::default()
    });
    let second = r.dialog(DialogFont::ShellDlg);
    assert!(r.has_shell_dlg());
    assert_eq!(['E', 'N'].map(|c| second.advance(c, false, 11)), [7, 8]);
}

#[test]
fn a_bitmap_font_doubles_its_strike_at_scale_2_and_else_takes_the_ui_font() {
    let path = "/usr/share/wine/fonts/sserife.fon";
    if !std::path::Path::new(path).exists() {
        return;
    }
    let r = TextRenderer::load(&FontConfig {
        shell_dlg: Some(path.into()),
        ..FontConfig::default()
    });
    let second = r.dialog(DialogFont::ShellDlg);
    let text = "Reprise Settings";
    let rect = Rect::new(0, 0, 120, 20);
    let draw = |font: &TextRenderer, size, scale| {
        let mut c = Canvas::with_scale(120, 20, scale);
        let ink = Color::rgb(255, 255, 255);
        font.draw(&mut c, rect, text, false, ink, Align::Left, size);
        c
    };
    let (one, two) = (draw(second, 11, 1), draw(second, 11, 2));
    let width = second.measure(text, false, 11);
    let right = (0..120)
        .filter(|&x| (0..20).any(|y| one.get(x, y) != 0))
        .max()
        .expect("the strike inks at scale 1")
        + 1;
    assert!(
        (width - 2..=width).contains(&right),
        "ink ends at {right}, measure gives {width}"
    );
    for y in 0..40 {
        for x in 0..240 {
            assert_eq!(
                two.pixels[y * 240 + x],
                one.pixels[y / 2 * 120 + x / 2],
                "device pixel ({x}, {y}) at scale 2"
            );
        }
    }
    assert_eq!(second.measure(text, false, 12), r.measure(text, false, 12));
    for scale in [1, 2] {
        let ui = draw(&r, 12, scale);
        assert!(ui.pixels.iter().any(|&p| p != 0), "UI ink at scale {scale}");
        assert_eq!(draw(second, 12, scale).pixels, ui.pixels, "scale {scale}");
    }
}

#[test]
fn a_stub_second_font_inks_its_pens() {
    let ui = renderer();
    let rect = Rect::new(0, 0, 60, 13);
    let Some(baseline) = ui.baseline(rect, false, 11) else {
        return;
    };
    let r = ui.with_shell_dlg(TextRenderer::stub(11, |c| if c == 'E' { 7 } else { 6 }));
    let second = r.dialog(DialogFont::ShellDlg);
    assert_eq!(second.measure("En d", false, 11), 25);
    let mut c = Canvas::new(60, 13);
    let ink = Color::rgb(255, 255, 255);
    second.draw(&mut c, rect, "En d", false, ink, Align::Left, 11);
    let dots: Vec<(i32, i32)> = (0..60)
        .flat_map(|x| (0..13).map(move |y| (x, y)))
        .filter(|&(x, y)| c.get(x, y) != 0)
        .collect();
    let row = baseline - 1;
    assert_eq!(dots, vec![(0, row), (7, row), (19, row)]);
}

#[test]
fn only_the_second_dialog_font_leads() {
    let ui = renderer();
    assert_eq!(ui.lead(), 0);
    assert_eq!(ui.dialog(DialogFont::ShellDlg).lead(), 0);
    let r = ui.with_shell_dlg(TextRenderer::stub(11, |_| 6));
    assert_eq!(r.lead(), 0);
    assert_eq!(r.dialog(DialogFont::ShellDlg).lead(), 1);
}

#[test]
fn measures_wider_for_longer_text() {
    let r = renderer();
    assert!(r.measure("Start", true, 11) > r.measure("S", true, 11));
    assert_eq!(r.measure("", true, 11), 0);
    assert!(r.measure("Start", false, 22) > r.measure("Start", false, 11));
}

#[test]
fn has_face_reports_loaded_family() {
    let r = renderer();
    assert!(r.has_face("Tahoma") || r.has_face("DejaVu Sans"));
    assert!(!r.has_face("No Such Font Family"));
}

#[test]
fn draws_pixels_inside_rect_only() {
    let r = renderer();
    let mut c = Canvas::new(60, 20);
    let rect = Rect::new(2, 2, 40, 16);
    r.draw(
        &mut c,
        rect,
        "Start",
        true,
        Color::rgb(255, 255, 255),
        Align::Left,
        11,
    );
    let inside = (0..60)
        .flat_map(|x| (0..20).map(move |y| (x, y)))
        .filter(|&(x, y)| c.get(x, y) != 0)
        .count();
    assert!(inside > 10, "expected glyph pixels");
    for x in 0..60 {
        for y in 0..20 {
            if c.get(x, y) != 0 {
                assert!(rect.contains(x, y), "pixel outside clip at {x},{y}");
            }
        }
    }
}

#[test]
fn mono_mode_yields_solid_pixels() {
    let r = TextRenderer::load(&FontConfig {
        antialias: false,
        ..FontConfig::default()
    });
    let mut c = Canvas::new(60, 20);
    r.draw(
        &mut c,
        Rect::new(0, 0, 60, 20),
        "Wg",
        true,
        Color::rgb(255, 255, 255),
        Align::Left,
        11,
    );
    for p in &c.pixels {
        assert!(
            *p == 0 || *p == 0xFFFFFFFF,
            "unexpected blended pixel {p:#x}"
        );
    }
    // `blit_mask` thresholds when antialias is off, so the coverage FreeType returned must
    // itself be bilevel.
    let cache = r.cache.borrow();
    assert!(!cache.is_empty(), "expected rasterized glyphs");
    for g in cache.values() {
        assert!(
            g.bitmap.iter().all(|&b| b == 0 || b == 255),
            "mono coverage has a blended byte"
        );
    }
}

#[test]
fn grayscale_mode_blends() {
    // Wine's Tahoma has bilevel bitmap strikes from 8 to 16 px but none at 14.
    let r = TextRenderer::load(&FontConfig {
        antialias: true,
        ..FontConfig::default()
    });
    let mut c = Canvas::new(60, 20);
    c.fill_rect(Rect::new(0, 0, 60, 20), Color::rgb(0, 0, 0));
    r.draw(
        &mut c,
        Rect::new(0, 0, 60, 20),
        "Wg",
        false,
        Color::rgb(255, 255, 255),
        Align::Left,
        14,
    );
    let partial = c.pixels.iter().any(|&p| p != 0xFF000000 && p != 0xFFFFFFFF);
    assert!(partial, "expected at least one antialiased pixel");
    assert!(
        r.cache
            .borrow()
            .values()
            .any(|g| g.bitmap.iter().any(|&b| b > 0 && b < 255)),
        "grayscale coverage is bilevel"
    );
}

#[test]
fn italic_is_the_families_slanted_face_when_installed() {
    let cfg = FontConfig {
        family: vec!["DejaVu Sans".into()],
        ..FontConfig::default()
    };
    let t = TextRenderer::load(&cfg);
    if !t.has_face("DejaVu Sans") {
        crate::pins::skip!("DejaVu Sans is not installed");
    }
    let slanted = t.italic();
    assert!(slanted.is_italic(), "DejaVu Sans Oblique");
    assert!(std::ptr::eq(slanted.italic(), slanted));
    let none = TextRenderer::fontless();
    assert!(std::ptr::eq(none.italic(), &none), "no config to load");
}

/// Tahoma has no italic face: its upright faces lean right, a stem's top ink right of
/// its foot.
#[test]
fn italic_shears_a_family_without_a_slanted_face() {
    crate::pins::fonts();
    let t = TextRenderer::load(&FontConfig::default());
    let slanted = t.italic();
    assert!(!std::ptr::eq(slanted, &t));
    assert!(!slanted.is_italic(), "no slanted face");
    let stem = |face: &TextRenderer| {
        let mut c = Canvas::new(20, 20);
        face.draw(
            &mut c,
            Rect::new(4, 2, 16, 16),
            "l",
            false,
            Color::rgb(0, 0, 0),
            Align::Left,
            11,
        );
        let ink: Vec<(i32, i32)> = (0..20)
            .flat_map(|y| (0..20).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) >> 24 != 0)
            .collect();
        let top = ink.iter().map(|p| p.1).min().unwrap();
        let foot = ink.iter().map(|p| p.1).max().unwrap();
        let left_at = |y: i32| ink.iter().filter(|p| p.1 == y).map(|p| p.0).min().unwrap();
        left_at(top) - left_at(foot)
    };
    assert_eq!(stem(&t), 0, "upright");
    assert!(stem(slanted) > 0, "leans right");
}

#[test]
fn an_italic_config_loads_an_italic_face_when_one_exists() {
    let db = system_fonts(&[]);
    let mut slanted: Vec<&str> = db
        .faces()
        .filter(|f| f.style == fontdb::Style::Italic)
        .filter_map(|f| f.families.first().map(|(name, _)| name.as_str()))
        .collect();
    slanted.sort_unstable();
    let Some(&family) = slanted.first() else {
        return;
    };
    let cfg = FontConfig {
        family: vec![family.into()],
        italic: true,
        ..FontConfig::default()
    };
    let t = TextRenderer::load(&cfg);
    assert!(t.has_face(family), "{family} loads");
    assert!(t.is_italic(), "{family} loads its italic face");
}

#[test]
fn center_alignment_moves_text_right() {
    let r = renderer();
    let mut left = Canvas::new(100, 20);
    let mut center = Canvas::new(100, 20);
    r.draw(
        &mut left,
        Rect::new(0, 0, 100, 20),
        "ab",
        false,
        Color::rgb(255, 255, 255),
        Align::Left,
        11,
    );
    r.draw(
        &mut center,
        Rect::new(0, 0, 100, 20),
        "ab",
        false,
        Color::rgb(255, 255, 255),
        Align::Center,
        11,
    );
    let first = |c: &Canvas| {
        (0..100)
            .find(|&x| (0..20).any(|y| c.get(x, y) != 0))
            .unwrap()
    };
    assert!(first(&center) > first(&left) + 20);
}

#[test]
fn glyph_cache_is_reused() {
    let r = renderer();
    assert_eq!(r.cache.borrow().len(), 0);
    r.measure("aa", false, 11);
    assert_eq!(r.cache.borrow().len(), 1);
    r.measure("ab", true, 11);
    assert_eq!(r.cache.borrow().len(), 3);
    r.measure("a", false, 12);
    assert_eq!(r.cache.borrow().len(), 4);
}

#[test]
fn tahoma_widths_match_hdmx() {
    let r = TextRenderer::load(&FontConfig {
        antialias: false,
        ..FontConfig::default()
    });
    crate::pins::fonts();
    assert_eq!(r.measure("Start", false, 11), 24);
    assert_eq!(r.measure("Start", true, 11), 29);
}

#[test]
fn the_cjk_chars_of_a_string_with_kana_or_hangul_take_its_language() {
    let r = TextRenderer::with_faces(None, None, false);
    let pieces = |text| r.pieces(text, false).map(|(.., p)| p).collect::<Vec<_>>();
    use crate::fontfallback::Lang::{Ja, Ko};
    assert_eq!(
        pieces("a漢の"),
        [
            Piece::Char('a'),
            Piece::Hinted('漢', Ja),
            Piece::Hinted('の', Ja)
        ]
    );
    assert_eq!(
        pieces("漢한"),
        [Piece::Hinted('漢', Ko), Piece::Hinted('한', Ko)]
    );
    assert_eq!(
        pieces("汉字"),
        [Piece::Char('汉'), Piece::Char('字')],
        "Han alone keeps the locale's order"
    );
    let han = |text| {
        (r.drawn(text, false).into_iter())
            .find(|d| d.text == "漢")
            .map(|d| d.piece)
    };
    assert_eq!(
        han("の\u{5D0}漢"),
        Some(Piece::Hinted('漢', Ja)),
        "a run past right-to-left text takes the whole string's"
    );
}

#[test]
fn a_caret_in_cjk_text_measures_its_prefix_in_the_whole_text_s_language() {
    let r = TextRenderer::cjk_stub(9, 12);
    let text = "漢字の";
    let drawn = r.measure_to(text, 6, false, 11);
    assert_eq!(drawn, 24, "the line draws its Han in Japanese");
    assert_eq!(r.pen_at(text, 6, false, 11), drawn);
    assert_eq!(r.selection_boxes(text, 3..6, false, 11), [(3..6, 12, 24)]);
}

#[test]
fn a_japanese_name_cut_to_kanji_draws_its_kanji_in_japanese() {
    use crate::fontfallback::Lang::Ja;
    let r = TextRenderer::cjk_stub(9, 12);
    let cut = r.ellipsize("漢字漢字の", 12 * 2 + 15, false, 11);
    assert_eq!(cut, "漢字...");
    assert_eq!(cut.lang, Some(Ja));
    let drawn = r.pinned(cut.lang);
    let pieces: Vec<_> = drawn
        .pieces(&cut.text, false)
        .map(|(.., p)| p)
        .take(2)
        .collect();
    assert_eq!(pieces, [Piece::Hinted('漢', Ja), Piece::Hinted('字', Ja)]);
    assert_eq!(
        drawn.measure(&cut.text, false, 11),
        12 * 2 + 15,
        "measured as it was cut"
    );
    let kept = r.ellipsize_keeping("漢字漢字の.txt", 4, 12 + 15 + 20, false, 11);
    assert_eq!((&*kept.text, kept.lang), ("漢....txt", Some(Ja)));
}

#[test]
fn a_wrapped_line_before_the_first_kana_draws_in_the_body_s_language() {
    use crate::fontfallback::Lang::Ja;
    let r = TextRenderer::cjk_stub(9, 12);
    let lines = wrap(&r, "漢字 字の", 12 * 2, 11);
    assert_eq!(lines, ["漢字", "字の"]);
    assert!(lines.iter().all(|l| l.lang == Some(Ja)));
    let first = &lines[0];
    let pieces: Vec<_> = (r.pinned(first.lang).pieces(&first.text, false))
        .map(|(.., p)| p)
        .collect();
    assert_eq!(pieces, [Piece::Hinted('漢', Ja), Piece::Hinted('字', Ja)]);
    let capped = wrap_capped(&r, "漢字 字の 漢字", 12 * 2 + 15, 11, false, 1);
    assert_eq!((&*capped[0].text, capped[0].lang), ("漢字...", Some(Ja)));
}

#[test]
fn a_cut_of_latin_text_pins_no_language() {
    let r = TextRenderer::cjk_stub(9, 12);
    assert_eq!(r.ellipsize("Printers", 20, false, 11).lang, None);
    assert!(
        wrap(&r, "Printers and Faxes", 40, 11)
            .iter()
            .all(|l| l.lang.is_none())
    );
    assert!(
        std::ptr::eq(r.pinned(None), &r),
        "an unpinned cut draws with the renderer itself"
    );
}

fn missing_chars(r: &TextRenderer, n: usize) -> Vec<char> {
    let face = r.face(false).expect("a face");
    let v: Vec<char> = (0x10_0000u32..0x10_FFFD)
        .filter_map(char::from_u32)
        .filter(|&ch| face.get_char_index(ch as usize).is_none())
        .filter(|&ch| {
            r.fallback_face(ch, false, false, None).is_none()
                && r.fallback_face(ch, true, false, None).is_none()
        })
        .take(n)
        .collect();
    assert_eq!(v.len(), n, "the faces cover the private use plane");
    v
}

#[test]
fn a_char_the_ui_face_lacks_draws_from_a_fallback_face() {
    let r = TextRenderer::load(&FontConfig {
        antialias: true,
        ..FontConfig::default()
    });
    let face = r.face(false).expect("a face");
    if face.get_char_index('中' as usize).is_some()
        || !matches!(
            crate::fontfallback::fontconfig_face_for('中', false, false, None),
            Ok(Some(_))
        )
    {
        return;
    }
    let draw = |text: &str| {
        let mut c = Canvas::new(40, 20);
        let white = Color::rgb(255, 255, 255);
        r.draw(
            &mut c,
            Rect::new(0, 0, 40, 20),
            text,
            false,
            white,
            Align::Left,
            11,
        );
        c.pixels
    };
    let han = draw("中");
    assert!(han.iter().any(|&p| p != 0), "the glyph inks");
    let graded = han.iter().any(|&p| p != 0 && (p >> 16) & 0xFF != 0xFF);
    assert!(graded, "a fallback glyph is smoothed");
    assert!(r.advance('中', false, 11) >= 8, "a full-width advance");
    let notdef = r.advance(missing_chars(&r, 1)[0], false, 11);
    assert_ne!(han, draw("\u{10FFFD}"), "not the notdef box ({notdef} px)");
}

#[test]
fn mono_text_draws_a_fallback_char_from_a_bitmap_face_at_scale_1_only() {
    let r = TextRenderer::load(&FontConfig {
        antialias: false,
        ..FontConfig::default()
    });
    let face = r.face(false).expect("a face");
    if face.get_char_index('中' as usize).is_some()
        || !matches!(
            crate::fontfallback::fontconfig_face_for('中', false, false, None),
            Ok(Some(_))
        )
    {
        return;
    }
    let bitmap = r.fallback_face('中', false, true, None).is_some_and(|f| {
        let strikes = fixed_sizes(&f)
            .iter()
            .map(|s| ((s.y_ppem + 32) >> 6) as u32);
        fallback_strike(strikes, 11).is_some()
    });
    let draw = |scale: i32| {
        let mut c = Canvas::with_scale(40, 20, scale);
        let white = Color::rgb(255, 255, 255);
        r.draw(
            &mut c,
            Rect::new(0, 0, 40, 20),
            "中",
            false,
            white,
            Align::Left,
            11,
        );
        c
    };
    let is_mono = |c: &Canvas| c.pixels.iter().all(|&p| p == 0 || p == 0xFFFF_FFFF);
    let (one, two) = (draw(1), draw(2));
    assert!(one.pixels.iter().any(|&p| p != 0), "the glyph inks");
    assert_eq!(
        is_mono(&one),
        bitmap,
        "mono from a bitmap face, else smoothed"
    );
    assert!(
        two.pixels.iter().any(|&p| p != 0),
        "the glyph inks at scale 2"
    );
    assert!(!is_mono(&two), "smoothed outline at scale 2");
}

/// A BDF face with one strike at `px` whose only glyph, 中, is a solid `px` x `px` block.
pub(super) fn block_strike_face(px: u32) -> (PathBuf, Face) {
    let row = format!("{:06X}", ((1u32 << px) - 1) << (24 - px));
    let rows = vec![row; px as usize].join("\n");
    let bdf = format!(
        "STARTFONT 2.1\nFONT -reprise-block-medium-r-normal--{px}-{d}-75-75-c-{d}-iso10646-1\n\
         SIZE {px} 75 75\nFONTBOUNDINGBOX {px} {px} 0 -2\nSTARTPROPERTIES 5\nPIXEL_SIZE {px}\n\
         FONT_ASCENT {a}\nFONT_DESCENT 2\nCHARSET_REGISTRY \"ISO10646\"\nCHARSET_ENCODING \"1\"\n\
         ENDPROPERTIES\nCHARS 1\nSTARTCHAR U+4E2D\nENCODING 20013\nSWIDTH 1000 0\n\
         DWIDTH {px} 0\nBBX {px} {px} 0 -2\nBITMAP\n{rows}\nENDCHAR\nENDFONT\n",
        d = px * 10,
        a = px - 2,
    );
    let path = std::env::temp_dir().join(format!("reprise-block-{px}-{}.bdf", std::process::id()));
    std::fs::write(&path, bdf).expect("write the BDF");
    let lib = Library::init().expect("FreeType");
    let face = super::fonts::open_face(&lib, &path, 0).expect("FreeType opens the BDF");
    (path, face)
}

#[test]
fn a_bitmap_strike_at_the_device_size_draws_only_for_an_output_at_scale_1() {
    let r = TextRenderer::load(&FontConfig {
        antialias: false,
        ..FontConfig::default()
    });
    if r.face(false)
        .is_none_or(|f| f.get_char_index('中' as usize).is_some())
    {
        return;
    }
    let (path, face) = block_strike_face(22);
    let at_2 = r.for_output(2);
    for t in [&r, at_2] {
        t.fallback_mono.borrow_mut().pick(
            '中',
            false,
            |f: &Face, c| f.get_char_index(c as usize).is_some(),
            |_, _| Some((path.clone(), 0)),
            |_| Some(face.clone()),
        );
    }
    let draw = |t: &TextRenderer| {
        let mut c = Canvas::new(40, 30);
        let white = Color::rgb(255, 255, 255);
        t.draw(
            &mut c,
            Rect::new(0, 0, 40, 30),
            "中",
            false,
            white,
            Align::Left,
            22,
        );
        c
    };
    let lit = |c: &Canvas| c.pixels.iter().filter(|&&p| p == 0xFFFF_FFFF).count();
    let (one, two) = (draw(&r), draw(at_2));
    std::fs::remove_file(&path).ok();
    assert_eq!(
        lit(&one),
        22 * 22,
        "the 22 px strike's block at output scale 1"
    );
    assert!(
        two.pixels.iter().any(|&p| p != 0),
        "the glyph inks at output scale 2"
    );
    assert_ne!(lit(&two), 22 * 22, "no strike block at output scale 2");
    if let Ok(Some(_)) = crate::fontfallback::fontconfig_face_for('中', false, false, None) {
        assert!(
            two.pixels.iter().any(|&p| p != 0 && p != 0xFFFF_FFFF),
            "smoothed outline at output scale 2"
        );
    }
    assert!(std::ptr::eq(r.for_output(1), &r), "itself at scale 1");
}

#[test]
fn missing_chars_share_one_notdef_entry() {
    let r = renderer();
    let missing: String = missing_chars(&r, 200).into_iter().collect();
    let first = missing.chars().next().unwrap();
    let notdef = r.advance(first, false, 11);
    assert_eq!(r.measure(&missing, false, 11), notdef * 200);
    assert_eq!(r.cache.borrow().len(), 1, "one notdef entry for all 200");
    r.measure(&missing, true, 11);
    assert_eq!(r.cache.borrow().len(), 2, "one notdef entry per weight");
}

#[test]
fn a_title_of_private_use_or_unassigned_chars_asks_fontconfig_a_handful_of_times() {
    let r = renderer();
    let asked = || crate::fontfallback::FONTCONFIG_ASKS.get();
    let text = |from: u32| -> String { (from..).filter_map(char::from_u32).take(300).collect() };
    let before = asked();
    r.measure(&text(0x10_0000), false, 11);
    assert!(
        asked() - before <= 12,
        "at most two asks per block, three blocks, two fallback caches; asked {}",
        asked() - before
    );
    let before = asked();
    r.measure(&text(0x4_0000), false, 11);
    assert_eq!(asked(), before, "unassigned chars ask nothing");
}

#[test]
fn glyph_cache_never_exceeds_its_cap() {
    let r = renderer();
    let face = r.face(false).expect("a face");
    let present: Vec<char> = (0x20u32..0x3_0000)
        .filter_map(char::from_u32)
        .filter(|&ch| face.get_char_index(ch as usize).is_some())
        .take(600)
        .collect();
    let mut peak = 0;
    'fill: for size in 8..40 {
        for bold in [false, true] {
            for &ch in &present {
                r.advance(ch, bold, size);
                let len = r.cache.borrow().len();
                assert!(len <= GLYPH_CAP, "cache holds {len}, cap {GLYPH_CAP}");
                peak = peak.max(len);
                if peak == GLYPH_CAP && len < 10 {
                    break 'fill;
                }
            }
        }
    }
    assert_eq!(peak, GLYPH_CAP, "the fill reaches the cap");
    assert!(
        r.cache.borrow().len() < 10,
        "the cache was cleared at the cap"
    );
}

#[test]
fn a_cleared_cache_draws_and_measures_the_same() {
    let r = renderer();
    let odd = missing_chars(&r, 1)[0];
    let text = format!("Start Wg{odd}é");
    let snapshot = |r: &TextRenderer| {
        let mut c = Canvas::new(120, 20);
        r.draw(
            &mut c,
            Rect::new(0, 0, 120, 20),
            &text,
            true,
            Color::rgb(255, 255, 255),
            Align::Left,
            11,
        );
        let advances: Vec<i32> = text.chars().map(|ch| r.advance(ch, true, 11)).collect();
        (c.pixels, advances)
    };
    let before = snapshot(&r);
    let mut size = 12;
    let mut ch = 0x21u32;
    while r.cache.borrow().len() > 1 {
        if let Some(c) = char::from_u32(ch) {
            r.advance(c, false, size);
        }
        ch += 1;
        if ch == 0x2000 {
            ch = 0x21;
            size += 1;
        }
    }
    assert_eq!(snapshot(&r), before);
}

#[test]
fn font_database_is_rescanned_only_for_a_missing_preferred_family() {
    let db = system_fonts(&[]);
    let present = db
        .faces()
        .find_map(|f| f.families.first())
        .map(|(name, _)| name.clone())
        .expect("a system font");
    let missing = "No Such Font Family".to_string();
    assert!(!needs_scan(&db, &[]));
    assert!(!needs_scan(&db, std::slice::from_ref(&present)));
    assert!(!needs_scan(&db, &[present.clone(), missing.clone()]));
    assert!(needs_scan(&db, &[missing, present]));
}

#[test]
fn a_missing_family_keeps_the_database_while_the_font_directories_hold() {
    let missing = ["No Such Font Family".to_string()];
    let first = system_fonts(&missing);
    let again = system_fonts(&missing);
    assert!(std::sync::Arc::ptr_eq(&first, &again), "not read again");
}

#[test]
fn span_is_the_prefix_width_and_the_char_advance() {
    let r = renderer();
    let text = "Séarch";
    for (i, ch) in text.chars().enumerate() {
        let prefix: String = text.chars().take(i).collect();
        assert_eq!(
            r.span(text, i, true, 11),
            (r.measure(&prefix, true, 11), r.advance(ch, true, 11))
        );
    }
    assert_eq!(r.span(text, 6, false, 11), (r.measure(text, false, 11), 0));
    assert_eq!(
        r.span_and_measure(text, 2, true, 11),
        (
            r.measure("Sé", true, 11),
            r.advance('a', true, 11),
            r.measure(text, true, 11)
        )
    );
}

#[test]
fn wrap_chars_fills_lines_to_the_column_count() {
    assert_eq!(
        wrap_chars("aaa bbb cc dddd", 7),
        vec!["aaa bbb", "cc dddd"],
        "a line takes a word that ends exactly on the column"
    );
    assert_eq!(wrap_chars("one\ntwo three", 20), vec!["one", "two three"]);
    assert_eq!(
        wrap_chars("toolongword x", 4),
        vec!["tool", "ongw", "ord", "x"]
    );
    assert!(wrap_chars("  ", 10).is_empty(), "blank text has no lines");
}

#[test]
fn wrap_never_breaks_at_a_no_break_space() {
    assert_eq!(
        wrap_chars("was recovered (1\u{a0}of\u{a0}2).", 17),
        vec!["was recovered", "(1\u{a0}of\u{a0}2)."]
    );
}

#[test]
fn wrap_chars_breaks_a_long_word_after_its_last_separator_that_fits() {
    assert_eq!(
        wrap_chars("in /srv/projects/Downloads/archive", 18),
        vec!["in", "/srv/projects/", "Downloads/archive"]
    );
    assert_eq!(
        wrap_chars("a_very-long.name", 7),
        vec!["a_very-", "long.", "name"]
    );
    assert_eq!(wrap_chars("/abcdef", 3), vec!["/ab", "cde", "f"]);
    assert_eq!(
        wrap_chars("ab", 0),
        vec!["a", "b"],
        "a line holds one char at least"
    );
}

#[test]
fn wrap_breaks_a_word_wider_than_the_line_at_the_widest_prefix() {
    let r = renderer();
    let word = "ProjectArchiveWithoutAnySpacesInItsName";
    let max_w = r.measure(word, false, 11) / 3;
    let lines = wrap(&r, word, max_w, 11);
    assert!(lines.len() >= 3, "{lines:?}");
    assert_eq!(super::cut::texts(&lines).concat(), word);
    for pair in lines.windows(2) {
        assert!(
            r.measure(&pair[0].text, false, 11) <= max_w,
            "{pair:?} fits {max_w}"
        );
        let more = format!("{}{}", pair[0].text, pair[1].text.chars().next().unwrap());
        assert!(
            r.measure(&more, false, 11) > max_w,
            "{more:?} is over {max_w}"
        );
    }
}

#[test]
fn wrap_keeps_words_that_fit_whole() {
    let r = renderer();
    let body = "Original folder /srv/projects/Documents";
    let max_w = r.measure("/srv/projects/Documents", false, 11);
    assert_eq!(
        wrap(&r, body, max_w, 11),
        vec!["Original folder", "/srv/projects/Documents"]
    );
}

#[test]
fn wrap_breaks_on_width_and_newlines() {
    let r = renderer();
    assert_eq!(
        wrap(&r, "one two\nthree", 10_000, 11),
        vec!["one two", "three"]
    );
    assert!(wrap(&r, "aaaa bbbb cccc dddd eeee ffff", 40, 11).len() > 1);
}

#[test]
fn wrap_capped_keeps_the_head_of_the_wrap_and_ends_a_cut_in_an_ellipsis() {
    let r = renderer();
    let body = "word ".repeat(400) + &"x".repeat(2000);
    let full = wrap(&r, &body, 120, 11);
    let capped = wrap_capped(&r, &body, 120, 11, false, 3);
    assert_eq!(capped.len(), 3);
    assert_eq!(capped[..2], full[..2]);
    assert!(
        capped[2].text.ends_with("..."),
        "{:?} ends in ...",
        capped[2]
    );
    assert!(r.measure(&capped[2].text, false, 11) <= 120);
    let short = wrap_capped(&r, "one two", 120, 11, false, 3);
    assert_eq!(short, ["one two"], "a body that fits is not cut");
    let three = wrap_capped(&r, "one\ntwo\nthree", 120, 11, false, 3);
    assert_eq!(
        three,
        ["one", "two", "three"],
        "exactly max lines is not cut"
    );
    let blank = wrap_capped(&r, "\n\nfoo", 120, 11, false, 1);
    assert_eq!(
        blank,
        ["..."],
        "blank lines cut before the text still show the cut"
    );
    assert!(wrap_capped(&r, " \n ", 120, 11, false, 1).is_empty());
}

#[test]
fn wrap_fills_each_line_to_the_measured_width() {
    let r = renderer();
    let body = "The quick brown fox jumps over the lazy dog and keeps running past the fence";
    for bold in [false, true] {
        for max_w in [60, 90, 150] {
            let lines = wrap_bold(&r, body, max_w, 11, bold);
            assert_eq!(super::cut::texts(&lines).join(" "), body);
            for pair in lines.windows(2) {
                assert!(
                    r.measure(&pair[0].text, bold, 11) <= max_w,
                    "{pair:?} fits {max_w}"
                );
                let next = pair[1].text.split(' ').next().unwrap();
                let joined = format!("{} {next}", pair[0].text);
                assert!(
                    r.measure(&joined, bold, 11) > max_w,
                    "{joined:?} is over {max_w}"
                );
            }
        }
    }
}

fn ink_box(c: &Canvas) -> (i32, i32, i32, i32) {
    let w = c.device_size().0 as i32;
    let mut b = (i32::MAX, i32::MAX, 0, 0);
    for (i, &p) in c.pixels.iter().enumerate() {
        if p != 0 {
            let (x, y) = (i as i32 % w, i as i32 / w);
            b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
        }
    }
    b
}

#[test]
fn text_on_a_scale_2_canvas_is_rasterized_at_twice_the_size_on_the_same_layout() {
    let r = renderer();
    let draw = |s: i32| {
        let mut c = Canvas::with_scale(60, 20, s);
        let rect = Rect::new(4, 0, 56, 20);
        r.draw(
            &mut c,
            rect,
            "HHH",
            false,
            Color::rgb(0, 0, 0),
            Align::Left,
            11,
        );
        ink_box(&c)
    };
    let (a, b) = (draw(1), draw(2));
    assert!(a.2 > a.0, "expected ink at scale 1");
    let near = |got: i32, want: i32| (got - want).abs() <= 2;
    assert!(near(b.0, 2 * a.0), "left edge {b:?} is twice {a:?}");
    assert!(
        near(b.1, 2 * a.1) && near(b.3, 2 * a.3),
        "rows {b:?} are twice {a:?}"
    );
    assert!(near(b.2, 2 * a.2), "right edge {b:?} is twice {a:?}");
}

#[test]
fn coverage_unpacks_every_bitmap_depth() {
    use freetype::ffi::{
        FT_Bitmap, FT_PIXEL_MODE_GRAY, FT_PIXEL_MODE_GRAY2, FT_PIXEL_MODE_GRAY4, FT_PIXEL_MODE_MONO,
    };
    let expand = |mode, pitch: i32, mut buf: Vec<u8>| {
        let raw = FT_Bitmap {
            rows: 2,
            width: 5,
            pitch,
            buffer: buf.as_mut_ptr(),
            num_grays: 0,
            pixel_mode: mode as _,
            palette_mode: 0,
            palette: std::ptr::null_mut(),
        };
        // SAFETY: `raw` and `buf` outlive the bitmap, whose buffer holds `pitch * rows` bytes.
        coverage(&unsafe { freetype::Bitmap::from_raw(&raw) })
    };
    let want = vec![255, 0, 255, 0, 255, 0, 0, 0, 0, 255];
    assert_eq!(expand(FT_PIXEL_MODE_MONO, 1, vec![0xA8, 0x08]), want);
    assert_eq!(
        expand(FT_PIXEL_MODE_GRAY2, 2, vec![0xCC, 0xC0, 0x00, 0x40]),
        [255, 0, 255, 0, 255, 0, 0, 0, 0, 85]
    );
    assert_eq!(
        expand(
            FT_PIXEL_MODE_GRAY4,
            3,
            vec![0xF0, 0xF0, 0xF0, 0x00, 0x00, 0x80]
        ),
        [255, 0, 255, 0, 255, 0, 0, 0, 0, 136]
    );
    assert_eq!(expand(FT_PIXEL_MODE_GRAY, 5, want.clone()), want);
}

#[test]
fn the_family_with_the_most_of_some_characters_is_an_installed_one() {
    let (family, n) = super::family_with_most(&['a', 'b', '\u{10FFFE}'], "").expect("a font");
    assert_eq!(n, 2);
    assert!(super::families().contains(&family), "{family}");
    assert_eq!(super::family_with_most(&['\u{10FFFE}'], ""), None);
    let next = super::family_with_most(&['a', 'b'], &family);
    assert!(
        next.is_some_and(|(f, _)| f != family),
        "the family left out"
    );
}

#[test]
fn a_deferred_renderer_reads_its_fonts_on_first_use_and_draws_as_a_loaded_one() {
    let cfg = FontConfig {
        shell_dlg: Some("Tahoma".into()),
        ..FontConfig::default()
    };
    let (late, loaded) = (TextRenderer::deferred(&cfg), TextRenderer::load(&cfg));
    assert!(!late.has_read_fonts() && loaded.has_read_fonts());
    assert_eq!(
        late.measure("Volume", false, 11),
        loaded.measure("Volume", false, 11)
    );
    assert!(late.has_read_fonts());
    assert_eq!(late.has_shell_dlg(), loaded.has_shell_dlg());
    for made in [TextRenderer::deferred(&cfg), TextRenderer::load(&cfg)] {
        assert_eq!(
            made.for_output(2).measure("Volume", true, 22),
            loaded.for_output(2).measure("Volume", true, 22),
            "a copy made before any text was measured has the faces"
        );
    }
}

#[test]
fn families_are_sorted_each_once() {
    let all = super::families();
    let mut sorted = all.clone();
    sorted.sort_by_cached_key(|n| (n.to_lowercase(), n.clone()));
    sorted.dedup();
    assert_eq!(all, sorted);
    assert!(all.iter().all(|n| !n.starts_with('.')), "no dot family");
}

#[test]
#[should_panic(expected = "Trebuchet MS (/usr/share/fonts/TTF/trebuc.ttf) for [\"Trebuchet MS\"]")]
fn a_glyph_from_a_face_found_outside_the_test_fonts_fails_the_pin() {
    let dir = crate::pins::fonts();
    let mut t = TextRenderer::from_file(&dir.join("tahoma.ttf"), 0).expect("Tahoma");
    t.faces_mut().regular.as_mut().unwrap().stray = fonts::stray_note(
        std::path::Path::new("/usr/share/fonts/TTF/trebuc.ttf"),
        "Trebuchet MS",
        || "[\"Trebuchet MS\"]".into(),
    );
    t.measure("A", false, 11);
}

#[test]
fn the_test_fonts_and_dejavu_are_the_test_set() {
    let dir = crate::pins::fonts();
    let dejavu = std::path::Path::new("/usr/share/fonts/TTF/DejaVuSans.ttf");
    assert!(fonts::stray_note(&dir.join("tahoma.ttf"), "Tahoma", String::new).is_none());
    assert!(fonts::stray_note(dejavu, "DejaVu Sans", String::new).is_none());
}

#[test]
fn ink_cut_by_a_line_too_short_for_it_is_listed_and_a_scrolled_view_cut_is_not() {
    crate::pins::fonts();
    let r = TextRenderer::load(&FontConfig::default());
    let mut c = Canvas::new(200, 60);
    let black = Color::rgb(0, 0, 0);
    let ((), cuts) = crate::pins::clipped_ink(|| {
        r.draw(
            &mut c,
            Rect::new(0, 0, 200, 13),
            "Volume",
            false,
            black,
            Align::Left,
            11,
        );
        r.draw_clipped(
            &mut c,
            Rect::new(0, 20, 200, 13),
            Rect::new(0, 26, 200, 30),
            "Scrolled",
            false,
            black,
            Align::Left,
            11,
        );
    });
    assert_eq!(
        cuts,
        [],
        "11 px text fits a 13 px line, and a viewport cut is the view's"
    );
    let ((), cuts) = crate::pins::clipped_ink(|| {
        r.draw(
            &mut c,
            Rect::new(0, 0, 200, 13),
            "Volume",
            false,
            black,
            Align::Left,
            22,
        );
        r.draw(
            &mut c,
            Rect::new(0, 20, 20, 30),
            "Wide",
            false,
            black,
            Align::Left,
            11,
        );
    });
    let cut: Vec<_> = cuts
        .iter()
        .map(|c| (c.text.as_str(), c.rows > 0, c.cols > 0))
        .collect();
    assert_eq!(cut, [("Volume", true, false), ("Wide", false, true)]);
    let ((), cuts) = crate::pins::clipped_ink(|| {});
    assert_eq!(cuts, []);
    r.draw(
        &mut c,
        Rect::new(0, 0, 200, 13),
        "Volume",
        false,
        black,
        Align::Left,
        22,
    );
    assert!(
        !crate::pins::watching_clips(),
        "nothing is noted outside a watch"
    );
}

#[test]
fn a_left_aligned_line_keeps_a_first_glyph_that_hooks_left_of_its_pen() {
    crate::pins::fonts();
    let r = TextRenderer::load(&FontConfig {
        family: vec!["DejaVu Sans".into()],
        ..FontConfig::default()
    });
    assert!(r.ink_before("JPEG Image", false, 11) > 0);
    let black = Color::rgb(0, 0, 0);
    let mut cut = Vec::new();
    for s in [1, 2] {
        let mut c = Canvas::with_scale(120, 40, s);
        let roomy = Rect::new(10, 2, 100, 16);
        let ((), cuts) = crate::pins::clipped_ink(|| {
            r.draw(&mut c, roomy, "JPEG Image", false, black, Align::Left, 11);
        });
        cut.extend(cuts.into_iter().map(|c| (s, c.text, c.cols)));
    }
    assert_eq!(cut, Vec::new(), "(scale, line, ink columns cut)");
}

#[test]
fn a_tahoma_j_that_hooks_left_of_its_pen_starts_its_ink_at_the_rect_edge() {
    crate::pins::fonts();
    let r = TextRenderer::load(&FontConfig::default());
    let black = Color::rgb(0, 0, 0);
    let rect = Rect::new(10, 2, 100, 30);
    let mut moved = Vec::new();
    for px in 8..=24 {
        let lead = r.ink_before("jpeg", false, px);
        assert_eq!(r.hook_room("jpeg", false, px, rect.width), lead, "{px} px");
        assert_eq!(r.hook_room("Jobs", false, px, rect.width), 0, "{px} px");
        let mut c = Canvas::with_scale(120, 34, 1);
        let ((), cuts) = crate::pins::clipped_ink(|| {
            r.draw(&mut c, rect, "jpeg", false, black, Align::Left, px);
        });
        assert_eq!(cuts.len(), 0, "{px} px: no ink cut");
        let first = (c.pixels.iter().enumerate())
            .filter(|&(_, &p)| p >> 24 != 0)
            .map(|(i, _)| i as i32 % 120)
            .min();
        if lead > 0 {
            moved.push((px, lead));
            assert_eq!(
                first,
                Some(rect.x),
                "{px} px: the hook's ink starts at the rect's x"
            );
        } else {
            assert!(first >= Some(rect.x), "{px} px: ink starts in the rect");
        }
    }
    let shifted = [14, 17, 18, 19, 20, 21, 22, 23, 24].map(|px| (px, 1));
    assert_eq!(moved, shifted, "(px, pen moved right by)");
}

#[test]
fn draw_inks_a_clear_canvas_where_it_inks_an_opaque_one_at_scale_1_and_2() {
    crate::pins::fonts();
    let r = TextRenderer::load(&FontConfig::default());
    let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(0xFF, 0xFF, 0xFF));
    let rect = Rect::new(10, 4, 100, 16);
    let ink_box = |c: &Canvas, inked: &dyn Fn(u32) -> bool| {
        let w = c.device_size().0 as usize;
        let at: Vec<_> = (c.pixels.iter().enumerate())
            .filter(|&(_, &p)| inked(p))
            .map(|(i, _)| (i % w, i / w))
            .collect();
        let xs = at.iter().map(|p| p.0);
        let ys = at.iter().map(|p| p.1);
        (xs.clone().min(), ys.clone().min(), xs.max(), ys.max())
    };
    for s in [1, 2] {
        let mut clear = Canvas::with_scale(120, 24, s);
        r.draw(&mut clear, rect, "Jobs", false, black, Align::Left, 11);
        let mut opaque = Canvas::with_scale(120, 24, s);
        opaque.fill_rect(opaque.bounds(), white);
        r.draw(&mut opaque, rect, "Jobs", false, black, Align::Left, 11);
        let drawn = ink_box(&opaque, &|p| p != white.argb());
        assert!(drawn.0.is_some(), "scale {s}: draw inks");
        assert_eq!(ink_box(&clear, &|p| p >> 24 != 0), drawn, "scale {s}");
    }
}

/// Every printable ASCII char at either end of a run, Tahoma and DejaVu Sans, mono and
/// antialiased, 11 to 17 px, regular and bold.
fn each_end_glyph(mut f: impl FnMut(&TextRenderer, String, bool, u32, &str)) {
    for (family, antialias) in ["Tahoma", "DejaVu Sans"]
        .into_iter()
        .flat_map(|f| [(f, false), (f, true)])
    {
        let r = TextRenderer::load(&FontConfig {
            family: vec![family.into()],
            antialias,
            ..FontConfig::default()
        });
        for px in 11..=17 {
            for bold in [false, true] {
                for ch in ('!'..='~').filter(char::is_ascii_graphic) {
                    let what = format!("{family} aa {antialias} {px} px bold {bold}");
                    f(&r, format!("{ch}o{ch}"), bold, px, &what);
                }
            }
        }
    }
}

#[test]
fn a_run_fitted_to_its_advances_or_its_ink_keeps_its_ink_at_scale_2_as_at_scale_1() {
    crate::pins::fonts();
    let mut cut = Vec::new();
    each_end_glyph(|r, run, bold, px, what| {
        let h = 3 * px as i32;
        let fits = [
            ("advances", r.measure(&run, bold, px)),
            ("ink", r.ink_width(&run, bold, px)),
        ];
        for (fit, w) in fits {
            let rect = Rect::new(4, 0, w, h);
            let cols = |s| {
                let mut c = Canvas::with_scale(40 + h as u32, h as u32, s);
                let black = Color::rgb(0, 0, 0);
                let ((), cuts) = crate::pins::clipped_ink(|| {
                    r.draw(&mut c, rect, &run, bold, black, Align::Left, px);
                });
                cuts.iter().map(|c| c.cols).sum::<u32>()
            };
            if cols(1) == 0 && cols(2) > 0 {
                cut.push(format!(
                    "{what}, fitted to its {fit}: {run:?} {} cols",
                    cols(2)
                ));
            }
        }
    });
    assert!(cut.is_empty(), "{}", cut.join("\n"));
}

#[test]
fn a_run_as_wide_as_its_ink_reach_keeps_its_ink_at_scale_1_and_2() {
    crate::pins::fonts();
    let tahoma = TextRenderer::load(&FontConfig {
        family: vec!["Tahoma".into()],
        ..FontConfig::default()
    });
    assert!(
        tahoma.ink_after("only if", false, 17) > 0,
        "Tahoma's f overhangs"
    );
    assert_eq!(tahoma.ink_after("only io", false, 17), 0);
    let mut cut = Vec::new();
    each_end_glyph(|r, run, bold, px, what| {
        let h = 3 * px as i32;
        let rect = Rect::new(4, 0, r.ink_reach(&run, bold, px), h);
        for s in [1, 2] {
            let mut c = Canvas::with_scale(40 + h as u32, h as u32, s);
            let ((), cuts) = crate::pins::clipped_ink(|| {
                r.draw(
                    &mut c,
                    rect,
                    &run,
                    bold,
                    Color::rgb(0, 0, 0),
                    Align::Left,
                    px,
                );
            });
            if let Some(c) = cuts.first() {
                cut.push(format!("{what} @{s}: {run:?} {} cols", c.cols));
            }
        }
    });
    assert!(cut.is_empty(), "{}", cut.join("\n"));
}

#[test]
fn a_glyph_with_room_in_its_line_draws_at_scale_2_where_its_pen_puts_it() {
    crate::pins::fonts();
    let mut moved = Vec::new();
    each_end_glyph(|r, run, bold, px, what| {
        let h = 3 * px as i32;
        let baseline = r.baseline(Rect::new(0, 0, 1, h), bold, px).unwrap();
        let draw = |line: Option<Rect>| {
            let mut c = Canvas::with_scale(60 + h as u32, h as u32, 2);
            let line = line.unwrap_or(c.bounds());
            r.draw_run(
                &mut c,
                20,
                baseline,
                line,
                &run,
                bold,
                Color::rgb(0, 0, 0),
                px,
            );
            c.pixels
        };
        let room = Rect::new(17, 0, r.measure(&run, bold, px) + 6, h);
        if draw(Some(room)) != draw(None) {
            moved.push(format!("{what}: {run:?}"));
        }
    });
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

#[test]
fn a_mnemonic_underline_at_scale_2_moves_with_its_glyph() {
    crate::pins::fonts();
    let (mut wrong, mut moved) = (Vec::new(), 0);
    each_end_glyph(|r, run, bold, px, what| {
        let ch = run.chars().next().unwrap();
        if ch == '&' {
            return;
        }
        let h = 3 * px as i32;
        let w = 40 + h as u32;
        let black = Color::rgb(0, 0, 0);
        let fitted = Rect::new(4, 0, r.measure(&run, bold, px), h);
        let baseline = r.baseline(fitted, bold, px).unwrap();
        let last = run.len() - ch.len_utf8();
        let dx = r.caret_x(&run, last, fitted.x, bold, px, 2);
        let ul_row = 2 * (baseline + 1) * 2 * w as i32;
        let left = |c: &Canvas, rows: std::ops::Range<i32>| {
            rows.flat_map(|y| (0..2 * w as i32).map(move |x| (x, y)))
                .filter(|&(x, y)| c.pixels[(y * 2 * w as i32 + x) as usize] != 0)
                .map(|(x, _)| x)
                .min()
        };
        let mut plain = Canvas::with_scale(w, h as u32, 2);
        r.draw(&mut plain, fitted, &run, bold, black, Align::Left, px);
        if plain.pixels[ul_row as usize..][..4 * w as usize]
            .iter()
            .any(|&p| p != 0)
        {
            return;
        }
        let mut marked = Canvas::with_scale(w, h as u32, 2);
        let label = format!("{}&{ch}", &run[..run.len() - ch.len_utf8()]);
        r.draw_marked(&mut marked, fitted, &label, bold, black, Align::Left, px, 1);
        let ul = left(&marked, 2 * (baseline + 1)..2 * (baseline + 2));
        let glyph = |line: Option<Rect>| {
            let mut c = Canvas::with_scale(w, h as u32, 2);
            let all = c.bounds();
            let line = line.unwrap_or(all);
            let part = last..run.len();
            r.draw_part(
                &mut c, fitted.x, baseline, all, line, &run, part, bold, black, px,
            );
            left(&c, 0..2 * h)
        };
        let (Some(ul), Some(at), Some(free)) = (ul, glyph(Some(fitted)), glyph(None)) else {
            return;
        };
        moved += (at != free) as usize;
        if ul - dx != at - free {
            wrong.push(format!(
                "{what}: {run:?} glyph moved {} underline {}",
                at - free,
                ul - dx
            ));
        }
    });
    assert!(
        moved > 0,
        "some last glyph moves in a rect fitted to its advances"
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_smooth_glyphs_fringe_under_an_eighth_of_coverage_is_not_drawn_ink() {
    let glyph = |bitmap: Vec<u8>, smooth| Glyph {
        width: bitmap.len(),
        bitmap,
        height: 1,
        left: 2,
        top: 0,
        advance: 4,
        smooth,
        colour: None,
        source: None,
    };
    assert_eq!(
        glyph(vec![0x1f, 0xff, 0x20], true).drawn_span(),
        Some((3, 5))
    );
    assert_eq!(
        glyph(vec![0x1f, 0xff, 0x5f], false).drawn_span(),
        Some((3, 4))
    );
}

/// DejaVu Sans' hinted "s" is 7 px wide at 11 px but 11 px at 22, so glyphs drawn from doubled
/// logical pens leave uneven gaps.
#[test]
fn a_word_at_scale_2_spaces_its_glyphs_evenly_within_its_logical_width() {
    crate::pins::fonts();
    for antialias in [false, true] {
        let r = TextRenderer::load(&FontConfig {
            family: vec!["DejaVu Sans".into()],
            antialias,
            ..FontConfig::default()
        });
        for px in [11, 13] {
            let line = "Taskbar Start Desktops Windows";
            let pens: Vec<(i32, i32)> = r
                .pens(line, false, px, 2, 10)
                .iter()
                .map(|g| (g.pen, g.dx))
                .collect();
            let mut at = 0;
            for word in line.split(' ') {
                let n = word.chars().count();
                let p = &pens[at..at + n];
                let start = 10 + r.measure(&line[..at], false, px);
                assert_eq!(p[0], (start, 2 * start), "{word} starts at its logical pen");
                if let Some(&(after, dx)) = pens.get(at + n) {
                    assert_eq!(
                        dx,
                        2 * after,
                        "the space after {word} starts at its logical pen"
                    );
                }
                let off: Vec<i32> = p
                    .windows(2)
                    .zip(word.chars())
                    .map(|(w, ch)| {
                        w[1].1 - w[0].1 - r.with_glyph(ch, false, px, 2, |g| g.advance).unwrap()
                    })
                    .collect();
                let (lo, hi) = (off.iter().min().unwrap(), off.iter().max().unwrap());
                assert!(
                    hi - lo <= 1,
                    "{word} at {px} px, antialias {antialias}: gaps off their scale-2 advances \
                     by {off:?}, at most a pixel apart"
                );
                at += n + 1;
            }
        }
    }
}

#[test]
fn first_graphemes_keeps_a_flag_an_emoji_sequence_and_an_accent_whole() {
    assert_eq!(first_graphemes("abc", 2), "ab");
    assert_eq!(first_graphemes("abc", 5), "abc");
    assert_eq!(
        first_graphemes("a\u{1f1f3}\u{1f1f4}b", 2),
        "a\u{1f1f3}\u{1f1f4}"
    );
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    assert_eq!(first_graphemes(&format!("{family}x"), 1), family);
    assert_eq!(first_graphemes("e\u{301}t\u{e9}", 1), "e\u{301}");
}

#[test]
fn shown_exact_escapes_what_draws_nothing_and_keeps_the_rest() {
    assert_eq!(shown_exact("/usr/bin/gimp --new"), "/usr/bin/gimp --new");
    assert_eq!(shown_exact("Café ünï 日本"), "Café ünï 日本");
    assert_eq!(shown_exact("a\nb\tc\rd"), r"a\u{a}b\u{9}c\u{d}d");
    assert_eq!(shown_exact("a  b"), r"a \u{20}b");
    assert_eq!(
        shown_exact("a\u{a0}b\u{2028}c\u{85}"),
        r"a\u{a0}b\u{2028}c\u{85}"
    );
    assert_eq!(shown_exact("x\u{200b}\u{202e}y"), r"x\u{200b}\u{202e}y");
    assert_eq!(
        shown_exact("\u{34f}\u{fe0f}\u{e0100}\u{180b}\u{17b4}\u{3164}\u{2800}"),
        r"\u{34f}\u{fe0f}\u{e0100}\u{180b}\u{17b4}\u{3164}\u{2800}"
    );
    assert_eq!(
        shown_exact(r"\u{41}"),
        r"\u{5c}u{41}",
        "a backslash is escaped, so no text reads as an escape"
    );
    assert_eq!(
        shown_exact("e\u{301}\u{302}\u{303}\u{304}x\u{301}"),
        "e\u{301}\u{302}\\u{303}\\u{304}x\u{301}",
        "a mark after two in a row is escaped"
    );
    assert_eq!(
        shown_exact("/tmp/a "),
        r"/tmp/a\u{20}",
        "a space at the end"
    );
}

/// The underline under a descender letter sits a clear row below its ink, inside the label's
/// columns; under a letter without one it stays a row under the baseline.
#[test]
fn an_access_key_on_a_descender_underlines_below_its_ink() {
    crate::pins::fonts();
    let r = renderer();
    let (white, black) = (Color::rgb(255, 255, 255), Color::rgb(0, 0, 0));
    for px in [11u32, 16] {
        for scale in [1, 2] {
            for ch in ['g', 'j', 'p', 'q', 'y', 'e'] {
                let rr = Rect::new(2, 2, 40, 22);
                let draw = |label: &str| {
                    let mut c = Canvas::with_scale(50, 30, scale);
                    c.fill_rect(Rect::new(0, 0, 50, 30), white);
                    r.draw_marked(&mut c, rr, label, false, black, Align::Left, px, 1);
                    c
                };
                let (marked, plain) = (draw(&format!("&{ch}")), draw(&ch.to_string()));
                let at = |c: &Canvas, x: i32, y: i32| c.pixels[(y * 50 * scale + x) as usize];
                // What a blit sets: a smooth glyph's fringes from 1/8 coverage.
                let dark = |c: &Canvas, y: i32| (0..50 * scale).any(|x| at(c, x, y) & 0xFF < 0xE0);
                let rows: Vec<i32> = (0..30 * scale)
                    .filter(|&y| (0..50 * scale).any(|x| at(&marked, x, y) != at(&plain, x, y)))
                    .collect();
                let what = format!("{ch} at {px} px, scale {scale}");
                assert_eq!(
                    rows.len(),
                    scale as usize,
                    "{what}: the underline is a pixel thick"
                );
                let ink_end = (0..30 * scale).rev().find(|&y| dark(&plain, y)).unwrap() + 1;
                let baseline = scale * r.baseline(rr, false, px).unwrap();
                match ch {
                    'e' => assert_eq!(
                        rows[0],
                        baseline + scale,
                        "{what}: a row under the baseline"
                    ),
                    _ => assert_eq!(
                        rows[0],
                        ink_end + scale,
                        "{what}: a clear row below the ink"
                    ),
                }
            }
        }
    }
}

/// A descender key's underline in a 13 px row at 11 px, where a clear row below the ink would
/// leave the row, takes the row's last line: nothing lands below or beside the rect, so the next
/// row filled afterwards leaves it in place.
#[test]
fn a_descender_underline_stays_inside_a_tight_rect() {
    crate::pins::fonts();
    let r = renderer();
    let (white, black) = (Color::rgb(255, 255, 255), Color::rgb(0, 0, 0));
    for scale in [1, 2] {
        for ch in ['g', 'j', 'p', 'q', 'y'] {
            let rr = Rect::new(2, 2, 40, 13);
            let draw = |label: &str| {
                let mut c = Canvas::with_scale(50, 30, scale);
                c.fill_rect(Rect::new(0, 0, 50, 30), white);
                r.draw_marked(&mut c, rr, label, false, black, Align::Left, 11, 1);
                c
            };
            let (marked, plain) = (draw(&format!("&{ch}")), draw(&ch.to_string()));
            let at = |c: &Canvas, x: i32, y: i32| c.pixels[(y * 50 * scale + x) as usize];
            let what = format!("{ch} at scale {scale}");
            let (inside, clear) = (rr.scaled(scale), at(&plain, 0, 0));
            for y in 0..30 * scale {
                for x in (0..50 * scale).filter(|&x| !inside.contains(x, y)) {
                    assert_eq!(
                        at(&marked, x, y),
                        clear,
                        "{what}: ({x}, {y}) is outside the rect"
                    );
                }
            }
            let rows: Vec<i32> = (0..30 * scale)
                .filter(|&y| (0..50 * scale).any(|x| at(&marked, x, y) != at(&plain, x, y)))
                .collect();
            assert_eq!(
                rows,
                (inside.bottom() - scale..inside.bottom()).collect::<Vec<_>>(),
                "{what}: the underline is the rect's last row"
            );
        }
    }
}
