use super::*;
use crate::access::accesskit::Role;
use crate::controls::hosted::{Anchor, Hosted};
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::theme::{FontConfig, Theme};

fn entries(names: &[&str]) -> Vec<Entry> {
    names
        .iter()
        .map(|n| match n.strip_suffix('/') {
            Some(d) => Entry {
                name: d.into(),
                dir: true,
            },
            None => Entry {
                name: n.to_string(),
                dir: false,
            },
        })
        .collect()
}

fn typed(pc: &mut PathComplete, edit: &mut TextEdit, s: &str) {
    for ch in s.chars() {
        pc.edit(edit, EditKey::Insert(ch.to_string()));
    }
}

/// Answers the model's wants from `fs`, a folder part and its names per entry, until it wants
/// none.
fn serve(pc: &mut PathComplete, edit: &mut TextEdit, fs: &[(&str, &[&str])]) {
    while let Some(w) = pc.take_want() {
        let names = fs
            .iter()
            .find(|(d, _)| *d == w.dir)
            .map_or(&[][..], |f| f.1);
        pc.set_listing(edit, &w, entries(names));
    }
}

const HOME: (&str, &[&str]) = (
    "~/",
    &[
        "Documents/",
        "Downloads/",
        "Desktop/",
        "Docs.txt",
        ".config/",
        ".bashrc",
        "notes",
    ],
);

fn shown(edit: &TextEdit) -> (&str, &str) {
    let sel = edit.selection();
    (&edit.text()[..sel.start], &edit.text()[sel])
}

#[test]
fn split_finds_the_folder_part_and_the_name_being_typed() {
    assert_eq!(split("~/Doc", Scope::Rooted), Some((0, 2)));
    assert_eq!(split("/usr/sh", Scope::Rooted), Some((0, 5)));
    assert_eq!(split("gimp ~/Pic", Scope::Rooted), Some((5, 7)));
    assert_eq!(split("/home/u/My Doc", Scope::Rooted), Some((0, 8)));
    assert_eq!(
        split("firefox", Scope::Rooted),
        None,
        "a command is no path"
    );
    assert_eq!(split("rep", Scope::Relative), Some((0, 0)));
    assert_eq!(split("sub/x", Scope::Relative), Some((0, 4)));
    assert_eq!(split("~", Scope::Rooted), None, "a bare tilde");
    assert_eq!(split("~u", Scope::Rooted), None, "another user's home");
    assert_eq!(split("*.txt", Scope::Relative), None, "a pattern");
    assert_eq!(split("\"a\" \"b", Scope::Relative), None, "quoted names");
    assert_eq!(split("", Scope::Relative), None);
}

#[test]
fn split_rooted_after_a_multibyte_space() {
    assert_eq!(split("a\u{a0}b", Scope::Rooted), None);
    assert_eq!(split("x\u{3000}~/Doc", Scope::Rooted), Some((4, 6)));
    assert_eq!(split("x\u{a0}/usr/sh", Scope::Rooted), Some((3, 8)));
}

#[test]
fn a_shell_line_completes_its_last_word_with_escaped_spaces() {
    assert_eq!(split("~/My\\ Al", Scope::Shell), Some((0, 2)));
    assert_eq!(split("mpv ~/My\\ Music/Al", Scope::Shell), Some((4, 16)));
    assert_eq!(
        split("mpv ~/My Al", Scope::Shell),
        None,
        "Al is a word of its own"
    );
    assert_eq!(split("~/a\\", Scope::Shell), None, "a trailing backslash");
    assert_eq!(split("~/$HOME", Scope::Shell), None, "an expansion");
    assert_eq!(split("~/'a b'", Scope::Shell), None, "quoted names");
}

