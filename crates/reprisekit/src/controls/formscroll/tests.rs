use super::*;
use crate::access::{self, Act, Published, Request, Route, accesskit::Role};
use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::form::{Control, Event, Item, Key};
use crate::interface::Interface;
use crate::pins::fnv;
use crate::theme::Theme;

const SIZE: (i32, i32) = (200, 241);
const KEEP: &[&str] = &["ok", "cancel"];
const OK: Rect = Rect::new(36, 209, BUTTON_W, BUTTON_H);
const CANCEL: Rect = Rect::new(116, 209, BUTTON_W, BUTTON_H);
const CHECK: Rect = Rect::new(9, 180, 150, 13);

fn as_built(_: &mut Form, _: (i32, i32)) -> (i32, i32) {
    SIZE
}

/// The note and the group narrow, down to 150, and the buttons move left with them.
fn narrowing(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    let w = room.0.clamp(150, SIZE.0);
    let by = SIZE.0 - w;
    for (id, r) in [
        ("note", Rect::new(9, 9, w - 18, 13)),
        ("group", Rect::new(9, 30, w - 18, 140)),
        ("ok", Rect { x: OK.x - by, ..OK }),
        ("cancel", Rect { x: CANCEL.x - by, ..CANCEL }),
    ] {
        if let Some(it) = form.item_mut(id) {
            it.rect = r;
        }
    }
    (w, SIZE.1)
}

fn check(id: &'static str, r: Rect, label: &str) -> Item {
    Item::new(
        id,
        r,
        Control::Check { label: label.into(), checked: true, enabled: true, mixed: None },
    )
}

/// Controls that end before the bar in a client the form's width.
fn form() -> Form {
    let button = |id, r, label: &str| Item::button(id, r, label, true, id == "cancel");
    Form::new(vec![
        Item::label("note", Rect::new(9, 9, 170, 13), "Pick one of these."),
        Item::group("group", Rect::new(9, 30, 170, 140), "Rows"),
        check("first", Rect::new(20, 48, 150, 13), "&First"),
        check("check", CHECK, "&Keep it"),
        button("ok", OK, "OK"),
        button("cancel", CANCEL, "Cancel"),
    ])
}

fn classic() -> Theme {
    crate::interfaces::theme_for(Interface::Classic)
}

fn fit_form(
    mut f: Form,
    theme: &Theme,
    pct: u32,
    client: (i32, i32),
    lay: Lay,
) -> (Form, FormScroll) {
    let t = theme.with_form_text(pct);
    f.drawn_with(&t.paint());
    let text = TextRenderer::load(&t.fonts);
    let mut fs = FormScroll::new(KEEP, lay);
    fs.fit(&mut f, client, &text, t.fonts.size_px);
    (f, fs)
}

fn fitted(theme: &Theme, pct: u32, client: (i32, i32), lay: Lay) -> (Form, FormScroll) {
    fit_form(form(), theme, pct, client, lay)
}

fn refit(f: &mut Form, fs: &mut FormScroll, client: (i32, i32)) {
    let t = classic();
    fs.fit(f, client, &TextRenderer::load(&t.fonts), t.fonts.size_px);
}

fn rect(f: &Form, id: &str) -> Rect {
    f.item(id).unwrap().rect
}

#[test]
fn a_form_that_fits_is_left_as_built() {
    let (f, fs) = fitted(&classic(), 100, SIZE, as_built);
    assert!(!fs.scrolls(&f));
    assert_eq!(f.view.map(|v| v.rect), Some(Rect::new(0, 0, 200, 241)));
    assert_eq!((fs.bar(&f), fs.hbar(&f)), (None, None));
    assert_eq!(f.items, form().items);
}

