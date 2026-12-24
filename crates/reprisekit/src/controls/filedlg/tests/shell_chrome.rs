use super::*;
use crate::controls::breadcrumb;
use crate::controls::filedlg::chrome::Menu;
use crate::controls::navrow;
use crate::interface::Interface;

const HOME: FolderId = 10;
const DOCS: FolderId = 11;
const ROOT: FolderId = 20;
const DISK: FolderId = 21;
const WORK: FolderId = 12;

fn glass_theme(mode: crate::glass::Mode) -> Theme {
    let g = crate::glass::Settings {
        mode,
        ..Default::default()
    };
    crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g)
}

fn crumb(id: FolderId, label: &str, depth: usize) -> Crumb {
    Crumb {
        id,
        label: label.into(),
        depth,
        icon: None,
    }
}

/// Documents under Home, with Computer and its disk after them, as Look in lists them.
fn docs(entries: Vec<shellview::Entry>) -> Folder {
    Folder {
        id: DOCS,
        parent: Some(HOME),
        crumbs: vec![
            crumb(HOME, "Home", 0),
            crumb(DOCS, "Documents", 1),
            crumb(ROOT, "Computer", 0),
            crumb(DISK, "Disk", 1),
        ],
        entries,
    }
}

fn work() -> Folder {
    Folder {
        id: WORK,
        parent: Some(DOCS),
        crumbs: vec![
            crumb(HOME, "Home", 0),
            crumb(DOCS, "Documents", 1),
            crumb(WORK, "Work", 2),
        ],
        entries: vec![file("plan.txt")],
    }
}

fn places() -> Vec<Place> {
    let place = |label: &str, pinned| Place {
        label: label.into(),
        icon: None,
        enabled: true,
        pinned,
    };
    vec![
        place("Home", false),
        place("Documents", false),
        place("Computer", false),
        place("Projects", true),
    ]
}

fn dialog(mode: DlgMode) -> FileDlg {
    let mut d = FileDlg::new(
        Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
            mode,
            multiple: mode == DlgMode::Open,
        },
        places(),
    );
    d.set_place_folders(vec![Some(HOME), Some(DOCS), Some(ROOT), Some(30)]);
    d.set_drives(
        Some(2),
        vec![NavDrive {
            label: "Disk".into(),
            icon: None,
            id: DISK,
        }],
    );
    d.set_listing(docs(vec![
        dir("Letters"),
        dir("Music"),
        file("notes.txt"),
        file("Report.txt"),
    ]));
    d
}

/// A Glass dialog at its opening size, drawn once so its layout holds the text's.
fn glass(mode: DlgMode) -> (FileDlg, Theme, TextRenderer) {
    let theme = glass_theme(crate::glass::Mode::Light);
    let text = TextRenderer::load(&theme.fonts);
    let mut d = dialog(mode);
    d.follow_look(&theme.paint());
    shot(&d, &theme, &text, 1);
    (d, theme, text)
}

fn client(d: &FileDlg) -> Rect {
    Rect::new(0, 0, d.client().0, d.client().1)
}

fn shot(d: &FileDlg, theme: &Theme, text: &TextRenderer, s: i32) -> Canvas {
    let (w, h) = d.client();
    let mut c = Canvas::with_scale(w as u32, h as u32, s);
    d.draw(&mut c, text, &theme.paint(), client(d), theme.fonts.size_px);
    c
}

fn parts(d: &FileDlg) -> chrome::Layout {
    d.drawn.5.borrow().clone().expect("drawn")
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

/// Presses and releases at `at` as a host does: the chrome first, then the dialog's own.
fn click(d: &mut FileDlg, text: &TextRenderer, at: (i32, i32)) -> Vec<String> {
    let r = client(d);
    let hit = d.hit(text, 12, r, at.0, at.1);
    let down = match d.press_with(text, 12, r, hit, press_at(at), false) {
        Some(ev) => ev,
        None => d.click_at(r, hit, Mods::default(), at),
    };
    let up = d.release_with(text, 12, r, at.0, at.1);
    vec![format!("{down:?}"), format!("{up:?}")]
}

fn segment(d: &FileDlg, text: &TextRenderer, i: usize) -> breadcrumb::Segment {
    let cm = d.drawn.0.get();
    let l = parts(d);
    let bl = d.chrome.nav.crumbs_layout(&l.nav, text, 12, &cm);
    *bl.segments
        .iter()
        .find(|s| s.crumb == i)
        .expect("a segment")
}

fn key(d: &mut FileDlg, k: form::Key) -> Event {
    let r = client(d);
    d.key(r, k, None, Mods::default())
}

fn typed(d: &mut FileDlg, s: &str) {
    for c in s.chars() {
        key(d, form::Key::Edit(EditKey::Insert(c.to_string())));
    }
}

fn menu_labels(d: &FileDlg) -> Vec<String> {
    let c = d.context.as_ref().expect("a menu");
    d.context_items(c)[0]
        .0
        .iter()
        .map(|it| match it {
            crate::controls::menu::MenuItem::Entry { label, .. } => label.clone(),
            _ => "-".into(),
        })
        .collect()
}

#[test]
fn glass_opens_at_the_shell_client_and_classic_keeps_its_own() {
    let (d, theme, _) = glass(DlgMode::Open);
    assert_eq!(d.client(), SHELL_CLIENT);
    let cm = theme.controls();
    let min = d.min_client();
    assert_eq!(min.0, navrow::min_width(&cm).max(420));
    assert!(
        min.0 <= CLIENT.0 && min.1 <= CLIENT.1,
        "{min:?} fits Classic's client"
    );
    let mut c = dialog(DlgMode::Open);
    c.follow_look(&crate::interfaces::theme_for(Interface::Blue).paint());
    assert_eq!((c.client(), c.min_client()), (CLIENT, CLIENT));
}

#[test]
fn the_chrome_stacks_nav_row_bar_pane_view_and_band() {
    let (d, theme, text) = glass(DlgMode::Open);
    let cm = theme.controls();
    let lay = d.layout(&text, 12, client(&d), &cm);
    let ch = lay.chrome.as_ref().expect("chrome");
    let f = ch.frame;
    assert_eq!(f.nav.y, 0);
    assert_eq!(f.bar.y, f.nav.bottom() + cm.rebar.closing);
    assert_eq!(f.content.y, f.bar.bottom());
    assert_eq!(f.content.bottom(), f.band_y);
    let pane = f.pane.expect("the pane shows");
    assert_eq!(pane.width, 158 + 1);
    assert_eq!(
        lay.shell.frame.x,
        pane.right() - 3,
        "the view's ring hides under the pane"
    );
    assert!(lay.filename.y > f.band_y && lay.filetype.field.y == lay.filename.y);
    assert!(lay.filetype.field.x > lay.filename.right());
    assert_eq!(lay.cancel.right(), d.client().0 - 12);
    assert_eq!(lay.accept.right(), lay.cancel.x - 10);
    assert_eq!(lay.cancel.bottom(), d.client().1 - 10);
    assert!(lay.filename.bottom() < lay.accept.y);
    assert_eq!(lay.lookin.field.width, 0, "no Look in");
}

#[test]
fn the_extra_rows_sit_under_file_name_at_every_text_size() {
    for pct in [100, 200] {
        let theme = glass_theme(crate::glass::Mode::Light).with_form_text(pct);
        let text = TextRenderer::load(&theme.fonts);
        let mut d = dialog(DlgMode::Save);
        d.set_text(theme.text);
        let combo = form::Item::combo(
            "encoding",
            FIELD_X,
            EXTRA_Y,
            field_w(CLIENT.0),
            &["UTF-8", "ANSI"],
            2,
        );
        d.set_extra(form::Form::new(vec![combo]), 29);
        d.follow_look(&theme.paint());
        shot(&d, &theme, &text, 1);
        let px = theme.fonts.size_px;
        let lay = d.layout(&text, px, client(&d), &theme.controls());
        let shifted = d.extra().unwrap().placed_at(d.extra_origin(client(&d)));
        let r = shifted.rect("encoding").unwrap();
        assert_eq!(r.x, lay.filename.x, "{pct}%: under File name");
        assert!(
            r.y > lay.filename.bottom() && r.bottom() < lay.accept.y,
            "{pct}%"
        );
        assert_eq!(d.overflows(&text, px), Vec::new(), "{pct}%");
    }
}

#[test]
fn the_crumbs_are_the_folders_chain_and_a_segment_lists_its_folder() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let labels: Vec<&str> = (d.chrome.nav.crumbs.crumbs.iter())
        .map(|c| c.label.as_str())
        .collect();
    assert_eq!(labels, ["Home", "Documents"]);
    let home = segment(&d, &text, 0);
    let got = click(&mut d, &text, mid(home.button));
    assert_eq!(got[1], format!("{:?}", Event::NeedListing(HOME)));
}

