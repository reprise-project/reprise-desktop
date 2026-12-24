use super::*;
use crate::controls::addressbar;
use crate::controls::breadcrumb::{self, Crumb};
use crate::controls::navbuttons;
use crate::controls::navrow;
use crate::controls::searchfield;
use crate::glass;
use crate::interface::Interface;
use crate::interfaces::theme_with;
use crate::textedit::keysym;

fn glass_theme(mode: glass::Mode) -> Theme {
    let g = glass::Settings {
        mode,
        ..glass::Settings::default()
    };
    theme_with(Interface::Glass, Default::default(), false, &g)
}

fn trail(s: &mut PropSheet) {
    let crumb = |label: &str, target: &str| Crumb {
        label: label.into(),
        target: target.into(),
    };
    let crumbs = vec![
        crumb("Control Panel", "settings"),
        crumb("Look", "heading:Look"),
        crumb("Night Light", "page:night-light"),
    ];
    s.set_trail(
        crumbs,
        "Control Panel\\Look\\Night Light",
        "Control Panel",
        None,
    );
}

/// [`link_sheet`] with the row on under Glass light, laid out at 100%.
fn row_sheet(theme: &Theme) -> PropSheet {
    let mut s = link_sheet();
    s.drawn_with(&theme.paint());
    s.set_row(true, &theme.controls());
    trail(&mut s);
    s
}

fn row(s: &PropSheet, text: &TextRenderer) -> navrow::Layout {
    s.layout(text, 11).row.expect("the row is on")
}

#[test]
fn the_row_search_shows_the_place_it_names_whole_at_each_text_size() {
    crate::pins::fonts();
    let mut cut = Vec::new();
    for pct in [100, 125, 150, 200] {
        let theme = glass_theme(glass::Mode::Light).with_text_size(pct);
        let text = TextRenderer::load(&theme.fonts);
        let (px, u) = (theme.fonts.size_px, theme.controls().text);
        let mut s = row_sheet(&theme);
        s.size = (780, s.size.1);
        s.drawn_with(&theme.paint());
        let lay = s.layout(&text, px).row.expect("the row is on");
        let room = searchfield::nav_text(lay.search, u).width;
        let need = text.italic().measure("Search Control Panel", false, px);
        if need > room {
            cut.push(format!("{pct}%: {room} < {need}"));
        }
    }
    assert!(cut.is_empty(), "cut: {cut:?}");
}