#[test]
fn a_short_client_pins_the_buttons_and_scrolls_the_rest_under_the_bar() {
    let (mut f, mut fs) = fitted(&classic(), 100, (200, 141), as_built);
    assert!(fs.scrolls(&f));
    assert_eq!(rect(&f, "ok"), Rect { y: 109, ..OK });
    assert_eq!(rect(&f, "cancel"), Rect { y: 109, ..CANCEL });
    let bar = classic().controls().scroll;
    assert_eq!(f.view, Some(View { rect: Rect::new(0, 0, 200 - bar, 102), keep: KEEP }));
    assert_eq!(fs.bar(&f), Some(Rect::new(200 - bar, 0, bar, 102)));
    assert_eq!(fs.hbar(&f), None, "the controls end before the bar");

    assert!(fs.wheel(&mut f, 1000));
    assert_eq!(fs.offset().1, CHECK.bottom() + HANG - 102, "the range ends under the last control");
    assert_eq!(rect(&f, "check").bottom(), 102 - HANG);
    assert_eq!(rect(&f, "ok").y, 109);
    assert!(!fs.wheel(&mut f, 1), "at the end");

    refit(&mut f, &mut fs, (200, 191));
    let range = CHECK.bottom() + HANG - 152;
    assert_eq!(fs.offset().1, range, "a taller client holds the top to its range");
    assert_eq!(rect(&f, "check").bottom(), 152 - HANG);
    refit(&mut f, &mut fs, SIZE);
    assert!(!fs.scrolls(&f));
    assert_eq!(f.items, form().items, "a client the form fits takes it back as built");
}

#[test]
fn a_list_gives_up_rows_and_what_is_beside_it_stays() {
    let lay: Lay = |f, room| f.give_height(("list", 165, 60), SIZE, room);
    let two_lines = "Pick one of these, and it is used from now on.";
    for (note, client, list_h, y) in [
        ("Pick one.", (200, 141), 65, [40, 89, 109]),
        (two_lines, SIZE, 165 - LINE_H - HANG, [40 + LINE_H, 189 - HANG, OK.y]),
    ] {
        let list = Control::ListBox { list: Default::default(), icons: Vec::new() };
        let mut f = form();
        f.items = vec![
            Item::new("note", Rect::new(9, 9, 182, 13), Control::Lines(vec![note.into()])),
            Item::new("list", Rect::new(9, 24, 100, 165), list),
            Item::push_button("up", 116, 40, "Up"),
            Item::label("under", Rect::new(9, 189, 100, 13), "Under"),
            Item::push_button("ok", OK.x, OK.y, "OK"),
        ];
        let (f, fs) = fit_form(f, &classic(), 100, client, lay);
        assert!(!fs.scrolls(&f), "{note}");
        let shown = ["up", "under", "ok"].map(|id| f.flowed(f.item(id).unwrap()).y);
        assert_eq!((rect(&f, "list").height, shown), (list_h, y), "{note}");
    }
}

#[test]
fn a_kept_line_over_the_buttons_band_ends_the_view() {
    let mut f = form();
    f.band = Some(Rect::new(0, 199, 200, 42));
    f.items.push(Item::label("status", Rect::new(9, 183, 150, 13), "Caps Lock is on."));
    let t = classic();
    f.drawn_with(&t.paint());
    let mut fs = FormScroll::new(&["status", "ok", "cancel"], as_built);
    fs.fit(&mut f, (200, 141), &TextRenderer::load(&t.fonts), t.fonts.size_px);
    assert_eq!(rect(&f, "status").y, 83);
    assert_eq!(f.view.unwrap().rect.bottom(), 83 - BAND_GAP);
}

#[test]
fn in_a_narrow_client_a_kept_button_moves_a_kept_group_shrinks_and_a_kept_check_box_stays() {
    let mut f = form();
    let t = classic();
    f.drawn_with(&t.paint());
    let was = ["group", "check", "ok"].map(|id| rect(&f, id));
    let mut fs = FormScroll::new(&["group", "check", "ok", "cancel"], as_built);
    fs.fit(&mut f, (180, 241), &TextRenderer::load(&t.fonts), t.fonts.size_px);
    let [group, check, ok] = was;
    let want = [Rect { width: group.width - 20, ..group }, check, Rect { x: ok.x - 20, ..ok }];
    assert_eq!(["group", "check", "ok"].map(|id| rect(&f, id)), want);
}

