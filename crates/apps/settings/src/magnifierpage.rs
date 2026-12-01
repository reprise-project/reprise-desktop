//! The Magnifier & Filters page: the screen's colour filter (`[accessibility] color_filter` and
//! `color_filter_intensity`) with a preview of what it does to six colours, and the magnifier's
//! following (`[accessibility] magnifier_follow`) with the keys that zoom. The intensity greys unless a
//! colour-blind correction is picked; the preview follows the pending choice, the zoom keys' note the
//! pending `[[keybinds]]`. Below, the same Reduce motion check box as the Effects page's, and the
//! screen reader's check boxes (`readerhost`), which act at once and write no config key.

use reprisekit::classic::widgets::LINE_H;
use reprisekit::colorfilter::{self, Filter};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::theme::Color;
use reprisekit::tr;
use reprisekit::trackbar::{self, TrackBar};

use crate::model::{Choices, Settings, Shortcut, keys_for};
use crate::pages::{Area, GX, choice, group};

/// The filters the combo lists, in the order of `colorfilter::Filter::ALL`.
pub const FILTERS: &Choices = &[
    ("none", || tr!("magnifierpage-filter-none")),
    ("grayscale", || tr!("magnifierpage-filter-grayscale")),
    ("invert", || tr!("magnifierpage-filter-invert")),
    ("deuteranopia", || tr!("magnifierpage-filter-deuteranopia")),
    ("protanopia", || tr!("magnifierpage-filter-protanopia")),
    ("tritanopia", || tr!("magnifierpage-filter-tritanopia")),
];

pub const PREVIEW: &str = "cf_preview";

/// The colours the preview shows: red, orange, yellow, green, blue and purple, each `CELL` wide, over themselves filtered.
const SAMPLES: [Color; 6] = [
    Color::rgb(0xd0, 0x30, 0x30),
    Color::rgb(0xe8, 0x88, 0x20),
    Color::rgb(0xe8, 0xd0, 0x30),
    Color::rgb(0x30, 0xa0, 0x40),
    Color::rgb(0x30, 0x60, 0xd0),
    Color::rgb(0x90, 0x40, 0xb0),
];
const CELL: (i32, i32) = (16, 12);

const TOP: i32 = 44;
const MAG_TOP: i32 = TOP + 120;
const MOTION_TOP: i32 = MAG_TOP + 103;
const READER_TOP: i32 = MOTION_TOP + 72;

/// The screen reader's check boxes: running now, and started at log on.
pub const READER: &str = "screen_reader";
pub const READER_LOGON: &str = "screen_reader_logon";
const READER_KEYS: &str = "reader_keys";
const READER_MISSING: &str = "reader_missing";

/// The Effects page's `reduce_motion` check box, shown here too.
pub const REDUCE_MOTION: &str = "vision_reduce_motion";

/// The preview's rect: the swatch in a 2 px sunken frame, at the group's right.
pub fn preview_rect(a: Area) -> Rect {
    let w = CELL.0 * SAMPLES.len() as i32 + 4;
    Rect::new(a.gright() - w, TOP + 16, w, 2 * CELL.1 + 4)
}

const INTENSITY: [&str; 3] = [
    "cf_intensity_label",
    "color_filter_intensity",
    "cf_intensity_value",
];