#[test]
fn the_row_runs_across_the_top_and_the_sheet_moves_down_under_it() {
    let theme = glass_theme(glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let off = link_sheet();
    off.drawn_with(&theme.paint());
    let mut s = row_sheet(&theme);
    let h = navrow::height(&theme.controls());
    assert_eq!(s.row_height(), h);
    let (lo, l) = (off.layout(&text, 11), s.layout(&text, 11));
    assert_eq!(l.row.map(|r| r.row), Some(Rect::new(0, 0, off.size.0, h)));
    assert_eq!(l.search, None, "the field is the row's");
    assert!(lo.search.is_some());
    assert_eq!(
        l.page,
        Rect::new(lo.page.x, lo.page.y + h, lo.page.width, lo.page.height)
    );
    let (frame, frame_off) = (
        l.list.clone().unwrap().frame,
        lo.list.clone().unwrap().frame,
    );
    assert_eq!(frame.y, h + 8, "the list starts where the field did");
    assert_eq!(frame.bottom(), frame_off.bottom() + h);
    assert_eq!(s.client(), (off.client().0, off.client().1 + h));
    assert_eq!(s.origin(), (0, h));
    assert_eq!(s.open().origin, (0, h), "the pages move with it");
    assert!(s.set_row(false, &theme.controls()));
    assert_eq!(s.layout(&text, 11), lo, "off, the sheet is as it was");
    assert!(!s.set_row(false, &theme.controls()), "idempotent");
}

#[test]
fn a_tab_sheet_takes_no_row() {
    let mut s = sheet(&["General"], (398, 424));
    let theme = glass_theme(glass::Mode::Light);
    assert!(!s.set_row(true, &theme.controls()));
    assert_eq!(s.row_height(), 0);
}

/// Without the row a sheet keeps no history: the side buttons and Alt+Left leave the tab open.
#[test]
fn a_sheet_without_the_row_keeps_no_history() {
    let mut s = sheet(&["General", "Advanced"], (398, 424));
    s.click(Some(Hit::Tab(1)));
    assert_eq!(s.tabs.open, 1);
    assert_eq!(s.history_step(-1), Event::None);
    assert_eq!(s.row_key(keysym::LEFT, false, true, false), None);
    assert_eq!(s.tabs.open, 1);
    let mut l = link_sheet();
    l.set_open(2);
    assert_eq!(
        l.history_step(-1),
        Event::None,
        "a list sheet without the row too"
    );
    assert_eq!(l.tabs.open, 2);
}

#[test]
fn back_and_forward_walk_the_pages_opened() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    s.forget_history();
    assert!(!s.row.buttons.can_back);
    s.click(Some(Hit::Tab(2)));
    s.set_open(1);
    assert!(s.row.buttons.can_back && !s.row.buttons.can_forward);
    assert_eq!(
        s.row_key(keysym::LEFT, false, true, false),
        Some(Event::Row)
    );
    assert_eq!(s.tabs.open, 2);
    assert_eq!(s.history_step(-1), Event::Row);
    assert_eq!(s.tabs.open, 0);
    assert_eq!(
        s.history_step(-1),
        Event::None,
        "nothing before the first page"
    );
    assert!(s.row.buttons.can_forward && !s.row.buttons.can_back);
    let recent = s.recent();
    let recent: Vec<(&str, bool, isize)> = (recent.iter())
        .map(|(l, open, n)| (l.as_str(), *open, *n))
        .collect();
    assert_eq!(
        recent,
        [
            ("Effects", false, 2),
            ("Mouse", false, 1),
            ("Night Light", true, 0)
        ]
    );
    assert_eq!(
        s.row_key(keysym::RIGHT, false, true, false),
        Some(Event::Row)
    );
    assert_eq!(s.tabs.open, 2);
    s.click(Some(Hit::Tab(1)));
    assert_eq!(s.tabs.open, 1);
    assert!(
        !s.row.buttons.can_forward,
        "a page opened from the list drops what was ahead"
    );
}

