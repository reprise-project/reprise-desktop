use super::*;
use reprisekit::controls::dlgtemplate::BUTTON_IDS;
use reprisekit::controls::form::{Event, Hit, Light, Part};
use reprisekit::controls::pathcomplete::Entry;
use reprisekit::textedit::TextEdit;

/// `d` fitted to the default look as a host shows it, and its layout.
fn shown(mut d: Dialog) -> (Dialog, Laid) {
    let l = laid(&Theme::default(), &text(), &mut d);
    (d, l)
}

fn text() -> TextRenderer {
    TextRenderer::load(&FontConfig::default())
}

fn px() -> u32 {
    Theme::default().fonts.size_px
}

/// Run over `history`, fitted.
fn run(history: &[String]) -> Dialog {
    shown(Dialog::run(history)).0
}

/// The id of the control with the keyboard.
fn focused(d: &Dialog) -> Option<&'static str> {
    let form = &d.form()?.form;
    form.focus().map(|i| form.items[i].id)
}

/// The field's line.
fn edit(d: &Dialog) -> TextEdit {
    field_combo(d)
        .and_then(|c| c.edit.clone())
        .expect("a field")
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

/// What `l` has at (`x`, `y`).
fn at(d: &Dialog, l: &Laid, (x, y): (i32, i32)) -> Option<DialogHit> {
    l.hit(d, x, y, &text(), px())
}

/// A left press at (`x`, `y`).
fn click_at(d: &mut Dialog, l: &Laid, p: (i32, i32)) -> Outcome {
    let hit = at(d, l, p);
    d.click(hit, false)
}

/// Button `i` pressed from the keyboard or the pointer: what it answers.
fn press(d: &mut Dialog, i: usize) -> Outcome {
    let f = d.form_mut().expect("a form");
    f.event(Event::Pressed(BUTTON_IDS[i]))
}

/// The field's index on the form.
fn field_item(d: &Dialog) -> usize {
    let form = &d.form().expect("a form").form;
    form.items
        .iter()
        .position(|it| it.id == form::FIELD)
        .expect("a field")
}

fn draw(theme: &Theme, text: &TextRenderer, l: &Laid, d: &Dialog, active: bool) -> Canvas {
    draw_at(
        theme,
        text,
        l,
        None,
        None,
        d,
        Lit::default(),
        Cues::ALL,
        active,
        None,
        None,
    )
}

/// The completion's listing of the folder `d` asked for: `names`, folders when `dir`.
fn list(d: &mut Dialog, names: &[(&str, bool)]) {
    let (pc, e) = d
        .form_mut()
        .unwrap()
        .form
        .completion_mut()
        .expect("a completion");
    let want = pc.take_want().expect("Run lists the typed folder");
    let entries = (names.iter())
        .map(|&(n, dir)| Entry {
            name: n.into(),
            dir,
        })
        .collect();
    pc.set_listing(e, &want, entries);
}

fn typed(d: &mut Dialog, s: &str) {
    for ch in s.chars() {
        d.key(Key::Edit(EditKey::Insert(ch.to_string())));
    }
}

fn completion_rows(d: &mut Dialog) -> Vec<String> {
    let (pc, _) = d.form_mut().unwrap().form.completion_mut().unwrap();
    pc.rows().to_vec()
}

#[test]
fn run_opens_by_the_start_button() {
    use reprisekit::taskbar::Edge;
    let area = Rect::new(0, 0, 1920, 1050);
    assert_eq!(by_start(area, Edge::Bottom, (347, 179)), (0, 1050 - 179));
    let area = Rect::new(0, 30, 1920, 1050);
    assert_eq!(by_start(area, Edge::Top, (347, 179)), (0, 30));
    let area = Rect::new(60, 0, 1860, 1080);
    assert_eq!(
        by_start(area, Edge::Left, (347, 179)),
        (60, 0),
        "Start tops a left bar"
    );
    let area = Rect::new(0, 0, 1860, 1080);
    assert_eq!(by_start(area, Edge::Right, (347, 179)), (1860 - 347, 0));
}

#[test]
fn run_beside_a_right_bar_stays_on_a_narrow_output() {
    use reprisekit::taskbar::Edge;
    let area = Rect::new(1920, 0, 260, 1080);
    assert_eq!(by_start(area, Edge::Right, (347, 179)), (1920, 0));
}

#[test]
fn run_s_error_box_centres_on_run_and_stays_on_screen() {
    let area = Rect::new(0, 0, 1920, 1050);
    let run = Rect::new(0, 1050 - 179, 347, 179);
    assert_eq!(over_owner(run, area, (300, 120)), (23, 1050 - 179 + 29));
    assert_eq!(
        over_owner(run, area, (420, 260)),
        (0, 1050 - 260),
        "a box wider and taller than Run keeps to the corner"
    );
}

/// A command longer than the box scrolls with the caret; the draw keeps the combo's `first` in
/// step.
#[test]
fn a_long_run_command_scrolls_instead_of_overflowing_the_field() {
    let theme = Theme::default();
    let text = tahoma();
    let px = theme.fonts.size_px;
    let mut d = run(&[]);
    let long = "/usr/local/bin/some-very-long-command --with --plenty --of --flags";
    d.key(Key::Edit(EditKey::Insert(long.into())));
    let l = laid(&theme, &text, &mut d);
    let _ = draw(&theme, &text, &l, &d, true);
    let from = field_combo(&d).unwrap().first.get();
    assert!(from > 0, "the value scrolled to follow the caret");
    let (field, drop) = (l.field.unwrap(), l.drop.unwrap());
    let inner = Rect::new(
        field.x + combo::EDIT_TEXT_X,
        field.y,
        drop.x - 2 - (field.x + combo::EDIT_TEXT_X),
        field.height,
    );
    let e = edit(&d);
    assert!(text.measure(&e.text()[from..], false, px) <= inner.width);
    assert!(text.measure(&e.text()[from..e.caret()], false, px) <= inner.width);

    d.key(Key::Edit(EditKey::Home { select: false }));
    let _ = draw(&theme, &text, &l, &d, true);
    assert_eq!(
        field_combo(&d).unwrap().first.get(),
        0,
        "the caret at the start shows the start of the command"
    );
}

#[test]
fn run_highlights_its_command_from_5_px_in_and_a_row_past_its_descender() {
    let theme = Theme::default();
    let text = tahoma();
    let mut d = Dialog::run(&history());
    let l = laid(&theme, &text, &mut d);
    let c = draw(&theme, &text, &l, &d, true);
    let f = l.field.unwrap();
    let hl = theme.colors.hilight.argb();
    let row = f.y + 3;
    let first = (f.x..f.right()).find(|&x| c.get(x, row) == hl);
    // The text starts 6 px in; notepad's n inks its pen's column, so the highlight holds a pixel
    // left of it.
    assert_eq!(first, Some(f.x + 5), "the highlight's first column");
    let rows: Vec<i32> = (f.y..f.bottom())
        .filter(|&y| (f.x..f.right()).any(|x| c.get(x, y) == hl))
        .collect();
    // The line's 13 rows, and one under the p's descender, which inks the last of them.
    assert_eq!(rows, (f.y + 3..f.y + 17).collect::<Vec<_>>(), "14 rows");
    let px = theme.fonts.size_px;
    let hit = l.hit(&d, f.x + 10, f.y + 5, &text, px);
    let four_in = field_combo(&d).unwrap().edit_index(&text, px, 4);
    assert!(
        matches!(hit, Some(DialogHit::Control(h)) if h.part == Part::Edit(four_in)),
        "a press 10 px into the field is 4 px into the text: {hit:?}"
    );
}

#[test]
fn run_dialog_edits_and_runs_the_field() {
    let mut d = run(&[]);
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert("b".into()))),
        Outcome::Redraw
    );
    assert_eq!(press(&mut d, 2), Outcome::BrowseRun);
    assert_eq!(d.set_field("'/usr/bin/foot'"), Outcome::Redraw);
    assert_eq!(d.key(Key::Enter), Outcome::Run("'/usr/bin/foot'".into()));
    let mut d = run(&[]);
    assert_eq!(
        d.key(Key::Enter),
        Outcome::Nothing,
        "empty field stays open"
    );
    typed(&mut d, "xterm");
    assert_eq!(d.key(Key::Backspace), Outcome::Redraw);
    assert_eq!(d.key(Key::Backspace), Outcome::Redraw);
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert("rm ".into()))),
        Outcome::Redraw
    );
    assert_eq!(d.key(Key::Enter), Outcome::Run("xterm".into()));
    assert_eq!(press(&mut d, 1), Outcome::Close);
    assert_eq!(d.key(Key::Escape), Outcome::Close);
}