#[test]
fn an_inset_view_starts_under_the_header_and_ends_its_gap_over_the_buttons() {
    let t = classic().with_form_text(150);
    let u = t.text;
    let mut f = form();
    f.drawn_with(&t.paint());
    let mut fs = FormScroll::new(KEEP, as_built).inset(20, 12);
    let text = TextRenderer::load(&t.fonts);
    fs.fit(&mut f, u.size((200, 141)), &text, t.fonts.size_px);
    assert!(fs.scrolls(&f));
    assert_eq!(rect(&f, "ok").y, 109);
    let view = f.view.unwrap().rect;
    assert_eq!((view.y, view.bottom()), (20, 109 - 12));
    assert_eq!(
        fs.bar(&f).map(|b| (b.y, b.bottom())),
        Some((u.len(20), u.len(97))),
        "the bar runs down the view in px"
    );
    assert!(fs.wheel(&mut f, 1000));
    assert_eq!(rect(&f, "check").bottom(), 97 - HANG, "room under it for the check box's ink");
    f.focus_id("first");
    assert!(fs.reveal_focus(&mut f));
    assert_eq!(rect(&f, "first").y, 20, "a control revealed shows under the inset");
}

#[test]
fn a_narrow_client_scrolls_across_too() {
    let (mut f, mut fs) = fitted(&classic(), 100, (150, 241), as_built);
    let hbar = fs.hbar(&f).expect("a bar along the view");
    assert!(fs.bar(&f).is_some(), "which takes the view's foot from the controls");
    assert_eq!(hbar.bottom(), 202);
    let thumb_min = f.controls().thumb_min;
    let frame = fs.frame(&f);
    let end = fs.scroll.hbar_parts(&frame, hbar, thumb_min).forward;
    for _ in 0..10 {
        assert!(fs.press(&mut f, end.x + 2, end.y + 2));
        fs.release();
    }
    assert_eq!(fs.offset().0, frame.range().0);
    assert_eq!(fs.clip(&f).right(), rect(&f, "group").right());
}

#[test]
fn the_focused_control_scrolls_into_view() {
    let (mut f, mut fs) = fitted(&classic(), 100, (200, 141), as_built);
    f.focus_id("check");
    assert!(fs.reveal_focus(&mut f));
    let view = f.view.unwrap().rect;
    assert_eq!(rect(&f, "check").bottom(), view.bottom() - HANG, "as little as it takes");
    f.focus_id("first");
    assert!(fs.reveal_focus(&mut f));
    assert_eq!((fs.offset().1, rect(&f, "first").y), (48, 0));
    f.focus_id("ok");
    assert!(!fs.reveal_focus(&mut f), "a kept button always shows");
}

#[test]
fn scroll_to_moves_the_controls_to_an_offset_held_to_the_range() {
    let (mut f, mut fs) = fitted(&classic(), 100, (200, 141), as_built);
    let (check, ok) = (rect(&f, "check"), rect(&f, "ok"));
    assert!(fs.scroll_to(&mut f, (0, 20)));
    assert_eq!((fs.offset(), rect(&f, "check").y), ((0, 20), check.y - 20));
    assert!(!fs.scroll_to(&mut f, (0, 20)), "already there");
    fs.scroll_to(&mut f, (50, 1000));
    let range = fs.frame(&f).range();
    assert_eq!(fs.offset(), (range.0.min(50), range.1));
    assert_eq!(rect(&f, "check").y, check.y - range.1);
    assert_eq!(rect(&f, "ok"), ok, "a kept button stays");
}

