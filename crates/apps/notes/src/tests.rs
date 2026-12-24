use super::*;
use repriseapp::{BTN_LEFT, BTN_RIGHT, KeyInput, Mods, PointerInput};
use reprisekit::interface::Interface;
use reprisekit::textedit::{EditKey, keysym};
use reprisekit::theme::FontConfig;
use std::path::Path;
use std::time::Duration;

fn ctx_with(theme: Theme) -> Ctx {
    Ctx::new(
        theme,
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size(NOTE_SIZE)
}

fn test_ctx() -> Ctx {
    ctx_with(Theme::default())
}

/// The program over notes kept in `dir`, started.
fn started(dir: &Path) -> Notes {
    let mut n = Notes::new(Some(dir.to_path_buf()), false);
    assert_eq!(
        n.start(repriseapp::Waker::noop()),
        repriseapp::Start::Continue
    );
    n
}

#[test]
fn a_blink_draws_the_notes_caret_alone() {
    for look in [Interface::Classic, Interface::Glass] {
        let mut ctx = ctx_with(reprisekit::interfaces::theme_for(look));
        let mut n = Notes::new(None, false);
        let win = n.add(Saved {
            id: "1".into(),
            text: "Milk and apples".into(),
            colour: Colour::Yellow,
            size: None,
        });
        n.event(win, Event::Focus(true), &mut ctx);
        let (whole, blink) = repriseapp::check_blink_for_tests(&mut n, win, &mut ctx);
        assert!(blink * 50 < whole, "{look:?}: {blink} of {whole} px");
    }
}

/// Every frame here equals the window drawn whole ([`repriseapp::FrameCheck`]).
#[test]
fn typing_draws_the_lines_it_changes() {
    use repriseapp::{Frame, FrameCheck};
    use reprisekit::raster::Target;
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for scale in [1, 2] {
            let mut ctx = ctx_with(reprisekit::interfaces::theme_for(look));
            let mut n = Notes::new(None, false);
            let win = n.add(Saved {
                id: "1".into(),
                text: "Milk\nApples and a line that wraps in the note\nTea".into(),
                colour: Colour::Yellow,
                size: None,
            });
            n.event(win, Event::Focus(true), &mut ctx);
            let window = NOTE_SIZE.0 * NOTE_SIZE.1;
            let mut w = FrameCheck::new(&mut n, win, Target::plain(scale), &mut ctx);
            let undo = edit_key('z' as u32, EditKey::Undo);
            for ev in [
                typed("g"),
                typed("j"),
                sym_key(keysym::DOWN),
                typed("w"),
                undo,
            ] {
                let what = format!("{look:?}, {ev:?}");
                let Event::Key(k) = &ev else { unreachable!() };
                let up = Event::KeyUp(k.clone());
                match w.event(&mut n, ev, &mut ctx) {
                    Frame::Parts(areas, _) => {
                        let px: i32 = areas.iter().map(|r| r.width * r.height).sum();
                        assert!(3 * px < window, "{what}: {areas:?} of {window} px");
                    }
                    other => panic!("{what}: {other:?}"),
                }
                assert_eq!(w.event(&mut n, up, &mut ctx), Frame::None, "{what}");
                assert_eq!(w.event(&mut n, Event::Wake, &mut ctx), Frame::None);
            }
            let menu = press(60, 60, BTN_RIGHT);
            assert_eq!(w.event(&mut n, menu, &mut ctx), Frame::Whole);
            let esc = sym_key(keysym::ESCAPE);
            assert_eq!(w.event(&mut n, esc, &mut ctx), Frame::Whole);
            w.event(&mut n, press(60, 60, BTN_LEFT), &mut ctx);
            w.event(
                &mut n,
                Event::Pointer(PointerInput::Motion { x: 90, y: 90 }),
                &mut ctx,
            );
            w.event(&mut n, release(90, 90), &mut ctx);
        }
    }
}

fn typed(text: &str) -> Event {
    Event::Key(KeyInput {
        sym: 0,
        utf8: Some(text.into()),
        mods: Mods::default(),
        edit: Some(EditKey::Insert(text.into())),
    })
}

fn char_key(c: char) -> Event {
    Event::Key(KeyInput {
        sym: c as u32,
        utf8: Some(c.to_string()),
        mods: Mods::default(),
        edit: None,
    })
}

fn sym_key(sym: u32) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods: Mods::default(),
        edit: None,
    })
}

fn press(x: i32, y: i32, button: u32) -> Event {
    Event::Pointer(PointerInput::Press {
        x,
        y,
        button,
        time: 0,
        mods: Mods::default(),
    })
}