#[test]
fn a_shell_line_lists_its_folder_unescaped_and_writes_names_escaped() {
    let fs: &[(&str, &[&str])] = &[
        ("~/", &["My Music/", "Docs/"]),
        ("~/My Music/", &["A;b $(x)", "Album/", "line\nbreak"]),
    ];
    let mut pc = PathComplete::new(Scope::Shell);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/My");
    serve(&mut pc, &mut edit, fs);
    assert_eq!(shown(&edit), ("~/My", "\\ Music/"), "the tail is escaped");
    assert!(pc.nav(&mut edit, Key::Tab));
    serve(&mut pc, &mut edit, fs);
    assert_eq!(
        pc.rows(),
        ["Album/", "A;b $(x)"],
        "the folder is listed unescaped, rows show names as they are and none with a newline"
    );
    assert!(pc.nav(&mut edit, Key::Down));
    assert!(pc.nav(&mut edit, Key::Down));
    assert!(pc.nav(&mut edit, Key::Enter));
    assert_eq!(edit.text(), "~/My\\ Music/A\\;b\\ \\$\\(x\\)");
    assert_eq!(
        shell_word(edit.text()).as_deref(),
        Some("~/My Music/A;b $(x)")
    );

    let mut pc = PathComplete::new(Scope::Shell);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/My\\ Music/Al");
    serve(&mut pc, &mut edit, fs);
    assert_eq!(shown(&edit), ("~/My\\ Music/Al", "bum/"));
}

#[test]
fn typing_asks_for_the_folder_once_and_completes_the_common_prefix_selected() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/");
    assert_eq!(pc.take_want().map(|w| w.dir), Some("~/".into()));
    assert_eq!(pc.take_want(), None, "asked once");
    pc.set_listing(
        &mut edit,
        &Want {
            dir: "~/".into(),
            era: 0,
        },
        entries(HOME.1),
    );
    typed(&mut pc, &mut edit, "Do");
    assert_eq!(pc.take_want(), None, "the same folder is not listed again");
    assert_eq!(pc.rows(), ["Documents/", "Downloads/", "Docs.txt"]);
    assert_eq!(shown(&edit), ("~/Do", ""), "no longer common prefix");
    typed(&mut pc, &mut edit, "cu");
    assert_eq!(shown(&edit), ("~/Docu", "ments/"), "the tail is selected");
    typed(&mut pc, &mut edit, "m");
    assert_eq!(shown(&edit), ("~/Docum", "ents/"), "typing over the tail");
}

#[test]
fn a_listing_that_lands_after_the_key_still_completes_inline() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Dow");
    serve(&mut pc, &mut edit, &[HOME]);
    assert_eq!(shown(&edit), ("~/Dow", "nloads/"));
    assert_eq!(pc.rows(), ["Downloads/"]);
}

#[test]
fn folders_come_first_then_files_and_hidden_names_only_after_a_dot() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/");
    serve(&mut pc, &mut edit, &[HOME]);
    assert_eq!(
        pc.rows(),
        ["Desktop/", "Documents/", "Downloads/", "Docs.txt", "notes"]
    );
    typed(&mut pc, &mut edit, ".");
    assert_eq!(pc.rows(), [".config/", ".bashrc"]);
}

#[test]
fn matching_is_case_sensitive() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/do");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(!pc.is_open(), "no name starts with a small d");
}