#[test]
fn a_press_that_moved_the_focus_shows_it_once_released() {
    let (mut f, mut fs) = fitted(&classic(), 100, (200, 141), as_built);
    f.focus_id("check");
    fs.pressed(false);
    assert!(!fs.released(&mut f), "a press that left the focus scrolls nothing");
    fs.pressed(true);
    assert!(fs.released(&mut f));
    assert_eq!(rect(&f, "check").bottom(), f.view.unwrap().rect.bottom() - HANG);
    f.focus_id("first");
    assert!(!fs.released(&mut f), "one release per press");
}

#[test]
fn fitted_for_names_the_client_text_size_and_look_of_the_last_fit() {
    let theme = classic();
    let (at150, at125) = (theme.with_form_text(150), theme.with_form_text(125));
    let glass = crate::interfaces::theme_for(Interface::Glass).with_form_text(150);
    let p = at150.paint();
    let never = FormScroll::new(KEEP, as_built);
    assert!(!never.fitted() && !never.fitted_for((200, 141), &p));
    let (_, fs) = fitted(&theme, 150, (200, 141), as_built);
    assert!(fs.fitted() && fs.fitted_for((200, 141), &p));
    assert!(!fs.fitted_for((200, 141), &glass.paint()), "another look");
    assert!(!fs.fitted_for((200, 142), &p));
    assert!(!fs.fitted_for((200, 141), &at125.paint()));
}

#[test]
fn a_fit_shows_the_focused_control() {
    let mut f = form();
    f.focus_id("check");
    let (f, fs) = fit_form(f, &classic(), 100, (200, 141), as_built);
    assert_eq!(rect(&f, "check").bottom(), f.view.unwrap().rect.bottom() - HANG);
    assert!(fs.offset().1 > 0);
}

/// At 100%, `head` shown above the focus.
fn fit_under(mut f: Form, head: &'static [&'static str], client: (i32, i32)) -> (Form, FormScroll) {
    let t = classic();
    f.drawn_with(&t.paint());
    let mut fs = FormScroll::new(KEEP, as_built).head(head);
    fs.fit(&mut f, client, &TextRenderer::load(&t.fonts), t.fonts.size_px);
    (f, fs)
}

#[test]
fn a_fit_shows_the_focused_control_only_as_far_as_the_head_stays_in_view() {
    let mut f = form();
    f.focus_id("check");
    let (f, fs) = fit_under(f, &["note"], (200, 141));
    let view = f.view.unwrap().rect;
    assert_eq!((fs.offset().1, rect(&f, "note").y), (9, view.y));
    assert!(rect(&f, "check").bottom() > view.bottom(), "the head wins");
}

#[test]
fn a_fit_lifts_a_trees_selected_row_to_its_first_to_show_it_under_the_head() {
    use crate::controls::treeview::{self, Node, Style, TreeView};
    let tree = Rect::new(20, 48, 150, 110);
    for pick in [6, 12] {
        let mut root = Node::new("Rows", true);
        root.expanded = true;
        root.children = (0..12).map(|k| Node::new(&format!("Row {k}"), false)).collect();
        let mut tv = TreeView::new(vec![root], Style::Plain);
        let lay = treeview::layout_without_text(&tv, tree, &classic().controls());
        tv.select(pick, &lay);
        assert!(tv.top > 0 && tv.top < pick, "the tree shows row {pick} low in its rows");
        let mut f = form();
        f.items.retain(|it| it.id != "first");
        f.items.push(Item::new("tree", tree, Control::Tree(tv)));
        f.focus_id("tree");
        let (f, fs) = fit_under(f, &["note"], (200, 141));
        let Some(Control::Tree(tv)) = f.control("tree") else { unreachable!() };
        assert_eq!(tv.top, pick, "row {pick} is the tree's first, the last past its end");
        let view = f.view.unwrap().rect;
        let row = f.focus_part().unwrap();
        assert!(rect(&f, "note").y >= view.y, "the head shows");
        assert_eq!(view.intersect(&row), row, "{row:?} shows in {view:?}");
        assert!(fs.offset().1 > 0);
    }
}