#[test]
fn the_wheel_scrolls_run_s_open_list_wherever_the_pointer_is() {
    let (mut d, _) = shown(run_squeezed());
    assert_eq!(d.wheel(None, 3), Outcome::Nothing, "the list is closed");
    d.key(Key::Drop);
    let top = |d: &Dialog| field_combo(d).unwrap().top;
    assert_eq!(d.wheel(None, 3), Outcome::Redraw);
    assert_eq!(top(&d), 2, "five commands, three rows: the last two");
    assert_eq!(d.wheel(None, 3), Outcome::Nothing, "at the bottom");
    assert_eq!(d.wheel(None, -3), Outcome::Redraw);
    assert_eq!(top(&d), 0);
    assert_eq!(edit(&d).text(), "notepad");
}

#[test]
fn a_readers_focus_on_a_button_moves_the_keyboard_without_pressing_it() {
    let text = text();
    let px = px();
    let (mut run, l) = shown(Dialog::run(&history()));
    let (x, y) = mid(l.buttons[1]);
    assert_eq!(run.focus_at(&l, x, y, &text, px), Outcome::Redraw);
    assert_eq!(focused(&run), Some("btn1"), "Cancel wears the focus");
    assert_eq!(run.focus_at(&l, x, y, &text, px), Outcome::Nothing);
    assert_eq!(run.key(Key::Tab { back: false }), Outcome::Redraw);
    assert_eq!(focused(&run), Some("btn2"), "Tab goes on from Cancel");

    let (mut ask, l) = shown(yes_no("a.txt"));
    let (x, y) = mid(l.buttons[1]);
    assert_eq!(ask.focus_at(&l, x, y, &text, px), Outcome::Redraw);
    assert_eq!(focused(&ask), Some("btn1"));
}

#[test]
fn run_s_tab_walks_the_field_and_its_buttons() {
    let mut d = run(&history());
    let tab = |d: &mut Dialog, back| d.key(Key::Tab { back });
    assert_eq!(focused(&d), Some(form::FIELD), "Run opens on the field");
    assert_eq!(tab(&mut d, false), Outcome::Redraw);
    assert_eq!(focused(&d), Some("btn0"), "Tab moves to OK");
    tab(&mut d, false);
    assert_eq!(focused(&d), Some("btn1"), "then Cancel");
    tab(&mut d, false);
    assert_eq!(focused(&d), Some("btn2"), "then Browse...");
    tab(&mut d, false);
    assert_eq!(focused(&d), Some(form::FIELD), "and round to the field");
    assert_eq!(tab(&mut d, true), Outcome::Redraw);
    assert_eq!(
        focused(&d),
        Some("btn2"),
        "Shift+Tab from the field is Browse..."
    );
    tab(&mut d, true);
    assert_eq!(focused(&d), Some("btn1"), "then Cancel");
    let before = edit(&d);
    assert_eq!(d.key(Key::Space), Outcome::Close, "Space presses Cancel");
    assert_eq!(edit(&d), before, "the space stayed out of the field");
    assert_eq!(d.key(Key::Enter), Outcome::Close, "Enter presses Cancel");
    tab(&mut d, false);
    d.key(Key::Down);
    assert_eq!(
        edit(&d),
        before,
        "Down on a button leaves the history alone"
    );
    assert_eq!(
        d.key(Key::Enter),
        Outcome::BrowseRun,
        "Enter presses Browse..."
    );
    assert_eq!(focused(&d), Some(form::FIELD));
    d.key(Key::Edit(EditKey::End { select: false }));
    d.key(Key::Edit(EditKey::Insert(" x".into())));
    assert_eq!(d.key(Key::Enter), Outcome::Run("notepad x".into()));
}