#[test]
fn at_most_ten_matches_show() {
    let names: Vec<String> = (0..14).map(|i| format!("f{i:02}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "/tmp/f");
    serve(&mut pc, &mut edit, &[("/tmp/", &names)]);
    assert_eq!(pc.rows().len(), MAX_ROWS);
    assert_eq!(shown(&edit), ("/tmp/f", ""), "f00 and f13 share only f");
}

#[test]
fn backspace_eats_the_tail_and_does_not_bring_it_back() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Dow");
    serve(&mut pc, &mut edit, &[HOME]);
    pc.edit(&mut edit, EditKey::Backspace { word: false });
    assert_eq!(edit.text(), "~/Dow", "only the tail went");
    assert!(pc.is_open(), "the match still lists");
}

#[test]
fn down_and_enter_take_a_row_and_a_folder_lists_its_contents_next() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/D");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(pc.nav(&mut edit, Key::Down));
    assert_eq!(pc.hot(), Some(0));
    assert!(pc.nav(&mut edit, Key::Down));
    assert!(pc.nav(&mut edit, Key::Up));
    assert!(pc.nav(&mut edit, Key::Enter));
    assert_eq!(edit.text(), "~/Desktop/");
    assert_eq!((edit.caret(), edit.has_selection()), (10, false));
    serve(
        &mut pc,
        &mut edit,
        &[HOME, ("~/Desktop/", &["a.txt", "b/"])],
    );
    assert_eq!(pc.rows(), ["b/", "a.txt"]);
    assert_eq!(
        edit.text(),
        "~/Desktop/",
        "nothing completes inline on its own"
    );
}

#[test]
fn a_shell_line_with_no_path_lists_program_names_without_case_and_completes_none_inline() {
    let mut pc = PathComplete::new(Scope::Shell);
    pc.set_names(
        ["Paint", "Task Manager", "Terminal"]
            .map(String::from)
            .to_vec(),
    );
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "t");
    assert_eq!(pc.rows(), ["Task Manager", "Terminal"]);
    assert_eq!(shown(&edit), ("t", ""), "names complete in the list only");
    assert_eq!(pc.take_want(), None, "no folder is listed");
    typed(&mut pc, &mut edit, "ask  m");
    assert_eq!(
        pc.rows(),
        ["Task Manager"],
        "spaces fold as Run's lookup folds them"
    );
    assert!(pc.nav(&mut edit, Key::Down));
    assert!(pc.nav(&mut edit, Key::Enter));
    assert_eq!(
        edit.text(),
        "Task Manager",
        "the row replaces the whole line"
    );
    assert!(!pc.is_open(), "a whole name lists nothing");
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "paint");
    assert!(!pc.is_open(), "a whole name lists nothing");
    typed(&mut pc, &mut edit, " ~/D");
    assert_eq!(
        pc.take_want().map(|w| w.dir),
        Some("~/".into()),
        "a path still completes"
    );
}

#[test]
fn enter_with_nothing_highlighted_closes_and_goes_on_to_the_owner() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Dow");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(!pc.nav(&mut edit, Key::Enter));
    assert!(!pc.is_open());
    assert_eq!(
        edit.text(),
        "~/Downloads/",
        "the shown completion is what runs"
    );
}

#[test]
fn tab_takes_the_tail_and_escape_drops_it() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Dow");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(pc.nav(&mut edit, Key::Tab));
    assert_eq!(shown(&edit), ("~/Downloads/", ""));
    assert_eq!(pc.take_want().map(|w| w.dir), Some("~/Downloads/".into()));

    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Dow");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(pc.nav(&mut edit, Key::Escape));
    assert_eq!((edit.text(), pc.is_open()), ("~/Dow", false));
    assert!(
        !pc.nav(&mut edit, Key::Escape),
        "a second Escape is the owner's"
    );
    assert!(
        !pc.nav(&mut edit, Key::Tab),
        "nothing to take: Tab moves on"
    );
}

#[test]
fn tab_or_shift_tab_with_nothing_to_take_closes_the_list_and_moves_on() {
    for key in [
        form::Key::Tab { back: false },
        form::Key::Tab { back: true },
    ] {
        let mut pc = PathComplete::new(Scope::Rooted);
        let mut edit = TextEdit::new("", false);
        typed(&mut pc, &mut edit, "~/Do");
        serve(&mut pc, &mut edit, &[HOME]);
        assert!(pc.is_open());
        let nav = nav_key(&key).expect("a completion key");
        assert!(!pc.nav(&mut edit, nav), "{key:?} moves on");
        assert!(!pc.is_open(), "{key:?} closes the list");
        assert_eq!(edit.text(), "~/Do");
    }
}

