use super::*;

#[test]
fn restore_defaults_sits_under_the_pages_left_edge_on_the_button_row() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let mut s = list_sheet();
    s.tabs.open = 1;
    s.set_restore(1, true);
    let l = s.layout(&text, px);
    let at = Rect::new(l.page.x, l.ok.y, RESTORE_W, BUTTON_H);
    assert_eq!(at, Rect::new(152, 394, 96, 23));
    assert_eq!(s.pages[1].item(RESTORE).unwrap().rect, at);
    assert!(at.right() < l.ok.x, "clear of OK");
    assert!(s.pages[0].item(RESTORE).is_none(), "only the page given it");
    let order: Vec<&str> = s.pages[1].items.iter().map(|it| it.id).collect();
    assert_eq!(order, ["check", RESTORE, OK, CANCEL, APPLY], "before OK");

    s.pages[1].set_enabled(RESTORE, false);
    s.set_page(1, check_page("Effects"));
    let kept = s.pages[1].item(RESTORE).map(|it| it.control.clone());
    assert!(
        matches!(kept, Some(Control::Button { enabled: false, .. })),
        "a rebuilt page keeps it, greyed as it was"
    );
    s.resize((s.size.0 + 100, s.size.1 + 60));
    let r = s.pages[1].item(RESTORE).unwrap().rect;
    assert_eq!((r.x, r.y), (at.x, at.y + 60), "it rides the row down");

    s.open_mut().focus_id(OK);
    s.set_restore(1, false);
    assert!(s.pages[1].item(RESTORE).is_none());
    let focused = s.open().focus().map(|i| s.open().items[i].id);
    assert_eq!(focused, Some(OK), "the focus stays on OK");
}

#[test]
fn restore_defaults_holds_d_only_where_the_page_leaves_it_free() {
    let held = |s: &PropSheet, i: usize| s.pages[i].item(RESTORE).unwrap().access_letter();
    let label = |s: &PropSheet, i: usize| match &s.pages[i].item(RESTORE).unwrap().control {
        Control::Button { label, .. } => label.clone(),
        _ => unreachable!(),
    };
    let mut s = list_sheet();
    s.set_page(1, check_page("&Delay"));
    s.set_restore(0, true);
    s.set_restore(1, true);
    assert_eq!(held(&s, 0), Some('d'));
    assert_eq!(
        s.key(form::Key::Access('d'), None),
        Event::Page(0, form::Event::Pressed(RESTORE))
    );
    assert_eq!(held(&s, 1), None, "the page's own D stays put");
    assert_eq!(label(&s, 1), "Restore Defaults");
    assert_eq!(s.pages[1].item("check").unwrap().access_letter(), Some('d'));

    s.pages[1].set_enabled("check", false);
    s.set_restore(1, true);
    assert_eq!(held(&s, 1), None, "a greyed D is still the page's");
    s.set_page(1, check_page("Effects"));
    assert_eq!(held(&s, 1), Some('d'), "a rebuilt page without D frees it");

    s.set_row(true, &Theme::default().controls());
    assert_eq!(
        (held(&s, 0), held(&s, 1)),
        (None, None),
        "the nav row's Alt+D edits the address"
    );
    s.set_row(false, &Theme::default().controls());
    assert_eq!(held(&s, 0), Some('d'));
}

#[test]
fn pressing_restore_defaults_is_the_pages_press() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let mut s = list_sheet();
    s.tabs.open = 2;
    s.set_restore(2, true);
    let r = s.pages[2].item(RESTORE).unwrap().rect;
    let hit = s.hit(r.x + 5, r.y + 5, &text, px);
    assert_eq!(s.click(hit), Event::Redraw, "the button goes down");
    assert_eq!(s.release(), Event::Page(2, form::Event::Pressed(RESTORE)));
    s.open_mut().focus_id(RESTORE);
    assert_eq!(
        s.key(form::Key::Enter, None),
        Event::Page(2, form::Event::Pressed(RESTORE)),
        "Enter on it"
    );
}

#[test]
fn restore_defaults_draws_in_every_look() {
    use crate::interface::Interface;
    let mut hashes = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        let mut s = list_sheet();
        s.fit_list(&TextRenderer::load(&theme.fonts), theme.fonts.size_px);
        let plain = drawn(&s, &theme);
        s.set_restore(0, true);
        let c = drawn(&s, &theme);
        let r = s.pages[0].item(RESTORE).unwrap().rect;
        let mut changed = false;
        for y in 0..s.size.1 {
            for x in 0..s.size.0 {
                let inside = r.contains(x, y);
                if !inside {
                    assert_eq!(c.get(x, y), plain.get(x, y), "{i:?}: ({x}, {y})");
                    continue;
                }
                changed |= c.get(x, y) != plain.get(x, y);
            }
        }
        assert!(changed, "{i:?}: the button is drawn");
        hashes.push((format!("{i:?}"), crate::pins::fnv_in(&c, r)));
    }
    crate::pins::check("controls/restore_defaults", &hashes);
}
