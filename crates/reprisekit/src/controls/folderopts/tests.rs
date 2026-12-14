use super::*;
use crate::controls::form::{Control, Key};
use crate::interface::Interface;
use crate::raster::Canvas;
use crate::text::TextRenderer;
use crate::theme::Theme;

/// Focuses `id` on the open page and presses `key` there.
fn press(s: &mut FolderSheet, id: &'static str, key: Key) -> Outcome {
    s.sheet.open_mut().focus_id(id);
    let ev = s.sheet.key(key, None);
    s.event(ev)
}

fn apply_on(s: &FolderSheet) -> bool {
    match s.sheet.open().item("apply").map(|i| &i.control) {
        Some(Control::Button { enabled, .. }) => *enabled,
        _ => panic!("Apply is on the page"),
    }
}

#[test]
fn every_page_fits_its_text_in_every_look_and_size() {
    let over = crate::interfaces::form_overflows(|_, _, _| {
        let s = FolderSheet::new(Settings::default());
        vec![
            ("general".to_string(), s.page_general()),
            ("view".to_string(), s.page_view()),
            ("types".to_string(), s.page_types()),
        ]
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// In every look at 100% and 200% text, Restore Defaults starts 1 to 20 px (grown) under the
/// lowest control as laid out, its label included.
#[test]
fn restore_defaults_sits_under_the_last_group_and_the_sheet_fits_720_lines_at_200_percent() {
    use crate::access::{ROOT, Tree};
    use crate::controls::form;
    let s = FolderSheet::new(Settings::default());
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 200] {
            let theme = crate::interfaces::theme_for(look).with_form_text(pct);
            let (text, px, p) = (
                TextRenderer::load(&theme.fonts),
                theme.fonts.size_px,
                theme.paint(),
            );
            for page in [s.page_general(), s.page_view()] {
                let (w, h) = (theme.text.len(SIZE.0), theme.text.len(SIZE.1));
                let mut c = Canvas::new(w as u32, h as u32);
                form::draw(&mut c, &text, &p, &page, false, px);
                let mut t = Tree::window("", (w, h));
                page.access(&mut t, ROOT, &text, px);
                let restore = page.rect(DEFAULTS).expect("Restore Defaults");
                let last = t
                    .nodes()
                    .filter(|&(id, _)| id != ROOT)
                    .filter_map(|(_, n)| n.bounds())
                    .filter(|b| b.y0 < f64::from(restore.y))
                    .map(|b| b.y1.ceil() as i32)
                    .max()
                    .unwrap_or(0);
                let gap = restore.y - last;
                assert!(
                    (1..=theme.text.len(20)).contains(&gap),
                    "{look:?} {pct}%: Restore Defaults is 1 to 20 px under the last control, not {gap}"
                );
            }
        }
    }
    let tall = crate::theme::TextUnits::new(2, 1).len(SIZE.1);
    assert!(
        tall <= 600,
        "the sheet is at most 600 px tall at 200% text, not {tall}"
    );
}

#[test]
fn the_boxes_read_into_the_settings_and_apply_greys_once_saved() {
    let mut s = FolderSheet::new(Settings::default());
    assert!(!apply_on(&s));
    press(&mut s, "single", Key::Space);
    press(&mut s, "own", Key::Space);
    assert!(s.pending.single_click && s.pending.new_window);
    assert!(apply_on(&s));
    s.sheet.open_tab(1);
    press(&mut s, "show", Key::Space);
    press(&mut s, "extensions", Key::Space);
    press(&mut s, "thumbs", Key::Space);
    press(&mut s, "tips", Key::Space);
    let want = Settings {
        new_window: true,
        single_click: true,
        show_hidden: true,
        hide_extensions: true,
        tips: false,
        cache_thumbnails: false,
    };
    assert_eq!(s.pending, want);
    assert_eq!(
        s.event(propsheet::Event::Apply),
        Outcome::Save {
            settings: want,
            close: false
        }
    );
    assert!(!apply_on(&s));
    assert_eq!(s.sheet.tabs.open, 1, "Apply keeps the page");
    assert_eq!(s.sheet.open().checked("show"), Some(true));
}

#[test]
fn restore_defaults_puts_back_only_its_own_pages_boxes() {
    let all = Settings {
        new_window: true,
        single_click: true,
        show_hidden: true,
        hide_extensions: true,
        tips: false,
        cache_thumbnails: false,
    };
    let mut s = FolderSheet::new(all);
    assert_eq!(press(&mut s, DEFAULTS, Key::Space), Outcome::Redraw);
    assert_eq!(
        s.pending,
        Settings {
            new_window: false,
            single_click: false,
            ..all
        }
    );
    assert_eq!(s.sheet.open().checked("double"), Some(true));
    assert!(apply_on(&s));
    let mut s = FolderSheet::new(all);
    s.sheet.open_tab(1);
    press(&mut s, DEFAULTS, Key::Space);
    assert_eq!(
        s.pending,
        Settings {
            new_window: true,
            single_click: true,
            ..Settings::default()
        }
    );
    assert_eq!(s.sheet.open().checked("hide"), Some(true));
}

#[test]
fn file_types_button_asks_for_default_programs() {
    let mut s = FolderSheet::new(Settings::default());
    s.sheet.open_tab(2);
    assert_eq!(
        press(&mut s, PROGRAMS, Key::Space),
        Outcome::DefaultPrograms
    );
    assert_eq!(s.event(propsheet::Event::Cancel), Outcome::Close);
}

#[test]
fn a_save_elsewhere_shows_unless_the_boxes_were_changed_here() {
    let mut s = FolderSheet::new(Settings::default());
    let hidden = Settings {
        show_hidden: true,
        ..Settings::default()
    };
    s.saved_elsewhere(hidden);
    assert_eq!(s.pending, hidden);
    assert!(!apply_on(&s));
    press(&mut s, "single", Key::Space);
    s.saved_elsewhere(Settings::default());
    assert!(
        s.pending.single_click && s.pending.show_hidden,
        "the boxes stay"
    );
    assert!(apply_on(&s));
}

/// Each tab as it opens with the defaults, and General and View with every box flipped, in each
/// look at scale 1 and 2.
#[test]
fn the_sheet_draws_its_pins() {
    let flipped = Settings {
        new_window: true,
        single_click: true,
        show_hidden: true,
        hide_extensions: true,
        tips: false,
        cache_thumbnails: false,
    };
    let states = [
        ("general", Settings::default(), 0),
        ("view", Settings::default(), 1),
        ("types", Settings::default(), 2),
        ("general_flipped", flipped, 0),
        ("view_flipped", flipped, 1),
    ];
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for (name, settings, tab) in states {
            for scale in [1, 2] {
                let theme = Theme {
                    access_keys: true,
                    ..crate::interfaces::theme_for(look).scaled(scale)
                };
                let text = TextRenderer::load(&theme.fonts);
                let p = theme.paint();
                let mut s = FolderSheet::new(settings);
                s.sheet.open_tab(tab);
                let (w, h) = s.sheet.size;
                let mut c = Canvas::new((w * scale) as u32, (h * scale) as u32);
                c.fill_rect(c.bounds(), p.cs.button_face);
                propsheet::draw(&mut c, &text, &p, &s.sheet, true, theme.fonts.size_px);
                got.push((format!("{look:?} {name} {scale}"), crate::pins::fnv(&c)));
            }
        }
    }
    crate::pins::check("folderopts", &got);
}

#[test]
fn the_file_types_paragraph_is_one_line_the_tab_wraps() {
    let page = FolderSheet::new(Settings::default()).page_types();
    let Some(Control::Lines(lines)) = page.item("types").map(|i| &i.control) else {
        panic!("the File Types tab has its paragraph");
    };
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(!lines[0].contains('\n'), "{lines:?}");
}
