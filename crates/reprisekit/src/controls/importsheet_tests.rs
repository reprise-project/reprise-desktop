use super::*;
use crate::controls::form::{Control, Key};
use crate::interface::Interface;
use crate::interfaces;
use crate::theme::FontConfig;

fn line(what: &str, now: &str, new: &str) -> Line {
    Line {
        what: what.into(),
        now: now.into(),
        new: new.into(),
        greyed: false,
        shortcut: false,
    }
}

fn greyed(what: &str, why: &str, found: &str) -> Line {
    Line {
        greyed: true,
        ..line(what, why, found)
    }
}

fn gnome() -> Source {
    Source {
        name: "GNOME".into(),
        lines: vec![
            line("Wallpaper", "None", "/home/sam/Pictures/fjord.jpg"),
            line("Dark style", "Off", "On"),
            line("Keyboard layouts", "us", "us, de (nodeadkeys)"),
            line("Text size", "100%", "125%"),
            greyed("Clock", "follows the formats locale", "24-hour"),
        ],
    }
}

fn plasma() -> Source {
    Source {
        name: "Plasma".into(),
        lines: vec![line("Tap to click", "On", "Off")],
    }
}

fn env() -> (TextRenderer, Theme) {
    (TextRenderer::load(&FontConfig::default()), Theme::default())
}

fn button(s: &Sheet, id: &str) -> Option<(bool, bool)> {
    match s.form.item(id).map(|i| &i.control) {
        Some(Control::Button {
            enabled, default, ..
        }) => Some((*enabled, *default)),
        _ => None,
    }
}

fn lines(s: &Sheet, id: &str) -> String {
    match s.form.item(id).map(|i| &i.control) {
        Some(Control::Lines(l)) => l.join(" "),
        other => panic!("{id} is {other:?}"),
    }
}

fn key(s: &mut Sheet, k: Key, text: &TextRenderer, theme: &Theme) -> Option<Outcome> {
    s.list_key(&k, text, theme)
}

#[test]
fn every_change_starts_checked_and_greyed_rows_never_count() {
    let (text, theme) = env();
    let s = Sheet::new(vec![gnome()], &text, &theme);
    assert_eq!(s.checked(), vec![0, 1, 2, 3]);
    assert_eq!(s.list.checks, Some(vec![true, true, true, true, false]));
    let groups: Vec<_> = s.list.groups.iter().map(|g| g.first).collect();
    assert_eq!(groups, vec![0, 4], "changes, then what has no setting");
    assert_eq!(button(&s, IMPORT), Some((true, true)));
}

#[test]
fn space_flips_a_change_but_not_a_greyed_row() {
    let (text, theme) = env();
    let mut s = Sheet::new(vec![gnome()], &text, &theme);
    key(&mut s, Key::Space, &text, &theme);
    assert_eq!(s.checked(), vec![1, 2, 3]);
    key(&mut s, Key::End, &text, &theme);
    assert_eq!(s.list.selection.focus, Some(4));
    assert_eq!(key(&mut s, Key::Space, &text, &theme), Some(Outcome::None));
    assert!(!s.list.checks.as_ref().unwrap()[4]);
    assert!(lines(&s, ABOUT).contains("24-hour (follows the formats locale)"));
}

#[test]
fn with_nothing_checked_import_greys_and_enter_cancels() {
    let (text, theme) = env();
    let mut s = Sheet::new(vec![plasma()], &text, &theme);
    key(&mut s, Key::Space, &text, &theme);
    assert!(s.checked().is_empty());
    assert_eq!(button(&s, IMPORT), Some((false, false)));
    assert_eq!(button(&s, CANCEL), Some((true, true)));
    assert_eq!(s.event(form::Event::Default, &text, &theme), Outcome::Close);
    key(&mut s, Key::Space, &text, &theme);
    assert_eq!(
        s.event(form::Event::Default, &text, &theme),
        Outcome::Import
    );
}

#[test]
fn the_source_box_swaps_the_rows() {
    let (text, theme) = env();
    let mut s = Sheet::new(vec![gnome(), plasma()], &text, &theme);
    assert!(lines(&s, HEAD).contains("GNOME"));
    s.form.set_combo(SOURCE, 1);
    s.event(form::Event::Changed(SOURCE), &text, &theme);
    assert_eq!(s.source, 1);
    assert_eq!(s.list.rows, plasma().lines);
    assert!(lines(&s, HEAD).contains("Plasma"));
    let one = Sheet::new(vec![plasma()], &text, &theme);
    assert!(one.form.item(SOURCE).is_none(), "one source needs no box");
}

#[test]
fn an_open_source_box_takes_the_pointer_over_the_list() {
    let (text, theme) = env();
    let mut s = Sheet::new(vec![gnome(), plasma()], &text, &theme);
    let inside = (LIST.x + 40, LIST.y + 60);
    let press = listview::Input::Press(inside.0, inside.1);
    s.form.focus_id(SOURCE);
    s.form.key(Key::Drop);
    assert!(s.form.popup_open());
    assert_eq!(s.list_pointer(press, &text, &theme), None);
    s.form.key(Key::Escape);
    assert!(s.list_pointer(press, &text, &theme).is_some());
}