#[test]
fn a_move_over_the_tail_keeps_it_as_typed_text() {
    for (ek, caret) in [
        (EditKey::End { select: false }, 12),
        (
            EditKey::Right {
                select: false,
                word: false,
            },
            12,
        ),
        (EditKey::Home { select: false }, 0),
        (
            EditKey::Left {
                select: false,
                word: false,
            },
            5,
        ),
    ] {
        let mut pc = PathComplete::new(Scope::Rooted);
        let mut edit = TextEdit::new("", false);
        typed(&mut pc, &mut edit, "~/Dow");
        serve(&mut pc, &mut edit, &[HOME]);
        pc.edit(&mut edit, ek.clone());
        assert_eq!(edit.text(), "~/Downloads/", "{ek:?} keeps the tail");
        assert_eq!(
            (edit.caret(), edit.has_selection()),
            (caret, false),
            "{ek:?}"
        );
        assert_eq!(pc.inline.tail(), None, "{ek:?} leaves nothing shown");
    }
}

#[test]
fn a_press_settles_the_completed_tail() {
    let pressed = |at: usize| {
        let mut pc = PathComplete::new(Scope::Rooted);
        let mut edit = TextEdit::new("", false);
        typed(&mut pc, &mut edit, "~/Dow");
        serve(&mut pc, &mut edit, &[HOME]);
        assert_eq!(shown(&edit), ("~/Dow", "nloads/"));
        edit.place(at, false);
        pc.close();
        (pc, edit)
    };
    let (mut pc, mut edit) = pressed(12);
    pc.edit(&mut edit, EditKey::Insert("x".into()));
    assert_eq!(
        edit.text(),
        "~/Downloads/x",
        "the key lands after the kept tail"
    );
    let left = EditKey::Left {
        select: false,
        word: false,
    };
    let (mut pc, mut edit) = pressed(8);
    pc.edit(&mut edit, left);
    assert_eq!(edit.text(), "~/Downloads/");
    assert_eq!((edit.caret(), edit.has_selection()), (7, false));
    let (mut pc, mut edit) = pressed(12);
    pc.paste(&mut edit, "x");
    assert_eq!(
        edit.text(),
        "~/Downloads/x",
        "a paste lands at the pressed caret"
    );
    pc.edit(&mut edit, EditKey::Undo);
    pc.edit(&mut edit, EditKey::Undo);
    assert_eq!(edit.text(), "~/Dow", "the kept tail is one undo step");
}

#[test]
fn copy_and_select_all_over_the_tail_keep_the_field_and_undo_takes_the_tail_off() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Dow");
    serve(&mut pc, &mut edit, &[HOME]);
    pc.edit(&mut edit, EditKey::Copy);
    assert_eq!(
        shown(&edit),
        ("~/Dow", "nloads/"),
        "the copied tail stays selected"
    );
    assert_eq!(pc.inline.tail(), None);
    pc.edit(&mut edit, EditKey::SelectAll);
    assert_eq!(edit.selection(), 0..12);
    pc.edit(&mut edit, EditKey::Undo);
    assert_eq!(edit.text(), "~/Dow", "the kept tail is one undo step");
}

#[test]
fn a_caret_off_the_end_closes_the_list() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/D");
    serve(&mut pc, &mut edit, &[HOME]);
    pc.edit(
        &mut edit,
        EditKey::Left {
            select: false,
            word: false,
        },
    );
    assert!(!pc.is_open());
}

#[test]
fn an_exact_file_name_closes_the_list() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/notes");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(!pc.is_open());
}

#[test]
fn one_read_at_a_time_and_a_forgotten_folder_drops_its_late_listing() {
    let mut pc = PathComplete::new(Scope::Relative);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "a");
    let first = pc.take_want().expect("lists the folder");
    typed(&mut pc, &mut edit, "/");
    assert_eq!(pc.take_want(), None, "waits for the first read");
    pc.forget();
    assert!(!pc.set_listing(&mut edit, &first, entries(&["ab"])));
    typed(&mut pc, &mut edit, "b");
    assert_eq!(pc.take_want().map(|w| w.dir), Some("a/".into()));
}