#[test]
fn run_s_arrows_walk_its_buttons_and_stop_at_the_ends() {
    let mut d = run(&history());
    let left = || {
        Key::Edit(EditKey::Left {
            select: false,
            word: false,
        })
    };
    let right = || {
        Key::Edit(EditKey::Right {
            select: false,
            word: false,
        })
    };
    let before = edit(&d);
    assert_eq!(d.key(Key::Down), Outcome::Redraw);
    assert_ne!(edit(&d), before, "Down on the field steps the history");
    assert_eq!(focused(&d), Some(form::FIELD), "the field keeps the focus");
    let before = edit(&d);
    d.key(left());
    assert_ne!(edit(&d), before, "Left on the field moves the caret");
    assert_eq!(focused(&d), Some(form::FIELD), "the field keeps the focus");
    d.key(Key::Tab { back: false });
    assert_eq!(focused(&d), Some("btn0"), "Tab moves to OK");
    let field = edit(&d);
    assert_eq!(d.key(right()), Outcome::Redraw);
    assert_eq!(focused(&d), Some("btn1"), "Right moves to Cancel");
    assert_eq!(d.key(Key::Down), Outcome::Redraw);
    assert_eq!(focused(&d), Some("btn2"), "Down moves to Browse...");
    d.key(Key::Down);
    assert_eq!(focused(&d), Some("btn2"), "Down stops at Browse...");
    d.key(right());
    assert_eq!(focused(&d), Some("btn2"), "Right stops at Browse...");
    d.key(Key::Up);
    assert_eq!(focused(&d), Some("btn1"), "Up moves to Cancel");
    d.key(left());
    assert_eq!(focused(&d), Some("btn0"), "Left moves to OK");
    d.key(Key::Up);
    d.key(left());
    assert_eq!(focused(&d), Some("btn0"), "Up and Left stop at OK");
    assert_eq!(edit(&d), field, "the field is unchanged");
}

#[test]
fn run_s_field_has_the_focus_after_browse_returns() {
    let mut d = run(&[]);
    d.key(Key::Edit(EditKey::Insert("b".into())));
    for _ in 0..3 {
        d.key(Key::Tab { back: false });
    }
    assert_eq!(focused(&d), Some("btn2"), "Browse... has the focus");
    assert_eq!(d.key(Key::Enter), Outcome::BrowseRun);
    assert_eq!(
        focused(&d),
        Some(form::FIELD),
        "the field has the focus once the picker is cancelled"
    );
    assert_eq!(d.key(Key::Enter), Outcome::Run("b".into()), "Enter is OK");
    let mut d = run(&[]);
    d.key(Key::Tab { back: true });
    assert_eq!(d.key(Key::Space), Outcome::BrowseRun);
    d.set_field("'/usr/bin/foot'");
    assert_eq!(
        focused(&d),
        Some(form::FIELD),
        "the field has the focus once the pick lands"
    );
    assert_eq!(
        d.key(Key::Enter),
        Outcome::Run("'/usr/bin/foot'".into()),
        "Enter runs the picked path"
    );
    let mut d = run(&[]);
    assert_eq!(
        d.key(Key::Access('b')),
        Outcome::BrowseRun,
        "Alt+B presses Browse..."
    );
    d.key(Key::Tab { back: false });
    assert_eq!(focused(&d), Some("btn0"));
    d.key(Key::Access('o'));
    assert_eq!(
        focused(&d),
        Some(form::FIELD),
        "the label's access key puts the focus back on the field"
    );
}

#[test]
fn run_s_focused_button_wears_the_ring_and_the_field_hides_its_caret() {
    let theme = Theme::default();
    let text = text();
    let mut d = run(&[]);
    d.key(Key::Edit(EditKey::Insert("ab".into())));
    d.key(Key::Tab { back: false });
    d.key(Key::Tab { back: false });
    assert_eq!(focused(&d), Some("btn1"), "Cancel has the focus");
    let l = laid(&theme, &text, &mut d);
    let c = draw(&theme, &text, &l, &d, true);
    let cs = &theme.colors;
    let mid = |r: Rect| (r.x, r.y + r.height / 2);
    let (ok, cancel) = (l.buttons[0], l.buttons[1]);
    assert_eq!(
        c.get(mid(cancel).0, mid(cancel).1),
        cs.button_text.argb(),
        "Cancel's left edge is the black ring"
    );
    assert_eq!(
        c.get(mid(ok).0, mid(ok).1),
        cs.button_hilight.argb(),
        "OK's left edge is the plain white edge"
    );
    let dots = cancel.inset(4);
    assert!(
        (dots.x..dots.right()).any(|x| c.get(x, dots.y) == cs.button_text.argb()),
        "Cancel wears the focus dots"
    );
    let f = l.field.unwrap();
    let inner = f.inset(3);
    let caret_x = f.x + combo::EDIT_TEXT_X + text.measure("ab", false, theme.fonts.size_px);
    assert_eq!(
        c.get(caret_x, inner.y + inner.height / 2),
        cs.window.argb(),
        "the field shows no caret"
    );
}

