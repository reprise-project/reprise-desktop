use super::*;

const FOLDER_SIZE: (i32, i32) = (361, 424);

const FOLDER_STRIP_Y: i32 = 8;

const FOLDER_PAGE_TOP: i32 = 28;

const FOLDER_PAGE_BOTTOM: i32 = 387;

const FOLDER_PAGE_LEFT: i32 = 6;

const FOLDER_PAGE_RIGHT: i32 = 354;

const FOLDER_OK_X: i32 = 118;

const FOLDER_CANCEL_X: i32 = 199;

const FOLDER_APPLY_X: i32 = 280;

const FOLDER_BUTTON_Y: i32 = 394;

fn folder_page(id: &'static str) -> Form {
    Form::new(vec![
        Item::new(
            "label",
            Rect::new(20, 50, 100, 13),
            Control::Label { text: "Type:".into(), enabled: true, align: Align::Left },
        ),
        Item::new(
            id,
            Rect::new(20, 70, 13, 13),
            Control::Check {
                label: "&Read-only".into(),
                checked: false,
                enabled: true,
                mixed: None,
            },
        ),
        Item::new(
            "adv",
            Rect::new(250, 70, BUTTON_W, BUTTON_H),
            Control::Button { label: "Ad&vanced...".into(), enabled: true, default: false },
        ),
    ])
}

fn folder_sheet() -> PropSheet {
    PropSheet::new(
        &["General", "Sharing", "Customize"],
        vec![folder_page("ro"), folder_page("share"), folder_page("custom")],
        FOLDER_SIZE,
    )
}

#[test]
fn a_sheet_of_any_size_keeps_its_margins_and_its_button_row() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let folder = [FOLDER_OK_X, FOLDER_CANCEL_X, FOLDER_APPLY_X];
    for (size, page, button_xs, button_y) in [
        ((338, 376), Rect::new(6, 28, 326, 312), [95, 176, 257], 346),
        ((361, 292), Rect::new(6, 28, 349, 228), [118, 199, 280], 262),
        ((398, 424), Rect::new(6, 28, 386, 360), [155, 236, 317], 394),
        (FOLDER_SIZE, Rect::new(6, 28, 349, 360), folder, FOLDER_BUTTON_Y),
    ] {
        let mut s = folder_sheet();
        s.size = size;
        let l = s.layout(&text, px);
        assert_eq!(l.page, page, "{size:?}");
        let buttons = button_xs.map(|x| Rect::new(x, button_y, BUTTON_W, BUTTON_H));
        assert_eq!([l.ok, l.cancel, l.apply], buttons, "{size:?}");
        assert_eq!(l.strip, (6, 8), "{size:?}");
        let open = l.tabs[0];
        assert_eq!((open.x, open.y, open.bottom()), (page.x, 8, page.y), "{size:?}: the open tab");
    }
}

#[test]
fn tab_runs_off_the_page_onto_the_buttons_and_back() {
    let mut s = folder_sheet();
    let tab = |s: &mut PropSheet, back| s.key(form::Key::Tab { back }, None);
    let focus_id = |s: &PropSheet| s.open().focus().map(|i| s.open().items[i].id);
    s.open_mut().focus_id("adv");
    assert_eq!(tab(&mut s, false), Event::Redraw);
    assert_eq!(focus_id(&s), Some(OK));
    assert_eq!(s.key(form::Key::Enter, None), Event::Ok);
    assert_eq!(s.key(form::Key::Space, None), Event::Ok);
    assert_eq!(tab(&mut s, true), Event::Redraw);
    assert_eq!(focus_id(&s), Some("adv"));
    // A greyed Apply is not a tab stop.
    tab(&mut s, false);
    tab(&mut s, false);
    assert_eq!(focus_id(&s), Some(CANCEL));
    assert_eq!(s.key(form::Key::Enter, None), Event::Cancel);
    tab(&mut s, false);
    assert!(s.tabs.focused, "skipped the greyed Apply onto the strip");
    assert_eq!(focus_id(&s), None, "the page holds no focus meanwhile");
    tab(&mut s, false);
    assert!(!s.tabs.focused);
    assert_eq!(focus_id(&s), Some("ro"));
    s.set_apply_enabled(true);
    s.open_mut().focus_id("adv");
    tab(&mut s, false);
    tab(&mut s, false);
    tab(&mut s, false);
    assert_eq!(focus_id(&s), Some(APPLY));
    assert_eq!(s.key(form::Key::Enter, None), Event::Apply);
}

#[test]
fn greying_the_focused_apply_hands_the_focus_to_ok() {
    use crate::access::{ROOT, Tree, accesskit::Role};
    let text = TextRenderer::load(&FontConfig::default());
    let mut s = folder_sheet();
    let focus_id = |s: &PropSheet| s.open().focus().map(|i| s.open().items[i].id);
    s.set_apply_enabled(true);
    s.open_mut().focus_id(APPLY);
    s.set_apply_enabled(false);
    assert_eq!(focus_id(&s), Some(OK));
    let mut tree = Tree::window("T", s.size);
    let (_, focus) = s.access(&mut tree, ROOT, &text, 11);
    assert_eq!(focus, tree.find(Role::DefaultButton, "OK"));
    s.open_mut().focus_id("ro");
    s.set_apply_enabled(true);
    s.set_apply_enabled(false);
    assert_eq!(focus_id(&s), Some("ro"), "a focus elsewhere stays put");
}