#[test]
fn a_listing_that_lands_after_the_list_closed_leaves_it_closed() {
    type Close = fn(&mut PathComplete, &mut TextEdit);
    let closers: [(&str, Close); 6] = [
        ("a press off it or the focus leaving", |pc, _| pc.close()),
        ("Escape", |pc, e| _ = pc.nav(e, Key::Escape)),
        ("Tab", |pc, e| _ = pc.nav(e, Key::Tab)),
        ("Shift+Tab", |pc, e| _ = pc.nav(e, Key::ShiftTab)),
        ("Enter", |pc, e| _ = pc.nav(e, Key::Enter)),
        ("a reset", |pc, _| pc.reset()),
    ];
    for (what, close) in closers {
        let mut pc = PathComplete::new(Scope::Rooted);
        let mut edit = TextEdit::new("", false);
        typed(&mut pc, &mut edit, "~/Dow");
        let want = pc.take_want().expect("lists the home folder");
        close(&mut pc, &mut edit);
        assert!(
            !pc.set_listing(&mut edit, &want, entries(HOME.1)),
            "after {what} the late listing changes nothing"
        );
        assert!(!pc.is_open(), "after {what} the list stays closed");
        assert_eq!(shown(&edit), ("~/Dow", ""), "after {what} no tail");
    }
}

#[test]
fn escape_over_a_listed_folder_keeps_the_next_folders_late_listing_from_reopening_it() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Do");
    serve(&mut pc, &mut edit, &[HOME]);
    typed(&mut pc, &mut edit, "cuments/");
    let docs = pc.take_want().expect("lists Documents");
    for _ in 0.."cuments/".len() {
        pc.edit(&mut edit, EditKey::Backspace { word: false });
    }
    assert!(pc.is_open(), "the home listing shows again");
    assert!(pc.nav(&mut edit, Key::Escape));
    pc.set_listing(&mut edit, &docs, entries(&["a.txt"]));
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(!pc.is_open(), "the list stays closed");
}

#[test]
fn the_next_key_after_a_closed_list_opens_it_from_the_late_listing() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/D");
    let want = pc.take_want().expect("lists the home folder");
    pc.close();
    pc.set_listing(&mut edit, &want, entries(HOME.1));
    typed(&mut pc, &mut edit, "o");
    assert_eq!(pc.take_want(), None, "the late listing is kept");
    assert_eq!(pc.rows(), ["Documents/", "Downloads/", "Docs.txt"]);
}

#[test]
fn a_click_takes_the_row_under_it() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Do");
    serve(&mut pc, &mut edit, &[HOME]);
    let cm = Theme::default().controls();
    let lay = layout(&pc, Rect::new(10, 10, 200, 21), None, &cm);
    let y = lay.list.y + 1 + lay.row_h + lay.row_h / 2;
    assert_eq!(hit(&pc, &lay, 20, y), Some(1));
    assert_eq!(hit(&pc, &lay, 20, lay.list.y), None, "the frame");
    pc.take(&mut edit, 1);
    assert_eq!(edit.text(), "~/Downloads/");
}

#[test]
fn undo_after_take_restores_the_typed_text() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/Do");
    serve(&mut pc, &mut edit, &[HOME]);
    pc.take(&mut edit, 1);
    assert_eq!(edit.text(), "~/Downloads/");
    pc.edit(&mut edit, EditKey::Undo);
    assert_eq!(edit.text(), "~/Do");
    pc.edit(&mut edit, EditKey::Redo);
    assert_eq!(edit.text(), "~/Downloads/");
}