fn release(x: i32, y: i32) -> Event {
    Event::Pointer(PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: Mods::default(),
    })
}

fn click(n: &mut Notes, win: WinId, (x, y): (i32, i32), ctx: &mut Ctx) -> Reply {
    n.event(win, press(x, y, BTN_LEFT), ctx);
    n.event(win, release(x, y), ctx)
}

fn later() -> Instant {
    Instant::now() + Autosave::DELAY + Duration::from_millis(50)
}

fn kept(dir: &Path) -> Vec<Saved> {
    store::load(dir)
}

#[test]
fn a_first_start_opens_one_empty_note_and_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let n = started(dir.path());
    let kids = n.children();
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].title, "Sticky Note");
    assert_eq!(kids[0].size, NOTE_SIZE);
    assert_eq!(n.parent(kids[0].id), None, "a window of its own");
    assert_eq!(
        kept(dir.path()).len(),
        1,
        "written before anything is typed"
    );
}

#[test]
fn a_shift_press_selects_from_the_caret() {
    let mut ctx = test_ctx();
    let mut n = Notes::new(None, false);
    let win = n.add(Saved {
        id: "1".into(),
        text: "milk and apples".into(),
        colour: Colour::Yellow,
        size: None,
    });
    let r = n.edit_layout(&n.notes[0], &ctx).inner;
    let mut press = |x, time, shift| {
        let press = PointerInput::Press {
            x,
            y: r.y + 4,
            button: BTN_LEFT,
            time,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        };
        n.event(win, Event::Pointer(press), &mut ctx);
        n.event(win, release(x, r.y + 4), &mut ctx);
        n.notes[0].edit.selected_text()
    };
    assert_eq!(press(r.x + 1, 1000, false), "");
    assert_eq!(press(r.right() - 4, 3000, true), "milk and apples");
}

#[test]
fn alt_and_a_letter_types_nothing() {
    let mut ctx = test_ctx();
    let mut n = Notes::new(None, false);
    let win = n.add(Saved {
        id: "1".into(),
        text: "milk".into(),
        colour: Colour::Yellow,
        size: None,
    });
    let key = |alt: bool| {
        Event::Key(KeyInput {
            sym: 'z' as u32,
            utf8: Some("z".into()),
            mods: Mods {
                alt,
                ..Mods::default()
            },
            edit: Some(EditKey::Insert("z".into())),
        })
    };
    n.event(win, key(true), &mut ctx);
    assert_eq!(n.notes[0].edit.text(), "milk");
    n.event(win, key(false), &mut ctx);
    assert_eq!(n.notes[0].edit.text(), "zmilk");
}

#[test]
fn a_new_note_grows_with_the_text_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut n = Notes::new(Some(dir.path().to_path_buf()), false);
    n.forms = Theme::default().with_form_text(200);
    n.start(repriseapp::Waker::noop());
    assert_eq!(n.children()[0].size, (400, 360));
    assert_eq!(n.initial_size(), (400, 360));
}

#[test]
fn a_login_start_with_no_notes_ends_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut n = Notes::new(Some(dir.path().to_path_buf()), true);
    assert_eq!(
        n.start(repriseapp::Waker::noop()),
        repriseapp::Start::Exit(0)
    );
    assert!(kept(dir.path()).is_empty(), "no note made");
}

/// A save that fails stays pending and says so once; the next pause tries it again.
#[test]
fn a_failed_save_is_kept_pending_and_told_once() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root writes into any folder, so there is nothing to check.
    if std::fs::File::create(dir.path().join("probe")).is_err() {
        n.event(win, typed("Buy milk"), &mut ctx);
        assert!(n.save_due(later()), "the failed save still waits");
        let error = &mut n.notes[0].error;
        assert!(error.is_shown(), "the box says the note was not saved");
        let shown = error.win().expect("the box");
        error.close();
        assert_eq!(n.parent(shown), Some(win));
        assert!(n.save_due(later() + Autosave::DELAY));
        assert!(
            !n.notes[0].error.is_shown(),
            "a second failure in a row is not told again"
        );
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            !n.save_due(later() + 2 * Autosave::DELAY),
            "the retry went through"
        );
        assert_eq!(kept(dir.path())[0].text, "Buy milk");
    }
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn typing_is_written_after_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    let reply = n.event(win, typed("Buy milk"), &mut ctx);
    assert!(reply.tick, "a tick comes back to write it");
    assert_eq!(kept(dir.path())[0].text, "", "not yet");
    assert!(!n.save_due(later()), "nothing waits after the write");
    assert_eq!(kept(dir.path())[0].text, "Buy milk");
    assert_eq!(n.children()[0].title, "Buy milk");
}