#[test]
fn the_bars_arrow_steps_a_line_its_track_a_view_and_its_thumb_drags() {
    let (mut f, mut fs) = fitted(&classic(), 100, (200, 141), as_built);
    let range = CHECK.bottom() + HANG - 102;
    let bar = fs.bar(&f).unwrap();
    let (x, below) = (bar.x + 2, bar.bottom() - 2);
    assert!(!fs.press(&mut f, bar.x - 2, below), "off the bar");
    assert!(fs.press(&mut f, x, below));
    assert_eq!(fs.offset().1, LINE_H);
    assert!(fs.ticking(), "the arrow repeats while held");
    assert!(fs.release());
    assert!(fs.press(&mut f, x, bar.bottom() - bar.width - 4));
    assert_eq!(fs.offset().1, range, "the track pages a view, held to the range");
    fs.release();
    assert!(fs.wheel(&mut f, -1000));
    let thumb_min = f.controls().thumb_min;
    let parts = fs.scroll.bar_parts(&fs.frame(&f), bar, thumb_min);
    let thumb = parts.thumb.unwrap();
    assert!(fs.press(&mut f, x, thumb.y + 2));
    assert!(fs.holding());
    assert!(fs.motion(&mut f, x, bar.bottom() + 100));
    assert_eq!(fs.offset().1, range, "dragged to the end");
    assert!(fs.release());
    assert!(!fs.holding());
}

#[test]
fn the_layout_gives_up_room_beside_the_bar_once_the_form_scrolls() {
    let (f, fs) = fitted(&classic(), 100, (190, 141), narrowing);
    assert!(fs.scrolls(&f));
    assert_eq!(fs.hbar(&f), None);
    let view = f.view.unwrap().rect;
    assert!(rect(&f, "note").right() + 9 <= view.right());
    assert_eq!(rect(&f, "cancel").right() + 9, 190, "the buttons keep to the corner");
    let (f, fs) = fitted(&classic(), 100, (190, 241), narrowing);
    assert!(!fs.scrolls(&f));
    assert_eq!(rect(&f, "note").width, 172, "no bar, no room given up for it");
}

#[test]
fn a_note_that_rewraps_taller_scrolls_to_its_last_line_and_what_it_pushed_down() {
    crate::pins::fonts();
    let mut f = form();
    let words = "These words run on past one line once the note narrows beside the bar.";
    f.item_mut("note").unwrap().control = Control::Lines(vec![words.into()]);
    let (mut f, mut fs) = fit_form(f, &classic(), 100, (150, 141), narrowing);
    let grown = f.flowed(f.item("note").unwrap());
    assert!(grown.height > 13, "the note wraps: {grown:?}");
    fs.wheel(&mut f, 1000);
    let check = f.flowed(f.item("check").unwrap());
    assert_eq!(check.bottom(), fs.frame(&f).clip().bottom() - HANG, "{check:?}");
}

#[test]
fn a_client_as_wide_as_the_form_and_the_bar_scrolls_only_down_at_every_text_size() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        for pct in [100, 125, 150, 175, 200] {
            let t = theme.with_form_text(pct);
            let mut f = form();
            f.item_mut("note").unwrap().rect.width = SIZE.0 - 9;
            let (w, h) = t.text.size((SIZE.0, 141));
            let (f, fs) = fit_form(f, &theme, pct, (w + t.controls().scroll, h), as_built);
            assert!(fs.bar(&f).is_some(), "{i:?} {pct}");
            assert_eq!(fs.hbar(&f), None, "{i:?} {pct}");
        }
    }
}

#[test]
fn at_grown_text_the_view_ends_at_the_bar_and_over_the_buttons_in_px() {
    let (f, fs) = fitted(&classic(), 200, (380, 300), as_built);
    let u = f.units();
    let bar = fs.bar(&f).unwrap();
    let view = u.rect(f.view.unwrap().rect);
    assert_eq!((view.bottom(), bar.bottom()), (bar.height, bar.height));
    assert!((bar.x - 1..=bar.x).contains(&view.right()), "{view:?} {bar:?}");
    let cancel = u.rect(rect(&f, "cancel"));
    assert!(cancel.right() <= 380 && cancel.bottom() <= 300, "{cancel:?}");
    assert!(cancel.y > view.bottom());
}