#[test]
fn undo_after_taking_a_shorter_program_name_restores_the_typed_line() {
    let mut pc = PathComplete::new(Scope::Shell);
    pc.set_names(vec!["Vim".into()]);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "  vi");
    assert_eq!(pc.rows(), ["Vim"]);
    pc.take(&mut edit, 0);
    assert_eq!(edit.text(), "Vim");
    pc.edit(&mut edit, EditKey::Undo);
    assert_eq!(edit.text(), "  vi");
}

#[test]
fn undo_after_take_keeps_the_earlier_deletes_in_their_own_step() {
    let mut pc = PathComplete::new(Scope::Shell);
    pc.set_names(vec!["Vim".into()]);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "virtu");
    for _ in 0..3 {
        pc.edit(&mut edit, EditKey::Backspace { word: false });
    }
    pc.take(&mut edit, 0);
    assert_eq!(edit.text(), "Vim");
    pc.edit(&mut edit, EditKey::Undo);
    assert_eq!(edit.text(), "vi");
    pc.edit(&mut edit, EditKey::Undo);
    assert_eq!(edit.text(), "virtu");
}

#[test]
fn a_list_with_no_room_below_goes_over_the_field_and_scrolls() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/");
    serve(&mut pc, &mut edit, &[HOME]);
    let cm = Theme::default().controls();
    let field = Rect::new(0, 60, 200, 21);
    let lay = layout(&pc, field, Some(Rect::new(0, 0, 200, 100)), &cm);
    let rows = ((60 - 2) / cm.combo_row) as usize;
    assert_eq!(lay.rows, rows);
    assert_eq!(lay.list.bottom(), field.y, "over the field");
    assert!(lay.scrollbar.is_some(), "five matches, fewer rows");
    let lay = layout(&pc, field, Some(Rect::new(0, 0, 200, 300)), &cm);
    assert_eq!((lay.rows, lay.list.y), (5, field.bottom()));
}