#[test]
fn moving_the_caret_waits_on_no_write() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("Buy milk"), &mut ctx);
    assert!(!n.save_due(later()));
    n.event(win, sym_key(keysym::UP), &mut ctx);
    let left = Event::Key(KeyInput {
        sym: keysym::LEFT,
        utf8: None,
        mods: Mods::default(),
        edit: Some(EditKey::Left {
            select: true,
            word: false,
        }),
    });
    let reply = n.event(win, left, &mut ctx);
    assert!(reply.redraw, "the caret moved");
    assert!(!n.notes[0].save.pending(), "a move is no change to keep");
}

#[test]
fn a_close_writes_what_waits_and_ends_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("x"), &mut ctx);
    let reply = n.event(win, Event::CloseRequest, &mut ctx);
    assert!(reply.quit);
    assert_eq!(kept(dir.path())[0].text, "x", "kept, not deleted");
}

#[test]
fn kept_notes_come_back_with_their_text_colour_size_and_own_place() {
    let dir = tempfile::tempdir().unwrap();
    for (id, text, colour) in [
        ("1", "one", Colour::Green),
        ("2", "two\nlines", Colour::Blue),
    ] {
        store::write(
            dir.path(),
            &Saved {
                id: id.into(),
                text: text.into(),
                colour,
                size: Some((300, 220)),
            },
        )
        .unwrap();
    }
    let mut n = Notes::new(Some(dir.path().to_path_buf()), true);
    assert_eq!(
        n.start(repriseapp::Waker::noop()),
        repriseapp::Start::Continue
    );
    let kids = n.children();
    let titles: Vec<&str> = kids.iter().map(|k| k.title.as_str()).collect();
    assert_eq!(titles, ["one", "two"]);
    assert!(kids.iter().all(|k| k.size == (300, 220)));
    assert_eq!(n.notes[1].edit.text(), "two\nlines");
    assert_eq!(n.notes[1].colour, Colour::Blue);
    assert_eq!(n.place_tag(kids[0].id).as_deref(), Some("note-1"));
    assert_eq!(n.place_tag(kids[1].id).as_deref(), Some("note-2"));
}

#[test]
fn a_resize_is_kept_as_the_notes_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    ctx.size = (260, 240);
    n.event(win, Event::Resized, &mut ctx);
    n.save_due(later());
    assert_eq!(kept(dir.path())[0].size, Some((260, 240)));
}

#[test]
fn the_colour_rows_mark_the_notes_colour_and_a_pick_recolours_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, press(60, 80, BTN_RIGHT), &mut ctx);
    let menu = n.menu.as_ref().expect("a right-click opens the menu");
    let radios: Vec<Option<(String, bool)>> = (menu.tree().iter())
        .map(|item| match item {
            reprisekit::controls::menu::MenuItem::Entry { label, checked, .. } => {
                Some((label.replace('&', ""), *checked))
            }
            _ => None,
        })
        .skip(10)
        .collect();
    let want: Vec<Option<(String, bool)>> = [
        Some(("Yellow", true)),
        Some(("Green", false)),
        Some(("Pink", false)),
        Some(("Purple", false)),
        Some(("Blue", false)),
        Some(("White", false)),
        None,
        Some(("New Note", false)),
        Some(("Delete Note", false)),
    ]
    .iter()
    .map(|row| row.map(|(l, r)| (l.to_string(), r)))
    .collect();
    assert_eq!(
        radios, want,
        "under Undo..Select All, a separator between the colours and New Note"
    );
    n.event(win, char_key('g'), &mut ctx);
    assert!(n.menu.is_none(), "the pick closes it");
    assert_eq!(n.notes[0].colour, Colour::Green);
    n.save_due(later());
    assert_eq!(kept(dir.path())[0].colour, Colour::Green);
}

#[test]
fn the_menus_new_note_and_delete_note_rows_run_under_the_separator() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("keep me?"), &mut ctx);
    n.event(win, press(60, 80, BTN_RIGHT), &mut ctx);
    let asked = n.event(win, char_key('n'), &mut ctx);
    assert_eq!(asked.handoffs, 1, "New Note asks for a token");
    assert_eq!(n.notes[0].colour, Colour::Yellow, "the colour stays");
    n.event(win, press(60, 80, BTN_RIGHT), &mut ctx);
    n.event(win, char_key('o'), &mut ctx);
    assert!(n.notes[0].asks.win().is_some(), "Delete Note asks");
}