#[test]
fn back_pressed_and_released_over_itself_turns_the_page() {
    let theme = glass_theme(glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let mut s = row_sheet(&theme);
    s.set_open(2);
    let back = row(&s, &text).buttons.back;
    let (x, y) = (back.x + back.width / 2, back.y + back.height / 2);
    assert_eq!(s.hit(x, y, &text, 11), Some(Hit::Row));
    let (ev, _) = s.row_pointer(RowPointer::Press(x, y, false), &text, 11);
    assert_eq!(ev, Some(Event::Redraw));
    assert_eq!(s.row.buttons.pressed, Some(navbuttons::Hit::Back));
    let (ev, _) = s.row_pointer(RowPointer::Release(x, y), &text, 11);
    assert_eq!(ev, Some(Event::Row));
    assert_eq!(s.tabs.open, 0);
    let (ev, lit) = s.row_pointer(RowPointer::Release(x, y), &text, 11);
    assert_eq!(
        (ev, lit),
        (None, false),
        "a release with nothing held is the sheet's"
    );
}

#[test]
fn a_crumb_goes_to_its_target_and_a_chevron_asks_for_its_menu() {
    let theme = glass_theme(glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let mut s = row_sheet(&theme);
    let lay = row(&s, &text);
    let bl = s.row.crumbs_layout(&lay, &text, 11, &theme.controls());
    let seg = bl
        .segments
        .iter()
        .find(|g| g.crumb == 1)
        .expect("Look shows");
    let (x, y) = (seg.button.x + 2, seg.button.y + seg.button.height / 2);
    s.row_pointer(RowPointer::Press(x, y, false), &text, 11);
    let (ev, _) = s.row_pointer(RowPointer::Release(x, y), &text, 11);
    assert_eq!(ev, Some(Event::Row));
    assert_eq!(s.take_row(), Some(RowAsk::Go("heading:Look".into())));
    assert_eq!(s.take_row(), None);
    let c = seg.chevron;
    let (ev, _) = s.row_pointer(RowPointer::Press(c.x + 2, c.y + 4, false), &text, 11);
    assert_eq!(ev, Some(Event::Row));
    assert_eq!(s.take_row(), Some(RowAsk::Menu(RowMenu::Chevron(1), c)));
    s.menu_closed();
    assert_eq!(s.row_key(keysym::UP, false, true, false), Some(Event::Row));
    assert_eq!(
        s.take_row(),
        Some(RowAsk::Go("heading:Look".into())),
        "Alt+Up"
    );
}

#[test]
fn the_address_edits_from_alt_d_and_goes_on_enter() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    s.focus_list();
    assert_eq!(s.row_key(0x64, false, true, false), Some(Event::Redraw));
    assert!(s.editing_address() && !s.tabs.focused);
    let edit = |s: &mut PropSheet, k| s.key(form::Key::Edit(k), None);
    edit(&mut s, EditKey::SelectAll);
    edit(&mut s, EditKey::Insert("mouse".into()));
    assert!(matches!(s.focused_edit(), Some(form::FocusedEdit::Line(e)) if e.text() == "mouse"));
    assert_eq!(s.key(form::Key::Enter, None), Event::Row);
    assert_eq!(s.take_row(), Some(RowAsk::Go("mouse".into())));
    assert!(!s.editing_address(), "going returns to the crumbs");
    s.row_key(keysym::F4, false, false, false);
    assert_eq!(s.key(form::Key::Escape, None), Event::Redraw);
    assert!(!s.editing_address(), "Esc returns to the crumbs");
}

#[test]
fn a_shift_pick_in_the_address_settles_and_a_middle_press_pastes_at_the_press() {
    let theme = glass_theme(glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let mut s = row_sheet(&theme);
    s.row_key(0x64, false, true, false);
    let edit = |s: &mut PropSheet, k| s.key(form::Key::Edit(k), None);
    edit(&mut s, EditKey::SelectAll);
    edit(&mut s, EditKey::Insert("mouse".into()));
    edit(&mut s, EditKey::Home { select: true });
    assert_eq!(
        s.settle_pick().as_deref(),
        Some("mouse"),
        "the address's pick"
    );
    assert_eq!(s.settle_pick(), None, "settled once");

    let lay = row(&s, &text);
    let al = addressbar::field_layout(&s.row.crumbs.edit, lay.address, &theme.controls());
    let t = al.combo.text;
    assert!(
        !s.row_middle_press(t.x + 1, lay.row.bottom() + 10, &text, 11),
        "off the field"
    );
    assert!(s.row_middle_press(t.x + 1, t.y + t.height / 2, &text, 11));
    assert_eq!(s.paste("x".into()), Event::Redraw);
    assert!(matches!(s.focused_edit(), Some(form::FocusedEdit::Line(e)) if e.text() == "xmouse"));
}

#[test]
fn a_middle_press_on_the_row_search_takes_it_from_the_address_and_pastes_at_the_press() {
    let theme = glass_theme(glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let mut s = row_sheet(&theme);
    s.row_key(0x65, true, false, false);
    s.key(form::Key::Edit(EditKey::Insert("mouse".into())), None);
    s.row_key(0x64, false, true, false);
    assert!(s.editing_address() && !s.search_focused);

    let lay = row(&s, &text);
    let (x, y) = (lay.search.x + 1, lay.search.y + lay.search.height / 2);
    assert_eq!(
        s.hit(x, y, &text, 11),
        Some(Hit::Row),
        "the search is the row's"
    );
    assert!(s.row_middle_press(x, y, &text, 11));
    assert!(s.search_focused, "the search took the keyboard");
    assert!(!s.editing_address(), "the address left edit mode");
    assert_eq!(s.paste("x".into()), Event::Search);
    assert_eq!(s.row.search.edit.text(), "xmouse");
}

/// A live switch to a look without the row, mid-edit, gives the keys back to the sheet.
#[test]
fn the_row_going_ends_the_address_edit() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    s.row_key(keysym::F4, false, false, false);
    assert!(s.editing_address());
    s.set_row(false, &theme.controls());
    assert!(!s.editing_address());
    assert_ne!(s.key(form::Key::Enter, None), Event::Row);
    assert_eq!(s.take_row(), None);
}

#[test]
fn alt_d_and_f4_stay_the_pages_where_it_uses_them() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    let page = Form::new(vec![
        Item::check("dim", 20, 50, "&Dim the screen"),
        Item::combo("pick", 20, 80, 120, &["One", "Two"], 2),
    ]);
    s.set_page(0, page);
    assert_eq!(
        s.row_key(0x64, false, true, false),
        None,
        "D is the check box's"
    );
    s.focus_control("pick");
    assert_eq!(
        s.row_key(keysym::F4, false, false, false),
        None,
        "F4 drops the combo"
    );
    s.focus_control("dim");
    assert_eq!(
        s.row_key(keysym::F4, false, false, false),
        Some(Event::Redraw)
    );
}

/// Tab runs the address, the search field, the list, the page and its buttons, and back.
#[test]
fn tab_runs_address_search_list_page() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    s.row_key(keysym::F4, false, false, false);
    let tab = |s: &mut PropSheet, back| s.key(form::Key::Tab { back }, None);
    tab(&mut s, false);
    assert!(s.search_focused && !s.editing_address());
    tab(&mut s, false);
    assert!(s.tabs.focused);
    tab(&mut s, false);
    assert_eq!(focused(&s), Some("check"));
    for _ in 0..3 {
        tab(&mut s, false);
    }
    while s.open().focus().is_some() {
        tab(&mut s, false);
    }
    assert!(s.editing_address(), "off the last button into the address");
    tab(&mut s, true);
    assert!(
        s.open().focus().is_some(),
        "Shift+Tab off the address to the page's last"
    );
    s.focus_search();
    tab(&mut s, true);
    assert!(
        s.editing_address(),
        "Shift+Tab off the search field to the address"
    );
}