/// The last is checked and focused.
fn radios() -> Form {
    let kept = form().items.into_iter().filter(|it| KEEP.contains(&it.id));
    let mut items = vec![
        Item::label("note", Rect::new(9, 9, 170, 13), "Pick a look."),
        Item::radio("one", 9, 40, "Reprise &Plain", "look"),
        Item::radio("two", 9, 110, "Reprise &Deep", "look"),
        Item::radio("last", 9, 180, "Reprise &Glossy", "look").checked(true),
    ];
    items.extend(kept);
    let mut f = Form::new(items);
    f.focus_id("last");
    f
}

/// The lowest row that differs from `face`.
fn lowest_ink(c: &Canvas, face: u32, cols: (i32, i32), top: i32, below: i32) -> Option<i32> {
    (top..below).rev().find(|&y| (cols.0..cols.1).any(|x| c.get(x, y) != face))
}

#[test]
fn at_grown_text_the_scrolls_end_shows_the_last_radios_label_and_focus_ring_whole() {
    crate::pins::fonts();
    let client = (400, 200);
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        let (mut f, mut fs) = fit_form(radios(), &theme, 200, client, as_built);
        for state in ["fitted", "end"] {
            if state == "end" {
                fs.wheel(&mut f, 1000);
            }
            let t = theme.with_form_text(200);
            let (text, p) = (TextRenderer::load(&t.fonts), t.paint());
            let face = p.cs.button_face.argb();
            let mut whole = f.clone();
            whole.view = None;
            let mut c = Canvas::new(client.0 as u32, 2 * client.1 as u32);
            c.fill_rect(c.bounds(), p.cs.button_face);
            crate::controls::form::draw(&mut c, &text, &p, &whole, true, t.fonts.size_px);
            let (last, clip) = (f.rect("last").unwrap(), fs.clip(&f));
            let cols = (clip.x, clip.right());
            let ink = lowest_ink(&c, face, cols, last.y, clip.bottom() + 10);
            let ink = ink.expect("the radio draws");
            assert!(
                ink >= last.bottom(),
                "{i:?} {state}: the label and ring run below the radio's {last:?}, to {ink}"
            );
            assert!(
                ink < clip.bottom(),
                "{i:?} {state}: the view down to {} shows row {ink}",
                clip.bottom()
            );
        }
    }
}

#[test]
fn a_reader_click_on_a_hidden_control_scrolls_it_in_and_lands_on_it() {
    let (mut f, mut fs) = fitted(&classic(), 100, (200, 141), as_built);
    let t = classic();
    let (text, px) = (TextRenderer::load(&t.fonts), t.fonts.size_px);
    let published = |f: &Form, fs: &FormScroll| {
        let mut tree = Tree::window("T", (200, 141));
        fs.access(f, &mut tree, access::ROOT, &text, px);
        let nodes: Vec<_> = tree.nodes().map(|(id, n)| (id, n.clone())).collect();
        let mut p = Published::default();
        p.update(tree);
        (p, nodes)
    };
    let (p, nodes) = published(&f, &fs);
    let find = |role, label: &str| {
        (nodes.iter())
            .find(|(_, n)| n.role() == role && n.label() == Some(label))
            .map(|(id, _)| *id)
            .unwrap()
    };
    let (_, view) = (nodes.iter()).find(|(_, n)| n.role() == Role::ScrollView).unwrap();
    let cancel = find(Role::DefaultButton, "Cancel");
    assert!(!view.children().contains(&cancel), "a kept button hangs off the view");
    let hidden = find(Role::CheckBox, "Keep it");
    let click = Request { node: hidden, act: Act::Click };
    let Route::Reveal { reveal, then } = p.route(click) else {
        panic!("a hidden check box is revealed first");
    };
    assert!(then && reveal.view);
    let n = reveal.node;
    let (w, h) = (n.x1 - n.x0, n.y1 - n.y0);
    let r = Rect::new(n.x0 as i32, n.y0 as i32, w as i32, h as i32);
    assert!(fs.show(&mut f, r));
    let (p, _) = published(&f, &fs);
    let Route::Act(t) = p.route(click) else {
        panic!("in view, the click acts");
    };
    let hit = f.hit(t.at.0 as i32, t.at.1 as i32, &text, px);
    assert_eq!(hit.map(|h| f.items[h.item].id), Some("check"));
}

