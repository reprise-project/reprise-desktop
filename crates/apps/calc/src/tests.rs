use super::*;
use repriseapp::{MAIN, Mods};

fn test_ctx() -> Ctx {
    Ctx::new(
        reprisekit::theme::Theme::default(),
        reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size((400, 300))
}

fn key(sym: u32, ch: Option<char>, ctrl: bool) -> Event {
    let utf8 = ch.map(String::from);
    Event::Key(KeyInput {
        sym,
        edit: reprisekit::textedit::key_for(sym, ctrl, false, utf8.as_deref()),
        utf8,
        mods: Mods {
            ctrl,
            ..Default::default()
        },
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
    assert!(reply.paste, "Ctrl+V asks for the clipboard");
    app.event(MAIN, Event::Pasted("2.5".into()), &mut ctx);
    assert_eq!(app.calc.display(), "2.5");
}

#[test]
fn a_middle_click_on_the_display_pastes_the_primary_selection() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    app.event(MAIN, Event::Resized, &mut ctx);
    app.form.origin = app.pad(&ctx).1;
    let middle = |r: Rect| {
        Event::Pointer(PointerInput::Press {
            x: r.x + r.width / 2,
            y: r.y + r.height / 2,
            button: BTN_MIDDLE,
            time: 0,
            mods: Mods::default(),
        })
    };
    let key = app.form.rect("7").expect("the 7 key");
    assert!(
        !app.event(MAIN, middle(key), &mut ctx).paste_primary,
        "a key takes no paste"
    );
    let display = app.form.rect(calculator::DISPLAY).expect("the display");
    assert!(app.event(MAIN, middle(display), &mut ctx).paste_primary);
    app.event(MAIN, Event::PastedPrimary("42".into()), &mut ctx);
    assert_eq!(app.calc.display(), "42");
}

#[test]
fn the_view_menu_switches_mode_and_history_and_resizes() {
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    app.event(MAIN, Event::Resized, &mut ctx);
    let standard = app.asked;
    let reply = app.command(title::VIEW, row::SCIENTIFIC);
    assert!(reply.redraw);
    let reply = app.event(MAIN, Event::Resized, &mut ctx);
    assert!(reply.size.is_some_and(|(w, _)| w > standard.0), "{reply:?}");
    assert!(app.form.item("sin").is_some(), "the Scientific keys show");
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
}

/// Held shorter than it asked at text 200, the window draws its pad at the largest text that
/// fits under the menu bar, centred across it, and keeps asking for its whole size.
#[test]
fn a_window_held_short_draws_every_key_inside_it() {
    use reprisekit::access::accesskit::Role;
    let (mut app, mut ctx) = (Calculator::new(), test_ctx());
    ctx.text_size = 200;
    ctx.theme = reprisekit::theme::Theme::default().with_text_size(200);
    let whole = app.size(&ctx);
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
    assert!(
        units.px(base) < 2 * base && units.px(base) > base,
        "{units:?}"
    );
    let w = units.size(calculator::client(Mode::Standard, false)).0;
    assert_eq!(app.form.origin.0, (whole.0 - w) / 2);
    app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(app.asked, whole, "the window still asks for its whole size");
}