#[test]
fn run_focuses_its_labelled_field_and_names_its_buttons() {
    use reprisekit::access::accesskit::Role;
    let (t, focus) = tree_of(&Dialog::run(&history()));
    assert_eq!(t.get(focus).unwrap().role(), Role::TextInput);
    let combo = t.nodes().find(|(_, n)| n.role() == Role::EditableComboBox);
    let (_, combo) = combo.expect("the field is an editable combo");
    let label = t.get(combo.labelled_by()[0]).unwrap();
    assert_eq!(label.value(), Some("Open:"), "the field is labelled");
    for name in ["OK", "Cancel", "Browse..."] {
        assert!(
            t.nodes().any(|(_, n)| n.label() == Some(name)),
            "{name} is a button"
        );
    }
}

#[test]
fn run_s_drop_button_draws_held_until_the_release() {
    let (mut d, l) = shown(Dialog::run(&["a".into()]));
    let drop = mid(l.drop.unwrap());
    let i = field_item(&d);
    let lit = |d: &Dialog| d.form().unwrap().form.lit(i, Light::Drop);
    assert_eq!(click_at(&mut d, &l, drop), Outcome::Redraw);
    assert_eq!(lit(&d), Interaction::Pressed);
    assert!(field_combo(&d).unwrap().open.is_some(), "the list opens");
    d.hover(None, (0, 0), true);
    d.release(None);
    assert_eq!(lit(&d), Interaction::Idle, "let go off it");
}

#[test]
fn default_button_has_a_black_ring_and_field_shows_a_caret() {
    let theme = Theme::default();
    let text = text();
    let mut d = run(&[]);
    d.key(Key::Edit(EditKey::Insert("ab".into())));
    let l = laid(&theme, &text, &mut d);
    let c = draw(&theme, &text, &l, &d, true);
    let black = theme.colors.button_text.argb();
    let ok = l.buttons[0];
    assert_eq!(c.get(ok.x, ok.y + ok.height / 2), black);
    assert_eq!(
        c.get(ok.x + 1, ok.y + ok.height / 2),
        theme.colors.button_hilight.argb()
    );
    let cancel = l.buttons[1];
    assert_eq!(
        c.get(cancel.x, cancel.y + cancel.height / 2),
        theme.colors.button_hilight.argb()
    );
    let f = l.field.unwrap();
    let inner = f.inset(3);
    let caret_x = f.x + combo::EDIT_TEXT_X + text.measure("ab", false, theme.fonts.size_px);
    assert_eq!(
        c.get(caret_x, inner.y + inner.height / 2),
        theme.colors.button_text.argb()
    );
    assert_eq!(
        c.get(l.drop.unwrap().x - 3, inner.y + 2),
        theme.colors.window.argb()
    );
    d.form_mut().unwrap().form.caret = false;
    let off = draw(&theme, &text, &l, &d, true);
    assert_eq!(
        off.get(caret_x, inner.y + inner.height / 2),
        theme.colors.window.argb(),
        "the blink's other half hides the caret"
    );
}

#[test]
fn the_run_field_hides_its_selection_while_run_lacks_the_keyboard() {
    let theme = Theme::default();
    let text = tahoma();
    let mut d = Dialog::run(&[]);
    let l = laid(&theme, &text, &mut d);
    d.key(Key::Edit(EditKey::Insert("abc".into())));
    d.key(Key::Edit(EditKey::Home { select: true }));
    let field = l.field.unwrap();
    let hl = theme.colors.hilight.argb();
    let lit = |c: &Canvas| {
        (field.y..field.bottom()).any(|y| (field.x..field.right()).any(|x| c.get(x, y) == hl))
    };
    assert!(
        lit(&draw(&theme, &text, &l, &d, true)),
        "with the keyboard the selection shows"
    );
    assert!(
        !lit(&draw(&theme, &text, &l, &d, false)),
        "without it the selection hides"
    );
}

/// The open drop list's bottom frame pixel sits under the third row:
/// it is no row, rather than the hidden fourth one.
#[test]
fn the_run_lists_bottom_frame_row_hits_no_row() {
    let (mut d, l) = shown(run_squeezed());
    d.key(Key::Drop);
    let list = draw_drop(&Theme::default(), &text(), &d).unwrap().1;
    let row = |h: Option<DialogHit>| match h {
        Some(DialogHit::Control(h)) => match h.part {
            Part::Combo(combo::Hit::Row(r)) => Some(r),
            _ => None,
        },
        _ => None,
    };
    assert_eq!(row(at(&d, &l, (list.x + 5, list.bottom() - 2))), Some(2));
    assert_eq!(row(at(&d, &l, (list.x + 5, list.bottom() - 1))), None);
}

#[test]
fn run_opens_on_the_last_command_selected_and_typing_replaces_it() {
    let mut d = run(&history());
    assert_eq!(edit(&d).text(), "notepad");
    assert!(edit(&d).all_selected());
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert("x".into()))),
        Outcome::Redraw
    );
    assert_eq!((edit(&d).text(), edit(&d).has_selection()), ("x", false));
    let mut d = run(&history());
    assert_eq!(d.key(Key::Backspace), Outcome::Redraw);
    assert_eq!(edit(&d).text(), "");
    let mut d = run(&history());
    assert_eq!(d.key(Key::Enter), Outcome::Run("notepad".into()));
}