fn drawn(theme: &Theme, f: &Form, fs: &FormScroll, s: i32, client: (i32, i32)) -> Canvas {
    let t = theme.scaled(s);
    let text = TextRenderer::load(&t.fonts);
    let p = t.paint();
    let mut c = Canvas::new((client.0 * s) as u32, (client.1 * s) as u32);
    c.fill_rect(c.bounds(), p.cs.button_face);
    crate::controls::form::draw(&mut c, &text, &p, f, true, t.fonts.size_px);
    fs.draw(&mut c, &p, f);
    c
}

#[test]
fn a_scrolled_form_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let client = (200, 141);
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        let (mut f, mut fs) = fitted(&theme, 100, client, as_built);
        for state in ["top", "end"] {
            if state == "end" {
                fs.wheel(&mut f, 1000);
            }
            for s in [1, 2] {
                let c = drawn(&theme, &f, &fs, s, client);
                let bar = fs.bar(&f).unwrap().scaled(s);
                let face = theme.colors.button_face.argb();
                let inked = |r: Rect| {
                    (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) != face))
                };
                assert!(inked(bar), "{i:?} {state} x{s}: the bar draws");
                let gap = Rect::new(0, bar.bottom(), bar.x, (109 - 102) * s);
                assert!(!inked(gap), "{i:?} {state} x{s}: nothing shows under the view");
                got.push((format!("{} {state} {s}", i.name()), fnv(&c)));
            }
        }
    }
    crate::pins::check("form_scroll", &got);
}

/// A question of `rows` rows over Allow, Text and Cancel (the default) in a client 300 px high that
/// is as wide as it needs, bar included.
fn whole_box(rows: usize, consent: bool) -> Form {
    use crate::controls::msgbox;
    let t = classic();
    let (text, px, u) = (TextRenderer::load(&t.fonts), t.fonts.size_px, TextUnits::ONE);
    let fields = msgbox::Fields {
        text: (0..rows).map(|i| format!("Row {i}")).collect::<Vec<_>>().join("\n"),
        buttons: ["&Allow", "&Text", "Cancel"].map(String::from).into(),
        default: 2,
        ..Default::default()
    };
    let mut f = msgbox::form(&fields, &text, px, u).fits(FormScroll::whole_box());
    if consent {
        f.set_consent();
    }
    f.drawn_with(&t.paint());
    let w = msgbox::client(&fields, &text, px, u).0 + t.controls().scroll;
    f.with_fit(|fit, form| fit.fit(form, (w, 300), &text, px));
    f
}

/// The top of the view down the form, and how much shows below it.
fn view_of(f: &Form) -> (i32, i32) {
    let fit = f.fit.as_ref().unwrap();
    (fit.offset().1, fit.clip(f).height)
}

fn shows(f: &Form, id: &str) -> bool {
    let (r, clip) = (f.rect(id).unwrap(), f.fit.as_ref().unwrap().clip(f));
    clip.intersect(&r) == r
}

