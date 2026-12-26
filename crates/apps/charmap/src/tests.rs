use super::*;
use repriseapp::{MAIN, Mods};

fn test_ctx() -> Ctx {
    Ctx::new(
        reprisekit::theme::Theme::default(),
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::waker(),
    )
    .with_size(charmap::CLIENT)
}

fn window() -> CharMapWindow {
    let mut w = CharMapWindow::new(vec!["Sans".into()], 0);
    w.map = CharMap::new('!'..='~');
    charmap::follow(&mut w.form, &w.map);
    w
}

fn key(sym: u32, ctrl: bool) -> Event {
    let utf8 = char::from_u32(sym).filter(|c| c.is_ascii_graphic()).map(String::from);
    Event::Key(KeyInput {
        sym,
        edit: reprisekit::textedit::key_for(sym, ctrl, false, utf8.as_deref()),
        utf8,
        mods: Mods { ctrl, ..Default::default() },
    })
}

fn press(at: (i32, i32), time: u32) -> Event {
    Event::Pointer(PointerInput::Press {
        x: at.0,
        y: at.1,
        button: BTN_LEFT,
        time,
        mods: Mods::default(),
    })
}

#[test]
fn arrows_move_the_pick_and_enter_adds_it_to_copy() {
    let (mut w, mut ctx) = (window(), test_ctx());
    assert_eq!(w.map.picked(), Some('!'));
    w.event(MAIN, key(keysym::RIGHT, false), &mut ctx);
    w.event(MAIN, key(keysym::DOWN, false), &mut ctx);
    let want = char::from(b'!' + 1 + charmap::COLS as u8);
    assert_eq!(w.map.picked(), Some(want));
    w.event(MAIN, key(keysym::RETURN, false), &mut ctx);
    assert_eq!(w.form.edit_text(charmap::TO_COPY), want.to_string());
    let reply = w.event(MAIN, key(0x63, true), &mut ctx);
    assert_eq!(reply.copy, Some(want.to_string()), "Ctrl+C on the grid copies the pick");
}

#[test]
fn a_double_click_appends_and_copy_puts_the_field_on_the_clipboard() {
    let (mut w, mut ctx) = (window(), test_ctx());
    let lay = w.grid(&ctx).expect("the grid");
    let r = lay.cell_rect(&w.map, 2).expect("in view");
    let at = (r.x + 3, r.y + 3);
    w.event(MAIN, press(at, 1000), &mut ctx);
    assert_eq!(w.map.picked(), Some('#'));
    assert_eq!(w.form.edit_text(charmap::TO_COPY), "", "one click only picks");
    w.event(MAIN, press(at, 1100), &mut ctx);
    assert_eq!(w.form.edit_text(charmap::TO_COPY), "#");
    w.form_event(form::Event::Pressed(charmap::SELECT), &ctx);
    assert_eq!(w.form.edit_text(charmap::TO_COPY), "##");
    let reply = w.form_event(form::Event::Pressed(charmap::COPY), &ctx);
    assert_eq!(reply.copy.as_deref(), Some("##"));
}

#[test]
fn the_wheel_moves_the_rows_the_event_counts() {
    let (mut w, mut ctx) = (window(), test_ctx());
    w.map = CharMap::new('!'..='\u{4ff}');
    let lay = w.grid(&ctx).expect("the grid");
    let (x, y) = (lay.frame.x + 20, lay.frame.y + 20);
    let turn = Event::Pointer(PointerInput::Scroll { x, y, rows: 3 });
    w.event(MAIN, turn, &mut ctx);
    assert_eq!(w.map.top, 3);
}

#[test]
fn tab_leaves_the_grid_for_the_form_and_comes_back() {
    let (mut w, mut ctx) = (window(), test_ctx());
    assert!(w.grid_focus);
    w.event(MAIN, key(keysym::TAB, false), &mut ctx);
    assert!(!w.grid_focus && w.form.focus().is_some());
    for _ in 0..w.form.items.len() {
        if w.grid_focus {
            break;
        }
        w.event(MAIN, key(keysym::TAB, false), &mut ctx);
    }
    assert!(w.grid_focus);
}