#[test]
fn a_long_first_line_titles_the_note_cut_before_a_word_with_dots() {
    let dir = tempfile::tempdir().unwrap();
    let mut n = started(dir.path());
    let long = "Buy milk. A longer line of text to see how wrapping works in a note.";
    n.notes[0].edit = MultiEdit::new(&format!("\n{long}\nsecond line"));
    assert_eq!(n.notes[0].title(), "Buy milk. A longer line of text to...");
    n.notes[0].edit = MultiEdit::new(&"x".repeat(60));
    assert_eq!(
        n.notes[0].title(),
        format!("{}...", "x".repeat(37)),
        "a line with no space is cut mid-word"
    );
    n.notes[0].edit = MultiEdit::new("  Buy milk  \nthen bread");
    assert_eq!(n.notes[0].title(), "Buy milk", "a short line stays whole");
}

#[test]
fn the_menu_runs_undo_on_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("abc"), &mut ctx);
    n.event(win, press(60, 80, BTN_RIGHT), &mut ctx);
    n.event(win, char_key('u'), &mut ctx);
    assert_eq!(n.notes[0].edit.text(), "");
}

#[test]
fn plus_opens_a_note_in_the_same_colour_and_ctrl_n_too() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.notes[0].colour = Colour::Pink;
    let asked = click(&mut n, win, (8, 8), &mut ctx);
    assert_eq!(asked.handoffs, 1, "a token on the click");
    assert_eq!(n.notes.len(), 1, "the note waits for it");
    let handed = n.event(MAIN, Event::Handoff(instance::Handoff::default()), &mut ctx);
    assert_eq!(n.notes.len(), 2);
    assert_eq!(n.notes[1].colour, Colour::Pink);
    assert_eq!(handed.activate.map(|(w, _)| w), Some(n.notes[1].win));
    n.event(
        win,
        Event::Key(KeyInput {
            sym: 0x6e,
            utf8: Some("n".into()),
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
            edit: None,
        }),
        &mut ctx,
    );
    n.event(MAIN, Event::Handoff(instance::Handoff::default()), &mut ctx);
    assert_eq!(n.notes.len(), 3);
    assert_eq!(kept(dir.path()).len(), 3);
    let ids: std::collections::BTreeSet<_> = n.notes.iter().map(|n| n.id.clone()).collect();
    assert_eq!(ids.len(), 3, "each its own id");
}

#[test]
fn x_deletes_an_empty_note_at_once_and_asks_for_one_with_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let first = n.notes[0].win;
    let second = n.new_note(Colour::Yellow);
    let x = (NOTE_SIZE.0 - 8, 8);
    let reply = click(&mut n, second, x, &mut ctx);
    assert!(!reply.quit);
    assert_eq!(n.notes.len(), 1, "an empty note goes without a word");
    n.event(first, typed("keep me?"), &mut ctx);
    click(&mut n, first, x, &mut ctx);
    let ask = n.notes[0].asks.win().expect("a note with text asks");
    assert_eq!(n.parent(ask), Some(first));
    assert_eq!(n.caption(ask), Caption::Prompt);
    let mut c = Canvas::new(400, 200);
    n.draw(ask, &mut c, &ctx);
    n.event(ask, sym_key(keysym::ESCAPE), &mut ctx);
    assert!(n.notes[0].asks.is_empty());
    assert_eq!(n.notes.len(), 1, "Escape keeps it");
    click(&mut n, first, x, &mut ctx);
    let ask = n.notes[0].asks.win().expect("asked again");
    n.draw(ask, &mut c, &ctx);
    let reply = n.event(ask, sym_key(keysym::RETURN), &mut ctx);
    assert!(n.notes.is_empty());
    assert!(reply.quit, "the last note gone ends the program");
    assert!(
        std::fs::read_dir(dir.path()).unwrap().next().is_none(),
        "its files went too"
    );
}

#[test]
fn a_delete_question_stays_on_its_note_and_answers_for_it_when_another_note_asks() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let a = n.notes[0].win;
    let b = n.new_note(Colour::Yellow);
    let x = (NOTE_SIZE.0 - 8, 8);
    for w in [a, b] {
        n.event(w, typed("text"), &mut ctx);
        click(&mut n, w, x, &mut ctx);
    }
    let ask_a = n.notes[0].asks.win().expect("A asks");
    let ask_b = n.notes[1].asks.win().expect("B asks");
    assert_ne!(ask_a, ask_b);
    assert_eq!(n.parent(ask_a), Some(a), "A's question stays on A");
    assert_eq!(n.parent(ask_b), Some(b));
    let kids: Vec<WinId> = n.children().iter().map(|k| k.id).collect();
    assert!(kids.contains(&ask_a) && kids.contains(&ask_b));
    n.event(ask_a, sym_key(keysym::RETURN), &mut ctx);
    assert_eq!(n.notes.len(), 1, "Yes on A's question deletes A");
    assert_eq!(n.notes[0].win, b);
    assert_eq!(
        n.notes[0].asks.win(),
        Some(ask_b),
        "B's question is still up"
    );
    n.event(ask_b, sym_key(keysym::ESCAPE), &mut ctx);
    assert_eq!(n.notes.len(), 1, "No on B's question keeps B");
}