#[test]
fn up_and_down_walk_the_history_and_f4_opens_the_list() {
    let (mut d, _) = shown(run_squeezed());
    let value = |d: &Dialog| edit(d).text().to_string();
    d.key(Key::Up);
    assert_eq!(value(&d), "notepad", "newest already");
    d.key(Key::Down);
    assert_eq!(value(&d), "mspaint");
    d.key(Key::Up);
    assert_eq!(value(&d), "notepad");
    d.key(Key::Edit(EditKey::Insert("z".into())));
    d.key(Key::Down);
    assert_eq!(value(&d), "notepad");
    assert_eq!(d.key(Key::Drop), Outcome::Redraw);
    let open = |d: &Dialog| {
        let c = field_combo(d).unwrap();
        (c.open, c.top)
    };
    assert_eq!(open(&d), (Some(0), 0));
    for _ in 0..3 {
        d.key(Key::Down);
    }
    assert_eq!(open(&d), (Some(3), 1));
    assert_eq!(value(&d), "cmd");
    assert_eq!(d.key(Key::Enter), Outcome::Redraw);
    assert_eq!(open(&d).0, None);
    assert!(edit(&d).all_selected());
    d.key(Key::Drop);
    assert_eq!(d.key(Key::Escape), Outcome::Redraw);
    d.key(Key::Drop);
    assert_eq!(d.key(Key::Tab { back: false }), Outcome::Redraw);
    assert_eq!(open(&d).0, None, "Tab closes the list");
    let mut plain = run(&[]);
    plain.key(Key::Drop);
    plain.key(Key::Down);
    assert_eq!(
        field_combo(&plain).unwrap().open,
        None,
        "no history, no list"
    );
    assert_eq!(plain.key(Key::Escape), Outcome::Close);
}

#[test]
fn remember_moves_a_repeat_to_the_front_and_caps_the_list() {
    let mut h = history();
    remember(&mut h, "calc");
    assert_eq!(h[..3], ["calc", "notepad", "mspaint"]);
    assert_eq!(h.len(), 5);
    for i in 0..40 {
        remember(&mut h, &format!("cmd{i}"));
    }
    assert_eq!(h.len(), HISTORY_MAX);
    assert_eq!(h[0], "cmd39");
}

#[test]
fn remember_keeps_an_address_without_its_password() {
    let mut h = Vec::new();
    remember(&mut h, "smb://bob:one@nas/a");
    remember(&mut h, "smb://bob:two@nas/a");
    assert_eq!(h, ["smb://bob@nas/a"], "one row for one address");
}

#[test]
fn text_dropped_on_runs_field_lands_at_the_drop_caret_and_takes_the_keyboard() {
    let text = text();
    let px = px();
    let (mut d, l) = shown(Dialog::run(&[]));
    d.set_field("foot");
    d.key(Key::Tab { back: false });
    let field = l.field.unwrap();
    let ok = l.buttons[0];
    assert!(
        !d.drag_over(ok.x + 5, ok.y + 5, &text, px),
        "a button takes no drop"
    );
    let x = field.x + combo::EDIT_TEXT_X + text.measure("fo", false, px);
    assert!(d.drag_over(x, field.y + 5, &text, px));
    assert_eq!(
        d.drop_text(&crate::textedit::DropLine::Text("X".into()), &text, px),
        Outcome::Redraw
    );
    assert_eq!(edit(&d).text(), "foXot");
    assert_eq!(edit(&d).selected_text(), "X");
    assert_eq!(focused(&d), Some(form::FIELD), "the field has the keyboard");
    assert_eq!(
        d.drop_text(&crate::textedit::DropLine::Text("Y".into()), &text, px),
        Outcome::Nothing,
        "the drop ended the drag"
    );
}

#[test]
fn combo_layout_and_clicks() {
    let theme = Theme::default();
    let (mut d, l) = shown(run_squeezed());
    let field = l.field.unwrap();
    assert_eq!(field.height, 21);
    let drop = l.drop.unwrap();
    assert_eq!(drop, Rect::new(field.right() - 18, field.y + 2, 16, 17));
    assert_eq!(
        at(&d, &l, (l.buttons[0].x + 5, l.buttons[0].y + 5)),
        Some(DialogHit::Control(Hit {
            item: field_item(&d) + 1,
            part: Part::Body,
            x: l.buttons[0].x + 5,
        })),
        "OK follows the field"
    );
    assert_eq!(click_at(&mut d, &l, mid(drop)), Outcome::Redraw);
    d.release(None);
    let (_, list) = draw_drop(&theme, &text(), &d).expect("the list opens");
    assert_eq!(list, Rect::new(field.x, field.bottom(), field.width, 41));
    assert_eq!(
        at(&d, &l, (list.x + 5, list.y + 1 + 13 + 6)).map(|h| match h {
            DialogHit::Control(h) => h.part,
            _ => Part::Body,
        }),
        Some(Part::Combo(combo::Hit::Row(1)))
    );
    let sb = Rect::new(list.right() - 17, list.y + 1, 16, 39);
    click_at(&mut d, &l, (sb.x + 8, sb.bottom() - 3));
    d.release(None);
    assert_eq!(
        field_combo(&d).unwrap().top,
        1,
        "the down arrow scrolls a row"
    );
    click_at(&mut d, &l, (list.x + 5, list.y + 1 + 13 + 6));
    assert_eq!(
        (
            edit(&d).text(),
            field_combo(&d).unwrap().open,
            edit(&d).all_selected()
        ),
        ("calc", None, true)
    );
    click_at(&mut d, &l, mid(drop));
    d.release(None);
    assert_eq!(click_at(&mut d, &l, (2, l.size.1 - 4)), Outcome::Redraw);
    assert_eq!(field_combo(&d).unwrap().open, None, "a press off closes it");

    let end = (field.x + field.width - 30, field.y + 5);
    assert_eq!(click_at(&mut d, &l, end), Outcome::Redraw);
    assert!(!edit(&d).has_selection());
    assert_eq!(edit(&d).caret(), edit(&d).text().len());
    let hit = at(&d, &l, (field.x + 3, field.y + 5));
    assert_eq!(d.click(hit, true), Outcome::Redraw, "Shift extends");
    assert_eq!(edit(&d).selected_text(), edit(&d).text());
    assert_eq!(d.double_click(at(&d, &l, end)), Outcome::Redraw);
    assert_eq!(edit(&d).selected_text(), edit(&d).text());
    d.key(Key::Edit(EditKey::Paste));
    assert_eq!(d.paste("ls -l\nrm"), Outcome::Redraw);
    assert_eq!(edit(&d).text(), "ls -l");
}