#[test]
fn a_key_answers_from_no_button_before_each_row_above_it_showed_whole() {
    let [allow, text, cancel] = [0, 1, 2].map(crate::controls::msgbox::button_id);
    let (enter, space) = (|| Key::Enter, || Key::Space);
    for rows in [30, 80] {
        for (consent, focused, key) in [
            (true, cancel, &(|| Key::Access('a')) as &dyn Fn() -> Key),
            (true, allow, &|| Key::Access('a')),
            (false, cancel, &|| Key::Char('a')),
            (false, allow, &enter),
            (false, allow, &space),
        ] {
            let case = format!("{rows} rows, consent {consent}, {:?} on {focused}", key());
            let mut f = whole_box(rows, consent);
            f.focus_id(focused);
            assert_eq!(view_of(&f).0, 0, "{case}: it opens at its top");
            let mut presses = 0;
            loop {
                let ((top, height), shown) = (view_of(&f), shows(&f, allow));
                assert_eq!(f.key(key()), Event::Redraw, "{case}");
                if shown {
                    let fit = f.fit.as_mut().unwrap();
                    fit.moved_at = fit.moved_at.map(|t| t - CONSENT_ARM);
                    assert_eq!(f.key(key()), Event::Pressed(allow), "{case}: it showed a while");
                    break;
                }
                let step = view_of(&f).0 - top;
                assert!((1..=height - LINE_H).contains(&step), "{case}: {step} of {height}");
                presses += 1;
            }
            assert_eq!(presses, if rows == 30 { 1 } else { 3 }, "{case}");
        }
    }
    let mut f = whole_box(80, true);
    f.focus_id(allow);
    assert_eq!(f.key(Key::Enter), Event::Pressed(cancel), "from the top, as in a box that fits");
    f.focus_id(cancel);
    assert_eq!(f.key(Key::Space), Event::Pressed(cancel));
    assert_eq!(f.key(Key::Access('t')), Event::Redraw);
    assert!(!shows(&f, text));
}

#[test]
fn a_whole_box_turns_pages_and_tab_shows_the_button_it_goes_to() {
    let mut f = whole_box(30, true);
    let end = f.band.unwrap().bottom() - 300;
    assert_eq!(f.key(Key::PageUp), Event::None);
    assert_eq!((f.key(Key::PageDown), view_of(&f).0), (Event::Redraw, end));
    assert_eq!(f.band.unwrap().bottom(), 300, "the box's own margin ends it");
    assert_eq!(f.key(Key::PageDown), Event::None);
    assert_eq!((f.key(Key::PageUp), view_of(&f).0), (Event::Redraw, 0));
    assert_eq!((f.key(Key::Up), view_of(&f).0), (Event::None, 0));
    assert_eq!(f.key(Key::Tab { back: false }), Event::Redraw);
    assert!(shows(&f, crate::controls::msgbox::button_id(0)));
}

#[test]
fn a_whole_box_that_fits_draws_as_one_without_a_scroll() {
    use crate::controls::dlgtemplate::{self, Fields, Template};
    let buttons = ["&Allow", "Cancel"].map(String::from);
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for (pct, s) in [(100, 1), (150, 1), (200, 2)] {
            let t = crate::interfaces::theme_for(i).with_form_text(pct);
            let (text, px) = (TextRenderer::load(&t.fonts), t.fonts.size_px);
            let said = "What it runs.\nFile: a.desktop";
            let f = Fields { text: said, icon: true, buttons: &buttons, ..Default::default() };
            let lay = dlgtemplate::layout(Template::MessageBox, &text, px, &f, t.text, 1);
            let icon = Canvas::new(32, 32).filled(crate::theme::Color::rgb(9, 90, 200));
            let plain = dlgtemplate::form(&lay, Some(icon), None, &buttons, 1);
            plain.drawn_with(&t.paint());
            let mut whole = plain.clone();
            let mut fit = FormScroll::whole_box();
            let client = t.text.size(lay.size);
            fit.fit(&mut whole, client, &text, px);
            let theme = crate::interfaces::theme_for(i).with_form_text(pct);
            let [a, b] = [&plain, &whole].map(|f| drawn(&theme, f, &fit, s, client));
            assert!(a.pixels == b.pixels, "{i:?} at {pct} % and scale {s}");
        }
    }
}
