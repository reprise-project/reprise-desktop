use super::*;
use crate::{Mods, Waker};
use reprisekit::interface::Interface;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::EditKey;
use std::rc::Rc;

const ME: &str = "reprise-network.desktop";

fn ctx() -> Ctx {
    let theme = reprisekit::interfaces::theme_for(Interface::Glass);
    let text = Rc::new(TextRenderer::load(&theme.fonts));
    Ctx::new(
        theme,
        text,
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        Waker::noop(),
    )
    .with_size((792, 400))
}

fn nav() -> Nav {
    let mut n = Nav::default();
    assert!(panel::set_place(&mut n, ME));
    n
}

fn key_with(sym: u32, mods: Mods, utf8: Option<&str>) -> KeyInput {
    KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods,
        edit: reprisekit::textedit::key_for(sym, mods.ctrl, mods.shift, utf8),
    }
}

fn key(sym: u32) -> KeyInput {
    key_with(sym, Mods::default(), None)
}

fn typed(ch: char) -> KeyInput {
    let s = ch.to_string();
    let mut k = key_with(ch as u32, Mods::default(), Some(&s));
    k.edit = Some(EditKey::Insert(s));
    k
}

fn alt(sym: u32) -> KeyInput {
    let mods = Mods {
        alt: true,
        ..Mods::default()
    };
    key_with(sym, mods, None)
}

fn ctrl(ch: char) -> KeyInput {
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    key_with(ch as u32, mods, None)
}

#[test]
fn alt_d_and_f4_edit_the_address_and_esc_goes_back_to_the_crumbs() {
    for k in [alt('d' as u32), key(keysym::F4)] {
        let mut n = nav();
        assert_eq!(n.key(&k), Some(Out::Redraw));
        assert_eq!(n.focus(), Some(Focus::Address));
        assert!(n.row.crumbs.editing());
        assert_eq!(n.key(&key(keysym::ESCAPE)), Some(Out::Leave));
        assert_eq!(n.focus(), None);
        assert!(!n.row.crumbs.editing());
    }
}

#[test]
fn enter_in_the_address_goes_to_the_typed_text() {
    let mut n = nav();
    n.key(&alt('d' as u32));
    for ch in "printers".chars() {
        n.key(&typed(ch));
    }
    let Some(Out::Go(t)) = n.key(&key(keysym::RETURN)) else {
        panic!("Enter goes");
    };
    assert_eq!(t, "printers");
    assert_eq!(n.focus(), None);
    assert_eq!(
        panel::typed(&t),
        Some(panel::Target::Program("reprise-printers.desktop"))
    );
}

#[test]
fn ctrl_e_and_ctrl_f_take_the_search_and_esc_empties_it_then_leaves() {
    for k in [ctrl('e'), ctrl('f')] {
        let mut n = nav();
        n.key(&k);
        assert_eq!(n.focus(), Some(Focus::Search));
        assert_eq!(n.key(&typed('w')), Some(Out::Search));
        assert_eq!(n.row.search.text(), "w");
        assert_eq!(n.key(&key(keysym::ESCAPE)), Some(Out::Search), "empties");
        assert_eq!(n.row.search.text(), "");
        assert_eq!(n.key(&key(keysym::ESCAPE)), Some(Out::Leave), "then leaves");
        assert_eq!(n.focus(), None);
    }
}

#[test]
fn alt_up_goes_to_the_heading_and_greyed_back_and_forward_do_nothing() {
    let mut n = nav();
    let Some(Out::Go(t)) = n.key(&alt(keysym::UP)) else {
        panic!("Alt+Up goes up");
    };
    assert_eq!(t, "heading:network");
    assert_eq!(n.key(&alt(keysym::LEFT)), Some(Out::None));
    assert_eq!(n.key(&alt(keysym::RIGHT)), Some(Out::None));
}

#[test]
fn tab_walks_the_address_then_the_search_then_leaves_the_row() {
    let mut n = nav();
    assert!(n.tab(false));
    assert_eq!(n.focus(), Some(Focus::Address));
    assert_eq!(n.key(&key(keysym::TAB)), Some(Out::Redraw));
    assert_eq!(n.focus(), Some(Focus::Search));
    assert!(!n.row.crumbs.editing(), "the crumbs come back");
    assert_eq!(n.key(&key(keysym::TAB)), None, "Tab leaves the row");
    assert_eq!(n.focus(), None);
    assert!(n.tab(true), "Shift+Tab comes in at the search");
    assert_eq!(n.focus(), Some(Focus::Search));
}