pub fn page(a: Area) -> Form {
    let gw = a.gw();
    let track = Rect::new(
        GX + 64,
        TOP + 52,
        a.track(Area::MIN.gw() - 64 - 48),
        trackbar::HEIGHT,
    );
    Form::new(vec![
        group(a, "cf_group", TOP, 110, &tr!("magnifierpage-color-filter")),
        Item::label_at(
            "color_filter_label",
            GX,
            TOP + 22,
            70,
            &tr!("magnifierpage-color-filter-2"),
        ),
        choice("color_filter", GX + 74, TOP + 18, 150, FILTERS),
        Item::new(
            PREVIEW,
            preview_rect(a),
            Control::Picture {
                canvas: Some(swatch(Filter::None, 1.0)),
                frame: 2,
                sharp: None,
            },
        ),
        Item::label_at(
            "cf_intensity_label",
            GX,
            TOP + 58,
            60,
            &tr!("magnifierpage-intensity"),
        ),
        Item::new(
            "color_filter_intensity",
            track,
            Control::TrackBar(TrackBar::new(0, 101)),
        )
        .valued_by("cf_intensity_value"),
        Item::value_at("cf_intensity_value", track.right() + 4, TOP + 58, 44, ""),
        Item::new(
            "cf_note",
            Rect::new(GX, TOP + 88, gw, LINE_H),
            Control::Lines(vec![tr!(
                "magnifierpage-screenshots-and-screen-sharing-see-the"
            )]),
        ),
        group(a, "mag_group", MAG_TOP, 93, &tr!("magnifierpage-magnifier")),
        Item::check(
            "magnifier_follow",
            GX,
            MAG_TOP + 20,
            &tr!("magnifierpage-when-zoomed-in-follow-the-text"),
        ),
        Item::new(
            MAG_NOTE,
            Rect::new(GX, MAG_TOP + 42, gw, NOTE_LINES as i32 * LINE_H),
            Control::Lines(Vec::new()),
        ),
        group(
            a,
            "motion_group",
            MOTION_TOP,
            62,
            &tr!("magnifierpage-motion"),
        ),
        Item::check(
            REDUCE_MOTION,
            GX,
            MOTION_TOP + 20,
            &tr!("magnifierpage-reduce-motion-everywhere"),
        ),
        Item::new(
            "motion_note",
            Rect::new(GX, MOTION_TOP + 38, gw, LINE_H),
            Control::Lines(vec![tr!("magnifierpage-gtk-programs-stop-animating-too")]),
        ),
        group(
            a,
            "reader_group",
            READER_TOP,
            97,
            &tr!("magnifierpage-screen-reader"),
        ),
        Item::check(
            READER,
            GX,
            READER_TOP + 20,
            &tr!("magnifierpage-use-the-screen-reader"),
        ),
        Item::check(
            READER_LOGON,
            GX,
            READER_TOP + 42,
            &tr!("magnifierpage-start-the-screen-reader-when-i"),
        ),
        Item::new(
            READER_KEYS,
            Rect::new(GX, READER_TOP + 62, gw, LINE_H),
            Control::Lines(Vec::new()),
        ),
        Item::new(
            READER_MISSING,
            Rect::new(GX, READER_TOP + 62 + LINE_H, gw, LINE_H),
            Control::Lines(Vec::new()),
        ),
    ])
}

/// The screen reader's check boxes: `running` and `at_logon`, greyed with a note unless `installed`.
pub fn show_reader(page: &mut Form, installed: bool, running: bool, at_logon: bool) {
    page.set_check(READER, running);
    page.set_check(READER_LOGON, at_logon);
    page.set_enabled(READER, installed);
    page.set_enabled(READER_LOGON, installed);
    let missing = match installed {
        true => Vec::new(),
        false => vec![tr!("magnifierpage-install-orca-to-use-the-screen")],
    };
    page.set_lines(READER_MISSING, &missing);
}

const MAG_NOTE: &str = "mag_note";
/// The zoom note's most lines, and the characters a line holds: the default note's first line, which fits the group in every look.
const NOTE_LINES: usize = 3;
const NOTE_COLS: usize = 58;

/// Fill the notes that name keys: the zoom keys' and the screen reader's.
pub fn show_keys(page: &mut Form, binds: &[Shortcut]) {
    page.set_lines(MAG_NOTE, &zoom_note(binds));
    page.set_lines(READER_KEYS, &[reader_note(binds)]);
}

fn reader_note(binds: &[Shortcut]) -> String {
    keys_for(binds, "screen-reader").map_or_else(
        || tr!("magnifierpage-no-key-turns-it-on-the"),
        |k| tr!("magnifierpage-key-turns-it-on", keys = k),
    )
}

/// The zoom note's lines: the keys bound to zoom-in, zoom-out and zoom-reset, then where to change
/// them. A note too long for the group drops the pointer to the Shortcuts page first.
fn zoom_note(binds: &[Shortcut]) -> Vec<String> {
    type Note = fn(String) -> String;
    let keyed: [(&str, Note); 3] = [
        ("zoom-in", |k| tr!("magnifierpage-keys-zoom-in", keys = k)),
        ("zoom-out", |k| tr!("magnifierpage-keys-zoom-out", keys = k)),
        ("zoom-reset", |k| {
            tr!("magnifierpage-keys-zoom-reset", keys = k)
        }),
    ];
    let parts: Vec<String> = keyed
        .into_iter()
        .filter_map(|(action, does)| keys_for(binds, action).map(does))
        .collect();
    let sentence = match parts.as_slice() {
        [] => return vec![tr!("magnifierpage-no-keys-zoom")],
        [one] => one.clone(),
        [init @ .., last] => tr!(
            "magnifierpage-keys-and",
            init = init.join(", "),
            last = last.as_str()
        ),
    };
    let wrap = |body: &str| reprisekit::text::wrap_chars(body, NOTE_COLS);
    let lines = wrap(&tr!(
        "magnifierpage-zoom-note",
        sentence = sentence.as_str()
    ));
    let mut lines = if lines.len() <= NOTE_LINES {
        lines
    } else {
        wrap(&tr!(
            "magnifierpage-zoom-note-short",
            sentence = sentence.as_str()
        ))
    };
    lines.truncate(NOTE_LINES);
    lines
}