#[test]
fn a_note_has_no_frame_and_its_strip_and_edges_move_and_resize_it() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    assert_eq!(n.caption(win), Caption::None);
    let (w, h) = NOTE_SIZE;
    assert_eq!(n.grip(win, (w / 2, 10), NOTE_SIZE), Some(Grip::Move));
    assert_eq!(n.grip(win, (8, 8), NOTE_SIZE), None, "New");
    assert_eq!(n.grip(win, (w / 2, h / 2), NOTE_SIZE), None, "the text");
    let corner = Grip::Resize(reprisekit::frame::Edges::BOTTOM | reprisekit::frame::Edges::RIGHT);
    assert_eq!(n.grip(win, (w - 1, h - 1), NOTE_SIZE), Some(corner));
    n.open_menu(win, (20, 40), false, &ctx);
    assert_eq!(
        n.grip(win, (w / 2, 10), NOTE_SIZE),
        None,
        "the menu takes the press"
    );
    assert_eq!(n.grip(win.named_in("confirm"), (1, 1), NOTE_SIZE), None);
}

use reprisekit::pins::fnv;

/// A focused yellow note long enough for a scroll bar, New lit.
fn long_note(i: Interface, scale: i32) -> Canvas {
    long_note_in(reprisekit::interfaces::theme_for(i), scale, || None)
}

/// [`long_note`] drawn in `theme`, with `light` as its light twin.
fn long_note_in(theme: Theme, scale: i32, light: fn() -> Option<Theme>) -> Canvas {
    let mut ctx = ctx_with(theme);
    let mut n = Notes::new(None, false);
    n.light_theme = light;
    let win = n.add(Saved {
        id: "1".into(),
        text: "Call the plumber\nabout the sink\n\n1\n2\n3\n4\n5\n6\n7\n8".into(),
        colour: Colour::Yellow,
        size: None,
    });
    n.event(win, Event::Focus(true), &mut ctx);
    n.event(
        win,
        Event::Pointer(PointerInput::Motion { x: 8, y: 8 }),
        &mut ctx,
    );
    let mut c = Canvas::with_scale(NOTE_SIZE.0 as u32, NOTE_SIZE.1 as u32, scale);
    ctx.at_scale(scale, |ctx| n.draw(win, &mut c, ctx));
    c
}

#[test]
fn a_note_pins_in_every_interface_at_scale_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for scale in [1, 2] {
            got.push((format!("{i:?}@{scale}"), fnv(&long_note(i, scale))));
        }
    }
    let file = reprisekit::crate_dir!().join("tests/pins/note.txt");
    reprisekit::pins::check_file(&file, &got);
}

#[test]
fn a_note_in_a_dark_interface_draws_as_in_its_light_one() {
    use reprisekit::blue::Variant;
    use reprisekit::interfaces::theme_with;
    fn blue(dark: bool) -> Theme {
        theme_with(Interface::Blue, Variant::Blue, dark, &Default::default())
    }
    fn glass(dark: bool) -> Theme {
        theme_with(Interface::Glass, Variant::Blue, dark, &Default::default())
    }
    for scale in [1, 2] {
        for (name, mode, light) in [
            (
                "Blue",
                blue as fn(bool) -> Theme,
                (|| Some(blue(false))) as fn() -> _,
            ),
            ("Glass", glass, || Some(glass(false))),
        ] {
            let dark = long_note_in(mode(true), scale, light);
            let pale = long_note_in(mode(false), scale, || None);
            assert!(
                dark.pixels == pale.pixels,
                "{name} at {scale}: the note draws as in the light mode"
            );
        }
    }
}

#[test]
fn the_edit_and_its_scroll_bar_leave_the_edge_whole_in_every_interface() {
    reprisekit::pins::fonts();
    let edge = Colour::Yellow.edge().argb();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for s in [1, 2] {
            let c = long_note(i, s);
            let (w, h) = (NOTE_SIZE.0 * s, NOTE_SIZE.1 * s);
            let at = |x: i32, y: i32| c.pixels[(y * w + x) as usize];
            let ring = (0..w)
                .flat_map(|x| (0..s).flat_map(move |d| [(x, d), (x, h - 1 - d)]))
                .chain((0..h).flat_map(|y| (0..s).flat_map(move |d| [(d, y), (w - 1 - d, y)])));
            for (x, y) in ring {
                assert_eq!(at(x, y), edge, "{i:?}@{s} ({x}, {y})");
            }
        }
    }
}