#[test]
fn combo_draws_help_button_selection_and_list() {
    let theme = Theme::default();
    let text = tahoma();
    let cs = &theme.colors;
    let mut d = run_squeezed();
    let l = laid(&theme, &text, &mut d);
    let c = draw(&theme, &text, &l, &d, true);
    let help = l.help.unwrap();
    assert_eq!(help.right(), l.close.unwrap().x - 2);
    assert_eq!(c.get(help.x + 7, help.y + 2), cs.button_text.argb());
    assert_eq!(c.get(help.x + 7, help.y + 8), cs.button_face.argb());
    let f = l.field.unwrap();
    assert_eq!(c.get(f.x, f.y + 10), cs.button_shadow.argb());
    assert_eq!(c.get(f.x + 1, f.y + 10), cs.button_dk_shadow.argb());
    assert_eq!(c.get(f.x + 4, f.y + 4), cs.window.argb());
    assert_eq!(c.get(f.x + 5, f.y + 4), cs.hilight.argb());
    let dr = l.drop.unwrap();
    assert_eq!(c.get(dr.x + 8, dr.y + 7), cs.button_text.argb());
    assert_eq!(c.get(dr.x + 4, dr.y + 7), cs.button_face.argb());
    assert!(
        draw_drop(&theme, &text, &d).is_none(),
        "no list while closed"
    );
    d.key(Key::Drop);
    let c = draw(&theme, &text, &l, &d, true);
    let (list_c, list) = draw_drop(&theme, &text, &d).unwrap();
    assert_eq!(
        c.get(list.x, list.y + 5),
        cs.button_face.argb(),
        "the open list is on a canvas of its own"
    );
    assert_eq!(
        (list_c.width as i32, list_c.height as i32),
        (list.width, list.height),
        "the list and no shadow"
    );
    let get = |x: i32, y: i32| list_c.get(x - list.x, y - list.y);
    assert_eq!(get(list.x, list.y + 5), cs.button_text.argb());
    assert_eq!(get(list.x + 30, list.y + 6), cs.hilight.argb());
    assert_eq!(get(list.x + 2, list.y + 1 + 13 + 6), cs.window.argb());
    let sb = Rect::new(list.right() - 17, list.y + 1, 16, 39);
    assert_eq!(get(sb.x, sb.y), cs.button_face.argb());
    assert_eq!(get(sb.x + 1, sb.y + 1), cs.button_hilight.argb());
    assert_eq!(get(sb.x + 1, sb.y + 17), cs.button_hilight.argb());
    assert_eq!(get(sb.x + 8, sb.y + 20), cs.button_face.argb());
    assert_eq!(get(sb.x + 8, sb.y + 16 + 7 + 7), cs.button_text.argb());
}

#[test]
fn run_completes_a_typed_path_in_a_list_inside_the_dialog() {
    let (mut d, l) = shown(Dialog::run(&["notepad".into()]));
    typed(&mut d, "~/Do");
    list(
        &mut d,
        &[
            ("Documents", true),
            ("Downloads", true),
            ("Docs.txt", false),
        ],
    );
    d.key(Key::Edit(EditKey::Insert("w".into())));
    assert_eq!(edit(&d).text(), "~/Downloads/");

    d.key(Key::Edit(EditKey::Backspace { word: false }));
    d.key(Key::Edit(EditKey::Backspace { word: false }));
    let (w, h) = l.size;
    let field = l.field.unwrap();
    let below = (field.x + 10, field.bottom() + 1 + l.controls.combo_row / 2);
    assert!(Rect::new(0, 0, w, h).contains(below.0, below.1));
    let hit = at(&d, &l, below);
    assert!(
        matches!(hit, Some(DialogHit::Control(h)) if h.part == Part::Completion(Some(0))),
        "the list's first row is under the field: {hit:?}"
    );
    assert_eq!(d.key(Key::Down), Outcome::Redraw, "the list takes Down");
    assert_eq!(
        d.key(Key::Enter),
        Outcome::Redraw,
        "Enter takes the row, not OK"
    );
    assert_eq!(edit(&d).text(), "~/Documents/");
}

#[test]
fn run_writes_a_completed_name_with_a_space_escaped_and_runs_it_as_one_word() {
    let mut d = run(&[]);
    typed(&mut d, "~/My");
    list(&mut d, &[("My Album", true)]);
    assert_eq!(
        d.key(Key::Enter),
        Outcome::Run("~/My\\ Album/".into()),
        "the completed folder runs as one word"
    );
}

/// A press off the field, on the dialog or on Browse..., while the typed folder is still being
/// read: the listing that lands after leaves the list shut, and the next key opens it.
#[test]
fn a_press_off_runs_field_while_its_folder_reads_keeps_the_late_list_shut() {
    for (on, button) in [("the dialog", None), ("Browse...", Some(2))] {
        let (mut d, l) = shown(Dialog::run(&[]));
        typed(&mut d, "~/Do");
        let (pc, _) = d.form_mut().unwrap().form.completion_mut().unwrap();
        let want = pc.take_want().expect("Run lists the typed folder");
        match button {
            Some(i) => {
                click_at(&mut d, &l, mid(l.buttons[i]));
            }
            None => assert_eq!(click_at(&mut d, &l, (2, l.size.1 - 4)), Outcome::Nothing),
        }
        let entries = ["Documents", "Downloads"]
            .map(|n| Entry {
                name: n.into(),
                dir: true,
            })
            .to_vec();
        let (pc, e) = d.form_mut().unwrap().form.completion_mut().unwrap();
        pc.set_listing(e, &want, entries);
        assert!(
            !pc.is_open(),
            "a press on {on}: the listing that lands leaves the list shut"
        );
        d.cancel_press();
        if button.is_some() {
            // The press gave Browse... the focus; Tab wraps back to the field.
            d.key(Key::Tab { back: false });
        }
        d.key(Key::Edit(EditKey::Insert("w".into())));
        assert_eq!(
            completion_rows(&mut d),
            ["Downloads/"],
            "a press on {on}: the next key opens the list"
        );
    }
}