#[test]
fn back_forward_and_the_recent_places_walk_the_history() {
    let (mut d, _, text) = glass(DlgMode::Open);
    d.set_listing(work());
    d.set_listing(folder(40, None, vec![]));
    assert!(d.chrome.nav.buttons.can_back && !d.chrome.nav.buttons.can_forward);
    let back = parts(&d).nav.buttons.back;
    assert_eq!(
        click(&mut d, &text, mid(back))[1],
        format!("{:?}", Event::NeedListing(WORK))
    );
    d.set_listing(work());
    assert!(d.chrome.nav.buttons.can_forward);
    let recent = parts(&d).nav.buttons.recent;
    click(&mut d, &text, mid(recent));
    assert_eq!(d.context.as_ref().and_then(|c| c.menu), Some(Menu::Recent));
    assert_eq!(menu_labels(&d), ["Folder", "Work", "Documents"]);
    let ev = d.jump(-1);
    assert!(matches!(ev, Event::NeedListing(DOCS)));
    d.set_listing(docs(vec![]));
    assert_eq!(
        (d.history.clone(), d.forward.clone()),
        (vec![], vec![40, WORK])
    );
    assert!(matches!(d.jump(2), Event::NeedListing(40)));
    d.set_listing(folder(40, None, vec![]));
    assert_eq!(
        (d.history.clone(), d.forward.clone()),
        (vec![DOCS, WORK], vec![])
    );
}

#[test]
fn the_last_chevron_lists_the_view_and_another_asks_the_host() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let last = segment(&d, &text, 1);
    click(&mut d, &text, mid(last.chevron));
    assert_eq!(
        d.context.as_ref().and_then(|c| c.menu),
        Some(Menu::Chevron(1))
    );
    assert_eq!(menu_labels(&d), ["Letters", "Music"]);
    key(&mut d, form::Key::Escape);
    let first = segment(&d, &text, 0);
    let got = click(&mut d, &text, mid(first.chevron));
    assert_eq!(got[0], format!("{:?}", Event::NeedChevron(HOME)));
    assert_eq!(menu_labels(&d), ["(Empty)"]);
    assert!(
        !d.set_chevron(DOCS, vec![("x".into(), 99)]),
        "not the folder asked about"
    );
    assert!(d.set_chevron(
        HOME,
        vec![("Desktop".into(), 50), ("Documents".into(), DOCS)]
    ));
    assert_eq!(menu_labels(&d), ["Desktop", "Documents"]);
}

/// The host's first folder has id 0: its chevron row and its « row still go there.
#[test]
fn a_chevron_row_and_a_folded_crumb_go_to_the_folder_with_id_zero() {
    const START: FolderId = 0;
    let (mut d, _, text) = glass(DlgMode::Open);
    d.set_listing(Folder {
        id: WORK,
        parent: Some(START),
        crumbs: vec![
            crumb(HOME, "Home", 0),
            crumb(START, "Documents", 1),
            crumb(WORK, "Work", 2),
        ],
        entries: vec![file("plan.txt")],
    });
    shot(&d, &glass_theme(crate::glass::Mode::Light), &text, 1);
    let first = segment(&d, &text, 0);
    click(&mut d, &text, mid(first.chevron));
    assert!(d.set_chevron(HOME, vec![("Documents".into(), START)]));
    key(&mut d, form::Key::Down);
    assert!(matches!(
        key(&mut d, form::Key::Enter),
        Event::NeedListing(START)
    ));
    d.drawn.7.set(2);
    d.open_menu(Menu::Folded, Rect::default(), true);
    assert_eq!(menu_labels(&d), ["Documents", "Home"]);
    assert!(matches!(
        key(&mut d, form::Key::Enter),
        Event::NeedListing(START)
    ));
}

/// File name's completion list takes a press on its row before the chrome closes anything.
#[test]
fn a_completion_row_pressed_under_the_chrome_fills_file_name() {
    let (mut d, _, text) = glass(DlgMode::Open);
    d.focus = Focus::FileName;
    typed(&mut d, "Le");
    let (pc, edit) = d.completion();
    let want = pc.take_want().expect("the list asks for the folder");
    let letters = pathcomplete::Entry {
        name: "Letters".into(),
        dir: true,
    };
    pc.set_listing(edit, &want, vec![letters]);
    assert!(d.complete.is_open());
    let (r, hit) = (client(&d), Some(Hit::Completion(0)));
    assert!(
        d.press_with(&text, 12, r, hit, press_at((0, 0)), false)
            .is_none()
    );
    d.click_at(r, hit, Mods::default(), (0, 0));
    assert!(d.file_name().starts_with("Letters"), "{}", d.file_name());
}

/// The band's fields keep F4 for their own lists; elsewhere it edits the address.
#[test]
fn f4_drops_the_type_list_and_edits_the_address_elsewhere() {
    let (mut d, _, _) = glass(DlgMode::Save);
    let r = client(&d);
    let f4 = crate::textedit::keysym::F4;
    d.focus = Focus::FileType;
    assert!(d.shortcut(r, f4, false, false, false).is_none());
    key(&mut d, form::Key::Drop);
    assert!(d.filetype.open.is_some(), "the type list drops");
    assert!(!d.chrome.nav.crumbs.editing());
    key(&mut d, form::Key::Escape);
    d.focus = Focus::Shell;
    assert!(d.shortcut(r, f4, false, false, false).is_some());
    assert!(d.chrome.nav.crumbs.editing());
}