fn edit_key(sym: u32, edit: EditKey) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: None,
        mods: Mods::default(),
        edit: Some(edit),
    })
}

const PARAGRAPH: &str = "Call the plumber about the sink before Friday, and ask whether the old tap \
                         can stay or needs replacing too";

#[test]
fn a_long_paragraph_wraps_and_rewraps_when_the_note_is_resized() {
    let mut ctx = test_ctx();
    let mut n = Notes::new(None, false);
    let win = n.add(Saved {
        id: "1".into(),
        text: PARAGRAPH.into(),
        colour: Colour::Yellow,
        size: None,
    });
    n.event(win, Event::Focus(true), &mut ctx);
    let rows = |n: &Notes, ctx: &Ctx| {
        let lay = n.edit_layout(n.note(win).unwrap(), ctx);
        assert_eq!(lay.hscroll, None, "a note never scrolls sideways");
        lay.total
    };
    let narrow = rows(&n, &ctx);
    assert!(narrow > 2, "{narrow} rows");
    n.event(
        win,
        edit_key(keysym::END, EditKey::End { select: false }),
        &mut ctx,
    );
    let end = n.notes[0].edit.caret();
    assert!(end.col < PARAGRAPH.len(), "End stays on the first row");
    n.event(win, sym_key(keysym::DOWN), &mut ctx);
    n.event(
        win,
        edit_key(keysym::HOME, EditKey::Home { select: false }),
        &mut ctx,
    );
    assert_eq!(
        n.notes[0].edit.caret().col,
        end.col + 1,
        "the second row's start"
    );
    ctx.size = (NOTE_SIZE.0 * 2, NOTE_SIZE.1);
    n.event(win, Event::Resized, &mut ctx);
    let wide = rows(&n, &ctx);
    assert!(
        wide < narrow,
        "{wide} rows at twice the width, {narrow} before"
    );
}

#[test]
fn a_wrapped_note_pins_in_every_interface_at_scale_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for scale in [1, 2] {
            let mut ctx = ctx_with(reprisekit::interfaces::theme_for(i));
            let mut n = Notes::new(None, false);
            let win = n.add(Saved {
                id: "1".into(),
                text: format!("{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}"),
                colour: Colour::Green,
                size: None,
            });
            n.event(win, Event::Focus(true), &mut ctx);
            n.event(
                win,
                edit_key(keysym::END, EditKey::End { select: false }),
                &mut ctx,
            );
            n.event(
                win,
                Event::Pointer(PointerInput::Motion { x: 8, y: 8 }),
                &mut ctx,
            );
            let mut c = Canvas::with_scale(NOTE_SIZE.0 as u32, NOTE_SIZE.1 as u32, scale);
            ctx.at_scale(scale, |ctx| n.draw(win, &mut c, ctx));
            got.push((format!("{i:?}@{scale}"), fnv(&c)));
        }
    }
    let file = reprisekit::crate_dir!().join("tests/pins/wrapped_note.txt");
    reprisekit::pins::check_file(&file, &got);
}

/// Holds `n`'s home worker on a job it gave up on, as a notes folder on a mount that stopped
/// answering; the returned sender lets it go.
fn stop_home(n: &Notes) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let held = n.home.send(move || {
        let _ = gate.recv();
    });
    assert_eq!(held.wait(Duration::ZERO), None);
    go
}

/// Wakes `n` until `done`; the last wake's reply.
fn wake_until(n: &mut Notes, what: &str, done: impl Fn(&Notes, &Reply) -> bool) -> Reply {
    let mut ctx = test_ctx();
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let reply = n.event(MAIN, Event::Wake, &mut ctx);
        if done(n, &reply) {
            return reply;
        }
        assert!(Instant::now() < until, "{what}");
        std::thread::yield_now();
    }
}

fn keep(dir: &Path, id: &str, text: &str) {
    let saved = Saved {
        id: id.into(),
        text: text.into(),
        colour: Colour::Green,
        size: None,
    };
    store::write(dir, &saved).unwrap();
}

#[test]
fn a_start_on_a_folder_that_does_not_answer_opens_a_note_and_adds_the_kept_ones_when_they_land() {
    let dir = tempfile::tempdir().unwrap();
    keep(dir.path(), "1", "kept");
    let mut n = Notes::bare(Some(dir.path().to_path_buf()), false);
    let go = stop_home(&n);
    let start = Instant::now();
    n.load();
    assert_eq!(
        n.start(repriseapp::Waker::noop()),
        repriseapp::Start::Continue
    );
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the start waited on the folder"
    );
    assert_eq!(n.notes.len(), 1, "a new note shows at once");
    go.send(()).unwrap();
    let reply = wake_until(&mut n, "the kept note never landed", |n, _| {
        n.notes.len() == 2
    });
    assert!(reply.redraw_all && !reply.quit);
    assert!(n.notes.iter().any(|n| n.edit.text() == "kept"));
    wake_until(&mut n, "the new note was never written", |_, _| {
        kept(dir.path()).len() == 2
    });
}

