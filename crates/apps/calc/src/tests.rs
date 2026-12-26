use super::*;
use repriseapp::Mods;

fn test_ctx() -> Ctx {
    Ctx::new(
        reprisekit::theme::Theme::default(),
        reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::waker(),
    )
    .with_size((400, 300))
}

fn key(sym: u32, ch: Option<char>, ctrl: bool) -> Event {
    let utf8 = ch.map(String::from);
    Event::Key(KeyInput {
        sym,
        edit: reprisekit::textedit::key_for(sym, ctrl, false, utf8.as_deref()),
        utf8,
        mods: Mods { ctrl, ..Default::default() },
    })
}

fn typed(app: &mut Calculator, ctx: &mut Ctx, keys: &str) {
    for ch in keys.chars() {
        let sym = match ch {
            '\n' => keysym::RETURN,
            c => c as u32,
        };
        app.event(MAIN, key(sym, Some(ch).filter(|c| *c != '\n'), false), ctx);
    }
}

#[test]
fn typed_keys_work_the_sum_and_ctrl_c_copies_it() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    typed(&mut app, &mut ctx, "12*3\n");
    assert_eq!(app.calc.display(), "36");
    let reply = app.event(MAIN, key(0x63, Some('c'), true), &mut ctx);
    assert_eq!(reply.copy.as_deref(), Some("36"));
    let reply = app.event(MAIN, key(0x76, Some('v'), true), &mut ctx);
    assert!(reply.paste);
    app.event(MAIN, Event::Pasted("2.5".into()), &mut ctx);
    assert_eq!(app.calc.display(), "2.5");
}

#[test]
fn a_middle_click_on_the_display_pastes_the_primary_selection_and_opens_no_menu() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    app.event(MAIN, Event::Resized, &mut ctx);
    app.form.origin = app.pad(&ctx).1;
    let press = |r: Rect, button| {
        Event::Pointer(PointerInput::Press {
            x: r.x + r.width / 2,
            y: r.y + r.height / 2,
            button,
            time: 0,
            mods: Mods::default(),
        })
    };
    let middle = |r| press(r, BTN_MIDDLE);
    let key = app.form.rect("7").expect("the 7 key");
    assert!(!app.event(MAIN, middle(key), &mut ctx).paste_primary);
    let display = app.form.rect(calculator::DISPLAY).expect("the display");
    assert!(app.event(MAIN, middle(display), &mut ctx).paste_primary);
    app.event(MAIN, Event::PastedPrimary("42".into()), &mut ctx);
    assert_eq!(app.calc.display(), "42");

    let bar = app.bar_layout(&ctx).bar;
    let title = Rect::new(bar.x, bar.y, 20, bar.height);
    app.event(MAIN, press(title, repriseapp::BTN_RIGHT), &mut ctx);
    assert!(app.bar.open.is_none());
    app.event(MAIN, press(title, BTN_LEFT), &mut ctx);
    assert!(app.bar.open.is_some());
    assert!(!app.event(MAIN, middle(display), &mut ctx).paste_primary);
    assert!(app.bar.open.is_none());
}

#[test]
fn the_view_menu_switches_mode_and_history_and_resizes() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    app.event(MAIN, Event::Resized, &mut ctx);
    let standard = app.initial_size(&ctx);
    let reply = app.command(title::VIEW, row::SCIENTIFIC);
    assert!(reply.redraw);
    assert!(app.initial_size(&ctx).0 > standard.0);
    assert!(app.form.item("sin").is_some());
    typed(&mut app, &mut ctx, "2+3*4\n");
    assert_eq!(app.calc.display(), "14");
    app.event(MAIN, key(0x68, Some('h'), true), &mut ctx);
    assert!(app.history && app.form.item(calculator::HISTORY_LIST).is_some());
    let MenuItem::Entry { checked, .. } = &app.bar.menus[title::VIEW][row::SCIENTIFIC] else {
        unreachable!()
    };
    assert!(checked);
}