/// Blue and Classic have no search field, so leaving the chrome ends a search and keeps the
/// selection; a refresh and a relist then show the whole folder.
#[test]
fn leaving_the_chrome_ends_a_search() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "RE");
    d.shell.selection.set_only(Some(0));
    let blue = crate::interfaces::theme_for(Interface::Blue);
    assert!(d.follow_look(&blue.paint()));
    assert_eq!(d.chrome.nav.search.text(), "");
    assert_eq!(names(&d), ["Letters", "Music", "notes.txt", "Report.txt"]);
    let picked: Vec<_> = d.selected().iter().map(|e| e.name.clone()).collect();
    assert_eq!(picked, ["Report.txt"]);
    let f5 = d.shortcut(client(&d), crate::textedit::keysym::F5, false, false, false);
    assert!(matches!(f5, Some(Event::Refresh)));
    d.set_listing(docs(vec![
        dir("Letters"),
        dir("Music"),
        file("notes.txt"),
        file("Report.txt"),
    ]));
    assert_eq!(names(&d).len(), 4);
}

#[test]
fn a_late_chevron_answer_for_a_closed_menu_changes_nothing() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let first = segment(&d, &text, 0);
    click(&mut d, &text, mid(first.chevron));
    key(&mut d, form::Key::Escape);
    assert!(d.context.is_none());
    assert!(!d.set_chevron(HOME, vec![("Desktop".into(), 50)]));
    assert!(d.context.is_none() && d.chrome.chevron.is_none());
}

#[test]
fn enter_in_a_search_never_accepts_a_file_the_search_hides() {
    let (mut d, _, _) = glass(DlgMode::Open);
    assert!(d.select_named("notes.txt"));
    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "RE");
    assert_eq!(names(&d), ["Report.txt"]);
    assert!(matches!(
        key(&mut d, form::Key::Enter),
        Event::Search { .. }
    ));
    key(&mut d, form::Key::Escape);
    assert_eq!(d.focus, Focus::Search);
    let accepted = key(&mut d, form::Key::Enter);
    assert!(
        matches!(&accepted, Event::Accept(n) if n == &["notes.txt"]),
        "Enter in an empty search accepts notes.txt, got {accepted:?}"
    );
}

#[test]
fn the_search_narrows_the_view_and_esc_brings_the_folder_back() {
    let (mut d, _, _) = glass(DlgMode::Open);
    assert!(matches!(
        d.shortcut(client(&d), u32::from('e'), true, false, false),
        Some(Event::Redraw)
    ));
    assert_eq!(d.focus, Focus::Search);
    typed(&mut d, "RE");
    assert_eq!(names(&d), ["Report.txt"]);
    let crumbs = &d.chrome.nav.crumbs;
    assert!(crumbs.searching);
    assert_eq!(crumbs.crumbs[0].label, "Search results in Documents");
    assert!(matches!(key(&mut d, form::Key::Escape), Event::Refresh));
    assert_eq!(names(&d), ["Letters", "Music", "notes.txt", "Report.txt"]);
    assert!(!d.chrome.nav.crumbs.searching);
    assert!(matches!(key(&mut d, form::Key::Escape), Event::Cancel));
}

#[test]
fn a_name_landing_during_a_search_renames_its_results_crumb_and_the_folder_after() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "RE");
    assert!(
        d.rename_crumb(DOCS, "Papers"),
        "the shown folder's name changes"
    );
    let labels = |d: &FileDlg| -> Vec<String> {
        (d.chrome.nav.crumbs.crumbs.iter())
            .map(|c| c.label.clone())
            .collect()
    };
    assert_eq!(labels(&d), ["Search results in Papers"]);
    key(&mut d, form::Key::Escape);
    assert_eq!(
        labels(&d),
        ["Home", "Papers"],
        "the search ended, the address names the folder anew"
    );
}

#[test]
fn searching_twenty_thousand_entries_copies_no_thumbnail() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let pictured = |name: String| shellview::Entry {
        thumb: Some(Canvas::from_pixels(1, 1, vec![0xff00_0000]).into()),
        ..file(&name)
    };
    let entries = (0..10_000)
        .flat_map(|i| {
            [
                pictured(format!("photo{i:05}.jpg")),
                pictured(format!("scan{i:05}.png")),
            ]
        })
        .collect();
    d.set_listing(docs(entries));
    let pixels = |e: &shellview::Entry| e.thumb.as_ref().map(|t| t.pixels.as_ptr());
    let listed: std::collections::HashMap<String, _> = (d.entries().iter())
        .map(|e| (e.name.clone(), pixels(e)))
        .collect();
    let copied = |d: &FileDlg, late: &str| {
        (d.entries().iter())
            .filter(|e| e.name != late && pixels(e) != listed[&e.name])
            .count()
    };
    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "j");
    let late = "photo00042.jpg";
    let i = d.entries().iter().position(|e| e.name == late).unwrap();
    d.shell.entries[i].thumb = Some(Canvas::from_pixels(1, 1, vec![0]).into());
    let arrived = pixels(&d.shell.entries[i]);
    typed(&mut d, "pg");
    let shown = names(&d);
    assert_eq!(shown.len(), 10_000);
    assert!(
        shown.iter().all(|n| n.starts_with("photo")),
        "only the photos"
    );
    assert_eq!(
        copied(&d, late),
        0,
        "the narrowed thumbnails are the listed ones"
    );
    let at = |d: &FileDlg| d.entries().iter().find(|e| e.name == late).map(pixels);
    assert_eq!(
        at(&d),
        Some(arrived),
        "a thumbnail that came mid-search stays"
    );
    key(&mut d, form::Key::Escape);
    assert_eq!(d.entries().len(), 20_000);
    assert_eq!(
        copied(&d, late),
        0,
        "the whole listing keeps its thumbnails"
    );
    assert_eq!(
        at(&d),
        Some(arrived),
        "the whole listing gets the new thumbnail"
    );
}

#[test]
fn a_star_or_question_mark_narrows_the_view_to_the_names_it_matches_whole() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "*.txt");
    assert_eq!(names(&d), ["notes.txt", "Report.txt"]);
    assert_eq!(d.shell.note, None, "*.txt has hits");
    let id = d.folder.expect("a folder shown");
    let relisted = ["Letters", "a.txt.bak", "notes.txt"].map(|n| match n {
        "Letters" => dir(n),
        n => file(n),
    });
    d.set_listing(folder(id, None, relisted.to_vec()));
    assert_eq!(
        names(&d),
        ["notes.txt"],
        "the folder listed again narrows to *.txt"
    );
}

#[test]
fn a_search_with_no_hits_says_so_until_it_ends() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "zz");
    assert!(names(&d).is_empty());
    let note = d.shell.note.as_ref().map(|n| n.text.as_str());
    assert_eq!(note, Some("No items match your search."));
    key(&mut d, form::Key::Escape);
    assert_eq!(d.shell.note, None);
}

#[test]
fn results_from_below_the_folder_take_the_no_hits_note_away() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let serial = search(&mut d, "plan");
    assert!(d.shell.note.is_some(), "the open folder holds no plan");
    assert!(d.set_found(serial, plan_results()));
    assert_eq!(d.shell.note, None);
}