#[test]
fn the_sheet_buttons_hang_under_the_sheet_outside_the_page_panel() {
    use crate::access::{ROOT, Tree, accesskit::Role};
    let text = TextRenderer::load(&FontConfig::default());
    let mut s = folder_sheet();
    s.set_apply_enabled(true);
    let mut tree = Tree::window("T", s.size);
    let (panel, _) = s.access(&mut tree, ROOT, &text, 11);
    let children = |id| tree.get(id).unwrap().children().to_vec();
    for (role, name) in
        [(Role::DefaultButton, "OK"), (Role::Button, "Cancel"), (Role::Button, "Apply")]
    {
        let b = tree.find(role, name).expect(name);
        assert!(children(ROOT).contains(&b), "{name} is the sheet's");
        assert!(!children(panel).contains(&b), "{name} is not the page's");
    }
}

#[test]
fn arrows_on_the_sheet_buttons_move_between_them() {
    let mut s = folder_sheet();
    let focus_id = |s: &PropSheet| s.open().focus().map(|i| s.open().items[i].id);
    s.open_mut().focus_id(OK);
    assert_eq!(s.key(form::Key::Right, None), Event::Redraw);
    assert_eq!(focus_id(&s), Some(CANCEL), "Right moves from OK to Cancel");
    assert_eq!(s.key(form::Key::Right, None), Event::None);
    assert_eq!(focus_id(&s), Some(CANCEL), "a greyed Apply is passed over");
    assert_eq!(s.key(form::Key::Enter, None), Event::Cancel);
    assert_eq!(s.key(form::Key::Left, None), Event::Redraw);
    assert_eq!(focus_id(&s), Some(OK), "Left moves back to OK");
    assert!(!s.tabs.focused, "the strip keeps out of it");
}

#[test]
fn alt_a_presses_apply_only_when_it_is_live() {
    let mut s = folder_sheet();
    assert_eq!(s.key(form::Key::Char('a'), None), Event::None);
    s.set_apply_enabled(true);
    assert_eq!(s.key(form::Key::Char('A'), None), Event::Apply);
    assert_eq!(s.key(form::Key::Char('a'), None), Event::Apply);
    // A letter the page wants still goes to the page: "&Read-only".
    assert_eq!(s.key(form::Key::Char('r'), None), Event::Page(0, form::Event::Changed("ro")));
    assert_eq!(s.key(form::Key::Char('z'), None), Event::None);
}

#[test]
fn draws_the_folder_sheets_frames_and_buttons() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let s = folder_sheet();
    let mut c = Canvas::new(FOLDER_SIZE.0 as u32, FOLDER_SIZE.1 as u32);
    c.fill_rect(c.bounds(), cs.button_face);
    draw(&mut c, &text, &classic_paint(cs, 1), &s, false, px);
    assert_eq!(c.get(FOLDER_PAGE_LEFT, FOLDER_PAGE_TOP + 40), cs.button_hilight.argb());
    assert_eq!(c.get(FOLDER_PAGE_RIGHT, FOLDER_PAGE_TOP + 40), cs.button_dk_shadow.argb());
    assert_eq!(c.get(FOLDER_PAGE_LEFT + 40, FOLDER_PAGE_BOTTOM), cs.button_dk_shadow.argb());
    assert_eq!(c.get(FOLDER_PAGE_LEFT, FOLDER_STRIP_Y + 12), cs.button_hilight.argb());
    assert_eq!(c.get(FOLDER_PAGE_RIGHT - 20, FOLDER_PAGE_TOP), cs.button_hilight.argb());
    assert_eq!(c.get(FOLDER_OK_X, FOLDER_BUTTON_Y), cs.button_text.argb());
    assert_eq!(c.get(FOLDER_CANCEL_X, FOLDER_BUTTON_Y), cs.button_hilight.argb());
    assert_eq!(c.get(FOLDER_APPLY_X, FOLDER_BUTTON_Y), cs.button_hilight.argb());
    assert_eq!(c.get(FOLDER_APPLY_X + BUTTON_W - 1, FOLDER_BUTTON_Y), cs.button_dk_shadow.argb());
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_propsheet_folder() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let mut s = folder_sheet();
    s.set_apply_enabled(true);
    let (w, h) = s.size;
    let mut c = Canvas::new(w as u32, h as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    draw(&mut c, &text, &classic_paint(&theme.colors, 1), &s, true, theme.fonts.size_px);
    crate::raster::write_preview(&c, "propsheet-folder.png");
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_propsheet() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let s = preview_sheet();
    let (w, h) = s.size;
    let mut c = Canvas::new(w as u32, h as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    draw(&mut c, &text, &classic_paint(&theme.colors, 1), &s, true, theme.fonts.size_px);
    crate::raster::write_preview(&c, "propsheet.png");
}

fn preview_sheet() -> PropSheet {
    let page = Form::new(vec![
        Item::new(
            "device_group",
            Rect::new(14, 40, 321, 60),
            Control::Group { title: "Device volume".into(), enabled: true },
        ),
        Item::new(
            "volume",
            Rect::new(28, 62, 180, crate::trackbar::HEIGHT),
            Control::TrackBar(crate::trackbar::TrackBar::new(10, 6)),
        ),
        Item::new(
            "mute",
            Rect::new(224, 66, 13, 13),
            Control::Check { label: "&Mute".into(), checked: false, enabled: true, mixed: None },
        ),
        Item::new(
            "hint",
            Rect::new(14, 112, 321, 14),
            Control::Label {
                text: "Move the slider to set the speaker volume.".into(),
                enabled: true,
                align: Align::Left,
            },
        ),
    ]);
    let blank = Form::new(vec![]);
    PropSheet::new(&["Volume", "Sounds", "Audio"], vec![page, blank.clone(), blank], (361, 292))
}