#[test]
fn a_crumb_click_goes_and_a_chevron_asks_for_its_menu() {
    let ctx = ctx();
    let mut n = nav();
    let l = n.layout(&ctx);
    let bl = n.crumbs_layout(&l, &ctx);
    let seg = bl.segments[0].button;
    let (x, y) = (seg.x + seg.width / 2, seg.y + seg.height / 2);
    let press = PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    let release = PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: Mods::default(),
    };
    assert_eq!(n.pointer(&press, &l, &ctx).0, Some(Out::Redraw));
    let go = Some(Out::Go("settings".into()));
    assert_eq!(n.pointer(&release, &l, &ctx).0, go);
    let chev = bl.segments[1].chevron;
    let press = PointerInput::Press {
        x: chev.x + chev.width / 2,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    assert_eq!(
        n.pointer(&press, &l, &ctx).0,
        Some(Out::Menu(Menu::Chevron(1), chev))
    );
    n.menu_closed();
    assert_eq!(n.row.crumbs.open_menu, None);
}

#[test]
fn a_press_on_the_place_icon_edits_and_a_press_off_the_row_ends_the_edit() {
    let ctx = ctx();
    let mut n = nav();
    let l = n.layout(&ctx);
    let icon = n.crumbs_layout(&l, &ctx).icon;
    let at = |x, y| PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    n.pointer(&at(icon.x + 2, icon.y + 2), &l, &ctx);
    assert_eq!(n.focus(), Some(Focus::Address));
    let (out, relit) = n.pointer(&at(20, 200), &l, &ctx);
    assert_eq!((out, relit), (None, true));
    assert_eq!(n.focus(), None);
    assert!(!n.row.crumbs.editing());
}

#[test]
fn access_hands_the_keyboard_node_of_the_part_with_it() {
    let ctx = ctx();
    let mut n = nav();
    let l = n.layout(&ctx);
    let mut t = Tree::window("Network Connections", ctx.size);
    let root = reprisekit::access::ROOT;
    assert_eq!(n.access(&l, &mut t, root, &ctx), None);
    n.set_focus(Some(Focus::Search));
    let mut t = Tree::window("Network Connections", ctx.size);
    let id = n.access(&l, &mut t, root, &ctx).expect("the search has it");
    assert_eq!(
        t.get(id).map(|n| n.role()),
        Some(reprisekit::access::accesskit::Role::TextInput)
    );
}

#[test]
fn ctrl_c_copies_the_search_selection_and_ctrl_v_pastes_its_first_line() {
    let mut n = nav();
    n.key(&ctrl('e'));
    for ch in "wire".chars() {
        n.key(&typed(ch));
    }
    n.key(&ctrl('a'));
    assert_eq!(n.clipboard(&ctrl('c')).copy.as_deref(), Some("wire"));
    let ask = n.clipboard(&ctrl('v'));
    assert!(ask.paste);
    n.key(&ctrl('v'));
    assert_eq!(n.paste("vpn\nnext"), Some(Out::Search));
    assert_eq!(n.row.search.text(), "vpn");
    assert_eq!(n.paste("late"), None, "one paste per Ctrl+V");
}

#[test]
fn a_paste_after_the_field_lost_the_keyboard_goes_nowhere() {
    let mut n = nav();
    n.key(&alt('d' as u32));
    assert!(n.clipboard(&ctrl('v')).paste);
    n.key(&key(keysym::ESCAPE));
    assert_eq!(n.paste("printers"), None);
    assert_eq!(n.clipboard(&ctrl('v')), Reply::none(), "no field, no ask");
}

#[test]
fn f4_in_the_address_opens_its_history_and_a_history_press_keeps_the_edit() {
    let mut n = nav();
    let rows = vec![reprisekit::controls::combo::ListItem::new("Printers")];
    n.row.crumbs.set_history(rows.clone());
    n.key(&alt('d' as u32));
    assert_eq!(n.key(&key(keysym::F4)), Some(Out::Redraw));
    assert!(
        n.row.crumbs.edit.combo.open.is_some(),
        "F4 drops the history"
    );
    let down = alt(keysym::DOWN);
    n.key(&key(keysym::ESCAPE));
    assert_eq!(n.key(&down), Some(Out::Redraw));
    assert!(n.row.crumbs.edit.combo.open.is_some(), "Alt+Down drops it");

    let ctx = ctx();
    let mut n = nav();
    n.row.crumbs.set_history(rows);
    let l = n.layout(&ctx);
    let h = n.crumbs_layout(&l, &ctx).history;
    let press = PointerInput::Press {
        x: h.x + h.width / 2,
        y: h.y + h.height / 2,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    };
    n.pointer(&press, &l, &ctx);
    assert_eq!(n.focus(), Some(Focus::Address));
    assert!(n.row.crumbs.editing(), "the press's own edit stays");
}