/// The preview's bitmap: the sample colours over the same colours through `filter` at `intensity` (0 to 1).
pub fn swatch(filter: Filter, intensity: f64) -> Canvas {
    let (w, h) = CELL;
    let mut c = Canvas::new((w * SAMPLES.len() as i32) as u32, (2 * h) as u32);
    let m = colorfilter::matrix(filter, intensity);
    for (i, &colour) in SAMPLES.iter().enumerate() {
        let x = i as i32 * w;
        c.fill_rect(Rect::new(x, 0, w, h), colour);
        let shown = m.map_or(colour, |m| {
            let [r, g, b] = m.apply([colour.r, colour.g, colour.b].map(|v| f32::from(v) / 255.0));
            let q = |v: f32| (v * 255.0).round() as u8;
            Color::rgb(q(r), q(g), q(b))
        });
        c.fill_rect(Rect::new(x, h, w, h), shown);
    }
    c
}

/// Grey the intensity unless a correction is picked, show its percent, and draw the preview through the pending filter.
pub fn follow(page: &mut Form, s: &Settings) {
    let filter = Filter::parse(&s.color_filter).unwrap_or_default();
    for id in INTENSITY {
        page.set_enabled(id, filter.takes_intensity());
    }
    let percent = s.color_filter_intensity.clamp(0, 100);
    page.set_text(
        "cf_intensity_value",
        &tr!("magnifierpage-percent", percent = percent.to_string()),
    );
    if let Some(item) = page.item_mut(PREVIEW) {
        item.control = Control::Picture {
            canvas: Some(swatch(filter, percent as f64 / 100.0)),
            frame: 2,
            sharp: None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_combo_lists_every_filter_in_order() {
        let names: Vec<&str> = FILTERS.iter().map(|c| c.0).collect();
        let want: Vec<&str> = Filter::ALL.iter().map(|f| f.name()).collect();
        assert_eq!(names, want);
        for (name, label) in FILTERS {
            assert_eq!(Filter::parse(name).unwrap().label(), label());
        }
    }

    #[test]
    fn the_swatch_shows_the_colours_over_their_filtered_selves() {
        let c = swatch(Filter::Grayscale, 1.0);
        assert_eq!((c.width, c.height), (96, 24));
        assert_eq!(c.get(0, 0), 0xffd0_3030, "red above");
        assert_eq!(c.get(0, 12), 0xff52_5252, "grey below");
        assert_eq!(c.get(95, 23), 0xff59_5959, "purple's grey in the last cell");
        let none = swatch(Filter::None, 1.0);
        assert_eq!(none.get(20, 20), none.get(20, 2), "no filter: the same");
    }

    #[test]
    fn the_zoom_note_names_the_default_keys() {
        let binds: Vec<Shortcut> = (repriseconf::keybind::DEFAULTS.iter())
            .map(|(k, a)| Shortcut::new(k, a, ""))
            .collect();
        assert_eq!(
            zoom_note(&binds),
            [
                "Super+= zooms in, up to 8x, Super+- zooms out and Super+0",
                "goes back to 1x. The Shortcuts page changes these keys.",
            ]
        );
    }

    #[test]
    fn the_reader_note_names_its_keys() {
        let binds: Vec<Shortcut> = (repriseconf::keybind::DEFAULTS.iter())
            .map(|(k, a)| Shortcut::new(k, a, ""))
            .collect();
        assert_eq!(
            reader_note(&binds),
            "Super+Alt+S turns it on and off anywhere."
        );
        assert_eq!(
            reader_note(&[]),
            "No key turns it on. The Shortcuts page binds one."
        );
    }

    #[test]
    fn the_zoom_note_follows_rebound_and_unbound_keys() {
        let binds = [
            Shortcut::new("Ctrl+Alt+plus", "zoom-in", ""),
            Shortcut::new("Super+KP_Add", "zoom-in", ""),
            Shortcut::new("Ctrl+Alt+Home", "zoom-reset", ""),
        ];
        assert_eq!(
            zoom_note(&binds),
            [
                "Ctrl+Alt++ or Super+KP Add zooms in, up to 8x and",
                "Ctrl+Alt+Home goes back to 1x. The Shortcuts page changes",
                "these keys.",
            ]
        );
        assert_eq!(
            zoom_note(&[Shortcut::new("Super+Return", "terminal", "")]),
            ["No keys zoom. The Shortcuts page binds them."]
        );
    }

    #[test]
    fn a_zoom_note_too_long_drops_the_shortcuts_page_and_keeps_three_lines() {
        let long = "Super+Ctrl+Alt+Shift+XF86AudioRaiseVolume";
        let binds = [
            Shortcut::new(long, "zoom-in", ""),
            Shortcut::new(long, "zoom-out", ""),
            Shortcut::new(long, "zoom-reset", ""),
        ];
        let lines = zoom_note(&binds);
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| !l.contains("Shortcuts")), "{lines:?}");
    }
}