#[test]
fn the_wheel_scrolls_a_list_with_more_matches_than_rows_and_keys_bring_the_highlight_back() {
    let names: Vec<String> = (0..10).map(|i| format!("f{i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "/tmp/");
    serve(&mut pc, &mut edit, &[("/tmp/", &names)]);
    assert!(!pc.wheel(10, 3), "every row shows: nothing to scroll");
    assert!(pc.wheel(4, 3));
    assert_eq!(pc.top(4), 3);
    assert!(pc.wheel(4, 30));
    assert_eq!(pc.top(4), 6, "no further than the last row");
    let cm = Theme::default().controls();
    let field = Rect::new(0, 0, 200, 21);
    let lay = layout(
        &pc,
        field,
        Some(Rect::new(0, 0, 200, 21 + 4 * cm.combo_row + 2)),
        &cm,
    );
    assert_eq!(lay.rows, 4);
    assert_eq!(
        hit(&pc, &lay, 20, lay.list.y + 1),
        Some(6),
        "the top row in view"
    );
    pc.nav(&mut edit, Key::Down);
    assert_eq!(
        (pc.hot(), pc.top(4)),
        (Some(0), 0),
        "Down brings row 0 back in view"
    );
    assert!(pc.wheel(4, -3), "up at the top still takes the wheel");
    assert_eq!(pc.top(4), 0);
    pc.close();
    assert!(!pc.wheel(4, 3), "a closed list leaves it");
}

fn pc_for_draw() -> PathComplete {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/D");
    serve(&mut pc, &mut edit, &[HOME]);
    pc.nav(&mut edit, Key::Down);
    pc.nav(&mut edit, Key::Down);
    pc
}

use crate::pins::fnv;

#[test]
fn the_list_pins_in_each_interface_at_scale_1_and_2() {
    crate::pins::fonts();
    let pc = pc_for_draw();
    let text = TextRenderer::load(&FontConfig::default());
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = theme_for(i);
        let cm = theme.controls();
        let lay = layout(&pc, Rect::new(4, -17, 160, 21), None, &cm);
        for s in [1, 2] {
            let w = (lay.list.right() + 8) as u32;
            let h = (lay.list.bottom() + 8) as u32;
            let mut c = Canvas::with_scale(w * s as u32, h * s as u32, s);
            let p = Paint { s, ..theme.paint() };
            draw(&pc, &mut c, &text, &p, &lay, theme.fonts.size_px * s as u32);
            let cs = &theme.colors;
            let hot = Rect::new(
                lay.list.x + 1,
                lay.list.y + 1 + lay.row_h,
                lay.list.width - 2,
                lay.row_h,
            );
            assert_eq!(
                c.get((hot.right() - 2) * s, (hot.y + hot.height / 2) * s),
                cs.hilight.argb(),
                "{i:?} @{s}: the second row is lit"
            );
            assert_eq!(
                c.get((hot.right() - 2) * s, (hot.bottom() + lay.row_h / 2) * s),
                cs.window.argb(),
                "{i:?} @{s}: the third is not"
            );
            got.push((format!("{i:?} {s}"), fnv(&c)));
        }
    }
    crate::pins::check("controls/pathcomplete", &got);
}

#[test]
fn the_list_reads_as_a_list_box_with_the_highlight_selected() {
    let pc = pc_for_draw();
    let cm = Theme::default().controls();
    let lay = layout(&pc, Rect::new(0, 0, 160, 21), None, &cm);
    let mut tree = Tree::window("", (200, 300));
    access(&pc, &lay, &mut tree, crate::access::ROOT);
    let list = crate::access::Tree::id_of(crate::access::ROOT, "completions");
    assert_eq!(tree.get(list).map(|n| n.role()), Some(Role::ListBox));
    let second = tree
        .find(Role::ListBoxOption, "Documents/")
        .expect("an option");
    assert_eq!(tree.get(second).unwrap().is_selected(), Some(true));
    let first = tree
        .find(Role::ListBoxOption, "Desktop/")
        .expect("an option");
    assert_eq!(tree.get(first).unwrap().is_selected(), Some(false));
    assert_eq!(
        crate::access::heard_place(&tree, second),
        (Some(2), Some(pc.rows().len()))
    );
}

#[test]
fn the_file_dialogs_file_name_completes_from_its_folder_on_a_popup() {
    use crate::controls::filedlg::{self, DlgMode, Fields, FileDlg};
    use crate::controls::placesbar::Place;
    use crate::selection::Mods;
    let mut d = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["All Files (*.*)".into()],
            mode: DlgMode::Open,
            multiple: false,
        },
        vec![Place {
            label: "My Computer".into(),
            icon: None,
            enabled: true,
            pinned: false,
        }],
    );
    let (w, h) = d.client();
    let r = Rect::new(0, 0, w, h);
    let key = |d: &mut FileDlg, k| d.key(r, k, None, Mods::default());
    key(&mut d, form::Key::Edit(EditKey::Insert("n".into())));
    let (pc, edit) = d.completion();
    let want = pc.take_want().expect("lists the open folder");
    assert_eq!(want.dir, "", "relative to the open folder");
    pc.set_listing(edit, &want, entries(&["notes/", "new.txt", "old.txt"]));
    assert_eq!(pc.rows(), ["notes/", "new.txt"]);

    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let mut tree = Tree::window("Open", (w, h));
    d.access(&mut tree, r, &text, px);
    assert!(
        tree.find(Role::ListBoxOption, "notes/").is_some(),
        "File name's matches read as a list"
    );
    let mut p = filedlg::Popped {
        dlg: &mut d,
        text: std::rc::Rc::new(text),
        px,
    };
    p.host();
    let spots = p.spots();
    assert_eq!(spots.len(), 1, "the list goes on a popup");
    assert!(matches!(spots[0].anchor, Anchor::Below(_)));
    assert!(p.under_typing(), "which leaves File name the keys");
    let mut left = d.clone();
    assert!(left.set_keyboard(false) && !left.completion().0.is_open());
    assert!(!left.set_keyboard(true), "and stays closed");

    assert!(matches!(
        key(&mut d, form::Key::Down),
        filedlg::Event::Redraw
    ));
    assert!(matches!(
        key(&mut d, form::Key::Enter),
        filedlg::Event::Redraw
    ));
    assert_eq!(
        d.file_name(),
        "notes/",
        "Enter takes the row and opens nothing"
    );
}