#[test]
fn a_login_start_on_a_folder_that_does_not_answer_ends_once_it_reads_no_notes() {
    let dir = tempfile::tempdir().unwrap();
    let mut n = Notes::bare(Some(dir.path().to_path_buf()), true);
    let go = stop_home(&n);
    n.load();
    assert_eq!(
        n.start(repriseapp::Waker::noop()),
        repriseapp::Start::Continue,
        "it waits for the read"
    );
    assert!(n.notes.is_empty());
    go.send(()).unwrap();
    wake_until(&mut n, "the program never ended", |_, r| r.quit);
    assert!(kept(dir.path()).is_empty(), "no note made");
}

#[test]
fn a_note_deleted_while_its_save_waits_on_the_folder_stays_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("Buy milk"), &mut ctx);
    let go = stop_home(&n);
    let start = Instant::now();
    assert!(!n.save_due(later()), "the save is out");
    n.delete(win);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the loop waited on the folder"
    );
    go.send(()).unwrap();
    let synced = n.home.send(|| ());
    synced
        .wait(Duration::from_secs(30))
        .expect("the worker ran");
    assert!(
        kept(dir.path()).is_empty(),
        "the save left behind did not bring it back"
    );
}

#[test]
fn a_save_that_fails_past_the_wait_is_told_on_a_wake() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("Buy milk"), &mut ctx);
    let go = stop_home(&n);
    assert!(!n.save_due(later()), "the save is out");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root writes into any folder, so there is nothing to check.
    if std::fs::File::create(dir.path().join("probe")).is_err() {
        go.send(()).unwrap();
        wake_until(&mut n, "the failure was never told", |n, _| {
            n.notes[0].error.is_shown()
        });
        assert!(n.notes[0].save.pending(), "the save is tried again");
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let go = stop_home(&n);
        assert!(!n.save_due(later()), "the retry is out");
        go.send(()).unwrap();
        wake_until(&mut n, "the late save never cleared the failure", |n, _| {
            !n.failing
        });
    }
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_close_while_a_save_waits_on_the_folder_hides_the_notes_and_quits_once_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("Buy milk"), &mut ctx);
    let go = stop_home(&n);
    let reply = n.event(win, Event::CloseRequest, &mut ctx);
    assert!(!reply.quit, "the save is still out");
    assert!(n.children().is_empty(), "the notes are hidden");
    go.send(()).unwrap();
    wake_until(&mut n, "it never quit", |_, r| r.quit);
    assert_eq!(kept(dir.path())[0].text, "Buy milk");
}

/// `n`'s folder at `dir` takes no writes from here on; false as root, who writes anywhere.
fn refuse_writes(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    std::fs::File::create(dir.join("probe")).is_err()
}

/// Checks that `n` stays open over its unsaved note, with No the default, and gives the question's
/// window.
fn asks_to_close_unsaved(n: &Notes) -> WinId {
    let note = &n.notes[0];
    let (b, ask) = note.asks.up().expect("the question is up");
    assert_eq!((*ask, b.fields.default), (Ask::CloseUnsaved, 1));
    assert!(
        b.fields.text.contains("Permission denied"),
        "{}",
        b.fields.text
    );
    assert!(!note.error.is_shown(), "one box says why");
    assert_eq!(note.edit.text(), "Buy milk");
    assert!(!n.closing && n.children().iter().any(|c| c.id == note.win));
    note.asks.win().unwrap()
}