#[test]
fn a_paste_goes_into_the_search_or_the_address_with_the_keyboard() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let r = client(&d);
    d.shortcut(r, u32::from('e'), true, false, false);
    assert!(d.focused_edit().is_some());
    d.ask_paste();
    assert!(d.paste("note\nmore"));
    assert_eq!(d.chrome.nav.search.text(), "note");
    assert_eq!(names(&d), ["notes.txt"]);
    d.shortcut(r, u32::from('d'), false, false, true);
    d.ask_paste();
    assert!(d.paste("/etc"));
    let edit = d.chrome.nav.crumbs.edit.combo.edit.as_ref();
    assert_eq!(edit.map(|e| e.text()), Some("/etc"));
    key(&mut d, form::Key::Escape);
    assert!(
        !d.paste("/tmp"),
        "a paste after the address closed goes nowhere"
    );
}

#[test]
fn new_folder_ends_the_search_and_a_relist_keeps_it() {
    let (mut d, _, text) = glass(DlgMode::Open);
    d.shortcut(client(&d), u32::from('f'), true, false, false);
    typed(&mut d, "t");
    assert_eq!(names(&d), ["Letters", "notes.txt", "Report.txt"]);
    d.set_listing(docs(vec![
        dir("Letters"),
        file("notes.txt"),
        file("old.md"),
    ]));
    assert_eq!(names(&d), ["Letters", "notes.txt"]);
    let new = parts(&d).bar.items[1].main;
    let got = click(&mut d, &text, mid(new));
    assert_eq!(
        got[1],
        format!("{:?}", Event::CreateFolder("New Folder".into()))
    );
    assert_eq!(d.chrome.nav.search.text(), "");
    d.set_listing(work());
    assert!(d.chrome.unsearched.is_none());
}

/// A search result in `folder`, its In Folder text.
fn found(name: &str, folder: &str, is_dir: bool) -> shellview::Entry {
    let e = if is_dir { dir(name) } else { file(name) };
    shellview::Entry {
        folder: folder.into(),
        ..e
    }
}

/// Types `text` into the search and presses Enter: the search's serial.
fn search(d: &mut FileDlg, text: &str) -> u64 {
    d.shortcut(client(d), u32::from('e'), true, false, false);
    typed(d, text);
    match key(d, form::Key::Enter) {
        Event::Search { serial, .. } => serial,
        ev => panic!("Enter in the search searches, got {ev:?}"),
    }
}

fn plan_results() -> Vec<shellview::Entry> {
    vec![
        found("plan.txt", "/home/u/Documents/Work", false),
        found("Plans", "/home/u/Documents", true),
    ]
}

#[test]
fn enter_in_the_search_asks_below_the_folder_and_a_new_enter_replaces_the_search() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "plan ");
    let Event::Search {
        serial: first,
        text,
    } = key(&mut d, form::Key::Enter)
    else {
        panic!("Enter in the search searches");
    };
    assert_eq!(text, "plan", "the text is trimmed");
    assert_eq!(d.searching(), Some(first));
    let Event::Search { serial: second, .. } = key(&mut d, form::Key::Enter) else {
        panic!("a second Enter searches again");
    };
    assert_ne!(first, second);
    assert_eq!(d.searching(), Some(second));
    assert!(
        !d.set_found(first, plan_results()),
        "the first answer is dropped"
    );
    assert!(names(&d).is_empty(), "the folder's names stay narrowed");
    assert!(d.set_found(second, plan_results()));
    assert_eq!(names(&d), ["Plans", "plan.txt"]);
    assert_eq!(d.searching(), None);
    assert_eq!(d.focus, Focus::Search);
}

#[test]
fn results_show_their_folders_until_the_text_changes_or_esc_empties_it() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.shell.set_mode(Mode::Details);
    d.shell.sort = Some((2, false));
    let serial = search(&mut d, "plan");
    assert!(d.set_found(serial, plan_results()));
    let titles: Vec<&str> = d.shell.columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Name", "In Folder", "Size", "Type", "Date Modified"]
    );
    assert_eq!(d.shell.sort, Some((3, false)), "still by Type, descending");
    assert_eq!(d.entries()[1].folder, "/home/u/Documents");
    assert_eq!(
        d.chrome.nav.crumbs.crumbs[0].label,
        "Search results in Documents"
    );
    assert_eq!(d.remembered().sort, shellview::Field::Kind);
    assert!(matches!(
        key(&mut d, form::Key::Edit(EditKey::Insert("x".into()))),
        Event::Refresh
    ));
    assert!(
        names(&d).is_empty(),
        "the folder narrows to \"planx\" again"
    );
    assert_eq!(d.shell.fields, shellview::details_fields());
    assert_eq!(d.shell.sort, Some((2, false)));
    let serial = search(&mut d, "");
    assert!(d.set_found(serial, plan_results()));
    assert!(matches!(key(&mut d, form::Key::Escape), Event::Refresh));
    assert_eq!(names(&d), ["Report.txt", "notes.txt", "Music", "Letters"]);
    assert_eq!(d.shell.columns.len(), 4);
}

#[test]
fn results_show_in_details_and_the_folder_s_view_comes_back_after() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.shell.set_mode(Mode::Icons);
    let serial = search(&mut d, "plan");
    assert!(d.set_found(serial, plan_results()));
    assert_eq!(d.view(), Mode::Details);
    assert_eq!(
        d.remembered().mode,
        Mode::Icons,
        "the folder's view is kept"
    );
    assert!(matches!(key(&mut d, form::Key::Escape), Event::Refresh));
    assert_eq!(d.view(), Mode::Icons);
    for picked in [Mode::List, Mode::Details] {
        let serial = search(&mut d, "plan");
        assert!(d.set_found(serial, plan_results()));
        d.pick_view(picked);
        assert_eq!(d.remembered().mode, picked, "a view picked over results");
        assert!(matches!(key(&mut d, form::Key::Escape), Event::Refresh));
        assert_eq!(d.view(), picked, "a view picked over results stays");
    }
}

#[test]
fn a_filter_or_hidden_change_ends_the_results_before_the_relist() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let serial = search(&mut d, "plan");
    assert!(d.set_found(serial, plan_results()));
    assert!(matches!(d.toggle_hidden(), Event::Refresh));
    assert!(!d.found_shown());
    assert_eq!(d.shell.fields, shellview::details_fields());
    let serial = search(&mut d, "plan");
    assert!(d.set_found(serial, plan_results()));
    d.filetype.selected = 1;
    assert!(matches!(
        d.filter_event(0, Event::None),
        Event::FilterChanged(1)
    ));
    assert!(!d.found_shown(), "results read under the old filter go");
    let waiting = search(&mut d, "plan");
    d.filetype.selected = 0;
    assert!(matches!(
        d.filter_event(1, Event::None),
        Event::FilterChanged(0)
    ));
    assert_eq!(d.searching(), None, "a search under way stops");
    assert!(
        !d.set_found(waiting, plan_results()),
        "its answer is dropped"
    );
}