/// A theme with `name` as a flat square at 16, 24, 32 and 48 px.
#[test]
fn the_place_icon_grows_with_the_text_and_the_scale() {
    let root = tempfile::tempdir().expect("a temp dir");
    let mut c = ctx();
    c.icons = crate::tests::one_icon_theme(root.path(), "preferences-system-network");
    let mut n = nav();
    let names = ["missing", "preferences-system-network"];
    n.follow(&names, &mut c);
    let worn = |n: &Nav| n.row.crumbs.icon().map(|i| i.width);
    assert_eq!(worn(&n), Some(16), "the first name the theme has, at 100%");
    c.theme = c.theme.with_text_size(200);
    n.follow(&names, &mut c);
    let grown = addressbar::field_icon_px(c.theme.text);
    assert!(grown > 16, "the crumbs' icon grows at 200%");
    assert_eq!(worn(&n), Some(grown as u32));
    let mut icon = PlaceIcon::default();
    let u = c.theme.text;
    assert!(icon.follow(&names, u, &mut c.icons));
    assert!(
        !icon.follow(&names, u, &mut c.icons),
        "nothing moved, nothing fetched"
    );
    c.icons.set_scale(2);
    assert!(
        icon.follow(&names, u, &mut c.icons),
        "fetched again at the new scale"
    );
    panel::set_place(&mut n, ME);
    assert_eq!(worn(&n), Some(grown as u32), "a new place keeps it");
}

#[test]
fn a_retyped_address_edits_the_typed_text_selected() {
    let mut n = nav();
    n.retype("zzz");
    assert_eq!(n.focus(), Some(Focus::Address));
    let edit = n
        .row
        .crumbs
        .edit
        .combo
        .edit
        .as_ref()
        .expect("an editable field");
    assert_eq!(edit.text(), "zzz");
    assert_eq!(edit.selected_text(), "zzz", "typing again replaces it");
}

#[test]
fn a_shift_pick_is_offered_on_shift_up_and_a_middle_press_pastes_at_the_press() {
    let ctx = ctx();
    let mut n = nav();
    let l = n.layout(&ctx);
    n.key(&ctrl('e'));
    for ch in "wire".chars() {
        n.key(&typed(ch));
    }
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    n.key(&key_with(keysym::HOME, shift, None));
    n.key_up(&key(keysym::SHIFT_L));
    assert_eq!(
        crate::keys::take_clipboard().copy_primary.as_deref(),
        Some("wire")
    );
    n.key_up(&key(keysym::SHIFT_L));
    assert_eq!(crate::keys::take_clipboard(), Reply::none(), "offered once");

    n.key(&alt('d' as u32));
    let middle = |x, y| PointerInput::Press {
        x,
        y,
        button: BTN_MIDDLE,
        time: 0,
        mods: Mods::default(),
    };
    let (out, _) = n.pointer(
        &middle(l.search.x + 1, l.search.y + l.search.height / 2),
        &l,
        &ctx,
    );
    assert_eq!(out, Some(Out::Redraw));
    assert_eq!(n.focus(), Some(Focus::Search));
    assert!(crate::keys::take_clipboard().paste_primary);
    assert_eq!(n.paste("vpn"), Some(Out::Search));
    assert_eq!(n.row.search.text(), "vpnwire");

    n.key(&alt('d' as u32));
    let typed_from = n
        .focused_edit()
        .map(|e| e.text().to_string())
        .expect("the address edits");
    let al = addressbar::field_layout(&n.row.crumbs.edit, l.address, &ctx.theme.controls());
    let t = al.combo.text;
    let (out, _) = n.pointer(&middle(t.x + 1, t.y + t.height / 2), &l, &ctx);
    assert_eq!(out, Some(Out::Redraw));
    assert!(crate::keys::take_clipboard().paste_primary);
    assert_eq!(n.paste("x"), Some(Out::Redraw));
    assert_eq!(
        n.focused_edit().map(|e| e.text().to_string()),
        Some(format!("x{typed_from}"))
    );
}

#[test]
fn a_shift_press_selects_from_the_caret_in_the_search_and_the_address() {
    let ctx = ctx();
    let mut n = nav();
    let l = n.layout(&ctx);
    let press = |n: &mut Nav, (x, y), shift| {
        let press = PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Mods {
                shift,
                ..Mods::default()
            },
        };
        n.pointer(&press, &l, &ctx);
        let e = n.focused_edit().expect("a field has the keyboard");
        (e.selected_text().to_string(), e.text().to_string())
    };
    n.key(&ctrl('e'));
    for ch in "wire".chars() {
        n.key(&typed(ch));
    }
    let f = l.search;
    let (start, end) = ((f.x + 1, f.y + 9), (f.x + f.width / 2, f.y + 9));
    assert_eq!(press(&mut n, start, false).0, "");
    assert_eq!(press(&mut n, end, true).0, "wire");

    n.key(&alt('d' as u32));
    let al = addressbar::field_layout(&n.row.crumbs.edit, l.address, &ctx.theme.controls());
    let t = al.combo.text;
    let (start, end) = ((t.x + 1, t.y + 5), (t.right() - 2, t.y + 5));
    assert_eq!(press(&mut n, start, false).0, "");
    let (picked, text) = press(&mut n, end, true);
    assert_eq!(picked, text);
}