#[test]
fn a_pad_button_presses_its_input() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    app.event(MAIN, Event::Resized, &mut ctx);
    for id in ["7", "mul", "6", "eq"] {
        app.press(id);
    }
    assert_eq!(app.calc.display(), "42");
    app.press("ms");
    assert_eq!(app.calc.memory, Some(42.0));
    app.press("c");
    assert!(app.press("c").redraw, "a key that changes nothing comes up too");
}

#[test]
fn a_window_held_short_draws_every_key_inside_it() {
    use reprisekit::access::accesskit::Role;
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    ctx.text_size = 200;
    ctx.theme = reprisekit::theme::Theme::default().with_text_size(200);
    let whole = app.initial_size(&ctx);
    let lowest_key = |app: &mut Calculator, ctx: &Ctx| {
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        app.draw(MAIN, &mut c, ctx);
        let mut tree = Tree::window("", ctx.size);
        app.access(MAIN, &mut tree, ctx);
        (tree.nodes())
            .filter(|(_, n)| n.role() == Role::Button)
            .filter_map(|(_, n)| n.bounds())
            .map(|b| b.y1 as i32)
            .max()
            .expect("keys")
    };
    ctx.size = whole;
    assert!(lowest_key(&mut app, &ctx) <= whole.1);
    assert_eq!(app.form.units(), ctx.forms().text, "room for the whole pad");
    assert_eq!(app.form.origin.0, 0);

    ctx.size = (whole.0, whole.1 * 4 / 5);
    assert!(lowest_key(&mut app, &ctx) <= ctx.size.1);
    let (units, base) = (app.form.units(), ctx.base_px());
    assert!(units.px(base) < 2 * base && units.px(base) > base, "{units:?}");
    let w = units.size(calculator::client(Mode::Standard, false)).0;
    assert_eq!(app.form.origin.0, (whole.0 - w) / 2);
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.initial_size(&ctx), whole);
}

#[test]
fn help_about_opens_the_about_box_and_esc_closes_it() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    let help = &app.bar.titles[title::HELP];
    assert_eq!(help.label, "Help");
    let row = &app.bar.menus[title::HELP].items()[row::ABOUT];
    assert!(
        matches!(row, MenuItem::Entry { label, enabled: true, .. } if label == "About Calculator")
    );
    let alt_h =
        Event::Key(KeyInput { sym: 0x68, edit: None, utf8: Some("h".into()), mods: Mods::ALT });
    app.event(MAIN, alt_h, &mut ctx);
    app.event(MAIN, key(0x61, Some('a'), false), &mut ctx);
    let kids = app.children(&ctx);
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].id, repriseapp::about::ABOUT);
    assert_eq!(kids[0].title, "About Calculator");
    let reply = app.event(kids[0].id, key(keysym::ESCAPE, None, false), &mut ctx);
    assert!(reply.redraw_all);
    assert!(app.children(&ctx).is_empty());
}

#[test]
fn the_view_and_the_history_pane_come_back_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reprise").join("calc.toml");
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    app.restore(path.clone());
    assert_eq!((app.calc.mode, app.history), (Mode::Standard, false), "no file yet");
    app.command(title::VIEW, row::SCIENTIFIC);
    app.event(MAIN, key(0x68, Some('h'), true), &mut ctx);
    let mut next = Calculator::new();
    next.restore(path.clone());
    assert_eq!((next.calc.mode, next.history), (Mode::Scientific, true));
    let MenuItem::Entry { checked, .. } = &next.bar.menus[title::VIEW][row::HISTORY] else {
        panic!("History is an entry");
    };
    assert!(*checked);
    next.command(title::VIEW, row::STANDARD);
    let mut third = Calculator::new();
    third.restore(path);
    assert_eq!((third.calc.mode, third.history), (Mode::Standard, true));
}

#[test]
fn a_reader_moves_the_keyboard_to_a_key() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    app.event(MAIN, Event::Resized, &mut ctx);
    assert!(repriseapp::reader_focus_for_tests(&mut app, MAIN, "7", &ctx));
}