#[test]
fn the_wheel_scrolls_runs_completion_list_when_it_has_a_scrollbar() {
    let (mut d, l) = shown(Dialog::run(&[]));
    typed(&mut d, "~/f");
    let names: Vec<String> = (0..10).map(|i| format!("f{i}")).collect();
    let names: Vec<(&str, bool)> = names.iter().map(|n| (n.as_str(), false)).collect();
    list(&mut d, &names);
    assert_eq!(d.wheel(None, 3), Outcome::Redraw, "ten matches scroll");
    let field = l.field.unwrap();
    let row = (field.x + 10, field.bottom() + 1 + l.controls.combo_row / 2);
    let hit = at(&d, &l, row);
    assert!(
        matches!(hit, Some(DialogHit::Control(h)) if h.part == Part::Completion(Some(3))),
        "three rows down: {hit:?}"
    );
    typed(&mut d, "1");
    assert_eq!(
        d.wheel(None, 3),
        Outcome::Nothing,
        "every row shown: the wheel goes on"
    );
}

#[test]
fn rename_desktop_opens_on_the_name_and_ok_gives_the_new_one() {
    let (mut d, l) = shown(Dialog::rename_desktop(1, Some(&"Work".to_string())));
    assert_eq!(d.title, "Rename Desktop");
    assert_eq!(edit(&d).text(), "Work");
    assert_eq!(l.buttons.len(), 2, "OK and Cancel");
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert(" Chat ".into()))),
        Outcome::Redraw,
        "typing replaces the selected name"
    );
    assert_eq!(d.key(Key::Enter), Outcome::RenameDesktop(1, "Chat".into()));
    let (mut d, _) = shown(Dialog::rename_desktop(3, None));
    assert_eq!(
        d.key(Key::Enter),
        Outcome::RenameDesktop(3, String::new()),
        "an empty name gives back the number"
    );
    assert_eq!(press(&mut d, 1), Outcome::Close);
}

#[test]
fn rename_desktop_takes_a_name_with_a_no_break_space() {
    let (mut d, _) = shown(Dialog::rename_desktop(0, None));
    d.key(Key::Edit(EditKey::Insert("Work\u{a0}2".into())));
    typed(&mut d, " ~/");
    assert_eq!(edit(&d).text(), "Work\u{a0}2 ~/");
    assert!(
        d.form_mut().unwrap().form.completion_mut().is_none(),
        "a desktop name completes no path"
    );
    assert_eq!(
        d.key(Key::Enter),
        Outcome::RenameDesktop(0, "Work\u{a0}2 ~/".into())
    );
}

/// Whether `field`'s inside holds any of `theme`'s highlight.
fn shows_selection(c: &Canvas, field: Rect, theme: &Theme) -> bool {
    let inner = field.inset(3 * c.scale());
    let hl = theme.colors.hilight.argb();
    (inner.y..inner.bottom()).any(|y| (inner.x..inner.right()).any(|x| c.get(x, y) == hl))
}

#[test]
fn run_s_field_hides_its_selection_while_a_button_has_the_focus() {
    let theme = Theme::default();
    let text = text();
    for d in [
        Dialog::run(&history()),
        Dialog::rename_desktop(0, Some(&"Work".into())),
    ] {
        let (mut d, l) = shown(d);
        let drawn = |d: &Dialog| {
            let c = draw(&theme, &text, &l, d, true);
            shows_selection(&c, l.field.unwrap(), &theme)
        };
        assert!(drawn(&d), "the field opens with its text selected");
        d.key(Key::Tab { back: false });
        assert_eq!(focused(&d), Some("btn0"));
        assert!(!drawn(&d), "OK has the focus: the selection is hidden");
        d.key(Key::Tab { back: true });
        assert_eq!(focused(&d), Some(form::FIELD));
        assert!(
            drawn(&d),
            "the field has the focus back: so has the selection"
        );
        click_at(&mut d, &l, mid(l.buttons[1]));
        assert_eq!(focused(&d), Some("btn1"));
        assert!(!drawn(&d), "a press on Cancel hides it");
        d.hover(None, (0, 0), true);
        assert_eq!(d.release(None), Outcome::Redraw);
        assert!(!drawn(&d), "let go off Cancel, it stays hidden");
        assert!(edit(&d).all_selected());
    }
}

#[test]
fn run_draws_its_own_picture_in_the_icon_slot_sharp_at_1_and_2() {
    use reprisekit::art::icons::{RUN, RUN_64, sized};
    use reprisekit::interface::Interface;
    let text = tahoma();
    let mut d = Dialog::run(&history());
    assert_eq!(
        d.icon.as_deref(),
        Some(reprisekit::icontheme::RUN_ICON),
        "the caption wears the Run picture"
    );
    assert_eq!(
        sized(RUN, 64).pixels,
        RUN_64.canvas().pixels,
        "scale 2 takes the 64 px drawing"
    );
    for i in [Interface::Classic, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        for s in [1, 2] {
            let l = laid_at(&theme, &text, &mut d, s);
            let c = draw(&theme.scaled(s), text.for_output(s), &l, &d, true);
            let r = l.icon.expect("an icon slot").scaled(s);
            let pic = sized(RUN, 32 * s);
            let (w, h) = (pic.width as i32, pic.height as i32);
            assert_eq!((w, h), (32 * s, 32 * s), "the picture fills the slot");
            let (x0, y0) = (r.x + (r.width - w) / 2, r.y + (r.height - h) / 2);
            for y in 0..h {
                for x in 0..w {
                    let px = pic.get(x, y);
                    if px >> 24 == 0xFF {
                        assert_eq!(c.get(x0 + x, y0 + y), px, "{i:?} @{s} ({x}, {y})");
                    }
                }
            }
        }
    }
}

