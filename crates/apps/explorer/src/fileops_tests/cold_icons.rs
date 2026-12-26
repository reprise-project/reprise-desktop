//! The boxes, menus, sheet picks and preview on a theme of cold SVG icons: each wears blank
//! stand-ins, then its icons once they land off the loop, and a name that decodes at no size
//! gives way to the next.

use super::*;
use crate::live::tests::{land_until, mid, svg_theme};
use reprisebus::testsession::TestDir as _;
use reprisekit::controls::filesheet;
use reprisekit::controls::form::{Control, Form};
use reprisekit::controls::menu::MenuItem;

const DRAWN: u32 = 0xff20_40c0;
const OTHER: u32 = 0xff40_c020;
const THIRD: u32 = 0xffc0_4020;

fn picture(form: &Form, id: &str) -> Option<u32> {
    match form.control(id) {
        Some(Control::Picture { canvas, .. }) => mid(canvas),
        _ => None,
    }
}

fn confirm_icon(ex: &Explorer) -> Option<u32> {
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => mid(&c.icon.icon()),
        _ => None,
    }
}

fn explorer_in(dir: &Path, ctx: &mut repriseapp::Ctx) -> Explorer {
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.to_path_buf()), ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::empty());
    ex
}

fn app_with_icon(name: &str, id: &str, icon: &str) -> AppEntry {
    AppEntry { icon: Some(icon.into()), ..app(name, id, &["text/plain"]) }
}

#[test]
fn a_boxs_cold_icon_lands_and_a_broken_name_gives_way() {
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    let mut ctx = test_ctx();
    let drawn =
        [("dialog-warning", DRAWN), ("system-file-manager", OTHER), ("document-properties", THIRD)];
    ctx.icons = svg_theme(art.path(), &drawn, &["dialog-error"]);
    let mut ex = explorer_in(dir.path(), &mut ctx);

    ex.message_box("Explorer", "Cannot.", &mut ctx);
    assert_eq!(mid(&ex.error_icon()), Some(0), "the error box's stand-in");
    land_until(&mut ex, &mut ctx, |ex| mid(&ex.error_icon()) == Some(DRAWN));
    assert_eq!(mid(&ex.error_icon()), Some(DRAWN));

    ex.take_up();
    ex.about_box(&mut ctx);
    let about = |ex: &Explorer| match ex.dialog() {
        Some(Dialog::About(form, _)) => picture(form, "icon"),
        _ => None,
    };
    assert_eq!(about(&ex), Some(0), "About's stand-in");
    land_until(&mut ex, &mut ctx, |ex| about(ex) == Some(OTHER));
    assert_eq!(about(&ex), Some(OTHER));

    ex.take_up();
    ex.advanced_attributes(filesheet::Subject::File, None, &mut ctx);
    let advanced = |ex: &Explorer| match ex.dialog() {
        Some(Dialog::Advanced { form, .. }) => picture(form, "icon"),
        _ => None,
    };
    assert_eq!(advanced(&ex), Some(0), "Advanced Attributes' stand-in");
    land_until(&mut ex, &mut ctx, |ex| advanced(ex) == Some(THIRD));
    assert_eq!(advanced(&ex), Some(THIRD));
}

#[test]
fn the_delete_prompt_wears_a_stand_in_and_a_broken_entry_icon_gives_way() {
    let _guard = lock(&TRASH_ENV);
    let (listed, art, dir) = (tempfile::tempdir(), tempfile::tempdir(), tempfile::tempdir());
    let (listed, art) = (listed.expect("a temp dir"), art.expect("a temp dir"));
    let dir = dir.expect("a temp dir");
    // No glob knows the name, so the file wears text-x-generic and no parent type's icon.
    dir.file("notes.zzq", "x");
    let mut ctx = test_ctx();
    ctx.icons = svg_theme(listed.path(), &[("text-x-generic", OTHER)], &[]);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    land_until(&mut ex, &mut ctx, |ex| {
        let icon = ex.sv.entries.first().and_then(|e| e.icon48.as_deref().cloned());
        mid(&icon) == Some(OTHER)
    });
    ctx.icons = svg_theme(art.path(), &[("user-trash-full", DRAWN)], &["text-x-generic"]);

    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: true }, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert_eq!(confirm_icon(&ex), Some(0), "the prompt's stand-in");
    land_until(&mut ex, &mut ctx, |ex| confirm_icon(ex) == Some(DRAWN));
    assert_eq!(confirm_icon(&ex), Some(DRAWN));
}