#[test]
fn two_selected_results_of_one_name_are_picked_by_both_paths() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let serial = search(&mut d, "plan");
    let twins = vec![
        found("plan.txt", "/home/u/a", false),
        found("plan.txt", "/home/u/b", false),
    ];
    assert!(d.set_found(serial, twins));
    d.shell.selection.set = [0, 1].into();
    let names = d.pick_names(vec!["plan.txt".into(), "plan.txt".into()]);
    let folders: Vec<&str> = d.entries().iter().map(|e| e.folder.as_str()).collect();
    let want: Vec<String> = folders.iter().map(|f| format!("{f}/plan.txt")).collect();
    assert_eq!(names, want);
}

#[test]
fn esc_before_the_answer_stops_the_search_and_the_late_answer_is_dropped() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let serial = search(&mut d, "plan");
    assert!(matches!(key(&mut d, form::Key::Escape), Event::Refresh));
    assert_eq!(d.searching(), None);
    assert!(!d.set_found(serial, plan_results()));
    assert_eq!(names(&d), ["Letters", "Music", "notes.txt", "Report.txt"]);
}

#[test]
fn a_relist_keeps_the_results_and_another_folder_ends_them() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let serial = search(&mut d, "plan");
    assert!(d.set_found(serial, plan_results()));
    d.set_listing(docs(vec![dir("Letters"), file("plans.md")]));
    assert_eq!(names(&d), ["Plans", "plan.txt"]);
    d.set_listing(work());
    assert_eq!(names(&d), ["plan.txt"]);
    assert_eq!(d.entries()[0].folder, "", "the folder's own entry");
    assert_eq!(d.shell.fields, shellview::details_fields());
    assert_eq!(d.chrome.nav.search.text(), "");
}

#[test]
fn a_result_is_picked_by_its_full_path_and_rename_and_delete_leave_it_alone() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let serial = search(&mut d, "plan");
    assert!(d.set_found(serial, plan_results()));
    let r = client(&d);
    let entry = Some(Hit::Shell(shellview::Hit::Entry(1)));
    let picked = d.double_click(&text, 12, r, entry, (0, 0));
    assert!(
        matches!(&picked, Event::Accept(n) if n == &["/home/u/Documents/Work/plan.txt"]),
        "got {picked:?}"
    );
    assert!(matches!(d.begin_rename(), Event::None));
    assert!(matches!(d.delete_selected(false), Event::None));
    d.open_context(true, (10, 10), false);
    let rows = menu_labels(&d);
    assert!(!rows.iter().any(|l| l.contains("Pin")), "no Pin: {rows:?}");

    let (mut d, _, _) = glass(DlgMode::Save);
    let serial = search(&mut d, "plan");
    assert!(d.set_found(serial, plan_results()));
    d.shell.selection.set_only(Some(1));
    d.sync_name_field();
    let saved = d.activate(true);
    assert!(
        matches!(&saved, Event::Accept(n) if n == &["/home/u/Documents/Work/plan.txt"]),
        "got {saved:?}"
    );
    d.set_file_name("other.txt");
    let typed = d.activate(true);
    assert!(
        matches!(&typed, Event::Accept(n) if n == &["other.txt"]),
        "a typed name stays in the folder shown, got {typed:?}"
    );
}

#[test]
fn organize_holds_the_dialogs_verbs_and_hides_the_pane() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let organize = parts(&d).bar.items[0].main;
    click(&mut d, &text, mid(organize));
    assert_eq!(
        menu_labels(&d),
        [
            "New folder",
            "-",
            "Select All",
            "-",
            "Layout",
            "-",
            "Delete",
            "Rename"
        ]
    );
    let view_x = parts(&d).frame.view.x;
    d.context_pick(0, 4, false);
    assert_eq!(d.context.as_ref().map(|c| c.sub), Some(Some(4)));
    d.context_pick(1, 0, false);
    shot(&d, &d.menu_theme(d.text), &text, 1);
    assert!(!d.chrome.pane);
    assert!(
        parts(&d).frame.view.x < view_x,
        "the view takes the pane's room"
    );
    let (mut f, _, text) = glass(DlgMode::Folder);
    let organize = parts(&f).bar.items[0].main;
    click(&mut f, &text, mid(organize));
    assert!(!menu_labels(&f).contains(&"Select All".to_string()));
}

#[test]
fn views_cycles_on_its_icon_and_picks_from_its_menu() {
    let (mut d, _, text) = glass(DlgMode::Open);
    d.shell.set_mode(Mode::List);
    let (cycle, drop) = parts(&d).bar.views.expect("Views");
    click(&mut d, &text, mid(cycle));
    assert_eq!(d.shell.mode, Mode::Details);
    click(&mut d, &text, mid(drop));
    assert_eq!(d.context.as_ref().and_then(|c| c.menu), Some(Menu::Views));
    d.context_pick(0, 0, false);
    assert_eq!(d.shell.mode, Mode::LargeThumbnails);
}

#[test]
fn the_pane_lists_places_and_drives_and_opens_them() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let tree = &d.chrome.tree;
    let rows: Vec<String> = (tree.visible().iter())
        .map(|r| {
            tree.node(&r.path)
                .map_or("", |n| n.label.as_str())
                .to_string()
        })
        .collect();
    assert_eq!(
        rows,
        [
            "Favorites",
            "Home",
            "Documents",
            "Projects",
            "",
            "Computer",
            "Disk"
        ]
    );
    assert_eq!(tree.selected, Some(vec![0, 1]), "Documents is shown");
    let tl = parts(&d).tree.expect("the pane");
    let row = |i: usize| {
        (
            tl.body.x + 40,
            tl.body.y + i as i32 * tl.row_h + tl.row_h / 2,
        )
    };
    assert_eq!(
        click(&mut d, &text, row(1))[0],
        format!("{:?}", Event::NeedPlace(0))
    );
    assert_eq!(d.focus, Focus::NavPane);
    assert_eq!(
        click(&mut d, &text, row(6))[0],
        format!("{:?}", Event::NeedListing(DISK))
    );
    let r = client(&d);
    let at = row(3);
    let hit = d.hit(&text, 12, r, at.0, at.1);
    d.right_click(&text, 12, r, hit, at);
    assert_eq!(d.context.as_ref().and_then(|c| c.place), Some(3));
}

#[test]
fn tab_walks_the_chrome_then_the_band() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.focus = Focus::Cancel;
    let mut seen = Vec::new();
    for _ in 0..10 {
        key(&mut d, form::Key::Tab { back: false });
        seen.push(d.focus);
    }
    use Focus as F;
    assert_eq!(
        seen,
        [
            F::Address,
            F::Search,
            F::Commands,
            F::NavPane,
            F::Shell,
            F::FileName,
            F::FileType,
            F::Accept,
            F::Cancel,
            F::Address
        ]
    );
    assert!(
        d.chrome.nav.crumbs.editing(),
        "Tab into the address edits it"
    );
    key(&mut d, form::Key::Tab { back: false });
    assert!(
        !d.chrome.nav.crumbs.editing(),
        "and out of it ends the edit"
    );
}