#[test]
fn run_s_field_with_a_button_focused_is_pinned_in_every_interface_at_1_and_2() {
    use reprisekit::interface::Interface;
    let text = tahoma();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        for focus in [form::FIELD, "btn0"] {
            let mut d = Dialog::run(&history());
            for s in [1, 2] {
                let l = laid_at(&theme, &text, &mut d, s);
                if focus != form::FIELD && focused(&d) == Some(form::FIELD) {
                    d.key(Key::Tab { back: false });
                }
                assert_eq!(focused(&d), Some(focus));
                d.form_mut().unwrap().form.caret = false;
                let scaled = theme.scaled(s);
                let c = draw_at(
                    &scaled,
                    text.for_output(s),
                    &l,
                    None,
                    None,
                    &d,
                    Lit::default(),
                    Cues::NONE,
                    true,
                    None,
                    None,
                );
                let at = format!(
                    "{} {} @{s}",
                    i.as_str(),
                    if focus == form::FIELD { "field" } else { "ok" }
                );
                assert_eq!(
                    shows_selection(&c, l.field.unwrap().scaled(s), &scaled),
                    focus == form::FIELD,
                    "{at}: the selection shows only while the field has the focus"
                );
                let hash = reprisekit::pins::fnv(&c);
                got.push((at, hash));
            }
        }
    }
    let pins = reprisekit::crate_dir!().join("tests/pins/run_field.txt");
    reprisekit::pins::check_file(&pins, &got);
}

#[test]
fn a_press_on_a_button_beside_the_open_list_only_closes_it() {
    let (mut d, l) = shown(Dialog::run(&history()));
    let ok = mid(l.buttons[0]);
    click_at(&mut d, &l, mid(l.drop.unwrap()));
    d.release(None);
    assert!(field_combo(&d).unwrap().open.is_some());
    click_at(&mut d, &l, ok);
    assert_eq!(
        field_combo(&d).unwrap().open,
        None,
        "the press closes the list"
    );
    assert_eq!(focused(&d), Some(form::FIELD), "the field keeps the focus");
    assert_eq!(
        d.release(at(&d, &l, ok)),
        Outcome::Nothing,
        "OK is not pressed"
    );
    click_at(&mut d, &l, ok);
    assert!(
        matches!(d.release(at(&d, &l, ok)), Outcome::Run(_)),
        "with the list closed OK runs"
    );
}

#[test]
fn a_button_beside_runs_open_list_stays_cold() {
    let (mut d, l) = shown(Dialog::run(&history()));
    let ok = mid(l.buttons[0]);
    let i = field_item(&d) + 1;
    let hot = |d: &mut Dialog| {
        let hit = at(d, &l, ok);
        d.hover(hit, ok, true);
        d.form().unwrap().form.lit(i, Light::Body)
    };
    click_at(&mut d, &l, mid(l.drop.unwrap()));
    d.release(None);
    assert_eq!(hot(&mut d), Interaction::Idle, "OK stays cold");
    click_at(&mut d, &l, (2, l.size.1 - 4));
    d.release(None);
    assert_eq!(hot(&mut d), Interaction::Hot, "with the list closed");
}

#[test]
fn a_box_kept_clear_of_another_stays_centred_when_it_can_and_goes_beside_it_else() {
    let area = Rect::new(0, 0, 1920, 1050);
    let size = (400, 300);
    let clear = |other: Rect| {
        let (x, y) = clear_of(other, area, size);
        (Rect::new(x, y, size.0, size.1), (x, y))
    };
    let away = Rect::new(20, 20, 300, 200);
    assert_eq!(clear(away).1, (760, 375), "centred");
    let centre = Rect::new(710, 425, 500, 200);
    assert_eq!(clear(centre).1, (760, 113), "above");
    let high = Rect::new(710, 200, 500, 200);
    assert_eq!(clear(high).1, (760, 412), "below");
    for other in [
        Rect::new(710, 300, 500, 200),
        Rect::new(500, 100, 500, 900),
        Rect::new(900, 0, 900, 1050),
    ] {
        let (b, at) = clear(other);
        assert!(!b.intersects(other), "{at:?} over {other:?}");
        assert_eq!(b.intersect(&area), b, "{at:?} off the desktop");
    }
    let all = clear(area).0;
    assert_eq!(
        all.intersect(&area),
        all,
        "with no room it stays on the desktop"
    );
}

#[test]
fn a_box_with_no_room_beside_another_shares_the_desktop_with_it_where_both_fit() {
    let size = (415, 282);
    let within = |area: Rect, other: Rect| {
        share(other, area, size).map(|((x, y), (ox, oy))| {
            let b = Rect::new(x, y, size.0, size.1);
            let o = Rect::new(ox, oy, other.width, other.height);
            assert!(!b.intersects(o), "{b:?} over {o:?}");
            assert_eq!((b.intersect(&area), o.intersect(&area)), (b, o));
            (b, o)
        })
    };
    let area = Rect::new(0, 0, 960, 500);
    let (b, o) = within(area, Rect::new(284, 192, 392, 140)).unwrap();
    assert!(b.bottom() < o.y, "the dialog above");
    assert_eq!(o.x, 284, "the box moves only down");
    let (b, o) = within(area, Rect::new(284, 100, 392, 300)).unwrap();
    assert!(b.right() < o.x, "the dialog left of a tall one");
    assert!(within(area, Rect::new(180, 100, 600, 300)).is_none());
}