/// Every row, lit or not, keeps its ink at every text size under every interface, at scale 2
/// drawn by the paint and by the canvas.
#[test]
fn the_rows_keep_their_ink_at_every_text_size_and_scale() {
    crate::pins::fonts();
    let pc = pc_for_draw();
    let text = TextRenderer::load(&FontConfig::default());
    let mut cut = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 125, 150, 175, 200] {
            let theme = theme_for(i).with_text_size(pct);
            let lay = layout(&pc, Rect::new(4, -17, 160, 21), None, &theme.controls());
            for (s, by_canvas) in [(1, false), (2, false), (2, true)] {
                let (ps, cs) = if by_canvas { (1, s) } else { (s, 1) };
                let w = ((lay.list.right() + 8) * ps) as u32;
                let h = ((lay.list.bottom() + 8) * ps) as u32;
                let mut c = Canvas::with_scale(w, h, cs);
                let p = Paint {
                    s: ps,
                    ..theme.paint()
                };
                let px = theme.fonts.size_px * ps as u32;
                let ((), cuts) =
                    crate::pins::clipped_ink(|| draw(&pc, &mut c, &text, &p, &lay, px));
                cut.extend(
                    cuts.into_iter()
                        .map(|c| (format!("{i:?} {pct}% x{s} {by_canvas}"), c.text, c.rows)),
                );
            }
        }
    }
    assert_eq!(
        cut,
        Vec::new(),
        "(look, text size, scale, by the canvas, row, ink rows cut)"
    );
}

#[test]
fn hover_reports_only_a_move_to_another_row_and_leaves_a_keyed_highlight_lit() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/D");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(pc.hover(Some(1)), "a new row lights");
    assert_eq!(pc.hot(), Some(1));
    assert!(!pc.hover(Some(1)), "the same row again moves nothing");
    assert!(
        pc.hover(None),
        "off the rows the pointer's highlight goes out"
    );
    assert_eq!(pc.hot(), None);
    assert!(!pc.hover(None));

    assert!(pc.hover(Some(1)));
    assert!(pc.nav_key(&mut edit, &form::Key::Down));
    assert_eq!(pc.hot(), Some(2));
    assert!(!pc.hover(None), "a highlight Down moved stays");
    assert_eq!(pc.hot(), Some(2));
}

#[test]
fn enter_leaves_a_row_only_the_pointer_lit_and_goes_on_with_what_is_typed() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/D");
    serve(&mut pc, &mut edit, &[HOME]);
    let shown = edit.text().to_string();
    assert!(pc.hover(Some(1)), "the list opened under a resting pointer");
    assert!(!pc.nav_key(&mut edit, &form::Key::Enter));
    assert_eq!(edit.text(), shown);
    assert!(!pc.is_open());
}

#[test]
fn enter_takes_a_row_down_lit_under_a_pointer_that_then_moves_on_it() {
    let mut pc = PathComplete::new(Scope::Rooted);
    let mut edit = TextEdit::new("", false);
    typed(&mut pc, &mut edit, "~/D");
    serve(&mut pc, &mut edit, &[HOME]);
    assert!(pc.nav_key(&mut edit, &form::Key::Down));
    let row = pc.rows()[0].clone();
    assert!(!pc.hover(Some(0)), "the row is lit already");
    assert!(pc.nav_key(&mut edit, &form::Key::Enter));
    assert_eq!(edit.text(), format!("~/{row}"));
}
