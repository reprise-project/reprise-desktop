use super::*;
use crate::controls::fingerprints::tests::{hash_form, looks};
use crate::interfaces;

const A4: &str = "iso_a4_210x297mm";
const LETTER: &str = "na_letter_8.5x11in";

fn setting(choices: &[&str], default: &str) -> Setting {
    Setting {
        choices: choices.iter().map(|c| c.to_string()).collect(),
        default: Some(default.into()),
    }
}

fn laser() -> Options {
    Options {
        media: setting(&[A4, LETTER, "na_legal_8.5x14in"], A4),
        sides: setting(
            &["one-sided", "two-sided-long-edge", "two-sided-short-edge"],
            "one-sided",
        ),
        color: setting(&["monochrome", "color"], "color"),
        quality: setting(&["3", "4", "5"], "4"),
    }
}

/// Two-sided and colour only, the rows packed under the note.
fn two_kinds() -> Options {
    Options {
        quality: Setting::default(),
        ..laser()
    }
}

fn states() -> Vec<(&'static str, Form)> {
    let mut picked = Prefs::new(laser());
    let mut f = picked.form();
    f.set_combo(SIDES, 1);
    f.set_combo(COLOR, 0);
    picked.ok(&f);
    vec![
        ("every choice", Prefs::new(laser()).form()),
        ("two kinds", Prefs::new(two_kinds()).form()),
        ("picked", picked.form()),
    ]
}

#[test]
fn the_sheet_fits_its_text_under_every_interface() {
    let over = interfaces::form_overflows(|_, _, _| {
        states()
            .into_iter()
            .map(|(n, f)| (n.to_string(), f))
            .collect()
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn the_sheet_pins_its_pixels_in_every_state_and_look() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (look, base) in looks() {
        for (state, f) in states() {
            for s in [1, 2] {
                got.push((
                    format!("{look} {state} {s}"),
                    hash_form(&base, &f, CLIENT, s),
                ));
            }
        }
    }
    crate::pins::check("controls/printprefs", &got);
}

#[test]
fn every_choice_starts_at_the_default_and_none_goes_with_the_job() {
    let p = Prefs::new(laser());
    let f = p.form();
    assert!(f.item(MEDIA).is_none(), "the paper stays with Page Setup");
    assert_eq!(f.combo_selected(SIDES), Some(0));
    assert_eq!(f.combo_selected(COLOR), Some(1), "color is the default");
    assert_eq!(f.combo_selected(QUALITY), Some(1));
    assert_eq!(p.changes(), []);
}

#[test]
fn ok_sends_only_the_choices_moved_off_the_default() {
    let mut p = Prefs::new(laser());
    let mut f = p.form();
    f.set_combo(SIDES, 1);
    f.set_combo(COLOR, 0);
    f.set_combo(QUALITY, 1);
    p.ok(&f);
    assert_eq!(
        p.changes(),
        [
            (Kind::Sides, "two-sided-long-edge".to_string()),
            (Kind::Color, "monochrome".to_string()),
        ]
    );
    let again = p.form();
    assert_eq!(
        again.combo_selected(SIDES),
        Some(1),
        "the sheet reopens on them"
    );
}

#[test]
fn a_sheet_closed_without_ok_changes_nothing() {
    let p = Prefs::new(laser());
    let mut f = p.form();
    f.set_combo(SIDES, 2);
    assert_eq!(p.changes(), []);
    assert_eq!(p.form().combo_selected(SIDES), Some(0));
}

#[test]
fn a_choice_the_printer_does_not_report_has_no_box() {
    let p = Prefs::new(two_kinds());
    let f = p.form();
    assert!(f.item(MEDIA).is_none() && f.item(QUALITY).is_none());
    assert!(f.item(SIDES).is_some() && f.item(COLOR).is_some());
    assert_eq!(f.focus(), f.index_of(SIDES), "the first box has the focus");
    assert!(!Prefs::new(Options::default()).offered());
    let paper_only = Options {
        media: laser().media,
        ..Default::default()
    };
    assert!(
        !paper_only.offered(),
        "a printer offering only paper greys Preferences..."
    );
}

#[test]
fn a_choice_with_one_value_has_no_box() {
    let pdf = Options {
        sides: setting(&["one-sided"], "one-sided"),
        quality: setting(&["4"], "4"),
        ..laser()
    };
    let f = Prefs::new(pdf.clone()).form();
    assert!(f.item(SIDES).is_none() && f.item(QUALITY).is_none());
    assert!(f.item(COLOR).is_some(), "colour offers two values");
    assert_eq!(f.focus(), f.index_of(COLOR), "the only box has the focus");
    let fixed = Options {
        color: setting(&["color"], "color"),
        ..pdf
    };
    assert!(
        !fixed.offered(),
        "a printer with one value per choice greys Preferences..."
    );
}

#[test]
fn choices_read_as_words() {
    assert_eq!(media_label(A4), "A4 (210 x 297 mm)");
    assert_eq!(media_label(LETTER), "Letter (8.5 x 11 in)");
    assert_eq!(media_label("na_index-4x6_4x6in"), "Index 4x6 (4 x 6 in)");
    assert_eq!(media_label("custom"), "custom");
    assert_eq!(media_label("iso_dl_110x220mm"), "DL (110 x 220 mm)");
    assert_eq!(sides_label("two-sided-long-edge"), "Long edge (standard)");
    assert_eq!(sides_label("two-sided-tumble"), "Two sided tumble");
    assert_eq!(color_label("monochrome"), "Black and white");
    assert_eq!(quality_label("5"), "High");
}

#[test]
fn every_control_has_a_name() {
    use crate::access::{ROOT, Tree};
    let text = crate::text::TextRenderer::load(&crate::theme::Theme::default().fonts);
    let mut found = Vec::new();
    for (state, f) in states() {
        f.drawn_with(&crate::theme::Theme::default().paint());
        let mut tree = Tree::window("Printing Preferences", CLIENT);
        f.access(&mut tree, ROOT, &text, 12);
        found.extend(tree.unnamed().into_iter().map(|n| format!("{state}: {n}")));
    }
    assert_eq!(found, Vec::<String>::new());
}