#[test]
fn esc_in_the_address_hands_the_keyboard_to_the_page() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    s.row_key(keysym::F4, false, false, false);
    assert!(s.editing_address());
    assert_eq!(s.key(form::Key::Escape, None), Event::Redraw);
    assert!(!s.editing_address());
    assert_eq!(focused(&s), Some("check"));
}

/// With a link row picked, Esc and Shift+Tab out of the address land on the cleared page's
/// buttons, never on the hidden page's controls.
#[test]
fn esc_in_the_address_under_a_picked_link_hands_the_keyboard_to_ok() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    s.tabs.open = 1;
    s.click(Some(Hit::Tab(1)));
    s.key(form::Key::Down, None);
    assert_eq!(s.resting_link(), Some(0));
    let tab = |s: &mut PropSheet, back| s.key(form::Key::Tab { back }, None);
    tab(&mut s, false);
    while s.open().focus().is_some() {
        tab(&mut s, false);
    }
    assert!(s.editing_address(), "past greyed Apply into the address");
    assert_eq!(s.key(form::Key::Escape, None), Event::Redraw);
    assert_eq!(
        (focused(&s), s.resting_link()),
        (Some(OK), Some(0)),
        "Esc lands on OK, the link still picked"
    );
    s.row_key(keysym::F4, false, false, false);
    tab(&mut s, true);
    assert_eq!(
        (focused(&s), s.resting_link()),
        (Some(CANCEL), Some(0)),
        "Shift+Tab lands on Cancel, the last live button"
    );
}

#[test]
fn ctrl_e_takes_the_search_field_and_esc_leaves_it() {
    let theme = glass_theme(glass::Mode::Light);
    let mut s = row_sheet(&theme);
    assert_eq!(s.row_key(0x65, true, false, false), Some(Event::Redraw));
    assert!(s.search_focused);
    s.key(form::Key::Edit(EditKey::Insert("mo".into())), None);
    assert_eq!(
        s.key(form::Key::Escape, None),
        Event::Search,
        "Esc empties it"
    );
    assert!(s.search_focused);
    assert_eq!(s.key(form::Key::Escape, None), Event::Redraw);
    assert!(!s.search_focused, "Esc again leaves it");
    assert_eq!(focused(&s), Some("check"));
}