#[test]
fn a_close_that_cannot_save_a_note_asks_and_only_yes_quits() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("Buy milk"), &mut ctx);
    if refuse_writes(dir.path()) {
        assert!(!n.event(win, Event::CloseRequest, &mut ctx).quit);
        asks_to_close_unsaved(&n);
        assert!(!n.event(win, Event::CloseRequest, &mut ctx).quit);
        assert_eq!(n.notes[0].asks.len(), 1, "asked once");
        let ask = asks_to_close_unsaved(&n);
        let kept_open = n.event(ask, sym_key(keysym::RETURN), &mut ctx);
        assert!(!kept_open.quit && n.notes[0].asks.is_empty(), "No stays");
        assert_eq!(kept_open.tick_wins, [win], "the save is tried again");

        n.event(win, Event::CloseRequest, &mut ctx);
        let ask = asks_to_close_unsaved(&n);
        assert!(n.event(ask, typed("y"), &mut ctx).quit);
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn the_box_that_says_a_note_was_not_saved_holds_back_no_close() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("Buy milk"), &mut ctx);
    if refuse_writes(dir.path()) {
        assert!(n.save_due(later()));
        let shown = n.notes[0].error.win().expect("the box");
        let kids = n.children();
        let child = kids.iter().find(|c| c.id == shown).expect("its window");
        assert!(
            !child.modal,
            "a modal box would keep the close from the note"
        );
        assert!(!n.event(win, Event::CloseRequest, &mut ctx).quit);
        asks_to_close_unsaved(&n);
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_close_whose_save_fails_past_the_wait_shows_the_notes_again_and_asks() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    n.event(win, typed("Buy milk"), &mut ctx);
    let go = stop_home(&n);
    assert!(!n.event(win, Event::CloseRequest, &mut ctx).quit);
    assert!(n.children().is_empty(), "the notes are hidden");
    if refuse_writes(dir.path()) {
        go.send(()).unwrap();
        let reply = wake_until(&mut n, "the question never came", |n, r| {
            assert!(!r.quit);
            !n.notes[0].asks.is_empty()
        });
        assert_eq!(reply.tick_wins, [win], "the save is tried again");
        let ask = asks_to_close_unsaved(&n);
        let go = stop_home(&n);
        assert!(!n.event(ask, typed("y"), &mut ctx).quit);
        assert!(n.children().is_empty(), "hidden until the last try ended");
        go.send(()).unwrap();
        wake_until(&mut n, "it never quit", |_, r| r.quit);
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_new_note_with_a_kept_notes_id_takes_a_fresh_one_and_leaves_the_kept_note_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = Notes::bare(Some(dir.path().to_path_buf()), false);
    let go = stop_home(&n);
    n.load();
    n.start(repriseapp::Waker::noop());
    let (win, id) = (n.notes[0].win, n.notes[0].id.clone());
    n.event(win, typed("new"), &mut ctx);
    n.save_all();
    // Kept from before the clock stepped back to the new note's millisecond.
    keep(dir.path(), &id, "kept");
    go.send(()).unwrap();
    wake_until(&mut n, "the kept note never landed", |n, _| {
        n.notes.len() == 2
    });
    let new = n.note(win).unwrap();
    assert_ne!(new.id, id, "the new note took a fresh id");
    assert!(
        n.notes
            .iter()
            .any(|k| k.id == id && k.edit.text() == "kept")
    );
    wake_until(&mut n, "the new note was never written", |_, _| {
        kept(dir.path()).len() == 2
    });
    let on_disk = kept(dir.path());
    let text_of = |id: &str| on_disk.iter().find(|s| s.id == id).map(|s| s.text.clone());
    assert_eq!(text_of(&id).as_deref(), Some("kept"));
    assert_eq!(text_of(&n.note(win).unwrap().id).as_deref(), Some("new"));
}

#[test]
fn a_new_note_with_an_unreadable_notes_id_leaves_that_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut n = Notes::bare(Some(dir.path().to_path_buf()), false);
    let go = stop_home(&n);
    n.load();
    n.start(repriseapp::Waker::noop());
    let (win, id) = (n.notes[0].win, n.notes[0].id.clone());
    n.event(win, typed("new"), &mut ctx);
    n.save_all();
    let file = dir.path().join(format!("{id}.txt"));
    let bytes = [0xFF, 0xFE, b'x'];
    std::fs::write(&file, bytes).unwrap();
    go.send(()).unwrap();
    wake_until(&mut n, "the new note was never written", |n, _| {
        kept(dir.path()).len() == 1 && !n.loading
    });
    assert_ne!(n.note(win).unwrap().id, id, "the new note took a fresh id");
    assert_eq!(kept(dir.path())[0].text, "new");
    assert_eq!(
        std::fs::read(&file).unwrap(),
        bytes,
        "the unreadable note is whole"
    );
}

#[test]
fn a_reader_hears_the_notes_text_field_by_name() {
    use reprisekit::access::accesskit::Role;
    let dir = tempfile::tempdir().unwrap();
    let ctx = test_ctx();
    let mut n = started(dir.path());
    let win = n.notes[0].win;
    let mut tree = Tree::window("", ctx.size);
    n.access(win, &mut tree, &ctx);
    let (_, edit) = (tree.nodes())
        .find(|(_, n)| n.role() == Role::MultilineTextInput)
        .expect("the note's text field");
    assert_eq!(edit.label(), Some("Note text"));
}