#[test]
fn a_typed_address_goes_to_the_host_and_esc_returns_to_the_crumbs() {
    let (mut d, _, _) = glass(DlgMode::Open);
    d.set_place_text("/home/user/Documents");
    let r = client(&d);
    assert!(d.shortcut(r, u32::from('d'), false, false, true).is_some());
    assert!(d.chrome.nav.crumbs.editing());
    assert_eq!(
        d.chrome.nav.crumbs.edit.combo.edit.as_ref().unwrap().text(),
        "/home/user/Documents"
    );
    key(&mut d, form::Key::Edit(EditKey::Insert("/etc".into())));
    assert!(matches!(key(&mut d, form::Key::Enter), Event::GoTo(t) if t == "/etc"));
    assert_eq!(d.focus, Focus::Shell);
    d.shortcut(r, crate::textedit::keysym::F4, false, false, false);
    assert!(matches!(key(&mut d, form::Key::Escape), Event::Redraw));
    assert!(!d.chrome.nav.crumbs.editing());
    assert!(matches!(key(&mut d, form::Key::Escape), Event::Cancel));
}

#[test]
fn the_keys_go_back_up_and_refresh_under_the_chrome() {
    let (mut d, _, _) = glass(DlgMode::Open);
    let r = client(&d);
    let up = d.shortcut(r, crate::textedit::keysym::UP, false, false, true);
    assert!(matches!(up, Some(Event::NeedListing(HOME))));
    let f5 = d.shortcut(r, crate::textedit::keysym::F5, false, false, false);
    assert!(matches!(f5, Some(Event::Refresh)));
    d.focus = Focus::Shell;
    assert!(matches!(
        key(&mut d, form::Key::Backspace),
        Event::NeedListing(HOME)
    ));
    d.focus = Focus::Search;
    typed(&mut d, "x");
    assert!(matches!(key(&mut d, form::Key::Backspace), Event::Refresh));
}

#[test]
fn the_access_tree_names_the_chromes_parts() {
    use crate::access::{Tree, accesskit::Role};
    let (mut d, _, text) = glass(DlgMode::Open);
    d.focus = Focus::Search;
    let mut tree = Tree::window("Open", d.client());
    d.access(&mut tree, client(&d), &text, 12);
    for (role, name) in [
        (Role::Button, "Back"),
        (Role::Button, "Forward"),
        (Role::Button, "Home"),
        (Role::Button, "Organize"),
        (Role::Button, "New folder"),
        (Role::TreeItem, "Projects"),
        (Role::TreeItem, "Disk"),
    ] {
        assert!(tree.find(role, name).is_some(), "{name}");
    }
    let focus = tree.get(tree.focus()).expect("the focused node");
    assert_eq!(focus.role(), Role::TextInput, "the search has the keyboard");

    d.focus = Focus::Commands;
    d.chrome.bar.focus = Some(crate::controls::commandbar::Hit::Item(0));
    key(&mut d, form::Key::Right);
    let mut tree = Tree::window("Open", d.client());
    d.access(&mut tree, client(&d), &text, 12);
    let focus = tree.get(tree.focus()).expect("the focused node");
    assert_eq!(
        focus.label(),
        Some("New folder"),
        "the button the arrows are on"
    );
}

#[test]
fn a_live_look_switch_relayouts_and_keeps_the_dialogs_state() {
    let (mut d, _, text) = glass(DlgMode::Open);
    d.focus = Focus::Shell;
    d.shell.selection.set_only(Some(2));
    d.sync_name_field();
    d.shell.set_mode(Mode::Tiles);
    let organize = parts(&d).bar.items[0].main;
    click(&mut d, &text, mid(organize));
    assert!(d.context.is_some());
    let blue = crate::interfaces::theme_for(Interface::Blue);
    assert!(d.follow_look(&blue.paint()));
    assert!(d.context.is_none(), "menus close");
    assert_eq!(d.client(), CLIENT, "at its opening size it takes Classic's");
    assert_eq!(
        (d.folder(), d.file_name(), d.view()),
        (Some(DOCS), "notes.txt", Mode::Tiles)
    );
    assert_eq!(d.shell.selection.single(), Some(2));
    assert!(
        d.layout(&text, 11, client(&d), &blue.controls())
            .chrome
            .is_none()
    );
    d.focus = Focus::LookIn;
    assert!(d.follow_look(&glass_theme(crate::glass::Mode::Dark).paint()));
    assert_eq!(d.focus, Focus::FileName, "Look in is gone");
    assert_eq!(d.client(), SHELL_CLIENT);
    assert!(!d.follow_look(&glass_theme(crate::glass::Mode::Light).paint()));
}

#[test]
fn a_search_waits_out_a_look_without_the_field_and_its_enter_runs_again() {
    let (mut d, glass_look, _) = glass(DlgMode::Open);
    let first = search(&mut d, "plan");
    assert!(d.set_found(first, plan_results()));
    let blue = crate::interfaces::theme_for(Interface::Blue);
    assert!(d.follow_look(&blue.paint()));
    assert_eq!(d.chrome.nav.search.text(), "", "Blue has no search field");
    assert!(!d.found_shown(), "the folder shows under Blue");
    assert_eq!(d.take_rerun(), None);
    assert!(d.follow_look(&glass_look.paint()));
    assert_eq!(d.chrome.nav.search.text(), "plan", "the text comes back");
    let (again, text) = d.take_rerun().expect("Enter's search is asked again");
    assert_eq!(text, "plan");
    assert_ne!(again, first, "a new search");
    assert_eq!(d.searching(), Some(again));
    assert_eq!(d.take_rerun(), None, "asked once");
    assert!(d.set_found(again, plan_results()));

    assert!(d.follow_look(&blue.paint()));
    d.set_listing(work());
    assert!(d.follow_look(&glass_look.paint()));
    assert_eq!(d.chrome.nav.search.text(), "", "another folder drops it");
    assert_eq!(d.take_rerun(), None);

    d.shortcut(client(&d), u32::from('e'), true, false, false);
    typed(&mut d, "let");
    assert!(d.follow_look(&blue.paint()));
    assert!(d.follow_look(&glass_look.paint()));
    assert_eq!(d.chrome.nav.search.text(), "let", "a narrowing comes back");
    assert_eq!(d.take_rerun(), None, "without Enter nothing is asked");
}