#[test]
fn a_search_narrows_the_grid() {
    let (mut w, ctx) = (window(), test_ctx());
    if let Some(edit) = w.form.edit_mut(charmap::SEARCH) {
        edit.key(EditKey::Insert("digit".into()));
    }
    w.form_event(form::Event::Changed(charmap::SEARCH), &ctx);
    assert_eq!(w.map.shown, ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9']);
    assert_eq!(w.map.picked(), Some('0'));
}

#[test]
fn the_pick_stays_in_view_through_a_search_a_block_and_another_font() {
    let (mut w, ctx) = (window(), test_ctx());
    let far = CharMap::new('!'..='\u{4ff}');
    let (family, _) = reprisekit::text::family_with_most(&far.chars, "").expect("a font");
    w.fonts = vec![family];
    let search = |w: &mut CharMapWindow, query: &str| {
        w.form.edit_mut(charmap::SEARCH).unwrap().set_text(query);
        w.form_event(form::Event::Changed(charmap::SEARCH), &ctx);
    };
    for what in ["search", "block", "font"] {
        w.map = far.clone();
        w.map.selected = w.map.shown.iter().position(|&c| c == 'ž');
        match what {
            "search" => {
                search(&mut w, "caron");
                search(&mut w, "");
            }
            "block" => _ = w.form_event(form::Event::Changed(charmap::BLOCK), &ctx),
            _ => w.set_font(0, &ctx),
        }
        assert_eq!(w.map.picked(), Some('ž'), "{what}");
        let cell = w.grid(&ctx).unwrap().cell_rect(&w.map, w.map.selected.unwrap());
        assert!(cell.is_some(), "{what}");
    }
}

#[test]
fn a_window_held_shorter_than_asked_draws_its_bottom_row_inside() {
    let mut ctx = test_ctx().with_text_size(150);
    let asked = ctx.forms().text.size(charmap::CLIENT);
    ctx.size = (asked.0, asked.1 - 60);
    let mut w = window();
    w.event(MAIN, Event::Resized, &mut ctx);
    let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
    w.draw(MAIN, &mut c, &ctx);
    let copy = w.form.rect(charmap::COPY).unwrap();
    assert!(copy.bottom() <= ctx.size.1, "{copy:?} in {:?}", ctx.size);
    assert!(w.rows(&ctx) >= 4);
}

#[test]
fn a_window_held_shorter_than_asked_scrolls_the_pick_into_view() {
    let mut ctx = test_ctx().with_text_size(150);
    let asked = ctx.forms().text.size(charmap::CLIENT);
    ctx.size = asked;
    let mut w = window();
    w.map = CharMap::new('!'..='\u{2ff}');
    w.event(MAIN, Event::Resized, &mut ctx);
    let full = w.rows(&ctx);
    let row = full - 1;
    w.map.selected = Some(row * charmap::COLS);
    ctx.size = (asked.0, asked.1 - 60);
    w.event(MAIN, Event::Resized, &mut ctx);
    let rows = w.rows(&ctx);
    assert!(rows < full, "{rows} rows of {full}");
    assert!(
        (w.map.top..w.map.top + rows).contains(&row),
        "row {row} in view from row {} of {rows}",
        w.map.top
    );
}

#[test]
fn a_search_names_a_font_that_has_what_the_one_shown_lacks() {
    let (mut w, mut ctx) = (window(), test_ctx());
    let others = |w: &CharMapWindow| w.form.label(charmap::OTHERS).unwrap().to_string();
    let search = |w: &mut CharMapWindow, query: &str, ctx: &mut Ctx| {
        if let Some(edit) = w.form.edit_mut(charmap::SEARCH) {
            edit.key(EditKey::SelectAll);
            edit.key(EditKey::Insert(query.into()));
        }
        w.form_event(form::Event::Changed(charmap::SEARCH), ctx);
        assert_eq!(others(w), "", "nothing is said until the answer is in");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while w.elsewhere.is_some() {
            assert!(std::time::Instant::now() < until, "no answer");
            std::thread::sleep(std::time::Duration::from_millis(5));
            w.event(MAIN, Event::Wake, ctx);
        }
        others(w)
    };
    let said = search(&mut w, "arrow right", &mut ctx);
    assert!(w.map.shown.is_empty(), "ASCII has no arrow");
    assert!(said.contains(" more character"), "{said}");
    assert!(search(&mut w, "arrow left", &mut ctx).contains(" more character"));
    assert_eq!(search(&mut w, "", &mut ctx), "");
}

#[test]
fn a_held_scroll_arrow_goes_on_until_the_release() {
    let (mut w, mut ctx) = (window(), test_ctx());
    w.map = CharMap::new('!'..='\u{2000}');
    let sb = w.grid(&ctx).expect("the grid").bar;
    let (x, y) = (sb.x + 3, sb.bottom() - 3);
    assert!(w.event(MAIN, press((x, y), 0), &mut ctx).tick);
    assert_eq!(w.map.top, 1);
    assert!(w.event(MAIN, Event::Tick, &mut ctx).tick);
    std::thread::sleep(reprisekit::controls::scrollbar::REPEAT_AFTER);
    w.event(MAIN, Event::Pointer(PointerInput::Motion { x: x - 40, y }), &mut ctx);
    assert!(w.event(MAIN, Event::Tick, &mut ctx).tick);
    assert_eq!(w.map.top, 1, "off the arrow");
    w.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), &mut ctx);
    std::thread::sleep(reprisekit::controls::scrollbar::REPEAT_EVERY);
    w.event(MAIN, Event::Tick, &mut ctx);
    assert_eq!(w.map.top, 2);
    let mods = Mods::default();
    w.event(MAIN, Event::Pointer(PointerInput::Release { x, y, button: BTN_LEFT, mods }), &mut ctx);
    assert!(!w.event(MAIN, Event::Tick, &mut ctx).tick);
}

#[test]
fn a_reader_moves_the_keyboard_from_the_grid_to_a_button() {
    let (mut w, mut ctx) = (window(), test_ctx());
    w.event(MAIN, Event::Resized, &mut ctx);
    assert!(w.grid_focus);
    assert!(repriseapp::reader_focus_for_tests(&mut w, MAIN, "Select", &ctx));
}