#[test]
fn a_list_divider_shows_the_column_arrow_and_esc_ends_its_drag() {
    let (text, theme) = env();
    let mut s = Sheet::new(vec![gnome()], &text, &theme);
    let cm = theme.controls();
    let lay = listview::layout(&s.list, s.list_rect(&cm), &cm);
    let edge = lay.header.x + lay.col_w(&s.list.columns[0]);
    let y = lay.header.y + lay.header.height / 2;
    let width = s.list.columns[0].width;
    assert_eq!(s.list_shape(edge, y, &theme), Shape::ColResize);
    s.list_pointer(listview::Input::Press(edge, y), &text, &theme);
    s.list_pointer(listview::Input::Motion(edge + 30, y), &text, &theme);
    assert_eq!(s.list_shape(edge + 30, y + 40, &theme), Shape::ColResize);
    assert_eq!(
        key(&mut s, Key::Escape, &text, &theme),
        Some(Outcome::Redraw)
    );
    assert_eq!(s.list.columns[0].width, width, "the width from the press");
    assert_eq!(s.list_shape(edge + 30, y + 40, &theme), Shape::Default);
}

#[test]
fn a_release_over_the_open_source_box_ends_the_divider_drag() {
    let (text, theme) = env();
    let mut s = Sheet::new(vec![gnome(), plasma()], &text, &theme);
    let cm = theme.controls();
    let lay = listview::layout(&s.list, s.list_rect(&cm), &cm);
    let edge = lay.header.x + lay.col_w(&s.list.columns[0]);
    let y = lay.header.y + lay.header.height / 2;
    s.list_pointer(listview::Input::Press(edge, y), &text, &theme);
    s.list_pointer(listview::Input::Motion(edge + 30, y), &text, &theme);
    let width = s.list.columns[0].width;
    s.form.focus_id(SOURCE);
    s.form.key(Key::Drop);
    assert!(s.form.popup_open());
    let up = listview::Input::Release(edge + 30, y);
    assert_eq!(s.list_pointer(up, &text, &theme), None, "the box takes it");
    s.form.key(Key::Escape);
    s.list_pointer(listview::Input::Motion(edge + 60, y), &text, &theme);
    assert_eq!(s.list.columns[0].width, width, "no button held");
}

#[test]
fn shortcuts_stand_under_a_heading_that_names_their_page() {
    let (text, theme) = env();
    let mut source = gnome();
    let shortcut = Line {
        shortcut: true,
        ..greyed("Shortcut", "why", "Lock: Super+Escape")
    };
    source.lines.insert(4, shortcut);
    let s = Sheet::new(vec![source], &text, &theme);
    let groups: Vec<_> = (s.list.groups.iter())
        .map(|g| (g.first, g.title.as_str()))
        .collect();
    assert_eq!(
        groups,
        [
            (0, "Changes"),
            (4, "Shortcuts: set them on the Shortcuts page in Settings"),
            (5, "Found, but Reprise has no setting for it"),
        ]
    );
}

#[test]
fn the_line_under_the_list_shows_an_ampersand_once() {
    let (text, theme) = env();
    let source = Source {
        name: "GNOME".into(),
        lines: vec![line("Wallpaper", "", "night & stars.png")],
    };
    let s = Sheet::new(vec![source], &text, &theme);
    assert!(lines(&s, ABOUT).contains("night & stars.png"));
}

#[test]
fn done_says_what_changed_and_leaves_close() {
    let (text, theme) = env();
    let mut s = Sheet::new(vec![gnome(), plasma()], &text, &theme);
    s.done("Imported 4 GNOME settings.".into(), true, &text, &theme);
    assert_eq!(lines(&s, HEAD), "Imported 4 GNOME settings.");
    assert_eq!(button(&s, IMPORT), None);
    assert_eq!(button(&s, CLOSE), Some((true, true)));
    assert!(s.form.item(SOURCE).is_none());
    assert_eq!(
        key(&mut s, Key::Tab { back: false }, &text, &theme),
        Some(Outcome::Redraw)
    );
    let written: Vec<Line> = (gnome().lines[..4].iter())
        .map(|l| Line {
            now: l.new.clone(),
            ..l.clone()
        })
        .collect();
    assert_eq!(
        s.list.rows, written,
        "the rows written stay, and are so now"
    );
    assert_eq!(s.list.checks, None);
    let mut failed = Sheet::new(vec![gnome()], &text, &theme);
    failed.done(
        "Reprise couldn't import the settings.".into(),
        false,
        &text,
        &theme,
    );
    assert_eq!(
        failed.list.rows,
        gnome().lines,
        "a failed write keeps the list"
    );
    let none = Sheet::new(Vec::new(), &text, &theme);
    assert!(lines(&none, HEAD).contains("found no GNOME or Plasma settings"));
    assert_eq!(button(&none, CLOSE), Some((true, true)));
}