/// The dialog under the chrome, light and dark at scale 1 and 2: Open at rest in Details, Save
/// As with a name typed, a folder pick, a crumb hot with its chevron's menu open, Organize open,
/// the Views menu open, the pane with a row hot, a search, its results below the folder, the
/// dialog at its narrowest, text at
/// 200%, and names holding a line break and a right-to-left mark in the crumbs, the view, the
/// pane and a chevron's menu.
#[test]
fn the_chrome_is_drawn_as_pinned() {
    crate::pins::fonts();
    type Setup = fn(&mut FileDlg, &TextRenderer);
    let states: [(&str, DlgMode, Setup); 11] = [
        ("open", DlgMode::Open, |_, _| {}),
        ("save", DlgMode::Save, |d, _| {
            d.set_file_name("Letter to Ann")
        }),
        ("folder", DlgMode::Folder, |_, _| {}),
        ("chevron", DlgMode::Open, |d, t| {
            let first = segment(d, t, 0);
            click(d, t, mid(first.chevron));
            d.set_chevron(
                HOME,
                vec![("Desktop".into(), 50), ("Documents".into(), DOCS)],
            );
            let r = client(d);
            let s = segment(d, t, 1);
            d.motion(t, 12, r, mid(s.button).0, mid(s.button).1);
        }),
        ("organize", DlgMode::Open, |d, t| {
            let organize = parts(d).bar.items[0].main;
            click(d, t, mid(organize));
        }),
        ("views", DlgMode::Open, |d, t| {
            let (_, drop) = parts(d).bar.views.unwrap();
            click(d, t, mid(drop));
        }),
        ("pane", DlgMode::Open, |d, t| {
            let tl = parts(d).tree.unwrap();
            let r = client(d);
            d.motion(t, 12, r, tl.body.x + 30, tl.body.y + 2 * tl.row_h + 4);
        }),
        ("search", DlgMode::Open, |d, _| {
            d.shortcut(client(d), u32::from('e'), true, false, false);
            typed(d, "o");
        }),
        ("found", DlgMode::Open, |d, _| {
            let serial = search(d, "plan");
            d.set_found(serial, plan_results());
        }),
        ("narrow", DlgMode::Open, |d, _| {
            let min = d.min_client();
            d.set_size(min);
            let mut f = work();
            f.crumbs[2].label = "A folder with a long name".into();
            d.set_listing(f);
        }),
        ("names", DlgMode::Open, |d, t| {
            let mut f = work();
            f.crumbs[2].label = "two\nlines \u{202e}txt.exe".into();
            f.entries = vec![file("line\nbreak.txt"), file("\u{202e}txt.exe")];
            d.set_listing(f);
            let mut p = places();
            p[3].label = "pinned\nline \u{202e}fdp".into();
            d.set_places(p, vec![Some(HOME), Some(DOCS), Some(ROOT), Some(30)]);
            shot(d, &glass_theme(crate::glass::Mode::Light), t, 1);
            let first = segment(d, t, 0);
            click(d, t, mid(first.chevron));
            d.set_chevron(HOME, vec![("row\nbreak \u{202e}cod".into(), 51)]);
        }),
    ];
    let mut got = Vec::new();
    for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
        for pct in [100, 200] {
            let theme = glass_theme(mode).with_form_text(pct);
            let text = TextRenderer::load(&theme.fonts);
            for (name, dm, setup) in &states {
                if pct == 200 && *name != "open" {
                    continue;
                }
                let mut d = dialog(*dm);
                d.set_text(theme.text);
                d.follow_look(&theme.paint());
                d.shell.set_mode(Mode::Details);
                shot(&d, &theme, &text, 1);
                setup(&mut d, &text);
                for s in [1, 2] {
                    let c = shot(&d, &theme, &text, s);
                    got.push((format!("{mode:?} {pct}% {name} @{s}"), crate::pins::fnv(&c)));
                }
            }
        }
    }
    crate::pins::check("filedlg_chrome", &got);
}

#[test]
fn a_missing_pin_greys_in_the_pane_and_never_lights() {
    let mut got = Vec::new();
    for style in crate::glass::Style::ALL {
        for mode in crate::glass::Mode::ALL {
            let g = crate::glass::Settings {
                mode,
                style,
                ..Default::default()
            };
            let theme =
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            let text = TextRenderer::load(&theme.fonts);
            let mut d = dialog(DlgMode::Open);
            let mut p = places();
            p[3].enabled = false;
            d.set_places(p, vec![Some(HOME), Some(DOCS), Some(ROOT), None]);
            d.follow_look(&theme.paint());
            shot(&d, &theme, &text, 1);
            let tl = parts(&d).tree.unwrap();
            let row = Rect::new(tl.body.x, tl.body.y + 3 * tl.row_h, tl.body.width, tl.row_h);
            d.motion(&text, 12, client(&d), row.x + 30, row.y + 4);
            for s in [1, 2] {
                let c = shot(&d, &theme, &text, s);
                got.push((format!("{style:?} {mode:?} @{s}"), crate::pins::fnv(&c)));
            }
            let c = shot(&d, &theme, &text, 1);
            let cs = theme.paint().cs;
            let inks: Vec<u32> = (row.y..row.bottom())
                .flat_map(|y| (row.x..row.right()).map(move |x| (x, y)))
                .map(|(x, y)| c.get(x, y))
                .collect();
            assert!(
                inks.iter().any(|&px| crate::pins::inks(px, cs.gray_text)),
                "{style:?} {mode:?}: Projects reads in the grey text"
            );
            assert!(
                !inks.iter().any(|&px| crate::pins::inks(px, cs.button_text)),
                "{style:?} {mode:?}: no stem of Projects is in the text ink"
            );
            let ground = c.get(row.x + 2, row.y + row.height / 2);
            assert_eq!(
                ground,
                cs.window.argb(),
                "{style:?} {mode:?}: the row under the pointer stays unlit"
            );
            let mut tree = crate::access::Tree::window("Open", d.client());
            d.access(&mut tree, client(&d), &text, 12);
            let pin = tree.find(crate::access::accesskit::Role::TreeItem, "Projects");
            assert!(
                pin.and_then(|id| tree.get(id))
                    .is_some_and(|n| n.is_disabled()),
                "{style:?} {mode:?}: the access tree marks Projects disabled"
            );
        }
    }
    crate::pins::check("filedlg_greyed_pin", &got);
}

#[test]
fn a_missing_pin_refuses_the_click_and_the_arrows() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let mut p = places();
    p[3].enabled = false;
    d.set_places(p, vec![Some(HOME), Some(DOCS), Some(ROOT), None]);
    let tl = parts(&d).tree.expect("the pane");
    let row = |i: usize| {
        (
            tl.body.x + 40,
            tl.body.y + i as i32 * tl.row_h + tl.row_h / 2,
        )
    };
    assert_eq!(
        d.chrome.tree.selected,
        Some(vec![0, 1]),
        "Documents is shown"
    );
    assert_eq!(
        click(&mut d, &text, row(3))[0],
        format!("{:?}", Event::None),
        "a click on Projects does nothing"
    );
    assert_eq!(
        d.chrome.tree.selected,
        Some(vec![0, 1]),
        "Documents keeps the selection"
    );
    d.focus = Focus::NavPane;
    key(&mut d, form::Key::Down);
    assert_eq!(
        d.chrome.tree.selected,
        Some(vec![1]),
        "Down steps past Projects and the gap onto Computer"
    );
    key(&mut d, form::Key::Up);
    assert_eq!(
        d.chrome.tree.selected,
        Some(vec![0, 1]),
        "Up steps back past Projects"
    );
}