#[test]
fn the_replace_prompt_wears_its_cold_icons_once_they_land() {
    // The files' first pick decodes at no size and gives way to their type's next name.
    let (art, t) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, t) = (art.expect("a temp dir"), t.expect("a temp dir"));
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for (d, text) in [(&src, "x"), (&dest, "old")] {
        d.file("a.pdf", text);
    }
    let mut ctx = test_ctx();
    let drawn = [("folder", DRAWN), ("gnome-mime-application-pdf", OTHER)];
    ctx.icons = svg_theme(art.path(), &drawn, &["application-pdf"]);
    let mut ex = explorer_in(&dest, &mut ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:application/pdf:*.pdf\n"]));
    ex.put_all(&[src.join("a.pdf")], &dest, DropOp::Copy, false, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    let worn = |ex: &Explorer| match ex.dialog() {
        Some(Dialog::Replace(r)) => match &r.fields.subject {
            replacebox::Subject::File { existing, incoming } => {
                [mid(&r.fields.icon), mid(&existing.icon), mid(&incoming.icon)]
            }
            replacebox::Subject::Folder(_) => panic!("a file clash shows both files"),
        },
        _ => [None; 3],
    };
    assert_eq!(worn(&ex), [Some(0); 3], "stand-ins");
    let want = [Some(DRAWN), Some(OTHER), Some(OTHER)];
    land_until(&mut ex, &mut ctx, |ex| worn(ex) == want);
    assert_eq!(worn(&ex), want);
}

#[test]
fn the_chooser_wears_its_cold_icons_once_they_land() {
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    let path = dir.file("a.txt", "1");
    let mut ctx = test_ctx();
    let drawn = [("system-run", DRAWN), ("editor-icon", OTHER)];
    ctx.icons = svg_theme(art.path(), &drawn, &["viewer-icon"]);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    ex.app_index = vec![
        app_with_icon("Editor", "editor", "editor-icon"),
        app_with_icon("Viewer", "viewer", "viewer-icon"),
    ]
    .into();
    ex.choose_program_for(&path, None, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    let worn = |ex: &Explorer| match ex.dialog() {
        Some(Dialog::ChooseProgram(c)) => {
            let rows = (c.ow.list.rows.iter()).zip(&c.row_icons);
            let named = rows.filter_map(|(r, i)| {
                let name = reprisekit::controls::openwith::icon_name(r)?;
                name.ends_with("-icon").then(|| (name.to_string(), mid(i)))
            });
            let mut named: Vec<_> = named.collect();
            named.sort();
            (mid(&c.icon), named)
        }
        _ => (None, Vec::new()),
    };
    let named = |editor, viewer| {
        vec![("editor-icon".to_string(), editor), ("viewer-icon".to_string(), viewer)]
    };
    assert_eq!(worn(&ex), (Some(0), named(Some(0), Some(0))), "stand-ins");
    let want = (Some(DRAWN), named(Some(OTHER), None));
    land_until(&mut ex, &mut ctx, |ex| worn(ex) == want);
    assert_eq!(worn(&ex), want);
}

#[test]
fn the_item_menus_rows_wear_their_cold_icons_once_they_land() {
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    dir.file("a.txt", "1");
    let mut ctx = test_ctx();
    let drawn = [("editor-icon", DRAWN), ("application-zip", OTHER)];
    ctx.icons = svg_theme(art.path(), &drawn, &["viewer-icon", "internet-mail"]);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    ex.app_index = vec![
        app_with_icon("Editor", "editor", "editor-icon"),
        app_with_icon("Viewer", "viewer", "viewer-icon"),
    ]
    .into();
    wake_until(&mut ex, &mut ctx, |ex| !ex.items.is_empty());
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    ex.entry_menu_at(0, (10, 10), &mut ctx, false);
    let worn = |ex: &Explorer| -> Vec<(String, Option<u32>)> {
        let t = ex.popup.as_ref().expect("the menu is up").tree();
        let subs = (0..t.items().len()).filter_map(|r| t.child(r));
        (subs.flat_map(|sub| sub.items().iter()))
            .filter_map(|i| match i {
                MenuItem::Entry { label, icon, .. } if ROWS.contains(&label.as_str()) => {
                    Some((label.clone(), mid(icon)))
                }
                _ => None,
            })
            .collect()
    };
    let rows = |icons: [Option<u32>; 4]| -> Vec<(String, Option<u32>)> {
        ROWS.iter().map(|l| l.to_string()).zip(icons).collect()
    };
    assert_eq!(worn(&ex), rows([Some(0); 4]), "stand-ins");
    let want = rows([Some(DRAWN), None, Some(OTHER), None]);
    land_until(&mut ex, &mut ctx, |ex| worn(ex) == want);
    assert_eq!(worn(&ex), want);
}

#[test]
fn at_200_percent_text_the_item_menus_row_icons_are_32_px() {
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    dir.file("a.txt", "1");
    let mut ctx = test_ctx();
    ctx.theme = ctx.theme.with_text_size(200);
    ctx.icons = svg_theme(art.path(), &[("editor-icon", DRAWN)], &[]);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    ex.app_index = vec![app_with_icon("Editor", "editor", "editor-icon")].into();
    wake_until(&mut ex, &mut ctx, |ex| !ex.items.is_empty());
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    ex.entry_menu_at(0, (10, 10), &mut ctx, false);
    let editor = |ex: &Explorer| -> Option<(u32, u32, Option<u32>)> {
        let t = ex.popup.as_ref().expect("the menu is up").tree();
        let subs = (0..t.items().len()).filter_map(|r| t.child(r));
        (subs.flat_map(|sub| sub.items().iter())).find_map(|i| match i {
            MenuItem::Entry { label, icon: Some(ic), .. } if label == "Editor" => {
                Some((ic.width, ic.height, mid(&Some(ic.clone()))))
            }
            _ => None,
        })
    };
    assert_eq!(editor(&ex), Some((32, 32, Some(0))), "a 32 px stand-in");
    land_until(&mut ex, &mut ctx, |ex| editor(ex).is_some_and(|e| e.2 == Some(DRAWN)));
    assert_eq!(editor(&ex), Some((32, 32, Some(DRAWN))));
}

#[test]
fn the_mail_rows_wear_the_first_mail_icon_the_theme_carries() {
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    dir.file("a.txt", "1");
    let breeze = art.folder("breeze/scalable/places");
    let index = "[Icon Theme]\nName=breeze\nDirectories=scalable/places\n\n[scalable/places]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";
    art.file("breeze/index.theme", index);
    let rect = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"#00ff00\"/></svg>";
    breeze.file("mail-send.svg", rect);
    let mut ctx = test_ctx();
    let drawn = [("mail-forward", DRAWN), ("internet-mail", OTHER)];
    ctx.icons = svg_theme(art.path(), &drawn, &[]);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| !ex.items.is_empty());
    ex.sv.selection.set_only(Some(0));
    ex.refresh_chrome(&mut ctx);
    ex.entry_menu_at(0, (10, 10), &mut ctx, false);
    let worn = |ex: &Explorer| -> (Option<u32>, Option<u32>) {
        let pane = (ex.taskpane.sections.iter())
            .filter_map(|s| match &s.body {
                reprisekit::controls::taskpane::Body::Links(rows) => Some(rows),
                reprisekit::controls::taskpane::Body::Lines(_) => None,
            })
            .flatten()
            .find(|r| r.text == "E-mail this file")
            .expect("the pane's mail row");
        let t = ex.popup.as_ref().expect("the menu is up").tree();
        let subs = (0..t.items().len()).filter_map(|r| t.child(r));
        let menu = (subs.flat_map(|sub| sub.items().iter())).find_map(|i| match i {
            MenuItem::Entry { label, icon, .. } if label == "Mail Recipient" => Some(mid(icon)),
            _ => None,
        });
        (mid(&pane.icon), menu.expect("the Mail Recipient row"))
    };
    let want = (Some(DRAWN), Some(DRAWN));
    land_until(&mut ex, &mut ctx, |ex| worn(ex) == want);
    assert_eq!(worn(&ex), want, "mail-forward on both rows");
}

/// The Open With and Send To rows [`the_item_menus_rows_wear_their_cold_icons_once_they_land`]
/// looks at, in the menu's order.
const ROWS: [&str; 4] = ["Editor", "Viewer", "Compressed (zipped) Folder", "Mail Recipient"];

#[test]
fn a_sheets_picks_wear_their_cold_icons_once_they_land_and_a_broken_one_gives_way() {
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    let music = dir.folder("music");
    let notes = dir.file("notes.txt", "x");
    let mut ctx = test_ctx();
    let drawn = [
        ("folder", DRAWN),
        ("folder-music", OTHER),
        ("editor-icon", DRAWN),
        ("viewer-icon", THIRD),
    ];
    let broken = ["folder-pictures", "player-icon"];
    ctx.icons = svg_theme(art.path(), &drawn, &broken);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    ex.open_properties(&music, "music", "music", &mut ctx);
    land_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let worn = |ex: &Explorer, id: &str| {
        let p = ex.props.as_ref().expect("the sheet is up");
        (p.sheet.pages.iter()).find_map(|page| page.item(id).map(|_| picture(page, id)))
    };
    let custom = |ex: &Explorer| {
        [filesheet::CUSTOM_ICON, filesheet::CUSTOM_PREVIEW].map(|id| worn(ex, id).flatten())
    };

    ex.icon_chosen(Some("folder-music".into()), &mut ctx);
    assert_eq!(custom(&ex), [Some(0); 2], "stand-ins");
    land_until(&mut ex, &mut ctx, |ex| custom(ex) == [Some(OTHER); 2]);
    assert_eq!(custom(&ex), [Some(OTHER); 2]);
    ex.icon_chosen(Some("folder-pictures".into()), &mut ctx);
    land_until(&mut ex, &mut ctx, |ex| custom(ex) == [Some(DRAWN); 2]);
    assert_eq!(custom(&ex), [Some(DRAWN); 2], "the standard folder");

    ex.props = None;
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n"]));
    ex.app_index = vec![app_with_icon("Editor", "editor", "editor-icon")].into();
    ex.open_properties(&notes, "notes.txt", "notes.txt", &mut ctx);
    land_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    assert_eq!(worn(&ex, "opens_icon"), Some(Some(DRAWN)), "Editor's");
    let sheet = ex.props.as_ref().expect("the sheet").id;
    ex.props_set_opens_with(sheet, "Viewer".into(), Some("viewer-icon".into()), &mut ctx);
    assert_eq!(worn(&ex, "opens_icon"), Some(Some(0)), "a stand-in");
    land_until(&mut ex, &mut ctx, |ex| worn(ex, "opens_icon") == Some(Some(THIRD)));
    assert_eq!(worn(&ex, "opens_icon"), Some(Some(THIRD)));
    ex.props_set_opens_with(sheet, "Player".into(), Some("player-icon".into()), &mut ctx);
    land_until(&mut ex, &mut ctx, |ex| worn(ex, "opens_icon") == Some(None));
    assert_eq!(worn(&ex, "opens_icon"), Some(None), "a broken icon leaves none");
}

#[test]
fn an_open_sheet_and_an_open_list_of_programs_draw_their_icons_again_at_a_new_size() {
    use repriseapp::{App as _, Event, Extended as _};
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    let notes = dir.file("notes.txt", "x");
    let mut ctx = test_ctx();
    ctx.icons = svg_theme(art.path(), &[("text-plain", DRAWN), ("editor-icon", OTHER)], &[]);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n"]));
    ex.app_index = vec![app_with_icon("Editor", "editor", "editor-icon")].into();
    ex.open_properties(&notes, "notes.txt", "notes.txt", &mut ctx);
    land_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    ex.choose_program_for(&notes, None, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());

    // Each icon's side, scale and colour.
    type Worn = Option<(u32, i32, Option<u32>)>;
    let seen = |c: &Option<Canvas>| c.as_ref().map(|c| (c.width, c.scale(), mid(&Some(c.clone()))));
    let sheet = |ex: &Explorer, id: &str| -> Worn {
        match ex.props.as_ref()?.sheet.pages[0].item(id).map(|i| &i.control) {
            Some(Control::Picture { canvas, .. }) => seen(canvas),
            _ => None,
        }
    };
    let row = |ex: &Explorer| -> Worn {
        let Some(Dialog::ChooseProgram(c)) = ex.dialog() else { return None };
        let at = |r| reprisekit::controls::openwith::icon_name(r) == Some("editor-icon");
        seen(&c.row_icons[c.ow.list.rows.iter().position(at)?])
    };
    let start = crate::Start::at(Place::Home);
    let mut app = crate::Lazy { start, inner: Some(ex), units: reprisekit::theme::TextUnits::ONE };
    for (text, scale) in [(200, 1), (200, 2), (100, 1)] {
        ctx.text_size = text;
        ctx.theme = Theme::default().with_text_size(text);
        ctx.icons.set_scale(scale);
        let side = |px: i32| ctx.theme.text.icon(px) as u32;
        let own = Some((side(filesheet::ICON_PX), scale, Some(DRAWN)));
        let opens = Some((side(filesheet::APP_ICON_PX), scale, Some(OTHER)));
        let px = reprisekit::controls::grouplist::icon_px(ctx.theme.text) as u32;
        let listed = Some((px, scale, Some(OTHER)));
        app.follow_scale(crate::PROPS, scale, &mut ctx);
        let win = app.inner.as_ref().expect("the window").dialog_win();
        app.event(win, Event::Resized, &mut ctx);
        let ex = app.inner.as_mut().expect("the window");
        let done = |ex: &Explorer| {
            (sheet(ex, "icon"), sheet(ex, "opens_icon"), row(ex)) == (own, opens, listed)
        };
        land_until(ex, &mut ctx, done);
    }
}

#[test]
fn the_preview_card_wears_its_cold_icon_once_it_lands() {
    // The view drew no 48 px icon for the entry, and the first pick decodes at no size.
    let (art, dir) = (tempfile::tempdir(), tempfile::tempdir());
    let (art, dir) = (art.expect("a temp dir"), dir.expect("a temp dir"));
    dir.file("a.pdf", "x");
    let mut ctx = test_ctx();
    ctx.icons =
        svg_theme(art.path(), &[("gnome-mime-application-pdf", DRAWN)], &["application-pdf"]);
    let mut ex = explorer_in(dir.path(), &mut ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:application/pdf:*.pdf\n"]));
    wake_until(&mut ex, &mut ctx, |ex| !ex.sv.entries.is_empty());
    ex.sv.entries[0].icon48 = None;
    ex.sv.selection.set_only(Some(0));
    ex.toggle_preview(&mut ctx);
    let worn = |ex: &Explorer| {
        let icon = ex.preview.as_ref().expect("the preview is up").qv.icon.clone();
        mid(&icon.map(|c| (*c).clone()))
    };
    assert_eq!(worn(&ex), Some(0), "a stand-in");
    land_until(&mut ex, &mut ctx, |ex| worn(ex) == Some(DRAWN));
    assert_eq!(worn(&ex), Some(DRAWN));
}