#[test]
fn the_rows_parts_are_named_for_a_reader() {
    use crate::access::accesskit::Role;
    let theme = glass_theme(glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let s = row_sheet(&theme);
    let mut t = crate::access::Tree::window("Settings", s.client());
    s.access(&mut t, crate::access::ROOT, &text, 11);
    for name in ["Back", "Forward", "Control Panel", "Look", "Night Light"] {
        t.find(Role::Button, name).expect(name);
    }
    t.find(Role::TextInput, "Search Control Panel")
        .expect("the search field names its place");
}

fn focused(s: &PropSheet) -> Option<&'static str> {
    s.open().focus().map(|i| s.open().items[i].id)
}

fn draw_glass(s: &PropSheet, theme: &Theme, k: i32) -> Canvas {
    let scaled = theme.scaled(k);
    let text = TextRenderer::load(&scaled.fonts);
    let px = scaled.fonts.size_px;
    let (w, h) = s.client();
    let mut c = Canvas::new((w * k) as u32, (h * k) as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    draw(&mut c, &text, &scaled.paint(), s, false, px);
    c
}

/// The row over the glass at rest, with a crumb hot, with Back live and with the search typed,
/// Glass light and dark at scale 1 and 2, and narrow, the crumbs folded into «.
#[test]
fn the_row_pins_over_glass_light_and_dark_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for mode in [glass::Mode::Light, glass::Mode::Dark] {
        let theme = glass_theme(mode);
        let text = TextRenderer::load(&theme.fonts);
        let rest = row_sheet(&theme);
        let mut hot = row_sheet(&theme);
        hot.row.crumbs.hot = Some(breadcrumb::Part::Segment(1));
        let mut back = row_sheet(&theme);
        back.set_open(2);
        let mut typed = row_sheet(&theme);
        typed.focus_search();
        typed.key(form::Key::Edit(EditKey::Insert("night".into())), None);
        let mut narrow = row_sheet(&theme);
        narrow.resize((360, 424));
        let folded = narrow.folded(&text, 11);
        assert!(!folded.is_empty(), "{mode:?}: the crumbs fold narrow");
        for (name, s) in [
            ("rest", &rest),
            ("crumb hot", &hot),
            ("back", &back),
            ("search", &typed),
            ("narrow", &narrow),
        ] {
            for k in [1, 2] {
                let c = draw_glass(s, &theme, k);
                let h = s.row_height() * k;
                let clear = (0..h).all(|y| c.get(1, y) >> 24 == 0);
                assert!(clear, "{mode:?} {name} x{k}: the row's edge is the glass");
                got.push((format!("{mode:?} {name} @{k}"), crate::pins::hash(&c)));
            }
        }
    }
    crate::pins::check("controls/settings_row", &got);
}

#[test]
fn a_press_that_extends_selects_in_the_search_and_the_address() {
    let theme = glass_theme(glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let mut s = row_sheet(&theme);
    s.set_search("mouse");
    let f = row(&s, &text).search;
    let press = |s: &mut PropSheet, x, y, extend| {
        let (ev, _) = s.row_pointer(RowPointer::Press(x, y, extend), &text, 11);
        assert_eq!(ev, Some(Event::Redraw));
        match s.focused_edit() {
            Some(form::FocusedEdit::Line(e)) => e.selected_text().to_string(),
            _ => unreachable!("a field has the keyboard"),
        }
    };
    let y = f.y + f.height / 2;
    assert_eq!(press(&mut s, f.x + 1, y, false), "");
    assert_eq!(press(&mut s, f.x + f.width / 2, y, true), "mouse");

    s.edit_address();
    let edit = &s.row.crumbs.edit;
    let all = edit.text().to_string();
    let address = row(&s, &text).address;
    let t = addressbar::field_layout(edit, address, &theme.controls())
        .combo
        .text;
    let y = t.y + t.height / 2;
    assert_eq!(press(&mut s, t.x + 1, y, false), "");
    assert_eq!(press(&mut s, t.right() - 2, y, true), all);
}