#[test]
fn a_sheet_with_no_source_shows_the_hosts_reason_in_full() {
    let (text, theme) = env();
    let mut none = Sheet::new(Vec::new(), &text, &theme);
    let why = "Reprise needs the dconf program to read this account's GNOME settings. \
               Install the dconf-cli package, then open Import from Another Desktop again.";
    none.done(why.into(), false, &text, &theme);
    assert_eq!(lines(&none, HEAD), why);
    assert_eq!(button(&none, CLOSE), Some((true, true)));
}

#[test]
fn an_empty_list_says_no_settings_were_found() {
    let (text, theme) = env();
    let none = Sheet::new(Vec::new(), &text, &theme);
    assert!(none.list.rows.is_empty());
    assert_eq!(none.list.note.as_deref(), Some("No settings found."));
}

#[test]
fn a_greyed_row_reads_as_disabled() {
    let (text, theme) = env();
    let s = Sheet::new(vec![gnome()], &text, &theme);
    let mut tree = Tree::window("", CLIENT);
    s.access(&mut tree, &text, &theme);
    let options: Vec<_> = tree
        .nodes()
        .filter(|(_, n)| n.role() == crate::access::accesskit::Role::ListBoxOption)
        .map(|(_, n)| (n.label().unwrap_or_default().to_string(), n.is_disabled()))
        .collect();
    assert_eq!(options.len(), 5);
    assert_eq!(options[4], ("Clock".into(), true));
    assert!(!options[0].1);
}

#[test]
fn the_sheet_fits_its_text() {
    let over = interfaces::form_overflows(|_, forms, text| {
        let mut s = Sheet::new(vec![gnome(), plasma()], text, forms);
        let asking = s.form.clone();
        s.done("Imported 4 GNOME settings.".into(), true, text, forms);
        vec![("asking".into(), asking), ("done".into(), s.form)]
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

use crate::pins::fnv;

#[test]
fn the_pinned_states_are_the_ones_named() {
    let (text, theme) = env();
    let mut unchecked = Sheet::new(vec![plasma()], &text, &theme);
    key(&mut unchecked, Key::Space, &text, &theme);
    assert_eq!(button(&unchecked, IMPORT), Some((false, false)));
    assert_eq!(
        button(&unchecked, CANCEL),
        Some((true, true)),
        "Cancel is the default"
    );
    let long = Source {
        name: "GNOME".into(),
        lines: (1..=14)
            .map(|i| line(&format!("Setting {i}"), "Off", "On"))
            .collect(),
    };
    let mut scrolled = Sheet::new(vec![long], &text, &theme);
    key(&mut scrolled, Key::End, &text, &theme);
    assert!(scrolled.list.top > 0, "the last row scrolled into view");
    let mut on_form = Sheet::new(vec![gnome()], &text, &theme);
    key(&mut on_form, Key::Tab { back: false }, &text, &theme);
    assert!(on_form.list.inactive && on_form.form.focus().is_some());
}

#[test]
fn the_sheet_pins_its_pixels_in_every_look() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (look, i) in [
        ("Classic", Interface::Classic),
        ("Blue", Interface::Blue),
        ("Glass", Interface::Glass),
    ] {
        for scale in [1, 2] {
            let theme = interfaces::theme_for(i).scaled(scale);
            let text = TextRenderer::load(&theme.fonts);
            let px = theme.fonts.size_px;
            let mut asking = Sheet::new(vec![gnome(), plasma()], &text, &theme);
            key(&mut asking, Key::Down, &text, &theme);
            key(&mut asking, Key::Space, &text, &theme);
            let mut done = Sheet::new(vec![plasma()], &text, &theme);
            done.done("Imported 1 Plasma setting.".into(), true, &text, &theme);
            let none = Sheet::new(Vec::new(), &text, &theme);
            let mut unchecked = Sheet::new(vec![plasma()], &text, &theme);
            key(&mut unchecked, Key::Space, &text, &theme);
            let long = Source {
                name: "GNOME".into(),
                lines: (1..=14)
                    .map(|i| line(&format!("Setting {i}"), "Off", "On"))
                    .collect(),
            };
            let mut scrolled = Sheet::new(vec![long], &text, &theme);
            key(&mut scrolled, Key::End, &text, &theme);
            let mut on_form = Sheet::new(vec![gnome()], &text, &theme);
            key(&mut on_form, Key::Tab { back: false }, &text, &theme);
            let states = [
                ("asking", asking),
                ("done", done),
                ("none", none),
                ("unchecked", unchecked),
                ("scrolled", scrolled),
                ("form focus", on_form),
            ];
            for (name, s) in states {
                let (w, h) = Sheet::size(TextUnits::ONE);
                let mut c = Canvas::new((w * scale) as u32, (h * scale) as u32);
                draw(&mut c, &text, &theme.paint(), &s, px);
                got.push((format!("{look} {name} {scale}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("importsheet", &got);
}