#[test]
fn every_control_has_a_name_in_each_mode_look_and_view() {
    use crate::access::Tree;
    use crate::controls::shellview::Mode;
    let mut found = Vec::new();
    for mode in [DlgMode::Open, DlgMode::Save, DlgMode::Folder] {
        for glassy in [false, true] {
            let (mut d, text) = if glassy {
                let (d, _, text) = glass(mode);
                (d, text)
            } else {
                let theme = Theme::default();
                let text = TextRenderer::load(&theme.fonts);
                let d = dialog(mode);
                shot(&d, &theme, &text, 1);
                (d, text)
            };
            for view in [
                Mode::List,
                Mode::Details,
                Mode::Thumbnails,
                Mode::Tiles,
                Mode::Icons,
            ] {
                d.shell.mode = view;
                let mut tree = Tree::window("Open", d.client());
                d.access(&mut tree, client(&d), &text, 12);
                let at = format!("{mode:?} glass={glassy} {view:?}");
                found.extend(tree.unnamed().into_iter().map(|n| format!("{at}: {n}")));
            }
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

fn shift_home(d: &mut FileDlg) {
    key(d, form::Key::Edit(EditKey::Home { select: true }));
}

/// A middle press at `at` as a host does: the hit, then the dialog.
fn middle(d: &mut FileDlg, text: &TextRenderer, at: (i32, i32)) -> bool {
    let r = client(d);
    let hit = d.hit(text, 12, r, at.0, at.1);
    d.middle_press(text, 12, r, hit, at.0)
}

#[test]
fn a_file_name_pick_settles_once_and_a_middle_press_pastes_at_the_press() {
    let (mut d, _, text) = glass(DlgMode::Save);
    d.set_file_name("report.pdf");
    d.focus = Focus::FileName;
    d.filename.set_selection(6, 6);
    shift_home(&mut d);
    assert_eq!(d.settle_pick().as_deref(), Some("report"));
    assert_eq!(d.settle_pick(), None, "a pick is offered once");
    let inner = d.name_inner(&text, 12, client(&d));
    d.focus = Focus::Search;
    assert!(middle(&mut d, &text, (inner.x + 1, mid(inner).1)));
    assert_eq!(d.focus, Focus::FileName, "the press takes the keyboard");
    assert!(d.paste("final-"));
    assert_eq!(d.file_name(), "final-report.pdf");
}

#[test]
fn a_search_pick_settles_and_a_middle_press_pastes_there_and_narrows_the_list() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let search = parts(&d).nav.search;
    click(&mut d, &text, mid(search));
    typed(&mut d, "xx");
    shift_home(&mut d);
    assert_eq!(d.settle_pick().as_deref(), Some("xx"));
    d.focus = Focus::FileName;
    assert!(middle(&mut d, &text, mid(search)));
    assert_eq!(d.focus, Focus::Search);
    assert!(d.paste("note"));
    assert_eq!(d.chrome.nav.search.text(), "xxnote");
    assert!(d.focused_edit().is_some());
}

#[test]
fn a_middle_press_on_the_editing_address_pastes_there_and_a_paste_after_it_closed_is_dropped() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let r = client(&d);
    d.shortcut(r, u32::from('d'), false, false, true);
    let address = parts(&d).nav.address;
    assert!(middle(&mut d, &text, mid(address)));
    assert_eq!(d.focus, Focus::Address);
    assert!(d.paste("/etc"));
    let typed_in = d.chrome.nav.crumbs.edit.combo.edit.as_ref();
    assert!(typed_in.is_some_and(|e| e.text().contains("/etc")));
    assert!(middle(&mut d, &text, mid(address)));
    key(&mut d, form::Key::Escape);
    assert!(!d.paste("/tmp"), "the address lost the keyboard");
}

#[test]
fn a_middle_press_off_the_text_fields_takes_nothing() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let bar = parts(&d).bar.items[0].main;
    assert!(!middle(&mut d, &text, mid(bar)));
    let address = parts(&d).nav.address;
    assert!(
        !middle(&mut d, &text, mid(address)),
        "the crumbs are no field"
    );
}

/// Under Glass, Details' Name divider takes the press past the chrome and sizes Name as the
/// pointer drags; Esc puts the width back and leaves the dialog open.
#[test]
fn a_glass_details_divider_drags_and_esc_puts_it_back() {
    let (mut d, theme, text) = glass(DlgMode::Open);
    d.shell.set_mode(Mode::Details);
    shot(&d, &theme, &text, 1);
    let r = client(&d);
    let (x, y) = divider_at(&d, r);
    let hit = d.hit(&text, 12, r, x, y);
    assert_eq!(hit, Some(Hit::Shell(shellview::Hit::Divider(0))));
    let width = d.shell.columns[0].width;
    assert!(
        d.press_with(&text, 12, r, hit, press_at((x, y)), false)
            .is_none()
    );
    d.click_at(r, hit, Mods::default(), (x, y));
    d.motion(&text, 12, r, x + 30, y);
    assert!(d.shell.columns[0].width > width, "the drag widens Name");
    let esc = key(&mut d, form::Key::Escape);
    assert!(matches!(esc, Event::Redraw), "Esc ends the drag: {esc:?}");
    assert_eq!(d.shell.columns[0].width, width);
    d.release_with(&text, 12, r, x + 30, y);
    assert_eq!(d.shell.columns[0].width, width);
}

#[test]
fn the_navigation_panes_thumbs_follow_the_pointer() {
    let (mut d, theme, text) = glass(DlgMode::Open);
    let mut place = places().pop().unwrap();
    place.label = "Projects with a name longer than the pane".into();
    d.set_places(vec![place; 60], vec![None; 60]);
    shot(&d, &theme, &text, 1);
    let tl = parts(&d).tree.expect("a pane");
    let r = client(&d);
    let bar = tl.scrollbar.expect("a bar");
    scrollbars::drag_to_end(&mut d, &text, theme.fonts.size_px, r, bar);
    let bar = tl.hscroll.expect("a bar across");
    scrollbars::drag_to_end(&mut d, &text, theme.fonts.size_px, r, bar);
    let tree = &d.chrome.tree;
    assert_eq!(tree.top, tree.visible().len() - tl.rows);
    assert_eq!(tree.left, tl.content_w - tl.body.width);
}

#[test]
fn a_shift_press_selects_from_the_caret_in_the_search_and_the_address() {
    let (mut d, _, text) = glass(DlgMode::Open);
    let r = client(&d);
    let press = |d: &mut FileDlg, x, y, shift| {
        let hit = d.hit(&text, 12, r, x, y);
        let ev = d.press_with(&text, 12, r, hit, press_at((x, y)), shift);
        assert!(ev.is_some(), "the chrome takes the press");
        let e = d.focused_edit().expect("a field has the keyboard");
        (e.selected_text().to_string(), e.text().to_string())
    };
    let f = parts(&d).nav.search;
    let y = f.y + f.height / 2;
    click(&mut d, &text, mid(f));
    typed(&mut d, "mouse");
    assert_eq!(press(&mut d, f.x + 1, y, false).0, "");
    assert_eq!(press(&mut d, f.x + f.width / 2, y, true).0, "mouse");

    d.shortcut(r, u32::from('d'), false, false, true);
    let cm = d.drawn.0.get();
    let al = crate::controls::addressbar::field_layout(
        &d.chrome.nav.crumbs.edit,
        parts(&d).nav.address,
        &cm,
    );
    let t = al.combo.text;
    let y = t.y + t.height / 2;
    assert_eq!(press(&mut d, t.x + 1, y, false).0, "");
    let (picked, all) = press(&mut d, t.right() - 2, y, true);
    assert_eq!(picked, all);
}
